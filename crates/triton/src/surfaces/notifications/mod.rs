//! What happens to a notification once it arrives: which ones pop up, how
//! long they stay, what history keeps. The D-Bus protocol itself lives in
//! `triton-services`; it only hears back what the user did.

pub mod card;
pub mod toasts;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use triton_kit::TextInputState;
use triton_services::{CloseReason, Command, Notification, NotificationTimeout, Urgency};

use crate::presence::{Presence, REAP_INTERVAL};

/// How long a toast stays unless hovered, critical or asked to stay.
pub const TOAST_TIMEOUT: Duration = Duration::from_secs(6);
/// Toasts on screen at once; the rest wait as a count.
pub const VISIBLE_TOASTS: usize = 4;
const HISTORY: usize = 100;

#[derive(Debug, Clone)]
struct Shown {
    presence: Presence,
    /// When it leaves; `None` stays until dealt with.
    due: Option<Instant>,
    /// Since when the pointer has held it still.
    held: Option<Instant>,
}

#[derive(Debug, Clone)]
struct Toast {
    /// Set once it has a place on screen.
    shown: Option<Shown>,
    leaving: bool,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub note: Notification,
    pub arrived: Instant,
    /// Arrival order, for telling what is new.
    order: u64,
    /// Listed in the center.
    kept: bool,
    toast: Option<Toast>,
}

impl Entry {
    pub fn critical(&self) -> bool {
        self.note.urgency == Urgency::Critical
    }

    /// Someone is calling.
    pub fn call(&self) -> bool {
        self.note.category.as_deref() == Some("call.incoming")
    }

    fn sticky(&self) -> bool {
        self.critical() || self.call() || self.note.timeout == NotificationTimeout::Never
    }

    /// Changes with every arrival, so an update is a new picture.
    pub(crate) fn order(&self) -> u64 {
        self.order
    }

    /// The name its group goes under.
    pub fn app(&self) -> &str {
        if self.note.app_name.is_empty() {
            "App"
        } else {
            &self.note.app_name
        }
    }

    /// A toast on screen: how far in it is, and whether it is on its way out.
    pub(crate) fn on_screen(&self, now: Instant) -> Option<(f32, bool)> {
        let toast = self.toast.as_ref()?;
        let shown = toast.shown.as_ref()?;
        Some((shown.presence.progress(now), toast.leaving))
    }

    fn waiting(&self) -> bool {
        self.toast
            .as_ref()
            .is_some_and(|t| !t.leaving && t.shown.is_none())
    }
}

/// Every notification not yet dealt with, newest first.
#[derive(Debug, Clone, Default)]
pub struct Inbox {
    entries: Vec<Entry>,
    pub dnd: bool,
    /// Applications whose notifications are only listed.
    pub quiet: HashSet<String>,
    /// Half-typed replies, by notification id.
    pub replies: HashMap<u32, TextInputState>,
    arrivals: u64,
    seen: u64,
    reduce_motion: bool,
}

type Commands = Vec<Command>;

impl Inbox {
    /// Everything listed in the center, newest first.
    pub fn history(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.kept)
    }

    pub fn get(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|e| e.note.id == id)
    }

    /// History grouped by application, the one with the newest first.
    pub fn groups(&self) -> Vec<(&str, Vec<&Entry>)> {
        let mut groups: Vec<(&str, Vec<&Entry>)> = Vec::new();
        for entry in self.history() {
            match groups.iter_mut().find(|(app, _)| *app == entry.app()) {
                Some((_, items)) => items.push(entry),
                None => groups.push((entry.app(), vec![entry])),
            }
        }
        groups
    }

    /// The notes listed, by id, in the order the center shows them.
    pub(crate) fn listed_ids(&self) -> Vec<u32> {
        self.groups()
            .into_iter()
            .flat_map(|(_, items)| items.into_iter().map(|e| e.note.id))
            .collect()
    }

    /// [`Self::groups`] as they stood when `held` was taken: the same notes
    /// in the same order, each as it is now, less any dealt with since. The
    /// count is of notes that came after.
    pub(crate) fn groups_held(&self, held: Option<&[u32]>) -> (Vec<(&str, Vec<&Entry>)>, usize) {
        let Some(held) = held else {
            return (self.groups(), 0);
        };
        let mut groups: Vec<(&str, Vec<&Entry>)> = Vec::new();
        for entry in held
            .iter()
            .filter_map(|&id| self.history().find(|e| e.note.id == id))
        {
            match groups.iter_mut().find(|(app, _)| *app == entry.app()) {
                Some((_, items)) => items.push(entry),
                None => groups.push((entry.app(), vec![entry])),
            }
        }
        let new = self
            .history()
            .filter(|e| !held.contains(&e.note.id))
            .count();
        (groups, new)
    }

    /// Toasts with a place on screen, newest first, leaving ones included.
    pub(crate) fn toasts(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|e| e.toast.as_ref().is_some_and(|t| t.shown.is_some()))
    }

    pub(crate) fn waiting(&self) -> usize {
        self.entries.iter().filter(|e| e.waiting()).count()
    }

    pub fn unread(&self) -> u32 {
        let new = self.history().filter(|e| e.order > self.seen).count();
        u32::try_from(new).unwrap_or(u32::MAX)
    }

    /// The center is being looked at: nothing is unread and no toast is due.
    pub(crate) fn seen_all(&mut self) -> Commands {
        self.seen = self.arrivals;
        let mut commands = Vec::new();
        for entry in &mut self.entries {
            if entry.toast.take().is_some() && entry.note.transient {
                entry.kept = false;
                commands.push(close(entry.note.id, CloseReason::Expired));
            }
        }
        self.forget_gone();
        commands
    }

    pub(crate) fn set_reduce_motion(&mut self, reduce_motion: bool, now: Instant) {
        self.reduce_motion = reduce_motion;
        for entry in &mut self.entries {
            if let Some(shown) = entry.toast.as_mut().and_then(|t| t.shown.as_mut()) {
                shown.presence.set_reduce_motion(reduce_motion, now);
            }
        }
    }

    /// A new notification, or an update of one already here. `watched` means
    /// the center is open.
    pub(crate) fn receive(&mut self, note: Notification, watched: bool, now: Instant) -> Commands {
        let id = note.id;
        let at = self.entries.iter().position(|e| e.note.id == id);
        let old = at.map(|i| self.entries.remove(i));
        // An update of a toast on screen stays where it is.
        let place = at
            .filter(|_| old.as_ref().is_some_and(|o| o.on_screen(now).is_some()))
            .unwrap_or(0);
        self.arrivals += 1;
        let mut entry = Entry {
            note,
            arrived: now,
            order: self.arrivals,
            kept: true,
            toast: None,
        };
        // A ringing call gets through, like anything critical.
        let quiet = self.quiet.contains(entry.app());
        let pops = !quiet && (entry.critical() || entry.call() || (!self.dnd && !watched));
        if pops {
            // An update keeps its place on screen and restarts the clock.
            let mut shown = old.and_then(|o| o.toast).and_then(|t| t.shown);
            if let Some(shown) = &mut shown {
                shown.presence.show(now);
                shown.due = (!entry.sticky()).then(|| now + TOAST_TIMEOUT);
                shown.held = shown.held.map(|_| now);
            }
            entry.toast = Some(Toast {
                shown,
                leaving: false,
            });
        }
        let mut commands = Vec::new();
        if entry.note.transient && !pops {
            commands.push(close(id, CloseReason::Expired));
        } else {
            if watched {
                self.seen = self.arrivals;
            }
            self.entries.insert(place, entry);
        }
        commands.extend(self.trim());
        self.promote(now);
        commands
    }

    fn trim(&mut self) -> Commands {
        let mut commands = Vec::new();
        while self.history().count() > HISTORY {
            if let Some(i) = self.entries.iter().rposition(|e| e.kept) {
                commands.push(close(self.entries.remove(i).note.id, CloseReason::Expired));
            }
        }
        commands
    }

    /// The sender took it back.
    pub(crate) fn withdraw(&mut self, id: u32, now: Instant) {
        self.remove(id, now);
    }

    /// Out of history; its toast, if any, leaves.
    fn remove(&mut self, id: u32, now: Instant) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.note.id == id) {
            entry.kept = false;
        }
        self.replies.remove(&id);
        self.retire(id, now);
        self.forget_gone();
    }

    fn retire(&mut self, id: u32, now: Instant) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.note.id == id) else {
            return;
        };
        match entry.toast.as_mut() {
            Some(toast) if toast.shown.is_some() => {
                toast.leaving = true;
                if let Some(shown) = &mut toast.shown {
                    shown.presence.dismiss(now);
                }
            }
            _ => entry.toast = None,
        }
        self.promote(now);
    }

    /// Take a toast off screen. It stays in the center, unless its sender said
    /// it is not worth keeping.
    fn expire(&mut self, id: u32, now: Instant) -> Commands {
        let transient = self.get(id).is_some_and(|e| e.note.transient);
        if transient {
            self.remove(id, now);
            vec![close(id, CloseReason::Expired)]
        } else {
            self.retire(id, now);
            self.forget_gone();
            Vec::new()
        }
    }

    pub(crate) fn dismiss(&mut self, id: u32, now: Instant) -> Commands {
        if !self.get(id).is_some_and(|e| e.kept) {
            return Vec::new();
        }
        self.remove(id, now);
        vec![close(id, CloseReason::Dismissed)]
    }

    pub(crate) fn clear(&mut self, app: &str, now: Instant) -> Commands {
        let ids: Vec<u32> = self
            .history()
            .filter(|e| e.app() == app)
            .map(|e| e.note.id)
            .collect();
        ids.into_iter()
            .flat_map(|id| self.dismiss(id, now))
            .collect()
    }

    /// A click on the card: the app's default action, or just done with it.
    pub(crate) fn activate(&mut self, id: u32, now: Instant) -> Commands {
        if self.get(id).is_some_and(|e| e.note.default_action) {
            self.answer(id, Command::InvokeAction(id, "default".to_owned()), now)
        } else {
            self.dismiss(id, now)
        }
    }

    /// Send an action or reply; a notification that is not resident is then
    /// finished with.
    pub(crate) fn answer(&mut self, id: u32, answer: Command, now: Instant) -> Commands {
        let Some(entry) = self.get(id).filter(|e| e.kept) else {
            return Vec::new();
        };
        let mut commands = vec![answer];
        if entry.note.resident {
            self.retire(id, now);
        } else {
            commands.extend(self.dismiss(id, now));
        }
        commands
    }

    /// The newest toasts take the places on screen; older ones wait as a
    /// count and start their clocks again when they are back.
    fn promote(&mut self, now: Instant) {
        let mut taken = 0;
        for entry in &mut self.entries {
            let due = (!entry.sticky()).then(|| now + TOAST_TIMEOUT);
            let Some(toast) = entry.toast.as_mut().filter(|t| !t.leaving) else {
                continue;
            };
            if taken >= VISIBLE_TOASTS {
                toast.shown = None;
                continue;
            }
            toast.shown.get_or_insert_with(|| Shown {
                presence: Presence::entering(self.reduce_motion, now),
                due,
                held: None,
            });
            taken += 1;
        }
    }

    /// The pointer is over a toast: its clock stops until it leaves.
    pub(crate) fn hold(&mut self, id: u32, held: bool, now: Instant) {
        let shown = self
            .entries
            .iter_mut()
            .find(|e| e.note.id == id)
            .and_then(|e| e.toast.as_mut()?.shown.as_mut());
        let Some(shown) = shown else {
            return;
        };
        if held {
            shown.held.get_or_insert(now);
        } else if let Some(since) = shown.held.take() {
            let pause = now.saturating_duration_since(since);
            shown.due = shown.due.map(|due| due + pause);
        }
    }

    /// A half-typed reply must not time out from under its writer.
    fn typing(&self, id: u32) -> bool {
        self.replies.get(&id).is_some_and(|r| !r.value.is_empty())
    }

    /// Time out what is due and drop what has finished leaving.
    pub(crate) fn tick(&mut self, now: Instant) -> Commands {
        let due: Vec<u32> = self
            .entries
            .iter()
            .filter(|e| !self.typing(e.note.id))
            .filter(|e| {
                e.toast.as_ref().is_some_and(|t| {
                    !t.leaving
                        && t.shown.as_ref().is_some_and(|s| {
                            s.held.is_none() && s.due.is_some_and(|due| due <= now)
                        })
                })
            })
            .map(|e| e.note.id)
            .collect();
        let commands = due
            .into_iter()
            .flat_map(|id| self.expire(id, now))
            .collect();
        for entry in &mut self.entries {
            let gone = entry.toast.as_ref().is_some_and(|t| {
                t.leaving && t.shown.as_ref().is_none_or(|s| s.presence.is_settled(now))
            });
            if gone {
                entry.toast = None;
            }
        }
        self.forget_gone();
        self.promote(now);
        commands
    }

    fn forget_gone(&mut self) {
        self.entries.retain(|e| e.kept || e.toast.is_some());
    }

    /// When [`Self::tick`] next has something to do.
    pub(crate) fn next_tick(&self, now: Instant) -> Option<Duration> {
        let toasts = self.entries.iter().filter_map(|e| {
            let toast = e.toast.as_ref()?;
            if toast.leaving {
                return Some(REAP_INTERVAL);
            }
            let shown = toast.shown.as_ref()?;
            if shown.held.is_some() || self.typing(e.note.id) {
                return None;
            }
            let due = shown.due?;
            Some(due.saturating_duration_since(now))
        });
        toasts.min()
    }

    pub(crate) fn is_animating(&self, now: Instant) -> bool {
        self.entries.iter().any(|e| {
            e.toast
                .as_ref()
                .and_then(|t| t.shown.as_ref())
                .is_some_and(|s| !s.presence.is_settled(now))
        })
    }

    pub(crate) fn has_toasts(&self) -> bool {
        self.toasts().next().is_some()
    }

    /// Whether any toast on screen takes a typed reply.
    pub(crate) fn wants_keyboard(&self) -> bool {
        self.toasts().any(|e| e.note.reply_placeholder.is_some())
    }

    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }
}

fn close(id: u32, reason: CloseReason) -> Command {
    Command::CloseNotification(id, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32) -> Notification {
        Notification {
            id,
            app_name: "Chat".to_owned(),
            summary: format!("n{id}"),
            ..Notification::default()
        }
    }

    fn showing(inbox: &Inbox) -> Vec<u32> {
        inbox.toasts().map(|e| e.note.id).collect()
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    /// Run the clock until the leaving toasts are gone.
    fn settle(inbox: &mut Inbox, at: Instant) -> Commands {
        let commands = inbox.tick(at);
        let _ = inbox.tick(at + secs(3));
        commands
    }

    #[test]
    fn the_newest_four_show_the_rest_wait_and_all_are_kept() {
        let t = Instant::now();
        let mut inbox = Inbox::default();
        for id in 1..=6 {
            let _ = inbox.receive(note(id), false, t);
        }
        assert_eq!(showing(&inbox), [6, 5, 4, 3]);
        assert_eq!((inbox.waiting(), inbox.history().count()), (2, 6));
        assert_eq!(settle(&mut inbox, t + secs(6)), []);
        assert_eq!(showing(&inbox), [2, 1]);
        assert_eq!(inbox.history().count(), 6);
    }

    #[test]
    fn a_call_rings_through_do_not_disturb_until_answered() {
        let t = Instant::now();
        let mut inbox = Inbox {
            dnd: true,
            ..Inbox::default()
        };
        let call = Notification {
            category: Some("call.incoming".to_owned()),
            ..note(1)
        };
        let _ = inbox.receive(call, false, t);
        assert_eq!(settle(&mut inbox, t + secs(600)), []);
        assert_eq!(showing(&inbox), [1]);
    }

    #[test]
    fn hovering_stops_the_clock() {
        let t = Instant::now();
        let mut inbox = Inbox::default();
        let _ = inbox.receive(note(1), false, t);
        let _ = inbox.receive(note(2), false, t);
        inbox.hold(1, true, t + secs(2));
        // Only the one under the pointer stays.
        let _ = settle(&mut inbox, t + secs(60));
        assert_eq!(showing(&inbox), [1]);
        assert_eq!(inbox.next_tick(t + secs(60)), None);
        inbox.hold(1, false, t + secs(60));
        assert_eq!(inbox.next_tick(t + secs(60)), Some(secs(4)));
    }

    #[test]
    fn quiet_hours_let_only_critical_through() {
        let t = Instant::now();
        let mut inbox = Inbox {
            dnd: true,
            ..Inbox::default()
        };
        let _ = inbox.receive(note(1), false, t);
        let urgent = Notification {
            urgency: Urgency::Critical,
            ..note(2)
        };
        let _ = inbox.receive(urgent, false, t);
        assert_eq!(showing(&inbox), [2]);
        let _ = settle(&mut inbox, t + secs(60));
        assert_eq!(showing(&inbox), [2], "critical never times out");
        assert_eq!(inbox.history().count(), 2);
    }

    #[test]
    fn transient_ones_are_closed_instead_of_kept() {
        let t = Instant::now();
        let mut inbox = Inbox::default();
        let passing = Notification {
            transient: true,
            ..note(1)
        };
        let _ = inbox.receive(passing, false, t);
        assert_eq!(
            settle(&mut inbox, t + secs(6)),
            [close(1, CloseReason::Expired)]
        );
        assert_eq!(inbox.history().count(), 0);
    }

    #[test]
    fn answering_finishes_unless_resident() {
        let t = Instant::now();
        let mut inbox = Inbox::default();
        let _ = inbox.receive(note(1), false, t);
        let stays = Notification {
            resident: true,
            default_action: true,
            ..note(2)
        };
        let _ = inbox.receive(stays, false, t);
        assert_eq!(
            inbox.activate(2, t),
            [Command::InvokeAction(2, "default".to_owned())]
        );
        assert_eq!(inbox.activate(1, t), [close(1, CloseReason::Dismissed)]);
        assert_eq!(inbox.history().map(|e| e.note.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn unread_counts_what_the_center_has_not_shown() {
        let t = Instant::now();
        let mut inbox = Inbox::default();
        let _ = inbox.receive(note(1), false, t);
        assert_eq!(inbox.unread(), 1);
        let _ = inbox.seen_all();
        assert_eq!(inbox.unread(), 0);
        let _ = inbox.receive(note(2), true, t);
        assert_eq!(inbox.unread(), 0);
        assert_eq!(showing(&inbox), Vec::<u32>::new());
    }
}

//! The power menu, after `Power.dc.html`: a greeting, one connected group of
//! actions where the focused one grows into a pill, and a countdown before
//! anything that ends the session. Always dark.

use std::time::{Duration, Instant};
use triton_engine::ui::ClickHandler;

use triton_design::color::{Scheme, Variant};
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::{self, power as m};
use triton_design::motion::{Easing, Motion};
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, Key, NodeKey, Rgba, SubtreeTransform, Transition, ViewContext, box_, col, icon,
    measure_tree, row, text,
};
use triton_kit::Theme;
use triton_kit::{
    Button, ButtonSize, ButtonTone, CapPart, KeyHint, PowerCellTone, PowerItem, SegmentedItem,
    SegmentedStyle, button, power_menu, segmented, wavy_ring,
};
use triton_services::{
    Command, Inhibitor, RestartInto, RestartTarget, SessionAction, SessionCaps, SystemState,
};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::presence;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// How long a session-ending action waits to be cancelled.
pub const COUNTDOWN: Duration = Duration::from_secs(5);

/// Holding a session-ending choice this long does it at once; letting go
/// sooner starts the countdown (dux-shell's `powerActionHoldDuration`).
pub const HOLD: Duration = Duration::from_millis(500);

/// The screen dimming as the menu arrives, and its parts coming in over it:
/// the clock each part eases along on its own slice, so it runs linearly.
pub(super) const DIM_IN: Transition = Transition::tween(
    Duration::from_millis(metric::power::DIM_MS as u64),
    Easing::OUT_STRONG,
);
const PARTS_IN: Transition = Transition::tween(
    Duration::from_millis(metric::power::PARTS_MS as u64),
    Easing::Linear,
);

const ORDER: [SessionAction; 5] = [
    SessionAction::Lock,
    SessionAction::Suspend,
    SessionAction::LogOut,
    SessionAction::Restart,
    SessionAction::PowerOff,
];

/// The actions this session offers, in the group's order.
fn actions(caps: SessionCaps) -> Vec<SessionAction> {
    ORDER
        .into_iter()
        .filter(|action| match action {
            SessionAction::Lock => caps.lock,
            SessionAction::Suspend => caps.suspend,
            SessionAction::LogOut => caps.log_out,
            SessionAction::Restart => caps.restart,
            SessionAction::PowerOff => caps.power_off,
        })
        .collect()
}

struct Looks {
    label: &'static str,
    glyph: Icon,
    /// The heading while counting down; `None` runs at once.
    countdown: Option<&'static str>,
}

fn looks(action: SessionAction) -> Looks {
    let (label, glyph, countdown) = match action {
        SessionAction::Lock => ("Lock", Icon::Lock, None),
        SessionAction::LogOut => ("Log out", Icon::Logout, Some("Logging out")),
        SessionAction::Restart => ("Restart", Icon::RestartAlt, Some("Restarting")),
        SessionAction::PowerOff => ("Shut down", Icon::PowerSettingsNew, Some("Shutting down")),
        SessionAction::Suspend => ("Sleep", Icon::Bedtime, None),
    };
    Looks {
        label,
        glyph,
        countdown,
    }
}

/// Who is greeted, read once as the menu opens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Greeting {
    pub headline: String,
    pub uptime: String,
}

impl Greeting {
    /// The greeting for `now`. The fake backend greets the same way every time.
    pub(crate) fn read(state: &ShellState, now: Instant) -> Self {
        if state.backend != crate::state::BackendMode::RealServices {
            let uptime = Duration::from_hours(3 * 24 + 4);
            return Self::new(21, Some(uptime));
        }
        // A small read of a virtual file; nothing that can stall.
        let uptime = std::fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok())
            .map(Duration::from_secs_f64);
        Self::new(state.clock.local_hour(now), uptime)
    }

    pub(crate) fn new(hour: u8, uptime: Option<Duration>) -> Self {
        let headline = match hour {
            5..12 => "Good morning",
            12..18 => "Good afternoon",
            _ => "Good evening",
        };
        Self {
            headline: headline.to_owned(),
            uptime: uptime.map_or_else(String::new, uptime_label),
        }
    }
}

fn plural(count: u64, unit: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s}")
}

/// `Up 3 days, 4 hours`.
fn uptime_label(uptime: Duration) -> String {
    let minutes = uptime.as_secs() / 60;
    let (days, hours) = (minutes / 60 / 24, minutes / 60 % 24);
    match (days, hours) {
        (0, 0) => format!("Up {}", plural(minutes, "minute")),
        (0, _) => format!("Up {}", plural(hours, "hour")),
        _ => format!("Up {}, {}", plural(days, "day"), plural(hours, "hour")),
    }
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub greeting: Greeting,
    /// The focused action.
    pub focused: usize,
    /// The action counting down, and since when.
    pub pending: Option<(SessionAction, Instant)>,
    /// The choice being held down, and since when.
    pub holding: Option<(SessionAction, Instant)>,
    /// Where a restart goes: 0 is the usual system, else that many into
    /// the offered targets.
    pub restart_into: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerMsg {
    Key(KeyPress),
    /// A choice was clicked.
    Choose(SessionAction),
    /// A choice was pressed (`true`) or let go.
    Hold(SessionAction, bool),
    /// A key was let go.
    KeyUp(Key),
    /// Restart into the usual system (0) or an offered target.
    RestartInto(usize),
    /// Stop the countdown.
    Cancel,
    /// A click beside everything.
    Backdrop,
}

impl State {
    /// Open with `action` focused; it still takes a press to run it.
    pub(crate) fn focus(&mut self, action: SessionAction, caps: SessionCaps) {
        self.focused = actions(caps).iter().position(|a| *a == action).unwrap_or(0);
    }

    pub(crate) fn update(
        &mut self,
        message: PowerMsg,
        system: &SystemState,
        now: Instant,
    ) -> Vec<Effect> {
        let caps = system.session;
        match message {
            PowerMsg::Key(press) => self.key(&press, system, now),
            PowerMsg::Choose(action) => self.confirm(action, system, now),
            PowerMsg::Hold(action, true) => self.press(action, system, now),
            PowerMsg::Hold(_, false) => self.release(now),
            PowerMsg::KeyUp(Key::Enter | Key::Space) => self.release(now),
            PowerMsg::KeyUp(_) => Vec::new(),
            PowerMsg::RestartInto(index) => {
                if self.pending.is_none() && index <= system.restart_targets.len() {
                    self.restart_into = index;
                    self.focus(SessionAction::Restart, caps);
                }
                Vec::new()
            }
            PowerMsg::Cancel => self.stop(),
            PowerMsg::Backdrop if self.pending.is_some() => self.stop(),
            PowerMsg::Backdrop => vec![Effect::Close],
        }
    }

    /// `Esc`: stop a countdown or a hold before leaving.
    pub(crate) fn back(&mut self) -> Option<Vec<Effect>> {
        (self.pending.is_some() || self.holding.is_some()).then(|| self.stop())
    }

    pub(crate) fn stop(&mut self) -> Vec<Effect> {
        let held = self.holding.take().is_some();
        if self.pending.take().is_some() || held {
            vec![Effect::Countdown(None)]
        } else {
            Vec::new()
        }
    }

    /// Do it: a restart goes where it was pointed.
    fn run(&self, action: SessionAction, system: &SystemState) -> Vec<Effect> {
        let target = (action == SessionAction::Restart)
            .then(|| {
                system
                    .restart_targets
                    .get(self.restart_into.checked_sub(1)?)
            })
            .flatten();
        let effect = match target {
            Some(target) => Effect::Service(Command::RestartInto(target.into.clone())),
            None => Effect::Session(action),
        };
        vec![effect, Effect::Close]
    }

    /// A click or a tap of Enter: what ends the session counts down first.
    fn confirm(
        &mut self,
        action: SessionAction,
        system: &SystemState,
        now: Instant,
    ) -> Vec<Effect> {
        if self.pending.is_some() {
            return Vec::new();
        }
        self.focus(action, system.session);
        if looks(action).countdown.is_none() {
            return self.run(action, system);
        }
        self.pending = Some((action, now));
        vec![Effect::Countdown(Some(COUNTDOWN))]
    }

    /// Pressed: what ends the session is held to do it at once.
    fn press(&mut self, action: SessionAction, system: &SystemState, now: Instant) -> Vec<Effect> {
        if self.pending.is_some() || self.holding.is_some() {
            return Vec::new();
        }
        if looks(action).countdown.is_none() {
            return self.confirm(action, system, now);
        }
        self.focus(action, system.session);
        self.holding = Some((action, now));
        vec![Effect::Countdown(Some(HOLD))]
    }

    /// Let go before the hold was up: count down instead.
    fn release(&mut self, now: Instant) -> Vec<Effect> {
        let Some((action, _)) = self.holding.take() else {
            return Vec::new();
        };
        self.pending = Some((action, now));
        vec![Effect::Countdown(Some(COUNTDOWN))]
    }

    /// The hold, or the countdown, ran out.
    pub(crate) fn elapsed(&mut self, system: &SystemState) -> Vec<Effect> {
        match self.holding.take().or_else(|| self.pending.take()) {
            Some((action, _)) => self.run(action, system),
            None => Vec::new(),
        }
    }

    fn key(&mut self, press: &KeyPress, system: &SystemState, now: Instant) -> Vec<Effect> {
        let caps = system.session;
        // Enter repeats while held.
        if self.holding.is_some() && matches!(press.key, Key::Enter | Key::Space) {
            return Vec::new();
        }
        // Any other key stops a countdown or a hold.
        if self.pending.is_some() || self.holding.is_some() {
            return self.stop();
        }
        let offered = actions(caps);
        let last = offered.len().saturating_sub(1);
        match press.key {
            Key::Left | Key::Char('h') => self.focused = self.focused.saturating_sub(1),
            Key::Tab if press.shift => self.focused = self.focused.saturating_sub(1),
            Key::Right | Key::Tab | Key::Char('l') => {
                self.focused = (self.focused + 1).min(last);
            }
            Key::Enter | Key::Space => {
                if let Some(action) = offered.get(self.focused) {
                    return self.press(*action, system, now);
                }
            }
            // Where a restart goes, while Restart is focused.
            Key::Up | Key::Down
                if offered.get(self.focused) == Some(&SessionAction::Restart)
                    && !system.restart_targets.is_empty() =>
            {
                let count = system.restart_targets.len() + 1;
                self.restart_into = if press.key == Key::Down {
                    (self.restart_into + 1) % count
                } else {
                    (self.restart_into + count - 1) % count
                };
            }
            Key::Char(digit @ '1'..='9') => {
                let index = digit as usize - '1' as usize;
                if index <= last {
                    self.focused = index;
                }
            }
            _ => {}
        }
        Vec::new()
    }
}

fn send(message: PowerMsg) -> ClickHandler<ShellMessage> {
    ClickHandler::new(move || ShellMessage::Power(message.clone()))
}

fn dark(theme: &Theme) -> Theme {
    match theme.variant {
        Variant::Dark => *theme,
        Variant::Light => Theme {
            scheme: Scheme::reference(Variant::Dark),
            variant: Variant::Dark,
        },
    }
}

pub(crate) fn scrim() -> Rgba {
    Rgba::new(m::SCRIM_RED, m::SCRIM_GREEN, m::SCRIM_BLUE, m::SCRIM_ALPHA)
}

/// One part's entrance: from `offset` below and `scale`, over its own slice
/// (`from..to`) of the arrival `clock`.
fn arrive(
    part: Element<ShellMessage>,
    clock: f32,
    (from, to): (f32, f32),
    offset: f32,
    scale: f32,
) -> Element<ShellMessage> {
    let t = ((clock - from) / (to - from)).clamp(0.0, 1.0);
    let eased = Easing::OUT_STRONG.eval(t);
    if eased >= 1.0 {
        return part;
    }
    part.transform(
        SubtreeTransform::scaling(scale + (1.0 - scale) * eased)
            .translated(0.0, offset * (1.0 - eased))
            .with_opacity(eased),
    )
}

pub(crate) fn card(
    view: &State,
    open: bool,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Card {
    let theme = dark(&state.theme);
    let (width, height) = ctx.logical_size;
    // The menu and the countdown take turns; the one coming in fades up.
    let counting = view.pending.is_some();
    let swap = ctx.anim.animate(
        "power-swap",
        if counting { 1.0 } else { 0.0 },
        Motion::ENTER,
    );
    let body = match view.pending {
        Some((action, since)) => {
            let into = view
                .restart_into
                .checked_sub(1)
                .and_then(|i| state.system.restart_targets.get(i));
            countdown(&countdown_title(action, into), since, &theme, ctx).transform(
                SubtreeTransform::scaling(0.96 + 0.04 * swap).with_opacity(swap.clamp(0.0, 1.0)),
            )
        }
        None => {
            // Leaving is a plain fade of the whole menu, so the clock stays in.
            let clock = if state.prefs.reduce_motion {
                1.0
            } else {
                presence::surface_with(ctx, "power-parts", true, PARTS_IN, PARTS_IN)
            };
            let clock = if open { clock } else { 1.0 };
            menu(view, clock, &state.system, &theme, ctx).opacity((1.0 - swap).clamp(0.0, 1.0))
        }
    };
    let element = col()
        .id(NodeKey::named("power-menu"))
        .size(width as f32, height as f32)
        .items_center()
        .justify_center()
        .child(body);
    Card {
        element,
        // The countdown says its own way out.
        hints: match view.pending {
            None => hints(view, &state.system),
            Some(_) => Vec::new(),
        },
        placement: Placement::Fill,
        backdrop: ShellMessage::Power(PowerMsg::Backdrop),
        on_key: Box::new(|press: &KeyPress| {
            Some(ShellMessage::Power(PowerMsg::Key(press.clone())))
        }),
    }
}

fn hints(view: &State, system: &SystemState) -> Vec<KeyHint> {
    let arrows = [
        CapPart::Glyph(Icon::ArrowBack),
        CapPart::Glyph(Icon::ArrowForward),
    ];
    let offered = actions(system.session);
    let choosing = offered.get(view.focused) == Some(&SessionAction::Restart)
        && !system.restart_targets.is_empty();
    let into = choosing.then(|| {
        KeyHint::new(
            &[
                CapPart::Glyph(Icon::ArrowUpward),
                CapPart::Glyph(Icon::ArrowDownward),
            ],
            "Restart into",
        )
    });
    let jump = match offered.len() {
        2 => "1–2",
        3 => "1–3",
        4 => "1–4",
        _ => "1–5",
    };
    let mut hints = vec![
        KeyHint::new(&arrows, "Move"),
        KeyHint::new(&[CapPart::Glyph(Icon::KeyboardReturn)], "Choose"),
    ];
    hints.extend(into);
    hints.push(KeyHint::new(&[CapPart::Word(jump)], "Jump"));
    hints.push(KeyHint::new(&[CapPart::Word("Esc")], "Cancel"));
    hints
}

/// Who else is signed in, in one line (GNOME's end-session dialog).
fn others_line(others: &[String]) -> Option<String> {
    match others {
        [] => None,
        [one] => Some(format!("{one} is still signed in")),
        many => Some(format!(
            "{} others are signed in · {}",
            many.len(),
            many.join(", ")
        )),
    }
}

/// Who is holding off shutdown, in one line.
fn blocker_line(blockers: &[Inhibitor]) -> Option<String> {
    match blockers {
        [] => None,
        [one] => Some(format!("{} is blocking this · {}", one.who, one.why)),
        many => {
            let names: Vec<&str> = many.iter().map(|b| b.who.as_str()).take(3).collect();
            let more = if many.len() > 3 { " and more" } else { "" };
            Some(format!(
                "{} apps are blocking this · {}{more}",
                many.len(),
                names.join(", ")
            ))
        }
    }
}

/// Shown only when it changes what choosing the focused action does.
fn note(glyph: Icon, line: String, theme: &Theme) -> Element<ShellMessage> {
    let s = &theme.scheme;
    row()
        .items_center()
        .gap(m::HINT_GAP)
        .max_w(m::NOTE_MAX)
        .px(m::NOTE_PAD)
        .h(m::NOTE_HEIGHT)
        .rounded(m::NOTE_HEIGHT / 2.0)
        // It sits on the Thick group: no glass on glass.
        .bg(theme.veil())
        .child(icon(
            glyph,
            IconStyle::Filled,
            SIZE.icon_s,
            Rgba::from_color(s.tertiary),
        ))
        .child(
            row()
                .min_w(0.0)
                .child(text(line, TypeStyle::BODY_M, Rgba::from_color(s.on_surface)).truncate()),
        )
}

fn menu(
    view: &State,
    clock: f32,
    system: &SystemState,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let caps = system.session;
    let ends = actions(caps)
        .get(view.focused)
        .is_some_and(|action| matches!(action, SessionAction::Restart | SessionAction::PowerOff));
    let blockers = blocker_line(&system.blockers);
    let others = others_line(&system.others);
    let restarting = actions(caps).get(view.focused) == Some(&SessionAction::Restart);
    let held = view.holding.map_or(0.0, |(_, since)| {
        // The fill follows the hold.
        ctx.anim.request_continuous_frame();
        ctx.now.saturating_duration_since(since).as_secs_f32() / HOLD.as_secs_f32()
    });
    let items = actions(caps)
        .into_iter()
        .map(|action| {
            let looks = looks(action);
            let holds = looks.countdown.is_some();
            PowerItem {
                icon: looks.glyph,
                label: looks.label.to_owned(),
                hint: Some(
                    if holds {
                        "Hold to skip the wait"
                    } else {
                        "Press Enter"
                    }
                    .to_owned(),
                ),
                tone: match action {
                    SessionAction::Lock => PowerCellTone::Primary,
                    SessionAction::Suspend | SessionAction::LogOut => PowerCellTone::Secondary,
                    SessionAction::Restart | SessionAction::PowerOff => PowerCellTone::Tertiary,
                },
                on_click: (!holds).then(|| send(PowerMsg::Choose(action))),
                on_hold: holds.then(|| {
                    Box::new(move |down| ShellMessage::Power(PowerMsg::Hold(action, down)))
                        as Box<dyn Fn(bool) -> ShellMessage>
                }),
                held: if view.holding.is_some_and(|(a, _)| a == action) {
                    held
                } else {
                    0.0
                },
            }
        })
        .collect();
    let group = power_menu(
        NodeKey::named("power-actions"),
        view.focused,
        theme,
        ctx.anim,
        items,
    );
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    let heading = col()
        .items_center()
        .gap(m::TEXT_GAP)
        .child(text(
            view.greeting.headline.clone(),
            TypeStyle::DISPLAY,
            Rgba::from_color(theme.scheme.on_surface),
        ))
        .child(text(
            view.greeting.uptime.clone(),
            TypeStyle::TITLE_L,
            quiet,
        ));
    col()
        .items_center()
        .gap(m::SECTION)
        .child(arrive(heading, clock, (0.1, 0.7), -24.0, 1.0))
        .child(arrive(group, clock, (0.15, 0.85), 32.0, 0.92))
        .child_opt(unfold(
            "power-targets",
            restarting,
            targets(view.restart_into, &system.restart_targets, theme),
            ctx,
        ))
        .child_opt(unfold(
            "power-others",
            ends,
            others.map(|line| note(Icon::Person, line, theme)),
            ctx,
        ))
        .child_opt(unfold(
            "power-blockers",
            ends,
            blockers.map(|line| note(Icon::Warning, line, theme)),
            ctx,
        ))
}

/// `part` under the actions while `shown`, opening out and folding away
/// again, so the centred menu glides to make room instead of jumping. It
/// takes the gap above it as it opens.
fn unfold(
    key: &'static str,
    shown: bool,
    part: Option<Element<ShellMessage>>,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    let part = part?;
    let p = ctx.anim.presence(key, shown, Motion::ENTER, Motion::EXIT);
    if !p.mounted {
        return None;
    }
    let (_, height) = measure_tree(&part, (None, None), ctx.text);
    let open = (height + m::SECTION) * p.progress;
    Some(
        col()
            .h(open)
            .m(Edges::new(-m::SECTION, 0.0, 0.0, 0.0))
            .items_center()
            .justify_end()
            .clip()
            .opacity(p.progress)
            .child(part.flex_shrink(0.0)),
    )
}

/// Where a restart goes, when anywhere else is offered: one connected
/// group, the usual system first.
fn targets(
    chosen: usize,
    offered: &[RestartTarget],
    theme: &Theme,
) -> Option<Element<ShellMessage>> {
    if offered.is_empty() {
        return None;
    }
    let first = SegmentedItem {
        icon: Some(Icon::RestartAlt),
        label: Some("This system".to_owned()),
        on_click: Some(send(PowerMsg::RestartInto(0))),
    };
    let rest = offered.iter().enumerate().map(|(i, target)| SegmentedItem {
        icon: Some(match target.into {
            RestartInto::Firmware => Icon::Memory,
            RestartInto::Loader(_) | RestartInto::Efi(_) => Icon::DeveloperBoard,
        }),
        label: Some(target.label.clone()),
        on_click: Some(send(PowerMsg::RestartInto(i + 1))),
    });
    let group = segmented(
        NodeKey::named("power-into"),
        SegmentedStyle::Veil,
        Some(chosen),
        theme,
        std::iter::once(first).chain(rest).collect(),
    );
    Some(
        col()
            .items_center()
            .gap(m::HINT_GAP)
            .child(text(
                "Restart into",
                TypeStyle::LABEL_L,
                Rgba::from_color(theme.scheme.on_surface_variant),
            ))
            // As wide as its targets, centred even when wider than the screen.
            .child(row().flex_shrink(0.0).child(group)),
    )
}

/// What the countdown says it is doing.
fn countdown_title(action: SessionAction, into: Option<&RestartTarget>) -> String {
    match into {
        Some(target) if action == SessionAction::Restart => {
            format!("Restarting into {}", target.label)
        }
        _ => looks(action).countdown.unwrap_or_default().to_owned(),
    }
}

fn countdown(
    title: &str,
    since: Instant,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let left = COUNTDOWN.saturating_sub(ctx.now.saturating_duration_since(since));
    let share = left.as_secs_f32() / COUNTDOWN.as_secs_f32();
    let ink = Rgba::from_color(theme.scheme.on_surface);
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    // The ring drains while it is watched.
    ctx.anim.request_continuous_frame();
    let ring = box_()
        .size(m::RING, m::RING)
        .items_center()
        .justify_center()
        .child(
            wavy_ring(m::RING, metric::power::RING_STROKE, share, theme, ctx.anim)
                .absolute()
                .inset_xy(0.0, 0.0),
        )
        .child(text(
            left.as_millis().div_ceil(1000).max(1).to_string(),
            TypeStyle::DISPLAY,
            ink,
        ));
    let cancel = button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("power-cancel"),
            label: "Cancel".to_owned(),
            lead_icon: None,
            trail_icon: None,
            tone: ButtonTone::Veil,
            size: ButtonSize::L,
            disabled: false,
            on_click: Some(send(PowerMsg::Cancel)),
        },
    );
    col()
        .items_center()
        .gap(m::CONTENT_GAP)
        .p(Edges::all(RADII.lg))
        .child(ring)
        .child(text(title.to_owned(), TypeStyle::HEADLINE_M, ink))
        .child(
            row()
                .items_center()
                .gap(m::CONTENT_GAP)
                .child(cancel)
                .child(text("or press any key", TypeStyle::BODY_S, quiet)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greetings_follow_the_clock_and_uptime_reads_naturally() {
        let hour = |h| Greeting::new(h, None).headline;
        assert_eq!(hour(5), "Good morning");
        assert_eq!(hour(12), "Good afternoon");
        assert_eq!(hour(2), "Good evening");
        let up = |secs| uptime_label(Duration::from_secs(secs));
        assert_eq!(up(61), "Up 1 minute");
        assert_eq!(up(2 * 3600), "Up 2 hours");
        assert_eq!(up(3 * 86400 + 3600), "Up 3 days, 1 hour");
    }

    fn system() -> SystemState {
        let mut system = triton_services::fake::state();
        system.restart_targets = vec![RestartTarget {
            label: "Firmware setup".to_owned(),
            into: triton_services::RestartInto::Firmware,
        }];
        system
    }

    fn enter(down: bool) -> PowerMsg {
        if down {
            PowerMsg::Key(KeyPress {
                key: Key::Enter,
                utf8: None,
                ctrl: false,
                shift: false,
            })
        } else {
            PowerMsg::KeyUp(Key::Enter)
        }
    }

    #[test]
    fn a_tap_counts_down_and_a_hold_does_it_at_once() {
        let now = Instant::now();
        let system = system();
        let mut menu = State::default();
        menu.focus(SessionAction::PowerOff, system.session);
        // Tap: the countdown.
        assert_eq!(
            menu.update(enter(true), &system, now),
            [Effect::Countdown(Some(HOLD))]
        );
        assert_eq!(
            menu.update(enter(false), &system, now),
            [Effect::Countdown(Some(COUNTDOWN))]
        );
        assert!(menu.pending.is_some());
        let _ = menu.update(PowerMsg::Cancel, &system, now);
        // Hold: the key repeats, then the hold runs out.
        let _ = menu.update(enter(true), &system, now);
        assert!(menu.update(enter(true), &system, now).is_empty());
        assert_eq!(
            menu.elapsed(&system),
            [Effect::Session(SessionAction::PowerOff), Effect::Close]
        );
    }

    #[test]
    fn a_restart_can_go_to_firmware_setup() {
        let now = Instant::now();
        let system = system();
        let mut menu = State::default();
        menu.focus(SessionAction::Restart, system.session);
        let down = PowerMsg::Key(KeyPress {
            key: Key::Down,
            utf8: None,
            ctrl: false,
            shift: false,
        });
        let _ = menu.update(down, &system, now);
        assert_eq!(menu.restart_into, 1);
        let _ = menu.update(PowerMsg::Hold(SessionAction::Restart, true), &system, now);
        assert_eq!(
            menu.elapsed(&system),
            [
                Effect::Service(Command::RestartInto(triton_services::RestartInto::Firmware)),
                Effect::Close
            ]
        );
    }

    #[test]
    fn others_signed_in_are_named() {
        assert_eq!(others_line(&[]), None);
        assert_eq!(
            others_line(&["sam".to_owned()]).as_deref(),
            Some("sam is still signed in")
        );
    }

    #[test]
    fn blockers_are_named_and_counted() {
        let blocker = |who: &str| Inhibitor {
            who: who.to_owned(),
            why: "busy".to_owned(),
        };
        assert_eq!(blocker_line(&[]), None);
        assert_eq!(
            blocker_line(&[blocker("Updater")]).as_deref(),
            Some("Updater is blocking this · busy")
        );
        assert_eq!(
            blocker_line(&["a", "b", "c", "d"].map(blocker)).as_deref(),
            Some("4 apps are blocking this · a, b, c and more")
        );
    }
}

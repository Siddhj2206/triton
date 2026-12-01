//! The power menu, after `Power.dc.html`: a greeting, one connected group of
//! actions where the focused one grows into a pill, and a countdown before
//! anything that ends the session. Always dark.

use std::time::{Duration, Instant};

use triton_design::color::{Scheme, Variant};
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::{self, power as m};
use triton_design::motion::Easing;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, Key, NodeKey, Rgba, SubtreeTransform, Theme, Transition, ViewContext, box_,
    col, icon, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, CapPart, KeyHint, PowerCellTone, PowerItem, button, power_menu,
    wavy_ring,
};
use triton_services::{Command, Inhibitor, SessionAction, SessionCaps, SystemState};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::presence;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// How long a session-ending action waits to be cancelled.
pub const COUNTDOWN: Duration = Duration::from_secs(5);

/// The screen dimming as the menu arrives, and its parts coming in over it.
pub(super) const DIM_IN: Transition = Transition::tween(
    Duration::from_millis(metric::power::DIM_MS as u64),
    Easing::EASE,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerMsg {
    Key(KeyPress),
    /// A choice was clicked.
    Choose(SessionAction),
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
        caps: SessionCaps,
        now: Instant,
    ) -> Vec<Effect> {
        match message {
            PowerMsg::Key(press) => self.key(&press, caps, now),
            PowerMsg::Choose(action) => self.confirm(action, caps, now),
            PowerMsg::Cancel => self.stop(),
            PowerMsg::Backdrop if self.pending.is_some() => self.stop(),
            PowerMsg::Backdrop => vec![Effect::Close],
        }
    }

    pub(crate) fn stop(&mut self) -> Vec<Effect> {
        self.pending
            .take()
            .map_or_else(Vec::new, |_| vec![Effect::Countdown(None)])
    }

    fn confirm(&mut self, action: SessionAction, caps: SessionCaps, now: Instant) -> Vec<Effect> {
        if self.pending.is_some() {
            return Vec::new();
        }
        self.focus(action, caps);
        if looks(action).countdown.is_none() {
            return vec![Effect::Service(Command::Session(action)), Effect::Close];
        }
        self.pending = Some((action, now));
        vec![Effect::Countdown(Some(COUNTDOWN))]
    }

    /// The countdown ran out.
    pub(crate) fn elapsed(&mut self) -> Vec<Effect> {
        self.pending.take().map_or_else(Vec::new, |(action, _)| {
            vec![Effect::Service(Command::Session(action)), Effect::Close]
        })
    }

    fn key(&mut self, press: &KeyPress, caps: SessionCaps, now: Instant) -> Vec<Effect> {
        // Any key stops a countdown.
        if self.pending.is_some() {
            return self.stop();
        }
        let offered = actions(caps);
        let last = offered.len().saturating_sub(1);
        match press.key {
            Key::Escape => return vec![Effect::Close],
            Key::Left | Key::Char('h') => self.focused = self.focused.saturating_sub(1),
            Key::Tab if press.shift => self.focused = self.focused.saturating_sub(1),
            Key::Right | Key::Tab | Key::Char('l') => {
                self.focused = (self.focused + 1).min(last);
            }
            Key::Enter | Key::Space => {
                if let Some(action) = offered.get(self.focused) {
                    return self.confirm(*action, caps, now);
                }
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

fn send(message: PowerMsg) -> Box<dyn Fn() -> ShellMessage> {
    Box::new(move || ShellMessage::Power(message.clone()))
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
    let body = match view.pending {
        Some((action, since)) => countdown(action, since, &theme, ctx),
        None => {
            // Leaving is a plain fade of the whole menu, so the clock stays in.
            let clock = if state.reduce_motion {
                1.0
            } else {
                presence::surface_with(ctx, "power-parts", true, PARTS_IN, PARTS_IN)
            };
            let clock = if open { clock } else { 1.0 };
            menu(view, clock, &state.system, &theme, ctx)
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
            None => hints(&state.system.session),
            Some(_) => Vec::new(),
        },
        placement: Placement::Fill,
        backdrop: ShellMessage::Power(PowerMsg::Backdrop),
        on_key: Box::new(|press: &KeyPress| {
            Some(ShellMessage::Power(PowerMsg::Key(press.clone())))
        }),
    }
}

fn hints(caps: &SessionCaps) -> Vec<KeyHint> {
    let arrows = [
        CapPart::Glyph(Icon::ArrowBack),
        CapPart::Glyph(Icon::ArrowForward),
    ];
    let jump = match actions(*caps).len() {
        2 => "1–2",
        3 => "1–3",
        4 => "1–4",
        _ => "1–5",
    };
    vec![
        KeyHint::new(&arrows, "Move"),
        KeyHint::new(&[CapPart::Glyph(Icon::KeyboardReturn)], "Choose"),
        KeyHint::new(&[CapPart::Word(jump)], "Jump"),
        KeyHint::new(&[CapPart::Word("Esc")], "Cancel"),
    ]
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
fn blocker_note(line: String, theme: &Theme) -> Element<ShellMessage> {
    let s = &theme.scheme;
    row()
        .items_center()
        .gap(m::HINT_GAP)
        .max_w(m::NOTE_MAX)
        .px(m::NOTE_PAD)
        .h(m::NOTE_HEIGHT)
        .rounded(m::NOTE_HEIGHT / 2.0)
        .material(Material::Glass, theme)
        .child(icon(
            Icon::Warning,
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
    let note = blocker_line(&system.blockers).filter(|_| ends);
    let items = actions(caps)
        .into_iter()
        .map(|action| {
            let looks = looks(action);
            PowerItem {
                icon: looks.glyph,
                label: looks.label.to_owned(),
                hint: Some("Press Enter".to_owned()),
                tone: match action {
                    SessionAction::Lock => PowerCellTone::Primary,
                    SessionAction::Suspend | SessionAction::LogOut => PowerCellTone::Secondary,
                    SessionAction::Restart | SessionAction::PowerOff => PowerCellTone::Tertiary,
                },
                on_click: Some(send(PowerMsg::Choose(action))),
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
        .child(arrive(heading, clock, (0.1, 0.75), -40.0, 1.0))
        .child(arrive(group, clock, (0.2, 0.9), 56.0, 0.82))
        .child_opt(note.map(|line| blocker_note(line, theme)))
}

fn countdown(
    action: SessionAction,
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
        .child(text(
            looks(action).countdown.unwrap_or_default(),
            TypeStyle::HEADLINE_M,
            ink,
        ))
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

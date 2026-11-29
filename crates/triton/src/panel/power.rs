//! The power menu, after `Power.dc.html`: a greeting, one connected group of
//! actions where the focused one grows into a pill, and a countdown before
//! anything that ends the session. Always dark.

use std::time::{Duration, Instant};

use triton_design::color::{Scheme, Variant};
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::{self, power as m};
use triton_design::motion::Spring;
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Corners, Edges, Element, Key, NodeKey, Rgba, Theme, ViewContext, box_, col, icon, row, text,
};
use triton_kit::{Button, ButtonSize, ButtonTone, button, key_hint, wavy_ring};
use triton_services::{Command, SessionAction, SessionCaps};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// How long a session-ending action waits to be cancelled.
pub const COUNTDOWN: Duration = Duration::from_secs(5);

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
    pub footer: String,
}

impl Greeting {
    pub(crate) fn new(hour: u8, uptime: Option<Duration>, host: &str) -> Self {
        let headline = match hour {
            5..12 => "Good morning",
            12..18 => "Good afternoon",
            _ => "Good evening",
        };
        let footer = if host.is_empty() || host == "triton" {
            "triton".to_owned()
        } else {
            format!("{host} · triton")
        };
        Self {
            headline: headline.to_owned(),
            uptime: uptime.map_or_else(String::new, uptime_label),
            footer,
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
#[non_exhaustive]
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

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let theme = dark(&state.theme);
    let (width, height) = ctx.logical_size;
    let body = match view.pending {
        Some((action, since)) => countdown(action, since, &theme, ctx),
        None => menu(view, state.system.session, &theme, ctx),
    };
    let footer = row()
        .absolute()
        .inset_xy(
            0.0,
            height as f32 - m::FOOTER - TypeStyle::BODY_S.line_height,
        )
        .w(width as f32)
        .justify_center()
        .child(text(
            view.greeting.footer.clone(),
            TypeStyle::BODY_S,
            Rgba::from_color(theme.scheme.on_surface_variant),
        ));
    let element = col()
        .id(NodeKey::named("power-menu"))
        .size(width as f32, height as f32)
        .items_center()
        .justify_center()
        .child(body)
        .child(footer);
    Card {
        element,
        placement: Placement::Fill,
        backdrop: ShellMessage::Power(PowerMsg::Backdrop),
        on_key: Box::new(|press: &KeyPress| {
            Some(ShellMessage::Power(PowerMsg::Key(press.clone())))
        }),
    }
}

fn menu(
    view: &State,
    caps: SessionCaps,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let offered = actions(caps);
    let last = offered.len().saturating_sub(1);
    let choices: Vec<Element<ShellMessage>> = offered
        .iter()
        .enumerate()
        .map(|(index, &action)| {
            let place = (index == 0, index == last);
            choice(action, view.focused == index, place, theme, ctx)
        })
        .collect();
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    col()
        .items_center()
        .gap(m::SECTION)
        .child(
            col()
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
                )),
        )
        .child(row().gap(m::GAP).children(choices))
        .child(
            row()
                .gap(m::HINT_GAP)
                .child(key_hint(&["←", "→"], "move", theme))
                .child(key_hint(&["Enter"], "confirm", theme))
                .child(key_hint(&["1–5"], "jump", theme))
                .child(key_hint(&["Esc"], "cancel", theme)),
        )
}

/// One action of the group; `place` is `(first, last)`.
fn choice(
    action: SessionAction,
    focused: bool,
    place: (bool, bool),
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let s = &theme.scheme;
    let strong = matches!(action, SessionAction::Restart | SessionAction::PowerOff);
    let (fill, ink) = match action {
        _ if strong && focused => (s.tertiary, s.on_tertiary),
        _ if strong => (s.tertiary_container, s.on_tertiary_container),
        SessionAction::Lock => (s.primary_container, s.on_primary_container),
        _ => (s.secondary_container, s.on_secondary_container),
    };
    let (fill, ink) = (Rgba::from_color(fill), Rgba::from_color(ink));
    let looks = looks(action);
    let key = NodeKey::named(&format!("power-{}", looks.label));
    let end = |outer| {
        if focused || outer {
            m::CELL * 0.5
        } else {
            m::INNER
        }
    };
    let (left, right) = (end(place.0), end(place.1));
    let corners = ctx.anim.corners(
        NodeKey(key.0 ^ 1),
        Corners::each(left, right, right, left),
        Spring::SPATIAL_FAST,
    );
    let width = ctx.anim.spring_px(
        NodeKey(key.0 ^ 2),
        if focused { m::EXPANDED } else { m::CELL },
        Spring::SPATIAL_FAST,
    );
    let content = if focused {
        row()
            .items_center()
            .gap(m::CONTENT_GAP)
            .child(icon(looks.glyph, IconStyle::Filled, m::ICON_FOCUSED, ink))
            .child(
                col()
                    .child(text(looks.label, TypeStyle::HEADLINE_M, ink))
                    .child(text("Press Enter", TypeStyle::BODY_S, ink)),
            )
    } else {
        col()
            .items_center()
            .gap(m::TEXT_GAP)
            .child(icon(looks.glyph, IconStyle::Outlined, m::ICON, ink))
            .child(text(looks.label, TypeStyle::LABEL_L, ink))
    };
    row()
        .id(key)
        .size(width, m::CELL)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .clip()
        .rounded(corners)
        .smoothing(0.0)
        .bg(fill)
        .hover_bg(fill.over(ink, triton_design::color::STATE_LAYER.hover))
        .on_click(send(PowerMsg::Choose(action)))
        .child(content)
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
        let hour = |h| Greeting::new(h, None, "neptuno").headline;
        assert_eq!(hour(5), "Good morning");
        assert_eq!(hour(12), "Good afternoon");
        assert_eq!(hour(2), "Good evening");
        let up = |secs| uptime_label(Duration::from_secs(secs));
        assert_eq!(up(61), "Up 1 minute");
        assert_eq!(up(2 * 3600), "Up 2 hours");
        assert_eq!(up(3 * 86400 + 3600), "Up 3 days, 1 hour");
        assert_eq!(Greeting::new(9, None, "neptuno").footer, "neptuno · triton");
    }
}

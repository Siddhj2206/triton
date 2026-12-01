//! The centre panel: one card under the bar's clock, showing the player, the
//! calendar or the weather, and changing shape as it is switched between them.

use std::collections::HashMap;
use std::time::Duration;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use triton_design::color::STATE_LAYER;
use triton_design::icon::Icon;
use triton_design::material::Material;
use triton_design::metric::agenda::{DOT, DOT_GAP, DOT_INSET, DOTS, PLUS, PLUS_LINE};
use triton_design::metric::centre as m;
use triton_design::motion::Spring;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Easing, Edges, Element, FontSpec, Key, NodeKey, Rgba, Transition, ViewContext, box_, col, row,
    text,
};
use triton_kit::{Button, ButtonSize, ButtonTone, IconButton, button, icon_button, panel};

use super::{Card, Placement, agenda, media, weather};
use crate::keys::KeyPress;
use crate::month;
use crate::shell::ShellMessage;
use crate::state::ShellState;

/// How long one view takes to fade in over another.
const FADE: Duration = Duration::from_millis(triton_design::metric::centre::FADE_MS as u64);

/// Which of the bar's islands the panel is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CentreView {
    Music,
    #[default]
    Calendar,
    Weather,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CentreMsg {
    /// An island of the bar was clicked: open on its view, switch to it, or
    /// close if it is the one showing.
    Island(CentreView),
    Pick(Date),
    /// Back or forward by months.
    Month(i32),
    Today,
    /// Go to where calendar links are added.
    AddCalendar,
    Key(KeyPress),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub view: CentreView,
    pub today: Date,
    /// When the panel was opened, to tell how old the weather is.
    pub at: Timestamp,
    /// The day picked; the month shown is the one it is in.
    pub picked: Date,
    /// Counts the switches between views, so each one fades in.
    swaps: u32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            view: CentreView::default(),
            today: Date::ZERO,
            at: Timestamp::UNIX_EPOCH,
            picked: Date::ZERO,
            swaps: 0,
        }
    }
}

impl State {
    pub(crate) fn show(&mut self, view: CentreView) {
        if self.view != view {
            self.view = view;
            self.swaps += 1;
        }
    }

    /// Start on `today`.
    pub(crate) fn set_today(&mut self, today: Date) {
        self.today = today;
        self.picked = today;
    }

    pub(crate) fn pick(&mut self, day: Date) {
        self.picked = day;
    }

    pub(crate) fn by_months(&mut self, months: i32) {
        self.picked = self.picked.saturating_add(i64::from(months).months());
    }

    /// The views on offer: no player, no music; weather off, no weather.
    fn views(has_player: bool, has_weather: bool) -> Vec<CentreView> {
        [
            has_player.then_some(CentreView::Music),
            Some(CentreView::Calendar),
            has_weather.then_some(CentreView::Weather),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The next view, or the one before.
    pub(crate) fn step(&mut self, back: bool, has_player: bool, has_weather: bool) {
        let views = Self::views(has_player, has_weather);
        let at = views.iter().position(|v| *v == self.view).unwrap_or(0);
        let by = if back { views.len() - 1 } else { 1 };
        self.show(views[(at + by) % views.len()]);
    }

    /// The calendar's own keys.
    pub(crate) fn calendar_key(&mut self, key: Key) {
        let days = match key {
            Key::Left => -1,
            Key::Right => 1,
            Key::Up => -7,
            Key::Down => 7,
            Key::PageUp => return self.by_months(-1),
            Key::PageDown => return self.by_months(1),
            Key::Home => return self.picked = self.today,
            _ => return,
        };
        self.picked = self.picked.saturating_add(i64::from(days).days());
    }
}

fn send(message: CentreMsg) -> ShellMessage {
    ShellMessage::Centre(message)
}

/// The card's width and height and its left column's width, for a view.
fn shape(view: CentreView, state: &ShellState) -> (f32, f32, f32) {
    match view {
        CentreView::Calendar => (m::WIDTH, m::HEIGHT, m::LEFT),
        // Other players are listed under the controls, which takes the height.
        CentreView::Music if state.system.media.len() > 1 => {
            (m::MUSIC_WIDTH, m::PLAYERS_HEIGHT, m::MUSIC_LEFT)
        }
        CentreView::Music => (m::MUSIC_WIDTH, m::MUSIC_HEIGHT, m::MUSIC_LEFT),
        CentreView::Weather => (m::WEATHER_WIDTH, m::HEIGHT, m::LEFT),
    }
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let theme = &state.theme;
    let (width, height, left_width) = shape(view.view, state);
    let width = width.min(ctx.logical_size.0 as f32 - 2.0 * m::PAD);
    let right = width - 2.0 * m::PAD - left_width - m::GAP;
    let (left, right_column) = match view.view {
        CentreView::Music => media::view(left_width, right, state, ctx),
        CentreView::Calendar => calendar(view, state, ctx),
        CentreView::Weather => weather::view(right, view.at, state),
    };
    let fade = if view.swaps == 0 {
        1.0
    } else {
        ctx.anim.animate_from(
            ("centre-view", view.swaps as usize),
            0.0_f32,
            1.0,
            Transition::tween(FADE, Easing::OUT_STRONG),
        )
    };
    // The glass morphs from one view's shape to the next, like the OSD pill,
    // while the view is laid out at its own size and clipped.
    let columns = row()
        .size(width, height)
        .flex_shrink(0.0)
        .p(Edges::all(m::PAD))
        .gap(m::GAP)
        .opacity(fade)
        .child(left.w(left_width).flex_shrink(0.0))
        .child(right_column.flex_1().min_w(0.0));
    let element = panel(Material::Glass, m::RADIUS, theme)
        .id(NodeKey::named("centre-panel"))
        .w(ctx
            .anim
            .spring_px(NodeKey::named("centre-width"), width, Spring::SPATIAL_FAST))
        .h(ctx.anim.spring_px(
            NodeKey::named("centre-height"),
            height,
            Spring::SPATIAL_FAST,
        ))
        .items_center()
        .clip()
        .child(columns);
    Card {
        element,
        hints: Vec::new(),
        placement: Placement::TopCenter,
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|press: &KeyPress| Some(send(CentreMsg::Key(press.clone())))),
    }
}

/// The day and the month on the left; what is on, on the right.
fn calendar(
    view: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> (Element<ShellMessage>, Element<ShellMessage>) {
    let theme = &state.theme;
    let on = Rgba::from_color(theme.scheme.on_surface);
    let quiet = Rgba::from_color(theme.scheme.on_surface_variant);
    let heading = col()
        .child(text(
            view.today.strftime("%A").to_string(),
            TypeStyle::HEADLINE_M,
            on,
        ))
        .child(text(
            view.today.strftime("%-d %B %Y").to_string(),
            TypeStyle::BODY_M,
            quiet,
        ));

    let shown = view.picked.first_of_month();
    let away = shown != view.today.first_of_month() || view.picked != view.today;
    let title = if shown.year() == view.today.year() {
        shown.strftime("%B").to_string()
    } else {
        shown.strftime("%B %Y").to_string()
    };
    let today = away.then(|| {
        button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("calendar-today"),
                label: "Today".to_owned(),
                tone: ButtonTone::Text,
                size: ButtonSize::S,
                on_click: Some(Box::new(|| send(CentreMsg::Today))),
                ..Button::default()
            },
        )
    });
    let mut arrow = |key: &str, glyph: Icon, months: i32| {
        icon_button(
            theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named(key),
                icon: glyph,
                toggled: false,
                tone: ButtonTone::Text,
                size: ButtonSize::S,
                disabled: false,
                on_click: Some(Box::new(move || send(CentreMsg::Month(months)))),
            },
        )
    };
    let back = arrow("calendar-back", Icon::ChevronLeft, -1);
    let forward = arrow("calendar-forward", Icon::ChevronRight, 1);
    let month_row = row()
        .w_full()
        .items_center()
        .child(
            box_()
                .flex_1()
                .px(m::WEEK_PAD)
                .child(text(title, TypeStyle::TITLE_M, on)),
        )
        .child_opt(today)
        .child(back)
        .child(forward);

    let cell = m::LEFT / 7.0;
    let letters = row().children(month::letters(state.week_start).map(|letter| {
        row()
            .w(cell)
            .justify_center()
            .child(text(letter, TypeStyle::LABEL_S, quiet))
    }));
    let days = month::grid(view.picked, state.week_start);
    let marked = match (days.first(), days.last()) {
        (Some(&from), Some(&to)) => {
            agenda::marked(&state.system.calendars, &TimeZone::system(), from, to)
        }
        _ => HashMap::new(),
    };
    let weeks = col().children(days.chunks(7).map(|week| {
        row().children(
            week.iter()
                .map(|&day| day_cell(view, day, marked.get(&day), cell, state)),
        )
    }));

    let left = col()
        .gap(m::SPACE)
        .child(heading)
        .child(col().child(month_row).child(letters).child(weeks));
    let right = agenda::view(view, state, ctx);
    (left, right)
}

/// The mark for more events on a day than it has dots for.
fn plus(ink: Rgba) -> Element<ShellMessage> {
    let bar = |w: f32, h: f32| {
        box_()
            .absolute()
            .inset_xy((PLUS - w) * 0.5, (PLUS - h) * 0.5)
            .size(w, h)
            .rounded(PLUS_LINE * 0.5)
            .bg(ink)
    };
    box_()
        .size(PLUS, PLUS)
        .child(bar(PLUS, PLUS_LINE))
        .child(bar(PLUS_LINE, PLUS))
}

/// Today is filled with primary, a picked day squares off, the days of the
/// months either side are faint, and a dot in its calendar's color marks each
/// event on a day, a few at most and a plus for the rest.
fn day_cell(
    view: &State,
    day: Date,
    events: Option<&Vec<usize>>,
    width: f32,
    state: &ShellState,
) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let on = Rgba::from_color(s.on_surface);
    let today = day == view.today;
    let picked = day == view.picked;
    let inside = day.month() == view.picked.month();
    let (fill, ink) = if today {
        (Rgba::from_color(s.primary), Rgba::from_color(s.on_primary))
    } else if picked {
        (
            Rgba::from_color(s.secondary_container),
            Rgba::from_color(s.on_secondary_container),
        )
    } else if inside {
        (Rgba::TRANSPARENT, on)
    } else {
        (
            Rgba::TRANSPARENT,
            on.with_alpha(STATE_LAYER.disabled_content),
        )
    };
    let radius = if picked && !today {
        m::PICKED_RADIUS
    } else {
        m::DAY * 0.5
    };
    let dots = events.filter(|e| !e.is_empty()).map(|events| {
        // On today's fill every dot takes the ink, to be seen.
        let paint = |calendar: usize| {
            if today {
                ink
            } else {
                agenda::color(calendar, &state.theme)
            }
        };
        let shown = events
            .iter()
            .take(DOTS as usize)
            .map(|&calendar| box_().size(DOT, DOT).rounded(DOT * 0.5).bg(paint(calendar)));
        let more = (events.len() > DOTS as usize).then(|| plus(if today { ink } else { on }));
        // Centred where a single dot sat.
        let height = PLUS.max(DOT);
        row()
            .absolute()
            .inset_xy(0.0, m::DAY - DOT_INSET - (DOT + height) * 0.5)
            .w(m::DAY)
            .h(height)
            .gap(DOT_GAP)
            .items_center()
            .justify_center()
            .children(shown)
            .child_opt(more)
    });
    let number = box_()
        .size(m::DAY, m::DAY)
        .items_center()
        .justify_center()
        .rounded(radius)
        .bg(fill)
        .child(text(
            day.day().to_string(),
            FontSpec::from(TypeStyle::BODY_M).tabular(),
            ink,
        ))
        .child_opt(dots);
    row()
        .id(NodeKey::named(&format!("calendar-day-{day}")))
        .size(width, m::CELL)
        .items_center()
        .justify_center()
        .on_click(move || send(CentreMsg::Pick(day)))
        .child(number)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn arrows_walk_days_and_pages_walk_months() {
        let mut state = State::default();
        state.set_today(date(2026, 1, 31));
        state.calendar_key(Key::Right);
        assert_eq!(state.picked, date(2026, 2, 1));
        state.calendar_key(Key::Up);
        assert_eq!(state.picked, date(2026, 1, 25));
        state.calendar_key(Key::PageDown);
        assert_eq!(state.picked, date(2026, 2, 25));
        state.calendar_key(Key::Home);
        assert_eq!(state.picked, state.today);
    }

    #[test]
    fn without_a_player_there_is_only_the_calendar() {
        let mut state = State::default();
        state.step(false, false, false);
        assert_eq!(state.view, CentreView::Calendar);
        state.step(false, true, false);
        assert_eq!(state.view, CentreView::Music);
        state.step(true, true, true);
        assert_eq!(state.view, CentreView::Weather);
    }
}

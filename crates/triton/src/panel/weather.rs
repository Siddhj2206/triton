//! The weather view: now at one place on the left, the coming hours and the
//! week on the right.

use jiff::Timestamp;
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::list;
use triton_design::metric::weather as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Corners, Element, FontSpec, Gradient, Rgba, Theme, box_, col, icon, row, text,
};
use triton_kit::empty_state;
use triton_services::{DayWeather, Weather};

use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::weather::{age, condition, degrees, imperial, stale, wind};

/// The ends of the temperature range bar, cold to warm.
const COLD: u32 = 0x9DB4F8;
const WARM: u32 = 0xFFD58A;

fn hex(rgb: u32) -> Rgba {
    let [_, r, g, b] = rgb.to_be_bytes().map(|part| f32::from(part) / 255.0);
    Rgba::new(r, g, b, 1.0)
}

fn on(theme: &Theme) -> Rgba {
    Rgba::from_color(theme.scheme.on_surface)
}

fn quiet(theme: &Theme) -> Rgba {
    Rgba::from_color(theme.scheme.on_surface_variant)
}

fn updated(weather: &Weather, now: Timestamp) -> String {
    let minutes = age(weather, now).as_secs() / 60;
    match minutes {
        0 => "Updated just now".to_owned(),
        1..60 => format!("Updated {minutes} min ago"),
        60..2880 => format!("Updated {} h ago", minutes / 60),
        _ => format!("Updated {} days ago", minutes / 1440),
    }
}

fn chip(glyph: Icon, value: String, label: &str, theme: &Theme) -> Element<ShellMessage> {
    row()
        .flex_1()
        .min_w(0.0)
        .px(m::CHIP_PAD_X)
        .py(m::CHIP_PAD_Y)
        .gap(m::CHIP_GAP)
        .items_center()
        .rounded(m::CHIP_RADIUS)
        .bg(theme.veil())
        .child(icon(glyph, IconStyle::Outlined, m::GLYPH, quiet(theme)))
        .child(
            col()
                .min_w(0.0)
                .child(text(value, TypeStyle::LABEL_L, on(theme)).truncate())
                .child(text(label.to_owned(), TypeStyle::BODY_S, quiet(theme)).truncate()),
        )
}

fn now_column(
    weather: &Weather,
    automatic: bool,
    far: bool,
    at: Timestamp,
    theme: &Theme,
) -> Element<ShellMessage> {
    let now = weather.now;
    let (glyph, words) = condition(now.code, now.day);
    let place = row()
        .gap(m::GAP)
        .items_center()
        .child(text(weather.place.name.clone(), TypeStyle::HEADLINE_M, on(theme)).truncate())
        .child_opt(
            automatic.then(|| icon(Icon::NearMe, IconStyle::Filled, m::GLYPH, quiet(theme))),
        );
    // Each of the three lines is as tall as the temperature's third.
    let beside = |words: String, style: TypeStyle, color: Rgba| {
        row()
            .w_full()
            .justify_end()
            .child(text(words, style, color))
    };
    let mut details = col()
        .flex_1()
        .min_w(0.0)
        .child(beside(words.to_owned(), TypeStyle::TITLE_M, on(theme)))
        .child(beside(
            format!("Feels like {}", degrees(now.feels, far)),
            TypeStyle::BODY_M,
            quiet(theme),
        ));
    if let Some(today) = weather.days.first() {
        details = details.child(beside(
            format!(
                "H {} · L {}",
                degrees(today.high, far),
                degrees(today.low, far)
            ),
            TypeStyle::BODY_M,
            quiet(theme),
        ));
    }
    // The next hour's chance of rain.
    let rain = weather.hours.get(1).map_or(0, |hour| hour.rain);
    let today = weather.days.first();
    let clock = |at: Option<jiff::civil::Time>| {
        at.map_or_else(|| "—".to_owned(), |t| t.strftime("%H:%M").to_string())
    };
    let pair = |first: Element<ShellMessage>, second: Element<ShellMessage>| {
        row().w_full().gap(m::GRID_GAP).child(first).child(second)
    };
    let chips = col()
        .w_full()
        .flex_shrink(0.0)
        .gap(m::GRID_GAP)
        .child(pair(
            chip(
                Icon::WaterDrop,
                format!("{}%", now.humidity),
                "Humidity",
                theme,
            ),
            chip(Icon::Air, wind(now.wind, now.wind_from, far), "Wind", theme),
        ))
        .child(pair(
            chip(Icon::Umbrella, format!("{rain}%"), "Rain in 1 h", theme),
            chip(Icon::Sunny, now.uv.to_string(), "UV index", theme),
        ))
        .child(pair(
            chip(
                Icon::WbTwilight,
                clock(today.and_then(|d| d.sunrise)),
                "Sunrise",
                theme,
            ),
            chip(
                Icon::Bedtime,
                clock(today.and_then(|d| d.sunset)),
                "Sunset",
                theme,
            ),
        ));
    // Where and what sky along the top, how warm along the bottom.
    let head = col()
        .w_full()
        .flex_1()
        .px(m::CHIP_PAD_X)
        .py(m::HEAD_PAD)
        .rounded(m::BLOCK_RADIUS)
        .bg(theme.veil())
        .child(
            row()
                .w_full()
                .gap(m::CHIP_GAP)
                .child(col().flex_1().min_w(0.0).child(place).child(text(
                    updated(weather, at),
                    TypeStyle::BODY_S,
                    quiet(theme),
                )))
                .child(icon(glyph, IconStyle::Filled, m::BIG, on(theme))),
        )
        .child(box_().flex_1())
        .child(
            row()
                .w_full()
                .items_center()
                .gap(m::CHIP_GAP)
                .child(text(
                    degrees(now.temperature, far),
                    TypeStyle::TEMPERATURE,
                    on(theme),
                ))
                .child(details),
        );
    col().h_full().gap(m::GRID_GAP).child(head).child(chips)
}

fn hours(weather: &Weather, far: bool, theme: &Theme) -> Element<ShellMessage> {
    let column = |label: String, glyph: Icon, temperature: String| {
        col()
            .flex_1()
            .items_center()
            .gap(m::ROW_RADIUS)
            .child(text(
                label,
                FontSpec::from(TypeStyle::BODY_S).tabular(),
                quiet(theme),
            ))
            .child(icon(glyph, IconStyle::Outlined, SIZE.icon_s, on(theme)))
            .child(text(temperature, TypeStyle::LABEL_L, on(theme)))
    };
    let now = column(
        "Now".to_owned(),
        condition(weather.now.code, weather.now.day).0,
        degrees(weather.now.temperature, far),
    );
    let later = weather.hours.iter().skip(1).take(7).map(|hour| {
        column(
            hour.at.strftime("%H:%M").to_string(),
            condition(hour.code, hour.day).0,
            degrees(hour.temperature, far),
        )
    });
    row()
        .w_full()
        .py(m::HOURS_PAD)
        .rounded(Corners::each(
            m::BLOCK_RADIUS,
            m::BLOCK_RADIUS,
            m::ROW_RADIUS,
            m::ROW_RADIUS,
        ))
        .bg(theme.veil())
        .child(now)
        .children(later)
}

/// One day, its range drawn against the week's.
fn day_row(
    day: &DayWeather,
    first: bool,
    last: bool,
    (coldest, warmest): (i16, i16),
    width: f32,
    far: bool,
    theme: &Theme,
) -> Element<ShellMessage> {
    let name = if first {
        "Today".to_owned()
    } else {
        day.date.strftime("%a").to_string()
    };
    let span = f32::from((warmest - coldest).max(1));
    let from = f32::from(day.low - coldest) / span * width;
    let long = (f32::from(day.high - day.low) / span * width).max(m::RANGE);
    // The gradient is the whole scale's, so a day shows its stretch of it.
    let shade = |at: f32| hex(COLD).lerp(hex(WARM), (at / width).clamp(0.0, 1.0));
    let bar = box_()
        .w(width)
        .h(m::RANGE)
        .rounded(m::RANGE * 0.5)
        .bg(theme.veil())
        .child(
            box_()
                .absolute()
                .inset_xy(from.min(width - long), 0.0)
                .size(long, m::RANGE)
                .rounded(m::RANGE * 0.5)
                .bg_gradient(
                    Gradient::linear(0.0)
                        .stop(0.0, shade(from))
                        .stop(1.0, shade(from + long)),
                ),
        );
    let figure = |value: String, color: Rgba| {
        row().w(m::DAY_TEMP).justify_end().child(text(
            value,
            FontSpec::from(TypeStyle::LABEL_L).tabular(),
            color,
        ))
    };
    let below = if last { m::BLOCK_RADIUS } else { m::ROW_RADIUS };
    let rain = (day.rain >= 10).then(|| {
        text(
            format!("{}%", day.rain),
            FontSpec::from(TypeStyle::BODY_S).tabular(),
            theme.scheme.primary,
        )
    });
    row()
        .w_full()
        .flex_1()
        .px(m::CHIP_PAD_Y)
        .gap(m::GRID_GAP)
        .items_center()
        .rounded(Corners::each(m::ROW_RADIUS, m::ROW_RADIUS, below, below))
        .bg(theme.veil())
        .child(
            box_()
                .w(m::DAY_NAME)
                .child(text(name, TypeStyle::BODY_M, on(theme))),
        )
        .child(box_().w(m::DAY_GLYPH).child(icon(
            condition(day.code, true).0,
            IconStyle::Outlined,
            SIZE.icon_s,
            on(theme),
        )))
        .child(box_().w(m::DAY_RAIN).child_opt(rain))
        .child(figure(degrees(day.low, far), quiet(theme)))
        .child(bar)
        .child(figure(degrees(day.high, far), on(theme)))
}

fn week(weather: &Weather, width: f32, far: bool, theme: &Theme) -> Element<ShellMessage> {
    let days = &weather.days;
    let coldest = days.iter().map(|d| d.low).min().unwrap_or(0);
    let warmest = days.iter().map(|d| d.high).max().unwrap_or(0);
    // What the fixed columns, their gaps and the padding leave.
    let fixed = m::DAY_NAME + m::DAY_GLYPH + m::DAY_RAIN + 2.0 * m::DAY_TEMP;
    let bar = (width - fixed - 5.0 * m::GRID_GAP - 2.0 * m::CHIP_PAD_Y).max(m::RANGE);
    let count = days.len();
    col()
        .w_full()
        .gap(list::GROUP_GAP)
        .children(days.iter().enumerate().map(|(at, day)| {
            day_row(
                day,
                at == 0,
                at + 1 == count,
                (coldest, warmest),
                bar,
                far,
                theme,
            )
        }))
}

/// The two columns, the right one `width` wide.
pub(super) fn view(
    width: f32,
    at: Timestamp,
    state: &ShellState,
) -> (Element<ShellMessage>, Element<ShellMessage>) {
    let theme = &state.theme;
    let Some(weather) = &state.system.weather else {
        let nothing = empty_state(Some(Icon::Cloud), "No weather yet", None, theme);
        return (box_(), col().h_full().child(nothing));
    };
    let far = imperial(state.weather.units, state.imperial);
    let dim = if stale(weather, at) { m::STALE } else { 1.0 };
    let left = now_column(weather, state.weather.automatic, far, at, theme).opacity(dim);
    let right = col()
        .h_full()
        .opacity(dim)
        .child(hours(weather, far, theme))
        .child(box_().h(list::GROUP_GAP))
        .child(week(weather, width, far, theme).flex_1());
    (left, right)
}

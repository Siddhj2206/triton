//! The Displays page.

pub(crate) mod draft;

use crate::displays::{Display, Transform, refresh_label, resolution_label, scale_label};
use crate::metric::settings as m;
use crate::prefs::NIGHT_KELVIN;
use crate::schedule::Schedule;
use crate::settings::blocks::{
    Elements, Setting, choice, group, level, picker, picker_or, placeholder, send, time_of_day,
    toggle,
};
use crate::settings::{DisplayMsg, Draft, Fit, OpenList, Picker, Picking, SettingsMsg, State};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::surfaces::panel::quick_settings::QsMessage;
use triton_design::icon::Icon;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{
    DragEvent, DragPhase, Element, NodeKey, Rgba, ViewContext, box_, col, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, SegmentedItem, SegmentedStyle, SliderOptions, button,
    segmented, slider,
};

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let draft = &settings.displays;
    let shown = draft.shown(&state.displays);
    let mut groups = Elements::new();
    if draft.changed() {
        groups.push(apply_bar(state, ctx));
    }
    if let Some(display) = shown.get(draft.selected(&state.displays)) {
        if shown.len() > 1 {
            groups.push(arrangement(draft, shown, display, width, state));
        }
        let open = match settings.list {
            Some(OpenList::Display(picker)) => Some(picker),
            _ => None,
        };
        groups.push(screen(open, shown, display, state, ctx));
        groups.push(color_profile(settings, display, state, ctx));
    }

    let mut rows = Elements::new();
    if let Some(percent) = state.system.brightness {
        let slider = level(
            "settings-brightness",
            (percent, 100),
            QsMessage::SetBrightness,
            width - 2.0 * m::ROW_PAD,
            state,
            ctx,
        );
        rows.push(
            Setting::new("Brightness")
                .glyph(Icon::BrightnessHigh)
                .subtitle(format!("{percent}%"))
                .below(slider)
                .build(state),
        );
    }
    if !rows.is_empty() {
        groups.push(group("", rows, state));
    }
    if let Some(on) = state.system.night_light {
        groups.push(night_light(on, state, width, ctx));
    }
    let remembered = arrangements(state, ctx);
    if !remembered.is_empty() {
        groups.push(group("Remembered arrangements", remembered, state));
    }
    if groups.is_empty() {
        return placeholder(Icon::Monitor, "Nothing to adjust on this display", state);
    }
    groups
}

/// GNOME's Color page, for the screen chosen: which profile it uses. Only a
/// profile's calibration reaches the screen; niri does no more.
fn color_profile(
    settings: &State,
    display: &Display,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let screen = display.name.clone();
    let held = state.color_profiles.get(&screen);
    let mut options = vec![(
        "None".to_owned(),
        held.is_none(),
        SettingsMsg::ColorProfile(screen.clone(), None),
    )];
    for (path, name, _) in &state.catalog.icc_profiles {
        let pick = SettingsMsg::ColorProfile(screen.clone(), Some(path.clone()));
        options.push((name.clone(), held == Some(path), pick));
    }
    let which = Picking::ColorProfile;
    let control = picker_or(
        "Not installed",
        "Color profile",
        settings.list == Some(OpenList::Pick(which)),
        SettingsMsg::Toggle(OpenList::Pick(which)),
        options,
        state,
        ctx,
    );
    let calibrated = held.map(|path| {
        state
            .catalog
            .icc_profiles
            .iter()
            .any(|(p, _, curves)| p == path && *curves)
    });
    let subtitle = match calibrated {
        None => "Profiles are kept in ~/.local/share/icc",
        Some(true) => "Its calibration is applied to this screen",
        Some(false) => "This profile has no calibration to apply",
    };
    let row = Setting::new("Color profile")
        .glyph(Icon::Palette)
        .subtitle(subtitle)
        .below(control)
        .build(state);
    group("", [row], state)
}

/// Each set of screens arranged before, which comes back when it connects.
fn arrangements(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let now = crate::display_profiles::set_of(&state.displays);
    state
        .display_profiles
        .profiles
        .iter()
        .enumerate()
        .map(|(at, profile)| {
            let set = profile.set();
            let title = set
                .iter()
                .map(|name| {
                    state
                        .displays
                        .iter()
                        .find(|d| d.config_name() == *name)
                        .map_or_else(|| name.clone(), Display::title)
                })
                .collect::<Vec<_>>()
                .join(" + ");
            let on = profile.screens.iter().filter(|(_, s)| s.on).count();
            let mut about = format!("{on} of {} on", profile.screens.len());
            if set == now {
                about.push_str(" · connected now");
            }
            let forget = button(
                &state.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named(&format!("settings-arrangement-{at}")),
                    label: "Forget".to_owned(),
                    tone: ButtonTone::Text,
                    size: ButtonSize::S,
                    on_click: Some(ClickHandler::new(send(SettingsMsg::ForgetArrangement(at)))),
                    ..Button::default()
                },
            );
            Setting::new(title)
                .glyph(Icon::Monitor)
                .subtitle(about)
                .control(forget)
                .build(state)
        })
        .collect()
}

fn night_light(
    on: bool,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let msg = || ShellMessage::QuickSettings(QsMessage::ToggleNightLight);
    let mut rows = vec![
        Setting::new("Night light")
            .glyph(Icon::Nightlight)
            .subtitle("Warmer screen colors")
            .control(toggle("settings-night", on, msg, state, ctx))
            .build(state),
    ];
    if !on {
        return group("", rows, state);
    }
    let held = state.prefs.night_schedule;
    // `Times` is day between `from` and `to`; night light is the rest.
    let (day_from, day_to) = match held {
        Schedule::Times { from, to } => (from, to),
        _ => (6 * 60, 20 * 60),
    };
    let hours = [
        (Schedule::Sun, "Sunset to sunrise"),
        (
            Schedule::Times {
                from: day_from,
                to: day_to,
            },
            "Set times",
        ),
        (Schedule::Off, "Always"),
    ]
    .map(|(wanted, label)| {
        let msg = SettingsMsg::NightSchedule(wanted);
        (label.to_owned(), wanted == held, msg)
    });
    rows.push(
        Setting::new("Schedule")
            .below(choice("settings-night-schedule", hours, state))
            .build(state),
    );
    if matches!(held, Schedule::Times { .. }) {
        rows.push(time_of_day(
            "settings-night-from",
            "Starts",
            day_to,
            move |to| SettingsMsg::NightSchedule(Schedule::Times { from: day_from, to }),
            width,
            state,
            ctx,
        ));
        rows.push(time_of_day(
            "settings-night-to",
            "Ends",
            day_from,
            move |from| SettingsMsg::NightSchedule(Schedule::Times { from, to: day_to }),
            width,
            state,
            ctx,
        ));
    }
    let (low, high) = NIGHT_KELVIN;
    let span = (high - low) as f32;
    let kelvin = state.prefs.night_temperature.clamp(low, high);
    let warmth = slider(
        NodeKey::named("settings-night-temperature"),
        // Further right is warmer.
        (high - kelvin) as f32 / span,
        width - 2.0 * m::ROW_PAD,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let steps = (v.clamp(0.0, 1.0) * span / 100.0).round() as u32;
            ShellMessage::Settings(SettingsMsg::NightTemperature(high - steps * 100))
        },
    );
    rows.push(
        Setting::new("Color temperature")
            .subtitle(format!("{kelvin} K"))
            .below(warmth)
            .build(state),
    );
    group("", rows, state)
}

fn display_msg(msg: DisplayMsg) -> impl Fn() -> ShellMessage + 'static {
    send(SettingsMsg::Display(msg))
}

/// Staged changes wait here to be applied.
fn apply_bar(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let mut answer = |key: &str, label: &str, tone, msg| {
        button(
            &state.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named(key),
                label: label.to_owned(),
                tone,
                on_click: Some(ClickHandler::new(display_msg(msg))),
                ..Button::default()
            },
        )
    };
    row()
        .w_full()
        .justify_end()
        .gap(m::ROW_GAP)
        .child(answer(
            "settings-display-cancel",
            "Cancel",
            ButtonTone::Tonal,
            DisplayMsg::Cancel,
        ))
        .child(answer(
            "settings-display-apply",
            "Apply",
            ButtonTone::Filled,
            DisplayMsg::Apply,
        ))
}

fn screen_key(name: &str) -> NodeKey {
    NodeKey::named(&format!("settings-screen-{name}"))
}

/// The screens as they sit beside each other, to be dragged into place.
fn arrangement(
    draft: &Draft,
    shown: &[Display],
    selected: &Display,
    width: f32,
    state: &ShellState,
) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let fit = draft
        .fit()
        .unwrap_or_else(|| Fit::new(shown, width, m::ARRANGE));
    let mut stage = box_()
        .w(width)
        .h(m::ARRANGE)
        .flex_shrink(0.0)
        .rounded(m::HERO_RADIUS)
        .bg(Rgba::from_color(s.surface_container_low));
    for display in shown.iter().filter(|d| d.setup.on) {
        let (x, y, w, h) = display.area();
        let held = display.name == selected.name;
        let (fill, ink) = if held {
            (s.primary_container, s.on_primary_container)
        } else {
            (s.surface_container_highest, s.on_surface)
        };
        let name = display.name.clone();
        // Numbered as the label on the screen itself is.
        let numbered = match crate::surfaces::display_label::number(shown, &display.name) {
            Some(n) => format!("{n}  {}", display.title()),
            None => display.title(),
        };
        // A hairline of the stage between neighbours.
        let tile = col()
            .id(screen_key(&display.name))
            .absolute()
            .inset_xy(
                fit.left + x as f32 * fit.scale + 1.0,
                fit.top + y as f32 * fit.scale + 1.0,
            )
            .size(
                (w as f32 * fit.scale - 2.0).max(0.0),
                (h as f32 * fit.scale - 2.0).max(0.0),
            )
            .items_center()
            .justify_center()
            .px(m::HEADING_GAP)
            .rounded(m::ARRANGE_RADIUS)
            .bg(Rgba::from_color(fill))
            .child(
                row()
                    .max_w((w as f32 * fit.scale - 2.0 * m::ROW_PAD).max(0.0))
                    .child(text(numbered, TypeStyle::LABEL_L, ink).truncate()),
            )
            .child(text(display.name.clone(), TypeStyle::BODY_S, ink))
            .on_drag_gesture(move |event: DragEvent| {
                let msg = match event.phase {
                    DragPhase::Start => DisplayMsg::Grab(name.clone(), fit),
                    DragPhase::Move => {
                        let (dx, dy) = event.delta();
                        DisplayMsg::Drag(dx, dy)
                    }
                    DragPhase::End | DragPhase::Cancel => DisplayMsg::Drop,
                };
                Some(ShellMessage::Settings(SettingsMsg::Display(msg)))
            });
        stage = stage.child(tile);
    }
    // Screens that are off are not in the arrangement, so name them all here.
    let names = segmented(
        NodeKey::named("settings-screens"),
        SegmentedStyle::Standard,
        shown.iter().position(|d| d.name == selected.name),
        &state.theme,
        shown
            .iter()
            .map(|d| SegmentedItem {
                icon: None,
                label: Some(d.name.clone()),
                on_click: Some(ClickHandler::new(display_msg(DisplayMsg::Select(
                    d.name.clone(),
                )))),
            })
            .collect(),
    );
    col()
        .gap(m::HEADING_GAP)
        .child(stage)
        .child(row().w_full().justify_center().child(names))
}

fn display_picker(
    title: &str,
    which: Picker,
    open: Option<Picker>,
    options: Vec<(String, bool, DisplayMsg)>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let options = options
        .into_iter()
        .map(|(label, held, msg)| (label, held, SettingsMsg::Display(msg)))
        .collect();
    let toggle = SettingsMsg::Display(DisplayMsg::Open(which));
    picker(title, open == Some(which), toggle, options, state, ctx)
}

/// What can be chosen for the selected screen.
fn screen(
    open: Option<Picker>,
    shown: &[Display],
    display: &Display,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let setup = display.setup;
    let mut rows = Elements::new();
    let only = setup.on && shown.iter().filter(|d| d.setup.on).count() == 1;
    if shown.len() > 1 && !only {
        let on = setup.on;
        let msg = display_msg(DisplayMsg::Enable(!on));
        rows.push(
            Setting::new("Use this display")
                .control(toggle("settings-screen-on", on, msg, state, ctx))
                .build(state),
        );
    }
    if setup.on && display.is_built_in() && state.auto_rotating() {
        // Turned by the sensor (GNOME's `cc-display-settings.c`, which makes
        // the orientation row insensitive while auto-rotate is on).
        let held = button(
            &state.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("settings-pick-Orientation"),
                label: setup.transform.label().to_owned(),
                tone: ButtonTone::Tonal,
                size: ButtonSize::S,
                disabled: true,
                ..Button::default()
            },
        );
        rows.push(
            Setting::new("Orientation")
                .subtitle(
                    "Follows how the device is held. Lock rotation in Quick Settings to choose",
                )
                .control(held)
                .build(state),
        );
    } else if setup.on {
        let turns = Transform::OFFERED
            .into_iter()
            .chain((!Transform::OFFERED.contains(&setup.transform)).then_some(setup.transform))
            .map(|t| {
                (
                    t.label().to_owned(),
                    t == setup.transform,
                    DisplayMsg::Rotate(t),
                )
            })
            .collect();
        rows.push(display_picker(
            "Orientation",
            Picker::Orientation,
            open,
            turns,
            state,
            ctx,
        ));
        let sizes = display
            .resolutions()
            .into_iter()
            .map(|(w, h)| {
                (
                    resolution_label((w, h)),
                    (w, h) == setup.mode.size(),
                    DisplayMsg::Resolution(w, h),
                )
            })
            .collect();
        rows.push(display_picker(
            "Resolution",
            Picker::Resolution,
            open,
            sizes,
            state,
            ctx,
        ));
        let rates = display.refresh_rates();
        let speeds = rates
            .iter()
            .map(|&r| {
                (
                    refresh_label(r, &rates),
                    r == setup.mode.refresh,
                    DisplayMsg::Refresh(r),
                )
            })
            .collect();
        rows.push(display_picker(
            "Refresh rate",
            Picker::Refresh,
            open,
            speeds,
            state,
            ctx,
        ));
        if display.vrr_supported {
            let msg = display_msg(DisplayMsg::Vrr(!setup.vrr));
            rows.push(
                Setting::new("Variable refresh rate")
                    .control(toggle("settings-vrr", setup.vrr, msg, state, ctx))
                    .build(state),
            );
        }
        let scales = display
            .scales()
            .into_iter()
            .map(|s| (scale_label(s), s == setup.scale, DisplayMsg::Scale(s)))
            .collect();
        rows.push(display_picker(
            "Scale",
            Picker::Scale,
            open,
            scales,
            state,
            ctx,
        ));
    }
    group(&display.title(), rows, state)
}

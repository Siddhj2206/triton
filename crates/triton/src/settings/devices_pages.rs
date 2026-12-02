//! The Displays, Sound and Power pages.

use triton_design::color::STATE_LAYER;
use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_design::typography::TypeStyle;
use triton_engine::{
    DragEvent, DragPhase, Element, NodeKey, Rgba, Spring, ViewContext, box_, col, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, SegmentedItem, SegmentedStyle, SliderOptions, button,
    segmented, slider, switch,
};
use triton_services::{AudioStream, Command, PowerProfile};

use super::pages::{
    Elements, Setting, choice, group, host, level, options, picker, picker_or, placeholder, send,
    time_of_day, toggle,
};
use super::{DisplayMsg, Draft, Fit, Picker, Picking, SettingsMsg, State};
use crate::displays::{Display, Transform, refresh_label, resolution_label, scale_label};
use crate::niri::input::PowerKey;
use crate::panel::quick_settings::{QsMessage, sound_content};
use crate::prefs::{
    BLANK_CHOICES, DIM_CHOICES, LOCKED_OFF_CHOICES, NIGHT_KELVIN, SUSPEND_CHOICES, SuspendAfter,
};
use crate::schedule::Schedule;
use crate::shell::ShellMessage;
use crate::sounds::Sounds;
use crate::state::ShellState;

pub(super) fn displays(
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
        groups.push(screen(draft, shown, display, state, ctx));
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
    for (path, name, _) in &state.icc_profiles {
        let pick = SettingsMsg::ColorProfile(screen.clone(), Some(path.clone()));
        options.push((name.clone(), held == Some(path), pick));
    }
    let which = Picking::ColorProfile;
    let control = picker_or(
        "Not installed",
        "Color profile",
        settings.picking == Some(which),
        SettingsMsg::Pick(which),
        options,
        state,
        ctx,
    );
    let calibrated = held.map(|path| {
        state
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
                    on_click: Some(Box::new(send(SettingsMsg::ForgetArrangement(at)))),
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
    let held = state.night_schedule;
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
    let kelvin = state.night_temperature.clamp(low, high);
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
                on_click: Some(Box::new(display_msg(msg))),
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
        let numbered = match crate::display_label::number(shown, &display.name) {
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
                    DragPhase::End => DisplayMsg::Drop,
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
                on_click: Some(Box::new(display_msg(DisplayMsg::Select(d.name.clone())))),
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
    draft: &Draft,
    shown: &[Display],
    display: &Display,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let setup = display.setup;
    let open = draft.open;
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

pub(super) fn sound(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let audio = &state.system.audio;
    if !audio.available {
        return placeholder(Icon::VolumeOff, "No sound system", state);
    }
    let inner = width - 2.0 * m::ROW_PAD;
    let volume = if audio.muted { 0 } else { audio.volume };
    let volume_level = level(
        "settings-volume",
        (volume, state.max_volume()),
        QsMessage::SetVolume,
        inner,
        state,
        ctx,
    );
    let mute = || ShellMessage::QuickSettings(QsMessage::ToggleMute);
    let row = Setting::new("Volume")
        .glyph(Icon::VolumeUp)
        .subtitle(if audio.muted {
            "Muted".to_owned()
        } else {
            format!("{volume}%")
        })
        .control(toggle("settings-sound", !audio.muted, mute, state, ctx))
        .below(volume_level)
        .build(state);
    let amplify = state.over_amplify;
    let over = Setting::new("Over-amplification")
        .subtitle(format!(
            "Up to {}%; louder, and may distort",
            crate::prefs::AMPLIFIED
        ))
        .control(toggle(
            "settings-over-amplify",
            amplify,
            send(SettingsMsg::OverAmplify(!amplify)),
            state,
            ctx,
        ))
        .build(state);
    let mut page = vec![
        group("", [row, over], state),
        sound_content(state, host(width), ctx),
    ];
    if let (Some(level), false) = (settings.mic_level, audio.inputs.is_empty()) {
        let meter = Setting::new("Input level")
            .glyph(Icon::Mic)
            .subtitle("Speak to see it move")
            .below(meter(level, inner, state, ctx))
            .build(state);
        page.push(group("", [meter], state));
    }
    let speakers = speakers(audio, inner, state, ctx);
    if !speakers.is_empty() {
        page.push(group("Speakers", speakers, state));
    }
    if !audio.streams.is_empty() {
        let rows: Elements = audio
            .streams
            .iter()
            .map(|stream| app_volume(stream, width, state, ctx))
            .collect();
        page.push(group("Applications", rows, state));
    }
    let mut alerts = Elements::new();
    if !state.alerts.is_empty() {
        let held = state.alert.as_ref();
        let none = ("None".to_owned(), held.is_none(), SettingsMsg::Alert(None));
        let sounds = state.alerts.iter().map(|(name, path)| {
            let msg = SettingsMsg::Alert(Some(path.clone()));
            (name.clone(), held == Some(path), msg)
        });
        let choices = std::iter::once(none).chain(sounds).collect();
        alerts.push(
            Setting::new("Alert sound")
                .below(options(choices, state))
                .build(state),
        );
    }
    let alert_volume = audio.alert_volume.min(100);
    let alert_level = slider(
        NodeKey::named("settings-alert-volume"),
        f32::from(alert_volume) / 100.0,
        inner,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        |v| {
            let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
            ShellMessage::Settings(SettingsMsg::Service(Command::SetAlertVolume(percent)))
        },
    );
    alerts.push(
        Setting::new("Alert volume")
            .subtitle(format!("{alert_volume}%"))
            .below(alert_level)
            .build(state),
    );
    page.push(group("Alerts", alerts, state));
    page.push(group("Event sounds", event_sounds(state, ctx), state));
    page
}

/// Which of the shell's own sounds play, at the alert volume.
fn event_sounds(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let held = state.sounds;
    type Flip = fn(&mut Sounds) -> &mut bool;
    let mut rows: Vec<(&'static str, &'static str, Option<&'static str>, Flip)> = vec![
        (
            "settings-sound-notifications",
            "New notification",
            Some("Not while do not disturb is on, unless urgent"),
            |s| &mut s.notifications,
        ),
        (
            "settings-sound-volume",
            "Volume changed",
            Some("When the volume keys or the bar change it"),
            |s| &mut s.volume,
        ),
    ];
    if state.system.power.battery.is_some() {
        rows.push((
            "settings-sound-charger",
            "Charger plugged in or out",
            None,
            |s| &mut s.charger,
        ));
        rows.push(("settings-sound-battery", "Low battery", None, |s| {
            &mut s.low_battery
        }));
    }
    rows.into_iter()
        .map(|(key, title, subtitle, flip)| {
            let mut next = held;
            let on = *flip(&mut next);
            *flip(&mut next) = !on;
            let row = Setting::new(title).control(toggle(
                key,
                on,
                send(SettingsMsg::Sounds(next)),
                state,
                ctx,
            ));
            match subtitle {
                Some(s) => row.subtitle(s),
                None => row,
            }
            .build(state)
        })
        .collect()
}

/// Balance and a test of each speaker of the default output.
fn speakers(
    audio: &triton_services::Audio,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let mut rows = Elements::new();
    let sides = |side: &str| audio.channels.iter().any(|c| c.contains(side));
    if sides("left") && sides("right") {
        let balance = audio.balance;
        let about = match balance {
            0 => "Centred".to_owned(),
            b if b < 0 => format!("{}% to the left", b.unsigned_abs()),
            b => format!("{b}% to the right"),
        };
        let level = slider(
            NodeKey::named("settings-balance"),
            (f32::from(balance) + 100.0) / 200.0,
            width,
            SliderOptions::default(),
            &state.theme,
            ctx.interaction,
            ctx.anim,
            |v| {
                let balance = (v.clamp(0.0, 1.0) * 200.0 - 100.0).round() as i8;
                // Close to the middle is the middle, so it is easy to find again.
                let balance = if balance.abs() < 4 { 0 } else { balance };
                ShellMessage::Settings(SettingsMsg::Service(Command::SetBalance(balance)))
            },
        );
        rows.push(
            Setting::new("Balance")
                .subtitle(about)
                .below(level)
                .build(state),
        );
    }
    if !audio.channels.is_empty() {
        let tests = audio.channels.iter().map(|position| {
            button(
                &state.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named(&format!("settings-test-{position}")),
                    label: speaker_name(position),
                    tone: ButtonTone::Tonal,
                    size: ButtonSize::S,
                    on_click: Some(Box::new(send(SettingsMsg::Service(Command::TestSpeaker(
                        position.clone(),
                    ))))),
                    ..Button::default()
                },
            )
        });
        let buttons = row().w(width).wrap().gap(m::ROW_GAP).children(tests);
        rows.push(
            Setting::new("Test")
                .subtitle("Each speaker says where it is")
                .below(buttons)
                .build(state),
        );
    }
    rows
}

/// What a speaker position is called, from `PulseAudio`'s name for it.
fn speaker_name(position: &str) -> String {
    let named = match position {
        "mono" => "Mono",
        "front-left" => "Left",
        "front-right" => "Right",
        "front-center" => "Centre",
        "lfe" => "Subwoofer",
        "rear-left" => "Rear left",
        "rear-right" => "Rear right",
        "rear-center" => "Rear centre",
        "side-left" => "Side left",
        "side-right" => "Side right",
        other => {
            let mut name = other.replace('-', " ");
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            return name;
        }
    };
    named.to_owned()
}

/// How loud the microphone is now, as a bar.
fn meter(
    level: u8,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let scheme = &state.theme.scheme;
    let height = 8.0;
    let target = width * f32::from(level.min(100)) / 100.0;
    let fill = ctx
        .anim
        .spring_px("settings-mic-meter", target, Spring::EFFECTS);
    box_()
        .w(width)
        .h(height)
        .pill(height)
        .clip()
        .bg(Rgba::from_color(scheme.secondary_container))
        .child(
            box_()
                .w(fill.clamp(0.0, width))
                .h(height)
                .pill(height)
                .bg(Rgba::from_color(scheme.primary)),
        )
}

/// One application's own level.
fn app_volume(
    stream: &AudioStream,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (index, muted) = (stream.index, stream.muted);
    let volume = if muted { 0 } else { stream.volume.min(100) };
    let level = slider(
        NodeKey::named(&format!("settings-stream-{index}")),
        f32::from(volume) / 100.0,
        width - 2.0 * m::ROW_PAD,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
            let command = Command::SetStreamVolume(index, percent);
            ShellMessage::Settings(SettingsMsg::Service(command))
        },
    );
    let mute = switch(
        NodeKey::named(&format!("settings-stream-mute-{index}")),
        !muted,
        false,
        &state.theme,
        ctx.interaction,
        ctx.anim,
        send(SettingsMsg::Service(Command::SetStreamMuted(index, !muted))),
    );
    let about = if muted {
        "Muted".to_owned()
    } else {
        format!("{volume}%")
    };
    Setting::new(stream.app.clone())
        .subtitle(about)
        .control(mute)
        .below(level)
        .build(state)
}

pub(super) fn power(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let power = &state.system.power;
    let mut page = Elements::new();
    if let Some(battery) = &power.battery {
        let mut charge = format!("{}%", battery.percent);
        if battery.charging {
            charge.push_str(" · charging");
        }
        if let Some(minutes) = battery.seconds_left.map(|s| s.div_ceil(60)) {
            let (hours, minutes) = (minutes / 60, minutes % 60);
            let until = if battery.charging {
                "until full"
            } else {
                "left"
            };
            charge.push_str(&format!(" · {hours} h {minutes:02} min {until}"));
        }
        let row = Setting::new("Battery")
            .glyph(Icon::BatteryFull)
            .subtitle(charge)
            .build(state);
        let mut rows = vec![row];
        if let Some(held) = power.charge_limit {
            rows.push(charge_limit(held, state));
        }
        if let Some(action) = power.critical_action.as_deref() {
            rows.push(critical_action(action, state));
        }
        page.push(group("", rows, state));
    }
    let rows: Elements = power
        .profiles
        .iter()
        .map(|&profile| profile_row(profile, power.active_profile == Some(profile), state))
        .collect();
    let mut rows = rows;
    if power.battery.is_some() && power.profiles.contains(&PowerProfile::PowerSaver) {
        rows.push(low_battery_saver(state, ctx));
    }
    if !rows.is_empty() {
        page.push(group("Power mode", rows, state));
    }
    if !state.system.kept_awake.is_empty() {
        page.push(kept_awake(state));
    }
    page.push(screen_idle(state));
    page.push(suspend(state));
    page.push(buttons(state));
    page
}

/// GNOME's Automatic Power Saver, and why power saver is on while it holds.
fn low_battery_saver(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let on = state.low_battery_saver;
    let subtitle = if state.system.power.saver_held {
        "On because the battery is low; the mode before comes back once it charges"
    } else {
        "Turn on power saver when the battery is low"
    };
    Setting::new("Automatic power saver")
        .subtitle(subtitle)
        .control(toggle(
            "settings-low-battery-saver",
            on,
            send(SettingsMsg::LowBatterySaver(!on)),
            state,
            ctx,
        ))
        .build(state)
}

/// What `UPower` does when the battery runs out, set by the system.
fn critical_action(action: &str, state: &ShellState) -> Element<ShellMessage> {
    let does = match action {
        "PowerOff" => "Power off",
        "Hibernate" => "Hibernate",
        "HybridSleep" => "Hybrid sleep",
        "Suspend" => "Suspend",
        other => other,
    };
    Setting::new("When the battery is nearly empty")
        .subtitle(format!("{does}, as the system's power settings say"))
        .build(state)
}

/// Programs holding off sleep or the screen turning off, as they told logind.
fn kept_awake(state: &ShellState) -> Element<ShellMessage> {
    let rows: Elements = state
        .system
        .kept_awake
        .iter()
        .map(|inhibitor| {
            Setting::new(inhibitor.who.as_str())
                .subtitle(inhibitor.why.as_str())
                .build(state)
        })
        .collect();
    group("Kept awake by", rows, state)
}

/// Stopping short of full wears the battery less.
fn charge_limit(held: u8, state: &ShellState) -> Element<ShellMessage> {
    let options = [80, 90, 100].map(|percent| {
        let label = if percent == 100 {
            "Full".to_owned()
        } else {
            format!("{percent}%")
        };
        let msg = SettingsMsg::ChargeLimit(percent);
        (label, percent == held, msg)
    });
    Setting::new("Charge limit")
        .subtitle("Preserve battery health")
        .below(choice("settings-charge-limit", options, state))
        .build(state)
}

fn profile_row(profile: PowerProfile, active: bool, state: &ShellState) -> Element<ShellMessage> {
    let (title, about) = match profile {
        PowerProfile::PowerSaver => ("Power saver", "Longer battery life, lower performance"),
        PowerProfile::Balanced => ("Balanced", "Standard performance"),
        PowerProfile::Performance => ("Performance", "Higher performance, more power use"),
    };
    let scheme = &state.theme.scheme;
    let fill = Rgba::from_color(if active {
        scheme.secondary_container
    } else {
        scheme.surface_container
    });
    let ink = Rgba::from_color(scheme.on_surface);
    let glyph = if active {
        Icon::CheckCircle
    } else {
        Icon::Bolt
    };
    let mut row = Setting::new(title)
        .glyph(glyph)
        .subtitle(about)
        .build(state)
        .id(NodeKey::named(&format!("settings-profile-{title}")))
        .bg(fill)
        .hover_bg(fill.over(ink, STATE_LAYER.hover))
        .press_bg(fill.over(ink, STATE_LAYER.press))
        .on_click(send(SettingsMsg::PowerProfile(profile)));
    row.visual.fill = Some(fill);
    row
}

/// How long idle before the screen dims, and before it locks and goes off.
fn screen_idle(state: &ShellState) -> Element<ShellMessage> {
    let label = |minutes: u32| match minutes {
        0 => "Never".to_owned(),
        m => format!("{m} min"),
    };
    let (dim, blank) = (state.dim_after, state.blank_after);
    let mut rows = Elements::new();
    if state.system.brightness.is_some() {
        let options = DIM_CHOICES.map(|m| (label(m), m == dim, SettingsMsg::Idle(m, blank)));
        let row = Setting::new("Dim screen").below(choice("settings-dim", options, state));
        rows.push(row.build(state));
    }
    let options = BLANK_CHOICES.map(|m| (label(m), m == blank, SettingsMsg::Idle(dim, m)));
    let mut row = Setting::new("Turn off screen").below(choice("settings-blank", options, state));
    if state.auto_lock && state.lock_delay == 0 {
        row = row.subtitle("Also locks the screen");
    }
    rows.push(row.build(state));
    // Sooner once locked, as dux-shell's post-lock monitor timeout.
    let held = state.locked_off;
    let soon = |minutes: u32| match minutes {
        0 => "As usual".to_owned(),
        m => format!("{m} min"),
    };
    let options = |wanted: u32, with: fn(SuspendAfter, u32) -> SuspendAfter| {
        LOCKED_OFF_CHOICES.map(|m| (soon(m), m == wanted, SettingsMsg::LockedOff(with(held, m))))
    };
    if state.system.power.battery.is_some() {
        let on_battery = options(held.battery, |after, battery| SuspendAfter {
            battery,
            ..after
        });
        let row = Setting::new("Screen off once locked, on battery").below(choice(
            "settings-locked-off-battery",
            on_battery,
            state,
        ));
        rows.push(row.build(state));
    }
    let plugged_in = options(held.mains, |after, mains| SuspendAfter { mains, ..after });
    let title = if state.system.power.battery.is_some() {
        "Screen off once locked, plugged in"
    } else {
        "Screen off once locked"
    };
    let row = Setting::new(title).below(choice("settings-locked-off-mains", plugged_in, state));
    rows.push(row.build(state));
    group("When idle", rows, state)
}

/// The lid, where there is a battery to speak of one, and the power key.
fn buttons(state: &ShellState) -> Element<ShellMessage> {
    let mut rows = Elements::new();
    if state.system.power.battery.is_some() {
        let held = state.lid_suspends;
        let options = [(true, "Suspend"), (false, "Do nothing")]
            .map(|(on, label)| (label.to_owned(), on == held, SettingsMsg::LidSuspends(on)));
        let row = Setting::new("Lid close").below(choice("settings-lid", options, state));
        rows.push(row.build(state));
    }
    let held = state.input.power_key;
    let options = [
        (PowerKey::Suspend, "Suspend"),
        (PowerKey::Menu, "Power menu"),
        (PowerKey::Nothing, "Do nothing"),
    ]
    .map(|(key, label)| (label.to_owned(), key == held, SettingsMsg::PowerKey(key)));
    let row = Setting::new("Power button").below(choice("settings-power-key", options, state));
    rows.push(row.build(state));
    group("Buttons", rows, state)
}

/// How long idle before suspending, on battery and plugged in.
fn suspend(state: &ShellState) -> Element<ShellMessage> {
    let held = state.suspend;
    let options = |wanted: u32, with: fn(SuspendAfter, u32) -> SuspendAfter| {
        SUSPEND_CHOICES.map(|minutes| {
            let label = match minutes {
                0 => "Never".to_owned(),
                60 => "1 hour".to_owned(),
                m => format!("{m} min"),
            };
            let msg = SettingsMsg::SuspendAfter(with(held, minutes));
            (label, minutes == wanted, msg)
        })
    };
    let mut rows = Vec::new();
    if state.system.power.battery.is_some() {
        let on_battery = options(held.battery, |after, battery| SuspendAfter {
            battery,
            ..after
        });
        let row =
            Setting::new("On battery").below(choice("settings-suspend-battery", on_battery, state));
        rows.push(row.build(state));
    }
    let plugged_in = options(held.mains, |after, mains| SuspendAfter { mains, ..after });
    let row = Setting::new("Plugged in").below(choice("settings-suspend-mains", plugged_in, state));
    rows.push(row.build(state));
    group("Suspend when idle", rows, state)
}

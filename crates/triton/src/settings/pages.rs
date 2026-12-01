//! What each page holds. A setting is shown only if something obeys it.

use std::time::Duration;

use triton_design::color::{Color, STATE_LAYER, Variant, luminance};
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::settings as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    DragEvent, DragPhase, Edges, Element, ImageStyle, NodeKey, Rgba, ViewContext, box_, col, icon,
    image, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, ListFill, SegmentedItem, SegmentedStyle, SliderOptions, button,
    empty_state, list_group, list_row, list_row_text, segmented, slider, switch,
};
use triton_services::{AudioStream, Command, PowerProfile};

use super::{DisplayMsg, Draft, Fit, Page, Picker, SettingsMsg, State, ThemeList};
use crate::displays::{Display, Transform, refresh_label, resolution_label, scale_label};
use crate::niri_input::PowerKey;
use crate::panel::quick_settings::{
    Host, QsMessage, bluetooth_content, sound_content, wifi_content,
};
use crate::pictures::PictureKey;
use crate::prefs::{
    ACCENTS, Accent, BLANK_CHOICES, DIM_CHOICES, NIGHT_KELVIN, REVEAL_DELAYS, SUSPEND_CHOICES,
    SuspendAfter, seed_color,
};
use crate::schedule::Schedule;
use crate::shell::{Privacy, ShellMessage};
use crate::state::{BarMode, ShellState};
use crate::themes::CURSOR_SIZES;

pub(super) type Elements = Vec<Element<ShellMessage>>;

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    match settings.page {
        Page::Network => network(settings, state, width, ctx),
        Page::Bluetooth => bluetooth(state, width, ctx),
        Page::Displays => displays(settings, state, width, ctx),
        Page::Sound => sound(state, width, ctx),
        Page::Power => power(state),
        Page::Keyboard => super::keyboard_page::body(settings, state, width, ctx),
        Page::Pointer => super::pointer_page::body(state, width, ctx),
        Page::Shortcuts => super::keys_page::body(settings, state, width, ctx),
        Page::Appearance => appearance(settings, state, width, ctx),
        Page::Bar => bar(settings, state, ctx),
        Page::Notifications => notifications(state, ctx),
        Page::Windows => super::manage_pages::windows(settings, state, width, ctx),
        Page::Apps => super::manage_pages::apps(settings, state, ctx),
        Page::Privacy => super::manage_pages::privacy(state, ctx),
        Page::Users => super::system_pages::users(settings, state, ctx),
        Page::DateTime => super::system_pages::date_time(settings, state, ctx),
        Page::Region => super::system_pages::region(settings, state, ctx),
        Page::About => about(state),
    }
}

pub(super) fn send(msg: SettingsMsg) -> impl Fn() -> ShellMessage + 'static {
    move || ShellMessage::Settings(msg.clone())
}

// ── Building blocks ──────────────────────────────────────────────────────────

/// One setting: what it is on the left, its control on the right, anything
/// wider underneath. [`group`] rounds it by its place.
#[derive(Default)]
pub(super) struct Setting {
    glyph: Option<Icon>,
    title: String,
    subtitle: Option<String>,
    control: Option<Element<ShellMessage>>,
    below: Option<Element<ShellMessage>>,
}

impl Setting {
    pub(super) fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub(super) fn glyph(mut self, glyph: Icon) -> Self {
        self.glyph = Some(glyph);
        self
    }

    pub(super) fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub(super) fn control(mut self, control: Element<ShellMessage>) -> Self {
        self.control = Some(control);
        self
    }

    pub(super) fn below(mut self, below: Element<ShellMessage>) -> Self {
        self.below = Some(below);
        self
    }

    pub(super) fn build(self, state: &ShellState) -> Element<ShellMessage> {
        let theme = &state.theme;
        let mut line = row()
            .min_h(m::ROW_HEIGHT)
            .py(m::HEADING_GAP)
            .gap(m::ROW_GAP)
            .items_center();
        if let Some(glyph) = self.glyph {
            line = line.child(icon(
                glyph,
                IconStyle::Outlined,
                SIZE.icon_m,
                Rgba::from_color(theme.scheme.on_surface),
            ));
        }
        line = line
            .child(row().flex_1().min_w(0.0).child(list_row_text(
                &self.title,
                self.subtitle.as_deref(),
                false,
                theme,
            )))
            .child_opt(self.control);
        let mut el = col().px(m::ROW_PAD).child(line);
        if let Some(below) = self.below {
            el = el.child(col().p(Edges::new(0.0, 0.0, m::ROW_PAD, 0.0)).child(below));
        }
        el
    }
}

/// A titled run of connected rows.
pub(super) fn group(
    title: &str,
    rows: impl IntoIterator<Item = Element<ShellMessage>>,
    state: &ShellState,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let mut el = col().gap(m::HEADING_GAP);
    if !title.is_empty() {
        el = el.child(row().px(m::ROW_PAD).child(text(
            title.to_owned(),
            TypeStyle::LABEL_L,
            theme.scheme.primary,
        )));
    }
    el.child(list_group(ListFill::Container, theme, rows))
}

pub(super) fn placeholder(glyph: Icon, title: &str, state: &ShellState) -> Elements {
    vec![
        col()
            .py(m::PAD)
            .child(empty_state(Some(glyph), title, None, &state.theme)),
    ]
}

pub(super) fn toggle(
    key: &'static str,
    on: bool,
    msg: impl Fn() -> ShellMessage + 'static,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    switch(
        NodeKey::named(key),
        on,
        false,
        &state.theme,
        ctx.interaction,
        ctx.anim,
        msg,
    )
}

fn level(
    key: &'static str,
    percent: u8,
    msg: fn(u8) -> QsMessage,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    slider(
        NodeKey::named(key),
        f32::from(percent.min(100)) / 100.0,
        width,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
            ShellMessage::QuickSettings(msg(percent))
        },
    )
}

fn host(width: f32) -> Host {
    Host {
        width,
        scrolls: false,
        fill: ListFill::Container,
        slider: triton_kit::SliderSurface::Standard,
    }
}

// ── Connect ──────────────────────────────────────────────────────────────────

fn network(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let rest = super::network_page::rest(settings, state, ctx);
    if !state.system.network.wifi_present {
        let wired = if state.system.network.wired_connected {
            "Connected by cable"
        } else {
            "No Wi-Fi hardware"
        };
        let mut page = placeholder(Icon::Lan, wired, state);
        page.extend(rest);
        return page;
    }
    let (controls, networks) = wifi_content(&settings.controls, state, host(width), ctx);
    let head = Setting::new("Wi-Fi")
        .glyph(Icon::Wifi)
        .control(row().gap(m::ROW_GAP).items_center().children(controls))
        .build(state);
    let mut page = vec![group("", [head], state), networks];
    page.extend(rest);
    page
}

fn bluetooth(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Elements {
    if !state.system.bluetooth.present {
        return placeholder(Icon::BluetoothDisabled, "No Bluetooth adapter", state);
    }
    let (controls, devices) = bluetooth_content(state, host(width), ctx);
    let head = Setting::new("Bluetooth")
        .glyph(Icon::Bluetooth)
        .control(row().children(controls))
        .build(state);
    vec![group("", [head], state), devices]
}

// ── Devices ──────────────────────────────────────────────────────────────────

fn displays(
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
    }

    let mut rows = Elements::new();
    if let Some(percent) = state.system.brightness {
        let slider = level(
            "settings-brightness",
            percent,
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
    if groups.is_empty() {
        return placeholder(Icon::Monitor, "Nothing to adjust on this display", state);
    }
    groups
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
                    .child(text(display.title(), TypeStyle::LABEL_L, ink).truncate()),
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

/// A row whose value opens the list it is chosen from.
pub(super) fn picker(
    title: &str,
    open: bool,
    toggle: SettingsMsg,
    options: Vec<(String, bool, SettingsMsg)>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    picker_or("Custom", title, open, toggle, options, state, ctx)
}

/// A [`picker`] whose button says `unset` when none of the options is held.
pub(super) fn picker_or(
    unset: &str,
    title: &str,
    open: bool,
    toggle: SettingsMsg,
    options: Vec<(String, bool, SettingsMsg)>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let held = options
        .iter()
        .find(|(_, held, _)| *held)
        .map_or_else(|| unset.to_owned(), |(label, ..)| label.clone());
    let value = button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(&format!("settings-pick-{title}")),
            label: held,
            tone: ButtonTone::Tonal,
            size: ButtonSize::S,
            on_click: Some(Box::new(send(toggle))),
            ..Button::default()
        },
    );
    let mut setting = Setting::new(title).control(value);
    if open {
        setting = setting.below(self::options(options, state));
    }
    setting.build(state)
}

/// The list a picker opens.
pub(super) fn options(
    options: Vec<(String, bool, SettingsMsg)>,
    state: &ShellState,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let rows = options.into_iter().map(|(label, held, msg)| {
        list_row(
            NodeKey::named(&format!("settings-option-{label}")),
            ListFill::Raised,
            held,
            theme,
            Some(Box::new(send(msg))),
            [list_row_text(&label, None, held, theme)],
        )
    });
    list_group(ListFill::Raised, theme, rows)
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
    if setup.on {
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

fn sound(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Elements {
    let audio = &state.system.audio;
    if !audio.available {
        return placeholder(Icon::VolumeOff, "No sound system", state);
    }
    let volume = if audio.muted { 0 } else { audio.volume };
    let slider = level(
        "settings-volume",
        volume,
        QsMessage::SetVolume,
        width - 2.0 * m::ROW_PAD,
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
        .below(slider)
        .build(state);
    let mut page = vec![
        group("", [row], state),
        sound_content(state, host(width), ctx),
    ];
    if !audio.streams.is_empty() {
        let rows: Elements = audio
            .streams
            .iter()
            .map(|stream| app_volume(stream, width, state, ctx))
            .collect();
        page.push(group("Applications", rows, state));
    }
    if !state.alerts.is_empty() {
        let held = state.alert.as_ref();
        let none = ("None".to_owned(), held.is_none(), SettingsMsg::Alert(None));
        let sounds = state.alerts.iter().map(|(name, path)| {
            let msg = SettingsMsg::Alert(Some(path.clone()));
            (name.clone(), held == Some(path), msg)
        });
        let choices = std::iter::once(none).chain(sounds).collect();
        let row = Setting::new("Alert sound").below(options(choices, state));
        page.push(group("", [row.build(state)], state));
    }
    page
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

fn power(state: &ShellState) -> Elements {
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
        page.push(group("", rows, state));
    }
    let rows: Elements = power
        .profiles
        .iter()
        .map(|&profile| profile_row(profile, power.active_profile == Some(profile), state))
        .collect();
    if !rows.is_empty() {
        page.push(group("Power mode", rows, state));
    }
    page.push(screen_idle(state));
    page.push(suspend(state));
    page.push(buttons(state));
    page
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

// ── Triton ───────────────────────────────────────────────────────────────────

fn appearance(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let theme = &state.theme;
    let dark = theme.variant == Variant::Dark;
    let modes = [
        (Variant::Dark, Icon::DarkMode, "Dark"),
        (Variant::Light, Icon::LightMode, "Light"),
    ];
    let mode = segmented(
        NodeKey::named("settings-mode"),
        SegmentedStyle::Large,
        Some(usize::from(!dark)),
        theme,
        modes
            .into_iter()
            .map(|(variant, glyph, label)| SegmentedItem {
                icon: Some(glyph),
                label: Some(label.to_owned()),
                on_click: Some(Box::new(send(SettingsMsg::Variant(variant)))),
            })
            .collect(),
    );
    let motion = toggle(
        "settings-motion",
        state.reduce_motion,
        send(SettingsMsg::ReduceMotion(!state.reduce_motion)),
        state,
        ctx,
    );
    vec![
        col()
            .gap(m::HEADING_GAP)
            .child(hero(width, state, ctx))
            .child(mode),
        schedule(state, width, ctx),
        accents(state),
        themes(settings, state, ctx),
        group(
            "Motion",
            [Setting::new("Reduce motion")
                .glyph(Icon::Animation)
                .subtitle("Use fades instead of motion")
                .control(motion)
                .build(state)],
            state,
        ),
    ]
}

/// Half-hour steps through the day, for the times of a schedule.
fn time_of_day(
    key: &'static str,
    title: &str,
    held: u16,
    with: impl Fn(u16) -> SettingsMsg + 'static,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    const STEPS: f32 = 47.0;
    let control = slider(
        NodeKey::named(key),
        f32::from(held / 30) / STEPS,
        width - 2.0 * m::ROW_PAD,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let at = (v.clamp(0.0, 1.0) * STEPS).round() as u16 * 30;
            ShellMessage::Settings(with(at))
        },
    );
    Setting::new(title)
        .subtitle(format!("{:02}:{:02}", held / 60, held % 60))
        .below(control)
        .build(state)
}

fn schedule(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let held = state.theme_schedule;
    let (from, to) = match held {
        Schedule::Times { from, to } => (from, to),
        _ => (7 * 60, 19 * 60),
    };
    let options = [
        (Schedule::Off, "Manual"),
        (Schedule::Sun, "Sunset to sunrise"),
        (Schedule::Times { from, to }, "Set times"),
    ]
    .map(|(wanted, label)| {
        let msg = SettingsMsg::Schedule(wanted);
        (label.to_owned(), wanted == held, msg)
    });
    let mut rows = vec![
        Setting::new("Schedule")
            .below(choice("settings-schedule", options, state))
            .build(state),
    ];
    if matches!(held, Schedule::Times { .. }) {
        rows.push(time_of_day(
            "settings-light-at",
            "Light mode starts",
            from,
            move |from| SettingsMsg::Schedule(Schedule::Times { from, to }),
            width,
            state,
            ctx,
        ));
        rows.push(time_of_day(
            "settings-dark-at",
            "Dark mode starts",
            to,
            move |to| SettingsMsg::Schedule(Schedule::Times { from, to }),
            width,
            state,
            ctx,
        ));
    }
    group("Dark mode", rows, state)
}

/// The cursor and icon themes.
fn themes(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (cursor, size) = &state.cursor;
    // What is in use is shown even if it is not among those found.
    let unlisted = (!state.themes.cursors.contains(cursor)).then_some(cursor);
    let cursors = unlisted
        .into_iter()
        .chain(&state.themes.cursors)
        .map(|name| {
            let msg = SettingsMsg::CursorTheme(name.clone());
            (name.clone(), name == cursor, msg)
        });
    let icons = state.themes.icons.iter().map(|name| {
        let msg = SettingsMsg::IconTheme(name.clone());
        (name.clone(), Some(name) == state.icon_theme.as_ref(), msg)
    });
    let sizes = CURSOR_SIZES.map(|s| (s.to_string(), s == *size, SettingsMsg::CursorSize(s)));
    let list = |which, title, options, ctx: &mut ViewContext<'_>| {
        let toggle = SettingsMsg::OpenList(which);
        picker(
            title,
            settings.list == Some(which),
            toggle,
            options,
            state,
            ctx,
        )
    };
    let rows = [
        list(ThemeList::Cursors, "Cursor theme", cursors.collect(), ctx),
        Setting::new("Cursor size")
            .below(choice("settings-cursor-size", sizes, state))
            .build(state),
        list(ThemeList::Icons, "Icon theme", icons.collect(), ctx),
    ];
    group("Cursor and icons", rows, state)
}

/// The wallpaper, and the way to another.
fn hero(width: f32, state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let picture = hero_key(state).and_then(|key| state.pictures.get(&key));
    let back = match picture {
        Some(id) => image(id, ImageStyle::default()),
        None => box_().bg(Rgba::from_color(theme.scheme.surface_container_high)),
    };
    let change = button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("settings-wallpaper"),
            label: "Change wallpaper".to_owned(),
            lead_icon: Some(Icon::Wallpaper),
            tone: ButtonTone::Tonal,
            size: ButtonSize::S,
            on_click: Some(Box::new(send(SettingsMsg::ChooseWallpaper))),
            ..Button::default()
        },
    );
    box_()
        .w(width)
        .h(m::HERO)
        .child(back.w(width).h(m::HERO).rounded(m::HERO_RADIUS))
        .child(
            row()
                .absolute()
                .inset_all(0.0)
                .justify_end()
                .items_end()
                .p(Edges::all(m::ROW_PAD))
                .child(change),
        )
}

/// The picture the Appearance page shows, if there is a file to show.
pub(crate) fn hero_key(state: &ShellState) -> Option<PictureKey> {
    let output = state.target_output_name().unwrap_or_default();
    state
        .wallpaper
        .path_for(output)
        .map(|path| PictureKey::Hero(path.clone()))
}

fn accents(state: &ShellState) -> Element<ShellMessage> {
    let theme = &state.theme;
    let current = state.accent;
    let swatch = |accent: Accent, label: &str, color: Color, glyph: Option<Icon>| {
        let (fill, bright) = (Rgba::from_color(color), luminance(color) > 0.4);
        let selected = accent == current;
        let mark = if selected { Some(Icon::Check) } else { glyph };
        let ink = Rgba::from_color(if bright {
            triton_design::swatch::INK_ON_BRIGHT
        } else {
            triton_design::swatch::INK_ON_DARK
        });
        col()
            .id(NodeKey::named(&format!("settings-accent-{label}")))
            .flex_1()
            .py(m::HEADING_GAP)
            .gap(m::HEADING_GAP)
            .items_center()
            .rounded(m::NAV_HEIGHT * 0.5)
            .hover_bg(Rgba::from_color(theme.scheme.on_surface).with_alpha(STATE_LAYER.hover))
            .on_click(send(SettingsMsg::Accent(accent)))
            .child(
                box_()
                    .size(m::SWATCH, m::SWATCH)
                    .wave()
                    .bg(fill)
                    .items_center()
                    .justify_center()
                    .child_opt(mark.map(|g| icon(g, IconStyle::Filled, SIZE.icon_m, ink))),
            )
            .child(text(
                label.to_owned(),
                if selected {
                    TypeStyle::LABEL_L
                } else {
                    TypeStyle::BODY_S
                },
                theme.scheme.on_surface,
            ))
    };
    let mut line = row().w_full().child(swatch(
        Accent::Wallpaper,
        "Wallpaper",
        theme.scheme.primary_container,
        Some(Icon::Wallpaper),
    ));
    for (name, rgb) in ACCENTS {
        line = line.child(swatch(Accent::Seed(rgb), name, seed_color(rgb), None));
    }
    let card = col().p(Edges::all(m::ROW_PAD)).child(line);
    group("Accent", [card], state)
}

fn bar(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let choices = [
        (
            BarMode::Autohide,
            "Auto-hide",
            "Show when the pointer reaches the top edge",
        ),
        (BarMode::Pinned, "Pinned", "Always visible"),
        (BarMode::Hidden, "Hidden", "Show with Super+B"),
    ];
    let cards = row().gap(m::ROW_GAP).children(
        choices
            .into_iter()
            .map(|(mode, title, caption)| bar_choice(mode, title, caption, state)),
    );
    let mut page = vec![group(
        "Bar",
        [col().p(Edges::all(m::ROW_PAD)).child(cards)],
        state,
    )];
    if state.bar_mode == BarMode::Autohide {
        page.push(group("", [reveal_delay(state)], state));
    }
    let hints = toggle(
        "settings-key-hints",
        state.key_hints,
        send(SettingsMsg::KeyHints(!state.key_hints)),
        state,
        ctx,
    );
    let hints = Setting::new("Show key hints")
        .subtitle("What the keys do, under the launcher, switcher and the like")
        .control(hints)
        .build(state);
    page.push(group("", [hints], state));
    page.push(super::weather_page::section(&settings.weather, state, ctx));
    page.push(super::calendar_links::links(&settings.calendar, state, ctx));
    page
}

/// A choice that is easier to see than to name.
fn bar_choice(
    mode: BarMode,
    title: &str,
    caption: &str,
    state: &ShellState,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let selected = state.bar_mode == mode;
    let (fill, ink) = if selected {
        (scheme.secondary_container, scheme.on_secondary_container)
    } else {
        (scheme.surface_container_high, scheme.on_surface)
    };
    let (fill, ink) = (Rgba::from_color(fill), Rgba::from_color(ink));
    let primary = Rgba::from_color(scheme.primary);
    let mut screen = col()
        .h(m::OPTION_PREVIEW)
        .rounded(m::PREVIEW_RADIUS)
        .bg(Rgba::from_color(scheme.surface_container_lowest));
    screen = match mode {
        BarMode::Pinned => screen.child(box_().w_full().h(m::STRIP).bg(primary)),
        BarMode::Autohide => screen.p(Edges::all(m::HEADING_GAP)).items_center().child(
            box_()
                .w(m::ISLAND)
                .h(m::STRIP)
                .rounded(m::STRIP * 0.5)
                .bg(primary),
        ),
        BarMode::Hidden => screen,
    };
    let name = row()
        .gap(m::HEADING_GAP)
        .items_center()
        .child_opt(selected.then(|| icon(Icon::CheckCircle, IconStyle::Filled, SIZE.icon_s, ink)))
        .child(text(title.to_owned(), TypeStyle::LABEL_L, ink));
    col()
        .id(NodeKey::named(&format!("settings-bar-{title}")))
        .flex_1()
        .min_w(0.0)
        .p(Edges::all(m::ROW_PAD))
        .gap(m::HEADING_GAP)
        .rounded(m::PREVIEW_RADIUS + m::ROW_PAD * 0.5)
        .bg(fill)
        .hover_bg(fill.over(ink, STATE_LAYER.hover))
        .press_bg(fill.over(ink, STATE_LAYER.press))
        .on_click(send(SettingsMsg::BarMode(mode)))
        .child(screen)
        .child(name)
        .child(
            text(
                caption.to_owned(),
                TypeStyle::BODY_S,
                scheme.on_surface_variant,
            )
            .text_wrap(),
        )
}

fn reveal_delay(state: &ShellState) -> Element<ShellMessage> {
    let held = u64::try_from(state.reveal_delay.as_millis()).unwrap_or(u64::MAX);
    let options = REVEAL_DELAYS.map(|ms| {
        let label = if ms == 0 {
            "None".to_owned()
        } else {
            format!("{ms} ms")
        };
        let msg = SettingsMsg::RevealDelay(Duration::from_millis(ms));
        (label, ms == held, msg)
    });
    Setting::new("Reveal delay")
        .subtitle("Delay before the bar appears")
        .below(choice("settings-delay", options, state))
        .build(state)
}

/// A row of options, each with whether it is the one held.
pub(super) fn choice<const N: usize>(
    key: &str,
    options: [(String, bool, SettingsMsg); N],
    state: &ShellState,
) -> Element<ShellMessage> {
    segmented(
        NodeKey::named(key),
        SegmentedStyle::Standard,
        options.iter().position(|(_, held, _)| *held),
        &state.theme,
        options
            .into_iter()
            .map(|(label, _, msg)| SegmentedItem {
                icon: None,
                label: Some(label),
                on_click: Some(Box::new(send(msg))),
            })
            .collect(),
    )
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

fn notifications(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let dnd = state.inbox.dnd;
    let silence = toggle(
        "settings-dnd",
        dnd,
        send(SettingsMsg::DoNotDisturb(!dnd)),
        state,
        ctx,
    );
    let quiet = Setting::new("Do not disturb")
        .glyph(Icon::NotificationsOff)
        .subtitle("Only show urgent notifications")
        .control(silence)
        .build(state);
    let lock = state.lock_notifications;
    let on_lock = toggle(
        "settings-lock-notifications",
        lock,
        send(SettingsMsg::Privacy(Privacy::LockNotifications(!lock))),
        state,
        ctx,
    );
    let on_lock = Setting::new("Lock screen notifications")
        .glyph(Icon::Lock)
        .subtitle("Show which apps have notifications")
        .control(on_lock)
        .build(state);
    let mut page = vec![group("", [quiet, on_lock], state)];

    // Applications appear here once they have sent something.
    for app in &state.notice_apps.apps {
        let mut line = |what: &str, on: bool, msg| {
            let control = switch(
                NodeKey::named(&format!("settings-notice-{what}-{}", app.name)),
                on,
                false,
                &state.theme,
                ctx.interaction,
                ctx.anim,
                send(msg),
            );
            Setting::new(what).control(control).build(state)
        };
        let name = app.name.clone();
        let mut rows = vec![line(
            "Notifications",
            app.enabled,
            SettingsMsg::NoticeApp(name.clone(), !app.enabled, app.banners),
        )];
        if app.enabled {
            rows.push(line(
                "Banners",
                app.banners,
                SettingsMsg::NoticeApp(name, true, !app.banners),
            ));
        }
        page.push(group(&app.name, rows, state));
    }
    page
}

// ── System ───────────────────────────────────────────────────────────────────

fn about(state: &ShellState) -> Elements {
    let facts = [
        ("Triton", env!("CARGO_PKG_VERSION")),
        ("Compositor", "niri"),
        ("Settings file", "~/.config/triton/config.kdl"),
    ];
    let rows = facts
        .into_iter()
        .map(|(name, value)| Setting::new(name).subtitle(value).build(state));
    vec![group("", rows, state)]
}

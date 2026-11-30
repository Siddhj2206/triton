//! What each page holds. A setting is shown only if something obeys it.

use std::time::Duration;

use triton_design::color::{Color, STATE_LAYER, Variant, luminance};
use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::settings as m;
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::{
    Edges, Element, ImageStyle, NodeKey, Rgba, ViewContext, box_, col, icon, image, row, text,
};
use triton_kit::{
    Button, ButtonSize, ButtonTone, KeycapStyle, ListFill, SegmentedItem, SegmentedStyle,
    SliderOptions, button, empty_state, keycap, list_group, list_row_text, segmented, slider,
    switch,
};
use triton_services::PowerProfile;

use super::{Page, SettingsMsg, State};
use crate::niri_config;
use crate::panel::quick_settings::{
    Host, QsMessage, bluetooth_content, sound_content, wifi_content,
};
use crate::pictures::PictureKey;
use crate::prefs::{ACCENTS, Accent, REVEAL_DELAYS, SUSPEND_CHOICES, SuspendAfter, seed_color};
use crate::shell::ShellMessage;
use crate::state::{BarMode, ShellState};

type Elements = Vec<Element<ShellMessage>>;

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    match settings.page {
        Page::Network => network(settings, state, width, ctx),
        Page::Bluetooth => bluetooth(state, width, ctx),
        Page::Displays => displays(state, width, ctx),
        Page::Sound => sound(state, width, ctx),
        Page::Power => power(state),
        Page::Shortcuts => shortcuts(state),
        Page::Appearance => appearance(state, width, ctx),
        Page::Bar => bar(state),
        Page::Notifications => notifications(state, ctx),
        Page::About => about(state),
    }
}

fn send(msg: SettingsMsg) -> impl Fn() -> ShellMessage + 'static {
    move || ShellMessage::Settings(msg.clone())
}

// ── Building blocks ──────────────────────────────────────────────────────────

/// One setting: what it is on the left, its control on the right, anything
/// wider underneath. [`group`] rounds it by its place.
#[derive(Default)]
struct Setting {
    glyph: Option<Icon>,
    title: String,
    subtitle: Option<String>,
    control: Option<Element<ShellMessage>>,
    below: Option<Element<ShellMessage>>,
}

impl Setting {
    fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    fn glyph(mut self, glyph: Icon) -> Self {
        self.glyph = Some(glyph);
        self
    }

    fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    fn control(mut self, control: Element<ShellMessage>) -> Self {
        self.control = Some(control);
        self
    }

    fn below(mut self, below: Element<ShellMessage>) -> Self {
        self.below = Some(below);
        self
    }

    fn build(self, state: &ShellState) -> Element<ShellMessage> {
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
fn group(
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

fn placeholder(glyph: Icon, title: &str, state: &ShellState) -> Elements {
    vec![
        col()
            .py(m::PAD)
            .child(empty_state(Some(glyph), title, None, &state.theme)),
    ]
}

fn toggle(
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
    if !state.system.network.wifi_present {
        let wired = if state.system.network.wired_connected {
            "Connected by cable"
        } else {
            "No Wi-Fi hardware"
        };
        return placeholder(Icon::Lan, wired, state);
    }
    let (controls, networks) = wifi_content(&settings.controls, state, host(width), ctx);
    let head = Setting::new("Wi-Fi")
        .glyph(Icon::Wifi)
        .control(row().gap(m::ROW_GAP).items_center().children(controls))
        .build(state);
    vec![group("", [head], state), networks]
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

fn displays(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Elements {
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
    if let Some(on) = state.system.night_light {
        let msg = || ShellMessage::QuickSettings(QsMessage::ToggleNightLight);
        rows.push(
            Setting::new("Night light")
                .glyph(Icon::Nightlight)
                .subtitle("Warmer colors that are easier on the eyes")
                .control(toggle("settings-night", on, msg, state, ctx))
                .build(state),
        );
    }
    if rows.is_empty() {
        return placeholder(Icon::Monitor, "Nothing to adjust on this display", state);
    }
    vec![group("", rows, state)]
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
    vec![
        group("", [row], state),
        sound_content(state, host(width), ctx),
    ]
}

fn power(state: &ShellState) -> Elements {
    let power = &state.system.power;
    let mut page = Elements::new();
    if let Some(battery) = &power.battery {
        let charge = if battery.charging {
            format!("{}% · charging", battery.percent)
        } else {
            format!("{}%", battery.percent)
        };
        let row = Setting::new("Battery")
            .glyph(Icon::BatteryFull)
            .subtitle(charge)
            .build(state);
        page.push(group("", [row], state));
    }
    let rows: Elements = power
        .profiles
        .iter()
        .map(|&profile| profile_row(profile, power.active_profile == Some(profile), state))
        .collect();
    if !rows.is_empty() {
        page.push(group("Power mode", rows, state));
    }
    page.push(suspend(state));
    page
}

fn profile_row(profile: PowerProfile, active: bool, state: &ShellState) -> Element<ShellMessage> {
    let (title, about) = match profile {
        PowerProfile::PowerSaver => ("Power saver", "Longer battery, less speed"),
        PowerProfile::Balanced => ("Balanced", "The usual choice"),
        PowerProfile::Performance => ("Performance", "More speed, more power"),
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

fn shortcuts(state: &ShellState) -> Elements {
    let theme = &state.theme;
    let rows = niri_config::shortcuts().map(|(keys, title)| {
        let caps = row().gap(m::HEADING_GAP).children(
            keys.split('+')
                .map(|key| keycap(key.to_owned(), KeycapStyle::Flat, theme)),
        );
        Setting::new(title).control(caps).build(state)
    });
    vec![group("", rows, state)]
}

// ── Triton ───────────────────────────────────────────────────────────────────

fn appearance(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Elements {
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
        accents(state),
        group(
            "Motion",
            [Setting::new("Reduce motion")
                .glyph(Icon::Animation)
                .subtitle("Short fades instead of movement")
                .control(motion)
                .build(state)],
            state,
        ),
    ]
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
        let ink = if bright {
            Rgba::new(0.0, 0.0, 0.0, 0.85)
        } else {
            Rgba::new(1.0, 1.0, 1.0, 0.95)
        };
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

fn bar(state: &ShellState) -> Elements {
    let choices = [
        (
            BarMode::Autohide,
            "Reveal on edge",
            "Shows when the pointer is at the top",
        ),
        (BarMode::Pinned, "Pinned", "Always there, windows sit below"),
        (BarMode::Hidden, "Hidden", "Only on its shortcut, Super+B"),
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
        .subtitle("How long the pointer rests at the edge")
        .below(choice("settings-delay", options, state))
        .build(state)
}

/// A row of options, each with whether it is the one held.
fn choice<const N: usize>(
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
    let switch = toggle(
        "settings-dnd",
        dnd,
        send(SettingsMsg::DoNotDisturb(!dnd)),
        state,
        ctx,
    );
    let row = Setting::new("Do not disturb")
        .glyph(Icon::NotificationsOff)
        .subtitle("Only urgent notifications pop up")
        .control(switch)
        .build(state);
    vec![group("", [row], state)]
}

// ── System ───────────────────────────────────────────────────────────────────

fn about(state: &ShellState) -> Elements {
    let facts = [
        ("Triton", env!("CARGO_PKG_VERSION")),
        ("Compositor", "niri"),
        ("Your choices are kept in", "~/.config/triton/config.kdl"),
    ];
    let rows = facts
        .into_iter()
        .map(|(name, value)| Setting::new(name).subtitle(value).build(state));
    vec![group("", rows, state)]
}

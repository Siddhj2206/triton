//! What each page holds. A setting is shown only if something obeys it.

use triton_design::icon::{Icon, IconStyle};
use triton_design::metric::settings as m;
use triton_design::shape::SIZE;
use triton_engine::{Edges, Element, NodeKey, Rgba, ViewContext, col, icon, row};
use triton_kit::{
    Button, ButtonSize, ButtonTone, ListFill, SegmentedItem, SegmentedStyle, SliderOptions, button,
    empty_state, list_group, list_row, list_row_text, segmented, slider, switch,
};
use triton_kit::{SectionStyle, StateLayerExt, row_inks, section};

use super::{Page, SettingsMsg, State};
use crate::panel::quick_settings::{Host, QsMessage, bluetooth_content, wifi_content};
use crate::shell::ShellMessage;
use crate::state::ShellState;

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
        Page::Displays => super::devices_pages::displays(settings, state, width, ctx),
        Page::Sound => super::devices_pages::sound(settings, state, width, ctx),
        Page::Power => super::devices_pages::power(state, ctx),
        Page::Keyboard => super::keyboard_page::body(settings, state, width, ctx),
        Page::Pointer => super::pointer_page::body(state, width, ctx),
        Page::Printers => super::printers_page::body(state, ctx),
        Page::Shortcuts => super::keys_page::body(settings, state, width, ctx),
        Page::Appearance => super::triton_pages::appearance(settings, state, width, ctx),
        Page::Bar => super::triton_pages::bar(state, ctx),
        Page::Calendar => super::triton_pages::calendar(settings, state, ctx),
        Page::Notifications => super::triton_pages::notifications(state, ctx),
        Page::Windows => super::manage_pages::windows(settings, state, width, ctx),
        Page::Apps => super::manage_pages::apps(settings, state, ctx),
        Page::Privacy => super::manage_pages::privacy(state, ctx),
        Page::Users => super::system_pages::users(settings, state, ctx),
        Page::DateTime => super::system_pages::date_time(settings, state, ctx),
        Page::Region => super::system_pages::region(settings, state, ctx),
        Page::Accessibility => super::accessibility_page::body(state, ctx),
        Page::About => super::system_pages::about(settings, state, ctx),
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
    selected: bool,
    click: Option<(NodeKey, SettingsMsg)>,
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

    /// The choice in force among rows that are one choice: `secondary_container`,
    /// as a picked `list_row` is.
    pub(super) fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The whole row is the control: it answers the pointer and sends `msg`.
    pub(super) fn on_click(mut self, key: NodeKey, msg: SettingsMsg) -> Self {
        self.click = Some((key, msg));
        self
    }

    pub(super) fn build(self, state: &ShellState) -> Element<ShellMessage> {
        let theme = &state.theme;
        let (ink, _) = row_inks(self.selected, theme);
        let mut line = row()
            .min_h(m::ROW_HEIGHT)
            .py(m::HEADING_GAP)
            .gap(m::ROW_GAP)
            .items_center();
        if let Some(glyph) = self.glyph {
            line = line.child(icon(glyph, IconStyle::Outlined, SIZE.icon_m, ink));
        }
        line = line
            .child(row().flex_1().min_w(0.0).child(list_row_text(
                &self.title,
                self.subtitle.as_deref(),
                self.selected,
                theme,
            )))
            .child_opt(self.control);
        let mut el = col().px(m::ROW_PAD).child(line);
        if let Some(below) = self.below {
            el = el.child(col().p(Edges::new(0.0, 0.0, m::ROW_PAD, 0.0)).child(below));
        }
        // The group's fill, unless picked; set here so the state layers lie on it.
        let fill = if self.selected {
            Rgba::from_color(theme.scheme.secondary_container)
        } else {
            Rgba::from_color(theme.scheme.surface_container)
        };
        if self.selected || self.click.is_some() {
            el = el.bg(fill);
        }
        if let Some((key, msg)) = self.click {
            el = el.id(key).state_layers(fill, ink).on_click(send(msg));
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
    section(
        title,
        SectionStyle::Group,
        list_group(ListFill::Container, theme, rows),
        theme,
    )
}

pub(super) fn placeholder(glyph: Icon, title: &str, state: &ShellState) -> Elements {
    vec![
        col()
            .py(m::PAD)
            .child(empty_state(Some(glyph), title, None, &state.theme)),
    ]
}

pub(super) fn toggle(
    key: &str,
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

/// A slider from 0 to `max` percent.
pub(super) fn level(
    key: &'static str,
    (percent, max): (u8, u8),
    msg: fn(u8) -> QsMessage,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let max = f32::from(max.max(1));
    slider(
        NodeKey::named(key),
        f32::from(percent).min(max) / max,
        width,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let percent = (v.clamp(0.0, 1.0) * max).round() as u8;
            ShellMessage::QuickSettings(msg(percent))
        },
    )
}

pub(super) fn host(width: f32) -> Host {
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
    let open = state
        .settings
        .as_ref()
        .and_then(|s| s.controls.device.as_deref());
    let (controls, devices) = bluetooth_content(state, open, host(width), ctx);
    let head = Setting::new("Bluetooth")
        .glyph(Icon::Bluetooth)
        .control(row().children(controls))
        .build(state);
    vec![group("", [head], state), devices]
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

/// Half-hour steps through the day, for the times of a schedule.
pub(super) fn time_of_day(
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

// ── System ───────────────────────────────────────────────────────────────────

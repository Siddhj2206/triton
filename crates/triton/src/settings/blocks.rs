//! The rows and controls every page is built from. A setting is shown only
//! if something obeys it.

use crate::metric::settings as m;
use crate::settings::{OpenList, Picking, SettingsMsg};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::surfaces::panel::quick_settings::{Host, QsMessage};
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::SIZE;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, NodeKey, ViewContext, col, icon, row};
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, ListFill, SectionStyle, SegmentedItem,
    SegmentedStyle, button, empty_state, icon_button, list_group, list_row, list_row_text,
    page_heading, row_inks, section, segmented, slider, switch,
};

type Message = Element<ShellMessage>;

pub(super) type Elements = Vec<Element<ShellMessage>>;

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
        let glyph = self
            .glyph
            .map(|g| icon(g, IconStyle::Outlined, SIZE.icon_m, ink));
        let text = row().flex_1().min_w(0.).child(list_row_text(
            &self.title,
            self.subtitle.as_deref(),
            self.selected,
            theme,
        ));
        let (key, on_click) = self
            .click
            .map(|(key, msg)| (key, ClickHandler::new(send(msg))))
            .unzip();
        list_row(
            triton_kit::ListRow {
                key,
                selected: self.selected,
                on_click,
                below: self.below,
            },
            theme,
            glyph.into_iter().chain([text]).chain(self.control),
        )
    }
}

#[cfg(test)]
thread_local! {
    /// Every group heading built, so a test can check search reaches each.
    pub(super) static GROUPS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A titled run of connected rows.
pub(super) fn group(
    title: &str,
    rows: impl IntoIterator<Item = Element<ShellMessage>>,
    state: &ShellState,
) -> Element<ShellMessage> {
    #[cfg(test)]
    GROUPS.with(|g| g.borrow_mut().push(title.to_owned()));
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

pub(super) struct PageCtx<'a, 'b> {
    pub width: f32,
    pub state: &'a ShellState,
    pub ctx: &'a mut ViewContext<'b>,
}

pub(super) fn toggle(
    key: &str,
    on: bool,
    msg: impl Fn() -> ShellMessage + 'static,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    switch(
        triton_kit::Switch {
            key: NodeKey::named(key),
            checked: on,
            disabled: false,
        },
        &state.theme,
        ctx.widgets(),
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
        triton_kit::Slider::new(
            NodeKey::named(key),
            f32::from(percent).min(max) / max,
            width,
        ),
        &state.theme,
        ctx.widgets(),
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
        ctx.widgets(),
        Button::new(format!("settings-pick-{title}"), held)
            .tone(ButtonTone::Tonal)
            .size(ButtonSize::S)
            .on_click(send(toggle)),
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
            triton_kit::ListRow {
                key: Some(NodeKey::named(&format!("settings-option-{label}"))),
                selected: held,
                on_click: Some(ClickHandler::new(send(msg))),
                below: None,
            },
            theme,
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
        triton_kit::Slider::new(
            NodeKey::named(key),
            f32::from(held / 30) / STEPS,
            width - 2.0 * m::ROW_PAD,
        )
        .stepped(STEPS as u32),
        &state.theme,
        ctx.widgets(),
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
            .map(|(label, _, msg)| SegmentedItem::new().label(label).on_click(send(msg)))
            .collect(),
    )
}

/// A row whose button opens a list of things to add.
pub(super) fn picker_row(
    title: &str,
    label: &str,
    open: bool,
    which: Picking,
    options: Vec<(String, bool, SettingsMsg)>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let key = format!("settings-add-{title}");
    let toggle = small(
        &key,
        label,
        ButtonTone::Tonal,
        SettingsMsg::Toggle(OpenList::Pick(which)),
        state,
        ctx,
    );
    let mut setting = Setting::new(title).control(toggle);
    if open {
        setting = setting.below(self::options(options, state));
    }
    setting.build(state)
}

pub(super) fn small(
    key: &str,
    label: &str,
    tone: ButtonTone,
    on: SettingsMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    button(
        &state.theme,
        ctx.widgets(),
        Button::new(key, label)
            .tone(tone)
            .size(ButtonSize::S)
            .on_click(send(on)),
    )
}

pub(super) fn flip(
    key: &str,
    on: bool,
    to: SettingsMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    switch(
        triton_kit::Switch {
            key: NodeKey::named(key),
            checked: on,
            disabled: false,
        },
        &state.theme,
        ctx.widgets(),
        send(to),
    )
}

/// Trailing chevron for a clickable row that drills into a sub-page.
pub(super) fn chevron(state: &ShellState) -> Message {
    icon(
        Icon::ChevronRight,
        IconStyle::Outlined,
        SIZE.icon_m,
        state.theme.scheme.on_surface_variant,
    )
    .flex_shrink(0.0)
}

/// Trailing expand/collapse chevron for an inline disclosure row.
pub(super) fn disclosure_chevron(open: bool, state: &ShellState) -> Message {
    icon(
        if open {
            Icon::ExpandLess
        } else {
            Icon::ExpandMore
        },
        IconStyle::Outlined,
        SIZE.icon_m,
        state.theme.scheme.on_surface_variant,
    )
    .flex_shrink(0.0)
}

/// Header for a grounded Settings drill-in sub-page: back button, page title,
/// and an optional trailing action (such as Save or Add).
pub(super) fn subpage_header(
    key: &str,
    title: &str,
    on_back: SettingsMsg,
    trailing: Option<Message>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let back = icon_button(
        &state.theme,
        ctx.widgets(),
        IconButton::new(key, Icon::ArrowBack)
            .tone(ButtonTone::Text)
            .size(ButtonSize::M)
            .on_click(send(on_back)),
    );
    row()
        .w_full()
        .gap(m::ROW_GAP)
        .items_center()
        .child(back)
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(page_heading(title, None, &state.theme)),
        )
        .child_opt(trailing)
}

pub(super) fn editor_button(
    key: &str,
    (label, lead_icon): (&str, Option<Icon>),
    tone: ButtonTone,
    disabled: bool,
    on: SettingsMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let mut spec = Button::new(key, label)
        .tone(tone)
        .size(ButtonSize::S)
        .disabled(disabled)
        .on_click(send(on));
    if let Some(icon) = lead_icon {
        spec = spec.lead_icon(icon);
    }
    button(&state.theme, ctx.widgets(), spec)
}

pub(super) fn editor_input(
    key: &str,
    value: &triton_kit::TextInputState,
    hint: &str,
    lead_icon: Option<Icon>,
    typed: impl Fn(crate::keys::KeyPress) -> SettingsMsg + 'static,
    state: &ShellState,
    ctx: &ViewContext<'_>,
) -> Message {
    let mut spec = triton_kit::TextInput::new(key, hint)
        .radius(triton_design::shape::RADII.sm)
        .on_event(move |event| {
            Some(ShellMessage::Settings(typed(
                crate::keys::KeyPress::from_event(event)?,
            )))
        });
    if let Some(icon) = lead_icon {
        spec = spec.lead_icon(icon);
    }
    triton_kit::text_input(&state.theme, ctx.interaction, value, spec)
}

pub(super) fn switch_row(
    key: &str,
    title: &str,
    subtitle: Option<&str>,
    on: bool,
    msg: SettingsMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let mut row = Setting::new(title);
    if let Some(subtitle) = subtitle {
        row = row.subtitle(subtitle);
    }
    row.control(toggle(key, on, send(msg), state, ctx))
        .build(state)
}

pub(super) struct ResetDialog {
    pub key: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    pub confirm: &'static str,
    pub cancel: SettingsMsg,
    pub accept: SettingsMsg,
}

pub(super) fn reset_dialog(
    spec: ResetDialog,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    triton_kit::confirm_dialog(
        &state.theme,
        ctx.widgets(),
        triton_kit::ConfirmDialog {
            key: NodeKey::named(spec.key),
            icon: Some(Icon::RestartAlt),
            title: spec.title.to_owned(),
            body: spec.body.to_owned(),
            cancel_label: "Cancel".to_owned(),
            confirm_label: spec.confirm.to_owned(),
            destructive: true,
            on_cancel: ClickHandler::new(send(spec.cancel.clone())),
            on_dismiss: Some(ClickHandler::new(send(spec.cancel))),
            on_confirm: ClickHandler::new(send(spec.accept)),
        },
    )
}

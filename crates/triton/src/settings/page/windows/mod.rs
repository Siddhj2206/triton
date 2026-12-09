//! The Windows page: niri's layout and window rules.

pub(crate) mod draft;

use std::collections::BTreeSet;

use crate::keys::KeyPress;
use crate::metric::settings as m;
use crate::niri::layout::{Center, Column, Layout, Values};
use crate::niri::window_rules::{
    ExternalRule, Opens, RuleWidth, Scope, WindowRule, default_window_rules,
};
use crate::settings::blocks::{Elements, Setting, choice, flip, group, send};
use crate::settings::{SettingsMsg, State};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::util::fuzzy;
use draft::{
    DEFAULT_FIXED_HEIGHT, DEFAULT_FIXED_WIDTH, DEFAULT_OPACITY, DEFAULT_RADIUS, RuleEditor,
    RuleField, WindowRuleMsg, WindowRulesModal,
};
use triton_design::icon::Icon;
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Edges, Element, InputEvent, NodeKey, Rgba, ViewContext, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, ConfirmDialog, DialogCard, DividerStyle,
    IconButton, ListFill, Orientation, PillStatus, ScrollAreaOptions, ScrollExtent, SearchField,
    SearchMode, SectionStyle, SegmentedItem, SegmentedStyle, SliderOptions, TagSize, TextInput,
    button, chip, chip_strip, confirm_dialog, dialog_card, divider, icon_button, list_group,
    modal_overlay, scroll_area, search_field, section, section_header, segmented, slider, switch,
    tag, text_input,
};
use triton_services::apps::{App, find_by_app_id};

type Message = Element<ShellMessage>;

/// A focus ring or border: its title and key, whether it is on and how wide,
/// and how to change those.
type Outline = (
    (&'static str, &'static str, Option<bool>, Option<u16>),
    fn(&mut Values, bool),
    fn(&mut Values, u16),
);

const MODAL_WIDTH: f32 = 540.0;
const FIXED_WIDTH_MIN: u16 = 200;
const FIXED_WIDTH_MAX: u16 = 2400;
const FIXED_HEIGHT_MIN: u16 = 200;
const FIXED_HEIGHT_MAX: u16 = 1600;
const HEIGHT_PRESETS: [u16; 4] = [480, 640, 800, 1000];
const MAX_APP_CHIPS: usize = 8;

fn rule_msg(msg: WindowRuleMsg) -> impl Fn() -> ShellMessage + 'static {
    send(SettingsMsg::WindowRule(msg))
}

// ── Layout ───────────────────────────────────────────────────────────────────

/// The layout with one setting of ours changed.
fn with(layout: &Layout, change: impl FnOnce(&mut Values)) -> SettingsMsg {
    let mut next = layout.clone();
    change(&mut next.ours);
    SettingsMsg::Layout(Box::new(next))
}

/// A slider over whole pixels.
#[allow(
    clippy::too_many_arguments,
    reason = "a page view takes the window context positionally, like a kit widget"
)]
fn pixels(
    key: &str,
    title: &str,
    held: u16,
    (low, high): (u16, u16),
    layout: &Layout,
    set: fn(&mut Values, u16),
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let span = f32::from(high - low);
    let layout = layout.clone();
    let control = slider(
        NodeKey::named(key),
        f32::from(held.clamp(low, high) - low) / span,
        width - 2.0 * m::ROW_PAD,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let value = low + (v.clamp(0.0, 1.0) * span).round() as u16;
            ShellMessage::Settings(with(&layout, |values| set(values, value)))
        },
    );
    Setting::new(title)
        .subtitle(format!("{held} px"))
        .below(control)
        .build(state)
}

fn app_name(apps: &[App], app_id: &str) -> String {
    find_by_app_id(apps, app_id).map_or_else(|| app_id.to_owned(), |app| app.name.clone())
}

pub(super) fn body(
    _settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let layout = &state.window_layout;
    let now = layout.effective();
    let mut page = Elements::new();

    let columns = Column::ALL.map(|column| {
        let label = match column {
            Column::Third => "⅓",
            Column::Half => "½",
            Column::TwoThirds => "⅔",
            Column::Full => "Full",
            Column::Window => "Auto",
        };
        let to = with(layout, |v| v.column = Some(column));
        (label.to_owned(), now.column == Some(column), to)
    });
    let centers = Center::ALL.map(|center| {
        let label = match center {
            Center::Never => "Never",
            Center::Always => "Always",
            Center::OnOverflow => "When needed",
        };
        let to = with(layout, |v| v.center = Some(center));
        (label.to_owned(), now.center == Some(center), to)
    });
    let rows = [
        pixels(
            "settings-gaps",
            "Gaps",
            now.gaps.unwrap_or(0),
            (0, 48),
            layout,
            |v, n| v.gaps = Some(n),
            width,
            state,
            ctx,
        ),
        pixels(
            "settings-radius",
            "Corner radius",
            now.radius.unwrap_or(0),
            (0, 32),
            layout,
            |v, n| v.radius = Some(n),
            width,
            state,
            ctx,
        ),
        Setting::new("New window width")
            .below(choice("settings-column", columns, state))
            .build(state),
        Setting::new("Center focused column")
            .below(choice("settings-center", centers, state))
            .build(state),
    ];
    page.push(group("Layout", rows, state));

    let lines: [Outline; 2] = [
        (
            ("Focus ring", "settings-ring", now.ring, now.ring_width),
            |v, on| v.ring = Some(on),
            |v, n| v.ring_width = Some(n),
        ),
        (
            ("Border", "settings-border", now.border, now.border_width),
            |v, on| v.border = Some(on),
            |v, n| v.border_width = Some(n),
        ),
    ];
    for ((title, key, on, wide), set_on, set_width) in lines {
        let on = on == Some(true);
        let to = with(layout, |v| set_on(v, !on));
        let mut rows = vec![
            Setting::new(title)
                .control(flip(key, on, to, state, ctx))
                .build(state),
        ];
        if on {
            rows.push(pixels(
                &format!("{key}-width"),
                &format!("{title} width"),
                wide.unwrap_or(4),
                (1, 12),
                layout,
                set_width,
                width,
                state,
                ctx,
            ));
        }
        page.push(group("", rows, state));
    }

    page.extend(window_rules_section(state, ctx));
    page
}

// ── Window rules list ────────────────────────────────────────────────────────

fn rule_title_text(rule: &WindowRule, state: &ShellState) -> String {
    let base = if rule.app_id.is_empty() {
        "All windows".to_owned()
    } else {
        app_name(&state.apps, &rule.app_id)
    };
    if rule.title.is_empty() {
        base
    } else {
        format!("{base} · \"{}\"", rule.title)
    }
}

fn width_tag_label(width: RuleWidth) -> String {
    match width {
        RuleWidth::Proportion(Column::Third) => "Width ⅓".to_owned(),
        RuleWidth::Proportion(Column::Half) => "Width ½".to_owned(),
        RuleWidth::Proportion(Column::TwoThirds) => "Width ⅔".to_owned(),
        RuleWidth::Proportion(Column::Full) => "Width Full".to_owned(),
        RuleWidth::Proportion(Column::Window) => "Width Auto".to_owned(),
        RuleWidth::Fixed(px) => format!("Width {px}px"),
    }
}

fn rule_tags(rule: &WindowRule) -> Vec<(String, PillStatus)> {
    let mut tags = Vec::new();
    match rule.opens {
        Opens::AsUsual => {}
        Opens::Floating => tags.push(("Floating".to_owned(), PillStatus::Primary)),
        Opens::Maximized => tags.push(("Maximized".to_owned(), PillStatus::Primary)),
        Opens::Fullscreen => tags.push(("Fullscreen".to_owned(), PillStatus::Primary)),
    }
    if let Some(width) = rule.column_width {
        tags.push((width_tag_label(width), PillStatus::Neutral));
    }
    if let Some(height) = rule.window_height {
        tags.push((format!("Height {height}px"), PillStatus::Neutral));
    }
    if let Some(radius) = rule.radius {
        tags.push((format!("Radius {radius}px"), PillStatus::Neutral));
    }
    if let Some(percent) = rule.opacity {
        tags.push((format!("Opacity {percent}%"), PillStatus::Neutral));
    }
    if rule.blur {
        tags.push(("Blur".to_owned(), PillStatus::Neutral));
    }
    if rule.hidden {
        tags.push(("Hidden from share".to_owned(), PillStatus::Attention));
    }
    match rule.open_focused {
        Some(false) => tags.push(("Unfocused".to_owned(), PillStatus::Neutral)),
        Some(true) => tags.push(("Focused".to_owned(), PillStatus::Neutral)),
        None => {}
    }
    if tags.is_empty()
        && let Some(draw_bg) = rule.draw_border_with_background
    {
        let label = if draw_bg {
            "Border with background"
        } else {
            "No border background"
        };
        tags.push((label.to_owned(), PillStatus::Neutral));
    }
    tags
}

fn rule_card_row(
    index: usize,
    rule: &WindowRule,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let theme = &state.theme;
    let title = rule_title_text(rule, state);
    let scope_badge = match rule.scope {
        Scope::All => None,
        Scope::Tiled => Some("Tiled"),
        Scope::Floating => Some("Floating"),
    };

    let mut heading = row().w_full().gap(m::HEADING_GAP).items_center().child(
        text(
            title,
            TypeStyle::LABEL_L,
            Rgba::from_color(theme.scheme.on_surface),
        )
        .min_w(0.0)
        .truncate(),
    );
    if let Some(badge) = scope_badge {
        heading = heading.child(tag(badge, None, PillStatus::Neutral, TagSize::S, theme));
    }

    let summary_tags = rule_tags(rule);
    let tags_strip = (!summary_tags.is_empty()).then(|| {
        chip_strip(
            summary_tags
                .into_iter()
                .map(|(label, tone)| tag(&label, None, tone, TagSize::S, theme)),
        )
    });

    let left = col()
        .flex_1()
        .min_w(0.0)
        .gap(m::HEADING_GAP)
        .child(heading)
        .child_opt(tags_strip);

    let edit = icon_button(
        theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(&format!("settings-rule-edit-{index}")),
            icon: Icon::Edit,
            toggled: false,
            tone: ButtonTone::Text,
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::OpenEdit(index)))),
        },
    );
    let delete = icon_button(
        theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(&format!("settings-rule-delete-{index}")),
            icon: Icon::Delete,
            toggled: false,
            tone: ButtonTone::Destructive,
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::Delete(index)))),
        },
    );

    row()
        .w_full()
        .min_h(m::ROW_HEIGHT)
        .px(m::ROW_PAD)
        .py(m::ROW_GAP)
        .gap(m::ROW_GAP)
        .items_center()
        .child(left)
        .child(
            row()
                .gap(m::HEADING_GAP)
                .items_center()
                .child(edit)
                .child(delete),
        )
}

fn external_rule_row(ext: &ExternalRule, state: &ShellState) -> Message {
    let theme = &state.theme;
    let title = rule_title_text(&ext.rule, state);
    let scope_badge = match ext.rule.scope {
        Scope::All => None,
        Scope::Tiled => Some("Tiled"),
        Scope::Floating => Some("Floating"),
    };
    let mut heading = row().w_full().gap(m::HEADING_GAP).items_center().child(
        text(
            title,
            TypeStyle::LABEL_L,
            Rgba::from_color(theme.scheme.on_surface),
        )
        .min_w(0.0)
        .truncate(),
    );
    if let Some(badge) = scope_badge {
        heading = heading.child(tag(badge, None, PillStatus::Neutral, TagSize::S, theme));
    }
    let summary_tags = rule_tags(&ext.rule);
    let tags_strip = (!summary_tags.is_empty()).then(|| {
        chip_strip(
            summary_tags
                .into_iter()
                .map(|(label, tone)| tag(&label, None, tone, TagSize::S, theme)),
        )
    });
    let left = col()
        .flex_1()
        .min_w(0.0)
        .gap(m::HEADING_GAP)
        .child(heading)
        .child_opt(tags_strip);

    let source = text(
        ext.file.clone(),
        TypeStyle::BODY_S,
        Rgba::from_color(theme.scheme.on_surface_variant),
    );
    row()
        .w_full()
        .min_h(m::ROW_HEIGHT)
        .px(m::ROW_PAD)
        .py(m::ROW_GAP)
        .gap(m::ROW_GAP)
        .items_center()
        .child(left)
        .child(source)
}

fn window_rules_section(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let theme = &state.theme;
    let rules = &state.window_rules.rules;
    let mut out = Elements::new();

    // Header + toolbar row ("Window rules" + Reset defaults + Add window rule).
    let mut actions = row().gap(m::HEADING_GAP).items_center();
    if *rules != default_window_rules() {
        actions = actions.child(button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("settings-rules-reset"),
                label: "Reset defaults".to_owned(),
                lead_icon: Some(Icon::RestartAlt),
                tone: ButtonTone::Tonal,
                size: ButtonSize::S,
                on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::RequestReset))),
                ..Button::default()
            },
        ));
    }
    actions = actions.child(button(
        theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("settings-rules-add"),
            label: "Add window rule".to_owned(),
            lead_icon: Some(Icon::Add),
            tone: ButtonTone::Filled,
            size: ButtonSize::S,
            on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::OpenAdd))),
            ..Button::default()
        },
    ));

    let header = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(m::ROW_GAP)
        .child(section_header("Window rules", SectionStyle::Group, theme))
        .child(actions);

    let rows: Vec<Message> = if rules.is_empty() {
        vec![
            Setting::new("No window rules yet")
                .subtitle("Add a rule to customize how specific windows open or look.")
                .build(state),
        ]
    } else {
        rules
            .iter()
            .enumerate()
            .map(|(index, rule)| rule_card_row(index, rule, state, ctx))
            .collect()
    };

    out.push(
        col()
            .w_full()
            .gap(m::HEADING_GAP)
            .child(header)
            .child(list_group(ListFill::Container, theme, rows)),
    );

    if !state.window_rules.external.is_empty() {
        let ext_rows = state
            .window_rules
            .external
            .iter()
            .map(|ext| external_rule_row(ext, state));
        out.push(section(
            "From your niri config",
            SectionStyle::Group,
            list_group(ListFill::Container, theme, ext_rows),
            theme,
        ));
    }

    out
}

// ── Modal overlay ────────────────────────────────────────────────────────────

pub(super) fn modal(
    settings: &State,
    state: &ShellState,
    width: f32,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Option<Message> {
    match settings.window_rules.modal.as_ref()? {
        WindowRulesModal::ConfirmReset => Some(reset_confirm_modal(state, ctx)),
        WindowRulesModal::Editor(editor) => {
            Some(rule_editor_modal(editor, state, width, height, ctx))
        }
    }
}

fn reset_confirm_modal(state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    confirm_dialog(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        ConfirmDialog {
            key: NodeKey::named("settings-rules-reset-confirm"),
            icon: Some(Icon::RestartAlt),
            title: "Reset window rules?".to_owned(),
            body: "This restores Triton's default window rules and removes your custom rules."
                .to_owned(),
            cancel_label: "Cancel".to_owned(),
            confirm_label: "Reset".to_owned(),
            destructive: true,
            on_cancel: ClickHandler::new(rule_msg(WindowRuleMsg::Dismiss)),
            on_dismiss: Some(ClickHandler::new(rule_msg(WindowRuleMsg::Dismiss))),
            on_confirm: ClickHandler::new(rule_msg(WindowRuleMsg::ConfirmReset)),
        },
    )
}

fn modal_label(title: &str, subtitle: Option<&str>, state: &ShellState) -> Message {
    let s = &state.theme.scheme;
    col()
        .w_full()
        .gap(2.0)
        .child(text(
            title.to_owned(),
            TypeStyle::LABEL_L,
            Rgba::from_color(s.on_surface),
        ))
        .child_opt(subtitle.map(|sub| {
            text(
                sub.to_owned(),
                TypeStyle::BODY_S,
                Rgba::from_color(s.on_surface_variant),
            )
            .text_wrap()
        }))
}

fn modal_part_heading(title: &str, state: &ShellState) -> Message {
    text(
        title.to_owned(),
        TypeStyle::LABEL_L,
        Rgba::from_color(state.theme.scheme.primary),
    )
}

fn modal_switch_row(
    key: &str,
    title: &str,
    subtitle: Option<&str>,
    on: bool,
    on_toggle: WindowRuleMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let toggle = switch(
        NodeKey::named(key),
        on,
        false,
        &state.theme,
        ctx.interaction,
        ctx.anim,
        rule_msg(on_toggle),
    );
    row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(m::ROW_GAP)
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .child(modal_label(title, subtitle, state)),
        )
        .child(toggle)
}

fn modal_text_field(
    key: &str,
    field: RuleField,
    placeholder: &str,
    value: &triton_kit::TextInputState,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    text_input(
        &state.theme,
        ctx.interaction,
        ctx.text,
        value,
        TextInput {
            key: NodeKey::named(key),
            placeholder: placeholder.to_owned(),
            lead_icon: None,
            radius: RADII.md,
            error: None,
            on_event: Some(Box::new(move |event: &InputEvent| {
                let press = KeyPress::from_event(event)?;
                Some(ShellMessage::Settings(SettingsMsg::WindowRule(
                    WindowRuleMsg::Typed(field, press),
                )))
            })),
        },
    )
}

fn rule_editor_modal(
    editor: &RuleEditor,
    state: &ShellState,
    width: f32,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let theme = &state.theme;
    let card_width = (width - 32.0).clamp(320.0, MODAL_WIDTH);
    let inner_width = (card_width - 48.0).max(240.0);
    // Keep the scrollable body bounded so the dialog always fits comfortably inside the window.
    let max_body_height = (height - 200.0).clamp(220.0, (height - 64.0).max(320.0));

    let mut sections: Vec<Message> = Vec::new();

    // ── Part 1: Match ("Which windows?") ─────────────────────────────────────
    sections.push(modal_part_heading("Which windows?", state));
    sections.extend(match_part(editor, state, ctx));

    sections.push(divider(
        Orientation::Horizontal,
        DividerStyle::OnGlass,
        theme,
    ));

    // ── Part 2: Changes ("What to change?") ──────────────────────────────────
    sections.push(modal_part_heading("What to change?", state));
    sections.extend(changes_part(editor, inner_width, state, ctx));

    let body = scroll_area(
        NodeKey::named("settings-rule-modal-scroll"),
        ScrollExtent::AtMost(max_body_height),
        ScrollAreaOptions {
            gap: m::ROW_GAP,
            padding: Edges::new(2.0, 4.0, 2.0, 0.0),
            ..ScrollAreaOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        sections,
    );

    let title = if editor.target.is_some() {
        "Edit window rule"
    } else {
        "Add window rule"
    };
    let can_save = editor.can_save();
    let actions = vec![
        button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("settings-rule-modal-cancel"),
                label: "Cancel".to_owned(),
                tone: ButtonTone::Tonal,
                on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::Dismiss))),
                ..Button::default()
            },
        ),
        button(
            theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("settings-rule-modal-save"),
                label: "Save".to_owned(),
                tone: ButtonTone::Filled,
                disabled: !can_save,
                on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::Save))),
                ..Button::default()
            },
        ),
    ];

    let card = dialog_card(
        theme,
        DialogCard {
            key: NodeKey::named("settings-rule-modal"),
            icon: Some(Icon::WebAsset),
            title: title.to_owned(),
            subtitle: Some("Choose which windows match, then pick what to override.".to_owned()),
            width: Some(card_width),
            content: vec![body],
            actions,
            ..DialogCard::default()
        },
    );

    modal_overlay(
        NodeKey::named("settings-rule-modal-scrim"),
        Some(ClickHandler::new(rule_msg(WindowRuleMsg::Dismiss))),
        card,
    )
}

fn match_part(editor: &RuleEditor, state: &ShellState, ctx: &mut ViewContext<'_>) -> Vec<Message> {
    let theme = &state.theme;
    let mut parts = Vec::new();

    // Quick-pick currently open windows, deduplicated by (app_id, title).
    let mut seen = BTreeSet::new();
    let mut open_windows: Vec<(String, String)> = Vec::new();
    for win in &state.windows {
        let Some(app_id) = win.app_id.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        let key = (app_id.to_owned(), win.title.clone());
        if seen.insert(key.clone()) {
            open_windows.push(key);
        }
    }

    if !open_windows.is_empty() {
        let chips = open_windows
            .into_iter()
            .enumerate()
            .map(|(i, (app_id, title))| {
                let name = app_name(&state.apps, &app_id);
                let label = if title.is_empty() || title.eq_ignore_ascii_case(&name) {
                    name
                } else {
                    let short_title: String = title.chars().take(24).collect();
                    if title.chars().count() > 24 {
                        format!("{name} · {short_title}…")
                    } else {
                        format!("{name} · {title}")
                    }
                };
                let selected = !editor.regex
                    && editor.app_id.value == app_id
                    && (editor.title.value.is_empty() || editor.title.value == title);
                chip(
                    theme,
                    Chip {
                        key: NodeKey::named(&format!("rule-pick-win-{i}")),
                        label,
                        icon: Some(Icon::WebAsset),
                        kind: ChipKind::Filter,
                        selected,
                        on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::PickWindow {
                            app_id,
                            title,
                        }))),
                        on_dismiss: None,
                    },
                )
            });
        parts.push(
            col()
                .w_full()
                .gap(m::HEADING_GAP)
                .child(modal_label("Open windows", None, state))
                .child(chip_strip(chips)),
        );
    }

    if let Some(picked_title) = &editor.picked_title
        && editor.title.value != *picked_title
    {
        let short: String = picked_title.chars().take(36).collect();
        let label = if picked_title.chars().count() > 36 {
            format!("Also match title \"{short}…\"")
        } else {
            format!("Also match title \"{picked_title}\"")
        };
        parts.push(chip_strip([chip(
            theme,
            Chip {
                key: NodeKey::named("rule-apply-picked-title"),
                label,
                icon: Some(Icon::Add),
                kind: ChipKind::Tag,
                selected: false,
                on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::ApplyPickedTitle))),
                on_dismiss: None,
            },
        )]));
    }

    // Installed apps quick filter + "All windows" chip.
    let filter_query = editor.app_filter.value.trim();
    let mut app_chips = Vec::new();
    app_chips.push(chip(
        theme,
        Chip {
            key: NodeKey::named("rule-pick-all-windows"),
            label: "All windows".to_owned(),
            icon: None,
            kind: ChipKind::Filter,
            selected: editor.app_id.value.trim().is_empty(),
            on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::PickApp(
                String::new(),
            )))),
            on_dismiss: None,
        },
    ));

    let matching_apps: Vec<&App> = if filter_query.is_empty() {
        state.apps.iter().take(MAX_APP_CHIPS).collect()
    } else {
        let mut scored: Vec<(i32, &App)> = state
            .apps
            .iter()
            .filter_map(|app| {
                let score = fuzzy::score(filter_query, &app.name, &app.id).or_else(|| {
                    app.wm_class
                        .as_deref()
                        .and_then(|c| fuzzy::score(filter_query, c, ""))
                })?;
                Some((score, app))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        scored
            .into_iter()
            .take(MAX_APP_CHIPS)
            .map(|(_, a)| a)
            .collect()
    };

    for (i, app) in matching_apps.into_iter().enumerate() {
        let target_id = app
            .wm_class
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&app.id)
            .to_owned();
        let selected = !editor.regex && editor.app_id.value == target_id;
        app_chips.push(chip(
            theme,
            Chip {
                key: NodeKey::named(&format!("rule-pick-app-{i}")),
                label: app.name.clone(),
                icon: None,
                kind: ChipKind::Filter,
                selected,
                on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::PickApp(
                    target_id,
                )))),
                on_dismiss: None,
            },
        ));
    }

    let app_search = search_field(
        theme,
        ctx.interaction,
        ctx.text,
        &editor.app_filter,
        SearchField {
            key: NodeKey::named("rule-app-filter"),
            placeholder: "Filter installed apps".to_owned(),
            mode: SearchMode::Search,
            keycap_hint: None,
            on_clear: Some(ClickHandler::new(rule_msg(WindowRuleMsg::ClearAppFilter))),
            on_event: Some(Box::new(|event: &InputEvent| {
                let press = KeyPress::from_event(event)?;
                Some(ShellMessage::Settings(SettingsMsg::WindowRule(
                    WindowRuleMsg::Typed(RuleField::AppFilter, press),
                )))
            })),
        },
    );

    parts.push(
        col()
            .w_full()
            .gap(m::HEADING_GAP)
            .child(modal_label("Installed apps", None, state))
            .child(app_search)
            .child(chip_strip(app_chips)),
    );

    // App ID & Title text inputs + Regex toggle.
    let app_id_hint = if editor.regex {
        "App ID regex, e.g. ^(firefox|zen)$"
    } else {
        "App ID (blank matches all windows)"
    };
    let title_hint = if editor.regex {
        "Title regex (optional), e.g. Picture-in-Picture.*"
    } else {
        "Window title (optional)"
    };
    parts.push(
        col()
            .w_full()
            .gap(m::HEADING_GAP)
            .child(modal_label("App ID", None, state))
            .child(modal_text_field(
                "rule-field-app-id",
                RuleField::AppId,
                app_id_hint,
                &editor.app_id,
                state,
                ctx,
            )),
    );
    parts.push(
        col()
            .w_full()
            .gap(m::HEADING_GAP)
            .child(modal_label("Title (optional)", None, state))
            .child(modal_text_field(
                "rule-field-title",
                RuleField::Title,
                title_hint,
                &editor.title,
                state,
                ctx,
            )),
    );
    parts.push(modal_switch_row(
        "rule-field-regex",
        "Use regular expressions",
        Some("Off matches exact text automatically"),
        editor.regex,
        WindowRuleMsg::SetRegex(!editor.regex),
        state,
        ctx,
    ));

    // Window state segmented control: Any / Tiled / Floating.
    let scopes = [
        ("Any", Scope::All),
        ("Tiled", Scope::Tiled),
        ("Floating", Scope::Floating),
    ];
    let scope_idx = scopes.iter().position(|(_, s)| *s == editor.rule.scope);
    let scope_control = segmented(
        NodeKey::named("rule-field-scope"),
        SegmentedStyle::Standard,
        scope_idx,
        theme,
        scopes
            .into_iter()
            .map(|(label, scope)| SegmentedItem {
                icon: None,
                label: Some(label.to_owned()),
                on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::SetScope(scope)))),
            })
            .collect(),
    );
    parts.push(
        col()
            .w_full()
            .gap(m::HEADING_GAP)
            .child(modal_label("Window state", None, state))
            .child(scope_control),
    );

    parts
}

fn changes_part(
    editor: &RuleEditor,
    slider_width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Vec<Message> {
    let theme = &state.theme;
    let rule = &editor.rule;
    let mut parts = Vec::new();

    // Open mode: Normal / Floating / Maximized / Fullscreen.
    let opens = [
        ("Normal", Opens::AsUsual),
        ("Floating", Opens::Floating),
        ("Maximized", Opens::Maximized),
        ("Fullscreen", Opens::Fullscreen),
    ];
    let opens_idx = opens.iter().position(|(_, o)| *o == rule.opens);
    let opens_control = segmented(
        NodeKey::named("rule-field-opens"),
        SegmentedStyle::Standard,
        opens_idx,
        theme,
        opens
            .into_iter()
            .map(|(label, mode)| SegmentedItem {
                icon: None,
                label: Some(label.to_owned()),
                on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::SetOpens(mode)))),
            })
            .collect(),
    );
    parts.push(
        col()
            .w_full()
            .gap(m::HEADING_GAP)
            .child(modal_label("Open mode", None, state))
            .child(opens_control),
    );

    // Width: Default / ⅓ / ½ / ⅔ / Full / Fixed px.
    let current_fixed = match rule.column_width {
        Some(RuleWidth::Fixed(px)) => px,
        _ => DEFAULT_FIXED_WIDTH,
    };
    let widths = [
        ("Default", None),
        ("⅓", Some(RuleWidth::Proportion(Column::Third))),
        ("½", Some(RuleWidth::Proportion(Column::Half))),
        ("⅔", Some(RuleWidth::Proportion(Column::TwoThirds))),
        ("Full", Some(RuleWidth::Proportion(Column::Full))),
        ("Fixed px", Some(RuleWidth::Fixed(current_fixed))),
    ];
    let width_idx = match rule.column_width {
        None => Some(0),
        Some(RuleWidth::Proportion(Column::Third)) => Some(1),
        Some(RuleWidth::Proportion(Column::Half)) => Some(2),
        Some(RuleWidth::Proportion(Column::TwoThirds)) => Some(3),
        Some(RuleWidth::Proportion(Column::Full)) => Some(4),
        Some(RuleWidth::Fixed(_)) => Some(5),
        Some(RuleWidth::Proportion(Column::Window)) => None,
    };
    let width_control = segmented(
        NodeKey::named("rule-field-width"),
        SegmentedStyle::Standard,
        width_idx,
        theme,
        widths
            .into_iter()
            .map(|(label, value)| SegmentedItem {
                icon: None,
                label: Some(label.to_owned()),
                on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::SetWidth(value)))),
            })
            .collect(),
    );
    let mut width_block = col()
        .w_full()
        .gap(m::HEADING_GAP)
        .child(modal_label("Width", None, state))
        .child(width_control);
    if let Some(RuleWidth::Fixed(px)) = rule.column_width {
        let span = f32::from(FIXED_WIDTH_MAX - FIXED_WIDTH_MIN);
        let frac = f32::from(px.clamp(FIXED_WIDTH_MIN, FIXED_WIDTH_MAX) - FIXED_WIDTH_MIN) / span;
        let width_slider = slider(
            NodeKey::named("rule-field-width-px"),
            frac,
            slider_width,
            SliderOptions::default(),
            theme,
            ctx.interaction,
            ctx.anim,
            move |v| {
                let raw = FIXED_WIDTH_MIN + (v.clamp(0.0, 1.0) * span).round() as u16;
                let snapped = ((raw + 5) / 10) * 10;
                ShellMessage::Settings(SettingsMsg::WindowRule(WindowRuleMsg::SetWidth(Some(
                    RuleWidth::Fixed(snapped.clamp(FIXED_WIDTH_MIN, FIXED_WIDTH_MAX)),
                ))))
            },
        );
        width_block = width_block
            .child(modal_label("Fixed width", Some(&format!("{px} px")), state))
            .child(width_slider);
    }
    parts.push(width_block);

    // Height: only shown for floating rules or when already set.
    if editor.shows_height() {
        let has_height = rule.window_height.is_some();
        let mut height_block = col().w_full().gap(m::HEADING_GAP).child(modal_switch_row(
            "rule-field-height-toggle",
            "Custom height",
            rule.window_height.map(|px| format!("{px} px")).as_deref(),
            has_height,
            WindowRuleMsg::SetHeight((!has_height).then_some(DEFAULT_FIXED_HEIGHT)),
            state,
            ctx,
        ));
        if let Some(px) = rule.window_height {
            let span = f32::from(FIXED_HEIGHT_MAX - FIXED_HEIGHT_MIN);
            let frac =
                f32::from(px.clamp(FIXED_HEIGHT_MIN, FIXED_HEIGHT_MAX) - FIXED_HEIGHT_MIN) / span;
            let height_slider = slider(
                NodeKey::named("rule-field-height-px"),
                frac,
                slider_width,
                SliderOptions::default(),
                theme,
                ctx.interaction,
                ctx.anim,
                move |v| {
                    let raw = FIXED_HEIGHT_MIN + (v.clamp(0.0, 1.0) * span).round() as u16;
                    let snapped = ((raw + 5) / 10) * 10;
                    ShellMessage::Settings(SettingsMsg::WindowRule(WindowRuleMsg::SetHeight(Some(
                        snapped.clamp(FIXED_HEIGHT_MIN, FIXED_HEIGHT_MAX),
                    ))))
                },
            );
            let presets = chip_strip(HEIGHT_PRESETS.into_iter().map(|preset| {
                chip(
                    theme,
                    Chip {
                        key: NodeKey::named(&format!("rule-height-preset-{preset}")),
                        label: format!("{preset} px"),
                        icon: None,
                        kind: ChipKind::Tag,
                        selected: px == preset,
                        on_click: Some(ClickHandler::new(rule_msg(WindowRuleMsg::SetHeight(
                            Some(preset),
                        )))),
                        on_dismiss: None,
                    },
                )
            }));
            height_block = height_block.child(height_slider).child(presets);
        }
        parts.push(height_block);
    }

    // Corner radius: toggle + slider 0..=32 px.
    let has_radius = rule.radius.is_some();
    let mut radius_block = col().w_full().gap(m::HEADING_GAP).child(modal_switch_row(
        "rule-field-radius-toggle",
        "Own corner radius",
        rule.radius.map(|r| format!("{r} px")).as_deref(),
        has_radius,
        WindowRuleMsg::SetRadius((!has_radius).then_some(DEFAULT_RADIUS)),
        state,
        ctx,
    ));
    if let Some(radius) = rule.radius {
        let radius_slider = slider(
            NodeKey::named("rule-field-radius-px"),
            f32::from(radius.min(32)) / 32.0,
            slider_width,
            SliderOptions::default(),
            theme,
            ctx.interaction,
            ctx.anim,
            |v| {
                let value = (v.clamp(0.0, 1.0) * 32.0).round() as u16;
                ShellMessage::Settings(SettingsMsg::WindowRule(WindowRuleMsg::SetRadius(Some(
                    value,
                ))))
            },
        );
        radius_block = radius_block.child(radius_slider);
    }
    parts.push(radius_block);

    // Opacity: toggle + slider 20..=100%.
    let has_opacity = rule.opacity.is_some();
    let mut opacity_block = col().w_full().gap(m::HEADING_GAP).child(modal_switch_row(
        "rule-field-opacity-toggle",
        "Custom opacity",
        rule.opacity.map(|p| format!("{p}%")).as_deref(),
        has_opacity,
        WindowRuleMsg::SetOpacity((!has_opacity).then_some(DEFAULT_OPACITY)),
        state,
        ctx,
    ));
    if let Some(percent) = rule.opacity {
        let frac = f32::from(percent.clamp(20, 100) - 20) / 80.0;
        let opacity_slider = slider(
            NodeKey::named("rule-field-opacity-pct"),
            frac,
            slider_width,
            SliderOptions::default(),
            theme,
            ctx.interaction,
            ctx.anim,
            |v| {
                let value = 20 + (v.clamp(0.0, 1.0) * 80.0).round() as u8;
                ShellMessage::Settings(SettingsMsg::WindowRule(WindowRuleMsg::SetOpacity(Some(
                    value,
                ))))
            },
        );
        opacity_block = opacity_block.child(opacity_slider);
    }
    parts.push(opacity_block);

    // Switches: Blur behind, Hide from screen sharing, Open unfocused.
    parts.push(modal_switch_row(
        "rule-field-blur",
        "Blur behind",
        None,
        rule.blur,
        WindowRuleMsg::SetBlur(!rule.blur),
        state,
        ctx,
    ));
    parts.push(modal_switch_row(
        "rule-field-hidden",
        "Hide from screen sharing",
        Some("Redacts this window in recordings and screen shares"),
        rule.hidden,
        WindowRuleMsg::SetHidden(!rule.hidden),
        state,
        ctx,
    ));
    let unfocused = rule.open_focused == Some(false);
    parts.push(modal_switch_row(
        "rule-field-unfocused",
        "Open unfocused",
        Some("Don't steal focus when new windows appear"),
        unfocused,
        WindowRuleMsg::SetOpenUnfocused(!unfocused),
        state,
        ctx,
    ));

    parts
}

//! The Windows page: niri's layout and window rules, with a grounded drill-in
//! editor sub-page and confirmation dialog only for destructive Reset Defaults.

pub(crate) mod draft;

use std::collections::BTreeSet;

use crate::keys::KeyPress;
use crate::metric::settings as m;
use crate::niri::layout::{Center, Column, Layout, Values};
use crate::niri::window_rules::{
    ExternalRule, Opens, RuleWidth, Scope, WindowRule, default_window_rules,
};
use crate::settings::blocks::{
    Elements, Setting, chevron, choice, disclosure_chevron, flip, group, send,
    subpage_header as sub_head,
};
use crate::settings::{SettingsMsg, State};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::util::fuzzy;
use draft::{
    DEFAULT_FIXED_HEIGHT, DEFAULT_FIXED_WIDTH, DEFAULT_OPACITY, DEFAULT_RADIUS, RuleEditor,
    RuleField, WindowRuleMsg, WindowRulesModal,
};
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, NodeKey, Rgba, ViewContext, col, icon, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, ConfirmDialog, ListFill, SearchField, SearchMode,
    SegmentedItem, SegmentedStyle, SliderOptions, TextInput, button, confirm_dialog, list_group,
    list_row, list_row_text, search_field, segmented, slider, switch, text_input,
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

const FIXED_WIDTH_MIN: u16 = 200;
const FIXED_WIDTH_MAX: u16 = 2400;
const FIXED_HEIGHT_MIN: u16 = 200;
const FIXED_HEIGHT_MAX: u16 = 1600;
const MAX_APP_MATCHES: usize = 8;

fn rule_msg(msg: WindowRuleMsg) -> impl Fn() -> ShellMessage + 'static {
    send(SettingsMsg::WindowRule(msg))
}

fn rule_btn(
    key: &str,
    label: &str,
    tone: ButtonTone,
    disabled: bool,
    on: WindowRuleMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(key),
            label: label.to_owned(),
            tone,
            size: ButtonSize::S,
            disabled,
            on_click: Some(ClickHandler::new(rule_msg(on))),
            ..Button::default()
        },
    )
}

fn rule_switch(
    key: &str,
    on: bool,
    on_toggle: WindowRuleMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    switch(
        NodeKey::named(key),
        on,
        false,
        &state.theme,
        ctx.interaction,
        ctx.anim,
        rule_msg(on_toggle),
    )
}

fn field_input(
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
            radius: RADII.sm,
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

// ── Sub-page header & scroll key ─────────────────────────────────────────────

pub(super) fn subpage_header(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Message> {
    let WindowRulesModal::Editor(editor) = settings.window_rules.modal.as_ref()? else {
        return None;
    };
    let title = if editor.target.is_some() {
        "Edit window rule"
    } else {
        "Add window rule"
    };
    let save = rule_btn(
        "settings-rule-save",
        "Save",
        ButtonTone::Filled,
        !editor.can_save(),
        WindowRuleMsg::Save,
        state,
        ctx,
    );
    Some(sub_head(
        "settings-rule-back",
        title,
        SettingsMsg::WindowRule(WindowRuleMsg::Dismiss),
        Some(save),
        state,
        ctx,
    ))
}

pub(super) fn scroll_suffix(settings: &State) -> &'static str {
    if matches!(
        settings.window_rules.modal,
        Some(WindowRulesModal::Editor(_))
    ) {
        "-rule-edit"
    } else {
        ""
    }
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
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    if let Some(WindowRulesModal::Editor(editor)) = &settings.window_rules.modal {
        return rule_editor_body(editor, width, state, ctx);
    }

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
        format!("{base} · “{}”", rule.title)
    }
}

fn rule_summary(rule: &WindowRule) -> String {
    let mut parts = Vec::new();
    match rule.scope {
        Scope::All => {}
        Scope::Tiled => parts.push("Tiled only".to_owned()),
        Scope::Floating => parts.push("Floating only".to_owned()),
    }
    match rule.opens {
        Opens::AsUsual => {}
        Opens::Floating => parts.push("Floating".to_owned()),
        Opens::Maximized => parts.push("Maximized".to_owned()),
        Opens::Fullscreen => parts.push("Fullscreen".to_owned()),
    }
    if let Some(width) = rule.column_width {
        let label = match width {
            RuleWidth::Proportion(Column::Third) => "⅓ width".to_owned(),
            RuleWidth::Proportion(Column::Half) => "½ width".to_owned(),
            RuleWidth::Proportion(Column::TwoThirds) => "⅔ width".to_owned(),
            RuleWidth::Proportion(Column::Full) => "Full width".to_owned(),
            RuleWidth::Proportion(Column::Window) => "Auto width".to_owned(),
            RuleWidth::Fixed(px) => format!("{px} px wide"),
        };
        parts.push(label);
    }
    if let Some(height) = rule.window_height {
        parts.push(format!("{height} px tall"));
    }
    if let Some(radius) = rule.radius {
        parts.push(format!("{radius} px radius"));
    }
    if let Some(percent) = rule.opacity {
        parts.push(format!("{percent}% opacity"));
    }
    if rule.blur {
        parts.push("Blur".to_owned());
    }
    if rule.hidden {
        parts.push("Hidden from share".to_owned());
    }
    if rule.open_focused == Some(false) {
        parts.push("Unfocused".to_owned());
    }
    if parts.is_empty()
        && let Some(draw_bg) = rule.draw_border_with_background
    {
        parts.push(
            if draw_bg {
                "Border with background"
            } else {
                "No border background"
            }
            .to_owned(),
        );
    }
    parts.join(" · ")
}

fn rule_list_row(index: usize, rule: &WindowRule, state: &ShellState) -> Message {
    let title = rule_title_text(rule, state);
    let summary = rule_summary(rule);
    let mut row = Setting::new(title).control(chevron(state)).on_click(
        NodeKey::named(&format!("settings-rule-row-{index}")),
        SettingsMsg::WindowRule(WindowRuleMsg::OpenEdit(index)),
    );
    if !summary.is_empty() {
        row = row.subtitle(summary);
    }
    row.build(state)
}

fn external_rule_row(ext: &ExternalRule, state: &ShellState) -> Message {
    let title = rule_title_text(&ext.rule, state);
    let summary = rule_summary(&ext.rule);
    let sub = if summary.is_empty() {
        ext.file.clone()
    } else {
        format!("{summary} · {}", ext.file)
    };
    Setting::new(title).subtitle(sub).build(state)
}

fn window_rules_section(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let rules = &state.window_rules.rules;
    let mut out = Elements::new();

    let mut rows: Vec<Message> = rules
        .iter()
        .enumerate()
        .map(|(index, rule)| rule_list_row(index, rule, state))
        .collect();

    rows.push(
        Setting::new("Add window rule")
            .glyph(Icon::Add)
            .subtitle("Customize how specific windows open or look")
            .control(chevron(state))
            .on_click(
                NodeKey::named("settings-rules-add"),
                SettingsMsg::WindowRule(WindowRuleMsg::OpenAdd),
            )
            .build(state),
    );

    if *rules != default_window_rules() {
        rows.push(
            Setting::new("Reset default rules")
                .glyph(Icon::RestartAlt)
                .subtitle("Restore Triton's default window rules")
                .control(rule_btn(
                    "settings-rules-reset",
                    "Reset…",
                    ButtonTone::Tonal,
                    false,
                    WindowRuleMsg::RequestReset,
                    state,
                    ctx,
                ))
                .build(state),
        );
    }

    out.push(group("Window rules", rows, state));

    if !state.window_rules.external.is_empty() {
        let ext_rows = state
            .window_rules
            .external
            .iter()
            .map(|ext| external_rule_row(ext, state));
        out.push(group("From your niri config", ext_rows, state));
    }

    out
}

// ── Grounded Add / Edit sub-page ─────────────────────────────────────────────

fn app_picker_panel(editor: &RuleEditor, state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let theme = &state.theme;
    let query = editor.app_filter.value.trim();

    let search = search_field(
        theme,
        ctx.interaction,
        ctx.text,
        &editor.app_filter,
        SearchField {
            key: NodeKey::named("rule-app-filter"),
            placeholder: "Search apps or pick an open window".to_owned(),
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

    let mut rows: Vec<Message> = Vec::new();

    if query.is_empty() {
        let all_selected = editor.app_id.value.trim().is_empty();
        rows.push(list_row(
            NodeKey::named("rule-pick-all-windows"),
            ListFill::Raised,
            all_selected,
            theme,
            Some(ClickHandler::new(rule_msg(WindowRuleMsg::PickApp(
                String::new(),
            )))),
            [list_row_text(
                "All windows",
                Some("Match every window"),
                all_selected,
                theme,
            )],
        ));

        // Open windows (deduplicated).
        let mut seen = BTreeSet::new();
        for (i, win) in state.windows.iter().enumerate() {
            let Some(app_id) = win.app_id.as_deref().filter(|id| !id.is_empty()) else {
                continue;
            };
            let key = (app_id.to_owned(), win.title.clone());
            if !seen.insert(key) {
                continue;
            }
            let name = app_name(&state.apps, app_id);
            let sub = if win.title.is_empty() || win.title.eq_ignore_ascii_case(&name) {
                "Open window".to_owned()
            } else {
                format!("Open · {}", win.title)
            };
            let selected = !editor.regex && editor.app_id.value == app_id;
            rows.push(list_row(
                NodeKey::named(&format!("rule-pick-win-{i}")),
                ListFill::Raised,
                selected,
                theme,
                Some(ClickHandler::new(rule_msg(WindowRuleMsg::PickWindow {
                    app_id: app_id.to_owned(),
                    title: win.title.clone(),
                }))),
                [
                    icon(
                        Icon::WebAsset,
                        IconStyle::Outlined,
                        SIZE.icon_s,
                        Rgba::from_color(theme.scheme.on_surface_variant),
                    ),
                    list_row_text(&name, Some(&sub), selected, theme),
                ],
            ));
        }
    }

    let matching_apps: Vec<&App> = if query.is_empty() {
        state.apps.iter().take(MAX_APP_MATCHES).collect()
    } else {
        let mut scored: Vec<(i32, &App)> = state
            .apps
            .iter()
            .filter_map(|app| {
                let score = fuzzy::score(query, &app.name, &app.id).or_else(|| {
                    app.wm_class
                        .as_deref()
                        .and_then(|c| fuzzy::score(query, c, ""))
                })?;
                Some((score, app))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        scored
            .into_iter()
            .take(MAX_APP_MATCHES)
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
        rows.push(list_row(
            NodeKey::named(&format!("rule-pick-app-{i}")),
            ListFill::Raised,
            selected,
            theme,
            Some(ClickHandler::new(rule_msg(WindowRuleMsg::PickApp(
                target_id,
            )))),
            [list_row_text(&app.name, None, selected, theme)],
        ));
    }

    let list = if rows.is_empty() {
        text(
            "No matching apps",
            TypeStyle::BODY_S,
            theme.scheme.on_surface_variant,
        )
    } else {
        list_group(ListFill::Raised, theme, rows)
    };

    col().w_full().gap(m::HEADING_GAP).child(search).child(list)
}

fn rule_editor_body(
    editor: &RuleEditor,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let theme = &state.theme;
    let rule = &editor.rule;
    let slider_width = (width - 2.0 * m::ROW_PAD).max(180.0);
    let mut sections = Elements::new();

    // ── Group 1: Window (Match) ──────────────────────────────────────────────
    let current_app = if editor.app_id.value.trim().is_empty() {
        "All windows".to_owned()
    } else {
        app_name(&state.apps, editor.app_id.value.trim())
    };
    let mut app_row = Setting::new("Application")
        .subtitle(current_app)
        .control(rule_btn(
            "rule-app-picker-toggle",
            if editor.picker_open { "Done" } else { "Choose" },
            ButtonTone::Tonal,
            false,
            WindowRuleMsg::TogglePicker,
            state,
            ctx,
        ));
    if editor.picker_open {
        app_row = app_row.below(app_picker_panel(editor, state, ctx));
    }

    let mut match_rows = vec![app_row.build(state)];

    if let Some(picked_title) = &editor.picked_title
        && editor.title.value != *picked_title
    {
        match_rows.push(
            Setting::new("Also match window title")
                .subtitle(format!("“{picked_title}”"))
                .control(rule_btn(
                    "rule-apply-picked-title",
                    "Apply",
                    ButtonTone::Tonal,
                    false,
                    WindowRuleMsg::ApplyPickedTitle,
                    state,
                    ctx,
                ))
                .build(state),
        );
    }

    let title_hint = if editor.regex {
        "Title regex, e.g. Picture-in-Picture.*"
    } else {
        "Optional, e.g. Picture-in-Picture"
    };
    match_rows.push(
        Setting::new("Window title")
            .below(field_input(
                "rule-field-title",
                RuleField::Title,
                title_hint,
                &editor.title,
                state,
                ctx,
            ))
            .build(state),
    );

    let adv_summary = {
        let mut parts = Vec::new();
        if editor.regex {
            parts.push("Regex");
        }
        match rule.scope {
            Scope::All => {}
            Scope::Tiled => parts.push("Tiled only"),
            Scope::Floating => parts.push("Floating only"),
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    };
    let mut adv_header = Setting::new("Advanced matching")
        .control(disclosure_chevron(editor.advanced_open, state))
        .on_click(
            NodeKey::named("rule-advanced-toggle"),
            SettingsMsg::WindowRule(WindowRuleMsg::ToggleAdvanced),
        );
    if !editor.advanced_open
        && let Some(sub) = adv_summary
    {
        adv_header = adv_header.subtitle(sub);
    }
    match_rows.push(adv_header.build(state));

    if editor.advanced_open {
        let app_id_hint = if editor.regex {
            "App ID regex, e.g. ^(firefox|zen)$"
        } else {
            "App ID (blank matches all windows)"
        };
        match_rows.push(
            Setting::new("App ID")
                .below(field_input(
                    "rule-field-app-id",
                    RuleField::AppId,
                    app_id_hint,
                    &editor.app_id,
                    state,
                    ctx,
                ))
                .build(state),
        );
        match_rows.push(
            Setting::new("Use regular expressions")
                .subtitle("Off matches exact text automatically")
                .control(rule_switch(
                    "rule-field-regex",
                    editor.regex,
                    WindowRuleMsg::SetRegex(!editor.regex),
                    state,
                    ctx,
                ))
                .build(state),
        );
        let scopes = [
            ("Any", Scope::All),
            ("Tiled", Scope::Tiled),
            ("Floating", Scope::Floating),
        ];
        let scope_idx = scopes.iter().position(|(_, s)| *s == rule.scope);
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
        match_rows.push(
            Setting::new("Window state")
                .below(scope_control)
                .build(state),
        );
    }

    sections.push(group("Window", match_rows, state));

    // ── Group 2: Behavior ────────────────────────────────────────────────────
    let mut behavior_rows = Vec::new();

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
    behavior_rows.push(Setting::new("Open as").below(opens_control).build(state));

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
        ("Fixed", Some(RuleWidth::Fixed(current_fixed))),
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
    behavior_rows.push(
        Setting::new("Column width")
            .below(width_control)
            .build(state),
    );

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
        behavior_rows.push(
            Setting::new("Fixed width")
                .subtitle(format!("{px} px"))
                .below(width_slider)
                .build(state),
        );
    }

    if editor.shows_height() {
        let has_height = rule.window_height.is_some();
        let mut row = Setting::new("Custom height").control(rule_switch(
            "rule-field-height-toggle",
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
            row = row.subtitle(format!("{px} px")).below(height_slider);
        }
        behavior_rows.push(row.build(state));
    }

    let unfocused = rule.open_focused == Some(false);
    behavior_rows.push(
        Setting::new("Open unfocused")
            .subtitle("Don't steal focus when new windows appear")
            .control(rule_switch(
                "rule-field-unfocused",
                unfocused,
                WindowRuleMsg::SetOpenUnfocused(!unfocused),
                state,
                ctx,
            ))
            .build(state),
    );

    sections.push(group("Behavior", behavior_rows, state));

    // ── Group 3: Appearance & privacy ────────────────────────────────────────
    let mut look_rows = Vec::new();

    let has_radius = rule.radius.is_some();
    let mut radius_row = Setting::new("Corner radius").control(rule_switch(
        "rule-field-radius-toggle",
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
        radius_row = radius_row
            .subtitle(format!("{radius} px"))
            .below(radius_slider);
    }
    look_rows.push(radius_row.build(state));

    let has_opacity = rule.opacity.is_some();
    let mut opacity_row = Setting::new("Opacity").control(rule_switch(
        "rule-field-opacity-toggle",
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
        opacity_row = opacity_row
            .subtitle(format!("{percent}%"))
            .below(opacity_slider);
    }
    look_rows.push(opacity_row.build(state));

    look_rows.push(
        Setting::new("Blur behind")
            .control(rule_switch(
                "rule-field-blur",
                rule.blur,
                WindowRuleMsg::SetBlur(!rule.blur),
                state,
                ctx,
            ))
            .build(state),
    );
    look_rows.push(
        Setting::new("Hide from screen sharing")
            .subtitle("Redacts this window in recordings and screen shares")
            .control(rule_switch(
                "rule-field-hidden",
                rule.hidden,
                WindowRuleMsg::SetHidden(!rule.hidden),
                state,
                ctx,
            ))
            .build(state),
    );

    sections.push(group("Appearance & privacy", look_rows, state));

    // ── Bottom destructive group (editing only, away from list rows) ─────────
    if let Some(index) = editor.target {
        sections.push(group(
            "",
            [Setting::new("Delete rule")
                .glyph(Icon::Delete)
                .control(rule_btn(
                    "settings-rule-delete",
                    "Delete",
                    ButtonTone::Destructive,
                    false,
                    WindowRuleMsg::Delete(index),
                    state,
                    ctx,
                ))
                .build(state)],
            state,
        ));
    }

    sections
}

// ── Destructive confirmation modal (Reset Defaults only) ─────────────────────

pub(super) fn modal(
    settings: &State,
    state: &ShellState,
    _width: f32,
    _height: f32,
    ctx: &mut ViewContext<'_>,
) -> Option<Message> {
    if !matches!(
        settings.window_rules.modal,
        Some(WindowRulesModal::ConfirmReset)
    ) {
        return None;
    }
    Some(confirm_dialog(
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
    ))
}

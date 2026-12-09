//! The Shortcuts page: GNOME-inspired category drill-in, live search, and
//! grounded sub-page editor. Only destructive Reset All uses a confirmation modal.

pub(crate) mod draft;

use self::draft::{ActionKind, Form};
use crate::keys::KeyPress;
use crate::metric::settings as m;
use crate::niri::binds::default_binds;
use crate::niri::shortcuts::{
    ActionGroup, ActionSpec, Category, NIRI_ACTIONS, Origin, TRITON_ACTIONS, grouped_listing,
    key_labels,
};
use crate::settings::blocks::{
    Elements, Setting, chevron, disclosure_chevron, group, placeholder, send,
    subpage_header as sub_head, toggle,
};
use crate::settings::{Field, SettingsMsg, ShortcutMsg, State, Target};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::util::fuzzy;
use triton_design::icon::Icon;
use triton_design::shape::RADII;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, NodeKey, ViewContext, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, ConfirmDialog, KeycapStyle, ListFill, SearchField, SearchMode,
    SegmentedItem, SegmentedStyle, TextInput, TextInputState, button, confirm_dialog, keycap,
    list_group, list_row, list_row_text, search_field, segmented, text_input,
};

type Message = Element<ShellMessage>;

const CATEGORY_ORDER: [Category; 8] = [
    Category::Shell,
    Category::Windows,
    Category::Workspaces,
    Category::Monitors,
    Category::Commands,
    Category::Screenshots,
    Category::Hardware,
    Category::System,
];

/// Matches shown under the inline action search field (matches Keyboard → Add layout).
const ACTION_MATCHES: usize = 8;

const fn category_icon(category: Category) -> Icon {
    match category {
        Category::Shell => Icon::Toolbar,
        Category::Commands => Icon::Terminal,
        Category::Windows => Icon::SelectWindow,
        Category::Workspaces => Icon::GridView,
        Category::Monitors => Icon::Monitor,
        Category::Screenshots => Icon::ScreenshotRegion,
        Category::Hardware => Icon::VolumeUp,
        Category::System => Icon::PowerSettingsNew,
    }
}

fn msg(msg: ShortcutMsg) -> impl Fn() -> ShellMessage + 'static {
    send(SettingsMsg::Shortcut(msg))
}

#[expect(
    clippy::too_many_arguments,
    reason = "button helper forwards spec fields cleanly"
)]
fn action_btn(
    key: &str,
    label: &str,
    lead_icon: Option<Icon>,
    tone: ButtonTone,
    disabled: bool,
    on: ShortcutMsg,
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
            lead_icon,
            tone,
            size: ButtonSize::S,
            disabled,
            on_click: Some(ClickHandler::new(msg(on))),
            ..Button::default()
        },
    )
}

fn search_box(
    key: &str,
    which: Field,
    value: &TextInputState,
    hint: &str,
    clear: Option<ShortcutMsg>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    search_field(
        &state.theme,
        ctx.interaction,
        ctx.text,
        value,
        SearchField {
            key: NodeKey::named(key),
            placeholder: hint.to_owned(),
            mode: SearchMode::Search,
            keycap_hint: None,
            on_clear: clear.map(|c| ClickHandler::new(msg(c))),
            on_event: Some(Box::new(move |event: &InputEvent| {
                let press = KeyPress::from_event(event)?;
                let typed = ShortcutMsg::Typed(which, press);
                Some(ShellMessage::Settings(SettingsMsg::Shortcut(typed)))
            })),
        },
    )
}

fn field_input(
    key: &str,
    which: Field,
    value: &TextInputState,
    hint: &str,
    lead_icon: Option<Icon>,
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
            placeholder: hint.to_owned(),
            lead_icon,
            radius: RADII.sm,
            error: None,
            on_event: Some(Box::new(move |event: &InputEvent| {
                let press = KeyPress::from_event(event)?;
                let typed = ShortcutMsg::Typed(which, press);
                Some(ShellMessage::Settings(SettingsMsg::Shortcut(typed)))
            })),
        },
    )
}

fn keycaps(key: &str, state: &ShellState) -> Message {
    row().gap(4.0).items_center().children(
        key_labels(key)
            .into_iter()
            .map(|label| keycap(label, KeycapStyle::Flat, &state.theme)),
    )
}

fn note(words: String, state: &ShellState) -> Message {
    row().w_full().child(
        text(
            words,
            TypeStyle::BODY_M,
            state.theme.scheme.on_surface_variant,
        )
        .text_wrap(),
    )
}

fn group_subtitle(action_group: &ActionGroup) -> Option<String> {
    let mut notes: Vec<String> = Vec::new();
    for entry in &action_group.entries {
        if let Origin::File(file) = &entry.from {
            let label = if entry.fixed {
                format!("{file} · Read-only")
            } else {
                file.clone()
            };
            if !notes.contains(&label) {
                notes.push(label);
            }
        }
    }
    (!notes.is_empty()).then(|| notes.join(", "))
}

fn matches_group(group: &ActionGroup, filter: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    let mut extra = group.action.clone();
    for entry in &group.entries {
        extra.push(' ');
        extra.push_str(&entry.bind.key);
        for label in key_labels(&entry.bind.key) {
            extra.push(' ');
            extra.push_str(&label);
        }
    }
    fuzzy::score(filter, &group.name, &extra).is_some()
}

/// Clean clickable row for an action: name on the left, keycaps + chevron on the right.
fn action_group_row(action_group: &ActionGroup, state: &ShellState) -> Message {
    let editable_key = action_group
        .entries
        .iter()
        .find(|e| !e.fixed)
        .map(|e| e.bind.key.clone());

    let mut keys_col = col().gap(4.0).items_end();
    for entry in &action_group.entries {
        keys_col = keys_col.child(keycaps(&entry.bind.key, state));
    }

    let mut control = row().items_center().gap(m::HEADING_GAP).child(keys_col);
    if editable_key.is_some() {
        control = control.child(chevron(state));
    }

    let mut setting = Setting::new(&action_group.name).control(control);
    if let Some(sub) = group_subtitle(action_group) {
        setting = setting.subtitle(sub);
    }
    if let Some(key) = editable_key {
        setting = setting.on_click(
            NodeKey::named(&format!("settings-shortcut-row-{}", action_group.action)),
            SettingsMsg::Shortcut(ShortcutMsg::Edit(key)),
        );
    }
    setting.build(state)
}

// ── Sub-page header & scroll key ─────────────────────────────────────────────

pub(super) fn subpage_header(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Message> {
    let draft = &settings.shortcuts;
    if let Some(form) = &draft.form {
        let title = if form.editing_key.is_some() {
            "Edit shortcut"
        } else {
            "Add shortcut"
        };
        let save = action_btn(
            "settings-shortcut-save",
            "Save",
            None,
            ButtonTone::Filled,
            !draft.can_save(),
            ShortcutMsg::Save,
            state,
            ctx,
        );
        return Some(sub_head(
            "settings-shortcut-back",
            title,
            SettingsMsg::Shortcut(ShortcutMsg::CancelForm),
            Some(save),
            state,
            ctx,
        ));
    }
    if let Some(cat) = draft.category {
        let add = action_btn(
            "settings-shortcut-cat-add",
            "Add",
            Some(Icon::Add),
            ButtonTone::Tonal,
            false,
            ShortcutMsg::Add,
            state,
            ctx,
        );
        return Some(sub_head(
            "settings-shortcut-cat-back",
            cat.title(),
            SettingsMsg::Shortcut(ShortcutMsg::Category(None)),
            Some(add),
            state,
            ctx,
        ));
    }
    None
}

pub(super) fn scroll_suffix(settings: &State) -> &'static str {
    let draft = &settings.shortcuts;
    if draft.form.is_some() {
        "-edit"
    } else if draft.category.is_some() {
        "-cat"
    } else {
        ""
    }
}

// ── Page body ────────────────────────────────────────────────────────────────

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    _width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let draft = &settings.shortcuts;
    if let Some(form) = &draft.form {
        return editor_body(settings, form, state, ctx);
    }
    if let Some(category) = draft.category {
        return category_body(settings, category, state, ctx);
    }
    overview_body(settings, state, ctx)
}

fn overview_body(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let draft = &settings.shortcuts;
    let filter = draft.filter.value.trim();

    let hints = Setting::new("Show key hints")
        .subtitle("What the keys do, under the launcher, switcher and the like")
        .control(toggle(
            "settings-key-hints",
            state.prefs.key_hints,
            send(SettingsMsg::KeyHints(!state.prefs.key_hints)),
            state,
            ctx,
        ))
        .build(state);

    let search = search_box(
        "settings-shortcut-filter",
        Field::Filter,
        &draft.filter,
        "Search shortcuts",
        Some(ShortcutMsg::ClearFilter),
        state,
        ctx,
    );

    let mut sections = vec![group("", [hints], state), search];
    if !state.niri_binds.unread.is_empty() {
        sections.push(note(
            format!(
                "Could not read shortcuts from {}",
                state.niri_binds.unread.join(", ")
            ),
            state,
        ));
    }

    let all_groups = grouped_listing(&state.niri_binds, &state.triton_binds);

    if !filter.is_empty() {
        let order = |c: Category| CATEGORY_ORDER.iter().position(|&a| a == c);
        let mut shown: Vec<(Option<usize>, &ActionGroup)> = all_groups
            .iter()
            .filter(|g| matches_group(g, filter))
            .map(|g| (order(g.category), g))
            .collect();
        shown.sort_by(|a, b| (a.0, &a.1.name).cmp(&(b.0, &b.1.name)));

        if shown.is_empty() {
            sections.extend(placeholder(Icon::Keyboard, "No shortcuts match", state));
        } else {
            for here in shown.chunk_by(|a, b| a.0 == b.0) {
                let Some(cat) = here[0].0.map(|i| CATEGORY_ORDER[i]) else {
                    continue;
                };
                let rows: Vec<Message> = here
                    .iter()
                    .map(|(_, g)| action_group_row(g, state))
                    .collect();
                sections.push(group(cat.title(), rows, state));
            }
        }
        return sections;
    }

    // GNOME-style category list: calm, scannable, click any category to drill in.
    let mut cat_rows = Vec::new();
    for cat in CATEGORY_ORDER {
        let count = all_groups.iter().filter(|g| g.category == cat).count();
        if count == 0 {
            continue;
        }
        let subtitle = if count == 1 {
            "1 shortcut".to_owned()
        } else {
            format!("{count} shortcuts")
        };
        cat_rows.push(
            Setting::new(cat.title())
                .glyph(category_icon(cat))
                .subtitle(subtitle)
                .control(chevron(state))
                .on_click(
                    NodeKey::named(&format!("settings-shortcut-cat-{}", cat.title())),
                    SettingsMsg::Shortcut(ShortcutMsg::Category(Some(cat))),
                )
                .build(state),
        );
    }
    if !cat_rows.is_empty() {
        sections.push(group("", cat_rows, state));
    }

    // Add & Reset tucked calmly at the bottom.
    let mut footer_rows = vec![
        Setting::new("Add shortcut")
            .glyph(Icon::Add)
            .subtitle("Bind a key to a Triton action, niri action, or command")
            .control(chevron(state))
            .on_click(
                NodeKey::named("settings-shortcut-add"),
                SettingsMsg::Shortcut(ShortcutMsg::Add),
            )
            .build(state),
    ];
    if state.triton_binds != default_binds() {
        footer_rows.push(
            Setting::new("Reset all shortcuts")
                .glyph(Icon::RestartAlt)
                .subtitle("Restore Triton's default keybindings")
                .control(action_btn(
                    "settings-shortcut-reset-all",
                    "Reset all…",
                    None,
                    ButtonTone::Tonal,
                    false,
                    ShortcutMsg::RequestResetAll,
                    state,
                    ctx,
                ))
                .build(state),
        );
    }
    sections.push(group("", footer_rows, state));
    sections
}

fn category_body(
    settings: &State,
    category: Category,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let draft = &settings.shortcuts;
    let filter = draft.filter.value.trim();

    let search = search_box(
        "settings-shortcut-filter",
        Field::Filter,
        &draft.filter,
        &format!("Search {}", category.title().to_lowercase()),
        Some(ShortcutMsg::ClearFilter),
        state,
        ctx,
    );

    let all_groups = grouped_listing(&state.niri_binds, &state.triton_binds);
    let mut shown: Vec<&ActionGroup> = all_groups
        .iter()
        .filter(|g| g.category == category && matches_group(g, filter))
        .collect();
    shown.sort_by(|a, b| a.name.cmp(&b.name));

    let mut sections = vec![search];
    if shown.is_empty() {
        sections.extend(placeholder(Icon::Keyboard, "No shortcuts match", state));
    } else {
        let rows: Vec<Message> = shown.iter().map(|g| action_group_row(g, state)).collect();
        sections.push(group("", rows, state));
    }
    sections
}

// ── Grounded Add / Edit sub-page ─────────────────────────────────────────────

fn resolved_action_summary(form: &Form) -> String {
    let raw = form.command.value.trim();
    if raw.is_empty() {
        return "Choose an action".to_owned();
    }
    if form.kind == ActionKind::Triton
        && let Some(spec) = TRITON_ACTIONS
            .iter()
            .find(|s| form.action_matches(s.action_kdl))
    {
        return spec.label.to_owned();
    }
    if form.kind == ActionKind::Niri
        && let Some(spec) = NIRI_ACTIONS
            .iter()
            .find(|s| form.action_matches(s.action_kdl))
    {
        return spec.label.to_owned();
    }
    raw.to_owned()
}

fn options_summary(form: &Form) -> Option<String> {
    let mut parts = Vec::new();
    if !form.name.value.trim().is_empty() {
        parts.push("Custom label".to_owned());
    }
    if form.allow_when_locked {
        parts.push("Allowed when locked".to_owned());
    }
    if let Some(rep) = form.repeat {
        parts.push(if rep { "Repeats" } else { "No repeat" }.to_owned());
    }
    if let Some(ms) = form.cooldown_ms {
        parts.push(format!("{ms} ms cooldown"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn action_picker_list(specs: &[ActionSpec], form: &Form, state: &ShellState) -> Message {
    let query = form.action_filter.value.trim();
    let theme = &state.theme;
    let rows: Vec<Message> = specs
        .iter()
        .filter(|spec| {
            query.is_empty() || fuzzy::score(query, spec.label, spec.action_kdl).is_some()
        })
        .take(ACTION_MATCHES)
        .map(|spec| {
            let selected = form.action_matches(spec.action_kdl);
            let label = spec.label.to_owned();
            let action_kdl = spec.action_kdl.to_owned();
            list_row(
                NodeKey::named(&format!("settings-shortcut-pick-{}", spec.action_kdl)),
                ListFill::Raised,
                selected,
                theme,
                Some(ClickHandler::new(msg(ShortcutMsg::PickAction {
                    label,
                    action_kdl,
                }))),
                [list_row_text(
                    spec.label,
                    Some(spec.action_kdl.trim_end_matches(';')),
                    selected,
                    theme,
                )],
            )
        })
        .collect();

    if rows.is_empty() {
        return text(
            "No matching actions",
            TypeStyle::BODY_S,
            theme.scheme.on_surface_variant,
        );
    }
    list_group(ListFill::Raised, theme, rows)
}

fn editor_body(
    settings: &State,
    form: &Form,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let draft = &settings.shortcuts;
    let scheme = &state.theme.scheme;
    let recording = draft.recording == Some(Target::Form);
    let mut sections = Elements::new();

    // ── Group 1: Shortcut key ────────────────────────────────────────────────
    let key_subtitle = if recording {
        "Press the new shortcut, or Esc to cancel".to_owned()
    } else if form.key.is_some() {
        "Click to record a new key combination".to_owned()
    } else {
        "No keys assigned yet".to_owned()
    };

    let record_btn = if recording {
        action_btn(
            "settings-shortcut-record-cancel",
            "Cancel",
            None,
            ButtonTone::Tonal,
            false,
            ShortcutMsg::StopRecording,
            state,
            ctx,
        )
    } else {
        action_btn(
            "settings-shortcut-record",
            if form.key.is_some() {
                "Change"
            } else {
                "Set shortcut"
            },
            None,
            ButtonTone::Tonal,
            false,
            ShortcutMsg::Record,
            state,
            ctx,
        )
    };

    let mut key_control = row().items_center().gap(m::ROW_GAP);
    if recording {
        key_control = key_control.child(text("Listening…", TypeStyle::LABEL_L, scheme.primary));
    } else if let Some(key) = &form.key {
        key_control = key_control.child(keycaps(key, state));
    }
    key_control = key_control.child(record_btn);

    let mut key_rows = vec![
        Setting::new("Keys")
            .subtitle(key_subtitle)
            .control(key_control)
            .on_click(
                NodeKey::named("settings-shortcut-keys-row"),
                SettingsMsg::Shortcut(if recording {
                    ShortcutMsg::StopRecording
                } else {
                    ShortcutMsg::Record
                }),
            )
            .build(state),
    ];

    if let Some(taken) = &draft.taken {
        let keys = key_labels(&taken.keys).join(" + ");
        let (title, sub, replace_btn) = match &taken.fixed {
            Some(file) => (
                format!("{keys} is already in use"),
                format!(
                    "Bound to “{}” in {file} (read-only). Edit that file to change it.",
                    taken.by
                ),
                None,
            ),
            None => (
                format!("{keys} is already bound to “{}”", taken.by),
                "Replacing will reassign this shortcut.".to_owned(),
                Some(action_btn(
                    "settings-shortcut-conflict-replace",
                    "Replace",
                    None,
                    ButtonTone::Filled,
                    false,
                    ShortcutMsg::Replace,
                    state,
                    ctx,
                )),
            ),
        };
        let mut conflict = Setting::new(title).glyph(Icon::Warning).subtitle(sub);
        if let Some(btn) = replace_btn {
            conflict = conflict.control(btn);
        }
        key_rows.push(conflict.build(state));
    }

    if form.editing_key.is_some()
        && let Some(bind) = form.build_bind()
    {
        let action_name = bind.name();
        let action_kdl = bind.action;
        key_rows.push(
            Setting::new("Add alternate shortcut")
                .glyph(Icon::Add)
                .subtitle("Bind another key combination to this same action")
                .control(chevron(state))
                .on_click(
                    NodeKey::named("settings-shortcut-add-alt"),
                    SettingsMsg::Shortcut(ShortcutMsg::AddForAction {
                        name: action_name,
                        action: action_kdl,
                    }),
                )
                .build(state),
        );
    }

    sections.push(group("Shortcut", key_rows, state));

    // ── Group 2: Action ──────────────────────────────────────────────────────
    let action_summary = resolved_action_summary(form);
    let mut action_row = Setting::new("Action")
        .subtitle(action_summary)
        .control(action_btn(
            "settings-shortcut-action-toggle",
            if form.action_open { "Done" } else { "Change" },
            None,
            ButtonTone::Tonal,
            false,
            ShortcutMsg::ToggleActionPicker,
            state,
            ctx,
        ));

    if form.action_open {
        let kinds = [
            (ActionKind::Triton, "Triton"),
            (ActionKind::Niri, "Niri"),
            (ActionKind::Command, "Command"),
        ];
        let selected = kinds.iter().position(|(k, _)| *k == form.kind);
        let kind_picker = segmented(
            NodeKey::named("settings-shortcut-action-kind"),
            SegmentedStyle::Standard,
            selected,
            &state.theme,
            kinds
                .into_iter()
                .map(|(kind, label)| SegmentedItem {
                    icon: None,
                    label: Some(label.to_owned()),
                    on_click: Some(ClickHandler::new(msg(ShortcutMsg::Kind(kind)))),
                })
                .collect(),
        );
        let mut below = col().w_full().gap(m::HEADING_GAP).child(kind_picker);
        match form.kind {
            ActionKind::Triton => {
                below = below
                    .child(search_box(
                        "settings-shortcut-triton-filter",
                        Field::ActionFilter,
                        &form.action_filter,
                        "Filter Triton actions",
                        Some(ShortcutMsg::ClearActionFilter),
                        state,
                        ctx,
                    ))
                    .child(action_picker_list(TRITON_ACTIONS, form, state));
            }
            ActionKind::Niri => {
                below = below
                    .child(search_box(
                        "settings-shortcut-niri-filter",
                        Field::ActionFilter,
                        &form.action_filter,
                        "Filter niri actions",
                        Some(ShortcutMsg::ClearActionFilter),
                        state,
                        ctx,
                    ))
                    .child(action_picker_list(NIRI_ACTIONS, form, state))
                    .child(field_input(
                        "settings-shortcut-niri-custom",
                        Field::Command,
                        &form.command,
                        "Or enter a niri action, e.g. close-window",
                        None,
                        state,
                        ctx,
                    ));
            }
            ActionKind::Command => {
                below = below.child(field_input(
                    "settings-shortcut-command",
                    Field::Command,
                    &form.command,
                    "Command, e.g. foot or firefox",
                    Some(Icon::Terminal),
                    state,
                    ctx,
                ));
            }
        }
        action_row = action_row.below(below);
    }
    sections.push(group("Action", [action_row.build(state)], state));

    // ── Group 3: More options (collapsed by default) ─────────────────────────
    let mut more_header = Setting::new("More options")
        .control(disclosure_chevron(form.options_open, state))
        .on_click(
            NodeKey::named("settings-shortcut-more-options"),
            SettingsMsg::Shortcut(ShortcutMsg::ToggleMoreOptions),
        );
    if !form.options_open
        && let Some(sub) = options_summary(form)
    {
        more_header = more_header.subtitle(sub);
    }

    let mut option_rows = vec![more_header.build(state)];
    if form.options_open {
        option_rows.push(
            Setting::new("Label")
                .subtitle("Optional name shown in the shortcut overlay")
                .below(field_input(
                    "settings-shortcut-label",
                    Field::Name,
                    &form.name,
                    "Default action name",
                    None,
                    state,
                    ctx,
                ))
                .build(state),
        );
        option_rows.push(
            Setting::new("Allow when locked")
                .subtitle("Run even while the lock screen is active")
                .control(toggle(
                    "settings-shortcut-allow-locked",
                    form.allow_when_locked,
                    msg(ShortcutMsg::AllowWhenLocked(!form.allow_when_locked)),
                    state,
                    ctx,
                ))
                .build(state),
        );

        let repeat_opts = [(None, "Default"), (Some(true), "On"), (Some(false), "Off")];
        let repeat_sel = repeat_opts.iter().position(|(v, _)| *v == form.repeat);
        let repeat_control = segmented(
            NodeKey::named("settings-shortcut-repeat"),
            SegmentedStyle::Standard,
            repeat_sel,
            &state.theme,
            repeat_opts
                .into_iter()
                .map(|(val, label)| SegmentedItem {
                    icon: None,
                    label: Some(label.to_owned()),
                    on_click: Some(ClickHandler::new(msg(ShortcutMsg::Repeat(val)))),
                })
                .collect(),
        );
        option_rows.push(
            Setting::new("Repeat while held")
                .below(repeat_control)
                .build(state),
        );

        let cooldown_opts = [(None, "None"), (Some(150), "150 ms"), (Some(300), "300 ms")];
        let cooldown_sel = cooldown_opts
            .iter()
            .position(|(v, _)| *v == form.cooldown_ms);
        let cooldown_control = segmented(
            NodeKey::named("settings-shortcut-cooldown"),
            SegmentedStyle::Standard,
            cooldown_sel,
            &state.theme,
            cooldown_opts
                .into_iter()
                .map(|(val, label)| SegmentedItem {
                    icon: None,
                    label: Some(label.to_owned()),
                    on_click: Some(ClickHandler::new(msg(ShortcutMsg::Cooldown(val)))),
                })
                .collect(),
        );
        option_rows.push(
            Setting::new("Cooldown")
                .below(cooldown_control)
                .build(state),
        );
    }
    sections.push(group("", option_rows, state));

    // ── Bottom group: Reset & Remove (away from list rows) ───────────────────
    if let Some(orig_key) = &form.editing_key {
        let mut bottom_rows = Vec::new();
        if let Some(reset_key) = form.resettable_default_key() {
            bottom_rows.push(
                Setting::new("Reset to default")
                    .glyph(Icon::RestartAlt)
                    .control(action_btn(
                        "settings-shortcut-reset-one",
                        "Reset",
                        None,
                        ButtonTone::Tonal,
                        false,
                        ShortcutMsg::Reset(reset_key),
                        state,
                        ctx,
                    ))
                    .build(state),
            );
        }
        bottom_rows.push(
            Setting::new("Remove shortcut")
                .glyph(Icon::Delete)
                .control(action_btn(
                    "settings-shortcut-remove",
                    "Remove",
                    None,
                    ButtonTone::Destructive,
                    false,
                    ShortcutMsg::Remove(orig_key.clone()),
                    state,
                    ctx,
                ))
                .build(state),
        );
        sections.push(group("", bottom_rows, state));
    }

    sections
}

// ── Destructive confirmation modal (Reset All only) ──────────────────────────

pub(super) fn modal(
    settings: &State,
    state: &ShellState,
    _width: f32,
    _height: f32,
    ctx: &mut ViewContext<'_>,
) -> Option<Message> {
    if !settings.shortcuts.confirm_reset_all {
        return None;
    }
    Some(confirm_dialog(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        ConfirmDialog {
            key: NodeKey::named("settings-shortcuts-reset-all-dialog"),
            icon: Some(Icon::RestartAlt),
            title: "Reset all shortcuts?".to_owned(),
            body: "This restores Triton's default shortcuts and removes your custom bindings."
                .to_owned(),
            cancel_label: "Cancel".to_owned(),
            confirm_label: "Reset all".to_owned(),
            destructive: true,
            on_cancel: ClickHandler::new(msg(ShortcutMsg::CancelResetAll)),
            on_dismiss: Some(ClickHandler::new(msg(ShortcutMsg::CancelResetAll))),
            on_confirm: ClickHandler::new(msg(ShortcutMsg::ConfirmResetAll)),
        },
    ))
}

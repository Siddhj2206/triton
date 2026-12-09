//! Drawing the Shortcuts page and its Add / Edit & Reset All modals.

pub(crate) mod draft;

use self::draft::{ActionKind, Form};
use crate::keys::KeyPress;
use crate::metric::settings as m;
use crate::niri::binds::default_binds;
use crate::niri::shortcuts::{
    ActionGroup, ActionSpec, Category, NIRI_ACTIONS, Origin, TRITON_ACTIONS, grouped_listing,
    key_id, key_labels,
};
use crate::settings::blocks::{Elements, Setting, group, placeholder, send, toggle};
use crate::settings::{Field, SettingsMsg, ShortcutMsg, State, Target};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::util::fuzzy;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Edges, Element, InputEvent, NodeKey, Rgba, ViewContext, col, icon, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, ConfirmDialog, DialogCard, IconButton,
    KeycapStyle, ListFill, ScrollAreaOptions, ScrollExtent, SearchField, SearchMode, SegmentedItem,
    SegmentedStyle, TextInput, TextInputState, button, chip, chip_strip, confirm_dialog,
    dialog_card, icon_button, keycap, list_group, list_row, list_row_text, modal_overlay,
    scroll_area, search_field, segmented, text_input,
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

fn msg(msg: ShortcutMsg) -> impl Fn() -> ShellMessage + 'static {
    send(SettingsMsg::Shortcut(msg))
}

fn action(
    key: &str,
    label: &str,
    tone: ButtonTone,
    on: ShortcutMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    action_full(key, label, None, tone, false, on, state, ctx)
}

#[allow(
    clippy::too_many_arguments,
    reason = "button helper forwards spec fields cleanly"
)]
fn action_full(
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

#[expect(
    clippy::too_many_arguments,
    reason = "local page widget helper taking theme/view context positionally"
)]
fn search_box(
    key: &str,
    which: Field,
    value: &TextInputState,
    hint: &str,
    mode: SearchMode,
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
            mode,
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

fn modal_input(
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
            radius: 12.0,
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

fn field_label(label: &str, state: &ShellState) -> Message {
    text(
        label.to_owned(),
        TypeStyle::LABEL_M,
        state.theme.scheme.on_surface_variant,
    )
}

fn small_icon_btn(
    key: &str,
    glyph: Icon,
    tone: ButtonTone,
    on: ShortcutMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    icon_button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(key),
            icon: glyph,
            toggled: false,
            tone,
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(ClickHandler::new(msg(on))),
        },
    )
}

fn group_subtitle(action_group: &ActionGroup) -> Option<String> {
    let mut notes: Vec<String> = Vec::new();
    for entry in &action_group.entries {
        if let Origin::File(file) = &entry.from {
            let label = if entry.fixed {
                format!("{file} (read-only)")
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

fn action_group_row(
    action_group: &ActionGroup,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let mut keys_col = col().gap(4.0).items_end();
    for entry in &action_group.entries {
        let id = key_id(&entry.bind.key);
        let mut line = row()
            .items_center()
            .gap(4.0)
            .child(keycaps(&entry.bind.key, state));
        if !entry.fixed {
            line = line
                .child(small_icon_btn(
                    &format!("settings-shortcut-edit-{id}"),
                    Icon::Edit,
                    ButtonTone::Text,
                    ShortcutMsg::Edit(entry.bind.key.clone()),
                    state,
                    ctx,
                ))
                .child(small_icon_btn(
                    &format!("settings-shortcut-delete-{id}"),
                    Icon::Delete,
                    ButtonTone::Text,
                    ShortcutMsg::Remove(entry.bind.key.clone()),
                    state,
                    ctx,
                ));
        }
        keys_col = keys_col.child(line);
    }

    let add_btn = small_icon_btn(
        &format!("settings-shortcut-add-{}", action_group.action),
        Icon::Add,
        ButtonTone::Text,
        ShortcutMsg::AddForAction {
            name: action_group.name.clone(),
            action: action_group.action.clone(),
        },
        state,
        ctx,
    );

    let control = row()
        .items_center()
        .gap(m::HEADING_GAP)
        .child(keys_col)
        .child(add_btn);

    let mut setting = Setting::new(&action_group.name).control(control);
    if let Some(sub) = group_subtitle(action_group) {
        setting = setting.subtitle(sub);
    }
    setting.build(state)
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

fn category_chips(active: Option<Category>, state: &ShellState) -> Message {
    let mut chips = Vec::with_capacity(CATEGORY_ORDER.len() + 1);
    chips.push(chip(
        &state.theme,
        Chip {
            key: NodeKey::named("settings-shortcut-cat-all"),
            label: "All".to_owned(),
            kind: ChipKind::Filter,
            selected: active.is_none(),
            on_click: Some(ClickHandler::new(msg(ShortcutMsg::Category(None)))),
            ..Chip::default()
        },
    ));
    for (idx, cat) in CATEGORY_ORDER.into_iter().enumerate() {
        chips.push(chip(
            &state.theme,
            Chip {
                key: NodeKey::named(&format!("settings-shortcut-cat-{idx}")),
                label: cat.title().to_owned(),
                kind: ChipKind::Filter,
                selected: active == Some(cat),
                on_click: Some(ClickHandler::new(msg(ShortcutMsg::Category(Some(cat))))),
                ..Chip::default()
            },
        ));
    }
    chip_strip(chips)
}

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let draft = &settings.shortcuts;
    let filter = draft.filter.value.trim();

    let hints = toggle(
        "settings-key-hints",
        state.prefs.key_hints,
        send(SettingsMsg::KeyHints(!state.prefs.key_hints)),
        state,
        ctx,
    );
    let hints = Setting::new("Show key hints")
        .subtitle("What the keys do, under the launcher, switcher and the like")
        .control(hints)
        .build(state);

    let search = search_box(
        "settings-shortcut-filter",
        Field::Filter,
        &draft.filter,
        "Search shortcuts",
        SearchMode::Search,
        Some(ShortcutMsg::ClearFilter),
        state,
        ctx,
    );
    let mut top = row()
        .w(width)
        .gap(m::ROW_GAP)
        .items_center()
        .child(row().flex_1().min_w(0.0).child(search))
        .child(action_full(
            "settings-shortcut-add",
            "Add shortcut",
            Some(Icon::Add),
            ButtonTone::Filled,
            false,
            ShortcutMsg::Add,
            state,
            ctx,
        ));
    if state.triton_binds != default_binds() {
        top = top.child(action(
            "settings-shortcut-reset-all",
            "Reset all",
            ButtonTone::Tonal,
            ShortcutMsg::RequestResetAll,
            state,
            ctx,
        ));
    }

    let mut groups = vec![
        group("", [hints], state),
        top,
        category_chips(draft.category, state),
    ];
    if !state.niri_binds.unread.is_empty() {
        groups.push(note(
            format!(
                "Could not read shortcuts from {}",
                state.niri_binds.unread.join(", ")
            ),
            state,
        ));
    }

    let order = |c: Category| CATEGORY_ORDER.iter().position(|&a| a == c);
    let all_groups = grouped_listing(&state.niri_binds, &state.triton_binds);
    let mut shown: Vec<(Option<usize>, &ActionGroup)> = all_groups
        .iter()
        .filter(|g| {
            draft.category.is_none_or(|wanted| g.category == wanted) && matches_group(g, filter)
        })
        .map(|g| (order(g.category), g))
        .collect();
    shown.sort_by(|a, b| (a.0, &a.1.name).cmp(&(b.0, &b.1.name)));

    let found = !shown.is_empty();
    for here in shown.chunk_by(|a, b| a.0 == b.0) {
        let Some(category) = here[0].0.map(|i| CATEGORY_ORDER[i]) else {
            continue;
        };
        let rows: Vec<Message> = here
            .iter()
            .map(|(_, g)| action_group_row(g, state, ctx))
            .collect();
        groups.push(group(category.title(), rows, state));
    }

    if !found {
        groups.extend(placeholder(Icon::Keyboard, "No shortcuts match", state));
    }
    groups
}

// ── Modals ───────────────────────────────────────────────────────────────────

fn key_capture_section(
    settings: &State,
    form: &Form,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let draft = &settings.shortcuts;
    let scheme = &state.theme.scheme;
    let recording = draft.recording == Some(Target::Form);

    let key_display = if recording {
        text(
            "Press keys... Esc cancels",
            TypeStyle::BODY_M,
            scheme.primary,
        )
    } else if let Some(key) = &form.key {
        keycaps(key, state)
    } else {
        text(
            "No shortcut set",
            TypeStyle::BODY_M,
            scheme.on_surface_variant,
        )
    };

    let record_btn = if recording {
        action(
            "settings-modal-record-cancel",
            "Cancel",
            ButtonTone::Tonal,
            ShortcutMsg::StopRecording,
            state,
            ctx,
        )
    } else {
        action(
            "settings-modal-record",
            if form.key.is_some() {
                "Change keys"
            } else {
                "Record keys"
            },
            ButtonTone::Tonal,
            ShortcutMsg::Record,
            state,
            ctx,
        )
    };

    let capture_bar = row()
        .w_full()
        .min_h(m::ROW_HEIGHT)
        .px(m::ROW_PAD)
        .py(m::HEADING_GAP)
        .gap(m::ROW_GAP)
        .items_center()
        .rounded(triton_design::shape::RADII.sm)
        .bg(Rgba::from_color(scheme.surface_container_high))
        .child(row().flex_1().min_w(0.0).items_center().child(key_display))
        .child(record_btn);

    let conflict_banner = draft.taken.as_ref().map(|taken| {
        let keys = key_labels(&taken.keys).join(" + ");
        let (bg, fg, message) = match &taken.fixed {
            Some(file) => (
                Rgba::from_color(scheme.error_container),
                Rgba::from_color(scheme.on_error_container),
                format!(
                    "{keys} is bound to “{}” in {file}, which overrides Triton's config. Edit that file to change it.",
                    taken.by
                ),
            ),
            None => (
                Rgba::from_color(scheme.tertiary_container),
                Rgba::from_color(scheme.on_tertiary_container),
                format!("{keys} is already bound to “{}”.", taken.by),
            ),
        };
        let mut banner = row()
            .w_full()
            .p(Edges::all(10.0))
            .gap(m::HEADING_GAP)
            .items_center()
            .rounded(triton_design::shape::RADII.sm)
            .bg(bg)
            .child(icon(Icon::Warning, IconStyle::Outlined, SIZE.icon_s, fg).flex_shrink(0.0))
            .child(
                row()
                    .flex_1()
                    .min_w(0.0)
                    .child(text(message, TypeStyle::BODY_S, fg).text_wrap()),
            );
        if taken.fixed.is_none() {
            banner = banner.child(action(
                "settings-modal-conflict-replace",
                "Replace",
                ButtonTone::Filled,
                ShortcutMsg::Replace,
                state,
                ctx,
            ));
        }
        banner
    });

    col()
        .w_full()
        .gap(m::HEADING_GAP)
        .child(field_label("Shortcut key", state))
        .child(capture_bar)
        .child_opt(conflict_banner)
}

fn action_catalog_list(
    key: &str,
    specs: &[ActionSpec],
    form: &Form,
    max_height: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let query = form.action_filter.value.trim();
    let theme = &state.theme;
    let rows: Vec<Message> = specs
        .iter()
        .filter(|spec| {
            query.is_empty() || fuzzy::score(query, spec.label, spec.action_kdl).is_some()
        })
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
        return note("No matching actions".to_owned(), state);
    }

    scroll_area(
        NodeKey::named(key),
        ScrollExtent::AtMost(max_height),
        ScrollAreaOptions::default(),
        theme,
        ctx.interaction,
        ctx.anim,
        [list_group(ListFill::Raised, theme, rows)],
    )
}

fn action_section(form: &Form, state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let kinds = [
        (ActionKind::Triton, "Triton"),
        (ActionKind::Niri, "Niri"),
        (ActionKind::Command, "Command"),
    ];
    let selected = kinds.iter().position(|(k, _)| *k == form.kind);
    let picker = segmented(
        NodeKey::named("settings-modal-action-kind"),
        SegmentedStyle::Veil,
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

    let mut section = col()
        .w_full()
        .gap(m::HEADING_GAP)
        .child(field_label("Action", state))
        .child(picker);

    match form.kind {
        ActionKind::Triton => {
            section = section
                .child(search_box(
                    "settings-modal-triton-filter",
                    Field::ActionFilter,
                    &form.action_filter,
                    "Filter Triton actions",
                    SearchMode::Search,
                    Some(ShortcutMsg::ClearActionFilter),
                    state,
                    ctx,
                ))
                .child(action_catalog_list(
                    "settings-modal-triton-list",
                    TRITON_ACTIONS,
                    form,
                    180.0,
                    state,
                    ctx,
                ));
        }
        ActionKind::Niri => {
            section = section
                .child(search_box(
                    "settings-modal-niri-filter",
                    Field::ActionFilter,
                    &form.action_filter,
                    "Filter niri actions",
                    SearchMode::Search,
                    Some(ShortcutMsg::ClearActionFilter),
                    state,
                    ctx,
                ))
                .child(action_catalog_list(
                    "settings-modal-niri-list",
                    NIRI_ACTIONS,
                    form,
                    150.0,
                    state,
                    ctx,
                ))
                .child(modal_input(
                    "settings-modal-niri-custom",
                    Field::Command,
                    &form.command,
                    "Custom niri action, e.g. close-window",
                    None,
                    state,
                    ctx,
                ));
        }
        ActionKind::Command => {
            section = section.child(modal_input(
                "settings-modal-command",
                Field::Command,
                &form.command,
                "Command, e.g. foot or firefox",
                Some(Icon::Terminal),
                state,
                ctx,
            ));
        }
    }
    section
}

fn options_section(form: &Form, state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let locked_row = Setting::new("Allow when locked")
        .subtitle("Run even while the lock screen is active")
        .control(toggle(
            "settings-modal-allow-locked",
            form.allow_when_locked,
            msg(ShortcutMsg::AllowWhenLocked(!form.allow_when_locked)),
            state,
            ctx,
        ))
        .build(state);

    let repeat_opts = [(None, "Default"), (Some(true), "On"), (Some(false), "Off")];
    let repeat_sel = repeat_opts.iter().position(|(v, _)| *v == form.repeat);
    let repeat_control = segmented(
        NodeKey::named("settings-modal-repeat"),
        SegmentedStyle::Veil,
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
    let repeat_row = Setting::new("Repeat while held")
        .below(repeat_control)
        .build(state);

    let cooldown_opts = [(None, "None"), (Some(150), "150 ms"), (Some(300), "300 ms")];
    let cooldown_sel = cooldown_opts
        .iter()
        .position(|(v, _)| *v == form.cooldown_ms);
    let cooldown_control = segmented(
        NodeKey::named("settings-modal-cooldown"),
        SegmentedStyle::Veil,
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
    let cooldown_row = Setting::new("Cooldown")
        .below(cooldown_control)
        .build(state);

    col()
        .w_full()
        .gap(m::HEADING_GAP)
        .child(field_label("Options", state))
        .child(list_group(
            ListFill::Raised,
            &state.theme,
            [locked_row, repeat_row, cooldown_row],
        ))
}

fn editor_modal(
    settings: &State,
    form: &Form,
    state: &ShellState,
    width: f32,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let draft = &settings.shortcuts;
    let dialog_w = 540.0_f32.min((width - 32.0).max(320.0));
    let max_dialog_h = (height - 64.0).max(320.0);
    let scroll_max_h = (max_dialog_h - 156.0).max(160.0);

    let label_section = col()
        .w_full()
        .gap(m::HEADING_GAP)
        .child(field_label("Label (optional)", state))
        .child(modal_input(
            "settings-modal-label",
            Field::Name,
            &form.name,
            "Shown in the shortcut overlay",
            None,
            state,
            ctx,
        ));

    let key_section = key_capture_section(settings, form, state, ctx);
    let actions_section = action_section(form, state, ctx);
    let opts_section = options_section(form, state, ctx);

    let body = scroll_area(
        NodeKey::named("settings-shortcut-modal-scroll"),
        ScrollExtent::AtMost(scroll_max_h),
        ScrollAreaOptions {
            gap: m::GAP,
            ..ScrollAreaOptions::default()
        },
        &state.theme,
        ctx.interaction,
        ctx.anim,
        [key_section, actions_section, label_section, opts_section],
    );

    let mut actions = Vec::new();
    if let Some(orig_key) = form.resettable_default_key() {
        actions.push(action(
            "settings-modal-reset-default",
            "Reset to default",
            ButtonTone::Tonal,
            ShortcutMsg::Reset(orig_key),
            state,
            ctx,
        ));
    }
    actions.push(action(
        "settings-modal-cancel",
        "Cancel",
        ButtonTone::Tonal,
        ShortcutMsg::CancelForm,
        state,
        ctx,
    ));
    actions.push(action_full(
        "settings-modal-save",
        "Save",
        None,
        ButtonTone::Filled,
        !draft.can_save(),
        ShortcutMsg::Save,
        state,
        ctx,
    ));

    let title = if form.editing_key.is_some() {
        "Edit shortcut"
    } else {
        "Add shortcut"
    };

    let card = dialog_card(
        &state.theme,
        DialogCard {
            key: NodeKey::named("settings-shortcut-editor-dialog"),
            icon: Some(Icon::Keyboard),
            title: title.to_owned(),
            width: Some(dialog_w),
            content: vec![body],
            actions,
            ..DialogCard::default()
        },
    );

    modal_overlay(
        NodeKey::named("settings-shortcut-editor-scrim"),
        Some(ClickHandler::new(msg(ShortcutMsg::CancelForm))),
        card,
    )
}

/// Optional full-window modal overlay for the Shortcuts page (Reset All
/// confirmation or Add / Edit Shortcut dialog).
pub(super) fn modal(
    settings: &State,
    state: &ShellState,
    width: f32,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Option<Message> {
    let draft = &settings.shortcuts;
    if draft.confirm_reset_all {
        return Some(confirm_dialog(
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
        ));
    }
    if let Some(form) = &draft.form {
        return Some(editor_modal(settings, form, state, width, height, ctx));
    }
    None
}

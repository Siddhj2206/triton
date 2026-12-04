//! Drawing the Shortcuts page.

pub(crate) mod draft;

use crate::keys::KeyPress;
use crate::niri::binds::shipped_binds;
use crate::niri::shortcuts::{Bind, Category, Entry, Origin, key_id, key_labels};
use crate::settings::blocks::{Elements, Setting, group, placeholder, send};
use crate::settings::{Field, SettingsMsg, ShortcutMsg, State, Target};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::util::fuzzy;
use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, NodeKey, ViewContext, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, KeycapStyle, SearchField, SearchMode, SegmentedItem,
    SegmentedStyle, TextInputState, button, keycap, search_field, segmented,
};

type Message = Element<ShellMessage>;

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
    button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(key),
            label: label.to_owned(),
            tone,
            size: ButtonSize::S,
            on_click: Some(ClickHandler::new(msg(on))),
            ..Button::default()
        },
    )
}

fn field(
    key: &str,
    which: Field,
    value: &TextInputState,
    hint: &str,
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
            mode: if which == Field::Command {
                SearchMode::Command
            } else {
                SearchMode::Search
            },
            keycap_hint: None,
            on_clear: None,
            on_event: Some(Box::new(move |event: &InputEvent| {
                let press = KeyPress::from_event(event)?;
                let typed = ShortcutMsg::Typed(which, press);
                Some(ShellMessage::Settings(SettingsMsg::Shortcut(typed)))
            })),
        },
    )
}

fn keycaps(key: &str, state: &ShellState) -> Message {
    row().gap(m::HEADING_GAP).children(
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

/// While keys are awaited, or after pressing ones something else has.
fn recorder(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Option<Message> {
    let draft = &settings.shortcuts;
    if draft.recording.is_some() {
        let cancel = action(
            "settings-record-cancel",
            "Cancel",
            ButtonTone::Tonal,
            ShortcutMsg::StopRecording,
            state,
            ctx,
        );
        return Some(
            col()
                .gap(m::HEADING_GAP)
                .child(note(
                    "Press the new shortcut. Esc cancels.".to_owned(),
                    state,
                ))
                .child(row().justify_end().child(cancel)),
        );
    }
    let taken = draft.taken.as_ref()?;
    let keys = key_labels(&taken.keys).join(" + ");
    let words = match &taken.fixed {
        Some(file) => format!(
            "{keys} is bound to “{}” in {file}, which has the last word. Change it there.",
            taken.by
        ),
        None => format!("{keys} is already “{}”.", taken.by),
    };
    let mut buttons = row().justify_end().gap(m::ROW_GAP).child(action(
        "settings-taken-leave",
        "Cancel",
        ButtonTone::Tonal,
        ShortcutMsg::Leave,
        state,
        ctx,
    ));
    if taken.fixed.is_none() {
        buttons = buttons.child(action(
            "settings-taken-replace",
            "Replace",
            ButtonTone::Filled,
            ShortcutMsg::Replace,
            state,
            ctx,
        ));
    }
    Some(
        col()
            .gap(m::HEADING_GAP)
            .child(note(words, state))
            .child(buttons),
    )
}

fn form(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Option<Message> {
    let draft = &settings.shortcuts;
    let form = draft.form.as_ref()?;
    let kinds = [(false, "Command"), (true, "niri action")];
    let kind = segmented(
        NodeKey::named("settings-shortcut-kind"),
        SegmentedStyle::Standard,
        Some(usize::from(form.niri_action)),
        &state.theme,
        kinds
            .into_iter()
            .map(|(niri_action, label)| SegmentedItem {
                icon: None,
                label: Some(label.to_owned()),
                on_click: Some(ClickHandler::new(msg(ShortcutMsg::Kind(niri_action)))),
            })
            .collect(),
    );
    let name = field(
        "settings-shortcut-name",
        Field::Name,
        &form.name,
        "Name (optional)",
        state,
        ctx,
    );
    let hint = if form.niri_action {
        "Action, such as close-window"
    } else {
        "Command, such as foot"
    };
    let command = field(
        "settings-shortcut-command",
        Field::Command,
        &form.command,
        hint,
        state,
        ctx,
    );
    let mut body = col()
        .gap(m::ROW_GAP)
        .p(m::ROW_PAD)
        .child(kind)
        .child(name)
        .child(command);
    let waiting = draft.recording == Some(Target::New)
        || (draft.taken.is_some() && draft.recording.is_none() && draft.open.is_none());
    if waiting {
        body = body.child_opt(recorder(settings, state, ctx));
    } else {
        let mut buttons = row().justify_end().gap(m::ROW_GAP).child(action(
            "settings-shortcut-discard",
            "Cancel",
            ButtonTone::Tonal,
            ShortcutMsg::CancelForm,
            state,
            ctx,
        ));
        if form.ready() {
            buttons = buttons.child(action(
                "settings-shortcut-record",
                "Set keys",
                ButtonTone::Filled,
                ShortcutMsg::Record,
                state,
                ctx,
            ));
        }
        body = body.child(buttons);
    }
    Some(group("New shortcut", [body], state))
}

fn entry_row(
    entry: &Entry,
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let draft = &settings.shortcuts;
    let key = entry.bind.key.clone();
    let id = key_id(&key);
    let from = match &entry.from {
        Origin::Shipped => None,
        Origin::Yours => Some("Modified".to_owned()),
        Origin::File(file) => Some(file.clone()),
    };
    let mut setting = Setting::new(entry.bind.name()).control(keycaps(&key, state));
    if let Some(from) = from {
        setting = setting.subtitle(from);
    }
    if draft.open.as_ref() == Some(&id) {
        let below = if entry.fixed {
            note(
                "Defined later in your config. Edit that file to change it.".to_owned(),
                state,
            )
        } else if let Some(recorder) = recorder(settings, state, ctx) {
            recorder
        } else {
            let mut buttons = row().justify_end().gap(m::ROW_GAP).child(action(
                "settings-shortcut-remove",
                "Remove",
                ButtonTone::Tonal,
                ShortcutMsg::Remove(key.clone()),
                state,
                ctx,
            ));
            if entry.from == Origin::Yours {
                buttons = buttons.child(action(
                    "settings-shortcut-reset",
                    "Reset",
                    ButtonTone::Tonal,
                    ShortcutMsg::Reset(key.clone()),
                    state,
                    ctx,
                ));
            }
            buttons.child(action(
                "settings-shortcut-move",
                "Change keys",
                ButtonTone::Filled,
                ShortcutMsg::Move(key.clone()),
                state,
                ctx,
            ))
        };
        setting = setting.below(below);
    }
    setting
        .build(state)
        .id(NodeKey::named(&format!("settings-bind-{id}")))
        .on_click(msg(ShortcutMsg::Open(key)))
}

fn matches(bind: &Bind, name: &str, filter: &str) -> bool {
    filter.is_empty() || fuzzy::score(filter, name, &key_labels(&bind.key).join(" ")).is_some()
}

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let shipped = shipped_binds();
    let (entries, off) = state.niri_binds.listing(&shipped, &state.bind_changes);
    let draft = &settings.shortcuts;
    let filter = draft.filter.value.trim();

    let search = field(
        "settings-shortcut-filter",
        Field::Filter,
        &draft.filter,
        "Search shortcuts",
        state,
        ctx,
    );
    let mut top = row()
        .w(width)
        .gap(m::ROW_GAP)
        .items_center()
        .child(row().flex_1().min_w(0.0).child(search))
        .child(action(
            "settings-shortcut-add",
            "Add shortcut",
            ButtonTone::Filled,
            ShortcutMsg::Add,
            state,
            ctx,
        ));
    if state.bind_changes != Default::default() {
        top = top.child(action(
            "settings-shortcut-reset-all",
            "Reset all",
            ButtonTone::Tonal,
            ShortcutMsg::ResetAll,
            state,
            ctx,
        ));
    }
    let hints = crate::settings::blocks::toggle(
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
    let mut groups = vec![group("", [hints], state), top];
    if !state.niri_binds.unread.is_empty() {
        groups.push(note(
            format!(
                "Could not read shortcuts from {}",
                state.niri_binds.unread.join(", ")
            ),
            state,
        ));
    }
    groups.extend(form(settings, state, ctx));

    // Naming and sorting a bind parse its action: once each, not per category
    // and per comparison.
    let order = |c: Category| Category::ALL.iter().position(|&a| a == c);
    let mut shown: Vec<(Option<usize>, String, &Entry)> = entries
        .iter()
        .filter_map(|e| {
            let name = e.bind.name();
            matches(&e.bind, &name, filter).then(|| (order(e.bind.category()), name, e))
        })
        .collect();
    shown.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let mut found = !shown.is_empty();
    for here in shown.chunk_by(|a, b| a.0 == b.0) {
        let Some(category) = here[0].0.map(|i| Category::ALL[i]) else {
            continue;
        };
        let rows: Vec<Message> = here
            .iter()
            .map(|(_, _, e)| entry_row(e, settings, state, ctx))
            .collect();
        groups.push(group(category.title(), rows, state));
    }

    let off: Vec<&Bind> = off
        .iter()
        .filter(|b| matches(b, &b.name(), filter))
        .collect();
    if !off.is_empty() {
        found = true;
        let rows: Vec<Message> = off
            .into_iter()
            .map(|bind| {
                let restore = action(
                    &format!("settings-restore-{}", key_id(&bind.key)),
                    "Restore",
                    ButtonTone::Tonal,
                    ShortcutMsg::Reset(bind.key.clone()),
                    state,
                    ctx,
                );
                Setting::new(bind.name())
                    .subtitle(key_labels(&bind.key).join(" + "))
                    .control(restore)
                    .build(state)
            })
            .collect();
        groups.push(group("Disabled", rows, state));
    }
    if !found {
        groups.extend(placeholder(Icon::Keyboard, "No shortcuts match", state));
    }
    groups
}

//! What the Users, Date & Time, Region and About pages share: the draft of
//! what is being typed, and the rows to type it in.

pub(crate) mod draft;

use crate::keys::KeyPress;
use crate::settings::SystemField as Field;
use crate::settings::blocks::small;
use crate::settings::blocks::{Elements, Setting, send};
use crate::settings::{OpenList, SettingsMsg, State, SystemMsg};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::metric::settings as m;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, NodeKey, ViewContext, col, text};
use triton_kit::{
    ButtonTone, ListFill, SearchField, SearchMode, list_group, list_row, list_row_text,
    search_field,
};
use triton_services::Command;

pub(super) type Message = Element<ShellMessage>;

/// A long list shows this many matches.
const MATCHES: usize = 6;

pub(super) fn system(msg: SystemMsg) -> SettingsMsg {
    SettingsMsg::System(msg)
}

pub(super) fn service(command: Command) -> SettingsMsg {
    SettingsMsg::Service(command)
}

pub(super) fn typed(field: Field, event: &InputEvent) -> Option<ShellMessage> {
    let press = KeyPress::from_event(event)?;
    Some(ShellMessage::Settings(system(SystemMsg::Typed(
        field, press,
    ))))
}

pub(super) fn line(
    field: Field,
    value: &triton_kit::TextInputState,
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
            key: NodeKey::named(&format!("settings-{field:?}")),
            placeholder: hint.to_owned(),
            mode: SearchMode::Command,
            keycap_hint: None,
            on_clear: None,
            on_event: Some(Box::new(move |event: &InputEvent| typed(field, event))),
        },
    )
}

pub(super) fn note(words: &str, bad: bool, state: &ShellState) -> Message {
    let scheme = &state.theme.scheme;
    let ink = if bad {
        scheme.error
    } else {
        scheme.on_surface_variant
    };
    text(words.to_owned(), TypeStyle::BODY_S, ink)
}

pub(super) fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

// ── Date & Time, Region ──────────────────────────────────────────────────────

/// A row holding one of a long list, which opens to be searched.
#[allow(
    clippy::too_many_arguments,
    reason = "a page view takes the window context positionally, like a kit widget"
)]
pub(super) fn searched<'a>(
    field: Field,
    title: &str,
    held: String,
    all: impl Iterator<Item = (&'a str, String)>,
    with: impl Fn(&str) -> SettingsMsg,
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let open = settings.list == Some(OpenList::System(field));
    let label = if open { "Cancel" } else { "Change" };
    let mut setting = Setting::new(title).subtitle(held).control(small(
        &format!("settings-list-{field:?}"),
        label,
        ButtonTone::Tonal,
        system(SystemMsg::List(field)),
        state,
        ctx,
    ));
    if open {
        let filter = &settings.system.filter;
        let wanted = filter.value.to_lowercase().replace(' ', "_");
        let spoken = filter.value.to_lowercase();
        let theme = &state.theme;
        let rows: Elements = all
            .filter(|(code, name)| {
                code.to_lowercase().contains(&wanted) || name.to_lowercase().contains(&spoken)
            })
            .take(MATCHES)
            .map(|(code, name)| {
                list_row(
                    NodeKey::named(&format!("settings-found-{code}")),
                    ListFill::Raised,
                    false,
                    theme,
                    Some(ClickHandler::new(send(with(code)))),
                    [list_row_text(&name, None, false, theme)],
                )
            })
            .collect();
        let below = col()
            .gap(m::HEADING_GAP)
            .child(line(field, filter, "Search", state, ctx))
            .child(list_group(ListFill::Raised, theme, rows));
        setting = setting.below(below);
    }
    setting.build(state)
}

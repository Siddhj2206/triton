//! The calendar links on the Bar & Shell page.

use crate::keys::KeyPress;
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Setting, group, send};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, Key, NodeKey, ViewContext, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, SearchField, SearchMode, TextInputAction, TextInputState,
    button, search_field,
};
use triton_services::{CalendarState, ClipContent, calendar_link};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarMsg {
    Typed(KeyPress),
    /// Put the last copied text in the field.
    Paste,
    Add,
    /// Stop following the calendar in this place.
    Remove(usize),
}

/// The link being typed.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub link: TextInputState,
    /// What was last sent is not a web address.
    pub refused: bool,
}

impl Draft {
    /// Take a choice; the link to follow, once there is one. `copied` is the
    /// last text on the clipboard.
    pub fn update(&mut self, msg: CalendarMsg, copied: Option<&str>) -> Option<String> {
        match msg {
            CalendarMsg::Paste => {
                if let Some(copied) = copied {
                    self.link = TextInputState::new(copied.trim().to_owned());
                    self.refused = false;
                }
                None
            }
            CalendarMsg::Add => self.add(),
            CalendarMsg::Typed(press) => {
                if press.ctrl && matches!(press.key, Key::Char('v' | 'V')) {
                    return self.update(CalendarMsg::Paste, copied);
                }
                if press.key == Key::Escape {
                    *self = Self::default();
                    return None;
                }
                match self.link.apply_key(&press.to_event()) {
                    Some(TextInputAction::Submit) => self.add(),
                    Some(_) => {
                        self.refused = false;
                        None
                    }
                    None => None,
                }
            }
            // The shell holds the links.
            CalendarMsg::Remove(_) => None,
        }
    }

    fn add(&mut self) -> Option<String> {
        if self.link.value.trim().is_empty() {
            return None;
        }
        let link = calendar_link(&self.link.value);
        match link {
            Some(_) => *self = Self::default(),
            None => self.refused = true,
        }
        link
    }
}

/// The newest text copied, if the newest copy is text.
pub(crate) fn copied(state: &ShellState) -> Option<&str> {
    match &state.system.clipboard.as_ref()?.first()?.content {
        ClipContent::Text(text) => Some(text),
        ClipContent::Image { .. } | ClipContent::Files(_) => None,
    }
}

fn calendar(msg: CalendarMsg) -> SettingsMsg {
    SettingsMsg::Calendar(msg)
}

fn small(
    key: &str,
    label: &str,
    tone: ButtonTone,
    msg: CalendarMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(key),
            label: label.to_owned(),
            tone,
            size: ButtonSize::S,
            on_click: Some(ClickHandler::new(send(calendar(msg)))),
            ..Button::default()
        },
    )
}

pub(super) fn links(
    draft: &Draft,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let mut rows = Vec::new();
    for (at, held) in state.system.calendars.iter().enumerate() {
        let found = match held.state {
            CalendarState::Loading => "Fetching…".to_owned(),
            CalendarState::Failed => "Could not be fetched".to_owned(),
            CalendarState::NotPublic => {
                "Not public: add its secret address in iCal format instead".to_owned()
            }
            CalendarState::Read => match held.events.len() {
                1 => "1 event".to_owned(),
                n => format!("{n} events"),
            },
        };
        let remove = small(
            &format!("settings-calendar-remove-{at}"),
            "Remove",
            ButtonTone::Text,
            CalendarMsg::Remove(at),
            state,
            ctx,
        );
        rows.push(
            Setting::new(held.name.clone())
                .glyph(Icon::Event)
                .subtitle(found)
                .control(remove)
                .build(state),
        );
    }

    let field = search_field(
        &draft.link,
        SearchField {
            key: NodeKey::named("settings-calendar-link"),
            placeholder: "Calendar link (.ics)".to_owned(),
            mode: SearchMode::Command,
            keycap_hint: None,
            on_clear: None,
            on_event: Some(Box::new(|event: &InputEvent| {
                let press = KeyPress::from_event(event)?;
                Some(ShellMessage::Settings(calendar(CalendarMsg::Typed(press))))
            })),
        },
        &state.theme,
        ctx.interaction,
        ctx.text,
    );
    let buttons = row()
        .gap(m::HEADING_GAP)
        .child(small(
            "settings-calendar-paste",
            "Paste",
            ButtonTone::Tonal,
            CalendarMsg::Paste,
            state,
            ctx,
        ))
        .child(small(
            "settings-calendar-add",
            "Add",
            ButtonTone::Filled,
            CalendarMsg::Add,
            state,
            ctx,
        ));
    let mut below = col().gap(m::HEADING_GAP).child(field).child(buttons);
    if draft.refused {
        below = below.child(text(
            "That is not a web address".to_owned(),
            TypeStyle::BODY_S,
            state.theme.scheme.error,
        ));
    }
    rows.push(
        Setting::new("Add a calendar")
            .subtitle("Its iCal address; Google calls it the secret address in iCal format")
            .below(below)
            .build(state),
    );
    group("Calendars", rows, state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_web_address_is_followed() {
        let mut draft = Draft::default();
        draft.update(CalendarMsg::Paste, Some("not a link"));
        assert_eq!(draft.update(CalendarMsg::Add, None), None);
        assert!(draft.refused);
        draft.update(CalendarMsg::Paste, Some(" webcal://host.test/a.ics\n"));
        assert_eq!(
            draft.update(CalendarMsg::Add, None).as_deref(),
            Some("https://host.test/a.ics")
        );
        assert!(draft.link.value.is_empty() && !draft.refused);
    }
}

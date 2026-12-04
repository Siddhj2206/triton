//! One notification as a card, floating as a toast or as a row of the center.

use std::time::Duration;
use triton_engine::ui::ClickHandler;

use triton_design::icon::Icon;
use triton_design::metric;
use triton_engine::{Element, ImageStyle, InputEvent, NodeKey, ViewContext, row};
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, TextInput, TextInputState, ToastCard,
    ToastIdentity, ToastVariant, icon_button, text_input, toast_card,
};
use triton_services::{Notification, NotificationImage, apps};

use super::Entry;
use crate::keys::KeyPress;
use crate::pictures::PictureKey;
use crate::shell::ShellMessage;
use crate::state::ShellState;

type KeyHandler = Box<dyn Fn(&InputEvent) -> Option<ShellMessage>>;

/// What the user did with notifications.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyMsg {
    /// Click on the card itself.
    Activate(u32),
    Dismiss(u32),
    /// One of the sender's buttons.
    Act(u32, String),
    /// A key in the reply field.
    Reply(u32, KeyPress),
    SendReply(u32),
    /// Dismiss everything one application sent.
    Clear(String),
    ToggleDnd,
    /// Show or hide the times Do Not Disturb can be on for.
    DndMenu,
    DndFor(DndFor),
    /// Fold or unfold an application's group.
    Fold(String),
    ShowAll(String),
    /// Keyboard on the center.
    Key(KeyPress),
    /// The pointer came onto a toast, or left it.
    Hold(u32, bool),
    /// The count of waiting toasts was clicked.
    OpenCenter,
    /// Show or hide what can be done about an application's notifications.
    AppMenu(String),
    /// One of those, chosen.
    AppChoice(crate::notice_apps::NoticeApp),
    /// The pointer came into the center, or left it.
    CenterPointer(bool),
    /// The notes that came while the pointer was in the center, shown.
    ShowNew,
}

/// How long Do Not Disturb stays on (dux-shell's `DndPresets.qml`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DndFor {
    Minutes(u32),
    /// Until 8:00 the next morning.
    Morning,
    UntilOff,
}

impl DndFor {
    pub const ALL: [Self; 5] = [
        Self::Minutes(60),
        Self::Minutes(180),
        Self::Minutes(480),
        Self::Morning,
        Self::UntilOff,
    ];

    pub fn label(self) -> String {
        match self {
            Self::Minutes(60) => "1 hour".to_owned(),
            Self::Minutes(m) if m % 60 == 0 => format!("{} hours", m / 60),
            Self::Minutes(m) => format!("{m} minutes"),
            Self::Morning => "Until 8 AM".to_owned(),
            Self::UntilOff => "Until turned off".to_owned(),
        }
    }

    /// The picker's cell: a short label, or none for the infinity glyph.
    pub fn short(self) -> Option<String> {
        match self {
            Self::Minutes(m) if m % 60 == 0 => Some(format!("{}h", m / 60)),
            Self::Minutes(m) => Some(format!("{m}m")),
            Self::Morning => Some("Until 8 AM".to_owned()),
            Self::UntilOff => None,
        }
    }

    /// Which preset is running, if Do Not Disturb is on: on with no end is
    /// until turned off, on with an end is the preset that set it.
    pub fn running(dnd: bool, until: Option<i64>, chosen: Option<Self>) -> Option<Self> {
        match (dnd, until) {
            (false, _) => None,
            (true, None) => Some(Self::UntilOff),
            (true, Some(_)) => chosen.filter(|c| *c != Self::UntilOff),
        }
    }
}

pub(crate) fn send(message: NotifyMsg) -> ClickHandler<ShellMessage> {
    ClickHandler::new(move || ShellMessage::Notify(message.clone()))
}

pub fn card_key(id: u32) -> NodeKey {
    NodeKey::named(&format!("note-{id}"))
}

pub fn reply_key(id: u32) -> NodeKey {
    NodeKey::named(&format!("note-reply-{id}"))
}

/// `now`, `4 min`, `2 h`, `3 d`.
pub(crate) fn age(elapsed: Duration) -> String {
    let minutes = elapsed.as_secs() / 60;
    match minutes {
        0 => "now".to_owned(),
        1..60 => format!("{minutes} min"),
        60..1440 => format!("{} h", minutes / 60),
        _ => format!("{} d", minutes / 1440),
    }
}

/// The sender's own picture: a contact, a thumbnail.
fn picture_key(entry: &Entry) -> Option<PictureKey> {
    match entry.note.image.as_ref()? {
        NotificationImage::Named(name) => {
            let name = name.strip_prefix("file://").unwrap_or(name);
            Some(if name.starts_with('/') {
                PictureKey::File(name.into())
            } else {
                PictureKey::Icon(name.to_owned())
            })
        }
        NotificationImage::Pixels { .. } => Some(PictureKey::Pixels(entry.note.id, entry.order())),
    }
}

/// The sending application's icon.
fn app_icon_key(note: &Notification, state: &ShellState) -> Option<PictureKey> {
    let named = note
        .app_icon
        .as_deref()
        .map(|icon| icon.strip_prefix("file://").unwrap_or(icon).to_owned());
    let installed = || {
        let id = note.desktop_entry.as_deref().unwrap_or(&note.app_name);
        apps::find_by_app_id(&state.apps, id)?.icon.clone()
    };
    named.or_else(installed).map(PictureKey::Icon)
}

/// Pictures the card for `entry` can use. The fake backend reads no files.
pub(crate) fn pictures(entry: &Entry, state: &ShellState, real: bool) -> Vec<PictureKey> {
    let inline = matches!(entry.note.image, Some(NotificationImage::Pixels { .. }));
    let mut keys = Vec::new();
    if real || inline {
        keys.extend(picture_key(entry));
    }
    if real {
        keys.extend(app_icon_key(&entry.note, state));
    }
    keys
}

fn identity(entry: &Entry, state: &ShellState) -> ToastIdentity {
    let loaded = |key: Option<PictureKey>| key.and_then(|key| state.pictures.get(&key));
    if let Some(id) = loaded(picture_key(entry)) {
        return ToastIdentity::Image(id, ImageStyle::default());
    }
    if let Some(id) = loaded(app_icon_key(&entry.note, state)) {
        return ToastIdentity::AppImage(id, ImageStyle::default());
    }
    if entry.call() {
        return ToastIdentity::Initials(initials(&entry.note.summary));
    }
    ToastIdentity::AppIcon(if entry.critical() {
        Icon::Error
    } else {
        Icon::Notifications
    })
}

/// Up to two initials of a caller's name.
fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// How a call's button looks, going by what the sender named it.
fn call_answer(key: &str) -> Option<(ButtonTone, Icon)> {
    let key = key.to_ascii_lowercase();
    if ["decline", "reject", "hangup", "hang-up"]
        .iter()
        .any(|word| key.contains(word))
    {
        Some((ButtonTone::Destructive, Icon::CallEnd))
    } else if ["accept", "answer"].iter().any(|word| key.contains(word)) {
        Some((ButtonTone::Accept, Icon::Call))
    } else {
        None
    }
}

fn actions(entry: &Entry) -> Vec<Button<ShellMessage>> {
    let note = &entry.note;
    let mut ordered: Vec<_> = note.actions.iter().enumerate().collect();
    // Decline sits on the left, whatever order the sender used.
    if entry.call() {
        ordered.sort_by_key(|(_, (key, _))| {
            !matches!(call_answer(key), Some((ButtonTone::Destructive, _)))
        });
    }
    ordered
        .into_iter()
        .map(|(index, (key, label))| {
            let answer = call_answer(key).filter(|_| entry.call());
            Button {
                key: NodeKey::named(&format!("note-action-{}-{index}", note.id)),
                label: label.clone(),
                lead_icon: answer.map(|(_, icon)| icon),
                tone: answer.map_or(
                    if index == 0 {
                        ButtonTone::Filled
                    } else {
                        ButtonTone::Veil
                    },
                    |(tone, _)| tone,
                ),
                on_click: Some(send(NotifyMsg::Act(note.id, key.clone()))),
                ..Default::default()
            }
        })
        .collect()
}

fn reply_field(
    note: &Notification,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    let placeholder = note.reply_placeholder.clone()?;
    let id = note.id;
    let empty = TextInputState::new("");
    let input = state.inbox.replies.get(&id).unwrap_or(&empty);
    // Only while focused: an idle field would otherwise take the keys meant for
    // the center.
    let typing: Option<KeyHandler> = if ctx.interaction.is_focused(reply_key(id)) {
        Some(Box::new(move |event| {
            let press = KeyPress::from_event(event)?;
            Some(ShellMessage::Notify(NotifyMsg::Reply(id, press)))
        }))
    } else {
        None
    };
    let field = text_input(
        &state.theme,
        ctx.interaction,
        ctx.text,
        input,
        TextInput {
            key: reply_key(id),
            placeholder: if placeholder.is_empty() {
                "Reply".to_owned()
            } else {
                placeholder
            },
            on_event: typing,
            ..TextInput::default()
        },
    );
    let send_button = icon_button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(&format!("note-send-{id}")),
            icon: Icon::Send,
            toggled: false,
            tone: ButtonTone::Filled,
            size: ButtonSize::M,
            disabled: false,
            on_click: Some(send(NotifyMsg::SendReply(id))),
        },
    );
    Some(
        row()
            .w_full()
            .gap(metric::toast::GAP_STACK)
            .items_center()
            .m(triton_engine::Edges::new(
                metric::toast::GAP_STACK,
                0.0,
                0.0,
                0.0,
            ))
            .child(row().flex_1().min_w(0.0).child(field))
            .child(send_button),
    )
}

/// How a card is being shown.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub width: f32,
    /// A row of the center rather than a toast.
    pub row: bool,
    pub selected: bool,
}

pub(crate) fn card(
    entry: &Entry,
    place: Place,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let note = &entry.note;
    let key = card_key(note.id);
    // The time makes way for the close button under the pointer.
    let hovered = ctx.interaction.is_hovered_within(key);
    let title = if note.summary.is_empty() {
        entry.app().to_owned()
    } else {
        note.summary.clone()
    };
    let variant = match note.progress {
        _ if entry.critical() => ToastVariant::Critical,
        Some(percent) => ToastVariant::Progress {
            value: f32::from(percent) / 100.0,
            label: None,
        },
        None => ToastVariant::Standard,
    };
    let extra = reply_field(note, state, ctx);
    toast_card(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        ToastCard {
            key,
            width: place.width,
            variant,
            identity: (!place.row).then(|| identity(entry, state)),
            title: Some(title),
            timestamp: (!hovered).then(|| age(ctx.now.saturating_duration_since(entry.arrived))),
            body: (!note.body.is_empty()).then(|| note.body.clone()),
            actions: actions(entry),
            on_dismiss: hovered.then(|| send(NotifyMsg::Dismiss(note.id))),
            on_activate: Some(send(NotifyMsg::Activate(note.id))),
            row: place.row,
            selected: place.selected,
            body_lines: if place.row { 3 } else { 2 },
            extra,
        },
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn ages_read_short() {
        let after = |secs| age(Duration::from_secs(secs));
        assert_eq!(after(59), "now");
        assert_eq!(after(4 * 60), "4 min");
        assert_eq!(after(3 * 3600), "3 h");
        assert_eq!(after(50 * 3600), "2 d");
    }

    #[test]
    fn the_running_dnd_preset() {
        let chosen = Some(DndFor::Minutes(180));
        assert_eq!(DndFor::running(false, Some(1), chosen), None);
        assert_eq!(DndFor::running(true, None, chosen), Some(DndFor::UntilOff));
        assert_eq!(DndFor::running(true, Some(1), chosen), chosen);
        // Turned on from elsewhere with an end, no preset known.
        assert_eq!(DndFor::running(true, Some(1), None), None);
    }

    #[test]
    fn short_labels() {
        let labels: Vec<_> = DndFor::ALL.iter().map(|d| d.short()).collect();
        assert_eq!(
            labels,
            [
                Some("1h".to_owned()),
                Some("3h".to_owned()),
                Some("8h".to_owned()),
                Some("Until 8 AM".to_owned()),
                None
            ]
        );
    }
}

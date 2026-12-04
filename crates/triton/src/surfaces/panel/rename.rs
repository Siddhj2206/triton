//! "Rename workspace": a name for the focused workspace, given to niri. An
//! empty name takes the name away, as dux-shell does.

use triton_design::icon::Icon;
use triton_design::metric::launcher;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, NodeKey, ViewContext};
use triton_kit::{
    Button, ButtonTone, DialogCard, TextInput, TextInputAction, TextInputState, button,
    dialog_card, text_input,
};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::niri::ipc::NiriAction;
use crate::shell::ShellMessage;
use crate::state::{ShellState, WorkspaceInfo};

#[derive(Debug, Clone, Default)]
pub struct State {
    /// The workspace being named; `None` when none had the focus.
    workspace: Option<u64>,
    input: TextInputState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameMsg {
    Key(KeyPress),
    Submit,
    Cancel,
}

pub fn field_key() -> NodeKey {
    NodeKey::named("rename-field")
}

impl State {
    /// Starts on the focused workspace, with its name to edit.
    pub(crate) fn begin(&mut self, workspaces: &[WorkspaceInfo]) {
        let focused = workspaces.iter().find(|w| w.is_focused);
        self.workspace = focused.map(|w| w.id);
        self.input = TextInputState::new(focused.and_then(|w| w.name.clone()).unwrap_or_default());
    }

    pub(crate) fn update(&mut self, msg: RenameMsg) -> Vec<Effect> {
        match msg {
            RenameMsg::Key(press) => match self.input.apply_key(&press.to_event()) {
                Some(TextInputAction::Submit) => self.submit(),
                Some(TextInputAction::Escape) => vec![Effect::Close],
                _ => Vec::new(),
            },
            RenameMsg::Submit => self.submit(),
            RenameMsg::Cancel => vec![Effect::Close],
        }
    }

    fn submit(&mut self) -> Vec<Effect> {
        let Some(id) = self.workspace.take() else {
            return vec![Effect::Close];
        };
        let name = self.input.value.trim();
        let name = (!name.is_empty()).then(|| name.to_owned());
        vec![
            Effect::Niri(NiriAction::NameWorkspace { id, name }),
            Effect::Close,
        ]
    }
}

fn send(message: RenameMsg) -> ClickHandler<ShellMessage> {
    ClickHandler::new(move || ShellMessage::Rename(message.clone()))
}

fn dialog(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let field = text_input(
        &view.input,
        TextInput {
            key: field_key(),
            placeholder: "Workspace name".to_owned(),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event).map(|press| ShellMessage::Rename(RenameMsg::Key(press)))
            })),
            ..TextInput::default()
        },
        &state.theme,
        ctx.interaction,
        ctx.text,
    );
    let mut answer = |key: &str, label: &str, tone, msg| {
        button(
            &state.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named(key),
                label: label.to_owned(),
                tone,
                on_click: Some(send(msg)),
                ..Button::default()
            },
        )
    };
    let actions = vec![
        answer(
            "rename-cancel",
            "Cancel",
            ButtonTone::Tonal,
            RenameMsg::Cancel,
        ),
        answer(
            "rename-confirm",
            "Rename",
            ButtonTone::Filled,
            RenameMsg::Submit,
        ),
    ];
    dialog_card(
        &state.theme,
        DialogCard {
            key: NodeKey::named("rename"),
            icon: Some(Icon::Edit),
            title: "Rename workspace".to_owned(),
            body: Some("Leave it empty to take the name away.".to_owned()),
            content: vec![field],
            actions,
            ..DialogCard::default()
        },
    )
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    Card {
        element: dialog(view, state, ctx),
        hints: Vec::new(),
        // Where the launcher and the password prompt come up.
        placement: Placement::Upper(launcher::TOP),
        backdrop: ShellMessage::DismissPanel,
        on_key: Box::new(|press: &KeyPress| {
            Some(ShellMessage::Rename(RenameMsg::Key(press.clone())))
        }),
    }
}

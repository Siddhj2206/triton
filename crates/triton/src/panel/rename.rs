//! "Rename workspace": a name for the focused workspace, given to niri. An
//! empty name takes the name away, as dux-shell does.

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::{auth as m, launcher};
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{Element, Key, NodeKey, Rgba, ViewContext, box_, col, icon, row, text};
use triton_kit::{
    Button, ButtonTone, TextInput, TextInputAction, TextInputState, button, panel, text_input,
};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::niri_ipc::NiriAction;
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
    /// A click beside the card.
    Ignore,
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
            RenameMsg::Key(press) if press.key == Key::Escape => vec![Effect::Close],
            RenameMsg::Key(press) => match self.input.apply_key(&press.to_event()) {
                Some(TextInputAction::Submit) => self.submit(),
                Some(TextInputAction::Escape) => vec![Effect::Close],
                _ => Vec::new(),
            },
            RenameMsg::Submit => self.submit(),
            RenameMsg::Cancel => vec![Effect::Close],
            RenameMsg::Ignore => Vec::new(),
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

fn send(message: RenameMsg) -> Box<dyn Fn() -> ShellMessage> {
    Box::new(move || ShellMessage::Rename(message.clone()))
}

fn dialog(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let disc = box_()
        .size(m::DISC, m::DISC)
        .items_center()
        .justify_center()
        .wave()
        .bg(Rgba::from_color(s.tertiary_container))
        .child(icon(
            Icon::Edit,
            IconStyle::Filled,
            SIZE.icon_l,
            Rgba::from_color(s.on_tertiary_container),
        ));
    let header = row()
        .w_full()
        .gap(m::HEADER_GAP)
        .items_center()
        .child(disc)
        .child(
            col().flex_grow(1.0).min_w(0.0).child(
                text(
                    "Rename workspace",
                    TypeStyle::TITLE_M,
                    Rgba::from_color(s.on_surface),
                )
                .truncate(),
            ),
        );
    let body = text(
        "Leave it empty to take the name away.",
        TypeStyle::BODY_M,
        Rgba::from_color(s.on_surface_variant),
    )
    .text_wrap();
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
    let actions = row()
        .w_full()
        .gap(m::HEADER_GAP)
        .justify_end()
        .child(answer(
            "rename-cancel",
            "Cancel",
            ButtonTone::Tonal,
            RenameMsg::Cancel,
        ))
        .child(answer(
            "rename-confirm",
            "Rename",
            ButtonTone::Filled,
            RenameMsg::Submit,
        ));
    panel(Material::Thick, RADII.xl, &state.theme)
        .id(NodeKey::named("rename"))
        .w(m::WIDTH)
        .p(m::PAD)
        .gap(m::GAP)
        .child(header)
        .child(body)
        .child(field)
        .child(actions)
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

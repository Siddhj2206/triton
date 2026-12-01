//! The prompt, for polkit, `NetworkManager` and Bluetooth pairing. The shell only
//! collects the answer; whoever asked decides whether it is good.

use std::time::Duration;

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::{auth as m, launcher};
use triton_design::motion::Easing;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{
    Element, Key, Keyframes, NodeKey, Rgba, SubtreeTransform, ViewContext, box_, col, icon, row,
    text,
};
use triton_kit::{
    Button, ButtonTone, PASSWORD_SHAKE_AMPLITUDE, PasswordField, TextInputAction, TextInputState,
    button, panel, password_field,
};
use triton_services::{AuthRequest, BLUETOOTH_PROMPTS, Command, PromptKind, Secret};

use super::{Card, Effect, Placement};
use crate::keys::KeyPress;
use crate::shell::ShellMessage;
use crate::state::ShellState;

#[derive(Clone, Default)]
pub struct State {
    /// The prompt being answered; `None` once it is over.
    pub serial: Option<u64>,
    input: TextInputState,
    revealed: bool,
    /// Enter was pressed before the password was asked for.
    queued: bool,
}

// The typed password stays out of logs.
impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("serial", &self.serial)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthMsg {
    Key(KeyPress),
    Submit,
    Reveal,
    Cancel,
    /// A click beside the card; the prompt stays.
    Ignore,
}

pub fn field_key() -> NodeKey {
    NodeKey::named("auth-password")
}

impl State {
    /// Answers `request`, or does nothing with a message that does not apply.
    pub(crate) fn update(&mut self, msg: AuthMsg, request: Option<&AuthRequest>) -> Vec<Effect> {
        match msg {
            AuthMsg::Key(press) if press.key == Key::Escape => self.cancel(),
            AuthMsg::Key(press) => match self.input.apply_key(&press.to_event()) {
                Some(TextInputAction::Submit) => self.submit(request),
                Some(TextInputAction::Escape) => self.cancel(),
                _ => Vec::new(),
            },
            AuthMsg::Submit => self.submit(request),
            AuthMsg::Reveal => {
                self.revealed = !self.revealed;
                Vec::new()
            }
            AuthMsg::Cancel => self.cancel(),
            AuthMsg::Ignore => Vec::new(),
        }
    }

    /// The password was asked for at last: send the one waiting.
    pub(crate) fn asked(&mut self, request: Option<&AuthRequest>) -> Vec<Effect> {
        if self.queued && request.is_some_and(|r| !r.busy) {
            return self.submit(request);
        }
        Vec::new()
    }

    fn submit(&mut self, request: Option<&AuthRequest>) -> Vec<Effect> {
        // While a fingerprint reader has its turn nothing else is asked; what
        // was typed waits for it to give up.
        if request.is_some_and(|r| r.busy && r.info.is_some() && r.kind == PromptKind::Password) {
            self.queued = !self.input.value.is_empty();
            return Vec::new();
        }
        let ready = request.is_some_and(|r| !r.busy && self.serial == Some(r.serial));
        let kind = request.map(|r| &r.kind);
        let Some(serial) = self.serial.filter(|_| ready) else {
            return Vec::new();
        };
        // A yes needs nothing typed; a code only shown takes no answer.
        if matches!(kind, Some(PromptKind::Show(_)))
            || (kind == Some(&PromptKind::Password) && self.input.value.is_empty())
        {
            return Vec::new();
        }
        self.queued = false;
        let typed = std::mem::take(&mut self.input);
        let answer = Secret::new(typed.value);
        vec![Effect::Service(Command::AuthRespond(serial, answer))]
    }

    fn cancel(&mut self) -> Vec<Effect> {
        let mut effects = self.leave();
        effects.push(Effect::Close);
        effects
    }

    /// Leaving the prompt any way refuses it.
    pub(crate) fn leave(&mut self) -> Vec<Effect> {
        self.input = TextInputState::default();
        self.serial
            .take()
            .map(|serial| Effect::Service(Command::AuthCancel(serial)))
            .into_iter()
            .collect()
    }
}

fn send(message: AuthMsg) -> Box<dyn Fn() -> ShellMessage> {
    Box::new(move || ShellMessage::Auth(message.clone()))
}

fn field(
    view: &State,
    request: &AuthRequest,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let shake = if request.failures > 0 && !state.reduce_motion {
        let a = PASSWORD_SHAKE_AMPLITUDE;
        let frames = Keyframes::new(Duration::from_millis(300), 0.0_f32)
            .at(0.2, -a, Easing::Linear)
            .at(0.45, a, Easing::Linear)
            .at(0.7, -a * 0.5, Easing::Linear)
            .at(1.0, 0.0, Easing::Linear);
        ctx.anim.keyframes_with_trigger(
            NodeKey::named("auth-shake"),
            &frames,
            request.failures.into(),
        )
    } else {
        0.0
    };
    let placeholder = if request.busy && request.info.is_none() {
        "Checking…".to_owned()
    } else if request.prompt.is_empty() {
        "Password".to_owned()
    } else {
        request.prompt.clone()
    };
    password_field(
        &view.input,
        PasswordField {
            key: field_key(),
            placeholder,
            revealed: view.revealed || request.echo,
            error: request.error.clone(),
            caps_lock_override: None,
            on_toggle_reveal: Some(send(AuthMsg::Reveal)),
            on_submit: Some(send(AuthMsg::Submit)),
            on_event: Some(Box::new(|event| {
                KeyPress::from_event(event).map(|press| ShellMessage::Auth(AuthMsg::Key(press)))
            })),
        },
        &state.theme,
        ctx.interaction,
        ctx.anim,
        ctx.text,
    )
    .transform(SubtreeTransform {
        translate_x: shake,
        ..SubtreeTransform::IDENTITY
    })
}

fn dialog(
    view: &State,
    request: &AuthRequest,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let strong = Rgba::from_color(s.on_surface);
    let muted = Rgba::from_color(s.on_surface_variant);
    let disc = box_()
        .size(m::DISC, m::DISC)
        .items_center()
        .justify_center()
        .wave()
        .bg(Rgba::from_color(s.tertiary_container))
        .child(icon(
            Icon::Key,
            IconStyle::Filled,
            SIZE.icon_l,
            Rgba::from_color(s.on_tertiary_container),
        ));
    // Only polkit asks who you are.
    let (title, who) = if request.serial >= BLUETOOTH_PROMPTS {
        ("Pair a device", None)
    } else if request.user.is_empty() {
        ("Password required", None)
    } else {
        (
            "Authentication required",
            Some(format!("as {}", request.user)),
        )
    };
    let header = row()
        .w_full()
        .gap(m::HEADER_GAP)
        .items_center()
        .child(disc)
        .child(
            col()
                .flex_grow(1.0)
                .min_w(0.0)
                .child(text(title, TypeStyle::TITLE_M, strong).truncate())
                .child_opt(who.map(|who| text(who, TypeStyle::BODY_S, muted).truncate())),
        );
    let body = text(request.message.clone(), TypeStyle::BODY_M, muted).text_wrap();
    let info = request
        .info
        .clone()
        .map(|info| {
            if view.queued {
                "The password is checked once the fingerprint reader gives up.".to_owned()
            } else {
                info
            }
        })
        .map(|info| text(info, TypeStyle::BODY_S, muted).text_wrap());
    let cancel = button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("auth-cancel"),
            label: "Cancel".to_owned(),
            tone: ButtonTone::Tonal,
            on_click: Some(send(AuthMsg::Cancel)),
            ..Button::default()
        },
    );
    let field = match &request.kind {
        PromptKind::Password => Some(field(view, request, state, ctx)),
        PromptKind::Confirm(Some(code)) | PromptKind::Show(code) => {
            Some(row().w_full().justify_center().child(text(
                code.clone(),
                TypeStyle::HEADLINE_L,
                strong,
            )))
        }
        PromptKind::Confirm(None) => None,
    };
    let confirm = matches!(request.kind, PromptKind::Confirm(_)).then(|| {
        button(
            &state.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("auth-confirm"),
                label: "Pair".to_owned(),
                tone: ButtonTone::Filled,
                on_click: Some(send(AuthMsg::Submit)),
                ..Button::default()
            },
        )
    });
    panel(Material::Thick, RADII.xl, &state.theme)
        .id(NodeKey::named("auth"))
        .w(m::WIDTH)
        .p(m::PAD)
        .gap(m::GAP)
        .child(header)
        .child(body)
        .child_opt(field)
        .child_opt(info)
        .child(
            row()
                .w_full()
                .gap(m::HEADER_GAP)
                .justify_end()
                .child(cancel)
                .child_opt(confirm),
        )
}

pub(crate) fn card(view: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    // Nothing to show once the request is gone, while the card leaves.
    let element = state.system.prompt().map_or_else(
        || box_().id(NodeKey::named("auth-gone")),
        |request| dialog(view, request, state, ctx),
    );
    Card {
        element,
        // Where the launcher comes up, over the desktop as it is.
        hints: Vec::new(),
        placement: Placement::Upper(launcher::TOP),
        backdrop: ShellMessage::Auth(AuthMsg::Ignore),
        on_key: Box::new(|press: &KeyPress| Some(ShellMessage::Auth(AuthMsg::Key(press.clone())))),
    }
}

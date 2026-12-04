//! "Keep these display settings?", with the time left before they revert.

use triton_design::icon::Icon;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, Key, NodeKey, ViewContext, col};
use triton_kit::{Button, ButtonTone, DialogCard, button, dialog_card};

use super::{Card, Placement};
use crate::keys::KeyPress;
use crate::shell::{REVERT_AFTER, ShellMessage};
use crate::state::ShellState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialMsg {
    Keep,
    Revert,
    /// A click beside the card.
    Ignore,
}

fn send(msg: TrialMsg) -> ClickHandler<ShellMessage> {
    ClickHandler::new(move || ShellMessage::Trial(msg))
}

fn dialog(
    since: std::time::Instant,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let left = REVERT_AFTER.saturating_sub(ctx.now.saturating_duration_since(since));
    let seconds = left.as_millis().div_ceil(1000).max(1);
    let plural = if seconds == 1 { "" } else { "s" };
    // The count is read while it runs.
    ctx.anim.request_continuous_frame();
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
            "display-revert",
            "Revert settings",
            ButtonTone::Tonal,
            TrialMsg::Revert,
        ),
        answer(
            "display-keep",
            "Keep changes",
            ButtonTone::Filled,
            TrialMsg::Keep,
        ),
    ];
    dialog_card(
        &state.theme,
        DialogCard {
            key: NodeKey::named("keep-display"),
            icon: Some(Icon::Monitor),
            title: "Keep these display settings?".to_owned(),
            body: Some(format!(
                "Settings changes will revert in {seconds} second{plural}"
            )),
            actions,
            ..DialogCard::default()
        },
    )
}

pub(crate) fn card(state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let (width, height) = ctx.logical_size;
    // Nothing to show once answered, while the card leaves.
    let body = state
        .display_trial
        .as_ref()
        .map(|trial| dialog(trial.since, state, ctx));
    let element: Element<ShellMessage> = col()
        .id(NodeKey::named("keep-display-root"))
        .size(width as f32, height as f32)
        .items_center()
        .justify_center()
        .child_opt(body);
    Card {
        element,
        hints: Vec::new(),
        placement: Placement::Fill,
        backdrop: ShellMessage::Trial(TrialMsg::Ignore),
        on_key: Box::new(|press: &KeyPress| match press.key {
            Key::Enter => Some(ShellMessage::Trial(TrialMsg::Keep)),
            _ => None,
        }),
    }
}

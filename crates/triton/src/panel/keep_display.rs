//! "Keep these display settings?", with the time left before they revert.

use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::metric::keep_display as m;
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::{Element, Key, NodeKey, Rgba, ViewContext, box_, col, icon, row, text};
use triton_kit::{Button, ButtonTone, button, panel};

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

fn send(msg: TrialMsg) -> Box<dyn Fn() -> ShellMessage> {
    Box::new(move || ShellMessage::Trial(msg))
}

fn dialog(
    since: std::time::Instant,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let s = &state.theme.scheme;
    let left = REVERT_AFTER.saturating_sub(ctx.now.saturating_duration_since(since));
    let seconds = left.as_millis().div_ceil(1000).max(1);
    let plural = if seconds == 1 { "" } else { "s" };
    // The count is read while it runs.
    ctx.anim.request_continuous_frame();
    let disc = box_()
        .size(m::DISC, m::DISC)
        .items_center()
        .justify_center()
        .wave()
        .bg(Rgba::from_color(s.tertiary_container))
        .child(icon(
            Icon::Monitor,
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
            row().flex_1().min_w(0.0).child(
                text(
                    "Keep these display settings?",
                    TypeStyle::TITLE_M,
                    Rgba::from_color(s.on_surface),
                )
                .text_wrap(),
            ),
        );
    let body = text(
        format!("Settings changes will revert in {seconds} second{plural}"),
        TypeStyle::BODY_M,
        Rgba::from_color(s.on_surface_variant),
    )
    .text_wrap();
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
        .justify_end()
        .gap(m::GAP)
        .child(answer(
            "display-revert",
            "Revert settings",
            ButtonTone::Tonal,
            TrialMsg::Revert,
        ))
        .child(answer(
            "display-keep",
            "Keep changes",
            ButtonTone::Filled,
            TrialMsg::Keep,
        ));
    panel(Material::Thick, RADII.xl, &state.theme)
        .id(NodeKey::named("keep-display"))
        .w(m::WIDTH)
        .p(m::PAD)
        .gap(m::GAP)
        .child(header)
        .child(body)
        .child(actions)
}

pub(crate) fn card(state: &ShellState, ctx: &mut ViewContext<'_>) -> Card {
    let (width, height) = ctx.logical_size;
    // Nothing to show once answered, while the card leaves.
    let body = state
        .display_trial
        .as_ref()
        .map(|trial| dialog(trial.since, state, ctx).input_opaque());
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
            Key::Escape => Some(ShellMessage::Trial(TrialMsg::Revert)),
            Key::Enter => Some(ShellMessage::Trial(TrialMsg::Keep)),
            _ => None,
        }),
    }
}

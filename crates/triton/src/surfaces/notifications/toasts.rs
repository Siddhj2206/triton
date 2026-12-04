//! The toast surface: newest on top, top right, the rest behind a count.

use triton_design::material::{Material, ShadowToken};
use triton_design::metric;
use triton_engine::{
    Edges, Element, NodeKey, SubtreeTransform, SurfaceAnchor, SurfaceKeyboard, SurfaceLayer,
    SurfaceSize, SurfaceSpec, ViewContext, col, measure_tree,
};
use triton_kit::MaterialExt;
use triton_kit::overflow_pill;

use super::card::{self, NotifyMsg, Place};
use crate::presence;
use crate::shell::ShellMessage;
use crate::state::{ShellState, SurfaceRole};

/// Room left of the cards for their shadow.
const GUTTER: f32 = 48.0;

/// Wide enough for a card and its shadow, as tall as the output. Only the
/// cards take the pointer.
pub fn surface_spec(output: &str, height: u32, keyboard: bool) -> SurfaceSpec {
    SurfaceSpec {
        namespace: SurfaceRole::Toasts.namespace().to_owned(),
        layer: SurfaceLayer::Overlay,
        anchor: SurfaceAnchor::TOP | SurfaceAnchor::RIGHT,
        // Taken only on a click, and only when something can be typed into.
        keyboard: if keyboard {
            SurfaceKeyboard::OnDemand
        } else {
            SurfaceKeyboard::None
        },
        exclusive_zone: 0,
        sizing: SurfaceSize::StableExtent {
            width: (metric::toast::WIDTH + metric::bar::SIDE + GUTTER) as u32,
            height,
        },
        shaped_input: true,
        output: Some(output.to_owned()),
        ..SurfaceSpec::default()
    }
}

/// `top` is the space left for the bar.
pub fn view(state: &ShellState, top: f32, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let place = Place {
        width: metric::toast::WIDTH,
        row: false,
        selected: false,
    };
    let mut stack = col()
        .id(NodeKey::named("toasts"))
        .w_full()
        .h_full()
        .items_end()
        .gap(metric::toast::GAP_STACK)
        .p(Edges::new(top, metric::bar::SIDE, 0.0, 0.0));
    // Where the next card is laid out, so the ones below a card that comes
    // or goes spring to their new place.
    let mut y = 0.0;
    for entry in state.inbox.toasts() {
        let Some((progress, leaving)) = entry.on_screen(ctx.now) else {
            continue;
        };
        let opacity = progress.clamp(0.0, 1.0);
        // Slides in from the edge; leaves by fading.
        let slide = if leaving || state.prefs.reduce_motion {
            0.0
        } else {
            (1.0 - progress) * metric::toast::SLIDE
        };
        let id = entry.note.id;
        let card = card::card(entry, place, state, ctx);
        let (_, height) = measure_tree(&card, (Some(place.width), None), ctx.text);
        let shift = presence::reflow(ctx, card::card_key(id).child("y"), y);
        y += height + metric::toast::GAP_STACK;
        let card = card
            .on_hover(move |on| ShellMessage::Notify(NotifyMsg::Hold(id, on)))
            .transform(SubtreeTransform {
                translate_x: slide,
                translate_y: shift,
                opacity,
                ..SubtreeTransform::IDENTITY
            });
        stack = stack.child(if leaving {
            card.input_transparent()
        } else {
            card
        });
    }
    let waiting = state.inbox.waiting();
    if waiting > 0 {
        // It floats like the cards do, so it is made of what they are.
        stack = stack.child(
            overflow_pill(NodeKey::named("toasts-more"), waiting, &state.theme, || {
                ShellMessage::Notify(NotifyMsg::OpenCenter)
            })
            .material(Material::Glass, &state.theme)
            .shadow(ShadowToken::FLOATING),
        );
    }
    stack
}

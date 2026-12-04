//! The Calendar & Weather page.

pub(crate) mod links;
pub(crate) mod weather;

use crate::settings::State;
use crate::settings::blocks::Elements;
use crate::state::ShellState;
use triton_engine::ViewContext;

/// What the centre panel's agenda and weather come from.
pub(super) fn body(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    vec![
        links::links(&settings.calendar, state, ctx),
        weather::section(&settings.weather, state, ctx),
    ]
}

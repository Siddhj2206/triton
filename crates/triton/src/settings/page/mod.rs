//! Each page of the window, one module apiece; `body` shows the one open.
//! A page with a draft of its own is a directory with `draft.rs` beside it.

pub(super) mod about;
pub(super) mod accessibility;
pub(super) mod appearance;
pub(super) mod apps;
pub(super) mod bar;
pub(super) mod bluetooth;
pub(super) mod calendar;
pub(super) mod date_time;
pub(super) mod displays;
pub(super) mod keyboard;
pub(super) mod network;
pub(super) mod notifications;
pub(super) mod pointer;
pub(super) mod power;
pub(super) mod printers;
pub(super) mod privacy;
pub(super) mod region;
pub(super) mod shortcuts;
pub(super) mod sound;
pub(super) mod system;
pub(crate) mod users;
pub(super) mod windows;

use crate::settings::blocks::Elements;
use crate::settings::{Page, State};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_engine::{Element, ViewContext};

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    match settings.page {
        Page::Network => network::body(settings, state, width, ctx),
        Page::Bluetooth => bluetooth::body(state, width, ctx),
        Page::Displays => displays::body(settings, state, width, ctx),
        Page::Sound => sound::body(settings, state, width, ctx),
        Page::Power => power::body(state, ctx),
        Page::Keyboard => keyboard::body(settings, state, width, ctx),
        Page::Pointer => pointer::body(state, width, ctx),
        Page::Printers => printers::body(state, ctx),
        Page::Shortcuts => shortcuts::body(settings, state, width, ctx),
        Page::Appearance => appearance::body(settings, state, width, ctx),
        Page::Bar => bar::body(state, ctx),
        Page::Calendar => calendar::body(settings, state, ctx),
        Page::Notifications => notifications::body(state, ctx),
        Page::Windows => windows::body(settings, state, width, ctx),
        Page::Apps => apps::body(settings, state, ctx),
        Page::Privacy => privacy::body(state, ctx),
        Page::Users => users::body(settings, state, ctx),
        Page::DateTime => date_time::body(settings, state, ctx),
        Page::Region => region::body(settings, state, ctx),
        Page::Accessibility => accessibility::body(state, ctx),
        Page::About => about::body(settings, state, ctx),
    }
}

/// Optional drill-in sub-page header replacing the top-level page heading.
pub(super) fn subpage_header(
    settings: &State,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    match settings.page {
        Page::Shortcuts => shortcuts::subpage_header(settings, state, ctx),
        Page::Windows => windows::subpage_header(settings, state, ctx),
        _ => None,
    }
}

/// Optional scroll-key suffix so drill-in sub-pages keep their own scroll state.
pub(super) fn scroll_suffix(settings: &State) -> &'static str {
    match settings.page {
        Page::Shortcuts => shortcuts::scroll_suffix(settings),
        Page::Windows => windows::scroll_suffix(settings),
        _ => "",
    }
}

/// Optional full-window modal overlay owned by the active page (short
/// destructive confirmations).
pub(super) fn modal(
    settings: &State,
    state: &ShellState,
    width: f32,
    height: f32,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    match settings.page {
        Page::Shortcuts => shortcuts::modal(settings, state, width, height, ctx),
        Page::Windows => windows::modal(settings, state, width, height, ctx),
        _ => None,
    }
}

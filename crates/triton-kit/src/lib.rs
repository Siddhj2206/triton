//! Core Triton Material 3 Futura widgets built 100% in safe Rust on [`triton_engine::ui`].
//!
//! Organized by component family:
//! - [`surface`]: [`panel`] & [`island`] (materials, top highlight, blur reporting,
//!   [`shadow_gutter`]), [`card`], [`scrim`], [`dialog`], [`divider`],
//!   [`empty_state`], [`list_group`] + [`list_row`], [`scroll_area`].
//! - [`button`]: [`button`], [`icon_button`], [`chip`], [`toggle_tile`],
//!   [`segmented`], [`power_menu`], and their spec structs.
//! - [`control`]: [`switch`], [`checkbox`], [`radio`], [`slider`] (`Animator`-driven).
//! - [`input`]: [`TextInputState`] + [`text_input`], [`search_field`]
//!   (mode-aware Wave disc), and [`password_field`] (masked dots, reveal
//!   toggle, submit disc, Caps Lock chip, [`trigger_password_shake`]).
//! - [`chrome`]: [`pill`], [`status_pill`], [`overflow_pill`], [`icon_disc`],
//!   [`wave_avatar`], [`badge`], [`keycap`], [`hint_strip`].
//! - [`progress`]: [`wavy_progress`], [`wavy_slider`], [`wavy_ring`], [`level_meter`].
//! - [`overlay`]: [`menu`], [`tooltip`], [`toast_card`], [`toast_is_hovered`].
//!
//! Depends only on `triton-design` and `triton-engine`: no D-Bus, tokio, or IPC.

#![forbid(unsafe_code)]

mod button;
mod chart;
mod chrome;
mod control;
mod input;
mod overlay;
mod picker;
mod progress;
mod surface;
mod theme;

pub use button::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, IconButton, PowerCellTone, PowerItem,
    SegmentedItem, SegmentedStyle, ToggleTile, button, chip, icon_button, power_menu, segmented,
    toggle_tile,
};
pub use chart::{area_chart, chart_card};
pub use chrome::{
    Badge, CapPart, KeyHint, KeycapStyle, PillStatus, badge, badged, hint_strip, icon_disc,
    icon_disc_styled, keycap, overflow_pill, pill, status_pill, wave_avatar, wave_avatar_image,
};
pub use control::{
    CheckState, SliderMode, SliderOptions, SliderSurface, checkbox, radio, slider, switch,
};
pub use input::{
    PASSWORD_SHAKE_AMPLITUDE, PasswordField, SearchField, SearchHeader, SearchMode, TextInput,
    TextInputAction, TextInputState, password_field, search_field, search_header, text_input,
    trigger_password_shake,
};
pub use overlay::{
    Menu, MenuEntry, MenuItem, ToastAction, ToastActionTone, ToastCard, ToastIdentity,
    ToastVariant, menu, toast_card, toast_is_hovered, tooltip,
};
pub use picker::{PickerRow, picker_disc, picker_inks, picker_row};
pub use progress::{MeterMode, Progress, level_meter, wavy_progress, wavy_ring, wavy_slider};
pub use surface::{
    Dialog, DividerStyle, ListFill, Orientation, ScrollAreaOptions, card, concentric_inner, dialog,
    divider, empty_state, island, list_group, list_row, list_row_text, panel, scrim, scroll_area,
    shadow_gutter,
};
pub use theme::{MaterialExt, StateLayerExt, Theme};

use triton_engine::ui::NodeKey;

/// The key a spec's `Default` carries. A widget built with it would share its
/// hover, press, focus and animation channels with every other widget that
/// forgot its key, so building one is a bug, caught in debug builds and tests.
fn unkeyed() -> NodeKey {
    NodeKey::named("triton-kit: unkeyed")
}

fn require_key(key: NodeKey, widget: &str) {
    debug_assert!(key != unkeyed(), "{widget} built without a key");
}

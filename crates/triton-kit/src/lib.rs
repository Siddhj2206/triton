//! Core Triton Material 3 Futura widgets built 100% in safe Rust on [`triton_engine::ui`].
//!
//! Organized by component family:
//! - [`surface`]: [`panel`] & [`island`] (materials, top highlight, blur reporting,
//!   [`shadow_gutter`]), [`card`], [`scrim`], [`dialog_card`], [`divider`],
//!   [`empty_state`], [`list_group`] + [`list_row`], [`scroll_area`].
//! - [`button`]: [`button`], [`icon_button`], [`chip`], [`toggle_tile`],
//!   [`segmented`], and their spec structs.
//! - [`power_menu`]: the power menu's expanding, holdable cells.
//! - [`control`]: [`switch`], [`slider`] (`Animator`-driven).
//! - [`input`]: [`TextInputState`] + [`text_input`], [`search_field`]
//!   (mode-aware Wave disc), and [`password_field`] (masked dots, reveal
//!   toggle, submit disc, Caps Lock chip, [`trigger_password_shake`]).
//! - [`chrome`]: [`workspace_pill`], [`status_pill`], [`overflow_pill`],
//!   [`wave_avatar`], [`badge`], [`keycap`], [`hint_strip`].
//! - [`progress`]: [`wavy_progress`], [`wavy_slider`], [`wavy_ring`], [`level_meter`].
//! - [`overlay`]: the concentric [`menu`].
//! - [`table`]: dense [`table_header`] + [`table_row`].
//! - [`toast`]: the notification [`toast_card`].
//!
//! Depends only on `triton-design` and `triton-engine`: no D-Bus, tokio, or IPC.

#![forbid(unsafe_code)]

mod button;
mod chart;
mod chrome;
mod control;
mod input;
pub mod metric;
mod overlay;
mod picker;
mod power_menu;
mod progress;
mod surface;
mod table;
mod theme;
mod toast;
mod window;

pub use button::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, IconButton, SegmentedItem, SegmentedStyle,
    ToggleTile, button, chip, chip_strip, icon_button, segmented, segmented_animated, toggle_tile,
};
pub use chart::{area_chart, chart_card};
pub use chrome::{
    Badge, CapPart, KeyHint, KeycapStyle, PillStatus, TagSize, badge, badged, hint_strip, keycap,
    overflow_pill, status_pill, tag, wave_avatar, wave_avatar_image, workspace_pill,
};
pub use control::{SliderMode, SliderOptions, SliderSurface, slider, switch};
pub use input::{
    CapsHint, PASSWORD_SHAKE_AMPLITUDE, PasswordField, PasswordStatus, PasswordStyle, SearchField,
    SearchHeader, SearchMode, TextInput, TextInputAction, TextInputState, caps_lock_chip,
    password_field, search_field, search_header, text_input, trigger_password_shake,
};
pub use overlay::{Menu, MenuEntry, MenuItem, menu, menu_rows};
pub use picker::{PickerRow, picker_disc, picker_row};
pub use power_menu::{PowerCellTone, PowerItem, power_menu};
pub use progress::{MeterMode, Progress, level_meter, wavy_progress, wavy_ring, wavy_slider};
pub use surface::{
    ConfirmDialog, DialogCard, DividerStyle, ListFill, Orientation, ReflowStack, ScrollAreaOptions,
    ScrollExtent, SectionStyle, card, confirm_dialog, dialog_card, divider, empty_state, island,
    list_group, list_row, list_row_text, loading_state, modal_overlay, panel, row_inks, scrim,
    scroll_area, section, section_header, shadow_gutter,
};
pub use table::{SortDir, TableColumn, TableDensity, table_header, table_row};
pub use theme::{MaterialExt, MotionExt, StateLayerExt, Theme};
pub use toast::{ToastCard, ToastIdentity, ToastVariant, toast_card};
pub use window::{NavItem, WindowSidebar, nav_item, page_heading, window_sidebar};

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

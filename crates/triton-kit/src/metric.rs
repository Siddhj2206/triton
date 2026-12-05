//! Per-component metrics of the kit's controls, in logical px unless the name
//! says otherwise (`_MS` milliseconds, `_ALPHA`/ratios unitless).
//!
//! These live with the widgets that read them, so tuning a control's pixels
//! rebuilds the kit and the shell, not the engine or the design crate. The
//! shell's own surfaces add theirs in `triton::metric`, which re-exports these.

pub mod badge {
    pub const COUNT: f32 = 16.0;
    pub const COUNT_OUT: f32 = 2.0;
    pub const COUNT_RISE: f32 = 4.0;
    pub const DOT: f32 = 10.0;
    pub const DOT_INSET: f32 = 2.0;
    pub const PAD: f32 = 4.0;
    pub const RING: f32 = 1.5;
}

pub mod bar {
    pub const CHIP_TEXT_MAX: f32 = 120.0;
    pub const CLOCK_GAP: f32 = 8.0;
    pub const CLOCK_PAD: f32 = 10.0;
    pub const CRITICAL_BATTERY: f32 = 5.0;
    pub const DIVIDER: f32 = 16.0;
    pub const DOCKED_END: f32 = 4.0;
    pub const DOCKED_START: f32 = 6.0;
    pub const GAP: f32 = 2.0;
    pub const ISLAND_GAP: f32 = 6.0;
    pub const ITEM: f32 = 28.0;
    pub const LOW_BATTERY: f32 = 20.0;
    pub const PAD: f32 = 4.0;
    pub const SIDE: f32 = 8.0;
    pub const STATUS_GAP: f32 = 8.0;
    pub const STATUS_PAD: f32 = 10.0;
    pub const TITLE_FADE: f32 = 16.0;
    pub const TITLE_GAP: f32 = 6.0;
    pub const TITLE_MAX: f32 = 200.0;
    pub const TITLE_PAD: f32 = 8.0;
    pub const TOP: f32 = 6.0;
    pub const WORKSPACE: f32 = 24.0;
    pub const WORKSPACE_ACTIVE: f32 = 36.0;
    pub const WORKSPACE_NAME_MAX: f32 = 140.0;
}

pub mod button {
    pub const GAP: f32 = 6.0;
    pub const PAD_L: f32 = 18.0;
    pub const PAD_M: f32 = 14.0;
    pub const PAD_S: f32 = 12.0;
    pub const PAD_TEXT: f32 = 10.0;
    pub const PAD_XL: f32 = 22.0;
    pub const PRESS_RADIUS: f32 = 8.0;
    pub const TOGGLED_RATIO: f32 = 0.3;
}

pub mod card {
    pub const PAD: f32 = 14.0;
    pub const RADIUS: f32 = 20.0;
}

pub mod chart {
    pub const FILL: f32 = 0.18;
    pub const FILL_UNDER: f32 = 0.07;
    pub const STROKE: f32 = 1.5;
    pub const TINT: f32 = 0.08;
}

pub mod chip {
    pub const DISMISS: f32 = 20.0;
    pub const GAP: f32 = 6.0;
    pub const HEIGHT: f32 = 28.0;
    pub const PAD: f32 = 10.0;
    pub const RADIUS: f32 = 8.0;
    pub const TAG_PAD: f32 = 14.0;
}

pub mod dialog {
    pub const ACTIONS_GAP: f32 = 8.0;
    pub const DISC: f32 = 40.0;
    pub const GAP: f32 = 12.0;
    pub const HEADER_GAP: f32 = 12.0;
    pub const PAD: f32 = 20.0;
    pub const WIDTH: f32 = 360.0;
}

pub mod empty {
    pub const GAP: f32 = 8.0;
    pub const ICON: f32 = 24.0;
    pub const MIN_HEIGHT: f32 = 64.0;
}

pub mod field {
    pub const BUSY_RING: f32 = 24.0;
    pub const BUSY_SHARE: f32 = 0.7;
    pub const BUSY_STROKE: f32 = 3.0;
    pub const BUSY_TEXT: f32 = 0.6;
    pub const BUSY_TURNS: f32 = 0.8;
    pub const CARET: f32 = 2.0;
    pub const CARET_HEIGHT: f32 = 18.0;
    pub const DOT: f32 = 7.0;
    pub const DOT_GAP: f32 = 5.0;
    pub const GAP: f32 = 8.0;
    pub const HEIGHT: f32 = 32.0;
    pub const INSET: f32 = 14.0;
    pub const INSET_DISC: f32 = 6.0;
    pub const PAD: f32 = 12.0;
    pub const RING: f32 = 2.0;
    pub const SEARCH_END: f32 = 10.0;
    pub const SUPPORT_GAP: f32 = 6.0;
}

pub mod hints {
    pub const BOTTOM: f32 = 48.0;
    pub const CAP: f32 = 20.0;
    pub const CAP_GAP: f32 = 3.0;
    pub const CAP_PAD: f32 = 5.0;
    pub const CAP_RADIUS: f32 = 6.0;
    pub const GAP: f32 = 14.0;
    pub const GLYPH: f32 = 14.0;
    pub const HEIGHT: f32 = 32.0;
    pub const LABEL_GAP: f32 = 6.0;
    pub const OFFSET: f32 = 12.0;
    pub const PAD_LEFT: f32 = 6.0;
    pub const PAD_RIGHT: f32 = 12.0;
}

pub mod ink {
    pub const FIELD_OUTLINE: f32 = 0.55;
    pub const KEYCAP_OUTLINE: f32 = 0.35;
    pub const PLACEHOLDER: f32 = 0.72;
    pub const SCRIM: f32 = 0.45;
    pub const SECONDARY: f32 = 0.8;
}

pub mod keycap {
    pub const PAD: f32 = 5.0;
    pub const RADIUS: f32 = 6.0;
    pub const SIZE: f32 = 20.0;
    pub const SIZE_RAISED: f32 = 24.0;
    pub const UNDERSIDE: f32 = 2.0;
}

pub mod list {
    pub const GAP: f32 = 10.0;
    pub const GROUP_GAP: f32 = 2.0;
    pub const PAD_X: f32 = 12.0;
    pub const PAD_Y: f32 = 6.0;
    pub const TEXT_GAP: f32 = 1.0;
}

pub mod menu {
    pub const GAP: f32 = 10.0;
    pub const HOVER_ALPHA: f32 = 0.16;
    pub const PAD: f32 = 4.0;
    pub const PRESS_ALPHA: f32 = 0.24;
    pub const RADIUS: f32 = 20.0;
    pub const ROW: f32 = 32.0;
    pub const ROW_PAD: f32 = 10.0;
    pub const SEPARATOR_X: f32 = 8.0;
    pub const SEPARATOR_Y: f32 = 4.0;
    pub const SUBMENU_GAP: f32 = 8.0;
    pub const WIDTH: f32 = 220.0;
}

pub mod overflow {
    pub const PAD: f32 = 10.0;
}

pub mod picker {
    pub const DISC: f32 = 36.0;
    pub const GAP: f32 = 10.0;
    pub const PAD: f32 = 8.0;
    pub const PAD_END: f32 = 12.0;
    pub const RADIUS: f32 = 16.0;
    pub const ROW: f32 = 48.0;
}

pub mod power {
    pub const CELL: f32 = 104.0;
    pub const CONTENT_GAP: f32 = 10.0;
    pub const DIM_MS: f32 = 200.0;
    pub const EXPANDED: f32 = 232.0;
    pub const GAP: f32 = 5.0;
    pub const HINT_GAP: f32 = 14.0;
    pub const HOLD_ALPHA: f32 = 0.15;
    pub const ICON: f32 = 32.0;
    pub const ICON_FOCUSED: f32 = 40.0;
    pub const INNER: f32 = 12.0;
    pub const NOTE_HEIGHT: f32 = 36.0;
    pub const NOTE_MAX: f32 = 460.0;
    pub const NOTE_PAD: f32 = 14.0;
    pub const PARTS_MS: f32 = 240.0;
    pub const RING: f32 = 112.0;
    pub const RING_STROKE: f32 = 6.0;
    pub const SCRIM_ALPHA: f32 = 0.6;
    pub const SCRIM_BLUE: f32 = 0.1176;
    pub const SCRIM_GREEN: f32 = 0.0392;
    pub const SCRIM_RED: f32 = 0.0;
    pub const SECTION: f32 = 28.0;
    pub const TEXT_GAP: f32 = 8.0;
    pub const TITLE_GAP: f32 = 2.0;
}

pub mod scrollbar {
    pub const INSET: f32 = 6.0;
    pub const MARGIN: f32 = 3.0;
    pub const THUMB_ACTIVE: f32 = 0.75;
    pub const THUMB_MIN: f32 = 32.0;
    pub const THUMB_REST: f32 = 0.5;
    pub const WIDTH: f32 = 4.0;
    pub const WIDTH_ACTIVE: f32 = 8.0;
}

pub mod search {
    pub const CLEAR: f32 = 24.0;
    pub const DISC: f32 = 32.0;
    pub const HEIGHT: f32 = 44.0;
}

pub mod section {
    pub const GAP: f32 = 8.0;
    pub const HEIGHT: f32 = 28.0;
    pub const PAD: f32 = 8.0;
}

pub mod segmented {
    pub const DENSE_FROM: f32 = 6.0;
    pub const GAP: f32 = 3.0;
    pub const HEIGHT: f32 = 32.0;
    pub const HEIGHT_LARGE: f32 = 36.0;
    pub const PAD: f32 = 14.0;
    pub const PAD_DENSE: f32 = 6.0;
}

pub mod selection {
    pub const RING: f32 = 2.0;
}

pub mod shake {
    pub const AMPLITUDE: f32 = 8.0;
    pub const MS: f32 = 300.0;
}

pub mod slider {
    pub const DOT: f32 = 4.0;
    pub const GAP: f32 = 4.0;
    pub const HANDLE_RADIUS: f32 = 2.0;
    pub const INNER_RADIUS: f32 = 2.0;
}

pub mod switch {
    pub const BORDER: f32 = 2.0;
    pub const MARK: f32 = 12.0;
    pub const THUMB_OFF: f32 = 10.0;
    pub const THUMB_ON: f32 = 16.0;
}

pub mod table {
    pub const ARROW: f32 = 10.5;
    pub const ARROW_GAP: f32 = 2.0;
    pub const CELL_PAD: f32 = 8.0;
    pub const HEADER: f32 = 40.0;
    pub const ROW: f32 = 30.0;
    pub const ROW_COMPACT: f32 = 26.0;
}

pub mod tag {
    pub const GAP: f32 = 6.0;
    pub const M: f32 = 28.0;
    pub const M_PAD: f32 = 10.0;
    pub const S: f32 = 18.0;
    pub const S_PAD: f32 = 6.0;
}

pub mod tile {
    pub const DRILL: f32 = 32.0;
    pub const GAP: f32 = 8.0;
    pub const HEIGHT: f32 = 52.0;
    pub const ON_RADIUS: f32 = 16.0;
    pub const PAD: f32 = 12.0;
    pub const PAD_END: f32 = 4.0;
}

pub mod toast {
    pub const CRITICAL_ALPHA: f32 = 0.78;
    pub const DISMISS: f32 = 20.0;
    pub const GAP: f32 = 10.0;
    pub const GAP_ACTIONS: f32 = 8.0;
    pub const GAP_STACK: f32 = 8.0;
    pub const HEADER_GAP: f32 = 8.0;
    pub const IDENTITY: f32 = 36.0;
    pub const LINE: f32 = 16.0;
    pub const PAD: f32 = 12.0;
    pub const PROGRESS_STROKE: f32 = 4.0;
    pub const RADIUS: f32 = 20.0;
    pub const READOUT: f32 = 44.0;
    pub const READOUT_GAP: f32 = 10.0;
    pub const ROW_RADIUS: f32 = 16.0;
    pub const ROW_TAIL: f32 = 6.0;
    pub const SLIDE: f32 = 48.0;
    pub const TAIL: f32 = 8.0;
    pub const WIDTH: f32 = 340.0;
}

pub mod window_sidebar {
    pub const NAV: f32 = 32.0;
    pub const PAD: f32 = 14.0;
    pub const ROW_GAP: f32 = 10.0;
    pub const ROW_PAD: f32 = 12.0;
}

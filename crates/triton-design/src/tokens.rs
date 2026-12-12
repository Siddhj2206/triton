//! The design language's values: the two color schemes, state layers, shape,
//! spacing, sizes, the type scale, materials, swatches, elevation and springs.
//!
//! Plain constants, edited here. The public types re-export them under
//! friendlier names (`Scheme::DARK`, `RADII`, `Spring::SPATIAL`, ...).

use crate::color::{Color, Scheme, StateLayer};
use crate::material::{MaterialSpec, ShadowToken};
use crate::motion::Spring;
use crate::shape::{Radii, Size};
use crate::typography::{Family, TypeStyle, Weight};

pub(crate) const DARK: Scheme = Scheme {
    error: Color::from_rgb8(255, 180, 171),
    error_container: Color::from_rgb8(147, 0, 10),
    on_error: Color::from_rgb8(105, 0, 5),
    on_error_container: Color::from_rgb8(255, 218, 214),
    on_primary: Color::from_rgb8(0, 45, 110),
    on_primary_container: Color::from_rgb8(217, 226, 255),
    on_secondary: Color::from_rgb8(41, 48, 65),
    on_secondary_container: Color::from_rgb8(219, 226, 249),
    on_surface: Color::from_rgb8(226, 226, 233),
    on_surface_variant: Color::from_rgb8(196, 198, 208),
    on_tertiary: Color::from_rgb8(90, 27, 0),
    on_tertiary_container: Color::from_rgb8(255, 219, 206),
    outline: Color::from_rgb8(142, 144, 153),
    outline_variant: Color::from_rgb8(68, 71, 79),
    primary: Color::from_rgb8(176, 198, 255),
    primary_container: Color::from_rgb8(0, 66, 155),
    secondary: Color::from_rgb8(191, 198, 220),
    secondary_container: Color::from_rgb8(63, 71, 89),
    signal_info: Color::from_rgb8(111, 224, 245),
    signal_warn: Color::from_rgb8(255, 200, 87),
    surface: Color::from_rgb8(17, 19, 24),
    surface_container: Color::from_rgb8(29, 32, 36),
    surface_container_high: Color::from_rgb8(40, 42, 47),
    surface_container_highest: Color::from_rgb8(51, 53, 58),
    surface_container_low: Color::from_rgb8(25, 28, 32),
    surface_container_lowest: Color::from_rgb8(12, 14, 19),
    tertiary: Color::from_rgb8(255, 181, 155),
    tertiary_container: Color::from_rgb8(124, 49, 20),
};

pub(crate) const LIGHT: Scheme = Scheme {
    error: Color::from_rgb8(186, 26, 26),
    error_container: Color::from_rgb8(255, 218, 214),
    on_error: Color::from_rgb8(255, 255, 255),
    on_error_container: Color::from_rgb8(65, 0, 2),
    on_primary: Color::from_rgb8(255, 255, 255),
    on_primary_container: Color::from_rgb8(0, 25, 69),
    on_secondary: Color::from_rgb8(255, 255, 255),
    on_secondary_container: Color::from_rgb8(19, 28, 43),
    on_surface: Color::from_rgb8(25, 27, 32),
    on_surface_variant: Color::from_rgb8(68, 71, 79),
    on_tertiary: Color::from_rgb8(255, 255, 255),
    on_tertiary_container: Color::from_rgb8(56, 13, 0),
    outline: Color::from_rgb8(116, 119, 127),
    outline_variant: Color::from_rgb8(196, 198, 208),
    primary: Color::from_rgb8(47, 90, 192),
    primary_container: Color::from_rgb8(217, 226, 255),
    secondary: Color::from_rgb8(86, 94, 113),
    secondary_container: Color::from_rgb8(219, 226, 249),
    signal_info: Color::from_rgb8(111, 224, 245),
    signal_warn: Color::from_rgb8(255, 200, 87),
    surface: Color::from_rgb8(249, 249, 255),
    surface_container: Color::from_rgb8(237, 237, 244),
    surface_container_high: Color::from_rgb8(231, 232, 238),
    surface_container_highest: Color::from_rgb8(226, 226, 233),
    surface_container_low: Color::from_rgb8(243, 243, 250),
    surface_container_lowest: Color::from_rgb8(255, 255, 255),
    tertiary: Color::from_rgb8(140, 74, 43),
    tertiary_container: Color::from_rgb8(255, 219, 206),
};

pub(crate) const STATE_LAYER: StateLayer = StateLayer {
    hover: 0.08,
    focus: 0.1,
    press: 0.1,
    drag: 0.16,
    disabled_content: 0.38,
    disabled_container: 0.12,
};

pub(crate) const CORNER_SMOOTHING: f32 = 0.6;
pub(crate) const RADII: Radii = Radii {
    tiled: 0.0,
    xs: 8.0,
    sm: 12.0,
    md: 16.0,
    lg: 20.0,
    xl: 28.0,
    full: 9999.0,
    floating_window: 28.0,
    panel: 24.0,
    list_outer: 16.0,
    list_inner: 4.0,
    connected_end: 16.0,
    connected_inner: 4.0,
};

pub(crate) const WAVE_LOBES: u32 = 9;

pub(crate) const SPACE: [f32; 10] = [4.0, 8.0, 12.0, 16.0, 20.0, 24.0, 32.0, 40.0, 48.0, 56.0];

pub(crate) const SIZE: Size = Size {
    control_s: 28.0,
    control_m: 32.0,
    control_l: 36.0,
    control_xl: 44.0,
    hit_min: 28.0,
    icon_s: 14.0,
    icon_m: 16.0,
    icon_l: 18.0,
    icon_xl: 24.0,
    bar_height: 36.0,
    switch: (40.0, 22.0),
    slider_track: 10.0,
    slider_handle: (4.0, 28.0),
    search_field: 44.0,
    list_row_min: 48.0,
};

pub(crate) const TYPE_BODY_L: TypeStyle = TypeStyle {
    size: 14.0,
    line_height: 20.0,
    weight: Weight::Normal,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_BODY_M: TypeStyle = TypeStyle {
    size: 13.0,
    line_height: 18.0,
    weight: Weight::Normal,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_BODY_S: TypeStyle = TypeStyle {
    size: 12.0,
    line_height: 16.0,
    weight: Weight::Normal,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_CAPTION: TypeStyle = TypeStyle {
    size: 11.0,
    line_height: 15.0,
    weight: Weight::Semibold,
    family: Family::Ui,
    tracking: 0.015,
    uppercase: false,
};
pub(crate) const TYPE_CLOCK: TypeStyle = TypeStyle {
    size: 14.0,
    line_height: 20.0,
    weight: Weight::Emphatic,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_CLOCK_DATE: TypeStyle = TypeStyle {
    size: 14.0,
    line_height: 20.0,
    weight: Weight::Medium,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_DISPLAY: TypeStyle = TypeStyle {
    size: 36.0,
    line_height: 44.0,
    weight: Weight::Semibold,
    family: Family::Display,
    tracking: -0.025,
    uppercase: false,
};
pub(crate) const TYPE_HEADLINE_L: TypeStyle = TypeStyle {
    size: 28.0,
    line_height: 32.0,
    weight: Weight::Semibold,
    family: Family::Display,
    tracking: -0.02,
    uppercase: false,
};
pub(crate) const TYPE_HEADLINE_M: TypeStyle = TypeStyle {
    size: 22.0,
    line_height: 26.0,
    weight: Weight::Semibold,
    family: Family::Display,
    tracking: -0.015,
    uppercase: false,
};
pub(crate) const TYPE_KEYCAP: TypeStyle = TypeStyle {
    size: 11.0,
    line_height: 15.0,
    weight: Weight::Semibold,
    family: Family::Mono,
    tracking: 0.01,
    uppercase: false,
};
pub(crate) const TYPE_LABEL_L: TypeStyle = TypeStyle {
    size: 13.0,
    line_height: 18.0,
    weight: Weight::Semibold,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_LABEL_M: TypeStyle = TypeStyle {
    size: 13.0,
    line_height: 18.0,
    weight: Weight::Medium,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_LABEL_S: TypeStyle = TypeStyle {
    size: 12.0,
    line_height: 16.0,
    weight: Weight::Semibold,
    family: Family::Ui,
    tracking: 0.14,
    uppercase: true,
};
pub(crate) const TYPE_LABEL_XS: TypeStyle = TypeStyle {
    size: 12.0,
    line_height: 16.0,
    weight: Weight::Medium,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_MONO: TypeStyle = TypeStyle {
    size: 12.0,
    line_height: 16.0,
    weight: Weight::Normal,
    family: Family::Mono,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_NUMERAL: TypeStyle = TypeStyle {
    size: 18.0,
    line_height: 22.0,
    weight: Weight::Semibold,
    family: Family::Display,
    tracking: -0.01,
    uppercase: false,
};
pub(crate) const TYPE_SESSION_DATE: TypeStyle = TypeStyle {
    size: 20.0,
    line_height: 24.0,
    weight: Weight::Medium,
    family: Family::Ui,
    tracking: -0.01,
    uppercase: false,
};
pub(crate) const TYPE_SESSION_NAME: TypeStyle = TypeStyle {
    size: 22.0,
    line_height: 26.0,
    weight: Weight::Medium,
    family: Family::Ui,
    tracking: -0.015,
    uppercase: false,
};
pub(crate) const TYPE_TEMPERATURE: TypeStyle = TypeStyle {
    size: 56.0,
    line_height: 56.0,
    weight: Weight::Semibold,
    family: Family::Display,
    tracking: -0.03,
    uppercase: false,
};
pub(crate) const TYPE_TITLE_L: TypeStyle = TypeStyle {
    size: 15.0,
    line_height: 20.0,
    weight: Weight::Semibold,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_TITLE_M: TypeStyle = TypeStyle {
    size: 14.0,
    line_height: 20.0,
    weight: Weight::Semibold,
    family: Family::Ui,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_WORKSPACE: TypeStyle = TypeStyle {
    size: 13.0,
    line_height: 16.0,
    weight: Weight::Semibold,
    family: Family::Display,
    tracking: 0.0,
    uppercase: false,
};
pub(crate) const TYPE_ALL: &[TypeStyle] = &[
    TYPE_BODY_L,
    TYPE_BODY_M,
    TYPE_BODY_S,
    TYPE_CAPTION,
    TYPE_CLOCK,
    TYPE_CLOCK_DATE,
    TYPE_DISPLAY,
    TYPE_HEADLINE_L,
    TYPE_HEADLINE_M,
    TYPE_KEYCAP,
    TYPE_LABEL_L,
    TYPE_LABEL_M,
    TYPE_LABEL_S,
    TYPE_LABEL_XS,
    TYPE_MONO,
    TYPE_NUMERAL,
    TYPE_SESSION_DATE,
    TYPE_SESSION_NAME,
    TYPE_TEMPERATURE,
    TYPE_TITLE_L,
    TYPE_TITLE_M,
    TYPE_WORKSPACE,
];

pub(crate) const MICA_DARK: MaterialSpec = MaterialSpec {
    alpha: 0.72,
    blur: 48.0,
    saturate: 1.4,
    brightness: 0.8,
    xray: Some(true),
};
pub(crate) const GLASS_DARK: MaterialSpec = MaterialSpec {
    alpha: 0.7,
    blur: 32.0,
    saturate: 1.5,
    brightness: 0.85,
    xray: Some(false),
};
pub(crate) const THICK_DARK: MaterialSpec = MaterialSpec {
    alpha: 0.9,
    blur: 40.0,
    saturate: 1.4,
    brightness: 0.8,
    xray: Some(false),
};
pub(crate) const MICA_LIGHT: MaterialSpec = MaterialSpec {
    alpha: 0.78,
    blur: 48.0,
    saturate: 1.2,
    brightness: 1.05,
    xray: Some(true),
};
pub(crate) const GLASS_LIGHT: MaterialSpec = MaterialSpec {
    alpha: 0.82,
    blur: 32.0,
    saturate: 1.3,
    brightness: 1.05,
    xray: Some(false),
};
pub(crate) const THICK_LIGHT: MaterialSpec = MaterialSpec {
    alpha: 0.9,
    blur: 40.0,
    saturate: 1.2,
    brightness: 1.05,
    xray: Some(false),
};
pub(crate) const HIGHLIGHT_DARK: Color = Color::from_rgba8(255, 255, 255, 0.14);
pub(crate) const HIGHLIGHT_LIGHT: Color = Color::from_rgba8(255, 255, 255, 0.55);
pub(crate) const BORDER_DARK: Color = Color::from_rgba8(255, 255, 255, 0.08);
pub(crate) const BORDER_LIGHT: Color = Color::from_rgba8(0, 0, 0, 0.08);
pub(crate) const VEIL_DARK: Color = Color::from_rgba8(255, 255, 255, 0.1);
pub(crate) const VEIL_HI_DARK: Color = Color::from_rgba8(255, 255, 255, 0.16);
pub(crate) const VEIL_LIGHT: Color = Color::from_rgba8(25, 28, 32, 0.06);
pub(crate) const VEIL_HI_LIGHT: Color = Color::from_rgba8(25, 28, 32, 0.1);
pub(crate) const MICA_ADAPTIVE_DARK: f32 = 0.08;
pub(crate) const MICA_ADAPTIVE_LIGHT: f32 = 0.06;

pub mod swatch {
    use crate::color::Color;
    pub const INK_ON_BRIGHT: Color = Color::from_rgba8(0, 0, 0, 0.85);
    pub const INK_ON_DARK: Color = Color::from_rgba8(255, 255, 255, 0.95);
    pub const LOCK_HAIRLINE: Color = Color::from_rgba8(255, 255, 255, 0.28);
    pub const LOCK_INK: Color = Color::from_rgba8(244, 245, 250, 1.0);
    pub const LOCK_NIGHT: Color = Color::from_rgba8(0, 6, 20, 1.0);
    pub const WEATHER_COLD: Color = Color::from_rgba8(157, 180, 248, 1.0);
    pub const WEATHER_WARM: Color = Color::from_rgba8(255, 213, 138, 1.0);
}

pub(crate) const SHADOW_FLOATING: ShadowToken = ShadowToken {
    offset_x: 0.0,
    offset_y: 16.0,
    blur: 40.0,
    spread: 0.0,
    color: Color::from_rgba8(0, 0, 0, 0.45),
};
pub(crate) const SHADOW_FLOATING_LARGE: ShadowToken = ShadowToken {
    offset_x: 0.0,
    offset_y: 30.0,
    blur: 80.0,
    spread: 0.0,
    color: Color::from_rgba8(0, 0, 0, 0.55),
};
pub(crate) const SHADOW_RAISED: ShadowToken = ShadowToken {
    offset_x: 0.0,
    offset_y: 2.0,
    blur: 6.0,
    spread: 0.0,
    color: Color::from_rgba8(0, 0, 0, 0.5),
};

pub(crate) const SPRING_SPATIAL_FAST: Spring = Spring {
    stiffness: 2400.0,
    damping_ratio: 1.0,
};
pub(crate) const SPRING_SPATIAL_DEFAULT: Spring = Spring {
    stiffness: 1800.0,
    damping_ratio: 1.0,
};
pub(crate) const SPRING_SPATIAL_SLOW: Spring = Spring {
    stiffness: 900.0,
    damping_ratio: 1.0,
};
/// Tactile/momentum spring with subtle overshoot (M3 Expressive + Apple flick):
/// for switches, gliding active pills, drawers, and direct gesture releases.
/// Never for color/opacity or plain panel fades.
pub(crate) const SPRING_SPATIAL_EXPRESSIVE_FAST: Spring = Spring {
    stiffness: 2200.0,
    damping_ratio: 0.85,
};
pub(crate) const SPRING_SPATIAL_EXPRESSIVE: Spring = Spring {
    stiffness: 1400.0,
    damping_ratio: 0.82,
};
pub(crate) const SPRING_EFFECTS_FAST: Spring = Spring {
    stiffness: 3800.0,
    damping_ratio: 1.0,
};
pub(crate) const SPRING_EFFECTS_DEFAULT: Spring = Spring {
    stiffness: 2400.0,
    damping_ratio: 1.0,
};
pub(crate) const SPRING_EFFECTS_SLOW: Spring = Spring {
    stiffness: 1200.0,
    damping_ratio: 1.0,
};

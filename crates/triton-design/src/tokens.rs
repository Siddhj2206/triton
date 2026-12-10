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
pub(crate) const WAVE_PATH: &str = "M50.00,9.80 L51.40,9.98 L52.76,10.51 L54.06,11.33 L55.29,12.38 L56.42,13.56 L57.49,14.78 L58.50,15.92 L59.48,16.92 L60.49,17.71 L61.56,18.24 L62.72,18.52 L64.00,18.56 L65.40,18.44 L66.91,18.20 L68.50,17.96 L70.13,17.78 L71.74,17.77 L73.27,17.97 L74.65,18.45 L75.84,19.21 L76.79,20.24 L77.50,21.52 L77.97,22.99 L78.23,24.58 L78.34,26.22 L78.38,27.83 L78.41,29.36 L78.53,30.76 L78.80,32.01 L79.27,33.10 L79.98,34.06 L80.93,34.92 L82.08,35.72 L83.39,36.51 L84.77,37.35 L86.13,38.26 L87.37,39.28 L88.41,40.42 L89.17,41.67 L89.59,43.02 L89.65,44.43 L89.37,45.86 L88.79,47.29 L87.97,48.67 L87.00,50.00 L85.99,51.26 L85.03,52.45 L84.22,53.60 L83.63,54.73 L83.29,55.87 L83.21,57.06 L83.39,58.32 L83.76,59.68 L84.25,61.13 L84.77,62.65 L85.22,64.23 L85.52,65.81 L85.58,67.35 L85.36,68.80 L84.81,70.10 L83.96,71.22 L82.82,72.14 L81.46,72.85 L79.94,73.39 L78.34,73.78 L76.76,74.10 L75.26,74.40 L73.90,74.75 L72.72,75.23 L71.73,75.89 L70.91,76.76 L70.23,77.84 L69.64,79.12 L69.08,80.54 L68.50,82.04 L67.83,83.54 L67.04,84.95 L66.10,86.17 L65.00,87.13 L63.75,87.78 L62.37,88.08 L60.91,88.06 L59.41,87.73 L57.90,87.16 L56.42,86.44 L55.01,85.66 L53.67,84.93 L52.40,84.33 L51.19,83.94 L50.00,83.80 L48.81,83.94 L47.60,84.33 L46.33,84.93 L44.99,85.66 L43.58,86.44 L42.10,87.16 L40.59,87.73 L39.09,88.06 L37.63,88.08 L36.25,87.78 L35.00,87.13 L33.90,86.17 L32.96,84.95 L32.17,83.54 L31.50,82.04 L30.92,80.54 L30.36,79.12 L29.77,77.84 L29.09,76.76 L28.27,75.89 L27.28,75.23 L26.10,74.75 L24.74,74.40 L23.24,74.10 L21.66,73.78 L20.06,73.39 L18.54,72.85 L17.18,72.14 L16.04,71.22 L15.19,70.10 L14.64,68.80 L14.42,67.35 L14.48,65.81 L14.78,64.23 L15.23,62.65 L15.75,61.13 L16.24,59.68 L16.61,58.32 L16.79,57.06 L16.71,55.87 L16.37,54.73 L15.78,53.60 L14.97,52.45 L14.01,51.26 L13.00,50.00 L12.03,48.67 L11.21,47.29 L10.63,45.86 L10.35,44.43 L10.41,43.02 L10.83,41.67 L11.59,40.42 L12.63,39.28 L13.87,38.26 L15.23,37.35 L16.61,36.51 L17.92,35.72 L19.07,34.92 L20.02,34.06 L20.73,33.10 L21.20,32.01 L21.47,30.76 L21.59,29.36 L21.62,27.83 L21.66,26.22 L21.77,24.58 L22.03,22.99 L22.50,21.52 L23.21,20.24 L24.16,19.21 L25.35,18.45 L26.73,17.97 L28.26,17.77 L29.87,17.78 L31.50,17.96 L33.09,18.20 L34.60,18.44 L36.00,18.56 L37.28,18.52 L38.44,18.24 L39.51,17.71 L40.52,16.92 L41.50,15.92 L42.51,14.78 L43.58,13.56 L44.71,12.38 L45.94,11.33 L47.24,10.51 L48.60,9.98Z";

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
    x: 0.0,
    y: 16.0,
    blur: 40.0,
    spread: 0.0,
    color: Color::from_rgba8(0, 0, 0, 0.45),
};
pub(crate) const SHADOW_FLOATING_LARGE: ShadowToken = ShadowToken {
    x: 0.0,
    y: 30.0,
    blur: 80.0,
    spread: 0.0,
    color: Color::from_rgba8(0, 0, 0, 0.55),
};
pub(crate) const SHADOW_RAISED: ShadowToken = ShadowToken {
    x: 0.0,
    y: 2.0,
    blur: 6.0,
    spread: 0.0,
    color: Color::from_rgba8(0, 0, 0, 0.5),
};
pub(crate) const WINDOW_OUTLINE: ShadowToken = ShadowToken {
    x: 0.0,
    y: 0.0,
    blur: 0.0,
    spread: 1.0,
    color: Color::from_rgba8(255, 255, 255, 0.12),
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

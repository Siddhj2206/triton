//! Text entry: the [`TextInputState`] editing model, the [`text_input`] field,
//! the launcher [`search_field`] with its mode-aware Wave disc, and the
//! [`password_field`] with masked dots, reveal toggle, submit disc, Caps Lock
//! warning, and a wrong-password shake.
//!
//!
//! Every field follows the same focus grammar: a `2px` `primary` ring while
//! focused (`error` when an error is present), and a subtle `outline_variant`
//! hairline at rest.

use crate::metric;
use crate::theme::StateLayerExt;
use crate::{MaterialExt, Theme};
use std::time::Duration;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::motion::Easing;
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::Keyframes;
use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::style::{Edges, FontSpec, Rgba, SubtreeTransform};
use triton_engine::ui::{
    ClickHandler, Element, InputEvent, InteractionState, Key, KeyHandler, NodeKey, box_, col, icon,
    row, text,
};

use crate::button::{ButtonSize, ButtonTone, Chip, ChipKind, IconButton, chip, icon_button};
use crate::chrome::{KeycapStyle, keycap};

// ── TextInputState ───────────────────────────────────────────────────────────

/// Single-line text input state with byte-safe UTF-8 cursor editing.
///
/// Text an input method commits arrives as a key press carrying the text,
/// like typing; what it is still composing is not shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextInputState {
    pub value: String,
    /// Byte offset in `value` (always on a valid UTF-8 char boundary).
    pub cursor: usize,
    /// Optional IME preedit composition string (hook point for `text-input-v3`).
    pub preedit: Option<String>,
    pub caret_visible: bool,
}

impl Default for TextInputState {
    fn default() -> Self {
        Self::new("")
    }
}

/// Actions produced by [`TextInputState::apply_key`] keyboard handling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputAction {
    Changed,
    Submit,
    Escape,
}

impl TextInputState {
    pub fn new(initial: impl Into<String>) -> Self {
        let value = initial.into();
        let cursor = value.len();
        Self {
            value,
            cursor,
            preedit: None,
            caret_visible: true,
        }
    }

    pub fn insert_str(&mut self, s: &str) {
        let filtered: String = s.chars().filter(|c| !c.is_control()).collect();
        if filtered.is_empty() {
            return;
        }
        self.value.insert_str(self.cursor, &filtered);
        self.cursor += filtered.len();
        self.caret_visible = true;
    }

    pub fn backspace(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        let prev = prev_char_boundary(&self.value, self.cursor);
        self.value.drain(prev..self.cursor);
        self.cursor = prev;
        self.caret_visible = true;
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.cursor >= self.value.len() {
            return false;
        }
        let next = next_char_boundary(&self.value, self.cursor);
        self.value.drain(self.cursor..next);
        self.caret_visible = true;
        true
    }

    pub fn move_left(&mut self) {
        self.cursor = prev_char_boundary(&self.value, self.cursor);
        self.caret_visible = true;
    }

    pub fn move_right(&mut self) {
        self.cursor = next_char_boundary(&self.value, self.cursor);
        self.caret_visible = true;
    }

    pub fn move_home(&mut self) {
        self.cursor = 0;
        self.caret_visible = true;
    }

    pub fn move_end(&mut self) {
        self.cursor = self.value.len();
        self.caret_visible = true;
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
        self.caret_visible = true;
    }

    /// Apply a keyboard [`InputEvent`], returning what happened if handled.
    pub fn apply_key(&mut self, event: &InputEvent) -> Option<TextInputAction> {
        let InputEvent::KeyDown {
            key,
            utf8,
            modifiers,
        } = event
        else {
            return None;
        };
        let ctrl = modifiers.ctrl;
        match key {
            Key::Escape => Some(TextInputAction::Escape),
            Key::Enter => Some(TextInputAction::Submit),
            Key::BackSpace => {
                if ctrl {
                    self.clear();
                    Some(TextInputAction::Changed)
                } else if self.backspace() {
                    Some(TextInputAction::Changed)
                } else {
                    None
                }
            }
            Key::Delete => self.delete().then_some(TextInputAction::Changed),
            Key::Left => {
                self.move_left();
                Some(TextInputAction::Changed)
            }
            Key::Right => {
                self.move_right();
                Some(TextInputAction::Changed)
            }
            Key::Home => {
                self.move_home();
                Some(TextInputAction::Changed)
            }
            Key::End => {
                self.move_end();
                Some(TextInputAction::Changed)
            }
            _ => {
                if ctrl {
                    return None;
                }
                if let Some(text) = utf8
                    && !text.is_empty()
                {
                    let before = self.value.len();
                    self.insert_str(text);
                    if self.value.len() != before {
                        return Some(TextInputAction::Changed);
                    }
                }
                None
            }
        }
    }
}

fn prev_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx == 0 {
        return 0;
    }
    idx -= 1;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn next_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    idx += 1;
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

// ── Shared field pieces ──────────────────────────────────────────────────────

/// Field body type (the `.t-field` query grammar).
fn field_font() -> FontSpec {
    FontSpec::from(TypeStyle::LABEL_M)
}

/// The field border grammar: `2px` `primary` while focused, `error` whenever
/// an error is present, otherwise a subtle `outline_variant` hairline.
fn field_border(focused: bool, has_error: bool, theme: &Theme) -> (f32, Rgba) {
    let s = &theme.scheme;
    if has_error {
        (if focused { 2.0 } else { 1.0 }, Rgba::from_color(s.error))
    } else if focused {
        (2.0, Rgba::from_color(s.primary))
    } else {
        (
            1.0,
            Rgba::from_color(s.outline_variant).with_alpha(metric::ink::FIELD_OUTLINE),
        )
    }
}

/// The measured-caret text strip: placeholder ghost text when the value is
/// empty, otherwise the shown string, with a `2px` `primary` caret at the
/// measured cursor position while focused.
fn field_text<M>(
    state: &TextInputState,
    shown: &str,
    caret_byte: usize,
    focused: bool,
    theme: &Theme,
    text_engine: &mut TextEngine,
) -> Element<M> {
    let font = field_font();
    let text_color = if state.value.is_empty() {
        Rgba::from_color(theme.scheme.on_surface_variant).with_alpha(metric::ink::PLACEHOLDER)
    } else {
        Rgba::from_color(theme.scheme.on_surface)
    };

    let caret_x = (focused && state.caret_visible)
        .then(|| text_engine.measure_caret_x(shown, caret_byte, &font));

    // A placeholder longer than the field ends in an ellipsis; a typed value
    // scrolls under the clip instead, so its caret stays measurable.
    let line_height = font.line_height;
    let shown_text = text(shown.to_owned(), font, text_color);
    let shown_text = if state.value.is_empty() {
        shown_text.min_w(0.0).truncate()
    } else {
        shown_text
    };
    let mut strip = box_()
        .flex_1()
        .min_w(0.0)
        .h(line_height)
        .items_center()
        .clip()
        .child(shown_text);

    if let Some(caret_x) = caret_x {
        strip = strip.caret(
            caret_x + 1.0,
            metric::field::CARET_HEIGHT,
            Rgba::from_color(theme.scheme.primary),
        );
    }
    strip
}

/// Supporting line under a field (`scheme.error` for errors).
fn error_text<M>(message: &str, theme: &Theme) -> Element<M> {
    text(
        message.to_owned(),
        TypeStyle::LABEL_XS,
        Rgba::from_color(theme.scheme.error),
    )
}

// ── text_input ───────────────────────────────────────────────────────────────

/// Content and behavior of a [`text_input`] field.
pub struct TextInput<M> {
    /// Hit-test, focus, and key-routing key.
    pub key: NodeKey,
    /// Ghost text shown while the value is empty.
    pub placeholder: String,
    /// Optional leading glyph, tinted `primary` while focused.
    pub lead_icon: Option<Icon>,
    /// Corner radius in logical px. `RADII.full` (the default) renders the
    /// `.t-field` pill; pass a smaller concentric radius when the field
    /// sits inside a rounded panel.
    pub radius: f32,
    /// Inline error text below the field; also swaps the border to `error`.
    pub error: Option<String>,
    /// Keyboard events routed while the field is focused — feed them to
    /// [`TextInputState::apply_key`] in `update`.
    pub on_event: Option<KeyHandler<M>>,
}

impl<M> Default for TextInput<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            placeholder: String::new(),
            lead_icon: None,
            radius: RADII.full,
            error: None,
            on_event: None,
        }
    }
}

impl<M> std::fmt::Debug for TextInput<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextInput")
            .field("key", &self.key)
            .field("placeholder", &self.placeholder)
            .field("lead_icon", &self.lead_icon)
            .field("radius", &self.radius)
            .field("error", &self.error)
            .field("on_event", &self.on_event.is_some())
            .finish()
    }
}

/// `.t-field` single-line text input: a veil pill with a `2px`
/// `primary` focus ring (`error` when [`TextInput::error`] is set), optional
/// leading icon, live measured caret, and optional inline error text below.
///
/// The field only *routes* [`InputEvent`]s through [`TextInput::on_event`];
/// the caller applies them to its [`TextInputState`] (via
/// [`TextInputState::apply_key`]) in `update`, keeping all editing state in
/// app-land.
pub fn text_input<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    text_engine: &mut TextEngine,
    state: &TextInputState,
    spec: TextInput<M>,
) -> Element<M> {
    crate::require_key(spec.key, "text_input");
    let focused = interaction.is_focused(spec.key);
    let (border_w, border_col) = field_border(focused, spec.error.is_some(), theme);

    // Pills take true semicircle endcaps (smoothing 0); smaller radii keep the
    // squircle smoothing that matches surrounding panels.
    let smoothing = if spec.radius >= metric::field::HEIGHT * 0.5 {
        0.0
    } else {
        CORNER_SMOOTHING
    };

    let shown = if state.value.is_empty() {
        spec.placeholder.clone()
    } else {
        state.value.clone()
    };

    let mut field = row()
        .id(spec.key)
        .w_full()
        .h(metric::field::HEIGHT)
        .px(metric::field::PAD)
        .gap(metric::field::GAP)
        .items_center()
        .rounded(spec.radius)
        .smoothing(smoothing)
        .bg(theme.veil())
        .hover_bg(theme.veil_hi())
        .border(border_w, border_col)
        .focusable()
        .child_opt(spec.lead_icon.map(|ic| {
            icon(
                ic,
                IconStyle::Outlined,
                SIZE.icon_m,
                if focused {
                    Rgba::from_color(theme.scheme.primary)
                } else {
                    Rgba::from_color(theme.scheme.on_surface_variant)
                },
            )
        }))
        .child(field_text(
            state,
            &shown,
            state.cursor,
            focused,
            theme,
            text_engine,
        ));

    if let Some(on_event) = spec.on_event {
        field = field.on_key(on_event);
    }

    col()
        .w_full()
        .gap(metric::field::SUPPORT_GAP)
        .child(field)
        .child_opt(
            spec.error
                .map(|e| error_text(&e, theme).px(metric::field::PAD)),
        )
}

// ── search_field ─────────────────────────────────────────────────────────────

/// Which launcher grammar a [`search_field`] is querying — drives the leading
/// Wave disc glyph and tint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchMode {
    /// Free-text app/setting search.
    #[default]
    Search,
    /// `=` math evaluation.
    Math,
    /// `>` shell command.
    Command,
    /// File-browser query.
    File,
}

impl SearchMode {
    /// The Wave-disc glyph for this mode (Launcher `.hx` grammar).
    #[must_use]
    pub fn icon(self) -> Icon {
        match self {
            Self::Search => Icon::Search,
            Self::Math => Icon::Calculate,
            Self::Command => Icon::Terminal,
            Self::File => Icon::Folder,
        }
    }

    /// Mode-tinted `(container, content)` pair for the Wave disc.
    fn colors(self, theme: &Theme) -> (Rgba, Rgba) {
        let s = &theme.scheme;
        let (bg, fg) = match self {
            Self::Search => (s.primary_container, s.on_primary_container),
            Self::Math => (s.tertiary_container, s.on_tertiary_container),
            Self::Command => (s.secondary_container, s.on_secondary_container),
            Self::File => (s.surface_container_highest, s.on_surface_variant),
        };
        (Rgba::from_color(bg), Rgba::from_color(fg))
    }
}

/// Content and behavior of a [`search_field`].
pub struct SearchField<M> {
    /// Hit-test, focus, and key-routing key.
    pub key: NodeKey,
    /// Ghost text shown while the value is empty.
    pub placeholder: String,
    /// Mode driving the leading Wave disc glyph + tint.
    pub mode: SearchMode,
    /// Right-aligned [`keycap`] hint label (e.g. `"Tab"`), `KeycapStyle::Flat`.
    pub keycap_hint: Option<String>,
    /// Clear affordance shown only while the value is non-empty.
    pub on_clear: Option<ClickHandler<M>>,
    /// Keyboard events routed while the field is focused — feed them to
    /// [`TextInputState::apply_key`] in `update`.
    pub on_event: Option<KeyHandler<M>>,
}

impl<M> Default for SearchField<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            placeholder: String::new(),
            mode: SearchMode::Search,
            keycap_hint: None,
            on_clear: None,
            on_event: None,
        }
    }
}

impl<M> std::fmt::Debug for SearchField<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchField")
            .field("key", &self.key)
            .field("placeholder", &self.placeholder)
            .field("mode", &self.mode)
            .field("keycap_hint", &self.keycap_hint)
            .field("on_clear", &self.on_clear.is_some())
            .field("on_event", &self.on_event.is_some())
            .finish()
    }
}

/// The launcher search pill: mode-aware Wave icon disc (the
/// `.hx` grammar — 9-lobe SDF, never a circle), veil background, `primary`
/// focus ring, live caret, optional trailing clear button and [`keycap`] hint.
pub fn search_field<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    text_engine: &mut TextEngine,
    state: &TextInputState,
    spec: SearchField<M>,
) -> Element<M> {
    crate::require_key(spec.key, "search_field");
    let focused = interaction.is_focused(spec.key);
    let (border_w, border_col) = field_border(focused, false, theme);
    let (disc_bg, disc_fg) = spec.mode.colors(theme);

    let disc = box_()
        .size(metric::search::DISC, metric::search::DISC)
        .items_center()
        .justify_center()
        .wave()
        .bg(disc_bg)
        .child(icon(
            spec.mode.icon(),
            IconStyle::Outlined,
            SIZE.icon_m,
            disc_fg,
        ));

    let shown = if state.value.is_empty() {
        spec.placeholder.clone()
    } else {
        state.value.clone()
    };

    let mut field = row()
        .id(spec.key)
        .w_full()
        .h(SIZE.search_field)
        .p(Edges::new(
            0.0,
            metric::field::SEARCH_END,
            0.0,
            metric::field::INSET_DISC,
        ))
        .gap(metric::field::GAP)
        .items_center()
        .rounded(RADII.full)
        .smoothing(0.0)
        .bg(theme.veil())
        .hover_bg(theme.veil_hi())
        .border(border_w, border_col)
        .focusable()
        .child(disc)
        .child(field_text(
            state,
            &shown,
            state.cursor,
            focused,
            theme,
            text_engine,
        ));

    if !state.value.is_empty()
        && let Some(on_clear) = spec.on_clear
    {
        let fg = Rgba::from_color(theme.scheme.on_surface_variant);
        field = field.child(
            box_()
                .id(spec.key.child("search clear"))
                .size(metric::search::CLEAR, metric::search::CLEAR)
                .items_center()
                .justify_center()
                .pill(metric::search::CLEAR)
                .state_layers(Rgba::TRANSPARENT, fg)
                .on_click(on_clear)
                .child(icon(Icon::Close, IconStyle::Outlined, SIZE.icon_s, fg)),
        );
    }
    if let Some(hint) = spec.keycap_hint {
        field = field.child(keycap(hint, KeycapStyle::Flat, theme));
    }
    if let Some(on_event) = spec.on_event {
        field = field.on_key(on_event);
    }
    field
}

// ── search_header ────────────────────────────────────────────────────────────

/// Content of a [`search_header`].
#[derive(Debug, Clone)]
pub struct SearchHeader {
    /// Focus and key-routing key.
    pub key: NodeKey,
    pub placeholder: String,
    /// Glyph in the Wave badge.
    pub glyph: Icon,
    /// A warm badge marks a mode other than searching.
    pub warm: bool,
    /// Header height; the field itself has no chrome.
    pub height: f32,
}

/// The top of a keyboard-driven picker: a Wave badge, a bare search field and
/// whatever filters it carries, right aligned.
pub fn search_header<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    text_engine: &mut TextEngine,
    state: &TextInputState,
    spec: SearchHeader,
    filters: impl IntoIterator<Item = Element<M>>,
) -> Element<M> {
    let s = &theme.scheme;
    let (badge, on_badge) = if spec.warm {
        (s.tertiary, s.on_tertiary)
    } else {
        (s.primary, s.on_primary)
    };
    let disc = box_()
        .size(metric::search::DISC, metric::search::DISC)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .wave()
        .bg(Rgba::from_color(badge))
        .child(icon(
            spec.glyph,
            IconStyle::Outlined,
            SIZE.icon_l,
            Rgba::from_color(on_badge),
        ));

    let font = FontSpec::from(TypeStyle::TITLE_L);
    let empty = state.value.is_empty();
    let (shown, color) = if empty {
        (spec.placeholder, s.on_surface_variant)
    } else {
        (state.value.clone(), s.on_surface)
    };
    let line = TypeStyle::TITLE_L.line_height;
    let mut field = box_().flex_1().min_w(0.0).h(line).clip().child(text(
        shown,
        font.clone(),
        Rgba::from_color(color),
    ));
    if interaction.is_focused(spec.key) && state.caret_visible {
        let x = text_engine.measure_caret_x(&state.value, state.cursor, &font);
        field = field.caret(x + 1.0, line - 2.0, Rgba::from_color(s.primary));
    }

    row()
        .id(spec.key)
        .focusable()
        .w_full()
        .h(spec.height)
        .flex_shrink(0.0)
        .px(metric::picker::PAD_END)
        .gap(metric::picker::GAP)
        .items_center()
        .child(disc)
        .child(field)
        .children(filters)
}

// ── password_field ───────────────────────────────────────────────────────────

/// How a [`password_field`] is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum PasswordStyle {
    /// A veil field that fills its row, for dialogs and forms.
    #[default]
    Field,
    /// The lock screen's free-standing Glass pill, `width` wide: no hairline
    /// at rest, a ring only once there is something to say, and the eye
    /// only once there is text.
    Pill { width: f32 },
}

/// What the last attempt said, shown by the ring and the leading glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PasswordStatus {
    #[default]
    Idle,
    /// The password was refused: `error`.
    Wrong,
    /// A finger was not recognised: `tertiary`.
    Unrecognised,
}

/// Where a [`password_field`] says Caps Lock is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CapsHint {
    /// A [`caps_lock_chip`] under the field.
    #[default]
    Below,
    /// Nowhere: the caller says it itself (with [`caps_lock_chip`]).
    Hidden,
}

/// Content and behavior of a [`password_field`].
pub struct PasswordField<M> {
    /// Hit-test, focus, key-routing, and shake key.
    pub key: NodeKey,
    /// Increment once per rejected password. Zero keeps the field still.
    pub shake_trigger: u64,
    pub style: PasswordStyle,
    pub status: PasswordStatus,
    /// The answer is being checked: what was sent is dimmed, the eye goes and
    /// the submit disc becomes a turning [`crate::wavy_ring`].
    pub busy: bool,
    /// A glyph before the text (a lock, a fingerprint), toned by `status`.
    pub lead_icon: Option<Icon>,
    pub caps_lock: CapsHint,
    /// Ghost text shown while the value is empty.
    pub placeholder: String,
    /// `true` reveals the plaintext; `false` (default) draws a dot for every
    /// character, with the caret between the dots.
    pub revealed: bool,
    /// Inline error text below the field; also swaps the border to `error`.
    pub error: Option<String>,
    /// Overrides [`InteractionState::caps_lock`] for the Caps Lock chip (e.g.
    /// when the warning should be forced in tests or simulated sessions).
    pub caps_lock_override: Option<bool>,
    /// Eye icon-button emitting the reveal toggle — the caller flips
    /// [`PasswordField::revealed`] in `update`.
    pub on_toggle_reveal: Option<ClickHandler<M>>,
    /// `arrow_forward` submit disc: enabled only while the password is
    /// non-empty (disabled paints M3 disabled alphas and emits nothing).
    pub on_submit: Option<ClickHandler<M>>,
    /// Keyboard events routed while the field is focused — feed them to
    /// [`TextInputState::apply_key`] in `update`.
    pub on_event: Option<KeyHandler<M>>,
}

impl<M> Default for PasswordField<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            shake_trigger: 0,
            style: PasswordStyle::Field,
            status: PasswordStatus::Idle,
            busy: false,
            lead_icon: None,
            caps_lock: CapsHint::Below,
            placeholder: String::new(),
            revealed: false,
            error: None,
            caps_lock_override: None,
            on_toggle_reveal: None,
            on_submit: None,
            on_event: None,
        }
    }
}

impl<M> std::fmt::Debug for PasswordField<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordField")
            .field("key", &self.key)
            .field("style", &self.style)
            .field("status", &self.status)
            .field("shake_trigger", &self.shake_trigger)
            .field("busy", &self.busy)
            .field("lead_icon", &self.lead_icon)
            .field("caps_lock", &self.caps_lock)
            .field("placeholder", &self.placeholder)
            .field("revealed", &self.revealed)
            .field("error", &self.error)
            .field("caps_lock_override", &self.caps_lock_override)
            .field("on_toggle_reveal", &self.on_toggle_reveal.is_some())
            .field("on_submit", &self.on_submit.is_some())
            .field("on_event", &self.on_event.is_some())
            .finish()
    }
}

fn password_shake(anim: &mut Animator, key: NodeKey, failures: u64) -> f32 {
    if failures == 0 {
        return 0.0;
    }
    let a = metric::shake::AMPLITUDE;
    let ms = metric::shake::MS as u64;
    let frames = Keyframes::new(Duration::from_millis(ms), 0.0_f32)
        .at(0.2, -a, Easing::OUT_STRONG)
        .at(0.45, a, Easing::OUT_STRONG)
        .at(0.7, -a * 0.5, Easing::OUT_STRONG)
        .at(1.0, 0.0, Easing::OUT_STRONG);
    anim.keyframes_with_trigger(key.child("shake"), &frames, failures)
}

/// A masked password: one round dot per character, with the caret between
/// the dots at the cursor while focused. Nothing of the text's shape shows.
fn masked_dots<M>(state: &TextInputState, focused: bool, theme: &Theme) -> Element<M> {
    let ink = Rgba::from_color(theme.scheme.on_surface);
    let dot = || {
        box_()
            .size(metric::field::DOT, metric::field::DOT)
            .flex_shrink(0.0)
            .rounded(metric::field::DOT / 2.0)
            .smoothing(0.0)
            .bg(ink)
    };
    let cursor = state.cursor.min(state.value.len());
    let before = state
        .value
        .get(..cursor)
        .map_or(0, |head| head.chars().count());
    let after = state.value.chars().count() - before;
    let caret = (focused && state.caret_visible).then(|| {
        box_()
            .size(metric::field::CARET, metric::field::CARET_HEIGHT)
            .flex_shrink(0.0)
            .bg(Rgba::from_color(theme.scheme.primary))
    });
    box_()
        .flex_1()
        .h(metric::field::CARET_HEIGHT)
        .items_center()
        .clip()
        .child(
            row()
                .gap(metric::field::DOT_GAP)
                .items_center()
                .children((0..before).map(|_| dot()))
                .child_opt(caret)
                .children((0..after).map(|_| dot())),
        )
}

/// Trailing controls for [`password_field`]: the eye reveal toggle (depicts
/// the action — `visibility` while masked, `visibility_off` once revealed)
/// and the `arrow_forward` submit disc, disabled at M3 alphas while the
/// password is empty.
#[expect(
    clippy::too_many_arguments,
    reason = "helper packs the field key, two state flags, both click handlers, \
              theme, interaction and animator — each a distinct caller-owned input"
)]
fn password_trailing<M: 'static>(
    key: NodeKey,
    masked: bool,
    empty: bool,
    on_toggle_reveal: Option<ClickHandler<M>>,
    on_submit: Option<ClickHandler<M>>,
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
) -> (Option<Element<M>>, Option<Element<M>>) {
    let eye = on_toggle_reveal.map(|on_click| {
        icon_button(
            theme,
            interaction,
            anim,
            IconButton {
                key: key.child("eye"),
                icon: if masked {
                    Icon::Visibility
                } else {
                    Icon::VisibilityOff
                },
                tone: ButtonTone::Text,
                size: ButtonSize::M,
                on_click: Some(on_click),
                ..Default::default()
            },
        )
    });
    let submit = on_submit.map(|on_click| {
        icon_button(
            theme,
            interaction,
            anim,
            IconButton {
                key: key.child("submit"),
                icon: Icon::ArrowForward,
                tone: ButtonTone::Filled,
                size: ButtonSize::M,
                disabled: empty,
                on_click: Some(on_click),
                ..Default::default()
            },
        )
    });
    (eye, submit)
}

/// The warm "Caps Lock" status chip a [`password_field`] shows under itself,
/// for callers that say it elsewhere.
pub fn caps_lock_chip<M: 'static>(key: impl Into<NodeKey>, theme: &Theme) -> Element<M> {
    chip(
        theme,
        Chip::<M> {
            key: key.into(),
            label: "Caps Lock".to_owned(),
            icon: Some(Icon::KeyboardCapslock),
            kind: ChipKind::StatusWarm,
            ..Default::default()
        },
    )
}

/// A password field: `•`-masked text with a live caret, an optional leading
/// glyph, the eye reveal toggle and the `arrow_forward` submit disc (a
/// turning ring while `busy`), a Caps Lock [`caps_lock_chip`], optional inline
/// error text, and the wrong-password shake driven through `anim` (see
/// [`PasswordField::shake_trigger`]). [`PasswordStyle::Field`] is a veil field with
/// the focus ring grammar; [`PasswordStyle::Pill`] is the lock screen's Glass
/// pill, ringed only by what there is to say.
pub fn password_field<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
    text_engine: &mut TextEngine,
    state: &TextInputState,
    spec: PasswordField<M>,
) -> Element<M> {
    crate::require_key(spec.key, "password_field");
    let s = &theme.scheme;
    let focused = interaction.is_focused(spec.key);
    let empty = state.value.is_empty();
    let pill = match spec.style {
        PasswordStyle::Pill { width } => Some(width),
        PasswordStyle::Field => None,
    };
    let status = if spec.error.is_some() && spec.status == PasswordStatus::Idle {
        PasswordStatus::Wrong
    } else {
        spec.status
    };

    let masked = !spec.revealed;

    let shake = password_shake(anim, spec.key, spec.shake_trigger);
    // The eye stands for what is typed; a pill has none until there is text.
    let on_toggle_reveal = spec
        .on_toggle_reveal
        .filter(|_| !spec.busy && !(pill.is_some() && empty));
    let (eye, submit) = password_trailing(
        spec.key,
        masked,
        empty,
        on_toggle_reveal,
        if spec.busy { None } else { spec.on_submit },
        theme,
        interaction,
        anim,
    );
    let submit = if spec.busy {
        Some(
            box_()
                .size(SIZE.control_m, SIZE.control_m)
                .items_center()
                .justify_center()
                .child(crate::progress::turning_ring(
                    metric::field::BUSY_RING,
                    theme,
                    anim,
                )),
        )
    } else {
        submit
    };

    let lead = spec.lead_icon.map(|glyph| {
        let (style, tone) = match status {
            PasswordStatus::Unrecognised => (IconStyle::Filled, s.tertiary),
            PasswordStatus::Wrong if !spec.busy => (IconStyle::Outlined, s.error),
            _ if !empty && !spec.busy => (IconStyle::Outlined, s.primary),
            _ => (IconStyle::Outlined, s.on_surface_variant),
        };
        icon(glyph, style, SIZE.icon_l, Rgba::from_color(tone))
    });

    let caret = focused && !spec.busy;
    let mut text_strip = if empty {
        field_text(
            state,
            &spec.placeholder,
            state.cursor,
            caret,
            theme,
            text_engine,
        )
    } else if masked {
        masked_dots(state, caret, theme)
    } else {
        field_text(state, &state.value, state.cursor, caret, theme, text_engine)
    };
    if spec.busy {
        text_strip = text_strip.opacity(metric::field::BUSY_TEXT);
    }

    let mut field = row()
        .id(spec.key)
        .h(SIZE.control_xl)
        .p(Edges::new(
            0.0,
            metric::field::INSET_DISC,
            0.0,
            metric::field::INSET,
        ))
        .gap(metric::field::GAP)
        .items_center()
        .rounded(RADII.full)
        .smoothing(0.0);
    field = match pill {
        Some(width) => {
            // A child, because the glass keeps its own highlight where a
            // border goes.
            let ring = match status {
                PasswordStatus::Unrecognised => Some(s.tertiary),
                _ if spec.busy => None,
                PasswordStatus::Wrong => Some(s.error),
                PasswordStatus::Idle => (!empty).then_some(s.primary),
            };
            field
                .w(width)
                .material(Material::Glass, theme)
                .shadow(ShadowToken::FLOATING)
                .child_opt(ring.map(|tone| {
                    box_()
                        .overlay()
                        .rounded(RADII.full)
                        .smoothing(0.0)
                        .border(metric::field::RING, Rgba::from_color(tone))
                }))
        }
        None => {
            let (border_w, border_col) =
                field_border(focused, status != PasswordStatus::Idle, theme);
            let border_col = if status == PasswordStatus::Unrecognised {
                Rgba::from_color(s.tertiary)
            } else {
                border_col
            };
            field
                .w_full()
                .bg(theme.veil())
                .hover_bg(theme.veil_hi())
                .border(border_w, border_col)
        }
    };
    let mut field = field
        .transform(SubtreeTransform {
            translate_x: shake,
            ..SubtreeTransform::IDENTITY
        })
        .focusable()
        .child_opt(lead)
        .child(text_strip)
        .child_opt(eye)
        .child_opt(submit);

    if let Some(on_event) = spec.on_event {
        field = field.on_key(on_event);
    }

    // Under-field row: Caps Lock chip (warm status) and/or inline error text.
    let caps_on = spec.caps_lock == CapsHint::Below
        && spec
            .caps_lock_override
            .unwrap_or_else(|| interaction.caps_lock());
    let chip_el = caps_on.then(|| caps_lock_chip(spec.key.child("caps"), theme));
    let error_el = spec.error.map(|e| error_text(&e, theme));

    if chip_el.is_none() && error_el.is_none() && pill.is_some() {
        return field;
    }
    let mut root = col().gap(metric::field::SUPPORT_GAP).child(field);
    if pill.is_none() {
        root = root.w_full();
    }
    if chip_el.is_some() || error_el.is_some() {
        root = root.child(
            row()
                .px(metric::field::INSET)
                .gap(metric::field::GAP)
                .items_center()
                .child_opt(chip_el)
                .child_opt(error_el),
        );
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_input_editing_and_cursor_movement() {
        let mut ti = TextInputState::new("hel");
        assert_eq!(ti.cursor, 3);
        ti.insert_str("lo");
        assert_eq!(ti.value, "hello");
        ti.move_left();
        ti.move_left();
        ti.insert_str("X");
        assert_eq!(ti.value, "helXlo");
        assert!(ti.backspace());
        assert_eq!(ti.value, "hello");
        ti.move_home();
        assert!(ti.delete());
        assert_eq!(ti.value, "ello");
        ti.move_end();
        ti.insert_str("!");
        assert_eq!(ti.value, "ello!");
    }

    #[test]
    fn text_input_handles_utf8_boundaries() {
        let mut ti = TextInputState::new("café");
        ti.move_left();
        assert!(ti.value.is_char_boundary(ti.cursor));
        ti.insert_str("e");
        assert_eq!(ti.value, "cafeé");
        assert!(ti.backspace());
        assert_eq!(ti.value, "café");
    }
}

# Triton HIG — Foundations

Triton’s design language (**Material 3 Futura**) blends three influences with a clear division of labor:

- **Apple HIG** — spatial calm, translucent floating chrome, optical typography, fluid interruptible physics, and progressive disclosure.
- **Google Material 3 Expressive (M3E)** — dynamic wallpaper-derived tonal color, 5-level surface containers, connected groups, sculptural `Wave` geometry, and the Spatial/Effects motion split.
- **Emil Kowalski’s design engineering** — frequency-based motion budgets, instant keyboard surfaces, invisible edge-case handling, and defaults that ship right out of the box.

Everything below lives as tokens in `crates/triton-design`. Never invent raw colors, radii, fonts, shadows, or springs in a surface.

---

## The Expression Dial

Coherence comes from shared tokens and physics — not from making every surface look identical. Pick the dial that fits the surface’s job:

| Dial | Surfaces | Character |
| --- | --- | --- |
| **Calm Utility** | Settings, System Monitor, dialogs, forms | Grounded tonal surfaces (`surface` → `container_high`), critically damped springs (`Spring::SPATIAL`), restrained `primary` accent, generous negative space, strict optical rails. |
| **Expressive Shell** | Bar, Quick Settings, OSD, Media, Lock, Greeter, Power, OOBE | Translucent `Glass` / `Thick` / `Mica` materials, editorial `Jost` display numerals, `Wave` identity/progress geometry, tactile overshoot (`Spring::SPATIAL_EXPRESSIVE*`) on momentum/touch moments. |

---

## 1. Surface Hierarchy & Materials

- **Grounded windows use tonal elevation, not drop shadows.** Step monotonically from the canvas:
  `surface` (canvas) → `surface_container_low` (sidebars, reading cards) → `surface_container` (grouped list rows) → `surface_container_high` (rows raised inside a card) → `surface_container_highest` (control tracks, switches).
- **Floating chrome uses translucent materials + depth:**
  - `Material::Glass` — non-blocking panels, bar islands, OSD, popovers (`blur`, 1px top specular highlight, `ShadowToken::FLOATING`).
  - `Material::Thick` — modal dialogs, power menu, high-focus overlays (higher opacity, deeper `ShadowToken::FLOATING_LARGE`, paired with `scrim`).
  - `Material::Mica` — wallpaper-tinted backdrops (`xray = true`, no drop shadow).
- **Never stack glass on glass or opaque cards on glass:** use `ListFill::Veil` inside `Glass`/`Thick` panels, `ListFill::Container` on `surface`, and `ListFill::Raised` inside cards.
- **Corner geometry:** Floating shell chrome keeps circular corners (`smoothing = 0.0`) to match niri windows; grounded in-shell containers use continuous squircle corners (`CORNER_SMOOTHING = 0.6`).

---

## 2. Color & Contrast

- **Dynamic semantic roles:** Pull every color from `Scheme` (wallpaper-derived or Dark/Light reference), `Material`, or `swatch`.
- **Accent restraint:** Reserve `primary` for the single primary action or active selection in a region. Destructive actions always use `ButtonTone::Destructive` (`error_container` / `on_error_container`), never `Filled`.
- **Contrast laws (Dark & Light):** Text pairs meet WCAG AA (`>= 4.5:1`); non-text UI controls, tracks, icons, and outlines meet WCAG `>= 3:1`.

---

## 3. Layout, Grid & Shape

- **4px base grid:** All `SPACE` tokens sit on multiples of `4px`.
- **Optical rails:** Inside a content column (e.g. Settings), page headings, `SectionStyle::Group` headers, and row text align on one shared inset (`card.x + list::PAD_X`). Sibling cards share outer `x` and `width`. Indentation is always intentional subordination.
- **Reading comfort:** Cap dense reading/form columns (`<= 720px` in Settings) so rows don’t stretch across ultrawide displays.
- **Group with negative space, not dividers:** Intra-group row gap (`2px`) is always visibly tighter than inter-group negative space (`14–20px`). Prefer scroll-edge separation over hard 1px borders where content scrolls under floating chrome.
- **Concentricity:** When a container tightly wraps an inner control, derive radii via `concentric(inner, inset)` / `nested(outer, inset)` so curves share a center.
- **Shape pairing:** `list_corners` (`16px` outer / `4px` inner) for grouped rows; `connected_corners` for connected button groups; `Wave` reserved for identity and expressive progress (launcher button, avatars, album art, swatches, wavy progress/sliders).

---

## 4. Typography

- **Three families:** `Jost` (`Family::Display`) for display, headlines, and hero numerals; `Google Sans Flex` (`Family::Ui`) for UI copy and labels; `JetBrains Mono` (`Family::Mono`) for code and keycaps.
- **Weight + Size + Leading as a set:** Use `TypeStyle` tokens (`Regular 400` through `Emphatic 650`; minimum `11px`).
  - Display/headlines (`>= 18px`): negative tracking, tight leading (`<= 1.25×`).
  - Body (`12–14px`): neutral tracking, comfortable leading (`1.30–1.50×`).
  - Captions/keycaps (`<= 11px`) and uppercase labels: positive tracking.
- **Tabular numerals:** Always add `.tabular()` on live clocks, timers, percentages, and monitor counters so digits never jitter.

---

## 5. Motion & Interaction Physics

- **Calm at rest:** Settled surfaces consume **0 fps** (`!is_animating()`).
- **Frequency budget (Emil):**
  - **100+/day keyboard surfaces** (Launcher, Switcher, Clipboard): `Motion::INSTANT` (`0ms`).
  - **Direct controls:** instant pointer-down feedback (`PRESS_SCALE = 0.97`).
  - **Pointer-summoned panels/popovers:** `Motion::ENTER` (`160ms` strong ease-out), faster `Motion::EXIT` (`110ms`). UI tweens stay `<= 300ms`. Never use `Easing::EASE_IN` or `scale(0.0)` (start from `>= 0.95` with opacity).
- **Spatial vs. Effects springs (M3E + Apple):**
  - `Spring::SPATIAL*` for position, size, and shape. Critically damped (`1.0`) by default; `Spring::SPATIAL_EXPRESSIVE*` (`0.82–0.85`) only on tactile/momentum interactions (switches, gliding pills, drawers, flicks).
  - `Spring::EFFECTS*` for color and opacity — always critically damped (`1.0`), never overshoots.
- **Fluidity (Apple):** Animate from the live presentation value (interruptible), enter and exit along the same path, anchor popovers to their trigger, and soften edges with resistance rather than hard stops.
- **Reduced motion:** Every spring/tween collapses to `Motion::REDUCED` (`<= 120ms` fade) or stays `INSTANT`, with zero idle frames.

# Material 3 Futura — Triton Design System

Material 3 Futura is Triton's unified desktop shell design language. It combines:

- **Google Material 3 Expressive** — dynamic tonal color, 5-level surface containers, expressive shape morphing, connected button groups, wavy progress/identity geometry, emphasized typography, and tactile spring physics.
- **Apple Human Interface Guidelines (macOS / iOS)** — optical grid & alignment rails, generous negative space, progressive disclosure, translucent materials & vibrancy, optical typography tracking/leading, SF-style uniform iconography, calm-at-rest discipline, and interruptible physical motion.
- **Design-Engineering Craft** — frequency-based motion budgets, instant keyboard surfaces, invisible edge-case handling, and executable verification.

Every rule below maps to an automated check in **Tier 1** (static/token tests, 0 LLM tokens) or **Tier 2** (headless geometry & animator tests across real rendered frames, 0 LLM tokens), plus **Tier 3** (targeted offscreen `--snap` PNGs for visual hill-climbing).

---

## 1. Layout, Spatial Grid & Visual Hierarchy

*Sources: Apple HIG (Layout, Alignment, Grouping, Sidebars) + M3 Expressive (Adaptive Layout, Content-Driven Spacing).*

- **4px base grid**: All spacing tokens (`SPACE`) sit on multiples of `4px` (`4, 8, 12, 16, 20, 24, 32, 40, 48, 56`).
- **Split-view window anatomy** (Settings, System Monitor):
  - Leading navigation sidebar (`surface_container_low`) with generous outer padding (`24px` in content panes, `12–16px` in sidebars) and centered max-width reading column (`<= 720px` in Settings) so rows never stretch awkwardly across ultrawide monitors.
  - Never cramp interactive controls flush against window edges.
- **Strict vertical optical rails**:
  - Inside a content column, the page heading, section headers (`SectionStyle::Group`), and row leading edges align on one shared optical inset (`card.x + PAD_X`, `12px`), never hanging out past the rounded top-left corner of the card below.
  - Sibling cards and grouped list rows in the same column share the exact same outer `x` and `width`.
  - Indentation is always purposeful (to convey subordination), never an accidental `2px`/`4px` drift between components.
- **Scannable reading order**: Most important status and primary controls sit at the top/leading edge; secondary actions and rare settings sit lower or one disclosure level deeper.
- **Worst-case resilience**: Long names, missing data, and high item counts must never overflow horizontally past their container, overlap siblings, or produce negative/NaN geometry.

---

## 2. Grouping & Progressive Disclosure

*Sources: Apple HIG (Grouping, Disclosure Controls) + M3 Expressive (Lists, Cards).*

- **Group with negative space and containers, not noisy dividers**:
  - Related rows live inside a `list_group` (`list_outer = 16px`, `list_inner = 4px`, `2px` intra-group gap).
  - Unrelated groups are separated by generous negative space (`14–20px`, always strictly larger than the `2px` intra-group gap).
- **Progressive disclosure**:
  - Keep common controls immediately visible; reveal detailed configuration (e.g., Wi-Fi details, Join other network, IP/Proxy settings) inline or via drill-in subpages.
  - Expanded detail panels inside a list share the parent row's horizontal padding (`PAD_X`) and align trailing actions cleanly to the right rail without orphaned vertical dead space.
  - Disclosure chevrons point right/down consistently (leading or trailing chevron reflects collapsed vs. expanded state).

---

## 3. Surface Hierarchy, Materials & Elevation

*Sources: M3 Expressive (5-Level Surface Containers, Tonal Elevation) + Apple HIG (Materials, Vibrancy, Depth).*

- **Grounded windows use tonal elevation, not drop shadows**:
  - `surface` (window canvas) → `surface_container_low` (sidebar, reading cards) → `surface_container` (grouped list rows) → `surface_container_high` (rows raised inside a card) → `surface_container_highest` (control tracks, switches).
  - Each container step moves monotonically away from `surface` in both Dark and Light schemes.
- **Floating shell chrome uses translucent materials + depth**:
  - `Glass` (Bar islands, OSD, Quick Settings, Popovers): lighter translucent material with `blur`, subtle 1px top specular highlight, and `SHADOW_FLOATING`.
  - `Thick` (Dialogs, Power Menu, high-focus overlays): higher opacity (`alpha = 0.90` > `Glass`), deeper `SHADOW_FLOATING_LARGE`, paired with a `45%` scrim for modal focus.
  - `Mica` (Desktop/Wallpaper-tinted backdrops): wallpaper-adaptive (`xray = true`).
  - **Never stack opaque container cards on Glass**: use `ListFill::Veil` on translucent panels, `ListFill::Container` on `surface`, and `ListFill::Raised` inside cards.
  - Floating surfaces keep circular corners (`smoothing = 0.0`) to match niri window corners; grounded in-shell containers use continuous squircle corners (`CORNER_SMOOTHING = 0.6`).

---

## 4. Color, Dynamic Theming & Contrast

*Sources: M3 Expressive (Dynamic Tonal Color) + Apple HIG (Semantic Dark/Light, Accessibility).*

- **Semantic tokens only**: Surfaces never hardcode hex/RGB literals; every color comes from `Scheme` (wallpaper-derived or reference Dark/Light), `Material`, or `swatch`.
- **Accent restraint**: Reserve `primary` for the single primary action or active selection in a region. Destructive actions always use `ButtonTone::Destructive` (`error_container` / `on_error_container`), never `Filled`.
- **Contrast guarantees (Dark & Light)**:
  - All foreground/background text pairs (`on_*` over their container, `on_surface` / `on_surface_variant` over `surface` and `surface_container_highest`) meet **WCAG AA (`>= 4.5:1`)**.
  - Non-text UI controls (`primary`, `outline`, `error` over `surface` and `surface_container`) meet **WCAG 3:1** so tracks, focus rings, icons, and stop dots remain legible.

---

## 5. Shape & Containment

*Sources: M3 Expressive (Expanded Shape Scale, Connected Button Groups, Wave Identity) + Apple HIG (Continuous Corners, Concentricity).*

- **Continuous corners**: Grounded cards, rows, and controls use `CORNER_SMOOTHING = 0.6` (squircle easing).
- **Concentricity**: When a container tightly wraps a single inner control (e.g., toolbar around a segmented group, track around a thumb), derive the radius via `concentric(inner, inset)` / `nested(outer, inset)` so inner and outer curves share a center.
- **Grouped lists & connected button groups**:
  - `list_corners`: outer ends `16px`, inner joins `4px`.
  - `connected_corners`: outer ends `16px` (or full pill), inner joins `4px` — replacing legacy segmented buttons with M3E connected groups.
- **Wave identity shape**: Reserved for identity and expressive progress (launcher button, avatars, album art, swatches, wavy progress/sliders). App and file icons sit in circles/squircle tiles.

---

## 6. Typography & Editorial Hierarchy

*Sources: Apple HIG (Optical Sizing, Tracking, Leading) + M3 Expressive (Baseline vs. Emphasized Scale).*

- **Three families**: `Jost` (`Family::Display`) for display, headlines, and numerals; `Google Sans Flex` (`Family::Ui`) for all UI copy and labels; `JetBrains Mono` (`Family::Mono`) for code and keycaps.
- **Weight + Size + Leading as a set**: Communicate hierarchy with Regular (`400`), Medium (`500`), Semibold (`600`), and Emphatic (`650`) — no ultra-thin weights.
- **Optical tracking & inverse leading**:
  - Large display/headline/numeral styles (`size >= 18px`): negative tracking (`-0.01em` to `-0.03em`) and tight relative line-height (`<= 1.25×`).
  - Body styles (`12–14px`): neutral tracking (`0.0`) and comfortable reading line-height (`1.30–1.50×`).
  - Tiny captions/keycaps (`<= 11px`) and uppercase section labels: positive tracking (`+0.01em` to `+0.14em`).
  - Minimum legible UI size is `11px` (`TYPE_CAPTION` / `TYPE_KEYCAP`).
- **Tabular numerals**: Live clocks, timers, percentages, and system monitor counters use `.tabular()` so digits never jitter horizontally as values update.

---

## 7. Component Selection Decision Guide ("When to Use X vs. Y vs. Z")

*Sources: Apple HIG (Selection & Input, Buttons, Navigation, Disclosure) + M3 Expressive (Button Groups, Split Buttons, Lists, Progress & Loading).*

When adding any new setting, control, or view, use this decision table — never guess or default to a wide strip of connected buttons:

### Choosing a Selection / Input Control

| What the user is choosing | Use this component | Where it goes | Hard rule / anti-pattern |
| --- | --- | --- | --- |
| **On / Off** with immediate effect (Wi-Fi, Night Light, Auto-connect) | `switch` | Trailing edge of the row | Never use a checkbox for an instant system toggle |
| **Multi-select** in a list or deferred form option | `checkbox` | Leading edge of the row | Never use a switch when changes wait for a Save/Apply button |
| **2–5 short, static, mutually exclusive choices** (e.g. `Light / Dark / Auto`, `12h / 24h`, `Never / 2m / 5m / 10m / 15m`) | Connected button group (`segmented`) | Inline trailing (2–3 very short labels) or `.below()` (3–5 short labels) | **Max 5 segments** and every cell stays comfortably wide (`>= 44px`). Never stuff 6+ options or long/dynamic lists into a connected button group |
| **6+ discrete ordered steps** (e.g. long timeout/size ladders) | **Dropdown / Select menu** (compact) or **Stepped slider** (`SliderMode::Stepped`, if tactile/continuous) | Trailing control (dropdown) or `.below()` (slider with tabular readout) | Never use a 6+ button segmented bar |
| **6+ categorical or dynamic items** (Audio device, Resolution, Refresh rate, Timezone, Language, Font) | **Dropdown / Popover menu** (short labels) or **Selectable `list_group` / Drill-in subpage** (rich items with subtitles, icons, or search) | Trailing dropdown button, or row with `ChevronRight` drilling into a subpage | Never cram dynamic hardware/locale lists into segmented buttons |
| **Continuous numeric value** (Volume, Brightness, Pointer speed, Scale) | `slider` | Trailing (narrow) or `.below()` with tabular numeral readout | Always pair with a live numeric readout when precision matters |
| **Short freeform text / password** | `search_field` / `text_input` / `password_field` | `.below()` inside the form card or dialog | Use `SearchMode::Search` only when it filters results; use `SearchMode::Command` or `text_input` for plain fields |

### Choosing a Button Role

| Action intent | Tone | Rule |
| --- | --- | --- |
| Single most likely / primary commit action (Connect, Apply, Save) | `ButtonTone::Filled` | **At most one** `Filled` button per dialog, form, or toolbar |
| Secondary action (Cancel, Join, Add, Export) | `ButtonTone::Tonal` | Pair beside `Filled` or use standalone for non-hero actions |
| Low-emphasis inline action (Share, Forget, Disconnect, Reset) | `ButtonTone::Text` | Right-aligned inside expanded detail panels or dialogs |
| Irreversible / destructive action (Delete, Remove, Format, Power Off) | `ButtonTone::Destructive` | Uses `error_container` / `on_error_container` — **never** `Filled` |
| Icon-only toolbar or row action (Scan, Refresh, Back, Close) | `icon_button` | `ButtonTone::Veil` on Glass/Thick; `ButtonTone::Text` on solid surfaces |

### Choosing Navigation & Disclosure

| Complexity | Pattern | Example |
| --- | --- | --- |
| Top-level window areas (5–20 sections) | `window_sidebar` (`nav_item` + `section_header(SectionStyle::List)`) | Settings sidebar, System Monitor sidebar |
| 2–5 contextual details or actions for one row | Inline disclosure inside the same `list_group` | Expanded Wi-Fi network details, Join other network form |
| Deep configuration, multi-step editing, or long searchable lists | Drill-in subpage (`subpage_header` with back arrow) | Keyboard shortcuts, Window rules, Display arrangement |
| Blocking confirmation or credential prompt | `dialog_card` + `scrim` (`modal_overlay`) | Password prompt, destructive confirmation |
| Non-blocking quick control from the top bar | Floating `Glass` panel (`ListFill::Veil`) | Quick Settings, Notifications, Calendar/Media Centre |

### Choosing Feedback & Progress

| Situation | Pattern | Rule |
| --- | --- | --- |
| Instant hardware feedback (Volume, Brightness, Mic, Layout) | `Osd` pill | Auto-hides cleanly; determinate wave rests at 0fps when value settles |
| Background event or completion | `Toast` notification | Never steals focus; action buttons use `Tonal`/`Text` |
| Short wait (`< 5s`) | `turning_ring` / `loading_state` | Smoothly finishes its turn or fades out when done |
| Known-progress transfer/install | `wavy_progress(Determinate)` | Sculptural static wave at rest (0fps); ripples on value change; 4px gap + stop-dot |
| Unknown-duration ongoing work | `wavy_progress(Indeterminate)` | Travelling wavy window; freezes centered under `reduce_motion` |
| Empty collection | `empty_state` | Outlined icon + concise `TITLE_M` + optional `BODY_S` hint |

### Pointer Ergonomics & Iconography

- Every interactive target meets `SIZE.hit_min` (`>= 28px` long edge, `>= 22px` short edge for compact switches; standard buttons `28–44px` tall) with clear separation between adjacent controls.
- Icons come exclusively from `TritonSymbols` (`icon_s = 14`, `icon_m = 16`, `icon_l = 18`, `icon_xl = 24`); `Outlined` at rest and `Filled` for active/selected states.

---

## 8. Motion & Micro-Interactions

*Sources: Apple HIG (Designing Fluid Interfaces) + M3 Expressive (Spring Physics) + Design-Engineering Frequency Budget.*

- **Calm at rest, alive on touch**: Stationary surfaces must consume **zero continuous frames** (`is_animating() == false` after settling).
- **Frequency-based budget**:
  - **100+/day keyboard surfaces** (Launcher, Switcher, Clipboard, shortcut panels): `Motion::INSTANT` (`0ms`).
  - **Direct controls**: instant pointer-down feedback (`PRESS_SCALE = 0.97`).
  - **Pointer-summoned panels/popovers**: `Motion::ENTER` (`160ms` strong ease-out), faster `Motion::EXIT` (`110ms`). Never use `Easing::EASE_IN` or `scale(0.0)`.
- **Springs**: `Spring::SPATIAL*` and `Spring::EFFECTS*` are critically damped (`1.0`, zero overshoot) by default; `Spring::SPATIAL_EXPRESSIVE*` (`0.82–0.85`) is reserved for tactile/momentum interactions (switches, gliding active pills, drawers, flick releases) — never for color or opacity.
- **General engine primitives** (`triton_engine::Animator`): micro-interactions are composed from three general primitives rather than widget-specific hacks:
  - `anim.impulse(key, rest, velocity, spring)` — additive velocity impulse on any `Animatable` (`f32`, `(f32, f32)`, `SubtreeTransform`, `Corners`, `Rgba`), sampled via `anim.animate`.
  - `anim.phase(key, active, period, settle)` — unitless `[0.0..1.0)` cyclic phase that coasts smoothly to the next cycle boundary when `active` stops instead of snapping to `0`, settling to 0fps.
  - `anim.advance_cycle(key, settle)` — interruptible one-shot `+1.0` cycle advance.
  - Composable `MotionExt` helpers in `triton-kit` (`.cycle_rotate(...)`, `.impulse_scale(...)`) and `segmented_animated` build on these primitives.
- **Reduced motion**: Every spring/tween collapses to `Motion::REDUCED` (`<= 120ms` fade) or stays `INSTANT`, with zero continuous frames.

---

## 9. Token-Efficient 3-Tier Audit Loop

| Tier | What it checks | Cost | Location |
| --- | --- | --- | --- |
| **Tier 1: Static & Token** | Text (4.5:1) & non-text UI (3:1) contrast, tonal surface stepping, material depth hierarchy, optical tracking & leading, min type size, 4px grid, motion ceilings, no literal colors/radii/`EASE_IN`/`scale(0)` | **0 LLM tokens** (`mise run check`) | `crates/triton-design/tests/it/`, `crates/triton/tests/it/repo_rules.rs` |
| **Tier 2: Dynamic Headless** | Computed `BuiltFrame` geometry & `Animator` across all 24 shell surfaces (`triton --audit --all`) and all 21 Settings pages: 0fps idle churn, optical rail alignment, hit-target minimums, segmented ceilings, loose chip rows, unwrapped long text, text overlap, Demo + Worst-Case bounds, reduced-motion settle | **0 LLM tokens** (`mise run check` / `triton --audit --all`) | `crates/triton-engine/src/audit.rs`, `crates/triton/tests/it/design_audit.rs` |
| **Tier 3: Targeted Visual** | Offscreen `--snap` of only the 1–3 surfaces actively being refined; every visual catch is promoted into Tier 1 or Tier 2 | Minimal tokens | `mise run snap -- target/snap.png --surface <role>` |

# Triton HIG — Patterns & Component Selection

Choose components by **user intent**, not by habit. Every row maps to `triton-kit` — and marks known gaps where a component does not exist yet so you don’t fake it with a bad substitute.

---

## 1. Selection & Input

| User intent | Pattern / `triton-kit` | Placement & guidance |
| --- | --- | --- |
| **Instant On / Off** (Wi-Fi, Night Light, Auto-connect) | `switch` | Trailing edge of `list_row`. Immediate effect — no Save button. |
| **2–5 short, static, mutually exclusive options** (`Light / Dark / Auto`, `12h / 24h`) | `segmented` / `segmented_animated` | Trailing (2–3 very short labels) or `.below()` (3–5). Keep cells comfortably wide; stop at 5. |
| **2 independent filter toggles** (e.g. Tree + All users) | `chip` (`ChipKind::Filter`) / `chip_strip` | Avoid long rows of loose chips for mutually exclusive choice — use `segmented` or a dropdown. |
| **6+ discrete ordered steps** (long timeout/size ladders) | `slider` (`SliderMode::Stepped`) or Dropdown *(gap)* | `.below()` with `.tabular()` readout. Don’t stuff 6+ options into `segmented`. |
| **6+ categorical or dynamic items** (Audio device, Resolution, Timezone, Font) | `menu` (short list) or selectable `list_group` / drill-in subpage (rich items, search) | Never cram dynamic hardware/locale lists into `segmented`. *(Kit gap: dedicated `dropdown` / `select` trigger+popover.)* |
| **Multi-select or deferred form option** | *(Kit gap: `checkbox`)* | Leading edge of row when changes wait for Save/Apply. |
| **Continuous numeric value** (Volume, Brightness, Scale) | `slider` or `wavy_slider` | Pair with a `.tabular()` readout when precision matters. |
| **Freeform text, search, or password** | `text_input`, `search_field`, `password_field` | Use `SearchMode::Search` only when it filters results. |

---

## 2. Actions & Emphasis

| Intent | `triton-kit` | Rule |
| --- | --- | --- |
| Primary commit (Connect, Apply, Save) | `button` (`ButtonTone::Filled`) | At most **one** `Filled` button per dialog, form, or toolbar. |
| Secondary action (Cancel, Join, Add) | `button` (`ButtonTone::Tonal`) | Pair beside `Filled` or use standalone for non-hero actions. |
| Low-emphasis inline action (Forget, Reset) | `button` (`ButtonTone::Text`) | Right-aligned inside detail panels or dialogs. |
| Irreversible / destructive (Delete, Format, Power Off) | `button` (`ButtonTone::Destructive`) | Uses `error_container` — never `Filled`. Confirm only genuinely irreversible actions. |
| Icon-only toolbar or row action | `icon_button` | `ButtonTone::Veil` on `Glass`/`Thick`; `ButtonTone::Text` on solid surfaces. |
| Quick-toggle hardware tile (Quick Settings) | `toggle_tile` | Pair icon + label + optional live sublabel; keep grids balanced. |

---

## 3. Navigation, Grouping & Disclosure

| Complexity | Pattern / `triton-kit` | Example |
| --- | --- | --- |
| Top-level window areas (5–20 sections) | `window_sidebar` (`nav_item`, `section_header(SectionStyle::List)`) + `page_heading` | Settings, System Monitor |
| Related settings or items | `list_group` + `list_row` (`ListFill::Container` / `Raised` / `Veil`) | Settings sections, device lists |
| 2–5 contextual details for one row | Inline disclosure inside the same `list_group` | Expanded Wi-Fi details, Join network *(Kit gap: reusable `disclosure_row`)* |
| Deep config, multi-step edit, or searchable list | Drill-in subpage (`page_heading` with back button) | Shortcuts, Window rules, Displays |
| Dense tabular metrics | `table_header` + `table_row`, `area_chart`, `chart_card` | System Monitor processes & graphs |
| Blocking confirmation or credentials | `modal_overlay` + `dialog_card` / `confirm_dialog` + `scrim` | Password prompt, destructive confirm |
| Non-blocking top-bar panel | `panel` / `island` (`Material::Glass`, `ListFill::Veil`) | Quick Settings, Notifications, Centre |

---

## 4. Feedback, Progress & Empty States

| Situation | Pattern / `triton-kit` | Guidance |
| --- | --- | --- |
| Instant hardware feedback (Volume, Brightness, Layout) | OSD `island` + `wavy_progress` | Auto-hides cleanly; rests at 0fps when settled. |
| Background event or completion | `toast_card` | Never steals focus; actions use `Tonal`/`Text`. |
| Short wait (`< 5s`) | `loading_state` / `wavy_ring` | Finishes smoothly or fades out when done. |
| Known-progress transfer/install | `wavy_progress(Determinate)` | Static sculptural wave at rest (0fps); ripples on change. |
| Unknown-duration ongoing work | `wavy_progress(Indeterminate)` | Freezes cleanly under `reduce_motion`. |
| Empty collection | `empty_state` | Outlined `TritonSymbols` icon + concise `TITLE_M` + optional `BODY_S` hint. |

---

## 5. Known Kit & Engine Gaps

Track real missing building blocks here so agents recognize them instead of inventing surface-local workarounds. Delete an entry as soon as the primitive lands and callers are migrated:

- **`triton-kit`: `dropdown` / `select`** — trigger button + anchored `menu` popover for 6+ categorical choices.
- **`triton-kit`: `checkbox`** — multi-select / deferred-save boolean control.
- **`triton-kit`: `tooltip`** — delayed first hover, instant subsequent hovers (`0ms` swap across adjacent controls).
- **`triton-kit`: `disclosure_row`** — standardized expandable list row with animated chevron and aligned detail rail.
- **`triton-engine`: anchored overlay placement** — automatic viewport-clamped positioning relative to a trigger key so popovers/menus don’t hand-roll coordinates.
- **`triton-engine`: scroll-edge fade** — soft top/bottom gradient mask when scrollable content passes beneath floating chrome.

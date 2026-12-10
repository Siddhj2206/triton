# Triton HIG — Layering & Promotion ("What Goes Where")

Triton’s four UI crates depend strictly one way: **`triton-design` → `triton-engine` → `triton-kit` → `triton`** (with `triton-services` beside them, never drawing). Keeping each layer clean is what lets new surfaces ship fast without copy-pasting hacks.

---

## 1. Where New Code Belongs

| Crate | Owns | Promote here when… |
| --- | --- | --- |
| **`triton-design`** | Pure tokens, scales, curves, contrast/geometry math (zero deps). | A color role, radius, spacing step, type style, material spec, or spring is shared across crates or theme generators. |
| **`triton-engine`** | General rendering, layout, input, focus, scroll, and animation *mechanisms* (style-agnostic). | 2+ `triton-kit` widgets fake a capability with workarounds, OR a surface is writing raw coordinate math, manual hover/dismiss timers, focus trapping, or custom animation bookkeeping. |
| **`triton-kit`** | Styled HIG components that ship great defaults and handle edge cases invisibly (state layers, focus ring, keyboard nav, reduced motion). | A styled UI pattern appears in **2+ surfaces** (Rule of 2), OR it is a canonical HIG pattern from `patterns.md`, OR an existing kit control looks awkward in a common role and needs a proper variant/redesign. |
| **`triton` (surfaces)** | Domain state, composition, layout, and surface-specific personality. | It is specific to one surface’s domain or layout and composes existing `triton-kit` + `triton-design` pieces cleanly. |

---

## 2. The Workaround Smell Test (Stop-the-Line)

While building a feature or fixing a bug in `crates/triton/src`, **pause** if you catch yourself doing any of these:

1. **Hand-rolling interactive boxes** (`box_().on_click(...)` + manual `.hover_bg()` / `.press_scale()`) for something that looks like a button, row, tab, dropdown, or toggle.
2. **Writing raw layout/overlay math** (`.absolute().inset_xy(...)` with manual viewport clamping) for a popover, menu, or tooltip.
3. **Managing widget-level timers or state-machine boilerplate** (hover delays, focus restoration, click-outside dismissal) inside a surface’s `update()`.
4. **Adding an allowlist exception** in `repo_rules.rs` for a literal color, radius, font, or shadow.
5. **Stacking awkward controls** (e.g. 6 segmented buttons, a row of 4+ loose toggleable chips) because the right component isn’t in `triton-kit` yet.

When any of these fire:
- **Small & clear:** build or extend the `triton-kit` / `triton-engine` primitive now, then use it cleanly in the surface.
- **Larger design call:** don’t quietly bury a hack — surface it as a **System Gap** (or open a GitHub issue) so it can be designed properly.

---

## 3. Rule of 2 & Migration Sweeps

- **First occurrence:** A domain-specific composition can live in its surface file.
- **Second occurrence:** Extract it to `triton-kit` (or `triton-engine` if it’s a mechanism) and migrate both callers.
- **When a new primitive lands:** Check `mise run design-report` for existing surfaces still using the old workaround, and migrate them (in the same PR or a linked follow-up issue) so old patterns don’t rot alongside new ones. Update `docs/hig/patterns.md` so future work discovers it immediately.

# Triton HIG — Design Audit & Verification

Triton splits verification into **boring mechanical laws** (automated, 0 LLM tokens, fixed cap) and **taste + architecture review** (human/agent judgment, on demand).

---

## 1. Automated Laws (Blocking in `mise run check`)

These run on every change with zero LLM tokens and never test visual taste:

- **Static & token laws** (`triton-design` tests, `clippy.toml`, `repo_rules.rs`):
  - WCAG contrast (`4.5:1` text, `3:1` non-text), monotonic tonal surface stepping, optical type tracking/leading, 4px grid, motion ceilings.
  - Crate layering (`design → engine → kit → triton`) and token boundaries (no literal colors, radii, raw `FontSpec::ui/display/mono`, raw `.blur_behind()`, `Easing::EASE_IN`, or `scale(0.0)` in surfaces).
- **Runtime physics laws** (`triton-engine::audit` + `design_audit.rs` — **4 universal checks only**):
  1. **Bounds & overflow:** finite, non-negative rects; no unclipped viewport overflow (Demo + Worst-Case).
  2. **Calm at rest:** settled surfaces reach `!is_animating()` (normal + `reduce_motion`).
  3. **No overlapping visible text** in the same clip context.
  4. **Pointer ergonomics:** interactive targets meet `SIZE.hit_min`.

### The 4-Gate Admission Rule (Preventing Test Sediment)
Before adding **any** new automated check (static or runtime), it must pass all four gates:
1. **Law, not taste:** Breaking it is *always* a bug on *every* surface (including expressive ones). If *"sometimes it’s fine"*, keep it in the HIG, never in CI.
2. **API / Clippy first:** If narrowing an API, deleting a footgun, or adding a `clippy.toml` entry prevents it, do that instead of writing a test.
3. **Widget-agnostic:** Never sniff internal `NodeKey` names, magic pixel guesses (`rect.w > 400`), or specific surface layouts.
4. **Low-exception cap:** If a check accumulates more than a handful of allowlist exceptions, generalize or delete it.

---

## 2. Pre-Flight Check (Before Building New UI)

Before writing a new surface or major view, spend 30 seconds answering:
1. **Dial:** Calm Utility or Expressive Shell? (`foundations.md`)
2. **Patterns:** Which `triton-kit` components match each user intent? Are any marked as a gap? (`patterns.md`)
3. **Layering:** Does this need a new `kit` component or `engine` primitive rather than a surface workaround? (`layers.md`)

---

## 3. Retroactive Design & Gap Audit (On Demand)

Use this workflow to audit existing surfaces, evolve the design system, and catch workarounds without reading the whole repo:

1. **Run the non-blocking smell report (0 tokens):**
   ```sh
   mise run design-report
   ```
   This surfaces hotspots across all crates: surfaces with high raw-engine interactive/overlay counts, `repo_rules.rs` allowlist entries, low-usage `triton-kit` exports, and dense interactive sibling clusters.
2. **Snap only the relevant surfaces:**
   ```sh
   mise run snap -- target/snap --surface <role> --variant dark --variant light
   ```
   Inspect the rendered PNGs (Demo + `--data worst` when testing text/layout resilience) alongside the surface code.
3. **Critique across 4 lenses:**
   - **Coherence & Hierarchy:** Right expression dial, material/surface tier, optical rails, type scale, and negative space?
   - **Pattern Fit:** Right control for the intent? Any awkward compositions (e.g. rows of toggleable buttons that need a better component)?
   - **Craft & Motion:** Frequency budget respected, press/hover/focus crisp, edge cases handled?
   - **System Gaps:** What was missing in `triton-kit` or `triton-engine`? What workaround can be deleted by promoting a primitive?
4. **Output in 3 clean buckets:**
   - **Local polish** — `| Before | After | Why |` table for surface-level fixes.
   - **Kit gaps / redesigns** — `| Component | Problem / Callers | Proposed Kit Design |`
   - **Engine gaps** — `| Primitive | Workarounds it replaces | Proposed Engine API |`

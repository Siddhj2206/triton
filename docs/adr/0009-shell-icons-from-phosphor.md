# 0009. Shell icons from Phosphor

Status: accepted, December 2026.

## Context

Triton draws its own glyphs (status, controls, tiles, transport, settings) from
Material Symbols Rounded, pinned at weight 500 and optical size 24 and baked into
"Triton Symbols" and "Triton Symbols Filled" by `dev/fonts/build.py`. They are
used at 14 to 20, where the 24 drawings get busy, and they read as stock
Android rather than as Triton. App icons are a separate matter: they come from
the icon theme (MoreWaita) and are not part of this decision.

The `IconSets` board compares nine sets on the same 32 shell glyphs, at 16 and
20, outlined and filled, and on the bar and Quick Settings tiles. A set had to
have outline and filled drawn as a pair (filled is how Triton marks on and
selected), cover every glyph the shell uses, and be MIT or Apache so it can be
built into the font.

## Decision

- **Phosphor** (MIT) replaces Material Symbols for the shell's glyphs.
  - Bold at 16 and under (bar, status pill, inline).
  - Regular at 20 and over (tiles, rows, buttons, OSD).
  - Fill for on, selected and current, at any size.
- The fonts keep their names and the engine keeps drawing icons as one
  character of a font. `dev/fonts/build.py` builds them from Phosphor's published fonts
  instead of instancing Material Symbols; `icons.txt` and the `Icon` enum keep
  Triton's names and map each to a Phosphor glyph.
- Weather condition glyphs are taken from Phosphor's cloud, sun, rain, snow,
  lightning and moon icons.

## Alternatives

- **Pierre** (`pierrecomputer/icons`, Apache-2.0, v2 beta) is the look Sid
  likes best: each size is drawn on its own at 12, 16 and 24, with outline,
  fill and duo styles. It is made for a code-review app and lacks 18 of the
  32 shell glyphs (Wi-Fi, Bluetooth, volume, mute, battery, power, play, pause,
  next, keyboard, display, apps, weather, coffee, fingerprint). Kept for later:
  if the missing glyphs get drawn in its style, Pierre can replace Phosphor
  through the same font build, with no change to the code that uses icons.
- **MingCute** (Apache-2.0): complete and very soft; reads toy-like beside Jost.
- **Fluent** (MIT): the best small sizes, but looks like Windows.
- **Remix** (Apache-2.0): complete but squarer than the rest of Triton.
- **Tabler**, **Hugeicons**, **Solar**: missing filled styles or glyphs, or
  CC-BY.

## Consequences

- One font build swap changes every shell glyph; no surface code changes beyond
  the weight rule (Bold below 20) if the engine needs a third font for it.
- Phosphor's licence goes into `crates/triton-design/fonts/licenses/` with the
  others.

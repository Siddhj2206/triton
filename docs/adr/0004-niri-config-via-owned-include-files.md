# 0004. niri is configured through generated include files that triton owns

Status: accepted, November 2026 (implemented in `crates/triton/src/niri_config.rs`).

## Context

The settings app exists so users never hand-edit niri's or triton's config. But `config.kdl` is a hand-written file full of comments, and people will keep editing it. Options: edit `config.kdl` in place with the `kdl` crate's v2 document model (it round-trips comments and formatting), regenerate the whole file from a typed model (loses comments), or write files we own and `include` them. niri's own config crate is not published, so reusing its typed model is not an option. niri supports top-level `include` since 25.11, merges positionally, watches included files and live-reloads, supports `~` paths and `optional=true` since 26.04, and `niri validate -c <file>` checks a config. Dux already uses this scheme (`~/.config/niri/dms/*.kdl`).

## Decision

Triton writes `~/.config/niri/triton/*.kdl`, one file per topic (binds, window rules, layer rules, colors) behind an `index.kdl`, and adds two lines to the user's `config.kdl`: `include optional=true "triton/index.kdl"` at the end, and `include optional=true "triton/window-rules.kdl"` (Triton's default window rules: blur, the Settings window's size) at the top. Those two lines are the only write the user's file ever gets (`niri_config::install`); every later change, the settings window's included, regenerates files under `triton/`, which niri watches and reloads. The renders are deterministic, so there is no staged validate, swap and rollback; `niri validate -c` checks a render during development. Triton's own `config.kdl` is edited by patching the parsed document, so comments survive.

## Consequences

- The user's file is touched once and reversibly; our files are regenerated freely.
- Includes are positional and ours is last, so Triton's settings win over earlier hand-written values, and values written after the include win over Triton's.
- Triton's default window rules are included first, so any window rule the user writes wins over them. Window rules set on the Windows page are settings, and come last with the rest.
- niri's semantics are not re-implemented, and each change is one atomic rename.
- Requires niri 26.04 or later for `optional=true`.

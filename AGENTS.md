# Triton

A desktop shell for the niri compositor, built on a 4-layer Rust stack: `triton-design` (zero-dep tokens), `triton-engine` (SCTK + EGL/GLES3 + Taffy), `triton-kit` (shared Material 3 Futura components), and the shell binaries, with `triton-services` (system integrations over D-Bus and friends; no UI) beside them. Architecture and design references live in `docs/adr/`, `docs/design-spec.md`, `docs/roadmap.md`, and `docs/rust-conventions.md`.

Before working on any surface or component, open its design board in `../callisto/references/<Name>.dc.html` and look at it rendered, then read the QML that implements it (`../callisto/shell/triton/surfaces/`, `patterns/`, `tokens/Metrics.qml`) and `../callisto/docs/design/surfaces/`. `../callisto` is read only. Build what they show, and compare your snapshot with them side by side before calling it done. A summary such as `docs/design-spec.md` is not a substitute.

Before writing UI code, read `docs/engine-guide.md`: the engine's mental model, animation, transforms (incl. rotation), gradients, vector paths, performance rules and headless testing. Its examples are doctests, so they match the current API.

## Development loop

Everything runs through mise. Run `mise tasks` to see the full list.

| Task | What it does |
|---|---|
| `mise run setup` | One time: installs native libraries with `nx` (the nix frontend; Fedora Atomic has no -devel packages) |
| `mise run build` | Build all crates |
| `mise run check` | fmt check, clippy with `-D warnings`, tests. Must pass before you call work done |
| `mise run dev` | Launch `triton --real-services` inside an isolated nested-niri child session (`target/nested-niri`; scratch `HOME`/`XDG_*`, private `XDG_RUNTIME_DIR`, `GSETTINGS_BACKEND=memory`, `unset NIRI_SOCKET`) — live niri IPC and `triton/*.kdl` live-reload stay strictly inside the child. System services (Wi-Fi, audio, power) are simulated there (`TRITON_FAKE_SERVICES=1`), so nothing reaches the real machine; the lock screen takes the password `triton` there |
| `mise run dev:showcase` | Same isolated session running the `triton-kit` showcase gallery |
| `mise run msg -- ...` | Forward `triton msg` to the nested session's private socket (`target/nested-niri/runtime/triton.sock`) — e.g. `mise run msg -- status`, `mise run msg -- osd volume 70` |
| `mise run snap -- <args>` | Headless `triton` snapshot: `mise run snap -- target/snap --surface all`, `--tree <path|->`, `--script <file>`, `--surface`, `--variant`, `--mode`, `--osd`, `--reveal`, `--scale`, `--size`, `--reduce-motion`, `--transparent`, `--composite` (the whole output: the surface in place over the Bar) |

`cargo run -p triton-services --example probe` reads the real hardware without changing anything.

Never run triton directly against the real session. It would collide with the user's running shell and could touch the real `~/.config/niri`. The nested session keeps every write — including `--real-services` `gsettings` calls — inside `target/nested-niri`. For millisecond offscreen iteration without a compositor, use the headless flags: `triton --snap out.png --surface osd`, `triton --tree - --mode pinned`, `triton --script events.json --snap out.png` (always the fake dev backend).

Native libraries: install with `nx add <pkg>`. nx provides libraries but not their pkg-config files, so add a link-only `.pc` file to `dev/pkgconfig/` when a crate probes for one. `mise.toml` sets `PKG_CONFIG_PATH` and `LIBRARY_PATH`.

## Agent skills

### Issue tracker

Issues live in GitHub Issues for Siddhj2206/triton, used through the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Default vocabulary: needs-triage, needs-info, ready-for-agent, ready-for-human, wontfix. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

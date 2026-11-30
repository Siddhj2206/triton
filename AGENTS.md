# Triton

A desktop shell for the niri compositor, in Rust. It means to be a complete daily
shell without being bloated: if GNOME Shell or `gnome-control-center` does it and
niri does not, Triton does it; if a GNOME app does it, Triton does not.

Layers, one way only: `triton-design` (tokens) → `triton-engine` (Wayland + GLES3
UI) → `triton-kit` (shared components) → `triton` (the shell, lock and login
screen), with `triton-services` (D-Bus, Wayland and other integrations; no UI)
beside them.

| Read | For |
|---|---|
| `docs/roadmap.md` | what exists and what is next |
| `docs/design-spec.md` | what each surface does, and the design decisions |
| `docs/engine-guide.md` | before writing UI code; its examples are doctests |
| `docs/rust-conventions.md` | how the code is written |
| `docs/adr/`, `GLOSSARY.md` | decisions and terms |

## Design

Before building or changing a surface, look at its board in `design/boards/`
rendered, and compare your snapshot with it side by side before calling it done.
`docs/design-spec.md` wins where it differs from a board.

## Development

Everything runs through mise (`mise tasks` lists it).

| Task | What it does |
|---|---|
| `mise run setup` | Once: native libraries through `nx` (Fedora Atomic has no -devel packages) |
| `mise run check` | fmt, clippy with `-D warnings`, tests. Must pass before work is done |
| `mise run dev` | `triton --real-services` in an isolated nested niri (`target/nested-niri`): scratch `HOME` and `XDG_*`, private runtime directory and settings. System services are simulated there; the lock screen takes the password `triton` |
| `mise run msg -- ...` | `triton msg` to that session |
| `mise run snap -- <dir> --surface <name>` | headless PNG of a surface; `--help` lists the other flags |

Never run `triton` against the real session: it would collide with the running
shell and could touch the real `~/.config/niri`. `cargo run -p triton-services
--example probe` reads the real hardware without changing anything.

Native libraries: `nx add <pkg>`. nx gives no pkg-config files, so add a
link-only `.pc` to `dev/pkgconfig/` when a crate probes for one.

Issues are in GitHub (`Siddhj2206/triton`, through `gh`).

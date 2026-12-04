# Triton

A desktop shell for niri, in Rust, meant to replace dux-shell (DMS) as Sid's
daily shell. Scope: if GNOME Shell or GNOME Settings does it and niri does not,
Triton does it; if a GNOME app does it, Triton does not. Triton has its own look
(Material 3 Futura, `design/boards/`) and is built only for niri.

## How to work

The goal is a shell Sid can use every day, soon. Work through the
daily-driver checklist in `docs/roadmap.md`, top to bottom.

1. **Pick the top open item** in `docs/roadmap.md`. Don't build things that
   aren't on the list without asking.
2. **Read how the references do it before writing code.** `docs/references.md`
   gives the files to read in GNOME Settings, GNOME Shell, dux-shell, niri and
   callisto (Sid's earlier QuickShell Triton) for each area. Copy GNOME's behaviour (what the setting offers, the
   defaults, how editing works, confirm and revert) and dux-shell's niri
   integration (which file it writes, which niri IPC call it makes). Design
   only what neither of them covers.
3. **Look.** If `design/boards/` has a board for the surface, follow it, with
   `docs/design-spec.md` winning where they differ. If there is no board,
   build it from `triton-kit` components the way the existing Settings pages
   and panels are built. A missing board is never a reason to wait.
4. **Build the whole thing end to end, at its smallest:** a setting must
   change what niri or the system really does, persist, and survive a restart.
   A page that only displays values is not done.
5. **Check:** `mise run check` passes, and you have seen it work in
   `mise run dev` (or on the real session for hardware such as displays,
   fingerprint and touchpad; say so if you could not).
6. **Tick the item** in `docs/roadmap.md` and commit on `master`.

Rules:

- **Work on `master`.** No branches, worktrees or PRs. One commit per finished
  item, message `area: what changed` in lowercase.
- **Basics before polish.** No animation tuning, pixel matching or refactors
  while an item in sections 1 to 4 of the roadmap is open, unless the item needs it.
- **The engine and kit change only when an item needs them**, in the same
  commit. Engine gaps you can't fix right away go in `docs/engine-requests.md`.
- **Don't re-plan.** Don't add phases, audits or new planning documents.
  Update the checklist in place.

## Layers

`triton-design` (tokens) → `triton-engine` (Wayland + GLES3 UI) →
`triton-kit` (components) → `triton` (shell, `triton lock`, `triton greeter`),
with `triton-services` (D-Bus, Wayland and other integrations, no UI) beside
them. Dependencies go one way only.

| Read | For |
|---|---|
| `docs/roadmap.md` | the daily-driver checklist: what exists, what is next |
| `docs/references.md` | where GNOME, dux-shell and niri do each thing |
| `docs/design-spec.md` | sizes, materials, motion, and how built surfaces behave |
| `crates/triton-engine/GUIDE.md` | before writing UI code; its examples are doctests |
| `docs/rust-conventions.md` | how the code is written |
| `docs/adr/`, `GLOSSARY.md` | decisions and terms |

## Development

Everything runs through mise (`mise tasks` lists it).

| Task | What it does |
|---|---|
| `mise run setup` | Once: native libraries through `nx` (Fedora Atomic has no -devel packages) |
| `mise run refs` | Clone or update the reference sources into `refs/` (gitignored) |
| `mise run check` | fmt, clippy with `-D warnings`, tests. Must pass before a commit |
| `mise run dev` | `triton --real-services` in an isolated nested niri (`target/nested-niri`): scratch `HOME` and `XDG_*`, private runtime directory and session bus. The lock screen takes the password `triton` |
| `mise run msg -- ...` | `triton msg` to that session |
| `mise run snap -- <dir> --surface <name>` | headless PNG of a surface; `--help` lists the other flags |
| `mise run install` | release build, then installs to `/usr/local` (sudo) for the real session |

Don't run a dev build against Sid's real session: it would fight the running
shell and write to the real `~/.config/niri`. The real session runs the
installed build ("Run it for real" in `docs/roadmap.md`). `cargo run -p triton-services --example
probe` reads the real hardware without changing anything.

Native libraries: `nx add <pkg>`. nx gives no pkg-config files, so add a
link-only `.pc` to `dev/pkgconfig/` when a crate probes for one.

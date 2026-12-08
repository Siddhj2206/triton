# Triton

A desktop shell for niri, in Rust: Sid's daily shell. Work items are tracked on
the shared GitHub Project ("Mercury Stack") and `docs/roadmap.md`.

## Stack boundaries

- **Triton (this repo)** — graphical desktop/UI layer: shell, panel, launcher, notifications, greeter, lock screen, OOBE/installer UI, settings, and system monitor.
- **`mercury` (`../mercury`)** — immutable bootc base OS: kernel, drivers, boot/Secure Boot, systemd services, portals, and OS plumbing.
- **`nx` (`../nx`)** — unprivileged user package manager (`nixpkgs-unstable`).

## Workflow & rules

- `mise run check` (fmt, clippy, tests) must pass before a commit. Commit
  subjects are `area: what changed`.
- Work on feature branches targeting `main`. Every push to `main` is a release
  (`.github/workflows/ci.yml`), so `main` moves only by merging PRs that pass CI.
- `mise run dev` runs the shell in an isolated nested niri. Never run a dev
  build against the real session or write the real `~/.config/niri`.
- `triton init` and `dist/install.sh` must keep working on mutable and
  image-based distros: no -devel packages, nothing that assumes a writable
  `/usr`, and never replace a file the user or an image wrote.

# Triton

A desktop shell for niri, in Rust: Sid's daily shell. Live work items and
roadmap tracking live on the **[Project Solstice](https://github.com/orgs/projectsolstice/projects/1)**
GitHub Project and repository Issues (vision and known risks in `docs/roadmap.md`).

## Stack boundaries

- **Triton (this repo)** — graphical desktop/UI layer: shell, panel, launcher, notifications, greeter, lock screen, OOBE/installer UI, settings, and system monitor.
- **`mercury` (`../mercury`)** — immutable bootc base OS: kernel, drivers, boot/Secure Boot, systemd services, portals, and OS plumbing.
- **`kuiper` (`../kuiper`)** — unprivileged user package manager (`nixpkgs-unstable`, CLI shortcut `kpx`).

## Workflow & rules

- `mise run check` (fmt, clippy, tests) must pass before a commit. Commit
  subjects are `area: what changed`.
- Work on feature branches targeting `main`. Every push to `main` is a release
  (`.github/workflows/ci.yml`), so `main` moves only by merging PRs that pass CI.
- **Issue tracking**: Open Triton bugs/features as GitHub Issues in this repo
  (or in `mercury` with `cross-repo` + sub-issues when spanning repos). Link
  `Closes #<n>` in PRs so **Mercury Stack** auto-updates; do not duplicate live
  checklists in markdown.
- `mise run dev` runs the shell in an isolated nested niri. Never run a dev
  build against the real session or write the real `~/.config/niri`.
- `triton init` and `dist/install.sh` must keep working on mutable and
  image-based distros: no -devel packages, nothing that assumes a writable
  `/usr`, and never replace a file the user or an image wrote.

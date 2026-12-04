# Triton

A desktop shell for niri, in Rust: Sid's daily shell. Work items are in
`docs/roadmap.md`.

- `mise run check` (fmt, clippy, tests) must pass before a commit. Commit
  subjects are `area: what changed`.
- Work on `dev` (or a branch off it). Every push to `master` is a release
  (`.github/workflows/ci.yml`), so `master` moves only by merging a `dev` that
  CI has passed.
- `mise run dev` runs the shell in an isolated nested niri. Never run a dev
  build against the real session or write the real `~/.config/niri`.
- `triton init` and `dist/install.sh` must keep working on mutable and
  image-based distros: no -devel packages, nothing that assumes a writable
  `/usr`, and never replace a file the user or an image wrote.

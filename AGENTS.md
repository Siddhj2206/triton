# Triton

A desktop shell for niri, in Rust: Sid's daily shell. Work items are in
`docs/roadmap.md`.

- `mise run check` (fmt, clippy, tests) must pass before a commit. Commit on
  `master` as `area: what changed`.
- `mise run dev` runs the shell in an isolated nested niri. Never run a dev
  build against the real session or write the real `~/.config/niri`.

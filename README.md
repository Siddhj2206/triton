# Triton

A desktop shell for the [niri](https://github.com/YaLTeR/niri) compositor, written in Rust: bar, launcher, quick settings, notifications, settings, lock and login screens. It is in development and has not yet been used as a daily session.

It needs niri 26.04 or later. `triton doctor` checks that and the rest of what it counts on.

## Install

```sh
mise run setup     # once: native libraries
mise run install   # release build, then installs to /usr/local (sudo)
systemctl --user daemon-reload
systemctl --user enable triton.service
```

To switch from another shell and back, see "Run it for real" in `docs/roadmap.md`.

The PAM file in `dist/` is written for Fedora. For the login screen, see `dist/greetd/`.

## Develop

```sh
mise run dev       # the shell in a nested niri, with simulated hardware
mise run check     # format, lint, test
mise run refs      # reference sources (GNOME, dux-shell, niri) into refs/
```

`AGENTS.md` has the rules for working on it; `crates/triton/tests/repo_rules.rs` checks the rest.

# Triton

A desktop shell for the [niri](https://github.com/YaLTeR/niri) compositor, written in Rust: bar, launcher, quick settings, notifications, settings, lock and login screens. It is in development and has not yet been used as a daily session.

It needs niri 26.04 or later.

## Install

```sh
mise run setup     # once: native libraries
mise run install   # release build, then `sudo sh dist/install.sh`
systemctl --user daemon-reload
systemctl --user enable triton.service
```

The PAM file in `dist/` is written for Fedora. For the login screen, see `dist/greetd/`.

## Develop

```sh
mise run dev       # the shell in a nested niri, with simulated hardware
mise run check     # format, lint, test
```

`AGENTS.md` lists the layers and the documents to read.

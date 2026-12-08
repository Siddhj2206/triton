# Triton

A desktop shell for the [niri](https://github.com/YaLTeR/niri) compositor, written in Rust: bar, launcher, quick settings, notifications, settings, lock and login screens.

It needs niri 26.04 or later. `triton doctor` checks that and the rest of what it counts on.

## Install

Every commit to `master` is a [release](https://github.com/projectsolstice/triton/releases/latest): a binary for x86-64 Linux with the files it installs. It works the same on mutable distros and image-based ones (Fedora Atomic, bootc), where `/usr/local` and `/etc` are writable.

```sh
curl -LO https://github.com/projectsolstice/triton/releases/latest/download/triton-x86_64-linux.tar.zst
tar -xf triton-x86_64-linux.tar.zst && cd triton-x86_64-linux
sudo sh install.sh     # under /usr/local; or `sh install.sh` for ~/.local, no root
triton init            # as yourself: niri config, theming, the service
```

Then log out and into niri. `triton init` is safe to run again, and only adds:

- **niri:** a `config.kdl` if you have none, or if it is still the default niri wrote for itself (kept beside it). Triton's starter is thin: it includes `triton/base.kdl`, Triton's window-management keys and layout, which the shell rewrites at every start, so defaults follow Triton's updates and your file holds only your own settings. An existing config gets two include lines and nothing else.
- **theming:** GTK 4 apps follow the wallpaper's colours; GTK 3 through adw-gtk3, Qt through qt6ct (init makes its folder and sets `QT_QPA_PLATFORMTHEME` in `environment.d` unless something already does).
- **the service:** enables `triton.service` with niri. `triton init --replace` masks other shells (DMS, waybar, mako...).

To switch back: `systemctl --user disable triton.service`, unmask your old shell, and remove the `triton/` include lines from `~/.config/niri/config.kdl`.

For the login screen, see `dist/greetd/`.

### Images and packages

Install with `PREFIX=/usr` (and `DESTDIR` for a staged build), then

```sh
triton init --root "$DESTDIR"   # or --root / in a Containerfile
```

writes the seed for new accounts in `/etc/skel/.config` (the starter niri config and Triton's files, binds included), enables the service for every user, and points Qt at qt6ct. It needs no session. `--niri-config FILE` starts from the image's own niri config instead of Triton's starter.

## Develop

Any distro: install [mise](https://mise.jdx.dev) and a C compiler (`gcc`; on an image-based system use a toolbox or layer it). No -devel packages: Triton links only libxkbcommon and PAM, which every desktop has at runtime.

```sh
mise run setup     # once: link names for the host's libraries, the commit hook
mise run dev       # the shell in a nested niri, with simulated hardware
mise run check     # format, lint, test (what CI runs)
mise run install   # release build into /usr/local, then `triton init`
mise run refs      # reference sources (GNOME, dux-shell, niri) into refs/
```

Work on `dev` or a feature branch; merging to `master` releases. `AGENTS.md` has the rules; `crates/triton/tests/it/repo_rules.rs` checks the rest.

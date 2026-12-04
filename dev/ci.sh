#!/bin/sh
# What CI runs, in a Fedora container. Also runs locally, from the repo root:
#
#   podman run --rm -v "$PWD:/src:Z" -w /src -e CARGO_TARGET_DIR=/tmp/target \
#       registry.fedoraproject.org/fedora:45 sh dev/ci.sh
set -eu

dnf install -y --setopt=install_weak_deps=False \
    gcc curl git-core dbus-daemon libxkbcommon-devel pam-devel \
    wayland-devel mesa-libEGL mesa-libGLES mesa-dri-drivers

# The toolchain mise.toml names.
rust=$(sed -n 's/^rust = { version = "\([0-9.]*\)".*/\1/p' mise.toml)
curl -sSf https://sh.rustup.rs |
    sh -s -- -y --profile minimal --default-toolchain "$rust" -c rustfmt -c clippy
. "$HOME/.cargo/env"

# The pushed commit's subject is `area: what changed`.
git log -1 --format=%B > /tmp/commit-msg && sh dev/hooks/commit-msg /tmp/commit-msg

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
# polkit's agent registers for a login session, which a container has not.
export XDG_SESSION_ID=1
cargo test --workspace --all-targets --locked --no-fail-fast
cargo test --workspace --doc --locked

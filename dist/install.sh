#!/bin/sh
# Install a built triton, on any distro. From a release tarball:
#
#   sudo sh install.sh            # system-wide, under /usr/local
#   sh install.sh                 # just you, under ~/.local, no root
#
# From a checkout, `mise run install` builds and runs it. Then, as yourself:
#
#   triton init                   # niri config, theming, the service
#
# On image-based distros (Fedora Atomic, bootc) /usr/local and /etc are
# writable, so the system-wide install needs no layering. Image and package
# builds set PREFIX=/usr and DESTDIR, then run `triton init --root "$DESTDIR"`.
#
#   sh install.sh [path/to/triton]
#
# PREFIX, DESTDIR and PAMDIR (default /etc/pam.d) choose where; PAM_STACK
# (fedora, debian or arch) names the PAM stack instead of looking for one.
# Nothing is enabled, and no existing greetd or PAM file is touched.
set -eu

dist=$(cd "$(dirname "$0")" && pwd)
root=${DESTDIR:-}

binary=${1:-}
if [ -z "$binary" ]; then
    for try in "$dist/triton" "$dist/../triton" "$dist/../target/release/triton"; do
        [ -x "$try" ] && binary=$try && break
    done
fi
[ -n "$binary" ] && [ -x "$binary" ] || {
    echo "no triton binary: build with cargo build --release -p triton, or pass its path" >&2
    exit 1
}

# Root installs system-wide; anyone else for themselves.
if [ "$(id -u)" = 0 ] || [ -n "$root" ]; then
    system=1
    prefix=${PREFIX:-/usr/local}
    unitdir="$prefix/lib/systemd/user"
else
    system=0
    prefix=${PREFIX:-$HOME/.local}
    # The user manager reads ~/.local/share, not ~/.local/lib.
    unitdir="${XDG_DATA_HOME:-$HOME/.local/share}/systemd/user"
fi
pamdir=${PAMDIR:-/etc/pam.d}

install -Dm755 "$binary" "$root$prefix/bin/triton"
mkdir -p "$root$unitdir" "$root$prefix/share/triton/greetd" "$root$prefix/share/applications"
sed "s|@bindir@|$prefix/bin|" "$dist/triton.service" >"$root$unitdir/triton.service"
# The two windows the launcher lists as apps.
for app in org.triton.Settings org.triton.SystemMonitor; do
    install -Dm644 "$dist/$app.svg" \
        "$root$prefix/share/icons/hicolor/scalable/apps/$app.svg"
    sed "s|@bindir@|$prefix/bin|" "$dist/$app.desktop" \
        >"$root$prefix/share/applications/$app.desktop"
done
install -m644 "$dist/greetd/enable.sh" "$dist/greetd/disable.sh" \
    "$root$prefix/share/triton/greetd/"
sed "s|@bindir@|$prefix/bin|" "$dist/greetd/niri.kdl" \
    >"$root$prefix/share/triton/greetd/niri.kdl"
install -m755 "$dist/greetd/session.sh" "$root$prefix/bin/triton-greeter-session"

if [ "$system" = 1 ]; then
    # GeoClue refuses applications it has not been told of; this lets Triton
    # set the time zone by location.
    install -Dm644 "$dist/geoclue.conf" "$root/etc/geoclue/conf.d/90-triton.conf"
    # The lock screen's password check, in the host's own stack names.
    pam="$root$pamdir/triton-lock"
    if [ -e "$pam" ]; then
        echo "kept the existing $pam"
    else
        # Looked for in the target, then (staged builds) on this machine.
        has() {
            for d in "$root/etc/pam.d" "$root/usr/lib/pam.d" /etc/pam.d /usr/lib/pam.d; do
                [ -e "$d/$1" ] && return 0
            done
            return 1
        }
        case ${PAM_STACK:-} in
        fedora) has() { [ "$1" = password-auth ]; } ;;
        debian) has() { [ "$1" = common-auth ]; } ;;
        arch) has() { false; } ;;
        esac
        if has password-auth; then
            stack=$(cat "$dist/pam.d-triton-lock") # Fedora, RHEL
        elif has common-auth; then
            stack=$(printf '#%%PAM-1.0\n# The lock screen'"'"'s password check (Debian'"'"'s stack names).\n@include common-auth\n@include common-account\n')
        else
            stack=$(printf '#%%PAM-1.0\n# The lock screen'"'"'s password check (system-auth, as on Arch).\nauth       include      system-auth\naccount    include      system-auth\n')
        fi
        mkdir -p "$(dirname "$pam")"
        printf '%s\n' "$stack" >"$pam"
        chmod 644 "$pam"
    fi
else
    echo "not root: no PAM file or GeoClue permission. The lock screen uses"
    echo "password-auth or login, and the time zone is not set by location."
fi

[ -n "$root" ] && exit 0

case ":$PATH:" in
*":$prefix/bin:"*) ;;
*) echo "note: $prefix/bin is not on PATH" ;;
esac

cat <<DONE
Installed triton under $prefix.

Now, as yourself (not root), set your session up and check it:
    $prefix/bin/triton init

To use Triton's login screen, keep another way in (a text console), then run
    sudo sh $prefix/share/triton/greetd/enable.sh YOUR-LOGIN
DONE

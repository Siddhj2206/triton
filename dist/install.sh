#!/bin/sh
# Install a built triton. Run `mise run install`, or as root after building:
#
#   sh dist/install.sh [path/to/triton]
#
# PREFIX (default /usr/local) and DESTDIR choose where. Nothing is enabled and
# no existing greetd or PAM file is touched.
set -eu

dist=$(dirname "$0")
binary=${1:-"$dist/../target/release/triton"}
prefix=${PREFIX:-/usr/local}
root=${DESTDIR:-}

[ -x "$binary" ] || {
    echo "no binary at $binary: build with cargo build --release -p triton" >&2
    exit 1
}

install -Dm755 "$binary" "$root$prefix/bin/triton"
mkdir -p "$root$prefix/lib/systemd/user" "$root$prefix/share/triton/greetd"
sed "s|@bindir@|$prefix/bin|" "$dist/triton.service" \
    >"$root$prefix/lib/systemd/user/triton.service"
mkdir -p "$root$prefix/share/applications"
install -Dm644 "$dist/org.triton.Settings.svg" \
    "$root$prefix/share/icons/hicolor/scalable/apps/org.triton.Settings.svg"
sed "s|@bindir@|$prefix/bin|" "$dist/org.triton.Settings.desktop" \
    >"$root$prefix/share/applications/org.triton.Settings.desktop"
install -m644 "$dist/greetd/niri.kdl" "$dist/greetd/enable.sh" \
    "$dist/greetd/disable.sh" "$root$prefix/share/triton/greetd/"
install -m755 "$dist/greetd/session.sh" "$root$prefix/bin/triton-greeter-session"
# GeoClue refuses applications it has not been told of; this lets Triton set
# the time zone by location.
install -Dm644 "$dist/geoclue.conf" "$root/etc/geoclue/conf.d/90-triton.conf"
if [ -e "$root/etc/pam.d/triton-lock" ]; then
    echo "kept the existing $root/etc/pam.d/triton-lock"
else
    install -Dm644 "$dist/pam.d-triton-lock" "$root/etc/pam.d/triton-lock"
fi

cat <<DONE
Installed triton under $root$prefix.

Start it with your niri session:
    systemctl --user daemon-reload
    systemctl --user enable triton.service

Check what it needs with
    $prefix/bin/triton doctor

To use Triton's login screen, keep another way in (a text console), then run
    sudo sh $prefix/share/triton/greetd/enable.sh YOUR-LOGIN
DONE

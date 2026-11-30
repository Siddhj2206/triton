#!/bin/sh
# Put back the login screen that `enable.sh` replaced: sudo sh disable.sh
set -eu

conf=/etc/greetd/config.toml
[ -e "$conf.before-triton" ] || {
    echo "nothing to restore" >&2
    exit 1
}
cp -a "$conf.before-triton" "$conf"
echo "The previous login screen is back from the next time greetd starts."

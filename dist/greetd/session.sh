#!/bin/sh
# What greetd runs: Triton's login screen in a niri of its own. If either of
# them fails, the login screen that was there before takes over.
failed="${XDG_RUNTIME_DIR:-/tmp}/triton-greeter-failed"
rm -f "$failed"
TRITON_GREETER_FAILED="$failed" niri --config /etc/greetd/triton-niri.kdl &&
    [ ! -e "$failed" ] && exit 0
exec sh -c "exec $(cat /etc/greetd/triton-fallback)"

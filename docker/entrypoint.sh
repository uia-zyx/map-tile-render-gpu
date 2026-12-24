#!/bin/sh
set -eu

# Compose may run the image as an arbitrary numeric UID (including UID 1000).
# XDG requires an absolute, private, owned runtime directory, not /tmp itself
# or a directory pre-owned by the image's renderer UID.
uid=$(id -u)
valid_runtime() {
    case "$1" in /*) ;; *) return 1 ;; esac
    [ -d "$1" ] && [ ! -L "$1" ] && [ -w "$1" ] && [ -x "$1" ] &&
        [ "$(stat -c '%u:%a' -- "$1" 2>/dev/null)" = "$uid:700" ]
}
if ! valid_runtime "${XDG_RUNTIME_DIR:-}"; then
    runtime="/tmp/map-tile-runtime-$uid"
    # Never chown/chmod, remove, or follow a pre-existing untrusted directory.
    if ! valid_runtime "$runtime"; then
        mkdir -m 700 -- "$runtime" 2>/dev/null || true
        if ! valid_runtime "$runtime"; then
            runtime=$(mktemp -d "/tmp/map-tile-runtime-$uid.XXXXXXXX")
        fi
    fi
    export XDG_RUNTIME_DIR="$runtime"
fi
valid_runtime "$XDG_RUNTIME_DIR" || { echo "Cannot create private XDG runtime directory" >&2; exit 1; }

# The diagnostic uses the same UID, driver exposure and runtime directory as
# the service; it does not depend on database initialization or a server bind.
if [ "${1:-}" = "--vulkan-info" ]; then
    shift
    exec vulkaninfo --summary "$@"
fi
if [ "${1:-}" = "--gl-info" ]; then
    shift
    exec glxinfo -B "$@"
fi
exec map-tile-render-gpu "$@"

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
# Only initialize the private mounted store when the operator opts in or
# an existing generation is present. No chmod/chown of user data.
if [ "${MAP_TEGOLA_ACTIVATION:-0}" = 1 ] || [ -d /app/store/cache/tegola/export ]; then
    base=/app/store/cache/tegola
    for d in "$base" "$base/export" "$base/cache" "$base/ipc"; do
        if [ ! -e "$d" ]; then mkdir -m 700 -- "$d"; fi
        valid_runtime "$d" || { echo "Tegola requires private owned cache directories" >&2; exit 1; }
    done
    export MAP_TEGOLA_PROJECT_EXPORT_ROOT="${MAP_TEGOLA_PROJECT_EXPORT_ROOT:-$base/export}"
    # Regional example project IDs repeat between independently saved
    # stores. Their mutable active/preview pointers must never coincide.
    # Cache and socket identities are derived from the immutable map digest
    # (including data_revision), so retain those roots and existing tiles.
    if [ -n "${MAP_TEGOLA_REGIONAL_EXPORT_SCOPE:-}" ]; then
        scope=$MAP_TEGOLA_REGIONAL_EXPORT_SCOPE
        case "$scope" in *[!0-9a-f]*) echo "Invalid Tegola regional scope" >&2; exit 1 ;; esac
        [ "${#scope}" = 16 ] || { echo "Invalid Tegola regional scope" >&2; exit 1; }
        export_root=$MAP_TEGOLA_PROJECT_EXPORT_ROOT
        valid_runtime "$export_root" && [ "$(realpath -- "$export_root")" = "$export_root" ] || { echo "Invalid Tegola export root" >&2; exit 1; }
        for d in "$export_root/.regions" "$export_root/.regions/$scope"; do
            if [ ! -e "$d" ]; then mkdir -m 700 -- "$d"; fi
            valid_runtime "$d" || { echo "Tegola requires private owned regional export directories" >&2; exit 1; }
        done
        export MAP_TEGOLA_PROJECT_EXPORT_ROOT="$export_root/.regions/$scope"
    fi
    export MAP_TEGOLA_CACHE_ROOT="${MAP_TEGOLA_CACHE_ROOT:-$base/cache}"
    export MAP_TEGOLA_IPC_ROOT="${MAP_TEGOLA_IPC_ROOT:-$base/ipc}"
fi
[ -n "${MAP_TEGOLA_PROJECT_FIELDS_JSON:-}" ] || unset MAP_TEGOLA_PROJECT_FIELDS_JSON
[ -n "${MAP_TEGOLA_EXTERNAL_REVISIONS_JSON:-}" ] || unset MAP_TEGOLA_EXTERNAL_REVISIONS_JSON
# Local operator Blender is tokenless only on a real loopback socket peer
# or the exact private Docker bridge gateway. Never accept a CIDR or
# arbitrary forwarded address. Compose binds the regional port to localhost.
if [ "${MAP_BLENDER_ENABLE:-0}" = 1 ] && [ "${MAP_BLENDER_TRUSTED_PEER:-}" = auto-docker-gateway ]; then
    gateway=$(/usr/bin/python3 - <<'PY_PEER'
import ipaddress,socket,struct
try:
    private=[ipaddress.ip_network(n) for n in ("10.0.0.0/8","172.16.0.0/12","192.168.0.0/16")]
    candidates=[]
    with open("/proc/net/route",encoding="ascii") as f:
        next(f,None)
        for line in f:
            cols=line.split()
            if len(cols)<8 or cols[1]!="00000000" or cols[7]!="00000000" or not int(cols[3],16)&2:
                continue
            address=ipaddress.ip_address(socket.inet_ntoa(struct.pack("<I",int(cols[2],16))))
            if any(address in n for n in private):
                candidates.append((int(cols[6]),str(address)))
    if candidates: print(min(candidates)[1])
except (OSError,ValueError,struct.error):
    pass
PY_PEER
)
    if [ -n "$gateway" ]; then
        export MAP_BLENDER_TRUSTED_PEER="$gateway"
    else
        unset MAP_BLENDER_TRUSTED_PEER
        echo "Blender: no private Docker gateway detected; local socket peer only." >&2
    fi
fi
# Choose the Cycles device once from the actually exposed profile. An
# explicit operator choice wins. Never turn a strict GPU profile into CPU
# silently; an unsupported device remains unavailable, without stopping 2D.
if [ "${MAP_BLENDER_ENABLE:-0}" = 1 ] && [ "${MAP_BLENDER_DEVICE:-auto}" = auto ]; then
    blender_device=unconfigured
    if [ "${MAP_RENDERER:-auto}" = cpu ]; then
        blender_device=cpu
    else
        case "${MAP_GPU_VENDOR:-any}" in
            nvidia) blender_device=cuda ;;
            amd) blender_device=hip ;;
            intel) blender_device=oneapi ;;
            any)
                if command -v nvidia-smi >/dev/null 2>&1 && nvidia-smi -L >/dev/null 2>&1; then
                    blender_device=cuda
                else
                    drm_device=${MAP_BLENDER_DRM_DEVICE:-/dev/dri/renderD128}
                    node=${drm_device##*/}
                    case "$node" in
                        renderD[0-9]*)
                            if [ -c "$drm_device" ]; then
                                vendor=$(cat "/sys/class/drm/$node/device/vendor" 2>/dev/null || true)
                                case "$vendor" in
                                    0x10de) blender_device=cuda ;;
                                    0x1002) blender_device=hip ;;
                                    0x8086) blender_device=oneapi ;;
                                esac
                            fi
                            ;;
                    esac
                fi
                ;;
        esac
    fi
    if [ "$blender_device" = unconfigured ] && [ "${MAP_REQUIRE_HARDWARE_GPU:-0}" != 1 ] && [ "${MAP_RENDERER:-auto}" = auto ]; then
        blender_device=cpu
    fi
    export MAP_BLENDER_DEVICE="$blender_device"
    echo "Blender Cycles device: $MAP_BLENDER_DEVICE (selection; actual device verified on render)" >&2
fi
exec map-tile-render-gpu "$@"


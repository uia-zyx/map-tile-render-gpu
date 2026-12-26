#!/bin/sh
set -eu
cd "$(dirname "$0")"
if [ "$(id -u)" != 0 ]; then
    export MAP_UID="${MAP_UID:-$(id -u)}"
    export MAP_GID="${MAP_GID:-$(id -g)}"
fi
exec docker compose -f tools/compose.assets.yml run --rm --build prepare-assets "$@"

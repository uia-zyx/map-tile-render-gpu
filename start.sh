#!/bin/sh
set -eu
cd "$(dirname "$0")"
if command -v python3 >/dev/null 2>&1; then
    exec python3 tools/start_renderer.py --menu
fi
printf '%s\n' 'Python 3 is required. Install Python and run start.sh again.' >&2
exit 2

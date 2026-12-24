#!/usr/bin/env bash
# Opens a picture in a display of its own and checks that it was really drawn:
# a viewer that cannot render still runs, with an empty window.
# Usage: xvfb-run -a -s "-screen 0 1200x800x24" smoke.sh <oxeye> [arguments]
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
shot="$(mktemp)"
"$@" "$root/assets/icons/oxeye-512.png" &
viewer=$!
trap 'kill "$viewer" 2>/dev/null || true; rm -f "$shot"' EXIT
colors=0
for _ in $(seq 30); do
  sleep 1
  kill -0 "$viewer"
  xwd -root -silent > "$shot"
  colors="$(convert "xwd:$shot" -format %k info:)"
  if [ "$colors" -gt 200 ]; then
    echo "smoke: drawn with $colors colours"
    exit 0
  fi
done
echo "smoke: the window stayed empty ($colors colours)" >&2
exit 1

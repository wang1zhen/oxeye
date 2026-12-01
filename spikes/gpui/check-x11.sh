#!/usr/bin/env bash
# Independent pixel check for the GPUI spike on a real X11 display.
#
# Runs the normal window (no --smoke), finds exactly one window named
# "Oxeye GPUI spike", screenshots only that window, and asserts the two
# baked-in tile colors are on screen. Then it focuses the window, sends
# Space (the app's own release path), and asserts the tile colors are gone
# while the placeholder color is stable. It never trusts the app's own
# smoke markers; it exits non-zero unless X11 pixels actually change.
#
# Requires: DISPLAY (Xvfb is fine), xdotool, ImageMagick (import/convert),
# xwininfo, xauth. Never starts or installs anything.
set -euo pipefail

BIN=${1:?usage: check-x11.sh <spike-binary> [evidence-dir]}
OUT=${2:-spike-evidence}
TITLE='Oxeye GPUI spike'

# Colors from spikes/gpui/src/main.rs: two 320x360 tiles, 160x180 per quadrant.
C1=FF6B4A
C2=D45BA8
PLACEHOLDER=151A22
MIN_QUADRANT=5000   # one quadrant is 28800 px; allow clipping/shadows
MIN_PLACEHOLDER=100000  # 640x360 canvas is 230400 px minus text
GONE_LIMIT=500      # leftover tile pixels allowed after release

mkdir -p "$OUT"

die() {
  echo "PIXEL_CHECK_FAIL reason=$*" >&2
  if [ -f "$OUT/app.log" ]; then echo '--- app.log tail ---' >&2; tail -20 "$OUT/app.log" >&2 || true; fi
  exit 1
}
log() { echo "PIXEL_CHECK_STAGE $*"; }

for tool in xdotool import convert; do
  command -v "$tool" >/dev/null 2>&1 || die "missing_tool=$tool"
done
[ -n "${DISPLAY:-}" ] || die "missing_DISPLAY (run under Xvfb)"
if [ -n "${XAUTHORITY:-}" ]; then
  command -v xauth >/dev/null 2>&1 || die "missing_xauth"
  xauth list >/dev/null 2>&1 || die "xauth_cookie_unusable"
  log "xauth=ok display=$DISPLAY"
else
  log "xauth=unset display=$DISPLAY (relying on server access control)"
fi
test -x "$BIN" || die "binary_not_executable=$BIN"

histogram() { convert "$1" -format %c histogram:info:- 2>/dev/null; }

# Count pixels of an exact #RRGGBB in an ImageMagick histogram file.
count_color() {
  awk -v hex="#$2" 'index($0, hex) { c = $1; gsub(":", "", c); total += c } END { print total + 0 }' "$1"
}

"$BIN" >"$OUT/app.log" 2>&1 &
APP_PID=$!
log "app_pid=$APP_PID"

cleanup() {
  if kill -0 "$APP_PID" 2>/dev/null; then
    kill "$APP_PID" 2>/dev/null || true
    for _ in 1 2 3 4 5; do
      kill -0 "$APP_PID" 2>/dev/null || break
      sleep 0.2
    done
    kill -9 "$APP_PID" 2>/dev/null || true
  fi
  wait "$APP_PID" 2>/dev/null || true
}
trap cleanup EXIT

app_alive() { kill -0 "$APP_PID" 2>/dev/null; }

# 1. Find the unique window by exact title, preferring the app's PID.
WID=""
deadline=$((SECONDS + 30))
while [ "$SECONDS" -le "$deadline" ]; do
  app_alive || die "app_exited_early (see $OUT/app.log)"
  ids=()
  while IFS= read -r id; do [ -n "$id" ] && ids+=("$id"); done < <(xdotool search --onlyvisible --name "^${TITLE}$" 2>/dev/null || true)
  if [ "${#ids[@]}" -gt 0 ]; then
    owned=()
    for id in "${ids[@]}"; do
      win_pid=$(xdotool getwindowpid "$id" 2>/dev/null || true)
      [ "$win_pid" = "$APP_PID" ] && owned+=("$id")
    done
    if [ "${#owned[@]}" -gt 0 ]; then ids=("${owned[@]}"); fi
    if [ "${#ids[@]}" -eq 1 ]; then WID=${ids[0]}; break; fi
    log "title_matches=${#ids[@]} waiting_for_unique"
  fi
  sleep 0.2
done
[ -n "$WID" ] || die "window_not_found title='$TITLE'"
log "window_id=$WID pid_bound=$([ "$(xdotool getwindowpid "$WID" 2>/dev/null || true)" = "$APP_PID" ] && echo yes || echo no)"

# 2. Wait until it has a usable size (the search above already requires visibility).
deadline=$((SECONDS + 5))
while [ "$SECONDS" -le "$deadline" ]; do
  geom=$(xdotool getwindowgeometry --shell "$WID" 2>/dev/null || true)
  eval "$geom"
  if [ "${WIDTH:-0}" -gt 0 ] && [ "${HEIGHT:-0}" -gt 0 ]; then break; fi
  sleep 0.1
done
[ "${WIDTH:-0}" -gt 0 ] && [ "${HEIGHT:-0}" -gt 0 ] || die "zero_window_geometry width=${WIDTH:-?} height=${HEIGHT:-?}"
log "window_geometry=${WIDTH}x${HEIGHT}"

# 3. Wait (bounded) for both tile colors to be on screen, capturing only the window.
shot() { import -window "$WID" "$OUT/$1" 2>/dev/null; }
deadline=$((SECONDS + 30))
before_ok=false
c1=0 c2=0
while [ "$SECONDS" -le "$deadline" ]; do
  app_alive || die "app_exited_early (see $OUT/app.log)"
  shot before.png || { sleep 0.2; continue; }
  histogram "$OUT/before.png" >"$OUT/before.hist.txt"
  c1=$(count_color "$OUT/before.hist.txt" "$C1")
  c2=$(count_color "$OUT/before.hist.txt" "$C2")
  if [ "$c1" -ge "$MIN_QUADRANT" ] && [ "$c2" -ge "$MIN_QUADRANT" ]; then before_ok=true; break; fi
  sleep 0.2
done
[ "$before_ok" = true ] || die "tile_colors_missing $C1=$c1 $C2=$c2 (need >=$MIN_QUADRANT each)"
log "tile_colors_present $C1=$c1 $C2=$c2"

# 4. Focus and send Space: this exercises the app's own release path.
timeout 10 xdotool windowfocus --sync "$WID" || die "windowfocus_failed"
[ "$(xdotool getwindowfocus 2>/dev/null || true)" = "$WID" ] || die "window_not_focused"
timeout 10 xdotool key --clearmodifiers space || die "send_space_failed"
log "space_sent=true"

# 5. Wait (bounded) for the release result and require it to be stable.
deadline=$((SECONDS + 30))
after_ok=false
a1=0 a2=0 p=0
while [ "$SECONDS" -le "$deadline" ]; do
  app_alive || die "app_exited_before_release_check (see $OUT/app.log)"
  shot after.png || { sleep 0.2; continue; }
  histogram "$OUT/after.png" >"$OUT/after.hist.txt"
  a1=$(count_color "$OUT/after.hist.txt" "$C1")
  a2=$(count_color "$OUT/after.hist.txt" "$C2")
  p=$(count_color "$OUT/after.hist.txt" "$PLACEHOLDER")
  if [ "$a1" -lt "$GONE_LIMIT" ] && [ "$a2" -lt "$GONE_LIMIT" ] && [ "$p" -ge "$MIN_PLACEHOLDER" ]; then after_ok=true; break; fi
  sleep 0.2
done
[ "$after_ok" = true ] || die "release_not_visible $C1=$a1 $C2=$a2 placeholder=$p (need <$GONE_LIMIT,<$GONE_LIMIT,>=$MIN_PLACEHOLDER)"

sleep 0.5
shot after-stable.png || die "stable_screenshot_failed"
histogram "$OUT/after-stable.png" >"$OUT/after-stable.hist.txt"
s1=$(count_color "$OUT/after-stable.hist.txt" "$C1")
s2=$(count_color "$OUT/after-stable.hist.txt" "$C2")
sp=$(count_color "$OUT/after-stable.hist.txt" "$PLACEHOLDER")
[ "$s1" -lt "$GONE_LIMIT" ] && [ "$s2" -lt "$GONE_LIMIT" ] && [ "$sp" -ge "$MIN_PLACEHOLDER" ] \
  || die "placeholder_unstable $C1=$s1 $C2=$s2 placeholder=$sp"

echo "PIXEL_CHECK_OK window=$WID pid=$APP_PID before_${C1}=$c1 before_${C2}=$c2 after_${C1}=$a1 after_${C2}=$a2 after_stable_${C1}=$s1 after_stable_${C2}=$s2 placeholder=$sp"
echo "PIXEL_EVIDENCE app_cleanup_by_test=true before=$OUT/before.png after=$OUT/after.png after_stable=$OUT/after-stable.png"

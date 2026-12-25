#!/usr/bin/env bash
# The launcher on a real wlroots compositor: headless Sway, in-process.
#
# The wlroots counterpart of scripts/tier2 (real Mutter). It starts a headless
# Sway in a private runtime directory, an engine, and a resident launcher, and
# gates on three things only a compositor can answer:
#
#   1. the launcher appears on screen (a screenshot of the output changes),
#   2. it is a LAYER SURFACE, not a window: Sway's tree lists every
#      xdg_toplevel by app_id and must not list org.tunaos.compass,
#   3. `compass toggle` hides it and shows it again, on screen,
#   4. (with wtype) typed text reaches it: a layer surface takes the keyboard.
#
# Every gate is proven able to fail by its control: COMPASS_LAYER_SHELL=0
# forces the xdg_toplevel surface, and then gate 2 must fail. A gate that has
# only ever passed is indistinguishable from one that checks nothing.
#
# COMPASS_FRONT_END=rune says the binary is `compass-rune` (rune/, ADR-0025).
# It passes the same gates, and a fifth: when the output it is on is removed,
# one toggle brings it back on another. Its control is another one: it draws no
# toplevel yet, so with COMPASS_LAYER_SHELL=0 it must refuse to start and say
# why.
#
# Usage: [COMPASS_FRONT_END=iced|rune] scripts/wlroots/launcher-on-sway.sh [path/to/compass]
# Needs: sway, grim, swaymsg, python3; wtype for gate 4. Sway renders with
# pixman (no GPU).
set -euo pipefail

readonly COMPASS=${1:-target/debug/compass}
readonly APP_ID=org.tunaos.compass
readonly WAIT_S=${WAIT_S:-60}
readonly FRONT_END=${COMPASS_FRONT_END:-iced}
case $FRONT_END in
  iced | rune) ;;
  *) echo "COMPASS_FRONT_END is iced or rune, not $FRONT_END" >&2; exit 2 ;;
esac

for tool in sway swaymsg grim python3; do
  command -v "$tool" >/dev/null || { echo "missing: $tool" >&2; exit 2; }
done
[ -x "$COMPASS" ] || { echo "no compass binary at $COMPASS (cargo build -p compass)" >&2; exit 2; }

# COMPASS_WLROOTS_WORK keeps everything (logs, screenshots) in a known place,
# for CI to upload; otherwise a temporary directory removed on exit.
work=${COMPASS_WLROOTS_WORK:-$(mktemp -d /tmp/compass-wlroots.XXXXXX)}
readonly work
mkdir -p "$work"
[ -n "${COMPASS_WLROOTS_WORK:-}" ] && KEEP_LOGS=1
pids=()
cleanup() {
  for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
  wait 2>/dev/null || true
  if [ "${KEEP_LOGS:-0}" = 1 ]; then echo "logs kept in $work"; else rm -rf "$work"; fi
}
trap cleanup EXIT

mkdir -p -m 700 "$work/run"
mkdir -p "$work/home" "$work/config" "$work/data" "$work/cache"
export XDG_RUNTIME_DIR="$work/run" HOME="$work/home" XDG_CONFIG_HOME="$work/config" \
  XDG_DATA_HOME="$work/data" XDG_CACHE_HOME="$work/cache" XDG_CURRENT_DESKTOP=sway
unset WAYLAND_DISPLAY DISPLAY SWAYSOCK

printf 'output HEADLESS-1 resolution 1280x800 bg #202020 solid_color\nxwayland disable\n' \
  >"$work/sway.cfg"
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman \
  sway -c "$work/sway.cfg" >"$work/sway.log" 2>&1 &
pids+=($!)

for _ in $(seq 1 200); do
  WAYLAND_DISPLAY=$(cd "$XDG_RUNTIME_DIR" && ls wayland-* 2>/dev/null | grep -v lock | head -1) || true
  SWAYSOCK=$(ls "$XDG_RUNTIME_DIR"/sway-ipc.*.sock 2>/dev/null | head -1) || true
  [ -n "$WAYLAND_DISPLAY" ] && [ -n "$SWAYSOCK" ] && break
  sleep 0.1
done
[ -n "$WAYLAND_DISPLAY" ] || { cat "$work/sway.log" >&2; echo "sway never listened" >&2; exit 1; }
export WAYLAND_DISPLAY SWAYSOCK

# A seat with a keyboard that stays, as a real one has. Each `wtype` below adds
# a keyboard of its own and removes it again; without this one the seat is
# left with none, the launcher loses its focus with no other window to take
# it, and a toplevel then looks as if it were behind another window.
if command -v wtype >/dev/null; then
  wtype -s 2147483647 &
  pids+=($!)
fi

# Share of pixels that differ from the background colour, in the centre third.
covered() {
  grim -t ppm "$work/shot.ppm"
  python3 - "$work/shot.ppm" <<'PY'
import sys
data = open(sys.argv[1], 'rb').read()
parts, pos = [], 0
while len(parts) < 4:
    while data[pos:pos+1].isspace(): pos += 1
    if data[pos:pos+1] == b'#':
        pos = data.index(b'\n', pos); continue
    end = pos
    while not data[end:end+1].isspace(): end += 1
    parts.append(data[pos:end]); pos = end
pos += 1
w, h = int(parts[1]), int(parts[2])
px = data[pos:]
bg = (0x20, 0x20, 0x20)
hit = total = 0
for y in range(h // 3, 2 * h // 3, 4):
    for x in range(w // 3, 2 * w // 3, 4):
        i = 3 * (y * w + x)
        total += 1
        if tuple(px[i:i+3]) != bg: hit += 1
print(f"{hit / total:.3f}")
PY
}

in_tree() { swaymsg -t get_tree | grep -c "\"app_id\": \"$APP_ID\"" || true; }

wait_for() { # wait_for <description> <command...>
  local what=$1; shift
  for _ in $(seq 1 $((WAIT_S * 10))); do "$@" && return 0; sleep 0.1; done
  echo "TIMED OUT: $what" >&2
  return 1
}
digest() { grim -t ppm - | sha1sum | cut -d' ' -f1; }
changed_from() { [ "$(digest)" != "$1" ]; }
settled() { # the same frame across one second
  local first; first=$(digest); sleep 1; [ "$(digest)" = "$first" ]
}
quiet() { "$@" >/dev/null 2>&1; }
shown() { [ "$(covered)" != "0.000" ]; }
hidden() { [ "$(covered)" = "0.000" ]; }

run_session() { # run_session <label> <expect layer: yes|no>
  local label=$1 expect_layer=$2 socket="$work/$1.sock"
  RUST_LOG=${RUST_LOG:-info} "$COMPASS" --socket "$socket" serve --no-hotkey \
    >"$work/$label-engine.log" 2>&1 &
  local engine=$!; pids+=("$engine")
  wait_for "engine" quiet "$COMPASS" --socket "$socket" ping
  COMPASS_NO_ONBOARDING=1 RUST_LOG=${RUST_LOG:-info} "$COMPASS" --socket "$socket" ui >"$work/$label-ui.log" 2>&1 &
  local ui=$!; pids+=("$ui")

  hidden || { echo "[$label] the output is not empty before the launcher" >&2; return 1; }
  wait_for "[$label] launcher on screen" shown || { tail -20 "$work/$label-ui.log" >&2; return 1; }
  echo "[$label] gate 1: launcher on screen (centre coverage $(covered))"
  grim "$work/$label-shown.png"

  # Gate 4 (optional, needs wtype): typing reaches the search field. For the
  # layer surface this is the point of `keyboard_interactivity = exclusive`:
  # a launcher that is on screen but deaf is the failure users would see.
  #
  # The baseline is taken once the screen has stopped changing: the root list
  # fills in asynchronously, and a first version of this gate passed on that
  # alone while the keys went nowhere.
  if command -v wtype >/dev/null; then
    wait_for "[$label] a settled frame" settled
    local before; before=$(digest)
    wtype 'xyzzy-no-such-app'
    wait_for "[$label] typed text on screen" changed_from "$before" ||
      { echo "[$label] gate 4 FAILED: typing did not reach the launcher" >&2; return 1; }
    grim "$work/$label-typed.png"
    echo "[$label] gate 4: typed text reached the search field"
  elif [ "${COMPASS_REQUIRE_COMPOSITOR:-0}" = 1 ]; then
    echo "[$label] gate 4 FAILED: no wtype, and COMPASS_REQUIRE_COMPOSITOR=1 allows no skip" >&2
    return 1
  else
    echo "[$label] gate 4 SKIPPED: no wtype"
  fi

  local count; count=$(in_tree)
  if [ "$expect_layer" = yes ]; then
    [ "$count" = 0 ] || { echo "[$label] gate 2 FAILED: launcher is an xdg_toplevel" >&2; return 1; }
    grep -q "wlr-layer-shell" "$work/$label-ui.log" ||
      { echo "[$label] gate 2 FAILED: the UI did not choose the layer shell" >&2; return 1; }
    echo "[$label] gate 2: a layer surface, not in Sway's window tree"
  else
    [ "$count" != 0 ] || { echo "[$label] control FAILED: toplevel not in tree" >&2; return 1; }
    echo "[$label] control: forced xdg_toplevel is in Sway's window tree, as it must be"
  fi

  "$COMPASS" --socket "$socket" toggle >/dev/null
  wait_for "[$label] hidden after toggle" hidden
  "$COMPASS" --socket "$socket" toggle >/dev/null
  wait_for "[$label] shown after second toggle" shown
  echo "[$label] gate 3: toggle hid and re-showed it"

  if [ "$FRONT_END" = rune ]; then unplug_output "$label" "$socket"; fi

  "$COMPASS" --socket "$socket" shutdown >/dev/null 2>&1 || true
  kill "$ui" "$engine" 2>/dev/null || true
  wait "$ui" "$engine" 2>/dev/null || true
  wait_for "[$label] output empty again" hidden
}

# Gate 5: the launcher's output goes, as when a monitor is unplugged. Sway has
# only the one it is on until a second is made. Nothing is left to run after
# this on HEADLESS-1.
unplug_output() { # unplug_output <label> <socket>
  local label=$1 socket=$2
  swaymsg -q create_output
  swaymsg -q output HEADLESS-2 resolution 1280x800 bg '#202020' solid_color
  swaymsg -q output HEADLESS-1 unplug
  wait_for "[$label] the launcher to notice its output went" \
    grep -q "surface is gone" "$work/$label-ui.log" ||
    { echo "[$label] gate 5 FAILED: the launcher still passes for shown" >&2; return 1; }
  hidden || { echo "[$label] gate 5 FAILED: still on screen after its output went" >&2; return 1; }
  "$COMPASS" --socket "$socket" toggle >/dev/null
  wait_for "[$label] gate 5: shown on the other output after one toggle" shown
  grim "$work/$label-replugged.png"
  echo "[$label] gate 5: its output removed, one toggle brought it back"
}

refuses_without_layer_shell() {
  local log="$work/no-layer-shell.log" status=0
  # No engine listens on this socket: the launcher would run undriven.
  COMPASS_LAYER_SHELL=0 COMPASS_NO_ONBOARDING=1 timeout "$WAIT_S" \
    "$COMPASS" --socket "$work/none.sock" ui >"$log" 2>&1 || status=$?
  [ "$status" = 1 ] && grep -q "needs a compositor with wlr-layer-shell" "$log" ||
    { cat "$log" >&2; echo "without a layer shell: exit $status, not a clear refusal" >&2; return 1; }
  echo "[no-layer-shell] refused to start, and said why"
}

run_session layer yes
if [ "$FRONT_END" = rune ]; then
  # Rune leaves out what its build cannot paint, with only this warning.
  if grep "skipped unsupported primitive" "$work/layer-ui.log" >&2; then
    echo "the Rune launcher did not draw all of its view" >&2
    exit 1
  fi
  refuses_without_layer_shell
  echo "PASS: the Rune launcher is a layer surface on Sway"
  exit 0
fi
COMPASS_LAYER_SHELL=0 run_session toplevel no
echo "PASS: the launcher is a layer surface on Sway, and the control can tell the difference"

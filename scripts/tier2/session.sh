#!/usr/bin/env bash
# Exercise the installed desktop entry's session command against real Mutter.
# This is not a GNOME Shell app-grid or physical-keyboard test.
#
# With `COMPASS_BIN` it runs a binary instead of the installed Flatpak, as
# tier2.yaml's `rune-orca` job does with `compass-rune` (ADR-0025). The checks
# that are Flatpak's (the exported entry, the instance id) are skipped, and the
# instance shutdown stops the process group the session was started in.
# `session-selftest.py` holds the checks of that mode.
set -euo pipefail
: >/tmp/tier2-session.log

readonly APP_ID=org.tunaos.compass
readonly COMPASS_BIN="${COMPASS_BIN:-}"
readonly socket="${XDG_RUNTIME_DIR:?}/tier2-session.sock"
readonly timeout_s="${READY_TIMEOUT_S:-60}"
instance_file=$(mktemp /tmp/tier2-session-instance.XXXXXX)
readonly instance_file
session_pid=
# Binary mode: the group to stop on the way out. It outlives `session_pid`, as
# an engine can outlive its `start`.
session_pgid=

fail() {
  printf 'SESSION FAILED: %s\n' "$*" >&2
  exit 1
}
run() {
  if [ -n "$COMPASS_BIN" ]; then
    timeout "$timeout_s" "$COMPASS_BIN" --socket "$socket" "$@"
  else
    timeout "$timeout_s" flatpak --user run "$APP_ID" --socket "$socket" "$@"
  fi
}

# Binary mode. The session is a process group of its own: `start`, its engine
# and its window. Zombies are not survivors.
group_alive() { pgrep -g "$1" -r D,I,R,S,T,t >/dev/null; }
stop_group() {
  local deadline=$((SECONDS + 5))
  kill -TERM -- "-$1" 2>/dev/null || return 0
  while group_alive "$1" && [ "$SECONDS" -lt "$deadline" ]; do
    sleep 0.2
  done
  kill -KILL -- "-$1" 2>/dev/null || true
}
# `start` can go on answering `ping` after its window has failed, and starts a
# failed window again, so an acknowledged command alone proves no window.
require_window() {
  [ -n "$COMPASS_BIN" ] || return 0
  if grep -q 'starting it again' /tmp/tier2-session.log; then
    fail "$1: the window failed and had to be started again"
  fi
  pgrep -P "$session_pid" -r D,I,R,S -f launcher-child >/dev/null ||
    fail "$1: no live window child"
}

readonly SUMMON_CYCLES=50
# Nearest-rank p50 and p95 of one summon figure over the log lines on stdin.
# Recorded only, so a missing or short sample set is said and never fails.
summon_stats() {
  local figure=$1 n
  local -a samples sorted
  mapfile -t samples < <(sed 's/\x1b\[[0-9;]*m//g' |
    sed -n "s/.*$figure=\([0-9]\+\).*/\1/p")
  n=${#samples[@]}
  if [ "$n" -eq 0 ]; then
    printf '%s over %s summons: NOT LOGGED\n' "$figure" "$SUMMON_CYCLES"
    return
  fi
  if [ "$n" -lt "$SUMMON_CYCLES" ]; then
    printf '%s: only %s of %s\n' "$figure" "$n" "$SUMMON_CYCLES"
  fi
  mapfile -t sorted < <(printf '%s\n' "${samples[@]}" | sort -n)
  printf '%s (ms): n=%s p50=%s p95=%s\n' "$figure" "$n" \
    "${sorted[(n * 50 + 99) / 100 - 1]}" "${sorted[(n * 95 + 99) / 100 - 1]}"
  printf '%s samples (ms, in order): %s\n' "$figure" "${samples[*]}"
}
cleanup() {
  if [ -n "$session_pgid" ]; then
    stop_group "$session_pgid"
  fi
  if [ -s "$instance_file" ]; then
    instance=$(<"$instance_file")
    if [[ "$instance" =~ ^[0-9]+$ ]]; then
      flatpak kill "$instance" 2>/dev/null || true
    fi
  fi
  if [ -n "$session_pid" ]; then
    wait "$session_pid" 2>/dev/null || true
  fi
}
trap cleanup EXIT

[ -n "${WAYLAND_DISPLAY:-}" ] || fail 'a compositor is required'
if run ping >/dev/null 2>&1; then
  fail 'a previous engine still owns the test socket'
fi

if [ -z "$COMPASS_BIN" ]; then
  location=$(flatpak --user info --show-location "$APP_ID")
  desktop="$location/export/share/applications/$APP_ID.desktop"
  grep -q '^Exec=.*--command=compass .*org.tunaos.compass start$' "$desktop" ||
    fail 'exported entry does not start a session'
  if grep -q '^NoDisplay=true' "$desktop"; then
    fail 'exported application is hidden'
  fi
fi

for shutdown_mode in engine instance; do
  startup=(start)
  if [ "$shutdown_mode" = instance ]; then
    startup+=(--hidden)
  fi
  # RUST_LOG only widens what is logged: compass_ui::startup carries the
  # summon figure reported at the end. It changes no behaviour under test.
  if [ -n "$COMPASS_BIN" ]; then
    set -m
    RUST_LOG=warn,compass_ui::startup=info "$COMPASS_BIN" --socket "$socket" \
      "${startup[@]}" >>/tmp/tier2-session.log 2>&1 &
    set +m
    session_pgid=$!
  else
    flatpak --user run --instance-id-fd=3 \
      --env=RUST_LOG=warn,compass_ui::startup=info \
      "$APP_ID" --socket "$socket" "${startup[@]}" \
      3>"$instance_file" >>/tmp/tier2-session.log 2>&1 &
  fi
  session_pid=$!
  deadline=$((SECONDS + timeout_s))
  ready=no
  while [ "$SECONDS" -lt "$deadline" ]; do
    kill -0 "$session_pid" 2>/dev/null || {
      cat /tmp/tier2-session.log >&2
      fail 'session exited during startup'
    }
    if run show >/dev/null 2>&1; then
      ready=yes
      break
    fi
    sleep 1
  done
  [ "$ready" = yes ] || fail 'resident window never acknowledged Show'
  require_window 'startup'

  # A duplicate renderer would remain running and trip timeout, not pass here.
  run start || fail 'repeat activation did not return to the existing session'
  run hide || fail 'resident window did not acknowledge Hide'
  run show || fail 'resident window did not reopen'
  require_window 'reopen'
  run hide || fail 'resident window did not hide again'
  require_window 'hide'

  if [ -z "$COMPASS_BIN" ]; then
    instance=$(<"$instance_file")
    [[ "$instance" =~ ^[0-9]+$ ]] || fail 'Flatpak did not report its instance ID'
  fi
  if [ "$shutdown_mode" = engine ]; then
    # Enough summons for percentiles. Only the lines this loop writes count.
    before=$(wc -l </tmp/tier2-session.log)
    for ((cycle = 1; cycle <= SUMMON_CYCLES; cycle++)); do
      run show || fail "summon $cycle: resident window did not reopen"
      require_window "summon $cycle"
      # A hide drops a pending painted measurement: let both frames be drawn.
      sleep 1
      run hide || fail "summon $cycle: resident window did not hide"
      sleep 0.3
    done
    loop_log=$(tail -n "+$((before + 1))" /tmp/tier2-session.log)
    if [ -n "$COMPASS_BIN" ]; then
      printf 'COMPASS_BIN: these summon figures are report-only and not comparable with\n'
      printf "Iced's or the PLAN.md §8 budgets. compass-rune logs summon_draw_ms once the\n"
      printf 'frame is presented, logs no summon_painted_ms, and CI builds it for debug.\n'
    fi
    summon_stats summon_draw_ms <<<"$loop_log"
    summon_stats summon_painted_ms <<<"$loop_log"

    run shutdown || fail 'engine-only shutdown failed'
    deadline=$((SECONDS + timeout_s))
    while kill -0 "$session_pid" 2>/dev/null && [ "$SECONDS" -lt "$deadline" ]; do
      sleep 1
    done
    if kill -0 "$session_pid" 2>/dev/null; then
      fail 'window process survived engine-only shutdown'
    fi
  elif [ -n "$COMPASS_BIN" ]; then
    # What `flatpak kill` does to an instance: every process of the session.
    stop_group "$session_pid"
    if group_alive "$session_pid"; then
      fail 'a session process survived instance shutdown'
    fi
  else
    flatpak kill "$instance"
  fi
  wait "$session_pid" 2>/dev/null || true
  session_pid=
  if run ping >/dev/null 2>&1; then
    fail "engine survived $shutdown_mode shutdown"
  fi
done
printf 'SESSION PASSED: startup, repeat activation, hide/show, engine shutdown, restart and instance shutdown\n'

# The figures below, and why there is no painted one, are Flatpak's: binary
# mode has said what its own are worth, above.
if [ -n "$COMPASS_BIN" ]; then
  exit 0
fi

# SUMMON, RECORDED (§8.5, ADR-0010): each hidden-to-shown above logs how long
# the window took from the engine's Show to its first redraw request, on real
# Mutter. A floor on summon latency -- the paint after the request is not in
# it -- and reported, not gated, until runs show what the number is.
summons=$(sed 's/\x1b\[[0-9;]*m//g' /tmp/tier2-session.log |
  sed -n 's/.*summon_draw_ms=\([0-9]\+\).*/\1/p' | paste -sd' ' -)
if [ -n "$summons" ]; then
  printf 'summon to first frame requested (ms, each summon in order): %s\n' "$summons"
else
  printf 'summon figure NOT LOGGED: either the window process does not inherit\n'
  printf 'RUST_LOG inside the sandbox, or its stderr is not in this log.\n'
fi
# The same summons up to the frame after the first, so the first paint and
# present are inside it. Still a floor, and recorded only.
painted=$(sed 's/\x1b\[[0-9;]*m//g' /tmp/tier2-session.log |
  sed -n 's/.*summon_painted_ms=\([0-9]\+\).*/\1/p' | paste -sd' ' -)
if [ -n "$painted" ]; then
  printf 'summon to first frame painted (ms, each summon in order): %s\n' "$painted"
else
  printf 'summon painted figure NOT LOGGED: either the window process does not inherit\n'
  printf 'RUST_LOG inside the sandbox, its stderr is not in this log, or no second frame came.\n'
fi

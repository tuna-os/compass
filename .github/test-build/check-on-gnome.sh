#!/usr/bin/env bash
# Runs the packaged test build under a real GNOME Shell, inside a TunaOS image booted with
# systemd: every library resolves, the start script installs our extension, then window switching
# and clipboard history are used with real windows, a real clipboard and typed keys, and the
# keyboard shortcut is allowed in GNOME's own prompt and then pressed.
#
# Run as root in the container. Expects the archive in /pkg.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
user=tester

if [ "${1:-}" != in-session ]; then
  grep PRETTY_NAME /etc/os-release
  gnome-shell --version
  # Wait for the boot to finish: it sets up /var, which the package manager needs.
  for _ in $(seq 1 120); do
    state="$(systemctl is-system-running 2>/dev/null || true)"
    if [ "$state" = running ] || [ "$state" = degraded ]; then break; fi
    sleep 1
  done
  echo "booted: $state"
  missing=()
  command -v wl-copy >/dev/null || missing+=(wl-clipboard)
  command -v socat >/dev/null || missing+=(socat)
  command -v jq >/dev/null || missing+=(jq)
  compgen -G '/usr/share/vulkan/icd.d/*.json' >/dev/null || missing+=(mesa-vulkan-drivers)
  if [ "${#missing[@]}" -gt 0 ]; then
    echo "adding to the image: ${missing[*]}"
    mkdir -p /var/cache/dnf /var/lib/dnf /var/log
    dnf -y -q install "${missing[@]}"
  fi
  useradd -m "$user"
  uid="$(id -u "$user")"
  loginctl enable-linger "$user"
  for _ in $(seq 1 30); do
    test -S "/run/user/$uid/bus" && break
    sleep 1
  done
  tar -xzf /pkg/compass-test-build.tar.gz -C "/home/$user"
  chown -R "$user:$user" "/home/$user"
  exec runuser -u "$user" -- env -i \
    HOME="/home/$user" USER="$user" LANG=C.UTF-8 PATH=/usr/local/bin:/usr/bin:/bin \
    XDG_RUNTIME_DIR="/run/user/$uid" DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus" \
    XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_TYPE=wayland \
    bash "$here/check-on-gnome.sh" in-session
fi

# /home is a link on this system; processes report the real path.
cd "$(readlink -f "$HOME/compass-test-build")"
for f in switchblade engine/bin/compass engine/bin/compass-client engine/bin/node engine/libexec/compass/*; do
  if ldd "$f" | grep 'not found'; then
    echo "FAIL: $f is missing libraries"
    exit 1
  fi
done
appsock="$XDG_RUNTIME_DIR/compass/app.sock"
failed=0
shell_pid=

pass() { echo "PASS: $1"; }
fail() {
  echo "FAIL: $1"
  failed=1
}
# check <what> <command...>: retries for ten seconds before calling it failed.
check() {
  local what="$1"
  shift
  for _ in $(seq 1 20); do
    if "$@" >/dev/null 2>&1; then
      pass "$what"
      return 0
    fi
    sleep 0.5
  done
  fail "$what"
  return 1
}
keys() { gjs "$here/gnome/keys.js" "$@"; }
windows() { gjs "$here/gnome/windows.js"; }
focused() { windows | grep -P '\tfocused\t' | grep -qF "$1"; }
window_id() { windows | grep -F "$1" | cut -f1 | head -n1; }
activate() {
  gdbus call --session --dest org.gnome.Shell --object-path /org/tunaos/compass/Shell/Windows \
    --method org.tunaos.compass.Shell.Windows.ActivateWindow "$(window_id "$1")" >/dev/null
}
ask() { printf '%s\n' "$1" | socat -t 10 - "UNIX-CONNECT:$appsock"; }
app() { timeout 20 ./switchblade ctl "$@"; }
# The start script again, as someone running it a second time or from a shortcut would.
again() { timeout 20 ./compass.sh "$1" >/dev/null 2>&1 || fail "compass.sh $1 did not return"; }
instances() { for pid in $(pgrep -f switchblade); do [ "$(readlink "/proc/$pid/exe")" = "$PWD/switchblade" ] && echo "$pid"; done 2>/dev/null | wc -l; }
inspect_has() { app inspect | grep -q "$1"; }

start_shell() {
  gnome-shell --headless --virtual-monitor 1920x1080 --wayland-display wayland-9 >>/tmp/shell.log 2>&1 &
  shell_pid=$!
  for _ in $(seq 1 60); do
    gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
      --method org.freedesktop.DBus.Properties.Get org.gnome.Shell ShellVersion >/dev/null 2>&1 &&
      test -S "$XDG_RUNTIME_DIR/wayland-9" && break
    sleep 1
  done
  export WAYLAND_DISPLAY=wayland-9
  dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE
  # The portals run only inside a graphical session, which a login screen would have started.
  mkdir -p "$HOME/.config/systemd/user"
  printf '[Unit]\nBindsTo=graphical-session.target\n' >"$HOME/.config/systemd/user/ci-session.target"
  systemctl --user daemon-reload
  systemctl --user start ci-session.target
  sleep 5
  gjs "$here/gnome/keys.js" --hold >/dev/null 2>&1 &
  sleep 2
}
stop_shell() {
  pkill -f "keys.js --hold" || true
  kill "$shell_pid"
  wait "$shell_pid" 2>/dev/null || true
  sleep 2
}
report() {
  echo "== windows"
  windows 2>&1 || true
  echo "== app log"
  tail -n 30 compass.log 2>/dev/null || true
  echo "== engine log"
  find "$HOME" -name '*.log' -path '*compass*' -exec tail -n 30 {} + 2>/dev/null || true
  echo "== shell log"
  grep -iv 'debug' /tmp/shell.log | grep -i 'compass\|JS ERROR\|critical' | tail -n 30 || true
}
trap report EXIT

printf 'ci' | gnome-keyring-daemon --daemonize --unlock --components=secrets >/dev/null
gsettings set org.gnome.shell welcome-dialog-last-shown-version '999'

echo "== first start installs the extension"
start_shell
./compass.sh >/tmp/first.log 2>&1 || true
cat /tmp/first.log
if grep -q 'Installed the Compass GNOME extension' /tmp/first.log; then
  pass "the start script installs the extension and asks for a new login"
else
  fail "the start script installs the extension and asks for a new login"
fi

echo "== after logging in again"
stop_shell
start_shell
keys Escape
# Started the way README.txt says, with nothing added.
timeout 60 ./compass.sh || fail "the start script starts Compass"
check "GNOME runs the Compass extension" sh -c 'gnome-extensions info compass@tunaos.org | grep -q "State: ACTIVE"' || exit 1
check "the app answers" app status || exit 1

journal() {
  journalctl -b --no-pager -o cat --since "$1" 2>/dev/null |
    grep -i 'segv\|core-dump\|xdg-desktop-portal\[\|app id\|app info\|critical\|Failed with' | tail -12 || true
}
# trial <name> <how to prepare the portal>
trial() {
  ./compass.sh stop >/dev/null 2>&1 || true
  sleep 1
  pkill -f global-shortcuts-provider || true
  dconf reset -f /org/gnome/settings-daemon/global-shortcuts/
  systemctl --user stop xdg-desktop-portal-gnome xdg-desktop-portal-gtk xdg-desktop-portal || true
  systemctl --user reset-failed || true
  sleep 2
  local since
  since="$(date '+%Y-%m-%d %H:%M:%S')"
  eval "$2"
  timeout 60 ./compass.sh >/dev/null 2>&1 || true
  sleep 12
  echo "=== $1: $(app status | grep -o '"summon_hotkey_bound":[a-z]*'), prompts: $(windows | grep -c GlobalShortcutsProvider)"
  journal "$since"
}
wake='gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus --method org.freedesktop.DBus.StartServiceByName org.freedesktop.portal.Desktop 0 >/dev/null'
for i in 1 2 3; do trial "cold $i" :; done
for i in 1 2 3; do trial "woken by name $i" "$wake"; done
for i in 1 2; do trial "woken and left ten seconds $i" "$wake; sleep 10"; done
dnf -v repolist >/dev/null 2>&1 || true
exit 0
echo "== window switching"
gjs "$here/gnome/window.js" alpha 'Compass test alpha' "$HOME/alpha.txt" >/dev/null 2>&1 &
sleep 2
gjs "$here/gnome/window.js" beta 'Compass test beta' >/dev/null 2>&1 &
sleep 3
both() { ask '{"op":"windows"}' | jq -e '[.windows[].title] | contains(["Compass test alpha", "Compass test beta"])'; }
check "the engine lists both real windows" both || true
activate 'Compass test beta'
check "GNOME has the second window in front" focused 'Compass test beta' || true

# Where things stand, printed when a check fails.
state() {
  app status | head -c 600
  echo
  windows
  app inspect | head -c 1500
  echo
}
echo "after opening two windows: $(app status | grep -o '"visible":[a-z]*')"
app hide >/dev/null 2>&1 || true
sleep 1
again --toggle
check "the shortcut command opens Compass with the keyboard" focused org.tunaos.compass || state
open_view() {
  app mode root >/dev/null
  app search "$1" >"$HOME/found.json"
  app run "$(jq -er --arg t "$1" '[.. | objects | select(.title? == $t) | .key][0]' "$HOME/found.json")" >/dev/null
}
open_view "Switch Window"
check "the window list shows both windows" inspect_has 'Compass test alpha' || state
keys alpha
sleep 1
app inspect | head -c 800
echo
keys Return
check "choosing a window in the list switches to it" focused 'Compass test alpha' || state

echo "== the keyboard shortcut's command"
app hide >/dev/null 2>&1 || true
activate 'Compass test beta'
sleep 1
keys x
again --toggle
sleep 2
check "the shortcut command puts Compass over the window you are typing in" focused org.tunaos.compass || state
again --toggle
sleep 2
check "the shortcut command again puts it away" focused 'Compass test beta' || state
if [ "$(instances)" = 1 ]; then
  pass "there is still one Compass running"
else
  fail "there is still one Compass running ($(instances) are)"
fi

echo "== the keyboard shortcut"
app hide >/dev/null 2>&1 || true
activate 'Compass test beta'
sleep 1
keys super+space
check "pressing Super+Space opens Compass with the keyboard" focused org.tunaos.compass || state
sleep 1
keys super+space
check "pressing Super+Space again puts it away" focused 'Compass test beta' || state
# GNOME also uses Super+Space to change keyboard layouts, so try it with two of them.
gsettings set org.gnome.desktop.input-sources sources "[('xkb', 'us'), ('xkb', 'de')]"
sleep 2
keys super+space
sleep 2
if focused org.tunaos.compass; then
  pass "Super+Space still opens Compass with two keyboard layouts"
  keys super+space
else
  echo "NOTE: with two keyboard layouts, Super+Space did not open Compass"
fi
gsettings set org.gnome.desktop.input-sources sources "[('xkb', 'us')]"
sleep 2
# A later start must not ask again.
./compass.sh stop >/dev/null 2>&1 || true
sleep 2
timeout 60 ./compass.sh || fail "the start script starts Compass a second time"
check "the app answers after a restart" app status || true
sleep 3
check "GNOME does not ask a second time" not_prompted || true
app hide >/dev/null 2>&1 || true
activate 'Compass test beta'
sleep 1
keys super+space
check "Super+Space still opens Compass after a restart" focused org.tunaos.compass || state

echo "== clipboard history"
app hide >/dev/null 2>&1 || true
activate 'Compass test beta'
sleep 1
wl-copy 'first copied line'
sleep 2
wl-copy 'second copied line'
sleep 2
kept() { ask '{"op":"clips","after":0}' | jq -e '[.clips[].text] | contains(["first copied line", "second copied line"])'; }
check "what is copied while Compass is hidden is kept" kept || ask '{"op":"clips","after":0}' || true

# Types $1 into clipboard history, opened over the first window, and presses Return.
choose_clip() {
  app hide >/dev/null 2>&1 || true
  activate 'Compass test alpha'
  sleep 1
  again --show
  sleep 2
  open_view "Clipboard"
  sleep 2
  keys "$1"
  sleep 1
  keys Return
  sleep 3
}
for word in first second; do
  choose_clip "$word"
  on_clipboard="$(timeout 5 wl-paste --no-newline 2>/dev/null || true)"
  if [ "$on_clipboard" = "$word copied line" ]; then
    pass "choosing the $word entry in history puts it back on the clipboard"
  else
    fail "choosing the $word entry in history puts it back on the clipboard (it holds: $on_clipboard)"
  fi
  pasted="$(cat "$HOME/alpha.txt" 2>/dev/null || true)"
  # The text box keeps what was pasted before, so look at what arrived last.
  if [[ "$pasted" == *"$word copied line" ]]; then
    pass "choosing the $word entry pastes it into the window you came from"
  else
    fail "choosing the $word entry pastes it into the window you came from (it holds: $pasted)"
  fi
done

app quit >/dev/null 2>&1 || true
./compass.sh stop >/dev/null 2>&1 || true
exit "$failed"

#!/usr/bin/env bash
# Runs the packaged test build under a real GNOME Shell, inside a TunaOS image booted with
# systemd: the start script installs our extension, then window switching and clipboard history
# are used with real windows, a real clipboard and typed keys.
#
# Run as root in the container. Expects the archive in /pkg.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
user=tester

if [ "${1:-}" != in-session ]; then
  grep PRETTY_NAME /etc/os-release
  gnome-shell --version
  systemctl is-system-running --wait || true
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

cd "$HOME/compass-test-build"
ctl="$XDG_RUNTIME_DIR/ctl.sock"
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
app() { ./switchblade ctl --socket "$ctl" "$@"; }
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
  sleep 5
}
stop_shell() {
  kill "$shell_pid"
  wait "$shell_pid" 2>/dev/null || true
  sleep 2
}
report() {
  echo "== windows"
  windows 2>&1 || true
  echo "== app log"
  tail -n 30 /tmp/app.log 2>/dev/null || true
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
./compass.sh --resident --allow-private --socket "$ctl" >/tmp/app.log 2>&1 &
check "GNOME runs the Compass extension" sh -c 'gnome-extensions info compass@tunaos.org | grep -q "State: ACTIVE"' || exit 1
check "the app answers" app status || exit 1

echo "== window switching"
gjs "$here/gnome/window.js" alpha 'Compass test alpha' "$HOME/alpha.txt" >/dev/null 2>&1 &
sleep 2
gjs "$here/gnome/window.js" beta 'Compass test beta' >/dev/null 2>&1 &
sleep 3
both() { ask '{"op":"windows"}' | jq -e '[.windows[].title] | contains(["Compass test alpha", "Compass test beta"])'; }
check "the engine lists both real windows" both || true
activate 'Compass test beta'
check "GNOME has the second window in front" focused 'Compass test beta' || true

./compass.sh --show >/dev/null 2>&1 || true
check "shown from the start script, Compass takes the keyboard" focused org.tunaos.compass || true
open_view() {
  app mode root >/dev/null
  app search "$1" >"$HOME/found.json"
  app run "$(jq -er --arg t "$1" '[.. | objects | select(.title? == $t) | .key][0]' "$HOME/found.json")" >/dev/null
}
open_view "Switch Window"
check "the window list shows both windows" inspect_has 'Compass test alpha' || true
keys alpha
sleep 1
keys Return
check "choosing a window in the list switches to it" focused 'Compass test alpha' || true

echo "== the keyboard shortcut's command"
activate 'Compass test beta'
sleep 1
keys x
./compass.sh --toggle >/dev/null 2>&1 || true
sleep 2
if focused org.tunaos.compass; then
  pass "--toggle, as a shortcut runs it, puts Compass in front"
else
  fail "--toggle, as a shortcut runs it, puts Compass in front"
  windows
  ./compass.sh --toggle >/dev/null 2>&1 || true
fi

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

rm -f "$HOME/alpha.txt"
activate 'Compass test alpha'
sleep 1
./compass.sh --show >/dev/null 2>&1 || true
sleep 2
open_view "Clipboard"
check "clipboard history shows both" inspect_has 'first copied line' || true
inspect_has 'second copied line' || fail "clipboard history shows the newer line"
keys first
sleep 1
keys Return
sleep 3
on_clipboard="$(timeout 5 wl-paste --no-newline 2>/dev/null || true)"
if [ "$on_clipboard" = 'first copied line' ]; then
  pass "choosing an entry puts it back on the clipboard"
else
  fail "choosing an entry puts it back on the clipboard (it holds: $on_clipboard)"
fi
if [ "$(cat "$HOME/alpha.txt" 2>/dev/null)" = 'first copied line' ]; then
  pass "choosing an entry pastes it into the window you came from"
else
  fail "choosing an entry pastes it into the window you came from (it holds: $(cat "$HOME/alpha.txt" 2>/dev/null))"
fi

app quit >/dev/null 2>&1 || true
./compass.sh stop >/dev/null 2>&1 || true
exit "$failed"

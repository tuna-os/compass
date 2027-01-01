#!/usr/bin/env bash
# Runs the packaged test build under a real GNOME Shell, inside a TunaOS image booted with
# systemd: every library resolves, the start script installs our extension, then window switching
# and clipboard history are used with real windows, a real clipboard and typed keys.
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
  # A login through GNOME also marks the session as graphical, which the desktop portal waits for.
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
gsettings set org.gnome.desktop.interface toolkit-accessibility true
mkdir -p "$HOME/.local/share/gnome-shell/extensions"
cp -r gnome-extension/compass@tunaos.org "$HOME/.local/share/gnome-shell/extensions/"
gsettings set org.gnome.shell enabled-extensions "['compass@tunaos.org']"
start_shell
keys Escape
echo "== packages"
rpm -q xdg-desktop-portal xdg-desktop-portal-gnome gnome-control-center gnome-settings-daemon || true
grep -h UseIn /usr/share/xdg-desktop-portal/portals/gnome.portal || true
cat /usr/share/xdg-desktop-portal/gnome-portals.conf || true
echo "== portal services"
systemctl --user is-active graphical-session.target xdg-desktop-portal xdg-desktop-portal-gnome || true
cat /usr/lib/systemd/user/xdg-desktop-portal-gnome.service
probe="$here/../probe"
try() {
  echo "=================== $1: app id $2"
  timeout 60 gjs "$probe/portal.js" "$2" >/tmp/portal.log 2>&1 &
  local pid=$!
  sleep 10
  cat /tmp/portal.log
  echo "-- windows"
  windows || true
  echo "-- screen"
  timeout 20 gjs "$probe/a11y.js" 2>&1 | grep -iv '^ *panel: $' | head -60 || true
  echo "-- add"
  timeout 20 gjs "$probe/a11y.js" Add || true
  sleep 5
  cat /tmp/portal.log
  echo "-- windows after"
  windows || true
  gsettings list-recursively org.gnome.settings-daemon.global-shortcuts || true
  dconf dump /org/gnome/settings-daemon/global-shortcuts/ || true
  echo "-- press super+space"
  keys super+space
  sleep 2
  cat /tmp/portal.log
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
}
mkdir -p "$HOME/.local/share/applications"
printf '[Desktop Entry]\nType=Application\nName=Compass test build\nExec=true\n' >"$HOME/.local/share/applications/org.tunaos.compass.TestBuild.desktop"
update-desktop-database "$HOME/.local/share/applications" || true
sleep 3
gsettings get org.gnome.desktop.wm.keybindings switch-input-source
try "registered" org.tunaos.compass.TestBuild
echo "=================== second time, same app"
try "again" org.tunaos.compass.TestBuild
echo "=================== portal journal"
journalctl --user -b --no-pager 2>/dev/null | grep -i 'portal\|shortcut' | tail -40 || true
journalctl -b --no-pager 2>/dev/null | grep -i 'xdg-desktop-portal\|GlobalShortcut' | tail -40 || true

#!/usr/bin/env bash
# Runs the packaged test build inside a TunaOS GNOME image: every library resolves, the engine
# answers, and the app opens on Mutter, GNOME's compositor. There is no GNOME Shell in a plain
# container, so the extension (window switching, clipboard) is not covered here.
#
# Expects the archive in /pkg and writes a screenshot to /out.
set -euo pipefail

if [ "${1:-}" != in-session ]; then
  grep PRETTY_NAME /etc/os-release
  gnome-shell --version
  command -v dbus-run-session >/dev/null || dnf -y -q install dbus-daemon
  command -v mutter >/dev/null || dnf -y -q install mutter
  if ! compgen -G '/usr/share/vulkan/icd.d/*.json' >/dev/null; then
    echo "== this image has no Vulkan driver; adding Mesa's, as README.txt says"
    dnf -y -q install mesa-vulkan-drivers
  fi
  tar -xzf /pkg/compass-test-build.tar.gz -C /tmp
  cd /tmp/compass-test-build
  missing=0
  for f in switchblade engine/bin/compass engine/bin/compass-client engine/bin/node engine/libexec/compass/*; do
    if ldd "$f" | grep 'not found'; then
      echo "$f is missing libraries"
      missing=1
    fi
  done
  [ "$missing" -eq 0 ]
  ./switchblade --version
  engine/bin/node --version
  export HOME=/tmp/home XDG_RUNTIME_DIR=/tmp/run
  mkdir -p "$HOME" "$XDG_RUNTIME_DIR"
  chmod 700 "$XDG_RUNTIME_DIR"
  exec dbus-run-session -- bash "$(realpath "$0")" in-session
fi

trap 'echo "== app log"; cat /tmp/app.log 2>/dev/null; echo "== mutter log"; tail -n 40 /tmp/mutter.log' EXIT
mutter --headless --virtual-monitor 1920x1080 --wayland-display wayland-9 >/tmp/mutter.log 2>&1 &
for _ in $(seq 1 30); do
  test -S "$XDG_RUNTIME_DIR/wayland-9" && break
  sleep 1
done
test -S "$XDG_RUNTIME_DIR/wayland-9"

ctl="$XDG_RUNTIME_DIR/ctl.sock"
WAYLAND_DISPLAY=wayland-9 ./compass.sh --resident --allow-private --socket "$ctl" >/tmp/app.log 2>&1 &
for _ in $(seq 1 60); do
  ./switchblade ctl --socket "$ctl" search "browse fonts" >/tmp/search.json 2>/dev/null &&
    grep -q '"title":"Browse Fonts"' /tmp/search.json && break
  sleep 1
done
echo "== the engine answers and its commands are in search"
engine/bin/compass ping
grep -q '"title":"Browse Fonts"' /tmp/search.json

echo "== the window opens on Mutter"
./switchblade ctl --socket "$ctl" mode root
./switchblade ctl --socket "$ctl" show
sleep 3
./switchblade ctl --socket "$ctl" status
./switchblade ctl --socket "$ctl" screenshot /out/tunaos.png
test -s /out/tunaos.png

./switchblade ctl --socket "$ctl" quit
./compass.sh stop

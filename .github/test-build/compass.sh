#!/usr/bin/env bash
# Starts the Compass test build from its own folder. Nothing is installed except the GNOME
# extension, and only when it is missing.
#
#   ./compass.sh            start it, or show it when it is already running
#   ./compass.sh --toggle   show or hide it (bind this to a keyboard shortcut)
#   ./compass.sh stop       stop the test build
set -euo pipefail

here="$(dirname "$(readlink -f "$0")")"
app="$here/switchblade"
engine="$here/engine/bin/compass"
uuid=compass@tunaos.org
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
config_home="${XDG_CONFIG_HOME:-$HOME/.config}"

# The engine finds its helpers and the extension runtime beside itself. These name the rest.
export COMPASS_ENGINE_PROGRAM="$engine"
export COMPASS_NODE="$here/engine/bin/node"
export COMPASS_BUILTIN_ICONS="$here/engine/share/compass/builtin-icons"
# GNOME gives a global shortcut only to a program with an application id. The test build has its
# own, so it does not take over the installed Compass's shortcut.
export COMPASS_APP_ID=org.tunaos.compass.TestBuild

# The process ids of this folder's app, if it is running. Asked of the program each process runs,
# because matching command lines would also match the search for them.
running() {
  local pid
  for pid in $(pgrep -f switchblade); do
    if [ "$(readlink "/proc/$pid/exe" 2>/dev/null)" = "$app" ]; then echo "$pid"; fi
  done
}

if [ "${1:-}" = stop ]; then
  for pid in $(running); do kill "$pid" || true; done
  "$engine" shutdown >/dev/null 2>&1 || true
  echo "The test build is stopped. Your usual Compass starts again the next time you open it."
  exit 0
fi

if [ -n "$(running)" ]; then
  [ $# -gt 0 ] || set -- --show
  exec "$app" "$@"
fi

# The GNOME extension gives Compass window switching and clipboard history.
if command -v gnome-extensions >/dev/null 2>&1 && known="$(gnome-extensions list 2>/dev/null)"; then
  if ! grep -qx "$uuid" <<<"$known"; then
    mkdir -p "$data_home/gnome-shell/extensions/$uuid"
    cp -r "$here/gnome-extension/$uuid/." "$data_home/gnome-shell/extensions/$uuid/"
    echo "Installed the Compass GNOME extension. Log out, log back in, and run this again."
    exit 0
  fi
  gnome-extensions enable "$uuid" || echo "Could not turn the Compass GNOME extension on."
fi

# Only one Compass can answer at a time. This stops the installed one until you open it again.
if command -v flatpak >/dev/null 2>&1; then flatpak kill org.tunaos.compass >/dev/null 2>&1 || true; fi
if command -v systemctl >/dev/null 2>&1; then systemctl --user stop compass.service >/dev/null 2>&1 || true; fi
"$engine" shutdown >/dev/null 2>&1 || true

# A Compass installed without Flatpak keeps its data where this build does, so copy it aside once.
for dir in "$data_home/compass" "$config_home/compass"; do
  if [ ! -e "$here/.started" ] && [ -d "$dir" ] && [ ! -e "$dir.before-test-build" ]; then
    cp -a "$dir" "$dir.before-test-build"
    echo "Copied $dir to $dir.before-test-build"
  fi
done
touch "$here/.started"

# An application id needs a desktop entry of the same name.
mkdir -p "$data_home/applications"
printf '[Desktop Entry]\nType=Application\nName=Compass test build\nExec="%s/compass.sh"\n' \
  "$here" >"$data_home/applications/$COMPASS_APP_ID.desktop"

# The window is drawn with Vulkan. Some TunaOS images come without a Vulkan driver.
if ! compgen -G '/usr/share/vulkan/icd.d/*.json' >/dev/null &&
  ! compgen -G '/etc/vulkan/icd.d/*.json' >/dev/null; then
  echo "This system has no Vulkan driver, so the window may not open. README.txt says how to add one."
fi

if [ $# -eq 0 ]; then
  setsid -f "$app" --resident >"$here/compass.log" 2>&1
  sleep 3
  if [ -z "$(running)" ]; then
    echo "Compass did not stay open. The end of $here/compass.log:"
    tail -n 5 "$here/compass.log"
    exit 1
  fi
  echo "The Compass test build is running. Its log is $here/compass.log"
  exit 0
fi
exec "$app" "$@"

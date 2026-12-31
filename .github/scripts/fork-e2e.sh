#!/usr/bin/env bash
# Runs the engine and the new app together: search finds the engine's commands, and a sample
# extension's list opens in the app. Run it inside dbus-run-session, with HOME,
# XDG_RUNTIME_DIR, XDG_DATA_HOME and SWITCHBLADE_HOME set to scratch directories.
set -euo pipefail

bin="$RUNNER_TEMP/engine-bin"
engine="$bin/compass"
app="$RUNNER_TEMP/app"
ctl="$XDG_RUNTIME_DIR/ctl.sock"
appsock="$XDG_RUNTIME_DIR/compass/app.sock"
pack="$SWITCHBLADE_HOME/config/providers.d/compass.toml"
screens="$RUNNER_TEMP/screens"
ext="$XDG_DATA_HOME/compass/extensions/hello"
mkdir -p "$screens" "$ext" "$XDG_DATA_HOME/compass/support/hello"
cp .github/fixtures/hello-extension/* "$ext/"

COMPASS_EXTENSION_RUNTIME="$bin/runtime.js" COMPASS_EXTENSION_SANDBOX=off "$engine" serve --no-hotkey &
for _ in $(seq 1 60); do
  "$engine" ping 2>/dev/null && break
  sleep 1
done

echo "== The app socket runs the extension and its action"
ask() { printf '%s\n' "$1" | socat -t 10 - "UNIX-CONNECT:$appsock"; }
session=$(ask '{"op":"run","id":"@someone/hello:show"}' | tee /dev/stderr | jq -e .session)
view=''
for _ in $(seq 1 30); do
  view=$(ask "{\"op\":\"view\",\"session\":$session}")
  jq -e '.view.sections[0].items[0]' <<<"$view" >/dev/null && break
  sleep 1
done
echo "$view"
jq -e '.view.sections[0].items[0].title == "hello from the extension"' <<<"$view"
handler=$(jq -er '.view.sections[0].items[0].actions[0].id' <<<"$view")
ask "{\"op\":\"event\",\"session\":$session,\"handler\":\"$handler\"}"
for _ in $(seq 1 30); do
  test -f "$ext/acted.txt" && break
  sleep 1
done
test "$(cat "$ext/acted.txt")" = acted
ask "{\"op\":\"close\",\"session\":$session}"

echo "== The app lists the engine's commands"
"$engine" cmd ls --switchblade-pack >"$pack"
"$app" ext validate "$pack" --json
"$app" ext list --json >"$HOME/packs.json"
grep -q '"title":"Browse Fonts"' "$HOME/packs.json"

Xvfb :99 -screen 0 1920x1080x24 &
xvfb=$!
sleep 2
DISPLAY=:99 "$app" --background --socket "$ctl" &
app_pid=$!
for _ in $(seq 1 60); do
  "$app" ctl --socket "$ctl" inspect >/dev/null 2>&1 && break
  sleep 1
done
"$app" ctl --socket "$ctl" search "browse fonts" | tee "$HOME/search.json"
grep -q '"title":"Browse Fonts"' "$HOME/search.json"

echo "== The app draws the extension's list"
"$app" ctl --socket "$ctl" search "show greeting" | tee "$HOME/greeting.json"
key=$(jq -er '[.. | objects | select(.title? == "Show Greeting") | .key][0]' "$HOME/greeting.json")
"$app" ctl --socket "$ctl" show
"$app" ctl --socket "$ctl" run "$key"
for _ in $(seq 1 30); do
  "$app" ctl --socket "$ctl" inspect >"$HOME/inspect.json"
  grep -q 'hello from the extension' "$HOME/inspect.json" && break
  sleep 1
done
"$app" ctl --socket "$ctl" screenshot "$screens/extension-list.png" || echo "no screenshot"
head -c 6000 "$HOME/inspect.json"
echo
grep -q 'hello from the extension' "$HOME/inspect.json"

"$app" ctl --socket "$ctl" quit
wait "$app_pid"
kill "$xvfb"
"$engine" shutdown
wait

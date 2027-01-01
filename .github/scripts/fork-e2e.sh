#!/usr/bin/env bash
# Runs the engine and the new app together: search finds the engine's commands, a sample
# extension's screens open in the app, and window switching and clipboard history work through a
# stand-in for the GNOME Shell extension. Run it inside dbus-run-session, with HOME,
# XDG_RUNTIME_DIR, XDG_DATA_HOME and SWITCHBLADE_HOME set to scratch directories.
# With PACKAGE_DIR set to an unpacked test build, it runs that build through its start script,
# with extensions sandboxed, instead of the loose CI binaries.
set -Eeuo pipefail

# Says which command failed, and how the app ended if it did.
failed() {
  echo "== Failed at line $1: $2"
  [ -n "${app_pid:-}" ] || return 0
  if kill -0 "$app_pid" 2>/dev/null; then
    echo "the app is still running"
  else
    local status=0
    wait "$app_pid" || status=$?
    echo "the app exited with status $status"
  fi
}
trap 'failed "$LINENO" "$BASH_COMMAND"' ERR

bin="$RUNNER_TEMP/engine-bin"
engine="$bin/compass"
app="$RUNNER_TEMP/app"
ctl="$XDG_RUNTIME_DIR/ctl.sock"
appsock="$XDG_RUNTIME_DIR/compass/app.sock"
pack="$SWITCHBLADE_HOME/config/providers.d/compass.toml"
screens="$RUNNER_TEMP/screens"
ext="$XDG_DATA_HOME/compass/extensions/hello"
support="$XDG_DATA_HOME/compass/support/hello"
mkdir -p "$screens" "$ext" "$support"
cp .github/fixtures/hello-extension/* "$ext/"

# Nothing is started by hand: the app finds no engine, starts this one and writes its pack.
if [ -n "${PACKAGE_DIR:-}" ]; then
  engine="$PACKAGE_DIR/engine/bin/compass"
  app="$PACKAGE_DIR/switchblade"
  start=("$PACKAGE_DIR/compass.sh")
else
  start=("$app")
  export COMPASS_ENGINE_PROGRAM="$engine" COMPASS_EXTENSION_RUNTIME="$bin/runtime.js" COMPASS_EXTENSION_SANDBOX=off
fi
Xvfb :99 -screen 0 1920x1080x24 &
xvfb=$!
sleep 2
# The engine keeps its clipboard history under a key in the keyring.
printf 'ci' | gnome-keyring-daemon --daemonize --unlock --components=secrets >/dev/null
"$bin/mock_shell" >"$HOME/shell-calls.txt" &
shell_pid=$!
# --resident keeps the app running when hidden, as a normal launch does; with a --socket of its
# own it would quit instead. --allow-private lets the check read clipboard rows back; all of it
# here is made up.
DISPLAY=:99 "${start[@]}" --background --resident --allow-private --socket "$ctl" &
app_pid=$!

echo "== The app starts the engine and lists its commands"
for _ in $(seq 1 60); do
  test -s "$pack" && break
  sleep 1
done
"$engine" ping
"$app" ext validate "$pack" --json
"$app" ext list --json >"$HOME/packs.json"
grep -q '"title":"Browse Fonts"' "$HOME/packs.json"

echo "== The app socket runs the extension and its action"
ask() { printf '%s\n' "$1" | socat -t 10 - "UNIX-CONNECT:$appsock"; }
# The first view of session $1 that satisfies the jq filter $2.
view_when() {
  local now=''
  for _ in $(seq 1 30); do
    now=$(ask "{\"op\":\"view\",\"session\":$1}")
    jq -e "$2" <<<"$now" >/dev/null && break
    sleep 1
  done
  echo "$now"
}
file_when_there() {
  for _ in $(seq 1 30); do
    test -f "$1" && return
    sleep 1
  done
  return 1
}
session=$(ask '{"op":"run","id":"@someone/hello:show"}' | tee /dev/stderr | jq -e .session)
view=$(view_when "$session" '.view.sections[0].items[0]')
echo "$view"
jq -e '.view.sections[0].items[0].title == "hello from the extension"' <<<"$view"
handler=$(jq -er '.view.sections[0].items[0].actions[0].id' <<<"$view")
ask "{\"op\":\"event\",\"session\":$session,\"handler\":\"$handler\"}"
file_when_there "$support/acted.txt"
test "$(cat "$support/acted.txt")" = acted
ask "{\"op\":\"close\",\"session\":$session}"

echo "== A detail"
session=$(ask '{"op":"run","id":"@someone/hello:read"}' | jq -e .session)
view=$(view_when "$session" '.view.markdown')
echo "$view"
jq -e '.view.kind == "detail" and .view.markdown == "A detail from the extension"' <<<"$view"
ask "{\"op\":\"close\",\"session\":$session}"

echo "== A grid"
session=$(ask '{"op":"run","id":"@someone/hello:tiles"}' | jq -e .session)
view=$(view_when "$session" '.view.items[0]')
echo "$view"
jq -e '.view.kind == "grid" and .view.columns == 4 and .view.items[0].title == "a blue tile"' <<<"$view"
ask "{\"op\":\"close\",\"session\":$session}"

echo "== A form, filled in and sent"
session=$(ask '{"op":"run","id":"@someone/hello:compose"}' | jq -e .session)
view=$(view_when "$session" '.view.fields[0]')
echo "$view"
jq -e '[.view.fields[].input] == ["text", "checkbox"]' <<<"$view"
handler=$(jq -er '.view.actions[0].id' <<<"$view")
ask "{\"op\":\"submit\",\"session\":$session,\"handler\":\"$handler\",\"values\":[{\"id\":\"who\",\"text\":\"Ada\"},{\"id\":\"loud\",\"checked\":true}]}"
file_when_there "$support/submitted.json"
cat "$support/submitted.json"
echo
jq -e '.who == "Ada" and .loud == true' "$support/submitted.json"
ask "{\"op\":\"close\",\"session\":$session}"

echo "== A command that asks for its argument first"
asked=$(ask '{"op":"run","id":"@someone/hello:greet"}')
echo "$asked"
jq -e '.needs == "arguments" and .view.fields[0].id == "name"' <<<"$asked"
ask '{"op":"run","id":"@someone/hello:greet","values":[{"id":"name","text":"Ada"}]}'
file_when_there "$support/greeted.txt"
test "$(cat "$support/greeted.txt")" = 'hi Ada'

echo "== The app finds the engine's commands"
"$app" ctl --socket "$ctl" search "browse fonts" | tee "$HOME/search.json"
grep -q '"title":"Browse Fonts"' "$HOME/search.json"
"$app" ctl --socket "$ctl" search "quit compass" | grep -q '"title":"Quit Compass"'

# Opens the command titled $1 in the app and waits until the text $2 is on screen.
draws() {
  "$app" ctl --socket "$ctl" mode root
  "$app" ctl --socket "$ctl" search "$1" >"$HOME/found.json" || { cat "$HOME/found.json"; return 1; }
  local key
  key=$(jq -er --arg title "$1" '[.. | objects | select(.title? == $title) | .key][0]' "$HOME/found.json") ||
    { echo "no command titled $1:"; cat "$HOME/found.json"; return 1; }
  "$app" ctl --socket "$ctl" show
  "$app" ctl --socket "$ctl" run "$key"
  for _ in $(seq 1 30); do
    "$app" ctl --socket "$ctl" inspect >"$HOME/inspect.json"
    grep -q "$2" "$HOME/inspect.json" && break
    sleep 1
  done
  "$app" ctl --socket "$ctl" screenshot "$screens/$3.png" || echo "no screenshot"
  head -c 6000 "$HOME/inspect.json"
  echo
  grep -q "$2" "$HOME/inspect.json"
}

echo "== The app draws the extension's list, detail, grid and form"
draws "Show Greeting" "hello from the extension" list
draws "Read Greeting" "Reading a greeting" detail
draws "Greeting Tiles" "a blue tile" grid
draws "Compose Greeting" "Who to greet" form

echo "== The app lists and switches windows through the engine"
ask '{"op":"windows"}' | tee /dev/stderr | jq -e '[.windows[].title] | index("A mock browser window") != null'
draws "Switch Window" "A mock browser window" windows
ask '{"op":"switch","window":1}' | jq -e .done
for _ in $(seq 1 10); do
  grep -q '^ActivateWindow 1$' "$HOME/shell-calls.txt" && break
  sleep 1
done
grep -q '^ActivateWindow 1$' "$HOME/shell-calls.txt"

echo "== The app shows what was copied while it was hidden"
for _ in $(seq 1 30); do
  ask '{"op":"clips","after":0}' >"$HOME/clips.json"
  jq -e '[.clips[]?.text] | index("copied while the app was hidden") != null' "$HOME/clips.json" && break
  sleep 1
done
cat "$HOME/clips.json"
jq -e '[.clips[].text] | index("copied while the app was hidden") != null' "$HOME/clips.json"
# The app catches up when it is next shown.
"$app" ctl --socket "$ctl" hide
sleep 1
"$app" ctl --socket "$ctl" status
draws "Clipboard" "copied while the app was hidden" clipboard

"$app" ctl --socket "$ctl" quit
wait "$app_pid"
kill "$shell_pid" "$xvfb"
# The engine is meant to outlive the app.
"$engine" ping
"$engine" shutdown

# Compass on a Switchblade base

Decided by the maintainer on 2026-12-31: Compass becomes a fork of
[Switchblade](https://github.com/anomalyco/switchblade), keeping the features
Compass has and Switchblade lacks. `main` keeps shipping the current Compass
until this branch can replace it.

## Layout

- The repository root is Switchblade (Blood).
- `engine/` is Compass `main` as it was, including the Rust engine.
- Our changes are commits on top of Switchblade. Take upstream updates with
  `git fetch upstream dev && git merge upstream/dev`. Compass `main` changes
  made meanwhile come over with `git merge -X subtree=engine origin/main`.

## Approach

Keep the Rust engine as a helper process and have the Blood app talk to it,
rather than rewriting it. The engine already runs apart from the launcher window
and speaks over a Unix socket (`engine/crates/compass-ipc`). Its messages are
postcard-encoded, so either it gains a JSON framing or the app gains a postcard
codec. CI shows the engine runs and answers with no launcher window.

## The engine's commands in the app

When the app starts it asks the engine for its command pack and writes it to
`~/.config/switchblade/providers.d/compass.toml`. If nothing answers, it first
starts one: `compass serve --no-hotkey --app`, with `compass` taken from `PATH`,
or the program `COMPASS_ENGINE_PROGRAM` names (empty starts none). The engine keeps
running after the app quits. It has to be built from this branch: a released
Compass refuses `--app` and exits.

- Commands installed while the app runs appear after it restarts.
- An engine that stops while the app runs is not started again.
- Extension commands open in the app. Compass's own commands still run
  `compass cmd launch`, which needs the current window (`compass start --hidden`).
- When the app takes the name `compass`, the engine program needs another one.

## Extension screens

The engine serves `app.sock` beside its own socket: one line of JSON each way
(`engine/crates/compass/src/serve/app_socket.rs`, `app_screens.rs`). The app
draws the answer with the views its plugins use (`src/plugins/engine_screen.blood`).
CI runs a sample extension through a list, a detail, a grid, a form and an
argument prompt (`.github/scripts/fork-e2e.sh`).

Not done yet:

- Grid pictures and colours, and list item icons.
- A form's static text, and `onChange` while typing in a form.
- The search bar's dropdown, pagination and selection change events.
- Actions that should close the window, such as paste and copy.
- OAuth sign-in screens.
- Saving preferences is not covered by CI, which has no keyring.

## To carry over, in order

1. **Identity and updates.** Done: the app calls itself Compass, its Linux
   window is `org.tunaos.compass` with a compass mark, and the updater is off
   (`SWITCHBLADE_UPDATES` in `src/updater/updater_host.blood`). Still named after
   Switchblade until packaging and the data move: the `switchblade` command, the
   `~/.config/switchblade` folders, `switchblade://` links, the macOS and Windows
   art, and the "What's New" notes.
2. **Engine link.** Done, as above.
3. **GNOME.** Done, and tested in CI under a real GNOME Shell 50 on the TunaOS
   Yellowfin image with our extension (`.github/test-build/check-on-gnome.sh`).
   **Switch Window** lists, switches and closes windows through the engine
   (`src/app/app_engine_desktop.blood`); minimize and quit are not offered.
   When the app is shown it adds the text and links copied since it last
   looked, deleting or clearing history also does so in the engine's copy, and
   pasting text goes through the extension. Copied images and files are not
   brought over or pasted this way, and the engine does not say which app a copy
   came from, so the app's skip-by-app rules do not apply to those.
   The Linux shortcut is Super+Space, asked for through the GlobalShortcuts
   portal, which shows its own prompt once. Outside a sandbox the app first tells
   the portal its id (`COMPASS_APP_ID`), which needs a desktop entry of that name.
4. **Window control** on KDE, niri and COSMIC, through the engine.
5. **Extensions.** Raycast and Vicinae extensions, the sandbox, the stores, and
   OAuth stay in the engine. The screens are above; the gaps listed there remain.
6. **Clipboard encryption by default**, and moving an existing Compass profile
   (clipboard, snippets, shortcuts, settings).
7. **dmenu, Rhai scripts, the `compass` command line.**
8. **Packaging.** Flatpak (FlatPark), Homebrew, AppImage, Nix.
   A test build (a tarball with a start script) is made by Fork CI's `Test build` job. The app
   needs a Vulkan driver: the TunaOS Yellowfin GNOME image has none, and the OpenGL fallback did
   not open a window on it without a graphics card. A Flatpak brings its own drivers.

Check by use, because Switchblade has them but we have not tried them: screen
reader support, input methods (Wayland only), speed and memory.

## Before this replaces main

- The list above is done, and the Orca and GNOME checks pass.
- Remove or retune upstream's scheduled workflows: they start running once they
  are on the default branch.
- `main` releases itself daily (`auto-release.yaml`), so merging is releasing.
- Licence: Switchblade is MIT, Compass is GPL-3.0. Code carried over from
  Compass stays GPL-3.0, so the combined app ships as GPL-3.0, keeping
  Switchblade's MIT notice.
- The Rune port (#608) stops: this replaces it.

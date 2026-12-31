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

## Stopgap: the engine's commands in the app

Until the app has its own screens, list the engine's commands in its search:

```sh
compass start --hidden
mkdir -p ~/.config/switchblade/providers.d
compass cmd ls --switchblade-pack > ~/.config/switchblade/providers.d/compass.toml
```

Each entry runs `compass cmd launch`, so its view opens in the current Compass
window, which has to be running. The file is a snapshot: write it again after
installing or removing extensions.

## To carry over, in order

1. **Identity and updates.** Name, app id `org.tunaos.compass`, icon. Turn off
   Switchblade's updater and release service before we package a build (local
   builds already do not update themselves).
2. **Engine link.** Start the engine from the app and answer one request.
3. **GNOME.** Clipboard history while hidden and window switching, through the
   engine and the GNOME Shell extension.
4. **Window control** on KDE, niri and COSMIC, through the engine.
5. **Extensions.** Raycast and Vicinae extensions, the sandbox, the stores, and
   OAuth stay in the engine. New Blood views for lists, grids, details, forms,
   alerts and preferences.
6. **Clipboard encryption by default**, and moving an existing Compass profile
   (clipboard, snippets, shortcuts, settings).
7. **dmenu, Rhai scripts, the `compass` command line.**
8. **Packaging.** Flatpak (FlatPark), Homebrew, AppImage, Nix.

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

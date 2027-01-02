# ADR-0025: The launcher's UI moves from Iced to Rune

**Status:** Accepted · **Date:** 2026-12-24 · Supersedes: ADR-0024 · Replaces ADR-0001 when Rune becomes the default (step 4) · Relates to: ADR-0015, ADR-0019, ADR-0022 · Decides: issue #608

## Context

[ADR-0024](./0024-rune-ui-toolkit-evaluation.md) evaluated [Rune](https://github.com/anomalyco/rune), the native
UI framework from Anomaly, and kept Iced. **The maintainer has overruled that: Compass moves to Rune** (#608).
This record does not reopen the question. It says what `compass-ui` needs from Rune, what Rune already has, and
how the port is laid out.

ADR-0024 worked from public summaries and marked its deciding rows *unknown*. This record reads Rune's source at
[`6e57ad77`](https://github.com/anomalyco/rune/tree/6e57ad774e94b3409cd24ba138678b43e7e9ff5a) (2026-12-23), the
revision tuna-desktop's Runa shell pins, and Runa itself
([tuna-desktop#2719](https://github.com/tuna-os/tuna-desktop/pull/2719), at `4ef74960`). Most of ADR-0024's
blockers turn out to exist in Rune already.

Runa is an open pull request, and the record that adopts it
([tuna-desktop#2713](https://github.com/tuna-os/tuna-desktop/pull/2713)) is not merged. It is evidence that the
approach works, not a dependency.

## What `compass-ui` needs

"Has it" means the code is in Rune at that revision. The last column says where it is proved. Step 2 has landed:
its rows ran on headless Sway, with no patch to Rune.

| Need | Iced today | Rune at `6e57ad77` | Proved in |
|---|---|---|---|
| Layer surface: `top` layer, no exclusive zone | `iced_layershell`, patched `layershellev` | Has it: `OverlaySpec::wayland_layer`, `exclusive_zone`. A full-screen overlay ignores other surfaces' zones unless it asks for `ExclusiveZone::None` | Step 2, done: headless Sway |
| Centred on the output | Empty anchor | **No centred placement**: an edge, a rectangle, the pointer, or `FullScreen`. A full-screen surface that takes the pointer only on the card (`OverlayInput::Regions`) gives the same result | Step 2, done |
| Exclusive keyboard | `KeyboardInteractivity::Exclusive` | Has it: `KeyPolicy::Exclusive` with `OverlayHandle::request_keys`. It gives the keys back if the event loop stalls for about 2 s; `release_keys_on_stall` turns that off. We leave it on | Step 2, done: typed text on Sway |
| Resident window (ADR-0015) | `iced::daemon`; hiding destroys the surface | Has it: `App::windowless`, `OverlayHandle::show` and `hide` from any thread. Hiding destroys the surface here too. `after_presented` and `after_hidden` say when the compositor has done it, so the engine is answered then. A surface whose output is removed goes without `on_availability` saying so; `after_hidden` still runs, which is how the window hears | Step 2, done; show latency against PLAN.md §8 is not measured |
| Click outside to close | A second, backdrop surface of our own | Has it: `OverlaySpec::outside` | Step 3; the step 2 window leaves clicks beside the card to what is under it |
| GNOME, which has no layer-shell | `xdg_toplevel` through winit | **Overlay toplevel role** (`Backing::Toplevel`), chosen over a separate `WindowSpec` because it keeps the resident overlay lifecycle and avoids a second code path. Sets `org.tunaos.compass` via `rune::set_app_id`, uses `OverlayInput::All`, `WaylandSurface::Toplevel`, and a window of the card's size plus `2 * SHADOW_PADDING`, resized when a dmenu list asks for another size and shrunk to fit the smallest display (Rune does not say which one the window is on). It has no HUD, as Iced's toplevel has none, so the engine sends a notification instead. A close from the window manager dismisses it (`rune/patches/0003-overlay-hide-on-window-close-request.patch`); without an engine the process then ends without an error. The overlay has an `on_displays` hook, because Rune re-reads `rune::displays()` only while something asks to hear of changes. It forwards every `El::on_window_focus` change as `WindowFocusChanged`. Limits: `xdg_toplevel` has no protocol centring, stacking or click-through, so Mutter places it; requires `rune/patches/0001-overlay-wait-for-wayland-toplevel-configure.patch` so the overlay waits for the initial `xdg_surface.configure` before presenting and `rune/patches/0002-overlay-allow-wayland-toplevel-role.patch` so `WaylandSurface::Toplevel` skips layer-shell and XWayland even when `zwlr_layer_shell_v1` is advertised | t0 done; t2 (`rune-orca`) and t3 before step 4 |
| Blur | `xdg_toplevel` only, through `compass-wayland-foreign` (ADR-0019) | Has it for layer surfaces and windows: `ext-background-effect-v1`, then KWin's older protocol. This closes a gap Iced has | Step 3 |
| Shortcut inhibition while recording | Our own, on a shared connection | Has it for layer surfaces: `OverlayHandle::set_inhibit_shortcuts` | Step 3, the shortcut recorder: asked for on the layer surface while recording; no real compositor checked |
| Activation token for launched apps | Our own | Has it for layer surfaces: `OverlayHandle::activation_token` | Step 3 |
| Input methods | `iced_winit` | Has `text-input-v3`, in layer surfaces too. Not tried with IBus here | Step 3, the search field |
| Screen readers (ADR-0022) | `compass_ui::semantics` through `compass-a11y-linux` | Has its own AT-SPI bridge. **We keep ours**, see below | The Orca gate, before step 4 |
| Text: ellipsis, Markdown, highlighted code | `compass_ui::elided`, Iced's `markdown` and `highlighter` | Ellipsis is built in. Rune has crates for the other two; not checked against our output | Step 3, per view |
| Icons | PNG, JPEG, and SVG, which Iced draws with the system's fonts | Has all three. **SVG text is left out unless we ask for it**: it needs the `svg-text` feature and fonts we supply, see below | Step 3, the root list |
| Machines without Vulkan | tiny-skia | **Missing for layer surfaces on Linux.** Windows have a CPU fallback, behind the default `cpu-boot` feature. Mesa's software Vulkan works | Before step 4 |
| Tests without a display (t0, t1) | `iced_test`, forced onto wgpu and tiny-skia | `App::headless_runtime` for clicks, keys and layout; `cpu-boot` for pixels | Step 3, per view; Rune t1 paint tier |

**Text in SVG icons.** With Rune's default features an icon made only of `<text>` comes out blank. The `svg-text`
feature draws it, from font bytes we pass: `ImageCache::set_default_svg_fonts` for the image cache, or
`SvgRasterOptions` with `svg_rgba_with_options`. Rune does not look at the system's fonts for this, as Iced does,
so step 3 has to choose and load them. Rune's own colour-icon path passes no fonts even with the feature on, so
such icons must go through the image cache. Keeping `compass-ui`'s `rasterize_svg` is not a way round this: it
gives `resvg` an empty font database, so it draws the same icon blank. Today that affects only masked images,
because Iced draws the rest. The Rune launcher hands the fonts fontconfig picks to the image cache
(`compass-ui-rune/src/fonts.rs`), with a render test on a text-only SVG.

One need is ours, not Rune's. `LauncherApp` is separable from Iced but not free of it. Key handling uses our own
types (`compass_ui::keys`, converted from Iced's in one adapter), and `update` returns our own `compass_ui::task::Task`,
which Iced's adapter turns into Iced work. Windows are `compass_ui::window::Id`, and opening, closing, resizing and
the layer surfaces are effects in that task. What is still Iced's is where events come from (`subscription`), the
sizes messages carry (`iced::Size`, a plain value), and the widget content some pages keep in their state. A second
front end supplies its own events and maps the effects; without that, step 3 would fork the state machine.

## The constraint that shapes the port

**Rune cannot be an optional dependency of the root workspace yet.** Cargo reads a git dependency's manifest even
when the feature that needs it is off, and Cargo older than 1.99 rejects Rune's. Tried on 2026-12-24, with a
small crate whose `ui-rune` feature enables Rune, a committed lockfile and `cargo check --locked`:

| Toolchain | Feature off | Feature on |
|---|---|---|
| 1.94.1 (`rust-toolchain.toml`) | fails: `no matching package named rune found` | not tried |
| 1.96, 1.97.0 | fails, the same way | not tried |
| 1.98.0 (what the Flatpak SDK carries, per `Cargo.toml`) | fails, the same way | fails, the same way |
| 1.99.1 (Rune's own pin) | passes | passes |

So the obvious layout would break the default build, the MSRV (1.89) and the Flatpak, which the issue rules out.

## Decision

1. **Port to Rune, in the four steps of #608**, one pull request at a time for steps 1, 2 and each view of
   step 3. Iced is the default until step 4.

2. **Rune lives in a workspace of its own until step 4**, as Runa does in tuna-desktop: a directory the root
   workspace excludes, with its own `Cargo.lock` and a `rust-toolchain.toml` of 1.99.1. It depends on the root's
   crates by path and builds a launcher on Rune. The `ui-rune` Cargo feature the issue asks for goes on the
   `compass` crate and opens the entry point that takes another front end; it does not name Rune. The root
   lockfile, the MSRV and the Flatpak's `cargo-sources.json` stay as they are. The root `deny.toml` allows
   Rune's pinned source so both workspaces can be checked.

   `compass-ui` and Rune were compiled together this way on 1.99.1. The second lockfile needs two things:
   `winit-core` and its siblings held at the root's `0.31.0-beta.2`, because a fresh resolve picks a later beta
   that `iced_exdevtools` does not compile with, and `libc` at 0.2.191 or later, which Rune requires. The root's
   `[patch.crates-io]` entries must be repeated there. Starting that lockfile as a copy of the root's and running
   `cargo update -p libc` gives both, and keeps every shared crate at the root's version.

   The workspace is [`rune/`](../../../rune). `compass-ui-rune` is the front end, shared by every platform as
   `compass-ui` is; `compass-rune` is the Linux binary, which passes it to `compass::main_with`. Because the second
   lockfile names our own crates too, a change to a root crate's dependencies has to refresh both, and
   `scripts/bump_version.sh` does so for a release.

3. **One pinned revision, starting at `6e57ad77`.** Every Rune line names the same URL and full commit.
   Moving the pin is a pull request of its own.

4. **Patches are files in this repository**, applied by `rune/setup` to a checkout of the pinned revision that
   `[patch]` points at (`rune/.rune`), as [`runa/setup`](https://github.com/tuna-os/tuna-desktop/blob/4ef7496078c86b4244307755bda4df8e1a2733e2/runa/setup)
   does. Each says what it is for and is also reported to Rune, which takes issues but no pull requests.
   Runa carries two (`rune-layer-popups.patch` and `rune-overlay-a11y.patch`) that Compass does not need because
   Compass draws its menus inside the card and keeps its own bridge. Compass currently carries:
   - `rune/patches/0001-overlay-wait-for-wayland-toplevel-configure.patch`: gates `OverlayCore` drawing, prewarm
     presentation, committed readiness, and `wp_presentation_feedback` retry on a Wayland `xdg_toplevel` until
     `rune-window` receives and acknowledges `xdg_surface.configure` (`WindowExtWayland::wayland_wm_state_info()` is
     `Some`), preventing Wayland protocol error 3 (`xdg_surface has never been configured`).
   - `rune/patches/0002-overlay-allow-wayland-toplevel-role.patch`: adds `WaylandSurface::Toplevel` and skips
     `start_layer` and `xwayland` in `OverlayCore::prepare` so `Backing::Toplevel` (`COMPASS_LAYER_SHELL=0` or
     `Family::Gnome`) opens an undecorated `xdg_toplevel` even when `zwlr_layer_shell_v1` is advertised.
   - `rune/patches/0003-overlay-hide-on-window-close-request.patch`: the overlay host ignored
     `WindowEvent::CloseRequested`, so a window manager's close did nothing to a toplevel overlay. It now hides it.

5. **Keep our accessibility tree.** `compass_ui::semantics` describes state, not widgets, so it does not care
   which toolkit draws, and the Orca gate covers it. Rune's `accessibility` and `a11y-tree` features are on by
   default and must be off, so that a screen reader is not given two trees. That takes
   `default-features = false` and a list of the features we do want, `cpu-boot`, `svg` and `svg-text` among them.

6. **Keep our own look.** `design.rs`, `theme.rs` and the presets drive the Rune views. `rune-adwaita` is not
   needed.

## Before Rune is the default

Step 4 waits for all of these:

- Every view is ported, with the render tests of [`RENDER-HARNESSES.md`](../RENDER-HARNESSES.md) from t0 to t3
  green on Rune, along with the wlroots and Orca gates.
- A report-only measurement in `.github/workflows/rune.yaml` records show latency, hidden CPU time, and
  `VmRSS` / `RssAnon + RssShmem` while hidden and shown. It runs after the Rune launcher check on headless
  Sway with lavapipe; its table is in the step summary and its JSON is in the `rune-sway` artifact. These are
  not hardware figures and do not meet the PLAN.md §8 prerequisite; a performance gate still has to follow.
- Show latency, idle CPU and memory meet PLAN.md §8. Runa needed about twice the GTK shell's CPU time to animate
  its overview, with less memory, on one AMD GPU
  ([its measurements](https://github.com/tuna-os/tuna-desktop/blob/4ef7496078c86b4244307755bda4df8e1a2733e2/docs/spec/runa/gpu.md)).
- A machine without a Vulkan driver still gets a launcher.
- The Flatpak SDK carries Rust 1.99 or later. The root's toolchain and MSRV then move, and Rune joins the root
  workspace.
- Done: `deny.toml` allows Rune's pinned git source with its reason; a cargo-deny job checks the Rune workspace's
  advisories, bans, licenses and sources.
- Still open: the Flatpak's `cargo-sources.json` must include Rune's git source after the Flatpak SDK carries Rust
  1.99 or later (see the SDK requirement above).
- The Rune workspace's `rune-text-fonts` crate declares `MIT AND OFL-1.1`; OFL-1.1 permits bundling the font
  software with other software, so `deny.toml` allows OFL-1.1 only as an exception for `rune-text-fonts`.

Removing Iced afterwards also removes the patched `layershellev`, and should let `compass-wayland-foreign`, one
of the three `unsafe` exceptions, go with it.

## Consequences

- Two front ends exist for the length of the port. A change to a view that is already ported has to be made twice.
- Rune is pre-release. Its API moves, crates.io has no release of it, and we carry any patch ourselves. The pin
  bounds that; it does not remove it.
- CI has a job for the Rune workspace (`rune.yaml`), on its own toolchain. It runs for a change to any crate,
  because the Rune launcher builds nearly all of them.
- `the_seam_holds` reads the manifests of both workspaces.
- The Rune t1 paint test runs Rune's `cpu-boot` software rasterizer and checks the card, selection fill,
  selected text and light/dark card colours within layout-reported rectangles; no checks are ignored. It
  proves those pixels on the CPU backend, not Vulkan/wgpu rendering or real-window presentation and blur.
- The Rune window draws `LauncherApp`'s state, the one Iced draws: both take the root list from
  `LauncherApp::root_body`. Step 3 has ported the root list and its icons (a tile's glyph has its shadow, except under a badge),
  the status bar with its clock, the action panel, the confirm questions, and, as rows with their icons and section headings, every list,
  text view and preference, argument or extension form. A font preview is drawn in its family, with the specimen's sizes, bold, italic and rules, and a theme file's row has its colour swatches. Text views and detail panes draw Markdown's structure from `semantics::Block`: headings by level, list items with their marker and indent, code blocks in a monospace face on a filled box, and inline emphasis, strong, strikethrough, code and pressable links from its `spans`, with Rune's own `Span` and `Link` (no patch). A fenced code block in a language the highlighter knows is coloured with Iced's own highlighter and theme (`compass_ui::highlight`). A text file's and a copied text's preview (Search Files, dmenu, clipboard) is drawn as it is, monospace, with its blank lines and indentation, and a tinted card is translucent and asks for blur behind itself (`tests/window.rs`, on a headless runtime: no pixels or real compositor checked). It takes `Dmenu`, `Launch` and `Deeplink` as Iced does, and follows
  later changes to the appearance, text size and `compass.json`. It draws the settings as a sidebar and a form, and
  the first-run flow as a form. It uses the configured font. It shows the HUD with its icon. On the layer surface it asks for the compositor's shortcuts exactly while a shortcut recorder records on a launcher that is on screen, and gives them back on cancel, completion, hide and a lost surface (`tests/shortcuts.rs`, against a fake compositor: that a real one honours the request is not proved). Its overlay opts in to modifier keys, so a shortcut of modifiers alone is recorded when they are released; a release Rune infers, as on focus loss, is ignored (the same tests, on a headless runtime: no real compositor checked). The reading keys scroll as in Iced: on a long script output and a long settings page they move the viewport, stop at both ends and leave the query alone, and Home and End stay a field's while it is being edited (`tests/window.rs`, on a headless runtime: no real compositor checked). It needs no patch: `Tx::scroll_by_f64`, which Rune hides from its docs, `scroll_to_y` and `scroll_to_bottom_instant` do it, so check them when the pin moves. It describes itself to a screen reader through the same AT-SPI tree as Iced:
  `compass` installs the tree for either front end, `LauncherApp` describes itself after every update, and the
  window passes the requests that come back from assistive technology (`accessibility::take_requests`) on as
  `Message::Accessibility`. The window reports its focus when its surface is presented (`WindowFocusChanged(true)`), so the tree is active and the search field is focused; on `Backing::Toplevel` only, `El::on_window_focus` also reports each later loss and gain so `LauncherApp`'s close-on-focus-loss handling hides it when configured (layer surfaces report no loss and close on backdrop press or Escape). The Orca gate (`scripts/tier2/orca.sh`) now runs on Rune: the `rune-orca` job in `tier2.yaml` builds `compass-rune` and passes it as `COMPASS_BIN`. Because `compass-rune` falls back to Rune's overlay `xdg_toplevel` on Mutter, the job reaches the AT-SPI checks and stays report-only (`continue-on-error`) until it has a week of green runs, as the Iced step is. It still has to pass there before step 4. The script starts the Rune window directly (`launcher-child`, not `start`) so any startup failure fails immediately rather than leaving a supervisor answering `ping`. The same job runs the t2 resident-window check (`scripts/tier2/session.sh`) on `compass-rune`, gating: the `start` supervisor's show, hide, repeat activation, 50 summons, engine shutdown and hidden restart, with a live window child that was never restarted. It covers the `xdg_toplevel` fallback on Mutter, not GNOME Shell or a physical keyboard, and its summon figures are report-only.

## What would change this

The direction is the maintainer's. The layout in decision 2 is not: if the Flatpak SDK reaches Rust 1.99 before
step 2 lands, make Rune an ordinary optional dependency behind `ui-rune` and skip the second workspace.

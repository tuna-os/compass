# ADR-0024: Rune as a replacement for Iced: evaluated, not adopted

**Status:** Superseded by [ADR-0025](./0025-the-ui-moves-to-rune.md), which moves the UI to Rune · **Date:** 2026-12-20 · Decides: issue #564 ("switch gui framework from iced to rune")

## Context

Issue #564 asks for a switch from Iced to "rune" and gives no body. The maintainer asked for research,
then the smallest reversible step. "Rune" is ambiguous:

- The `rune` crate on crates.io is the Rune scripting language. It is not a GUI toolkit, and it overlaps with
  `compass-script` (Rhai, see `RHAI-SCRIPTS.md`) rather than with `compass-ui`.
- [anomalyco/rune](https://github.com/anomalyco/rune) is a native, GPU-rendered Rust UI framework from Anomaly
  (the OpenCode team). It has its own renderer, text, layout and springs. The app is a view function from
  state to an element tree. It runs headless, renders to PNG, dumps the element tree and takes scripted input.
  It is MIT licensed, pre-release, consumed as a git dependency pinned to a `dev` rev, and it does not accept
  pull requests ([overview](https://news.lavx.hu/article/anomalyco-rune-a-native-ui-framework-for-rust-apps-2026-11-14),
  [daily.dev](https://daily.dev/posts/rune-a-native-gpu-rendered-rust-ui-framework-for-macos-windows-linux-and-web-xwlukkwrq)).

This ADR takes the second reading. The findings come from public summaries only. Nobody has built or run Rune in
this repository, and the rows marked *unknown* below need that before anyone relies on them.

## Comparison

| Need | Iced today | Rune |
|---|---|---|
| Layer-shell (wlroots, `iced_layershell` and the patched `vendor/layershellev`, ADR-0019 blur bridge) | Working, tested through t2 on Sway | *Unknown.* No layer-shell surface support is documented. Compass would have to own the Wayland surface, keyboard-interactivity and exclusive-zone handling, plus the raw handles ADR-0019 needs for blur. |
| Resident, hidden/shown window (ADR-0015) | Working | *Unknown* |
| Accessibility (AccessKit tree, ADR-0022) | Own AccessKit adapter over our model | *Unknown.* Orca support is checked per PR today, and a regression here is user-visible. |
| t0 logic tests | Unaffected, since logic lives in `compass-core` | Unaffected |
| t1 paint tests (`RENDER-HARNESSES.md`) | Existing harness | Headless PNG and element-tree dump look like a plausible fit, but every golden image would be redone. |
| t2/t3 (Mutter, GNOME VM) | Working | Would need the same layer-shell and window-mapping work as above. |
| Platform seam (`the_seam_holds`) | `compass-ui` is presentation only | A GUI crate with its own Metal/wgpu/platform code is acceptable only if kept out of shared crates. The seam test must keep passing. |
| Stability and supply chain | Released crates on crates.io, MSRV-pinned | Git dependency on a moving `dev` branch, no upstream contributions. `CRATE-AUDIT.md` prefers maintained, released crates. |
| Cross-platform | Linux only today | Targets macOS, Windows, Linux and the web, which would help ADR-0007 if macOS and Windows backends ever land. |

## Decision

Keep Iced. Do not add a Rune prototype or feature flag now.

Reasons:

1. The decisive requirement is layer-shell plus blur plus a resident window, and nothing public shows Rune can
   meet it. A prototype would have to build exactly that, and it is the expensive part.
2. A pre-release git dependency with no upstream contribution path would be a worse supply-chain and
   maintenance position than the one Iced gives.
3. Rune's headless rendering is attractive for t1, but the browser surrogate and the existing paint tier
   already cover that.
4. Replacing the presentation layer would throw away the existing a11y work and the golden images, for no
   user-visible gain.

## Revisit when

Reopen with a prototype behind a Cargo feature (default build unchanged, `compass-ui` untouched) if Rune
documents or ships all of these:

- a layer-shell surface, or an API that exposes raw Wayland handles;
- an AccessKit or AT-SPI tree;
- a tagged release on crates.io.

A prototype would first prove one thing: a Rune window mapped as a layer surface on headless Sway (the t2 wlroots rung) that takes keyboard input.

The `rune` scripting language is a separate question. `compass-script` already uses Rhai, and switching it
would be its own ADR.

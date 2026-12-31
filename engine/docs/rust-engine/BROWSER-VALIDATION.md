# Browser matrix and distribution validation (#318)

**Status:** Matrix and ownership decisions recorded. Live browser and Flatpak runs were not possible in this container. · **Relates to:** ADR-0008, ADR-0012, ADR-0022 §3, issues #315 to #318, [BROWSER-HOST-PROTOTYPE.md](./BROWSER-HOST-PROTOTYPE.md)

## What #318 closes

The bridge and the tab commands are already landed in PRs #405, #413 and #412. This change does not reimplement them. It supplies the release evidence that issue #318 asks for.

The transport proof in `BROWSER-HOST-PROTOTYPE.md` drives `connect`, `tabsChanged` and `focus` through a real `compass-browser-host` process with a fake engine behind it. That proves the framing, the relay and that each browser keeps its own id. It does not prove that a browser installs the manifest, connects on first launch, lists real tabs, focuses a tab, or survives a restart.

This document records the supported combinations, the distribution decisions and the manual pass that supplies the missing evidence. No CI job pretends to run a browser.

## Decision source

ADR-0022 §3 chose a launcher-shipped native messaging host. Flatpak browsers are supported where the browser exposes native messaging to host binaries. Firefox exposes it through the WebExtensions portal. Flatpak Chromium-based browsers are out of scope until they expose it too. The owner delegated these calls in ADR-0018 and ADR-0022, so this document makes them rather than holding the release.

ADR-0008 keeps browser control outside engine core and calls for a release-note notice when tab switching is unavailable at cutover. The launcher package owns the host binary and the manifests. The WebExtension stays in its own package.

## Matrix with the launcher installed as Flatpak

The launcher is a Flatpak in every row. The package must install a host-visible wrapper that starts `/app/bin/compass-browser-host` through `flatpak run`, because the browser spawns the host path outside the sandbox. The install step checks that the wrapper exists.

| Browser | Status | Transport and manifest | Release-note treatment |
| --- | --- | --- | --- |
| Host Firefox | Supported | Native messaging through `~/.mozilla/native-messaging-hosts/org.tunaos.compass.browser.json`. The manifest allowlists the Firefox id `tabs@tunaos.org`. | Listed as a supported combination. |
| Flatpak Firefox | Supported | Native messaging through the WebExtensions portal. The manifest lives in `~/.var/app/org.mozilla.firefox/.mozilla/native-messaging-hosts/`. | Listed as a supported combination. |
| Host Chromium or Chrome | Supported | Native messaging through `~/.config/google-chrome/NativeMessagingHosts/` or `~/.config/chromium/NativeMessagingHosts/`. The manifest allowlists one specific `chrome-extension://` origin. | Listed as a supported combination. |
| Flatpak Chromium or Chrome | Unsupported | No native messaging path is exposed to a host binary, and no portal is agreed for these browsers. | Regression notice retained. See [Regression notice](#regression-notice). |

## Distribution, signing, privacy and updates

The owner delegated these choices in ADR-0018 and ADR-0022. The decision is to keep the WebExtension in the Compass project and publish it under the Compass brand chosen in ADR-0012.

| Item | Decision | State at this commit |
| --- | --- | --- |
| Ownership and name | The Compass project owns and publishes `browser-tabs`, titled "Browser Tabs". Its Firefox id is `tabs@tunaos.org`. The native host is `org.tunaos.compass.browser`. The launcher package owns the host binary and manifests. | The names are in `extensions/browser-tabs/package.json` and `crates/compass-browser-host/src/manifest.rs`. No store account is set up here. |
| Signing and store publication | Submit a signed Firefox build to addons.mozilla.org and a Chrome Web Store build under the same project account. Sideloading is a development path, not a supported channel. | No submission exists. This is a release gate. |
| Privacy disclosure | State on both listings that the extension reads tab titles and URLs, sends them over native messaging to the launcher on the same machine, and sends focus commands back. State that no remote service, analytics or clipboard access is involved. | Not published. Attach this text to each listing before submission and check the final manifest requests no permissions beyond tabs and native messaging. |
| Update channel | Browser stores update the WebExtension. The launcher package updates the host binary and manifests. Keep the native protocol version in step across both, since the host refuses an unknown version. | The host refuses an unknown protocol version. Extension and package versions are not yet tied to a release. |

## Regression notice

Keep this notice in the release notes until Flatpak Chromium-based browsers are supported.

Browser tab search does not work with Flatpak Chromium or Chrome when the launcher is a Flatpak. Use host Firefox, Flatpak Firefox, or host Chromium or Chrome instead.

ADR-0008 requires the notice when tab switching is missing at cutover. The notice also applies when only part of the matrix works, so unsupported combinations are never advertised as supported.

## Manual pass on Bluefin

Run these steps once per supported row and once for the unsupported row. Record the launcher package build and the browser version with the result. Do not mark a row supported from this document alone.

1. Install. Install the Flatpak launcher package, then install the WebExtension from the store listing for the browser under test. Expected: the package places the host binary and the manifests at the paths in the matrix, and the wrapper is executable on the host. The extension is enabled and shows "Browser Tabs" in the browser's extension list. The browser reports no unsigned or unrecognized extension error.
2. First connection. Open one tab, open the launcher and run "Search Browser Tabs". Expected: the tab appears with its title and URL under the browser name. With no tabs open, the empty view reads "No open tabs" and asks you to connect a browser and open a page.
3. Tab updates. Open a new tab and run the command again. Expected: the new tab appears without restarting the launcher. Closing a tab removes it on the next run.
4. Focus. Choose a row from a second window and run "Focus Tab". Expected: that browser window raises and the chosen tab becomes active. A failure keeps the extension view usable.
5. Browser restart. Restart the browser and run the command. Expected: tabs list again on the first run after restart. No manual re-registration is needed.
6. Launcher restart. Restart the launcher and run the command. Expected: tabs list again. The bridge reconnects without a browser restart.
7. Upgrade. Upgrade the launcher package, then restart the browser and the launcher. Expected: the bridge still connects and the tab list still works. Record the host and extension versions together.
8. Unsupported row. Run steps 1 through 3 with Flatpak Chromium or Chrome. Expected: no tabs appear, and the empty view asks you to use a supported browser. Record this as the accepted regression, not a defect to fix by loosening Flatpak permissions.

### Failure guidance

Check the manifest at the path in the matrix. Expected: the JSON names `org.tunaos.compass.browser`, points at a host-visible wrapper that starts the Flatpak binary, and names one explicit extension id or `chrome-extension://` origin.

Reinstall the launcher package to restore the host binary and manifests. Do not grant the browser extra filesystem access, disable the Flatpak sandbox, or add a wildcard origin. Reload the extension in the browser and restart the browser after a manifest change.

When the launcher cannot read tabs, the extension shows "Browser bridge unavailable" with the launcher's error. Record that text with the browser version before filing the failure.

## What this container could not validate

No browser ran here. No Flatpak runtime or store account was available. The checks were reads of ADR-0008, ADR-0022 §3, `crates/compass-browser-host/`, `extensions/browser-tabs/`, `BROWSER-HOST-PROTOTYPE.md` and issues #17 and #315 to #318. They establish the design and the names. They do not establish install, first connection, tab updates, focus, restart or upgrade behavior on Bluefin.

The matrix is a decision record with a pending live pass. Only the manual pass above can close #318.

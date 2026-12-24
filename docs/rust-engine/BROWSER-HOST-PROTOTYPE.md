# Browser host (#315 prototype, #316 bridge): threat model and ownership

**Status:** the transport prototype and the engine/host relay are built; the
browser-side WebExtension and the Bluefin matrix are not · **Relates to:**
ADR-0008, ADR-0022 §3, issues #315–#318

## What #316 added to the prototype

- IPC v28 carries the relay: `Request::BrowserTabs` pushes a browser's tabs into
  an engine-side `BrowserRegistry`, and `Request::BrowserFocusWait` lets the
  host collect focus requests (Compass's IPC is request/response, so the host
  polls rather than receiving a server push).
- Extension workers now get a live `Browser` backed by that registry instead of
  `NoBrowsers`, so `BrowserExtension/getTabs` sees the reported tabs and
  `environment.canAccess(BrowserExtension)` turns true while a browser is
  connected.
- The host binary connects to `$COMPASS_SOCKET` (or the usual runtime-dir
  socket), relays `tabsChanged` messages to the engine, and writes `focus`
  messages back on stdout. It is installed beside the other helper binaries by
  every package target.

Still outside this change: installing the native-host manifests, signing and
publishing the browser-side WebExtension, and the real browser matrix (#318).
The manifest generator in `manifest.rs` exists for the package owner to use;
no running extension writes manifests (ADR-0004).

This records the narrow proof in `crates/compass-browser-host` and the decisions
#315 asks for. ADR-0022 already chose option 1 of ADR-0008 — a small native
messaging host shipped with the launcher — and delegated the ownership/security
tradeoff. Nothing here changes that choice; #316 connected the host to the
engine's IPC socket.

## Protocol v2: the host owns the browser's identity

The engine replaces a browser's tabs by id and drops them on an empty report, so
two live browsers must never share an id. The host is the only source of it:

- It decides the id once, at startup, from how the browser spawned it: Chromium
  passes the caller's `chrome-extension://…/` origin first, and Firefox passes
  the manifest path and then the add-on id. Spawned any other way, it exits with
  an error.
- The id is `family:caller:random`, such as `firefox:tabs@tunaos.org:3f0c…`. The
  random part makes it unique per host process, because Chrome and Chromium run
  the same extension. The id therefore changes when the browser restarts, and
  nothing may store it.
- `connected.browserId` returns the id. `tabsChanged` may repeat it or leave it
  out. A message that names any other id gets an error and is not relayed.

The messages are `connect` and `tabsChanged` in, and `connected`, `ok`, `error`
and `focus` out. v1's `getTabs` and `focusTab` requests are gone: tabs only flow
in and focus only flows out. A v1 `connect` is refused.

A host that is killed cannot report its disconnect. Its tabs then stay listed
until the engine restarts, because the browser's next host has a new id.

## What was proved

`cargo test -p compass-browser-host` spawns the real `compass-browser-host`
binary and drives `connect` → `tabsChanged` → `focus` over its stdin and stdout
using Chrome's native messaging framing (a little-endian u32 length, then JSON),
with a fake engine on `$COMPASS_SOCKET`. The host answers one frame per request,
survives an unknown protocol version, and exits cleanly when the browser closes
the pipe. The framing refuses a zero or >1 MiB length rather than allocating it.

Several hosts reporting into one engine each keep their own tabs, and one
disconnecting leaves the others' in place, for any order of reports, false
claims and restarts (`tests/model_based.rs`).

The engine in these tests is a stand-in with the real registry's replace and
remove rules, and no browser is involved: see
[BROWSER-VALIDATION.md](./BROWSER-VALIDATION.md) for what that leaves open.

## Threat model

| Threat | Boundary | Why it does not apply / how it is met |
|---|---|---|
| Any page on localhost reaches the bridge | network | There is no socket. Native messaging is opened by the browser, for the one extension named in the host manifest. This is why ADR-0022 rejected option 3. |
| A different extension spawns the host | host manifest | `chrome_manifest` / `firefox_manifest` require a specific `chrome-extension://…/` origin or Firefox id; a wildcard is refused. Only the browser's native-host registry decides who may spawn us, so the manifest is trusted input owned by the package. |
| Extension impersonation | native host | The browser fixes the caller's origin or add-on id in the spawn arguments, and the host derives its one id from them. A message may repeat that id but cannot choose it: a `tabsChanged` that names another is refused and not relayed. |
| Replay of a captured `focus` frame | host | Requests have no side effect beyond the browser's own focus action. #316 must not add a privileged action to this channel without its own consent. |
| Oversized / hostile framing | length prefix | Invalid lengths are rejected before allocation; a bad version or malformed JSON gets an error reply and the host keeps serving. |
| Token theft | — | No pairing token exists, so there is none to store. This is the direct consequence of rejecting the localhost transport. |
| Sandbox escape | OS sandbox | The host is subject to the same Flatpak confinement as the launcher. It does not add a filesystem grant; the manifest is written by the package, not by a running extension (ADR-0004's refusal). |

## Install paths and ownership

| Component | Owned by | Linux path |
|---|---|---|
| `compass-browser-host` binary | launcher package | the same `bindir` as `compass` |
| Chrome manifest | launcher package (generated at build time) | `~/.config/google-chrome/NativeMessagingHosts/org.tunaos.compass.browser.json`, also `~/.config/chromium/NativeMessagingHosts/` |
| Firefox manifest | launcher package (generated at build time) | `~/.mozilla/native-messaging-hosts/org.tunaos.compass.browser.json`; Flatpak Firefox uses `~/.var/app/org.mozilla.firefox/.mozilla/native-messaging-hosts/` |
| WebExtension | the tab-search extension (#317) | browser store or sideload, not the launcher package |

The launcher owns the binary and its manifests; the extension owns its own
script and manifest id. Keeping these in different packages is the point of
ADR-0008: a browser vendor change touches the extension and the host manifest,
not launcher core.

## Lifecycle and upgrades

- The browser spawns the host on demand; there is no daemon and no login item.
- A launcher upgrade replaces the binary in place. The manifest points at the
  absolute path, so after an upgrade the next spawn uses the new binary with no
  manifest edit; a different install prefix changes the path and needs the
  manifest regenerated.
- A stale host from an old version answers an unknown-version `connect` with an
  error rather than guessing; the extension reports it and asks the user to
  reinstall rather than falling back to an unproven transport.
- Flatpak upgrades swap the whole runtime, including the host binary.

## Browser support

ADR-0022 limits support to browsers that expose native messaging to host
binaries inside their sandbox: Firefox through the WebExtensions portal is the
target; Flatpak Chromium-based browsers are out of scope until they do. #318
holds the real Bluefin matrix and the distribution/signing decision. This
prototype makes no claim about any browser it has not been spawned by.

## Out of scope here

- #317: the Raycast-compatible tab search extension over `BrowserExtension/*`.
- #318: the real browser matrix, signing and release evidence.

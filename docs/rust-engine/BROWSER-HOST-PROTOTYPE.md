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
  every package target. Tabs are pushed by the extension; the host never pulls
  them.

Still outside this change: installing the native-host manifests, signing and
publishing the browser-side WebExtension, and the real browser matrix (#318).
The manifest generator in `manifest.rs` exists for the package owner to use;
no running extension writes manifests (ADR-0004).

This records the narrow proof in `crates/compass-browser-host` and the decisions
#315 asks for. ADR-0022 already chose option 1 of ADR-0008 — a small native
messaging host shipped with the launcher — and delegated the ownership/security
tradeoff. Nothing here changes that choice; #316 replaced the prototype's
`EmptyTabs` source with a client of the engine's IPC socket, and #432 removed
the pull direction entirely and gave tab pushing one source of browser identity.

## Protocol and identity

The channel is version 2. The extension opens it with
`{"type":"connect","version":2,"browserId":…,"nativeHostName":…}`; the host
replies `connected` with the same two values, or an error if the version is not
2 or either value is blank. `browserId` is the extension's real id for the
browser it runs in, and `nativeHostName` is the manifest name it chose to reach
this binary. Neither is a launcher app id and neither is a default chosen by the
host: no `$COMPASS_BROWSER_ID` fallback assigns a Chromium tab report to Firefox.

The host accepts that `browserId` once, for the life of the process. Every
`{"type":"tabsChanged","browserId":…,"tabs":[…]}` must name the same id; a
different one gets an error reply and is not relayed. The host sends the tabs to
`Request::BrowserTabs` under the handshake id, so the engine sees one stable
owner for that host's tabs. There is no `getTabs` or `focusTab`: tab push is the
only direction into the host, and `focus` is the only direction out.

## What was proved

`cargo test -p compass-browser-host` spawns the real `compass-browser-host`
binary against a stub engine socket and drives `connect` → `tabsChanged` over its
stdin and stdout using Chrome's native messaging framing (a little-endian u32
length, then JSON). The test asserts that the id the engine receives with the
first tab report is the id sent in the handshake, and that a tab report naming a
different browser is refused. The host answers one frame per request, survives
an unknown protocol version, and exits cleanly when the browser closes the pipe.
The framing refuses a zero or >1 MiB length rather than allocating it.

This is the transport and identity proof, not a tab search: #317 builds the
extension that owns the browser UI.

## Threat model

| Threat | Boundary | Why it does not apply / how it is met |
|---|---|---|
| Any page on localhost reaches the bridge | network | There is no socket. Native messaging is opened by the browser, for the one extension named in the host manifest. This is why ADR-0022 rejected option 3. |
| A different extension spawns the host | host manifest | `chrome_manifest` / `firefox_manifest` require a specific `chrome-extension://…/` origin or Firefox id; a wildcard is refused. Only the browser's native-host registry decides who may spawn us, so the manifest is trusted input owned by the package. |
| Extension impersonation | browser's native-host registry | The host does accept a claimed `browserId` in `connect`, but only the browser's registry can spawn this binary for the one extension named in the manifest. Once accepted, the id is fixed for the process and any tab report naming another id is refused, so a second extension cannot file tabs under a different browser. |
| Replay of a captured `tabsChanged` frame | host | A replay restates a tab list under the handshake id; it grants no new capability. `focus` is the only outbound action and carries no privileged side effect beyond the browser's own focus. |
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

- #316: engine IPC for `getTabs`/`focusTab`, production lifecycle and packaging.
- #317: the Raycast-compatible tab search extension over `BrowserExtension/*`.
- #318: the real browser matrix, signing and release evidence.

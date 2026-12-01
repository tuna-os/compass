# Integrating Compass with the gtk-office-suite

Plan for [#427](https://github.com/tuna-os/compass/issues/427). It records which integration
mechanism fits each goal, what is missing on each side, and the order to build things in. It is a
plan, not a promise: each step is its own issue.

The suite is `tuna-os/gtk-office-suite`: Letters, Tables and Decks, and Lifafa (mail), which has
lived in that repository's `lifafa/` directory since 2026-11-13. The standalone `tuna-os/lifafa`
repository is frozen and takes no new work, so suite-side issues, Lifafa's included, go to
`tuna-os/gtk-office-suite`.

## Goals

1. **Search** emails, documents, spreadsheets and slides from Compass.
2. **Quick actions**: compose or reply to mail, create a new document, without opening the app first.
3. **Edit in place**: open a mail attachment (docx/odt/xlsx/pptx/pdf) in the matching suite app,
   edit or sign it, and attach the result to a reply.

## What exists today

| Mechanism | State | Fits |
|---|---|---|
| GNOME Shell `SearchProvider2` (D-Bus) | The suite ships it. Letters, Tables and Decks each install `org.tunaos.<app>.search-provider.ini` (`BusName`, `ObjectPath=/org/tunaos/<app>/SearchProvider`, `Version=2`) and a `.service` file for bus activation. Suite ADR 0014 decides that every app answers from its own data, including Lifafa from its mail cache. Lifafa ships one too, inherited from upstream Hylki: the suite's `lifafa/fork/rebrand.sh` installs it as `org.tunaos.lifafa.search-provider.ini` with `BusName=org.tunaos.lifafa`, but keeps upstream's `ObjectPath=/co/hyprlab/Hylki/SearchProvider`. Compass does not consume any of this. | Goal 1 |
| Rhai scripts | Capabilities: `clipboard.*`, `application.open`, `storage.*`, `notification.send`, `process.execute` ([RHAI-SCRIPTS.md](../rust-engine/RHAI-SCRIPTS.md)). No D-Bus capability. | Goal 2 |
| TypeScript extensions | Raycast-compatible, sandboxed worker. Heavier than the job needs. | Later UI, OAuth |
| Desktop entries | Compass indexes `.desktop` files and their actions. | New-document actions |

The suite's ADR 0014 also says its apps share no daemon. The one cross-process surface is
`GApplication` actions (`open-room`, `start-call`, `share-file` for Lifafa and Mandelbrot). Compass
should use the same surfaces and not ask the suite for a new service.

## Decisions

### 1. Search goes through `SearchProvider2`, discovered at runtime

This is the work tracked in #428. Compass reads `*.search-provider.ini` from
`$XDG_DATA_DIRS/gnome-shell/search-providers/` (the standard location, which also covers Flatpak
exports), and queries each provider by its `BusName` and `ObjectPath`. Nothing about the suite is
hard-coded, so any other app that ships a provider shows up too.

Points the implementation of #428 has to settle:

- **Where it lives.** zbus is Linux-bound, so the D-Bus client goes in `compass-platform-linux`
  behind a `compass-platform` trait, and `compass-core` consumes the trait (see the seam test in
  AGENTS.md). Parsing the `.ini` files is platform-neutral and can live in `compass-core`.
- **Privacy and cost.** A query sent to every provider on every keystroke wakes sleeping apps
  through bus activation. Query only providers the user has left enabled, debounce, give each a
  short timeout, and never block the other results on a slow provider.
- **Ranking.** Provider results are not fuzzy-matched by Compass, since the provider has already
  filtered. They need a rule for where they sit relative to local results (ADR-worthy if it is
  not obvious).
- **Activation.** `ActivateResult` for Enter and `LaunchSearch` for "show all in the app".
- **Settings.** A per-provider on/off list in `compass.json` (schema regenerates with
  `COMPASS_UPDATE_SCHEMA=1`).
- **Flatpak.** Compass needs `--talk-name` for each provider it queries, or a wildcard such as
  `org.tunaos.*`. Narrow grants are the direction of the suite's own sandbox audit, so prefer
  listing names that are present over a broad wildcard.

### 2. Quick actions start as Rhai scripts that call each app's own interface

Compose and new-document do not need results from the app. A script with `process.execute` can run
`letters --new` or an equivalent, and `application.open` can open a `mailto:` URL, which Lifafa
should already handle as the mail handler. Start there, since it needs no change to Compass. The
open question is whether each app has a stable command-line or `GApplication` action for "new
document" and "compose"; that is a request to the suite (sub-issue below), not a Compass change.

A D-Bus capability for Rhai is deliberately not proposed here: it would widen the sandbox for one use,
and `process::run` against a documented CLI is enough.

### 3. Attachment editing is Lifafa's workflow; Compass is not in it

"Open the attachment in the suite app, edit it, attach it to the reply" starts from a message in
Lifafa, not from the launcher. Compass has no part until the user wants to reach a recent document
afterwards, which search (decision 1) already covers. Whether the suite apps can be embedded in
Lifafa as widgets is a question for the suite (its ADR 0014 keeps them as separate Flatpaks, and
Lifafa is AGPL while the suite is GPL, so linking runs one way only). Launching through the
document portal is the working assumption.

### 4. Signing is out of scope for Compass

PAdES/PKCS#7 signing lives in Letters and Lifafa. Nothing in the launcher depends on it.

## Order of work

1. **Compass: #428**, dynamic `SearchProvider2` consumption. Unblocked, and it delivers goal 1 for
   Letters, Tables and Decks with no change on the suite side.
2. **Suite, checked**: Lifafa ships a provider (see the table above), so step 1 covers mail search
   with no suite-side change either. Its object path is not `/org/tunaos/<app>/SearchProvider`,
   which is why #428 must take `ObjectPath` from each `.ini` file rather than derive it.
3. **Suite**: name stable entry points for "new document" and "compose" (desktop actions or
   `GApplication` actions). Desktop actions would also appear in Compass with no script.
4. **Compass**: Rhai example script `suite-quick-actions` in `extensions/rhai-examples/`, using only
   what step 3 names.
5. **Later, and only if wanted**: a TypeScript extension for mail search with its own UI, if
   `SearchProvider2`'s flat result list proves too thin for mail (no threading, no reply action).

## Related Compass issues

- #428: consume `SearchProvider2` (step 1).
- #364: links from outside run installed commands without asking. Any `vicinae://` or URL-scheme
  deeplink that a mail client could use to drive Compass is subject to it, so do not rely on
  deeplinks from mail content.
- #95: Flatpak host `.desktop` indexing. Affects whether Compass sees the suite's desktop actions
  when it is itself sandboxed.
- #6: GNOME Shell integration phase 3.

## Sub-issues

The issue body proposes seven. Only two belong in this repository: #428 and the Rhai script (step
4). The others go to `tuna-os/gtk-office-suite`, Lifafa's included: attachment editing, embeddable
editor, signing. No Lifafa search provider issue is needed, since it already ships. The TypeScript
extension waits on step 5.

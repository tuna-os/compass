# Compass Roadmap

**Last updated**: 2026-12-02 | **Maintainer**: tuna-os maintainers

## Mission

Compass is a fast, keyboard-first launcher for Linux desktops. It provides a
native Rust engine, an Iced interface, and a sandboxed extension runtime while
remaining compatible with the useful parts of the Vicinae and Raycast extension
ecosystems.

## Current Status

Releases ship automatically and are listed on the
[releases page](https://github.com/tuna-os/compass/releases). The Rust engine has replaced the C++ one
([ADR-0021](docs/rust-engine/adr/0021-remove-the-cpp-engine.md)), the
[parity ledger](docs/rust-engine/PARITY.md) tracks what remains against upstream
Vicinae, and Compass is published as a Flatpak in the TunaOS remote and as a
Homebrew bottle in `ublue-os/experimental-tap`. Since v0.28.4 the launcher exposes an accessibility tree on AT-SPI
([#118](https://github.com/tuna-os/compass/issues/118)). An Orca check runs in
`tier2.yaml`; it reports only and does not yet gate a merge.
All four 2026 Q4 goals are done, and
[ISSUE-STATUS.md](docs/rust-engine/ISSUE-STATUS.md) records where each one
landed. Remaining work is tracked in the open issues and the parity ledger.

### Priorities

| Priority | Item | Tracking | Status |
|---|---|---|---|
| P0 | Expose an accessibility tree to assistive technologies | [#118](https://github.com/tuna-os/compass/issues/118) | ✅ Done in v0.28.4 (#341, #348, #351) |
| P1 | Make installation and first-run setup low-friction | [#154](https://github.com/tuna-os/compass/issues/154) | ✅ Done (#167, #350) |
| P1 | Turn measured performance into enforceable gates | [#127](https://github.com/tuna-os/compass/issues/127) | ✅ Done (#169, #334, #339, #349) |

## Quarterly Goals

### 2026 Q4

**Theme**: Make the completed Rust port easier to adopt and maintain.

| Goal | Owner | Tracking | Status |
|---|---|---|---|
| Deliver an accessible launcher surface | tuna-os maintainers | [#118](https://github.com/tuna-os/compass/issues/118) | ✅ Done in v0.28.4 |
| Complete the installation and first-run flow | tuna-os maintainers | [#154](https://github.com/tuna-os/compass/issues/154) | ✅ Done (#167, #350) |
| Enforce startup, input-latency, and memory budgets in CI | tuna-os maintainers | [#127](https://github.com/tuna-os/compass/issues/127) | ✅ Done (#169, #334, #339, #349) |
| Split state and lifecycle responsibilities out of the UI application object | tuna-os maintainers | [#258](https://github.com/tuna-os/compass/issues/258) | ✅ Done (#353) |

### 2027 Q1

Reassess feature priorities after the Q4 adoption and accessibility work. New
features should preserve the parity, sandbox, and performance contracts recorded
in the [parity ledger](docs/rust-engine/PARITY.md) and architecture decisions.

## Technical Debt Backlog

| Item | Issue | Priority | Effort |
|---|---|---|---|
| Browser tab search remains outside the Rust-port scope | [#17](https://github.com/tuna-os/compass/issues/17) | P2 | M |

## How to Contribute

Read [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md), then comment
on the issue you want to own. Run `make format` and `make check-rust` before
submitting a pull request. Larger architectural changes should be discussed in
an issue first and recorded in the
[architecture decision log](docs/rust-engine/adr/README.md).

## Roadmap Governance

The tuna-os maintainers own this roadmap. Update it after major releases and at
quarter boundaries, with issue links and measured status rather than forecasts
presented as completed work. Propose priority changes through a pull request.

Security reports belong in a private
[GitHub security advisory](https://github.com/tuna-os/compass/security/advisories/new).

#!/usr/bin/env python3
"""Fails when the Node the AppImage ships is behind a Node security release.

packaging/appimage/build-appimage.sh pins Node by version and checksum, and
that binary runs every extension for AppImage users and for whoever repackages
the release asset. Nothing else moves the pin: Dependabot here follows actions
only, and the Flatpak, Arch, Nix and Homebrew builds take Node from where they
are built. So this compares the pin with Node's own release index and fails
when a later release of the same major line is marked as a security release.
A later release that is not one is reported and passes.

Reads the index from `--index FILE` when given, else from nodejs.org.
`--selftest` checks the rules without the network.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import urllib.request

PIN_FILE = "packaging/appimage/build-appimage.sh"
INDEX_URL = "https://nodejs.org/dist/index.json"

PIN = re.compile(r"^NODE_VERSION=(v\d+\.\d+\.\d+)$", re.MULTILINE)
VERSION = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")


def parse(version: str) -> tuple[int, int, int] | None:
    """`v22.23.3` as numbers, or None for anything else (a nightly, an rc)."""
    match = VERSION.match(version)
    if not match:
        return None
    major, minor, patch = (int(part) for part in match.groups())
    return (major, minor, patch)


def pinned(script: str) -> str:
    """The version `script` pins. Exactly one pin, or the check means nothing."""
    pins = PIN.findall(script)
    if len(pins) != 1:
        raise SystemExit(f"{PIN_FILE}: expected one NODE_VERSION=vX.Y.Z line, found {len(pins)}")
    return pins[0]


def later(pin: str, index: list[dict]) -> tuple[list[str], list[str]]:
    """Releases after `pin` on its major line: (security releases, the rest)."""
    base = parse(pin)
    if base is None:
        raise SystemExit(f"{pin} is not a release version")
    security, other = [], []
    for release in index:
        version = release.get("version", "")
        numbers = parse(version)
        if numbers is None or numbers[0] != base[0] or numbers <= base:
            continue
        (security if release.get("security") is True else other).append(version)
    return sorted(security, key=parse, reverse=True), sorted(other, key=parse, reverse=True)


def verdict(pin: str, index: list[dict]) -> tuple[bool, str]:
    """Whether the pin passes, and the sentence that says why."""
    if not any(release.get("version") == pin for release in index):
        return False, f"{pin} is not in Node's release index, so nothing can be said about it"
    security, other = later(pin, index)
    if security:
        newest = max(security + other, key=parse)
        return False, (
            f"{PIN_FILE} pins Node {pin}, which is behind {len(security)} security "
            f"release(s): {', '.join(security)}. Move NODE_VERSION and NODE_SHA256 to {newest} "
            f"(the checksum is in https://nodejs.org/dist/{newest}/SHASUMS256.txt)."
        )
    if other:
        return True, f"Node {pin} is behind {', '.join(other)}, none of them a security release"
    return True, f"Node {pin} is the newest release of its line"


def selftest() -> None:
    index = [
        {"version": "v24.1.0", "security": True},
        {"version": "v22.23.5", "security": True},
        {"version": "v22.23.4", "security": False},
        {"version": "v22.23.3", "security": True},
        {"version": "v22.9.0", "security": True},
        {"version": "v22.23.6-rc.1", "security": True},
    ]
    script = "LINUXDEPLOY_VERSION=1\nNODE_VERSION=v22.23.3\nNODE_SHA256=abc\n"
    checks = [
        (pinned(script) == "v22.23.3", "the pin is read from the build script"),
        (later("v22.23.3", index) == (["v22.23.5"], ["v22.23.4"]), "later releases of the line, by kind"),
        (verdict("v22.23.3", index)[0] is False, "behind a security release fails"),
        ("v22.23.5" in verdict("v22.23.3", index)[1], "and names the release to move to"),
        (verdict("v22.23.4", index)[0] is False, "also when a plain release sits in between"),
        (verdict("v22.23.5", index)[0] is True, "the newest of the line passes"),
        (
            verdict("v22.23.4", [r for r in index if r["version"] != "v22.23.5"])[0] is True,
            "behind a plain release passes",
        ),
        (later("v22.23.5", index) == ([], []), "another major line does not count"),
        (later("v22.9.0", index)[0] == ["v22.23.5", "v22.23.3"], "versions compare as numbers, not text"),
        (verdict("v22.99.0", index)[0] is False, "a pin Node never released fails"),
        (parse("v22.23.6-rc.1") is None, "a release candidate is not a release"),
    ]
    failed = [name for ok, name in checks if not ok]
    for name in failed:
        print(f"FAIL: {name}", file=sys.stderr)
    if failed:
        raise SystemExit(1)
    print(f"selftest: {len(checks)} checks ok")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--index", help="Node's dist/index.json, already downloaded")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if args.selftest:
        selftest()
        return
    with open(PIN_FILE, encoding="utf-8") as script:
        pin = pinned(script.read())
    if args.index:
        with open(args.index, encoding="utf-8") as file:
            index = json.load(file)
    else:
        with urllib.request.urlopen(INDEX_URL, timeout=30) as reply:
            index = json.load(reply)
    ok, sentence = verdict(pin, index)
    print(sentence)
    if not ok:
        raise SystemExit(1)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Enforce the testing floor for crates that parse data.

The rule itself is in .claude/skills/compass-testing/SKILL.md. This check only
enforces the cheap, mechanical part: a crate that declares a parser dependency
must have one of four named integration-test files. It cannot tell whether a
test states a property; that is for the skill and the code review.

Crates already on main when this check landed are listed as legacy exceptions.
An exception that no longer applies is an error, so the list cannot grow stale.

Run from the repository root. Python 3.11+ (tomllib), standard library only.
"""

import sys
import tomllib
from pathlib import Path

PARSER_DEPS = frozenset(
    {
        "serde_json",
        "toml",
        "nom",
        "ron",
        "serde_yaml",
        "yaml-rust",
        "quick-xml",
        "json5",
        "csv",
        "pest",
        "winnow",
    }
)
NAMED_TESTS = frozenset(
    {"properties.rs", "proptests.rs", "model_based.rs", "deterministic_sim.rs"}
)
DEPENDENCY_SECTIONS = frozenset(
    {"dependencies", "dev-dependencies", "build-dependencies"}
)

# Only crates that were already here when this check landed. New work gets a
# named test with a stated property, not another entry here.
LEGACY_EXCEPTIONS = frozenset(
    {
        "compass",
        "compass-browser-host",
        "compass-extension-api",
        "compass-input-server",
        "compass-local-storage",
        "compass-platform-linux",
        "compass-sandbox",
        "compass-script",
        "compass-testkit",
        "compass-ui",
        "compass-worker-host",
    }
)


def declared_deps(table: dict) -> set[str]:
    """Collect dependency names, including target-specific dependency tables."""
    names: set[str] = set()
    for key, value in table.items():
        if not isinstance(value, dict):
            continue
        if key in DEPENDENCY_SECTIONS:
            names |= set(value)
        else:
            names |= declared_deps(value)
    return names


def main() -> int:
    manifests = sorted(Path("crates").glob("*/Cargo.toml"))
    if not manifests:
        print("::error::no crate manifests found — run from the repository root")
        return 1

    status = 0
    parser_crates = 0
    unfixed: set[str] = set()

    for manifest in manifests:
        try:
            doc = tomllib.loads(manifest.read_text())
        except (OSError, tomllib.TOMLDecodeError) as err:
            print(f"::error file={manifest}::cannot read manifest: {err}")
            status = 1
            continue

        parsers = sorted(declared_deps(doc) & PARSER_DEPS)
        if not parsers:
            continue
        parser_crates += 1

        crate = manifest.parent.name
        tests_dir = manifest.parent / "tests"
        named = (
            {p.name for p in tests_dir.glob("*.rs")} & NAMED_TESTS
            if tests_dir.is_dir()
            else set()
        )
        if named:
            continue
        unfixed.add(crate)
        if crate in LEGACY_EXCEPTIONS:
            continue

        options = ", ".join(sorted(NAMED_TESTS))
        print(
            f"::error file={manifest}::crate {crate} declares "
            f"{', '.join(parsers)} but has none of {options}. "
            f"Fix: add {manifest.parent}/tests/properties.rs (or another named "
            f"file) with a named test that states its property. Do not add the "
            f"crate to LEGACY_EXCEPTIONS."
        )
        status = 1

    for crate in sorted(LEGACY_EXCEPTIONS - unfixed):
        print(
            "::error file=scripts/ci/check-testing-coverage.py::stale legacy "
            f"exception {crate!r}: it no longer needs an exemption; remove it"
        )
        status = 1

    if parser_crates == 0:
        print("::error::found no crates with parser dependencies — the rule has rotted")
        status = 1

    print(
        f"checked {len(manifests)} crates, {parser_crates} with parser dependencies, "
        f"{len(unfixed)} without a named test, "
        f"{len(LEGACY_EXCEPTIONS)} legacy exceptions"
    )
    return status


if __name__ == "__main__":
    sys.exit(main())

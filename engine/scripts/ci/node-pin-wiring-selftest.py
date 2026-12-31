#!/usr/bin/env python3
"""Regression test for the workflow wiring of scripts/ci/node-pin.py.

`node-pin.py --selftest` proves the check's rules. It cannot notice that no
workflow runs the check, which is how the pin went stale (#461, #498). This
reads the two workflows and fails when that wiring is removed or neutered, and
breaks a copy of each in every such way to show that it does.

PyYAML is on the runner image, as check-workflow-payloads.py also relies on.
"""

from __future__ import annotations

import copy
import re
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
CHECK = "python3 scripts/ci/node-pin.py"
SELFTEST = f"{CHECK} --selftest"
WIRING = "python3 scripts/ci/node-pin-wiring-selftest.py"
REPORT_ON_PR = "${{ github.event_name == 'pull_request' }}"


def load(name: str) -> dict:
    return yaml.safe_load((ROOT / ".github/workflows" / name).read_text(encoding="utf-8"))


def triggers(workflow: dict) -> dict:
    # YAML 1.1 reads the bare key `on` as the boolean true.
    return workflow[True]


def pin_file() -> str:
    """The build script node-pin.py reads, so the path filter follows it."""
    source = (ROOT / "scripts/ci/node-pin.py").read_text(encoding="utf-8")
    match = re.search(r'^PIN_FILE = "([^"]+)"$', source, re.MULTILINE)
    if match is None:
        raise AssertionError("node-pin.py no longer has a PIN_FILE line")
    return match.group(1)


def job_problems(name: str, job: dict | None, commands: list[str]) -> list[str]:
    """Why `job` would not run each of `commands` and fail when it fails."""
    if job is None:
        return [f"there is no {name} job"]
    problems = [f"the {name} job is conditional"] if "if" in job else []
    steps = job.get("steps", [])
    if not any(step.get("uses", "").startswith("actions/checkout@") for step in steps):
        problems.append(f"the {name} job does not check out the repository")
    for command in commands:
        step = next((s for s in steps if s.get("run", "").strip() == command), None)
        if step is None:
            problems.append(f"the {name} job does not run `{command}`")
        elif "if" in step or "continue-on-error" in step:
            problems.append(f"`{command}` can be skipped or ignored")
    return problems


def cargo_deny_problems(workflow: dict) -> list[str]:
    on = triggers(workflow)
    problems = []
    for event in ("push", "pull_request"):
        paths = (on.get(event) or {}).get("paths", [])
        for path in (pin_file(), "scripts/ci/node-pin.py", ".github/workflows/cargo-deny.yaml"):
            if path not in paths:
                problems.append(f"a {event} that changes {path} does not run the workflow")
    if not on.get("schedule"):
        problems.append("the workflow has no schedule")
    job = workflow["jobs"].get("node-pin")
    problems += job_problems("node-pin", job, [CHECK])
    # Ignored on a pull request only: main and the schedule must fail.
    if job is not None and job.get("continue-on-error", False) not in (False, REPORT_ON_PR):
        problems.append("the node-pin job's failure is ignored outside pull requests")
    return problems


def shell_problems(workflow: dict) -> list[str]:
    on = triggers(workflow)
    problems = []
    # `pull_request:` with nothing under it is every pull request.
    if "pull_request" not in on or on["pull_request"]:
        problems.append("the workflow does not run on every pull request")
    job = workflow["jobs"].get("lint")
    problems += job_problems("lint", job, [SELFTEST, WIRING])
    if job is not None and job.get("continue-on-error", False) is not False:
        problems.append("the lint job's failure is ignored")
    return problems


def step(job: dict, command: str) -> dict:
    return next(s for s in job["steps"] if s.get("run", "").strip() == command)


class NodePinWiringTests(unittest.TestCase):
    def assert_refused(self, workflow: dict, problems, breakages: dict) -> None:
        for name, breakage in breakages.items():
            with self.subTest(name):
                # A deep copy keeps the alias shared by the two path lists.
                broken = copy.deepcopy(workflow)
                breakage(broken)
                self.assertNotEqual(problems(broken), [])

    def test_cargo_deny_runs_the_check(self) -> None:
        self.assertEqual(cargo_deny_problems(load("cargo-deny.yaml")), [])

    def test_shell_runs_the_selftests_on_every_pull_request(self) -> None:
        self.assertEqual(shell_problems(load("shell.yaml")), [])

    def test_the_filtered_pin_file_exists(self) -> None:
        self.assertTrue((ROOT / pin_file()).is_file())

    def test_broken_cargo_deny_wiring_is_refused(self) -> None:
        def job(w: dict) -> dict:
            return w["jobs"]["node-pin"]

        self.assert_refused(
            load("cargo-deny.yaml"),
            cargo_deny_problems,
            {
                "build script not in paths": lambda w: triggers(w)["push"]["paths"].remove(pin_file()),
                "check not in paths": lambda w: triggers(w)["push"]["paths"].remove(
                    "scripts/ci/node-pin.py"
                ),
                "pull_request has its own paths": lambda w: triggers(w).update(
                    pull_request={"paths": ["Cargo.lock"]}
                ),
                "no schedule": lambda w: triggers(w).pop("schedule"),
                "no job": lambda w: w["jobs"].pop("node-pin"),
                "job disabled": lambda w: job(w).update({"if": False}),
                "failure always ignored": lambda w: job(w).update({"continue-on-error": True}),
                "no checkout": lambda w: job(w)["steps"].pop(0),
                "only the selftest runs": lambda w: step(job(w), CHECK).update(run=SELFTEST),
                "step failure ignored": lambda w: step(job(w), CHECK).update(
                    {"continue-on-error": True}
                ),
            },
        )

    def test_broken_shell_wiring_is_refused(self) -> None:
        def job(w: dict) -> dict:
            return w["jobs"]["lint"]

        self.assert_refused(
            load("shell.yaml"),
            shell_problems,
            {
                "no pull_request trigger": lambda w: triggers(w).pop("pull_request"),
                "pull requests filtered": lambda w: triggers(w).update(
                    pull_request={"paths": ["scripts/**"]}
                ),
                "no selftest step": lambda w: job(w)["steps"].remove(step(job(w), SELFTEST)),
                "selftest skipped": lambda w: step(job(w), SELFTEST).update({"if": False}),
                "no wiring step": lambda w: job(w)["steps"].remove(step(job(w), WIRING)),
                "job failure ignored": lambda w: job(w).update({"continue-on-error": True}),
            },
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)

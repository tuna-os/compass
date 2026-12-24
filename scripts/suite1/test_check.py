#!/usr/bin/env python3
"""Suite 1 ledger gate: an allowed alternative verdict is not a regression.

    python3 -m unittest scripts/suite1/test_check.py
"""

import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
CHECK = HERE / "check.py"
LEDGER = json.loads((HERE / "expected.json").read_text())
LIVE_KEY = "store.vicinae.rodalies:departures"
ALTERNATE = "rendered-empty"


def outcome(key, verdict):
    extension, command = key.split(":", 1)
    return {
        "extension": extension,
        "command": command,
        "verdict": verdict,
        "pass": verdict in ("rendered", "ran"),
        "detail": "",
    }


class AlternateVerdictTests(unittest.TestCase):
    def run_check(self, ledger, outcomes):
        with tempfile.TemporaryDirectory() as tmp:
            expected = pathlib.Path(tmp) / "expected.json"
            report = pathlib.Path(tmp) / "report.json"
            expected.write_text(json.dumps(ledger))
            report.write_text(json.dumps({
                "total": len(outcomes),
                "passed": sum(o["pass"] for o in outcomes),
                "outcomes": outcomes,
            }))
            return subprocess.run(
                [sys.executable, str(CHECK), str(report), "--expected", str(expected)],
                capture_output=True, text=True, check=False,
            )

    def test_live_entry_accepts_alternate_verdict(self):
        want = LEDGER[LIVE_KEY]
        self.assertEqual(want["verdict"], "rendered")
        self.assertIn(ALTERNATE, want["also"])
        self.assertIn("live", want["why"].lower())
        result = self.run_check({LIVE_KEY: want}, [outcome(LIVE_KEY, ALTERNATE)])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("::error::", result.stdout)

    def test_other_verdict_is_still_a_regression_for_live_entry(self):
        result = self.run_check(
            {LIVE_KEY: LEDGER[LIVE_KEY]}, [outcome(LIVE_KEY, "crashed")]
        )
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("::error::Suite 1 regression", result.stdout)

    def test_non_live_entry_rejects_alternate_verdict(self):
        key = "store.example:not-live"
        result = self.run_check(
            {key: {"verdict": LEDGER[LIVE_KEY]["verdict"]}},
            [outcome(key, ALTERNATE)],
        )
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("::error::Suite 1 regression", result.stdout)

    def test_regeneration_keeps_alternate_verdicts(self):
        with tempfile.TemporaryDirectory() as tmp:
            expected = pathlib.Path(tmp) / "expected.json"
            report = pathlib.Path(tmp) / "report.json"
            expected.write_text(json.dumps({LIVE_KEY: LEDGER[LIVE_KEY]}))
            report.write_text(json.dumps({
                "total": 1,
                "passed": 1,
                "outcomes": [outcome(LIVE_KEY, "rendered")],
            }))
            result = subprocess.run(
                [sys.executable, str(CHECK), str(report), "--expected", str(expected),
                 "--write-expected"],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            written = json.loads(expected.read_text())[LIVE_KEY]
            self.assertEqual(written["also"], LEDGER[LIVE_KEY]["also"])
            self.assertEqual(written["why"], LEDGER[LIVE_KEY]["why"])

    def test_regeneration_keeps_network_dependent(self):
        key = "store.raycast.translate:translate"
        want = {"verdict": "rendered", "network_dependent": "Service Unavailable"}
        with tempfile.TemporaryDirectory() as tmp:
            expected = pathlib.Path(tmp) / "expected.json"
            report = pathlib.Path(tmp) / "report.json"
            expected.write_text(json.dumps({key: want}))
            report.write_text(json.dumps({
                "total": 1,
                "passed": 1,
                "outcomes": [outcome(key, "rendered")],
            }))
            result = subprocess.run(
                [sys.executable, str(CHECK), str(report), "--expected", str(expected),
                 "--write-expected"],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(json.loads(expected.read_text())[key], want)


if __name__ == "__main__":
    unittest.main()

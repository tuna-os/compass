"""What check.py accepts, what it fails, and what --write-expected keeps.

    python3 -m unittest discover -s scripts/suite1 -p 'test_*.py'

check.main() is called in-process: this directory's select.py shadows the
standard library's, which subprocess and unittest.mock both need.
"""

import contextlib
import io
import json
import os
import pathlib
import sys
import tempfile
import unittest

import check

LIVE = {"verdict": "rendered", "also": ["rendered-empty"], "why": "live data"}


class AcceptedAlternativeTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = pathlib.Path(directory.name)
        self.ledger = self.directory / "expected.json"
        # The runs judged here are made up, and must not reach a real job summary.
        summary = os.environ.pop("GITHUB_STEP_SUMMARY", None)
        if summary is not None:
            self.addCleanup(os.environ.__setitem__, "GITHUB_STEP_SUMMARY", summary)
        self.addCleanup(setattr, sys, "argv", sys.argv)

    def check(self, entry, verdict, *flags):
        """Judge one command's verdict against its entry: exit status, output."""
        passed = verdict in ("rendered", "ran")
        report = self.directory / "report.json"
        report.write_text(json.dumps({
            "passed": int(passed),
            "total": 1,
            "outcomes": [{"extension": "ext", "command": "cmd", "verdict": verdict,
                          "pass": passed, "detail": None if passed else "a detail"}],
        }))
        self.ledger.write_text(json.dumps({"ext:cmd": entry}))
        sys.argv = ["check.py", str(report), "--expected", str(self.ledger), *flags]
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            status = check.main()
        return status, out.getvalue()

    def rewritten(self, entry, verdict):
        self.assertEqual(self.check(entry, verdict, "--write-expected")[0], 0)
        return json.loads(self.ledger.read_text())["ext:cmd"]

    def test_an_accepted_alternative_is_a_warning_not_a_regression(self):
        status, out = self.check(LIVE, "rendered-empty")
        self.assertEqual(status, 0)
        self.assertIn("::warning::Suite 1 accepted alternative: ext:cmd", out)
        self.assertNotIn("::error::", out)

    def test_an_unlisted_verdict_is_still_a_regression(self):
        status, out = self.check(LIVE, "crashed")
        self.assertEqual(status, 1)
        self.assertIn("::error::Suite 1 regression: ext:cmd", out)

    def test_without_also_an_empty_frame_is_still_a_regression(self):
        self.assertEqual(self.check({"verdict": "rendered"}, "rendered-empty")[0], 1)

    def test_a_passing_alternative_does_not_ask_for_a_tighter_ledger(self):
        status, out = self.check({"verdict": "error-toast", "also": ["rendered"]}, "rendered")
        self.assertEqual(status, 0)
        self.assertIn("::warning::Suite 1 accepted alternative: ext:cmd", out)
        self.assertNotIn("tighten the ledger", out)

    def test_write_expected_keeps_an_entry_the_run_agrees_with(self):
        for verdict in ("rendered", "rendered-empty"):
            with self.subTest(verdict=verdict):
                self.assertEqual(self.rewritten(LIVE, verdict), LIVE)

    def test_write_expected_keeps_also_when_the_verdict_changes(self):
        self.assertEqual(
            self.rewritten(LIVE, "crashed"),
            {"verdict": "crashed", "also": ["rendered-empty"], "why": "a detail"},
        )


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Regression test for the unreleased-security-fixes workflow's wiring."""

from __future__ import annotations

import re
import unittest
from pathlib import Path

WORKFLOW = Path(__file__).resolve().parents[2] / ".github/workflows/unreleased-security-fixes.yaml"


def subject_pattern() -> re.Pattern[str]:
    workflow = WORKFLOW.read_text(encoding="utf-8")
    match = re.search(r"^\s+--subject '([^']+)'\s*\\\s*$", workflow, re.MULTILINE)
    if match is None:
        raise AssertionError("workflow --subject argument is missing or has changed format")
    return re.compile(match.group(1))


class UnreleasedSecurityFixSubjectTests(unittest.TestCase):
    def test_harden_titles_count_without_matching_longer_words(self) -> None:
        pattern = subject_pattern()

        self.assertIsNotNone(pattern.search("harden extension open and authorize targets (#536)"))
        self.assertIsNone(pattern.search("hardening extension open and authorize targets (#536)"))

class UnreleasedSecurityFixLabelTests(unittest.TestCase):
    def test_labelled_fixes_are_counted_with_read_only_access(self) -> None:
        workflow = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn("ref: c5ffc479983b078915b6ac277ca9d60d323642bd\n", workflow)
        self.assertRegex(workflow, r"(?m)^\s+--github-label security\b")
        self.assertIn(
            "    permissions:\n"
            "      contents: read\n"
            "      pull-requests: read\n"
            "      issues: read\n",
            workflow,
        )
        self.assertRegex(workflow, r"(?m)^\s+GH_TOKEN: \$\{\{ github\.token \}\}$")


if __name__ == "__main__":
    unittest.main(verbosity=2)

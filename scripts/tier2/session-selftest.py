#!/usr/bin/env python3
"""Controls for session.sh's binary mode (`COMPASS_BIN`, ADR-0025).

CI runs session.sh on real Mutter against `compass-rune`. This runs it against
a stub `compass` that behaves as `start` does (a supervisor with an engine and
a window child), each scenario staged to fail one way, and asserts that the
check:

    passes a launcher that keeps one window for the whole session     (control)
    fails when `show` is acknowledged with no window child alive
    fails when the supervisor had to start the window again
    fails when the window does not reopen
    fails when the engine outlives its `start`

and that no process of the session survives any of those.

It also holds the property that the Rune job runs the check, gating.

Needs no compositor. Run it directly; it exits non-zero if a control behaves
wrongly.
"""

from __future__ import annotations

import os
import signal
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SESSION = HERE / "session.sh"
WORKFLOW = HERE.parents[1] / ".github" / "workflows" / "tier2.yaml"

COMPASS = r"""#!/usr/bin/env bash
shift 2  # --socket PATH
alive() { [ -s "$1" ] && kill -0 "$(<"$1")" 2>/dev/null; }
case "$1" in
  ping) alive "$STUB_DIR/engine" ;;
  start)
    alive "$STUB_DIR/supervisor" && exit 0
    echo $$ > "$STUB_DIR/supervisor"
    "$0" --socket x serve &
    echo $! >> "$STUB_DIR/pids"
    if [ "$STUB" = restarts ]; then
      echo "WARN the launcher stopped; starting it again"
    fi
    if [ "$STUB" != windowless ]; then
      "$0" --socket x launcher-child &
      echo $! >> "$STUB_DIR/pids"
    fi
    if [ "$STUB" = orphans ]; then wait $!; else wait; fi ;;
  serve)
    echo $$ > "$STUB_DIR/engine"
    while :; do sleep 0.1; done ;;
  launcher-child)
    sleep 0.3
    while alive "$STUB_DIR/engine"; do sleep 0.1; done ;;
  show)
    alive "$STUB_DIR/engine" || exit 1
    if [ "$STUB" = no-reopen ] && [ -e "$STUB_DIR/hidden" ]; then exit 1; fi ;;
  hide) alive "$STUB_DIR/engine" && : > "$STUB_DIR/hidden" ;;
  shutdown)
    if [ "$STUB" = orphans ]; then
      pkill -P "$(<"$STUB_DIR/supervisor")" -f launcher-child
    else
      kill "$(<"$STUB_DIR/engine")"
    fi ;;
esac
"""


def running(pid: int) -> bool:
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return False
    return stat.rsplit(")", 1)[1].split()[0] != "Z"


class SessionBinaryMode(unittest.TestCase):
    def run_session(self, scenario: str) -> subprocess.CompletedProcess[str]:
        with tempfile.TemporaryDirectory() as scratch:
            stub_dir = Path(scratch)
            compass = stub_dir / "compass-stub"
            compass.write_text(COMPASS)
            compass.chmod(0o755)
            # The 50 summon cycles sleep between frames; the stub draws none.
            sleep = stub_dir / "sleep"
            sleep.write_text('#!/bin/sh\nexec /usr/bin/sleep 0.02\n')
            sleep.chmod(0o755)
            env = dict(
                os.environ,
                COMPASS_BIN=str(compass),
                STUB=scenario,
                STUB_DIR=scratch,
                PATH=f"{scratch}:{os.environ['PATH']}",
                XDG_RUNTIME_DIR=scratch,
                WAYLAND_DISPLAY="stub-0",
                READY_TIMEOUT_S="10",
            )
            done = subprocess.run(
                ["bash", str(SESSION)], env=env, capture_output=True, text=True, timeout=120
            )
            listed = stub_dir / "pids"
            pids = [int(p) for p in listed.read_text().split()] if listed.exists() else []
            deadline = time.monotonic() + 5
            while any(map(running, pids)) and time.monotonic() < deadline:
                time.sleep(0.05)
            survivors = [p for p in pids if running(p)]
            for pid in survivors:
                os.kill(pid, signal.SIGKILL)
            self.assertEqual(survivors, [], done.stderr)
            return done

    def assert_fails(self, scenario: str, reason: str) -> None:
        done = self.run_session(scenario)
        self.assertNotEqual(done.returncode, 0, done.stdout)
        self.assertIn(reason, done.stderr)

    def test_a_launcher_that_keeps_its_window_passes(self) -> None:
        done = self.run_session("ok")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("SESSION PASSED", done.stdout)
        self.assertIn("not comparable", done.stdout)

    def test_show_without_a_live_window_fails(self) -> None:
        self.assert_fails("windowless", "no live window child")

    def test_a_restarted_window_fails(self) -> None:
        self.assert_fails("restarts", "had to be started again")

    def test_a_window_that_does_not_reopen_fails_and_leaves_nothing(self) -> None:
        self.assert_fails("no-reopen", "did not reopen")

    def test_an_engine_that_outlives_its_session_fails_and_is_stopped(self) -> None:
        self.assert_fails("orphans", "engine survived engine shutdown")


class Workflow(unittest.TestCase):
    def test_the_rune_job_runs_the_session_check_gating_and_before_orca(self) -> None:
        job = WORKFLOW.read_text().split("\n  rune-orca:", 1)[1]
        steps = job.split("\n      - ")
        session = [i for i, step in enumerate(steps) if "scripts/tier2/session.sh" in step]
        orca = [i for i, step in enumerate(steps) if "scripts/tier2/orca.sh" in step]
        self.assertEqual(len(session), 1, "the Rune job does not run session.sh")
        self.assertLess(session[0], orca[0])
        self.assertIn("compass-rune", steps[session[0]])
        self.assertNotIn("continue-on-error:", steps[session[0]])
        self.assertIn("/tmp/tier2-session.log", job)


if __name__ == "__main__":
    unittest.main(verbosity=2)

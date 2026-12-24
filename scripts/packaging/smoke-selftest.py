#!/usr/bin/env python3
"""smoke.sh must refuse a package that cannot say where it came from (#543).

Every release up to v0.30.2 reported `commit unknown` and `Provenance: local`,
and the smoke passed all of them. This runs the real smoke.sh against a stub
`compass` that passes every other check, so the exit status is decided by what
`compass version` prints and nothing else.
"""

import os
import pathlib
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parents[2]
SMOKE = ROOT / "scripts/packaging/smoke.sh"
SHA = "0ddb20608c1d2e3f405162738495a6b7c8d9e0f1"

# The socket file stands in for the running engine: `serve` holds it, `ping`
# and `doctor` look for it, `shutdown` removes it.
STUB = """#!/usr/bin/env bash
socket=
if [ "$1" = --socket ]; then socket="$2"; shift 2; fi
case "$*" in
  --version) echo "compass 1.2.3" ;;
  version)
    printf 'Version 1.2.3 (commit %s)\\nBuild: rustc - release - linux/x86_64\\nProvenance: %s\\n' \\
      "$STUB_COMMIT" "$STUB_PROVENANCE" ;;
  "config schema") cat "$STUB_SCHEMA" ;;
  "doctor --json")
    if [ -e "$socket" ]; then live=ok; else live=fail; fi
    printf '{"checks":[{"name":"portal.desktop","status":"fail"},{"name":"ipc.socket","status":"%s"}]}' "$live" ;;
  "doctor --check-only") exit 1 ;;
  "serve --no-hotkey") : > "$socket"; while [ -e "$socket" ]; do sleep 0.05; done ;;
  ping) [ -e "$socket" ] && echo pong ;;
  shutdown) rm "$socket" ;;
  *) echo "stub: unexpected arguments: $*" >&2; exit 64 ;;
esac
"""

# (what, commit, provenance, EXPECT_PROVENANCE, exit status, expected output)
CASES = [
    ("a build with both variables", SHA, "appimage", "appimage", 0, "ok   version names commit"),
    ("a build with neither", "unknown", "local", "appimage", 1, "does not name a commit"),
    ("no commit", "unknown", "appimage", "appimage", 1, "does not name a commit"),
    ("an empty commit", "", "appimage", "appimage", 1, "does not name a commit"),
    ("another package's provenance", SHA, "flatpak", "appimage", 1, "expected 'Provenance: appimage'"),
    ("a longer provenance", SHA, "appimage-x", "appimage", 1, "expected 'Provenance: appimage'"),
    # Arch and Nix set neither variable and ask for neither.
    ("no expectation", "unknown", "local", None, 0, "all smoke checks passed"),
]


def smoke(stub: pathlib.Path, commit: str, provenance: str, expect: str | None):
    env = {k: v for k, v in os.environ.items() if k != "EXPECT_PROVENANCE"}
    env |= {
        "STUB_COMMIT": commit,
        "STUB_PROVENANCE": provenance,
        "STUB_SCHEMA": str(ROOT / "packaging/schema/compass.schema.json"),
    }
    if expect is not None:
        env["EXPECT_PROVENANCE"] = expect
    return subprocess.run(
        [str(SMOKE), "--", str(stub)],
        env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120,
    )


def main() -> int:
    failed = 0
    with tempfile.TemporaryDirectory() as tmp, ThreadPoolExecutor(max_workers=4) as pool:
        stub = pathlib.Path(tmp) / "compass"
        stub.write_text(STUB)
        stub.chmod(0o755)
        # Each smoke has its own home and socket, so they can share the stub.
        runs = [pool.submit(smoke, stub, *case[1:4]) for case in CASES]
        for (what, _, _, _, status, message), future in zip(CASES, runs):
            run = future.result()
            if run.returncode == status and message in run.stdout:
                print(f"ok   {what}: exit {run.returncode}")
            else:
                failed += 1
                print(f"::error::{what}: exit {run.returncode}, expected {status} and {message!r}")
                print(run.stdout)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Selftest for the guest-side flathub.sh heredoc in gnomeos-search-providers.sh.

Property: the runtime install is retried 3 times and, when it keeps failing,
recorded in FAILURE with a non-zero exit; a transient failure leaves no
FAILURE entry and exits 0; a failed Characters install writes an UNCOVERED
line and still exits 0; and the runtime goes in before Characters. The script
is run under sh with stub flatpak/runuser/setpriv/sleep, including without
runuser to verify the setpriv fallback.
"""
import os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
SRC = (HERE / "gnomeos-search-providers.sh").read_text()
FH = re.search(r"<<'FH'\n(.*?)\nFH\n", SRC, re.S).group(1)

FLATPAK = r"""#!/bin/sh
echo "flatpak $*" >> "$STUB_LOG"
case "$*" in
  "remotes --user"*) echo flathub; exit 0;;
  "remotes --system"*) exit 0;;
  "info "*) exit 1;;
  *"install"*)
    for a in "$@"; do case "$a" in
      org.freedesktop.Platform//*) k=platform;; org.gnome.Characters) k=chars;; esac; done
    f="$STUB_STATE/$k.n"; n=$(cat "$f" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$f"
    fail=$(cat "$STUB_STATE/$k.fail" 2>/dev/null || echo 0)
    [ "$n" -le "$fail" ] && exit 1
    exit 0;;
esac
exit 0
"""
RUNUSER = '#!/bin/sh\nwhile [ "$1" != -- ]; do shift; done; shift\nshift  # env\nwhile case "$1" in *=*) true;; *) false;; esac; do shift; done\nexec "$@"\n'
SETPRIV = '#!/bin/sh\nwhile [ "$1" != -- ]; do shift; done; shift\nexec "$@"\n'


def run(plat_fail, chars_fail, runuser=True):
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        bindir, tool_dir, state, out = d / "bin", d / "tools", d / "state", d / "out"
        for p in (bindir, tool_dir, state):
            p.mkdir()
        for name in ("sh", "env", "cat", "mkdir", "grep", "awk", "tee"):
            (tool_dir / name).symlink_to(shutil.which(name))
        stubs = [("flatpak", FLATPAK), ("setpriv", SETPRIV)]
        if runuser:
            stubs.append(("runuser", RUNUSER))
        for name, body in stubs:
            (bindir / name).write_text(body)
        for name in ("sleep", "nm-online", "ip", "curl", "getent"):
            (bindir / name).write_text("#!/bin/sh\nexit 0\n")
        for p in bindir.iterdir():
            p.chmod(0o755)
        (state / "platform.fail").write_text(str(plat_fail))
        (state / "chars.fail").write_text(str(chars_fail))
        (d / "fh.sh").write_text(FH)
        env = dict(os.environ, PATH=f"{bindir}:{tool_dir}",
                   STUB_LOG=str(d / "log"), STUB_STATE=str(state))
        r = subprocess.run(["sh", str(d / "fh.sh"), "u", "1000", str(d / "none"), str(out), "26.08"],
                           env=env, capture_output=True, text=True)
        log = (d / "log").read_text().splitlines()
        fail = (out / "FAILURE").read_text() if (out / "FAILURE").exists() else ""
        network = (out / "network.txt").read_text() if (out / "network.txt").exists() else ""
        return r.returncode, log, fail, network


def installs(log):
    return [l for l in log if " install " in l]


def main():
    rc, log, fail, _ = run(99, 0)
    ins = installs(log)
    assert rc == 1, rc
    assert sum("Platform//26.08" in l for l in ins) == 3, ins
    assert "the 26.08 runtime install failed" in fail, fail
    assert not any("Characters" in l for l in ins), ins

    rc, log, fail, _ = run(1, 0)
    assert rc == 0, rc
    assert sum("Platform//26.08" in l for l in installs(log)) == 2
    assert fail == "", fail

    rc, log, fail, _ = run(0, 99)
    assert rc == 0, rc
    assert "UNCOVERED: Characters could not be installed" in fail, fail

    ins = installs(run(0, 0)[1])
    pi = next(i for i, l in enumerate(ins) if "Platform" in l)
    ci = next(i for i, l in enumerate(ins) if "Characters" in l)
    assert pi < ci, ins

    rc, log, fail, network = run(0, 0, runuser=False)
    assert rc == 0, (rc, fail, log)
    assert any("Platform//26.08" in line for line in installs(log)), log
    assert network.count("session-user-exec: setpriv\n") == 1, network
    print("ok")


if __name__ == "__main__":
    sys.exit(main())

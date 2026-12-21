#!/usr/bin/env python3
"""Selftest the GNOME OS driver's user-execution paths.

Property: the runtime install is retried 3 times and, when it keeps failing,
recorded in FAILURE with a non-zero exit; a transient failure leaves no
FAILURE entry and exits 0; a failed Characters install writes an UNCOVERED
line and still exits 0; and the runtime goes in before Characters. The
flathub.sh, in-guest run.sh, and SSH wrappers all preserve the session
environment and command status with runuser, setpriv, and systemd-run.
"""
import os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
SRC = (HERE / "gnomeos-search-providers.sh").read_text()
FH = re.search(r"<<'FH'\n(.*?)\nFH\n", SRC, re.S).group(1)
RUN = re.search(r"<<'RUN'\n(.*?)\nRUN\n", SRC, re.S).group(1)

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
RUNUSER = '#!/bin/sh\nwhile [ "$1" != -- ]; do shift; done; shift\nexec "$@"\n'
SETPRIV = '#!/bin/sh\nwhile [ "$1" != -- ]; do shift; done; shift\nexec "$@"\n'
SYSTEMD_RUN = '#!/bin/sh\nwhile [ "$1" != env ]; do shift; done\nexec "$@"\n'


def run(plat_fail, chars_fail, runuser=True, setpriv=True):
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        bindir, tool_dir, state, out = d / "bin", d / "tools", d / "state", d / "out"
        for p in (bindir, tool_dir, state):
            p.mkdir()
        for name in ("sh", "env", "cat", "mkdir", "grep", "awk", "tee"):
            (tool_dir / name).symlink_to(shutil.which(name))
        stubs = [("flatpak", FLATPAK)]
        if runuser:
            stubs.append(("runuser", RUNUSER))
        if setpriv:
            stubs.append(("setpriv", SETPRIV))
        stubs.append(("systemd-run", SYSTEMD_RUN))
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


def extract_function(source, indent=""):
    match = re.search(
        rf"(?ms)^{re.escape(indent)}as_user\(\) \{{\n.*?^{re.escape(indent)}\}}",
        source,
    )
    assert match, f"could not find as_user in {source[:80]!r}"
    return match.group(0)


def user_exec_stubs(directory, backend):
    bodies = {
        "runuser": RUNUSER,
        "setpriv": SETPRIV,
        "systemd-run": SYSTEMD_RUN,
    }
    body = bodies[backend].replace(
        "#!/bin/sh\n", "#!/bin/sh\necho " + backend + " >> \"$EXEC_LOG\"\n"
    )
    path = directory / backend
    path.write_text(body)
    path.chmod(0o755)
    for name in ("sh", "env", "cat"):
        (directory / name).symlink_to(shutil.which(name))


def exercise_as_user(source, backend, host_wrapper=False):
    with tempfile.TemporaryDirectory() as temp:
        temp = Path(temp)
        bindir = temp / "bin"
        bindir.mkdir()
        user_exec_stubs(bindir, backend)
        mechanism = temp / "mechanism"
        probe = temp / "probe.sh"
        probe.write_text(
            '#!/bin/sh\n'
            'printf "USER_ENV=%s|%s|%s\\n" "$HOME" "$XDG_RUNTIME_DIR" '
            '"$DBUS_SESSION_BUS_ADDRESS"\n'
            'exit 23\n'
        )
        probe.chmod(0o755)
        source = source.replace(
            "/run/compass-user-exec-mechanism", str(mechanism)
        )
        setup = (
            f'PATH="{bindir}"\nexport PATH\n'
            f'PROBE="{probe}"\n'
            'SESSION_USER=compass\nU=compass\nuidn=1000\nUSER_EXEC_LOGGED=no\n'
            'log() { echo "$*"; }\n'
            'guest() { /bin/bash -c "$1"; }\n'
        )
        command = (
            "set +e\n"
            'as_user sh "$PROBE"\n'
            'rc=$?\nprintf "COMMAND_STATUS=%s\\n" "$rc"\nexit 0\n'
        )
        script = temp / "test.sh"
        script.write_text(setup + source + "\n" + command)
        env = dict(os.environ, PATH=str(bindir), EXEC_LOG=str(temp / "exec.log"))
        result = subprocess.run(
            ["/bin/bash", str(script)], env=env, capture_output=True, text=True
        )
        assert result.returncode == 0, (backend, result.stdout, result.stderr)
        assert "USER_ENV=/home/compass|/run/user/1000|unix:path=/run/user/1000/bus" in result.stdout, (
            backend,
            result.stdout,
            result.stderr,
        )
        assert "COMMAND_STATUS=23" in result.stdout, (backend, result.stdout)
        assert (temp / "exec.log").read_text().strip() == backend
        if host_wrapper:
            assert f"session-user-exec: {backend}" in result.stdout, result.stdout


def installs(log):
    return [l for l in log if " install " in l]


def main():
    rc, log, fail, network = run(99, 0)
    ins = installs(log)
    assert rc == 1, rc
    assert network.count("session-user-exec: runuser\n") == 1, network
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

    rc, log, fail, network = run(0, 0, runuser=False, setpriv=False)
    assert rc == 0, (rc, fail, log)
    assert any("Platform//26.08" in line for line in installs(log)), log
    assert network.count("session-user-exec: systemd-run\n") == 1, network

    rc, log, fail, network = run(99, 0, runuser=False, setpriv=False)
    assert rc == 1, (rc, fail, log)
    assert network.count("session-user-exec: systemd-run\n") == 1, network
    assert sum("Platform//26.08" in l for l in installs(log)) == 3, installs(log)
    assert "the 26.08 runtime install failed" in fail, fail

    guest_as_user = extract_function(RUN)
    ssh_start = SRC.index("  USER_EXEC_LOGGED=no\n  as_user() {")
    ssh_end = SRC.index("\n  for _ in $(seq 1 60); do", ssh_start)
    ssh_as_user = SRC[ssh_start:ssh_end]
    for backend in ("runuser", "setpriv", "systemd-run"):
        exercise_as_user(guest_as_user, backend)
        exercise_as_user(ssh_as_user, backend, host_wrapper=True)
    print("ok")


if __name__ == "__main__":
    sys.exit(main())

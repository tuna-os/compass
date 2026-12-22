#!/usr/bin/env python3
"""Selftest the GNOME OS driver's user-execution paths.

Property: the runtime install is retried 3 times and, when it keeps failing,
recorded in FAILURE with a non-zero exit; a transient failure leaves no
FAILURE entry and exits 0; a failed Characters install writes an UNCOVERED
line and still exits 0; and the runtime goes in before Characters. The
flathub.sh, in-guest run.sh, and SSH wrappers all preserve the session
environment and command status with runuser, setpriv, and systemd-run.

Flatpak storage goes on the scratch disk when it mounts, after the image's own
system installation is copied there, and a scratch disk that does not mount
never fails the setup. The runtime, Characters and the Compass bundle all use
the scope recorded in flathub-remote. `mount` and `chown` are always stubs.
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
  "remotes --user"*) [ -e "$STUB_STATE/no-user-remote" ] || echo flathub; exit 0;;
  "remotes --system"*) cat "$STUB_STATE/system-remotes" 2>/dev/null; exit 0;;
  "remote-add --user"*) [ ! -e "$STUB_STATE/no-user-remote" ]; exit;;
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
# Records each call, and for a bind whether its source already holds the image's
# system remote configuration.
MOUNT = r"""#!/bin/sh
seeded=
[ "$1" = --bind ] && [ -e "$2/repo/config" ] && seeded=" seeded"
echo "mount $*$seeded" >> "$STUB_LOG"
exit "$(cat "$STUB_STATE/mount.rc")"
"""


def run(plat_fail, chars_fail, runuser=True, setpriv=True, mount_rc=None,
        user_remote=True, system_remotes="", cp_ok=True):
    """Run flathub.sh against stubs; mount_rc=None means there is no `mount`."""
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        bindir, tool_dir, state, out = d / "bin", d / "tools", d / "state", d / "out"
        for p in (bindir, tool_dir, state):
            p.mkdir()
        for name in ("sh", "env", "cat", "mkdir", "grep", "awk", "tee", "tail", "chmod"):
            (tool_dir / name).symlink_to(shutil.which(name))
        stubs = [("flatpak", FLATPAK)]
        if runuser:
            stubs.append(("runuser", RUNUSER))
        if setpriv:
            stubs.append(("setpriv", SETPRIV))
        stubs.append(("systemd-run", SYSTEMD_RUN))
        if mount_rc is not None:
            stubs.append(("mount", MOUNT))
            (state / "mount.rc").write_text(str(mount_rc))
        if cp_ok:
            (tool_dir / "cp").symlink_to(shutil.which("cp"))
        else:
            stubs.append(("cp", "#!/bin/sh\nexit 1\n"))
        stubs.append(("chown", '#!/bin/sh\necho "chown $*" >> "$STUB_LOG"\n'))
        stubs.append(("df", "#!/bin/sh\necho DF-OUTPUT\n"))
        if not user_remote:
            (state / "no-user-remote").touch()
        (state / "system-remotes").write_text(system_remotes)
        system = d / "system"
        (system / "repo").mkdir(parents=True)
        (system / "repo" / "config").write_text("image remote\n")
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
                   STUB_LOG=str(d / "log"), STUB_STATE=str(state),
                   COMPASS_SCRATCH_DIR=str(d / "scratch"),
                   COMPASS_SYSTEM_FLATPAK_DIR=str(system),
                   COMPASS_VAR_TMP_DIR=str(d / "vartmp"),
                   COMPASS_USER_HOME=str(d / "home"))
        r = subprocess.run(["sh", str(d / "fh.sh"), "u", "1000", str(d / "none"), str(out), "26.08"],
                           env=env, capture_output=True, text=True)
        log = (d / "log").read_text().replace(str(d), "@").splitlines()

        def read(name):
            return (out / name).read_text() if (out / name).exists() else ""

        run.last = {"stdout": r.stdout, "remote": read("flathub-remote"),
                    "fplog": read("flatpak-install.log")}
        return r.returncode, log, read("FAILURE"), read("network.txt")


def extract_function(source, indent="", name="as_user"):
    match = re.search(
        rf"(?ms)^{re.escape(indent)}{name}\(\) \{{\n.*?^{re.escape(indent)}\}}",
        source,
    )
    assert match, f"could not find {name} in {source[:80]!r}"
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


def check_storage():
    # A scratch disk that is missing, or that will not mount, changes nothing else.
    for mount_rc in (None, 32):
        rc, log, fail, network = run(0, 0, mount_rc=mount_rc)
        assert rc == 0 and fail == "", (mount_rc, rc, fail)
        assert any("Platform//26.08" in l for l in installs(log)), log
        assert not any("--bind" in l for l in log), log
        assert run.last["stdout"].count("note:") == 1, run.last["stdout"]
        assert "scratch: unavailable\n" in network, network
        assert "DF-OUTPUT" in network, network

    rc, log, fail, network = run(0, 0, mount_rc=0)
    assert rc == 0 and fail == "", (rc, fail)
    assert "scratch: mounted\n" in network, network
    mounts = [l for l in log if l.startswith("mount ")]
    assert mounts == [
        "mount -L COMPASSSCR @/scratch",
        "mount --bind @/scratch/flatpak-system @/system seeded",
        "mount --bind @/scratch/var-tmp @/vartmp",
        "mount --bind @/scratch/flatpak-user @/home/.local/share/flatpak",
    ], mounts
    first_flatpak = next(i for i, l in enumerate(log) if l.startswith("flatpak "))
    assert log.index(mounts[-1]) < first_flatpak, log
    owned = " ".join(l for l in log if l.startswith("chown u:u "))
    for path in ("@/scratch/flatpak-user", "@/home/.local", "@/home/.local/share",
                 "@/home/.local/share/flatpak"):
        assert path in owned.split(), (path, owned)

    # Binding an incomplete copy would hide the image's own remote.
    rc, log, _, _ = run(0, 0, mount_rc=0, cp_ok=False)
    assert rc == 0, rc
    assert not any("--bind" in l and "@/system" in l for l in log), log
    assert any("--bind" in l and "@/vartmp" in l for l in log), log

    run(99, 0)
    assert "DF-OUTPUT" in run.last["fplog"], run.last["fplog"]


def check_system_scope():
    remotes = "fedora\toci+https://registry.example\ngnomeos-hub\thttps://dl.flathub.org/repo/\n"
    rc, log, fail, _ = run(0, 0, user_remote=False, system_remotes=remotes)
    assert rc == 0 and fail == "", (rc, fail)
    assert run.last["remote"] == "system gnomeos-hub\n", run.last["remote"]
    ins = installs(log)
    assert len(ins) == 2, ins
    assert all("install --system" in l and " gnomeos-hub " in l for l in ins), ins


def bundle_install(source, indent, recorded):
    """The commands install_bundle runs, as (who, command) lines."""
    with tempfile.TemporaryDirectory() as temp:
        if recorded is not None:
            (Path(temp) / "flathub-remote").write_text(recorded)
        script = (
            f'set -eu\nOUT="{temp}"\nOUTD="{temp}"\n'
            'flatpak() { echo "root: flatpak $*"; }\n'
            'guest() { echo "root: $*"; }\n'
            'as_user() { echo "user: $*"; }\n'
            + extract_function(source, indent, "install_bundle")
            + "\ninstall_bundle || exit 1\n"
        )
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
        assert r.returncode == 0, r.stderr
        return r.stdout.splitlines()


def check_bundle_scope():
    tail = "-y --noninteractive --bundle /tmp/compass.flatpak"
    for source, indent in ((RUN, ""), (SRC, "  ")):
        assert bundle_install(source, indent, "system gnomeos-hub\n") == [
            f"root: flatpak install --system {tail}"]
        for recorded in ("user flathub\n", None):
            assert bundle_install(source, indent, recorded) == [
                f"user: flatpak install --user {tail}"]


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

    check_storage()
    check_system_scope()
    check_bundle_scope()
    print("ok")


if __name__ == "__main__":
    sys.exit(main())

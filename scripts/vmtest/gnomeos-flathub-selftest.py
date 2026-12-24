#!/usr/bin/env python3
"""Selftest the GNOME OS driver's user-execution paths and its verdict.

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

The verdict is ANSWERED only when the engine itself logged a non-empty
Characters answer: no probe result, OCR text or other provider can produce it,
and evidence that cannot tell is UNCOVERED, never NOT ANSWERED. A launcher that
never opened, or never received the query, is named as the reason.

The renderer line (#542) says whether the launcher switched renderer, from ui.log
alone, and the guest's CPU hides F16C by default so that it has to.

The published stable 51 image is preferred to the directory listing, and falls
through to the pinned 51.rc only when it shows no sign of life. An explicit image
never falls back, and an unverified one never boots where a digest is pinned. The
session preparation ends only welcome programs, turns the Characters provider
on (it ships disabled), and always exits 0.
"""
import os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
SRC = (HERE / "gnomeos-search-providers.sh").read_text()
FH = re.search(r"<<'FH'\n(.*?)\nFH\n", SRC, re.S).group(1)
CP = re.search(r"<<'CP'\n(.*?)\nCP\n", SRC, re.S).group(1)
RUN = re.search(r"<<'RUN'\n(.*?)\nRUN\n", SRC, re.S).group(1)
PS = re.search(r"<<'PS'\n(.*?)\nPS\n", SRC, re.S).group(1)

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


ENGINE = "2026-12-22T10:00:00.000000Z  "
DISCOVERED = ENGINE + "INFO compass::serve::search_providers: discovered search providers providers=4\n"
SLOW = ENGINE + "WARN compass_search_provider::serve: search provider answered too slowly for the shell; sent nothing\n"


def answered(provider, results):
    return (f"{ENGINE}DEBUG compass::serve::search_providers: search provider answered "
            f"provider={provider} results={results}\n")


def failed(provider):
    return (f"{ENGINE}WARN compass_search_provider: search provider failed "
            f"provider={provider} err=search provider {provider} did not answer in time\n")


def unreachable(bus):
    return (f"{ENGINE}WARN compass::serve::search_providers: search provider is not reachable; in a "
            f"Flatpak, grant it with `flatpak override --talk-name={bus}` provider={bus} bus_name={bus}\n")


CHARS = "org.gnome.Characters"
INSTALLED = {
    "characters-provider.ini": f"[Shell Search Provider]\nBusName={CHARS}\n",
    # Evidence for a reader. It says yes in every case, and must decide none.
    "characters-probe.txt": "(['1F600'],)\nexit code: 0\n",
    "after-typing.txt": "Characters\nsmiling face\n",
}


def verdict(**files):
    """characters_verdict on a directory of fixture files (`_` is `.`, None is absent)."""
    with tempfile.TemporaryDirectory() as temp:
        fixture = dict(INSTALLED)
        fixture.update({name.replace("__", "-").replace("_", "."): text for name, text in files.items()})
        for name, text in fixture.items():
            if text is not None:
                (Path(temp) / name).write_text(text)
        script = ("set -euo pipefail\n" + extract_function(SRC, name="characters_verdict")
                  + '\nv="$(characters_verdict "$1")"\necho "$v"\n')
        r = subprocess.run(["bash", "-c", script, "sh", temp], capture_output=True, text=True)
        assert r.returncode == 0 and r.stderr == "", (files, r.stderr)
        return r.stdout.strip()


def check_answered_only_when_the_engine_logged_a_characters_answer():
    yes, no, unknown = "VERDICT: ANSWERED", "VERDICT: NOT ANSWERED", "VERDICT: UNCOVERED: "
    calc = answered("org.gnome.Calculator", 1)
    assert verdict(engine_log=DISCOVERED + answered(CHARS, 5)) == yes
    # Installed but silent, while another provider shows that the query arrived.
    assert verdict(engine_log=DISCOVERED + calc) == no
    assert verdict(engine_log=DISCOVERED + calc + answered(CHARS, 0)) == no
    assert verdict(engine_log=DISCOVERED + unreachable(CHARS)) == no
    assert verdict(engine_log=DISCOVERED + failed(CHARS)) == no
    # Nothing shows that a query reached the engine.
    assert verdict(engine_log=DISCOVERED + SLOW) == unknown + "engine.log shows no provider activity"
    for empty in ("", None):
        assert verdict(engine_log=empty) == unknown + "engine.log is empty"
    missing = {"characters__provider_ini": "",
               "characters__info_txt": f"error: {CHARS}/*unspecified*/*unspecified* not installed\n"}
    assert verdict(engine_log=DISCOVERED + calc, **missing) == unknown + "Characters is not installed"
    for name in ("guest__run_log", "driver_log"):
        note = {name: "[gnomeos] note: the engine never answered a ping\n"}
        assert verdict(engine_log=DISCOVERED + calc, **note) == unknown + "the engine never answered a ping"


def state(query, window="open"):
    return (f'{ENGINE}DEBUG compass_ui::state: query="{query}" results=0 selected=0 '
            f"selected_title=none panel=closed window={window}\n")


def check_verdict_names_a_launcher_that_never_opened_or_never_got_the_query():
    unknown = "VERDICT: UNCOVERED: the launcher "
    never_opened, no_query = unknown + "window never opened", unknown + "never received the query smile"
    for ui in ("", "thread 'main' panicked at wgpu\n", state("", "hidden")):
        assert verdict(engine_log=DISCOVERED, ui_log=ui) == never_opened, ui
    typed = state("") + state("smil")
    assert verdict(engine_log=DISCOVERED, ui_log=typed) == no_query
    # Another provider answering `smil` says nothing about `smile`.
    calc = answered("org.gnome.Calculator", 1)
    assert verdict(engine_log=DISCOVERED + calc, ui_log=typed) == no_query
    received = typed + state("smile")
    assert verdict(engine_log=DISCOVERED, ui_log=received) == (
        "VERDICT: UNCOVERED: engine.log shows no provider activity")
    assert verdict(engine_log=DISCOVERED + calc, ui_log=received) == "VERDICT: NOT ANSWERED"
    # ANSWERED stays the engine log's alone.
    for ui in ("", typed, received, None):
        assert verdict(engine_log=DISCOVERED + answered(CHARS, 5), ui_log=ui) == "VERDICT: ANSWERED"


STABLE = "https://os.gnome.org/download/stable/51/gnome_os_x86_64.iso"


def resolved(stable_ok):
    """resolve_gnomeos_url with a curl that lists 51.rc and maybe has the stable link."""
    curl = (
        "curl() {\n"
        '  local url="${!#}"\n'
        '  case "$url" in\n'
        f"    {STABLE}) return {0 if stable_ok else 22} ;;\n"
        "    https://download.gnome.org/gnomeos/) echo '<a href=\"51.rc/\">' ;;\n"
        "    https://download.gnome.org/gnomeos/51.rc/) echo '<a href=\"gnome_os_51.rc-x86_64.iso\">' ;;\n"
        "    https://download.gnome.org/gnomeos/51.rc/*.iso) return 0 ;;\n"
        "    *) return 22 ;;\n"
        "  esac\n}\n")
    script = ("set -euo pipefail\n" + curl + extract_function(SRC, name="resolve_gnomeos_url")
              + "\nresolve_gnomeos_url\n")
    r = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    return r.stdout.strip()


def check_the_stable_51_image_is_preferred_to_the_release_candidate():
    assert resolved(True) == STABLE
    assert resolved(False) == "https://download.gnome.org/gnomeos/51.rc/gnome_os_51.rc-x86_64.iso"


RC = "https://download.gnome.org/gnomeos/51.rc/gnome_os_51.rc-x86_64.iso"
RC_SHA256 = "05e90f7655c7235e9d4ae4ebc0fe83197d3afec696aa5342fe020a783a926883"
FINAL = "https://cdn.example/tag/51.2/gnome_os_51.2-x86_64.iso"
OTHER = "https://example.org/other.iso"
# The ISO's content is its URL. An image named in $LIVE prints the probe's marker,
# one in $EXITS quits at once, and any other only shows firmware noise or nothing.
QEMU = r"""#!/bin/bash
printf '%s\n' "$@" "--end--" >> "$STUB/qemu.args"
serials=(); iso=
for a in "$@"; do case "$a" in
  file:*) serials+=("${a#file:}") ;;
  *media=cdrom*) a="${a#file=}"; iso="$(cat "${a%%,*}")" ;;
esac; done
for f in scratch.img out.img vars.fd; do
  [ -e "$WORK/$f" ] || echo "$f is missing" >> "$STUB/dirty"
  if grep -q USED "$WORK/$f"; then echo "$f is stale" >> "$STUB/dirty"; fi
  echo USED > "$WORK/$f"
done
ls "$WORK"/*.iso | wc -l >> "$STUB/isos"
case " $EXITS " in *" $iso "*) exit 1 ;; esac
[ "${#serials[@]}" -lt 2 ] || printf 'kernel line\r\n\033[31mpanic: 100%%\033[0m\r\n' > "${serials[1]}"
case " $LIVE " in *" $iso "*) echo COMPASS-PROBE-BEGIN >> "${serials[0]}" ;; esac
python3 -I -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$QMP"
exec sleep 300
"""
BOOT_FUNCTIONS = (
    "gh_annotate", "gh_error_tail", "log_tail", "die", "copy_probe",
    "resolve_gnomeos_url", "image_candidates", "image_label", "check_digest", "fetch_image",
    "fresh_disks", "launch_qemu", "stop_qemu", "boot_qemu",
    "ssh_answers", "wait_for_guest", "report_boot_failure", "try_image", "boot_first_live_image")


def one_line_function(name):
    return re.search(rf"(?m)^{name}\(\) \{{ .*\}}$", SRC).group(0)


def boot(live=(), exits=(), url="", sha256="", unpinned="1", rc_sha256=RC_SHA256, cpu=""):
    """boot_first_live_image with a stub QEMU and downloads: (exit code, stdout, files, facts)."""
    with tempfile.TemporaryDirectory() as temp:
        temp = Path(temp)
        for name in ("bin", "out", "work"):
            (temp / name).mkdir()
        stub = temp / "bin" / "qemu-system-x86_64"
        stub.write_text(QEMU)
        stub.chmod(0o755)
        (temp / "vars").write_text("fresh")
        script = "\n".join([
            "set -euo pipefail",
            re.search(r"(?m)^GNOMEOS_RC_URL=.*$", SRC).group(0),
            re.search(r"(?m)^GNOMEOS_RC_SHA256=.*$", SRC).group(0),
            re.search(r"(?m)^GNOMEOS_CPU=.*$", SRC).group(0),
            *(extract_function(SRC, name=n) for n in BOOT_FUNCTIONS),
            *(one_line_function(n) for n in ("log", "gh_error", "serial_alive")),
            # Everything that would leave this process.
            'curl() {\n  local out="" want=no a\n  for a in "$@"; do\n'
            '    if [ "$want" = yes ]; then out="$a"; want=no; fi\n'
            '    [ "$a" != -o ] || want=yes\n  done\n  a="${!#}"\n'
            '  [ -n "$out" ] || return 0\n  echo "$a" >> "$STUB/downloads"; printf %s "$a" > "$out"\n'
            f'  if [ "$a" = {STABLE} ]; then printf %s {FINAL}; else printf %s "$a"; fi\n}}',
            'sha256sum() { if [ "$(cat "$1")" = "$GNOMEOS_RC_URL" ]; then echo "$RC_ACTUAL  x"; else echo "aaaa  x"; fi; }',
            'mke2fs() { :; }\nguest() { return 1; }\nuse_tcp() { :; }\nuse_vsock() { :; }',
            'shot() { echo png > "$OUT/$1.png"; }',
            'ocr_screenshots() { echo "Oh no! 50%" > "$OUT/$1.txt"; }',
            # The stub binds its QMP socket last, so a loaded machine cannot outrun it.
            'sleep() {\n  while [ ! -S "$QMP" ] && kill -0 "$QEMU_PID" 2>/dev/null; do command sleep 0.05; done\n'
            "  command sleep 0.05\n}",
            "boot_first_live_image",
            'echo "BOOTED label=$IMAGE_LABEL sha=$actual channel=$CHANNEL note=$FALLBACK_NOTE"',
            'kill "$QEMU_PID"',
        ])
        env = dict(os.environ, STUB=str(temp), OUT=str(temp / "out"), WORK=str(temp / "work"),
                   PATH=f"{temp / 'bin'}:{os.environ['PATH']}", LIVE=" ".join(live), EXITS=" ".join(exits),
                   GNOMEOS_URL=url, GNOMEOS_SHA256=sha256, GNOMEOS_ALLOW_UNPINNED=unpinned,
                   GNOMEOS_CPU=cpu,
                   RC_ACTUAL=rc_sha256, QMP=str(temp / "work/qmp.sock"), QEMU_PID="", CHANNEL="",
                   VSOCK_DEVICE="0", VSOCK="0", PUBKEY="k", PUBKEY_B64="k", PROBE_B64="k", DRIVER_B64="k",
                   DROPIN_B64="k", OVMF_CODE="code", OVMF_VARS_TEMPLATE=str(temp / "vars"), SSH_PORT="2222",
                   SSH_TRY_S="0", BOOT_ALIVE_S="1", FALLBACK_NOTE="", GITHUB_STEP_SUMMARY="")
        r = subprocess.run(["bash", "-c", script], env=env, capture_output=True, text=True, timeout=120)

        def read(name):
            return (temp / name).read_text() if (temp / name).exists() else ""

        facts = {"downloads": read("downloads").split(), "dirty": read("dirty"),
                 "isos": read("isos").split(),
                 "qemu": [a.splitlines() for a in read("qemu.args").split("--end--\n") if a]}
        files = {p.name: p.read_text() for p in (temp / "out").iterdir()}
        return r.returncode, r.stdout + r.stderr, files, facts


def check_an_image_with_no_sign_of_life_falls_through_to_the_release_candidate():
    for how in ({}, {"exits": (STABLE,)}):
        rc, out, files, facts = boot(live=(RC,), **how)
        assert rc == 0, out
        assert facts["downloads"] == [STABLE, RC], facts
        assert f"BOOTED label=51.rc sha={RC_SHA256} channel=in-guest note=GNOME OS 51.2 did not boot" in out, out
        assert "This evidence is from the fallback image, GNOME OS 51.rc." in out, out
        # Clean disks, one ISO at a time, and the first attempt's files kept.
        assert set(facts["isos"]) == {"1"}, facts
        if how:
            assert out.count("exited at startup; its log is empty") == 2 * 3, out
        else:
            assert facts["dirty"] == "", facts
            assert {"serial-51.2.log", "console-51.2.log", "qemu-51.2.log",
                    "boot-failure-51.2.png"} <= set(files), sorted(files)
            assert "COMPASS-PROBE-BEGIN" in files["serial.log"] and "console.log" not in files, sorted(files)

    rc, out, _, facts = boot()
    assert rc == 1 and facts["downloads"] == [STABLE, RC], (rc, out)
    failure = [l for l in out.splitlines() if l.startswith("::error")][-1]
    assert FINAL in failure and RC in failure, failure


def check_a_live_first_image_does_not_fall_back():
    rc, out, files, facts = boot(live=(STABLE, RC))
    assert rc == 0 and facts["downloads"] == [STABLE], out
    assert out.rstrip().endswith("BOOTED label=51.2 sha=aaaa channel=in-guest note="), out
    assert "::warning" not in out and "console.log" in files, out


def check_an_explicit_image_never_falls_back():
    rc, out, _, facts = boot(live=(RC,), url=OTHER, sha256="aaaa", unpinned="0")
    assert rc == 1 and facts["downloads"] == [OTHER], out
    assert "tried: " + OTHER in out, out


def check_an_image_that_fails_its_digest_never_boots():
    rc, out, _, facts = boot(live=(RC,), rc_sha256="bbbb", unpinned="1")
    assert rc == 1 and facts["downloads"] == [STABLE, RC], out
    assert f"expected {RC_SHA256}, got bbbb" in out, out
    assert not any(RC in " ".join(q) for q in facts["qemu"]) and len(facts["qemu"]) == 1, facts
    # An unpinned stable image is refused outright, not passed over.
    rc, out, _, facts = boot(live=(STABLE, RC), unpinned="0")
    assert rc == 1 and facts["downloads"] == [STABLE] and facts["qemu"] == [], out
    assert "GNOMEOS_SHA256 is not pinned" in out, out


def check_a_boot_failure_reports_its_logs_and_says_when_one_is_empty():
    _, out, _, _ = boot(live=(RC,))
    warnings = [l for l in out.splitlines() if l.startswith("::warning")]
    assert len(warnings) == 1 and "::notice" not in out, out
    for text in (FINAL, "sha256 aaaa", "serial.log: empty", "kernel line%0Apanic: 100%25", "Oh no! 50%25"):
        assert text in warnings[0], (text, warnings[0])
    assert len(warnings[0]) < 3300 and "\x1b" not in warnings[0], warnings[0]


def check_only_the_stable_image_gets_a_kernel_console():
    _, _, _, facts = boot(live=(RC,))
    stable, rc = facts["qemu"]
    # QEMU ends an option value at a single comma.
    extra = ("type=11,value=io.systemd.stub.kernel-cmdline-extra="
             "console=ttyS1,,115200 console=tty0 loglevel=6")
    assert extra in stable, stable
    assert [a.rsplit("/", 1)[1] for a in stable if a.startswith("file:")] == ["serial.log", "console.log"]
    assert not any("kernel-cmdline-extra" in a for a in rc), rc
    assert [a.rsplit("/", 1)[1] for a in rc if a.startswith("file:")] == ["serial.log"], rc


def check_the_guest_cpu_hides_f16c_under_every_profile():
    # A stable image that exits at once goes through all three profiles.
    _, out, _, facts = boot(live=(RC,), exits=(STABLE,))
    cpus = [q[q.index("-cpu") + 1] for q in facts["qemu"]]
    assert cpus == ["host,f16c=off"] * 4, (cpus, out)
    _, out, _, facts = boot(live=(STABLE,), cpu="max")
    assert [q[q.index("-cpu") + 1] for q in facts["qemu"]] == ["max"], out


def renderer_fallback(ui_log):
    """The renderer line for a ui.log, or for a missing one when it is None."""
    script = "\n".join(["set -euo pipefail", 'OUT="$1"',
                        extract_function(SRC, name="renderer_fallback_line"), "renderer_fallback_line"])
    with tempfile.TemporaryDirectory() as temp:
        if ui_log is not None:
            (Path(temp) / "ui.log").write_text(ui_log)
        r = subprocess.run(["bash", "-c", script, "sh", temp], capture_output=True, text=True)
        assert r.returncode == 0, r.stderr
        prefix = "Renderer fallback (#542): "
        assert r.stdout.startswith(prefix) and r.stdout.count("\n") == 1, r.stdout
        return r.stdout[len(prefix):-1]


def switched(value):
    """The warning crates/compass/src/renderer.rs logs, with its field as `value`."""
    return (f"{ENGINE}WARN compass::renderer: the graphics driver cannot run the launcher's shaders; "
            f"switching renderer. Set WGPU_BACKEND to choose one yourself renderer={value}\n")


def check_the_renderer_line_names_each_outcome_of_the_launcher_start():
    never_opened = "FAILED: the window never opened"
    panicked = "FAILED: the launcher panicked"
    assert renderer_fallback(None) == "unknown (no ui.log)"
    for ui in ("thread 'main' panicked at wgpu\n", "Shader requires capability SHADER_FLOAT16_IN_FLOAT32\n"):
        # A panic outranks a switch and a window that opened before it.
        for log in (ui, switched('"gl"') + state("") + ui):
            assert renderer_fallback(log) == panicked, log
    for ui in ("", state("", "hidden"), switched('"gl"')):
        assert renderer_fallback(ui) == never_opened, ui
    for renderer in ("gl", "tiny-skia"):
        for value in (renderer, f'"{renderer}"'):
            # More state lines than a pipe holds, which must not trip pipefail.
            assert renderer_fallback(switched(value) + state("") * 2000) == (
                f"switched to {renderer}, window opened"), value
    assert renderer_fallback(state("")) == "window opened without a switch"


def check_the_in_guest_driver_says_it_is_alive_before_it_waits():
    assert RUN.index("echo COMPASS-DRIVER-BEGIN") < RUN.index("while "), "no marker before the ssh wait"
    script = one_line_function("serial_alive") + "\nserial_alive\n"
    for text, alive in (("", 1), ("BdsDxe: starting Boot0001\n", 1), ("COMPASS-DRIVER-BEGIN\r\n", 0)):
        with tempfile.TemporaryDirectory() as temp:
            (Path(temp) / "serial.log").write_text(text)
            r = subprocess.run(["bash", "-c", script], env=dict(os.environ, OUT=temp))
            assert r.returncode == alive, text


def prepare(temp, stage, stubs, user="compass"):
    """prepare-session.sh with only `stubs` on PATH: (stdout, session.txt)."""
    temp = Path(temp)
    bindir = temp / "bin"
    bindir.mkdir(exist_ok=True)
    for name, body in stubs.items():
        path = bindir / name
        if body is None:
            path.symlink_to(shutil.which(name))
        else:
            path.write_text("#!/bin/sh\n" + body)
            path.chmod(0o755)
    (temp / "proc").mkdir(exist_ok=True)
    env = {"PATH": str(bindir), "STUB_LOG": str(temp / "log"), "STUB_STATE": str(temp),
           "COMPASS_AUTOSTART_DIRS": str(temp / "autostart"), "COMPASS_USER_HOME": str(temp / "home"),
           "COMPASS_PROC_DIR": str(temp / "proc")}
    r = subprocess.run([shutil.which("sh"), "-c", PS, "sh", stage, user, str(temp / "out")],
                       env=env, capture_output=True, text=True, timeout=120)
    assert r.returncode == 0, (stage, r.stdout, r.stderr)
    report = temp / "out" / "session.txt"
    return r.stdout, report.read_text() if report.exists() else ""


def check_session_preparation_carries_on_when_every_tool_is_missing():
    for with_out in (True, False):
        with tempfile.TemporaryDirectory() as temp:
            autostart = Path(temp) / "autostart"
            autostart.mkdir()
            (autostart / "org.gnome.Tour.desktop").write_text("[Desktop Entry]\nExec=gnome-tour\n")
            if with_out:
                (Path(temp) / "out").mkdir()
            out, _ = prepare(temp, "autostart", {})
            assert "note: could not mask org.gnome.Tour.desktop" in out, out
            assert "note: could not turn off GNOME Shell's welcome dialog" in out, out
            out, report = prepare(temp, "settle", {})
            for tool in ("journalctl", "loginctl", "gdbus or busctl"):
                assert f"note: no {tool}" in out, out
            assert ("note: no loginctl" in report) == with_out, report


def check_session_preparation_masks_only_welcome_autostart_entries():
    with tempfile.TemporaryDirectory() as temp:
        autostart = Path(temp) / "autostart"
        autostart.mkdir()
        entries = {"gnome-initial-setup-first-login.desktop": "/usr/libexec/gnome-initial-setup",
                   "live.desktop": "gnomeos-installer --live", "keyring.desktop": "gnome-keyring-daemon"}
        for name, command in entries.items():
            (autostart / name).write_text(f"[Desktop Entry]\nExec={command}\n")
        _, report = prepare(temp, "autostart", {
            "mkdir": None, "id": "echo 4242\n", "chown": 'echo "chown $*" >> "$STUB_LOG"\n'})
        masks = Path(temp) / "home/.config/autostart"
        assert sorted(p.name for p in masks.iterdir()) == [
            "gnome-initial-setup-first-login.desktop", "live.desktop"]
        assert all("Hidden=true" in p.read_text() for p in masks.iterdir())
        assert f"chown compass:compass {masks} {masks}/live.desktop" in (Path(temp) / "log").read_text()
        assert "keyring.desktop: gnome-keyring-daemon" in report, report


def check_session_preparation_ends_the_welcome_window_and_closes_the_overview():
    """Two real processes stand in for the session's, behind a fake /proc."""
    stubs = {
        "id": "echo 4242\n", "sleep": "exit 0\n", "readlink": None, "mkdir": None, "env": None,
        "runuser": RUNUSER.split("\n", 1)[1],
        "journalctl": "echo 'gnome-shell[9]: GNOME Shell started at now'\n",
        "loginctl": 'echo "loginctl $*" >> "$STUB_LOG"\n'
                    'case "$*" in list-sessions*) echo "1 1000 live seat0 5 user tty1"; echo "2 4242 compass seat0 6 user tty2";;\n'
                    '  activate*) echo > "$STUB_STATE/activated";;\n'
                    '  show-seat*) if [ -e "$STUB_STATE/activated" ]; then echo 2; else echo 1; fi;;\n'
                    '  "show-session 1 -p Name"*) echo live;; "show-session 1 -p User"*) echo 1000;;\n'
                    '  "show-session 2 -p Name"*) echo compass;; "show-session 2 -p User"*) echo 4242;; esac\n',
        "busctl": 'case "$*" in *set-property*"OverviewActive b false") echo > "$STUB_STATE/closed";;\n'
                  '  *get-property*) if [ -e "$STUB_STATE/closed" ]; then echo "b false"; else echo "b true"; fi;; esac\n',
    }
    with tempfile.TemporaryDirectory() as temp:
        sleeper = shutil.which("sleep")
        children = {}
        try:
            for name, uid in (("gnome-tour", 1000), ("gnome-shell", 4242), ("gnome-installer", 0)):
                child = children[name] = subprocess.Popen([sleeper, "300"])
                entry = Path(temp) / "proc" / str(child.pid)
                entry.mkdir(parents=True)
                (entry / "comm").write_text(name[:15] + "\n")
                (entry / "status").write_text(f"Name:\t{name}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n")
                (entry / "exe").symlink_to(f"/usr/bin/{name}")
            _, report = prepare(temp, "settle", stubs)
            assert children["gnome-tour"].wait(timeout=10) == -15
            # Not a welcome program, and not a process of the graphical session.
            assert children["gnome-shell"].poll() is None
            assert children["gnome-installer"].poll() is None
        finally:
            for child in children.values():
                child.kill()
                child.wait()
        assert "note: seat0's active session belongs to live, not compass" in report, report
        assert "loginctl activate 2" in (Path(temp) / "log").read_text()
        assert "seat0: active session 2, user compass" in report, report
        assert "OverviewActive before: b true\n" in report, report
        assert "OverviewActive after: b false\n" in report, report
        assert "|gnome-shell|/usr/bin/gnome-shell" in report, report


def check_session_preparation_turns_characters_on():
    """Characters ships `DefaultDisabled=true`: unswitched, it is never asked (#556)."""
    with tempfile.TemporaryDirectory() as temp:
        prepare(temp, "autostart", {
            "id": "echo 4242\n", "runuser": RUNUSER.split("\n", 1)[1], "env": None,
            "gsettings": 'echo "gsettings $*" >> "$STUB_LOG"\n'})
        log = (Path(temp) / "log").read_text()
        assert ("gsettings set org.gnome.desktop.search-providers enabled "
                "['org.gnome.Characters.desktop']") in log, log


def probe(ini, gdbus=True, mode=()):
    """characters-probe.sh against a stub flatpak: (stdout, the gdbus argument list)."""
    with tempfile.TemporaryDirectory() as temp:
        temp = Path(temp)
        exports = temp / ".local/share/flatpak/exports/share/gnome-shell/search-providers"
        exports.mkdir(parents=True)
        if ini:
            (exports / f"{CHARS}.search-provider.ini").write_text(ini)
        stub = temp / "bin" / "flatpak"
        stub.parent.mkdir()
        stub.write_text(
            '#!/bin/sh\ncase "$2" in\n'
            f'  --command=sh) exit {0 if gdbus else 1};;\n'
            '  --command=gdbus) for a in "$@"; do echo "$a" >> "$STUB_LOG"; done; echo refused >&2; exit 7;;\n'
            'esac\n')
        stub.chmod(0o755)
        log = temp / "log"
        env = dict(os.environ, HOME=str(temp), STUB_LOG=str(log), PATH=f"{stub.parent}:{os.environ['PATH']}")
        r = subprocess.run(["sh", "-c", CP, "sh", "org.tunaos.compass", *mode],
                           env=env, capture_output=True, text=True)
        assert r.returncode == 0, r.stderr
        return r.stdout, log.read_text().splitlines() if log.exists() else []


def check_probe_reads_the_ini_and_records_every_failure():
    ini = "[Shell Search Provider]\nBusName=org.example.Chars\nObjectPath=/org/example/Chars\nVersion=2\n"
    out, argv = probe(ini)
    assert argv[argv.index("--dest") + 1] == "org.example.Chars", argv
    assert argv[argv.index("--object-path") + 1] == "/org/example/Chars", argv
    assert argv[-1] == "['smile']", argv
    assert "refused\nexit code: 7\n" in out, out
    assert "gdbus is missing" in probe(ini, gdbus=False)[0]
    assert "no org.gnome.Characters search-provider ini found" in probe(None)[0]
    assert probe(ini, mode=("ini",)) == (ini, [])
    assert probe(None, mode=("ini",)) == ("", [])


def check_evidence_is_published_as_bounded_notices():
    """Missing files never abort, and each file's text stays on its annotation's line."""
    names = ("gh_annotate", "image_lines", "not_reachable_counts", "provider_lines", "launcher_query_line",
             "renderer_fallback_line",
             "launcher_lines", "session_lines", "publish_evidence")
    script = "\n".join(
        ["set -euo pipefail", 'OUT="$1"', "VERDICT=V CHANNEL=ssh GNOMEOS_URL=U GNOMEOS_FINAL_URL=F actual=S",
         "FALLBACK_NOTE='GNOME OS 51.2 did not boot.'",
         re.search(r"(?m)^gh_notice\(\) .*$", SRC).group(0),
         *(extract_function(SRC, name=n) for n in names), "publish_evidence"])
    with tempfile.TemporaryDirectory() as temp:
        def publish():
            r = subprocess.run(["bash", "-c", script, "sh", temp], capture_output=True, text=True)
            assert r.returncode == 0, r.stderr
            lines = r.stdout.splitlines()
            assert len(lines) <= 8, lines
            assert all(l.startswith("::notice title=gnomeos::") for l in lines), lines
            return lines

        assert len(publish()) == 7
        out = Path(temp)
        (out / "os-release.txt").write_text('VERSION_ID="51"\nIMAGE_VERSION="51.rc"\n')
        (out / "FAILURE").write_text("50%\n::error::x\n")
        (out / "ui.log").write_text(
            "MESA: noise\nradv: noise\nthread 'main' panicked at x\n" + state("smile") * 9 + "x" * 9000)
        (out / "session.txt").write_text(
            "autostart: /etc/xdg/autostart/some-entry.desktop: some-entry --daemon\n" * 500 + "note: seat0 is odd\n" + "77|try-gnome|/usr/bin/gjs\n78|gnome-session-b|/usr/libexec/gnome-session-binary\n")
        (out / "engine.log").write_text(
            answered("org.gnome.Calculator", 1) * 60 + unreachable("org.gnome.Weather") + answered(CHARS, 5))
        lines = publish()
        assert lines[-1].endswith("FAILURE:%0A50%25%0A::error::x"), lines[-1]
        for text in ("title=gnomeos::V%0A", "U, redirected to F", "sha256 S", "IMAGE_VERSION: 51.rc", "51.2 did not boot"):
            assert text in lines[0], (text, lines[0])
        assert max(map(len, lines)) < 3300, [len(l) for l in lines]
        assert "1 org.gnome.Weather" in lines[2] and f"provider={CHARS} results=5" in lines[2], lines[2]
        launcher, session = lines[5], lines[6]
        first = "::notice title=gnomeos::Renderer fallback (#542): FAILED: the launcher panicked%0A"
        assert launcher.startswith(first), launcher
        assert 'query="smile": yes' in launcher and "panicked at x" in launcher, launcher
        assert launcher.count("compass_ui::state") == 5 and "noise" not in launcher, launcher
        assert "note: seat0 is odd" in session and "gnome-session-binary try-gnome(gjs)" in session, session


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
    check_answered_only_when_the_engine_logged_a_characters_answer()
    check_verdict_names_a_launcher_that_never_opened_or_never_got_the_query()
    check_the_stable_51_image_is_preferred_to_the_release_candidate()
    check_an_image_with_no_sign_of_life_falls_through_to_the_release_candidate()
    check_a_live_first_image_does_not_fall_back()
    check_an_explicit_image_never_falls_back()
    check_an_image_that_fails_its_digest_never_boots()
    check_a_boot_failure_reports_its_logs_and_says_when_one_is_empty()
    check_only_the_stable_image_gets_a_kernel_console()
    check_the_guest_cpu_hides_f16c_under_every_profile()
    check_the_renderer_line_names_each_outcome_of_the_launcher_start()
    check_the_in_guest_driver_says_it_is_alive_before_it_waits()
    check_session_preparation_carries_on_when_every_tool_is_missing()
    check_session_preparation_masks_only_welcome_autostart_entries()
    check_session_preparation_ends_the_welcome_window_and_closes_the_overview()
    check_session_preparation_turns_characters_on()
    check_probe_reads_the_ini_and_records_every_failure()
    check_evidence_is_published_as_bounded_notices()
    print("ok")


if __name__ == "__main__":
    sys.exit(main())

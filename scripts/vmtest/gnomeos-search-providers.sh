#!/usr/bin/env bash
# Boot a GNOME OS 51 VM, install the Compass Flatpak, type `smile`, and keep the
# screenshots and engine log. Evidence for #556: do GNOME 51 search providers
# (Characters) answer inside the Flatpak?
#
# Plain QEMU, not corral: corral vmtest boots bootc images only, and GNOME OS
# ships raw VM disk images. Report-only. It fails when the VM does not boot or
# the Flatpak does not install, and never on what the search returned.
#
# Usage: gnomeos-search-providers.sh <flatpak-bundle> <out-dir>
set -euo pipefail

# GNOME OS publishes .iso images. With GNOMEOS_URL unset the newest 51.x x86_64
# ISO is resolved below. Pin the URL and the digest from `sha256sum` once known.
# With the digest empty the script refuses to boot, after printing the digest.
GNOMEOS_URL="${GNOMEOS_URL:-}"
GNOMEOS_SHA256="${GNOMEOS_SHA256:-}"
# Fail closed: an empty digest is refused unless this is set for the one
# discovery run that yields the digest to pin.
GNOMEOS_ALLOW_UNPINNED="${GNOMEOS_ALLOW_UNPINNED:-0}"

BUNDLE="${1:?usage: $0 <flatpak-bundle> <out-dir>}"
OUT="${2:?usage: $0 <flatpak-bundle> <out-dir>}"
APP=org.tunaos.compass
SESSION_USER=compass
SSH_PORT="${SSH_PORT:-2222}"
OVMF_CODE="${OVMF_CODE:-/usr/share/OVMF/OVMF_CODE_4M.fd}"
OVMF_VARS_TEMPLATE="${OVMF_VARS_TEMPLATE:-/usr/share/OVMF/OVMF_VARS_4M.fd}"
BOOT_BUDGET_S="${BOOT_BUDGET_S:-900}"

# QEMU needs /dev/kvm; the runner user cannot open it, so rerun privileged as corral does.
if [ "$(id -u)" -ne 0 ] && [ -e /dev/kvm ] && { [ ! -r /dev/kvm ] || [ ! -w /dev/kvm ]; }; then
  exec sudo -E env "PATH=$PATH" "$0" "$@"
fi

mkdir -p "$OUT"
# / on the runner is small; the vm-host action leaves a roomy /mnt/corral.
if [ -z "${TMPDIR:-}" ] && [ -d /mnt/corral ] && [ -w /mnt/corral ]; then
  TMPDIR=/mnt/corral
  export TMPDIR
fi
WORK="$(mktemp -d)"
QMP="$WORK/qmp.sock"
QEMU_PID=""
cleanup() {
  if [ -n "$QEMU_PID" ]; then kill "$QEMU_PID" 2>/dev/null || true; fi
  rm -rf "$WORK"
  if [ -n "${SUDO_UID:-}" ] && [ -n "${OUT:-}" ] && [ -d "$OUT" ]; then
    chown -R "$SUDO_UID:${SUDO_GID:-$SUDO_UID}" "$OUT" 2>/dev/null || true
  fi
}
trap cleanup EXIT

log() { printf '[gnomeos] %s\n' "$*" | tee -a "$OUT/driver.log"; }

# A GitHub Actions error annotation; check-run annotations are readable without
# auth, so a failure reason reaches whoever rules on the run next.
gh_error() {
  local msg="$1"
  msg="${msg//'%'/%25}"
  msg="${msg//$'\r'/}"
  msg="${msg//$'\n'/%0A}"
  printf '::error title=gnomeos::%s\n' "$msg"
}
# gh_error_tail <label> <file> <lines>, only when the file is non-empty.
gh_error_tail() {
  [ -s "$2" ] || return 0
  gh_error "$1 (last $3 lines):
$(tail -n "$3" "$2" 2>/dev/null || true)"
}

die() {
  log "FAIL: $*"
  gh_error "FAIL: $*"
  # Best effort: a failed screenshot must not mask the original error.
  if [ -S "$QMP" ] && type shot >/dev/null 2>&1; then
    shot failure >/dev/null 2>&1 || true
  fi
  gh_error_tail "qemu.log" "$OUT/qemu.log" 40
  if [ -s "$OUT/serial.log" ]; then
    copy_probe
    log "serial.log tail:"
    tail -n 60 "$OUT/serial.log" | tee -a "$OUT/driver.log" || true
  fi
  gh_error_tail "serial.log" "$OUT/serial.log" 30
  exit 1
}

# The COMPASS-PROBE section of serial.log into driver.log and summary.md.
copy_probe() {
  local probe
  probe="$(sed -n '/COMPASS-PROBE-BEGIN/,/COMPASS-PROBE-END/p' "$OUT/serial.log" 2>/dev/null | tr -d '\r' || true)"
  [ -n "$probe" ] || { log "no COMPASS-PROBE output on the serial console"; return 0; }
  printf '%s\n' "$probe" >> "$OUT/driver.log"
  { printf '\n### Guest probe\n\n%s\n%s\n%s\n' '```' "$probe" '```'; } >> "$OUT/summary.md"
}

# Newest 51.x x86_64 ISO URL on stdout, empty if none. Stable directories
# (51, 51.0, 51.2) win over 51.alpha/beta/rc.
resolve_gnomeos_url() {
  local base=https://download.gnome.org/gnomeos/ listing dirs dir isos iso cand
  listing="$(curl -fsL --retry 2 "$base" 2>/dev/null || true)"
  dirs="$(printf '%s\n' "$listing" | grep -o 'href="51[^"/]*/"' | sed 's/^href="//; s/\/"$//' | sort -V -u || true)"
  for dir in $(printf '%s\n' "$dirs" | grep -E '^51(\.[0-9]+)*$' | sort -rV) \
    $(printf '%s\n' "$dirs" | grep -vE '^51(\.[0-9]+)*$' | sort -rV); do
    isos="$(curl -fsL --retry 2 "$base$dir/" 2>/dev/null | grep -o 'href="[^"]*x86_64[^"]*\.iso"' | sed 's/^href="//; s/"$//' || true)"
    iso="$(printf '%s\n' "$isos" | head -n1)"
    [ -n "$iso" ] || continue
    case "$iso" in http*) cand="$iso" ;; *) cand="$base$dir/$iso" ;; esac
    if curl -fsIL "$cand" >/dev/null 2>&1; then printf '%s\n' "$cand"; return 0; fi
  done
  local page link
  page="$(curl -fsL --retry 2 https://os.gnome.org/ 2>/dev/null || true)"
  link="$(printf '%s\n' "$page" | grep -oE 'href="[^"]*(51|[Pp]review)[^"]*x86_64\.iso"' | head -n1 | sed 's/^href="//; s/"$//' || true)"
  case "$link" in
    "") ;;
    http*) cand="$link" ;;
    /*) cand="https://os.gnome.org$link" ;;
    *) cand="https://os.gnome.org/$link" ;;
  esac
  if [ -n "$link" ] && curl -fsIL "$cand" >/dev/null 2>&1; then printf '%s\n' "$cand"; return 0; fi
  for cand in https://os.gnome.org/download/stable/51/gnome_os_x86_64.iso \
    https://os.gnome.org/download/latest/gnome_os_x86_64.iso; do
    if curl -fsIL "$cand" >/dev/null 2>&1; then printf '%s\n' "$cand"; return 0; fi
  done
}

# ---- (a) the image -------------------------------------------------------
if [ -z "$GNOMEOS_URL" ]; then
  GNOMEOS_URL="$(resolve_gnomeos_url)"
  [ -n "$GNOMEOS_URL" ] || die "could not resolve a GNOME OS 51.x ISO URL"
fi
case "$GNOMEOS_URL" in
  *.xz) IMG_XZ="$WORK/gnomeos.img.xz" ;;
  *) IMG_XZ="$WORK/gnomeos.iso" ;;
esac
log "GNOMEOS_URL=$GNOMEOS_URL"
log "downloading $GNOMEOS_URL"
curl -fL --retry 3 -o "$IMG_XZ" "$GNOMEOS_URL" || die "image download failed"
actual="$(sha256sum "$IMG_XZ" | cut -d' ' -f1)"
if [ -z "$GNOMEOS_SHA256" ]; then
  log "downloaded file has sha256 $actual"
  [ "$GNOMEOS_ALLOW_UNPINNED" = 1 ] || die "GNOMEOS_SHA256 is not pinned; pin the digest above or set GNOMEOS_ALLOW_UNPINNED=1 for a discovery run"
  log "WARNING: booting an unverified image (GNOMEOS_ALLOW_UNPINNED=1)"
elif [ "$actual" != "$GNOMEOS_SHA256" ]; then
  die "sha256 mismatch: expected $GNOMEOS_SHA256, got $actual"
fi
case "$GNOMEOS_URL" in
  *.xz) xz -d "$IMG_XZ"; DISK="${IMG_XZ%.xz}" ;;
  *) DISK="$IMG_XZ" ;;
esac
log "image sha256: $actual"
case "$DISK" in
  *.iso) BOOT_DRIVE=(-drive "file=$DISK,media=cdrom,readonly=on") ;;
  *) BOOT_DRIVE=(-drive "file=$DISK,format=raw,if=virtio,snapshot=on") ;;
esac
truncate -s 16G "$WORK/scratch.img"

# ---- (b) boot with credentials ------------------------------------------
ssh-keygen -q -t ed25519 -N '' -f "$WORK/key"
PUBKEY="$(cat "$WORK/key.pub")"
cp "$OVMF_VARS_TEMPLATE" "$WORK/vars.fd"
PUBKEY_B64="$(printf '%s\n' "$PUBKEY" | base64 -w0)"

modprobe vhost_vsock 2>/dev/null || true
VSOCK_ARGS=()
VSOCK=0
if [ -r /dev/vhost-vsock ] && [ -w /dev/vhost-vsock ]; then
  VSOCK_ARGS=(-device 'vhost-vsock-pci,guest-cid=42')
  VSOCK=1
fi
log "VSOCK=$VSOCK"

# systemd 256+ extra-unit credential: starts sshd, installs the root key when
# the image has not, and prints diagnostics on the serial console.
cat > "$WORK/probe.service" <<'UNIT'
[Unit]
Description=Compass guest access probe
After=network.target

[Service]
Type=oneshot
ExecStart=/bin/sh -c 'systemctl start sshd.socket sshd.service ssh.service sshd-vsock.socket 2>/dev/null; if [ ! -f /root/.ssh/authorized_keys ] && [ -r /run/credentials/@system/ssh.authorized_keys.root ]; then mkdir -p /root/.ssh; chmod 0700 /root/.ssh; cp /run/credentials/@system/ssh.authorized_keys.root /root/.ssh/authorized_keys; chmod 0600 /root/.ssh/authorized_keys; fi; { echo COMPASS-PROBE-BEGIN; cat /etc/os-release; echo "sshd: $(command -v sshd || echo none)"; systemctl status "sshd*" --no-pager; ss -ltnp; ls /run/credentials/@system; echo COMPASS-PROBE-END; } >/dev/ttyS0 2>&1'
RemainAfterExit=yes

[Install]
WantedBy=multi-user.target
UNIT
PROBE_B64="$(base64 -w0 < "$WORK/probe.service")"
# The generator only installs the unit file and ignores [Install], so a dropin
# on multi-user.target pulls it in.
DROPIN_B64="$(printf '[Unit]\nWants=compass-probe.service\n' | base64 -w0)"

cat > "$WORK/vsock-proxy.py" <<'PY'
import socket, sys, threading
s = socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM)
s.connect((int(sys.argv[1]), int(sys.argv[2])))
def up():
    while True:
        d = sys.stdin.buffer.read1(65536)
        if not d:
            s.shutdown(socket.SHUT_WR)
            return
        s.sendall(d)
threading.Thread(target=up, daemon=True).start()
while True:
    d = s.recv(65536)
    if not d:
        break
    sys.stdout.buffer.write(d)
    sys.stdout.buffer.flush()
PY

# SMBIOS type 11 credentials are systemd's own channel for first-boot config.
# Commas inside a value would need doubling; an ed25519 key has none.
# Profiles: full (as designed), novsock (no vhost-vsock device), minimal (also
# only the two ssh key credentials), tried in turn when QEMU exits at startup.
launch_qemu() {
  local profile="$1" vsock_args=() cred_args=()
  if [ "$profile" = full ]; then vsock_args=("${VSOCK_ARGS[@]}"); fi
  cred_args=(
    -smbios "type=11,value=io.systemd.credential:ssh.authorized_keys.root=$PUBKEY"
    -smbios "type=11,value=io.systemd.credential.binary:ssh.ephemeral-authorized_keys-all=$PUBKEY_B64")
  if [ "$profile" != minimal ]; then
    cred_args+=(
      -smbios "type=11,value=io.systemd.credential.binary:systemd.extra-unit.compass-probe.service=$PROBE_B64"
      -smbios "type=11,value=io.systemd.credential.binary:systemd.unit-dropin.multi-user.target=$DROPIN_B64")
  fi
  # shellcheck disable=SC2054 # commas are inside QEMU option values
  QEMU_CMD=(qemu-system-x86_64
    -enable-kvm -cpu host -smp 4 -m 6144
    -machine q35
    -drive "if=pflash,format=raw,readonly=on,file=$OVMF_CODE"
    -drive "if=pflash,format=raw,file=$WORK/vars.fd"
    "${BOOT_DRIVE[@]}"
    -drive "file=$WORK/scratch.img,format=raw,if=virtio"
    "${vsock_args[@]}"
    -device virtio-vga
    -netdev "user,id=n0,hostfwd=tcp:127.0.0.1:$SSH_PORT-:22"
    -device virtio-net-pci,netdev=n0
    "${cred_args[@]}"
    -qmp "unix:$QMP,server=on,wait=off"
    -display none -serial "file:$OUT/serial.log")
  : > "$OUT/serial.log"
  rm -f "$QMP"
  "${QEMU_CMD[@]}" 2>"$OUT/qemu.log" &
  QEMU_PID=$!
}

QEMU_PROFILE=""
for profile in full novsock minimal; do
  launch_qemu "$profile"
  # The command line, with long base64 credential values cut short.
  log "QEMU profile $profile: $(printf '%s\n' "${QEMU_CMD[*]}" \
    | sed -E 's/(binary:[^=]*=)([A-Za-z0-9+\/=]{16})[A-Za-z0-9+\/=]*/\1\2.../g')"
  sleep 15
  if kill -0 "$QEMU_PID" 2>/dev/null; then
    QEMU_PROFILE="$profile"
    break
  fi
  log "QEMU exited at startup under profile $profile; qemu.log tail:"
  tail -n 40 "$OUT/qemu.log" | tee -a "$OUT/driver.log" || true
  gh_error_tail "QEMU profile $profile exited at startup" "$OUT/qemu.log" 40
  mv -f "$OUT/qemu.log" "$OUT/qemu-$profile.log"
  QEMU_PID=""
  if [ "$profile" = full ]; then VSOCK=0; fi
done
[ -n "$QEMU_PROFILE" ] || die "QEMU exited at startup under every profile"
log "QEMU booted with profile $QEMU_PROFILE (VSOCK=$VSOCK)"

common_opts=(-i "$WORK/key" -o StrictHostKeyChecking=no
  -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=5)
# TCP through the forwarded port first; use_vsock switches to AF_VSOCK.
ssh_opts=("${common_opts[@]}" -p "$SSH_PORT")
scp_opts=("${common_opts[@]}" -P "$SSH_PORT")
SSH_HOST=127.0.0.1
use_tcp() {
  ssh_opts=("${common_opts[@]}" -p "$SSH_PORT")
  scp_opts=("${common_opts[@]}" -P "$SSH_PORT")
  SSH_HOST=127.0.0.1
}
use_vsock() {
  local pc="ProxyCommand=python3 -I $WORK/vsock-proxy.py 42 22"
  ssh_opts=("${common_opts[@]}" -o "$pc")
  scp_opts=("${common_opts[@]}" -o "$pc")
  SSH_HOST=gnomeos
}
# shellcheck disable=SC2029 # the remote command is meant to be expanded here
guest() { ssh "${ssh_opts[@]}" "root@$SSH_HOST" "$@"; }

deadline=$((SECONDS + BOOT_BUDGET_S))
next_log=$SECONDS
until guest true 2>/dev/null || {
  if [ "$VSOCK" = 1 ]; then
    use_vsock
    guest true 2>/dev/null || { use_tcp; false; }
  else
    false
  fi
}; do
  kill -0 "$QEMU_PID" 2>/dev/null || die "QEMU exited before the guest answered ssh"
  if [ "$SECONDS" -ge "$next_log" ]; then
    log "still no ssh after $((SECONDS - deadline + BOOT_BUDGET_S))s: tried TCP port $SSH_PORT$([ "$VSOCK" = 1 ] && echo ', then vsock cid 42 port 22')"
    next_log=$((SECONDS + 60))
  fi
  if grep -q COMPASS-PROBE-END "$OUT/serial.log" 2>/dev/null \
    && sed -n '/COMPASS-PROBE-BEGIN/,/COMPASS-PROBE-END/p' "$OUT/serial.log" | grep -q '^sshd: none'; then
    die "GNOME OS image ships no sshd; guest access needs another channel"
  fi
  [ "$SECONDS" -lt "$deadline" ] || die "guest did not answer ssh within ${BOOT_BUDGET_S}s"
  sleep 5
done
log "guest is up (ssh host: $SSH_HOST)"
guest 'cat /etc/os-release' > "$OUT/os-release.txt" 2>&1 || true

# Python is the QMP client: no socat on the runner, and QMP wants a handshake.
qmp() {
  python3 -I - "$QMP" "$@" <<'PY'
import json, socket, sys
sock = socket.socket(socket.AF_UNIX)
sock.connect(sys.argv[1])
f = sock.makefile("rw")
f.readline()
def call(cmd, **args):
    f.write(json.dumps({"execute": cmd, "arguments": args}) + "\n"); f.flush()
    while True:
        r = json.loads(f.readline())
        if "return" in r or "error" in r:
            return r
call("qmp_capabilities")
verb = sys.argv[2]
if verb == "screendump":
    print(call("screendump", filename=sys.argv[3]))
elif verb == "keys":
    for k in sys.argv[3:]:
        call("send-key", keys=[{"type": "qcode", "data": k}])
PY
}
shot() {
  qmp screendump "$WORK/$1.ppm" >/dev/null
  convert "$WORK/$1.ppm" "$OUT/$1.png" || cp "$WORK/$1.ppm" "$OUT/$1.ppm"
}

# ---- user, autologin ------------------------------------------------------
# TODO(#556): unverified against a real GNOME OS 51 image. GNOME OS keeps /etc
# writable, so an autologin user is created over the root ssh the credential
# gave us, without patching the image. If gnome-initial-setup grabs the seat
# first, this is the step to adjust once the first run's serial.log and
# screenshots show what the image does.
guest "id $SESSION_USER >/dev/null 2>&1 || useradd -m -s /bin/bash $SESSION_USER; passwd -d $SESSION_USER || true
mkdir -p /etc/gdm
printf '[daemon]\nAutomaticLoginEnable=true\nAutomaticLogin=$SESSION_USER\nInitialSetupEnable=false\n' > /etc/gdm/custom.conf
install -d -o $SESSION_USER -g $SESSION_USER -m 0755 /home/$SESSION_USER/.config
printf 'yes\\n' > /home/$SESSION_USER/.config/gnome-initial-setup-done
chown $SESSION_USER:$SESSION_USER /home/$SESSION_USER/.config/gnome-initial-setup-done
loginctl enable-linger $SESSION_USER || true
systemctl restart gdm || true" || die "could not create the session user"

# ---- (c) Flatpak and Characters -------------------------------------------
scp "${scp_opts[@]}" "$BUNDLE" "root@$SSH_HOST:/tmp/compass.flatpak" >/dev/null \
  || die "could not copy the Flatpak bundle"
uidn="$(guest id -u "$SESSION_USER")"
as_user() {
  guest "runuser -u $SESSION_USER -- env HOME=/home/$SESSION_USER XDG_RUNTIME_DIR=/run/user/$uidn \
DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$uidn/bus $*"
}
for _ in $(seq 1 60); do
  guest "test -S /run/user/$uidn/bus" 2>/dev/null && break
  sleep 5
done
guest "test -S /run/user/$uidn/bus" || die "the session bus never appeared"

as_user flatpak remote-add --user --if-not-exists flathub \
  https://dl.flathub.org/repo/flathub.flatpakrepo || die "could not add Flathub"
guest "chmod 644 /tmp/compass.flatpak"
as_user flatpak install --user -y --noninteractive flathub org.freedesktop.Platform//26.08 \
  >"$OUT/flatpak-install.log" 2>&1 || log "note: the 26.08 runtime install failed; the bundle install may still pull it"
as_user flatpak install --user -y --noninteractive --bundle /tmp/compass.flatpak \
  >>"$OUT/flatpak-install.log" 2>&1 || { cat "$OUT/flatpak-install.log"; die "Flatpak install failed"; }
if ! as_user flatpak info --user org.gnome.Characters >/dev/null 2>&1 \
  && ! as_user flatpak info --system org.gnome.Characters >/dev/null 2>&1; then
  as_user flatpak install --user -y --noninteractive flathub org.gnome.Characters \
    >>"$OUT/flatpak-install.log" 2>&1 || log "note: Characters could not be installed"
fi
as_user flatpak list --columns=application,version,origin > "$OUT/flatpak-list.txt" 2>&1 || true

# ---- (d) start Compass, type smile ----------------------------------------
for _ in $(seq 1 60); do
  as_user busctl --user status org.gnome.Shell >/dev/null 2>&1 && break
  sleep 5
done
as_user busctl --user status org.gnome.Shell >/dev/null 2>&1 \
  || log "note: org.gnome.Shell never appeared on the user bus"
wl=""
for _ in $(seq 1 60); do
  wl="$(guest "ls /run/user/$uidn | grep -m1 '^wayland-[0-9]*$'" || true)"
  [ -n "$wl" ] && break
  sleep 5
done
log "wayland display: ${wl:-none}"
as_user "WAYLAND_DISPLAY=${wl:-wayland-0} XDG_SESSION_TYPE=wayland RUST_LOG=info \
setsid flatpak run $APP serve --no-hotkey >/tmp/compass-engine.err 2>&1 < /dev/null &" || true
for _ in $(seq 1 60); do
  as_user flatpak run $APP ping >/dev/null 2>&1 && break
  sleep 5
done
as_user flatpak run $APP ping >/dev/null 2>&1 || log "note: the engine never answered a ping"
as_user "WAYLAND_DISPLAY=${wl:-wayland-0} XDG_SESSION_TYPE=wayland \
setsid flatpak run --env=COMPASS_NO_ONBOARDING=1 $APP ui >/tmp/compass-ui.err 2>&1 < /dev/null &" || true
sleep 20
shot before-typing
qmp keys s m i l e
sleep 10
shot after-typing

# ---- (e) evidence ---------------------------------------------------------
guest "cat /tmp/compass-engine.err" 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' > "$OUT/engine.log" || true
guest "cat /tmp/compass-ui.err" 2>/dev/null > "$OUT/ui.log" || true
as_user flatpak run $APP query --json smile > "$OUT/query-smile.json" 2>&1 || true
# TODO(#556): run `checks.sh search-providers` in the guest. It assumes the
# `compass` flatpak installation and a system-wide install, not this --user one.

FENCE='```'
{
  echo "### GNOME OS search-provider check (#556)"
  echo
  echo "Image: \`$GNOMEOS_URL\` (sha256 \`$actual\`)"
  echo
  echo "Guest /etc/os-release:"
  echo "$FENCE"
  cat "$OUT/os-release.txt" 2>/dev/null || true
  echo "$FENCE"
  echo
  if grep -q 'search provider is not reachable.*org.gnome.Characters' "$OUT/engine.log" 2>/dev/null; then
    echo "- The not-reachable warning **names org.gnome.Characters**."
  else
    echo "- No not-reachable warning names org.gnome.Characters."
  fi
  echo "- Not-reachable warnings per bus name:"
  grep 'search provider is not reachable' "$OUT/engine.log" 2>/dev/null \
    | sed -n 's/.*bus_name=\([^ ]*\).*/\1/p' | sort | uniq -c | sed 's/^/  - /' || true
  echo "- Read \`after-typing.png\` for whether Characters rows appeared."
} | tee "$OUT/summary.md" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
log "done"

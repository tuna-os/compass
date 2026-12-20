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

# TODO(#556): pin the real GNOME OS 51.x VM image. Take the URL from
# https://os.gnome.org and the digest from `sha256sum` of that file. With the
# digest empty the script refuses to boot, after printing the digest it saw.
GNOMEOS_URL="${GNOMEOS_URL:-https://os.gnome.org/download/latest/gnome_os_vm.img.xz}"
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

mkdir -p "$OUT"
WORK="$(mktemp -d)"
QMP="$WORK/qmp.sock"
QEMU_PID=""
cleanup() {
  if [ -n "$QEMU_PID" ]; then kill "$QEMU_PID" 2>/dev/null || true; fi
  rm -rf "$WORK"
}
trap cleanup EXIT

log() { printf '[gnomeos] %s\n' "$*" | tee -a "$OUT/driver.log"; }
die() { log "FAIL: $*"; exit 1; }

# ---- (a) the image -------------------------------------------------------
IMG_XZ="$WORK/gnomeos.img.xz"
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

# ---- (b) boot with credentials ------------------------------------------
ssh-keygen -q -t ed25519 -N '' -f "$WORK/key"
PUBKEY="$(cat "$WORK/key.pub")"
cp "$OVMF_VARS_TEMPLATE" "$WORK/vars.fd"

# SMBIOS type 11 credentials are systemd's own channel for first-boot config.
# Commas inside a value would need doubling; an ed25519 key has none.
qemu-system-x86_64 \
  -enable-kvm -cpu host -smp 4 -m 6144 \
  -machine q35 \
  -drive "if=pflash,format=raw,readonly=on,file=$OVMF_CODE" \
  -drive "if=pflash,format=raw,file=$WORK/vars.fd" \
  -drive "file=$DISK,format=raw,if=virtio,snapshot=on" \
  -device virtio-vga \
  -netdev "user,id=n0,hostfwd=tcp:127.0.0.1:$SSH_PORT-:22" \
  -device virtio-net-pci,netdev=n0 \
  -smbios "type=11,value=io.systemd.credential:ssh.authorized_keys.root=$PUBKEY" \
  -qmp "unix:$QMP,server=on,wait=off" \
  -display none -serial "file:$OUT/serial.log" &
QEMU_PID=$!

ssh_opts=(-i "$WORK/key" -p "$SSH_PORT" -o StrictHostKeyChecking=no
  -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=5)
# shellcheck disable=SC2029 # the remote command is meant to be expanded here
guest() { ssh "${ssh_opts[@]}" root@127.0.0.1 "$@"; }

deadline=$((SECONDS + BOOT_BUDGET_S))
until guest true 2>/dev/null; do
  kill -0 "$QEMU_PID" 2>/dev/null || die "QEMU exited before the guest answered ssh"
  [ "$SECONDS" -lt "$deadline" ] || die "guest did not answer ssh within ${BOOT_BUDGET_S}s"
  sleep 5
done
log "guest is up"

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
loginctl enable-linger $SESSION_USER || true
systemctl restart gdm || true" || die "could not create the session user"

# ---- (c) Flatpak and Characters -------------------------------------------
scp -i "$WORK/key" -P "$SSH_PORT" -o StrictHostKeyChecking=no \
  -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR "$BUNDLE" root@127.0.0.1:/tmp/compass.flatpak >/dev/null \
  || die "could not copy the Flatpak bundle"
uidn="$(guest id -u "$SESSION_USER")"
as_user() {
  guest "runuser -u $SESSION_USER -- env XDG_RUNTIME_DIR=/run/user/$uidn \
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
as_user flatpak install --user -y --noninteractive --bundle /tmp/compass.flatpak \
  >"$OUT/flatpak-install.log" 2>&1 || { cat "$OUT/flatpak-install.log"; die "Flatpak install failed"; }
if ! as_user flatpak info org.gnome.Characters >/dev/null 2>&1; then
  as_user flatpak install --user -y --noninteractive flathub org.gnome.Characters \
    >>"$OUT/flatpak-install.log" 2>&1 || log "note: Characters could not be installed"
fi
as_user flatpak list --columns=application,version,origin > "$OUT/flatpak-list.txt" 2>&1 || true

# ---- (d) start Compass, type smile ----------------------------------------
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

{
  echo "### GNOME OS search-provider check (#556)"
  echo
  echo "Image: \`$GNOMEOS_URL\` (sha256 \`$actual\`)"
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

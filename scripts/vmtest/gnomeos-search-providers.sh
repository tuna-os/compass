#!/usr/bin/env bash
# Boot a GNOME OS 51 VM, install the Compass Flatpak, type `smile`, and keep the
# screenshots and engine log. Evidence for #556: do GNOME 51 search providers
# (Characters) answer inside the Flatpak?
#
# Plain QEMU, not corral: corral vmtest boots bootc images only, and GNOME OS
# ships raw VM disk images. Report-only. It fails when the VM does not boot or
# the Flatpak does not install, and never on what the search returned. What it
# returned is published as a VERDICT line and `::notice` annotations.
#
# Usage: gnomeos-search-providers.sh <flatpak-bundle> <out-dir>
set -euo pipefail

# GNOME OS publishes .iso images. With GNOMEOS_URL unset the stable 51 x86_64
# ISO is resolved below, and 51.rc is booted instead when that one shows no sign
# of life. A GNOMEOS_URL set here is the only image tried. Pin the URL and the
# digest from `sha256sum` once known. With the digest empty the script refuses to
# boot, after printing the digest.
GNOMEOS_URL="${GNOMEOS_URL:-}"
GNOMEOS_SHA256="${GNOMEOS_SHA256:-}"
# Fail closed: an empty digest is refused unless this is set for the one
# discovery run that yields the digest to pin.
GNOMEOS_ALLOW_UNPINNED="${GNOMEOS_ALLOW_UNPINNED:-0}"
# The fallback, known to boot (run 51162256213). Its digest is always checked.
GNOMEOS_RC_URL=https://download.gnome.org/gnomeos/51.rc/gnome_os_51.rc-x86_64.iso
GNOMEOS_RC_SHA256=05e90f7655c7235e9d4ae4ebc0fe83197d3afec696aa5342fe020a783a926883

SELF_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RTVER="$(sed -n "s/^runtime-version: *'\\{0,1\\}\\([^']*\\)'\\{0,1\\} *$/\\1/p" "$SELF_DIR/../../packaging/flatpak/org.tunaos.compass.yaml" 2>/dev/null | head -n1)"
RTVER="${RTVER:-26.08}"
BUNDLE="${1:?usage: $0 <flatpak-bundle> <out-dir>}"
OUT="${2:?usage: $0 <flatpak-bundle> <out-dir>}"
APP=org.tunaos.compass
SESSION_USER=compass
SSH_PORT="${SSH_PORT:-2222}"
OVMF_CODE="${OVMF_CODE:-/usr/share/OVMF/OVMF_CODE_4M.fd}"
OVMF_VARS_TEMPLATE="${OVMF_VARS_TEMPLATE:-/usr/share/OVMF/OVMF_VARS_4M.fd}"
# For a guest that is alive to log READY, and for any guest to show it is alive.
BOOT_BUDGET_S="${BOOT_BUDGET_S:-1200}"
BOOT_ALIVE_S="${BOOT_ALIVE_S:-360}"
# Hiding F16C reproduces #542 on any host: without it llvmpipe's Vulkan cannot
# run Iced's shaders, so the launcher has to switch renderer.
GNOMEOS_CPU="${GNOMEOS_CPU:-host,f16c=off}"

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
GUEST_OUT_COLLECTED=no
cleanup() {
  if [ -n "$QEMU_PID" ]; then kill "$QEMU_PID" 2>/dev/null || true; fi
  rm -rf "$WORK"
  if [ -n "${SUDO_UID:-}" ] && [ -n "${OUT:-}" ] && [ -d "$OUT" ]; then
    chown -R "$SUDO_UID:${SUDO_GID:-$SUDO_UID}" "$OUT" 2>/dev/null || true
  fi
}
trap cleanup EXIT

log() { printf '[gnomeos] %s\n' "$*" | tee -a "$OUT/driver.log"; }

# GitHub Actions annotations; check-run annotations are readable without auth,
# so the reason and the evidence reach whoever rules on the run next.
gh_annotate() {
  local level="$1" msg="$2"
  msg="${msg//'%'/%25}"
  msg="${msg//$'\r'/}"
  msg="${msg//$'\n'/%0A}"
  printf '::%s title=gnomeos::%s\n' "$level" "$msg"
}
gh_error() { gh_annotate error "$1"; }
# Cut before escaping, so an escape sequence is never split.
gh_notice() { gh_annotate notice "${1:0:3000}"; }
# gh_error_tail <label> <file> <lines>. An empty file is said to be empty.
gh_error_tail() {
  [ -e "$2" ] || return 0
  if [ ! -s "$2" ]; then log "$1 is empty"; gh_error "$1 is empty"; return 0; fi
  gh_error "$1 (last $3 lines):
$(tail -n "$3" "$2" 2>/dev/null || true)"
}

# log_tail <label> <file> <lines> <bytes>: printable text, cut to share one annotation.
log_tail() {
  if [ ! -e "$2" ]; then echo "$1: not captured"; return 0; fi
  if [ ! -s "$2" ]; then echo "$1: empty"; return 0; fi
  echo "$1 (last $3 lines):"
  tail -n "$3" "$2" | sed 's/\x1b\[[0-9;?]*[A-Za-z]//g' | LC_ALL=C tr -cd '\11\12\40-\176' \
    | cut -c1-200 | tail -c "$4"
}

# The reason is printed last, so it is what the tail of the job log shows.
die() {
  local reason="$*"
  printf '[gnomeos] FAIL: %s\n' "$reason" >> "$OUT/driver.log"
  # Best effort: a failed screenshot must not mask the original error.
  if [ -S "$QMP" ] && type shot >/dev/null 2>&1; then
    shot failure >/dev/null 2>&1 || true
  fi
  if [ "${CHANNEL:-}" = in-guest ]; then collect_guest_out || true; fi
  gh_error_tail "qemu.log" "$OUT/qemu.log" 40
  if [ -s "$OUT/serial.log" ]; then
    copy_probe
    log "serial.log tail:"
    tail -n 60 "$OUT/serial.log" | tee -a "$OUT/driver.log" || true
  fi
  gh_error_tail "serial.log" "$OUT/serial.log" 30
  if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
    printf '\n**FAIL: %s**\n' "$reason" >> "$GITHUB_STEP_SUMMARY" || true
  fi
  printf '[gnomeos] FAIL: %s\n' "$reason"
  gh_error "FAIL: $reason"
  exit 1
}

# The COMPASS-PROBE section of serial.log into driver.log, summary.md and the
# job summary.
copy_probe() {
  local probe
  probe="$(sed -n '/COMPASS-PROBE-BEGIN/,/COMPASS-PROBE-END/p' "$OUT/serial.log" 2>/dev/null | tr -d '\r' || true)"
  [ -n "$probe" ] || { log "no COMPASS-PROBE output on the serial console"; return 0; }
  printf '%s\n' "$probe" >> "$OUT/driver.log"
  { printf '\n### Guest probe\n\n%s\n%s\n%s\n' '```' "$probe" '```'; } \
    | tee -a "$OUT/summary.md" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
}

# A 51.x x86_64 ISO URL on stdout, empty if none. The stable link redirects to
# the current point release; the directory listing can stop at 51.rc, so it is
# the fallback. There, 51, 51.0 and 51.2 win over 51.alpha/beta/rc.
resolve_gnomeos_url() {
  local stable=https://os.gnome.org/download/stable/51/gnome_os_x86_64.iso
  if curl -fsIL --retry 2 "$stable" >/dev/null 2>&1; then printf '%s\n' "$stable"; return 0; fi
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
  cand=https://os.gnome.org/download/latest/gnome_os_x86_64.iso
  if curl -fsIL "$cand" >/dev/null 2>&1; then printf '%s\n' "$cand"; fi
}

# ---- (a) the image -------------------------------------------------------
# The images to try in order, as "<kind> <url> <sha256>" lines.
image_candidates() {
  if [ -n "$GNOMEOS_URL" ]; then
    printf 'explicit %s %s\n' "$GNOMEOS_URL" "$GNOMEOS_SHA256"
    return 0
  fi
  local url
  url="$(resolve_gnomeos_url)"
  if [ -n "$url" ] && [ "$url" != "$GNOMEOS_RC_URL" ]; then
    printf 'stable %s %s\n' "$url" "$GNOMEOS_SHA256"
  fi
  printf 'rc %s %s\n' "$GNOMEOS_RC_URL" "$GNOMEOS_RC_SHA256"
}

# image_label <kind> <url>: the version in the file name, or the kind.
image_label() {
  local version
  version="$(sed -nE 's/.*gnome_os_([0-9][0-9A-Za-z.]*)-x86_64.*/\1/p' <<< "$2")"
  echo "${version:-$1}"
}

# check_digest <expected> <actual>. GNOMEOS_ALLOW_UNPINNED excuses a missing
# digest, never a wrong one.
check_digest() {
  if [ -z "$1" ]; then
    log "downloaded file has sha256 $2"
    [ "$GNOMEOS_ALLOW_UNPINNED" = 1 ] || die "GNOMEOS_SHA256 is not pinned; pin the digest above or set GNOMEOS_ALLOW_UNPINNED=1 for a discovery run"
    log "WARNING: booting an unverified image (GNOMEOS_ALLOW_UNPINNED=1)"
  elif [ "$1" != "$2" ]; then
    die "sha256 mismatch for $GNOMEOS_URL: expected $1, got $2"
  fi
}

# fetch_image <kind> <url> <sha256>: sets DISK and what describes the image.
# Fails only when the download does; an image that fails its digest is fatal.
fetch_image() {
  local final
  GNOMEOS_URL="$2"
  GNOMEOS_FINAL_URL="$2"
  actual=unknown
  IMAGE_LABEL="$(image_label "$1" "$2")"
  case "$2" in
    *.xz) DISK="$WORK/gnomeos.img.xz" ;;
    *) DISK="$WORK/gnomeos.iso" ;;
  esac
  log "GNOMEOS_URL=$GNOMEOS_URL"
  log "downloading $GNOMEOS_URL"
  final="$(curl -fL --retry 3 -o "$DISK" -w '%{url_effective}' "$2")" || return 1
  GNOMEOS_FINAL_URL="$final"
  IMAGE_LABEL="$(image_label "$1" "$final")"
  log "redirected to $GNOMEOS_FINAL_URL"
  actual="$(sha256sum "$DISK" | cut -d' ' -f1)"
  check_digest "$3" "$actual"
  case "$DISK" in
    *.xz) xz -d "$DISK" || die "could not unpack $GNOMEOS_URL"; DISK="${DISK%.xz}" ;;
  esac
  log "image sha256: $actual"
  case "$DISK" in
    *.iso) BOOT_DRIVE=(-drive "file=$DISK,media=cdrom,readonly=on") ;;
    *) BOOT_DRIVE=(-drive "file=$DISK,format=raw,if=virtio,snapshot=on") ;;
  esac
}

# The disks a guest writes to, new for each image.
fresh_disks() {
  rm -f "$WORK/vars.fd" "$WORK/scratch.img" "$WORK/out.img"
  cp "$OVMF_VARS_TEMPLATE" "$WORK/vars.fd" || return 1
  # The live ISO's own writable storage is too small to install a Flatpak
  # runtime; flathub.sh mounts this disk by label and keeps Flatpak's storage on it.
  truncate -s 16G "$WORK/scratch.img" || return 1
  mke2fs -q -t ext4 -L COMPASSSCR "$WORK/scratch.img" || return 1
  truncate -s 512M "$WORK/out.img" || return 1
  mke2fs -q -t ext4 -L COMPASSOUT "$WORK/out.img" || return 1
}

# ---- (b) boot with credentials ------------------------------------------
ssh-keygen -q -t ed25519 -N '' -f "$WORK/key"
PUBKEY="$(cat "$WORK/key.pub")"
PUBKEY_B64="$(printf '%s\n' "$PUBKEY" | base64 -w0)"

modprobe vhost_vsock 2>/dev/null || true
VSOCK_ARGS=()
VSOCK_DEVICE=0
if [ -r /dev/vhost-vsock ] && [ -w /dev/vhost-vsock ]; then
  VSOCK_ARGS=(-device 'vhost-vsock-pci,guest-cid=42')
  VSOCK_DEVICE=1
fi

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
# The generator only installs the unit files and ignores [Install], so the dropin
# on multi-user.target (built below) pulls them in.

# ---- in-guest driver (no sshd needed) --------------------------------------
# The guest mounts two ext4 images by label: COMPASSIN (bundle and run.sh) and
# COMPASSOUT (what run.sh collects). A oneshot unit delivered as a credential
# runs it, the same way the probe is.
mkdir -p "$WORK/in"
cp "$BUNDLE" "$WORK/in/compass.flatpak"
cat > "$WORK/in/flathub.sh" <<'FH'
#!/bin/sh
# Guest-side Flathub setup, shared by the in-guest and ssh flows. Runs as root.
# Usage: flathub.sh USER UID REPOFILE OUTDIR RUNTIME_VERSION
# Writes network.txt, flatpak-install.log and flathub-remote into OUTDIR. Exits
# non-zero when no usable Flathub remote exists or the Platform runtime install
# fails; a missing Characters stays UNCOVERED with exit 0.
U=$1
uidn=$2
REPOFILE=$3
OUTD=$4
RTVER=$5
mkdir -p "$OUTD"
if command -v runuser >/dev/null 2>&1; then
  USER_EXEC_MODE=runuser
elif command -v setpriv >/dev/null 2>&1; then
  USER_EXEC_MODE=setpriv
else
  USER_EXEC_MODE=systemd-run
fi
as_user() {
  case "$USER_EXEC_MODE" in
    runuser)
      runuser -u "$U" -- env HOME="/home/$U" XDG_RUNTIME_DIR="/run/user/$uidn" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uidn/bus" "$@"
      ;;
    setpriv)
      setpriv --reuid="$U" --regid="$U" --init-groups -- env HOME="/home/$U" \
        XDG_RUNTIME_DIR="/run/user/$uidn" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uidn/bus" "$@"
      ;;
    systemd-run)
      systemd-run --uid="$U" --pipe --wait --quiet --collect --service-type=exec \
        -p "WorkingDirectory=/home/$U" env HOME="/home/$U" XDG_RUNTIME_DIR="/run/user/$uidn" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uidn/bus" "$@"
      ;;
  esac
}
# Flatpak's storage goes on the scratch disk. Best effort: without it the
# installs still get their chance on whatever space the image has. The paths are
# overridable for the selftest only.
SCRATCH="${COMPASS_SCRATCH_DIR:-/run/cscratch}"
SYSTEM_FLATPAK="${COMPASS_SYSTEM_FLATPAK_DIR:-/var/lib/flatpak}"
VAR_TMP="${COMPASS_VAR_TMP_DIR:-/var/tmp}"
USER_HOME="${COMPASS_USER_HOME:-/home/$U}"
SCRATCH_STATE=unavailable
setup_scratch() {
  command -v mount >/dev/null 2>&1 || { echo "note: no mount command; not using the scratch disk"; return 0; }
  mkdir -p "$SCRATCH" && mount -L COMPASSSCR "$SCRATCH" \
    || { echo "note: the scratch disk did not mount; using the image's own storage"; return 0; }
  SCRATCH_STATE=mounted
  mkdir -p "$SCRATCH/flatpak-system" "$SCRATCH/flatpak-user" "$SCRATCH/var-tmp"
  chmod 1777 "$SCRATCH/var-tmp"
  # The image may configure its Flathub remote here, so the bind must not hide it.
  mkdir -p "$SYSTEM_FLATPAK"
  if cp -a "$SYSTEM_FLATPAK/." "$SCRATCH/flatpak-system/"; then
    mount --bind "$SCRATCH/flatpak-system" "$SYSTEM_FLATPAK" || echo "note: could not bind $SYSTEM_FLATPAK"
  else
    echo "note: could not copy $SYSTEM_FLATPAK; leaving it in place"
  fi
  mkdir -p "$VAR_TMP"
  mount --bind "$SCRATCH/var-tmp" "$VAR_TMP" || echo "note: could not bind $VAR_TMP"
  user_flatpak="$USER_HOME/.local/share/flatpak"
  mkdir -p "$user_flatpak" \
    && chown "$U:$U" "$USER_HOME/.local" "$USER_HOME/.local/share" "$user_flatpak" "$SCRATCH/flatpak-user" \
    && mount --bind "$SCRATCH/flatpak-user" "$user_flatpak" \
    || echo "note: could not bind $user_flatpak"
}
setup_scratch
# The unit only orders itself after network-online, so wait here.
if command -v nm-online >/dev/null 2>&1; then
  nm-online -s -q -t 300 || echo "note: nm-online gave up"
else
  i=0
  while [ "$i" -lt 60 ] && ! getent hosts dl.flathub.org >/dev/null 2>&1; do i=$((i + 1)); sleep 5; done
fi
{
  echo "## ip addr"; ip addr
  echo "## ip route"; ip route
  echo "## resolv.conf"; cat /etc/resolv.conf
  if command -v resolvectl >/dev/null 2>&1; then echo "## resolvectl status"; resolvectl status; fi
  echo "## getent hosts dl.flathub.org"; getent hosts dl.flathub.org
  if command -v curl >/dev/null 2>&1; then
    echo "## curl flathub.flatpakrepo"; curl -sSI --max-time 30 https://dl.flathub.org/repo/flathub.flatpakrepo
  fi
  echo "## flatpak remotes --system"; as_user flatpak remotes --system --show-details
  echo "## flatpak remotes --user"; as_user flatpak remotes --user --show-details
} > "$OUTD/network.txt" 2>&1
{
  printf 'session-user-exec: %s\n' "$USER_EXEC_MODE"
  printf 'scratch: %s\n' "$SCRATCH_STATE"
  echo "## df -h"; df -h
} >> "$OUTD/network.txt" 2>&1

FPLOG="$OUTD/flatpak-install.log"
: > "$FPLOG"
added=no
n=0
while [ "$n" -lt 5 ]; do
  n=$((n + 1))
  if [ -s "$REPOFILE" ]; then
    as_user flatpak remote-add --user --if-not-exists --from flathub "$REPOFILE" 2>&1 | tee -a "$FPLOG" >&2
  fi
  if as_user flatpak remotes --user 2>/dev/null | grep -q '^flathub'; then added=yes; echo "flathub remote added from the host-fetched file (try $n)"; break; fi
  if as_user flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo 2>&1 | tee -a "$FPLOG" >&2 \
    && as_user flatpak remotes --user 2>/dev/null | grep -q '^flathub'; then
    added=yes; echo "flathub remote added from the URL (try $n)"; break
  fi
  echo "flathub remote-add failed (try $n of 5)"; sleep 15
done
if [ "$added" = yes ]; then
  SCOPE=user; REMOTE=flathub
else
  # GNOME OS may already ship a system Flathub remote; use it as root.
  REMOTE="$(flatpak remotes --system --columns=name,url 2>/dev/null | awk '/dl\.flathub\.org/ {print $1; exit}')"
  if [ -n "$REMOTE" ]; then
    SCOPE=system
    echo "user remote failed; falling back to the system remote $REMOTE"
  else
    echo "no usable Flathub remote"; exit 1
  fi
fi
echo "$SCOPE $REMOTE" > "$OUTD/flathub-remote"
echo "flathub path: $SCOPE remote $REMOTE"
if [ "$SCOPE" = system ]; then
  fp() { flatpak install --system -y --noninteractive "$@"; }
  have() { flatpak info --system "$1" >/dev/null 2>&1 || as_user flatpak info "$1" >/dev/null 2>&1; }
else
  fp() { as_user flatpak install --user -y --noninteractive "$@"; }
  have() { as_user flatpak info "$1" >/dev/null 2>&1; }
fi
# The bundle carries the app only, so the runtime has to be there first.
retry() {
  r=0
  while [ "$r" -lt 3 ]; do
    r=$((r + 1))
    # No pipe: sh has no pipefail, so a pipe would report tee's status.
    if "$@" >>"$FPLOG" 2>&1; then return 0; fi
    tail -n 20 "$FPLOG" >&2
    echo "retry $r of 3: $*"
    [ "$r" -lt 3 ] && sleep 10
  done
  return 1
}
# A missing runtime would fail the bundle install later without naming why, so
# it is fatal here; a missing Characters only narrows the evidence (UNCOVERED).
retry fp "$REMOTE" "org.freedesktop.Platform//$RTVER" \
  || { { echo "## df -h"; df -h; } >> "$FPLOG" 2>&1; echo "the $RTVER runtime install failed" >> "$OUTD/FAILURE"; echo "the $RTVER runtime install failed"; exit 1; }
if ! have org.gnome.Characters; then
  retry fp "$REMOTE" org.gnome.Characters \
    || { echo "UNCOVERED: Characters could not be installed"; echo "UNCOVERED: Characters could not be installed" >> "$OUTD/FAILURE"; }
fi
exit 0
FH
cat > "$WORK/in/characters-probe.sh" <<'CP'
#!/bin/sh
# Asks Characters for `smile` from inside the Compass sandbox, so the call goes
# through the same D-Bus proxy and grants as the engine's. Shared by both flows;
# runs as the session user.
# Usage: characters-probe.sh APP        the probe, on stdout and stderr
#        characters-probe.sh APP ini    the provider's description, or nothing
APP=$1
ini=
for dir in "$HOME/.local/share/flatpak/exports/share" /var/lib/flatpak/exports/share /usr/share; do
  for f in "$dir"/gnome-shell/search-providers/org.gnome.Characters*.ini; do
    if [ -r "$f" ]; then ini=$f; break 2; fi
  done
done
if [ "${2:-}" = ini ]; then
  [ -z "$ini" ] || cat "$ini"
  exit 0
fi
[ -n "$ini" ] || { echo "no org.gnome.Characters search-provider ini found"; exit 0; }
key() { sed -n "s/^$1 *= *//p" "$ini" | tr -d '\r' | head -n 1; }
bus_name="$(key BusName)"
object_path="$(key ObjectPath)"
echo "ini: $ini"
echo "BusName: $bus_name"
echo "ObjectPath: $object_path"
if ! found="$(timeout 60 flatpak run --command=sh "$APP" -c 'command -v gdbus' 2>&1)"; then
  echo "gdbus is missing from the runtime, or the sandbox did not start: $found"
  exit 0
fi
rc=0
timeout 60 flatpak run --command=gdbus "$APP" call --session --timeout 20 \
  --dest "$bus_name" --object-path "$object_path" \
  --method org.gnome.Shell.SearchProvider2.GetInitialResultSet "['smile']" 2>&1 || rc=$?
echo "exit code: $rc"
CP
cat > "$WORK/in/prepare-session.sh" <<'PS'
#!/bin/sh
# Clears what covers the launcher in a first GNOME OS session: the welcome and
# installer windows, and the overview. Shared by both flows; runs as root.
# Usage: prepare-session.sh autostart USER OUTDIR   before gdm restarts
#        prepare-session.sh settle USER OUTDIR      before the launcher starts
# Best effort: a step that cannot run prints a `note:` line, and the exit code
# is always 0. What it saw goes in OUTDIR/session.txt, because the owner of the
# welcome window was not known when this was written (#556).
STAGE=$1
U=$2
OUTD=$3
# The paths are overridable for the selftest only.
AUTOSTART_DIRS="${COMPASS_AUTOSTART_DIRS:-/etc/xdg/autostart /usr/share/gnome/autostart}"
USER_HOME="${COMPASS_USER_HOME:-/home/$U}"
PROC="${COMPASS_PROC_DIR:-/proc}"
[ -d "$OUTD" ] || mkdir -p "$OUTD" 2>/dev/null
REPORT="$OUTD/session.txt"
( : >> "$REPORT" ) 2>/dev/null || REPORT=/dev/null
say() { echo "$*"; echo "$*" >> "$REPORT"; }
note() { say "note: $*"; }
has() { command -v "$1" >/dev/null 2>&1; }
uidn="$(id -u "$U" 2>/dev/null)"
[ -n "$uidn" ] || note "no uid for $U"

as_user() {
  if has runuser; then
    runuser -u "$U" -- env HOME="/home/$U" XDG_RUNTIME_DIR="/run/user/$uidn" \
      DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uidn/bus" "$@"
  elif has setpriv; then
    setpriv --reuid="$U" --regid="$U" --init-groups -- env HOME="/home/$U" \
      XDG_RUNTIME_DIR="/run/user/$uidn" \
      DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uidn/bus" "$@"
  else
    systemd-run --uid="$U" --pipe --wait --quiet --collect --service-type=exec \
      -p "WorkingDirectory=/home/$U" env HOME="/home/$U" XDG_RUNTIME_DIR="/run/user/$uidn" \
      DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uidn/bus" "$@"
  fi
}

# A tour, initial-setup, installer or welcome program, by file or process name.
# The short forms are what the kernel's 15-character process name leaves.
is_welcome() {
  case "$1" in
    *gnome-tour* | *gnome.Tour* | *initial-s* | *[Ii]nstaller* | gnomeos-install | *gnome.Insta* | *[Ww]elcome*) return 0 ;;
  esac
  return 1
}

mask_autostart() {
  conf="$USER_HOME/.config/autostart"
  for dir in $AUTOSTART_DIRS; do
    for f in "$dir"/*.desktop; do
      [ -r "$f" ] || continue
      name=${f##*/}
      command_line=
      while IFS= read -r line || [ -n "$line" ]; do
        case "$line" in Exec=*) command_line=${line#Exec=}; break ;; esac
      done < "$f"
      say "autostart: $f: $command_line"
      is_welcome "$name" || is_welcome "$command_line" || continue
      [ -d "$conf" ] || mkdir -p "$conf" 2>/dev/null
      if (printf '[Desktop Entry]\nType=Application\nName=%s\nHidden=true\n' "$name" > "$conf/$name") 2>/dev/null; then
        say "masked: $name"
        chown "$U:$U" "$conf" "$conf/$name" 2>/dev/null || note "could not give $conf/$name to $U"
      else
        note "could not mask $name"
      fi
    done
  done
}

# Two things need the user's bus, which lingering starts. The welcome dialog
# can be GNOME Shell's own, which no autostart entry or process name reveals.
# And systemd turned the autostart entries into units when the user manager
# started, so it has to read the overrides.
tell_session() {
  i=0
  while [ "$i" -lt 10 ] && [ ! -S "/run/user/$uidn/bus" ]; do i=$((i + 1)); sleep 1 2>/dev/null; done
  as_user gsettings set org.gnome.shell welcome-dialog-last-shown-version 999.0 2>/dev/null \
    || note "could not turn off GNOME Shell's welcome dialog"
  # Characters ships DefaultDisabled=true: neither GNOME Shell nor Compass asks
  # it until the user switches it on (#556).
  as_user gsettings set org.gnome.desktop.search-providers enabled \
    "['org.gnome.Characters.desktop']" 2>/dev/null \
    || note "could not turn on the Characters search provider"
  as_user systemctl --user daemon-reload 2>/dev/null \
    || note "the user manager did not reload the autostart entries"
}

shell_started() {
  has journalctl || { note "no journalctl; not waiting for GNOME Shell"; return 0; }
  i=0
  while [ "$i" -lt 60 ]; do
    case "$(journalctl -b --no-pager "_UID=$uidn" 2>/dev/null)" in
      *"GNOME Shell started at"*) say "GNOME Shell has started"; return 0 ;;
    esac
    i=$((i + 1)); sleep 2 2>/dev/null
  done
  note "GNOME Shell never logged that it started"
}

# Sets active, active_user and active_uid for seat0.
read_seat() {
  active="$(loginctl show-seat seat0 -p ActiveSession --value 2>/dev/null)"
  active_user=
  active_uid=
  if [ -n "$active" ]; then
    active_user="$(loginctl show-session "$active" -p Name --value 2>/dev/null)"
    active_uid="$(loginctl show-session "$active" -p User --value 2>/dev/null)"
  fi
  say "seat0: active session ${active:-unknown}, user ${active_user:-unknown}"
}

check_seat() {
  has loginctl || { note "no loginctl; the active session is unknown"; return 0; }
  sessions="$(loginctl list-sessions --no-legend 2>/dev/null)"
  { echo "## loginctl list-sessions"; echo "$sessions"; } >> "$REPORT"
  read_seat
  [ "$active_user" != "$U" ] || return 0
  note "seat0's active session belongs to ${active_user:-nobody}, not $U"
  own="$(echo "$sessions" | while read -r id _ user seat _; do
    if [ "$user" = "$U" ] && [ "$seat" = seat0 ]; then echo "$id"; break; fi
  done)"
  [ -n "$own" ] || { note "$U has no session on seat0"; return 0; }
  other_uid=$active_uid
  loginctl activate "$own" 2>/dev/null || note "could not activate session $own"
  sleep 3 2>/dev/null
  read_seat
}

# PID|name|exe of the processes of the graphical user and the session user.
session_procs() {
  for d in "$PROC"/[0-9]*; do
    [ -r "$d/status" ] || continue
    owner=
    comm=
    {
      while read -r field value _; do
        case "$field" in Uid:) owner=$value; break ;; esac
      done < "$d/status"
      [ -n "$owner" ] || continue
      case " $uidn $active_uid $other_uid " in *" $owner "*) ;; *) continue ;; esac
      read -r comm < "$d/comm"
      exe="$(readlink "$d/exe")"
    } 2>/dev/null
    echo "${d##*/}|$comm|$exe"
  done
}

# By process name or executable, never by command line: `pkill -f` can match
# the shell that runs it.
end_welcome() {
  for signal in TERM KILL; do
    session_procs | while IFS='|' read -r pid name exe; do
      is_welcome "$name" || is_welcome "${exe##*/}" || continue
      kill -s "$signal" "$pid" 2>/dev/null && say "terminated: $pid $name $exe ($signal)"
    done
    sleep 2 2>/dev/null
  done
}

overview() {
  if has gdbus; then
    if [ "$1" = Set ]; then set -- Set org.gnome.Shell OverviewActive "<false>"; else set -- Get org.gnome.Shell OverviewActive; fi
    method=$1
    shift
    as_user gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
      --method "org.freedesktop.DBus.Properties.$method" "$@" 2>/dev/null
  elif [ "$1" = Set ]; then
    as_user busctl --user set-property org.gnome.Shell /org/gnome/Shell org.gnome.Shell OverviewActive b false 2>/dev/null
  else
    as_user busctl --user get-property org.gnome.Shell /org/gnome/Shell org.gnome.Shell OverviewActive 2>/dev/null
  fi
}

close_overview() {
  has gdbus || has busctl || { note "no gdbus or busctl; leaving the overview alone"; return 0; }
  value="$(overview Get)"
  say "OverviewActive before: ${value:-unreadable}"
  overview Set >/dev/null || note "could not set OverviewActive"
  i=0
  while [ "$i" -lt 15 ]; do
    value="$(overview Get)"
    case "$value" in *false*) break ;; esac
    i=$((i + 1)); sleep 2 2>/dev/null
  done
  say "OverviewActive after: ${value:-unreadable}"
  case "$value" in *false*) ;; *) note "the overview did not report itself closed" ;; esac
}

active_uid=
other_uid=
say "## $STAGE"
case "$STAGE" in
  autostart)
    mask_autostart
    tell_session
    ;;
  settle)
    shell_started
    check_seat
    { echo "## processes (pid|name|exe)"; session_procs; } >> "$REPORT"
    end_welcome
    close_overview
    ;;
  *) note "unknown stage $STAGE" ;;
esac
exit 0
PS
cat > "$WORK/in/run.sh" <<'RUN'
#!/bin/sh
# Runs inside the GNOME OS guest as root. stdout and stderr go to the serial
# console through the unit's tee; the host watches for READY and DONE there.
U=@USER@
APP=@APP@
OUTD=/run/cout
finish() {
  cp /run/run.log "$OUTD/guest-run.log" 2>/dev/null
  sync
  umount "$OUTD" 2>/dev/null
  echo DONE
}
trap finish EXIT
# The host takes this as a sign of life, so it comes before any wait.
echo COMPASS-DRIVER-BEGIN
fail() { echo "stage failed: $*"; echo "$*" >> "$OUTD/FAILURE"; }

# The host may have reached the guest over ssh instead; then it drives alone.
i=0
while [ "$i" -lt 150 ]; do
  [ -e /run/compass-ssh-driven ] && { echo "host drives over ssh; in-guest driver idle"; exit 0; }
  i=$((i + 5)); sleep 5
done

id "$U" >/dev/null 2>&1 || useradd -m -s /bin/bash "$U"
passwd -d "$U" || true
mkdir -p /etc/gdm
printf '[daemon]\nAutomaticLoginEnable=true\nAutomaticLogin=%s\nInitialSetupEnable=false\n' "$U" > /etc/gdm/custom.conf
install -d -o "$U" -g "$U" -m 0755 "/home/$U/.config"
printf 'yes\n' > "/home/$U/.config/gnome-initial-setup-done"
chown "$U:$U" "/home/$U/.config/gnome-initial-setup-done"
loginctl enable-linger "$U" || true
sh /run/cin/prepare-session.sh autostart "$U" "$OUTD"
systemctl restart gdm || true
uidn="$(id -u "$U")"
i=0
while [ "$i" -lt 300 ] && [ ! -S "/run/user/$uidn/bus" ]; do i=$((i + 1)); sleep 2; done
[ -S "/run/user/$uidn/bus" ] || { fail "the session bus never appeared"; exit 1; }

as_user() {
  if command -v runuser >/dev/null 2>&1; then
    runuser -u "$U" -- env HOME="/home/$U" XDG_RUNTIME_DIR="/run/user/$uidn" \
      DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uidn/bus" "$@"
  elif command -v setpriv >/dev/null 2>&1; then
    setpriv --reuid="$U" --regid="$U" --init-groups -- env HOME="/home/$U" \
      XDG_RUNTIME_DIR="/run/user/$uidn" \
      DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uidn/bus" "$@"
  else
    systemd-run --uid="$U" --pipe --wait --quiet --collect --service-type=exec \
      -p "WorkingDirectory=/home/$U" env HOME="/home/$U" XDG_RUNTIME_DIR="/run/user/$uidn" \
      DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uidn/bus" "$@"
  fi
}
cp /run/cin/compass.flatpak /tmp/compass.flatpak && chmod 644 /tmp/compass.flatpak
FPLOG="$OUTD/flatpak-install.log"
sh /run/cin/flathub.sh "$U" "$uidn" /run/cin/flathub.flatpakrepo "$OUTD" @RTVER@ \
  || { grep -q 'runtime install failed' "$OUTD/FAILURE" 2>/dev/null || fail "could not add Flathub"; exit 1; }
# The bundle goes in the scope that got the runtime.
install_bundle() {
  scope=user
  [ ! -s "$OUTD/flathub-remote" ] || read -r scope _ < "$OUTD/flathub-remote"
  if [ "$scope" = system ]; then
    flatpak install --system -y --noninteractive --bundle /tmp/compass.flatpak
  else
    as_user flatpak install --user -y --noninteractive --bundle /tmp/compass.flatpak
  fi
}
install_bundle >>"$FPLOG" 2>&1 \
  || {
    {
      echo "### Flatpak bundle-install diagnostics (in-guest)"
      echo
      echo '```'
      echo "## flatpak remotes --user --show-details"
      as_user flatpak remotes --user --show-details 2>&1 || true
      echo "## flatpak remotes --system --show-details"
      flatpak remotes --system --show-details 2>&1 || true
      echo "## flatpak info org.freedesktop.Platform//@RTVER@"
      as_user flatpak info "org.freedesktop.Platform//@RTVER@" 2>&1 || true
      echo "## df -h"
      df -h 2>&1 || true
      echo "## ls -lh /tmp/compass.flatpak"
      ls -lh /tmp/compass.flatpak 2>&1 || true
      echo "## flatpak-install.log (last 100 lines)"
      tail -n 100 "$FPLOG" 2>&1 || true
      echo '```'
    } | tee "$OUTD/bundle-diagnostics.txt" 2>&1 || true
    echo "::error::flatpak-install.log (last 40 lines):"
    tail -n 40 "$FPLOG"
    fail "Flatpak install failed"
    exit 1
  }
# The bus read its service files before Characters was installed.
as_user busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig \
  || echo "note: the session bus did not reload its configuration"

i=0
while [ "$i" -lt 60 ] && ! as_user busctl --user status org.gnome.Shell >/dev/null 2>&1; do i=$((i + 1)); sleep 5; done
wl="$(ls "/run/user/$uidn" | grep -m1 '^wayland-[0-9]*$')"
echo "wayland display: ${wl:-none}"
as_user env WAYLAND_DISPLAY="${wl:-wayland-0}" XDG_SESSION_TYPE=wayland \
  RUST_LOG=info,compass::serve::search_providers=debug \
  setsid flatpak run "$APP" serve --no-hotkey >/tmp/compass-engine.err 2>&1 </dev/null &
i=0
while [ "$i" -lt 60 ] && ! as_user flatpak run "$APP" ping >/dev/null 2>&1; do i=$((i + 1)); sleep 5; done
as_user flatpak run "$APP" ping >/dev/null 2>&1 || echo "note: the engine never answered a ping"
sh /run/cin/prepare-session.sh settle "$U" "$OUTD"
ui_log() { sed 's/\x1b\[[0-9;]*m//g' /tmp/compass-ui.err 2>/dev/null; }
# No WGPU_BACKEND: under llvmpipe the launcher has to find a renderer it can run
# by itself (#542).
as_user env WAYLAND_DISPLAY="${wl:-wayland-0}" XDG_SESSION_TYPE=wayland \
  RUST_LOG=info,compass_ui::state=debug \
  setsid flatpak run --env=COMPASS_NO_ONBOARDING=1 "$APP" ui >/tmp/compass-ui.err 2>&1 </dev/null &
i=0
while [ "$i" -lt 60 ] && ! ui_log | grep -q 'compass_ui::state: .*window=open'; do i=$((i + 1)); sleep 2; done
[ "$i" -lt 60 ] || echo "note: the launcher never logged an open window"
sleep 5
echo READY
# The host types `smile` and takes its screenshots in this window.
sleep 40

as_user sh /run/cin/characters-probe.sh "$APP" > "$OUTD/characters-probe.txt" 2>&1
as_user sh /run/cin/characters-probe.sh "$APP" ini > "$OUTD/characters-provider.ini"
sed 's/\x1b\[[0-9;]*m//g' /tmp/compass-engine.err > "$OUTD/engine.log" 2>&1
ui_log > "$OUTD/ui.log"
as_user flatpak run "$APP" query --json smile > "$OUTD/query-smile.json" 2>&1
as_user flatpak list --columns=application,version,origin > "$OUTD/flatpak-list.txt" 2>&1
as_user flatpak info org.gnome.Characters > "$OUTD/characters-info.txt" 2>&1
as_user busctl --user list 2>&1 | grep -i gnome > "$OUTD/busctl-gnome.txt"
journalctl _UID="$uidn" --no-pager > "$OUTD/journal-user.txt" 2>&1
cp /etc/os-release "$OUTD/os-release.txt"
exit 0
RUN
sed -i "s/@USER@/$SESSION_USER/; s/@APP@/$APP/; s/@RTVER@/$RTVER/" "$WORK/in/run.sh"
curl -fsSL --retry 3 -o "$WORK/in/flathub.flatpakrepo" https://dl.flathub.org/repo/flathub.flatpakrepo \
  || { echo "note: could not fetch flathub.flatpakrepo on the host; the guest falls back to the URL"; rm -f "$WORK/in/flathub.flatpakrepo"; }
chmod -R a+rX "$WORK/in"
truncate -s 2G "$WORK/in.img"
mke2fs -q -t ext4 -L COMPASSIN -d "$WORK/in" "$WORK/in.img"

cat > "$WORK/driver.service" <<'UNIT'
[Unit]
Description=Compass in-guest driver
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
TimeoutStartSec=infinity
ExecStart=/bin/sh -c 'mkdir -p /run/cin /run/cout && mount -o ro -L COMPASSIN /run/cin && mount -L COMPASSOUT /run/cout && sh /run/cin/run.sh 2>&1 | tee /run/run.log >/dev/ttyS0'
RemainAfterExit=yes

[Install]
WantedBy=multi-user.target
UNIT
DRIVER_B64="$(base64 -w0 < "$WORK/driver.service")"
DROPIN_B64="$(printf '[Unit]\nWants=compass-probe.service compass-driver.service network-online.target\n' | base64 -w0)"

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
# launch_qemu <profile> <kind>
launch_qemu() {
  local profile="$1" vsock_args=() cred_args=() console_args=()
  if [ "$profile" = full ]; then vsock_args=("${VSOCK_ARGS[@]}"); fi
  cred_args=(
    -smbios "type=11,value=io.systemd.credential:ssh.authorized_keys.root=$PUBKEY"
    -smbios "type=11,value=io.systemd.credential.binary:ssh.ephemeral-authorized_keys-all=$PUBKEY_B64")
  if [ "$profile" != minimal ]; then
    cred_args+=(
      -smbios "type=11,value=io.systemd.credential.binary:systemd.extra-unit.compass-probe.service=$PROBE_B64"
      -smbios "type=11,value=io.systemd.credential.binary:systemd.extra-unit.compass-driver.service=$DRIVER_B64"
      -smbios "type=11,value=io.systemd.credential.binary:systemd.unit-dropin.multi-user.target=$DROPIN_B64")
  fi
  # The stable image gets a kernel console, to explain a boot that fails. It is
  # on ttyS1 because READY and DONE are whole lines on ttyS0. 51.rc is known to
  # boot as it is, so its command line is left alone. QEMU reads `,,` as a comma.
  if [ "$2" = stable ]; then
    cred_args+=(
      -smbios "type=11,value=io.systemd.stub.kernel-cmdline-extra=console=ttyS1,,115200 console=tty0 loglevel=6")
    console_args=(-serial "file:$OUT/console.log")
    : > "$OUT/console.log"
  fi
  # shellcheck disable=SC2054 # commas are inside QEMU option values
  QEMU_CMD=(qemu-system-x86_64
    -enable-kvm -cpu "$GNOMEOS_CPU" -smp 4 -m 8192
    -machine q35
    -drive "if=pflash,format=raw,readonly=on,file=$OVMF_CODE"
    -drive "if=pflash,format=raw,file=$WORK/vars.fd"
    "${BOOT_DRIVE[@]}"
    -drive "file=$WORK/scratch.img,format=raw,if=virtio"
    -drive "file=$WORK/in.img,format=raw,if=virtio"
    -drive "file=$WORK/out.img,format=raw,if=virtio"
    "${vsock_args[@]}"
    -device virtio-vga
    -netdev "user,id=n0,hostfwd=tcp:127.0.0.1:$SSH_PORT-:22"
    -device virtio-net-pci,netdev=n0
    "${cred_args[@]}"
    -qmp "unix:$QMP,server=on,wait=off"
    -display none -serial "file:$OUT/serial.log" "${console_args[@]}")
  : > "$OUT/serial.log"
  rm -f "$QMP"
  "${QEMU_CMD[@]}" 2>"$OUT/qemu.log" &
  QEMU_PID=$!
  LAUNCHED_AT=$SECONDS
}

stop_qemu() {
  local i
  if [ -n "$QEMU_PID" ]; then
    kill "$QEMU_PID" 2>/dev/null || true
    for ((i = 0; i < 20; i++)); do
      kill -0 "$QEMU_PID" 2>/dev/null || break
      sleep 1
    done
    kill -KILL "$QEMU_PID" 2>/dev/null || true
    wait "$QEMU_PID" 2>/dev/null || true
  fi
  QEMU_PID=""
}

# boot_qemu <kind>: fails when QEMU exits at startup under every profile.
boot_qemu() {
  local profile
  VSOCK="$VSOCK_DEVICE"
  for profile in full novsock minimal; do
    launch_qemu "$profile" "$1"
    # The command line, with long base64 credential values cut short.
    log "QEMU profile $profile: $(printf '%s\n' "${QEMU_CMD[*]}" \
      | sed -E 's/(binary:[^=]*=)([A-Za-z0-9+\/=]{16})[A-Za-z0-9+\/=]*/\1\2.../g')"
    sleep 15
    if kill -0 "$QEMU_PID" 2>/dev/null; then
      log "QEMU booted with profile $profile (VSOCK=$VSOCK)"
      return 0
    fi
    log "QEMU exited at startup under profile $profile; qemu.log tail:"
    tail -n 40 "$OUT/qemu.log" | tee -a "$OUT/driver.log" || true
    gh_error_tail "QEMU profile $profile exited at startup; its log" "$OUT/qemu.log" 40
    mv -f "$OUT/qemu.log" "$OUT/qemu-$IMAGE_LABEL-$profile.log"
    QEMU_PID=""
    if [ "$profile" = full ]; then VSOCK=0; fi
  done
  return 1
}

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

# Python is the QMP client: no socat on the runner, and QMP wants a handshake.
qmp() {
  python3 -I - "$QMP" "$@" <<'PY'
import json, socket, sys, time
sock = socket.socket(socket.AF_UNIX)
sock.settimeout(60)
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
        time.sleep(0.15)
PY
}
shot() {
  qmp screendump "$WORK/$1.ppm" >/dev/null
  convert "$WORK/$1.ppm" "$OUT/$1.png" || cp "$WORK/$1.ppm" "$OUT/$1.ppm"
}

# Best effort: OCR never fails the job. ocr_screenshots <name>...
ocr_screenshots() {
  local name as_root=()
  if ! command -v tesseract >/dev/null 2>&1; then
    [ "$(id -u)" -eq 0 ] || as_root=(sudo -n)
    timeout 300 "${as_root[@]}" apt-get install -y -qq tesseract-ocr >/dev/null 2>&1 || true
  fi
  for name in "$@"; do
    timeout 120 tesseract "$OUT/$name.png" stdout > "$OUT/$name.txt" 2>/dev/null \
      || echo "OCR unavailable" > "$OUT/$name.txt"
  done
}

# ---- guest channel ---------------------------------------------------------
# ssh is an optional first try: if the guest answers within SSH_TRY_S the host
# drives over ssh, otherwise the in-guest driver (compass-driver.service) does.
SSH_TRY_S="${SSH_TRY_S:-120}"
CHANNEL=""
READY_SEEN=no
DONE_SEEN=no
serial_has() { tr -d '\r' < "$OUT/serial.log" 2>/dev/null | grep -qx "$1"; }

# Something of ours ran in the guest. Firmware and boot loader text does not count.
serial_alive() { grep -qE 'COMPASS-(PROBE|DRIVER)-BEGIN' "$OUT/serial.log" 2>/dev/null; }

ssh_answers() {
  use_tcp
  if guest true 2>/dev/null; then return 0; fi
  [ "$VSOCK" = 1 ] || return 1
  use_vsock
  if guest true 2>/dev/null; then return 0; fi
  use_tcp
  return 1
}

# Sets CHANNEL once the guest shows a sign of life. Fails, with BOOT_FAILURE set,
# when there is none within BOOT_ALIVE_S of the launch or when QEMU exits.
wait_for_guest() {
  local alive=no started=$SECONDS next_log=$SECONDS
  while :; do
    if ssh_answers; then CHANNEL=ssh; break; fi
    if ! kill -0 "$QEMU_PID" 2>/dev/null; then
      BOOT_FAILURE="QEMU exited before the guest was reachable"
      return 1
    fi
    if [ "$alive" = no ] && serial_alive; then
      alive=yes
      log "the guest is alive on the serial console"
    fi
    if [ "$alive" = yes ]; then
      if sed -n '/COMPASS-PROBE-BEGIN/,/COMPASS-PROBE-END/p' "$OUT/serial.log" | grep '^sshd: none' >/dev/null; then
        log "the image ships no sshd; using the in-guest driver"
        CHANNEL=in-guest
        break
      fi
      if [ $((SECONDS - started)) -ge "$SSH_TRY_S" ]; then
        log "no ssh within ${SSH_TRY_S}s; using the in-guest driver"
        CHANNEL=in-guest
        break
      fi
    elif [ $((SECONDS - LAUNCHED_AT)) -ge "$BOOT_ALIVE_S" ]; then
      BOOT_FAILURE="no sign of life within ${BOOT_ALIVE_S}s"
      return 1
    fi
    if [ "$SECONDS" -ge "$next_log" ]; then
      log "still no ssh after $((SECONDS - started))s"
      next_log=$((SECONDS + 30))
    fi
    sleep 5
  done
  log "guest channel: $CHANNEL"
}

# Says why the image did not boot, in one annotation, and clears the way for the
# next one: QEMU stopped, the ISO deleted, the logs renamed after the image.
# A warning, because the notices are counted out in publish_evidence.
report_boot_failure() {
  local name picture="boot-failure-$IMAGE_LABEL" text="no screenshot"
  if [ -S "$QMP" ]; then shot "$picture" >/dev/null 2>&1 || true; fi
  stop_qemu
  rm -f "$QMP" "$DISK"
  if [ -s "$OUT/$picture.png" ]; then
    ocr_screenshots "$picture"
    text="$(log_tail "Text on the screen, by OCR" "$OUT/$picture.txt" 15 500)"
  fi
  text="GNOME OS $IMAGE_LABEL did not boot: $BOOT_FAILURE
Image: $GNOMEOS_URL, redirected to $GNOMEOS_FINAL_URL (sha256 $actual)
$(log_tail serial.log "$OUT/serial.log" 3 300)
$text
$(log_tail console.log "$OUT/console.log" 30 1600)"
  log "$text"
  gh_annotate warning "$text"
  for name in serial console qemu; do
    if [ -e "$OUT/$name.log" ]; then mv -f "$OUT/$name.log" "$OUT/$name-$IMAGE_LABEL.log"; fi
  done
}

# try_image <kind> <url> <sha256>. It runs as a condition, where `set -e` is off,
# so each step has to say what its failure means.
try_image() {
  CHANNEL=""
  BOOT_FAILURE="the download failed"
  fetch_image "$@" || return 1
  fresh_disks || die "could not create the VM's disks"
  BOOT_FAILURE="QEMU exited at startup under every profile"
  boot_qemu "$1" || return 1
  wait_for_guest
}

boot_first_live_image() {
  local candidates candidate kind url pin tried="" failed=""
  mapfile -t candidates < <(image_candidates)
  for candidate in "${candidates[@]}"; do
    read -r kind url pin <<< "$candidate"
    if try_image "$kind" "$url" "$pin"; then
      [ -z "$failed" ] || FALLBACK_NOTE="$failed This evidence is from the fallback image, GNOME OS $IMAGE_LABEL."
      return 0
    fi
    report_boot_failure
    failed="GNOME OS $IMAGE_LABEL did not boot ($BOOT_FAILURE)."
    tried="${tried:+$tried; }$GNOMEOS_FINAL_URL ($BOOT_FAILURE)"
  done
  die "no GNOME OS image booted; tried: $tried"
}

FALLBACK_NOTE=""
boot_first_live_image

ssh_flow() {
  guest true
  guest 'touch /run/compass-ssh-driven'
  log "guest is up (ssh host: $SSH_HOST)"
  guest 'cat /etc/os-release' > "$OUT/os-release.txt" 2>&1 || true

  # ---- user, autologin ------------------------------------------------------
  # TODO(#556): unverified against a real GNOME OS 51 image. GNOME OS keeps /etc
  # writable, so an autologin user is created over the root ssh the credential
  # gave us, without patching the image. If gnome-initial-setup grabs the seat
  # first, this is the step to adjust once the first run's serial.log and
  # screenshots show what the image does.
  scp "${scp_opts[@]}" "$WORK/in/prepare-session.sh" "root@$SSH_HOST:/tmp/prepare-session.sh" >/dev/null \
    || log "note: could not copy prepare-session.sh"
  guest "id $SESSION_USER >/dev/null 2>&1 || useradd -m -s /bin/bash $SESSION_USER; passwd -d $SESSION_USER || true
  mkdir -p /etc/gdm
  printf '[daemon]\nAutomaticLoginEnable=true\nAutomaticLogin=$SESSION_USER\nInitialSetupEnable=false\n' > /etc/gdm/custom.conf
  install -d -o $SESSION_USER -g $SESSION_USER -m 0755 /home/$SESSION_USER/.config
  printf 'yes\\n' > /home/$SESSION_USER/.config/gnome-initial-setup-done
  chown $SESSION_USER:$SESSION_USER /home/$SESSION_USER/.config/gnome-initial-setup-done
  loginctl enable-linger $SESSION_USER || true
  sh /tmp/prepare-session.sh autostart $SESSION_USER /tmp/compass-out || true
  systemctl restart gdm || true" || die "could not create the session user"

  # ---- (c) Flatpak and Characters -------------------------------------------
  scp "${scp_opts[@]}" "$BUNDLE" "root@$SSH_HOST:/tmp/compass.flatpak" >/dev/null \
    || die "could not copy the Flatpak bundle"
  uidn="$(guest id -u "$SESSION_USER")"
  USER_EXEC_LOGGED=no
  as_user() {
    local rc
    if guest "if command -v runuser >/dev/null 2>&1; then
  [ -e /run/compass-user-exec-mechanism ] || printf runuser > /run/compass-user-exec-mechanism
  exec runuser -u $SESSION_USER -- env HOME=/home/$SESSION_USER XDG_RUNTIME_DIR=/run/user/$uidn \
    DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$uidn/bus $*
elif command -v setpriv >/dev/null 2>&1; then
  [ -e /run/compass-user-exec-mechanism ] || printf setpriv > /run/compass-user-exec-mechanism
  exec setpriv --reuid=$SESSION_USER --regid=$SESSION_USER --init-groups -- env \
    HOME=/home/$SESSION_USER XDG_RUNTIME_DIR=/run/user/$uidn \
    DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$uidn/bus $*
else
  [ -e /run/compass-user-exec-mechanism ] || printf systemd-run > /run/compass-user-exec-mechanism
  exec systemd-run --uid=$SESSION_USER --pipe --wait --quiet --collect --service-type=exec \
    -p WorkingDirectory=/home/$SESSION_USER env HOME=/home/$SESSION_USER \
    XDG_RUNTIME_DIR=/run/user/$uidn DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$uidn/bus $*
fi"; then
      rc=0
    else
      rc=$?
    fi
    if [ "$USER_EXEC_LOGGED" != yes ]; then
      log "session-user-exec: $(guest 'cat /run/compass-user-exec-mechanism' 2>/dev/null || echo unknown)"
      USER_EXEC_LOGGED=yes
    fi
    return "$rc"
  }
  for _ in $(seq 1 60); do
    guest "test -S /run/user/$uidn/bus" 2>/dev/null && break
    sleep 5
  done
  guest "test -S /run/user/$uidn/bus" || die "the session bus never appeared"

  scp "${scp_opts[@]}" "$WORK/in/flathub.sh" "root@$SSH_HOST:/tmp/flathub.sh" >/dev/null \
    || die "could not copy flathub.sh"
  if [ -s "$WORK/in/flathub.flatpakrepo" ]; then
    scp "${scp_opts[@]}" "$WORK/in/flathub.flatpakrepo" "root@$SSH_HOST:/tmp/flathub.flatpakrepo" >/dev/null || true
  fi
  fh_rc=0
  guest "sh /tmp/flathub.sh $SESSION_USER $uidn /tmp/flathub.flatpakrepo /tmp/compass-out $RTVER" || fh_rc=$?
  for f in network.txt flatpak-install.log flathub-remote FAILURE; do
    scp "${scp_opts[@]}" "root@$SSH_HOST:/tmp/compass-out/$f" "$OUT/$f" >/dev/null 2>&1 || true
  done
  if [ "$fh_rc" -ne 0 ]; then
    gh_error_tail "network.txt" "$OUT/network.txt" 40
    gh_error_tail "flatpak-install.log" "$OUT/flatpak-install.log" 40
    if [ -s "$OUT/FAILURE" ]; then
      die "Flathub or runtime setup failed: $(tr '\n' ';' < "$OUT/FAILURE")"
    fi
    die "Flathub or runtime setup failed"
  fi
  # The bundle install used to fail without naming why; gather why first so
  # driver.log and the summary name the cause.
  bundle_diag() {
    {
      echo "### Flatpak bundle-install diagnostics (ssh)"
      echo
      echo '```'
      echo "## flatpak remotes --user --show-details"
      as_user flatpak remotes --user --show-details 2>&1 || true
      echo "## flatpak remotes --system --show-details"
      guest "flatpak remotes --system --show-details" 2>&1 || true
      echo "## flatpak info org.freedesktop.Platform//$RTVER"
      as_user flatpak info "org.freedesktop.Platform//$RTVER" 2>&1 || true
      echo "## df -h"
      guest "df -h" 2>&1 || true
      echo "## ls -lh /tmp/compass.flatpak"
      guest "ls -lh /tmp/compass.flatpak" 2>&1 || true
      echo "## flatpak-install.log (last 100 lines)"
      tail -n 100 "$OUT/flatpak-install.log" 2>&1 || true
      echo '```'
    } >"$WORK/bundle-diag.txt" 2>&1 || true
    tee -a "$OUT/driver.log" "$OUT/summary.md" >>"${GITHUB_STEP_SUMMARY:-/dev/null}" <"$WORK/bundle-diag.txt" || true
  }
  guest "chmod 644 /tmp/compass.flatpak"
  # The bundle goes in the scope that got the runtime.
  install_bundle() {
    local scope=user
    [ ! -s "$OUT/flathub-remote" ] || read -r scope _ < "$OUT/flathub-remote"
    if [ "$scope" = system ]; then
      guest "flatpak install --system -y --noninteractive --bundle /tmp/compass.flatpak"
    else
      as_user flatpak install --user -y --noninteractive --bundle /tmp/compass.flatpak
    fi
  }
  install_bundle >>"$OUT/flatpak-install.log" 2>&1 \
    || { bundle_diag; gh_error_tail "flatpak-install.log" "$OUT/flatpak-install.log" 40; die "Flatpak install failed"; }
  as_user flatpak list --columns=application,version,origin > "$OUT/flatpak-list.txt" 2>&1 || true
  # The bus read its service files before Characters was installed.
  as_user busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig \
    || log "note: the session bus did not reload its configuration"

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
  as_user "WAYLAND_DISPLAY=${wl:-wayland-0} XDG_SESSION_TYPE=wayland \
  RUST_LOG=info,compass::serve::search_providers=debug \
  setsid flatpak run $APP serve --no-hotkey >/tmp/compass-engine.err 2>&1 < /dev/null &" || true
  for _ in $(seq 1 60); do
    as_user flatpak run $APP ping >/dev/null 2>&1 && break
    sleep 5
  done
  as_user flatpak run $APP ping >/dev/null 2>&1 || log "note: the engine never answered a ping"
  settle_session() {
    guest "sh /tmp/prepare-session.sh settle $SESSION_USER /tmp/compass-out" 2>&1 | tee -a "$OUT/driver.log" \
      || log "note: the session preparation did not finish"
  }
  ui_log() { guest "cat /tmp/compass-ui.err" 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' || true; }
  # wait_ui_state <seconds> <pattern>: a launcher state line matching it.
  wait_ui_state() {
    local deadline=$((SECONDS + $1))
    until grep -q "compass_ui::state: $2" <<< "$(ui_log)"; do
      [ "$SECONDS" -lt "$deadline" ] || return 1
      sleep 2
    done
  }
  settle_session
  # No WGPU_BACKEND, as in run.sh (#542).
  as_user "WAYLAND_DISPLAY=${wl:-wayland-0} XDG_SESSION_TYPE=wayland \
  RUST_LOG=info,compass_ui::state=debug \
  setsid flatpak run --env=COMPASS_NO_ONBOARDING=1 $APP ui >/tmp/compass-ui.err 2>&1 < /dev/null &" || true
  wait_ui_state 120 '.*window=open' || log "note: the launcher never logged an open window"
  sleep 5
  shot before-typing
  qmp keys s m i l e
  if ! wait_ui_state 20 'query="smile"'; then
    log "note: the launcher did not report the query; preparing the session again"
    shot typing-retry
    settle_session
    # Only into an empty field, so that late keys are not doubled.
    if grep -q 'compass_ui::state: query="" ' <<< "$(ui_log | grep -F 'compass_ui::state: ' | tail -n 1)"; then
      qmp keys s m i l e
      wait_ui_state 20 'query="smile"' || log "note: the launcher did not report the query after a retry"
    else
      log "note: not retyping; the launcher's last state does not show an empty query"
    fi
  fi
  sleep 10
  shot after-typing

  # ---- (e) evidence ---------------------------------------------------------
  scp "${scp_opts[@]}" "$WORK/in/characters-probe.sh" "root@$SSH_HOST:/tmp/characters-probe.sh" >/dev/null \
    || log "note: could not copy characters-probe.sh"
  guest "chmod 644 /tmp/characters-probe.sh" || true
  as_user sh /tmp/characters-probe.sh "$APP" > "$OUT/characters-probe.txt" 2>&1 || true
  as_user sh /tmp/characters-probe.sh "$APP" ini > "$OUT/characters-provider.ini" || true
  guest "cat /tmp/compass-engine.err" 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' > "$OUT/engine.log" || true
  ui_log > "$OUT/ui.log"
  scp "${scp_opts[@]}" "root@$SSH_HOST:/tmp/compass-out/session.txt" "$OUT/session.txt" >/dev/null 2>&1 || true
  as_user flatpak run $APP query --json smile > "$OUT/query-smile.json" 2>&1 || true
  as_user flatpak info org.gnome.Characters > "$OUT/characters-info.txt" 2>&1 || true
  as_user busctl --user list 2>&1 | grep -i gnome > "$OUT/busctl-gnome.txt" || true
  guest "journalctl _UID=$uidn --no-pager" > "$OUT/journal-user.txt" 2>&1 || true
  # TODO(#556): run `checks.sh search-providers` in the guest. It assumes the
  # `compass` flatpak installation and a system-wide install, and this one may be --user.


}

# Loop-mount COMPASSOUT read-only (noload: the guest may not have unmounted it)
# and copy what run.sh collected into $OUT.
collect_guest_out() {
  local mnt="$WORK/outmnt"
  [ "$GUEST_OUT_COLLECTED" != yes ] || return 0
  [ -s "$WORK/out.img" ] || return 1
  if [ -n "$QEMU_PID" ] && kill -0 "$QEMU_PID" 2>/dev/null; then
    kill "$QEMU_PID" 2>/dev/null || true
    wait "$QEMU_PID" 2>/dev/null || true
  fi
  mkdir -p "$mnt"
  mount -o loop,ro,noload "$WORK/out.img" "$mnt" 2>>"$OUT/driver.log" || return 1
  cp -a "$mnt"/. "$OUT"/ 2>/dev/null || true
  umount "$mnt" || true
  rm -rf "$OUT/lost+found"
  GUEST_OUT_COLLECTED=yes
}

report_guest_install_failure() {
  if grep -q -e 'runtime install failed' -e 'Flatpak install failed' "$OUT/FAILURE" 2>/dev/null; then
    gh_error_tail "guest-run.log" "$OUT/guest-run.log" 40
    gh_error_tail "flatpak-install.log" "$OUT/flatpak-install.log" 40
    if [ -s "$OUT/bundle-diagnostics.txt" ]; then
      tee -a "$OUT/driver.log" "$OUT/summary.md" >>"${GITHUB_STEP_SUMMARY:-/dev/null}" <"$OUT/bundle-diagnostics.txt" || true
    fi
    die "in-guest failure: $(tr '\n' ';' < "$OUT/FAILURE")"
  fi
}

in_guest_flow() {
  local i
  for ((i = 0; i * 5 < BOOT_BUDGET_S; i++)); do
    if serial_has READY; then READY_SEEN=yes; break; fi
    if serial_has DONE; then
      DONE_SEEN=yes
      collect_guest_out || die "could not collect anything from the guest"
      report_guest_install_failure
      die "the in-guest driver finished without READY (see guest-run.log)"
    fi
    kill -0 "$QEMU_PID" 2>/dev/null || die "QEMU exited before READY"
    sleep 5
  done
  [ "$READY_SEEN" = yes ] || die "READY never appeared on the serial console within ${BOOT_BUDGET_S}s"
  log "READY seen"
  shot before-typing
  qmp keys s m i l e
  sleep 10
  shot after-typing
  for ((i = 0; i < 90; i++)); do
    if serial_has DONE; then DONE_SEEN=yes; break; fi
    kill -0 "$QEMU_PID" 2>/dev/null || break
    sleep 5
  done
  log "DONE seen: $DONE_SEEN"
  collect_guest_out || die "could not collect anything from the guest"
  if [ -s "$OUT/FAILURE" ]; then
    gh_error_tail "guest-run.log" "$OUT/guest-run.log" 40
    gh_error_tail "flatpak-install.log" "$OUT/flatpak-install.log" 40
  fi
  # Install failures fail the job with the guest's reason; UNCOVERED (Characters
  # missing) and search content never do, because the check is report-only.
  report_guest_install_failure
  [ -e "$OUT/os-release.txt" ] || [ -e "$OUT/engine.log" ] || die "nothing could be collected from the guest"
}

# The verdict line for the evidence in DIR. Only the engine's own log can say
# ANSWERED: the direct probe and the OCR are evidence for a reader, not for this.
# A silent engine is UNCOVERED, because keys that never reached the launcher look
# the same. `answered provider=` keeps out "search provider answered too slowly
# for the shell", which is about Compass's own provider. ui.log only explains a
# missing answer, and only when it was collected.
characters_verdict() {
  local dir="$1" log="$1/engine.log" ui="$1/ui.log"
  local id='org\.gnome\.Characters(\.[A-Za-z0-9_.-]+)?'
  if grep -qE "search provider answered provider=$id results=[1-9]" "$log" 2>/dev/null; then
    echo "VERDICT: ANSWERED"
  elif [ ! -s "$dir/characters-provider.ini" ] \
    && ! grep -qE '^ *ID: org\.gnome\.Characters$' "$dir/characters-info.txt" 2>/dev/null; then
    echo "VERDICT: UNCOVERED: Characters is not installed"
  elif grep -qs 'note: the engine never answered a ping' "$dir/guest-run.log" "$dir/driver.log"; then
    echo "VERDICT: UNCOVERED: the engine never answered a ping"
  elif [ ! -s "$log" ]; then
    echo "VERDICT: UNCOVERED: engine.log is empty"
  elif [ -e "$ui" ] && ! grep -q 'compass_ui::state: .*window=open' "$ui"; then
    echo "VERDICT: UNCOVERED: the launcher window never opened"
  elif [ -e "$ui" ] && ! grep -q 'compass_ui::state: query="smile"' "$ui"; then
    echo "VERDICT: UNCOVERED: the launcher never received the query smile"
  elif ! grep -qE 'search provider (answered provider=|failed|is not reachable)' "$log"; then
    echo "VERDICT: UNCOVERED: engine.log shows no provider activity"
  else
    echo "VERDICT: NOT ANSWERED"
  fi
}

# Not-reachable warnings as "<count> <bus name>" lines.
not_reachable_counts() {
  grep 'search provider is not reachable' "$OUT/engine.log" 2>/dev/null \
    | sed -n 's/.*bus_name=\([^ ]*\).*/\1/p' | sort | uniq -c || true
}

# The provider lines of engine.log, Characters first so the cut keeps them.
provider_lines() {
  local lines
  lines="$(grep 'search provider' "$OUT/engine.log" 2>/dev/null || true)"
  grep 'org\.gnome\.Characters' <<< "$lines" || true
  grep -v 'org\.gnome\.Characters' <<< "$lines" || true
}

launcher_query_line() {
  if [ ! -e "$OUT/ui.log" ]; then
    echo 'Launcher reported query="smile": unknown (no ui.log)'
  elif grep -q 'compass_ui::state: query="smile"' "$OUT/ui.log"; then
    echo 'Launcher reported query="smile": yes'
  else
    echo 'Launcher reported query="smile": no'
  fi
}

# Whether the launcher found a renderer it can run (#542). Report-only: it decides
# neither the exit status nor the verdict.
renderer_fallback_line() {
  local ui="$OUT/ui.log" result renderer
  if [ ! -e "$ui" ]; then
    result="unknown (no ui.log)"
  elif grep -qE 'panicked|Shader requires' "$ui"; then
    result="FAILED: the launcher panicked"
  elif ! grep -q 'compass_ui::state: .*window=open' "$ui"; then
    result="FAILED: the window never opened"
  elif grep -q 'switching renderer' "$ui"; then
    renderer="$(sed -nE '/switching renderer/{s/.* renderer="?([A-Za-z0-9_-]+).*/\1/p;q}' "$ui")"
    result="switched to ${renderer:-an unnamed renderer}, window opened"
  else
    result="window opened without a switch"
  fi
  echo "Renderer fallback (#542): $result"
}

# What the launcher said, most useful first so the notice's cut keeps it.
launcher_lines() {
  renderer_fallback_line
  launcher_query_line
  echo "Panics and shader errors:"
  grep -E 'panicked|Shader requires' "$OUT/ui.log" 2>/dev/null | head -n 5 | cut -c1-300 || true
  echo "Last state lines:"
  grep -F 'compass_ui::state: ' "$OUT/ui.log" 2>/dev/null | tail -n 5 | cut -c1-300 || true
  echo "Other ui.log lines (last 10):"
  grep -vE 'compass_ui::state: |MESA|radv' "$OUT/ui.log" 2>/dev/null | tail -n 10 | cut -c1-120 || true
}

# session.txt without the raw tables: the findings, then each program once.
session_lines() {
  [ -s "$OUT/session.txt" ] || { echo missing; return 0; }
  grep -E '^(note|seat0|masked|terminated|OverviewActive)' "$OUT/session.txt" | cut -c1-160 | head -n 15 || true
  echo "Programs in the session:"
  # On one line, as the executable's name, plus the process name when that differs.
  awk -F'|' '/^[0-9]+\|/ { exe = $3; sub(/.*\//, "", exe); print (index(exe, $2) == 1 ? exe : $2 "(" exe ")") }' \
    "$OUT/session.txt" | sort -u | paste -sd' ' || true
  grep '^autostart' "$OUT/session.txt" | cut -c1-160 || true
}

# Which image gave the evidence. VERSION_ID is 51 on the release candidate too.
image_lines() {
  local key value
  echo "Image: $GNOMEOS_URL, redirected to $GNOMEOS_FINAL_URL (sha256 $actual)"
  for key in VERSION_ID IMAGE_VERSION; do
    value="$(sed -n "s/^$key=//p" "$OUT/os-release.txt" 2>/dev/null | tr -d '"' || true)"
    echo "Guest $key: ${value:-unknown}"
  done
  [ -z "$FALLBACK_NOTE" ] || echo "$FALLBACK_NOTE"
}

# At most 8 notices: GitHub shows 10 per step.
publish_evidence() {
  gh_notice "$VERDICT
Guest channel: $CHANNEL
$(image_lines)"
  gh_notice "GNOMEOS_URL=$GNOMEOS_URL
Redirected to: $GNOMEOS_FINAL_URL
GNOMEOS_SHA256=$actual"
  gh_notice "Not-reachable warnings per bus name:
$(not_reachable_counts)
engine.log provider lines:
$(provider_lines)"
  gh_notice "characters-probe.txt:
$(cat "$OUT/characters-probe.txt" 2>/dev/null || echo missing)
characters-info.txt:
$(head -n 12 "$OUT/characters-info.txt" 2>/dev/null || echo missing)"
  gh_notice "after-typing.png, by OCR:
$(cat "$OUT/after-typing.txt" 2>/dev/null || echo missing)"
  gh_notice "$(launcher_lines)"
  gh_notice "session.txt:
$(session_lines)"
  if [ -s "$OUT/FAILURE" ]; then
    gh_notice "FAILURE:
$(cat "$OUT/FAILURE")"
  fi
}

if [ "$CHANNEL" = ssh ]; then ssh_flow; else in_guest_flow; fi

ocr_screenshots before-typing after-typing
VERDICT="$(characters_verdict "$OUT")"
log "$VERDICT"

FENCE='```'
{
  echo "### GNOME OS search-provider check (#556)"
  echo
  echo "$VERDICT"
  echo
  renderer_fallback_line
  echo
  launcher_query_line
  echo
  image_lines | sed 's/^/- /'
  echo
  echo "- Guest channel: **$CHANNEL**"
  if [ "$CHANNEL" = in-guest ]; then
    echo "- READY seen: $READY_SEEN; DONE seen: $DONE_SEEN"
    [ ! -s "$OUT/FAILURE" ] || echo "- Guest stage failures: $(tr '\n' ';' < "$OUT/FAILURE")"
    if [ -s "$OUT/FAILURE" ]; then
      echo
      echo "Last 40 lines of guest-run.log:"
      echo "$FENCE"
      tail -n 40 "$OUT/guest-run.log" 2>/dev/null || true
      echo "$FENCE"
      echo
      echo "Guest network state (network.txt):"
      echo "$FENCE"
      cat "$OUT/network.txt" 2>/dev/null || true
      echo "$FENCE"
    fi
  fi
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
  echo "- ServiceUnknown / not-reachable warning lines per bus name:"
  not_reachable_counts | sed 's/^/  - /'
  echo
  echo "Supporting evidence, which does not decide the verdict. Direct probe from the Compass sandbox:"
  echo "$FENCE"
  cat "$OUT/characters-probe.txt" 2>/dev/null || true
  echo "$FENCE"
  echo
  echo "Text in \`after-typing.png\`, by OCR:"
  echo "$FENCE"
  cat "$OUT/after-typing.txt" 2>/dev/null || true
  echo "$FENCE"
} | tee "$OUT/summary.md" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
publish_evidence
log "done"

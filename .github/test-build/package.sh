#!/usr/bin/env bash
# Assembles the Compass test build: the app, the engine laid out as its packages are, Node for
# extensions, the GNOME extension and a start script.
#
#   .github/test-build/package.sh <app binary> <extension runtime.js> <output dir>
#
# The engine's release binaries must already be built in engine/target/release.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
app="$(realpath "$1")"
runtime="$(realpath "$2")"
mkdir -p "$3"
out="$(realpath "$3")"
pkg="$out/compass-test-build"

mkdir -p "$pkg/gnome-extension"
DESTDIR="$out/stage" PREFIX=/usr BIN_DIR="$root/engine/target/release" \
  RUNTIME_JS="$runtime" REQUIRE_RUNTIME=1 NODE_BIN="$(command -v node)" \
  bash "$root/engine/scripts/packaging/install-rust-engine.sh"
mv "$out/stage/usr" "$pkg/engine"
rm -r "$out/stage"

install -m755 "$app" "$pkg/switchblade"
install -m755 "$root/.github/test-build/compass.sh" "$pkg/compass.sh"
install -m644 "$root/.github/test-build/README.txt" "$pkg/README.txt"
install -m644 "$root/LICENSE" "$pkg/LICENSE"
install -m644 "$root/engine/LICENSE" "$pkg/LICENSE-engine"
cp -r "$root/engine/extensions/gnome-shell/compass@tunaos.org" "$pkg/gnome-extension/"

tar -czf "$out/compass-test-build.tar.gz" -C "$out" compass-test-build
ls -lh "$out/compass-test-build.tar.gz"

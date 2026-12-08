# Nightly Flatpak

The nightly lane builds the `testing` branch into a Flatpak with the id
`org.tunaos.compass.Nightly`. It is published as a GitHub Actions artifact and
as a GitHub prerelease tagged `nightly-YYYYMMDD`. It is not a stable channel.

`.github/workflows/nightly-flatpak.yaml` runs at 02:00 UTC every day, on pushes
to `testing`, and on manual dispatch. All three do the same thing: call
`.github/workflows/flatpak.yaml` with `ref: testing`, build x86_64 and aarch64,
and publish the two bundles. `flatpak.yaml` keeps its old defaults, so its
stable callers (the VM tier, Suite 1, tier 2) are unchanged.

## Install a nightly

Download a bundle from the `nightly-YYYYMMDD` prerelease under Releases. Pick
the file for your architecture:

- `org.tunaos.compass.Nightly-x86_64.flatpak`
- `org.tunaos.compass.Nightly-aarch64.flatpak`

Verify it before installing. The prerelease carries `SHA256SUMS` alongside the
bundles:

```sh
sha256sum -c SHA256SUMS --ignore-missing
flatpak install --user --bundle org.tunaos.compass.Nightly-x86_64.flatpak
flatpak run org.tunaos.compass.Nightly
```

Nightly bundles are not signed. The checksum file is the integrity check; get
it from the same prerelease as the bundle.

## Separation from stable

A nightly and a stable install side by side. They have different application
ids, so they also have different desktop entries (`Compass Nightly` versus
`Compass`), icons, D-Bus names and `~/.var/app/` data directories. Settings and
extension state are not shared.

The nightly lane does not touch a stable channel:

- It never pushes to GHCR and never updates the tuna-os/docs Flatpak index.
- It never moves a stable tag or changes the `latest` GitHub release; the
  prerelease sets `make_latest: false`.
- `publish-flatpak.yaml` and `auto-release.yaml` are unchanged and still keyed
  to `main`.
- The icon check that exists for the TunaOS software centre is skipped for the
  nightly id, which never enters that remote.

Nightly builds carry the same runtime, permissions and smoke tests as stable.
A nightly that fails those checks never reaches the prerelease.

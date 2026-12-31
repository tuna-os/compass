# Actions cache budget

Audit of the repository's GitHub Actions cache (issue #558). Line numbers are
true at commit `d368f8ec7`. Workflow files are off limits to agents, so this
page holds the finding and a patch for a maintainer to apply in one go.

## Finding

On 2026-12-18 the repository held 7.9 GB in 1014 entries. Two things cause it.

1. **About 1000 small entries come from sccache's GitHub Actions backend.**
   `SCCACHE_GHA_ENABLED: "true"` is set at `rust.yaml:46`, `:189`, `:521` and
   `:590`, at `perf.yaml:81` and `:259`, and at `wlroots.yaml:51`. That backend
   stores one cache entry per compiled artifact, so one build writes hundreds.
2. **The large entries are per-job `target` caches keyed on `Cargo.lock`.**
   `suite4` (`perf.yaml:110`), `suite1` (`suite1.yaml:75`), `flatpak-runtime`
   (`flatpak.yaml:129`, keyed on arch and manifest hash), `upstream-compare`
   (`perf.yaml:294`), and in `rust.yaml` `cargo` (`:94`), `coverage` (`:215`),
   `msrv` (`:284`), `seam` (`:314`), `crypto-parity` (`:335`),
   `scorer-parity` (`:393`), `runtime` (`:459`), `paint` (`:544`) and `suite0`
   (`:613`). Every `Cargo.lock` change makes a new entry for each of them. The
   biggest are suite4 (2.36 GB), suite1 (2.07 GB) and flatpak-runtime (1.5 GB).

Actions caches are scoped to the ref that saved them. A pull request can read
the default branch's caches but not another PR's, and every PR run saves its own
copy. The `restore-keys` prefixes are already in place, so the cost is in what
is saved, not in what is restored.

## Applied

The sccache GHA backend is removed. `rust.yaml` (`check`, `coverage`, `paint`,
`suite0`) and the `perf.yaml` SLA job no longer use sccache, because each
restores a `target` cache. `wlroots.yaml` and the `perf.yaml` upstream-compare
job have no `target` cache, so they keep sccache on a local `SCCACHE_DIR`
saved as one `actions/cache` entry. The `target` caches in `rust.yaml`, `perf.yaml` (suite4) and
`suite1.yaml` now restore with `actions/cache/restore` and save with
`actions/cache/save` only on main after a green job; `actions.lock` pins them
under their parent `actions/cache` entries. The flatpak-runtime cache, the
`perf.yaml` upstream-compare caches (sccache, cargo, AppImage) and the
`rust.yaml` `extension-api-seam` cargo cache follow the same restore-then-save-on-main
shape. `check`, `crypto-parity`, `scorer-parity` and `extension-runtime` share
one `rust-dev-` target key, and only `check` saves it. `wlroots.yaml` is
unchanged: it never runs on a push to main. Still to do: the one-off purge of
stale caches and the measurement below.

## Proposed change

### Save only on main

For each `actions/cache` step on a `target` cache, split it in two. PRs restore;
only pushes to `main` save. Shown for `rust.yaml:87`; the same shape applies to
every key listed above.

```yaml
      - name: Restore cargo
        id: cargo-cache
        uses: actions/cache/restore@v5.1.0
        with:
          path: |
            ~/.cargo/registry
            ~/.cargo/git
            target
          key: cargo-${{ runner.os }}-${{ hashFiles('**/Cargo.lock', 'rust-toolchain.toml') }}
          restore-keys: cargo-${{ runner.os }}-

      # ... build and test steps ...

      - name: Save cargo
        if: github.ref == 'refs/heads/main' && success() && steps.cargo-cache.outputs.cache-hit != 'true'
        uses: actions/cache/save@v5.1.0
        with:
          path: |
            ~/.cargo/registry
            ~/.cargo/git
            target
          key: cargo-${{ runner.os }}-${{ hashFiles('**/Cargo.lock', 'rust-toolchain.toml') }}
```

Guard the save with `cache-hit != 'true'`: cache keys are immutable, so a
save on an exact hit would compress `target` only to be rejected with HTTP 409.

Put the save step after the build and give it `if: always() && ...` only if a
partial cache is worth keeping; the default is to save on success.

### Replace the sccache GHA backend

Drop `SCCACHE_GHA_ENABLED` in all seven places. Jobs that already restore a
`target` cache (every one in `rust.yaml`, `perf.yaml` and `suite1.yaml`) gain
little from sccache on top, so remove `RUSTC_WRAPPER: sccache` and the
"Set up sccache" step there. Keep sccache only where a job has no target cache
(`wlroots.yaml`), and give it a local directory stored as one entry:

```yaml
    env:
      RUSTC_WRAPPER: sccache
      SCCACHE_DIR: ${{ github.workspace }}/.sccache
      SCCACHE_CACHE_SIZE: 2G
    steps:
      - uses: mozilla-actions/sccache-action@v0.0.11
      - uses: actions/cache/restore@v5.1.0
        with:
          path: .sccache
          key: sccache-wlroots-${{ runner.os }}-${{ hashFiles('**/Cargo.lock') }}
          restore-keys: sccache-wlroots-${{ runner.os }}-
      # ... build ...
      - if: github.ref == 'refs/heads/main'
        uses: actions/cache/save@v5.1.0
        with:
          path: .sccache
          key: sccache-wlroots-${{ runner.os }}-${{ hashFiles('**/Cargo.lock') }}
```

The `sccache statistics` step at `rust.yaml:168` stays wherever sccache stays,
because the hit rate is part of the measurement below.

### Share one key where the profile matches

In `rust.yaml`, `cargo`, `seam`, `crypto-parity`, `scorer-parity` and `runtime`
build the dev profile with the same toolchain. Give them one key,
`rust-dev-${{ runner.os }}-${{ hashFiles('**/Cargo.lock', 'rust-toolchain.toml') }}`,
saved by the `cargo` job alone on main; the others restore it. Keep `coverage`
(instrumented build), `msrv` (different toolchain), `paint`, `suite0`, `suite1`
and `suite4` on their own keys, since their artifacts differ. Do the sharing
last, and check the restored size is not larger than the unshared caches.

## One-off cleanup

Run once, after the patch merges, so the old entries do not count against the cap:

```sh
gh cache delete --all --repo tuna-os/compass
# or only one family, for example the stale PR-ref entries:
gh cache list --repo tuna-os/compass --limit 1000 --json id,ref \
  --jq '.[] | select(.ref | startswith("refs/pull/")) | .id' \
  | xargs -n1 gh cache delete --repo tuna-os/compass
```

## Measurement

Record before applying the patch and again after 2 weeks:

- Cache size and count: `gh api repos/tuna-os/compass/actions/cache/usage`.
- Hit rate: the `sccache --show-stats` output (`rust.yaml:168`) for jobs that
  keep sccache, and the "Cache restored from key" lines for target caches.
- Wall time and job minutes for the affected jobs (`rust.yaml`, `perf.yaml`,
  `suite1.yaml`, `wlroots.yaml`), from the run history.

Target: under 10 GB and well under 100 entries, with no job-time regression.

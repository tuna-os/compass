# Benchmarks: Compass against Vicinae

This page backs every number in the README. Each figure says which kind it is:

- **head-to-head**: Compass and upstream Vicinae measured by the same script, on the same
  machine, in the same session, with alternating run order.
- **Compass only**: no upstream figure measured the same way exists yet.

Nothing here is estimated. A figure we could not measure is listed under
[Still to measure](#still-to-measure) and left out of the tables.

## Reproduce

```sh
just bench-compare                 # or: scripts/bench/compare.sh [OUTPUT_DIR] [RUNS]
```

It needs the pinned Rust toolchain, a C++23 compiler, `python3`, `sway`, `grim`, `wtype`,
`dbus-daemon` and binutils. The upstream AppImage bundles Qt but loads GL dispatch, font and X client
libraries from the host. On Ubuntu these are `libopengl0`, `libglx0`, `libegl1`, `libfontconfig1`,
`libfreetype6` and `libx11-xcb1`, and the script names any that are missing before it builds
anything. No GPU and no running desktop are needed. The script:

1. Downloads the upstream **Vicinae v0.29.0** x86_64 AppImage named in
   [`scripts/bench/baseline.json`](../../scripts/bench/baseline.json) and refuses it unless its
   SHA-256 matches (`4d32f758…fe86bc`). It extracts the AppImage and does not mount it, so FUSE is
   not needed. The binary is unmodified.
2. Builds `compass`, `compass-file-indexer`, `compass-sandbox-exec`, `fuzzy-throughput` and
   `head-to-head` in release mode, and builds upstream's header-only fuzzy scorer into
   [`scripts/bench/fuzzy/cpp_rank.cpp`](../../scripts/bench/fuzzy/cpp_rank.cpp) with `-O2`.
3. Runs [`scripts/bench/compare.py`](../../scripts/bench/compare.py). It starts a private
   headless Sway (pixman renderer, 1280×800), a private D-Bus bus with no activatable services,
   and throwaway `HOME`/`XDG_*` directories. Each engine runs under `unshare --net` where the
   machine permits it, because upstream fetches currency rates at startup. Where it does not, as on
   a hosted CI runner, both engines have the host's network and the report says so. It indexes the
   738-entry real-host desktop corpus (`crates/compass-testkit/corpus/desktop-entries/real`).
   Nothing touches the caller's session, bus, home or input devices.
4. Writes `report.json` (every run, every sample, both sides' versions and SHA-256s, and the machine
   details), `points.jsonl` for the upstream gate, `versions.txt`, the warm-ping reports under
   `ping/`, and per-run logs and screenshots.

Each run cold-starts one engine with its window open: `compass start` for Compass and
`AppRun server --open --no-extension-runtime` for upstream, with onboarding marked complete. Neither
engine runs TypeScript extensions. The measurements are:

| Metric | Definition |
|---|---|
| Engine ready | exec until the first successful IPC ping (upstream: JSON-RPC `Ipc/ping`; Compass: `compass ping`, which pays a CLI spawn on every poll, so the figure is conservative) |
| First frame | exec until the first screenshot that differs from the empty output |
| Launcher populated | exec until the last change to the picture before it idles. Rows that change on their own (the footer clock, the caret) are learned per run and excluded |
| Keystroke to frame | `wtype fire` until the first changed screenshot outside those rows |
| Idle / after-search memory | the summed `smaps_rollup` RSS and PSS of every process carrying the run's environment tag, so detached helpers count. Taken 5 s after the first frame, and again 1 s after the typed frame settles |
| Threads, processes, shared objects | from `/proc` at idle, over the same process set |
| Summon (Compass only) | after those, the resident launcher is hidden and shown again 10 times in each run: from spawning `compass show` until the first screenshot that differs from the empty output. `report.json` has every sample, p50 and p95 under `summon` |
| Summon client spawn (Compass only) | from spawning `compass show` until that process exits, which it does once the engine has acknowledged the request. It is part of the summon figure, not added to it |
| Warm IPC ping | after the cold starts, both engines are started once and left idle, and `head-to-head` (`compass-testkit`) pings both over persistent sockets: 1,000 samples after 100 warm-ups, alternating AB/BA, once per run. Its median excludes connection setup and process spawn |

One screenshot takes a median of 16 ms, so that is the time resolution of the frame metrics,
summon included.

`perf.yaml` runs this on a hosted runner for every pull request, every push to `main` and every six
hours. Its `upstream-gate` job holds five of these actions to no worse than upstream: the warm ping,
keystroke to frame, first frame, launcher populated and idle RSS. The tolerance comes from the
measured spread of earlier runs. [PERF-GATES.md](./PERF-GATES.md#against-upstream-vicinae) explains
the rule and lists what is excluded and why.

## Results: 2026-09-25

Machine: 4 vCPU Intel Xeon @ 2.10 GHz, 16 GB, Ubuntu 24.04.4, kernel 6.18.44. Both engines draw
through Mesa's llvmpipe; `libgallium` is mapped in both. There is no GPU. The machine was shared
with other builds, with a load average of 6–8 throughout. Both engines ran under the same load,
alternating, but absolute times on an idle desktop with a GPU will be lower. Compass is commit
`a037d82` plus this change, built with rustc 1.94.1. Raw data:
[`benchmarks/2026-09-25-compare/report.json`](./benchmarks/2026-09-25-compare/report.json).

### Cold start, latency and memory (head-to-head, median of 5 runs each)

| | Compass | Vicinae 0.29.0 | |
|---|---:|---:|---|
| Engine ready (IPC answers) | **96 ms** | 1,746 ms | 18× sooner |
| First frame on screen | **873 ms** | 1,716 ms | 2.0× sooner |
| Launcher populated | **908 ms** | 2,330 ms | 2.6× sooner |
| Keystroke to updated frame | **56 ms** | 153 ms | 2.7× sooner |
| Idle memory, PSS | **218 MiB** | 263 MiB | 17% less |
| Idle memory, RSS | **249 MiB** | 283 MiB | 12% less |
| Memory after a search, PSS | **218 MiB** | 265 MiB | 18% less |
| Shared objects mapped | **46** | 136 | |
| Processes | 3 | 3 | engine, window, file indexer / server, file indexer, input server |
| Threads | 48 | 39 | **Compass uses more** (Tokio and rayon pools) |

Per-run values (ms: ready / first frame / populated / keystroke):

| Run | Compass | Vicinae |
|---|---|---|
| 1 | 96 / 721 / 770 / 52 | 1,904 / 1,716 / 2,560 / 153 |
| 2 | 84 / 875 / 908 / 64 | 1,847 / 1,881 / 3,810 / 137 |
| 3 | 97 / 873 / 920 / 53 | 1,746 / 1,710 / 2,330 / 154 |
| 4 | 104 / 702 / 702 / 56 | 1,710 / 1,743 / 2,318 / 144 |
| 5 | 92 / 1,028 / 1,068 / 76 | 1,582 / 1,451 / 2,225 / 196 |

Screenshots of the typed frame from run 1:
[Compass](./benchmarks/2026-09-25-compare/compass-1-typed.png) and
[Vicinae](./benchmarks/2026-09-25-compare/upstream-1-typed.png). Both show the same three
applications for `fire`.

Memory is dominated by the software renderer on both sides. The earlier Xvfb comparison
([2026-09-20](./benchmarks/2026-09-20-upstream-v0.29.0/README.md)) measured 117 MiB against
215 MiB PSS with a different renderer path. Treat the ratio as the result, not the absolute
figure.

### Fuzzy ranking, top 20 of 10,000 items (head-to-head)

This uses the same 10,000 names that `benches/slas.rs` ranks, and the same queries, with 500 timed
iterations after 10 warm-ups. The time covers scoring the haystack, sorting the matches and taking
the top 20. Medians, in µs:

| Query | Vicinae scorer (C++, 1 core) | Compass scorer (1 core) | Compass as shipped (rayon, 4 cores) |
|---|---:|---:|---:|
| `ed` | 884 | 1,388 | **724** |
| `fire` | **440** | 1,010 | 530 |
| `sysmon` | **563** | 1,304 | 608 |
| `calc pro` | 590 | 1,171 | **555** |
| `q` (no match) | **270** | 594 | 310 |
| `zzzz` (no match) | **285** | 849 | 621 |

**This one is not a win.** Per core, the Compass scorer is 2–3× slower than upstream's. What
Compass ships spreads the scoring across cores with rayon, which is roughly at parity on this
4-core machine: ahead on two queries and behind on four. Both are well inside the 2 ms SLA. For
`ed`, Compass accepts 1,450 matches where upstream accepts 500, so it does more sorting work. This
is a real target for optimisation, and the README does not claim it.

### Size and dependencies (head-to-head, static)

| | Compass | Vicinae 0.29.0 AppImage |
|---|---:|---:|
| Download | not yet published as a single artifact | 101.5 MB (AppImage) |
| Program files, uncompressed | 72.4 MB: `compass` 62.3 MB + file indexer 9.7 MB + sandbox launcher 0.5 MB, stripped | 310.1 MB extracted |
| Libraries linked (`DT_NEEDED`, main binary) | 6 (libc, libm, libgcc_s, libssl, libcrypto, ld.so) | 32 for `vicinae-server`, 16 of them Qt/KF6 |
| Libraries bundled | 0 | 122 |
| Qt | none | Qt 6 (Quick, QML, Widgets, Wayland, DBus, Network, Svg…) |

The AppImage bundles its libraries. A distribution package of Vicinae would share the system's Qt,
so the 310 MB overstates what Vicinae costs on a machine that already has Qt 6.

### Compass-only: the SLA benches

These come from `cargo bench -p compass-testkit --bench slas` on the same machine, reported by
`scripts/ci/criterion-report.py`, the same pair the "Suite 4: SLA benches" CI job runs:

| Row | Median | SLA |
|---|---:|---:|
| Fuzzy search, top 20 of 10,000 items | 1,450 µs | < 2,000 µs |
| IPC round trip over the local socket | 8.5 µs | < 500 µs |

The earlier head-to-head ping measurement, over persistent sockets, is in
[HEAD-TO-HEAD.md](./HEAD-TO-HEAD.md). Compass answered in 8.6–17.4 µs and upstream in 20.7–37.4 µs
(median).

## Summon on headless Mutter: commit 95a2553

Compass only, from Tier 2 run 52859044736, the pull request run of
[#679](https://github.com/tuna-os/compass/pull/679) (head `95a2553`, merged as `887d335b8`;
artifacts `flatpak-probe-logs-gnome50` and `flatpak-probe-logs-gnome51`, `tier2-session.log`).
**These are not GPU or GNOME Shell figures.**

Machine: GitHub hosted `ubuntu-24.04` runner, a Fedora container, headless Mutter (50.7 and 51.2,
"surfaceless renderer without GPU") without GNOME Shell, and the Flatpak bundle. The artifacts
record no CPU, and the logs do not say which renderer the launcher used.

Method: the loop in [`scripts/tier2/session.sh`](../../scripts/tier2/session.sh), 50 times `show`,
1 s rest, `hide`, 0.3 s rest. Only the loop's summons are counted, not the ones before it or in the
later `instance` pass. p50 and p95 are nearest-rank, as the script computes them.

| GNOME (Fedora) | Figure | Samples | p50 | p95 |
|---|---|---:|---:|---:|
| 50 (44) | `summon_draw_ms` | 50 | 146 ms | 164 ms |
| 50 (44) | `summon_painted_ms` | 50 | 181 ms | 191 ms |
| 51 (45) | `summon_draw_ms` | 50 | 155 ms | 158 ms |
| 51 (45) | `summon_painted_ms` | 50 | 175 ms | 181 ms |

Both figures are timed inside the launcher from the engine's `Show`: `summon_draw_ms` to the first
redraw request and `summon_painted_ms` to the redraw request after that one, so the first paint and
present are inside it. Both are floors: neither is compositor presentation or photons, and neither
includes the client. They are therefore not comparable with the screenshot timings under Sway below.

## Summon on Sway with llvmpipe: commit 70ddeef27

Compass only, from the `perf.yaml` artifact
`upstream-compare-70ddeef275e0bf977f424417597f08a45aedc6d0` of run 52563400292. **This is llvmpipe
on a hosted runner, not the GPU and GNOME figure.**

Machine: hosted runner, 4 CPUs of an AMD EPYC 7763, 16 GB, Ubuntu 24.04.5, kernel
7.0.0-1020-azure, load average 3.47 at the start and 1.08 at the end. Sway 1.9, headless, pixman,
1280x800. Method: the two summon rows under [Reproduce](#reproduce), with 5 runs of 10 summons (50 samples) and
a 0.3 s rest between summons. One screenshot takes a median of 16 ms.

| Figure | p50 | p95 |
|---|---:|---:|
| Summon (`compass show` to first screenshot) | 197.2 ms | 219.5 ms |
| of which client spawn to engine acknowledgement | 102.6 ms | 108.3 ms |

The launcher also logs two in-process figures from the engine's `Show`: `summon_draw_ms`, taken
at the first redraw request, and `summon_painted_ms`, taken at the redraw request after that one,
so the first paint and present are inside it. Both are floors: neither is compositor presentation
or photons. `summon_painted_ms` is newer than this run.

## Summon before and after: 2026-12-29 (Compass only)

This is the re-measurement for [#657](https://github.com/tuna-os/compass/issues/657), where a
summon stopped listing scripts and shortcuts again unless they had changed
([#670](https://github.com/tuna-os/compass/pull/670)). Both runs are `perf.yaml` on a hosted runner,
under headless Sway with llvmpipe. The figures are `summon.compass` in each run's `report.json`
(artifact `upstream-compare-<commit>`), pooled over 5 cold starts of 10 summons each. Summon and
client spawn are defined in [Reproduce](#reproduce).

| | Before | After |
|---|---:|---:|
| Workflow run | 52563400292 | 52607693943 |
| Commit | `70ddeef` | `65915f0` |
| Samples | 50 | 50 |
| Summon, p50 | 197.2 ms | 180.4 ms |
| Summon, p95 | 219.5 ms | 212.7 ms |
| Summon client spawn, p50 | 102.6 ms | 98.7 ms |
| Summon client spawn, p95 | 108.3 ms | 110.0 ms |

**The difference cannot be attributed to #670 alone.** The two commits also differ by other summon
and startup changes, [#667](https://github.com/tuna-os/compass/pull/667) and
[#669](https://github.com/tuna-os/compass/pull/669), and by
[#671](https://github.com/tuna-os/compass/pull/671), which changes how the application index is
built. The summon p50 is 16.8 ms lower, about one screenshot interval (16 ms), and the p95 is
6.8 ms lower. The client spawn p95 is 1.7 ms higher.

Both reports name the same CPU model (AMD EPYC 7763, 4 vCPU), kernel, rustc, Sway and corpus. They
were separate jobs, not alternated in one session, and the load average at the start was higher in
the later one (1, 5 and 15 minutes: 3.57, 4.11, 2.52, against 3.47, 1.11, 0.44).

No separate VM-tier (GNOME) round trip was measured. This Sway figure is the accepted
re-measurement for #657.

## Cold start before and after: 2026-12-30

This is the re-measurement for [#655](https://github.com/tuna-os/compass/issues/655), where an
attached launcher started from the engine's application snapshot instead of scanning every
`.desktop` file again ([#671](https://github.com/tuna-os/compass/pull/671),
[#673](https://github.com/tuna-os/compass/pull/673)). Both runs are `perf.yaml` on a hosted runner,
under headless Sway with llvmpipe and the 738-entry corpus. **These are not GPU or GNOME figures.**
The figures are from each run's `report.json` (artifact `upstream-compare-<commit>`), 5 cold starts
of each engine. The metrics are defined in [Reproduce](#reproduce).

| | Before | After |
|---|---:|---:|
| Workflow run | 52607693943 | 52656525835 |
| Commit | `65915f0` | `492bb92` |
| CPU (4 vCPU) | AMD EPYC 7763 | Intel Xeon 6973P-C |
| Memory (`mem_kib`) | 16,367,500 | 16,366,488 |
| Load average at the start (1, 5, 15 min) | 3.57, 4.11, 2.52 | 3.11, 0.86, 0.30 |
| Load average at the end | 1.08, 2.65, 2.22 | 1.62, 0.98, 0.43 |

Both runs are x86_64 with Ubuntu 24.04.5, kernel 7.0.0-1020-azure, rustc 1.94.1, Sway 1.9 and the
same corpus SHA-256.

Medians, in ms. Upstream is Vicinae 0.29.0, the same binary in both runs, and is the control for the
difference between the two runners. The gap is the median of each run's first frame minus its engine
ready.

| | Compass before | Compass after | Vicinae before | Vicinae after |
|---|---:|---:|---:|---:|
| Engine ready | 75.0 | 42.2 | 1,042.5 | 737.1 |
| First frame | 612.7 | 361.8 | 1,071.6 | 763.0 |
| Launcher populated | 1,198.5 | 1,100.6 | 1,635.8 | 1,336.9 |
| Engine ready to first frame | 536.1 | 319.3 | 31.2 | 26.1 |

Per-run values (ms: ready / first frame / populated):

| Run | Compass before | Compass after | Vicinae before | Vicinae after |
|---|---|---|---|---|
| 1 | 64.1 / 1,677.5 / 2,034.0 | 41.6 / 4,459.6 / 4,459.6 | 1,054.6 / 1,085.8 / 1,626.8 | 1,014.8 / 1,041.6 / 1,592.6 |
| 2 | 75.0 / 612.8 / 1,205.9 | 47.9 / 365.0 / 1,106.0 | 1,064.8 / 1,097.2 / 1,659.3 | 737.1 / 763.0 / 1,317.5 |
| 3 | 76.6 / 612.7 / 1,192.0 | 42.5 / 361.8 / 1,100.6 | 1,031.9 / 1,063.2 / 1,621.7 | 694.8 / 716.7 / 1,336.9 |
| 4 | 83.1 / 603.6 / 1,182.7 | 42.2 / 358.8 / 1,099.6 | 1,042.5 / 1,071.6 / 1,646.8 | 831.4 / 858.0 / 1,412.0 |
| 5 | 69.1 / 590.1 / 1,198.5 | 39.6 / 359.6 / 1,098.9 | 1,040.5 / 1,069.9 / 1,635.8 | 733.9 / 760.0 / 1,317.7 |

**The runners differ, so the drop cannot be put down to the removed scan.**

- First frame fell by 250.9 ms (41%) for Compass and 308.6 ms (29%) for Vicinae, on a different CPU.
  Relative to Vicinae, Compass went from 0.57 to 0.47 of its time.
- Launcher populated fell by only 97.9 ms (8%) for Compass, against 298.9 ms (18%) for Vicinae.
  Relative to Vicinae, Compass went from 0.73 to 0.82. This run shows no improvement in populated
  time that the faster runner does not account for.
- The gap from engine ready to first frame is 216.8 ms lower. It is CPU time too, so part of that
  is the runner.
- The first Compass run of each job is much slower than the other four, and the later job's is slower
  still (4,459.6 ms against 1,677.5 ms). The logs do not say why.
- The commits in between also include `a0e555e` ([#672](https://github.com/tuna-os/compass/pull/672))
  and `ff0eb75` ([#674](https://github.com/tuna-os/compass/pull/674)), besides #673.

**Which path the launcher took.** None of the after run's Compass logs has a warning that the
snapshot could not be fetched or decoded. Such a failure warns at the default log level, and the
launcher's stderr goes to these logs. A successful fetch logs nothing, so this is inferred from the
missing warning; the logs do not positively record that the scan was skipped.

## Thin client: warm `ping` (Compass only)

`compass-client` answers `toggle`, `show`, `hide` and `ping` without loading the launcher
([#660](https://github.com/tuna-os/compass/issues/660)). The figure recorded in
[#664](https://github.com/tuna-os/compass/pull/664) is 50 warm `ping`s from a release
`compass-client` against a debug engine, each timed from process spawn to exit:

| Median | Max | Client binary |
|---:|---:|---:|
| 0.92 ms | 3.28 ms | 1.45 MB |

`toggle` with a window attached was not measured, and neither was the cost of the Flatpak sandbox
(`flatpak run --command=compass-client`).

## Still to measure

- **Flatpak size**, for both. `flatpak` is not available in the measurement container, and
  upstream publishes no Flatpak. The CI bundle (`flatpak-bundle` artifact) is where Compass's figure
  will come from.
- **The same run on a GPU and on GNOME** (Mutter, portals, the Shell extension). Everything above
  used llvmpipe on wlroots. The VM tier boots GNOME but does not time upstream.
- **Summon latency on a GPU and a full GNOME session**, and **upstream's** on any machine.
  Compass's is recorded on [headless Mutter without a GPU](#summon-on-headless-mutter-commit-95a2553)
  and timed on Sway with llvmpipe by every `perf.yaml` run (`report.json`, `summon`); one Sway run
  is quoted [above](#summon-on-sway-with-llvmpipe-commit-70ddeef27), and the comparison for #657
  under [Summon before and after](#summon-before-and-after-2026-12-29-compass-only).
- **Peak memory with extensions running**, for both. Neither engine ran TypeScript extensions.
- **Root search over IPC on the same index**. Unmodified upstream has no `rootQuery` endpoint;
  [HEAD-TO-HEAD.md](./HEAD-TO-HEAD.md) has the instrumented-build route.
- **An idle machine.** Every figure above was taken under a load average of 6–8 from unrelated
  builds. Rerun `just bench-compare` on a quiet machine before quoting absolute milliseconds.

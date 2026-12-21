# Cards benchmarks

How to compare Perigee Cards with plain Compose. The reference app, the workload and the thresholds
were set before any Perigee build was measured.

## Run it

```
mise run reference-build
mise run bench-size
mise run bench-cold -- reference reference
mise run bench-frames -- reference reference
```

To compare the release apps, build the Compose Cards host (`mise run cards-build`) or the
zero-Compose View host (`mise run cards-view-build`) after building the reference, then pass
`-- reference cards` or `-- view reference` to `bench-cold`, `bench-frames`, or `bench -- run`.
Both Perigee targets and `reference` implement the full benchmark suite:
APK, DEX and native library sizes, cold launches (`displayed`, `usable` with synthetic press
confirmation) and warm in-host mounts in `bench-cold`, plus scroll frames, taps, timed updates
(`edit`, `reorder`, `bulk`), palette, font, Java allocations, idle CPU and memory (empty-host
PSS, settled/post-run PSS, peak RSS and mount-cycle PSS) in `bench-frames`.
Repeating a name compares a build with itself, which shows the noise. Add `--quick` only to check the
tool. Raw samples go to `build/bench/`. A full comparison of two targets takes about 20 minutes.

For the iOS simulator comparison (Perigee UIKit vs native UIKit and SwiftUI), run:

```
mise exec -- uv run --no-project samples/bench/ios/run_bench.py
```

For headless Rust engine and virtualized `ui.List` timings (no device required), run:

```
mise run cards-assets
cargo bench -p cards-headless --bench perf_bench
```

### Targeted runs

Use `mise run bench -- list` to see every phase, alias and default count. For fast iteration on one
metric, select phases with `--only` / `--skip`, reuse an already-installed APK with `--no-install`,
override counts/durations, and preview the plan with `--dry-run`:

```
mise run bench -- frames --no-install --only edit,alloc --update-secs 10 --alloc-workloads edit cards
mise run bench -- frames --no-install --only scroll --scroll-rounds 1 --flings 10 reference cards
mise run bench -- cold --no-install --only launch --launches 3 cards
mise run bench -- run --no-install --only size,cold-mounts,palette --mounts 5 --theme-samples 6 cards
```

`run` combines phases from `size`, `cold` (`warmup`, `launch`, `cold-mounts`) and `frames`
(`scroll`, `pss`, `tap`, `edit`, `reorder`, `bulk`, `palette`, `font`, `alloc`, `idle`,
`host-mounts`) in one pass with a single install. Keep full default settings and compiled installs
(no `--no-compile`) when recording milestone comparisons.

The tool talks to `emulator-5554` only. It installs and removes only the benchmark apps. Don't build
or run anything else on the computer meanwhile.

## Fixed conditions

| | |
|---|---|
| Device | Emulator, Android 17 (API 37), `CE2A.260420.051.A2`, arm64, on an Apple M4 |
| Display | 1080 × 2400 at 420 dpi, 60 Hz, so a frame is 16.67 ms |
| Settings | Font scale 1.0, animation scale 1.0, light theme |
| Build | Release, R8 on, installed without incremental delivery, compiled with `cmd package compile -m speed -f` |
| Order | Targets alternate, and the order flips each round |

Run again on the same image. Results from another image, density or refresh rate aren't comparable.

## Workload

Both apps must do this, with the same data and equally eager.

- **Data.** `samples/data/cards.json`: 200 cards with a stable ID, a title and a body. Every fifth body
  is a string from the text corpus, so most scripts appear twice. `generate.py` rebuilds it.
- **Screen.** 16 dp padding and 8 dp gaps. A header with the selection title, `Count: n`, Add and Clear.
  Below it all 200 cards in one scroll container, not a lazy list. Pressing a card puts `Card n` in
  the header. Clear brings back `Cards`.
- **Updates every 500 ms**, where `t` counts updates from 1:

| Name | Change |
|---|---|
| `edit` (default) | Card `t × 37 mod 200 + 1` gets its original body plus ` Update t.` |
| `reorder` | The last card moves to the front, keyed by ID |
| `bulk` | Every body becomes its original plus ` Update t.` |
| `none` | Paused |

- **Palette switch.** Light to dark and back, nothing else changes.
- **Font change.** Text scale 1.0 to 1.3 and back, at the same width.
- **Scroll.** Ten flings down, ten up, while `edit` runs:
  `input swipe 540 1900 540 700 120`, then one second of rest. The way back swaps the two heights.

The apps take commands as `am start` extras. Both `samples/cards-reference/src/MainActivity.kt`
and `samples/cards/android/src/MainActivity.kt` implement launch extras `workload`, `host` and
`press` (`x`, `y`), plus `do` commands `workload:edit|reorder|bulk|none`, `time:<workload>`,
`palette`, `font`, `alloc:<workload>` and `mounts:<n>`. Perigee Cards also accepts `do` command
`dynamic`.

## Metrics

| Metric | Start | End | Samples |
|---|---|---|---|
| Cold start | `am start` | `reportFullyDrawn` after the first frame with cards | 10 |
| In-host mount | Mount call in a running, empty host | Commit of the first frame with cards | 10, first one apart |
| Tap | Touch-up time of an injected tap | Commit of the first frame with the new count | 1,000 |
| Update, palette, font | State change | Commit of the first frame that shows it | 110 each, 20, 20 |
| Frames | Intended vsync | `FrameCompleted`, and how far it passed `FrameDeadline` | about 1,280 in each of 3 scrolls |
| Allocation | 40 updates, 100 ms apart | Java bytes per update | 1 |
| Idle CPU | Updates paused, 10 s rest | User and system time over 60 s, in 10 ms ticks | 1 |
| Memory | Settled, after the run, after each 20 mounts | PSS. Peak RSS is sampled between phases | 1 to 3 |

- **Ends are draw-only proxies.** The frame was handed to the system then. It reaches the screen later.
- The reference cold run first checks that a press at the usable marker really counts.
- Allocation covers the Java heap only. Task 16 counts Rust and Luau separately.
- A missed frame finished after its deadline. Don't add percentiles of separate stages together.

## Thresholds

Frozen as listed in [Cards performance targets](superpowers/plans/2026-12-18-m1-cards.md#cards-performance-targets).
Crossing one starts an investigation. It isn't a failure by itself.

## Reference results, 20 December 2026

A and B are the same APK, measured in turn. The difference is noise.

| | A | B |
|---|---|---|
| Cold start, median (range) | 181.5 ms (172 to 230) | 188.5 ms (132 to 278) |
| First in-host mount | 45.5 ms | 42.9 ms |
| Later in-host mounts, median (range) | 41.5 ms (25 to 48) | 43.6 ms (28 to 54) |
| Tap, median / p95 / p99 | 25.6 / 32.7 / 36.6 ms | 11.9 / 26.0 / 31.3 ms |
| `edit`, median / p95 | 17.3 / 24.0 ms | 17.5 / 25.5 ms |
| `reorder`, median / p95 | 19.2 / 29.2 ms | 17.7 / 26.8 ms |
| `bulk`, median / p95 | 39.6 / 48.2 ms | 36.3 / 48.7 ms |
| Palette, median (range) | 18.4 ms (11 to 28) | 17.4 ms (11 to 30) |
| Font, median (range) | 33.7 ms (25 to 37) | 31.3 ms (23 to 44) |
| Scroll frame, p95 of three runs | 19.8, 20.1, 20.1 ms | 19.9, 20.0, 20.1 ms |
| Missed deadlines, three runs | 0.9, 1.3, 1.1% | 2.7, 2.6, 3.2% |
| Overrun, p95 | 0 ms | 0 ms |
| Java bytes per `edit` / `reorder` / `bulk` | 13 KB / 57 KB / 1.36 MB | the same |
| Idle CPU over 60 s | 10 ms | 20 ms |
| PSS settled / after the run | 39.1 / 54.0 MiB | 39.1 / 56.9 MiB |
| Sampled peak RSS | 175.1 MiB | 178.5 MiB |
| PSS of the empty host | 20.3 MiB | 20.4 MiB |
| PSS after 20, 40 and 60 mounts | 45.8, 38.9, 43.0 MiB | 48.8, 45.2, 46.2 MiB |

Size: APK 1,535,046 bytes, estimated download 750,563 bytes, DEX 1,377,184 bytes. The only native
library is AndroidX's `libandroidx.graphics.path.so` with 10,096 bytes.

## What the noise means for task 16

- **Missed deadlines can't be judged from one pair of runs.** A and B differ by 1.7 points, and the
  threshold is one. Within one launch order the runs agree, so repeat with fresh launches and compare
  the spread.
- **Ignore the median tap time.** It moved by 14 ms between identical builds, because it depends on
  where the taps fall within a frame. p95 moved by 7 ms, inside the one-frame threshold.
- The Compose app itself ran slower in the later [Cards comparison](milestones/m1-cards.md#release-comparison):
  scroll p95 49 ms instead of 20 ms. Compare only targets measured in the same run.
- Cold start medians differ by 7 ms but single launches vary by up to 146 ms. A delta near the
  100 ms threshold needs more than ten launches.
- Memory after mounting varies by about 10 MiB but doesn't grow with more mounts.
- `bulk` takes more than two frames even in plain Compose.

Not measured yet: 120 Hz, physical hardware, real present times, Perfetto traces and Baseline
Profiles.

## Android View vs plain Compose, 21 December 2026

Matched 200-card release builds (`R8`, `cmd package compile -m speed -f`) on `emulator-5554`
(Android 17, API 37, 1080 × 2400 at 420 dpi, 60 Hz, Apple M4). All emulator timings remain
provisional. Launch and warm-mount numbers come from a quiet-host run (load average 2.3);
update, theme, scroll, allocation, and PSS numbers come from the paired `run` pass.

| Metric | Perigee View (`view`) | Plain Compose (`reference`) |
|---|---:|---:|
| APK / est. download | 4.32 MiB / 1.87 MiB | 1.46 MiB / 733 KiB |
| `classes.dex` | 510.7 KiB | 1.31 MiB |
| Cold `displayed`, median (n=5) | 196.0 ms | 298.0 ms |
| Cold `usable`, median (n=5) | 280.0 ms | 299.0 ms |
| Warm in-host mount, median (n=5) | 49.5 ms | 50.9 ms |
| `edit`, median / p95 (n=30) | 20.4 / 51.1 ms | 19.6 / 47.4 ms |
| `reorder`, median / p95 (n=30) | 21.8 / 46.9 ms | 21.4 / 43.2 ms |
| `bulk` (200 cards), median / p95 (n=29–30) | 34.2 / 62.8 ms | 44.4 / 69.6 ms |
| Palette switch, median / p95 (n=10) | 19.3 / 28.4 ms | 33.3 / 54.9 ms |
| Font scale 1.0 ↔ 1.3, median / p95 (n=10) | 38.1 / 52.9 ms | 47.4 / 64.9 ms |
| Scroll round 2 missed deadlines | 13.9% | 14.4% |
| Java alloc per `edit` / `reorder` / `bulk` | 11.2 KiB / 29.6 KiB / 1.16 MiB | 12.8 KiB / 54.4 KiB / 1.30 MiB |
| Settled / post-run PSS | 37.5 / 50.5 MiB | 36.0 / 38.3 MiB |
| Sampled peak RSS | 174.7 MiB | 167.2 MiB |

## iOS simulator: Perigee, UIKit and SwiftUI, 21 December 2026

Matched 200-card Release builds on iPhone 18 Pro simulator (iOS 27.3, 402 × 874 pt at 60 Hz,
Apple M4, Xcode 27.3, 3 cold runs each in rotating order, host load 4.4). Median with range in
parentheses. See `samples/bench/ios/README.md` for simulator limits.

| Metric | Perigee (`PerigeeUIKit`) | Native UIKit | Native SwiftUI |
|---|---|---|---|
| Start to 200 cards committed, ms | 335.3 (300.2–348.6) | 387.1 (369.3–429.2) | 386.5 (378.1–399.4) |
| Start to first Add shown, ms | 336.6 (301.1–349.8) | 387.5 (369.7–429.7) | 396.7 (388.4–409.3) |
| Add press to new count committed, ms | 1.2 (1.0–1.2) | 0.5 (0.4–0.5) | 10.2 (10.0–10.3) |
| Scroll with edits: hitch time, ms/s | 0.0 (0.0–0.0) | 0.0 (0.0–0.0) | 3.3 (0.0–6.7) |
| Scroll with edits: worst frame, ms | 16.7 (16.7–16.7) | 16.7 (16.7–16.7) | 33.3 (16.7–33.3) |
| Update burst: hitch time, ms/s | 3.7 (0.0–3.7) | 186.0 (166.9–243.5) | 60.9 (56.1–61.4) |
| `edit` to commit, ms (p95) | 1.7 (p95 4.1) | 2.7 (p95 4.9) | 8.5 (p95 12.8) |
| `reorder` to commit, ms (p95) | 3.5 (p95 4.7) | 71.5 (p95 74.6) | 13.8 (p95 15.2) |
| `bulk` to commit, ms (p95) | 20.5 (p95 31.4) | 72.3 (p95 84.1) | 61.2 (p95 63.7) |
| `edit` while scrolling to commit, ms (p95) | 2.8 (p95 6.8) | 2.9 (p95 5.4) | 9.6 (p95 14.8) |
| Footprint: settled / peak / after run, MiB | 71.9 / 71.9 / 32.2 | 77.1 / 123.1 / 81.9 | 69.5 / 116.2 / 77.3 |

## Headless Rust engine & virtualized `ui.List`, 21 December 2026

Release `cargo bench -p cards-headless --bench perf_bench` on Apple M4 (`b504cd2b`), measuring
the full engine turn (Luau execution, reactive flush, Taffy layout, and binary batch encoding)
with a deterministic fake text measurer.

| Benchmark | Median | p95 | Min | Notes |
|---|---:|---:|---:|---|
| `load_bundle` | 12.9 µs | 18.4 µs | 12.8 µs | Verify + load Cards bundle |
| `mount_200_warm` | 4.03 ms | 4.35 ms | 3.88 ms | 200 eager cards, full mount + layout |
| `teardown_200` | 355.3 µs | 438.0 µs | 303.8 µs | Dispose 200-card mount |
| `mount_1000_warm` | 20.91 ms | 30.69 ms | 18.27 ms | 1,000 eager cards |
| `tap_add` | 36.1 µs | 40.1 µs | 34.3 µs | Button press → signal → `SetText` |
| `edit_1_card` | 45.8 µs | 90.5 µs | 40.4 µs | Single card body update in 200-card tree |
| `reorder_200` | 166.0 µs | 195.1 µs | 151.1 µs | Move last card to front (`Op::ShiftChildren`) |
| `bulk_200` | 1.15 ms | 1.38 ms | 1.07 ms | Update all 200 card bodies |
| `font_scale_200` | 881.0 µs | 1.02 ms | 849.4 µs | Full 200-card font-scale reflow |
| `vlist_mount_1000` | 877.8 µs | 919.0 µs | 814.3 µs | Virtualized `ui.List`, 1,000 items |
| `vlist_mount_10000` | 3.44 ms | 3.78 ms | 3.36 ms | Virtualized `ui.List`, 10,000 items (34 live nodes) |
| `vlist_scroll_noop` | 15.2 µs | 22.5 µs | 13.8 µs | Same-window viewport event |
| `vlist_scroll_step` | 111.3 µs | 130.1 µs | 100.1 µs | Advance window by 1 row in 10,000-item list |
| `vlist_edit_1k` | 205.9 µs | 227.4 µs | 185.3 µs | Edit visible item in 1,000-item `ui.List` |

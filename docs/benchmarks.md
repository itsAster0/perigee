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

To compare the two release apps, run `mise run cards-build` after building the reference.
Pass `-- reference cards` to each benchmark. Both targets implement the full benchmark suite:
APK, DEX and native library sizes, cold launches (`displayed`, `usable` with synthetic press
confirmation) and warm in-host mounts in `bench-cold`, plus scroll frames, taps, timed updates
(`edit`, `reorder`, `bulk`), palette, font, Java allocations, idle CPU and memory (empty-host
PSS, settled/post-run PSS, peak RSS and mount-cycle PSS) in `bench-frames`.
Repeating a name compares a build with itself, which shows the noise. Add `--quick` only to check the
tool. Raw samples go to `build/bench/`. A full comparison of two targets takes about 20 minutes.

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

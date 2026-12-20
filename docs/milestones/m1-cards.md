# Cards gate, 20 December 2026

**Task 16 remains partially verified.** Keep the interpreter and
current release profile. All 49 automated checks and matched Cards vs. reference release probes
passed on the API 37 emulator. Physical hardware timings, API 28–34 emulator profiles (not
installed locally), manual spoken TalkBack audio review and Perfetto/codegen comparisons remain
deferred. The quick probes did not calibrate repair deadlines or rolling caps from release traces.

## Android checks

Launch `dev.perigee.cards.checks/.DiagnosticsActivity` on `emulator-5554` and read
`PERIGEE_CHECK` in logcat. All **49 checks passed** on API 37 (0 failed).

- All 8,667 layouts matched across 420 and 560 dpi contexts, six font scales
  from 1 to 2, and RTL at both endpoints. All 2,889 wrap points changed
  line ends one pixel below the boundary. Each test includes both adjacent widths.
- During a two-second main thread stall the engine sent two messages (309 bytes) and
  reached newest state in 1 ms after unblocking. Native scrolling moved 767 px during
  a 1,251 ms turn (109 measurements). A busy loop returned control after 264 ms.
  Thirty updates with slow acknowledgements merged to 13 messages with 0 resyncs.
- Lost deltas repaired in 57 ms and rotation during repair recovered. A corrupt snapshot
  reported truncation (`9 entries promised`). Missing repairs ended in a deadline after
  5,053 ms (`Started`, `FirstFrameApplied`, `Failed`).
- Two palette changes sent 94 bytes to the renderer with 0 operations and 0 text
  queries. Colour changed and selection, scroll and focus survived. Combined font and
  palette switches, theme storms with stalls/rotation and fixed-width rewrap all passed.
- Semantics order, keyboard focus, WCAG 2.1 contrast ratios (light: 16.23:1 text/surface,
  6.44:1 button/primary, 13.94:1 text/card; dark: 14.35:1, 7.71:1, 11.08:1), accessible
  button hit targets with non-colour selection cues, recovery focus after panel failure
  and API 31+ dynamic colour + `reduced_motion` environment updates all passed.
- Manual spoken TalkBack audio verification and earlier API 28–34 profiles (only API 37
  AVD is installed locally) remain deferred.

## Release comparison

Follow [the benchmark procedure](../benchmarks.md) with `reference cards` and `reference view`.
API 37 arm64, 1080 × 2400, 420 dpi, font scale 1, 60 Hz.

### Post-delta quick probes (`perigee-view` and `perigee-compose` vs native Compose)

`Feed.update()` and `samples/cards/lua/feed.luau` now send incremental `edit` and `reorder`
deltas instead of re-encoding all 200 cards on every update. Quick-mode runs (`n=3` launches,
`n=4` later mounts, 1 scroll round, `n=8` update samples, `n=4` theme samples; host load 2.2–4.5
on 10 cores) after the delta change:

| Measure | Native Compose (ref) | `perigee-view` | `perigee-compose` |
|---|---:|---:|---:|
| First display median (n=3) | 275 ms | 169 ms | 221 ms |
| Usable median (n=3) | 276 ms | 285 ms | 371 ms |
| First / later in-host mount | 67.4 / 42.0 ms | 117.1 / 63.7 ms | 112.8 / 99.2 ms |
| Scroll p50 / p95 / p99 | 26.1 / 46.9 / 56.7 ms | 23.6 / 37.4 / 58.1 ms | 26.9 / 50.1 / 64.8 ms |
| Scroll missed deadlines | 10.7% | 13.2% | 10.7% |
| Tap median / p95 | 32.2 / 63.2 ms | 36.1 / 47.3 ms | 30.0 / 56.0 ms |
| `edit` median / p95 | 21.4 / 28.1 ms | 23.9 / 26.8 ms | 30.9 / 36.7 ms |
| `reorder` median / p95 | 23.9 / 40.6 ms | 20.8 / 34.1 ms | 53.3 / 72.2 ms |
| `bulk` median / p95 | 54.0 / 62.9 ms | 50.9 / 67.2 ms | 56.7 / 79.1 ms |
| `palette` / `font` median (n=4) | 38.1 / 52.0 ms | 31.0 / 47.9 ms | 30.8 / 49.0 ms |
| Java alloc per `edit` / `reorder` / `bulk` | 12.8 KB / 55.2 KB / 1.30 MB | 17.6 KB / 308.3 KB / 1.27 MB | 20.0 KB / 283.1 KB / 1.76 MB |
| Idle CPU (5 s) | 0 ms | 10 ms | 0 ms |
| PSS empty host / settled / after run | 19.0 / 35.9 / 41.3 MiB | 12.4 / 38.3 / 49.8 MiB | 23.2 / 47.2 / 55.8 MiB |
| Sampled peak RSS | 166.0 MiB | 170.6 MiB | 182.6 MiB |
| APK bytes | 1,535,046 | 4,502,997 | 6,716,631 |
| Estimated download bytes | 750,558 | 1,832,895 | 2,933,816 |
| DEX bytes | 1,377,184 | 264,976 | 2,288,432 |

Note: the `perigee-compose` column comes from the matched `cards view` run (`view` scored 281 ms
usable, 60.5 ms later mount, 37.3 MiB settled PSS, 18.4 KB `edit` alloc); the `reference` and
`perigee-view` columns come from the matched `reference view` run.

Against the [review thresholds](../superpowers/plans/2026-12-18-m1-cards.md#cards-performance-targets):

- **Within on `perigee-view`:** usable launch (+9 ms, limit +100), later mounts (+21.7 ms,
  limit +50), settled PSS (+2.4 MiB, limit +16), tap p95, `edit` allocation (17.6 KB vs 12.8 KB),
  peak RSS and download (+1.03 MiB).
- **Improved on `perigee-compose`:** `edit` allocation dropped from 892 KB to 20.0 KB, settled PSS
  dropped from 57.4 MiB to 47.2–48.6 MiB (+11–13 MiB, within +16 MiB), and in the `n=5`
  `reference cards` run usable launch was 250 vs 179 ms (+71 ms) and later mounts were 91.4 vs
  60.9 ms (+30.5 ms).
- **Still provisional:** quick-mode sample sizes (`n=3`/`n=4`) and 1-round emulator scroll misses
  (10–16% on both native and Perigee). Repeat a full-sample run on an idle host and see
  [docs/BACKLOG.md](../BACKLOG.md) for deferred hardware, Perfetto, and older-API checks.

The stripped arm64 `libperigee_bridge.so` is 4,193,984 bytes. Earlier Cards timings for launch,
mounts, palette and font could include one extra frame before the renderer noted a draw; that
probe timing bug is fixed here.

## Headless lifetime checks

After ten warmups, 100 edit, detach, rotate, reattach and dispose cycles returned
the engine test double's queue, wire, heap and context charges to zero each time.
Across another 110 failed panel replacements in Luau, the tree kept three nodes
and the sibling button advanced on every turn.

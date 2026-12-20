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

Follow [the benchmark procedure](../benchmarks.md) with `reference cards`.
API 37 arm64, 1080 × 2400, 420 dpi, font scale 1, 60 Hz. Full run after the stabilization fixes.
**Timings are provisional:** other builds and tests ran on the computer during part of the scroll to
memory run. Launches, mounts and sizes were measured before that. Repeat on an idle computer.

| Measure | Compose | Cards |
|---|---:|---:|
| First display median (n=10) | 235.5 ms | 233.5 ms |
| Usable median (n=10) | 237.5 ms | 367.0 ms |
| First in-host mount / later median (n=10) | 90.5 / 50.2 ms | 128.5 / 130.0 ms |
| Scroll p50 / p95 / p99 | 24.9 / 49.4 / 61.6 ms | 25.3 / 48.3 / 61.6 ms |
| Scroll missed deadlines, pooled | 11.9% | 12.1% |
| Tap median / p95 | 28.7 / 44.6 ms | 33.0 / 52.4 ms |
| `edit` median / p95 | 17.8 / 43.4 ms | 32.5 / 48.9 ms |
| `reorder` median / p95 | 19.1 / 51.1 ms | 62.8 / 95.6 ms |
| `bulk` median / p95 | 42.0 / 61.6 ms | 68.7 / 93.1 ms |
| `palette` / `font` median (n=20) | 28.6 / 52.3 ms | 48.1 / 68.7 ms |
| Java alloc per `edit` / `reorder` / `bulk` | 13 KB / 57 KB / 1.36 MB | 892 KB / 1.20 MB / 3.78 MB |
| Idle CPU over 60 s | 20 ms | 20 ms |
| PSS empty host / settled / after run | 19.1 / 36.0 / 54.2 MiB | 23.3 / 57.4 / 69.1 MiB |
| PSS after 20, 40 and 60 mounts | 42.7, 36.4, 37.5 MiB | 42.7, 48.9, 49.0 MiB |
| Sampled peak RSS | 177.2 MiB | 191.9 MiB |
| APK bytes | 1,535,046 | 6,356,183 |
| Estimated download bytes | 750,558 | 2,771,681 |
| DEX bytes | 1,377,184 | 2,266,540 |

Against the [review thresholds](../superpowers/plans/2026-12-18-m1-cards.md#cards-performance-targets):

- **Over, to investigate:** later mounts (+79.8 ms, limit +50) and settled PSS (+21.4 MiB, limit +16).
- **Borderline:** usable launch. This run gave +129.5 ms. An earlier full run the same day gave
  +93.5 ms. The limit is +100.
- **Inconclusive:** scrolling. Cards matches Compose, but both have an overrun p95 of 3 to 5 ms and
  miss about 12% of deadlines. The first reference run missed 1 to 3%, so conditions were worse.
- **Within:** tap p95, idle CPU, peak RSS and download (+1.93 MiB).
- **Not measured:** engine work and native apply for one edited row.

The stripped arm64 `libperigee_bridge.so` is 3,865,208 bytes, 240 KB more than before M2
stabilization. DEX grew by 692 KB. `Session.update()` still encodes the full 200-card feed on every
edit, which allocates 892 KB of Java memory. Sending only the change is the next optimization.

Earlier Cards timings for launch, mounts, palette and font could include one extra frame. The probe
could check a frame before the renderer had noted it as drawn. That is fixed here.

Deferred: physical hardware, Perfetto traces, codegen vs. interpreter, keyed vs. broad selectors,
split download breakdown and cache/GC tuning.

## Headless lifetime checks

After ten warmups, 100 edit, detach, rotate, reattach and dispose cycles returned
the engine test double's queue, wire, heap and context charges to zero each time.
Across another 110 failed panel replacements in Luau, the tree kept three nodes
and the sibling button advanced on every turn.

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
API 37 arm64, 1080 × 2400, 420 dpi, font scale 1, 60 Hz (`--quick` matched run on busy host;
timings are provisional).

| Measure | Compose | Cards |
|---|---:|---:|
| First display median (`--quick`, n=2) | 219.5 ms | 210.5 ms |
| Fully drawn + synthetic press usable median | 220.0 ms | 370.0 ms |
| First in-host mount / later median (n=3) | 39.3 / 54.3 ms | 174.8 / 123.7 ms |
| Scroll p50 / p95 / p99 | 25.3 / 47.2 / 57.9 ms | 25.9 / 48.3 / 58.1 ms |
| Scroll missed deadlines | 11.6% | 10.6% |
| Tap median (n=99, 1 overtaken) | 27.1 ms | 33.1 ms |
| `update-edit` / `reorder` / `bulk` median | 20.6 / 21.7 / 46.8 ms | 28.8 / 61.6 / 62.1 ms |
| `palette` / `font` median (n=4) | 20.0 / 46.9 ms | 58.4 / 104.0 ms |
| Java alloc per `none` / `edit` / `reorder` / `bulk` | 0 / 13 KB / 56 KB / 1.36 MB | 0 / 895 KB / 1.20 MB / 3.78 MB |
| Idle CPU over 10 s | 0 ms | 0 ms |
| PSS empty host / settled / after run | 18.9 / 35.9 / 48.6 MiB | 19.9 / 52.2 / 63.3 MiB |
| PSS after 20 mounts / sampled peak RSS | 35.3 / 169.1 MiB | 44.6 / 181.8 MiB |
| APK bytes | 1,535,046 | 5,377,239 |
| Estimated download bytes | 750,558 | 2,322,677 |
| DEX bytes | 1,377,184 | 1,574,088 |

Cards includes a stripped 3,625,448-byte arm64 `libperigee_bridge.so` and a 4,069-byte pack.
Empty-host PSS overhead is +1.0 MiB and 20 warm mounts settled at 44.6 MiB without growth.
`Session.update()` currently re-encodes the full 200-card feed map on every edit, which accounts
for the 895 KB Java allocation per edit and is a straightforward M2 delta-input optimization.
Both apps confirm a synthetic press at the usable marker. Repeat on physical hardware before
drawing performance conclusions.

Deferred to hardware / M2 optimization passes: full 10-launch / 1,000-tap hardware runs,
Perfetto traces, codegen vs. interpreter comparison, keyed vs. broad selector micro-benchmarks,
split download breakdown and cache/GC tuning.

## Headless lifetime checks

After ten warmups, 100 edit, detach, rotate, reattach and dispose cycles returned
the engine test double's queue, wire, heap and context charges to zero each time.
Across another 110 failed panel replacements in Luau, the tree kept three nodes
and the sibling button advanced on every turn.

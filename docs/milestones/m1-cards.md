# Cards gate, 20 December 2026

**Decision deferred.** Keep the interpreter and current release profile. The emulator
supports the rendering path. Accessibility and resource budgets remain open.

## Android checks

Launch `dev.perigee.cards.checks/.DiagnosticsActivity` on emulator-5554 and read
`PERIGEE_CHECK` in logcat. All 46 checks passed on API 37.

- All 8,667 layouts matched across 420 and 560 dpi contexts, six font scales
  from 1 to 2, and RTL at both endpoints. All 2,889 wrap points changed
  line ends one pixel below the boundary. Each test includes both adjacent widths.
- During a two-second main thread stall the engine sent two messages (309 bytes).
  Native scrolling moved 767 px during a 711 ms turn. A busy loop returned
  control after 261 ms. Thirty updates with slow acknowledgements took 13 messages.
- Lost deltas and rotation during repair recovered. A corrupt snapshot reported
  truncation. Missing repairs ended in a deadline after 5,037 ms.
  Release deadline calibration and rolling limits still need traces.
- Two palette changes sent 94 bytes to the renderer without new operations or text
  queries. Colour changed and selection, scroll and focus survived. Internal layout
  counts, literal controls and native work still need measurement.
- Semantics order and keyboard checks passed. TalkBack reached the heading and Tab
  reached Add. Injected swipes bypassed gesture handling. Verify speech, duplicate
  announcements, stale data and recovery focus manually. Contrast, reduced motion
  and earlier API profiles remain open.

## Release comparison

Follow [the benchmark procedure](../benchmarks.md) with reference and cards.
API 37 arm64, 1080 × 2400, 420 dpi, font scale 1, 60 Hz. Timings are provisional.

| Measure | Compose | Cards |
|---|---:|---:|
| First display median, 10 launches | 153 ms | 112 ms |
| Fully drawn median (range) | 153 (145–260) ms | 203 (191–212) ms |
| Scroll p50, all three runs | 17.2 ms | 17.2 ms |
| Scroll p95, ms | 20.8 / 19.9 / 19.9 | 20.7 / 19.9 / 20.0 |
| Scroll p99, ms | 24.0 / 20.7 / 20.7 | 23.0 / 20.7 / 20.7 |
| Missed deadlines, % | 3.69 / 0.85 / 1.16 | 3.31 / 1.24 / 1.40 |
| APK bytes | 1,535,046 | 4,844,750 |
| Estimated download bytes | 750,563 | 2,137,471 |
| DEX bytes | 1,377,184 | 1,562,908 |

Cards includes a 3,108,096-byte arm64 libcards.so and a 4,069-byte pack.
Cards reports fully drawn after presenting Add. Only the reference confirms a
synthetic press at that marker. Both first scrolls missed more deadlines than
later runs. Repeat on hardware before drawing performance conclusions.

Still pending are the empty host, warm mounts, input and update traces, keyed
versus broad selection, provider and dispatch costs, release and codegen variants,
split downloads, idle cost, allocation and retention cycles, cache and GC tuning,
and bridge and queue accounting. No hardware or distribution claims.

## Headless lifetime checks

After ten warmups, 100 edit, detach, rotate, reattach and dispose cycles returned
the engine test double's queue, wire, heap and context charges to zero each time.
Across another 110 failed panel replacements in Luau, the tree kept three nodes
and the sibling button advanced on every turn. Native memory sampling remains open.

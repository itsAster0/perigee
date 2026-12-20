# iOS Simulator Native Reference Benchmark

Matched native **UIKit** (`dev.perigee.bench.ios.uikit`) and **SwiftUI** (`dev.perigee.bench.ios.swiftui`)
implementations of the 200-card Cards screen using `samples/data/cards.json`.

## Run

Boot an iOS Simulator first (this script never boots, shuts down, or alters simulator settings), then run:

```sh
mise exec -- uv run --no-project samples/bench/ios/run_bench.py
```

Options:
- `--rounds N`: alternating cold rounds per target (default `5`, preceded by 1 unmeasured post-install warmup launch per target).
- `--scroll-secs S`: duration of the scroll + 500 ms `edit` phase (default `5.0`).
- `--skip-build`: reuse existing Release builds in `build/bench-ios/DerivedData`.
- `--no-warmup`: skip the unmeasured post-install warmup launch.
- `--keep-installed`: leave the two `dev.perigee.bench.ios.*` apps installed after the run.

Build artifacts (`DerivedData`), raw JSON samples (`results.json`), and the Markdown summary
(`report.md`) are written to `build/bench-ios/` (ignored by git).

## Matched Workload

- **Screen:** 16 pt outer padding, 8 pt gaps, header (`Cards` / `Card n`, `Count: n`, `Add`, `Clear` with
  >= 44 pt targets), and all 200 cards from `samples/data/cards.json` materialized eagerly in one
  scroll container (`UIStackView` in `UIScrollView` vs `VStack` in `ScrollView`).
- **Launch & first usable viewport:** `p_starttime` (`sysctl KERN_PROC_PID`) to first committed frame
  with all 200 cards laid out (`firstFrameMs`), and to verified interactive `Add` (`Count: 0 -> 1`)
  rendered on screen (`usableViewportMs`), plus `preMainMs` and wall-clock `simctl launch` time.
- **Hitch time:** `CADisplayLink` frame-interval overruns (`dt > 1.25 * expected`) summarized as
  Apple's hitch time ratio (`ms/s`) across:
  1. 6 deterministic down/up scroll sweeps over 5 s with `edit` every 500 ms.
  2. Timed update burst: 10 `edit`, 10 `reorder` (last card to front), and 5 `bulk` (all 200 bodies).
- **Memory footprint:** Mach `task_vm_info` (`phys_footprint` settled, sampled peak, post-run, and
  kernel `resident_size_peak`).

## Simulator Limitations

- Runs host macOS Apple Silicon code rather than iPhone device binaries, real Jetsam ceilings, or mobile thermal/DVFS throttling.
- Compositing runs on the Mac GPU at the simulated refresh rate (typically 60 Hz), not a 120 Hz ProMotion display; `CADisplayLink` measures commit cadence rather than glass-to-glass present time.
- Cold-launch numbers omit physical iOS code-signing, NAND cold page-in, and device dyld shared-cache behavior.
- Simulator `phys_footprint` and `resident_size_peak` are not directly comparable to physical iPhone memory budgets or Android emulator PSS.

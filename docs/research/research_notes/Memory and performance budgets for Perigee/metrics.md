# Perigee performance benchmarks

## Which metrics can we trust?

### Takeaway
Use the existing emulator and simulator for reproducible functional tests, tracing, deterministic counts and relative warnings. Defer end-user hardware claims. No physical device access or new dependency is implied.

### Cited Findings
- The reference already specifies eager 200-card rendering, mixed scripts, a 500 ms update cadence, ten cold launches, three scrolls and matched builds. Task 16 compares the reference, empty engine, and full Cards. The [plan](../../../superpowers/plans/2026-12-18-m1-cards.md) and [project rules](../../../../AGENTS.md) limit testing to virtual devices.
- Android explicitly warns emulator improvements can reverse on real devices. Method tracing can distort measurements. [Benchmark instrumentation](https://developer.android.com/topic/performance/benchmarking/macrobenchmark-instrumentation-args)
- Time to initial display can include a placeholder. Report fully drawn when meaningful content is usable. Calling too early collapses both metrics. [App startup](https://developer.android.com/topic/performance/issues/launch-time)
- On Android 12+, positive frame overrun means a missed deadline. CPU duration covers UI and RenderThread work, which omits Perigee's separate engine. [Android metric definitions](https://developer.android.com/topic/performance/benchmarking/macrobenchmark-metrics)
- The app timeline ends when GPU work and posting are both complete. SurfaceFlinger timeline includes display presentation. Tokens link layers to display frames. Delayed presentation can occur even if the app finishes on time. [FrameTimeline](https://perfetto.dev/docs/data-sources/frametimeline)
- Apple recommends discrete synchronous main-thread work below 100 ms, continuous work below one refresh interval, and discusses an approximately 5 ms main-thread target. These refer to work on the main thread. [Improving app responsiveness](https://developer.apple.com/documentation/xcode/improving-app-responsiveness)
- Apple suggests investigating 5–10 milliseconds of hitch per second. XCTest can measure launch to responsiveness, and Simulator can exercise pressure warnings. [WWDC](https://developer.apple.com/videos/play/wwdc2020/10077/) [XCTest launch](https://developer.apple.com/documentation/xctest/xctapplicationlaunchmetric) [Xcode](https://developer.apple.com/xcode)

### Inferences
- Use existing tooling and platform definitions, without adding AndroidX to the Kotlin Toolchain project. Track cold process TTID and TTFD separately from already running host → mounted usable Cards. Mark usable when the populated viewport and working button are ready, validate with an automated press. Include VM bootstrap, pack load, layout, bridge, native apply, draw, presentation. An OS cold process may have warm disk caches.
- Tag action, revision, draw frame and display token. Start local tap latency at the triggering up event timestamp, record native press feedback separately. Follow first presented frame containing that revision, handling dropped frames. Use one aligned monotonic trace timebase. If no reliable linkage, label input-to-draw as proxy and defer presentation. Count lost inputs, do not discard unobserved outcomes. Android API 28 lacks FrameTimeline. Keep fallback timings separate.
- At M4 compare native SwiftUI and Perigee in the same scenario, track pre/post first frame via XCTest plus signposts for usable content, and target <5 ms/s animation hitch time on representative hardware eventually. Simulator is useful to locate hotspots and exercise state changes.

### Gaps
- No benchmark data exists for Perigee. Hardware performance, battery, thermal stability and OS kill thresholds cannot be certified here.

## How should we set budgets before measuring Perigee?

### Takeaway
Use numerical engineering targets relative to the actual native implementation plus absolute quality goals. The following are starting hypotheses, not vendor limits or measured values.

### Cited Findings
- APK Analyzer distinguishes estimated download size, file sizes and package composition, including DEX, resources and shared libraries. [APK Analyzer](https://developer.android.com/studio/debug/apk-analyzer)
- The [plan](../../../superpowers/plans/2026-12-18-m1-cards.md) requires predefined thresholds and a palette gate with unrelated updates paused. The [Android benchmark metrics](https://developer.android.com/topic/performance/benchmarking/macrobenchmark-metrics) provide frame percentile definitions.

### Inferences
- Suggested review triggers for M0 Task 4 and M1 Task 16, chosen for engineering usefulness. Use p50 cold TTFD overhead ≤100 ms, about six 60 Hz frames spent once on initialization. Warm host mount p50 overhead ≤50 ms. Report TTID and worst trials separately. Flag local tap p95 >100 ms total OR >one extra display interval over native p95. The end-to-end cap is our choice. At 60/90/120 Hz one interval is 16.67/11.11/8.33 ms, so never bake in 16 ms. Target p95 frame overrun ≤0 and positive-overrun share ≤native +1 percentage point for scrolling, review p99 and worst traces. A bad control flags shared issues. Trace engine turn, queue wait and native apply independently. Start investigation at p95 native apply >2 ms or engine work >4 ms for a one-row change, giving the rest of the pipeline room on a 120 Hz display. Avoid summing percentiles or adding CPU times for overlapping threads. Separate bulk work from interactive budget.
- Idle after controlled quiescence, no periodic updates or animations. Require zero unsolicited engine turns, polls, bridge batches and engine-triggered frames over 60 s. Flag an incremental process CPU cost >60 ms over that minute (0.1% of one core). Measure 2 Hz workload separately. No emulator battery claim.
- Flag >3 MiB estimated extra download for an arm64 release vs plain Compose, a provisional product cost ceiling. Report stripped .so, DEX, bundled pack, APK and estimated download individually. Align ABI, LTO, stripping, minification, compression, dependencies, signing and assets. Compare interpreter first, then incremental codegen. Ship codegen only if its speedup exceeds noise on the user-facing bottleneck without breaking memory or startup budgets.
- Pre-register same host resources, OS image, ABI, display mode, font scale, compilation/profile state, warmups, scroll trajectory and fixture hash. Compare A/A native first to estimate run dispersion. Freeze thresholds before engine data. Alternate order AB/BA with equal warmups. Use current 10 starts and 3 scrolls as a smoke test, publish medians and ranges. For tail estimates accumulate ≥1000 taps and thousands of frames across repeated independent journeys per variant, annotate counts. Preserve whole runs as resampling units for paired uncertainty intervals. Flag inconclusive when uncertainty crosses threshold, repeat a fresh block, avoid asserting a stable p99 from ten launches. Compare release paths with profiling off, then run separate diagnostic traces with targeted allocation instrumentation. Keep failed runs and explanations. Compare equivalent data, update cadence, hit tests, fonts, scrolling, edits, reorders and replacement. Never mix rollover GC, codegen, broad selectors and virtualization into one unexplained speedup.
- Hard-gate deterministic invariants including correct visuals, known bounded queues, no leaks of tracked resources, and exact zero palette engine work. Apply timing as regression warnings until stable hardware evidence is available. Future work on any physical device requires changing project policy.

### Gaps
- No universal source establishes acceptable Perigee overhead for CPU, download, mount or tap. Select these before testing based on product priorities. No emulator result is a production device SLA.

# Bound memory and measure usable frames

**Give Rust responsibility for admitting work across all Perigee contexts in a host. Give each context its own Luau heap limit.** Reserve space for work before accepting it, then release the reservation when the last owner actually finishes. Start with 12 MiB per UI VM and 8 MiB per headless VM, automatic incremental collection and a bounded text cache. A local test showed why the host matters. A 16 MiB Rust buffer added zero bytes to the VM counter, and a script returned success after hitting its heap limit. Enforce ownership, cleanup and bounded queues from the first prototype. Treat process memory, startup and frame targets as provisional comparisons with equally eager native Cards until measurements establish what is achievable.

## A script can hide a denied allocation

Three fresh interpreter states on macOS arm64 gave the same results with Rust 1.100.1, mlua 0.11.6, mlua-sys 0.10.0 and Luau 709 in release mode. The sandbox started at **340,720 bytes** in `Lua::used_memory()`. A Rust vector stored as application data left that count unchanged. Adding 200 synthetic records with strings, styles and callbacks brought it to 530,024 bytes. Removing the records and running two diagnostic collections brought it to 342,768 bytes. These samples exclude the actual Cards tree, text, graphics and renderer. They cannot predict peak app memory.

The more consequential finding was that an oversized table produced a memory error when requested directly, yet the protected version returned **`Ok(42)`** to Rust. The table allocation failed in both cases. The script could still appear to succeed. To reproduce the two critical checks, use a temporary Rust 2024 binary with `mlua = { version = "=0.11.6", features = ["luau"] }`, verify the transitive versions above and run `cargo run --release`.

```rust
fn main() -> mlua::Result<()> {
    let lua = mlua::Lua::new();
    lua.sandbox(true)?;
    lua.set_memory_limit(12 << 20)?;
    let before = lua.used_memory();
    lua.set_app_data(vec![0x55u8; 16 << 20]);
    println!("VM bytes before {before}, after {}", lua.used_memory());
    let chunk = "pcall(function() return table.create(2000000, 1) end); return 42";
    println!("{:?}", lua.load(chunk).eval::<i32>());
    println!("{:?}", lua.load("return table.create(2000000, 1)").exec());
    Ok(())
}
```

**M0 Task 2 should test whether the binding can expose every limit denial to Rust.** In this version, later allocator calls can clear the internal failure indicator. A rejected request can leave recorded usage low. Polling after a turn misses both cases ([allocator source](https://docs.rs/crate/mlua/0.11.6/source/src/memory.rs), [error handling](https://docs.rs/crate/mlua/0.11.6/source/src/util/error.rs)). Require a persistent flag set at denial, reject subsequent host calls, discard staged output and retire the context once control returns. Try a coroutine, another successful allocation and a host command after the failure. Test each supported release mode separately. A supported hook remains unproven. Resolve that gap before promising terminal enforcement. Measure time to regain control independently because interrupts cannot preempt arbitrary native calls ([Luau sandbox](https://luau.org/sandbox/#interrupts)).

Keep automatic incremental GC initially. With a 200% heap goal and a provisional 2 MiB burst allowance, investigate live sets above roughly **5 MiB for UI and 3 MiB for headless**. These estimates divide the remaining capacity by two. Collector live bytes differ from allocator totals. Measure real burst size during pack load, replacement and bulk updates. If traces implicate GC, compare defaults with a small explicit step after an active turn that has time left. Track worst pauses, p99 input latency, CPU and peak bytes. A step specifies work and can include an indivisible phase. Avoid forced full collections on input or periodic wakeups just for GC ([Luau pacing](https://luau.org/performance/#improved-garbage-collector-pacing), [versioned defaults](https://github.com/luau-lang/luau/blob/0.709/VM/src/lgc.h), [mlua controls](https://docs.rs/mlua/0.11.6/mlua/struct.Lua.html#method.gc_set_pause)).

## Charge overlapping work until its owner releases it

Use one host budget across engines with smaller ceilings per VM, surface and plugin. Start the Cards fixture with room for two UI VMs and one headless VM, **32 MiB of aggregate VM ceilings**. This proposed admission rule lets the fixture exercise replacement or two concurrent mounts. A third UI VM must wait or be refused. Reserve the ceiling logically without allocating the full heap upfront. Track host buffers, layout nodes, compiler scratch, decoded assets and native staging separately. The pack's 4 MiB input limit constrains only one part of the cost ([Cards plan](../../superpowers/plans/2026-12-18-m1-cards.md)).

| Resource | Proposed first trial | At capacity |
|---|---|---|
| Ordinary queued data | 64 messages or 256 KiB per surface, 1 MiB across an engine | Coalesce replaceable state. Refuse ordered work explicitly before accepting it. |
| Control | 16 fixed slots per engine plus persistent disposal and cancellation flags | Preserve teardown even under data saturation. |
| Snapshot staging | One repair per affected surface at a time, 2 MiB shared wire space per engine | Retain a dirty marker until space returns. Fail an oversized repair once through native recovery. |
| Text measurements | 1,024 entries or 2 MiB estimated retained size per engine | Evict least recently used entries and obsolete metric generations. |
| Plugin execution | Two running jobs per plugin within four shared slots | Bound pending requests and result bytes under the queue limits. Keep a timed-out job charged until return. |

A bounded channel limits message count. A cleared vector can retain its full capacity ([async-channel](https://docs.rs/async-channel/latest/async_channel/fn.bounded.html), [Rust vector guarantees](https://doc.rust-lang.org/std/vec/struct.Vec.html#guarantees)). Reserve by allocated capacity and checked dimensions before decoding or staging. Transfer the charge when ownership moves. Charge each simultaneous copy, including old and candidate trees, once per distinct backing allocation. Include waiting producers. Record current, peak, refused and evicted bytes by owner. Set node, depth and scratch ceilings from the largest valid fixture before admitting external packs. Private plugin allocations and opaque graphics caches remain outside exact accounting.

Two labels per card at two widths yield 800 candidate measurement keys. Test 0, 512, 1,024 and 2,048 entries against hit rate, retained bytes and miss latency. Compose already supplies a layout cache. Compare with that cache enabled and disabled before retaining equivalent results twice ([TextMeasurer source](https://github.com/androidx/androidx/blob/androidx-main/compose/ui/ui-text/src/commonMain/kotlin/androidx/compose/ui/text/TextMeasurer.kt)).

## Rotation, memory pressure and disposal need different responses

Rotation retires the old attachment and its deliveries while preserving the mount and drafts. On hidden UI stop prefetching and release unpinned caches. On backgrounding or a memory warning, shed reconstructible inactive views and decoded assets, reduce concurrency and refill only on demand. Preserve active controls and accepted durable operations. Revoke sensitive entries immediately on loss of authorization. Never depend on advance warnings to stay bounded ([Android callbacks](https://developer.android.com/reference/android/content/ComponentCallbacks2), [UIKit memory warnings](https://developer.apple.com/documentation/uikit/responding-to-memory-warnings)).

**Removing a Taffy parent can leave its descendants allocated.** In the reviewed 0.17.0 implementation, removal disconnects children while retaining their nodes and contexts ([Taffy source](https://docs.rs/crate/taffy/0.17.0/source/src/tree/taffy_tree.rs)). Recheck the selected version. Enumerate descendants before removal, dispose child-first and verify context drops with counters. Drop a wholly owned tree on full disposal. Explicitly unregister callback roots, subscriptions, handles and tasks before retiring the VM on its owner thread.

After ten warmups, run **100 mount, edit, rotate, detach and dispose cycles**. Drain controlled completions. Require zero surviving resources attributable to each retired mount and unchanged healthy siblings. Purge shared caches separately. Also run 100 failed subtree replacements and 10,000 updates with a blocked renderer. Capture peaks during repair, concurrent headless work and reload overlap. Compare the first and last ten post-warmup memory samples over three runs against equivalent native churn. Investigate repeatable excess growth with allocation traces. Exact return of process RSS is an unreliable leak test.

## Compare the same visible work at native speed

Use [Tasks 4 and 16](../../superpowers/plans/2026-12-18-m1-cards.md) to freeze these **proposed review thresholds** before seeing Perigee results. Match 200 eagerly mounted cards, mixed scripts, 500 ms updates, selection, scroll, reorder and replacement. Compare plain Compose, initialized empty engine and full Cards in release builds. Keep OS image, ABI, display mode, compilation state, fonts and input script fixed.

| Metric | Investigate when |
|---|---|
| Cold process to usable content | Median exceeds Compose by 100 ms |
| Running host to usable mount | Median exceeds Compose by 50 ms |
| Tap release to presented change | p95 exceeds 100 ms total or native p95 by one refresh interval |
| Scrolling | p95 frame overrun is positive or missed deadlines exceed native by one percentage point |
| Single-row update | p95 engine work exceeds 4 ms or native apply exceeds 2 ms |
| Incremental Android process memory | Steady PSS exceeds native by 16 MiB or sampled peak RSS exceeds native peak by 32 MiB |
| Quiescent process | More than 60 ms additional CPU over 60 seconds |
| Arm64 release | Estimated download grows by over 3 MiB |

These tradeoffs allow a one-time initialization cost while keeping recurring interaction close to native. A frame lasts 16.67 ms at 60 Hz and 8.33 ms at 120 Hz. Trace queue wait, engine work and native apply separately. Their percentiles cannot be added. Mark fully drawn when a populated viewport accepts a verified press. Link the triggering event, revision and display frame in Perfetto. Where linkage is unavailable, label time to draw as a proxy and count missing results separately ([Android startup](https://developer.android.com/topic/performance/issues/launch-time), [frame metrics](https://developer.android.com/topic/performance/benchmarking/macrobenchmark-metrics), [FrameTimeline](https://perfetto.dev/docs/data-sources/frametimeline)).

Sample RSS for peaks and PSS at matching settled phases. PSS apportions shared pages. Keep process observations separate from ownership counters. Diagnose native allocation sites in separate profiling runs. Compare stripped libraries, DEX, pack and estimated download independently ([Android memory](https://developer.android.com/topic/performance/memory-management), [heapprofd](https://perfetto.dev/docs/data-sources/native-heap-profiler), [APK Analyzer](https://developer.android.com/studio/debug/apk-analyzer)).

Run native against itself first to estimate noise, then alternate comparison order. Ten launches and three scrolls establish medians and ranges. Collect at least 1,000 taps and thousands of frames across independent journeys for tail estimates. Report sample counts and uncertainty by whole run. Repeat inconclusive comparisons. Keep the interpreter unless codegen improves a user-visible bottleneck beyond noise and passes memory, startup and containment checks.

## Conclusion

The most revealing M1 test is a stalled renderer during rotation with a repair pending. A bounded queue can still hide a second snapshot, a retained old listener or a worker that outlives its caller. Require accounting to explain each survivor. Separately require zero unsolicited engine turns or bridge batches during idle and zero engine layout work on a palette-only change. Extend saturation to external plugins in M1.5 and overlapping reloads in M2.

Keep timings advisory under the project's [virtual-device policy](../../../AGENTS.md). In M4 repeat against SwiftUI with launch measurements, usable-content markers, hitch time and iOS footprint. Hardware latency, battery use and memory safety under OS pressure remain unverified. No Perigee benchmark has run ([Android emulator caveat](https://developer.android.com/topic/performance/benchmarking/macrobenchmark-instrumentation-args), [Apple responsiveness](https://developer.apple.com/documentation/xcode/improving-app-responsiveness), [Apple memory diagnostics](https://developer.apple.com/documentation/xcode/gathering-information-about-memory-use)).

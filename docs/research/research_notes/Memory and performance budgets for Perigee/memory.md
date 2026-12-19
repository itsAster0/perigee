# Whole-engine mobile memory budgets

## How should memory be measured and bounded across surfaces, lifecycle and overload?

### Takeaway
Reserve scarce resources before admitting work, enforce counts and owned bytes independently, and measure process impact separately. Disposing a renderer, a mount and a running worker releases different resources.

### Cited Findings
- Perigee already plans separate mount and attachment lifetimes, 10,000 stalled ticks, collapse to a snapshot, reserved control traffic, typed overload and ordered event semantics. The reference eagerly mounts 200 title/body cards. The 4 MiB bundle limit bounds input only. [Plan, tasks 4, 7, 12 and 18](../../../superpowers/plans/2026-12-18-m1-cards.md) and [architecture](../../../ARCHITECTURE.md).
- The channel capacity counts messages. Rust vectors retain allocated capacity across clears. [async-channel](https://docs.rs/async-channel/latest/async_channel/fn.bounded.html) and [Vec](https://doc.rust-lang.org/std/vec/struct.Vec.html#guarantees).
- Concrete teardown hazard from reading [Taffy 0.17.0 source, remove and clear](https://docs.rs/crate/taffy/0.17.0/source/src/tree/taffy_tree.rs). Removing one node clears its children's parent links. Descendants remain in the tree with their contexts. A full clear clears node contexts in this version. Perigee has not pinned a version.
- Compose TextMeasurer has its own LRU sized by distinct inputs. Changing layout-affecting properties creates more entries. [AndroidX source](https://github.com/androidx/androidx/blob/androidx-main/compose/ui/ui-text/src/commonMain/kotlin/androidx/compose/ui/text/TextMeasurer.kt).
- RSS includes all resident shared pages and is faster to track. PSS proportions shared pages across processes and costs more to collect. [Android process memory](https://developer.android.com/topic/performance/memory-management). For native allocation attribution use [Perfetto heapprofd](https://perfetto.dev/docs/data-sources/native-heap-profiler) in separate diagnostic runs.
- [Android ComponentCallbacks2](https://developer.android.com/reference/android/content/ComponentCallbacks2) distinguishes UI hidden from background. API 34–37 do not deliver running low and critical callbacks. Check the selected SDK for newer semantics. [UIKit](https://developer.apple.com/documentation/uikit/responding-to-memory-warnings) recommends releasing recoverable resources promptly and limiting concurrent work. [Apple memory diagnostics](https://developer.apple.com/documentation/xcode/gathering-information-about-memory-use) explain why simulator memory gauge safety does not transfer to hardware.

### Inferences
- Make one host admission pool across engines with per-context, per-plugin and per-surface ceilings. Track reserved, live, peak, refused, evicted, oldest outstanding age. Count shared backing once at its owner until last reference, charge each real copy separately. Check length arithmetic, vector capacity, nested allocations, decoded dimensions, node depth/count before allocation. Use small handles for Taffy contexts. Track unknown native costs as estimates and process observations. An in-process plugin allocating privately cannot be forcibly capped by this pool.
- Move a reservation from producer through mailbox, pending worker, serialization, bridge and native staging. Reserve separately for overlapping copies, published tree and candidate. A timeout ends waiting, not ownership. Release on actual drop, transfer or completion. Do not allow unlimited blocked producers holding payloads. Keep only a dirty marker under stalls and materialize the latest snapshot when space returns. Preserve ordered actions or refuse explicitly. Keep disposal/cancellation available independently. A snapshot too large to stage fails once through the existing recovery path.
- Detach retires old renderer, listeners and pending deliveries. Keep mount and drafts on rotation. On hidden UI stop speculative work, shed unpinned caches, reuse verified data only where authorized. Background or warning drops reconstructible inactive views, limits workers, evicts rebuildable assets and cancels prefetch. Protect active controls, drafts and durable operations. Refill lazily after demand returns. Never wait for pressure callbacks to establish limits. Avoid synchronously traversing every object on main.
- For subtree disposal enumerate descendants before removal, remove child-first, prove measurement context drops. Drop the whole tree on full mount disposal. Keep shared caches scoped by trust and invalidate sensitive entries at revocation.

### Gaps
- No locked Taffy version or running host. Recheck behavior at pinning. Native renderer caches and graphics are not precisely observable by a portable allocator. No OS-safe universal threshold.

## What numerical starting targets and leak tests make sense?

### Takeaway
Use exact logical invariants as gates now. Use proposed values below as tunable experiments on the Cards fixture, never as measured findings or production OS limits.

### Cited Findings
- [Cards reference and M1 gates](../../../superpowers/plans/2026-12-18-m1-cards.md) require matched eager data and retained memory comparisons. [Android attribution](https://developer.android.com/topic/performance/memory-management) explains why process memory and object retention differ.

### Inferences
- Example local trial. Start with 1,024 text measurement entries or 2 MiB estimated retained bytes per engine, whichever comes first. 200 × two text fields × two widths gives 800 candidate keys before extras. Test 0, 512, 1024, 2048 entries for hit rate, miss cost and idle bytes. Compare with native caching enabled and disabled to avoid two equivalent caches. Evict outdated metric generations promptly.
- Prototype 64 data messages or 256 KiB per surface, 1 MiB aggregate ordinary queued data per engine. Separate 16 small fixed control slots with coalesced flags for mandatory teardown. One repair in flight per surface, shared 2 MiB wire staging cap per engine, measure actual snapshot peak and adjust before freezing. Allow 2 concurrent workers per plugin within 4 shared slots, bound waiting requests and result bytes in the aggregate. All ceilings are subordinate to host admission, never entitlements.
- Propose investigating >16 MiB steady or >32 MiB transient incremental process cost versus matched Compose as engineering tolerance for adding a second runtime to an existing host. These are choices, not derived constants. Compare matched empty host, initialized idle engine, one mount, second mount, detach, repair, reload overlap and final dispose. Record total process and paired differences at same phases. Track RSS trend and sampled peak, PSS checkpoints, separate managed/native/graphics attribution. Report iOS footprint separately. Avoid adding counters to process memory.
- After 10 warmups run 100 mount, mutate, rotate, detach, dispose cycles with injected completions. Require exact baseline after draining for per-mount nodes, contexts, callbacks, owned registrations, handles, listeners and reserved bytes. Keep shared caches bounded and separately purge them. With retained siblings, verify only disposed owners disappear. Compare medians of first and last ten post-warmup samples against identical Compose churn, investigate repeated growth above noise across three runs with heap traces. Do not require RSS to return exactly. Also exercise 10,000 stalled updates, 100 failed subtree rebuilds, oversized candidate plus old tree, concurrent headless work, a held timed-out job, and revocation during detach. Capture high-water values during failure, not only settled values.

### Gaps
- No observed Perigee sizes. Tune using actual matched traces and repeatability. If the approved environment remains emulator/simulator only, label all process comparisons provisional.

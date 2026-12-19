# Fine-grained reactivity for Perigee

## Which graph and API should Perigee reuse?

### Takeaway

Keep vitapmate’s lazy graph beside the Luau closures. Expose the six functions in Task 10, adapt signal calls to the design’s counter, and give each prop binding its own tracked computation. Rust should enter Luau once for a synchronous turn and consume the resulting staged changes after the graph settles.

### Cited Findings

- The design chooses run-once components, callable signals, owner disposal, staged subtree changes and a setup-read warning. Layout follows the effect flush. [Luau design](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side) and [state ownership](../../../superpowers/specs/2026-12-18-perigee-design.md#state-ownership). [Task 10](../../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings) adds `on_cleanup` and specifies acceptance tests.
- Vitapmate keeps strong links to sources and weak links to readers. A write marks direct readers dirty, marks descendants for checking and queues effects. A read refreshes stale dependencies before subscribing. Computeds propagate changed results and each rerun rebuilds the dependencies it actually read. Graph lines 14–64 (`rust/vmate-script/src/ui/reactive.luau#L14-L64`), evaluation lines 78–137 (`rust/vmate-script/src/ui/reactive.luau#L78-L137`) and accessors lines 192–233 (`rust/vmate-script/src/ui/reactive.luau#L192-L233`).
- Its public API uses `s.get()` and `s.set(v)`, a callable computed, an effect returning a disposer, and a batch preserving multiple results. The private `untracked` helper discards results. API lines 190–284 (`rust/vmate-script/src/ui/reactive.luau#L190-L284`) and helper lines 66–74 (`rust/vmate-script/src/ui/reactive.luau#L66-L74`).

### Inferences

Recommended contract for Task 10, including choices the design leaves open.

| API | Proposed semantics |
|---|---|
| `signal(initial)` | Return a function typed `(() -> T) & ((T) -> ())`. Count arguments with `select("#", ...)`. Zero reads, one writes even if nil, more than one raises. Store functions literally. Expose a separate getter-only closure when write access must be denied. |
| `computed(fn)` | Return a read-only zero-argument accessor. Lazily cache one result or failure until dependencies change. Evaluate synchronously. Forbid writes, effects and cleanup registration during computation. |
| `effect(fn)` | Return an idempotent disposer. Queue initial execution at the outer flush, immediately outside a batch. Track synchronous reads. Give each run its own child scope and collect an optional returned cleanup there. |
| `on_cleanup(fn)` | Register on the current owner or effect run. Reject missing owners. Dispose children first, then run cleanups in reverse registration order, untracked, once before rerun or on final disposal. |
| `batch(fn)` | Nest synchronously. Writes and pulled computed results are visible immediately. Defer effect execution until outer exit. Return all results, preserving nil positions. Wrap each handler or task resumption in a batch. |
| `untrack(fn)` | Return all results. Disable dependency collection for the caller only. Keep the owner and purity restrictions intact. Restore context on success or error. Nested computed evaluation still collects its own reads. |

Use schema metadata to distinguish value getters from event handlers. Run component setup without an ambient listener even inside `Show` or `For`. Warn on accidental setup snapshots, exempt explicit `untrack` and event reads. Bind dynamic values in a pure getter followed by a sink that skips unchanged outputs. For optional props a getter returning nil requests a reset. A nil field in a constructor table cannot carry a binding.

Proposed Luau using the design’s constructors and Task 10 functions.

```luau
local function Score()
    local wins, games = signal(0), signal(0)
    local score = computed(function()
        return tostring(wins()) .. " / " .. tostring(games())
    end)

    return View {
        Text { text = score },
        Button {
            label = "Win",
            on_press = function()
                batch(function()
                    wins(wins() + 1)
                    games(games() + 1)
                end)
            end,
        },
    }
end
```

An owner-scoped helper for a synchronous subscription factory that returns a disconnect function. A change to `topic` replaces the subscription. A change to `debugName` alone leaves it running.

```luau
local function follow(topic, debugName, subscribe)
    return effect(function()
        local key = topic()
        local label = untrack(debugName)
        local disconnect = subscribe(key, label)
        on_cleanup(disconnect)
    end)
end
```

### Gaps

The examples target the proposed API. Perigee is [planning only](../../../../AGENTS.md). Initial effect timing inside a batch, nil resets and cleanup order need explicit conformance tests.

## Which failure modes should tests cover?

### Takeaway

Port the current tests, then add tests where failures interact with scheduling. The existing flush can postpone healthy effects after one sibling fails. A suspended tracked callback can also leave shared graph state active.

### Cited Findings

- Existing tests cover disposal, an asymmetric diamond, unchanged parity, branch switching, nested batching, cleanup, feedback and recovery. The recovery trace skips the healthy sibling’s update at value 2. Rust tests lines 31–175 (`rust/vmate-script/tests/reactive.rs#L31-L175`).
- A flush sorts effects by creation order, caps feedback at 100 rounds and requeues remaining siblings before raising on a failed effect. Initial effects run inline even in a batch. A failed batch retains writes and tries to flush. Scheduler lines 143–182 (`rust/vmate-script/src/ui/reactive.luau#L143-L182`) and effect and batch lines 235–282 (`rust/vmate-script/src/ui/reactive.luau#L235-L282`).
- The implementation tests for a non-nil error payload and uses the current listener as its purity guard. Computed storage lines 87–106 (`rust/vmate-script/src/ui/reactive.luau#L87-L106`) and guards lines 198–239 (`rust/vmate-script/src/ui/reactive.luau#L198-L239`). Luau allows non-string errors and yielding through `pcall`. Freezing and cloning tables are shallow. [Luau standard library](https://luau.org/library/) and [Luau error implementation](https://github.com/luau-lang/luau/blob/master/VM/src/lbaselib.cpp#L68-L79).

### Inferences

| Test | Recommended assertion |
|---|---|
| Equality | Keep `rawequal` for sources and computed outputs. Same reference is a no-op even after mutation. Document immutable snapshots, clone each changed path, and warn in debug builds on rewriting the same mutable table. Distinct tables notify even with identical contents or an `__eq` metamethod. Test repeated NaN explicitly under raw equality. |
| Nil | `s(nil)` clears, `s()` reads, repeated nil deduplicates. A computed returning nil caches successfully. Tag uninitialized, success and failure separately so `error(nil, 0)` remains a failure. Check `batch` and `untrack` return `nil, 2, nil` with arity three. |
| Diamond | From `x=1`, derive `x*2` and `x+1`. Their sum must log only 4 then 7 on `x(2)`, in both read orders. Check a longer branch, a conditional branch dropping its old source, an equal intermediate result and a read halfway through a batch. |
| Batching | For `A → B → A`, allow one direct effect rerun, suppress unchanged prop writes. Deduplicate queued effects per round. A newly created effect sees the final batch state. A thrown batch retains writes, drains unrelated work and preserves the original error. |
| Cleanup | Dispose a queued effect before flush, stop during its own rerun, nest effects, throw in one cleanup and verify the rest run. Register effects with owners before first execution so a failing initial flush cannot strand a live effect without a disposer. |
| Tracking | Reject yield or await before suspension in effects, computeds, bindings, cleanups and batch callbacks. Gate coroutine entry as well as managed awaits. Resume tasks with a fresh listener and batch. Verify another task cannot inherit reads or batch depth. `untrack` inside a computed must still reject writes and effect creation. |
| Errors and cycles | Test direct and mutual cycles, capped feedback and subsequent independent writes. Route failure to the nearest `Catch`, discard its staged subtree, dispose its pending effects and drain healthy siblings in that turn. A fallback error terminates the mount per Task 10. Verify cached failures recover after an observed source changes. |

Derived values only need to be current when consumed. Keep lazy pull and creation-ordered effect rounds. Use computed values for derivation. An effect writing another signal can cause another round, so a single execution per turn is only guaranteed for a settled, pure diamond.

### Gaps

These are source-level observations and proposed tests. No runtime experiments were performed. The turn budget and maximum safe graph depth require measurement on target devices.

## Which precedents fit Perigee?

### Takeaway

Use Solid’s component model, Preact Signals’ lazy reads and batch visibility, and Vide’s callable Luau syntax. Fusion shows why table equality should be an explicit contract.

### Cited Findings

- **Solid** runs setup once and tracks reads in reactive expressions. Its current guide describes staged microtask writes, and its memo API supports asynchronous results. [Reactivity](https://docs.solidjs.com/concepts/reactivity/) and [createMemo](https://docs.solidjs.com/reference/solid-js/reactivity/create-memo/).
- **Preact Signals** documents lazy computed reads, effect cleanup, untracked reads and nested batches. Its core drains remaining effects before throwing the first error and separately reconciles reverted batch writes. [Signals guide](https://preactjs.com/guide/v10/signals/), [batch implementation](https://github.com/preactjs/signals/blob/main/packages/core/src/index.ts#L38-L107) and [reconciliation](https://github.com/preactjs/signals/blob/main/packages/core/src/index.ts#L156-L191).
- **Vide** uses callable sources, implicit effects on property getters, immediate initial derivation and cleanup on rerun or destruction. Its source counts arguments and notifies when a mutable table is written back. [Core API](https://centau.github.io/vide/api/reactivity-core.html), [source implementation](https://github.com/centau/vide/blob/main/src/source.luau#L7-L25), [implicit effects](https://centau.github.io/vide/tut/crash-course/8-implicit-effect.html) and [cleanup](https://centau.github.io/vide/tut/crash-course/10-cleanup.html).
- **Fusion** distinguishes tracked `use` from snapshot `peek`, supplies scopes and expects immediate computation. Its similarity test treats ordinary mutable tables as changed, special-cases frozen or metatable-bearing tables and considers two NaNs similar. [Computeds](https://elttob.uk/Fusion/0.3/tutorials/fundamentals/computeds/), [Value setter](https://github.com/dphfox/Fusion/blob/main/src/State/Value.luau#L52-L61) and [similarity](https://github.com/dphfox/Fusion/blob/main/src/Utility/isSimilar.luau#L12-L26).

### Inferences

Prefer explicit immutable replacements so a table shared by multiple readers cannot silently change beneath a cached result. Keep one untracked-read API and reserve asynchronous work for tasks. Defer custom comparators, deep proxies and reverted-write reconciliation until a measured workload justifies them.

### Gaps

The linked upstream branches can change. Their source describes behavior in the inspected revisions and provides no performance comparison for Perigee.

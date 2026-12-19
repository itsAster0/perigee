# UI boundaries and reactive failure semantics

## Where should Perigee catch an exception?

### Takeaway
Retain lazy `ui.Catch` for UI faults. Add one narrow extension, a safe fault and generation-bound manual reset supplied to the fallback. Explicitly guard each delayed entry point and route unexpected failures of live UI callbacks to their captured owner. Return normal service outcomes to application state.

### Cited Findings
- [React Component, “Catching rendering errors with an Error Boundary”](https://react.dev/reference/react/Component#catching-rendering-errors-with-an-error-boundary) covers rendering failures in descendants. React explicitly excludes its own boundary code, event handlers, server rendering and ordinary async callbacks such as timers. React documents an exception for errors thrown within a transition function returned by `useTransition`.
- [Solid error boundaries](https://docs.solidjs.com/concepts/control-flow/error-boundary) cover descendant rendering and updates, excluding external timer callbacks and ordinary event handlers. Solid supplies `reset` to rerender and its [v1.9.9 implementation](https://github.com/solidjs/solid/blob/v1.9.9/packages/solid/src/render/flow.ts#L249-L288) permits fallback failure to reach a parent. A rendering boundary and infrastructure for late callbacks are distinct concerns.
- [Flutter error handling](https://docs.flutter.dev/testing/errors) distinguishes framework-caught callbacks including build, layout and paint, build replacement via ErrorWidget, and errors outside Flutter callbacks such as its asynchronous platform-channel example reaching PlatformDispatcher. Routing diagnostics and restoring a usable view are separate responsibilities.
- Perigee's [design](../../../superpowers/specs/2026-12-18-perigee-design.md#errors-and-budgets) and [review focus 3](../../../superpowers/plans/2026-12-18-m1-cards.md#review-focus) already route setup and binding faults to the nearest Catch and end the mount on a broken fallback. The [graph contract](../../../ARCHITECTURE.md#reactive-graph) keeps earlier signal writes, stages UI changes and requires healthy siblings to run that turn. [Module contracts](../../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust) require grant checks and liveness before VM delivery. [Luau design](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side) already gives scopes to lazy builders. These links are relative to the final report directory.

### Inferences
These are proposals for Perigee, extending the existing rules where indicated.
- Use a boundary around an independently useful panel, sheet or optional row, with the store and draft above it. Failure of a child in a list whose boundary encloses the entire list replaces the list. A bad item key or list builder fails at the list owner before a row exists. Keep a native recovery surface outside Luau. Avoid wrapping each elementary widget.
- During setup, create a boundary owner and its independent child attempt before invoking the lazy render thunk. An eager `ui.Catch { Risky() }` can throw before entering Catch. Store a pointer to the nearest boundary and the current attempt on each binding, handler, task, stream consumer and effect. Plain helper functions inherit scope. A callback's current stack does not identify where it was registered.
- For an uncaught setup, binding, derived read or effect failure, mark that attempt failed once. Treat a UI consumer's failed computed read as a consumer failure, even when a shared computed was defined outside it. Cache an explicit failed outcome until dependencies change. Re-raise to each affected reader without disposing the shared producer. Deduplicate diagnostics by cause, not recovery per reader. Do not publish a stale success. An unexpected exception from a live click, task resumption or stream callback should also reach its captured nearest UI boundary through explicit dispatcher protection. That last point extends the current contract and differs from ordinary React/Solid event handling. Unowned UI fault goes to native mount fallback. A headless job reports failure to its host, never a UI boundary.
- First invalidate child tokens and detach subscriptions and pending handlers. Abort its staged tree changes and remove the last published failed branch when its replacement is published. Protect cleanup callbacks individually, child-first in reverse registration order, untracked, synchronous and at most once even when one throws. Preserve the originating cause, append bounded secondary cleanup faults and finish independent resource releases. A cleanup failure during disposal must not recreate a closing owner. If cleanup before a rerun throws, abandon the rerun and fail the still-live boundary. Forbid new work from a closing owner. Host handles must be independently releasable even when script cleanup cannot run.
- Build fallback in a fresh sibling scope outside the failed attempt. Drain healthy siblings deterministically within turn budgets and commit a coherent result only after validation and layout. If the containing parent also fails in this turn, drop staged descendants including their fallbacks. No partial structural ops, stale callbacks or duplicate UI. Signal writes and accepted side effects stand. If a fallback itself throws, including a later uncaught binding failure in fallback content, follow Perigee's stricter rule even if nested. Terminate the mount, retire deliveries, stop further Luau and use independent host cleanup and native fallback. No recursive fallbacks. Hard VM exhaustion, engine accounting failure or lost graph integrity bypass script recovery entirely.
- Expected failures (offline, denied, stale data, validation failure, rate limit) use typed results or stream states. Show cached data with refresh failure and a targeted action or an empty error state. An expired owner or cancelled delivery gets dropped before VM entry. Revocation must also clear protected data. An unexpected callback exception after a write can leave the remote outcome unknown. Never replay the tap or automatically reissue a mutation. Put reconciliation and retry eligibility in the app repository. Preserve app-owned drafts above the boundary and keep mutations out of UI setup.
- Proposed API. Keep `Catch { render, fallback }`. Pass safe metadata (e.g. stable code, phase and opaque incident ID) and a UI-only reset callback to the fallback. Test the generated signature against existing zero-argument fallback examples before choosing overloads. No raw thrown value, native stack or automatic retry in UI. A hand-written typed wrapper must be tested with the real analyzer.

```luau
--!strict
local ui = require("@perigee/std")
local function Summary()
    return ui.Catch {
        render = function() return SummaryPanel() end,
        fallback = function(_fault, reset)
            return ui.View {
                ui.Text { text = "This summary is unavailable." },
                ui.Button { label = "Reopen summary", on_press = reset },
            }
        end,
    }
end
```

`SummaryPanel` stands for an app component. Only the existing outer store may retain state. Use a new boundary attempt identity on reset, not a new mount or attachment. Accept one queued reset for a live fallback from an explicit action, reject calls during fallback construction and ignore duplicates and stale callbacks. Execute on a later turn following liveness checks. If rendering still throws, allow one fresh fallback for the new attempt and wait. Expose a way back in host chrome. Do not reset on every signal, rotation or repaint. Setup can subscribe to reads once per attempt. A reset never replays the triggering command.

### Gaps
- No implemented Perigee runtime exists. The fallback's extra arguments, cleanup ordering and owner routing of later exceptions require explicit adoption. VM-fatal cleanup cannot guarantee that script callbacks run. Test those cases through host-owned teardown. Reactive fallback reset does not repair damaged app state or retract a submitted side effect.

## Which Luau traps have direct evidence?

### Takeaway
Use explicit success/failure tags even for nil. A successful outer protected call says little about coroutine state. Do not use a protected call as the sole mechanism to forbid yields, validate an asynchronous result or safely format a thrown object.

### Cited Findings
- [Luau standard library](https://luau.org/library/) documents arbitrary error objects, yielding protected functions, restrictions on the xpcall handler, coroutine.resume's own boolean status, coroutine.status and __tostring dispatch. The library also documents structured source information with debug.info. [Luau sandbox interrupts](https://luau.org/sandbox/#interrupts) warns about slow native calls. Script protection does not guarantee safe recovery after a host-level limit.
- Local probes below ran on macOS 26.7.3 arm64 using the [official Luau 0.751 release](https://github.com/luau-lang/luau/releases/tag/0.751). Verified the local macOS archive against [release metadata](https://api.github.com/repos/luau-lang/luau/releases/tags/0.751) SHA-256 446153455a46a700fd7edecb3b73df98e773735d4fb8fee7bc50c6af308d7091 and confirmed the executable matched the archive. For each file run `luau probe.luau` and `luau --codegen probe.luau`. The outputs were identical across both invocations. These are CLI invocations only. No Android, embedded mlua or Perigee behavior measured.

#### Probe 1, outer success hides inner failure

```luau
local marker = {}
local co = coroutine.create(function()
    local ok, err = xpcall(function()
        coroutine.yield("pending")
        error(marker)
    end, function(e) return e end)
    return ok, err == marker
end)
print(coroutine.resume(co))
print(coroutine.status(co))
print(coroutine.resume(co))
print(coroutine.status(co))
local t = coroutine.create(function() error(marker) end)
local outside, resumed, obj = pcall(coroutine.resume, t)
print(outside, resumed, obj == marker)
local bad = setmetatable({}, { __tostring = function() error("formatter broke") end })
local ok, result = xpcall(function() error(bad) end, tostring)
print(ok, result)
```

Observed, tabs rendered as spaces.

```text
true pending
suspended
true false true
dead
true false true
false error in error handling
```

First triple means successful resume, failed protected body, original error identity preserved. Second triple means successful outer pcall, failed resume, original error identity preserved. The final handler destroys the original diagnostic by invoking a throwing formatter. Source interpretation follows [Luau coroutine and protected call semantics](https://luau.org/library/).

#### Probe 2, direct donor scheduler

Copy the local the reference app working file `rust/app-script/src/ui/reactive.luau` unmodified beside the following temporary `probe.luau` as `reactive.luau`. File SHA-256 2362a57f7e41936ef43a244a1721839333226277b32c30a8a48f44975c026fc4. The [Cards plan, task 10](../../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings) proposes adapting this code. It is a separate repository's local working file, so use the path and digest instead of a published revision.

```luau
local r = require("./reactive")
local n = r.signal(1)
local bad = r.computed(function()
    if n.get() == 2 then error(nil) end
    return n.get()
end)
print(pcall(error, nil))
print(pcall(bad))
n.set(2)
print(pcall(bad))

local v = r.signal(1)
r.effect(function()
    if v.get() == 2 then error("failed") end
end)
r.effect(function() print("healthy", v.get()) end)
print("write", (pcall(v.set, 2)), v.get())
v.set(3)
local suspended = coroutine.create(function()
    r.batch(function()
        v.set(4)
        coroutine.yield("waiting")
    end)
end)
print(coroutine.resume(suspended))
v.set(5)
print("observed",v.get())
print(coroutine.resume(suspended))
```

Observed, tabs rendered as spaces.

```text
false nil
true 1
true nil
healthy 1
write false 2
healthy 3
true waiting
observed 5
healthy 5
true
```

The donor's computed path encodes failure as `err ~= nil` (lines 93–104, 218–232). This loses `error(nil)` as apparent success. The flush requeues subsequent effects then raises (143–182), skipping healthy 2 in this trace. The module-global batch depth surrounds a yielding pcall (lines 14–18, 268–281), delaying the healthy observer's 5 until the suspended coroutine resumes. The [earlier state report](../../../research/reports/State%20management%20for%20Perigee.md#a-signal-read-should-update-one-binding) also documents the sibling problem and points to the donor Rust test `graph_recovers_after_errors`. This is evidence about the isolated module. It does not establish coroutine access through the reference app's actual sandbox.

### Inferences
- Carry an explicit tagged outcome through computed cache and errors. Distinguish `Ok(nil)`, `Err(nil)`, `Err(false)`, pending, cancellation and uninitialized. Never infer outcome from truthiness, format an arbitrary error via tostring, retain the thrown table in telemetry or expose raw strings containing data. Capture a bounded allowlisted set of pack-relative frames, callback phase and safe internal fault code with a private, non-yielding handler. A failing diagnostic sink must not obscure the primary cause or recursively invoke fallback.
- Protect setup, effect runs, each event and task resume separately. At the scheduler boundary inspect actual resume status, suspension vs completion and recognized yield token. Close the turn's implicit batch on suspension, unwind owner, depth and tracking state on every exit, and create a fresh batch before each legitimate resumption. Disallow suspension inside explicit nested batch, getter, setup, cleanup, handler or fallback. Use scheduler-owned task APIs. An unexpected raw yield is a fault, not an invitation to leave global state open.
- Tests for Tasks 9–10: fail after staged creation and listener binding, verify no leaked ops and that an independent sibling sees 2 without a third write. Check nil and false as both values and errors. Fail a row and a cleanup together, run remaining releases exactly once. Share a failed computed across two boundaries. Test nested fallback failure, stale reset twice, owner identity after rebooting a branch, and disallow implicit retries.
- Tasks 12 and 18–19: throw after an already accepted command and assert one dispatch before and after reset. Interleave suspended A with B, inject malformed yields and late completions, cancel or revoke while pending, verify only the live task resumes. Fail an ordered consumer and end its subscription explicitly so remaining deliveries cannot target the retired branch. Check no private fault data reaches logs. Instrument resource counts after repeated resets.

### Gaps
- Re-run against the selected embedded mlua/Luau version, including supported codegen settings. Verify how host exceptions and denied yields cross the embedding and how fault identity survives conversion. No claims about mlua equivalence, timing, production sandbox reachability or device performance.

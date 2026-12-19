# Recover only what Perigee can trust

**Give each failure to the smallest owner that can still guarantee a correct result.** The application owns service outcomes and retry policy. A Luau boundary can replace a broken panel while the rest of the screen stays live. Rust can repair a renderer that missed an update while the engine still has a valid tree. The native host needs a way to close a failed surface even if the script, plugin or bridge never responds. The rule connecting all four is simple. **Rebuilding a view must never repeat a business action.** Perigee is [still in planning](../../../AGENTS.md). The experiments below exercised existing Luau and Rust components in isolation. The proposed recovery limits need release and device tests.

## Four owners cover most failures

Perigee already has [typed faults, subscriptions and grants](../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust), [staged UI changes](../../ARCHITECTURE.md#reactive-graph), a [revisioned renderer](../../superpowers/specs/2026-12-18-perigee-design.md#engine--native-protocol) and [host-confirmed health](../../ARCHITECTURE.md#4-pack-delivery). Keep those mechanisms. Add an explicit decision for each failed operation, with one owner authorized to try again. A global exception handler has too little information to decide whether a form was submitted or a renderer can safely accept more updates.

| Failure | Owner | Proposed response and stopping point |
|---|---|---|
| Offline, validation, denial or rate limit | App repository and screen | Return a typed outcome. Preserve authorized data and drafts. Stop unauthorized work and hide revoked content immediately. |
| Write timed out after dispatch | App repository | Record an unknown outcome. Check status. No automatic resend without proof of safety. |
| Cancelled owner, stale callback or old attachment | Dispatcher | Retire the delivery before entering Luau. Drop stale successes and failures. No toast or retry. |
| Unexpected setup, getter, effect, handler or task exception | Nearest live UI boundary | Replace the failed branch once. Allow an explicit UI reset. An unhandled root fault or failed fallback ends the mount. |
| Worker queue full or plugin stalls | Rust scheduler | Refuse new work before dispatch. Cancel waiting where possible. Keep occupied slots charged until the worker actually returns. |
| Layout fails or measurement disagrees | Rust layout and core | Discard candidate geometry after the existing two-pass limit. Disable stale actions. Wait for corrected inputs or show native recovery. |
| Missing renderer revision | Rust core and native adapter | Pause deltas. Allow one outstanding snapshot repair. A failed repair ends the attempt. |
| Native mirror partially changed | Native host | Disable input, retire the attachment and use the one repair attempt for a fresh renderer if its contract is sound. |
| Invalid required schema, incompatible protocol or corrupt bundle | Adapter or pack loader | Reject before publication. Preserve a valid active mount. Do not retry identical bytes. |
| Hard VM budget exhaustion or broken graph invariants | Rust runtime | Permanently retire the affected context and its surfaces. Reject its output, even an apparent success. |
| Engine panic affecting shared state | Native host | Retire every mount on that engine. Offer an independent native route if the process and main thread remain usable. |
| Abort, native trap or process death | OS and next host launch | Restore only validated durable state on a fresh launch. In-process recovery cannot be guaranteed. |

This deliberately trades some local state for a smaller failure surface. Keep valuable drafts in a route store above a risky panel, or persist them in the app if they must survive process death. Keep the engine unaware of attendance, payments, forms and the meaning of a retry.

## A timeout cannot tell you whether a write committed

Consider the same connection failure on two reference-app screens. A failed attendance refresh can leave the last good rows, timestamp, selection and scroll position visible. Show a single stale-data warning with Refresh. A first load with no data needs a clear retry action. An empty successful list remains valid content. This matches the separate cache and fetch paths in the reference app’s `rust/app-core/src/pages/attendance.rs` lines 21–38 and the state transitions in `rust/app-domain/src/policy/page_state.rs` lines 331–372. It also fits [Android’s offline-first repository model](https://developer.android.com/topic/architecture/data-layer/offline-first).

An outing application is different. The server might accept the request just before the response disappears. The reference app’s `rust/client-proto/src/outing.rs` lines 235–262 recognizes an unconfirmed result, and `features/outing/src/app/features/outing/WeekendSheet.kt` lines 120–140 triggers a follow-up check. The tests in `rust/app-core/src/pages/outing/tests.rs` lines 207–231 and `rust/client-client/src/client/tests.rs` lines 594–615 examine specific submission counts and an unconfirmed cancellation. These were inspected, not rerun. They establish no server-wide guarantee against duplicates.

**Keep the reason for failure separate from what is known about its effect.** A module may report `Deadline` or `Cancelled`. The app adapter should expose a result like this proposed strict Luau type.

```luau
type SubmitResult =
    { read kind: "confirmed", read op: string }
    | { read kind: "not_sent", read op: string, read code: string }
    | { read kind: "rejected", read op: string, read code: string }
    | { read kind: "unknown", read op: string }
```

A local queue refusal can prove `not_sent`. A definitive rejection permits correction. Only a confirmed result justifies showing success. For `unknown`, say “We couldn’t confirm your request. Check your requests before submitting again.” Offer **Check status**. A missing entry in stale or eventually consistent data proves little. Keep the unresolved item until a reliable status read or explicit reconciliation settles it.

For consequential operations that must survive interruption, persist the minimum authorized intent and operation ID before sending. Fail closed if that record cannot be saved. The repository continues reconciliation after the screen goes away, subject to current authorization. A local ID helps suppress double taps. Remote deduplication requires an explicit server contract covering the same payload, key scope and retention window ([HTTP idempotency](https://datatracker.ietf.org/doc/html/rfc9110#section-9.2.2), [Stripe’s example contract](https://docs.stripe.com/api/idempotent_requests)).

Give the app **one retry budget across all layers**, including session renewal and route fallback. As a sample default, allow one initial safe foreground read and at most one transient retry with randomized backoff inside the same deadline. Respect [Retry-After](https://datatracker.ietf.org/doc/html/rfc9110#section-10.2.3) or defer. Disable retries while offline or unauthorized and coalesce reconnect, resume and refresh triggers. Five independent layers making three attempts each can create 243 downstream calls ([AWS Builders’ Library](https://builder.aws.com/content/3EumjoZascWd1oZiEgL8ORlv3qE/timeouts-retries-and-backoff-with-jitter)). Perigee should add zero implicit service retries.

A refresh error can be a value in an ongoing subscription. A failed transport must signal closure and retire the old generation before reconnecting. If an ordered consumer throws, terminate that delivery path visibly. A fresh snapshot can restore current state but cannot recover an unrecorded action.

## A Luau boundary needs the owner of each callback

[React](https://react.dev/reference/react/Component#catching-rendering-errors-with-an-error-boundary) and [Solid](https://docs.solidjs.com/concepts/control-flow/error-boundary) contain descendant rendering errors while ordinary event callbacks sit outside that protection. [Flutter](https://docs.flutter.dev/testing/errors) separates framework callbacks from asynchronous failures outside them. Perigee controls the dispatcher, so it can extend the [existing setup and binding contract](../../superpowers/specs/2026-12-18-perigee-design.md#errors-and-budgets) to late UI work. Capture the nearest boundary and its current attempt when registering a handler, effect, task or subscription. Protect each entry separately and verify ownership again on resumption. A headless task reports failure to its host.

Keep lazy `ui.Catch`. The proposed addition is a safe fault projection and a manual reset callback. The surrounding route owns the data. `SummaryPanel` is an app component. This API sketch still needs a strict type check, including compatibility with existing zero-argument fallbacks.

```luau
--!strict
local ui = require("@perigee/std")
local SummaryPanel = require("./SummaryPanel")

return function()
    return ui.Catch {
        render = SummaryPanel,
        fallback = function(_fault, reset)
            return ui.View {
                ui.Text { text = "This summary is unavailable." },
                ui.Button { label = "Reopen summary", on_press = reset },
            }
        end,
    }
end
```

Place a boundary around an independently useful panel, sheet or optional row. A broken list key fails at the list owner before a row exists. A shared computed that fails should cache an explicit failed outcome until dependencies change and raise it to each affected reader. Keep a healthy shared producer alive. Deduplicate reports of the same cause without suppressing recovery for a second reader.

On first failure, retire the attempt’s delivery tokens and discard its staged subtree. Run cleanups child-first, in reverse registration order within a scope, untracked and individually protected. Continue independent releases after a cleanup throws. Preserve the primary fault and bound secondary diagnostics. A failed cleanup before rerun cancels that rerun. Disposal never revives a closing owner. Keep host resources releasable even if Luau can no longer execute.

Build the fallback in a fresh scope outside the failed attempt. Restore tracking, theme and batch state. Drain healthy siblings in the same turn within budget, then publish once layout validates. An enclosing failure supersedes any staged descendant fallback. **Earlier signal writes and accepted commands survive.** If the fallback itself fails, including during a later binding, retain Perigee’s stricter [stop rule](../../superpowers/plans/2026-12-18-m1-cards.md#review-focus). Terminate the mount, stop Luau and use the native host. This sacrifices a potentially healthy sibling to avoid recursive fallback failures.

Accept one reset from a live fallback action, queue it for a later turn and check identity again. Ignore duplicate or stale resets and reject resets during construction. Start a fresh child attempt without replaying a tap or command. If it fails again, show one fresh fallback and wait. Never initiate consequential writes during setup.

### The donor scheduler can lose a real error

Two isolated probes ran on macOS arm64 with [Luau 0.751](https://github.com/luau-lang/luau/releases/tag/0.751), both as `luau probe.luau` and `luau --codegen probe.luau`. To reproduce these cases, put the reference app’s unmodified `rust/app-script/src/ui/reactive.luau` beside this file as `reactive.luau`. The donor uses its own getter and setter syntax. The tested file’s SHA-256 was `2362a57f7e41936ef43a244a1721839333226277b32c30a8a48f44975c026fc4`.

```luau
local r = require("./reactive")
local n = r.signal(1)
local bad = r.computed(function()
    if n.get() == 2 then error(nil) end
    return n.get()
end)
print(pcall(error, nil))       -- false nil
print(pcall(bad))              -- true 1
n.set(2)
print(pcall(bad))              -- true nil (failure lost)

local marker = {}
local task = coroutine.create(function() error(marker) end)
local outer, resumed, value = pcall(coroutine.resume, task)
print(outer, resumed, value == marker) -- true false true
```

Both modes agreed. The donor checks whether the error payload is non-nil at lines 93–104 and 218–232. Store a separate success tag for `nil` and `false`. The coroutine’s outer call succeeded while the resumed task failed. Inspect the inner status, suspended versus completed state and scheduler-issued yield token ([Luau library](https://luau.org/library/)). A separate throwing `__tostring` in an error handler replaced the original diagnostic. Avoid formatting thrown objects.

Additional donor tests found a healthy sibling skipped value 2 when an earlier effect threw, and a yield inside a batch delayed another effect until the suspended coroutine resumed. Only scheduler-owned tasks should suspend. Close the implicit batch before yielding and create a new one on resumption. Reject suspension in explicit batches, setup, getters, handlers, fallbacks and cleanup. These observations concern the isolated module, without evidence of reachability through the reference app’s sandbox.

## One snapshot can repair a gap, never a broken VM

Use a small per-attachment state machine. A valid base-revision gap pauses incremental updates and requests one authoritative snapshot tagged with the current attachment and last good revision. Coalesce further requests. A missing acknowledgement alone can mean a busy UI. Bound bytes and reconcile the commit watermark when progress resumes. Re-acknowledge a duplicate committed revision without firing listeners. A fresh attachment still needs its full snapshot even when its revision number matches the old one.

Validate all lengths, required IDs, types and fingerprints before mutation. Drop retired traffic without triggering repair. Reject incompatible messages without a success acknowledgement. Publish props, rectangles, binding identities, metrics and palette together, deferring listeners until publication. A [Compose snapshot](https://developer.android.com/reference/kotlin/androidx/compose/runtime/snapshots/Snapshot) can publish state atomically, but a listener or external effect can already have changed the world ([Compose side effects](https://developer.android.com/develop/ui/compose/side-effects)). If the native state is uncertain, freeze input and spend the same repair allowance on a fresh attachment from a known-good tree. An invalid snapshot or another failed repair ends in native recovery.

**The allowance belongs to the mount across rotations.** Close an incident only after validated publication and healthy progress. Cap recurrent incidents over a rolling interval with the injected clock. Set deadlines and the rolling cap from release traces under slow text and intentional stalls. One automatic repair per incident is a proposed starting limit.

For [layout failure](../../superpowers/specs/2026-12-18-perigee-design.md#layout-and-measurement), a prior coherent frame can remain only while its environment, authorization and visible data are valid. A signal may already have changed the handler’s meaning. Fence old actions even when the old pixels look right. Keep host Back available. Use an island estimate only if explicitly allowed. Resume from a validated full snapshot on changed input, or require a fresh mount if ownership is uncertain. Repeating the same failed layout in a loop would starve recovery.

### Rejecting late output and stopping execution are separate guarantees

A local macOS Rust dev-profile probe used `mlua = { version = "=0.11.6", features = ["luau"] }`, `mlua-sys 0.10.0` and `luau0-src 0.18.3+luau709` in the interpreter. This differs from the CLI runtime above. Reproduce with this temporary binary and `cargo run` ([mlua interrupts](https://docs.rs/mlua/0.11.6/mlua/struct.Lua.html#method.set_interrupt)).

```rust
use mlua::{Error, Lua, VmState};
use std::{cell::Cell, rc::Rc};

fn main() -> mlua::Result<()> {
    for sticky in [false, true] {
        let lua = Lua::new();
        lua.sandbox(true)?;
        let count = Rc::new(Cell::new(0));
        let seen = count.clone();
        lua.set_interrupt(move |_| {
            let n = seen.get() + 1;
            seen.set(n);
            if n == 10 || (sticky && n > 10) {
                return Err(Error::runtime("budget"));
            }
            Ok(VmState::Continue)
        });
        let result = lua.load("local ok=pcall(function() local sum=0 for i=1,200 do sum+=i end end) return ok,42")
            .eval::<(bool, i32)>();
        println!("sticky={sticky} result={result:?} interrupts={}", count.get());
    }
    Ok(())
}
```

Both runs observed 11 interrupts. The one-shot error returned **`Ok((false, 42))`**. The persistent case returned **`Err(RuntimeError("budget"))`**. The reference app’s `rust/app-script/src/sandbox.rs` lines 150–175 already keeps the counter exhausted. Carry that behavior forward and record the terminal condition in Rust outside script control. Refuse further host entry, discard pending output and bypass script fallbacks even if Luau returns success. Retire delivery tokens immediately and dispose the VM on its owning thread once control returns.

The finite loop proves neither bounded termination nor codegen behavior. [Luau interrupts](https://luau.org/sandbox/#interrupts) cannot preempt an arbitrary native call. [VM memory limits](https://docs.rs/mlua/0.11.6/mlua/struct.Lua.html#method.set_memory_limit) leave native resources, bridge buffers and host allocations to separate budgets. Give each plugin bounded running slots and bytes under a global cap with capacity for unrelated work and cancellation. A timeout ends the wait while a blocking worker still occupies a slot. Never free a running VM from another thread, join from the UI thread or spawn endless replacements. A native watchdog can retire the surface. A hard guarantee against arbitrary blocking native code requires stronger isolation than a shared process.

### A guard around an FFI export cannot catch a later thread panic

Follow [rule 19](../../ARCHITECTURE.md#code-style). Use typed errors in both directions and prevent unwinding across foreign boundaries. [Rust’s catch_unwind](https://doc.rust-lang.org/std/panic/fn.catch_unwind.html) catches only unwinding in the protected call. Guard engine and worker entry points independently where supported. Contain a failed worker locally only if all mutated state was disposable and private. Retire a suspect shared plugin instance. Discard the engine if shared engine state is uncertain. Verify [mlua’s panic policy](https://docs.rs/mlua/0.11.6/mlua/struct.LuaOptions.html#structfield.catch_rust_panics) with protected calls and coroutines.

Test the linked release binary because [Cargo’s test harness](https://doc.rust-lang.org/cargo/reference/profiles.html#panic) can ignore the configured panic strategy. [BoltFFI’s helper](https://github.com/boltffi/boltffi/blob/35781dcea9d40ff2d6e3e6de92ac40dbbe5b9c10/boltffi_core/src/safety.rs) handles some unwinds while [callback conversion](https://github.com/boltffi/boltffi/blob/35781dcea9d40ff2d6e3e6de92ac40dbbe5b9c10/boltffi_macros/src/expansion/wrapper/callback.rs#L1350-L1365) itself can fail. Convert ordinary platform errors before generated glue. Check [pending JNI exceptions](https://developer.android.com/training/articles/perf-jni#exceptions) and distinguish [Swift errors from Objective-C exceptions](https://developer.apple.com/documentation/swift/handling-cocoa-errors-in-swift). Process aborts and [fatal allocation failures](https://doc.rust-lang.org/std/alloc/fn.handle_alloc_error.html) need an external test harness and next-launch handling.

## The host decides when a screen is usable

Keep a small bundled native recovery surface outside Perigee’s renderer, theme, plugins and bridge. It needs no network. Offer Back, Close or an available native route. On a genuinely transient mount failure allow one user-requested fresh generation. A repeated identical fault leaves the user on the native route until inputs change. Emit `MountFailed` once when the engine can report it. The host also needs an independent path to mark a silent engine unavailable. No in-process fallback works if the main thread itself cannot run.

Keep commit, presentation and usability distinct. `FirstFrameApplied` means renderer commit. Confirm `MountHealthy` only after the current attachment has presented the intended root with a reachable action or navigation. A usable offline page counts. A spinner, blank screen or failed-root fallback does not. Rotation preserves an already healthy retained mount. Pending confirmation must come from the replacement attachment ([Android launch metrics](https://developer.android.com/topic/performance/issues/launch-time)). Rejected debug edits keep the last working screen visibly marked stale. After replacement, failed setup needs native recovery and a corrected build.

After process death validate saved route IDs against the current session, grants and pack. Restore drafts from app storage and start fresh tasks. **An unfinished launch marker is evidence of interruption.** Android can kill a process without cleanup, and [exit reasons](https://developer.android.com/reference/android/app/ApplicationExitInfo) vary by platform version ([process lifecycle](https://developer.android.com/guide/components/activities/process-lifecycle), [saved state](https://developer.android.com/topic/libraries/architecture/saving-states)). Later, evaluate a reversible native safe start after two correlated pre-health failures of the same build and bundle. Clear the count after health. Never erase accounts or permanently blacklist a pack on an ambiguous exit. Verify storage compatibility before reverting even to bundled code. A migration can precede first paint ([Expo’s recovery experience](https://docs.expo.dev/eas-update/error-recovery/)). Keep durable launch journals and OTA recovery deferred.

Expose a safe code, phase and opaque incident ID to the UI. Localize the action in the app. Give developers bounded, allowlisted fields including static component, source line in debug builds, relevant generations and recovery decision. Exclude raw errors, panic payloads, private values, URLs and operation keys. Audit panic hooks too. Aggregate repeats and drop telemetry before delaying recovery ([Android logging](https://developer.android.com/privacy-and-security/risks/log-info-disclosure), [OpenTelemetry exception guidance](https://opentelemetry.io/docs/specs/semconv/exceptions/exceptions-spans/)). Keep form errors inline. Announce a stale warning once without taking focus. Move focus to a reachable recovery action when a panel disappears ([Compose semantics](https://developer.android.com/develop/ui/compose/accessibility/semantics)).

### Proposed changes to the Cards gates

| Existing gate | Additional proof to require |
|---|---|
| [Tasks 2–3](../../superpowers/plans/2026-12-18-m1-cards.md#task-2-spike-luau-on-arm64-android-release), 8 and 13 | Separately prove terminal output rejection and return of control under protected calls, heap pressure and supported codegen. Inject callback errors in both directions on release builds. Test a subsequent valid callback and isolate fatal cases. |
| [Tasks 9–10](../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings) | Test nil and false as results and errors, failed shared computed reads, a throwing cleanup, hidden yields, sibling progress, stale resets and a failing fallback. Require zero leaked owners. |
| [Tasks 11–16](../../superpowers/plans/2026-12-18-m1-cards.md#task-12-perigee-core) | Fail layout after rebinding and tap the old row. Require zero actions. Lose an acknowledgement, throw during native staging and after listener installation, rotate during repair and reject a second corrupt snapshot. Verify one repair, bounded bytes and a reachable native exit. |
| [Tasks 18–20](../../superpowers/plans/2026-12-18-m1-cards.md#task-18-worker-execution-and-module-dispatch) | Distinguish pre-dispatch refusal from a committed but unanswered request. Count actual submissions across double taps, UI resets and reauthentication. Saturate workers, revoke a grant mid-stream and fail the diagnostic observer. Inject a synthetic private value and verify zero disclosures. |
| [M2–M4](../../superpowers/specs/2026-12-18-perigee-design.md#milestones-and-exit-gates) | Break and fix a reload, kill after dispatch, switch accounts during backoff and restore with an unresolved write. Verify TalkBack, keyboard and VoiceOver recovery per surface or scene. |

Use deterministic fakes, injected time and controlled completions. The proposed limits are starting policies. No Perigee device, release bridge, crash-loop or performance gate has run.

## Conclusion

Make the first demonstration a button whose command succeeds while its result panel throws. Reopen the panel, rotate the device and check the server-side counter. The acceptance criterion is a usable screen and exactly one observed submission in that fixture. A clean error screen alone cannot prove that the user’s intent survived recovery.

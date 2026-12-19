# Perigee runtime and extensibility

Design recommendation for a new application · December 2026

**Ship one working runtime by default. Let applications compose native services that run independently.** A developer building a first screen should choose neither a task executor nor a thread count. A developer adding peer networking should be able to register a Rust plugin without changing the engine, renderer or scripting runtime. Applications adapt their existing services at registration.

The first public contract worth proving is the ability to finish a request later without parking an engine worker. The most useful Rust optimization is to keep repeated work inside concrete, optimizable loops. These are independent decisions. An extensible plugin API does not require a virtual call for every UI node.

This is a proposal for the [design](../../superpowers/specs/2026-12-18-perigee-design.md), [architecture](../../ARCHITECTURE.md) and [milestones](../../superpowers/plans/2026-12-18-m1-cards.md). The compiler probe below ran on a Mac. The plugin API, runtime comparison and mobile tests remain proposals.

## 1. What a new app gets

| Part | Initial implementation | Who may change it |
|---|---|---|
| UI logic | Strict Luau, one VM per context | Host selects a compatible VM factory at build time. Ship Luau first |
| Engine | One dedicated owner thread per engine, shared by its contexts | Engine controls ordering, admission, deadlines and disposal |
| Driver | Monotonic clock, bounded inbox, wake on input or deadline | Internal production and deterministic test implementations |
| Short jobs | Bounded workers created on demand and shared within a host | Host configures limits. Keep the scheduler private initially |
| Long-lived jobs | Typed clients calling separately owned services | Plugin or app chooses the execution environment |
| Rendering | Native UI thread applying validated batches | Platform adapter and registered components |
| Optional capabilities | Explicit build-time registration and runtime grants | App selects dependencies, policy and session lifetimes |

A minimal Cards application should start no networking runtime, create no service per row and deliver no periodic wakeups while idle without outstanding deadlines. Treat these as testable goals. The default driver needs waiting, wakeups and timeouts. It has no inherent need for sockets, a general futures reactor or a custom work-stealing executor.

~~~text
Native input ──► bounded inbox ──► owner thread ──► validated patch ──► native UI
                      ▲            Luau • signals • layout
                      │                   │
                      │                   ├── short job ──► shared workers
                      │                   └── command ────► service client
                      └────────── owned replies and events ────────┘
~~~

## 2. How much runtime to expose

The planned engine creates, uses and drops the VM on its owning thread. The engine decides which work runs next, limits each turn, and reserves capacity for control messages. A general pool can move a task between threads. Even serial execution on that pool would leave thread affinity unresolved. A dedicated owner receiving messages is also a documented way to integrate thread-local work with Tokio ([Perigee design](../../superpowers/specs/2026-12-18-perigee-design.md#threads-and-isolation), [Tokio LocalSet](https://docs.rs/tokio/latest/tokio/task/struct.LocalSet.html)).

**Iroh's native router needs Tokio context.** The inspected router spawns its accept loop through n0-future, which reexports Tokio's spawn on native platforms. Passing a generic function that polls futures would leave that internal call unresolved. Construct and run the router inside a compatible, actively driven Tokio runtime with I/O and timers. A borrowed Handle neither keeps its runtime alive nor drives a current-thread runtime's I/O by itself. Recheck the exact dependency versions when building the sample ([Iroh router source](https://docs.rs/iroh/latest/src/iroh/protocol.rs.html), [n0-future source](https://docs.rs/n0-future/latest/src/n0_future/task.rs.html), [Tokio spawn](https://docs.rs/tokio/latest/tokio/task/fn.spawn.html), [runtime ownership](https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html), [Handle](https://docs.rs/tokio/latest/tokio/runtime/struct.Handle.html)).

| Approach | What it buys | What it costs Perigee |
|---|---|---|
| Require Tokio everywhere | Straightforward setup for Tokio libraries | Every host inherits that dependency, and the VM still needs a local owner |
| Parameterize the whole engine as `Engine<R>` | Static specialization for one runtime | Runtime bounds spread through the engine and one selection cannot satisfy mixed library assumptions |
| Accept `spawn(BoxFuture)` everywhere | A uniform queue for heterogeneous tasks | Boxing at each submission and no inherent contract for drivers, admission or termination |
| Keep the engine driver fixed and accept service completions | Different executors can coexist behind typed clients | Requires explicit queue, cancellation and shutdown semantics |

Hyper separates executors, timers and I/O. Its executor contract takes a future without returning a cancellation or admission result. Borrow that separation and define only the pieces Perigee consumes ([Hyper runtime](https://docs.rs/hyper/latest/hyper/rt/index.html), [Executor](https://docs.rs/hyper/latest/hyper/rt/trait.Executor.html)). Internally use one synchronous turn over bounded inputs, returning work and the next deadline. The production driver waits for input or the deadline with coordinated wakeups. A test driver steps the same turn with a manual clock, fake services and a step limit. Read a real monotonic clock during execution to enforce budgets. Use wall time for domain timestamps only. Revalidate sessions and connections on resume because suspend accounting varies by platform. Simulated engine time cannot drive a real network runtime ([Rust Instant](https://doc.rust-lang.org/std/time/struct.Instant.html), [Tokio paused time](https://docs.rs/tokio/latest/tokio/time/fn.pause.html)).

### How a turn works

1. Admit bounded work, recording its owner and reserving capacity for the result. Keep control capacity available even if data queues fill.
2. Process shutdown, revocation and expired deadlines promptly. Rotate among ready contexts with bounded work per turn. Maintain order within each ordered stream. Never recursively enter Luau from a callback.
3. Flush affected signal bindings, measure only dirty geometry and produce a validated batch. Wait for neither network I/O nor an acknowledgement on the owner thread.
4. If another turn has work, continue. Otherwise arm the wake mechanism and recheck readiness before sleeping until input or the earliest deadline. Test a producer posting exactly as the owner prepares to sleep.

Start with a standard thread and bounded communication primitives. A cooperative turn budget cannot preempt a stuck native function. Keep native callbacks short, test VM interruption separately and keep native exit controls independent. If profiling shows timer or queue machinery dominates, compare an owner-local Tokio driver using the same traces. Select the simplest implementation meeting latency, idle, size and shutdown requirements. Do not publish an executor interface based on that internal comparison alone.

## 3. Service ownership and the SDK

The [existing module design](../../ARCHITECTURE.md) already has factories, typed schemas, an erased call, opaque handles and subscriptions. **Check whether the worker path alone can represent work completed elsewhere.** If a worker must wait for the result, add a deferred completion path alongside worker jobs. Keep service clients in factory closures. A public service registry can wait until multiple independent integrations require the same discovery or lifecycle machinery.

The following proposed Rust API illustrates the ownership split. Names are sketches. The bridge builds clients once and each module receives an authorized view. A generated handler receives a typed request and returns immediately.

```rust
// Host composition. Runtime types stay inside their respective adapters.
let app = Engine::builder()
    .module(SearchModule::factory(index.client()))
    .module(ChatModule::factory(session.chat_client()))
    .build()?;

// Inside the chat plugin. The engine creates a one-use reply token.
fn send(&self, ctx: &CallContext, msg: SendMessage) -> Result<Reply, Fault> {
    ctx.defer(msg.byte_len(), |reply| {
        self.client.try_submit(ChatCommand::Send { msg, reply })
        // Result<CancelHandle, FullOrClosed>
    })
}
```

The engine reserves global and per-plugin job, byte and completion capacity before calling the short submission closure. The adapter only tries to enqueue. A refusal releases reservations and returns a typed error. An admitted command owns a one-use token that posts a bounded result to the engine mailbox, even if work finishes before submission returns. Delivery runs on a later turn. Dropping an unused token reports failure. Use an independent control path for accounting so an abandoned UI queue cannot prevent cleanup.

**Separate the caller's outcome from the job's actual exit.** The engine settles the caller once, retires delivery before requesting cancellation and checks owner, session generation and grants again before invoking Luau. A timed-out operation still occupies its execution permit until it stops. Late results release remaining accounting without entering the VM. An adapter must explicitly cancel or join its tasks. Dropping an async-task handle cancels polling, dropping a Tokio JoinHandle detaches, and a running Tokio blocking job cannot be aborted ([async-task](https://docs.rs/async-task/latest/async_task/struct.Task.html), [Tokio JoinHandle](https://docs.rs/tokio/latest/tokio/task/struct.JoinHandle.html), [blocking jobs](https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html)). A cancelled send can already have reached its peer. Reconcile ambiguous outcomes before replaying a write.

| Owner | Example | End of ownership |
|---|---|---|
| Host application | Existing runtime or lazily created shared Tokio runtime | Shut down only owned resources after services stop |
| Host session | Iroh endpoint, router, keys and peer policy | Reject new work, invalidate generation, drain and close |
| Pack and context | Authorized client and opaque handles | Revoke access for that context only |
| Component | Message subscription | Unsubscribe once, preserving other consumers |

Prefer an existing host service. Otherwise borrow a compatible runtime with a bounded readiness check, or lazily start a plugin-owned runtime with explicit limits. Avoid one runtime per screen. On logout, retire the session before cancelling, keep secrets in the service and await router shutdown away from the engine and UI. Detach from borrowed services without stopping other clients. Quarantine stalled work and continue charging capacity. A deadline limits waiting, and trusted native code outside the SDK can bypass its quotas ([Iroh shutdown](https://docs.rs/iroh/latest/iroh/protocol/struct.Router.html#method.shutdown), [Tokio shutdown](https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html)).

Keep ordered messages bounded by count and bytes. Preserve duplicates and check each delivery even when batching. Apply backpressure or visibly terminate an overflowing stream. Coalesce complete progress snapshots and keep files behind provider-owned handles. Forward network changes from the host, persist durable intent incrementally and reconcile on resume. Mobile background availability depends on the OS, so continuous listening and a final shutdown callback cannot be assumed ([Iroh Endpoint](https://docs.rs/iroh/latest/iroh/endpoint/struct.Endpoint.html#method.network_change), [Android background work](https://developer.android.com/develop/background-work/background-tasks), [Perigee native integrations](../../ARCHITECTURE.md#native-integrations)).

### Lifecycle contract

Expose readiness, cancellation, terminal failure and shutdown behavior from the first external plugin. Start with factory injection. Add a shared service trait only when independent plugins duplicate the same lifecycle code.

| Transition | Required behavior |
|---|---|
| First use | Start once per declared owner. Bound pending requests and report startup failure to all waiters |
| Two mounts subscribe | Authorize each consumer separately. Never share a Luau handle or VM reference between mounts |
| Rotation | Replace the renderer attachment. Retain live context work when its owner survives |
| One mount closes | Cancel its subscriptions and calls. Preserve other consumers |
| Session ends | Invalidate the generation before requesting cancellation. Reject old tokens even if a new session uses the same name |
| Service faults | Fail outstanding callers once. Keep unrelated services usable. Restart only under an explicit policy |
| Host exits | Stop admission, close owned services, then release owned runtime resources. Never join on the UI thread |

Choose the first terminal outcome on the owner thread. A queued reply still requires live authorization when consumed. A separate completion or job guard reports actual exit even when a caller timed out. A full queue should return an overload error promptly. Do not let a failed plugin consume the entire host budget. Track active jobs, queued bytes, outstanding results, subscriber backlog and retained resources against both owner and host limits. Use the [memory report](Memory%20and%20performance%20budgets%20for%20Perigee.md) for measurement methodology and the [recovery report](Error%20handling%20and%20recovery%20for%20Perigee.md) for failure ownership.

### A concrete Iroh integration

Compile Iroh into an optional Rust plugin. The application supplies a session identity and peer authorization policy. The plugin creates its router on an active compatible runtime and gives each context an authorized client. Expose small typed operations such as send, watch connection state and subscribe to messages. Keep protocol negotiation, keys and sockets in the service.

Use a latest-value subscription for connection status and an ordered subscription for received messages. If the consumer falls behind, signal a gap and let the application reconcile from durable history where available. An ordered local queue does not guarantee exactly-once delivery over a network. For file transfers, return an opaque resource handle and bounded progress updates. A renderer may consume a compatible resource through an authorized provider. Do not copy an entire file through script values.

A fresh app can choose a plugin-owned runtime. An app already using Tokio can lend a suitable handle and retain shutdown responsibility. Neither option changes the Luau import. A native plugin is trusted code within the process. Admission and accounting govern SDK operations and cannot forcibly contain arbitrary native allocations or crashes.

## 4. Rust can remove dispatch inside the loop

**Use generic registration returning the same builder type, then erase the provider once.** Keep the existing boxed module at open and a generated match on typed operation IDs inside the plugin. Use closed enums for engine-owned commands and finite states. A central enum listing every third-party provider would force an engine change to add one. Keep layout loops, patch construction, signal comparisons and protocol parsing concrete or narrowly generic. Move large type-independent code into shared functions to limit compilation and binary growth from specialization ([Rust compiler guide](https://rustc-dev-guide.rust-lang.org/backend/monomorph.html)).

A borrowed trait object permits indirect calls without a heap allocation for the borrow. Boxing a future is a separate decision. Rust's dyn compatibility rules preclude ordinary dispatchable async methods on a trait object. Keep futures concrete inside adapters and box only where a heterogeneous task queue actually requires it ([trait objects](https://doc.rust-lang.org/reference/types/trait-object.html), [dyn compatibility](https://doc.rust-lang.org/reference/items/traits.html#dyn-compatibility), [BoxFuture](https://docs.rs/futures-core/latest/futures_core/future/type.BoxFuture.html)).

### Reproducible compiler probe

Save the following as `probe.rs` in an empty directory and run `rustc --edition=2024 --crate-type=lib -O --emit=asm probe.rs`. Inspect the four symbols and the implementation of Batch in `probe.s`.

```rust
pub trait Map { fn apply(&self, x: u32) -> u32; }
pub struct Plus;
impl Map for Plus {
    fn apply(&self, x: u32) -> u32 { x.wrapping_add(1) }
}
fn run<M: Map + ?Sized>(m: &M, xs: &mut [u32]) {
    for x in xs { *x = m.apply(*x) }
}
#[unsafe(no_mangle)]
pub fn direct(xs: &mut [u32]) {
    for x in xs { *x = x.wrapping_add(1) }
}
#[unsafe(no_mangle)]
pub fn generic(xs: &mut [u32]) { run(&Plus, xs) }
#[unsafe(no_mangle)]
pub fn erased(m: &dyn Map, xs: &mut [u32]) { run(m, xs) }
pub trait Batch { fn process(&self, xs: &mut [u32]); }
impl Batch for Plus {
    fn process(&self, xs: &mut [u32]) { run(self, xs) }
}
#[unsafe(no_mangle)]
pub fn batched(m: &dyn Batch, xs: &mut [u32]) { m.process(xs) }
```
The following comparison uses Apple assembly labels and normalizes local label numbers.
```python
from pathlib import Path
import re
s = Path("probe.s").read_text()
def body(name):
    return re.sub("LBB[0-9]+_", "LBB_", s.split("_"+name+":\n")[1].split(".cfi_endproc")[0])
print(body("direct")==body("generic"))  # True
```

On aarch64-apple-darwin with rustc 1.100.1 (20ddd0171) and LLVM 23.1.5, **direct and generic emitted identical normalized bodies**, including SIMD `add.4s`. The erased loop retained `blr x21` per element. The batched wrapper used one indirect tail branch, `br x4`, while the provider vectorized its concrete loop. All dynamic calls in this probe borrowed their receiver. This isolates dispatch from allocation.

For a ready batch of 200 items, let the provider process the slice in one call. Never delay a tap just to fill a batch. The probe establishes a code-generation result for this arithmetic loop only. Visibility, LTO and target architecture can change it. It gives no mobile latency, allocation or battery measurements.

### Where static specialization pays for itself

Use small generic functions when the compiler can see a concrete implementation. Prefer slices and borrowed views while a batch is processed synchronously. Move owned buffers across threads and hold their memory charge until the last user releases them. Shared ownership can avoid copies but still carries reference-counting and retention costs. Keep a stable transport representation at the native boundary and specialize inside the Rust adapter.

Measure release size and build time as well as instruction count. Generic registration can return an ordinary builder. Avoid a public engine type with a parameter for every installed service. Use optional plugin crates so an application can omit whole dependency trees. Removing an unused registration at runtime alone does not prove the binary excluded the library.

## 5. Apply customization where ownership actually varies

The [architecture](../../ARCHITECTURE.md) already separates several providers from their consumers. The useful design question is which behavior an application can replace without weakening a guarantee other components depend on.

| Area | Allow customization | Keep under Perigee control |
|---|---|---|
| Time and execution | Paired clock and wake driver internally, external service clients, fake submissions | Ordering, turn budgets, admission and control progress |
| Scripting | VM factory behind a private interface, Luau first | Owner-thread creation, use and destruction, capability checks |
| Rendering and measurement | Native components, font resolution, theme providers and batch measurement | Shared measurement inputs, geometry ownership, invalidation and atomic patch validation |
| Data and assets | App repositories, storage policy, blob providers and pack sources | Handle lifetimes, access checks, pack verification and immutable activation |
| Observability | Optional sinks and profilers | Redaction, bounded delivery and isolation of stalled observers |
| Layout | Keep Taffy private until a second backend demonstrates a requirement | Consistent constraints, convergence limits and placement semantics |

A test driver is enough reason to separate time from scheduling now. A public worker executor needs a stronger case. Require two hosts that genuinely need to submit Perigee's own worker jobs and measure the resources saved before stabilizing that API. The ability to call an existing database, networking or app service alone does not require it.

### How to decide whether to expose a new customization point

* **Use configuration** when only values vary, such as queue capacity, theme tokens or enabled modules.
* **Use an injected provider** when applications supply different behavior under one verifiable contract, such as pack sources or font resolution.
* **Use a plugin** for independently shipped capabilities with their own dependencies and lifecycle.
* **Keep a private adapter** when replacing a dependency is an engine maintenance decision. For example, preserve the ability to replace Taffy without promising arbitrary layout semantics to every pack.
* **Keep a guarantee fixed** when overriding it would invalidate another subsystem's assumptions. Examples include grant checks, event ordering, verified bundle activation and renderer revision validation.

For every public extension require a sample outside the workspace, a conformance test, a bounded failure path and a minimal build that omits it. Keep SDK contracts typed. A scripting extension should use the same generated declarations and runtime schema checks as a built-in.

## 6. Validation and decision gates

At M0, run the same recorded traces through the default and simulated drivers. Exercise equal deadlines, wall-clock rollback, shutdown, wakeup races, a full queue, cancellation racing completion and a permanently stalled job. Require owner-thread VM initialization and destruction, one terminal caller outcome, no delivery after revocation, no premature permit release and continued control progress. Test wakeups and runtime shutdown separately on real threads.

At M1, use the 200-card workload to compare concrete loops, per-item dispatch and one call per ready batch on target release builds. Record compilation time, linked text size, allocations, frame latency, queue depth and idle thread count. Compare a minimal host and a plugin host independently with `cargo tree -e features`. Cargo unifies dependency features in common builds, so verify the minimal build actually excludes Iroh and identify any independent Tokio dependency ([Cargo features](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification)).

At M1.5, use a fake service with local search on ordinary workers and two chat mounts. In the optional Iroh experiment, repeat with a shared router. Overlap search and send, rotate, detach one mount, revoke the other and replace the session before an old success arrives. Require continued search progress, zero cross-session deliveries, no duplicate send, no leaked subscription and a still-usable borrowed runtime. Stall the router and stop a borrowed runtime early in separate tests. Run deterministic fakes in CI and a real two-peer smoke test separately. Repeat lifecycle tests on iOS when its host exists. These are proposed acceptance tests. No integrated mobile run has been performed.

At M2 test navigation, reload and restoration without resubmitting commands. At M3 test session replacement, memory pressure, interrupted writes and process recreation. At M4 repeat lifecycle checks on iOS. Separate simulator correctness evidence from device performance claims.

| Question | Evidence needed before changing the default |
|---|---|
| Should the engine depend on Tokio? | Compare identical traces on a simple owner driver and an owner-local Tokio driver. Include startup, idle wakeups, timer jitter, binary cost and shutdown |
| Should apps replace the worker pool? | Demonstrate duplicated resources in independent hosts and pass admission, cancellation and starvation tests with a replacement |
| Should the SDK add a service registry? | Show repeated lifecycle or discovery code across independent plugins that factory injection cannot handle cleanly |
| Should an inner loop use dynamic dispatch? | Compare per-item and batch dispatch in optimized target builds, including code size and frame latency |
| Should another VM or layout backend ship? | Demonstrate a concrete product requirement and pass the same conformance suite without weakening guarantees |

## Recommendation

Build the owner loop, deterministic driver and bounded reply path first. Prove them with a small application that ships without networking and a separate sample that adds a long-lived network service through the public SDK. Keep runtime selection local to the code that needs it. Promote additional interfaces only when the samples expose a specific limitation.

# Runtime customization and host integration

## What can vitapmate host today?

### Takeaway
Keep the VM driver on Perigee's dedicated thread. Reuse vitapmate's existing domain operations through a narrow host adapter and let the app keep its executor private.

### Cited Findings
- The spec requires engine-local VM construction, use and drop, bounded turns, capacity for control messages, and workers posting owned results. [Perigee design](../../../superpowers/specs/2026-12-18-perigee-design.md#threads-and-isolation)
- Runtime is crate-private, isolated per instance and starts one async-executor worker by default. Spawn requires Send + 'static futures and outputs, and adds flow tracing. Runtime destruction joins other worker threads. [runtime.rs:22](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-core/src/runtime.rs#L22), [runtime.rs:237](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-core/src/runtime.rs#L237), [runtime.rs:371](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-core/src/runtime.rs#L371)
- Its crate-private Clock exposes Unix milliseconds and boxed sleeps. ManualClock models wall jumps separately from timer ticks. The simulated executor is test-only, zero-worker, and offers one-step, drain, advance-and-drain operations. [clock](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-core/src/runtime.rs#L50), [simulation](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-core/src/runtime.rs#L300), [manual clock](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-core/src/runtime.rs#L408)
- Existing script code starts a dedicated vmate-screens thread with an unbounded std mpsc channel. A page fetch is spawned on the app executor with a flow, the watch holds its task, and a completion is sent to the screen thread. [driver](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-core/src/script_runtime.rs#L473), [fetch](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-core/src/script_runtime.rs#L1156)

### Inferences
- Mirror the separation with bounded queues. A registered attendance module submits a typed request carrying flow and owner identity, the host schedules through an app-owned API, and an owned completion re-enters the engine queue. If needed add a scoped command facade inside vmate-core without exposing its runtime or introducing a Perigee dependency. Do not submit blocking plugin work there, since one blocked thread would stall unrelated app tasks.
- Avoid claiming Engine::with_runtime(vmate_runtime) works today. The runtime and test helpers are inaccessible externally, the clock lacks a public monotonic read and Send jobs cannot own the local VM. Use separate Perigee test doubles. Keep OS thread joins and final runtime ownership away from UI and engine threads.

### Gaps
- No integrated Perigee implementation, public adapter, starvation measurements or mobile cost data were verified. An M1.5 sample should prove overlapping page refresh, cancelling a mount, preserving sync progress, and rejecting a late response after session replacement.

## How much of execution should be pluggable?

### Takeaway
Keep one owner-thread driver and engine scheduling policy. Inject only capabilities that have a concrete alternate implementation. A universal async executor is neither required for plugins nor sufficient for lifecycle correctness.

### Cited Findings
- Hyper separates executor, timer and I/O abstractions. Its generic Executor accepts a future without a returned cancellation or admission result. [hyper runtime](https://docs.rs/hyper/latest/hyper/rt/index.html), [Executor](https://docs.rs/hyper/latest/hyper/rt/trait.Executor.html)
- Tokio LocalSet hosts non-Send tasks on one thread and documents communicating with a dedicated owner via channels. A current-thread runtime's Handle::block_on alone cannot drive timer or I/O drivers. [LocalSet](https://docs.rs/tokio/latest/tokio/task/struct.LocalSet.html), [Handle](https://docs.rs/tokio/latest/tokio/runtime/struct.Handle.html)
- Dropping async_task::Task cancels future polling, whereas dropping Tokio JoinHandle detaches. Once running, spawn_blocking cannot be aborted, even if shutdown stops waiting. [async-task](https://docs.rs/async-task/latest/async_task/struct.Task.html), [JoinHandle](https://docs.rs/tokio/latest/tokio/task/struct.JoinHandle.html), [spawn_blocking](https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html)
- Rust Instant is monotonic with unspecified system suspend accounting. Tokio's paused time is specific to the current-thread runtime and can auto-advance on idle. [Instant](https://doc.rust-lang.org/std/time/struct.Instant.html), [pause](https://docs.rs/tokio/latest/tokio/time/fn.pause.html)
- Perigee already requires charging timed-out native jobs until actual return and retiring delivery tokens before cancellation. [architecture](../../../ARCHITECTURE.md#failure-containment), [completions](../../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust)

### Inferences
- Compare a fixed driver plus external service adapters (recommended), a fully fixed runtime (simple but forces unrelated plugin dependency choices), broad generic Engine<R> (can specialize but propagates executor requirements, lacks a solution for mixed dependencies or affinity), and erased spawn(BoxFuture) (heterogeneous but incurs boxing and hides blocking and cancellation semantics). Borrow hyper's separation, add explicit admission and completion contracts, skip generic I/O unless Perigee itself handles I/O.
- Start with a synchronous internal engine.turn(now, bounded_inputs) returning scheduled work and next deadline. Production waits for input or earliest deadline with coordinated queue wakeups. The simulator drives the same turn and a fake submission queue with explicit step limits. Use monotonic elapsed time for budgets, wall time only for domain timestamps. Define suspend policy explicitly on resume e.g. revalidate protected state and connections before use. Keep real enforcement clocks outside script control. Do not assume simulated ticks also drive external network runtimes.
- Suggested host contract at a coarse boundary is try_submit(owned_job, completion_sink) -> Result<CancelHandle, FullOrClosed>. Reserve global and per-plugin job/byte permits before admission. Return immediately, never invoke user work inline, queue a terminal completion exactly once for admitted work including failure or cancellation, and reserve a path to release accounting even if the UI consumer vanishes. Cancellation first revokes delivery, requests cooperative stop, and retains occupied permits until actual exit. A late completion frees accounting without re-entering Luau. A borrowed runtime stays host-owned and must be actively driven until jobs stop. A service owning its own runtime drains it off-thread. Do not promise forced shutdown or preemption.
- Test both adapters against identical recorded traces covering submit-full, shutdown, completion/cancel race, equal-deadline ordering, control progress under saturation, stale completion, wall-clock rollback, suspended host, never-returning job, and owner-thread VM initialization failure and destruction. Include separate real-runtime tests for wakeup races, driver shutdown and stalled plugin isolation.

### Gaps
- Whether public worker injection saves enough threads to justify a public trait remains unmeasured. Keep the worker interface internal until two distinct host integrations demonstrate the need. Trusted native plugins can exceed declared budgets outside engine-mediated paths.

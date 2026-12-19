# Long lived native services and extension boundaries

## Which runtime does Iroh need and who owns it?

### Takeaway
A runtime-neutral engine can host a runtime-specific plugin. For Iroh on mobile, connect a typed service client to an actively driven Tokio runtime. A generic executor alone cannot satisfy the router.

### Cited Findings
- The router imports n0_future::task and spawns its accept loop with task::spawn. On native targets this reexports tokio::spawn, which requires Tokio context. This chain is stronger evidence than Tokio examples. [Iroh protocol source, lines 51–53 and 625](https://docs.rs/iroh/latest/src/iroh/protocol.rs.html) [n0-future native dispatch](https://docs.rs/n0-future/latest/src/n0_future/task.rs.html) [Tokio spawn](https://docs.rs/tokio/latest/tokio/task/fn.spawn.html).
- A Tokio Handle does not keep the runtime alive. Arc<Runtime> does. On current-thread runtimes, Handle::block_on alone cannot drive I/O and timers. Runtime shutdown may wait indefinitely for blocking jobs. Timeout frees the waiting caller while remaining work can continue. [Runtime](https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html) [Handle](https://docs.rs/tokio/latest/tokio/runtime/struct.Handle.html).
- Awaiting Router::shutdown closes handlers and the endpoint. Endpoint::close performs best-effort peer notification that can take seconds. Endpoint::network_change supports forwarding Android connectivity events from platform code. [Router](https://docs.rs/iroh/latest/iroh/protocol/struct.Router.html#method.shutdown) [Endpoint](https://docs.rs/iroh/latest/iroh/endpoint/struct.Endpoint.html#method.network_change).
- Android restricts background starts and some foreground service durations. Perigee already assigns OS availability, expiration and background scheduling to the host. [Android guidance](https://developer.android.com/develop/background-work/background-tasks) [Android timeouts](https://developer.android.com/develop/background-work/services/fgs/timeout) [Host integration](../../../ARCHITECTURE.md#native-integrations).

### Inferences
- Keep runtime, service, and subscription lifetimes independent. Prefer a bridge-injected client of an existing host service. Otherwise construct a plugin-owned service inside a host-supplied compatible running Handle, or lazily start one bounded runtime with I/O and time enabled per app when needed. Validate driver progress with a bounded readiness handshake before accepting use. Avoid blocking either UI or VM. Engine simulation fakes the service boundary and cannot control arbitrary Tokio driver time.
- Example ownership chain: host runtime → session endpoint/router → pack-specific module client → component subscription. Keep private keys and connection authorization inside the service. Register closures or factories capturing a typed bounded sender. Keep actual runtime types out of SDK and FFI. No universal service registry until several plugins establish repeated requirements.
- Revoke a pack by invalidating only its leases. On session close atomically reject admissions, retire generation before cancellation, drop pending deliveries, recheck authorization before protected work, cancel and drain owned tasks, await router shutdown off-engine, then release only owned runtimes. Borrowed service users detach. Host must stop borrowed runtime last. A deadline ends waiting, never proves termination. Quarantine stuck work and keep charging outstanding slots until exit. Prevent duplicate owners. Never assume a cancelled send did not commit.
- On mobile forward lifecycle and network callbacks through host hooks. Save durable intent incrementally, reconcile on resume, assume no shutdown callback on kill. Do not promise uninterrupted background connections. Bound queued bytes and counts before enqueue, concurrent connections, transfer buffers, service work and result delivery, preserve control capacity. Backpressure or explicitly fail ordered streams. Coalesce progress. Keep large file bytes behind provider-owned handles.
- Test with two mounts sharing one router, detach one, revoke the other during send, switch accounts with late success, rotate, simulate a stalled endpoint and borrowed runtime stopping early. Verify no delivery across generations, no leaked subscribers, no duplicate submission, unaffected sibling progress and runtime still usable after the plugin detaches. Add a separate real two-peer smoke test outside deterministic CI.

### Gaps
- No actual mobile integration, battery, throughput or binary-size measurements. Recheck pinned versions at implementation. Trusted native code can ignore quotas outside the engine. This model bounds SDK traffic, not arbitrary native execution.

## Where else should Perigee allow customization?

### Takeaway
Reuse existing factories, descriptors and host composition. Make the missing async completion boundary explicit before introducing a general service trait.

### Cited Findings
- VM creation and destruction are engine-thread local. The bridge selects plugins. Perigee already defines modules, components, host services, observers and bundle providers, alongside bounded workers, opaque handles and generation-checked replies. [Architecture, lines 78–131 and 228–338](../../../ARCHITECTURE.md).
- App repositories own persisted data and pending writes. Measurement uses distinct host and layout contracts. A batch must validate before committing. [Design, lines 170–176, 243, 394–407, 443–458](../../../superpowers/specs/2026-12-18-perigee-design.md).

### Inferences
- Inspect WorkerJob semantics. If it must occupy a worker until completion, add a safe SDK operation for reserving capacity and obtaining a one-shot reply token with cancellation and deadline. On admission failure return typed overload. Dropping an unused token signals failure. A token delivers owned bounded values to the mailbox, never script callbacks. Preserve ordering and grant checks. Test with external plugin and fake provider before freezing public API.
- Customize clock and timer wake together, worker submission, VM factory, generated native components, font and theme resolution, account repositories, bundle source/cache and telemetry sinks. Keep engine ordering, thread affinity, resource identity, permission enforcement, batch validation, pack verification, quota accounting and layout invalidation rules mandatory. Keep Taffy private until a second backend proves a public layout interface. Avoid multiplying Engine type parameters over every subsystem.
- Use typed concrete senders and data inside plugins. Erase once per module boundary. Avoid boxed per-packet futures crossing into script. Gate optional dependencies in the plugin or app bridge. Check that a minimal sample without Iroh adds no Iroh dependency or runtime thread and compare release size on each platform.

### Gaps
- Planning documents cannot establish whether WorkerJob already accommodates deferred delivery. No engine implementation tested.

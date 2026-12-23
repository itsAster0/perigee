# Perigee architecture and modularity rules

This is the rulebook for keeping Perigee modular. The [design](superpowers/specs/2026-12-18-perigee-design.md)
says what Perigee is. This file says how the code is split, how apps plug features in, and which rules
keep it that way.

**Perigee owns the mechanisms and guarantees. Everything app-specific must be possible through
public APIs. First-party and third-party extensions have equal access.**

- **The engine** owns execution, scheduling, lifecycle, layout and transaction consistency. It
  enforces isolation and capability checks regardless of which plugins the app chooses.
- **The SDK** exposes extension points that preserve those guarantees.
- **Plugins** implement features, integrations and policies, such as an HTML parser or a bundle provider.
- **The app** chooses, configures and composes plugins in its bridge crate.

For example, a provider can choose a bundle for a user. The engine still requires a verified,
immutable snapshot before mounting it.

Design for a new application first. Keep the default host complete and small. Treat older
implementations as experiments to learn from. Consuming applications own any adaptation.

## Release composition

Generate one deterministic selection manifest for each application and target before building.
Start from host choices, renderer, control providers, entry points and all supported packs.
Follow literal imports transitively, including conditional branches. Declare host-selectable
providers explicitly. Reject nonliteral imports and unresolved requirements. Keep required capabilities across
the supported pack set. Include optional integrations only when selected and verify declared
fallbacks. Selection determines availability. Runtime grants still authorize each use.

- Generate dependency selection, registration, codecs, platform bindings, narrow keep rules,
  startup hooks, permissions and assets from the same manifest. Record a reason for each
  inclusion. Reuse the component registry and schema generator. Keep separate packages for
  optional integrations. A runtime flag alone cannot remove reachable code.
- Build analyzers, generators and type stubs on the development machine. Exclude the inspector,
  reload transport, verbose tracing and test harnesses from production. Use separate instrumented
  builds for detailed traces. Verify costs in the shipping build. Retain minimal safe diagnostics.
- Begin with workspace release `opt-level = 3`, `lto = "thin"` and 16 codegen units. Inspect
  C++ flags independently. Preserve unwinding where recovery requires it and checked
  arithmetic at every size boundary. Archive matching symbols privately before stripping.
- Default to interpreted Luau, optimization 1 and debug 1. Ship source-only packs. Keep the
  compiler with the VM. Compile ahead on a background thread once the engine starts and once a
  bundle is accepted, and on demand what isn't ready. All contexts of an engine share the code of
  the verified bundle in use. Never accept pack bytecode. Gate persistent caches on verified origin,
  integrity, source identity, compiler version and flags, and keep them in a folder that only the
  app can write. Read them where the bundle loads, never on the engine thread. Native codegen
  stays opt-in.
- Share validation and decoding code. Keep generic registration small and use concrete hot
  loops with coarse dispatch. Measure shared extension machinery against direct code. Charge
  linked bytes to selected integrations even when idle. Defer work until use and document
  required startup hooks. See the [release probes](research/reports/Release%20optimization%20for%20Perigee.md).

## Lessons from earlier script engines

These come from building an app-specific Luau engine before Perigee. The rules below encode them.

**Keep:**
- **Sandbox and budgets:** a VM memory limit, an instruction budget per call, source-only packs and
  path validation.
- **Opaque handles:** privileged resources reach Lua as values it can hold and pass back but never
  read or print.
- **Host-supplied context:** logs get their attribution and time from the host, never from the script.
- **Bounded conversions:** large results are built step by step, so one big input can't overflow the
  VM stack.

**Avoid:**
- **An engine that depends on an app's domain.** If the engine needs one app's parser or protocol,
  it can't serve a second app.
- **Hard-coded globals installed by the engine.** Each new feature then means editing the engine.
- **One boolean per capability.** Use named grants that modules declare and packs request.
- **App protocols and state machines inside the engine.**
- **A closed enum of high-level UI nodes.** Each new widget becomes an engine change.
- **VM types in every host function.** It ties every feature to one VM library and blocks changing
  the language.

## Layers

```
        app bridge crate (the composition root, one per app)
        links perigee-ffi + perigee-luau + the extensions the app chose
              │                         │
              ▼                         ▼
        perigee-ffi              app extension crates (outside Perigee)
              │                  e.g. myapp-html, myapp-storage
              ▼                         │ depend only on
        perigee-core                    ▼
   ┌────┬─────┼──────┬────────┐     perigee-sdk  (extension contracts)
   ▼    ▼     ▼      ▼        ▼         │
  vm   pack   ui   layout   sdk         ▼
   └────┴─────┴──────┴──────────► perigee-types (data only)

perigee-luau: implements perigee-vm with mlua; linked only by final consumers (bridge, cli, tests)
android/ (Kotlin), ios/ (Swift): renderers and hosts; never in Rust crates
```

The table lists permitted production edges between Perigee crates and the owners of restricted
libraries. Test targets may use `perigee-test`. Integration harnesses can link concrete backends
without adding them to the production graph. Check those edges separately.

| Crate | May depend on | Owns | Must not know about |
|---|---|---|---|
| `perigee-types` | `serde` | IDs, schemas, geometry, env, events, revisions, wire records | Every other Perigee crate, `mlua`, Taffy |
| `perigee-sdk` | `types` | Public contracts for plugins, component specs, bundle providers, observers, modules, subscriptions and host services | The engine loop, `mlua`, Taffy, BoltFFI |
| `perigee-vm` | `types`, `sdk` | `VmFactory`, `ScriptVm` and `Host` ports | Luau. A fake VM must build without it |
| `perigee-luau` | `vm`, `sdk`, `types`, `mlua` | Compilation, sandbox, imports, value conversion | UI tree internals, layout, platforms |
| `perigee-pack` | `types`, `sdk` | Content hashes, bounded local reads, compatibility checks and verified snapshots | `mlua`, UI, layout, network |
| `perigee-builtins` | `sdk`, `types` | Built-in component descriptors, validators and bundled asset provider | Core, pack implementation, VM, layout, FFI |
| `perigee-ui` | `types` | Validated tree transactions, owner IDs, op production | `mlua`, Taffy, platforms |
| `perigee-layout` | `types` | The persistent Taffy tree, measurement classes, snapping, cache | `mlua`, platforms. Taffy stays private |
| `perigee-core` | `vm`, `sdk`, `types`, `pack`, `ui`, `layout`, `rustix` | The engine loop, mailboxes, grants, disposal, registries | Luau (it takes a `VmFactory`), Kotlin, Swift |
| `perigee-ffi` | `core`, `types`, `boltffi` | Thin exports, generated conversions, the only `unsafe` | App features, a global engine singleton |
| `perigee-cli` | `core`, `luau`, `pack`, `types`, `builtins`, `sdk` | `generate`, `check`, `test`, `dev` | App features |
| `perigee-plugin-*` (later, optional) | `sdk`, `types` | First-party plugins such as channels, delta transfer and signing, built exactly like third-party ones | Every other Perigee crate |
| `perigee-test` | `types`, `sdk`, `vm` | Fakes: `FakeMeasurer`, `ManualClock`, `RecordingHost`, `FakeVm`, local bundle fixtures | Dev-dependency only, never in a production graph |

**The app's bridge crate is the composition root.** Rust extensions can't be added from Kotlin to a
prebuilt library. So each app builds its own native library: a small bridge crate that links
`perigee-ffi`, `perigee-luau` and the extensions it chose, and exports one constructor. The sample
app does this in `samples/cards/bridge/`. Perigee never ships a prebuilt engine with a private default
setup, and no Rust trait objects or pointers cross between separately loaded libraries.
Test app and engine exports in one library. Once the bridge pattern repeats, consider generating
the bridge from the app's plugin list while retaining hand-written composition as an option.

## Execution and ownership

A **pack** distributes files. An **execution context** owns a VM, budgets, grants and a failure
boundary. A **surface** is a rendered tree with a mount generation. A pack update, a VM restart and
an activity recreation are distinct operations. A renderer attachment identifies the current
native consumer of a surface. Replacing that consumer invalidates its callbacks even if the mount
survives. A binding generation identifies a handler and its data within a mount. Rebinding changes
it even if the node survives.

Pass a `Send + Sync` VM factory into the engine. Construct, run and drop each VM on its engine thread,
including during reload and failed initialization. Only commands and owned data cross threads.
Start with one trusted context per mount. Sharing later requires compatible trust and grant policies.
Separate different trust domains into different VMs and restrict cross-context messages to validated
data. Native plugins run with app privileges. The script sandbox cannot contain arbitrary native code.

The platform UI thread owns rendering, scrolling, gestures and editing. It never waits for Lua.
The engine schedules ready work fairly with bounded turns, reserves capacity for control messages
and prioritizes cancellation and disposal. Each plugin has queue, byte and work limits. Post
observer notifications through bounded queues. Drop or coalesce telemetry before delaying the UI.
A deadline can discard a late result but cannot preempt a blocking native function.

### Engine driver

Use one private scheduling turn for the default owner thread and deterministic test driver.
Process shutdown, revocation and expired deadlines promptly. Rotate fairly among ready
contexts, preserve stream order and flush dirty bindings before layout. Never wait on an
external job or renderer acknowledgement. Arm the wakeup and recheck readiness before sleeping
until the next input or deadline. Limit each turn by the engine thread's CPU time, with a longer
elapsed monotonic limit as a backstop. Both are host-configurable. Keep wall time
for application timestamps. Revalidate sessions after resume.

Use concrete types inside hot loops and dispatch once per operation or batch at extension
boundaries. Keep the driver, worker pool, Taffy internals, graph and allocator private. Require
measured benefit and two independent host needs before publishing a worker executor. Keep
runtime-specific adapters in optional packages. See [runtime evidence](research/reports/Perigee%20runtime%20and%20extensibility.md).

### Resource accounting

Expose validated limits through the host SDK. Rust shares admission across engines in the
same host. Subdivide capacity before creating another engine so multiplying engines cannot
multiply the host allowance. Reserve each VM ceiling logically at creation and return it
after destruction. The [Cards trials](research/reports/Memory%20and%20performance%20budgets%20for%20Perigee.md)
start with these configurable limits. Enforce the first applicable limit reached. The time limits of
a turn may change between two turns through `Limits::live_turns`. All others stay for the life of the
host, since capacity is already divided.

| Owner | Initial allowance | At capacity |
|---|---|---|
| Host | 32 MiB total VM ceilings, up to two UI contexts and one headless | Defer or refuse creation before replacing a healthy mount |
| Context | 12 MiB UI or 8 MiB headless heap | Record hard denial outside Luau and retire the affected context |
| Script turn | `turn_ms` 250 ms of CPU time, `turn_elapsed_ms` 2,000 ms in all. At most 5,000 and 30,000 | Stop the script, which can't catch it, and retire the context |
| Surface | 64 data messages or 256 KiB | Coalesce replaceable state, refuse ordered work before acceptance |
| Engine | 1 MiB queued data, 16 separate control slots | Preserve persistent disposal and cancellation flags even when full |
| Engine repair | One in flight per surface, 2 MiB shared wire buffers | Keep a dirty marker while waiting, route oversized repair to native recovery |
| Engine text cache | 1,024 entries or 2 MiB estimated retention | Evict obsolete metric generations then least recently used entries |
| Android text layout cache | 768 fixed-width, 768 natural-width and 384 minimum-width entries, or 1 MiB estimated in all | Evict the least recently used entry, skip results larger than their share |
| Native view pools & text shaping | Bounded per-control `recycleLimit`; port-owned idle-expiring shaping workers (capped at 5) | Discard excess detached views; clear pools on surface clear and shut down workers on port close or idle timeout |
| Worker pool | Four shared running jobs, two per plugin | Bound queued requests and results by count and bytes, charge until actual return |

- Reserve before accepting, copying or decoding. Check arithmetic, dimensions, depth, node
  count and scratch bounds. Size these last limits from valid fixtures before opening packs
  to external input. The pack byte cap alone cannot bound the expanded tree.
- Charge backing capacity once per distinct allocation. Transfer ownership on moves and count
  simultaneous copies, waiting producers, staged trees, bridge buffers, compiler scratch,
  decoded assets and retained results. A timeout or a cleared vector may release no memory.
  Track current and peak bytes, refusals, evictions and live handles per owner. Label estimates
  and measure process memory separately to expose opaque native, graphics and plugin costs.
- Stop prefetch and drop unpinned caches when hidden. On backgrounding or memory warnings
  shed inactive reconstructible views and decoded assets, lower concurrency and refill on
  demand. Preserve active editors, drafts and durable operations. Purge revoked data immediately.
- Dispose descendants child-first. Release callback roots, subscriptions, jobs and native
  handles explicitly. Retire delivery rights immediately and account for late workers until
  completion. Drop a wholly owned layout tree and retire the VM on its engine thread.
- Use automatic incremental GC. Avoid forced full collections on input and idle GC timers.
  Require profiling evidence before tuning collection, adding pools or replacing allocators.

### Failure containment

- Rust records hard budget exhaustion outside script control. Keep the budget exhausted,
  revoke delivery tokens, reject further host calls and discard pending output even on an
  apparent success. Bypass script recovery and retire the context. Release host resources
  independently. Drop the VM on its owner thread once control returns.
- Test return of control separately from rejection of output. Never join from the UI thread,
  free an executing VM from another thread or start unbounded replacements. Shared-process
  plugins can block indefinitely. Charge a running job until it returns, even after timeout.
  Bound slots and bytes globally and per plugin. Reserve capacity for unrelated work and control.
- Contain a worker panic locally only if all mutated state was private and disposable. Retire a
  suspect plugin instance. Discard the engine and its mounts if shared engine state is suspect.
  Check the linked release panic strategy and callback conversions in both directions.

### Renderer recovery

- Validate identity, lengths, schemas and protocol before publication. Drop retired traffic.
  Reject incompatible messages without success acknowledgement or same-input retry. On a
  recoverable gap, pause deltas and coalesce requests into one authoritative snapshot for
  the current attachment and last good revision. Reconcile the last committed revision when
  the UI resumes. A replacement attachment always starts with a full snapshot.
- If native state may be partially applied, disable input and retire that attachment. Spend
  the same repair allowance on a fresh renderer only when the tree and contract remain sound.
  An invalid repair snapshot, timeout or failed repair leads to native recovery.
- Track the repair allowance on the mount across rotations. Close an incident only after
  validated publication and resumed progress. Bound recurrent incidents over a rolling window
  with the injected clock. Calibrate deadlines and limits from release traces including slow
  measurement and stalls. Never replay an action to reconstruct state.

### Reactive graph

Keep the graph in `lua/std` on the engine thread. Apply the [ownership model](superpowers/specs/2026-12-18-perigee-design.md#state-ownership)
to each feature. The Luau standard library supplies six primitives.

| Primitive | Contract |
|---|---|
| `signal(initial)` | Return `get, set`. Read with `get()`. Require exactly one argument to `set`. Explicit `set(nil)` clears a nullable value. Use raw equality. Replace changed tables along the entire modified path. |
| `computed(fn)` | Pure lazy getter. Cache its result. Reject writes, effect creation and recursive reads while deriving. |
| `effect(fn)` | Track reads on each run. Give each execution a child scope. Dispose that scope before rerunning or retiring the effect. |
| `batch(fn)` | Writes are visible immediately. Defer effects, including first runs, until the outer synchronous batch exits. |
| `untrack(fn)` | Suppress dependency collection while preserving the current owner and purity restrictions. |
| `on_cleanup(fn)` | Register once with the current scope. Run untracked exactly once when that scope ends. |

Bind the pair to locals before forwarding either function. Annotate empty state, for example
`local selected, setSelected = signal(nil :: string?)`. Luau can accept a missing argument for
a nullable parameter, so check setter arity before mutation. A helper inherits its caller's owner.
`Show`, keyed `For` and `Catch` install child scopes before running their lazy builders. A hidden
branch has no live effects or subscriptions. Removing a key retires its scope exactly once.

1. Rebuild dependencies on each evaluation. Mark direct readers dirty on change and downstream
   readers for checking. Refresh computed dependencies on demand before their consumers run.
   Skip downstream work when the result stays equal. A diamond produces one settled result.
2. Batch each event, input update and task resumption. Deduplicate pending effects per round,
   run them in creation order and cap feedback rounds. Only owned tasks may suspend. Restore
   tracking, owner and batch state on every exit, including errors. Close the synchronous batch
   before yielding. Resume under the same live task owner with fresh tracking state.
3. Batching schedules work. It does not roll back signal writes. Stage tree operations separately
   for each error boundary. On failure discard that subtree's operations, release its resources,
   run the fallback and finish healthy siblings in the same turn. A failed fallback terminates
   the mount. Publish only after effects and layout settle.

#### Boundary attempts

Capture the nearest boundary and its attempt identity at registration. Check both before
each callback and task resumption. Protect each entry independently. Use explicit outcome
tags even for `nil` and `false`. Check both the protected call and coroutine resume result,
then completion versus a scheduler-issued yield. Reject suspension in setup, getters, effects,
handlers, explicit batches, fallbacks and cleanup. Never format arbitrary thrown objects.

Cache a failed computed result until a dependency changes. Deliver it to each affected reader
while deduplicating diagnostics. A key failure belongs to the list owner. An enclosing failure
supersedes staged descendant fallbacks. Before cleanup retire delivery tokens. Release children
first and run each scope's cleanups in reverse registration order, untracked and individually
protected. Continue releases after errors. Preserve the primary fault and bound secondary
reports. A failed pre-rerun cleanup cancels the rerun. Never revive a closing owner. Restore
tracking, theme and batch state before running a fresh fallback or draining healthy siblings.
Follow the [manual reset contract](superpowers/specs/2026-12-18-perigee-design.md#errors-and-budgets).

### Application data

Choose one inbound path per fact. Cards uses read-only mount input. Apps can expose a shared
repository through a public module. A module instance holds only that context's authorized view.
Keep cache keys, domain rules and persistence in the app.

- Scope shared reads by authorized account, endpoint and canonical arguments. Keep the last good
  snapshot during refresh and evict idle entries under a byte limit. For overlapping editable
  views, separate ordered IDs from records. Preserve fields omitted by partial responses.
  Reconcile a bounded window in one batch, keep stable accessors by ID and release unused ones.
- Ignore stale successes and failures by query generation. Compare record versions across
  queries, including deletions. Without comparable versions, invalidate overlapping reads and
  fetch authoritative state. A late summary must never resurrect a deleted record.
- Use pure reducers for multi-step UI workflows. Serialize conflicting writes per record in the
  repository. Track operation IDs independently of query and record versions. Once accepted,
  durable writes survive screen disposal. For reversible changes, overlay pending intents on
  confirmed state and remove only the rejected intent. Confirm consequential changes before
  displaying success. Distinguish `not_sent`, `rejected`, `confirmed` and `unknown`. Cancellation
  or a deadline after dispatch may leave an unknown outcome. Reconcile with authoritative
  status before resubmitting unless the server guarantees deduplication for the same payload,
  key scope and retention period. A missing cached row or local ID alone proves nothing.
- Persist the minimum authorized intent and operation ID before a write that must survive
  interruption. Stop if persistence fails. Reconcile only under current authorization.
- Perigee never retries services implicitly. The app shares one deadline and retry budget
  across reconnect, session renewal and route fallback. Coalesce refresh triggers. A sample
  foreground read may retry once with jitter for transient failures. Respect `Retry-After`
  or defer. Stop while offline or unauthorized.

## The extension model

**If a first-party plugin needs a private engine hook, the public SDK is incomplete.** Expose the
smallest general operation that preserves the engine's guarantees and prove an outside plugin can
use it. Built-in components, bundled delivery and the dev server follow this same rule.

A native plugin uses only `perigee-sdk` and optionally `perigee-types` from Perigee. When it has a platform half,
it also ships a Kotlin module (and later a Swift package) with the same ID. It fills one or more
**extension points**:

| Extension point | Rust contract (`perigee-sdk`) | Platform half | Examples |
|---|---|---|---|
| Lua module | `ModuleFactory` | none | HTML parser, storage, crypto, date math |
| Native component | `ComponentSpec` descriptor | `ComponentBinding` | map, video, chart, platform picker |
| Host service | `ModuleSpec` with a platform implementation | `HostService` | camera, notifications, biometrics, network fetch |
| Native integration | platform requirements and event schemas | application lifecycle hooks and platform registrations | background work, incoming OS events |
| Bundle provider | `BundleProvider` | optional asset access | bundled assets, local selection, later remote selection |
| Observer | `Observer` (stages, faults, lifecycle; on request spans and samples of Luau) | none | crash reporting, performance export, a dev inspector |
| Lua library | a pack with no UI that others `require` | none | shared Lua helpers, a design system written in Lua |

```rust
pub trait Plugin: Send + Sync {
    fn id(&self) -> &'static str;                       // "@acme/channels"
    fn api(&self) -> ApiRange;                          // SDK versions it supports
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError>;
}
// Example app bridge. Register available providers, then explicitly select one.
EngineBuilder::new(config)
    .vm_factory(luau_factory)
    .plugin(perigee_builtins::Components)
    .plugin(perigee_builtins::BundledAssets::new(assets))
    .plugin(myapp_html::Plugin)
    .provider("@perigee/bundled")
    .build()?
```

- Register implementations by qualified ID. Reject duplicate IDs within an extension point and
  report both plugins. The app can omit, replace, wrap or explicitly compose providers and other
  services. Registering a second provider never silently changes the active one. Validate the
  selection at build time. A wrapper can implement the same public contract and delegate to others.
- Before starting a context, match descriptors for the current platform to bindings by ID,
  version and fingerprint. Reject missing declared bindings or incompatible SDK ranges.
  A plugin may support just one platform. Omit unsupported capabilities from the registry so
  optional imports can fall back and required imports fail before activation.
- Plugin SDK versions, pack requirements and the internal wire protocol evolve independently.
  None is frozen during development.

### 1. Modules (Lua libraries backed by Rust)

A module is a **descriptor** (data) plus a **factory** (code), both in an app crate that depends only
on `perigee-sdk`:

```rust
/// Linked into the app's bridge crate and registered on the engine builder.
pub trait ModuleFactory: Send + Sync {
    fn spec(&self) -> &'static ModuleSpec;                                // name, version, ops, grants, limits
    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, Fault>;
}
pub trait Module {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Args) -> Result<Reply, Fault>;
}
pub enum Reply {
    Ready(Value),
    Pending(PendingWork),
    Stream(Subscription),
}
```

- **`ModuleSpec`** is data: the qualified name (`"@myapp/html"`), version, and each operation with its
  argument and result schemas, sync, async or subscription mode, required grants, limits, documented errors and
  an example. It generates the Luau types and typed Rust dispatch around the erased `call`.
- **One instance per pack and execution context.** A UI context lives with its mount. A headless
  context has an explicit host owner and no surface. Neither shares Lua state with other contexts.
- **Values** cross as a bounded `Value`: null, bool, finite number, UTF-8 string, bytes, arrays,
  records, and handle references. Depth, entries and bytes are charged while converting, and cycles,
  unknown fields and metatables are rejected. Functions and VM values never cross. Modules never
  see `mlua`, so the language behind `perigee-vm` can change.
- **Dispatch** must return promptly. Sync is opt-in for bounded, pure, small operations with no
  I/O, blocking locks, UI access or VM re-entry. Reject replies that disagree with the declared mode.
- **Async** is the default for expensive work. `PendingWork` represents a short owned worker
  job or an externally completed request. Reuse one pending mechanism if it supports both
  without blocking. Only short coordination and delivery run on the engine executor.
  Return a typed overload error when a queue is full.
- **Subscriptions** declare state or ordered delivery in the descriptor. Expose initial, value,
  error and closed status. Register the subscriber and take its first versioned snapshot atomically,
  or subscribe first and reread with version checks. Cancel once on owner disposal, context
  teardown or grant revocation.
  - State readers observe a signal. A newer complete snapshot may replace an older one. Apply
    patches only to their declared base version and request a fresh snapshot on a gap.
  - Ordered consumers receive one callback per item or iterate an explicit ordered batch. Preserve
    equal items through the final Lua consumer. Bound queues by count and bytes. Apply backpressure
    off the UI thread or terminate with a visible overflow error.
  - A refresh failure can be state on a live subscription. Close a broken transport and retire
    its generation before reconnecting. If an ordered consumer throws, end delivery visibly.
    A snapshot restores current state but cannot recover a missed action.
- **Completions** carry context generation, owner, task or subscription ID, grant epoch and,
  for UI work, mount generation. Include the attachment for renderer-owned work only.
  Retire delivery tokens before cancellation. Recheck liveness and permissions before entering
  Luau for each update. Release stale results without touching the VM. Workers never retain VM references or call Lua directly.
- **Handles** are opaque tokens bound to pack, mount, owner, provider, type, slot and generation. Only
  the providing module can resolve one, and every use checks liveness. Lua can't look inside,
  concatenate, serialize or print one. It can call the
  [methods that the module published](#handle-methods). A secrets module offers purpose-specific operations, never a generic
  "reveal".
- **Grants:** what a pack may use is the intersection of its manifest's requests, the app's policy for
  that pack, the user's grants and platform availability. Deny by default, including in debug.
  Grants are checked at `require`, at each call, and before results are returned. Revoking one
  cancels tasks and disposes resources.
- **Imports:** a pack's manifest lists required and optional modules with version ranges. A missing
  required module fails the mount. Optional ones can be checked with a read-only feature query.
  Choose the fallback before importing an absent optional module. Reserve `@perigee/` and `@app/`
  names separately from pack files. Scripts use `@perigee/std`. Keep `@perigee/ui` private to
  the bundled runtime. Editor aliases confer no runtime access.
- **Errors** use stable codes (`Denied`, `InvalidArgument`, `StaleHandle`, `Cancelled`, `Deadline`,
  `Limit`, `Unsupported`) with safe metadata. They never include arguments or field values.

**An HTML parser, done this way:** a crate `myapp-html` outside Perigee depends on `perigee-sdk` and an
HTML library. It ships its descriptor, generated Luau types, fixtures and tests. Its factory exports
`@myapp/html` 1.0:
- `parse(source)` is async. It parses on a worker into a bounded, owned document, registered as a
  handle only if its owner is still alive.
- `title(document)` and `close(document)` are sync.

The app's bridge links the factory, and its policy grants `html.parse` to chosen packs. Lua writes
`local doc = await(require("@myapp/html").parse(source))` inside a task. No parser code, URL loading
or network access enters Perigee. Perigee tests the same mechanics with a synthetic module.

#### External service lifetimes

- Capture a typed client in the module factory. Prefer an existing client, then a borrowed
  active runtime or a lazily started bounded runtime owned by the adapter. Check readiness
  with a deadline. Start once per owner and bound waiters. Keep runtime types inside adapters.
  Add a discovery registry only if independent plugins repeat lifecycle or lookup work that
  factory injection cannot cover.
- Reserve request bytes, a bounded result slot and execution capacity before submission.
  A refusal returns all reservations. Acceptance transfers a one-use reply token and a
  separate job exit guard. Enqueue even inline completions for a later owner turn. Never
  reenter the VM. A failed submission cannot also deliver a reply.
- Resolve the caller once. Retire delivery rights before requesting cancellation. Recheck
  context, owner, session generation and grants at delivery. Ignore late replies. Release
  execution capacity only on actual exit, even after timeout. An external job consumes
  plugin capacity without occupying a Perigee worker. Preserve uncertain write outcomes.
- Give each mount its own authorized subscription. Keep shared clients alive for surviving
  owners. On session change revoke the old generation before cancellation. On service failure
  fail pending callers once and restart only by explicit policy. On host exit stop admission,
  drain owned services and then release owned runtimes away from UI and VM threads. Never
  shut down borrowed infrastructure. Report stuck work and retain its charge until it exits.

#### Controller handles

In M3, implement named grants and revocation before exposing controllers. Session identity
alone grants no access. Generate typed module arguments, results and component props from
the same provider and resource kind. Include both in binding fingerprints.

- Carry sealed Luau userdata through `Value::Handle` and `PropValue::Handle`. Reject handles
  in serialized inputs, persisted data and event payloads. Keep the handle table bounded.
  Check context, type, generation, grants and liveness on use. A node may bind a handle
  owned by its own scope or an ancestor. Reject a child resource on a longer-lived parent.
- Register the controller before returning its handle. Only the module resolves it. Authorize
  each native binding separately and give it a revocable lease for that attachment.
  Matching a component fingerprint confers no resource access.
- Disconnect releases the lease. Rotation and repair may rebind a live controller. Keep
  commands in module calls and streams. Return an unavailable error for operations that
  need a detached view. Never queue commands for snapshot replay.
- On close, owner disposal (including child scopes), mount teardown or applicable grant or
  session revocation, retire the handle and leases, invalidate bound props, cancel associated
  work and release the controller once. Reject late deliveries and account for work until exit.

#### Handle methods

A module can publish an operation as a method of its own handles. The descriptor names the
argument that takes the handle:

```json
{ "id": 3, "name": "seek", "mode": "sync", "receiver": "session",
  "args": { "session": { "type": "handle", "provider": "@example/player", "resource": "session" },
            "position_ms": "int" } }
```

`session:seek({ position_ms = 5 })` is then the same call as
`player.seek({ session = session, position_ms = 5 })`. An ordered subscription takes its consumer
after the arguments, or first if there are none. `perigee generate` writes the types.

- The registry collects methods from the active modules before any script runs. Scripts can't add,
  replace or list them. A module can't publish on another module's handles.
- Every other name fails as it does on a handle without methods.
- A method takes the ordinary call path with its declaration, grant and limit checks. For an
  operation with a receiver, the engine also verifies the handle before the module sees the call,
  in both forms. An operation that must accept a closed handle can't have a receiver.
- Whoever holds a handle can call its methods without importing the module. The pack must still
  declare the module and hold its grants.

#### Rows in Rust

`@perigee/table` (`crates/perigee-plugin-table`, opt-in) keeps rows in Rust and gives the script a
handle. One call filters, searches, sorts and returns a page:

```lua
local tables = require("@perigee/table")
local orders = tables.create({ key = "id", fields = { id = "number", title = "string", due = "number" } })
local state = orders:watch()

ui.For({
	each = function()
		state.value() -- Ask again when the rows change.
		return orders:query({ search = text(), sort = { { field = "due" } }, limit = 50 }).rows
	end,
	key = function(row) return row.id end,
	render = render_order,
})
```

- Use it from about a thousand rows. A call and its result cost more than a loop over a short list.
- `load_json` reads JSON text on a worker. The rows never become Lua tables.
  `replace = true` makes the text the whole table, such as after a sync. Loading what is already
  there wakes nobody.
- `upsert` changes the given fields of known rows. A refused change leaves every row as it was.
- `TablePlugin::max_bytes` limits what the tables of one screen hold together. A table is freed
  with the scope that created it.

### 2. Native components

A component is a schema plus platform code:

- **Schema** (a descriptor in the plugin’s own `schema/` directory): a qualified ID, props (type,
  default, reset behavior, docs), events and their order, allowed children, accessibility, required
  grants, supported platforms, lifecycle and measurement. Measurement is one of `Container`
  (Taffy), `Scroll(axis)`, `Text(recipe)`, `Fixed(metric key)` or `Island(optional estimate)`. There are no arbitrary
  synchronous native measure callbacks. The schema generates:
  - typed Luau modules with read-only props, event signatures and ordered child types,
  - the Rust validation,
  - the Kotlin (later Swift) prop decoders.
- **Generation** writes into the plugin's own build outputs. The app assembles a registry from
  the selected packages. Permanent identities use qualified names and versions. Assign compact
  component IDs deterministically from sorted names for this build. Prop and event numbers are
  explicit within a descriptor. Reject collisions, incompatible versions and divergent binding
  fingerprints. Packs and persisted data never depend on the build's numeric IDs.
- **Luau imports.** Generate ordinary strict `.luau` modules for built-ins and plugins. Match
  literal imports across the editor, CLI, test host and embedded loader. Prefer real adapters.
  Keep analysis-only stubs out of packs and check their exports and schema fingerprints against
  the shipped modules. Pure type modules must never start services.
- **Validation.** A wider Luau table can contain misspelled keys. Check all keys before the
  constructor drops or converts anything. Validate dense child positions and allowed node kinds.
  Bind getters and handlers by descriptor. Never call a function to infer its role. Rust validates
  the resulting values independently.
- **Binary transport** carries Perigee batches. Each descriptor generates codecs for its
  own properties and events. Validate sizes, types, IDs and lengths before applying a batch.
  Adding a plugin must leave the shared FFI definitions and Perigee sources unchanged.
- **Measurement** uses declarative recipes first. Compose text, icon and padding metrics for
  `Button`. Test the platform metrics against the actual control at each font scale. Consider
  bounded Rust calculations over `TextPort` and immutable metrics only if a real component needs
  more. Never expose an unrestricted synchronous callback into the platform.
- **Android:** a Kotlin `ComponentBinding` (Compose) or `ViewComponentBinding` (retained Views):
  - decodes props,
  - draws (`@Composable`, retained `View`, or optional `ViewInlineDrawing` on an accepting
    container's canvas with virtual `AccessibilityNodeInfo` nodes),
  - supplies fixed sizes per environment,
  - connects and disconnects listeners, with optional fast-path `updateEmitter` for handler-only
    `Bind` updates,
  - resets state when reused, with optional bounded per-control view recycling (`recycleLimit` /
    `recycleView`).
- **iOS:** the same `UIKitComponentBinding` contract in Swift, including optional `recycleLimit` /
  `recycleView` and `updateEmitter`.
- **Built-ins** (`View`, `Text`, `Button`, ...) register through this same registry and use only
  these public hooks. If the built-ins can't be written with the public API, the API is incomplete.

#### Island measurement

In M2, publish an explicit estimate first for islands that need a mounted view to measure.
Expose `reportSize(widthPx, heightPx)` to external bindings. Measure content under the supplied
constraints. Echoing an exact placement rectangle cannot tell the engine what the content needs.

- Capture the target, node, environment revision and engine-issued measurement revision
  when measurement starts. Change the measurement revision when node lifetime, content,
  constraints or relevant metrics change. Preserve measurements across paint-only updates.
- Send these identities, a sequence number and pixel dimensions in `ToEngine::IslandReport`.
  Scope sequencing to the attachment and measurement lifetime. Reject stale identities,
  reordered sequences and out-of-range dimensions before replacing a pending valid report.
- Reserve count and bytes before accepting a new slot. Coalesce to the newest valid report
  per island. Clear pending entries on removal or detach. Recheck identity on delivery,
  recover the matching metrics key and schedule layout only for changed geometry.
- Bound retries across turns as well as passes within a turn. On timeout or oscillation,
  follow layout recovery and wait for changed inputs.

#### Renderer compatibility

- The [protocol](superpowers/specs/2026-12-18-perigee-design.md#engine--native-protocol)
  and behavior tests define compatibility across Rust, Kotlin and Swift. Supply a minimal
  reference host. Run built-ins, independent adapters and direct Rust transports through
  the same revision, failure, environment, input and disposal vectors.
- Keep one semantic descriptor per qualified component. A host selects exactly one matching
  control provider per required component before mount, independent of registration order.
  Distinguish provider IDs from component IDs and bundle providers. Reject duplicate IDs,
  ambiguous selections and incompatible fingerprints. A design system supplies a compatible
  set of providers, roles and defaults. Allow explicit per-control replacement.
- For M2 switching, validate and retain the providers included by the host. Check each
  against its component, behaviors and variants. Resolve the initial selection and each
  requested override set in Rust. Check completeness, ambiguity, native bindings and
  required metric keys before changing any live surface.
- Stage one immutable selection per surface with its metrics and typography. Include provider
  identity in measurement keys even when sizes match. Keep active environments available
  across surfaces. Paint-only changes leave the attachment and geometry alone.
- Pause new input, finish composition or defer the switch, and drain accepted edits in order
  before replacing the attachment. Preserve compatible drafts, selection and scroll position
  in bounded node state. Clear it on removal or reuse. Cancel attachment-local gestures.
- Attach once on the same mount with the prepared environment. Publish the new bindings and
  snapshot together. Reconnect emitters even when handlers match. Reject retired callbacks.
  If publication fails after takeover, restore the previous selection on a fresh attachment
  when still valid, otherwise enter native recovery.
- Providers supply rendering and measurement together. Key metric caches by selected provider
  and metric generation. Reflow on changed metrics. Keep activation, focus, disabled behavior,
  accessible role, name and event order stable. A behavior change needs a different contract.
  Use only declared optional fallbacks. Report component, provider and missing capability
  before pack services start. Never silently substitute a label for a required editor.
- Publish tested engine and adapter versions, named maintainers, shared fixtures and migration
  instructions before outside adoption. Require an overlap release and rollback exercise for
  breaking changes to supported contracts. Keep experimental pairings exact. Consider a stable
  binary ABI only for independent binary distribution. See [historical evidence](research/reports/Perigee%20extension%20lessons%20from%20history.md).

#### Theme resolution

Follow the [style and scope rules](superpowers/specs/2026-12-18-perigee-design.md#styling-and-theming).
Built-ins and external components use the same typed descriptors, role lookup and platform
metrics. Classify effects per field. Treat an unclassified plugin change as layout-affecting.

| Input | Owner | Work |
|---|---|---|
| Colour pairs, inset decorative strokes | Native renderer | Resolve symbolic roles at the consumer and repaint |
| Logical lengths, reserved border space | Rust layout | Resolve spacing and apply density once before Taffy |
| Text roles and control variants | Host metric snapshot | Share immutable recipes with measurement and drawing. Remeasure changed metrics |
| Live interaction states | Native control | Keep feedback running during engine stalls |

Keep overrides on the logical tree. Encode them through shared node data so snapshots recover
the scope, including nested overrides on the same root. Validate keys and kinds before merging
in Luau. Validate role IDs, types and availability again in Rust. Keep the last valid theme on
failure. Changes to scope membership still matter when resolved values happen to be equal.

Stage host snapshots by surface, mount, attachment and environment revision. Bound pending
snapshots, retire old attachments and resync if matching inputs are missing. Publish foreground
and background together with coherent metrics and geometry. First test a normal revision with
empty operations for a host-only palette change. Measure latency under stall before adding any
independent paint channel. Keep native resources out of the wire format and the engine thread.

Apps own theme selection, storage, previews and special renderers. Compose existing roles in
typed modules first. Defer a general registry until independent plugins need new roles. Then
use namespaced IDs with kinds, fallbacks and layout effects. Reject duplicates, wrong types,
missing required references and alias cycles before activation. If design tools become inputs,
use a build plugin for [DTCG interchange](research/reports/Styling%20and%20theming%20for%20Perigee.md#let-cards-and-one-outside-plugin-decide-the-scope).
Apply contexts before resolving aliases, validate every shipped combination and preserve
colour spaces and symbolic platform roles. Flag ambiguous unit conversions.

### 3. Host services (platform capabilities)

Features only the platform has (camera, notifications, biometrics) are modules whose functions are
implemented in Kotlin or Swift. The Rust side is a generic proxy module. Calls go to the platform
asynchronously and return a promise or an owner-bound subscription. Platform listeners disconnect
when cancelled. The UI thread never waits for a reply.

#### Native integrations

A plugin can expose any public platform API available to its host app, including capabilities
unknown to Perigee. The app chooses which plugins to compile, register and expose to each pack.
Native code remains trusted. Check app policy, script grants and current OS authorization before
performing protected operations or delivering their results.

- **Build.** The plugin declares supported targets, native dependencies, manifest entries,
  permissions, usage descriptions and entitlements. The host explicitly accepts the requirements
  for each target. Report missing configuration or conflicting registrations with the plugin IDs.
  Build declarations alone never grant runtime access.
- **Registration.** The host wires Android activities, services and receivers or forwards iOS
  app and scene delegate callbacks. It owns shared entry points and dispatches to opted-in
  plugins. Register application hooks once per process and scope activity or scene listeners
  to their owners. Handle startup, foreground, background and teardown independently of screens.
- **Events.** Route validated OS events through the host to the intended live context and
  subscription. Never call Lua on the OS callback thread. Without a consumer, discard the event
  or use an explicit bounded queue with expiry. Recheck identity, scope and grants on delivery.
  Never replay a disposed screen's callbacks into a new mount.
- **Headless work.** A plugin may run entirely in native code. If Lua is needed, the host may
  start a bounded context without creating a renderer. Give it an owner, deadline and cancellation
  path. Respect OS scheduling and expiration. UI-only operations return a typed unavailable error.
  Headless jobs report completion or failure to their host. They cannot acknowledge a UI frame
  or mark a mount healthy. The OS determines when background execution is available.

### 4. Pack delivery

The only delivery extension in M1 is `BundleProvider`. The app selects it in the bridge and runs
it outside the engine loop. A provider offers a local candidate. Only `perigee-pack` validates it
and constructs a verified, immutable `BundleSnapshot`. Its constructor is private. No provider can
skip the checks by returning a trusted flag.

```
app policy + audience + installed capabilities + current bundle hash
    → chosen provider → local candidate → validation → BundleSnapshot → mount
```

- **Identity.** Hash canonical manifests with BLAKE3. Each file has a path, hash and byte size.
  A bundle identifies its entry pack and exact member hashes. Reject duplicate names or paths,
  missing members and invalid entry points. Validate all members before changing the active bundle.
- **Compatibility.** The binary ships `lua/std` and advertises its version, engine API, SDK,
  platform and versioned component and module IDs. Each pack declares `kind` (code or data),
  required version ranges and optional imports. Data packs cannot supply executable entries.
  Compare required IDs individually so adding an unrelated component preserves compatibility.
  Capability availability never grants permission. Recheck against the installed binary at
  activation and on restart. Keep a compatible current bundle on failure. At startup fall back
  to the shipped bundle only when it is compatible with both the binary and current stored
  data. Use native recovery if no compatible bundle remains.
- **Resolution.** Local providers can choose bundled assets or offline alternatives. Later, remote
  providers may ask a server to select a bundle, then stage it locally outside startup. The app
  controls which audience fields it shares. It can compose remote and local providers with explicit
  fallback on unavailability. A rejected candidate never bypasses trust checks. M1 ships bundled
  assets and uses a local fixture for tests. M2 adds debug reload.
- **Health.** Core reports `MountStarted`, `FirstFrameApplied` after the renderer's first commit,
  `MountHealthy` after the host confirms usability, `MountFailed` and `Disposed`, each scoped to
  the mount generation. Require presentation and a usable root with a reachable action or
  navigation before confirmation. Rotation preserves a healthy mount. Pending confirmation
  must come from the new attachment. An acknowledgement alone cannot prove health.
- **Later launch recovery.** The host owns durable markers, promotion and quarantine. An
  unfinished launch indicates interruption. Never erase accounts or blacklist a pack on this
  alone. Evaluate reversible native safe start after two correlated pre-health failures of
  the same build and bundle. Reset the count on health. Defer durable journals with OTA.
- **Later OTA.** Decide which changes can ship remotely when the first remote provider is designed.
  Introduce specialized interfaces only when real implementations need them.
  Channels, per-user selection, rollouts and whole-file or binary deltas can live in provider
  plugins. Validate reconstructed bytes, authorized bundle composition and freshness against
  persistent trust state. A valid signature on an old pack alone cannot establish freshness.
  Plan atomic activation, offline recovery and data migration compatibility together. Switching
  bundle hashes cannot reverse a data migration. Signing and update infrastructure are deferred.

## Rules

Each rule is one line, with its reason.

### Boundaries

1. **No app or domain crate in the workspace.** Perigee must build and test without any app. *A
   generic engine that needs one app can't serve two.*
2. **Extensions depend only on `perigee-sdk`** (and `perigee-types`). *Internals can change without
   breaking apps.*
3. **Dependencies follow the layer picture.** An architecture test in CI reads `cargo metadata` and
   fails on a forbidden edge. *Layering decays silently unless a
   machine checks it.*
4. **`mlua` only in `perigee-luau`; `taffy` only in `perigee-layout`; `boltffi` only in `perigee-ffi`.**
   *Each third-party engine sits behind one owner, so it can be replaced.*
5. **`unsafe` only in `perigee-ffi`.** Every other crate has `#![forbid(unsafe_code)]`. *Memory-safety
   review stays in one place.*
6. **No platform code in Rust crates.** Kotlin lives in `android/`, Swift in `ios/`. Rust has no
   `target_os` branches except in `perigee-ffi`. *The engine stays renderer-neutral.*

### Extension path

7. **The app's bridge crate is the composition root.** Only final consumers (an app bridge, the CLI,
   tests) pick implementations: the VM, extensions, pack sources. *Library crates stay
   reusable.*
8. **All plugins use the same public API.** Built-ins such as `View`, `Text` and bundled delivery
   register through `Plugin` with no private hooks. *Outside developers can build the same
   extensions while the engine enforces the same guarantees for everyone.*
9. **No new globals.** Lua gets features only through `require`. *Globals grow into features the engine
   can't remove.*
10. **Grants are named and declared, never boolean fields.** *Adding a feature must not edit
   the engine.*
11. **Privileged things reach Lua only as opaque handles.** *Lua can't leak what it can't read.*
12. **Every handle, task and listener has an owner that disposes it.** *Remounts and hot reloads must
    not leak.*

### Data and time

13. **One owner per concept.** Time comes from `Clock`, layout from `perigee-layout`, measurement
    from the `TextPort` trait. *Two owners drift.*
14. **No wall-clock reads or sleeps in engine logic or tests.** Inject `Clock`, use a manual clock in
    tests. *Tests stay deterministic.*
15. **Cross-thread data is owned and immutable.** Batches and events are values, never shared
    mutable trees. *Threading bugs can't hide in shared state.*
16. **Parse untrusted input once, at the boundary,** into typed values (props, manifests, events).
    *Inner code never re-validates or guesses.*

### Code style

17. **Generated code is never hand-edited.** That covers bindings, Luau types and decoders; regenerate
    them. *Hand edits get overwritten.*
18. **Feature flags are additive and only select optional backends** (Luau codegen, dev server, OTA
    sources), never behavior. Codegen is opt-in per supported target and off on iOS. The dev
    transport is absent from release builds. *Behavior forks multiply test cases, and Cargo feature
    unification can't express user permissions.*
19. **Convert typed errors at each boundary.** Prevent unwinding across FFI. Guard exports,
    callbacks, engine and worker entry points separately. `catch_unwind` only catches unwinding
    in the protected call. Abort and fatal native failures need next-launch handling.
20. **Tables over branches.** Component and module registries, not `match` over kinds in renderers.
    *Adding a case adds a row, not a branch in five places.*
21. **Comments say why.** Files have one responsibility. A deferred limit is marked
    `// shortcut: <limit>, <when to upgrade>`. *The next reader needs the reason, not a recap.*

### Testing

22. **Every crate tests alone,** using fakes from `perigee-test` (`FakeMeasurer`, `ManualClock`,
    `RecordingHost`). *A failure points at one layer.*
23. **Every module and component ships tests:** a headless Lua test for modules, and a conformance test
    for components (props decode, lifecycle, reuse reset). *Extensions stay as trustworthy as
    built-ins.*
24. **Snapshot tests for ops and rects; parity tests on devices for text.** *Snapshots prove
    determinism; only devices prove measurement.*
25. **The protocol isn't frozen,** but every change updates its version and the snapshot tests in the
    same change. *Unfrozen doesn't mean untracked.*

26. **Compose in Lua first.** Add a native component only for native behavior (input, scrolling,
    platform controls) or a measured performance need. *This keeps the native set small and
    general.*
27. **A new component or module lands complete:** descriptor, generated outputs, platform binding,
    measurement, accessibility, lifecycle tests and abuse fixtures. *A missing part should fail
    before mount, not in production.*

### Delivery

28. **The engine mounts only a local, verified, immutable `BundleSnapshot`.** There's no network and no
    half-installed state on the mount path. *A bad network can't break startup.*
29. **Pack identity is a content hash, never a version string.** *Deltas, dedup, caching and rollback
    follow from it.*
30. **Trust is checked on the result, never on the transport.** *Any transfer (deltas, mirrors, peers)
    stays safe without its own trust rules.*
31. **Targeting is app data.** Perigee never interprets `user`, `channel` or `cohort`. *Each app
    decides what a channel means. Perigee stays featureless.*
32. **Apps compose bundle providers.** Keep local and remote selection outside the engine.
    Generalize delivery interfaces when concrete implementations need them. *Mounting stays
    independent of the distribution policy.*

### Engine transport

Rule 4 confines the Rust dependency on BoltFFI to `perigee-ffi`. The app bridge links that crate
through its Perigee API. Switching transports should change only the adapters and build wiring.

33. **Perigee owns the binary protocol.** Define records, versions and payload formats in
    `perigee-types` and plugin schemas. Keep binding-generator types, handles and buffer lifetimes
    inside adapters. *A generator upgrade cannot silently redefine the protocol.*
34. **Plugins use the SDK and platform component APIs.** Keep descriptor generation independent
    of transport bindings. *Plugins can ship unchanged across transports.*
35. **Renderers depend on Perigee interfaces.** Only the Kotlin and Swift adapters import generated
    FFI bindings. They translate commands, callbacks, errors and ownership in both directions.
    *Compose, Android View and UIKit can run against a fake engine without a native library.*
36. **Every adapter passes the same conformance suite.** Replay shared protocol vectors and
    lifecycle scenarios through each implementation. *A replacement must preserve observable
    behavior, including failures and teardown.*

### Native plugins

37. **Apps opt into native capabilities.** Plugins use public platform APIs through host-owned
    registration, lifecycle and event hooks. *New platform features require no app-specific
    engine changes.*

### State management

38. **Each fact has one owner.** Expose getters and named actions from scoped Luau stores.
    Keep confirmed shared data in the app repository and live interactions in native controls.
    *A mirror cannot race its source to decide the next value.*
39. **Separate snapshots from ordered events.** Coalesce replaceable state and preserve each
    ordered item through consumption. *An equality check can erase a repeated action.*
40. **Validate the lifetime that produced each message.** Retire stale renderer attachments,
    bindings, contexts and subscriptions independently. *Rotation can replace a renderer while
    its mount stays alive.*

### Guards (CI)

- Exercise [resource limits](#resource-accounting) at capacity and one over, including shared
  reservations, rejected allocations, cancellation, stalled consumers and failed replacement.
  Assert zero leaked owners after draining and no unsolicited engine turns or batches at idle.
  Keep timing and process measurements in benchmark reports until calibrated.

- An architecture test reads `cargo metadata` (normal, build and dev edges, per target) against an
  allowlist and checks transitive closures for forbidden crates. It enforces rules 1–6.
- Enforce the SDK/types dependency limit for `perigee-builtins`. In M1.5, build an external
  plugin in its own workspace, generate its bindings locally and exercise its component, module,
  subscription and observer through a separate sample host. Verify no Perigee file changes.
- CI builds a minimal configuration, the interpreter, supported codegen and release.
  Compare [four extension configurations](superpowers/plans/2026-12-18-m1-cards.md#release-evidence)
  in isolated host builds. Fail on leaked dependencies, permissions, payloads, registrations
  or work. Verify the check catches a deliberately retained artifact and a stray permission.
  Require a symbolicated synthetic release fault and unchanged safety behavior.
- `#![forbid(unsafe_code)]` is checked in every crate except `perigee-ffi`.
- `clippy.toml` `disallowed-methods` bans `SystemTime::now`, `std::thread::sleep` and `Instant::now`
  outside named exceptions.
- Check generated bindings for drift before strict analysis and headless tests. Pin the Luau
  analyzer and solver. Run a known type error as a negative control and require nonzero exit.
  Verify typed imports and completions with the [tool probes](research/reports/Luau%20developer%20experience%20for%20Perigee.md#two-small-tool-probes-change-the-public-contract)
  when changing the toolchain or generator.
- Compile each renderer and plugin against the public interfaces with the transport adapter and
  generated FFI bindings absent. Run the common suite against each supported real adapter.
- Test a platform-only plugin with no surface, repeated lifecycle transitions, missing build
  requirements, event expiry, cancellation and optional fallback on unsupported platforms.
- Check theme scope replay, reset after reuse, colour-only updates with no engine measurement
  or layout, and a font change that invalidates the right ancestors. Exercise an external
  component under two scopes using public APIs.
- In M2, switch A → B → A with equal and different metrics on one of two live surfaces.
  Verify the final keystroke, compatible drafts, working listeners and one fresh snapshot
  per uncontended switch without spending repair allowance. Reject bad overrides in place.
- Exercise an external island beside a sibling. Check first placement, sibling reflow,
  reordered reports, stale constraints, attachment replacement, queue limits and oscillation.
- In M3, use an external controller plugin to test forged tokens, unauthorized providers,
  child disposal, revocation during a call and rotation during a stream. Repair must rebind
  without repeating an operation. Verify resource counts return to baseline.
- Inject lost acknowledgements, failed repair, stale resets, a throwing observer and an
  unanswered write. Require bounded recovery, redaction and one submission in the fixture.
- Replay graph failures, duplicate ordered items, stale renderer callbacks and out-of-order
  completions using fake hosts and injected time. Assert clean disposal after repeated mounts.
- `cargo deny` bans app or domain crates and duplicate heavy dependencies.
- A second local fixture provider proves replacement and explicit fallback. Check that an
  incompatible or corrupt candidate leaves the active snapshot intact.

# Perigee architecture and modularity rules

This is the rulebook for keeping Perigee modular. The [design](superpowers/specs/2026-12-18-perigee-design.md)
says what Perigee is. This file says how the code is split, how apps plug features in, and which rules
keep it that way.

**The core rule: Perigee provides mechanisms, never features.** An HTML parser, a protocol client, a
secrets vault, storage, a captcha solver: these are app features. Perigee gives apps a clean way to
plug them in, but contains none of them.

## What we learned from the reference app's script engine

the reference app's `rust/app-script` is Perigee's predecessor. It works, but it shows what to keep and what
to avoid.

**Keep:**
- **The sandbox and budgets.** Memory limit, instruction budget per call, source-only packs (bytecode
  only from the local compiler, `LocalBytecode`) and path validation (`sandbox.rs`, `loader.rs`).
- **Opaque handles.** `SecretHandle` is userdata that Lua can hold and pass back but never read or
  print (`protocol/secret.rs`). Every privileged resource should work this way.
- **Capability gating.** `Capabilities { allow_captcha }` decides what a VM gets (`sandbox.rs`). The
  idea is right; the hard-coded struct isn't.
- **Host-supplied context.** The log sink fills in `flow` and account from the host, never from the
  script (`host/mod.rs`). Time comes from `ScriptClock`.
- **Bounded conversions.** `html.rs` pushes results into the Lua table one at a time so a big page
  can't overflow the stack.

**Avoid:**
- **A generic engine that depends on the app's domain.** `app-script` depends on `client-proto` for
  its HTML parser, HTTP helpers and captcha, so the script engine can't exist without external backends
  (`Cargo.toml`, `host/mod.rs`).
- **Hard-coded globals.** `text`, `html`, `json`, `log`, `captcha`, `ui`, `reactive`, `store`,
  `vtop_page`, ... are installed by `install_*_globals` functions inside the engine. Adding a feature
  means editing the engine.
- **One flag per feature.** `Capabilities` grows a boolean for every feature (`allow_captcha`,
  `allow_auth`). It should be a list of names that modules declare and packs request.
- **App protocols inside the engine.** The external backend's page, auth and source state machines
  (`protocol/machine.rs`) live in the script crate.
- **UI nodes as a closed engine enum.** About 50 node kinds in `UiNodeKind`, each one an engine change.
- **VM types everywhere.** Host functions take `&Lua` and build `mlua` tables directly, so the
  language can't change and every feature is tied to `mlua`'s API.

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

Arrows mean "may depend on". Everything else is forbidden.

| Crate | May depend on | Owns | Must not know about |
|---|---|---|---|
| `perigee-types` | `serde` | IDs, schemas, geometry, env, events, revisions, wire records | Every other Perigee crate, `mlua`, Taffy |
| `perigee-sdk` | `types` | Every extension point: `Plugin`, `Registrar`, module factories, component specs, host services, delivery stages, observers, scoped calls, grants, handles | The engine loop, `mlua`, Taffy, BoltFFI |
| `perigee-vm` | `types`, `sdk` | The language-neutral `ScriptVm` and `Host` ports | Luau. A fake VM must build without it |
| `perigee-luau` | `vm`, `sdk`, `types`, `mlua` | Compilation, sandbox, imports, value conversion | UI tree internals, layout, platforms |
| `perigee-pack` | `types`, `sdk` | The delivery pipeline runner, content hashing, bounded reads, the first-party bundled and dev stages | `mlua`, UI, layout, network |
| `perigee-ui` | `types` | Validated tree transactions, owner IDs, op production | `mlua`, Taffy, platforms |
| `perigee-layout` | `types` | The persistent Taffy tree, measurement classes, snapping, cache | `mlua`, platforms. Taffy stays private |
| `perigee-core` | `vm`, `sdk`, `types`, `pack`, `ui`, `layout` | The engine loop, mailboxes, grants, disposal, registries | Luau (it takes a `ScriptVm`), Kotlin, Swift |
| `perigee-ffi` | `core`, `types`, `boltffi` | Thin exports, generated conversions, the only `unsafe` | App features, a global engine singleton |
| `perigee-cli` | `core`, `luau`, `pack`, `types` | `generate`, `check`, `test`, later `dev` | App features |
| `perigee-plugin-*` (later, optional) | `sdk`, `types` | First-party plugins such as channels, delta transfer and signing, built exactly like third-party ones | Every other Perigee crate |
| `perigee-test` | `types`, `sdk`, `vm`, `core`, `pack` | Fakes: `FakeMeasurer`, `ManualClock`, `RecordingHost`, `FakeVm`, `MemStore` | Dev-dependency only, never in a production graph |

**The app's bridge crate is the composition root.** Rust extensions can't be added from Kotlin to a
prebuilt library. So each app builds its own native library: a small bridge crate that links
`perigee-ffi`, `perigee-luau` and the extensions it chose, and exports one constructor. The sample
app does this in `samples/cards/bridge/`. Perigee never ships a prebuilt engine with a private default
setup, and no Rust trait objects or pointers cross between separately loaded libraries.

## The extension model: everything is a plugin

**A plugin is the only way to add anything to Perigee.** An app, an outside developer and Perigee
itself all write plugins the same way, against the same public API in `perigee-sdk`. Perigee's own
features (built-in components, bundled delivery, the dev server) and optional ones it may ship
later (channels, delta updates, signing) are plugins in their own crates. They get no private hooks.
If a first-party plugin needs something the SDK lacks, the SDK gains it for everyone.

A plugin is an ordinary Cargo crate that depends only on `perigee-sdk`. When it has a platform half,
it also ships a Kotlin module (and later a Swift package) with the same ID. It fills one or more
**extension points**:

| Extension point | Rust contract (`perigee-sdk`) | Platform half | Examples |
|---|---|---|---|
| Lua module | `ModuleFactory` | none | HTML parser, storage, crypto, date math |
| Native component | `ComponentSpec` descriptor | `ComponentBinding` | map, video, chart, platform picker |
| Host service | `ModuleSpec` with a platform implementation | `HostService` | camera, notifications, biometrics, network fetch |
| Pack delivery stage | `Resolver`, `Transfer`, `PackVerifier`, `PackStore`, `UpdatePolicy` | none (network comes through a host service) | channels, per-user bundles, rollouts, delta updates, signing |
| Observer | `Observer` (trace spans, faults, lifecycle) | none | crash reporting, performance export, a dev inspector |
| Lua library | a pack with no UI that others `require` | none | shared Lua helpers, a design system written in Lua |

```rust
pub trait Plugin: Send + Sync {
    fn id(&self) -> &'static str;                       // "@acme/channels"
    fn api(&self) -> ApiRange;                          // SDK versions it supports
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError>;
}
// Registrar: module, component, host_service, resolver, transfer, verifier,
// store, update_policy, observer

// In the app's bridge crate (the composition root):
Perigee::builder()
    .plugin(perigee_builtins::Plugin)       // View, Text, Button, Scroll
    .plugin(perigee_bundled::Plugin)        // packs shipped in the app
    .plugin(myapp_html::Plugin)
    .plugin(acme_channels::Plugin::new(config))
    .build()?
```

- **Slots are "many" or "one".** Modules, components, host services, observers and transfers can
  have many (transfers are tried in order). The resolver, the store and the update policy have one
  each. If two plugins fill the same "one" slot, the build fails and names both. The app then picks,
  or adds a plugin that combines the two.
- **Both halves are checked before mount.** Every component descriptor and host service must have a
  platform binding with the same plugin ID and version, or the engine refuses to start. It never
  fails halfway through drawing a screen.
- **Plugins are versioned against the SDK** (`api`), not against Perigee's internals. The SDK
  is the only surface that needs to stay stable.
- Each extension point is described below.

### 1. Modules (Lua libraries backed by Rust)

A module is a **descriptor** (data) plus a **factory** (code), both in an app crate that depends only
on `perigee-sdk`:

```rust
/// Linked into the app's bridge crate and registered on the engine builder.
pub trait ModuleFactory: Send + Sync {
    fn spec(&self) -> &'static ModuleSpec;                                // name, version, ops, grants, limits
    fn open(&self, scope: MountScope) -> Result<Box<dyn Module>, Fault>;  // one instance per mount
}
pub trait Module {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Args) -> Result<Reply, Fault>;
}
pub enum Reply { Ready(Value), Pending(LocalFuture<Result<Value, Fault>>) }
```

- **`ModuleSpec`** is data: the qualified name (`"@myapp/html"`), version, and each operation with its
  argument and result schemas, sync or async mode, required grants, limits, documented errors and
  an example. It generates the Luau types and typed Rust dispatch around the erased `call`.
- **One instance per mount.** No module state is shared between packs or mounts.
- **Values** cross as a bounded `Value`: null, bool, finite number, UTF-8 string, bytes, arrays,
  records, and handle references. Depth, entries and bytes are charged while converting, and cycles,
  unknown fields and metatables are rejected. Functions and VM values never cross. Modules never
  see `mlua`, so the language behind `perigee-vm` can change.
- **Sync operations** have bounded CPU and memory, and no I/O, cross-thread locks, re-entry into the
  VM or UI access. A sync operation returning `Pending` is rejected.
- **Async operations** always return an awaitable. Heavy or blocking work goes to bounded workers
  with owned inputs. Results come back through a mailbox tagged with mount generation, owner, task
  and grant epoch, and stale results are dropped and cleaned up.
- **Handles** are opaque tokens bound to pack, mount, owner, provider, type, slot and generation. Only
  the providing module can resolve one, and every use checks liveness. Lua can't index, concatenate,
  serialize or print one. A secrets module offers purpose-specific operations, never a generic
  "reveal".
- **Grants:** what a pack may use is the intersection of its manifest's requests, the app's policy for
  that pack, the user's grants and platform availability. Deny by default, including in debug.
  Grants are checked at `require`, at each call, and before results are returned. Revoking one
  cancels tasks and disposes resources.
- **Imports:** a pack's manifest lists required and optional modules with version ranges. A missing
  required module fails the mount. Optional ones can be checked with a read-only feature query.
  `@perigee/` and `@app/` names are reserved and resolved apart from the pack's own files.
- **Errors** use stable codes (`Denied`, `InvalidArgument`, `StaleHandle`, `Cancelled`, `Deadline`,
  `Limit`) with safe metadata. They never include arguments or field values.

**An HTML parser, done this way:** a crate `myapp-html` outside Perigee depends on `perigee-sdk` and an
HTML library. It ships its descriptor, generated Luau types, fixtures and tests. Its factory exports
`@myapp/html` 1.0:
- `parse(source)` is async. It parses on a worker into a bounded, owned document, registered as a
  handle only if its owner is still alive.
- `title(document)` and `close(document)` are sync.

The app's bridge links the factory, and its policy grants `html.parse` to chosen packs. Lua writes
`local doc = await(require("@myapp/html").parse(source))` inside a task. No parser code, URL loading
or network access enters Perigee. Perigee tests the same mechanics with a synthetic module.

### 2. Native components

A component is a schema plus platform code:

- **Schema** (a descriptor in `schema/`, read by `perigee generate`): a qualified ID, props (type,
  default, reset behavior, docs), events and their order, allowed children, accessibility, required
  grants, supported platforms, lifecycle and measurement. Measurement is one of `Container`
  (Taffy), `Text(recipe)`, `Fixed(metric key)` or `Island(estimate)`. There are no arbitrary
  synchronous native measure callbacks. The schema generates:
  - the Luau types,
  - the Rust validation,
  - the Kotlin (later Swift) prop decoders.
- **Android:** a Kotlin `PerigeeComponent`:
  - decodes props,
  - draws (`@Composable`),
  - supplies fixed sizes per environment,
  - connects and disconnects listeners,
  - resets state when reused.
- **iOS (later):** the same contract in Swift.
- **Built-ins** (`View`, `Text`, `Button`, ...) register through this same registry. If the built-ins
  can't be written with the public API, the API is incomplete.

### 3. Host services (platform capabilities)

Features only the platform has (camera, notifications, biometrics) are modules whose functions are
implemented in Kotlin or Swift. The Rust side is a generic proxy module. Calls go to the platform
asynchronously over the event channel and come back as resolved promises. Nothing waits on the main
thread.

### 4. Pack delivery

The engine never fetches anything. It mounts from one immutable `BundleSnapshot` read from the local
pack store. Getting packs onto the device is a pipeline of swappable stages outside the engine:

```
Audience ─► Resolve ─► Transfer ─► Verify ─► Store ─► Activate ─► BundleSnapshot ─► engine
app data    which      move the    check     blobs    when to     immutable
            bundle     bytes       result    by hash  switch
```

Three ideas make every later delivery feature small:

- **Packs are content-addressed.** A manifest lists every file as `{ path, hash, size }` (BLAKE3).
  A pack's identity is its manifest's hash. `version` is only a label. Blobs are stored once by
  hash and shared across packs, versions and users.
- **A bundle is a set of packs.** It is a manifest of pack manifest hashes: one app state, such as
  a base pack plus feature packs. The engine runs one bundle at a time. Activation swaps the whole
  bundle atomically and keeps the previous one for rollback.
- **The audience is app data.** It is a bag of string attributes the app supplies (`channel`,
  `user`, `cohort`, `app_version`, `platform`, anything else). Perigee never interprets them. Only
  resolvers read them.

| Stage | Trait | First-party plugin now | Plugins anyone can write later (us included) |
|---|---|---|---|
| Resolve | `Resolver`: audience → bundle hash | `Bundled`: the bundle shipped in the app. `Dev` (debug): the latest from `perigee dev` | Channels (stable, beta, dev), per-user or per-cohort bundles, percentage rollouts, pinning one device to a build |
| Transfer | `Transfer`: wanted manifests + blobs already held → missing blobs | Copy from app assets. Dev: WebSocket | Whole archive, missing blobs only (a file-level delta that hashing gives for free), binary deltas against blobs already held (zstd dictionary or bsdiff), mirrors |
| Verify | `PackVerifier`: result + proof → trusted | Trust the app bundle. Dev: debug builds only | Signatures, key rotation, revocation |
| Store | `PackStore` | A directory, garbage-collected by the bundles still reachable | Encrypted or quota-limited stores |
| Activate | `UpdatePolicy`: when to switch | Always the bundled one. Dev: immediately | Next launch, on a quiet screen, staged, crash-loop rollback, halt switch |

What each future feature touches:

- **Channels and per-user bundles** change only which bundle hash the resolver returns. Nothing
  downstream changes. Signatures cover pack manifests. A per-user bundle can be an unsigned set of
  signed packs, as long as the app's policy allows that combination. So the server never has to sign
  per user.
- **Deltas** change only how bytes arrive. Trust never depends on the transfer: the verifier checks
  the rebuilt blobs against the signed hashes, so a broken or hostile delta can't yield a trusted
  pack.
- **Large packs** download only the blobs they lack. Assets shared between versions download once.
- **Rollback** moves the active bundle pointer back.

The stage traits are in `perigee-sdk`, and the data they pass (manifests, hashes, bundles,
`Audience`) is in `perigee-types`. So a delivery plugin, ours or anyone's, depends only on the SDK.
`perigee-pack` runs the pipeline and holds the first-party bundled and dev stages.

## Rules

Each rule is one line, with its reason.

### Boundaries

1. **No app or domain crate in the workspace.** Perigee must build and test without any app. *A
   generic engine that needs one app can't serve two.*
2. **Extensions depend only on `perigee-sdk`** (and `perigee-types`). *Internals can change without
   breaking apps.*
3. **Dependencies follow the layer picture.** An architecture test in CI reads `cargo metadata` and
   fails on a forbidden edge, as the reference app's `arch_tests.rs` does. *Layering decays silently unless a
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
8. **Everything is a plugin, built-ins included.** `View`, `Text`, bundled delivery and the dev
   server register through `Plugin` like any outside crate. There are no private hooks: if a
   first-party plugin needs one, it becomes an SDK extension point for everyone. *This proves
   outside developers can build anything we can.*
9. **No new globals.** Lua gets features only through `require`. *Globals are how the reference app's engine
   grew features it couldn't remove.*
10. **Grants are named and declared, never boolean fields.** *Adding a feature must not edit
   the engine.*
11. **Privileged things reach Lua only as opaque handles.** *Lua can't leak what it can't read.*
12. **Every handle, task and listener has an owner that disposes it.** *Remounts and hot reloads must
    not leak.*

### Data and time

13. **One owner per concept.** Time comes from `Clock`, layout from `perigee-layout`, measurement
    from the `Measurer` trait. *Two owners drift.*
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
19. **Errors are typed per crate and converted at boundaries.** No panic crosses FFI (`catch_unwind` in
    `perigee-ffi`). *A bug in one layer shows up as an error, not a crash.*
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
    platform controls) or a measured performance need. *This keeps the native set from growing into
    the reference app's 50 widgets.*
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
32. **Each delivery feature is a plugin.** Channels, per-user bundles, rollouts and deltas are
    plugins chosen in the composition root, by us or anyone else. Adding one never edits
    `perigee-core`, `perigee-pack` or the stage traits. *If it does, the seam is wrong; fix the
    seam first.*

### Guards (CI)

- An architecture test reads `cargo metadata` (normal, build and dev edges, per target) against an
  allowlist and checks transitive closures for forbidden crates. It enforces rules 1–6.
- A synthetic external plugin (`tests/external-plugin/`), outside the workspace, depends on
  `perigee-sdk` only. It registers a module, a component, an observer and a delivery resolver,
  and a test mounts a pack through it. It proves an outside plugin can reach every extension point
  without an engine edit.
- CI builds a minimal configuration, the interpreter, supported codegen and release.
- `#![forbid(unsafe_code)]` is checked in every crate except `perigee-ffi`.
- `clippy.toml` `disallowed-methods` bans `SystemTime::now`, `std::thread::sleep` and `Instant::now`
  outside named exceptions.
- A generated-code check regenerates bindings and types and fails on a diff.
- `cargo deny` bans app or domain crates and duplicate heavy dependencies.
- The external plugin's resolver acts as a fake channel over a `MemStore`. The test checks that the
  engine remounts the new bundle and can roll back, with no engine code aware of channels.

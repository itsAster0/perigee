# M3 Applications Gate

Milestone 3 adds Protocol v3 handle leases, named grants and revocation, sealed opaque handles,
trust and session isolation, memory pressure trimming, OS permission denial and revocation during
headless work, an external controller plugin, and a real data-backed Course & Attendance Tracker
application.

Run `mise run check`, `mise run check-android`, `mise run check-completions`, `mise run extension-build`,
`mise run tracker-build`, and verify on `emulator-5554`.

## Protocol v3, named grants, opaque handles and leases

- Bumped `PROTOCOL_VERSION` to `3` across Rust (`perigee-types`), Kotlin (`perigee-api`),
  BoltFFI bindings (`perigee-boltffi`), and regenerated `tests/vectors/{messages,sessions}.json`.
- Bumped pack manifest `FORMAT_VERSION` to `2` adding validated `grants` to `PackManifest`,
  `Program`, `ModuleSpec`, and `ComponentSpec`.
- Implemented deny-by-default `GrantPolicy` and `GrantSet` computing the exact three-way
  intersection (`manifest ∩ app policy ∩ user grants`). Enforced grants at `require`
  (`Host::check_module_access`), `call` and component `create`, and before delivering task
  completions or stream updates. Revoking a grant advances `GrantEpoch`, cancels in-flight tasks
  and streams, drops stale deliveries without entering Luau, resets bound handle props, and
  releases affected handles once.
- Implemented sealed Luau userdata (`SealedHandle`) for `Value::Handle(HandleRef)` with a locked
  metatable refusing indexing, mutation, concatenation, serialization, and printing, while
  preserving raw equality for signals. Rejected handles in plain host inputs, `HostEvent`
  payloads, and `ToEngine::Event` wire payloads (`WireError::HandleNotAllowed` /
  `Malformed.HandleNotAllowed`).
- Implemented bounded per-context `HandleTable` (`Limits::handles_per_context`), provider-only
  verification and closure, owner-ancestry enforcement (rejecting child-owned handles bound to
  longer-lived parent nodes), and provider-authorized attachment leases (`Module::authorize_lease`,
  `HandleLease`, Android `ControllerLeaseRegistry` + `NodeScope.attachment`). Detach revokes
  leases without releasing controllers; rotation and snapshot repair issue fresh leases without
  replaying commands; close, owner disposal, mount teardown, and grant or session revocation
  release controllers once. Losing an optional handle resets its property. Losing a
  required handle or a component grant removes the control.
- Added `EngineHandle::{retire_session, memory_pressure}` (and FFI/Kotlin bindings), trimming
  `TextCache` on `MemoryPressure::{Moderate, Critical}` via `AndroidNativeBridge.onTrimMemory`
  while preserving active trees, edits, and drafts.
- Added CLI descriptor and codegen support in `perigee-cli` for `grants` and typed
  `Handle<provider, resource>` across Rust, strict Luau structural brands, and Kotlin decoders,
  included in component and module binding fingerprints.

## External controller plugin and OS permission revocation

- Added external controller plugin `@example/player` and component `@example/player-view` in
  `tests/external-plugin` (production dependencies strictly `perigee-sdk` and `perigee-types`)
  plus `PlayerViewPlugin.kt` using only public `perigee-api` and `perigee-compose` APIs.
- Added `tests/external-plugin/tests/m3_gate.rs` (6 tests) and
  `tests/extension-host/chip-host/test/M3GateTest.kt` proving grant enforcement, sealed handle
  opacity, owner ancestry, detached `Unavailable`, rotation rebind without command replay,
  exact-once cleanup on `Show` hide / `close` / grant revocation, trust isolation, and
  `retire_session`.
- Added `PermissionChecker`, `NativeIntegrationError.PermissionDenied`,
  `NativeIntegrationHost.{startPermissionJob, finishPermissionJob, onPermissionRevoked}`, and
  `AndroidNativeBridge.onPermissionRevoked`, verified in pure-JVM (`NativeIntegrationTest`),
  Android (`AndroidNativeHostTest`, `M3GateTest`), and Rust headless contexts (`m3_gate.rs`).

## Course & Attendance Tracker application

- Built a standalone data-backed application in `samples/tracker/`:
  - Repository plugin `samples/tracker/plugin` (`@tracker/repo`, production dependencies strictly
    `perigee-sdk` and `perigee-types`): named grants `tracker.read` and `tracker.write`, opaque
    `session` handles, isolated `student-a` (8 courses) and `student-b` (6 courses) stores,
    stale offline cache preservation, `(account, op_id)` write deduplication, `reconcile_write`
    for `unknown` outcomes, and exact-once teardown (`tracker_gate.rs`: 6/6 passed).
  - Strict Luau multi-screen app (`samples/tracker/lua/`): brand `Theme` scope (>= 4.5:1 light,
    dark, and high-contrast pairs), `Tabs`, `Stack`, `Sheet` with `can_dismiss` /
    `on_back_blocked`, virtualized `List`, `TextInput` filter, `Switch`, `Catch` boundary
    preserving committed writes, and accessible headings, live regions, labels, and 48 dp targets.
  - Release-lean Android bridge (`samples/tracker/bridge`, verified free of `dev-tools`) and host
    (`samples/tracker/tracker-android`, `allWarningsAsErrors: true`, `TrackerHostTest`: 3/3).

## Follow-up checks

- Set initial grants with the mount. Changing grants on a surface updates both the
  visible mount and any pending replacement. A failed replacement cannot undo revocation.
- Use consecutive session generations. The engine tracks 256 disjoint retired ranges.
  A new range beyond that bound returns `Full` without retiring another account.
  Treat a refused logout as incomplete and close the engine if retirement cannot finish.
- Tracker retains the engine across Android activity recreation. The repository owns
  operation IDs and keeps uncertain writes until reconciliation. Records live in memory.
  After process death the host restores validated launch state only.
- Only debug builds accept Tracker automation extras. The emulator results below
  describe the original build.

## Initial verification

- `mise run check`: PASS (all workspace crates, `arch.rs`, `cargo deny`, `perigee generate --check`,
  strict `luau-analyze`, `tests/external-plugin` 22/22, `samples/tracker/plugin` 6/6, zero
  `dev-tools` in `samples/cards/bridge` and `samples/tracker/bridge`).
- `mise run check-completions`: PASS (8/8).
- `mise run check-android`: PASS (132/132 Kotlin tests across `perigee-api`, `perigee-boltffi`,
  `perigee-compose`, `chip`, `chip-host`, and `tracker-android`, zero compiler warnings).
- Live API 37 emulator (`emulator-5554`):
  - `tests/extension-host/emulator.py` on Protocol v3: PASS (chip recovery/lifecycle, native
    editor insert/delete, foreground/background & activity recreation, 10,000-row fling).
  - Signed R8 release `tracker-release.apk` (`dev.perigee.tracker`, compiled with
    `cmd package compile -m speed -f`): APK 6,773,914 bytes, estimated download 2,938,075 bytes,
    DEX 2,258,284 bytes, `libperigee_bridge.so` 4,282,400 bytes; cold start 174–200 ms.
  - Live accessibility walkthrough (`a11y_audit` + `uiautomator` check):
    - Font scale 1.0×: `headings=1 labeled=15 clickable=11 unlabeled=0 undersized=0 min_dp=48 pass=true`.
    - Font scale 1.3× (restored to 1.0× afterward): `headings=1 labeled=15 clickable=11 unlabeled=0 undersized=0 min_dp=48 pass=true`.
    - Live account switch (`student-b`, session retired & remounted): 6 isolated courses rendered,
      `pass=true`.
    - Live grant revocation (`revoke:tracker.read`): course data hidden immediately and revoked
      banner displayed.
  - Release trace capture (`atrace -a dev.perigee.tracker view gfx input`, 3.47 MB): verified
    release `android.os.Trace` markers `perigee.apply:1..3` (3), `perigee.compose:1..3` (3), and
    `perigee.measure` (98) with zero domain strings or PII in the trace.

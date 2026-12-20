# M1.5 Extension Gate

The standalone workspace in `tests/external-plugin` uses only `perigee-sdk` and
`perigee-types` in production dependencies. Its Android library imports only public
`perigee-api` and `perigee-compose` APIs. Both hosts link the same bridge ABI from
separate Cargo workspaces using the neutral crate name `perigee-bridge`
(`libperigee_bridge.so`, `perigeeEngine`) so BoltFFI emits identical symbols.

Run `mise run check`, `mise run check-android`, `mise run check-completions`,
`mise exec -- uv run --no-project tests/extension-host/cost_matrix.py`,
`mise run extension-build` and `mise exec -- uv run --no-project tests/extension-host/emulator.py`.

## Task 17: External chip component

- Registration rejected missing, duplicate and mismatched controls. Reversing plugin
  order selected the same binding. Both codecs rejected invalid values. Strict Luau
  and editor completion accepted the chip and optional press handler.
- `chip-host` replayed all four shared sessions and `@example/chip` lifecycle checks
  against the generated registry through `perigee-compose`'s public `SurfaceReplay`
  test seam. Tree checkpoints, reply bytes and generated provider fixtures matched.
- On the API 37 emulator at 420 dpi the first attachment failed deliberately and retry
  received a snapshot. The chip had a 12 dp outer inset, 48 dp touch target, matching
  measured/drawn label baseline, public `textStyleFor(recipe)` typography, accent fill
  switching to brand and back, one binding reset under same-key replacement, two
  connects/disconnects across removal and recreation, and zero presses from retired
  emitters.

## Task 18: Worker execution and module dispatch

- `perigee-types`, `perigee-sdk` and `perigee-vm` expose versioned `ModuleSpec`,
  `ModuleFactory`, `Module`, `Reply::{Ready, Pending, Stream}`, `PendingWork::{Worker, Deferred}`,
  `Responder` and `ExitGuard` with zero private hooks.
- `perigee-cli` generates typed Rust module traits/adapters (`modules.rs`) and strict
  Luau module wrappers (`*.luau`) from `schema/modules/*.json`.
- `perigee-core` (`workers.rs`, `modules.rs`) enforces bounded `ValueLimits`, declared
  imports, reply-mode checks, 2-per-plugin / 4-pool worker caps, deferred submissions
  without parking worker threads, caller deadlines keeping execution slots charged until
  `ExitGuard` drops, worker panic retirement and shared-session isolation across mounts.
- `perigee-luau` + `lua/std/tasks.luau` implement scoped `require`, `ui.has_module`,
  `ui.spawn`/`ui.await`, interleaved coroutines resumed in fresh batches, `Catch` routing
  and silent stale-completion drops.
- External end-to-end tests (`tests/external-plugin/tests/m15_gate.rs`) verified the
  strict Luau save-panel reducer (`tests/extension-host/lua/save_panel.luau`) across
  `not_sent`/`rejected`/`confirmed`/`unknown`, double-tap deduplication, shared retry
  budget and lost-response reconciliation with exactly one actual send.

## Task 19: Owner-bound subscriptions

- `perigee-core/src/streams.rs` and `lua/std/streams.luau` implement `StreamMode::State`
  (atomic initial snapshot, 10,000-snapshot coalescing, base-version patch check with
  snapshot resync on gaps, live `RefreshError`) and `StreamMode::Ordered` (100 identical
  items preserved in order, bounded item/byte queues, visible `Limit` overflow and
  visible termination on consumer throw).
- `tests/extension-host/lua/live_status.luau` type-checks and runs identically against
  both `@example/work` and a plain Luau fake without casts.
- Verified recycled `For`/`Show` cell isolation, disconnect-vs-late-reply races,
  fault-isolated observers with duplicate flood capping, private-data redaction and
  1,000 headless mount/dispose cycles returning active jobs and listeners to zero.
- Before real services in M3, add grant revocation during streams, stale opaque handles
  and cross-trust-domain isolation tests.

## Task 20: Native plugin lifecycle, headless gate and cost matrix

- `android/perigee-api/src/NativeIntegration.kt`, `android/perigee-compose/src/AndroidNativeHost.kt`
  and `tests/external-plugin/chip/src/ChipNativePlugin.kt` provide unprivileged Android
  plugin registration, manifest/dependency/conflict checks, process lifecycle hooks,
  activity-scoped listener cleanup and off-callback-thread `NativeEvent` routing.
- `perigee-core/src/headless.rs` runs host-owned headless contexts without a renderer,
  rejecting UI ops with `Unavailable`, isolating headless faults from UI boundaries,
  never marking UI mounts healthy, sharing `host_heap_bytes` with UI mounts and routing
  bounded, expiring `HostEvent`s.
- On the API 37 emulator (`emulator.py`), `ChipNativePlugin` verified `startups=1`,
  repeated foreground/background transitions, two orientation-change activity recreations
  with zero leaked listeners (`attached == detached + 1`, `active=1`, `listeners=1`) and
  one delivery per attachment through a non-exported receiver. Neither a launcher extra nor
  a shell broadcast delivered the injected payload.
- Verified across all suites: `mise run check` (including `m15_gate` 8/8, `perigee-core`
  84/84, `perigee-luau` 75/75, `perigee-cli` 43/43), `mise run check-completions` (8/8)
  and `mise run check-android` (73/73 Kotlin tests with `allWarningsAsErrors: true`).

### Codegen scaling matrix (`cost_matrix.py`, 1 component + 1 module per provider)

| Providers (N) | Generate (ms) | `components.rs` | `modules.rs` | Luau (`.luau`) | Kotlin (`Components.kt`) | Total generated |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 9.05 | 522 B / 16 L | 0 B / 0 L | 458 B / 18 L | 519 B / 16 L | 1,499 B / 50 L |
| 1 | 6.22 | 1,985 B / 48 L | 3,975 B / 94 L | 5,136 B / 174 L | 1,594 B / 46 L | 12,690 B / 362 L |
| 10 | 9.62 | 15,170 B / 336 L | 35,817 B / 805 L | 47,238 B / 1,578 L | 11,266 B / 316 L | 109,491 B / 3,035 L |
| 50 | 25.89 | 73,770 B / 1,616 L | 177,337 B / 3,965 L | 234,358 B / 7,818 L | 54,261 B / 1,516 L | 539,726 B / 14,915 L |

Marginal cost (`N=0 -> N=50`): `0.34 ms` and `+10.8 KB` (`+297.3` lines) per provider.

### Minimal vs. plugin bridge dependency and size audit

| Bridge | Unique normal crates | Delta vs. minimal | Forbidden (`iroh`/`gpui`/`tokio`/dev) | Unstripped arm64 `.so` |
|---|---:|---|---:|---:|
| Minimal (`samples/cards/bridge`) | 89 | baseline | 0 (`dev-tools` off) | 46,818,896 B (3,625,448 B stripped in APK) |
| Plugin (`tests/extension-host/bridge`) | 90 | +1 (`example-chip`) | 0 (M1.5 baseline; M2 enables `perigee-ffi/dev-tools`) | 47,793,776 B (+952 KiB unstripped) |

In M2, `mise run check` enforces that the shipping minimal bridge (`samples/cards/bridge`) keeps
`dev-tools` disabled, while the standalone debug fixture bridge (`tests/extension-host/bridge`)
enables `perigee-ffi/dev-tools` for `dev_emulator.py` (and `perigee-core` uses `rustix` for
thread CPU time).

Privileged services remain deferred to M3 and iOS delegate tests to M4.

# M2 Interaction Gate

**Stabilization pending.** Verify live IME composition across design changes, cancelled back
gestures, fast flings during stalls and 10,000-row release traces before closing M2.

Milestone 2 adds Protocol v2 island measurement, live provider catalog switching,
M2 built-in controls and Compose navigation, Luau navigation and virtualized lists,
debug-only hot reload and inspection, and external island verification.

Run `mise run check`, `mise run check-android`, `mise run check-completions`,
`mise run extension-build`, then `mise exec -- uv run --no-project` with
`tests/extension-host/emulator.py` and `tests/extension-host/dev_emulator.py`.

## Protocol v2, islands and live design switching

- Bumped `PROTOCOL_VERSION` to `2` across Rust (`perigee-types`), Kotlin (`perigee-api`)
  and `tests/vectors/{messages,sessions}.json`.
- Added `MeasureRev`, `ToEngine::IslandReport`, `Op::Place.measure_rev`, `NodeRecord.measure_rev`,
  `MetricsKey.selection` and public `NodeScope.reportSize(widthPx, heightPx)`.
- `perigee-layout` and `perigee-core` enforce explicit initial island estimates, monotonic
  `MeasureRev` preserved across paint-only updates, bounded coalescing per island, stale/reordered
  report rejection and bounded oscillation retries entering layout recovery.
- `perigee-sdk`, `perigee-core` and `android/perigee-compose` retain the validated provider
  catalog and implement `SurfaceHost.selectDesign(design, overrides)` (validating completeness,
  fingerprints, behaviors, variants and metrics before touching a live surface, draining accepted
  edits, isolating `MetricsKey.selection`, reconnecting emitters and rolling back on failure).

## Built-in controls, virtualized lists and navigation

- Added nine built-in schemas in `crates/perigee-builtins/schema/components/` (`Switch`, `Slider`,
  `Image`, `TextInput`, `List`, `Stack`, `Screen`, `Tabs`, `Sheet`) with generated Rust, Luau,
  Kotlin and `providers.json` fixtures and Material 3 bindings in `android/perigee-compose`
  (`M2Controls.kt`, `Navigation.kt`).
- `TextInput` owns native `TextFieldValue` composition, cursor and selection, ignores stale
  `edit_seq` replacements, defers replacements during IME composition, clamps UTF-16 boundaries
  and reports island sizes via `reportSize`.
- Added strict Luau `lua/std/nav.luau` (`create_stack`, `create_tabs`, `create_sheet`, monotonic
  `instance_id`, `can_dismiss`/`on_back_blocked`, exact-once transition tokens, bounded mounted
  screens, deep-link queue, versioned snapshot/restore with removed-route fallback),
  `lua/std/list.luau` (Fenwick-tree `virtual_list` for 10,000+ rows, anchor preservation, pinned
  focused editor, `utf16` helpers) and debug-only `lua/std/inspect.luau`.
- Bind `Stack.pending_token` to the active native gesture token, or zero when idle.
  On reconnect the renderer cancels that exact token. A late cancellation cannot
  dismiss a newer gesture. The deep-link queue keeps the newest 32 entries by
  default. Set `max_deep_links` to change capacity and `on_deep_link_dropped` to
  observe eviction of the oldest entry.

## Debug hot reload, inspector and external island

- Added zero-dependency RFC 6455 WebSocket `perigee dev` server in `crates/perigee-cli/src/dev.rs`
  (strictly excluded from shipped bridges; verified via `cargo tree`).
- `EngineHandle::reload_candidate` validates syntax, imports, compatibility and memory budget
  before replacing a live mount, marking rejected builds `ReloadState::Stale` while keeping the
  working screen active. `EngineHandle::inspect` and `ui.debug_inspect()` return `Unavailable`/`nil`
  in release builds.
- Added external island `@example/island-box` (`tests/external-plugin`, production deps strictly
  `perigee-sdk` + `perigee-types`), strict Luau `tests/extension-host/todo/todo.luau`, and
  end-to-end gate suites `tests/external-plugin/tests/m2_gate.rs` (4/4) and
  `tests/extension-host/chip-host/test/M2GateTest.kt` (2/2).

## Verification

- Stabilization tree: `mise run check` (452 Rust tests, external workspaces included),
  `mise run check-android` (99 Kotlin tests) and `mise run check-completions` (8/8) — PASS.
- Live API 37 emulator (`emulator-5554`): `extension-build` + `emulator.py` passed both chip
  rendering/recovery and native lifecycle/recreation checks on Protocol v2.
- On API 37, the chip fixture typed `fixture42` into a native editor and deleted the final
  character. Luau rendered `Echo fixture4`. This checks edit delivery. Composition and
  selection during a renderer change still need a live walkthrough.
- The API 37 debug host launched the Todo pack with 10,000 rows. A native fling
  reached row 40 with at most 24 mounted rows at both sampled endpoints.
  The headless list test reached row 10,000 and rejected stale viewport updates.
  Frame timing and scrolling during a deliberate stall remain open.
- Hot reload and inspection compile only with the `dev-tools` feature. `mise run check` fails
  if the Cards bridge enables it.
- `tests/extension-host/dev_emulator.py` passed five runs on API 37. An edit reached the
  running screen, the inspector returned the live tree, and a broken edit left the working
  screen in place.
- Open: the turn limits need calibrating. Twice, the first launch after an install and a heavy
  host build stopped with `the script ran for too long`, because the limit counted time spent
  waiting for the CPU. A turn now gets 250 ms of CPU time (`turn_ms`) and 2,000 ms in all
  (`turn_elapsed_ms`). Hosts set both in `Limits`. Eleven first launches after an install then
  started, six of them with half of the host's cores busy. Settle the defaults from release traces on
  slow devices.

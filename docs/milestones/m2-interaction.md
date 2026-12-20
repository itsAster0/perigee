# M2 Interaction Gate

Milestone 2 adds Protocol v2 island measurement, live provider catalog switching,
M2 built-in controls and Compose navigation, Luau navigation and virtualized lists,
debug-only hot reload and inspection, and external island verification.

Run `mise run check`, `mise run check-android`, `mise run check-completions`,
`mise run extension-build` and `mise exec -- uv run --no-project tests/extension-host/emulator.py`.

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

## Debug hot reload, inspector and external island

- Added zero-dependency RFC 6455 WebSocket `perigee dev` server in `crates/perigee-cli/src/dev.rs`
  (strictly excluded from shipped bridges; verified via `cargo tree`).
- `EngineHandle::reload_candidate` validates syntax, imports, compatibility and memory budget
  before replacing a live mount, marking rejected builds `ReloadState::Stale` while keeping the
  working screen active. `EngineHandle::inspect` and `ui.debug_inspect()` return `Unavailable`/`nil`
  in release builds.
- Added external island `@example/island-box` (`tests/external-plugin`, production deps strictly
  `perigee-sdk` + `perigee-types`), strict Luau `tests/extension-host/lua/todo.luau`, and
  end-to-end gate suites `tests/external-plugin/tests/m2_gate.rs` (4/4) and
  `tests/extension-host/chip-host/test/M2GateTest.kt` (2/2).

## Verification

- `mise run check` (including `perigee-core` 79, `perigee-luau` 88, `perigee-cli` 54,
  `perigee-layout` 49, `perigee-types` 35, `perigee-sdk` 28, `perigee-ui` 21, `perigee-ffi` 14,
  `perigee-test` 11, `example-chip` 14, `cards` 4, `diagnostics` 3) — PASS.
- `mise run check-completions` (8/8) and `mise run check-android` (85/85 Kotlin tests under
  `allWarningsAsErrors: true`) — PASS.
- Live API 37 emulator (`emulator-5554`): `extension-build` + `emulator.py` passed both chip
  rendering/recovery and native lifecycle/recreation checks on Protocol v2.
- Live interactive IME/back-gesture emulator walkthroughs and 10,000-row release-build frame
  traces remain deferred to hardware/M3 release profiling.

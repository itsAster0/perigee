# Perigee

A mobile application framework built with **Rust** and **Luau**.

Write screens and UI logic in strict, typed Luau. A dedicated Rust engine thread runs the sandboxed
VM, reactive UI tree, and Taffy layout off the main thread, and native platform renderers draw real
native controls on **Android View** and **iOS UIKit**.

The Jetpack Compose renderer (`perigee-compose`) is deprecated. Use `perigee-view` for Android.

> [!WARNING]
> **Alpha software — APIs can change at any time.**
>
> Perigee is in early alpha and is **not ready for production use**. Public APIs, `@perigee/std`,
> the binary wire protocol, pack format, and generated bindings are not frozen. Expect breaking
> changes without deprecation periods.

## Why Perigee

- **Real native views, zero main-thread script work.** Luau execution, tree updates, and Taffy
  layout run on a dedicated Rust engine thread. The Android/iOS main thread only applies minimal
  layout/prop batches and handles scrolling, gestures, and input.
- **Fine-grained updates, no VDOM diffing.** Screen setup runs once on mount. Signals update only
  the exact props and nodes that changed.
- **Pixel-exact text measurement.** Off-main text measurement shares the same immutable typography
  inputs as native drawing (`StaticLayout`/`BoringLayout` on Android, TextKit 2 on iOS), so wrapped
  lines match what hits the screen.
- **Lean native hosts.** Perigee uses a retained Android `View`
  renderer (`android/perigee-view`, ~33% smaller release APK and ~89% smaller DEX than Compose on
  the Cards sample), plus UIKit with Liquid Glass support on iOS 26+.
- **Plugin-first extensibility.** Built-in controls and pack delivery use the exact same public
  `perigee-sdk` and renderer contracts as third-party plugins. Heavy compute, storage, OS services,
  and custom native views live in small Rust/native plugins—never hardcoded into the engine.

## A quick look

Screens are plain strict Luau modules using `@perigee/std`:

```luau
--!strict
local ui = require("@perigee/std")

return function()
	local count, setCount = ui.signal(0)

	return ui.View({
		style = { direction = "row", gap = ui.sm, align = "center", padding = ui.md },
		ui.Text({
			text = function() return `Count: {count()}` end,
			role = "title",
		}),
		ui.Button({
			label = "Add",
			on_press = function() setCount(count() + 1) end,
		}),
	})
end
```

## How it works

```text
Luau packs (@perigee/std: signals, components, Show/For/Catch/Theme, nav, list)
        │  sandboxed VM (perigee-luau behind perigee-vm)
        ▼
Rust engine thread (perigee-core)
  ├── perigee-ui      tree transactions, ownership, grants, opaque handles
  ├── perigee-layout  persistent Taffy tree in physical pixels + text cache
  └── perigee-pack    content-addressed, BLAKE3-verified immutable bundles
        │  revisioned binary batches ▲ events, environment, sync text measure
perigee-ffi + native adapters (BoltFFI, isolated behind Perigee interfaces)
        │
Native renderers (android/perigee-view · ios/PerigeeUIKit)
```

## What works today

| Area | Status | Notes |
|---|---|---|
| **Core & Luau runtime** | Working | Sandboxed Luau VM, signals, owners, `Show`/`For`/`Catch`/`Theme`, navigation, 10k+ virtualized lists, Protocol v5 (`ShiftChildren`, `SetText`), grants, opaque handles, controller leases |
| **Built-in controls** | Working | 13 controls: `View`, `Text`, `Button`, `Scroll`, `Image`, `Switch`, `Slider`, `TextInput`, `List`, `Stack`, `Screen`, `Tabs`, `Sheet` |
| **Android renderer** | Working | `perigee-view` (default, Material 3, and pluggable Retro designs with live switching) |
| **iOS renderer** | Working | `PerigeeUIKit` (TextKit 2, direct `UIView.frame`, VoiceOver semantics, edge-swipe/sheet navigation, Liquid Glass on iOS 26+) |
| **Tooling & CLI** | Working | `perigee new/init/build/run/check/test/dev/generate/doctor`, schema-driven Rust/Luau/Kotlin/Swift codegen, debug WebSocket hot reload |
| **Samples** | Working | **Cards** (200-card feed on Android Compose, Android View, iOS UIKit, and headless) and **Tracker** (multi-screen data-backed app with grants & offline cache) |

Remaining verification items (quiet-host release benchmarks, older OS versions like Android API
28–34 and iOS 17, physical-device traces, and optional proofs) are tracked in
[docs/BACKLOG.md](docs/BACKLOG.md).

## Benchmarks

Matched 200-card release benchmarks on Android emulator (API 37, 60 Hz) and iOS simulator
(iPhone 18 Pro, iOS 27.3, 60 Hz), plus headless release engine timings on Apple M4. Full tables,
environment details, and methodology live in [docs/benchmarks.md](docs/benchmarks.md). Emulator
and simulator numbers are provisional until measured on physical hardware.

- **Android View vs plain Jetpack Compose:** cold `displayed` **153 ms** vs `237 ms`, cold `usable`
  **226 ms** vs `237 ms`, warm mount **48.4 ms** vs `55.6 ms`, `edit` **17.3 ms** vs `18.0 ms`,
  `reorder` **19.4 ms** vs `25.6 ms`, `bulk` (200 cards) **28.7 ms** vs `39.9 ms`, palette switch
  **18.5 ms** vs `29.2 ms`, font scale **33.0 ms** vs `45.7 ms`, settled PSS **35.5 MiB** vs
  `36.2 MiB` (empty host **13.4 MiB** vs `18.9 MiB`, `0 ms` idle CPU), and lower Java allocations
  on `edit` (`12.0` vs `12.8 KiB`), `reorder` (`28.0` vs `54.4 KiB`), and `bulk` (`1.11` vs
  `1.30 MiB`).
- **iOS `PerigeeUIKit` vs native UIKit / SwiftUI (5 cold runs each):** 200 cards committed in
  **289.7 ms** vs `386.8 ms` / `387.8 ms`, `0.0 ms/s` scroll hitch (0.0–0.0 across all 5 runs),
  **3.7 ms/s** burst hitch vs `175.8` / `53.4 ms/s`, `edit` commit **1.9 ms** vs `2.6` / `8.7 ms`,
  `reorder` commit **3.6 ms** vs `72.3` / `14.2 ms`, `bulk` commit **20.4 ms** vs `73.8` /
  `56.3 ms`, and post-run footprint **31.9 MiB** vs `81.7` / `77.5 MiB`.
- **Headless Rust engine:** `tap_add` **35.9 µs**, `edit_1_card` **43.1 µs**, `reorder_200`
  **165.6 µs**, `mount_200_warm` **4.02 ms**, `mount_1000_warm` **18.70 ms**, and virtualized
  10,000-item `ui.List` mount in **3.43 ms** (34 live nodes, `14.8 µs` same-window scroll).

## Quick start

### Prerequisites

Toolchains (Rust, Kotlin Toolchain, Java, `luau`, `luau-lsp`, `cargo-deny`, `boltffi_cli`, `uv`)
are managed with [mise](https://mise.jdx.dev).

- **Android builds:** Android SDK + NDK `28.2.13676358`
- **iOS builds:** macOS + Xcode

### Run the checks

```sh
mise install
mise run check
```

### Try the sample apps

```sh
# Android (unit tests, zero-Compose Cards release APK, and Tracker debug APK)
mise run check-android
mise run cards-view-build
mise run tracker-build

# iOS (macOS API tests, booted simulator UIKit + BoltFFI suites, and Cards app)
mise run check-ios
mise run check-ios-simulator
mise run ios-cards
```

### Scaffold a new app

```sh
cargo run -p perigee-cli -- new my-app --dir ../my-app --perigee-root .
```

### Share Luau code between packs

List both folders in `perigee.json` under `packs`. Give each pack an ID, version and entry in
`pack.json`. For a pack named `mod-a`, use `require("@mod-a")` for its entry or
`require("@mod-a/foo")` for `foo.luau`. Run `perigee generate --app <app>` after changing
imports. The CLI follows literal imports across packs and checks each member before packaging.
Relative paths stay within their pack. Members share a VM and the entry pack's grants.

### Query HTML

List `crates/perigee-plugin-html` alongside `crates/perigee-builtins` in the app's plugins.
Link the HTML crate in the bridge and register `HtmlPlugin::default()` or set limits with
`HtmlPlugin::builder()`. The entry pack must request `html.parse` and the host must grant it.

```luau
--!strict
local html = require("@perigee/html")
local doc = html.parse({ html = "<p>One &amp; two</p>" })
local paragraph = html.select_first({ doc = doc, selector = "p" })
html.close({ doc = doc })
return if paragraph then paragraph.text else ""
```

The parser supports tag, ID, class and attribute selectors, child and descendant combinators,
and comma-separated lists. Scripts are returned as text and never executed. Use
`html.text_async({ html = source })` for cancellable text extraction on a worker.

### Common `mise` tasks

| Command | What it does |
|---|---|
| `mise run check` | Formatting, Clippy, Rust tests, architecture guards, `cargo deny`, codegen drift, strict `luau-analyze`, headless & external plugin tests |
| `mise run check-release` | Minimal core release build plus release interpreter and native Luau codegen safety tests |
| `mise run check-android` | Regenerates bindings/assets and runs Kotlin tests across Android and plugin modules |
| `mise run check-ios` | Builds and tests the transport-independent `PerigeeAPI` Swift package on macOS |
| `mise run check-ios-simulator` | Runs `PerigeeUIKit`, real BoltFFI adapters, and `PerigeeCards` unit + UI tests on a booted iOS Simulator |
| `mise run check-ios-release` | Checks release simulator dead stripping, link map, dSYM UUID, and symbol lookup |
| `mise run generate` | Regenerates Rust validators, Luau modules, Kotlin/Swift codecs, and app manifests from schemas |
| `mise run check-completions` | Verifies Luau LSP editor completions against built-in and external component schemas |

## Repository layout

| Path | Contents |
|---|---|
| `crates/` | Rust workspace (`perigee-types`, `perigee-sdk`, `perigee-vm`, `perigee-luau`, `perigee-pack`, `perigee-builtins`, `perigee-ui`, `perigee-layout`, `perigee-core`, `perigee-ffi`, `perigee-cli`, `perigee-test`) |
| `lua/std/` | `@perigee/std` strict Luau runtime |
| `android/` | `perigee-api`, `perigee-boltffi`, `perigee-view`, `perigee-compose` (deprecated) |
| `ios/` | `PerigeeAPI` & `PerigeeUIKit` (transport-independent), plus `BoltFFI` and `BoltFFI-Tracker` adapters |
| `samples/` | `cards/`, `tracker/`, `cards-reference/`, and `bench/` (Android & iOS benchmark harnesses) |
| `tests/` | `external-plugin/`, `extension-host/`, `luau-tools/`, `vectors/`, `text-corpus/` |
| `docs/` | Design spec, architecture rules, milestone reports, backlog, spikes, and research |

## Documentation

| Document | Topic |
|---|---|
| [Design spec](docs/superpowers/specs/2026-12-18-perigee-design.md) | Goals, protocol, layout, theming, error handling, and milestones |
| [Architecture](docs/ARCHITECTURE.md) | Crate layers, extension contracts, resource accounting, and CI guards |
| [Milestone reports](docs/milestones/) | Gate results for [M1](docs/milestones/m1-cards.md), [M1.5](docs/milestones/m1-extensions.md), [M2](docs/milestones/m2-interaction.md), [M3](docs/milestones/m3-applications.md), and [M4](docs/milestones/m4-renderers.md) |
| [Backlog](docs/BACKLOG.md) | Open verification items, older OS/device coverage, and deferred roadmap |
| [Benchmarks](docs/benchmarks.md) | Reference workloads, procedure, and measurement rules |
| [Spikes](docs/spikes/) & [Research](docs/research/) | Platform measurement spikes, arm64 Luau, BoltFFI, and design research |

## License

[MIT](LICENSE)

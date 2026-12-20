# Perigee

A mobile application framework built with **Rust** and **Luau**.

Write screens and UI logic in strict, typed Luau. A dedicated Rust engine thread runs the sandboxed
VM, reactive UI tree, and Taffy layout off the main thread, and native platform renderers draw real
native controls—**Android `View`** (zero Compose), **Jetpack Compose**, and **iOS UIKit**.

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
- **Lean native hosts.** Choose between Jetpack Compose or a zero-Compose retained Android `View`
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
Native renderers (android/perigee-view · android/perigee-compose · ios/PerigeeUIKit)
```

## What works today

| Area | Status | Notes |
|---|---|---|
| **Core & Luau runtime** | Working | Sandboxed Luau VM, signals, owners, `Show`/`For`/`Catch`/`Theme`, navigation, 10k+ virtualized lists, Protocol v3 grants, opaque handles, controller leases |
| **Built-in controls** | Working | 13 controls: `View`, `Text`, `Button`, `Scroll`, `Image`, `Switch`, `Slider`, `TextInput`, `List`, `Stack`, `Screen`, `Tabs`, `Sheet` |
| **Android renderers** | Working | `perigee-compose` (Material 3) and zero-Compose `perigee-view` (default, Material 3, and pluggable Retro designs with live switching) |
| **iOS renderer** | Working | `PerigeeUIKit` (TextKit 2, direct `UIView.frame`, VoiceOver semantics, edge-swipe/sheet navigation, Liquid Glass on iOS 26+) |
| **Tooling & CLI** | Working | `perigee new/init/build/run/check/test/dev/generate/doctor`, schema-driven Rust/Luau/Kotlin/Swift codegen, debug WebSocket hot reload |
| **Samples** | Working | **Cards** (200-card feed on Android Compose, Android View, iOS UIKit, and headless) and **Tracker** (multi-screen data-backed app with grants & offline cache) |

Remaining verification items (quiet-host release benchmarks, older OS versions like Android API
28–34 and iOS 17, physical-device traces, and optional proofs) are tracked in
[docs/BACKLOG.md](docs/BACKLOG.md).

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
| `android/` | `perigee-api`, `perigee-boltffi`, `perigee-view` (zero-Compose), `perigee-compose` |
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

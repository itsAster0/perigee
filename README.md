# Perigee

Perigee is an application framework built with Rust and Luau. Screens and UI logic live in strict
Luau packs, a dedicated Rust engine thread runs the VM, UI tree, and Taffy layout, and native
renderers draw the result—Jetpack Compose or retained Android `View` on Android, and UIKit on iOS.

> **Status: Alpha — breaking changes are expected.**
>
> Perigee is under active development and is not ready for production use. Public APIs, the wire
> protocol, pack format, and generated bindings are unfrozen and may change without backward
> compatibility.
>
> - **Implemented (M0–M4):** Sandboxed Luau VM (`@perigee/std` signals, owners, control flow,
>   themes, navigation, virtualized lists), Protocol v3 (named grants, opaque handles, controller
>   leases, island measurement), 13 built-in controls, debug hot reload (`perigee dev`),
>   `android/perigee-compose`, zero-Compose `android/perigee-view`, `ios/PerigeeUIKit` (TextKit 2,
>   Liquid Glass on iOS 26+), `perigee` CLI scaffolding/build/test, and the Cards and Tracker
>   samples.
> - **Open verification & roadmap:** Remaining emulator/simulator benchmarks, older OS versions
>   (Android API 28–34, iOS 17), physical-device traces, and optional portability proofs are
>   tracked in [docs/BACKLOG.md](docs/BACKLOG.md).

## How it works

```text
Luau packs (@perigee/std: signals, components, Show/For/Catch/Theme, nav, list)
        │  thread-local sandboxed VM (perigee-luau behind perigee-vm)
        ▼
Rust engine thread (perigee-core)
  ├── perigee-ui      validated tree transactions, owners, grants, handles, ops
  ├── perigee-layout  persistent Taffy tree in physical pixels + text cache
  └── perigee-pack    content-addressed, verified immutable bundles (BLAKE3)
        │  revisioned binary batches ▲ events, env, acks, sync text measure
perigee-ffi + native adapters (BoltFFI, isolated behind Perigee interfaces)
        │
Native renderers (android/perigee-view, android/perigee-compose, ios/PerigeeUIKit)
```

- **Off the UI thread:** Lua execution, tree updates, Taffy layout, and text queries run on the
  engine thread. The platform UI thread owns rendering, scrolling, and input and never waits on Lua.
- **Fine-grained updates:** Components run once on mount. Reactive props bind to signals and update
  only the affected nodes, with no virtual tree diffing.
- **Exact text measurement:** Layout snaps to physical pixels, and off-main measurement shares the
  same immutable typography recipe as native drawing so wrapped lines match what is rendered.
- **Primitives in Rust & native, features in Luau:** Ship screens and product features in Luau
  packs with debug hot reload (`perigee dev`). Expose compute hot paths, storage, custom controls,
  and OS services as Rust modules or native component plugins without modifying the engine.
- **Equal extension path:** Built-in controls and pack delivery use the same public `perigee-sdk`
  and renderer contracts as third-party plugins. Apps compose their chosen plugins and design
  systems in a small bridge crate.

## Example screen

```luau
--!strict
local ui = require("@perigee/std")

return function()
	local count, setCount = ui.signal(0)
	return ui.View({
		style = { direction = "row", gap = ui.sm, align = "center", padding = ui.md },
		ui.Text({ text = function() return `Count: {count()}` end, role = "title" }),
		ui.Button({ label = "Add", on_press = function() setCount(count() + 1) end }),
	})
end
```

## Repository layout

| Path | Contents |
|---|---|
| `crates/` | Rust workspace: `perigee-types`, `perigee-sdk`, `perigee-vm`, `perigee-luau`, `perigee-pack`, `perigee-builtins`, `perigee-ui`, `perigee-layout`, `perigee-core`, `perigee-ffi`, `perigee-cli`, `perigee-test` |
| `lua/std/` | `@perigee/std` Luau runtime: signals, owners, components, control flow, theme scopes, navigation, and virtualized lists |
| `android/` | Kotlin modules: `perigee-api` (protocol & contracts), `perigee-boltffi` (transport adapter), `perigee-view` (zero-Compose retained View renderer), `perigee-compose` (Compose renderer) |
| `ios/` | Swift packages: `PerigeeAPI` & `PerigeeUIKit` (transport-independent), plus `BoltFFI` and `BoltFFI-Tracker` adapters |
| `samples/` | `cards/` (Luau pack, bridge, Android Compose/View apps, iOS app, headless tests), `tracker/` (data-backed Course & Attendance Tracker), `cards-reference/` (plain Compose baseline), `bench/` (Android & iOS benchmark harnesses) |
| `tests/` | `external-plugin/` & `extension-host/` (standalone plugin proofs), `luau-tools/` (strict type & LSP completion probes), `vectors/` (cross-language protocol vectors), `text-corpus/` |
| `docs/` | Design spec, architecture rules, implementation plan, milestone reports, backlog, spikes, and research |

## Developing

Toolchains (Rust, Kotlin Toolchain, Java, `luau`, `luau-lsp`, `cargo-deny`, `boltffi_cli`, `uv`) are
managed with [mise](https://mise.jdx.dev). Android builds require the Android SDK and NDK; iOS
builds require macOS and Xcode.

```sh
mise install
mise run check
```

Common tasks:

| Command | What it does |
|---|---|
| `mise run check` | Formatting, Clippy, Rust tests (including architecture guards), `cargo deny`, codegen drift, strict `luau-analyze`, headless tests, and external plugin checks |
| `mise run check-release` | Minimal core release build plus release interpreter and native Luau codegen safety tests |
| `mise run check-android` | Regenerates bindings/assets and runs Kotlin unit tests across Android and plugin modules |
| `mise run check-ios` | Builds and tests the transport-independent `PerigeeAPI` Swift package on macOS |
| `mise run check-ios-simulator` | Runs `PerigeeUIKit`, real BoltFFI adapters, and `PerigeeCards` unit/UI tests on a booted iOS Simulator |
| `mise run check-ios-release` | Checks release simulator dead stripping, link map, dSYM UUID, and symbol lookup |
| `mise run generate` | Regenerates Rust validators, Luau modules, Kotlin/Swift codecs, and app manifests from schemas |
| `mise run check-completions` | Verifies Luau LSP editor completions against built-in and external component schemas |
| `mise run cards-view-build` | Builds the zero-Compose retained View release APK and runs release payload/manifest hygiene checks |
| `mise run tracker-build` | Builds the Tracker Android APK with verified native bindings and assets |

## Documentation

| Document | Topic |
|---|---|
| [Design spec](docs/superpowers/specs/2026-12-18-perigee-design.md) | Goals, protocol, layout, theming, error handling, and milestone roadmap |
| [Architecture](docs/ARCHITECTURE.md) | Crate layers, extension contracts, resource accounting, and 40 rules with CI guards |
| [Implementation plan](docs/superpowers/plans/2026-12-18-m1-cards.md) | M0 experiments, M1 Cards tasks, and M1.5 extension checks |
| [Milestone reports](docs/milestones/) | Gate results for [M1](docs/milestones/m1-cards.md), [M1.5](docs/milestones/m1-extensions.md), [M2](docs/milestones/m2-interaction.md), [M3](docs/milestones/m3-applications.md), and [M4](docs/milestones/m4-renderers.md) |
| [Backlog](docs/BACKLOG.md) | Open verification items, older OS/device coverage, and deferred roadmap |
| [Benchmarks](docs/benchmarks.md) | Reference workloads, procedure, and measurement rules |
| [Spikes](docs/spikes/) & [Research](docs/research/) | Platform measurement spikes, arm64 Luau, BoltFFI, and design research reports |

## License

[MIT](LICENSE)

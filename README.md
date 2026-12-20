# Perigee

Perigee is an application framework built with Rust and Luau. Screens and UI logic live in strict
Luau packs, a dedicated Rust engine thread runs the VM, UI tree, and Taffy layout, and native
renderers draw the result—Jetpack Compose on Android today, with SwiftUI on iOS planned.

> **Status: early development (not ready for production use).**
>
> - **Working now:** M0 platform spikes, the M1 **Cards** sample (headless desktop replay and
>   Android Compose app with 8,667-layout text parity checks), and the M1.5 independent external
>   component proof (`tests/external-plugin` + `tests/extension-host`).
> - **Open / planned:** Remaining M1 gate measurements (TalkBack walkthrough, full benchmark
>   matrix), M1.5 Rust modules/workers/subscriptions/native lifecycle, M2 Android navigation and
>   virtualized lists, M3 grants and real app integration, and M4 iOS SwiftUI.

## How it works

```text
Luau packs (@perigee/std: signals, components, Show/For/Catch/Theme)
        │  thread-local sandboxed VM (perigee-luau behind perigee-vm)
        ▼
Rust engine thread (perigee-core)
  ├── perigee-ui      validated tree transactions, owners, op production
  ├── perigee-layout  persistent Taffy tree in physical pixels + text cache
  └── perigee-pack    content-addressed, verified immutable bundles (BLAKE3)
        │  revisioned binary batches ▲ events, env, acks, sync text measure
perigee-ffi + native adapter (BoltFFI, isolated behind Perigee interfaces)
        │
Native renderer (android/perigee-compose; SwiftUI later)
```

- **Off the UI thread:** Lua execution, tree updates, Taffy layout, and text queries run on the
  engine thread. The platform UI thread owns rendering, scrolling, and input and never waits on Lua.
- **Fine-grained updates:** Components run once on mount. Reactive props bind to signals and update
  only the affected nodes, with no virtual tree diffing.
- **Exact text measurement:** Layout snaps to physical pixels, and off-main measurement shares the
  same immutable typography recipe as native drawing so wrapped lines match what is rendered.
- **Primitives in Rust & native, features in Luau:** Ship screens and product features in Luau packs
  for fast iteration—with debug hot reload planned in M2 and pack updates without a store release
  later. Whenever something is a compute hot path or needs platform-specific behavior (parsing,
  storage, crypto, custom widgets, OS services), expose it as a Rust module or native component
  plugin without modifying the engine.
- **Equal extension path:** Built-in components (`View`, `Text`, `Button`, `Scroll`) and bundled
  pack delivery use the same public `perigee-sdk` and Kotlin contracts as third-party plugins. Each
  app composes its chosen plugins in a small bridge crate.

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
| `lua/std/` | `@perigee/std` Luau runtime: signals, owners, components, control flow, and theme scopes |
| `android/` | Kotlin modules: `perigee-api` (protocol & interfaces), `perigee-boltffi` (transport adapter), `perigee-compose` (Compose renderer & text port) |
| `samples/` | `cards/` (Luau pack, bridge, Android app, headless tests, device checks), `cards-reference/` (plain Compose baseline), `bench/` (benchmark runner) |
| `tests/` | `external-plugin/` & `extension-host/` (standalone plugin proof), `luau-tools/` (strict type & LSP completion probes), `vectors/` (cross-language protocol vectors), `text-corpus/` |
| `docs/` | Design spec, architecture rules, implementation plan, milestone reports, spikes, and research |

## Developing

Toolchains (Rust, Kotlin Toolchain, Java, `luau`, `luau-lsp`, `cargo-deny`, `boltffi_cli`, `uv`) are
managed with [mise](https://mise.jdx.dev). Android builds also require the Android SDK and NDK.

```sh
mise install
mise run check
```

Common tasks:

| Command | What it does |
|---|---|
| `mise run check` | Formatting, Clippy, Rust tests (including layer/architecture guards), `cargo deny`, codegen drift, strict `luau-analyze`, headless Cards tests, and external plugin checks |
| `mise run check-android` | Regenerates bindings/assets and runs Kotlin unit tests across Android and plugin modules |
| `mise run generate` | Regenerates Rust validators, Luau modules, Kotlin codecs, and app manifests from schemas |
| `mise run check-completions` | Verifies Luau LSP editor completions against built-in and external component schemas |
| `mise run android-dev` | Builds the arm64 Android native library and BoltFFI Kotlin bindings for the Cards sample |
| `mise run cards-assets` | Packages the Cards and diagnostics bundles into the sample Android apps |

## Documentation

| Document | Topic |
|---|---|
| [Design spec](docs/superpowers/specs/2026-12-18-perigee-design.md) | Goals, protocol, layout, theming, error handling, and milestone roadmap |
| [Architecture](docs/ARCHITECTURE.md) | Crate layers, extension contracts, resource accounting, and 40 rules with CI guards |
| [Implementation plan](docs/superpowers/plans/2026-12-18-m1-cards.md) | M0 experiments, M1 Cards tasks, and M1.5 extension checks |
| [M1 gate results](docs/milestones/m1-cards.md) | Parity, stall, and release comparison results for Cards (decision deferred) |
| [M1.5 external chip](docs/milestones/m1-extensions.md) | Standalone external component build and emulator verification notes |
| [Benchmarks](docs/benchmarks.md) | Plain Compose reference workload, procedure, and baseline numbers |
| [Spikes](docs/spikes/) & [Research](docs/research/) | Platform measurement spikes, arm64 Luau, BoltFFI, and design research reports |

## License

[MIT](LICENSE)

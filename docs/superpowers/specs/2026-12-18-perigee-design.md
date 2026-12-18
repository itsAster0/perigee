# Perigee: design

Perigee is a cross-platform UI engine. It runs app UI written in Luau on a Rust engine, lays it
out with Taffy, and draws it with each platform's native toolkit: Jetpack Compose on Android first,
SwiftUI on iOS next, and possibly the web later. It follows React Native's model, with
Rust in place of the C++ core and Luau in place of JavaScript.

*Perigee is the moon's closest point to Earth ("Lua" means moon): Lua as close to native as it gets.*

## Intent

The idea comes from the reference app's script UI. It already runs Luau screens on a Rust thread and sends
keyed patches to Compose, but it grew about 50 widgets built for single screens, re-runs and diffs
the whole tree on every event, and leaves layout to Compose. Perigee is the general version:

- Screens are written once in Luau and look and feel native on each platform: Material 3 on
  Android, SwiftUI with Liquid Glass on iOS 26.
- The engine knows a small, fixed set of general building blocks. Anything app-specific is a Lua
  component, or a native component the app registers.
- UI ships over the air as signed Lua packs.

**Platforms:** Android first, then iOS, maybe the web later. The engine and its protocol must not
assume any one toolkit, so a new platform is one more renderer and host, not an engine change.

**Audience:** the author's own apps first (the reference app is the first consumer). It may be open-sourced
later, so the engine never depends on app code and its Lua API is versioned from the start. No
packaging, docs site or API stability promises until then.

## Goals

- Lua and layout never run on the main thread. The main thread only applies changes and forwards
  input.
- Fine-grained updates: a changed value updates only the nodes bound to it, with no tree diff.
- Rust owns layout (Taffy flexbox and grid). The platform measures text and native controls, so
  measured sizes always match what is drawn.
- A small set of native building blocks (below). Apps extend it with registered native
  components and Lua modules, never by changing the engine.
- The engine runs headless on a desktop for tests: the same Lua produces the same ops and rects
  with a fake measurer.
- Signed packs with an `api` version, and a bundled pack fallback.
- A renderer-neutral engine: ops, events, measurement and environment are plain data, with no
  Compose or SwiftUI concepts. Platform specifics live only in the renderers and hosts.

## Non-goals (for now)

- A web renderer, for now. The door stays open (see "Web, later"). No desktop renderer.
- Animation APIs beyond the native components' own transitions.
- Packaging (Maven, SwiftPM registry, crates.io), a docs site, API freeze.

## Anti-goals

- Clipped or overlapping text, on either platform, at any text size.
- Jank from Lua, layout or measurement on the main thread.
- App-specific widgets or knowledge in the engine.
- A chatty bridge: no per-op JSON or per-op FFI calls. Ops travel in one batch per tick.

## Constraints

- Luau through `mlua` (sandbox, budgets and JIT as in the reference app's `app-script`). Rust edition
  2024, Taffy for layout, BoltFFI for Kotlin and Swift bindings.
- Android: Compose, minSdk 28. iOS (milestone 4): SwiftUI, iOS 17 minimum, Liquid Glass behind
  `if #available(iOS 26, *)`.
- Toolchains through `mise`. Kotlin builds with the Kotlin Toolchain (no Gradle), as the reference app does,
  so the reference app can use the Android renderer as a source module. iOS uses a Swift package plus an
  Xcode sample app.
- MIT license.

## Approaches considered

**How the engine knows what changed**
1. *Re-run the view and diff the tree* (the reference app today, React). Simple, but the cost grows with the
   screen, not the change. Rejected.
2. *Signals with components that run once* (SolidJS). A prop bound to a signal updates only that
   node. **Chosen.** the reference app already has a Luau signal library to start from.

**Who measures text**
1. *Rust shapes text itself* (bundled fonts). Self-contained, but any difference from native line
   breaking clips text, and Dynamic Type and theme fonts must be copied. Rejected.
2. *The platform measures, synchronously, from the engine thread* (React Native's Fabric). Exact,
   with a cache to keep calls rare. **Chosen.**
3. *Native lays out text-heavy nodes.* Splits layout between two systems. Rejected.

**Building blocks**
1. *Many high-level widgets in the engine* (the reference app today). Rejected: this is what stopped
   scaling.
2. *A few general native components, with everything else in Lua or registered by the app*
   (React Native). **Chosen.**

## Architecture

```
Lua app (components, signals)      ── Luau ──┐
perigee-ui: tree, props, ops                 │ engine thread
perigee-layout: Taffy + measure cache        │
perigee-core: loop, tasks, modules, packs ───┘
        │ op batch (one per tick)          ▲ events, env, (sync) measure
perigee-ffi (BoltFFI)
        │
Android: perigee-compose        iOS: PerigeeSwiftUI
```

### Repository

```
crates/perigee-vm       Luau sandbox, budgets, module loader, packs (format, verify)
crates/perigee-ui       node tree, reactive host API for Lua, prop schemas, op batches
crates/perigee-layout   styles → Taffy, measure cache, Place ops
crates/perigee-core     engine thread, event loop, tasks, module & native-component registries
crates/perigee-ffi      BoltFFI exports (Kotlin, Swift)
crates/perigee-cli      `perigee` CLI: dev server, pack, check, test
lua/perigee.d.luau      the Lua API's types (also its docs)
lua/std/                Lua runtime: signals, components, Show/For/Catch
android/                perigee-compose renderer + host
ios/                    PerigeeSwiftUI package
samples/cards/          the milestone app (Lua + Android + iOS shells)
```

### The Lua side

- Components are functions that run once and return nodes. Props that change are functions or
  signals, which the runtime binds with an effect:
  ```lua
  local function Counter()
    local n = signal(0)
    return View { style = { gap = 8, direction = "row", align = "center" },
      Text { text = function() return "Count " .. n() end, role = "title" },
      Button { label = "Add", on_press = function() n(n() + 1) end },
    }
  end
  ```
- `signal`, `computed`, `effect`, `batch`, `untrack`, plus control flow: `Show` (conditional),
  `For` (keyed list), `Catch` (error boundary with a fallback).
- The runtime talks to Rust through a small host API: `create(kind)`, `set(id, prop, value)`,
  `insert(parent, child, before)`, `remove(id)`. Rust validates each prop against the kind's schema
  when it is set and raises a Lua error naming the prop and the caller's source line.
- Apps provide modules (`require("@app/...")`) and native components. Async module calls return
  promises that Lua awaits inside tasks (coroutines). Rust futures are driven by the engine
  thread's own executor.

### Native components (v0 set)

| Kind | What it is |
|---|---|
| `View` | Flexbox/grid box: direction, wrap, gap, padding, margin, align, justify, grow/shrink/basis, width/height (dp or %), min/max, aspect, absolute position; background, border, radius, opacity, clip; `on_press`; accessibility label and role |
| `Text` | String or styled spans; `role` (platform type scale), size/weight/tracking/leading overrides, color, alignment, max lines with ellipsis |
| `Image` | App asset or URL; fit; tint |
| `Scroll` | Vertical or horizontal scrolling, not virtualized |
| `List` | Virtualized vertical list: `count`, `key(i)`, `item(i)`. The engine mounts items for the window native reports (milestone 2) |
| `Button` | Native button: label, icon, style (filled, tonal, plain, glass on iOS 26) |
| `TextInput`, `Switch`, `Slider` | Native controls, sized by the platform (milestone 2) |
| `Native` | A component the app registers: name, prop schema, renderer, measurer (milestone 3) |
| `Stack`, `Screen`, `Tabs`, `Sheet` | Navigation, drawn natively (below; milestone 2) |

Colours and type are semantic by default: `role = "body"` maps to Material `bodyMedium` and to
SwiftUI `.body`, and colour tokens map to Material dynamic colour and iOS system colours. A Lua
theme may override them.

### Navigation

- **The engine owns navigation state; native draws it.** The route stack, the selected tab and open
  sheets are Lua signals. They behave the same on every platform, can be saved and restored after
  the process dies, and deep links resolve in Lua.
- Lua API: `Stack { routes = { home = Home, course = Course }, initial = "home" }` and
  `nav.push(route, params)`, `nav.pop()`, `nav.replace(...)`, `nav.reset(...)`. `Tabs { tabs = {...} }`
  gives each tab its own stack. `Sheet { open = signal, detents = {...} }` is a modal sheet.
  `Screen { title, actions, large_title }` sets the screen's native top bar.
- Native renders each platform's own navigation:
  - Android: Material top app bar, navigation bar, `ModalBottomSheet`, and platform transitions.
    System back and predictive back send a `back` event.
  - iOS (milestone 4): `NavigationStack` with swipe-back, `TabView`, `.sheet` with detents. Liquid
    Glass bars on iOS 26.
- A `back` event pops the stack unless the screen's `on_back` handles it, for example to close an
  open editor first.
- Every screen in a stack is its own layout root (window width). Screens under the top stay
  mounted, so their state survives, and their layout updates are deferred until they are shown.
- After the process dies, the engine saves the route stack and params through the host's
  saved-state hook and restores them at launch. Screen state beyond that is the app's (a storage
  module).

### Layout

- Rust keeps a Taffy node for every UI node. After each tick's effects flush, it recomputes layout
  only for dirty subtrees and emits `Place { id, rect }` for rects that changed. Rects are in
  dp/pt, relative to the parent, unrounded. Native rounds positions to pixels.
- Leaves that need measuring (`Text`, native controls, `Native`) call the host synchronously from
  the engine thread:
  - `measure_text(spec, max_width) -> Size`
  - `measure_native(kind, props, constraints) -> Size`

  Results are cached per mount, keyed by content, style and width bits. The cache is cleared when
  the environment changes.
- `LayoutEnv { width, height, font_scale, density, direction, theme_rev }` comes from native. A change
  re-runs layout only (no Lua) and emits `Place` ops.
- The host rounds measured sizes up to whole device pixels before returning them, so a text drawn
  in its rect never wraps differently from how it was measured.
- RTL: the engine lays out left-to-right. Renderers mirror when `direction` is RTL.

### Engine ↔ native protocol

- Engine → native: `Batch { seq, ops }` with ops `Create { id, kind }`, `Set { id, props }`,
  `Insert { parent, id, index }`, `Move`, `Remove { id }`, `Place { id, rect }`. One batch per tick,
  applied atomically on the main thread.
- Native → engine: `Event { id, name, payload }` (press, text change, toggle, list window), `Env`,
  `Lifecycle` (foreground/background). Queued to the engine thread.
- Measurement is the only synchronous call. Both platforms measure off the main thread: Compose
  `TextMeasurer` on Android, TextKit on iOS.

### Renderers

- **Android (Compose):** one state object per node (props + rect). Changing one node recomposes
  only that node. A single custom `Layout` per parent places children at their rects with fixed
  constraints. The text measurer and the renderer share one function that turns a text spec into
  a `TextStyle`.
- **iOS (SwiftUI, milestone 4):** one `@Observable` object per node. A custom `Layout` (the SwiftUI protocol)
  places subviews at their rects. The text measurer (TextKit) and the renderer share one function
  that turns a text spec into font attributes. **Gate in milestone 1:** a parity test compares
  SwiftUI `Text` sizes with TextKit measurements across sample strings and Dynamic Type sizes. If
  they disagree, positioned text draws with TextKit through a representable view.

### Web, later

Not planned yet. These are the known questions, so nothing in the engine closes the door:

- Luau is C++, so the VM needs a wasm build (Emscripten or WASI). Check that `mlua`'s Luau
  builds and runs there before committing to the web.
- The engine would run in a Web Worker. Text can't be laid out by the DOM from a worker, so
  measurement needs either a main-thread round trip or canvas `measureText` with the engine's own
  line breaking. That is the web's version of the text-parity gate.
- The renderer would apply ops to absolutely positioned DOM elements.

### Packs and dev loop

- A pack is a tar of Lua files and assets plus a manifest: `{ id, version, api, entry, sha256, key_id,
  signature }` (Ed25519). The app supplies trusted keys. A failed check falls back to the bundled
  pack.
- `perigee dev` watches the Lua sources and pushes changes over a WebSocket to debug builds, which
  remount (milestone 2).
- `perigee check` type-checks with `luau-analyze` against `perigee.d.luau`. `perigee test` runs Lua
  tests headless and snapshots ops and rects.

### Errors

- A Lua error inside a component is caught by the nearest `Catch`. Its fallback renders, and the
  error goes to the host's log callback with the stack and source line. The engine never takes the
  app down. Runaway scripts hit the VM budget and fail the same way.

## Testing

- Rust unit tests per crate. Headless snapshot tests run Lua samples with a fake measurer (fixed
  advance per character, fixed line height) and snapshot ops and rects.
- Property tests on layout: every child rect sits inside its parent's content box unless it is
  absolute or overflowing.
- Platform parity tests: Android (emulator) and iOS (simulator) measure a fixed corpus and draw it
  in the measured rects. No line may be clipped at text scales 1.0 and 2.0 (largest Dynamic Type
  on iOS).
- The sample app runs on the Android emulator for each milestone, and on the iOS simulator from
  milestone 4.

## Milestones

1. **Cards (Android):** engine thread, Luau runtime with signals, `View`/`Text`/`Scroll`/`Button`, Taffy
   layout with host measurement, and the Compose renderer. The sample is a counter plus a scrolling
   list of text cards that update live and relayout on rotation and text-size changes. It runs
   headless on desktop too.
2. **Android, complete set:** navigation (`Stack`, `Screen`, `Tabs`, `Sheet`, back and predictive back,
   restore after process death), `List` virtualization, `Image`, `TextInput`, `Switch`, `Slider`,
   packs and signing, the `perigee dev` hot reload. The sample gains tabs, a detail screen and a
   sheet.
3. **Apps:** native-component and module registries, async modules. the reference app moves one screen to
   Perigee on Android.
4. **iOS:** the SwiftUI renderer and host, navigation included, with the iOS text-parity gate. The
   samples and the reference app's screen run on the simulator.

Web: a spike to answer the "Web, later" questions, only when wanted.

## Starting points from the reference app

- `app-script`: Luau VM, sandbox, budgets, `reactive.luau` signals and `layout.rs` (Taffy). Copy
  these in and remove the external backends host functions and the reference app's `UiNodeKind` set.
- the reference app's pack format and verification (`factory_pack`, sha256, `key_id`).
- BoltFFI setup and the `gen-kmp-ffi.py` approach to KMP bindings.

## Left to the builder

- Exact Lua syntax sugar for props and children (tables vs call chains), within the example
  above.
- Op wire encoding (BoltFFI records vs one packed byte buffer per batch).
- Taffy style coverage beyond the props listed for `View`.
- The engine thread's executor (smol-style local executor or hand-rolled).

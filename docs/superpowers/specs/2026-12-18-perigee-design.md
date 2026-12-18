# Perigee: design

Perigee is a cross-platform UI engine. It runs app UI written in Luau on a Rust engine, lays it
out with Taffy, and draws it with each platform's native toolkit: Jetpack Compose on Android first,
SwiftUI on iOS next, and possibly the web later. It follows React Native's model, with Rust in place
of the C++ core and Luau in place of JavaScript.

*Perigee is the moon's closest point to Earth ("Lua" means moon): Lua as close to native as it gets.*

Background research: [prior art and recommendations](../../research/2026-12-18-prior-art.md).

## Intent

The idea comes from the reference app's script UI. It already runs Luau screens on a Rust thread and sends
keyed patches to Compose. But it grew about 50 widgets built for single screens, re-runs and diffs
the whole tree on every event, and leaves layout to Compose. Perigee is the general version:

- Screens are written once in Luau and look and feel native on each platform: Material 3 on
  Android, SwiftUI with Liquid Glass on iOS 26.
- The engine knows a small, fixed set of general building blocks. Anything app-specific is a Lua
  component, or a native component the app registers.
- UI can be updated without a store release, because it's script loaded from packs.

**Platforms:** Android first, then iOS, maybe the web later. The engine and its protocol must not
assume any one toolkit, so a new platform is one more renderer and host, not an engine change.

**Audience:** the author's own apps first (the reference app is the first consumer). It may be open-sourced
later, so the engine never depends on app code and its Lua API is versioned from the start. No
packaging, docs site or API stability promises until then.

**Stage:** in development. Anything not needed yet (OTA delivery, store-policy review, public
packaging) sits behind a module boundary so it can be added or replaced later without touching
the engine.

## Goals

- Lua, layout and text measurement never run on the main thread. The main thread runs only the
  toolkit's own work (composition, placement, drawing) and applies batches.
- Fine-grained updates: a changed value updates only the nodes bound to it, with no tree diff.
- Rust owns each node's outer box (Taffy flexbox and grid). The platform measures text and owns the
  inside of its native controls, so what is measured always matches what is drawn.
- A small set of native building blocks (below). Apps extend it with registered native
  components and Lua modules, never by changing the engine.
- The engine runs headless on a desktop for tests: the same Lua produces the same ops and rects
  with a fake measurer.
- A renderer-neutral engine: ops, events, measurement and environment are plain data, with no
  Compose or SwiftUI concepts. Platform specifics live only in the renderers and hosts.
- Modular edges: the script VM, pack sources, pack verification and update policy are each behind
  a trait, so they can change without touching the engine.

## Non-goals (for now)

- A web renderer (see "Web, later"). No desktop renderer.
- Downloading packs over the air, and the store-policy review it needs. Packs come only from the app
  bundle and, in debug builds, the dev server.
- Animation scripting beyond declarative specs run natively.
- Packaging (Maven, SwiftPM registry, crates.io), a docs site.
- Freezing the protocol or the Lua API. Both change freely during development.

## Anti-goals

- Clipped or overlapping text, on either platform, at any text size.
- Jank from Lua, layout or measurement on the main thread.
- The engine and the main thread waiting on each other.
- App-specific widgets or knowledge in the engine.
- A chatty bridge: no per-op JSON or per-op FFI calls. Ops travel in batches.
- Lua running per frame (gestures, animations, scrolling).

## Constraints

- Luau through `mlua` (sandbox, budgets and native codegen as in the reference app's `app-script`). Rust
  edition 2024, Taffy for layout, BoltFFI for Kotlin and Swift bindings.
- Android: Compose, minSdk 28. iOS (milestone 4): SwiftUI, iOS 17 minimum, Liquid Glass behind
  `if #available(iOS 26, *)`.
- Toolchains through `mise`. Kotlin builds with the Kotlin Toolchain (no Gradle), as the reference app does,
  so the reference app can use the Android renderer as a source module. iOS uses a Swift package plus an
  Xcode sample app.
- MIT license.

## Why Luau

The three reasons: UI ships as script (updatable without a store release), it's small to embed,
and it can be compiled to native code on Android.

| Option | Updatable as script | Size | Speed | Types, tooling | Verdict |
|---|---|---|---|---|---|
| **Luau** | Yes | Small C++ VM | Fast interpreter; optional native codegen on x64/arm64 (Android yes, iOS no) | Gradual types, `luau-lsp`, sandbox built in | **Chosen** |
| LuaJIT | Yes | Smallest | Fastest JIT on Android; interpreter only on iOS | Lua 5.1, no types, weak sandbox, little upstream activity | Faster raw, worse everything else |
| Lua 5.4 | Yes | Tiny | Interpreter only | No types | Smaller, slower, no types |
| QuickJS-ng / Hermes | Yes | Medium to large | Interpreter or bytecode, no JIT | JS/TS ecosystem | Bigger; TypeScript is the main pull |
| WebAssembly (WAMR) + Rust app code | Yes, as compiled modules | Small runtime | AOT/JIT on Android, interpreter on iOS | Rust types | Great for heavy logic, poor for UI iteration (compile step, no hot reload) |
| Rhai / Rune (Rust-native) | Yes | Small, pure Rust | Slowest of these | Small ecosystems | Easy to embed, too slow and niche |

Notes:
- Luau's native codegen speeds up compute-heavy functions about 1.5–2.5× (Roblox's own figure). UI
  glue code gains little, and type annotations matter. So heavy logic belongs in Rust modules, and
  no milestone may depend on codegen. iOS always runs the interpreter.
- The VM sits behind the `perigee-vm` boundary (a `ScriptVm` trait the core calls). The engine's
  tree, layout, protocol and renderers don't know the language. Swapping it would mean rewriting
  `lua/std` and app code, not the engine.
- WebAssembly modules for heavy app logic could be added later as another module kind, beside Lua.

## Approaches considered

**How the engine knows what changed**
1. *Re-run the view and diff the tree* (the reference app today, React). Simple, but the cost grows with the
   screen, not the change. Rejected.
2. *Signals with components that run once* (SolidJS). A prop bound to a signal updates only that
   node. **Chosen.** the reference app already has a Luau signal library to start from.

**Who measures**
1. *Rust shapes text itself* (bundled fonts). Self-contained, but any difference from native line
   breaking clips text, and Dynamic Type and theme fonts must be copied. Rejected.
2. *Everything measured synchronously by the platform.* Only safe for leaves that can be measured
   with thread-safe resources. Controls whose size lives inside a live composition would block on
   the main thread. Rejected as a universal rule.
3. *Three measurement classes* (below): text measured synchronously from the engine thread with
   immutable resources, controls with fixed platform sizes, and native islands that report their
   size asynchronously. **Chosen.**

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
        │ batches (revisioned)              ▲ events, env, acks, (sync) text measure
perigee-ffi (BoltFFI)
        │
Android: perigee-compose        iOS: PerigeeSwiftUI
```

### Repository

```
crates/perigee-types    data only: IDs, schemas, geometry, env, events, revisions, wire records
crates/perigee-sdk      extension contracts: module descriptors and factories, calls, grants, handles
crates/perigee-vm       the language-neutral ScriptVm and Host ports
crates/perigee-luau     the Luau implementation (mlua): sandbox, budgets, imports, conversion
crates/perigee-pack     content-addressed manifests, bundles, store, delivery stage traits
crates/perigee-ui       validated tree transactions, owners, op production
crates/perigee-layout   persistent Taffy tree, measurement classes, snapping, cache
crates/perigee-core     engine loop, mailboxes, grants, disposal, registries
crates/perigee-ffi      BoltFFI exports (Kotlin, Swift); the only unsafe
crates/perigee-cli      `perigee` CLI: generate, check, test (dev later)
crates/perigee-test     fakes and harnesses (dev-dependency only)
schema/                 one descriptor per component and built-in module
lua/perigee.d.luau      the Lua API's types (generated in part from schema/; also its docs)
lua/std/                Lua runtime: signals, owners, components, Show/For/Catch
android/                perigee-compose renderer + host
ios/                    PerigeeSwiftUI package (milestone 4)
samples/cards/          the milestone app: lua/, android/, and bridge/ (its composition root)
```

The crate rules, the extension model and the modularity rules are in
[ARCHITECTURE.md](../../ARCHITECTURE.md).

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
- Every effect, task, handler and native resource has an owner that disposes it when its node or
  component goes away. Derived values run before effects, repeated writes are deduplicated, and
  cyclic flushes are capped. A failing subtree's changes are staged, so `Catch` can drop them
  cleanly.
- Luau types mark which props take a plain value and which take a signal or function. Debug builds
  warn when a signal is read outside any tracking scope during setup (SolidJS's common trap).
- The runtime talks to Rust through a small host API: `create(kind)`, `set(id, prop, value)`,
  `reset(id, prop)`, `insert(parent, child, before)`, `move`, `remove(id)`. Rust validates each prop
  against the kind's schema when it is set and raises a Lua error naming the prop and the caller's
  source line.
- Apps provide modules (`require("@app/...")`) and native components. Async module calls return
  promises that Lua awaits inside tasks (coroutines). Rust futures are driven by the engine
  thread's own executor. Privileged native objects never reach Lua.
- Per-platform files (`screen.android.luau`, `screen.ios.luau`) and a `platform` table (`os`,
  `version`, feature checks) are the escape hatch for platform-only behavior.

### Native components (v0 set)

| Kind | What it is | Measurement class |
|---|---|---|
| `View` | Flexbox/grid box: direction, wrap, gap, padding, margin, align, justify, grow/shrink/basis, width/height (dp or %), min/max, aspect, absolute position; background, border, radius, opacity, clip; `on_press`; accessibility (below) | Laid out by Taffy |
| `Text` | String or styled spans; `role` (platform type scale), size/weight/tracking/leading overrides, color, alignment, max lines with ellipsis | Text (sync) |
| `Image` | App asset or URL; fit; tint | Fixed (given size or aspect) |
| `Scroll` | Vertical or horizontal scrolling, not virtualized | Taffy; native owns the offset |
| `List` | Virtualized vertical list (below; milestone 2) | Taffy per item; native owns scrolling |
| `Button` | Native button: label, icon, style (filled, tonal, plain, glass on iOS 26) | Text + platform padding |
| `Switch`, `Slider` | Native controls (milestone 2) | Fixed (platform sizes per environment) |
| `TextInput` | Native editor (milestone 2) | Island |
| `Native` | A component the app registers (milestone 3) | Declared at registration |
| `Stack`, `Screen`, `Tabs`, `Sheet` | Navigation, drawn natively (below; milestone 2) | Native chrome; content is Taffy |

Colours and type are semantic by default: `role = "body"` maps to Material `bodyMedium` and to
SwiftUI `.body`, and colour tokens map to Material dynamic colour and iOS system colours. A Lua
theme may override them.

**One schema per component.** Each component's props (name, type, default, docs), events,
measurement class and lifecycle (connect, disconnect, reset on reuse) are defined once in
`schema/`. From that come the Luau types, the Rust validation and the Kotlin and Swift decoders.
Registered `Native` components declare the same things and ship conformance tests.

**Accessibility** is part of `View` and every component: names, values, states (checked, selected,
disabled), headings, collection positions, adjustable actions, grouping, live announcements, focus
restoration and modal isolation. Pressable views are keyboard-activatable with a usable hit area.

### Navigation

- **Lua owns navigation state; native draws it and owns the gestures.** The route stack, the selected
  tab and open sheets are Lua signals. Deep links resolve in Lua.
- Lua API: `Stack { routes = { home = Home, course = Course }, initial = "home" }` and
  `nav.push(route, params)`, `nav.pop()`, `nav.replace(...)`, `nav.reset(...)`. `Tabs { tabs = {...} }`
  gives each tab its own stack. `Sheet { open = signal, detents = {...} }` is a modal sheet.
  `Screen { title, actions, large_title, can_dismiss }` sets the native top bar and whether the
  screen may be dismissed.
- Pushed screens have a route-instance ID, so two course-detail screens are told apart.
- Native renders each platform's own navigation:
  - Android: Material top app bar, navigation bar, `ModalBottomSheet`, and platform transitions.
  - iOS (milestone 4): `NavigationStack` with swipe-back, `TabView`, `.sheet` with detents, and
    Liquid Glass bars on iOS 26.
- Back and swipe-back are decided **before** the gesture: a screen publishes `can_dismiss` ahead
  of time, because predictive back needs the answer before the gesture completes. When dismissal is
  blocked, native sends a `back_blocked` event, for example so Lua can ask "discard changes?". Every
  transition carries a token with begin, commit and cancel, reconciled exactly once with Lua's
  stack.
- Every screen in a stack is its own layout root. Screens under the top stay mounted, up to a
  bound, and their layout updates are deferred until shown.
- The route stack and params are saved whenever the app goes to the background (no code runs once
  the process has died) and restored at launch. Screen state beyond that is the app's (a storage
  module).

### Layout and measurement

- Rust keeps a Taffy node for every UI node. After each tick's effects flush, it recomputes layout
  for dirty nodes and emits `Place { id, rect }` for rects that changed. Rects are relative to the
  parent.
- Taffy's measure function answers real constraint queries (definite, min-content, max-content),
  not only "max width".
- **Measurement classes:**
  - **Text** is measured synchronously from the engine thread through `measure_text(request)`.
    The host uses only immutable, thread-safe resources (a font-resolver snapshot on Android,
    TextKit on iOS), never a live composition or view. The request carries everything that changes
    the result: constraints, locale, direction, font identity and load revision, text scale, weight,
    spans, line spacing, break strategy, hyphenation, truncation, max lines. It returns size,
    baselines, line count and overflow.
  - **Fixed** components (switch, slider, icon button) use per-platform sizes from their schema for
    the current environment. No call is needed.
  - **Islands** (text input, complex `Native` components) get a slot from Taffy and lay out their own
    contents natively. When their size must flow back, native reports it asynchronously with a
    revision. The engine ignores stale reports and bounds retries.
- **Pixel snapping:** the engine snaps absolute edges to physical pixels once, using the
  environment's density. Each node's width is the difference of its snapped edges, and text is
  measured at exactly that width and drawn at it. Rounding a measured size up isn't enough, because
  a one-pixel difference moves a word to the next line.
- The cache is keyed by request and width, bounded by memory, and invalidated when the environment
  changes or a font finishes loading (its ancestors too).
- **Environment:** `Env { viewport, insets, density, font_scale, locale, direction, contrast,
  reduced_motion, theme_rev, font_rev }`. The viewport is the real content area (after bars, safe
  areas, split screen and keyboard). A change re-runs layout only, not Lua, unless Lua reads that
  value (for example to switch a row to a column at large text sizes).
- RTL: layout uses logical start/end. Renderers mirror once. Bidirectional text is part of the
  parity corpus.

### Engine ↔ native protocol

**Not frozen.** The protocol will change freely while the engine is tested and built out. The
engine and its renderers live in this one repo and change together. Batches carry a protocol
version so a mismatch fails loudly in development. Freezing it is a later, explicit decision,
made after the milestone gates pass.

**Binary, never JSON.** Each batch crosses JNI as one call carrying a binary encoding:
- Milestone 1 uses BoltFFI's typed records (its own compact binary format, with generated Kotlin
  decoders).
- If traces show encoding cost, it switches to one packed little-endian buffer per batch, read in
  place by generated Kotlin.
- Props are numbered (`PropId`), not named, on the wire.
- JSON appears only at build time and in tests: component descriptors in `schema/`, test vectors and
  snapshots, so diffs stay readable.

- **Engine → native:** `Batch { surface, mount_gen, base_rev, rev, env_rev, ops }` with ops
  `Create { id, kind }`, `Set { id, props }`, `Reset { id, prop }`, `Insert { parent, id, index }`,
  `Move`, `Remove { id }`, `Place { id, rect }`.
  - Native validates references before applying and applies one coherent state per surface. It
    acknowledges the revisions it applied.
  - A gap (a lost or out-of-order batch) triggers a full snapshot of that surface.
  - In-flight bytes are bounded. Replaceable values coalesce, but structure changes, input commits
    and actions keep their order.
- **Native → engine:** `Event { surface, id, name, payload, seq }` (press, edit, toggle, scroll window,
  transition begin/commit/cancel), `Env`, `Ack { rev }`, `Lifecycle` (foreground/background), and
  island size reports. These are queued to the engine thread.
- **Sync calls:** only `measure_text`, from the engine thread. The engine never waits on the main
  thread while the main thread could be waiting on it.

### Interaction ownership

- **Text input:** native owns composing text, selection, cursor, undo, autofill and keyboard
  actions. Lua gets edits with a sequence number and a documented offset encoding (UTF-16 at the
  boundary, converted to Luau byte ranges). Lua may replace the text, but native ignores
  replacements based on an older sequence.
- **Gestures and animation:** ripple, fling, drag, slider progress, keyboard-inset animation and
  sheet dismissal run natively. Animations are declared in Lua (`animate = { opacity = spring{...} }`,
  enter/exit and layout transitions between old and new rects) and run by the platform. Lua gets
  begin, commit and cancel events, never per-frame callbacks.
- **Scrolling:** native owns the offset and the fling.

### Lists

- Native owns scrolling, so a fling never waits for Lua.
- The engine keeps a height index: exact sizes keyed by item, width and content revision, per-type
  estimates for rows not yet laid out, and prefix sums for offsets.
- It prefetches in the direction of travel by velocity × measured preparation time, plus a margin.
  Rows and bytes are capped, and stale windows are cancelled.
- Data identity, cell identity and binding generation are separate, so a recycled cell never shows
  or acts on the wrong record. Lua component instances are recycled by item type.
- The first visible item and its offset stay put through inserts, image loads and height
  corrections. A focused editor is pinned.

### Renderers

- **Android (Compose):** one state object per node (props + rect). Changing one node recomposes only
  that node. A single custom `Layout` per parent places children at their rects with fixed
  constraints. The text measurer and the renderer share one function that turns a text spec into a
  `TextStyle`.
- **iOS (SwiftUI, milestone 4):** one `@Observable` object per node. A custom `Layout` (the SwiftUI
  protocol) places subviews at their rects. The text measurer (TextKit) and the renderer share one
  function that turns a text spec into font attributes. If SwiftUI `Text` disagrees with TextKit in
  the parity test, positioned text draws with TextKit through a representable view.
- Embedded native surfaces (maps, video, web views) follow the same tree for clipping, z-order, focus
  and modals. Test one under a sheet before promising general embedding.

### Plugins

Everything added to Perigee is a plugin: Lua modules, native components, host services, pack delivery
stages, observers and Lua libraries. Perigee's own built-ins and any optional features it ships
later are plugins too, written against the same public `perigee-sdk` as an outside developer's. A
plugin is a Cargo crate, plus a Kotlin module (and later a Swift package) when it has a platform
half. The app's bridge crate picks plugins with `.plugin(...)`. [ARCHITECTURE.md](../../ARCHITECTURE.md)
has the extension points and rules.

### Packs (modular)

- A pack is Lua sources (or bytecode the app itself compiled) and assets, plus a manifest: `{ id,
  version, api_range, entry, schema_hash, requires, files: [{ path, hash, size }] }`. Its identity is
  the manifest's hash. A **bundle** is the set of packs one app state runs.
- The engine mounts only an immutable, verified `BundleSnapshot` from the local store. Delivery is a
  pipeline of swappable stages around it: Resolve → Transfer → Verify → Store → Activate. **Now:**
  bundled and dev only. **Later**, each as one stage impl without engine changes: channels, per-user
  bundles, rollouts, missing-blob and binary deltas, signatures, staged activation, crash-loop
  rollback. [ARCHITECTURE.md, "Pack delivery"](../../ARCHITECTURE.md#4-pack-delivery) has the
  stages and rules. The prior-art report lists the later requirements.
- The engine refuses packs whose `api_range` doesn't include its own version.
- `perigee dev` watches the Lua sources and pushes changes over a WebSocket to debug builds. These
  tear down the old VM and listeners and remount.
- `perigee check` type-checks with `luau-analyze` against `perigee.d.luau`. `perigee test` runs Lua
  tests headless and snapshots ops and rects.

### Errors and budgets

- A Lua error inside a component is caught by the nearest `Catch`. Its fallback renders, and the
  error goes to the host's log callback with the stack and source line.
- Budgets cover VM heap, nodes, native resources, pending tasks, recursion and callbacks. Host calls
  have their own timeouts, because interrupt checks can't stop a blocking host call.
- Globals are frozen. Modules are scoped. There is no raw filesystem, library loading or
  unrestricted network.
- Each failure (Lua error, budget exceeded, invalid batch, island timeout) has a named, tested
  recovery.

### Observability

- Perfetto trace markers for each stage: input → queue → Lua/effects/GC → layout → measure (calls and
  cache misses) → encode → native apply → composition and draw. Markers carry revision and node,
  never field values.
- An inspector over the dev WebSocket (milestone 2): tree, props, dependencies, rects overlaid on the
  device, constraints, semantics, pending tasks.
- Record and replay of event streams with deterministic time.

### Web, later

Not planned yet. These are the known questions, so nothing in the engine closes the door:

- Luau is C++, so the VM needs a wasm build (Emscripten or WASI). Check that `mlua`'s Luau
  builds and runs there before committing to the web.
- The engine would run in a Web Worker. Text can't be laid out by the DOM from a worker, so
  measurement needs either a main-thread round trip or canvas `measureText` with the engine's own
  line breaking (Parley is a candidate). That is the web's version of the text-parity gate.
- The renderer would apply ops to absolutely positioned DOM elements.

## Testing

- Rust unit tests per crate. Headless snapshot tests run Lua samples with a fake measurer (fixed
  advance per character, fixed line height) and snapshot ops and rects. These test determinism,
  not parity.
- Property tests on layout: every child rect sits inside its parent's content box unless it is
  absolute or overflowing.
- **Text parity corpus:**
  - Text: Latin, Arabic with digits, Devanagari and Tamil conjuncts, CJK, combining marks, emoji
    sequences, mixed weights, a trailing newline, unbreakable URLs.
  - Layout: fractional densities, widths ±1 px around each wrap point.
  - Text sizes: the platform's real maximum (Android's nonlinear font scaling; iOS's largest
    accessibility size).

  Line ends and baselines must match, not just bounds.
- **Protocol:** dropped, duplicated and reordered batches; replay; a stalled UI thread.
- **Interaction:** IME composition (Japanese), emoji deletion, paste and password fields with a slow
  Lua; cancelled predictive back; a fast fling while the engine is stalled.
- **Accessibility:** TalkBack (and VoiceOver from milestone 4) through a recycled list, a validation
  error and a cancelled pop.
- **Baseline:** plain Compose vs an empty engine vs a Perigee screen, measuring size, memory, cold
  start, frame times (p50/p95/p99) and input latency. Run on a low-end and a 120 Hz phone with
  Macrobenchmark and Perfetto, with and without Luau codegen.
- The sample app runs on the Android emulator for each milestone, and on the iOS simulator from
  milestone 4.

## Milestones and exit gates

1. **Cards (Android):** engine thread, Luau runtime with signals, `View`/`Text`/`Scroll`/`Button`, Taffy
   layout with text measurement and pixel snapping, the revisioned protocol, and the Compose
   renderer. The sample is a counter plus a scrolling list of text cards that update live and
   relayout on rotation and text-size changes. It runs headless on desktop too. A throwaway iOS
   text-measurement spike checks that the `Text` contract fits iOS too, before it settles.
   - *Gate:* the text parity corpus passes on Android at real pixels. A stalled UI thread never
     blocks the engine. Baseline numbers are recorded.
2. **Android, complete set:** navigation (`Stack`, `Screen`, `Tabs`, `Sheet`, predictive back,
   restore), `List` virtualization, `Image`, `TextInput`, `Switch`, `Slider`, the `perigee dev` hot
   reload and the inspector. The sample gains tabs, a detail screen, a sheet and a form.
   - *Gate:* live IME, cancelled predictive back and a fast fling all work under a stalled engine.
     No recycled cell acts on the wrong record. Protocol replay and gap recovery pass.
3. **Apps:** native-component and module registries, async modules. the reference app moves one screen to
   Perigee on Android, with its native screen kept as a fallback.
   - *Gate:* release traces and an accessibility walkthrough. Any regression has a measured cause.
4. **iOS:** the SwiftUI renderer and host, navigation included, with the iOS text-parity gate. The
   samples and the reference app's screen run on the simulator.

Later, when wanted: OTA delivery as plugins (channels, per-user bundles, delta transfer, signing, update policies), and a web spike.

## Starting points from the reference app

- `app-script`: Luau VM, sandbox, budgets, `reactive.luau` signals and `layout.rs` (Taffy). Copy
  these in and remove the external backends host functions and the reference app's `UiNodeKind` set.
- the reference app's pack format (`factory_pack`, sha256, `key_id`) as a starting point for `perigee-pack`.
- BoltFFI setup and the `gen-kmp-ffi.py` approach to Kotlin bindings.

## Left to the builder

- Exact Lua syntax sugar for props and children (tables vs call chains), within the example above.
- Op wire encoding (BoltFFI records vs one packed byte buffer per batch).
- Taffy style coverage beyond the props listed for `View`.
- The engine thread's executor (smol-style local executor or hand-rolled).
- The schema format in `schema/` and its code generator.

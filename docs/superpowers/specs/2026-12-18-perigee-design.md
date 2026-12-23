# Perigee: design

Perigee is a standalone, performance-first application framework for new projects. Its Rust
engine runs strict Luau screens, lays them out with Taffy and draws them through platform
renderers. Start with Compose on Android and UIKit on iOS.

*Perigee is the moon's closest point to Earth ("Lua" means moon): Lua as close to native as it gets.*

Background research: [prior art and recommendations](../../research/2026-12-18-prior-art.md).

## Intent

Design the first screen for someone starting from scratch. The default project supplies the
driver, VM, renderer, controls and build settings. Developers can choose their application
structure and replace providers through explicit contracts. Perigee owns scheduling, identity,
lifetimes, isolation, resource accounting and consistent updates across those choices.

Consumers adapt to Perigee. Existing apps can supply test cases and reusable code. Embedding
in a legacy framework and preserving an earlier app's APIs are outside the goals. Correct
experimental abstractions when evidence warrants it. Honor documented support windows once
we offer them.

- Screens are written once in Luau and look and feel native on each platform: Material 3 on
  Android, UIKit with Liquid Glass on iOS 26.
- The engine knows a small, fixed set of general building blocks. Anything app-specific is a Lua
  component, or a native component the app registers.
- UI can be updated without a store release, because it's script loaded from packs.

**Platforms:** Android first, then iOS, maybe the web later. The engine and its protocol must not
assume any one toolkit, so a new platform is one more renderer and host, not an engine change.

**Audience.** New applications built on Perigee from scratch. Cards proves that path. Keep
dependencies pointing from apps to Perigee and version the Luau API from the start.

**Stage:** in development. Anything not needed yet (OTA delivery, store-policy review, public
packaging) sits behind a module boundary so it can be added or replaced later without touching
the engine.

## Goals

- Lua, Taffy and engine text queries run off the main thread. The toolkit still measures,
  places and draws native controls. Trace both paths to catch duplicate text work.
- Fine-grained updates: a changed value updates only the nodes bound to it, with no tree diff.
- Rust owns each node's outer box (Taffy flexbox and grid). The platform measures text and owns the
  inside of its native controls, so what is measured always matches what is drawn.
- A small set of native building blocks (below). Apps extend it with registered native
  components and Lua modules, never by changing the engine.
- The engine runs headless on a desktop for tests: the same Lua produces the same ops and rects
  with a fake measurer.
- A renderer-neutral engine: ops, events, measurement and environment are plain data, with no
  Compose, UIKit or SwiftUI concepts. Platform specifics live only in the renderers and hosts.
- A VM factory and a replaceable bundle provider keep runtime and delivery choices in the app.
  Add narrower delivery interfaces once real implementations establish the need.

## Non-goals (for now)

- A web renderer (see "Web, later"). Desktop support is outside the milestones.
  GPUI is an optional portability experiment.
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

- Luau through `mlua` with sandboxing, budgets and the interpreter by default. Rust
  edition 2024, Taffy for layout, BoltFFI as the first transport for Kotlin and Swift.
- Android: Compose now (minSdk 28), plus a retained Android View renderer (`perigee-view`,
  milestone 4). iOS (milestone 4): UIKit + TextKit 2, iOS 17 minimum, Liquid Glass
  (`UIGlassEffect` / `UIGlassContainerEffect`) behind `if #available(iOS 26, *)`.
- Toolchains through `mise`. Use the Kotlin Toolchain without project Gradle files on Android
  and a Swift package plus an Xcode sample app on iOS.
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
1. *Re-run the view and diff the tree* (React). Simple, but the cost grows with the
   screen, not the change. Rejected.
2. *Signals with components that run once* (SolidJS). A prop bound to a signal updates only that
   node. **Chosen.**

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
1. *Many high-level widgets in the engine.* Rejected: every new widget becomes an engine change,
   so it stops scaling.
2. *A few general native components, with everything else in Lua or registered by the app*
   (React Native). **Chosen.**

## Architecture

```
Lua app (components, signals)      ── Luau ──┐
perigee-ui: tree, props, ops                 │ engine thread
perigee-layout: Taffy + measure cache        │
perigee-core: loop, tasks, modules, packs ───┘
        │ batches (revisioned)              ▲ events, env, acks, (sync) text measure
perigee-ffi + native adapters (initially BoltFFI)
        │
Perigee engine and callback interfaces
        │
Android: perigee-compose / perigee-view   iOS: PerigeeUIKit
```

### Repository

```
crates/perigee-types    data only: IDs, schemas, geometry, env, events, revisions, wire records
crates/perigee-sdk      extension contracts: module descriptors and factories, calls, grants, handles
crates/perigee-vm       the language-neutral VmFactory, ScriptVm and Host ports
crates/perigee-luau     the Luau implementation (mlua): sandbox, budgets, imports, conversion
crates/perigee-pack     content-addressed manifests, compatibility checks, verified snapshots
crates/perigee-builtins  components and bundled asset provider built against the public SDK
crates/perigee-ui       validated tree transactions, owners, op production
crates/perigee-layout   persistent Taffy tree, measurement classes, snapping, cache
crates/perigee-core     engine loop, mailboxes, grants, disposal, registries
crates/perigee-ffi      BoltFFI exports (Kotlin, Swift); the only unsafe
crates/perigee-cli      `perigee` CLI: generate, check, test (dev later)
crates/perigee-test     fakes and harnesses (dev-dependency only)
<plugin>/schema/        component and module descriptors owned by each plugin
<plugin>/generated/     typed Luau modules, Rust validators and platform codecs
lua/std/                @perigee/std runtime: signals, owners, components, Show/For/Catch
android/                perigee-api contracts, perigee-boltffi adapter, perigee-compose, and perigee-view (milestone 4)
ios/                    PerigeeUIKit package (milestone 4)
samples/cards/          the milestone app: lua/, android/, and bridge/ (its composition root)
```

The crate rules, the extension model and the modularity rules are in
[ARCHITECTURE.md](../../ARCHITECTURE.md).

### Threads and isolation

The app supplies a `VmFactory`. The engine thread creates, uses and drops each VM locally.
A pack is a distribution unit, a context owns a VM and its budgets, and a surface owns a mounted
tree. Start with a single trusted context per mount. Never combine scripts from different trust
domains in one VM. Native extensions are trusted application code.

The engine bounds work per turn and reserves capacity for disposal and cancellation. A private
production driver and a deterministic driver use the same scheduling logic. Short jobs use
bounded workers. Long-lived services run on their own or borrowed runtimes and post owned
results without parking workers. Only the owner thread resumes the VM. A caller can time out
before the job exits. Keep charging the job until exit. See [service lifetimes](../../ARCHITECTURE.md#external-service-lifetimes).
Native scrolling, animations and editing can continue during a stalled engine.
New rows, handler responses and layout updates still depend on engine progress.

### The Lua side

Write strict Luau with ordinary functions and tables. A screen exports a setup function.
Run it once per mount and update individual bindings as their dependencies change. Import
the public module with a literal `require`. Only the runtime may import `@perigee/ui`.

```luau
--!strict
local ui = require("@perigee/std")

local function Counter()
    local count, setCount = ui.signal(0)
    return ui.View {
        style = { gap = 8, direction = "row", align = "center" },
        ui.Text { text = function() return `Count {count()}` end, role = "title" },
        ui.Button { label = "Add", on_press = function() setCount(count() + 1) end },
    }
end

return Counter
```

- The six primitives are `signal`, `computed`, `effect`, `batch`, `untrack` and `on_cleanup`.
  `signal(initial)` returns a getter and setter. Bind both to locals before forwarding either.
  Annotate nullable initial values. Keep setters private to their owner. The
  [graph rules](../../ARCHITECTURE.md#reactive-graph) define scheduling and cleanup.
- Named props and dense positional children share one table. Generate read-only input fields.
  A reactive data prop accepts a constant or a getter (`Value<T> = T | (() -> T)` for
  non-callable data). Pass a getter directly or wrap an expression as above. Annotate a table
  kept in a local, as in `local add: ui.ButtonProps = { ... }`. Strict Luau otherwise refuses it
  for leaving out optional fields. Event handlers
  run only on delivery. The schema distinguishes them. Reject unknown keys before conversion.
- `text = tostring(count())` captures a snapshot. In debug builds warn at untracked setup
  reads and suggest a getter. Exclude handlers and explicit `untrack`. Use `computed` for
  shared or expensive derivations.
- Ordinary helper functions inherit the nearest owner. Pass typed props, getters and named
  actions explicitly. Inject services at the entry point so tests can supply fakes. Consider
  scoped providers for ambient dependencies only if repeated forwarding warrants them.
- Luau evaluates arguments eagerly. Use `Show { when = visible, render = Details }`,
  `For { each = items, key = keyOf, render = Row }` and `Catch { render = App, fallback = ErrorView }`.
  Establish ownership and error handling before calling builders. A hidden branch does no work.
  Dispose its resources when it disappears. See the [examples and analyzer probes](../../research/reports/Luau%20developer%20experience%20for%20Perigee.md).
- The runtime talks to Rust through a small host API: `create(kind)`, `set(id, prop, value)`,
  `reset(id, prop)`, `bind`, `insert(parent, child, before)`, `move`, `remove(id)`. Rust validates each prop
  against the kind's schema when it is set and raises a Lua error naming the prop and the caller's
  source line.
- A host can update a bounded, read-only input signal scoped to the current mount. This lets
  an embedded surface receive fresh data without routing it through a UI event or remounting.
  The setup function receives its getter, as in `local Screen: ui.Screen<Input> = function(input)`.
- `ui.env` has one getter for each fact that a screen can adapt to, such as `ui.env.width()` and
  `ui.env.reduced_motion()`. `ui.env.app_state()` is `"active"` or `"background"`, so a screen can
  react each time the app returns, and `ui.env.is_24_hour()` follows the device's clock. Like the
  palette, neither one causes layout.
- Apps provide modules (`require("@app/...")`) and native components. Async module calls return
  promises that Lua awaits inside owned tasks. State subscriptions expose the latest value.
  Ordered subscriptions deliver every item to a consumer, including consecutive identical items.
  Revocation and disposal cancel producers and invalidate queued results. Privileged native
  objects stay behind opaque handles.
- `@perigee/queue` decides which work starts next, such as requests. It ships only in packs that
  import it, and every name and number comes from the pack:

  ```luau
  local q = queue.create({
      weights = { sources = { screen = 100, sync = 60 }, tags = { user = 2000, shown = 300 }, waiter = 20 },
      lanes = { start = 10, min = 2, max = 40 },
      drop_after_ms = 60000,
      protected = { "user", "shown" },
  })
  local release = q.mark("inbox", "shown")
  local page = ui.await(q.run({ key = "inbox/1", group = "inbox", source = "screen", work = fetch_inbox }))
  ```

  The highest score starts first. It adds the source, the tags of the run and its group, the
  callers and the time waited. Ties go to the oldest. A second `run` with the same key joins the
  first and can only raise it. A caller that leaves doesn't stop the run. Fast runs add lanes.
  Slow runs and the failures in `shrink_on` halve them. `lane = false` starts a run at once.
  A run that waits longer than `drop_after_ms` fails with the code `dropped`, unless it is
  protected. `configure` changes any number at any time. `inspect` lists what waits and runs, with
  the parts of each score, and `on_event` reports each change.
- Per-platform files (`screen.android.luau`, `screen.ios.luau`) and a `platform` table (`os`,
  `version`, feature checks) are the escape hatch for platform-only behavior.

### State ownership

Each fact has one authoritative owner. Share read access and send actions back to that owner.

| State | Owner | Lifetime |
|---|---|---|
| Expanded card, temporary input draft | Local Luau signal | Component |
| Shared filter, selection, draft that survives row reuse | Luau store at the nearest shared owner | Feature or route instance, keyed by item ID where needed |
| Route stack, tabs, sheets | Luau navigation | Session and scene |
| Shared records, cached queries and pending writes | App repository exposed through a plugin | Authorized account, persistent when needed |
| Credentials | Host secret service | App policy, opaque handles in scripts |
| Tree, layout, revisions and delivery | Rust engine | Mount and environment |
| Cursor, composition, selection, focus, scroll and animation | Native control | Live interaction |

A store is an ordinary Luau factory with private writable signals, getters and named actions.
Create it once in the owning scope and pass it to readers. Each route instance gets its own
draft even when two routes display the same saved record.

```luau
local ui = require("@perigee/std")

local function newSelection()
    local selected, setSelected = ui.signal(nil :: number?)
    return {
        title = ui.computed(function()
            local id = selected()
            return if id == nil then "Cards" else "Card " .. tostring(id)
        end),
        pick = function(id: number) setSelected(id) end,
        clear = function() setSelected(nil) end,
    }
end
```

For workflows with races or retries, use a pure `update(state, event) -> nextState, command?`.
Publish the next state before running a command. An owned task sends the result back as a new
event with the operation ID. Keep stores, reducers and caching policy in app code. Defer global
stores, deep proxies, custom equality, actor runtimes and time-travel debugging until measured
needs justify them. See the [research and examples](../../research/reports/State%20management%20for%20Perigee.md).

### Native components (v0 set)

| Kind | What it is | Measurement class |
|---|---|---|
| `View` | Flexbox/grid box: direction, wrap, gap, padding, margin, align, justify, grow/shrink/basis, width/height (dp or %), min/max, aspect, absolute position; background, border, radius, opacity, clip; `on_press`; accessibility (below) | Laid out by Taffy |
| `Text` | String or styled spans; `role` (platform type scale), size/weight/tracking/leading overrides, color, alignment, max lines with ellipsis | Text (sync) |
| `Image` | App asset or URL; fit; tint | Fixed (given size or aspect) |
| `Scroll` | Vertical or horizontal scrolling, not virtualized | Taffy; native owns the offset |
| `List` | Virtualized vertical list (below; milestone 2) | Taffy per item; native owns scrolling |
| `Button` | Native button: label, `on_press`, icon, `variant` (filled, tonal, plain, glass on iOS 26) | Text + platform padding |
| `Switch`, `Slider` | Native controls (milestone 2) | Fixed (platform sizes per environment) |
| `TextInput` | Native editor (milestone 2) | Island |
| `Native` | A component the app registers (milestone 1.5) | Declared at registration |
| `Stack`, `Screen`, `Tabs`, `Sheet` | Navigation, drawn natively (below; milestone 2) | Native chrome; content is Taffy |

**One schema per component.** Each component's props (name, type, default, docs), events,
measurement class and lifecycle (connect, disconnect, reset on reuse) are defined once in
the plugin's own `schema/`. Generate typed Luau modules, Rust validators and platform codecs there.
The app combines qualified names and versions into a deterministic registry, checking both
halves before mount. No external plugin writes into Perigee's source tree.
Registered `Native` components declare the same things and ship conformance tests.

**Accessibility** is part of `View` and every component: names, values, states (checked, selected,
disabled), headings, collection positions, adjustable actions, grouping, live announcements, focus
restoration and modal isolation. Pressable views are keyboard-activatable with a usable hit area.

### Styling and theming

Use typed Luau tables for `style` (box properties) and `variant` for native control presentation.
Keep destructive intent separate from appearance. Start with `surface`, `accent` and `critical`
colour pairs, `body` and `title` typography, and a small spacing scale including `ui.md`.
Keep numeric logical lengths available. An embedded surface inherits its host theme.

```luau
--!strict
local ui = require("@perigee/std")
local brand = require("@app/theme")

local card: ui.ViewStyle = { padding = ui.md, background = ui.accent.fill }

local function Preview()
    return ui.Theme {
        override = { accent = brand.campus },
        render = function()
            return ui.View {
                style = card,
                ui.Text { text = "Preview", role = "title", color = ui.accent.ink },
            }
        end,
    }
end

return Preview
```

- Validate each layer before a shallow merge. Apply component defaults, then the app base
  style, then the selected variant and finally explicit instance overrides. Expand logical
  edge shorthands inside each layer and reject conflicting aliases. Replace composite values as units. Preserve `0` and `false`. Removing a
  field reveals the previous layer or emits `Reset` when no layer supplies it. Combine layers
  with `ui.merge(base, compact, own)`, which skips `nil`. Copy validated
  data or deeply freeze owned constants. Leave caller tables untouched.
- Resolve a role at the consuming node, starting with the nearest override, then ancestors,
  app theme and host defaults. Only roles inherit. Keep `fill` and `ink` together as a
  background and its readable foreground. In the example, `brand.campus` supplies a validated
  pair for each appearance. Nested controls keep their own state colours.
- `Theme` sets up a scope before calling `render` and adds no layout box. `override` accepts a
  table or getter. Replace the local map on change without rebuilding children. Returning `{}`
  restores inheritance even when today's colours match. Preserve the distinction between an
  explicit override and inheritance. Later branches, recycled rows and sheets use their
  current logical scope. See the [two-card example](../../research/reports/Styling%20and%20theming%20for%20Perigee.md#one-card-can-follow-two-themes).
- Native resolves paint locally, including press, focus, disabled feedback and motion. Use
  Material 3 dynamic colour on eligible Android 12+ hosts when enabled, with light and dark
  fallbacks. Resolve UIKit dynamic colours per scene trait collection. Keep materials such as
  iOS 26 `UIGlassEffect` and `UIGlassContainerEffect` on suitable controls and navigation with
  ordinary native fallbacks. Map `body` to Material `bodyMedium` and UIKit
  `UIFont.TextStyle.body`. Apps choose brands, presets, custom typography and saved preferences.
- Check light, dark and higher-contrast palettes after compositing. Target 4.5:1 for regular
  text and 3:1 for qualifying large text and essential control cues, subject to the
  [contrast criteria and exceptions](../../research/reports/Styling%20and%20theming%20for%20Perigee.md#native-defaults-protect-interaction-and-accessibility).
  Use an opaque verified fallback on uncertain backgrounds. Add labels or symbols for warnings.
  Respect reduced motion, reduced transparency and non-colour cues. Reserve button hit areas
  in layout, targeting 48 dp on Android and 44 pt on iOS.

### Motion

Lua says what changes. Native runs every frame, so no motion needs a script timer or a message
per frame. Under reduced motion everything goes straight to its end state.

- **Springs.** `transition` names a spring token. `ui.Theme({ motion = { fast_spatial = { damping,
  stiffness } } })` replaces the tokens it names for everything inside. A new target keeps the
  value and velocity of a spring that is still moving.
- **Presence.** `Show` and `For` take `enter`, `exit` and `spec`. Only content built after the first
  run animates in. A branch that leaves is disposed at once and animates out as a picture, so it
  keeps no scope and receives no events. `expand` also moves the siblings.
- **Swap.** `ui.Swap({ key, render, transition, direction })` rebuilds its branch when the key changes
  and moves the old and new content together. Number keys choose the direction themselves.
- **Style.** `transition_repeat` loops between the plain look and the style. `transition_layout`
  animates new bounds. `pulse_key` plays `pulse` once each time it changes.
- **Gestures.** `Tabs` and `Segmented` with `follow` track the fractional position of the `Pager`
  with that `pager_id` on the same surface. Dragging the tab pill scrubs that pager.
  `Tabs` reserves the bar height by default (`bar_scroll = "fixed"`). With `"exit_always"`,
  content runs under the bar. The bar follows the user's vertical drags and flings one
  for one, snaps hidden at halfway and returns on selection change. The drag has to start on a
  scroll, but counts even where the content fits or is at its end. On iOS a page that fits only
  brings the bar back when the finger lifts. A scroll that the pack starts leaves it alone.
  Leave room for it at the end of the content.
  A `Snackbar` can be swiped away.
- **Folding header.** `ui.FoldingHeader({ header, body, returns, snap })` folds the header away while
  the user drags or flings the `Scroll`, `List` or `Pager` in `body`. The header moves first, then
  the content. `returns = "always"` brings it back on any drag down, `"top"` only once the content
  is at its top. It rests where the finger leaves it unless `snap` is true. Folding never changes
  the size of the content, so it also works on short pages. The drag has to start on the content.
  Android only for now: elsewhere the header stays in place.
- **Programmatic scrolling.** Create `local scroller = ui.scroller()` and pass it to `Scroll` or `List`
  as `controller = scroller`. Call `scroller.to({ y = 120 })` (or `x` for horizontal scrolling),
  `scroller.to({ index = 2 })` or `scroller.to_top()`. Indices start at zero and count only
  mounted rows in a `List`. A request before mount places the content without animation.
  Later requests animate unless you pass `animated = false` or call `scroller.to_top(false)`.
- **Values.** `Progress` animates its value unless `animate` is false. `Text({ roll = true })` rolls
  the digits that change in a single line.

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
- On background, save a small versioned set of non-sensitive route names and parameters per
  account and scene. After process death or pack replacement, start with fresh identities and
  validate routes against the active pack and current grants. Fall back to a valid root for
  invalid routes. Queue deep links until ready and settle pending native transitions before
  conflicting stack changes.
- Recreate signals, effects and subscriptions on remount. Recover durable drafts and reconcile
  pending writes through app storage. Never restore VM memory, live handles, tasks or gestures.
  On logout, retire the session and hide its surfaces before attaching the next account, even
  when signing back into the same account.

### Layout and measurement

- Rust keeps a Taffy node for every UI node. After each tick's effects flush, it recomputes layout
  for dirty nodes and emits `Place { id, rect }` for rects that changed. Rects are relative to the
  parent and count from its start edge. For a scrolling node `Place` also carries the content size.
- Taffy's measure function answers real constraint queries (definite, min-content, max-content),
  not only "max width".
- **Measurement classes:**
  - **Text** is measured synchronously from the engine thread through `measure_text(request)`.
    The host uses only immutable, thread-safe resources (a font-resolver snapshot on Android,
    TextKit on iOS), never a live composition or view. The request carries everything that changes
    the result: constraints, locale, direction, font identity and load revision, text scale, weight,
    spans, line spacing, truncation, max lines. It returns size, baselines, line count and overflow.
  - **Fixed** components (switch, slider, icon button) use per-platform sizes from their schema for
    the current environment. No call is needed.
  - **Islands** (text input, complex `Native` components) get a slot from Taffy and lay out their own
    contents natively. In M2, require an explicit initial estimate when measurement needs a
    mounted view. Publish the first frame at that estimate. Native reports its content size
    asynchronously for the constraints it received. Reject stale measurements and bound
    retries. See [island measurement](../../ARCHITECTURE.md#island-measurement).
- **Plugin measurement** starts with declarative recipes over text and platform metrics. Calibrate
  control sizes against native widgets. Test a size-changing native control beside a sibling before
  committing to size animations. Consider a bounded Rust measurement extension only if needed.
- **Pixel snapping:** the engine snaps absolute edges to physical pixels once, using the
  environment's density. Each node's width is the difference of its snapped edges, and text is
  measured at exactly that width and drawn at it. Rounding a measured size up isn't enough, because
  a one-pixel difference moves a word to the next line. Integer and half-dp spacing values
  (`padding`, `margin`, `gap`) also snap to whole physical pixels before Taffy so stacked items at
  fractional densities keep uniform heights across reorders.
- Limit relayout to two passes. On nonconvergence discard the candidate and disable affected
  actions. Keep a coherent previous frame only while its data, grants and environment remain
  valid. Otherwise show native recovery. Allow island estimates only by explicit contract.
  Wait for changed inputs and a validated full snapshot before resuming. Keep host Back available.
- **Environment.** Keep viewport, insets, density, font scale, locale, direction, accessibility
  preferences, theme and font revisions and immutable metrics in `Env`. Use the real content
  area after bars, safe areas, split screen and keyboard. Update only explicit Luau readers.
  `env_rev` orders updates. Host palette changes alone skip engine measurement and layout.
- Resolve spacing, padding and reserved border widths in Rust before Taffy. Share one immutable
  typography recipe for measurement and drawing. Use platform scaling for the effective text
  role, including nonlinear Android sizes and Dynamic Type. A scalar `font_scale` is insufficient.
- Bound the cache by memory. Key by text, metric spans, effective typography including font load
  generation, density, shaping inputs, constraints, query mode and snapped width. Exclude paint
  and unrelated revisions. Different scopes in one revision may have different metrics. When
  metrics change, invalidate affected measurements, layout ancestors and stale island reports.
- RTL: layout uses logical start/end. Renderers mirror once. Bidirectional text is part of the
  parity corpus.

### Engine ↔ native protocol

**Experimental protocol.** Require exact protocol versions and compatible schema fingerprints.
Built-in renderers evolve with the engine. Independently built adapters declare their tested
versions and capabilities. Check these before starting pack services. Prove an external
upgrade and rollback before offering compatibility guarantees. Freezing the protocol or a
binary ABI requires a separate decision.

**Replaceable transport.** Perigee owns the binary protocol. BoltFFI carries each batch in one
typed call. Only the adapters know its generated types and memory conventions. Renderers use
Perigee engine and callback interfaces. Plugins use the SDK and platform APIs. Any replacement
must pass the same [transport checks](../../ARCHITECTURE.md#engine-transport).

**Binary, never JSON at runtime on the bridge.**
The shared wire types never enumerate plugin-specific props or events. Compare bounded tagged
values with length-delimited binary payloads decoded by generated plugin codecs. Test size, speed,
invalid input and extension without FFI edits before choosing the representation. Use numeric
component, prop and event IDs on the wire. Keep qualified IDs in manifests. JSON descriptors and
test vectors remain readable build inputs.

- **Renderer attachment.** A retained mount can outlive an Android activity. The host assigns a
  fresh `AttachmentId` on each attach, retires the old attachment and sends the new environment.
  Begin with a full snapshot. Scope both directions of renderer traffic to the attachment,
  including environment updates, callbacks, resync requests, detach and health confirmations.
  Reject retired traffic before changing state. Mount-owned inputs and headless jobs remain
  independent of renderer lifetime.
- **Engine → native:** `Batch { protocol, surface, mount_gen, attachment, base_rev, rev, env_rev, ops }` with ops
  `Create { id, kind }`, `Set { id, props }`, `SetText { id, prop, text }`, `Reset { id, prop }`,
  `Insert { parent, id, index }`, `Move`, `Remove { id }`, `Bind { id, binding_gen, events }`,
  `Place { id, rect, content?, measure_rev? }`, and `ShiftChildren { parent, start, count, dx, dy }`.
  `SetText` encodes a single string prop change without a `PropSet` map header, and `ShiftChildren`
  translates a contiguous range of unchanged-size siblings in place.
  - Native validates the entire batch before committing one coherent revision on the UI thread.
    Queue listener callbacks until publication completes. Acknowledge commit separately from
    frame presentation.
  - Pause deltas on a confirmed base-revision gap. Allow one snapshot repair per incident
    across renderer replacements. A delayed acknowledgement alone can mean a busy UI. For
    a verified duplicate on the same attachment, acknowledge again without repeating listeners.
    Follow the [repair limits](../../ARCHITECTURE.md#renderer-recovery).
  - Keep symbolic role references and scope overrides in recoverable tree data. Stage the host
    palette and metrics per attachment and `env_rev`. For a host palette change alone, try an
    acknowledged batch with no node ops. For combined changes, publish the matching palette,
    metrics and rectangles atomically. See the [theme contract](../../ARCHITECTURE.md#theme-resolution).
  - In-flight bytes are bounded. Replaceable values coalesce, but structure changes, input commits
    and actions keep their order.
- **Native → engine:** `Event { surface, mount_gen, attachment, node, binding_gen, observed_rev,
  name, seq, payload }`, `Env`, `Ack { surface, mount_gen, attachment, rev }`, lifecycle and island size reports.
  Publish the binding generation atomically with the handler and data identity, including in
  snapshots. Drop events from old mounts or bindings. Sequence events per attachment and binding.
  A newer unrelated revision alone never invalidates a press. Require a matching geometry
  revision for coordinate-sensitive events. Keep editor replacement sequences separate.
- **Sync calls:** only `measure_text`, from the engine thread. The engine never waits on the main
  thread while the main thread could be waiting on it.

### Interaction ownership

- **Text input:** native owns composing text, selection, cursor, undo, autofill and keyboard
  actions. Lua gets edits with a sequence number and a documented offset encoding (UTF-16 at the
  boundary, converted to Luau byte ranges). Lua may replace the text, but native ignores
  replacements based on an older sequence. Check editor identity, validate offsets against the
  corresponding text and defer replacements during composition. Recheck on commit and resync
  stale replacements.
- **Gestures and animation:** ripple, fling, drag, slider progress, keyboard-inset animation and
  sheet dismissal run natively. Animations are declared in Lua (`animate = { opacity = spring{...} }`,
  enter/exit and layout transitions between old and new rects) and run by the platform. Lua gets
  begin, commit and cancel events, never per-frame callbacks.
- **Scrolling:** native owns the offset and the fling.

### Lists

- Native owns scrolling, so a fling never waits for Lua.
- Key exact row heights by item, width, content revision and effective metrics. Refresh affected
  offscreen estimates and prefix sums on metric changes. Preserve the scroll anchor.
- It prefetches in the direction of travel by velocity × measured preparation time, plus a margin.
  Rows and bytes are capped, and stale windows are cancelled.
- Data identity, cell identity and binding generation are separate, so a recycled cell never shows
  or acts on the wrong record. In `For` and `List`, `key` takes an item snapshot. Reject
  duplicate keys. Pass `render` a live getter per key. Keep it on moves and replacements,
  and dispose its owner on removal. Reusing a cell resets item-local state and listeners
  and advances its binding generation before exposing the new item.
- A row keeps its item when the new one is a frozen copy with the same strings, numbers and
  booleans, as module calls return. A copy that isn't frozen or holds other values is a new item.
- The first visible item and its offset stay put through inserts, image loads and height
  corrections. A focused editor is pinned.

### Renderers

The Renderer SDK consists of the protocol, component schemas, measurement and environment
contracts, lifecycle rules and shared tests. Each toolkit owns its event loop, interaction,
accessibility and painting. Perigee owns component identity, geometry, ordering and publication
rules. A Rust adapter can exchange owned records directly and run the same checks as a foreign
adapter. Keep toolkit handles and generated binding types local.

At host assembly, choose a renderer and validate its available control providers. Start with
platform defaults. In M2, `SurfaceHost.selectDesign(design, overrides)` can replace one control
or a complete provider set on a live surface. Keep the mount, Luau state and accepted edits.
Publish the new bindings and their environment together. Reject an invalid selection before
disturbing the current surface. Paint-only branding changes skip reattachment and layout.
Replacing the toolkit requires a new host integration. Live migration of toolkit objects
and IME sessions is outside this contract. See [renderer compatibility](../../ARCHITECTURE.md#renderer-compatibility).

- **Android (Compose):** one state object per node (props + rect). Measure which readers actually
  recompose. A single custom `Layout` per parent places children at their rects with fixed
  constraints. The text measurer and the renderer share one function that turns a text spec into a
  `TextStyle`.
- **Android (View, milestone 4):** one retained `View`/`ViewGroup` per UI node placed directly at
  its Taffy pixel rect (`view.layout(l, t, r, b)`), avoiding Compose's slot table and recomposition
  overhead. Controls may also opt in through public `ViewComponentBinding` hooks to draw plain leaf
  nodes inline onto an accepting container's `Canvas` (exposing virtual accessibility nodes via
  `AccessibilityNodeProvider` so roles, names and bounds stay identical to retained views), to
  recycle detached views up to a per-control bound, and to apply handler-only `Bind` updates in
  place. The text measurer and renderer share `StaticLayout`/`BoringLayout` instances so drawing
  reuses measured layouts without re-measuring. Palette switches update drawables and paint colors
  with `invalidate()` only, skipping relayout. Visual designs (Material 3, Retro, or minimal
  `Canvas`-drawn controls) plug in as `PerigeePlugin` control sets through `selectDesign`, letting
  apps switch themes live or omit Material Components and Compose completely when unused.
- **iOS (UIKit, milestone 4):** one view/layer node per UI node placed directly at its Taffy
  rect, avoiding a second declarative layout graph. Controls may opt in through public
  `UIKitComponentBinding` hooks to recycle detached views up to a per-control bound and apply
  handler-only `Bind` updates in place. The text measurer and the renderer share
  one TextKit 2 (`NSTextLayoutManager`) typography recipe and reuse off-thread layouts for
  drawing, avoiding colour-only relayout passes and supporting exact line height from iOS 17.
  Controls use native UIKit primitives (`UIButton.Configuration`, `UIScrollView`, iOS 26
  `UIGlassEffect`/`UIGlassContainerEffect`), with `UIHostingController` available for
  SwiftUI-only islands.
- Embedded native surfaces (maps, video, web views) follow the same tree for clipping, z-order, focus
  and modals. Test one under a sheet before promising general embedding.
- In M3, a component may bind an opaque controller owned by a module. Commands and results
  use typed module calls and streams. Replaying a snapshot restores the binding without
  repeating commands. See [controller handles](../../ARCHITECTURE.md#controller-handles).

### Plugins

The engine owns execution, scheduling, lifecycle, isolation, layout and transaction consistency.
Apps build their features through public APIs and choose, configure and compose plugins for Lua
modules, native components, host services, bundle providers, observers and Lua libraries.
Built-ins use the same public `perigee-sdk` as third-party plugins. If a built-in needs a private
hook, extend the public SDK while preserving the engine's guarantees.

A native plugin is a Cargo crate, plus a Kotlin module (and later a Swift package) when it has a
platform half. The app's bridge crate picks plugins with `.plugin(...)`. A plugin may expose
public platform functionality that Perigee has never seen, including Android-only or iOS-only
features. The host opts into native dependencies, OS registrations, permissions and entitlements.
Lua can check availability and use optional alternatives.

Plugins can receive application lifecycle hooks and send typed native events to Lua without a
mounted screen. The host owns event routing and can run a headless plugin within OS limits.
See [native integrations](../../ARCHITECTURE.md#native-integrations) for ownership and cancellation.

### Packs (modular)

- A pack contains source and assets or data only. Its identity is the BLAKE3 hash of its canonical
  manifest. A bundle names one entry pack and its exact set of member hashes.
- The installed binary supplies `lua/std` and exports capabilities. A manifest declares
  `{ id, version, kind, entry?, api_range, sdk_range, std_range, components, modules, files }`.
  Component and module requirements use qualified IDs and version ranges. Optional imports may
  be absent. Check compatibility at selection and again before activation, independently of grants.
  Additive changes to unrelated components must not invalidate packs.
- One public `BundleProvider` offers a local candidate. The app can select, replace, wrap or
  compose providers. Local resolution works offline. Future remote resolution can consult a server
  and stage results locally. Only the pack loader can produce the immutable `BundleSnapshot`
  the engine mounts. Verification or compatibility failure leaves the previous bundle intact.
- The engine reports launch, first frame applied, confirmed health, failure and disposal. The
  host owns promotion, recovery and state migration policy. Keep signing, channels, per-user
  delivery and deltas deferred. [Pack delivery](../../ARCHITECTURE.md#4-pack-delivery) defines
  the checks and when to introduce specialized interfaces.
- `perigee check` checks generated modules for drift and runs strict `luau-analyze`. It also
  rejects unknown keys in literal style and prop tables, which strict Luau lets through.
  Use the same import names in the editor, CLI, headless tests and native app. Resolve
  them against allowed modules in the VM. `perigee test` runs Luau tests headless and
  snapshots ops and rects.
- `perigee dev` sends source edits over a debug-only WebSocket in M2. Check syntax, imports
  and compatibility before replacing a mount. On rejection keep the last working build
  visible and mark it stale. On success retire listeners and remount with a fresh VM and
  fresh local state. A setup failure shows a recoverable native error screen. Native changes
  require a rebuild. Defer state-preserving reload.

### Release builds

Aim for one command, `perigee build --release`, with no profile or executor choices required.
Resolve selected capabilities before compilation. Exclude unused integrations and development
tools from the shipped product. Initialize selected services on demand unless their platform
contract requires an earlier hook. Explain every exception and measure its cost.

Use one default [release configuration](../../ARCHITECTURE.md#release-composition). Compare
alternatives internally on real workloads. Record compressed download, installed footprint,
startup, idle activity and first use separately. Publish the dependency reasons and measured
costs through the [release checks](../plans/2026-12-18-m1-cards.md#release-evidence).
Keep authorization, validation, bounded execution, recovery and safe diagnostics in every build.

### Memory and performance

The host sets shared limits through the public SDK. Rust admits work across engines, including
headless tasks and overlapping replacements. A context has a separate VM heap ceiling. A
surface owns its queued deliveries and mounted resources. Plugins have independent limits
within the shared pool. See [resource accounting](../../ARCHITECTURE.md#resource-accounting).

Keep automatic incremental GC. A VM limit cannot bound Rust buffers or native memory. Track
allocation denial at the point it happens, even if the script catches it. Release reconstructible
resources under pressure while preserving active edits and accepted operations. The host must
stay bounded without advance warning from the OS.

Enforce deterministic limits and cleanup from the first applicable task. Compare startup,
input latency, frame deadlines, memory, idle cost and download size with equal work in native
UI. The [Cards thresholds](../plans/2026-12-18-m1-cards.md#cards-performance-targets) trigger
investigation. Promote a threshold to a CI gate only after establishing repeatability.

### Errors and budgets

**Rebuilding UI must never repeat a business action.** Each failure has one owner that can
decide what is safe to repeat. See the [failure matrix and experiments](../../research/reports/Error%20handling%20and%20recovery%20for%20Perigee.md).

| Owner | Recovery |
|---|---|
| App repository and screen | Model expected service failures as typed outcomes. Keep authorized cached content on refresh failure and offer retry on first-load failure. Hide revoked data immediately. Check status after an uncertain write. |
| Luau | Route unexpected setup, getter, effect, event, task and subscription errors to the nearest live `Catch` for that attempt. Drop retired results silently. Headless tasks report to their host. |
| Rust | Bound work and repair renderer gaps from a trusted tree. A hard VM budget breach or broken graph invariant retires the context and its surfaces. Suspect shared engine state retires the entire engine. |
| Native host | Provide an offline exit independent of the VM, plugins, theme, bridge and renderer. A blocked UI thread, process abort or fatal native failure can prevent in-process recovery. Restore validated durable state on a fresh launch. |

```luau
return ui.Catch {
    render = SummaryPanel,
    fallback = function(_fault, reset)
        return ui.Button { label = "Reopen summary", on_press = reset }
    end,
}
```

- Place `Catch` around an independently useful branch. Keep valuable drafts above it.
  Discard failed tree changes, release the attempt and show the fallback in a fresh scope.
  Preserve earlier state writes and accepted commands. A live fallback action can queue one
  manual reset for a later turn. Recheck its identity and ignore duplicates. Repeated failure
  waits for another user action. Never dispatch consequential writes during setup.
- An uncaught root error or a failed fallback, even in a later binding, ends the mount.
  Stop script execution. The host offers Back, Close or an available native route without
  waiting for the engine. For a transient failure allow one user-requested fresh mount.
  If the same failure recurs, wait for changed inputs. Never retry incompatible bytes.
- A host may declare a silent engine unavailable independently. Report `MountFailed` once
  when the engine can still respond. Confirm health only after presentation of a usable
  root on the current attachment. A usable offline page counts. A spinner or failed-root
  fallback does not. See [health and restoration](../../ARCHITECTURE.md#4-pack-delivery).
- Budgets cover VM heap, nodes, native resources, pending tasks, recursion and callbacks. Host calls
  have their own timeouts, because interrupt checks can't stop a blocking host call.
- Globals are frozen. Modules are scoped. There is no raw filesystem, library loading or
  unrestricted network.
- Each failure (Lua error, budget exceeded, invalid batch, island timeout) has a named, tested
  recovery.

### Observability

- Expose a safe code, phase and opaque incident ID. Localize the action in the app. In debug
  builds include safe stack locations relative to the pack, component, prop, type mismatch,
  binding site and suggested fix where available. Allowlist diagnostic fields including
  generations and recovery decision. Exclude raw exceptions, panic payloads, private values,
  URLs and operation keys. Bound and aggregate repeats. Observer failure cannot block recovery.
- Keep validation messages inline. Announce stale content once without moving focus. If
  recovery replaces the focused panel, move focus to an accessible recovery action.
- Perfetto trace markers for each stage: input → queue → Lua/effects/GC → layout → measure (calls and
  cache misses) → encode → native apply → composition and draw. Markers carry revision and node,
  never field values.
- An inspector over the dev WebSocket (milestone 2): tree, props, dependencies, rects overlaid on the
  device, constraints, semantics, pending tasks. Trace a binding back to its signal reads.
  Show each style field's winning layer, role, scope and resolved palette or metrics.
- Replay synthetic events, IDs and completions with a manual clock and fake command runner.
  Compare emitted commands and UI operations. Never replay writes against live services.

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
- **Baseline.** Compare plain Compose, an empty engine and populated Cards with identical shell
  settings. Measure first usable frame, input to presentation, frame percentiles, memory, size,
  idle cost, allocations, startup stages, JNI calls and native versus engine text work. Compare
  interpreter and supported codegen. Use the emulator and simulator only. Hardware conclusions
  remain provisional.

## Milestones and exit gates

- **M0 · Experiments.** Check Android and iOS text parity, arm64 Luau and combined BoltFFI exports.
  Establish the Compose reference before measuring a disposable Android counter through Luau,
  Taffy, BoltFFI and Compose. Stop if a core assumption fails.
  Prove that Rust observes caught heap denials in every enabled VM mode.
  Measure Luau compiler choices and verify callbacks in a shrunk Android release.
- **M1 · Cards.** Ship the first sample locally with signals, a VM factory, a built-ins crate,
  a registry, a bundled provider, the revisioned protocol and native rendering. Run the same
  Cards pack headless. Require parity, bounded stall recovery, TalkBack and benchmark evidence.
  Prove a palette switch on 200 cards skips engine layout and a font change reflows correctly.
  Require bounded snapshot repair and a reachable native exit with a silent engine.
  Require bounded retained resources under churn, complete mount cleanup and idle silence.
  Run the same button behavior tests against Material 3 and a custom Compose provider.
  Check the generated release manifest against the shipped application and compare compiler profiles.
- **M1.5 · Extensions.** Prove independent schema generation, a native component, a module, worker
  execution, theme resolution and subscriptions from an external plugin. Installing it requires no engine edits.
  Require one observed submission across a failed result panel, reset and rotation.
  Prove deferred service completion without holding a worker. Run the public compatibility
  fixtures from an independent host.
  Prove exclusion, idle cost and removal for an optional plugin.
  Require bounded queues, correct rebinding and cleanup under load. Exercise an opt-in Android
  plugin through lifecycle changes and native events with no surface.
- **M2 · Android interaction.** Navigation, gestures, transitions, restore, virtualized lists,
  images, input, switches, sliders, debug reload and inspector. Test IME, cancelled predictive
  back, missing restored routes after an update, a fast fling under stall and protocol recovery.
  Prove asynchronous sizing with an external island. Verify editor handoff before switching
  a complete control set on a live mount. Stress reattachment during navigation and reload.
- **M3 · Applications.** Validate named grants, revocation, opaque handles and trust isolation
  before exposing privileged services. Test OS permission denial and revocation during headless
  work. Prove controller binding, rotation and owner cleanup with an external plugin.
  Build one real app screen, beyond the samples, on Perigee.
  Require release traces and an accessibility walkthrough.
- **M4 · Retained View & iOS renderers.** Build `android/perigee-view` and `ios/PerigeeUIKit` side
  by side against the same Renderer SDK: direct rect placement, shared measured text layouts
  (`StaticLayout`/`BoringLayout` on Android, TextKit 2 on iOS), TalkBack/VoiceOver, navigation, and
  sample and pilot screens on the emulator and simulator. Prove pluggable View designs (Material 3
  and a custom/Retro provider) via `selectDesign` and lean release sizing without Compose or unused
  Material dependencies. Build both renderers without their native transport adapters and run the
  common transport suite against the real adapters. Test iOS app and scene delegate forwarding,
  plugin build requirements, and fallback when a platform-only capability is absent.
- **Optional proofs.** Test GPUI and Iroh independently before combining them. Keep both
  dependencies outside the default host. Follow the [portability checks](../plans/2026-12-18-m1-cards.md#optional-portability-experiments).
- **Later.** OTA delivery plugins, migration and offline recovery tests, and a web experiment.
  The protocol and public APIs remain unfrozen until an explicit decision.

## Left to the builder

- Plugin payload encoding, based on the M0 comparison.
- Taffy style coverage beyond the props listed for `View`.
- Which complex components need more than declarative measurement recipes.

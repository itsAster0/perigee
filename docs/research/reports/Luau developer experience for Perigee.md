# Let strict Luau guide Perigee’s API

**Give developers ordinary typed Luau modules, components that run once and signals that return a getter and a setter.** A screen should be a function you can open in an editor, call with a fake data source and mount unchanged on Android. Two findings informed the [design](../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side). Both analyzers tested rejected the original single-function signal when the value could be `nil`. Both accepted separate readers and writers, and the language server completed component properties from ordinary imported modules. Use generated typed modules for built-ins and plugins, then require a lazy function wherever Perigee needs to control when a subtree comes into existence. **The tool probes below ran against stubs. The three screen examples are proposals**, with no engine implementation or device performance claims ([project status](../../../AGENTS.md)).

## A counter teaches the entire binding model

Here is the first file I would put in the sample. The public import is `@perigee/std`. Keep [the host bindings](../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings) private. A screen module exports its setup function so that each mount creates independent state.

```luau
--!strict
local ui = require("@perigee/std")

local function Counter()
    local count, setCount = ui.signal(0)

    return ui.View {
        style = { gap = 8, direction = "row", align = "center" },
        ui.Text { text = function() return `Count {count()}` end },
        ui.Button {
            label = "Add",
            on_press = function() setCount(count() + 1) end,
        },
    }
end

return Counter
```

**The schema tells Perigee when to call each function.** A constant supplies a value once. A getter supplies a value whenever a dependency changes. An event handler runs only on delivery. A binding must never call a handler to discover its purpose. For non-callable data, generate a type such as `Value<T> = T | (() -> T)`. When a string getter already exists, pass it directly as `text = title`. Reserve `computed` for a shared or expensive derivation. A reader who writes `text = tostring(count())` captures the initial count forever. In debug builds point to that setup read and show the getter form. Suppress the warning inside handlers and explicit `untrack` calls ([graph contract](../../ARCHITECTURE.md#reactive-graph)).

| Precedent | What transfers to Perigee | Where to draw the line |
|---|---|---|
| [Vide creation](https://centau.github.io/vide/api/creation.html) and [implicit effects](https://centau.github.io/vide/tut/crash-course/8-implicit-effect.html) | Named properties, positional children and short getter functions make small screens easy to read. | Restrict numeric entries to dense, ordered nodes. Mixing actions and factories into the same positions makes completion and validation harder. |
| [Fusion 0.3 scopes](https://elttob.uk/Fusion/0.3/tutorials/fundamentals/scopes/) and [computeds](https://elttob.uk/Fusion/0.3/tutorials/fundamentals/computeds/) | Give each resource a lifetime and clean up descendants. Explicit tracked reads make dependencies easy to audit. | Pass a scope to every helper only if implicit ownership proves hard to debug. Perigee already tracks reads inside getters. |
| [React Lua](https://github.com/jsdotlua/react-lua/blob/main/docs/api-reference/react.md) | Its binding and updater pair fits Luau multiple returns. Rerendering with `useState` would make ordinary conditional expressions intuitive. | Rerendering would change how setup, subscriptions and state identity work across the engine. Keep the planned single execution per owner. |
| [Solid](https://docs.solidjs.com/concepts/reactivity/) | One setup per component and separate read and write functions give a useful mental model. | Luau has no JSX transform here. Authors must put changing expressions in getters explicitly. |

The main cost is that **valid Luau can still describe a frozen screen**. A setup-read warning, a small working example and an inspector showing which getters read which signals are more valuable early than another syntax layer. No library comparison above establishes a performance ranking.

## Two small tool probes change the public contract

On macOS arm64, [Luau 0.751](https://github.com/luau-lang/luau/releases/tag/0.751) using its default new solver and [Luau LSP 1.71.0](https://github.com/JohnnyMorganz/luau-lsp/releases/tag/1.71.0) in standard mode both reported a type error on the final read below. The equivalent numeric signal worked. Save this as `src/overload.luau` to reproduce the result.

```luau
--!strict
type Signal<T> = (() -> T) & ((T) -> ())
local function signal<T>(_x: T): Signal<T> error("stub") end
local s = signal(nil :: string?)
s("a")
s(nil)
return s()
```

```sh
luau-analyze --mode=strict src/overload.luau
luau-lsp analyze --platform=standard src/overload.luau
```

Both commands exited 1. The analyzer reported `Calling function (() -> string?) & ((string?) -> ()) with argument pack () is ambiguous.` The nullable write signature also permits zero arguments. Counting arguments at runtime cannot repair this static ambiguity. The old solver accepted this case, so pin versions and solver settings and rerun the probes on upgrades. This tests the straightforward [overloaded signature](https://luau.org/types/unions-and-intersections/), leaving more elaborate encodings open.

Replace the file with the following and both commands exit 0.

```luau
--!strict
local function signal<T>(_x: T): (() -> T, (T) -> ()) error("stub") end
local selected, setSelected = signal(nil :: string?)
setSelected("a")
setSelected(nil)
return selected()
```

**Give initially empty state its intended type.** Bare `signal(nil)` inferred only `nil`. Even with the pair, the tools accepted `setSelected()`, so enforce exactly one argument in the setter to protect explicit clearing. Bind the pair to locals before passing either function onward. A trailing function call can expand into multiple values in a Luau argument list or table ([Luau syntax](https://luau.org/syntax/), [table construction](https://www.lua.org/manual/5.1/manual.html#2.5.7)). Keep the setter private and export named actions such as `pick` and `clear`. The other five primitives, raw equality, immutable replacements and batch semantics can stay as planned.

The second probe used a project-root `.luaurc` containing `{"languageMode":"strict","aliases":{"perigee":"./generated"}}` and an ordinary typed `generated/pair.luau` imported with `require("@perigee/pair")`. The CLI resolved it. A direct JSON-RPC completion request to the language server with standard platform and Roblox sourcemaps disabled returned component names after `ui.` and offered `label` and `on_press` inside `ui.Button { }`. After supplying `label`, only `on_press` remained of those two. Both positional and named children passed analysis. Both rejected a number in place of a node. These results cover a small typed module and language-server responses. Real plugin generation, editor ranking, generic list inference and embedded imports still need verification ([static imports](https://luau.org/types/considerations/), [aliases](https://rfcs.luau.org/require-by-string-aliases.html), [editor settings](https://github.com/JohnnyMorganz/luau-lsp/blob/1.71.0/editors/code/package.json)).

Generate **ordinary importable `.luau` modules** from each plugin’s schema. Do not assume `perigee.d.luau` supplies CLI globals. In the probe, `defs.d.luau` with ordinary module code resolved as `defs.d` only, and standalone analysis rejected a global `declare` statement. The [0.751 analyzer](https://github.com/luau-lang/luau/blob/0.751/CLI/src/Analyze.cpp) lacks the language server’s definitions option. Prefer real typed adapters. Where a native implementation needs an analysis stub, exclude it from the pack and verify the packaged module under the same import name against its exports and schema fingerprint. Resolve those names through the host’s allowlist. An editor alias grants no filesystem access.

Use read-only input fields such as `{ read label: Value<string>, read on_press: () -> () }`. The probe accepted a reusable local table with a string label here where a mutable field failed because the local type was narrower. **An extra misspelled field still passed** when required fields were present. Validate all supplied keys at the constructor before dropping or converting any, then validate values in Rust. A misspelled optional callback is an especially useful negative test ([read-only properties](https://rfcs.luau.org/property-readonly.html), [width subtyping](https://luau.org/types/tables/)).

## A todo row needs identity and a lifetime

Use ordinary functions for reusable components. Pass a read accessor for changing data and a named action for each permitted operation. This M2 excerpt assumes the same `ui` import. The feature store supplies `items` and a synchronous local `add`. The route supplies `open`, which can call `nav.push("todo", { id = id })` so a detail screen resolves the current record by ID ([navigation guidance](https://developer.android.com/guide/navigation/use-graph/pass-data)).

```luau
type Todo = { read id: string, read title: string }
type RowProps = { read item: () -> Todo, read open: (string) -> () }
type TodoProps = {
    read items: () -> {Todo},
    read add: (string) -> boolean,
    read open: (string) -> (),
}

local function TodoRow(p: RowProps)
    return ui.Button {
        label = function() return p.item().title end,
        on_press = function() p.open(p.item().id) end,
    }
end

local function Todos(p: TodoProps)
    local draft, setDraft = ui.signal("")
    return ui.View {
        ui.TextInput {
            on_change = function(edit) setDraft(edit.text) end,
            on_submit = function(edit)
                if p.add(edit.text) then edit.clear_if_current() end
            end,
        },
        ui.Text {
            text = function()
                return if draft() == "" then "Enter a task" else "Press return to add"
            end,
        },
        ui.For {
            each = p.items,
            key = function(todo: Todo) return todo.id end,
            render = function(item: () -> Todo)
                return TodoRow { item = item, open = p.open }
            end,
        },
    }
end
```

The key function receives a snapshot. The row receives **a live getter for that key**. Reordering moves nodes, a replacement record updates the existing accessor and deleting the key runs cleanup. Reject duplicate keys. A virtualized `List` should use the same signatures and additionally reject a delayed press after a cell changes identity. Reading the latest item alone could redirect the press to the wrong task ([Compose keys](https://developer.android.com/develop/ui/compose/lists#item-keys), [Perigee lists](../../superpowers/specs/2026-12-18-perigee-design.md#lists)).

The proposed `clear_if_current` is a local SDK helper that sends an editor identity and sequence. Native keeps the cursor, composition and undo history. If submission 41 completes after edit 42, preserve edit 42. Apply a successful clear through the normal edit path. For remote saves, retain the draft until accepted, tag replies with an operation ID and cancel the screen’s waiting task on disposal. The app repository reconciles any durable work already accepted ([native interaction](../../superpowers/specs/2026-12-18-perigee-design.md#interaction-ownership), [Compose text input](https://developer.android.com/develop/ui/compose/text/user-input)).

**Ordinary children can be eager. A boundary needs a builder.** Luau evaluates arguments before entering the called function. `ui.Catch { Risky() }` cannot catch a setup error from `Risky`, and `ui.Show { when = visible, Expensive() }` eagerly starts hidden work ([function calls](https://www.lua.org/manual/5.1/manual.html#2.5.8)). Have the boundary establish ownership and stage tree changes before invoking the builder.

```luau
return ui.Catch {
    render = function()
        return ui.Show { when = visible, render = Expensive }
    end,
    fallback = function() return ui.Text { text = "Could not display tasks" } end,
}
```

A plain helper like `TodoRow` inherits the nearest route, branch or keyed owner. Capitalizing a function creates no lifecycle. Tie effects, tasks and subscriptions to that owner, run cleanup once and keep healthy siblings updating after a boundary fails. If a fallback itself fails, terminate the mount with the native fallback. Pass dependencies explicitly until repeated forwarding justifies a scoped provider for ambient values such as theme or locale ([Compose dependency guidance](https://developer.android.com/develop/ui/compose/compositionlocal), [Perigee ownership](../../ARCHITECTURE.md#reactive-graph)).

## Attendance tests whether plugins feel like ordinary code

In the reference app, `scripts/screens/attendance.luau` lines 6–49 repeat declarations and wrap an untyped import despite the exports in `scripts/shared/attendance.luau` lines 6–79. The screen also budgets widgets by hand at lines 78–82. **Make zero duplicated domain declarations an acceptance test.** The app should supply a typed projection, and a virtualized list should handle how many rows to mount. This is an M3 design exercise, leaving the pilot screen open.

Here the app generates types for its attendance module and provides a typed adapter with `watch()`. The entry point passes that adapter or a test double. The app’s `AttendancePage` helper receives the same page for status, refresh and details. Its lazy body survives refresh. The names `Source`, `Course` and `display_label` illustrate proposed app exports, with no academic types in Perigee.

```luau
local ui = require("@perigee/std")
local attendance = require("@app/attendance_types")
local AttendancePage = require("./AttendancePage")

local function Attendance(source: attendance.Source)
    local page = source.watch()
    local selected, setSelected = ui.signal(nil :: string?)

    return AttendancePage {
        page = page,
        selected_key = selected,
        on_dismiss = function() setSelected(nil) end,
        body = function()
            return ui.List {
                each = page.courses,
                key = function(c: attendance.Course) return c.key end,
                render = function(course: () -> attendance.Course)
                    return ui.Button {
                        label = function() return course().display_label end,
                        on_press = function() setSelected(course().key) end,
                    }
                end,
            }
        end,
    }
end

return Attendance
```

Keep `@app/attendance_types` pure so importing the screen never starts a privileged service. At the composition root, bind `local source = require("@app/attendance")` and mount a function that returns `Attendance(source)`. A headless test calls `Attendance(fakeSource)` instead. For an optional plugin, choose the fallback **before** requiring it. Validate required capabilities before mounting. Grant checks still apply at import, use and delivery. After revocation, hide protected values and retire outstanding work ([public module contract](../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust)).

Use one bounded page subscription per reader with cleanup registered at setup. Keep cached rows and scroll position on refresh failure. Show retry if the first load fails without data. Close the detail sheet when its key disappears. Theory and lab can share a course code, so use the app’s course key within account and semester. Keep projection math, cache coordination, history reconciliation and the Insights setting in app code. Test that a previous session cannot update a replacement screen. These cases follow the reference app’s `features/attendance/src/app/features/attendance/AttendanceScreen.kt` lines 40–70 and 117–153, `rust/app-core/src/pages/attendance.rs` lines 21–121 and `rust/client-analytics/src/records/attendance.rs` lines 255–297 and 491.

## Make the editor, CI and device agree

The best early tool is a **single fixture that fails in the right place**. Use the same imports in the language server, standalone analyzer, headless runner and native sample. In CI, check generated output first, then analyze in strict mode with the pinned solver, then run headless tests. Keep a deliberate type failure as a control. In the 0.751 probe, `luau-analyze --formatter=plain` printed the error and exited **0**. Default and GNU output exited **1** ([analyzer exit logic](https://github.com/luau-lang/luau/blob/0.751/CLI/src/Analyze.cpp#L607-L610)).

For a runtime error, show something like `attendance.luau:24 · Button.label · expected string, received number · return a string from the getter`. Preserve pack-relative source names and line numbers through the [mlua chunk API](https://github.com/mlua-rs/mlua/blob/main/src/chunk.rs). Capture the binding location as well as the failure site where possible. Record safe types and codes, omit private values, and keep diagnostic overlays in debug builds. Expected network failures belong in the page state.

For `perigee dev`, validate syntax, imports and compatibility before replacing a running mount. Keep the last working build visible on validation failure and label it clearly. A valid script edit creates a fresh VM and resets local state. A failure during the new setup needs a recoverable native error screen. Rotation can retain the mount and replace only the renderer. Native code changes require a rebuild. State-preserving reload adds rules for closures, subscriptions and old editors, as illustrated by [React Native Fast Refresh](https://reactnative.dev/docs/fast-refresh) and [Flutter reload](https://docs.flutter.dev/tools/hot-reload). Defer it until a reset is demonstrably costly.

| When | Proposed change or proof |
|---|---|
| [M0 counter](../../superpowers/plans/2026-12-18-m1-cards.md#task-4b-disposable-end-to-end-android-counter) | Try the paired signal syntax. Keep the existing measurement experiments in order. |
| [Task 6](../../superpowers/plans/2026-12-18-m1-cards.md#task-6-perigee-types-descriptors-and-the-generator) | Generate typed modules and read-only inputs. Verify completions, a bad child, a wrong return type, a misspelled optional event and a stale schema. |
| [Task 10](../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings) | Exercise explicit nil, omitted setter argument, zero hidden subscriptions and a throwing setup inside a lazy boundary. |
| [M1 Cards](../../superpowers/plans/2026-12-18-m1-cards.md#task-15-the-cards-sample-desktop-and-android) | Press Add twice, observe both actions, inspect one changed label per settled press and reorder by key. Assert user-visible behavior headlessly. Verify focus and TalkBack separately on Android ([accessibility testing](https://developer.android.com/develop/ui/compose/accessibility/testing)). |
| [M1.5 extensions](../../superpowers/plans/2026-12-18-m1-cards.md#task-19-owner-bound-subscriptions) | Type-check a real external plugin and a fake against one consumer. Race disconnect with a late reply, preserve identical ordered events and verify one cleanup. |
| [M2 and M3](../../superpowers/specs/2026-12-18-perigee-design.md#milestones-and-exit-gates) | Break a module and fix it. Require one live listener afterward. Test composing text during a delayed clear, cancelled back, stale attendance data and denied access. |

## Conclusion

Give a developer unfamiliar with the engine a small change to make. Ask them to add a typed optional button action, then refresh an attendance row while its sheet is open. Record where they need a cast, a duplicate declaration, a manual cleanup or knowledge of the bridge. Those friction points should drive the next SDK revision. The most useful evidence for freezing the API will be a feature that works through a public plugin and a fake with exactly the same screen code.

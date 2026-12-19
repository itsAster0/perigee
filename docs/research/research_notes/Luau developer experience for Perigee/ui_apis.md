# Luau UI authoring APIs

## Which precedents suit Perigee?

### Takeaway

Build a small native Luau API combining Vide's concise property tables, Solid's setup-once mental model, Fusion's lifecycle discipline and the paired binding precedent in React Lua. Keep the rendering model and app SDK Perigee's own.

### Cited Findings

- Vide uses a string or number keyed property map of unknown values. It distinguishes event functions from value functions by property kind. Numeric keys can mean a child instance, a dynamic producer or an action. Its counter demonstrates the same event/getter shape as Perigee's planned API. [Vide creation](https://centau.github.io/vide/api/creation.html) and [Vide implicit effects](https://centau.github.io/vide/tut/crash-course/8-implicit-effect.html).
- Vide has stable and rerunnable scopes and disposal cascades to descendants. Its conditional and collection helpers control creation and deletion through these scopes. The sample implementation of its index-based mapper keeps a source for an existing index and updates that source when the associated value changes. [Scopes](https://centau.github.io/vide/tut/crash-course/6-scope.html), [dynamic scopes](https://centau.github.io/vide/tut/crash-course/11-dynamic-scopes.html), [mapper internals](https://centau.github.io/vide/tut/advanced/dynamic-scopes.html).
- Fusion 0.3 separates children, events and tracked reads with `[Children]`, `[OnEvent "Activated"]` and `use(value)` inside computed functions. Objects register cleanup in explicit scopes, with reverse cleanup order and optional inner scopes. [Parenting](https://elttob.uk/Fusion/0.3/tutorials/roblox/parenting/), [events](https://elttob.uk/Fusion/0.3/tutorials/roblox/events/), [computeds](https://elttob.uk/Fusion/0.3/tutorials/fundamentals/computeds/), [scopes](https://elttob.uk/Fusion/0.3/tutorials/fundamentals/scopes/).
- React Lua uses `createElement`, special host event keys and `props.children`. Updating `useState` rerenders. Its separate `useBinding` returns a binding and an updater as two Luau results. The documentation warns that extracting a plain value via `getValue()` during render can disconnect updates. [React Lua API, see useState, React.Event and useBinding](https://github.com/jsdotlua/react-lua/blob/main/docs/api-reference/react.md).
- Solid executes component setup once. A read in setup captures a snapshot. Tracking happens in a memo, effect or compiler-supported JSX expression. Its docs also illustrate getter/setter pairs, lifting state and accidentally leaking an effect per click. [Solid reactivity](https://docs.solidjs.com/concepts/reactivity/).
- Perigee has already selected one-time setup, Luau-owned tracking, generated constructors, Rust validation and keyed control flow. It currently specifies a combined read/write signal. [Design](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side), [architecture](../../../ARCHITECTURE.md#reactive-graph), [Task 10](../../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings). For published report paths from reports/ use ../../superpowers and ../../ARCHITECTURE.md instead.

### Inferences

Compare sketches of a single button whose caption changes on tap. These are illustrative API fragments assembled from the linked docs, with host, scope and imports assumed. They are not performance measurements.

~~~luau
-- Vide
local n = source(0)
return create "TextButton" {
    Text = function() return tostring(n()) end,
    Activated = function() n(n() + 1) end,
}

-- Fusion 0.3
local n = scope:Value(0)
return scope:New "TextButton" {
    Text = scope:Computed(function(use) return tostring(use(n)) end),
    [OnEvent "Activated"] = function() n:set(peek(n) + 1) end,
}

-- React Lua, inside a component
local n, setN = React.useState(0)
return React.createElement("TextButton", {
    Text = tostring(n),
    [React.Event.Activated] = function() setN(function(old) return old + 1 end) end,
})

-- Proposed Perigee
local n, setN = signal(0)
return Button {
    label = function() return tostring(n()) end,
    on_press = function() setN(n() + 1) end,
}
~~~

- Keep `View`, `Text`, `Button`, `on_press`, `Show`, `For`, `Catch` to fit the design and planned generator. Roblox instance reflection, property change signals, runtime action keys and Solid's JSX transform cannot be assumed on a standalone Rust host. Generate constructor-specific records from schemas instead. An event field registers a handler and never calls it during binding. A data field accepts `T | (() -> T)` for non-callable data T. No arity or prefix guessing. Use getter-only props for derived values to keep custom components simple. Reserve `computed` for costly/shared work.
- Prefer a getter/setter pair, as a proposed change to the existing signal contract. Getter-only children can be supplied exactly the read capability. Write `local selected, setSelected = signal(nil :: string?)` and `setSelected(nil)`. Coordinate with checker notes for the actual caveat around zero-argument optional parameters. The six primitive names can stay. If adopted, change the architecture, examples, Task 10 test and related design text together. Avoid two parallel spellings.
- Keep stores as ordinary local factories with named actions and private setters. Pass typed readers and named commands through props. Introduce typed context only upon repeated deep forwarding, with a lazy subtree factory and one lookup on setup. Never treat a context as a permission grant or global cross-mount singleton.

### Gaps

No data here supports speed, adoption or productivity rankings. None of the external renderers verifies Perigee's native bridge or scheduling behavior.

## How should children, ownership and errors work?

### Takeaway

Use immediate children for ordinary containers and explicit lazy builders at every scope-changing boundary. The distinction follows from Luau evaluation order and is essential for correctness.

### Cited Findings

- Luau uses Lua 5.1 syntax as its baseline. Calling a function with braces is an ordinary call. Arguments are evaluated first. An unkeyed final function call can expand multiple return values into the table. [Luau syntax](https://luau.org/syntax/), [grammar](https://luau.org/grammar/), [Lua table constructors](https://www.lua.org/manual/5.1/manual.html#2.5.7), [Lua function calls](https://www.lua.org/manual/5.1/manual.html#2.5.8).
- Luau specifies ordered traversal of a consecutive array portion. Other keys are unordered. Its sealed types admit extra fields through width subtyping. [Luau iteration](https://luau.org/syntax/#generalized-iteration), [table types](https://luau.org/types/tables/).
- Perigee distinguishes stable row identity from recycled cell and handler generation. It separates collection tracking from ownership in `untrack`, and stages tree mutations at `Catch` but leaves signal writes intact. [Lists](../../../superpowers/specs/2026-12-18-perigee-design.md#lists), [graph](../../../ARCHITECTURE.md#reactive-graph). Vide's `untrack` in the dynamic scopes tutorial also establishes a stable scope, a behavioral mismatch to account for. [Vide internals](https://centau.github.io/vide/tut/advanced/dynamic-scopes.html).

### Inferences

- Use `View { style = { gap = 8 }, Text {...}, Button {...} }`. Generated container records may include `[number]: Node` alongside named props. Reject illegal leaf children, non-positive, fractional, duplicate effective identities or sparse indices at the appropriate validation point. Never infer order from named props. Ensure each constructor returns one node or an opaque group/anchor handle, even for an empty branch. Preserve runtime diagnostics for extra keys and test typos via forwarded local tables.
- `Show { when = visible, Expensive() }` creates the subtree even when hidden. `Catch { Risky() }` cannot intercept a setup failure occurring before the call. Supply factories instead. Create the owner and staged subtree before invoking them, retain boundary membership on later effects, clean failed resources once, flush healthy siblings. Expected network states use typed results. Prevent fallback recursion per Task 10. Test that hidden branches create zero subscriptions and a throwing builder installs only the fallback.
- Normal component calls are plain function calls. No wrapper can infer a new owner from the function's capitalization. The simplest design lets ordinary helper functions inherit the nearest mount, route, branch or keyed owner. If independently disposable custom components are required, use an explicit typed component wrapper establishing an owner before setup. Avoid an implied per-call lifecycle promise. Controls that construct children later must retain their parent owner. A getter must not build a new subtree on each read.

~~~luau
type Item = { id: string, title: string }
type RowProps = { item: () -> Item, open: (string) -> () }

local function Row(p: RowProps)
    return Button {
        label = function() return p.item().title end,
        on_press = function() p.open(p.item().id) end,
    }
end

-- Proposed signatures. 'rows' reads the latest array, 'visible' reads a boolean.
return Catch {
    render = function()
        return Show {
            when = visible,
            render = function()
                return For {
                    each = rows,
                    key = function(x: Item) return x.id end,
                    render = function(item: () -> Item)
                        return Row { item = item, open = open }
                    end,
                }
            end,
        }
    end,
    fallback = function() return Text { text = "Could not display items" } end,
}
~~~

- Treat the nested example as a boundary demonstration, not required wrapping for every list. `For` computes a stable unique key from a raw item and feeds a live getter to one owner per key. A same-key replacement changes the getter, a reorder moves nodes, a deletion cleans up. Recycled cells need fresh binding generations and stale input rejection. Do not use identity of a newly fetched record table or array index for business records.
- Warn on setup-time reads such as `label = p.item().title`, with a fix `label = function() return p.item().title end` and source location. Intentional snapshots can be explicitly untracked. Handler reads are expected. Do not depend on an overbroad "signal read outside tracking" warning.

### Gaps

The sample API is proposed. Verify mixed tables and typed callbacks with the pinned analyzer, then confirm dynamic owner behavior, disposal and coalescing using the planned headless runner. The design does not yet define how a custom component helper receives an independent lifetime.

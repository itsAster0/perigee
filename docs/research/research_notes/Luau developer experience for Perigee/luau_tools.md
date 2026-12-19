# Standalone Luau typing and tooling

## Which authoring API works under strict mode?

### Takeaway

Recommend plain typed Luau functions, immutable prop views, named properties and positional children, and a **getter/setter pair** for every writable signal. This changes the [proposed overloaded signal syntax](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side). It keeps the six primitives and read syntax while removing a verified ambiguity with nullable state.

### Cited Findings

- I downloaded the official macOS artifacts of [Luau 0.751](https://github.com/luau-lang/luau/releases/tag/0.751) and [Luau LSP 1.71.0](https://github.com/JohnnyMorganz/luau-lsp/releases/tag/1.71.0), checked SHA-256 against GitHub release metadata, and used them on Darwin arm64 in an isolated directory. These are reproducible type probes with stub methods, no Perigee implementation. The languages' [intersections](https://luau.org/types/unions-and-intersections/) describe overloaded signatures. [Strict mode](https://luau.org/types/) still uses structural typing.
- **Probe A**. Save as `src/overload.luau`. Commands `luau-analyze --mode=strict src/overload.luau` (new solver by default) and `luau-lsp analyze --platform=standard src/overload.luau`. Both exited 1, a type error, not a lint. Exact default analyzer diagnostic follows. Old solver `--solver=old` exited 0 on this case. No custom flags on LSP. The LSP CLI additionally logged a warning that no definition file was provided and read the .luaurc below.

```luau
--!strict
type Signal<T> = (() -> T) & ((T) -> ())
local function signal<T>(_x: T): Signal<T> error("stub") end
local s = signal(nil :: string?)
s("a")
s(nil)
return s()
```

```text
./src/overload.luau(7,8): TypeError: Calling function (() -> string?) & ((string?) -> ()) with argument pack () is ambiguous.
```

- **Probe B**. Both commands above pointed at `src/simple.luau` exited 0. Only typed declarations were checked. The earlier overloaded API worked with numbers. With optional strings both the getter and the setter could be called with zero args, explaining the ambiguity. `setS()` also typechecked in the pair variant. Require a supplied argument at runtime if accidental clearing matters. In a separate probe plain `signal(nil)` inferred nil alone and a later `setS("x")` produced `Expected this to be 'nil', but got 'string'`. Give a type to initially nil values and other deliberately wide initial states.

```luau
--!strict
local function signal<T>(_x: T): (() -> T, (T) -> ()) error("stub") end
local s, setS = signal(nil :: string?)
setS("a")
setS(nil)
return s()
```

- **Probe C**. In `generated/pair.luau` I tested these declarations (unused Signal type elided). Both mixed children and `children = {...}` worked with the alias below. `luau-analyze src/pair.luau` and `luau-lsp analyze --platform=standard src/pair.luau` exited 0. Both `View {gap=8,12}` and `Explicit {gap=8,children={12}}` failed strict analysis, expected Node, got number. The choice is readability and consistency with the [design](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side). No wrapper or special syntax required.

```luau
--!strict
export type Value<T> = T | (() -> T)
export type Node = { tag: string }
export type ButtonProps = {label: Value<string>, on_press: () -> ()}
local function signal<T>(_initial: T): (() -> T, (T) -> ()) error("stub") end
local function Text(_p: {text: Value<string>}): Node error("stub") end
local function Button(_p: ButtonProps): Node error("stub") end
local function View(_p: {gap: number?, [number]: Node}): Node error("stub") end
local function Explicit(_p: {gap: number?, children: {Node}}): Node error("stub") end
return {signal=signal, Text=Text, Button=Button, View=View, Explicit=Explicit}
```

```luau
--!strict
local ui = require("@perigee/pair")
local count, setCount = ui.signal(0)
local name = ui.signal("hello")
local selected, setSelected = ui.signal(nil :: string?)
setSelected("a")
setSelected(nil)
local v: string? = selected()
local label = ui.Text {text = name}
local add = ui.Button {label = function() return `Count {count()}` end, on_press = function() setCount(count()+1) end}
local mixed = ui.View {gap = 8, label, add}
local explicit = ui.Explicit {gap = 8, children = {label, add}}
return {mixed,explicit,v}
```

- `ui.Text { text = function() return true end }` failed, expected string. `ui.Button { label="tap", on_press=function() return "oops" end }` failed, expected (), got string. Substituting `onPress` for required `on_press` failed for the missing required field. Giving both `on_press` and misspelled `onPress` passed. A missing optional callback with a typo could silently pass. Luau documents [width subtyping of sealed tables](https://luau.org/types/tables/). Schema validation still needs the original keys before any constructor drops them.
- Pay special attention to passing reusable prop tables. A separate probe of `local p={label="ok",on_press=function() end,typo=true}` followed by `Button(p)` failed with mutable fields (`label` was narrower than Value<string>), then passed both tools with `{read label: Value<string>, read on_press: () -> ()}`. The latter accepted the unknown extra key in a direct literal too. `{read style: {gap: number}?, read [number]: Node}` also accepted a valid mixed table, a mixed table with an extra key and an inferred local with that extra key. [Read-only properties are covariant](https://rfcs.luau.org/property-readonly.html). Some mutable indexer shapes catch extra keys, so avoid universal claims.

### Inferences

- Use generated `read` types on inputs. Pass the getter down, expose writes only as named actions. Bind getter props and subscribe handlers according to schema metadata. Do not call a function to discover whether it is an event. Use numeric iteration over dense children and validate holes. Type-level read access does not freeze table contents.
- A two-return API introduces a Luau multiple-result footgun. Destructure signals at scope setup first. Avoid passing `signal(...)` as a trailing argument, where both results may escape. No need for a second reactive library or a custom grammar.

### Gaps

- I checked the straightforward typed overload, not every conceivable custom type-level encoding. Results can change between solvers and releases. No VM runtime, widget, or signal implementation was tested. No claim of static purity or detection of every prop typo.

## What module, editor, and CI workflow can Perigee use?

### Takeaway

Generate normal typed modules with exported types and statically resolved imports. Test CLI, editor and sandbox resolution against one fixture. Keep globals and declaration loading optional. Pin exact versions, solver and diagnostics settings.

### Cited Findings

- Project-root `.luaurc` tested with the above files was `{"languageMode":"strict","aliases":{"perigee":"./generated"}}`. A CLI smoke test of `require("@perigee/pair")` printing `type(ui.Text)` printed `function`. The analyzer and LSP resolved the module. Luau needs [statically resolvable imports](https://luau.org/types/considerations/), see also [aliases](https://rfcs.luau.org/require-by-string-aliases.html). A host using mlua still needs an allowlisted module resolver matching these identities, isolated by context. The editor's aliases never grant packaged code filesystem access.
- I put a normal typed module in `generated/defs.d.luau`. `require("@perigee/defs")` gave `Unknown require: unsupported path` under 0.751. Explicit `require("@perigee/defs.d")` resolved the ordinary module. Direct analysis of `declare widget: string` in a .d.luau file raised syntax errors. The [0.751 CLI](https://github.com/luau-lang/luau/blob/0.751/CLI/src/Analyze.cpp) has no --definitions switch. [LSP 1.71.0](https://github.com/JohnnyMorganz/luau-lsp/releases/tag/1.71.0) offers `analyze --definitions` for global definitions in its help. The planned `perigee.d.luau` cannot be assumed to automatically feed standalone CLI analysis.
- I drove [Luau LSP](https://github.com/JohnnyMorganz/luau-lsp) through JSON-RPC over stdin with `luau-lsp lsp --settings settings.json` and `{"platform":{"type":"standard"},"sourcemap":{"enabled":false}}`. After initialize/initialized, didOpen of a strict buffer requiring the above typed module, textDocument/completion after `ui.` returned View, Text, Explicit, signal and Button. Inside `ui.Button {  }` it included both label and on_press among generic symbols. After specifying label it included on_press and omitted label. The mixed child View completion offered gap. This verifies completion via the server with fake data, not IDE ranking or a custom extension. [VS Code keys](https://github.com/JohnnyMorganz/luau-lsp/blob/1.71.0/editors/code/package.json) are `luau-lsp.platform.type` set to `standard` and `luau-lsp.sourcemap.enabled` set to false.
- **CI trap**. On probe A, `luau-analyze --formatter=plain` printed a type error but exited 0. Default and `--formatter=gnu` exited 1. Confirmed in [Analyze.cpp lines 607–610](https://github.com/luau-lang/luau/blob/0.751/CLI/src/Analyze.cpp#L607-L610). Optional [StyLua](https://github.com/JohnnyMorganz/StyLua#--check-checking-files-for-formatting) supports check-only formatting. It is a separate tool to approve, not a prerequisite.
- For source errors [mlua chunk API](https://github.com/mlua-rs/mlua/blob/main/src/chunk.rs) supports `set_name` with @file-path and compiler debug level 1 for lines and names, 2 for locals and upvalues. [Luau debug.info](https://luau.org/library/#debug-library) gets source, line and name. Avoid parsing human trace text.

### Inferences

- Make the generated .luau module the real typed adapter when practical. If only analyzer stubs can be used for native functions, never ship the stubs, supply matching packaged implementations under the identical module IDs and verify exports, schema fingerprint and diagnostics from desktop through headless tests. Never introduce global `any` shims. Generate a typed per-platform facade or workspace where target files differ. Run generation drift checks before `luau-analyze --mode=strict --solver=new` on all intended modules and pack sources, reject weaker per-file pragmas in first-party files if strictness is contractual, then run headless checks. Keep valid and invalid probes in CI. Avoid adding optional tools without approval.
- For runtime failures use pack-relative chunk names, debug level 1, binding creation location plus failing access or handler location, component/prop name and expected type. Link diagnostics to the developer source location, omit sensitive values and local machine paths. Avoid giving packs unrestricted debug privileges.

### Gaps

- Embedded resolution and sandbox, Android stack traces, real generated plugin SDKs, debugger integrations, platform-specific imports and editor navigation across generated packages were not tested. CLI and LSP releases can bundle different solvers. Retest on each pinned upgrade.

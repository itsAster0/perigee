# Cross-platform styling APIs and design tokens

## Which styling API best fits Perigee?

### Takeaway

Recommend ordinary typed Luau style records with symbolic semantic role references, a small number of app-owned recipe functions for variants and a lazy override scope. Keep native control internals and transient state with the renderer. The screen should express intent once, with identical code in dark mode or a different brand.

### Cited Findings

- Perigee’s [design](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side) uses run-once setup, typed Luau modules, lazy render functions and explicit getter bindings. Existing [component definitions](../../../superpowers/specs/2026-12-18-perigee-design.md#native-components-v0-set) call a View's formatting table `style` but also call a Button's native visual variant `style`. The [layout](../../../superpowers/specs/2026-12-18-perigee-design.md#layout-and-measurement) uses Taffy, snapped physical pixels and shared platform text measurements. This is a plan, with no running engine.
- [React Native style](https://reactnative.dev/docs/style) supports ordinary objects and later entries overriding earlier entries in arrays. [StyleSheet.create](https://reactnative.dev/docs/stylesheet) is documented as an identity function with typing benefits. Composition can return an existing value when the other is absent. [Text inheritance](https://reactnative.dev/docs/text) is limited to text subtrees. Useful for predictable local composition. No evidence that copying StyleSheet.create gives precompiled native performance.
- [Shopify Restyle](https://shopify.github.io/restyle/fundamentals/defining-your-theme/) maps a palette to named roles and type-checks allowed keys. Its [variant defaults](https://shopify.github.io/restyle/fundamentals/variants/) can come from the variant creator, theme defaults and the requested variant, applied in this order. Good precedent for discoverability and for explaining exactly where overrides come from. Multiple defaults increase debugging work.
- Flutter’s [Theme.of](https://api.flutter.dev/flutter/material/Theme/of.html) resolves in the local build context, and [ThemeExtension](https://api.flutter.dev/flutter/material/ThemeExtension-class.html) adds typed fields to a theme, including interpolation for transitions. [WidgetStateProperty](https://api.flutter.dev/flutter/widgets/WidgetStateProperty-class.html) resolves against a set of simultaneous states such as focus and press. Context-aware defaults and extension fields translate well. Evaluating scripted transitions per frame conflicts with [Perigee's interaction model](../../../superpowers/specs/2026-12-18-perigee-design.md#interaction-ownership).
- [CSS custom properties](https://developer.mozilla.org/en-US/docs/Web/CSS/Guides/Cascading_variables/Using_custom_properties) demonstrate scoped inheritance. Registered properties can have types, defaults and inheritance settings. A predictable subset works without exposing a selector language, specificity and arbitrary cascading through native controls.
- Utility styles make constraints concise but [Tailwind scans source as text](https://tailwindcss.com/docs/detecting-classes-in-source-files), so concatenated classes can escape detection. [Conflicts depend on generated stylesheet order](https://tailwindcss.com/docs/styling-with-utility-classes), which can differ from the order in a call site. A runtime class parser could avoid scanning but would add a second grammar to Luau. Neither approach is needed for typed constants and recipes.

### Inferences

- **One field, one meaning.** Reserve `style` for common box attributes. Rename Button’s presentation prop to `variant` (e.g. filled or tonal) while the API is still open. Keep text roles and control intents as typed props. A custom Card is ordinary Luau over View and Text, outside the engine. App recipes can expose fewer options than the underlying primitives.
- **Two separate decisions.** First, choose each property’s symbolic value, from low to high priority: component default, app recipe base, selected variant, explicit instance field. Use a shallow merge of validated, component-specific style records. Validate inputs before merging, canonicalize shorthand into logical edges per layer, reject conflicting aliases within a layer. Replace composite fields atomically. No iteration order dependency. For a first release a simple app function choosing one complete style record per variant is sufficient.
- Second, resolve symbolic references from the nearest scope outward to app theme then host defaults. Inherit token bindings only. A child's box, opacity and margin do not inherit from its parent. For matching foreground and fill define a pair of roles overridden together. The pair alone cannot guarantee contrast. Preserve high-contrast versions and validate against actual surfaces. Explicit app colors for custom content should go through the same validation. Native controls still own focus indicators, press, disabled appearance, minimum targets, scaling and accessibility. Defer per-state author overrides.
- **Reset example.** A base padding of 12, compact variant 8, and local 0 yields 0. Removing that local key by replacing the whole override table yields 8. Removing the variant yields 12. Only when all layers omit the field does the renderer need the schema default (the existing [Reset op](../../../superpowers/specs/2026-12-18-perigee-design.md#engine--native-protocol)). Preserve 0 and false. A missing field cannot simultaneously mean “inherit” and “force the default”. Avoid piecemeal mutation and sentinels in v0. In an incremental implementation diff the effective result, including removed fields.
- **Updates.** A token is a stable typed descriptor, never a snapshot of its resolved colour at module import. A lazy scope establishes ownership before children run. Replacing its token map changes its consumers, never re-invokes builders just to change a colour. Ensure children created later by For and Show, already existing rows and screen overlays keep the intended scope. Restore the parent scope on setup errors. Test an override isolated to one branch and a sibling using the same reusable style table. Compare paint-only vs layout-affecting changes. Measure invalidation before adding caches. Avoid a script callback per frame.
- **Plugins.** Keep semantic defaults small (surface/content, accent/on-accent, critical/on-critical, text roles and spacing). Apps define their own domain roles in typed app modules. Plugins accept role references or use defaults declared in their public schema. Publish generated, namespaced extension modules if third parties need new roles, with key kind, fallback role and invalidation category. Reject duplicate names, type mismatches, missing required values and fallback cycles before publication. Do not grow a central enum for every app, or let one plugin register an implicit global override. A first test should add and theme an independent chip with the same public API, without editing Perigee.

### Gaps

- Whether to expose a general style composer, theme override provider or custom plugin role registry at M1 depends on actual use. Recommend starting with role references, plain records and native defaults, testing one local override on Cards and promoting new abstractions only when repeated usage is proven. No performance ranking follows from these references.

## Will the desired syntax type-check?

### Takeaway

Strict Luau supports a typed sample of the proposed API, including role pairs, reusing a style and a lazy nested theme. Even the strict analyzers let a misspelled key pass, so validate every style key against its schema before applying it.

### Cited Findings

- [Luau table types](https://luau.org/types/tables/) allow extra properties through width subtyping. [Luau table.freeze and clone](https://luau.org/library/) are shallow. This complements [the earlier type experiments](../../reports/Luau%20developer%20experience%20for%20Perigee.md#two-small-tool-probes-change-the-public-contract).
- New reproducible static probe. Reused the previous local [Luau 0.751](https://github.com/luau-lang/luau/releases/tag/0.751) and [Luau LSP 1.71.0](https://github.com/JohnnyMorganz/luau-lsp/releases/tag/1.71.0) tools. A temporary style.luau file was checked with `luau-analyze --mode=strict style.luau` and `luau-lsp analyze --platform=standard style.luau`. Each tool exited 0 for the following code, 1 with `padding = ui.accent.fill` instead of `padding = ui.md`, 1 with role `"titlee"` instead of `"title"`, and **0** with `paddding` replacing `padding` while background remained present. LSP warned that the client provided no definitions file. These are static checks only. The empty casts stand in for generated declarations and cannot execute.

```luau
--!strict
type Color = { read kind: "color", read id: string }
type Space = { read kind: "space", read id: string }
type Pair = { read fill: Color, read ink: Color }
type Node = { read kind: "node" }
type Style = { read padding: Space | number | nil, read background: Color? }
type ViewProps = { read style: Style, [number]: Node }
type TextProps = { read text: () -> string, read color: Color, read role: "body" | "title" }
type ScopeProps = { read override: { read accent: Pair }, read render: () -> Node }
local ui = {} :: {
    read View: (ViewProps) -> Node, read Text: (TextProps) -> Node,
    read Theme: (ScopeProps) -> Node, read accent: Pair, read md: Space
}
local brand = {} :: { read campus: Pair }
type CardProps = { read title: () -> string }
local cardStyle: Style = { padding = ui.md, background = ui.accent.fill }
local function Card(p: CardProps)
    return ui.View {
        style = cardStyle,
        ui.Text { role = "title", text = p.title, color = ui.accent.ink },
    }
end
return ui.Theme {
    override = { accent = brand.campus },
    render = function()
        return Card { title = function() return "Mathematics" end }
    end,
}
```

### Inferences

- In a real package use `local ui = require("@perigee/std")` and `local brand = require("@app/theme")`. The imported brand would carry a pair of *references* resolved per environment. Inside an existing screen, the final Theme call can be one positional child next to an unbranded card. The same `cardStyle` then resolves in two scopes. Naming like `ui.colors.accent` or `ui.space.md` is illustrative. The probe uses short fields for reproducibility.
- Statically typed descriptors distinguish kinds. They are structural, so callers can forge them. Check actual identity, availability and expected kind at the data boundary in Rust. Generated constants and input records should be immutable and scoped. Freeze nested owned constants individually or copy validated values before retaining them. Do not freeze an app's mutable input table as a side effect.
- A selected variant should change through an explicit getter on the target style or prop. Constructing a table once by calling a signal in setup freezes the choice. Expose a debug trace such as “background from card recipe → accent.fill → campus provider → effective colour” for author errors.

### Gaps

- The tool checks do not prove real generated module completion, runtime binding, appearance or accessibility. Check imports and retained-scope behavior separately in the actual sample. Test that fallback colours stay paired and cross-scope moves invalidate cached resolutions.

## What should DTCG supply?

### Takeaway

Use the stable Design Tokens Community Group (DTCG) format for an optional build-time exchange adapter once a real consumer needs it. Keep the runtime focused on validated typed role references and compact app-selected values.

### Cited Findings

- The [DTCG FAQ](https://www.designtokens.org/faq/) identifies 2025.10 as its first stable version and explicitly says it is outside the W3C Standards Track. Exchange format and a team's naming or organizational strategy are separate decisions.
- The [2025.10 Format module](https://www.designtokens.org/tr/2025.10/format/) defines typed values, groups, group inheritance via `$extends`, references including JSON Pointer, and vendor-specific `$extensions`. References and inheritance require cycle detection. Dimensions (`8.2) use px or rem, with px understood as an idealized pixel equivalent to Android dp or iOS pt. It gives 16sp as Android’s 1rem equivalent and warns conversion can be lossy elsewhere.
- The [2025.10 Color module](https://www.designtokens.org/tr/2025.10/color/) describes color spaces and component arrays with optional alpha. Preserve colour space or make gamut conversion explicit.
- The [2025.10 Resolver module](https://www.designtokens.org/tr/2025.10/resolver/) defines sets and modifiers (with contexts, for example theme and density) ordered by `resolutionOrder`. Validate selections, merge in order with later occurrences winning, then resolve aliases. See §6, especially the aliases step. Aliases require compatible types and no cycles. This is distinct from widget-state precedence or layout.

### Inferences

- Example: base accent aliases blue, dark context overrides blue. The final dark accent must follow the dark blue. Resolving aliases before merging would accidentally bake in the light value. Validate each supported selection including alias cycles introduced only in dark mode. Report source, context and full chain. Check duplicate normalized identifiers and unresolved names. Limit contexts to the combinations the app actually ships.
- If import becomes worthwhile, an external build plugin should read pinned local sources, validate the supported subset, resolve contexts and aliases, convert logical units once, and emit ordinary typed Luau exports plus validated role tables or native bindings. Explicitly flag unsupported features, colour profiles or rem conversions. Native dynamic colour and text roles must remain symbolic where the target controls their appearance. Do not equate a physical Taffy pixel with a DTCG px or blindly send a fixed font size into a scaled environment.
- DTCG vendor extensions are metadata. They do not grant registration or native access. Keep engine plugin descriptors and version checks authoritative. Do not parse DTCG files, follow external references or load design tools on the device. Defer export and round-trip support until real input files and a target tool exist.

### Gaps

- The exact interoperability subset and colour fallback policy depend on a real design-tool fixture. A hand-written subset should not claim full DTCG conformance.

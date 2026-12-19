# Let native themes style Perigee screens

**Give Luau authors typed style tables and a small set of names for design choices.** A card asks for an accent background and its matching text colour. Its app picks the palette, the native host resolves both colours together, and Rust supplies the card’s outer box. The same card can then follow a wallpaper change or take on a different brand inside one sheet without losing selection or rebuilding the screen. Fonts need a stronger guarantee because a font change can move every row below the card. Give measurement and drawing the same immutable typography inputs and make **a palette switch on 200 cards with zero new engine text measurements** the first test. Perigee is [still in planning](../../../AGENTS.md), so this is a recommendation, with a verified Luau type experiment and no device or performance results yet.

## One card can follow two themes

Think of `ui.accent.fill` as a reference to the current accent background. Its partner `ui.accent.ink` means text legible against that background. Neither captures a colour when the module loads. That distinction matters because [Perigee components run once](../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side). Resolving a hex value in setup would leave the first colour on screen unless the author wrote a reactive binding for every use.

Here is the **proposed public API**. The app supplies `brand.campus`, a validated pair with light, dark and accessible alternatives. The two cards share the same style table. Tapping the button changes the preview alone. Clearing the override makes the preview follow the parent again, including future changes.

```luau
--!strict
local ui = require("@perigee/std")
local brand = require("@app/theme")

local cardStyle: ui.ViewStyle = {
    padding = ui.md,
    background = ui.accent.fill,
}

local function Card(p: { read title: () -> string })
    return ui.View {
        style = cardStyle,
        ui.Text { role = "title", text = p.title, color = ui.accent.ink },
    }
end

local function Preview()
    local useCampus, setCampus = ui.signal(false)
    local function title() return "Mathematics" end

    return ui.View {
        style = { gap = 12 },
        Card { title = title },
        ui.Theme {
            override = function()
                return if useCampus() then { accent = brand.campus } else {}
            end,
            render = function() return Card { title = title } end,
        },
        ui.Button {
            label = function()
                return if useCampus() then "Use parent theme" else "Preview campus"
            end,
            on_press = function() setCampus(not useCampus()) end,
        },
    }
end

return Preview
```

`Theme` establishes a scope before calling `render`. It adds no layout box. The override accepts a static table or a getter. Changes replace the local map and keep its children alive. A clear updates inheritance even if the parent and override currently resolve to identical colours. Later children from `Show` and `For` must see the same scope. Keep the scope on the retained tree, restore the parent after a setup error, rebind moved or recycled nodes and carry the logical scope into a sheet hosted elsewhere. These semantics follow the nearest-provider model in [Compose](https://developer.android.com/develop/ui/compose/compositionlocal) and [SwiftUI](https://developer.apple.com/documentation/swiftui/environment-values).

**Start small.** Offer surface, accent and critical fill/ink pairs, body and title type roles, and a short spacing scale. Keep logical numeric lengths available. Use `style` for box properties and `variant` for a native control’s presentation, for example `Button { variant = "filled", ... }`. The [planned Button descriptor](../../superpowers/plans/2026-12-18-m1-cards.md#task-6-perigee-types-descriptors-and-the-generator) now reserves `variant` for that choice. Keep destructive intent separate from appearance. Let native controls choose their own label colours by default. Providing a card background should never silently recolour every nested control.

## Style precedence and theme lookup answer different questions

The first question is **which field wins**. For a reusable component, apply the component default, the app’s base style, its selected variant and finally an explicit instance value. A simple app function can choose a complete record for each variant. Where layers are needed, validate each before a shallow merge. Expand shorthand into logical edges within each layer and reject conflicting aliases in the same layer. Replace composite values as a unit. Never let table iteration order determine the result.

A card with padding 12, a compact variant of 8 and a local override of 0 has **zero padding**. Replace the local record with an empty one and it returns to 8. Drop compact and it returns to 12. If every layer omits the field, clear the previously applied prop using the [protocol’s reset semantics](../../superpowers/specs/2026-12-18-perigee-design.md#engine--native-protocol). Treat `false` and `0` as deliberate values. Copy validated inputs or freeze owned constants recursively. Luau’s [table operations](https://luau.org/library/#table-library) are shallow, and freezing a caller’s table has surprising side effects.

The second question is **what a reference means here**. Look up the winning field’s role in the nearest scope, then its ancestors, the app theme and the host defaults. Only role bindings inherit. A parent’s padding or margin does not become a child’s padding or margin. A debug inspector should explain, for example, “background from Card base → accent.fill → campus preview → dark palette”.

| Approach | What Perigee should borrow | Cost or limit |
|---|---|---|
| [React Native styles](https://reactnative.dev/docs/style) and [StyleSheet](https://reactnative.dev/docs/stylesheet) | Reusable typed objects and predictable later overrides | `create` is documented as an identity function. A wrapper alone offers no evidence of faster rendering. |
| [Shopify Restyle](https://shopify.github.io/restyle/fundamentals/defining-your-theme/) and [variants](https://shopify.github.io/restyle/fundamentals/variants/) | Typed names and reusable component variants | Several sources of defaults make the winning value harder to trace. Keep recipe logic in app functions. |
| [Flutter ThemeExtension](https://api.flutter.dev/flutter/material/ThemeExtension-class.html) and [WidgetStateProperty](https://api.flutter.dev/flutter/widgets/WidgetStateProperty-class.html) | Typed extensions and awareness of combined states such as focused and pressed | Put state resolution in native controls so interaction continues during a stalled Luau turn. |
| [CSS custom properties](https://developer.mozilla.org/en-US/docs/Web/CSS/Guides/Cascading_variables/Using_custom_properties) | Scoped replacement and fallback | A full cascade adds selector matching, specificity and additional invalidation rules across host boundaries. |
| [Tailwind utilities](https://tailwindcss.com/docs/detecting-classes-in-source-files) | A concise common scale | Source scanning misses dynamically assembled names. A runtime class parser adds a second grammar. Ordinary typed constants already cover the scale. |

**Strict Luau catches a wrong kind of value but can miss a typo.** In a static probe, [Luau 0.751](https://github.com/luau-lang/luau/releases/tag/0.751) and [Luau LSP 1.71.0](https://github.com/JohnnyMorganz/luau-lsp/releases/tag/1.71.0) both accepted a shared style, a paired accent and a lazy scope with a static override. Both rejected `padding = ui.accent.fill` and `role = "titlee"`. Both accepted `paddding = ui.md` when the valid background remained. Luau allows [extra table fields](https://luau.org/types/tables/). Check keys at the first constructor or composition boundary, before a merge can hide an error. Rust must check the referenced role’s identity, availability and kind as well.

<details>
<summary>Reproduce the static check with the exact stub</summary>

Save as `style.luau` and run `luau-analyze --mode=strict style.luau` and `luau-lsp analyze --platform=standard style.luau`. Each returned 0 for this file, 1 for each wrong type or role tested separately, and 0 for the spelling mistake above. The language server warned that no definitions file was supplied. The empty casts stand in for generated declarations. This does not exercise rendering, real imports or the reactive override in the preview.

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

</details>

## Colours can stay native while geometry stays predictable

Resolving everything to literal values in Luau or Rust simplifies snapshots, but a host palette swap could require a changed property for every coloured node. Resolving everything inside Compose or SwiftUI leaves Taffy unaware when a new font, padding or button inset changes the size of a control. **Split by what can change the box.** The extra cost is keeping one consistent snapshot of the inputs shared by measurement and rendering.

| Input | Where to resolve it | What changes |
|---|---|---|
| Surface, text colour, decorative border drawn inside a box | Renderer uses the local palette and symbolic props | Repaint consumers. Retain text measurements for an isolated colour change. |
| Padding, gap, margin, reserved border width | Rust resolves logical dimensions before Taffy, applying density once | Recompute affected layout and dependent positions. |
| Text role, family, loaded font, scale, weight, line spacing | Platform supplies one immutable recipe for engine text queries and native drawing | Remeasure affected text and invalidate dependent layout and row heights. |
| Button variant, icon size and interaction area | Platform supplies calibrated metrics to Rust. Native draws within the agreed box. | Update geometry when insets or minimum size change. Native handles press, focus, disabled feedback and motion. |

The [revised design](../../superpowers/specs/2026-12-18-perigee-design.md#layout-and-measurement) separates update ordering from layout invalidation. **Use `env_rev` to order updates, then key measurement by actual inputs.** A new palette can keep the same metrics. Conversely, two siblings in one revision can resolve the same text role to different fonts. Keep the resolved font identity and load generation, weight, scale mapping, density, shaping, locale, direction, line and truncation settings, metric spans, query mode, constraints and exact snapped width in the measurement key. Exclude pure paint. Compose specifically distinguishes colour from layout inputs and warns that a one-pixel change can alter wrapping ([TextMeasurer](https://developer.android.com/reference/kotlin/androidx/compose/ui/text/TextMeasurer)).

When metrics change, dirty affected nodes and their [Taffy ancestors](https://docs.rs/taffy/latest/taffy/tree/struct.TaffyTree.html#method.mark_dirty), update control metrics and discard stale island measurements. Add the effective metric identity to [virtual row height keys](../../superpowers/specs/2026-12-18-perigee-design.md#lists) or evict affected entries, including offscreen estimates. Preserve the scroll anchor. Assume an unfamiliar plugin property affects layout until its descriptor establishes otherwise.

**Try the existing batch envelope first.** Stage the host palette and metric snapshot by surface, mount, attachment and environment revision. Send symbolic role IDs through the component codecs. Keep Luau overrides in recoverable node data or a snapshot-owned scope table. A revision alone cannot reconstruct them. On a host-only colour change, try one acknowledged batch with zero node operations to publish the pending palette. For a combined change, validate and publish the matching palette, metrics and rectangles together. Hold the previous frame only while valid, otherwise use the existing native fallback. Bound pending snapshots, reject retired attachments and restore overrides from a fresh snapshot on reattachment. This use of the [planned protocol](../../superpowers/specs/2026-12-18-perigee-design.md#engine--native-protocol) needs a stall test. Waiting for an engine turn can delay a palette swap, so measure that latency before introducing an independent paint channel.

This can keep bridge work constant for a host palette switch. Native drawing may still scale with visible consumers. Compose tracks readers of `compositionLocalOf`, while a changed `staticCompositionLocalOf` can recompose the whole provided subtree. Measure actual work before adding a separate signal or reverse index per token ([Compose locals](https://developer.android.com/develop/ui/compose/compositionlocal), [rendering phases](https://developer.android.com/develop/ui/compose/phases)).

## Native defaults protect interaction and accessibility

An embedded surface should inherit its host. A standalone Android app can choose [Material 3 dynamic colour](https://developer.android.com/develop/ui/compose/designsystems/material3) on Android 12 and later, with tested light and dark palettes for earlier releases and opt-out. On iOS, resolve [SwiftUI colours](https://developer.apple.com/documentation/swiftui/color) against the current scene. The same design intent can have different implementations.

| Intent | Android default | iOS default |
|---|---|---|
| Readable canvas | `surface` and `onSurface`, contextual content colour | System background and contextual primary foreground |
| Body text | Material `bodyMedium` | SwiftUI `.body` with Dynamic Type |
| Prominent action | Filled button with native enabled and disabled colours | Native prominent button using the current tint |
| Destructive action | Explicit label and tested error treatment | Explicit label and destructive button role |
| Feedback and materials | Native ripple, shape and focus behaviour | Standard interaction and appropriate navigation or control materials on iOS 26, ordinary native controls on iOS 17 |

SwiftUI’s primary foreground and Material’s primary action colour serve different purposes. Keep state-specific choices local to [Material controls](https://developer.android.com/reference/kotlin/androidx/compose/material3/ButtonDefaults) and [SwiftUI buttons](https://developer.apple.com/documentation/swiftui/button). Reserve adequate interaction space in the Taffy recipe, targeting [48 dp on Android](https://developer.android.com/develop/ui/compose/accessibility/api-defaults) and [44 pt on iOS](https://developer.apple.com/design/human-interface-guidelines/buttons) for buttons. A smaller visible icon can sit inside that area. Check adjacent hits and focus bounds. Leave [Liquid Glass](https://developer.apple.com/design/human-interface-guidelines/materials) to suitable controls and navigation. A content card should remain legible on a stable surface.

**A scalar `font_scale` cannot compute every size.** Android 14 [scales fonts nonlinearly](https://developer.android.com/about/versions/14/features#non-linear-font-scaling) up to 200%. SwiftUI [scales custom fonts relative to a text style](https://developer.apple.com/documentation/swiftui/applying-custom-fonts-to-text). Include effective weight and font loading in the shared recipe. The engine thread must never read a live view for these values. Extend [Android environment collection](../../superpowers/plans/2026-12-18-m1-cards.md#task-14-androidperigee-compose) to observe theme, contrast and motion changes. Respect [Android contrast settings](https://developer.android.com/reference/android/app/UiModeManager#getContrast()) and iOS preferences for [greater contrast](https://developer.apple.com/documentation/swiftui/environmentvalues/colorschemecontrast), [reduced transparency](https://developer.apple.com/documentation/swiftui/environmentvalues/accessibilityreducetransparency), [reduced motion](https://developer.apple.com/documentation/swiftui/environmentvalues/accessibilityreducemotion) and [non-colour cues](https://developer.apple.com/documentation/swiftui/environmentvalues/accessibilitydifferentiatewithoutcolor). If adding a symbol changes size, it enters the metrics path.

For custom palettes, validate paired colours together in light, dark and higher-contrast appearances. Use **4.5:1 for ordinary text, 3:1 for qualifying large text and 3:1 for necessary visual information identifying controls or states** as engineering targets drawn from [WCAG text contrast](https://www.w3.org/TR/WCAG22/#contrast-minimum) and [non-text contrast](https://www.w3.org/TR/WCAG22/#non-text-contrast), subject to their exceptions. These web criteria alone cannot certify a native app. Check effective colours after opacity, overlays and compositing. On a variable backdrop, use an opaque verified fallback if readability cannot be established. Supplement a warning hue with a label or symbol.

## Let Cards and one outside plugin decide the scope

The reference app’s `design/src/app/ui/Theme.kt` lines 114–165 already choose among a custom seed, theme palette, eligible wallpaper and fallback, then apply compatible script adjustments. Its `design/src/app/ui/system/ThemePack.kt` lines 20–124 allow replaceable surfaces and controls. These are useful fixtures for [Perigee’s public plugin model](../../ARCHITECTURE.md#2-native-components). Keep palette selection, preference storage and special renderers in the app. Record explicit user overrides even when they happen to equal today’s default.

Imagine switching to wallpaper colours while retaining a chosen serif font. The app publishes the latest valid palette, and an attendance warning keeps its text and selection. The next font edit remeasures it. Stale asynchronous palette results must lose to newer choices. Slider previews can coalesce while save actions remain ordered. The app defines the attendance meaning, just as the reference app’s `scripts/shared/attendance.luau` lines 86–92 already do.

| Milestone | Proposed evidence before expanding the API |
|---|---|
| [M0 text experiments](../../superpowers/plans/2026-12-18-m1-cards.md#task-1-spike-compose-text-measurement-off-the-main-thread) | Change palette, then font, at the same width. Check measured versus drawn line ends, baselines and overflow at wrap width ±1 pixel, maximum scaling, RTL and after a delayed font load. Calibrate real button insets. |
| [M1 Cards](../../superpowers/plans/2026-12-18-m1-cards.md#task-16-gates-parity-stalls-accessibility-baseline) | Pause unrelated updates. Compare literal and symbolic colours on 200 cards. For a host-only palette swap with no explicit script readers, target **zero setup reruns, per-node colour writes, engine text queries, layout passes and placement operations**. Record bridge bytes, native remeasurement, recomposition, allocations and time to visible change. |
| M1 correctness | Force a font to wrap a card, move its sibling and preserve selection and focus. Toggle a local override, clear it, then update the parent. Race rapid changes with stalls, rotation and lost batches. Reject mixed foreground and background frames. Test Android 28 fallback, 31+ dynamic colour and 34+ contrast where profiles exist. |
| [M1.5 external chip](../../superpowers/plans/2026-12-18-m1-cards.md#task-17-independently-generated-native-component) | Resolve a role through the public SDK, measure padding and reset after reuse without engine edits. Test a missing optional role with a documented standard fallback. |
| [M2–M4](../../superpowers/specs/2026-12-18-perigee-design.md#milestones-and-exit-gates) | Preserve a virtual list anchor, active editor and scoped sheet. Exercise app presets and typography overrides. Repeat on iOS 17 and 26 simulators where available, checking each scene independently, including VoiceOver focus. |

Headless tests can prove role identity, resets, cache invalidation and emitted operations. Verify composited contrast, native feedback, TalkBack and text parity on the emulator or simulator. Treat unavailable profiles as missing evidence.

**Defer a general token registry and interchange tooling.** First try typed app modules that compose existing roles. If independent plugins need new roles, generate namespaced keys with a kind, fallback and effect on layout. Reject duplicate IDs, type mismatches, missing required references and cycles before publishing a candidate theme. Keep the previous valid theme on failure.

If a design tool becomes a real input, use a build plugin for the [Design Tokens Community Group 2025.10 format](https://www.designtokens.org/tr/2025.10/format/). It is a [stable community specification](https://www.designtokens.org/faq/). Apply selected contexts in [resolver order](https://www.designtokens.org/tr/2025.10/resolver/) before resolving aliases, so a dark replacement for blue also changes an accent that references blue. Validate every shipped combination. Preserve [colour spaces](https://www.designtokens.org/tr/2025.10/color/) or report conversions. Convert logical dimensions once and flag ambiguous `rem` mappings. Keep platform typography and dynamic palette roles symbolic. This work can remain entirely outside the device runtime.

## Conclusion

The first design review should put two identical cards side by side, change one brand, remove the override and then enlarge the system text. If the cards follow the right colours, wrap correctly and retain focus, the API has earned its first abstraction. If the outside chip also passes without a private hook, Perigee can support a new visual identity by adding a package instead of growing a catalogue of branded components.

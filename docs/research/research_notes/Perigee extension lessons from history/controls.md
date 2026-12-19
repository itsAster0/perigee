# Control and design system portability

## Where did portability break?

### Takeaway

Make the semantic control the application contract. The history of SWT and Qt shows why toolkit authors keep implementation details private. The Compose migrations show that even staying inside one renderer can require updating type, layout and interaction adapters.

### Cited Findings

- On 22 March 2001 SWT's designers described implementing the same Text.setSelection method separately for each platform. Requiring a second cross-platform nativeSetSelection API underneath would duplicate the compatibility work. They deliberately allowed different private implementations behind the same Java entry point. [SWT design account](https://www.eclipse.org/articles/Article-SWT-Design-1/SWT-Design-1.html)
- On 17 November 2020 a Qt maintainer described how Qt Quick Controls 1 mixed control logic, styling, bindings, object creation and JavaScript in heavy delegates and depended on Widgets. Poor embedded performance drove a redesign. Controls 2 moved interaction logic to C++ and kept visual delegates thin. The same author acknowledged sacrificing native desktop styling. Qt 6.0 was to restore Windows and macOS appearances, with Switch and RangeSlider initially using Fusion fallbacks. The team kept QStyle private to avoid maintaining another styling API. This is a maintainer retrospective, not comparative performance evidence for Rust or Luau. [Qt desktop styling retrospective](https://www.qt.io/blog/desktop-styling-with-qt-quick-controls)
- Qt still discourages overriding parts of Windows and macOS styles. Subparts can depend on each other, and a shared ToolTip cannot use the usual one-off customization path. Qt instead recommends a cross-platform base for extensive control changes. [Qt customization reference](https://doc.qt.io/qt-6/qtquickcontrols-customize.html)
- Android recommends a phased M2 to M3 migration with both libraries temporarily present. An app might depend on an unavailable control. Typography loses the single defaultFontFamily parameter and requires configuring individual styles. This is a migration within one renderer. [Google migration guide](https://developer.android.com/develop/ui/compose/designsystems/material2-material3)
- On 14 May 2026 the independent Compose Unstyled project documented a breaking 2.0 redesign. It moved controls into separate modules, removed styling parameters and default layouts and urged developers to wrap the primitives in their own components. This is one library author's experience, independent of Google's Compose APIs. [Compose Unstyled 2.0](https://composables.com/blog/compose-unstyled-2.0)

### Inferences

- Default to portable intent, for example a primary action with a label, enabled state, activation and role. Keep filled and tonal as supported presentation requests. Require an explicit fallback for glass on unsupported backends. Avoid making elevation models, QStyle, GPUI element structure or Material theme classes part of the wire format.
- Offer three costs of customization. Replace tokens, replace a complete control and its measurement recipe within a toolkit, or implement a renderer. Keep detailed subpart composition in renderer-specific libraries. A custom appearance should reuse interaction primitives instead of rebuilding focus and accessibility from raw taps. A specialized control with different behavior deserves a qualified component identity.
- Let a host pick one provider per semantic control before mounting. Validate against required features and available measurements. For optional capabilities allow declared substitution only. Report the selected provider and fallback in the inspector. Avoid promising live toolkit hot swaps, identical pixels or every combination of style and renderer. Permit a gradual migration control by control.

### Gaps

- None of the sources establishes a universal performance penalty for scripting, a fixed cost for supporting another renderer, or automatic portability of native controls. No Perigee integration was measured.

## What should Perigee prove?

### Takeaway

Require behavioral compatibility and accurate measurement from each provider. Test toolkit-specific interactions alongside shared event traces.

### Cited Findings

- Compose separates UI, Foundation and Material. A Button brings richer semantics than a clickable box. The clickable modifier itself supplies focus, keyboard handling, hover and feedback beyond raw pointer handling. [Android layering](https://developer.android.com/develop/ui/compose/layering) and [gesture levels](https://developer.android.com/develop/ui/compose/touch-input/pointer-input/understand-gestures)
- GPUI's InputHandler has methods for UTF-16 selection, marked text, range replacement and bounds. Painting text alone cannot fulfill that interface. [GPUI input contract](https://docs.rs/gpui/latest/gpui/trait.InputHandler.html)
- Perigee already defines a Button with variant and text plus platform padding. The component descriptors cover lifecycle, accessibility, measurement and supported platforms. Desktop rendering is outside the present scope. [Perigee design](../../../superpowers/specs/2026-12-18-perigee-design.md) and [component contract](../../../ARCHITECTURE.md#2-native-components)

### Inferences

- First prove a Material 3 button and custom Compose Foundation button in the same pack with unchanged Luau, unchanged schemas and a new provider selected at build or mount time. Tie metrics to provider identity and effective font/padding, or invalidate those generations when the provider changes. Same platform alone does not identify a control provider.
- Replay one activation by touch, keyboard and accessibility action. Assert exactly one delivery per activation, no action when disabled or cancelled, correct focus traversal, role and name, and rejection of callbacks from recycled rows. Prove an intentionally broken lookalike without role or keyboard action fails conformance. Keep screenshots backend-specific.
- Force differing intrinsic padding, RTL, font scaling, delayed fonts and narrow widths. Check measured versus painted line endings and hit targets within each provider. Palette-only changes skip engine measurement. New metrics trigger appropriate layout.
- Later prove a separate GPUI adapter with the same semantic trace, then test Japanese composition, emoji selection, candidate-window positioning and rotation or attachment replacement where available. Keep live IME state local. Test capability rejection with a missing required editor. An optional visual variant can degrade, but a read-only label cannot silently stand in for an editor.
- Keep the portable app code and generated control vocabulary as the compatibility target. A new renderer owns input and native behavior. It need not reproduce another backend's private widget hierarchy. Validate on public interfaces outside the engine workspace before stabilizing a renderer API.

### Gaps

- GPUI editor parity, assistive technology, off-main text shaping and native interop still need real adapter tests. A control trace can pass while platform screen-reader behavior remains wrong.

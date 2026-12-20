# M4 Retained View & iOS Renderers Gate

Milestone 4 delivers two retained native renderers side by side against the same Protocol v3
Renderer SDK: `android/perigee-view` (zero Compose, zero Material) and `ios/PerigeeUIKit`
(UIKit + TextKit 2 + Liquid Glass on iOS 26+), along with Swift component codec codegen in
`perigee-cli`, transport-independent packages, and real Rust BoltFFI adapters tested on both
`emulator-5554` and the iOS simulator.

Run `mise run check`, `mise run check-android`, `mise run check-completions`, `mise run check-ios`,
`mise run cards-view-build`, and `xcodebuild test` across `ios/`, `ios/BoltFFI/`, and
`ios/BoltFFI-Tracker/`.

## Retained Android View renderer (`android/perigee-view`)

- Built `android/perigee-view` (`dev.perigee.view`) depending strictly on `//android/perigee-api`
  with zero Compose, zero Material, zero `androidx.*`, and zero BoltFFI dependencies
  (`allWarningsAsErrors: true`, `minSdk: 28`).
- `PerigeeCanvasGroup` places every retained `View` directly at its Taffy pixel rect
  (`child.layout(l, t, r, b)`) with single-pass RTL mirroring and skips redundant child
  measurements when dimensions match.
- `ViewTextPort` shares `BoringLayout` / `StaticLayout` instances with `PerigeeTextView.onDraw`
  through a bounded thread-safe LRU `ViewTextLayoutCache` so measured text layouts draw without
  re-measuring.
- `ViewTheme` + `applyPaletteOnly` re-tint views via `invalidate()` with zero `requestLayout()`
  calls.
- Implemented all 13 built-in controls (`ViewBuiltinsPlugin`, `design = "android-view"`) with
  TalkBack `AccessibilityDelegate` semantics and 48 dp touch targets, plus a custom Canvas-drawn
  pluggable `RetroViewPlugin` (`design = "retro"`, 52 dp button height) swappable live via
  `PerigeeViewHost.selectDesign` with atomic rollback on failure.
- Added zero-Compose Cards host `samples/cards/view-android` (`dev.perigee.cards.view`, plain
  `android.app.Activity`, depends only on `//android/perigee-boltffi` and `//android/perigee-view`).

### Release size comparison: Android View vs Compose (Cards, arm64-v8a R8)

| Metric | `perigee-view` (`cards-view-release.apk`) | `perigee-compose` (`cards.apk`) | Delta |
|---|---:|---:|---:|
| APK size | 4,486,613 bytes (4.28 MiB) | 6,716,631 bytes (6.41 MiB) | -33.2% |
| Estimated download (`apkanalyzer`) | 1,829,207 bytes (1.74 MiB) | 2,933,816 bytes (2.80 MiB) | -37.7% |
| `classes.dex` | 255,192 bytes (249.2 KiB) | 2,288,432 bytes (2.18 MiB) | -88.8% (9.0× smaller) |
| DEX method references | 2,047 | 15,056 | -86.4% |
| `androidx` / `compose` / `material` DEX refs | 0 | present | Removed |
| Native `.so` files | `libperigee_bridge.so` only | `libperigee_bridge.so` + `libandroidx.graphics.path.so` | -10,096 bytes |

## Swift codegen and iOS UIKit renderer (`ios/`)

- Added Swift component codec emission (`emit_swift` -> `generated/swift/Components.swift`) in
  `crates/perigee-cli`, regenerated `crates/perigee-builtins` and `tests/external-plugin`, and
  verified strict Swift 6 typechecking (`swiftc -typecheck -warnings-as-errors -swift-version 6`).
- Built `ios/Package.swift` (iOS 17+ / macOS 14+, zero external packages, zero BoltFFI):
  - `PerigeeAPI`: pure Swift Protocol v3 binary codec (including `measure_batch`, `HandleLease`,
    `handleKindHash`, and `handle_not_allowed` rejection), `ControllerLeaseRegistry`, and
    `NativeIntegrationHost` (iOS entitlements/usage descriptions, Android-only fallback, OS
    permission denial and mid-flight revocation).
  - `PerigeeUIKit`: retained `UIView` placement at exact Taffy frames, off-thread TextKit 2
    `TextKit2Port` with bounded `TextLayoutCache` draw reuse, zero-relayout palette switches,
    all 13 built-in controls backed by CLI-generated Swift codecs (`BuiltinsCodecs.swift`),
    Liquid Glass (`UIGlassEffect` / `UIGlassContainerEffect`) gated behind `if #available(iOS 26, *)`,
    VoiceOver semantics with 44 pt hit targets, `RetroUIKitPlugin` live `selectDesign`, and
    `UIKitNativeHost` forwarding `UIApplicationDelegate` / `UISceneDelegate` lifecycle and memory
    warnings.
- Built companion BoltFFI adapter packages `ios/BoltFFI` (Cards) and `ios/BoltFFI-Tracker`
  (Tracker) linking real `aarch64-apple-ios-sim` Rust XCFrameworks (`PerigeeBridge.xcframework`
  and `PerigeeTrackerBridge.xcframework`) while keeping `ios/Package.swift` free of BoltFFI.

## Verification

- `mise run check`: PASS (all Rust workspace crates, `arch.rs`, `cargo deny`, `perigee-cli` 61/61,
  `perigee generate --check`, `tests/external-plugin` 22/22, `samples/tracker/plugin` 6/6, strict
  `luau-analyze`).
- `mise run check-completions`: PASS (8/8).
- `mise run check-android`: PASS (all Kotlin modules including `perigee-view` 11/11 and
  `view-android` 5/5 with `allWarningsAsErrors: true`, zero warnings).
- Live Android emulator (`emulator-5554`, API 37, `dev.perigee.cards.view` R8 release, AOT `speed`):
  - 200 cards rendered with 100% text layout cache reuse (`draw_reuses=402`, `cache_hits=402`,
    `measure_calls=314`).
  - `android-view` audit: `headings=1 labeled=604 clickable=202 unlabeled=0 undersized=0 min_dp=48 pass=true`.
  - Live `selectDesign("retro")` on the same mount (`MountId(1, 1)`):
    `unlabeled=0 undersized=0 min_dp=52 draw_reuses=804 pass=true`.
  - Palette toggle: `palette_relayouts=0`.
- `mise run check-ios` (`swift test --package-path ios`, macOS, zero BoltFFI): PASS (13/13,
  all `messages.json` and `shared.json` vectors + `measure_batch` + `ControllerLeaseRegistry` +
  `NativeIntegrationHost`).
- iOS Simulator (`iPhone 18 Pro`, iOS 27.3, `xcodebuild test`):
  - `ios/` (`Perigee-Package`, zero BoltFFI): PASS (`PerigeeAPITests` 13/13 + `PerigeeUIKitTests`
    8/8: `sessions.json` replay, TextKit 2 24-string corpus parity + cached draw reuse + 0
    relayouts on palette switch, direct `UIView.frame`, live `selectDesign("retro")` + rollback,
    Liquid Glass active on iOS 27.3, VoiceOver >= 44 pt, `UIKitNativeHost`).
  - `ios/BoltFFI` (real Rust `Cards` + `PerigeeUIKit`): PASS (2/2 — 200 cards live, Add button
    round-trip, 0 palette relayouts, live `selectDesign("retro")`, VoiceOver audit).
  - `ios/BoltFFI-Tracker` (real Rust `Tracker` + `@tracker/repo` + `PerigeeUIKit`): PASS (1/1 —
    live mount, named grants, runtime revocation, live `selectDesign("retro")`).

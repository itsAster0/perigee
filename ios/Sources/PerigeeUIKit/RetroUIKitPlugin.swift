#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

/// Alternate custom-styled UIKit design (`design = "retro"`) compatible with every built-in component,
/// proving live `SurfaceHost.selectDesign(design: "retro")` on iOS.
public final class RetroUIKitPlugin: UIKitPerigeePlugin {
    public static let design: String = "retro"

    /// Distinct retro button proportions so live `selectDesign("retro")` yields fresh engine metrics
    /// while preserving Apple HIG >= 44pt minimum height and every required button variant key.
    public static let buttonMetrics: [String: ControlMetrics] = [
        "button.filled": ControlMetrics(inset: Edges(start: 20, top: 12, end: 20, bottom: 12), minWidth: 72, minHeight: 52),
        "button.tonal": ControlMetrics(inset: Edges(start: 20, top: 12, end: 20, bottom: 12), minWidth: 72, minHeight: 52),
        "button.outlined": ControlMetrics(inset: Edges(start: 20, top: 12, end: 20, bottom: 12), minWidth: 72, minHeight: 52),
        "button.plain": ControlMetrics(inset: Edges(start: 16, top: 12, end: 16, bottom: 12), minWidth: 56, minHeight: 52),
    ]

    public let id: String = "@perigee/retro-uikit"

    public init() {}

    public func register(registrar: UIKitPlatformRegistrar) {
        registrar.component(ViewUIKitBinding(id: "@perigee/retro-view", design: Self.design))
        registrar.component(TextUIKitBinding(id: "@perigee/retro-text", design: Self.design))
        registrar.component(ButtonUIKitBinding(
            id: "@perigee/retro-button",
            design: Self.design,
            retro: true,
            metrics: Self.buttonMetrics
        ))
        registrar.component(ScrollUIKitBinding(id: "@perigee/retro-scroll", design: Self.design))
        registrar.component(ImageUIKitBinding(id: "@perigee/retro-image", design: Self.design))
        registrar.component(SwitchUIKitBinding(id: "@perigee/retro-switch", design: Self.design))
        registrar.component(SliderUIKitBinding(id: "@perigee/retro-slider", design: Self.design))
        registrar.component(TextInputUIKitBinding(id: "@perigee/retro-text-input", design: Self.design))
        registrar.component(ListUIKitBinding(id: "@perigee/retro-list", design: Self.design))
        registrar.component(StackUIKitBinding(id: "@perigee/retro-stack", design: Self.design))
        registrar.component(ScreenUIKitBinding(id: "@perigee/retro-screen", design: Self.design, retro: true))
        registrar.component(TabsUIKitBinding(id: "@perigee/retro-tabs", design: Self.design))
        registrar.component(SheetUIKitBinding(id: "@perigee/retro-sheet", design: Self.design))
    }
}
#endif

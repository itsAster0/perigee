#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

/// Alternate custom-styled UIKit design (`design = "retro"`) compatible with every built-in component,
/// proving live `SurfaceHost.selectDesign(design: "retro")` on iOS.
public final class RetroUIKitPlugin: UIKitPerigeePlugin {
    public static let design: String = "retro"

    public let id: String = "@perigee/retro-uikit"

    public init() {}

    public func register(registrar: UIKitPlatformRegistrar) {
        registrar.component(ViewUIKitBinding(id: "@perigee/retro-view", design: Self.design))
        registrar.component(TextUIKitBinding(id: "@perigee/retro-text", design: Self.design))
        registrar.component(ButtonUIKitBinding(
            id: "@perigee/retro-button",
            design: Self.design,
            retro: true,
            metrics: ButtonUIKitBinding.defaultMetrics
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

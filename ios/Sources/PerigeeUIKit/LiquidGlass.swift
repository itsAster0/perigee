#if canImport(UIKit)
import UIKit

/// Visual style for Liquid Glass surfaces on iOS 26+ with clean iOS 17–25 material fallbacks.
public enum PerigeeGlassStyle: Equatable, Sendable {
    case regular
    case clear
}

/// Availability-gated Liquid Glass helper (`UIGlassEffect` / `UIGlassContainerEffect` on iOS 26+).
public enum PerigeeGlass {
    /// Returns `true` when running on iOS 26+ where `UIGlassEffect` is available.
    public static var isLiquidGlassAvailable: Bool {
        if #available(iOS 26, *) {
            return true
        } else {
            return false
        }
    }

    /// Creates a `UIVisualEffect` using `UIGlassEffect` on iOS 26+ and `UIBlurEffect` on iOS 17–25.
    @MainActor
    public static func makeEffect(
        style: PerigeeGlassStyle = .regular,
        interactive: Bool = true,
        tintColor: UIColor? = nil
    ) -> UIVisualEffect {
        if #available(iOS 26, *) {
            let glassStyle: UIGlassEffect.Style = (style == .clear) ? .clear : .regular
            let effect = UIGlassEffect(style: glassStyle)
            effect.isInteractive = interactive
            effect.tintColor = tintColor
            return effect
        } else {
            let blurStyle: UIBlurEffect.Style = (style == .clear) ? .systemThinMaterial : .systemChromeMaterial
            return UIBlurEffect(style: blurStyle)
        }
    }

    /// Creates a container visual effect view grouping Liquid Glass elements on iOS 26+,
    /// falling back to a plain transparent container view on iOS 17–25.
    @MainActor
    public static func makeContainerEffectView(spacing: CGFloat = 8) -> UIVisualEffectView {
        if #available(iOS 26, *) {
            let containerEffect = UIGlassContainerEffect()
            containerEffect.spacing = spacing
            return UIVisualEffectView(effect: containerEffect)
        } else {
            return UIVisualEffectView(effect: nil)
        }
    }

    /// Configures a `UIVisualEffectView` backdrop for chrome or controls.
    @MainActor
    public static func applyBackdrop(
        to effectView: UIVisualEffectView,
        style: PerigeeGlassStyle = .regular,
        interactive: Bool = true,
        tintColor: UIColor? = nil,
        cornerRadius: CGFloat = 12
    ) {
        effectView.effect = makeEffect(style: style, interactive: interactive, tintColor: tintColor)
        effectView.layer.cornerRadius = cornerRadius
        effectView.clipsToBounds = true
        if #unavailable(iOS 26) {
            effectView.backgroundColor = tintColor?.withAlphaComponent(0.18)
        } else {
            effectView.backgroundColor = .clear
        }
    }
}
#endif

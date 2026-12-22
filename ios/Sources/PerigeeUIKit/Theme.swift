#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

/// Resolved UIKit host palette for one appearance snapshot.
/// Palette-only changes update paint colors and call `setNeedsDisplay()` without triggering engine layout.
public struct UIKitPalette: Equatable {
    public let surface: UIColor
    public let surfaceInk: UIColor
    public let accent: UIColor
    public let accentInk: UIColor
    public let critical: UIColor
    public let criticalInk: UIColor
    public let tonal: UIColor
    public let tonalInk: UIColor
    public let criticalTonal: UIColor
    public let criticalTonalInk: UIColor
    public let outline: UIColor
    public let dark: Bool
    public let highContrast: Bool

    public init(
        surface: UIColor,
        surfaceInk: UIColor,
        accent: UIColor,
        accentInk: UIColor,
        critical: UIColor,
        criticalInk: UIColor,
        tonal: UIColor,
        tonalInk: UIColor,
        criticalTonal: UIColor,
        criticalTonalInk: UIColor,
        outline: UIColor,
        dark: Bool,
        highContrast: Bool
    ) {
        self.surface = surface
        self.surfaceInk = surfaceInk
        self.accent = accent
        self.accentInk = accentInk
        self.critical = critical
        self.criticalInk = criticalInk
        self.tonal = tonal
        self.tonalInk = tonalInk
        self.criticalTonal = criticalTonal
        self.criticalTonalInk = criticalTonalInk
        self.outline = outline
        self.dark = dark
        self.highContrast = highContrast
    }

    public subscript(role: ColorRole, part: ColorPart) -> UIColor {
        switch role {
        case .surface: return part == .fill ? surface : surfaceInk
        case .accent: return part == .fill ? accent : accentInk
        case .critical: return part == .fill ? critical : criticalInk
        case .secondary: return part == .fill ? tonal : tonalInk
        case .tertiary:
            let fill = dark
                ? UIColor(red: 0x63 / 255.0, green: 0x3B / 255.0, blue: 0x48 / 255.0, alpha: 1)
                : UIColor(red: 0xFF / 255.0, green: 0xD8 / 255.0, blue: 0xE4 / 255.0, alpha: 1)
            let ink = dark
                ? UIColor(red: 0xFF / 255.0, green: 0xD8 / 255.0, blue: 0xE4 / 255.0, alpha: 1)
                : UIColor(red: 0x63 / 255.0, green: 0x3B / 255.0, blue: 0x48 / 255.0, alpha: 1)
            return part == .fill ? fill : ink
        case .surfaceLowest:
            guard part == .fill else { return surfaceInk }
            return dark ? UIColor(white: 0.06, alpha: 1) : .white
        case .surfaceLow:
            guard part == .fill else { return surfaceInk }
            return dark ? UIColor(white: 0.11, alpha: 1) : UIColor(white: 0.97, alpha: 1)
        case .surfaceContainer:
            guard part == .fill else { return surfaceInk }
            return dark ? UIColor(white: 0.14, alpha: 1) : UIColor(white: 0.95, alpha: 1)
        case .surfaceHigh:
            guard part == .fill else { return surfaceInk }
            return dark ? UIColor(white: 0.18, alpha: 1) : UIColor(white: 0.92, alpha: 1)
        case .surfaceHighest:
            guard part == .fill else { return surfaceInk }
            return dark ? UIColor(white: 0.22, alpha: 1) : UIColor(white: 0.89, alpha: 1)
        case .outline:
            return part == .fill ? outline : outline.withAlphaComponent(0.42)
        case .accentContainer, .secondaryContainer:
            return part == .fill ? tonal : tonalInk
        case .tertiaryContainer:
            let fill = dark
                ? UIColor(red: 0x63 / 255.0, green: 0x3B / 255.0, blue: 0x48 / 255.0, alpha: 1)
                : UIColor(red: 0xFF / 255.0, green: 0xD8 / 255.0, blue: 0xE4 / 255.0, alpha: 1)
            let ink = dark
                ? UIColor(red: 0xFF / 255.0, green: 0xD8 / 255.0, blue: 0xE4 / 255.0, alpha: 1)
                : UIColor(red: 0x63 / 255.0, green: 0x3B / 255.0, blue: 0x48 / 255.0, alpha: 1)
            return part == .fill ? fill : ink
        case .surfaceVariant:
            if part == .fill {
                return dark ? UIColor(white: 0.16, alpha: 1) : UIColor(white: 0.93, alpha: 1)
            }
            return surfaceInk.withAlphaComponent(0.72)
        case .outlineVariant:
            return part == .fill ? outline.withAlphaComponent(0.42) : surfaceInk
        }
    }

    /// Resolves semantic UIKit colors against `traitCollection` (light, dark, increased contrast).
    public static func from(traitCollection: UITraitCollection) -> UIKitPalette {
        let dark = traitCollection.userInterfaceStyle == .dark
        let highContrast = traitCollection.accessibilityContrast == .high
        let surface = UIColor.systemBackground.resolvedColor(with: traitCollection)
        let surfaceInk = UIColor.label.resolvedColor(with: traitCollection)
        let accent = UIColor.systemBlue.resolvedColor(with: traitCollection)
        let accentInk = UIColor.white
        let critical = UIColor.systemRed.resolvedColor(with: traitCollection)
        let criticalInk = UIColor.white
        let tonal = UIColor.secondarySystemFill.resolvedColor(with: traitCollection)
        let tonalInk = UIColor.label.resolvedColor(with: traitCollection)
        let criticalTonal = UIColor.systemRed.resolvedColor(with: traitCollection).withAlphaComponent(dark ? 0.25 : 0.14)
        let criticalTonalInk = UIColor.systemRed.resolvedColor(with: traitCollection)
        let outline = UIColor.separator.resolvedColor(with: traitCollection)
        return UIKitPalette(
            surface: surface,
            surfaceInk: surfaceInk,
            accent: accent,
            accentInk: accentInk,
            critical: critical,
            criticalInk: criticalInk,
            tonal: tonal,
            tonalInk: tonalInk,
            criticalTonal: criticalTonal,
            criticalTonalInk: criticalTonalInk,
            outline: outline,
            dark: dark,
            highContrast: highContrast
        )
    }

    public static let defaultLight = UIKitPalette(
        surface: .white,
        surfaceInk: .black,
        accent: .systemBlue,
        accentInk: .white,
        critical: .systemRed,
        criticalInk: .white,
        tonal: UIColor(white: 0.92, alpha: 1),
        tonalInk: .black,
        criticalTonal: UIColor(red: 1.0, green: 0.88, blue: 0.88, alpha: 1),
        criticalTonalInk: .systemRed,
        outline: .systemGray3,
        dark: false,
        highContrast: false
    )

    public static let defaultDark = UIKitPalette(
        surface: UIColor(white: 0.08, alpha: 1),
        surfaceInk: .white,
        accent: UIColor(red: 0.35, green: 0.65, blue: 1.0, alpha: 1),
        accentInk: .black,
        critical: UIColor(red: 1.0, green: 0.38, blue: 0.35, alpha: 1),
        criticalInk: .black,
        tonal: UIColor(white: 0.20, alpha: 1),
        tonalInk: .white,
        criticalTonal: UIColor(red: 0.36, green: 0.12, blue: 0.12, alpha: 1),
        criticalTonalInk: UIColor(red: 1.0, green: 0.65, blue: 0.65, alpha: 1),
        outline: .systemGray2,
        dark: true,
        highContrast: false
    )
}

/// Resolves symbolic `ColorRole` and literal ARGB `ColorValue`s through nested `ScopeMap` overrides.
public final class UIKitTheme {
    private let parent: UIKitTheme?
    private let overrides: ScopeMap
    private let paletteProvider: () -> UIKitPalette
    /// The springs behind the motion tokens in this scope.
    public let motion: MotionScheme

    public var palette: UIKitPalette { paletteProvider() }

    public init(
        parent: UIKitTheme? = nil,
        overrides: ScopeMap = [:],
        motion: MotionScheme? = nil,
        palette: @escaping () -> UIKitPalette
    ) {
        self.parent = parent
        self.overrides = overrides
        self.motion = motion ?? parent?.motion ?? MotionScheme()
        self.paletteProvider = palette
    }

    public convenience init(palette: UIKitPalette, motion: MotionScheme = MotionScheme()) {
        self.init(parent: nil, overrides: [:], motion: motion, palette: { palette })
    }

    public func resolve(_ color: ColorValue) -> UIColor {
        switch color {
        case let .literal(light, dark, lightContrast, darkContrast):
            let p = palette
            let argb: UInt32
            if p.dark {
                argb = p.highContrast ? darkContrast : dark
            } else {
                argb = p.highContrast ? lightContrast : light
            }
            return Self.colorFromARGB(argb)

        case let .role(role, part):
            if let pair = overrides[role] {
                if let parent {
                    return parent.resolve(pair[part])
                }
                // Root override falls back to host palette for inner symbolic references.
                let hostRoot = UIKitTheme(parent: nil, overrides: [:], palette: paletteProvider)
                return hostRoot.resolve(pair[part])
            }
            if let parent {
                return parent.resolve(color)
            }
            return palette[role, part]
        }
    }

    public func resolve(_ role: ColorRole, _ part: ColorPart) -> UIColor {
        resolve(.role(role, part))
    }

    public func overrides(_ role: ColorRole) -> Bool {
        overrides[role] != nil || (parent?.overrides(role) ?? false)
    }

    /// Effective dark/light polarity for this theme scope: derives from the resolved `surface`
    /// fill luminance whenever an enclosing `ui.Theme` overrides `.surface`, falling back to
    /// `palette.dark` otherwise.
    public var isEffectiveDark: Bool {
        if overrides(.surface) {
            return Self.relativeLuminance(resolve(.surface, .fill)) < 0.5
        }
        return palette.dark
    }

    public static func relativeLuminance(_ color: UIColor) -> Double {
        var r: CGFloat = 0
        var g: CGFloat = 0
        var b: CGFloat = 0
        var a: CGFloat = 0
        if color.getRed(&r, green: &g, blue: &b, alpha: &a) {
            return 0.2126 * Double(r) + 0.7152 * Double(g) + 0.0722 * Double(b)
        }
        var white: CGFloat = 0
        if color.getWhite(&white, alpha: &a) {
            return Double(white)
        }
        return 1.0
    }

    public func nested(_ scopes: [ScopeMap]) -> UIKitTheme {
        scopes.reduce(self) { outer, scope in
            UIKitTheme(parent: outer, overrides: scope, palette: paletteProvider)
        }
    }

    /// The theme for a node: this one unless the node is a `Theme` with colors or springs of its own.
    func nested(_ shared: SharedProps) -> UIKitTheme {
        let colors = shared.scopes.isEmpty ? self : nested(shared.scopes)
        guard !shared.motion.springs.isEmpty else { return colors }
        return UIKitTheme(
            parent: colors,
            motion: colors.motion.with(shared.motion.springs),
            palette: paletteProvider
        )
    }

    public static func colorFromARGB(_ argb: UInt32) -> UIColor {
        let a = CGFloat((argb >> 24) & 0xff) / 255.0
        let r = CGFloat((argb >> 16) & 0xff) / 255.0
        let g = CGFloat((argb >> 8) & 0xff) / 255.0
        let b = CGFloat(argb & 0xff) / 255.0
        return UIColor(red: r, green: g, blue: b, alpha: a)
    }
}

/// Complete UIKit surroundings bundle offered to the engine and kept in sync with commits.
public struct UIKitSurroundings: Equatable {
    public let environment: Environment
    public let palette: UIKitPalette
    public let traitCollection: UITraitCollection
    public let textPort: TextKit2Port?
    public let displayScale: CGFloat

    /// Native screen scale converting physical px from Rust into UIKit points.
    public var scale: CGFloat {
        max(1.0, CGFloat(environment.density))
    }

    /// Effective physical pixels per Perigee logical unit (`environment.density * displayScale`),
    /// computed at `Float` (`f32`) precision to match Rust's `Env.density` bit-for-bit.
    public var effectiveDensity: Double {
        Double(environment.density * Float(displayScale))
    }

    public init(
        environment: Environment,
        palette: UIKitPalette,
        traitCollection: UITraitCollection = UITraitCollection(userInterfaceStyle: .light),
        textPort: TextKit2Port? = nil,
        displayScale: CGFloat = 1.0
    ) {
        self.environment = environment
        self.palette = palette
        self.traitCollection = traitCollection
        self.textPort = textPort
        self.displayScale = max(0.5, min(3.0, displayScale))
    }

    public func withDisplayScale(_ factor: CGFloat) -> UIKitSurroundings {
        let clamped = max(0.5, min(3.0, factor))
        if clamped == displayScale { return self }
        return UIKitSurroundings(
            environment: environment,
            palette: palette,
            traitCollection: traitCollection,
            textPort: textPort,
            displayScale: clamped
        )
    }

    /// `paint` replaces everything that layout ignores.
    func replacing(
        metrics: Metrics? = nil, paint: UIKitSurroundings? = nil, status: AppStatus? = nil
    ) -> UIKitSurroundings {
        let e = environment
        return UIKitSurroundings(
            environment: Environment(
                width: e.width, height: e.height, insets: e.insets, density: e.density,
                fontScale: e.fontScale, locale: e.locale, rtl: e.rtl, contrast: e.contrast,
                reducedMotion: e.reducedMotion, reducedTransparency: e.reducedTransparency,
                differentiateWithoutColor: e.differentiateWithoutColor, fontRevision: e.fontRevision,
                themeRevision: paint?.environment.themeRevision ?? e.themeRevision, metrics: metrics ?? e.metrics,
                dark: paint?.environment.dark ?? e.dark,
                appVersionName: e.appVersionName,
                appVersionBuild: e.appVersionBuild,
                appState: status?.appState ?? paint?.environment.appState ?? e.appState,
                is24Hour: status?.is24Hour ?? paint?.environment.is24Hour ?? e.is24Hour
            ),
            palette: paint?.palette ?? palette,
            traitCollection: paint?.traitCollection ?? traitCollection,
            textPort: textPort,
            displayScale: displayScale
        )
    }

    public static func == (lhs: UIKitSurroundings, rhs: UIKitSurroundings) -> Bool {
        lhs.environment == rhs.environment
            && lhs.palette == rhs.palette
            && lhs.traitCollection.userInterfaceStyle == rhs.traitCollection.userInterfaceStyle
            && lhs.traitCollection.accessibilityContrast == rhs.traitCollection.accessibilityContrast
            && lhs.traitCollection.preferredContentSizeCategory == rhs.traitCollection.preferredContentSizeCategory
            && lhs.displayScale == rhs.displayScale
    }
}
#endif

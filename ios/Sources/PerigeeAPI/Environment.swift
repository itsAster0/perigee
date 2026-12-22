import Foundation

/// Identifies a mounted surface generation.
public struct MountId: Equatable, Hashable, Sendable {
    public let surface: Int32
    public let generation: Int32

    public init(surface: Int32, generation: Int32) {
        self.surface = surface
        self.generation = generation
    }
}

/// The connection a message belongs to. Messages from a retired attachment are dropped.
public struct Target: Equatable, Hashable, Sendable {
    public let surface: Int32
    public let mountGeneration: Int32
    public let attachment: UInt64

    public var mount: MountId {
        MountId(surface: surface, generation: mountGeneration)
    }

    public init(surface: Int32, mountGeneration: Int32, attachment: UInt64) {
        self.surface = surface
        self.mountGeneration = mountGeneration
        self.attachment = attachment
    }
}

/// Four-sided directional insets.
public struct Edges<T: Equatable & Hashable & Sendable>: Equatable, Hashable, Sendable {
    public let start: T
    public let top: T
    public let end: T
    public let bottom: T

    public init(start: T, top: T, end: T, bottom: T) {
        self.start = start
        self.top = top
        self.end = end
        self.bottom = bottom
    }
}

/// Physical pixel rectangle measured from the start edge.
public struct PxRect: Equatable, Hashable, Sendable {
    public let x: Int32
    public let y: Int32
    public let width: Int32
    public let height: Int32

    public var left: Int32 { x }
    public var top: Int32 { y }

    public static let zero = PxRect(x: 0, y: 0, width: 0, height: 0)

    public init(x: Int32, y: Int32, width: Int32, height: Int32) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }

    public init(left: Int32, top: Int32, width: Int32, height: Int32) {
        self.x = left
        self.y = top
        self.width = width
        self.height = height
    }
}

/// Physical pixel dimensions.
public struct PxSize: Equatable, Hashable, Sendable {
    public let width: Int32
    public let height: Int32

    public static let zero = PxSize(width: 0, height: 0)

    public init(width: Int32, height: Int32) {
        self.width = width
        self.height = height
    }
}

/// Contrast accessibility level.
public enum Contrast: UInt8, CaseIterable, Equatable, Hashable, Sendable {
    case standard = 0
    case medium = 1
    case high = 2
}

/// Native control chrome insets and minimum size in logical units.
public struct ControlMetrics: Equatable, Hashable, Sendable {
    public let inset: Edges<Float>
    public let minWidth: Float
    public let minHeight: Float

    public init(
        inset: Edges<Float> = Edges(start: 0, top: 0, end: 0, bottom: 0),
        minWidth: Float = 0,
        minHeight: Float = 0
    ) {
        self.inset = inset
        self.minWidth = minWidth
        self.minHeight = minHeight
    }
}

/// Immutable published control metrics snapshot. Every change bumps `generation`.
public struct Metrics: Equatable, Hashable, Sendable {
    public let generation: Int32
    public let controls: [String: ControlMetrics]

    public init(generation: Int32, controls: [String: ControlMetrics]) {
        self.generation = generation
        self.controls = controls
    }
}

/// Whether the app is on screen. A dialog or a system panel in front of it changes nothing.
public enum AppState: UInt8, Equatable, Hashable, Sendable {
    case active = 0
    case background = 1
}

/// Host surroundings sent to the engine for layout and accessibility adaptation.
public struct Environment: Equatable, Hashable, Sendable {
    public let width: Int32
    public let height: Int32
    public let insets: Edges<Int32>
    public let density: Float
    public let fontScale: Float
    public let locale: String
    public let rtl: Bool
    public let contrast: Contrast
    public let reducedMotion: Bool
    public let reducedTransparency: Bool
    public let differentiateWithoutColor: Bool
    public let fontRevision: Int32
    public let themeRevision: Int32
    public let metrics: Metrics
    public let dark: Bool
    public let appVersionName: String
    public let appVersionBuild: String
    /// Layout ignores it. `SurfaceHost` sets it on everything it is offered.
    public let appState: AppState
    /// True when the device shows 24-hour time. Layout ignores it, and `SurfaceHost` sets it.
    public let is24Hour: Bool

    public init(
        width: Int32,
        height: Int32,
        insets: Edges<Int32>,
        density: Float,
        fontScale: Float,
        locale: String,
        rtl: Bool,
        contrast: Contrast,
        reducedMotion: Bool,
        reducedTransparency: Bool,
        differentiateWithoutColor: Bool,
        fontRevision: Int32,
        themeRevision: Int32,
        metrics: Metrics,
        dark: Bool = false,
        appVersionName: String = "",
        appVersionBuild: String = "",
        appState: AppState = .active,
        is24Hour: Bool = false
    ) {
        self.width = width
        self.height = height
        self.insets = insets
        self.density = density
        self.fontScale = fontScale
        self.locale = locale
        self.rtl = rtl
        self.contrast = contrast
        self.reducedMotion = reducedMotion
        self.reducedTransparency = reducedTransparency
        self.differentiateWithoutColor = differentiateWithoutColor
        self.fontRevision = fontRevision
        self.themeRevision = themeRevision
        self.metrics = metrics
        self.dark = dark
        self.appVersionName = appVersionName
        self.appVersionBuild = appVersionBuild
        self.appState = appState
        self.is24Hour = is24Hour
    }
}

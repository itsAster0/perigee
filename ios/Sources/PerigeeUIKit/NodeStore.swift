#if canImport(UIKit)
import Foundation
import os.signpost
import PerigeeAPI
import UIKit

/// Internal hook for navigation containers that reconcile child views/state after `UIKitNodeStore` syncs children.
internal protocol PerigeeChildSyncAware: AnyObject {
    func didSyncChildren(for node: UIKitNode)
}

/// Attachment link owned by one live renderer connection.
internal protocol SurfaceLink: AnyObject {
    var attachmentId: UInt64 { get }
    func send(node: UInt64, generation: Int32, payload: EventPayload)
    func reportIsland(
        node: UInt64,
        envRev: UInt64,
        measureRev: UInt64,
        sequence: UInt64,
        widthPx: Int32,
        heightPx: Int32
    )
}

internal let perigeeMaxIslandPx: Int32 = 1_000_000
internal let perigeeSurfaceRootId: UInt64 = 0

/// Sends user/control events for one node to the binding generation that was active at the time.
public final class UIKitEmitter {
    private weak var link: SurfaceLink?
    private let node: UInt64
    public let binding: Binding

    init(link: SurfaceLink?, node: UInt64, binding: Binding) {
        self.link = link
        self.node = node
        self.binding = binding
    }

    public func handles(_ event: UInt8) -> Bool {
        binding.has(event)
    }

    public func emit(_ payload: EventPayload) {
        guard handles(payload.event) else { return }
        link?.send(node: node, generation: binding.generation, payload: payload)
    }
}

/// Geometry placement delivered by Taffy from the engine.
public struct NodePlace: Equatable {
    public let rect: PxRect
    public let content: PxSize?
    public let measureRev: UInt64?

    public init(rect: PxRect, content: PxSize? = nil, measureRev: UInt64? = nil) {
        self.rect = rect
        self.content = content
        self.measureRev = measureRev
    }
}

/// Retained UIKit node owning one `UIView` placed directly at Taffy pixel rects.
public final class UIKitNode {
    public let id: UInt64
    public let binding: AnyUIKitComponentBinding
    public var props: Any
    public var shared: SharedProps
    public var children: [UIKitNode]
    public var emitter: UIKitEmitter
    public var place: NodePlace
    public var parent: UInt64 = perigeeSurfaceRootId
    public var handlers: Binding = .none
    public var surroundings: UIKitSurroundings?
    public var theme: UIKitTheme
    public var view: UIView?

    weak var measureLink: SurfaceLink?

    /// Names the surface the node is on.
    var surfaceID: ObjectIdentifier? { measureLink.map { ObjectIdentifier($0) } }

    var measureEnvRev: UInt64 = 0
    var lastMeasureRev: UInt64?
    var measureSeq: UInt64 = 0
    private var connected = false
    var lastAnnouncedLiveText: String?

    init(
        id: UInt64,
        binding: AnyUIKitComponentBinding,
        props: Any,
        shared: SharedProps,
        children: [UIKitNode],
        emitter: UIKitEmitter,
        place: NodePlace,
        surroundings: UIKitSurroundings?,
        theme: UIKitTheme
    ) {
        self.id = id
        self.binding = binding
        self.props = props
        self.shared = shared
        self.children = children
        self.emitter = emitter
        self.place = place
        self.surroundings = surroundings
        self.theme = theme
        self.lastMeasureRev = place.measureRev
    }

    func connect() {
        connected = true
        binding.connect(node: self)
    }

    func reset() {
        binding.reset(node: self)
    }

    func disconnect() {
        guard connected else { return }
        connected = false
        binding.disconnect(node: self)
        measureLink = nil
        view?.removeFromSuperview()
        view = nil
    }

    func reportSize(widthPx: Int32, heightPx: Int32) {
        guard let rev = place.measureRev else { return }
        guard widthPx >= 0 && widthPx <= perigeeMaxIslandPx && heightPx >= 0 && heightPx <= perigeeMaxIslandPx else {
            return
        }
        guard let link = measureLink else { return }
        measureSeq += 1
        link.reportIsland(
            node: id,
            envRev: measureEnvRev,
            measureRev: rev,
            sequence: measureSeq,
            widthPx: widthPx,
            heightPx: heightPx
        )
    }
}

/// Typed scope handed to a `UIKitComponentBinding` when creating, updating, or connecting a node.
public struct UIKitNodeScope<P> {
    internal let node: UIKitNode

    public var id: UInt64 { node.id }
    public var attachment: UInt64 { node.measureLink?.attachmentId ?? 0 }
    public var props: P { node.props as! P }
    public var shared: SharedProps { node.shared }
    public var emitter: UIKitEmitter { node.emitter }
    public var rect: PxRect { node.place.rect }
    public var contentSize: PxSize? { node.place.content }
    public var measureRev: UInt64? { node.place.measureRev }
    public var surroundings: UIKitSurroundings? { node.surroundings }
    public var theme: UIKitTheme { node.theme }
    public var childNodes: [UIKitNode] { node.children }

    public func emit(_ payload: EventPayload) {
        node.emitter.emit(payload)
    }

    public func reportSize(widthPx: Int32, heightPx: Int32) {
        node.reportSize(widthPx: widthPx, heightPx: heightPx)
    }
}

/// Message staging refusal: the currently displayed tree remains untouched.
public enum Refusal: Error, Equatable, CustomStringConvertible {
    /// Missing prior revision or unknown node ID; a full snapshot resync can repair this.
    case gap(String)
    /// Protocol/descriptor mismatch; retrying the same snapshot will not help.
    case incompatible(String)

    public var description: String {
        switch self {
        case let .gap(msg), let .incompatible(msg): return msg
        }
    }
}

/// Applies shared decoration and VoiceOver accessibility props to any retained `UIView`.
public enum SharedViewStyle {
    /// Clamps a requested corner radius to half the shorter side of `boundsSize`, matching Android
    /// `ViewDecoration` so pill radii (e.g. `999`) never degenerate Core Animation clipping.
    public static func clampedCornerRadius(_ requested: Double, boundsSize: CGSize) -> CGFloat {
        guard !requested.isNaN, requested > 0 else { return 0 }
        let minDim = min(boundsSize.width, boundsSize.height)
        guard minDim > 0 else { return 0 }
        let half = minDim * 0.5
        if !requested.isFinite { return half }
        return min(CGFloat(requested), half)
    }

    /// The Expressive `shape` stretched over `bounds`, or `nil` for a plain rounded rectangle.
    public static func organicShapePath(for shape: ShapeKind, in bounds: CGRect) -> CGPath? {
        guard bounds.width > 0, bounds.height > 0 else { return nil }
        return OrganicShape.named(shape)?.path(in: bounds)
    }

    private static func animatePathChange(
        on layer: CAShapeLayer,
        from previousPath: CGPath?,
        to nextPath: CGPath,
        transition: TransitionPreset,
        motion: MotionScheme
    ) {
        guard let previousPath, motion.animates, let spring = motion.spring(transition) else {
            layer.path = nextPath
            return
        }
        let anim = CASpringAnimation(keyPath: "path")
        anim.fromValue = previousPath
        anim.toValue = nextPath
        anim.stiffness = CGFloat(spring.stiffness)
        anim.damping = CGFloat(2 * spring.damping * spring.stiffness.squareRoot())
        anim.duration = anim.settlingDuration
        layer.path = nextPath
        layer.add(anim, forKey: "perigee.shape.morph")
    }

    public static func hasPerCornerRadius(_ shared: SharedProps) -> Bool {
        shared.radiusTopStart != nil
            || shared.radiusTopEnd != nil
            || shared.radiusBottomStart != nil
            || shared.radiusBottomEnd != nil
    }

    public static func perCornerRoundedRectPath(
        in bounds: CGRect,
        shared: SharedProps,
        rtl: Bool = false,
        inset: CGFloat = 0,
        displayScale: CGFloat = 1.0
    ) -> CGPath {
        let rect = bounds.insetBy(dx: inset, dy: inset)
        guard rect.width > 0, rect.height > 0 else {
            return CGMutablePath()
        }
        let maxR = min(rect.width, rect.height) * 0.5
        func corner(_ specific: Double?) -> CGFloat {
            let scaled = (specific ?? shared.radius) * Double(displayScale)
            let base = Self.clampedCornerRadius(scaled, boundsSize: bounds.size)
            return min(max(0, base - inset), maxR)
        }
        let ts = corner(shared.radiusTopStart)
        let te = corner(shared.radiusTopEnd)
        let bs = corner(shared.radiusBottomStart)
        let be = corner(shared.radiusBottomEnd)
        let tl = rtl ? te : ts
        let tr = rtl ? ts : te
        let br = rtl ? bs : be
        let bl = rtl ? be : bs

        let path = CGMutablePath()
        path.move(to: CGPoint(x: rect.minX + tl, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.maxX - tr, y: rect.minY))
        if tr > 0 {
            path.addArc(center: CGPoint(x: rect.maxX - tr, y: rect.minY + tr), radius: tr, startAngle: -.pi / 2, endAngle: 0, clockwise: false)
        }
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY - br))
        if br > 0 {
            path.addArc(center: CGPoint(x: rect.maxX - br, y: rect.maxY - br), radius: br, startAngle: 0, endAngle: .pi / 2, clockwise: false)
        }
        path.addLine(to: CGPoint(x: rect.minX + bl, y: rect.maxY))
        if bl > 0 {
            path.addArc(center: CGPoint(x: rect.minX + bl, y: rect.maxY - bl), radius: bl, startAngle: .pi / 2, endAngle: .pi, clockwise: false)
        }
        path.addLine(to: CGPoint(x: rect.minX, y: rect.minY + tl))
        if tl > 0 {
            path.addArc(center: CGPoint(x: rect.minX + tl, y: rect.minY + tl), radius: tl, startAngle: .pi, endAngle: 1.5 * .pi, clockwise: false)
        }
        path.closeSubpath()
        return path
    }

    private static var anyCustomShapeSeen: Bool = false
    private static let customBorderLayerName = "perigee.organic.border"
    private static let perCornerFillLayerName = "perigee.percorner.fill"
    private static let sharedBgAppliedKey = "perigee.sharedBgApplied"
    private static let backdropBlurTag = 0x50455242

    public static func applyDecoration(
        to view: UIView,
        shared: SharedProps,
        theme: UIKitTheme,
        scale: CGFloat,
        displayScale: CGFloat = 1.0
    ) {
        let rtl = view.effectiveUserInterfaceLayoutDirection == .rightToLeft
        let hasPerCorner = shared.shape == .rect && Self.hasPerCornerRadius(shared)
        let isDashed = shared.borderStyle == .dashed && shared.borderWidth > 0
        let hasElevation = shared.elevation > 0
        let ds = Double(displayScale)
        let scaledBorderWidth = CGFloat(shared.borderWidth * ds)
        let scaledDash = max(0.5, shared.borderDash * ds)
        let scaledGap = max(0.5, shared.borderGap * ds)
        // Elevated per-corner views render their rounded fill via a background CAShapeLayer instead
        // of `view.layer.mask` so Core Animation does not clip the layer's drop shadow.
        let usePerCornerFillLayer = hasPerCorner && hasElevation && !shared.clip
        var computedPerCornerPath: CGPath? = nil

        if usePerCornerFillLayer {
            if view.backgroundColor != .clear {
                view.backgroundColor = .clear
            }
            if shared.background != nil {
                view.layer.setValue(true, forKey: Self.sharedBgAppliedKey)
            } else {
                view.layer.setValue(nil, forKey: Self.sharedBgAppliedKey)
            }
        } else if let bg = shared.background {
            let resolved = theme.resolve(bg)
            if view.backgroundColor != resolved {
                view.backgroundColor = resolved
            }
            view.layer.setValue(true, forKey: Self.sharedBgAppliedKey)
        } else {
            let hadSharedBg = (view.layer.value(forKey: Self.sharedBgAppliedKey) as? Bool) == true
            if hadSharedBg || view is PerigeeContainerView {
                if view.backgroundColor != .clear {
                    view.backgroundColor = .clear
                }
                if hadSharedBg {
                    view.layer.setValue(nil, forKey: Self.sharedBgAppliedKey)
                }
            }
        }

        if shared.shape != .rect, shared.shape != .pill,
           let organic = Self.organicShapePath(for: shared.shape, in: view.bounds)
        {
            Self.anyCustomShapeSeen = true
            if let fillLayer = view.layer.sublayers?.first(where: { $0.name == Self.perCornerFillLayerName }) {
                fillLayer.removeFromSuperlayer()
            }
            let existingMask = view.layer.mask as? CAShapeLayer
            let previousPath: CGPath? = existingMask?.path
                ?? (shared.transition != .none && view.layer.cornerRadius > 0 ? OrganicShape.circle.path(in: view.bounds) : nil)
            let mask = existingMask ?? CAShapeLayer()
            mask.frame = view.bounds
            if shared.transition != .none, previousPath != nil {
                Self.animatePathChange(on: mask, from: previousPath, to: organic, transition: shared.transition, motion: theme.motion)
            } else {
                mask.path = organic
            }
            view.layer.mask = mask
            view.layer.cornerRadius = 0
            view.layer.borderWidth = 0
            view.layer.borderColor = nil
            if shared.borderWidth > 0 {
                let borderColor = shared.borderColor ?? .role(.surface, .ink)
                let existingBorder = view.layer.sublayers?.first { $0.name == Self.customBorderLayerName } as? CAShapeLayer
                let borderLayer = existingBorder
                    ?? {
                        let layer = CAShapeLayer()
                        layer.name = Self.customBorderLayerName
                        layer.fillColor = UIColor.clear.cgColor
                        view.layer.addSublayer(layer)
                        return layer
                    }()
                borderLayer.frame = view.bounds
                if shared.transition != .none, let prevBorder = existingBorder?.path ?? previousPath {
                    Self.animatePathChange(on: borderLayer, from: prevBorder, to: organic, transition: shared.transition, motion: theme.motion)
                } else {
                    borderLayer.path = organic
                }
                borderLayer.strokeColor = theme.resolve(borderColor).cgColor
                borderLayer.lineWidth = scaledBorderWidth * 2.0
                borderLayer.lineDashPattern = isDashed ? [NSNumber(value: scaledDash), NSNumber(value: scaledGap)] : nil
            } else if let sublayers = view.layer.sublayers {
                for layer in sublayers where layer.name == Self.customBorderLayerName {
                    layer.removeFromSuperlayer()
                }
            }
        } else if hasPerCorner || isDashed {
            Self.anyCustomShapeSeen = true
            let maskPath = Self.perCornerRoundedRectPath(
                in: view.bounds,
                shared: shared,
                rtl: rtl,
                displayScale: displayScale
            )
            computedPerCornerPath = hasPerCorner ? maskPath : nil
            if usePerCornerFillLayer {
                if view.layer.mask is CAShapeLayer {
                    view.layer.mask = nil
                }
                view.layer.cornerRadius = 0
                if let bg = shared.background {
                    let fillLayer = (view.layer.sublayers?.first { $0.name == Self.perCornerFillLayerName } as? CAShapeLayer)
                        ?? {
                            let layer = CAShapeLayer()
                            layer.name = Self.perCornerFillLayerName
                            view.layer.insertSublayer(layer, at: 0)
                            return layer
                        }()
                    fillLayer.frame = view.bounds
                    fillLayer.path = maskPath
                    fillLayer.fillColor = theme.resolve(bg).cgColor
                } else if let fillLayer = view.layer.sublayers?.first(where: { $0.name == Self.perCornerFillLayerName }) {
                    fillLayer.removeFromSuperlayer()
                }
            } else {
                if let fillLayer = view.layer.sublayers?.first(where: { $0.name == Self.perCornerFillLayerName }) {
                    fillLayer.removeFromSuperlayer()
                }
                if hasPerCorner {
                    let mask = (view.layer.mask as? CAShapeLayer) ?? CAShapeLayer()
                    mask.frame = view.bounds
                    mask.path = maskPath
                    view.layer.mask = mask
                    view.layer.cornerRadius = 0
                } else {
                    if view.layer.mask is CAShapeLayer {
                        view.layer.mask = nil
                    }
                    let requestedRadius = shared.shape == .pill ? Double.infinity : shared.radius * ds
                    view.layer.cornerRadius = Self.clampedCornerRadius(requestedRadius, boundsSize: view.bounds.size)
                }
            }
            view.layer.borderWidth = 0
            view.layer.borderColor = nil
            if shared.borderWidth > 0 {
                let borderColor = shared.borderColor ?? .role(.surface, .ink)
                let borderLayer = (view.layer.sublayers?.first { $0.name == Self.customBorderLayerName } as? CAShapeLayer)
                    ?? {
                        let layer = CAShapeLayer()
                        layer.name = Self.customBorderLayerName
                        layer.fillColor = UIColor.clear.cgColor
                        view.layer.addSublayer(layer)
                        return layer
                    }()
                let bw = scaledBorderWidth
                borderLayer.frame = view.bounds
                if hasPerCorner {
                    borderLayer.path = Self.perCornerRoundedRectPath(
                        in: view.bounds,
                        shared: shared,
                        rtl: rtl,
                        inset: bw * 0.5,
                        displayScale: displayScale
                    )
                } else {
                    let r = Self.clampedCornerRadius(shared.shape == .pill ? Double.infinity : shared.radius * ds, boundsSize: view.bounds.size)
                    borderLayer.path = UIBezierPath(roundedRect: view.bounds.insetBy(dx: bw * 0.5, dy: bw * 0.5), cornerRadius: max(0, r - bw * 0.5)).cgPath
                }
                borderLayer.strokeColor = theme.resolve(borderColor).cgColor
                borderLayer.lineWidth = bw
                borderLayer.lineDashPattern = isDashed ? [NSNumber(value: scaledDash), NSNumber(value: scaledGap)] : nil
            } else if let sublayers = view.layer.sublayers {
                for layer in sublayers where layer.name == Self.customBorderLayerName {
                    layer.removeFromSuperlayer()
                }
            }
        } else {
            if Self.anyCustomShapeSeen {
                if view.layer.mask is CAShapeLayer {
                    view.layer.mask = nil
                }
                if let sublayers = view.layer.sublayers {
                    for layer in sublayers where layer.name == Self.customBorderLayerName || layer.name == Self.perCornerFillLayerName {
                        layer.removeFromSuperlayer()
                    }
                }
            }
            if view.layer.borderWidth != scaledBorderWidth {
                view.layer.borderWidth = scaledBorderWidth
            }
            if shared.borderWidth > 0 {
                let borderColor = shared.borderColor ?? .role(.surface, .ink)
                view.layer.borderColor = theme.resolve(borderColor).cgColor
            } else if let borderColor = shared.borderColor {
                view.layer.borderColor = theme.resolve(borderColor).cgColor
            } else if view.layer.borderColor != nil {
                view.layer.borderColor = nil
            }
            let requestedRadius = shared.shape == .pill ? Double.infinity : shared.radius * ds
            let cr = Self.clampedCornerRadius(requestedRadius, boundsSize: view.bounds.size)
            if view.layer.cornerRadius != cr {
                view.layer.cornerRadius = cr
            }
        }
        if !UIKitMotion.applyStyle(to: view, shared: shared, scheme: theme.motion, displayScale: ds) {
            let targetAlpha = CGFloat(max(0.0, min(1.0, shared.opacity)))
            let targetTransform = CGAffineTransform.style(
                x: shared.translateX * ds,
                y: shared.translateY * ds,
                degrees: shared.rotation,
                scaleX: shared.scaleX,
                scaleY: shared.scaleY
            )
            if view.alpha != targetAlpha {
                view.alpha = targetAlpha
            }
            if view.transform != targetTransform {
                view.transform = targetTransform
            }
        }

        if shared.backdropBlur > 0.5 {
            let existing = view.subviews.first(where: { $0.tag == Self.backdropBlurTag }) as? UIVisualEffectView
            let style: UIBlurEffect.Style = theme.isEffectiveDark ? .systemThinMaterialDark : .systemThinMaterialLight
            let blurView = existing ?? {
                let v = UIVisualEffectView(effect: UIBlurEffect(style: style))
                v.tag = Self.backdropBlurTag
                v.isUserInteractionEnabled = false
                v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
                view.insertSubview(v, at: 0)
                return v
            }()
            blurView.frame = view.bounds
            if existing != nil {
                blurView.effect = UIBlurEffect(style: style)
            }
        } else if let existing = view.subviews.first(where: { $0.tag == Self.backdropBlurTag }) {
            existing.removeFromSuperview()
        }
        let isOrganicShape = shared.shape != .rect && shared.shape != .pill
        let wantClips = shared.clip
            || isOrganicShape
            || ((shared.radius > 0 || shared.shape == .pill) && !hasElevation)
            || (view is UIScrollView)
            || (view is UIImageView)
        if view.clipsToBounds != wantClips {
            view.clipsToBounds = wantClips
        }
        if hasElevation {
            let elev = CGFloat(min(24.0, shared.elevation))
            view.layer.shadowColor = UIColor.black.cgColor
            view.layer.shadowOpacity = theme.isEffectiveDark ? 0.36 : 0.14
            view.layer.shadowRadius = max(2, elev * 1.4)
            view.layer.shadowOffset = CGSize(width: 0, height: max(1, elev * 0.5))
            if view.bounds.width > 0 && view.bounds.height > 0 && !view.clipsToBounds {
                if let perCornerPath = computedPerCornerPath {
                    view.layer.shadowPath = perCornerPath
                } else {
                    let cr = view.layer.cornerRadius
                    view.layer.shadowPath = UIBezierPath(roundedRect: view.bounds, cornerRadius: cr).cgPath
                }
            } else if view.layer.shadowPath != nil {
                view.layer.shadowPath = nil
            }
        } else if !(view is PerigeeFloatingToolbarView) && !(view is PerigeeFabView) {
            if view.layer.shadowOpacity != 0 {
                view.layer.shadowOpacity = 0
            }
            if view.layer.shadowPath != nil {
                view.layer.shadowPath = nil
            }
        }
        if view.isHidden != shared.hidden {
            view.isHidden = shared.hidden
        }
        _ = scale
    }

    /// Paint-only update: changes colors and calls `setNeedsDisplay()` without altering geometry or calling `setNeedsLayout()`.
    public static func applyAppearanceOnly(
        to view: UIView,
        shared: SharedProps,
        theme: UIKitTheme
    ) {
        if let bg = shared.background {
            let resolved = theme.resolve(bg)
            if Self.anyCustomShapeSeen,
               let fillLayer = view.layer.sublayers?.first(where: { $0.name == Self.perCornerFillLayerName }) as? CAShapeLayer
            {
                fillLayer.fillColor = resolved.cgColor
            } else {
                view.backgroundColor = resolved
            }
        }
        if shared.borderWidth > 0 {
            let resolvedBorder = theme.resolve(shared.borderColor ?? .role(.surface, .ink)).cgColor
            if view.layer.borderWidth > 0 {
                view.layer.borderColor = resolvedBorder
            }
            if Self.anyCustomShapeSeen,
               let organicBorder = view.layer.sublayers?.first(where: { $0.name == Self.customBorderLayerName }) as? CAShapeLayer
            {
                organicBorder.strokeColor = resolvedBorder
            }
        } else if let borderColor = shared.borderColor {
            view.layer.borderColor = theme.resolve(borderColor).cgColor
        }
        if shared.elevation > 0 {
            view.layer.shadowOpacity = theme.isEffectiveDark ? 0.36 : 0.14
        }
        if !(view is PerigeeContainerView) {
            view.setNeedsDisplay()
        }
    }

    public static func applyAccessibility(
        to view: UIView,
        shared: SharedProps,
        node: UIKitNode,
        defaultLabel: String? = nil,
        defaultTraits: UIAccessibilityTraits = [],
        isContainer: Bool = false
    ) {
        if shared.hidden {
            view.isAccessibilityElement = false
            view.accessibilityElementsHidden = true
            return
        }
        view.accessibilityElementsHidden = false

        var traits = defaultTraits
        switch shared.role {
        case .auto:
            break
        case .none:
            traits = []
        case .button:
            traits.insert(.button)
        case .heading:
            traits.insert(.header)
        case .image:
            traits.insert(.image)
        case .link:
            traits.insert(.link)
        case .tab:
            traits.insert(.button)
        case .tablist:
            traits.insert(.tabBar)
        case .radio:
            traits.insert(.button)
        }

        if shared.selected {
            traits.insert(.selected)
        }

        let effectiveLabel = shared.label ?? defaultLabel
        if let effectiveLabel, !effectiveLabel.isEmpty {
            view.accessibilityLabel = effectiveLabel
        } else {
            view.accessibilityLabel = nil
        }

        var valueParts: [String] = []
        if let v = shared.value, !v.isEmpty {
            valueParts.append(v)
        }
        switch shared.checked {
        case .none: break
        case .off: valueParts.append("unchecked")
        case .on: valueParts.append("checked")
        case .mixed: valueParts.append("mixed")
        }
        view.accessibilityValue = valueParts.isEmpty ? nil : valueParts.joined(separator: ", ")

        view.shouldGroupAccessibilityChildren = shared.group

        if shared.role == .none {
            view.isAccessibilityElement = false
        } else if effectiveLabel != nil || !traits.isEmpty {
            if (!isContainer && !(view is PerigeeContainerView)) || shared.label != nil || shared.role != .auto {
                view.isAccessibilityElement = true
            } else {
                view.isAccessibilityElement = false
            }
        } else if isContainer || (view is PerigeeContainerView) {
            view.isAccessibilityElement = false
        }
        view.accessibilityTraits = traits

        if shared.live != .off, let announcement = shared.label ?? shared.value, !announcement.isEmpty {
            if node.lastAnnouncedLiveText != announcement {
                node.lastAnnouncedLiveText = announcement
                UIAccessibility.post(notification: .announcement, argument: announcement)
            }
        }
    }
}

/// Retained UIKit node store with two-phase stage/commit and direct Taffy `UIView.frame` placement.
public final class UIKitNodeStore {
    private static let signposter = OSSignposter(subsystem: "dev.perigee.uikit", category: "render")

    private let components: [AnyUIKitComponentBinding]
    private var nodes: [UInt64: UIKitNode] = [:]
    public private(set) var roots: [UIKitNode] = []
    public private(set) var revision: UInt64 = 0
    public private(set) var palette: UIKitPalette?
    public private(set) var surroundings: UIKitSurroundings?

    /// Root container `UIView` hosting all top-level rendered node views.
    public let rootView: UIView

    /// Diagnostic counters verifying zero layout passes on palette-only switches.
    public private(set) var layoutApplyCount: Int = 0
    public private(set) var appearanceOnlyCount: Int = 0

    public init(components: [AnyUIKitComponentBinding], rootView: UIView = UIView()) {
        self.components = components
        self.rootView = rootView
    }

    /// Converts a start-relative Taffy `PxRect` into a physical UIKit `CGRect` in points.
    /// Right-to-left mirroring happens exactly once here against `parentWidthPx`.
    public static func resolveFrame(
        rect: PxRect,
        parentWidthPx: Int32,
        scale: CGFloat,
        rtl: Bool
    ) -> CGRect {
        let safeScale = max(1.0, scale)
        let w = max(0, rect.width)
        let h = max(0, rect.height)
        let physicalX = rtl ? (parentWidthPx - rect.left - w) : rect.left
        return CGRect(
            x: CGFloat(physicalX) / safeScale,
            y: CGFloat(rect.top) / safeScale,
            width: CGFloat(w) / safeScale,
            height: CGFloat(h) / safeScale
        )
    }

    private static func childContainerWidthPx(for node: UIKitNode, place: NodePlace? = nil, scale: CGFloat) -> Int32 {
        let p = place ?? node.place
        if node.view is PerigeeDialogView {
            return PerigeeDialogView.contentWidthPx(viewportWidthPx: p.rect.width, scale: scale)
        }
        return max(p.rect.width, p.content?.width ?? 0)
    }

    /// Whether a node carries a theme of its own.
    private static func themesNothing(_ shared: SharedProps) -> Bool {
        shared.scopes.isEmpty && shared.motion.springs.isEmpty
    }

    /// Containers with a branch that expands or collapses, whose other children glide out of its way.
    private var gliding: [UInt64: MotionSpring] = [:]
    /// New nodes that animate in as soon as they have a view.
    private var entering: Set<UInt64> = []

    /// Notes the branches that arrive with motion, and lets the ones that leave go with a picture of
    /// their own. Comes before any view changes. A snapshot only restores, so it has none of either.
    private func preparePresence(_ staged: Staged, connected: [UIKitNode], surroundings: UIKitSurroundings) {
        gliding.removeAll()
        entering.removeAll()
        guard !staged.isSnapshot else { return }
        var directions: [UInt64: SwapDirection] = [:]
        for node in connected where node.shared.motion.enter != .none {
            entering.insert(node.id)
            directions[node.parent] = directions[node.parent] ?? node.shared.motion.swapDirection
            if node.shared.motion.enter == .expand, let motion = nodes[node.parent]?.theme.motion {
                gliding[node.parent] = motion.presence(.expand, node.shared.motion.presenceSpec)
            }
        }
        for id in staged.removed {
            // What was inside a branch leaves with its picture.
            guard let node = nodes[id], node.shared.motion.exit != .none,
                  !staged.removed.contains(node.parent), let view = node.view
            else { continue }
            let motion = node.theme.motion
            ExitSnapshot.start(
                view,
                shared: node.shared,
                scheme: motion,
                displayScale: Double(surroundings.displayScale),
                rtl: surroundings.environment.rtl,
                direction: directions[node.parent] ?? .none
            )
            if node.shared.motion.exit == .expand {
                gliding[node.parent] = motion.presence(.expand, node.shared.motion.presenceSpec)
            }
        }
    }

    private static func applyFrame(_ targetFrame: CGRect, to view: UIView) {
        if view.transform == .identity {
            if view.frame != targetFrame {
                view.frame = targetFrame
            }
        } else {
            let newBounds = CGRect(origin: .zero, size: targetFrame.size)
            let newCenter = CGPoint(x: targetFrame.midX, y: targetFrame.midY)
            if view.bounds != newBounds {
                view.bounds = newBounds
            }
            if view.center != newCenter {
                view.center = newCenter
            }
        }
    }

    public subscript(id: UInt64) -> UIKitNode? {
        nodes[id]
    }

    public var count: Int { nodes.count }

    public func resetDiagnostics() {
        layoutApplyCount = 0
        appearanceOnlyCount = 0
    }

    final class Draft {
        let id: UInt64
        let binding: AnyUIKitComponentBinding
        let node: UIKitNode?
        var props: Any
        var shared: SharedProps
        var children: [UInt64]?
        var handlers: Binding
        var place: NodePlace
        var parent: UInt64?
        var propsChanged: Bool = false

        init(id: UInt64, binding: AnyUIKitComponentBinding, node: UIKitNode?) {
            self.id = id
            self.binding = binding
            self.node = node
            self.props = node?.props ?? binding.initialProps
            self.shared = node?.shared ?? SharedProps()
            self.children = nil
            self.handlers = node?.handlers ?? .none
            self.place = node?.place ?? NodePlace(rect: .zero)
            self.parent = node?.parent
        }
    }

    final class Staged {
        private let components: [AnyUIKitComponentBinding]
        private let base: [UInt64: UIKitNode]
        private let known: [UInt64: UIKitNode]
        private let currentRoots: [UIKitNode]
        let isSnapshot: Bool

        var draftOrder: [UInt64] = []
        var drafts: [UInt64: Draft] = [:]
        var placeOnly: [UInt64: NodePlace] = [:]
        var shiftOps: [(parent: UInt64, start: Int, count: Int, dx: Int32, dy: Int32)] = []
        var removed: Set<UInt64> = []
        var rootIds: [UInt64]?

        init(
            components: [AnyUIKitComponentBinding],
            base: [UInt64: UIKitNode],
            known: [UInt64: UIKitNode],
            currentRoots: [UIKitNode],
            isSnapshot: Bool,
            expectedCapacity: Int = 16
        ) {
            self.components = components
            self.base = base
            self.known = known
            self.currentRoots = currentRoots
            self.isSnapshot = isSnapshot
            self.rootIds = isSnapshot ? [] : nil
            if isSnapshot {
                self.draftOrder.reserveCapacity(expectedCapacity)
                self.drafts.reserveCapacity(expectedCapacity)
            }
        }

        private func topList() -> [UInt64] {
            if let existing = rootIds { return existing }
            let list = currentRoots.map(\.id)
            rootIds = list
            return list
        }

        private func setTopList(_ list: [UInt64]) {
            rootIds = list
        }

        private func draft(_ id: UInt64) throws -> Draft {
            if let existing = drafts[id] { return existing }
            guard let node = base[id], !removed.contains(id) else {
                throw Refusal.gap("no node \(id)")
            }
            let d = Draft(id: id, binding: node.binding, node: node)
            if let pendingPlace = placeOnly.removeValue(forKey: id) {
                d.place = pendingPlace
            }
            draftOrder.append(id)
            drafts[id] = d
            return d
        }

        private func parentOf(_ id: UInt64) throws -> UInt64? {
            if let d = drafts[id] { return d.parent }
            guard let node = base[id], !removed.contains(id) else {
                throw Refusal.gap("no node \(id)")
            }
            return node.parent
        }

        private func childrenOf(_ parent: UInt64) throws -> [UInt64] {
            if parent == perigeeSurfaceRootId {
                return topList()
            }
            let d = try draft(parent)
            if let existing = d.children { return existing }
            let kids = d.node?.children.map(\.id) ?? []
            d.children = kids
            return kids
        }

        private func setChildren(_ kids: [UInt64], of parent: UInt64) throws {
            if parent == perigeeSurfaceRootId {
                setTopList(kids)
            } else {
                let d = try draft(parent)
                d.children = kids
            }
        }

        @discardableResult
        private func create(id: UInt64, kind: UInt16) throws -> Draft {
            let index = Int(kind) - 1
            guard index >= 0 && index < components.count else {
                throw Refusal.incompatible("unknown component #\(kind)")
            }
            let binding = components[index]
            if id == perigeeSurfaceRootId || drafts[id] != nil || (base[id] != nil && !removed.contains(id)) {
                throw Refusal.gap("node \(id) is already there")
            }
            let reused = known[id].flatMap { $0.binding === binding ? $0 : nil }
            let d = Draft(id: id, binding: binding, node: reused)
            d.parent = nil
            if let reused {
                d.props = binding.initialProps
                d.shared = SharedProps()
                if !reused.children.isEmpty {
                    d.children = []
                }
            }
            removed.remove(id)
            draftOrder.append(id)
            drafts[id] = d
            return d
        }

        private func currentChildCount(of parent: UInt64) throws -> Int {
            if parent == perigeeSurfaceRootId {
                return rootIds?.count ?? currentRoots.count
            }
            if let d = drafts[parent] {
                return d.children?.count ?? d.node?.children.count ?? 0
            }
            guard let node = base[parent], !removed.contains(parent) else {
                throw Refusal.gap("no node \(parent)")
            }
            return node.children.count
        }

        private func setTextProp(_ d: Draft, propId: UInt16, text: String) throws {
            let value = PropValue.string(text)
            do {
                if propId < SharedProps.first {
                    d.props = try d.binding.setProp(d.props, id: propId, value: value)
                    d.propsChanged = true
                } else {
                    d.shared = try d.shared.setting(propId, to: value)
                }
            } catch let error as SchemaError {
                throw Refusal.incompatible("node \(d.id): \(error)")
            }
        }

        private func setProps(_ d: Draft, _ props: PropSet) throws {
            for (propId, value) in props {
                do {
                    if propId < SharedProps.first {
                        d.props = try d.binding.setProp(d.props, id: propId, value: value)
                        d.propsChanged = true
                    } else {
                        d.shared = try d.shared.setting(propId, to: value)
                    }
                } catch let error as SchemaError {
                    throw Refusal.incompatible("node \(d.id): \(error)")
                }
            }
        }

        private func insert(_ d: Draft, parent: UInt64, index: Int32) throws {
            if d.parent != nil {
                throw Refusal.gap("node \(d.id) already has a place")
            }
            var above = parent
            while above != perigeeSurfaceRootId {
                if above == d.id {
                    throw Refusal.gap("node \(above) would contain itself")
                }
                guard let nextParent = try parentOf(above) else { break }
                above = nextParent
            }
            var siblings = try childrenOf(parent)
            let idx = Int(index)
            guard idx >= 0 && idx <= siblings.count else {
                throw Refusal.gap("no place \(index) in node \(parent)")
            }
            siblings.insert(d.id, at: idx)
            try setChildren(siblings, of: parent)
            d.parent = parent
        }

        private func detach(_ d: Draft) throws {
            guard let parent = d.parent else {
                throw Refusal.gap("node \(d.id) has no place")
            }
            var siblings = try childrenOf(parent)
            if let pos = siblings.firstIndex(of: d.id) {
                siblings.remove(at: pos)
            }
            try setChildren(siblings, of: parent)
            d.parent = nil
        }

        private func isNoOpMove(_ d: Draft, parent: UInt64, index: Int32) -> Bool {
            guard d.parent == parent else { return false }
            let idx = Int(index)
            if parent == perigeeSurfaceRootId {
                if let current = rootIds {
                    return idx >= 0 && idx < current.count && current[idx] == d.id
                }
                return idx >= 0 && idx < currentRoots.count && currentRoots[idx].id == d.id
            }
            if let parentDraft = drafts[parent], let current = parentDraft.children {
                return idx >= 0 && idx < current.count && current[idx] == d.id
            }
            let existing = (drafts[parent]?.node ?? base[parent])?.children ?? []
            return idx >= 0 && idx < existing.count && existing[idx].id == d.id
        }

        func apply(_ op: Op) throws {
            switch op {
            case let .create(id, kind):
                try create(id: id, kind: kind)
            case let .set(id, props):
                try setProps(try draft(id), props)
            case let .setText(id, propId, text):
                try setTextProp(try draft(id), propId: propId, text: text)
            case let .reset(id, propId):
                let d = try draft(id)
                do {
                    if propId < SharedProps.first {
                        d.props = try d.binding.resetProp(d.props, id: propId)
                        d.propsChanged = true
                    } else {
                        d.shared = try d.shared.resetting(propId)
                    }
                } catch let error as SchemaError {
                    throw Refusal.incompatible("node \(id): \(error)")
                }
            case let .insert(id, parent, index):
                try insert(try draft(id), parent: parent, index: index)
            case let .move(id, parent, index):
                let d = try draft(id)
                if !isNoOpMove(d, parent: parent, index: index) {
                    try detach(d)
                    try insert(d, parent: parent, index: index)
                }
            case let .remove(id):
                try detach(try draft(id))
                var doomed: [UInt64] = [id]
                while let target = doomed.popLast() {
                    placeOnly.removeValue(forKey: target)
                    if let existing = drafts.removeValue(forKey: target) {
                        if let kids = existing.children {
                            doomed.append(contentsOf: kids)
                        } else if let existingNode = existing.node {
                            doomed.append(contentsOf: existingNode.children.map(\.id))
                        }
                    } else if let baseNode = base[target] {
                        doomed.append(contentsOf: baseNode.children.map(\.id))
                    }
                    removed.insert(target)
                }
            case let .bind(id, binding):
                let d = try draft(id)
                if binding.generation <= d.handlers.generation {
                    throw Refusal.gap("node \(id) has newer handlers")
                }
                d.handlers = binding
            case let .place(id, rect, content, measureRev):
                let nextPlace = NodePlace(rect: rect, content: content, measureRev: measureRev)
                if let existingDraft = drafts[id] {
                    existingDraft.place = nextPlace
                } else {
                    guard let existingNode = base[id], !removed.contains(id) else {
                        throw Refusal.gap("no node \(id)")
                    }
                    if existingNode.place != nextPlace {
                        placeOnly[id] = nextPlace
                    } else {
                        placeOnly.removeValue(forKey: id)
                    }
                }
            case let .shiftChildren(parent, start, count, dx, dy):
                let total = try currentChildCount(of: parent)
                let s = Int(start)
                let c = Int(count)
                guard s >= 0 && c >= 0 && s + c <= total else {
                    throw Refusal.gap("shift range \(s)..<\(s + c) out of bounds for \(parent)")
                }
                if dx != 0 || dy != 0 {
                    shiftOps.append((parent: parent, start: s, count: c, dx: dx, dy: dy))
                }
            }
        }

        func fill(_ records: [NodeRecord]) throws {
            for record in records {
                let d = try create(id: record.id, kind: record.kind)
                try setProps(d, record.props)
                d.handlers = record.binding
                d.place = NodePlace(rect: record.rect, content: record.content, measureRev: record.measureRev)
                let parent = record.parent ?? perigeeSurfaceRootId
                let siblings = try childrenOf(parent)
                try insert(d, parent: parent, index: Int32(siblings.count))
            }
            for id in known.keys where drafts[id] == nil {
                removed.insert(id)
            }
        }

        func finish() throws {
            for id in draftOrder {
                guard let d = drafts[id] else { continue }
                if d.parent == nil {
                    throw Refusal.gap("node \(d.id) has no place")
                }
            }
        }
    }

    struct Changes {
        let connected: [UIKitNode]
        let reset: [UIKitNode]
        let disconnected: [UIKitNode]
    }

    private var hasThemeScopes: Bool = false
    /// Detached views kept for reuse, per control, up to its `recycleLimit`.
    private var recyclePools: [ObjectIdentifier: [UIView]] = [:]

    private func recycleDisconnectedViews(_ disconnected: [UIKitNode]) {
        for old in disconnected {
            guard let view = old.view else { continue }
            UIKitMotion.clear(view)
            let binding = old.binding
            guard binding.recycleLimit > 0 else { continue }
            let key = ObjectIdentifier(binding)
            guard recyclePools[key, default: []].count < binding.recycleLimit else { continue }
            view.removeFromSuperview()
            guard binding.recycleView(view) else { continue }
            recyclePools[key, default: []].append(view)
            old.view = nil
        }
    }

    private func acquireView(for node: UIKitNode) -> UIView {
        let key = ObjectIdentifier(node.binding)
        if let pooled = recyclePools[key]?.popLast() {
            return pooled
        }
        return node.binding.makeView(for: node)
    }

    /// Validates an entire message and prepares mutations without altering the visible view tree.
    func stage(_ message: ToRenderer) throws -> Staged {
        let staged: Staged
        switch message {
        case let .batch(batch):
            if batch.base != revision {
                throw Refusal.gap("builds on \(batch.base), but \(revision) is here")
            }
            staged = Staged(
                components: components,
                base: nodes,
                known: [:],
                currentRoots: roots,
                isSnapshot: false,
                expectedCapacity: batch.ops.count
            )
            for op in batch.ops {
                try staged.apply(op)
            }
        case let .snapshot(snapshot):
            staged = Staged(
                components: components,
                base: [:],
                known: nodes,
                currentRoots: roots,
                isSnapshot: true,
                expectedCapacity: snapshot.nodes.count
            )
            try staged.fill(snapshot.nodes)
        }
        try staged.finish()
        return staged
    }

    /// Paints the current tree without consuming a protocol revision or changing geometry.
    func repaint(_ surroundings: UIKitSurroundings) {
        self.surroundings = surroundings
        guard palette != surroundings.palette else { return }
        palette = surroundings.palette
        let rootTheme = Self.rootTheme(surroundings)
        applyAppearanceOnlyTree(roots, parentTheme: rootTheme, surroundings: surroundings)
        appearanceOnlyCount += 1
    }

    func commit(
        _ staged: Staged,
        revision: UInt64,
        envRev: UInt64,
        surroundings: UIKitSurroundings,
        link: SurfaceLink
    ) -> Changes {
        let applyID = Self.signposter.makeSignpostID()
        let applyState = Self.signposter.beginInterval("perigee.apply", id: applyID, "rev=\(revision)")
        defer { Self.signposter.endInterval("perigee.apply", applyState) }

        let prevSurroundings = self.surroundings
        let nextRootIds = staged.rootIds ?? roots.map(\.id)
        let nextDisplayScale: CGFloat
        if let firstRoot = nextRootIds.first {
            let raw = (staged.drafts[firstRoot]?.shared ?? nodes[firstRoot]?.shared)?.displayScale ?? 1.0
            nextDisplayScale = raw.isFinite && raw > 0 ? max(0.5, min(3.0, CGFloat(raw))) : 1.0
        } else {
            nextDisplayScale = 1.0
        }
        let effectiveSurroundings = surroundings.withDisplayScale(nextDisplayScale)
        let paletteChanged = self.palette != effectiveSurroundings.palette
        let scaleChanged = prevSurroundings.map {
            $0.environment.density != effectiveSurroundings.environment.density
                || $0.displayScale != effectiveSurroundings.displayScale
        } ?? false
        let fontChanged = prevSurroundings.map {
            $0.environment.fontScale != effectiveSurroundings.environment.fontScale
                || $0.environment.fontRevision != effectiveSurroundings.environment.fontRevision
                || $0.environment.locale != effectiveSurroundings.environment.locale
                || $0.traitCollection.preferredContentSizeCategory != effectiveSurroundings.traitCollection.preferredContentSizeCategory
                || $0.textPort !== effectiveSurroundings.textPort
        } ?? false
        let rtlChanged = prevSurroundings.map { $0.environment.rtl != effectiveSurroundings.environment.rtl } ?? false
        let rootSizeChanged = prevSurroundings.map {
            $0.environment.width != effectiveSurroundings.environment.width
                || $0.environment.height != effectiveSurroundings.environment.height
        } ?? false
        let metricsChanged = prevSurroundings.map { $0.environment.metrics != effectiveSurroundings.environment.metrics } ?? false
        let environmentNeedsRefresh = scaleChanged || fontChanged || rtlChanged || rootSizeChanged || metricsChanged
        let isPaletteOnly = !staged.isSnapshot
            && staged.drafts.isEmpty
            && staged.placeOnly.isEmpty
            && staged.shiftOps.isEmpty
            && staged.removed.isEmpty
            && staged.rootIds == nil
            && !environmentNeedsRefresh

        if isPaletteOnly {
            repaint(effectiveSurroundings)
            self.revision = revision
            return Changes(connected: [], reset: [], disconnected: [])
        }

        var created: [UInt64: UIKitNode] = [:]
        var connected: [UIKitNode] = []
        var disconnected: [UIKitNode] = []
        var resetNodes: [UIKitNode] = []

        for id in staged.removed {
            if let old = nodes[id] {
                disconnected.append(old)
            }
        }

        let rootTheme = Self.rootTheme(effectiveSurroundings)

        for id in staged.draftOrder {
            guard let draft = staged.drafts[id], draft.node == nil else { continue }
            if let old = nodes[draft.id] {
                disconnected.append(old)
            }
            let node = UIKitNode(
                id: draft.id,
                binding: draft.binding,
                props: draft.props,
                shared: draft.shared,
                children: [],
                emitter: UIKitEmitter(link: link, node: draft.id, binding: draft.handlers),
                place: draft.place,
                surroundings: effectiveSurroundings,
                theme: rootTheme
            )
            node.handlers = draft.handlers
            node.measureLink = link
            node.measureEnvRev = envRev
            node.lastMeasureRev = draft.place.measureRev
            node.measureSeq = 0
            created[draft.id] = node
            connected.append(node)
        }

        func resolveNode(_ id: UInt64) -> UIKitNode {
            if let n = created[id] { return n }
            return nodes[id]!
        }

        var fullUpdateSet: Set<UInt64> = []
        var frameOnlySet: Set<UInt64> = []
        var resizedParents: Set<UInt64> = []
        var childrenChangedParents: Set<UInt64> = []
        if staged.isSnapshot {
            childrenChangedParents.insert(perigeeSurfaceRootId)
        }
        var anyScopeTouched = false

        for id in staged.draftOrder {
            guard let draft = staged.drafts[id] else { continue }
            let node = draft.node ?? created[draft.id]!
            let isNew = (draft.node == nil)
            let prevChildren = node.children
            let nextChildren: [UIKitNode]
            var childrenChanged = isNew
            if let childIds = draft.children {
                nextChildren = childIds.map(resolveNode)
                if nextChildren.count != prevChildren.count || zip(nextChildren, prevChildren).contains(where: { $0 !== $1 }) {
                    childrenChanged = true
                }
            } else {
                nextChildren = prevChildren
            }
            if childrenChanged {
                childrenChangedParents.insert(node.id)
            }

            let emitter: UIKitEmitter
            let emitterChanged: Bool
            if draft.handlers == node.handlers && node.measureLink === link {
                emitter = node.emitter
                emitterChanged = false
            } else {
                emitter = UIKitEmitter(link: link, node: draft.id, binding: draft.handlers)
                emitterChanged = true
            }

            let sizeOrContentChanged: Bool
            if !isNew {
                let prevChildWidth = Self.childContainerWidthPx(for: node, scale: surroundings.scale)
                let nextChildWidth = Self.childContainerWidthPx(for: node, place: draft.place, scale: surroundings.scale)
                if surroundings.environment.rtl && prevChildWidth != nextChildWidth {
                    resizedParents.insert(node.id)
                }
                let sizeDiff = prevChildWidth != nextChildWidth
                    || node.place.rect.width != draft.place.rect.width
                    || node.place.rect.height != draft.place.rect.height
                    || node.place.content != draft.place.content
                sizeOrContentChanged = sizeDiff || node.place.measureRev != draft.place.measureRev
            } else {
                sizeOrContentChanged = true
            }

            if !Self.themesNothing(draft.shared) || !Self.themesNothing(node.shared) {
                hasThemeScopes = true
                anyScopeTouched = true
            }

            let placeChanged = isNew || node.place != draft.place
            let sharedChanged = isNew || node.shared != draft.shared
            // Drafts created solely by `Op.Move` on an already-placed node only change their parent's
            // child order and their own frame, not their props/shared/emitter/size.
            node.props = draft.props
            node.shared = draft.shared
            node.children = nextChildren
            node.emitter = emitter
            node.place = draft.place
            node.surroundings = effectiveSurroundings
            node.parent = draft.parent ?? perigeeSurfaceRootId

            if node.measureLink !== link || node.lastMeasureRev != draft.place.measureRev {
                node.measureLink = link
                node.measureEnvRev = envRev
                node.lastMeasureRev = draft.place.measureRev
                node.measureSeq = 0
            }
            if node.handlers.generation != draft.handlers.generation {
                if draft.node != nil {
                    resetNodes.append(node)
                }
                node.handlers = draft.handlers
            }
            if isNew || draft.propsChanged || sharedChanged || sizeOrContentChanged || childrenChanged {
                fullUpdateSet.insert(node.id)
            } else if emitterChanged {
                if let view = node.view, node.binding.updateEmitter(view, for: node) {
                    if placeChanged {
                        frameOnlySet.insert(node.id)
                    }
                } else {
                    fullUpdateSet.insert(node.id)
                }
            } else if placeChanged {
                frameOnlySet.insert(node.id)
            }
        }

        // Apply place-only updates without Draft overhead.
        if !staged.placeOnly.isEmpty {
            for (id, nextPlace) in staged.placeOnly {
                guard let node = nodes[id] else { continue }
                let prevChildWidth = Self.childContainerWidthPx(for: node, scale: effectiveSurroundings.scale)
                let nextChildWidth = Self.childContainerWidthPx(for: node, place: nextPlace, scale: effectiveSurroundings.scale)
                if effectiveSurroundings.environment.rtl && prevChildWidth != nextChildWidth {
                    resizedParents.insert(id)
                }
                let sizeDiff = prevChildWidth != nextChildWidth
                    || node.place.rect.width != nextPlace.rect.width
                    || node.place.rect.height != nextPlace.rect.height
                    || node.place.content != nextPlace.content
                let sizeOrContentChanged = sizeDiff || node.place.measureRev != nextPlace.measureRev
                node.place = nextPlace
                node.surroundings = effectiveSurroundings
                if node.measureLink !== link || node.lastMeasureRev != nextPlace.measureRev {
                    node.measureLink = link
                    node.measureEnvRev = envRev
                    node.lastMeasureRev = nextPlace.measureRev
                    node.measureSeq = 0
                }
                if sizeOrContentChanged {
                    fullUpdateSet.insert(id)
                } else {
                    frameOnlySet.insert(id)
                }
            }
        }

        if let rootIds = staged.rootIds {
            let nextRoots = rootIds.map(resolveNode)
            if nextRoots.count != roots.count || zip(nextRoots, roots).contains(where: { $0 !== $1 }) {
                childrenChangedParents.insert(perigeeSurfaceRootId)
            }
            roots = nextRoots
        }

        preparePresence(staged, connected: connected, surroundings: effectiveSurroundings)

        if staged.isSnapshot {
            var next: [UInt64: UIKitNode] = [:]
            next.reserveCapacity(staged.drafts.count)
            for id in staged.draftOrder {
                guard let draft = staged.drafts[id] else { continue }
                next[draft.id] = draft.node ?? created[draft.id]!
            }
            nodes = next
        } else {
            for id in staged.removed {
                nodes.removeValue(forKey: id)
            }
            for (id, node) in created {
                nodes[id] = node
            }
        }
        if !disconnected.isEmpty {
            recycleDisconnectedViews(disconnected)
        }

        self.palette = effectiveSurroundings.palette
        self.surroundings = effectiveSurroundings
        self.revision = revision

        // Apply layout and retained UIView synchronization.
        let layoutID = Self.signposter.makeSignpostID()
        let layoutState = Self.signposter.beginInterval("perigee.layout", id: layoutID, "rev=\(revision)")
        defer { Self.signposter.endInterval("perigee.layout", layoutState) }

        let forceFullRefresh = scaleChanged || fontChanged || rtlChanged || metricsChanged || staged.isSnapshot || anyScopeTouched

        // Apply `Op.shiftChildren` in place without allocating Drafts or traversing shifted subtrees!
        if !staged.shiftOps.isEmpty {
            let scale = effectiveSurroundings.scale
            let rtl = effectiveSurroundings.environment.rtl
            let directFrameShift = !rtl && !forceFullRefresh && !paletteChanged && !rootSizeChanged
            for op in staged.shiftOps {
                let kids: [UIKitNode] = (op.parent == perigeeSurfaceRootId)
                    ? roots
                    : (nodes[op.parent]?.children ?? [])
                let end = min(op.start + op.count, kids.count)
                let dxPt = CGFloat(op.dx) / scale
                let dyPt = CGFloat(op.dy) / scale
                for i in op.start..<end {
                    let child = kids[i]
                    let prev = child.place
                    let r = prev.rect
                    child.place = NodePlace(
                        rect: PxRect(x: r.x + op.dx, y: r.y + op.dy, width: r.width, height: r.height),
                        content: prev.content,
                        measureRev: prev.measureRev
                    )
                    child.surroundings = effectiveSurroundings
                    if directFrameShift, let view = child.view {
                        let shifted = UIKitMotion.place(of: view).offsetBy(dx: dxPt, dy: dyPt)
                        if move(child, view, to: shifted, parentId: op.parent, theme: child.theme, rtl: rtl) {
                            continue
                        }
                        if view.transform == .identity {
                            var f = view.frame
                            f.origin.x += dxPt
                            f.origin.y += dyPt
                            view.frame = f
                        } else {
                            var c = view.center
                            c.x += dxPt
                            c.y += dyPt
                            view.center = c
                        }
                    } else {
                        frameOnlySet.insert(child.id)
                    }
                }
                // Notify enclosing PerigeeChildSyncAware (e.g. PerigeeScrollView) so shifted views
                // moving into the viewport flush deferred text display immediately.
                if op.parent != perigeeSurfaceRootId {
                    var anc: UInt64 = op.parent
                    while anc != perigeeSurfaceRootId {
                        if let ancNode = nodes[anc], ancNode.view is PerigeeChildSyncAware {
                            fullUpdateSet.insert(anc)
                            break
                        }
                        anc = nodes[anc]?.parent ?? perigeeSurfaceRootId
                    }
                }
            }
        }

        // Build ancestor set so incremental batches skip clean subtrees completely instead of
        // walking all 600+ nodes on every single-card edit!
        var dirtyAncestors: Set<UInt64> = []
        if !forceFullRefresh && !paletteChanged && !rootSizeChanged && !hasThemeScopes {
            func markAncestors(_ startId: UInt64) {
                var current = nodes[startId]?.parent ?? perigeeSurfaceRootId
                while current != perigeeSurfaceRootId {
                    if !dirtyAncestors.insert(current).inserted { break }
                    current = nodes[current]?.parent ?? perigeeSurfaceRootId
                }
            }
            for id in fullUpdateSet { markAncestors(id) }
            for id in frameOnlySet { markAncestors(id) }
            for id in childrenChangedParents where id != perigeeSurfaceRootId {
                dirtyAncestors.insert(id)
                markAncestors(id)
            }
        }

        syncViews(
            parentView: rootView,
            parentId: perigeeSurfaceRootId,
            nodes: roots,
            parentWidthPx: effectiveSurroundings.environment.width,
            parentTheme: rootTheme,
            surroundings: effectiveSurroundings,
            forceAppearance: paletteChanged,
            forceFullRefresh: forceFullRefresh,
            parentSizeChanged: rootSizeChanged,
            fullUpdateSet: fullUpdateSet,
            frameOnlySet: frameOnlySet,
            resizedParents: resizedParents,
            childrenChangedParents: childrenChangedParents,
            dirtyAncestors: dirtyAncestors,
            canSkipCleanSubtrees: !forceFullRefresh && !paletteChanged && !rootSizeChanged && !hasThemeScopes
        )
        layoutApplyCount += 1

        return Changes(connected: connected, reset: resetNodes, disconnected: disconnected)
    }

    private static func rootTheme(_ surroundings: UIKitSurroundings) -> UIKitTheme {
        UIKitTheme(palette: surroundings.palette, motion: MotionScheme(reduced: surroundings.environment.reducedMotion))
    }

    private func applyAppearanceOnlyTree(
        _ list: [UIKitNode],
        parentTheme: UIKitTheme,
        surroundings: UIKitSurroundings
    ) {
        for node in list {
            let nodeTheme = Self.themesNothing(node.shared) ? parentTheme : parentTheme.nested(node.shared)
            node.theme = nodeTheme
            node.surroundings = surroundings
            if let view = node.view {
                SharedViewStyle.applyAppearanceOnly(to: view, shared: node.shared, theme: nodeTheme)
                node.binding.updateAppearance(view, for: node)
            }
            applyAppearanceOnlyTree(node.children, parentTheme: nodeTheme, surroundings: surroundings)
        }
    }

    private func syncViews(
        parentView: UIView,
        parentId: UInt64,
        nodes list: [UIKitNode],
        parentWidthPx: Int32,
        parentTheme: UIKitTheme,
        surroundings: UIKitSurroundings,
        forceAppearance: Bool,
        forceFullRefresh: Bool,
        parentSizeChanged: Bool,
        fullUpdateSet: Set<UInt64>,
        frameOnlySet: Set<UInt64>,
        resizedParents: Set<UInt64>,
        childrenChangedParents: Set<UInt64>,
        dirtyAncestors: Set<UInt64>,
        canSkipCleanSubtrees: Bool
    ) {
        let scale = surroundings.scale
        let rtl = surroundings.environment.rtl
        let syncHierarchy = childrenChangedParents.contains(parentId)
        var desiredSubviews: [UIView] = []
        if syncHierarchy {
            desiredSubviews.reserveCapacity(list.count)
        }

        for node in list {
            let isNew = (node.view == nil)
            let isFullUpdate = isNew || fullUpdateSet.contains(node.id) || forceFullRefresh || parentSizeChanged
            let isFrameOnly = !isFullUpdate && frameOnlySet.contains(node.id)
            let hasDirtyDescendants = !canSkipCleanSubtrees || isNew || dirtyAncestors.contains(node.id) || resizedParents.contains(node.id) || childrenChangedParents.contains(node.id)

            if !isFullUpdate && !isFrameOnly && !forceAppearance && !hasDirtyDescendants {
                if syncHierarchy, let existing = node.view {
                    desiredSubviews.append(existing)
                }
                continue
            }

            let nodeTheme = Self.themesNothing(node.shared) ? parentTheme : parentTheme.nested(node.shared)
            node.theme = nodeTheme
            node.surroundings = surroundings

            let view: UIView
            if let existing = node.view {
                view = existing
            } else {
                let created = acquireView(for: node)
                created.translatesAutoresizingMaskIntoConstraints = true
                node.view = created
                view = created
            }

            if isFullUpdate {
                // Direct Taffy frame placement with single-pass RTL mirroring — zero Auto Layout pass.
                // Apply frame before decoration so cornerRadius clamps against the node's final bounds.
                let targetFrame = Self.resolveFrame(
                    rect: node.place.rect,
                    parentWidthPx: parentWidthPx,
                    scale: scale,
                    rtl: rtl
                )
                // A new parent width is a rotation or a resize, which moves everything at once.
                let jumps = isNew || forceFullRefresh || parentSizeChanged
                if !move(node, view, to: targetFrame, parentId: parentId, theme: nodeTheme, rtl: rtl, jumps: jumps) {
                    Self.applyFrame(targetFrame, to: view)
                }
                SharedViewStyle.applyDecoration(
                    to: view,
                    shared: node.shared,
                    theme: nodeTheme,
                    scale: scale,
                    displayScale: surroundings.displayScale
                )
                node.binding.updateView(view, for: node)
                if isNew, entering.contains(node.id) {
                    UIKitMotion.enter(
                        view,
                        shared: node.shared,
                        scheme: nodeTheme.motion,
                        displayScale: Double(surroundings.displayScale),
                        rtl: rtl
                    )
                }
            } else if isFrameOnly {
                // Position-only Op.Place shift: only update frame — skip decoration, a11y, and view re-bind!
                let targetFrame = Self.resolveFrame(
                    rect: node.place.rect,
                    parentWidthPx: parentWidthPx,
                    scale: scale,
                    rtl: rtl
                )
                if !move(node, view, to: targetFrame, parentId: parentId, theme: nodeTheme, rtl: rtl) {
                    Self.applyFrame(targetFrame, to: view)
                }
            } else if forceAppearance {
                SharedViewStyle.applyAppearanceOnly(to: view, shared: node.shared, theme: nodeTheme)
                node.binding.updateAppearance(view, for: node)
            }

            if syncHierarchy {
                desiredSubviews.append(view)
            }

            let needsChildSync = hasDirtyDescendants || (!node.children.isEmpty && !canSkipCleanSubtrees)
            if needsChildSync {
                let container = node.binding.childContainer(for: view)
                syncViews(
                    parentView: container,
                    parentId: node.id,
                    nodes: node.children,
                    parentWidthPx: Self.childContainerWidthPx(for: node, scale: scale),
                    parentTheme: nodeTheme,
                    surroundings: surroundings,
                    forceAppearance: forceAppearance,
                    forceFullRefresh: forceFullRefresh,
                    parentSizeChanged: resizedParents.contains(node.id),
                    fullUpdateSet: fullUpdateSet,
                    frameOnlySet: frameOnlySet,
                    resizedParents: resizedParents,
                    childrenChangedParents: childrenChangedParents,
                    dirtyAncestors: dirtyAncestors,
                    canSkipCleanSubtrees: canSkipCleanSubtrees && !resizedParents.contains(node.id)
                )
            }
            if (needsChildSync || isFullUpdate), let aware = view as? PerigeeChildSyncAware {
                aware.didSyncChildren(for: node)
            }
        }

        if syncHierarchy {
            Self.reconcileSubviews(parentView: parentView, desired: desiredSubviews)
        }
    }

    /// Moves a view that was already on screen with motion. Returns false when it has none.
    private func move(
        _ node: UIKitNode,
        _ view: UIView,
        to frame: CGRect,
        parentId: UInt64,
        theme: UIKitTheme,
        rtl: Bool,
        jumps: Bool = false
    ) -> Bool {
        let own = theme.motion.spring(node.shared.motion.layout)
        return UIKitMotion.move(
            view,
            to: frame,
            spring: jumps ? nil : own ?? gliding[parentId],
            // A sibling that only glides out of the way takes its new size at once.
            resizes: own != nil,
            scheme: theme.motion,
            rtl: rtl
        )
    }

    private static func reconcileSubviews(parentView: UIView, desired: [UIView]) {
        var current = parentView.subviews
        // Fast path 1: empty parent (initial mount of 200+ cards) — just append in order!
        if current.isEmpty {
            for sub in desired {
                sub.tag = perigeeManagedViewTag
                parentView.addSubview(sub)
            }
            return
        }

        // Fast path 2: same count — check identical order or pure reorder without Set allocation.
        if current.count == desired.count {
            var sameOrder = true
            var allAttachedHere = true
            for i in 0..<desired.count {
                let sub = desired[i]
                if current[i] !== sub {
                    sameOrder = false
                }
                if sub.superview !== parentView {
                    allAttachedHere = false
                    break
                }
            }
            if sameOrder {
                return
            }
            if allAttachedHere {
                // Pure reorder: maintain local Swift array so we never bridge `parentView.subviews`
                // inside the loop (eliminating O(N^2) NSArray bridging).
                for index in 0..<desired.count {
                    let sub = desired[index]
                    sub.tag = perigeeManagedViewTag
                    if current[index] !== sub {
                        if let oldIdx = current.firstIndex(where: { $0 === sub }) {
                            current.remove(at: oldIdx)
                            current.insert(sub, at: index)
                            parentView.insertSubview(sub, at: index)
                        }
                    }
                }
                return
            }
        }

        // General path: removals + insertions + reorders.
        var desiredSet: Set<ObjectIdentifier> = []
        desiredSet.reserveCapacity(desired.count)
        for sub in desired {
            desiredSet.insert(ObjectIdentifier(sub))
        }
        for sub in current {
            if !desiredSet.contains(ObjectIdentifier(sub)) && sub.tag == perigeeManagedViewTag {
                sub.removeFromSuperview()
            }
        }
        var live = parentView.subviews
        for (index, sub) in desired.enumerated() {
            sub.tag = perigeeManagedViewTag
            if sub.superview !== parentView {
                let target = min(index, live.count)
                parentView.insertSubview(sub, at: target)
                live.insert(sub, at: target)
            } else if index >= live.count || live[index] !== sub {
                if let oldIdx = live.firstIndex(where: { $0 === sub }) {
                    live.remove(at: oldIdx)
                    let target = min(index, live.count)
                    live.insert(sub, at: target)
                    parentView.insertSubview(sub, at: target)
                }
            }
        }
    }

    public func clear() -> [UIKitNode] {
        let all = Array(nodes.values)
        nodes.removeAll()
        roots.removeAll()
        recyclePools.removeAll()
        revision = 0
        palette = nil
        surroundings = nil
        return all
    }
}

internal let perigeeManagedViewTag = 0x5045_5249 // "PERI"
#endif

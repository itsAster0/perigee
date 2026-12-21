#if canImport(UIKit)
import CoreGraphics
import Foundation
import PerigeeAPI
import UIKit

// MARK: - 37. Canvas (@perigee/canvas)

/// Retained vector drawing view rendering SVG path data (`M/L/H/V/C/S/Q/T/A/Z`) with fill, stroke,
/// linear gradient, dash pattern, and `progress` (`strokeEnd`) animation.
public final class PerigeeCanvasView: UIView {
    private var props = CanvasProps()
    private var currentTheme = UIKitTheme(palette: .defaultLight)
    private let shapeLayer = CAShapeLayer()
    private let fillLayer = CAShapeLayer()
    private let gradientLayer = CAGradientLayer()

    public override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        layer.addSublayer(fillLayer)
        layer.addSublayer(gradientLayer)
        layer.addSublayer(shapeLayer)
        shapeLayer.fillColor = UIColor.clear.cgColor
        fillLayer.strokeColor = UIColor.clear.cgColor
        gradientLayer.isHidden = true
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: CanvasProps, theme: UIKitTheme, shared: SharedProps, node: UIKitNode) {
        self.props = props
        self.currentTheme = theme
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label.isEmpty ? nil : props.label,
            defaultTraits: .image
        )
        syncLayers()
    }

    func updateAppearance(theme: UIKitTheme) {
        self.currentTheme = theme
        syncLayers()
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        syncLayers()
    }

    private func syncLayers() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }

        let b = bounds
        fillLayer.frame = b
        shapeLayer.frame = b
        gradientLayer.frame = b

        guard b.width > 0, b.height > 0, !props.path.isEmpty else {
            fillLayer.path = nil
            shapeLayer.path = nil
            gradientLayer.isHidden = true
            return
        }

        let vbW = CGFloat(max(0.001, props.viewBoxW))
        let vbH = CGFloat(max(0.001, props.viewBoxH))
        let rawPath = PerigeeIcons.parseSvgCGPath(props.path, scale: 1.0)
        var transform = CGAffineTransform(scaleX: b.width / vbW, y: b.height / vbH)
        let scaledPath = rawPath.copy(using: &transform) ?? rawPath

        let hasGradient = props.gradientStart != nil && props.gradientEnd != nil
        if hasGradient, let gs = props.gradientStart, let ge = props.gradientEnd {
            let rad = props.gradientAngle * Double.pi / 180.0
            let dx = CGFloat(cos(rad)) * 0.5
            let dy = CGFloat(sin(rad)) * 0.5
            gradientLayer.startPoint = CGPoint(x: 0.5 - dx, y: 0.5 - dy)
            gradientLayer.endPoint = CGPoint(x: 0.5 + dx, y: 0.5 + dy)
            gradientLayer.colors = [currentTheme.resolve(gs).cgColor, currentTheme.resolve(ge).cgColor]
            let mask = (gradientLayer.mask as? CAShapeLayer) ?? CAShapeLayer()
            mask.frame = b
            mask.path = scaledPath
            gradientLayer.mask = mask
            gradientLayer.isHidden = false
            fillLayer.path = nil
        } else {
            gradientLayer.isHidden = true
            if let fill = props.fill {
                fillLayer.path = scaledPath
                fillLayer.fillColor = currentTheme.resolve(fill).cgColor
            } else {
                fillLayer.path = nil
            }
        }

        if let stroke = props.stroke, props.strokeWidth > 0 {
            shapeLayer.path = scaledPath
            shapeLayer.strokeColor = currentTheme.resolve(stroke).cgColor
            shapeLayer.lineWidth = CGFloat(props.strokeWidth)
            switch props.strokeCap {
            case .butt:
                shapeLayer.lineCap = .butt
                shapeLayer.lineJoin = .miter
            case .square:
                shapeLayer.lineCap = .square
                shapeLayer.lineJoin = .bevel
            case .round:
                shapeLayer.lineCap = .round
                shapeLayer.lineJoin = .round
            }
            if props.dash > 0 && props.gap > 0 {
                shapeLayer.lineDashPattern = [NSNumber(value: props.dash), NSNumber(value: props.gap)]
            } else {
                shapeLayer.lineDashPattern = nil
            }
            shapeLayer.strokeStart = 0
            shapeLayer.strokeEnd = CGFloat(max(0.0, min(1.0, props.progress)))
        } else {
            shapeLayer.path = nil
        }
    }
}

public final class CanvasUIKitBinding: UIKitComponentBinding {
    public let codec = CanvasCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["canvas", "vector"]

    public init(id: String = "@perigee/uikit-canvas", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<CanvasProps>) -> UIView {
        PerigeeCanvasView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<CanvasProps>) {
        guard let canvas = view as? PerigeeCanvasView else { return }
        canvas.configure(props: scope.props, theme: scope.theme, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<CanvasProps>) {
        guard let canvas = view as? PerigeeCanvasView else { return }
        canvas.updateAppearance(theme: scope.theme)
    }
}

// MARK: - 38. Overlay (@perigee/overlay)

/// Computes anchor-relative origin for overlay children clamped inside the host viewport.
public func resolveOverlayChildOrigin(
    parentSize: CGSize,
    childSize: CGSize,
    anchorX: CGFloat,
    anchorY: CGFloat,
    placement: OverlayPlacement
) -> CGPoint {
    let rawX: CGFloat
    let rawY: CGFloat
    switch placement {
    case .center:
        rawX = (parentSize.width - childSize.width) * 0.5
        rawY = (parentSize.height - childSize.height) * 0.5
    case .top:
        rawX = (parentSize.width - childSize.width) * 0.5
        rawY = 0
    case .bottom:
        rawX = (parentSize.width - childSize.width) * 0.5
        rawY = max(0, parentSize.height - childSize.height)
    case .anchor:
        rawX = anchorX
        rawY = anchorY
    }
    let x = max(0, min(rawX, max(0, parentSize.width - childSize.width)))
    let y = max(0, min(rawY, max(0, parentSize.height - childSize.height)))
    return CGPoint(x: x, y: y)
}

/// Retained overlay container for popovers, dropdowns, floating tooltips, and anchored menus.
public final class PerigeeOverlayView: UIView {
    private var props = OverlayProps()
    private var currentTheme = UIKitTheme(palette: .defaultLight)
    private var emitter: UIKitEmitter?
    private let scrimView = UIView()
    private let contentContainer = UIView()
    private var scrimTap: UITapGestureRecognizer?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        scrimView.backgroundColor = .clear
        let tap = UITapGestureRecognizer(target: self, action: #selector(handleScrimTap))
        scrimView.addGestureRecognizer(tap)
        scrimTap = tap
        addSubview(scrimView)
        addSubview(contentContainer)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    var childHostView: UIView { contentContainer }

    func configure(props: OverlayProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        let wasOpen = self.props.open
        self.props = props
        self.currentTheme = theme
        self.emitter = emitter
        isHidden = !props.open
        isUserInteractionEnabled = props.open
        if let scrim = props.scrim {
            scrimView.backgroundColor = theme.resolve(scrim)
            scrimView.isHidden = false
        } else {
            scrimView.backgroundColor = .clear
            scrimView.isHidden = !props.dismissible
        }
        scrimView.isUserInteractionEnabled = props.dismissible
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, isContainer: true)
        if props.open && !wasOpen && window != nil && !UIAccessibility.isReduceMotionEnabled {
            alpha = 0
            UIView.animate(withDuration: 0.18, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) {
                self.alpha = 1
            }
        }
        setNeedsLayout()
    }

    func updateAppearance(theme: UIKitTheme) {
        self.currentTheme = theme
        if let scrim = props.scrim {
            scrimView.backgroundColor = theme.resolve(scrim)
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        scrimView.frame = bounds
        contentContainer.frame = bounds
        guard props.open else { return }
        let useAnchor = props.anchorX > 0 || props.anchorY > 0 || props.placement != .center
        guard useAnchor else { return }
        for sub in contentContainer.subviews {
            let origin = resolveOverlayChildOrigin(
                parentSize: bounds.size,
                childSize: sub.bounds.size,
                anchorX: CGFloat(props.anchorX),
                anchorY: CGFloat(props.anchorY),
                placement: props.placement
            )
            sub.frame.origin = origin
        }
    }

    @objc private func handleScrimTap() {
        guard props.open && props.dismissible else { return }
        emitter?.emit(OverlayCodec.onDismiss())
    }
}

public final class OverlayUIKitBinding: UIKitComponentBinding {
    public let codec = OverlayCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["overlay"]

    public init(id: String = "@perigee/uikit-overlay", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<OverlayProps>) -> UIView {
        PerigeeOverlayView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<OverlayProps>) {
        guard let overlay = view as? PerigeeOverlayView else { return }
        overlay.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<OverlayProps>) {
        guard let overlay = view as? PerigeeOverlayView else { return }
        overlay.updateAppearance(theme: scope.theme)
    }

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeOverlayView)?.childHostView ?? view
    }
}
#endif

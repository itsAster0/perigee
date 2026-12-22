import Foundation
import PerigeeAPI

// Motion for retained UIKit views. The springs are plain math, so they are tested without UIKit;
// one display link steps them all.

/// One spring: a damping ratio (1 never overshoots) and a stiffness for a unit mass.
public struct MotionSpring: Equatable, Sendable {
    public var damping: Double
    public var stiffness: Double

    public init(_ damping: Double, _ stiffness: Double) {
        self.damping = damping
        self.stiffness = stiffness
    }
}

/// The springs behind the motion tokens, after every `Theme({ motion })` around a node.
public struct MotionScheme: Equatable, Sendable {
    public private(set) var fastSpatial = MotionSpring(0.6, 800)
    public private(set) var defaultSpatial = MotionSpring(0.8, 380)
    public private(set) var slowSpatial = MotionSpring(0.8, 200)
    public private(set) var fastEffects = MotionSpring(1, 3800)
    public private(set) var defaultEffects = MotionSpring(1, 1600)
    public private(set) var slowEffects = MotionSpring(1, 800)
    /// The environment asks for less motion, so everything snaps.
    public let reduced: Bool

    public init(reduced: Bool = false) {
        self.reduced = reduced
    }

    /// The spring for `preset`, or nil for a change that shouldn't animate.
    public func spring(_ preset: TransitionPreset) -> MotionSpring? {
        switch preset {
        case .none: return nil
        case .fastSpatial: return fastSpatial
        case .defaultSpatial: return defaultSpatial
        case .slowSpatial: return slowSpatial
        case .fastEffects: return fastEffects
        case .defaultEffects: return defaultEffects
        case .slowEffects: return slowEffects
        }
    }

    /// This scheme with a theme's own springs. A missing half keeps the outer value.
    public func with(_ changes: [TransitionPreset: SpringOverride]) -> MotionScheme {
        var next = self
        func change(_ preset: TransitionPreset, _ path: WritableKeyPath<MotionScheme, MotionSpring>) {
            guard let change = changes[preset] else { return }
            if let damping = change.damping { next[keyPath: path].damping = damping }
            if let stiffness = change.stiffness { next[keyPath: path].stiffness = stiffness }
        }
        change(.fastSpatial, \.fastSpatial)
        change(.defaultSpatial, \.defaultSpatial)
        change(.slowSpatial, \.slowSpatial)
        change(.fastEffects, \.fastEffects)
        change(.defaultEffects, \.defaultEffects)
        change(.slowEffects, \.slowEffects)
        return next
    }

    /// The spring for a branch: its own, or one that suits the effect.
    func presence(_ effect: PresenceEffect, _ preset: TransitionPreset) -> MotionSpring {
        spring(preset) ?? (effect == .fade ? defaultEffects : defaultSpatial)
    }
}

/// One value on a damped spring, stepped with the exact solution, so long frames stay stable.
/// Changing `target` on the way keeps the value and its velocity.
struct SpringValue {
    var value: Double
    var target: Double
    var velocity: Double = 0
    private let threshold: Double

    /// Thresholds per second at which a spring counts as standing still.
    private static let velocityThreshold = 60.0

    init(_ value: Double, threshold: Double) {
        self.value = value
        self.target = value
        self.threshold = threshold
    }

    var settled: Bool { value == target && velocity == 0 }

    mutating func snap(to next: Double) {
        value = next
        target = next
        velocity = 0
    }

    mutating func finish() { snap(to: target) }

    /// Moves `dt` seconds ahead. Returns whether it is still moving.
    @discardableResult
    mutating func step(_ spring: MotionSpring, _ dt: Double) -> Bool {
        if settled { return false }
        if dt <= 0 { return true }
        let zeta = max(0.05, spring.damping)
        let omega = max(1, spring.stiffness).squareRoot()
        let x0 = value - target
        let v0 = velocity
        let x: Double
        let v: Double
        if zeta < 1 - 1e-4 {
            let wd = omega * (1 - zeta * zeta).squareRoot()
            let b = (v0 + zeta * omega * x0) / wd
            let decay = exp(-zeta * omega * dt)
            let c = cos(wd * dt)
            let s = sin(wd * dt)
            x = decay * (x0 * c + b * s)
            v = decay * (wd * (b * c - x0 * s) - zeta * omega * (x0 * c + b * s))
        } else if zeta > 1 + 1e-4 {
            let root = (zeta * zeta - 1).squareRoot()
            let r1 = -omega * (zeta - root)
            let r2 = -omega * (zeta + root)
            let b = (v0 - r1 * x0) / (r2 - r1)
            let e1 = (x0 - b) * exp(r1 * dt)
            let e2 = b * exp(r2 * dt)
            x = e1 + e2
            v = r1 * e1 + r2 * e2
        } else {
            let b = v0 + omega * x0
            let decay = exp(-omega * dt)
            x = decay * (x0 + b * dt)
            v = decay * (b - omega * (x0 + b * dt))
        }
        if abs(x) < threshold && abs(v) < threshold * Self.velocityThreshold {
            finish()
            return false
        }
        value = target + x
        velocity = v
        return true
    }
}

/// Where a branch is on its way in (1 is there) or out (0 is gone).
struct PresenceFrame: Equatable {
    var alpha = 1.0
    var x = 0.0
    var y = 0.0
    var scale = 1.0
    /// The share of the height that shows.
    var reveal = 1.0

    init() {}

    init(
        _ effect: PresenceEffect,
        progress: Double,
        side: Double,
        width: Double,
        height: Double,
        displayScale: Double = 1,
        rtl: Bool = false
    ) {
        guard effect != .none else { return }
        let away = 1 - progress
        let reach = 96 * displayScale
        alpha = min(1, max(0, progress))
        switch effect {
        case .none, .fade: break
        case .scale: scale = 1 - 0.2 * away
        case .slideX: x = away * min(width, reach) * side * (rtl ? -1 : 1)
        case .slideY: y = away * min(height, reach) * side
        case .expand: reveal = max(0, progress)
        }
    }

    /// The direction a branch comes from: 1 from the end or below, -1 from the start or above.
    static func side(_ direction: SwapDirection, leaving: Bool) -> Double {
        switch direction {
        case .none: return 1
        case .forward: return leaving ? -1 : 1
        case .backward: return leaving ? 1 : -1
        }
    }
}

/// A looping transition between the plain look (0) and the style (1).
enum MotionLoop {
    /// Seconds one leg takes: about as long as the token's spring looks busy, times three.
    static func leg(_ spring: MotionSpring) -> Double {
        min(6, max(0.2, 28 / max(1, spring.stiffness).squareRoot()))
    }

    static func phase(_ kind: TransitionRepeat, seconds: Double, leg: Double) -> Double {
        switch kind {
        case .none: return 1
        case .restart: return (seconds / leg).truncatingRemainder(dividingBy: 1)
        case .reverse: return 0.5 - 0.5 * cos(.pi * seconds / leg)
        }
    }
}

func scrubTarget(position: Double, velocity: Double, count: Int) -> Int {
    max(0, min(count - 1, Int((position + velocity * 0.14).rounded())))
}

/// Continue from the displayed fraction when a scroll interrupts a spring.
func barCoverage(_ current: Double, delta: Double, offset: Double) -> Double {
    offset <= 0 ? 0 : min(1, max(0, min(1, max(0, current)) + delta))
}

func barRest(_ current: Double, offset: Double) -> Double {
    offset <= 0 || current < 0.5 ? 0 : 1
}

/// What changes when a rolling number changes.
struct RollPlan: Equatable {
    struct Glyph: Equatable {
        /// Where it is in the new text.
        let index: Int
        /// What was there before, or nil when the text got longer.
        let from: Character?
    }

    let changed: [Glyph]
    /// 1 rolls up for a larger number, -1 down.
    let direction: Double

    /// Lines the texts up at the end, as digits do, or returns nil when nothing should roll.
    init?(from: String, to: String) {
        guard from != to, from.contains(where: \.isNumber), to.contains(where: \.isNumber) else { return nil }
        let old = Array(from)
        let new = Array(to)
        let shift = old.count - new.count
        changed = new.indices.compactMap { i in
            let before = old.indices.contains(i + shift) ? old[i + shift] : nil
            return before == new[i] ? nil : Glyph(index: i, from: before)
        }
        if changed.isEmpty { return nil }
        if let before = Self.number(from), let after = Self.number(to), after < before {
            direction = -1
        } else {
            direction = 1
        }
    }

    /// The number in `text`, read without its unit and group marks.
    static func number(_ text: String) -> Double? {
        var out = ""
        for c in text {
            if let digit = c.wholeNumberValue, digit < 10 {
                out.append(String(digit))
            } else if c == ".", !out.contains(".") {
                out.append(c)
            } else if c == "-" || c == "\u{2212}", out.isEmpty {
                out.append("-")
            }
        }
        return Double(out)
    }
}

/// Whether a swipe that ended at `offset` with `speed`, in points, takes a message away.
func swipeDismisses(offset: Double, speed: Double, width: Double) -> Bool {
    guard width > 0, offset != 0 else { return false }
    if abs(speed) > 600 { return speed * offset > 0 }
    return abs(offset) > width * 0.35
}

#if canImport(UIKit)
import UIKit

extension MotionScheme {
    /// Whether anything may move now.
    var animates: Bool {
        !reduced && !UIAccessibility.isReduceMotionEnabled && UIView.areAnimationsEnabled
    }
}

protocol MotionFrameListener: AnyObject {
    /// Moves `dt` seconds ahead. Returns whether to call again.
    func onFrame(_ dt: Double) -> Bool
}

/// Steps everything that moves, once per frame, on the main thread.
final class MotionClock: NSObject {
    static let shared = MotionClock()

    /// A stalled main thread must not make a spring jump.
    private static let maxFrame = 0.064

    private var listeners: [MotionFrameListener] = []
    private var link: CADisplayLink?
    private var last: CFTimeInterval = 0

    func start(_ listener: MotionFrameListener) {
        if !listeners.contains(where: { $0 === listener }) { listeners.append(listener) }
        guard link == nil else { return }
        last = CACurrentMediaTime()
        let next = CADisplayLink(target: self, selector: #selector(tick(_:)))
        next.add(to: .main, forMode: .common)
        link = next
    }

    func stop(_ listener: MotionFrameListener) {
        listeners.removeAll { $0 === listener }
    }

    @objc private func tick(_ sender: CADisplayLink) {
        let now = sender.targetTimestamp
        let dt = min(Self.maxFrame, max(0, now - last))
        last = now
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for listener in listeners where !listener.onFrame(dt) {
            stop(listener)
        }
        CATransaction.commit()
        if listeners.isEmpty {
            link?.invalidate()
            link = nil
        }
    }
}

/// A single spring for a control's own drawing, such as an indicator or a fraction.
final class SpringAnimation: MotionFrameListener {
    private var spring: SpringValue
    private var spec = MotionSpring(1, 800)
    private let onUpdate: (Double) -> Void

    init(_ initial: Double, threshold: Double, onUpdate: @escaping (Double) -> Void) {
        spring = SpringValue(initial, threshold: threshold)
        self.onUpdate = onUpdate
    }

    var value: Double { spring.value }
    var target: Double { spring.target }
    var isRunning: Bool { !spring.settled }

    /// Goes to `target` from here with the speed it has, or at once when nothing may move.
    func animate(to target: Double, _ spec: MotionSpring, in scheme: MotionScheme) {
        guard scheme.animates else { return snap(to: target) }
        self.spec = spec
        spring.target = target
        if !spring.settled { MotionClock.shared.start(self) }
    }

    func snap(to next: Double) {
        let changed = spring.value != next
        spring.snap(to: next)
        MotionClock.shared.stop(self)
        if changed { onUpdate(next) }
    }

    /// Goes to the end at once, for a view that leaves the window.
    func finish() { snap(to: spring.target) }

    /// Stays where it is, because a finger took over.
    func cancel() {
        spring.snap(to: spring.value)
        MotionClock.shared.stop(self)
    }

    /// Starts the next change from `value` without drawing it.
    func begin(at value: Double) { spring.snap(to: value) }

    func onFrame(_ dt: Double) -> Bool {
        let moving = spring.step(spec, dt)
        onUpdate(spring.value)
        return moving
    }
}

/// Everything that moves one view: its style's transition or loop, its press feedback, its way in,
/// layout changes and pulses. Each part keeps its own springs, and `render` combines them.
final class UIKitMotion: MotionFrameListener {
    private static let key = "perigee.motion"
    /// Views without motion skip the lookup until the first one needs it.
    private static var anySeen = false
    /// Loops whose view has left the window.
    private static var parked = NSHashTable<UIKitMotion>.weakObjects()

    private weak var view: UIView?
    private var scheme = MotionScheme()

    private var alpha = SpringValue(1, threshold: 0.004)
    private var translateX = SpringValue(0, threshold: 0.2)
    private var translateY = SpringValue(0, threshold: 0.2)
    private var scaleX = SpringValue(1, threshold: 0.002)
    private var scaleY = SpringValue(1, threshold: 0.002)
    private var rotation = SpringValue(0, threshold: 0.1)
    private var styleSpring = MotionSpring(0.8, 380)
    private var styled = false
    private var pill = false

    private var pressScale = SpringValue(1, threshold: 0.002)
    private var pressAlpha = SpringValue(1, threshold: 0.004)

    private var loop = TransitionRepeat.none
    private var loopLeg = 1.0
    private var loopTime = 0.0

    private var presence = SpringValue(1, threshold: 0.002)
    private var presenceEffect = PresenceEffect.none
    private var presenceSpring = MotionSpring(0.8, 380)
    private var side = 1.0
    private var displayScale = 1.0
    private var rtl = false
    private var revealMask: CALayer?

    /// Where layout put the view. The offsets say how far it still is from there.
    private var place: CGRect
    private var offsetX = SpringValue(0, threshold: 0.2)
    private var offsetY = SpringValue(0, threshold: 0.2)
    private var extraWidth = SpringValue(0, threshold: 0.2)
    private var extraHeight = SpringValue(0, threshold: 0.2)
    private var layoutSpring = MotionSpring(0.8, 380)
    private var resizing = false

    private var pulseKey: String?
    private var pulseEffect = PulseEffect.pop
    private var pulse = SpringValue(0, threshold: 0.002)
    private var pulseSpring = MotionSpring(0.6, 800)

    private init(_ view: UIView) {
        self.view = view
        place = CGRect(
            x: view.center.x - view.bounds.width / 2,
            y: view.center.y - view.bounds.height / 2,
            width: view.bounds.width,
            height: view.bounds.height
        )
    }

    // MARK: Lookup

    static func of(_ view: UIView) -> UIKitMotion? {
        guard anySeen else { return nil }
        return view.layer.value(forKey: key) as? UIKitMotion
    }

    private static func obtain(_ view: UIView) -> UIKitMotion {
        if let motion = of(view) { return motion }
        anySeen = true
        let motion = UIKitMotion(view)
        view.layer.setValue(motion, forKey: key)
        return motion
    }

    /// Forgets all motion, before the view is reused for another node.
    static func clear(_ view: UIView) {
        guard let motion = of(view) else { return }
        MotionClock.shared.stop(motion)
        motion.loop = .none
        motion.finish()
        view.layer.setValue(nil, forKey: key)
        view.alpha = 1
        view.transform = .identity
    }

    /// A container is back in a window: loops inside it go on.
    static func wake() {
        guard anySeen, parked.count > 0 else { return }
        let waiting = parked.allObjects
        parked.removeAllObjects()
        for motion in waiting { MotionClock.shared.start(motion) }
    }

    /// The size layout gave `view`, even while it is drawn on its way there.
    static func layoutSize(of view: UIView) -> CGSize {
        if let motion = of(view), motion.resizing { return motion.place.size }
        return view.bounds.size
    }

    // MARK: Changes

    /// Applies the style's opacity and transform through springs when it has any. Returns false
    /// when nothing about the view moves, and the caller sets the plain properties.
    static func applyStyle(
        to view: UIView,
        shared: SharedProps,
        scheme: MotionScheme,
        displayScale: Double
    ) -> Bool {
        let motion = shared.motion
        let moves = shared.transition != .none || motion.transitionRepeat != .none
            || motion.layout != .none || motion.pulseKey != nil
        guard moves || of(view) != nil else { return false }
        obtain(view).setStyle(shared, scheme, displayScale)
        return true
    }

    private var canAnimate: Bool { view?.window != nil && scheme.animates }

    private func setStyle(_ shared: SharedProps, _ scheme: MotionScheme, _ displayScale: Double) {
        self.scheme = scheme
        self.displayScale = displayScale
        pill = shared.shape == .pill
        alpha.target = min(1, max(0, shared.opacity))
        translateX.target = shared.translateX * displayScale
        translateY.target = shared.translateY * displayScale
        scaleX.target = shared.scaleX
        scaleY.target = shared.scaleY
        rotation.target = shared.rotation

        let spring = scheme.spring(shared.transition)
        let nextLoop = scheme.animates ? shared.motion.transitionRepeat : .none
        if nextLoop != loop { loopTime = 0 }
        loop = nextLoop
        loopLeg = MotionLoop.leg(spring ?? scheme.slowEffects)
        if let spring, styled, canAnimate, loop == .none {
            styleSpring = spring
        } else {
            finishStyle()
        }

        let nextKey = shared.motion.pulseKey
        if styled, let nextKey, nextKey != pulseKey, canAnimate {
            pulseEffect = shared.motion.pulse
            switch pulseEffect {
            case .pop:
                pulseSpring = scheme.fastSpatial
                // A kick, not a jump: the spring peaks near an eighth of the size.
                pulse.velocity = 0.22 * pulseSpring.stiffness.squareRoot()
            case .flash:
                pulseSpring = scheme.slowEffects
                pulse.value = 1
                pulse.velocity = 0
            }
        }
        pulseKey = nextKey
        styled = true
        render()
        startIfMoving()
    }

    /// Moves press feedback to `scale` and `opacity`, on top of the style.
    static func press(
        _ view: UIView,
        shared: SharedProps,
        scheme: MotionScheme,
        displayScale: Double,
        scale: Double,
        opacity: Double
    ) {
        let motion = obtain(view)
        if !motion.styled { motion.setStyle(shared, scheme, displayScale) }
        motion.pressScale.target = scale
        motion.pressAlpha.target = opacity
        if !motion.canAnimate {
            motion.pressScale.finish()
            motion.pressAlpha.finish()
        }
        motion.render()
        motion.startIfMoving()
    }

    /// Starts the way in, before the first frame that shows the view.
    static func enter(
        _ view: UIView,
        shared: SharedProps,
        scheme: MotionScheme,
        displayScale: Double,
        rtl: Bool
    ) {
        let effect = shared.motion.enter
        guard effect != .none, scheme.animates else { return }
        let motion = obtain(view)
        if !motion.styled { motion.setStyle(shared, scheme, displayScale) }
        motion.presenceEffect = effect
        motion.presenceSpring = scheme.presence(effect, shared.motion.presenceSpec)
        motion.side = PresenceFrame.side(shared.motion.swapDirection, leaving: false)
        motion.rtl = rtl
        motion.presence.snap(to: 0)
        motion.presence.target = 1
        motion.render()
        MotionClock.shared.start(motion)
    }

    /// Puts the view at `frame`. With `spring` it is drawn on its way there from where it was, and a
    /// second change on the way keeps its speed. Only containers change size on the way, because
    /// their children keep their places. Returns false when the caller can set the frame itself.
    static func move(
        _ view: UIView,
        to frame: CGRect,
        spring: MotionSpring?,
        resizes: Bool,
        scheme: MotionScheme,
        rtl: Bool
    ) -> Bool {
        let known = of(view)
        guard known != nil || spring != nil else { return false }
        let motion = known ?? obtain(view)
        let old = motion.place
        guard old != frame else { return known != nil }
        motion.place = frame
        motion.rtl = rtl
        if let spring, view.window != nil, scheme.animates {
            motion.layoutSpring = spring
            motion.offsetX.value += old.minX - frame.minX
            motion.offsetY.value += old.minY - frame.minY
            if resizes, view is PerigeeContainerView, view.layer.mask == nil {
                motion.extraWidth.value += old.width - frame.width
                motion.extraHeight.value += old.height - frame.height
                motion.resizing = !motion.extraWidth.settled || !motion.extraHeight.settled
            }
        }
        if !motion.resizing { motion.applyPlace() }
        motion.render()
        motion.startIfMoving()
        return true
    }

    // MARK: Frames

    private func startIfMoving() {
        if loop != .none || !resting { MotionClock.shared.start(self) }
    }

    private var resting: Bool {
        alpha.settled && translateX.settled && translateY.settled && scaleX.settled && scaleY.settled
            && rotation.settled && pressScale.settled && pressAlpha.settled && presence.settled
            && pulse.settled && offsetX.settled && offsetY.settled && extraWidth.settled && extraHeight.settled
    }

    func onFrame(_ dt: Double) -> Bool {
        guard let view else { return false }
        guard view.window != nil else {
            finish()
            if loop != .none { Self.parked.add(self) }
            return false
        }
        alpha.step(styleSpring, dt)
        translateX.step(styleSpring, dt)
        translateY.step(styleSpring, dt)
        scaleX.step(styleSpring, dt)
        scaleY.step(styleSpring, dt)
        rotation.step(styleSpring, dt)
        pressScale.step(scheme.fastSpatial, dt)
        pressAlpha.step(scheme.fastEffects, dt)
        presence.step(presenceSpring, dt)
        pulse.step(pulseSpring, dt)
        offsetX.step(layoutSpring, dt)
        offsetY.step(layoutSpring, dt)
        extraWidth.step(layoutSpring, dt)
        extraHeight.step(layoutSpring, dt)
        if loop != .none {
            // Two legs bring either kind of loop back to its start.
            loopTime = (loopTime + dt).truncatingRemainder(dividingBy: 2 * loopLeg)
        }
        render()
        return loop != .none || !resting
    }

    private func finishStyle() {
        alpha.finish()
        translateX.finish()
        translateY.finish()
        scaleX.finish()
        scaleY.finish()
        rotation.finish()
    }

    /// Ends every one-shot at once.
    private func finish() {
        finishStyle()
        pressScale.finish()
        pressAlpha.finish()
        presence.finish()
        pulse.finish()
        offsetX.finish()
        offsetY.finish()
        extraWidth.finish()
        extraHeight.finish()
        render()
    }

    private func applyPlace(extraWidth: Double = 0, extraHeight: Double = 0) {
        guard let view else { return }
        let size = CGSize(width: max(0, place.width + extraWidth), height: max(0, place.height + extraHeight))
        // The bounds origin belongs to scrolling, except in a container that changes its width:
        // its children were placed from the right for a right-to-left layout.
        var bounds = CGRect(origin: view.bounds.origin, size: size)
        if resizing { bounds.origin.x = rtl ? -extraWidth : 0 }
        if view.bounds != bounds { view.bounds = bounds }
        let center = CGPoint(x: place.minX + size.width / 2, y: place.minY + size.height / 2)
        if view.center != center { view.center = center }
        guard resizing else { return }
        if pill { view.layer.cornerRadius = min(size.width, size.height) / 2 }
        if view.layer.shadowPath != nil {
            view.layer.shadowPath = UIBezierPath(roundedRect: bounds, cornerRadius: view.layer.cornerRadius).cgPath
        }
    }

    private func render() {
        guard let view else { return }
        if resizing {
            applyPlace(extraWidth: extraWidth.value, extraHeight: extraHeight.value)
            if extraWidth.settled && extraHeight.settled { resizing = false }
        }
        let phase = MotionLoop.phase(loop, seconds: loopTime, leg: loopLeg)
        let p = presence.settled ? PresenceFrame() : PresenceFrame(
            presenceEffect,
            progress: presence.value,
            side: side,
            width: place.width,
            height: place.height,
            displayScale: displayScale,
            rtl: rtl
        )
        let pop = pulseEffect == .pop ? 1 + pulse.value : 1
        let flash = pulseEffect == .flash ? 1 - 0.6 * min(1, max(0, pulse.value)) : 1
        func between(_ style: Double) -> Double { 1 + (style - 1) * phase }

        let nextAlpha = CGFloat(min(1, max(0, between(alpha.value) * pressAlpha.value * p.alpha * flash)))
        let scale = pressScale.value * p.scale * pop
        let transform = CGAffineTransform.style(
            x: translateX.value * phase + p.x + offsetX.value,
            y: translateY.value * phase + p.y + offsetY.value,
            degrees: rotation.value * phase,
            scaleX: between(scaleX.value) * scale,
            scaleY: between(scaleY.value) * scale
        )
        if view.alpha != nextAlpha { view.alpha = nextAlpha }
        if view.transform != transform { view.transform = transform }
        reveal(p.reveal, in: view)
    }

    private func reveal(_ share: Double, in view: UIView) {
        if share < 1 {
            if revealMask == nil {
                // A shape already masks the view. It only fades.
                guard view.layer.mask == nil else { return }
                let mask = CALayer()
                mask.backgroundColor = UIColor.black.cgColor
                view.layer.mask = mask
                revealMask = mask
            }
            revealMask?.frame = CGRect(x: 0, y: 0, width: place.width, height: place.height * share)
        } else if let mask = revealMask {
            if view.layer.mask === mask { view.layer.mask = nil }
            revealMask = nil
        }
    }
}

extension CGAffineTransform {
    /// A style's transform: scale first, then rotate, then move.
    static func style(x: Double, y: Double, degrees: Double, scaleX: Double, scaleY: Double) -> CGAffineTransform {
        var t = CGAffineTransform.identity
        if x != 0 || y != 0 { t = t.translatedBy(x: x, y: y) }
        if degrees != 0 { t = t.rotated(by: degrees * .pi / 180) }
        if scaleX != 1 || scaleY != 1 { t = t.scaledBy(x: scaleX, y: scaleY) }
        return t
    }
}

/// The last picture of a branch that is gone, on its way out over its old container. The view and
/// the script's branch are already released, so nothing here can receive an event. It is a layer, not
/// a view, so the container's children stay exactly what the engine says.
final class ExitSnapshot: MotionFrameListener {
    /// A picture larger than this costs more memory than its way out is worth.
    private static let maxPoints: CGFloat = 2048 * 2048

    private let layer = CALayer()
    private let mask = CALayer()
    private let center: CGPoint
    private let startAlpha: Double
    private let effect: PresenceEffect
    private let spring: MotionSpring
    private let side: Double
    private let displayScale: Double
    private let rtl: Bool
    private var presence = SpringValue(1, threshold: 0.004)

    private init(
        view: UIView, picture: CGImage, contentsScale: CGFloat, shared: SharedProps,
        scheme: MotionScheme, displayScale: Double, rtl: Bool, direction: SwapDirection
    ) {
        center = CGPoint(x: view.center.x + view.transform.tx, y: view.center.y + view.transform.ty)
        startAlpha = Double(view.alpha)
        effect = shared.motion.exit
        spring = scheme.presence(shared.motion.exit, shared.motion.presenceSpec)
        side = PresenceFrame.side(direction, leaving: true)
        self.displayScale = displayScale
        self.rtl = rtl
        presence.target = 0
        layer.contents = picture
        layer.contentsScale = contentsScale
        layer.bounds = CGRect(origin: .zero, size: view.bounds.size)
        layer.zPosition = 1
        if effect == .expand {
            mask.backgroundColor = UIColor.black.cgColor
            layer.mask = mask
        }
        render()
    }

    /// Takes a picture of `view` while it still has its content, and lets it leave.
    static func start(
        _ view: UIView,
        shared: SharedProps,
        scheme: MotionScheme,
        displayScale: Double,
        rtl: Bool,
        direction: SwapDirection
    ) {
        let bounds = view.bounds
        guard shared.motion.exit != .none, scheme.animates,
              let container = view.superview, view.window != nil, !view.isHidden,
              bounds.width > 0, bounds.height > 0, bounds.width * bounds.height <= maxPoints
        else { return }
        let renderer = UIGraphicsImageRenderer(bounds: bounds)
        let image = renderer.image { view.layer.render(in: $0.cgContext) }
        guard let picture = image.cgImage else { return }
        let snapshot = ExitSnapshot(
            view: view, picture: picture, contentsScale: image.scale, shared: shared,
            scheme: scheme, displayScale: displayScale, rtl: rtl, direction: direction
        )
        container.layer.addSublayer(snapshot.layer)
        MotionClock.shared.start(snapshot)
    }

    func onFrame(_ dt: Double) -> Bool {
        let moving = presence.step(spring, dt)
        // Once invisible, the tail of the spring has nothing left to show.
        guard moving, presence.value > 0, layer.superlayer != nil else {
            layer.removeFromSuperlayer()
            return false
        }
        render()
        return true
    }

    private func render() {
        let size = layer.bounds.size
        let p = PresenceFrame(
            effect, progress: presence.value, side: side, width: size.width, height: size.height,
            displayScale: displayScale, rtl: rtl
        )
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.position = CGPoint(x: center.x + p.x, y: center.y + p.y)
        layer.opacity = Float(p.alpha * startAlpha)
        layer.setAffineTransform(CGAffineTransform(scaleX: p.scale, y: p.scale))
        mask.frame = CGRect(x: 0, y: 0, width: size.width, height: size.height * p.reveal)
        CATransaction.commit()
    }
}

/// Something that draws a selection and can follow a pager's drag.
protocol PagerFollower: UIView {
    /// The `pager_id` it follows, or empty.
    var followedPager: String { get }
    /// The surface it belongs to.
    var pagerScope: ObjectIdentifier? { get }
    /// The pager is at `position`, such as 1.25 a quarter of the way from the second page. It is nil
    /// when the pager is gone, and the control selects by itself again.
    func pagerMoved(to position: Double?)
}

/// Connects pagers and the controls that follow them, on the same surface, while both are in a window.
final class PagerLinks {
    static let shared = PagerLinks()

    private struct Pager {
        weak var view: PerigeePagerView?
        let id: String
        let scope: ObjectIdentifier?
        var position: Double
    }

    private var pagers: [Pager] = []
    private let followers = NSHashTable<UIView>.weakObjects()

    func publish(_ view: PerigeePagerView, id: String, scope: ObjectIdentifier?, position: Double) {
        guard !id.isEmpty, view.window != nil else { return forget(view) }
        if let at = pagers.firstIndex(where: { $0.view === view && $0.id == id && $0.scope == scope }) {
            pagers[at].position = position
        } else {
            forget(view)
            pagers.append(Pager(view: view, id: id, scope: scope, position: position))
        }
        tell(id, scope, position)
    }

    func forget(_ view: UIView) {
        guard let at = pagers.firstIndex(where: { $0.view === view || $0.view == nil }) else { return }
        let gone = pagers.remove(at: at)
        tell(gone.id, gone.scope, nil)
        forget(view)
    }

    private func tell(_ id: String, _ scope: ObjectIdentifier?, _ position: Double?) {
        for case let follower as any PagerFollower in followers.allObjects
        where follower.followedPager == id && follower.pagerScope == scope {
            follower.pagerMoved(to: position)
        }
    }

    /// Call when the follower's window or its followed pager changes.
    func sync(_ follower: any PagerFollower) {
        guard follower.window != nil, !follower.followedPager.isEmpty else {
            followers.remove(follower)
            return
        }
        followers.add(follower)
        if let position = position(for: follower) { follower.pagerMoved(to: position) }
    }

    /// Where the followed pager is, or nil when there is none: then the control selects by itself.
    func position(for follower: any PagerFollower) -> Double? {
        link(for: follower)?.position
    }

    func pager(for follower: any PagerFollower) -> PerigeePagerView? {
        link(for: follower)?.view
    }

    private func link(for follower: any PagerFollower) -> Pager? {
        guard follower.window != nil, !follower.followedPager.isEmpty else { return nil }
        return pagers.first {
            $0.view != nil && $0.id == follower.followedPager && $0.scope == follower.pagerScope
        }
    }
}

/// An ancestor that wants to know how the content in it scrolls vertically.
protocol ScrollObserver: AnyObject {
    /// A drag or fling moved the content by `delta` points to `offset` from its top.
    /// Scrolls by the pack don't count.
    func contentScrolled(by delta: Double, offset: Double)
    /// The content came to rest at `offset`.
    func contentSettled(offset: Double)
}

/// Tells the ancestors of a scroll view how it moves, without the bounce at its ends.
struct ScrollReporter {
    private var last: Double = 0

    private static func offset(_ view: UIScrollView) -> Double {
        let inset = view.adjustedContentInset
        let end = max(0, view.contentSize.height + inset.top + inset.bottom - view.bounds.height)
        return Double(min(end, max(0, view.contentOffset.y + inset.top)))
    }

    /// A list anchor correction changes the starting offset without scrolling the bar.
    mutating func rebase(_ view: UIScrollView) { last = Self.offset(view) }

    mutating func scrolled(_ view: UIScrollView) {
        let offset = Self.offset(view)
        let delta = offset - last
        last = offset
        guard delta != 0, view.isTracking || view.isDragging || view.isDecelerating else { return }
        Self.visit(view) { $0.contentScrolled(by: delta, offset: offset) }
    }

    func settled(_ view: UIScrollView) {
        let offset = Self.offset(view)
        Self.visit(view) { $0.contentSettled(offset: offset) }
    }

    private static func visit(_ view: UIView, _ action: (ScrollObserver) -> Void) {
        var at = view.superview
        while let next = at {
            if let observer = next as? ScrollObserver { action(observer) }
            at = next.superview
        }
    }
}

/// Consume each controller command once, after layout has placed the mounted children.
final class ScrollRequests {
    private var sequence: Int32?
    private var pending: (offset: Double, index: Int?, animated: Bool)?
    private weak var view: UIScrollView?
    private var horizontal = false
    private var onEnd: (() -> Void)?
    private lazy var glide = SpringAnimation(0, threshold: 0.5) { [weak self] in self?.move(to: $0) }

    var isGliding: Bool { glide.isRunning }

    private func move(to offset: Double) {
        guard let view else { return }
        // A finger on the content takes over.
        guard !view.isTracking else { return cancel() }
        view.contentOffset = horizontal
            ? CGPoint(x: offset, y: view.contentOffset.y)
            : CGPoint(x: view.contentOffset.x, y: offset)
        if !glide.isRunning { onEnd?() }
    }

    func cancel() { glide.cancel() }

    func update(sequence next: Int32, command: String, horizontal: Bool) {
        guard next != sequence else { return }
        let mounted = sequence != nil
        sequence = next
        pending = nil
        guard next > 0 else { return }
        let parts = command.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 3, let value = Double(parts[1]), value.isFinite, value >= 0 else { return }
        let animated = mounted && parts[2] == "1"
        if parts[0] == "index", let index = Int(exactly: value) {
            pending = (0, index, animated)
        } else if parts[0] == (horizontal ? "x" : "y") {
            pending = (value, nil, animated)
        }
    }

    func reset() {
        cancel()
        pending = nil
        sequence = nil
        onEnd = nil
    }

    /// Runs a request once its children are laid out. `onEnd` comes when the content rests again.
    func run(
        in view: UIScrollView,
        horizontal: Bool,
        displayScale: Double,
        motion: MotionScheme,
        children: () -> [UIView],
        onEnd: @escaping () -> Void
    ) {
        guard let request = pending, view.bounds.width > 0, view.bounds.height > 0 else { return }
        pending = nil
        let inset = view.adjustedContentInset
        let start = horizontal ? -inset.left : -inset.top
        let end = horizontal
            ? view.contentSize.width + inset.right - view.bounds.width
            : view.contentSize.height + inset.bottom - view.bounds.height
        var target: CGFloat
        if let index = request.index {
            guard let child = children().dropFirst(index).first, let parent = child.superview else { return }
            let place = UIKitMotion.place(of: child)
            let origin = parent === view ? place.origin : parent.convert(place.origin, to: view)
            target = (horizontal ? origin.x : origin.y) + start
        } else {
            target = CGFloat(request.offset * displayScale) + start
        }
        target = max(start, min(max(start, end), target))
        self.view = view
        self.horizontal = horizontal
        self.onEnd = onEnd
        // Stops a fling, so it doesn't fight the glide.
        view.setContentOffset(view.contentOffset, animated: false)
        glide.begin(at: Double(horizontal ? view.contentOffset.x : view.contentOffset.y))
        if request.animated && view.window != nil {
            // Content must not swing past its target.
            glide.animate(to: Double(target), MotionSpring(1, motion.defaultSpatial.stiffness), in: motion)
        } else {
            glide.snap(to: Double(target))
        }
    }
}

extension UIKitMotion {
    /// Where layout put `view`, without its transform or anything still moving.
    static func place(of view: UIView) -> CGRect {
        if let motion = of(view) { return motion.place }
        return CGRect(
            x: view.center.x - view.bounds.width / 2,
            y: view.center.y - view.bounds.height / 2,
            width: view.bounds.width,
            height: view.bounds.height
        )
    }
}
#endif

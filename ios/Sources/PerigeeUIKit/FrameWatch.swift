#if canImport(UIKit)
import QuartzCore
import UIKit

/// Measures the time between refreshes on the main thread, where a late one is a hitch that the
/// user sees. iOS tells nobody how long a frame took, so this has to run with every refresh. Start
/// it only in runs with details.
///
/// `report` gets durations in microseconds and how many refreshes passed without a new frame.
/// `save` runs when the app leaves the screen. Both run on a queue of this object.
@MainActor
public final class FrameWatch: NSObject {
    private let queue = DispatchQueue(label: "perigee-frames", qos: .utility)
    private let report: @Sendable ([Int32], Int32) -> Void
    private let save: @Sendable () -> Void
    private var batch = FrameBatch()
    private var link: CADisplayLink?
    private var last: CFTimeInterval?

    public init(
        report: @escaping @Sendable ([Int32], Int32) -> Void,
        save: @escaping @Sendable () -> Void
    ) {
        self.report = report
        self.save = save
        super.init()
    }

    /// Keep the watch as long as the app runs. The display link holds on to it as well.
    public func start() {
        guard link == nil else { return }
        let link = CADisplayLink(target: self, selector: #selector(refreshed))
        link.add(to: .main, forMode: .common)
        self.link = link
        let center = NotificationCenter.default
        center.addObserver(
            self, selector: #selector(left), name: UIApplication.didEnterBackgroundNotification, object: nil)
        center.addObserver(
            self, selector: #selector(returned), name: UIApplication.willEnterForegroundNotification, object: nil)
    }

    @objc private func refreshed(_ link: CADisplayLink) {
        defer { last = link.timestamp }
        guard let last else { return }
        let refresh = link.targetTimestamp - link.timestamp
        if let full = batch.add(took: link.timestamp - last, refresh: refresh) { send(full) }
    }

    @objc private func left() {
        link?.isPaused = true
        last = nil
        if let rest = batch.take() { send(rest) }
        queue.async { [save] in save() }
    }

    @objc private func returned() {
        link?.isPaused = false
    }

    private func send(_ frames: FrameBatch.Frames) {
        queue.async { [report] in report(frames.durations, frames.missed) }
    }
}

/// Hands over many frames at once.
struct FrameBatch {
    struct Frames: Equatable, Sendable {
        var durations: [Int32] = []
        var missed: Int32 = 0
    }

    static let size = 120
    private var frames = Frames()

    /// Returns a full batch.
    mutating func add(took: Double, refresh: Double) -> Frames? {
        guard took > 0, took.isFinite, refresh > 0 else { return nil }
        frames.durations.append(Int32(min(took * 1_000_000, 2_000_000_000)))
        // Refreshes are never exactly one interval apart.
        let passed = min((took / refresh).rounded() - 1, 100_000)
        if passed > 0 { frames.missed += Int32(passed) }
        return frames.durations.count == Self.size ? take() : nil
    }

    mutating func take() -> Frames? {
        guard !frames.durations.isEmpty else { return nil }
        defer { frames = Frames() }
        return frames
    }
}
#endif

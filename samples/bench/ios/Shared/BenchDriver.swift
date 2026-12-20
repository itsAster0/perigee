import Foundation
import QuartzCore
import UIKit

/// What each target exposes. The questions are about content the target has rendered, not its model.
@MainActor
protocol BenchHostAdapter: AnyObject {
    var targetName: String { get }
    /// All cards are laid out in the scroll view.
    var isReady: Bool { get }
    /// The number in the rendered `Count: n` label, or -1.
    var renderedCount: Int { get }
    func renderedBody(_ id: Int) -> String?
    func isRowAtTop(_ id: Int) -> Bool
    /// Why the target can no longer show the screen.
    var problem: String? { get }
    func findScrollView() -> UIScrollView?
    func triggerAddAction()
    func apply(_ update: CardsUpdate) throws
}

extension BenchHostAdapter {
    var problem: String? { nil }

    func shows(_ update: CardsUpdate) -> Bool {
        switch update.kind {
        case .edit: return renderedBody(update.cardId) == update.card.body
        case .reorder: return isRowAtTop(update.cardId)
        case .bulk: return update.cards.allSatisfy { renderedBody($0.id) == $0.body }
        }
    }
}

/// Runs the same phases on every target: first frame, Add press, settle, scroll with edits,
/// update burst, settle, report.
///
/// An asynchronous target may need several run loop turns per update. So a timing ends only when the
/// target shows the change, checked as the main run loop goes idle, after Core Animation's commit.
@MainActor
final class BenchDriver: NSObject {
    private struct Wait {
        let what: String
        let deadline: CFTimeInterval
        let isDone: () -> Bool
        let finish: (CFTimeInterval) -> Void
    }

    private enum Phase {
        case launching
        case settling(until: CFTimeInterval, next: () -> Void)
        case scrolling(start: CFTimeInterval, lastEditAt: CFTimeInterval)
        case burst(nextAt: CFTimeInterval)
        case verifying
        case done
    }

    private let host: BenchHostAdapter
    private let original: [CardItem]
    private var workload: CardsWorkload
    private let processStartMono: CFTimeInterval
    private let hostLaunchMono: CFTimeInterval?
    private let preMainMs: Double

    private var displayLink: CADisplayLink?
    private var idleObserver: CFRunLoopObserver?
    private var wait: Wait?
    private var phase: Phase = .launching

    private var firstFrameMono: CFTimeInterval = 0
    private var usableViewportMono: CFTimeInterval = 0
    private let scrollRecorder = FrameHitchRecorder()
    private let updatesRecorder = FrameHitchRecorder()

    private var settledMemory = MemorySnapshot(physFootprintBytes: 0, residentBytes: 0, peakResidentBytes: 0)
    private var postRunMemory = MemorySnapshot(physFootprintBytes: 0, residentBytes: 0, peakResidentBytes: 0)
    private var peakFootprintBytes: UInt64 = 0
    private var peakResidentBytes: UInt64 = 0
    private var lastMemSampleAt: CFTimeInterval = 0

    private var contentHeightPt: Double = 0
    private var maxScrollOffsetPt: Double = 0
    private var scrolledDistancePt: Double = 0
    private var lastScrollY: CGFloat = 0

    private var samples: [UpdateSample] = []
    private var updatesPlanned = 0
    private var awaitingFrameSince: CFTimeInterval?
    private var burst: [BenchUpdateKind] =
        Array(repeating: .edit, count: 10)
        + Array(repeating: .reorder, count: 10)
        + Array(repeating: .bulk, count: 5)

    private static let environment = ProcessInfo.processInfo.environment
    private let scrollSeconds = Double(environment["BENCH_SCROLL_SECS"] ?? "") ?? 5.0
    private let mode = environment["BENCH_MODE"]

    init(host: BenchHostAdapter, cards: [CardItem], entryMono: CFTimeInterval, entryEpoch: Double) {
        self.host = host
        self.original = cards
        self.workload = CardsWorkload(original: cards)
        let deltaSec = max(0.0, entryEpoch - ProcessClock.processStartEpochSeconds())
        self.preMainMs = deltaSec * 1000.0
        self.processStartMono = entryMono - deltaSec
        self.hostLaunchMono = Self.environment["BENCH_HOST_LAUNCH_EPOCH_S"]
            .flatMap(Double.init)
            .map { entryMono - (entryEpoch - $0) }
        super.init()
    }

    /// `BENCH_MODE` is `run`, `warmup` or `verify`. Without it the app is just the Cards screen.
    func startIfNeeded() {
        guard displayLink == nil, mode != nil else { return }
        let link = CADisplayLink(target: self, selector: #selector(onDisplayLink(_:)))
        link.add(to: .main, forMode: .common)
        displayLink = link

        // Core Animation commits at order 2,000,000 of the same activity.
        let observer = CFRunLoopObserverCreateWithHandler(
            nil, CFRunLoopActivity.beforeWaiting.rawValue, true, CFIndex.max
        ) { [weak self] _, _ in
            MainActor.assumeIsolated { self?.onIdle() }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
        idleObserver = observer

        waitFor("first frame", timeout: 20, until: { [host] in host.isReady }) { [self] now in
            firstFrameMono = now
            if let sv = host.findScrollView() {
                contentHeightPt = Double(sv.contentSize.height)
                maxScrollOffsetPt = Double(max(0, sv.contentSize.height - sv.bounds.height))
            }
            guard host.renderedCount == 0 else { return fail("Count is \(host.renderedCount) before Add") }
            DispatchQueue.main.async { [self] in pressAdd() }
        }
    }

    private func pressAdd() {
        waitFor("Add press", until: { [host] in host.renderedCount == 1 }) { [self] now in
            usableViewportMono = now
            switch mode {
            case "warmup":
                report()
            case "verify":
                phase = .verifying
                verifyUpdates()
            default:
                phase = .settling(until: now + 0.8) { [self] in beginScroll() }
            }
        }
        host.triggerAddAction()
    }

    private func waitFor(
        _ what: String,
        timeout: CFTimeInterval = 3,
        until isDone: @escaping () -> Bool,
        finish: @escaping (CFTimeInterval) -> Void
    ) {
        precondition(wait == nil, "one wait at a time")
        wait = Wait(what: what, deadline: CACurrentMediaTime() + timeout, isDone: isDone, finish: finish)
    }

    private func onIdle() {
        guard let current = wait, current.isDone() else { return }
        // Does nothing if Core Animation has already committed.
        CATransaction.flush()
        wait = nil
        current.finish(CACurrentMediaTime())
    }

    // MARK: - Updates

    private func timeUpdate(_ kind: BenchUpdateKind, whileScrolling: Bool, then: @escaping () -> Void = {}) {
        let update = workload.next(kind)
        updatesPlanned += 1
        guard !host.shows(update) else {
            return fail("\(kind) \(update.tick) is already visible before it is applied")
        }
        let start = CACurrentMediaTime()
        waitFor("\(kind) \(update.tick)", until: { [host] in host.shows(update) }) { [self] now in
            samples.append(UpdateSample(
                kind: kind,
                tick: update.tick,
                whileScrolling: whileScrolling,
                commitMs: (now - start) * 1000.0
            ))
            awaitingFrameSince = start
            then()
        }
        do {
            try host.apply(update)
        } catch {
            fail("\(kind) \(update.tick): \(error)")
        }
    }

    // MARK: - Phases

    private func beginScroll() {
        settledMemory = ProcessClock.readMemory()
        peakFootprintBytes = settledMemory.physFootprintBytes
        peakResidentBytes = settledMemory.peakResidentBytes
        let now = CACurrentMediaTime()
        lastMemSampleAt = now
        lastScrollY = host.findScrollView()?.contentOffset.y ?? 0
        phase = .scrolling(start: now, lastEditAt: now)
    }

    @objc private func onDisplayLink(_ link: CADisplayLink) {
        let now = CACurrentMediaTime()
        if let problem = host.problem { return fail(problem) }
        if let wait, now > wait.deadline {
            return fail("Timed out: \(wait.what)")
        }
        if let start = awaitingFrameSince {
            awaitingFrameSince = nil
            samples[samples.count - 1].frameMs = (now - start) * 1000.0
        }

        switch phase {
        case .launching, .verifying, .done:
            break

        case let .settling(until, next):
            if now >= until { next() }

        case let .scrolling(start, lastEditAt):
            scrollRecorder.record(timestamp: link.timestamp, targetTimestamp: link.targetTimestamp)
            samplePeakMemory(now: now)
            let elapsed = now - start
            if elapsed >= scrollSeconds {
                guard wait == nil else { return }
                host.findScrollView()?.setContentOffset(.zero, animated: false)
                phase = .burst(nextAt: now + 0.25)
                return
            }
            // Six full sweeps down and up.
            if let sv = host.findScrollView() {
                let maxY = max(0, sv.contentSize.height - sv.bounds.height)
                let wave = 0.5 - 0.5 * cos(elapsed / scrollSeconds * 6.0 * 2.0 * Double.pi)
                let targetY = CGFloat(wave) * maxY
                scrolledDistancePt += Double(abs(targetY - lastScrollY))
                lastScrollY = targetY
                sv.setContentOffset(CGPoint(x: 0, y: targetY), animated: false)
            }
            if now - lastEditAt >= 0.5, wait == nil {
                phase = .scrolling(start: start, lastEditAt: now)
                timeUpdate(.edit, whileScrolling: true)
            }

        case let .burst(nextAt):
            updatesRecorder.record(timestamp: link.timestamp, targetTimestamp: link.targetTimestamp)
            samplePeakMemory(now: now)
            guard wait == nil, now >= nextAt else { return }
            guard !burst.isEmpty else {
                phase = .settling(until: now + 0.8) { [self] in
                    postRunMemory = ProcessClock.readMemory()
                    peakFootprintBytes = max(peakFootprintBytes, postRunMemory.physFootprintBytes)
                    peakResidentBytes = max(peakResidentBytes, postRunMemory.peakResidentBytes)
                    report()
                }
                return
            }
            timeUpdate(burst.removeFirst(), whileScrolling: false) { [self] in
                phase = .burst(nextAt: CACurrentMediaTime() + 0.16)
            }
        }
    }

    private func samplePeakMemory(now: CFTimeInterval) {
        if now - lastMemSampleAt < 0.2 { return }
        lastMemSampleAt = now
        let snap = ProcessClock.readMemory()
        peakFootprintBytes = max(peakFootprintBytes, snap.physFootprintBytes)
        peakResidentBytes = max(peakResidentBytes, snap.peakResidentBytes)
    }

    // MARK: - Verify mode: holds each state on screen while the runner reads a screenshot

    private struct VerifyStage: Encodable {
        let name: String
        /// Text that must be on screen, and at least how often.
        let expect: [String: Int]
        let absent: [String]
    }

    private func verifyUpdates() {
        let edit = workload.next(.edit)
        let editedTitle = edit.card.title
        hold(VerifyStage(name: "count", expect: ["Count: 1": 1, original[0].title: 1], absent: ["Update 1"])) { [self] in
            scrollToCard(edit.cardId)
            hold(VerifyStage(name: "before-edit", expect: [editedTitle: 1], absent: ["Update 1"])) { [self] in
                show(edit) { [self] in
                    hold(VerifyStage(name: "edit", expect: [editedTitle: 1, "Update 1": 1], absent: [])) { [self] in
                        host.findScrollView()?.setContentOffset(.zero, animated: false)
                        let reorder = workload.next(.reorder)
                        show(reorder) { [self] in
                            hold(VerifyStage(
                                name: "reorder", expect: [reorder.card.title: 1, original[0].title: 1], absent: ["Update 3"]
                            )) { [self] in
                                show(workload.next(.bulk)) { [self] in
                                    hold(VerifyStage(name: "bulk", expect: ["Update 3": 3], absent: [])) { [self] in
                                        report()
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private func show(_ update: CardsUpdate, then: @escaping () -> Void) {
        guard !host.shows(update) else { return fail("\(update.kind) is already visible") }
        waitFor("\(update.kind)", until: { [host] in host.shows(update) }) { _ in then() }
        do { try host.apply(update) } catch { fail("\(update.kind): \(error)") }
    }

    private func hold(_ stage: VerifyStage, then: @escaping () -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [self] in
            BenchResultWriter.write(stage, to: "stage-\(stage.name).json")
            pollAck(stage.name, then: then)
        }
    }

    private func pollAck(_ name: String, then: @escaping () -> Void) {
        if FileManager.default.fileExists(atPath: BenchResultWriter.url("ack-\(name)").path) { return then() }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [self] in pollAck(name, then: then) }
    }

    /// Estimates the row's offset from its text, then centres it. The screenshot check confirms it.
    private func scrollToCard(_ id: Int) {
        guard let sv = host.findScrollView() else { return }
        let font = UIFont.preferredFont(forTextStyle: .body)
        let width = sv.bounds.width - 24
        let top = original.prefix { $0.id != id }.reduce(CGFloat(0)) { sum, card in
            let size = (card.body as NSString).boundingRect(
                with: CGSize(width: width, height: .greatestFiniteMagnitude),
                options: [.usesLineFragmentOrigin],
                attributes: [.font: font],
                context: nil
            )
            return sum + ceil(size.height) + 12 + 24 + 4 + 12 + 8
        }
        sv.setContentOffset(CGPoint(x: 0, y: max(0, top - sv.bounds.height / 3)), animated: false)
    }

    // MARK: - Report

    private func fail(_ reason: String) {
        if case .done = phase { return }
        report(failure: reason)
    }

    private func report(failure: String? = nil) {
        phase = .done
        wait = nil
        displayLink?.invalidate()
        if let idleObserver { CFRunLoopRemoveObserver(CFRunLoopGetMain(), idleObserver, .commonModes) }

        let window = host.findScrollView()?.window
        let screen = window?.windowScene?.screen
        let traits = window?.traitCollection
        let bounds = screen?.bounds ?? .zero
        func since(_ origin: CFTimeInterval, _ end: CFTimeInterval) -> Double { max(0.0, (end - origin) * 1000.0) }

        BenchResultWriter.write(BenchRunReport(
            target: host.targetName,
            failure: failure,
            bundleId: Bundle.main.bundleIdentifier ?? "unknown",
            cardCount: original.filter { host.renderedBody($0.id) != nil }.count,
            screenScale: Double(screen?.scale ?? 0),
            screenWidthPt: Double(bounds.width),
            screenHeightPt: Double(bounds.height),
            screenMaxFps: screen?.maximumFramesPerSecond ?? 0,
            contentHeightPt: contentHeightPt,
            maxScrollOffsetPt: maxScrollOffsetPt,
            scrolledDistancePt: scrolledDistancePt,
            finalCount: host.renderedCount,
            contentSizeCategory: traits?.preferredContentSizeCategory.rawValue ?? "",
            darkMode: traits?.userInterfaceStyle == .dark,
            updatesPlanned: updatesPlanned,
            preMainMs: preMainMs,
            firstFrameMs: since(processStartMono, firstFrameMono),
            usableViewportMs: since(processStartMono, usableViewportMono),
            usableAckMs: since(firstFrameMono, usableViewportMono),
            wallFirstFrameMs: hostLaunchMono.map { since($0, firstFrameMono) },
            wallUsableMs: hostLaunchMono.map { since($0, usableViewportMono) },
            scrollHitch: scrollRecorder.summarize(),
            updatesHitch: updatesRecorder.summarize(),
            overallHitch: FrameHitchRecorder.combine([scrollRecorder, updatesRecorder]),
            updates: samples,
            settledFootprintMiB: settledMemory.physFootprintMiB,
            peakFootprintMiB: Double(peakFootprintBytes) / (1024.0 * 1024.0),
            postRunFootprintMiB: postRunMemory.physFootprintMiB,
            settledResidentMiB: settledMemory.residentMiB,
            peakResidentMiB: Double(peakResidentBytes) / (1024.0 * 1024.0),
            postRunResidentMiB: postRunMemory.residentMiB
        ), to: Self.environment["BENCH_OUTPUT_NAME"] ?? "bench_result.json")
    }
}

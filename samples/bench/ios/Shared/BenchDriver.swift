import Foundation
import QuartzCore
import UIKit

@MainActor
protocol BenchHostAdapter: AnyObject {
    var targetName: String { get }
    var cardCount: Int { get }
    var currentCount: Int { get }
    var renderedCount: Int { get }
    func findScrollView() -> UIScrollView?
    func triggerAddAction()
    func applyUpdate(_ kind: BenchUpdateKind)
}

/// Runs the matched benchmark phases identically for UIKit and SwiftUI:
/// 1. First frame commit after all 200 cards are laid out in the viewport.
/// 2. First usable viewport verified by an interactive Add press (`Count: 0 -> 1`).
/// 3. Settled post-launch memory snapshot.
/// 4. Scroll + 500 ms `edit` workload with CADisplayLink hitch recording + peak memory sampling.
/// 5. Timed update burst (`edit`, `reorder`, `bulk`) with CADisplayLink hitch + per-update commit latency.
/// 6. Post-run settled memory snapshot and atomic JSON report output.
@MainActor
final class BenchDriver: NSObject {
    private let host: BenchHostAdapter
    private let processStartMono: CFTimeInterval
    private let hostLaunchMono: CFTimeInterval?
    private let preMainMs: Double

    private var displayLink: CADisplayLink?
    private var started = false

    private enum Phase {
        case waitingForFirstFrame
        case waitingForUsableVerify
        case settlingPostLaunch(until: CFTimeInterval)
        case scrolling(start: CFTimeInterval, duration: CFTimeInterval, lastEditAt: CFTimeInterval)
        case updatesBurst(stepIndex: Int, nextStepAt: CFTimeInterval, pendingStart: CFTimeInterval?, pendingKind: BenchUpdateKind?)
        case settlingPostRun(until: CFTimeInterval)
        case done
    }

    private var phase: Phase = .waitingForFirstFrame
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

    private var editLatenciesMs: [Double] = []
    private var reorderLatenciesMs: [Double] = []
    private var bulkLatenciesMs: [Double] = []

    // Deterministic update sequence: 10 edit, 10 reorder, 5 bulk.
    private let updateSequence: [BenchUpdateKind] =
        Array(repeating: .edit, count: 10)
        + Array(repeating: .reorder, count: 10)
        + Array(repeating: .bulk, count: 5)

    private var benchEnabled: Bool {
        ProcessInfo.processInfo.environment["BENCH_AUTORUN"] == "1"
    }

    private var warmupOnly: Bool {
        ProcessInfo.processInfo.environment["BENCH_WARMUP_ONLY"] == "1"
    }

    init(host: BenchHostAdapter, entryMono: CFTimeInterval, entryEpoch: Double) {
        self.host = host
        let procStartEpoch = ProcessClock.processStartEpochSeconds()
        let deltaSec = max(0.0, entryEpoch - procStartEpoch)
        self.preMainMs = deltaSec * 1000.0
        self.processStartMono = entryMono - deltaSec

        if let raw = ProcessInfo.processInfo.environment["BENCH_HOST_LAUNCH_EPOCH_S"],
           let hostEpoch = Double(raw) {
            self.hostLaunchMono = entryMono - (entryEpoch - hostEpoch)
        } else {
            self.hostLaunchMono = nil
        }
        super.init()
    }

    func startIfNeeded() {
        guard !started else { return }
        started = true
        guard benchEnabled else { return }

        let link = CADisplayLink(target: self, selector: #selector(onDisplayLink(_:)))
        link.add(to: .main, forMode: .common)
        self.displayLink = link
    }

    private func samplePeakMemory(now: CFTimeInterval) {
        if now - lastMemSampleAt < 0.2 { return }
        lastMemSampleAt = now
        let snap = ProcessClock.readMemory()
        if snap.physFootprintBytes > peakFootprintBytes {
            peakFootprintBytes = snap.physFootprintBytes
        }
        if snap.peakResidentBytes > peakResidentBytes {
            peakResidentBytes = snap.peakResidentBytes
        }
    }

    @objc private func onDisplayLink(_ link: CADisplayLink) {
        let now = CACurrentMediaTime()

        switch phase {
        case .waitingForFirstFrame:
            guard let sv = host.findScrollView() else { return }
            let viewportHeight = sv.bounds.height
            let contentHeight = sv.contentSize.height
            guard viewportHeight > 100, contentHeight > viewportHeight * 2.0 else { return }

            contentHeightPt = Double(contentHeight)
            maxScrollOffsetPt = Double(max(0, contentHeight - viewportHeight))
            firstFrameMono = now

            // Immediately schedule the interactive usability verification (Add press: 0 -> 1).
            phase = .waitingForUsableVerify
            DispatchQueue.main.async { [weak self] in
                self?.host.triggerAddAction()
            }

        case .waitingForUsableVerify:
            guard host.currentCount >= 1, host.renderedCount >= 1 else { return }
            usableViewportMono = now
            if warmupOnly {
                settledMemory = ProcessClock.readMemory()
                postRunMemory = settledMemory
                peakFootprintBytes = settledMemory.physFootprintBytes
                peakResidentBytes = settledMemory.peakResidentBytes
                phase = .done
                finishAndReport()
                return
            }
            phase = .settlingPostLaunch(until: now + 0.8)

        case .settlingPostLaunch(let until):
            if now >= until {
                settledMemory = ProcessClock.readMemory()
                peakFootprintBytes = settledMemory.physFootprintBytes
                peakResidentBytes = settledMemory.peakResidentBytes
                lastMemSampleAt = now
                scrollRecorder.reset()
                if let sv = host.findScrollView() {
                    lastScrollY = sv.contentOffset.y
                }
                let scrollDuration = Double(ProcessInfo.processInfo.environment["BENCH_SCROLL_SECS"] ?? "") ?? 5.0
                phase = .scrolling(start: now, duration: scrollDuration, lastEditAt: now)
            }

        case .scrolling(let start, let duration, var lastEditAt):
            scrollRecorder.record(timestamp: link.timestamp, targetTimestamp: link.targetTimestamp)
            samplePeakMemory(now: now)

            let elapsed = now - start
            if elapsed >= duration {
                // Reset to top before timed updates so visible cards always reflect reorder/edit/bulk.
                if let sv = host.findScrollView() {
                    sv.setContentOffset(.zero, animated: false)
                }
                updatesRecorder.reset()
                phase = .updatesBurst(stepIndex: 0, nextStepAt: now + 0.25, pendingStart: nil, pendingKind: nil)
                return
            }

            // Drive deterministic fast flings (6 full cycles down & up over the scroll window).
            if let sv = host.findScrollView() {
                let maxY = max(0, sv.contentSize.height - sv.bounds.height)
                if maxY > 0 {
                    let progress = elapsed / duration
                    let cycles = 6.0
                    let wave = 0.5 - 0.5 * cos(progress * cycles * 2.0 * Double.pi)
                    let targetY = CGFloat(wave) * maxY
                    scrolledDistancePt += Double(abs(targetY - lastScrollY))
                    lastScrollY = targetY
                    sv.setContentOffset(CGPoint(x: 0, y: targetY), animated: false)
                }
            }

            // Apply `edit` every 500 ms during scroll (matching docs/benchmarks.md).
            if now - lastEditAt >= 0.5 {
                lastEditAt = now
                host.applyUpdate(.edit)
                phase = .scrolling(start: start, duration: duration, lastEditAt: lastEditAt)
            }

        case .updatesBurst(let stepIndex, let nextStepAt, let pendingStart, let pendingKind):
            updatesRecorder.record(timestamp: link.timestamp, targetTimestamp: link.targetTimestamp)
            samplePeakMemory(now: now)

            // If an update was triggered on the previous frame, record commit latency now.
            if let pStart = pendingStart, let pKind = pendingKind {
                let latencyMs = (now - pStart) * 1000.0
                switch pKind {
                case .edit: editLatenciesMs.append(latencyMs)
                case .reorder: reorderLatenciesMs.append(latencyMs)
                case .bulk: bulkLatenciesMs.append(latencyMs)
                }
                let nextIndex = stepIndex + 1
                if nextIndex >= updateSequence.count {
                    phase = .settlingPostRun(until: now + 0.8)
                } else {
                    phase = .updatesBurst(stepIndex: nextIndex, nextStepAt: now + 0.16, pendingStart: nil, pendingKind: nil)
                }
                return
            }

            if now >= nextStepAt && stepIndex < updateSequence.count {
                let kind = updateSequence[stepIndex]
                let t0 = CACurrentMediaTime()
                host.applyUpdate(kind)
                phase = .updatesBurst(stepIndex: stepIndex, nextStepAt: nextStepAt, pendingStart: t0, pendingKind: kind)
            }

        case .settlingPostRun(let until):
            if now >= until {
                postRunMemory = ProcessClock.readMemory()
                if postRunMemory.physFootprintBytes > peakFootprintBytes {
                    peakFootprintBytes = postRunMemory.physFootprintBytes
                }
                if postRunMemory.peakResidentBytes > peakResidentBytes {
                    peakResidentBytes = postRunMemory.peakResidentBytes
                }
                phase = .done
                finishAndReport()
            }

        case .done:
            break
        }
    }

    private func finishAndReport() {
        displayLink?.invalidate()
        displayLink = nil

        let screen = host.findScrollView()?.window?.windowScene?.screen
        let bounds = screen?.bounds ?? CGRect(x: 0, y: 0, width: 393, height: 852)
        let scale = Double(screen?.scale ?? 3.0)
        let maxFps = screen?.maximumFramesPerSecond ?? 60

        let firstFrameMs = max(0.0, (firstFrameMono - processStartMono) * 1000.0)
        let usableViewportMs = max(0.0, (usableViewportMono - processStartMono) * 1000.0)
        let usableAckMs = max(0.0, (usableViewportMono - firstFrameMono) * 1000.0)
        let wallFirstFrameMs = hostLaunchMono.map { max(0.0, (firstFrameMono - $0) * 1000.0) }
        let wallUsableMs = hostLaunchMono.map { max(0.0, (usableViewportMono - $0) * 1000.0) }

        let scrollHitch = scrollRecorder.summarize()
        let updatesHitch = updatesRecorder.summarize()
        let overallHitch = FrameHitchRecorder.combine([scrollRecorder, updatesRecorder])

        let updateLatency = UpdateLatencySummary(
            editMedianMs: BenchStats.median(editLatenciesMs),
            editP95Ms: BenchStats.percentile(editLatenciesMs, 95),
            reorderMedianMs: BenchStats.median(reorderLatenciesMs),
            reorderP95Ms: BenchStats.percentile(reorderLatenciesMs, 95),
            bulkMedianMs: BenchStats.median(bulkLatenciesMs),
            bulkP95Ms: BenchStats.percentile(bulkLatenciesMs, 95)
        )

        let report = BenchRunReport(
            target: host.targetName,
            bundleId: Bundle.main.bundleIdentifier ?? "unknown",
            cardCount: host.cardCount,
            screenScale: scale,
            screenWidthPt: Double(bounds.width),
            screenHeightPt: Double(bounds.height),
            screenMaxFps: maxFps,
            contentHeightPt: contentHeightPt,
            maxScrollOffsetPt: maxScrollOffsetPt,
            scrolledDistancePt: scrolledDistancePt,
            finalCount: host.currentCount,
            preMainMs: preMainMs,
            firstFrameMs: firstFrameMs,
            usableViewportMs: usableViewportMs,
            usableAckMs: usableAckMs,
            wallFirstFrameMs: wallFirstFrameMs,
            wallUsableMs: wallUsableMs,
            scrollHitch: scrollHitch,
            updatesHitch: updatesHitch,
            overallHitch: overallHitch,
            updateLatency: updateLatency,
            settledFootprintMiB: settledMemory.physFootprintMiB,
            peakFootprintMiB: Double(peakFootprintBytes) / (1024.0 * 1024.0),
            postRunFootprintMiB: postRunMemory.physFootprintMiB,
            settledResidentMiB: settledMemory.residentMiB,
            peakResidentMiB: Double(peakResidentBytes) / (1024.0 * 1024.0),
            postRunResidentMiB: postRunMemory.residentMiB
        )

        BenchResultWriter.write(report)
    }
}

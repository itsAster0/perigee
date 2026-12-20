import Darwin
import Foundation
import QuartzCore

struct MemorySnapshot: Codable, Sendable {
    let physFootprintBytes: UInt64
    let residentBytes: UInt64
    let peakResidentBytes: UInt64

    var physFootprintMiB: Double { Double(physFootprintBytes) / (1024.0 * 1024.0) }
    var residentMiB: Double { Double(residentBytes) / (1024.0 * 1024.0) }
    var peakResidentMiB: Double { Double(peakResidentBytes) / (1024.0 * 1024.0) }
}

struct HitchSummary: Codable, Sendable {
    let durationSeconds: Double
    let expectedFrameMs: Double
    let frameCount: Int
    let hitchFrameCount: Int
    let hitchPct: Double
    let totalHitchMs: Double
    let hitchMsPerSecond: Double
    let frameMedianMs: Double
    let frameP95Ms: Double
    let frameP99Ms: Double
    let frameMaxMs: Double
}

struct UpdateLatencySummary: Codable, Sendable {
    let editMedianMs: Double
    let editP95Ms: Double
    let reorderMedianMs: Double
    let reorderP95Ms: Double
    let bulkMedianMs: Double
    let bulkP95Ms: Double
}

struct BenchRunReport: Codable, Sendable {
    let target: String
    let bundleId: String
    let cardCount: Int
    let screenScale: Double
    let screenWidthPt: Double
    let screenHeightPt: Double
    let screenMaxFps: Int
    let contentHeightPt: Double
    let maxScrollOffsetPt: Double
    let scrolledDistancePt: Double
    let finalCount: Int
    let preMainMs: Double
    let firstFrameMs: Double
    let usableViewportMs: Double
    let usableAckMs: Double
    let wallFirstFrameMs: Double?
    let wallUsableMs: Double?
    let scrollHitch: HitchSummary
    let updatesHitch: HitchSummary
    let overallHitch: HitchSummary
    let updateLatency: UpdateLatencySummary
    let settledFootprintMiB: Double
    let peakFootprintMiB: Double
    let postRunFootprintMiB: Double
    let settledResidentMiB: Double
    let peakResidentMiB: Double
    let postRunResidentMiB: Double
}

enum ProcessClock {
    static func realtimeSeconds() -> Double {
        var ts = timespec()
        clock_gettime(CLOCK_REALTIME, &ts)
        return Double(ts.tv_sec) + Double(ts.tv_nsec) / 1_000_000_000.0
    }

    static func processStartEpochSeconds() -> Double {
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        let rc = sysctl(&mib, u_int(mib.count), &info, &size, nil, 0)
        guard rc == 0 else { return realtimeSeconds() }
        let tv = info.kp_proc.p_starttime
        return Double(tv.tv_sec) + Double(tv.tv_usec) / 1_000_000.0
    }

    static func readMemory() -> MemorySnapshot {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(
            MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size
        )
        let kr: kern_return_t = withUnsafeMutablePointer(to: &info) { ptr in
            ptr.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { intPtr in
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), intPtr, &count)
            }
        }
        guard kr == KERN_SUCCESS else {
            return MemorySnapshot(physFootprintBytes: 0, residentBytes: 0, peakResidentBytes: 0)
        }
        return MemorySnapshot(
            physFootprintBytes: info.phys_footprint,
            residentBytes: info.resident_size,
            peakResidentBytes: info.resident_size_peak
        )
    }
}

final class FrameHitchRecorder {
    private var lastTimestamp: CFTimeInterval?
    private var startTime: CFTimeInterval?
    private var endTime: CFTimeInterval?
    private(set) var frameDeltasMs: [Double] = []
    private(set) var hitchDurationsMs: [Double] = []
    private(set) var expectedIntervalsMs: [Double] = []

    func reset() {
        lastTimestamp = nil
        startTime = nil
        endTime = nil
        frameDeltasMs.removeAll(keepingCapacity: true)
        hitchDurationsMs.removeAll(keepingCapacity: true)
        expectedIntervalsMs.removeAll(keepingCapacity: true)
    }

    func record(timestamp: CFTimeInterval, targetTimestamp: CFTimeInterval) {
        let expectedMs = max(1.0, (targetTimestamp - timestamp) * 1000.0)
        expectedIntervalsMs.append(expectedMs)
        if startTime == nil {
            startTime = timestamp
        }
        endTime = timestamp
        if let prev = lastTimestamp {
            let dtMs = (timestamp - prev) * 1000.0
            frameDeltasMs.append(dtMs)
            // Count a hitch when frame interval exceeds expected cadence by >25% (at least ~4.2 ms at 60 Hz).
            if dtMs > expectedMs * 1.25 {
                hitchDurationsMs.append(max(0.0, dtMs - expectedMs))
            }
        }
        lastTimestamp = timestamp
    }

    func summarize() -> HitchSummary {
        let duration = max(0.001, (endTime ?? 0) - (startTime ?? 0))
        let expected = BenchStats.median(expectedIntervalsMs)
        let count = frameDeltasMs.count
        let hitchCount = hitchDurationsMs.count
        let totalHitch = hitchDurationsMs.reduce(0.0, +)
        let pct = count > 0 ? (Double(hitchCount) * 100.0 / Double(count)) : 0.0
        return HitchSummary(
            durationSeconds: duration,
            expectedFrameMs: expected > 0 ? expected : (1000.0 / 60.0),
            frameCount: count,
            hitchFrameCount: hitchCount,
            hitchPct: pct,
            totalHitchMs: totalHitch,
            hitchMsPerSecond: totalHitch / duration,
            frameMedianMs: BenchStats.median(frameDeltasMs),
            frameP95Ms: BenchStats.percentile(frameDeltasMs, 95),
            frameP99Ms: BenchStats.percentile(frameDeltasMs, 99),
            frameMaxMs: frameDeltasMs.max() ?? 0.0
        )
    }

    static func combine(_ parts: [FrameHitchRecorder]) -> HitchSummary {
        var deltas: [Double] = []
        var hitches: [Double] = []
        var expecteds: [Double] = []
        var totalDuration = 0.0
        for p in parts {
            deltas.append(contentsOf: p.frameDeltasMs)
            hitches.append(contentsOf: p.hitchDurationsMs)
            expecteds.append(contentsOf: p.expectedIntervalsMs)
            totalDuration += max(0.0, (p.endTime ?? 0) - (p.startTime ?? 0))
        }
        let duration = max(0.001, totalDuration)
        let expected = BenchStats.median(expecteds)
        let count = deltas.count
        let hitchCount = hitches.count
        let totalHitch = hitches.reduce(0.0, +)
        let pct = count > 0 ? (Double(hitchCount) * 100.0 / Double(count)) : 0.0
        return HitchSummary(
            durationSeconds: duration,
            expectedFrameMs: expected > 0 ? expected : (1000.0 / 60.0),
            frameCount: count,
            hitchFrameCount: hitchCount,
            hitchPct: pct,
            totalHitchMs: totalHitch,
            hitchMsPerSecond: totalHitch / duration,
            frameMedianMs: BenchStats.median(deltas),
            frameP95Ms: BenchStats.percentile(deltas, 95),
            frameP99Ms: BenchStats.percentile(deltas, 99),
            frameMaxMs: deltas.max() ?? 0.0
        )
    }
}

enum BenchStats {
    static func median(_ values: [Double]) -> Double {
        guard !values.isEmpty else { return 0.0 }
        let sorted = values.sorted()
        let mid = sorted.count / 2
        if sorted.count % 2 == 1 {
            return sorted[mid]
        }
        return (sorted[mid - 1] + sorted[mid]) * 0.5
    }

    static func percentile(_ values: [Double], _ p: Double) -> Double {
        guard !values.isEmpty else { return 0.0 }
        let sorted = values.sorted()
        let idx = max(0, min(sorted.count - 1, Int(ceil(p / 100.0 * Double(sorted.count))) - 1))
        return sorted[idx]
    }
}

enum BenchResultWriter {
    static func write(_ report: BenchRunReport) {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        guard let data = try? encoder.encode(report) else { return }

        if let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first {
            let fileName = ProcessInfo.processInfo.environment["BENCH_OUTPUT_NAME"] ?? "bench_result.json"
            let url = docs.appendingPathComponent(fileName)
            try? data.write(to: url, options: .atomic)
        }
        if let jsonString = String(data: data, encoding: .utf8) {
            print("PERIGEE_IOS_BENCH_BEGIN")
            print(jsonString)
            print("PERIGEE_IOS_BENCH_END")
            fflush(stdout)
        }
    }
}

public struct DndStatus: Sendable, Equatable {
    public let supported, granted: Bool
}

public struct DndWindow: Sendable, Equatable {
    public let fromMs, toMs: Int64
    public let label: String

    public init(fromMs: Int64, toMs: Int64, label: String) {
        self.fromMs = fromMs
        self.toMs = toMs
        self.label = label
    }
}

public enum DndError: String, Error { case unsupported }

/// iOS lets no app switch a Focus, so only `status` answers.
public struct Dnd: Sendable {
    public init() {}
    public func status() -> DndStatus { DndStatus(supported: false, granted: false) }
    public func openAccessSettings() throws -> Bool { throw DndError.unsupported }
    public func setRule(name: String, triggerDescription: String, windows: [DndWindow]) throws -> Bool {
        throw DndError.unsupported
    }
    public func removeRule() throws -> Bool { throw DndError.unsupported }
}

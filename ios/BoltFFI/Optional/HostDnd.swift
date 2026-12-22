import PerigeeBridge
import PerigeeDnd

final class HostDnd: PlatformDnd, Sendable {
    let host = Dnd()
    func status() -> PlatformDndStatus {
        let status = host.status()
        return PlatformDndStatus(supported: status.supported, granted: status.granted)
    }
    func openAccessSettings() throws -> Bool { try host.openAccessSettings() }
    func setRule(name: String, triggerDescription: String, windows: [PlatformDndWindow]) throws -> Bool {
        try host.setRule(name: name, triggerDescription: triggerDescription, windows: windows.map {
            DndWindow(fromMs: $0.fromMs, toMs: $0.toMs, label: $0.label)
        })
    }
    func removeRule() throws -> Bool { try host.removeRule() }
}

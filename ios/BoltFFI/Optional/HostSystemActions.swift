import PerigeeBridge
import PerigeeUIKit
import UIKit

final class HostSystemActions: PlatformSystemActions, @unchecked Sendable {
    private let actions: PerigeeSystemActions

    @MainActor init(presenter: UIViewController) {
        actions = PerigeeSystemActions(presenter: presenter)
    }

    private final class Outcome<T>: @unchecked Sendable {
        let ready = DispatchSemaphore(value: 0)
        var value: T
        init(_ value: T) { self.value = value }
    }

    private func wait<T>(
        timeout: TimeInterval = 30,
        fallback: T,
        _ body: @escaping @MainActor (PerigeeSystemActions, @escaping (T) -> Void) -> Void
    ) -> T {
        guard !Thread.isMainThread else { return fallback }
        let outcome = Outcome(fallback)
        DispatchQueue.main.async { [actions] in
            MainActor.assumeIsolated {
                body(actions) { value in
                    outcome.value = value
                    outcome.ready.signal()
                }
            }
        }
        guard outcome.ready.wait(timeout: .now() + timeout) == .success else { return fallback }
        return outcome.value
    }

    private func wait(
        timeout: TimeInterval = 30,
        _ body: @escaping @MainActor (PerigeeSystemActions, @escaping (Bool) -> Void) -> Void
    ) -> Bool {
        wait(timeout: timeout, fallback: false, body)
    }

    func openFile(file: PlatformFile) throws -> Bool {
        let url = URL(fileURLWithPath: file.path)
        let name = file.name
        return wait { actions, done in actions.openFile(url: url, displayName: name, completion: done) }
    }

    func printFile(file: PlatformFile) throws -> Bool {
        let url = URL(fileURLWithPath: file.path)
        let name = file.name
        return wait { actions, done in actions.printFile(url: url, displayName: name, completion: done) }
    }

    func share(files: [PlatformFile], text: String?, title: String?) throws -> Bool {
        let shared = files.map { PerigeeSharedFile(url: URL(fileURLWithPath: $0.path), displayName: $0.name) }
        return wait { actions, done in actions.share(files: shared, text: text, title: title, completion: done) }
    }

    func openUrl(url: String, inApp: Bool) throws -> Bool {
        guard let link = URL(string: url) else { return false }
        return wait { actions, done in actions.openURL(link, inApp: inApp, completion: done) }
    }

    func openAppSettings(page: String) throws -> Bool {
        wait { actions, done in actions.openAppSettings(page: page, completion: done) }
    }

    func exportFile(file: PlatformFile) throws -> Bool {
        let url = URL(fileURLWithPath: file.path)
        let name = file.name
        return wait { actions, done in actions.exportFile(url: url, displayName: name, completion: done) }
    }

    func haptic(kind: String) throws -> Bool {
        wait { actions, done in done(actions.haptic(kind: kind)) }
    }

    /// The prompt waits on the user, so it gets longer than the other actions.
    func confirmDeviceOwner(reason: String) throws -> Bool {
        wait(timeout: 120) { actions, done in actions.confirmDeviceOwner(reason: reason, completion: done) }
    }

    func confirmDeviceOwnerStatus(reason: String) throws -> String {
        wait(timeout: 120, fallback: "unavailable") { actions, done in
            actions.confirmDeviceOwnerStatus(reason: reason, completion: done)
        }
    }

    func copyText(text: String, label: String?, sensitive: Bool) throws -> Bool {
        wait { actions, done in done(actions.copyText(text, sensitive: sensitive)) }
    }

    /// iOS may ask the user first.
    func readText() throws -> String? {
        wait(timeout: 120, fallback: nil as String?) { actions, done in done(actions.readText()) }
    }

    func saveCredentials(username: String, password: String) throws -> Bool {
        wait(timeout: 120) { actions, done in
            actions.saveCredentials(username: username, password: password, completion: done)
        }
    }

    func pickCredentials(domain: String?) throws -> PlatformCredential? {
        wait(timeout: 120, fallback: nil as PlatformCredential?) { actions, done in
            actions.pickCredentials(domain: domain) { picked in
                done(picked.map { PlatformCredential(username: $0.username, password: $0.password) })
            }
        }
    }
}

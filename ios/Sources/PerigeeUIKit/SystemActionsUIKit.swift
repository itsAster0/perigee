#if canImport(UIKit)
import Foundation
import LocalAuthentication
import SafariServices
import Security
import UIKit

/// File descriptor passed to `PerigeeSystemActions.share(files:...)` carrying an optional
/// user-visible display name (used so OS share/preview sheets show e.g. `Report.pdf` instead of
/// an opaque disk blob name like `f_0001a2.pdf`).
public struct PerigeeSharedFile: Equatable, Sendable {
    public let url: URL
    public let displayName: String?

    public init(url: URL, displayName: String? = nil) {
        self.url = url
        self.displayName = displayName
    }
}

/// Lightweight host helper implementing iOS OS system actions (`@perigee/system`) and Files export
/// (`@perigee/files` `export`) with zero third-party dependencies:
/// - `openFile`: presents `UIDocumentInteractionController` preview (falling back to Open In menu,
///   returning `false` when no handler can present the file), materializing a hard-linked named
///   alias when `displayName` differs from the blob filename on disk.
/// - `printFile`: presents `UIPrintInteractionController` with `printingItem = fileURL` (using a
///   named alias when `displayName` is set), returning `false` when printing is unavailable.
/// - `share`: presents `UIActivityViewController` supporting multiple files + optional text/subject
///   with named aliases and automatic temporary alias cleanup.
/// - `openURL`: presents `SFSafariViewController` when `inApp == true` (for `http`/`https`), or
///   opens via `UIApplication.shared.open` otherwise.
/// - `exportFile`: presents `UIDocumentPickerViewController(forExporting:asCopy:)`.
public final class PerigeeSystemActions: NSObject, UIDocumentInteractionControllerDelegate, UIDocumentPickerDelegate {
    private weak var presenter: UIViewController?
    private var activeDocController: UIDocumentInteractionController?
    private var activeDocAliasDir: URL?
    private var activeExportAliasDir: URL?

    public init(presenter: UIViewController) {
        self.presenter = presenter
    }

    /// Sanitizes a user-visible filename for safe alias creation inside the app's temporary
    /// directory (stripping path separators and control characters).
    public static func sanitizeDisplayName(_ raw: String) -> String {
        let last = raw.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? ""
        let trimmed = last.trimmingCharacters(in: .whitespacesAndNewlines)
        let scalars = trimmed.unicodeScalars.filter { scalar in
            !CharacterSet.controlCharacters.contains(scalar) && scalar != "/" && scalar != "\\" && scalar.value != 0
        }
        let cleaned = String(String.UnicodeScalarView(scalars)).trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.isEmpty || cleaned == "." || cleaned == ".." {
            return ""
        }
        return String(cleaned.prefix(180))
    }

    /// Materializes a zero-copy hard link (falling back to copy) at
    /// `<tmp>/perigee-shared/<uuid>/<sanitizedName>` whenever `displayName` is non-empty and
    /// differs from `url.lastPathSegment`. Returns `(resolvedURL, aliasDirToCleanUp)`.
    public static func materializeNamedAlias(for url: URL, displayName: String?) -> (url: URL, cleanupDir: URL?) {
        guard let displayName else { return (url, nil) }
        let safeName = sanitizeDisplayName(displayName)
        guard !safeName.isEmpty, safeName != url.lastPathComponent else {
            return (url, nil)
        }
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("perigee-shared", isDirectory: true)
        sweepStaleAliases(in: root, maxAgeSeconds: 3600)
        let dir = root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let alias = dir.appendingPathComponent(safeName, isDirectory: false)
        do {
            try fm.createDirectory(at: dir, withIntermediateDirectories: true)
            do {
                try fm.linkItem(at: url, to: alias)
            } catch {
                try fm.copyItem(at: url, to: alias)
            }
            return (alias, dir)
        } catch {
            try? fm.removeItem(at: dir)
            return (url, nil)
        }
    }

    private static func sweepStaleAliases(in root: URL, maxAgeSeconds: TimeInterval) {
        let fm = FileManager.default
        guard let entries = try? fm.contentsOfDirectory(
            at: root,
            includingPropertiesForKeys: [.contentModificationDateKey],
            options: [.skipsHiddenFiles]
        ) else { return }
        let cutoff = Date().addingTimeInterval(-maxAgeSeconds)
        for entry in entries {
            if let values = try? entry.resourceValues(forKeys: [.contentModificationDateKey]),
               let modified = values.contentModificationDate,
               modified < cutoff
            {
                try? fm.removeItem(at: entry)
            }
        }
    }

    private static func removeCleanupDirs(_ dirs: [URL]) {
        let fm = FileManager.default
        for dir in dirs {
            try? fm.removeItem(at: dir)
        }
    }

    /// Presents a native document preview or Open-In menu for `url`. Calls `completion(false)` if
    /// the file does not exist or cannot be presented.
    @MainActor
    public func openFile(url: URL, displayName: String? = nil, completion: @escaping (Bool) -> Void) {
        guard let presenter, FileManager.default.fileExists(atPath: url.path) else {
            completion(false)
            return
        }
        if let prevDir = activeDocAliasDir {
            Self.removeCleanupDirs([prevDir])
            activeDocAliasDir = nil
        }
        let materialized = Self.materializeNamedAlias(for: url, displayName: displayName)
        let controller = UIDocumentInteractionController(url: materialized.url)
        if let displayName {
            let safe = Self.sanitizeDisplayName(displayName)
            if !safe.isEmpty {
                controller.name = safe
            }
        }
        controller.delegate = self
        activeDocController = controller
        activeDocAliasDir = materialized.cleanupDir
        if controller.presentPreview(animated: true) {
            completion(true)
            return
        }
        let anchor = presenter.view.bounds
        let presented = controller.presentOpenInMenu(from: anchor, in: presenter.view, animated: true)
        if !presented {
            activeDocController = nil
            if let dir = activeDocAliasDir {
                Self.removeCleanupDirs([dir])
                activeDocAliasDir = nil
            }
        }
        completion(presented)
    }

    /// Presents the iOS print sheet (`UIPrintInteractionController`) with `printingItem = fileURL`
    /// (materializing a named alias when `displayName` differs from the blob filename on disk).
    /// Calls `completion(false)` when printing is unavailable or the file cannot be printed.
    @MainActor
    public func printFile(url: URL, displayName: String? = nil, completion: @escaping (Bool) -> Void) {
        guard UIPrintInteractionController.isPrintingAvailable,
              FileManager.default.fileExists(atPath: url.path)
        else {
            completion(false)
            return
        }
        let materialized = Self.materializeNamedAlias(for: url, displayName: displayName)
        guard UIPrintInteractionController.canPrint(materialized.url) else {
            if let cleanupDir = materialized.cleanupDir {
                Self.removeCleanupDirs([cleanupDir])
            }
            completion(false)
            return
        }
        let controller = UIPrintInteractionController.shared
        let printInfo = UIPrintInfo(dictionary: nil)
        printInfo.outputType = .general
        let safeJobName = displayName.map(Self.sanitizeDisplayName).flatMap { $0.isEmpty ? nil : $0 }
        printInfo.jobName = safeJobName ?? materialized.url.lastPathComponent
        controller.printInfo = printInfo
        controller.printingItem = materialized.url

        let cleanupDir = materialized.cleanupDir
        let handler: UIPrintInteractionController.CompletionHandler = { _, _, _ in
            if let cleanupDir {
                Self.removeCleanupDirs([cleanupDir])
            }
        }
        let presented: Bool
        if UIDevice.current.userInterfaceIdiom == .pad, let view = presenter?.view {
            let rect = CGRect(x: view.bounds.midX, y: view.bounds.midY, width: 1, height: 1)
            presented = controller.present(from: rect, in: view, animated: true, completionHandler: handler)
        } else {
            presented = controller.present(animated: true, completionHandler: handler)
        }
        if !presented, let cleanupDir {
            Self.removeCleanupDirs([cleanupDir])
        }
        completion(presented)
    }

    /// Presents the iOS share sheet (`UIActivityViewController`) with optional files, text, and title.
    @MainActor
    public func share(
        fileURLs: [URL],
        text: String?,
        title: String?,
        completion: @escaping (Bool) -> Void
    ) {
        share(
            files: fileURLs.map { PerigeeSharedFile(url: $0, displayName: nil) },
            text: text,
            title: title,
            completion: completion
        )
    }

    /// Presents the iOS share sheet (`UIActivityViewController`) for named files, optional text,
    /// and optional subject title, cleaning up temporary hard-linked aliases once dismissed.
    @MainActor
    public func share(
        files: [PerigeeSharedFile],
        text: String?,
        title: String?,
        completion: @escaping (Bool) -> Void
    ) {
        guard let presenter else {
            completion(false)
            return
        }
        var items: [Any] = []
        var cleanupDirs: [URL] = []
        if let text, !text.isEmpty {
            items.append(text)
        }
        for entry in files {
            if !FileManager.default.fileExists(atPath: entry.url.path) {
                Self.removeCleanupDirs(cleanupDirs)
                completion(false)
                return
            }
            let materialized = Self.materializeNamedAlias(for: entry.url, displayName: entry.displayName)
            items.append(materialized.url)
            if let dir = materialized.cleanupDir {
                cleanupDirs.append(dir)
            }
        }
        guard !items.isEmpty else {
            Self.removeCleanupDirs(cleanupDirs)
            completion(false)
            return
        }
        let sheet = UIActivityViewController(activityItems: items, applicationActivities: nil)
        if !cleanupDirs.isEmpty {
            let dirsToClean = cleanupDirs
            sheet.completionWithItemsHandler = { _, _, _, _ in
                Self.removeCleanupDirs(dirsToClean)
            }
        }
        if let title, !title.isEmpty {
            sheet.setValue(title, forKey: "subject")
        }
        if let popover = sheet.popoverPresentationController {
            popover.sourceView = presenter.view
            popover.sourceRect = CGRect(
                x: presenter.view.bounds.midX,
                y: presenter.view.bounds.midY,
                width: 1,
                height: 1
            )
            popover.permittedArrowDirections = []
        }
        presenter.present(sheet, animated: true) {
            completion(true)
        }
    }

    /// Opens `url` in `SFSafariViewController` when `inApp == true` (for `http`/`https`) or in the
    /// system browser via `UIApplication.shared.open` otherwise.
    @MainActor
    public func openURL(_ url: URL, inApp: Bool, completion: @escaping (Bool) -> Void) {
        let scheme = url.scheme?.lowercased()
        if inApp, scheme == "http" || scheme == "https", let presenter {
            let safari = SFSafariViewController(url: url)
            presenter.present(safari, animated: true) {
                completion(true)
            }
            return
        }
        UIApplication.shared.open(url, options: [:]) { success in
            completion(success)
        }
    }

    /// Ordered candidate Settings URLs for `openAppSettings(page:)`, falling back to the app's
    /// general settings page (`UIApplication.openSettingsURLString`).
    internal static func appSettingsURLs(for page: String) -> [URL] {
        let details = URL(string: UIApplication.openSettingsURLString)
        let primary: URL?
        switch page {
        case "notifications", "promoted_notifications":
            primary = URL(string: UIApplication.openNotificationSettingsURLString)
        default:
            primary = nil
        }
        var urls: [URL] = []
        if let primary { urls.append(primary) }
        if let details, !urls.contains(details) { urls.append(details) }
        return urls
    }

    /// Opens one of this app's own iOS Settings pages (`"details"`, `"notifications"`, or
    /// `"promoted_notifications"`), falling back to the app's settings page.
    @MainActor
    public func openAppSettings(page: String = "details", completion: @escaping (Bool) -> Void) {
        let urls = Self.appSettingsURLs(for: page)
        func tryNext(_ index: Int) {
            guard index < urls.count else {
                completion(false)
                return
            }
            UIApplication.shared.open(urls[index], options: [:]) { success in
                if success {
                    completion(true)
                } else {
                    tryNext(index + 1)
                }
            }
        }
        tryNext(0)
    }

    /// Triggers a platform haptic feedback event (`tick`, `toggle_on`, `toggle_off`, `confirm`,
    /// `reject`, `threshold`, `long_press`, `open`) via UIKit feedback generators.
    @MainActor
    @discardableResult
    public static func triggerHaptic(_ kind: String) -> Bool {
        switch kind {
        case "tick":
            let gen = UISelectionFeedbackGenerator()
            gen.prepare()
            gen.selectionChanged()
        case "toggle_on":
            let gen = UIImpactFeedbackGenerator(style: .light)
            gen.prepare()
            gen.impactOccurred()
        case "toggle_off":
            let gen = UIImpactFeedbackGenerator(style: .soft)
            gen.prepare()
            gen.impactOccurred()
        case "confirm":
            let gen = UINotificationFeedbackGenerator()
            gen.prepare()
            gen.notificationOccurred(.success)
        case "reject":
            let gen = UINotificationFeedbackGenerator()
            gen.prepare()
            gen.notificationOccurred(.error)
        case "threshold":
            let gen = UIImpactFeedbackGenerator(style: .rigid)
            gen.prepare()
            gen.impactOccurred()
        case "long_press":
            let gen = UIImpactFeedbackGenerator(style: .heavy)
            gen.prepare()
            gen.impactOccurred()
        case "open":
            let gen = UIImpactFeedbackGenerator(style: .medium)
            gen.prepare()
            gen.impactOccurred()
        default:
            let gen = UISelectionFeedbackGenerator()
            gen.prepare()
            gen.selectionChanged()
        }
        return true
    }

    /// Triggers a platform haptic feedback event on the main actor.
    @MainActor
    @discardableResult
    public func haptic(kind: String) -> Bool {
        Self.triggerHaptic(kind)
    }

    /// Prompts the user to authenticate via Face ID / Touch ID or device passcode using
    /// `LocalAuthentication.LAContext` (`.deviceOwnerAuthentication`).
    public func confirmDeviceOwner(
        reason: String,
        passWithoutLock: Bool = false,
        completion: @escaping @Sendable (Bool) -> Void
    ) {
        confirmDeviceOwnerStatus(reason: reason) { status in
            switch status {
            case "passed":
                completion(true)
            case "no_lock":
                completion(passWithoutLock)
            default:
                completion(false)
            }
        }
    }

    /// Prompts the user to authenticate via Face ID / Touch ID or device passcode and returns a
    /// structured status: `"passed"`, `"cancelled"`, `"no_lock"`, or `"unavailable"`.
    public func confirmDeviceOwnerStatus(
        reason: String,
        completion: @escaping @Sendable (String) -> Void
    ) {
        let context = LAContext()
        var authError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &authError) else {
            completion(Self.classifyAuthError(authError))
            return
        }
        let prompt = reason.trimmingCharacters(in: .whitespacesAndNewlines)
        let localizedReason = prompt.isEmpty ? "Confirm your identity" : prompt
        context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: localizedReason) { success, evalError in
            if success {
                completion("passed")
            } else {
                completion(Self.classifyAuthError(evalError as NSError?))
            }
        }
    }

    internal static func classifyAuthError(_ error: NSError?) -> String {
        guard let error, error.domain == LAErrorDomain, let code = LAError.Code(rawValue: error.code) else {
            return "unavailable"
        }
        switch code {
        case .passcodeNotSet:
            return "no_lock"
        case .userCancel, .systemCancel, .appCancel, .userFallback:
            return "cancelled"
        default:
            return "unavailable"
        }
    }

    /// Saves or updates a username/password pair in the app's Keychain (scoped by `domain` or
    /// bundle identifier, `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`).
    public func saveCredentials(
        username: String,
        password: String,
        domain: String? = nil,
        completion: @escaping @Sendable (Bool) -> Void
    ) {
        let user = username.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !user.isEmpty, !password.isEmpty, let passwordData = password.data(using: .utf8) else {
            completion(false)
            return
        }
        let service = Self.credentialServiceName(domain: domain)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: user,
        ]
        let attributes: [String: Any] = [
            kSecValueData as String: passwordData,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
        ]
        var status = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if status == errSecItemNotFound {
            var addQuery = query
            addQuery[kSecValueData as String] = passwordData
            addQuery[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            status = SecItemAdd(addQuery as CFDictionary, nil)
        }
        completion(status == errSecSuccess)
    }

    /// Retrieves a previously saved username/password pair from the app's Keychain for `domain`
    /// (or the default bundle service), returning `nil` if none is stored.
    public func pickCredentials(
        domain: String? = nil,
        completion: @escaping @Sendable ((username: String, password: String)?) -> Void
    ) {
        let service = Self.credentialServiceName(domain: domain)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecReturnAttributes as String: true,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess,
              let dict = item as? [String: Any],
              let account = dict[kSecAttrAccount as String] as? String,
              let data = dict[kSecValueData as String] as? Data,
              let password = String(data: data, encoding: .utf8)
        else {
            completion(nil)
            return
        }
        completion((username: account, password: password))
    }

    /// Copies plain UTF-8 text to the iOS pasteboard. When `sensitive` is true, marks
    /// the pasteboard item `.localOnly` so Handoff / Universal Clipboard does not sync secrets.
    @MainActor
    @discardableResult
    public func copyText(_ text: String, sensitive: Bool = false) -> Bool {
        guard !text.isEmpty else { return false }
        if sensitive {
            UIPasteboard.general.setItems(
                [["public.utf8-plain-text": text]],
                options: [.localOnly: true]
            )
        } else {
            UIPasteboard.general.string = text
        }
        return true
    }

    /// Reads plain text from the clipboard, or `nil` when it is empty, holds something else or the
    /// user refuses. iOS may ask the user on every read, so nothing else may read the clipboard,
    /// and nothing keeps the result.
    @MainActor
    public func readText() -> String? {
        Self.plainText(on: .general)
    }

    static func plainText(on pasteboard: UIPasteboard) -> String? {
        // Looking at the kind is no read, so a copied image causes no question.
        guard pasteboard.hasStrings, let text = pasteboard.string, !text.isEmpty else { return nil }
        return text
    }

    private static func credentialServiceName(domain: String?) -> String {
        let trimmed = domain?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !trimmed.isEmpty {
            return "perigee.credentials.\(trimmed)"
        }
        return "\(Bundle.main.bundleIdentifier ?? "dev.perigee.app").credentials"
    }

    /// Presents the iOS Files export sheet for `url` (using a named alias when `displayName` is set).
    @MainActor
    public func exportFile(url: URL, displayName: String? = nil, completion: @escaping (Bool) -> Void) {
        guard let presenter, FileManager.default.fileExists(atPath: url.path) else {
            completion(false)
            return
        }
        if let prevDir = activeExportAliasDir {
            Self.removeCleanupDirs([prevDir])
            activeExportAliasDir = nil
        }
        let materialized = Self.materializeNamedAlias(for: url, displayName: displayName)
        activeExportAliasDir = materialized.cleanupDir
        let picker = UIDocumentPickerViewController(forExporting: [materialized.url], asCopy: true)
        picker.delegate = self
        presenter.present(picker, animated: true) {
            completion(true)
        }
    }

    // MARK: - UIDocumentInteractionControllerDelegate

    public func documentInteractionControllerViewControllerForPreview(
        _ controller: UIDocumentInteractionController
    ) -> UIViewController {
        presenter ?? UIViewController()
    }

    public func documentInteractionControllerDidEndPreview(_ controller: UIDocumentInteractionController) {
        if activeDocController === controller {
            activeDocController = nil
            if let dir = activeDocAliasDir {
                Self.removeCleanupDirs([dir])
                activeDocAliasDir = nil
            }
        }
    }

    public func documentInteractionControllerDidDismissOpenInMenu(_ controller: UIDocumentInteractionController) {
        if activeDocController === controller {
            activeDocController = nil
            if let dir = activeDocAliasDir {
                Self.removeCleanupDirs([dir])
                activeDocAliasDir = nil
            }
        }
    }

    // MARK: - UIDocumentPickerDelegate

    public func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        if let dir = activeExportAliasDir {
            Self.removeCleanupDirs([dir])
            activeExportAliasDir = nil
        }
    }

    public func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        if let dir = activeExportAliasDir {
            Self.removeCleanupDirs([dir])
            activeExportAliasDir = nil
        }
    }
}
#endif

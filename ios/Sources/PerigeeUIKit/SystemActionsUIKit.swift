#if canImport(UIKit)
import Foundation
import LocalAuthentication
import SafariServices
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
    public func confirmDeviceOwner(reason: String, completion: @escaping @Sendable (Bool) -> Void) {
        let context = LAContext()
        var authError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &authError) else {
            completion(false)
            return
        }
        let prompt = reason.trimmingCharacters(in: .whitespacesAndNewlines)
        let localizedReason = prompt.isEmpty ? "Confirm your identity" : prompt
        context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: localizedReason) { success, _ in
            completion(success)
        }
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

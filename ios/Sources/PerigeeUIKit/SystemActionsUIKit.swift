#if canImport(UIKit)
import Foundation
import SafariServices
import UIKit

/// Lightweight host helper implementing iOS OS system actions (`@perigee/system`) and Files export
/// (`@perigee/files` `export`) with zero third-party dependencies:
/// - `openFile`: presents `UIDocumentInteractionController` preview (falling back to Open In menu,
///   returning `false` when no handler can present the file).
/// - `share`: presents `UIActivityViewController` supporting multiple files + optional text/subject.
/// - `openURL`: presents `SFSafariViewController` when `inApp == true` (for `http`/`https`), or
///   opens via `UIApplication.shared.open` otherwise.
/// - `exportFile`: presents `UIDocumentPickerViewController(forExporting:asCopy:)`.
public final class PerigeeSystemActions: NSObject, UIDocumentInteractionControllerDelegate {
    private weak var presenter: UIViewController?
    private var activeDocController: UIDocumentInteractionController?

    public init(presenter: UIViewController) {
        self.presenter = presenter
    }

    /// Presents a native document preview or Open-In menu for `url`. Calls `completion(false)` if
    /// the file does not exist or cannot be presented.
    @MainActor
    public func openFile(url: URL, completion: @escaping (Bool) -> Void) {
        guard let presenter, FileManager.default.fileExists(atPath: url.path) else {
            completion(false)
            return
        }
        let controller = UIDocumentInteractionController(url: url)
        controller.delegate = self
        activeDocController = controller
        if controller.presentPreview(animated: true) {
            completion(true)
            return
        }
        let anchor = presenter.view.bounds
        let presented = controller.presentOpenInMenu(from: anchor, in: presenter.view, animated: true)
        if !presented {
            activeDocController = nil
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
        guard let presenter else {
            completion(false)
            return
        }
        var items: [Any] = []
        if let text, !text.isEmpty {
            items.append(text)
        }
        for url in fileURLs {
            if !FileManager.default.fileExists(atPath: url.path) {
                completion(false)
                return
            }
            items.append(url)
        }
        guard !items.isEmpty else {
            completion(false)
            return
        }
        let sheet = UIActivityViewController(activityItems: items, applicationActivities: nil)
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

    /// Presents the iOS Files export sheet for `url`.
    @MainActor
    public func exportFile(url: URL, completion: @escaping (Bool) -> Void) {
        guard let presenter, FileManager.default.fileExists(atPath: url.path) else {
            completion(false)
            return
        }
        let picker = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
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
        }
    }
}
#endif

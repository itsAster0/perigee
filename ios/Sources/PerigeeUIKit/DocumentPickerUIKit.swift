#if canImport(UIKit)
import Foundation
import UIKit
import UniformTypeIdentifiers

/// Result of one iOS `UIDocumentPickerViewController` session.
public struct IOSPickedDocument: Sendable {
    public let name: String
    public let mimeType: String
    public let bytes: Data

    public init(name: String, mimeType: String, bytes: Data) {
        self.name = name
        self.mimeType = mimeType
        self.bytes = bytes
    }
}

/// Errors returned by `PerigeeDocumentPicker`.
public enum PerigeeDocumentPickerError: Error, Sendable {
    case unavailable
    case tooLarge(maxBytes: Int)
    case readFailed(String)
}

/// Lightweight host helper wrapping `UIDocumentPickerViewController` with MIME-to-`UTType`
/// mapping, security-scoped bounded reading, and cancellation support so iOS apps can wire
/// `DocumentsPlugin` (`@perigee/documents`) in a few lines.
public final class PerigeeDocumentPicker: NSObject, UIDocumentPickerDelegate {
    private weak var presenter: UIViewController?
    private var completion: ((Result<IOSPickedDocument?, Error>) -> Void)?
    private var maxBytes: Int = 8 * 1024 * 1024

    public init(presenter: UIViewController) {
        self.presenter = presenter
    }

    /// Maps MIME type strings (e.g. `application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`)
    /// into iOS `UTType` filters, defaulting to `[.item]` when empty.
    public static func contentTypes(for mimeTypes: [String]) -> [UTType] {
        let resolved = mimeTypes
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .compactMap { UTType(mimeType: $0) }
        return resolved.isEmpty ? [.item] : resolved
    }

    /// Presents `UIDocumentPickerViewController` on the main actor and invokes `completion` with
    /// `nil` on cancellation or a bounded `IOSPickedDocument` on selection.
    @MainActor
    public func pick(
        mimeTypes: [String],
        maxBytes: Int,
        completion: @escaping (Result<IOSPickedDocument?, Error>) -> Void
    ) {
        guard let presenter else {
            completion(.failure(PerigeeDocumentPickerError.unavailable))
            return
        }
        self.maxBytes = max(1, maxBytes)
        self.completion = completion
        let types = Self.contentTypes(for: mimeTypes)
        let controller = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: true)
        controller.delegate = self
        controller.allowsMultipleSelection = false
        presenter.present(controller, animated: true)
    }

    public func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let cb = completion else { return }
        completion = nil
        guard let url = urls.first else {
            cb(.success(nil))
            return
        }
        let accessed = url.startAccessingSecurityScopedResource()
        defer {
            if accessed { url.stopAccessingSecurityScopedResource() }
        }
        do {
            let values = try url.resourceValues(forKeys: [.fileSizeKey, .contentTypeKey])
            if let fileSize = values.fileSize, fileSize > maxBytes {
                cb(.failure(PerigeeDocumentPickerError.tooLarge(maxBytes: maxBytes)))
                return
            }
            let data = try Data(contentsOf: url, options: [.mappedIfSafe])
            if data.count > maxBytes {
                cb(.failure(PerigeeDocumentPickerError.tooLarge(maxBytes: maxBytes)))
                return
            }
            let mime = values.contentType?.preferredMIMEType ?? "application/octet-stream"
            cb(.success(IOSPickedDocument(name: url.lastPathComponent, mimeType: mime, bytes: data)))
        } catch {
            cb(.failure(PerigeeDocumentPickerError.readFailed(error.localizedDescription)))
        }
    }

    public func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        guard let cb = completion else { return }
        completion = nil
        cb(.success(nil))
    }
}
#endif

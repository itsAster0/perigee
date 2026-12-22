import PerigeeBridge
import PerigeeUIKit
import UIKit

final class HostPicker: PlatformPicker, @unchecked Sendable {
    private let picker: PerigeeDocumentPicker

    @MainActor init(presenter: UIViewController) {
        picker = PerigeeDocumentPicker(presenter: presenter)
    }

    private final class Selection: @unchecked Sendable {
        let ready = DispatchSemaphore(value: 0)
        var result: Result<IOSPickedDocument?, Error>?
    }

    func selectFile(mimeTypes: [String], maxBytes: Int32) throws -> SelectedFile? {
        guard !Thread.isMainThread else { throw CocoaError(.fileReadUnknown) }
        let selection = Selection()
        DispatchQueue.main.async { [picker] in
            picker.pick(mimeTypes: mimeTypes, maxBytes: Int(maxBytes)) { result in
                selection.result = result
                selection.ready.signal()
            }
        }
        guard selection.ready.wait(timeout: .now() + 300) == .success,
              let result = selection.result else { return nil }
        guard let file = try result.get() else { return nil }
        return SelectedFile(name: file.name, mimeType: file.mimeType, bytes: file.bytes)
    }
}

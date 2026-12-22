import CoreGraphics
import Foundation
import ImageIO

/// Host registry allowing iOS apps to resolve opaque `@perigee/files` IDs passed to `ui.Image`
/// (`file = file_id`, or `source = "perigee-file://<file_id>"`) into local read-only file URLs. Luau
/// only ever sees the ID, and the resolver only ever sees a valid one, never a path.
public enum PerigeeImageSources {
    /// Largest stored file that is decoded.
    public static let maxFileBytes = 32 * 1024 * 1024
    /// Longest side of a decoded stored image. Larger images are sampled down to it.
    public static let maxDecodedSide = 2048
    /// Most pixels a stored image may hold before sampling.
    public static let maxSourcePixels = 128_000_000

    private static let scheme = "perigee-file://"
    private static let maxIdLength = 96

    private static let lock = NSLock()
    private nonisolated(unsafe) static var resolver: ((String) -> URL?)?

    public static func registerResolver(_ resolve: @escaping (String) -> URL?) {
        lock.lock()
        resolver = resolve
        lock.unlock()
    }

    public static func clearResolver() {
        lock.lock()
        resolver = nil
        lock.unlock()
    }

    /// What names the stored file: `file` when set, or the rest of a `perigee-file://` `source`.
    internal static func storedId(source: String, file: String?) -> String? {
        if let id = file?.trimmingCharacters(in: .whitespacesAndNewlines), !id.isEmpty { return id }
        let trimmed = source.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.lowercased().hasPrefix(scheme) else { return nil }
        return String(trimmed.dropFirst(scheme.count))
    }

    /// The same IDs the engine's file store accepts: letters, digits, `-` and `_`.
    internal static func isValidId(_ id: String) -> Bool {
        (1...maxIdLength).contains(id.utf8.count) && id.utf8.allSatisfy { byte in
            switch byte {
            case UInt8(ascii: "a")...UInt8(ascii: "z"), UInt8(ascii: "A")...UInt8(ascii: "Z"),
                 UInt8(ascii: "0")...UInt8(ascii: "9"), UInt8(ascii: "-"), UInt8(ascii: "_"):
                return true
            default:
                return false
            }
        }
    }

    internal static func resolve(_ id: String) -> URL? {
        guard isValidId(id) else { return nil }
        lock.lock()
        let resolve = resolver
        lock.unlock()
        guard let url = resolve?(id), url.isFileURL,
              let values = try? url.resolvingSymlinksInPath().resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]),
              values.isRegularFile == true,
              let size = values.fileSize, (1...maxFileBytes).contains(size)
        else {
            return nil
        }
        return url
    }

    /// Whether an image of this size is read at all.
    internal static func validSourceSize(width: Int, height: Int) -> Bool {
        guard width > 0, height > 0 else { return false }
        let (pixels, overflow) = width.multipliedReportingOverflow(by: height)
        return !overflow && pixels <= maxSourcePixels
    }

    /// Decodes the stored image `id`, turned upright and sampled to `maxDecodedSide`.
    internal static func decode(_ id: String) -> CGImage? {
        guard let url = resolve(id),
              let source = CGImageSourceCreateWithURL(url as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary),
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int,
              let height = properties[kCGImagePropertyPixelHeight] as? Int,
              validSourceSize(width: width, height: height)
        else {
            return nil
        }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: min(maxDecodedSide, max(width, height)),
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }
}

import CoreGraphics
import Foundation
import ImageIO
import PerigeeAPI
#if canImport(UIKit)
import UIKit
#endif

/// Host registry allowing iOS apps to resolve opaque `@perigee/files` IDs passed to `ui.Image`
/// (`file = file_id`, or `source = "perigee-file://<file_id>"`) into local read-only file URLs. Luau
/// only ever sees the ID, and the resolver only ever sees a valid one, never a path.
///
/// Decoding runs on a bounded background queue with an in-memory cache so large photos never block
/// the main thread.
public enum PerigeeImageSources {
    /// Largest stored file that is decoded.
    public static let maxFileBytes = 32 * 1024 * 1024
    /// Longest side of a decoded stored image. Larger images are sampled down to it.
    public static let maxDecodedSide = 2048
    /// Most pixels a stored image may hold before sampling.
    public static let maxSourcePixels = 128_000_000

    private static let scheme = "perigee-file://"
    private static let maxIdLength = 96
    private static let maxCacheBytes = 24 * 1024 * 1024

    private static let lock = NSLock()
    private nonisolated(unsafe) static var resolver: ((String) -> URL?)?
    internal static let decodeQueue = DispatchQueue(label: "dev.perigee.image-decode", qos: .userInitiated)

    #if canImport(UIKit)
    private nonisolated(unsafe) static let imageCache: NSCache<NSString, UIImage> = {
        let cache = NSCache<NSString, UIImage>()
        cache.totalCostLimit = maxCacheBytes
        return cache
    }()
    #endif

    public static func registerResolver(_ resolve: @escaping (String) -> URL?) {
        lock.lock()
        resolver = resolve
        lock.unlock()
        clearCache()
    }

    public static func clearResolver() {
        lock.lock()
        resolver = nil
        lock.unlock()
        clearCache()
    }

    /// Drops the decoded images. For downloaded ones on disk use `clearRemote` too.
    public static func clearCache() {
        #if canImport(UIKit)
        imageCache.removeAllObjects()
        DispatchQueue.main.async { web.forget() }
        #endif
    }

    #if canImport(UIKit)
    /// Lets `ui.Image` load `https` sources from the hosts that `RemoteImages` allows. Without one,
    /// such an image shows its placeholder. Set it once, before the first surface.
    @MainActor
    public static var remote: RemoteImages? {
        get { web.source }
        set { web.source = newValue }
    }

    /// Deletes all downloaded images from memory and disk, for example at logout.
    @MainActor
    public static func clearRemote() {
        clearCache()
        guard let remote = web.source else { return }
        decodeQueue.async { remote.clear() }
    }

    @MainActor
    internal static let web = WebImages<UIImage>(
        decode: { data in
            CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary)
                .flatMap(decodeSampled).map { UIImage(cgImage: $0) }
        },
        cached: { cachedImage(forKey: "web:\($0)") },
        cache: { cacheImage($1, forKey: "web:\($0)") }
    )

    internal static func cachedImage(forKey key: String) -> UIImage? {
        imageCache.object(forKey: key as NSString)
    }

    internal static func cacheImage(_ image: UIImage, forKey key: String) {
        let cost: Int
        if let cg = image.cgImage {
            cost = max(1, cg.bytesPerRow * cg.height)
        } else {
            cost = max(1, Int(image.size.width * image.size.height * 4))
        }
        imageCache.setObject(image, forKey: key as NSString, cost: cost)
    }

    /// Resolves a stored image `id`: invokes `completion` synchronously on cache hit, or decodes on
    /// `decodeQueue` and delivers on the main queue on cache miss.
    @MainActor
    internal static func decodeAsync(_ id: String, completion: @escaping @MainActor (UIImage?) -> Void) {
        let key = "file:\(id)"
        if let cached = cachedImage(forKey: key) {
            completion(cached)
            return
        }
        decodeQueue.async {
            let decoded = decode(id).map { UIImage(cgImage: $0) }
            if let decoded {
                cacheImage(decoded, forKey: key)
            }
            DispatchQueue.main.async {
                completion(decoded)
            }
        }
    }
    #endif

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

    /// Decodes the stored image `id`.
    internal static func decode(_ id: String) -> CGImage? {
        resolve(id)
            .flatMap { CGImageSourceCreateWithURL($0 as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary) }
            .flatMap(decodeSampled)
    }

    /// Turned upright and sampled to `maxDecodedSide`. Nil if the image is broken or too large.
    internal static func decodeSampled(_ source: CGImageSource) -> CGImage? {
        guard let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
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

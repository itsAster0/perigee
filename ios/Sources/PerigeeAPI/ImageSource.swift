import Foundation

/// Resolved image source produced by `ImageSources.resolve(_:sandboxRoots:maxBytes:)`.
public enum ResolvedImageSource: Equatable, Hashable, Sendable {
    /// Decoded raw image bytes (PNG/JPEG/WebP), bounded by `ImageSources.maxImageBytes`.
    case bytes(Data)
    /// Local SF Symbol or bundled asset name.
    case resource(String)
}

/// Bounded parsing and validation for `@perigee/image` sources:
/// - `data:image/<png|jpeg|webp>;base64,<payload>`
/// - sandbox-contained `file://` URIs
/// - local SF Symbol / asset catalog names
///
/// `RemoteImages` loads `https` sources.
public enum ImageSources {
    public static let maxImageBytes: Int = 2 * 1024 * 1024
    public static let maxImageDimension: Int = 4096
    public static let maxImagePixels: Int64 = 16_777_216

    private static let allowedDataMimes: Set<String> = [
        "image/png",
        "image/jpeg",
        "image/webp",
    ]

    /// Default app sandbox directories allowed for `file://` image URIs.
    public static func defaultSandboxRoots() -> [URL] {
        [
            URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true),
            FileManager.default.temporaryDirectory,
        ]
    }

    /// Resolves `source` into bounded image bytes or a local resource identifier.
    ///
    /// Returns `nil` for empty, malformed, unsupported-scheme, oversized, or out-of-sandbox URIs.
    public static func resolve(
        _ source: String,
        sandboxRoots: [URL] = defaultSandboxRoots(),
        maxBytes: Int = maxImageBytes
    ) -> ResolvedImageSource? {
        precondition(maxBytes > 0, "maxBytes must be positive")
        let trimmed = source.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        let lower = trimmed.lowercased()
        if lower.hasPrefix("data:") {
            return decodeDataUri(trimmed, maxBytes: maxBytes).map(ResolvedImageSource.bytes)
        }
        if lower.hasPrefix("file:") {
            return readSandboxFile(trimmed, sandboxRoots: sandboxRoots, maxBytes: maxBytes).map(ResolvedImageSource.bytes)
        }
        if trimmed.contains("://") {
            return nil
        }
        let name: String
        if trimmed.hasPrefix("drawable:") {
            name = String(trimmed.dropFirst("drawable:".count)).trimmingCharacters(in: .whitespacesAndNewlines)
        } else {
            name = trimmed
        }
        if name.isEmpty || name.contains("/") || name.contains("\\") || name.contains(":") {
            return nil
        }
        return .resource(name)
    }

    /// Returns true when decoded pixel dimensions stay within decompression-bomb limits.
    public static func validDimensions(width: Int, height: Int) -> Bool {
        guard width >= 1, width <= maxImageDimension,
              height >= 1, height <= maxImageDimension
        else {
            return false
        }
        return Int64(width) * Int64(height) <= maxImagePixels
    }

    internal static func decodeDataUri(_ uri: String, maxBytes: Int = maxImageBytes) -> Data? {
        guard let comma = uri.firstIndex(of: ",") else { return nil }
        let headerStart = uri.index(uri.startIndex, offsetBy: 5)
        guard comma > headerStart else { return nil }

        let header = uri[headerStart..<comma]
        let parts = header.split(separator: ";", omittingEmptySubsequences: false)
        guard parts.count == 2 else { return nil }

        let mime = parts[0].trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard allowedDataMimes.contains(mime) else { return nil }
        guard parts[1].trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "base64" else {
            return nil
        }

        let maxBase64Chars = ((Int64(maxBytes) + 2) / 3) * 4
        let payloadStart = uri.index(after: comma)
        var cleanedBytes: [UInt8] = []
        let payloadUtf8 = uri[payloadStart...].utf8
        cleanedBytes.reserveCapacity(min(payloadUtf8.count, Int(maxBase64Chars)))
        for byte in payloadUtf8 {
            if byte == 0x20 || byte == 0x09 || byte == 0x0D || byte == 0x0A { continue }
            if Int64(cleanedBytes.count) >= maxBase64Chars { return nil }
            cleanedBytes.append(byte)
        }
        guard !cleanedBytes.isEmpty else { return nil }

        guard let decoded = Data(base64Encoded: Data(cleanedBytes)),
              !decoded.isEmpty,
              decoded.count <= maxBytes
        else {
            return nil
        }
        return decoded
    }

    internal static func readSandboxFile(
        _ uriText: String,
        sandboxRoots: [URL],
        maxBytes: Int = maxImageBytes
    ) -> Data? {
        guard uriText.lowercased().hasPrefix("file:/"), !sandboxRoots.isEmpty else { return nil }
        guard let url = URL(string: uriText), url.isFileURL else { return nil }
        if let host = url.host, !host.isEmpty, host.lowercased() != "localhost" {
            return nil
        }
        let rawPath = url.path
        guard rawPath.hasPrefix("/"), !rawPath.contains("\0") else { return nil }

        let candidate = url.resolvingSymlinksInPath().standardizedFileURL
        guard isInsideSandbox(candidate, sandboxRoots: sandboxRoots) else { return nil }

        guard let values = try? candidate.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]),
              values.isRegularFile == true,
              let fileSize = values.fileSize,
              fileSize > 0,
              fileSize <= maxBytes
        else {
            return nil
        }

        guard let handle = try? FileHandle(forReadingFrom: candidate) else { return nil }
        defer { try? handle.close() }
        guard let data = try? handle.read(upToCount: maxBytes + 1),
              !data.isEmpty,
              data.count <= maxBytes
        else {
            return nil
        }
        return data
    }

    private static func isInsideSandbox(_ canonicalFile: URL, sandboxRoots: [URL]) -> Bool {
        let candidatePath = canonicalFile.path
        let fm = FileManager.default
        for root in sandboxRoots {
            let canonicalRoot = root.resolvingSymlinksInPath().standardizedFileURL
            var isDir: ObjCBool = false
            guard fm.fileExists(atPath: canonicalRoot.path, isDirectory: &isDir), isDir.boolValue else {
                continue
            }
            let rootPath = canonicalRoot.path
            let prefix = rootPath.hasSuffix("/") ? rootPath : rootPath + "/"
            if candidatePath.hasPrefix(prefix) {
                return true
            }
        }
        return false
    }
}

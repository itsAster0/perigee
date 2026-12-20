import Foundation
import XCTest
@testable import PerigeeAPI

final class ImageSourceTests: XCTestCase {
    private let onePxPngBase64 =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="

    private var onePxPngData: Data {
        Data(base64Encoded: onePxPngBase64)!
    }

    func testDecodesSupportedDataImageUris() {
        for mime in ["image/png", "image/jpeg", "image/webp", "IMAGE/PNG"] {
            let uri = "data:\(mime);base64,\(onePxPngBase64)"
            XCTAssertEqual(ImageSources.resolve(uri), .bytes(onePxPngData))
        }

        let prefix = String(onePxPngBase64.prefix(20))
        let suffix = String(onePxPngBase64.dropFirst(20))
        let wrapped = "data:image/png;base64,\n  \(prefix)\r\n\(suffix) "
        XCTAssertEqual(ImageSources.resolve(wrapped), .bytes(onePxPngData))
    }

    func testRejectsUnsupportedMalformedAndOversizedDataUris() {
        XCTAssertNil(ImageSources.resolve("data:image/svg+xml;base64,\(onePxPngBase64)"))
        XCTAssertNil(ImageSources.resolve("data:text/plain;base64,SGVsbG8="))
        XCTAssertNil(ImageSources.resolve("data:image/png,raw-not-base64"))
        XCTAssertNil(ImageSources.resolve("data:image/png;base64,"))
        XCTAssertNil(ImageSources.resolve("data:image/png;base64,!!!not-valid-base64!!!"))
        XCTAssertNil(ImageSources.resolve("https://example.com/a.png"))
        XCTAssertNil(ImageSources.resolve("http://example.com/a.png"))

        let overLimit = Data(repeating: 1, count: 33).base64EncodedString()
        XCTAssertNil(ImageSources.resolve("data:image/png;base64,\(overLimit)", maxBytes: 32))
        let atLimit = Data(repeating: 2, count: 32).base64EncodedString()
        XCTAssertEqual(
            ImageSources.resolve("data:image/png;base64,\(atLimit)", maxBytes: 32),
            .bytes(Data(repeating: 2, count: 32))
        )
    }

    func testResolvesSandboxFileUrisAndBlocksEscapes() throws {
        let fm = FileManager.default
        let tmpRoot = fm.temporaryDirectory.appendingPathComponent("perigee-img-test-\(UUID().uuidString)", isDirectory: true)
        try fm.createDirectory(at: tmpRoot, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: tmpRoot) }

        let sandbox = tmpRoot.appendingPathComponent("files", isDirectory: true)
        let siblingPrefix = tmpRoot.appendingPathComponent("files_evil", isDirectory: true)
        let subDir = sandbox.appendingPathComponent("sub dir", isDirectory: true)
        try fm.createDirectory(at: subDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: siblingPrefix, withIntermediateDirectories: true)

        let inside = subDir.appendingPathComponent("pic.png")
        let outside = tmpRoot.appendingPathComponent("secret.png")
        let prefixBypass = siblingPrefix.appendingPathComponent("pic.png")
        try onePxPngData.write(to: inside)
        try onePxPngData.write(to: outside)
        try onePxPngData.write(to: prefixBypass)

        let escapingLink = sandbox.appendingPathComponent("escape.png")
        try fm.createSymbolicLink(at: escapingLink, withDestinationURL: outside)

        XCTAssertEqual(
            ImageSources.resolve(inside.absoluteString, sandboxRoots: [sandbox]),
            .bytes(onePxPngData)
        )

        let traversalUri = "file://\(sandbox.path)/../secret.png"
        XCTAssertNil(ImageSources.resolve(traversalUri, sandboxRoots: [sandbox]))
        XCTAssertNil(ImageSources.resolve(outside.absoluteString, sandboxRoots: [sandbox]))
        XCTAssertNil(ImageSources.resolve(prefixBypass.absoluteString, sandboxRoots: [sandbox]))
        XCTAssertNil(ImageSources.resolve(escapingLink.absoluteString, sandboxRoots: [sandbox]))
        XCTAssertNil(ImageSources.resolve("file://evil.example\(inside.path)", sandboxRoots: [sandbox]))
        XCTAssertNil(ImageSources.resolve(inside.absoluteString, sandboxRoots: [sandbox], maxBytes: 10))
        XCTAssertNil(ImageSources.resolve(inside.absoluteString, sandboxRoots: []))
    }

    func testResolvesResourceNamesAndChecksDimensions() {
        XCTAssertEqual(ImageSources.resolve("star.fill"), .resource("star.fill"))
        XCTAssertEqual(ImageSources.resolve("drawable:hero"), .resource("hero"))
        XCTAssertNil(ImageSources.resolve(""))
        XCTAssertNil(ImageSources.resolve("drawable:"))
        XCTAssertNil(ImageSources.resolve("../hero"))

        XCTAssertTrue(ImageSources.validDimensions(width: 1, height: 1))
        XCTAssertTrue(ImageSources.validDimensions(width: 4096, height: 4096))
        XCTAssertFalse(ImageSources.validDimensions(width: 0, height: 10))
        XCTAssertFalse(ImageSources.validDimensions(width: -1, height: 10))
        XCTAssertFalse(ImageSources.validDimensions(width: 4097, height: 10))
    }
}

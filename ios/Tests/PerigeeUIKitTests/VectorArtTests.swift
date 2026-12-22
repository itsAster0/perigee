import CoreGraphics
import Foundation
import ImageIO
import PerigeeAPI
import UniformTypeIdentifiers
import XCTest
@testable import PerigeeUIKit

/// Icons, organic shapes and stored images. None of it needs UIKit, so it also runs on macOS.
final class VectorArtTests: XCTestCase {
    private struct IconVector: Decodable {
        struct Fill: Decodable {
            let alpha: Double
            let paths: [String]
        }

        let name: String
        let paths: [String]
        let fills: [Fill]
    }

    func testBuiltinIconsAreLucidePathsThatParseCompletely() throws {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PerigeeUIKitTests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // perigee
        let data = try Data(contentsOf: root.appendingPathComponent("tests/vectors/icons.json"))
        let vectors = try JSONDecoder().decode([IconVector].self, from: data)
        XCTAssertEqual(Set(vectors.map(\.name)), Set(LucideIcons.paths.keys))

        func check(_ name: String, _ element: String) -> CGRect {
            let parsed = SvgPath(element)
            XCTAssertTrue(parsed.complete, "\(name) stops early: \(element)")
            XCTAssertEqual(parsed.degenerateArcs, 0, "\(name) has an arc that draws nothing: \(element)")
            let bounds = parsed.path.boundingBoxOfPath
            XCTAssertFalse(bounds.isNull, "\(name) is empty: \(element)")
            XCTAssertTrue(CGRect(x: 0, y: 0, width: 24, height: 24).contains(bounds), "\(name) leaves the 24x24 box: \(bounds)")
            return bounds
        }
        for icon in vectors {
            XCTAssertEqual(LucideIcons.paths[icon.name], icon.paths, icon.name)
            let bounds = icon.paths.map { check(icon.name, $0) }.reduce(CGRect.null) { $0.union($1) }
            // A chevron is the narrowest glyph and a minus the flattest. None is inset any further.
            XCTAssertGreaterThanOrEqual(max(bounds.width, bounds.height), 6, "\(icon.name) is empty or shrunk")
            let drawn = LucideIcons.fills[icon.name] ?? []
            XCTAssertEqual(drawn.map(\.paths), icon.fills.map(\.paths), icon.name)
            XCTAssertEqual(drawn.map(\.alpha), icon.fills.map(\.alpha), icon.name)
            for element in drawn.flatMap(\.paths) { _ = check(icon.name, element) }
        }

        XCTAssertEqual(SvgPath("M4 4a2 2 0 0 1 0 0").degenerateArcs, 1)
        XCTAssertFalse(SvgPath("M4 4L").complete)
        XCTAssertFalse(SvgPath("M4 4H8Z5").complete, "a number after Z ends the path")
        XCTAssertEqual(SvgPath("M1e1 0L2E+1 5").path.boundingBoxOfPath, CGRect(x: 10, y: 0, width: 10, height: 5))
    }

    /// Outline bounds of `MaterialShapes` after `RoundedPolygon.normalized()`, measured from
    /// graphics-shapes 1.1.0 and material3 1.5.0-alpha22. The Android renderer has the same table.
    func testOrganicShapesFollowTheOfficialPolygons() throws {
        let official: [ShapeKind: [CGFloat]] = [
            .softBurst: [0.0296, 0.0082, 0.9704, 0.9918],
            .cookie12: [0.0103, 0.0052, 0.9897, 0.9845],
            .cookie9: [0.0183, 0.0142, 0.9817, 0.9676],
            .cookie7: [0.0267, 0.0218, 0.9733, 0.9542],
            .cookie6: [0.0540, 0.0227, 0.9460, 0.9773],
            .cookie4: [0.0622, 0.0621, 0.9381, 0.9379],
            .pentagon: [0.0141, 0.0428, 0.9859, 0.9572],
            .sunny: [0.0093, 0.0062, 0.9969, 0.9938],
            .oval: [0.0151, 0.0151, 0.9849, 0.9849],
            .clover4: [0.0281, 0.0281, 0.9719, 0.9719],
            .clover8: [0.0366, 0.0366, 0.9634, 0.9634],
            .diamond: [0.0848, 0.0074, 0.9152, 1],
            .gem: [0.0153, 0.0001, 0.9849, 1],
            .flower: [0, 0, 1, 1],
            .burst: [0.0010, 0.0005, 0.9990, 0.9985],
            .heart: [0.0169, 0.0813, 0.9831, 0.9451],
        ]
        for shape in ShapeKind.allCases {
            guard let bounds = official[shape] else {
                XCTAssertNil(OrganicShape.named(shape), "\(shape) has no expected bounds")
                continue
            }
            let outline = try XCTUnwrap(OrganicShape.named(shape))
            // Equal counts let a shape layer morph between any two shapes.
            XCTAssertEqual(outline.points.count, OrganicShape.sampleCount)
            let drawn = [
                outline.points.map(\.x).min()!, outline.points.map(\.y).min()!,
                outline.points.map(\.x).max()!, outline.points.map(\.y).max()!,
            ]
            for (edge, value) in drawn.enumerated() {
                XCTAssertEqual(value, bounds[edge], accuracy: 0.002, "\(shape) edge \(edge) of \(drawn)")
            }
        }
        XCTAssertEqual(OrganicShape.circle.points.count, OrganicShape.sampleCount)

        func lobes(_ shape: ShapeKind) throws -> Int {
            let outline = try XCTUnwrap(OrganicShape.named(shape))
            let r = outline.points.map { hypot($0.x - outline.center.x, $0.y - outline.center.y) }
            let middle = (r.max()! + r.min()!) / 2
            return r.indices.filter { r[$0] > middle && r[($0 + r.count - 1) % r.count] <= middle }.count
        }
        let expected: [ShapeKind: Int] = [
            .cookie12: 12, .cookie9: 9, .cookie7: 7, .cookie6: 6, .cookie4: 4,
            .sunny: 8, .softBurst: 10, .clover4: 4, .clover8: 8, .flower: 8, .burst: 12,
        ]
        for (shape, count) in expected { XCTAssertEqual(try lobes(shape), count, "\(shape)") }
    }

    func testImageSourcesResolveStoredFileIdsWithoutPaths() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("perigee-image-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer {
            PerigeeImageSources.clearResolver()
            try? FileManager.default.removeItem(at: folder)
        }
        let photo = folder.appendingPathComponent("f_photo.png")
        try writePng(to: photo, width: 3000, height: 1500)
        let empty = folder.appendingPathComponent("f_empty")
        try Data().write(to: empty)
        let text = folder.appendingPathComponent("f_text")
        try Data("not an image".utf8).write(to: text)

        XCTAssertEqual(ImageProps(file: "f_photo").file, "f_photo")
        XCTAssertEqual(ImageProps(file: "f_photo").source, "")
        XCTAssertNil(PerigeeImageSources.resolve("f_photo"), "nothing resolves before the host registers")
        var asked: [String] = []
        PerigeeImageSources.registerResolver { id in
            asked.append(id)
            switch id {
            case "f_photo": return photo
            case "f_empty": return empty
            case "f_text": return text
            case "f_dir": return folder
            case "f_web": return URL(string: "https://example.com/a.png")
            default: return nil
            }
        }
        XCTAssertEqual(PerigeeImageSources.resolve("f_photo"), photo)
        for id in ["f_empty", "f_dir", "f_web", "f_missing"] { XCTAssertNil(PerigeeImageSources.resolve(id), id) }
        // Anything that could be a path never reaches the host.
        asked = []
        for id in ["", "../f_photo", "/data/f_photo", "a.png", "a b", "f%2e", "\u{e9}", String(repeating: "x", count: 97)] {
            XCTAssertNil(PerigeeImageSources.resolve(id), id)
        }
        XCTAssertEqual(asked, [])

        // `file` wins over `source`. A `perigee-file://` source names the same store.
        XCTAssertEqual(PerigeeImageSources.storedId(source: "hero", file: "f_01"), "f_01")
        XCTAssertEqual(PerigeeImageSources.storedId(source: "perigee-file://f_02", file: nil), "f_02")
        XCTAssertEqual(PerigeeImageSources.storedId(source: " Perigee-File://f_02", file: " "), "f_02")
        XCTAssertNil(PerigeeImageSources.storedId(source: "hero", file: nil))
        XCTAssertNil(PerigeeImageSources.storedId(source: "file:///data/a.png", file: nil))

        // Decoding is bounded: a large image is sampled down and an implausible size is refused.
        let decoded = try XCTUnwrap(PerigeeImageSources.decode("f_photo"))
        XCTAssertEqual(decoded.width, 2048)
        XCTAssertEqual(decoded.height, 1024)
        XCTAssertNil(PerigeeImageSources.decode("f_text"))
        XCTAssertTrue(PerigeeImageSources.validSourceSize(width: 4032, height: 3024))
        XCTAssertFalse(PerigeeImageSources.validSourceSize(width: 0, height: 10))
        XCTAssertFalse(PerigeeImageSources.validSourceSize(width: 65_000, height: 65_000))
        XCTAssertFalse(PerigeeImageSources.validSourceSize(width: .max, height: 2))
    }

    private func writePng(to url: URL, width: Int, height: Int) throws {
        let context = try XCTUnwrap(CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ))
        context.setFillColor(CGColor(red: 1, green: 0, blue: 0, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        let image = try XCTUnwrap(context.makeImage())
        let output = try XCTUnwrap(CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil))
        CGImageDestinationAddImage(output, image, nil)
        XCTAssertTrue(CGImageDestinationFinalize(output))
    }
}

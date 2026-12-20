// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "PerigeeBoltFFI",
    platforms: [
        .iOS(.v17),
    ],
    products: [
        .library(
            name: "PerigeeBoltFFI",
            targets: ["PerigeeBoltFFI"]
        ),
    ],
    dependencies: [
        .package(path: ".."),
    ],
    targets: [
        .binaryTarget(
            name: "PerigeeBridgeBinary",
            path: "Frameworks/PerigeeBridge.xcframework"
        ),
        .target(
            name: "PerigeeBridgeFFI",
            dependencies: ["PerigeeBridgeBinary"],
            path: "FFI",
            publicHeadersPath: "include",
            linkerSettings: [
                .linkedLibrary("c++"),
            ]
        ),
        .target(
            name: "PerigeeBridge",
            dependencies: ["PerigeeBridgeFFI"],
            path: "Sources/PerigeeBridge"
        ),
        .target(
            name: "PerigeeBoltFFI",
            dependencies: [
                .product(name: "PerigeeAPI", package: "ios"),
                "PerigeeBridge",
            ],
            path: "Sources/PerigeeBoltFFI"
        ),
        .testTarget(
            name: "PerigeeBoltFFITests",
            dependencies: [
                "PerigeeBoltFFI",
                .product(name: "PerigeeAPI", package: "ios"),
                .product(name: "PerigeeUIKit", package: "ios"),
            ],
            path: "Tests/PerigeeBoltFFITests"
        ),
    ]
)

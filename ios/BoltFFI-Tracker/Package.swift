// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "PerigeeTrackerBoltFFI",
    platforms: [
        .iOS(.v17),
    ],
    products: [
        .library(
            name: "PerigeeTrackerBoltFFI",
            targets: ["PerigeeTrackerBoltFFI"]
        ),
    ],
    dependencies: [
        .package(path: ".."),
    ],
    targets: [
        .binaryTarget(
            name: "PerigeeTrackerBridgeBinary",
            path: "Frameworks/PerigeeTrackerBridge.xcframework"
        ),
        .target(
            name: "PerigeeTrackerBridgeFFI",
            dependencies: ["PerigeeTrackerBridgeBinary"],
            path: "FFI",
            publicHeadersPath: "include",
            linkerSettings: [
                .linkedLibrary("c++"),
            ]
        ),
        .target(
            name: "PerigeeTrackerBridge",
            dependencies: ["PerigeeTrackerBridgeFFI"],
            path: "Sources/PerigeeTrackerBridge"
        ),
        .target(
            name: "PerigeeTrackerBoltFFI",
            dependencies: [
                .product(name: "PerigeeAPI", package: "ios"),
                "PerigeeTrackerBridge",
            ],
            path: "Sources/PerigeeTrackerBoltFFI",
            swiftSettings: [
                .define("PERIGEE_TRACKER_BRIDGE"),
            ]
        ),
        .testTarget(
            name: "PerigeeTrackerBoltFFITests",
            dependencies: [
                "PerigeeTrackerBoltFFI",
                .product(name: "PerigeeAPI", package: "ios"),
                .product(name: "PerigeeUIKit", package: "ios"),
            ],
            path: "Tests/PerigeeTrackerBoltFFITests"
        ),
    ]
)

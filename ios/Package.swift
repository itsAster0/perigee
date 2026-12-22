// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "Perigee",
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: [
        .library(name: "PerigeeNotifications", targets: ["PerigeeNotifications"]),
        .library(
            name: "PerigeeAPI",
            targets: ["PerigeeAPI"]
        ),
        .library(
            name: "PerigeeUIKit",
            targets: ["PerigeeUIKit"]
        ),
    ],
    targets: [
        .target(name: "PerigeeNotifications", dependencies: ["PerigeeAPI"]),
        .testTarget(name: "PerigeeNotificationsTests", dependencies: ["PerigeeNotifications"]),
        .target(
            name: "PerigeeAPI",
            dependencies: []
        ),
        .target(
            name: "PerigeeUIKit",
            dependencies: ["PerigeeAPI"]
        ),
        .testTarget(
            name: "PerigeeAPITests",
            dependencies: ["PerigeeAPI"]
        ),
        .testTarget(
            name: "PerigeeUIKitTests",
            dependencies: ["PerigeeUIKit", "PerigeeAPI"]
        ),
    ]
)

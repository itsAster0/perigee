// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "Perigee",
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: [
        .library(name: "PerigeeBackground", targets: ["PerigeeBackground"]),
        .library(name: "PerigeeCalendar", targets: ["PerigeeCalendar"]),
        .library(name: "PerigeeDnd", targets: ["PerigeeDnd"]),
        .library(name: "PerigeeNotifications", targets: ["PerigeeNotifications"]),
        .library(name: "PerigeePush", targets: ["PerigeePush"]),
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
        .target(name: "PerigeeBackground", dependencies: ["PerigeeAPI"]),
        .testTarget(name: "PerigeeBackgroundTests", dependencies: ["PerigeeBackground"]),
        .target(name: "PerigeeCalendar"),
        .testTarget(name: "PerigeeCalendarTests", dependencies: ["PerigeeCalendar"]),
        .target(name: "PerigeeDnd"),
        .testTarget(name: "PerigeeDndTests", dependencies: ["PerigeeDnd"]),
        .target(name: "PerigeeNotifications", dependencies: ["PerigeeAPI"]),
        .testTarget(name: "PerigeeNotificationsTests", dependencies: ["PerigeeNotifications"]),
        .target(name: "PerigeePush", dependencies: ["PerigeeAPI", "PerigeeNotifications"]),
        .testTarget(name: "PerigeePushTests", dependencies: ["PerigeePush"]),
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

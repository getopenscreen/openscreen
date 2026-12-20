// swift-tools-version: 5.9
import Foundation
import PackageDescription

let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let coreIncludeDir = packageDir
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .appendingPathComponent("crates/openscreen-core/include")
    .path

let sharedSwiftSettings: [SwiftSetting] = [
    .unsafeFlags(["-Xcc", "-I\(coreIncludeDir)"]),
]

let package = Package(
    name: "OpenScreenApp",
    platforms: [
        .macOS(.v13),
    ],
    products: [
        .library(
            name: "OpenScreenAppKit",
            targets: ["OpenScreenAppKit"]
        ),
        .executable(
            name: "OpenScreenApp",
            targets: ["OpenScreenApp"]
        ),
    ],
    dependencies: [
        .package(path: "../OpenScreenCoreBridge"),
    ],
    targets: [
        .target(
            name: "OpenScreenAppKit",
            dependencies: [
                .product(name: "OpenScreenCoreBridge", package: "OpenScreenCoreBridge"),
            ],
            path: "Sources/OpenScreenAppKit",
            swiftSettings: sharedSwiftSettings,
            linkerSettings: [
                .linkedFramework("AppKit"),
                .linkedFramework("SwiftUI"),
                .linkedFramework("Metal"),
                .linkedFramework("QuartzCore"),
                .linkedFramework("CoreVideo"),
                .linkedFramework("CoreMedia"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("AVFAudio"),
                .linkedFramework("AudioToolbox"),
                .linkedFramework("CoreAudio"),
                .linkedFramework("CoreImage"),
                .linkedFramework("Vision"),
                .linkedFramework("ScreenCaptureKit"),
                .linkedFramework("Security"),
                .linkedFramework("Carbon"),
                .linkedFramework("ApplicationServices"),
                .linkedFramework("UniformTypeIdentifiers"),
            ]
        ),
        .executableTarget(
            name: "OpenScreenApp",
            dependencies: ["OpenScreenAppKit"],
            path: "Sources/OpenScreenApp",
            swiftSettings: sharedSwiftSettings
        ),
        .testTarget(
            name: "OpenScreenAppTests",
            dependencies: [
                "OpenScreenAppKit",
                .product(name: "OpenScreenCoreBridge", package: "OpenScreenCoreBridge"),
            ],
            path: "Tests/OpenScreenAppTests",
            swiftSettings: sharedSwiftSettings
        ),
    ]
)

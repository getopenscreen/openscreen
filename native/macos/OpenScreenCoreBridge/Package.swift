// swift-tools-version: 5.9
import Foundation
import PackageDescription

let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let cratesTargetDir = packageDir
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .appendingPathComponent("crates/target")

let releaseLibDir = cratesTargetDir.appendingPathComponent("release").path
let debugLibDir = cratesTargetDir.appendingPathComponent("debug").path

let package = Package(
    name: "OpenScreenCoreBridge",
    platforms: [
        .macOS(.v13),
    ],
    products: [
        .library(
            name: "OpenScreenCoreBridge",
            targets: ["OpenScreenCoreBridge"]
        ),
    ],
    targets: [
        .systemLibrary(
            name: "COpenScreenCore",
            path: "Sources/COpenScreenCore"
        ),
        .target(
            name: "OpenScreenCoreBridge",
            dependencies: ["COpenScreenCore"],
            path: "Sources/OpenScreenCoreBridge",
            linkerSettings: [
                .unsafeFlags(["-L\(releaseLibDir)", "-L\(debugLibDir)"]),
                .linkedLibrary("openscreen_core"),
                .linkedFramework("AppKit"),
                .linkedFramework("Metal"),
                .linkedFramework("QuartzCore"),
                .linkedFramework("CoreVideo"),
            ]
        ),
        .testTarget(
            name: "OpenScreenCoreBridgeTests",
            dependencies: ["OpenScreenCoreBridge"],
            path: "Tests/OpenScreenCoreBridgeTests"
        ),
    ]
)

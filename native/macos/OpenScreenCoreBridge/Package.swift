// swift-tools-version: 5.9
import Foundation
import PackageDescription

let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let cratesTargetDir = packageDir
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .appendingPathComponent("crates/target")

let releaseArchive = cratesTargetDir.appendingPathComponent("release/libopenscreen_core.a").path
let debugArchive = cratesTargetDir.appendingPathComponent("debug/libopenscreen_core.a").path
let staticLibFlags: [String] = FileManager.default.fileExists(atPath: releaseArchive)
    ? [releaseArchive]
    : (FileManager.default.fileExists(atPath: debugArchive) ? [debugArchive] : ["-L\(cratesTargetDir.appendingPathComponent("release").path)", "-lopenscreen_core"])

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
                .unsafeFlags(staticLibFlags),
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

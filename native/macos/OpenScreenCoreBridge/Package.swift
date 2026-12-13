// swift-tools-version: 5.9
import Foundation
import PackageDescription

let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let repoRoot = packageDir
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
let cratesDir = repoRoot.appendingPathComponent("crates")
let cratesTargetDir = cratesDir.appendingPathComponent("target")
let coreIncludeDir = cratesDir.appendingPathComponent("openscreen-core/include").path

let releaseAppArchive = cratesTargetDir.appendingPathComponent("release/libopenscreen_app.a").path
let debugAppArchive = cratesTargetDir.appendingPathComponent("debug/libopenscreen_app.a").path
let releaseCoreArchive = cratesTargetDir.appendingPathComponent("release/libopenscreen_core.a").path
let debugCoreArchive = cratesTargetDir.appendingPathComponent("debug/libopenscreen_core.a").path

var staticLibFlags: [String] = []
if FileManager.default.fileExists(atPath: releaseAppArchive) {
    staticLibFlags.append(releaseAppArchive)
} else if FileManager.default.fileExists(atPath: debugAppArchive) {
    staticLibFlags.append(debugAppArchive)
} else {
    staticLibFlags.append(contentsOf: ["-L\(cratesTargetDir.appendingPathComponent("release").path)", "-lopenscreen_app"])
}

if FileManager.default.fileExists(atPath: releaseCoreArchive) {
    staticLibFlags.append(releaseCoreArchive)
} else if FileManager.default.fileExists(atPath: debugCoreArchive) {
    staticLibFlags.append(debugCoreArchive)
} else {
    staticLibFlags.append(contentsOf: ["-L\(cratesTargetDir.appendingPathComponent("release").path)", "-lopenscreen_core"])
}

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
        .systemLibrary(
            name: "COpenScreenApp",
            path: "Sources/COpenScreenApp"
        ),
        .target(
            name: "OpenScreenCoreBridge",
            dependencies: ["COpenScreenCore", "COpenScreenApp"],
            path: "Sources/OpenScreenCoreBridge",
            swiftSettings: [
                .unsafeFlags(["-Xcc", "-I\(coreIncludeDir)"]),
            ],
            linkerSettings: [
                .unsafeFlags(staticLibFlags),
                .linkedFramework("AppKit"),
                .linkedFramework("Metal"),
                .linkedFramework("QuartzCore"),
                .linkedFramework("CoreVideo"),
                .linkedFramework("Security"),
            ]
        ),
        .testTarget(
            name: "OpenScreenCoreBridgeTests",
            dependencies: ["OpenScreenCoreBridge"],
            path: "Tests/OpenScreenCoreBridgeTests",
            swiftSettings: [
                .unsafeFlags(["-Xcc", "-I\(coreIncludeDir)"]),
            ]
        ),
    ]
)

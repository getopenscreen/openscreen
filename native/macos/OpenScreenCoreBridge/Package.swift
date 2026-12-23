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

// One Rust staticlib includes the portable narration editor, openscreen-app and
// openscreen-core. Linking separate archives here risks duplicate Rust runtimes.
// A cross build (package-macos-native.sh) puts it under the target triple instead.
let cargoReleaseDir = ProcessInfo.processInfo.environment["OPENSCREEN_CARGO_RELEASE_DIR"]
    ?? cratesTargetDir.appendingPathComponent("release").path
let staticLibFlags = [cargoReleaseDir + "/libopenscreen_win.a"]

let ffmpegDir = ProcessInfo.processInfo.environment["MAC_FFMPEG_DIR"]
    ?? cratesDir.appendingPathComponent("thirdparty/ffmpeg-n8.1.2-macos64-lgpl-shared").path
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
                .unsafeFlags(staticLibFlags + ["-L" + ffmpegDir + "/lib", "-Xlinker", "-headerpad_max_install_names"]),
                .linkedLibrary("avformat"),
                .linkedLibrary("avcodec"),
                .linkedLibrary("avutil"),
                .linkedLibrary("swscale"),
                .linkedLibrary("swresample"),
                .linkedLibrary("avfilter"),
                .linkedLibrary("c++"),
                .linkedFramework("VideoToolbox"),
                .linkedFramework("CoreMedia"),
                .linkedFramework("CoreText"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("IOSurface"),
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

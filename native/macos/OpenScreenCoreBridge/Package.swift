// swift-tools-version: 5.9
import PackageDescription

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
                .unsafeFlags(["-L../../../crates/target/release", "-L../../../crates/target/debug"]),
                .linkedLibrary("openscreen_core"),
            ]
        ),
        .testTarget(
            name: "OpenScreenCoreBridgeTests",
            dependencies: ["OpenScreenCoreBridge"],
            path: "Tests/OpenScreenCoreBridgeTests"
        ),
    ]
)

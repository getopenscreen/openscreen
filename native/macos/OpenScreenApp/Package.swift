// swift-tools-version: 5.9
import PackageDescription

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
            linkerSettings: [
                .linkedFramework("AppKit"),
                .linkedFramework("SwiftUI"),
                .linkedFramework("Metal"),
                .linkedFramework("QuartzCore"),
                .linkedFramework("CoreVideo"),
                .linkedFramework("CoreMedia"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("AVFAudio"),
                .linkedFramework("CoreAudio"),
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
            path: "Sources/OpenScreenApp"
        ),
        .testTarget(
            name: "OpenScreenAppTests",
            dependencies: [
                "OpenScreenAppKit",
                .product(name: "OpenScreenCoreBridge", package: "OpenScreenCoreBridge"),
            ],
            path: "Tests/OpenScreenAppTests"
        ),
    ]
)

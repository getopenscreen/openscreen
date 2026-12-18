import AppKit
import CoreGraphics
import CoreVideo
import Foundation
import OpenScreenCoreBridge
import XCTest
@testable import OpenScreenAppKit

final class WebcamSegmentationTests: XCTestCase {
    private func makeTemporaryAppBundle(
        runtimeRelPath: String?,
        modelRelPath: String?
    ) throws -> (root: URL, bundle: Bundle) {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-onnx-probe-\(UUID().uuidString)", isDirectory: true)
        let appURL = root.appendingPathComponent("OpenScreen.app", isDirectory: true)
        let contents = appURL.appendingPathComponent("Contents", isDirectory: true)
        let macOSDir = contents.appendingPathComponent("MacOS", isDirectory: true)
        let frameworksDir = contents.appendingPathComponent("Frameworks", isDirectory: true)
        let resourcesDir = contents.appendingPathComponent("Resources", isDirectory: true)
        let fm = FileManager.default

        try fm.createDirectory(at: macOSDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: frameworksDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: resourcesDir, withIntermediateDirectories: true)

        let plist = """
        <?xml version="1.0" encoding="UTF-8"?>
        <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
        <plist version="1.0">
        <dict>
            <key>CFBundleIdentifier</key>
            <string>com.getopenscreen.test</string>
            <key>CFBundleExecutable</key>
            <string>OpenScreenApp</string>
            <key>CFBundlePackageType</key>
            <string>APPL</string>
        </dict>
        </plist>
        """
        try Data(plist.utf8).write(to: contents.appendingPathComponent("Info.plist"))
        try Data("#!/bin/sh\n".utf8).write(to: macOSDir.appendingPathComponent("OpenScreenApp"))

        if let runtimeRelPath {
            let rtURL = contents.appendingPathComponent(runtimeRelPath)
            try fm.createDirectory(at: rtURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data("dylib".utf8).write(to: rtURL)
        }
        if let modelRelPath {
            let modelURL = resourcesDir.appendingPathComponent(modelRelPath)
            try fm.createDirectory(at: modelURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data("onnx".utf8).write(to: modelURL)
        }

        let bundle = try XCTUnwrap(Bundle(url: appURL))
        return (root, bundle)
    }

    func testOnnxProbeRecognizesBundledMediapipeModelAndFrameworksDylib() throws {
        let (root, bundle) = try makeTemporaryAppBundle(
            runtimeRelPath: "Frameworks/libonnxruntime.dylib",
            modelRelPath: "mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx"
        )
        defer { try? FileManager.default.removeItem(at: root) }

        let emptyConfig = root.appendingPathComponent("config", isDirectory: true)
        try FileManager.default.createDirectory(at: emptyConfig, withIntermediateDirectories: true)

        XCTAssertTrue(
            OnnxSegmentationProbe.isAvailable(configDir: emptyConfig, bundle: bundle, environment: [:]),
            "Packaged OpenScreen.app with Frameworks/libonnxruntime.dylib and Resources/mediapipe/.../selfie_segmentation_landscape.onnx must report available"
        )
        let rtPath = try XCTUnwrap(OnnxSegmentationProbe.resolveRuntimeDylibPath(bundle: bundle, environment: [:]))
        XCTAssertTrue(rtPath.hasSuffix("Contents/Frameworks/libonnxruntime.dylib"), "Unexpected runtime path: \(rtPath)")
        let modelPath = try XCTUnwrap(
            OnnxSegmentationProbe.resolveModelPath(configDir: emptyConfig, bundle: bundle, environment: [:])
        )
        XCTAssertTrue(
            modelPath.hasSuffix("mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx"),
            "Unexpected model path: \(modelPath)"
        )
    }

    func testOnnxProbeSupportsMacOsDirDylibEnvVarAndDevPublicModel() throws {
        let (root, bundle) = try makeTemporaryAppBundle(
            runtimeRelPath: "MacOS/libonnxruntime.dylib",
            modelRelPath: "public/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx"
        )
        defer { try? FileManager.default.removeItem(at: root) }

        XCTAssertTrue(OnnxSegmentationProbe.isAvailable(configDir: nil, bundle: bundle, environment: [:]))

        // Missing runtime returns false even when bundled model exists
        let (noRtRoot, noRtBundle) = try makeTemporaryAppBundle(
            runtimeRelPath: nil,
            modelRelPath: "mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx"
        )
        defer { try? FileManager.default.removeItem(at: noRtRoot) }
        XCTAssertFalse(OnnxSegmentationProbe.isAvailable(configDir: nil, bundle: noRtBundle, environment: [:]))

        // Explicit ORT_DYLIB_PATH unblocks runtime discovery
        let envDylib = noRtRoot.appendingPathComponent("custom_ort.dylib")
        try Data("dylib".utf8).write(to: envDylib)
        XCTAssertTrue(
            OnnxSegmentationProbe.isAvailable(
                configDir: nil,
                bundle: noRtBundle,
                environment: ["ORT_DYLIB_PATH": envDylib.path]
            )
        )

        // Legacy models/ fallback in configDir remains supported
        let (noModelRoot, noModelBundle) = try makeTemporaryAppBundle(
            runtimeRelPath: "Frameworks/libonnxruntime.dylib",
            modelRelPath: nil
        )
        defer { try? FileManager.default.removeItem(at: noModelRoot) }
        XCTAssertFalse(OnnxSegmentationProbe.isAvailable(configDir: nil, bundle: noModelBundle, environment: [:]))
        let legacyConfig = noModelRoot.appendingPathComponent("cfg", isDirectory: true)
        let legacyModels = legacyConfig.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: legacyModels, withIntermediateDirectories: true)
        try Data("onnx".utf8).write(to: legacyModels.appendingPathComponent("selfie_segmenter.onnx"))
        XCTAssertTrue(OnnxSegmentationProbe.isAvailable(configDir: legacyConfig, bundle: noModelBundle, environment: [:]))
    }

    func testWebcamBackgroundEffectModeAndCustomBackgroundParser() {
        XCTAssertEqual(WebcamBackgroundEffectMode(modeString: "None"), .original)
        XCTAssertEqual(WebcamBackgroundEffectMode(modeString: "Original"), .original)
        XCTAssertEqual(WebcamBackgroundEffectMode(modeString: "Transparent"), .cutout)
        XCTAssertEqual(WebcamBackgroundEffectMode(modeString: "cutout"), .cutout)
        XCTAssertEqual(WebcamBackgroundEffectMode(modeString: "Blur"), .blur)
        XCTAssertEqual(WebcamBackgroundEffectMode(modeString: "Custom"), .custom)

        XCTAssertEqual(WebcamCustomBackgroundSpec.parse(""), .solid(hex: "#10b981"))
        XCTAssertEqual(WebcamCustomBackgroundSpec.parse("#3b82f6"), .solid(hex: "#3b82f6"))
        XCTAssertEqual(
            WebcamCustomBackgroundSpec.parse("linear-gradient(135deg, #10b981 0%, #0f172a 100%)"),
            .gradient(angleDeg: 135.0, startHex: "#10b981", endHex: "#0f172a")
        )
        XCTAssertEqual(
            WebcamCustomBackgroundSpec.parse("/wallpapers/wallpaper11.jpg"),
            .image(value: "/wallpapers/wallpaper11.jpg")
        )

        let dir90 = WebcamCustomBackgroundSpec.gradient(angleDeg: 90, startHex: "#000000", endHex: "#ffffff").gradientDirection
        XCTAssertEqual(dir90.x, 1.0, accuracy: 1e-4)
        XCTAssertEqual(dir90.y, 0.0, accuracy: 1e-4)
    }

    @MainActor
    func testMetalSceneParamsBuilderAndLegacyEditorRoundTripWebcamBackground() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-cam-bg-ctrl-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let controller = AppDocumentController(projectsDirectory: tmpDir)
        controller.mutateComposition { comp in
            comp.webcamBackgroundMode = "Blur"
            comp.webcamBlurIntensity = 0.72
            comp.webcamWallpaper = "linear-gradient(135deg, #10b981 0%, #0f172a 100%)"
        }

        // Disabled when ONNX runtime/model unavailable -> zero segmentation mode
        let disabledParams = MetalSceneParamsBuilder.build(from: controller, onnxAvailable: false)
        XCTAssertEqual(disabledParams.webcamBgMode, 0)

        // Enabled when ONNX available -> Blur mode with exact intensity
        let blurParams = MetalSceneParamsBuilder.build(from: controller, onnxAvailable: true)
        XCTAssertEqual(blurParams.webcamBgMode, WebcamBackgroundEffectMode.blur.rawValue)
        XCTAssertEqual(blurParams.webcamBlurIntensity, 0.72, accuracy: 0.001)

        // Custom gradient maps cleanly to top/bottom colors
        controller.mutateComposition { $0.webcamBackgroundMode = "Custom" }
        let customParams = MetalSceneParamsBuilder.build(from: controller, onnxAvailable: true)
        XCTAssertEqual(customParams.webcamBgMode, WebcamBackgroundEffectMode.custom.rawValue)
        XCTAssertGreaterThan(customParams.webcamBgColorTop.y, 0.65)
        XCTAssertLessThan(customParams.webcamBgColorBottom.x, 0.15)

        // Cutout maps cleanly
        controller.mutateComposition { $0.webcamBackgroundMode = "Transparent" }
        let cutoutParams = MetalSceneParamsBuilder.build(from: controller, onnxAvailable: true)
        XCTAssertEqual(cutoutParams.webcamBgMode, WebcamBackgroundEffectMode.cutout.rawValue)

        // Verify legacyEditor round-trip into a fresh controller preserves blur intensity & custom wallpaper for Rust export parity
        controller.syncCompositionToLegacyEditor()
        let savedLegacy = controller.document.legacyEditor
        let reloaded = AppDocumentController(projectsDirectory: tmpDir)
        reloaded.document.legacyEditor = savedLegacy
        reloaded.hydrateCompositionFromLegacyEditor()
        XCTAssertEqual(reloaded.composition.webcamBackgroundMode, "Transparent")
        XCTAssertEqual(reloaded.composition.webcamBlurIntensity, 0.72, accuracy: 0.001)
        XCTAssertEqual(
            reloaded.composition.webcamWallpaper,
            "linear-gradient(135deg, #10b981 0%, #0f172a 100%)"
        )
    }

    func testApplyMaskPreservesSubjectAndClearsBackgroundWithCorrectOrientation() throws {
        let width = 32
        let height = 16
        var pbOut: CVPixelBuffer?
        let attrs: [String: Any] = [
            kCVPixelBufferCGImageCompatibilityKey as String: true,
            kCVPixelBufferCGBitmapContextCompatibilityKey as String: true,
        ]
        let status = CVPixelBufferCreate(
            kCFAllocatorDefault,
            width,
            height,
            kCVPixelFormatType_32BGRA,
            attrs as CFDictionary,
            &pbOut
        )
        XCTAssertEqual(status, kCVReturnSuccess)
        let pb = try XCTUnwrap(pbOut)

        // Fill BGRA pixel buffer with solid red (B=0, G=0, R=255, A=255)
        CVPixelBufferLockBaseAddress(pb, [])
        let stride = CVPixelBufferGetBytesPerRow(pb)
        let base = try XCTUnwrap(CVPixelBufferGetBaseAddress(pb)).assumingMemoryBound(to: UInt8.self)
        for y in 0..<height {
            for x in 0..<width {
                let off = y * stride + x * 4
                base[off] = 0
                base[off + 1] = 0
                base[off + 2] = 255
                base[off + 3] = 255
            }
        }
        CVPixelBufferUnlockBaseAddress(pb, [])

        // 256x144 mask: top half opaque subject (255), bottom half transparent background (0)
        let mw = 256
        let mh = 144
        var mask = [UInt8](repeating: 0, count: mw * mh)
        for y in 0..<(mh / 2) {
            for x in 0..<mw {
                mask[y * mw + x] = 255
            }
        }

        let cutout = try XCTUnwrap(
            WebcamSegmentationController.applyMask(to: pb, mask: mask, maskWidth: mw, maskHeight: mh)
        )
        let cg = try XCTUnwrap(cutout.cgImage(forProposedRect: nil, context: nil, hints: nil))
        XCTAssertEqual(cg.width, width)
        XCTAssertEqual(cg.height, height)

        // Read back output BGRA pixels to verify polarity and top/bottom orientation
        var outBytes = [UInt8](repeating: 0, count: width * height * 4)
        let ctx = try XCTUnwrap(
            CGContext(
                data: &outBytes,
                width: width,
                height: height,
                bitsPerComponent: 8,
                bytesPerRow: width * 4,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
            )
        )
        ctx.clear(CGRect(x: 0, y: 0, width: width, height: height))
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: width, height: height))

        let topIdx = (2 * width + 16) * 4
        XCTAssertGreaterThanOrEqual(outBytes[topIdx + 2], 240, "Top subject pixel should keep red channel")
        XCTAssertGreaterThanOrEqual(outBytes[topIdx + 3], 240, "Top subject pixel should remain opaque")

        let bottomIdx = (13 * width + 16) * 4
        XCTAssertLessThanOrEqual(outBytes[bottomIdx + 3], 10, "Bottom background pixel should be transparent")

        // Controller clearIfNeeded is safe when idle
        let segController = WebcamSegmentationController()
        segController.clearIfNeeded()
        XCTAssertNil(segController.pausedCutoutImage(for: "/tmp/cam.mp4"))
    }
}

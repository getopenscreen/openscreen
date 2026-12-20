import AppKit
import AVFoundation
import CoreMedia
import CoreVideo
import Foundation
import Metal
@testable import OpenScreenAppKit
import OpenScreenCoreBridge
import XCTest

final class PreviewExportParityTests: XCTestCase {
    // MARK: - 1. Real CI `Preview == Export` Pixel-Parity (SSOT `os_mac_preview_*` vs `compositor_macos` Export)

    @MainActor
    func testKitchenSinkPreviewMatchesExportPixelParity() throws {
        guard let device = SharedMetalContext.shared.device,
              let queue = SharedMetalContext.shared.commandQueue else {
            throw XCTSkip("Metal device/queue unavailable in headless environment")
        }

        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-preview-export-parity-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let screenURL = tmpDir.appendingPathComponent("screen.mp4")
        let webcamURL = tmpDir.appendingPathComponent("webcam.mp4")
        let cursorURL = tmpDir.appendingPathComponent("screen.mp4.cursor.json")
        let exportURL = tmpDir.appendingPathComponent("exported.mp4")

        try writePatternMP4(to: screenURL, width: 640, height: 360, frameCount: 45, fps: 30, webcamVariant: false)
        try writePatternMP4(to: webcamURL, width: 320, height: 240, frameCount: 45, fps: 30, webcamVariant: true)
        try writeCursorSidecar(to: cursorURL, durationSec: 1.5)

        let controller = makeKitchenSinkController(
            screenPath: screenURL.path,
            webcamPath: webcamURL.path,
            rotationPreset: "orbit",
            includeShaderEffects: true
        )
        let coreDoc = try XCTUnwrap(controller.currentCoreDocument)
        let snapshotJSON = try coreDoc.toJSON()

        // 1. Compose live preview frame through `MacPreviewCompositor` (`os_mac_preview_*` SSOT)
        let outW: UInt32 = 640
        let outH: UInt32 = 360
        let sampleSec = 0.70

        let preview = try MacPreviewCompositor(
            device: device,
            commandQueue: queue,
            width: outW,
            height: outH
        )
        preview.setDeterministic(true)
        try preview.syncDocument(coreDoc, fps: 30.0)

        let screenDecoder = ZeroCopyPreviewPlayer(
            pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            maxCacheFrames: 60,
            queueLabel: "com.getopenscreen.test.parity.screen",
            generatePausedStillImages: false
        )
        let webcamDecoder = ZeroCopyPreviewPlayer(
            pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            maxCacheFrames: 60,
            queueLabel: "com.getopenscreen.test.parity.webcam",
            generatePausedStillImages: false
        )
        screenDecoder.loadIfNeeded(path: screenURL.path)
        webcamDecoder.loadIfNeeded(path: webcamURL.path)

        let screenPB = try XCTUnwrap(
            screenDecoder.decodeSynchronouslyForBenchmark(atSourceSec: sampleSec, keyframeFast: false),
            "Failed to decode synthetic NV12 screen frame"
        )
        let webcamPB = try XCTUnwrap(
            webcamDecoder.decodeSynchronouslyForBenchmark(atSourceSec: sampleSec, keyframeFast: false),
            "Failed to decode synthetic NV12 webcam frame"
        )

        let previewQuad = try preview.compose(
            screenBuffer: screenPB,
            webcamBuffer: webcamPB,
            timelineSec: sampleSec
        )
        XCTAssertTrue(previewQuad.valid, "os_mac_preview_compose must emit a valid footage quad")
        XCTAssertTrue(previewQuad.projective, "3D orbit zoom must activate a projective perspective quad in preview")
        XCTAssertEqual(preview.renderSize.width, outW)
        XCTAssertEqual(preview.renderSize.height, outH)

        let rtTexture = preview.retainCompositedTexture()
        XCTAssertNotNil(rtTexture, "os_mac_preview_rt_texture_ptr must return a zero-copy Metal render target")
        XCTAssertEqual(rtTexture?.width, Int(outW))
        XCTAssertEqual(rtTexture?.height, Int(outH))

        let previewReadback = try preview.readbackRGBA()
        XCTAssertEqual(previewReadback.width, outW)
        XCTAssertEqual(previewReadback.height, outH)
        XCTAssertEqual(previewReadback.rgba.count, Int(outW * outH * 4))

        // 2. Export the exact same document through `compositor_macos::Compositor` (`os_mac_export_run`)
        let exportConfig = ExportConfigDTO(
            width: outW,
            height: outH,
            fps: 30.0,
            format: .mp4,
            quality: .master,
            outputPath: exportURL.path,
            muteRecording: true
        )
        let renderJob = NativeRenderJob { _ in }
        try renderJob.render(snapshot: snapshotJSON, config: exportConfig, loopGIF: false)
        XCTAssertTrue(FileManager.default.fileExists(atPath: exportURL.path))

        // 3. Decode the exact matching exported frame and assert pixel-level parity with live preview
        let exportDecoder = ZeroCopyPreviewPlayer(
            pixelFormat: kCVPixelFormatType_32BGRA,
            maxCacheFrames: 60,
            queueLabel: "com.getopenscreen.test.parity.export",
            generatePausedStillImages: false
        )
        exportDecoder.loadIfNeeded(path: exportURL.path)
        let exportedPB = try XCTUnwrap(
            exportDecoder.decodeSynchronouslyForBenchmark(atSourceSec: sampleSec, keyframeFast: false),
            "Failed to decode exported MP4 frame at \(sampleSec)s"
        )
        let exportRGBA = try extractRGBA(fromBGRA: exportedPB)
        XCTAssertEqual(exportRGBA.count, previewReadback.rgba.count)

        let previewStdDev = rgbStandardDeviation(previewReadback.rgba)
        XCTAssertGreaterThan(previewStdDev, 12.0, "Preview frame must contain non-blank composited content")

        let meanDiff = meanAbsRGBDiff(previewReadback.rgba, exportRGBA)
        XCTAssertLessThan(
            meanDiff,
            8.0,
            "macOS live preview (`os_mac_preview_*`) diverged from Export (`compositor_macos`): mean RGB diff = \(meanDiff)/255"
        )

        // 4. Verify Off-Menu WGSL->MSL `shaderEffects` actively altered rendered pixels vs no-shader baseline
        let baselineController = makeKitchenSinkController(
            screenPath: screenURL.path,
            webcamPath: webcamURL.path,
            rotationPreset: "orbit",
            includeShaderEffects: false
        )
        let baselineDoc = try XCTUnwrap(baselineController.currentCoreDocument)
        try preview.syncDocument(baselineDoc, fps: 30.0)
        _ = try preview.compose(
            screenBuffer: screenPB,
            webcamBuffer: webcamPB,
            timelineSec: sampleSec
        )
        let baselineReadback = try preview.readbackRGBA()
        let shaderFxDelta = meanAbsRGBDiff(previewReadback.rgba, baselineReadback.rgba)
        XCTAssertGreaterThan(
            shaderFxDelta,
            15.0,
            "Off-Menu WGSL->MSL `shaderEffects` must visibly alter composited pixels (got mean delta = \(shaderFxDelta))"
        )
    }

    // MARK: - 2. Bug 1 (P0): 3D Zoom Rotations (`none`, `left`, `right`, `orbit`)

    @MainActor
    func test3DZoomRotationPresetsProduceDistinctProjectiveQuadsAndPixels() throws {
        guard let device = SharedMetalContext.shared.device,
              let queue = SharedMetalContext.shared.commandQueue else {
            throw XCTSkip("Metal device/queue unavailable in headless environment")
        }

        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-zoom-3d-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let screenURL = tmpDir.appendingPathComponent("screen.mp4")
        let cursorURL = tmpDir.appendingPathComponent("screen.mp4.cursor.json")
        try writePatternMP4(to: screenURL, width: 640, height: 360, frameCount: 45, fps: 30, webcamVariant: false)
        try writeCursorSidecar(to: cursorURL, durationSec: 1.5)

        let screenDecoder = ZeroCopyPreviewPlayer(
            pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            maxCacheFrames: 60,
            queueLabel: "com.getopenscreen.test.zoom3d.screen",
            generatePausedStillImages: false
        )
        screenDecoder.loadIfNeeded(path: screenURL.path)
        let samplePB = try XCTUnwrap(
            screenDecoder.decodeSynchronouslyForBenchmark(atSourceSec: 0.70, keyframeFast: false)
        )

        let preview = try MacPreviewCompositor(device: device, commandQueue: queue, width: 640, height: 360)
        preview.setDeterministic(true)

        func render(preset: String?, focusMode: String = "manual", at sec: Double) throws -> (PreviewFootageQuad, [UInt8]) {
            let controller = makeKitchenSinkController(
                screenPath: screenURL.path,
                webcamPath: nil,
                rotationPreset: preset,
                zoomFocusMode: focusMode
            )
            let coreDoc = try XCTUnwrap(controller.currentCoreDocument)
            try preview.syncDocument(coreDoc, fps: 30.0)
            let quad = try preview.compose(screenBuffer: samplePB, webcamBuffer: nil, timelineSec: sec)
            let readback = try preview.readbackRGBA()
            return (quad, readback.rgba)
        }

        let (flatQuad, flatRGBA) = try render(preset: nil, at: 0.70)
        let (leftQuad, leftRGBA) = try render(preset: "left", at: 0.70)
        let (rightQuad, rightRGBA) = try render(preset: "right", at: 0.70)
        // `orbit` orbits dynamically with the cursor in `focusMode: "auto"` (fixed vantage in manual mode)
        let (orbitEarlyQuad, orbitEarlyRGBA) = try render(preset: "orbit", focusMode: "auto", at: 0.25)
        let (orbitLateQuad, orbitLateRGBA) = try render(preset: "orbit", focusMode: "auto", at: 1.15)

        XCTAssertTrue(flatQuad.valid)
        XCTAssertFalse(flatQuad.projective, "Flat zoom (no rotation preset) must remain non-projective")

        XCTAssertTrue(leftQuad.valid && leftQuad.projective, "3D `left` zoom must produce a projective quad")
        XCTAssertTrue(rightQuad.valid && rightQuad.projective, "3D `right` zoom must produce a projective quad")
        XCTAssertTrue(orbitEarlyQuad.valid && orbitEarlyQuad.projective, "3D `orbit` zoom must produce a projective quad")
        XCTAssertTrue(orbitLateQuad.valid && orbitLateQuad.projective)

        XCTAssertNotEqual(leftQuad.corners, flatQuad.corners)
        XCTAssertNotEqual(rightQuad.corners, flatQuad.corners)
        XCTAssertNotEqual(leftQuad.corners, rightQuad.corners, "`left` and `right` 3D tilt must tilt opposite sides")
        XCTAssertNotEqual(orbitEarlyQuad.corners, orbitLateQuad.corners, "`orbit` 3D tilt must animate across the zoom span")

        XCTAssertGreaterThan(meanAbsRGBDiff(flatRGBA, leftRGBA), 1.5, "`left` 3D zoom must visibly change rendered pixels")
        XCTAssertGreaterThan(meanAbsRGBDiff(flatRGBA, rightRGBA), 1.5, "`right` 3D zoom must visibly change rendered pixels")
        XCTAssertGreaterThan(meanAbsRGBDiff(leftRGBA, rightRGBA), 1.5, "`left` and `right` 3D zooms must render distinct pixels")
        XCTAssertGreaterThan(meanAbsRGBDiff(orbitEarlyRGBA, orbitLateRGBA), 0.5, "`orbit` 3D zoom must animate pixels across time")
    }

    // MARK: - 3. Export Dimensions & Rust SSOT `compute_export_dimensions` Parity

    @MainActor
    func testExportDimensionsAspectRatioAndRustCoreParity() throws {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let src: (width: UInt32, height: UInt32) = (1920, 1080)

        let cases: [(ratio: String, quality: NativeExportQuality, expectedW: UInt32, expectedH: UInt32)] = [
            ("16:9", .p720, 1280, 720),
            ("16:9", .p1080, 1920, 1080),
            ("16:9", .p2160, 3840, 2160),
            ("9:16", .p1080, 1080, 1920),
            ("9:16", .p2160, 2160, 3840),
            ("1:1", .p1080, 1080, 1080),
            ("4:3", .p1080, 1440, 1080),
            ("4:5", .p1080, 1080, 1350),
            ("21:9", .p1080, 2520, 1080),
        ]

        let coreDoc = try XCTUnwrap(controller.currentCoreDocument)
        for c in cases {
            let swiftDims = c.quality.resolvedDimensions(aspectRatio: c.ratio, source: src)
            XCTAssertEqual(swiftDims.width, c.expectedW, "Swift width mismatch for \(c.ratio) \(c.quality)")
            XCTAssertEqual(swiftDims.height, c.expectedH, "Swift height mismatch for \(c.ratio) \(c.quality)")

            let rustDims = try coreDoc.computeExportDimensions(
                quality: c.quality.coreQualityToken,
                aspectRatioOverride: c.ratio
            )
            XCTAssertEqual(rustDims.width, c.expectedW, "Rust SSOT width mismatch for \(c.ratio) \(c.quality)")
            XCTAssertEqual(rustDims.height, c.expectedH, "Rust SSOT height mismatch for \(c.ratio) \(c.quality)")
        }
    }

    // MARK: - 4. Canonical v9 Schema Round-Trip & Inspector Sync/Hydrate Parity

    @MainActor
    func testDocumentModelSchemaRoundTripAndCompositionSyncParity() throws {
        var doc = AppDocumentController.makeSampleDemoDocument()
        doc.zoomRanges = [
            AxcutZoomRegionModel(
                id: "z-3d",
                startMs: 500,
                endMs: 2500,
                clipId: doc.timeline.clips.first?.id,
                sourceStartSec: 0.5,
                sourceEndSec: 2.5,
                depth: 3,
                focus: ZoomFocusModel(cx: 0.35, cy: 0.65),
                rotationPreset: "right"
            ),
        ]
        doc.annotations = [
            AxcutAnnotationRegionModel(
                id: "ann-blur",
                startMs: 200,
                endMs: 1800,
                clipId: doc.timeline.clips.first?.id,
                sourceStartSec: 0.2,
                sourceEndSec: 1.8,
                type: .blur,
                content: "",
                space: "screen",
                position: Point2DModel(x: 15, y: 20),
                size: Size2DModel(width: 25, height: 15),
                style: AnnotationStyleModel(textAnimation: "slide-left"),
                zIndex: 2,
                annotationSource: "agent",
                blurData: BlurDataModel(
                    type: "blur",
                    shape: "freehand",
                    color: "black",
                    intensity: 16.0,
                    blockSize: 12.0,
                    freehandPoints: [Point2DModel(x: 0.1, y: 0.2), Point2DModel(x: 0.8, y: 0.7)]
                )
            ),
        ]
        doc.layoutRegions = [
            LayoutRegionModel(
                id: "lay-1",
                startMs: 1000,
                endMs: 3000,
                clipId: doc.timeline.clips.first?.id,
                sourceStartSec: 1.0,
                sourceEndSec: 3.0,
                preset: .dualFrame,
                legacyCamera: .object(["zoom": .double(1.25)])
            ),
        ]
        doc.shaderEffects = [.object(["id": .string("fx-1"), "name": .string("Glow")])]
        doc.shaderEffectRanges = [.object(["effectId": .string("fx-1"), "startMs": .double(0), "endMs": .double(1000)])]

        let encoded = try JSONEncoder().encode(doc)
        let decoded = try JSONDecoder().decode(AxcutDocumentModel.self, from: encoded)
        XCTAssertEqual(decoded.zoomRanges.first?.sourceStartSec, 0.5)
        XCTAssertEqual(decoded.zoomRanges.first?.sourceEndSec, 2.5)
        XCTAssertEqual(decoded.zoomRanges.first?.rotationPreset, "right")
        XCTAssertEqual(decoded.annotations.first?.sourceStartSec, 0.2)
        XCTAssertEqual(decoded.annotations.first?.space, "screen")
        XCTAssertEqual(decoded.annotations.first?.annotationSource, "agent")
        XCTAssertEqual(decoded.annotations.first?.blurData?.freehandPoints?.count, 2)
        XCTAssertEqual(decoded.annotations.first?.blurData?.intensity, 16.0)
        XCTAssertEqual(decoded.layoutRegions?.first?.sourceEndSec, 3.0)
        XCTAssertNotNil(decoded.layoutRegions?.first?.legacyCamera)
        XCTAssertEqual(decoded.shaderEffects?.count, 1)
        XCTAssertEqual(decoded.shaderEffectRanges?.count, 1)

        // All 9 webcam anchors + voiceEnhance + canonical gradient CSS (zero dead `backgroundGradientIndex`) + +12dB gain
        let controller = AppDocumentController(document: decoded)
        let allAnchors = [
            "TopLeft", "TopCenter", "TopRight",
            "MiddleLeft", "Center", "MiddleRight",
            "BottomLeft", "BottomCenter", "BottomRight",
        ]
        for anchor in allAnchors {
            controller.composition.webcamAnchor = anchor
            controller.syncCoreDocumentFromModel()
            let reloaded = AppDocumentController(document: controller.document)
            XCTAssertEqual(reloaded.composition.webcamAnchor, anchor, "Anchor \(anchor) must survive sync/hydrate round-trip")
        }

        controller.composition.backgroundKind = .gradient
        controller.composition.backgroundGradientIndex = 2
        controller.composition.wallpaperValue = "linear-gradient(135deg, #064e3b 0%, #0f172a 100%)"
        controller.composition.webcamShape = .square
        controller.composition.voiceEnhance = true
        controller.outputGain = Float(pow(10.0, 9.0 / 20.0)) // +9 dB
        controller.syncCoreDocumentFromModel()

        XCTAssertNil(
            controller.document.legacyEditor?["backgroundGradientIndex"],
            "Dead Mac-only key `backgroundGradientIndex` must never be written into legacyEditor"
        )
        let reloaded = AppDocumentController(document: controller.document)
        XCTAssertEqual(reloaded.composition.backgroundGradientIndex, 2)
        XCTAssertEqual(reloaded.composition.webcamShape, .square)
        XCTAssertTrue(reloaded.composition.voiceEnhance)
        XCTAssertEqual(Double(reloaded.outputGain), pow(10.0, 9.0 / 20.0), accuracy: 0.02)

        // Preset appearance anchor normalization against Rust `CamAnchorKind`
        controller.composition.webcamAnchor = "TopCenter"
        let appearance = controller.composition.toStylePresetAppearance()
        XCTAssertEqual(appearance.camAnchor, "Top")
        var restored = EditorCompositionSettings()
        restored.apply(appearance: appearance)
        XCTAssertEqual(restored.webcamAnchor, "TopCenter")
    }

    // MARK: - 5. Controller, Capture & Audio Parity Fixes

    @MainActor
    func testControllerCaptureAndAudioParityFixes() throws {
        // 5a. `applyStudioPreset` applies frame + shadowIntensity
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let presetJSON = """
        {
            "id": "macbook-studio",
            "label": "MacBook Studio",
            "bgTab": "Gradient",
            "wallpaper": "linear-gradient(135deg, #0f172a 0%, #1e3a8a 100%)",
            "paddingPct": 12.0,
            "roundnessPx": 18.0,
            "shadow": "Strong",
            "frame": "laptop",
            "ratio": "16:9"
        }
        """
        let presetSpec = try JSONDecoder().decode(StudioPresetSpecDTO.self, from: Data(presetJSON.utf8))
        controller.applyStudioPreset(presetSpec)
        XCTAssertEqual(controller.composition.framePreset, .laptop)
        XCTAssertGreaterThanOrEqual(controller.composition.shadowIntensity, 0.8)

        // 5b. `addZoomRegion` resolves the active clip containing `start` (NOT `clips.first`)
        var multiClipDoc = AppDocumentController.makeSampleDemoDocument()
        let assetId = multiClipDoc.assets.first?.id ?? "asset-1"
        multiClipDoc.timeline.clips = [
            AxcutClipModel(
                id: "clip-1",
                assetId: assetId,
                sourceStartSec: 0,
                sourceEndSec: 4,
                timelineStartSec: 0,
                timelineEndSec: 4,
                wordRefs: [],
                origin: .user,
                reason: "clip1",
                cropRegion: nil,
                rotation: nil,
                insertedSpeech: nil
            ),
            AxcutClipModel(
                id: "clip-2",
                assetId: assetId,
                sourceStartSec: 4,
                sourceEndSec: 10,
                timelineStartSec: 4,
                timelineEndSec: 10,
                wordRefs: [],
                origin: .user,
                reason: "clip2",
                cropRegion: nil,
                rotation: nil,
                insertedSpeech: nil
            ),
        ]
        let multiCtrl = AppDocumentController(document: multiClipDoc)
        multiCtrl.addZoomRegion(at: 6.0, durationSec: 2.0, depth: 2)
        XCTAssertEqual(multiCtrl.document.zoomRanges.last?.clipId, "clip-2")

        // 5c. `trimAudioTrack` updates `sourceStartSec` & `sourceEndSec`
        multiCtrl.document.audioTracks = [
            AxcutAudioTrackModel(
                id: "aud-1",
                trackId: "music-1",
                startMs: 1000,
                endMs: 5000,
                assetId: "bgm-1",
                kind: .music,
                durationSec: 10.0,
                offsetMs: 0,
                gainDb: 0,
                loopEnabled: false,
                fadeInMs: 0,
                fadeOutMs: 0,
                muted: false,
                label: "BGM",
                origin: .user,
                clipId: nil,
                sourceStartSec: 0.0,
                sourceEndSec: 4.0,
                endOverflowMs: nil
            ),
        ]
        multiCtrl.trimAudioTrack(id: "aud-1", newStartMs: 1500, newEndMs: 5000, leadingEdge: true)
        XCTAssertEqual(multiCtrl.document.audioTracks.first?.sourceStartSec ?? -1, 0.5, accuracy: 0.01)
        XCTAssertEqual(multiCtrl.document.audioTracks.first?.sourceEndSec ?? -1, 4.0, accuracy: 0.01)
        multiCtrl.trimAudioTrack(id: "aud-1", newStartMs: 1500, newEndMs: 4500, leadingEdge: false)
        XCTAssertEqual(multiCtrl.document.audioTracks.first?.sourceStartSec ?? -1, 0.5, accuracy: 0.01)
        XCTAssertEqual(multiCtrl.document.audioTracks.first?.sourceEndSec ?? -1, 3.5, accuracy: 0.01)

        // 5d. Capture cursor helpers: semantic type + primary display Y inversion
        XCTAssertEqual(NativeScreenCaptureManager.resolveSemanticCursorType(for: .pointingHand), "pointer")
        XCTAssertEqual(NativeScreenCaptureManager.resolveSemanticCursorType(for: .iBeam), "text")
        XCTAssertEqual(NativeScreenCaptureManager.resolveSemanticCursorType(for: .arrow), "arrow")
        let flipped = NativeScreenCaptureManager.convertCocoaScreenPointToTopDown(
            NSPoint(x: 240, y: 900),
            primaryScreenHeight: 1080
        )
        XCTAssertEqual(flipped.x, 240, accuracy: 0.001)
        XCTAssertEqual(flipped.y, 180, accuracy: 0.001)

        // 5e. LiveAudioEngine scales aux track rate by `transportRate` and silences clean shuttle >4x
        let planJSON = """
        {
            "timelineSec": 1.0,
            "sourceTimeSec": 1.0,
            "clipIndex": 0,
            "primaryAssetId": "primary-1",
            "playbackRate": 1.5,
            "primaryMuted": false,
            "primaryGain": 0.85,
            "tracks": [
                {
                    "trackId": "bgm-1",
                    "assetId": "bgm-asset",
                    "kind": "music",
                    "gain": 0.6,
                    "muted": false,
                    "sourceTimeSec": 1.0,
                    "playbackRate": 1.5
                }
            ]
        }
        """
        let plan = try JSONDecoder().decode(AudioMixerPlanDTO.self, from: Data(planJSON.utf8))
        let engine = LiveAudioEngine()
        engine.applyMixerPlan(plan, masterGain: 1.0, playing: false, transportRate: 2.0)
        XCTAssertEqual(engine.primaryGainApplied, 0.85, accuracy: 0.01)
        XCTAssertEqual(engine.trackStates["bgm-1"]?.playbackRate ?? 0, 3.0, accuracy: 0.01)

        engine.applyMixerPlan(plan, masterGain: 1.0, playing: false, transportRate: 6.0)
        XCTAssertEqual(engine.primaryGainApplied, 0.0, accuracy: 0.001)
        XCTAssertEqual(engine.trackStates["bgm-1"]?.effectiveGain ?? 1, 0.0, accuracy: 0.001)
    }

    // MARK: - Synthetic Media & Pixel Comparison Helpers

    private static let offMenuParityShaderWGSL = """
    fn effect(uv: vec2<f32>) -> vec4<f32> {
        let c = frame(uv);
        let mix_amt = clamp(params.strength, 0.0, 1.0);
        let inv = vec3<f32>(1.0 - c.r, c.g * 0.85 + 0.15, 1.0 - c.b * 0.5);
        return vec4<f32>(mix(c.rgb, inv, mix_amt), c.a);
    }
    """

    @MainActor
    private func makeKitchenSinkController(
        screenPath: String,
        webcamPath: String?,
        rotationPreset: String?,
        includeShaderEffects: Bool = false,
        zoomFocusMode: String = "manual"
    ) -> AppDocumentController {
        let now = "2026-01-01T00:00:00Z"
        let camTrack = webcamPath.map {
            AxcutCameraTrackModel(
                sourcePath: $0,
                startMs: 0,
                offsetMs: 0,
                visible: true,
                width: 320,
                height: 240
            )
        }
        let asset = AxcutAssetModel(
            id: "asset-parity",
            kind: .video,
            label: "Parity Screen",
            originalPath: screenPath,
            proxyPath: nil,
            waveformPath: nil,
            durationSec: 1.5,
            sizeBytes: nil,
            video: AxcutAssetVideoModel(codec: "h264", width: 640, height: 360, fps: 30),
            audio: nil,
            cameraTrack: camTrack,
            transcriptionFailure: nil
        )
        let clip = AxcutClipModel(
            id: "clip-parity",
            assetId: asset.id,
            sourceStartSec: 0,
            sourceEndSec: 1.5,
            timelineStartSec: 0,
            timelineEndSec: 1.5,
            wordRefs: [],
            origin: .user,
            reason: "parity",
            cropRegion: nil,
            rotation: nil,
            insertedSpeech: nil
        )
        let zoom = AxcutZoomRegionModel(
            id: "zoom-parity",
            startMs: 100,
            endMs: 1400,
            clipId: clip.id,
            sourceStartSec: 0.1,
            sourceEndSec: 1.4,
            depth: 2,
            focus: ZoomFocusModel(cx: 0.45, cy: 0.55),
            focusMode: zoomFocusMode,
            customScale: 1.75,
            source: "manual",
            hideCursor: false,
            rotationPreset: rotationPreset
        )
        let textAnn = AxcutAnnotationRegionModel(
            id: "ann-text",
            startMs: 0,
            endMs: 1500,
            clipId: clip.id,
            type: .text,
            content: "SSOT Parity",
            textContent: "SSOT Parity",
            position: Point2DModel(x: 12, y: 12),
            size: Size2DModel(width: 28, height: 12),
            style: AnnotationStyleModel(
                color: "#ffffff",
                backgroundColor: "rgba(10,13,18,0.78)",
                fontSize: 28,
                fontFamily: "Inter",
                fontWeight: "bold",
                textAnimation: "slide-left"
            ),
            zIndex: 1
        )
        let arrowAnn = AxcutAnnotationRegionModel(
            id: "ann-arrow",
            startMs: 0,
            endMs: 1500,
            clipId: clip.id,
            type: .figure,
            content: "",
            position: Point2DModel(x: 58, y: 20),
            size: Size2DModel(width: 18, height: 14),
            style: AnnotationStyleModel(),
            zIndex: 2,
            figureData: FigureDataModel(arrowDirection: "up-right", color: "#10b981", strokeWidth: 5)
        )
        let blurAnn = AxcutAnnotationRegionModel(
            id: "ann-mosaic",
            startMs: 0,
            endMs: 1500,
            clipId: clip.id,
            type: .blur,
            content: "",
            position: Point2DModel(x: 14, y: 66),
            size: Size2DModel(width: 20, height: 16),
            style: AnnotationStyleModel(),
            zIndex: 3,
            blurData: BlurDataModel(type: "mosaic", shape: "rectangle", color: "black", intensity: 14.0, blockSize: 12.0)
        )
        var doc = AxcutDocumentModel(
            schemaVersion: 9,
            project: AxcutProjectModel(
                id: "proj-parity",
                title: "Parity Test",
                createdAt: now,
                updatedAt: now,
                primaryAssetId: asset.id,
                vocabulary: nil
            ),
            assets: [asset],
            transcript: AxcutTranscriptModel(
                assetId: asset.id,
                language: "en",
                segments: [],
                words: [
                    AxcutWordModel(
                        id: "w-1",
                        segmentId: "seg-1",
                        startSec: 0.3,
                        endSec: 1.0,
                        text: "Preview",
                        originalText: nil,
                        source: .asr,
                        cameraRequested: nil,
                        keepVoice: nil,
                        fragmentOf: nil
                    ),
                    AxcutWordModel(
                        id: "w-2",
                        segmentId: "seg-1",
                        startSec: 1.0,
                        endSec: 1.5,
                        text: "Export",
                        originalText: nil,
                        source: .asr,
                        cameraRequested: nil,
                        keepVoice: nil,
                        fragmentOf: nil
                    ),
                ],
                sourceDslPath: nil,
                sourceJsonPath: nil
            ),
            timeline: AxcutTimelineModel(
                clips: [clip],
                captionRanges: [AxcutRangeModel(startSec: 0.0, endSec: 1.5, reason: "Preview equals export")]
            ),
            annotations: [textAnn, arrowAnn, blurAnn],
            zoomRanges: [zoom],
            legacyEditor: [
                "captions": .object(["enabled": .bool(true)]),
            ]
        )
        if includeShaderEffects {
            doc.shaderEffects = [
                .object([
                    "id": .string("fx_ssot_tint"),
                    "name": .string("SSOT Invert Tint"),
                    "description": .string("Deterministic contrast and inversion shader for Preview==Export parity"),
                    "contract": .int(1),
                    "code": .string(Self.offMenuParityShaderWGSL),
                    "params": .array([
                        .object([
                            "type": .string("number"),
                            "name": .string("strength"),
                            "label": .string("Strength"),
                            "default": .double(0.75),
                            "min": .double(0.0),
                            "max": .double(1.0),
                        ]),
                    ]),
                    "origin": .string("agent"),
                ]),
            ]
            doc.shaderEffectRanges = [
                .object([
                    "id": .string("fxr_ssot_1"),
                    "startMs": .double(0.0),
                    "endMs": .double(1500.0),
                    "effectId": .string("fx_ssot_tint"),
                    "values": .object([
                        "strength": .double(0.75),
                    ]),
                    "target": .string("image"),
                ]),
            ]
        }
        let controller = AppDocumentController(document: doc)
        controller.composition.backgroundKind = .gradient
        controller.composition.backgroundGradientIndex = 1
        controller.composition.wallpaperValue = "linear-gradient(135deg, #0f172a 0%, #1e3a8a 100%)"
        controller.composition.aspectRatio = "16:9"
        controller.composition.framePreset = .laptop
        controller.composition.padding = 36
        controller.composition.cornerRadius = 14
        controller.composition.shadowIntensity = 0.55
        controller.composition.motionBlur = 0.35
        controller.composition.layoutPreset = webcamPath == nil ? .noWebcam : .pictureInPicture
        controller.composition.webcamShape = .rectangle
        controller.composition.webcamAnchor = "BottomRight"
        controller.composition.editableCursorEnabled = true
        controller.composition.cursor3D = true
        controller.composition.clickImpact = true
        controller.syncCoreDocumentFromModel()
        return controller
    }

    private func writeCursorSidecar(to url: URL, durationSec: Double) throws {
        let count = Int((durationSec * 30.0).rounded())
        var samples: [[String: Any]] = []
        samples.reserveCapacity(count)
        for i in 0..<count {
            let t = Double(i) / 30.0
            let isClick = (i == 21)
            samples.append([
                "timeMs": t * 1000.0,
                "cx": 0.25 + 0.45 * (t / max(0.1, durationSec)),
                "cy": 0.30 + 0.35 * sin(t * 2.5) * 0.5 + 0.15,
                "interactionType": isClick ? "click" : "move",
                "cursorType": isClick ? "pointer" : "arrow",
                "visible": true,
            ])
        }
        let payload: [String: Any] = ["version": 2, "samples": samples]
        let data = try JSONSerialization.data(withJSONObject: payload, options: [])
        try data.write(to: url)
    }

    private func writePatternMP4(
        to url: URL,
        width: Int,
        height: Int,
        frameCount: Int,
        fps: Int32,
        webcamVariant: Bool
    ) throws {
        let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
        let settings: [String: Any] = [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: 4_000_000,
                AVVideoMaxKeyFrameIntervalKey: 30,
                AVVideoExpectedSourceFrameRateKey: Int(fps),
            ],
        ]
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
        input.expectsMediaDataInRealTime = false
        let adaptorAttrs: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: width,
            kCVPixelBufferHeightKey as String: height,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:] as [String: Any],
        ]
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(
            assetWriterInput: input,
            sourcePixelBufferAttributes: adaptorAttrs
        )
        XCTAssertTrue(writer.canAdd(input))
        writer.add(input)
        XCTAssertTrue(writer.startWriting())
        writer.startSession(atSourceTime: .zero)

        for i in 0..<frameCount {
            var retries = 0
            while !input.isReadyForMoreMediaData && retries < 250 {
                Thread.sleep(forTimeInterval: 0.002)
                retries += 1
            }
            XCTAssertTrue(input.isReadyForMoreMediaData)

            var pbOut: CVPixelBuffer?
            let status = CVPixelBufferCreate(
                kCFAllocatorDefault,
                width,
                height,
                kCVPixelFormatType_32BGRA,
                adaptorAttrs as CFDictionary,
                &pbOut
            )
            XCTAssertEqual(status, kCVReturnSuccess)
            let pb = try XCTUnwrap(pbOut)

            CVPixelBufferLockBaseAddress(pb, [])
            let stride = CVPixelBufferGetBytesPerRow(pb)
            let base = try XCTUnwrap(CVPixelBufferGetBaseAddress(pb)).assumingMemoryBound(to: UInt8.self)
            for y in 0..<height {
                let topHalf = y < (height / 2)
                for x in 0..<width {
                    let leftHalf = x < (width / 2)
                    let diag = abs((x * height) - (y * width)) < (width * 18)
                    let r: UInt8
                    let g: UInt8
                    let b: UInt8
                    if webcamVariant {
                        r = leftHalf ? 220 : 48
                        g = topHalf ? 72 : 210
                        b = diag ? 240 : 140
                    } else if diag {
                        r = 245
                        g = 220
                        b = 55
                    } else if topHalf && leftHalf {
                        r = 40; g = 140; b = 230
                    } else if topHalf {
                        r = 220; g = 70; b = 85
                    } else if leftHalf {
                        r = 45; g = 195; b = 125
                    } else {
                        r = 145; g = 85; b = 215
                    }
                    let off = y * stride + x * 4
                    base[off] = b
                    base[off + 1] = g
                    base[off + 2] = r
                    base[off + 3] = 255
                }
            }
            CVPixelBufferUnlockBaseAddress(pb, [])

            let pts = CMTime(value: CMTimeValue(i), timescale: fps)
            XCTAssertTrue(adaptor.append(pb, withPresentationTime: pts))
        }

        input.markAsFinished()
        let sem = DispatchSemaphore(value: 0)
        writer.finishWriting { sem.signal() }
        XCTAssertEqual(sem.wait(timeout: .now() + 15.0), .success)
        XCTAssertEqual(writer.status, .completed)
    }

    private func extractRGBA(fromBGRA pixelBuffer: CVPixelBuffer) throws -> [UInt8] {
        CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly) }
        let width = CVPixelBufferGetWidth(pixelBuffer)
        let height = CVPixelBufferGetHeight(pixelBuffer)
        let stride = CVPixelBufferGetBytesPerRow(pixelBuffer)
        let base = try XCTUnwrap(CVPixelBufferGetBaseAddress(pixelBuffer)).assumingMemoryBound(to: UInt8.self)
        var rgba = [UInt8](repeating: 255, count: width * height * 4)
        for y in 0..<height {
            let srcRow = y * stride
            let dstRow = y * width * 4
            for x in 0..<width {
                let s = srcRow + x * 4
                let d = dstRow + x * 4
                rgba[d] = base[s + 2]
                rgba[d + 1] = base[s + 1]
                rgba[d + 2] = base[s]
                rgba[d + 3] = 255
            }
        }
        return rgba
    }

    private func meanAbsRGBDiff(_ lhs: [UInt8], _ rhs: [UInt8]) -> Double {
        let pixelCount = min(lhs.count, rhs.count) / 4
        guard pixelCount > 0 else { return 255.0 }
        var sum: Double = 0
        for p in 0..<pixelCount {
            let o = p * 4
            sum += abs(Double(lhs[o]) - Double(rhs[o]))
            sum += abs(Double(lhs[o + 1]) - Double(rhs[o + 1]))
            sum += abs(Double(lhs[o + 2]) - Double(rhs[o + 2]))
        }
        return sum / Double(pixelCount * 3)
    }

    private func rgbStandardDeviation(_ rgba: [UInt8]) -> Double {
        let pixelCount = rgba.count / 4
        guard pixelCount > 0 else { return 0 }
        var mean: Double = 0
        for p in 0..<pixelCount {
            let o = p * 4
            mean += (Double(rgba[o]) + Double(rgba[o + 1]) + Double(rgba[o + 2])) / 3.0
        }
        mean /= Double(pixelCount)
        var variance: Double = 0
        for p in 0..<pixelCount {
            let o = p * 4
            let lum = (Double(rgba[o]) + Double(rgba[o + 1]) + Double(rgba[o + 2])) / 3.0
            let d = lum - mean
            variance += d * d
        }
        return sqrt(variance / Double(pixelCount))
    }
}

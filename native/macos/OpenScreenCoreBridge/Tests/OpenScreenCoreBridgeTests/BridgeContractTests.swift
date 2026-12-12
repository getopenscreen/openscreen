import COpenScreenCore
import Foundation
import XCTest
@testable import OpenScreenCoreBridge

final class BridgeContractTests: XCTestCase {
    func testVersionAndViewportComputation() throws {
        XCTAssertFalse(OpenScreenEngine.coreVersion.isEmpty)
        let vp = try OpenScreenEngine.computeViewport(
            containerWidth: 1280,
            containerHeight: 720,
            sceneWidth: 1920,
            sceneHeight: 1080,
            paddingPx: 0
        )
        XCTAssertEqual(vp.width, 1280, accuracy: 0.1)
        XCTAssertEqual(vp.height, 720, accuracy: 0.1)
        XCTAssertEqual(vp.scale, 1280.0 / 1920.0, accuracy: 0.001)
    }

    func testZeroCopySurfaceValidationContract() throws {
        let invalid = OsGpuSurfaceDesc(
            backend: Metal,
            width: 1920,
            height: 1080,
            scale_factor: 2.0,
            native_handle: nil,
            device_handle: nil
        )
        XCTAssertThrowsError(try OpenScreenEngine.validateZeroCopySurface(invalid))

        var dummyByte: UInt8 = 1
        let valid = withUnsafeMutablePointer(to: &dummyByte) { ptr in
            OsGpuSurfaceDesc(
                backend: Metal,
                width: 1920,
                height: 1080,
                scale_factor: 2.0,
                native_handle: UnsafeMutableRawPointer(ptr),
                device_handle: nil
            )
        }
        XCTAssertNoThrow(try OpenScreenEngine.validateZeroCopySurface(valid))
    }

    func testAIProvidersAndSTTManifestDecoding() throws {
        let providers = try OpenScreenEngine.aiProviders()
        XCTAssertTrue(providers.contains(where: { $0.id == "anthropic" }))
        XCTAssertTrue(providers.contains(where: { $0.id == "openai" }))
        XCTAssertTrue(providers.contains(where: { $0.id == "google" }))

        let manifest = try OpenScreenEngine.sttModelManifest()
        XCTAssertFalse(manifest.models.isEmpty)
        XCTAssertFalse(manifest.ctcAligners.isEmpty)
    }

    func testProjectStoreLifecycleAndAudioMix() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_bridge_test_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let store = try OpenScreenProjectStore(projectsDirectory: tmpDir)
        let doc = try store.createProject(title: "Swift Bridge Demo")
        try store.save(doc)

        let listed = try store.listProjects()
        XCTAssertEqual(listed.count, 1)
        XCTAssertEqual(listed[0].title, "Swift Bridge Demo")

        let loaded = try store.loadProject(id: listed[0].id)
        let json = try loaded.toJSON()
        XCTAssertTrue(json.contains("Swift Bridge Demo"))

        let checkpoint = try store.createCheckpoint(for: loaded)
        XCTAssertEqual(checkpoint.projectId, listed[0].id)

        let mix = try loaded.resolveAudioMix(timelineSec: 0.0, muteRecording: false)
        XCTAssertEqual(mix.timelineSec, 0.0, accuracy: 0.001)
    }

    func testSafeStorageMigrationDryRunHandoff() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_migration_test_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let handoff = """
        {
          "version": 1,
          "sourcePlatform": "darwin",
          "llmConfig": { "provider": "anthropic", "model": "claude-haiku-4-5" },
          "llmCredentials": {
            "anthropic": { "kind": "api-key", "apiKey": "sk-ant-test-1234567890" }
          },
          "audioConfig": { "captureSystemAudio": true, "sampleRateHz": 48000 }
        }
        """
        let report = try OpenScreenEngine.migrateSafeStorage(
            userDataDirectory: tmpDir,
            handoffJSON: handoff,
            dryRun: true
        )
        XCTAssertTrue(report.dryRun)
        XCTAssertEqual(report.status, .migrated)
        XCTAssertEqual(report.migratedProviders, ["anthropic"])
        XCTAssertEqual(report.llmConfig?.provider, "anthropic")
    }

    #if os(macOS)
    func testMetalZeroCopyHostViewInvariants() {
        let view = MetalZeroCopyHostView(frame: NSRect(x: 0, y: 0, width: 800, height: 450))
        XCTAssertTrue(view.wantsLayer)
        XCTAssertTrue(view.layer === view.metalLayer)
        XCTAssertTrue(view.metalLayer.framebufferOnly)
        XCTAssertEqual(view.metalLayer.pixelFormat, .bgra8Unorm)
        XCTAssertFalse(view.metalLayer.presentsWithTransaction)
        let desc = view.syncDrawableSize()
        XCTAssertNotNil(desc)
        XCTAssertNotNil(view.lastViewportRect)

        var params = MetalSceneRenderParams()
        params.zoomScale = 1.5
        params.cornerRadiusPx = 16
        params.annotations = [MetalAnnotationVector(xNorm: 0.1, yNorm: 0.1, wNorm: 0.2, hNorm: 0.1, kind: 0)]
        view.submitZeroCopyScene(screenBuffer: nil, webcamBuffer: nil, params: params)

        if let device = view.device {
            XCTAssertNotNil(MetalZeroCopyPipelines(device: device))
            var pb: CVPixelBuffer?
            let attrs = [kCVPixelBufferMetalCompatibilityKey as String: true] as CFDictionary
            CVPixelBufferCreate(kCFAllocatorDefault, 64, 64, kCVPixelFormatType_32BGRA, attrs, &pb)
            if let pb {
                XCTAssertNotNil(view.sharedContext.makeZeroCopyTexture(from: pb))
            }
        }
    }
    #endif
}

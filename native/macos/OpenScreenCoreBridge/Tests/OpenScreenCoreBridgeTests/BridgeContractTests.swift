import COpenScreenCore
import Foundation
import Network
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

    func testCommandHistoryApplyUndoRedoAndExportPlan() throws {
        let docJSON = """
        {
          "schemaVersion": 9,
          "project": { "id": "p_cmd", "title": "Cmd Test", "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z" },
          "assets": [{ "id": "a1", "kind": "video", "label": "Screen", "originalPath": "/tmp/screen.mp4", "durationSec": 10.0 }],
          "timeline": {
            "clips": [{ "id": "c1", "assetId": "a1", "sourceStartSec": 0.0, "sourceEndSec": 10.0, "timelineStartSec": 0.0, "timelineEndSec": 10.0, "origin": "system", "reason": "Screen" }],
            "gaps": [],
            "trimRanges": [],
            "muteRanges": [],
            "speedRanges": [],
            "captionRanges": []
          },
          "annotations": [],
          "zoomRanges": [],
          "audioTracks": []
        }
        """
        let doc = try OpenScreenDocument(json: docJSON)
        let history = OpenScreenCommandHistory()

        let zoomOut = try doc.applyCommandJSON(
            #"{"type":"addZoomRegion","startMs":1000,"endMs":4000,"depth":3,"cx":0.5,"cy":0.5}"#,
            history: history
        )
        XCTAssertTrue(zoomOut.canUndo)
        XCTAssertFalse(zoomOut.canRedo)
        XCTAssertNotNil(zoomOut.createdId)
        XCTAssertTrue(try doc.toJSON().contains(zoomOut.createdId!))

        let splitOut = try doc.applyCommandJSON(
            #"{"type":"splitClip","clipId":"c1","atTimelineSec":5.0}"#,
            history: history
        )
        XCTAssertNotNil(splitOut.createdId)

        let undoLabel = try doc.undo(history: history)
        XCTAssertFalse(undoLabel.isEmpty)
        XCTAssertFalse(try doc.toJSON().contains(splitOut.createdId!))

        let redoLabel = try doc.redo(history: history)
        XCTAssertFalse(redoLabel.isEmpty)
        XCTAssertTrue(try doc.toJSON().contains(splitOut.createdId!))

        let plan = try doc.exportPlan(
            ExportConfigDTO(
                width: 1280,
                height: 720,
                fps: 30,
                format: .mp4,
                quality: .high,
                outputPath: "/tmp/out.mp4"
            )
        )
        XCTAssertEqual(plan.totalDurationSec, 10.0, accuracy: 0.01)
        XCTAssertEqual(plan.totalFrames, 300)
        XCTAssertTrue(plan.ffmpegArgs.contains("/tmp/out.mp4"))
    }

    func testCoreSttAndAiTurnLoopbackBridges() throws {
        let readyExp = expectation(description: "STT/AI loopback ready")
        let listener = try NWListener(using: .tcp, on: .any)
        var port: UInt16 = 0
        listener.stateUpdateHandler = { state in
            if case .ready = state, let p = listener.port?.rawValue {
                port = p
                readyExp.fulfill()
            }
        }
        listener.newConnectionHandler = { conn in
            conn.start(queue: .global())
            conn.receive(minimumIncompleteLength: 1, maximumLength: 65536) { data, _, _, _ in
                let req = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
                let resp: String
                if req.contains("/inference") {
                    let body = #"{"text":"Core STT","language":"en","segments":[{"id":0,"start":0.0,"end":1.0,"text":"Core STT","words":[{"word":"Core","start":0.0,"end":0.4,"probability":0.99},{"word":"STT","start":0.5,"end":1.0,"probability":0.99}]}]}"#
                    resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n\(body)"
                } else {
                    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello from Rust core\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
                    resp = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: \(sse.utf8.count)\r\nConnection: close\r\n\r\n\(sse)"
                }
                conn.send(content: Data(resp.utf8), completion: .contentProcessed { _ in
                    conn.cancel()
                })
            }
        }
        listener.start(queue: .global())
        wait(for: [readyExp], timeout: 5.0)
        defer { listener.cancel() }

        let tmpWav = FileManager.default.temporaryDirectory.appendingPathComponent("core_stt_\(UUID().uuidString).wav")
        try Data("RIFFtest".utf8).write(to: tmpWav)
        defer { try? FileManager.default.removeItem(at: tmpWav) }

        let stt = try OpenScreenEngine.transcribeLoopback(
            SttTranscribeRequestDTO(wavPath: tmpWav.path, port: port, language: "en")
        )
        XCTAssertEqual(stt.detectedLanguage, "en")
        XCTAssertEqual(stt.segments.first?.words.map(\.text), ["Core", "STT"])

        let doc = try OpenScreenDocument(json: """
        {"schemaVersion":9,"project":{"id":"p_ai","title":"AI","createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-01T00:00:00Z"},"assets":[],"timeline":{"clips":[],"gaps":[],"trimRanges":[],"muteRanges":[],"speedRanges":[],"captionRanges":[]},"annotations":[],"zoomRanges":[],"audioTracks":[]}
        """)
        let aiRes = try doc.runAiChatTurn(
            AiChatTurnRequestDTO(
                provider: "openai",
                model: "gpt-4o",
                apiKey: "test-key",
                baseUrl: "http://127.0.0.1:\(port)",
                prompt: "Say hello",
                allowAgentEdits: false
            )
        )
        XCTAssertEqual(aiRes.answer, "Hello from Rust core")
        XCTAssertFalse(aiRes.mutated)
    }
}

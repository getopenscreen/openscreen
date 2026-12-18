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

    func testPerfTelemetryAndPlaybackClockFFI() throws {
        let tmpFile = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_perf_swift_\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: tmpFile) }

        let perf = OpenScreenPerfTelemetry.withLogPath(tmpFile)
        XCTAssertTrue(perf.isEnabled)
        perf.recordUIFrame(frameMs: 4.2, playing: true, scrubbing: false, timelineSec: 0.0)
        perf.recordUIFrame(frameMs: 4.5, playing: true, scrubbing: false, timelineSec: 0.5, mouseToPresentMs: 2.1)
        perf.recordA11ySync(duringScrub: false)
        perf.recordVideoDecode(decodeMs: 1.6, cacheHit: false, keyframePreview: false, isHardware: true, backend: "videotoolbox")
        perf.flush()

        let report = try perf.report()
        XCTAssertEqual(report.framesPresented, 2)
        XCTAssertEqual(report.a11ySyncsTotal, 1)
        XCTAssertEqual(report.a11ySyncsDuringScrub, 0)
        XCTAssertEqual(report.hwBackend, "videotoolbox")
        XCTAssertEqual(report.videoHwDecode, true)
        XCTAssertTrue(FileManager.default.fileExists(atPath: tmpFile.path))

        let clock = OpenScreenPlaybackClock()
        XCTAssertFalse(clock.isAudioActive)
        clock.isAudioActive = true
        XCTAssertTrue(clock.isAudioActive)
        clock.publishAudioState(heardSec: 2.5, writtenSec: 2.56, effectiveRate: 1.0, playing: true)
        let state = try clock.readHeardState()
        XCTAssertTrue(state.playing)
        XCTAssertGreaterThanOrEqual(state.heardSec, 2.5)
        XCTAssertLessThanOrEqual(state.heardSec, 2.57)

        clock.requestSeek(to: 5.0)
        clock.setPlaying(false, currentSec: 5.0)
        let paused = try clock.readHeardState()
        XCTAssertFalse(paused.playing)
        XCTAssertEqual(paused.heardSec, 5.06, accuracy: 0.1)
    }

    func testOpenscreenAppServicesEndToEndFFI() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_app_services_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        XCTAssertFalse(OpenScreenAppServices.appVersion.isEmpty)
        XCTAssertFalse(try OpenScreenAppServices.defaultConfigDir().path.isEmpty)
        XCTAssertFalse(try OpenScreenAppServices.defaultRecordingsDir(configDir: tmpDir).path.isEmpty)

        // Theme tokens + 18 locales + Lucide icons + Studio presets
        let dark = try OpenScreenAppServices.themeTokens(darkMode: true)
        let light = try OpenScreenAppServices.themeTokens(darkMode: false)
        XCTAssertEqual(dark.mode, "dark")
        XCTAssertEqual(light.mode, "light")
        XCTAssertEqual(dark.topbarH, 57.0, accuracy: 1.5)

        let locales = try OpenScreenAppServices.supportedLocales()
        XCTAssertEqual(locales.count, 18)
        let frBundle = try OpenScreenAppServices.localeBundle(locale: "fr")
        XCTAssertEqual(frBundle.locale, "fr")
        XCTAssertFalse(frBundle.rtl)
        let arBundle = try OpenScreenAppServices.localeBundle(locale: "ar")
        XCTAssertTrue(arBundle.rtl)

        let sparkles = try OpenScreenAppServices.lucideIconShapes(name: "sparkles")
        XCTAssertFalse(sparkles.isEmpty)
        let studioPresets = try OpenScreenAppServices.studioPresets()
        XCTAssertGreaterThanOrEqual(studioPresets.count, 4)

        // Style Presets CRUD
        let initialPresets = try OpenScreenAppServices.listPresets(configDir: tmpDir)
        XCTAssertTrue(initialPresets.contains(where: { $0.id == "builtin_openscreen" }))
        let created = try OpenScreenAppServices.createPreset(
            configDir: tmpDir,
            name: "Mac Native Test",
            appearance: StylePresetAppearanceDTO(paddingPct: 36, roundnessPx: 14)
        )
        XCTAssertEqual(created.name, "Mac Native Test")
        let renamed = try OpenScreenAppServices.renamePreset(configDir: tmpDir, id: created.id, newName: "Mac Renamed")
        XCTAssertEqual(renamed.name, "Mac Renamed")
        let updated = try OpenScreenAppServices.updatePreset(
            configDir: tmpDir,
            id: renamed.id,
            appearance: StylePresetAppearanceDTO(paddingPct: 24, roundnessPx: 16)
        )
        XCTAssertEqual(updated.appearance.paddingPct, 24, accuracy: 0.1)
        try OpenScreenAppServices.setDefaultPreset(configDir: tmpDir, id: updated.id)
        try OpenScreenAppServices.deletePreset(configDir: tmpDir, id: updated.id)

        // Shortcuts load / rebind / save / reset
        let loadedShortcuts = try OpenScreenAppServices.loadShortcuts(configDir: tmpDir)
        XCTAssertNotNil(loadedShortcuts.binding(for: .addZoom))
        let rebound = try OpenScreenAppServices.rebindShortcut(
            configDir: tmpDir,
            action: .addZoom,
            binding: ShortcutBindingDTO(vk: 0x4B, ctrl: true, shift: false, alt: false)
        )
        XCTAssertEqual(rebound.binding(for: .addZoom)?.macOSKeycap, "Cmd + K")
        try OpenScreenAppServices.saveShortcuts(configDir: tmpDir, map: rebound)
        let reset = try OpenScreenAppServices.resetShortcuts(configDir: tmpDir)
        XCTAssertEqual(reset.binding(for: .addZoom)?.keyLabel, "Z")

        // Settings, STT probe, curated models
        var settings = try OpenScreenAppServices.loadSettings(configDir: tmpDir)
        settings.recCountdownSec = 3
        try OpenScreenAppServices.saveSettings(configDir: tmpDir, settings: settings)
        let reloadedSettings = try OpenScreenAppServices.loadSettings(configDir: tmpDir)
        XCTAssertEqual(reloadedSettings.recCountdownSec, 3)

        let sttProbe = try OpenScreenAppServices.probeStt(modelsDir: tmpDir)
        XCTAssertFalse(sttProbe.summary.isEmpty)
        let models = try OpenScreenAppServices.curatedModels(provider: "anthropic")
        XCTAssertFalse(models.isEmpty)

        // Multi-session Chat + Compaction
        var chatStore = try OpenScreenAppServices.loadChatStore(configDir: tmpDir)
        XCTAssertFalse(chatStore.sessions.isEmpty)
        chatStore.sessions[0].messages = (0..<12).map { i in
            ChatSessionMessageDTO(
                id: "m_\(i)",
                role: i % 2 == 0 ? "user" : "assistant",
                content: "Turn \(i) " + String(repeating: "context ", count: 20)
            )
        }
        try OpenScreenAppServices.saveChatStore(configDir: tmpDir, store: chatStore)
        let compacted = try OpenScreenAppServices.compactChatStore(chatStore)
        XCTAssertGreaterThan(compacted.beforeTokens, 0)

        // Transcript operations (words, edit, revert, trim, fillers, silences)
        let transcriptDocJSON = """
        {
          "schemaVersion": 9,
          "project": { "id": "p_tr", "title": "TR", "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z" },
          "assets": [{ "id": "a1", "kind": "video", "label": "Screen", "originalPath": "/tmp/s.mp4", "durationSec": 10.0 }],
          "transcripts": [{
            "assetId": "a1",
            "language": "en",
            "segments": [{ "id": "s1", "kind": "speech", "startSec": 0.0, "endSec": 5.0, "text": "um hello world", "wordIds": ["w1", "w2", "w3"] }],
            "words": [
              { "id": "w1", "segmentId": "s1", "startSec": 0.1, "endSec": 0.4, "text": "um", "source": "asr" },
              { "id": "w2", "segmentId": "s1", "startSec": 0.5, "endSec": 1.0, "text": "hello", "source": "asr" },
              { "id": "w3", "segmentId": "s1", "startSec": 3.0, "endSec": 3.6, "text": "world", "source": "asr" }
            ]
          }],
          "timeline": {
            "clips": [{ "id": "c1", "assetId": "a1", "sourceStartSec": 0.0, "sourceEndSec": 10.0, "timelineStartSec": 0.0, "timelineEndSec": 10.0, "origin": "system", "reason": "Screen" }],
            "gaps": [], "trimRanges": [], "muteRanges": [], "speedRanges": [], "captionRanges": []
          },
          "annotations": [], "zoomRanges": [], "audioTracks": []
        }
        """
        let trDoc = try OpenScreenDocument(json: transcriptDocJSON)
        let words = try trDoc.transcriptWords(lane: "recording")
        XCTAssertEqual(words.count, 3)
        try trDoc.setTranscriptWord(assetId: "a1", wordId: "w2", text: "hi")
        let editedWords = try trDoc.transcriptWords()
        XCTAssertEqual(editedWords.first(where: { $0.wordId == "w2" })?.text, "hi")
        XCTAssertEqual(editedWords.first(where: { $0.wordId == "w2" })?.edited, true)
        try trDoc.revertTranscriptWord(assetId: "a1", wordId: "w2")
        try trDoc.toggleTranscriptTrimSpan(assetId: "a1", startSec: 0.5, endSec: 1.0, reason: "Manual")
        let fillersAdded = try trDoc.cutTranscriptFillers()
        XCTAssertGreaterThanOrEqual(fillersAdded, 1)
        let silencesAdded = try trDoc.cutTranscriptSilences(minGapSec: 1.0)
        XCTAssertGreaterThanOrEqual(silencesAdded, 1)

        // MCP Runtime
        let mcp = OpenScreenMcpRuntime(projectsDirectory: tmpDir)
        let mcpStatus = try mcp.apply(settings: McpSettingsDTO(enabled: true, port: 0, allowEdits: false), token: "testtoken1234567890")
        XCTAssertTrue(mcpStatus.running)
        let queriedStatus = try mcp.status()
        XCTAssertEqual(queriedStatus.port, mcpStatus.port)
        mcp.stop()

        // Recordings scan, Diagnostics ZIP, Scene Assets, Auto-Zoom
        let dummyMp4 = tmpDir.appendingPathComponent("demo.mp4")
        try Data([0, 0, 0, 1]).write(to: dummyMp4)
        let entries = try OpenScreenAppServices.scanRecordings(in: tmpDir)
        XCTAssertTrue(entries.contains(where: { $0.name == "demo.mp4" }))

        let zipData = try OpenScreenAppServices.buildDiagnosticsZip(
            snapshot: DiagnosticsSnapshotDTO(appVersion: "2.5.0-macos", projectTitle: "Bridge Test")
        )
        XCTAssertTrue(zipData.starts(with: Data([0x50, 0x4B, 0x03, 0x04])))

        let sceneJSON = try trDoc.buildSceneJSON(width: 1920, height: 1080, fps: 60)
        let resolvedScene = try OpenScreenAppServices.resolveSceneAssetsJSON(sceneJSON)
        XCTAssertTrue(resolvedScene.contains("1920"))

        let cursorJSON = #"{"samples":[{"timeMs":4200,"cx":0.4,"cy":0.5,"visible":true,"interactionType":"click"},{"timeMs":4300,"cx":0.4,"cy":0.5,"visible":true,"interactionType":"mouseup"}]}"#
        let zooms = try OpenScreenAppServices.planAutoZooms(cursorJSON: cursorJSON, clipDurationMs: 10_000, clipId: "c1")
        XCTAssertFalse(zooms.isEmpty)
        XCTAssertEqual(zooms.first?.clipId, "c1")
    }

    func testNativeWebcamSegmenterBridgeAndMetalMaskContract() throws {
        XCTAssertEqual(NativeWebcamSegmenter.maskWidth, 256)
        XCTAssertEqual(NativeWebcamSegmenter.maskHeight, 144)
        XCTAssertEqual(NativeWebcamSegmenter.maskByteCount, 256 * 144)

        XCTAssertThrowsError(try NativeWebcamSegmenter(modelPath: "/nonexistent/selfie_segmentation_landscape.onnx"))

        #if os(macOS)
        let view = MetalZeroCopyHostView(frame: NSRect(x: 0, y: 0, width: 640, height: 360))
        if let device = view.device {
            XCTAssertNotNil(MetalZeroCopyPipelines(device: device))
        }
        var params = MetalSceneRenderParams()
        params.webcamRectNorm = SIMD4<Float>(0.7, 0.7, 0.25, 0.25)
        params.webcamBgMode = 2
        params.webcamBlurIntensity = 0.65
        view.updateWebcamMask([UInt8](repeating: 200, count: NativeWebcamSegmenter.maskByteCount), width: 256, height: 144)
        view.submitZeroCopyScene(screenBuffer: nil, webcamBuffer: nil, params: params)
        view.clearWebcamMask()

        // Exercise real ONNX inference when the staged runtime + bundled model are present on host.
        if let segmenter = try? NativeWebcamSegmenter() {
            var pb: CVPixelBuffer?
            let attrs = [kCVPixelBufferMetalCompatibilityKey as String: true] as CFDictionary
            CVPixelBufferCreate(kCFAllocatorDefault, 320, 180, kCVPixelFormatType_32BGRA, attrs, &pb)
            if let pb {
                CVPixelBufferLockBaseAddress(pb, [])
                if let base = CVPixelBufferGetBaseAddress(pb) {
                    memset(base, 128, CVPixelBufferGetBytesPerRow(pb) * 180)
                }
                CVPixelBufferUnlockBaseAddress(pb, [])
                var mask: [UInt8] = []
                try segmenter.segment(pixelBuffer: pb, into: &mask)
                XCTAssertEqual(mask.count, NativeWebcamSegmenter.maskByteCount)
            }
        }
        #endif
    }
}

import AppKit
import Network
import OpenScreenCoreBridge
import XCTest
@testable import OpenScreenAppKit

final class OpenScreenAppTests: XCTestCase {
    func testEighteenLocalesAndRTLSupport() {
        XCTAssertEqual(LocalizationManager.supportedLocales.count, 18)

        let rtlCodes = LocalizationManager.supportedLocales.filter(\.isRTL).map(\.code)
        XCTAssertEqual(Set(rtlCodes), Set(["ar", "fa"]))

        XCTAssertTrue(TranscriptDirectionHelper.isRTL(languageCode: "ar"))
        XCTAssertTrue(TranscriptDirectionHelper.isRTL(languageCode: "fa-IR"))
        XCTAssertTrue(TranscriptDirectionHelper.isRTL(languageCode: "en", textSample: "مرحبا"))
        XCTAssertFalse(TranscriptDirectionHelper.isRTL(languageCode: "fr", textSample: "Bonjour"))
    }

    @MainActor
    func testLocalizationFallbackAndSwitching() {
        let i18n = LocalizationManager(locale: "fr")
        XCTAssertEqual(i18n.string("mode.edit"), "Édition")
        XCTAssertEqual(i18n.layoutDirection, .leftToRight)

        i18n.currentLocale = "ar"
        XCTAssertTrue(i18n.isRTL)
        XCTAssertEqual(i18n.layoutDirection, .rightToLeft)
        XCTAssertEqual(i18n.string("mode.edit"), "تحرير")

        i18n.currentLocale = "cs"
        XCTAssertEqual(i18n.string("mode.edit"), "Edit")
    }

    func testCaptureWindowExclusionResolver() {
        let windows = [
            CaptureWindowInfo(windowID: 101, bundleID: "com.getopenscreen.OpenScreen", layer: 3),
            CaptureWindowInfo(windowID: 102, bundleID: "com.getopenscreen.OpenScreen", layer: 3),
            CaptureWindowInfo(windowID: 201, bundleID: "com.apple.notificationcenterui", layer: 20),
            CaptureWindowInfo(windowID: 301, bundleID: "com.apple.finder", layer: -2147483624),
            CaptureWindowInfo(windowID: 302, bundleID: "com.apple.finder", layer: 0),
        ]

        let withoutDesktopHide = CaptureExclusionResolver.excludedWindowIDs(
            ownWindowIDs: [101, 101, 999],
            availableWindows: windows,
            hideDesktopIcons: false
        )
        XCTAssertEqual(withoutDesktopHide, [101, 201])

        let withDesktopHide = CaptureExclusionResolver.excludedWindowIDs(
            ownWindowIDs: [101, 102],
            availableWindows: windows,
            hideDesktopIcons: true
        )
        XCTAssertEqual(withDesktopHide, [101, 102, 201, 301])
    }

    func testHUDClickThroughHitTesting() {
        let barRect = HUDHitTester.defaultInteractiveBarRect(
            panelSize: CGSize(width: 800, height: 90),
            barSize: CGSize(width: 760, height: 60)
        )
        XCTAssertTrue(HUDHitTester.shouldAcceptMouseEvents(windowPoint: CGPoint(x: 400, y: 40), interactiveRects: [barRect]))
        XCTAssertFalse(HUDHitTester.shouldAcceptMouseEvents(windowPoint: CGPoint(x: 5, y: 5), interactiveRects: [barRect]))
    }

    func testNotesTeleprompterStep() {
        var state = NotesTeleprompterState(scrollSpeedPxPerSec: 30, scrollOffset: 0, isAutoScrolling: false)
        state.step(deltaSec: 1.0)
        XCTAssertEqual(state.scrollOffset, 0)

        state.isAutoScrolling = true
        state.step(deltaSec: 0.5)
        XCTAssertEqual(state.scrollOffset, 15, accuracy: 0.001)
    }

    @MainActor
    func testDocumentControllerMutationsSplitTrimUndoRedoAndCaptureSession() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_app_test_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let controller = AppDocumentController(
            document: AppDocumentController.makeSampleDemoDocument(),
            projectsDirectory: tmpDir
        )
        XCTAssertNil(controller.lastError, "Core document sync failed: \(controller.lastError ?? "")")
        XCTAssertEqual(InspectorFacet.allCases.count, 6)
        XCTAssertNotNil(controller.buildSceneJSON(width: 1920, height: 1080, fps: 60))

        // Split clip + trim + move zoom + move annotation + mute toggle
        controller.splitClip(atTimelineSec: 10.0)
        XCTAssertEqual(controller.document.timeline.clips.count, 2)
        controller.undo()
        XCTAssertEqual(controller.document.timeline.clips.count, 1)

        controller.addTrimRange(startSec: 2.0, endSec: 4.0, reason: "Cut pause")
        XCTAssertEqual(controller.document.timeline.trimRanges.count, 1)
        let trimId = controller.document.timeline.trimRanges[0].id
        controller.resizeTrimRange(id: trimId, newStartSec: 2.5, newEndSec: 5.0)
        XCTAssertEqual(controller.document.timeline.trimRanges[0].endSec, 5.0, accuracy: 0.001)
        controller.deleteSelectedElement()
        XCTAssertEqual(controller.document.timeline.trimRanges.count, 0)

        let initialZoomCount = controller.document.zoomRanges.count
        controller.addZoomRegion(at: 8.0, durationSec: 2.5, depth: 3)
        XCTAssertEqual(controller.document.zoomRanges.count, initialZoomCount + 1)
        let addedZoomId = controller.document.zoomRanges.last!.id
        controller.moveZoomRegion(id: addedZoomId, newStartMs: 11_000)
        XCTAssertEqual(controller.document.zoomRanges.last?.startMs ?? 0, 11_000, accuracy: 0.1)

        controller.undo()
        controller.redo()
        XCTAssertEqual(controller.document.zoomRanges.count, initialZoomCount + 1)

        // Mute recording range + playback mute sync with openscreen-core audio mix
        controller.toggleMuteRecordingRange(startSec: 0.0, endSec: 2.0)
        XCTAssertEqual(controller.document.timeline.muteRanges.count, 1)
        controller.undo()
        XCTAssertEqual(controller.document.timeline.muteRanges.count, 0)
        controller.redo()
        XCTAssertEqual(controller.document.timeline.muteRanges.count, 1)

        controller.muteRecording = true
        controller.refreshAudioMix()
        XCTAssertEqual(controller.latestAudioPlan?.primaryMuted, true)
        controller.muteRecording = false
        controller.refreshAudioMix()

        let plan = controller.buildExportPlan(
            format: .mp4,
            quality: .high,
            width: 1920,
            height: 1080,
            fps: 60.0,
            outputPath: tmpDir.appendingPathComponent("plan.mp4").path
        )
        XCTAssertNotNil(plan)
        XCTAssertGreaterThan(plan?.totalFrames ?? 0, 0)

        // Capture session -> real persisted .openscreen project + cursor telemetry
        let session = CapturedSessionResult(
            videoURL: tmpDir.appendingPathComponent("capture.mp4"),
            cursorURL: nil,
            webcamURL: nil,
            durationSec: 12.0,
            width: 1920,
            height: 1080,
            cursorSamples: [
                RecordedCursorSample(timeSec: 0.0, nx: 0.2, ny: 0.3, clicked: false),
                RecordedCursorSample(timeSec: 1.0, nx: 0.7, ny: 0.8, clicked: true),
            ],
            sourceTitle: "Display 1"
        )
        controller.loadCapturedSession(session)
        XCTAssertEqual(controller.mode, .edit)
        XCTAssertEqual(controller.document.timeline.clips.count, 1)
        XCTAssertFalse(controller.projects.isEmpty)
        let cursor = controller.cursorSample(at: 1.0)
        XCTAssertEqual(cursor.x, 0.7, accuracy: 0.01)
        XCTAssertEqual(cursor.clickPulse, 1.0, accuracy: 0.01)

        let sceneParams = MetalSceneParamsBuilder.build(from: controller)
        XCTAssertGreaterThanOrEqual(sceneParams.cursorNorm.x, 0.0)
    }

    @MainActor
    func testSafeStorageMigrationAndSettingsViewModel() throws {
        let store = InMemorySecretStore()
        let vm = SettingsViewModel(secretStore: store)
        XCTAssertFalse(vm.providers.isEmpty)

        vm.selectedProviderId = "openai"
        vm.apiKeyInput = "sk-test-openai-9999"
        vm.saveSelectedProviderKey()
        XCTAssertTrue(vm.isProviderConfigured("openai"))

        vm.prefs.preferredTTSProvider = .elevenLabs
        vm.ttsApiKeyInput = "el-secret-123456"
        vm.saveTTSKey()
        XCTAssertEqual(try store.getSecret(account: OpenScreenSecretAccounts.ttsElevenLabs), "el-secret-123456")

        vm.heygenApiKeyInput = "hg-secret-789012"
        vm.saveHeyGenKey()
        XCTAssertEqual(try store.getSecret(account: OpenScreenSecretAccounts.heygenApiKey), "hg-secret-789012")

        let handoff = """
        {
          "version": 1,
          "sourcePlatform": "darwin",
          "llmCredentials": {
            "anthropic": { "kind": "api-key", "apiKey": "sk-ant-migrated-4455" }
          },
          "mcpToken": "mcp-bearer-token-abc"
        }
        """
        vm.runMigrationDryRun(handoffJSON: handoff)
        XCTAssertEqual(vm.migrationReport?.status, .migrated)
        XCTAssertNil(try store.getSecret(account: OpenScreenSecretAccounts.llmProvider("anthropic")))

        vm.runMigrationCommit(handoffJSON: handoff)
        XCTAssertEqual(
            try store.getSecret(account: OpenScreenSecretAccounts.llmProvider("anthropic")),
            "sk-ant-migrated-4455"
        )
        XCTAssertEqual(
            try store.getSecret(account: OpenScreenSecretAccounts.mcpBearerToken),
            "mcp-bearer-token-abc"
        )
    }

    @MainActor
    func testSSEStreamParserAndAgentToolExecutor() async {
        // OpenAI SSE incremental streaming + tool_calls accumulation
        let openAIParser = SSEStreamParser(protocolKind: .openAi)
        let e1 = openAIParser.feedLine(#"data: {"choices":[{"delta":{"content":"Hello "}}]}"#)
        XCTAssertEqual(e1, [.textDelta("Hello ")])

        let _ = openAIParser.feedLine(#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"addZoom","arguments":"{\"startSec\":1,"}}]}}]}"#)
        let e2 = openAIParser.feedLine(#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"endSec\":4,\"depth\":3}"}}]},"finish_reason":"tool_calls"}]}"#)
        XCTAssertEqual(
            e2,
            [.toolCallReady(ParsedToolCall(id: "call_1", name: "addZoom", argumentsJSON: "{\"startSec\":1,\"endSec\":4,\"depth\":3}"))]
        )

        // Anthropic SSE streaming
        let anthropicParser = SSEStreamParser(protocolKind: .anthropic)
        XCTAssertEqual(
            anthropicParser.feedLine(#"data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}"#),
            [.textDelta("Hi")]
        )
        XCTAssertEqual(anthropicParser.feedLine(#"data: {"type":"message_stop"}"#), [.done])

        // Tool executor mutates AppDocumentController
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let beforeZooms = controller.document.zoomRanges.count
        if case let .toolCallReady(tc) = e2.first {
            let summary = AgentToolExecutor.execute(tc, on: controller)
            XCTAssertTrue(summary.contains("Added zoom"))
            XCTAssertEqual(controller.document.zoomRanges.count, beforeZooms + 1)
        } else {
            XCTFail("Expected toolCallReady")
        }

        // ChatViewModel offline execution + rewind (isolated config dir so tests never pollute user data)
        let tmpChatDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_chat_test_\(UUID().uuidString)", isDirectory: true)
        try? FileManager.default.createDirectory(at: tmpChatDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpChatDir) }

        let store = InMemorySecretStore()
        let isolatedServices = AppServicesStore(configDir: tmpChatDir, secretStore: store)
        let chat = ChatAgentViewModel(secretStore: store, services: isolatedServices)
        chat.draftPrompt = "Add a zoom here"
        await chat.sendPrompt(controller: controller)
        XCTAssertEqual(controller.document.zoomRanges.count, beforeZooms + 2)
        XCTAssertEqual(chat.messages.count, 3)

        chat.rewind(toMessageId: chat.messages[1].id)
        XCTAssertEqual(chat.messages.count, 2)
    }

    func testWhisperSTTLoopbackClient() async throws {
        let readyExp = expectation(description: "NWListener ready")
        let listener = try NWListener(using: .tcp, on: .any)
        var boundPort: UInt16 = 0
        listener.stateUpdateHandler = { state in
            if case .ready = state, let port = listener.port?.rawValue {
                boundPort = port
                readyExp.fulfill()
            }
        }
        listener.newConnectionHandler = { conn in
            conn.start(queue: .global())
            conn.receive(minimumIncompleteLength: 1, maximumLength: 65536) { data, _, _, _ in
                let payload = #"{"text":"Bonjour OpenScreen","language":"fr","segments":[{"id":0,"start":0.0,"end":1.5,"text":"Bonjour OpenScreen","words":[{"word":"Bonjour","start":0.0,"end":0.7,"probability":0.99},{"word":"OpenScreen","start":0.8,"end":1.5,"probability":0.98}]}]}"#
                let http = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: \(payload.utf8.count)\r\nConnection: close\r\n\r\n\(payload)"
                conn.send(content: Data(http.utf8), completion: .contentProcessed { _ in
                    conn.cancel()
                })
            }
        }
        listener.start(queue: .global())
        await fulfillment(of: [readyExp], timeout: 5.0)
        defer { listener.cancel() }

        let client = WhisperSTTLoopbackClient(host: "127.0.0.1", port: boundPort)
        let response = try await client.infer(audioData: Data("RIFFdemo".utf8), filename: "clip.wav", language: "fr", glossaryPrompt: "OpenScreen")
        XCTAssertEqual(response.language, "fr")

        let transcript = WhisperSTTLoopbackClient.toTranscriptModel(response: response, assetId: "a_1", fallbackLanguage: "fr")
        XCTAssertEqual(transcript.words.map(\.text), ["Bonjour", "OpenScreen"])
        XCTAssertEqual(transcript.segments.count, 1)
    }

    @MainActor
    func testNativeExportCoordinatorGIF() async throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_export_test_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let gifURL = tmpDir.appendingPathComponent("out.gif")
        let coordinator = NativeExportCoordinator()
        try await coordinator.exportGIF(sourcePath: nil, destinationURL: gifURL, fps: 15, loop: true)
        let gifData = try Data(contentsOf: gifURL)
        XCTAssertGreaterThan(gifData.count, 100)
        XCTAssertTrue(
            gifData.starts(with: Data("GIF89a".utf8)) || gifData.starts(with: Data("GIF87a".utf8)),
            "Expected valid GIF header"
        )
    }

    @MainActor
    func testMetalZeroCopyHostViewContract() {
        let host = MetalZeroCopyHostView(frame: NSRect(x: 0, y: 0, width: 960, height: 540))
        XCTAssertTrue(host.wantsLayer)
        XCTAssertTrue(host.metalLayer.framebufferOnly)
        XCTAssertEqual(host.metalLayer.pixelFormat, .bgra8Unorm)
        XCTAssertFalse(host.metalLayer.presentsWithTransaction)
        let desc = host.syncDrawableSize()
        XCTAssertNotNil(desc)
        XCTAssertNotNil(host.lastViewportRect)
        if host.device != nil {
            XCTAssertNotNil(host.pipelines)
        }
    }

    @MainActor
    func testNoDemoFallbackAndT001AppendSessionAndAutoZoom() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_m1_t001_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        // Default startup in empty workspace MUST NOT inject hardcoded demo data
        let controller = AppDocumentController(projectsDirectory: tmpDir)
        XCTAssertTrue(controller.document.assets.isEmpty)
        XCTAssertTrue(controller.document.timeline.clips.isEmpty)

        // First captured session with click cluster for auto-zoom
        let cursorURL = tmpDir.appendingPathComponent("take1.mp4.cursor.json")
        let cursorPayload = #"{"version":2,"provider":"native","samples":[{"timeMs":4200,"cx":0.4,"cy":0.5,"visible":true,"interactionType":"click"},{"timeMs":4300,"cx":0.4,"cy":0.5,"visible":true,"interactionType":"mouseup"}]}"#
        try cursorPayload.write(to: cursorURL, atomically: true, encoding: .utf8)

        let take1 = CapturedSessionResult(
            videoURL: tmpDir.appendingPathComponent("take1.mp4"),
            cursorURL: cursorURL,
            durationSec: 10.0,
            width: 1920,
            height: 1080,
            fps: 60.0,
            sourceTitle: "Display 1",
            appendToCurrentProject: false
        )
        controller.loadCapturedSession(take1, autoZoom: true)
        XCTAssertEqual(controller.document.timeline.clips.count, 1)
        XCTAssertFalse(controller.document.zoomRanges.isEmpty, "Auto-zoom should generate zoom region from click cluster")

        // T-001: Add to current project appends a second clip sequentially
        let take2 = CapturedSessionResult(
            videoURL: tmpDir.appendingPathComponent("take2.mp4"),
            cursorURL: nil,
            durationSec: 5.0,
            width: 1920,
            height: 1080,
            fps: 60.0,
            sourceTitle: "Display 1 Take 2",
            appendToCurrentProject: true
        )
        controller.appendCapturedSession(take2, autoZoom: false)
        XCTAssertEqual(controller.document.timeline.clips.count, 2)
        XCTAssertEqual(controller.document.timeline.clips[1].timelineStartSec, 10.0, accuracy: 0.01)
        XCTAssertEqual(controller.document.timeline.clips[1].timelineEndSec, 15.0, accuracy: 0.01)
    }

    @MainActor
    func testAppServicesStoreThemePresetsShortcutsMcpChatTranscriptAndDiagnostics() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_m1_services_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let store = AppServicesStore(configDir: tmpDir, secretStore: InMemorySecretStore())
        XCTAssertTrue(store.palette.isDark)
        store.darkMode = false
        XCTAssertFalse(store.palette.isDark)
        store.darkMode = true

        // Style presets CRUD
        let created = store.createStylePreset(name: "Audit Look", appearance: StylePresetAppearanceDTO(paddingPct: 40))
        XCTAssertNotNil(created)
        XCTAssertTrue(store.stylePresets.contains(where: { $0.name == "Audit Look" }))
        if let id = created?.id {
            store.renameStylePreset(id: id, newName: "Audit Look v2")
            XCTAssertTrue(store.stylePresets.contains(where: { $0.name == "Audit Look v2" }))
            store.deleteStylePreset(id: id)
            XCTAssertFalse(store.stylePresets.contains(where: { $0.id == id }))
        }

        // Shortcuts with macOS Cmd keycap
        store.rebindShortcut(action: .addZoom, binding: ShortcutBindingDTO(vk: 0x4A, ctrl: true, shift: false, alt: false))
        XCTAssertEqual(store.shortcuts.binding(for: .addZoom)?.macOSKeycap, "Cmd + J")
        store.resetShortcuts()
        XCTAssertEqual(store.shortcuts.binding(for: .addZoom)?.keyLabel, "Z")

        // Embedded MCP loopback runtime
        store.settings.mcpSettings = McpSettingsDTO(enabled: true, port: 0, allowEdits: false)
        let mcpStatus = store.applyMcpSettings()
        XCTAssertTrue(mcpStatus.running)
        XCTAssertFalse(mcpStatus.token.isEmpty)
        store.stopMcpServer()

        // Diagnostics ZIP via Rust
        let controller = AppDocumentController(projectsDirectory: tmpDir.appendingPathComponent("projects"))
        let zip = try store.buildDiagnosticsZip(for: controller)
        XCTAssertTrue(zip.starts(with: Data([0x50, 0x4B, 0x03, 0x04])))

        // Lucide SVG path parser
        let path = SVGPathParser.parse("M 2 2 L 22 2 L 22 22 Z")
        XCTAssertFalse(path.isEmpty)

        // Load real localized oracle fixture if present on disk
        let fixtureURL = URL(fileURLWithPath: "/Users/m1/openscreen-oracle/fixture/evidence-project.openscreen")
        if FileManager.default.fileExists(atPath: fixtureURL.path) {
            XCTAssertTrue(controller.loadProjectFile(url: fixtureURL))
            XCTAssertEqual(controller.document.project.title, "ISO Audit Fixture")
            XCTAssertEqual(controller.document.timeline.clips.count, 2)
            XCTAssertTrue(controller.hasRecordedCursor)
        }

        // Load v9 transcripts fixture & verify Rust transcript operations
        let v9FixtureURL = URL(fileURLWithPath: "/Users/m1/openscreen-oracle/fixture/evidence-project-with-v9-transcripts.openscreen")
        if FileManager.default.fileExists(atPath: v9FixtureURL.path) {
            XCTAssertTrue(controller.loadProjectFile(url: v9FixtureURL))
            let words = controller.transcriptWordsFromCore()
            XCTAssertFalse(words.isEmpty)
        }
    }

    @MainActor
    func testM2SingleMasterClockAsyncDecodeAndPerfTelemetry() async throws {
        let perfLogURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_m2_unit_perf_\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: perfLogURL) }

        let perf = OpenScreenPerfTelemetry.withLogPath(perfLogURL)
        let controller = AppDocumentController(
            document: AppDocumentController.makeSampleDemoDocument(),
            perfTelemetry: perf
        )

        let fixtureURL = URL(fileURLWithPath: "/Users/m1/openscreen-oracle/fixture/evidence-project.openscreen")
        let hasRealFixture = FileManager.default.fileExists(atPath: fixtureURL.path)
        if hasRealFixture {
            XCTAssertTrue(controller.loadProjectFile(url: fixtureURL))
        }

        let decoder = ZeroCopyPreviewPlayer(perfTelemetry: perf)
        if let videoPath = controller.document.assets.first(where: { $0.kind == .video })?.originalPath {
            decoder.loadIfNeeded(path: videoPath)
            if hasRealFixture {
                let firstFrame = decoder.decodeSynchronouslyForBenchmark(atSourceSec: 0.5, keyframeFast: false)
                XCTAssertNotNil(firstFrame, "VideoToolbox decode should produce Metal-compatible CVPixelBuffer")
            }
        }

        // Verify 1.00x single master clock (never 2x double-advance) over 1.0s
        controller.seek(to: 0.0)
        controller.togglePlay()
        let wallStart = CACurrentMediaTime()
        for _ in 0..<60 {
            let f0 = CACurrentMediaTime()
            controller.syncFromMasterClock()
            let srcSec = controller.resolveNativePosition(rawSec: controller.timelineSec)?.sourceSec ?? controller.timelineSec
            _ = decoder.copyPixelBuffer(atSourceSec: srcSec, playing: true, scrubbing: false)
            let frameMs = (CACurrentMediaTime() - f0) * 1000.0
            perf.recordUIFrame(frameMs: frameMs, playing: true, scrubbing: false, timelineSec: controller.timelineSec)
            try await Task.sleep(nanoseconds: 16_000_000)
        }
        let wallElapsed = CACurrentMediaTime() - wallStart
        let measuredTimeline = controller.timelineSec
        controller.stopPlayback()

        let rate = measuredTimeline / max(0.1, wallElapsed)
        XCTAssertGreaterThanOrEqual(rate, 0.90, "Master playback rate too slow: \(rate)")
        XCTAssertLessThanOrEqual(rate, 1.10, "Master playback rate drifted (possible 2x bug): \(rate)")

        // Verify non-blocking coalesced scrub + zero a11y syncs during scrub + EOF frame hold
        controller.isScrubbing = true
        let dur = max(1.0, controller.totalDurationSec)
        for i in 0..<80 {
            let s0 = CACurrentMediaTime()
            let target = (Double(i) / 80.0) * dur
            controller.seek(to: target)
            _ = decoder.copyPixelBuffer(atSourceSec: target, playing: false, scrubbing: true)
            let scrubMs = (CACurrentMediaTime() - s0) * 1000.0
            perf.recordUIFrame(frameMs: scrubMs, playing: false, scrubbing: true, timelineSec: controller.timelineSec, mouseToPresentMs: scrubMs)
        }
        controller.isScrubbing = false

        if hasRealFixture {
            // EOF frame hold check: requesting past EOF must still return valid held pixel buffer
            let eofFrame = decoder.copyPixelBuffer(atSourceSec: dur + 1.0, playing: false, scrubbing: false)
            XCTAssertNotNil(eofFrame, "EOF frame hold must retain last valid frame")
        }

        perf.flush()
        let report = try perf.report()
        XCTAssertEqual(report.a11ySyncsDuringScrub, 0, "a11y_syncs_during_scrub must be strictly 0")
        XCTAssertLessThan(report.uiFrameMs.p95Ms, 16.6, "UI frame p95 exceeded 16.6ms: \(report.uiFrameMs.p95Ms)")
        XCTAssertLessThan(report.scrubUiFrameMs.p95Ms, 16.6, "Scrub UI frame p95 exceeded 16.6ms: \(report.scrubUiFrameMs.p95Ms)")
        if let measured = report.playbackRateMeasured {
            XCTAssertGreaterThanOrEqual(measured, 0.95)
            XCTAssertLessThanOrEqual(measured, 1.05)
        }
    }
}

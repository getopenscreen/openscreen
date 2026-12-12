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

        // ChatViewModel offline execution + rewind
        let store = InMemorySecretStore()
        let chat = ChatAgentViewModel(secretStore: store)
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
}

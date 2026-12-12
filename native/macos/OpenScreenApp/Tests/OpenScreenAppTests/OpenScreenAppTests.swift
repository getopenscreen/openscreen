import AppKit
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
        // Fallback key check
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
    func testDocumentControllerMutationsUndoRedoAndCoreBridge() throws {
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

        let initialZoomCount = controller.document.zoomRanges.count
        controller.addZoomRegion(at: 8.0, durationSec: 2.5, depth: 3)
        XCTAssertEqual(controller.document.zoomRanges.count, initialZoomCount + 1)
        XCTAssertTrue(controller.canUndo)

        controller.undo()
        XCTAssertEqual(controller.document.zoomRanges.count, initialZoomCount)
        XCTAssertTrue(controller.canRedo)

        controller.redo()
        XCTAssertEqual(controller.document.zoomRanges.count, initialZoomCount + 1)

        // Word edit + trim toggle
        controller.updateWordText(wordId: "w_1", newText: "Hello")
        XCTAssertEqual(controller.document.transcript?.words.first?.text, "Hello")

        controller.toggleTrimForWord(wordId: "w_1")
        XCTAssertEqual(controller.document.timeline.trimRanges.count, 1)
        controller.toggleTrimForWord(wordId: "w_1")
        XCTAssertEqual(controller.document.timeline.trimRanges.count, 0)

        // Audio track & C-ABI mix evaluation
        controller.addAudioTrack(kind: .voiceover, label: "Narration", path: "/tmp/narr.wav", durationSec: 5.0)
        controller.seek(to: 1.0)
        XCTAssertEqual(controller.latestAudioPlan?.tracks.count, 1)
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
    func testChatAgentActionsAndAudioEngineSync() async {
        let store = InMemorySecretStore()
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let chat = ChatAgentViewModel(secretStore: store)
        let beforeZooms = controller.document.zoomRanges.count

        chat.draftPrompt = "Add a zoom here"
        await chat.sendPrompt(controller: controller)
        XCTAssertEqual(controller.document.zoomRanges.count, beforeZooms + 1)
        XCTAssertEqual(chat.messages.count, 3)

        let firstUserId = chat.messages[1].id
        chat.rewind(toMessageId: firstUserId)
        XCTAssertEqual(chat.messages.count, 2)

        // Audio mixer sync
        let audioEngine = LiveAudioEngine()
        if let plan = controller.latestAudioPlan {
            audioEngine.applyMixerPlan(plan)
            XCTAssertEqual(audioEngine.primaryMutedApplied, plan.primaryMuted)
        }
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
    }
}

import AppKit
import Foundation
@testable import OpenScreenAppKit
import OpenScreenCoreBridge
import XCTest

@MainActor
final class Wave3ParityTests: XCTestCase {
    // MARK: - P0-1: Camera Layout Presets (`Dual Frame`, `Vertical Stack`, `Camera Only`, `PiP`, `No Webcam`)

    func testCameraLayoutPresetsGeometryAndMetalParams() {
        let stageSize = CGSize(width: 1280, height: 720)
        let controller = AppDocumentController()
        var demo = AppDocumentController.makeSampleDemoDocument()
        if !demo.assets.isEmpty && demo.assets[0].cameraTrack == nil {
            demo.assets[0].cameraTrack = AxcutCameraTrackModel(
                sourcePath: "/tmp/demo-cam.mp4",
                startMs: 0,
                offsetMs: 0,
                visible: true,
                width: 1280,
                height: 720
            )
        }
        controller.document = demo
        controller.syncCoreDocumentFromModel()

        // 1. Dual Frame: screen on left, camera visibly side-by-side on right (non-zero, non-overlapping)
        controller.composition.layoutPreset = .dualFrame
        let dualLayout = PreviewStageLayout(size: stageSize, composition: controller.composition, hasCamera: true)
        XCTAssertTrue(dualLayout.screenVisible)
        XCTAssertTrue(dualLayout.cameraVisible)
        XCTAssertGreaterThan(dualLayout.screen.width, 100)
        XCTAssertGreaterThan(dualLayout.camera.width, 100)
        XCTAssertGreaterThan(dualLayout.camera.height, 100)
        XCTAssertLessThanOrEqual(dualLayout.screenOrigin.x + dualLayout.screen.width, dualLayout.camera.minX + 1.0)
        XCTAssertGreaterThan(dualLayout.normalizedCamera.z, 0.15)
        XCTAssertGreaterThan(dualLayout.normalizedCamera.w, 0.25)

        // 2. Vertical Stack: screen on top, camera visibly below (non-zero, non-overlapping)
        controller.composition.layoutPreset = .verticalStack
        let stackLayout = PreviewStageLayout(size: stageSize, composition: controller.composition, hasCamera: true)
        XCTAssertTrue(stackLayout.screenVisible)
        XCTAssertTrue(stackLayout.cameraVisible)
        XCTAssertGreaterThan(stackLayout.screen.height, 100)
        XCTAssertGreaterThan(stackLayout.camera.height, 80)
        XCTAssertLessThanOrEqual(stackLayout.screenOrigin.y + stackLayout.screen.height, stackLayout.camera.minY + 1.0)
        XCTAssertGreaterThan(stackLayout.normalizedCamera.z, 0.35)
        XCTAssertGreaterThan(stackLayout.normalizedCamera.w, 0.15)

        // 3. Camera Only: screen hidden, camera fills full canvas (NOT stuck in corner PiP!)
        controller.composition.layoutPreset = .cameraOnly
        let camOnlyLayout = PreviewStageLayout(size: stageSize, composition: controller.composition, hasCamera: true)
        XCTAssertFalse(camOnlyLayout.screenVisible)
        XCTAssertTrue(camOnlyLayout.cameraVisible)
        XCTAssertEqual(camOnlyLayout.camera.width, camOnlyLayout.canvas.width, accuracy: 1.0)
        XCTAssertEqual(camOnlyLayout.camera.height, camOnlyLayout.canvas.height, accuracy: 1.0)
        // `normalizedCamera` is screen-viewport-relative, so multiplying by viewport/canvas ratio yields full canvas (1.0 x 1.0).
        let vpNormW = Float(camOnlyLayout.screen.width / camOnlyLayout.canvas.width)
        let vpNormH = Float(camOnlyLayout.screen.height / camOnlyLayout.canvas.height)
        XCTAssertEqual(Double(camOnlyLayout.normalizedCamera.z * vpNormW), 1.0, accuracy: 0.02)
        XCTAssertEqual(Double(camOnlyLayout.normalizedCamera.w * vpNormH), 1.0, accuracy: 0.02)

        // 4. Picture In Picture: screen visible + square corner camera bubble
        controller.composition.layoutPreset = .pictureInPicture
        controller.composition.webcamShape = .square
        controller.composition.webcamRoundness = 1.0
        let pipLayout = PreviewStageLayout(size: stageSize, composition: controller.composition, hasCamera: true)
        XCTAssertTrue(pipLayout.screenVisible)
        XCTAssertTrue(pipLayout.cameraVisible)
        XCTAssertEqual(pipLayout.camera.width, pipLayout.camera.height, accuracy: 0.5)

        // 5. No Webcam: screen visible, camera hidden
        controller.composition.layoutPreset = .noWebcam
        let noCamLayout = PreviewStageLayout(size: stageSize, composition: controller.composition, hasCamera: true)
        XCTAssertTrue(noCamLayout.screenVisible)
        XCTAssertFalse(noCamLayout.cameraVisible)
    }

    // MARK: - P1-2: Native macOS Application Menu Bar (`OpenScreen`, `File`, `Edit`, `Window`)

    func testNativeMainMenuBarContainsStandardShortcutsInEnAndFr() {
        let en = LocalizationManager(locale: "en")
        let builtEn = AppMainMenuController.buildMainMenu(i18n: en, target: AppMainMenuController.shared)
        XCTAssertEqual(builtEn.mainMenu.items.count, 4)
        XCTAssertEqual(builtEn.fileMenu.title, "File")
        XCTAssertEqual(builtEn.editMenu.title, "Edit")
        XCTAssertEqual(builtEn.windowMenu.title, "Window")

        let editKeyEquivs = Set(builtEn.editMenu.items.map { $0.keyEquivalent.lowercased() }.filter { !$0.isEmpty })
        XCTAssertTrue(editKeyEquivs.contains("z"))
        XCTAssertTrue(editKeyEquivs.contains("x"))
        XCTAssertTrue(editKeyEquivs.contains("c"))
        XCTAssertTrue(editKeyEquivs.contains("v"))
        XCTAssertTrue(editKeyEquivs.contains("a"))

        let fileKeyEquivs = Set(builtEn.fileMenu.items.map { $0.keyEquivalent.lowercased() }.filter { !$0.isEmpty })
        XCTAssertTrue(fileKeyEquivs.contains("n"))
        XCTAssertTrue(fileKeyEquivs.contains("o"))
        XCTAssertTrue(fileKeyEquivs.contains("s"))
        XCTAssertTrue(fileKeyEquivs.contains("e"))

        let fr = LocalizationManager(locale: "fr")
        let builtFr = AppMainMenuController.buildMainMenu(i18n: fr, target: AppMainMenuController.shared)
        XCTAssertEqual(builtFr.fileMenu.title, "Fichier")
        XCTAssertEqual(builtFr.editMenu.title, "Édition")
        XCTAssertEqual(builtFr.windowMenu.title, "Fenêtre")
    }

    // MARK: - P1-3 & P1-13: Escape Dismissal & Single-Key Timeline Hotkey Router

    func testEscapeDismissalAndSingleKeyHotkeyRouter() {
        // Shortcut capture takes priority over Esc closing Shortcuts modal
        XCTAssertEqual(
            EditorKeyboardRouter.routeEscape(isCapturingShortcut: true, activeModal: .shortcuts, openMenu: .none, hasSelection: false),
            .passThrough
        )
        // Active modal dismisses first
        XCTAssertEqual(
            EditorKeyboardRouter.routeEscape(isCapturingShortcut: false, activeModal: .export, openMenu: .wordmark, hasSelection: true),
            .closeModal
        )
        // Open popover menu dismisses next
        XCTAssertEqual(
            EditorKeyboardRouter.routeEscape(isCapturingShortcut: false, activeModal: .none, openMenu: .presets, hasSelection: true),
            .closeMenu
        )
        // Selection clears if no modal/menu open
        XCTAssertEqual(
            EditorKeyboardRouter.routeEscape(isCapturingShortcut: false, activeModal: .none, openMenu: .none, hasSelection: true),
            .clearSelection
        )

        // Single-key hotkeys work when focus is NOT in a text control
        XCTAssertEqual(
            EditorKeyboardRouter.routeSingleKeyHotkey(
                character: "z", keyCode: 6, isTextResponderFocused: false,
                mode: .edit, activeModal: .none, openMenu: .none
            ),
            .addZoom
        )
        XCTAssertEqual(
            EditorKeyboardRouter.routeSingleKeyHotkey(
                character: "s", keyCode: 1, isTextResponderFocused: false,
                mode: .edit, activeModal: .none, openMenu: .none
            ),
            .addSpeed
        )
        XCTAssertEqual(
            EditorKeyboardRouter.routeSingleKeyHotkey(
                character: "t", keyCode: 17, isTextResponderFocused: false,
                mode: .edit, activeModal: .none, openMenu: .none
            ),
            .addTrim
        )
        XCTAssertEqual(
            EditorKeyboardRouter.routeSingleKeyHotkey(
                character: "a", keyCode: 0, isTextResponderFocused: false,
                mode: .edit, activeModal: .none, openMenu: .none
            ),
            .addAnnotation
        )
        XCTAssertEqual(
            EditorKeyboardRouter.routeSingleKeyHotkey(
                character: "v", keyCode: 9, isTextResponderFocused: false,
                mode: .edit, activeModal: .none, openMenu: .none
            ),
            .recordVoice
        )
        XCTAssertNil(
            EditorKeyboardRouter.routeSingleKeyHotkey(
                character: "l", keyCode: 37, isTextResponderFocused: false,
                mode: .edit, activeModal: .none, openMenu: .none
            )
        )
        // A saved shortcut replaces the default one, modifiers included
        let saved = ShortcutMapDTO(bindings: [
            "addTrim": ShortcutBindingDTO(vk: 0x4B), "addZoom": ShortcutBindingDTO(vk: 0x5A, shift: true),
        ])
        let route = { (character: String, modifiers: NSEvent.ModifierFlags) in
            EditorKeyboardRouter.routeSingleKeyHotkey(
                character: character, keyCode: 40, modifiers: modifiers, shortcuts: saved,
                isTextResponderFocused: false, mode: .edit, activeModal: .none, openMenu: .none
            )
        }
        XCTAssertEqual(route("k", []), .addTrim)
        XCTAssertNil(route("t", []))
        XCTAssertNil(route("z", []))
        XCTAssertEqual(route("Z", .shift), .addZoom)
        XCTAssertEqual(route("s", []), .addSpeed)
        XCTAssertEqual(route("c", []), .changeLayout)
        XCTAssertEqual(route("m", []), .importAudio)
        XCTAssertEqual(route("d", .command), .duplicate)
        // Blocked when text responder is focused or modifiers are pressed
        XCTAssertNil(
            EditorKeyboardRouter.routeSingleKeyHotkey(
                character: "z", keyCode: 6, isTextResponderFocused: true,
                mode: .edit, activeModal: .none, openMenu: .none
            )
        )
        XCTAssertNil(
            EditorKeyboardRouter.routeSingleKeyHotkey(
                character: "z", keyCode: 6, modifiers: [.command], isTextResponderFocused: false,
                mode: .edit, activeModal: .none, openMenu: .none
            )
        )
    }

    // MARK: - P1-4: Composition Sliders Push Undo History

    func testCompositionSlidersPushUndoHistoryAndRevert() {
        let controller = AppDocumentController()
        let originalPadding = controller.composition.padding
        let originalRadius = controller.composition.cornerRadius
        let originalBlur = controller.composition.backgroundBlur
        let originalMotionBlur = controller.composition.motionBlur

        // Drag Padding
        controller.beginCompositionDragUndo()
        controller.composition.padding = 88
        controller.commitCompositionDragUndo()
        XCTAssertTrue(controller.canUndo)
        XCTAssertEqual(controller.composition.padding, 88, accuracy: 0.1)

        // Drag Roundness
        controller.beginCompositionDragUndo()
        controller.composition.cornerRadius = 56
        controller.commitCompositionDragUndo()

        // Drag Blur background
        controller.beginCompositionDragUndo()
        controller.composition.backgroundBlur = 0.75
        controller.commitCompositionDragUndo()

        // Drag Motion blur
        controller.beginCompositionDragUndo()
        controller.composition.motionBlur = 0.65
        controller.commitCompositionDragUndo()

        controller.undo()
        XCTAssertEqual(controller.composition.motionBlur, originalMotionBlur, accuracy: 0.01)
        controller.undo()
        XCTAssertEqual(controller.composition.backgroundBlur, originalBlur, accuracy: 0.01)
        controller.undo()
        XCTAssertEqual(controller.composition.cornerRadius, originalRadius, accuracy: 0.1)
        controller.undo()
        XCTAssertEqual(controller.composition.padding, originalPadding, accuracy: 0.1)
    }

    // MARK: - P1-5 & P2-25: Empty Project State & Cursor Isolation Across Clips

    func testEmptyProjectDisablesExportAndClearsCursorAndIsolatesClip2Cursor() {
        let controller = AppDocumentController()
        controller.createProject(title: "Fresh Empty")
        XCTAssertTrue(controller.isEmptyProject)
        XCTAssertTrue(controller.cursorSamples.isEmpty)
        XCTAssertFalse(controller.cursorSample(at: 0.0).visible)

        // Build a 2-clip document where Clip 1 has a cursor sample and Clip 2 has NO cursor sidecar
        let asset1 = AxcutAssetModel(id: "asset_1", kind: .video, label: "clip1.mp4", originalPath: "/tmp/nonexistent-clip1.mp4", durationSec: 5.0)
        let asset2 = AxcutAssetModel(id: "asset_2", kind: .video, label: "clip2.mp4", originalPath: "/tmp/nonexistent-clip2.mp4", durationSec: 5.0)
        let clip1 = AxcutClipModel(id: "clip_1", assetId: "asset_1", sourceStartSec: 0, sourceEndSec: 5, timelineStartSec: 0, timelineEndSec: 5, wordRefs: [], origin: .user, reason: "clip1")
        let clip2 = AxcutClipModel(id: "clip_2", assetId: "asset_2", sourceStartSec: 0, sourceEndSec: 5, timelineStartSec: 5, timelineEndSec: 10, wordRefs: [], origin: .user, reason: "clip2")
        controller.document.assets = [asset1, asset2]
        controller.document.timeline.clips = [clip1, clip2]
        XCTAssertFalse(controller.isEmptyProject)

        // Write a real temporary sidecar next to a temp video file for asset_1 only
        let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent("os3-wave3-cursor-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let clip1File = tmpDir.appendingPathComponent("clip1.mp4")
        let clip1Sidecar = tmpDir.appendingPathComponent("clip1.mp4.cursor.json")
        let clip2File = tmpDir.appendingPathComponent("clip2.mp4")
        try? Data().write(to: clip1File)
        try? Data().write(to: clip2File)
        let sidecar = RecordedCursorTrack(
            width: 1920,
            height: 1080,
            samples: [RecordedCursorSample(timeSec: 1.0, nx: 0.5, ny: 0.5, clicked: false, visible: true, cursorType: "arrow")]
        )
        let encodedSidecar = try? JSONEncoder().encode(sidecar)
        try? encodedSidecar?.write(to: clip1Sidecar)

        controller.document.assets[0].originalPath = clip1File.path
        controller.document.assets[1].originalPath = clip2File.path
        controller.loadCursorSidecarForCurrentAssets()

        XCTAssertTrue(controller.cursorSample(at: 1.0).visible, "Clip 1 should render its cursor sample")
        XCTAssertFalse(controller.cursorSample(at: 7.0).visible, "Clip 2 has no cursor sidecar and must NOT leak Clip 1's frozen cursor")

        // New project resets back to empty with zero visible cursor
        controller.createProject(title: "Reset Empty")
        XCTAssertTrue(controller.isEmptyProject)
        XCTAssertFalse(controller.cursorSample(at: 1.0).visible)
    }

    // MARK: - P1-6: HUD Orientation Geometry, Camera Quality Spec, CoreAudio Filter & Tray Menu

    func testHudOrientationGeometryCameraQualityCoreAudioFilterAndTrayMenu() {
        let visible = CGRect(x: 0, y: 25, width: 1440, height: 875)
        let horiz = HUDPanelGeometry.initialFrame(isVertical: false, visibleFrame: visible)
        let vert = HUDPanelGeometry.transitionedFrame(from: horiz, toVertical: true, visibleFrame: visible)
        XCTAssertNotEqual(horiz.width, vert.width)
        XCTAssertTrue(visible.contains(horiz))
        XCTAssertTrue(visible.contains(vert))

        XCTAssertEqual(CameraQualityPreset.allCases.map(\.rawValue), ["1080p", "1440p", "4K"])
        let cam = WebcamCaptureManager()
        XCTAssertEqual(cam.qualityPreset, .p2160)

        let rawDevices = [
            CaptureDeviceDescriptor(id: "BuiltInMic", name: "MacBook Pro Microphone", isDefault: true),
            CaptureDeviceDescriptor(id: "CADefaultDeviceAggregate-87001-0", name: "CADefaultDeviceAggregate-87001-0", isDefault: false),
        ]
        let filtered = WebcamCaptureManager.filterUserAudioDevices(rawDevices)
        XCTAssertEqual(filtered.count, 1)
        XCTAssertEqual(filtered.first?.id, "BuiltInMic")

        let tray = MenuBarStatusController.shared.buildContextMenu(isRecording: false, i18n: LocalizationManager(locale: "en"))
        let titles = tray.items.map(\.title)
        XCTAssertTrue(titles.contains("About OpenScreen"))
        XCTAssertTrue(titles.contains("Check for Updates"))
    }

    // MARK: - P1-7: Narration Missing Provider Review (Never Raw French Error in EN)

    func testNarrationMissingProviderReviewIsCleanlyLocalized() {
        let enReview = NarrationModel.makeMissingProviderReview(fr: false)
        XCTAssertFalse(enReview.ready)
        XCTAssertTrue(enReview.setup?.contains("Voice & Lip-Sync") == true)
        XCTAssertFalse((enReview.setup ?? "").contains("Choisis"))
        XCTAssertFalse((enReview.summary ?? "").contains("OpenScreenCore"))

        let frReview = NarrationModel.makeMissingProviderReview(fr: true)
        XCTAssertFalse(frReview.ready)
        XCTAssertTrue(frReview.setup?.contains("Voix & Synchro labiale") == true)
    }

    // MARK: - P1-8: AI Settings V3 4 Tabs & Provider Defaults (No stale `deepseek-v4-pro`)

    func testAiSettingsFourTabsAndNoStaleDeepseekModelOnOpenAI() {
        XCTAssertEqual(SettingsTab.allCases, [.mcp, .chatAI, .transcription, .voiceLipSync])
        guard let openAiSpec = SettingsViewModel.canonicalEightProviders.first(where: { $0.id == "openai" }) else {
            XCTFail("Expected OpenAI provider spec")
            return
        }
        XCTAssertEqual(openAiSpec.defaultModel, "gpt-4o")
        let resolvedStale = SettingsViewModel.displayModel(
            for: openAiSpec,
            activeProvider: "openai",
            activeModel: "deepseek-v4-pro",
            isConfigured: true
        )
        XCTAssertEqual(resolvedStale, "gpt-4o")
        XCTAssertNotEqual(resolvedStale, "deepseek-v4-pro")
    }

    // MARK: - P1-12: ONNX Probe Hides Camera Background When Absent

    func testOnnxProbeReturnsFalseWhenRuntimeAndModelAbsent() {
        let emptyDir = FileManager.default.temporaryDirectory.appendingPathComponent("os3-wave3-empty-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: emptyDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: emptyDir) }
        XCTAssertFalse(OnnxSegmentationProbe.isAvailable(configDir: emptyDir, environment: [:]))
    }

    // MARK: - P1-11 & P2: GIF Size Presets & French Localization Coverage

    func testGifSizePresetsAndFrenchLocalizationKeys() {
        let src: (width: UInt32, height: UInt32) = (1920, 1080)
        XCTAssertEqual(NativeGifSizePreset.small.resolvedDimensions(source: src).width, 640)
        XCTAssertEqual(NativeGifSizePreset.medium.resolvedDimensions(source: src).width, 960)
        XCTAssertEqual(NativeGifSizePreset.large.resolvedDimensions(source: src).width, 1280)
        XCTAssertEqual(NativeGifSizePreset.original.resolvedDimensions(source: src).width, 1920)

        let fr = LocalizationManager(locale: "fr")
        XCTAssertEqual(fr.string("topbar.presets"), "Préréglages")
        XCTAssertEqual(fr.string("export.heading"), "Exporter")
        XCTAssertEqual(fr.string("export.exportMp4"), "Exporter en MP4")
        XCTAssertEqual(fr.string("export.loopGif"), "Lire le GIF en boucle")
        XCTAssertEqual(fr.string("menu.newProject"), "Nouveau projet")
        XCTAssertEqual(fr.string("settings.aiTitle"), "Réglages IA")
        XCTAssertEqual(fr.string("settings.tab.voiceLipSync"), "Voix & Synchro labiale")
        XCTAssertEqual(fr.string("inspector.bringBack"), "Rétablir ce passage")
        XCTAssertEqual(fr.string("inspector.deleteZoom"), "Supprimer le zoom")
        XCTAssertEqual(fr.string("inspector.deleteAnnotation"), "Supprimer l’annotation")
        XCTAssertEqual(fr.string("timeline.pan"), "Défiler")
        XCTAssertEqual(fr.string("empty.recordScreen"), "Enregistrer l’écran")
    }

    func testNativeUpdateCheckerSemverAndPayloadParsing() throws {
        let newerData = Data(#"{"tag_name":"v3.0.0","html_url":"https://github.com/getopenscreen/openscreen/releases/tag/v3.0.0"}"#.utf8)
        let newer = try NativeUpdateChecker.parseReleasePayload(currentVersion: "3.0.0-rc.1", data: newerData)
        XCTAssertTrue(newer.updateAvailable)
        XCTAssertEqual(newer.currentVersion, "3.0.0-rc.1")
        XCTAssertEqual(newer.latestVersion, "3.0.0")
        XCTAssertEqual(newer.releaseURL, "https://github.com/getopenscreen/openscreen/releases/tag/v3.0.0")

        let sameData = Data(#"{"tag_name":"v3.0.0-rc.1"}"#.utf8)
        let same = try NativeUpdateChecker.parseReleasePayload(currentVersion: "3.0.0-rc.1", data: sameData)
        XCTAssertFalse(same.updateAvailable)

        XCTAssertEqual(NativeUpdateChecker.compareSemver("3.0.0-rc.2", "3.0.0-rc.10"), .orderedAscending)
        XCTAssertEqual(NativeUpdateChecker.compareSemver("3.0.0-rc.1", "2.5.0"), .orderedDescending)
    }
}

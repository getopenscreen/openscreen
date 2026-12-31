import AVFoundation
import OpenScreenCoreBridge
import XCTest
@testable import OpenScreenAppKit

/// Nothing the user recorded disappears without their asking, and a take starts only if it fits.
@MainActor
final class RecordingSafetyTests: XCTestCase {
    private var root: URL!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("safety-\(UUID().uuidString)").resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    private struct Refused: Error {}

    /// A closed project titled "Démo" that uses one take, next to the project open in the controller.
    private func makeProject() throws -> (AppDocumentController, AppServicesStore, ProjectSummaryDTO, [String]) {
        let services = AppServicesStore(configDir: root)
        services.settings.recordingsDir = root.appendingPathComponent("recs").path
        services.refreshRecordings()
        let take = services.recordingsDirectory.appendingPathComponent("recording-1.mp4")
        let files = [take.path, take.path + ".cursor.json"]
            + ["-webcam.mp4", "-voice.wav"].map { services.recordingsDirectory.path + "/recording-1" + $0 }
        for file in files { try Data([1, 2, 3]).write(to: URL(fileURLWithPath: file)) }

        let store = try OpenScreenProjectStore(projectsDirectory: services.projectsDir)
        var closed = AppDocumentController.makeSampleDemoDocument()
        closed.project.id = "closed"
        closed.project.title = "Démo"
        closed.assets[0].originalPath = take.path
        try store.save(OpenScreenDocument(json: String(decoding: JSONEncoder().encode(closed), as: UTF8.self)))
        try OpenScreenAppServices.saveChatStore(
            configDir: root, projectId: "closed", store: ChatSessionStoreDTO(activeSessionId: "s", sessions: [])
        )

        var open = AppDocumentController.makeSampleDemoDocument()
        open.project.id = "open"
        let controller = AppDocumentController(document: open, projectsDirectory: services.projectsDir)
        controller.refreshProjects()
        let summary = try XCTUnwrap(controller.projects.first { $0.id == "closed" })
        return (controller, services, summary, files)
    }

    func testDeletingAProjectOffersItsTakesAndTrashesItLast() throws {
        let (controller, services, project, files) = try makeProject()
        let details = try XCTUnwrap(controller.savedProject(project, services: services))
        XCTAssertEqual(Set(details.ownedRecordings), Set(files))
        XCTAssertFalse(details.isCurrentlyOpen)

        // A take that cannot move leaves the project, and its chat, in place.
        controller.moveToTrash = { if $0.path == files[1] { throw Refused() } }
        XCTAssertThrowsError(try controller.deleteProject(
            id: project.id, recordings: details.ownedRecordings, configDir: services.configDir
        ))
        XCTAssertTrue(FileManager.default.fileExists(atPath: project.filePath))
        XCTAssertTrue(FileManager.default.fileExists(atPath: root.appendingPathComponent("closed.chat.json").path))

        var trashed: [String] = []
        controller.moveToTrash = { trashed.append($0.path); try FileManager.default.removeItem(at: $0) }
        try controller.deleteProject(id: project.id, configDir: services.configDir)
        XCTAssertEqual(trashed, [project.filePath])
        XCTAssertFalse(controller.projects.contains { $0.id == project.id })
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("closed.chat.json").path))
        for file in files { XCTAssertTrue(FileManager.default.fileExists(atPath: file), file) }
    }

    func testManagedRecordingsNameTheProjectAndCarryTheirSidecars() throws {
        let (controller, services, _, files) = try makeProject()
        let take = try XCTUnwrap(controller.managedRecordings(services: services).bundles.first)
        XCTAssertEqual(take.usedBy, ["Démo"])
        XCTAssertFalse(take.inOpenProject)
        XCTAssertEqual(Set([take.primaryPath] + take.sidecars), Set(files))

        // The open project protects its takes even before it is saved.
        controller.document.assets[0].originalPath = files[0]
        XCTAssertTrue(try XCTUnwrap(controller.managedRecordings(services: services).bundles.first).inOpenProject)
    }

    func testUnsavedEditsAreAskedAboutBeforeAnotherProjectOpens() throws {
        let (controller, _, _, _) = try makeProject()
        var asked = 0
        func confirm(_ answer: NSApplication.ModalResponse) -> Bool {
            EditorMainWindowController.confirmUnsavedChanges(in: controller, saveTitle: "Save", warning: "") { _ in
                asked += 1
                return answer
            }
        }
        controller.dirty = false
        XCTAssertTrue(confirm(.alertThirdButtonReturn))
        XCTAssertEqual(asked, 0)

        controller.dirty = true
        XCTAssertFalse(confirm(.alertThirdButtonReturn))
        XCTAssertTrue(controller.dirty)
        XCTAssertTrue(confirm(.alertSecondButtonReturn))
        XCTAssertFalse(controller.projects.contains { $0.id == "open" })
        XCTAssertTrue(confirm(.alertFirstButtonReturn))
        XCTAssertFalse(controller.dirty)
        XCTAssertTrue(controller.projects.contains { $0.id == "open" })
    }

    func testARecordingDoesNotStartOnAFullDisk() async {
        let capture = NativeScreenCaptureManager()
        var refusals: [String] = []
        capture.onRecordingStartFailed = { refusals.append($0) }
        capture.freeSpace = { _ in 120 * 1024 * 1024 }
        XCTAssertFalse(capture.canStartRecording(outputDirectory: root))
        await capture.startRecording(outputDirectory: root)
        XCTAssertFalse(capture.isRecording)
        XCTAssertEqual(refusals.count, 2)
        XCTAssertTrue(refusals.allSatisfy { $0.contains("120") && !$0.contains("{{") }, "\(refusals)")
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: root.path), [])

        capture.freeSpace = { _ in 5 * 1024 * 1024 * 1024 }
        XCTAssertTrue(capture.canStartRecording(outputDirectory: root))
        XCTAssertNotNil(NativeScreenCaptureManager.availableBytes(at: root))
    }

    func testCameraQualityIsKeptAndNeverEnlargesTheImage() async throws {
        let key = "openscreen-camera-quality"
        let saved = UserDefaults.standard.string(forKey: key)
        defer { UserDefaults.standard.set(saved, forKey: key) }
        WebcamCaptureManager().qualityPreset = .p1440
        let next = WebcamCaptureManager()
        next.restoreQuality()
        XCTAssertEqual(next.qualityPreset, .p1440)

        for (source, quality, expected) in [
            ((1280, 720), CameraQualityPreset.p2160, (1280, 720)),
            ((1920, 1080), .p2160, (1920, 1080)),
            ((3840, 2160), .p1080, (1920, 1080)),
            ((3840, 2160), .p1440, (2560, 1440)),
            ((1080, 1920), .p1080, (1080, 1920)),
            ((1600, 1200), .p1080, (1440, 1080)),
        ] {
            let max = quality.dimensions
            let size = WebcamFileWriter.outputSize(
                width: source.0, height: source.1, maxWidth: max.width, maxHeight: max.height
            )
            XCTAssertTrue(size == expected, "\(source) at \(quality): \(size)")
        }

        // What the file really contains.
        for (source, quality, expected) in [
            ((1280, 720), CameraQualityPreset.p2160, CGSize(width: 1280, height: 720)),
            ((2560, 1440), .p1080, CGSize(width: 1920, height: 1080)),
        ] {
            let url = root.appendingPathComponent("cam-\(source.0).mp4")
            let writer = WebcamFileWriter()
            try writer.start(outputURL: url, maxWidth: quality.dimensions.width, maxHeight: quality.dimensions.height)
            for frame in 0..<10 {
                writer.append(sampleBuffer: try cameraFrame(width: source.0, height: source.1, index: frame))
                try await Task.sleep(nanoseconds: 20_000_000)
            }
            let finished = await writer.finish(on: DispatchQueue(label: "cam"))
            let file = try XCTUnwrap(finished)
            let tracks = try await AVURLAsset(url: file).loadTracks(withMediaType: .video)
            let size = try await XCTUnwrap(tracks.first).load(.naturalSize)
            XCTAssertEqual(size, expected)
        }

        // A camera that never sent an image leaves no file.
        let silent = WebcamFileWriter()
        let url = root.appendingPathComponent("silent.mp4")
        try silent.start(outputURL: url, maxWidth: 1920, maxHeight: 1080)
        let nothing = await silent.finish(on: DispatchQueue(label: "cam"))
        XCTAssertNil(nothing)
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path))
    }

    private func cameraFrame(width: Int, height: Int, index: Int) throws -> CMSampleBuffer {
        var pixels: CVPixelBuffer?
        CVPixelBufferCreate(nil, width, height, kCVPixelFormatType_32BGRA, [
            kCVPixelBufferIOSurfacePropertiesKey: [:] as [CFString: Any],
        ] as CFDictionary, &pixels)
        let image = try XCTUnwrap(pixels)
        var format: CMVideoFormatDescription?
        CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: image, formatDescriptionOut: &format)
        var timing = CMSampleTimingInfo(
            duration: CMTime(value: 1, timescale: 30),
            presentationTimeStamp: CMTime(value: CMTimeValue(index + 1), timescale: 30),
            decodeTimeStamp: .invalid
        )
        var sample: CMSampleBuffer?
        CMSampleBufferCreateReadyWithImageBuffer(
            allocator: nil, imageBuffer: image, formatDescription: try XCTUnwrap(format),
            sampleTiming: &timing, sampleBufferOut: &sample
        )
        return try XCTUnwrap(sample)
    }

    func testRestartAsksBeforeDeletingTheRecording() {
        let en = LocalizationManager(locale: "en")
        var title = ""
        var buttons: [String] = []
        XCTAssertFalse(NativeScreenCaptureManager.confirmRestart(i18n: en) { alert in
            title = alert.messageText
            buttons = alert.buttons.map(\.title)
            return .alertFirstButtonReturn
        })
        XCTAssertEqual(title, "Restart and delete this recording?")
        XCTAssertEqual(buttons, ["No, keep this recording", "Yes, restart"])
        XCTAssertTrue(NativeScreenCaptureManager.confirmRestart(i18n: en) { _ in .alertSecondButtonReturn })
        XCTAssertFalse(NativeScreenCaptureManager.confirmRestart(i18n: en) { _ in .abort })
    }

    func testQuitWhileRecordingDecisionHelper() {
        let en = LocalizationManager(locale: "en")
        let fr = LocalizationManager(locale: "fr")
        var promptCount = 0

        // Not recording and not saving: terminates immediately without showing an alert.
        let idle = EditorMainWindowController.decideQuitWhileRecording(
            isRecording: false,
            isSaving: false,
            i18n: en
        ) { _ in
            promptCount += 1
            return .alertThirdButtonReturn
        }
        XCTAssertEqual(idle.choice, .proceed)
        XCTAssertEqual(idle.reply, .terminateNow)
        XCTAssertEqual(promptCount, 0)

        // Already saving for a prior quit request: defers without stacking a second alert.
        let inFlight = EditorMainWindowController.decideQuitWhileRecording(
            isRecording: true,
            isSaving: true,
            quitSaveInFlight: true,
            i18n: en
        ) { _ in
            promptCount += 1
            return .alertThirdButtonReturn
        }
        XCTAssertEqual(inFlight.choice, .saveAndQuit)
        XCTAssertEqual(inFlight.reply, .terminateLater)
        XCTAssertEqual(promptCount, 0)

        // Active recording: Save & Quit -> .terminateLater, Discard & Quit -> .terminateNow, Cancel -> .terminateCancel.
        var capturedButtons: [String] = []
        var capturedTitle = ""
        let saveChoice = EditorMainWindowController.decideQuitWhileRecording(
            isRecording: true,
            i18n: en
        ) { alert in
            promptCount += 1
            capturedTitle = alert.messageText
            capturedButtons = alert.buttons.map(\.title)
            return .alertFirstButtonReturn
        }
        XCTAssertEqual(saveChoice.choice, .saveAndQuit)
        XCTAssertEqual(saveChoice.reply, .terminateLater)
        XCTAssertEqual(capturedTitle, "A recording is in progress. Save before quitting?")
        XCTAssertEqual(capturedButtons, ["Save & Quit", "Discard & Quit", "Cancel"])
        XCTAssertEqual(promptCount, 1)

        let discardChoice = EditorMainWindowController.decideQuitWhileRecording(
            isRecording: true,
            i18n: en
        ) { _ in .alertSecondButtonReturn }
        XCTAssertEqual(discardChoice.choice, .discardAndQuit)
        XCTAssertEqual(discardChoice.reply, .terminateNow)

        let cancelChoice = EditorMainWindowController.decideQuitWhileRecording(
            isRecording: false,
            isSaving: true,
            i18n: fr
        ) { alert in
            XCTAssertEqual(alert.buttons.map(\.title), ["Enregistrer et quitter", "Ignorer et quitter", "Annuler"])
            return .alertThirdButtonReturn
        }
        XCTAssertEqual(cancelChoice.choice, .cancel)
        XCTAssertEqual(cancelChoice.reply, .terminateCancel)

        // Save-failure fallback alert
        XCTAssertTrue(EditorMainWindowController.confirmQuitAfterRecordingSaveFailure(i18n: en) { alert in
            XCTAssertEqual(alert.buttons.map(\.title), ["Quit Anyway", "Cancel"])
            return .alertFirstButtonReturn
        })
        XCTAssertFalse(EditorMainWindowController.confirmQuitAfterRecordingSaveFailure(i18n: fr) { alert in
            XCTAssertEqual(alert.buttons.map(\.title), ["Quitter quand même", "Annuler"])
            return .alertSecondButtonReturn
        })
    }

    func testNotesWindowControllerSyncsLightAndDarkAppearance() {
        let themeKey = "openscreen-theme"
        let savedTheme = UserDefaults.standard.object(forKey: themeKey)
        defer {
            if let savedTheme {
                UserDefaults.standard.set(savedTheme, forKey: themeKey)
            } else {
                UserDefaults.standard.removeObject(forKey: themeKey)
            }
        }

        let darkColors = NotesWindowAppearanceColors.resolved(darkMode: true)
        let lightColors = NotesWindowAppearanceColors.resolved(darkMode: false)
        XCTAssertEqual(darkColors.appearanceName, .darkAqua)
        XCTAssertEqual(lightColors.appearanceName, .aqua)
        XCTAssertEqual(darkColors.editorBackgroundHex, "#14181f")
        XCTAssertEqual(lightColors.editorBackgroundHex, "#f8fafc")
        XCTAssertNotEqual(darkColors.editorTextHex, lightColors.editorTextHex)

        let services = AppServicesStore(configDir: root, secretStore: InMemorySecretStore())
        services.darkMode = false
        let notes = NotesWindowController(services: services)
        defer {
            if notes.isVisible { notes.toggle() }
            notes.panel?.close()
        }

        notes.toggle()
        XCTAssertTrue(notes.isVisible)
        XCTAssertEqual(notes.panel?.appearance?.name, .aqua)

        services.darkMode = true
        XCTAssertEqual(notes.panel?.appearance?.name, .darkAqua)

        services.darkMode = false
        XCTAssertEqual(notes.panel?.appearance?.name, .aqua)
    }

    func testCursorScaleMinimumIsZeroPointFiveAndDefaultStaysThreePointSix() {
        let defaults = EditorCompositionSettings()
        XCTAssertEqual(defaults.cursorScale, 3.6, accuracy: 0.001)

        var presetSettings = EditorCompositionSettings()
        presetSettings.apply(appearance: StylePresetAppearanceDTO(cursorSize: 0.5))
        XCTAssertEqual(presetSettings.cursorScale, 0.5, accuracy: 0.001)
        presetSettings.apply(appearance: StylePresetAppearanceDTO(cursorSize: 0.1))
        XCTAssertEqual(presetSettings.cursorScale, 0.5, accuracy: 0.001)
        presetSettings.apply(appearance: StylePresetAppearanceDTO(cursorSize: 8.5))
        XCTAssertEqual(presetSettings.cursorScale, 6.0, accuracy: 0.001)

        var doc = AppDocumentController.makeSampleDemoDocument()
        doc.legacyEditor = ["cursorSize": .double(0.5)]
        let controller = AppDocumentController(document: doc, projectsDirectory: root)
        XCTAssertEqual(controller.composition.cursorScale, 0.5, accuracy: 0.001)

        var clampedDoc = AppDocumentController.makeSampleDemoDocument()
        clampedDoc.legacyEditor = ["cursorSize": .double(0.2)]
        let clampedController = AppDocumentController(document: clampedDoc, projectsDirectory: root)
        XCTAssertEqual(clampedController.composition.cursorScale, 0.5, accuracy: 0.001)
    }

    func testWhisperAutoTranscribeDefaultsOffAndGatesDownloadWithLocalizedAlert() throws {
        XCTAssertFalse(NativeTtsAudioConfigDTO().autoTranscribeImport)
        XCTAssertFalse(AudioTTSHeyGenPreferences().autoTranscribe)

        let services = AppServicesStore(configDir: root, secretStore: InMemorySecretStore())
        XCTAssertFalse(services.hasLocalSttModelsInstalled)
        XCTAssertFalse(services.sttDownloadApprovedForSession)

        let en = LocalizationManager(locale: "en")
        let fr = LocalizationManager(locale: "fr")
        var alertCount = 0

        // Declining the localized ~266 MB download prompt blocks download and leaves approval + auto-transcribe false.
        let declined = services.confirmSttModelDownloadIfNeeded(i18n: en) { alert in
            alertCount += 1
            XCTAssertTrue(alert.informativeText.contains("266 MB"), "Expected ~266 MB size in body: \(alert.informativeText)")
            XCTAssertEqual(alert.buttons.map(\.title), ["Download", "Cancel"])
            return .alertSecondButtonReturn
        }
        XCTAssertFalse(declined)
        XCTAssertFalse(services.sttDownloadApprovedForSession)
        XCTAssertFalse(services.settings.ttsAudioConfig.autoTranscribeImport)
        XCTAssertEqual(alertCount, 1)

        // Approving in French records session approval AND auto-enables + persists autoTranscribeImport.
        let approved = services.confirmSttModelDownloadIfNeeded(i18n: fr) { alert in
            alertCount += 1
            XCTAssertTrue(alert.informativeText.contains("266 MB"), "Expected ~266 MB size in FR body: \(alert.informativeText)")
            XCTAssertEqual(alert.buttons.map(\.title), ["Télécharger", "Annuler"])
            return .alertFirstButtonReturn
        }
        XCTAssertTrue(approved)
        XCTAssertTrue(services.sttDownloadApprovedForSession)
        XCTAssertTrue(services.settings.ttsAudioConfig.autoTranscribeImport)
        let persistedAfterConfirm = try OpenScreenAppServices.loadSettings(configDir: root)
        XCTAssertTrue(persistedAfterConfirm.ttsAudioConfig.autoTranscribeImport)
        XCTAssertEqual(alertCount, 2)

        // Already approved this session -> proceeds without prompting again.
        XCTAssertTrue(services.confirmSttModelDownloadIfNeeded(i18n: en) { _ in
            alertCount += 1
            return .alertSecondButtonReturn
        })
        XCTAssertEqual(alertCount, 2)

        // When a local Whisper model exists on disk and the user manually turned autoTranscribeImport OFF,
        // manual transcription skips the prompt and MUST preserve the user's explicit `false`.
        services.sttDownloadApprovedForSession = false
        services.settings.ttsAudioConfig.autoTranscribeImport = false
        services.saveSettings()
        let modelDir = root.appendingPathComponent("stt-models/whisper-ggml", isDirectory: true)
        try FileManager.default.createDirectory(at: modelDir, withIntermediateDirectories: true)
        try Data(repeating: 0xAB, count: 64).write(to: modelDir.appendingPathComponent("ggml-small-q8_0.bin"))
        XCTAssertTrue(services.hasLocalSttModelsInstalled)
        XCTAssertTrue(services.confirmSttModelDownloadIfNeeded(i18n: en) { _ in
            alertCount += 1
            return .alertSecondButtonReturn
        })
        XCTAssertFalse(services.settings.ttsAudioConfig.autoTranscribeImport)
        XCTAssertEqual(alertCount, 2)
    }

    func testWhisperSettingsToggleDownloadAndDeleteBidirectionalSync() throws {
        let services = AppServicesStore(configDir: root, secretStore: InMemorySecretStore())
        let vm = SettingsViewModel(secretStore: InMemorySecretStore(), services: services)
        let en = LocalizationManager(locale: "en")
        var startedDownloads: [WhisperModelOption] = []

        // Enabling in Settings while model is missing: cancelling reverts to false and starts no download.
        let cancelled = vm.setAutoTranscribeImport(
            true,
            i18n: en,
            runAlert: { _ in .alertSecondButtonReturn },
            startDownload: { startedDownloads.append($0) }
        )
        XCTAssertFalse(cancelled)
        XCTAssertFalse(services.settings.ttsAudioConfig.autoTranscribeImport)
        XCTAssertFalse(vm.prefs.autoTranscribe)
        XCTAssertTrue(startedDownloads.isEmpty)

        // Accepting persists true and immediately kicks off downloading the canonical Small model.
        let accepted = vm.setAutoTranscribeImport(
            true,
            i18n: en,
            runAlert: { _ in .alertFirstButtonReturn },
            startDownload: { startedDownloads.append($0) }
        )
        XCTAssertTrue(accepted)
        XCTAssertTrue(services.settings.ttsAudioConfig.autoTranscribeImport)
        XCTAssertTrue(vm.prefs.autoTranscribe)
        XCTAssertEqual(startedDownloads.map(\.fileName), ["ggml-small-q8_0.bin"])
        XCTAssertTrue(try OpenScreenAppServices.loadSettings(configDir: root).ttsAudioConfig.autoTranscribeImport)

        // Deleting the last installed Whisper model resets session approval AND flips autoTranscribeImport back to false.
        let modelDir = root.appendingPathComponent("stt-models/whisper-ggml", isDirectory: true)
        try FileManager.default.createDirectory(at: modelDir, withIntermediateDirectories: true)
        try Data(repeating: 0xCD, count: 64).write(to: modelDir.appendingPathComponent("ggml-small-q8_0.bin"))
        vm.refreshInstalledWhisperModels()
        XCTAssertTrue(vm.installedWhisperFiles.contains("ggml-small-q8_0.bin"))
        vm.deleteWhisperModel(SettingsViewModel.defaultDownloadWhisperModel)
        XCTAssertFalse(services.hasLocalSttModelsInstalled)
        XCTAssertFalse(services.sttDownloadApprovedForSession)
        XCTAssertFalse(services.settings.ttsAudioConfig.autoTranscribeImport)
        XCTAssertFalse(vm.prefs.autoTranscribe)
        XCTAssertFalse(try OpenScreenAppServices.loadSettings(configDir: root).ttsAudioConfig.autoTranscribeImport)

        // Explicit Settings Download button completion auto-enables and persists autoTranscribeImport.
        try Data(repeating: 0xEF, count: 64).write(to: modelDir.appendingPathComponent("ggml-small-q8_0.bin"))
        vm.completeWhisperModelDownload(SettingsViewModel.defaultDownloadWhisperModel)
        XCTAssertTrue(services.settings.ttsAudioConfig.autoTranscribeImport)
        XCTAssertTrue(vm.prefs.autoTranscribe)
        XCTAssertTrue(try OpenScreenAppServices.loadSettings(configDir: root).ttsAudioConfig.autoTranscribeImport)

        // With model installed, manually toggling OFF then ON does not trigger a redundant download.
        XCTAssertFalse(vm.setAutoTranscribeImport(false, i18n: en))
        XCTAssertFalse(services.settings.ttsAudioConfig.autoTranscribeImport)
        startedDownloads.removeAll()
        let reEnabled = vm.setAutoTranscribeImport(
            true,
            i18n: en,
            runAlert: { _ in
                XCTFail("Must not prompt when Whisper model is already installed")
                return .alertSecondButtonReturn
            },
            startDownload: { startedDownloads.append($0) }
        )
        XCTAssertTrue(reEnabled)
        XCTAssertTrue(services.settings.ttsAudioConfig.autoTranscribeImport)
        XCTAssertTrue(startedDownloads.isEmpty)
    }
}

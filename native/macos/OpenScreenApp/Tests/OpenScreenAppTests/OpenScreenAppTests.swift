import AVFoundation
import ImageIO
import Metal
import AppKit
import ScreenCaptureKit
import OpenScreenCoreBridge
import XCTest
@testable import OpenScreenAppKit

final class OpenScreenAppTests: XCTestCase {
    func testCameraPassageKeepsBothDecodersInsideItsLastFrame() throws {
        let json = """
        {"startSec":2,"endSec":7,"sourceSec":5,"offset":0.5,"cameraLastFrameSec":9.95}
        """
        let clip = try JSONDecoder().decode(TimelinePreview.Clip.self, from: Data(json.utf8))
        let last = clip.decoderTimes(at: 6.999)
        XCTAssertEqual(last.screen, 9.95, accuracy: 0.0001)
        XCTAssertEqual(last.camera, 9.45, accuracy: 0.0001)
        XCTAssertEqual(clip.decoderTimes(at: 2).screen, 5)
    }

    func testInsertedSpeechHoldsOnlyTheParentScreenFrame() throws {
        let json = """
        {"startSec":0.995,"endSec":1.395,"sourceSec":0,"heldFrame":0.995,"offset":0.025}
        """
        let clip = try JSONDecoder().decode(TimelinePreview.Clip.self, from: Data(json.utf8))
        let first = clip.decoderTimes(at: 1.12)
        let last = clip.decoderTimes(at: 1.32)
        XCTAssertEqual(first.screen, 0.995)
        XCTAssertEqual(last.screen, first.screen)
        XCTAssertEqual(first.camera, 0.10, accuracy: 0.0001)
        XCTAssertEqual(last.camera, 0.30, accuracy: 0.0001)
    }

    func testPanelResizePreservesSpaceForThePreviewAndTimelineLanes() {
        let wide = EditorPanelLayout.width(600, shellWidth: 1438, chatOpen: false, transcript: true)
        XCTAssertEqual(wide, 600)
        XCTAssertEqual(EditorPanelLayout.width(wide, shellWidth: 1200, chatOpen: true, transcript: true), 484)
        XCTAssertEqual(EditorPanelLayout.width(100, shellWidth: 940, chatOpen: true, transcript: true), 374)
        XCTAssertEqual(EditorPanelLayout.height(900, shellHeight: 898), 658)
        XCTAssertEqual(EditorPanelLayout.height(20, shellHeight: 898), 180)
        XCTAssertEqual(EditorPanelLayout.height(392, shellHeight: 898), 392)
    }

    func testEndOfFinalSilentIntervalMapsToClipEnd() {
        let silence = NarrationSheet.Piece(
            start: 0, end: 1, clipId: "A", startSec: 2, endSec: 3, sourceStartSec: 2,
            silence: true, erased: false
        )
        let sheet = NarrationSheet(text: " ", pieces: [silence], cuts: [])
        XCTAssertEqual(sheet.position(1), 3)
    }

    func testNarrationOffsetsKeepSurrogatePairsAndAccents() {
        let map = NarrationIndices("é🟢e\u{301}")
        XCTAssertEqual(map.utf16(2), 3)
        XCTAssertEqual(map.scalar(3), 2)
        XCTAssertEqual(map.selection(NSRange(location: 1, length: 2)), 1..<2)
        XCTAssertEqual(map.selection(NSRange(location: 3, length: 2)), 2..<4)
        XCTAssertEqual(map.scalar(99), 4)
    }

    @MainActor
    func testClipboardWritesThroughTheTranscriptAndKeepsAccents() throws {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let editor = controller.narration
        editor.reload(controller)
        let view = NarrationTextView(frame: NSRect(x: 0, y: 0, width: 420, height: 300))
        view.model = editor
        view.render(editor.sheet, palette: .loadFromRust(darkMode: true))
        let clipboard = NSPasteboard.withUniqueName()
        defer { clipboard.releaseGlobally() }
        XCTAssertTrue(clipboard.setString("déjà", forType: .string))
        let original = view.string
        view.setSelectedRange(NSRange(location: 0, length: 0))
        XCTAssertTrue(view.handleTextCommand("v", clipboard: clipboard))
        XCTAssertTrue(view.string.contains("déjà"))
        XCTAssertEqual(editor.sheet?.writingText, view.string)
        XCTAssertTrue(controller.document.transcripts.contains { transcript in
            transcript.words.contains { $0.text == "déjà" }
        })
        view.setSelectedRange((view.string as NSString).range(of: "déjà"))
        clipboard.clearContents()
        XCTAssertTrue(view.handleTextCommand("c", clipboard: clipboard))
        XCTAssertEqual(clipboard.string(forType: .string), "déjà")
        let duration = controller.totalDurationSec
        XCTAssertTrue(view.handleTextCommand("x", clipboard: clipboard))
        XCTAssertFalse(view.string.contains("déjà"))
        XCTAssertEqual(controller.totalDurationSec, duration, accuracy: 0.001)
        controller.undo()
        controller.undo()
        editor.reload(controller)
        XCTAssertEqual(editor.sheet?.writingText, original)
    }

    @MainActor
    func testBackspaceEmptiesThenRemovesAnInsertedClipWithoutCuttingVideo() throws {
        // Drive the key codes directly. The desktop driver maps both deletion keys
        // to Backspace and cannot set isARepeat or send Insert.
        func key(_ code: UInt16, control: Bool = false, repeating: Bool = false) throws -> NSEvent {
            try XCTUnwrap(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: control ? .control : [],
                timestamp: 0, windowNumber: 0, context: nil,
                characters: "", charactersIgnoringModifiers: "", isARepeat: repeating, keyCode: code
            ))
        }

        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let editor = controller.narration
        editor.reload(controller)
        let view = NarrationTextView(frame: NSRect(x: 0, y: 0, width: 420, height: 300))
        view.model = editor
        view.render(editor.sheet, palette: .loadFromRust(darkMode: true))
        XCTAssertFalse(view.insertMode)
        view.keyDown(with: try key(114))
        XCTAssertTrue(view.insertMode)
        view.keyDown(with: try key(114))
        XCTAssertFalse(view.insertMode)
        let original = controller.totalDurationSec
        view.startInsertedClip()

        let clipboard = NSPasteboard.withUniqueName()
        defer { clipboard.releaseGlobally() }
        XCTAssertTrue(clipboard.setString("Zébra", forType: .string))
        view.setSelectedRange(NSRange(location: 0, length: 0))
        XCTAssertTrue(view.handleTextCommand("v", clipboard: clipboard))
        let inserted = try XCTUnwrap(view.string.range(of: "Zébra"))
        let start = NSRange(inserted, in: view.string).location
        XCTAssertGreaterThan(controller.totalDurationSec, original)
        view.setSelectedRange(NSRange(location: start + 1, length: 0))
        view.keyDown(with: try key(117))
        let remaining = try XCTUnwrap(view.string.range(of: "Zbra"))
        let end = NSMaxRange(NSRange(remaining, in: view.string))

        view.setSelectedRange(NSRange(location: end, length: 0))
        for index in 0..<12 {
            view.keyDown(with: try key(51, repeating: index > 0))
        }
        XCTAssertFalse(view.string.hasPrefix("Z"))
        XCTAssertTrue(controller.projectedTrims().isEmpty)
        XCTAssertEqual(controller.totalDurationSec, original, accuracy: 0.001)
        view.setSelectedRange(NSRange(location: start, length: 0))
        view.keyDown(with: try key(117, control: true))
        XCTAssertTrue(controller.projectedTrims().isEmpty)
    }

    @MainActor
    func testNarrationRoundTripErasesThenRestoresOnlyTheDuplicate() throws {
        var seed = AppDocumentController.makeSampleDemoDocument()
        var copy = seed.timeline.clips[0]
        copy.id = "copy"
        copy.timelineStartSec += 24
        copy.timelineEndSec += 24
        seed.timeline.clips.append(copy)
        let controller = AppDocumentController(document: seed)
        let editor = controller.narration
        editor.reload(controller)
        let original = try XCTUnwrap(editor.sheet)
        let word = try XCTUnwrap(original.pieces.first { $0.clipId == "copy" && !$0.silence })
        let range = ["start": word.start, "end": word.end]
        let erased = try XCTUnwrap(editor.perform(["edit": ["op": "erase", "target": range] as [String: Any]]))
        let marker = try XCTUnwrap(erased.pieces.first { $0.erased && $0.clipId == "copy" })
        XCTAssertFalse(erased.pieces.contains { $0.erased && $0.clipId != "copy" })
        XCTAssertEqual(controller.totalDurationSec, 48, accuracy: 0.001)
        let restored = try XCTUnwrap(editor.perform(["edit": [
            "op": "restore", "layer": "voice", "clipId": "copy", "sourceSec": marker.sourceStartSec
        ] as [String: Any]]))
        XCTAssertEqual(restored.text, original.text)
        let doc = try OpenScreenDocument(json: controller.makeSnapshot())
        let after = try NarrationCursor().step(document: doc, request: [:])
        XCTAssertEqual(try JSONDecoder().decode(NarrationSheet.self, from: Data(after.utf8)).text, original.text)
    }

    @MainActor
    func testLibraryAppendRetainsSourceWordsAndScopesOldCuts() throws {
        var seed = AppDocumentController.makeSampleDemoDocument()
        let source = seed.timeline.clips[0]
        seed.timeline.trimRanges = [
            AxcutTrimRangeModel(id: "old", assetId: source.assetId, clipId: nil,
                                startSec: 0.4, endSec: 1.15, reason: "legacy", origin: .user)
        ]
        let controller = AppDocumentController(document: seed)
        controller.mode = .media
        XCTAssertTrue(controller.appendVideoAsset(source.assetId))
        let clip = try XCTUnwrap(controller.document.timeline.clips.last)
        XCTAssertEqual(controller.document.timeline.clips.count, 2)
        XCTAssertEqual(controller.document.assets.count, 1)
        XCTAssertNotEqual(clip.id, source.id)
        XCTAssertEqual(clip.wordRefs, source.wordRefs)
        XCTAssertEqual(clip.timelineStartSec, 24)
        XCTAssertEqual(clip.timelineEndSec, 48)
        XCTAssertEqual(controller.document.timeline.trimRanges.map(\.clipId), [source.id])
        XCTAssertEqual(controller.mode, .edit)
        XCTAssertEqual(controller.timelineSec, 24)
        let doc = try OpenScreenDocument(json: controller.makeSnapshot())
        let raw = try NarrationCursor().step(document: doc, request: [:])
        let sheet = try JSONDecoder().decode(NarrationSheet.self, from: Data(raw.utf8))
        XCTAssertEqual(sheet.text.components(separatedBy: "Welcome").count, 2)
        XCTAssertEqual(sheet.cuts.map(\.clipId), [source.id])
        controller.undo()
        XCTAssertEqual(controller.document.timeline.clips, [source])
        XCTAssertNil(controller.document.timeline.trimRanges.first?.clipId)
        controller.redo()
        XCTAssertEqual(controller.document.timeline.clips.last, clip)
        XCTAssertFalse(controller.appendVideoAsset("deleted"))
        XCTAssertNotNil(controller.mediaError)
        XCTAssertEqual(controller.document.timeline.clips.count, 2)
    }

    @MainActor
    func testImportProbesVideoAndOnlyAddsRealAudio() throws {
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmp) }
        let controller = AppDocumentController(document: AppDocumentController.makeEmptyFallbackDocument(title: "Media"))
        XCTAssertFalse(controller.importVideoAsset(url: tmp.appendingPathComponent("missing.mp4")))
        XCTAssertTrue(controller.document.assets.isEmpty)
        let ffmpeg = try XCTUnwrap(ProcessInfo.processInfo.environment["OPENSCREEN_FFMPEG_BIN"]
            ?? Bundle.main.url(forAuxiliaryExecutable: "ffmpeg")?.path)
        for sound in [true, false] {
            let file = tmp.appendingPathComponent(sound ? "mic.mp4" : "silent.mp4")
            let process = Process()
            process.executableURL = URL(fileURLWithPath: ffmpeg)
            var args = ["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=25"]
            if sound { args += ["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-c:a", "aac"] }
            process.arguments = args + ["-t", "1.2", "-c:v", "mpeg4", file.path]
            try process.run()
            process.waitUntilExit()
            XCTAssertEqual(process.terminationStatus, 0)
            XCTAssertTrue(controller.importVideoAsset(url: file))
            let asset = try XCTUnwrap(controller.document.assets.last)
            XCTAssertEqual(asset.label, file.lastPathComponent)
            XCTAssertEqual(asset.video?.width, 320)
            XCTAssertEqual(asset.video?.height, 240)
            XCTAssertEqual(asset.video?.fps, 25)
            XCTAssertEqual(asset.video?.codec, "mpeg4")
            XCTAssertEqual(try XCTUnwrap(asset.durationSec), 1.2, accuracy: 0.03)
            XCTAssertEqual(asset.audio?.sampleRate, sound ? 48_000 : nil)
            XCTAssertEqual(asset.audio?.channels, sound ? 1 : nil)
        }
        XCTAssertEqual(controller.document.timeline.clips.count, 2)
        XCTAssertEqual(controller.totalDurationSec, 2.4, accuracy: 0.05)
    }

    @MainActor
    func testMacRulerMapsDuplicateAndResizesAcrossClips() throws {
        var seed = AppDocumentController.makeSampleDemoDocument()
        var copy = seed.timeline.clips[0]
        copy.id = "copy"
        copy.timelineStartSec += 24
        copy.timelineEndSec += 24
        seed.timeline.clips.append(copy)
        let controller = AppDocumentController(document: seed)
        controller.addTrimRange(startSec: 25, endSec: 26)
        let cut = try XCTUnwrap(controller.projectedTrims().first)
        XCTAssertEqual(cut.startSec, 25, accuracy: 0.001)
        XCTAssertEqual(cut.endSec, 26, accuracy: 0.001)
        XCTAssertEqual(controller.programmeTime(48), 47, accuracy: 0.001)
        controller.changeTrim(0, start: 23, end: 27)
        XCTAssertEqual(controller.document.timeline.trimRanges.count, 2)
        XCTAssertEqual(controller.projectedTrims().count, 1)
        XCTAssertEqual(controller.programmeTime(48), 44, accuracy: 0.001)
        controller.changeTrim(0)
        XCTAssertTrue(controller.projectedTrims().isEmpty)
        XCTAssertEqual(controller.programmeTime(48), 48, accuracy: 0.001)
        controller.undo()
        XCTAssertEqual(controller.programmeTime(48), 44, accuracy: 0.001)
    }

    @MainActor
    func testSpeedInspectorAffectsOnlyTheSelectedRangeAndProgrammeTime() throws {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        controller.addSpeedRange(at: 0, durationSec: 2, speed: 1.75)
        controller.addSpeedRange(at: 4, durationSec: 4, speed: 2)
        XCTAssertEqual(controller.document.timeline.speedRanges.first?.playbackSpeed, 1.75)
        let initial = controller.programmeTime(10)
        XCTAssertEqual(initial, 4 + 2 / 1.75 + 4 / 2.0, accuracy: 0.001)
        XCTAssertNil(AxcutRangeModel.parseCustomSpeed("0.24"))
        XCTAssertNil(AxcutRangeModel.parseCustomSpeed("NaN"))
        XCTAssertNil(AxcutRangeModel.parseCustomSpeed("16.001"))
        XCTAssertNil(AxcutRangeModel.parseCustomSpeed("x1.25"))
        XCTAssertEqual(AxcutRangeModel.parseCustomSpeed("0.25×"), 0.25)
        XCTAssertEqual(AxcutRangeModel.parseCustomSpeed(" 9,876 x "), 9.88)
        XCTAssertEqual(AxcutRangeModel.parseCustomSpeed("15.994"), 15.99)
        XCTAssertEqual(AxcutRangeModel.parseCustomSpeed("16×"), 16)
        XCTAssertEqual(AxcutRangeModel.parseCustomSpeed("1,75×"), 1.75)
        controller.setSpeed(at: 1, speed: try XCTUnwrap(AxcutRangeModel.parseCustomSpeed("0,5x")))
        XCTAssertEqual(controller.programmeTime(10), initial + 6, accuracy: 0.001)
        XCTAssertEqual(controller.document.timeline.speedRanges.first?.playbackSpeed, 1.75)
        controller.setSpeed(at: 1, speed: 17)
        controller.setSpeed(at: 2, speed: 1)
        controller.undo()
        XCTAssertEqual(controller.programmeTime(10), initial, accuracy: 0.001)
        controller.redo()
        XCTAssertEqual(controller.programmeTime(10), initial + 6, accuracy: 0.001)
    }

    @MainActor
    func testPlaybackSpeedKeepsTheV25DefaultAndRange() throws {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        controller.addSpeedRange(at: 0, durationSec: 8)
        XCTAssertEqual(controller.document.timeline.speedRanges[0].playbackSpeed, 1.5)
        controller.setSpeed(at: 0, speed: 12.346)
        XCTAssertEqual(controller.document.timeline.speedRanges[0].reason, "12.35×")
        controller.setSpeed(at: 0, speed: 16)
        XCTAssertEqual(controller.document.timeline.speedRanges[0].reason, "16×")
        XCTAssertEqual(controller.document.timeline.speedRanges[0].playbackSpeed, 16)
        controller.setSpeed(at: 0, speed: 16.001)
        XCTAssertEqual(controller.document.timeline.speedRanges[0].playbackSpeed, 16)
        controller.undo()
        XCTAssertEqual(controller.document.timeline.speedRanges[0].playbackSpeed, 12.35)
    }

    @MainActor
    func testModeTabsFitEveryLocalizedLabelAndMediaSearchFiltersByName() {
        let font = NSFont.systemFont(ofSize: 13, weight: .semibold)
        for locale in LocalizationManager.supportedLocales {
            let i18n = LocalizationManager(locale: locale.code)
            let width = EditorTopBar.modeTabWidth(i18n)
            for mode in EditorMode.allCases {
                let label = i18n.modeLabel(mode) as NSString
                XCTAssertGreaterThanOrEqual(width, label.size(withAttributes: [.font: font]).width + 24)
            }
        }
        let assets = AppDocumentController.makeSampleDemoDocument().assets
        XCTAssertEqual(EditorShellView.filteredMedia(assets, query: " display "), assets)
        XCTAssertEqual(EditorShellView.filteredMedia(assets, query: " "), assets)
        XCTAssertTrue(EditorShellView.filteredMedia(assets, query: "missing").isEmpty)
    }

    @MainActor
    func testDemoTranscriptUsesCurrentCollectionAndSeeksDuplicateOccurrence() {
        var doc = AppDocumentController.makeSampleDemoDocument()
        var duplicate = doc.timeline.clips[0]
        duplicate.id = "copy"
        duplicate.timelineStartSec += 24
        duplicate.timelineEndSec += 24
        doc.timeline.clips.append(duplicate)
        let controller = AppDocumentController(document: doc)
        let words = controller.transcriptWordsFromCore()
        XCTAssertEqual(words.count, 12)
        let copy = words.first { $0.clipId == "copy" }
        XCTAssertEqual(copy?.text, "Welcome")
        XCTAssertEqual(copy?.timelineStartSec ?? -1, 24.4, accuracy: 0.001)
        XCTAssertNotEqual(copy?.id, words.first?.id)
    }

    @MainActor
    func testSwiftEditsPreserveNativeNarrationMetadata() throws {
        var doc = AppDocumentController.makeSampleDemoDocument()
        let clip = doc.timeline.clips[0]
        doc.transcripts[0].words[0].source = .retake
        doc.transcripts[0].words[0].cameraRequested = false
        doc.transcripts[0].words[1].keepVoice = true
        doc.transcripts[0].sourceDslPath = "words.dsl"
        doc.timeline.clips[0].insertedSpeech = .object([
            "text": .string("Welcome"), "provider": .string("test"),
            "parentSourceAssetId": .string(clip.assetId), "splitSourceSec": .double(1.5),
            "animatedWebcamPath": .string("generated.mov"),
        ])
        doc.timeline.erasedNarration = [.object([
            "clipId": .string(clip.id), "groupId": .string("erase-1"), "word": .object([
                "id": .string("prior"), "segmentId": .string("seg_1"),
                "startSec": .double(5.5), "endSec": .double(6.5), "text": .string("before"),
            ]),
        ])]
        doc.assets[0].cameraTrack = AxcutCameraTrackModel(
            sourcePath: "generated.mov", startMs: 0, offsetMs: 0, visible: true,
            activeSource: "avatar", recordedSourcePath: "original.mov",
            avatarSourcePath: "generated.mov", narrationCamera: .object([
                "originalVisible": .bool(true), "originalOffsetMs": .int(0), "passages": .array([]),
            ])
        )
        let path = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".openscreen")
        defer { try? FileManager.default.removeItem(at: path) }
        try JSONEncoder().encode(doc).write(to: path)
        let controller = AppDocumentController(document: AppDocumentController.makeEmptyFallbackDocument(title: "Test"))
        XCTAssertTrue(controller.loadProjectFile(url: path), controller.lastError ?? "")
        controller.mutate { $0.project.title = "Updated" }
        controller.saveProject()
        let saved = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(contentsOf: path))
        XCTAssertEqual(saved.project.title, "Updated")
        XCTAssertEqual(saved.transcripts, doc.transcripts)
        XCTAssertEqual(saved.timeline.erasedNarration, doc.timeline.erasedNarration)
        guard case let .object(inserted) = saved.timeline.clips[0].insertedSpeech else {
            return XCTFail("Missing inserted speech")
        }
        XCTAssertEqual(inserted["animatedWebcamPath"], .string("generated.mov"))
        XCTAssertEqual(saved.assets[0].cameraTrack?.recordedSourcePath, "original.mov")
        XCTAssertNotNil(saved.assets[0].cameraTrack?.narrationCamera)
    }

    @MainActor
    func testImportOriginalV2EnvelopePreservesInputAndTitle() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + " été.openscreen")
        defer { try? FileManager.default.removeItem(at: url) }
        let raw = #"{"version":2,"videoPath":"missing-source.mov","editor":{"trimRegions":[{"id":"t","startMs":300,"endMs":800}]}}"#
        try Data(raw.utf8).write(to: url)
        let controller = AppDocumentController(document: AppDocumentController.makeEmptyFallbackDocument(title: "Test"))
        XCTAssertTrue(controller.loadProjectFile(url: url), controller.lastError ?? "")
        XCTAssertEqual(controller.document.project.title, url.deletingPathExtension().lastPathComponent)
        XCTAssertEqual(controller.document.assets.first?.originalPath, "missing-source.mov")
        XCTAssertEqual(controller.document.timeline.trimRanges.first?.startSec, 0.3)
        XCTAssertEqual(try Data(contentsOf: url), Data(raw.utf8))
        try Data(#"{"version":2,"schemaVersion":9,"timeline":false}"#.utf8).write(to: url)
        XCTAssertFalse(controller.loadProjectFile(url: url))
    }

    @MainActor
    func testRemovingLastClipClampsThePlayheadOnDeleteAndRedo() {
        var doc = AppDocumentController.makeSampleDemoDocument()
        var duplicate = doc.timeline.clips[0]
        duplicate.id = "copy"
        duplicate.timelineStartSec += 24
        duplicate.timelineEndSec += 24
        doc.timeline.clips.append(duplicate)
        let controller = AppDocumentController(document: doc)
        controller.seek(to: 40)
        controller.selection = .clip(id: duplicate.id)
        controller.deleteSelectedElement()
        XCTAssertEqual(controller.timelineSec, 24)
        controller.undo()
        controller.seek(to: 40)
        XCTAssertEqual(controller.timelineSec, 40)
        controller.redo()
        XCTAssertEqual(controller.timelineSec, 24)
    }

    @MainActor
    func testMetalAndPausedStageShareScreenBoundsAndSquareCamera() {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        for size in [CGSize(width: 900, height: 450), CGSize(width: 510, height: 450)] {
            let frame = PreviewStageLayout(size: size, composition: controller.composition)
            let live = frame.normalizedCamera
            let viewport = frame.viewport
            XCTAssertEqual(viewport.x + viewport.width * 0.5, Float(size.width * 0.5), accuracy: 0.01)
            XCTAssertEqual(viewport.y + viewport.height * 0.5, Float(size.height * 0.5), accuracy: 0.01)
            XCTAssertEqual(live.z * viewport.width, Float(frame.camera.width), accuracy: 0.01)
            XCTAssertEqual(live.w * viewport.height, Float(frame.camera.width), accuracy: 0.01)
            XCTAssertEqual(live.x * viewport.width + Float(frame.border), Float(frame.camera.minX), accuracy: 0.01)
            XCTAssertEqual(live.y * viewport.height + Float(frame.border), Float(frame.camera.minY), accuracy: 0.01)
        }
    }

    func testCandidateVersionUsesTheFullPackagedLabel() {
        XCTAssertEqual(AppVersion.label(in: [
            "OpenScreenVersion": "3.0.0-rc.2",
            "CFBundleShortVersionString": "3.0.0",
            "CFBundleVersion": "2",
        ]), "3.0.0-rc.2")
        XCTAssertEqual(AppVersion.label(in: ["CFBundleShortVersionString": "3.0.0"]), "3.0.0")
        XCTAssertEqual(AppVersion.label(in: [:]), "development")
    }

    func testEighteenLocalesAndRTLSupport() {
        XCTAssertEqual(LocalizationManager.supportedLocales.count, 18)

        let rtlCodes = LocalizationManager.supportedLocales.filter(\.isRTL).map(\.code)
        XCTAssertEqual(Set(rtlCodes), Set(["ar", "fa"]))
    }

    @MainActor
    func testRecordingControlsFollowTheChosenLocale() {
        let fr = LocalizationManager(locale: "fr")
        let en = LocalizationManager(locale: "en")
        XCTAssertEqual(fr.string("rec.source"), "Source")
        XCTAssertEqual(fr.string("rec.chooseSource"), "Choisir une source")
        XCTAssertEqual(en.string("rec.chooseSource"), "Choose what to record")
        XCTAssertEqual(fr.string("rec.picker.share"), "Partager la sélection")
        XCTAssertEqual(en.string("rec.picker.share"), "Share Selected")
        for key in [
            "rec.cameraPreview", "rec.systemAudio", "rec.microphone", "rec.camera",
            "rec.cursor", "rec.autoZoom", "rec.hideDesktop", "rec.folder", "rec.on", "rec.off",
            "rec.picker.windowTitle", "rec.picker.title", "rec.picker.useSystem",
            "rec.picker.refreshHint", "rec.picker.type", "rec.picker.screens", "rec.picker.windows",
            "rec.picker.permissions", "rec.picker.empty", "rec.picker.refresh",
            "rec.picker.systemSource", "rec.picker.systemSharing", "rec.picker.entireScreen",
            "rec.picker.display", "rec.picker.window",
        ] {
            XCTAssertNotEqual(en.string(key), key, key)
            XCTAssertNotEqual(fr.string(key), en.string(key), key)
        }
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

    @MainActor
    func testPersianLocaleCoversAllBuiltInKeys() {
        let en = LocalizationManager(locale: "en")
        let fa = LocalizationManager(locale: "fa")
        XCTAssertTrue(fa.isRTL)
        XCTAssertEqual(fa.layoutDirection, .rightToLeft)
        XCTAssertEqual(fa.string("mode.media"), "رسانه")
        XCTAssertEqual(fa.string("mode.edit"), "ویرایش")
        XCTAssertEqual(fa.string("mode.rec"), "ضبط")
        XCTAssertEqual(fa.string("topbar.undo"), "واگرد")
        XCTAssertEqual(fa.string("facet.transcript"), "متن گفتار")
        XCTAssertEqual(fa.string("acp.wizard.title"), "اتصال یک عامل هوش مصنوعی")
        XCTAssertEqual(fa.string("export.exportMp4"), "خروجی MP4")
        XCTAssertEqual(fa.string("settings.mcpTitle"), "سرور MCP")
        XCTAssertEqual(fa.string("inspector.customColor"), "رنگ سفارشی")
        let enCatalog = LocalizationManager.builtInEnglishCatalog
        let faCatalog = LocalizationManager.builtInCatalog(for: "fa")
        XCTAssertFalse(enCatalog.isEmpty)
        for key in enCatalog.keys.sorted() {
            let value = faCatalog[key]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            XCTAssertFalse(value.isEmpty, "Missing Persian built-in translation for key: \(key)")
        }
        for key in [
            "rec.source", "rec.chooseSource", "rec.picker.share", "topbar.presets",
            "empty.title", "menu.newProject", "presets.title", "inspector.editClip",
            "layout.pictureInPicture", "timeline.arrangeClips", "hud.deviceSettings",
            "export.quality", "settings.aiTitle", "acp.chat.placeholder",
            "acp.permission.allow", "shortcuts.resetDefaults", "recordings.refresh",
            "clip.trimRange", "media.import", "recording.quitTitle", "stt.downloadConfirmTitle",
        ] {
            XCTAssertNotEqual(fa.string(key), key, key)
            XCTAssertNotEqual(fa.string(key), en.string(key), key)
        }
    }

    func testSystemPickerExcludesOpenScreenOverlaysBeforeSharing() throws {
        guard #available(macOS 14.0, *) else { throw XCTSkip("No system picker") }
        let bundleID = "com.getopenscreen.OpenScreen"
        var current = SCContentSharingPickerConfiguration()
        current.allowedPickerModes = [.singleDisplay, .singleWindow, .singleApplication]
        let installed = CaptureExclusionResolver.pickerConfiguration(
            basedOn: current, ownWindowIDs: [12, 42], bundleID: bundleID
        )
        XCTAssertEqual(installed.allowedPickerModes, current.allowedPickerModes)
        XCTAssertEqual(installed.excludedWindowIDs, [12, 42])
        XCTAssertEqual(installed.excludedBundleIDs, [bundleID])
        let unbundled = CaptureExclusionResolver.pickerConfiguration(
            basedOn: current, ownWindowIDs: [18], bundleID: nil
        )
        XCTAssertEqual(unbundled.excludedWindowIDs, [18])
        XCTAssertTrue(unbundled.excludedBundleIDs.isEmpty)
    }

    func testStoppedPickerSourceDoesNotAuthorizeAnotherRecording() {
        let needsSelection = NativeScreenCaptureManager.needsSourceSelection
        XCTAssertTrue(needsSelection(true, false, false))
        XCTAssertTrue(needsSelection(true, false, true))
        XCTAssertFalse(needsSelection(true, true, true))
        XCTAssertFalse(needsSelection(false, false, true))
        XCTAssertTrue(needsSelection(false, false, false))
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

    func testHUDTightPanelGeometryPivotAndPopoverFlipping() {
        let visible = CGRect(x: 0, y: 25, width: 1440, height: 875)

        // 1. Tight panel sizing (no 694pt invisible air box)
        XCTAssertLessThanOrEqual(HUDPanelGeometry.horizontalPanelSize.height, 64)
        XCTAssertLessThanOrEqual(HUDPanelGeometry.verticalPanelSize.width, 64)

        // 2. Full-screen drag reach all the way to top of visibleFrame (under menu bar)
        let draggedToTop = HUDPanelGeometry.clampFrame(
            CGRect(x: 200, y: 980, width: HUDPanelGeometry.horizontalPanelSize.width, height: HUDPanelGeometry.horizontalPanelSize.height),
            to: visible
        )
        XCTAssertEqual(draggedToTop.maxY, visible.maxY, accuracy: 0.001)
        XCTAssertTrue(visible.contains(draggedToTop))

        // 3. Horizontal <-> Vertical pivots in place around currentFrame.midX / midY (no edge teleport)
        let customHorizontal = CGRect(x: 220, y: 580, width: 668, height: 52)
        let pivotedVertical = HUDPanelGeometry.transitionedFrame(
            from: customHorizontal,
            toVertical: true,
            visibleFrame: visible
        )
        XCTAssertEqual(pivotedVertical.midX, customHorizontal.midX, accuracy: 0.001)
        XCTAssertEqual(pivotedVertical.midY, customHorizontal.midY, accuracy: 0.001)
        XCTAssertTrue(visible.contains(pivotedVertical))

        let pivotedBackHorizontal = HUDPanelGeometry.transitionedFrame(
            from: pivotedVertical,
            toVertical: false,
            visibleFrame: visible
        )
        XCTAssertEqual(pivotedBackHorizontal.midX, customHorizontal.midX, accuracy: 0.001)
        XCTAssertEqual(pivotedBackHorizontal.midY, customHorizontal.midY, accuracy: 0.001)

        // 4. Dynamic bar resize preserves center and stays clamped inside visibleFrame
        let recordingBar = HUDPanelGeometry.resizedFrame(
            from: customHorizontal,
            toSize: CGSize(width: 760, height: 52),
            visibleFrame: visible
        )
        XCTAssertEqual(recordingBar.midX, customHorizontal.midX, accuracy: 0.001)
        XCTAssertEqual(recordingBar.midY, customHorizontal.midY, accuracy: 0.001)
        XCTAssertEqual(recordingBar.width, 760, accuracy: 0.001)

        // 5. Child popover flips cleanly above <-> below (horizontal) and left <-> right (vertical)
        let popSize = CGSize(width: 360, height: 500)
        let bottomHud = CGRect(x: 386, y: 41, width: 668, height: 52)
        let popAbove = HUDPanelGeometry.popoverFrame(
            anchorFrame: bottomHud,
            popoverSize: popSize,
            isVertical: false,
            visibleFrame: visible
        )
        XCTAssertEqual(popAbove.minY, bottomHud.maxY + HUDPanelGeometry.popoverGap, accuracy: 0.001)
        XCTAssertTrue(visible.contains(popAbove))

        let popBelow = HUDPanelGeometry.popoverFrame(
            anchorFrame: draggedToTop,
            popoverSize: popSize,
            isVertical: false,
            visibleFrame: visible
        )
        XCTAssertEqual(popBelow.maxY, draggedToTop.minY - HUDPanelGeometry.popoverGap, accuracy: 0.001)
        XCTAssertTrue(visible.contains(popBelow))

        let rightVerticalHud = CGRect(x: 1368, y: 180, width: 56, height: 544)
        let popLeft = HUDPanelGeometry.popoverFrame(
            anchorFrame: rightVerticalHud,
            popoverSize: popSize,
            isVertical: true,
            visibleFrame: visible
        )
        XCTAssertEqual(popLeft.maxX, rightVerticalHud.minX - HUDPanelGeometry.popoverGap, accuracy: 0.001)
        XCTAssertTrue(visible.contains(popLeft))

        let leftVerticalHud = CGRect(x: 16, y: 180, width: 56, height: 544)
        let popRight = HUDPanelGeometry.popoverFrame(
            anchorFrame: leftVerticalHud,
            popoverSize: popSize,
            isVertical: true,
            visibleFrame: visible
        )
        XCTAssertEqual(popRight.minX, leftVerticalHud.maxX + HUDPanelGeometry.popoverGap, accuracy: 0.001)
        XCTAssertTrue(visible.contains(popRight))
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

        // A selected sound is cut instead of the clip, but only under the playhead.
        controller.mutate { doc in
            doc.audioTracks = [AxcutAudioTrackModel(
                id: "music", startMs: 2_000, endMs: 8_000, assetId: doc.assets[0].id, kind: .music, durationSec: 24,
                offsetMs: 0, gainDb: 0, loopEnabled: false, fadeInMs: 0, fadeOutMs: 0, muted: false, label: "", origin: .user
            )]
        }
        controller.selection = .audioTrack(id: "music")
        XCTAssertNotEqual(controller.splitTarget(at: 10), "music")
        controller.splitClip(atTimelineSec: 5.0)
        XCTAssertEqual(controller.document.timeline.clips.count, 1)
        XCTAssertEqual(controller.document.audioTracks.map(\.startMs), [2_000, 5_000])
        XCTAssertEqual(controller.selection, .audioTrack(id: controller.document.audioTracks[1].id))
        controller.undo()
        controller.undo()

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
    }

    @MainActor
    func testSafeStorageMigrationAndSettingsViewModel() throws {
        let store = InMemorySecretStore()
        let vm = SettingsViewModel(secretStore: store, environment: [:])
        XCTAssertFalse(vm.hasFalKey)

        vm.falKeyInput = "fal-test-key-9999"
        vm.saveFalKey()
        XCTAssertTrue(vm.hasFalKey)
        XCTAssertEqual(try store.getSecret(account: OpenScreenSecretAccounts.llmProvider("fal")), "fal-test-key-9999")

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
    func testAcpChatStoreSessionIsolationAndRewind() {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let tmpChatDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_chat_test_\(UUID().uuidString)", isDirectory: true)
        try? FileManager.default.createDirectory(at: tmpChatDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpChatDir) }

        let store = InMemorySecretStore()
        let isolatedServices = AppServicesStore(configDir: tmpChatDir, secretStore: store, environment: [:])
        isolatedServices.openAcpProject(id: "proj_rewind")

        let zoomsBefore = controller.document.zoomRanges.count
        let preSnapshot = controller.document
        let turnId = isolatedServices.acpChat.beginUserPrompt("Add a zoom here")
        controller.addZoomRegion(at: 1.0, durationSec: 2.0, depth: 2)
        isolatedServices.acpChat.apply(event: .textDelta(text: "Added zoom at 1.0s."))
        isolatedServices.acpChat.apply(event: .turnComplete(stopReason: "end_turn"))
        isolatedServices.acpChat.recordUndoSnapshotIfMutated(
            turnId: turnId,
            summary: "Add a zoom here",
            before: preSnapshot,
            after: controller.document
        )
        isolatedServices.persistActiveAcpSession()

        XCTAssertEqual(controller.document.zoomRanges.count, zoomsBefore + 1)
        XCTAssertEqual(isolatedServices.acpChat.turns.count, 2)
        XCTAssertTrue(isolatedServices.acpChat.canUndoLastAiEdit)

        let userTurnId = isolatedServices.acpChat.turns[0].id
        isolatedServices.rewindAcpChat(toTurnId: userTurnId, controller: controller)
        XCTAssertEqual(isolatedServices.acpChat.turns.count, 1)
        XCTAssertEqual(controller.document.zoomRanges.count, zoomsBefore, "the forgotten reply's edit is undone")
    }

    @MainActor
    func testNativeExportRendersDuplicatedFootageWithSoundAndGIF() async throws {
        guard MTLCreateSystemDefaultDevice() != nil else {
            throw XCTSkip("A Metal device is needed for compositor integration")
        }
        let tmp = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen-export-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmp) }
        let src = tmp.appendingPathComponent("source.mp4")
        let ffmpeg = try XCTUnwrap(ProcessInfo.processInfo.environment["OPENSCREEN_FFMPEG_BIN"]
            ?? Bundle.main.url(forAuxiliaryExecutable: "ffmpeg")?.path)
        let process = Process()
        process.executableURL = URL(fileURLWithPath: ffmpeg)
        process.arguments = ["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=15",
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", "1",
            "-c:v", "h264_videotoolbox", "-allow_sw", "1", "-c:a", "aac", src.path]
        try process.run()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0)
        var doc = AppDocumentController.makeSampleDemoDocument()
        doc.assets[0].originalPath = src.path
        doc.assets[0].durationSec = 1
        doc.assets[0].video = AxcutAssetVideoModel(codec: "h264", width: 320, height: 240, fps: 15)
        doc.transcripts = []
        doc.transcript = nil
        doc.zoomRanges = []
        doc.layoutRegions = []
        doc.annotations = []
        var clip = doc.timeline.clips[0]
        clip.timelineEndSec = 1
        clip.sourceEndSec = 1
        clip.wordRefs = []
        var other = clip
        other.id = "duplicate"
        other.timelineStartSec = 1
        other.timelineEndSec = 2
        doc.timeline = AxcutTimelineModel(clips: [clip, other])
        let controller = AppDocumentController(document: doc)
        for format in NativeExportFormat.allCases {
            let url = tmp.appendingPathComponent(format == .gif ? "out.gif" : "out.mp4")
            let coordinator = NativeExportCoordinator()
            coordinator.startExport(controller: controller, format: format, quality: .matchRecording,
                fps: 15, gifLoop: true, destinationURL: url)
            for _ in 0..<900 where coordinator.isExporting {
                try await Task.sleep(nanoseconds: 50_000_000)
            }
            defer { coordinator.cancel() }
            XCTAssertNil(coordinator.errorMessage)
            XCTAssertEqual(coordinator.exportedURL, url)
            XCTAssertEqual(coordinator.lastExportPlan?.totalFrames, 30)
            if format == .gif {
                let gif = try XCTUnwrap(CGImageSourceCreateWithURL(url as CFURL, nil))
                XCTAssertGreaterThan(CGImageSourceGetCount(gif), 15)
            } else {
                let video = AVURLAsset(url: url)
                let duration = try await video.load(.duration)
                let tracks = try await video.loadTracks(withMediaType: .audio)
                XCTAssertEqual(duration.seconds, 2, accuracy: 0.1)
                XCTAssertEqual(tracks.count, 1)
            }
        }
    }

    @MainActor
    func testMissingVideoFailsInsteadOfCreatingPlaceholder() async throws {
        var doc = AppDocumentController.makeSampleDemoDocument()
        doc.assets[0].originalPath = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
        let controller = AppDocumentController(document: doc)
        let coordinator = NativeExportCoordinator()
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).mp4")
        let before = Data("unchanged".utf8)
        try before.write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        coordinator.startExport(controller: controller, format: .mp4, quality: .p720, fps: 30,
            gifLoop: true, destinationURL: url)
        for _ in 0..<400 where coordinator.isExporting {
            try await Task.sleep(nanoseconds: 50_000_000)
        }
        XCTAssertFalse(coordinator.isExporting)
        XCTAssertNotNil(coordinator.errorMessage)
        XCTAssertNil(coordinator.exportedURL)
        XCTAssertEqual(try Data(contentsOf: url), before)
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

    // MARK: - M4 Dynamic Action-Replay Verification (S01-S12 + Capture/Camera/T-001/T-002)

    @MainActor
    func testS01ToS06EditorCompositionCameraTranscriptRecordTimelineAndEditClip() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_m4_s01_s06_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let controller = AppDocumentController(
            document: AppDocumentController.makeSampleDemoDocument(),
            projectsDirectory: tmpDir
        )
        let fixtureURL = URL(fileURLWithPath: "/Users/m1/openscreen-oracle/fixture/evidence-project.openscreen")
        if FileManager.default.fileExists(atPath: fixtureURL.path) {
            XCTAssertTrue(controller.loadProjectFile(url: fixtureURL))
        }

        // S01: Composition — Wallpaper swatches, Gradient/Color tabs, Background blur, Format & Frame chrome
        controller.selectedFacet = .effects
        controller.composition.backgroundKind = .image
        controller.composition.wallpaperValue = "/wallpapers/wallpaper3.jpg"
        controller.composition.backgroundBlur = 0.45
        controller.composition.cornerRadius = 18
        controller.composition.shadowIntensity = 0.72
        controller.composition.padding = 48

        controller.composition.backgroundKind = .gradient
        controller.composition.backgroundGradientIndex = 2
        controller.composition.backgroundKind = .solid
        controller.composition.backgroundColorHex = "#1e1b4b"

        // S02: Camera Layout — Preset switching, Shape/Anchor, Cutout/Blur & Framing crop
        controller.selectedFacet = .layout
        controller.composition.layoutPreset = .dualFrame
        XCTAssertEqual(controller.composition.layoutPreset, .dualFrame)
        controller.composition.layoutPreset = .pictureInPicture
        controller.composition.webcamShape = .rectangle
        controller.composition.webcamAnchor = "BottomLeft"
        controller.composition.webcamMirror = true
        controller.composition.webcamSize = 0.28
        controller.composition.webcamNormalizedX = 0.18
        controller.composition.webcamNormalizedY = 0.82
        XCTAssertEqual(controller.composition.webcamMirror, true)
        XCTAssertEqual(controller.composition.webcamShape, .rectangle)

        // S03: Transcript & Captions — v9 transcript word stream, seek, non-destructive trim, inline edit, revert, filler/silence cuts
        let v9FixtureURL = URL(fileURLWithPath: "/Users/m1/openscreen-oracle/fixture/evidence-project-with-v9-transcripts.openscreen")
        if FileManager.default.fileExists(atPath: v9FixtureURL.path) {
            let v9Controller = AppDocumentController(projectsDirectory: tmpDir.appendingPathComponent("v9"))
            XCTAssertTrue(v9Controller.loadProjectFile(url: v9FixtureURL))
            let words = v9Controller.transcriptWordsFromCore(lane: "recording")
            XCTAssertFalse(words.isEmpty, "S03 expects real words from v9 transcripts fixture")
            let firstWord = words[0]
            v9Controller.seek(to: firstWord.timelineStartSec)
            XCTAssertEqual(v9Controller.timelineSec, firstWord.timelineStartSec, accuracy: 0.01)

            // Non-destructive word trim span + inline edit + revert via Rust `os_app_transcript_*`
            let trimsBefore = v9Controller.document.timeline.trimRanges.count
            v9Controller.toggleTranscriptTrimSpanCore(
                assetId: firstWord.assetId,
                startSec: firstWord.timelineStartSec,
                endSec: firstWord.timelineEndSec,
                reason: "S03 word cut"
            )
            XCTAssertGreaterThan(v9Controller.document.timeline.trimRanges.count, trimsBefore)

            v9Controller.setTranscriptWordCore(assetId: firstWord.assetId, wordId: firstWord.wordId, text: "OpenScreenPro")
            let editedWords = v9Controller.transcriptWordsFromCore(lane: "recording")
            XCTAssertTrue(editedWords.contains(where: { $0.text == "OpenScreenPro" }))

            v9Controller.revertTranscriptWordCore(assetId: firstWord.assetId, wordId: firstWord.wordId)
            let revertedWords = v9Controller.transcriptWordsFromCore(lane: "recording")
            XCTAssertEqual(revertedWords.first(where: { $0.wordId == firstWord.wordId })?.text, firstWord.text)

            _ = v9Controller.cutTranscriptFillersCore()
            _ = v9Controller.cutTranscriptSilencesCore(minGapSec: 0.8)
        }

        // S04: Record Mode — Switch to Record, source selection, countdown toggle, audio toggles, cancel back to Edit
        controller.mode = .rec
        XCTAssertEqual(controller.mode, .rec)
        let capture = NativeScreenCaptureManager.shared
        let prevMic = capture.captureMicrophone
        capture.captureMicrophone = !prevMic
        XCTAssertEqual(capture.captureMicrophone, !prevMic)
        capture.captureMicrophone = prevMic
        controller.mode = .edit
        XCTAssertEqual(controller.mode, .edit)

        // S05: Timeline — Zoom/Annotation/Speed/Trim selection panes, move/resize, shortcuts & Undo/Redo
        let zoomCount0 = controller.document.zoomRanges.count
        controller.addZoomRegion(at: 1.5, durationSec: 2.0, depth: 2)
        XCTAssertEqual(controller.document.zoomRanges.count, zoomCount0 + 1)
        let zId = controller.document.zoomRanges.last!.id
        controller.selection = .zoom(id: zId)
        controller.moveZoomRegion(id: zId, newStartMs: 2_500)
        XCTAssertEqual(controller.document.zoomRanges.last?.startMs ?? 0, 2_500, accuracy: 0.1)

        let annCount0 = controller.document.annotations.count
        controller.addAnnotation(type: .text, at: 3.0, durationSec: 2.0)
        XCTAssertEqual(controller.document.annotations.count, annCount0 + 1)

        let spdCount0 = controller.document.timeline.speedRanges.count
        controller.addSpeedRange(at: 4.0, durationSec: 2.0, speed: 1.75)
        XCTAssertEqual(controller.document.timeline.speedRanges.count, spdCount0 + 1)

        controller.undo()
        XCTAssertEqual(controller.document.timeline.speedRanges.count, spdCount0)
        controller.redo()
        XCTAssertEqual(controller.document.timeline.speedRanges.count, spdCount0 + 1)

        // S06: Edit Clip Modal — Crop + Source trim + 180 rotation Apply & Undo
        if let firstClip = controller.document.timeline.clips.first {
            let crop = AxcutClipCropRegionModel(x: 0.1, y: 0.1, width: 0.8, height: 0.8)
            controller.updateClipEdit(
                clipId: firstClip.id,
                sourceStartSec: 1.0,
                sourceEndSec: 5.0,
                cropRegion: crop,
                rotation: 180
            )
            let updated = controller.document.timeline.clips.first(where: { $0.id == firstClip.id })
            XCTAssertEqual(updated?.sourceStartSec ?? 0, 1.0, accuracy: 0.01)
            XCTAssertEqual(updated?.rotation, 180)
            XCTAssertEqual(updated?.cropRegion?.width ?? 0, 0.8, accuracy: 0.01)

            controller.undo()
            let undone = controller.document.timeline.clips.first(where: { $0.id == firstClip.id })
            XCTAssertNil(undone?.rotation)
        }
    }

    @MainActor
    func testS07ToS12PresetsMediaChromeAiSettingsChatAudioCursorExportAndOverlays() async throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_m4_s07_s12_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let store = InMemorySecretStore()
        let services = AppServicesStore(configDir: tmpDir, secretStore: store)
        let controller = AppDocumentController(
            document: AppDocumentController.makeSampleDemoDocument(),
            projectsDirectory: tmpDir.appendingPathComponent("projects")
        )

        // S07: Style Presets Popover — Create, apply, set default, rename, delete
        let created = services.createStylePreset(
            name: "M4 Neon Look",
            appearance: StylePresetAppearanceDTO(paddingPct: 35)
        )
        XCTAssertNotNil(created)
        if let preset = created {
            controller.applyStylePreset(preset)
            XCTAssertEqual(controller.activeStylePresetId, preset.id)
            services.setDefaultStylePreset(id: preset.id)
            XCTAssertTrue(services.stylePresets.first(where: { $0.id == preset.id })?.defaultForNew == true)
            services.deleteStylePreset(id: preset.id)
            XCTAssertFalse(services.stylePresets.contains(where: { $0.id == preset.id }))
        }

        // S08: Media Mode — Switch to Media & import clip directly onto timeline
        controller.mode = .media
        XCTAssertEqual(controller.mode, .media)
        let clipsBefore = controller.document.timeline.clips.count
        let source = try XCTUnwrap(controller.document.assets.first)
        XCTAssertTrue(controller.appendVideoAsset(source.id))
        XCTAssertEqual(controller.document.timeline.clips.count, clipsBefore + 1)
        XCTAssertEqual(controller.document.timeline.clips.last?.assetId, source.id)

        // S09: App Chrome & Utility Modals — Light/Dark theme tokens, 18 locales, recordings scan, shortcuts rebind/reset
        services.darkMode = false
        XCTAssertFalse(services.palette.isDark)
        services.darkMode = true
        XCTAssertTrue(services.palette.isDark)
        let i18n = LocalizationManager(locale: "en")
        i18n.currentLocale = "de"
        XCTAssertEqual(i18n.currentLocale, "de")
        services.refreshRecordings()
        services.rebindShortcut(action: .addTrim, binding: ShortcutBindingDTO(vk: 0x4B, ctrl: true, shift: true, alt: false))
        XCTAssertEqual(services.shortcuts.binding(for: .addTrim)?.macOSKeycap, "Cmd + Shift + K")
        services.resetShortcuts()

        // S10: AI Settings Modal — ACP Harness config, fal.ai key in Voice/Lip-Sync, transcription toggle, Live MCP loopback HTTP server
        let settingsVM = SettingsViewModel(secretStore: store, services: services, environment: [:])
        settingsVM.falKeyInput = "fal-m4-verify-key"
        settingsVM.saveFalKey()
        XCTAssertTrue(settingsVM.hasFalKey)
        services.acpConfig.harnessId = "opencode"
        services.acpConfig.useFalWithOpencode = true
        services.saveAcpConfig()
        services.refreshAcpDetectionSync()
        XCTAssertEqual(services.acpDetection?.hasFalKey, true)

        services.settings.mcpSettings = McpSettingsDTO(enabled: true, port: 0, allowEdits: true)
        let mcp = services.applyMcpSettings()
        XCTAssertTrue(mcp.running)
        XCTAssertTrue(mcp.url.hasPrefix("http://127.0.0.1:"))
        XCTAssertFalse(mcp.token.isEmpty)
        services.stopMcpServer()

        // S11: Left ACP Chat Panel — Dock toggle, multi-session creation, switching, project isolation
        controller.chatOpen = true
        XCTAssertTrue(controller.chatOpen)
        services.openAcpProject(id: "proj_a")
        let sessions0 = services.chatStore.sessions.count
        services.createNewAcpSession()
        XCTAssertGreaterThanOrEqual(services.chatStore.sessions.count, sessions0)
        _ = services.acpChat.beginUserPrompt("Add a zoom here")
        services.acpChat.apply(event: .textDelta(text: "Done."))
        services.acpChat.apply(event: .turnComplete(stopReason: "end_turn"))
        services.persistActiveAcpSession()

        // Each project keeps its own conversations.
        services.openAcpProject(id: "proj_b")
        XCTAssertTrue(services.acpChat.turns.isEmpty)
        services.openAcpProject(id: "proj_a")
        XCTAssertEqual(services.acpChat.turns.first?.text, "Add a zoom here")

        // Copy and paste a timeline region.
        controller.selection = controller.document.zoomRanges.first.map { .zoom(id: $0.id) }
        XCTAssertTrue(controller.copySelection())
        let zooms = controller.document.zoomRanges.count
        XCTAssertTrue(controller.pasteRegion())
        XCTAssertGreaterThan(controller.document.zoomRanges.count, zooms)

        // Duplicate a region half a second later, and a clip right after itself.
        let firstZoom = try XCTUnwrap(controller.document.zoomRanges.first)
        controller.selection = .zoom(id: firstZoom.id)
        XCTAssertTrue(controller.duplicateSelection())
        XCTAssertNotEqual(controller.selection, .zoom(id: firstZoom.id))
        XCTAssertTrue(controller.document.zoomRanges.contains { $0.startMs == firstZoom.startMs + 500 })
        let clips = controller.document.timeline.clips
        controller.selection = .clip(id: clips[0].id)
        XCTAssertTrue(controller.duplicateSelection())
        XCTAssertEqual(controller.document.timeline.clips.count, clips.count + 1)
        XCTAssertEqual(controller.selection, .clip(id: controller.document.timeline.clips[1].id))
        controller.selection = nil
        XCTAssertFalse(controller.duplicateSelection())

        // S12: Audio (incl. T-002 Voice & TTS / Voice Enhance), Cursor & Export Modal plan summary
        controller.selectedFacet = .audio
        services.settings.ttsAudioConfig.ttsProvider = TTSProviderKind.gemini.rawValue
        services.settings.ttsAudioConfig.ttsVoice = "Kore"
        services.settings.ttsAudioConfig.voiceEnhanceEnabled = true
        services.saveSettings()
        controller.addAudioTrack(kind: .voiceover, label: "AI Voiceover (Gemini TTS)", path: tmpDir.appendingPathComponent("tts.wav").path)
        XCTAssertTrue(controller.document.audioTracks.contains(where: { $0.label.contains("AI Voiceover") }))

        controller.selectedFacet = .cursor
        controller.composition.editableCursorEnabled = true
        controller.composition.cursorScale = 2.2
        let mp4Plan = controller.buildExportPlan(format: .mp4, quality: .high, width: 1920, height: 1080, fps: 60.0, outputPath: tmpDir.appendingPathComponent("s12.mp4").path)
        let gifPlan = controller.buildExportPlan(format: .gif, quality: .high, width: 1280, height: 720, fps: 15.0, outputPath: tmpDir.appendingPathComponent("s12.gif").path)
        XCTAssertNotNil(mp4Plan)
        XCTAssertNotNil(gifPlan)

        // Floating Camera Preview sizes (`160 / 224 / 320`) + click-through `3->2->1` Countdown (`Escape` cancel)
        let camPreview = FloatingCameraPreviewController.shared
        camPreview.setSize(160)
        XCTAssertEqual(camPreview.bubbleSize, 160)
        camPreview.cycleSize()
        XCTAssertEqual(camPreview.bubbleSize, 224)
        camPreview.cycleSize()
        XCTAssertEqual(camPreview.bubbleSize, 320)
        camPreview.cycleSize()
        XCTAssertEqual(camPreview.bubbleSize, 160)

        var countdownCompleted = false
        CountdownOverlayController.shared.startCountdown(seconds: 3) {
            countdownCompleted = true
        }
        CountdownOverlayController.shared.cancel()
        XCTAssertFalse(countdownCompleted, "Canceling countdown (Escape) must prevent recording start")
    }

    @MainActor
    func testOfficialBrandAssetsCanonicalCursorCatalogAndPersistenceRoundTrip() throws {
        // 1. Official brand mark and tray icons resolve cleanly from bundled/repo assets
        let brand = BundledAssetLoader.shared.brandMarkImage()
        XCTAssertNotNil(brand, "openscreen-mark.png must resolve cleanly")

        let idleTray = BundledAssetLoader.shared.trayIconImage(isRecording: false)
        XCTAssertNotNil(idleTray, "trayTemplate.png must resolve cleanly")
        XCTAssertEqual(idleTray?.isTemplate, true)
        XCTAssertEqual(idleTray?.size, NSSize(width: 16, height: 16))

        let recTray = BundledAssetLoader.shared.trayIconImage(isRecording: true)
        XCTAssertNotNil(recTray, "rec-button.png must resolve cleanly")
        XCTAssertEqual(recTray?.isTemplate, false)

        // 1b. Unified native brand green (#009C65) across Swift fallbacks and Rust theme SSOT
        for (label, color) in [
            ("brandGreen", ResolvedThemePalette.brandGreen),
            ("rustDark.brand", ResolvedThemePalette.loadFromRust(darkMode: true).brand),
            ("rustLight.brand", ResolvedThemePalette.loadFromRust(darkMode: false).brand),
            ("tokensDark.brand", OpenScreenThemeTokens.dark.brand),
            ("tokensLight.brand", OpenScreenThemeTokens.light.brand),
        ] {
            let srgb = NSColor(color).usingColorSpace(.sRGB)
            XCTAssertNotNil(srgb, "\(label) must convert to sRGB")
            XCTAssertEqual(Int(round((srgb?.redComponent ?? -1) * 255)), 0x00, "\(label) R mismatch")
            XCTAssertEqual(Int(round((srgb?.greenComponent ?? -1) * 255)), 0x9c, "\(label) G mismatch")
            XCTAssertEqual(Int(round((srgb?.blueComponent ?? -1) * 255)), 0x65, "\(label) B mismatch")
        }

        // 2. Canonical 8 cursor themes come from Rust CURSOR_THEME_IDS with real PNG sprites
        let catalog = CursorAssetCatalog.shared
        let expectedIds = [
            "default", "studio-ink", "prism-glow", "pop-coral",
            "pixel-candy", "star-sprout", "glass-lens", "touch",
        ]
        XCTAssertEqual(catalog.themes.map(\.id), expectedIds)
        for id in expectedIds {
            let sprite = catalog.sprite(theme: id, state: "arrow")
            XCTAssertNotNil(sprite, "Missing sprite for canonical cursor theme \(id)")
            let expectedSuffix = (id == "touch") ? "disk.png" : "arrow.png"
            XCTAssertTrue(
                sprite!.path.hasSuffix(expectedSuffix),
                "Expected \(id) sprite to end with \(expectedSuffix), got \(sprite!.path)"
            )
            if id == "touch" {
                XCTAssertEqual(sprite!.hotspotX, 0.5, accuracy: 0.001)
                XCTAssertEqual(sprite!.hotspotY, 0.5, accuracy: 0.001)
            }
        }
        XCTAssertEqual(catalog.normalizedThemeId("macos"), "default")
        XCTAssertEqual(catalog.normalizedThemeId("studio-ink"), "studio-ink")
        XCTAssertEqual(catalog.normalizedThemeId("touch"), "touch")

        // 3. Composition, cursor & audio mute changes persist to legacyEditor -> save -> reopen & buildSceneJSON
        let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent("os_persist_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument(), projectsDirectory: tmpDir)
        let projectURL = tmpDir.appendingPathComponent("roundtrip.openscreen")
        controller.currentProjectURL = projectURL

        controller.composition.cursorTheme = "prism-glow"
        controller.composition.cursorAutoHide = true
        controller.composition.cursorScale = 4.25
        controller.composition.cursorSmoothing = 0.55
        controller.composition.cursorMotionBlur = 0.70
        controller.composition.cursor3D = true
        controller.composition.cursorClickBounce = 2.0
        controller.composition.clickImpact = true
        controller.composition.cursorClickSound = true
        controller.composition.cursorClickSoundGainDb = -6.0
        controller.composition.cursorAsArrow = ["text"]
        controller.muteRecording = true
        controller.saveProject()

        let sceneJSON = controller.buildSceneJSON()
        XCTAssertNotNil(sceneJSON)
        XCTAssertTrue(sceneJSON?.contains("\"prism-glow\"") == true)
        XCTAssertTrue(sceneJSON?.contains("\"autoHide\":true") == true)

        let reopened = AppDocumentController(projectsDirectory: tmpDir)
        XCTAssertTrue(reopened.loadProjectFile(url: projectURL))
        XCTAssertEqual(reopened.composition.cursorTheme, "prism-glow")
        XCTAssertTrue(reopened.composition.cursorAutoHide)
        XCTAssertEqual(reopened.composition.cursorScale, 4.25, accuracy: 0.01)
        XCTAssertEqual(reopened.composition.cursorSmoothing, 0.55, accuracy: 0.01)
        XCTAssertEqual(reopened.composition.cursorMotionBlur, 0.70, accuracy: 0.01)
        XCTAssertTrue(reopened.composition.cursor3D)
        XCTAssertEqual(reopened.composition.cursorClickBounce, 2.0, accuracy: 0.01)
        XCTAssertTrue(reopened.composition.clickImpact)
        XCTAssertTrue(reopened.composition.cursorClickSound)
        XCTAssertEqual(reopened.composition.cursorClickSoundGainDb, -6.0, accuracy: 0.01)
        XCTAssertEqual(reopened.composition.cursorAsArrow, ["text"])
        XCTAssertTrue(reopened.muteRecording)

        // 4. Multi-track mixer plan respects recordingMuted while keeping voiceover audible
        reopened.addAudioTrack(kind: .voiceover, label: "Legacy Voiceover", path: tmpDir.appendingPathComponent("vo.wav").path, durationSec: 3.0)
        reopened.seek(to: 0.5)
        XCTAssertEqual(reopened.latestAudioPlan?.primaryMuted, true)
        XCTAssertEqual(reopened.latestAudioPlan?.primaryAssetId, "asset_screen_1")
        XCTAssertEqual(reopened.latestAudioPlan?.tracks.count, 1)
        XCTAssertEqual(LiveAudioEngine.shared.primaryMutedApplied, true)
        XCTAssertEqual(LiveAudioEngine.shared.trackStates.count, 1)
    }

    @MainActor
    func testFalKeySharedWithAcpOpenCodeAndCredentialsRevision() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_fal_ux_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let store = InMemorySecretStore()
        let services = AppServicesStore(configDir: tmpDir, secretStore: store, environment: [:])
        let settingsVM = SettingsViewModel(secretStore: store, services: services, environment: [:])
        let initialRev = services.credentialsRevision

        XCTAssertFalse(services.hasFalApiKey)
        XCTAssertFalse(settingsVM.hasFalKey)
        XCTAssertTrue(AcpWizardHelper.shouldShowFalKeyMissingHint(useFalWithOpencode: true, hasFalKey: services.hasFalApiKey))

        // Saving a fal.ai key in Voice, Lip-Sync & Translation updates credentialsRevision & OpenCode fal detection
        settingsVM.falKeyInput = "fal-voice-shared-9999"
        settingsVM.saveFalKey()
        XCTAssertEqual(services.credentialsRevision, initialRev + 1)
        XCTAssertTrue(settingsVM.hasFalKey)
        XCTAssertTrue(services.hasFalApiKey)
        XCTAssertFalse(AcpWizardHelper.shouldShowFalKeyMissingHint(useFalWithOpencode: true, hasFalKey: services.hasFalApiKey))

        // Removing the fal key increments credentialsRevision and clears fal availability
        let revBeforeRemove = services.credentialsRevision
        settingsVM.removeFalKey()
        XCTAssertEqual(services.credentialsRevision, revBeforeRemove + 1)
        XCTAssertFalse(services.hasFalApiKey)
        XCTAssertFalse(settingsVM.hasFalKey)

        // Legacy `openscreen.tts.fal` fallback and `FAL_KEY` env check are both recognized.
        try store.setSecret(account: OpenScreenSecretAccounts.legacyTtsFal, value: "fal-legacy-1234")
        XCTAssertTrue(services.hasFalApiKey)
        try store.deleteSecret(account: OpenScreenSecretAccounts.legacyTtsFal)
        XCTAssertFalse(services.hasFalApiKey)

        let envServices = AppServicesStore(
            configDir: tmpDir,
            secretStore: store,
            environment: ["FAL_KEY": "fal-env-key-5678"]
        )
        XCTAssertTrue(envServices.hasFalApiKey)
    }

    @MainActor
    func testChantierEChromaKeyTouchTrailTransportClockSilencesAndExportCredit() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_chantier_e_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        // 1. Chroma key (#1321) + Touch cursor drag trail (#1417) roundtrip through save/load & Scene JSON
        let controller = AppDocumentController(
            document: AppDocumentController.makeSampleDemoDocument(),
            projectsDirectory: tmpDir
        )
        let projectURL = tmpDir.appendingPathComponent("chantier_e.openscreen")
        controller.currentProjectURL = projectURL

        controller.mutateComposition { comp in
            comp.webcamBackgroundMode = "Transparent"
            comp.webcamKeyingMethod = "chromakey"
            comp.webcamChromaKeyColor = "#0000FF"
            comp.webcamChromaKeySimilarity = 0.52
            comp.cursorTheme = "touch"
            comp.cursorTouchTrail = true
        }
        controller.saveProject()

        let reopened = AppDocumentController(projectsDirectory: tmpDir)
        XCTAssertTrue(reopened.loadProjectFile(url: projectURL))
        XCTAssertEqual(reopened.composition.webcamBackgroundMode, "Transparent")
        XCTAssertEqual(reopened.composition.webcamKeyingMethod, "chromakey")
        XCTAssertEqual(reopened.composition.webcamChromaKeyColor, "#0000FF")
        XCTAssertEqual(reopened.composition.webcamChromaKeySimilarity, 0.52, accuracy: 0.005)
        XCTAssertEqual(reopened.composition.cursorTheme, "touch")
        XCTAssertTrue(reopened.composition.cursorTouchTrail)

        let sceneJSON = try XCTUnwrap(reopened.buildSceneJSON())
        XCTAssertTrue(sceneJSON.contains("\"touch\""))
        XCTAssertTrue(sceneJSON.contains("\"touchTrail\":true"))

        // 2. Transport clock toggle (#1806) persists & shifts readout when trim cuts shorten output time
        let services = AppServicesStore(configDir: tmpDir, secretStore: InMemorySecretStore(), environment: [:])
        XCTAssertEqual(services.transportClockMode, .timeline)
        reopened.addTrimRange(startSec: 1.0, endSec: 3.0)
        let rawReadout = reopened.transportClockReadout(rawSec: 4.0, mode: .timeline)
        let outReadout = reopened.transportClockReadout(rawSec: 4.0, mode: .output)
        XCTAssertEqual(rawReadout.shownCurrentSec, 4.0, accuracy: 0.05)
        XCTAssertEqual(outReadout.shownCurrentSec, 2.0, accuracy: 0.05)
        XCTAssertLessThan(outReadout.shownTotalSec, rawReadout.shownTotalSec)

        services.toggleTransportClockMode()
        XCTAssertEqual(services.transportClockMode, .output)
        let reloadedSettings = try OpenScreenAppServices.loadSettings(configDir: tmpDir)
        XCTAssertEqual(reloadedSettings.transportClock, .output)

        // 3. Remove all transcript silences in 1 atomic Undo step (#1807)
        let transcriptJSON = """
        {
          "schemaVersion": 9,
          "project": { "id": "p_sil", "title": "Silences", "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z" },
          "assets": [{ "id": "a1", "kind": "video", "label": "Screen", "originalPath": "/tmp/s.mp4", "durationSec": 10.0 }],
          "transcripts": [{
            "assetId": "a1",
            "language": "en",
            "segments": [
              { "id": "s1", "kind": "speech", "startSec": 0.0, "endSec": 1.0, "text": "hello", "wordIds": ["w1"] },
              { "id": "s2", "kind": "silence", "startSec": 1.0, "endSec": 3.5, "text": "", "wordIds": [] },
              { "id": "s3", "kind": "speech", "startSec": 3.5, "endSec": 4.5, "text": "world", "wordIds": ["w2"] },
              { "id": "s4", "kind": "silence", "startSec": 4.5, "endSec": 7.0, "text": "", "wordIds": [] },
              { "id": "s5", "kind": "speech", "startSec": 7.0, "endSec": 8.0, "text": "done", "wordIds": ["w3"] }
            ],
            "words": [
              { "id": "w1", "segmentId": "s1", "startSec": 0.1, "endSec": 0.9, "text": "hello", "source": "asr" },
              { "id": "w2", "segmentId": "s3", "startSec": 3.6, "endSec": 4.4, "text": "world", "source": "asr" },
              { "id": "w3", "segmentId": "s5", "startSec": 7.1, "endSec": 7.9, "text": "done", "source": "asr" }
            ]
          }],
          "timeline": {
            "clips": [{ "id": "c1", "assetId": "a1", "sourceStartSec": 0.0, "sourceEndSec": 10.0, "timelineStartSec": 0.0, "timelineEndSec": 10.0, "wordRefs": [], "origin": "system", "reason": "Screen" }],
            "gaps": [], "trimRanges": [], "muteRanges": [], "speedRanges": [], "captionRanges": []
          },
          "annotations": [], "zoomRanges": [], "audioTracks": []
        }
        """
        let decodedTr = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(transcriptJSON.utf8))
        let trController = AppDocumentController(document: decodedTr, projectsDirectory: tmpDir)
        let initialSilenceCount = trController.transcriptSilenceCount
        XCTAssertGreaterThanOrEqual(initialSilenceCount, 2)
        let removedCount = trController.removeAllTranscriptSilences()
        XCTAssertEqual(removedCount, initialSilenceCount)
        XCTAssertEqual(trController.transcriptSilenceCount, 0)
        XCTAssertGreaterThanOrEqual(trController.document.timeline.trimRanges.count, 2)
        trController.undo()
        XCTAssertEqual(trController.document.timeline.trimRanges.count, 0)
        XCTAssertEqual(trController.transcriptSilenceCount, initialSilenceCount)

        // 4. Made with OpenScreen credit (#1702) NEVER mutates controller.document
        let annsBefore = reopened.document.annotations.count
        let creditClone = try XCTUnwrap(reopened.currentCoreDocument).clonedWithMadeWithCredit()
        let creditScene = try creditClone.buildSceneJSON(width: 1920, height: 1080, fps: 60)
        XCTAssertTrue(creditScene.contains("OpenScreen"))
        XCTAssertEqual(reopened.document.annotations.count, annsBefore)

        // 5. File actions (#1817): copy path to custom pasteboard + saveRawCopy + latestRecordingPath
        let pb = NSPasteboard.withUniqueName()
        defer { pb.releaseGlobally() }
        XCTAssertTrue(NativeFileActions.copyFilePath("/tmp/recording.mp4", pasteboard: pb, services: services))
        XCTAssertEqual(pb.string(forType: .string), "/tmp/recording.mp4")

        let srcFile = tmpDir.appendingPathComponent("orig.mp4")
        let dstFile = tmpDir.appendingPathComponent("copy.mp4")
        try Data([1, 2, 3, 4, 5]).write(to: srcFile)
        try OpenScreenAppServices.saveRawCopy(from: srcFile.path, to: dstFile.path)
        XCTAssertEqual(try Data(contentsOf: dstFile), Data([1, 2, 3, 4, 5]))
        let latest = try OpenScreenAppServices.latestRecordingPath(in: tmpDir)
        XCTAssertNotNil(latest)
    }
}

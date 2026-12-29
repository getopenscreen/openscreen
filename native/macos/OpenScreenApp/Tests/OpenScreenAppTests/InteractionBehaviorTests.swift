import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import XCTest
@testable import OpenScreenAppKit

@MainActor
final class InteractionBehaviorTests: XCTestCase {
    /// Every sound has a level line: gestures, stretch mute/lower/restore, Audio tab, and undo.
    func testLevelLineGesturesEditTheClipAndTheAudioTabShowsItsVolume() throws {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let clipId = try XCTUnwrap(controller.document.timeline.clips.first?.id)
        controller.mode = .edit
        controller.selection = .clip(id: clipId)
        controller.selectedFacet = .audio
        XCTAssertEqual(controller.clipSoundPanel, clipId)

        let lanes = { () -> [LevelLane] in
            let answer = controller.askLevels("lanes", [
                "id": clipId, "rect": ["x": 0.0, "y": 0.0, "width": 1000.0, "height": 100.0],
                "others": false, "showing": [0.0, 1.0],
            ])
            return (answer as? [Any] ?? []).compactMap { LevelLane($0) }
        }
        let lane = try XCTUnwrap(lanes().first)
        XCTAssertEqual(lane.rings(hovered: true).count, 2)
        XCTAssertEqual(lane.rings(hovered: false).count, 0)
        // Pressing on the top strip returns nil so the clip keeps its drag/click strip.
        XCTAssertNil(controller.askLevels("press", ["lane": lane.raw, "x": 500.0, "y": 8.0]) as? [String: Any])

        // Dragging the line lowers the clip, and undo restores it.
        var held = try XCTUnwrap(
            controller.askLevels("press", ["lane": lane.raw, "x": 500.0, "y": 59.0]) as? [String: Any])
        held = try XCTUnwrap(
            controller.askLevels("move", ["drag": held["drag"] as Any, "x": 520.0, "y": 90.0]) as? [String: Any])
        let edit = try XCTUnwrap(controller.askLevels("release", ["drag": held["drag"] as Any]) as? [String: Any])
        XCTAssertNotNil(controller.applyCoreCommand(edit))
        XCTAssertNotNil(controller.document.timeline.clips.first?.sound)
        controller.undo()

        // Dragging beside the line selects a stretch; MuteStretch mutes only that stretch.
        let fresh = try XCTUnwrap(lanes().first)
        var sHeld = try XCTUnwrap(
            controller.askLevels("press", ["lane": fresh.raw, "x": 400.0, "y": 24.0]) as? [String: Any])
        sHeld = try XCTUnwrap(
            controller.askLevels("move", ["drag": sHeld["drag"] as Any, "x": 600.0, "y": 24.0]) as? [String: Any])
        let stretch = try XCTUnwrap(LevelStretchSelection(raw: sHeld["stretch"]))
        XCTAssertTrue(stretch.matchesCard(id: clipId, isClip: true))
        let muteCmd = try XCTUnwrap(
            controller.askLevels("edit", ["lane": fresh.raw, "edit": ["edit": "muteStretch", "secs": stretch.secs]]) as? [String: Any]
        )
        XCTAssertNotNil(controller.applyCoreCommand(muteCmd))
        let afterMute = try XCTUnwrap(lanes().first)
        XCTAssertGreaterThan(afterMute.rings(hovered: false).count, 0)
        controller.undo()

        // Open-ring segment clipping leaves the inside of each ring empty.
        let segments = LevelLane.segmentsOutsideRings(
            [CGPoint(x: 0, y: 5), CGPoint(x: 20, y: 5), CGPoint(x: 40, y: 5)],
            rings: [(CGPoint(x: 0, y: 5), 4), (CGPoint(x: 20, y: 5), 6)]
        )
        XCTAssertEqual(segments.count, 2)
        XCTAssertEqual(segments[0].0.x, 4, accuracy: 0.001)
        XCTAssertEqual(segments[0].1.x, 14, accuracy: 0.001)
        XCTAssertEqual(segments[1].0.x, 26, accuracy: 0.001)
        XCTAssertEqual(segments[1].1.x, 40, accuracy: 0.001)

        // Distant rings collinear with an earlier segment must never draw backwards segments.
        let collinear = LevelLane.segmentsOutsideRings(
            [CGPoint(x: 0, y: 34), CGPoint(x: 105, y: 34), CGPoint(x: 200, y: 48), CGPoint(x: 607, y: 36), CGPoint(x: 970, y: 34)],
            rings: [(CGPoint(x: 105, y: 34), 4), (CGPoint(x: 200, y: 48), 4), (CGPoint(x: 607, y: 36), 4), (CGPoint(x: 970, y: 34), 4)]
        )
        XCTAssertEqual(collinear.count, 4)
        XCTAssertTrue(collinear.allSatisfy { $0.0.x < $0.1.x })
        XCTAssertEqual(collinear[0].0.x, 0, accuracy: 0.001)
        XCTAssertEqual(collinear[0].1.x, 101, accuracy: 0.001)

        controller.setClipGain(clipId, curve: "voice", gainDb: -6)
        XCTAssertEqual(try XCTUnwrap(controller.clipVolumes(clipId).first).gainDb, -6, accuracy: 0.001)
        controller.toggleClipMute(clipId, volume: try XCTUnwrap(controller.clipVolumes(clipId).first))
        XCTAssertEqual(lanes().first?.muted, true)
    }

    func testLevelLinesContextMenuResolvesVolumeMenuWithoutHoverAfterResizeAndFallsBackCleanly() throws {
        _ = NSApplication.shared
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let i18n = LocalizationManager(locale: "en")
        let clipId = try XCTUnwrap(controller.document.timeline.clips.first?.id)
        controller.mode = .edit

        let fallbackMenuBuilder: @MainActor () -> NSMenu = {
            LevelNativeMenuItem.buildMenu(items: [
                LevelNativeMenuItem(title: "Edit clip…") {},
                LevelNativeMenuItem(title: "Duplicate") {},
                LevelNativeMenuItem(title: "Remove clip", isDestructive: true) {},
            ])
        }

        // Host AnchorNSView inside an offscreen NSWindow matching a 1000×100 clip card.
        // In unflipped AppKit window coords (origin bottom-left):
        // - Top strip is window y in [82, 100] (card top-down y in [0, 18], since clipGrip(100) == 18).
        // - AnchorNSView covers the volume curve zone at (0, 0, 1000, 82) (card top-down y in [18, 100]).
        let initialCardSize = CGSize(width: 1000, height: 100)
        let initialGrip = LevelLane.clipGrip(initialCardSize.height)
        XCTAssertEqual(initialGrip, 18.0, accuracy: 0.001)

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: initialCardSize.width, height: initialCardSize.height),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.alphaValue = 0
        window.isReleasedWhenClosed = false
        let container = NSView(frame: NSRect(origin: .zero, size: initialCardSize))
        let anchorView = LevelContextClickAnchor.AnchorNSView(
            frame: NSRect(x: 0, y: 0, width: initialCardSize.width, height: initialCardSize.height - initialGrip)
        )
        container.addSubview(anchorView)
        window.contentView = container
        window.orderBack(nil)
        defer {
            window.orderOut(nil)
        }

        // AnchorNSView must never interfere with SwiftUI DragGesture / hover / cursor hit-testing.
        XCTAssertNil(anchorView.hitTest(NSPoint(x: 200, y: 40)))

        func makeSnapshot(
            size: CGSize,
            showing: ClosedRange<Double>,
            interactive: Bool = true,
            isOverlayActive: Bool = false,
            isClip: Bool = true,
            id: String = clipId,
            trimInset: CGFloat = 0
        ) -> LevelContextSnapshot {
            let grip = isClip ? LevelLane.clipGrip(size.height) : LevelLane.trackGrip
            return LevelContextSnapshot(
                controller: controller,
                narration: controller.narration,
                i18n: i18n,
                id: id,
                isClip: isClip,
                size: size,
                showing: showing,
                interactive: interactive,
                isOverlayActive: isOverlayActive,
                isDragging: false,
                gripHeight: grip,
                trimInset: trimInset,
                buildFallbackContextMenu: fallbackMenuBuilder,
                onMenuOpenChanged: { _ in },
                publishHelp: { _ in }
            )
        }

        let coordinator = LevelContextClickAnchor.Coordinator(
            snapshot: makeSnapshot(size: initialCardSize, showing: 0.0...1.0)
        )
        coordinator.attach(to: anchorView)
        defer { coordinator.detach() }

        // 1. Right-click inside the volume curve zone WITHOUT prior hover resolves the Volume menu.
        let volumeWinPt = NSPoint(x: 500, y: 40)
        let rclick = try XCTUnwrap(
            coordinator.resolveContextMenu(
                windowPoint: volumeWinPt,
                eventWindow: window,
                eventType: .rightMouseDown,
                modifierFlags: []
            )
        )
        guard case let .volume(volMenu) = rclick.resolution else {
            return XCTFail("Expected Volume menu for right-click in volume zone, got fallback")
        }
        let volTitles = volMenu.items.map(\.title)
        XCTAssertEqual(volTitles.first, "Volume, Clip sound")
        XCTAssertTrue(volTitles.contains("Select a part to mute"), "Got: \(volTitles)")
        XCTAssertTrue(volTitles.contains("Add a volume point here"), "Got: \(volTitles)")

        // 2. macOS Control+Click (.leftMouseDown + .control) inside volume zone ALSO resolves Volume menu.
        let ctrlClick = try XCTUnwrap(
            coordinator.resolveContextMenu(
                windowPoint: volumeWinPt,
                eventWindow: window,
                eventType: .leftMouseDown,
                modifierFlags: [.control]
            )
        )
        guard case let .volume(ctrlVolMenu) = ctrlClick.resolution else {
            return XCTFail("Expected Volume menu for Ctrl+click in volume zone, got fallback")
        }
        XCTAssertEqual(ctrlVolMenu.items.first?.title, "Volume, Clip sound")

        // Plain left-click must never be intercepted by the context-click resolver.
        XCTAssertNil(
            coordinator.resolveContextMenu(
                windowPoint: volumeWinPt,
                eventWindow: window,
                eventType: .leftMouseDown,
                modifierFlags: []
            )
        )

        // 3. Top strip (y < clipGrip, i.e., window y = 92 > 82) must NOT hit the volume zone,
        // leaving SwiftUI's clipTopStrip Clip context menu untouched.
        let topStripWinPt = NSPoint(x: 500, y: 92)
        XCTAssertNil(
            coordinator.resolveContextMenu(
                windowPoint: topStripWinPt,
                eventWindow: window,
                eventType: .rightMouseDown,
                modifierFlags: []
            )
        )
        XCTAssertNil(
            coordinator.resolveContextMenu(
                windowPoint: topStripWinPt,
                eventWindow: window,
                eventType: .leftMouseDown,
                modifierFlags: [.control]
            )
        )

        // 4. Simulate opening Chat panel / resizing window / zooming & scrolling by updating the
        //    same Coordinator snapshot (as `updateNSView` does) and resizing `anchorView`.
        let resizedSize = CGSize(width: 600, height: 80)
        let resizedGrip = LevelLane.clipGrip(resizedSize.height)
        window.setContentSize(resizedSize)
        container.frame = NSRect(origin: .zero, size: resizedSize)
        anchorView.frame = NSRect(x: 0, y: 0, width: resizedSize.width, height: resizedSize.height - resizedGrip)
        coordinator.snapshot = makeSnapshot(size: resizedSize, showing: 0.2...0.8)

        let resizedVolPt = NSPoint(x: 300, y: 30)
        let resizedRes = try XCTUnwrap(
            coordinator.resolveContextMenu(
                windowPoint: resizedVolPt,
                eventWindow: window,
                eventType: .rightMouseDown,
                modifierFlags: []
            )
        )
        guard case let .volume(resizedVolMenu) = resizedRes.resolution else {
            return XCTFail("Expected Volume menu after resize and showing range update")
        }
        XCTAssertEqual(resizedVolMenu.items.first?.title, "Volume, Clip sound")
        // Verify retained NSMenuItem target invokes "Add a volume point here" cleanly.
        let addPointIdx = try XCTUnwrap(resizedVolMenu.items.firstIndex { $0.title == "Add a volume point here" })
        resizedVolMenu.performActionForItem(at: addPointIdx)
        XCTAssertNotNil(controller.document.timeline.clips.first?.sound)

        // Click outside the visible horizontally clipped slice (`x = 40 < 0.2 * 600 = 120`) passes through.
        XCTAssertNil(
            coordinator.resolveContextMenu(
                windowPoint: NSPoint(x: 40, y: 30),
                eventWindow: window,
                eventType: .rightMouseDown,
                modifierFlags: []
            )
        )

        // 5. Active in-window modal / top-bar menu overlay blocks timeline right-click interception.
        coordinator.snapshot = makeSnapshot(size: resizedSize, showing: 0.2...0.8, isOverlayActive: true)
        XCTAssertNil(
            coordinator.resolveContextMenu(
                windowPoint: resizedVolPt,
                eventWindow: window,
                eventType: .rightMouseDown,
                modifierFlags: []
            )
        )

        // 6. Muted curve outside speaker falls back cleanly to the native Clip context menu.
        coordinator.snapshot = makeSnapshot(size: resizedSize, showing: 0.0...1.0)
        let volume = try XCTUnwrap(controller.clipVolumes(clipId).first)
        controller.toggleClipMute(clipId, volume: volume)
        let mutedRes = try XCTUnwrap(
            coordinator.resolveContextMenu(
                windowPoint: NSPoint(x: 360, y: 30),
                eventWindow: window,
                eventType: .rightMouseDown,
                modifierFlags: []
            )
        )
        guard case let .fallback(clipMenu) = mutedRes.resolution else {
            return XCTFail("Expected fallback Clip menu on muted curve outside speaker")
        }
        XCTAssertEqual(clipMenu.items.map(\.title), ["Edit clip…", "Duplicate", "Remove clip"])
        controller.undo()

        // 7. Audio track preserves left/right trim handles (`LevelHitArea`) while resolving Volume menu in body.
        let assetId = try XCTUnwrap(controller.document.assets.first?.id)
        controller.mutate { doc in
            doc.audioTracks.append(AxcutAudioTrackModel(
                id: "track_bgm",
                startMs: 0,
                endMs: 6_000,
                assetId: assetId,
                kind: .music,
                durationSec: 6.0,
                offsetMs: 0,
                gainDb: 0.0,
                loopEnabled: false,
                fadeInMs: 0,
                fadeOutMs: 0,
                muted: false,
                label: "Intro Music",
                origin: .user
            ))
        }
        let trackSize = CGSize(width: 400, height: 34)
        let trackGrip = LevelLane.trackGrip
        window.setContentSize(trackSize)
        container.frame = NSRect(origin: .zero, size: trackSize)
        anchorView.frame = NSRect(x: 0, y: 0, width: trackSize.width, height: trackSize.height - trackGrip)
        coordinator.snapshot = makeSnapshot(
            size: trackSize,
            showing: 0.0...1.0,
            isClip: false,
            id: "track_bgm",
            trimInset: LevelLane.trackTrimMargin
        )

        let trackVolRes = try XCTUnwrap(
            coordinator.resolveContextMenu(
                windowPoint: NSPoint(x: 200, y: 12),
                eventWindow: window,
                eventType: .rightMouseDown,
                modifierFlags: []
            )
        )
        guard case let .volume(trackVolMenu) = trackVolRes.resolution else {
            return XCTFail("Expected Volume menu for audio track body")
        }
        XCTAssertEqual(trackVolMenu.items.first?.title, "Volume, Intro Music")

        // Left trim edge (`x = 3 < 8pt`, away from end keyframe) passes through to resize handle menu.
        XCTAssertNil(
            coordinator.resolveContextMenu(
                windowPoint: NSPoint(x: 3, y: 2),
                eventWindow: window,
                eventType: .rightMouseDown,
                modifierFlags: []
            )
        )
    }

    // MARK: - Helpers

    @MainActor
    private struct NarrationHarness {
        let controller: AppDocumentController
        let editor: NarrationModel
        let window: NSWindow
        let scrollView: NSScrollView
        let textView: NarrationTextView
        let palette: ResolvedThemePalette

        func tearDown() {
            editor.operation = nil
            window.makeFirstResponder(nil)
            window.orderOut(nil)
        }
    }

    private func makeNarrationHarness(
        document: AxcutDocumentModel? = nil,
        width: CGFloat = 460,
        height: CGFloat = 320,
        locale: String = "en",
        advanced: Bool = false,
        withCut: Bool = false
    ) -> NarrationHarness {
        _ = NSApplication.shared
        let resolvedDocument = document ?? AppDocumentController.makeSampleDemoDocument()
        let controller = AppDocumentController(document: resolvedDocument)
        if withCut { controller.addTrimRange(startSec: 0.4, endSec: 0.9) }
        let owner = controller.narration
        owner.reload(controller)
        if advanced {
            XCTAssertTrue(owner.openReview(store: InMemorySecretStore()), owner.notice ?? "")
            owner.beginAdvanced()
        }
        let editor = owner
        let palette = ResolvedThemePalette.loadFromRust(darkMode: true)

        let scrollView = NSTextView.scrollableTextView()
        scrollView.frame = NSRect(x: 0, y: 0, width: width, height: height)
        scrollView.drawsBackground = false
        scrollView.hasHorizontalScroller = false

        let textView = NarrationTextView(frame: scrollView.contentView.bounds)
        textView.reading = advanced
        textView.model = editor
        textView.localeCode = locale
        textView.isRichText = false
        textView.importsGraphics = false
        textView.drawsBackground = false
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.minSize = NSSize(width: 0, height: scrollView.contentSize.height)
        textView.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        textView.autoresizingMask = .width
        textView.textContainerInset = NSSize(
            width: NarrationTextView.TextLayout.textContainerInsetX,
            height: NarrationTextView.TextLayout.textContainerInsetY
        )
        textView.textContainer?.lineFragmentPadding = NarrationTextView.TextLayout.defaultLineFragmentPadding
        textView.textContainer?.widthTracksTextView = true
        textView.delegate = textView
        scrollView.documentView = textView
        editor.editor = textView

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: height),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.alphaValue = 0
        window.isReleasedWhenClosed = false
        window.contentView = scrollView
        window.orderBack(nil)
        window.makeFirstResponder(textView)

        textView.render(editor.sheet, palette: palette, force: true)
        forceDraw(textView)

        return NarrationHarness(
            controller: controller,
            editor: editor,
            window: window,
            scrollView: scrollView,
            textView: textView,
            palette: palette
        )
    }

    private func forceDraw(_ view: NSView) {
        view.layoutSubtreeIfNeeded()
        let bounds = view.bounds
        let width = max(1, Int(bounds.width.rounded()))
        let height = max(1, Int(bounds.height.rounded()))
        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: width,
            pixelsHigh: height,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else {
            return
        }
        rep.size = bounds.size
        view.cacheDisplay(in: bounds, to: rep)
    }

    private func makeKeyEvent(
        keyCode: UInt16,
        modifierFlags: NSEvent.ModifierFlags = [],
        characters: String = ""
    ) throws -> NSEvent {
        try XCTUnwrap(
            NSEvent.keyEvent(
                with: .keyDown,
                location: .zero,
                modifierFlags: modifierFlags,
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: 0,
                context: nil,
                characters: characters,
                charactersIgnoringModifiers: characters,
                isARepeat: false,
                keyCode: keyCode
            )
        )
    }

    private func makeMouseEvent(
        type: NSEvent.EventType,
        location: NSPoint,
        windowNumber: Int,
        timestamp: TimeInterval? = nil,
        clickCount: Int = 1
    ) throws -> NSEvent {
        try XCTUnwrap(
            NSEvent.mouseEvent(
                with: type,
                location: location,
                modifierFlags: [],
                timestamp: timestamp ?? ProcessInfo.processInfo.systemUptime,
                windowNumber: windowNumber,
                context: nil,
                eventNumber: 1,
                clickCount: clickCount,
                pressure: type == .leftMouseUp ? 0 : 1
            )
        )
    }

    private func makeThreeClipDocument() -> AxcutDocumentModel {
        var doc = AppDocumentController.makeSampleDemoDocument()
        let base = doc.timeline.clips[0]

        var clip1 = base
        clip1.id = "clip_1"
        clip1.sourceStartSec = 0.0
        clip1.sourceEndSec = 8.0
        clip1.timelineStartSec = 0.0
        clip1.timelineEndSec = 8.0

        var clip2 = base
        clip2.id = "clip_2"
        clip2.sourceStartSec = 8.0
        clip2.sourceEndSec = 16.0
        clip2.timelineStartSec = 8.0
        clip2.timelineEndSec = 16.0
        clip2.wordRefs = []

        var clip3 = base
        clip3.id = "clip_3"
        clip3.sourceStartSec = 16.0
        clip3.sourceEndSec = 24.0
        clip3.timelineStartSec = 16.0
        clip3.timelineEndSec = 24.0
        clip3.wordRefs = []

        doc.timeline.clips = [clip1, clip2, clip3]
        doc.zoomRanges = []
        doc.annotations = []
        return doc
    }

    // MARK: - Transcript projection and media selection

    func testNarrationAdvancedSelectionCannotEditOrCutScript() throws {
        let harness = makeNarrationHarness(advanced: true)
        defer { harness.tearDown() }
        let view = harness.textView
        let sheet = try XCTUnwrap(harness.editor.sheet)
        let word = try XCTUnwrap(sheet.pieces.first { !$0.silence })
        let range = NarrationIndices(sheet.text).range(word)
        view.setSelectedRange(range)
        XCTAssertFalse(view.isEditable)
        XCTAssertTrue(view.isSelectable)
        XCTAssertFalse(view.textView(view, shouldChangeTextIn: range, replacementString: "forbidden"))
        for code: UInt16 in [51, 117, 114, 46] {
            view.keyDown(with: try makeKeyEvent(keyCode: code, modifierFlags: .control))
        }
        view.startInsertedClip()
        view.cutVideo()
        let clipboard = NSPasteboard.withUniqueName()
        defer { clipboard.releaseGlobally() }
        clipboard.setString("forbidden", forType: .string)
        XCTAssertFalse(view.handleTextCommand("v", clipboard: clipboard))
        XCTAssertFalse(view.handleTextCommand("x", clipboard: clipboard))
        XCTAssertFalse(view.insertMode)
        XCTAssertEqual(harness.editor.sheet, sheet)
        XCTAssertEqual(view.selectedRange(), range)
        XCTAssertNil(view.menu(for: try makeMouseEvent(type: .rightMouseDown, location: .zero, windowNumber: harness.window.windowNumber)))
        XCTAssertNil(view.cutButton)
    }

    func testNarrationSelectionOffersOnlyToCutTheVideo() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }
        let sheet = try XCTUnwrap(harness.editor.sheet)
        let word = try XCTUnwrap(sheet.pieces.first { !$0.silence })
        harness.textView.setSelectedRange(NarrationIndices(sheet.text).range(word))
        harness.textView.choosePosition()
        XCTAssertFalse(harness.textView.insertMode)
        XCTAssertEqual(harness.textView.string, try XCTUnwrap(sheet.writingText))
        XCTAssertFalse(harness.textView.string.contains("\n"))
        let button = try XCTUnwrap(harness.textView.cutButton)
        XCTAssertFalse(button.isHidden)
        XCTAssertTrue(harness.textView.visibleRect.contains(button.frame))
        // J7: Escape (cancelOperation) and losing first responder must dismiss the floating Cut video pill.
        harness.textView.cancelOperation(nil)
        XCTAssertTrue(button.isHidden)
        harness.textView.setSelectedRange(NSRange(location: 0, length: 0))
        harness.textView.setSelectedRange(NarrationIndices(sheet.text).range(word))
        XCTAssertFalse(button.isHidden)
        XCTAssertTrue(harness.window.makeFirstResponder(nil))
        XCTAssertTrue(button.isHidden)
        harness.textView.setSelectedRange(NSRange(location: 0, length: 0))
        XCTAssertTrue(button.isHidden)
        forceDraw(harness.textView)
        XCTAssertTrue(harness.textView.markers.isEmpty)
    }

    func testNarrationPlayheadMatchesCoreAtBoundariesAndInSilence() throws {
        func piece(_ i: Int, _ start: Double, _ end: Double, silence: Bool) -> NarrationSheet.Piece {
            .init(start: i, end: i + 1, clipId: "A", startSec: start, endSec: end,
                  sourceStartSec: start, silence: silence, erased: false)
        }
        func sheet(_ pieces: [NarrationSheet.Piece]) -> NarrationSheet {
            .init(text: "A B", pieces: pieces, cuts: [])
        }
        XCTAssertNil(sheet([]).playhead(at: 0))
        let view = sheet([piece(0, 0, 1, silence: false), piece(1, 1, 3, silence: true),
                          piece(2, 3, 5, silence: false)])
        for nonfinite in [Double.nan, .infinity, -.infinity] {
            XCTAssertNil(view.playhead(at: nonfinite))
        }
        let cases: [(Double, Int, Double)] = [
            (-1, 0, 0), (0, 0, 0), (0.25, 0, 0.25), (1, 1, 0), (2, 1, 0.5),
            (3, 2, 0), (4.5, 2, 0.75), (5, 2, 1), (12, 2, 1)
        ]
        for (time, index, fraction) in cases {
            let hit = try XCTUnwrap(view.playhead(at: time))
            XCTAssertEqual(hit.piece, view.pieces[index])
            XCTAssertEqual(hit.fraction, fraction, accuracy: 1e-9)
        }
        let tiny = sheet([piece(0, 0, 1e-7, silence: true)])
        XCTAssertEqual(try XCTUnwrap(tiny.playhead(at: 1e-7)).fraction, 0.1, accuracy: 1e-9)
    }

    func testNarrationPlayheadMovesAcrossSilenceWithoutChangingSelection() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }
        let view = harness.textView
        let sheet = try XCTUnwrap(harness.editor.sheet)
        let word = try XCTUnwrap(sheet.pieces.first { !$0.silence })
        view.setSelectedRange(NarrationIndices(sheet.text).range(word))
        view.keyDown(with: try makeKeyEvent(keyCode: 51))
        let pause = try XCTUnwrap(harness.editor.sheet?.pieces.first { $0.silence })
        let range = NSRange(location: 0, length: 1)
        view.setSelectedRange(range)
        let original = harness.controller.document
        let duration = pause.endSec - pause.startSec
        view.followPlayback(pause.startSec + duration * 0.25)
        let left = try XCTUnwrap(view.playheadRect)
        view.followPlayback(pause.startSec + duration * 0.75)
        let right = try XCTUnwrap(view.playheadRect)
        XCTAssertGreaterThan(right.minX, left.minX)
        XCTAssertEqual(left.minY, right.minY)
        XCTAssertEqual(view.selectedRange(), range)
        XCTAssertEqual(harness.controller.document, original)
        view.followPlayback(nil)
        XCTAssertNil(view.playheadRect)
    }

    func testNarrationCaretAndPlayheadAreOnePosition() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }
        let view = harness.textView
        let sheet = try XCTUnwrap(harness.editor.sheet)
        let words = sheet.pieces.filter { !$0.silence }
        let last = try XCTUnwrap(words.last)
        view.setSelectedRange(NSRange(location: 0, length: 0))
        // The timeline moves: the caret goes to the nearest letter, the line stays exact.
        let time = last.startSec + (last.endSec - last.startSec) * 0.4
        view.followPlayback(time)
        XCTAssertEqual(view.selection, sheet.offset(at: time)..<sheet.offset(at: time))
        XCTAssertEqual(try XCTUnwrap(sheet.spot(caret: view.selection.lowerBound, at: time)).fraction, 0.4, accuracy: 1e-6)
        // The caret after a word keeps its side of the boundary.
        let end = words[0].end
        view.setSelectedRange(NSRange(location: NarrationIndices(sheet.text).utf16(end), length: 0))
        view.followPlayback(sheet.position(end))
        XCTAssertEqual(view.selection, end..<end)
        XCTAssertEqual(view.insertionPointColor, .clear)
    }

    func testNarrationSilenceIsOneUnitWithAPositionPerLetter() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }
        let view = harness.textView
        let sheet = try XCTUnwrap(harness.editor.sheet)
        let first = try XCTUnwrap(sheet.pieces.first { !$0.silence })
        let gap = try XCTUnwrap(sheet.pieces.first { $0.silence && $0.count > 3 && $0.start > first.start }, "\(sheet.pieces)")
        for letter in 0..<gap.count - 1 {
            let time = sheet.position(gap.start + letter)
            XCTAssertEqual(time, gap.startSec + (gap.endSec - gap.startSec) * Double(letter) / Double(gap.count), accuracy: 1e-6)
            XCTAssertEqual(sheet.offset(at: time), gap.start + letter)
        }
        let indices = NarrationIndices(sheet.text)
        let before = try XCTUnwrap(sheet.pieces.last { !$0.silence && $0.start < gap.start })
        let after = sheet.pieces.first { !$0.silence && $0.start > gap.start }?.start ?? sheet.text.unicodeScalars.count
        view.setSelectedRange(NSRange(location: indices.utf16(before.start), length: 0))
        view.choosePosition()
        view.keyDown(with: try makeKeyEvent(keyCode: 124, modifierFlags: .option))
        XCTAssertEqual(view.selection, gap.start..<gap.start)
        XCTAssertEqual(harness.controller.timelineSec, sheet.position(gap.start), accuracy: 1e-3)
        view.keyDown(with: try makeKeyEvent(keyCode: 124, modifierFlags: [.option, .shift]))
        XCTAssertEqual(view.selection, gap.start..<after)
        view.keyDown(with: try makeKeyEvent(keyCode: 123, modifierFlags: [.option, .shift]))
        XCTAssertEqual(view.selection, gap.start..<gap.start, "The end that moved comes back")
    }

    func testNarrationOffersATranscriptionOnlyOnce() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }
        let view = harness.textView
        XCTAssertNil(harness.editor.sheet?.untranscribed)
        view.selectAll(nil)
        view.keyDown(with: try makeKeyEvent(keyCode: 51))
        XCTAssertTrue(harness.editor.sheet?.pieces.allSatisfy(\.silence) == true)
        XCTAssertNil(harness.editor.sheet?.untranscribed, "The text was erased on purpose")
        harness.controller.mutate { $0.transcripts = []; $0.transcript = nil; $0.timeline.clips[0].wordRefs = [] }
        harness.editor.reload(harness.controller)
        XCTAssertNil(harness.editor.sheet?.untranscribed, "Erased words remember the transcription")
    }

    func testNarrationWordDeleteNeverCutsVideo() throws {
        for modifier: NSEvent.ModifierFlags in [.option, .control] {
            for code: UInt16 in [51, 117] {
                let harness = makeNarrationHarness()
                defer { harness.tearDown() }
                let view = harness.textView
                let sheet = try XCTUnwrap(harness.editor.sheet)
                let word = try XCTUnwrap(sheet.pieces.first { !$0.silence })
                let range = NarrationIndices(sheet.text).range(word)
                let position = code == 51 ? NSMaxRange(range) : range.location
                view.setSelectedRange(NSRange(location: position, length: 0))
                view.keyDown(with: try makeKeyEvent(keyCode: code, modifierFlags: modifier))
                XCTAssertFalse(view.string.contains("Welcome"))
                XCTAssertTrue(harness.controller.projectedTrims().isEmpty)
                harness.editor.history(redo: false)
                view.render(harness.editor.sheet, palette: harness.palette, force: true)
                view.setSelectedRange(range)
                view.cutVideo()
                XCTAssertFalse(harness.controller.projectedTrims().isEmpty)
            }
        }
    }

    func testNarrationSpeechGuideTracksLiveTextAndUndo() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }
        let view = harness.textView
        let sheet = try XCTUnwrap(harness.editor.sheet)
        let spans = try XCTUnwrap(sheet.speechPreview)
        XCTAssertTrue(spans.isEmpty, "Recorded speech shows its real waveform")
        view.setSelectedRange(NSRange(location: 0, length: 0))
        view.startInsertedClip()
        _ = view.textView(view, shouldChangeTextIn: view.selectedRange(), replacementString: "bonjour")
        XCTAssertNotEqual(harness.editor.sheet?.speechPreview, spans)
        harness.editor.history(redo: false)
        XCTAssertEqual(harness.editor.sheet?.speechPreview, spans)
    }

    func testNarrationClipInsertionIsExplicitAndContinuous() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }
        let view = harness.textView
        let count = harness.controller.document.timeline.clips.count
        view.setSelectedRange(NSRange(location: 0, length: 0))
        view.startInsertedClip()
        view.keyDown(with: try makeKeyEvent(keyCode: 53))
        XCTAssertFalse(view.insertMode)
        XCTAssertEqual(harness.controller.document.timeline.clips.count, count)
        view.startInsertedClip()
        for letter in "Bonjour" {
            _ = view.textView(view, shouldChangeTextIn: view.selectedRange(), replacementString: String(letter))
            XCTAssertFalse(view.insertMode)
        }
        XCTAssertEqual(harness.controller.document.timeline.clips.count, count + 1)
        XCTAssertTrue(view.string.contains("Bonjour"))
        view.keyDown(with: try makeKeyEvent(keyCode: 53))
        XCTAssertFalse(view.insertMode)
    }

    func testNarrationStandardUndoAndRestoreAreDocumentEdits() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }
        let original = harness.controller.document
        let view = harness.textView
        let sheet = try XCTUnwrap(harness.editor.sheet)
        let word = try XCTUnwrap(sheet.pieces.first { !$0.silence })
        let range = NarrationIndices(sheet.text).range(word)
        for shortcut: NSEvent.ModifierFlags in [.control, .command] {
            view.setSelectedRange(range)
            _ = view.textView(view, shouldChangeTextIn: range, replacementString: "Oui")
            XCTAssertNotEqual(harness.controller.document, original)
            XCTAssertEqual(harness.controller.document.timeline.clips.count, original.timeline.clips.count)
            view.keyDown(with: try makeKeyEvent(keyCode: 6, modifierFlags: shortcut, characters: "z"))
            XCTAssertEqual(harness.controller.document, original)
            view.render(harness.editor.sheet, palette: harness.palette, force: true)
        }
        view.setSelectedRange(range)
        _ = view.textView(view, shouldChangeTextIn: range, replacementString: "Oui")
        let updated = harness.controller.document
        XCTAssertTrue(harness.editor.canRestore)
        harness.editor.restoreOriginals()
        XCTAssertEqual(harness.editor.sheet?.text, sheet.text)
        harness.editor.history(redo: false)
        XCTAssertEqual(harness.controller.document, updated)
    }

    func testNarrationReviewNeverPublishesUntilApplied() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }
        let (owner, controller, store) = (harness.editor, harness.controller, InMemorySecretStore())
        let word = try XCTUnwrap(owner.sheet?.pieces.first { !$0.silence })
        let range: [String: Any] = ["start": word.start, "end": word.end]
        XCTAssertNotNil(owner.perform(["edit": ["op": "write", "mode": "overtype", "text": "Oui", "target": range] as [String: Any]]))
        let edited = controller.document
        XCTAssertTrue(owner.openReview(store: store), owner.notice ?? "")
        XCTAssertEqual(owner.step, .settings, "Generating needs a key")
        XCTAssertNotNil(owner.jobs?.setup)
        owner.apply(store: store)
        XCTAssertEqual(controller.document, edited)

        owner.setSwitches(voice: false, camera: true, store: store)
        XCTAssertFalse(owner.cameraEnabled, "No camera without a voice")
        XCTAssertEqual(controller.document, edited)
        XCTAssertEqual(owner.step, .apply)
        owner.apply(store: store)
        XCTAssertNotEqual(controller.document, edited)
        XCTAssertNil(owner.plan)
        controller.undo()
        XCTAssertEqual(controller.document, edited)
    }

    func testNarrationAdvancedChoicesFollowTheTextUntilReset() throws {
        let harness = makeNarrationHarness(advanced: true)
        defer { harness.tearDown() }
        let (owner, view, store) = (harness.editor, harness.textView, InMemorySecretStore())
        let original = harness.controller.document
        let word = try XCTUnwrap(owner.sheet?.pieces.first { $0.silence != true })
        view.setSelectedRange(NSRange(location: word.start + 1, length: 1))
        view.choosePosition()
        let picked = try XCTUnwrap(owner.plan?.selection)
        XCTAssertLessThan(picked.start, picked.end, "A drag inside a word picks the whole word")
        XCTAssertLessThanOrEqual(picked.start, word.start)
        XCTAssertGreaterThanOrEqual(picked.end, word.end)
        view.render(owner.sheet, palette: harness.palette, plan: owner.plan)
        XCTAssertEqual(view.selection, picked.start..<picked.end)

        owner.choose(voice: "generate")
        XCTAssertEqual(owner.plan?.selection?.voice, "generate")
        owner.choose(voice: "remove")
        XCTAssertEqual(owner.plan?.selection?.camera, "remove", "The camera cannot outlive its voice")
        view.keyDown(with: try makeKeyEvent(keyCode: 6, modifierFlags: .command, characters: "z"))
        _ = view.performKeyEquivalent(with: try makeKeyEvent(keyCode: 6, modifierFlags: .command, characters: "z"))
        XCTAssertEqual(owner.plan?.selection?.voice, "generate")
        XCTAssertEqual(harness.controller.document, original)

        let choices = owner.plan?.choices
        owner.quote(store: store)
        owner.setSwitches(voice: false, camera: false, store: store)
        XCTAssertTrue(owner.openReview(store: store))
        XCTAssertEqual(owner.plan?.choices, choices, "Switches never replace advanced choices")
        owner.returnToSimple(store: store)
        XCTAssertFalse(owner.advanced)
        XCTAssertTrue(owner.voiceEnabled && owner.cameraEnabled)
    }

    func testNarrationFoldedCutUsesOneTrashButtonAndSkipsArchivedText() throws {
        let harness = makeNarrationHarness(withCut: true)
        defer { harness.tearDown() }
        let view = harness.textView
        let sheet = try XCTUnwrap(harness.editor.sheet)
        let word = (view.string as NSString).range(of: "Welcome")
        XCTAssertNotEqual(word.location, NSNotFound)
        guard word.location != NSNotFound else { return }
        XCTAssertNotNil(view.textStorage?.attribute(.strikethroughStyle, at: word.location, effectiveRange: nil))
        XCTAssertEqual(view.markers.count, 1)
        XCTAssertEqual(view.registeredMarkerTooltips.first?.title, "Restore cut")
        let tags = view.markerTooltipByTag
        forceDraw(view)
        XCTAssertEqual(tags, view.markerTooltipByTag)
        let live = sheet.text.trimmingCharacters(in: .whitespacesAndNewlines)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        view.selectAll(nil)
        XCTAssertTrue(view.handleTextCommand("c", clipboard: board))
        XCTAssertEqual(board.string(forType: .string), live)
        let projection = TranscriptWritingText.render(sheet, palette: harness.palette, marks: nil)
        let archive = try XCTUnwrap(projection.folds.first?.range)
        view.setSelectedRange(NSRange(location: NSMaxRange(archive), length: 0))
        view.keyDown(with: try makeKeyEvent(keyCode: 51))
        XCTAssertEqual(view.selectedRange().location, word.location)
        XCTAssertEqual(harness.editor.sheet, sheet)
        let button = try XCTUnwrap(view.markers.first?.0)
        let point = view.convert(NSPoint(x: button.midX, y: button.midY), to: nil)
        XCTAssertEqual(view.desiredCursor(atWindowPoint: point), .pointingHand)
        view.mouseDown(with: try makeMouseEvent(type: .leftMouseDown, location: point,
                                                windowNumber: harness.window.windowNumber))
        XCTAssertTrue(harness.controller.projectedTrims().isEmpty)
        XCTAssertTrue(harness.editor.sheet?.cuts.isEmpty == true)
    }

    func testNarrationSingleFoldForEntireMultiClipTimeline() throws {
        let harness = makeNarrationHarness(document: makeThreeClipDocument())
        defer { harness.tearDown() }
        harness.controller.addTrimRange(startSec: 0, endSec: 24)
        harness.editor.reload(harness.controller)
        let view = harness.textView
        view.render(harness.editor.sheet, palette: harness.palette, force: true)
        forceDraw(view)
        XCTAssertEqual(view.markers.count, 1)
        XCTAssertTrue(view.string.contains("Welcome"))
        let rect = try XCTUnwrap(view.markers.first?.0)
        let point = view.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil)
        view.mouseDown(with: try makeMouseEvent(type: .leftMouseDown, location: point,
                                                windowNumber: harness.window.windowNumber))
        XCTAssertTrue(harness.controller.projectedTrims().isEmpty)
    }

    // MARK: - 2. HUD Tight Panel, Drag Reach, In-Place Pivot, Popover Auto-Flip & Inactive Tooltips

    func testSystemPickerRestoresOnlyAPreviouslyVisibleHUD() throws {
        _ = NSApplication.shared
        let hud = FloatingHUDController()
        let restoreHidden = hud.suspendForSystemPicker()
        restoreHidden()
        XCTAssertFalse(hud.isVisible)
        XCTAssertNil(hud.panel)

        hud.show()
        defer { hud.hide() }
        let panel = try XCTUnwrap(hud.panel)
        XCTAssertTrue(panel.isVisible)
        let restore = hud.suspendForSystemPicker()
        XCTAssertFalse(panel.isVisible)
        restore()
        XCTAssertTrue(panel.isVisible)

        let restoreAfterOpeningStudio = hud.suspendForSystemPicker()
        hud.hide()
        restoreAfterOpeningStudio()
        XCTAssertFalse(panel.isVisible)
    }

    func testHUDPanelsAllowInactiveTooltipsAcceptMouseEventsAndDismissPopoverOnCancel() throws {
        _ = NSApplication.shared

        let standaloneHud = FloatingHUDPanel(
            contentRect: NSRect(x: 0, y: 0, width: 668, height: 52),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        standaloneHud.isReleasedWhenClosed = false
        let standalonePopover = FloatingHUDPopoverPanel(
            contentRect: NSRect(x: 0, y: 0, width: 360, height: 500),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        standalonePopover.isReleasedWhenClosed = false

        for panel in [standaloneHud as NSPanel, standalonePopover as NSPanel] {
            XCTAssertFalse(panel.hidesOnDeactivate)
            XCTAssertTrue(panel.allowsToolTipsWhenApplicationIsInactive)
            XCTAssertFalse(panel.ignoresMouseEvents)
            XCTAssertTrue(panel.canBecomeKey)
            XCTAssertFalse(panel.canBecomeMain)
        }

        var hudCancelled = 0
        standaloneHud.onCancelOperation = { hudCancelled += 1 }
        standaloneHud.cancelOperation(nil)
        XCTAssertEqual(hudCancelled, 1)

        var popoverCancelled = 0
        standalonePopover.onCancelOperation = { popoverCancelled += 1 }
        standalonePopover.cancelOperation(nil)
        XCTAssertEqual(popoverCancelled, 1)

        // Live isolated FloatingHUDController lifecycle with child Language popover (no hardware I/O).
        let configDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-hud-behavior-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: configDir) }

        let hud = FloatingHUDController()
        let capture = NativeScreenCaptureManager()
        let webcam = WebcamCaptureManager()
        let i18n = LocalizationManager(locale: "en")
        let services = AppServicesStore(configDir: configDir, secretStore: InMemorySecretStore())

        hud.show(capture: capture, webcam: webcam, i18n: i18n, services: services)
        hud.panel?.isReleasedWhenClosed = false
        hud.panel?.alphaValue = 0
        defer { hud.hide() }

        let livePanel = try XCTUnwrap(hud.panel)
        XCTAssertTrue(hud.isVisible)
        XCTAssertFalse(livePanel.hidesOnDeactivate)
        XCTAssertTrue(livePanel.allowsToolTipsWhenApplicationIsInactive)
        XCTAssertFalse(livePanel.ignoresMouseEvents)
        XCTAssertLessThanOrEqual(livePanel.frame.height, 64.0)

        hud.togglePopover(.language)
        hud.popoverPanel?.isReleasedWhenClosed = false
        hud.popoverPanel?.alphaValue = 0
        let livePopover = try XCTUnwrap(hud.popoverPanel)
        XCTAssertEqual(hud.activePopover, .language)
        XCTAssertFalse(livePopover.hidesOnDeactivate)
        XCTAssertTrue(livePopover.allowsToolTipsWhenApplicationIsInactive)
        XCTAssertFalse(livePopover.ignoresMouseEvents)
        XCTAssertTrue(livePanel.childWindows?.contains(livePopover) == true)

        // Reposition live HUD to bottom vs top of screen and confirm child popover flips above <-> below.
        let visible = livePanel.screen?.visibleFrame
            ?? NSScreen.main?.visibleFrame
            ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        if visible.height >= livePopover.frame.height + livePanel.frame.height + HUDPanelGeometry.popoverGap + 32 {
            livePanel.setFrameOrigin(NSPoint(x: visible.midX - livePanel.frame.width * 0.5, y: visible.minY + 16))
            hud.repositionActivePopoverIfNeeded()
            XCTAssertGreaterThanOrEqual(livePopover.frame.minY, livePanel.frame.maxY)

            livePanel.setFrameOrigin(NSPoint(x: visible.midX - livePanel.frame.width * 0.5, y: visible.maxY - livePanel.frame.height))
            hud.repositionActivePopoverIfNeeded()
            XCTAssertLessThanOrEqual(livePopover.frame.maxY, livePanel.frame.minY)
        }

        // Escape (`cancelOperation`) dismisses active child popover cleanly.
        livePopover.cancelOperation(nil)
        let deadline = Date().addingTimeInterval(1.0)
        while hud.activePopover != .none && Date() < deadline {
            RunLoop.main.run(until: Date().addingTimeInterval(0.01))
        }
        XCTAssertEqual(hud.activePopover, .none)
        XCTAssertNil(hud.popoverPanel)

        // Orientation toggle switches live panel geometry cleanly and dismisses any open popover.
        hud.togglePopover(.language)
        hud.popoverPanel?.isReleasedWhenClosed = false
        hud.popoverPanel?.alphaValue = 0
        XCTAssertEqual(hud.activePopover, .language)
        hud.toggleOrientation()
        XCTAssertEqual(hud.activePopover, .none)
        XCTAssertTrue(hud.isVertical)
        XCTAssertLessThan(livePanel.frame.width, livePanel.frame.height)

        hud.toggleOrientation()
        XCTAssertFalse(hud.isVertical)
        XCTAssertGreaterThan(livePanel.frame.width, livePanel.frame.height)
    }

    func testHUDFullScreenDragReachesTopEdgeAcross1440x900And1920x1080Displays() {
        let displays = [
            CGRect(x: 0, y: 25, width: 1440, height: 875),
            CGRect(x: 0, y: 25, width: 1920, height: 1055),
            CGRect(x: 1920, y: 0, width: 2560, height: 1415),
        ]
        let barSize = HUDPanelGeometry.horizontalPanelSize

        for visible in displays {
            let draggedToTop = HUDPanelGeometry.clampFrame(
                CGRect(x: visible.midX - barSize.width * 0.5, y: visible.maxY + 200, width: barSize.width, height: barSize.height),
                to: visible
            )
            XCTAssertEqual(draggedToTop.maxY, visible.maxY, accuracy: 0.001)
            XCTAssertGreaterThan(draggedToTop.minY, visible.minY + visible.height * 0.85, "HUD must reach top of display, never trapped in bottom third")
            XCTAssertTrue(visible.contains(draggedToTop))

            let topLeft = HUDPanelGeometry.clampFrame(
                CGRect(x: visible.minX - 150, y: visible.maxY + 150, width: barSize.width, height: barSize.height),
                to: visible
            )
            XCTAssertEqual(topLeft.minX, visible.minX, accuracy: 0.001)
            XCTAssertEqual(topLeft.maxY, visible.maxY, accuracy: 0.001)

            let topRight = HUDPanelGeometry.clampFrame(
                CGRect(x: visible.maxX + 150, y: visible.maxY + 150, width: barSize.width, height: barSize.height),
                to: visible
            )
            XCTAssertEqual(topRight.maxX, visible.maxX, accuracy: 0.001)
            XCTAssertEqual(topRight.maxY, visible.maxY, accuracy: 0.001)

            let bottomLeft = HUDPanelGeometry.clampFrame(
                CGRect(x: visible.minX - 150, y: visible.minY - 150, width: barSize.width, height: barSize.height),
                to: visible
            )
            XCTAssertEqual(bottomLeft.minX, visible.minX, accuracy: 0.001)
            XCTAssertEqual(bottomLeft.minY, visible.minY, accuracy: 0.001)
        }
    }

    func testHUDOrientationTogglePivotsInPlaceAroundCenterWithoutTeleportingToMaxX() {
        let displays = [
            CGRect(x: 0, y: 25, width: 1440, height: 875),
            CGRect(x: 0, y: 25, width: 1920, height: 1055),
        ]

        for visible in displays {
            // Custom left-interior horizontal position far away from maxX.
            let horizontal = CGRect(
                x: visible.minX + 120,
                y: visible.midY - HUDPanelGeometry.horizontalPanelSize.height * 0.5,
                width: HUDPanelGeometry.horizontalPanelSize.width,
                height: HUDPanelGeometry.horizontalPanelSize.height
            )
            let vertical = HUDPanelGeometry.transitionedFrame(
                from: horizontal,
                toVertical: true,
                visibleFrame: visible
            )
            XCTAssertEqual(vertical.midX, horizontal.midX, accuracy: 0.001)
            XCTAssertEqual(vertical.midY, horizontal.midY, accuracy: 0.001)
            XCTAssertLessThan(vertical.maxX, visible.maxX - 300, "Vertical toggle must pivot in place, NEVER teleport to maxX")
            XCTAssertTrue(visible.contains(vertical))

            let backToHorizontal = HUDPanelGeometry.transitionedFrame(
                from: vertical,
                toVertical: false,
                visibleFrame: visible
            )
            XCTAssertEqual(backToHorizontal.midX, horizontal.midX, accuracy: 0.001)
            XCTAssertEqual(backToHorizontal.midY, horizontal.midY, accuracy: 0.001)
            XCTAssertTrue(visible.contains(backToHorizontal))

            // Top-docked horizontal HUD pivoting to vertical keeps midX exact and clamps Y inside visibleFrame.
            let topHorizontal = CGRect(
                x: visible.minX + 140,
                y: visible.maxY - HUDPanelGeometry.horizontalPanelSize.height,
                width: HUDPanelGeometry.horizontalPanelSize.width,
                height: HUDPanelGeometry.horizontalPanelSize.height
            )
            let topVertical = HUDPanelGeometry.transitionedFrame(
                from: topHorizontal,
                toVertical: true,
                visibleFrame: visible
            )
            XCTAssertEqual(topVertical.midX, topHorizontal.midX, accuracy: 0.001)
            XCTAssertEqual(topVertical.maxY, visible.maxY, accuracy: 0.001)
            XCTAssertTrue(visible.contains(topVertical))
        }
    }

    func testHUDPopoverAutoFlipsAboveBelowAndLeftRightNearScreenEdges() {
        let displays = [
            CGRect(x: 0, y: 25, width: 1440, height: 875),
            CGRect(x: 0, y: 25, width: 1920, height: 1055),
        ]
        let popSizes = [
            CGSize(width: 360, height: 500),
            CGSize(width: 224, height: 336),
        ]

        for visible in displays {
            for popSize in popSizes {
                // Bottom horizontal HUD -> popover opens ABOVE bar.
                let bottomHud = HUDPanelGeometry.initialFrame(isVertical: false, visibleFrame: visible)
                let popAbove = HUDPanelGeometry.popoverFrame(
                    anchorFrame: bottomHud,
                    popoverSize: popSize,
                    isVertical: false,
                    visibleFrame: visible
                )
                XCTAssertEqual(popAbove.minY, bottomHud.maxY + HUDPanelGeometry.popoverGap, accuracy: 0.001)
                XCTAssertTrue(visible.contains(popAbove))

                // Top horizontal HUD -> popover flips BELOW bar.
                let topHud = CGRect(
                    x: visible.midX - HUDPanelGeometry.horizontalPanelSize.width * 0.5,
                    y: visible.maxY - HUDPanelGeometry.horizontalPanelSize.height,
                    width: HUDPanelGeometry.horizontalPanelSize.width,
                    height: HUDPanelGeometry.horizontalPanelSize.height
                )
                let popBelow = HUDPanelGeometry.popoverFrame(
                    anchorFrame: topHud,
                    popoverSize: popSize,
                    isVertical: false,
                    visibleFrame: visible
                )
                XCTAssertEqual(popBelow.maxY, topHud.minY - HUDPanelGeometry.popoverGap, accuracy: 0.001)
                XCTAssertTrue(visible.contains(popBelow))

                // Horizontal HUD pushed to left & right screen edges -> popover stays clamped horizontally.
                let leftEdgeHud = CGRect(x: visible.minX, y: visible.minY + 16, width: 120, height: 52)
                let popLeftClamped = HUDPanelGeometry.popoverFrame(
                    anchorFrame: leftEdgeHud,
                    popoverSize: popSize,
                    isVertical: false,
                    visibleFrame: visible
                )
                XCTAssertEqual(popLeftClamped.minX, visible.minX, accuracy: 0.001)
                XCTAssertTrue(visible.contains(popLeftClamped))

                let rightEdgeHud = CGRect(x: visible.maxX - 120, y: visible.minY + 16, width: 120, height: 52)
                let popRightClamped = HUDPanelGeometry.popoverFrame(
                    anchorFrame: rightEdgeHud,
                    popoverSize: popSize,
                    isVertical: false,
                    visibleFrame: visible
                )
                XCTAssertEqual(popRightClamped.maxX, visible.maxX, accuracy: 0.001)
                XCTAssertTrue(visible.contains(popRightClamped))

                // Right vertical HUD -> popover flips LEFT of bar.
                let rightVerticalHud = HUDPanelGeometry.initialFrame(isVertical: true, visibleFrame: visible)
                let popLeft = HUDPanelGeometry.popoverFrame(
                    anchorFrame: rightVerticalHud,
                    popoverSize: popSize,
                    isVertical: true,
                    visibleFrame: visible
                )
                XCTAssertEqual(popLeft.maxX, rightVerticalHud.minX - HUDPanelGeometry.popoverGap, accuracy: 0.001)
                XCTAssertTrue(visible.contains(popLeft))

                // Left vertical HUD -> popover flips RIGHT of bar.
                let leftVerticalHud = CGRect(
                    x: visible.minX + 16,
                    y: visible.midY - HUDPanelGeometry.verticalPanelSize.height * 0.5,
                    width: HUDPanelGeometry.verticalPanelSize.width,
                    height: HUDPanelGeometry.verticalPanelSize.height
                )
                let popRight = HUDPanelGeometry.popoverFrame(
                    anchorFrame: leftVerticalHud,
                    popoverSize: popSize,
                    isVertical: true,
                    visibleFrame: visible
                )
                XCTAssertEqual(popRight.minX, leftVerticalHud.maxX + HUDPanelGeometry.popoverGap, accuracy: 0.001)
                XCTAssertTrue(visible.contains(popRight))
            }
        }
    }

    // MARK: - 3. Timeline Interaction Geometry, Live Empty-Area Scrub & Rust Core Clip Commands

    func testTimelineScrubTimeCalculationAndClampingAcrossZoomScrollAndRTL() {
        let duration: Double = 24.0
        let trackWidth: CGFloat = 1200
        let insetLeft: CGFloat = 22

        // 1x zoom, zero scroll (50 px/sec).
        let pps1x = Double(trackWidth) / duration
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: 0,
                pixelsPerSecond: pps1x,
                timelineDuration: duration
            ),
            0.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft + trackWidth * 0.5,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: 0,
                pixelsPerSecond: pps1x,
                timelineDuration: duration
            ),
            12.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft - 250,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: 0,
                pixelsPerSecond: pps1x,
                timelineDuration: duration
            ),
            0.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft + trackWidth + 500,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: 0,
                pixelsPerSecond: pps1x,
                timelineDuration: duration
            ),
            duration,
            accuracy: 0.001
        )

        // 4x zoom, scrolled to 50% (visible window [12s, 18s]).
        let viewport4x = TimelineViewportMath(zoomMultiplier: 4.0, scrollOffsetFrac: 0.5)
        let pps4x = (Double(trackWidth) / duration) * viewport4x.zoomMultiplier
        let scrollPx4x = CGFloat((viewport4x.scrollOffsetFrac * duration) * pps4x)
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: scrollPx4x,
                pixelsPerSecond: pps4x,
                timelineDuration: duration
            ),
            12.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft + trackWidth * 0.5,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: scrollPx4x,
                pixelsPerSecond: pps4x,
                timelineDuration: duration
            ),
            15.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft + trackWidth,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: scrollPx4x,
                pixelsPerSecond: pps4x,
                timelineDuration: duration
            ),
            18.0,
            accuracy: 0.001
        )

        // 12x max zoom scrolled to end ([22s, 24s]) + right-edge clamp.
        let viewport12x = TimelineViewportMath(zoomMultiplier: 12.0, scrollOffsetFrac: 1.0)
        let pps12x = (Double(trackWidth) / duration) * viewport12x.zoomMultiplier
        let scrollPx12x = CGFloat((viewport12x.scrollOffsetFrac * duration) * pps12x)
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: scrollPx12x,
                pixelsPerSecond: pps12x,
                timelineDuration: duration
            ),
            22.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft + trackWidth + 100,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: scrollPx12x,
                pixelsPerSecond: pps12x,
                timelineDuration: duration
            ),
            duration,
            accuracy: 0.001
        )

        // RTL mirroring + clamping.
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: 0,
                pixelsPerSecond: pps1x,
                timelineDuration: duration,
                isRTL: true
            ),
            duration,
            accuracy: 0.001
        )
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: insetLeft + trackWidth,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: 0,
                pixelsPerSecond: pps1x,
                timelineDuration: duration,
                isRTL: true
            ),
            0.0,
            accuracy: 0.001
        )

        // RTL zoomed scrub/overlay/span coordinates stay aligned with physical track geometry.
        XCTAssertEqual(
            V4TimelineView.scrubOverlayLocalX(
                timeSec: 18.0,
                scrollOffsetPx: scrollPx4x,
                pixelsPerSecond: pps4x,
                usableTrackWidth: trackWidth,
                isRTL: true
            ),
            0.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            V4TimelineView.scrubOverlayLocalX(
                timeSec: 12.0,
                scrollOffsetPx: scrollPx4x,
                pixelsPerSecond: pps4x,
                usableTrackWidth: trackWidth,
                isRTL: true
            ),
            trackWidth,
            accuracy: 0.001
        )
        let rtlStartX = V4TimelineView.trackSpanX(
            startSec: 2.0,
            width: 300,
            scrollOffsetPx: 0,
            pixelsPerSecond: 100,
            usableTrackWidth: 1000,
            isRTL: true
        )
        XCTAssertEqual(rtlStartX, 500, accuracy: 0.001)
        let roundTripped = V4TimelineView.scrubTimeSec(
            viewportX: insetLeft + V4TimelineView.scrubOverlayLocalX(
                timeSec: 15.0,
                scrollOffsetPx: scrollPx4x,
                pixelsPerSecond: pps4x,
                usableTrackWidth: trackWidth,
                isRTL: true
            ),
            trackInsetLeft: insetLeft,
            scrollOffsetPx: scrollPx4x,
            pixelsPerSecond: pps4x,
            timelineDuration: duration,
            usableTrackWidth: trackWidth,
            isRTL: true
        )
        XCTAssertEqual(roundTripped, 15.0, accuracy: 0.001)

        // Sub-1 px/sec regression (e.g. 30-minute project on a 900pt track -> 0.5 px/sec):
        // forward and inverse coordinate helpers must preserve scales below 1.0 px/sec.
        let longDuration = 1800.0
        let longTrackWidth: CGFloat = 900.0
        let subOnePps = Double(longTrackWidth) / longDuration // 0.5 px/sec
        XCTAssertEqual(
            V4TimelineView.trackPointX(
                timeSec: 900.0,
                scrollOffsetPx: 0,
                pixelsPerSecond: subOnePps,
                usableTrackWidth: longTrackWidth,
                isRTL: false
            ),
            450.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            V4TimelineView.trackSpanX(
                startSec: 600.0,
                width: 150.0,
                scrollOffsetPx: 0,
                pixelsPerSecond: subOnePps,
                usableTrackWidth: longTrackWidth,
                isRTL: false
            ),
            300.0,
            accuracy: 0.001
        )
        let subOneScrubX = insetLeft + V4TimelineView.scrubOverlayLocalX(
            timeSec: 1200.0,
            scrollOffsetPx: 0,
            pixelsPerSecond: subOnePps,
            usableTrackWidth: longTrackWidth,
            isRTL: false
        )
        XCTAssertEqual(subOneScrubX, insetLeft + 600.0, accuracy: 0.001)
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: subOneScrubX,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: 0,
                pixelsPerSecond: subOnePps,
                timelineDuration: longDuration,
                usableTrackWidth: longTrackWidth,
                isRTL: false
            ),
            1200.0,
            accuracy: 0.001
        )
        let subOneRtlX = insetLeft + V4TimelineView.scrubOverlayLocalX(
            timeSec: 1200.0,
            scrollOffsetPx: 0,
            pixelsPerSecond: subOnePps,
            usableTrackWidth: longTrackWidth,
            isRTL: true
        )
        XCTAssertEqual(subOneRtlX, insetLeft + 300.0, accuracy: 0.001)
        XCTAssertEqual(
            V4TimelineView.scrubTimeSec(
                viewportX: subOneRtlX,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: 0,
                pixelsPerSecond: subOnePps,
                timelineDuration: longDuration,
                usableTrackWidth: longTrackWidth,
                isRTL: true
            ),
            1200.0,
            accuracy: 0.001
        )
    }

    @MainActor
    func testPersianRTLLayoutDirectionAndTopBarTrafficLightClearance() throws {
        _ = NSApplication.shared
        // Wide (ZStack) branch: physical left traffic-light clearance swaps to .trailing in RTL.
        let wide = EditorTopBarLayout.compute(
            availableWidth: 1440,
            baseTabWidth: 88,
            showChatButton: true,
            hasUpdatePill: false,
            isFrench: false,
            leadingInset: 90,
            trailingInset: 16
        )
        XCTAssertFalse(wide.useBalancedHStack)
        XCTAssertEqual(wide.horizontalInsets(isRTL: false).leading, wide.leadingInset)
        XCTAssertEqual(wide.horizontalInsets(isRTL: false).trailing, wide.trailingInset)
        XCTAssertEqual(wide.horizontalInsets(isRTL: true).leading, wide.trailingInset)
        XCTAssertEqual(wide.horizontalInsets(isRTL: true).trailing, wide.leadingInset)

        // Compact (balanced HStack) branch: same physical left clearance guarantee in RTL.
        let compact = EditorTopBarLayout.compute(
            availableWidth: 960,
            baseTabWidth: 88,
            showChatButton: true,
            hasUpdatePill: true,
            isFrench: true,
            leadingInset: 90,
            trailingInset: 16
        )
        XCTAssertTrue(compact.useBalancedHStack)
        XCTAssertEqual(compact.horizontalInsets(isRTL: false).leading, compact.leadingInset)
        XCTAssertEqual(compact.horizontalInsets(isRTL: false).trailing, compact.trailingInset)
        XCTAssertEqual(compact.horizontalInsets(isRTL: true).leading, compact.trailingInset)
        XCTAssertEqual(compact.horizontalInsets(isRTL: true).trailing, compact.leadingInset)

        // Live locale switch updates layoutDirection across floating views without layout collapse.
        let configDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-rtl-views-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: configDir) }

        let i18n = LocalizationManager(locale: "en")
        let services = AppServicesStore(configDir: configDir, secretStore: InMemorySecretStore())
        XCTAssertEqual(i18n.layoutDirection, .leftToRight)

        let permissionsHost = NSHostingView(rootView: PermissionsView(i18n: i18n, services: services))
        permissionsHost.frame = NSRect(x: 0, y: 0, width: 600, height: 420)
        permissionsHost.layoutSubtreeIfNeeded()

        let selectorHost = NSHostingView(rootView: SourceSelectorView(i18n: i18n, onSelectAndClose: { _ in }))
        selectorHost.frame = NSRect(x: 0, y: 0, width: 600, height: 450)
        selectorHost.layoutSubtreeIfNeeded()

        i18n.currentLocale = "fa"
        XCTAssertTrue(i18n.isRTL)
        XCTAssertEqual(i18n.layoutDirection, .rightToLeft)
        XCTAssertEqual(i18n.appKitLayoutDirection, .rightToLeft)
        permissionsHost.layoutSubtreeIfNeeded()
        selectorHost.layoutSubtreeIfNeeded()
        XCTAssertGreaterThan(permissionsHost.fittingSize.width, 0)
        XCTAssertGreaterThan(selectorHost.fittingSize.width, 0)

        i18n.currentLocale = "en"
        XCTAssertFalse(i18n.isRTL)
        XCTAssertEqual(i18n.layoutDirection, .leftToRight)
    }

    func testTimelineEmptyBackgroundAndRulerMouseDragScrubPlayhead() throws {
        _ = NSApplication.shared
        let configDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-timeline-scrub-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: configDir) }

        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        controller.mode = .edit
        controller.seek(to: 0.0)
        controller.selection = .zoom(id: "zoom_1")

        let i18n = LocalizationManager(locale: "en")
        let services = AppServicesStore(configDir: configDir, secretStore: InMemorySecretStore())
        let timelineView = V4TimelineView(controller: controller, i18n: i18n, services: services)

        let rect = NSRect(x: 0, y: 0, width: 1438, height: 392)
        let window = NSWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        let host = NSHostingView(rootView: timelineView)
        host.frame = rect
        window.contentView = host
        window.alphaValue = 0
        window.isReleasedWhenClosed = false
        window.orderFront(nil)
        defer { window.orderOut(nil) }

        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))

        // Drag across the empty timeline space between ruler (y=307..343) and top lane (y<=271):
        // must move playhead AND clear active selection.
        let t0 = ProcessInfo.processInfo.systemUptime
        window.sendEvent(try makeMouseEvent(type: .leftMouseDown, location: NSPoint(x: 720, y: 289), windowNumber: window.windowNumber, timestamp: t0))
        RunLoop.main.run(until: Date().addingTimeInterval(0.01))
        XCTAssertGreaterThan(controller.timelineSec, 10.0, "MouseDown on empty timeline must move playhead")
        XCTAssertLessThan(controller.timelineSec, 14.0)
        XCTAssertNil(controller.selection, "Empty-timeline scrub must clear selection")
        XCTAssertTrue(controller.isScrubbing)

        window.sendEvent(try makeMouseEvent(type: .leftMouseDragged, location: NSPoint(x: 1070, y: 289), windowNumber: window.windowNumber, timestamp: t0 + 0.016))
        window.sendEvent(try makeMouseEvent(type: .leftMouseUp, location: NSPoint(x: 1070, y: 289), windowNumber: window.windowNumber, timestamp: t0 + 0.032))
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        XCTAssertGreaterThan(controller.timelineSec, 16.0, "Dragging on empty timeline background must scrub playhead")
        XCTAssertLessThan(controller.timelineSec, 20.0)
        XCTAssertNil(controller.selection)
        XCTAssertFalse(controller.isScrubbing, "MouseUp must finish scrubbing state")

        // Drag on an empty track lane (speedLane has no pills in demo doc, y=230) also scrubs cleanly.
        let t1 = ProcessInfo.processInfo.systemUptime
        window.sendEvent(try makeMouseEvent(type: .leftMouseDown, location: NSPoint(x: 370, y: 230), windowNumber: window.windowNumber, timestamp: t1))
        window.sendEvent(try makeMouseEvent(type: .leftMouseUp, location: NSPoint(x: 370, y: 230), windowNumber: window.windowNumber, timestamp: t1 + 0.016))
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))
        XCTAssertGreaterThan(controller.timelineSec, 4.5, "Clicking an empty track lane must scrub playhead")
        XCTAssertLessThan(controller.timelineSec, 7.5)
        XCTAssertFalse(controller.isScrubbing)

        // Drag on ruler (y=325) must scrub playhead while preserving active selection.
        controller.selection = .zoom(id: "zoom_1")
        let t2 = ProcessInfo.processInfo.systemUptime
        window.sendEvent(try makeMouseEvent(type: .leftMouseDown, location: NSPoint(x: 370, y: 325), windowNumber: window.windowNumber, timestamp: t2))
        window.sendEvent(try makeMouseEvent(type: .leftMouseDragged, location: NSPoint(x: 545, y: 325), windowNumber: window.windowNumber, timestamp: t2 + 0.016))
        window.sendEvent(try makeMouseEvent(type: .leftMouseUp, location: NSPoint(x: 545, y: 325), windowNumber: window.windowNumber, timestamp: t2 + 0.032))
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        XCTAssertGreaterThan(controller.timelineSec, 7.5)
        XCTAssertLessThan(controller.timelineSec, 10.5)
        XCTAssertEqual(controller.selection, .zoom(id: "zoom_1"), "Ruler scrub must preserve active selection")
        XCTAssertFalse(controller.isScrubbing)
    }

    func testTimelinePillDragStateMoveAndTrimEdgeMathEnforcesMinDurationAndBounds() {
        let duration: Double = 24.0
        let zoomTarget = TimelinePillDragState.Target.zoom("zoom_1")

        // Inactive / non-dragged / mismatched-target drag returns original span unchanged.
        let unmoved = TimelinePillDragState(
            target: zoomTarget,
            mode: .move,
            originalStartSec: 2.0,
            originalEndSec: 6.0,
            deltaSec: 5.0,
            didDrag: false
        )
        let unchanged1 = TimelinePillDragState.resolvedSpan(
            drag: unmoved,
            target: zoomTarget,
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration
        )
        XCTAssertEqual(unchanged1.startSec, 2.0, accuracy: 0.001)
        XCTAssertEqual(unchanged1.endSec, 6.0, accuracy: 0.001)

        let mismatched = TimelinePillDragState(
            target: .annotation("ann_1"),
            mode: .move,
            originalStartSec: 2.0,
            originalEndSec: 6.0,
            deltaSec: 4.0,
            didDrag: true
        )
        let unchanged2 = TimelinePillDragState.resolvedSpan(
            drag: mismatched,
            target: zoomTarget,
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration
        )
        XCTAssertEqual(unchanged2.startSec, 2.0, accuracy: 0.001)
        XCTAssertEqual(unchanged2.endSec, 6.0, accuracy: 0.001)

        // Move preserves duration and clamps cleanly to [0, timelineDuration].
        let movedRight = TimelinePillDragState.resolvedSpan(
            drag: TimelinePillDragState(
                target: zoomTarget,
                mode: .move,
                originalStartSec: 2.0,
                originalEndSec: 6.0,
                deltaSec: 3.5,
                didDrag: true
            ),
            target: zoomTarget,
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration
        )
        XCTAssertEqual(movedRight.startSec, 5.5, accuracy: 0.001)
        XCTAssertEqual(movedRight.endSec, 9.5, accuracy: 0.001)

        let movedPastStart = TimelinePillDragState.resolvedSpan(
            drag: TimelinePillDragState(
                target: zoomTarget,
                mode: .move,
                originalStartSec: 2.0,
                originalEndSec: 6.0,
                deltaSec: -10.0,
                didDrag: true
            ),
            target: zoomTarget,
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration
        )
        XCTAssertEqual(movedPastStart.startSec, 0.0, accuracy: 0.001)
        XCTAssertEqual(movedPastStart.endSec, 4.0, accuracy: 0.001)

        let movedPastEnd = TimelinePillDragState.resolvedSpan(
            drag: TimelinePillDragState(
                target: zoomTarget,
                mode: .move,
                originalStartSec: 2.0,
                originalEndSec: 6.0,
                deltaSec: 40.0,
                didDrag: true
            ),
            target: zoomTarget,
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration
        )
        XCTAssertEqual(movedPastEnd.startSec, 20.0, accuracy: 0.001)
        XCTAssertEqual(movedPastEnd.endSec, 24.0, accuracy: 0.001)

        // Leading-edge resize: anchors endSec, clamps to 0.0 and (endSec - minDurationSec).
        let leadIn = TimelinePillDragState.resolvedSpan(
            drag: TimelinePillDragState(
                target: .layout("lay_1"),
                mode: .resizeLeading,
                originalStartSec: 2.0,
                originalEndSec: 6.0,
                deltaSec: 1.5,
                didDrag: true
            ),
            target: .layout("lay_1"),
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration
        )
        XCTAssertEqual(leadIn.startSec, 3.5, accuracy: 0.001)
        XCTAssertEqual(leadIn.endSec, 6.0, accuracy: 0.001)

        let leadClampMin = TimelinePillDragState.resolvedSpan(
            drag: TimelinePillDragState(
                target: .speed(0),
                mode: .resizeLeading,
                originalStartSec: 2.0,
                originalEndSec: 6.0,
                deltaSec: 10.0,
                didDrag: true
            ),
            target: .speed(0),
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration,
            minDurationSec: 0.25
        )
        XCTAssertEqual(leadClampMin.startSec, 5.75, accuracy: 0.001)
        XCTAssertEqual(leadClampMin.endSec, 6.0, accuracy: 0.001)

        let leadClampZero = TimelinePillDragState.resolvedSpan(
            drag: TimelinePillDragState(
                target: .trim(0),
                mode: .resizeLeading,
                originalStartSec: 2.0,
                originalEndSec: 6.0,
                deltaSec: -5.0,
                didDrag: true
            ),
            target: .trim(0),
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration,
            minDurationSec: 0.02
        )
        XCTAssertEqual(leadClampZero.startSec, 0.0, accuracy: 0.001)
        XCTAssertEqual(leadClampZero.endSec, 6.0, accuracy: 0.001)

        // Trailing-edge resize: anchors startSec, clamps to (startSec + minDurationSec) and timelineDuration.
        let trailOut = TimelinePillDragState.resolvedSpan(
            drag: TimelinePillDragState(
                target: .audio("aud_1"),
                mode: .resizeTrailing,
                originalStartSec: 2.0,
                originalEndSec: 6.0,
                deltaSec: 3.0,
                didDrag: true
            ),
            target: .audio("aud_1"),
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration
        )
        XCTAssertEqual(trailOut.startSec, 2.0, accuracy: 0.001)
        XCTAssertEqual(trailOut.endSec, 9.0, accuracy: 0.001)

        let trailClampMin = TimelinePillDragState.resolvedSpan(
            drag: TimelinePillDragState(
                target: .audio("aud_1"),
                mode: .resizeTrailing,
                originalStartSec: 2.0,
                originalEndSec: 6.0,
                deltaSec: -10.0,
                didDrag: true
            ),
            target: .audio("aud_1"),
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration,
            minDurationSec: 0.25
        )
        XCTAssertEqual(trailClampMin.startSec, 2.0, accuracy: 0.001)
        XCTAssertEqual(trailClampMin.endSec, 2.25, accuracy: 0.001)

        let trailClampMax = TimelinePillDragState.resolvedSpan(
            drag: TimelinePillDragState(
                target: .trim(0),
                mode: .resizeTrailing,
                originalStartSec: 2.0,
                originalEndSec: 6.0,
                deltaSec: 50.0,
                didDrag: true
            ),
            target: .trim(0),
            startSec: 2.0,
            endSec: 6.0,
            timelineDuration: duration,
            minDurationSec: 0.02
        )
        XCTAssertEqual(trailClampMax.startSec, 2.0, accuracy: 0.001)
        XCTAssertEqual(trailClampMax.endSec, 24.0, accuracy: 0.001)
    }

    func testTimelineClipReorderAndDeleteEndToEndViaRustCoreFFIWithUndoRedo() {
        let controller = AppDocumentController(document: makeThreeClipDocument())
        XCTAssertEqual(controller.document.timeline.clips.map(\.id), ["clip_1", "clip_2", "clip_3"])
        XCTAssertEqual(controller.totalDurationSec, 24.0, accuracy: 0.001)

        // 1) Reorder clip_3 to index 0 -> contiguous repacking + Undo/Redo.
        let reorderOutcome = controller.applyCoreCommand([
            "type": "reorderClip",
            "clipId": "clip_3",
            "toIndex": 0,
        ])
        XCTAssertNotNil(reorderOutcome)
        XCTAssertEqual(controller.document.timeline.clips.map(\.id), ["clip_3", "clip_1", "clip_2"])
        XCTAssertEqual(controller.document.timeline.clips[0].timelineStartSec, 0.0, accuracy: 0.001)
        XCTAssertEqual(controller.document.timeline.clips[0].timelineEndSec, 8.0, accuracy: 0.001)
        XCTAssertEqual(controller.document.timeline.clips[1].timelineStartSec, 8.0, accuracy: 0.001)
        XCTAssertEqual(controller.document.timeline.clips[1].timelineEndSec, 16.0, accuracy: 0.001)
        XCTAssertEqual(controller.document.timeline.clips[2].timelineStartSec, 16.0, accuracy: 0.001)
        XCTAssertEqual(controller.document.timeline.clips[2].timelineEndSec, 24.0, accuracy: 0.001)

        controller.undo()
        XCTAssertEqual(controller.document.timeline.clips.map(\.id), ["clip_1", "clip_2", "clip_3"])
        controller.redo()
        XCTAssertEqual(controller.document.timeline.clips.map(\.id), ["clip_3", "clip_1", "clip_2"])

        // 2) Delete trailing clip_2 while playhead sits inside it -> ripple-pack & playhead clamp.
        controller.seek(to: 22.0)
        XCTAssertEqual(controller.timelineSec, 22.0, accuracy: 0.001)
        let deleteLastOutcome = controller.applyCoreCommand([
            "type": "deleteClip",
            "clipId": "clip_2",
        ])
        XCTAssertNotNil(deleteLastOutcome)
        XCTAssertEqual(controller.document.timeline.clips.map(\.id), ["clip_3", "clip_1"])
        XCTAssertEqual(controller.totalDurationSec, 16.0, accuracy: 0.001)
        XCTAssertEqual(controller.timelineSec, 16.0, accuracy: 0.001)

        // 3) Delete leading clip_3 -> clip_1 packs back to [0, 8].
        let deleteFirstOutcome = controller.applyCoreCommand([
            "type": "deleteClip",
            "clipId": "clip_3",
        ])
        XCTAssertNotNil(deleteFirstOutcome)
        XCTAssertEqual(controller.document.timeline.clips.map(\.id), ["clip_1"])
        XCTAssertEqual(controller.document.timeline.clips[0].timelineStartSec, 0.0, accuracy: 0.001)
        XCTAssertEqual(controller.document.timeline.clips[0].timelineEndSec, 8.0, accuracy: 0.001)
        XCTAssertEqual(controller.totalDurationSec, 8.0, accuracy: 0.001)

        // Undo both deletes and verify full restoration.
        controller.undo()
        XCTAssertEqual(controller.document.timeline.clips.map(\.id), ["clip_3", "clip_1"])
        XCTAssertEqual(controller.totalDurationSec, 16.0, accuracy: 0.001)
        controller.undo()
        XCTAssertEqual(controller.document.timeline.clips.map(\.id), ["clip_3", "clip_1", "clip_2"])
        XCTAssertEqual(controller.totalDurationSec, 24.0, accuracy: 0.001)

        // 4) An inserted-speech clip moves like any other.
        var docWithSpeech = makeThreeClipDocument()
        docWithSpeech.timeline.clips[1].insertedSpeech = .object([
            "text": .string("Inserted line"),
            "provider": .string("test"),
            "parentSourceAssetId": .string("asset_screen_1"),
            "splitSourceSec": .double(8.0),
        ])
        let speechController = AppDocumentController(document: docWithSpeech)
        let moved = speechController.applyCoreCommand([
            "type": "reorderClip",
            "clipId": "clip_2",
            "toIndex": 0,
        ])
        XCTAssertNotNil(moved)
        XCTAssertEqual(speechController.document.timeline.clips.map(\.id), ["clip_2", "clip_1", "clip_3"])
    }

    // MARK: - 4. Cursor Style, `.osPlain` Full-Bounds Hit-Testing, Window Tooltips & Inspector `?` Help

    func testOSCursorKindResolutionAndDisabledStateArrowFallback() {
        let allKinds: [OSCursorKind] = [
            .default,
            .interactive,
            .text,
            .columnResize,
            .rowResize,
            .grabIdle,
            .grabActive,
        ]

        // Enabled + environment enabled preserves every semantic cursor role.
        for kind in allKinds {
            XCTAssertEqual(OSCursorKind.resolved(kind, enabled: true, environmentEnabled: true), kind)
        }

        // Disabled via explicit `enabled: false` OR SwiftUI `.disabled(true)` (`environmentEnabled: false`)
        // MUST always resolve to `.default` arrow (never pointing hand).
        for kind in allKinds {
            let explicitDisabled = OSCursorKind.resolved(kind, enabled: false, environmentEnabled: true)
            XCTAssertEqual(explicitDisabled, .default)
            XCTAssertEqual(explicitDisabled.legacyNSCursor, .arrow)

            let envDisabled = OSCursorKind.resolved(kind, enabled: true, environmentEnabled: false)
            XCTAssertEqual(envDisabled, .default)
            XCTAssertEqual(envDisabled.legacyNSCursor, .arrow)

            let bothDisabled = OSCursorKind.resolved(kind, enabled: false, environmentEnabled: false)
            XCTAssertEqual(bothDisabled, .default)
            XCTAssertEqual(bothDisabled.legacyNSCursor, .arrow)
        }

        // Exact legacy NSCursor mapping for macOS 13-14.
        XCTAssertEqual(OSCursorKind.default.legacyNSCursor, .arrow)
        XCTAssertEqual(OSCursorKind.interactive.legacyNSCursor, .pointingHand)
        XCTAssertEqual(OSCursorKind.text.legacyNSCursor, .iBeam)
        XCTAssertEqual(OSCursorKind.columnResize.legacyNSCursor, .resizeLeftRight)
        XCTAssertEqual(OSCursorKind.rowResize.legacyNSCursor, .resizeUpDown)
        XCTAssertEqual(OSCursorKind.grabIdle.legacyNSCursor, .openHand)
        XCTAssertEqual(OSCursorKind.grabActive.legacyNSCursor, .closedHand)

        #if compiler(>=6.0)
        if #available(macOS 15.0, *) {
            for kind in allKinds {
                _ = kind.nativePointerStyle
            }
        }
        #endif
    }

    func testOSInteractivePlainButtonStyleAcceptsOffStrokeClicksInsideIconBounds() throws {
        _ = NSApplication.shared
        var clickCount = 0
        let root = ZStack {
            Button {
                clickCount += 1
            } label: {
                LucideIconView("close", size: 14, strokeWidth: 2.0, fallback: "xmark")
                    .frame(width: 28, height: 28)
            }
            .buttonStyle(.osPlain)
        }
        .frame(width: 100, height: 100)

        let rect = NSRect(x: 0, y: 0, width: 100, height: 100)
        let window = NSWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        let host = NSHostingView(rootView: root)
        host.frame = rect
        window.contentView = host
        window.alphaValue = 0
        window.isReleasedWhenClosed = false
        window.orderFront(nil)
        defer { window.orderOut(nil) }

        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()

        // Click at (midX + 9, midY - 9): inside the 28x28 button frame, completely off the 14x14 `×` strokes.
        let offStrokePoint = NSPoint(x: rect.midX + 9, y: rect.midY - 9)
        window.sendEvent(try makeMouseEvent(type: .leftMouseDown, location: offStrokePoint, windowNumber: window.windowNumber))
        window.sendEvent(try makeMouseEvent(type: .leftMouseUp, location: offStrokePoint, windowNumber: window.windowNumber))
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        XCTAssertEqual(clickCount, 1, ".osPlain icon buttons must hit-test their full frame, not only vector strokes")
    }

    func testEditorMainWindowControllerEnablesInactiveTooltipsAndUnifiedToolbar() throws {
        _ = NSApplication.shared
        let windowController = EditorMainWindowController()
        windowController.show()
        XCTAssertFalse(try XCTUnwrap(windowController.window).isReleasedWhenClosed)
        windowController.window?.alphaValue = 0
        defer {
            windowController.controller.dirty = false
            windowController.window?.isReleasedWhenClosed = false
            windowController.window?.delegate = nil
            windowController.hide()
            windowController.window?.contentView = nil
        }

        let win = try XCTUnwrap(windowController.window)
        XCTAssertTrue(win.allowsToolTipsWhenApplicationIsInactive, "Main editor window must enable tooltips when inactive")
        XCTAssertTrue(win.acceptsMouseMovedEvents, "Main editor window must accept mouseMoved events for reliable tooltips")
        XCTAssertFalse(win.isMovableByWindowBackground)
        XCTAssertEqual(win.title, "OpenScreen Studio")
        XCTAssertNotNil(win.toolbar)
        XCTAssertEqual(win.toolbarStyle, .unified)

        windowController.hide()
        XCTAssertFalse(windowController.isVisible)
    }

    func testReopeningStudioAfterCloseReusesItsOwnedWindow() throws {
        _ = NSApplication.shared
        let editor = EditorMainWindowController()
        editor.show()
        defer {
            editor.hide()
            editor.window?.delegate = nil
            editor.window?.contentView = nil
        }
        let window = try XCTUnwrap(editor.window)
        XCTAssertFalse(window.isReleasedWhenClosed)
        editor.controller.dirty = false
        window.performClose(nil)
        XCTAssertFalse(editor.isVisible)
        editor.show()
        XCTAssertTrue(editor.isVisible)
        XCTAssertTrue(editor.window === window)
    }

    func testMACL4EditorMainWindowRegistersNativeAppKitToolTips() throws {
        _ = NSApplication.shared
        let windowController = EditorMainWindowController()
        windowController.controller.document = AppDocumentController.makeSampleDemoDocument()
        windowController.show()
        windowController.window?.isReleasedWhenClosed = false
        windowController.window?.alphaValue = 0
        defer {
            windowController.controller.dirty = false
            windowController.window?.isReleasedWhenClosed = false
            windowController.window?.delegate = nil
            windowController.hide()
            windowController.window?.contentView = nil
        }

        let win = try XCTUnwrap(windowController.window)
        XCTAssertTrue(win.acceptsMouseMovedEvents)
        XCTAssertTrue(win.allowsToolTipsWhenApplicationIsInactive)

        RunLoop.main.run(until: Date().addingTimeInterval(0.08))
        windowController.syncToolTipsImmediatelyForTesting()
        let firstCount = windowController.registeredToolTipCount
        let texts = Set(windowController.registeredToolTipTexts)
        XCTAssertGreaterThan(
            firstCount,
            10,
            "EditorToolTipContainerView must register native AppKit ToolTipTags for Studio .help(osNative:) controls (\(windowController.lastToolTipSyncDiagnostics))"
        )
        let i18n = LocalizationManager.shared
        XCTAssertTrue(
            texts.contains(i18n.string("topbar.aiChat")),
            "TopBar AI Chat tooltip must be registered (\(windowController.lastToolTipSyncDiagnostics))"
        )
        XCTAssertTrue(
            texts.contains(i18n.string("topbar.presets")),
            "TopBar Presets tooltip must be registered (\(windowController.lastToolTipSyncDiagnostics))"
        )
        XCTAssertTrue(
            texts.contains(i18n.currentLocale.hasPrefix("fr") ? "Importer un fichier audio" : "Import audio file"),
            "Timeline toolbar tooltip must be registered (\(windowController.lastToolTipSyncDiagnostics))"
        )
        let panelHelp = i18n.currentLocale.hasPrefix("fr") ? "Aide du panneau" : "Panel help"
        XCTAssertTrue(
            texts.contains(panelHelp),
            "Inspector Panel help tooltip must be registered (\(windowController.lastToolTipSyncDiagnostics))"
        )

        XCTAssertTrue(
            texts.contains(i18n.string("timeline.addZoom")),
            "Timeline Add zoom tooltip must be registered (\(windowController.lastToolTipSyncDiagnostics))"
        )
        XCTAssertTrue(
            texts.contains(i18n.string("facet.effects")),
            "Right Rail Composition tooltip must be registered (\(windowController.lastToolTipSyncDiagnostics))"
        )
        XCTAssertFalse(
            texts.contains("1.0×"),
            "Zoom slider must not leak a bare 1.0× tooltip onto the window (\(windowController.lastToolTipSyncDiagnostics))"
        )

        // Second sync with unchanged layout must be idempotent (never drops or churns tooltip tags)
        windowController.syncToolTipsImmediatelyForTesting()
        XCTAssertEqual(windowController.registeredToolTipCount, firstCount)

        // Regression (J8): setting `hostingView.toolTip` during hover dwell must never cause
        // `syncToolTipsNow()` to reject all SwiftUI anchors via `hitView?.toolTip`.
        win.contentView?.subviews.first?.toolTip = i18n.string("topbar.aiChat")
        windowController.syncToolTipsImmediatelyForTesting()
        XCTAssertEqual(
            windowController.registeredToolTipCount,
            firstCount,
            "Active hostingView.toolTip must never wipe registered SwiftUI tooltips (\(windowController.lastToolTipSyncDiagnostics))"
        )
        win.contentView?.subviews.first?.toolTip = nil

        // Overlay layer isolation: opening Export modal must only expose layer-2 modal tooltips,
        // never leaking base Editor tooltips behind the dark scrim.
        windowController.show(initialModal: .export)
        windowController.window?.isReleasedWhenClosed = false
        windowController.window?.alphaValue = 0
        RunLoop.main.run(until: Date().addingTimeInterval(0.08))
        windowController.syncToolTipsImmediatelyForTesting()
        let modalTexts = Set(windowController.registeredToolTipTexts)
        XCTAssertFalse(
            modalTexts.contains(i18n.string("topbar.aiChat")),
            "Base Editor tooltips behind modal scrim must be suppressed while Export modal is open"
        )
        XCTAssertTrue(
            modalTexts.contains(i18n.string("export.cancel")),
            "Export modal close tooltip must remain registered on modal layer (\(windowController.lastToolTipSyncDiagnostics))"
        )
    }

    func testMACL1InactiveHUDPanelCursorCoordinatorResolvesGripButtonsAndChrome() throws {
        _ = NSApplication.shared
        _ = HUDBackgroundCursorSupport.enableIfAvailable()

        let configDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-hud-cursor-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: configDir) }

        let services = AppServicesStore(configDir: configDir, secretStore: InMemorySecretStore())
        let hud = FloatingHUDController()
        let capture = NativeScreenCaptureManager()
        let webcam = WebcamCaptureManager()
        let i18n = LocalizationManager(locale: "en")

        hud.show(capture: capture, webcam: webcam, i18n: i18n, services: services)
        hud.panel?.isReleasedWhenClosed = false
        hud.panel?.alphaValue = 0
        defer { hud.hide() }

        let panel = try XCTUnwrap(hud.panel)
        RunLoop.main.run(until: Date().addingTimeInterval(0.06))
        hud.syncPanelSizeToFittingContent()

        // Far outside panel bounds resolves cleanly to `.default` arrow
        XCTAssertEqual(panel.resolveCursorKind(atWindowPoint: NSPoint(x: -20, y: -20)), .default)

        // Left grip handle area resolves to `.grabIdle` (openHand) even without activating NSApp
        let midY = panel.frame.height * 0.5
        let gripKind = panel.resolveCursorKind(atWindowPoint: NSPoint(x: 24, y: midY))
        XCTAssertEqual(gripKind, .grabIdle, "HUD drag grip must resolve to .grabIdle even while inactive")

        // Sweep across button row to confirm enabled buttons resolve to `.interactive` (pointingHand)
        var sawInteractive = false
        var x: CGFloat = 55
        while x < panel.frame.width - 20 {
            if panel.resolveCursorKind(atWindowPoint: NSPoint(x: x, y: midY)) == .interactive {
                sawInteractive = true
                break
            }
            x += 12
        }
        XCTAssertTrue(sawInteractive, "Enabled HUD buttons must resolve to .interactive even while inactive")
    }

    func testMACL5EscapeClosesVisiblePopoverBeforeSettingsModal() {
        _ = NSApplication.shared

        // 1) When an AppKit/SwiftUI popover (e.g. Sync Mode `?`) is visible inside Settings,
        //    first Escape must pass through so ONLY the popover closes while Settings stays open!
        let firstPress = EditorKeyboardRouter.routeEscape(
            isCapturingShortcut: false,
            hasVisiblePopover: true,
            activeModal: .aiSettings,
            openMenu: .none,
            hasSelection: false
        )
        XCTAssertEqual(firstPress, .passThrough)

        // 2) Once the popover is dismissed, second Escape closes the Settings modal.
        let secondPress = EditorKeyboardRouter.routeEscape(
            isCapturingShortcut: false,
            hasVisiblePopover: false,
            activeModal: .aiSettings,
            openMenu: .none,
            hasSelection: false
        )
        XCTAssertEqual(secondPress, .closeModal)

        // 3) Ordinary NSWindow and FloatingHUDPopoverPanel must NOT be mistaken for a SwiftUI NSPopover.
        let regularWin = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 120),
            styleMask: .borderless,
            backing: .buffered,
            defer: false
        )
        regularWin.isReleasedWhenClosed = false
        XCTAssertFalse(EditorKeyboardRouter.isAppKitPopoverWindow(regularWin))

        let hudPop = FloatingHUDPopoverPanel(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 120),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        hudPop.isReleasedWhenClosed = false
        XCTAssertFalse(EditorKeyboardRouter.isAppKitPopoverWindow(hudPop))
        XCTAssertFalse(EditorKeyboardRouter.hasVisibleAppKitPopover(for: regularWin, allWindows: [regularWin, hudPop]))
    }

    func testFloatingInspectorHelpContentCoversAllFiveFacetsInEnglishAndFrench() throws {
        _ = NSApplication.shared
        let configDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-inspector-help-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: configDir) }

        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let services = AppServicesStore(configDir: configDir, secretStore: InMemorySecretStore())
        let enInspector = FloatingInspectorView(
            controller: controller,
            i18n: LocalizationManager(locale: "en"),
            services: services
        )
        let frInspector = FloatingInspectorView(
            controller: controller,
            i18n: LocalizationManager(locale: "fr"),
            services: services
        )

        let canonicalFiveFacets: [InspectorFacet] = [.effects, .layout, .audio, .cursor, .transcript]
        var enDescriptions = Set<String>()
        var frDescriptions = Set<String>()

        for facet in InspectorFacet.allCases {
            let enTitle = enInspector.facetHelpTitle(for: facet)
            let enDesc = enInspector.facetHelpDescription(for: facet)
            let frTitle = frInspector.facetHelpTitle(for: facet)
            let frDesc = frInspector.facetHelpDescription(for: facet)

            XCTAssertFalse(enTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            XCTAssertFalse(enTitle.hasPrefix("facet."), "Unresolved localization key for EN facet \(facet)")
            XCTAssertGreaterThanOrEqual(enDesc.count, 25, "Expected descriptive EN help for facet \(facet)")

            XCTAssertFalse(frTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            XCTAssertFalse(frTitle.hasPrefix("facet."), "Unresolved localization key for FR facet \(facet)")
            XCTAssertGreaterThanOrEqual(frDesc.count, 25, "Expected descriptive FR help for facet \(facet)")
            XCTAssertNotEqual(enDesc, frDesc, "Expected localized FR help copy distinct from EN for facet \(facet)")
        }

        // `.effects` and `.background` share canonical Effects help metadata.
        XCTAssertEqual(enInspector.facetHelpTitle(for: .effects), enInspector.facetHelpTitle(for: .background))
        XCTAssertEqual(enInspector.facetHelpDescription(for: .effects), enInspector.facetHelpDescription(for: .background))

        for facet in canonicalFiveFacets {
            enDescriptions.insert(enInspector.facetHelpDescription(for: facet))
            frDescriptions.insert(frInspector.facetHelpDescription(for: facet))
        }
        XCTAssertEqual(enDescriptions.count, 5, "All 5 inspector facets must have distinct EN help text")
        XCTAssertEqual(frDescriptions.count, 5, "All 5 inspector facets must have distinct FR help text")

        // Smoke-mount FloatingInspectorView in an offscreen NSWindow across all 5 facets.
        let rect = NSRect(x: 0, y: 0, width: 520, height: 520)
        let window = NSWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        let host = NSHostingView(rootView: enInspector)
        host.frame = rect
        window.contentView = host
        window.alphaValue = 0
        window.isReleasedWhenClosed = false
        window.orderBack(nil)
        defer { window.orderOut(nil) }

        for facet in canonicalFiveFacets {
            controller.selectedFacet = facet
            controller.inspectorOpen = true
            host.layoutSubtreeIfNeeded()
        }
    }

    func testCountdownOverlayCentersOnDisplayIsTransparentAndUnclipped() throws {
        _ = NSApplication.shared

        // 1) Pure geometry: centered strictly on display midpoint (never bottom-left origin)
        let displays = [
            CGRect(x: 0, y: 0, width: 1440, height: 900),
            CGRect(x: 0, y: 0, width: 1920, height: 1080),
            CGRect(x: 1920, y: 120, width: 2560, height: 1440),
        ]
        for display in displays {
            let frame = CountdownOverlayGeometry.centeredPanelFrame(on: display)
            XCTAssertEqual(frame.size, CountdownOverlayGeometry.panelSize)
            XCTAssertEqual(frame.midX, display.midX, accuracy: 1.0, "Countdown must center horizontally on display \(display)")
            XCTAssertEqual(frame.midY, display.midY, accuracy: 1.0, "Countdown must center vertically on display \(display)")
            XCTAssertGreaterThan(frame.minX, display.minX + 100, "Countdown must never sit at bottom-left origin")
            XCTAssertGreaterThan(frame.minY, display.minY + 100, "Countdown must never sit at bottom-left origin")
        }

        // 2) Ring bounds (including full stroke width) fit strictly inside panel bounds with >= 16pt margin on all 4 sides
        let panelBounds = CGRect(origin: .zero, size: CountdownOverlayGeometry.panelSize)
        let ringBounds = CountdownOverlayGeometry.ringBoundsInPanel()
        XCTAssertTrue(panelBounds.contains(ringBounds), "Countdown ring must stay strictly inside panel bounds")
        XCTAssertGreaterThanOrEqual(ringBounds.minX, 16.0, "Left ring margin must be >= 16pt")
        XCTAssertGreaterThanOrEqual(panelBounds.maxX - ringBounds.maxX, 16.0, "Right ring margin must be >= 16pt")
        XCTAssertGreaterThanOrEqual(ringBounds.minY, 16.0, "Top ring margin must be >= 16pt")
        XCTAssertGreaterThanOrEqual(panelBounds.maxY - ringBounds.maxY, 16.0, "Bottom ring margin must be >= 16pt")

        // 3) Live panel verification: full target-display transparent click-through NSPanel + marquee ring (PR #1632)
        let countdown = CountdownOverlayController.shared
        var completed = false
        countdown.startCountdown(seconds: 3) {
            completed = true
        }
        countdown.panel?.isReleasedWhenClosed = false
        countdown.panel?.alphaValue = 0
        defer { countdown.cancel() }

        let livePanel = try XCTUnwrap(countdown.panel)
        XCTAssertFalse(livePanel.isOpaque, "Countdown panel must be non-opaque")
        XCTAssertEqual(livePanel.backgroundColor, .clear, "Countdown panel background must be clear")
        XCTAssertFalse(livePanel.hasShadow, "Countdown panel must disable rectangular window shadow")
        XCTAssertTrue(livePanel.ignoresMouseEvents, "Countdown panel must remain click-through")
        XCTAssertEqual(countdown.currentPhase, .counting(remaining: 3))

        let expectedDisplay = CountdownOverlayGeometry.resolveTargetOverlayFrame(
            targetDisplayID: nil,
            selectedSource: NativeScreenCaptureManager.shared.selectedSource,
            hudScreen: FloatingHUDController.shared.panel?.screen
        )
        XCTAssertEqual(livePanel.frame.width, expectedDisplay.width, accuracy: 2.0)
        XCTAssertEqual(livePanel.frame.height, expectedDisplay.height, accuracy: 2.0)
        XCTAssertEqual(livePanel.frame.midX, expectedDisplay.midX, accuracy: 2.0)
        XCTAssertEqual(livePanel.frame.midY, expectedDisplay.midY, accuracy: 2.0)
        XCTAssertEqual(livePanel.contentView?.layer?.isOpaque, false)

        let marqueeStart = CountdownOverlayController.sampleMarquee(elapsedMs: 0)
        XCTAssertFalse(marqueeStart.finished)
        XCTAssertEqual(marqueeStart.borderPx, 6.0, accuracy: 0.01)
        XCTAssertEqual(marqueeStart.cornerRadiusPx, 24.0, accuracy: 0.01)
        let marqueeEnd = CountdownOverlayController.sampleMarquee(
            elapsedMs: CountdownOverlayGeometry.recordingMarqueeTotalMs
        )
        XCTAssertTrue(marqueeEnd.finished)

        countdown.cancel()
        XCTAssertNil(countdown.panel)
        XCTAssertEqual(countdown.currentPhase, .hidden)
        XCTAssertFalse(completed)
    }

    func testHUDPopoverContourUsesSingleContinuousMaskAndSyncedBounds() throws {
        _ = NSApplication.shared

        // 1) Pure root-view host contract: embedded view & root stay masked to continuous cornerRadius across resizes
        let embedded = NSView(frame: NSRect(x: 0, y: 0, width: 360, height: 420))
        let radius = FloatingHUDController.popoverCornerRadius(for: .deviceSettings)
        let root = OpenScreenFloatingGlassHost.makePanelRootView(
            wrapping: embedded,
            size: CGSize(width: 360, height: 420),
            cornerRadius: radius,
            tintColor: OpenScreenFloatingGlassHost.defaultFloatingPopoverTint,
            opaqueFill: NSColor(srgbRed: 0.1, green: 0.12, blue: 0.15, alpha: 1.0),
            opaqueBorder: NSColor.white.withAlphaComponent(0.14)
        )
        XCTAssertTrue(embedded.wantsLayer)
        XCTAssertEqual(embedded.layer?.cornerRadius, radius)
        XCTAssertEqual(embedded.layer?.cornerCurve, .continuous)
        XCTAssertEqual(embedded.layer?.masksToBounds, true)
        XCTAssertEqual(embedded.layer?.isOpaque, false)
        XCTAssertEqual(root.frame.size, CGSize(width: 360, height: 420))

        // Resize via syncPanelRootView and confirm root + embedded frames and continuous mask stay locked
        let nextRadius = FloatingHUDController.popoverCornerRadius(for: .language)
        OpenScreenFloatingGlassHost.syncPanelRootView(
            root,
            wrapping: embedded,
            size: CGSize(width: 224, height: 330),
            cornerRadius: nextRadius
        )
        XCTAssertEqual(root.frame.size, CGSize(width: 224, height: 330))
        XCTAssertEqual(embedded.frame.size, CGSize(width: 224, height: 330))
        XCTAssertEqual(embedded.layer?.cornerRadius, nextRadius)
        XCTAssertEqual(embedded.layer?.cornerCurve, .continuous)
        XCTAssertEqual(embedded.layer?.masksToBounds, true)

        // 2) Live Device Settings popover panel check (non-opaque, clear bg, exact synced root bounds)
        let configDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-hud-popover-contour-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: configDir) }

        let hud = FloatingHUDController()
        let capture = NativeScreenCaptureManager()
        let webcam = WebcamCaptureManager()
        let i18n = LocalizationManager(locale: "en")
        let services = AppServicesStore(configDir: configDir, secretStore: InMemorySecretStore())

        hud.show(capture: capture, webcam: webcam, i18n: i18n, services: services)
        hud.panel?.isReleasedWhenClosed = false
        hud.panel?.alphaValue = 0
        defer { hud.hide() }

        hud.togglePopover(.deviceSettings)
        hud.popoverPanel?.isReleasedWhenClosed = false
        hud.popoverPanel?.alphaValue = 0
        let popPanel = try XCTUnwrap(hud.popoverPanel)
        XCTAssertFalse(popPanel.isOpaque)
        XCTAssertEqual(popPanel.backgroundColor, .clear)
        let popRoot = try XCTUnwrap(popPanel.contentView)
        XCTAssertEqual(popRoot.frame.size.width, popPanel.frame.size.width, accuracy: 0.5)
        XCTAssertEqual(popRoot.frame.size.height, popPanel.frame.size.height, accuracy: 0.5)

        hud.syncPopoverSizeToFittingContent()
        XCTAssertEqual(popRoot.frame.size.width, popPanel.frame.size.width, accuracy: 0.5)
        XCTAssertEqual(popRoot.frame.size.height, popPanel.frame.size.height, accuracy: 0.5)
    }

    @MainActor
    func testFilterNonOverlappingZoomsDropsOverlapsAndKeepsAdjacentOrSeparate() throws {
        let existing: [AxcutZoomRegionModel] = [
            AxcutZoomRegionModel(id: "z_1", startMs: 2000, endMs: 4000),
            AxcutZoomRegionModel(id: "z_2", startMs: 8000, endMs: 10000),
        ]
        let plannedJSON = """
        [
          {"id":"p_partial_left","startMs":1500,"endMs":2500,"clipId":"clip_1","depth":2,"focus":{"cx":0.5,"cy":0.5}},
          {"id":"p_inside","startMs":2500,"endMs":3500,"clipId":"clip_1","depth":2,"focus":{"cx":0.5,"cy":0.5}},
          {"id":"p_touching_right","startMs":4000,"endMs":5500,"clipId":"clip_1","depth":2,"focus":{"cx":0.5,"cy":0.5}},
          {"id":"p_intra_overlap","startMs":5000,"endMs":6200,"clipId":"clip_1","depth":2,"focus":{"cx":0.5,"cy":0.5}},
          {"id":"p_separate","startMs":6000,"endMs":7500,"clipId":"clip_1","depth":2,"focus":{"cx":0.5,"cy":0.5}},
          {"id":"p_exact","startMs":8000,"endMs":10000,"clipId":"clip_1","depth":2,"focus":{"cx":0.5,"cy":0.5}},
          {"id":"p_touching_left","startMs":7500,"endMs":8000,"clipId":"clip_1","depth":2,"focus":{"cx":0.5,"cy":0.5}}
        ]
        """
        let planned = try JSONDecoder().decode([PlannedZoomRegionDTO].self, from: Data(plannedJSON.utf8))
        let accepted = AppDocumentController.filterNonOverlappingZooms(existing: existing, planned: planned)
        XCTAssertEqual(accepted.map(\.id), ["p_touching_right", "p_separate", "p_touching_left"])
        XCTAssertEqual(accepted.count, 3)
    }

    @MainActor
    func testNarrationOvertypeRefreshesLiveCaptionsAndCoreDocumentSynchronously() throws {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        controller.updateCaptionSettings { $0.enabled = true }

        var previewRenders = 0
        controller.onPreviewNeedsRender = {
            previewRenders += 1
        }

        let editor = controller.narration
        editor.reload(controller)
        let sheet = try XCTUnwrap(editor.sheet)
        let scalars = Array(sheet.text.unicodeScalars)
        let wordPiece = try XCTUnwrap(sheet.pieces.first { piece in
            guard !piece.silence, piece.start >= 0, piece.end <= scalars.count else { return false }
            let slice = String(String.UnicodeScalarView(scalars[piece.start..<piece.end]))
            return slice == "Welcome"
        })

        let revisionBefore = controller.coreDocumentRevision
        previewRenders = 0

        let nextSheet = editor.perform([
            "edit": [
                "op": "write",
                "mode": "overtype",
                "target": ["start": wordPiece.start, "end": wordPiece.end],
                "text": "Zebra",
            ],
            "continue": false,
            "forward": false,
        ])
        XCTAssertNotNil(nextSheet)
        XCTAssertNil(editor.notice)
        XCTAssertTrue(controller.captionSettings.enabled, "Overtype edit must preserve legacyEditor.captions")
        XCTAssertGreaterThan(controller.coreDocumentRevision, revisionBefore, "Overtype edit must rebuild coreDocument and bump coreDocumentRevision")
        XCTAssertGreaterThan(previewRenders, 0, "Overtype edit must request an immediate live preview repaint")
        XCTAssertTrue(
            controller.document.transcripts.flatMap(\.words).contains { $0.text.contains("Zebra") },
            "Overtype edit must update controller.document.transcripts synchronously without clicking Regenerate"
        )
        let coreJSON = try XCTUnwrap(try controller.currentCoreDocument?.toJSON())
        XCTAssertTrue(coreJSON.contains("Zebra"), "Rebuilt coreDocument must contain overtyped text for live caption rendering")
    }

    func testFloatingHUDPanelsNeverHideOnDeactivate() throws {
        _ = NSApplication.shared

        let hudPanel = FloatingHUDPanel(
            contentRect: NSRect(x: 0, y: 0, width: 668, height: 52),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        hudPanel.isReleasedWhenClosed = false
        XCTAssertFalse(
            hudPanel.hidesOnDeactivate,
            "FloatingHUDPanel must disable hidesOnDeactivate so switching apps never hides the HUD"
        )

        let popoverPanel = FloatingHUDPopoverPanel(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 280),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        popoverPanel.isReleasedWhenClosed = false
        XCTAssertFalse(
            popoverPanel.hidesOnDeactivate,
            "FloatingHUDPopoverPanel must disable hidesOnDeactivate so switching apps never hides HUD popovers"
        )

        let configDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-hud-hides-on-deactivate-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: configDir) }

        let hud = FloatingHUDController()
        let capture = NativeScreenCaptureManager()
        let webcam = WebcamCaptureManager()
        let i18n = LocalizationManager(locale: "en")
        let services = AppServicesStore(configDir: configDir, secretStore: InMemorySecretStore())

        hud.show(capture: capture, webcam: webcam, i18n: i18n, services: services)
        hud.panel?.isReleasedWhenClosed = false
        hud.panel?.alphaValue = 0
        defer { hud.hide() }

        XCTAssertFalse(try XCTUnwrap(hud.panel).hidesOnDeactivate)

        hud.togglePopover(.language)
        hud.popoverPanel?.isReleasedWhenClosed = false
        hud.popoverPanel?.alphaValue = 0
        XCTAssertFalse(try XCTUnwrap(hud.popoverPanel).hidesOnDeactivate)
    }

    func testInteractivePlainButtonStyleFeedbackMetrics() {
        // Disabled buttons must always return strictly neutral metrics even if hovered or pressed.
        XCTAssertEqual(
            OSInteractivePlainFeedbackMetrics.resolve(
                isEnabled: false,
                isHovered: true,
                isPressed: true,
                reduceMotion: false
            ),
            .neutral
        )
        XCTAssertEqual(
            OSInteractivePlainFeedbackMetrics.resolve(
                isEnabled: false,
                isHovered: true,
                isPressed: false,
                reduceMotion: true
            ),
            .neutral
        )

        // Idle enabled button stays neutral.
        XCTAssertEqual(
            OSInteractivePlainFeedbackMetrics.resolve(
                isEnabled: true,
                isHovered: false,
                isPressed: false,
                reduceMotion: false
            ),
            .neutral
        )

        // Hover lifts brightness subtly without dimming opacity or scaling.
        let hovered = OSInteractivePlainFeedbackMetrics.resolve(
            isEnabled: true,
            isHovered: true,
            isPressed: false,
            reduceMotion: false
        )
        XCTAssertEqual(hovered.opacity, 1.0, accuracy: 0.0001)
        XCTAssertGreaterThan(hovered.brightness, 0.0)
        XCTAssertEqual(hovered.scale, 1.0, accuracy: 0.0001)

        // Pressed dims opacity, darkens brightness subtly, and scales slightly when motion is allowed.
        let pressed = OSInteractivePlainFeedbackMetrics.resolve(
            isEnabled: true,
            isHovered: true,
            isPressed: true,
            reduceMotion: false
        )
        XCTAssertLessThan(pressed.opacity, 1.0)
        XCTAssertLessThan(pressed.brightness, 0.0)
        XCTAssertLessThan(pressed.scale, 1.0)
        XCTAssertGreaterThan(pressed.scale, 0.95)

        // Reduce Motion keeps opacity/brightness tactile press feedback while disabling scale.
        let pressedReduced = OSInteractivePlainFeedbackMetrics.resolve(
            isEnabled: true,
            isHovered: true,
            isPressed: true,
            reduceMotion: true
        )
        XCTAssertEqual(pressedReduced.opacity, pressed.opacity, accuracy: 0.0001)
        XCTAssertEqual(pressedReduced.brightness, pressed.brightness, accuracy: 0.0001)
        XCTAssertEqual(pressedReduced.scale, 1.0, accuracy: 0.0001)
    }

    // MARK: - RTL Slider & Transcript Playhead Regressions

    func testV4SliderViewRTLDirectionMappingAndVisualPixels() throws {
        let width: CGFloat = 200
        let range: ClosedRange<Double> = 0...100

        // Pure geometry round-trip: clicking at the rendered thumb center preserves value in both LTR and RTL.
        for isRTL in [false, true] {
            for value in [0.0, 25.0, 50.0, 75.0, 100.0] {
                let thumbX = V4SliderView.thumbCenterX(value: value, range: range, width: width, isRTL: isRTL)
                let frac = V4SliderView.normalizedFraction(locationX: thumbX, width: width, isRTL: isRTL)
                XCTAssertEqual(frac * 100.0, value, accuracy: 1e-6, "isRTL=\(isRTL) value=\(value)")
            }
            // Out-of-bounds pointer drags clamp cleanly.
            XCTAssertEqual(V4SliderView.normalizedFraction(locationX: -40, width: width, isRTL: isRTL), isRTL ? 1.0 : 0.0, accuracy: 1e-6)
            XCTAssertEqual(V4SliderView.normalizedFraction(locationX: width + 40, width: width, isRTL: isRTL), isRTL ? 0.0 : 1.0, accuracy: 1e-6)
        }
        // In RTL, 0% sits at the right edge and 100% sits at the left edge.
        XCTAssertEqual(V4SliderView.thumbCenterX(value: 0, range: range, width: width, isRTL: true), width - 8, accuracy: 1e-6)
        XCTAssertEqual(V4SliderView.thumbCenterX(value: 100, range: range, width: width, isRTL: true), 8, accuracy: 1e-6)

        // Verify actual rendered thumb and active-track pixels match thumbCenterX in both directions.
        let palette = ResolvedThemePalette.loadFromRust(darkMode: true)
        for dir in [LayoutDirection.leftToRight, LayoutDirection.rightToLeft] {
            let isRTL = (dir == .rightToLeft)
            let slider = V4SliderView(value: .constant(25), range: range, palette: palette)
                .frame(width: width, height: 18)
                .background(Color.black)
                .environment(\.layoutDirection, dir)
            let renderer = ImageRenderer(content: slider)
            renderer.scale = 1.0
            let cg = try XCTUnwrap(renderer.cgImage)
            let bitmap = NSBitmapImageRep(cgImage: cg)
            let expectedThumbX = V4SliderView.thumbCenterX(value: 25, range: range, width: width, isRTL: isRTL)

            var whiteMinX = bitmap.pixelsWide
            var whiteMaxX = 0
            for y in 0..<bitmap.pixelsHigh {
                for x in 0..<bitmap.pixelsWide {
                    guard let c = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                    if c.alphaComponent > 0.8 && c.redComponent > 0.9 && c.greenComponent > 0.9 && c.blueComponent > 0.9 {
                        whiteMinX = min(whiteMinX, x)
                        whiteMaxX = max(whiteMaxX, x)
                    }
                }
            }
            let actualCenterX = CGFloat(whiteMinX + whiteMaxX) * 0.5
            XCTAssertEqual(actualCenterX, expectedThumbX, accuracy: 2.0, "dir=\(dir)")

            // Active fill capsule should appear on the filled side (left of thumb in LTR, right of thumb in RTL).
            let midY = bitmap.pixelsHigh / 2
            let sampleLeft = try XCTUnwrap(bitmap.colorAt(x: 20, y: midY)?.usingColorSpace(.sRGB))
            let sampleRight = try XCTUnwrap(bitmap.colorAt(x: Int(width) - 20, y: midY)?.usingColorSpace(.sRGB))
            if isRTL {
                XCTAssertGreaterThan(sampleRight.greenComponent, sampleLeft.greenComponent + 0.15, "RTL fill must grow from the right edge")
            } else {
                XCTAssertGreaterThan(sampleLeft.greenComponent, sampleRight.greenComponent + 0.15, "LTR fill must grow from the left edge")
            }
        }
    }

    func testTranscriptWritingTextResolvesParagraphDirectionPerUAX9() {
        XCTAssertTrue(TranscriptWritingText.isRTLParagraph("سلام دنیا"))
        XCTAssertTrue(TranscriptWritingText.isRTLParagraph("مرحبا بالعالم"))
        XCTAssertTrue(TranscriptWritingText.isRTLParagraph("1. سلام دنیا"))
        XCTAssertTrue(TranscriptWritingText.isRTLParagraph("۱. سلام دنیا"))
        XCTAssertTrue(TranscriptWritingText.isRTLParagraph("\u{2066}English\u{2069} مرحبا"))
        XCTAssertTrue(TranscriptWritingText.isRTLParagraph("مرحبا OpenScreen!"))
        XCTAssertFalse(TranscriptWritingText.isRTLParagraph("Welcome to مرحبا world!"))
        XCTAssertFalse(TranscriptWritingText.isRTLParagraph("APIها"))
        XCTAssertTrue(TranscriptWritingText.isRTLParagraph("123 ...", fallback: true))
        XCTAssertFalse(TranscriptWritingText.isRTLParagraph("123 ...", fallback: false))
    }

    func testNarrationPlayheadAdvancesRightToLeftForRTLAndLeftToRightForLTR() throws {
        func makeTextView(_ text: String, paraDir: NSWritingDirection, width: CGFloat = 240, silenceRange: NSRange? = nil) -> NSTextView {
            let tv = NSTextView(frame: NSRect(x: 0, y: 0, width: width, height: 240))
            tv.textContainerInset = NSSize(width: NarrationTextView.TextLayout.textContainerInsetX, height: NarrationTextView.TextLayout.textContainerInsetY)
            tv.textContainer?.lineFragmentPadding = NarrationTextView.TextLayout.defaultLineFragmentPadding
            tv.textContainer?.widthTracksTextView = true
            let ps = NSMutableParagraphStyle()
            ps.minimumLineHeight = 24
            ps.paragraphSpacing = 10
            ps.baseWritingDirection = paraDir
            let attr = NSMutableAttributedString(string: text, attributes: [
                .paragraphStyle: ps,
                .font: NSFont.systemFont(ofSize: 14),
                .baselineOffset: 3.5,
            ])
            if let silenceRange {
                let blank = NSAttributedString(string: "\u{00a0}", attributes: [.font: NSFont.systemFont(ofSize: 14)]).size().width
                attr.addAttribute(.kern, value: 6.8 - blank, range: silenceRange)
            }
            tv.textStorage?.setAttributedString(attr)
            tv.layoutManager?.ensureLayout(for: tv.textContainer!)
            return tv
        }

        let cases: [(text: String, word: String, dir: NSWritingDirection, width: CGFloat, expectRTL: Bool)] = [
            ("سلام دنیا خوبی", "سلام", .rightToLeft, 240, true),
            ("سلام دنیا خوبی   ", "دنیا", .rightToLeft, 240, true),
            ("لا اله الا", "لا", .rightToLeft, 240, true),
            ("می‌روم خانه‌تان امروز", "خانه‌تان", .rightToLeft, 240, true),
            ("بِسْمِ اللّٰهِ", "بِسْمِ", .rightToLeft, 240, true),
            ("سلام OpenScreen عزیز", "OpenScreen", .rightToLeft, 240, false),
            ("OpenScreen سلام دنیا", "سلام", .leftToRight, 240, true),
            ("سلام دنیا خوبی چطوری امروز همه چیز خوب است یا نه؟", "چطوری", .rightToLeft, 160, true),
            ("Hello world today", "world", .leftToRight, 240, false),
        ]

        for item in cases {
            let tv = makeTextView(item.text, paraDir: item.dir, width: item.width)
            let lm = try XCTUnwrap(tv.layoutManager)
            let tc = try XCTUnwrap(tv.textContainer)
            let storage = try XCTUnwrap(tv.textStorage)
            let wordRange = (item.text as NSString).range(of: item.word)
            XCTAssertNotEqual(wordRange.location, NSNotFound)
            let glyphRange = lm.glyphRange(forCharacterRange: wordRange, actualCharacterRange: nil)
            let enc = NarrationTextView.visualBounds(forGlyphRange: glyphRange, in: lm, container: tc)
                .offsetBy(dx: tv.textContainerOrigin.x, dy: tv.textContainerOrigin.y)

            let xs = try stride(from: 0.0, through: 1.0, by: 0.25).map { frac -> CGFloat in
                let geom = try XCTUnwrap(NarrationTextView.playheadGeometry(
                    for: wordRange,
                    fraction: CGFloat(frac),
                    in: lm,
                    container: tc,
                    storage: storage,
                    origin: tv.textContainerOrigin
                ))
                XCTAssertGreaterThanOrEqual(geom.x, enc.minX - 0.5, "\(item.text) / \(item.word)")
                XCTAssertLessThanOrEqual(geom.x, enc.maxX + 0.5, "\(item.text) / \(item.word)")
                return geom.x
            }
            for i in 1..<xs.count {
                if item.expectRTL {
                    XCTAssertLessThanOrEqual(xs[i], xs[i - 1] + 0.01, "RTL word \(item.word) must progress right-to-left: \(xs)")
                } else {
                    XCTAssertGreaterThanOrEqual(xs[i], xs[i - 1] - 0.01, "LTR word \(item.word) must progress left-to-right: \(xs)")
                }
            }
        }

        // Verify RTL silence gap with kern advances monotonically right-to-left.
        let silenceRange = NSRange(location: 5, length: 5)
        let silenceTV = makeTextView("سلام \u{00a0}\u{00a0}\u{00a0}\u{00a0}\u{00a0} دنیا", paraDir: .rightToLeft, silenceRange: silenceRange)
        let sLM = try XCTUnwrap(silenceTV.layoutManager)
        let sTC = try XCTUnwrap(silenceTV.textContainer)
        let sStorage = try XCTUnwrap(silenceTV.textStorage)
        let sStart = try XCTUnwrap(NarrationTextView.playheadGeometry(
            for: silenceRange, fraction: 0.1,
            in: sLM, container: sTC, storage: sStorage, origin: silenceTV.textContainerOrigin
        ))
        let sEnd = try XCTUnwrap(NarrationTextView.playheadGeometry(
            for: silenceRange, fraction: 0.9,
            in: sLM, container: sTC, storage: sStorage, origin: silenceTV.textContainerOrigin
        ))
        XCTAssertLessThan(sEnd.x, sStart.x)
    }

    func testNarrationVisualBoundsMatchesEnclosingRectForRTLCutMarker() throws {
        let tv = NSTextView(frame: NSRect(x: 0, y: 0, width: 240, height: 200))
        tv.textContainerInset = NSSize(width: 9, height: 10)
        tv.textContainer?.lineFragmentPadding = 5
        tv.textContainer?.widthTracksTextView = true
        let ps = NSMutableParagraphStyle()
        ps.baseWritingDirection = .rightToLeft
        let attr = NSMutableAttributedString(string: "سلام برش\u{00a0}\u{00a0} دنیا", attributes: [
            .paragraphStyle: ps,
            .font: NSFont.systemFont(ofSize: 14),
        ])
        attr.addAttribute(.kern, value: 6, range: NSRange(location: 8, length: 2))
        tv.textStorage?.setAttributedString(attr)
        let lm = try XCTUnwrap(tv.layoutManager)
        let tc = try XCTUnwrap(tv.textContainer)
        lm.ensureLayout(for: tc)
        let glyphs = lm.glyphRange(forCharacterRange: NSRange(location: 8, length: 2), actualCharacterRange: nil)
        let visual = NarrationTextView.visualBounds(forGlyphRange: glyphs, in: lm, container: tc)
        var enclosing = NSRect.null
        lm.enumerateEnclosingRects(forGlyphRange: glyphs, withinSelectedGlyphRange: NSRange(location: NSNotFound, length: 0), in: tc) { r, _ in
            enclosing = enclosing.isNull ? r : enclosing.union(r)
        }
        XCTAssertFalse(enclosing.isNull)
        XCTAssertEqual(visual.minX, enclosing.minX, accuracy: 0.01)
        XCTAssertEqual(visual.width, enclosing.width, accuracy: 0.01)
        XCTAssertLessThan(visual.width, 30.0)
    }
}

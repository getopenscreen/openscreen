import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import XCTest
@testable import OpenScreenAppKit

@MainActor
final class InteractionBehaviorTests: XCTestCase {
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
            textView.dismissToolbar()
            editor.operation = nil
            window.makeFirstResponder(nil)
            window.orderOut(nil)
        }
    }

    private func makeNarrationHarness(
        document: AxcutDocumentModel? = nil,
        width: CGFloat = 460,
        height: CGFloat = 320,
        locale: String = "en"
    ) -> NarrationHarness {
        _ = NSApplication.shared
        let resolvedDocument = document ?? AppDocumentController.makeSampleDemoDocument()
        let controller = AppDocumentController(document: resolvedDocument)
        let editor = controller.narration
        editor.reload(controller)
        let palette = ResolvedThemePalette.loadFromRust(darkMode: true)

        let scrollView = NSTextView.scrollableTextView()
        scrollView.frame = NSRect(x: 0, y: 0, width: width, height: height)
        scrollView.drawsBackground = false
        scrollView.hasHorizontalScroller = false

        let textView = NarrationTextView(frame: scrollView.contentView.bounds)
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
            width: NarrationTextView.GutterLayout.textContainerInsetX,
            height: NarrationTextView.GutterLayout.textContainerInsetY
        )
        textView.textContainer?.lineFragmentPadding = NarrationTextView.GutterLayout.defaultLineFragmentPadding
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

    private func toolbarStack(in textView: NarrationTextView) -> NSStackView? {
        textView.subviews.compactMap { $0 as? NSStackView }.first
    }

    private func toolbarButtons(in textView: NarrationTextView) -> [NSButton] {
        guard let root = toolbarStack(in: textView) else { return [] }
        func collect(from view: NSView) -> [NSButton] {
            if let button = view as? NSButton { return [button] }
            if let stack = view as? NSStackView {
                return stack.arrangedSubviews.flatMap(collect)
            }
            return view.subviews.flatMap(collect)
        }
        return collect(from: root)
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

    private func makeThreeMarkerSheet() -> NarrationSheet {
        NarrationSheet(
            text: "Welcome to OpenScreen\nSecond line of narration",
            pieces: [
                NarrationSheet.Piece(
                    start: 0,
                    end: 7,
                    clipId: "clip_1",
                    startSec: 0.4,
                    endSec: 0.9,
                    sourceStartSec: 0.4,
                    silence: false,
                    erased: false,
                    edited: true,
                    voiceRequested: true,
                    generatedVoice: false,
                    cameraRequested: true,
                    hasCamera: true
                ),
                NarrationSheet.Piece(
                    start: 8,
                    end: 21,
                    clipId: "clip_1",
                    startSec: 0.95,
                    endSec: 2.0,
                    sourceStartSec: 0.95,
                    silence: false,
                    erased: false,
                    edited: false,
                    voiceRequested: false,
                    generatedVoice: false,
                    cameraRequested: false,
                    hasCamera: true
                ),
                NarrationSheet.Piece(
                    start: 22,
                    end: 46,
                    clipId: "clip_1",
                    startSec: 12.4,
                    endSec: 15.0,
                    sourceStartSec: 12.4,
                    silence: false,
                    erased: true,
                    edited: false,
                    voiceRequested: false,
                    generatedVoice: false,
                    cameraRequested: false,
                    hasCamera: false
                ),
            ],
            cuts: [
                NarrationSheet.Cut(clipId: "clip_1", sourceSec: 0.35, startSec: 0.35),
            ],
            cameraPassages: [
                NarrationSheet.Cut(clipId: "clip_1", sourceSec: 0.5, startSec: 0.5),
            ],
            shortageSec: nil,
            caret: 0,
            positionSec: nil,
            mediaStatus: nil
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

    // MARK: - 1. Transcript Floating Toolbar & Gutter Behavior (`NarrationTextView`)

    func testNarrationTextViewDesiredCursorAcrossToolbarMarkersTextAndGutter() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }

        // Add a real cut and erase a spoken word so both cut and voice restore markers render.
        harness.controller.addTrimRange(startSec: 0.4, endSec: 0.9)
        harness.editor.reload(harness.controller)
        let afterCutSheet = try XCTUnwrap(harness.editor.sheet)
        let wordToErase = try XCTUnwrap(afterCutSheet.pieces.first { !$0.silence })
        _ = harness.editor.perform([
            "edit": [
                "op": "erase",
                "target": ["start": wordToErase.start, "end": wordToErase.end],
            ] as [String: Any],
        ])

        let sheet = try XCTUnwrap(harness.editor.sheet)
        harness.textView.render(sheet, palette: harness.palette, force: true)

        // Open the floating contextual toolbar via Insert toggle (keyCode 114).
        let spoken = try XCTUnwrap(sheet.pieces.first { !$0.silence && !$0.erased })
        harness.textView.setSelectedRange(NarrationIndices(sheet.text).range(spoken))
        harness.textView.keyDown(with: try makeKeyEvent(keyCode: 114))
        forceDraw(harness.textView)

        XCTAssertTrue(harness.textView.isToolbarVisible)
        let toolbar = try XCTUnwrap(toolbarStack(in: harness.textView))
        let buttons = toolbarButtons(in: harness.textView)
        XCTAssertFalse(buttons.isEmpty)
        XCTAssertGreaterThanOrEqual(harness.textView.markers.count, 2)

        // 1) Floating toolbar container and every toolbar button -> pointingHand.
        let toolbarCenterInWindow = toolbar.convert(NSPoint(x: toolbar.bounds.midX, y: toolbar.bounds.midY), to: nil)
        XCTAssertEqual(harness.textView.desiredCursor(atWindowPoint: toolbarCenterInWindow), .pointingHand)
        for button in buttons {
            let btnCenterInWindow = button.convert(NSPoint(x: button.bounds.midX, y: button.bounds.midY), to: nil)
            XCTAssertEqual(
                harness.textView.desiredCursor(atWindowPoint: btnCenterInWindow),
                .pointingHand,
                "Expected pointingHand over floating toolbar button tag=\(button.tag)"
            )
        }

        // 2) Every clickable left-gutter restore marker -> pointingHand.
        for (markerRect, command) in harness.textView.markers {
            let markerCenterInWindow = harness.textView.convert(
                NSPoint(x: markerRect.midX, y: markerRect.midY),
                to: nil
            )
            XCTAssertEqual(
                harness.textView.desiredCursor(atWindowPoint: markerCenterInWindow),
                .pointingHand,
                "Expected pointingHand over gutter marker layer=\(command["layer"] as? String ?? "unknown")"
            )
        }

        // Pick a row Y inside visibleRect that does not overlap the floating toolbar.
        let probeY: CGFloat = toolbar.frame.minY > 36 ? 20 : toolbar.frame.maxY + 24

        // 3) Editable text column outside toolbar -> iBeam.
        let textLocal = NSPoint(x: NarrationTextView.GutterLayout.textStartX + 24, y: probeY)
        XCTAssertFalse(toolbar.frame.contains(textLocal))
        let textInWindow = harness.textView.convert(textLocal, to: nil)
        XCTAssertEqual(harness.textView.desiredCursor(atWindowPoint: textInWindow), .iBeam)

        // 4) Empty gutter (timestamp zone & left margin) -> arrow.
        let timestampGutterInWindow = harness.textView.convert(
            NSPoint(x: NarrationTextView.GutterLayout.timestampRightX - 8, y: probeY),
            to: nil
        )
        XCTAssertEqual(harness.textView.desiredCursor(atWindowPoint: timestampGutterInWindow), .arrow)

        let farLeftMarginInWindow = harness.textView.convert(NSPoint(x: 4, y: probeY), to: nil)
        XCTAssertEqual(harness.textView.desiredCursor(atWindowPoint: farLeftMarginInWindow), .arrow)

        // 5) Non-editable / busy state falls back to arrow (never iBeam or pointingHand).
        harness.textView.dismissToolbar()
        harness.textView.isEditable = false
        harness.textView.isSelectable = false
        XCTAssertEqual(harness.textView.desiredCursor(atWindowPoint: textInWindow), .arrow)

        harness.editor.operation = "Generating media…"
        if let firstMarker = harness.textView.markers.first {
            let markerInWindow = harness.textView.convert(
                NSPoint(x: firstMarker.0.midX, y: firstMarker.0.midY),
                to: nil
            )
            XCTAssertEqual(harness.textView.desiredCursor(atWindowPoint: markerInWindow), .arrow)
        }
    }

    func testNarrationToolbarClicksRefuseFirstResponderStayOpenPreserveSelectionAndDismissOnEscapeOrBlur() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }

        let initialSheet = try XCTUnwrap(harness.editor.sheet)
        let word = try XCTUnwrap(initialSheet.pieces.first { !$0.silence })
        let wordRange = NarrationIndices(initialSheet.text).range(word)
        harness.textView.setSelectedRange(wordRange)

        // Open toolbar cleanly via Insert key (keyCode 114).
        harness.textView.keyDown(with: try makeKeyEvent(keyCode: 114))
        XCTAssertTrue(harness.textView.isToolbarVisible)
        XCTAssertTrue(harness.window.firstResponder === harness.textView)

        let toolbar = try XCTUnwrap(toolbarStack(in: harness.textView))
        let buttons = toolbarButtons(in: harness.textView)
        XCTAssertFalse(toolbar.acceptsFirstResponder)
        XCTAssertEqual(Set(buttons.map(\.tag)), Set([0, 1, 2, 3, 4, 5]))
        for button in buttons {
            XCTAssertFalse(button.acceptsFirstResponder, "Toolbar button tag=\(button.tag) must not accept firstResponder")
            XCTAssertTrue(button.refusesFirstResponder, "Toolbar button tag=\(button.tag) must refuse firstResponder")
            XCTAssertFalse((button.toolTip ?? "").isEmpty, "Toolbar button tag=\(button.tag) must provide a tooltip")
        }

        // Toggle Overtype (tag 1) -> stays open, updates insertMode, preserves selection & focus.
        let overtypeButton = try XCTUnwrap(toolbarButtons(in: harness.textView).first { $0.tag == 1 })
        overtypeButton.performClick(nil)
        XCTAssertFalse(harness.textView.insertMode)
        XCTAssertTrue(harness.textView.isToolbarVisible)
        XCTAssertEqual(harness.textView.selectedRange(), wordRange)
        XCTAssertTrue(harness.window.firstResponder === harness.textView)

        // Toggle Insert (tag 0) -> stays open, updates insertMode, preserves selection & focus.
        let insertButton = try XCTUnwrap(toolbarButtons(in: harness.textView).first { $0.tag == 0 })
        insertButton.performClick(nil)
        XCTAssertTrue(harness.textView.insertMode)
        XCTAssertTrue(harness.textView.isToolbarVisible)
        XCTAssertEqual(harness.textView.selectedRange(), wordRange)
        XCTAssertTrue(harness.window.firstResponder === harness.textView)

        // Toggle Voice (tag 2) while in Insert mode with a non-empty word selection:
        // toolbar must remain mounted, selection & insertMode preserved, and voiceRequested flipped.
        let voiceBefore = try XCTUnwrap(harness.editor.sheet?.pieces.first { $0.start == word.start })
        let voiceWasActive = voiceBefore.voiceRequested || voiceBefore.generatedVoice
        let voiceButton = try XCTUnwrap(toolbarButtons(in: harness.textView).first { $0.tag == 2 })
        voiceButton.performClick(nil)

        XCTAssertTrue(harness.textView.isToolbarVisible, "Voice toggle must keep floating toolbar visible")
        XCTAssertEqual(harness.textView.selectedRange(), wordRange, "Voice toggle must preserve text selection")
        XCTAssertTrue(harness.textView.insertMode, "Voice toggle must preserve insertMode")
        XCTAssertTrue(harness.window.firstResponder === harness.textView)
        let voiceAfter = try XCTUnwrap(harness.editor.sheet?.pieces.first { $0.start == word.start })
        XCTAssertEqual(voiceAfter.voiceRequested || voiceAfter.generatedVoice, !voiceWasActive)

        // Subsequent SwiftUI `updateNSView`-style render must keep both toolbar and selection intact.
        harness.textView.render(harness.editor.sheet, palette: harness.palette)
        XCTAssertTrue(harness.textView.isToolbarVisible)
        XCTAssertEqual(harness.textView.selectedRange(), wordRange)

        // Switch to Overtype (tag 1), then toggle Camera (tag 3): must keep toolbar, selection, and Overtype mode.
        try XCTUnwrap(toolbarButtons(in: harness.textView).first { $0.tag == 1 }).performClick(nil)
        XCTAssertFalse(harness.textView.insertMode)
        let cameraBefore = try XCTUnwrap(harness.editor.sheet?.pieces.first { $0.start == word.start }).cameraRequested
        let cameraButton = try XCTUnwrap(toolbarButtons(in: harness.textView).first { $0.tag == 3 })
        cameraButton.performClick(nil)

        XCTAssertTrue(harness.textView.isToolbarVisible, "Camera toggle must keep floating toolbar visible")
        XCTAssertEqual(harness.textView.selectedRange(), wordRange, "Camera toggle must preserve text selection")
        XCTAssertFalse(harness.textView.insertMode, "Camera toggle must preserve Overtype mode")
        XCTAssertTrue(harness.window.firstResponder === harness.textView)
        let cameraAfter = try XCTUnwrap(harness.editor.sheet?.pieces.first { $0.start == word.start }).cameraRequested
        XCTAssertEqual(cameraAfter, !cameraBefore)

        // Forced theme/sheet re-render while toolbar is open must also keep the toolbar mounted.
        harness.textView.render(harness.editor.sheet, palette: .loadFromRust(darkMode: false), force: true)
        XCTAssertTrue(harness.textView.isToolbarVisible)

        // Escape (keyCode 53) cleanly dismisses the toolbar.
        harness.textView.keyDown(with: try makeKeyEvent(keyCode: 53))
        XCTAssertFalse(harness.textView.isToolbarVisible)
        XCTAssertNil(toolbarStack(in: harness.textView))

        // Re-open, then lose firstResponder -> cleanly dismisses the toolbar.
        harness.textView.keyDown(with: try makeKeyEvent(keyCode: 114))
        XCTAssertTrue(harness.textView.isToolbarVisible)
        XCTAssertTrue(harness.window.makeFirstResponder(nil))
        XCTAssertFalse(harness.textView.isToolbarVisible)

        // Re-focus, re-open, then resign key window -> cleanly dismisses the toolbar.
        XCTAssertTrue(harness.window.makeFirstResponder(harness.textView))
        harness.textView.keyDown(with: try makeKeyEvent(keyCode: 114))
        XCTAssertTrue(harness.textView.isToolbarVisible)
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: harness.window)
        XCTAssertFalse(harness.textView.isToolbarVisible)
    }

    func testNarrationLeftGutterMarkerGeometryNeverClipsOrOverlapsTimestampAndText() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }

        let sheet = makeThreeMarkerSheet()
        harness.textView.render(sheet, palette: harness.palette, force: true)
        forceDraw(harness.textView)

        let markers = harness.textView.markers
        XCTAssertEqual(markers.count, 4, "Expected 3 packed markers on row 0 (cut, voice, camera) + 1 on row 1 (voice)")

        let labelFont = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .regular)
        let worstCaseTimestampWidth = ("99.9s" as NSString).size(withAttributes: [.font: labelFont]).width
        let timestampMinX = NarrationTextView.GutterLayout.timestampRightX - worstCaseTimestampWidth

        XCTAssertGreaterThanOrEqual(NarrationTextView.GutterLayout.leftMargin, 10.0)
        XCTAssertLessThan(NarrationTextView.GutterLayout.timestampRightX, NarrationTextView.GutterLayout.textStartX)

        for (rect, command) in markers {
            let layer = command["layer"] as? String ?? "unknown"
            XCTAssertGreaterThanOrEqual(rect.minX, 10.0, "Gutter marker \(layer) must never clip at left edge")
            XCTAssertEqual(rect.width, NarrationTextView.GutterLayout.markerSize, accuracy: 0.01)
            XCTAssertEqual(rect.height, NarrationTextView.GutterLayout.markerSize, accuracy: 0.01)
            XCTAssertLessThan(rect.maxX, timestampMinX, "Gutter marker \(layer) must not overlap timestamp column")
            XCTAssertLessThan(rect.maxX, NarrationTextView.GutterLayout.textStartX, "Gutter marker \(layer) must not overlap text column")
        }

        // Verify zero overlap between any two rendered marker rects.
        for i in 0..<markers.count {
            for j in (i + 1)..<markers.count {
                XCTAssertFalse(
                    markers[i].0.intersects(markers[j].0),
                    "Gutter markers at indices \(i) and \(j) must not overlap"
                )
            }
        }

        // Verify deterministic left-to-right packing order on row 0: cut < voice < camera.
        let row0Y = try XCTUnwrap(markers.map { $0.0.minY }.min())
        let row0 = markers.filter { abs($0.0.minY - row0Y) < 1.0 }
        let row0OrderedLayers = row0.sorted { $0.0.minX < $1.0.minX }.compactMap { $0.1["layer"] as? String }
        XCTAssertEqual(row0OrderedLayers, ["cut", "voice", "camera"])
    }

    func testNarrationMarkerTooltipsRemainStableAcrossRepeatedRedrawsAndClickRestoresCut() throws {
        let harness = makeNarrationHarness()
        defer { harness.tearDown() }

        let sheet = makeThreeMarkerSheet()
        harness.textView.render(sheet, palette: harness.palette, force: true)
        forceDraw(harness.textView)

        XCTAssertEqual(harness.textView.registeredMarkerTooltips.count, 4)
        let initialTags = harness.textView.markerTooltipByTag
        XCTAssertEqual(initialTags.count, 4)
        XCTAssertEqual(
            Set(initialTags.values),
            Set(["Restore cut", "Restore voice", "Restore camera"])
        )

        // Repeated caret-blink / layout redraws with unchanged markers MUST NOT wipe tooltip tags.
        for _ in 0..<5 {
            forceDraw(harness.textView)
            XCTAssertEqual(
                harness.textView.markerTooltipByTag,
                initialTags,
                "Repeated draw() with identical markers must preserve registered AppKit ToolTipTags"
            )
        }
        for (tag, expectedTitle) in initialTags {
            XCTAssertEqual(
                harness.textView.view(harness.textView, stringForToolTip: tag, point: .zero, userData: nil),
                expectedTitle
            )
        }

        // Switching locale changes tooltip titles -> tooltips must refresh with French labels.
        harness.textView.localeCode = "fr"
        forceDraw(harness.textView)
        let frenchTags = harness.textView.markerTooltipByTag
        XCTAssertEqual(frenchTags.count, 4)
        XCTAssertEqual(
            Set(frenchTags.values),
            Set(["Rétablir la coupe", "Rétablir la voix", "Rétablir la caméra"])
        )
        for (tag, expectedTitle) in frenchTags {
            XCTAssertEqual(
                harness.textView.view(harness.textView, stringForToolTip: tag, point: .zero, userData: nil),
                expectedTitle
            )
        }

        // Real click on a rendered gutter cut marker restores the cut through Rust narration core.
        harness.controller.addTrimRange(startSec: 0.4, endSec: 0.9)
        harness.editor.reload(harness.controller)
        XCTAssertFalse(harness.controller.projectedTrims().isEmpty)
        harness.textView.localeCode = "en"
        harness.textView.render(harness.editor.sheet, palette: harness.palette, force: true)
        forceDraw(harness.textView)

        let cutMarker = try XCTUnwrap(harness.textView.markers.first { ($0.1["layer"] as? String) == "cut" })
        let markerPointInWindow = harness.textView.convert(
            NSPoint(x: cutMarker.0.midX, y: cutMarker.0.midY),
            to: nil
        )
        XCTAssertTrue(cutMarker.0.contains(harness.textView.convert(markerPointInWindow, from: nil)))
        let clickEvent = try makeMouseEvent(
            type: .leftMouseDown,
            location: markerPointInWindow,
            windowNumber: harness.window.windowNumber
        )
        harness.textView.mouseDown(with: clickEvent)
        XCTAssertTrue(harness.controller.projectedTrims().isEmpty, "Clicking the gutter cut marker must restore the cut")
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
        XCTAssertTrue(livePanel.allowsToolTipsWhenApplicationIsInactive)
        XCTAssertFalse(livePanel.ignoresMouseEvents)
        XCTAssertLessThanOrEqual(livePanel.frame.height, 64.0)

        hud.togglePopover(.language)
        hud.popoverPanel?.isReleasedWhenClosed = false
        hud.popoverPanel?.alphaValue = 0
        let livePopover = try XCTUnwrap(hud.popoverPanel)
        XCTAssertEqual(hud.activePopover, .language)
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

        // 4) Atomic inserted-speech clip MUST reject reorderClip.
        var docWithSpeech = makeThreeClipDocument()
        docWithSpeech.timeline.clips[1].insertedSpeech = .object([
            "text": .string("Inserted line"),
            "provider": .string("test"),
            "parentSourceAssetId": .string("asset_screen_1"),
            "splitSourceSec": .double(8.0),
        ])
        let speechController = AppDocumentController(document: docWithSpeech)
        let rejected = speechController.applyCoreCommand([
            "type": "reorderClip",
            "clipId": "clip_2",
            "toIndex": 0,
        ])
        XCTAssertNil(rejected, "Inserted speech clips must be locked to their transcript anchor and reject reorder")
        XCTAssertEqual(speechController.document.timeline.clips.map(\.id), ["clip_1", "clip_2", "clip_3"])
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

        // Second sync with unchanged layout must be idempotent (never drops or churns tooltip tags)
        windowController.syncToolTipsImmediatelyForTesting()
        XCTAssertEqual(windowController.registeredToolTipCount, firstCount)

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

        // 3) Live panel verification: transparent borderless click-through NSPanel centered on display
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
        XCTAssertEqual(livePanel.frame.size, CountdownOverlayGeometry.panelSize)

        let expectedDisplay = CountdownOverlayGeometry.resolveTargetScreen(
            displayID: NativeScreenCaptureManager.shared.selectedSource?.displayID,
            hudScreen: FloatingHUDController.shared.panel?.screen
        )?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        XCTAssertEqual(livePanel.frame.midX, expectedDisplay.midX, accuracy: 2.0)
        XCTAssertEqual(livePanel.frame.midY, expectedDisplay.midY, accuracy: 2.0)
        XCTAssertNotEqual(livePanel.frame.origin, expectedDisplay.origin)
        XCTAssertEqual(livePanel.contentView?.layer?.isOpaque, false)

        countdown.cancel()
        XCTAssertNil(countdown.panel)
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
}

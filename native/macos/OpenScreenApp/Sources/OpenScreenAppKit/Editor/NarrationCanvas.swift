import AppKit
import CoreText
import SwiftUI

struct NarrationCanvas: NSViewRepresentable {
    @ObservedObject var model: NarrationModel
    let locale: String
    let palette: ResolvedThemePalette
    /// The review shows the same text, read-only, to pick passages.
    var reading = false
    var fit: (CGFloat) -> Void = { _ in }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.drawsBackground = false
        scroll.hasHorizontalScroller = false
        let view = NarrationTextView(frame: scroll.contentView.bounds)
        view.reading = reading
        view.model = model
        view.localeCode = locale
        view.isRichText = false
        view.importsGraphics = false
        view.drawsBackground = false
        view.isAutomaticLinkDetectionEnabled = false
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.isAutomaticDashSubstitutionEnabled = false
        view.isAutomaticTextReplacementEnabled = false
        view.isAutomaticSpellingCorrectionEnabled = false
        view.isContinuousSpellCheckingEnabled = false
        view.isVerticallyResizable = true
        view.isHorizontallyResizable = false
        view.minSize = NSSize(width: 0, height: scroll.contentSize.height)
        view.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        view.autoresizingMask = .width
        view.textContainerInset = NSSize(
            width: NarrationTextView.TextLayout.textContainerInsetX,
            height: NarrationTextView.TextLayout.textContainerInsetY
        )
        view.textContainer?.lineFragmentPadding = NarrationTextView.TextLayout.defaultLineFragmentPadding
        view.textContainer?.widthTracksTextView = true
        view.delegate = view
        view.setAccessibilityLabel("Transcript")
        scroll.documentView = view
        if !reading { model.editor = view }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let editor = scroll.documentView as? NarrationTextView else { return }
        editor.model = model
        if !reading { model.editor = editor }
        editor.localeCode = locale
        let wasEditable = editor.isEditable
        editor.isEditable = !model.busy && !reading
        editor.isSelectable = !model.busy
        if wasEditable != editor.isEditable {
            editor.window?.invalidateCursorRects(for: editor)
        }
        editor.render(model.sheet, palette: palette, plan: reading ? model.plan : nil)
        if reading, let layout = editor.layoutManager, let container = editor.textContainer {
            layout.ensureLayout(for: container)
            let height = ceil(layout.usedRect(for: container).height) + 2 * NarrationTextView.TextLayout.textContainerInsetY
            DispatchQueue.main.async { fit(height) }
        }
    }
}

/// One continuous Cocoa text surface.
final class NarrationTextView: NSTextView, NSTextViewDelegate, NSViewToolTipOwner {
    enum TextLayout {
        static let textContainerInsetX: CGFloat = 9
        static let textContainerInsetY: CGFloat = 10
        static let defaultLineFragmentPadding: CGFloat = 5
    }

    private var folds: [TranscriptWritingText.Fold] = []
    var reading = false
    weak var model: NarrationModel? {
        didSet {
            isEditable = !reading && model?.busy == false
            isSelectable = model?.busy == false
        }
    }
    var localeCode = "en"
    private var view: NarrationSheet?
    private var indices = NarrationIndices("")
    private var colors: ResolvedThemePalette?
    private var extending = false
    private var cursorTrackingArea: NSTrackingArea?
    private var shownPlan: NarrationPlan?
    private var shownLocaleIsRTL: Bool?
    private(set) var cutButton: NSButton?
    nonisolated(unsafe) private var cutDismissMonitor: Any?
    private(set) var markers: [(NSRect, [String: Any])] = []
    private(set) var registeredMarkerTooltips: [(rect: NSRect, title: String)] = []
    private(set) var markerTooltipByTag: [NSView.ToolTipTag: String] = [:]
    private var fr: Bool { localeCode.hasPrefix("fr") }
    private var editingRun = false
    private(set) var insertMode = false { didSet { needsDisplay = true } }
    var selection: Range<Int> { indices.selection(selectedRange()) }

    override func setSelectedRanges(
        _ ranges: [NSValue], affinity: NSSelectionAffinity, stillSelecting: Bool
    ) {
        super.setSelectedRanges(ranges, affinity: affinity, stillSelecting: stillSelecting)
        if !stillSelecting { placeCutButton() }
    }

    private(set) var passageMenu: NSPopover?

    /// Voice and camera of the picked passage, attached to its last line.
    private func placePassageMenu() {
        guard let model, let picked = shownPlan?.selection, picked.start < picked.end,
              let layout = layoutManager, let container = textContainer else {
            passageMenu?.close()
            return
        }
        guard window != nil else { return }
        let glyphs = layout.glyphRange(forCharacterRange: selectedRange(), actualCharacterRange: nil)
        var line = NSRange()
        _ = layout.lineFragmentRect(forGlyphAt: max(glyphs.location, NSMaxRange(glyphs) - 1), effectiveRange: &line)
        let rect = Self.visualBounds(
            forGlyphRange: NSIntersectionRange(glyphs, line),
            in: layout,
            container: container
        ).offsetBy(dx: textContainerOrigin.x, dy: textContainerOrigin.y)
        let menu = passageMenu ?? {
            let menu = NSPopover()
            menu.behavior = .applicationDefined
            menu.animates = false
            let palette = colors ?? ResolvedThemePalette.loadFromRust(darkMode: true)
            let content = NSHostingController(
                rootView: PassageMenu(model: model, fr: fr, palette: palette).tint(palette.brand)
            )
            content.view.wantsLayer = true
            content.view.layer?.backgroundColor = NSColor(palette.surface1).cgColor
            menu.appearance = NSAppearance(named: palette.isDark ? .darkAqua : .aqua)
            menu.contentViewController = content
            // Sized before it opens, or it stays where the empty popover was placed.
            menu.contentSize = content.view.fittingSize
            passageMenu = menu
            return menu
        }()
        if menu.isShown { menu.positioningRect = rect } else { menu.show(relativeTo: rect, of: self, preferredEdge: .maxY) }
    }

    private func hideCutButton() {
        cutButton?.isHidden = true
        if let monitor = cutDismissMonitor {
            NSEvent.removeMonitor(monitor)
            cutDismissMonitor = nil
        }
    }

    private func installCutDismissMonitorIfNeeded() {
        guard cutDismissMonitor == nil else { return }
        cutDismissMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .keyDown]) { [weak self] event in
            guard let self, let button = self.cutButton, !button.isHidden else { return event }
            if event.type == .keyDown {
                if event.keyCode == 53 {
                    self.hideCutButton()
                    return nil
                }
                return event
            }
            if event.window === self.window {
                let pt = self.convert(event.locationInWindow, from: nil)
                if !self.bounds.contains(pt) && !button.frame.contains(pt) {
                    self.hideCutButton()
                }
            } else {
                self.hideCutButton()
            }
            return event
        }
    }

    override func viewWillMove(toWindow next: NSWindow?) {
        super.viewWillMove(toWindow: next)
        if next == nil {
            passageMenu?.close()
            hideCutButton()
        }
    }

    deinit {
        if let monitor = cutDismissMonitor {
            NSEvent.removeMonitor(monitor)
        }
    }

    /// The only tool a selection needs while writing, right above it.
    private func placeCutButton() {
        guard !reading, model?.busy == false, !selection.isEmpty,
              let layout = layoutManager, let container = textContainer else {
            hideCutButton()
            return
        }
        let button = cutButton ?? {
            let button = NSButton(title: "", target: self, action: #selector(cutVideo))
            button.bezelStyle = .rounded
            button.refusesFirstResponder = true
            // Opaque, since it covers the line above.
            button.bezelColor = (colors?.brand).map { NSColor($0) }
            addSubview(button)
            cutButton = button
            return button
        }()
        button.title = fr ? "Couper la vidéo" : "Cut video"
        button.sizeToFit()
        let glyphs = layout.glyphRange(forCharacterRange: selectedRange(), actualCharacterRange: nil)
        let first = Self.visualBounds(
            forGlyphRange: NSRange(location: glyphs.location, length: 1),
            in: layout,
            container: container
        ).offsetBy(dx: textContainerOrigin.x, dy: textContainerOrigin.y)
        let size = button.frame.size
        let above = first.minY - size.height - 2
        button.setFrameOrigin(NSPoint(
            x: max(visibleRect.minX, min(first.minX, visibleRect.maxX - size.width)),
            y: above >= visibleRect.minY ? above : first.maxY + 2
        ))
        button.isHidden = false
        installCutDismissMonitorIfNeeded()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let existing = cursorTrackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseMoved, .cursorUpdate, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        cursorTrackingArea = area
    }

    override func resetCursorRects() {
        discardCursorRects()
        let vis = visibleRect
        guard !vis.isEmpty else { return }
        addCursorRect(vis, cursor: (isEditable || isSelectable) ? .iBeam : .arrow)
        if model?.busy == false {
            for (rect, _) in markers {
                let clipped = rect.intersection(vis)
                if !clipped.isEmpty {
                    addCursorRect(clipped, cursor: .pointingHand)
                }
            }
        }
    }

    override func mouseMoved(with event: NSEvent) {
        if let cursor = desiredCursor(atWindowPoint: event.locationInWindow) {
            cursor.set()
            return
        }
        super.mouseMoved(with: event)
    }

    override func cursorUpdate(with event: NSEvent) {
        if let cursor = desiredCursor(atWindowPoint: event.locationInWindow) {
            cursor.set()
            return
        }
        super.cursorUpdate(with: event)
    }

    func desiredCursor(atWindowPoint windowPoint: NSPoint) -> NSCursor? {
        let local = convert(windowPoint, from: nil)
        guard visibleRect.contains(local) else { return nil }
        if let cutButton, !cutButton.isHidden, cutButton.frame.contains(local) { return .pointingHand }
        if model?.busy == false, markers.contains(where: { $0.0.contains(local) }) {
            return .pointingHand
        }
        return (isEditable || isSelectable) ? .iBeam : .arrow
    }

    func render(
        _ value: NarrationSheet?,
        palette: ResolvedThemePalette,
        plan: NarrationPlan? = nil,
        force: Bool = false
    ) {
        let localeIsRTL = LocalizationManager.descriptor(for: localeCode).isRTL
        guard let value, force || view != value || shownPlan != plan || colors?.isDark != palette.isDark || shownLocaleIsRTL != localeIsRTL else { return }
        if view != value { playheadRect = nil }
        let was = selection
        colors = palette
        view = value
        shownPlan = plan
        shownLocaleIsRTL = localeIsRTL
        let projection = TranscriptWritingText.render(
            value,
            palette: palette,
            marks: reading ? plan?.marks ?? [] : nil,
            fallbackRTL: localeIsRTL
        )
        folds = projection.folds
        indices = projection.indices
        markers.removeAll()
        extending = true
        textStorage?.setAttributedString(projection.body)
        if reading {
            let kept = plan?.selection.map { $0.start..<$0.end } ?? was
            setSelectedRange(indices.range(kept.lowerBound, kept.upperBound))
            placePassageMenu()
        } else {
            setSelectedRange(NSRange(location: indices.utf16(value.caret ?? was.lowerBound), length: 0))
        }
        extending = false
        if value.caret != nil { scrollRangeToVisible(selectedRange()) }
        insertMode = false
        // draw(_:) paints the one line that is both the caret and the playhead.
        insertionPointColor = .clear
        if !reading { followPlayback(model?.controller?.timelineSec) }
        window?.invalidateCursorRects(for: self)
        needsDisplay = true
    }

    private(set) var playheadRect: NSRect? {
        didSet {
            if let oldValue { setNeedsDisplay(oldValue) }
            if let playheadRect { setNeedsDisplay(playheadRect) }
        }
    }

    static func visualBounds(
        forGlyphRange glyphRange: NSRange,
        in layout: NSLayoutManager,
        container: NSTextContainer
    ) -> NSRect {
        var union = NSRect.null
        layout.enumerateEnclosingRects(
            forGlyphRange: glyphRange,
            withinSelectedGlyphRange: NSRange(location: NSNotFound, length: 0),
            in: container
        ) { rect, _ in
            union = union.isNull ? rect : union.union(rect)
        }
        return union.isNull ? layout.boundingRect(forGlyphRange: glyphRange, in: container) : union
    }

    /// Convert scalar-based playback progress to a position in TextKit's UTF-16 coordinates.
    static func playbackUTF16Position(in text: String, fraction: CGFloat) -> CGFloat {
        let clamped = max(0, min(1, fraction))
        // ASCII progress already uses the same units.
        if text.utf8.count == text.utf16.count {
            return clamped * CGFloat(text.utf16.count)
        }
        let scalars = text.unicodeScalars
        let scalarPosition = clamped * CGFloat(scalars.count)
        let wholeScalars = Int(scalarPosition)
        var utf16Offset = 0
        for (index, scalar) in scalars.enumerated() {
            let width = scalar.utf16.count
            if index == wholeScalars {
                return CGFloat(utf16Offset) + (scalarPosition - CGFloat(index)) * CGFloat(width)
            }
            utf16Offset += width
        }
        return CGFloat(utf16Offset)
    }

    /// Computes the playhead bar origin and line fragment for `displayRange` at `fraction` (0...1).
    /// Uses CoreText run direction and glyph offsets so RTL words (Persian/Arabic), ligatures,
    /// diacritics, mixed-script runs, wrapped lines, and silence gaps advance smoothly along reading order.
    static func playheadGeometry(
        for displayRange: NSRange,
        fraction: CGFloat,
        in layout: NSLayoutManager,
        container: NSTextContainer,
        storage: NSTextStorage,
        origin: CGPoint
    ) -> (x: CGFloat, line: NSRect)? {
        guard displayRange.length > 0, NSMaxRange(displayRange) <= storage.length else { return nil }
        layout.ensureLayout(forCharacterRange: displayRange)
        let glyphs = layout.glyphRange(forCharacterRange: displayRange, actualCharacterRange: nil)
        guard glyphs.length > 0 else { return nil }

        let text = storage.string as NSString
        let targetPos = playbackUTF16Position(in: text.substring(with: displayRange), fraction: fraction)
        let charOffsetInPiece = min(displayRange.length - 1, Int(floor(targetPos)))
        let targetChar = displayRange.location + charOffsetInPiece
        let targetGlyphRange = layout.glyphRange(
            forCharacterRange: text.rangeOfComposedCharacterSequence(at: targetChar),
            actualCharacterRange: nil
        )
        let anchorGlyph = targetGlyphRange.length > 0 ? targetGlyphRange.location : glyphs.location

        var lineGlyphs = NSRange()
        let line = layout.lineFragmentRect(forGlyphAt: anchorGlyph, effectiveRange: &lineGlyphs)
        let lineUsed = layout.lineFragmentUsedRect(forGlyphAt: anchorGlyph, effectiveRange: nil)
        let lineChars = layout.characterRange(forGlyphRange: lineGlyphs, actualGlyphRange: nil)
        guard lineChars.length > 0, NSMaxRange(lineChars) <= storage.length else { return nil }

        let sub = storage.attributedSubstring(from: lineChars)
        let rawLineStr = sub.string as NSString
        var effectiveLen = rawLineStr.length
        while effectiveLen > 0 {
            let u = rawLineStr.character(at: effectiveLen - 1)
            if u == 0x0A || u == 0x0D { effectiveLen -= 1 } else { break }
        }
        guard effectiveLen > 0 else {
            return (origin.x + lineUsed.minX + container.lineFragmentPadding, line)
        }
        let trimmedSub = effectiveLen == rawLineStr.length
            ? sub
            : sub.attributedSubstring(from: NSRange(location: 0, length: effectiveLen))
        let lineStr = trimmedSub.string as NSString
        let ctLine = CTLineCreateWithAttributedString(trimmedSub)

        let paraStyle = trimmedSub.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle
        let baseDir = paraStyle?.baseWritingDirection ?? .natural
        let lineIsRTL: Bool
        switch baseDir {
        case .rightToLeft:
            lineIsRTL = true
        case .leftToRight:
            lineIsRTL = false
        default:
            lineIsRTL = (paraStyle?.alignment == .right)
        }
        let trailingWS = lineIsRTL ? CGFloat(CTLineGetTrailingWhitespaceWidth(ctLine)) : 0
        let lineStartX = origin.x + lineUsed.minX + container.lineFragmentPadding + trailingWS

        let segStart = max(displayRange.location, lineChars.location)
        let segEnd = min(NSMaxRange(displayRange), lineChars.location + effectiveLen)
        guard segStart < segEnd else {
            return (lineStartX, line)
        }
        let relStart = segStart - lineChars.location
        let relEnd = segEnd - lineChars.location
        let relSegLen = relEnd - relStart
        let localPos = max(0, min(CGFloat(relSegLen), targetPos - CGFloat(segStart - displayRange.location)))
        let rawIdx = min(relEnd - 1, relStart + Int(floor(localPos)))
        let composed = lineStr.rangeOfComposedCharacterSequence(at: rawIdx)
        let clusterStart = max(relStart, composed.location)
        let clusterEnd = min(relEnd, max(clusterStart + 1, NSMaxRange(composed)))
        let subFrac = max(0, min(1, (localPos - CGFloat(clusterStart - relStart)) / CGFloat(clusterEnd - clusterStart)))

        let runs = (CTLineGetGlyphRuns(ctLine) as? [CTRun]) ?? []
        var runIsRTL = lineIsRTL
        var runRange = NSRange(location: relStart, length: relSegLen)
        for run in runs {
            let sr = CTRunGetStringRange(run)
            if clusterStart >= sr.location && clusterStart < sr.location + sr.length {
                runIsRTL = CTRunGetStatus(run).contains(.rightToLeft)
                runRange = NSRange(location: sr.location, length: sr.length)
                break
            }
        }

        var aSec: CGFloat = 0
        var bSec: CGFloat = 0
        let aPri = CTLineGetOffsetForStringIndex(ctLine, clusterStart, &aSec)
        let bPri = CTLineGetOffsetForStringIndex(ctLine, clusterEnd, &bSec)
        let ax: CGFloat
        let bx: CGFloat
        if clusterStart == runRange.location && clusterEnd == NSMaxRange(runRange) {
            ax = runIsRTL ? max(aPri, aSec) : min(aPri, aSec)
            bx = runIsRTL ? min(bPri, bSec) : max(bPri, bSec)
        } else if clusterStart == runRange.location {
            let inner = bPri
            ax = abs(aPri - inner) <= abs(aSec - inner) ? aPri : aSec
            bx = inner
        } else if clusterEnd == NSMaxRange(runRange) {
            let inner = aPri
            ax = inner
            bx = abs(bPri - inner) <= abs(bSec - inner) ? bPri : bSec
        } else {
            ax = aPri
            bx = bPri
        }
        return (lineStartX + ax + (bx - ax) * subFrac, line)
    }

    func followPlayback(_ time: Double?) {
        // The caret goes with the timeline. A selection stays where it is.
        if let time, time.isFinite, let view, !reading, selectedRange().length == 0,
           !view.holds(selection.lowerBound, at: time) {
            let caret = NSRange(location: indices.utf16(view.offset(at: time)), length: 0)
            if caret != selectedRange() {
                extending = true
                setSelectedRange(caret)
                extending = false
                editingRun = false
            }
        }
        guard let time, let (piece, progress) = selectedRange().length == 0
                ? view?.spot(caret: selection.lowerBound, at: time) : view?.playhead(at: time),
              let layout = layoutManager, let container = textContainer, let storage = textStorage else {
            playheadRect = nil
            return
        }
        let fraction = CGFloat(progress)
        let origin = textContainerOrigin
        let displayRange = TranscriptWritingText.displayRange(piece, indices: indices, length: storage.length)
        guard let (x, line) = Self.playheadGeometry(
            for: displayRange,
            fraction: fraction,
            in: layout,
            container: container,
            storage: storage,
            origin: origin
        ) else {
            playheadRect = nil
            return
        }
        let rect = NSRect(x: x.rounded(), y: origin.y + line.minY + 3, width: 1.5, height: max(1, line.height - 6))
        if rect != playheadRect { playheadRect = rect }
        if !visibleRect.contains(rect) { scrollToVisible(rect) }
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        if let playheadRect {
            let writing = window?.firstResponder === self && selectedRange().length == 0
                && model?.controller?.playing != true
            let idle = NSColor(srgbRed: 0.58, green: 0.51, blue: 1, alpha: 1)
            (writing ? (insertMode ? .systemOrange : colors.map { NSColor($0.brand) } ?? idle) : idle).setFill()
            playheadRect.fill()
        }
        markers.removeAll(keepingCapacity: true)
        guard !reading, !folds.isEmpty, let layout = layoutManager, let container = textContainer else {
            syncMarkerTooltipsIfChanged([])
            return
        }
        let title = fr ? "Annuler la coupe" : "Restore cut"
        let config = NSImage.SymbolConfiguration(pointSize: 11, weight: .semibold)
            .applying(NSImage.SymbolConfiguration(paletteColors: [.systemRed]))
        let icon = NSImage(systemSymbolName: "trash", accessibilityDescription: title)?
            .withSymbolConfiguration(config)
        for fold in folds {
            let glyphs = layout.glyphRange(forCharacterRange: fold.button, actualCharacterRange: nil)
            let space = Self.visualBounds(forGlyphRange: glyphs, in: layout, container: container)
            let rect = NSRect(x: textContainerOrigin.x + space.midX - 9,
                              y: textContainerOrigin.y + space.midY - 8, width: 18, height: 18)
            NSColor.systemRed.withAlphaComponent(0.13).setFill()
            NSBezierPath(roundedRect: rect, xRadius: 4, yRadius: 4).fill()
            icon?.draw(in: rect.insetBy(dx: 3, dy: 2), from: .zero, operation: .sourceOver,
                       fraction: 1, respectFlipped: true, hints: nil)
            markers.append((rect, ["op": "restore", "clipId": fold.cut.clipId,
                                   "sourceSec": fold.cut.sourceSec, "layer": "cut"]))
        }
        syncMarkerTooltipsIfChanged(markers.map { ($0.0, title) })
    }

    private func syncMarkerTooltipsIfChanged(_ next: [(rect: NSRect, title: String)]) {
        let sameCount = next.count == registeredMarkerTooltips.count
        let unchanged = sameCount && zip(next, registeredMarkerTooltips).allSatisfy { lhs, rhs in
            lhs.rect == rhs.rect && lhs.title == rhs.title
        }
        guard !unchanged else { return }
        // Only rebuild tooltip rects when marker geometry/labels actually change;
        // clearing tooltips on every caret-blink draw() resets AppKit's hover timer.
        removeAllToolTips()
        markerTooltipByTag.removeAll()
        registeredMarkerTooltips = next
        for item in next {
            let tag = addToolTip(item.rect, owner: self, userData: nil)
            markerTooltipByTag[tag] = item.title
        }
    }

    @objc func view(
        _ view: NSView,
        stringForToolTip tag: NSView.ToolTipTag,
        point: NSPoint,
        userData data: UnsafeMutableRawPointer?
    ) -> String {
        markerTooltipByTag[tag] ?? ""
    }

    private func payload(_ op: String, _ range: NSRange) -> [String:Any] {
        let span = indices.selection(range)
        return ["op":op,"target":["start":span.lowerBound, "end":span.upperBound]]
    }

    @discardableResult
    private func edit(
        _ command: [String: Any],
        forward: Bool = false,
        word: Bool = false,
        typing: Bool = false
    ) -> Bool {
        guard let colors, let model, !model.busy else { return false }
        let next = model.perform(["edit": command, "at": model.controller?.timelineSec ?? 0, "continue": typing && editingRun, "forward": forward, "word": word])
        guard let next else { return false }
        editingRun = typing
        render(next, palette: colors, force: true)
        return true
    }

    func textView(_ textView: NSTextView, shouldChangeTextIn affectedCharRange: NSRange,
                  replacementString: String?) -> Bool {
        guard !reading, let replacementString, !replacementString.isEmpty else { return false }
        write(replacementString, at: affectedCharRange, typing: true)
        return false
    }

    private func write(_ text: String, at range: NSRange, typing: Bool) {
        var input = payload("write", range)
        input["mode"] = insertMode ? "insert" : "overtype"
        input["text"] = text
        edit(input, typing: typing)
    }

    // Route standard Edit menu actions & shortcuts through the Rust narration engine
    // without letting NSTextView mutate only its mirror.
    override func cut(_ sender: Any?) {
        _ = handleTextCommand("x", clipboard: .general)
    }

    override func copy(_ sender: Any?) {
        _ = handleTextCommand("c", clipboard: .general)
    }

    override func paste(_ sender: Any?) {
        _ = handleTextCommand("v", clipboard: .general)
    }

    private func handleHistory(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .control, .option, .shift])
        let shortcut = flags.subtracting(.shift)
        guard shortcut == .command || shortcut == .control,
              let key = event.charactersIgnoringModifiers?.lowercased(), key == "z" || key == "y" else { return false }
        if model?.busy == false {
            editingRun = false
            let redo = flags.contains(.shift) || key == "y"
            if !reading { model?.history(redo: redo) } else if !redo { model?.undoChoice() }
        }
        return true
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if window?.firstResponder === self {
            if handleHistory(event) { return true }
            let modifiers = event.modifierFlags.intersection([.command, .shift, .control, .option])
            if modifiers == .command, let key = event.charactersIgnoringModifiers?.lowercased(),
               handleTextCommand(key, clipboard: .general) { return true }
        }
        return super.performKeyEquivalent(with: event)
    }

    func handleTextCommand(_ key: String, clipboard: NSPasteboard) -> Bool {
        guard model?.busy == false else { return false }
        if reading && key != "a" && key != "c" { return false }
        let range = selectedRange()
        switch key {
        case "a":
            selectAll(nil)
            choosePosition(selection.upperBound)
        case "c", "x":
            guard range.length > 0 else { return true }
            guard !selection.isEmpty,
                  let text: String = model?.ask(["copied": [selection.lowerBound, selection.upperBound]]).first else { return true }
            clipboard.clearContents()
            if clipboard.setString(text, forType: .string), key == "x" {
                edit(payload("erase", range))
            }
        case "v":
            guard let text = clipboard.string(forType: .string), !text.isEmpty else { return true }
            write(text, at: range, typing: false)
        case "i":
            startInsertedClip()
        case "\r", "\u{3}":
            model?.generate()
        default:
            return false
        }
        return true
    }

    override func keyDown(with event: NSEvent) {
        let flags = event.modifierFlags
        if reading {
            switch event.keyCode {
            case 53: if passageMenu?.isShown == true { model?.clearPick() } else { nextResponder?.keyDown(with: event) }
            case 123...126, 115, 119: super.keyDown(with: event)
            default: break
            }
            return
        }
        if model?.busy == true { return }
        if flags.contains(.control), event.keyCode == 49 { model?.controller?.togglePlay(); return }
        if flags.contains(.control), event.keyCode == 34 { return startInsertedClip() }
        if flags.contains(.control), event.keyCode == 36 || event.keyCode == 76 { return model?.generate() ?? () }
        if event.keyCode == 114 { return insertMode ? clearInsertMode() : startInsertedClip() }
        if event.keyCode == 53 {
            if cutButton?.isHidden == false {
                hideCutButton()
            } else {
                editingRun = false
                window?.makeFirstResponder(nil)
            }
            return
        }
        if event.keyCode == 123 || event.keyCode == 124, flags.contains(.control) || flags.contains(.option) {
            let (back, extend, kept) = (event.keyCode == 123, flags.contains(.shift), selection)
            let to = extend || kept.isEmpty
                ? model?.ask(["jump": head, "back": back]).first ?? head
                : back ? kept.lowerBound : kept.upperBound
            let from = extend ? (head == kept.lowerBound ? kept.upperBound : kept.lowerBound) : to
            setSelectedRange(indices.range(min(from, to), max(from, to)))
            choosePosition(to)
            scrollRangeToVisible(selectedRange())
            return
        }
        if [51, 117, 123, 124].contains(event.keyCode), !flags.contains(.shift) {
            let backward = event.keyCode == 51 || event.keyCode == 123
            let caret = selectedRange().location
            if selection.isEmpty, let fold = folds.first(where: {
                backward ? ($0.range.location < caret && caret <= NSMaxRange($0.range))
                         : NSLocationInRange(caret, $0.range)
            }) {
                setSelectedRange(NSRange(location: backward ? fold.range.location : NSMaxRange(fold.range), length: 0))
                choosePosition()
                return
            }
        }
        if event.keyCode == 51 || event.keyCode == 117 {
            let forward = event.keyCode == 117
            let word = flags.contains(.control) || flags.contains(.option)
            edit(payload("erase", selectedRange()), forward: forward, word: word, typing: !word)
            return
        }
        if handleHistory(event) { return }
        let kept = selection
        switch (event.keyCode, flags.contains(.control), flags.contains(.shift)) {
        // AppKit only scrolls on Home and End.
        case (115, false, false): moveToBeginningOfLine(nil)
        case (115, false, true): moveToBeginningOfLineAndModifySelection(nil)
        case (115, true, false): moveToBeginningOfDocument(nil)
        case (115, true, true): moveToBeginningOfDocumentAndModifySelection(nil)
        case (119, false, false): moveToEndOfLine(nil)
        case (119, false, true): moveToEndOfLineAndModifySelection(nil)
        case (119, true, false): moveToEndOfDocument(nil)
        case (119, true, true): moveToEndOfDocumentAndModifySelection(nil)
        default: super.keyDown(with: event)
        }
        if [123, 124, 125, 126, 115, 119].contains(event.keyCode) {
            // The end that moved leads. The other one is where the selection started.
            choosePosition(selection.lowerBound == kept.lowerBound ? selection.upperBound : selection.lowerBound)
        }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        guard !reading, model?.busy == false else { return nil }
        let offset = min(characterIndexForInsertion(at: convert(event.locationInWindow, from: nil)), string.utf16.count)
        setSelectedRange(NSRange(location: offset, length: 0))
        let menu = NSMenu()
        menu.addItem(withTitle: fr ? "Insérer un clip" : "Insert clip",
                     action: #selector(startInsertedClip), keyEquivalent: "").target = self
        if let piece = view?.at(selection.lowerBound), piece.inserted == true {
            let item = menu.addItem(withTitle: fr ? "Supprimer le clip inséré" : "Delete inserted clip",
                                    action: #selector(deleteInsertedClip), keyEquivalent: "")
            item.target = self
            item.representedObject = piece.clipId
        }
        return menu
    }

    @objc private func deleteInsertedClip(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String, let controller = model?.controller else { return }
        _ = controller.applyCoreCommand(["type": "deleteClip", "clipId": id])
        model?.reload(controller)
    }

    @objc func cutVideo() {
        guard !reading, !selection.isEmpty else { return }
        edit(payload("cut", selectedRange()))
    }

    @objc func startInsertedClip() {
        guard !reading, model?.busy == false else { return }
        setSelectedRange(NSRange(location: indices.utf16(head), length: 0))
        choosePosition()
        insertMode = true
        editingRun = false
        window?.makeFirstResponder(self)
    }

    func clearInsertMode() {
        insertMode = false
    }

    override func becomeFirstResponder() -> Bool {
        needsDisplay = true
        return super.becomeFirstResponder()
    }

    override func cancelOperation(_ sender: Any?) {
        if reading, passageMenu?.isShown == true {
            model?.clearPick()
            return
        }
        if cutButton?.isHidden == false {
            hideCutButton()
            return
        }
        editingRun = false
        window?.makeFirstResponder(nil)
    }

    override func resignFirstResponder() -> Bool {
        clearInsertMode()
        hideCutButton()
        return super.resignFirstResponder()
    }

    override func mouseDown(with event: NSEvent) {
        guard model?.busy == false else { return }
        let point = convert(event.locationInWindow, from: nil)
        if let (_, command) = markers.first(where: { $0.0.contains(point) }) {
            edit(command)
            return
        }
        if event.clickCount == 2, !reading {
            let at = indices.scalar(min(characterIndexForInsertion(at: point), string.utf16.count))
            let unit: [Int] = model?.ask(["unit": at]) ?? []
            if unit.count == 2 {
                setSelectedRange(indices.range(unit[0], unit[1]))
                return choosePosition(unit[1])
            }
        }
        super.mouseDown(with: event)
        // Follow the end under the pointer.
        let up = NSApp.currentEvent.flatMap { $0.type == .leftMouseUp && $0.window === window ? $0 : nil }
        let mouse = convert((up ?? event).locationInWindow, from: nil)
        let at = indices.scalar(min(characterIndexForInsertion(at: mouse), string.utf16.count))
        let (first, last) = (selection.lowerBound, selection.upperBound)
        choosePosition(abs(at - first) < abs(at - last) ? first : last)
    }

    /// The end of the selection that moves, and where the playhead stands.
    private var lead: Int?
    private var head: Int {
        guard let lead, lead == selection.lowerBound || lead == selection.upperBound else { return selection.lowerBound }
        return lead
    }

    func choosePosition(_ lead: Int? = nil) {
        guard !extending, let view else { return }
        self.lead = lead
        editingRun = false
        clearInsertMode()
        if reading { model?.pick(selection) } else { model?.controller?.seek(to: view.position(head)) }
    }
}

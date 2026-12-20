import AppKit
import SwiftUI

struct NarrationCanvas: NSViewRepresentable {
    @ObservedObject var model: NarrationModel
    let locale: String
    let palette: ResolvedThemePalette

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.drawsBackground = false
        scroll.hasHorizontalScroller = false
        let view = NarrationTextView(frame: scroll.contentView.bounds)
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
            width: NarrationTextView.GutterLayout.textContainerInsetX,
            height: NarrationTextView.GutterLayout.textContainerInsetY
        )
        view.textContainer?.lineFragmentPadding = NarrationTextView.GutterLayout.defaultLineFragmentPadding
        view.textContainer?.widthTracksTextView = true
        view.delegate = view
        view.setAccessibilityLabel("Transcript")
        scroll.documentView = view
        model.editor = view
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let editor = scroll.documentView as? NarrationTextView else { return }
        editor.localeCode = locale
        let wasEditable = editor.isEditable
        editor.isEditable = !model.busy
        editor.isSelectable = !model.busy
        if model.busy {
            editor.dismissToolbar()
        }
        if wasEditable != editor.isEditable {
            editor.window?.invalidateCursorRects(for: editor)
        }
        editor.render(model.sheet, palette: palette)
    }
}

final class NarrationToolbarButton: NSButton {
    var isActivePill: Bool = false
    var horizontalPadding: CGFloat = 9
    var verticalPadding: CGFloat = 4

    override var acceptsFirstResponder: Bool { false }

    override var intrinsicContentSize: NSSize {
        let base = super.intrinsicContentSize
        return NSSize(
            width: max(28, ceil(base.width) + horizontalPadding * 2),
            height: max(25, ceil(base.height) + verticalPadding * 2)
        )
    }

    override func resetCursorRects() {
        discardCursorRects()
        addCursorRect(bounds, cursor: isEnabled ? .pointingHand : .arrow)
    }

    override func cursorUpdate(with event: NSEvent) {
        (isEnabled ? NSCursor.pointingHand : NSCursor.arrow).set()
    }
}

private final class NarrationToolbarView: NSStackView {
    var onCursorExit: ((NSPoint) -> Void)?
    private var hoverTrackingArea: NSTrackingArea?

    override var acceptsFirstResponder: Bool { false }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let existing = hoverTrackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .mouseMoved, .cursorUpdate, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        hoverTrackingArea = area
    }

    override func resetCursorRects() {
        discardCursorRects()
        addCursorRect(bounds, cursor: .pointingHand)
    }

    override func cursorUpdate(with event: NSEvent) {
        NSCursor.pointingHand.set()
    }

    override func mouseEntered(with event: NSEvent) {
        NSCursor.pointingHand.set()
    }

    override func mouseMoved(with event: NSEvent) {
        NSCursor.pointingHand.set()
    }

    override func mouseExited(with event: NSEvent) {
        guard superview != nil else { return }
        onCursorExit?(event.locationInWindow)
    }

    override func mouseDown(with event: NSEvent) {
        // Absorb clicks on toolbar padding/gaps so the underlying NSTextView
        // never moves the caret or dismisses the toolbar.
    }

    override func rightMouseDown(with event: NSEvent) {
        // Prevent the underlying NSTextView context menu from opening behind the toolbar.
    }
}

/// One continuous Cocoa text surface. Time labels, dots and recovery icons
/// are drawn in the margin without adding selectable characters or rows.
final class NarrationTextView: NSTextView, NSTextViewDelegate, NSViewToolTipOwner {
    enum GutterLayout {
        static let lineHeight: CGFloat = 24
        static let leftMargin: CGFloat = 12
        static let markerSize: CGFloat = 18
        static let markerGap: CGFloat = 3
        static let markerStep: CGFloat = markerSize + markerGap
        static let timestampRightX: CGFloat = 110
        static let textContainerInsetX: CGFloat = 9
        static let textContainerInsetY: CGFloat = 10
        static let defaultLineFragmentPadding: CGFloat = 5
        static let headIndent: CGFloat = 106
        static let textStartX: CGFloat = textContainerInsetX + defaultLineFragmentPadding + headIndent
        static let silenceDotsStartX: CGFloat = textStartX + 4
        static let markerTopOffset: CGFloat = 5.5
        static let labelTopOffset: CGFloat = 8
        static let rowMidYOffset: CGFloat = 14.5
    }

    weak var model: NarrationModel?
    var localeCode = "en"
    private var view: NarrationSheet?
    private var indices = NarrationIndices("")
    private var colors: ResolvedThemePalette?
    private var extending = false
    private var toolbar: NarrationToolbarView?
    private var cursorTrackingArea: NSTrackingArea?
    private var outsideClickMonitor: Any?
    private weak var observedWindow: NSWindow?
    private(set) var markers: [(NSRect, [String: Any])] = []
    private(set) var registeredMarkerTooltips: [(rect: NSRect, title: String)] = []
    private(set) var markerTooltipByTag: [NSView.ToolTipTag: String] = [:]
    private var muted: NSColor = .secondaryLabelColor
    private var fr: Bool { localeCode.hasPrefix("fr") }
    private var editingRun = false
    private(set) var insertMode = true
    var selection: Range<Int> { indices.selection(selectedRange()) }
    var isToolbarVisible: Bool { toolbar?.superview != nil }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow !== window {
            removeToolbarDismissMonitors()
            if newWindow == nil {
                dismissToolbar()
            }
        }
        super.viewWillMove(toWindow: newWindow)
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if toolbar != nil {
            installToolbarDismissMonitors()
        }
        window?.invalidateCursorRects(for: self)
    }

    override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()
        if resigned {
            dismissToolbar()
        }
        return resigned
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
        let gutterMaxX = min(GutterLayout.textStartX, vis.maxX)
        if gutterMaxX > vis.minX {
            let gutterRect = NSRect(x: vis.minX, y: vis.minY, width: gutterMaxX - vis.minX, height: vis.height)
            addCursorRect(gutterRect, cursor: .arrow)
        }
        if vis.maxX > GutterLayout.textStartX {
            let textMinX = max(vis.minX, GutterLayout.textStartX)
            let textRect = NSRect(x: textMinX, y: vis.minY, width: vis.maxX - textMinX, height: vis.height)
            addCursorRect(textRect, cursor: (isEditable || isSelectable) ? .iBeam : .arrow)
        }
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

    private func isPointInToolbar(_ windowPoint: NSPoint) -> Bool {
        guard let toolbar, !toolbar.isHidden, toolbar.superview != nil else { return false }
        let local = toolbar.convert(windowPoint, from: nil)
        return toolbar.bounds.contains(local)
    }

    func desiredCursor(atWindowPoint windowPoint: NSPoint) -> NSCursor? {
        if isPointInToolbar(windowPoint) {
            return .pointingHand
        }
        let local = convert(windowPoint, from: nil)
        guard visibleRect.contains(local) else { return nil }
        if model?.busy == false, markers.contains(where: { $0.0.contains(local) }) {
            return .pointingHand
        }
        if local.x < GutterLayout.textStartX {
            return .arrow
        }
        return (isEditable || isSelectable) ? .iBeam : .arrow
    }

    private func addBackgroundColor(_ color: NSColor, in range: NSRange, to attributed: NSMutableAttributedString) {
        let ns = attributed.string as NSString
        var cursor = range.location
        let end = NSMaxRange(range)
        while cursor < end {
            let remaining = NSRange(location: cursor, length: end - cursor)
            let newline = ns.rangeOfCharacter(from: .newlines, options: [], range: remaining)
            if newline.location == NSNotFound {
                attributed.addAttribute(.backgroundColor, value: color, range: remaining)
                break
            }
            if newline.location > cursor {
                let segment = NSRange(location: cursor, length: newline.location - cursor)
                attributed.addAttribute(.backgroundColor, value: color, range: segment)
            }
            cursor = NSMaxRange(newline)
        }
    }

    func render(
        _ value: NarrationSheet?,
        palette: ResolvedThemePalette,
        force: Bool = false,
        keepToolbar: Bool? = nil,
        preserveSelection: NSRange? = nil,
        preserveInsertMode: Bool? = nil
    ) {
        guard let value, force || view != value || colors?.isDark != palette.isDark else { return }
        let sheetChanged = (view != value)
        let wasToolbarVisible = isToolbarVisible
        let was = selection.lowerBound
        colors = palette
        view = value
        indices = NarrationIndices(value.text)
        muted = NSColor(palette.muted)
        let paragraph = NSMutableParagraphStyle()
        paragraph.minimumLineHeight = GutterLayout.lineHeight
        paragraph.maximumLineHeight = GutterLayout.lineHeight
        paragraph.headIndent = GutterLayout.headIndent
        paragraph.firstLineHeadIndent = GutterLayout.headIndent
        let body = NSMutableAttributedString(string: value.text, attributes: [
            .paragraphStyle: paragraph, .font: NSFont.systemFont(ofSize: 13),
            .foregroundColor: NSColor(palette.fg)
        ])
        for part in value.pieces where !part.silence {
            let r = indices.range(part)
            if part.voiceRequested || part.generatedVoice {
                addBackgroundColor(NSColor.systemPurple.withAlphaComponent(0.27), in: r, to: body)
            }
            if part.edited { body.addAttribute(.foregroundColor, value: NSColor.systemTeal, range: r) }
            if part.cameraRequested {
                body.addAttributes([.underlineStyle: NSUnderlineStyle.single.rawValue, .underlineColor: NSColor.systemBlue], range: r)
            }
        }
        extending = true
        textStorage?.setAttributedString(body)
        if let preserveSelection {
            let maxLen = string.utf16.count
            let loc = min(max(0, preserveSelection.location), maxLen)
            let len = min(max(0, preserveSelection.length), maxLen - loc)
            setSelectedRange(NSRange(location: loc, length: len))
        } else {
            let end = indices.utf16(value.caret ?? was)
            setSelectedRange(NSRange(location: end, length: 0))
        }
        extending = false
        if preserveSelection == nil, value.caret != nil { scrollRangeToVisible(selectedRange()) }
        if let preserveInsertMode {
            insertMode = preserveInsertMode
            insertionPointColor = insertMode ? .systemOrange : .systemTeal
        } else if sheetChanged, let reportedMode = value.mode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
                  reportedMode == "insert" || reportedMode == "overtype" {
            insertMode = (reportedMode == "insert")
            insertionPointColor = insertMode ? .systemOrange : .systemTeal
        } else if !editingRun {
            updateMode()
        }
        let shouldKeepToolbar = (keepToolbar ?? wasToolbarVisible) && model?.busy != true
        if shouldKeepToolbar {
            showToolbar()
        } else {
            dismissToolbar()
        }
        window?.invalidateCursorRects(for: self)
        needsDisplay = true
    }

    func followPlayback(_ time: Double) {
        guard let view, selectedRange().length == 0 else { return }
        let target = NSRange(location: indices.utf16(view.offset(at: time)), length: 0)
        if selectedRange() != target {
            dismissToolbar()
            setSelectedRange(target)
            scrollRangeToVisible(target)
            editingRun = false
            updateMode()
        }
    }

    private func updateMode() {
        insertMode = view?.suggestsInsert(at: selection) ?? selection.isEmpty
        insertionPointColor = insertMode ? .systemOrange : .systemTeal
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        guard let sheet = view, let layout = layoutManager, let container = textContainer else { return }
        layout.ensureLayout(for: container)
        markers.removeAll()
        var nextMarkerTooltips: [(rect: NSRect, title: String)] = []
        let origin = textContainerOrigin
        let clips = model?.controller?.document.timeline.clips ?? []
        let nums = Dictionary(uniqueKeysWithValues: clips.enumerated().map { ($0.element.id, $0.offset + 1) })
        var rows = Set<Int>()
        var drawnLayersByRow = [Int: [String]]()
        func yAt(_ offset: Int) -> CGFloat {
            let utf = indices.utf16(offset)
            if utf >= string.utf16.count, !layout.extraLineFragmentRect.isEmpty {
                return origin.y + layout.extraLineFragmentRect.minY
            }
            if layout.numberOfGlyphs == 0 { return origin.y }
            let glyph = layout.glyphIndexForCharacter(at: min(utf, max(0, string.utf16.count - 1)))
            return origin.y + layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY
        }
        func addMarker(_ layer: String, _ symbolName: String, _ fallback: String, _ title: String,
                       _ color: NSColor, _ clip: String, _ time: Double, _ y: CGFloat) {
            let row = Int(y.rounded())
            if drawnLayersByRow[row]?.contains(layer) == true { return }
            let slotIndex = drawnLayersByRow[row]?.count ?? 0
            drawnLayersByRow[row, default: []].append(layer)
            let x = GutterLayout.leftMargin + CGFloat(slotIndex) * GutterLayout.markerStep
            let pill = NSRect(
                x: x,
                y: (y + GutterLayout.markerTopOffset).rounded(),
                width: GutterLayout.markerSize,
                height: GutterLayout.markerSize
            )
            color.withAlphaComponent(0.18).setFill()
            NSBezierPath(roundedRect: pill, xRadius: 4.5, yRadius: 4.5).fill()
            color.withAlphaComponent(0.32).setStroke()
            let outline = NSBezierPath(roundedRect: pill.insetBy(dx: 0.5, dy: 0.5), xRadius: 4.5, yRadius: 4.5)
            outline.lineWidth = 0.75
            outline.stroke()
            let config = NSImage.SymbolConfiguration(pointSize: 10, weight: .semibold)
                .applying(NSImage.SymbolConfiguration(paletteColors: [color]))
            if let icon = NSImage(systemSymbolName: symbolName, accessibilityDescription: title)?
                .withSymbolConfiguration(config) {
                let maxSide = pill.width - 5
                let raw = icon.size
                let scale = (raw.width > 0 && raw.height > 0) ? min(1, maxSide / max(raw.width, raw.height)) : 1
                let drawSize = NSSize(width: raw.width * scale, height: raw.height * scale)
                let drawRect = NSRect(
                    x: pill.midX - drawSize.width / 2,
                    y: pill.midY - drawSize.height / 2,
                    width: drawSize.width,
                    height: drawSize.height
                )
                icon.draw(in: drawRect, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
            } else {
                let fallbackAttrs: [NSAttributedString.Key: Any] = [
                    .font: NSFont.systemFont(ofSize: 10.5, weight: .semibold),
                    .foregroundColor: color
                ]
                let glyph = fallback as NSString
                let glyphSize = glyph.size(withAttributes: fallbackAttrs)
                glyph.draw(
                    at: NSPoint(x: pill.midX - glyphSize.width / 2, y: pill.midY - glyphSize.height / 2),
                    withAttributes: fallbackAttrs
                )
            }
            markers.append((pill, ["op": "restore", "clipId": clip, "sourceSec": time, "layer": layer]))
            nextMarkerTooltips.append((rect: pill, title: title))
        }
        // Pack per-row gutter badges in a deterministic left-to-right order: cut, voice, camera.
        for cut in sheet.cuts {
            let after = sheet.pieces.first { $0.startSec >= cut.startSec }
            addMarker("cut", "scissors", "✂", fr ? "Rétablir la coupe" : "Restore cut", .systemRed,
                      cut.clipId, cut.sourceSec, yAt(after?.start ?? sheet.text.unicodeScalars.count))
        }
        for part in sheet.pieces where part.erased || part.edited || part.generatedVoice {
            addMarker("voice", "arrow.uturn.backward", "↶", fr ? "Rétablir la voix" : "Restore voice", .systemPurple,
                      part.clipId, part.sourceStartSec, yAt(part.start))
        }
        for camera in sheet.cameraPassages ?? [] {
            let after = sheet.pieces.first { $0.clipId == camera.clipId && $0.endSec > camera.startSec }
            addMarker("camera", "video.fill", "◉", fr ? "Rétablir la caméra" : "Restore camera", .systemBlue,
                      camera.clipId, camera.sourceSec, yAt(after?.start ?? sheet.text.unicodeScalars.count))
        }
        var previous: String?
        let labelAttrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .regular),
            .foregroundColor: muted
        ]
        for part in sheet.pieces {
            let y = yAt(part.start)
            let row = Int(y.rounded())
            guard rows.insert(row).inserted else { continue }
            if previous != part.clipId, drawnLayersByRow[row]?.isEmpty != false, let label = nums[part.clipId] {
                ("#\(label)" as NSString).draw(
                    at: NSPoint(x: GutterLayout.leftMargin, y: y + GutterLayout.labelTopOffset),
                    withAttributes: labelAttrs
                )
            }
            previous = part.clipId
            let time = (String(format: "%.1f", model?.controller?.programmeTime(part.startSec) ?? part.startSec) + "s") as NSString
            time.draw(
                at: NSPoint(
                    x: GutterLayout.timestampRightX - time.size(withAttributes: labelAttrs).width,
                    y: y + GutterLayout.labelTopOffset
                ),
                withAttributes: labelAttrs
            )
            if part.silence {
                let dots = NSBezierPath()
                let dotY = (y + GutterLayout.rowMidYOffset).rounded()
                dots.move(to: NSPoint(x: GutterLayout.silenceDotsStartX, y: dotY))
                dots.line(to: NSPoint(x: max(GutterLayout.silenceDotsStartX + 2, bounds.width - GutterLayout.leftMargin), y: dotY))
                dots.setLineDash([1, 10], count: 2, phase: 0)
                muted.withAlphaComponent(0.65).setStroke()
                dots.stroke()
            }
        }
        syncMarkerTooltipsIfChanged(nextMarkerTooltips)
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
        typing: Bool = false,
        keepToolbar: Bool? = nil,
        preserveSelection: NSRange? = nil,
        preserveInsertMode: Bool? = nil
    ) -> Bool {
        guard let colors, let model, !model.busy else { return false }
        let next = model.perform(["edit": command, "continue": typing && editingRun, "forward": forward])
        guard let next else { return false }
        editingRun = typing
        render(
            next,
            palette: colors,
            force: true,
            keepToolbar: keepToolbar,
            preserveSelection: preserveSelection,
            preserveInsertMode: preserveInsertMode
        )
        return true
    }

    func textView(_ textView: NSTextView, shouldChangeTextIn affectedCharRange: NSRange,
                  replacementString: String?) -> Bool {
        guard let replacementString, !replacementString.isEmpty else { return false }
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

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let modifiers = event.modifierFlags.intersection([.command, .shift, .control, .option])
        if window?.firstResponder === self,
           let key = event.charactersIgnoringModifiers?.lowercased() {
            if modifiers == .command && handleTextCommand(key, clipboard: .general) {
                return true
            }
            if (modifiers == .command || modifiers == [.command, .shift]) && key == "z" {
                if modifiers.contains(.shift) {
                    model?.controller?.redo()
                } else {
                    model?.controller?.undo()
                }
                return true
            }
        }
        return super.performKeyEquivalent(with: event)
    }

    func handleTextCommand(_ key: String, clipboard: NSPasteboard) -> Bool {
        guard model?.busy == false else { return false }
        let range = selectedRange()
        switch key {
        case "a":
            selectAll(nil)
            choosePosition()
        case "c", "x":
            guard range.length > 0 else { return true }
            let text = (string as NSString).substring(with: range)
            clipboard.clearContents()
            if clipboard.setString(text, forType: .string), key == "x" {
                edit(payload("erase", range))
            }
        case "v":
            guard let text = clipboard.string(forType: .string), !text.isEmpty else { return true }
            write(text, at: range, typing: false)
        default:
            return false
        }
        return true
    }

    override func keyDown(with event: NSEvent) {
        let flags = event.modifierFlags
        if flags.contains(.control), event.keyCode == 46 { model?.microphone(language: localeCode); return }
        if model?.busy == true { return }
        if flags.contains(.control), event.keyCode == 49 { model?.controller?.togglePlay(); return }
        if flags.contains(.control), event.keyCode == 115 || event.keyCode == 119 {
            let location = event.keyCode == 115 ? 0 : string.utf16.count
            setSelectedRange(NSRange(location: location, length: 0))
            scrollRangeToVisible(selectedRange())
            choosePosition()
            return
        }
        if event.keyCode == 114 {
            insertMode.toggle()
            insertionPointColor = insertMode ? .systemOrange : .systemTeal
            editingRun = false
            showToolbar()
            return
        }
        if event.keyCode == 53 { dismissToolbar(); return }
        if event.keyCode == 51 || event.keyCode == 117 {
            let cut = flags.contains(.control)
            if event.isARepeat, !cut, view?.at(selection.lowerBound)?.silence == true { return }
            edit(payload(cut ? "cut" : "erase", selectedRange()), forward: event.keyCode == 117, typing: true)
            return
        }
        if flags.contains(.command), event.charactersIgnoringModifiers?.lowercased() == "z" {
            if flags.contains(.shift) { model?.controller?.redo() } else { model?.controller?.undo() }
            return
        }
        super.keyDown(with: event)
    }

    override func mouseDown(with event: NSEvent) {
        guard model?.busy == false else { return }
        let point = convert(event.locationInWindow, from: nil)
        if let (_, command) = markers.first(where: { $0.0.contains(point) }) {
            edit(command)
            return
        }
        super.mouseDown(with: event)
        choosePosition()
    }

    override func keyUp(with event: NSEvent) {
        super.keyUp(with: event)
        if [123,124,125,126,115,119].contains(event.keyCode) { choosePosition() }
    }

    private func choosePosition() {
        guard !extending, let view else { return }
        editingRun = false
        updateMode()
        model?.controller?.seek(to: view.position(selection.lowerBound))
        showToolbar()
    }

    func dismissToolbar() {
        removeToolbarDismissMonitors()
        guard let existing = toolbar else { return }
        existing.onCursorExit = nil
        existing.removeFromSuperview()
        toolbar = nil
        window?.invalidateCursorRects(for: self)
        if let window, let cursor = desiredCursor(atWindowPoint: window.mouseLocationOutsideOfEventStream) {
            cursor.set()
        }
    }

    private func installToolbarDismissMonitors() {
        guard let window else { return }
        if observedWindow !== window {
            removeToolbarDismissMonitors()
            observedWindow = window
            NotificationCenter.default.addObserver(
                self,
                selector: #selector(handleWindowDidResignKey(_:)),
                name: NSWindow.didResignKeyNotification,
                object: window
            )
        }
        if outsideClickMonitor == nil {
            outsideClickMonitor = NSEvent.addLocalMonitorForEvents(
                matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]
            ) { [weak self] event in
                MainActor.assumeIsolated {
                    self?.handleWindowMouseDown(event)
                }
                return event
            }
        }
    }

    private func removeToolbarDismissMonitors() {
        if let monitor = outsideClickMonitor {
            NSEvent.removeMonitor(monitor)
            outsideClickMonitor = nil
        }
        if let observedWindow {
            NotificationCenter.default.removeObserver(
                self,
                name: NSWindow.didResignKeyNotification,
                object: observedWindow
            )
            self.observedWindow = nil
        }
    }

    @objc private func handleWindowDidResignKey(_ notification: Notification) {
        dismissToolbar()
    }

    private func handleWindowMouseDown(_ event: NSEvent) {
        guard isToolbarVisible, let window = self.window, event.window === window else { return }
        _ = dismissToolbarIfOutsideWindowPoint(event.locationInWindow)
    }

    @discardableResult
    func dismissToolbarIfOutsideWindowPoint(_ windowPoint: NSPoint) -> Bool {
        guard isToolbarVisible else { return false }
        if isPointInToolbar(windowPoint) { return false }
        let containerView: NSView = enclosingScrollView ?? self
        let containerPoint = containerView.convert(windowPoint, from: nil)
        if containerView.bounds.contains(containerPoint) { return false }
        dismissToolbar()
        Task { @MainActor [weak self] in
            guard let self, self.window?.firstResponder === self else { return }
            self.window?.makeFirstResponder(nil)
        }
        return true
    }

    private func showToolbar() {
        if let existing = toolbar {
            existing.onCursorExit = nil
            existing.removeFromSuperview()
            toolbar = nil
        }
        guard let view, let layout = layoutManager, let colors else {
            removeToolbarDismissMonitors()
            return
        }
        if let container = textContainer {
            layout.ensureLayout(for: container)
        }
        let selected = selection
        let focus = view.at(selected.lowerBound)
        let picked = selected.isEmpty ? focus.map { [$0] } ?? [] :
            view.pieces.filter { !$0.silence && $0.start < selected.upperBound && $0.end > selected.lowerBound }
        let hasSpeech = picked.contains(where: { !$0.silence })
        let voiceActive = hasSpeech && picked.allSatisfy { $0.voiceRequested || $0.generatedVoice }
        let cameraActive = hasSpeech && picked.allSatisfy(\.cameraRequested)

        let stack = NarrationToolbarView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 5
        stack.edgeInsets = NSEdgeInsets(top: 6, left: 7, bottom: 6, right: 7)
        stack.wantsLayer = true
        let popoverBg = colors.isDark
            ? NSColor(srgbRed: 0.08, green: 0.10, blue: 0.14, alpha: 0.96)
            : NSColor(srgbRed: 0.99, green: 0.99, blue: 1.0, alpha: 0.98)
        let popoverBorder = colors.isDark
            ? NSColor.white.withAlphaComponent(0.16)
            : NSColor.black.withAlphaComponent(0.14)
        stack.layer?.backgroundColor = popoverBg.cgColor
        stack.layer?.cornerRadius = 10
        stack.layer?.borderWidth = 1
        stack.layer?.borderColor = popoverBorder.cgColor
        stack.shadow = {
            let s = NSShadow()
            s.shadowBlurRadius = 12
            s.shadowOffset = NSSize(width: 0, height: -3)
            s.shadowColor = NSColor.black.withAlphaComponent(colors.isDark ? 0.45 : 0.16)
            return s
        }()
        stack.onCursorExit = { [weak self] windowPoint in
            guard let self else { return }
            if let cursor = self.desiredCursor(atWindowPoint: windowPoint) {
                cursor.set()
            } else {
                NSCursor.arrow.set()
            }
        }

        let brandAccent = NSColor(colors.brand)
        let idleFill = colors.isDark
            ? NSColor.white.withAlphaComponent(0.06)
            : NSColor.black.withAlphaComponent(0.045)
        let idleBorder = colors.isDark
            ? NSColor.white.withAlphaComponent(0.12)
            : NSColor.black.withAlphaComponent(0.10)
        let idleFg = NSColor(colors.fg)

        func makePillButton(
            title: String,
            symbolName: String? = nil,
            tag: Int,
            help: String,
            active: Bool = false,
            accent: NSColor = brandAccent,
            isKeycap: Bool = false
        ) -> NarrationToolbarButton {
            let b = NarrationToolbarButton(title: title, target: self, action: #selector(contextAction(_:)))
            b.tag = tag
            b.isActivePill = active
            b.bezelStyle = .inline
            b.isBordered = false
            b.refusesFirstResponder = true
            b.toolTip = help
            b.setAccessibilityLabel(help)
            b.wantsLayer = true
            b.layer?.cornerRadius = 6.5
            b.layer?.borderWidth = 1.0
            b.horizontalPadding = isKeycap ? 7 : 9
            b.verticalPadding = 3.5

            let fgColor = active ? accent : idleFg
            let fillColor = active
                ? accent.withAlphaComponent(colors.isDark ? 0.24 : 0.16)
                : idleFill
            let borderColor = active
                ? accent.withAlphaComponent(colors.isDark ? 0.80 : 0.65)
                : idleBorder
            b.layer?.backgroundColor = fillColor.cgColor
            b.layer?.borderColor = borderColor.cgColor

            let font = isKeycap
                ? NSFont.monospacedSystemFont(ofSize: 11, weight: .semibold)
                : NSFont.systemFont(ofSize: 11.5, weight: active ? .semibold : .medium)
            b.font = font
            b.attributedTitle = NSAttributedString(
                string: title,
                attributes: [.font: font, .foregroundColor: fgColor]
            )
            if let symbolName {
                let symCfg = NSImage.SymbolConfiguration(pointSize: isKeycap ? 10.5 : 11, weight: active ? .semibold : .medium)
                if let img = NSImage(systemSymbolName: symbolName, accessibilityDescription: help)?
                    .withSymbolConfiguration(symCfg) {
                    b.image = img
                    b.imagePosition = title.isEmpty ? .imageOnly : .imageLeading
                    b.imageHugsTitle = true
                }
            }
            b.contentTintColor = fgColor
            b.heightAnchor.constraint(equalToConstant: 25).isActive = true
            return b
        }

        let modeRow = NSStackView()
        modeRow.orientation = .horizontal
        modeRow.alignment = .centerY
        modeRow.spacing = 5
        modeRow.addArrangedSubview(
            makePillButton(
                title: fr ? "Insertion" : "Insert",
                tag: 0,
                help: fr ? "Insertion · prolonge sur image figée" : "Insert · extend with a held frame",
                active: insertMode,
                accent: .systemOrange
            )
        )
        modeRow.addArrangedSubview(
            makePillButton(
                title: fr ? "Refrappe" : "Overtype",
                tag: 1,
                help: fr ? "Refrappe · conserve la durée" : "Overtype · keep duration",
                active: !insertMode,
                accent: brandAccent
            )
        )
        if !hasSpeech {
            modeRow.addArrangedSubview(
                makePillButton(
                    title: "⌃⌫",
                    symbolName: "scissors",
                    tag: 5,
                    help: fr ? "Couper la vidéo · ⌃⌫" : "Cut video · ⌃⌫",
                    active: false,
                    accent: .systemRed,
                    isKeycap: true
                )
            )
        }
        stack.addArrangedSubview(modeRow)

        if hasSpeech {
            let mediaRow = NSStackView()
            mediaRow.orientation = .horizontal
            mediaRow.alignment = .centerY
            mediaRow.spacing = 5
            mediaRow.addArrangedSubview(
                makePillButton(
                    title: fr ? "Voix" : "Voice",
                    symbolName: voiceActive ? "checkmark.circle.fill" : "waveform",
                    tag: 2,
                    help: fr ? "Refaire la voix" : "Regenerate voice",
                    active: voiceActive,
                    accent: .systemPurple
                )
            )
            mediaRow.addArrangedSubview(
                makePillButton(
                    title: fr ? "Caméra" : "Camera",
                    symbolName: cameraActive ? "checkmark.circle.fill" : "video",
                    tag: 3,
                    help: fr ? "Refaire la caméra" : "Regenerate camera",
                    active: cameraActive,
                    accent: .systemBlue
                )
            )
            mediaRow.addArrangedSubview(
                makePillButton(
                    title: "⌫",
                    symbolName: "speaker.slash",
                    tag: 4,
                    help: fr ? "Effacer la voix · ⌫" : "Erase voice · ⌫",
                    active: false,
                    accent: idleFg,
                    isKeycap: true
                )
            )
            mediaRow.addArrangedSubview(
                makePillButton(
                    title: "⌃⌫",
                    symbolName: "scissors",
                    tag: 5,
                    help: fr ? "Couper la vidéo · ⌃⌫" : "Cut video · ⌃⌫",
                    active: false,
                    accent: .systemRed,
                    isKeycap: true
                )
            )
            stack.addArrangedSubview(mediaRow)
        }

        let visible = visibleRect
        stack.layoutSubtreeIfNeeded()
        let size = stack.fittingSize
        let loc = selectedRange().location
        let y: CGFloat
        if loc >= string.utf16.count, !layout.extraLineFragmentRect.isEmpty {
            y = layout.extraLineFragmentRect.minY + textContainerOrigin.y
        } else if layout.numberOfGlyphs == 0 {
            y = visible.minY + GutterLayout.textContainerInsetY
        } else {
            let clampedLoc = min(loc, max(0, string.utf16.count - 1))
            y = layout.lineFragmentRect(forGlyphAt: layout.glyphIndexForCharacter(at: clampedLoc), effectiveRange: nil).minY + textContainerOrigin.y
        }
        let barY = y + 25 + size.height <= visible.maxY ? y + 25 : max(visible.minY, y - size.height - 2)
        let barX = max(visible.minX + 6, min(visible.maxX - size.width - 8, max(GutterLayout.leftMargin, visible.maxX - size.width - 10)))
        stack.frame = NSRect(x: barX, y: barY, width: size.width, height: size.height)
        addSubview(stack)
        stack.layoutSubtreeIfNeeded()
        toolbar = stack
        installToolbarDismissMonitors()
        window?.invalidateCursorRects(for: self)
        window?.invalidateCursorRects(for: stack)
        if let window, isPointInToolbar(window.mouseLocationOutsideOfEventStream) {
            NSCursor.pointingHand.set()
        }
    }

    @objc private func contextAction(_ sender: NSButton) {
        guard let view else { return }
        let r = selectedRange()
        let wasInsertMode = insertMode
        let target = r.length == 0 ? view.at(selection.lowerBound).map(indices.range) ?? r : r
        let selected = indices.selection(target)
        let picked = view.pieces.filter { !$0.silence && $0.start < selected.upperBound && $0.end > selected.lowerBound }
        switch sender.tag {
        case 0, 1:
            insertMode = sender.tag == 0
            insertionPointColor = insertMode ? .systemOrange : .systemTeal
            editingRun = false
            showToolbar()
        case 2, 3:
            var request = payload("setMedia", target)
            if sender.tag == 2 {
                request["voice"] = !picked.allSatisfy { $0.voiceRequested || $0.generatedVoice }
            } else {
                request["camera"] = !picked.allSatisfy(\.cameraRequested)
            }
            if !edit(request, keepToolbar: true, preserveSelection: r, preserveInsertMode: wasInsertMode) {
                showToolbar()
            }
        case 4, 5:
            if !edit(payload(sender.tag == 4 ? "erase" : "cut", target), keepToolbar: true) {
                showToolbar()
            }
        default:
            break
        }
        if window?.firstResponder !== self {
            window?.makeFirstResponder(self)
        }
    }
}

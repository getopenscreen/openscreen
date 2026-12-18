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
        view.textContainerInset = NSSize(width: 9, height: 10)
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
        editor.isEditable = !model.busy
        editor.isSelectable = !model.busy
        editor.render(model.sheet, palette: palette)
    }
}

/// One continuous Cocoa text surface. Time labels, dots and recovery icons
/// are drawn in the margin without adding selectable characters or rows.
final class NarrationTextView: NSTextView, NSTextViewDelegate {
    weak var model: NarrationModel?
    var localeCode = "en"
    private var view: NarrationSheet?
    private var indices = NarrationIndices("")
    private var colors: ResolvedThemePalette?
    private var extending = false
    private var toolbar: NSView?
    private var markers: [(NSRect, [String: Any])] = []
    private var tooltipOwners = [NSString]()
    private var muted: NSColor = .secondaryLabelColor
    private var fr: Bool { localeCode.hasPrefix("fr") }
    private var editingRun = false
    private(set) var insertMode = true
    var selection: Range<Int> { indices.selection(selectedRange()) }

    func render(_ value: NarrationSheet?, palette: ResolvedThemePalette, force: Bool = false) {
        guard let value, force || view != value || colors?.isDark != palette.isDark else { return }
        let was = selection.lowerBound
        colors = palette
        view = value
        toolbar?.removeFromSuperview()
        indices = NarrationIndices(value.text)
        muted = NSColor(palette.muted)
        let paragraph = NSMutableParagraphStyle()
        paragraph.minimumLineHeight = 24
        paragraph.maximumLineHeight = 24
        paragraph.headIndent = 83
        paragraph.firstLineHeadIndent = 83
        let body = NSMutableAttributedString(string: value.text, attributes: [
            .paragraphStyle: paragraph, .font: NSFont.systemFont(ofSize: 13),
            .foregroundColor: NSColor(palette.fg)
        ])
        for part in value.pieces where !part.silence {
            let r = indices.range(part)
            if part.voiceRequested || part.generatedVoice {
                body.addAttribute(.backgroundColor, value: NSColor.systemPurple.withAlphaComponent(0.27), range: r)
            }
            if part.edited { body.addAttribute(.foregroundColor, value: NSColor.systemTeal, range: r) }
            if part.cameraRequested {
                body.addAttributes([.underlineStyle: NSUnderlineStyle.single.rawValue, .underlineColor: NSColor.systemBlue], range: r)
            }
        }
        extending = true
        textStorage?.setAttributedString(body)
        let end = indices.utf16(value.caret ?? was)
        setSelectedRange(NSRange(location: end, length: 0))
        extending = false
        if value.caret != nil { scrollRangeToVisible(selectedRange()) }
        if !editingRun { updateMode() }
        needsDisplay = true
    }

    func followPlayback(_ time: Double) {
        guard let view, selectedRange().length == 0 else { return }
        let target = NSRange(location: indices.utf16(view.offset(at: time)), length: 0)
        if selectedRange() != target {
            toolbar?.removeFromSuperview()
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
        removeAllToolTips()
        tooltipOwners.removeAll()
        let origin = textContainerOrigin
        let clips = model?.controller?.document.timeline.clips ?? []
        let nums = Dictionary(uniqueKeysWithValues: clips.enumerated().map { ($0.element.id, $0.offset + 1) })
        var rows = Set<Int>()
        var positions = [Int: [CGFloat]]()
        func yAt(_ offset: Int) -> CGFloat {
            let utf = indices.utf16(offset)
            if utf >= string.utf16.count, !layout.extraLineFragmentRect.isEmpty {
                return origin.y + layout.extraLineFragmentRect.minY
            }
            if layout.numberOfGlyphs == 0 { return origin.y }
            let glyph = layout.glyphIndexForCharacter(at: min(utf, max(0, string.utf16.count - 1)))
            return origin.y + layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY
        }
        func addMarker(_ layer: String, _ symbol: String, _ title: String, _ color: NSColor,
                       _ clip: String, _ time: Double, _ y: CGFloat) {
            let row = Int(y)
            let x: CGFloat = layer == "cut" ? 5 : layer == "voice" ? 22 : 39
            if positions[row]?.contains(x) == true { return }
            positions[row, default: []].append(x)
            let rect = NSRect(x: x, y: y, width: 17, height: 20)
            color.withAlphaComponent(0.17).setFill()
            NSBezierPath(roundedRect: rect.insetBy(dx: 1, dy: 2), xRadius: 4, yRadius: 4).fill()
            (symbol as NSString).draw(at: NSPoint(x: x+2, y:y+3), withAttributes: [
                .font: NSFont.systemFont(ofSize: 11, weight: .semibold), .foregroundColor: color])
            markers.append((rect, ["op":"restore", "clipId":clip, "sourceSec":time, "layer":layer]))
            tooltipOwners.append(title as NSString)
            addToolTip(rect, owner: tooltipOwners[tooltipOwners.count - 1], userData: nil)
        }
        for cut in sheet.cuts {
            let after = sheet.pieces.first { $0.startSec >= cut.startSec }
            addMarker("cut", "✂", fr ? "Rétablir la coupe" : "Restore cut", .systemRed,
                      cut.clipId, cut.sourceSec, yAt(after?.start ?? sheet.text.unicodeScalars.count))
        }
        for camera in sheet.cameraPassages ?? [] {
            let after = sheet.pieces.first { $0.clipId == camera.clipId && $0.endSec > camera.startSec }
            addMarker("camera", "◉", fr ? "Rétablir la caméra" : "Restore camera", .systemBlue,
                      camera.clipId, camera.sourceSec, yAt(after?.start ?? sheet.text.unicodeScalars.count))
        }
        var previous: String?
        for part in sheet.pieces {
            let y = yAt(part.start)
            let row = Int(y)
            if part.erased || part.edited || part.generatedVoice {
                addMarker("voice", "↶", fr ? "Rétablir la voix" : "Restore voice", .systemPurple,
                          part.clipId, part.sourceStartSec, y)
            }
            guard rows.insert(row).inserted else { continue }
            let attr: [NSAttributedString.Key:Any] = [.font: NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .regular), .foregroundColor: muted]
            if previous != part.clipId, positions[row]?.isEmpty != false, let label = nums[part.clipId] {
                ("#\(label)" as NSString).draw(at: NSPoint(x: 8, y: y+4), withAttributes: attr)
            }
            previous = part.clipId
            let time = (String(format: "%.1f", model?.controller?.programmeTime(part.startSec) ?? part.startSec) + "s") as NSString
            time.draw(at: NSPoint(x: 91 - time.size(withAttributes: attr).width, y: y+4), withAttributes: attr)
            if part.silence {
                let dots = NSBezierPath()
                dots.move(to: NSPoint(x: 101, y: y+11))
                dots.line(to: NSPoint(x: max(103,bounds.width-10), y: y+11))
                dots.setLineDash([1, 10], count: 2, phase: 0)
                muted.withAlphaComponent(0.65).setStroke()
                dots.stroke()
            }
        }
    }

    private func payload(_ op: String, _ range: NSRange) -> [String:Any] {
        let span = indices.selection(range)
        return ["op":op,"target":["start":span.lowerBound, "end":span.upperBound]]
    }

    @discardableResult
    private func edit(_ command: [String:Any], forward: Bool = false, typing: Bool = false) -> Bool {
        guard let colors, let model, !model.busy else { return false }
        let next = model.perform(["edit":command, "continue":typing && editingRun, "forward":forward])
        guard let next else { return false }
        editingRun = typing
        render(next, palette: colors, force: true)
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
            editingRun = false
            showToolbar()
            return
        }
        if event.keyCode == 53 { toolbar?.removeFromSuperview(); return }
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

    private func showToolbar() {
        toolbar?.removeFromSuperview()
        guard let view, let layout = layoutManager, let colors else { return }
        let selected = selection
        let focus = view.at(selected.lowerBound)
        let picked = selected.isEmpty ? focus.map { [$0] } ?? [] :
            view.pieces.filter { !$0.silence && $0.start < selected.upperBound && $0.end > selected.lowerBound }
        let stack = NSStackView()
        stack.orientation = .horizontal
        stack.spacing = 4
        stack.edgeInsets = NSEdgeInsets(top: 4, left: 6, bottom: 4, right: 6)
        stack.wantsLayer = true
        stack.layer?.backgroundColor = NSColor(colors.surface2).cgColor
        stack.layer?.cornerRadius = 9
        stack.layer?.borderWidth = 1
        stack.layer?.borderColor = NSColor(colors.border).cgColor
        func button(_ title: String, _ tag: Int, _ help: String, _ active: Bool = false, symbol: Bool = true) {
            let b = NSButton(title: title, target: self, action: #selector(contextAction(_:)))
            b.tag = tag
            b.bezelStyle = .inline
            b.isBordered = false
            b.toolTip = help
            b.setAccessibilityLabel(help)
            b.font = .systemFont(ofSize: 12, weight: .medium)
            if symbol { b.image = NSImage(systemSymbolName: title, accessibilityDescription: help); b.title = "" }
            b.contentTintColor = active ? .systemTeal : NSColor(colors.fg)
            b.widthAnchor.constraint(greaterThanOrEqualToConstant: 27).isActive = true
            b.heightAnchor.constraint(equalToConstant: 24).isActive = true
            stack.addArrangedSubview(b)
        }
        button(fr ? "Insertion" : "Insert",0,"Insert · extend with a held frame",insertMode,symbol:false)
        button(fr ? "Refrappe" : "Overtype",1,"Overtype · keep duration",!insertMode,symbol:false)
        if picked.contains(where: { !$0.silence }) {
            button("waveform",2,fr ? "Refaire la voix" : "Regenerate voice",picked.allSatisfy { $0.voiceRequested || $0.generatedVoice })
            button("video",3,fr ? "Refaire la caméra" : "Regenerate camera",picked.allSatisfy(\.cameraRequested))
            button("speaker.slash",4,fr ? "Effacer la voix · ⌫" : "Erase voice · ⌫")
        }
        button("scissors",5,fr ? "Couper la vidéo · ⌃⌫" : "Cut video · ⌃⌫")
        let visible = visibleRect
        let size = stack.fittingSize
        let loc = min(selectedRange().location, max(0, string.utf16.count - 1))
        let y = layout.numberOfGlyphs == 0 ? visible.minY + 10 :
            layout.lineFragmentRect(forGlyphAt: layout.glyphIndexForCharacter(at: loc), effectiveRange: nil).minY + textContainerOrigin.y
        let barY = y + 25 + size.height <= visible.maxY ? y + 25 : max(visible.minY, y - size.height - 2)
        stack.frame = NSRect(x: max(4, visible.maxX - size.width - 10), y: barY, width: size.width, height: size.height)
        addSubview(stack)
        toolbar = stack
    }

    @objc private func contextAction(_ sender: NSButton) {
        guard let view else { return }
        let r = selectedRange()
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
            if sender.tag == 2 { request["voice"] = !picked.allSatisfy { $0.voiceRequested || $0.generatedVoice } }
            else { request["camera"] = !picked.allSatisfy(\.cameraRequested) }
            edit(request)
            if NSMaxRange(r) <= string.utf16.count { setSelectedRange(r) }
        case 4, 5: edit(payload(sender.tag == 4 ? "erase" : "cut", target))
        default: break
        }
        window?.makeFirstResponder(self)
    }
}

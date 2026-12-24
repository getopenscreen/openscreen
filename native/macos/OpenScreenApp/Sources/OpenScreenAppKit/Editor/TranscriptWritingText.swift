import AppKit

/// Plain, continuous writing surface. The shared core owns separators and
/// paragraph boundaries so editor offsets match both timeline and captions.
enum TranscriptWritingText {
    struct Fold {
        let cut: NarrationSheet.Cut
        let range: NSRange
        let button: NSRange
    }

    struct Projection {
        let body: NSAttributedString
        let indices: NarrationIndices
        let folds: [Fold]
    }

    /// `marks` are the passages of the read-only review. Nil while writing.
    static func render(_ sheet: NarrationSheet, palette: ResolvedThemePalette, marks: [NarrationPlan.Mark]?) -> Projection {
        let paragraph = NSMutableParagraphStyle()
        paragraph.minimumLineHeight = 24
        paragraph.paragraphSpacing = 10
        let text = sheet.writingText ?? sheet.text
        let attributes: [NSAttributedString.Key: Any] = [
            .paragraphStyle: paragraph, .font: NSFont.systemFont(ofSize: 14),
            // Centre the glyphs in the taller line, where backgrounds are drawn.
            .baselineOffset: 3.5,
            .foregroundColor: NSColor(palette.fg)
        ]
        let active = NarrationIndices(text)
        let body = NSMutableAttributedString(string: text, attributes: attributes)
        for (index, part) in sheet.pieces.enumerated() where part.inserted == true {
            var range = displayRange(part, indices: active, length: body.length)
            // Include the separator between words of one inserted clip.
            if index + 1 < sheet.pieces.count, sheet.pieces[index + 1].clipId == part.clipId {
                range.length = max(range.length, active.utf16(sheet.pieces[index + 1].start) - range.location)
            }
            body.addAttribute(.backgroundColor, value: NSColor(palette.muted).withAlphaComponent(0.2), range: range)
        }
        // A silence is about as wide as the text that fits in it: 85 points per second.
        let blank = NSAttributedString(string: "\u{00a0}", attributes: attributes).size().width
        for part in sheet.pieces where part.silence {
            body.addAttribute(.kern, value: 6.8 - blank, range: displayRange(part, indices: active, length: body.length))
        }
        // Cuts and pieces arrive in timeline order. Project them once per
        // change without inserting the archived text into the live model.
        var folds: [Fold] = []
        var decorations: [Int: Int] = [:]
        var cursor = 0
        var insertedLength = 0
        let total = text.unicodeScalars.count
        for cut in sheet.cuts {
            while cursor < sheet.pieces.count && sheet.pieces[cursor].startSec < cut.startSec {
                cursor += 1
            }
            let anchor = cursor < sheet.pieces.count ? sheet.pieces[cursor].start : total
            let start = active.utf16(anchor) + insertedLength
            let raw = cut.text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let label = raw.isEmpty ? "…" : raw
            // A nonbreaking space reserves room for the attached restore button.
            let archive = NSMutableAttributedString(string: label + (marks == nil ? "\u{00a0}\u{00a0} " : " "), attributes: attributes)
            let labelRange = NSRange(location: 0, length: label.utf16.count)
            archive.addAttributes([
                .strikethroughStyle: NSUnderlineStyle.single.rawValue,
                .foregroundColor: NSColor(palette.muted)
            ], range: labelRange)
            let button = NSRange(location: labelRange.length, length: marks == nil ? 2 : 0)
            if marks == nil { archive.addAttribute(.kern, value: 6, range: button) }
            body.insert(archive, at: start)
            folds.append(Fold(cut: cut, range: NSRange(location: start, length: archive.length),
                              button: NSRange(location: start + button.location, length: button.length)))
            decorations[anchor, default: 0] += archive.length
            insertedLength += archive.length
        }
        let indices = NarrationIndices(text, decorations: decorations)
        for mark in marks ?? [] {
            guard let color = underline(mark.status) else { continue }
            body.addAttributes([.underlineStyle: NSUnderlineStyle.thick.rawValue, .underlineColor: color],
                               range: indices.range(mark.start, mark.end))
        }
        // Archived words never belong to a passage.
        if marks != nil { folds.forEach { body.removeAttribute(.underlineStyle, range: $0.range) } }
        return Projection(body: body, indices: indices, folds: folds)
    }

    static func underline(_ status: String) -> NSColor? {
        switch status {
        case "voiceGap": .systemOrange
        case "cameraGap": .systemPurple
        case "prepared": .systemBlue
        default: nil
        }
    }

    static func displayRange(
        _ piece: NarrationSheet.Piece, indices: NarrationIndices, length: Int
    ) -> NSRange {
        guard piece.silence, length > 0 else { return indices.range(piece) }
        // The separator after a silence is its last position.
        let range = indices.range(piece.start, piece.start + piece.count)
        let start = min(range.location, length - 1)
        return NSRange(location: start, length: max(1, min(range.length, length - start)))
    }
}

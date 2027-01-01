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

    /// Resolve paragraph base writing direction per UAX #9 P2/P3 (first strong character),
    /// skipping weak numbers, whitespace, punctuation, combining marks, and bidi isolates.
    static func isRTLParagraph(_ text: String, fallback: Bool = false) -> Bool {
        var isolateDepth = 0
        for scalar in text.unicodeScalars {
            let v = scalar.value
            if v == 0x2066 || v == 0x2067 || v == 0x2068 {
                isolateDepth += 1
                continue
            }
            if v == 0x2069 {
                if isolateDepth > 0 { isolateDepth -= 1 }
                continue
            }
            if isolateDepth > 0 { continue }
            // Explicit directional marks
            if v == 0x200F || v == 0x061C { return true }
            if v == 0x200E { return false }
            // Numeric general categories include both strong and weak bidi classes.
            let cat = scalar.properties.generalCategory
            if cat == .decimalNumber || cat == .letterNumber || cat == .otherNumber {
                if let rtl = numericWritingDirection(v) { return rtl }
                continue
            }
            if cat == .nonspacingMark || cat == .spacingMark || cat == .enclosingMark
                || cat == .spaceSeparator || cat == .lineSeparator || cat == .paragraphSeparator
                || cat == .control || cat == .format {
                continue
            }
            if (0x0600...0x06FF).contains(v) && !scalar.properties.isAlphabetic {
                continue
            }
            // Neutral Arabic presentation forms, including ornate parentheses.
            if (0xFD3E...0xFD4F).contains(v) || v == 0xFDCF || (0xFDFD...0xFDFF).contains(v) {
                continue
            }
            // Strong RTL scripts (Hebrew, Arabic, Persian, Syriac, Thaana, NKo, Samaritan,
            // Mandaic, Arabic Extended, Presentation Forms A/B, and RTL SMP blocks).
            if (0x0590...0x08FF).contains(v)
                || (0xFB1D...0xFDFF).contains(v)
                || (0xFE70...0xFEFC).contains(v)
                || (0x10800...0x10FFF).contains(v)
                || (0x1E800...0x1EFFF).contains(v) {
                return true
            }
            if scalar.properties.isAlphabetic {
                return false
            }
        }
        return fallback
    }

    // Strong bidi classes for General_Category=Number, from Unicode 15.1.
    // Other numbers (including EN, AN, and ON) do not set paragraph direction.
    private static func numericWritingDirection(_ value: UInt32) -> Bool? {
        switch value {
        // Bidi_Class=L
        case 0x966...0x96F, 0x9E6...0x9EF, 0x9F4...0x9F9, 0xA66...0xA6F,
             0xAE6...0xAEF, 0xB66...0xB6F, 0xB72...0xB77, 0xBE6...0xBF2,
             0xC66...0xC6F, 0xCE6...0xCEF, 0xD58...0xD5E, 0xD66...0xD78,
             0xDE6...0xDEF, 0xE50...0xE59, 0xED0...0xED9, 0xF20...0xF33,
             0x1040...0x1049, 0x1090...0x1099, 0x1369...0x137C, 0x16EE...0x16F0,
             0x17E0...0x17E9, 0x1810...0x1819, 0x1946...0x194F, 0x19D0...0x19DA,
             0x1A80...0x1A89, 0x1A90...0x1A99, 0x1B50...0x1B59, 0x1BB0...0x1BB9,
             0x1C40...0x1C49, 0x1C50...0x1C59, 0x2160...0x2182, 0x2185...0x2188,
             0x3007, 0x3021...0x3029, 0x3038...0x303A, 0x3192...0x3195,
             0x3220...0x3229, 0x3248...0x324F, 0x3280...0x3289, 0xA620...0xA629,
             0xA6E6...0xA6EF, 0xA830...0xA835, 0xA8D0...0xA8D9, 0xA900...0xA909,
             0xA9D0...0xA9D9, 0xA9F0...0xA9F9, 0xAA50...0xAA59, 0xABF0...0xABF9,
             0x10107...0x10133, 0x10320...0x10323, 0x10341, 0x1034A,
             0x103D1...0x103D5, 0x104A0...0x104A9, 0x11066...0x1106F, 0x110F0...0x110F9,
             0x11136...0x1113F, 0x111D0...0x111D9, 0x111E1...0x111F4, 0x112F0...0x112F9,
             0x11450...0x11459, 0x114D0...0x114D9, 0x11650...0x11659, 0x116C0...0x116C9,
             0x11730...0x1173B, 0x118E0...0x118F2, 0x11950...0x11959, 0x11C50...0x11C6C,
             0x11D50...0x11D59, 0x11DA0...0x11DA9, 0x11F50...0x11F59, 0x11FC0...0x11FD4,
             0x12400...0x1246E, 0x16A60...0x16A69, 0x16AC0...0x16AC9, 0x16B50...0x16B59,
             0x16B5B...0x16B61, 0x16E80...0x16E96, 0x1D2C0...0x1D2D3, 0x1D2E0...0x1D2F3,
             0x1D360...0x1D378, 0x1E140...0x1E149, 0x1E2F0...0x1E2F9, 0x1E4F0...0x1E4F9:
            return false
        // Bidi_Class=R or AL
        case 0x7C0...0x7C9, 0x10858...0x1085F, 0x10879...0x1087F, 0x108A7...0x108AF,
             0x108FB...0x108FF, 0x10916...0x1091B, 0x109BC...0x109BD, 0x109C0...0x109CF,
             0x109D2...0x109FF, 0x10A40...0x10A48, 0x10A7D...0x10A7E, 0x10A9D...0x10A9F,
             0x10AEB...0x10AEF, 0x10B58...0x10B5F, 0x10B78...0x10B7F, 0x10BA9...0x10BAF,
             0x10CFA...0x10CFF, 0x10F1D...0x10F26, 0x10F51...0x10F54, 0x10FC5...0x10FCB,
             0x1E8C7...0x1E8CF, 0x1E950...0x1E959, 0x1EC71...0x1ECAB, 0x1ECAD...0x1ECAF,
             0x1ECB1...0x1ECB4, 0x1ED01...0x1ED2D, 0x1ED2F...0x1ED3D:
            return true
        default:
            return nil
        }
    }

    /// `marks` are the passages of the read-only review. Nil while writing.
    static func render(
        _ sheet: NarrationSheet,
        palette: ResolvedThemePalette,
        marks: [NarrationPlan.Mark]?,
        fallbackRTL: Bool = false
    ) -> Projection {
        let paragraph = NSMutableParagraphStyle()
        paragraph.minimumLineHeight = 24
        paragraph.paragraphSpacing = 10
        paragraph.baseWritingDirection = fallbackRTL ? .rightToLeft : .leftToRight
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
        // Apply per-paragraph bidi base direction on the final text (including restored/cut labels)
        // so Persian/Arabic paragraphs right-align with proper punctuation order while English
        // paragraphs stay left-aligned even under an RTL UI locale.
        let fullText = body.string as NSString
        var cursorIdx = 0
        while cursorIdx < fullText.length {
            let paraRange = fullText.paragraphRange(for: NSRange(location: cursorIdx, length: 0))
            let paraStr = fullText.substring(with: paraRange)
            let isRTL = isRTLParagraph(paraStr, fallback: fallbackRTL)
            let style = NSMutableParagraphStyle()
            style.minimumLineHeight = 24
            style.paragraphSpacing = 10
            style.baseWritingDirection = isRTL ? .rightToLeft : .leftToRight
            body.addAttribute(.paragraphStyle, value: style, range: paraRange)
            let next = NSMaxRange(paraRange)
            if next <= cursorIdx { break }
            cursorIdx = next
        }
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

import SwiftUI

/// The dotted guide represents prospective speech. Only Rust estimates levels.
/// The parent card handles clipping, horizontal scroll and selection.
struct ClipSpeechGuide: View {
    @ObservedObject var narration: NarrationModel
    let start: Double
    let end: Double
    let pixelsPerSecond: Double

    var body: some View {
        let spans = narration.sheet?.speechPreview ?? []
        Canvas { context, size in
            guard size.width > 4, size.height > 2 else { return }
            let inset = min(6, size.width * 0.1)
            context.clip(to: Path(CGRect(origin: .zero, size: size).insetBy(dx: inset, dy: 0)))
            var path = Path()
            for span in spans {
                if span.startSec >= end { break }
                guard span.endSec > start, span.levels.count >= 2 else { continue }
                let step = (span.endSec - span.startSec) / Double(span.levels.count - 1)
                for (i, level) in span.levels.enumerated() {
                    let x = (span.startSec - start + step * Double(i)) * pixelsPerSecond
                    let y = size.height - 1 - CGFloat(level) * (size.height - 2)
                    let point = CGPoint(x: x, y: y)
                    if i == 0 { path.move(to: point) } else { path.addLine(to: point) }
                }
            }
            context.stroke(path, with: .color(.white.opacity(0.9)),
                           style: StrokeStyle(lineWidth: 1.5, lineCap: .round, dash: [1, 2.5]))
        }
    }
}

/// The recorded or generated sound of one card, on its lower part.
struct ClipWaveform: View {
    @ObservedObject var narration: NarrationModel
    let clipID: String

    var body: some View {
        let levels = narration.waves.first { $0.clipId == clipID }?.levels ?? []
        Canvas { context, size in
            guard levels.count > 1, size.width > 36 else { return }
            // A floor keeps a silent card readable as sound.
            let y = levels.map { size.height * (1 - min(1, max(0.08, $0))) }
            let step = size.width / Double(y.count - 1)
            func inside(_ value: Double) -> Double { min(size.height, max(0, value)) }
            var line = Path()
            line.move(to: CGPoint(x: 0, y: y[0]))
            for i in 0..<(y.count - 1) {
                // Catmull-Rom, held inside the box like the original waveform.
                let (x, before, after) = (Double(i) * step, y[max(0, i - 1)], y[min(y.count - 1, i + 2)])
                line.addCurve(
                    to: CGPoint(x: x + step, y: y[i + 1]),
                    control1: CGPoint(x: x + step / 6, y: inside(y[i] + (y[i + 1] - before) / 6)),
                    control2: CGPoint(x: x + step * 5 / 6, y: inside(y[i + 1] - (after - y[i]) / 6)))
            }
            var area = line
            area.addLine(to: CGPoint(x: size.width, y: size.height))
            area.addLine(to: CGPoint(x: 0, y: size.height))
            area.closeSubpath()
            let ink = Color(hex: "#0b1220")
            context.fill(area, with: .color(ink.opacity(0.16)))
            context.stroke(line, with: .color(ink.opacity(0.5)), lineWidth: 1.2)
        }
    }
}

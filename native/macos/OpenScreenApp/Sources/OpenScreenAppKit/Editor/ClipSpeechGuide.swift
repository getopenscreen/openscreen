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

/// The sound of one card, on its lower part. The voice stands up, the system sound and the
/// imported tracks hang below it.
struct ClipWaveform: View {
    @ObservedObject var narration: NarrationModel
    let clipID: String

    var body: some View {
        let wave = narration.waves.first { $0.clipId == clipID }
        Canvas { context, size in
            guard let wave, size.width > 36 else { return }
            let below = wave.others.isEmpty ? 0 : size.height * 0.36
            let base = size.height - below
            let sFrac = min(1.0, max(0.0, wave.startFrac))
            let eFrac = min(1.0, max(sFrac + 1e-6, wave.endFrac))
            let drawX = size.width * CGFloat(sFrac)
            let drawWidth = max(1.0, Double(size.width) * (eFrac - sFrac))
            var shifted = context
            shifted.clip(to: Path(CGRect(origin: .zero, size: size)))
            shifted.translateBy(x: drawX, y: 0)
            // A floor keeps a silent card readable as sound.
            Self.draw(wave.levels.map { max(0.08, $0) }, in: shifted, width: drawWidth,
                 base: base, height: -base, ink: Color(hex: "#0b1220"), area: 0.16, line: 0.5)
            Self.draw(wave.others, in: shifted, width: drawWidth,
                 base: base + 1, height: below - 1, ink: .white, area: 0.38, line: 0.7)
        }
    }

    /// `height` is negative for a curve that stands up from `base`.
    static func draw(
        _ levels: [Double], in context: GraphicsContext, width: Double,
        base: Double, height: Double, ink: Color, area: Double, line: Double
    ) {
        guard levels.count > 1 else { return }
        let y = levels.map { base + height * min(1, max(0, $0)) }
        let step = width / Double(y.count - 1)
        func inside(_ value: Double) -> Double { min(max(base, base + height), max(min(base, base + height), value)) }
        var curve = Path()
        curve.move(to: CGPoint(x: 0, y: y[0]))
        for i in 0..<(y.count - 1) {
            // Catmull-Rom, held inside the box like the original waveform.
            let (x, before, after) = (Double(i) * step, y[max(0, i - 1)], y[min(y.count - 1, i + 2)])
            curve.addCurve(
                to: CGPoint(x: x + step, y: y[i + 1]),
                control1: CGPoint(x: x + step / 6, y: inside(y[i] + (y[i + 1] - before) / 6)),
                control2: CGPoint(x: x + step * 5 / 6, y: inside(y[i + 1] - (after - y[i]) / 6)))
        }
        var filled = curve
        filled.addLine(to: CGPoint(x: width, y: base))
        filled.addLine(to: CGPoint(x: 0, y: base))
        filled.closeSubpath()
        context.fill(filled, with: .color(ink.opacity(area)))
        context.stroke(curve, with: .color(ink.opacity(line)), lineWidth: 1.2)
    }
}

import AppKit
import OpenScreenCoreBridge
import SwiftUI

/// Volume mode of the timeline. Rust owns the lines and the gestures: this shell keeps the
/// lanes and the drags it receives as they are, draws them, and hands them back.
struct LevelLane {
    let raw: Any
    let rect: CGRect
    /// `voice`, `others`, or nil on an added sound.
    let curve: String?
    let muted: Bool
    let path: [CGPoint]
    let keys: [CGPoint]
    let speaker: (center: CGPoint, radius: CGFloat)?
    let floor: CGFloat
    let ceiling: CGFloat
    /// The part of the sound on screen, from 0 to 1.
    let shown: ClosedRange<Double>

    init?(_ value: Any?) {
        guard let v = value as? [String: Any], let raw = v["lane"], let r = v["rect"] as? [String: Double],
              let edges = v["edges"] as? [Double], let seen = v["seen"] as? [Double] else { return nil }
        let points = { (key: String) in
            (v[key] as? [[Double]] ?? []).map { CGPoint(x: $0[0], y: $0[1]) }
        }
        self.raw = raw
        rect = CGRect(x: r["x"] ?? 0, y: r["y"] ?? 0, width: r["width"] ?? 0, height: r["height"] ?? 0)
        curve = v["curve"] as? String
        muted = v["muted"] as? Bool ?? false
        path = points("path")
        keys = points("keys")
        speaker = (v["speaker"] as? [Double]).map { (CGPoint(x: $0[0], y: $0[1]), CGFloat($0[2])) }
        floor = v["floor"] as? Double ?? 0
        ceiling = v["ceiling"] as? Double ?? 0
        let length = max(1e-9, edges[1] - edges[0])
        let from = min(1, max(0, (seen[0] - edges[0]) / length))
        shown = from...max(from, min(1, (seen[1] - edges[0]) / length))
    }

    func onSpeaker(_ point: CGPoint) -> Bool {
        speaker.map { hypot(point.x - $0.center.x, point.y - $0.center.y) <= $0.radius + 2 } ?? false
    }
}

/// One volume of the selected clip, as the Audio tab shows it.
struct ClipVolume {
    let curve: String
    let apart: Bool
    let gainDb: Double
    let muted: Bool
}

extension AppDocumentController {
    func askLevels(_ ask: String, _ fields: [String: Any] = [:]) -> Any? {
        if currentCoreDocument == nil { syncCoreDocumentFromModel() }
        guard let doc = currentCoreDocument else { return nil }
        let request = fields.merging(["ask": ask]) { _, new in new }
        guard let raw = try? NarrationCursor().step(document: doc, request: ["levels": request]) else { return nil }
        return try? JSONSerialization.jsonObject(with: Data(raw.utf8), options: .fragmentsAllowed)
    }

    /// The Audio tab stays open on a clip, with the volumes of that clip.
    var clipSoundPanel: String? {
        guard mode == .edit, selectedFacet == .audio, case let .clip(id)? = selection else { return nil }
        return id
    }

    /// Volume mode opens the tab that shows the volumes of the selected clip.
    func toggleVolumeMode() {
        volumeMode.toggle()
        guard volumeMode else { return }
        if case .clip? = selection {} else { selection = nil }
        selectedFacet = .audio
        inspectorOpen = true
    }

    func clipVolumes(_ clipId: String) -> [ClipVolume] {
        (askLevels("volumes", ["clipId": clipId]) as? [[String: Any]] ?? []).compactMap { v in
            guard let curve = v["curve"] as? String else { return nil }
            return ClipVolume(
                curve: curve, apart: v["apart"] as? Bool ?? false,
                gainDb: v["gainDb"] as? Double ?? 0, muted: v["muted"] as? Bool ?? false
            )
        }
    }

    /// A slider sends many of these: `beginCompositionDragUndo` makes them one undo step.
    func setClipGain(_ clipId: String, curve: String, gainDb: Double) {
        guard let edit = askLevels("setVolume", ["clipId": clipId, "curve": curve, "gainDb": gainDb]) as? [String: Any],
              let data = try? JSONSerialization.data(withJSONObject: edit["sound"] ?? [:]),
              let sound = try? JSONDecoder().decode(AnyCodableValue.self, from: data),
              let index = document.timeline.clips.firstIndex(where: { $0.id == clipId }) else { return }
        document.timeline.clips[index].sound = sound
        dirty = true
        syncCoreDocumentFromModel()
        syncAudioAssetsToEngine()
        refreshAudioMix()
    }

    func toggleClipMute(_ clipId: String, volume: ClipVolume) {
        let ask: [String: Any] = ["clipId": clipId, "curve": volume.curve, "muted": !volume.muted]
        if let edit = askLevels("setVolume", ask) as? [String: Any] {
            _ = applyCoreCommand(edit)
        }
    }

    /// The two sounds of a take that has a volume for each, by the name the mix plan uses.
    func soundsApart() -> [String: URL] {
        guard document.timeline.clips.contains(where: { $0.sound != nil }) else { return [:] }
        return (askLevels("files") as? [String: String] ?? [:]).mapValues { URL(fileURLWithPath: $0) }
    }
}

/// The level lines of one clip or of one added sound, over its card.
struct LevelLines: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var narration: NarrationModel
    let id: String
    let isClip: Bool
    var title: String = ""
    let size: CGSize
    /// The part of the card on screen, from 0 to 1.
    let showing: ClosedRange<Double>

    @State private var drag: Any?
    @State private var dragged: LevelLane?
    @State private var pointer: CGPoint?
    /// Escape leaves the line as it was, until the button is up.
    @State private var cancelled = false

    private static let ink = Color(hex: "#0b1220")

    var body: some View {
        let lanes = self.lanes().map { $0.rect == dragged?.rect ? dragged ?? $0 : $0 }
        let aimed = dragged ?? lanes.first { lane in pointer.map(lane.rect.contains) ?? false }
        ZStack(alignment: .topLeading) {
            curves(lanes, aimed: aimed?.rect)
            ForEach(Array(lanes.enumerated()), id: \.offset) { _, lane in
                speaker(lane)
            }
            if let lane = aimed, let p = pointer, !lane.onSpeaker(p) {
                readout(lane, x: p.x)
            }
        }
        .frame(width: size.width, height: size.height)
        .contentShape(Rectangle())
        .osCursor(.interactive)
        .onContinuousHover { phase in
            switch phase {
            case let .active(point):
                pointer = point
            case .ended:
                if drag == nil { pointer = nil }
            }
        }
        .gesture(
            DragGesture(minimumDistance: 0, coordinateSpace: .local)
                .onChanged { value in
                    if drag == nil && !cancelled { press(at: value.startLocation, in: lanes) }
                    pointer = value.location
                    move(to: value.location)
                }
                .onEnded { _ in release() }
        )
        .onChange(of: controller.selection) { selection in
            if drag != nil && selection == nil {
                cancelled = true
                drag = nil
                dragged = nil
            }
        }
    }

    private func curves(_ lanes: [LevelLane], aimed: CGRect?) -> some View {
        let wave = self.wave
        let left: CGFloat = CGFloat(showing.lowerBound) * size.width + 30
        let name = Text(title).font(.system(size: 9, weight: .semibold)).foregroundColor(Self.ink)
        let nameBox = CGRect(x: left, y: 1, width: max(0, size.width - left - 6), height: 12)
        return Canvas { context, _ in
            for lane in lanes {
                drawWave(lane, wave, in: context)
            }
            if !title.isEmpty { context.draw(name, in: nameBox) }
            for lane in lanes {
                drawLine(lane, aimed: lane.rect == aimed, in: context)
            }
        }
    }

    @ViewBuilder
    private func speaker(_ lane: LevelLane) -> some View {
        if let speaker = lane.speaker {
            LucideIconView(
                lane.muted ? "volume-x" : "volume-2", size: speaker.radius * 1.25, strokeWidth: 2.0,
                fallback: lane.muted ? "speaker.slash.fill" : "speaker.wave.2.fill"
            )
            .foregroundStyle(lane.muted ? Color(hex: "#fca5a5") : Color(hex: "#ebf5fa"))
            .frame(width: speaker.radius * 2, height: speaker.radius * 2)
            .background(Self.ink.opacity(0.82), in: Circle())
            .position(speaker.center)
            .allowsHitTesting(false)
        }
    }

    /// The point on the line and its level.
    @ViewBuilder
    private func readout(_ lane: LevelLane, x: CGFloat) -> some View {
        if let point = pointed(lane, x: x) {
            if !lane.muted {
                Circle()
                    .fill(Color.white)
                    .overlay(Circle().stroke(Self.ink.opacity(0.7), lineWidth: 1.2))
                    .frame(width: 11, height: 11)
                    .position(point.at)
                    .allowsHitTesting(false)
            }
            // Above the lane, so that neither the pointer nor the line hides it.
            Text(point.label)
                .font(.system(size: 11, weight: .bold))
                .monospacedDigit()
                .foregroundStyle(Color.white)
                .frame(width: 62, height: 19)
                .background(Color(hex: "#212936").opacity(0.96), in: RoundedRectangle(cornerRadius: 6))
                .position(
                    x: max(lane.rect.minX + 31, min(lane.rect.maxX - 31, point.at.x)),
                    y: lane.rect.minY - 12.5
                )
                .allowsHitTesting(false)
        }
    }

    // MARK: - Gestures

    private func press(at point: CGPoint, in lanes: [LevelLane]) {
        guard let lane = lanes.first(where: { $0.rect.contains(point) }) else { return }
        if let responder = NSApp.keyWindow?.firstResponder, responder is NSText {
            NSApp.keyWindow?.makeFirstResponder(nil)
        }
        controller.selection = isClip ? .clip(id: id) : .audioTrack(id: id)
        controller.inspectorOpen = true
        hold(controller.askLevels("press", [
            "lane": lane.raw, "x": Double(point.x), "y": Double(point.y),
            "presses": NSApp.currentEvent?.clickCount ?? 1,
        ]))
    }

    private func move(to point: CGPoint) {
        guard let drag else { return }
        hold(controller.askLevels("move", ["drag": drag, "x": Double(point.x), "y": Double(point.y)]))
    }

    private func hold(_ answer: Any?) {
        guard let answer = answer as? [String: Any], let next = answer["drag"] else { return }
        drag = next
        dragged = LevelLane(answer["drawn"])
    }

    private func release() {
        if let drag, let edit = controller.askLevels("release", ["drag": drag]) as? [String: Any] {
            _ = controller.applyCoreCommand(edit)
        }
        drag = nil
        dragged = nil
        cancelled = false
    }

    // MARK: - Drawing

    private var wave: NarrationModel.ClipWave? {
        isClip ? narration.waves.first { $0.clipId == id } : nil
    }

    private func lanes() -> [LevelLane] {
        let left = showing.lowerBound * Double(size.width)
        let width = (showing.upperBound - showing.lowerBound) * Double(size.width)
        let answer = controller.askLevels("lanes", [
            "id": id,
            "rect": ["x": left, "y": 0.0, "width": width, "height": Double(size.height)],
            "others": !(wave?.others.isEmpty ?? true),
            "showing": [showing.lowerBound, showing.upperBound],
        ])
        return (answer as? [Any] ?? []).compactMap { LevelLane($0) }
    }

    private func pointed(_ lane: LevelLane, x: CGFloat) -> (at: CGPoint, label: String)? {
        guard let v = controller.askLevels("point", ["lane": lane.raw, "x": Double(x)]) as? [String: Any],
              let px = v["x"] as? Double, let py = v["y"] as? Double, let label = v["label"] as? String else { return nil }
        return (CGPoint(x: px, y: py), label)
    }

    /// Both curves of a card stand up in volume mode, so that up is louder on each.
    private func drawWave(_ lane: LevelLane, _ wave: NarrationModel.ClipWave?, in context: GraphicsContext) {
        guard let curve = lane.curve else { return }
        let others = curve == "others"
        if others {
            context.fill(Path(lane.rect), with: .color(Self.ink.opacity(0.12)))
        }
        guard let wave else { return }
        let levels = others ? wave.others : wave.levels.map { max(0.08, $0) }
        let last = Double(max(0, levels.count - 1))
        let from = Int((lane.shown.lowerBound * last).rounded(.down))
        let to = Int((lane.shown.upperBound * last).rounded(.up))
        guard from < to, to < levels.count else { return }
        var shifted = context
        shifted.translateBy(x: lane.rect.minX, y: 0)
        ClipWaveform.draw(
            Array(levels[from...to]), in: shifted, width: lane.rect.width,
            base: lane.floor, height: lane.ceiling - lane.floor,
            ink: others ? .white : Self.ink, area: others ? 0.38 : 0.16, line: others ? 0.6 : 0.4
        )
    }

    private func drawLine(_ lane: LevelLane, aimed: Bool, in context: GraphicsContext) {
        var path = Path()
        path.addLines(lane.path)
        let style = { (width: CGFloat) in StrokeStyle(lineWidth: width, lineJoin: .round) }
        context.stroke(path, with: .color(Self.ink.opacity(0.45)), style: style(3.6))
        context.stroke(path, with: .color(.white.opacity(aimed ? 1 : 0.8)), style: style(1.8))
        for key in lane.keys {
            let dot = Path(ellipseIn: CGRect(x: key.x - 3.5, y: key.y - 3.5, width: 7, height: 7))
            context.fill(dot, with: .color(.white))
            context.stroke(dot, with: .color(Self.ink.opacity(0.7)), lineWidth: 1.2)
        }
    }
}

/// The volumes of the selected clip, above those of the whole video.
struct ClipVolumePanel: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    let clipId: String
    let palette: ResolvedThemePalette

    private func name(_ volume: ClipVolume) -> String {
        if volume.curve == "others" { return i18n.string("settings.audio.otherSounds", fallback: "Other sounds") }
        return volume.apart
            ? i18n.string("settings.audio.voice", fallback: "Voice")
            : i18n.string("settings.audio.clipSound", fallback: "Clip sound")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(i18n.string("settings.audio.selectedClip", fallback: "Selected clip"))
                .font(.system(size: 12.5, weight: .semibold))
                .foregroundStyle(palette.fgEmphasis)
            ForEach(controller.clipVolumes(clipId), id: \.curve) { volume in
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(name(volume)).font(.system(size: 12.5, weight: .medium)).foregroundStyle(palette.fg2)
                        Spacer()
                        Text(abs(volume.gainDb) < 0.05 ? "0.0 dB" : String(format: "%+.1f dB", volume.gainDb))
                            .font(.system(size: 12, design: .monospaced))
                            .foregroundStyle(palette.muted)
                    }
                    V4SliderView(
                        value: Binding(
                            get: { volume.gainDb },
                            set: { controller.setClipGain(clipId, curve: volume.curve, gainDb: ($0 * 2).rounded() / 2) }
                        ),
                        range: -24.0...12.0,
                        palette: palette
                    ) { editing in
                        if editing {
                            controller.beginCompositionDragUndo()
                        } else {
                            controller.commitCompositionDragUndo()
                        }
                    }
                    HStack {
                        Text(i18n.string("settings.audioTrack.mute", fallback: "Mute"))
                            .font(.system(size: 12.5, weight: .medium)).foregroundStyle(palette.fg2)
                        Spacer()
                        Toggle("", isOn: Binding(
                            get: { volume.muted },
                            set: { _ in controller.toggleClipMute(clipId, volume: volume) }
                        ))
                        .labelsHidden()
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .tint(palette.brand)
                        .osInteractiveCursor()
                    }
                }
            }
            Rectangle().fill(palette.borderSoft).frame(height: 1)
        }
    }
}

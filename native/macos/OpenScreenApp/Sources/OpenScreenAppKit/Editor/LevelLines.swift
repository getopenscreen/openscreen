import AppKit
import OpenScreenCoreBridge
import SwiftUI

/// Selected stretch on a timeline level line (`Mute` / `Lower` / `Restore` floating bar).
public struct LevelStretchSelection: Equatable, Sendable {
    public let targetKind: String
    public let targetId: String
    public let curve: String?
    public let secs: [Double]

    public init?(raw: Any?) {
        guard let dict = raw as? [String: Any],
              let target = dict["target"] as? [String: Any],
              let kind = target["kind"] as? String,
              let secs = dict["secs"] as? [Double], secs.count == 2 else { return nil }
        if kind == "clip", let clipId = target["clipId"] as? String, let curve = target["curve"] as? String {
            self.targetKind = kind
            self.targetId = clipId
            self.curve = curve
            self.secs = secs
        } else if kind == "track", let trackId = target["trackId"] as? String {
            self.targetKind = kind
            self.targetId = trackId
            self.curve = nil
            self.secs = secs
        } else {
            return nil
        }
    }

    public var json: [String: Any] {
        let target: [String: Any]
        if targetKind == "clip" {
            target = ["kind": "clip", "clipId": targetId, "curve": curve ?? "voice"]
        } else {
            target = ["kind": "track", "trackId": targetId]
        }
        return ["target": target, "secs": secs]
    }

    public func matchesCard(id: String, isClip: Bool) -> Bool {
        targetKind == (isClip ? "clip" : "track") && targetId == id
    }

    public func matchesLane(id: String, isClip: Bool, curve: String?) -> Bool {
        matchesCard(id: id, isClip: isClip) && (!isClip || self.curve == curve)
    }
}

/// Level line geometry and drawing helpers. Rust (`openscreen_core::level_lane`) owns the lines
/// and gestures: this shell keeps the lanes and drags it receives, draws them, and hands them back.
struct LevelLane {
    static let ringRadius: CGFloat = 4.0
    static let ringHotRadius: CGFloat = 6.0
    static let trackGrip: CGFloat = 7.0
    static let trackTrimMargin: CGFloat = 8.0

    struct Hint: Equatable {
        let spot: String
        let at: CGPoint
        let label: String

        init?(_ value: Any?) {
            guard let v = value as? [String: Any],
                  let spot = v["spot"] as? String,
                  let x = v["x"] as? Double,
                  let y = v["y"] as? Double,
                  let label = v["label"] as? String else { return nil }
            self.spot = spot
            self.at = CGPoint(x: x, y: y)
            self.label = label
        }
    }

    struct StretchMetrics: Equatable {
        let rect: CGRect
        let changed: Bool
    }

    let raw: Any
    let rect: CGRect
    /// `voice`, `others`, or nil on an added sound.
    let curve: String?
    /// `voice`, `system`, `clip`, or `added`.
    let sound: String
    let muted: Bool
    let path: [CGPoint]
    let ringsIdle: [CGPoint]
    let ringsHovered: [CGPoint]
    let speaker: (center: CGPoint, radius: CGFloat)?
    let floor: CGFloat
    let ceiling: CGFloat
    let edges: [Double]
    let seen: [Double]
    /// The part of the sound on screen, from 0 to 1.
    let shown: ClosedRange<Double>

    init?(_ value: Any?) {
        guard let v = value as? [String: Any], let raw = v["lane"], let r = v["rect"] as? [String: Double],
              let edges = v["edges"] as? [Double], edges.count == 2,
              let seen = v["seen"] as? [Double], seen.count == 2 else { return nil }
        let parsePoints = { (arr: [[Double]]?) -> [CGPoint] in
            (arr ?? []).compactMap { pt in
                pt.count >= 2 ? CGPoint(x: pt[0], y: pt[1]) : nil
            }
        }
        self.raw = raw
        rect = CGRect(x: r["x"] ?? 0, y: r["y"] ?? 0, width: r["width"] ?? 0, height: r["height"] ?? 0)
        curve = v["curve"] as? String
        sound = v["sound"] as? String ?? (curve == "others" ? "system" : "clip")
        muted = v["muted"] as? Bool ?? false
        path = parsePoints(v["path"] as? [[Double]])
        if let ringGroups = v["rings"] as? [[[Double]]], ringGroups.count >= 2 {
            ringsIdle = parsePoints(ringGroups[0])
            ringsHovered = parsePoints(ringGroups[1])
        } else {
            let legacy = parsePoints(v["keys"] as? [[Double]])
            ringsIdle = legacy
            ringsHovered = legacy
        }
        if let sp = v["speaker"] as? [Double], sp.count >= 3 {
            speaker = (CGPoint(x: sp[0], y: sp[1]), CGFloat(sp[2]))
        } else {
            speaker = nil
        }
        floor = v["floor"] as? Double ?? 0
        ceiling = v["ceiling"] as? Double ?? 0
        self.edges = edges
        self.seen = seen
        let length = max(1e-9, edges[1] - edges[0])
        let from = min(1, max(0, (seen[0] - edges[0]) / length))
        shown = from...max(from, min(1, (seen[1] - edges[0]) / length))
    }

    func rings(hovered: Bool) -> [CGPoint] {
        hovered ? ringsHovered : ringsIdle
    }

    /// Top strip height of a clip card, matching `openscreen_core::level_lane::clip_grip`.
    static func clipGrip(_ cardHeight: CGFloat) -> CGFloat {
        min(18.0, max(14.0, cardHeight * 0.22)).rounded()
    }

    /// Evaluates the piecewise-linear level path at x (in card-local points).
    private func pathY(atX x: Double) -> Double {
        guard let first = path.first else { return Double(floor + ceiling) * 0.5 }
        if path.count == 1 || x <= Double(first.x) { return Double(first.y) }
        for i in 0..<(path.count - 1) {
            let a = path[i], b = path[i + 1]
            let ax = Double(a.x), bx = Double(b.x)
            if x <= bx {
                let dx = bx - ax
                if dx < 1e-9 { return Double(b.y) }
                let t = min(1.0, max(0.0, (x - ax) / dx))
                return Double(a.y) + t * (Double(b.y) - Double(a.y))
            }
        }
        return Double(path.last!.y)
    }

    /// Scales the visible portion of `peaks` (spanning `[startFrac, endFrac]` of the clip card)
    /// live with the level line, matching `LevelLane::wave` and zoom-aware peaks (`#1715`).
    func waveSpan(
        _ peaks: [Double],
        startFrac: Double = 0.0,
        endFrac: Double = 1.0
    ) -> (samples: [Double], xStart: CGFloat, width: CGFloat) {
        guard !peaks.isEmpty else { return ([], rect.minX, 0) }
        let count = Double(peaks.count)
        let from = edges[0], to = edges[1]
        let span = max(1e-9, to - from)
        let sFrac = min(1.0, max(0.0, startFrac))
        let eFrac = min(1.0, max(sFrac + 1e-6, endFrac))
        let waveFrom = from + sFrac * span
        let waveTo = from + eFrac * span
        let waveSpan = max(1e-9, waveTo - waveFrom)
        let visFrom = max(seen[0], waveFrom)
        let visTo = min(seen[1], waveTo)
        guard visTo > visFrom + 1e-9 else { return ([], rect.minX, 0) }
        func at(_ sec: Double) -> Double { min(count, max(0.0, (sec - waveFrom) / waveSpan * count)) }
        let first = Int(at(visFrom).rounded(.down))
        let last = Int(at(visTo).rounded(.up))
        guard first < last else { return ([], rect.minX, 0) }
        let seenSpan = max(1e-9, seen[1] - seen[0])
        let drawFromSec = waveFrom + (Double(first) / count) * waveSpan
        let drawToSec = waveFrom + (Double(last) / count) * waveSpan
        let xStart = rect.minX + CGFloat((drawFromSec - seen[0]) / seenSpan) * rect.width
        let xEnd = rect.minX + CGFloat((drawToSec - seen[0]) / seenSpan) * rect.width
        let drawWidth = max(0, xEnd - xStart)
        if muted {
            return (Array(repeating: 0.0, count: last - first), xStart, drawWidth)
        }
        let ySpan = max(1e-6, Double(floor - ceiling))
        let samples = (first..<last).map { i in
            let sec = waveFrom + (Double(i) + 0.5) / count * waveSpan
            let x = Double(rect.minX) + ((sec - seen[0]) / seenSpan) * Double(rect.width)
            let y = pathY(atX: x)
            let level = min(1.0, max(0.0, (Double(floor) - y) / ySpan))
            return min(1.0, peaks[i] * (0.62 * level / 0.5))
        }
        return (samples, xStart, drawWidth)
    }

    /// Scales the visible portion of `peaks` live with the level line, matching `LevelLane::wave`.
    func wave(_ peaks: [Double]) -> [Double] {
        waveSpan(peaks, startFrac: 0.0, endFrac: 1.0).samples
    }

    /// Cuts line segments around open keyframe rings so the inside of each ring stays transparent.
    static func segmentsOutsideRings(
        _ path: [CGPoint],
        rings: [(center: CGPoint, radius: CGFloat)]
    ) -> [(CGPoint, CGPoint)] {
        guard path.count >= 2 else { return [] }
        var out: [(CGPoint, CGPoint)] = []
        for i in 0..<(path.count - 1) {
            let a = path[i], b = path[i + 1]
            let dx = Double(b.x - a.x), dy = Double(b.y - a.y)
            let len2 = dx * dx + dy * dy
            if len2 < 1e-9 { continue }
            var holes: [(Double, Double)] = []
            for ring in rings {
                let cx = Double(ring.center.x), cy = Double(ring.center.y), r = Double(ring.radius)
                let mid = ((cx - Double(a.x)) * dx + (cy - Double(a.y)) * dy) / len2
                let px = Double(a.x) + mid * dx - cx
                let py = Double(a.y) + mid * dy - cy
                let away2 = px * px + py * py
                let half = sqrt(max(0.0, (r * r - away2) / len2))
                let start = mid - half
                let end = mid + half
                if half > 0.0 && end > 0.0 && start < 1.0 {
                    holes.append((start, end))
                }
            }
            holes.sort { $0.0 < $1.0 }
            func pointAt(_ t: Double) -> CGPoint {
                CGPoint(x: Double(a.x) + t * dx, y: Double(a.y) + t * dy)
            }
            var from = 0.0
            for (start, end) in holes {
                if from >= 1.0 { break }
                if start > from {
                    out.append((pointAt(from), pointAt(min(1.0, start))))
                }
                from = max(from, end)
            }
            if from < 1.0 {
                out.append((pointAt(from), pointAt(1.0)))
            }
        }
        return out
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

    /// The sounds of a take played beside its mix, by the name the mix plan uses.
    func soundsApart() -> [String: URL] {
        guard document.timeline.clips.contains(where: { $0.sound != nil })
            || composition.echoCancellation || composition.voiceEnhance
            || !document.audioTracks.isEmpty || !document.timeline.muteRanges.isEmpty else { return [:] }
        return (askLevels("files") as? [String: String] ?? [:]).mapValues { URL(fileURLWithPath: $0) }
    }

    func levelName(sound: String, trackId: String?, i18n: LocalizationManager) -> String {
        switch sound {
        case "added":
            if let trackId,
               let label = document.audioTracks.first(where: { $0.id == trackId })?.label
                   .trimmingCharacters(in: .whitespacesAndNewlines),
               !label.isEmpty {
                return label
            }
            return "Audio"
        case "voice":
            return i18n.string("settings.audio.voice", fallback: "Voice")
        case "system":
            return i18n.string("settings.audio.systemSound", fallback: "System sound")
        default:
            return i18n.string("settings.audio.clipSound", fallback: "Clip sound")
        }
    }

    func levelHelpSentence(key: String, laneName: String, i18n: LocalizationManager) -> String {
        let fallback: String
        switch key {
        case "line": fallback = "{{name}}: drag to raise or lower the level"
        case "stretch": fallback = "Drag the line inside the selection to change only that part"
        case "point": fallback = "Drag to move the point, right-click to delete it"
        case "add": fallback = "Drag to select a part to mute, click to add a point"
        case "release": fallback = "Release to mute or lower this part"
        case "side": fallback = "Drag to adjust the selection"
        case "mute": fallback = "{{name}}: click to mute"
        case "unmute": fallback = "{{name}}: click to unmute"
        case "muted": fallback = "Click the icon to unmute"
        case "cancel": fallback = "Esc to cancel"
        case "move": fallback = "Drag to move"
        default: fallback = ""
        }
        return i18n.string("timeline.volume.help.\(key)", fallback: fallback)
            .replacingOccurrences(of: "{{name}}", with: laneName)
    }
}

/// Callback target bridging native `NSMenuItem` clicks cleanly back into Swift closures.
@MainActor
private final class LevelMenuActionTarget: NSObject {
    private let actions: [@MainActor () -> Void]
    init(actions: [@MainActor () -> Void]) { self.actions = actions }

    @objc func invoke(_ sender: NSMenuItem) {
        let idx = sender.tag
        if actions.indices.contains(idx) {
            actions[idx]()
        }
    }
}

/// Declarative item specification for building native `NSMenu`s whose action target
/// stays strongly retained for the exact lifetime of the returned `NSMenu`.
struct LevelNativeMenuItem {
    let title: String
    let isEnabled: Bool
    let isDestructive: Bool
    let action: (@MainActor () -> Void)?

    init(
        title: String,
        isEnabled: Bool = true,
        isDestructive: Bool = false,
        action: (@MainActor () -> Void)? = nil
    ) {
        self.title = title
        self.isEnabled = isEnabled
        self.isDestructive = isDestructive
        self.action = action
    }

    @MainActor
    static func buildMenu(
        heading: String? = nil,
        items: [LevelNativeMenuItem]
    ) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        if let heading {
            let headingItem = NSMenuItem(title: heading, action: nil, keyEquivalent: "")
            headingItem.isEnabled = false
            headingItem.attributedTitle = NSAttributedString(
                string: heading,
                attributes: [
                    .font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
                    .foregroundColor: NSColor.secondaryLabelColor,
                ]
            )
            menu.addItem(headingItem)
            menu.addItem(.separator())
        }
        var closures: [@MainActor () -> Void] = []
        for spec in items {
            let item: NSMenuItem
            if let action = spec.action, spec.isEnabled {
                let idx = closures.count
                closures.append(action)
                item = NSMenuItem(
                    title: spec.title,
                    action: #selector(LevelMenuActionTarget.invoke(_:)),
                    keyEquivalent: ""
                )
                item.tag = idx
                item.isEnabled = true
            } else {
                item = NSMenuItem(title: spec.title, action: nil, keyEquivalent: "")
                item.isEnabled = false
            }
            if spec.isDestructive && spec.isEnabled {
                item.attributedTitle = NSAttributedString(
                    string: spec.title,
                    attributes: [.foregroundColor: NSColor.systemRed]
                )
            }
            menu.addItem(item)
        }
        if !closures.isEmpty {
            let target = LevelMenuActionTarget(actions: closures)
            for item in menu.items where item.action != nil {
                item.target = target
                // Retain target for the exact lifetime of the NSMenu (`NSMenuItem.target` is weak).
                item.representedObject = target
            }
        }
        return menu
    }
}

enum LevelContextMenuResolution {
    case volume(NSMenu)
    case fallback(NSMenu)
}

/// The level lines and scaled waveforms of one clip or added sound, over its card.
/// Waves stay clipped inside `cornerRadius`; hover lines, open rings, dB readout, and the
/// floating `Mute`/`Lower`/`Restore` stretch bar float unclipped above the card.
struct LevelLines: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var narration: NarrationModel
    @ObservedObject var i18n: LocalizationManager
    let id: String
    let isClip: Bool
    var title: String = ""
    var isVoiceover: Bool = false
    let size: CGSize
    let cornerRadius: CGFloat
    /// The part of the card on screen, from 0 to 1.
    let showing: ClosedRange<Double>
    let interactive: Bool
    let cardHovered: Bool
    var isOverlayActive: Bool = false
    var onFallbackTap: (() -> Void)? = nil
    var onFallbackDoubleTap: (() -> Void)? = nil
    var buildFallbackContextMenu: (@MainActor () -> NSMenu)? = nil

    @State private var drag: Any?
    @State private var dragged: LevelLane?
    @State private var dragHint: LevelLane.Hint?
    @State private var pointer: CGPoint?
    @State private var hoveredSpot: String?
    @State private var hoveredHint: LevelLane.Hint?
    @State private var hoveredLaneRect: CGRect?
    @State private var menuOpen: Bool = false
    @State private var cancelled: Bool = false
    @State private var fallbackPressed: Bool = false
    @State private var lastFallbackTap: Date?
    @State private var lastPublishedHelp: String?

    private static let ink = Color(hex: "#0b1220")

    private var gripHeight: CGFloat {
        isClip ? LevelLane.clipGrip(size.height) : LevelLane.trackGrip
    }

    private var trimInset: CGFloat {
        (!isClip && size.width > 4.0 * LevelLane.trackTrimMargin) ? LevelLane.trackTrimMargin : 0.0
    }

    /// The points at both ends of an added sound, which its trimmed edges leave reachable.
    static func endPoints(
        in lanes: [LevelLane],
        cardWidth: CGFloat,
        gripHeight: CGFloat,
        trimInset: CGFloat
    ) -> [CGPoint] {
        guard trimInset > 0 else { return [] }
        return lanes.filter { !$0.muted }.flatMap { lane in
            lane.ringsHovered
                .filter { $0.x < trimInset || $0.x > cardWidth - trimInset }
                .map { CGPoint(x: $0.x, y: $0.y - gripHeight) }
        }
    }

    private func endPoints(_ lanes: [LevelLane]) -> [CGPoint] {
        Self.endPoints(in: lanes, cardWidth: size.width, gripHeight: gripHeight, trimInset: trimInset)
    }

    private var activeStretchForCard: LevelStretchSelection? {
        guard interactive, let stretch = controller.levelStretch,
              stretch.matchesCard(id: id, isClip: isClip) else { return nil }
        return stretch
    }

    private var levelsShown: Bool {
        guard interactive else { return false }
        return drag != nil || menuOpen || cardHovered || pointer != nil || activeStretchForCard != nil
    }

    private var activeCursor: OSCursorKind {
        guard interactive else { return .interactive }
        if drag != nil {
            switch hoveredSpot {
            case "line", "end": return .rowResize
            case "key": return .grabActive
            case "side": return .columnResize
            case "add": return .crosshair
            default: return .interactive
            }
        }
        switch hoveredSpot {
        case "speaker": return .interactive
        case "line", "end": return .rowResize
        case "key": return .grabIdle
        case "side": return .columnResize
        case "add": return .crosshair
        default: return .interactive
        }
    }

    var body: some View {
        let lanes = self.lanes().map { lane in
            (dragged != nil && lane.rect == dragged?.rect) ? (dragged ?? lane) : lane
        }
        let shown = levelsShown
        let activeStretch = activeStretchForCard
        let stretchInfo: (lane: LevelLane, stretch: LevelStretchSelection, metrics: LevelLane.StretchMetrics)? = {
            guard let stretch = activeStretch else { return nil }
            for lane in lanes where stretch.matchesLane(id: id, isClip: isClip, curve: lane.curve) {
                if let metrics = stretchMetrics(lane, stretch: stretch) {
                    return (lane, stretch, metrics)
                }
            }
            return nil
        }()

        ZStack(alignment: .topLeading) {
            // 1. Clipped inside the card: waveforms (+ added audio title/music icon)
            wavesCanvas(lanes, shown: shown)
                .frame(width: size.width, height: size.height)
                .clipShape(RoundedRectangle(cornerRadius: cornerRadius))
                .allowsHitTesting(false)

            // 2. Interactive level-line surface strictly below the top strip (and inside audio trim handles)
            if interactive {
                let hitW = max(1, size.width)
                let hitH = max(1, size.height - gripHeight)
                Color.clear
                    .frame(width: hitW, height: hitH)
                    .background(
                        LevelContextClickAnchor(
                            snapshot: LevelContextSnapshot(
                                controller: controller,
                                narration: narration,
                                i18n: i18n,
                                id: id,
                                isClip: isClip,
                                size: size,
                                showing: showing,
                                interactive: interactive,
                                isOverlayActive: isOverlayActive,
                                isDragging: drag != nil || controller.isLevelDragging || controller.isScrubbing,
                                gripHeight: gripHeight,
                                trimInset: trimInset,
                                buildFallbackContextMenu: buildFallbackContextMenu,
                                onMenuOpenChanged: { open in
                                    menuOpen = open
                                },
                                publishHelp: { sentence in
                                    publishHelp(sentence)
                                }
                            )
                        )
                    )
                    .contentShape(LevelHitArea(inset: trimInset, points: endPoints(lanes)))
                    .osCursor(activeCursor)
                    .onContinuousHover { phase in
                        switch phase {
                        case let .active(localPt):
                            let cardPt = CGPoint(x: localPt.x, y: localPt.y + gripHeight)
                            pointer = cardPt
                            updateHover(at: cardPt, in: lanes)
                        case .ended:
                            if drag == nil {
                                clearHover()
                            }
                        }
                    }
                    .gesture(
                        DragGesture(minimumDistance: 0, coordinateSpace: .local)
                            .onChanged { value in
                                let startPt = CGPoint(x: value.startLocation.x, y: value.startLocation.y + gripHeight)
                                let curPt = CGPoint(x: value.location.x, y: value.location.y + gripHeight)
                                if drag == nil && !cancelled && !fallbackPressed {
                                    press(at: startPt, in: lanes)
                                }
                                pointer = curPt
                                if drag != nil {
                                    move(to: curPt)
                                }
                            }
                            .onEnded { value in
                                let moved = hypot(value.translation.width, value.translation.height)
                                release(wasShortFallbackTap: fallbackPressed && moved < 4.0)
                            }
                    )
                    .offset(y: gripHeight)
            }

            // 3. Unclipped overlays: stretch highlight, open-ring lines, icons, dB badge, floating stretch bar
            if interactive {
                linesOverlayCanvas(lanes, shown: shown, stretch: stretchInfo)
                    .frame(width: size.width, height: size.height)
                    .allowsHitTesting(false)

                ForEach(Array(lanes.enumerated()), id: \.offset) { _, lane in
                    if shown || lane.muted {
                        laneIcon(lane)
                    }
                }

                // While a part is selected, its bar is there instead.
                if drag != nil || controller.levelStretch == nil, let activeHint = currentHint(in: lanes) {
                    readoutBadge(activeHint.hint, lane: activeHint.lane)
                }

                if drag == nil && !menuOpen, let info = stretchInfo {
                    stretchActionBar(lane: info.lane, stretch: info.stretch, metrics: info.metrics)
                }
            }
        }
        .frame(width: size.width, height: size.height, alignment: .topLeading)
        .onChange(of: controller.levelCancelNonce) { _ in
            if drag != nil {
                cancelled = true
                drag = nil
                dragged = nil
                dragHint = nil
                controller.isLevelDragging = false
                publishHelp(nil)
            }
        }
        .onDisappear {
            if drag != nil {
                controller.isLevelDragging = false
            }
            if let last = lastPublishedHelp, controller.levelHelp == last {
                controller.levelHelp = nil
            }
        }
    }

    // MARK: - Drawing

    private func wavesCanvas(_ lanes: [LevelLane], shown: Bool) -> some View {
        let wave = self.wave
        let firstLane = lanes.first
        return Canvas { context, _ in
            for lane in lanes {
                drawClipWave(lane, wave, in: context)
            }
            if !isClip, !title.isEmpty, size.width >= 34.0, let lane = firstLane {
                let top = lane.rect.minY
                let left: CGFloat = 28.0
                let box = CGRect(x: left, y: top, width: max(0, size.width - left - 8.0), height: 15.0)
                let text = Text(title)
                    .font(.system(size: 11.0, weight: .semibold))
                    .foregroundColor(Self.ink)
                context.draw(text, in: box)
            }
        }
        .overlay(alignment: .topLeading) {
            if !isClip, size.width >= 34.0, let lane = firstLane, !lane.muted && !shown {
                LucideIconView(
                    isVoiceover ? "mic" : "music",
                    size: 12.0,
                    strokeWidth: 2.0,
                    fallback: isVoiceover ? "mic.fill" : "music.note"
                )
                .foregroundStyle(Self.ink)
                .position(x: 15.0, y: (lane.rect.minY + size.height) * 0.5)
                .allowsHitTesting(false)
            }
        }
    }

    private func drawClipWave(_ lane: LevelLane, _ wave: NarrationModel.ClipWave?, in context: GraphicsContext) {
        let isSystem = lane.sound == "system"
        if isSystem {
            let band = CGRect(x: 0, y: lane.rect.minY, width: size.width, height: lane.rect.height)
            context.fill(Path(band), with: .color(Self.ink.opacity(0.12)))
        }
        guard let wave else { return }
        let peaks = isSystem ? wave.others : wave.levels
        let span = lane.waveSpan(peaks, startFrac: wave.startFrac, endFrac: wave.endFrac)
        guard span.samples.count > 1, span.width > 0.5 else { return }
        var shifted = context
        shifted.clip(to: Path(CGRect(x: lane.rect.minX, y: 0, width: lane.rect.width, height: size.height)))
        shifted.translateBy(x: span.xStart, y: 0)
        ClipWaveform.draw(
            span.samples,
            in: shifted,
            width: Double(span.width),
            base: Double(lane.floor),
            height: Double(lane.ceiling - lane.floor),
            ink: isSystem ? .white : Self.ink,
            area: isSystem ? 0.38 : (isClip ? 0.16 : 0.28),
            line: isSystem ? 0.60 : (isClip ? 0.40 : 0.62)
        )
    }

    private func linesOverlayCanvas(
        _ lanes: [LevelLane],
        shown: Bool,
        stretch: (lane: LevelLane, stretch: LevelStretchSelection, metrics: LevelLane.StretchMetrics)?
    ) -> some View {
        let activeHint = currentHint(in: lanes)
        return Canvas { context, _ in
            if let info = stretch {
                let r = info.metrics.rect
                context.fill(Path(r), with: .color(Color(hex: "#6c55ff").opacity(0.38)))
                let sideColor = Color.white.opacity(0.60)
                context.fill(Path(CGRect(x: r.minX - 0.75, y: r.minY, width: 1.5, height: r.height)), with: .color(sideColor))
                context.fill(Path(CGRect(x: r.maxX - 0.75, y: r.minY, width: 1.5, height: r.height)), with: .color(sideColor))
            }
            guard shown else { return }
            for lane in lanes {
                let hintForLane = (activeHint?.lane.rect == lane.rect) ? activeHint?.hint : nil
                let isLaneHovered = (drag != nil && dragged?.rect == lane.rect)
                    || (pointer.map { lane.rect.contains($0) } ?? false)
                    || hintForLane != nil
                drawOpenRingLine(lane, hovered: isLaneHovered, hint: hintForLane, in: context)
            }
        }
    }

    private func drawOpenRingLine(
        _ lane: LevelLane,
        hovered: Bool,
        hint: LevelLane.Hint?,
        in context: GraphicsContext
    ) {
        let rings: [(center: CGPoint, radius: CGFloat)] = lane.rings(hovered: hovered).map { pt in
            let isHot = hint.map { h in
                h.spot != "line" && hypot(h.at.x - pt.x, h.at.y - pt.y) < 4.0
            } ?? false
            return (pt, isHot ? LevelLane.ringHotRadius : LevelLane.ringRadius)
        }
        let lineAlpha: Double = hint != nil ? 0.85 : 0.60
        let lineWidth: CGFloat = hint != nil ? 1.9 : 1.5
        let style = StrokeStyle(lineWidth: lineWidth, lineCap: .round, lineJoin: .round)
        var segmentsPath = Path()
        for (from, to) in LevelLane.segmentsOutsideRings(lane.path, rings: rings) {
            segmentsPath.move(to: from)
            segmentsPath.addLine(to: to)
        }
        context.stroke(segmentsPath, with: .color(.white.opacity(lineAlpha)), style: style)

        for ring in rings {
            let isHot = ring.radius == LevelLane.ringHotRadius
            let box = CGRect(
                x: ring.center.x - ring.radius,
                y: ring.center.y - ring.radius,
                width: ring.radius * 2.0,
                height: ring.radius * 2.0
            )
            let circle = Path(ellipseIn: box)
            if isHot {
                context.fill(circle, with: .color(.white.opacity(0.22)))
            }
            context.stroke(circle, with: .color(.white.opacity(isHot ? 0.95 : 0.72)), lineWidth: 1.5)
        }
    }

    @ViewBuilder
    private func laneIcon(_ lane: LevelLane) -> some View {
        if let speaker = lane.speaker {
            let isVoice = lane.sound == "voice"
            let iconName = isVoice
                ? (lane.muted ? "mic-off" : "mic")
                : (lane.muted ? "volume-x" : "volume-2")
            let fallback = isVoice
                ? (lane.muted ? "mic.slash.fill" : "mic.fill")
                : (lane.muted ? "speaker.slash.fill" : "speaker.wave.2.fill")
            LucideIconView(iconName, size: speaker.radius * 1.28, strokeWidth: 2.0, fallback: fallback)
                .foregroundStyle(lane.muted ? Color(hex: "#fca5a5") : Color(hex: "#ebf5fa"))
                .frame(width: speaker.radius * 2, height: speaker.radius * 2)
                .background(Self.ink.opacity(0.84), in: Circle())
                .position(speaker.center)
                .allowsHitTesting(false)
        }
    }

    private func currentHint(in lanes: [LevelLane]) -> (lane: LevelLane, hint: LevelLane.Hint)? {
        if let dragHint, let dragged {
            return (dragged, dragHint)
        }
        if drag == nil && !menuOpen, let hoveredHint, let rect = hoveredLaneRect,
           let lane = lanes.first(where: { $0.rect == rect }) {
            return (lane, hoveredHint)
        }
        return nil
    }

    private func readoutBadge(_ hint: LevelLane.Hint, lane: LevelLane) -> some View {
        let badgeW: CGFloat = max(48, CGFloat(hint.label.count) * 7.5 + 14.0)
        let centerX = max(lane.rect.minX + badgeW * 0.5, min(lane.rect.maxX - badgeW * 0.5, hint.at.x))
        return Text(hint.label)
            .font(.system(size: 12, weight: .semibold))
            .monospacedDigit()
            .foregroundStyle(Color.white)
            .padding(.horizontal, 7)
            .frame(minWidth: badgeW, minHeight: 20, maxHeight: 20)
            .background(Color(hex: "#212936"), in: RoundedRectangle(cornerRadius: 6))
            .position(x: centerX, y: lane.rect.minY - 12.0)
            .allowsHitTesting(false)
    }

    private func stretchActionBar(
        lane: LevelLane,
        stretch: LevelStretchSelection,
        metrics: LevelLane.StretchMetrics
    ) -> some View {
        let muteLabel = i18n.string("timeline.volume.mute", fallback: "Mute")
        let lowerLabel = i18n.string("timeline.volume.lower", fallback: "Lower")
        let restoreLabel = i18n.string("timeline.volume.restore", fallback: "Restore")
        let visibleLeft = CGFloat(showing.lowerBound) * size.width
        let visibleRight = CGFloat(showing.upperBound) * size.width
        let estHalfW: CGFloat = 112.0
        let rawMid = metrics.rect.midX
        let centerX = min(max(rawMid, visibleLeft + estHalfW + 4.0), max(visibleLeft + estHalfW + 4.0, visibleRight - estHalfW - 4.0))

        return HStack(spacing: 2) {
            stretchBarButton(icon: "volume-x", fallback: "speaker.slash.fill", label: muteLabel, enabled: true) {
                applyStretchEdit(lane: lane, edit: ["edit": "muteStretch", "secs": stretch.secs], keepStretch: false)
            }
            stretchBarButton(icon: nil, fallback: nil, label: lowerLabel, enabled: true) {
                applyStretchEdit(lane: lane, edit: ["edit": "lowerStretch", "secs": stretch.secs], keepStretch: true)
            }
            stretchBarButton(icon: nil, fallback: nil, label: restoreLabel, enabled: metrics.changed) {
                applyStretchEdit(lane: lane, edit: ["edit": "restoreStretch", "secs": stretch.secs], keepStretch: false)
            }
        }
        .padding(3)
        .background(Color(hex: "#212936"), in: RoundedRectangle(cornerRadius: 9))
        .overlay(
            RoundedRectangle(cornerRadius: 9)
                .stroke(Color.white.opacity(0.14), lineWidth: 1)
        )
        .shadow(color: .black.opacity(0.32), radius: 8, y: 3)
        .fixedSize()
        .onHover { controller.pointerOnLevels = $0 }
        .position(x: centerX, y: lane.rect.minY - 23.0)
    }

    private func stretchBarButton(
        icon: String?,
        fallback: String?,
        label: String,
        enabled: Bool,
        action: @escaping () -> Void
    ) -> some View {
        StretchBarButtonView(icon: icon, fallback: fallback, label: label, enabled: enabled, action: action)
    }

    private func applyStretchEdit(lane: LevelLane, edit: [String: Any], keepStretch: Bool) {
        guard let cmd = controller.askLevels("edit", ["lane": lane.raw, "edit": edit]) as? [String: Any] else { return }
        if !keepStretch {
            controller.levelStretch = nil
        }
        _ = controller.applyCoreCommand(cmd)
    }

    // MARK: - Gestures & Hover

    private func updateHover(at point: CGPoint, in lanes: [LevelLane]) {
        guard drag == nil && !menuOpen else { return }
        guard let lane = lanes.first(where: { $0.rect.contains(point) }) else {
            hoveredSpot = nil
            hoveredHint = nil
            hoveredLaneRect = nil
            controller.pointerOnLevels = false
            publishHelp(nil)
            return
        }
        controller.pointerOnLevels = true
        let stretch = controller.levelStretch
        var spotArgs: [String: Any] = ["lane": lane.raw, "x": Double(point.x), "y": Double(point.y)]
        var helpArgs: [String: Any] = ["lane": lane.raw, "x": Double(point.x), "y": Double(point.y)]
        if let stretch {
            spotArgs["stretch"] = stretch.json
            helpArgs["stretch"] = stretch.json
        }
        hoveredSpot = controller.askLevels("spot", spotArgs) as? String
        hoveredHint = LevelLane.Hint(controller.askLevels("hint", ["lane": lane.raw, "x": Double(point.x), "y": Double(point.y)]))
        hoveredLaneRect = lane.rect

        if let helpKey = controller.askLevels("help", helpArgs) as? String {
            let name = controller.levelName(sound: lane.sound, trackId: isClip ? nil : id, i18n: i18n)
            publishHelp(controller.levelHelpSentence(key: helpKey, laneName: name, i18n: i18n))
        } else {
            publishHelp(nil)
        }
    }

    private func clearHover() {
        pointer = nil
        hoveredSpot = nil
        hoveredHint = nil
        hoveredLaneRect = nil
        controller.pointerOnLevels = false
        publishHelp(nil)
    }

    private func publishHelp(_ sentence: String?) {
        if let sentence {
            lastPublishedHelp = sentence
            if controller.levelHelp != sentence {
                controller.levelHelp = sentence
            }
        } else if let last = lastPublishedHelp {
            lastPublishedHelp = nil
            if controller.levelHelp == last {
                controller.levelHelp = nil
            }
        }
    }

    private func press(at point: CGPoint, in lanes: [LevelLane]) {
        // Option-drag slips audio inside an added track; don't intercept it as a level edit.
        if !isClip && NSEvent.modifierFlags.contains(.option) {
            fallbackPressed = true
            return
        }
        guard let lane = lanes.first(where: { $0.rect.contains(point) }) else {
            fallbackPressed = true
            return
        }
        var args: [String: Any] = ["lane": lane.raw, "x": Double(point.x), "y": Double(point.y)]
        if let stretch = controller.levelStretch {
            args["stretch"] = stretch.json
        }
        guard let answer = controller.askLevels("press", args) as? [String: Any],
              answer["drag"] != nil else {
            // Muted curve outside its speaker icon: let the clip handle click/selection.
            controller.levelStretch = nil
            fallbackPressed = true
            return
        }
        if let responder = NSApp.keyWindow?.firstResponder, responder is NSText {
            NSApp.keyWindow?.makeFirstResponder(nil)
        }
        if isClip {
            controller.selection = .clip(id: id)
            controller.selectedFacet = .audio
            controller.inspectorOpen = true
        } else {
            controller.selection = .audioTrack(id: id)
            controller.inspectorOpen = true
        }
        controller.isLevelDragging = true
        hold(answer)
    }

    private func move(to point: CGPoint) {
        guard let drag else { return }
        hold(controller.askLevels("move", ["drag": drag, "x": Double(point.x), "y": Double(point.y)]))
    }

    private func hold(_ answer: Any?) {
        guard let answer = answer as? [String: Any], let next = answer["drag"] else { return }
        drag = next
        dragged = LevelLane(answer["drawn"])
        dragHint = LevelLane.Hint(answer["hint"])
        controller.levelStretch = LevelStretchSelection(raw: answer["stretch"])
        if let helpKey = answer["help"] as? String {
            let name = dragged.map { controller.levelName(sound: $0.sound, trackId: isClip ? nil : id, i18n: i18n) } ?? ""
            publishHelp(controller.levelHelpSentence(key: helpKey, laneName: name, i18n: i18n))
        }
    }

    private func release(wasShortFallbackTap: Bool) {
        if let drag {
            if let edit = controller.askLevels("release", ["drag": drag]) as? [String: Any] {
                _ = controller.applyCoreCommand(edit)
            }
        } else if wasShortFallbackTap {
            let now = Date()
            if let prev = lastFallbackTap, now.timeIntervalSince(prev) < 0.35 {
                lastFallbackTap = nil
                onFallbackDoubleTap?()
            } else {
                lastFallbackTap = now
                onFallbackTap?()
            }
        }
        drag = nil
        dragged = nil
        dragHint = nil
        cancelled = false
        fallbackPressed = false
        controller.isLevelDragging = false
        if let pt = pointer {
            updateHover(at: pt, in: lanes())
        } else {
            publishHelp(nil)
        }
    }

    // MARK: - Right-click / Ctrl+click Curve Context Menu

    static func isContextClickEvent(
        type: NSEvent.EventType,
        modifierFlags: NSEvent.ModifierFlags
    ) -> Bool {
        switch type {
        case .rightMouseDown:
            return true
        case .leftMouseDown:
            return modifierFlags.intersection([.control, .option, .command]) == .control
        default:
            return false
        }
    }

    @MainActor
    static func queryLanes(
        controller: AppDocumentController,
        narration: NarrationModel,
        id: String,
        size: CGSize,
        showing: ClosedRange<Double>
    ) -> [LevelLane] {
        guard size.width > 0, size.height > 0, showing.upperBound - showing.lowerBound > 1e-6 else {
            return []
        }
        let left = showing.lowerBound * Double(size.width)
        let width = (showing.upperBound - showing.lowerBound) * Double(size.width)
        let hasOthers = !(narration.waves.first { $0.clipId == id }?.others.isEmpty ?? true)
        let answer = controller.askLevels("lanes", [
            "id": id,
            "rect": ["x": left, "y": 0.0, "width": width, "height": Double(size.height)],
            "others": hasOthers,
            "showing": [showing.lowerBound, showing.upperBound],
        ])
        return (answer as? [Any] ?? []).compactMap { LevelLane($0) }
    }

    @MainActor
    static func buildContextMenu(
        forPoint cardPt: CGPoint,
        inLanes lanes: [LevelLane],
        controller: AppDocumentController,
        i18n: LocalizationManager,
        id: String,
        isClip: Bool,
        fallbackMenuBuilder: (@MainActor () -> NSMenu)? = nil
    ) -> LevelContextMenuResolution? {
        guard let lane = lanes.first(where: { $0.rect.width > 0.5 && $0.rect.contains(cardPt) }) else {
            return nil
        }
        let entries = controller.askLevels(
            "menu",
            ["lane": lane.raw, "x": Double(cardPt.x), "y": Double(cardPt.y)]
        ) as? [[String: Any]] ?? []
        if entries.isEmpty {
            if let fallback = fallbackMenuBuilder?() {
                return .fallback(fallback)
            }
            return nil
        }

        let laneTitleName = controller.levelName(sound: lane.sound, trackId: isClip ? nil : id, i18n: i18n)
        let headingText = i18n.string("timeline.volume.title", fallback: "Volume, {{name}}")
            .replacingOccurrences(of: "{{name}}", with: laneTitleName)

        var menuItems: [LevelNativeMenuItem] = []
        for entry in entries {
            guard let kind = entry["edit"] as? String else { continue }
            let label: String
            switch kind {
            case "selectStretch":
                label = i18n.string("timeline.volume.selectStretch", fallback: "Select a part to mute")
            case "addPoint":
                label = i18n.string("timeline.volume.addPoint", fallback: "Add a volume point here")
            case "deletePoint", "removePoint":
                label = i18n.string("timeline.volume.deletePoint", fallback: "Delete this volume point")
            case "clearPoints", "removeAllPoints":
                label = i18n.string("timeline.volume.clearPoints", fallback: "Delete all volume points")
            default:
                continue
            }
            menuItems.append(LevelNativeMenuItem(title: label) {
                if kind == "selectStretch", let secs = entry["secs"] as? [Double], secs.count == 2 {
                    let target: [String: Any] = isClip
                        ? ["kind": "clip", "clipId": id, "curve": lane.curve ?? "voice"]
                        : ["kind": "track", "trackId": id]
                    controller.levelStretch = LevelStretchSelection(raw: ["target": target, "secs": secs])
                } else if let cmd = controller.askLevels("edit", ["lane": lane.raw, "edit": entry]) as? [String: Any] {
                    _ = controller.applyCoreCommand(cmd)
                }
            })
        }

        guard !menuItems.isEmpty else {
            if let fallback = fallbackMenuBuilder?() {
                return .fallback(fallback)
            }
            return nil
        }

        let menu = LevelNativeMenuItem.buildMenu(heading: headingText, items: menuItems)
        return .volume(menu)
    }

    // MARK: - Rust Queries

    private var wave: NarrationModel.ClipWave? {
        narration.waves.first { $0.clipId == id }
    }

    private func lanes() -> [LevelLane] {
        Self.queryLanes(
            controller: controller,
            narration: narration,
            id: id,
            size: size,
            showing: showing
        )
    }

    private func stretchMetrics(_ lane: LevelLane, stretch: LevelStretchSelection) -> LevelLane.StretchMetrics? {
        guard let v = controller.askLevels("stretch", ["lane": lane.raw, "stretch": stretch.json]) as? [String: Any],
              let r = v["rect"] as? [String: Double] else { return nil }
        let rect = CGRect(x: r["x"] ?? 0, y: r["y"] ?? 0, width: r["width"] ?? 0, height: r["height"] ?? 0)
        return LevelLane.StretchMetrics(rect: rect, changed: v["changed"] as? Bool ?? false)
    }
}

/// Live state snapshot passed into `LevelContextClickAnchor.Coordinator` on every SwiftUI update
/// so right-clicks and Control+clicks always hit-test against fresh card geometry without
/// capturing stale SwiftUI view structs or relying on prior hover state.
struct LevelContextSnapshot {
    let controller: AppDocumentController
    let narration: NarrationModel
    let i18n: LocalizationManager
    let id: String
    let isClip: Bool
    let size: CGSize
    let showing: ClosedRange<Double>
    let interactive: Bool
    let isOverlayActive: Bool
    let isDragging: Bool
    let gripHeight: CGFloat
    let trimInset: CGFloat
    let buildFallbackContextMenu: (@MainActor () -> NSMenu)?
    let onMenuOpenChanged: @MainActor (Bool) -> Void
    let publishHelp: @MainActor (String?) -> Void
}

/// Non-hit-testing AppKit anchor placed on the exact interactive volume surface (`y >= gripHeight`).
/// Installs one local `NSEvent` monitor for right-click & Control+click that converts
/// `event.locationInWindow` directly into the anchor view's live bounds.
struct LevelContextClickAnchor: NSViewRepresentable {
    let snapshot: LevelContextSnapshot

    func makeCoordinator() -> Coordinator {
        Coordinator(snapshot: snapshot)
    }

    func makeNSView(context: Context) -> AnchorNSView {
        let view = AnchorNSView()
        let coordinator = context.coordinator
        coordinator.snapshot = snapshot
        view.onWindowChanged = { [weak coordinator, weak view] window in
            guard let coordinator else { return }
            if window != nil, let view {
                coordinator.attach(to: view)
            } else {
                coordinator.removeMonitor()
            }
        }
        coordinator.attach(to: view)
        return view
    }

    func updateNSView(_ nsView: AnchorNSView, context: Context) {
        let coordinator = context.coordinator
        coordinator.snapshot = snapshot
        coordinator.attach(to: nsView)
    }

    static func dismantleNSView(_ nsView: AnchorNSView, coordinator: Coordinator) {
        nsView.onWindowChanged = nil
        coordinator.detach()
    }

    @MainActor
    final class AnchorNSView: NSView {
        var onWindowChanged: ((NSWindow?) -> Void)?

        override func hitTest(_ point: NSPoint) -> NSView? {
            nil
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            onWindowChanged?(window)
        }

        override func viewWillMove(toWindow newWindow: NSWindow?) {
            super.viewWillMove(toWindow: newWindow)
            if newWindow == nil {
                onWindowChanged?(nil)
            }
        }
    }

    @MainActor
    final class Coordinator {
        var snapshot: LevelContextSnapshot
        weak var anchorView: AnchorNSView?
        private var monitor: Any?
        private var isPresentingMenu: Bool = false

        init(snapshot: LevelContextSnapshot) {
            self.snapshot = snapshot
        }

        deinit {
            if let monitor {
                NSEvent.removeMonitor(monitor)
            }
        }

        func attach(to view: AnchorNSView) {
            anchorView = view
            if view.window != nil && snapshot.interactive {
                installMonitorIfNeeded()
            } else {
                removeMonitor()
            }
        }

        func detach() {
            removeMonitor()
            anchorView = nil
        }

        func removeMonitor() {
            if let monitor {
                NSEvent.removeMonitor(monitor)
                self.monitor = nil
            }
        }

        private func installMonitorIfNeeded() {
            guard monitor == nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: [.rightMouseDown, .leftMouseDown]) { [weak self] event in
                MainActor.assumeIsolated {
                    guard let self else { return event }
                    return self.handleEvent(event)
                }
            }
        }

        func resolveContextMenu(
            windowPoint: NSPoint,
            eventWindow: NSWindow?,
            eventType: NSEvent.EventType,
            modifierFlags: NSEvent.ModifierFlags
        ) -> (resolution: LevelContextMenuResolution, popUpView: NSView)? {
            guard LevelLines.isContextClickEvent(type: eventType, modifierFlags: modifierFlags) else {
                return nil
            }
            guard !isPresentingMenu,
                  snapshot.interactive,
                  !snapshot.isOverlayActive,
                  !snapshot.isDragging,
                  !snapshot.controller.isLevelDragging,
                  !snapshot.controller.isScrubbing,
                  snapshot.showing.upperBound - snapshot.showing.lowerBound > 1e-6,
                  let anchorView,
                  let window = anchorView.window,
                  eventWindow === window,
                  window.attachedSheet == nil,
                  !EditorKeyboardRouter.hasVisibleAppKitPopover(for: window),
                  !anchorView.isHiddenOrHasHiddenAncestor else {
                return nil
            }

            let raw = anchorView.convert(windowPoint, from: nil)
            guard anchorView.bounds.contains(raw) else {
                return nil
            }
            if anchorView.enclosingScrollView != nil, !anchorView.visibleRect.contains(raw) {
                return nil
            }

            let localY = anchorView.isFlipped ? raw.y : (anchorView.bounds.height - raw.y)
            let localPt = CGPoint(x: raw.x, y: localY)

            let currentLanes = LevelLines.queryLanes(
                controller: snapshot.controller,
                narration: snapshot.narration,
                id: snapshot.id,
                size: snapshot.size,
                showing: snapshot.showing
            )

            // For audio tracks, preserve left/right trim handles outside end-point rings.
            if snapshot.trimInset > 0 {
                let endPts = LevelLines.endPoints(
                    in: currentLanes,
                    cardWidth: snapshot.size.width,
                    gripHeight: snapshot.gripHeight,
                    trimInset: snapshot.trimInset
                )
                let hitPath = LevelHitArea(inset: snapshot.trimInset, points: endPts)
                    .path(in: CGRect(origin: .zero, size: anchorView.bounds.size))
                guard hitPath.contains(localPt) else {
                    return nil
                }
            }

            let cardPt = CGPoint(x: localPt.x, y: localPt.y + snapshot.gripHeight)
            guard let resolution = LevelLines.buildContextMenu(
                forPoint: cardPt,
                inLanes: currentLanes,
                controller: snapshot.controller,
                i18n: snapshot.i18n,
                id: snapshot.id,
                isClip: snapshot.isClip,
                fallbackMenuBuilder: snapshot.buildFallbackContextMenu
            ) else {
                return nil
            }

            let popUpView = window.contentView ?? anchorView
            return (resolution, popUpView)
        }

        private func handleEvent(_ event: NSEvent) -> NSEvent? {
            guard let resolved = resolveContextMenu(
                windowPoint: event.locationInWindow,
                eventWindow: event.window,
                eventType: event.type,
                modifierFlags: event.modifierFlags
            ) else {
                return event
            }

            switch resolved.resolution {
            case let .volume(menu):
                snapshot.controller.levelStretch = nil
                snapshot.controller.selection = snapshot.isClip
                    ? .clip(id: snapshot.id)
                    : .audioTrack(id: snapshot.id)
                snapshot.onMenuOpenChanged(true)
                snapshot.publishHelp(nil)
                isPresentingMenu = true
                defer {
                    isPresentingMenu = false
                    snapshot.onMenuOpenChanged(false)
                }
                NSMenu.popUpContextMenu(menu, with: event, for: resolved.popUpView)
                return nil

            case let .fallback(menu):
                snapshot.controller.levelStretch = nil
                isPresentingMenu = true
                defer { isPresentingMenu = false }
                NSMenu.popUpContextMenu(menu, with: event, for: resolved.popUpView)
                return nil
            }
        }
    }
}

/// Where the lines of an added sound take the pointer: not on its edges, which trim it, except
/// on the points there.
struct LevelHitArea: Shape {
    let inset: CGFloat
    let points: [CGPoint]

    func path(in rect: CGRect) -> Path {
        var path = Path(rect.insetBy(dx: min(inset, rect.width / 2), dy: 0))
        for point in points {
            path.addEllipse(in: CGRect(x: point.x - 4, y: point.y - 4, width: 8, height: 8))
        }
        return path
    }
}

private struct StretchBarButtonView: View {
    let icon: String?
    let fallback: String?
    let label: String
    let enabled: Bool
    let action: () -> Void

    @State private var hovered: Bool = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                if let icon, let fallback {
                    LucideIconView(icon, size: 13.5, strokeWidth: 2.0, fallback: fallback)
                }
                Text(label)
                    .font(.system(size: 12, weight: .semibold))
                    .lineLimit(1)
            }
            .foregroundStyle(Color.white.opacity(enabled ? 1.0 : 0.38))
            .padding(.horizontal, 10)
            .frame(height: 26)
            .background(
                (enabled && hovered) ? Color.white.opacity(0.12) : Color.clear,
                in: RoundedRectangle(cornerRadius: 6)
            )
            .contentShape(RoundedRectangle(cornerRadius: 6))
        }
        .buttonStyle(.osPlain)
        .disabled(!enabled)
        .osInteractiveCursor(enabled: enabled)
        .onHover { hovered = $0 }
    }
}

/// The volumes of the selected clip in the Audio tab.
struct ClipVolumePanel: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    let clipId: String
    let palette: ResolvedThemePalette

    private func name(_ volume: ClipVolume) -> String {
        if volume.curve == "others" { return i18n.string("settings.audio.systemSound", fallback: "System sound") }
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

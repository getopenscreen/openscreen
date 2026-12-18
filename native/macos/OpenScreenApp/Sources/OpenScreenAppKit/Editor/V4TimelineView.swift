import AppKit
import UniformTypeIdentifiers
import Foundation
import OpenScreenCoreBridge
import AVFoundation
import SwiftUI

/// Exact v2.5.0 Timeline (`y=506..898`, `h=392` in Edit mode, `h=188` in Media mode):
/// - `48px` toolbar (`Wand2 | Scissors, MessageSquare, AudioLines, Clock, ZoomIn, Crosshair, PanelsTopLeft | Eraser`,
///   centered `34x34` circular Play/Pause + `0:00.0 / 0:12.0`, right `Shift+Scroll Pan  Ctrl+Scroll Zoom` legend)
/// - `29px` ruler (`0:00`..`0:12` with `MIN_LABEL_GAP_PX=76`, 5 minor subdivisions, `#6c55ff` pentagon map-pin playhead)
/// - Bottom-anchored lanes (`x=22..1417`, `usableWidth=1396px`) with candy gradient pills, dark `#0b1220` ink,
///   zoom ease trails, `"Press M to add music or sound effects"` empty audio lane, `66px` emerald clip cards,
///   and `14px` bottom pan/zoom navigator scrollbar.
public struct V4TimelineView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore

    @State private var zoomMultiplier: Double = 1.0
    @State private var viewportWidth: CGFloat = 1438
    @State private var dragStartOffsetSec: [String: Double] = [:]
    @State private var showAutoEnhancePopover: Bool = false
    @State private var showAddAudioPopover: Bool = false
    @State private var showLayoutPopover: Bool = false
    @State private var autoFocusAllZooms: Bool = false
    @State private var autoEnhanceNotice: String?
    @State private var cuts: [TrimPill] = []
    @State private var draggingCut: Int?
    @State private var trimLeading = false
    @State private var trimShift: CGFloat = 0
    @State private var draggedClip: String?
    @State private var clipShift: CGFloat = 0

    private let trackInsetLeft: CGFloat = 22
    private let trackInsetRight: CGFloat = 20

    public init(controller: AppDocumentController, i18n: LocalizationManager, services: AppServicesStore = .shared) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
    }

    private var timelineDuration: Double {
        max(1.0, controller.totalDurationSec, controller.document.timeline.clips.map(\.timelineEndSec).max() ?? 12.0)
    }

    private var usableTrackWidth: CGFloat {
        max(600, viewportWidth - trackInsetLeft - trackInsetRight)
    }

    private var pixelsPerSecond: Double {
        (Double(usableTrackWidth) / max(1.0, timelineDuration)) * zoomMultiplier
    }

    private var totalContentWidth: CGFloat {
        max(viewportWidth, CGFloat(timelineDuration * pixelsPerSecond) + trackInsetLeft + trackInsetRight)
    }

    private var hasEditRegions: Bool {
        !controller.document.zoomRanges.isEmpty
            || !controller.document.annotations.isEmpty
            || !controller.document.timeline.trimRanges.isEmpty
            || !controller.document.timeline.speedRanges.isEmpty
    }

    private func resignTextFocus() {
        if let responder = NSApp.keyWindow?.firstResponder,
           (responder is NSText) || (responder is NSTextView) || (responder is NSTextField) {
            NSApp.keyWindow?.makeFirstResponder(nil)
        }
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            transportToolbar(palette: p)
            Divider().overlay(p.borderSoft)

            GeometryReader { geo in
                ZStack(alignment: .topLeading) {
                    ScrollView(.horizontal, showsIndicators: false) {
                        ZStack(alignment: .topLeading) {
                            VStack(alignment: .leading, spacing: 0) {
                                rulerView(palette: p)

                                if controller.mode == .edit {
                                    Spacer(minLength: 4)
                                    VStack(alignment: .leading, spacing: 3) {
                                        annotationsLane(palette: p)
                                        speedLane(palette: p)
                                        trimLane(palette: p)
                                        zoomLane(palette: p)
                                        audioTracksLane(palette: p)
                                    }
                                    .padding(.bottom, 4)
                                    clipsLane(palette: p)
                                        .padding(.bottom, 17)
                                    navigatorBar(palette: p)
                                        .padding(.bottom, 8)
                                } else {
                                    Spacer(minLength: 4)
                                    clipsLane(palette: p)
                                        .padding(.bottom, 10)
                                }
                            }
                            .frame(width: totalContentWidth, alignment: .leading)
                            .frame(minHeight: geo.size.height, alignment: .bottomLeading)
                            .contentShape(Rectangle())
                            .onTapGesture {
                                resignTextFocus()
                                controller.selection = nil
                            }

                            // Violet #6c55ff map-pin playhead + vertical needle (Edit mode)
                            if controller.mode == .edit {
                                playheadPinAndLine(palette: p, lineHeight: max(80, geo.size.height - 22))
                            }
                        }
                    }
                    .onAppear { viewportWidth = max(640, geo.size.width) }
                    .onChange(of: geo.size.width) { newW in viewportWidth = max(640, newW) }
                }
            }
        }
        .background(p.surface)
    }

    // MARK: - Toolbar (`h=48px`, `y=507..554`)

    @ViewBuilder
    private func transportToolbar(palette p: ResolvedThemePalette) -> some View {
        if controller.mode == .media {
            VStack(spacing: 2) {
                Text(i18n.string("timeline.arrangeClips"))
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Text(i18n.string("timeline.arrangeHint"))
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
            }
            .frame(maxWidth: .infinity)
            .frame(height: 48)
        } else {
            ZStack {
                // Truly centered Play/Pause (`34x34`) + Timecode readout (`0:00.0 / 0:12.0`)
                HStack(spacing: 12) {
                    Button {
                        resignTextFocus()
                        controller.togglePlay()
                    } label: {
                        Image(systemName: controller.playing ? "pause.fill" : "play.fill")
                            .font(.system(size: 13, weight: .bold))
                            .foregroundStyle(p.bg)
                            .offset(x: controller.playing ? 0 : 1)
                            .frame(width: 34, height: 34)
                            .background(p.fg, in: Circle())
                    }
                    .buttonStyle(.plain)
                    .keyboardShortcut(.space, modifiers: [])

                    HStack(spacing: 4) {
                        Text(formatDetailedTimecode(controller.programmeTime(controller.timelineSec)))
                            .foregroundStyle(p.fg)
                        Text("/")
                            .foregroundStyle(p.meta)
                        Text(formatDetailedTimecode(controller.programmeTime(timelineDuration)))
                            .foregroundStyle(p.muted)
                    }
                    .font(.system(size: 13.5, weight: .medium))
                    .monospacedDigit()
                }

                HStack(spacing: 4) {
                    // 1. Auto-enhance (`wand-2`)
                    Button {
                        resignTextFocus()
                        showAutoEnhancePopover.toggle()
                    } label: {
                        LucideIconView("wand-2", size: 15, strokeWidth: 2.0, fallback: "wand.and.stars")
                            .foregroundStyle(showAutoEnhancePopover ? p.brand : p.muted)
                            .frame(width: 30, height: 30)
                            .background(showAutoEnhancePopover ? p.accentSoft : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.plain)
                    .help(i18n.string("timeline.autoEnhance"))
                    .popover(isPresented: $showAutoEnhancePopover, arrowEdge: .top) {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(i18n.string("timeline.autoEnhance")).font(.caption.weight(.semibold)).foregroundStyle(p.muted)
                            Button {
                                let count = controller.planAndApplyAutoZooms()
                                autoEnhanceNotice = count > 0 ? "Added \(count) zoom(s)" : "No click clusters"
                                showAutoEnhancePopover = false
                            } label: {
                                HStack(spacing: 8) {
                                    LucideIconView("zoom-in", size: 14, strokeWidth: 2.0, fallback: "plus.magnifyingglass")
                                    Text(i18n.string("timeline.autoZooms"))
                                }
                                .font(.system(size: 12.5))
                                .foregroundStyle(p.fg)
                            }
                            .buttonStyle(.plain)

                            Button {
                                let fillers = controller.cutTranscriptFillersCore()
                                let silences = controller.cutTranscriptSilencesCore(minGapSec: 0.8)
                                autoEnhanceNotice = "Cut \(fillers) filler(s), \(silences) silence(s)"
                                showAutoEnhancePopover = false
                            } label: {
                                HStack(spacing: 8) {
                                    LucideIconView("scissors", size: 14, strokeWidth: 2.0, fallback: "scissors")
                                    Text(i18n.string("timeline.smartCuts"))
                                }
                                .font(.system(size: 12.5))
                                .foregroundStyle(p.fg)
                            }
                            .buttonStyle(.plain)
                        }
                        .padding(12)
                        .frame(width: 210)
                        .background(p.surface1)
                    }

                    Rectangle().fill(p.border).frame(width: 1, height: 18).padding(.horizontal, 4)

                    // 2. Trim (`scissors`, T)
                    toolIconButton("scissors", fallback: "scissors", help: i18n.string("timeline.addTrim"), palette: p) {
                        resignTextFocus()
                        controller.addTrimRange(startSec: controller.timelineSec, endSec: controller.timelineSec + 1.0)
                    }
                    // 3. Annotation (`message-square`, A)
                    toolIconButton("message-square", fallback: "text.bubble", help: i18n.string("timeline.addAnnotation"), palette: p) {
                        resignTextFocus()
                        controller.addAnnotation(type: .text)
                    }
                    // 4. Add audio (`audio-lines`, M)
                    Button {
                        resignTextFocus()
                        showAddAudioPopover.toggle()
                    } label: {
                        LucideIconView("audio-lines", size: 15, strokeWidth: 2.0, fallback: "waveform")
                            .foregroundStyle(showAddAudioPopover ? p.brand : p.muted)
                            .frame(width: 30, height: 30)
                            .background(showAddAudioPopover ? p.accentSoft : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.plain)
                    .help(i18n.string("timeline.addAudio"))
                    .popover(isPresented: $showAddAudioPopover, arrowEdge: .top) {
                        VStack(alignment: .leading, spacing: 8) {
                            Button(i18n.string("timeline.addAudioTrack")) {
                                let panel = NSOpenPanel()
                                panel.allowedContentTypes = [.audio]
                                panel.allowsMultipleSelection = false
                                if panel.runModal() == .OK, let url = panel.url {
                                    Task {
                                        do {
                                            let duration = try await AVURLAsset(url: url).load(.duration)
                                            controller.addAudioTrack(kind: .music, label: url.lastPathComponent,
                                                path: url.path, durationSec: duration.seconds)
                                        } catch { controller.lastError = error.localizedDescription }
                                    }
                                }
                                showAddAudioPopover = false
                            }
                            .buttonStyle(.plain)
                        }
                        .font(.system(size: 12.5))
                        .foregroundStyle(p.fg)
                        .padding(12)
                        .frame(width: 210)
                        .background(p.surface1)
                    }
                    // 5. Speed (`clock`, S)
                    toolIconButton("clock", fallback: "gauge.with.needle", help: i18n.string("timeline.addSpeed"), palette: p) {
                        resignTextFocus()
                        controller.addSpeedRange(at: controller.timelineSec, durationSec: 2.0, speed: 1.5)
                    }
                    // 6. Zoom (`zoom-in`, Z)
                    toolIconButton("zoom-in", fallback: "plus.magnifyingglass", help: i18n.string("timeline.addZoom"), palette: p) {
                        resignTextFocus()
                        controller.addZoomRegion()
                    }
                    // 7. Auto-focus all zooms (`crosshair`)
                    toolIconButton(
                        "crosshair",
                        fallback: "scope",
                        tint: autoFocusAllZooms ? p.brand : nil,
                        bg: autoFocusAllZooms ? p.accentSoft : Color.clear,
                        help: i18n.string("timeline.autoFocusZooms"),
                        palette: p
                    ) {
                        resignTextFocus()
                        autoFocusAllZooms.toggle()
                    }
                    // 8. Change layout here (`panels-top-left`, C)
                    toolIconButton("panels-top-left", fallback: "rectangle.split.2x1", help: i18n.string("timeline.changeLayout"), palette: p) {
                        resignTextFocus()
                        showLayoutPopover.toggle()
                    }

                    if hasEditRegions {
                        Rectangle().fill(p.border).frame(width: 1, height: 18).padding(.horizontal, 4)
                        toolIconButton("eraser", fallback: "eraser", help: i18n.string("timeline.clearEdits"), palette: p) {
                            resignTextFocus()
                            controller.mutate { doc in
                                doc.zoomRanges.removeAll()
                                doc.annotations.removeAll()
                                doc.timeline.trimRanges.removeAll()
                                doc.timeline.speedRanges.removeAll()
                            }
                            controller.selection = nil
                        }
                    }

                    if let autoEnhanceNotice {
                        Text(autoEnhanceNotice)
                            .font(.caption2)
                            .foregroundStyle(p.brand)
                            .padding(.leading, 6)
                    }

                    Spacer()

                    // Right pan/zoom shortcut hint legend (macOS Cmd+Scroll)
                    HStack(spacing: 12) {
                        HStack(spacing: 5) {
                            Text("Shift+Scroll")
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(p.fg2)
                            Text(i18n.string("timeline.pan"))
                                .font(.system(size: 11.5))
                                .foregroundStyle(p.muted)
                        }
                        HStack(spacing: 5) {
                            Text("Cmd+Scroll")
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(p.fg2)
                            Text(i18n.string("timeline.zoom"))
                                .font(.system(size: 11.5))
                                .foregroundStyle(p.muted)
                        }
                    }
                }
                .padding(.horizontal, 18)
            }
            .frame(height: 48)
        }
    }

    private func toolIconButton(
        _ icon: String,
        fallback: String,
        tint: Color? = nil,
        bg: Color = Color.clear,
        help: String,
        palette p: ResolvedThemePalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            LucideIconView(icon, size: 15, strokeWidth: 2.0, fallback: fallback)
                .foregroundStyle(tint ?? p.muted)
                .frame(width: 30, height: 30)
                .background(bg, in: RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain)
        .help(help)
    }

    // MARK: - Ruler (`h=29px`, `MIN_LABEL_GAP_PX=76`, 5 minor subdivisions)

    private func tickStepSeconds() -> Double {
        let ladder: [Double] = [0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300]
        for step in ladder where step * pixelsPerSecond >= 76.0 {
            return step
        }
        return 60.0
    }

    private func rulerView(palette p: ResolvedThemePalette) -> some View {
        let step = tickStepSeconds()
        let count = Int(floor(timelineDuration / step)) + 1
        return Canvas { ctx, size in
            for i in 0..<count {
                let sec = Double(i) * step
                let x = trackInsetLeft + CGFloat(sec * pixelsPerSecond)
                // Major tick
                var majorPath = Path()
                majorPath.move(to: CGPoint(x: x, y: 12))
                majorPath.addLine(to: CGPoint(x: x, y: 20))
                ctx.stroke(majorPath, with: .color(p.borderHi.opacity(0.8)), lineWidth: 1)

                let label = Text(formatTickLabel(sec, step: step))
                    .font(.system(size: 11, weight: .regular))
                    .foregroundColor(p.muted)
                ctx.draw(label, at: CGPoint(x: x, y: 31), anchor: .center)

                // 4 minor ticks per major interval
                if sec + step <= timelineDuration + 0.001 {
                    for m in 1..<5 {
                        let mx = x + CGFloat((Double(m) / 5.0) * step * pixelsPerSecond)
                        var minorPath = Path()
                        minorPath.move(to: CGPoint(x: mx, y: 12))
                        minorPath.addLine(to: CGPoint(x: mx, y: 16))
                        ctx.stroke(minorPath, with: .color(p.border.opacity(0.85)), lineWidth: 1)
                    }
                }
            }
        }
        .frame(height: 41)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { val in
                    resignTextFocus()
                    if !controller.isScrubbing {
                        controller.isScrubbing = true
                    }
                    let raw = Double((val.location.x - trackInsetLeft) / CGFloat(pixelsPerSecond))
                    let sec = i18n.isRTL ? max(0, timelineDuration - raw) : max(0, min(timelineDuration, raw))
                    controller.seek(to: sec)
                }
                .onEnded { _ in
                    controller.isScrubbing = false
                }
        )
    }

    // MARK: - Bottom-Anchored Track Lanes (`x=22..1417`)

    private func laneBackdrop(height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        RoundedRectangle(cornerRadius: 6)
            .fill(p.fg.opacity(p.isDark ? 0.024 : 0.035))
            .frame(width: usableTrackWidth, height: height)
            .offset(x: trackInsetLeft)
    }

    private func annotationsLane(palette p: ResolvedThemePalette) -> some View {
        ZStack(alignment: .leading) {
            laneBackdrop(height: 26, palette: p)
            ForEach(controller.document.annotations) { ann in
                let x = trackInsetLeft + CGFloat((ann.startMs / 1000.0) * pixelsPerSecond)
                let w = max(32, CGFloat(((ann.endMs - ann.startMs) / 1000.0) * pixelsPerSecond))
                candyPill(
                    icon: "message-square",
                    fallback: "text.bubble",
                    title: ann.textContent ?? ann.content,
                    topColor: Color(hex: "#fde088"),
                    bottomColor: p.annotation,
                    selected: controller.selection == .annotation(id: ann.id),
                    width: w,
                    height: 26,
                    palette: p
                )
                .offset(x: x)
                .onTapGesture {
                    resignTextFocus()
                    controller.selection = .annotation(id: ann.id)
                }
                .gesture(
                    DragGesture()
                        .onChanged { val in
                            let baseSec = dragStartOffsetSec[ann.id] ?? (ann.startMs / 1000.0)
                            if dragStartOffsetSec[ann.id] == nil { dragStartOffsetSec[ann.id] = baseSec }
                            let nextSec = max(0, baseSec + Double(val.translation.width / CGFloat(pixelsPerSecond)))
                            controller.moveAnnotationRegion(id: ann.id, newStartMs: nextSec * 1000.0)
                            controller.selection = .annotation(id: ann.id)
                        }
                        .onEnded { _ in dragStartOffsetSec.removeValue(forKey: ann.id) }
                )
            }
        }
        .frame(height: 26)
    }

    private func speedLane(palette p: ResolvedThemePalette) -> some View {
        ZStack(alignment: .leading) {
            laneBackdrop(height: 26, palette: p)
            ForEach(Array(controller.document.timeline.speedRanges.enumerated()), id: \.offset) { idx, spd in
                let x = trackInsetLeft + CGFloat(spd.startSec * pixelsPerSecond)
                let dur = max(0.1, spd.endSec - spd.startSec)
                let w = max(32, CGFloat(dur * pixelsPerSecond))
                let speed = spd.playbackSpeed
                let label = "\(AxcutRangeModel.speedLabel(speed)) · \(formatDetailedTimecode(dur / speed))"
                candyPill(
                    icon: "clock",
                    fallback: "clock",
                    title: label,
                    topColor: Color(hex: "#fdb880"),
                    bottomColor: p.speed,
                    selected: controller.selection == .speed(index: idx),
                    width: w,
                    height: 26,
                    palette: p
                )
                .offset(x: x)
                .onTapGesture {
                    resignTextFocus()
                    controller.selection = .speed(index: idx)
                }
            }
        }
        .frame(height: 26)
    }

    private func trimLane(palette p: ResolvedThemePalette) -> some View {
        ZStack(alignment: .leading) {
            laneBackdrop(height: 26, palette: p)
            ForEach(Array(cuts.enumerated()), id: \.element.id) { index, trim in
                let bounds = adjustedCut(index, trim)
                let dur = bounds.upperBound - bounds.lowerBound
                let w = max(3, CGFloat(dur * pixelsPerSecond))
                let x = trackInsetLeft + CGFloat(bounds.lowerBound * pixelsPerSecond)
                candyPill(
                    icon: "scissors",
                    fallback: "scissors",
                    title: w >= 74 ? formatDetailedTimecode(dur) : "",
                    topColor: Color(hex: "#fca5a5"),
                    bottomColor: p.danger,
                    selected: controller.selection == .trim(id: trim.id),
                    width: w,
                    height: 26,
                    palette: p
                )
                .clipped()
                .contentShape(Rectangle())
                .onTapGesture {
                    resignTextFocus()
                    controller.selection = .trim(id: trim.id)
                }
                .overlay(alignment: .leading) { cutHandle(index, trim, true, width: w) }
                .overlay(alignment: .trailing) { cutHandle(index, trim, false, width: w) }
                .contextMenu {
                    Button(i18n.currentLocale.hasPrefix("fr") ? "Rétablir" : "Restore cut") {
                        controller.changeTrim(index)
                    }
                }
                .help(formatDetailedTimecode(dur))
                .offset(x: x)
            }
        }
        .frame(height: 26)
        .onAppear { cuts = controller.projectedTrims() }
        .onChange(of: controller.document.timeline) { _ in cuts = controller.projectedTrims() }
    }

    private func adjustedCut(_ index: Int, _ trim: TrimPill) -> ClosedRange<Double> {
        guard draggingCut == index else { return trim.startSec...trim.endSec }
        let delta = Double(trimShift / pixelsPerSecond)
        if trimLeading {
            return max(0, min(trim.endSec - 0.02, trim.startSec + delta))...trim.endSec
        }
        return trim.startSec...max(trim.startSec, min(timelineDuration, max(trim.startSec + 0.02, trim.endSec + delta)))
    }

    private func cutHandle(_ index: Int, _ trim: TrimPill, _ leading: Bool, width: CGFloat) -> some View {
        Rectangle()
            .fill(Color.clear)
            .frame(width: min(9, max(4, width * 0.3)), height: 26)
            .contentShape(Rectangle())
            .overlay {
                if width > 15 {
                    Capsule().fill(.black.opacity(0.35)).frame(width: 1.4, height: 14)
                        .allowsHitTesting(false)
                }
            }
            .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { event in
                    draggingCut = index
                    trimLeading = leading
                    trimShift = event.translation.width
                }
                .onEnded { _ in
                    let span = adjustedCut(index, trim)
                    draggingCut = nil
                    trimShift = 0
                    controller.changeTrim(index, start: span.lowerBound, end: span.upperBound)
                }
            )
    }

    private func zoomLane(palette p: ResolvedThemePalette) -> some View {
        ZStack(alignment: .leading) {
            laneBackdrop(height: 26, palette: p)
            ForEach(controller.document.zoomRanges) { zoom in
                let x = trackInsetLeft + CGFloat((zoom.startMs / 1000.0) * pixelsPerSecond)
                let w = max(32, CGFloat(((zoom.endMs - zoom.startMs) / 1000.0) * pixelsPerSecond))
                let trailW = CGFloat(1.0 * pixelsPerSecond)

                // Translucent ease-in & ease-out zoom trails behind the blue pill
                HStack(spacing: 0) {
                    LinearGradient(
                        colors: [Color.clear, p.zoom.opacity(0.26)],
                        startPoint: .leading,
                        endPoint: .trailing
                    )
                    .frame(width: trailW, height: 14)
                    Color.clear.frame(width: w, height: 14)
                    LinearGradient(
                        colors: [p.zoom.opacity(0.26), Color.clear],
                        startPoint: .leading,
                        endPoint: .trailing
                    )
                    .frame(width: trailW, height: 14)
                }
                .offset(x: max(trackInsetLeft, x - trailW))

                candyPill(
                    icon: "zoom-in",
                    fallback: "plus.magnifyingglass",
                    title: String(format: "%.2f×", zoom.effectiveScale),
                    topColor: Color(hex: "#78b3fc"),
                    bottomColor: p.zoom,
                    selected: controller.selection == .zoom(id: zoom.id),
                    width: w,
                    height: 26,
                    palette: p
                )
                .offset(x: x)
                .onTapGesture {
                    resignTextFocus()
                    controller.selection = .zoom(id: zoom.id)
                }
                .gesture(
                    DragGesture()
                        .onChanged { val in
                            let baseSec = dragStartOffsetSec[zoom.id] ?? (zoom.startMs / 1000.0)
                            if dragStartOffsetSec[zoom.id] == nil { dragStartOffsetSec[zoom.id] = baseSec }
                            let nextSec = max(0, baseSec + Double(val.translation.width / CGFloat(pixelsPerSecond)))
                            controller.moveZoomRegion(id: zoom.id, newStartMs: nextSec * 1000.0)
                            controller.selection = .zoom(id: zoom.id)
                        }
                        .onEnded { _ in dragStartOffsetSec.removeValue(forKey: zoom.id) }
                )
            }
        }
        .frame(height: 26)
    }

    private var musicAndEffects: [AxcutAudioTrackModel] {
        controller.document.audioTracks.filter {
            $0.trackId != "narration" && $0.trackId != "narration.generated"
        }
    }

    private func audioTracksLane(palette p: ResolvedThemePalette) -> some View {
        ZStack(alignment: .leading) {
            laneBackdrop(height: 32, palette: p)
            if musicAndEffects.isEmpty {
                Text(i18n.string("timeline.audioEmpty"))
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
                    .frame(width: usableTrackWidth, height: 32, alignment: .center)
                    .offset(x: trackInsetLeft)
            } else {
                ForEach(musicAndEffects) { track in
                    let x = trackInsetLeft + CGFloat((track.startMs / 1000.0) * pixelsPerSecond)
                    let w = max(36, CGFloat(((track.endMs - track.startMs) / 1000.0) * pixelsPerSecond))
                    candyPill(
                        icon: "music",
                        fallback: "music.note",
                        title: track.label,
                        topColor: track.muted ? p.muted : Color(hex: "#f9a8d4"),
                        bottomColor: track.muted ? p.muted : p.audioPill,
                        selected: controller.selection == .audioTrack(id: track.id),
                        width: w,
                        height: 26,
                        palette: p
                    )
                    .offset(x: x)
                    .onTapGesture { controller.selection = .audioTrack(id: track.id) }
                }
            }
        }
        .frame(height: 32)
    }

    private func clipsLane(palette p: ResolvedThemePalette) -> some View {
        let clips = controller.document.timeline.clips
        let fr = i18n.currentLocale.hasPrefix("fr")
        return ZStack(alignment: .leading) {
            ForEach(Array(clips.enumerated()), id: \.element.id) { idx, clip in
                let dur = max(0, clip.timelineEndSec - clip.timelineStartSec)
                let rawWidth = CGFloat(dur * pixelsPerSecond)
                let w = max(2, rawWidth - min(6, rawWidth * 0.1))
                let selected = controller.selection == .clip(id: clip.id)
                let lifted = draggedClip == clip.id
                let x = trackInsetLeft + CGFloat(clip.timelineStartSec * pixelsPerSecond)
                let hold = clip.insertedSpeech != nil
                let color = hold ? Color(hex: "#b789f4") : Color(hex: "#58d4a2")
                let base = hold ? Color(hex: "#9361e3") : Color(hex: "#34b883")
                HStack(spacing: 6) {
                    if w >= 38 {
                        Image(systemName: hold ? "sparkles" : "pencil")
                            .font(.system(size: 12, weight: .semibold)).foregroundStyle(.white)
                            .frame(width: 26, height: 26)
                            .background(Color.black.opacity(0.65), in: Circle())
                    }
                    if w >= 100 {
                        Text(formatDetailedTimecode(dur))
                            .font(.system(size: 12, weight: .semibold)).monospacedDigit()
                            .foregroundStyle(Color(hex: "#0b1220")).lineLimit(1)
                    }
                }
                .padding(.leading, w >= 44 ? 8 : 3)
                .frame(width: w, height: 66, alignment: .leading)
                .background(LinearGradient(colors: [color, base], startPoint: .top, endPoint: .bottom))
                .clipShape(RoundedRectangle(cornerRadius: min(12, w / 3)))
                .overlay(RoundedRectangle(cornerRadius: min(12, w / 3))
                    .stroke(selected || lifted ? Color.white : Color.black.opacity(0.16), lineWidth: selected || lifted ? 2 : 1))
                .shadow(color: .black.opacity(lifted ? 0.35 : 0), radius: 8, y: 6)
                .onTapGesture {
                    resignTextFocus()
                    controller.selection = .clip(id: clip.id)
                }
                .contextMenu {
                    Button(fr ? "Dupliquer" : "Duplicate") {
                        controller.applyCoreCommand(["type":"editNarration", "edit":["op":"duplicate","clipId":clip.id]])
                    }
                    Button(fr ? "Supprimer le clip" : "Remove clip", role: .destructive) {
                        controller.selection = .clip(id: clip.id)
                        controller.deleteSelectedElement()
                    }
                }
                .gesture(DragGesture(minimumDistance: 4, coordinateSpace: .global)
                    .onChanged { value in
                        guard !hold else { return }
                        draggedClip = clip.id
                        clipShift = value.translation.width
                    }
                    .onEnded { value in
                        defer { draggedClip = nil; clipShift = 0 }
                        guard !hold, draggedClip == clip.id else { return }
                        let mid = clip.timelineStartSec + dur / 2 + Double(value.translation.width) / pixelsPerSecond
                        let destination = clips.filter { $0.id != clip.id && ($0.timelineStartSec + $0.timelineEndSec) / 2 <= mid }.count
                        if destination != idx {
                            controller.applyCoreCommand(["type":"reorderClip","clipId":clip.id,"toIndex":destination])
                        }
                    })
                .help("#\(idx + 1) · \(formatDetailedTimecode(dur))")
                .offset(x: x + (lifted ? clipShift : 0), y: lifted ? -7 : 0)
                .zIndex(lifted ? 1 : 0)
            }
        }
        .frame(height: 66)
    }

    private func navigatorBar(palette p: ResolvedThemePalette) -> some View {
        ZStack(alignment: .leading) {
            Capsule()
                .fill(p.surface2)
                .frame(width: usableTrackWidth, height: 11)
            Capsule()
                .fill(
                    LinearGradient(
                        colors: [Color(hex: "#827ebb"), Color(hex: "#8c87c7")],
                        startPoint: .leading,
                        endPoint: .trailing
                    )
                )
                .frame(width: max(48, usableTrackWidth / CGFloat(max(1.0, zoomMultiplier))), height: 11)
        }
        .offset(x: trackInsetLeft)
        .frame(height: 11)
    }

    private func candyPill(
        icon: String,
        fallback: String,
        title: String,
        topColor: Color,
        bottomColor: Color,
        selected: Bool,
        width: CGFloat,
        height: CGFloat,
        palette p: ResolvedThemePalette
    ) -> some View {
        HStack(spacing: 5) {
            LucideIconView(icon, size: 12, strokeWidth: 2.0, fallback: fallback)
                .foregroundStyle(Color(hex: "#0b1220"))
            Text(title)
                .font(.system(size: 11.5, weight: .semibold))
                .foregroundStyle(Color(hex: "#0b1220"))
                .lineLimit(1)
        }
        .padding(.horizontal, 8)
        .frame(width: width, height: height, alignment: .leading)
        .background(
            LinearGradient(
                colors: [topColor, bottomColor],
                startPoint: .top,
                endPoint: .bottom
            ),
            in: RoundedRectangle(cornerRadius: 7)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 7)
                .stroke(selected ? Color.white : Color.black.opacity(0.18), lineWidth: selected ? 2 : 0.8)
        )
    }

    private func playheadPinAndLine(palette p: ResolvedThemePalette, lineHeight: CGFloat) -> some View {
        let x = trackInsetLeft + CGFloat(controller.timelineSec * pixelsPerSecond)
        return VStack(spacing: 0) {
            PlayheadMapPinShape()
                .fill(p.playhead)
                .frame(width: 16, height: 18)
                .shadow(color: p.playhead.opacity(0.4), radius: 3)
            Rectangle()
                .fill(p.playhead)
                .frame(width: 2, height: lineHeight)
        }
        .offset(x: x - 8, y: -4)
        .allowsHitTesting(false)
    }

    private func formatTickLabel(_ sec: Double, step: Double) -> String {
        if step < 1.0 {
            return formatDetailedTimecode(sec)
        }
        let s = max(0, Int(sec.rounded()))
        return String(format: "%d:%02d", s / 60, s % 60)
    }

    private func formatDetailedTimecode(_ sec: Double) -> String {
        let clamped = max(0, sec)
        let mins = Int(clamped) / 60
        let rem = clamped - Double(mins * 60)
        return String(format: "%d:%04.1f", mins, rem)
    }
}

private struct PlayheadMapPinShape: Shape {
    func path(in rect: CGRect) -> Path {
        var p = Path()
        let w = rect.width
        let h = rect.height
        let r: CGFloat = 4
        p.move(to: CGPoint(x: r, y: 0))
        p.addLine(to: CGPoint(x: w - r, y: 0))
        p.addQuadCurve(to: CGPoint(x: w, y: r), control: CGPoint(x: w, y: 0))
        p.addLine(to: CGPoint(x: w, y: h * 0.67))
        p.addLine(to: CGPoint(x: w * 0.5, y: h))
        p.addLine(to: CGPoint(x: 0, y: h * 0.67))
        p.addLine(to: CGPoint(x: 0, y: r))
        p.addQuadCurve(to: CGPoint(x: r, y: 0), control: CGPoint(x: 0, y: 0))
        p.closeSubpath()
        return p
    }
}

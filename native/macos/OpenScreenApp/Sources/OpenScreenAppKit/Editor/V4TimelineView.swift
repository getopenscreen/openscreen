import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// v4 Timeline matching `02_editor_dark.png` & `05_editor_light.png`:
/// 48px toolbar (Auto-enhance popover, Trim, Speed, Annotation, Zoom, Audio, Split, Play/Pause, Zoom slider),
/// 29px major/minor tick ruler with violet `#6c55ff` map-pin playhead, and bottom-anchored region & clip lanes.
public struct V4TimelineView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore

    @State private var zoomMultiplier: Double = 1.0
    @State private var viewportWidth: CGFloat = 1406
    @State private var dragStartOffsetSec: [String: Double] = [:]
    @State private var showAutoEnhancePopover: Bool = false
    @State private var autoEnhanceNotice: String?

    public init(controller: AppDocumentController, i18n: LocalizationManager, services: AppServicesStore = .shared) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
    }

    private var timelineDuration: Double {
        max(10.0, controller.totalDurationSec, controller.document.timeline.clips.map(\.timelineEndSec).max() ?? 10.0)
    }

    private var pixelsPerSecond: Double {
        let basePps = max(32.0, Double(max(640, viewportWidth - 32)) / max(1.0, timelineDuration))
        return basePps * zoomMultiplier
    }

    private var trackWidth: CGFloat {
        max(viewportWidth, CGFloat(timelineDuration * pixelsPerSecond) + 32)
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            transportToolbar(palette: p)
            Divider().overlay(p.shellRuleSoft)
            GeometryReader { geo in
                ScrollView(.horizontal) {
                    ZStack(alignment: .topLeading) {
                        VStack(alignment: .leading, spacing: 3) {
                            rulerView(palette: p)
                            Spacer(minLength: 4)
                            if controller.mode == .edit {
                                annotationsLane(palette: p)
                                speedLane(palette: p)
                                trimLane(palette: p)
                                zoomLane(palette: p)
                                audioTracksLane(palette: p)
                            }
                            clipsLane(palette: p)
                        }
                        .padding(.horizontal, 16)
                        .padding(.bottom, 12)
                        .frame(width: trackWidth, alignment: .leading)
                        .frame(minHeight: max(120, geo.size.height - 4), alignment: .bottomLeading)
                        .contentShape(Rectangle())
                        .onTapGesture {
                            controller.selection = nil
                        }

                        playheadPinAndLine(palette: p, lineHeight: max(110, geo.size.height - 20))
                    }
                }
                .onAppear { viewportWidth = max(640, geo.size.width) }
                .onChange(of: geo.size.width) { newW in viewportWidth = max(640, newW) }
            }
        }
        .background(p.surface)
    }

    @ViewBuilder
    private func transportToolbar(palette p: ResolvedThemePalette) -> some View {
        if controller.mode == .media {
            VStack(spacing: 2) {
                Text("Arrange clips")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Text("Drag clips below to reorder or drop new ones in")
                    .font(.system(size: 11))
                    .foregroundStyle(p.muted)
            }
            .frame(maxWidth: .infinity)
            .frame(height: 48)
        } else {
            HStack(spacing: 6) {
                // Left tools: Auto-enhance, Trim, Speed, Zoom, Annotation, Audio, Split
            Button {
                showAutoEnhancePopover.toggle()
            } label: {
                LucideIconView("wand-2", size: 15, strokeWidth: 2.0, fallback: "wand.and.stars")
                    .foregroundStyle(p.muted)
                    .frame(width: 30, height: 30)
                    .background(showAutoEnhancePopover ? p.surface2 : Color.clear, in: RoundedRectangle(cornerRadius: 8))
            }
            .buttonStyle(.plain)
            .help("Auto-enhance")
            .popover(isPresented: $showAutoEnhancePopover, arrowEdge: .top) {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Auto-enhance").font(.caption.weight(.semibold)).foregroundStyle(p.muted)
                    Button {
                        let count = controller.planAndApplyAutoZooms()
                        autoEnhanceNotice = count > 0 ? "Added \(count) click-clustered zoom(s)" : "No click clusters found"
                        showAutoEnhancePopover = false
                    } label: {
                        HStack(spacing: 8) {
                            LucideIconView("zoom-in", size: 14, strokeWidth: 2.0, fallback: "plus.magnifyingglass")
                            Text("Automatic zooms")
                        }
                        .font(.system(size: 12.5))
                        .foregroundStyle(p.fg)
                    }
                    .buttonStyle(.plain)

                    Button {
                        let fillers = controller.cutTranscriptFillersCore()
                        let silences = controller.cutTranscriptSilencesCore(minGapSec: 0.8)
                        autoEnhanceNotice = "Smart cuts: \(fillers) filler(s), \(silences) silence(s)"
                        showAutoEnhancePopover = false
                    } label: {
                        HStack(spacing: 8) {
                            LucideIconView("scissors", size: 14, strokeWidth: 2.0, fallback: "scissors")
                            Text("Smart cuts (fillers & silences)")
                        }
                        .font(.system(size: 12.5))
                        .foregroundStyle(p.fg)
                    }
                    .buttonStyle(.plain)
                }
                .padding(12)
                .frame(width: 230)
                .background(p.surface1)
            }

            toolIconButton("scissors", fallback: "scissors", help: "Trim (T)", palette: p) {
                controller.addTrimRange(startSec: controller.timelineSec, endSec: controller.timelineSec + 1.0)
            }
            toolIconButton("clock", fallback: "gauge.with.needle", help: "Speed (S)", palette: p) {
                controller.addSpeedRange(at: controller.timelineSec, durationSec: 2.0, speed: 1.5)
            }
            toolIconButton("zoom-in", fallback: "plus.magnifyingglass", help: "Add Zoom (Z)", palette: p) {
                controller.addZoomRegion()
            }
            toolIconButton("message-square", fallback: "text.bubble", help: "Add Annotation (A)", palette: p) {
                controller.addAnnotation(type: .text)
            }
            toolIconButton("music", fallback: "music.note", help: "Add Audio (M)", palette: p) {
                controller.addAudioTrack(kind: .voiceover, label: "Voiceover", path: "/tmp/voiceover.wav")
            }
            toolIconButton("panels-top-left", fallback: "scissors.badge.ellipsis", help: "Split Clip (Cmd+B)", palette: p) {
                controller.splitClip(atTimelineSec: controller.timelineSec)
            }

            if controller.selection != nil {
                toolIconButton("trash-2", fallback: "trash", tint: p.danger, help: "Delete Selected", palette: p) {
                    controller.deleteSelectedElement()
                }
            }

            if let autoEnhanceNotice {
                Text(autoEnhanceNotice)
                    .font(.caption2)
                    .foregroundStyle(p.brand)
                    .lineLimit(1)
            }

            Spacer()

            // Centered Play/Pause + Timecode readout (`02_editor_dark.png`)
            HStack(spacing: 10) {
                Button {
                    controller.togglePlay()
                } label: {
                    Image(systemName: controller.playing ? "pause.fill" : "play.fill")
                        .font(.system(size: 11, weight: .bold))
                        .foregroundStyle(p.isDark ? Color(hex: "#0d0d10") : .white)
                        .offset(x: controller.playing ? 0 : 1)
                        .frame(width: 28, height: 28)
                        .background(p.isDark ? Color.white : p.fgEmphasis, in: Circle())
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.space, modifiers: [])

                Text("\(formatDetailedTimecode(controller.timelineSec)) / \(formatDetailedTimecode(timelineDuration))")
                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                    .monospacedDigit()
                    .foregroundStyle(p.fg2)

                Button {
                    controller.loopEnabled.toggle()
                } label: {
                    Image(systemName: "repeat")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(controller.loopEnabled ? p.brand : p.muted)
                        .frame(width: 26, height: 26)
                        .background(controller.loopEnabled ? p.accentSoft : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                }
                .buttonStyle(.plain)
                .help("Loop playback")
            }

            Spacer()

            // Right timeline zoom slider
            HStack(spacing: 6) {
                LucideIconView("search", size: 13, strokeWidth: 2.0, fallback: "magnifyingglass")
                    .foregroundStyle(p.muted)
                Slider(value: $zoomMultiplier, in: 0.5...4.0)
                    .frame(width: 108)
                    .tint(p.brand)
            }
        }
        .padding(.horizontal, 14)
        .frame(height: 48)
        }
    }

    private func toolIconButton(
        _ icon: String,
        fallback: String,
        tint: Color? = nil,
        help: String,
        palette p: ResolvedThemePalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            LucideIconView(icon, size: 15, strokeWidth: 2.0, fallback: fallback)
                .foregroundStyle(tint ?? p.muted)
                .frame(width: 30, height: 30)
                .background(Color.clear, in: RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain)
        .help(help)
    }

    // MARK: - Ruler (`29px`, major/minor ticks, zero-contention scrub)

    private func rulerView(palette p: ResolvedThemePalette) -> some View {
        let majorStep = pixelsPerSecond >= 76 ? 1 : 2
        let totalMajors = Int(ceil(timelineDuration)) / majorStep + 1
        return Canvas { ctx, size in
            for i in 0..<totalMajors {
                let sec = Double(i * majorStep)
                let x = CGFloat(sec * pixelsPerSecond)
                // Major tick
                var majorPath = Path()
                majorPath.move(to: CGPoint(x: x, y: size.height - 9))
                majorPath.addLine(to: CGPoint(x: x, y: size.height))
                ctx.stroke(majorPath, with: .color(p.borderHi), lineWidth: 1)

                let label = Text(formatTimecode(sec))
                    .font(.system(size: 10, design: .monospaced))
                    .foregroundColor(p.meta)
                ctx.draw(label, at: CGPoint(x: x + 16, y: 8))

                // 4 minor ticks per major interval
                for m in 1..<5 {
                    let mx = x + CGFloat((Double(m) / 5.0) * Double(majorStep) * pixelsPerSecond)
                    var minorPath = Path()
                    minorPath.move(to: CGPoint(x: mx, y: size.height - 4))
                    minorPath.addLine(to: CGPoint(x: mx, y: size.height))
                    ctx.stroke(minorPath, with: .color(p.border), lineWidth: 1)
                }
            }
        }
        .frame(height: 29)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { val in
                    if !controller.isScrubbing {
                        controller.isScrubbing = true
                    }
                    let raw = Double(val.location.x / CGFloat(pixelsPerSecond))
                    let sec = i18n.isRTL ? max(0, timelineDuration - raw) : max(0, raw)
                    controller.seek(to: sec)
                }
                .onEnded { _ in
                    controller.isScrubbing = false
                }
        )
    }

    // MARK: - Bottom-Anchored Lanes (`02_editor_dark.png`)

    private func annotationsLane(palette p: ResolvedThemePalette) -> some View {
        laneRow(height: 26) {
            ForEach(controller.document.annotations) { ann in
                let x = CGFloat((ann.startMs / 1000.0) * pixelsPerSecond)
                let w = max(28, CGFloat(((ann.endMs - ann.startMs) / 1000.0) * pixelsPerSecond))
                pillView(
                    title: ann.textContent ?? ann.content,
                    color: p.annotation,
                    selected: controller.selection == .annotation(id: ann.id),
                    width: w,
                    height: 24,
                    palette: p
                )
                .offset(x: x)
                .onTapGesture { controller.selection = .annotation(id: ann.id) }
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
    }

    private func speedLane(palette p: ResolvedThemePalette) -> some View {
        laneRow(height: 26) {
            ForEach(Array(controller.document.timeline.speedRanges.enumerated()), id: \.offset) { idx, spd in
                let x = CGFloat(spd.startSec * pixelsPerSecond)
                let w = max(28, CGFloat((spd.endSec - spd.startSec) * pixelsPerSecond))
                pillView(
                    title: spd.reason.isEmpty ? "1.5x" : spd.reason,
                    color: p.speed,
                    selected: controller.selection == .speed(index: idx),
                    width: w,
                    height: 24,
                    palette: p
                )
                .offset(x: x)
                .onTapGesture { controller.selection = .speed(index: idx) }
            }
        }
    }

    private func trimLane(palette p: ResolvedThemePalette) -> some View {
        laneRow(height: 26) {
            ForEach(controller.document.timeline.trimRanges) { trim in
                let x = CGFloat(trim.startSec * pixelsPerSecond)
                let w = max(22, CGFloat((trim.endSec - trim.startSec) * pixelsPerSecond))
                pillView(
                    title: trim.reason.isEmpty ? "Cut" : trim.reason,
                    color: p.danger,
                    selected: controller.selection == .trim(id: trim.id),
                    width: w,
                    height: 24,
                    palette: p
                )
                .offset(x: x)
                .onTapGesture { controller.selection = .trim(id: trim.id) }
            }
        }
    }

    private func zoomLane(palette p: ResolvedThemePalette) -> some View {
        laneRow(height: 26) {
            ForEach(controller.document.zoomRanges) { zoom in
                let x = CGFloat((zoom.startMs / 1000.0) * pixelsPerSecond)
                let w = max(28, CGFloat(((zoom.endMs - zoom.startMs) / 1000.0) * pixelsPerSecond))
                pillView(
                    title: String(format: "%.2fx", zoom.effectiveScale),
                    color: p.zoom,
                    selected: controller.selection == .zoom(id: zoom.id),
                    width: w,
                    height: 24,
                    palette: p
                )
                .offset(x: x)
                .onTapGesture { controller.selection = .zoom(id: zoom.id) }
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
    }

    private func audioTracksLane(palette p: ResolvedThemePalette) -> some View {
        laneRow(height: 30) {
            ForEach(controller.document.audioTracks) { track in
                let x = CGFloat((track.startMs / 1000.0) * pixelsPerSecond)
                let w = max(32, CGFloat(((track.endMs - track.startMs) / 1000.0) * pixelsPerSecond))
                pillView(
                    title: "\(track.label) (\(Int(track.gainDb))dB)",
                    color: track.muted ? p.muted : p.audioPill,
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

    private func clipsLane(palette p: ResolvedThemePalette) -> some View {
        ZStack(alignment: .leading) {
            RoundedRectangle(cornerRadius: 10)
                .fill(p.surface1.opacity(0.45))
                .frame(height: 58)
            ForEach(controller.document.timeline.clips) { clip in
                let x = CGFloat(clip.timelineStartSec * pixelsPerSecond)
                let w = max(44, CGFloat((clip.timelineEndSec - clip.timelineStartSec) * pixelsPerSecond) - 4)
                let selected = controller.selection == .clip(id: clip.id)
                let dur = max(0, clip.timelineEndSec - clip.timelineStartSec)
                HStack(spacing: 8) {
                    ZStack {
                        Circle()
                            .fill(Color.black.opacity(0.22))
                            .frame(width: 24, height: 24)
                        LucideIconView("pencil", size: 11, strokeWidth: 2.0, fallback: "pencil")
                            .foregroundStyle(.white)
                    }
                    Text(formatDetailedTimecode(dur))
                        .font(.system(size: 11.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(Color(hex: "#052e16"))
                    Spacer()
                }
                .padding(.horizontal, 10)
                .padding(.top, 9)
                .frame(width: w, height: 54, alignment: .topLeading)
                .background(
                    LinearGradient(
                        colors: [Color(hex: "#34d399"), Color(hex: "#2dd4bf").opacity(0.88)],
                        startPoint: .leading,
                        endPoint: .trailing
                    ),
                    in: RoundedRectangle(cornerRadius: 10)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .stroke(selected ? Color.white : Color.white.opacity(0.28), lineWidth: selected ? 2 : 1)
                )
                .offset(x: x)
                .onTapGesture {
                    controller.selection = .clip(id: clip.id)
                }
            }
        }
        .frame(height: 58)
    }

    private func laneRow<Content: View>(height: CGFloat, @ViewBuilder content: () -> Content) -> some View {
        ZStack(alignment: .leading) {
            Color.clear.frame(height: height)
            content()
        }
        .frame(height: height)
    }

    private func pillView(title: String, color: Color, selected: Bool, width: CGFloat, height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        Text(title)
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(.white)
            .lineLimit(1)
            .padding(.horizontal, 8)
            .frame(width: width, height: height, alignment: .leading)
            .background(color.opacity(selected ? 0.96 : 0.78), in: RoundedRectangle(cornerRadius: 7))
            .overlay(
                RoundedRectangle(cornerRadius: 7)
                    .stroke(selected ? Color.white : Color.white.opacity(0.18), lineWidth: selected ? 1.8 : 1)
            )
    }

    private func playheadPinAndLine(palette p: ResolvedThemePalette, lineHeight: CGFloat) -> some View {
        let x = CGFloat(controller.timelineSec * pixelsPerSecond) + 16
        return VStack(spacing: 0) {
            // Map-pin cap (`#6c55ff`)
            Circle()
                .fill(p.playhead)
                .frame(width: 12, height: 12)
                .shadow(color: p.playhead.opacity(0.45), radius: 4)
            Rectangle()
                .fill(p.playhead)
                .frame(width: 2, height: lineHeight)
        }
        .offset(x: x - 6, y: 12)
        .allowsHitTesting(false)
    }

    private func formatTimecode(_ sec: Double) -> String {
        let s = max(0, Int(sec.rounded(.down)))
        return String(format: "%d:%02d", s / 60, s % 60)
    }

    private func formatDetailedTimecode(_ sec: Double) -> String {
        let clamped = max(0, sec)
        let mins = Int(clamped) / 60
        let rem = clamped - Double(mins * 60)
        return String(format: "%d:%04.1f", mins, rem)
    }
}

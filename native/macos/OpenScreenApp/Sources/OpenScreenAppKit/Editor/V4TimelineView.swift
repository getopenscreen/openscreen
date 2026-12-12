import Foundation
import SwiftUI

public struct V4TimelineView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @State private var pixelsPerSecond: Double = 42.0
    @State private var dragStartOffsetSec: [String: Double] = [:]

    public init(controller: AppDocumentController, i18n: LocalizationManager) {
        self.controller = controller
        self.i18n = i18n
    }

    private var timelineDuration: Double {
        max(10.0, controller.totalDurationSec, controller.document.timeline.clips.map(\.timelineEndSec).max() ?? 10.0)
    }

    private var trackWidth: CGFloat {
        max(680, CGFloat(timelineDuration * pixelsPerSecond))
    }

    public var body: some View {
        VStack(spacing: 0) {
            transportToolbar
            Divider()
            ScrollView(.horizontal) {
                ZStack(alignment: .topLeading) {
                    VStack(alignment: .leading, spacing: 6) {
                        rulerView
                        layoutLane
                        clipsLane
                        zoomLane
                        annotationsLane
                        audioTracksLane
                    }
                    .padding(.vertical, 8)
                    .padding(.horizontal, 10)
                    .frame(width: trackWidth, alignment: .leading)
                    .contentShape(Rectangle())
                    .onTapGesture {
                        controller.selection = nil
                    }

                    playheadLine
                }
            }
        }
    }

    private var transportToolbar: some View {
        HStack(spacing: 8) {
            Button {
                controller.togglePlay()
            } label: {
                Image(systemName: controller.playing ? "pause.fill" : "play.fill")
                    .frame(width: 22)
            }
            .buttonStyle(.borderedProminent)
            .tint(Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0))
            .keyboardShortcut(.space, modifiers: [])

            Button {
                controller.loopEnabled.toggle()
            } label: {
                Image(systemName: "repeat")
                    .foregroundStyle(controller.loopEnabled ? Color.green : .primary)
            }
            .buttonStyle(.bordered)

            Button {
                controller.muteRecording.toggle()
                controller.refreshAudioMix()
            } label: {
                Image(systemName: controller.muteRecording ? "speaker.slash.fill" : "speaker.wave.2.fill")
                    .foregroundStyle(controller.muteRecording ? Color.red : .primary)
            }
            .buttonStyle(.bordered)
            .help("Mute Recording Audio")

            Text("\(formatTimecode(controller.timelineSec)) / \(formatTimecode(timelineDuration))")
                .font(.system(.caption, design: .monospaced))

            if let plan = controller.latestAudioPlan {
                Text(String(format: "%.1fx · Audio %.0f%%", plan.playbackRate, plan.primaryGain * 100))
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }

            Spacer()

            Button("Split") {
                controller.splitClip(atTimelineSec: controller.timelineSec)
            }
            .keyboardShortcut("b", modifiers: .command)
            .buttonStyle(.bordered)
            .controlSize(.small)

            Button("+ Trim") {
                controller.addTrimRange(startSec: controller.timelineSec, endSec: controller.timelineSec + 1.0)
            }
            .buttonStyle(.bordered)
            .controlSize(.small)

            Button("Mute 2s") {
                controller.toggleMuteRecordingRange()
            }
            .buttonStyle(.bordered)
            .controlSize(.small)

            Button("+ Zoom") { controller.addZoomRegion() }
                .buttonStyle(.bordered)
                .controlSize(.small)
            Button("+ Text") { controller.addAnnotation(type: .text) }
                .buttonStyle(.bordered)
                .controlSize(.small)
            Button("+ Blur") { controller.addAnnotation(type: .blur) }
                .buttonStyle(.bordered)
                .controlSize(.small)
            Button("+ Voiceover") {
                controller.addAudioTrack(kind: .voiceover, label: "Voiceover", path: "/tmp/voiceover.wav")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)

            if controller.selection != nil {
                Button(role: .destructive) {
                    controller.deleteSelectedElement()
                } label: {
                    Image(systemName: "trash")
                }
                .keyboardShortcut(.delete, modifiers: [])
                .buttonStyle(.bordered)
                .controlSize(.small)
            }

            HStack(spacing: 4) {
                Image(systemName: "magnifyingglass")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                Slider(value: $pixelsPerSecond, in: 16...120)
                    .frame(width: 90)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
    }

    private var rulerView: some View {
        let step = pixelsPerSecond > 60 ? 1 : 2
        let count = Int(timelineDuration) / step + 1
        return ZStack(alignment: .leading) {
            Rectangle()
                .fill(Color.secondary.opacity(0.08))
                .frame(height: 22)
            ForEach(0..<count, id: \.self) { i in
                let sec = Double(i * step)
                Text(formatTimecode(sec))
                    .font(.system(size: 10, design: .monospaced))
                    .foregroundStyle(.secondary)
                    .offset(x: CGFloat(sec * pixelsPerSecond) + 2)
            }
        }
        .frame(height: 22)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { val in
                    let raw = Double(val.location.x / CGFloat(pixelsPerSecond))
                    let sec = i18n.isRTL ? max(0, timelineDuration - raw) : max(0, raw)
                    controller.seek(to: sec)
                }
        )
    }

    private var layoutLane: some View {
        let regions = controller.document.layoutRegions ?? []
        return laneContainer(title: "Layout", color: .purple, height: 24) {
            ForEach(regions) { region in
                let x = CGFloat((region.startMs / 1000.0) * pixelsPerSecond)
                let w = max(24, CGFloat(((region.endMs - region.startMs) / 1000.0) * pixelsPerSecond))
                pillView(
                    title: region.preset.rawValue,
                    color: .purple,
                    selected: controller.selection == .layoutRegion(id: region.id),
                    width: w,
                    height: 20
                )
                .offset(x: x)
                .onTapGesture {
                    controller.selection = .layoutRegion(id: region.id)
                }
            }
        }
    }

    private var clipsLane: some View {
        laneContainer(title: "Clips", color: .green, height: 34) {
            ForEach(controller.document.timeline.clips) { clip in
                let x = CGFloat(clip.timelineStartSec * pixelsPerSecond)
                let w = max(28, CGFloat((clip.timelineEndSec - clip.timelineStartSec) * pixelsPerSecond))
                pillView(
                    title: clip.reason.isEmpty ? clip.id : clip.reason,
                    color: Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0),
                    selected: controller.selection == .clip(id: clip.id),
                    width: w,
                    height: 30
                )
                .offset(x: x)
                .onTapGesture {
                    controller.selection = .clip(id: clip.id)
                }
            }
            ForEach(controller.document.timeline.trimRanges) { trim in
                let x = CGFloat(trim.startSec * pixelsPerSecond)
                let w = max(18, CGFloat((trim.endSec - trim.startSec) * pixelsPerSecond))
                HStack(spacing: 0) {
                    // Left trim handle
                    Rectangle()
                        .fill(Color.white.opacity(0.65))
                        .frame(width: 4, height: 30)
                        .gesture(
                            DragGesture()
                                .onChanged { val in
                                    let deltaSec = Double(val.translation.width / CGFloat(pixelsPerSecond))
                                    controller.resizeTrimRange(
                                        id: trim.id,
                                        newStartSec: max(0, trim.startSec + deltaSec),
                                        newEndSec: trim.endSec
                                    )
                                }
                        )

                    Text("Cut")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.white)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)

                    // Right trim handle
                    Rectangle()
                        .fill(Color.white.opacity(0.65))
                        .frame(width: 4, height: 30)
                        .gesture(
                            DragGesture()
                                .onChanged { val in
                                    let deltaSec = Double(val.translation.width / CGFloat(pixelsPerSecond))
                                    controller.resizeTrimRange(
                                        id: trim.id,
                                        newStartSec: trim.startSec,
                                        newEndSec: max(trim.startSec + 0.1, trim.endSec + deltaSec)
                                    )
                                }
                        )
                }
                .frame(width: w, height: 30)
                .background(Color.red.opacity(controller.selection == .trim(id: trim.id) ? 0.95 : 0.75), in: RoundedRectangle(cornerRadius: 6))
                .offset(x: x)
                .onTapGesture {
                    controller.selection = .trim(id: trim.id)
                }
            }
        }
    }

    private var zoomLane: some View {
        laneContainer(title: "Zoom", color: .blue, height: 28) {
            ForEach(controller.document.zoomRanges) { zoom in
                let x = CGFloat((zoom.startMs / 1000.0) * pixelsPerSecond)
                let w = max(24, CGFloat(((zoom.endMs - zoom.startMs) / 1000.0) * pixelsPerSecond))
                pillView(
                    title: String(format: "%.2fx", zoom.effectiveScale),
                    color: .blue,
                    selected: controller.selection == .zoom(id: zoom.id),
                    width: w,
                    height: 24
                )
                .offset(x: x)
                .onTapGesture {
                    controller.selection = .zoom(id: zoom.id)
                }
                .gesture(
                    DragGesture()
                        .onChanged { val in
                            let baseSec = dragStartOffsetSec[zoom.id] ?? (zoom.startMs / 1000.0)
                            if dragStartOffsetSec[zoom.id] == nil {
                                dragStartOffsetSec[zoom.id] = baseSec
                            }
                            let nextSec = max(0, baseSec + Double(val.translation.width / CGFloat(pixelsPerSecond)))
                            controller.moveZoomRegion(id: zoom.id, newStartMs: nextSec * 1000.0)
                            controller.selection = .zoom(id: zoom.id)
                        }
                        .onEnded { _ in
                            dragStartOffsetSec.removeValue(forKey: zoom.id)
                        }
                )
            }
        }
    }

    private var annotationsLane: some View {
        laneContainer(title: "Annot", color: .yellow, height: 26) {
            ForEach(controller.document.annotations) { ann in
                let x = CGFloat((ann.startMs / 1000.0) * pixelsPerSecond)
                let w = max(24, CGFloat(((ann.endMs - ann.startMs) / 1000.0) * pixelsPerSecond))
                pillView(
                    title: ann.textContent ?? ann.type.rawValue.capitalized,
                    color: .orange,
                    selected: controller.selection == .annotation(id: ann.id),
                    width: w,
                    height: 22
                )
                .offset(x: x)
                .onTapGesture {
                    controller.selection = .annotation(id: ann.id)
                }
                .gesture(
                    DragGesture()
                        .onChanged { val in
                            let baseSec = dragStartOffsetSec[ann.id] ?? (ann.startMs / 1000.0)
                            if dragStartOffsetSec[ann.id] == nil {
                                dragStartOffsetSec[ann.id] = baseSec
                            }
                            let nextSec = max(0, baseSec + Double(val.translation.width / CGFloat(pixelsPerSecond)))
                            controller.moveAnnotationRegion(id: ann.id, newStartMs: nextSec * 1000.0)
                            controller.selection = .annotation(id: ann.id)
                        }
                        .onEnded { _ in
                            dragStartOffsetSec.removeValue(forKey: ann.id)
                        }
                )
            }
        }
    }

    private var audioTracksLane: some View {
        laneContainer(title: "Audio", color: .teal, height: 28) {
            ForEach(controller.document.audioTracks) { track in
                let x = CGFloat((track.startMs / 1000.0) * pixelsPerSecond)
                let w = max(28, CGFloat(((track.endMs - track.startMs) / 1000.0) * pixelsPerSecond))
                pillView(
                    title: "\(track.label) (\(Int(track.gainDb))dB)",
                    color: track.muted ? .gray : .teal,
                    selected: controller.selection == .audioTrack(id: track.id),
                    width: w,
                    height: 24
                )
                .offset(x: x)
                .onTapGesture {
                    controller.selection = .audioTrack(id: track.id)
                }
            }
        }
    }

    private func laneContainer<Content: View>(
        title: String,
        color: Color,
        height: CGFloat,
        @ViewBuilder content: () -> Content
    ) -> some View {
        ZStack(alignment: .leading) {
            RoundedRectangle(cornerRadius: 6)
                .fill(color.opacity(0.08))
                .frame(height: height)
            content()
            Text(title)
                .font(.caption2.weight(.semibold))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 6)
                .padding(.vertical, 2)
                .background(.ultraThinMaterial, in: Capsule())
                .padding(.leading, 4)
                .allowsHitTesting(false)
        }
    }

    private func pillView(title: String, color: Color, selected: Bool, width: CGFloat, height: CGFloat) -> some View {
        Text(title)
            .font(.caption2.weight(.semibold))
            .foregroundStyle(.white)
            .lineLimit(1)
            .padding(.horizontal, 8)
            .frame(width: width, height: height, alignment: .leading)
            .background(color.opacity(selected ? 0.95 : 0.72), in: RoundedRectangle(cornerRadius: 6))
            .overlay(
                RoundedRectangle(cornerRadius: 6)
                    .stroke(selected ? Color.white : Color.white.opacity(0.18), lineWidth: selected ? 2 : 1)
            )
    }

    private var playheadLine: some View {
        let x = CGFloat(controller.timelineSec * pixelsPerSecond) + 10
        return Rectangle()
            .fill(Color(red: 0x6c / 255.0, green: 0x55 / 255.0, blue: 0xff / 255.0))
            .frame(width: 2, height: 186)
            .offset(x: x)
            .allowsHitTesting(false)
    }

    private func formatTimecode(_ sec: Double) -> String {
        let s = max(0, Int(sec.rounded(.down)))
        return String(format: "%02d:%02d", s / 60, s % 60)
    }
}

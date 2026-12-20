import AppKit
import AVFoundation
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers

/// Pure responsive geometry solver for `V4TimelineView`'s `48px` transport toolbar so
/// left edit tools, centered Play + timecode, and right zoom controls NEVER overlap or clip
/// across `960pt`..`1920pt` (including voiceover recording chip, Eraser, and FR labels).
public struct TimelineToolbarLayout: Equatable, Sendable {
    public let viewportWidth: CGFloat
    public let isCompact: Bool
    public let showShortcutHints: Bool
    public let showAutoEnhanceNotice: Bool
    public let showVoiceoverStopLabel: Bool
    public let useBalancedHStack: Bool
    public let horizontalPadding: CGFloat
    public let toolButtonSize: CGFloat
    public let toolSpacing: CGFloat
    public let dividerPadding: CGFloat
    public let zoomSliderWidth: CGFloat
    public let zoomSpacing: CGFloat
    public let estimatedLeftEndX: CGFloat
    public let estimatedCenterMinX: CGFloat
    public let estimatedCenterMaxX: CGFloat
    public let estimatedRightStartX: CGFloat

    public static func compute(
        viewportWidth: CGFloat,
        isRecordingVoiceover: Bool,
        hasAutoEnhanceNotice: Bool,
        hasEditRegions: Bool,
        isFrench: Bool
    ) -> TimelineToolbarLayout {
        let w = max(640, viewportWidth)
        let isCompact = w < 1100
        let showShortcutHints = w >= 1260
        let showAutoEnhanceNotice = hasAutoEnhanceNotice && w >= 1240 && !isRecordingVoiceover
        let showVoiceoverStopLabel = w >= 1120

        let pad: CGFloat = isCompact ? 10 : 18
        let btn: CGFloat = isCompact ? 26 : 30
        let spacing: CGFloat = isCompact ? 2 : 4
        let divPad: CGFloat = isCompact ? 2 : 4
        let zoomSliderW: CGFloat = isCompact ? 50 : 68
        let zoomSpacing: CGFloat = isCompact ? 4 : 5

        // Left: Wand + Div + 8 edit tools (Trim, Split, Annotation, Audio, Speed, Zoom, AutoFocus, Layout) + optional (Div + Eraser)
        let buttonCount: CGFloat = hasEditRegions ? 10 : 9
        let dividerCount: CGFloat = hasEditRegions ? 2 : 1
        let voiceoverChipW: CGFloat = isRecordingVoiceover
            ? (showVoiceoverStopLabel ? 136 : 92) + spacing
            : 0
        let noticeW: CGFloat = showAutoEnhanceNotice ? 116 : 0
        let leftW = pad
            + buttonCount * btn
            + dividerCount * (1 + divPad * 2)
            + (buttonCount + dividerCount - 1) * spacing
            + voiceoverChipW
            + noticeW

        // Right: optional hints + zoom controls (-, slider, +, 1.0×, Fit)
        let hintsW: CGFloat = showShortcutHints ? (isFrench ? 226 : 204) + 10 : 0
        let fitW: CGFloat = isFrench ? 56 : 36
        let zoomW: CGFloat = 22 + zoomSliderW + 22 + 34 + fitW + zoomSpacing * 4
        let rightW = hintsW + zoomW + pad

        let centerW: CGFloat = 156
        let centerMinX = (w - centerW) * 0.5
        let centerMaxX = centerMinX + centerW
        let rightStartX = w - rightW

        let useBalancedHStack = (leftW + 8 > centerMinX) || (rightStartX < centerMaxX + 8)
        let resolvedCenterMin: CGFloat
        let resolvedCenterMax: CGFloat
        if useBalancedHStack {
            let freeMiddle = max(0, w - leftW - rightW - centerW)
            resolvedCenterMin = leftW + freeMiddle * 0.5
            resolvedCenterMax = resolvedCenterMin + centerW
        } else {
            resolvedCenterMin = centerMinX
            resolvedCenterMax = centerMaxX
        }

        return TimelineToolbarLayout(
            viewportWidth: w,
            isCompact: isCompact,
            showShortcutHints: showShortcutHints,
            showAutoEnhanceNotice: showAutoEnhanceNotice,
            showVoiceoverStopLabel: showVoiceoverStopLabel,
            useBalancedHStack: useBalancedHStack,
            horizontalPadding: pad,
            toolButtonSize: btn,
            toolSpacing: spacing,
            dividerPadding: divPad,
            zoomSliderWidth: zoomSliderW,
            zoomSpacing: zoomSpacing,
            estimatedLeftEndX: leftW,
            estimatedCenterMinX: resolvedCenterMin,
            estimatedCenterMaxX: resolvedCenterMax,
            estimatedRightStartX: rightStartX
        )
    }
}

/// Exact v2.5.0 Timeline (`y=506..898`, `h=392` in Edit mode, `h=188` in Media mode):
/// - `48px` toolbar (`Wand2 | Scissors, MessageSquare, AudioLines, Clock, ZoomIn, Crosshair, PanelsTopLeft | Eraser`,
///   centered `34x34` circular Play/Pause + `0:00.0 / 0:12.0`, right interactive zoom `- / slider / + / Fit` + shortcut hints)
/// - `36px` ruler (`0:00`..`0:12` with `MIN_LABEL_GAP_PX=76`, 5 minor subdivisions, `#6c55ff` pentagon map-pin playhead)
/// - Bottom-anchored lanes (`x=22..1417`, `usableWidth=1396px`) with candy gradient pills, dark `#0b1220` ink,
///   annotations, speed, trim, zoom (with ease trails), camera layout, audio/voiceover, `66px` emerald clip cards,
///   and `14px` interactive bottom pan/zoom navigator scrollbar.
public struct V4TimelineView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var onEditClip: (String) -> Void

    @StateObject private var voiceoverRecorder = TimelineVoiceoverRecorder()

    @State private var viewport = TimelineViewportMath()
    @State private var pinchStartZoom: Double?
    @State private var navDragStart: TimelineViewportMath?
    @State private var viewportWidth: CGFloat = 1438
    @State private var showAutoEnhancePopover: Bool = false
    @State private var showAddAudioPopover: Bool = false
    @State private var showLayoutPopover: Bool = false
    @State private var autoEnhanceNotice: String?
    @State private var cuts: [TrimPill] = []
    @State private var pillDrag: TimelinePillDragState?
    @State private var draggedClip: String?
    @State private var clipShift: CGFloat = 0
    @State private var clipDidDrag: Bool = false
    @State private var lastClipTap: (id: String, time: Date)?
    @State private var canSplitAtPlayhead: Bool = false
    @State private var hasActiveLayoutAtPlayhead: Bool = false
    @State private var hasSyncedPlayheadFlags: Bool = false

    private static let timelineCoordSpace = "V4TimelineViewportSpace"

    private var trackInsetLeft: CGFloat {
        if #available(macOS 26, *) {
            return 24
        }
        return 22
    }

    private var trackInsetRight: CGFloat {
        if #available(macOS 26, *) {
            return 24
        }
        return 20
    }

    private func navigatorBottomPadding(isCompact: Bool) -> CGFloat {
        if #available(macOS 26, *) {
            return isCompact ? 10 : 12
        }
        return isCompact ? 6 : 8
    }

    private var mediaClipsBottomPadding: CGFloat {
        if #available(macOS 26, *) {
            return 16
        }
        return 10
    }

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        onEditClip: @escaping (String) -> Void = { _ in }
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.onEditClip = onEditClip
    }

    private var timelineDuration: Double {
        max(1.0, controller.totalDurationSec, controller.document.timeline.clips.map(\.timelineEndSec).max() ?? 12.0)
    }

    private var usableTrackWidth: CGFloat {
        max(400, viewportWidth - trackInsetLeft - trackInsetRight)
    }

    private var activeZoomMultiplier: Double {
        controller.mode == .edit ? viewport.zoomMultiplier : 1.0
    }

    private var activeScrollOffsetFrac: Double {
        controller.mode == .edit ? viewport.scrollOffsetFrac : 0.0
    }

    private var pixelsPerSecond: Double {
        (Double(usableTrackWidth) / max(1.0, timelineDuration)) * activeZoomMultiplier
    }

    private var scrollOffsetSec: Double {
        activeScrollOffsetFrac * timelineDuration
    }

    private var scrollOffsetPx: CGFloat {
        CGFloat(scrollOffsetSec * pixelsPerSecond)
    }

    private var visibleDurationSec: Double {
        timelineDuration / max(1.0, activeZoomMultiplier)
    }

    private func trackX(forSec sec: Double) -> CGFloat {
        CGFloat(sec * pixelsPerSecond) - scrollOffsetPx
    }

    private func playheadViewportAnchorFrac() -> Double {
        let playheadFrac = max(0.0, min(1.0, controller.timelineSec / max(0.001, timelineDuration)))
        if playheadFrac >= viewport.scrollOffsetFrac && playheadFrac <= viewport.visibleEndFrac {
            return max(0.0, min(1.0, (playheadFrac - viewport.scrollOffsetFrac) / max(1e-6, viewport.visibleFraction)))
        }
        return 0.5
    }

    private var activeLayoutRegionAtPlayhead: LayoutRegionModel? {
        let ms = controller.timelineSec * 1000.0
        return (controller.document.layoutRegions ?? []).first { ms >= $0.startMs && ms <= $0.endMs }
    }

    private var canSplitClipAtPlayhead: Bool {
        let t = controller.timelineSec
        return controller.document.timeline.clips.contains {
            t > $0.timelineStartSec + 0.05 && t < $0.timelineEndSec - 0.05
        }
    }

    private var hasEditRegions: Bool {
        !controller.document.zoomRanges.isEmpty
            || !controller.document.annotations.isEmpty
            || !controller.document.timeline.trimRanges.isEmpty
            || !controller.document.timeline.speedRanges.isEmpty
            || !(controller.document.layoutRegions ?? []).isEmpty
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
                let isCompact = geo.size.height < 312
                let laneH: CGFloat = isCompact ? 22 : 24
                let audioH: CGFloat = isCompact ? 24 : 28
                let clipH: CGFloat = isCompact ? 54 : 66

                ZStack(alignment: .topLeading) {
                    if controller.mode == .edit {
                        Color.clear
                            .contentShape(Rectangle())
                            .osDefaultCursor()
                            .gesture(timelineScrubGesture(clearSelection: true))
                    }

                    VStack(alignment: .leading, spacing: 0) {
                        rulerView(palette: p)

                        if controller.mode == .edit {
                            let navBottomPad = navigatorBottomPadding(isCompact: isCompact)
                            let laneBottomPad: CGFloat = isCompact ? 8 : 12
                            let naturalEditLanesH = laneH * 5 + audioH + 19 + clipH
                            let availableEditLanesH = geo.size.height - 36 - 4 - laneBottomPad - 14 - navBottomPad

                            if availableEditLanesH < naturalEditLanesH {
                                ScrollView(.vertical, showsIndicators: true) {
                                    editLanesStack(laneH: laneH, audioH: audioH, clipH: clipH, palette: p)
                                        .padding(.top, 4)
                                        .padding(.bottom, laneBottomPad)
                                        .frame(width: geo.size.width, alignment: .leading)
                                }
                                .modifier(TimelineBottomAnchoredScrollModifier())
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                            } else {
                                Spacer(minLength: 4)
                                editLanesStack(laneH: laneH, audioH: audioH, clipH: clipH, palette: p)
                                    .padding(.bottom, laneBottomPad)
                            }

                            navigatorBar(palette: p)
                                .padding(.leading, trackInsetLeft)
                                .padding(.bottom, navBottomPad)
                        } else {
                            Spacer(minLength: 4)
                            ZStack(alignment: .topLeading) {
                                Color.clear
                                    .contentShape(Rectangle())
                                    .osDefaultCursor()
                                    .onTapGesture {
                                        resignTextFocus()
                                        controller.selection = nil
                                    }
                                clipsLane(height: clipH, palette: p)
                                    .frame(width: usableTrackWidth, alignment: .leading)
                                    .clipped()
                                    .padding(.leading, trackInsetLeft)
                            }
                            .frame(width: geo.size.width, height: clipH, alignment: .leading)
                            .padding(.bottom, mediaClipsBottomPadding)
                        }
                    }
                    .frame(width: geo.size.width, height: geo.size.height, alignment: .bottomLeading)

                    // Violet #6c55ff map-pin playhead + vertical needle (Edit mode)
                    // Isolated to `PlaybackClockStore` + `TimelinePlayheadClock` so 60–120 Hz ticks
                    // and pointer drags never re-diff the 6 lanes (`MAC-P0-1`).
                    if controller.mode == .edit {
                        TimelinePlayheadOverlayView(
                            clock: controller.clockStore,
                            playheadClock: controller.playheadClock,
                            pixelsPerSecond: pixelsPerSecond,
                            scrollOffsetPx: scrollOffsetPx,
                            trackInsetLeft: trackInsetLeft,
                            usableTrackWidth: usableTrackWidth,
                            lineHeight: max(24, geo.size.height - 28),
                            color: p.playhead
                        )
                    }
                }
                .coordinateSpace(name: Self.timelineCoordSpace)
                .background(
                    TimelineScrollEventCaptureView(
                        enabled: controller.mode == .edit,
                        trackInsetLeft: trackInsetLeft,
                        usableTrackWidth: usableTrackWidth,
                        onZoomDelta: { delta, anchor in
                            viewport.setZoom(viewport.zoomMultiplier * exp(delta), anchorViewportFrac: anchor)
                        },
                        onPanPixels: { deltaPx in
                            guard viewport.zoomMultiplier > 1.001 else { return false }
                            viewport.panByPixels(deltaPx, trackWidth: usableTrackWidth)
                            return true
                        }
                    )
                )
                .simultaneousGesture(
                    MagnificationGesture()
                        .onChanged { scale in
                            guard controller.mode == .edit else { return }
                            let base = pinchStartZoom ?? viewport.zoomMultiplier
                            if pinchStartZoom == nil { pinchStartZoom = base }
                            viewport.setZoom(base * Double(scale), anchorViewportFrac: playheadViewportAnchorFrac())
                        }
                        .onEnded { _ in
                            pinchStartZoom = nil
                        }
                )
                .onAppear { viewportWidth = max(640, geo.size.width) }
                .onChange(of: geo.size.width) { newW in viewportWidth = max(640, newW) }
            }
        }
        .background(p.surface)
        .onAppear {
            syncPlayheadBoundaryFlags(at: controller.timelineSec)
        }
        .onChange(of: controller.document) { _ in
            syncPlayheadBoundaryFlags(at: controller.timelineSec)
        }
        .onReceive(controller.clockStore.$timelineSec) { newSec in
            if !controller.isScrubbing {
                syncPlayheadBoundaryFlags(at: newSec)
            }
            if controller.playing && viewport.zoomMultiplier > 1.001 {
                let frac = newSec / max(0.001, timelineDuration)
                viewport.revealTimeFractionIfOutside(frac)
            }
        }
        .onDisappear {
            controller.playheadClock.activeLocalX = nil
            if controller.isScrubbing {
                controller.isScrubbing = false
            }
            if voiceoverRecorder.isRecording {
                voiceoverRecorder.cancelRecording()
            }
        }
    }

    private func syncPlayheadBoundaryFlags(at sec: Double) {
        let nextCanSplit = controller.document.timeline.clips.contains {
            sec > $0.timelineStartSec + 0.05 && sec < $0.timelineEndSec - 0.05
        }
        if canSplitAtPlayhead != nextCanSplit {
            canSplitAtPlayhead = nextCanSplit
        }
        let ms = sec * 1000.0
        let nextHasLayout = (controller.document.layoutRegions ?? []).contains {
            ms >= $0.startMs && ms <= $0.endMs
        }
        if hasActiveLayoutAtPlayhead != nextHasLayout {
            hasActiveLayoutAtPlayhead = nextHasLayout
        }
        if !hasSyncedPlayheadFlags {
            hasSyncedPlayheadFlags = true
        }
    }

    static func scrubTimeSec(
        viewportX: CGFloat,
        trackInsetLeft: CGFloat,
        scrollOffsetPx: CGFloat,
        pixelsPerSecond: Double,
        timelineDuration: Double,
        isRTL: Bool = false
    ) -> Double {
        let contentX = (viewportX - trackInsetLeft) + scrollOffsetPx
        let raw = Double(contentX / CGFloat(max(1.0, pixelsPerSecond)))
        return isRTL
            ? max(0, min(timelineDuration, timelineDuration - raw))
            : max(0, min(timelineDuration, raw))
    }

    static func scrubOverlayLocalX(
        timeSec: Double,
        scrollOffsetPx: CGFloat,
        pixelsPerSecond: Double
    ) -> CGFloat {
        CGFloat(timeSec * max(1.0, pixelsPerSecond)) - scrollOffsetPx
    }

    private func scrubTimeline(atViewportX x: CGFloat, clearSelection: Bool) {
        let wasScrubbing = controller.isScrubbing
        if !wasScrubbing {
            resignTextFocus()
            if clearSelection {
                controller.selection = nil
            }
        }
        let sec = Self.scrubTimeSec(
            viewportX: x,
            trackInsetLeft: trackInsetLeft,
            scrollOffsetPx: scrollOffsetPx,
            pixelsPerSecond: pixelsPerSecond,
            timelineDuration: timelineDuration,
            isRTL: i18n.isRTL
        )
        let nextLocalX = Self.scrubOverlayLocalX(
            timeSec: sec,
            scrollOffsetPx: scrollOffsetPx,
            pixelsPerSecond: pixelsPerSecond
        )
        if controller.playheadClock.activeLocalX != nextLocalX {
            controller.playheadClock.activeLocalX = nextLocalX
        }
        if !wasScrubbing {
            controller.isScrubbing = true
        }
        controller.seek(to: sec)
    }

    private func timelineScrubGesture(clearSelection: Bool) -> some Gesture {
        DragGesture(minimumDistance: 0, coordinateSpace: .named(Self.timelineCoordSpace))
            .onChanged { val in
                scrubTimeline(atViewportX: val.location.x, clearSelection: clearSelection)
            }
            .onEnded { _ in
                controller.playheadClock.activeLocalX = nil
                controller.isScrubbing = false
                syncPlayheadBoundaryFlags(at: controller.timelineSec)
            }
    }

    private func editLanesStack(
        laneH: CGFloat,
        audioH: CGFloat,
        clipH: CGFloat,
        palette p: ResolvedThemePalette
    ) -> some View {
        ZStack(alignment: .topLeading) {
            Color.clear
                .contentShape(Rectangle())
                .osDefaultCursor()
                .gesture(timelineScrubGesture(clearSelection: true))

            VStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: 3) {
                    annotationsLane(height: laneH, palette: p)
                    speedLane(height: laneH, palette: p)
                    trimLane(height: laneH, palette: p)
                    zoomLane(height: laneH, palette: p)
                    layoutLane(height: laneH, palette: p)
                    audioTracksLane(height: audioH, palette: p)
                }
                .padding(.bottom, 4)
                clipsLane(height: clipH, palette: p)
            }
            .frame(width: usableTrackWidth, alignment: .leading)
            .clipped()
            .padding(.leading, trackInsetLeft)
        }
        .frame(width: viewportWidth, alignment: .leading)
    }

    // MARK: - Toolbar (`h=48px`, `y=507..554`)

    @ViewBuilder
    private func transportToolbar(palette p: ResolvedThemePalette) -> some View {
        let fr = i18n.currentLocale.hasPrefix("fr")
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
            let tbLayout = TimelineToolbarLayout.compute(
                viewportWidth: viewportWidth,
                isRecordingVoiceover: voiceoverRecorder.isRecording,
                hasAutoEnhanceNotice: autoEnhanceNotice != nil,
                hasEditRegions: hasEditRegions,
                isFrench: fr
            )
            Group {
                if tbLayout.useBalancedHStack {
                    HStack(spacing: 6) {
                        toolbarLeftTools(layout: tbLayout, palette: p, isFrench: fr)
                        Spacer(minLength: 4)
                        toolbarCenterTransport(palette: p, isFrench: fr)
                        Spacer(minLength: 4)
                        toolbarRightZoom(layout: tbLayout, palette: p, isFrench: fr)
                    }
                    .padding(.horizontal, tbLayout.horizontalPadding)
                } else {
                    ZStack {
                        toolbarCenterTransport(palette: p, isFrench: fr)
                        HStack(spacing: 0) {
                            toolbarLeftTools(layout: tbLayout, palette: p, isFrench: fr)
                            Spacer(minLength: 8)
                            toolbarRightZoom(layout: tbLayout, palette: p, isFrench: fr)
                        }
                        .padding(.horizontal, tbLayout.horizontalPadding)
                    }
                }
            }
            .frame(height: 48)
            .osDefaultCursor()
        }
    }

    private func toolbarCenterTransport(palette p: ResolvedThemePalette, isFrench fr: Bool) -> some View {
        // Truly centered Play/Pause (`34x34`) + Timecode readout (`0:00.0 / 0:12.0`)
        HStack(spacing: 10) {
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
            .buttonStyle(.osPlain)
            .keyboardShortcut(.space, modifiers: [])
            .help(osNative: controller.playing ? (fr ? "Pause (Espace)" : "Pause (Space)") : (fr ? "Lire (Espace)" : "Play (Space)"))

            TimelineTimecodeReadoutView(
                controller: controller,
                clock: controller.clockStore,
                timelineDuration: timelineDuration,
                palette: p
            )
        }
    }

    private func toolbarLeftTools(
        layout tbLayout: TimelineToolbarLayout,
        palette p: ResolvedThemePalette,
        isFrench fr: Bool
    ) -> some View {
        let btnSize = tbLayout.toolButtonSize
        let canSplit = hasSyncedPlayheadFlags ? canSplitAtPlayhead : canSplitClipAtPlayhead
        return HStack(spacing: tbLayout.toolSpacing) {
            // 1. Auto-enhance (`wand-2`)
            Button {
                resignTextFocus()
                showAutoEnhancePopover.toggle()
            } label: {
                LucideIconView("wand-2", size: 15, strokeWidth: 2.0, fallback: "wand.and.stars")
                    .foregroundStyle(showAutoEnhancePopover ? p.brand : p.muted)
                    .frame(width: btnSize, height: btnSize)
                    .background(showAutoEnhancePopover ? p.accentSoft : Color.clear, in: RoundedRectangle(cornerRadius: 8))
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("timeline.autoEnhance"))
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
                    .buttonStyle(.osPlain)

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
                    .buttonStyle(.osPlain)
                }
                .padding(12)
                .frame(width: 210)
                .openScreenNativePopoverBackground(solidFill: p.surface1)
            }

            Rectangle().fill(p.border).frame(width: 1, height: 18).padding(.horizontal, tbLayout.dividerPadding)

            // 2. Trim (`scissors`, T)
            toolIconButton("scissors", fallback: "scissors", size: btnSize, help: i18n.string("timeline.addTrim"), palette: p) {
                resignTextFocus()
                controller.addTrimRange(startSec: controller.timelineSec, endSec: controller.timelineSec + 1.0)
            }
            // 3. Split clip at playhead (`tl.split_clip`)
            toolIconButton(
                "square-split-horizontal",
                fallback: "square.split.2x1",
                size: btnSize,
                help: fr ? "Couper le clip à la tête de lecture" : "Split clip at playhead",
                palette: p
            ) {
                resignTextFocus()
                controller.splitClip(atTimelineSec: controller.timelineSec)
            }
            .disabled(!canSplit)
            .opacity(canSplit ? 1.0 : 0.45)

            // 4. Annotation (`message-square`, A)
            toolIconButton("message-square", fallback: "text.bubble", size: btnSize, help: i18n.string("timeline.addAnnotation"), palette: p) {
                resignTextFocus()
                controller.addAnnotation(type: .text)
            }
            // 5. Add audio menu (`audio-lines`, M): Import Audio File + Record Voiceover
            Button {
                resignTextFocus()
                showAddAudioPopover.toggle()
            } label: {
                LucideIconView(
                    voiceoverRecorder.isRecording ? "mic" : "audio-lines",
                    size: 15,
                    strokeWidth: 2.0,
                    fallback: voiceoverRecorder.isRecording ? "mic.fill" : "waveform"
                )
                .foregroundStyle(
                    voiceoverRecorder.isRecording
                        ? p.danger
                        : (showAddAudioPopover ? p.brand : p.muted)
                )
                .frame(width: btnSize, height: btnSize)
                .background(
                    voiceoverRecorder.isRecording
                        ? p.dangerSoft
                        : (showAddAudioPopover ? p.accentSoft : Color.clear),
                    in: RoundedRectangle(cornerRadius: 8)
                )
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("timeline.addAudio"))
            .popover(isPresented: $showAddAudioPopover, arrowEdge: .top) {
                addAudioPopoverContent(palette: p, isFrench: fr)
            }

            // Inline Stop/Cancel chip when recording voiceover so it remains reachable if popover closes
            if voiceoverRecorder.isRecording {
                HStack(spacing: 5) {
                    Circle()
                        .fill(p.danger)
                        .frame(width: 7, height: 7)
                    Text(formatDetailedTimecode(voiceoverRecorder.elapsedSec))
                        .font(.system(size: 11, weight: .semibold, design: .monospaced))
                        .foregroundStyle(p.fgEmphasis)
                    Button {
                        _ = voiceoverRecorder.stopAndInsert(controller: controller, isFrench: fr)
                        showAddAudioPopover = false
                    } label: {
                        if tbLayout.showVoiceoverStopLabel {
                            Text(fr ? "Insérer" : "Stop")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(p.accentOn)
                                .padding(.horizontal, 7)
                                .padding(.vertical, 3)
                                .background(p.brand, in: Capsule())
                        } else {
                            Image(systemName: "stop.fill")
                                .font(.system(size: 9, weight: .bold))
                                .foregroundStyle(p.accentOn)
                                .frame(width: 20, height: 18)
                                .background(p.brand, in: Capsule())
                        }
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: fr ? "Arrêter et insérer la voix off" : "Stop & insert voiceover")
                    Button {
                        voiceoverRecorder.cancelRecording()
                    } label: {
                        Image(systemName: "xmark")
                            .font(.system(size: 10, weight: .bold))
                            .foregroundStyle(p.muted)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: fr ? "Annuler la voix off" : "Cancel voiceover")
                }
                .padding(.horizontal, 7)
                .padding(.vertical, 4)
                .background(p.dangerSoft, in: Capsule())
                .overlay(Capsule().stroke(p.danger.opacity(0.4), lineWidth: 1))
            }

            // 6. Speed (`clock`, S)
            toolIconButton("clock", fallback: "gauge.with.needle", size: btnSize, help: i18n.string("timeline.addSpeed"), palette: p) {
                resignTextFocus()
                controller.addSpeedRange(at: controller.timelineSec, durationSec: 2.0, speed: 1.5)
            }
            // 7. Zoom (`zoom-in`, Z)
            toolIconButton("zoom-in", fallback: "plus.magnifyingglass", size: btnSize, help: i18n.string("timeline.addZoom"), palette: p) {
                resignTextFocus()
                controller.addZoomRegion()
            }
            // 8. Auto-focus all zooms (`crosshair`) — live model state + Undo via controller
            let allAutoFocused = controller.allZoomsAutoFocused
            let hasZooms = !controller.document.zoomRanges.isEmpty
            toolIconButton(
                "crosshair",
                fallback: "scope",
                size: btnSize,
                tint: allAutoFocused ? p.brand : nil,
                bg: allAutoFocused ? p.accentSoft : Color.clear,
                help: i18n.string("timeline.autoFocusZooms"),
                palette: p
            ) {
                resignTextFocus()
                controller.toggleAutoFocusAllZooms()
            }
            .disabled(!hasZooms)
            .opacity(hasZooms ? 1.0 : 0.45)
            .accessibilityValue(allAutoFocused ? "On" : "Off")

            // 9. Change layout here (`panels-top-left`, C) with real preset popover
            let hasActiveLayoutAtPlayheadFlag = hasActiveLayoutAtPlayhead
            Button {
                resignTextFocus()
                showLayoutPopover.toggle()
            } label: {
                LucideIconView("panels-top-left", size: 15, strokeWidth: 2.0, fallback: "rectangle.split.2x1")
                    .foregroundStyle((showLayoutPopover || hasActiveLayoutAtPlayheadFlag) ? p.layoutPill : p.muted)
                    .frame(width: btnSize, height: btnSize)
                    .background(
                        (showLayoutPopover || hasActiveLayoutAtPlayheadFlag) ? p.layoutPill.opacity(0.16) : Color.clear,
                        in: RoundedRectangle(cornerRadius: 8)
                    )
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("timeline.changeLayout"))
            .popover(isPresented: $showLayoutPopover, arrowEdge: .top) {
                changeLayoutPopoverContent(palette: p, isFrench: fr)
            }

            if hasEditRegions {
                Rectangle().fill(p.border).frame(width: 1, height: 18).padding(.horizontal, tbLayout.dividerPadding)
                toolIconButton("eraser", fallback: "eraser", size: btnSize, help: i18n.string("timeline.clearEdits"), palette: p) {
                    resignTextFocus()
                    controller.mutate { doc in
                        doc.zoomRanges.removeAll()
                        doc.annotations.removeAll()
                        doc.timeline.trimRanges.removeAll()
                        doc.timeline.speedRanges.removeAll()
                        doc.layoutRegions?.removeAll()
                    }
                    controller.selection = nil
                }
            }

            if tbLayout.showAutoEnhanceNotice, let autoEnhanceNotice {
                Text(autoEnhanceNotice)
                    .font(.caption2)
                    .foregroundStyle(p.brand)
                    .lineLimit(1)
                    .padding(.leading, 4)
            }
        }
    }

    private func toolbarRightZoom(
        layout tbLayout: TimelineToolbarLayout,
        palette p: ResolvedThemePalette,
        isFrench fr: Bool
    ) -> some View {
        // Right pan/zoom hints (on wide windows) + interactive timeline zoom controls
        HStack(spacing: 10) {
            if tbLayout.showShortcutHints {
                HStack(spacing: 10) {
                    HStack(spacing: 4) {
                        Text("Shift+Scroll")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(p.fg2)
                        Text(i18n.string("timeline.pan"))
                            .font(.system(size: 11))
                            .foregroundStyle(p.muted)
                    }
                    HStack(spacing: 4) {
                        Text("Cmd+Scroll")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(p.fg2)
                        Text(i18n.string("timeline.zoom"))
                            .font(.system(size: 11))
                            .foregroundStyle(p.muted)
                    }
                }
            }

            timelineZoomControls(layout: tbLayout, palette: p, isFrench: fr)
        }
    }

    private func addAudioPopoverContent(palette p: ResolvedThemePalette, isFrench: Bool) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(i18n.string("timeline.addAudio"))
                .font(.caption.weight(.semibold))
                .foregroundStyle(p.muted)

            // Option 1: Import Audio File (Music / SFX)
            Button {
                showAddAudioPopover = false
                let panel = NSOpenPanel()
                panel.allowedContentTypes = [.audio]
                panel.allowsMultipleSelection = false
                if panel.runModal() == .OK, let url = panel.url {
                    Task { @MainActor in
                        do {
                            let duration = try await AVURLAsset(url: url).load(.duration)
                            let secs = duration.seconds.isFinite && duration.seconds > 0.1 ? duration.seconds : 6.0
                            controller.addAudioTrack(
                                kind: .music,
                                label: url.lastPathComponent,
                                path: url.path,
                                durationSec: secs
                            )
                        } catch {
                            controller.lastError = error.localizedDescription
                        }
                    }
                }
            } label: {
                HStack(spacing: 9) {
                    LucideIconView("music", size: 15, strokeWidth: 2.0, fallback: "music.note")
                        .foregroundStyle(p.audioPill)
                        .frame(width: 24, height: 24)
                        .background(p.audioPill.opacity(0.14), in: RoundedRectangle(cornerRadius: 6))
                    VStack(alignment: .leading, spacing: 1) {
                        Text(isFrench ? "Importer un fichier audio…" : "Import Audio File…")
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(p.fg)
                        Text(isFrench ? "Musique ou effet sonore" : "Music or sound effect")
                            .font(.system(size: 10.5))
                            .foregroundStyle(p.muted)
                    }
                    Spacer()
                }
                .padding(.vertical, 4)
                .padding(.horizontal, 6)
                .contentShape(Rectangle())
            }
            .buttonStyle(.osPlain)
            .disabled(voiceoverRecorder.isRecording)

            Divider().overlay(p.borderSoft)

            // Option 2: Record Voiceover (live AVAudioRecorder -> project folder + timeline audio region)
            if voiceoverRecorder.isRecording {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 6) {
                        Circle()
                            .fill(p.danger)
                            .frame(width: 8, height: 8)
                        Text(isFrench ? "Enregistrement voix off…" : "Recording voiceover…")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Spacer()
                        Text(formatDetailedTimecode(voiceoverRecorder.elapsedSec))
                            .font(.system(size: 11.5, weight: .semibold, design: .monospaced))
                            .foregroundStyle(p.danger)
                    }

                    // Live 12-segment mic input VU meter
                    HStack(spacing: 3) {
                        ForEach(0..<12, id: \.self) { seg in
                            let threshold = Float(seg + 1) / 12.0
                            let lit = voiceoverRecorder.inputLevel >= threshold * 0.85
                            RoundedRectangle(cornerRadius: 2)
                                .fill(lit ? (seg >= 10 ? p.danger : (seg >= 8 ? p.warn : p.brand)) : p.surface3)
                                .frame(height: 7)
                        }
                    }

                    HStack(spacing: 8) {
                        Button {
                            _ = voiceoverRecorder.stopAndInsert(controller: controller, isFrench: isFrench)
                            showAddAudioPopover = false
                        } label: {
                            HStack(spacing: 5) {
                                Image(systemName: "stop.fill")
                                    .font(.system(size: 10, weight: .bold))
                                Text(isFrench ? "Arrêter et insérer" : "Stop & Insert")
                                    .font(.system(size: 12, weight: .semibold))
                            }
                            .foregroundStyle(p.accentOn)
                            .frame(maxWidth: .infinity, minHeight: 28)
                            .background(p.brand, in: RoundedRectangle(cornerRadius: 7))
                        }
                        .buttonStyle(.osPlain)

                        Button {
                            voiceoverRecorder.cancelRecording()
                        } label: {
                            Text(isFrench ? "Annuler" : "Cancel")
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(p.fg2)
                                .padding(.horizontal, 10)
                                .frame(height: 28)
                                .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        }
                        .buttonStyle(.osPlain)
                    }
                }
                .padding(8)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
            } else if voiceoverRecorder.isRequestingPermission {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(isFrench ? "Accès au micro…" : "Requesting microphone…")
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 4)
            } else {
                Button {
                    voiceoverRecorder.startRecording(
                        controller: controller,
                        services: services,
                        isFrench: isFrench
                    )
                } label: {
                    HStack(spacing: 9) {
                        LucideIconView("mic", size: 15, strokeWidth: 2.0, fallback: "mic.fill")
                            .foregroundStyle(p.brand)
                            .frame(width: 24, height: 24)
                            .background(p.accentSoft, in: RoundedRectangle(cornerRadius: 6))
                        VStack(alignment: .leading, spacing: 1) {
                            Text(isFrench ? "Enregistrer une voix off" : "Record Voiceover")
                                .font(.system(size: 12.5, weight: .medium))
                                .foregroundStyle(p.fg)
                            Text(
                                isFrench
                                    ? "Au micro à \(formatDetailedTimecode(controller.timelineSec))"
                                    : "From mic at \(formatDetailedTimecode(controller.timelineSec))"
                            )
                            .font(.system(size: 10.5))
                            .foregroundStyle(p.muted)
                        }
                        Spacer()
                    }
                    .padding(.vertical, 4)
                    .padding(.horizontal, 6)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
            }

            if let err = voiceoverRecorder.lastError, !err.isEmpty {
                Text(err)
                    .font(.system(size: 11))
                    .foregroundStyle(p.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(12)
        .frame(width: 254)
        .openScreenNativePopoverBackground(solidFill: p.surface1)
    }

    private func changeLayoutPopoverContent(palette p: ResolvedThemePalette, isFrench: Bool) -> some View {
        let activePreset = controller.activeLayoutPreset(at: controller.timelineSec)
        let activeRegion = activeLayoutRegionAtPlayhead

        return VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(i18n.string("timeline.changeLayout"))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(p.fg2)
                Spacer()
                Text(formatDetailedTimecode(controller.timelineSec))
                    .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(p.fg)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(p.surfaceHi, in: Capsule())
            }

            VStack(spacing: 4) {
                ForEach(LayoutPresetModel.allCases, id: \.self) { preset in
                    let isCurrent = activePreset == preset
                    Button {
                        _ = controller.addOrUpdateLayoutRegion(preset: preset, at: controller.timelineSec)
                        showLayoutPopover = false
                    } label: {
                        HStack(spacing: 10) {
                            TimelineLayoutPresetGlyph(preset: preset, active: isCurrent, palette: p)
                            Text(i18n.layoutPresetLabel(preset))
                                .font(.system(size: 12.5, weight: isCurrent ? .semibold : .medium))
                                .foregroundStyle(p.fgEmphasis)
                            Spacer()
                            if isCurrent {
                                Image(systemName: "checkmark")
                                    .font(.system(size: 11, weight: .bold))
                                    .foregroundStyle(p.brand)
                            }
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                        .background(
                            isCurrent ? p.accentSoft : p.surface2.opacity(0.65),
                            in: RoundedRectangle(cornerRadius: 7)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 7)
                                .stroke(isCurrent ? p.brand.opacity(0.65) : p.borderSoft, lineWidth: 1)
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                }
            }

            if let activeRegion {
                Divider().overlay(p.border)
                Button {
                    controller.deleteLayoutRegion(id: activeRegion.id)
                    showLayoutPopover = false
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("trash-2", size: 13, strokeWidth: 2.0, fallback: "trash")
                        Text(isFrench ? "Supprimer ce changement" : "Remove layout change")
                    }
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(p.danger)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
            }
        }
        .padding(12)
        .frame(width: 248)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.borderHi, lineWidth: 1))
        .openScreenNativePopoverBackground(solidFill: p.surface1)
    }

    private func timelineZoomControls(
        layout tbLayout: TimelineToolbarLayout,
        palette p: ResolvedThemePalette,
        isFrench: Bool
    ) -> some View {
        let isZoomed = viewport.zoomMultiplier > 1.01
        let zoomBinding = Binding<Double>(
            get: { viewport.zoomMultiplier },
            set: { nextVal in
                viewport.setZoom(nextVal, anchorViewportFrac: playheadViewportAnchorFrac())
            }
        )
        return HStack(spacing: tbLayout.zoomSpacing) {
            Button {
                viewport.zoomOut(anchorViewportFrac: playheadViewportAnchorFrac())
            } label: {
                Image(systemName: "minus")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(viewport.zoomMultiplier > 1.001 ? p.fg2 : p.muted.opacity(0.45))
                    .frame(width: 22, height: 22)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 6))
            }
            .buttonStyle(.osPlain)
            .disabled(viewport.zoomMultiplier <= 1.001)
            .help(osNative: isFrench ? "Dézoomer la timeline" : "Zoom out timeline")

            V4SliderView(
                value: zoomBinding,
                range: TimelineViewportMath.minZoom...TimelineViewportMath.maxZoom,
                palette: p
            )
            .frame(width: tbLayout.zoomSliderWidth)
            .help(osNative: String(format: "%.1f×", viewport.zoomMultiplier))

            Button {
                viewport.zoomIn(anchorViewportFrac: playheadViewportAnchorFrac())
            } label: {
                Image(systemName: "plus")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(viewport.zoomMultiplier < 11.999 ? p.fg2 : p.muted.opacity(0.45))
                    .frame(width: 22, height: 22)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 6))
            }
            .buttonStyle(.osPlain)
            .disabled(viewport.zoomMultiplier >= 11.999)
            .help(osNative: isFrench ? "Zoomer la timeline" : "Zoom in timeline")

            Text(String(format: "%.1f×", viewport.zoomMultiplier))
                .font(.system(size: 11, weight: .medium, design: .monospaced))
                .foregroundStyle(isZoomed ? p.fg : p.muted)
                .frame(width: 34, alignment: .trailing)

            Button {
                viewport.fitAll()
            } label: {
                Text(isFrench ? "Ajuster" : "Fit")
                    .font(.system(size: 11, weight: .semibold))
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
                    .foregroundStyle(isZoomed ? p.brand : p.muted)
                    .padding(.horizontal, 7)
                    .frame(height: 22)
                    .background(isZoomed ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 6))
                    .overlay(
                        RoundedRectangle(cornerRadius: 6)
                            .stroke(isZoomed ? p.accentBorder : p.border, lineWidth: 0.8)
                    )
            }
            .buttonStyle(.osPlain)
            .help(osNative: isFrench ? "Ajuster la timeline (1×)" : "Fit timeline (1×)")
        }
    }

    private func toolIconButton(
        _ icon: String,
        fallback: String,
        size: CGFloat = 30,
        tint: Color? = nil,
        bg: Color = Color.clear,
        help: String,
        palette p: ResolvedThemePalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            LucideIconView(icon, size: 15, strokeWidth: 2.0, fallback: fallback)
                .foregroundStyle(tint ?? p.muted)
                .frame(width: size, height: size)
                .background(bg, in: RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.osPlain)
        .help(osNative: help)
    }

    // MARK: - Ruler (`h=36px`, `MIN_LABEL_GAP_PX=76`, 5 minor subdivisions, viewport-culled)

    private func tickStepSeconds() -> Double {
        let ladder: [Double] = [0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300]
        for step in ladder where step * pixelsPerSecond >= 76.0 {
            return step
        }
        return 60.0
    }

    private func rulerView(palette p: ResolvedThemePalette) -> some View {
        let step = tickStepSeconds()
        let visStart = max(0.0, scrollOffsetSec - step)
        let visEnd = min(timelineDuration, scrollOffsetSec + visibleDurationSec + step)
        let firstIdx = max(0, Int(floor(visStart / step)))
        let lastIdx = max(firstIdx, Int(floor(visEnd / step)))
        let minTickX = trackInsetLeft - 2
        let maxTickX = trackInsetLeft + usableTrackWidth + 2

        return Canvas { ctx, _ in
            for i in firstIdx...lastIdx {
                let sec = Double(i) * step
                if sec > timelineDuration + 0.001 { break }
                let x = trackInsetLeft + trackX(forSec: sec)

                if x >= minTickX && x <= maxTickX {
                    var majorPath = Path()
                    majorPath.move(to: CGPoint(x: x, y: 9))
                    majorPath.addLine(to: CGPoint(x: x, y: 17))
                    ctx.stroke(majorPath, with: .color(p.borderHi.opacity(0.8)), lineWidth: 1)

                    let label = Text(formatTickLabel(sec, step: step))
                        .font(.system(size: 11, weight: .regular))
                        .foregroundColor(p.muted)
                    ctx.draw(label, at: CGPoint(x: x, y: 27), anchor: .center)
                }

                // 4 minor ticks per major interval
                if sec + step <= timelineDuration + 0.001 {
                    for m in 1..<5 {
                        let mx = x + CGFloat((Double(m) / 5.0) * step * pixelsPerSecond)
                        if mx >= minTickX && mx <= maxTickX {
                            var minorPath = Path()
                            minorPath.move(to: CGPoint(x: mx, y: 9))
                            minorPath.addLine(to: CGPoint(x: mx, y: 13))
                            ctx.stroke(minorPath, with: .color(p.border.opacity(0.85)), lineWidth: 1)
                        }
                    }
                }
            }
        }
        .frame(width: viewportWidth, height: 36)
        .contentShape(Rectangle())
        .osInteractiveCursor()
        .gesture(timelineScrubGesture(clearSelection: false))
    }

    // MARK: - Bottom-Anchored Track Lanes (clipped to `usableTrackWidth`)

    private func laneBackdrop(height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        RoundedRectangle(cornerRadius: 6)
            .fill(p.fg.opacity(p.isDark ? 0.024 : 0.035))
            .frame(width: usableTrackWidth, height: height)
            .allowsHitTesting(false)
    }

    private func resolvedPillSpan(
        target: TimelinePillDragState.Target,
        startSec: Double,
        endSec: Double,
        minDurationSec: Double = 0.25
    ) -> (startSec: Double, endSec: Double) {
        TimelinePillDragState.resolvedSpan(
            drag: pillDrag,
            target: target,
            startSec: startSec,
            endSec: endSec,
            timelineDuration: timelineDuration,
            minDurationSec: minDurationSec
        )
    }

    private func selectionForDragTarget(_ target: TimelinePillDragState.Target) -> TimelineSelection? {
        switch target {
        case let .annotation(id): return .annotation(id: id)
        case let .speed(index): return .speed(index: index)
        case let .trim(index): return cuts.indices.contains(index) ? .trim(id: cuts[index].id) : nil
        case let .zoom(id): return .zoom(id: id)
        case let .layout(id): return .layoutRegion(id: id)
        case let .audio(id): return .audioTrack(id: id)
        }
    }

    private func pillBodyGesture(
        target: TimelinePillDragState.Target,
        startSec: Double,
        endSec: Double,
        minDurationSec: Double = 0.25,
        onSelect: @escaping () -> Void,
        onCommit: @escaping (Double, Double) -> Void
    ) -> some Gesture {
        DragGesture(minimumDistance: 0, coordinateSpace: .global)
            .onChanged { val in
                let dx = val.translation.width
                let moved = abs(dx) >= 3 || (pillDrag?.target == target && pillDrag?.didDrag == true)
                let deltaSec = Double(dx) / max(1.0, pixelsPerSecond)
                if pillDrag?.target != target || pillDrag?.mode != .move {
                    resignTextFocus()
                    pillDrag = TimelinePillDragState(
                        target: target,
                        mode: .move,
                        originalStartSec: startSec,
                        originalEndSec: endSec,
                        deltaSec: moved ? deltaSec : 0,
                        didDrag: moved
                    )
                } else if moved {
                    pillDrag?.didDrag = true
                    pillDrag?.deltaSec = deltaSec
                }
                onSelect()
                if moved, let sel = selectionForDragTarget(target) {
                    let live = resolvedPillSpan(
                        target: target,
                        startSec: startSec,
                        endSec: endSec,
                        minDurationSec: minDurationSec
                    )
                    controller.livePillPreview = LiveTimelineSpanPreview(
                        selection: sel,
                        startSec: live.startSec,
                        endSec: live.endSec
                    )
                }
            }
            .onEnded { _ in
                let wasDrag = pillDrag?.target == target && pillDrag?.didDrag == true
                let finalSpan = resolvedPillSpan(
                    target: target,
                    startSec: startSec,
                    endSec: endSec,
                    minDurationSec: minDurationSec
                )
                pillDrag = nil
                controller.livePillPreview = nil
                if wasDrag {
                    if abs(finalSpan.startSec - startSec) > 0.001
                        || abs(finalSpan.endSec - endSec) > 0.001 {
                        onCommit(finalSpan.startSec, finalSpan.endSec)
                    }
                } else {
                    resignTextFocus()
                    onSelect()
                }
            }
    }

    private func pillResizeHandle(
        target: TimelinePillDragState.Target,
        leading: Bool,
        startSec: Double,
        endSec: Double,
        minDurationSec: Double = 0.25,
        minStartSec: Double? = nil,
        maxEndSec: Double? = nil,
        coupledTarget: TimelinePillDragState.Target? = nil,
        coupledEdgeIsTrailing: Bool = false,
        width: CGFloat,
        height: CGFloat,
        showGripMinWidth: CGFloat = 22,
        onSelect: @escaping () -> Void,
        onCommit: @escaping (Double, Double) -> Void
    ) -> some View {
        let mode: TimelinePillDragState.Mode = leading ? .resizeLeading : .resizeTrailing
        return TimelineEdgeHandle(
            width: min(10, max(4, width * 0.28)),
            height: height,
            showGrip: width > showGripMinWidth
        )
        .highPriorityGesture(
            DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { val in
                    let deltaSec = Double(val.translation.width) / max(1.0, pixelsPerSecond)
                    if pillDrag?.target != target || pillDrag?.mode != mode {
                        resignTextFocus()
                        pillDrag = TimelinePillDragState(
                            target: target,
                            mode: mode,
                            originalStartSec: startSec,
                            originalEndSec: endSec,
                            deltaSec: deltaSec,
                            didDrag: true,
                            minStartSec: minStartSec,
                            maxEndSec: maxEndSec,
                            coupledTarget: coupledTarget,
                            coupledEdgeIsTrailing: coupledEdgeIsTrailing
                        )
                    } else {
                        pillDrag?.deltaSec = deltaSec
                    }
                    onSelect()
                    if let sel = selectionForDragTarget(target) {
                        let live = resolvedPillSpan(
                            target: target,
                            startSec: startSec,
                            endSec: endSec,
                            minDurationSec: minDurationSec
                        )
                        controller.livePillPreview = LiveTimelineSpanPreview(
                            selection: sel,
                            startSec: live.startSec,
                            endSec: live.endSec
                        )
                    }
                }
                .onEnded { _ in
                    let finalSpan = resolvedPillSpan(
                        target: target,
                        startSec: startSec,
                        endSec: endSec,
                        minDurationSec: minDurationSec
                    )
                    pillDrag = nil
                    controller.livePillPreview = nil
                    if abs(finalSpan.startSec - startSec) > 0.001
                        || abs(finalSpan.endSec - endSec) > 0.001 {
                        onCommit(finalSpan.startSec, finalSpan.endSec)
                    }
                }
        )
    }

    private func annotationsLane(height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        let fr = i18n.currentLocale.hasPrefix("fr")
        return ZStack(alignment: .leading) {
            laneBackdrop(height: height, palette: p)
            ForEach(controller.document.annotations) { ann in
                let target = TimelinePillDragState.Target.annotation(ann.id)
                let origStart = ann.startMs / 1000.0
                let origEnd = max(origStart + 0.25, ann.endMs / 1000.0)
                let span = resolvedPillSpan(target: target, startSec: origStart, endSec: origEnd)
                let x = trackX(forSec: span.startSec)
                let w = max(32, CGFloat((span.endSec - span.startSec) * pixelsPerSecond))
                let isDraggingMove = pillDrag?.target == target && pillDrag?.mode == .move && pillDrag?.didDrag == true

                candyPill(
                    icon: "message-square",
                    fallback: "text.bubble",
                    title: ann.textContent ?? ann.content,
                    topColor: Color(hex: "#fde088"),
                    bottomColor: p.annotation,
                    selected: controller.selection == .annotation(id: ann.id),
                    width: w,
                    height: height,
                    palette: p
                )
                .clipped()
                .contentShape(RoundedRectangle(cornerRadius: 7))
                .osCursor(isDraggingMove ? .grabActive : .interactive)
                .gesture(
                    pillBodyGesture(
                        target: target,
                        startSec: origStart,
                        endSec: origEnd,
                        onSelect: { controller.selection = .annotation(id: ann.id) },
                        onCommit: { newStart, newEnd in
                            controller.mutate { doc in
                                if let idx = doc.annotations.firstIndex(where: { $0.id == ann.id }) {
                                    doc.annotations[idx].startMs = newStart * 1000.0
                                    doc.annotations[idx].endMs = newEnd * 1000.0
                                }
                            }
                        }
                    )
                )
                .overlay(alignment: .leading) {
                    pillResizeHandle(
                        target: target,
                        leading: true,
                        startSec: origStart,
                        endSec: origEnd,
                        width: w,
                        height: height,
                        onSelect: { controller.selection = .annotation(id: ann.id) },
                        onCommit: { newStart, newEnd in
                            controller.mutate { doc in
                                if let idx = doc.annotations.firstIndex(where: { $0.id == ann.id }) {
                                    doc.annotations[idx].startMs = newStart * 1000.0
                                    doc.annotations[idx].endMs = newEnd * 1000.0
                                }
                            }
                        }
                    )
                }
                .overlay(alignment: .trailing) {
                    pillResizeHandle(
                        target: target,
                        leading: false,
                        startSec: origStart,
                        endSec: origEnd,
                        width: w,
                        height: height,
                        onSelect: { controller.selection = .annotation(id: ann.id) },
                        onCommit: { newStart, newEnd in
                            controller.mutate { doc in
                                if let idx = doc.annotations.firstIndex(where: { $0.id == ann.id }) {
                                    doc.annotations[idx].startMs = newStart * 1000.0
                                    doc.annotations[idx].endMs = newEnd * 1000.0
                                }
                            }
                        }
                    )
                }
                .contextMenu {
                    Button(fr ? "Supprimer l’annotation" : "Delete annotation", role: .destructive) {
                        controller.selection = .annotation(id: ann.id)
                        controller.deleteSelectedElement()
                    }
                }
                .offset(x: x)
            }
        }
        .frame(width: usableTrackWidth, height: height, alignment: .leading)
    }

    private func speedLane(height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        let fr = i18n.currentLocale.hasPrefix("fr")
        return ZStack(alignment: .leading) {
            laneBackdrop(height: height, palette: p)
            ForEach(Array(controller.document.timeline.speedRanges.enumerated()), id: \.offset) { idx, spd in
                let target = TimelinePillDragState.Target.speed(idx)
                let origStart = spd.startSec
                let origEnd = max(origStart + 0.25, spd.endSec)
                let span = resolvedPillSpan(target: target, startSec: origStart, endSec: origEnd)
                let x = trackX(forSec: span.startSec)
                let dur = max(0.1, span.endSec - span.startSec)
                let w = max(32, CGFloat(dur * pixelsPerSecond))
                let speed = spd.playbackSpeed
                let label = "\(AxcutRangeModel.speedLabel(speed)) · \(formatDetailedTimecode(dur / speed))"
                let isDraggingMove = pillDrag?.target == target && pillDrag?.mode == .move && pillDrag?.didDrag == true

                candyPill(
                    icon: "clock",
                    fallback: "clock",
                    title: label,
                    topColor: Color(hex: "#fdb880"),
                    bottomColor: p.speed,
                    selected: controller.selection == .speed(index: idx),
                    width: w,
                    height: height,
                    palette: p
                )
                .clipped()
                .contentShape(RoundedRectangle(cornerRadius: 7))
                .osCursor(isDraggingMove ? .grabActive : .interactive)
                .gesture(
                    pillBodyGesture(
                        target: target,
                        startSec: origStart,
                        endSec: origEnd,
                        onSelect: { controller.selection = .speed(index: idx) },
                        onCommit: { newStart, newEnd in
                            controller.mutate { doc in
                                if doc.timeline.speedRanges.indices.contains(idx) {
                                    doc.timeline.speedRanges[idx].startSec = newStart
                                    doc.timeline.speedRanges[idx].endSec = newEnd
                                }
                            }
                        }
                    )
                )
                .overlay(alignment: .leading) {
                    pillResizeHandle(
                        target: target,
                        leading: true,
                        startSec: origStart,
                        endSec: origEnd,
                        width: w,
                        height: height,
                        onSelect: { controller.selection = .speed(index: idx) },
                        onCommit: { newStart, newEnd in
                            controller.mutate { doc in
                                if doc.timeline.speedRanges.indices.contains(idx) {
                                    doc.timeline.speedRanges[idx].startSec = newStart
                                    doc.timeline.speedRanges[idx].endSec = newEnd
                                }
                            }
                        }
                    )
                }
                .overlay(alignment: .trailing) {
                    pillResizeHandle(
                        target: target,
                        leading: false,
                        startSec: origStart,
                        endSec: origEnd,
                        width: w,
                        height: height,
                        onSelect: { controller.selection = .speed(index: idx) },
                        onCommit: { newStart, newEnd in
                            controller.mutate { doc in
                                if doc.timeline.speedRanges.indices.contains(idx) {
                                    doc.timeline.speedRanges[idx].startSec = newStart
                                    doc.timeline.speedRanges[idx].endSec = newEnd
                                }
                            }
                        }
                    )
                }
                .contextMenu {
                    Button(fr ? "Supprimer le changement de vitesse" : "Delete speed segment", role: .destructive) {
                        controller.selection = .speed(index: idx)
                        controller.deleteSelectedElement()
                    }
                }
                .offset(x: x)
            }
        }
        .frame(width: usableTrackWidth, height: height, alignment: .leading)
    }

    private func trimLane(height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        ZStack(alignment: .leading) {
            laneBackdrop(height: height, palette: p)
            ForEach(Array(cuts.enumerated()), id: \.element.id) { index, trim in
                let target = TimelinePillDragState.Target.trim(index)
                let span = resolvedPillSpan(
                    target: target,
                    startSec: trim.startSec,
                    endSec: trim.endSec,
                    minDurationSec: 0.02
                )
                let dur = max(0.02, span.endSec - span.startSec)
                let w = max(3, CGFloat(dur * pixelsPerSecond))
                let x = trackX(forSec: span.startSec)
                let isDraggingMove = pillDrag?.target == target && pillDrag?.mode == .move && pillDrag?.didDrag == true

                candyPill(
                    icon: "scissors",
                    fallback: "scissors",
                    title: w >= 74 ? formatDetailedTimecode(dur) : "",
                    topColor: Color(hex: "#fca5a5"),
                    bottomColor: p.danger,
                    selected: controller.selection == .trim(id: trim.id),
                    width: w,
                    height: height,
                    palette: p
                )
                .clipped()
                .contentShape(Rectangle())
                .osCursor(isDraggingMove ? .grabActive : .interactive)
                .gesture(
                    pillBodyGesture(
                        target: target,
                        startSec: trim.startSec,
                        endSec: trim.endSec,
                        minDurationSec: 0.02,
                        onSelect: { controller.selection = .trim(id: trim.id) },
                        onCommit: { newStart, newEnd in
                            controller.changeTrim(index, start: newStart, end: newEnd)
                        }
                    )
                )
                .overlay(alignment: .leading) {
                    pillResizeHandle(
                        target: target,
                        leading: true,
                        startSec: trim.startSec,
                        endSec: trim.endSec,
                        minDurationSec: 0.02,
                        width: w,
                        height: height,
                        showGripMinWidth: 15,
                        onSelect: { controller.selection = .trim(id: trim.id) },
                        onCommit: { newStart, newEnd in
                            controller.changeTrim(index, start: newStart, end: newEnd)
                        }
                    )
                }
                .overlay(alignment: .trailing) {
                    pillResizeHandle(
                        target: target,
                        leading: false,
                        startSec: trim.startSec,
                        endSec: trim.endSec,
                        minDurationSec: 0.02,
                        width: w,
                        height: height,
                        showGripMinWidth: 15,
                        onSelect: { controller.selection = .trim(id: trim.id) },
                        onCommit: { newStart, newEnd in
                            controller.changeTrim(index, start: newStart, end: newEnd)
                        }
                    )
                }
                .contextMenu {
                    Button(i18n.currentLocale.hasPrefix("fr") ? "Rétablir" : "Restore cut") {
                        controller.changeTrim(index)
                    }
                }
                .help(osNative: formatDetailedTimecode(dur))
                .offset(x: x)
            }
        }
        .frame(width: usableTrackWidth, height: height, alignment: .leading)
        .onAppear { cuts = controller.projectedTrims() }
        .onChange(of: controller.document.timeline) { _ in cuts = controller.projectedTrims() }
    }

    private func zoomLane(height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        let fr = i18n.currentLocale.hasPrefix("fr")
        return ZStack(alignment: .leading) {
            laneBackdrop(height: height, palette: p)
            ForEach(controller.document.zoomRanges) { zoom in
                let target = TimelinePillDragState.Target.zoom(zoom.id)
                let origStart = zoom.startMs / 1000.0
                let origEnd = max(origStart + 0.25, zoom.endMs / 1000.0)
                let span = resolvedPillSpan(target: target, startSec: origStart, endSec: origEnd)
                let x = trackX(forSec: span.startSec)
                let w = max(32, CGFloat((span.endSec - span.startSec) * pixelsPerSecond))
                let trailW = CGFloat(1.0 * pixelsPerSecond)
                let isDraggingMove = pillDrag?.target == target && pillDrag?.mode == .move && pillDrag?.didDrag == true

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
                .offset(x: x - trailW)
                .allowsHitTesting(false)

                candyPill(
                    icon: "zoom-in",
                    fallback: "plus.magnifyingglass",
                    title: String(format: "%.2f×", zoom.effectiveScale),
                    topColor: Color(hex: "#78b3fc"),
                    bottomColor: p.zoom,
                    selected: controller.selection == .zoom(id: zoom.id),
                    width: w,
                    height: height,
                    palette: p
                )
                .clipped()
                .contentShape(RoundedRectangle(cornerRadius: 7))
                .osCursor(isDraggingMove ? .grabActive : .interactive)
                .gesture(
                    pillBodyGesture(
                        target: target,
                        startSec: origStart,
                        endSec: origEnd,
                        onSelect: { controller.selection = .zoom(id: zoom.id) },
                        onCommit: { newStart, newEnd in
                            controller.mutate { doc in
                                if let idx = doc.zoomRanges.firstIndex(where: { $0.id == zoom.id }) {
                                    doc.zoomRanges[idx].startMs = newStart * 1000.0
                                    doc.zoomRanges[idx].endMs = newEnd * 1000.0
                                }
                            }
                        }
                    )
                )
                .overlay(alignment: .leading) {
                    pillResizeHandle(
                        target: target,
                        leading: true,
                        startSec: origStart,
                        endSec: origEnd,
                        width: w,
                        height: height,
                        onSelect: { controller.selection = .zoom(id: zoom.id) },
                        onCommit: { newStart, newEnd in
                            controller.mutate { doc in
                                if let idx = doc.zoomRanges.firstIndex(where: { $0.id == zoom.id }) {
                                    doc.zoomRanges[idx].startMs = newStart * 1000.0
                                    doc.zoomRanges[idx].endMs = newEnd * 1000.0
                                }
                            }
                        }
                    )
                }
                .overlay(alignment: .trailing) {
                    pillResizeHandle(
                        target: target,
                        leading: false,
                        startSec: origStart,
                        endSec: origEnd,
                        width: w,
                        height: height,
                        onSelect: { controller.selection = .zoom(id: zoom.id) },
                        onCommit: { newStart, newEnd in
                            controller.mutate { doc in
                                if let idx = doc.zoomRanges.firstIndex(where: { $0.id == zoom.id }) {
                                    doc.zoomRanges[idx].startMs = newStart * 1000.0
                                    doc.zoomRanges[idx].endMs = newEnd * 1000.0
                                }
                            }
                        }
                    )
                }
                .contextMenu {
                    Button(fr ? "Supprimer le zoom" : "Delete zoom", role: .destructive) {
                        controller.selection = .zoom(id: zoom.id)
                        controller.deleteSelectedElement()
                    }
                }
                .offset(x: x)
            }
        }
        .frame(width: usableTrackWidth, height: height, alignment: .leading)
    }

    // MARK: - Camera Layout Lane (`tl.lane.layout`)

    private func layoutLane(height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        let regions = controller.document.layoutRegions ?? []
        let fr = i18n.currentLocale.hasPrefix("fr")

        return ZStack(alignment: .leading) {
            laneBackdrop(height: height, palette: p)
            if regions.isEmpty {
                HStack(spacing: 0) {
                    Spacer(minLength: 0)
                    Button {
                        resignTextFocus()
                        showLayoutPopover = true
                    } label: {
                        Text(i18n.string("timeline.changeLayout"))
                            .font(.system(size: 11))
                            .foregroundStyle(p.muted.opacity(0.6))
                            .padding(.horizontal, 10)
                            .frame(height: height)
                    }
                    .buttonStyle(.osPlain)
                    Spacer(minLength: 0)
                }
                .frame(width: usableTrackWidth, height: height)
            } else {
                ForEach(regions) { region in
                    let target = TimelinePillDragState.Target.layout(region.id)
                    let boundaryCtx = controller.layoutBoundaryContext(for: region.id)
                    let origStart = region.startMs / 1000.0
                    let origEnd = max(origStart + 0.25, region.endMs / 1000.0)
                    let span = resolvedPillSpan(target: target, startSec: origStart, endSec: origEnd)
                    let x = trackX(forSec: span.startSec)
                    let w = max(32, CGFloat((span.endSec - span.startSec) * pixelsPerSecond))
                    let selected = controller.selection == .layoutRegion(id: region.id)
                    let title = i18n.layoutPresetLabel(region.preset)
                    let isContiguous = (boundaryCtx?.hasAdjacentPrev ?? false) || (boundaryCtx?.hasAdjacentNext ?? false)
                    let isDraggingMove = pillDrag?.target == target && pillDrag?.mode == .move && pillDrag?.didDrag == true

                    ZStack(alignment: .leading) {
                        candyPill(
                            icon: "panels-top-left",
                            fallback: "rectangle.split.2x1",
                            title: w >= 56 ? title : "",
                            topColor: Color(hex: "#d8b4fe"),
                            bottomColor: p.layoutPill,
                            selected: selected,
                            width: w,
                            height: height,
                            palette: p
                        )
                        .clipped()
                        .contentShape(RoundedRectangle(cornerRadius: 7))
                        .osCursor(isDraggingMove ? .grabActive : .interactive)
                        .gesture(
                            pillBodyGesture(
                                target: target,
                                startSec: origStart,
                                endSec: origEnd,
                                onSelect: { controller.selection = .layoutRegion(id: region.id) },
                                onCommit: { newStart, _ in
                                    if !isContiguous {
                                        controller.moveLayoutRegion(id: region.id, newStartMs: newStart * 1000.0)
                                    }
                                }
                            )
                        )
                        .overlay(alignment: .leading) {
                            if boundaryCtx?.isOuterLeadingPinned != true {
                                pillResizeHandle(
                                    target: target,
                                    leading: true,
                                    startSec: origStart,
                                    endSec: origEnd,
                                    minStartSec: boundaryCtx.map { $0.minLeadingMs / 1000.0 },
                                    maxEndSec: boundaryCtx.map { $0.maxTrailingMs / 1000.0 },
                                    coupledTarget: boundaryCtx?.prevId.map { .layout($0) },
                                    coupledEdgeIsTrailing: true,
                                    width: w,
                                    height: height,
                                    showGripMinWidth: 24,
                                    onSelect: { controller.selection = .layoutRegion(id: region.id) },
                                    onCommit: { newStart, _ in
                                        controller.moveLayoutBoundary(
                                            regionId: region.id,
                                            leadingEdge: true,
                                            newTimeMs: newStart * 1000.0
                                        )
                                    }
                                )
                            }
                        }
                        .overlay(alignment: .trailing) {
                            if boundaryCtx?.isOuterTrailingPinned != true {
                                pillResizeHandle(
                                    target: target,
                                    leading: false,
                                    startSec: origStart,
                                    endSec: origEnd,
                                    minStartSec: boundaryCtx.map { $0.minLeadingMs / 1000.0 },
                                    maxEndSec: boundaryCtx.map { $0.maxTrailingMs / 1000.0 },
                                    coupledTarget: boundaryCtx?.nextId.map { .layout($0) },
                                    coupledEdgeIsTrailing: false,
                                    width: w,
                                    height: height,
                                    showGripMinWidth: 24,
                                    onSelect: { controller.selection = .layoutRegion(id: region.id) },
                                    onCommit: { _, newEnd in
                                        controller.moveLayoutBoundary(
                                            regionId: region.id,
                                            leadingEdge: false,
                                            newTimeMs: newEnd * 1000.0
                                        )
                                    }
                                )
                            }
                        }

                        let canDelete = (controller.coalescedLayoutPills.firstIndex(where: { $0.contains(id: region.id) }) ?? 0) > 0
                        if canDelete && selected && w >= 92 {
                            HStack(spacing: 0) {
                                Spacer(minLength: 0)
                                Button {
                                    controller.deleteLayoutRegion(id: region.id)
                                } label: {
                                    Image(systemName: "xmark.circle.fill")
                                        .font(.system(size: 11))
                                        .foregroundStyle(Color(hex: "#0b1220").opacity(0.75))
                                        .frame(width: 16, height: 16)
                                }
                                .buttonStyle(.osPlain)
                                .padding(.trailing, 12)
                                .help(osNative: fr ? "Retirer ce changement" : "Remove this change")
                            }
                            .frame(width: w, height: height)
                        }
                    }
                    .contextMenu {
                        let canDelete = (controller.coalescedLayoutPills.firstIndex(where: { $0.contains(id: region.id) }) ?? 0) > 0
                        ForEach(LayoutPresetModel.allCases, id: \.self) { preset in
                            Button {
                                controller.setLayoutRegionPreset(id: region.id, preset: preset)
                            } label: {
                                Text(i18n.layoutPresetLabel(preset))
                            }
                        }
                        if canDelete {
                            Divider()
                            Button(fr ? "Retirer ce changement" : "Remove this change", role: .destructive) {
                                controller.deleteLayoutRegion(id: region.id)
                            }
                        }
                    }
                    .help(osNative: "\(title) · \(formatDetailedTimecode(span.endSec - span.startSec))")
                    .offset(x: x)
                }
            }
        }
        .frame(width: usableTrackWidth, height: height, alignment: .leading)
    }

    private var musicAndEffects: [AxcutAudioTrackModel] {
        controller.document.audioTracks.filter {
            $0.trackId != "narration" && $0.trackId != "narration.generated"
        }
    }

    private func audioTracksLane(height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        let fr = i18n.currentLocale.hasPrefix("fr")
        let pillH = max(20, height - 4)
        return ZStack(alignment: .leading) {
            laneBackdrop(height: height, palette: p)
            if musicAndEffects.isEmpty {
                Text(i18n.string("timeline.audioEmpty"))
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
                    .frame(width: usableTrackWidth, height: height, alignment: .center)
                    .allowsHitTesting(false)
            } else {
                ForEach(musicAndEffects) { track in
                    let target = TimelinePillDragState.Target.audio(track.id)
                    let origStart = track.startMs / 1000.0
                    let origEnd = max(origStart + 0.25, track.endMs / 1000.0)
                    let origOffsetSec = Double(track.offsetMs) / 1000.0
                    let assetDurSec = controller.audioSourceDurationMs(for: track) / 1000.0
                    let minAudioStartSec = track.loopEnabled ? 0.0 : max(0.0, origStart - origOffsetSec)
                    let maxAudioEndSec: Double = {
                        let baseMax = max(timelineDuration, origEnd)
                        guard !track.loopEnabled && assetDurSec > 0 else { return baseMax }
                        return min(baseMax, origStart + max(0.25, assetDurSec - origOffsetSec))
                    }()
                    let span = resolvedPillSpan(target: target, startSec: origStart, endSec: origEnd)
                    let x = trackX(forSec: span.startSec)
                    let w = max(36, CGFloat((span.endSec - span.startSec) * pixelsPerSecond))
                    let isVoiceover = track.kind == .voiceover
                    let topColor = track.muted
                        ? p.muted
                        : (isVoiceover ? Color(hex: "#5eead4") : Color(hex: "#f9a8d4"))
                    let bottomColor = track.muted
                        ? p.muted
                        : (isVoiceover ? Color(hex: "#14b8a6") : p.audioPill)
                    let isDraggingMove = pillDrag?.target == target && pillDrag?.mode == .move && pillDrag?.didDrag == true

                    candyPill(
                        icon: isVoiceover ? "mic" : "music",
                        fallback: isVoiceover ? "mic.fill" : "music.note",
                        title: track.label,
                        topColor: topColor,
                        bottomColor: bottomColor,
                        selected: controller.selection == .audioTrack(id: track.id),
                        width: w,
                        height: pillH,
                        palette: p
                    )
                    .clipped()
                    .contentShape(RoundedRectangle(cornerRadius: 7))
                    .osCursor(isDraggingMove ? .grabActive : .interactive)
                    .gesture(
                        pillBodyGesture(
                            target: target,
                            startSec: origStart,
                            endSec: origEnd,
                            onSelect: { controller.selection = .audioTrack(id: track.id) },
                            onCommit: { newStart, _ in
                                controller.moveAudioTrack(id: track.id, newStartMs: newStart * 1000.0)
                            }
                        )
                    )
                    .overlay(alignment: .leading) {
                        pillResizeHandle(
                            target: target,
                            leading: true,
                            startSec: origStart,
                            endSec: origEnd,
                            minStartSec: minAudioStartSec,
                            maxEndSec: maxAudioEndSec,
                            width: w,
                            height: pillH,
                            onSelect: { controller.selection = .audioTrack(id: track.id) },
                            onCommit: { newStart, newEnd in
                                controller.trimAudioTrack(
                                    id: track.id,
                                    newStartMs: newStart * 1000.0,
                                    newEndMs: newEnd * 1000.0,
                                    leadingEdge: true
                                )
                            }
                        )
                    }
                    .overlay(alignment: .trailing) {
                        pillResizeHandle(
                            target: target,
                            leading: false,
                            startSec: origStart,
                            endSec: origEnd,
                            minStartSec: minAudioStartSec,
                            maxEndSec: maxAudioEndSec,
                            width: w,
                            height: pillH,
                            onSelect: { controller.selection = .audioTrack(id: track.id) },
                            onCommit: { newStart, newEnd in
                                controller.trimAudioTrack(
                                    id: track.id,
                                    newStartMs: newStart * 1000.0,
                                    newEndMs: newEnd * 1000.0,
                                    leadingEdge: false
                                )
                            }
                        )
                    }
                    .contextMenu {
                        Button(track.muted ? (fr ? "Réactiver le son" : "Unmute") : (fr ? "Couper le son" : "Mute")) {
                            controller.mutate { doc in
                                if let idx = doc.audioTracks.firstIndex(where: { $0.id == track.id }) {
                                    doc.audioTracks[idx].muted.toggle()
                                }
                            }
                        }
                        Button(fr ? "Supprimer la piste audio" : "Delete audio track", role: .destructive) {
                            controller.deleteAudioTrack(id: track.id)
                        }
                    }
                    .offset(x: x)
                }
            }
        }
        .frame(width: usableTrackWidth, height: height, alignment: .leading)
    }

    private func clipsLane(height: CGFloat, palette p: ResolvedThemePalette) -> some View {
        let clips = controller.document.timeline.clips
        let fr = i18n.currentLocale.hasPrefix("fr")
        return ZStack(alignment: .leading) {
            ForEach(Array(clips.enumerated()), id: \.element.id) { idx, clip in
                let dur = max(0, clip.timelineEndSec - clip.timelineStartSec)
                let rawWidth = CGFloat(dur * pixelsPerSecond)
                let w = max(2, rawWidth - min(6, rawWidth * 0.1))
                let selected = controller.selection == .clip(id: clip.id)
                let lifted = draggedClip == clip.id && clipDidDrag
                let x = trackX(forSec: clip.timelineStartSec)
                let hold = clip.insertedSpeech != nil
                let showDeleteButton = (selected || hold) && w >= 68
                let showDuration = w >= (showDeleteButton ? 124 : 96)
                let cornerRadius = min(12, w / 3)
                let color = hold ? Color(hex: "#b789f4") : Color(hex: "#58d4a2")
                let base = hold ? Color(hex: "#9361e3") : Color(hex: "#34b883")

                ZStack(alignment: .leading) {
                    // Back sibling: clip card surface + duration + unified click / double-click / reorder-drag
                    HStack(spacing: 0) {
                        if showDuration {
                            Text(formatDetailedTimecode(dur))
                                .font(.system(size: 12, weight: .semibold)).monospacedDigit()
                                .foregroundStyle(Color(hex: "#0b1220"))
                                .lineLimit(1)
                                .padding(.leading, w >= 44 ? 42 : 34)
                                .padding(.trailing, showDeleteButton ? 42 : 8)
                        }
                        Spacer(minLength: 0)
                    }
                    .frame(width: w, height: height, alignment: .leading)
                    .background(LinearGradient(colors: [color, base], startPoint: .top, endPoint: .bottom))
                    .clipShape(RoundedRectangle(cornerRadius: cornerRadius))
                    .overlay(
                        RoundedRectangle(cornerRadius: cornerRadius)
                            .stroke(selected || lifted ? Color.white : Color.black.opacity(0.16), lineWidth: selected || lifted ? 2 : 1)
                    )
                    .shadow(color: .black.opacity(lifted ? 0.35 : 0), radius: 8, y: 6)
                    .contentShape(RoundedRectangle(cornerRadius: cornerRadius))
                    .osCursor(lifted ? .grabActive : .interactive)
                    .gesture(
                        DragGesture(minimumDistance: 0, coordinateSpace: .global)
                            .onChanged { value in
                                if !hold && clips.count > 1 && (clipDidDrag || abs(value.translation.width) >= 4) {
                                    clipDidDrag = true
                                    draggedClip = clip.id
                                    clipShift = value.translation.width
                                }
                            }
                            .onEnded { value in
                                let wasReorderDrag = clipDidDrag && draggedClip == clip.id
                                draggedClip = nil
                                clipShift = 0
                                clipDidDrag = false
                                if wasReorderDrag {
                                    guard !hold else { return }
                                    let mid = clip.timelineStartSec + dur / 2 + Double(value.translation.width) / max(1.0, pixelsPerSecond)
                                    let destination = clips.filter { $0.id != clip.id && ($0.timelineStartSec + $0.timelineEndSec) / 2 <= mid }.count
                                    if destination != idx {
                                        _ = controller.applyCoreCommand(["type": "reorderClip", "clipId": clip.id, "toIndex": destination])
                                    }
                                } else {
                                    resignTextFocus()
                                    controller.selection = .clip(id: clip.id)
                                    let now = Date()
                                    if !hold, let prev = lastClipTap, prev.id == clip.id, now.timeIntervalSince(prev.time) < 0.35 {
                                        lastClipTap = nil
                                        onEditClip(clip.id)
                                    } else {
                                        lastClipTap = (clip.id, now)
                                    }
                                }
                            }
                    )

                    // Front sibling: inline Edit (pencil) and Delete (trash) action buttons
                    HStack(spacing: 0) {
                        if w >= 38 {
                            ClipActionCircleButton(
                                icon: hold ? "sparkles" : "pencil",
                                fallback: hold ? "sparkles" : "pencil",
                                isDanger: false,
                                palette: p,
                                help: hold
                                    ? (fr ? "Modifier le discours inséré" : "Edit inserted speech")
                                    : i18n.string("inspector.editClip")
                            ) {
                                resignTextFocus()
                                controller.selection = .clip(id: clip.id)
                                if !hold {
                                    onEditClip(clip.id)
                                }
                            }
                            .padding(.leading, w >= 44 ? 8 : 3)
                        }

                        Spacer(minLength: 0)

                        if showDeleteButton {
                            ClipActionCircleButton(
                                icon: "trash-2",
                                fallback: "trash",
                                isDanger: true,
                                palette: p,
                                help: hold
                                    ? (fr ? "Supprimer le discours inséré et réunir le clip" : "Delete inserted speech & rejoin clip")
                                    : (fr ? "Supprimer le clip" : "Delete clip")
                            ) {
                                resignTextFocus()
                                _ = controller.applyCoreCommand(["type": "deleteClip", "clipId": clip.id])
                                if controller.selection == .clip(id: clip.id) {
                                    controller.selection = nil
                                }
                            }
                            .padding(.trailing, 8)
                        }
                    }
                    .frame(width: w, height: height)
                }
                .contextMenu {
                    Button(fr ? "Modifier le clip…" : "Edit clip…") {
                        resignTextFocus()
                        controller.selection = .clip(id: clip.id)
                        if !hold {
                            onEditClip(clip.id)
                        }
                    }
                    .disabled(hold)
                    Button(fr ? "Couper à la tête de lecture" : "Split clip at playhead") {
                        resignTextFocus()
                        let splitAt: Double = (controller.timelineSec > clip.timelineStartSec + 0.05 && controller.timelineSec < clip.timelineEndSec - 0.05)
                            ? controller.timelineSec
                            : (clip.timelineStartSec + clip.timelineEndSec) * 0.5
                        controller.splitClip(atTimelineSec: splitAt)
                    }
                    .disabled(hold || (clip.timelineEndSec - clip.timelineStartSec) < 0.2)
                    Button(fr ? "Dupliquer" : "Duplicate") {
                        _ = controller.applyCoreCommand(["type": "editNarration", "edit": ["op": "duplicate", "clipId": clip.id]])
                    }
                    Button(fr ? "Supprimer le clip" : "Remove clip", role: .destructive) {
                        _ = controller.applyCoreCommand(["type": "deleteClip", "clipId": clip.id])
                        if controller.selection == .clip(id: clip.id) {
                            controller.selection = nil
                        }
                    }
                }
                .help(osNative: "#\(idx + 1) · \(formatDetailedTimecode(dur))")
                .offset(x: x + (lifted ? clipShift : 0), y: lifted ? -7 : 0)
                .zIndex(lifted ? 2 : 0)
            }
        }
        .frame(width: usableTrackWidth, height: height, alignment: .leading)
    }

    // MARK: - Interactive Bottom Pan / Zoom Navigator Bar (`tl.zoom_and_navigator`)

    private func navigatorBar(palette p: ResolvedThemePalette) -> some View {
        let barW = usableTrackWidth
        let barH: CGFloat = 14
        let thumb = viewport.navigatorThumbMetrics(barWidth: barW, minThumbWidth: 36)

        return ZStack(alignment: .leading) {
            // Track capsule — click to jump viewport center, double-tap to Fit (1x)
            Capsule()
                .fill(p.surface2)
                .overlay(Capsule().stroke(p.border, lineWidth: 0.75))
                .frame(width: barW, height: barH)
                .contentShape(Rectangle())
                .osInteractiveCursor()
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .onChanged { val in
                            let targetFrac = Double(val.location.x / max(1, barW))
                            viewport.jumpToCenterFraction(targetFrac)
                        }
                )
                .simultaneousGesture(
                    TapGesture(count: 2).onEnded {
                        viewport.fitAll()
                    }
                )

            // Playhead overview indicator tick inside navigator bar (isolated to `PlaybackClockStore`)
            TimelineNavigatorPlayheadTickView(
                clock: controller.clockStore,
                barWidth: barW,
                barHeight: barH,
                timelineDuration: timelineDuration,
                color: p.playhead
            )

            // Interactive viewport thumb: drag body to pan, drag left/right edges to zoom
            Capsule()
                .fill(
                    LinearGradient(
                        colors: [Color(hex: "#827ebb"), Color(hex: "#8c87c7")],
                        startPoint: .leading,
                        endPoint: .trailing
                    )
                )
                .overlay(
                    Capsule()
                        .stroke(Color.white.opacity(navDragStart != nil ? 0.55 : 0.22), lineWidth: 1)
                )
                .frame(width: thumb.width, height: barH)
                .contentShape(Rectangle())
                .osGrabCursor(active: navDragStart != nil)
                .gesture(
                    DragGesture(minimumDistance: 1, coordinateSpace: .global)
                        .onChanged { val in
                            let base = navDragStart ?? viewport
                            if navDragStart == nil { navDragStart = base }
                            viewport = TimelineViewportMath.draggingNavigatorThumb(
                                initial: base,
                                deltaPx: val.translation.width,
                                barWidth: barW,
                                minThumbWidth: 36
                            )
                        }
                        .onEnded { _ in
                            navDragStart = nil
                        }
                )
                .simultaneousGesture(
                    TapGesture(count: 2).onEnded {
                        viewport.fitAll()
                    }
                )
                .overlay(alignment: .leading) {
                    TimelineEdgeHandle(width: min(12, max(6, thumb.width * 0.2)), height: barH, showGrip: true)
                        .highPriorityGesture(
                            DragGesture(minimumDistance: 1, coordinateSpace: .global)
                                .onChanged { val in
                                    let base = navDragStart ?? viewport
                                    if navDragStart == nil { navDragStart = base }
                                    viewport = TimelineViewportMath.draggingNavigatorLeadingEdge(
                                        initial: base,
                                        deltaPx: val.translation.width,
                                        barWidth: barW
                                    )
                                }
                                .onEnded { _ in
                                    navDragStart = nil
                                }
                        )
                }
                .overlay(alignment: .trailing) {
                    TimelineEdgeHandle(width: min(12, max(6, thumb.width * 0.2)), height: barH, showGrip: true)
                        .highPriorityGesture(
                            DragGesture(minimumDistance: 1, coordinateSpace: .global)
                                .onChanged { val in
                                    let base = navDragStart ?? viewport
                                    if navDragStart == nil { navDragStart = base }
                                    viewport = TimelineViewportMath.draggingNavigatorTrailingEdge(
                                        initial: base,
                                        deltaPx: val.translation.width,
                                        barWidth: barW
                                    )
                                }
                                .onEnded { _ in
                                    navDragStart = nil
                                }
                        )
                }
                .offset(x: thumb.x)
        }
        .frame(width: barW, height: barH, alignment: .leading)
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

    private func formatTickLabel(_ sec: Double, step: Double) -> String {
        if step < 1.0 {
            return formatDetailedTimecode(sec)
        }
        let s = max(0, Int(sec.rounded()))
        return String(format: "%d:%02d", s / 60, s % 60)
    }

    private func formatDetailedTimecode(_ sec: Double) -> String {
        Self.formatTimecode(sec)
    }

    fileprivate static func formatTimecode(_ sec: Double) -> String {
        let clamped = max(0, sec)
        let mins = Int(clamped) / 60
        let rem = clamped - Double(mins * 60)
        return String(format: "%d:%04.1f", mins, rem)
    }
}

/// Isolated timecode readout observing ONLY `PlaybackClockStore` (`MAC-P0-1`).
@MainActor
private struct TimelineTimecodeReadoutView: View {
    let controller: AppDocumentController
    @ObservedObject var clock: PlaybackClockStore
    let timelineDuration: Double
    let palette: ResolvedThemePalette

    var body: some View {
        HStack(spacing: 4) {
            Text(V4TimelineView.formatTimecode(controller.programmeTime(clock.timelineSec)))
                .foregroundStyle(palette.fg)
            Text("/")
                .foregroundStyle(palette.meta)
            Text(V4TimelineView.formatTimecode(controller.programmeTime(timelineDuration)))
                .foregroundStyle(palette.muted)
        }
        .font(.system(size: 13.5, weight: .medium))
        .monospacedDigit()
        .fixedSize(horizontal: true, vertical: false)
    }
}

/// Isolated playhead pin & needle observing ONLY `PlaybackClockStore` and `TimelinePlayheadClock`
/// so 60–120 Hz movement and pointer drags track 1:1 without invalidating the 6 static timeline
/// lanes or ruler `Canvas` (`MAC-P0-1`).
@MainActor
private struct TimelinePlayheadOverlayView: View {
    @ObservedObject var clock: PlaybackClockStore
    @ObservedObject var playheadClock: TimelinePlayheadClock
    let pixelsPerSecond: Double
    let scrollOffsetPx: CGFloat
    let trackInsetLeft: CGFloat
    let usableTrackWidth: CGFloat
    let lineHeight: CGFloat
    let color: Color

    var body: some View {
        let localX = playheadClock.activeLocalX
            ?? (CGFloat(clock.timelineSec * pixelsPerSecond) - scrollOffsetPx)
        if localX >= -2 && localX <= usableTrackWidth + 2 {
            let x = trackInsetLeft + localX
            VStack(spacing: 0) {
                PlayheadMapPinShape()
                    .fill(color)
                    .frame(width: 16, height: 18)
                    .shadow(color: color.opacity(0.4), radius: 3)
                Rectangle()
                    .fill(color)
                    .frame(width: 2, height: lineHeight)
            }
            .offset(x: x - 8, y: -4)
            .allowsHitTesting(false)
            .transaction { $0.animation = nil }
        }
    }
}

/// Isolated 2px playhead tick inside the bottom navigator bar observing ONLY `PlaybackClockStore`.
@MainActor
private struct TimelineNavigatorPlayheadTickView: View {
    @ObservedObject var clock: PlaybackClockStore
    let barWidth: CGFloat
    let barHeight: CGFloat
    let timelineDuration: Double
    let color: Color

    var body: some View {
        let playheadX = max(1, min(barWidth - 2, CGFloat(clock.timelineSec / max(0.001, timelineDuration)) * barWidth))
        RoundedRectangle(cornerRadius: 1)
            .fill(color.opacity(0.85))
            .frame(width: 2, height: barHeight - 2)
            .offset(x: playheadX)
            .allowsHitTesting(false)
    }
}

private struct TimelineBottomAnchoredScrollModifier: ViewModifier {
    func body(content: Content) -> some View {
        if #available(macOS 14, *) {
            content.defaultScrollAnchor(.bottom)
        } else {
            content
        }
    }
}

struct TimelinePillDragState: Equatable, Sendable {
    enum Target: Equatable, Sendable {
        case annotation(String)
        case speed(Int)
        case trim(Int)
        case zoom(String)
        case layout(String)
        case audio(String)
    }

    enum Mode: Equatable, Sendable {
        case move
        case resizeLeading
        case resizeTrailing
    }

    let target: Target
    let mode: Mode
    let originalStartSec: Double
    let originalEndSec: Double
    var deltaSec: Double
    var didDrag: Bool
    var minStartSec: Double? = nil
    var maxEndSec: Double? = nil
    var coupledTarget: Target? = nil
    var coupledEdgeIsTrailing: Bool = false

    static func resolvedSpan(
        drag: TimelinePillDragState?,
        target: Target,
        startSec: Double,
        endSec: Double,
        timelineDuration: Double,
        minDurationSec: Double = 0.25
    ) -> (startSec: Double, endSec: Double) {
        guard let drag, drag.didDrag else {
            return (startSec, endSec)
        }
        let maxEnd = max(minDurationSec, drag.maxEndSec ?? timelineDuration)
        let minStart = max(0.0, drag.minStartSec ?? 0.0)

        if drag.target == target {
            switch drag.mode {
            case .move:
                let dur = max(minDurationSec, drag.originalEndSec - drag.originalStartSec)
                let maxStart = max(0.0, maxEnd - dur)
                let nextStart = min(maxStart, max(0.0, drag.originalStartSec + drag.deltaSec))
                return (nextStart, nextStart + dur)
            case .resizeLeading:
                let upperStart = max(minStart, drag.originalEndSec - minDurationSec)
                let nextStart = min(upperStart, max(minStart, drag.originalStartSec + drag.deltaSec))
                return (nextStart, drag.originalEndSec)
            case .resizeTrailing:
                let lowerEnd = drag.originalStartSec + minDurationSec
                let upperEnd = max(lowerEnd, maxEnd)
                let nextEnd = min(upperEnd, max(lowerEnd, drag.originalEndSec + drag.deltaSec))
                return (drag.originalStartSec, nextEnd)
            }
        }

        if drag.coupledTarget == target {
            let primary = resolvedSpan(
                drag: drag,
                target: drag.target,
                startSec: drag.originalStartSec,
                endSec: drag.originalEndSec,
                timelineDuration: timelineDuration,
                minDurationSec: minDurationSec
            )
            let boundary = drag.mode == .resizeLeading ? primary.startSec : primary.endSec
            if drag.coupledEdgeIsTrailing {
                return (startSec, max(startSec + minDurationSec, boundary))
            } else {
                return (min(endSec - minDurationSec, boundary), endSec)
            }
        }

        return (startSec, endSec)
    }
}

private struct ClipActionCircleButton: View {
    let icon: String
    let fallback: String
    let isDanger: Bool
    let palette: ResolvedThemePalette
    let help: String
    let action: () -> Void

    @State private var isHovered: Bool = false

    var body: some View {
        Button(action: action) {
            LucideIconView(icon, size: 12.5, strokeWidth: 2.0, fallback: fallback)
                .foregroundStyle(
                    isHovered
                        ? (isDanger ? Color.white : palette.brand)
                        : Color.white
                )
                .frame(width: 28, height: 28)
                .background(
                    isHovered
                        ? (isDanger ? palette.danger : Color.white)
                        : Color.black.opacity(0.65),
                    in: Circle()
                )
                .overlay(
                    Circle()
                        .stroke(
                            isHovered
                                ? (isDanger ? palette.danger : Color.white)
                                : Color.white.opacity(0.22),
                            lineWidth: 1
                        )
                )
        }
        .buttonStyle(.osPlain)
        .onHover { isHovered = $0 }
        .help(osNative: help)
    }
}

private struct TimelineEdgeHandle: View {
    let width: CGFloat
    let height: CGFloat
    let showGrip: Bool
    @State private var isHovered = false

    var body: some View {
        Rectangle()
            .fill(Color.clear)
            .frame(width: width, height: height)
            .contentShape(Rectangle())
            .overlay {
                if showGrip {
                    Capsule()
                        .fill(Color.black.opacity(isHovered ? 0.65 : 0.35))
                        .frame(width: 1.5, height: max(6, height - 8))
                        .allowsHitTesting(false)
                }
            }
            .osResizeCursor(horizontal: true)
            .onHover { hovering in
                isHovered = hovering
            }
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

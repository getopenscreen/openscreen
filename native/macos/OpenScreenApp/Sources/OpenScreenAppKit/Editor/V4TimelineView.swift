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
    public var isOverlayActive: Bool
    public var onEditClip: (String) -> Void

    @State private var viewport = TimelineViewportMath()
    @State private var pinchStartZoom: Double?
    @State private var navDragStart: TimelineViewportMath?
    @State private var viewportWidth: CGFloat = 1438
    @State private var showAutoEnhancePopover: Bool = false
    @State private var showLayoutPopover: Bool = false
    @State private var autoEnhanceNotice: String?
    @State private var cuts: [TrimPill] = []
    @State private var pillDrag: TimelinePillDragState?
    @State private var draggedClip: String?
    @State private var clipShift: CGFloat = 0
    @State private var clipDidDrag: Bool = false
    @State private var lastClipTap: (id: String, time: Date)?
    @State private var hoveredClipId: String?
    @State private var hoveredAudioTrackId: String?
    @State private var lastStripHelp: String?
    @State private var canSplitAtPlayhead: Bool = false
    @State private var hasActiveLayoutAtPlayhead: Bool = false
    @State private var hasSyncedPlayheadFlags: Bool = false
    @State private var rulerMarkers: [ProjectedTimelineMarkerDTO] = []
    @State private var selectedMarkerId: String?
    @State private var editingMarkerId: String?
    @State private var markerLabelDraft: String = ""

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
        isOverlayActive: Bool = false,
        onEditClip: @escaping (String) -> Void = { _ in }
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.isOverlayActive = isOverlayActive
        self.onEditClip = onEditClip
    }

    private var hasBlockingOverlay: Bool {
        isOverlayActive || showAutoEnhancePopover || showLayoutPopover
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

    static func trackPointX(
        timeSec: Double,
        scrollOffsetPx: CGFloat,
        pixelsPerSecond: Double,
        usableTrackWidth: CGFloat,
        isRTL: Bool = false
    ) -> CGFloat {
        let raw = CGFloat(timeSec * max(1e-6, pixelsPerSecond)) - scrollOffsetPx
        return isRTL ? (usableTrackWidth - raw) : raw
    }

    static func trackSpanX(
        startSec: Double,
        width: CGFloat,
        scrollOffsetPx: CGFloat,
        pixelsPerSecond: Double,
        usableTrackWidth: CGFloat,
        isRTL: Bool = false
    ) -> CGFloat {
        let rawStart = CGFloat(startSec * max(1e-6, pixelsPerSecond)) - scrollOffsetPx
        if isRTL {
            return (usableTrackWidth - rawStart) - width
        }
        return rawStart
    }

    /// The timeline stays chronologically left-to-right (0:00 → duration) in all locales,
    /// while text labels inside pills, empty hints, and tooltips follow `i18n.layoutDirection`.
    private let timelineTracksAreRTL = false

    private func trackX(forSec sec: Double) -> CGFloat {
        Self.trackPointX(
            timeSec: sec,
            scrollOffsetPx: scrollOffsetPx,
            pixelsPerSecond: pixelsPerSecond,
            usableTrackWidth: usableTrackWidth,
            isRTL: timelineTracksAreRTL
        )
    }

    private func pillX(forStartSec startSec: Double, width: CGFloat) -> CGFloat {
        Self.trackSpanX(
            startSec: startSec,
            width: width,
            scrollOffsetPx: scrollOffsetPx,
            pixelsPerSecond: pixelsPerSecond,
            usableTrackWidth: usableTrackWidth,
            isRTL: timelineTracksAreRTL
        )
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
        controller.splitTarget(at: controller.timelineSec) != nil
    }

    private var hasEditRegions: Bool {
        !controller.document.zoomRanges.isEmpty
            || !controller.document.annotations.isEmpty
            || !controller.document.timeline.trimRanges.isEmpty
            || !controller.document.timeline.speedRanges.isEmpty
            || !(controller.document.layoutRegions ?? []).isEmpty
    }

    private func laneHeights(total: CGFloat, isCompact: Bool) -> (lane: CGFloat, audio: CGFloat, clip: CGFloat) {
        isCompact ? (lane: 20, audio: 26, clip: 62) : (lane: 22, audio: 32, clip: 76)
    }

    private func setStripMoveHelp(_ active: Bool) {
        if active && controller.mode == .edit {
            let msg = controller.levelHelpSentence(key: "move", laneName: "", i18n: i18n)
            lastStripHelp = msg
            if controller.levelHelp != msg {
                controller.levelHelp = msg
            }
        } else if let last = lastStripHelp {
            lastStripHelp = nil
            if controller.levelHelp == last {
                controller.levelHelp = nil
            }
        }
    }

    /// The part of a card on screen, from 0 to 1.
    private func shownPart(x: CGFloat, width: CGFloat) -> ClosedRange<Double> {
        let from = min(1, max(0, -x / max(1, width)))
        let to = min(1, max(0, (usableTrackWidth - x) / max(1, width)))
        return Double(from)...Double(max(from, to))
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
                let heights = laneHeights(total: geo.size.height, isCompact: isCompact)
                let laneH = heights.lane
                let audioH = heights.audio
                let clipH = heights.clip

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
                            color: p.playhead,
                            isRTL: timelineTracksAreRTL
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
            controller.narration.reload(controller)
            syncPlayheadBoundaryFlags(at: controller.timelineSec)
            rulerMarkers = controller.projectedMarkers()
            syncWaveViewport()
        }
        .onChange(of: controller.document) { _ in
            controller.narration.reload(controller)
            syncPlayheadBoundaryFlags(at: controller.timelineSec)
            rulerMarkers = controller.projectedMarkers()
            if let sel = selectedMarkerId, !rulerMarkers.contains(where: { $0.id == sel }) {
                selectedMarkerId = nil
            }
            if let edit = editingMarkerId, !rulerMarkers.contains(where: { $0.id == edit }) {
                editingMarkerId = nil
            }
            syncWaveViewport()
        }
        .onChange(of: viewport) { _ in
            syncWaveViewport()
        }
        .onChange(of: viewportWidth) { _ in
            syncWaveViewport()
        }
        .onChange(of: controller.mode) { _ in
            syncWaveViewport()
        }
        // After the key event: the import panel runs its own event loop.
        .onReceive(controller.timelineToolRequest.receive(on: DispatchQueue.main)) { tool in
            if tool == .changeLayout { showLayoutPopover.toggle() } else { importAudioFileFromPanel() }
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
        .environment(\.layoutDirection, .leftToRight)
        .onDisappear {
            controller.playheadClock.activeLocalX = nil
            if controller.isScrubbing {
                controller.isScrubbing = false
            }
        }
    }

    private func syncWaveViewport() {
        let startSec = max(0.0, scrollOffsetSec)
        let endSec = min(timelineDuration, startSec + max(0.5, visibleDurationSec))
        guard endSec > startSec else { return }
        controller.narration.updateWaveViewport(
            owner: controller,
            pxPerSec: pixelsPerSecond,
            visibleStartSec: startSec,
            visibleEndSec: endSec
        )
    }

    private func syncPlayheadBoundaryFlags(at sec: Double) {
        let nextCanSplit = controller.splitTarget(at: sec) != nil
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
        usableTrackWidth: CGFloat? = nil,
        isRTL: Bool = false
    ) -> Double {
        let pps = max(1e-6, pixelsPerSecond)
        if isRTL, let width = usableTrackWidth {
            let mirroredX = width - (viewportX - trackInsetLeft)
            let contentX = mirroredX + scrollOffsetPx
            return max(0, min(timelineDuration, Double(contentX / CGFloat(pps))))
        }
        let contentX = (viewportX - trackInsetLeft) + scrollOffsetPx
        let raw = Double(contentX / CGFloat(pps))
        return isRTL
            ? max(0, min(timelineDuration, timelineDuration - raw))
            : max(0, min(timelineDuration, raw))
    }

    static func scrubOverlayLocalX(
        timeSec: Double,
        scrollOffsetPx: CGFloat,
        pixelsPerSecond: Double,
        usableTrackWidth: CGFloat = 0,
        isRTL: Bool = false
    ) -> CGFloat {
        trackPointX(
            timeSec: timeSec,
            scrollOffsetPx: scrollOffsetPx,
            pixelsPerSecond: pixelsPerSecond,
            usableTrackWidth: usableTrackWidth,
            isRTL: isRTL
        )
    }

    private func scrubTimeline(atViewportX x: CGFloat, clearSelection: Bool) {
        let wasScrubbing = controller.isScrubbing
        if !wasScrubbing {
            resignTextFocus()
            if clearSelection {
                controller.selection = nil
                controller.levelStretch = nil
            }
        }
        let sec = Self.scrubTimeSec(
            viewportX: x,
            trackInsetLeft: trackInsetLeft,
            scrollOffsetPx: scrollOffsetPx,
            pixelsPerSecond: pixelsPerSecond,
            timelineDuration: timelineDuration,
            usableTrackWidth: usableTrackWidth,
            isRTL: timelineTracksAreRTL
        )
        let nextLocalX = Self.scrubOverlayLocalX(
            timeSec: sec,
            scrollOffsetPx: scrollOffsetPx,
            pixelsPerSecond: pixelsPerSecond,
            usableTrackWidth: usableTrackWidth,
            isRTL: timelineTracksAreRTL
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

            let audioOverlayActive = hoveredAudioTrackId != nil || controller.levelStretch?.targetKind == "track"
            let clipOverlayActive = hoveredClipId != nil || controller.levelStretch?.targetKind == "clip"
            VStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: 3) {
                    annotationsLane(height: laneH, palette: p)
                    speedLane(height: laneH, palette: p)
                    trimLane(height: laneH, palette: p)
                    zoomLane(height: laneH, palette: p)
                    layoutLane(height: laneH, palette: p)
                    audioTracksLane(height: audioH, palette: p)
                        .zIndex(audioOverlayActive ? 2 : 0)
                }
                .padding(.bottom, 4)
                .zIndex(audioOverlayActive ? 4 : 1)
                clipsLane(height: clipH, palette: p)
                    .zIndex(clipOverlayActive ? 3 : 2)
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
            .environment(\.layoutDirection, i18n.layoutDirection)
            .frame(maxWidth: .infinity)
            .frame(height: 48)
        } else {
            let tbLayout = TimelineToolbarLayout.compute(
                viewportWidth: viewportWidth,
                isRecordingVoiceover: false,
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
            .help(osNative: controller.playing
                ? i18n.pick(en: "Pause (Space)", fr: "Pause (Espace)", fa: "مکث (Space)")
                : i18n.pick(en: "Play (Space)", fr: "Lire (Espace)", fa: "پخش (Space)"))

            TimelineTimecodeReadoutView(
                controller: controller,
                clock: controller.clockStore,
                services: services,
                i18n: i18n,
                programmeDuration: controller.programmeTime(timelineDuration),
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
            .popover(isPresented: $showAutoEnhancePopover, arrowEdge: .trailing) {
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
                        showAutoEnhancePopover = false
                        controller.cutAudioSilencesFromAudio(i18n: i18n) { message in
                            autoEnhanceNotice = message
                            services.lastStatusMessage = message
                        }
                    } label: {
                        HStack(spacing: 8) {
                            LucideIconView("audio-lines", size: 14, strokeWidth: 2.0, fallback: "waveform")
                            VStack(alignment: .leading, spacing: 1) {
                                Text(i18n.string("timeline.toolbar.cutSilences", fallback: "Cut silences"))
                                    .font(.system(size: 12.5))
                                    .foregroundStyle(p.fg)
                                Text(i18n.string("timeline.toolbar.cutSilencesHint", fallback: "From recorded audio"))
                                    .font(.system(size: 10.5))
                                    .foregroundStyle(p.muted)
                            }
                        }
                    }
                    .buttonStyle(.osPlain)
                    .disabled(controller.isScanningAudioSilences || controller.isEmptyProject)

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
                .frame(width: 224)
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
                help: i18n.pick(en: "Split clip at playhead", fr: "Couper le clip à la tête de lecture", fa: "تقسیم کلیپ در محل نشانگر پخش"),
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
            // 5. Add audio (`audio-lines`, M): directly import an audio file (legacy Record Voiceover removed for Transcript V3 parity)
            toolIconButton(
                "audio-lines",
                fallback: "waveform",
                size: btnSize,
                help: i18n.pick(en: "Import audio file", fr: "Importer un fichier audio", fa: "وارد کردن فایل صوتی"),
                palette: p
            ) {
                resignTextFocus()
                importAudioFileFromPanel()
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
        // Right contextual level help (when hovering/editing a level line) or pan/zoom hints + zoom controls
        HStack(spacing: 10) {
            if let levelHelp = controller.levelHelp, !levelHelp.isEmpty {
                Text(levelHelp)
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
                    .lineLimit(1)
                    .truncationMode(.tail)
            } else if tbLayout.showShortcutHints {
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

    private func importAudioFileFromPanel() {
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
    }

    private func changeLayoutPopoverContent(palette p: ResolvedThemePalette, isFrench: Bool) -> some View {
        let activeState = controller.activeLayoutState(at: controller.timelineSec)
        let activeTile = LayoutTileChoice.from(
            preset: activeState.preset,
            pipAnchorKebab: activeState.pipAnchorKebab
        )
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

            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 4), spacing: 6) {
                ForEach(LayoutTileChoice.allCases) { tile in
                    let isCurrent = activeTile == tile
                    Button {
                        _ = controller.addOrUpdateLayoutRegion(
                            preset: tile.preset,
                            pipAnchor: tile.pipAnchorKebab,
                            at: controller.timelineSec
                        )
                        showLayoutPopover = false
                    } label: {
                        VStack(spacing: 5) {
                            TimelineLayoutPresetGlyph(
                                preset: tile.preset,
                                pipAnchorKebab: tile.pipAnchorKebab,
                                active: isCurrent,
                                palette: p
                            )
                            Text(i18n.layoutTileShortLabel(tile))
                                .font(.system(size: 10, weight: isCurrent ? .semibold : .medium))
                                .foregroundStyle(p.fgEmphasis)
                                .lineLimit(1)
                                .minimumScaleFactor(0.8)
                        }
                        .frame(maxWidth: .infinity, minHeight: 50)
                        .padding(.horizontal, 4)
                        .padding(.vertical, 5)
                        .background(
                            isCurrent ? p.accentSoft : p.surface2.opacity(0.65),
                            in: RoundedRectangle(cornerRadius: 7)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 7)
                                .stroke(isCurrent ? p.brand.opacity(0.75) : p.borderSoft, lineWidth: 1)
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.layoutTileLabel(tile))
                }
            }

            if let activeRegion,
               (controller.coalescedLayoutPills.firstIndex(where: { $0.contains(id: activeRegion.id) }) ?? 0) > 0 {
                Divider().overlay(p.border)
                Button {
                    controller.deleteLayoutRegion(id: activeRegion.id)
                    showLayoutPopover = false
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("trash-2", size: 13, strokeWidth: 2.0, fallback: "trash")
                        Text(i18n.pick(en: "Remove layout change", fr: "Supprimer ce changement", fa: "حذف تغییر چیدمان"))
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
        .frame(width: 344)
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
            .help(osNative: i18n.pick(en: "Zoom out timeline", fr: "Dézoomer la timeline", fa: "کوچک‌نمایی خط زمان"))

            V4SliderView(
                value: zoomBinding,
                range: TimelineViewportMath.minZoom...TimelineViewportMath.maxZoom,
                palette: p
            )
            .frame(width: tbLayout.zoomSliderWidth)
            .help(osNative: i18n.pick(en: "Timeline zoom", fr: "Zoom de la timeline", fa: "بزرگ‌نمایی خط زمان"))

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
            .help(osNative: i18n.pick(en: "Zoom in timeline", fr: "Zoomer la timeline", fa: "بزرگ‌نمایی خط زمان"))

            Text(String(format: "%.1f×", viewport.zoomMultiplier))
                .font(.system(size: 11, weight: .medium, design: .monospaced))
                .foregroundStyle(isZoomed ? p.fg : p.muted)
                .frame(width: 34, alignment: .trailing)

            Button {
                viewport.fitAll()
            } label: {
                Text(i18n.pick(en: "Fit", fr: "Ajuster", fa: "تنظیم"))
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
            .help(osNative: i18n.pick(en: "Fit timeline (1×)", fr: "Ajuster la timeline (1×)", fa: "تنظیم کل خط زمان (1×)"))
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
        let fr = i18n.currentLocale.hasPrefix("fr")

        return ZStack(alignment: .topLeading) {
            Canvas { ctx, _ in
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
                            let offset = CGFloat((Double(m) / 5.0) * step * pixelsPerSecond)
                            let mx = timelineTracksAreRTL ? (x - offset) : (x + offset)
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
            .contextMenu {
                if controller.mode == .edit && !controller.isEmptyProject {
                    Button(fr ? "Ajouter un repère ici" : "Add marker at playhead") {
                        _ = controller.addTimelineMarkerAtPlayhead()
                    }
                }
            }

            // Projected ruler markers (`tl.markers`, PR #1575)
            if controller.mode == .edit {
                ZStack(alignment: .topLeading) {
                    ForEach(rulerMarkers) { marker in
                        let mx = trackInsetLeft + trackX(forSec: marker.rawSec)
                        if mx >= trackInsetLeft - 8 && mx <= trackInsetLeft + usableTrackWidth + 8 {
                            let isSelected = selectedMarkerId == marker.id
                            let tint = marker.color.map { Color(hex: $0) } ?? p.warn
                            let tooltipText: String = {
                                if let lbl = marker.label, !lbl.isEmpty {
                                    return "\(lbl) · \(marker.formattedTime)"
                                }
                                return fr ? "Repère · \(marker.formattedTime)" : "Marker · \(marker.formattedTime)"
                            }()
                            Button {
                                resignTextFocus()
                                selectedMarkerId = marker.id
                                controller.seek(to: marker.rawSec)
                            } label: {
                                VStack(spacing: 0) {
                                    LucideIconView("bookmark", size: 11, strokeWidth: 2.2, fallback: "bookmark.fill")
                                        .foregroundStyle(isSelected ? Color.white : Color(hex: "#0b1220"))
                                        .frame(width: 16, height: 16)
                                        .background(tint, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                                        .overlay(
                                            RoundedRectangle(cornerRadius: 4, style: .continuous)
                                                .stroke(isSelected ? Color.white : Color.black.opacity(0.25), lineWidth: isSelected ? 1.5 : 0.8)
                                        )
                                    Rectangle()
                                        .fill(tint.opacity(0.85))
                                        .frame(width: 1.5, height: 18)
                                }
                                .frame(width: 18, height: 34, alignment: .top)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                            .osInteractiveCursor()
                            .help(osNative: tooltipText)
                            .popover(
                                isPresented: Binding(
                                    get: { editingMarkerId == marker.id },
                                    set: { open in if !open { editingMarkerId = nil } }
                                ),
                                arrowEdge: .top
                            ) {
                                VStack(alignment: .leading, spacing: 8) {
                                    Text(fr ? "Modifier le repère (\(marker.formattedTime))" : "Edit marker (\(marker.formattedTime))")
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(p.muted)
                                    TextField(fr ? "Libellé du repère" : "Marker label", text: $markerLabelDraft)
                                        .textFieldStyle(.roundedBorder)
                                        .font(.system(size: 12))
                                        .osTextCursor()
                                        .onSubmit {
                                            let trimmed = markerLabelDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                                            controller.updateTimelineMarker(
                                                id: marker.id,
                                                label: .some(trimmed.isEmpty ? nil : trimmed)
                                            )
                                            editingMarkerId = nil
                                        }
                                    HStack(spacing: 8) {
                                        Button(fr ? "Supprimer" : "Remove", role: .destructive) {
                                            controller.removeTimelineMarker(id: marker.id)
                                            editingMarkerId = nil
                                            if selectedMarkerId == marker.id { selectedMarkerId = nil }
                                        }
                                        .buttonStyle(.osBordered)
                                        .foregroundStyle(p.danger)
                                        .controlSize(.small)
                                        Spacer()
                                        Button(i18n.string("settings.save")) {
                                            let trimmed = markerLabelDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                                            controller.updateTimelineMarker(
                                                id: marker.id,
                                                label: .some(trimmed.isEmpty ? nil : trimmed)
                                            )
                                            editingMarkerId = nil
                                        }
                                        .buttonStyle(.osBorderedProminent)
                                        .tint(p.brand)
                                        .controlSize(.small)
                                    }
                                }
                                .padding(12)
                                .frame(width: 224)
                                .openScreenNativePopoverBackground(solidFill: p.surface1)
                            }
                            .contextMenu {
                                Button(fr ? "Aller au repère (\(marker.formattedTime))" : "Jump to marker (\(marker.formattedTime))") {
                                    selectedMarkerId = marker.id
                                    controller.seek(to: marker.rawSec)
                                }
                                Button(fr ? "Modifier le libellé…" : "Edit label…") {
                                    selectedMarkerId = marker.id
                                    markerLabelDraft = marker.label ?? ""
                                    editingMarkerId = marker.id
                                }
                                Divider()
                                Button(fr ? "Supprimer le repère" : "Remove marker", role: .destructive) {
                                    controller.removeTimelineMarker(id: marker.id)
                                    if selectedMarkerId == marker.id { selectedMarkerId = nil }
                                }
                            }
                            .offset(x: mx - 9, y: 1)
                        }
                    }
                }
                .frame(width: viewportWidth, height: 36, alignment: .topLeading)
                .accessibilityIdentifier("tl.markers")
            }
        }
        .frame(width: viewportWidth, height: 36, alignment: .topLeading)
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
                let signedDx = timelineTracksAreRTL ? -Double(dx) : Double(dx)
                let deltaSec = signedDx / max(1e-6, pixelsPerSecond)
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
        let effectiveLeading = timelineTracksAreRTL ? !leading : leading
        let mode: TimelinePillDragState.Mode = effectiveLeading ? .resizeLeading : .resizeTrailing
        return TimelineEdgeHandle(
            width: min(10, max(4, width * 0.28)),
            height: height,
            showGrip: width > showGripMinWidth
        )
        .highPriorityGesture(
            DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { val in
                    let signedDx = timelineTracksAreRTL ? -Double(val.translation.width) : Double(val.translation.width)
                    let deltaSec = signedDx / max(1e-6, pixelsPerSecond)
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
        return ZStack(alignment: .leading) {
            laneBackdrop(height: height, palette: p)
            ForEach(controller.coalescedAnnotationPills) { pill in
                let ann = pill.representative
                let target = TimelinePillDragState.Target.annotation(ann.id)
                let origStart = pill.startSec
                let origEnd = max(origStart + 0.25, pill.endSec)
                let span = resolvedPillSpan(target: target, startSec: origStart, endSec: origEnd)
                let w = max(32, CGFloat((span.endSec - span.startSec) * pixelsPerSecond))
                let x = pillX(forStartSec: span.startSec, width: w)
                let isDraggingMove = pillDrag?.target == target && pillDrag?.mode == .move && pillDrag?.didDrag == true

                candyPill(
                    icon: "message-square",
                    fallback: "text.bubble",
                    title: ann.textContent ?? ann.content,
                    topColor: Color(hex: "#fde088"),
                    bottomColor: p.annotation,
                    selected: pill.ids.contains { controller.selection == .annotation(id: $0) },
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
                            controller.resizeAnnotationRegion(id: ann.id, newStartMs: newStart * 1000.0, newEndMs: newEnd * 1000.0)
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
                            controller.resizeAnnotationRegion(id: ann.id, newStartMs: newStart * 1000.0, newEndMs: newEnd * 1000.0)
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
                            controller.resizeAnnotationRegion(id: ann.id, newStartMs: newStart * 1000.0, newEndMs: newEnd * 1000.0)
                        }
                    )
                }
                .contextMenu {
                    Button(i18n.pick(en: "Delete annotation", fr: "Supprimer l’annotation", fa: "حذف نشانه‌گذاری"), role: .destructive) {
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
        return ZStack(alignment: .leading) {
            laneBackdrop(height: height, palette: p)
            ForEach(Array(controller.document.timeline.speedRanges.enumerated()), id: \.offset) { idx, spd in
                let target = TimelinePillDragState.Target.speed(idx)
                let origStart = spd.startSec
                let origEnd = max(origStart + 0.25, spd.endSec)
                let span = resolvedPillSpan(target: target, startSec: origStart, endSec: origEnd)
                let dur = max(0.1, span.endSec - span.startSec)
                let w = max(32, CGFloat(dur * pixelsPerSecond))
                let x = pillX(forStartSec: span.startSec, width: w)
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
                            controller.resizeSpeedRegion(index: idx, newStartSec: newStart, newEndSec: newEnd)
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
                            controller.resizeSpeedRegion(index: idx, newStartSec: newStart, newEndSec: newEnd)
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
                            controller.resizeSpeedRegion(index: idx, newStartSec: newStart, newEndSec: newEnd)
                        }
                    )
                }
                .contextMenu {
                    Button(i18n.pick(en: "Delete speed segment", fr: "Supprimer le changement de vitesse", fa: "حذف بخش تغییر سرعت"), role: .destructive) {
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
                let x = pillX(forStartSec: span.startSec, width: w)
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
                    Button(i18n.pick(en: "Restore cut", fr: "Rétablir", fa: "بازگردانی برش")) {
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
        return ZStack(alignment: .leading) {
            laneBackdrop(height: height, palette: p)
            ForEach(controller.coalescedZoomPills) { pill in
                let zoom = pill.representative
                let target = TimelinePillDragState.Target.zoom(zoom.id)
                let origStart = pill.startSec
                let origEnd = max(origStart + 0.25, pill.endSec)
                let span = resolvedPillSpan(target: target, startSec: origStart, endSec: origEnd)
                let w = max(32, CGFloat((span.endSec - span.startSec) * pixelsPerSecond))
                let x = pillX(forStartSec: span.startSec, width: w)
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
                    selected: pill.ids.contains { controller.selection == .zoom(id: $0) },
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
                            controller.resizeZoomRegion(id: zoom.id, newStartMs: newStart * 1000.0, newEndMs: newEnd * 1000.0)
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
                            controller.resizeZoomRegion(id: zoom.id, newStartMs: newStart * 1000.0, newEndMs: newEnd * 1000.0)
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
                            controller.resizeZoomRegion(id: zoom.id, newStartMs: newStart * 1000.0, newEndMs: newEnd * 1000.0)
                        }
                    )
                }
                .contextMenu {
                    Button(i18n.pick(en: "Delete zoom", fr: "Supprimer le zoom", fa: "حذف بزرگ‌نمایی"), role: .destructive) {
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
                            .environment(\.layoutDirection, i18n.layoutDirection)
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
                    let w = max(32, CGFloat((span.endSec - span.startSec) * pixelsPerSecond))
                    let x = pillX(forStartSec: span.startSec, width: w)
                    let selected = controller.selection == .layoutRegion(id: region.id)
                    let defaultAnchorKebab = AppDocumentController.webcamAnchorKebab(from: controller.composition.webcamAnchor)
                    let effectiveAnchor = region.preset == .pictureInPicture ? (region.pipAnchor ?? defaultAnchorKebab) : nil
                    let title = i18n.layoutRegionLabel(preset: region.preset, pipAnchorKebab: effectiveAnchor)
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
                                .help(osNative: i18n.pick(en: "Remove this change", fr: "Retirer ce changement", fa: "حذف این تغییر"))
                            }
                            .frame(width: w, height: height)
                        }
                    }
                    .contextMenu {
                        let canDelete = (controller.coalescedLayoutPills.firstIndex(where: { $0.contains(id: region.id) }) ?? 0) > 0
                        ForEach(LayoutTileChoice.allCases) { tile in
                            Button {
                                controller.setLayoutRegionPreset(
                                    id: region.id,
                                    preset: tile.preset,
                                    pipAnchor: tile.pipAnchorKebab
                                )
                            } label: {
                                Text(i18n.layoutTileLabel(tile))
                            }
                        }
                        if canDelete {
                            Divider()
                            Button(i18n.pick(en: "Remove this change", fr: "Retirer ce changement", fa: "حذف این تغییر"), role: .destructive) {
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
        controller.document.audioTracks.filter { $0.kind != .voiceover }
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
                    .environment(\.layoutDirection, i18n.layoutDirection)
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
                    let w = max(36, CGFloat((span.endSec - span.startSec) * pixelsPerSecond))
                    let x = pillX(forStartSec: span.startSec, width: w)
                    let topColor = track.muted ? p.muted : Color(hex: "#f9a8d4")
                    let bottomColor = track.muted ? p.muted : p.audioPill
                    let isDraggingMove = pillDrag?.target == target && pillDrag?.mode == .move && pillDrag?.didDrag == true

                    let isPillOverlayActive = hoveredAudioTrackId == track.id
                        || (controller.levelStretch?.matchesCard(id: track.id, isClip: false) ?? false)

                    candyPill(
                        icon: "music",
                        fallback: "music.note",
                        title: controller.mode == .edit ? nil : track.label,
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
                    .onHover { hovering in
                        if hovering {
                            hoveredAudioTrackId = track.id
                            setStripMoveHelp(true)
                        } else if hoveredAudioTrackId == track.id {
                            hoveredAudioTrackId = nil
                            setStripMoveHelp(false)
                        }
                    }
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
                        audioTrackContextMenuItems(track: track, fr: fr)
                    }
                    .overlay(alignment: .topLeading) {
                        if controller.mode == .edit {
                            LevelLines(
                                controller: controller,
                                narration: controller.narration,
                                i18n: i18n,
                                id: track.id,
                                isClip: false,
                                title: track.label,
                                isVoiceover: false,
                                size: CGSize(width: w, height: pillH),
                                cornerRadius: 7,
                                showing: shownPart(x: x, width: w),
                                interactive: true,
                                cardHovered: hoveredAudioTrackId == track.id,
                                isOverlayActive: hasBlockingOverlay,
                                onFallbackTap: {
                                    resignTextFocus()
                                    controller.selection = .audioTrack(id: track.id)
                                },
                                buildFallbackContextMenu: {
                                    buildAudioTrackFallbackContextMenu(track: track, fr: fr)
                                }
                            )
                        }
                    }
                    .offset(x: x)
                    .zIndex(isPillOverlayActive ? 3 : 0)
                }
            }
        }
        .frame(width: usableTrackWidth, height: height, alignment: .leading)
    }

    @ViewBuilder
    private func audioTrackContextMenuItems(track: AxcutAudioTrackModel, fr: Bool) -> some View {
        if controller.splitTarget(at: controller.timelineSec, selected: .audioTrack(id: track.id)) == track.id {
            Button(i18n.string("timeline.toolbar.splitAtPlayhead")) {
                resignTextFocus()
                controller.splitClip(selected: .audioTrack(id: track.id))
            }
        }
        Button(track.muted
            ? i18n.pick(en: "Unmute", fr: "Réactiver le son", fa: "وصل صدا")
            : i18n.pick(en: "Mute", fr: "Couper le son", fa: "بی‌صدا")) {
            controller.mutate { doc in
                if let idx = doc.audioTracks.firstIndex(where: { $0.id == track.id }) {
                    doc.audioTracks[idx].muted.toggle()
                }
            }
        }
        Button(i18n.pick(en: "Delete audio track", fr: "Supprimer la piste audio", fa: "حذف لایهٔ صدا"), role: .destructive) {
            controller.deleteAudioTrack(id: track.id)
        }
    }

    @MainActor
    private func buildAudioTrackFallbackContextMenu(track: AxcutAudioTrackModel, fr: Bool) -> NSMenu {
        let isMuted = controller.document.audioTracks.first(where: { $0.id == track.id })?.muted ?? track.muted
        var items: [LevelNativeMenuItem] = []
        if controller.splitTarget(at: controller.timelineSec, selected: .audioTrack(id: track.id)) == track.id {
            items.append(LevelNativeMenuItem(title: i18n.string("timeline.toolbar.splitAtPlayhead")) {
                resignTextFocus()
                controller.splitClip(selected: .audioTrack(id: track.id))
            })
        }
        items.append(LevelNativeMenuItem(
            title: isMuted
                ? i18n.pick(en: "Unmute", fr: "Réactiver le son", fa: "وصل صدا")
                : i18n.pick(en: "Mute", fr: "Couper le son", fa: "بی‌صدا")
        ) {
            controller.mutate { doc in
                if let idx = doc.audioTracks.firstIndex(where: { $0.id == track.id }) {
                    doc.audioTracks[idx].muted.toggle()
                }
            }
        })
        items.append(LevelNativeMenuItem(
            title: i18n.pick(en: "Delete audio track", fr: "Supprimer la piste audio", fa: "حذف لایهٔ صدا"),
            isDestructive: true
        ) {
            controller.deleteAudioTrack(id: track.id)
        })
        return LevelNativeMenuItem.buildMenu(items: items)
    }

    @ViewBuilder
    private func clipContextMenuItems(clip: AxcutClipModel, hold: Bool, fr: Bool) -> some View {
        let asset = hold ? nil : controller.document.assets.first(where: { $0.id == clip.assetId })
        Button(i18n.pick(en: "Edit clip…", fr: "Modifier le clip…", fa: "ویرایش کلیپ…")) {
            resignTextFocus()
            controller.selection = .clip(id: clip.id)
            if !hold {
                onEditClip(clip.id)
            }
        }
        .disabled(hold)
        if controller.splitTarget(at: controller.timelineSec, selected: .clip(id: clip.id)) == clip.id {
            Button(i18n.string("timeline.toolbar.splitAtPlayhead")) {
                resignTextFocus()
                controller.splitClip(selected: .clip(id: clip.id))
            }
        }
        Button(i18n.pick(en: "Duplicate", fr: "Dupliquer", fa: "تکثیر")) {
            _ = controller.applyCoreCommand(["type": "editNarration", "edit": ["op": "duplicate", "clipId": clip.id]])
        }
        if let asset, !asset.originalPath.isEmpty {
            Divider()
            Button(i18n.string("editor.contextMenu.revealInFinder", fallback: "Reveal in Finder")) {
                NativeFileActions.revealInFinder(path: asset.originalPath, i18n: i18n, services: services)
            }
            if let camPath = asset.cameraTrack?.sourcePath, !camPath.isEmpty {
                Button(i18n.string("editor.contextMenu.showWebcamInFolder", fallback: "Show webcam file in folder")) {
                    NativeFileActions.revealInFinder(path: camPath, i18n: i18n, services: services)
                }
            }
            Button(i18n.string("editor.contextMenu.copyFilePath", fallback: "Copy file path")) {
                NativeFileActions.copyFilePath(asset.originalPath, i18n: i18n, services: services)
            }
            Button(i18n.string("editor.contextMenu.saveRawCopy", fallback: "Save a copy of the original…")) {
                NativeFileActions.saveRawCopyWithPanel(sourcePath: asset.originalPath, i18n: i18n, services: services)
            }
            Divider()
        }
        Button(i18n.pick(en: "Remove clip", fr: "Supprimer le clip", fa: "حذف کلیپ"), role: .destructive) {
            _ = controller.applyCoreCommand(["type": "deleteClip", "clipId": clip.id])
            if controller.selection == .clip(id: clip.id) {
                controller.selection = nil
            }
        }
    }

    @MainActor
    private func buildClipFallbackContextMenu(clip: AxcutClipModel, hold: Bool, fr: Bool) -> NSMenu {
        let asset = hold ? nil : controller.document.assets.first(where: { $0.id == clip.assetId })
        var items: [LevelNativeMenuItem] = [
            LevelNativeMenuItem(
                title: i18n.pick(en: "Edit clip…", fr: "Modifier le clip…", fa: "ویرایش کلیپ…"),
                isEnabled: !hold
            ) {
                resignTextFocus()
                controller.selection = .clip(id: clip.id)
                if !hold {
                    onEditClip(clip.id)
                }
            },
        ]
        if controller.splitTarget(at: controller.timelineSec, selected: .clip(id: clip.id)) == clip.id {
            items.append(LevelNativeMenuItem(title: i18n.string("timeline.toolbar.splitAtPlayhead")) {
                resignTextFocus()
                controller.splitClip(selected: .clip(id: clip.id))
            })
        }
        items.append(LevelNativeMenuItem(title: i18n.pick(en: "Duplicate", fr: "Dupliquer", fa: "تکثیر")) {
            _ = controller.applyCoreCommand(["type": "editNarration", "edit": ["op": "duplicate", "clipId": clip.id]])
        })
        if let asset, !asset.originalPath.isEmpty {
            items.append(LevelNativeMenuItem(
                title: i18n.string("editor.contextMenu.revealInFinder", fallback: "Reveal in Finder")
            ) {
                NativeFileActions.revealInFinder(path: asset.originalPath, i18n: i18n, services: services)
            })
            if let camPath = asset.cameraTrack?.sourcePath, !camPath.isEmpty {
                items.append(LevelNativeMenuItem(
                    title: i18n.string("editor.contextMenu.showWebcamInFolder", fallback: "Show webcam file in folder")
                ) {
                    NativeFileActions.revealInFinder(path: camPath, i18n: i18n, services: services)
                })
            }
            items.append(LevelNativeMenuItem(
                title: i18n.string("editor.contextMenu.copyFilePath", fallback: "Copy file path")
            ) {
                NativeFileActions.copyFilePath(asset.originalPath, i18n: i18n, services: services)
            })
            items.append(LevelNativeMenuItem(
                title: i18n.string("editor.contextMenu.saveRawCopy", fallback: "Save a copy of the original…")
            ) {
                NativeFileActions.saveRawCopyWithPanel(sourcePath: asset.originalPath, i18n: i18n, services: services)
            })
        }
        items.append(LevelNativeMenuItem(
            title: i18n.pick(en: "Remove clip", fr: "Supprimer le clip", fa: "حذف کلیپ"),
            isDestructive: true
        ) {
            _ = controller.applyCoreCommand(["type": "deleteClip", "clipId": clip.id])
            if controller.selection == .clip(id: clip.id) {
                controller.selection = nil
            }
        })
        return LevelNativeMenuItem.buildMenu(items: items)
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
                let x = pillX(forStartSec: clip.timelineStartSec, width: w)
                let hold = clip.insertedSpeech != nil
                let isEditing = controller.mode == .edit
                let stripH = LevelLane.clipGrip(height)
                let showEditButton = w > 40
                let showDeleteButton = w >= 76
                let cornerRadius = min(12, w / 3)
                let color = hold ? Color(hex: "#b789f4") : p.clipHighlight
                let base = hold ? Color(hex: "#9361e3") : p.brand
                let hasOthers = !(controller.narration.waves.first { $0.clipId == clip.id }?.others.isEmpty ?? true)
                let voiceLaneH = hasOthers ? ((height - stripH) * 0.5).rounded() : (height - stripH)
                let isClipOverlayActive = hoveredClipId == clip.id
                    || (controller.levelStretch?.matchesCard(id: clip.id, isClip: true) ?? false)

                let selectClipAction = {
                    resignTextFocus()
                    controller.selection = .clip(id: clip.id)
                }
                let doubleTapClipAction = {
                    resignTextFocus()
                    controller.selection = .clip(id: clip.id)
                    if !hold {
                        onEditClip(clip.id)
                    }
                }
                let clipReorderGesture = DragGesture(minimumDistance: 0, coordinateSpace: .global)
                    .onChanged { value in
                        if clips.count > 1 && (clipDidDrag || abs(value.translation.width) >= 4) {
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
                            let signedDx = timelineTracksAreRTL ? -value.translation.width : value.translation.width
                            let mid = clip.timelineStartSec + dur / 2 + Double(signedDx) / max(1e-6, pixelsPerSecond)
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

                ZStack(alignment: .topLeading) {
                    // 1. Card gradient surface + prospective speech dots inside voice lane
                    LinearGradient(colors: [color, base], startPoint: .top, endPoint: .bottom)
                        .frame(width: w, height: height)
                        .overlay(alignment: .topLeading) {
                            ClipSpeechGuide(
                                narration: controller.narration, start: clip.timelineStartSec,
                                end: clip.timelineEndSec, pixelsPerSecond: pixelsPerSecond
                            )
                            .frame(width: w, height: max(8, voiceLaneH - 4))
                            .offset(y: stripH + 2)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                        }
                        .clipShape(RoundedRectangle(cornerRadius: cornerRadius))
                        .shadow(color: .black.opacity(lifted ? 0.35 : 0), radius: 8, y: 6)
                        .contentShape(RoundedRectangle(cornerRadius: cornerRadius))
                        .osCursor(lifted ? .grabActive : .interactive)
                        .gesture(clipReorderGesture, including: isEditing ? .none : .all)
                        .conditionalContextMenu(!isEditing) {
                            clipContextMenuItems(clip: clip, hold: hold, fr: fr)
                        }

                    // 2. Live-scaled clip waveforms (clipped) + hover level lines, open rings, dB readout & stretch bar (unclipped)
                    LevelLines(
                        controller: controller,
                        narration: controller.narration,
                        i18n: i18n,
                        id: clip.id,
                        isClip: true,
                        size: CGSize(width: w, height: height),
                        cornerRadius: cornerRadius,
                        showing: shownPart(x: x, width: w),
                        interactive: isEditing,
                        cardHovered: hoveredClipId == clip.id,
                        isOverlayActive: hasBlockingOverlay,
                        onFallbackTap: selectClipAction,
                        onFallbackDoubleTap: doubleTapClipAction,
                        buildFallbackContextMenu: {
                            buildClipFallbackContextMenu(clip: clip, hold: hold, fr: fr)
                        }
                    )

                    // 3. Top strip: translucent dark bar, duration, 2x5 handle dots, Pencil & Trash buttons.
                    // Dragging the strip reorders the clip; clicking selects or double-clicks it.
                    clipTopStrip(
                        width: w,
                        stripH: stripH,
                        cornerRadius: cornerRadius,
                        durationText: formatDetailedTimecode(dur),
                        hold: hold,
                        showEditButton: showEditButton,
                        showDeleteButton: showDeleteButton,
                        lifted: lifted,
                        fr: fr,
                        palette: p,
                        onEdit: {
                            resignTextFocus()
                            controller.selection = .clip(id: clip.id)
                            if !hold {
                                onEditClip(clip.id)
                            }
                        },
                        onDelete: {
                            resignTextFocus()
                            _ = controller.applyCoreCommand(["type": "deleteClip", "clipId": clip.id])
                            if controller.selection == .clip(id: clip.id) {
                                controller.selection = nil
                            }
                        },
                        onHoverChange: { hovering in
                            if hovering {
                                hoveredClipId = clip.id
                                setStripMoveHelp(true)
                            } else if hoveredClipId == clip.id {
                                hoveredClipId = nil
                                setStripMoveHelp(false)
                            }
                        },
                        reorderGesture: clipReorderGesture
                    )
                    .contextMenu {
                        clipContextMenuItems(clip: clip, hold: hold, fr: fr)
                    }

                    // 4. Crisp card outline on top of strip & waves
                    RoundedRectangle(cornerRadius: cornerRadius)
                        .stroke(selected || lifted ? Color.white : Color.black.opacity(0.16), lineWidth: selected || lifted ? 2 : 1)
                        .frame(width: w, height: height)
                        .allowsHitTesting(false)
                }
                .help(osNative: "#\(idx + 1) · \(formatDetailedTimecode(dur))")
                .offset(x: x + (lifted ? clipShift : 0), y: lifted ? -7 : 0)
                .zIndex(lifted ? 5 : (isClipOverlayActive ? 3 : 0))
            }
        }
        .frame(width: usableTrackWidth, height: height, alignment: .leading)
    }

    @ViewBuilder
    private func clipTopStrip<G: Gesture>(
        width: CGFloat,
        stripH: CGFloat,
        cornerRadius: CGFloat,
        durationText: String,
        hold: Bool,
        showEditButton: Bool,
        showDeleteButton: Bool,
        lifted: Bool,
        fr: Bool,
        palette p: ResolvedThemePalette,
        onEdit: @escaping () -> Void,
        onDelete: @escaping () -> Void,
        onHoverChange: @escaping (Bool) -> Void,
        reorderGesture: G
    ) -> some View {
        let ink = Color(hex: "#0b1220")
        let buttonsCount = (showEditButton ? 1 : 0) + (showDeleteButton ? 1 : 0)
        let buttonsSpan: CGFloat = buttonsCount > 0
            ? 5.0 + CGFloat(buttonsCount) * stripH + CGFloat(max(0, buttonsCount - 1)) * 4.0
            : 0.0
        let buttonsStart = width - buttonsSpan
        let estLabelW = CGFloat(durationText.count) * 6.8
        let showLabel = (9.0 + estLabelW + 4.0) <= buttonsStart
        let midX = width * 0.5
        let showDots = (midX - 16.0) >= (showLabel ? (9.0 + estLabelW) : 9.0) && (midX + 16.0) <= buttonsStart

        ZStack(alignment: .topLeading) {
            // Translucent dark strip matching top corners of the clip card
            RoundedRectangle(cornerRadius: cornerRadius)
                .fill(ink.opacity(0.22))
                .frame(width: width, height: stripH + cornerRadius * 2.0)
                .frame(width: width, height: stripH, alignment: .top)
                .clipped()
                .contentShape(Rectangle())
                .osCursor(lifted ? .grabActive : .interactive)
                .onHover(perform: onHoverChange)
                .gesture(reorderGesture)

            // Center 2x5 grip dots
            if showDots {
                Canvas { context, size in
                    let cy = size.height * 0.5
                    let cx = size.width * 0.5
                    for row in [-2.0, 2.0] {
                        for col in -2...2 {
                            let dot = CGRect(x: cx + CGFloat(col) * 5.0 - 1.2, y: cy + CGFloat(row) - 1.2, width: 2.4, height: 2.4)
                            context.fill(Path(ellipseIn: dot), with: .color(ink.opacity(0.65)))
                        }
                    }
                }
                .frame(width: width, height: stripH)
                .allowsHitTesting(false)
            }

            // Left duration + right Pencil & Trash strip buttons
            HStack(spacing: 4) {
                if showLabel {
                    Text(durationText)
                        .font(.system(size: 11, weight: .semibold))
                        .monospacedDigit()
                        .foregroundStyle(hold ? Color(hex: "#f8fafc") : ink)
                        .lineLimit(1)
                        .padding(.leading, 9)
                        .allowsHitTesting(false)
                }
                Spacer(minLength: 0)
                if showEditButton {
                    ClipStripIconButton(
                        icon: hold ? "sparkles" : "pencil",
                        fallback: hold ? "sparkles" : "pencil",
                        size: stripH,
                        normalColor: ink,
                        hoverColor: ink,
                        help: hold
                            ? i18n.pick(en: "Edit inserted speech", fr: "Modifier le discours inséré", fa: "ویرایش گفتار درج‌شده")
                            : i18n.string("editor.editClipDialog.title", fallback: i18n.string("inspector.editClip")),
                        action: onEdit
                    )
                }
                if showDeleteButton {
                    ClipStripIconButton(
                        icon: "trash-2",
                        fallback: "trash",
                        size: stripH,
                        normalColor: ink,
                        hoverColor: p.danger,
                        help: hold
                            ? i18n.pick(en: "Delete inserted speech & rejoin clip", fr: "Supprimer le discours inséré et réunir le clip", fa: "حذف گفتار درج‌شده و اتصال دوبارهٔ کلیپ")
                            : i18n.pick(en: "Delete clip", fr: "Supprimer le clip", fa: "حذف کلیپ"),
                        action: onDelete
                    )
                }
            }
            .padding(.trailing, buttonsCount > 0 ? 5 : 0)
            .frame(width: width, height: stripH, alignment: .leading)
        }
        .frame(width: width, height: stripH, alignment: .topLeading)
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
                            let rawFrac = Double(val.location.x / max(1, barW))
                            let targetFrac = timelineTracksAreRTL ? (1.0 - rawFrac) : rawFrac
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
                color: p.playhead,
                isRTL: timelineTracksAreRTL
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
                            let signedDx = timelineTracksAreRTL ? -val.translation.width : val.translation.width
                            viewport = TimelineViewportMath.draggingNavigatorThumb(
                                initial: base,
                                deltaPx: signedDx,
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
                                    viewport = timelineTracksAreRTL
                                        ? TimelineViewportMath.draggingNavigatorTrailingEdge(
                                            initial: base,
                                            deltaPx: -val.translation.width,
                                            barWidth: barW
                                        )
                                        : TimelineViewportMath.draggingNavigatorLeadingEdge(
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
                                    viewport = timelineTracksAreRTL
                                        ? TimelineViewportMath.draggingNavigatorLeadingEdge(
                                            initial: base,
                                            deltaPx: -val.translation.width,
                                            barWidth: barW
                                        )
                                        : TimelineViewportMath.draggingNavigatorTrailingEdge(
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
                .offset(x: timelineTracksAreRTL ? (barW - thumb.x - thumb.width) : thumb.x)
        }
        .frame(width: barW, height: barH, alignment: .leading)
    }

    private func candyPill(
        icon: String,
        fallback: String,
        title: String?,
        topColor: Color,
        bottomColor: Color,
        selected: Bool,
        width: CGFloat,
        height: CGFloat,
        palette p: ResolvedThemePalette
    ) -> some View {
        HStack(spacing: 5) {
            if let title {
                LucideIconView(icon, size: 12, strokeWidth: 2.0, fallback: fallback)
                    .foregroundStyle(Color(hex: "#0b1220"))
                Text(title)
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(Color(hex: "#0b1220"))
                    .lineLimit(1)
            }
        }
        .environment(\.layoutDirection, i18n.layoutDirection)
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

/// Isolated clickable timecode readout observing `PlaybackClockStore` (`MAC-P0-1`)
/// and toggling between raw timeline time and exported output time (`#1806`).
/// `programmeDuration` is passed by value from `V4TimelineView` so trim/cut restores
/// immediately update the total duration even when the playhead does not move (TS-10).
@MainActor
private struct TimelineTimecodeReadoutView: View {
    let controller: AppDocumentController
    @ObservedObject var clock: PlaybackClockStore
    @ObservedObject var services: AppServicesStore
    @ObservedObject var i18n: LocalizationManager
    let programmeDuration: Double
    let palette: ResolvedThemePalette

    var body: some View {
        let _ = programmeDuration
        let mode = services.transportClockMode
        let readout = controller.transportClockReadout(rawSec: clock.timelineSec, mode: mode)
        let shownCurrent = V4TimelineView.formatTimecode(readout.shownCurrentSec)
        let shownTotal = V4TimelineView.formatTimecode(readout.shownTotalSec)
        let tooltip: String = {
            if mode.isOutput {
                return i18n.string(
                    "editor.transport.timelineClockHint",
                    fallback: "Time in the exported video, after cuts and speed changes. Click to show timeline time"
                )
            }
            let outPos = V4TimelineView.formatTimecode(readout.outputCurrentSec)
            let outLen = V4TimelineView.formatTimecode(readout.outputTotalSec)
            return i18n.string(
                "editor.transport.outputClockHint",
                fallback: "In the exported video: {{position}} / {{length}}. Click to show this time instead"
            )
            .replacingOccurrences(of: "{{position}}", with: outPos)
            .replacingOccurrences(of: "{{length}}", with: outLen)
        }()

        Button {
            services.toggleTransportClockMode()
        } label: {
            HStack(spacing: 4) {
                Text(shownCurrent)
                    .foregroundStyle(palette.fg)
                Text("/")
                    .foregroundStyle(palette.meta)
                Text(shownTotal)
                    .foregroundStyle(palette.muted)
                if mode.isOutput {
                    Text(i18n.string("editor.transport.output", fallback: "Output"))
                        .font(.system(size: 9.5, weight: .semibold))
                        .foregroundStyle(palette.brand)
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1.5)
                        .background(palette.accentSoft, in: Capsule())
                }
            }
            .font(.system(size: 13.5, weight: .medium))
            .monospacedDigit()
            .fixedSize(horizontal: true, vertical: false)
            .padding(.horizontal, 5)
            .padding(.vertical, 2)
            .contentShape(RoundedRectangle(cornerRadius: 6))
        }
        .buttonStyle(.osPlain)
        .osInteractiveCursor()
        .help(osNative: tooltip)
        .accessibilityLabel(
            mode.isOutput
                ? i18n.string("editor.transport.outputClock", fallback: "Exported video time")
                : "\(shownCurrent) / \(shownTotal)"
        )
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
    var isRTL: Bool = false

    var body: some View {
        let localX = playheadClock.activeLocalX
            ?? V4TimelineView.scrubOverlayLocalX(
                timeSec: clock.timelineSec,
                scrollOffsetPx: scrollOffsetPx,
                pixelsPerSecond: pixelsPerSecond,
                usableTrackWidth: usableTrackWidth,
                isRTL: isRTL
            )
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
    var isRTL: Bool = false

    var body: some View {
        let rawX = max(1, min(barWidth - 2, CGFloat(clock.timelineSec / max(0.001, timelineDuration)) * barWidth))
        let playheadX = isRTL ? max(1, min(barWidth - 2, barWidth - rawX)) : rawX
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

private struct ClipStripIconButton: View {
    let icon: String
    let fallback: String
    let size: CGFloat
    let normalColor: Color
    let hoverColor: Color
    let help: String
    let action: () -> Void

    @State private var isHovered: Bool = false

    var body: some View {
        Button(action: action) {
            LucideIconView(icon, size: 11.5, strokeWidth: 2.0, fallback: fallback)
                .foregroundStyle(isHovered ? hoverColor : normalColor)
                .frame(width: size, height: size)
                .background(
                    isHovered ? Color.white.opacity(0.45) : Color.clear,
                    in: RoundedRectangle(cornerRadius: 5)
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

private extension View {
    @ViewBuilder
    func conditionalContextMenu<MenuItems: View>(
        _ enabled: Bool,
        @ViewBuilder menuItems: () -> MenuItems
    ) -> some View {
        if enabled {
            contextMenu(menuItems: menuItems)
        } else {
            self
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

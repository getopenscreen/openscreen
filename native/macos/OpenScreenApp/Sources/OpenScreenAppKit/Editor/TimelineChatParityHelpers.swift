import AppKit
import AVFoundation
import Foundation
import OpenScreenCoreBridge
import SwiftUI

// MARK: - Timeline Zoom & Navigator Viewport Math

/// Pure, deterministic horizontal viewport model shared by `V4TimelineView`'s ruler,
/// tracks, zoom controls (`1.0x...12.0x`), and interactive bottom navigator bar.
public struct TimelineViewportMath: Equatable, Sendable {
    public static let minZoom: Double = 1.0
    public static let maxZoom: Double = 12.0

    public var zoomMultiplier: Double
    /// Normalized leading edge of the visible window within `0.0 ... (1.0 - visibleFraction)`.
    public var scrollOffsetFrac: Double

    public init(zoomMultiplier: Double = 1.0, scrollOffsetFrac: Double = 0.0) {
        let clampedZoom = Self.clampZoom(zoomMultiplier)
        let visibleFrac = 1.0 / clampedZoom
        let maxScroll = max(0.0, 1.0 - visibleFrac)
        self.zoomMultiplier = clampedZoom
        self.scrollOffsetFrac = min(maxScroll, max(0.0, scrollOffsetFrac.isFinite ? scrollOffsetFrac : 0.0))
    }

    public static func clampZoom(_ value: Double) -> Double {
        guard value.isFinite else { return minZoom }
        return min(maxZoom, max(minZoom, value))
    }

    public var visibleFraction: Double {
        1.0 / zoomMultiplier
    }

    public var visibleEndFrac: Double {
        min(1.0, scrollOffsetFrac + visibleFraction)
    }

    public var maxScrollOffsetFrac: Double {
        max(0.0, 1.0 - visibleFraction)
    }

    public mutating func setZoom(_ nextZoom: Double, anchorViewportFrac: Double = 0.5) {
        let clampedAnchor = min(1.0, max(0.0, anchorViewportFrac.isFinite ? anchorViewportFrac : 0.5))
        let contentAnchor = scrollOffsetFrac + clampedAnchor * visibleFraction
        let clampedZoom = Self.clampZoom(nextZoom)
        let nextVisible = 1.0 / clampedZoom
        let nextMaxScroll = max(0.0, 1.0 - nextVisible)
        let nextScroll = contentAnchor - clampedAnchor * nextVisible
        zoomMultiplier = clampedZoom
        scrollOffsetFrac = min(nextMaxScroll, max(0.0, nextScroll))
    }

    public mutating func zoomIn(factor: Double = 1.35, anchorViewportFrac: Double = 0.5) {
        setZoom(zoomMultiplier * factor, anchorViewportFrac: anchorViewportFrac)
    }

    public mutating func zoomOut(factor: Double = 1.35, anchorViewportFrac: Double = 0.5) {
        setZoom(zoomMultiplier / factor, anchorViewportFrac: anchorViewportFrac)
    }

    public mutating func fitAll() {
        zoomMultiplier = Self.minZoom
        scrollOffsetFrac = 0.0
    }

    public mutating func panByFraction(_ deltaFrac: Double) {
        guard deltaFrac.isFinite else { return }
        scrollOffsetFrac = min(maxScrollOffsetFrac, max(0.0, scrollOffsetFrac + deltaFrac))
    }

    public mutating func panByPixels(_ deltaPx: Double, trackWidth: CGFloat) {
        let fullWidth = max(1.0, Double(trackWidth) * zoomMultiplier)
        panByFraction(deltaPx / fullWidth)
    }

    public mutating func jumpToCenterFraction(_ targetFrac: Double) {
        let clamped = min(1.0, max(0.0, targetFrac.isFinite ? targetFrac : 0.0))
        let desiredStart = clamped - visibleFraction * 0.5
        scrollOffsetFrac = min(maxScrollOffsetFrac, max(0.0, desiredStart))
    }

    public mutating func revealTimeFractionIfOutside(_ timeFrac: Double) {
        let clamped = min(1.0, max(0.0, timeFrac.isFinite ? timeFrac : 0.0))
        if clamped < scrollOffsetFrac {
            scrollOffsetFrac = min(maxScrollOffsetFrac, max(0.0, clamped - visibleFraction * 0.1))
        } else if clamped > visibleEndFrac {
            scrollOffsetFrac = min(maxScrollOffsetFrac, max(0.0, clamped - visibleFraction * 0.9))
        }
    }

    public func navigatorThumbMetrics(barWidth: CGFloat, minThumbWidth: CGFloat = 34) -> (x: CGFloat, width: CGFloat) {
        let w = max(minThumbWidth, barWidth)
        let rawThumbW = w * CGFloat(visibleFraction)
        let thumbW = min(w, max(minThumbWidth, rawThumbW))
        let maxThumbX = max(0, w - thumbW)
        let progress = maxScrollOffsetFrac > 1e-6 ? (scrollOffsetFrac / maxScrollOffsetFrac) : 0.0
        let thumbX = maxThumbX * CGFloat(min(1.0, max(0.0, progress)))
        return (thumbX, thumbW)
    }

    public static func draggingNavigatorThumb(
        initial: TimelineViewportMath,
        deltaPx: CGFloat,
        barWidth: CGFloat,
        minThumbWidth: CGFloat = 34
    ) -> TimelineViewportMath {
        guard initial.maxScrollOffsetFrac > 1e-6 else { return initial }
        let metrics = initial.navigatorThumbMetrics(barWidth: barWidth, minThumbWidth: minThumbWidth)
        let maxThumbX = max(1.0, barWidth - metrics.width)
        let nextThumbX = min(maxThumbX, max(0.0, metrics.x + deltaPx))
        let progress = Double(nextThumbX / maxThumbX)
        return TimelineViewportMath(
            zoomMultiplier: initial.zoomMultiplier,
            scrollOffsetFrac: progress * initial.maxScrollOffsetFrac
        )
    }

    public static func draggingNavigatorLeadingEdge(
        initial: TimelineViewportMath,
        deltaPx: CGFloat,
        barWidth: CGFloat
    ) -> TimelineViewportMath {
        let w = max(1.0, Double(barWidth))
        let minVisibleFrac = 1.0 / maxZoom
        let endFrac = initial.visibleEndFrac
        let rawStart = initial.scrollOffsetFrac + Double(deltaPx) / w
        let clampedStart = min(endFrac - minVisibleFrac, max(0.0, rawStart))
        let nextVisible = max(minVisibleFrac, min(1.0, endFrac - clampedStart))
        let nextZoom = clampZoom(1.0 / nextVisible)
        return TimelineViewportMath(zoomMultiplier: nextZoom, scrollOffsetFrac: clampedStart)
    }

    public static func draggingNavigatorTrailingEdge(
        initial: TimelineViewportMath,
        deltaPx: CGFloat,
        barWidth: CGFloat
    ) -> TimelineViewportMath {
        let w = max(1.0, Double(barWidth))
        let minVisibleFrac = 1.0 / maxZoom
        let startFrac = initial.scrollOffsetFrac
        let rawEnd = initial.visibleEndFrac + Double(deltaPx) / w
        let clampedEnd = min(1.0, max(startFrac + minVisibleFrac, rawEnd))
        let nextVisible = max(minVisibleFrac, min(1.0, clampedEnd - startFrac))
        let nextZoom = clampZoom(1.0 / nextVisible)
        return TimelineViewportMath(zoomMultiplier: nextZoom, scrollOffsetFrac: startFrac)
    }
}

// MARK: - Timeline Layout Preset Mini Glyph

/// Compact visual preview glyph for `LayoutPresetModel` inside the timeline Change Layout popover.
struct TimelineLayoutPresetGlyph: View {
    let preset: LayoutPresetModel
    let active: Bool
    let palette: ResolvedThemePalette

    var body: some View {
        let accent = active ? palette.brand : palette.fg.opacity(palette.isDark ? 0.84 : 0.78)
        let secondaryFill = active
            ? palette.brand.opacity(0.32)
            : palette.fg.opacity(palette.isDark ? 0.30 : 0.24)
        ZStack {
            RoundedRectangle(cornerRadius: 3)
                .stroke(accent, lineWidth: 1.35)
                .frame(width: 24, height: 15)
            switch preset {
            case .pictureInPicture:
                Circle().fill(accent).frame(width: 5.5, height: 5.5).offset(x: 6.5, y: 2.5)
            case .dualFrame:
                HStack(spacing: 2) {
                    Rectangle().fill(secondaryFill).frame(width: 11, height: 11)
                    Rectangle().fill(accent).frame(width: 7, height: 11)
                }
            case .verticalStack:
                VStack(spacing: 1.5) {
                    Rectangle().fill(secondaryFill).frame(width: 18, height: 6)
                    Rectangle().fill(accent).frame(width: 18, height: 4)
                }
            case .cameraOnly:
                Rectangle().fill(accent).frame(width: 18, height: 11)
            case .noWebcam:
                Rectangle().fill(secondaryFill).frame(width: 18, height: 11)
            }
        }
    }
}

// MARK: - Live Timeline Voiceover Recorder (`AVAudioRecorder`)

/// Records live microphone voiceover audio into the active project/recordings folder
/// and inserts a real `.voiceover` audio region at the playhead via `AppDocumentController`.
@MainActor
public final class TimelineVoiceoverRecorder: ObservableObject {
    @Published public private(set) var isRecording: Bool = false
    @Published public private(set) var isRequestingPermission: Bool = false
    @Published public private(set) var elapsedSec: Double = 0.0
    @Published public private(set) var inputLevel: Float = 0.0
    @Published public private(set) var lastError: String?

    private var recorder: AVAudioRecorder?
    private var meterTimer: Timer?
    private var recordingURL: URL?
    private var startPlayheadSec: Double = 0.0
    private var targetProjectId: String?

    public init() {}

    public func startRecording(
        controller: AppDocumentController,
        services: AppServicesStore,
        isFrench: Bool
    ) {
        guard !isRecording && !isRequestingPermission else { return }
        let capturedStartSec = controller.timelineSec
        let capturedProjectId = controller.document.project.id
        lastError = nil
        isRequestingPermission = true

        Task { @MainActor [weak self] in
            let allowed = await AVCaptureDevice.requestAccess(for: .audio)
            guard let self else { return }
            self.isRequestingPermission = false
            guard allowed else {
                self.lastError = isFrench
                    ? "Autorisez l’accès au micro dans Réglages Système."
                    : "Allow microphone access in System Settings."
                return
            }
            guard controller.document.project.id == capturedProjectId else { return }

            do {
                let baseDir: URL
                if let projectURL = controller.currentProjectURL {
                    baseDir = projectURL.deletingLastPathComponent().appendingPathComponent("voiceovers", isDirectory: true)
                } else {
                    baseDir = services.recordingsDirectory.appendingPathComponent("voiceovers", isDirectory: true)
                }
                try FileManager.default.createDirectory(at: baseDir, withIntermediateDirectories: true)

                let stamp = Self.filenameTimestamp()
                let fileURL = baseDir.appendingPathComponent("Voiceover-\(stamp)-\(UUID().uuidString.prefix(4)).wav")
                let settings: [String: Any] = [
                    AVFormatIDKey: kAudioFormatLinearPCM,
                    AVSampleRateKey: 48_000.0,
                    AVNumberOfChannelsKey: 1,
                    AVLinearPCMBitDepthKey: 16,
                    AVLinearPCMIsFloatKey: false,
                    AVLinearPCMIsBigEndianKey: false,
                ]
                let mic = try AVAudioRecorder(url: fileURL, settings: settings)
                mic.isMeteringEnabled = true
                controller.stopPlayback()
                guard mic.prepareToRecord(), mic.record() else {
                    self.lastError = isFrench ? "Micro indisponible." : "Microphone unavailable."
                    return
                }

                self.recorder = mic
                self.recordingURL = fileURL
                self.startPlayheadSec = capturedStartSec
                self.targetProjectId = capturedProjectId
                self.elapsedSec = 0.0
                self.inputLevel = 0.0
                self.isRecording = true

                self.meterTimer?.invalidate()
                self.meterTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 30.0, repeats: true) { [weak self] _ in
                    Task { @MainActor [weak self] in
                        guard let self, let activeMic = self.recorder else { return }
                        activeMic.updateMeters()
                        let power = activeMic.averagePower(forChannel: 0)
                        self.inputLevel = min(1.0, max(0.0, (power + 60.0) / 60.0))
                        self.elapsedSec = max(self.elapsedSec, activeMic.currentTime)
                    }
                }
            } catch {
                self.lastError = error.localizedDescription
            }
        }
    }

    @discardableResult
    public func stopAndInsert(controller: AppDocumentController, isFrench: Bool) -> Bool {
        guard isRecording, let mic = recorder, let url = recordingURL else { return false }
        meterTimer?.invalidate()
        meterTimer = nil
        let recordedSec = mic.currentTime
        mic.stop()
        recorder = nil
        recordingURL = nil
        isRecording = false
        inputLevel = 0.0

        let audioFile = try? AVAudioFile(forReading: url)
        let fileDuration = audioFile.map { Double($0.length) / max(1.0, $0.fileFormat.sampleRate) } ?? recordedSec
        let finalDuration = max(recordedSec, fileDuration)
        elapsedSec = 0.0

        guard finalDuration >= 0.25 else {
            try? FileManager.default.removeItem(at: url)
            lastError = isFrench ? "Voix off trop courte. Réessayez." : "Voiceover too short. Try again."
            return false
        }
        guard targetProjectId == nil || controller.document.project.id == targetProjectId else {
            return false
        }

        let insertSec = max(0.0, startPlayheadSec)
        if abs(controller.timelineSec - insertSec) > 0.005 {
            controller.seek(to: insertSec)
        }
        let label = isFrench
            ? "Voix off (\(Self.shortDurationLabel(finalDuration)))"
            : "Voiceover (\(Self.shortDurationLabel(finalDuration)))"
        controller.addAudioTrack(
            kind: .voiceover,
            label: label,
            path: url.path,
            durationSec: finalDuration
        )
        lastError = nil
        return true
    }

    public func cancelRecording() {
        meterTimer?.invalidate()
        meterTimer = nil
        recorder?.stop()
        recorder = nil
        if let url = recordingURL {
            try? FileManager.default.removeItem(at: url)
        }
        recordingURL = nil
        isRecording = false
        isRequestingPermission = false
        elapsedSec = 0.0
        inputLevel = 0.0
    }

    private static func filenameTimestamp() -> String {
        let fmt = DateFormatter()
        fmt.locale = Locale(identifier: "en_US_POSIX")
        fmt.dateFormat = "yyyyMMdd-HHmmss"
        return fmt.string(from: Date())
    }

    private static func shortDurationLabel(_ sec: Double) -> String {
        String(format: "%.1fs", max(0.1, sec))
    }
}

// MARK: - Scoped Scroll-Wheel Pan / Zoom Event Monitor for Timeline

/// Non-intrusive background `NSViewRepresentable` that intercepts `Cmd/Ctrl+Scroll` (zoom)
/// and `Shift+Scroll` / horizontal trackpad scroll (pan) strictly when the pointer hovers
/// inside the timeline viewport.
struct TimelineScrollEventCaptureView: NSViewRepresentable {
    var enabled: Bool
    var trackInsetLeft: CGFloat
    var usableTrackWidth: CGFloat
    var onZoomDelta: @MainActor (Double, Double) -> Void
    var onPanPixels: @MainActor (Double) -> Bool

    func makeCoordinator() -> Coordinator {
        Coordinator(
            enabled: enabled,
            trackInsetLeft: trackInsetLeft,
            usableTrackWidth: usableTrackWidth,
            onZoomDelta: onZoomDelta,
            onPanPixels: onPanPixels
        )
    }

    func makeNSView(context: Context) -> ProbeNSView {
        let view = ProbeNSView()
        let coordinator = context.coordinator
        view.onDetach = { [weak coordinator] in
            coordinator?.detach()
        }
        coordinator.attach(to: view)
        return view
    }

    func updateNSView(_ nsView: ProbeNSView, context: Context) {
        let coordinator = context.coordinator
        coordinator.enabled = enabled
        coordinator.trackInsetLeft = trackInsetLeft
        coordinator.usableTrackWidth = usableTrackWidth
        coordinator.onZoomDelta = onZoomDelta
        coordinator.onPanPixels = onPanPixels
        if nsView.window != nil {
            coordinator.attach(to: nsView)
        }
    }

    static func dismantleNSView(_ nsView: ProbeNSView, coordinator: Coordinator) {
        nsView.onDetach = nil
        coordinator.detach()
    }

    @MainActor
    final class ProbeNSView: NSView {
        var onDetach: (() -> Void)?

        override func hitTest(_ point: NSPoint) -> NSView? {
            nil
        }

        override func viewWillMove(toWindow newWindow: NSWindow?) {
            super.viewWillMove(toWindow: newWindow)
            if newWindow == nil {
                onDetach?()
            }
        }
    }

    @MainActor
    final class Coordinator {
        var enabled: Bool
        var trackInsetLeft: CGFloat
        var usableTrackWidth: CGFloat
        var onZoomDelta: @MainActor (Double, Double) -> Void
        var onPanPixels: @MainActor (Double) -> Bool

        private weak var hostView: NSView?
        private var scrollMonitor: Any?

        init(
            enabled: Bool,
            trackInsetLeft: CGFloat,
            usableTrackWidth: CGFloat,
            onZoomDelta: @escaping @MainActor (Double, Double) -> Void,
            onPanPixels: @escaping @MainActor (Double) -> Bool
        ) {
            self.enabled = enabled
            self.trackInsetLeft = trackInsetLeft
            self.usableTrackWidth = usableTrackWidth
            self.onZoomDelta = onZoomDelta
            self.onPanPixels = onPanPixels
        }

        func attach(to view: NSView) {
            hostView = view
            guard scrollMonitor == nil else { return }
            scrollMonitor = NSEvent.addLocalMonitorForEvents(matching: [.scrollWheel]) { [weak self] event in
                let windowNumber = event.windowNumber
                let locationInWindow = event.locationInWindow
                let modifierRaw = event.modifierFlags.rawValue
                let deltaX = Double(event.scrollingDeltaX)
                let deltaY = Double(event.scrollingDeltaY)
                let hasPrecise = event.hasPreciseScrollingDeltas
                let consumed: Bool = MainActor.assumeIsolated {
                    guard let self else { return false }
                    return self.handleScroll(
                        windowNumber: windowNumber,
                        locationInWindow: locationInWindow,
                        modifierFlags: NSEvent.ModifierFlags(rawValue: modifierRaw),
                        deltaX: deltaX,
                        deltaY: deltaY,
                        hasPreciseDeltas: hasPrecise
                    )
                }
                return consumed ? nil : event
            }
        }

        func detach() {
            if let monitor = scrollMonitor {
                NSEvent.removeMonitor(monitor)
                scrollMonitor = nil
            }
            hostView = nil
        }

        private func handleScroll(
            windowNumber: Int,
            locationInWindow: CGPoint,
            modifierFlags: NSEvent.ModifierFlags,
            deltaX: Double,
            deltaY: Double,
            hasPreciseDeltas: Bool
        ) -> Bool {
            guard enabled,
                  let view = hostView,
                  let window = view.window,
                  window.windowNumber == windowNumber else {
                return false
            }
            let localPoint = view.convert(locationInWindow, from: nil)
            guard view.bounds.contains(localPoint) else {
                return false
            }

            let mods = modifierFlags.intersection([.command, .control, .shift])
            if mods.contains(.command) || mods.contains(.control) {
                guard abs(deltaY) > 0.001 else { return true }
                let step = hasPreciseDeltas ? deltaY * 0.012 : deltaY * 0.14
                let anchorFrac = max(0.0, min(1.0, Double((localPoint.x - trackInsetLeft) / max(1.0, usableTrackWidth))))
                onZoomDelta(step, anchorFrac)
                return true
            }

            if mods.contains(.shift) || abs(deltaX) > 0.25 {
                let raw = abs(deltaX) > 0.01 ? deltaX : deltaY
                let scale = hasPreciseDeltas ? 1.0 : 28.0
                let deltaPx = -raw * scale
                if abs(deltaPx) > 0.01 {
                    return onPanPixels(deltaPx)
                }
            }
            return false
        }
    }
}

// MARK: - Canonical AI Chat Reasoning Effort

public enum ChatReasoningEffort: String, CaseIterable, Identifiable, Equatable, Sendable {
    case off
    case low
    case medium
    case high

    public var id: String { rawValue }

    public var displayLabel: String {
        switch self {
        case .off: return "Off"
        case .low: return "Low"
        case .medium: return "Medium"
        case .high: return "High"
        }
    }

    public func localizedLabel(isFrench: Bool) -> String {
        guard isFrench else { return displayLabel }
        switch self {
        case .off: return "Désactivé"
        case .low: return "Faible"
        case .medium: return "Moyen"
        case .high: return "Élevé"
        }
    }

    public static func normalized(from raw: String?) -> ChatReasoningEffort {
        switch (raw ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "off", "none": return .off
        case "low": return .low
        case "high": return .high
        default: return .medium
        }
    }

    public var anthropicThinkingBudgetTokens: Int? {
        switch self {
        case .off: return nil
        case .low: return 1024
        case .medium: return 2048
        case .high: return 4096
        }
    }
}

// MARK: - Timeline Pill Coalescing (Multi-Clip Fragment Merge — 100% openscreen-core Parity)

public struct CoalescedZoomPill: Identifiable, Equatable, Sendable {
    public let id: String
    public let ids: [String]
    public let startMs: Double
    public let endMs: Double
    public let representative: AxcutZoomRegionModel

    public var startSec: Double { startMs / 1000.0 }
    public var endSec: Double { endMs / 1000.0 }

    public func contains(id targetId: String) -> Bool {
        ids.contains(targetId)
    }
}

public struct CoalescedAnnotationPill: Identifiable, Equatable, Sendable {
    public let id: String
    public let ids: [String]
    public let startMs: Double
    public let endMs: Double
    public let representative: AxcutAnnotationRegionModel

    public var startSec: Double { startMs / 1000.0 }
    public var endSec: Double { endMs / 1000.0 }

    public func contains(id targetId: String) -> Bool {
        ids.contains(targetId)
    }
}

public struct CoalescedLayoutPill: Identifiable, Equatable, Sendable {
    public let id: String
    public let ids: [String]
    public let startMs: Double
    public let endMs: Double
    public let preset: LayoutPresetModel
    public let representative: LayoutRegionModel

    public var startSec: Double { startMs / 1000.0 }
    public var endSec: Double { endMs / 1000.0 }

    public func contains(id targetId: String) -> Bool {
        ids.contains(targetId)
    }
}

/// Coalesces touching identical clip-split fragments (within `1ms`, matching
/// `openscreen_core::timeline::pills::DEFAULT_COALESCE_EPSILON_SEC = 0.001`) into single visual
/// pills while preserving all constituent fragment IDs for selection, editing, drag/resize, and delete.
/// Prefer `coalesceZooms(_:corePills:)` / `coalesceAnnotations(_:corePills:)` / `coalesceLayouts(_:corePills:)`
/// backed directly by `os_document_timeline_pills_json`.
public enum TimelinePillCoalescer {
    public static let epsilonMs: Double = 1.0

    public static func coalesceZooms(
        _ zooms: [AxcutZoomRegionModel],
        corePills: [RegionPillDTO]? = nil
    ) -> [CoalescedZoomPill] {
        if let corePills {
            let coreIdCount = corePills.reduce(0) { $0 + $1.ids.count }
            if coreIdCount == zooms.count {
                let byId = Dictionary(uniqueKeysWithValues: zooms.map { ($0.id, $0) })
                let mapped = corePills.compactMap { pill -> CoalescedZoomPill? in
                    guard let firstId = pill.ids.first, let rep = byId[firstId] else { return nil }
                    return CoalescedZoomPill(
                        id: firstId,
                        ids: pill.ids,
                        startMs: pill.start * 1000.0,
                        endMs: pill.end * 1000.0,
                        representative: rep
                    )
                }
                if mapped.count == corePills.count {
                    return mapped
                }
            }
        }
        let sorted = zooms.sorted {
            if abs($0.startMs - $1.startMs) > 0.001 { return $0.startMs < $1.startMs }
            return $0.id < $1.id
        }
        var result: [CoalescedZoomPill] = []
        for item in sorted {
            if let last = result.last,
               abs(item.startMs - last.endMs) <= epsilonMs,
               zoomsMatch(last.representative, item) {
                result[result.count - 1] = CoalescedZoomPill(
                    id: last.id,
                    ids: last.ids + [item.id],
                    startMs: min(last.startMs, item.startMs),
                    endMs: max(last.endMs, item.endMs),
                    representative: last.representative
                )
            } else {
                result.append(
                    CoalescedZoomPill(
                        id: item.id,
                        ids: [item.id],
                        startMs: item.startMs,
                        endMs: item.endMs,
                        representative: item
                    )
                )
            }
        }
        return result
    }

    public static func coalesceAnnotations(
        _ annotations: [AxcutAnnotationRegionModel],
        corePills: [RegionPillDTO]? = nil
    ) -> [CoalescedAnnotationPill] {
        if let corePills {
            let coreIdCount = corePills.reduce(0) { $0 + $1.ids.count }
            if coreIdCount == annotations.count {
                let byId = Dictionary(uniqueKeysWithValues: annotations.map { ($0.id, $0) })
                let mapped = corePills.compactMap { pill -> CoalescedAnnotationPill? in
                    guard let firstId = pill.ids.first, let rep = byId[firstId] else { return nil }
                    return CoalescedAnnotationPill(
                        id: firstId,
                        ids: pill.ids,
                        startMs: pill.start * 1000.0,
                        endMs: pill.end * 1000.0,
                        representative: rep
                    )
                }
                if mapped.count == corePills.count {
                    return mapped
                }
            }
        }
        let sorted = annotations.sorted {
            if abs($0.startMs - $1.startMs) > 0.001 { return $0.startMs < $1.startMs }
            return $0.id < $1.id
        }
        var result: [CoalescedAnnotationPill] = []
        for item in sorted {
            if let matchIdx = result.lastIndex(where: {
                abs(item.startMs - $0.endMs) <= epsilonMs && annotationsMatch($0.representative, item)
            }) {
                let existing = result[matchIdx]
                result[matchIdx] = CoalescedAnnotationPill(
                    id: existing.id,
                    ids: existing.ids + [item.id],
                    startMs: min(existing.startMs, item.startMs),
                    endMs: max(existing.endMs, item.endMs),
                    representative: existing.representative
                )
            } else {
                result.append(
                    CoalescedAnnotationPill(
                        id: item.id,
                        ids: [item.id],
                        startMs: item.startMs,
                        endMs: item.endMs,
                        representative: item
                    )
                )
            }
        }
        return result
    }

    public static func coalesceLayouts(
        _ regions: [LayoutRegionModel],
        corePills: [RegionPillDTO]? = nil
    ) -> [CoalescedLayoutPill] {
        if let corePills {
            let coreIdCount = corePills.reduce(0) { $0 + $1.ids.count }
            if coreIdCount == regions.count {
                let byId = Dictionary(uniqueKeysWithValues: regions.map { ($0.id, $0) })
                let mapped = corePills.compactMap { pill -> CoalescedLayoutPill? in
                    guard let firstId = pill.ids.first, let rep = byId[firstId] else { return nil }
                    return CoalescedLayoutPill(
                        id: firstId,
                        ids: pill.ids,
                        startMs: pill.start * 1000.0,
                        endMs: pill.end * 1000.0,
                        preset: rep.preset,
                        representative: rep
                    )
                }
                if mapped.count == corePills.count {
                    return mapped
                }
            }
        }
        let sorted = regions.sorted {
            if abs($0.startMs - $1.startMs) > 0.001 { return $0.startMs < $1.startMs }
            return $0.id < $1.id
        }
        var result: [CoalescedLayoutPill] = []
        for item in sorted {
            if let last = result.last,
               abs(item.startMs - last.endMs) <= epsilonMs,
               last.preset == item.preset {
                result[result.count - 1] = CoalescedLayoutPill(
                    id: last.id,
                    ids: last.ids + [item.id],
                    startMs: min(last.startMs, item.startMs),
                    endMs: max(last.endMs, item.endMs),
                    preset: last.preset,
                    representative: last.representative
                )
            } else {
                result.append(
                    CoalescedLayoutPill(
                        id: item.id,
                        ids: [item.id],
                        startMs: item.startMs,
                        endMs: item.endMs,
                        preset: item.preset,
                        representative: item
                    )
                )
            }
        }
        return result
    }

    private static func zoomsMatch(_ a: AxcutZoomRegionModel, _ b: AxcutZoomRegionModel) -> Bool {
        a.depth == b.depth
            && abs(a.focus.cx - b.focus.cx) < 1e-4
            && abs(a.focus.cy - b.focus.cy) < 1e-4
            && (a.focusMode ?? "manual") == (b.focusMode ?? "manual")
            && a.rotationPreset == b.rotationPreset
            && a.hideCursor == b.hideCursor
            && ((a.customScale == nil && b.customScale == nil)
                || (a.customScale != nil && b.customScale != nil && abs(a.customScale! - b.customScale!) < 1e-4))
    }

    private static func annotationsMatch(_ a: AxcutAnnotationRegionModel, _ b: AxcutAnnotationRegionModel) -> Bool {
        a.type == b.type
            && a.content == b.content
            && a.textContent == b.textContent
            && a.imageContent == b.imageContent
            && a.space == b.space
            && abs(a.position.x - b.position.x) < 1e-3
            && abs(a.position.y - b.position.y) < 1e-3
            && abs(a.size.width - b.size.width) < 1e-3
            && abs(a.size.height - b.size.height) < 1e-3
            && a.style == b.style
            && a.zIndex == b.zIndex
            && a.figureData == b.figureData
            && a.blurData == b.blurData
    }
}

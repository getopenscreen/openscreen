import AVFoundation
import Combine
import CoreMedia
import Foundation
import OpenScreenCoreBridge
import SwiftUI

extension AxcutRangeModel {
    // Match the native renderer's accepted range in audio_live::parse_speed_multiplier.
    static let playbackSpeedRange = 0.25...16.0

    // Match the V2.5 custom speed field's two-decimal precision.
    static func checkedSpeed(_ value: Double) -> Double? {
        guard playbackSpeedRange.contains(value) else { return nil }
        return (value * 100).rounded() / 100
    }

    static func parseCustomSpeed(_ input: String) -> Double? {
        var value = input.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: ",", with: ".")
        if let suffix = value.last, "xX×".contains(suffix) {
            value.removeLast()
            value = value.trimmingCharacters(in: .whitespaces)
        }
        return Double(value).flatMap(checkedSpeed)
    }

    var playbackSpeed: Double {
        for token in reason.split(whereSeparator: { $0.isWhitespace }) {
            let digits = token.trimmingCharacters(in: CharacterSet(charactersIn: "0123456789.").inverted)
            if let speed = Double(digits), speed.isFinite, speed > 0 {
                return min(Self.playbackSpeedRange.upperBound, max(Self.playbackSpeedRange.lowerBound, speed))
            }
        }
        return 1.5
    }

    static func speedLabel(_ value: Double) -> String {
        String(format: "%.12g", value) + "×"
    }
}

struct TimelinePreview: Decodable {
    struct Clip: Decodable {
        let startSec: Double
        let endSec: Double
        let sourceSec: Double
        let path: String?
        let camera: String?
        let offset: Double
        let cameraLastFrameSec: Double?
        let heldFrame: Double?
        let rotation: Int?
        let cropRegion: AxcutClipCropRegionModel?
        let sourceVideo: AxcutAssetVideoModel?

        var croppedAspect: CGFloat? {
            guard let sourceVideo, sourceVideo.width > 0, sourceVideo.height > 0 else { return nil }
            let source = CGFloat(sourceVideo.width) / CGFloat(sourceVideo.height)
            guard let cropRegion, cropRegion.width > 0.0001, cropRegion.height > 0.0001 else { return source }
            return source * CGFloat(cropRegion.width / cropRegion.height)
        }

        func decoderTimes(at rawSec: Double) -> (screen: Double, camera: Double) {
            let source = sourceSec + min(max(0, rawSec - startSec), max(0, endSec - startSec - 0.01))
            // Only the screen decoder samples the frozen frame in the parent recording.
            let sample = heldFrame == nil ? min(source, cameraLastFrameSec ?? source) : source
            return (heldFrame ?? sample, max(0, sample - offset))
        }
    }

    struct Cue: Decodable {
        let startSec: Double
        let endSec: Double
        let text: String
    }

    struct Style: Decodable {
        let enabled: Bool
        let backgroundEnabled: Bool
        let backgroundColor: String
        let backgroundOpacity: Double
        let fontWeight: String
        let fontSize: Double
        let color: String
        let fontFamily: String
        let anchorV: String
        let anchorH: String
        let insetX: Double
        let insetY: Double
        let minWordsPerLine: Int
        let maxWordsPerLine: Int
        let language: String?

        enum CodingKeys: String, CodingKey {
            case enabled, backgroundEnabled, backgroundColor, backgroundOpacity
            case fontWeight, fontSize, color, fontFamily
            case anchorV, anchorH, insetX, insetY
            case minWordsPerLine, maxWordsPerLine, language
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            self.enabled = try c.decodeIfPresent(Bool.self, forKey: .enabled) ?? false
            self.backgroundEnabled = try c.decodeIfPresent(Bool.self, forKey: .backgroundEnabled) ?? true
            self.backgroundColor = try c.decodeIfPresent(String.self, forKey: .backgroundColor) ?? "#000000"
            self.backgroundOpacity = try c.decodeIfPresent(Double.self, forKey: .backgroundOpacity) ?? 0.55
            self.fontWeight = try c.decodeIfPresent(String.self, forKey: .fontWeight) ?? "bold"
            self.fontSize = try c.decodeIfPresent(Double.self, forKey: .fontSize) ?? 48.0
            self.color = try c.decodeIfPresent(String.self, forKey: .color) ?? "#ffffff"
            self.fontFamily = try c.decodeIfPresent(String.self, forKey: .fontFamily) ?? "Inter"
            self.anchorV = try c.decodeIfPresent(String.self, forKey: .anchorV) ?? "bottom"
            self.anchorH = try c.decodeIfPresent(String.self, forKey: .anchorH) ?? "center"
            self.insetX = try c.decodeIfPresent(Double.self, forKey: .insetX) ?? 10.0
            self.insetY = try c.decodeIfPresent(Double.self, forKey: .insetY) ?? 1.5
            self.minWordsPerLine = try c.decodeIfPresent(Int.self, forKey: .minWordsPerLine) ?? 2
            self.maxWordsPerLine = try c.decodeIfPresent(Int.self, forKey: .maxWordsPerLine) ?? 7
            self.language = try c.decodeIfPresent(String.self, forKey: .language)
        }
    }

    let clips: [Clip]
    let cues: [Cue]
    let style: Style
    let styleID: String?

    func at(_ rawSec: Double) -> Clip? {
        clips.first(where: { $0.endSec > rawSec }) ?? clips.last
    }

    func caption(at rawSec: Double) -> String? {
        cues.first { $0.startSec <= rawSec && rawSec < $0.endSec }?.text
    }
}

struct TrimPill: Identifiable, Decodable, Equatable {
    let id: String
    let startSec: Double
    let endSec: Double
}

public struct LiveTimelineSpanPreview: Equatable, Sendable {
    public let selection: TimelineSelection
    public let startSec: Double
    public let endSec: Double

    public init(selection: TimelineSelection, startSec: Double, endSec: Double) {
        self.selection = selection
        self.startSec = startSec
        self.endSec = endSec
    }

    public var durationSec: Double { max(0.0, endSec - startSec) }
}

public struct LayoutBoundaryContext: Equatable, Sendable {
    public let hasAdjacentPrev: Bool
    public let hasAdjacentNext: Bool
    public let prevId: String?
    public let nextId: String?
    public let isOuterLeadingPinned: Bool
    public let isOuterTrailingPinned: Bool
    public let minLeadingMs: Double
    public let maxLeadingMs: Double
    public let minTrailingMs: Double
    public let maxTrailingMs: Double
}

/// Lightweight high-frequency playback/scrub clock store observed ONLY by playhead &
/// timecode views so 60–120 Hz timeline ticks never trigger `AppDocumentController.objectWillChange`
/// across Inspector, TopBar, Chat, Transcript, or static timeline lanes (`MAC-P0-1`).
@MainActor
public final class PlaybackClockStore: ObservableObject {
    @Published public var timelineSec: Double = 0.0
    @Published public var isScrubbing: Bool = false

    public init(timelineSec: Double = 0.0, isScrubbing: Bool = false) {
        self.timelineSec = timelineSec
        self.isScrubbing = isScrubbing
    }
}

/// Scrub-only playhead coordinate store observed exclusively by `TimelinePlayheadOverlayView`
/// so pointer drags move the playhead 1:1 at 120 Hz without re-evaluating `V4TimelineView`,
/// ruler `Canvas`, or any track/pill hierarchy.
@MainActor
public final class TimelinePlayheadClock: ObservableObject {
    @Published public var activeLocalX: CGFloat?

    public init(activeLocalX: CGFloat? = nil) {
        self.activeLocalX = activeLocalX
    }
}

/// Pre-sorted `O(log N)` cursor track index replacing per-frame linear scans (`MAC-P0-4`).
public struct CursorTrackIndex: Sendable {
    public let samples: [RecordedCursorSample]
    public let clickTimestamps: [Double]

    public init(samples: [RecordedCursorSample]) {
        // Stable ascending sort by timestamp preserves deterministic tie-breaking on equal timestamps.
        let sorted = samples.sorted { $0.timeSec < $1.timeSec }
        self.samples = sorted
        self.clickTimestamps = sorted.compactMap { $0.clicked ? $0.timeSec : nil }
    }

    public var isEmpty: Bool { samples.isEmpty }

    /// Exact parity with linear `min(by:)`, `cursorAutoHide` (`[t - 2.0, t]`), and `recentClick` (`±0.25s`)
    /// in `O(log N)` binary search time.
    public func sample(
        at sampleTimeSec: Double,
        autoHide: Bool
    ) -> (x: Double, y: Double, clickPulse: Float, visible: Bool, cursorType: String) {
        let n = samples.count
        guard n > 0 else {
            return (0.5, 0.5, 0.0, false, "arrow")
        }

        // Lower bound: first index where samples[idx].timeSec >= sampleTimeSec
        let hi = lowerBoundSample(atOrAfter: sampleTimeSec)
        let nearest: RecordedCursorSample
        if hi == 0 {
            nearest = samples[0]
        } else if hi >= n {
            nearest = samples[n - 1]
        } else {
            let left = samples[hi - 1]
            let right = samples[hi]
            // Match `min(by: { abs($0.timeSec - t) < abs($1.timeSec - t) })` tie-break (earlier wins).
            nearest = abs(left.timeSec - sampleTimeSec) <= abs(right.timeSec - sampleTimeSec) ? left : right
        }

        if !nearest.visible {
            return (nearest.nx, nearest.ny, 0.0, false, nearest.cursorType)
        }

        if autoHide && sampleTimeSec >= 2.0 {
            let windowStart = sampleTimeSec - 2.0
            var recentActivity = hasClick(inRangeStart: windowStart, end: sampleTimeSec)
            if !recentActivity {
                let startIdx = lowerBoundSample(atOrAfter: windowStart)
                let endIdx = upperBoundSample(after: sampleTimeSec)
                // Scan backwards from `sampleTimeSec` (hits moving cursor in 1-3 iterations).
                if startIdx < endIdx {
                    var idx = endIdx - 1
                    while idx >= startIdx {
                        let s = samples[idx]
                        if abs(s.nx - nearest.nx) > 0.005 || abs(s.ny - nearest.ny) > 0.005 {
                            recentActivity = true
                            break
                        }
                        if idx == startIdx { break }
                        idx -= 1
                    }
                }
            }
            if !recentActivity {
                return (nearest.nx, nearest.ny, 0.0, false, nearest.cursorType)
            }
        }

        let recentClick = hasClick(inRangeStart: sampleTimeSec - 0.25, end: sampleTimeSec + 0.25)
        return (nearest.nx, nearest.ny, recentClick ? 1.0 : 0.0, true, nearest.cursorType)
    }

    private func lowerBoundSample(atOrAfter target: Double) -> Int {
        var lo = 0
        var hi = samples.count
        while lo < hi {
            let mid = lo + (hi - lo) / 2
            if samples[mid].timeSec < target {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        return lo
    }

    private func upperBoundSample(after target: Double) -> Int {
        var lo = 0
        var hi = samples.count
        while lo < hi {
            let mid = lo + (hi - lo) / 2
            if samples[mid].timeSec <= target {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        return lo
    }

    private func hasClick(inRangeStart start: Double, end: Double) -> Bool {
        let count = clickTimestamps.count
        guard count > 0 else { return false }
        var lo = 0
        var hi = count
        while lo < hi {
            let mid = lo + (hi - lo) / 2
            if clickTimestamps[mid] < start {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        return lo < count && clickTimestamps[lo] <= end
    }
}

@MainActor
public final class AppDocumentController: ObservableObject {
    let narration = NarrationModel()
    public let engine: OpenScreenEngine
    public let store: OpenScreenProjectStore?
    public let perfTelemetry: OpenScreenPerfTelemetry
    public let clockStore = PlaybackClockStore()
    public let playheadClock = TimelinePlayheadClock()
    public private(set) var playbackClock: OpenScreenPlaybackClock
    private var coreDocument: OpenScreenDocument? {
        didSet {
            coreDocumentRevision &+= 1
        }
    }
    /// Monotonic revision bumped whenever `coreDocument` is rebuilt or mutated in place,
    /// allowing `NativePreviewCompositor` to sync Rust `Scene` state strictly on change.
    public private(set) var coreDocumentRevision: UInt64 = 0
    /// Authoritative Rust `openscreen-core` document handle for SSOT preview & export helpers.
    public var currentCoreDocument: OpenScreenDocument? { coreDocument }
    private var commandHistory = OpenScreenCommandHistory()

    private var isHydratingComposition = false
    /// Monotonic document revision bumped on every mutation, undo/redo, or project load.
    public private(set) var documentRevision: UInt64 = 1
    private var cachedKeptRawSpans: [(start: Double, end: Double)]?
    private var cachedSortedClips: [AxcutClipModel]?
    private var cachedAudioBoundaries: [Double]?
    private var cachedAudioFadeWindows: [(start: Double, end: Double)]?
    private var cachedProgrammeDuration: (revision: UInt64, rawDuration: Double, value: Double)?
    private var lastAppliedMasterParams: (rate: Double, durationSec: Double, loopEnabled: Bool)?

    private struct CachedAudioMixSegment {
        let docRevision: UInt64
        let muteRecording: Bool
        let outputGain: Float
        let playing: Bool
        let startSec: Double
        let endSec: Double
        let inFadeWindow: Bool
        let lastResolveTimelineSec: Double
        let plan: AudioMixerPlanDTO
    }
    private var cachedAudioSegment: CachedAudioMixSegment?
    /// Diagnostic counter tracking Rust `os_audio_resolve_mix_json` FFI invocations (`MAC-P0-3`).
    public private(set) var debugAudioMixFFIResolveCount: Int = 0

    @Published public var document: AxcutDocumentModel {
        didSet {
            documentRevision &+= 1
            previewCache = nil
            cachedKeptRawSpans = nil
            cachedSortedClips = nil
            cachedAudioBoundaries = nil
            cachedAudioFadeWindows = nil
            cachedAudioSegment = nil
            cachedProgrammeDuration = nil
            onPreviewNeedsRender?()
        }
    }
    @Published public var projects: [ProjectSummaryDTO] = []
    @Published public var currentProjectURL: URL?
    @Published public var lastExportCache: CachedExportRender?
    @Published public var mode: EditorMode = .edit
    @Published public var selectedFacet: InspectorFacet = .effects
    @Published public var inspectorOpen: Bool = true
    /// Selected stretch on a timeline level line (`Mute` / `Lower` / `Restore` bar).
    @Published public var levelStretch: LevelStretchSelection?
    /// Contextual help sentence beside the timeline tools for the hovered or active level line.
    @Published public var levelHelp: String?
    /// Incremented by Escape to cancel an active level drag without dropping selection.
    @Published public var levelCancelNonce: Int = 0
    /// True while a timeline level drag is active so Escape cancels it first.
    public var isLevelDragging: Bool = false
    /// True while the pointer is on a level line or on the bar of its selected part. A press
    /// anywhere else drops the selection.
    var pointerOnLevels: Bool = false
    @Published public var chatOpen: Bool = false
    @Published public var selection: TimelineSelection?
    @Published public var livePillPreview: LiveTimelineSpanPreview?
    @Published public private(set) var aecComputing: Bool = false
    @Published public var composition: EditorCompositionSettings = EditorCompositionSettings() {
        didSet {
            guard !isHydratingComposition, composition != oldValue else { return }
            let oldAspect = annotatedFrameAspect(token: oldValue.aspectRatio)
            syncCompositionToLegacyEditor()
            dirty = true
            syncCoreDocumentFromModel()
            refitAnnotations(from: oldAspect)
            if composition.voiceEnhance != oldValue.voiceEnhance {
                LiveAudioEngine.shared.setVoiceEnhanceEnabled(composition.voiceEnhance)
                syncAudioAssetsToEngine()
                refreshAudioMix(force: true)
            }
            if composition.mixToMono != oldValue.mixToMono {
                LiveAudioEngine.shared.setMixToMonoEnabled(composition.mixToMono)
                refreshAudioMix(force: true)
            }
            if composition.loudnessPreset != oldValue.loudnessPreset {
                refreshAudioMix(force: true)
            }
            if composition.echoCancellation != oldValue.echoCancellation {
                pollEchoCancellationIfNeeded()
                syncAudioAssetsToEngine()
                refreshAudioMix(force: true)
            }
            if composition.backgroundMotion != oldValue.backgroundMotion
                || composition.backgroundKind != oldValue.backgroundKind {
                onTransportActivityChanged?()
            }
            onPreviewNeedsRender?()
        }
    }

    public var hasAecReference: Bool {
        if coreDocument == nil { syncCoreDocumentFromModel() }
        return coreDocument?.hasAecReference() ?? false
    }

    public func pollEchoCancellationIfNeeded() {
        if coreDocument == nil { syncCoreDocumentFromModel() }
        guard let coreDocument else { return }
        guard composition.echoCancellation else {
            aecComputing = false
            return
        }
        guard let status = try? coreDocument.pollAecStatus() else {
            aecComputing = false
            return
        }
        let wasComputing = aecComputing
        aecComputing = status.computing
        if status.computing {
            Task { @MainActor [weak self] in
                try? await Task.sleep(nanoseconds: 120_000_000)
                self?.pollEchoCancellationIfNeeded()
            }
        } else if wasComputing {
            syncAudioAssetsToEngine()
            refreshAudioMix(force: true)
        }
    }
    @Published public var activeStylePresetId: String? = "builtin_openscreen"

    /// High-frequency playhead position forwarded to `clockStore` so 60–120 Hz ticks NEVER
    /// invalidate `AppDocumentController` observers (`MAC-P0-1`).
    public var timelineSec: Double {
        get { clockStore.timelineSec }
        set {
            if clockStore.timelineSec != newValue {
                clockStore.timelineSec = newValue
            }
        }
    }
    @Published public var playing: Bool = false {
        didSet {
            if playing != oldValue {
                onTransportActivityChanged?()
            }
        }
    }
    /// Scrub state forwarded to `clockStore` so starting/stopping drag never invalidates full editor tree.
    public var isScrubbing: Bool {
        get { clockStore.isScrubbing }
        set {
            if clockStore.isScrubbing != newValue {
                clockStore.isScrubbing = newValue
                if !newValue {
                    playheadClock.activeLocalX = nil
                }
                onTransportActivityChanged?()
                if !newValue {
                    onPreviewNeedsRender?()
                }
            }
        }
    }
    @Published public var playbackRate: Double = 1.0
    @Published public var outputGain: Float = 1.0 {
        didSet {
            guard !isHydratingComposition, abs(outputGain - oldValue) > 1e-4 else { return }
            cachedAudioSegment = nil
            syncCompositionToLegacyEditor()
            dirty = true
            syncCoreDocumentFromModel()
            refreshAudioMix(force: true)
        }
    }
    @Published public var muteRecording: Bool = false {
        didSet {
            guard !isHydratingComposition, muteRecording != oldValue else { return }
            cachedAudioSegment = nil
            syncCompositionToLegacyEditor()
            dirty = true
            syncCoreDocumentFromModel()
            refreshAudioMix(force: true)
        }
    }
    @Published public var loopEnabled: Bool = false
    /// Every edit sets this, which restarts the autosave delay.
    @Published public var dirty: Bool = false {
        didSet {
            autosave?.cancel()
            autosave = nil
            guard dirty, currentProjectURL != nil || projects.contains(where: { $0.id == document.project.id }) else { return }
            let save = DispatchWorkItem { [weak self] in self?.saveProject() }
            autosave = save
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.2, execute: save)
        }
    }
    private var autosave: DispatchWorkItem?
    /// Non-published audio mixer plan (zero SwiftUI view subscribes to it — eliminates duplicate 120 Hz diffs).
    public var latestAudioPlan: AudioMixerPlanDTO?
    @Published public var lastCommandLabel: String?
    @Published public var lastError: String?
    @Published var mediaError: String?
    @Published public private(set) var isScanningAudioSilences: Bool = false
    @Published public var cursorSamples: [RecordedCursorSample] = [] {
        didSet {
            primaryCursorIndex = cursorSamples.isEmpty ? nil : CursorTrackIndex(samples: cursorSamples)
        }
    }
    @Published public var cursorSidecarURL: URL?
    private var cursorSamplesByAssetId: [String: [RecordedCursorSample]] = [:] {
        didSet {
            var built: [String: CursorTrackIndex] = [:]
            built.reserveCapacity(cursorSamplesByAssetId.count)
            for (assetId, samples) in cursorSamplesByAssetId {
                built[assetId] = CursorTrackIndex(samples: samples)
            }
            cursorIndexByAssetId = built
        }
    }
    private var primaryCursorIndex: CursorTrackIndex?
    private var cursorIndexByAssetId: [String: CursorTrackIndex] = [:]
    private var pendingDragUndoSnapshot: AxcutDocumentModel?

    private enum HistorySource {
        case coreCommand
        case localSnapshot(AxcutDocumentModel)
    }

    private var undoSources: [HistorySource] = []
    private var redoSources: [HistorySource] = []

    public var canUndo: Bool { !undoSources.isEmpty }
    public var canRedo: Bool { !redoSources.isEmpty }
    public var isEmptyProject: Bool { document.timeline.clips.isEmpty }
    public var hasRecordedCursor: Bool { !cursorSamples.isEmpty || !cursorSamplesByAssetId.isEmpty || cursorSidecarURL != nil }

    public var totalDurationSec: Double {
        let clipEnd = document.timeline.clips.map(\.timelineEndSec).max() ?? 0
        return max(0.0, clipEnd)
    }

    private var sortedClips: [AxcutClipModel] {
        if let cached = cachedSortedClips {
            return cached
        }
        let sorted = document.timeline.clips.sorted { $0.timelineStartSec < $1.timelineStartSec }
        cachedSortedClips = sorted
        return sorted
    }

    /// Kept (non-trimmed) RAW timeline intervals in playback order, matching `openscreen_core::timeline::kept_raw_spans`.
    /// Cached per document mutation revision (`MAC-P0-3`).
    public var keptRawSpans: [(start: Double, end: Double)] {
        if let cached = cachedKeptRawSpans {
            return cached
        }
        let ordered = sortedClips
        var result: [(start: Double, end: Double)] = []
        for clip in ordered {
            let srcStart = clip.sourceStartSec
            let srcEnd = clip.sourceEndSec ?? (srcStart + max(0, clip.timelineEndSec - clip.timelineStartSec))
            guard srcEnd > srcStart else { continue }
            var kept: [(Double, Double)] = [(srcStart, srcEnd)]
            for trim in document.timeline.trimRanges {
                let applies: Bool = if let tcid = trim.clipId {
                    tcid == clip.id
                } else {
                    trim.assetId == clip.assetId
                }
                guard applies, trim.endSec > trim.startSec else { continue }
                var next: [(Double, Double)] = []
                for (a, b) in kept {
                    if trim.endSec <= a || trim.startSec >= b {
                        next.append((a, b))
                    } else {
                        if trim.startSec > a { next.append((a, trim.startSec)) }
                        if trim.endSec < b { next.append((trim.endSec, b)) }
                    }
                }
                kept = next
            }
            for (a, b) in kept {
                let rawStart = clip.timelineStartSec + (a - srcStart)
                let rawEnd = clip.timelineStartSec + (b - srcStart)
                if rawEnd > rawStart + 1e-6 {
                    result.append((rawStart, rawEnd))
                }
            }
        }
        cachedKeptRawSpans = result
        return result
    }

    /// Advance a RAW timestamp forward by `dtRaw` seconds across `keptRawSpans`, skipping cuts cleanly.
    private func advanceRawSkippingCuts(from rawSec: Double, by dtRaw: Double) -> (raw: Double, finished: Bool) {
        let spans = keptRawSpans
        guard !spans.isEmpty else {
            let total = totalDurationSec
            let next = rawSec + dtRaw
            if total > 0, next >= total { return (total, true) }
            return (max(0, next), false)
        }
        var cur = rawSec
        var rem = max(0, dtRaw)
        for (idx, span) in spans.enumerated() {
            if cur >= span.end - 1e-6 { continue }
            if cur < span.start { cur = span.start }
            let avail = span.end - cur
            if rem < avail - 1e-9 {
                return (cur + rem, false)
            }
            rem -= avail
            if idx + 1 < spans.count {
                cur = spans[idx + 1].start
                if rem <= 1e-9 { return (cur, false) }
            } else {
                return (span.end, true)
            }
        }
        return (spans.last!.end, true)
    }

    /// Initializes the controller with ZERO hardcoded demo data:
    /// opens the most recent real project from `ProjectStore` if available, or a clean empty workspace.
    public init(projectsDirectory: URL? = nil, perfTelemetry: OpenScreenPerfTelemetry? = nil) {
        self.engine = OpenScreenEngine()
        self.perfTelemetry = perfTelemetry ?? OpenScreenPerfTelemetry.fromEnvironment()
        self.playbackClock = OpenScreenPlaybackClock()
        let dir = projectsDirectory ?? AppServicesStore.shared.projectsDir
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        self.store = try? OpenScreenProjectStore(projectsDirectory: dir)

        let existingProjects = (try? self.store?.listProjects()) ?? []
        self.projects = existingProjects

        if let store = self.store,
           let mostRecent = existingProjects.first,
           let loaded = try? store.loadProject(id: mostRecent.id),
           let json = try? loaded.toJSON(),
           let data = json.data(using: .utf8),
           let decoded = try? JSONDecoder().decode(AxcutDocumentModel.self, from: data) {
            self.coreDocument = loaded
            self.coreDocumentRevision &+= 1
            self.document = decoded
            self.currentProjectURL = URL(fileURLWithPath: mostRecent.filePath)
            hydrateCompositionFromLegacyEditor()
            loadCursorSidecarForCurrentAssets()
            syncAudioAssetsToEngine()
        } else {
            self.document = Self.makeEmptyFallbackDocument(title: "Untitled project")
            syncCoreDocumentFromModel()
        }
        self.narration.controller = self
        LiveAudioEngine.shared.setVoiceEnhanceEnabled(composition.voiceEnhance)
        LiveAudioEngine.shared.setMixToMonoEnabled(composition.mixToMono)
        refreshAudioMix()
    }

    public init(document: AxcutDocumentModel, projectsDirectory: URL? = nil, perfTelemetry: OpenScreenPerfTelemetry? = nil) {
        self.engine = OpenScreenEngine()
        self.perfTelemetry = perfTelemetry ?? OpenScreenPerfTelemetry.fromEnvironment()
        self.playbackClock = OpenScreenPlaybackClock()
        if let dir = projectsDirectory {
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            self.store = try? OpenScreenProjectStore(projectsDirectory: dir)
        } else {
            self.store = nil
        }
        self.document = document
        hydrateCompositionFromLegacyEditor()
        syncCoreDocumentFromModel()
        loadCursorSidecarForCurrentAssets()
        syncAudioAssetsToEngine()
        self.narration.controller = self
        LiveAudioEngine.shared.setVoiceEnhanceEnabled(composition.voiceEnhance)
        LiveAudioEngine.shared.setMixToMonoEnabled(composition.mixToMono)
        refreshAudioMix()
    }

    public func resetPlaybackClock() {
        // Reset monotonic floor in-place without destroying/reallocating `os_clock_create()` (`MAC-P0-3`).
        playbackClock.publishAudioState(
            heardSec: max(0.0, timelineSec),
            writtenSec: max(0.0, timelineSec),
            effectiveRate: max(0.1, playbackRate),
            playing: false
        )
    }

    public static func makeEmptyFallbackDocument(title: String) -> AxcutDocumentModel {
        let now = ISO8601DateFormatter().string(from: Date())
        return AxcutDocumentModel(
            project: AxcutProjectModel(
                id: "proj_\(UUID().uuidString.prefix(8))",
                title: title,
                createdAt: now,
                updatedAt: now,
                primaryAssetId: nil,
                vocabulary: nil
            )
        )
    }

    /// Converts linear click sound gain (`0.0...1.0`, e.g. `0.7 -> -3.1 dB`) into clamped dB (`-24.0...0.0`).
    public static func clickVolumeDb(fromLinearGain linear: Double) -> Double {
        let clampedLinear = max(0.001, linear)
        return max(-24.0, min(0.0, 20.0 * log10(clampedLinear)))
    }

    public static func makeSampleDemoDocument() -> AxcutDocumentModel {
        let now = ISO8601DateFormatter().string(from: Date())
        let assetId = "asset_screen_1"
        return AxcutDocumentModel(
            project: AxcutProjectModel(
                id: "proj_demo",
                title: "OpenScreen Native Demo",
                createdAt: now,
                updatedAt: now,
                primaryAssetId: assetId,
                vocabulary: "OpenScreen, Metal, ScreenCaptureKit"
            ),
            assets: [
                AxcutAssetModel(
                    id: assetId,
                    kind: .video,
                    label: "Main Display",
                    originalPath: "/tmp/demo_screen.mp4",
                    proxyPath: nil,
                    waveformPath: nil,
                    durationSec: 24.0,
                    sizeBytes: 12_400_000,
                    video: AxcutAssetVideoModel(codec: "h264", width: 1920, height: 1080, fps: 60),
                    audio: AxcutAssetAudioModel(codec: "aac", sampleRate: 48_000, channels: 2),
                    cameraTrack: nil
                ),
            ],
            transcripts: [AxcutTranscriptModel(
                assetId: assetId,
                language: "en",
                segments: [
                    AxcutTranscriptSegmentModel(
                        id: "seg_1",
                        kind: .speech,
                        startSec: 0.4,
                        endSec: 4.2,
                        text: "Welcome to OpenScreen native macOS studio.",
                        wordIds: ["w_1", "w_2", "w_3", "w_4", "w_5", "w_6"]
                    ),
                ],
                words: [
                    AxcutWordModel(id: "w_1", segmentId: "seg_1", startSec: 0.4, endSec: 0.9, text: "Welcome", originalText: nil, source: .asr),
                    AxcutWordModel(id: "w_2", segmentId: "seg_1", startSec: 0.95, endSec: 1.15, text: "to", originalText: nil, source: .asr),
                    AxcutWordModel(id: "w_3", segmentId: "seg_1", startSec: 1.2, endSec: 2.0, text: "OpenScreen", originalText: nil, source: .asr),
                    AxcutWordModel(id: "w_4", segmentId: "seg_1", startSec: 2.05, endSec: 2.6, text: "native", originalText: nil, source: .asr),
                    AxcutWordModel(id: "w_5", segmentId: "seg_1", startSec: 2.65, endSec: 3.3, text: "macOS", originalText: nil, source: .asr),
                    AxcutWordModel(id: "w_6", segmentId: "seg_1", startSec: 3.35, endSec: 4.2, text: "studio.", originalText: nil, source: .asr),
                ]
            )],
            timeline: AxcutTimelineModel(
                clips: [
                    AxcutClipModel(
                        id: "clip_1",
                        assetId: assetId,
                        sourceStartSec: 0.0,
                        sourceEndSec: 24.0,
                        timelineStartSec: 0.0,
                        timelineEndSec: 24.0,
                        wordRefs: ["w_1", "w_2", "w_3", "w_4", "w_5", "w_6"],
                        origin: .system,
                        reason: "Screen Recording",
                        cropRegion: nil,
                        rotation: nil
                    ),
                ],
                gaps: [],
                trimRanges: [],
                muteRanges: [],
                speedRanges: [],
                captionRanges: []
            ),
            annotations: [
                AxcutAnnotationRegionModel(
                    id: "ann_1",
                    startMs: 1200,
                    endMs: 5500,
                    clipId: "clip_1",
                    type: .text,
                    content: "Zero-Copy Metal",
                    textContent: "Zero-Copy Metal",
                    imageContent: nil,
                    position: Point2DModel(x: 12, y: 14),
                    size: Size2DModel(width: 28, height: 10),
                    style: AnnotationStyleModel(),
                    zIndex: 1,
                    figureData: nil,
                    blurData: nil
                ),
            ],
            zoomRanges: [
                AxcutZoomRegionModel(
                    id: "zoom_1",
                    startMs: 2000,
                    endMs: 7000,
                    clipId: "clip_1",
                    depth: 2,
                    focus: ZoomFocusModel(cx: 0.45, cy: 0.42),
                    focusMode: "manual",
                    customScale: nil,
                    source: "manual",
                    hideCursor: false
                ),
            ],
            audioTracks: [],
            layoutRegions: []
        )
    }

    // MARK: - Core Sync & Persistence

    var sourceDimensions: (width: UInt32, height: UInt32) {
        if let sourceID = document.timeline.clips.first?.assetId,
           let video = document.assets.first(where: { $0.id == sourceID })?.video,
           video.width > 0, video.height > 0 {
            return (video.width, video.height)
        }
        return NativeExportQuality.p1080.dimensions
    }

    public func resolvedExportDimensions(quality: NativeExportQuality) -> (width: UInt32, height: UInt32) {
        if let coreDocument,
           let dims = try? coreDocument.computeExportDimensions(
               quality: quality.coreQualityToken,
               aspectRatioOverride: composition.aspectRatio
           ),
           dims.width >= 16,
           dims.height >= 16 {
            return dims
        }
        return quality.resolvedDimensions(
            aspectRatio: composition.aspectRatio,
            source: sourceDimensions
        )
    }

    public func resolvedGifExportDimensions(preset: NativeGifSizePreset) -> (width: UInt32, height: UInt32) {
        let base = resolvedExportDimensions(quality: .matchRecording)
        let srcW = max(UInt32(2), base.width)
        let srcH = max(UInt32(2), base.height)
        let maxW: UInt32
        switch preset {
        case .small: maxW = 640
        case .medium: maxW = 960
        case .large: maxW = 1280
        case .original: return (srcW & ~UInt32(1), srcH & ~UInt32(1))
        }
        guard srcW > maxW else { return (srcW & ~UInt32(1), srcH & ~UInt32(1)) }
        let ratio = Double(maxW) / Double(srcW)
        let scaledH = max(UInt32(2), UInt32((Double(srcH) * ratio).rounded()) & ~UInt32(1))
        return (maxW & ~UInt32(1), scaledH)
    }

    func makeSnapshot() throws -> String {
        let data = try JSONEncoder().encode(document)
        return String(decoding: data, as: UTF8.self)
    }

    /// Deterministic 64-bit FNV-1a fingerprint over the active project state so reopening
    /// `Export & Share` reuses matching renders while any document edit invalidates cache immediately.
    public func exportDocumentRevisionHash() -> UInt64 {
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        let prime: UInt64 = 0x0000_0100_0000_01b3
        func feed(_ bytes: some Sequence<UInt8>) {
            for b in bytes {
                hash ^= UInt64(b)
                hash &*= prime
            }
        }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        if let data = try? encoder.encode(document) {
            feed(data)
        } else {
            feed(document.project.id.utf8)
            var rev = documentRevision
            withUnsafeBytes(of: &rev) { feed($0) }
        }
        return hash
    }

    /// Builds a YouTube description with automatic clickable chapters from timeline markers
    /// via Rust SSOT `os_app_share_youtube_description`.
    public func shareYouTubeDescription() -> String {
        if let coreDocument,
           let desc = try? coreDocument.shareYouTubeDescription() {
            return desc
        }
        if let snap = try? makeSnapshot(),
           let doc = try? OpenScreenDocument(json: snap),
           let desc = try? doc.shareYouTubeDescription() {
            return desc
        }
        return ""
    }

    public func syncCoreDocumentFromModel() {
        syncCompositionToLegacyEditor()
        do {
            let data = try JSONEncoder().encode(document)
            guard let json = String(data: data, encoding: .utf8) else { return }
            coreDocument = try OpenScreenDocument(json: json)
            onPreviewNeedsRender?()
        } catch {
            lastError = error.localizedDescription
        }
    }

    private func syncModelFromCoreDocument() {
        guard let coreDocument else { return }
        do {
            let json = try coreDocument.toJSON()
            guard let data = json.data(using: .utf8) else { return }
            coreDocumentRevision &+= 1
            document = try JSONDecoder().decode(AxcutDocumentModel.self, from: data)
            hydrateCompositionFromLegacyEditor()
            syncAudioAssetsToEngine()
            syncTransportAfterEdit()
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func syncAudioAssetsToEngine() {
        var map: [String: URL] = [:]
        for asset in document.assets where !asset.originalPath.isEmpty {
            map[asset.id] = URL(fileURLWithPath: asset.originalPath)
        }
        map.merge(soundsApart()) { _, sound in sound }
        LiveAudioEngine.shared.registerDocumentAssets(map)
        LiveAudioEngine.shared.setVoiceEnhanceEnabled(composition.voiceEnhance)
        LiveAudioEngine.shared.setMixToMonoEnabled(composition.mixToMono)
        if let primaryId = document.project.primaryAssetId ?? document.timeline.clips.first?.assetId ?? document.assets.first(where: { $0.kind == .video })?.id,
           let url = map[primaryId] {
            LiveAudioEngine.shared.loadPrimaryAudioIfNeeded(url: url)
        }
    }

    public func createProject(title: String) {
        do {
            stopPlayback()
            commandHistory = OpenScreenCommandHistory()
            undoSources.removeAll()
            redoSources.removeAll()
            pendingDragUndoSnapshot = nil
            selection = nil
            currentProjectURL = nil
            lastExportCache = nil
            cursorSamples = []
            cursorSamplesByAssetId = [:]
            cursorSidecarURL = nil
            if let store {
                let doc = try store.createProject(title: title)
                let json = try doc.toJSON()
                if let data = json.data(using: .utf8) {
                    let decoded = try JSONDecoder().decode(AxcutDocumentModel.self, from: data)
                    coreDocument = doc
                    document = decoded
                    dirty = false
                    projects = try store.listProjects()
                }
            } else {
                document = Self.makeEmptyFallbackDocument(title: title)
                syncCoreDocumentFromModel()
                dirty = false
            }
            hydrateCompositionFromLegacyEditor()
            syncCoreDocumentFromModel()
            syncAudioAssetsToEngine()
            seek(to: 0)
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func loadProject(id: String) {
        guard let store else { return }
        do {
            let doc = try store.loadProject(id: id)
            let json = try doc.toJSON()
            if let data = json.data(using: .utf8) {
                document = try JSONDecoder().decode(AxcutDocumentModel.self, from: data)
                coreDocument = doc
                commandHistory = OpenScreenCommandHistory()
                undoSources.removeAll()
                redoSources.removeAll()
                dirty = false
                lastExportCache = nil
                currentProjectURL = projects.first(where: { $0.id == id }).map { URL(fileURLWithPath: $0.filePath) }
                hydrateCompositionFromLegacyEditor()
                loadCursorSidecarForCurrentAssets()
                syncAudioAssetsToEngine()
                seek(to: 0)
            }
        } catch {
            lastError = error.localizedDescription
        }
    }

    /// Loads any `.openscreen` project file from disk through `openscreen-core` (`os_document_parse`),
    /// resolving relative asset paths and hydrating cursor sidecars & composition state.
    @discardableResult
    public func loadProjectFile(url: URL) -> Bool {
        do {
            let raw = try String(contentsOf: url, encoding: .utf8)
            let parsedCore = try OpenScreenDocument.parseProject(raw, title: url.deletingPathExtension().lastPathComponent)
            let normalizedJSON = try parsedCore.toJSON()
            guard let data = normalizedJSON.data(using: .utf8) else { return false }
            var decoded = try JSONDecoder().decode(AxcutDocumentModel.self, from: data)
            let baseDir = url.deletingLastPathComponent()
            for idx in decoded.assets.indices {
                let p = decoded.assets[idx].originalPath
                if !p.isEmpty && !p.hasPrefix("/") {
                    let resolved = baseDir.appendingPathComponent(p).standardizedFileURL.path
                    if FileManager.default.fileExists(atPath: resolved) {
                        decoded.assets[idx].originalPath = resolved
                    }
                }
                if let cam = decoded.assets[idx].cameraTrack?.sourcePath, !cam.isEmpty && !cam.hasPrefix("/") {
                    let resolved = baseDir.appendingPathComponent(cam).standardizedFileURL.path
                    if FileManager.default.fileExists(atPath: resolved) {
                        decoded.assets[idx].cameraTrack?.sourcePath = resolved
                    }
                }
            }
            if !decoded.timeline.captionRanges.isEmpty || decoded.timeline.clips.contains(where: { $0.insertedSpeech != nil }) ||
                (decoded.timeline.clips.count == 1 && decoded.timeline.clips[0].timelineEndSec <= 0) {
                let candidate = try OpenScreenDocument(json: String(decoding: try JSONEncoder().encode(decoded), as: UTF8.self))
                _ = try NarrationCursor().step(document: candidate, request: ["resolveLegacy": true])
                decoded = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(try candidate.toJSON().utf8))
            }
            self.document = decoded
            self.currentProjectURL = url
            self.lastExportCache = nil
            self.commandHistory = OpenScreenCommandHistory()
            self.undoSources.removeAll()
            self.redoSources.removeAll()
            self.dirty = false
            self.selection = nil
            self.lastError = nil
            hydrateCompositionFromLegacyEditor()
            syncCoreDocumentFromModel()
            loadCursorSidecarForCurrentAssets()
            syncAudioAssetsToEngine()
            seek(to: 0)
            return true
        } catch {
            lastError = error.localizedDescription
            return false
        }
    }

    /// Writes the active Swift composition, camera, audio, and cursor settings into
    /// `document.legacyEditor` (preserving unknown keys) so `saveProject()`, `buildSceneJSON()`,
    /// and `buildExportPlan()` always reflect the exact inspector state.
    public func syncCompositionToLegacyEditor() {
        var legacy = document.legacyEditor ?? [:]
        let comp = composition

        let bgVal: String = {
            switch comp.backgroundKind {
            case .solid: return comp.backgroundColorHex
            case .gradient:
                if comp.wallpaperValue.contains("gradient") { return comp.wallpaperValue }
                let presets = BackgroundPaletteCatalog.gradPresets
                let idx = max(0, min(presets.count - 1, comp.backgroundGradientIndex))
                return presets[idx]
            case .image: return comp.wallpaperValue
            }
        }()
        legacy["wallpaper"] = .string(bgVal)
        legacy["wallpaperMotion"] = .string(comp.backgroundMotion.rawValue)
        legacy["backgroundBlur"] = .double(comp.backgroundBlur)
        legacy["aspectRatio"] = .string(comp.aspectRatio)
        legacy["formatFollowCursor"] = .bool(comp.formatFollowCursor)
        legacy["frame"] = .string(comp.framePreset.rawValue)
        legacy["frameTheme"] = .string(comp.frameTheme.lowercased() == "light" ? "light" : "dark")
        legacy["padding"] = .double(comp.padding)
        legacy["borderRadius"] = .double(comp.cornerRadius)
        legacy["shadowIntensity"] = .double(comp.shadowIntensity)
        legacy["motionBlurAmount"] = .double(comp.motionBlur)
        document.colorLut = nil
        legacy["lutPreset"] = .string(comp.lutPreset)
        if let cp = comp.lutCustomPath, !cp.isEmpty {
            legacy["lutCustomPath"] = .string(cp)
        } else {
            legacy.removeValue(forKey: "lutCustomPath")
        }
        legacy["lutIntensity"] = .double(min(1.0, max(0.0, comp.lutIntensity)))

        legacy["webcamLayoutPreset"] = .string(comp.layoutPreset.rawValue)
        legacy["showWebcam"] = .bool(comp.layoutPreset != .noWebcam)
        let anchorKebab = Self.webcamAnchorKebab(from: comp.webcamAnchor)
        if var regions = document.layoutRegions, !regions.isEmpty {
            var changed = false
            for idx in regions.indices where regions[idx].followsDefault == true {
                if regions[idx].preset != comp.layoutPreset {
                    regions[idx].preset = comp.layoutPreset
                    changed = true
                }
                if regions[idx].pipAnchor != nil {
                    regions[idx].pipAnchor = nil
                    changed = true
                }
            }
            let allMatch = regions.allSatisfy { reg in
                guard reg.preset == comp.layoutPreset && reg.legacyCamera == nil else { return false }
                if comp.layoutPreset == .pictureInPicture {
                    return (reg.pipAnchor ?? anchorKebab) == anchorKebab
                }
                return true
            }
            if allMatch {
                document.layoutRegions = nil
            } else if changed {
                document.layoutRegions = regions
            }
        }
        legacy["webcamMirrored"] = .bool(comp.webcamMirror)
        legacy["webcamReactiveZoom"] = .bool(comp.webcamReactiveZoom)
        legacy["webcamSizePreset"] = .double((comp.webcamSize * 100.0).rounded())
        legacy["webcamAnchor"] = .string(anchorKebab)
        let shapeStr: String = {
            switch comp.webcamShape {
            case .rectangle: return "rectangle"
            case .square: return "square"
            }
        }()
        legacy["webcamMaskShape"] = .string(shapeStr)
        legacy["webcamRoundness"] = .double(comp.resolvedWebcamRoundness)
        let camBgNorm: String = {
            switch comp.webcamBackgroundMode.lowercased() {
            case "transparent", "cutout": return "transparent"
            case "blur": return "blur"
            case "custom": return "custom"
            default: return "none"
            }
        }()
        legacy["webcamBackgroundMode"] = .string(camBgNorm)
        let keyingNorm: String = {
            let lower = comp.webcamKeyingMethod.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return (lower == "chromakey" || lower == "greenscreen") ? "chromakey" : "ai"
        }()
        legacy["webcamKeyingMethod"] = .string(keyingNorm)
        legacy["webcamChromaKeyColor"] = .string(comp.webcamChromaKeyColor.uppercased())
        legacy["webcamChromaKeySimilarity"] = .double(min(0.95, max(0.01, comp.webcamChromaKeySimilarity)))
        if legacy["webcamChromaKeySmoothness"] == nil {
            legacy["webcamChromaKeySmoothness"] = .double(0.15)
        }
        if legacy["webcamChromaKeySpill"] == nil {
            legacy["webcamChromaKeySpill"] = .double(0.50)
        }
        legacy["webcamBlurIntensity"] = .double(max(0.0, min(1.0, comp.webcamBlurIntensity)))
        legacy["webcamWallpaper"] = .string(comp.webcamWallpaper)
        let camShadowVal: Double = {
            switch comp.webcamShadow {
            case "None": return 0.0
            case "Light": return 0.3
            case "Strong": return 0.9
            default: return 0.6
            }
        }()
        legacy["webcamShadowIntensity"] = .double(camShadowVal)
        legacy.removeValue(forKey: "webcamCropPan")
        if let cropRect = comp.webcamCropRegion {
            legacy["webcamCropRegion"] = .object([
                "x": .double(cropRect.x),
                "y": .double(cropRect.y),
                "width": .double(cropRect.width),
                "height": .double(cropRect.height),
            ])
        } else {
            legacy.removeValue(forKey: "webcamCropRegion")
        }

        legacy["cursorShow"] = .bool(comp.editableCursorEnabled)
        legacy["cursorAutoHide"] = .bool(comp.cursorAutoHide)
        legacy["cursorTheme"] = .string(CursorAssetCatalog.shared.normalizedThemeId(comp.cursorTheme))
        legacy["cursorSize"] = .double(comp.cursorScale)
        legacy["cursorSmoothing"] = .double(comp.cursorSmoothing)
        legacy["cursorMotionBlur"] = .double(comp.cursorMotionBlur)
        legacy["cursorModel3d"] = .bool(comp.cursor3D)
        legacy["cursorTouchTrail"] = .bool(comp.cursorTouchTrail)
        legacy["cursorClickBounce"] = .double(comp.cursorClickBounce)
        legacy["cursorClickImpact"] = .bool(comp.clickImpact)
        legacy["cursorClickSound"] = .bool(comp.cursorClickSound)
        legacy["cursorClickSoundGainDb"] = .double(comp.cursorClickSoundGainDb)
        legacy["cursorAsArrow"] = .array(comp.cursorAsArrow.map { .string($0) })

        legacy["recordingMuted"] = .bool(muteRecording)
        legacy["voiceEnhance"] = .bool(comp.voiceEnhance)
        legacy["echoCancellation"] = .bool(comp.echoCancellation)
        legacy["mixToMono"] = .bool(comp.mixToMono)
        let normPreset = EditorCompositionSettings.normalizedLoudnessPreset(comp.loudnessPreset)
        legacy["loudnessPreset"] = .string(normPreset)
        if let targetLufs = EditorCompositionSettings.loudnessTargetLufs(for: normPreset) {
            legacy["loudnessTargetLufs"] = .double(targetLufs)
        } else {
            legacy["loudnessTargetLufs"] = .null
        }
        let rawGainDb = outputGain <= 0.001 ? -60.0 : 20.0 * log10(Double(outputGain))
        let clampedGainDb = outputGain <= 0.001 ? -60.0 : min(12.0, max(-12.0, rawGainDb))
        if abs(clampedGainDb) < 0.05 {
            legacy.removeValue(forKey: "audioGainDb")
            legacy.removeValue(forKey: "outputGainDb")
        } else {
            legacy["audioGainDb"] = .double(clampedGainDb)
        }

        if document.legacyEditor != legacy {
            document.legacyEditor = legacy
        }
    }

    public func hydrateCompositionFromLegacyEditor() {
        isHydratingComposition = true
        defer { isHydratingComposition = false }

        var next = EditorCompositionSettings()
        if let topLut = document.colorLut {
            if let rawPreset = topLut.preset?.trimmingCharacters(in: .whitespacesAndNewlines), !rawPreset.isEmpty {
                if rawPreset.hasPrefix("custom:") {
                    let cp = String(rawPreset.dropFirst("custom:".count)).trimmingCharacters(in: .whitespacesAndNewlines)
                    if !cp.isEmpty {
                        next.lutPreset = "custom"
                        next.lutCustomPath = cp
                    }
                } else {
                    next.lutPreset = rawPreset
                }
            }
            if let cp = topLut.customPath?.trimmingCharacters(in: .whitespacesAndNewlines), !cp.isEmpty {
                next.lutCustomPath = cp
                if next.lutPreset == "none" {
                    next.lutPreset = "custom"
                }
            }
            if let li = topLut.intensity, li.isFinite {
                next.lutIntensity = min(1.0, max(0.0, li))
            }
        }
        guard let legacy = document.legacyEditor else {
            composition = next
            muteRecording = false
            outputGain = 1.0
            return
        }
        func num(_ key: String) -> Double? {
            if case let .double(v) = legacy[key] { return v }
            if case let .int(v) = legacy[key] { return Double(v) }
            return nil
        }
        if case let .string(wp) = legacy["wallpaper"] {
            next.wallpaperValue = wp
            if wp.hasPrefix("#") {
                next.backgroundKind = .solid
                next.backgroundColorHex = wp
            } else if wp.contains("gradient") {
                next.backgroundKind = .gradient
                if let v25Idx = BackgroundPaletteCatalog.presetIndex(for: wp) {
                    next.backgroundGradientIndex = v25Idx
                } else {
                    let lowerWp = wp.lowercased()
                    if lowerWp.contains("#1e3a8a") {
                        next.backgroundGradientIndex = 1
                    } else if lowerWp.contains("#064e3b") {
                        next.backgroundGradientIndex = 2
                    } else if lowerWp.contains("#3b0764") {
                        next.backgroundGradientIndex = 3
                    } else {
                        next.backgroundGradientIndex = 0
                    }
                }
            } else {
                next.backgroundKind = .image
            }
        }
        if let gradIdx = num("backgroundGradientIndex") {
            next.backgroundGradientIndex = max(0, min(BackgroundPaletteCatalog.gradPresets.count - 1, Int(gradIdx)))
        }
        if case let .string(motion) = legacy["wallpaperMotion"],
           let parsedMotion = BackgroundMotion(rawValue: motion.lowercased()) {
            next.backgroundMotion = parsedMotion
        }
        if case let .string(ar) = legacy["aspectRatio"], !ar.isEmpty {
            next.aspectRatio = ar
        }
        if case let .bool(ff) = legacy["formatFollowCursor"] {
            next.formatFollowCursor = ff
            next.formatFollowCursorExplicit = true
        }
        if let p = num("padding") { next.padding = p }
        if let r = num("borderRadius") { next.cornerRadius = r }
        if let s = num("shadowIntensity") {
            next.shadowIntensity = s
            next.shadowLevel = s <= 0.05 ? "None" : (s <= 0.4 ? "Light" : (s >= 0.75 ? "Strong" : "Medium"))
        }
        if let b = num("backgroundBlur") { next.backgroundBlur = b }
        if let m = num("motionBlurAmount") { next.motionBlur = m }
        if let lpVal = legacy["lutPreset"] {
            if case let .string(lp) = lpVal {
                let trimmed = lp.trimmingCharacters(in: .whitespacesAndNewlines)
                if trimmed.hasPrefix("custom:") {
                    let cp = String(trimmed.dropFirst("custom:".count)).trimmingCharacters(in: .whitespacesAndNewlines)
                    if !cp.isEmpty {
                        next.lutPreset = "custom"
                        next.lutCustomPath = cp
                    } else {
                        next.lutPreset = "none"
                        next.lutCustomPath = nil
                    }
                } else if !trimmed.isEmpty {
                    next.lutPreset = trimmed
                    if trimmed != "custom" && legacy["lutCustomPath"] == nil {
                        next.lutCustomPath = nil
                    }
                } else {
                    next.lutPreset = "none"
                    next.lutCustomPath = nil
                }
            } else if case .null = lpVal {
                next.lutPreset = "none"
                next.lutCustomPath = nil
            }
        }
        if let cpVal = legacy["lutCustomPath"] {
            if case let .string(cp) = cpVal {
                let trimmed = cp.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty {
                    next.lutCustomPath = trimmed
                    if next.lutPreset == "none" {
                        next.lutPreset = "custom"
                    }
                } else {
                    next.lutCustomPath = nil
                    if next.lutPreset == "custom" || next.lutPreset.hasPrefix("custom:") {
                        next.lutPreset = "none"
                    }
                }
            } else if case .null = cpVal {
                next.lutCustomPath = nil
                if next.lutPreset == "custom" || next.lutPreset.hasPrefix("custom:") {
                    next.lutPreset = "none"
                }
            }
        }
        if let li = num("lutIntensity") {
            next.lutIntensity = min(1.0, max(0.0, li))
        }
        if case let .string(f) = legacy["frame"] {
            next.framePreset = FramePreset(rawValue: f) ?? .none
        }
        if case let .string(ft) = legacy["frameTheme"] {
            next.frameTheme = ft.lowercased() == "light" ? "Light" : "Dark"
        }
        if case let .string(preset) = legacy["webcamLayoutPreset"],
           let parsed = LayoutPresetModel(rawValue: preset) {
            next.layoutPreset = parsed
        } else if case let .bool(showWebcam) = legacy["showWebcam"], !showWebcam {
            next.layoutPreset = .noWebcam
        }
        if case let .bool(mirrored) = legacy["webcamMirrored"] ?? legacy["webcamMirror"] {
            next.webcamMirror = mirrored
        }
        if case let .bool(reactive) = legacy["webcamReactiveZoom"] { next.webcamReactiveZoom = reactive }
        if let sz = num("webcamSizePreset") {
            next.webcamSize = max(0.12, min(0.45, sz / 100.0))
        }
        let legacyRoundness = num("webcamRoundness").map { min(1.0, max(0.0, $0)) }
        if case let .string(shape) = legacy["webcamMaskShape"] {
            switch shape.lowercased() {
            case "circle":
                next.webcamShape = .square
                next.webcamRoundness = legacyRoundness ?? 1.0
            case "square":
                next.webcamShape = .square
                next.webcamRoundness = legacyRoundness ?? WebcamMaskProportion.square.defaultRoundness
            case "rectangle", "original", "rounded":
                next.webcamShape = .rectangle
                next.webcamRoundness = legacyRoundness ?? WebcamMaskProportion.rectangle.defaultRoundness
            default:
                next.webcamShape = .rectangle
                next.webcamRoundness = legacyRoundness ?? WebcamMaskProportion.rectangle.defaultRoundness
            }
        } else if let r = legacyRoundness {
            next.webcamRoundness = r
            next.webcamShape = r >= 0.7 ? .square : .rectangle
        }
        if case let .string(camBg) = legacy["webcamBackgroundMode"] {
            switch camBg.lowercased() {
            case "transparent", "cutout": next.webcamBackgroundMode = "Transparent"
            case "chromakey", "greenscreen":
                next.webcamBackgroundMode = "Transparent"
                next.webcamKeyingMethod = "chromakey"
            case "blur": next.webcamBackgroundMode = "Blur"
            case "custom": next.webcamBackgroundMode = "Custom"
            default: next.webcamBackgroundMode = "None"
            }
        }
        if case let .string(keying) = legacy["webcamKeyingMethod"] {
            let lower = keying.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            next.webcamKeyingMethod = (lower == "chromakey" || lower == "greenscreen") ? "chromakey" : "ai"
        }
        if case let .string(keyColor) = legacy["webcamChromaKeyColor"] {
            let trimmed = keyColor.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
            if trimmed.count == 7, trimmed.hasPrefix("#") {
                next.webcamChromaKeyColor = trimmed
            }
        }
        if let sim = num("webcamChromaKeySimilarity") {
            next.webcamChromaKeySimilarity = min(0.95, max(0.01, sim))
        }
        if let wb = num("webcamBlurIntensity") {
            next.webcamBlurIntensity = max(0.0, min(1.0, wb))
        }
        if case let .string(ww) = legacy["webcamWallpaper"],
           !ww.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            next.webcamWallpaper = ww
        }
        if let ws = num("webcamShadowIntensity") {
            next.webcamShadow = ws <= 0.05 ? "None" : (ws <= 0.4 ? "Light" : (ws >= 0.75 ? "Strong" : "Medium"))
        }
        if case let .string(anchor) = legacy["webcamAnchor"] {
            switch anchor.lowercased() {
            case "top-left", "topleft": next.webcamAnchor = "TopLeft"
            case "top", "top-center", "topcenter": next.webcamAnchor = "TopCenter"
            case "top-right", "topright": next.webcamAnchor = "TopRight"
            case "left", "middle-left", "middleleft": next.webcamAnchor = "MiddleLeft"
            case "center", "middle-center", "middlecenter": next.webcamAnchor = "Center"
            case "right", "middle-right", "middleright": next.webcamAnchor = "MiddleRight"
            case "bottom-left", "bottomleft": next.webcamAnchor = "BottomLeft"
            case "bottom", "bottom-center", "bottomcenter": next.webcamAnchor = "BottomCenter"
            default: next.webcamAnchor = "BottomRight"
            }
        }
        if case let .object(cropReg) = legacy["webcamCropRegion"] {
            func regNum(_ k: String) -> Double? {
                if case let .double(v) = cropReg[k] { return v }
                if case let .int(v) = cropReg[k] { return Double(v) }
                return nil
            }
            let x = regNum("x") ?? 0.0
            let y = regNum("y") ?? 0.0
            let w = regNum("width") ?? 1.0
            let h = regNum("height") ?? 1.0
            next.setWebcamCropRect(x: x, y: y, width: w, height: h)
        } else if case let .object(cropPan) = legacy["webcamCropPan"] {
            func objNum(_ k: String) -> Double? {
                if case let .double(v) = cropPan[k] { return v }
                if case let .int(v) = cropPan[k] { return Double(v) }
                return nil
            }
            let cx = min(1.0, max(-1.0, objNum("x") ?? 0.0))
            let cy = min(1.0, max(-1.0, objNum("y") ?? 0.0))
            let zoom = min(3.0, max(1.0, objNum("zoom") ?? 1.0))
            let rect = WebcamCropMath.normalizedRect(cropX: cx, cropY: cy, zoom: zoom)
            next.setWebcamCropRect(x: rect.x, y: rect.y, width: rect.size, height: rect.size)
        }
        if case let .bool(show) = legacy["cursorShow"] { next.editableCursorEnabled = show }
        if case let .bool(ah) = legacy["cursorAutoHide"] { next.cursorAutoHide = ah }
        if case let .string(theme) = legacy["cursorTheme"] {
            next.cursorTheme = CursorAssetCatalog.shared.normalizedThemeId(theme)
        }
        if let cs = num("cursorSize") { next.cursorScale = max(0.5, min(6.0, cs)) }
        if let sm = num("cursorSmoothing") { next.cursorSmoothing = max(0.0, min(1.0, sm)) }
        if let mb = num("cursorMotionBlur") { next.cursorMotionBlur = max(0.0, min(1.0, mb)) }
        if case let .bool(m3d) = legacy["cursorModel3d"] { next.cursor3D = m3d }
        if case let .bool(trail) = legacy["cursorTouchTrail"] {
            next.cursorTouchTrail = trail
        } else if case let .object(cursorObj) = legacy["cursor"],
                  case let .bool(trail) = cursorObj["touchTrail"] {
            next.cursorTouchTrail = trail
        }
        if let cb = num("cursorClickBounce") {
            next.cursorClickBounce = max(0.0, min(2.0, cb))
        } else if case let .bool(cbBool) = legacy["cursorClickBounce"] {
            next.cursorClickBounce = cbBool ? 1.0 : 0.0
        }
        if case let .bool(ci) = legacy["cursorClickImpact"] { next.clickImpact = ci }
        if case let .bool(csnd) = legacy["cursorClickSound"] { next.cursorClickSound = csnd }
        if let cdb = num("cursorClickSoundGainDb") {
            next.cursorClickSoundGainDb = max(-24.0, min(0.0, cdb))
        } else if let linear = num("cursorClickSoundVolume") ?? num("clickSoundVolume") {
            next.cursorClickSoundGainDb = Self.clickVolumeDb(fromLinearGain: linear)
        }
        if case let .array(arr) = legacy["cursorAsArrow"] {
            next.cursorAsArrow = arr.compactMap {
                if case let .string(s) = $0 { return s.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
                return nil
            }
        }
        if case let .bool(ve) = legacy["voiceEnhance"] {
            next.voiceEnhance = ve
        }
        if case let .bool(aec) = legacy["echoCancellation"] {
            next.echoCancellation = aec
        }
        if case let .bool(mono) = legacy["mixToMono"] {
            next.mixToMono = mono
        }
        if case let .string(lp) = legacy["loudnessPreset"] ?? legacy["recordingNormalization"] {
            next.loudnessPreset = EditorCompositionSettings.normalizedLoudnessPreset(lp)
        } else if case .null = legacy["loudnessTargetLufs"] {
            next.loudnessPreset = "off"
        } else if let lufs = num("loudnessTargetLufs") {
            next.loudnessPreset = EditorCompositionSettings.loudnessPreset(fromTargetLufs: lufs)
        }
        composition = next
        LiveAudioEngine.shared.setVoiceEnhanceEnabled(next.voiceEnhance)
        LiveAudioEngine.shared.setMixToMonoEnabled(next.mixToMono)
        if next.echoCancellation {
            pollEchoCancellationIfNeeded()
        } else {
            aecComputing = false
        }

        if case let .bool(rm) = legacy["recordingMuted"] {
            muteRecording = rm
        } else if case let .bool(mr) = legacy["muteRecording"] {
            muteRecording = mr
        } else {
            muteRecording = false
        }
        if let gdb = num("audioGainDb") ?? num("outputGainDb") {
            let clampedDb = min(12.0, max(-12.0, gdb))
            outputGain = gdb <= -59.5 ? 0.0 : Float(min(4.0, max(0.0, pow(10.0, clampedDb / 20.0))))
        } else {
            outputGain = 1.0
        }
    }

    public var recordedCursorTypes: [String] {
        var found: [String] = []
        var seen: Set<String> = []
        for s in cursorSamples {
            let t = s.cursorType.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if !t.isEmpty && t != "arrow" && t != "default" && seen.insert(t).inserted {
                found.append(t)
            }
        }
        return found.sorted()
    }

    public var hasRecordedClicks: Bool {
        cursorSamples.contains(where: { $0.clicked })
    }

    public func loadCursorSidecarForCurrentAssets() {
        cursorSamples = []
        cursorSamplesByAssetId = [:]
        cursorSidecarURL = nil
        for asset in document.assets where asset.kind == .video && !asset.originalPath.isEmpty {
            let videoPath = asset.originalPath
            let candidates = [
                URL(fileURLWithPath: videoPath + ".cursor.json"),
                URL(fileURLWithPath: videoPath).deletingPathExtension().appendingPathExtension("cursor.json"),
            ]
            for url in candidates where FileManager.default.fileExists(atPath: url.path) {
                guard let data = try? Data(contentsOf: url) else { continue }
                var parsed: [RecordedCursorSample]?
                if let v2 = try? JSONDecoder().decode(CursorSidecarV2File.self, from: data) {
                    parsed = v2.samples.map {
                        let kind = $0.interactionType.lowercased()
                        let isClick = kind == "click" || kind == "double-click" || kind == "right-click" || kind == "middle-click"
                        let shape = ($0.cursorType ?? "arrow").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                        return RecordedCursorSample(
                            timeSec: $0.timeMs / 1000.0,
                            nx: $0.cx,
                            ny: $0.cy,
                            clicked: isClick,
                            visible: $0.visible,
                            cursorType: shape.isEmpty ? "arrow" : shape
                        )
                    }
                } else if let legacy = try? JSONDecoder().decode(RecordedCursorTrack.self, from: data) {
                    parsed = legacy.samples
                }
                if let parsed {
                    cursorSamplesByAssetId[asset.id] = parsed
                    if cursorSidecarURL == nil {
                        cursorSidecarURL = url
                        cursorSamples = parsed
                    }
                    break
                }
            }
        }
    }

    public func saveProject() {
        syncCoreDocumentFromModel()
        if let projectURL = currentProjectURL, let coreDocument, let json = try? coreDocument.toJSON() {
            do {
                try json.write(to: projectURL, atomically: true, encoding: .utf8)
                dirty = false
            } catch {
                lastError = error.localizedDescription
            }
        }
        guard let store, let coreDocument else {
            dirty = false
            return
        }
        do {
            try store.save(coreDocument)
            dirty = false
            projects = try store.listProjects()
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func createCheckpoint() -> CheckpointSummaryDTO? {
        syncCoreDocumentFromModel()
        guard let store, let coreDocument else { return nil }
        return try? store.createCheckpoint(for: coreDocument)
    }

    public func buildSceneJSON(width: UInt32 = 1920, height: UInt32 = 1080, fps: Double = 60.0) -> String? {
        syncCoreDocumentFromModel()
        guard let raw = try? coreDocument?.buildSceneJSON(width: width, height: height, fps: fps) else { return nil }
        return (try? OpenScreenAppServices.resolveSceneAssetsJSON(raw)) ?? raw
    }

    public func buildExportPlan(
        format: ExportFormatDTO,
        quality: ExportQualityDTO,
        width: UInt32,
        height: UInt32,
        fps: Double,
        outputPath: String
    ) -> ExportPlanDTO? {
        syncCoreDocumentFromModel()
        let config = ExportConfigDTO(
            width: width,
            height: height,
            fps: fps,
            format: format,
            quality: quality,
            outputPath: outputPath,
            muteRecording: muteRecording
        )
        return try? coreDocument?.exportPlan(config)
    }

    /// Serialize the current in-memory document and revision for the native MCP live editor host.
    public func liveEditorSnapshotJSON() -> String? {
        guard !document.project.id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        guard let docJSON = try? makeSnapshot() else { return nil }
        let payload: [String: Any] = [
            "projectId": document.project.id,
            "revision": documentRevision,
            "documentJson": docJSON,
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: payload) else {
            return nil
        }
        return String(decoding: data, as: UTF8.self)
    }

    /// Revision-guarded live MCP mutation pushing ONE atomic Undo step (`Cmd+Z`) and
    /// refreshing Metal preview, timeline, composition, audio, and narration immediately.
    public func applyLiveMcpDocument(
        expectedRevision: UInt64,
        nextDocJSON: String,
        summary: String
    ) -> String {
        if expectedRevision != documentRevision {
            return "{\"status\":\"stale_revision\",\"currentRevision\":\(documentRevision)}"
        }
        do {
            try applyAgentDocumentJSON(nextDocJSON)
            let trimmed = summary.trimmingCharacters(in: .whitespacesAndNewlines)
            lastCommandLabel = trimmed.isEmpty ? "MCP Edit" : "MCP: \(trimmed)"
            return "{\"status\":\"applied\",\"newRevision\":\(documentRevision)}"
        } catch {
            let payload: [String: Any] = [
                "status": "failed",
                "message": error.localizedDescription,
            ]
            if let data = try? JSONSerialization.data(withJSONObject: payload) {
                return String(decoding: data, as: UTF8.self)
            }
            return "{\"status\":\"failed\",\"message\":\"Live MCP apply failed\"}"
        }
    }

    /// Apply a mutated `AxcutDocument` JSON produced by the SSOT Live MCP host
    /// (invoked by ACP agents or external MCP clients), updating undo history, legacy
    /// composition state, live audio engine assets, and Transcript V3 narration projection.
    public func applyAgentDocumentJSON(_ json: String) throws {
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        let decoded = try JSONDecoder().decode(AxcutDocumentModel.self, from: data)
        undoSources.append(.localSnapshot(document))
        redoSources.removeAll()
        document = decoded
        dirty = true
        hydrateCompositionFromLegacyEditor()
        syncCoreDocumentFromModel()
        syncAudioAssetsToEngine()
        syncTransportAfterEdit()
        narration.reload(self)
    }

    public func transcribeCoreLoopback(request: SttTranscribeRequestDTO) -> SttTranscribeResponseDTO? {
        do {
            return try OpenScreenEngine.transcribeLoopback(request)
        } catch {
            lastError = error.localizedDescription
            return nil
        }
    }

    public func resolveNativePosition(rawSec: Double) -> (clipIndex: Int32, sourceSec: Double)? {
        try? coreDocument?.resolveNativePosition(rawSec: rawSec)
    }

    private var copiedRegion: [String: Any]?

    // MARK: - Shared C-ABI Command History, Undo/Redo & Local Mutations

    @discardableResult
    public func applyCoreCommand(_ payload: [String: Any]) -> CommandOutcomeDTO? {
        if coreDocument == nil {
            syncCoreDocumentFromModel()
        }
        guard let coreDocument,
              let data = try? JSONSerialization.data(withJSONObject: payload),
              let cmdJSON = String(data: data, encoding: .utf8) else {
            return nil
        }
        do {
            let outcome = try coreDocument.applyCommandJSON(cmdJSON, history: commandHistory)
            undoSources.append(.coreCommand)
            redoSources.removeAll()
            lastCommandLabel = outcome.label
            dirty = true
            syncModelFromCoreDocument()
            return outcome
        } catch {
            lastError = error.localizedDescription
            return nil
        }
    }

    private func syncTransportAfterEdit() {
        // Removing the final clip or undoing an insertion can move the
        // project end behind the playhead. Seek the audio clock as well.
        let end = totalDurationSec
        if timelineSec > end { seek(to: end) }
        else { refreshAudioMix() }
    }

    /// Records the current document (with synced `legacyEditor`) as an undo checkpoint.
    public func recordUndoCheckpoint() {
        syncCompositionToLegacyEditor()
        undoSources.append(.localSnapshot(document))
        redoSources.removeAll()
    }

    /// Applies a discrete composition edit with an automatic undo checkpoint.
    public func mutateComposition(_ transform: (inout EditorCompositionSettings) -> Void) {
        syncCompositionToLegacyEditor()
        let before = document
        var next = composition
        transform(&next)
        guard next != composition else { return }
        undoSources.append(.localSnapshot(before))
        redoSources.removeAll()
        composition = next
    }

    /// Begins a continuous slider drag on composition/audio settings; call `commitCompositionDragUndo()` on drag end.
    public func beginCompositionDragUndo() {
        guard pendingDragUndoSnapshot == nil else { return }
        syncCompositionToLegacyEditor()
        pendingDragUndoSnapshot = document
    }

    /// Commits a single undo checkpoint for a completed slider drag if the document actually changed.
    public func commitCompositionDragUndo() {
        guard let before = pendingDragUndoSnapshot else { return }
        pendingDragUndoSnapshot = nil
        syncCompositionToLegacyEditor()
        if before != document {
            undoSources.append(.localSnapshot(before))
            redoSources.removeAll()
        }
    }

    public func mutate(_ transform: (inout AxcutDocumentModel) -> Void) {
        undoSources.append(.localSnapshot(document))
        redoSources.removeAll()
        let oldAspect = annotatedFrameAspect(token: composition.aspectRatio)
        transform(&document)
        document.project.updatedAt = ISO8601DateFormatter().string(from: Date())
        dirty = true
        syncCoreDocumentFromModel()
        refitAnnotations(from: oldAspect)
        syncAudioAssetsToEngine()
        syncTransportAfterEdit()
    }

    /// What was measured in the sound outlives an undo, as in the shared history.
    private func restore(_ snapshot: AxcutDocumentModel) {
        let (spans, words) = (document.voiceSpans, document.spokenVoices)
        document = snapshot
        guard spans != snapshot.voiceSpans || words != snapshot.spokenVoices else { return }
        struct Measured: Encodable {
            let spans: [String: [[Double]]]
            let words: [String: AnyCodableValue]
        }
        guard let data = try? JSONEncoder().encode(Measured(spans: spans ?? [:], words: words ?? [:])),
              let measured = try? JSONSerialization.jsonObject(with: data),
              let core = try? OpenScreenDocument(json: makeSnapshot()),
              (try? NarrationCursor().step(document: core, request: ["followVoice": measured])) != nil,
              let updated = try? JSONDecoder().decode(AxcutDocumentModel.self, from: Data(core.toJSON().utf8))
        else { return }
        document = updated
    }

    /// Words moved onto the measured voice. Not an edit, so nothing to undo.
    func followVoice(_ updated: AxcutDocumentModel) {
        document = updated
        dirty = true
        syncCoreDocumentFromModel()
        syncTransportAfterEdit()
    }

    /// Puts an annotation in the box its type belongs to (the frame, or the footage for a blur)
    /// without moving it on screen. Part of the edit in progress: records no undo step of its own.
    func reanchorAnnotation(id: String, at sec: Double) {
        guard document.annotations.contains(where: {
            $0.id == id && ($0.space == "frame") == ($0.type == .blur)
        }) else { return }
        applyAnnotationCommand(["type": "reanchorAnnotation", "id": id, "atSec": sec])
    }

    /// Width over height of the output frame, `nil` when no annotation depends on it.
    private func annotatedFrameAspect(token: String) -> Double? {
        guard document.annotations.contains(where: { $0.space == "frame" }),
              let dims = try? coreDocument?.computeExportDimensions(quality: "1080p", aspectRatioOverride: token),
              dims.height > 0 else { return nil }
        return Double(dims.width) / Double(dims.height)
    }

    /// Keeps the shape of the annotations when an edit reshaped the frame, within the same undo step.
    private func refitAnnotations(from oldAspect: Double?) {
        guard let oldAspect,
              let newAspect = annotatedFrameAspect(token: composition.aspectRatio),
              abs(newAspect - oldAspect) > 1e-3 else { return }
        applyAnnotationCommand(["type": "refitAnnotations", "fromAspect": oldAspect, "toAspect": newAspect])
    }

    private func applyAnnotationCommand(_ payload: [String: Any]) {
        guard let coreDocument,
              let command = try? JSONSerialization.data(withJSONObject: payload) else { return }
        do {
            _ = try coreDocument.applyCommandJSON(String(decoding: command, as: UTF8.self), history: nil)
            let json = Data(try coreDocument.toJSON().utf8)
            document.annotations = try JSONDecoder().decode(AxcutDocumentModel.self, from: json).annotations
            coreDocumentRevision &+= 1
            onPreviewNeedsRender?()
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func undo() {
        guard let source = undoSources.popLast() else { return }
        switch source {
        case .coreCommand:
            if let coreDocument, let label = try? coreDocument.undo(history: commandHistory) {
                redoSources.append(.coreCommand)
                lastCommandLabel = "Undo: \(label)"
                dirty = true
                syncModelFromCoreDocument()
            }
        case let .localSnapshot(previous):
            redoSources.append(.localSnapshot(document))
            restore(previous)
            dirty = true
            hydrateCompositionFromLegacyEditor()
            syncCoreDocumentFromModel()
            syncAudioAssetsToEngine()
            syncTransportAfterEdit()
        }
    }

    public func redo() {
        guard let source = redoSources.popLast() else { return }
        switch source {
        case .coreCommand:
            if let coreDocument, let label = try? coreDocument.redo(history: commandHistory) {
                undoSources.append(.coreCommand)
                lastCommandLabel = "Redo: \(label)"
                dirty = true
                syncModelFromCoreDocument()
            }
        case let .localSnapshot(next):
            undoSources.append(.localSnapshot(document))
            restore(next)
            dirty = true
            hydrateCompositionFromLegacyEditor()
            syncCoreDocumentFromModel()
            syncAudioAssetsToEngine()
            syncTransportAfterEdit()
        }
    }

    // MARK: - Playback & Single Master Clock (`os_clock_*`) Sync

    public var lastScrubInputHostTime: CFTimeInterval?
    public var onScrubFrameRequested: (@MainActor () -> Void)?
    public var onTransportActivityChanged: (@MainActor () -> Void)?
    public var onPreviewNeedsRender: (@MainActor () -> Void)?

    public func seek(to seconds: Double) {
        let clamped = max(0, min(seconds, max(0.01, totalDurationSec)))
        timelineSec = clamped
        if isScrubbing {
            lastScrubInputHostTime = CACurrentMediaTime()
            LiveAudioEngine.shared.seekMasterClock(to: clamped, clock: playbackClock)
            onScrubFrameRequested?()
            return
        }
        perfTelemetry.recordA11ySync(duringScrub: false)
        LiveAudioEngine.shared.seekMasterClock(to: clamped, clock: playbackClock)
        refreshAudioMix(force: true)
        onPreviewNeedsRender?()
    }

    /// Reads authoritative 1.00x playback time exclusively from `os_clock_read_heard_state`
    /// published by `LiveAudioEngine` (never double-advancing on display-link ticks).
    public func syncFromMasterClock() {
        guard playing, !isScrubbing else { return }
        let state = LiveAudioEngine.shared.readMasterClockState()
        let spans = keptRawSpans
        let lastKeptEnd = spans.last?.end ?? totalDurationSec
        var heard = lastKeptEnd > 0 ? min(state.heardSec, lastKeptEnd) : max(0, state.heardSec)
        var forcedBoundaryJump = false
        // Skip any trim cut if the hardware clock crossed into a removed span
        if !spans.isEmpty {
            let inKept = spans.contains { heard >= $0.start - 1e-4 && heard <= $0.end + 1e-4 }
            if !inKept {
                forcedBoundaryJump = true
                if let next = spans.first(where: { $0.start > heard }) {
                    heard = next.start
                    LiveAudioEngine.shared.seekMasterClock(to: heard, clock: playbackClock)
                } else {
                    heard = lastKeptEnd
                    playing = false
                    LiveAudioEngine.shared.pauseMasterPlayback(at: heard, clock: playbackClock)
                    perfTelemetry.recordA11ySync(duringScrub: false)
                }
            }
        }
        timelineSec = heard
        if !state.playing {
            playing = false
            perfTelemetry.recordA11ySync(duringScrub: false)
        }
        refreshAudioMix(force: forcedBoundaryJump)
        let regionRate = latestAudioPlan?.playbackRate ?? 1.0
        let effRate = regionRate * playbackRate
        let prevMaster = lastAppliedMasterParams
        if prevMaster == nil
            || abs(prevMaster!.rate - effRate) > 1e-4
            || abs(prevMaster!.durationSec - lastKeptEnd) > 1e-4
            || prevMaster!.loopEnabled != loopEnabled {
            lastAppliedMasterParams = (effRate, lastKeptEnd, loopEnabled)
            LiveAudioEngine.shared.updateMasterRateAndLoop(
                rate: effRate,
                durationSec: lastKeptEnd,
                loopEnabled: loopEnabled
            )
        }
    }

    public func advancePlayback(deltaSec: Double) {
        guard playing, deltaSec > 0 else { return }
        // Kept for deterministic unit-test stepping when master audio clock is not active.
        if playbackClock.isAudioActive {
            syncFromMasterClock()
            return
        }
        let rate = latestAudioPlan?.playbackRate ?? 1.0
        let (nextRaw, finished) = advanceRawSkippingCuts(from: timelineSec, by: deltaSec * rate * playbackRate)
        if finished {
            if loopEnabled {
                timelineSec = keptRawSpans.first?.start ?? 0
            } else {
                timelineSec = nextRaw
                playing = false
            }
        } else {
            timelineSec = max(0, nextRaw)
        }
        refreshAudioMix()
    }

    public func togglePlay() {
        let spans = keptRawSpans
        let firstKept = spans.first?.start ?? 0
        let lastKept = spans.last?.end ?? totalDurationSec
        if !playing {
            if lastKept > 0, timelineSec >= lastKept - 0.01 {
                timelineSec = firstKept
            } else if !spans.isEmpty,
                      !spans.contains(where: { timelineSec >= $0.start - 1e-4 && timelineSec < $0.end - 1e-4 }) {
                timelineSec = spans.first(where: { $0.start >= timelineSec })?.start ?? firstKept
            }
        }
        playing.toggle()
        syncAudioAssetsToEngine()
        LiveAudioEngine.shared.setVoiceEnhanceEnabled(composition.voiceEnhance)
        LiveAudioEngine.shared.setMixToMonoEnabled(composition.mixToMono)
        refreshAudioMix(force: true)
        let effectiveRate = (latestAudioPlan?.playbackRate ?? 1.0) * playbackRate
        lastAppliedMasterParams = (effectiveRate, lastKept, loopEnabled)
        if playing {
            LiveAudioEngine.shared.startMasterPlayback(
                atTimelineSec: timelineSec,
                durationSec: lastKept,
                rate: effectiveRate,
                loopEnabled: loopEnabled,
                clock: playbackClock,
                initialPlan: latestAudioPlan,
                masterGain: outputGain <= 0.001 ? 0.0 : 1.0,
                transportRate: playbackRate
            )
        } else {
            LiveAudioEngine.shared.pauseMasterPlayback(at: timelineSec, clock: playbackClock)
        }
        if !isScrubbing {
            perfTelemetry.recordA11ySync(duringScrub: false)
        }
    }

    public func stopPlayback() {
        if playing {
            playing = false
            LiveAudioEngine.shared.pauseMasterPlayback(at: timelineSec, clock: playbackClock)
        }
    }

    /// Computes sorted audio mix boundary timestamps and fade-ramp windows once per document revision.
    private func audioMixTopology() -> (boundaries: [Double], fadeWindows: [(start: Double, end: Double)]) {
        if let b = cachedAudioBoundaries, let f = cachedAudioFadeWindows {
            return (b, f)
        }
        var edges: [Double] = [0.0, max(0.0, totalDurationSec)]
        var fades: [(start: Double, end: Double)] = []
        for clip in sortedClips {
            edges.append(max(0.0, clip.timelineStartSec))
            edges.append(max(0.0, clip.timelineEndSec))
        }
        for span in keptRawSpans {
            let s = max(0.0, span.start)
            let e = max(0.0, span.end)
            // Rust `kept_span_containing_raw` uses `-1e-6` on start and `-1e-9`/`+1e-6` on end;
            // isolate those collar thresholds so boundary evaluations can never poison adjacent segments.
            edges.append(max(0.0, s - 1e-6))
            edges.append(s)
            edges.append(max(0.0, e - 1e-9))
            edges.append(e)
            edges.append(e + 1e-6)
        }
        for mute in document.timeline.muteRanges {
            edges.append(max(0.0, mute.startSec))
            edges.append(max(0.0, mute.endSec))
        }
        for spd in document.timeline.speedRanges {
            edges.append(max(0.0, spd.startSec))
            edges.append(max(0.0, spd.endSec))
        }
        if let legacy = document.legacyEditor,
           case let .array(regions) = legacy["speedRegions"] {
            func msValue(_ obj: [String: AnyCodableValue], _ key: String) -> Double? {
                if case let .double(v) = obj[key] { return v }
                if case let .int(v) = obj[key] { return Double(v) }
                return nil
            }
            func exactSecThreshold(forMs ms: Double) -> Double {
                var sec = max(0.0, ms / 1000.0)
                if sec * 1000.0 < ms {
                    sec = sec.nextUp
                }
                return sec
            }
            for item in regions {
                if case let .object(obj) = item {
                    if let s = msValue(obj, "startMs") { edges.append(exactSecThreshold(forMs: s)) }
                    if let e = msValue(obj, "endMs") { edges.append(exactSecThreshold(forMs: e)) }
                }
            }
        }
        for track in document.audioTracks {
            let s = max(0.0, track.startMs / 1000.0)
            let e = max(s, track.endMs / 1000.0)
            edges.append(s)
            edges.append(e)
            if track.fadeInMs > 0 {
                let fiEnd = min(e, s + Double(track.fadeInMs) / 1000.0)
                edges.append(fiEnd)
                fades.append((s, fiEnd))
            }
            if track.fadeOutMs > 0 {
                let foStart = max(s, e - Double(track.fadeOutMs) / 1000.0)
                edges.append(foStart)
                fades.append((foStart, e))
            }
            if let cid = track.clipId,
               let clip = sortedClips.first(where: { $0.id == cid }),
               let srcStart = track.sourceStartSec,
               let srcEnd = track.sourceEndSec {
                let base = clip.timelineStartSec - clip.sourceStartSec
                edges.append(max(0.0, base + srcStart))
                edges.append(max(0.0, base + srcEnd))
            }
        }
        edges.sort()
        var deduped: [Double] = []
        deduped.reserveCapacity(edges.count)
        for v in edges where v.isFinite {
            if let last = deduped.last, v <= last { continue }
            deduped.append(v)
        }
        cachedAudioBoundaries = deduped
        cachedAudioFadeWindows = fades
        return (deduped, fades)
    }

    private func audioSegmentInterval(for t: Double) -> (start: Double, end: Double, inFade: Bool) {
        let (boundaries, fadeWindows) = audioMixTopology()
        let inFade = fadeWindows.contains { t >= $0.start - 1e-4 && t <= $0.end + 1e-4 }
        // Exact half-open binary search `[loEdge, hiEdge)` matching Rust `resolve_audio_mix`
        // (`t >= start && t < end`) with zero epsilon skew so `t = edge - 1e-15` never gets
        // bucketed into `[edge, nextEdge)`.
        var lo = 0
        var hi = boundaries.count
        while lo < hi {
            let mid = lo + (hi - lo) / 2
            if boundaries[mid] <= t {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        var segStart = lo > 0 ? boundaries[lo - 1] : 0.0
        var segEnd = lo < boundaries.count ? boundaries[lo] : Double.greatestFiniteMagnitude
        // If standalone audio tracks coexist with trims/speed regions (programme-time placement),
        // bound the cached segment to ±0.15s so track entry/exit stays sample-accurate.
        if !document.audioTracks.isEmpty
            && (!document.timeline.trimRanges.isEmpty || !document.timeline.speedRanges.isEmpty) {
            segStart = max(segStart, t - 0.15)
            segEnd = min(segEnd, t + 0.15)
        }
        return (segStart, segEnd, inFade)
    }

    /// A volume curve changes the gain inside a clip, not only at its edges.
    private var hasLevelCurves: Bool {
        document.timeline.clips.contains { $0.sound != nil } || document.audioTracks.contains { $0.levelKeys != nil }
    }

    public func refreshAudioMix(force: Bool = false) {
        guard let coreDocument else { return }
        let t = timelineSec

        if !force,
           let cached = cachedAudioSegment,
           cached.docRevision == documentRevision,
           cached.muteRecording == muteRecording,
           abs(cached.outputGain - outputGain) <= 1e-5,
           cached.playing == playing,
           t >= cached.startSec,
           t < cached.endSec {
            let fadeTickNeeded = cached.inFadeWindow && abs(t - cached.lastResolveTimelineSec) >= (1.0 / 30.0)
            if !fadeTickNeeded {
                // Piecewise-constant interior of a clip/region: zero FFI, zero JSONDecoder, zero audio reschedule!
                latestAudioPlan = cached.plan
                return
            }
        }

        debugAudioMixFFIResolveCount += 1
        let resolved = try? coreDocument.liveMix(timelineSec: t, muteRecording: muteRecording)
        latestAudioPlan = resolved?.plan
        if let (plan, settled) = resolved {
            let seg = audioSegmentInterval(for: t)
            cachedAudioSegment = CachedAudioMixSegment(
                docRevision: documentRevision,
                muteRecording: muteRecording,
                outputGain: outputGain,
                playing: playing,
                startSec: seg.start,
                endSec: seg.end,
                inFadeWindow: seg.inFade || !settled || hasLevelCurves,
                lastResolveTimelineSec: t,
                plan: plan
            )
            if !isScrubbing {
                LiveAudioEngine.shared.applyMixerPlan(
                    plan,
                    masterGain: outputGain <= 0.001 ? 0.0 : 1.0,
                    playing: playing,
                    transportRate: playbackRate
                )
            }
        } else {
            cachedAudioSegment = nil
        }
    }

    // MARK: - Shared Timeline Commands (`openscreen-core::commands`)

    public func activeZoom(at sec: Double) -> AxcutZoomRegionModel? {
        let ms = sec * 1000.0
        return document.zoomRanges.first { ms >= $0.startMs && ms <= $0.endMs }
    }

    public func activeAnnotations(at sec: Double) -> [AxcutAnnotationRegionModel] {
        let ms = sec * 1000.0
        return document.annotations
            .filter { ms >= $0.startMs && ms <= $0.endMs }
            .sorted { $0.zIndex < $1.zIndex }
    }

    /// Returns `false` when there is nothing to copy, so that the key can do something else.
    public func copySelection() -> Bool {
        if coreDocument == nil { syncCoreDocumentFromModel() }
        guard let selection, let region = coreDocument?.copyRegion(id: selection.regionId) else { return false }
        copiedRegion = region
        return true
    }

    public func pasteRegion() -> Bool {
        guard let copiedRegion else { return false }
        paste(copiedRegion, at: timelineSec)
        return true
    }

    private func paste(_ region: [String: Any], at sec: Double) {
        let paste: [String: Any] = ["type": "pasteRegion", "region": region, "atSec": sec]
        if let id = applyCoreCommand(paste)?.createdId {
            selection = TimelineSelection(copiedKind: region["kind"] as? String, id: id)
        }
    }

    /// Asks the timeline to open the layout menu or the import panel of its own toolbar.
    let timelineToolRequest = PassthroughSubject<EditorTimelineHotkey, Never>()

    /// Duplicate the selected item. A clip lands right after itself, the rest half a second later.
    /// A second cut or speed change must start after the first one.
    public func duplicateSelection() -> Bool {
        guard let selection else { return false }
        if case let .clip(id) = selection {
            let edit: [String: Any] = ["type": "editNarration", "edit": ["op": "duplicate", "clipId": id]]
            guard applyCoreCommand(edit) != nil else { return false }
            let clips = document.timeline.clips
            if let index = clips.firstIndex(where: { $0.id == id }), index + 1 < clips.count {
                self.selection = .clip(id: clips[index + 1].id)
            }
            return true
        }
        if coreDocument == nil { syncCoreDocumentFromModel() }
        guard let region = coreDocument?.copyRegion(id: selection.regionId),
              let item = region["item"] as? [String: Any] else { return false }
        let from: Double? = switch selection {
        case .speed, .trim: item["endSec"] as? Double
        default: (item["startMs"] as? Double).map { $0 / 1000 }
        }
        guard let from else { return false }
        paste(region, at: from + 0.5)
        return true
    }

    public func addZoomRegion(at startSec: Double? = nil, durationSec: Double = 3.0, depth: UInt8 = 2) {
        let start = startSec ?? timelineSec
        let startMs = max(0.0, start * 1000.0)
        let endMs = startMs + max(250.0, durationSec * 1000.0)
        var payload: [String: Any] = [
            "type": "addZoomRegion",
            "startMs": startMs,
            "endMs": endMs,
            "depth": Int(min(6, max(1, depth))),
            "cx": 0.5,
            "cy": 0.5,
        ]
        let targetClipId = document.timeline.clips.first(where: {
            start >= $0.timelineStartSec && start <= $0.timelineEndSec
        })?.id ?? document.timeline.clips.first?.id
        if let clipId = targetClipId {
            payload["clipId"] = clipId
        }
        if let outcome = applyCoreCommand(payload), let createdId = outcome.createdId {
            selection = .zoom(id: createdId)
        }
    }

    public func addAnnotation(type: AnnotationTypeModel = .text, at startSec: Double? = nil, durationSec: Double = 4.0) {
        let start = startSec ?? timelineSec
        let startMs = max(0.0, start * 1000.0)
        let endMs = startMs + max(250.0, durationSec * 1000.0)
        let payload: [String: Any] = [
            "type": "addAnnotation",
            "kind": type.rawValue,
            "startMs": startMs,
            "endMs": endMs,
            "content": type == .text ? "Callout" : "",
            "x": 20.0,
            "y": 20.0,
            "width": 26.0,
            "height": 12.0,
        ]
        if let outcome = applyCoreCommand(payload), let createdId = outcome.createdId {
            selection = .annotation(id: createdId)
        }
    }

    public func addAudioTrack(kind: AudioTrackKindModel, label: String, path: String, durationSec: Double = 6.0) {
        let assetId = "aud_asset_\(UUID().uuidString.prefix(6))"
        let startMs = timelineSec * 1000.0
        mutate { doc in
            doc.assets.append(
                AxcutAssetModel(
                    id: assetId,
                    kind: .audio,
                    label: label,
                    originalPath: path,
                    proxyPath: nil,
                    waveformPath: nil,
                    durationSec: durationSec,
                    sizeBytes: nil,
                    video: nil,
                    audio: AxcutAssetAudioModel(codec: "aac", sampleRate: 48_000, channels: 2),
                    cameraTrack: nil
                )
            )
        }
        let payload: [String: Any] = [
            "type": "addAudioTrack",
            "assetId": assetId,
            "startMs": startMs,
            "endMs": startMs + max(250.0, durationSec * 1000.0),
            "kind": kind.rawValue,
            "gainDb": 0.0,
            "label": label,
        ]
        if let outcome = applyCoreCommand(payload), let createdId = outcome.createdId {
            selection = .audioTrack(id: createdId)
        }
    }

    public func toggleMuteRecordingRange(startSec: Double? = nil, endSec: Double? = nil) {
        let start = max(0.0, startSec ?? timelineSec)
        let end = max(start + 0.5, endSec ?? (start + 2.0))
        _ = applyCoreCommand([
            "type": "toggleMuteRecording",
            "startSec": start,
            "endSec": end,
            "reason": "Mute Recording",
        ])
    }

    @discardableResult
    public func importVideoAsset(url: URL) -> Bool {
        addVideo(["importVideo": url.path])
    }

    @discardableResult
    func appendVideoAsset(_ assetId: String) -> Bool {
        addVideo(["appendVideoAsset": assetId])
    }

    /// Probe a new file, or re-use the whole source from the library. One
    /// snapshot owns the asset, the new occurrence and any scoped old cuts.
    private func addVideo(_ request: [String: String]) -> Bool {
        struct AddedVideo: Decodable { let clipId: String }
        do {
            let scratch = try OpenScreenDocument(json: makeSnapshot())
            let reply = try NarrationCursor().step(document: scratch, request: request)
            let id = try JSONDecoder().decode(AddedVideo.self, from: Data(reply.utf8)).clipId
            let updated = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(try scratch.toJSON().utf8))
            mutate { $0 = updated }
            mediaError = nil
            selection = .clip(id: id)
            mode = .edit
            if let clip = updated.timeline.clips.first(where: { $0.id == id }) {
                seek(to: clip.timelineStartSec)
            }
            if request["importVideo"] != nil {
                autoTranscribeClipIfEnabled(clipId: id)
            }
            return true
        } catch {
            mediaError = error.localizedDescription
            return false
        }
    }

    public func updateWordText(wordId: String, newText: String) {
        var payload: [String: Any] = [
            "type": "updateTranscriptWord",
            "wordId": wordId,
            "text": newText,
        ]
        if let assetId = document.transcript?.assetId {
            payload["assetId"] = assetId
        }
        _ = applyCoreCommand(payload)
    }

    public func toggleTrimForWord(wordId: String) {
        guard let word = document.transcript?.words.first(where: { $0.id == wordId }),
              let assetId = document.transcript?.assetId else { return }
        if let existingIdx = document.timeline.trimRanges.firstIndex(where: {
            abs($0.startSec - word.startSec) < 0.05 && abs($0.endSec - word.endSec) < 0.05
        }) {
            mutate { doc in
                doc.timeline.trimRanges.remove(at: existingIdx)
            }
        } else {
            addTrimRange(startSec: word.startSec, endSec: word.endSec, reason: "Cut word: \(word.text)", assetId: assetId)
        }
    }

    /// Probes actual audio tracks in a captured video file via `AVURLAsset` so silent recordings
    /// never fabricate a fake `AxcutAssetAudioModel`.
    public static func probeAudioTrackMetadata(at url: URL) -> AxcutAssetAudioModel? {
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        let asset = AVURLAsset(url: url)
        let audioTracks = asset.tracks(withMediaType: .audio)
        guard let first = audioTracks.first else { return nil }
        var sampleRate: UInt32 = 48_000
        var channels: UInt32 = 2
        if let rawDesc = first.formatDescriptions.first {
            let fmt = rawDesc as! CMFormatDescription
            if let asbd = CMAudioFormatDescriptionGetStreamBasicDescription(fmt)?.pointee {
                if asbd.mSampleRate.isFinite && asbd.mSampleRate >= 8_000 {
                    sampleRate = UInt32(asbd.mSampleRate.rounded())
                }
                if asbd.mChannelsPerFrame > 0 {
                    channels = UInt32(asbd.mChannelsPerFrame)
                }
            }
        }
        return AxcutAssetAudioModel(codec: "aac", sampleRate: sampleRate, channels: channels)
    }

    /// Triggers local Whisper auto-transcription for `clipId` when `autoTranscribeImport` is enabled
    /// and the clip's underlying video asset has a real audio track on disk.
    public func autoTranscribeClipIfEnabled(
        clipId: String,
        overrideEnabled: Bool? = nil,
        languageOverride: String? = nil
    ) {
        let services = AppServicesStore.shared
        let enabled = overrideEnabled ?? services.settings.ttsAudioConfig.autoTranscribeImport
        guard enabled else { return }
        guard services.hasLocalSttModelsInstalled || services.sttDownloadApprovedForSession else {
            return
        }
        guard let clip = document.timeline.clips.first(where: { $0.id == clipId }),
              let asset = document.assets.first(where: { $0.id == clip.assetId }),
              asset.audio != nil,
              !asset.originalPath.isEmpty,
              FileManager.default.fileExists(atPath: asset.originalPath) else {
            return
        }
        let langRaw = (languageOverride ?? services.settings.ttsAudioConfig.sttLanguage)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let language = langRaw.isEmpty ? "auto" : langRaw
        narration.controller = self
        narration.transcribe(clipID: clipId, language: language)
    }

    /// Creates & persists a real `.openscreen` project from a finished `CapturedSessionResult`,
    /// optionally applying click-clustered auto-zooms via `os_app_plan_auto_zooms_json` and
    /// triggering Whisper auto-transcription when enabled in settings.
    public func loadCapturedSession(
        _ session: CapturedSessionResult,
        autoZoom: Bool = false,
        autoTranscribe: Bool? = nil
    ) {
        let title = "\(session.sourceTitle) \(DateFormatter.localizedString(from: Date(), dateStyle: .none, timeStyle: .short))"
        createProject(title: title)
        self.cursorSamples = session.cursorSamples
        self.cursorSidecarURL = session.cursorURL

        let assetId = "rec_\(UUID().uuidString.prefix(6))"
        let clipId = "clip_\(UUID().uuidString.prefix(6))"
        let probedAudio = Self.probeAudioTrackMetadata(at: session.videoURL)
        if !session.cursorSamples.isEmpty {
            cursorSamplesByAssetId[assetId] = session.cursorSamples
        }
        mutate { doc in
            doc.project.primaryAssetId = assetId
            doc.assets.append(
                AxcutAssetModel(
                    id: assetId,
                    kind: .video,
                    label: session.sourceTitle,
                    originalPath: session.videoURL.path,
                    proxyPath: nil,
                    waveformPath: nil,
                    durationSec: session.durationSec,
                    sizeBytes: nil,
                    video: AxcutAssetVideoModel(codec: "h264", width: session.width, height: session.height, fps: session.fps),
                    audio: probedAudio,
                    cameraTrack: session.webcamURL.map {
                        AxcutCameraTrackModel(
                            sourcePath: $0.path,
                            startMs: 0,
                            offsetMs: 0,
                            visible: true,
                            width: session.webcamWidth ?? 1280,
                            height: session.webcamHeight ?? 720
                        )
                    }
                )
            )
            var newClip = AxcutClipModel(
                id: clipId,
                assetId: assetId,
                sourceStartSec: 0,
                sourceEndSec: session.durationSec,
                timelineStartSec: 0,
                timelineEndSec: session.durationSec,
                wordRefs: [],
                origin: .system,
                reason: session.sourceTitle,
                cropRegion: nil,
                rotation: nil
            )
            if session.aecReferenceOnly {
                newClip.sound = .object([
                    "apart": .bool(true),
                    "voice": .object(["muted": .bool(false), "level": .double(0.5)]),
                    "others": .object(["muted": .bool(true), "level": .double(0.5)]),
                ])
            }
            doc.timeline.clips.append(newClip)
        }
        if session.echoCancellationPreEnabled {
            mutateComposition { $0.echoCancellation = true }
        }
        if autoZoom {
            _ = planAndApplyAutoZooms(forClipId: clipId, cursorURLOverride: session.cursorURL)
        }
        importRecordedSidecarsForTake(session, assetId: assetId)
        saveProject()
        mode = .edit
        seek(to: 0)
        autoTranscribeClipIfEnabled(clipId: clipId, overrideEnabled: autoTranscribe)
    }

    /// T-001 ("Add to current project"): appends a captured recording directly onto the active project's timeline.
    public func appendCapturedSession(
        _ session: CapturedSessionResult,
        autoZoom: Bool = false,
        autoTranscribe: Bool? = nil
    ) {
        let startSec = document.timeline.clips.map(\.timelineEndSec).max() ?? 0.0
        let assetId = "rec_\(UUID().uuidString.prefix(6))"
        let clipId = "clip_\(UUID().uuidString.prefix(6))"
        let probedAudio = Self.probeAudioTrackMetadata(at: session.videoURL)
        if !session.cursorSamples.isEmpty {
            cursorSamplesByAssetId[assetId] = session.cursorSamples
        }
        if cursorSamples.isEmpty {
            cursorSamples = session.cursorSamples
            cursorSidecarURL = session.cursorURL
        }
        mutate { doc in
            if doc.project.primaryAssetId == nil {
                doc.project.primaryAssetId = assetId
            }
            doc.assets.append(
                AxcutAssetModel(
                    id: assetId,
                    kind: .video,
                    label: session.sourceTitle,
                    originalPath: session.videoURL.path,
                    proxyPath: nil,
                    waveformPath: nil,
                    durationSec: session.durationSec,
                    sizeBytes: nil,
                    video: AxcutAssetVideoModel(codec: "h264", width: session.width, height: session.height, fps: session.fps),
                    audio: probedAudio,
                    cameraTrack: session.webcamURL.map {
                        AxcutCameraTrackModel(
                            sourcePath: $0.path,
                            startMs: 0,
                            offsetMs: 0,
                            visible: true,
                            width: session.webcamWidth ?? 1280,
                            height: session.webcamHeight ?? 720
                        )
                    }
                )
            )
            var newClip = AxcutClipModel(
                id: clipId,
                assetId: assetId,
                sourceStartSec: 0,
                sourceEndSec: session.durationSec,
                timelineStartSec: startSec,
                timelineEndSec: startSec + session.durationSec,
                wordRefs: [],
                origin: .user,
                reason: session.sourceTitle,
                cropRegion: nil,
                rotation: nil
            )
            if session.aecReferenceOnly {
                newClip.sound = .object([
                    "apart": .bool(true),
                    "voice": .object(["muted": .bool(false), "level": .double(0.5)]),
                    "others": .object(["muted": .bool(true), "level": .double(0.5)]),
                ])
            }
            doc.timeline.clips.append(newClip)
        }
        if autoZoom {
            _ = planAndApplyAutoZooms(forClipId: clipId, cursorURLOverride: session.cursorURL)
        }
        importRecordedSidecarsForTake(session, assetId: assetId)
        selection = .clip(id: clipId)
        saveProject()
        mode = .edit
        seek(to: startSec)
        autoTranscribeClipIfEnabled(clipId: clipId, overrideEnabled: autoTranscribe)
    }

    /// Imports `<video>.markers.json` sidecar entries onto `document.markers` (PR #1575) and enables
    /// non-destructive `showKeystrokes` when the take opted in to keystroke capture (PR #1633).
    private func importRecordedSidecarsForTake(_ session: CapturedSessionResult, assetId: String) {
        let sidecarMarkers = (try? OpenScreenAppServices.readMarkers(videoPath: session.videoURL.path)) ?? []
        let resolvedMarkers = sidecarMarkers.isEmpty ? session.markers : sidecarMarkers
        let hasKeys = session.keystrokesURL != nil
            || FileManager.default.fileExists(atPath: session.videoURL.path + ".keys.json")
        let enableKeystrokes = hasKeys && AppServicesStore.shared.settings.recordingPrefs.keystrokeOverlayEnabled

        guard !resolvedMarkers.isEmpty || enableKeystrokes else { return }

        var existingKeys = Set(
            (document.markers ?? []).map { "\($0.assetId):\(Int($0.tMs.rounded()))" }
        )
        var importedMarkers = document.markers ?? []
        for entry in resolvedMarkers where entry.tMs.isFinite && entry.tMs >= 0 {
            let rounded = entry.tMs.rounded()
            let dedupKey = "\(assetId):\(Int(rounded))"
            guard existingKeys.insert(dedupKey).inserted else { continue }
            let id = (entry.id?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
                ? entry.id!
                : "mkr_\(UUID().uuidString.prefix(8))"
            importedMarkers.append(
                AxcutTimelineMarkerModel(
                    id: id,
                    assetId: assetId,
                    tMs: rounded,
                    label: entry.label,
                    color: entry.color
                )
            )
        }
        importedMarkers.sort { $0.tMs < $1.tMs }

        document.markers = importedMarkers.isEmpty ? nil : importedMarkers
        if enableKeystrokes {
            var legacy = document.legacyEditor ?? [:]
            legacy["showKeystrokes"] = .bool(true)
            document.legacyEditor = legacy
        }
        syncCoreDocumentFromModel()
    }

    /// Filters out any planned zoom that overlaps an existing zoom region or an earlier accepted planned zoom.
    public static func filterNonOverlappingZooms(
        existing: [AxcutZoomRegionModel],
        planned: [PlannedZoomRegionDTO]
    ) -> [PlannedZoomRegionDTO] {
        var occupied = existing.map { (startMs: $0.startMs, endMs: $0.endMs) }
        var accepted: [PlannedZoomRegionDTO] = []
        accepted.reserveCapacity(planned.count)
        for z in planned {
            let overlaps = occupied.contains { $0.startMs < z.endMs && $0.endMs > z.startMs }
            if !overlaps {
                accepted.append(z)
                occupied.append((startMs: z.startMs, endMs: z.endMs))
            }
        }
        return accepted
    }

    /// Runs `os_app_plan_auto_zooms_json` against a clip's `.cursor.json` sidecar and adds the non-overlapping planned zoom regions.
    @discardableResult
    public func planAndApplyAutoZooms(forClipId targetClipId: String? = nil, cursorURLOverride: URL? = nil) -> Int {
        guard let clip = targetClipId.flatMap({ cid in document.timeline.clips.first(where: { $0.id == cid }) })
            ?? document.timeline.clips.first else { return 0 }
        let cursorJSON: String
        if let url = cursorURLOverride ?? cursorSidecarURL,
           let raw = try? String(contentsOf: url, encoding: .utf8) {
            cursorJSON = raw
        } else if !cursorSamples.isEmpty {
            let v2 = CursorSidecarV2File(
                version: 2,
                provider: "native",
                samples: cursorSamples.map {
                    CursorSidecarV2Sample(
                        timeMs: $0.timeSec * 1000.0,
                        cx: $0.nx,
                        cy: $0.ny,
                        visible: true,
                        interactionType: $0.clicked ? "click" : "move"
                    )
                }
            )
            guard let data = try? JSONEncoder().encode(v2), let str = String(data: data, encoding: .utf8) else {
                return 0
            }
            cursorJSON = str
        } else {
            return 0
        }

        let clipDurMs = max(500.0, (clip.timelineEndSec - clip.timelineStartSec) * 1000.0)
        guard let planned = try? OpenScreenAppServices.planAutoZooms(
            cursorJSON: cursorJSON,
            clipDurationMs: clipDurMs,
            clipId: clip.id,
            clipTimelineStartSec: clip.timelineStartSec,
            clipSourceStartSec: clip.sourceStartSec
        ), !planned.isEmpty else {
            return 0
        }

        let toAdd = Self.filterNonOverlappingZooms(existing: document.zoomRanges, planned: planned)
        guard !toAdd.isEmpty else {
            return 0
        }

        mutate { doc in
            for z in toAdd {
                doc.zoomRanges.append(
                    AxcutZoomRegionModel(
                        id: z.id,
                        startMs: z.startMs,
                        endMs: z.endMs,
                        clipId: z.clipId ?? clip.id,
                        depth: z.depth,
                        focus: ZoomFocusModel(cx: z.focus.cx, cy: z.focus.cy),
                        focusMode: z.focusMode ?? "manual",
                        customScale: z.customScale,
                        source: z.source ?? "auto",
                        hideCursor: z.hideCursor ?? false
                    )
                )
            }
        }
        return toAdd.count
    }

    // MARK: - Rust Transcript Operations (`os_app_transcript_*`)

    public func transcriptWordsFromCore(lane: String = "recording") -> [TranscriptWordItemDTO] {
        if coreDocument == nil {
            syncCoreDocumentFromModel()
        }
        return (try? coreDocument?.transcriptWords(lane: lane)) ?? []
    }

    public func setTranscriptWordCore(assetId: String, wordId: String, text: String) {
        if coreDocument == nil { syncCoreDocumentFromModel() }
        guard let coreDocument else { return }
        undoSources.append(.localSnapshot(document))
        redoSources.removeAll()
        do {
            try coreDocument.setTranscriptWord(assetId: assetId, wordId: wordId, text: text)
            dirty = true
            syncModelFromCoreDocument()
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func revertTranscriptWordCore(assetId: String, wordId: String) {
        if coreDocument == nil { syncCoreDocumentFromModel() }
        guard let coreDocument else { return }
        undoSources.append(.localSnapshot(document))
        redoSources.removeAll()
        do {
            try coreDocument.revertTranscriptWord(assetId: assetId, wordId: wordId)
            dirty = true
            syncModelFromCoreDocument()
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func toggleTranscriptTrimSpanCore(assetId: String, startSec: Double, endSec: Double, reason: String = "Transcript cut") {
        if coreDocument == nil { syncCoreDocumentFromModel() }
        guard let coreDocument else { return }
        undoSources.append(.localSnapshot(document))
        redoSources.removeAll()
        do {
            try coreDocument.toggleTranscriptTrimSpan(assetId: assetId, startSec: startSec, endSec: endSec, reason: reason)
            dirty = true
            syncModelFromCoreDocument()
        } catch {
            lastError = error.localizedDescription
        }
    }

    @discardableResult
    public func cutTranscriptFillersCore() -> Int {
        if coreDocument == nil { syncCoreDocumentFromModel() }
        guard let coreDocument else { return 0 }
        undoSources.append(.localSnapshot(document))
        redoSources.removeAll()
        do {
            let added = try coreDocument.cutTranscriptFillers()
            if added > 0 {
                dirty = true
                syncModelFromCoreDocument()
            }
            return added
        } catch {
            lastError = error.localizedDescription
            return 0
        }
    }

    @discardableResult
    public func cutTranscriptSilencesCore(minGapSec: Double = 0.8) -> Int {
        if coreDocument == nil { syncCoreDocumentFromModel() }
        guard let coreDocument else { return 0 }
        undoSources.append(.localSnapshot(document))
        redoSources.removeAll()
        do {
            let added = try coreDocument.cutTranscriptSilences(minGapSec: minGapSec)
            if added > 0 {
                dirty = true
                syncModelFromCoreDocument()
            }
            return added
        } catch {
            lastError = error.localizedDescription
            return 0
        }
    }

    // MARK: - Style Presets, Speed Regions & Clip Editing

    public func applyStylePreset(_ preset: StylePresetEntryDTO) {
        composition.apply(appearance: preset.appearance)
        activeStylePresetId = preset.id
        dirty = true
    }

    public func applyStudioPreset(_ spec: StudioPresetSpecDTO) {
        mutateComposition { comp in
            comp.wallpaperValue = spec.wallpaper
            switch spec.bgTab {
            case "Gradient": comp.backgroundKind = .gradient
            case "Color":
                comp.backgroundKind = .solid
                comp.backgroundColorHex = spec.wallpaper
            default: comp.backgroundKind = .image
            }
            comp.padding = Double(spec.paddingPct)
            comp.cornerRadius = Double(spec.roundnessPx)
            comp.shadowLevel = spec.shadow
            switch spec.shadow.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
            case "none": comp.shadowIntensity = 0.0
            case "light": comp.shadowIntensity = 0.3
            case "strong": comp.shadowIntensity = 0.9
            default: comp.shadowIntensity = 0.6
            }
            switch spec.frame.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
            case "window": comp.framePreset = comp.frameTheme.lowercased() == "light" ? .windowLight : .windowDark
            case "window-light": comp.framePreset = .windowLight
            case "window-dark": comp.framePreset = .windowDark
            case "browser", "monitor": comp.framePreset = .monitor
            case "laptop": comp.framePreset = .laptop
            case "phone": comp.framePreset = .phone
            default: comp.framePreset = .none
            }
            comp.aspectRatio = spec.ratio
        }
    }

    public func addSpeedRange(at startSec: Double? = nil, durationSec: Double = 2.0, speed: Double = 1.5) {
        guard let speed = AxcutRangeModel.checkedSpeed(speed) else { return }
        let s = max(0, startSec ?? timelineSec)
        let e = s + max(0.5, durationSec)
        mutate { doc in
            doc.timeline.speedRanges.append(AxcutRangeModel(
                startSec: s, endSec: e, reason: AxcutRangeModel.speedLabel(speed)
            ))
        }
        selection = .speed(index: max(0, document.timeline.speedRanges.count - 1))
    }

    func setSpeed(at index: Int, speed: Double) {
        guard document.timeline.speedRanges.indices.contains(index),
              let speed = AxcutRangeModel.checkedSpeed(speed),
              document.timeline.speedRanges[index].playbackSpeed != speed else { return }
        mutate { $0.timeline.speedRanges[index].reason = AxcutRangeModel.speedLabel(speed) }
    }

    public func updateClipEdit(
        clipId: String,
        sourceStartSec: Double,
        sourceEndSec: Double,
        cropRegion: AxcutClipCropRegionModel?,
        rotation: UInt16?
    ) {
        var edit: [String: Any] = [
            "type": "editClip",
            "clipId": clipId,
            "sourceStartSec": sourceStartSec,
            "sourceEndSec": sourceEndSec,
        ]
        if let c = cropRegion {
            edit["cropRegion"] = ["x": c.x, "y": c.y, "width": c.width, "height": c.height]
        }
        if rotation == 180 { edit["rotation"] = 180 }
        applyCoreCommand(edit)
    }

    public func cursorSample(at timelineSec: Double) -> (x: Double, y: Double, clickPulse: Float, visible: Bool, cursorType: String) {
        let orderedClips = sortedClips
        guard !orderedClips.isEmpty else {
            return (0.5, 0.5, 0.0, false, "arrow")
        }
        let activeClip = orderedClips.first(where: { timelineSec >= $0.timelineStartSec - 1e-4 && timelineSec < $0.timelineEndSec })
            ?? (timelineSec >= (orderedClips.last?.timelineStartSec ?? 0) ? orderedClips.last : orderedClips.first)

        let activeIndex: CursorTrackIndex?
        let sampleTimeSec: Double
        if let clip = activeClip {
            if let assetIndex = cursorIndexByAssetId[clip.assetId] {
                activeIndex = assetIndex
            } else if cursorIndexByAssetId.isEmpty,
                      let primary = primaryCursorIndex,
                      (clip.assetId == document.project.primaryAssetId || clip.id == orderedClips.first?.id) {
                activeIndex = primary
            } else {
                // This clip has no cursor sidecar — do not leak a frozen cursor from another clip.
                return (0.5, 0.5, 0.0, false, "arrow")
            }
            sampleTimeSec = clip.sourceStartSec + max(0, timelineSec - clip.timelineStartSec)
        } else {
            activeIndex = primaryCursorIndex
            sampleTimeSec = timelineSec
        }

        guard let activeIndex, !activeIndex.isEmpty else {
            return (0.5, 0.5, 0.0, false, "arrow")
        }
        return activeIndex.sample(at: sampleTimeSec, autoHide: composition.cursorAutoHide)
    }

    /// Match commands::split_target: the selected sound when the playhead is in it, or the clip there.
    public func splitTarget(at sec: Double, selected: TimelineSelection? = nil) -> String? {
        func inside(_ from: Double, _ to: Double) -> Bool { sec > from + 0.05 && sec < to - 0.05 }
        if case let .audioTrack(id) = selected ?? selection,
           document.audioTracks.contains(where: { $0.id == id && inside($0.startMs / 1000, $0.endMs / 1000) }) {
            return id
        }
        return document.timeline.clips.first { inside($0.timelineStartSec, $0.timelineEndSec) }?.id
    }

    /// Splits the selected sound or the clip at `timelineSec` using `openscreen-core::commands::SplitClip`.
    public func splitClip(atTimelineSec splitSec: Double? = nil, selected: TimelineSelection? = nil) {
        let t = splitSec ?? timelineSec
        guard let target = splitTarget(at: t, selected: selected) else { return }

        let payload: [String: Any] = [
            "type": "splitClip",
            "clipId": target,
            "atTimelineSec": t,
        ]
        if let outcome = applyCoreCommand(payload), let createdId = outcome.createdId {
            let sound = document.audioTracks.contains { $0.id == createdId }
            selection = sound ? .audioTrack(id: createdId) : .clip(id: createdId)
        }
    }

    public func addTrimRange(startSec: Double, endSec: Double, reason: String = "Trim", assetId: String? = nil) {
        let s = max(0, min(startSec, endSec))
        let e = max(s + 0.1, endSec)
        guard !document.timeline.clips.isEmpty else { return }
        var payload: [String: Any] = [
            "type": "trimClip",
            "startSec": s,
            "endSec": e,
            "reason": reason,
        ]
        if let assetId { payload["assetId"] = assetId }
        if let outcome = applyCoreCommand(payload), let createdId = outcome.createdId {
            selection = .trim(id: createdId)
        }
    }

    // MARK: - Canonical Pill & Layout Mutations (`openscreen-core::commands` SSOT)

    private var coreTimelinePillsSnapshot: TimelinePillsDTO? {
        try? coreDocument?.timelinePills()
    }

    public var coalescedZoomPills: [CoalescedZoomPill] {
        TimelinePillCoalescer.coalesceZooms(document.zoomRanges, corePills: coreTimelinePillsSnapshot?.zooms)
    }

    public var coalescedAnnotationPills: [CoalescedAnnotationPill] {
        TimelinePillCoalescer.coalesceAnnotations(document.annotations, corePills: coreTimelinePillsSnapshot?.annotations)
    }

    public var coalescedLayoutPills: [CoalescedLayoutPill] {
        TimelinePillCoalescer.coalesceLayouts(
            document.layoutRegions ?? [],
            corePills: coreTimelinePillsSnapshot?.layouts,
            defaultPipAnchor: Self.webcamAnchorKebab(from: composition.webcamAnchor)
        )
    }

    public func siblingZoomIds(for id: String) -> [String] {
        coalescedZoomPills.first(where: { $0.contains(id: id) })?.ids ?? [id]
    }

    public func siblingAnnotationIds(for id: String) -> [String] {
        coalescedAnnotationPills.first(where: { $0.contains(id: id) })?.ids ?? [id]
    }

    public func siblingLayoutIds(for id: String) -> [String] {
        coalescedLayoutPills.first(where: { $0.contains(id: id) })?.ids ?? [id]
    }

    /// Reorders a timeline clip through `openscreen-core::commands::ReorderClip`.
    public func reorderClip(clipId: String, toIndex: Int) {
        _ = applyCoreCommand([
            "type": "reorderClip",
            "clipId": clipId,
            "toIndex": max(0, toIndex),
        ])
    }

    public func moveZoomRegion(id: String, newStartMs: Double) {
        let span: (startMs: Double, endMs: Double)? = {
            if let pill = coalescedZoomPills.first(where: { $0.contains(id: id) }) {
                return (pill.startMs, pill.endMs)
            }
            if let item = document.zoomRanges.first(where: { $0.id == id }) {
                return (item.startMs, item.endMs)
            }
            return nil
        }()
        guard let span else { return }
        let dur = max(250.0, span.endMs - span.startMs)
        let clampedStart = max(0.0, newStartMs)
        resizeZoomRegion(id: id, newStartMs: clampedStart, newEndMs: clampedStart + dur)
    }

    public func resizeZoomRegion(id: String, newStartMs: Double, newEndMs: Double) {
        guard document.zoomRanges.contains(where: { $0.id == id }) else { return }
        let s = max(0.0, newStartMs)
        let e = max(s + 250.0, newEndMs)
        if let outcome = applyCoreCommand([
            "type": "moveOrResizeZoomRegion",
            "id": id,
            "startMs": s,
            "endMs": e,
        ]), let primaryId = outcome.createdId {
            if case .zoom = selection {
                selection = .zoom(id: primaryId)
            }
        }
    }

    public func moveAnnotationRegion(id: String, newStartMs: Double) {
        let span: (startMs: Double, endMs: Double)? = {
            if let pill = coalescedAnnotationPills.first(where: { $0.contains(id: id) }) {
                return (pill.startMs, pill.endMs)
            }
            if let item = document.annotations.first(where: { $0.id == id }) {
                return (item.startMs, item.endMs)
            }
            return nil
        }()
        guard let span else { return }
        let dur = max(250.0, span.endMs - span.startMs)
        let clampedStart = max(0.0, newStartMs)
        resizeAnnotationRegion(id: id, newStartMs: clampedStart, newEndMs: clampedStart + dur)
    }

    public func resizeAnnotationRegion(id: String, newStartMs: Double, newEndMs: Double) {
        guard document.annotations.contains(where: { $0.id == id }) else { return }
        let s = max(0.0, newStartMs)
        let e = max(s + 250.0, newEndMs)
        if let outcome = applyCoreCommand([
            "type": "moveOrResizeAnnotation",
            "id": id,
            "startMs": s,
            "endMs": e,
        ]), let primaryId = outcome.createdId {
            if case .annotation = selection {
                selection = .annotation(id: primaryId)
            }
        }
    }

    public func moveSpeedRegion(index: Int, newStartSec: Double) {
        guard document.timeline.speedRanges.indices.contains(index) else { return }
        let existing = document.timeline.speedRanges[index]
        let dur = max(0.25, existing.endSec - existing.startSec)
        let s = max(0.0, newStartSec)
        resizeSpeedRegion(index: index, newStartSec: s, newEndSec: s + dur)
    }

    public func resizeSpeedRegion(index: Int, newStartSec: Double, newEndSec: Double) {
        guard document.timeline.speedRanges.indices.contains(index) else { return }
        let s = max(0.0, newStartSec)
        let e = max(s + 0.25, newEndSec)
        if let outcome = applyCoreCommand([
            "type": "moveOrResizeSpeedRange",
            "index": index,
            "startSec": s,
            "endSec": e,
        ]),
           let created = outcome.createdId,
           created.hasPrefix("speed_"),
           let nextIdx = Int(created.dropFirst("speed_".count)),
           case .speed = selection {
            selection = .speed(index: nextIdx)
        }
    }

    public func moveTrimRange(id: String, newStartSec: Double) {
        guard let existing = document.timeline.trimRanges.first(where: { $0.id == id }) else { return }
        let dur = max(0.1, existing.endSec - existing.startSec)
        let s = max(0.0, newStartSec)
        resizeTrimRange(id: id, newStartSec: s, newEndSec: s + dur)
    }

    // MARK: - Auto-Focus All Zooms, Camera Layout Regions & Media Source Management

    public var allZoomsAutoFocused: Bool {
        !document.zoomRanges.isEmpty
            && document.zoomRanges.allSatisfy { ($0.focusMode ?? "manual").lowercased() == "auto" }
    }

    public func toggleAutoFocusAllZooms() {
        guard !document.zoomRanges.isEmpty else { return }
        let targetMode = allZoomsAutoFocused ? "manual" : "auto"
        mutate { doc in
            for idx in doc.zoomRanges.indices {
                doc.zoomRanges[idx].focusMode = targetMode
            }
        }
    }

    public static func webcamAnchorKebab(from swiftAnchor: String) -> String {
        switch swiftAnchor {
        case "TopLeft", "top-left": return "top-left"
        case "TopCenter", "Top", "top": return "top"
        case "TopRight", "top-right": return "top-right"
        case "MiddleLeft", "Left", "left": return "left"
        case "Center", "center": return "center"
        case "MiddleRight", "Right", "right": return "right"
        case "BottomLeft", "bottom-left": return "bottom-left"
        case "BottomCenter", "Bottom", "bottom": return "bottom"
        default: return "bottom-right"
        }
    }

    public static func webcamAnchorSwift(from kebab: String) -> String {
        switch kebab.lowercased() {
        case "top-left", "topleft": return "TopLeft"
        case "top", "top-center", "topcenter": return "TopCenter"
        case "top-right", "topright": return "TopRight"
        case "left", "middle-left", "middleleft": return "MiddleLeft"
        case "center", "middle-center", "middlecenter": return "Center"
        case "right", "middle-right", "middleright": return "MiddleRight"
        case "bottom-left", "bottomleft": return "BottomLeft"
        case "bottom", "bottom-center", "bottomcenter": return "BottomCenter"
        default: return "BottomRight"
        }
    }

    public func activeLayoutState(at sec: Double) -> (preset: LayoutPresetModel, pipAnchorKebab: String?) {
        let defaultAnchor = Self.webcamAnchorKebab(from: composition.webcamAnchor)
        let pills = coalescedLayoutPills
        guard !pills.isEmpty else {
            return (
                composition.layoutPreset,
                composition.layoutPreset == .pictureInPicture ? defaultAnchor : nil
            )
        }
        let ms = sec * 1000.0
        let matched = pills.first(where: { ms >= $0.startMs && ms < $0.endMs })
            ?? pills.last(where: { abs(ms - $0.endMs) <= 50.0 })
        if let region = matched {
            let anc: String? = region.preset == .pictureInPicture
                ? (region.representative.pipAnchor ?? defaultAnchor)
                : nil
            return (region.preset, anc)
        }
        return (
            composition.layoutPreset,
            composition.layoutPreset == .pictureInPicture ? defaultAnchor : nil
        )
    }

    public func activeLayoutPreset(at sec: Double) -> LayoutPresetModel {
        activeLayoutState(at: sec).preset
    }

    public func selectDefaultLayoutTile(_ tile: LayoutTileChoice) {
        mutateComposition { comp in
            comp.layoutPreset = tile.preset
            if let swiftAnchor = tile.pipAnchorSwift {
                comp.webcamAnchor = swiftAnchor
            }
        }
    }

    @discardableResult
    public func addOrUpdateLayoutRegion(
        preset: LayoutPresetModel,
        pipAnchor: String? = nil,
        at startSec: Double? = nil,
        durationSec: Double = 4.0
    ) -> String {
        _ = durationSec
        let tSec = max(0.0, startSec ?? timelineSec)
        var cmd: [String: Any] = [
            "type": "addLayoutChange",
            "timeSec": tSec,
            "preset": preset.rawValue,
        ]
        if preset == .pictureInPicture, let pipAnchor, !pipAnchor.isEmpty {
            cmd["pipAnchor"] = Self.webcamAnchorKebab(from: pipAnchor)
        }
        if let outcome = applyCoreCommand(cmd) {
            let resolvedId = outcome.createdId
                ?? coalescedLayoutPills.first(where: {
                    let ms = tSec * 1000.0
                    return ms >= $0.startMs && ms < $0.endMs
                })?.id
                ?? coalescedLayoutPills.last?.id
                ?? ""
            if !resolvedId.isEmpty {
                selection = .layoutRegion(id: resolvedId)
            }
            return resolvedId
        }
        return ""
    }

    /// Changes the preset (and optional PiP corner) of an existing layout segment
    /// through `openscreen-core::commands::SetLayoutPreset`.
    public func setLayoutRegionPreset(
        id: String,
        preset: LayoutPresetModel,
        pipAnchor: String? = nil
    ) {
        let canonicalId = coalescedLayoutPills.first(where: { $0.contains(id: id) })?.id ?? id
        var cmd: [String: Any] = [
            "type": "setLayoutPreset",
            "id": canonicalId,
            "preset": preset.rawValue,
        ]
        if preset == .pictureInPicture, let pipAnchor, !pipAnchor.isEmpty {
            cmd["pipAnchor"] = Self.webcamAnchorKebab(from: pipAnchor)
        }
        guard let outcome = applyCoreCommand(cmd) else { return }
        if let selectedId = outcome.createdId,
           (document.layoutRegions ?? []).contains(where: { $0.id == selectedId }) {
            if case .layoutRegion = selection {
                selection = .layoutRegion(id: selectedId)
            }
        } else if (document.layoutRegions ?? []).isEmpty, case .layoutRegion = selection {
            selection = nil
        }
    }

    public func liveSpan(
        for target: TimelineSelection,
        fallbackStartSec: Double,
        fallbackEndSec: Double
    ) -> (startSec: Double, endSec: Double) {
        if let live = livePillPreview, live.selection == target {
            return (live.startSec, live.endSec)
        }
        return (fallbackStartSec, fallbackEndSec)
    }

    public func layoutBoundaryContext(for id: String) -> LayoutBoundaryContext? {
        let sorted = coalescedLayoutPills
        guard let idx = sorted.firstIndex(where: { $0.contains(id: id) }) else { return nil }
        let curr = sorted[idx]
        let seamEpsilonMs = 50.0
        let minDurMs = 250.0
        let totalMs = max(0.0, totalDurationSec * 1000.0)

        let prev: CoalescedLayoutPill? = idx > 0 ? sorted[idx - 1] : nil
        let next: CoalescedLayoutPill? = idx + 1 < sorted.count ? sorted[idx + 1] : nil

        let hasAdjacentPrev = prev.map { abs($0.endMs - curr.startMs) <= seamEpsilonMs } ?? false
        let hasAdjacentNext = next.map { abs(curr.endMs - $0.startMs) <= seamEpsilonMs } ?? false

        let isOuterLeadingPinned = idx == 0 && sorted.count > 1 && hasAdjacentNext && curr.startMs <= seamEpsilonMs
        let isOuterTrailingPinned = idx == sorted.count - 1
            && sorted.count > 1
            && hasAdjacentPrev
            && totalMs > 0
            && abs(curr.endMs - totalMs) <= seamEpsilonMs

        let minLeadingMs: Double
        if isOuterLeadingPinned {
            minLeadingMs = curr.startMs
        } else if hasAdjacentPrev, let prev {
            minLeadingMs = prev.startMs + minDurMs
        } else if let prev {
            minLeadingMs = max(0.0, prev.endMs)
        } else {
            minLeadingMs = 0.0
        }
        let maxLeadingMs = isOuterLeadingPinned ? curr.startMs : max(minLeadingMs, curr.endMs - minDurMs)

        let minTrailingMs = curr.startMs + minDurMs
        let maxTrailingMs: Double
        if isOuterTrailingPinned {
            maxTrailingMs = curr.endMs
        } else if hasAdjacentNext, let next {
            maxTrailingMs = max(minTrailingMs, next.endMs - minDurMs)
        } else if let next {
            maxTrailingMs = max(minTrailingMs, next.startMs)
        } else if totalMs > 0 {
            maxTrailingMs = max(minTrailingMs, max(totalMs, curr.endMs))
        } else {
            maxTrailingMs = max(minTrailingMs, curr.endMs + 60_000.0)
        }

        return LayoutBoundaryContext(
            hasAdjacentPrev: hasAdjacentPrev,
            hasAdjacentNext: hasAdjacentNext,
            prevId: hasAdjacentPrev ? prev?.id : nil,
            nextId: hasAdjacentNext ? next?.id : nil,
            isOuterLeadingPinned: isOuterLeadingPinned,
            isOuterTrailingPinned: isOuterTrailingPinned,
            minLeadingMs: minLeadingMs,
            maxLeadingMs: maxLeadingMs,
            minTrailingMs: minTrailingMs,
            maxTrailingMs: maxTrailingMs
        )
    }

    /// Slides a layout region edge through `openscreen-core::commands::MoveLayoutBoundary` so BOTH
    /// adjacent segments slide with 0ms gap and full clip/source anchoring while outer edges stay pinned.
    public func moveLayoutBoundary(regionId id: String, leadingEdge: Bool, newTimeMs: Double) {
        guard let ctx = layoutBoundaryContext(for: id) else { return }
        if leadingEdge {
            if ctx.isOuterLeadingPinned { return }
            guard ctx.hasAdjacentPrev else { return }
            let boundary = min(ctx.maxLeadingMs, max(ctx.minLeadingMs, newTimeMs))
            let canonicalId = coalescedLayoutPills.first(where: { $0.contains(id: id) })?.id ?? id
            _ = applyCoreCommand([
                "type": "moveLayoutBoundary",
                "id": canonicalId,
                "timeSec": boundary / 1000.0,
            ])
        } else {
            if ctx.isOuterTrailingPinned { return }
            guard let nextId = ctx.nextId else { return }
            let boundary = min(ctx.maxTrailingMs, max(ctx.minTrailingMs, newTimeMs))
            // `openscreen_core::layout_regions::move_layout_boundary` always moves the START
            // boundary of the named segment (`index > 0`), so dragging `id`'s trailing edge
            // moves `nextId`'s start boundary cleanly with 0 gap.
            _ = applyCoreCommand([
                "type": "moveLayoutBoundary",
                "id": nextId,
                "timeSec": boundary / 1000.0,
            ])
        }
    }

    public func moveLayoutRegion(id: String, newStartMs: Double) {
        // Contiguous layout partitions cover the timeline without gaps; body drags do not detach them.
        _ = (id, newStartMs)
    }

    public func resizeLayoutRegion(id: String, newStartMs: Double, newEndMs: Double) {
        guard let existing = coalescedLayoutPills.first(where: { $0.contains(id: id) }) else { return }
        let startChanged = abs(newStartMs - existing.startMs) > 0.5
        let endChanged = abs(newEndMs - existing.endMs) > 0.5
        if startChanged {
            moveLayoutBoundary(regionId: existing.id, leadingEdge: true, newTimeMs: newStartMs)
        }
        if endChanged {
            moveLayoutBoundary(regionId: existing.id, leadingEdge: false, newTimeMs: newEndMs)
        }
    }

    /// Removes a layout change (`idx > 0`) through `openscreen-core::commands::RemoveLayoutChange`.
    /// Segment 0 represents the clip's opening/default layout and cannot be deleted directly.
    public func deleteLayoutRegion(id: String) {
        let pills = coalescedLayoutPills
        guard let idx = pills.firstIndex(where: { $0.contains(id: id) }), idx > 0 else { return }
        let pill = pills[idx]
        _ = applyCoreCommand([
            "type": "removeLayoutChange",
            "id": pill.id,
        ])
        if case let .layoutRegion(selId) = selection, pill.contains(id: selId) {
            selection = nil
        }
    }

    public func resetAudioTrack(id: String) {
        guard let idx = document.audioTracks.firstIndex(where: { $0.id == id }) else { return }
        mutate { doc in
            doc.audioTracks[idx].gainDb = 0.0
            doc.audioTracks[idx].fadeInMs = 0
            doc.audioTracks[idx].fadeOutMs = 0
            doc.audioTracks[idx].muted = false
            doc.audioTracks[idx].loopEnabled = false
        }
    }

    public func deleteAudioTrack(id: String) {
        guard document.audioTracks.contains(where: { $0.id == id }) else { return }
        mutate { doc in
            doc.audioTracks.removeAll { $0.id == id }
        }
        if selection == .audioTrack(id: id) {
            selection = nil
        }
    }

    public func audioSourceDurationMs(for track: AxcutAudioTrackModel) -> Double {
        if track.durationSec.isFinite && track.durationSec > 0.05 {
            return track.durationSec * 1000.0
        }
        if let assetDur = document.assets.first(where: { $0.id == track.assetId })?.durationSec,
           assetDur.isFinite, assetDur > 0.05 {
            return assetDur * 1000.0
        }
        return 0.0
    }

    public func moveAudioTrack(id: String, newStartMs: Double) {
        guard let idx = document.audioTracks.firstIndex(where: { $0.id == id }) else { return }
        let existing = document.audioTracks[idx]
        let dur = max(250.0, existing.endMs - existing.startMs)
        let totalMs = totalDurationSec * 1000.0
        let clampedStart: Double
        if totalMs > 0 {
            clampedStart = max(0.0, min(max(0.0, totalMs - dur), newStartMs))
        } else {
            clampedStart = max(0.0, newStartMs)
        }
        mutate { doc in
            guard doc.audioTracks.indices.contains(idx) else { return }
            doc.audioTracks[idx].startMs = clampedStart
            doc.audioTracks[idx].endMs = clampedStart + dur
        }
        refreshAudioMix()
    }

    /// Trims an audio track pill from either its leading edge (updating `startMs` + `offsetMs`
    /// while anchoring `endMs`) or trailing edge (updating `endMs` while anchoring `startMs` and
    /// clamping to the source media's remaining duration when `loopEnabled == false`).
    public func trimAudioTrack(
        id: String,
        newStartMs: Double,
        newEndMs: Double,
        leadingEdge: Bool
    ) {
        guard let idx = document.audioTracks.firstIndex(where: { $0.id == id }) else { return }
        let existing = document.audioTracks[idx]
        let minDurMs = 250.0
        let origStart = existing.startMs
        let origEnd = max(origStart + minDurMs, existing.endMs)
        let origOffset = Double(existing.offsetMs)
        let assetDurMs = audioSourceDurationMs(for: existing)
        let totalMs = totalDurationSec * 1000.0

        if leadingEdge {
            let minStart = existing.loopEnabled ? 0.0 : max(0.0, origStart - origOffset)
            let maxStart = max(minStart, origEnd - minDurMs)
            let clampedStart = min(maxStart, max(minStart, newStartMs))
            let deltaMs = clampedStart - origStart
            let updatedOffsetMs: UInt64
            if existing.loopEnabled && assetDurMs > 1.0 {
                let wrapped = ((origOffset + deltaMs).truncatingRemainder(dividingBy: assetDurMs) + assetDurMs)
                    .truncatingRemainder(dividingBy: assetDurMs)
                updatedOffsetMs = UInt64(max(0.0, wrapped.rounded()))
            } else {
                updatedOffsetMs = UInt64(max(0.0, (origOffset + deltaMs).rounded()))
            }
            mutate { doc in
                guard doc.audioTracks.indices.contains(idx) else { return }
                doc.audioTracks[idx].startMs = clampedStart
                doc.audioTracks[idx].endMs = origEnd
                doc.audioTracks[idx].offsetMs = updatedOffsetMs
                let srcStartSec = Double(updatedOffsetMs) / 1000.0
                doc.audioTracks[idx].sourceStartSec = srcStartSec
                if existing.loopEnabled {
                    doc.audioTracks[idx].sourceEndSec = nil
                } else {
                    let spanSec = max(0.0, (origEnd - clampedStart) / 1000.0)
                    let maxEnd = assetDurMs > 0 ? (assetDurMs / 1000.0) : (srcStartSec + spanSec)
                    doc.audioTracks[idx].sourceEndSec = min(maxEnd, srcStartSec + spanSec)
                }
            }
        } else {
            let minEnd = origStart + minDurMs
            var maxEnd = totalMs > 0 ? max(minEnd, max(totalMs, origEnd)) : max(minEnd, newEndMs)
            if !existing.loopEnabled && assetDurMs > 0 {
                let sourceLimit = origStart + max(minDurMs, assetDurMs - origOffset)
                maxEnd = min(maxEnd, sourceLimit)
            }
            let clampedEnd = min(maxEnd, max(minEnd, newEndMs))
            mutate { doc in
                guard doc.audioTracks.indices.contains(idx) else { return }
                doc.audioTracks[idx].startMs = origStart
                doc.audioTracks[idx].endMs = clampedEnd
                let srcStartSec = Double(doc.audioTracks[idx].offsetMs) / 1000.0
                if existing.loopEnabled {
                    doc.audioTracks[idx].sourceEndSec = nil
                } else {
                    let spanSec = max(0.0, (clampedEnd - origStart) / 1000.0)
                    let maxEndSec = assetDurMs > 0 ? (assetDurMs / 1000.0) : (srcStartSec + spanSec)
                    doc.audioTracks[idx].sourceStartSec = srcStartSec
                    doc.audioTracks[idx].sourceEndSec = min(maxEndSec, srcStartSec + spanSec)
                }
            }
        }
        refreshAudioMix()
    }

    public var nativeFormatOptions: [NativeFormatOption] {
        OutputFormatHelper.collectNativeFormats(clips: document.timeline.clips, assets: document.assets)
    }

    public var isAutoFormatAvailable: Bool {
        OutputFormatHelper.isAutoFormatAvailable(clips: document.timeline.clips, assets: document.assets)
    }

    public var autoFormatDimensionsLabel: String? {
        guard let dims = OutputFormatHelper.autoResolvedDimensions(
            clips: document.timeline.clips,
            assets: document.assets
        ) else {
            return nil
        }
        return "\(dims.width)×\(dims.height)"
    }

    public var formatFillAvailability: FormatFillAvailability {
        OutputFormatHelper.formatFillAvailability(
            aspectRatio: composition.aspectRatio,
            clips: document.timeline.clips,
            assets: document.assets,
            framePreset: composition.framePreset,
            layoutPreset: activeLayoutPreset(at: timelineSec)
        )
    }

    public var formatFillAvailable: Bool {
        formatFillAvailability == .available
    }

    /// Selects an output aspect ratio (`"auto"`, fixed preset `"16:9"`, or concrete native `"W:H"`).
    /// When switching from `Auto`/Original to a mismatched fixed format while `formatFollowCursor`
    /// has not been explicitly chosen, auto-defaults `formatFollowCursor = true` (matching v2.5 & Windows).
    public func selectAspectRatio(_ ratio: String) {
        let trimmed = ratio.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        let wasAuto = composition.isOriginalAspectRatio
        let nextAvailability = OutputFormatHelper.formatFillAvailability(
            aspectRatio: trimmed,
            clips: document.timeline.clips,
            assets: document.assets,
            framePreset: composition.framePreset,
            layoutPreset: activeLayoutPreset(at: timelineSec)
        )
        mutateComposition { comp in
            comp.aspectRatio = trimmed
            if wasAuto && !comp.isOriginalAspectRatio && nextAvailability == .available && !comp.formatFollowCursorExplicit {
                comp.formatFollowCursor = true
            }
        }
    }

    public func refreshProjects() {
        guard let store else { return }
        projects = (try? store.listProjects()) ?? projects
    }

    /// Recordings of the folder with their sidecars, matched against the saved projects and the open one.
    public func managedRecordings(services: AppServicesStore) throws -> ManagedRecordingsDTO {
        syncCoreDocumentFromModel()
        return try OpenScreenAppServices.managedRecordings(
            in: services.recordingsDirectory, projectsDir: services.projectsDir, openDocument: coreDocument
        )
    }

    /// The recordings only `project` uses, and how many it shares with other projects.
    public func savedProject(_ project: ProjectSummaryDTO, services: AppServicesStore) -> SavedProjectDTO? {
        syncCoreDocumentFromModel()
        let path = URL(fileURLWithPath: project.filePath).standardizedFileURL.path
        return try? OpenScreenAppServices.savedProjects(
            recordingsDir: services.recordingsDirectory, projectsDir: services.projectsDir,
            openProject: currentProjectURL, openDocument: coreDocument
        ).first { URL(fileURLWithPath: $0.path).standardizedFileURL.path == path }
    }

    /// Replaced in tests, so they neither fill the user's Trash nor depend on it.
    var moveToTrash: (URL) throws -> Void = { try FileManager.default.trashItem(at: $0, resultingItemURL: nil) }

    /// Moves files to the Trash in order and stops at the first one that cannot go.
    public func trash(_ paths: [String]) throws {
        for path in paths {
            try moveToTrash(URL(fileURLWithPath: path))
        }
    }

    /// Moves a project to the Trash with the `recordings` the user chose to delete with it.
    /// The project goes last, so a recording that cannot move leaves it usable.
    public func deleteProject(id: String, recordings: [String] = [], configDir: URL? = nil) throws {
        guard let summary = projects.first(where: { $0.id == id }), document.project.id != id else { return }
        defer { refreshProjects() }
        try trash(recordings + [summary.filePath])
        if let configDir {
            try? OpenScreenAppServices.deleteProjectChat(configDir: configDir, projectId: id)
        }
    }

    public func transcript(forAssetId assetId: String) -> AxcutTranscriptModel? {
        if let found = document.transcripts.first(where: { $0.assetId == assetId }) {
            return found
        }
        if let primary = document.transcript, primary.assetId == assetId {
            return primary
        }
        return nil
    }

    public func updateProjectVocabulary(_ raw: String) {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let normalized: String? = trimmed.isEmpty ? nil : trimmed
        guard document.project.vocabulary != normalized else { return }
        mutate { doc in
            doc.project.vocabulary = normalized
        }
    }

    public func deleteAssetFromProject(assetId: String) {
        guard document.assets.contains(where: { $0.id == assetId }) else { return }
        let removedClipIds = Set(document.timeline.clips.filter { $0.assetId == assetId }.map(\.id))
        mutate { doc in
            doc.assets.removeAll { $0.id == assetId }
            doc.timeline.clips.removeAll { $0.assetId == assetId }
            doc.timeline.trimRanges.removeAll { $0.assetId == assetId }
            doc.transcripts.removeAll { $0.assetId == assetId }
            if doc.transcript?.assetId == assetId {
                doc.transcript = doc.transcripts.first
            }
            if !removedClipIds.isEmpty {
                doc.zoomRanges.removeAll { z in z.clipId.map { removedClipIds.contains($0) } ?? false }
                doc.annotations.removeAll { a in a.clipId.map { removedClipIds.contains($0) } ?? false }
                doc.layoutRegions?.removeAll { l in l.clipId.map { removedClipIds.contains($0) } ?? false }
            }
            if doc.project.primaryAssetId == assetId {
                doc.project.primaryAssetId = doc.assets.first(where: { $0.kind == .video })?.id ?? doc.assets.first?.id
            }
            // Re-pack remaining clips contiguously on timeline
            var cursor = 0.0
            for idx in doc.timeline.clips.indices {
                let dur = max(0.0, doc.timeline.clips[idx].timelineEndSec - doc.timeline.clips[idx].timelineStartSec)
                doc.timeline.clips[idx].timelineStartSec = cursor
                doc.timeline.clips[idx].timelineEndSec = cursor + dur
                cursor += dur
            }
        }
        cursorSamplesByAssetId.removeValue(forKey: assetId)
        if document.timeline.clips.isEmpty {
            cursorSamples = []
            cursorSidecarURL = nil
        }
        if case let .clip(cid) = selection, removedClipIds.contains(cid) {
            selection = nil
        }
    }

    // MARK: - Canonical Caption Settings, Translations & SRT/VTT Export

    public var captionSettings: CaptionSettingsModel {
        let raw = document.legacyEditor?["captions"] ?? document.legacyEditor?["captionSettings"]
        if let decoded = raw?.decode(CaptionSettingsModel.self) {
            return decoded.clamped()
        }
        return CaptionSettingsModel()
    }

    public func updateCaptionSettings(_ transform: (inout CaptionSettingsModel) -> Void) {
        var next = captionSettings
        transform(&next)
        next = next.clamped()
        guard let encoded = AnyCodableValue.fromEncodable(next) else { return }
        mutate { doc in
            var legacy = doc.legacyEditor ?? [:]
            legacy["captions"] = encoded
            doc.legacyEditor = legacy
            doc.timeline.captionRanges.removeAll()
        }
    }

    public func captionTranslations() -> [String: CaptionTranslationModel] {
        guard let raw = document.legacyEditor?["captionTranslations"],
              let decoded = raw.decode([String: CaptionTranslationModel].self) else {
            return [:]
        }
        return decoded
    }

    public func saveCaptionTranslation(
        language: String,
        label: String,
        byAsset: [String: [String: String]],
        model: String? = nil
    ) {
        let normLang = language.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normLang.isEmpty else { return }
        var map = captionTranslations()
        var entry = map[normLang] ?? CaptionTranslationModel(language: normLang, label: label)
        entry.label = label
        entry.updatedAt = ISO8601DateFormatter().string(from: Date())
        entry.model = model
        for (assetId, segs) in byAsset {
            var assetMap = entry.byAsset[assetId] ?? [:]
            for (segId, text) in segs {
                assetMap[segId] = text
            }
            entry.byAsset[assetId] = assetMap
        }
        map[normLang] = entry
        var nextSettings = captionSettings
        nextSettings.language = normLang
        nextSettings.enabled = true
        nextSettings = nextSettings.clamped()
        guard let encodedMap = AnyCodableValue.fromEncodable(map),
              let encodedSettings = AnyCodableValue.fromEncodable(nextSettings) else { return }
        mutate { doc in
            var legacy = doc.legacyEditor ?? [:]
            legacy["captionTranslations"] = encodedMap
            legacy["captions"] = encodedSettings
            doc.legacyEditor = legacy
            doc.timeline.captionRanges.removeAll()
        }
    }

    public func revertCaptionTranslation() {
        updateCaptionSettings { $0.language = nil }
    }

    /// Produces programme-timed caption cues (respecting trims, speed regions, edited text,
    /// and active caption translation) for SRT / WebVTT export even if burn-in captions are toggled off.
    public func captionExportCues() -> [CaptionExportCue] {
        if let coreDocument {
            do {
                var enabledDoc = document
                var settings = captionSettings
                settings.enabled = true
                if let encoded = AnyCodableValue.fromEncodable(settings) {
                    var legacy = enabledDoc.legacyEditor ?? [:]
                    legacy["captions"] = encoded
                    enabledDoc.legacyEditor = legacy
                }
                let data = try JSONEncoder().encode(enabledDoc)
                let scratch = try OpenScreenDocument(json: String(decoding: data, as: UTF8.self))
                let rawJSON = try NarrationCursor().step(document: scratch, request: ["preview": true])
                let plan = try JSONDecoder().decode(TimelinePreview.self, from: Data(rawJSON.utf8))
                if !plan.cues.isEmpty {
                    return plan.cues.compactMap { cue in
                        let clean = cue.text.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !clean.isEmpty else { return nil }
                        let start = coreDocument.programmeTime(raw: cue.startSec)
                        let end = max(start + 0.05, coreDocument.programmeTime(raw: cue.endSec))
                        return CaptionExportCue(startSec: start, endSec: end, text: clean)
                    }
                }
            } catch {
                // Fall back to direct document cue builder below.
            }
        }

        // Pure Swift fallback (also deterministic in unit tests without native bridge edits).
        let settings = captionSettings
        let translations = captionTranslations()
        let activeTrans = settings.language.flatMap { translations[$0] }
        let orderedClips = document.timeline.clips.sorted { $0.timelineStartSec < $1.timelineStartSec }
        let kept = keptRawSpans
        var result: [CaptionExportCue] = []

        func rawToProgramme(_ raw: Double) -> Double {
            guard !kept.isEmpty else { return max(0, raw) }
            var acc = 0.0
            for span in kept {
                if raw <= span.start { return acc }
                if raw < span.end {
                    return acc + (raw - span.start)
                }
                acc += (span.end - span.start)
            }
            return acc
        }

        for clip in orderedClips {
            guard let tr = transcript(forAssetId: clip.assetId) else { continue }
            let clipSrcStart = clip.sourceStartSec
            let clipSrcEnd = clip.sourceEndSec ?? (clipSrcStart + max(0, clip.timelineEndSec - clip.timelineStartSec))
            let assetTrans = activeTrans?.byAsset[clip.assetId]
            for seg in tr.segments where seg.kind == .speech {
                guard seg.endSec > clipSrcStart && seg.startSec < clipSrcEnd else { continue }
                let text = (assetTrans?[seg.id] ?? seg.text).trimmingCharacters(in: .whitespacesAndNewlines)
                guard !text.isEmpty else { continue }
                let rawStart = clip.timelineStartSec + max(0, seg.startSec - clipSrcStart)
                let rawEnd = clip.timelineStartSec + max(0, min(clipSrcEnd, seg.endSec) - clipSrcStart)
                let progStart = rawToProgramme(rawStart)
                let progEnd = max(progStart + 0.05, rawToProgramme(rawEnd))
                result.append(CaptionExportCue(startSec: progStart, endSec: progEnd, text: text))
            }
        }
        return result
    }

    private var previewCache: TimelinePreview?

    /// The core resolves the same camera segments, holds, trims, and subtitle
    /// words as export. Decoding the projection only happens after an edit.
    var previewPlan: TimelinePreview? {
        if let previewCache { return previewCache }
        guard let coreDocument else { return nil }
        do {
            let json = try NarrationCursor().step(document: coreDocument, request: ["preview": true])
            let plan = try JSONDecoder().decode(TimelinePreview.self, from: Data(json.utf8))
            previewCache = plan
            return plan
        } catch { return nil }
    }

    var previewClip: TimelinePreview.Clip? {
        previewPlan?.at(timelineSec)
    }

    func configureCaptions(enabled: Bool, style: String? = nil) {
        do {
            let scratch = try OpenScreenDocument(json: makeSnapshot())
            var edit: [String: Any] = ["enabled": enabled]
            if let style { edit["style"] = style }
            _ = try NarrationCursor().step(document: scratch, request: ["captions": edit])
            let updated = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(try scratch.toJSON().utf8))
            mutate { $0 = updated }
        } catch { lastError = error.localizedDescription }
    }

    func programmeTime(_ raw: Double) -> Double {
        if let cached = cachedProgrammeDuration,
           cached.revision == documentRevision,
           abs(cached.rawDuration - raw) < 1e-9 {
            return cached.value
        }
        let val = coreDocument?.programmeTime(raw: raw) ?? raw
        if abs(raw - totalDurationSec) < 1e-6 {
            cachedProgrammeDuration = (documentRevision, raw, val)
        }
        return val
    }

    /// Keep timeline coordinates out of the media model. The same Rust operation
    /// maps both sides of each visible cut to its source clip or clips.
    func projectedTrims() -> [TrimPill] {
        guard !document.timeline.trimRanges.isEmpty, let coreDocument else { return [] }
        do {
            let data = try NarrationCursor().step(document: coreDocument, request: ["ruler": [:]])
            return try JSONDecoder().decode([TrimPill].self, from: Data(data.utf8))
        } catch {
            lastError = error.localizedDescription
            return []
        }
    }

    func changeTrim(_ index: Int, start: Double? = nil, end: Double? = nil) {
        do {
            let scratch = try OpenScreenDocument(json: makeSnapshot())
            var edit: [String: Any] = ["index": index]
            if let start, let end {
                edit["startSec"] = start
                edit["endSec"] = end
            } else {
                edit["remove"] = true
            }
            _ = try NarrationCursor().step(document: scratch, request: ["ruler": edit])
            let next = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(try scratch.toJSON().utf8))
            mutate { $0 = next }
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func resizeTrimRange(id: String, newStartSec: Double, newEndSec: Double) {
        guard document.timeline.trimRanges.contains(where: { $0.id == id }) else { return }
        let s = max(0.0, newStartSec)
        let e = max(s + 0.1, newEndSec)
        if let outcome = applyCoreCommand([
            "type": "moveOrResizeTrimRange",
            "id": id,
            "startSec": s,
            "endSec": e,
        ]), let primaryId = outcome.createdId {
            if case .trim = selection {
                selection = .trim(id: primaryId)
            }
        }
    }

    public func deleteSelectedElement() {
        guard let selection else { return }
        if case let .trim(id) = selection, let index = projectedTrims().firstIndex(where: { $0.id == id }) {
            changeTrim(index)
            self.selection = nil
            return
        }
        if case let .clip(id) = selection {
            _ = applyCoreCommand(["type": "deleteClip", "clipId": id])
            self.selection = nil
            return
        }
        if case let .layoutRegion(id) = selection {
            deleteLayoutRegion(id: id)
            self.selection = nil
            return
        }
        let zoomSiblingIds: Set<String> = {
            if case let .zoom(id) = selection { return Set(siblingZoomIds(for: id)) }
            return []
        }()
        let annSiblingIds: Set<String> = {
            if case let .annotation(id) = selection { return Set(siblingAnnotationIds(for: id)) }
            return []
        }()
        mutate { doc in
            switch selection {
            case .zoom:
                doc.zoomRanges.removeAll { zoomSiblingIds.contains($0.id) }
            case .annotation:
                doc.annotations.removeAll { annSiblingIds.contains($0.id) }
            case let .trim(id):
                doc.timeline.trimRanges.removeAll { $0.id == id }
            case let .speed(index):
                if doc.timeline.speedRanges.indices.contains(index) {
                    doc.timeline.speedRanges.remove(at: index)
                }
            case let .audioTrack(id):
                doc.audioTracks.removeAll { $0.id == id }
            case .layoutRegion, .clip:
                break
            }
        }
        self.selection = nil
    }

    // MARK: - Timeline Markers SSOT (`#1575`) & Keystroke Overlay SSOT (`#1633`)

    /// Projects all document markers onto the active raw timeline ruler via Rust SSOT `os_app_markers_project_json`.
    public func projectedMarkers() -> [ProjectedTimelineMarkerDTO] {
        if coreDocument == nil {
            syncCoreDocumentFromModel()
        }
        guard let coreDocument else { return [] }
        return (try? coreDocument.projectMarkers()) ?? []
    }

    @discardableResult
    public func addTimelineMarker(
        assetId: String,
        tMs: Double,
        label: String? = nil,
        color: String? = nil
    ) -> String? {
        var payload: [String: Any] = [
            "type": "addTimelineMarker",
            "assetId": assetId,
            "tMs": tMs,
        ]
        if let label, !label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            payload["label"] = label
        }
        if let color, !color.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            payload["color"] = color
        }
        return applyCoreCommand(payload)?.createdId
    }

    @discardableResult
    public func addTimelineMarkerAtPlayhead(label: String? = nil, color: String? = nil) -> String? {
        let sec = timelineSec
        let clip = sortedClips.first(where: { sec >= $0.timelineStartSec && sec <= $0.timelineEndSec })
            ?? sortedClips.first
        guard let clip else { return nil }
        let offsetSec = max(0.0, sec - clip.timelineStartSec)
        let sourceMs = ((clip.sourceStartSec + offsetSec) * 1000.0).rounded()
        return addTimelineMarker(assetId: clip.assetId, tMs: sourceMs, label: label, color: color)
    }

    public func updateTimelineMarker(
        id: String,
        tMs: Double? = nil,
        label: String?? = nil,
        color: String?? = nil
    ) {
        var payload: [String: Any] = [
            "type": "updateTimelineMarker",
            "id": id,
        ]
        if let tMs {
            payload["tMs"] = tMs
        }
        if let label {
            if let value = label {
                payload["label"] = value
            } else {
                payload["label"] = NSNull()
            }
        }
        if let color {
            if let value = color {
                payload["color"] = value
            } else {
                payload["color"] = NSNull()
            }
        }
        _ = applyCoreCommand(payload)
    }

    public func removeTimelineMarker(id: String) {
        _ = applyCoreCommand([
            "type": "removeTimelineMarker",
            "id": id,
        ])
    }

    /// Reads canonical keystroke overlay settings from `document.legacyEditor` (matching Rust `read_keystroke_settings`).
    public var keystrokeSettings: KeystrokeOverlaySettingsDTO {
        guard let legacy = document.legacyEditor else {
            return KeystrokeOverlaySettingsDTO()
        }
        let show: Bool = {
            if case let .bool(v) = legacy["showKeystrokes"] { return v }
            return false
        }()
        let pos: KeystrokePositionDTO = {
            if case let .string(raw) = legacy["keystrokePosition"],
               let parsed = KeystrokePositionDTO(rawValue: raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()) {
                return parsed
            }
            return .bottomCenter
        }()
        let size: KeystrokeSizeDTO = {
            if case let .string(raw) = legacy["keystrokeSize"],
               let parsed = KeystrokeSizeDTO(rawValue: raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()) {
                return parsed
            }
            return .medium
        }()
        let theme: KeystrokeThemeDTO = {
            if case let .string(raw) = legacy["keystrokeTheme"],
               let parsed = KeystrokeThemeDTO(rawValue: raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()) {
                return parsed
            }
            return .dark
        }()
        return KeystrokeOverlaySettingsDTO(
            showKeystrokes: show,
            position: pos,
            size: size,
            theme: theme
        )
    }

    /// True when any video asset in the project carries a recorded `<video>.keys.json` sidecar on disk.
    public var hasRecordedKeystrokes: Bool {
        let fm = FileManager.default
        return document.assets.contains { asset in
            guard asset.kind == .video, !asset.originalPath.isEmpty else { return false }
            let primary = asset.originalPath + ".keys.json"
            let alt = URL(fileURLWithPath: asset.originalPath)
                .deletingPathExtension()
                .appendingPathExtension("keys.json").path
            return fm.fileExists(atPath: primary) || fm.fileExists(atPath: alt)
        }
    }

    /// Updates non-destructive keystroke overlay settings via Rust SSOT `DocumentCommand::SetKeystrokeSettings`
    /// with full Undo/Redo so Metal Preview and Export render bit-for-bit identically (PR #1633).
    public func setKeystrokeSettings(_ settings: KeystrokeOverlaySettingsDTO) {
        _ = applyCoreCommand([
            "type": "setKeystrokeSettings",
            "settings": [
                "showKeystrokes": settings.showKeystrokes,
                "position": settings.position.rawValue,
                "size": settings.size.rawValue,
                "theme": settings.theme.rawValue,
            ],
        ])
    }

    // MARK: - Chantier E: Transport Clock, Transcript & Audio Silences (#1806, #1807, #1721)

    /// Authoritative Rust transport clock readout (`raw` timeline vs exported `output` time, #1806).
    public func transportClockReadout(
        rawSec: Double,
        mode: TransportClockModeDTO
    ) -> TransportClockReadoutDTO {
        if let dto = try? coreDocument?.transportClockReadout(
            rawSec: rawSec,
            outputMode: mode.isOutput
        ) {
            return dto
        }
        let totalRaw = totalDurationSec
        let curRaw = min(max(0.0, rawSec), max(0.0, totalRaw))
        let totalOut = programmeTime(totalRaw)
        let curOut = programmeTime(curRaw)
        return TransportClockReadoutDTO(
            mode: mode,
            shownCurrentSec: mode.isOutput ? curOut : curRaw,
            shownTotalSec: mode.isOutput ? totalOut : totalRaw,
            rawCurrentSec: curRaw,
            rawTotalSec: totalRaw,
            outputCurrentSec: curOut,
            outputTotalSec: totalOut
        )
    }

    /// Number of remaining uncut `[silence]` pills in the transcript (#1807).
    public var transcriptSilenceCount: Int {
        coreDocument?.transcriptSilenceCount() ?? 0
    }

    /// Removes every remaining uncut `[silence]` pill in the transcript in one atomic Undo step (#1807).
    @discardableResult
    public func removeAllTranscriptSilences() -> Int {
        let count = transcriptSilenceCount
        guard count > 0 else { return 0 }
        guard applyCoreCommand(["type": "removeAllTranscriptSilences"]) != nil else {
            return 0
        }
        narration.reload(self)
        syncTransportAfterEdit()
        return count
    }

    /// Pure-audio adaptive silence detection & atomic cut application (#1721).
    /// Runs `os_app_detect_audio_silences_json` off the main thread on a snapshot document
    /// and guards against project switches or clip additions while scanning.
    public func cutAudioSilencesFromAudio(
        i18n: LocalizationManager = .shared,
        onComplete: ((String) -> Void)? = nil
    ) {
        guard !isScanningAudioSilences else { return }
        guard !document.timeline.clips.isEmpty else {
            let msg = i18n.string(
                "timeline.toolbar.noRecordedSound",
                fallback: "No recorded sound to cut silences from"
            )
            onComplete?(msg)
            return
        }
        guard let snapshotJSON = try? makeSnapshot() else {
            let msg = i18n.string(
                "timeline.toolbar.silenceDetectionFailed",
                fallback: "Silence detection failed"
            )
            onComplete?(msg)
            return
        }

        let expectedProjectId = document.project.id
        let expectedClipCount = document.timeline.clips.count
        isScanningAudioSilences = true

        Task { @MainActor [weak self] in
            let scanResult: Result<AudioSilenceScanResultDTO, Error> = await Task.detached(priority: .userInitiated) {
                Result {
                    let scratch = try OpenScreenDocument(json: snapshotJSON)
                    return try scratch.detectAudioSilences()
                }
            }.value
            guard let self else { return }
            self.isScanningAudioSilences = false
            switch scanResult {
            case let .failure(error):
                self.lastError = error.localizedDescription
                let msg = i18n.string(
                    "timeline.toolbar.silenceDetectionFailed",
                    fallback: "Silence detection failed"
                )
                onComplete?(msg)
            case let .success(scan):
                guard self.document.project.id == expectedProjectId,
                      self.document.timeline.clips.count == expectedClipCount else {
                    let msg = i18n.string(
                        "timeline.toolbar.silenceCutsNewRecording",
                        fallback: "No silences cut: a recording was added during the analysis. Run again."
                    )
                    onComplete?(msg)
                    return
                }
                if scan.cuts.isEmpty {
                    let msg = scan.skippedReason == "no_audio"
                        ? i18n.string(
                            "timeline.toolbar.noRecordedSound",
                            fallback: "No recorded sound to cut silences from"
                        )
                        : i18n.string(
                            "timeline.toolbar.noSilences",
                            fallback: "No silences to cut"
                        )
                    onComplete?(msg)
                    return
                }
                let encodedCuts: [[String: Any]] = scan.cuts.map { cut in
                    var item: [String: Any] = [
                        "assetId": cut.assetId,
                        "startSec": cut.startSec,
                        "endSec": cut.endSec,
                        "reason": cut.reason,
                    ]
                    if let clipId = cut.clipId {
                        item["clipId"] = clipId
                    }
                    return item
                }
                guard self.applyCoreCommand([
                    "type": "applyAudioSilenceCuts",
                    "cuts": encodedCuts,
                ]) != nil else {
                    let msg = i18n.string(
                        "timeline.toolbar.silenceDetectionFailed",
                        fallback: "Silence detection failed"
                    )
                    onComplete?(msg)
                    return
                }
                self.narration.reload(self)
                self.syncTransportAfterEdit()
                let count = scan.cuts.count
                let durLabel = String(format: "%.1f", max(0.0, scan.totalCutSec))
                let template = count == 1
                    ? i18n.string(
                        "timeline.toolbar.cutSilence",
                        fallback: "Cut {{count}} silence ({{duration}} s)"
                    )
                    : i18n.string(
                        "timeline.toolbar.cutSilencePlural",
                        fallback: "Cut {{count}} silences ({{duration}} s)"
                    )
                let msg = template
                    .replacingOccurrences(of: "{{count}}", with: "\(count)")
                    .replacingOccurrences(of: "{{duration}}", with: durLabel)
                onComplete?(msg)
            }
        }
    }
}

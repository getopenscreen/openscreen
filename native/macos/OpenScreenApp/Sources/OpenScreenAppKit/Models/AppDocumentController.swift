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

        func sourceTime(_ rawSec: Double) -> Double {
            sourceSec + min(max(0, rawSec - startSec), max(0, endSec - startSec - 0.01))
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

@MainActor
public final class AppDocumentController: ObservableObject {
    let narration = NarrationModel()
    public let engine: OpenScreenEngine
    public let store: OpenScreenProjectStore?
    public let perfTelemetry: OpenScreenPerfTelemetry
    public private(set) var playbackClock: OpenScreenPlaybackClock
    private var coreDocument: OpenScreenDocument?
    private var commandHistory = OpenScreenCommandHistory()

    private var isHydratingComposition = false

    @Published public var document: AxcutDocumentModel { didSet { previewCache = nil } }
    @Published public var projects: [ProjectSummaryDTO] = []
    @Published public var currentProjectURL: URL?
    @Published public var mode: EditorMode = .edit
    @Published public var selectedFacet: InspectorFacet = .effects
    @Published public var inspectorOpen: Bool = true
    @Published public var chatOpen: Bool = false
    @Published public var selection: TimelineSelection?
    @Published public var composition: EditorCompositionSettings = EditorCompositionSettings() {
        didSet {
            guard !isHydratingComposition, composition != oldValue else { return }
            syncCompositionToLegacyEditor()
            dirty = true
            syncCoreDocumentFromModel()
        }
    }
    @Published public var activeStylePresetId: String? = "builtin_openscreen"

    @Published public var timelineSec: Double = 0.0
    @Published public var playing: Bool = false
    @Published public var isScrubbing: Bool = false
    @Published public var playbackRate: Double = 1.0
    @Published public var outputGain: Float = 1.0 {
        didSet {
            guard !isHydratingComposition, abs(outputGain - oldValue) > 1e-4 else { return }
            syncCompositionToLegacyEditor()
            dirty = true
            syncCoreDocumentFromModel()
        }
    }
    @Published public var muteRecording: Bool = false {
        didSet {
            guard !isHydratingComposition, muteRecording != oldValue else { return }
            syncCompositionToLegacyEditor()
            dirty = true
            syncCoreDocumentFromModel()
        }
    }
    @Published public var loopEnabled: Bool = false
    @Published public var dirty: Bool = false
    @Published public var latestAudioPlan: AudioMixerPlanDTO?
    @Published public var lastCommandLabel: String?
    @Published public var lastError: String?
    @Published var mediaError: String?
    @Published public var cursorSamples: [RecordedCursorSample] = []
    @Published public var cursorSidecarURL: URL?
    private var cursorSamplesByAssetId: [String: [RecordedCursorSample]] = [:]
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

    /// Kept (non-trimmed) RAW timeline intervals in playback order, matching `openscreen_core::timeline::kept_raw_spans`.
    public var keptRawSpans: [(start: Double, end: Double)] {
        let ordered = document.timeline.clips.sorted { $0.timelineStartSec < $1.timelineStartSec }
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
            self.document = decoded
            self.currentProjectURL = URL(fileURLWithPath: mostRecent.filePath)
            hydrateCompositionFromLegacyEditor()
            loadCursorSidecarForCurrentAssets()
            syncAudioAssetsToEngine()
        } else {
            self.document = Self.makeEmptyFallbackDocument(title: "Untitled project")
            syncCoreDocumentFromModel()
        }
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
        refreshAudioMix()
    }

    public func resetPlaybackClock() {
        playbackClock = OpenScreenPlaybackClock()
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
            layoutRegions: [
                LayoutRegionModel(
                    id: "layout_1",
                    startMs: 0,
                    endMs: 24_000,
                    clipId: "clip_1",
                    preset: .pictureInPicture
                ),
            ]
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

    func makeSnapshot() throws -> String {
        let data = try JSONEncoder().encode(document)
        return String(decoding: data, as: UTF8.self)
    }

    public func syncCoreDocumentFromModel() {
        syncCompositionToLegacyEditor()
        do {
            let data = try JSONEncoder().encode(document)
            guard let json = String(data: data, encoding: .utf8) else { return }
            coreDocument = try OpenScreenDocument(json: json)
        } catch {
            lastError = error.localizedDescription
        }
    }

    private func syncModelFromCoreDocument() {
        guard let coreDocument else { return }
        do {
            let json = try coreDocument.toJSON()
            guard let data = json.data(using: .utf8) else { return }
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
        LiveAudioEngine.shared.registerDocumentAssets(map)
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
                return "linear-gradient(135deg, #0a0d12 0%, #192030 100%)"
            case .image: return comp.wallpaperValue
            }
        }()
        legacy["wallpaper"] = .string(bgVal)
        legacy["backgroundGradientIndex"] = .int(Int64(comp.backgroundGradientIndex))
        legacy["wallpaperMotion"] = .string(comp.backgroundMotion.rawValue)
        legacy["backgroundBlur"] = .double(comp.backgroundBlur)
        legacy["aspectRatio"] = .string(comp.aspectRatio)
        legacy["frame"] = .string(comp.framePreset.rawValue)
        legacy["frameTheme"] = .string(comp.frameTheme.lowercased() == "light" ? "light" : "dark")
        legacy["padding"] = .double(comp.padding)
        legacy["borderRadius"] = .double(comp.cornerRadius)
        legacy["shadowIntensity"] = .double(comp.shadowIntensity)
        legacy["motionBlurAmount"] = .double(comp.motionBlur)

        legacy["webcamLayoutPreset"] = .string(comp.layoutPreset.rawValue)
        legacy["showWebcam"] = .bool(comp.layoutPreset != .noWebcam)
        legacy["webcamMirrored"] = .bool(comp.webcamMirror)
        legacy["webcamReactiveZoom"] = .bool(comp.webcamReactiveZoom)
        legacy["webcamSizePreset"] = .double((comp.webcamSize * 100.0).rounded())
        let anchorKebab: String = {
            switch comp.webcamAnchor {
            case "TopLeft": return "top-left"
            case "Top": return "top"
            case "TopRight": return "top-right"
            case "Left": return "left"
            case "Right": return "right"
            case "BottomLeft": return "bottom-left"
            case "Bottom": return "bottom"
            default: return "bottom-right"
            }
        }()
        legacy["webcamAnchor"] = .string(anchorKebab)
        let shapeStr: String = {
            switch comp.webcamShape {
            case .circle: return "circle"
            case .rounded: return "rounded"
            case .square: return "square"
            }
        }()
        legacy["webcamMaskShape"] = .string(shapeStr)
        let camBgNorm: String = {
            switch comp.webcamBackgroundMode.lowercased() {
            case "transparent", "cutout": return "transparent"
            case "blur": return "blur"
            case "custom": return "custom"
            default: return "none"
            }
        }()
        legacy["webcamBackgroundMode"] = .string(camBgNorm)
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

        legacy["cursorShow"] = .bool(comp.editableCursorEnabled)
        legacy["cursorAutoHide"] = .bool(comp.cursorAutoHide)
        legacy["cursorTheme"] = .string(CursorAssetCatalog.shared.normalizedThemeId(comp.cursorTheme))
        legacy["cursorSize"] = .double(comp.cursorScale)
        legacy["cursorSmoothing"] = .double(comp.cursorSmoothing)
        legacy["cursorMotionBlur"] = .double(comp.cursorMotionBlur)
        legacy["cursorModel3d"] = .bool(comp.cursor3D)
        legacy["cursorClickBounce"] = .double(comp.cursorClickBounce)
        legacy["cursorClickImpact"] = .bool(comp.clickImpact)
        legacy["cursorClickSound"] = .bool(comp.cursorClickSound)
        legacy["cursorClickSoundGainDb"] = .double(comp.cursorClickSoundGainDb)
        legacy["cursorAsArrow"] = .array(comp.cursorAsArrow.map { .string($0) })

        legacy["recordingMuted"] = .bool(muteRecording)
        let gainDb = outputGain <= 0.001 ? -60.0 : 20.0 * log10(Double(outputGain))
        legacy["audioGainDb"] = .double(abs(gainDb) < 0.05 ? 0.0 : gainDb)

        if document.legacyEditor != legacy {
            document.legacyEditor = legacy
        }
    }

    public func hydrateCompositionFromLegacyEditor() {
        isHydratingComposition = true
        defer { isHydratingComposition = false }

        var next = EditorCompositionSettings()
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
            } else {
                next.backgroundKind = .image
            }
        }
        if let gradIdx = num("backgroundGradientIndex") {
            next.backgroundGradientIndex = max(0, Int(gradIdx))
        }
        if case let .string(motion) = legacy["wallpaperMotion"],
           let parsedMotion = BackgroundMotion(rawValue: motion.lowercased()) {
            next.backgroundMotion = parsedMotion
        }
        if case let .string(ar) = legacy["aspectRatio"], !ar.isEmpty {
            next.aspectRatio = ar
        }
        if let p = num("padding") { next.padding = p }
        if let r = num("borderRadius") { next.cornerRadius = r }
        if let s = num("shadowIntensity") {
            next.shadowIntensity = s
            next.shadowLevel = s <= 0.05 ? "None" : (s <= 0.4 ? "Light" : (s >= 0.75 ? "Strong" : "Medium"))
        }
        if let b = num("backgroundBlur") { next.backgroundBlur = b }
        if let m = num("motionBlurAmount") { next.motionBlur = m }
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
        if case let .bool(mirrored) = legacy["webcamMirrored"] { next.webcamMirror = mirrored }
        if case let .bool(reactive) = legacy["webcamReactiveZoom"] { next.webcamReactiveZoom = reactive }
        if let sz = num("webcamSizePreset") {
            next.webcamSize = max(0.12, min(0.45, sz / 100.0))
        }
        if case let .string(shape) = legacy["webcamMaskShape"] {
            switch shape.lowercased() {
            case "square": next.webcamShape = .square
            case "circle": next.webcamShape = .circle
            default: next.webcamShape = .rounded
            }
        }
        if case let .string(camBg) = legacy["webcamBackgroundMode"] {
            switch camBg.lowercased() {
            case "transparent", "cutout": next.webcamBackgroundMode = "Transparent"
            case "blur": next.webcamBackgroundMode = "Blur"
            case "custom": next.webcamBackgroundMode = "Custom"
            default: next.webcamBackgroundMode = "None"
            }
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
            case "top": next.webcamAnchor = "Top"
            case "top-right", "topright": next.webcamAnchor = "TopRight"
            case "left": next.webcamAnchor = "Left"
            case "right": next.webcamAnchor = "Right"
            case "bottom-left", "bottomleft": next.webcamAnchor = "BottomLeft"
            case "bottom": next.webcamAnchor = "Bottom"
            default: next.webcamAnchor = "BottomRight"
            }
        }
        if case let .bool(show) = legacy["cursorShow"] { next.editableCursorEnabled = show }
        if case let .bool(ah) = legacy["cursorAutoHide"] { next.cursorAutoHide = ah }
        if case let .string(theme) = legacy["cursorTheme"] {
            next.cursorTheme = CursorAssetCatalog.shared.normalizedThemeId(theme)
        }
        if let cs = num("cursorSize") { next.cursorScale = max(1.5, min(6.0, cs)) }
        if let sm = num("cursorSmoothing") { next.cursorSmoothing = max(0.0, min(1.0, sm)) }
        if let mb = num("cursorMotionBlur") { next.cursorMotionBlur = max(0.0, min(1.0, mb)) }
        if case let .bool(m3d) = legacy["cursorModel3d"] { next.cursor3D = m3d }
        if let cb = num("cursorClickBounce") {
            next.cursorClickBounce = max(0.0, min(2.0, cb))
        } else if case let .bool(cbBool) = legacy["cursorClickBounce"] {
            next.cursorClickBounce = cbBool ? 1.0 : 0.0
        }
        if case let .bool(ci) = legacy["cursorClickImpact"] { next.clickImpact = ci }
        if case let .bool(csnd) = legacy["cursorClickSound"] { next.cursorClickSound = csnd }
        if let cdb = num("cursorClickSoundGainDb") { next.cursorClickSoundGainDb = max(-24.0, min(0.0, cdb)) }
        if case let .array(arr) = legacy["cursorAsArrow"] {
            next.cursorAsArrow = arr.compactMap {
                if case let .string(s) = $0 { return s.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
                return nil
            }
        }
        composition = next

        if case let .bool(rm) = legacy["recordingMuted"] {
            muteRecording = rm
        } else if case let .bool(mr) = legacy["muteRecording"] {
            muteRecording = mr
        } else {
            muteRecording = false
        }
        if let gdb = num("audioGainDb") ?? num("outputGainDb") {
            outputGain = gdb <= -59.5 ? 0.0 : Float(min(2.0, max(0.0, pow(10.0, gdb / 20.0))))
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

    public func runCoreAiTurn(request: AiChatTurnRequestDTO) -> AiChatTurnResultDTO? {
        syncCoreDocumentFromModel()
        guard let coreDocument else { return nil }
        do {
            let result = try coreDocument.runAiChatTurn(request)
            if result.mutated {
                undoSources.append(.localSnapshot(document))
                redoSources.removeAll()
                syncModelFromCoreDocument()
                dirty = true
            }
            return result
        } catch {
            lastError = error.localizedDescription
            return nil
        }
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
        transform(&document)
        document.project.updatedAt = ISO8601DateFormatter().string(from: Date())
        dirty = true
        syncCoreDocumentFromModel()
        syncAudioAssetsToEngine()
        syncTransportAfterEdit()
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
            document = previous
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
            document = next
            dirty = true
            hydrateCompositionFromLegacyEditor()
            syncCoreDocumentFromModel()
            syncAudioAssetsToEngine()
            syncTransportAfterEdit()
        }
    }

    // MARK: - Playback & Single Master Clock (`os_clock_*`) Sync

    public var lastScrubInputHostTime: CFTimeInterval?
    public var onScrubFrameRequested: (() -> Void)?

    public func seek(to seconds: Double) {
        let clamped = max(0, min(seconds, max(0.01, totalDurationSec)))
        let backward = clamped < timelineSec - 0.001
        timelineSec = clamped
        if isScrubbing {
            lastScrubInputHostTime = CACurrentMediaTime()
            if backward {
                resetPlaybackClock()
            }
            LiveAudioEngine.shared.seekMasterClock(to: clamped, clock: playbackClock)
            onScrubFrameRequested?()
            return
        }
        perfTelemetry.recordA11ySync(duringScrub: false)
        if backward {
            resetPlaybackClock()
        }
        LiveAudioEngine.shared.seekMasterClock(to: clamped, clock: playbackClock)
        refreshAudioMix()
    }

    /// Reads authoritative 1.00x playback time exclusively from `os_clock_read_heard_state`
    /// published by `LiveAudioEngine` (never double-advancing on display-link ticks).
    public func syncFromMasterClock() {
        guard playing, !isScrubbing else { return }
        let state = LiveAudioEngine.shared.readMasterClockState()
        let spans = keptRawSpans
        let lastKeptEnd = spans.last?.end ?? totalDurationSec
        var heard = lastKeptEnd > 0 ? min(state.heardSec, lastKeptEnd) : max(0, state.heardSec)
        // Skip any trim cut if the hardware clock crossed into a removed span
        if !spans.isEmpty {
            let inKept = spans.contains { heard >= $0.start - 1e-4 && heard <= $0.end + 1e-4 }
            if !inKept {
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
        refreshAudioMix()
        let regionRate = latestAudioPlan?.playbackRate ?? 1.0
        LiveAudioEngine.shared.updateMasterRateAndLoop(
            rate: regionRate * playbackRate,
            durationSec: lastKeptEnd,
            loopEnabled: loopEnabled
        )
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
        guard !narration.recording else { return }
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
        refreshAudioMix()
        let effectiveRate = (latestAudioPlan?.playbackRate ?? 1.0) * playbackRate
        if playing {
            resetPlaybackClock()
            LiveAudioEngine.shared.startMasterPlayback(
                atTimelineSec: timelineSec,
                durationSec: lastKept,
                rate: effectiveRate,
                loopEnabled: loopEnabled,
                clock: playbackClock,
                initialPlan: latestAudioPlan,
                masterGain: outputGain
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

    public func refreshAudioMix() {
        guard let coreDocument else { return }
        latestAudioPlan = try? coreDocument.resolveAudioMix(
            timelineSec: timelineSec,
            muteRecording: muteRecording
        )
        if let plan = latestAudioPlan, !isScrubbing {
            LiveAudioEngine.shared.applyMixerPlan(
                plan,
                masterGain: outputGain,
                playing: playing
            )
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
        if let clipId = document.timeline.clips.first?.id {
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

    /// Creates & persists a real `.openscreen` project from a finished `CapturedSessionResult`,
    /// optionally applying click-clustered auto-zooms via `os_app_plan_auto_zooms_json`.
    public func loadCapturedSession(_ session: CapturedSessionResult, autoZoom: Bool = false) {
        let title = "\(session.sourceTitle) \(DateFormatter.localizedString(from: Date(), dateStyle: .none, timeStyle: .short))"
        createProject(title: title)
        self.cursorSamples = session.cursorSamples
        self.cursorSidecarURL = session.cursorURL

        let assetId = "rec_\(UUID().uuidString.prefix(6))"
        let clipId = "clip_\(UUID().uuidString.prefix(6))"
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
                    audio: AxcutAssetAudioModel(codec: "aac", sampleRate: 48_000, channels: 2),
                    cameraTrack: session.webcamURL.map {
                        AxcutCameraTrackModel(sourcePath: $0.path, startMs: 0, offsetMs: 0, visible: true, width: 1280, height: 720)
                    }
                )
            )
            doc.timeline.clips.append(
                AxcutClipModel(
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
            )
        }
        if autoZoom {
            _ = planAndApplyAutoZooms(forClipId: clipId, cursorURLOverride: session.cursorURL)
        }
        saveProject()
        mode = .edit
        seek(to: 0)
    }

    /// T-001 ("Add to current project"): appends a captured recording directly onto the active project's timeline.
    public func appendCapturedSession(_ session: CapturedSessionResult, autoZoom: Bool = false) {
        let startSec = document.timeline.clips.map(\.timelineEndSec).max() ?? 0.0
        let assetId = "rec_\(UUID().uuidString.prefix(6))"
        let clipId = "clip_\(UUID().uuidString.prefix(6))"
        if !session.cursorSamples.isEmpty {
            cursorSamplesByAssetId[assetId] = session.cursorSamples
        }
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
                    audio: AxcutAssetAudioModel(codec: "aac", sampleRate: 48_000, channels: 2),
                    cameraTrack: session.webcamURL.map {
                        AxcutCameraTrackModel(sourcePath: $0.path, startMs: 0, offsetMs: 0, visible: true, width: 1280, height: 720)
                    }
                )
            )
            doc.timeline.clips.append(
                AxcutClipModel(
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
            )
        }
        if autoZoom {
            _ = planAndApplyAutoZooms(forClipId: clipId, cursorURLOverride: session.cursorURL)
        }
        selection = .clip(id: clipId)
        saveProject()
        mode = .edit
        seek(to: startSec)
    }

    /// Runs `os_app_plan_auto_zooms_json` against a clip's `.cursor.json` sidecar and adds the planned zoom regions.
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

        mutate { doc in
            for z in planned {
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
        return planned.count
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
        composition.wallpaperValue = spec.wallpaper
        switch spec.bgTab {
        case "Gradient": composition.backgroundKind = .gradient
        case "Color":
            composition.backgroundKind = .solid
            composition.backgroundColorHex = spec.wallpaper
        default: composition.backgroundKind = .image
        }
        composition.padding = Double(spec.paddingPct)
        composition.cornerRadius = Double(spec.roundnessPx)
        composition.shadowLevel = spec.shadow
        composition.aspectRatio = spec.ratio
        dirty = true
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
        guard let idx = document.timeline.clips.firstIndex(where: { $0.id == clipId }) else { return }
        mutate { doc in
            let s = max(0, sourceStartSec)
            let e = max(s + 0.1, sourceEndSec)
            doc.timeline.clips[idx].sourceStartSec = s
            doc.timeline.clips[idx].sourceEndSec = e
            doc.timeline.clips[idx].cropRegion = cropRegion
            doc.timeline.clips[idx].rotation = (rotation == 180 ? 180 : nil)
            let dur = e - s
            doc.timeline.clips[idx].timelineEndSec = doc.timeline.clips[idx].timelineStartSec + dur
        }
    }

    public func cursorSample(at timelineSec: Double) -> (x: Double, y: Double, clickPulse: Float, visible: Bool, cursorType: String) {
        guard !document.timeline.clips.isEmpty else {
            return (0.5, 0.5, 0.0, false, "arrow")
        }
        let orderedClips = document.timeline.clips.sorted { $0.timelineStartSec < $1.timelineStartSec }
        let activeClip = orderedClips.first(where: { timelineSec >= $0.timelineStartSec - 1e-4 && timelineSec < $0.timelineEndSec })
            ?? (timelineSec >= (orderedClips.last?.timelineStartSec ?? 0) ? orderedClips.last : orderedClips.first)

        let activeSamples: [RecordedCursorSample]
        let sampleTimeSec: Double
        if let clip = activeClip {
            if let assetSamples = cursorSamplesByAssetId[clip.assetId] {
                activeSamples = assetSamples
            } else if cursorSamplesByAssetId.isEmpty && !cursorSamples.isEmpty
                && (clip.assetId == document.project.primaryAssetId || clip.id == orderedClips.first?.id) {
                activeSamples = cursorSamples
            } else {
                // This clip has no cursor sidecar — do not leak a frozen cursor from another clip.
                return (0.5, 0.5, 0.0, false, "arrow")
            }
            sampleTimeSec = clip.sourceStartSec + max(0, timelineSec - clip.timelineStartSec)
        } else {
            activeSamples = cursorSamples
            sampleTimeSec = timelineSec
        }

        guard !activeSamples.isEmpty else {
            return (0.5, 0.5, 0.0, false, "arrow")
        }
        guard let nearest = activeSamples.min(by: { abs($0.timeSec - sampleTimeSec) < abs($1.timeSec - sampleTimeSec) }) else {
            return (0.5, 0.5, 0.0, false, "arrow")
        }
        if !nearest.visible {
            return (nearest.nx, nearest.ny, 0.0, false, nearest.cursorType)
        }
        if composition.cursorAutoHide {
            let windowStart = sampleTimeSec - 2.0
            let recentActivity = activeSamples.contains { s in
                s.timeSec >= windowStart && s.timeSec <= sampleTimeSec && (
                    s.clicked ||
                    abs(s.nx - nearest.nx) > 0.005 ||
                    abs(s.ny - nearest.ny) > 0.005
                )
            }
            if sampleTimeSec >= 2.0 && !recentActivity {
                return (nearest.nx, nearest.ny, 0.0, false, nearest.cursorType)
            }
        }
        let recentClick = activeSamples.contains { $0.clicked && abs($0.timeSec - sampleTimeSec) <= 0.25 }
        return (nearest.nx, nearest.ny, recentClick ? 1.0 : 0.0, true, nearest.cursorType)
    }

    /// Splits the clip at `timelineSec` using `openscreen-core::commands::SplitClip`.
    public func splitClip(atTimelineSec splitSec: Double? = nil) {
        let t = splitSec ?? timelineSec
        guard let target = document.timeline.clips.first(where: {
            t > $0.timelineStartSec + 0.05 && t < $0.timelineEndSec - 0.05
        }) else { return }

        let payload: [String: Any] = [
            "type": "splitClip",
            "clipId": target.id,
            "atTimelineSec": t,
        ]
        if let outcome = applyCoreCommand(payload), let createdId = outcome.createdId {
            selection = .clip(id: createdId)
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

    public func moveZoomRegion(id: String, newStartMs: Double) {
        guard let idx = document.zoomRanges.firstIndex(where: { $0.id == id }) else { return }
        let dur = max(250.0, document.zoomRanges[idx].endMs - document.zoomRanges[idx].startMs)
        let clampedStart = max(0, newStartMs)
        mutate { doc in
            doc.zoomRanges[idx].startMs = clampedStart
            doc.zoomRanges[idx].endMs = clampedStart + dur
        }
    }

    public func moveAnnotationRegion(id: String, newStartMs: Double) {
        guard let idx = document.annotations.firstIndex(where: { $0.id == id }) else { return }
        let dur = max(250.0, document.annotations[idx].endMs - document.annotations[idx].startMs)
        let clampedStart = max(0, newStartMs)
        mutate { doc in
            doc.annotations[idx].startMs = clampedStart
            doc.annotations[idx].endMs = clampedStart + dur
        }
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
        coreDocument?.programmeTime(raw: raw) ?? raw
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
        guard let idx = document.timeline.trimRanges.firstIndex(where: { $0.id == id }) else { return }
        let s = max(0, newStartSec)
        let e = max(s + 0.1, newEndSec)
        mutate { doc in
            doc.timeline.trimRanges[idx].startSec = s
            doc.timeline.trimRanges[idx].endSec = e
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
        mutate { doc in
            switch selection {
            case let .zoom(id):
                doc.zoomRanges.removeAll { $0.id == id }
            case let .annotation(id):
                doc.annotations.removeAll { $0.id == id }
            case let .trim(id):
                doc.timeline.trimRanges.removeAll { $0.id == id }
            case let .speed(index):
                if doc.timeline.speedRanges.indices.contains(index) {
                    doc.timeline.speedRanges.remove(at: index)
                }
            case let .audioTrack(id):
                doc.audioTracks.removeAll { $0.id == id }
            case let .layoutRegion(id):
                doc.layoutRegions?.removeAll { $0.id == id }
            case .clip:
                break
            }
        }
        self.selection = nil
    }
}

import Foundation
import OpenScreenCoreBridge
import SwiftUI

@MainActor
public final class AppDocumentController: ObservableObject {
    public let engine: OpenScreenEngine
    public let store: OpenScreenProjectStore?
    private var coreDocument: OpenScreenDocument?

    @Published public var document: AxcutDocumentModel
    @Published public var projects: [ProjectSummaryDTO] = []
    @Published public var mode: EditorMode = .edit
    @Published public var selectedFacet: InspectorFacet = .effects
    @Published public var inspectorOpen: Bool = true
    @Published public var chatOpen: Bool = true
    @Published public var selection: TimelineSelection?
    @Published public var composition: EditorCompositionSettings = EditorCompositionSettings()

    @Published public var timelineSec: Double = 0.0
    @Published public var playing: Bool = false
    @Published public var playbackRate: Double = 1.0
    @Published public var muteRecording: Bool = false
    @Published public var loopEnabled: Bool = false
    @Published public var dirty: Bool = false
    @Published public var latestAudioPlan: AudioMixerPlanDTO?
    @Published public var lastError: String?
    @Published public var cursorSamples: [RecordedCursorSample] = []

    private var undoStack: [AxcutDocumentModel] = []
    private var redoStack: [AxcutDocumentModel] = []

    public var canUndo: Bool { !undoStack.isEmpty }
    public var canRedo: Bool { !redoStack.isEmpty }

    public var totalDurationSec: Double {
        let clipEnd = document.timeline.clips.map(\.timelineEndSec).max() ?? 0
        let trimDuration = document.timeline.trimRanges.reduce(0.0) { $0 + max(0, $1.endSec - $1.startSec) }
        return max(0.0, clipEnd - trimDuration)
    }

    public init(projectsDirectory: URL? = nil) {
        self.engine = OpenScreenEngine()
        let dir = projectsDirectory ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first?
            .appendingPathComponent("OpenScreen/Projects", isDirectory: true)
        if let dir {
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            self.store = try? OpenScreenProjectStore(projectsDirectory: dir)
        } else {
            self.store = nil
        }

        if let store, let firstDoc = try? store.createProject(title: "Untitled Recording"),
           let json = try? firstDoc.toJSON(),
           let data = json.data(using: .utf8),
           let decoded = try? JSONDecoder().decode(AxcutDocumentModel.self, from: data) {
            self.coreDocument = firstDoc
            self.document = decoded
            self.projects = (try? store.listProjects()) ?? []
        } else {
            self.document = Self.makeEmptyFallbackDocument(title: "Untitled Recording")
        }
        refreshAudioMix()
    }

    public init(document: AxcutDocumentModel, projectsDirectory: URL? = nil) {
        self.engine = OpenScreenEngine()
        if let dir = projectsDirectory {
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            self.store = try? OpenScreenProjectStore(projectsDirectory: dir)
        } else {
            self.store = nil
        }
        self.document = document
        syncCoreDocumentFromModel()
        refreshAudioMix()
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
            transcript: AxcutTranscriptModel(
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
            ),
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

    public func syncCoreDocumentFromModel() {
        do {
            let data = try JSONEncoder().encode(document)
            guard let json = String(data: data, encoding: .utf8) else { return }
            coreDocument = try OpenScreenDocument(json: json)
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func createProject(title: String) {
        do {
            if let store {
                let doc = try store.createProject(title: title)
                let json = try doc.toJSON()
                if let data = json.data(using: .utf8) {
                    let decoded = try JSONDecoder().decode(AxcutDocumentModel.self, from: data)
                    coreDocument = doc
                    document = decoded
                    undoStack.removeAll()
                    redoStack.removeAll()
                    dirty = false
                    projects = try store.listProjects()
                }
            } else {
                document = Self.makeEmptyFallbackDocument(title: title)
                syncCoreDocumentFromModel()
            }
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
                undoStack.removeAll()
                redoStack.removeAll()
                dirty = false
                seek(to: 0)
            }
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func saveProject() {
        syncCoreDocumentFromModel()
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
        return try? coreDocument?.buildSceneJSON(width: width, height: height, fps: fps)
    }

    public func resolveNativePosition(rawSec: Double) -> (clipIndex: Int32, sourceSec: Double)? {
        try? coreDocument?.resolveNativePosition(rawSec: rawSec)
    }

    // MARK: - Undo / Redo & Mutations

    public func mutate(_ transform: (inout AxcutDocumentModel) -> Void) {
        undoStack.append(document)
        redoStack.removeAll()
        transform(&document)
        document.project.updatedAt = ISO8601DateFormatter().string(from: Date())
        dirty = true
        syncCoreDocumentFromModel()
        refreshAudioMix()
    }

    public func undo() {
        guard let previous = undoStack.popLast() else { return }
        redoStack.append(document)
        document = previous
        dirty = true
        syncCoreDocumentFromModel()
        refreshAudioMix()
    }

    public func redo() {
        guard let next = redoStack.popLast() else { return }
        undoStack.append(document)
        document = next
        dirty = true
        syncCoreDocumentFromModel()
        refreshAudioMix()
    }

    // MARK: - Playback & Audio Sync

    public func seek(to seconds: Double) {
        let clamped = max(0, min(seconds, max(0.01, totalDurationSec)))
        timelineSec = clamped
        refreshAudioMix()
    }

    public func advancePlayback(deltaSec: Double) {
        guard playing, deltaSec > 0 else { return }
        let total = totalDurationSec
        let rate = latestAudioPlan?.playbackRate ?? 1.0
        let next = timelineSec + deltaSec * rate * playbackRate
        if total > 0, next >= total {
            if loopEnabled {
                timelineSec = 0
            } else {
                timelineSec = total
                playing = false
            }
        } else {
            timelineSec = max(0, next)
        }
        refreshAudioMix()
    }

    public func togglePlay() {
        if !playing, totalDurationSec > 0, timelineSec >= totalDurationSec {
            timelineSec = 0
        }
        playing.toggle()
        refreshAudioMix()
    }

    public func refreshAudioMix() {
        guard let coreDocument else { return }
        latestAudioPlan = try? coreDocument.resolveAudioMix(
            timelineSec: timelineSec,
            muteRecording: muteRecording
        )
    }

    // MARK: - Timeline Region Helpers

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
        let id = "zoom_\(UUID().uuidString.prefix(6))"
        mutate { doc in
            doc.zoomRanges.append(
                AxcutZoomRegionModel(
                    id: id,
                    startMs: start * 1000.0,
                    endMs: (start + durationSec) * 1000.0,
                    clipId: doc.timeline.clips.first?.id,
                    depth: depth,
                    focus: ZoomFocusModel(cx: 0.5, cy: 0.5),
                    focusMode: "manual",
                    customScale: nil,
                    source: "manual",
                    hideCursor: false
                )
            )
        }
        selection = .zoom(id: id)
    }

    public func addAnnotation(type: AnnotationTypeModel = .text, at startSec: Double? = nil, durationSec: Double = 4.0) {
        let start = startSec ?? timelineSec
        let id = "ann_\(UUID().uuidString.prefix(6))"
        let nextZ = (document.annotations.map(\.zIndex).max() ?? 0) + 1
        mutate { doc in
            doc.annotations.append(
                AxcutAnnotationRegionModel(
                    id: id,
                    startMs: start * 1000.0,
                    endMs: (start + durationSec) * 1000.0,
                    clipId: doc.timeline.clips.first?.id,
                    type: type,
                    content: type == .text ? "Callout" : "",
                    textContent: type == .text ? "Callout" : nil,
                    imageContent: nil,
                    position: Point2DModel(x: 20, y: 20),
                    size: Size2DModel(width: 26, height: 12),
                    style: AnnotationStyleModel(),
                    zIndex: nextZ,
                    figureData: type == .figure ? FigureDataModel() : nil,
                    blurData: type == .blur ? BlurDataModel() : nil
                )
            )
        }
        selection = .annotation(id: id)
    }

    public func addAudioTrack(kind: AudioTrackKindModel, label: String, path: String, durationSec: Double = 6.0) {
        let assetId = "aud_asset_\(UUID().uuidString.prefix(6))"
        let trackId = "aud_track_\(UUID().uuidString.prefix(6))"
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
            doc.audioTracks.append(
                AxcutAudioTrackModel(
                    id: trackId,
                    trackId: nil,
                    startMs: startMs,
                    endMs: startMs + durationSec * 1000.0,
                    assetId: assetId,
                    kind: kind,
                    durationSec: durationSec,
                    offsetMs: 0,
                    gainDb: 0.0,
                    loopEnabled: false,
                    fadeInMs: 250,
                    fadeOutMs: 250,
                    muted: false,
                    label: label,
                    origin: .user
                )
            )
        }
        selection = .audioTrack(id: trackId)
    }

    public func importVideoAsset(url: URL, durationSec: Double = 15.0, width: UInt32 = 1920, height: UInt32 = 1080) {
        let assetId = "vid_\(UUID().uuidString.prefix(6))"
        let clipId = "clip_\(UUID().uuidString.prefix(6))"
        let startSec = document.timeline.clips.map(\.timelineEndSec).max() ?? 0.0
        mutate { doc in
            doc.assets.append(
                AxcutAssetModel(
                    id: assetId,
                    kind: .video,
                    label: url.lastPathComponent,
                    originalPath: url.path,
                    proxyPath: nil,
                    waveformPath: nil,
                    durationSec: durationSec,
                    sizeBytes: nil,
                    video: AxcutAssetVideoModel(codec: "h264", width: width, height: height, fps: 60),
                    audio: AxcutAssetAudioModel(codec: "aac", sampleRate: 48_000, channels: 2),
                    cameraTrack: nil
                )
            )
            if doc.project.primaryAssetId == nil {
                doc.project.primaryAssetId = assetId
            }
            doc.timeline.clips.append(
                AxcutClipModel(
                    id: clipId,
                    assetId: assetId,
                    sourceStartSec: 0,
                    sourceEndSec: durationSec,
                    timelineStartSec: startSec,
                    timelineEndSec: startSec + durationSec,
                    wordRefs: [],
                    origin: .user,
                    reason: url.deletingPathExtension().lastPathComponent,
                    cropRegion: nil,
                    rotation: nil
                )
            )
        }
        mode = .edit
    }

    public func updateWordText(wordId: String, newText: String) {
        mutate { doc in
            guard var transcript = doc.transcript,
                  let idx = transcript.words.firstIndex(where: { $0.id == wordId }) else { return }
            if transcript.words[idx].originalText == nil {
                transcript.words[idx].originalText = transcript.words[idx].text
            }
            transcript.words[idx].text = newText
            transcript.words[idx].source = .user
            doc.transcript = transcript
        }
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
            let trimId = "trim_\(UUID().uuidString.prefix(6))"
            mutate { doc in
                doc.timeline.trimRanges.append(
                    AxcutTrimRangeModel(
                        id: trimId,
                        assetId: assetId,
                        clipId: doc.timeline.clips.first?.id,
                        startSec: word.startSec,
                        endSec: word.endSec,
                        reason: "Cut word: \(word.text)",
                        origin: .user
                    )
                )
            }
        }
    }

    /// Creates & persists a real `.openscreen` project from a finished `CapturedSessionResult`.
    public func loadCapturedSession(_ session: CapturedSessionResult) {
        let title = "\(session.sourceTitle) \(DateFormatter.localizedString(from: Date(), dateStyle: .none, timeStyle: .short))"
        createProject(title: title)
        self.cursorSamples = session.cursorSamples

        let assetId = "rec_\(UUID().uuidString.prefix(6))"
        let clipId = "clip_\(UUID().uuidString.prefix(6))"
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
                    video: AxcutAssetVideoModel(codec: "h264", width: session.width, height: session.height, fps: 60),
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
        saveProject()
        mode = .edit
        seek(to: 0)
    }

    public func cursorSample(at timelineSec: Double) -> (x: Double, y: Double, clickPulse: Float) {
        guard !cursorSamples.isEmpty else {
            // Gentle deterministic preview path when no recorded cursor track exists
            let t = timelineSec * 0.4
            let x = 0.5 + 0.16 * cos(t)
            let y = 0.5 + 0.10 * sin(t * 1.3)
            return (x, y, 0.0)
        }
        let nearest = cursorSamples.min(by: { abs($0.timeSec - timelineSec) < abs($1.timeSec - timelineSec) })
        let recentClick = cursorSamples.contains { $0.clicked && abs($0.timeSec - timelineSec) <= 0.25 }
        return (nearest?.nx ?? 0.5, nearest?.ny ?? 0.5, recentClick ? 1.0 : 0.0)
    }

    /// Splits the clip at `timelineSec` into two contiguous timeline clips.
    public func splitClip(atTimelineSec splitSec: Double? = nil) {
        let t = splitSec ?? timelineSec
        guard let idx = document.timeline.clips.firstIndex(where: {
            t > $0.timelineStartSec + 0.15 && t < $0.timelineEndSec - 0.15
        }) else { return }

        let clip = document.timeline.clips[idx]
        let delta = t - clip.timelineStartSec
        let splitSource = clip.sourceStartSec + delta
        let leftClip = AxcutClipModel(
            id: clip.id,
            assetId: clip.assetId,
            sourceStartSec: clip.sourceStartSec,
            sourceEndSec: splitSource,
            timelineStartSec: clip.timelineStartSec,
            timelineEndSec: t,
            wordRefs: clip.wordRefs,
            origin: clip.origin,
            reason: clip.reason,
            cropRegion: clip.cropRegion,
            rotation: clip.rotation
        )
        let rightClip = AxcutClipModel(
            id: "clip_\(UUID().uuidString.prefix(6))",
            assetId: clip.assetId,
            sourceStartSec: splitSource,
            sourceEndSec: clip.sourceEndSec,
            timelineStartSec: t,
            timelineEndSec: clip.timelineEndSec,
            wordRefs: [],
            origin: .user,
            reason: "\(clip.reason) (2)",
            cropRegion: clip.cropRegion,
            rotation: clip.rotation
        )
        mutate { doc in
            doc.timeline.clips.replaceSubrange(idx...idx, with: [leftClip, rightClip])
        }
        selection = .clip(id: rightClip.id)
    }

    public func addTrimRange(startSec: Double, endSec: Double, reason: String = "Trim") {
        let s = max(0, min(startSec, endSec))
        let e = max(s + 0.1, endSec)
        guard let clip = document.timeline.clips.first else { return }
        let trimId = "trim_\(UUID().uuidString.prefix(6))"
        mutate { doc in
            doc.timeline.trimRanges.append(
                AxcutTrimRangeModel(
                    id: trimId,
                    assetId: clip.assetId,
                    clipId: clip.id,
                    startSec: s,
                    endSec: e,
                    reason: reason,
                    origin: .user
                )
            )
        }
        selection = .trim(id: trimId)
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
            case let .clip(id):
                doc.timeline.clips.removeAll { $0.id == id }
            }
        }
        self.selection = nil
    }
}

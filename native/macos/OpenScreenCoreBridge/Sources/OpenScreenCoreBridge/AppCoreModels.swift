import Foundation

// MARK: - Performance Telemetry (`os_perf_*`) DTOs

public struct PerfPercentileStatsDTO: Codable, Equatable, Sendable {
    public let count: Int
    public let minMs: Double
    public let p50Ms: Double
    public let p95Ms: Double
    public let maxMs: Double
    public let meanMs: Double

    enum CodingKeys: String, CodingKey {
        case count
        case minMs = "min_ms"
        case p50Ms = "p50_ms"
        case p95Ms = "p95_ms"
        case maxMs = "max_ms"
        case meanMs = "mean_ms"
    }
}

public struct PerfSummaryReportDTO: Codable, Equatable, Sendable {
    public let elapsedWallSec: Double
    public let framesPresented: UInt64
    public let effectiveUiFps: Double
    public let activePlaybackUiFps: Double
    public let scrubUiFps: Double
    public let uiFrameMs: PerfPercentileStatsDTO
    public let scrubUiFrameMs: PerfPercentileStatsDTO
    public let mouseToPresentMs: PerfPercentileStatsDTO
    public let videoDecodeMs: PerfPercentileStatsDTO
    public let playbackRateMeasured: Double?
    public let playbackWallSpanSec: Double
    public let playbackTimelineSpanSec: Double
    public let a11ySyncsTotal: UInt64
    public let a11ySyncsDuringScrub: UInt64
    public let uiaSyncsTotal: UInt64
    public let uiaSyncsDuringScrub: UInt64
    public let videoCacheHits: UInt64
    public let videoKeyframePreviews: UInt64
    public let videoExactDecodes: UInt64
    public let videoHwDecode: Bool?
    public let hwBackend: String?
    public let videoD3d11vaHw: Bool?

    enum CodingKeys: String, CodingKey {
        case elapsedWallSec = "elapsed_wall_sec"
        case framesPresented = "frames_presented"
        case effectiveUiFps = "effective_ui_fps"
        case activePlaybackUiFps = "active_playback_ui_fps"
        case scrubUiFps = "scrub_ui_fps"
        case uiFrameMs = "ui_frame_ms"
        case scrubUiFrameMs = "scrub_ui_frame_ms"
        case mouseToPresentMs = "mouse_to_present_ms"
        case videoDecodeMs = "video_decode_ms"
        case playbackRateMeasured = "playback_rate_measured"
        case playbackWallSpanSec = "playback_wall_span_sec"
        case playbackTimelineSpanSec = "playback_timeline_span_sec"
        case a11ySyncsTotal = "a11y_syncs_total"
        case a11ySyncsDuringScrub = "a11y_syncs_during_scrub"
        case uiaSyncsTotal = "uia_syncs_total"
        case uiaSyncsDuringScrub = "uia_syncs_during_scrub"
        case videoCacheHits = "video_cache_hits"
        case videoKeyframePreviews = "video_keyframe_previews"
        case videoExactDecodes = "video_exact_decodes"
        case videoHwDecode = "video_hw_decode"
        case hwBackend = "hw_backend"
        case videoD3d11vaHw = "video_d3d11va_hw"
    }
}

// MARK: - Theme, Locales & Lucide Vector Icons (`os_app_*`) DTOs

public struct RgbaColorDTO: Codable, Equatable, Sendable {
    public let r: Float
    public let g: Float
    public let b: Float
    public let a: Float

    public init(r: Float, g: Float, b: Float, a: Float = 1.0) {
        self.r = r
        self.g = g
        self.b = b
        self.a = a
    }
}

public struct ThemeTokensDTO: Codable, Equatable, Sendable {
    public let mode: String
    public let bg: RgbaColorDTO
    public let bgGlow: RgbaColorDTO
    public let surface: RgbaColorDTO
    public let surface1: RgbaColorDTO
    public let surface2: RgbaColorDTO
    public let surface3: RgbaColorDTO
    public let surfaceHi: RgbaColorDTO
    public let border: RgbaColorDTO
    public let borderSoft: RgbaColorDTO
    public let borderHi: RgbaColorDTO
    public let shellRule: RgbaColorDTO
    public let shellRuleSoft: RgbaColorDTO
    public let fg: RgbaColorDTO
    public let fg2: RgbaColorDTO
    public let fgEmphasis: RgbaColorDTO
    public let muted: RgbaColorDTO
    public let meta: RgbaColorDTO
    public let brand: RgbaColorDTO
    public let brandLo: RgbaColorDTO
    public let accentOn: RgbaColorDTO
    public let accentSoft: RgbaColorDTO
    public let accentBorder: RgbaColorDTO
    public let playhead: RgbaColorDTO
    public let zoom: RgbaColorDTO
    public let annotation: RgbaColorDTO
    public let speed: RgbaColorDTO
    public let danger: RgbaColorDTO
    public let dangerSoft: RgbaColorDTO
    public let warn: RgbaColorDTO
    public let warnSoft: RgbaColorDTO
    public let topbarH: Float
    public let railW: Float
    public let inspectorW: Float
    public let chatW: Float
    public let bottomH: Float
}

public struct LocaleBundleDTO: Codable, Equatable, Sendable {
    public let locale: String
    public let rtl: Bool
    public let localesRoot: String?
    public let strings: [String: String]
}

public enum LucideSvgShapeDTO: Codable, Equatable, Sendable {
    case path(String)
    case circle(cx: Float, cy: Float, r: Float)
    case rect(x: Float, y: Float, width: Float, height: Float, rx: Float)
    case line(x1: Float, y1: Float, x2: Float, y2: Float)
    case polyline([[Float]])
    case polygon([[Float]])

    private enum CodingKeys: String, CodingKey {
        case kind
        case data
    }

    private struct CircleData: Codable {
        let cx: Float
        let cy: Float
        let r: Float
    }

    private struct RectData: Codable {
        let x: Float
        let y: Float
        let width: Float
        let height: Float
        let rx: Float
    }

    private struct LineData: Codable {
        let x1: Float
        let y1: Float
        let x2: Float
        let y2: Float
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind)
        switch kind {
        case "path":
            self = .path(try c.decode(String.self, forKey: .data))
        case "circle":
            let d = try c.decode(CircleData.self, forKey: .data)
            self = .circle(cx: d.cx, cy: d.cy, r: d.r)
        case "rect":
            let d = try c.decode(RectData.self, forKey: .data)
            self = .rect(x: d.x, y: d.y, width: d.width, height: d.height, rx: d.rx)
        case "line":
            let d = try c.decode(LineData.self, forKey: .data)
            self = .line(x1: d.x1, y1: d.y1, x2: d.x2, y2: d.y2)
        case "polyline":
            self = .polyline(try c.decode([[Float]].self, forKey: .data))
        case "polygon":
            self = .polygon(try c.decode([[Float]].self, forKey: .data))
        default:
            throw DecodingError.dataCorruptedError(forKey: .kind, in: c, debugDescription: "Unknown Lucide SvgShape kind '\(kind)'")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .path(d):
            try c.encode("path", forKey: .kind)
            try c.encode(d, forKey: .data)
        case let .circle(cx, cy, r):
            try c.encode("circle", forKey: .kind)
            try c.encode(CircleData(cx: cx, cy: cy, r: r), forKey: .data)
        case let .rect(x, y, width, height, rx):
            try c.encode("rect", forKey: .kind)
            try c.encode(RectData(x: x, y: y, width: width, height: height, rx: rx), forKey: .data)
        case let .line(x1, y1, x2, y2):
            try c.encode("line", forKey: .kind)
            try c.encode(LineData(x1: x1, y1: y1, x2: x2, y2: y2), forKey: .data)
        case let .polyline(pts):
            try c.encode("polyline", forKey: .kind)
            try c.encode(pts, forKey: .data)
        case let .polygon(pts):
            try c.encode("polygon", forKey: .kind)
            try c.encode(pts, forKey: .data)
        }
    }
}

// MARK: - Studio & Style Presets (`os_app_presets_*`) DTOs

public struct StudioPresetSpecDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let label: String
    public let bgTab: String
    public let wallpaper: String
    public let paddingPct: Float
    public let roundnessPx: Float
    public let shadow: String
    public let frame: String
    public let ratio: String
}

public struct StylePresetAppearanceDTO: Codable, Equatable, Sendable {
    public var wallpaperValue: String
    public var wallpaperMotion: String
    public var bgBlurPct: Float
    public var aspectRatio: String
    public var frameStyle: String
    public var frameTheme: String
    public var shadowLevel: String
    public var paddingPct: Float
    public var roundnessPx: Float
    public var motionBlurPct: Float
    public var camPreset: String
    public var camShape: String
    public var camAnchor: String
    public var camSizePct: Float
    public var camBgMode: String
    public var camShadow: String
    public var cursorTheme: String
    public var cursorSize: Float
    public var cursorSmooth: Bool
    public var cursor3d: Bool
    public var clickBounce: Bool
    public var clickImpact: Bool

    public init(
        wallpaperValue: String = "/wallpapers/wallpaper11.jpg",
        wallpaperMotion: String = "None",
        bgBlurPct: Float = 0,
        aspectRatio: String = "16:9",
        frameStyle: String = "None",
        frameTheme: String = "Dark",
        shadowLevel: String = "Medium",
        paddingPct: Float = 45,
        roundnessPx: Float = 12,
        motionBlurPct: Float = 0,
        camPreset: String = "PictureInPicture",
        camShape: String = "Square",
        camAnchor: String = "BottomRight",
        camSizePct: Float = 24,
        camBgMode: String = "None",
        camShadow: String = "Medium",
        cursorTheme: String = "default",
        cursorSize: Float = 100,
        cursorSmooth: Bool = true,
        cursor3d: Bool = false,
        clickBounce: Bool = true,
        clickImpact: Bool = false
    ) {
        self.wallpaperValue = wallpaperValue
        self.wallpaperMotion = wallpaperMotion
        self.bgBlurPct = bgBlurPct
        self.aspectRatio = aspectRatio
        self.frameStyle = frameStyle
        self.frameTheme = frameTheme
        self.shadowLevel = shadowLevel
        self.paddingPct = paddingPct
        self.roundnessPx = roundnessPx
        self.motionBlurPct = motionBlurPct
        self.camPreset = camPreset
        self.camShape = camShape
        self.camAnchor = camAnchor
        self.camSizePct = camSizePct
        self.camBgMode = camBgMode
        self.camShadow = camShadow
        self.cursorTheme = cursorTheme
        self.cursorSize = cursorSize
        self.cursorSmooth = cursorSmooth
        self.cursor3d = cursor3d
        self.clickBounce = clickBounce
        self.clickImpact = clickImpact
    }
}

public struct StylePresetEntryDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let builtin: Bool
    public let defaultForNew: Bool
    public let appearance: StylePresetAppearanceDTO
}

// MARK: - Rebindable Shortcuts (`os_app_shortcuts_*`) DTOs

public enum ShortcutActionIdDTO: String, Codable, CaseIterable, Identifiable, Sendable {
    case toggleRecording
    case addZoom
    case addTrim
    case addSpeed
    case splitClip
    case addAnnotation
    case addAudio
    case recordVoiceover
    case duplicate
    case playPause
    case copy
    case paste

    public var id: String { rawValue }

    public var displayLabel: String {
        switch self {
        case .toggleRecording: return "Open App"
        case .addZoom: return "Add Zoom"
        case .addTrim: return "Add Trim"
        case .addSpeed: return "Add Speed"
        case .splitClip: return "Change Layout Here"
        case .addAnnotation: return "Add Annotation"
        case .addAudio: return "Add Audio Track"
        case .recordVoiceover: return "Record voice in Transcript"
        case .duplicate: return "Delete Selected"
        case .playPause: return "Play / Pause"
        case .copy: return "Copy Selected"
        case .paste: return "Paste"
        }
    }
}

public struct ShortcutBindingDTO: Codable, Equatable, Sendable {
    public var vk: UInt16
    public var ctrl: Bool
    public var shift: Bool
    public var alt: Bool

    public init(vk: UInt16, ctrl: Bool = false, shift: Bool = false, alt: Bool = false) {
        self.vk = vk
        self.ctrl = ctrl
        self.shift = shift
        self.alt = alt
    }

    public var keyLabel: String {
        switch vk {
        case 0x20: return "Space"
        case 0x25: return "Left"
        case 0x26: return "Up"
        case 0x27: return "Right"
        case 0x28: return "Down"
        case 0x08: return "Backspace"
        case 0x2E: return "Delete"
        case 0x0D: return "Return"
        case 0x1B: return "Esc"
        case 0x70...0x7B: return "F\(vk - 0x70 + 1)"
        case 0x30...0x39, 0x41...0x5A:
            if let scalar = UnicodeScalar(Int(vk)) {
                return String(Character(scalar))
            }
            return "Key"
        default:
            return String(format: "0x%02X", vk)
        }
    }

    /// Native macOS keycap string (`Cmd` / `Shift` / `Option`).
    public var macOSKeycap: String {
        var parts: [String] = []
        if ctrl { parts.append("Cmd") }
        if shift { parts.append("Shift") }
        if alt { parts.append("Option") }
        parts.append(keyLabel)
        return parts.joined(separator: " + ")
    }
}

public struct ShortcutMapDTO: Codable, Equatable, Sendable {
    public var bindings: [String: ShortcutBindingDTO]

    public init(bindings: [String: ShortcutBindingDTO] = [:]) {
        self.bindings = bindings
    }

    public func binding(for action: ShortcutActionIdDTO) -> ShortcutBindingDTO? {
        bindings[action.rawValue]
    }
}

// MARK: - Settings, STT Probe, Chat Sessions, Transcript, MCP, Recordings & Auto-Zoom DTOs

public struct NativeTtsAudioConfigDTO: Codable, Equatable, Sendable {
    public var ttsProvider: String
    public var ttsVoice: String
    public var whisperModel: String
    public var sttLanguage: String
    public var autoTranscribeImport: Bool
    public var voiceEnhanceEnabled: Bool
    public var muteRecording: Bool

    public init(
        ttsProvider: String = "fal",
        ttsVoice: String = "Kore",
        whisperModel: String = "Base",
        sttLanguage: String = "auto",
        autoTranscribeImport: Bool = false,
        voiceEnhanceEnabled: Bool = true,
        muteRecording: Bool = false
    ) {
        self.ttsProvider = ttsProvider
        self.ttsVoice = ttsVoice
        self.whisperModel = whisperModel
        self.sttLanguage = sttLanguage
        self.autoTranscribeImport = autoTranscribeImport
        self.voiceEnhanceEnabled = voiceEnhanceEnabled
        self.muteRecording = muteRecording
    }
}

public struct PersistedNativeSettingsDTO: Codable, Equatable, Sendable {
    public var llmConfig: LlmConfigDTO
    public var mcpSettings: McpSettingsDTO
    public var audioConfig: AudioConfigDTO
    public var ttsAudioConfig: NativeTtsAudioConfigDTO
    public var recordingsDir: String?
    public var recCountdownSec: UInt8

    public init(
        llmConfig: LlmConfigDTO = LlmConfigDTO(provider: "google", model: "gemini-3-flash-preview", allowAgentEdits: true),
        mcpSettings: McpSettingsDTO = McpSettingsDTO(),
        audioConfig: AudioConfigDTO = AudioConfigDTO(),
        ttsAudioConfig: NativeTtsAudioConfigDTO = NativeTtsAudioConfigDTO(),
        recordingsDir: String? = nil,
        recCountdownSec: UInt8 = 3
    ) {
        self.llmConfig = llmConfig
        self.mcpSettings = mcpSettings
        self.audioConfig = audioConfig
        self.ttsAudioConfig = ttsAudioConfig
        self.recordingsDir = recordingsDir
        self.recCountdownSec = recCountdownSec
    }
}

public struct SttProbeStatusDTO: Codable, Equatable, Sendable {
    public let serverBin: String?
    public let whisperModelPresent: Bool
    public let vadModelPresent: Bool
    public let ready: Bool
    public let summary: String
}

public struct ChatSessionMessageDTO: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var role: String
    public var content: String
    public var createdAt: String
    public var toolCallId: String?

    public init(
        id: String = UUID().uuidString,
        role: String,
        content: String,
        createdAt: String = ISO8601DateFormatter().string(from: Date()),
        toolCallId: String? = nil
    ) {
        self.id = id
        self.role = role
        self.content = content
        self.createdAt = createdAt
        self.toolCallId = toolCallId
    }
}

public struct ChatSessionRecordDTO: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var title: String
    public var updatedAt: String
    public var messages: [ChatSessionMessageDTO]
    public var harnessId: String?
    public var acpSessionId: String?
    public var modelId: String?
    public var uiEntries: [PersistedChatEntryDTO]?

    public init(
        id: String,
        title: String,
        updatedAt: String,
        messages: [ChatSessionMessageDTO] = [],
        harnessId: String? = nil,
        acpSessionId: String? = nil,
        modelId: String? = nil,
        uiEntries: [PersistedChatEntryDTO]? = nil
    ) {
        self.id = id
        self.title = title
        self.updatedAt = updatedAt
        self.messages = messages
        self.harnessId = harnessId
        self.acpSessionId = acpSessionId
        self.modelId = modelId
        self.uiEntries = uiEntries
    }
}

public struct ChatSessionStoreDTO: Codable, Equatable, Sendable {
    public var activeSessionId: String
    public var sessions: [ChatSessionRecordDTO]

    public init(activeSessionId: String, sessions: [ChatSessionRecordDTO]) {
        self.activeSessionId = activeSessionId
        self.sessions = sessions
    }
}

public struct ChatCompactResultDTO: Codable, Equatable, Sendable {
    public let reduced: Bool
    public let beforeTokens: Int
    public let afterTokens: Int
    public let store: ChatSessionStoreDTO
}

public struct TranscriptWordItemDTO: Codable, Equatable, Identifiable, Sendable {
    public var id: String { "\(assetId):\(wordId):\(Int(timelineStartSec * 1000))" }
    public let wordId: String
    public let segmentId: String
    public let assetId: String
    public let clipId: String?
    public let text: String
    public let startSec: Double
    public let endSec: Double
    public let timelineStartSec: Double
    public let timelineEndSec: Double
    public let trimmed: Bool
    public let edited: Bool
    public let isFiller: Bool
    public let isSynth: Bool
}

public struct McpRuntimeStatusDTO: Codable, Equatable, Sendable {
    public let running: Bool
    public let enabled: Bool
    public let allowEdits: Bool
    public let port: UInt16
    public let url: String
    public let token: String
    public let error: String?

    public init(
        running: Bool = false,
        enabled: Bool = false,
        allowEdits: Bool = false,
        port: UInt16 = 47821,
        url: String = "http://127.0.0.1:47821/mcp",
        token: String = "",
        error: String? = nil
    ) {
        self.running = running
        self.enabled = enabled
        self.allowEdits = allowEdits
        self.port = port
        self.url = url
        self.token = token
        self.error = error
    }
}

public struct RecordingFolderEntryDTO: Codable, Equatable, Identifiable, Sendable {
    public var id: String { path }
    public let path: String
    public let name: String
    public let sizeBytes: UInt64
    public let modifiedEpochSecs: UInt64
    public let isProject: Bool
}

/// A recorded take with its sidecars (cursor, camera, voice and system sound).
public struct ManagedRecordingDTO: Codable, Equatable, Identifiable, Sendable {
    public var id: String { primaryPath }
    public let primaryPath: String
    public let name: String
    public let sidecars: [String]
    public let totalSizeBytes: UInt64
    public let modifiedEpochSecs: UInt64
    public let inOpenProject: Bool
    /// Titles of the projects that use this take.
    public let usedBy: [String]
}

public struct ManagedRecordingsDTO: Codable, Equatable, Sendable {
    public var bundles: [ManagedRecordingDTO] = []
    public var corruptProjects: [String] = []
    public var error: String?

    public init() {}
}

/// A saved project, with the recordings that no other project uses.
public struct SavedProjectDTO: Codable, Equatable, Sendable {
    public let path: String
    public let projectId: String?
    public let title: String
    public let isCurrentlyOpen: Bool
    public let ownedRecordings: [String]
    public let ownedRecordingsBytes: UInt64
    public let sharedRecordingsCount: Int
}

public struct DiagnosticsSnapshotDTO: Codable, Equatable, Sendable {
    public var appVersion: String
    public var onnxReady: Bool
    public var captureHelperFound: String?
    public var ffmpegFound: String?
    public var mcpRunning: Bool
    public var mcpPort: UInt16
    public var mcpTokenPresent: Bool
    public var recordingsDir: String
    public var settingsDir: String
    public var llmProvider: String
    public var modelId: String
    public var allowAgentEdits: Bool
    public var ttsProviderIdx: Int
    public var ttsVoice: String
    public var sttLanguage: String
    public var recCountdownSec: UInt8
    public var projectTitle: String
    public var projectPath: String?
    public var clips: Int
    public var assets: Int
    public var zoomRanges: Int
    public var annotations: Int
    public var audioTracks: Int
    public var wallpaper: String
    public var captionsEnabled: Bool

    public init(
        appVersion: String = OpenScreenAppServices.appVersion,
        onnxReady: Bool = false,
        captureHelperFound: String? = "ScreenCaptureKit (in-process)",
        ffmpegFound: String? = nil,
        mcpRunning: Bool = false,
        mcpPort: UInt16 = 47821,
        mcpTokenPresent: Bool = false,
        recordingsDir: String = "",
        settingsDir: String = "",
        llmProvider: String = "google",
        modelId: String = "",
        allowAgentEdits: Bool = true,
        ttsProviderIdx: Int = 0,
        ttsVoice: String = "Kore",
        sttLanguage: String = "auto",
        recCountdownSec: UInt8 = 3,
        projectTitle: String = "",
        projectPath: String? = nil,
        clips: Int = 0,
        assets: Int = 0,
        zoomRanges: Int = 0,
        annotations: Int = 0,
        audioTracks: Int = 0,
        wallpaper: String = "",
        captionsEnabled: Bool = false
    ) {
        self.appVersion = appVersion
        self.onnxReady = onnxReady
        self.captureHelperFound = captureHelperFound
        self.ffmpegFound = ffmpegFound
        self.mcpRunning = mcpRunning
        self.mcpPort = mcpPort
        self.mcpTokenPresent = mcpTokenPresent
        self.recordingsDir = recordingsDir
        self.settingsDir = settingsDir
        self.llmProvider = llmProvider
        self.modelId = modelId
        self.allowAgentEdits = allowAgentEdits
        self.ttsProviderIdx = ttsProviderIdx
        self.ttsVoice = ttsVoice
        self.sttLanguage = sttLanguage
        self.recCountdownSec = recCountdownSec
        self.projectTitle = projectTitle
        self.projectPath = projectPath
        self.clips = clips
        self.assets = assets
        self.zoomRanges = zoomRanges
        self.annotations = annotations
        self.audioTracks = audioTracks
        self.wallpaper = wallpaper
        self.captionsEnabled = captionsEnabled
    }
}

public struct PlannedZoomFocusDTO: Codable, Equatable, Sendable {
    public let cx: Double
    public let cy: Double
}

public struct PlannedZoomRegionDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let startMs: Double
    public let endMs: Double
    public let clipId: String?
    public let depth: UInt8
    public let focus: PlannedZoomFocusDTO
    public let focusMode: String?
    public let customScale: Double?
    public let source: String?
    public let hideCursor: Bool?
}

public struct ResolvedCursorSpriteDTO: Codable, Equatable, Sendable {
    public let state: String
    public let path: String
    public let hotspotX: Float
    public let hotspotY: Float
    public let sculpt: String?
    public let glass: String?

    public init(
        state: String,
        path: String,
        hotspotX: Float,
        hotspotY: Float,
        sculpt: String? = nil,
        glass: String? = nil
    ) {
        self.state = state
        self.path = path
        self.hotspotX = hotspotX
        self.hotspotY = hotspotY
        self.sculpt = sculpt
        self.glass = glass
    }
}

public struct CursorThemeCatalogEntryDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let label: String
    public let sprites: [ResolvedCursorSpriteDTO]

    public init(id: String, label: String, sprites: [ResolvedCursorSpriteDTO]) {
        self.id = id
        self.label = label
        self.sprites = sprites
    }
}

// MARK: - Canonical UI Catalogs Snapshot (`os_app_ui_catalogs_json`) DTOs

public struct GradientPresetSpecDTO: Codable, Equatable, Sendable {
    public let css: String
    public let startRgb: UInt32
    public let endRgb: UInt32
    public let angleDeg: Float
}

public struct ColorPresetDTO: Codable, Equatable, Sendable {
    public let hex: String
    public let rgb: UInt32
}

public struct ShadowLevelsDTO: Codable, Equatable, Sendable {
    public let none: Double
    public let light: Double
    public let medium: Double
    public let strong: Double
}

public struct StyleRangesDTO: Codable, Equatable, Sendable {
    public let screenPaddingPctMin: UInt32
    public let screenPaddingPctMax: UInt32
    public let screenPaddingPctDefault: UInt32
    public let screenRoundnessPxMin: UInt32
    public let screenRoundnessPxMax: UInt32
    public let screenRoundnessPxDefault: UInt32
    public let camSizePctMin: UInt32
    public let camSizePctMax: UInt32
    public let camSizePctDefault: UInt32
    public let camRoundnessPctMin: UInt32
    public let camRoundnessPctMax: UInt32
    public let camRoundnessDefaultSquare: Double
    public let camRoundnessDefaultRectangle: Double
    public let camCropMinSide: Double
    public let cursorSizeMin: Double
    public let cursorSizeMax: Double
    public let cursorSizeDefault: Double
}

public struct CatalogLanguageDTO: Codable, Equatable, Sendable {
    public let code: String
    public let label: String
}

public struct CaptionAnchorSpecDTO: Codable, Equatable, Sendable {
    public let anchorV: String
    public let anchorH: String
    public let enLabel: String
    public let frLabel: String
}

public struct CaptionCatalogDTO: Codable, Equatable, Sendable {
    public let textColors: [String]
    public let plateColors: [String]
    public let fontFamilies: [String]
    public let languages: [CatalogLanguageDTO]
    public let anchors: [CaptionAnchorSpecDTO]
}

public struct FalMediaModelSpecDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let label: String
    public let hint: String
}

public struct UiCatalogsDTO: Codable, Equatable, Sendable {
    public let wallpaperOrder: [UInt8]
    public let gradients: [GradientPresetSpecDTO]
    public let solidColors: [ColorPresetDTO]
    public let colorFieldPresets: [ColorPresetDTO]
    public let aspectPresets: [String]
    public let annotationColors: [String]
    public let webcamBgColors: [String]
    public let shadowLevels: ShadowLevelsDTO
    public let ranges: StyleRangesDTO
    public let captionCatalog: CaptionCatalogDTO
    public let falVoiceModels: [FalMediaModelSpecDTO]
    public let falLipSyncModels: [FalMediaModelSpecDTO]
}

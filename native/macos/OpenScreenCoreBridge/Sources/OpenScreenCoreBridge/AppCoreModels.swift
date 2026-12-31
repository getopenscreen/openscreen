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
    public var loudnessPreset: String?
    public var lutPreset: String?
    public var lutCustomPath: String?
    public var lutIntensity: Float

    enum CodingKeys: String, CodingKey {
        case wallpaperValue, wallpaperMotion, bgBlurPct, aspectRatio
        case frameStyle, frameTheme, shadowLevel, paddingPct, roundnessPx, motionBlurPct
        case camPreset, camShape, camAnchor, camSizePct, camBgMode, camShadow
        case cursorTheme, cursorSize, cursorSmooth, cursor3d, clickBounce, clickImpact
        case loudnessPreset
        case lutPreset, lutCustomPath, lutIntensity
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        wallpaperValue = try c.decode(String.self, forKey: .wallpaperValue)
        wallpaperMotion = try c.decode(String.self, forKey: .wallpaperMotion)
        bgBlurPct = try c.decode(Float.self, forKey: .bgBlurPct)
        aspectRatio = try c.decode(String.self, forKey: .aspectRatio)
        frameStyle = try c.decode(String.self, forKey: .frameStyle)
        frameTheme = try c.decode(String.self, forKey: .frameTheme)
        shadowLevel = try c.decode(String.self, forKey: .shadowLevel)
        paddingPct = try c.decode(Float.self, forKey: .paddingPct)
        roundnessPx = try c.decode(Float.self, forKey: .roundnessPx)
        motionBlurPct = try c.decode(Float.self, forKey: .motionBlurPct)
        camPreset = try c.decode(String.self, forKey: .camPreset)
        camShape = try c.decode(String.self, forKey: .camShape)
        camAnchor = try c.decode(String.self, forKey: .camAnchor)
        camSizePct = try c.decode(Float.self, forKey: .camSizePct)
        camBgMode = try c.decode(String.self, forKey: .camBgMode)
        camShadow = try c.decode(String.self, forKey: .camShadow)
        cursorTheme = try c.decode(String.self, forKey: .cursorTheme)
        cursorSize = try c.decode(Float.self, forKey: .cursorSize)
        cursorSmooth = try c.decode(Bool.self, forKey: .cursorSmooth)
        cursor3d = try c.decode(Bool.self, forKey: .cursor3d)
        clickBounce = try c.decode(Bool.self, forKey: .clickBounce)
        clickImpact = try c.decodeIfPresent(Bool.self, forKey: .clickImpact) ?? false
        loudnessPreset = try c.decodeIfPresent(String.self, forKey: .loudnessPreset)
        lutPreset = try c.decodeIfPresent(String.self, forKey: .lutPreset)
        lutCustomPath = try c.decodeIfPresent(String.self, forKey: .lutCustomPath)
        lutIntensity = try c.decodeIfPresent(Float.self, forKey: .lutIntensity) ?? 1.0
    }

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
        clickImpact: Bool = false,
        loudnessPreset: String? = nil,
        lutPreset: String? = nil,
        lutCustomPath: String? = nil,
        lutIntensity: Float = 1.0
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
        self.loudnessPreset = loudnessPreset
        self.lutPreset = lutPreset
        self.lutCustomPath = lutCustomPath
        self.lutIntensity = lutIntensity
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
    case startRecording
    case pauseResumeRecording
    case stopRecording
    case addMarker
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

    public static let globalActions: [ShortcutActionIdDTO] = [
        .startRecording,
        .pauseResumeRecording,
        .stopRecording,
        .addMarker,
        .toggleRecording,
    ]

    public static let editorActions: [ShortcutActionIdDTO] = [
        .addZoom,
        .addTrim,
        .addSpeed,
        .splitClip,
        .addAnnotation,
        .addAudio,
        .recordVoiceover,
        .duplicate,
        .playPause,
        .copy,
        .paste,
    ]

    public var isGlobal: Bool {
        switch self {
        case .toggleRecording, .startRecording, .pauseResumeRecording, .stopRecording, .addMarker:
            return true
        default:
            return false
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        switch raw {
        case "toggleRecording", "openApp", "toggleHud":
            self = .toggleRecording
        case "startRecording":
            self = .startRecording
        case "pauseResumeRecording", "pauseRecording", "resumeRecording":
            self = .pauseResumeRecording
        case "stopRecording":
            self = .stopRecording
        case "addMarker":
            self = .addMarker
        case "addZoom":
            self = .addZoom
        case "addTrim":
            self = .addTrim
        case "addSpeed":
            self = .addSpeed
        case "changeLayout", "splitClip", "addCameraFullscreen":
            self = .splitClip
        case "addAnnotation":
            self = .addAnnotation
        case "addAudio":
            self = .addAudio
        case "recordVoiceover":
            self = .recordVoiceover
        case "duplicate":
            self = .duplicate
        case "playPause":
            self = .playPause
        case "copy":
            self = .copy
        case "paste":
            self = .paste
        default:
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Unknown ShortcutActionIdDTO value '\(raw)'"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .splitClip:
            try container.encode("changeLayout")
        default:
            try container.encode(rawValue)
        }
    }

    public var displayLabel: String {
        switch self {
        case .toggleRecording: return "Toggle HUD / Open App"
        case .startRecording: return "Start Recording"
        case .pauseResumeRecording: return "Pause / Resume Recording"
        case .stopRecording: return "Stop Recording"
        case .addMarker: return "Add Recording Marker"
        case .addZoom: return "Add Zoom"
        case .addTrim: return "Add Trim"
        case .addSpeed: return "Add Speed"
        case .splitClip: return "Change Layout Here"
        case .addAnnotation: return "Add Annotation"
        case .addAudio: return "Add Audio Track"
        case .recordVoiceover: return "Record voice in Transcript"
        case .duplicate: return "Duplicate Selected"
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

    /// Global hotkeys (PR #1809) MUST carry at least one modifier (Cmd/Ctrl, Option/Alt,
    /// or Shift) OR be a function key (`F1..F24`), so bare letters cannot hijack OS typing.
    public var isValidGlobalBinding: Bool {
        if vk == 0 || [0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5].contains(vk) {
            return false
        }
        let isFunctionKey = (0x70...0x87).contains(vk)
        return ctrl || shift || alt || isFunctionKey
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
        case 0x70...0x87: return "F\(vk - 0x70 + 1)"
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
        if action == .splitClip {
            return bindings["changeLayout"] ?? bindings["splitClip"]
        }
        return bindings[action.rawValue]
    }
}

public enum ShortcutRebindErrorDTO: Codable, Equatable, Sendable {
    case modifierRequiredForGlobal
    case unsafeGlobalSwap(conflictingAction: ShortcutActionIdDTO)
    case fixedConflict(label: String)

    private enum CodingKeys: String, CodingKey {
        case kind
        case conflictingAction
        case label
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind)
        switch kind {
        case "modifierRequiredForGlobal":
            self = .modifierRequiredForGlobal
        case "unsafeGlobalSwap":
            self = .unsafeGlobalSwap(
                conflictingAction: try c.decode(ShortcutActionIdDTO.self, forKey: .conflictingAction)
            )
        case "fixedConflict":
            self = .fixedConflict(label: try c.decode(String.self, forKey: .label))
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .kind,
                in: c,
                debugDescription: "Unknown ShortcutRebindErrorDTO kind '\(kind)'"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .modifierRequiredForGlobal:
            try c.encode("modifierRequiredForGlobal", forKey: .kind)
        case let .unsafeGlobalSwap(conflictingAction):
            try c.encode("unsafeGlobalSwap", forKey: .kind)
            try c.encode(conflictingAction, forKey: .conflictingAction)
        case let .fixedConflict(label):
            try c.encode("fixedConflict", forKey: .kind)
            try c.encode(label, forKey: .label)
        }
    }
}

public struct ShortcutValidateRebindResultDTO: Codable, Equatable, Sendable {
    public let ok: Bool
    public let swapped: ShortcutActionIdDTO?
    public let map: ShortcutMapDTO?
    public let error: ShortcutRebindErrorDTO?

    public init(
        ok: Bool,
        swapped: ShortcutActionIdDTO? = nil,
        map: ShortcutMapDTO? = nil,
        error: ShortcutRebindErrorDTO? = nil
    ) {
        self.ok = ok
        self.swapped = swapped
        self.map = map
        self.error = error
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

public struct RecordingPrefsDTO: Codable, Equatable, Sendable {
    public var systemAudio: Bool
    public var micEnabled: Bool
    public var cameraEnabled: Bool
    public var micDeviceId: String?
    public var camDeviceId: String?
    public var cameraQuality: String
    public var editableCursor: Bool
    public var autoZoom: Bool
    public var hideDesktopIcons: Bool
    public var keystrokeOverlayEnabled: Bool
    public var countdownSec: UInt8
    public var recordingsDir: String?
    public var uiLocale: String?

    public init(
        systemAudio: Bool = false,
        micEnabled: Bool = false,
        cameraEnabled: Bool = false,
        micDeviceId: String? = nil,
        camDeviceId: String? = nil,
        cameraQuality: String = "2160p",
        editableCursor: Bool = true,
        autoZoom: Bool = true,
        hideDesktopIcons: Bool = false,
        keystrokeOverlayEnabled: Bool = false,
        countdownSec: UInt8 = 0,
        recordingsDir: String? = nil,
        uiLocale: String? = nil
    ) {
        self.systemAudio = systemAudio
        self.micEnabled = micEnabled
        self.cameraEnabled = cameraEnabled
        self.micDeviceId = micDeviceId
        self.camDeviceId = camDeviceId
        self.cameraQuality = cameraQuality
        self.editableCursor = editableCursor
        self.autoZoom = autoZoom
        self.hideDesktopIcons = hideDesktopIcons
        self.keystrokeOverlayEnabled = keystrokeOverlayEnabled
        self.countdownSec = countdownSec
        self.recordingsDir = recordingsDir
        self.uiLocale = uiLocale
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.systemAudio = try c.decodeIfPresent(Bool.self, forKey: .systemAudio) ?? false
        self.micEnabled = try c.decodeIfPresent(Bool.self, forKey: .micEnabled) ?? false
        self.cameraEnabled = try c.decodeIfPresent(Bool.self, forKey: .cameraEnabled) ?? false
        self.micDeviceId = try c.decodeIfPresent(String.self, forKey: .micDeviceId)
        self.camDeviceId = try c.decodeIfPresent(String.self, forKey: .camDeviceId)
        self.cameraQuality = try c.decodeIfPresent(String.self, forKey: .cameraQuality) ?? "2160p"
        self.editableCursor = try c.decodeIfPresent(Bool.self, forKey: .editableCursor) ?? true
        self.autoZoom = try c.decodeIfPresent(Bool.self, forKey: .autoZoom) ?? true
        self.hideDesktopIcons = try c.decodeIfPresent(Bool.self, forKey: .hideDesktopIcons) ?? false
        self.keystrokeOverlayEnabled = try c.decodeIfPresent(Bool.self, forKey: .keystrokeOverlayEnabled) ?? false
        self.countdownSec = try c.decodeIfPresent(UInt8.self, forKey: .countdownSec) ?? 0
        self.recordingsDir = try c.decodeIfPresent(String.self, forKey: .recordingsDir)
        self.uiLocale = try c.decodeIfPresent(String.self, forKey: .uiLocale)
    }
}

public struct PersistedNativeSettingsDTO: Codable, Equatable, Sendable {
    public var llmConfig: LlmConfigDTO
    public var mcpSettings: McpSettingsDTO
    public var audioConfig: AudioConfigDTO
    public var ttsAudioConfig: NativeTtsAudioConfigDTO
    public var recordingsDir: String?
    public var recCountdownSec: UInt8
    public var recordingPrefs: RecordingPrefsDTO
    public var successfulExports: UInt32
    public var starPromptDismissed: Bool
    public var transportClock: TransportClockModeDTO
    public var exportCredit: Bool

    public init(
        llmConfig: LlmConfigDTO = LlmConfigDTO(provider: "google", model: "gemini-3-flash-preview", allowAgentEdits: true),
        mcpSettings: McpSettingsDTO = McpSettingsDTO(),
        audioConfig: AudioConfigDTO = AudioConfigDTO(),
        ttsAudioConfig: NativeTtsAudioConfigDTO = NativeTtsAudioConfigDTO(),
        recordingsDir: String? = nil,
        recCountdownSec: UInt8 = 3,
        recordingPrefs: RecordingPrefsDTO = RecordingPrefsDTO(),
        successfulExports: UInt32 = 0,
        starPromptDismissed: Bool = false,
        transportClock: TransportClockModeDTO = .timeline,
        exportCredit: Bool = false
    ) {
        self.llmConfig = llmConfig
        self.mcpSettings = mcpSettings
        self.audioConfig = audioConfig
        self.ttsAudioConfig = ttsAudioConfig
        self.recordingsDir = recordingsDir
        self.recCountdownSec = recCountdownSec
        self.recordingPrefs = recordingPrefs
        self.successfulExports = successfulExports
        self.starPromptDismissed = starPromptDismissed
        self.transportClock = transportClock
        self.exportCredit = exportCredit
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.llmConfig = try c.decodeIfPresent(LlmConfigDTO.self, forKey: .llmConfig)
            ?? LlmConfigDTO(provider: "google", model: "gemini-3-flash-preview", allowAgentEdits: true)
        self.mcpSettings = try c.decodeIfPresent(McpSettingsDTO.self, forKey: .mcpSettings) ?? McpSettingsDTO()
        self.audioConfig = try c.decodeIfPresent(AudioConfigDTO.self, forKey: .audioConfig) ?? AudioConfigDTO()
        self.ttsAudioConfig = try c.decodeIfPresent(NativeTtsAudioConfigDTO.self, forKey: .ttsAudioConfig) ?? NativeTtsAudioConfigDTO()
        self.recordingsDir = try c.decodeIfPresent(String.self, forKey: .recordingsDir)
        self.recCountdownSec = try c.decodeIfPresent(UInt8.self, forKey: .recCountdownSec) ?? 0
        self.recordingPrefs = try c.decodeIfPresent(RecordingPrefsDTO.self, forKey: .recordingPrefs) ?? RecordingPrefsDTO()
        self.successfulExports = try c.decodeIfPresent(UInt32.self, forKey: .successfulExports) ?? 0
        self.starPromptDismissed = try c.decodeIfPresent(Bool.self, forKey: .starPromptDismissed) ?? false
        self.transportClock = try c.decodeIfPresent(TransportClockModeDTO.self, forKey: .transportClock) ?? .timeline
        self.exportCredit = try c.decodeIfPresent(Bool.self, forKey: .exportCredit) ?? false
    }
}

public struct AecReportDTO: Codable, Equatable, Sendable {
    public let estimatedDelayMs: Double
    public let clockDriftPpm: Double
    public let erleDb: Double
    public let wallMs: UInt64
    public let bypassed: Bool
}

public struct AecDocStatusDTO: Codable, Equatable, Sendable {
    public let ready: Bool
    public let computing: Bool
    public let anyApplicable: Bool
    public let lastReport: AecReportDTO?
    public let lastError: String?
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

// MARK: - Chantier D SSOT DTOs (#1820, #1632, #1575, #1809, #1633)

public struct HudWindowRectDTO: Codable, Equatable, Sendable {
    public let x: Float
    public let y: Float
    public let width: Float
    public let height: Float

    public init(x: Float, y: Float, width: Float, height: Float) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }
}

public struct MarqueeRingSampleDTO: Codable, Equatable, Sendable {
    public let sweepTurns: Float
    public let sweepRadians: Float
    public let opacity: Float
    public let borderPx: Float
    public let cornerRadiusPx: Float
    public let finished: Bool

    public init(
        sweepTurns: Float,
        sweepRadians: Float,
        opacity: Float,
        borderPx: Float = 6.0,
        cornerRadiusPx: Float = 24.0,
        finished: Bool = false
    ) {
        self.sweepTurns = sweepTurns
        self.sweepRadians = sweepRadians
        self.opacity = opacity
        self.borderPx = borderPx
        self.cornerRadiusPx = cornerRadiusPx
        self.finished = finished
    }
}

public typealias MarqueeRingSample = MarqueeRingSampleDTO

public struct SidecarMarkerEntryDTO: Codable, Equatable, Sendable {
    public var id: String?
    public var tMs: Double
    public var label: String?
    public var color: String?

    public init(id: String? = nil, tMs: Double, label: String? = nil, color: String? = nil) {
        self.id = id
        self.tMs = tMs
        self.label = label
        self.color = color
    }
}

public struct ProjectedTimelineMarkerDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let assetId: String
    public let clipId: String
    public let tMs: Double
    public let rawSec: Double
    public let label: String?
    public let color: String?
    public let formattedTime: String

    public init(
        id: String,
        assetId: String,
        clipId: String,
        tMs: Double,
        rawSec: Double,
        label: String? = nil,
        color: String? = nil,
        formattedTime: String
    ) {
        self.id = id
        self.assetId = assetId
        self.clipId = clipId
        self.tMs = tMs
        self.rawSec = rawSec
        self.label = label
        self.color = color
        self.formattedTime = formattedTime
    }
}

public typealias ProjectedTimelineMarker = ProjectedTimelineMarkerDTO

public enum KeystrokeModifiers {
    public static let ctrl: UInt8 = 1 << 0
    public static let shift: UInt8 = 1 << 1
    public static let alt: UInt8 = 1 << 2
    public static let meta: UInt8 = 1 << 3
}

public struct KeystrokeEventDTO: Codable, Equatable, Sendable {
    public let tMs: UInt64
    public let durationMs: UInt64
    public let vk: UInt16
    public let modifiers: UInt8
    public let label: String

    public init(
        tMs: UInt64,
        durationMs: UInt64 = 1_300,
        vk: UInt16,
        modifiers: UInt8,
        label: String
    ) {
        self.tMs = tMs
        self.durationMs = durationMs
        self.vk = vk
        self.modifiers = modifiers
        self.label = label
    }
}

public struct KeystrokeTrackDTO: Codable, Equatable, Sendable {
    public var version: UInt32
    public var platform: String
    public var events: [KeystrokeEventDTO]

    public init(version: UInt32 = 1, platform: String = "macos", events: [KeystrokeEventDTO] = []) {
        self.version = version
        self.platform = platform
        self.events = events
    }
}

public enum KeystrokePositionDTO: String, Codable, CaseIterable, Identifiable, Equatable, Sendable {
    case bottomCenter = "bottom-center"
    case bottomLeft = "bottom-left"
    case bottomRight = "bottom-right"
    case topCenter = "top-center"
    case topLeft = "top-left"
    case topRight = "top-right"

    public var id: String { rawValue }
}

public enum KeystrokeSizeDTO: String, Codable, CaseIterable, Identifiable, Equatable, Sendable {
    case small
    case medium
    case large

    public var id: String { rawValue }
}

public enum KeystrokeThemeDTO: String, Codable, CaseIterable, Identifiable, Equatable, Sendable {
    case dark
    case light
    case glass

    public var id: String { rawValue }
}

public struct KeystrokeOverlaySettingsDTO: Codable, Equatable, Sendable {
    public var showKeystrokes: Bool
    public var position: KeystrokePositionDTO
    public var size: KeystrokeSizeDTO
    public var theme: KeystrokeThemeDTO

    public init(
        showKeystrokes: Bool = false,
        position: KeystrokePositionDTO = .bottomCenter,
        size: KeystrokeSizeDTO = .medium,
        theme: KeystrokeThemeDTO = .dark
    ) {
        self.showKeystrokes = showKeystrokes
        self.position = position
        self.size = size
        self.theme = theme
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.showKeystrokes = try c.decodeIfPresent(Bool.self, forKey: .showKeystrokes) ?? false
        self.position = try c.decodeIfPresent(KeystrokePositionDTO.self, forKey: .position) ?? .bottomCenter
        self.size = try c.decodeIfPresent(KeystrokeSizeDTO.self, forKey: .size) ?? .medium
        self.theme = try c.decodeIfPresent(KeystrokeThemeDTO.self, forKey: .theme) ?? .dark
    }
}

public typealias KeystrokeOverlaySettings = KeystrokeOverlaySettingsDTO

public enum HotkeyNoticeKindDTO: Codable, Equatable, Sendable {
    case started
    case paused
    case resumed
    case stopped
    case markerAdded(count: Int)
    case selectSource
    case toggleHud

    private enum CodingKeys: String, CodingKey {
        case kind
        case count
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind)
        switch kind {
        case "started": self = .started
        case "paused": self = .paused
        case "resumed": self = .resumed
        case "stopped": self = .stopped
        case "markerAdded": self = .markerAdded(count: try c.decode(Int.self, forKey: .count))
        case "selectSource": self = .selectSource
        case "toggleHud": self = .toggleHud
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .kind,
                in: c,
                debugDescription: "Unknown HotkeyNoticeKindDTO kind '\(kind)'"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .started:
            try c.encode("started", forKey: .kind)
        case .paused:
            try c.encode("paused", forKey: .kind)
        case .resumed:
            try c.encode("resumed", forKey: .kind)
        case .stopped:
            try c.encode("stopped", forKey: .kind)
        case let .markerAdded(count):
            try c.encode("markerAdded", forKey: .kind)
            try c.encode(count, forKey: .count)
        case .selectSource:
            try c.encode("selectSource", forKey: .kind)
        case .toggleHud:
            try c.encode("toggleHud", forKey: .kind)
        }
    }
}

public struct HotkeyNoticePayloadDTO: Codable, Equatable, Sendable {
    public let kind: HotkeyNoticeKindDTO
    public let message: String
    public let shortcutLabel: String?
    public let durationMs: UInt64
    public let accent: String

    public init(
        kind: HotkeyNoticeKindDTO,
        message: String,
        shortcutLabel: String? = nil,
        durationMs: UInt64 = 1_800,
        accent: String = "mint"
    ) {
        self.kind = kind
        self.message = message
        self.shortcutLabel = shortcutLabel
        self.durationMs = durationMs
        self.accent = accent
    }
}

public typealias HotkeyNoticePayload = HotkeyNoticePayloadDTO

// MARK: - Zero-Server Sharing Engine (`os_app_share_*`) DTOs

public enum OpenScreenShareVaultKeys {
    public static let driveAccessToken = "openscreen.share.google.drive.access_token"
    public static let driveRefreshToken = "openscreen.share.google.drive.refresh_token"
    public static let driveExpiresAt = "openscreen.share.google.drive.expires_at"
    public static let driveScopes = "openscreen.share.google.drive.scopes"

    public static let youtubeAccessToken = "openscreen.share.google.youtube.access_token"
    public static let youtubeRefreshToken = "openscreen.share.google.youtube.refresh_token"
    public static let youtubeExpiresAt = "openscreen.share.google.youtube.expires_at"
    public static let youtubeScopes = "openscreen.share.google.youtube.scopes"

    public static let legacyAccessToken = "openscreen.share.google.access_token"
    public static let legacyRefreshToken = "openscreen.share.google.refresh_token"
    public static let legacyExpiresAt = "openscreen.share.google.expires_at"
    public static let legacyScopes = "openscreen.share.google.scopes"

    public static let all: [String] = [
        driveAccessToken,
        driveRefreshToken,
        driveExpiresAt,
        driveScopes,
        youtubeAccessToken,
        youtubeRefreshToken,
        youtubeExpiresAt,
        youtubeScopes,
        legacyAccessToken,
        legacyRefreshToken,
        legacyExpiresAt,
        legacyScopes,
    ]
}

public enum ShareProviderDTO: String, Codable, CaseIterable, Identifiable, Equatable, Sendable {
    case googleDrive = "google-drive"
    case youtubeUnlisted = "youtube-unlisted"

    public var id: String { rawValue }
}

public struct ShareStatusDTO: Codable, Equatable, Sendable {
    public let youtubeEnabled: Bool
    public let oauthClientConfigured: Bool
    public let driveConnected: Bool
    public let youtubeConnected: Bool
    public let googleConnected: Bool
    public let missingOAuthMessageEn: String
    public let missingOAuthMessageFr: String

    public init(
        youtubeEnabled: Bool = false,
        oauthClientConfigured: Bool = false,
        driveConnected: Bool = false,
        youtubeConnected: Bool = false,
        googleConnected: Bool = false,
        missingOAuthMessageEn: String = "",
        missingOAuthMessageFr: String = ""
    ) {
        self.youtubeEnabled = youtubeEnabled
        self.oauthClientConfigured = oauthClientConfigured
        self.driveConnected = driveConnected
        self.youtubeConnected = youtubeConnected
        self.googleConnected = googleConnected
        self.missingOAuthMessageEn = missingOAuthMessageEn
        self.missingOAuthMessageFr = missingOAuthMessageFr
    }
}

public struct ShareOutcomeDTO: Codable, Equatable, Sendable {
    public let provider: ShareProviderDTO
    public let url: String
    public let remoteId: String
    public let title: String
    public let bytes: UInt64
    public let createdAt: String

    public init(
        provider: ShareProviderDTO,
        url: String,
        remoteId: String,
        title: String,
        bytes: UInt64,
        createdAt: String
    ) {
        self.provider = provider
        self.url = url
        self.remoteId = remoteId
        self.title = title
        self.bytes = bytes
        self.createdAt = createdAt
    }
}

public struct ShareHistoryEntryDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let provider: ShareProviderDTO
    public let title: String
    public let url: String
    public let remoteId: String
    public let bytes: UInt64
    public let createdAt: String

    public init(
        id: String,
        provider: ShareProviderDTO,
        title: String,
        url: String,
        remoteId: String,
        bytes: UInt64,
        createdAt: String
    ) {
        self.id = id
        self.provider = provider
        self.title = title
        self.url = url
        self.remoteId = remoteId
        self.bytes = bytes
        self.createdAt = createdAt
    }
}

public struct ShareRevokeResultDTO: Codable, Equatable, Sendable {
    public let revokedTokensCount: Int
    public let deletedVaultKeys: [String]

    public init(revokedTokensCount: Int = 0, deletedVaultKeys: [String] = []) {
        self.revokedTokensCount = revokedTokensCount
        self.deletedVaultKeys = deletedVaultKeys
    }
}

public struct ShareJobRequestDTO: Codable, Equatable, Sendable {
    public let provider: ShareProviderDTO
    public let filePath: String
    public let title: String
    public let description: String

    public init(
        provider: ShareProviderDTO,
        filePath: String,
        title: String,
        description: String = ""
    ) {
        self.provider = provider
        self.filePath = filePath
        self.title = title
        self.description = description
    }
}

public enum ShareJobPhaseDTO: String, Codable, Equatable, Sendable {
    case authorizing
    case initiating
    case uploading
    case finalizing
    case done
    case error
}

public struct ShareJobSnapshotDTO: Codable, Equatable, Sendable {
    public let phase: ShareJobPhaseDTO
    public let uploadedBytes: UInt64
    public let totalBytes: UInt64
    public let outcome: ShareOutcomeDTO?
    public let error: String?
    public let oauthMissing: Bool?
    public let updatedVault: [String: String]
    public let deletedVaultKeys: [String]

    public init(
        phase: ShareJobPhaseDTO,
        uploadedBytes: UInt64 = 0,
        totalBytes: UInt64 = 0,
        outcome: ShareOutcomeDTO? = nil,
        error: String? = nil,
        oauthMissing: Bool? = nil,
        updatedVault: [String: String] = [:],
        deletedVaultKeys: [String] = []
    ) {
        self.phase = phase
        self.uploadedBytes = uploadedBytes
        self.totalBytes = totalBytes
        self.outcome = outcome
        self.error = error
        self.oauthMissing = oauthMissing
        self.updatedVault = updatedVault
        self.deletedVaultKeys = deletedVaultKeys
    }
}

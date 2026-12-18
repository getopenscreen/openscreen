import Foundation
import OpenScreenCoreBridge
import SwiftUI

// MARK: - Editor Mode, Theme & Inspector Facets

public enum EditorMode: String, CaseIterable, Codable, Sendable {
    case media
    case edit
    case rec
}

public enum AppThemeMode: String, CaseIterable, Codable, Sendable {
    case dark
    case light
    case system
}

/// Exact design palette matching `design/tokens/v4.css`.
public struct OpenScreenThemeTokens: Sendable {
    public let isDark: Bool
    public let bg: Color
    public let surface: Color
    public let surface1: Color
    public let surface2: Color
    public let border: Color
    public let fg: Color
    public let fgEmphasis: Color
    public let muted: Color
    public let brand: Color
    public let accentOn: Color
    public let playhead: Color
    public let zoomLane: Color
    public let annotationLane: Color
    public let speedLane: Color
    public let audioLane: Color
    public let danger: Color

    public static func resolved(for mode: AppThemeMode, systemIsDark: Bool = true) -> OpenScreenThemeTokens {
        let dark: Bool
        switch mode {
        case .dark: dark = true
        case .light: dark = false
        case .system: dark = systemIsDark
        }
        return dark ? .dark : .light
    }

    public static let dark = OpenScreenThemeTokens(
        isDark: true,
        bg: Color(red: 0x0a / 255.0, green: 0x0d / 255.0, blue: 0x12 / 255.0),
        surface: Color(red: 0x14 / 255.0, green: 0x18 / 255.0, blue: 0x1f / 255.0),
        surface1: Color(red: 0x19 / 255.0, green: 0x1d / 255.0, blue: 0x26 / 255.0),
        surface2: Color(red: 0x1c / 255.0, green: 0x20 / 255.0, blue: 0x29 / 255.0),
        border: Color(red: 0x25 / 255.0, green: 0x2a / 255.0, blue: 0x35 / 255.0),
        fg: Color(red: 0xe6 / 255.0, green: 0xe9 / 255.0, blue: 0xef / 255.0),
        fgEmphasis: .white,
        muted: Color(red: 0x8b / 255.0, green: 0x95 / 255.0, blue: 0xa3 / 255.0),
        brand: Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0),
        accentOn: Color(red: 0x0a / 255.0, green: 0x0d / 255.0, blue: 0x12 / 255.0),
        playhead: Color(red: 0x6c / 255.0, green: 0x55 / 255.0, blue: 0xff / 255.0),
        zoomLane: Color(red: 0x3b / 255.0, green: 0x82 / 255.0, blue: 0xf6 / 255.0),
        annotationLane: Color(red: 0xea / 255.0, green: 0xb3 / 255.0, blue: 0x08 / 255.0),
        speedLane: Color(red: 0xf9 / 255.0, green: 0x73 / 255.0, blue: 0x16 / 255.0),
        audioLane: Color(red: 0x14 / 255.0, green: 0xb8 / 255.0, blue: 0xa6 / 255.0),
        danger: Color(red: 0xf8 / 255.0, green: 0x71 / 255.0, blue: 0x71 / 255.0)
    )

    public static let light = OpenScreenThemeTokens(
        isDark: false,
        bg: Color(red: 0xf8 / 255.0, green: 0xfa / 255.0, blue: 0xfc / 255.0),
        surface: .white,
        surface1: Color(red: 0xf1 / 255.0, green: 0xf5 / 255.0, blue: 0xf9 / 255.0),
        surface2: Color(red: 0xe2 / 255.0, green: 0xe8 / 255.0, blue: 0xf0 / 255.0),
        border: Color(red: 0xe2 / 255.0, green: 0xe8 / 255.0, blue: 0xf0 / 255.0),
        fg: Color(red: 0x0f / 255.0, green: 0x17 / 255.0, blue: 0x2a / 255.0),
        fgEmphasis: Color(red: 0x02 / 255.0, green: 0x06 / 255.0, blue: 0x17 / 255.0),
        muted: Color(red: 0x64 / 255.0, green: 0x74 / 255.0, blue: 0x8b / 255.0),
        brand: Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0),
        accentOn: Color(red: 0x04 / 255.0, green: 0x22 / 255.0, blue: 0x1a / 255.0),
        playhead: Color(red: 0x6c / 255.0, green: 0x55 / 255.0, blue: 0xff / 255.0),
        zoomLane: Color(red: 0x3b / 255.0, green: 0x82 / 255.0, blue: 0xf6 / 255.0),
        annotationLane: Color(red: 0xea / 255.0, green: 0xb3 / 255.0, blue: 0x08 / 255.0),
        speedLane: Color(red: 0xf9 / 255.0, green: 0x73 / 255.0, blue: 0x16 / 255.0),
        audioLane: Color(red: 0x0d / 255.0, green: 0x94 / 255.0, blue: 0x88 / 255.0),
        danger: Color(red: 0xef / 255.0, green: 0x44 / 255.0, blue: 0x44 / 255.0)
    )
}

/// Six inspector facets + selection override mode.
public enum InspectorFacet: String, CaseIterable, Identifiable, Codable, Sendable {
    case effects
    case background
    case layout
    case audio
    case cursor
    case transcript

    public var id: String { rawValue }

    public var systemImage: String {
        switch self {
        case .effects: return "slider.horizontal.3"
        case .background: return "photo.on.rectangle"
        case .layout: return "camera.viewfinder"
        case .audio: return "waveform"
        case .cursor: return "cursorarrow.click.2"
        case .transcript: return "doc.text"
        }
    }
}

public enum TimelineSelection: Equatable, Sendable {
    case clip(id: String)
    case zoom(id: String)
    case trim(id: String)
    case speed(index: Int)
    case annotation(id: String)
    case audioTrack(id: String)
    case layoutRegion(id: String)
}

// MARK: - AxcutDocument v9 Canonical Schema

public struct AxcutDocumentModel: Codable, Equatable, Sendable {
    public var schemaVersion: UInt32
    public var project: AxcutProjectModel
    public var assets: [AxcutAssetModel]
    public var transcript: AxcutTranscriptModel?
    public var transcripts: [AxcutTranscriptModel]
    public var timeline: AxcutTimelineModel
    public var annotations: [AxcutAnnotationRegionModel]
    public var zoomRanges: [AxcutZoomRegionModel]
    // Rust owns these effect payloads. Keep them intact through a Swift edit.
    public var shaderEffects: [AnyCodableValue]?
    public var shaderEffectRanges: [AnyCodableValue]?
    public var audioTracks: [AxcutAudioTrackModel]
    public var layoutRegions: [LayoutRegionModel]?
    public var legacyEditor: [String: AnyCodableValue]?

    public init(
        schemaVersion: UInt32 = 9,
        project: AxcutProjectModel,
        assets: [AxcutAssetModel] = [],
        transcript: AxcutTranscriptModel? = nil,
        transcripts: [AxcutTranscriptModel] = [],
        timeline: AxcutTimelineModel = AxcutTimelineModel(),
        annotations: [AxcutAnnotationRegionModel] = [],
        zoomRanges: [AxcutZoomRegionModel] = [],
        audioTracks: [AxcutAudioTrackModel] = [],
        layoutRegions: [LayoutRegionModel]? = nil,
        legacyEditor: [String: AnyCodableValue]? = nil
    ) {
        self.schemaVersion = schemaVersion
        self.project = project
        self.assets = assets
        self.transcript = transcript
        self.transcripts = transcripts
        self.timeline = timeline
        self.annotations = annotations
        self.zoomRanges = zoomRanges
        self.audioTracks = audioTracks
        self.layoutRegions = layoutRegions
        self.legacyEditor = legacyEditor
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.schemaVersion = try c.decodeIfPresent(UInt32.self, forKey: .schemaVersion) ?? 9
        self.project = try c.decode(AxcutProjectModel.self, forKey: .project)
        self.assets = try c.decodeIfPresent([AxcutAssetModel].self, forKey: .assets) ?? []
        self.transcript = try c.decodeIfPresent(AxcutTranscriptModel.self, forKey: .transcript)
        self.transcripts = try c.decodeIfPresent([AxcutTranscriptModel].self, forKey: .transcripts) ?? []
        self.timeline = try c.decodeIfPresent(AxcutTimelineModel.self, forKey: .timeline) ?? AxcutTimelineModel()
        self.annotations = try c.decodeIfPresent([AxcutAnnotationRegionModel].self, forKey: .annotations) ?? []
        self.zoomRanges = try c.decodeIfPresent([AxcutZoomRegionModel].self, forKey: .zoomRanges) ?? []
        self.shaderEffects = try c.decodeIfPresent([AnyCodableValue].self, forKey: .shaderEffects)
        self.shaderEffectRanges = try c.decodeIfPresent([AnyCodableValue].self, forKey: .shaderEffectRanges)
        self.audioTracks = try c.decodeIfPresent([AxcutAudioTrackModel].self, forKey: .audioTracks) ?? []
        self.layoutRegions = try c.decodeIfPresent([LayoutRegionModel].self, forKey: .layoutRegions)
        self.legacyEditor = try c.decodeIfPresent([String: AnyCodableValue].self, forKey: .legacyEditor)
    }
}

public struct AxcutProjectModel: Codable, Equatable, Sendable {
    public var id: String
    public var title: String
    public var createdAt: String
    public var updatedAt: String
    public var primaryAssetId: String?
    public var vocabulary: String?
}

public enum AssetKindModel: String, Codable, Sendable {
    case video
    case audio
}

public struct AxcutAssetVideoModel: Codable, Equatable, Sendable {
    public var codec: String
    public var width: UInt32
    public var height: UInt32
    public var fps: Double
}

public struct AxcutAssetAudioModel: Codable, Equatable, Sendable {
    public var codec: String
    public var sampleRate: UInt32
    public var channels: UInt32
}

public struct AxcutCameraTrackModel: Codable, Equatable, Sendable {
    public var sourcePath: String
    public var startMs: Double
    public var offsetMs: Int64
    public var visible: Bool
    public var width: UInt32?
    public var height: UInt32?
    public var activeSource: String?
    public var recordedSourcePath: String?
    public var avatarSourcePath: String?
    public var avatarAudioPath: String?
    public var recordedTranscript: AxcutTranscriptModel?
    public var avatarTranscript: AxcutTranscriptModel?
    public var avatarCues: [AnyCodableValue]?
    public var narrationCamera: AnyCodableValue?
}

public struct AxcutAssetModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var kind: AssetKindModel
    public var label: String
    public var originalPath: String
    public var proxyPath: String?
    public var waveformPath: String?
    public var durationSec: Double?
    public var sizeBytes: UInt64?
    public var video: AxcutAssetVideoModel?
    public var audio: AxcutAssetAudioModel?
    public var cameraTrack: AxcutCameraTrackModel?
    public var transcriptionFailure: AnyCodableValue?
}

public enum WordSourceModel: String, Codable, Sendable {
    case asr
    case user
    case synth
    case retake
}

public struct AxcutWordModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var segmentId: String
    public var startSec: Double
    public var endSec: Double
    public var text: String
    public var originalText: String?
    public var source: WordSourceModel?
    public var cameraRequested: Bool?
    public var keepVoice: Bool?
    public var fragmentOf: String?
}

public enum TranscriptSegmentKindModel: String, Codable, Sendable {
    case speech
    case silence
}

public struct AxcutTranscriptSegmentModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var kind: TranscriptSegmentKindModel
    public var startSec: Double
    public var endSec: Double
    public var text: String
    public var wordIds: [String]
}

public struct AxcutTranscriptModel: Codable, Equatable, Sendable {
    public var assetId: String
    public var language: String
    public var segments: [AxcutTranscriptSegmentModel]
    public var words: [AxcutWordModel]
    public var sourceDslPath: String?
    public var sourceJsonPath: String?
}

public enum RegionOriginModel: String, Codable, Sendable {
    case system
    case agent
    case user
}

public struct AxcutClipCropRegionModel: Codable, Equatable, Sendable {
    public var x: Double
    public var y: Double
    public var width: Double
    public var height: Double
}

public struct AxcutClipModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var assetId: String
    public var sourceStartSec: Double
    public var sourceEndSec: Double?
    public var timelineStartSec: Double
    public var timelineEndSec: Double
    public var wordRefs: [String]
    public var origin: RegionOriginModel
    public var reason: String
    public var cropRegion: AxcutClipCropRegionModel?
    public var rotation: UInt16?
    public var insertedSpeech: AnyCodableValue?
}

public struct AxcutGapModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var timelineStartSec: Double
    public var timelineEndSec: Double
    public var reason: String
}

public struct AxcutRangeModel: Codable, Equatable, Sendable {
    public var startSec: Double
    public var endSec: Double
    public var reason: String
}

public struct AxcutTrimRangeModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var assetId: String
    public var clipId: String?
    public var startSec: Double
    public var endSec: Double
    public var reason: String
    public var origin: RegionOriginModel
}

public struct AxcutTimelineModel: Codable, Equatable, Sendable {
    // Opaque recovery records belong to the core and include prior takes and mutes.
    public var erasedNarration: [AnyCodableValue]?
    public var clips: [AxcutClipModel]
    public var gaps: [AxcutGapModel]
    public var trimRanges: [AxcutTrimRangeModel]
    public var muteRanges: [AxcutRangeModel]
    public var speedRanges: [AxcutRangeModel]
    public var captionRanges: [AxcutRangeModel]

    public init(
        clips: [AxcutClipModel] = [],
        gaps: [AxcutGapModel] = [],
        trimRanges: [AxcutTrimRangeModel] = [],
        muteRanges: [AxcutRangeModel] = [],
        speedRanges: [AxcutRangeModel] = [],
        captionRanges: [AxcutRangeModel] = []
    ) {
        self.clips = clips
        self.gaps = gaps
        self.trimRanges = trimRanges
        self.muteRanges = muteRanges
        self.speedRanges = speedRanges
        self.captionRanges = captionRanges
    }
}

public struct Point2DModel: Codable, Equatable, Sendable {
    public var x: Double
    public var y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }
}

public struct Size2DModel: Codable, Equatable, Sendable {
    public var width: Double
    public var height: Double

    public init(width: Double, height: Double) {
        self.width = width
        self.height = height
    }
}

public enum AnnotationTypeModel: String, Codable, CaseIterable, Sendable {
    case text
    case image
    case figure
    case blur
}

public struct AnnotationStyleModel: Codable, Equatable, Sendable {
    public var color: String
    public var backgroundColor: String
    public var lastBackgroundColor: String?
    public var fontSize: Double
    public var fontFamily: String
    public var fontWeight: String?
    public var fontStyle: String?
    public var textDecoration: String?
    public var textAlign: String?
    public var textAnimation: String?

    public init(
        color: String = "#ffffff",
        backgroundColor: String = "rgba(10,13,18,0.72)",
        lastBackgroundColor: String? = nil,
        fontSize: Double = 28,
        fontFamily: String = "Inter",
        fontWeight: String? = "bold",
        fontStyle: String? = "normal",
        textDecoration: String? = "none",
        textAlign: String? = "center",
        textAnimation: String? = "none"
    ) {
        self.color = color
        self.backgroundColor = backgroundColor
        self.lastBackgroundColor = lastBackgroundColor
        self.fontSize = fontSize
        self.fontFamily = fontFamily
        self.fontWeight = fontWeight
        self.fontStyle = fontStyle
        self.textDecoration = textDecoration
        self.textAlign = textAlign
        self.textAnimation = textAnimation
    }
}

public struct FigureDataModel: Codable, Equatable, Sendable {
    public var arrowDirection: String
    public var color: String
    public var strokeWidth: Double

    public init(arrowDirection: String = "right", color: String = "#10b981", strokeWidth: Double = 4.0) {
        self.arrowDirection = arrowDirection
        self.color = color
        self.strokeWidth = strokeWidth
    }
}

public struct BlurDataModel: Codable, Equatable, Sendable {
    public var type: String
    public var shape: String
    public var color: String
    public var intensity: Double
    public var blockSize: Double

    public init(
        type: String = "mosaic",
        shape: String = "rectangle",
        color: String = "black",
        intensity: Double = 0.65,
        blockSize: Double = 14
    ) {
        self.type = type
        self.shape = shape
        self.color = color
        self.intensity = intensity
        self.blockSize = blockSize
    }
}

public struct AxcutAnnotationRegionModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var startMs: Double
    public var endMs: Double
    public var clipId: String?
    public var type: AnnotationTypeModel
    public var content: String
    public var textContent: String?
    public var imageContent: String?
    public var position: Point2DModel
    public var size: Size2DModel
    public var style: AnnotationStyleModel
    public var zIndex: UInt32
    public var figureData: FigureDataModel?
    public var blurData: BlurDataModel?
}

public struct ZoomFocusModel: Codable, Equatable, Sendable {
    public var cx: Double
    public var cy: Double

    public init(cx: Double = 0.5, cy: Double = 0.5) {
        self.cx = cx
        self.cy = cy
    }
}

public struct AxcutZoomRegionModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var startMs: Double
    public var endMs: Double
    public var clipId: String?
    public var depth: UInt8
    public var focus: ZoomFocusModel
    public var focusMode: String?
    public var customScale: Double?
    public var source: String?
    public var hideCursor: Bool?

    public var effectiveScale: Double {
        if let customScale, customScale.isFinite {
            return min(5.0, max(1.0, customScale))
        }
        switch depth {
        case 1: return 1.25
        case 2: return 1.5
        case 3: return 1.8
        case 4: return 2.2
        case 5: return 3.5
        case 6: return 5.0
        default: return 1.8
        }
    }
}

public enum AudioTrackKindModel: String, Codable, Sendable {
    case voiceover
    case music
}

public struct AxcutAudioTrackModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var trackId: String?
    public var startMs: Double
    public var endMs: Double
    public var assetId: String
    public var kind: AudioTrackKindModel
    public var durationSec: Double
    public var offsetMs: UInt64
    public var gainDb: Double
    public var loopEnabled: Bool
    public var fadeInMs: UInt64
    public var fadeOutMs: UInt64
    public var muted: Bool
    public var label: String
    public var origin: RegionOriginModel
    public var clipId: String?
    public var sourceStartSec: Double?
    public var sourceEndSec: Double?
    public var endOverflowMs: UInt64?

    enum CodingKeys: String, CodingKey {
        case id, trackId, startMs, endMs, assetId, kind, durationSec, offsetMs, gainDb
        case clipId, sourceStartSec, sourceEndSec, endOverflowMs
        case loopEnabled = "loop"
        case fadeInMs, fadeOutMs, muted, label, origin
    }
}

public enum LayoutPresetModel: String, Codable, CaseIterable, Sendable {
    case pictureInPicture = "picture-in-picture"
    case dualFrame = "dual-frame"
    case verticalStack = "vertical-stack"
    case cameraOnly = "camera-only"
    case noWebcam = "no-webcam"
}

public struct LayoutRegionModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var startMs: Double
    public var endMs: Double
    public var clipId: String?
    public var preset: LayoutPresetModel
}

// MARK: - Composition / Background / Cursor Editor State

public enum FramePreset: String, CaseIterable, Identifiable, Codable, Sendable {
    case none
    case window
    case windowDark = "window-dark"
    case windowLight = "window-light"
    case laptop
    case monitor
    case phone

    public var id: String { rawValue }
}

public enum BackgroundKind: String, CaseIterable, Codable, Sendable {
    case gradient
    case solid
    case image
}

public enum BackgroundMotion: String, CaseIterable, Codable, Sendable {
    case none
    case drift
    case aurora
    case waves
}

public enum WebcamShape: String, CaseIterable, Codable, Sendable {
    case circle
    case rounded
    case square
}

public struct EditorCompositionSettings: Equatable, Sendable {
    public var framePreset: FramePreset = .none
    public var frameTheme: String = "Dark"
    public var shadowLevel: String = "Medium"
    public var padding: Double = 45
    public var cornerRadius: Double = 12
    public var shadowIntensity: Double = 0.45
    public var motionBlur: Double = 0.0
    public var aspectRatio: String = "16:9"
    public var backgroundKind: BackgroundKind = .image
    public var wallpaperValue: String = "/wallpapers/wallpaper11.jpg"
    public var backgroundColorHex: String = "#0f172a"
    public var backgroundGradientIndex: Int = 0
    public var backgroundMotion: BackgroundMotion = .none
    public var backgroundBlur: Double = 0.0
    public var customBackgroundPath: String?
    public var layoutPreset: LayoutPresetModel = .pictureInPicture
    public var webcamSize: Double = 0.24
    public var webcamShape: WebcamShape = .rounded
    public var webcamAnchor: String = "BottomRight"
    public var webcamBackgroundMode: String = "None"
    public var webcamBlurIntensity: Double = 0.5
    public var webcamWallpaper: String = "#10b981"
    public var webcamShadow: String = "Medium"
    public var webcamMirror: Bool = true
    public var webcamReactiveZoom: Bool = true
    public var webcamNormalizedX: Double = 0.86
    public var webcamNormalizedY: Double = 0.80
    public var editableCursorEnabled: Bool = true
    public var cursorAutoHide: Bool = false
    public var cursorTheme: String = "default"
    public var cursorScale: Double = 3.6
    public var cursorSmoothing: Double = 0.3
    public var cursorMotionBlur: Double = 0.35
    public var cursor3D: Bool = false
    public var clickHighlight: Bool = true
    public var cursorClickBounce: Double = 1.0
    public var clickImpact: Bool = false
    public var cursorClickSound: Bool = false
    public var cursorClickSoundGainDb: Double = 0.0
    public var cursorAsArrow: [String] = []

    public var clickBounce: Bool {
        get { cursorClickBounce > 0.05 }
        set { cursorClickBounce = newValue ? 1.0 : 0.0 }
    }

    public init() {}

    public func toStylePresetAppearance() -> StylePresetAppearanceDTO {
        StylePresetAppearanceDTO(
            wallpaperValue: backgroundKind == .solid ? backgroundColorHex : wallpaperValue,
            wallpaperMotion: {
                switch backgroundMotion {
                case .none: return "None"
                case .drift: return "Drift"
                case .aurora: return "Aurora"
                case .waves: return "Waves"
                }
            }(),
            bgBlurPct: Float(backgroundBlur * 100.0),
            aspectRatio: aspectRatio,
            frameStyle: {
                switch framePreset {
                case .none: return "None"
                case .window, .windowDark, .windowLight: return "Window"
                case .laptop: return "Laptop"
                case .monitor: return "Browser"
                case .phone: return "Phone"
                }
            }(),
            frameTheme: frameTheme,
            shadowLevel: shadowLevel,
            paddingPct: Float(padding),
            roundnessPx: Float(cornerRadius),
            motionBlurPct: Float(motionBlur * 100.0),
            camPreset: {
                switch layoutPreset {
                case .pictureInPicture: return "PictureInPicture"
                case .dualFrame: return "DualFrame"
                case .verticalStack: return "VerticalStack"
                case .cameraOnly: return "CameraOnly"
                case .noWebcam: return "NoWebcam"
                }
            }(),
            camShape: webcamShape == .square ? "Square" : "Rectangle",
            camAnchor: webcamAnchor,
            camSizePct: Float(webcamSize * 100.0),
            camBgMode: webcamBackgroundMode,
            camShadow: webcamShadow,
            cursorTheme: cursorTheme,
            cursorSize: Float(cursorScale),
            cursorSmooth: cursorSmoothing > 0.05,
            cursor3d: cursor3D,
            clickBounce: clickBounce,
            clickImpact: clickImpact
        )
    }

    public mutating func apply(appearance: StylePresetAppearanceDTO) {
        wallpaperValue = appearance.wallpaperValue
        if appearance.wallpaperValue.hasPrefix("#") {
            backgroundKind = .solid
            backgroundColorHex = appearance.wallpaperValue
        } else if appearance.wallpaperValue.contains("gradient") {
            backgroundKind = .gradient
        } else {
            backgroundKind = .image
        }
        switch appearance.wallpaperMotion {
        case "Drift": backgroundMotion = .drift
        case "Aurora": backgroundMotion = .aurora
        case "Waves": backgroundMotion = .waves
        default: backgroundMotion = .none
        }
        backgroundBlur = Double(appearance.bgBlurPct) / 100.0
        aspectRatio = appearance.aspectRatio
        frameTheme = appearance.frameTheme
        shadowLevel = appearance.shadowLevel
        switch appearance.frameStyle {
        case "Window": framePreset = frameTheme == "Light" ? .windowLight : .windowDark
        case "Browser": framePreset = .monitor
        case "Laptop": framePreset = .laptop
        case "Phone": framePreset = .phone
        default: framePreset = .none
        }
        switch appearance.shadowLevel {
        case "None": shadowIntensity = 0.0
        case "Light": shadowIntensity = 0.3
        case "Strong": shadowIntensity = 0.9
        default: shadowIntensity = 0.6
        }
        padding = Double(appearance.paddingPct)
        cornerRadius = Double(appearance.roundnessPx)
        motionBlur = Double(appearance.motionBlurPct) / 100.0
        switch appearance.camPreset {
        case "DualFrame": layoutPreset = .dualFrame
        case "VerticalStack": layoutPreset = .verticalStack
        case "CameraOnly": layoutPreset = .cameraOnly
        case "NoWebcam": layoutPreset = .noWebcam
        default: layoutPreset = .pictureInPicture
        }
        webcamShape = appearance.camShape == "Square" ? .square : .rounded
        webcamAnchor = appearance.camAnchor
        webcamSize = max(0.12, min(0.45, Double(appearance.camSizePct) / 100.0))
        webcamBackgroundMode = appearance.camBgMode
        webcamShadow = appearance.camShadow
        cursorTheme = CursorAssetCatalog.shared.normalizedThemeId(appearance.cursorTheme)
        let rawSize = Double(appearance.cursorSize)
        cursorScale = max(1.5, min(6.0, rawSize > 10.0 ? rawSize / 50.0 : rawSize))
        cursorSmoothing = appearance.cursorSmooth ? 0.3 : 0.0
        cursor3D = appearance.cursor3d
        cursorClickBounce = appearance.clickBounce ? 1.0 : 0.0
        clickImpact = appearance.clickImpact
    }
}

// MARK: - AnyCodableValue (preserves legacyEditor fields across Rust round-trips)

public enum AnyCodableValue: Codable, Equatable, @unchecked Sendable {
    case null
    case bool(Bool)
    case int(Int64)
    case double(Double)
    case string(String)
    case array([AnyCodableValue])
    case object([String: AnyCodableValue])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let b = try? container.decode(Bool.self) {
            self = .bool(b)
        } else if let i = try? container.decode(Int64.self) {
            self = .int(i)
        } else if let d = try? container.decode(Double.self) {
            self = .double(d)
        } else if let s = try? container.decode(String.self) {
            self = .string(s)
        } else if let arr = try? container.decode([AnyCodableValue].self) {
            self = .array(arr)
        } else if let dict = try? container.decode([String: AnyCodableValue].self) {
            self = .object(dict)
        } else {
            throw DecodingError.dataCorruptedError(in: container, debugDescription: "Unsupported JSON value")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .null: try container.encodeNil()
        case let .bool(b): try container.encode(b)
        case let .int(i): try container.encode(i)
        case let .double(d): try container.encode(d)
        case let .string(s): try container.encode(s)
        case let .array(a): try container.encode(a)
        case let .object(o): try container.encode(o)
        }
    }
}

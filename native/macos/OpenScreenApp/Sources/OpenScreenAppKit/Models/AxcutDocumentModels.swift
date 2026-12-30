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
        brand: ResolvedThemePalette.brandGreen,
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
        brand: ResolvedThemePalette.brandGreen,
        accentOn: Color(red: 0x0a / 255.0, green: 0x0d / 255.0, blue: 0x12 / 255.0),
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

    /// Id used by the shared timeline commands. Speed ranges are addressed by position.
    var regionId: String {
        switch self {
        case let .speed(index): return "speed_\(index)"
        case let .clip(id), let .zoom(id), let .trim(id), let .annotation(id), let .audioTrack(id),
             let .layoutRegion(id):
            return id
        }
    }

    init?(copiedKind: String?, id: String) {
        switch copiedKind {
        case "clip": self = .clip(id: id)
        case "zoom": self = .zoom(id: id)
        case "trim": self = .trim(id: id)
        case "annotation": self = .annotation(id: id)
        case "audioTrack": self = .audioTrack(id: id)
        case "speed":
            guard let index = Int(id.dropFirst("speed_".count)) else { return nil }
            self = .speed(index: index)
        default: return nil
        }
    }
}

// MARK: - AxcutDocument v9 Canonical Schema

/// Timeline marker anchored to a recording asset's source clock (`tMs`, pause-excluded) (PR #1575).
public struct AxcutTimelineMarkerModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var assetId: String
    public var tMs: Double
    public var label: String?
    public var color: String?

    public init(
        id: String,
        assetId: String,
        tMs: Double,
        label: String? = nil,
        color: String? = nil
    ) {
        self.id = id
        self.assetId = assetId
        self.tMs = tMs
        self.label = label
        self.color = color
    }
}

public struct ColorLutSettingsModel: Codable, Equatable, Sendable {
    public var preset: String?
    public var customPath: String?
    public var intensity: Double?

    public init(preset: String? = nil, customPath: String? = nil, intensity: Double? = nil) {
        self.preset = preset
        self.customPath = customPath
        self.intensity = intensity
    }
}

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
    // Written and read by Rust. Text keeps it free to carry around.
    public var originalNarration: String?
    /// Where the voice is in each recording. Measured once by Rust, then kept.
    public var voiceSpans: [String: [[Double]]]?
    /// What each generated voice says and when. Measured once by Rust, then kept.
    public var spokenVoices: [String: AnyCodableValue]?
    /// Mid-recording and user-authored timeline markers (PR #1575, optional for backward compat).
    public var markers: [AxcutTimelineMarkerModel]?
    /// Top-level 3D LUT color grading settings (`#1869`, optional for backward compat).
    public var colorLut: ColorLutSettingsModel?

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
        legacyEditor: [String: AnyCodableValue]? = nil,
        markers: [AxcutTimelineMarkerModel]? = nil,
        colorLut: ColorLutSettingsModel? = nil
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
        self.markers = markers
        self.colorLut = colorLut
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
        self.originalNarration = try c.decodeIfPresent(String.self, forKey: .originalNarration)
        self.voiceSpans = try c.decodeIfPresent([String: [[Double]]].self, forKey: .voiceSpans)
        self.spokenVoices = try c.decodeIfPresent([String: AnyCodableValue].self, forKey: .spokenVoices)
        self.markers = try c.decodeIfPresent([AxcutTimelineMarkerModel].self, forKey: .markers)
        self.colorLut = try c.decodeIfPresent(ColorLutSettingsModel.self, forKey: .colorLut)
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
    case script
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
    /// Its level lines. Only Rust reads them.
    public var sound: AnyCodableValue?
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
    public var freehandPoints: [Point2DModel]?

    public init(
        type: String = "mosaic",
        shape: String = "rectangle",
        color: String = "black",
        intensity: Double = 12.0,
        blockSize: Double = 14.0,
        freehandPoints: [Point2DModel]? = nil
    ) {
        self.type = type
        self.shape = shape
        self.color = color
        self.intensity = intensity
        self.blockSize = blockSize
        self.freehandPoints = freehandPoints
    }
}

public struct AxcutAnnotationRegionModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var startMs: Double
    public var endMs: Double
    public var clipId: String?
    public var sourceStartSec: Double?
    public var sourceEndSec: Double?
    public var type: AnnotationTypeModel
    public var content: String
    public var textContent: String?
    public var imageContent: String?
    public var space: String?
    public var position: Point2DModel
    public var size: Size2DModel
    public var style: AnnotationStyleModel
    public var zIndex: UInt32
    public var annotationSource: String?
    public var figureData: FigureDataModel?
    public var blurData: BlurDataModel?

    public init(
        id: String,
        startMs: Double,
        endMs: Double,
        clipId: String? = nil,
        sourceStartSec: Double? = nil,
        sourceEndSec: Double? = nil,
        type: AnnotationTypeModel,
        content: String,
        textContent: String? = nil,
        imageContent: String? = nil,
        space: String? = nil,
        position: Point2DModel,
        size: Size2DModel,
        style: AnnotationStyleModel,
        zIndex: UInt32,
        annotationSource: String? = nil,
        figureData: FigureDataModel? = nil,
        blurData: BlurDataModel? = nil
    ) {
        self.id = id
        self.startMs = startMs
        self.endMs = endMs
        self.clipId = clipId
        self.sourceStartSec = sourceStartSec
        self.sourceEndSec = sourceEndSec
        self.type = type
        self.content = content
        self.textContent = textContent
        self.imageContent = imageContent
        self.space = space
        self.position = position
        self.size = size
        self.style = style
        self.zIndex = zIndex
        self.annotationSource = annotationSource
        self.figureData = figureData
        self.blurData = blurData
    }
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
    public var sourceStartSec: Double?
    public var sourceEndSec: Double?
    public var depth: UInt8
    public var focus: ZoomFocusModel
    public var focusMode: String?
    public var customScale: Double?
    public var source: String?
    public var hideCursor: Bool?
    public var rotationPreset: String?

    public init(
        id: String,
        startMs: Double,
        endMs: Double,
        clipId: String? = nil,
        sourceStartSec: Double? = nil,
        sourceEndSec: Double? = nil,
        depth: UInt8 = 2,
        focus: ZoomFocusModel = ZoomFocusModel(),
        focusMode: String? = "manual",
        customScale: Double? = nil,
        source: String? = "manual",
        hideCursor: Bool? = false,
        rotationPreset: String? = nil
    ) {
        self.id = id
        self.startMs = startMs
        self.endMs = endMs
        self.clipId = clipId
        self.sourceStartSec = sourceStartSec
        self.sourceEndSec = sourceEndSec
        self.depth = depth
        self.focus = focus
        self.focusMode = focusMode
        self.customScale = customScale
        self.source = source
        self.hideCursor = hideCursor
        self.rotationPreset = rotationPreset
    }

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
    /// Where each pass of a split loop starts again. Only Rust reads it.
    public var loopStartSec: Double?
    /// The keyframes of its level line. Only Rust reads them.
    public var levelKeys: AnyCodableValue?

    enum CodingKeys: String, CodingKey {
        case id, trackId, startMs, endMs, assetId, kind, durationSec, offsetMs, gainDb
        case clipId, sourceStartSec, sourceEndSec, endOverflowMs, levelKeys, loopStartSec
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

/// First-class layout tiles placing all 4 PiP corners on equal footing with DualFrame,
/// VerticalStack, CameraOnly, and NoWebcam (`#1627`).
public enum LayoutTileChoice: String, CaseIterable, Identifiable, Sendable {
    case pipBottomRight = "pip-bottom-right"
    case pipBottomLeft = "pip-bottom-left"
    case pipTopLeft = "pip-top-left"
    case pipTopRight = "pip-top-right"
    case dualFrame = "dual-frame"
    case verticalStack = "vertical-stack"
    case cameraOnly = "camera-only"
    case noWebcam = "no-webcam"

    public var id: String { rawValue }

    public var preset: LayoutPresetModel {
        switch self {
        case .pipBottomRight, .pipBottomLeft, .pipTopLeft, .pipTopRight:
            return .pictureInPicture
        case .dualFrame: return .dualFrame
        case .verticalStack: return .verticalStack
        case .cameraOnly: return .cameraOnly
        case .noWebcam: return .noWebcam
        }
    }

    public var pipAnchorKebab: String? {
        switch self {
        case .pipBottomRight: return "bottom-right"
        case .pipBottomLeft: return "bottom-left"
        case .pipTopLeft: return "top-left"
        case .pipTopRight: return "top-right"
        case .dualFrame, .verticalStack, .cameraOnly, .noWebcam: return nil
        }
    }

    public var pipAnchorSwift: String? {
        switch self {
        case .pipBottomRight: return "BottomRight"
        case .pipBottomLeft: return "BottomLeft"
        case .pipTopLeft: return "TopLeft"
        case .pipTopRight: return "TopRight"
        case .dualFrame, .verticalStack, .cameraOnly, .noWebcam: return nil
        }
    }

    public static func from(preset: LayoutPresetModel, pipAnchorKebab: String?) -> LayoutTileChoice? {
        switch preset {
        case .pictureInPicture:
            switch (pipAnchorKebab ?? "bottom-right").lowercased() {
            case "bottom-right", "bottomright": return .pipBottomRight
            case "bottom-left", "bottomleft": return .pipBottomLeft
            case "top-left", "topleft": return .pipTopLeft
            case "top-right", "topright": return .pipTopRight
            default: return nil
            }
        case .dualFrame: return .dualFrame
        case .verticalStack: return .verticalStack
        case .cameraOnly: return .cameraOnly
        case .noWebcam: return .noWebcam
        }
    }
}

public struct LayoutRegionModel: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var startMs: Double
    public var endMs: Double
    public var clipId: String?
    public var sourceStartSec: Double?
    public var sourceEndSec: Double?
    public var preset: LayoutPresetModel
    public var pipAnchor: String?
    public var legacyCamera: AnyCodableValue?
    public var followsDefault: Bool?

    public init(
        id: String,
        startMs: Double,
        endMs: Double,
        clipId: String? = nil,
        sourceStartSec: Double? = nil,
        sourceEndSec: Double? = nil,
        preset: LayoutPresetModel,
        pipAnchor: String? = nil,
        legacyCamera: AnyCodableValue? = nil,
        followsDefault: Bool? = nil
    ) {
        self.id = id
        self.startMs = startMs
        self.endMs = endMs
        self.clipId = clipId
        self.sourceStartSec = sourceStartSec
        self.sourceEndSec = sourceEndSec
        self.preset = preset
        self.pipAnchor = pipAnchor
        self.legacyCamera = legacyCamera
        self.followsDefault = followsDefault
    }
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
    case square
    case rectangle
}

/// Canonical v2.5 Camera Shape proportions (`Square` | `Original` / `"rectangle"`),
/// paired with continuous `webcamRoundness` (`0.0...1.0`) matching `src/lib/projectDefaults.ts`.
public enum WebcamMaskProportion: String, CaseIterable, Identifiable, Codable, Sendable {
    case square
    case rectangle

    public var id: String { rawValue }

    /// Exact v2.5 `DEFAULT_WEBCAM_ROUNDNESS` (`square: 0.70`, `rectangle: 0.40`).
    public var defaultRoundness: Double {
        switch self {
        case .square: return 0.70
        case .rectangle: return 0.40
        }
    }
}

public struct EditorCompositionSettings: Equatable, Sendable {
    public var framePreset: FramePreset = .none
    public var frameTheme: String = "Dark"
    public var shadowLevel: String = "Medium"
    public var padding: Double = 50
    public var cornerRadius: Double = 40
    public var shadowIntensity: Double = 0.45
    public var motionBlur: Double = 0.0
    public var lutPreset: String = "none"
    public var lutCustomPath: String? = nil
    public var lutIntensity: Double = 1.0
    public var aspectRatio: String = "16:9"
    public var formatFollowCursor: Bool = false
    /// Tracks whether the user (or saved project) explicitly chose `Whole` vs `Follow cursor`
    /// so switching from `Auto` to a mismatched fixed format auto-defaults `formatFollowCursor = true`
    /// only when unset (exact v2.5 `RightPanes.tsx` parity).
    public var formatFollowCursorExplicit: Bool = false
    public var backgroundKind: BackgroundKind = .image
    public var wallpaperValue: String = "/wallpapers/wallpaper11.jpg"
    public var backgroundColorHex: String = "#0f172a"
    public var backgroundGradientIndex: Int = 0
    public var backgroundMotion: BackgroundMotion = .none
    public var backgroundBlur: Double = 0.0
    public var customBackgroundPath: String?
    public var layoutPreset: LayoutPresetModel = .pictureInPicture
    public var webcamSize: Double = 0.24
    public var webcamShape: WebcamShape = .rectangle
    /// Optional explicit v2.5 continuous corner rounding (`0.0...1.0`) persisted to `legacyEditor["webcamRoundness"]`.
    /// When `nil`, falls back to legacy `webcamShape` defaults so pre-existing callers & tests remain intact.
    public var webcamRoundness: Double? = nil
    public var webcamAnchor: String = "BottomRight"
    public var webcamBackgroundMode: String = "None"
    /// Keying method when `webcamBackgroundMode != "None"`: `"ai"` (ONNX) or `"chromakey"` (GPU green screen, #1321).
    public var webcamKeyingMethod: String = "ai"
    /// Target chroma key color hex (`#00FF00`, `#0000FF`, `#FF00FF`, #1321).
    public var webcamChromaKeyColor: String = "#00FF00"
    /// Chroma key sensitivity / similarity threshold (`0.01...0.95`, default `0.40`, #1321).
    public var webcamChromaKeySimilarity: Double = 0.40
    public var webcamBlurIntensity: Double = 0.5
    public var webcamWallpaper: String = "#10b981"
    public var webcamShadow: String = "Medium"
    public var webcamMirror: Bool = false
    public var webcamReactiveZoom: Bool = true
    public var webcamNormalizedX: Double = 0.86
    public var webcamNormalizedY: Double = 0.80
    public var webcamCropX: Double = 0.0
    public var webcamCropY: Double = 0.0
    public var webcamCropZoom: Double = 1.0
    /// Free-aspect normalized webcam crop box (`0...1`), persisted directly to
    /// `legacyEditor["webcamCropRegion"]` (`{ x, y, width, height }`) so corners and edges
    /// resize width and height independently without a redundant zoom slider.
    public var webcamCropRectX: Double = 0.0
    public var webcamCropRectY: Double = 0.0
    public var webcamCropRectWidth: Double = 1.0
    public var webcamCropRectHeight: Double = 1.0
    public var editableCursorEnabled: Bool = true
    public var cursorAutoHide: Bool = false
    public var cursorTheme: String = "default"
    public var cursorScale: Double = 3.6
    public var cursorSmoothing: Double = 0.3
    public var cursorMotionBlur: Double = 0.35
    public var cursor3D: Bool = false
    /// Tapered drag trail drawn behind the `"touch"` cursor theme while dragging (#1417).
    public var cursorTouchTrail: Bool = false
    public var clickHighlight: Bool = true
    public var cursorClickBounce: Double = 1.0
    public var clickImpact: Bool = false
    public var cursorClickSound: Bool = false
    public var cursorClickSoundGainDb: Double = 0.0
    public var cursorAsArrow: [String] = []
    public var voiceEnhance: Bool = false
    public var echoCancellation: Bool = false
    public var mixToMono: Bool = false
    public var loudnessPreset: String = "podcast"

    public static func normalizedLoudnessPreset(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "off", "none": return "off"
        case "broadcast", "-23", "-23.0": return "broadcast"
        case "podcast", "voice", "default", "-16", "-16.0": return "podcast"
        case "youtube", "web", "-14", "-14.0": return "youtube"
        case "loud", "shorts", "reels", "-12", "-12.0": return "loud"
        default: return "podcast"
        }
    }

    public static func loudnessTargetLufs(for preset: String) -> Double? {
        switch normalizedLoudnessPreset(preset) {
        case "off": return nil
        case "broadcast": return -23.0
        case "youtube": return -14.0
        case "loud": return -12.0
        default: return -16.0
        }
    }

    public static func loudnessPreset(fromTargetLufs lufs: Double) -> String {
        if abs(lufs - (-23.0)) < 1e-6 { return "broadcast" }
        if abs(lufs - (-14.0)) < 1e-6 { return "youtube" }
        if abs(lufs - (-12.0)) < 1e-6 { return "loud" }
        return "podcast"
    }

    public var clickBounce: Bool {
        get { cursorClickBounce > 0.05 }
        set { cursorClickBounce = newValue ? 1.0 : 0.0 }
    }

    /// Canonical v2.5 camera mask proportion (`Square` vs `Original` / `"rectangle"`).
    public var webcamMaskProportion: WebcamMaskProportion {
        switch webcamShape {
        case .square: return .square
        case .rectangle: return .rectangle
        }
    }

    /// Effective continuous camera corner roundness (`0.0...1.0`), synced with `legacyEditor["webcamRoundness"]`.
    public var resolvedWebcamRoundness: Double {
        if let explicit = webcamRoundness, explicit.isFinite {
            return min(1.0, max(0.0, explicit))
        }
        return webcamMaskProportion.defaultRoundness
    }

    /// Selects v2.5 Camera Shape (`Square` or `Original`/`rectangle`).
    /// Uses `openscreen-core` `os_style_resolve_webcam_roundness` so untouched roundness follows
    /// the new shape's default (`0.70` for Square, `0.40` for Original) while custom tuning persists.
    public mutating func selectWebcamMaskProportion(_ target: WebcamMaskProportion) {
        let previous = webcamMaskProportion
        let current = resolvedWebcamRoundness
        webcamShape = (target == .square) ? .square : .rectangle
        if webcamRoundness == nil {
            webcamRoundness = target.defaultRoundness
        } else {
            webcamRoundness = OpenScreenEngine.resolveWebcamRoundness(
                oldShape: previous.rawValue,
                newShape: target.rawValue,
                current: current
            )
        }
    }

    public mutating func setWebcamRoundness(_ value: Double) {
        let clamped = min(1.0, max(0.0, value.isFinite ? value : webcamMaskProportion.defaultRoundness))
        webcamRoundness = clamped
    }

    public var isAutoAspectRatio: Bool {
        let lower = aspectRatio.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return lower == "auto" || lower == "original"
    }

    public var isLegacyNativeAspectRatio: Bool {
        aspectRatio.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "native"
    }

    public var isOriginalAspectRatio: Bool {
        isAutoAspectRatio || isLegacyNativeAspectRatio
    }

    private var hasExplicitFreeWebcamCropRect: Bool {
        abs(webcamCropRectX) > 1e-4
            || abs(webcamCropRectY) > 1e-4
            || abs(webcamCropRectWidth - 1.0) > 1e-4
            || abs(webcamCropRectHeight - 1.0) > 1e-4
    }

    public var hasCustomWebcamCrop: Bool {
        hasExplicitFreeWebcamCropRect
            || abs(webcamCropZoom - 1.0) > 1e-4
            || abs(webcamCropX) > 1e-4
            || abs(webcamCropY) > 1e-4
    }

    /// Normalized free-aspect source crop box (`0...1`), serialized to `legacyEditor["webcamCropRegion"]`
    /// and read directly by `openscreen_core::scene`. Falls back to legacy `webcamCropX/Y/Zoom`
    /// only when a caller sets those legacy fields without setting the free-aspect rect.
    public var webcamCropRegion: AxcutClipCropRegionModel? {
        guard hasCustomWebcamCrop else { return nil }
        if hasExplicitFreeWebcamCropRect {
            let minSide = 0.15
            let w = min(1.0, max(minSide, webcamCropRectWidth.isFinite ? webcamCropRectWidth : 1.0))
            let h = min(1.0, max(minSide, webcamCropRectHeight.isFinite ? webcamCropRectHeight : 1.0))
            let x = min(max(0.0, 1.0 - w), max(0.0, webcamCropRectX.isFinite ? webcamCropRectX : 0.0))
            let y = min(max(0.0, 1.0 - h), max(0.0, webcamCropRectY.isFinite ? webcamCropRectY : 0.0))
            return AxcutClipCropRegionModel(x: x, y: y, width: w, height: h)
        }
        let z = min(3.0, max(1.0, webcamCropZoom))
        let side = min(1.0, max(0.15, 1.0 / z))
        let maxOffset = max(0.0, 1.0 - side)
        let cx = min(1.0, max(0.0, 0.5 + webcamCropX * 0.5))
        let cy = min(1.0, max(0.0, 0.5 + webcamCropY * 0.5))
        return AxcutClipCropRegionModel(
            x: min(maxOffset, max(0.0, cx - side * 0.5)),
            y: min(maxOffset, max(0.0, cy - side * 0.5)),
            width: side,
            height: side
        )
    }

    /// Updates the free-aspect webcam crop box and synchronizes legacy pan/zoom shadows for callers
    /// that inspect `webcamCropX`/`webcamCropY`/`webcamCropZoom`.
    public mutating func setWebcamCropRect(x: Double, y: Double, width: Double, height: Double) {
        let minSide = 0.15
        let w = min(1.0, max(minSide, width.isFinite ? width : 1.0))
        let h = min(1.0, max(minSide, height.isFinite ? height : 1.0))
        let clampedX = min(max(0.0, 1.0 - w), max(0.0, x.isFinite ? x : 0.0))
        let clampedY = min(max(0.0, 1.0 - h), max(0.0, y.isFinite ? y : 0.0))
        if abs(clampedX) < 1e-4 && abs(clampedY) < 1e-4 && abs(w - 1.0) < 1e-4 && abs(h - 1.0) < 1e-4 {
            resetWebcamCrop()
            return
        }
        webcamCropRectX = clampedX
        webcamCropRectY = clampedY
        webcamCropRectWidth = w
        webcamCropRectHeight = h
        let cx = clampedX + w * 0.5
        let cy = clampedY + h * 0.5
        webcamCropX = min(1.0, max(-1.0, (cx - 0.5) * 2.0))
        webcamCropY = min(1.0, max(-1.0, (cy - 0.5) * 2.0))
        webcamCropZoom = min(3.0, max(1.0, 1.0 / max(minSide, min(w, h))))
    }

    public mutating func resetWebcamCrop() {
        webcamCropX = 0.0
        webcamCropY = 0.0
        webcamCropZoom = 1.0
        webcamCropRectX = 0.0
        webcamCropRectY = 0.0
        webcamCropRectWidth = 1.0
        webcamCropRectHeight = 1.0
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
            camAnchor: {
                switch webcamAnchor {
                case "TopLeft": return "TopLeft"
                case "TopCenter", "Top": return "Top"
                case "TopRight": return "TopRight"
                case "MiddleLeft", "Left": return "Left"
                case "MiddleRight", "Right": return "Right"
                case "BottomLeft": return "BottomLeft"
                case "BottomCenter", "Bottom": return "Bottom"
                default: return "BottomRight"
                }
            }(),
            camSizePct: Float(webcamSize * 100.0),
            camBgMode: webcamBackgroundMode,
            camShadow: webcamShadow,
            cursorTheme: cursorTheme,
            cursorSize: Float(cursorScale),
            cursorSmooth: cursorSmoothing > 0.05,
            cursor3d: cursor3D,
            clickBounce: clickBounce,
            clickImpact: clickImpact,
            loudnessPreset: Self.normalizedLoudnessPreset(loudnessPreset),
            lutPreset: lutPreset == "none" ? nil : lutPreset,
            lutCustomPath: lutCustomPath,
            lutIntensity: Float(min(1.0, max(0.0, lutIntensity)))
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
        case "Browser", "Monitor": framePreset = .monitor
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
        let rawPreset = appearance.lutPreset?.trimmingCharacters(in: .whitespacesAndNewlines)
        let rawCustom = appearance.lutCustomPath?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let lp = rawPreset, !lp.isEmpty, lp != "custom" {
            lutPreset = lp
            lutCustomPath = nil
        } else if let cp = rawCustom, !cp.isEmpty {
            lutPreset = "custom"
            lutCustomPath = cp
        } else {
            lutPreset = "none"
            lutCustomPath = nil
        }
        lutIntensity = min(1.0, max(0.0, Double(appearance.lutIntensity)))
        switch appearance.camPreset {
        case "DualFrame": layoutPreset = .dualFrame
        case "VerticalStack": layoutPreset = .verticalStack
        case "CameraOnly": layoutPreset = .cameraOnly
        case "NoWebcam": layoutPreset = .noWebcam
        default: layoutPreset = .pictureInPicture
        }
        switch appearance.camShape {
        case "Square":
            webcamShape = .square
        case "Circle":
            webcamShape = .square
            webcamRoundness = 1.0
        default:
            webcamShape = .rectangle
        }
        switch appearance.camAnchor {
        case "TopLeft": webcamAnchor = "TopLeft"
        case "Top", "TopCenter": webcamAnchor = "TopCenter"
        case "TopRight": webcamAnchor = "TopRight"
        case "Left", "MiddleLeft": webcamAnchor = "MiddleLeft"
        case "Center": webcamAnchor = "Center"
        case "Right", "MiddleRight": webcamAnchor = "MiddleRight"
        case "BottomLeft": webcamAnchor = "BottomLeft"
        case "Bottom", "BottomCenter": webcamAnchor = "BottomCenter"
        default: webcamAnchor = "BottomRight"
        }
        webcamSize = max(0.12, min(0.45, Double(appearance.camSizePct) / 100.0))
        webcamBackgroundMode = appearance.camBgMode
        webcamShadow = appearance.camShadow
        cursorTheme = CursorAssetCatalog.shared.normalizedThemeId(appearance.cursorTheme)
        let rawSize = Double(appearance.cursorSize)
        cursorScale = max(0.5, min(6.0, rawSize > 10.0 ? rawSize / 50.0 : rawSize))
        cursorSmoothing = appearance.cursorSmooth ? 0.3 : 0.0
        cursor3D = appearance.cursor3d
        cursorClickBounce = appearance.clickBounce ? 1.0 : 0.0
        clickImpact = appearance.clickImpact
        if let lp = appearance.loudnessPreset {
            loudnessPreset = Self.normalizedLoudnessPreset(lp)
        }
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

    public static func fromEncodable<T: Encodable>(_ value: T) -> AnyCodableValue? {
        guard let data = try? JSONEncoder().encode(value) else { return nil }
        return try? JSONDecoder().decode(AnyCodableValue.self, from: data)
    }

    public func decode<T: Decodable>(_ type: T.Type) -> T? {
        guard let data = try? JSONEncoder().encode(self) else { return nil }
        return try? JSONDecoder().decode(type, from: data)
    }
}

// MARK: - Canonical Caption Settings, Translations & SRT/VTT Export

/// Persistent caption appearance and derivation settings (`legacyEditor.captions`),
/// matching `crates/openscreen-core/src/captions.rs::CaptionSettings`.
public struct CaptionSettingsModel: Codable, Equatable, Sendable {
    public var enabled: Bool
    public var language: String?
    public var captionLane: String
    public var fontSize: Double
    public var fontFamily: String
    public var fontWeight: String
    public var color: String
    public var backgroundEnabled: Bool
    public var backgroundColor: String
    public var backgroundOpacity: Double
    public var anchorV: String
    public var insetY: Double
    public var anchorH: String
    public var insetX: Double
    public var minWordsPerLine: Int
    public var maxWordsPerLine: Int

    public init(
        enabled: Bool = false,
        language: String? = nil,
        captionLane: String = "recording",
        fontSize: Double = 48.0,
        fontFamily: String = "Inter",
        fontWeight: String = "bold",
        color: String = "#ffffff",
        backgroundEnabled: Bool = true,
        backgroundColor: String = "#000000",
        backgroundOpacity: Double = 0.55,
        anchorV: String = "bottom",
        insetY: Double = 1.5,
        anchorH: String = "center",
        insetX: Double = 10.0,
        minWordsPerLine: Int = 2,
        maxWordsPerLine: Int = 7
    ) {
        self.enabled = enabled
        self.language = language
        self.captionLane = captionLane
        self.fontSize = fontSize
        self.fontFamily = fontFamily
        self.fontWeight = fontWeight
        self.color = color
        self.backgroundEnabled = backgroundEnabled
        self.backgroundColor = backgroundColor
        self.backgroundOpacity = backgroundOpacity
        self.anchorV = anchorV
        self.insetY = insetY
        self.anchorH = anchorH
        self.insetX = insetX
        self.minWordsPerLine = minWordsPerLine
        self.maxWordsPerLine = maxWordsPerLine
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.enabled = try c.decodeIfPresent(Bool.self, forKey: .enabled) ?? false
        self.language = try c.decodeIfPresent(String.self, forKey: .language)
        self.captionLane = try c.decodeIfPresent(String.self, forKey: .captionLane) ?? "recording"
        self.fontSize = try c.decodeIfPresent(Double.self, forKey: .fontSize) ?? 48.0
        self.fontFamily = try c.decodeIfPresent(String.self, forKey: .fontFamily) ?? "Inter"
        self.fontWeight = try c.decodeIfPresent(String.self, forKey: .fontWeight) ?? "bold"
        self.color = try c.decodeIfPresent(String.self, forKey: .color) ?? "#ffffff"
        self.backgroundEnabled = try c.decodeIfPresent(Bool.self, forKey: .backgroundEnabled) ?? true
        self.backgroundColor = try c.decodeIfPresent(String.self, forKey: .backgroundColor) ?? "#000000"
        self.backgroundOpacity = try c.decodeIfPresent(Double.self, forKey: .backgroundOpacity) ?? 0.55
        self.anchorV = try c.decodeIfPresent(String.self, forKey: .anchorV) ?? "bottom"
        self.insetY = try c.decodeIfPresent(Double.self, forKey: .insetY) ?? 1.5
        self.anchorH = try c.decodeIfPresent(String.self, forKey: .anchorH) ?? "center"
        self.insetX = try c.decodeIfPresent(Double.self, forKey: .insetX) ?? 10.0
        self.minWordsPerLine = try c.decodeIfPresent(Int.self, forKey: .minWordsPerLine) ?? 2
        self.maxWordsPerLine = try c.decodeIfPresent(Int.self, forKey: .maxWordsPerLine) ?? 7
    }

    public func clamped() -> CaptionSettingsModel {
        var next = self
        next.fontSize = min(140.0, max(16.0, fontSize.isFinite ? fontSize : 48.0))
        next.backgroundOpacity = min(0.9, max(0.4, backgroundOpacity.isFinite ? backgroundOpacity : 0.55))
        next.insetX = min(25.0, max(0.0, insetX.isFinite ? insetX : 10.0))
        next.insetY = min(50.0, max(0.0, insetY.isFinite ? insetY : 1.5))
        let minW = min(12, max(1, minWordsPerLine))
        let maxW = min(12, max(minW, maxWordsPerLine))
        next.minWordsPerLine = minW
        next.maxWordsPerLine = maxW
        next.anchorV = (anchorV.lowercased() == "top") ? "top" : "bottom"
        let normH = anchorH.lowercased()
        next.anchorH = (normH == "left" || normH == "right") ? normH : "center"
        next.captionLane = (captionLane == "voiceover") ? "voiceover" : "recording"
        if let lang = next.language, lang.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            next.language = nil
        }
        return next
    }

    public mutating func applyNamedStyle(_ styleId: String) {
        switch styleId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "bold":
            fontFamily = "Oswald"
            fontWeight = "bold"
            fontSize = 60.0
            color = "#fde047"
            backgroundEnabled = true
            backgroundColor = "#000000"
            backgroundOpacity = 0.85
        case "minimal":
            fontFamily = "Inter"
            fontWeight = "normal"
            fontSize = 40.0
            color = "#ffffff"
            backgroundEnabled = true
            backgroundColor = "#000000"
            backgroundOpacity = 0.40
        case "light", "karaoke":
            fontFamily = "Inter"
            fontWeight = "bold"
            fontSize = 48.0
            color = "#111111"
            backgroundEnabled = true
            backgroundColor = "#ffffff"
            backgroundOpacity = 0.90
        default:
            fontFamily = "Inter"
            fontWeight = "bold"
            fontSize = 48.0
            color = "#ffffff"
            backgroundEnabled = true
            backgroundColor = "#000000"
            backgroundOpacity = 0.55
        }
    }

    public var activeStyleId: String? {
        for styleId in ["classic", "bold", "minimal", "light"] {
            var candidate = self
            candidate.applyNamedStyle(styleId)
            if candidate.fontFamily.caseInsensitiveCompare(fontFamily) == .orderedSame
                && candidate.fontWeight == fontWeight
                && abs(candidate.fontSize - fontSize) < 0.25
                && candidate.color.caseInsensitiveCompare(color) == .orderedSame
                && candidate.backgroundEnabled == backgroundEnabled
                && candidate.backgroundColor.caseInsensitiveCompare(backgroundColor) == .orderedSame
                && abs(candidate.backgroundOpacity - backgroundOpacity) < 0.02 {
                return styleId
            }
        }
        return nil
    }
}

/// Non-destructive per-language translation entry (`legacyEditor.captionTranslations`).
public struct CaptionTranslationModel: Codable, Equatable, Sendable {
    public var language: String
    public var label: String
    public var updatedAt: String
    public var model: String?
    public var byAsset: [String: [String: String]]

    public init(
        language: String,
        label: String,
        updatedAt: String = ISO8601DateFormatter().string(from: Date()),
        model: String? = nil,
        byAsset: [String: [String: String]] = [:]
    ) {
        self.language = language
        self.label = label
        self.updatedAt = updatedAt
        self.model = model
        self.byAsset = byAsset
    }
}

public struct CaptionExportCue: Equatable, Sendable {
    public let startSec: Double
    public let endSec: Double
    public let text: String

    public init(startSec: Double, endSec: Double, text: String) {
        self.startSec = startSec
        self.endSec = endSec
        self.text = text
    }
}

public enum CaptionSubtitleExporter {
    public static func formatSRTTimestamp(_ seconds: Double) -> String {
        formatTimestamp(seconds, millisecondSeparator: ",")
    }

    public static func formatVTTTimestamp(_ seconds: Double) -> String {
        formatTimestamp(seconds, millisecondSeparator: ".")
    }

    private static func formatTimestamp(_ seconds: Double, millisecondSeparator: String) -> String {
        let clampedMs = max(0, Int((seconds.isFinite ? seconds * 1000.0 : 0.0).rounded()))
        let hours = clampedMs / 3_600_000
        let minutes = (clampedMs % 3_600_000) / 60_000
        let secs = (clampedMs % 60_000) / 1000
        let millis = clampedMs % 1000
        return String(format: "%02d:%02d:%02d%@%03d", hours, minutes, secs, millisecondSeparator, millis)
    }

    public static func exportSRT(cues: [CaptionExportCue]) -> String {
        var blocks: [String] = []
        var sequenceNumber = 0
        for cue in cues {
            let clean = cue.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !clean.isEmpty else { continue }
            sequenceNumber += 1
            let start = max(0.0, cue.startSec)
            let end = max(start + 0.05, cue.endSec)
            blocks.append("\(sequenceNumber)\n\(formatSRTTimestamp(start)) --> \(formatSRTTimestamp(end))\n\(clean)")
        }
        return blocks.isEmpty ? "" : blocks.joined(separator: "\n\n") + "\n"
    }

    public static func exportVTT(cues: [CaptionExportCue]) -> String {
        var lines: [String] = ["WEBVTT", ""]
        for cue in cues {
            let clean = cue.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !clean.isEmpty else { continue }
            let start = max(0.0, cue.startSec)
            let end = max(start + 0.05, cue.endSec)
            lines.append("\(formatVTTTimestamp(start)) --> \(formatVTTTimestamp(end))")
            lines.append(clean)
            lines.append("")
        }
        return lines.joined(separator: "\n")
    }
}

import AppKit
import CoreImage
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers
import Vision

// MARK: - Recording Fill & Original Format (`fx.format_and_fill`)

public enum RecordingFillMode: String, CaseIterable, Identifiable, Equatable, Sendable {
    case fit
    case fill

    public var id: String { rawValue }
}

@MainActor
public extension AppDocumentController {
    /// Canonical Recording Fill mode backed by `composition.formatFollowCursor`
    /// (`false` = Fit / Whole, `true` = Fill / Follow cursor), synced to `legacyEditor["formatFollowCursor"]`.
    var recordingFillMode: RecordingFillMode {
        composition.formatFollowCursor ? .fill : .fit
    }

    /// Persists Recording Fill (`Fit` / `Fill`, shown in v2.5 as `Whole` / `Follow cursor`)
    /// into `composition.formatFollowCursor` with undo history, Metal preview refresh, and core scene sync.
    func setRecordingFillMode(_ mode: RecordingFillMode) {
        let follow = (mode == .fill)
        mutateComposition { comp in
            comp.formatFollowCursor = follow
            comp.formatFollowCursorExplicit = true
        }
    }

    /// Human-readable source aspect ratio summary (e.g. `"16:9 · 1920×1080"`) when a clip video exists.
    var sourceAspectSummary: String? {
        guard let clip = document.timeline.clips.first,
              let video = document.assets.first(where: { $0.id == clip.assetId })?.video,
              video.width > 0, video.height > 0 else {
            return nil
        }
        let cropW = clip.cropRegion.map { max(0.05, min(1.0, $0.width)) } ?? 1.0
        let cropH = clip.cropRegion.map { max(0.05, min(1.0, $0.height)) } ?? 1.0
        let rw = max(2, Int((Double(video.width) * cropW).rounded()))
        let rh = max(2, Int((Double(video.height) * cropH).rounded()))
        var a = rw
        var b = rh
        while b != 0 {
            let t = a % b
            a = b
            b = t
        }
        let g = max(1, a)
        return "\(rw / g):\(rh / g) · \(rw)×\(rh)"
    }

    /// Updates the zoom 3D camera tilt preset for a zoom region (or all coalesced siblings).
    /// Selecting `.orbit` automatically sets `focusMode = "auto"` (matching v2.5 & Windows).
    func setZoom3DTiltPreset(id: String, preset: Zoom3DTiltPreset, siblingIds: [String]? = nil) {
        let ids = (siblingIds?.isEmpty == false ? siblingIds! : [id])
        mutate { doc in
            for idx in doc.zoomRanges.indices where ids.contains(doc.zoomRanges[idx].id) {
                doc.zoomRanges[idx].rotationPreset = preset.modelValue
                if preset == .orbit {
                    doc.zoomRanges[idx].focusMode = "auto"
                }
            }
        }
    }

    /// Safely mutates a zoom region by stable ID (avoiding stale array indices).
    /// When `siblingIds` is provided (for coalesced multi-clip pills), updates all fragments atomically.
    func updateZoomRegion(
        id: String,
        siblingIds: [String]? = nil,
        recordUndo: Bool = true,
        _ transform: (inout AxcutZoomRegionModel) -> Void
    ) {
        let targetIds = Set(siblingIds?.isEmpty == false ? siblingIds! : [id])
        guard document.zoomRanges.contains(where: { targetIds.contains($0.id) }) else { return }
        if recordUndo {
            mutate { doc in
                for idx in doc.zoomRanges.indices where targetIds.contains(doc.zoomRanges[idx].id) {
                    transform(&doc.zoomRanges[idx])
                }
            }
        } else {
            for idx in document.zoomRanges.indices where targetIds.contains(document.zoomRanges[idx].id) {
                transform(&document.zoomRanges[idx])
            }
            dirty = true
            syncCoreDocumentFromModel()
        }
    }

    /// Safely mutates an annotation region by stable ID (supporting continuous drag without undo flood).
    /// When `siblingIds` is provided (for coalesced multi-clip pills), updates all fragments atomically.
    func updateAnnotationRegion(
        id: String,
        siblingIds: [String]? = nil,
        recordUndo: Bool = true,
        _ transform: (inout AxcutAnnotationRegionModel) -> Void
    ) {
        let targetIds = Set(siblingIds?.isEmpty == false ? siblingIds! : [id])
        guard document.annotations.contains(where: { targetIds.contains($0.id) }) else { return }
        if recordUndo {
            mutate { doc in
                for idx in doc.annotations.indices where targetIds.contains(doc.annotations[idx].id) {
                    transform(&doc.annotations[idx])
                }
            }
        } else {
            for idx in document.annotations.indices where targetIds.contains(document.annotations[idx].id) {
                transform(&document.annotations[idx])
            }
            dirty = true
            syncCoreDocumentFromModel()
        }
    }

    /// Safely mutates an audio track region by stable ID and refreshes the live audio mixer.
    func updateAudioTrack(
        id: String,
        recordUndo: Bool = true,
        _ transform: (inout AxcutAudioTrackModel) -> Void
    ) {
        guard document.audioTracks.contains(where: { $0.id == id }) else { return }
        if recordUndo {
            mutate { doc in
                guard let idx = doc.audioTracks.firstIndex(where: { $0.id == id }) else { return }
                transform(&doc.audioTracks[idx])
            }
        } else {
            guard let idx = document.audioTracks.firstIndex(where: { $0.id == id }) else { return }
            transform(&document.audioTracks[idx])
            dirty = true
            syncCoreDocumentFromModel()
            refreshAudioMix()
        }
    }

    /// Updates caption settings during a continuous slider drag without spamming undo checkpoints.
    /// Pair with `beginCompositionDragUndo()` / `commitCompositionDragUndo()`.
    func updateCaptionSettingsLive(_ transform: (inout CaptionSettingsModel) -> Void) {
        var next = captionSettings
        transform(&next)
        next = next.clamped()
        guard let encoded = AnyCodableValue.fromEncodable(next) else { return }
        var legacy = document.legacyEditor ?? [:]
        legacy["captions"] = encoded
        document.legacyEditor = legacy
        document.timeline.captionRanges.removeAll()
        dirty = true
        syncCoreDocumentFromModel()
    }

    /// Removes a stored caption translation language and reverts active captions to Original if selected.
    func deleteCaptionTranslation(language: String) {
        let normLang = language.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normLang.isEmpty else { return }
        var map = captionTranslations()
        map.removeValue(forKey: normLang)
        var nextSettings = captionSettings
        if nextSettings.language == normLang {
            nextSettings.language = nil
        }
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
}

// MARK: - Interactive Webcam Framing Crop Math (`lay.framing_crop_interactive`)

public enum WebcamCropCorner: String, CaseIterable, Identifiable, Sendable {
    case topLeft
    case topRight
    case bottomLeft
    case bottomRight

    public var id: String { rawValue }
}

/// All 8 interactive crop box handles (4 corners + 4 edges) for free-aspect webcam framing.
public enum WebcamCropHandle: String, CaseIterable, Identifiable, Sendable {
    case topLeft
    case top
    case topRight
    case right
    case bottomRight
    case bottom
    case bottomLeft
    case left

    public var id: String { rawValue }
}

/// Free-aspect normalized webcam crop rect (`0...1`) persisted to `legacyEditor["webcamCropRegion"]`.
public struct WebcamCropRect: Equatable, Sendable {
    public var x: Double
    public var y: Double
    public var width: Double
    public var height: Double

    public static let full = WebcamCropRect(x: 0.0, y: 0.0, width: 1.0, height: 1.0)

    public init(x: Double, y: Double, width: Double, height: Double) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }
}

public struct WebcamCropNormalizedRect: Equatable, Sendable {
    public let x: Double
    public let y: Double
    public let size: Double

    public init(x: Double, y: Double, size: Double) {
        self.x = x
        self.y = y
        self.size = size
    }
}

public enum WebcamCropMath {
    public static let minZoom: Double = 1.0
    public static let maxZoom: Double = 3.0
    public static let minSide: Double = 1.0 / maxZoom
    public static let minFreeSide: Double = 0.15

    /// Resolves the current free-aspect normalized crop rect (`0...1`) from composition settings.
    public static func rect(from comp: EditorCompositionSettings) -> WebcamCropRect {
        if let region = comp.webcamCropRegion {
            return WebcamCropRect(x: region.x, y: region.y, width: region.width, height: region.height)
        }
        return .full
    }

    /// Pans a free-aspect crop rect inside `[0, 1] × [0, 1]` without changing its width or height.
    public static func panRect(
        start: WebcamCropRect,
        deltaX: Double,
        deltaY: Double
    ) -> WebcamCropRect {
        let w = min(1.0, max(minFreeSide, start.width.isFinite ? start.width : 1.0))
        let h = min(1.0, max(minFreeSide, start.height.isFinite ? start.height : 1.0))
        let dx = deltaX.isFinite ? deltaX : 0.0
        let dy = deltaY.isFinite ? deltaY : 0.0
        let nx = min(max(0.0, 1.0 - w), max(0.0, start.x + dx))
        let ny = min(max(0.0, 1.0 - h), max(0.0, start.y + dy))
        return WebcamCropRect(x: nx, y: ny, width: w, height: h)
    }

    /// Resizes a free-aspect crop rect by dragging any of the 4 corners or 4 edges independently.
    /// Enforces `minFreeSide` (`0.15`) on width and height and clamps strictly within `[0, 1]`.
    public static func resizeRect(
        start: WebcamCropRect,
        handle: WebcamCropHandle,
        deltaX: Double,
        deltaY: Double
    ) -> WebcamCropRect {
        let dx = deltaX.isFinite ? deltaX : 0.0
        let dy = deltaY.isFinite ? deltaY : 0.0

        var left = min(1.0 - minFreeSide, max(0.0, start.x))
        var top = min(1.0 - minFreeSide, max(0.0, start.y))
        var right = min(1.0, max(left + minFreeSide, start.x + start.width))
        var bottom = min(1.0, max(top + minFreeSide, start.y + start.height))

        switch handle {
        case .left:
            left = min(right - minFreeSide, max(0.0, left + dx))
        case .right:
            right = max(left + minFreeSide, min(1.0, right + dx))
        case .top:
            top = min(bottom - minFreeSide, max(0.0, top + dy))
        case .bottom:
            bottom = max(top + minFreeSide, min(1.0, bottom + dy))
        case .topLeft:
            left = min(right - minFreeSide, max(0.0, left + dx))
            top = min(bottom - minFreeSide, max(0.0, top + dy))
        case .topRight:
            right = max(left + minFreeSide, min(1.0, right + dx))
            top = min(bottom - minFreeSide, max(0.0, top + dy))
        case .bottomLeft:
            left = min(right - minFreeSide, max(0.0, left + dx))
            bottom = max(top + minFreeSide, min(1.0, bottom + dy))
        case .bottomRight:
            right = max(left + minFreeSide, min(1.0, right + dx))
            bottom = max(top + minFreeSide, min(1.0, bottom + dy))
        }

        return WebcamCropRect(
            x: left,
            y: top,
            width: max(minFreeSide, right - left),
            height: max(minFreeSide, bottom - top)
        )
    }

    /// Computes normalized crop rect (`0...1`) matching `EditorCompositionSettings.webcamCropRegion`
    /// and `openscreen_core::scene::parse_webcam_crop_pan`.
    public static func normalizedRect(
        cropX: Double,
        cropY: Double,
        zoom: Double
    ) -> WebcamCropNormalizedRect {
        let z = min(maxZoom, max(minZoom, zoom.isFinite ? zoom : minZoom))
        let side = min(1.0, max(minSide, 1.0 / z))
        let maxOffset = max(0.0, 1.0 - side)
        let clampedX = min(1.0, max(-1.0, cropX.isFinite ? cropX : 0.0))
        let clampedY = min(1.0, max(-1.0, cropY.isFinite ? cropY : 0.0))
        let cx = min(1.0, max(0.0, 0.5 + clampedX * 0.5))
        let cy = min(1.0, max(0.0, 0.5 + clampedY * 0.5))
        return WebcamCropNormalizedRect(
            x: min(maxOffset, max(0.0, cx - side * 0.5)),
            y: min(maxOffset, max(0.0, cy - side * 0.5)),
            size: side
        )
    }

    /// Pans the normalized framing rect by `(deltaX, deltaY)` in `[0, 1]` box coordinates.
    public static func panFromRect(
        start: WebcamCropNormalizedRect,
        deltaX: Double,
        deltaY: Double
    ) -> (cropX: Double, cropY: Double) {
        let maxOffset = max(0.0, 1.0 - start.size)
        let nx = min(maxOffset, max(0.0, start.x + deltaX))
        let ny = min(maxOffset, max(0.0, start.y + deltaY))
        let cx = nx + start.size * 0.5
        let cy = ny + start.size * 0.5
        return (
            cropX: min(1.0, max(-1.0, (cx - 0.5) * 2.0)),
            cropY: min(1.0, max(-1.0, (cy - 0.5) * 2.0))
        )
    }

    /// Resizes the framing rect by dragging one corner handle while anchoring the opposite corner.
    public static func resizeFromCorner(
        start: WebcamCropNormalizedRect,
        corner: WebcamCropCorner,
        deltaX: Double,
        deltaY: Double
    ) -> (cropX: Double, cropY: Double, zoom: Double) {
        let newSide: Double
        let newX: Double
        let newY: Double

        switch corner {
        case .topLeft:
            let anchorX = start.x + start.size
            let anchorY = start.y + start.size
            let px = start.x + deltaX
            let py = start.y + deltaY
            let maxSide = max(minSide, min(1.0, min(anchorX, anchorY)))
            let proposed = 0.5 * ((anchorX - px) + (anchorY - py))
            newSide = min(maxSide, max(minSide, proposed))
            newX = anchorX - newSide
            newY = anchorY - newSide

        case .topRight:
            let anchorX = start.x
            let anchorY = start.y + start.size
            let px = start.x + start.size + deltaX
            let py = start.y + deltaY
            let maxSide = max(minSide, min(1.0, min(1.0 - anchorX, anchorY)))
            let proposed = 0.5 * ((px - anchorX) + (anchorY - py))
            newSide = min(maxSide, max(minSide, proposed))
            newX = anchorX
            newY = anchorY - newSide

        case .bottomLeft:
            let anchorX = start.x + start.size
            let anchorY = start.y
            let px = start.x + deltaX
            let py = start.y + start.size + deltaY
            let maxSide = max(minSide, min(1.0, min(anchorX, 1.0 - anchorY)))
            let proposed = 0.5 * ((anchorX - px) + (py - anchorY))
            newSide = min(maxSide, max(minSide, proposed))
            newX = anchorX - newSide
            newY = anchorY

        case .bottomRight:
            let anchorX = start.x
            let anchorY = start.y
            let px = start.x + start.size + deltaX
            let py = start.y + start.size + deltaY
            let maxSide = max(minSide, min(1.0, min(1.0 - anchorX, 1.0 - anchorY)))
            let proposed = 0.5 * ((px - anchorX) + (py - anchorY))
            newSide = min(maxSide, max(minSide, proposed))
            newX = anchorX
            newY = anchorY
        }

        let clampedZoom = min(maxZoom, max(minZoom, 1.0 / max(minSide, newSide)))
        let cx = newX + newSide * 0.5
        let cy = newY + newSide * 0.5
        let cropX = min(1.0, max(-1.0, (cx - 0.5) * 2.0))
        let cropY = min(1.0, max(-1.0, (cy - 0.5) * 2.0))
        return (cropX: cropX, cropY: cropY, zoom: clampedZoom)
    }

    /// Re-clamps pan offsets when zoom changes via slider so the crop box stays smoothly within bounds.
    public static func clampedPanForZoom(
        cropX: Double,
        cropY: Double,
        zoom: Double
    ) -> (cropX: Double, cropY: Double, zoom: Double) {
        let clampedZ = min(maxZoom, max(minZoom, zoom.isFinite ? zoom : minZoom))
        if abs(clampedZ - 1.0) < 1e-4 {
            return (0.0, 0.0, 1.0)
        }
        let rect = normalizedRect(cropX: cropX, cropY: cropY, zoom: clampedZ)
        let cx = rect.x + rect.size * 0.5
        let cy = rect.y + rect.size * 0.5
        return (
            cropX: min(1.0, max(-1.0, (cx - 0.5) * 2.0)),
            cropY: min(1.0, max(-1.0, (cy - 0.5) * 2.0)),
            zoom: clampedZ
        )
    }
}

// MARK: - Selected Zoom 3D Camera Presets (`sel.zoom_full`)

public enum Zoom3DTiltPreset: String, CaseIterable, Identifiable, Equatable, Sendable {
    case off
    case orbit
    case left
    case right

    public var id: String { rawValue }

    /// Serialized `AxcutZoomRegionModel.rotationPreset` value matching `openscreen-core::scene`.
    public var modelValue: String? {
        self == .off ? nil : rawValue
    }

    public static func from(rotationPreset: String?) -> Zoom3DTiltPreset {
        switch rotationPreset?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "orbit": return .orbit
        case "left": return .left
        case "right": return .right
        default: return .off
        }
    }

    public func label(french: Bool) -> String {
        switch self {
        case .off: return french ? "Aucun" : "Off"
        case .orbit: return french ? "Orbite" : "Orbit"
        case .left: return french ? "Gauche" : "Left"
        case .right: return french ? "Droite" : "Right"
        }
    }
}

// MARK: - Captions Catalog, Real LLM Translation & SRT/VTT Export (`cap.style_and_position` & `cap.translate_and_export`)

public struct CaptionLanguageOption: Identifiable, Equatable, Sendable {
    public let code: String
    public let label: String

    public var id: String { code }

    public init(code: String, label: String) {
        self.code = code
        self.label = label
    }
}

public struct CaptionAnchorOption: Identifiable, Equatable, Sendable {
    public let anchorV: String
    public let anchorH: String
    public let enLabel: String
    public let frLabel: String

    public var id: String { "\(anchorV)_\(anchorH)" }

    public func label(french: Bool) -> String {
        french ? frLabel : enLabel
    }

    public init(anchorV: String, anchorH: String, enLabel: String, frLabel: String) {
        self.anchorV = anchorV
        self.anchorH = anchorH
        self.enLabel = enLabel
        self.frLabel = frLabel
    }
}

public enum CaptionTranslationCatalog {
    public static let anchors: [CaptionAnchorOption] = [
        CaptionAnchorOption(anchorV: "top", anchorH: "left", enLabel: "↖ Top L", frLabel: "↖ Haut G"),
        CaptionAnchorOption(anchorV: "top", anchorH: "center", enLabel: "↑ Top", frLabel: "↑ Haut"),
        CaptionAnchorOption(anchorV: "top", anchorH: "right", enLabel: "↗ Top R", frLabel: "↗ Haut D"),
        CaptionAnchorOption(anchorV: "bottom", anchorH: "left", enLabel: "↙ Bot L", frLabel: "↙ Bas G"),
        CaptionAnchorOption(anchorV: "bottom", anchorH: "center", enLabel: "↓ Bottom", frLabel: "↓ Bas"),
        CaptionAnchorOption(anchorV: "bottom", anchorH: "right", enLabel: "↘ Bot R", frLabel: "↘ Bas D"),
    ]
    /// Canonical 18 target languages matching `crates/openscreen-app/src/settings_store.rs::TRANSLATION_LANGUAGES`.
    public static let languages: [CaptionLanguageOption] = [
        CaptionLanguageOption(code: "en", label: "English"),
        CaptionLanguageOption(code: "fr", label: "Français"),
        CaptionLanguageOption(code: "es", label: "Español"),
        CaptionLanguageOption(code: "de", label: "Deutsch"),
        CaptionLanguageOption(code: "it", label: "Italiano"),
        CaptionLanguageOption(code: "pt", label: "Português"),
        CaptionLanguageOption(code: "nl", label: "Nederlands"),
        CaptionLanguageOption(code: "pl", label: "Polski"),
        CaptionLanguageOption(code: "ru", label: "Русский"),
        CaptionLanguageOption(code: "ar", label: "العربية"),
        CaptionLanguageOption(code: "hi", label: "हिन्दी"),
        CaptionLanguageOption(code: "ja", label: "日本語"),
        CaptionLanguageOption(code: "ko", label: "한국어"),
        CaptionLanguageOption(code: "zh", label: "中文"),
        CaptionLanguageOption(code: "tr", label: "Türkçe"),
        CaptionLanguageOption(code: "sv", label: "Svenska"),
        CaptionLanguageOption(code: "id", label: "Bahasa Indonesia"),
        CaptionLanguageOption(code: "vi", label: "Tiếng Việt"),
    ]

    public static let fontFamilies: [String] = [
        "Inter",
        "Geist",
        "Oswald",
        "Georgia",
    ]

    public static let textColorSwatches: [String] = [
        "#ffffff",
        "#fde047",
        "#34d399",
        "#38bdf8",
        "#fb7185",
        "#111111",
    ]

    public static let plateColorSwatches: [String] = [
        "#000000",
        "#0f172a",
        "#1e1b4b",
        "#ffffff",
    ]

    public static func label(forCode code: String) -> String {
        let lower = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let exact = languages.first(where: { $0.code.lowercased() == lower }) {
            return exact.label
        }
        let base = lower.split(whereSeparator: { $0 == "-" || $0 == "_" }).first.map(String.init) ?? lower
        if let match = languages.first(where: { $0.code.lowercased() == base }) {
            return match.label
        }
        return code
    }
}

public struct TranslatableSegment: Equatable, Sendable {
    public let id: String
    public let text: String

    public init(id: String, text: String) {
        self.id = id
        self.text = text
    }
}

public struct TranslatableAssetBatch: Equatable, Sendable {
    public let assetId: String
    public let segments: [TranslatableSegment]

    public init(assetId: String, segments: [TranslatableSegment]) {
        self.assetId = assetId
        self.segments = segments
    }
}

public struct TranslationBatchCollection: Equatable, Sendable {
    public let batches: [TranslatableAssetBatch]
    public let alreadyTranslatedCount: Int

    public init(batches: [TranslatableAssetBatch], alreadyTranslatedCount: Int) {
        self.batches = batches
        self.alreadyTranslatedCount = alreadyTranslatedCount
    }
}

public enum CaptionTranslationError: Error, LocalizedError, Sendable {
    case noTranscriptSegments
    case unknownProvider(String)
    case missingEndpoint(String)
    case missingApiKey(String)
    case httpError(Int, String)
    case invalidResponse(String)

    public var errorDescription: String? {
        switch self {
        case .noTranscriptSegments:
            return "No transcript segments available to translate."
        case let .unknownProvider(id):
            return "Unknown AI provider '\(id)'. Check AI settings."
        case let .missingEndpoint(label):
            return "\(label) requires a Base URL in AI settings."
        case let .missingApiKey(label):
            return "Configure an API key for \(label) in AI settings to translate captions."
        case let .httpError(status, detail):
            if detail.isEmpty {
                return "Translation request failed with HTTP \(status)."
            }
            return "Translation failed (HTTP \(status)): \(detail)"
        case let .invalidResponse(detail):
            return "Could not parse translation response: \(detail)"
        }
    }
}

/// Real async LLM caption translation client sharing the exact configured provider, Keychain credentials,
/// wire protocol, and JSON segment-map schema used by `openscreen-app::transcript_ops::translate_segments_via_llm`.
public enum CaptionLLMTranslationService {
    public static func collectUntranslatedSegments(
        document: AxcutDocumentModel,
        existingTranslations: [String: CaptionTranslationModel],
        targetLanguageCode: String
    ) -> TranslationBatchCollection {
        var orderedTranscripts: [AxcutTranscriptModel] = []
        var seenAssets: Set<String> = []

        for clip in document.timeline.clips {
            if seenAssets.insert(clip.assetId).inserted,
               let tr = document.transcripts.first(where: { $0.assetId == clip.assetId }) {
                orderedTranscripts.append(tr)
            }
        }
        if orderedTranscripts.isEmpty {
            for tr in document.transcripts where seenAssets.insert(tr.assetId).inserted {
                orderedTranscripts.append(tr)
            }
        }
        if orderedTranscripts.isEmpty, let primary = document.transcript {
            orderedTranscripts.append(primary)
        }

        let existingEntry = existingTranslations[targetLanguageCode]
        var batches: [TranslatableAssetBatch] = []
        var alreadyCount = 0

        for tr in orderedTranscripts {
            let assetMap = existingEntry?.byAsset[tr.assetId]
            var segs: [TranslatableSegment] = []

            if !tr.segments.isEmpty {
                for seg in tr.segments where seg.kind == .speech {
                    let clean = seg.text.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !clean.isEmpty else { continue }
                    if let existing = assetMap?[seg.id],
                       !existing.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        alreadyCount += 1
                    } else {
                        segs.append(TranslatableSegment(id: seg.id, text: clean))
                    }
                }
            } else if !tr.words.isEmpty {
                let segId = tr.words.first?.segmentId ?? "seg_0"
                if let existing = assetMap?[segId],
                   !existing.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    alreadyCount += 1
                } else {
                    let joined = tr.words
                        .map { $0.text.trimmingCharacters(in: .whitespacesAndNewlines) }
                        .filter { !$0.isEmpty }
                        .joined(separator: " ")
                    if !joined.isEmpty {
                        segs.append(TranslatableSegment(id: segId, text: joined))
                    }
                }
            }

            if !segs.isEmpty {
                batches.append(TranslatableAssetBatch(assetId: tr.assetId, segments: segs))
            }
        }

        return TranslationBatchCollection(batches: batches, alreadyTranslatedCount: alreadyCount)
    }

    public static func resolveEndpointURL(
        provider: AIProviderDefinitionDTO,
        baseUrlOverride: String?
    ) -> URL? {
        let overrideTrimmed = baseUrlOverride?.trimmingCharacters(in: .whitespacesAndNewlines)
        let rawBase: String?
        if let overrideTrimmed, !overrideTrimmed.isEmpty {
            rawBase = overrideTrimmed
        } else {
            rawBase = provider.baseUrl?.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        guard var base = rawBase, !base.isEmpty else { return nil }
        while base.hasSuffix("/") {
            base.removeLast()
        }
        let endpoint: String
        switch provider.wireProtocol {
        case .anthropic:
            if base.hasSuffix("/v1/messages") {
                endpoint = base
            } else if base.hasSuffix("/v1") {
                endpoint = "\(base)/messages"
            } else {
                endpoint = "\(base)/v1/messages"
            }
        case .openAi:
            if base.hasSuffix("/chat/completions") {
                endpoint = base
            } else {
                endpoint = "\(base)/chat/completions"
            }
        }
        return URL(string: endpoint)
    }

    public static func buildRequest(
        provider: AIProviderDefinitionDTO,
        model: String,
        apiKey: String,
        baseUrlOverride: String?,
        targetLanguageLabel: String,
        segments: [TranslatableSegment]
    ) throws -> URLRequest {
        guard let url = resolveEndpointURL(provider: provider, baseUrlOverride: baseUrlOverride) else {
            throw CaptionTranslationError.missingEndpoint(provider.label)
        }

        let payloadArray = segments.map { ["id": $0.id, "text": $0.text] }
        let payloadData = try JSONSerialization.data(withJSONObject: payloadArray, options: [])
        let payloadJSON = String(decoding: payloadData, as: UTF8.self)

        let systemPrompt = """
        You are a concise subtitle translator. Translate every JSON item's `text` into \(targetLanguageLabel). Reply ONLY with a single raw JSON object mapping each `id` to its translated string, with no markdown fences.
        """

        let resolvedModel = model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? provider.defaultModel
            : model.trimmingCharacters(in: .whitespacesAndNewlines)

        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.timeoutInterval = 90
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")

        switch provider.wireProtocol {
        case .anthropic:
            if !apiKey.isEmpty {
                request.setValue(apiKey, forHTTPHeaderField: "x-api-key")
            }
            request.setValue("2023-06-01", forHTTPHeaderField: "anthropic-version")
            let body: [String: Any] = [
                "model": resolvedModel,
                "max_tokens": 4096,
                "stream": false,
                "system": systemPrompt,
                "messages": [
                    ["role": "user", "content": payloadJSON],
                ],
            ]
            request.httpBody = try JSONSerialization.data(withJSONObject: body, options: [])

        case .openAi:
            if !apiKey.isEmpty {
                let isFal = provider.id == "fal" || url.absoluteString.lowercased().contains("fal.run")
                request.setValue(isFal ? "Key \(apiKey)" : "Bearer \(apiKey)", forHTTPHeaderField: "Authorization")
            }
            let body: [String: Any] = [
                "model": resolvedModel,
                "stream": false,
                "temperature": 0.2,
                "messages": [
                    ["role": "system", "content": systemPrompt],
                    ["role": "user", "content": payloadJSON],
                ],
            ]
            request.httpBody = try JSONSerialization.data(withJSONObject: body, options: [])
        }

        return request
    }

    public static func extractResponseText(
        data: Data,
        wireProtocol: WireProtocolDTO
    ) throws -> String {
        guard let root = try JSONSerialization.jsonObject(with: data, options: []) as? [String: Any] else {
            throw CaptionTranslationError.invalidResponse("Expected JSON response object.")
        }
        switch wireProtocol {
        case .anthropic:
            if let content = root["content"] as? [[String: Any]] {
                let parts = content.compactMap { block -> String? in
                    guard (block["type"] as? String) == "text" else { return nil }
                    return block["text"] as? String
                }
                let joined = parts.joined()
                if !joined.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    return joined
                }
            }
            throw CaptionTranslationError.invalidResponse("Anthropic response contained no text block.")

        case .openAi:
            if let choices = root["choices"] as? [[String: Any]],
               let first = choices.first,
               let message = first["message"] as? [String: Any] {
                if let text = message["content"] as? String,
                   !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    return text
                }
                if let parts = message["content"] as? [[String: Any]] {
                    let joined = parts.compactMap { $0["text"] as? String }.joined()
                    if !joined.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        return joined
                    }
                }
            }
            throw CaptionTranslationError.invalidResponse("OpenAI response contained no message content.")
        }
    }

    public static func parseTranslationMap(from rawText: String) throws -> [String: String] {
        var cleaned = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.hasPrefix("```") {
            if let newlineIdx = cleaned.firstIndex(of: "\n") {
                cleaned = String(cleaned[cleaned.index(after: newlineIdx)...])
            } else {
                cleaned = cleaned.replacingOccurrences(of: "```json", with: "")
                    .replacingOccurrences(of: "```", with: "")
            }
        }
        if cleaned.hasSuffix("```") {
            cleaned = String(cleaned.dropLast(3))
        }
        cleaned = cleaned.trimmingCharacters(in: .whitespacesAndNewlines)

        let candidateData: Data
        if let direct = cleaned.data(using: .utf8),
           let parsed = try? JSONDecoder().decode([String: String].self, from: direct),
           !parsed.isEmpty {
            return parsed.mapValues { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        } else if let openBrace = cleaned.firstIndex(of: "{"),
                  let closeBrace = cleaned.lastIndex(of: "}"),
                  openBrace <= closeBrace {
            let slice = String(cleaned[openBrace...closeBrace])
            candidateData = Data(slice.utf8)
        } else {
            throw CaptionTranslationError.invalidResponse(String(cleaned.prefix(160)))
        }

        do {
            let decoded = try JSONDecoder().decode([String: String].self, from: candidateData)
            guard !decoded.isEmpty else {
                throw CaptionTranslationError.invalidResponse("Empty translation map.")
            }
            return decoded.mapValues { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        } catch let err as CaptionTranslationError {
            throw err
        } catch {
            throw CaptionTranslationError.invalidResponse(String(cleaned.prefix(160)))
        }
    }

    public static func translateBatches(
        batches: [TranslatableAssetBatch],
        targetLanguageLabel: String,
        llmConfig: LlmConfigDTO,
        providers: [AIProviderDefinitionDTO],
        secretStore: SecretStoreProtocol
    ) async throws -> [String: [String: String]] {
        guard !batches.isEmpty else {
            throw CaptionTranslationError.noTranscriptSegments
        }

        let providerId = llmConfig.provider.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let provider = providers.first(where: { $0.id == providerId }) else {
            throw CaptionTranslationError.unknownProvider(providerId.isEmpty ? "(none)" : providerId)
        }

        let keychainKey = (try? secretStore.getSecret(account: OpenScreenSecretAccounts.llmProvider(provider.id)))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let envKey = provider.envKeys
            .compactMap { ProcessInfo.processInfo.environment[$0]?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first(where: { !$0.isEmpty })
        let apiKey = (keychainKey?.isEmpty == false ? keychainKey : nil) ?? envKey ?? ""

        guard let endpointURL = resolveEndpointURL(provider: provider, baseUrlOverride: llmConfig.baseUrl) else {
            throw CaptionTranslationError.missingEndpoint(provider.label)
        }

        let hostLower = endpointURL.host?.lowercased() ?? ""
        let isLocalEndpoint = hostLower == "localhost" || hostLower == "127.0.0.1" || hostLower == "::1"
        if apiKey.isEmpty && !isLocalEndpoint {
            throw CaptionTranslationError.missingApiKey(provider.label)
        }

        var translatedByAsset: [String: [String: String]] = [:]
        for batch in batches {
            let request = try buildRequest(
                provider: provider,
                model: llmConfig.model,
                apiKey: apiKey,
                baseUrlOverride: llmConfig.baseUrl,
                targetLanguageLabel: targetLanguageLabel,
                segments: batch.segments
            )
            let (data, response) = try await URLSession.shared.data(for: request)
            if let http = response as? HTTPURLResponse, !(200...299).contains(http.statusCode) {
                let rawErr = String(data: data, encoding: .utf8)?
                    .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                throw CaptionTranslationError.httpError(http.statusCode, String(rawErr.prefix(200)))
            }
            let responseText = try extractResponseText(data: data, wireProtocol: provider.wireProtocol)
            let segMap = try parseTranslationMap(from: responseText)
            translatedByAsset[batch.assetId] = segMap
        }
        return translatedByAsset
    }
}

// MARK: - Subtitle File Export (`NSSavePanel` for SRT & WebVTT)

@MainActor
public enum CaptionFileExportService {
    public enum SubtitleFormat: String, Sendable {
        case srt
        case vtt
    }

    public static func suggestedFilename(
        projectTitle: String,
        languageCode: String?,
        format: SubtitleFormat
    ) -> String {
        let invalidChars = CharacterSet(charactersIn: "/:\\*?\"<>|\n\r\t")
        let parts = projectTitle
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .components(separatedBy: invalidChars)
        let base = parts.joined(separator: "_").trimmingCharacters(in: .whitespacesAndNewlines)
        let stem = base.isEmpty ? "captions" : base
        let langSuffix: String = {
            guard let code = languageCode?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !code.isEmpty else { return "" }
            return ".\(code)"
        }()
        return "\(stem)\(langSuffix).\(format.rawValue)"
    }

    /// Presents `NSSavePanel` and writes valid UTF-8 `.srt` or `.vtt` subtitle output.
    /// Returns `.success(nil)` if the user cancelled the save panel.
    public static func exportWithSavePanel(
        cues: [CaptionExportCue],
        projectTitle: String,
        languageCode: String?,
        format: SubtitleFormat
    ) -> Result<URL?, Error> {
        let content: String
        switch format {
        case .srt:
            content = CaptionSubtitleExporter.exportSRT(cues: cues)
        case .vtt:
            content = CaptionSubtitleExporter.exportVTT(cues: cues)
        }
        guard !cues.isEmpty, !content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return .failure(
                NSError(
                    domain: "OpenScreenCaptionsExport",
                    code: 1,
                    userInfo: [NSLocalizedDescriptionKey: "No caption lines available to export."]
                )
            )
        }

        let panel = NSSavePanel()
        panel.canCreateDirectories = true
        panel.isExtensionHidden = false
        panel.nameFieldStringValue = suggestedFilename(
            projectTitle: projectTitle,
            languageCode: languageCode,
            format: format
        )
        let extType = UTType(filenameExtension: format.rawValue) ?? .plainText
        panel.allowedContentTypes = [extType]

        guard panel.runModal() == .OK, let destination = panel.url else {
            return .success(nil)
        }
        do {
            try content.write(to: destination, atomically: true, encoding: .utf8)
            return .success(destination)
        } catch {
            return .failure(error)
        }
    }
}

// MARK: - v2.5 Background Gradients, Color Palette & One-Color Gradient Builder

/// Canonical v2.5 background catalog matching `src/components/ai-edition/RightPanes.tsx:267-303`
/// and `src/lib/gradientBuilder.ts:10-63`.
public enum BackgroundPaletteCatalog {
    /// Exact 16 v2.5 gradient presets (rendered in an 8-column grid).
    public static let gradPresets: [String] = [
        "linear-gradient(135deg, #eaebed, #bcc0c6)",
        "linear-gradient(135deg, #3b82f6, #8b5cf6)",
        "linear-gradient(135deg, #8b5cf6, #ec4899)",
        "linear-gradient(135deg, #f97316, #ec4899)",
        "linear-gradient(135deg, #f59e0b, #f97316)",
        "linear-gradient(135deg, #10b981, #3b82f6)",
        "linear-gradient(135deg, #22c55e, #10b981)",
        "linear-gradient(135deg, #6b7280, #16171d)",
        "linear-gradient(135deg, #ec4899, #ef4444)",
        "linear-gradient(135deg, #3b82f6, #22c55e)",
        "linear-gradient(135deg, #8b5cf6, #3b82f6)",
        "linear-gradient(135deg, #f59e0b, #ef4444)",
        "linear-gradient(135deg, #16171d, #1e293b)",
        "linear-gradient(135deg, #34d399, #3b82f6)",
        "linear-gradient(135deg, #ef4444, #8b5cf6)",
        "linear-gradient(135deg, #bcc0c6, #eaebed)",
    ]

    /// Legacy 4 macOS CSS gradients retained ONLY for backwards-compatible project hydration.
    public static let legacyFourGradPresets: [String] = [
        "linear-gradient(135deg, #1e293b 0%, #0f172a 100%)",
        "linear-gradient(135deg, #312e81 0%, #1e1b4b 100%)",
        "linear-gradient(135deg, #064e3b 0%, #0f172a 100%)",
        "linear-gradient(135deg, #7c2d12 0%, #1c1917 100%)",
    ]

    /// Exact 16 v2.5 solid color swatches (rendered in an 8-column grid).
    public static let colorPalette: [String] = [
        "#16171d",
        "#6b7280",
        "#bcc0c6",
        "#eaebed",
        "#ffffff",
        "#10b981",
        "#0ea371",
        "#34d399",
        "#f59e0b",
        "#ef4444",
        "#3b82f6",
        "#8b5cf6",
        "#ec4899",
        "#f97316",
        "#22c55e",
        "#1e293b",
    ]

    /// Normalizes a `#rgb` or `#rrggbb` string (with or without leading `#`) to lowercase `#rrggbb`.
    public static func normalizeHex(_ raw: String) -> String? {
        let stripped = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "#"))
            .lowercased()
        let expanded: String
        if stripped.count == 3 {
            expanded = stripped.map { "\($0)\($0)" }.joined()
        } else if stripped.count == 6 {
            expanded = stripped
        } else {
            return nil
        }
        guard expanded.allSatisfy({ ("0"..."9").contains($0) || ("a"..."f").contains($0) }) else {
            return nil
        }
        return "#\(expanded)"
    }

    public static func rgbComponents(from hex: String) -> (r: Int, g: Int, b: Int)? {
        guard let norm = normalizeHex(hex),
              let val = UInt32(norm.dropFirst(), radix: 16) else {
            return nil
        }
        return (
            r: Int((val >> 16) & 0xFF),
            g: Int((val >> 8) & 0xFF),
            b: Int(val & 0xFF)
        )
    }

    public static func hexString(r: Int, g: Int, b: Int) -> String {
        let cr = min(255, max(0, r))
        let cg = min(255, max(0, g))
        let cb = min(255, max(0, b))
        return String(format: "#%02x%02x%02x", cr, cg, cb)
    }

    public static func hexString(from nsColor: NSColor) -> String {
        guard let srgb = nsColor.usingColorSpace(.sRGB) else { return "#3b82f6" }
        let r = Int((min(1.0, max(0.0, srgb.redComponent)) * 255.0).rounded())
        let g = Int((min(1.0, max(0.0, srgb.greenComponent)) * 255.0).rounded())
        let b = Int((min(1.0, max(0.0, srgb.blueComponent)) * 255.0).rounded())
        return hexString(r: r, g: g, b: b)
    }

    public static func swiftUIColor(hex: String, fallback: Color = Color(red: 0x3b / 255.0, green: 0x82 / 255.0, blue: 0xf6 / 255.0)) -> Color {
        guard let rgb = rgbComponents(from: hex) else { return fallback }
        return Color(
            red: Double(rgb.r) / 255.0,
            green: Double(rgb.g) / 255.0,
            blue: Double(rgb.b) / 255.0
        )
    }

    private static func rgbToHsl(r: Int, g: Int, b: Int) -> (h: Double, s: Double, l: Double) {
        let rn = Double(r) / 255.0
        let gn = Double(g) / 255.0
        let bn = Double(b) / 255.0
        let mx = max(rn, max(gn, bn))
        let mn = min(rn, min(gn, bn))
        let l = (mx + mn) / 2.0
        let d = mx - mn
        if d == 0.0 {
            return (0.0, 0.0, l * 100.0)
        }
        let s = d / (1.0 - abs(2.0 * l - 1.0))
        var h: Double
        if mx == rn {
            h = ((gn - bn) / d).truncatingRemainder(dividingBy: 6.0)
        } else if mx == gn {
            h = (bn - rn) / d + 2.0
        } else {
            h = (rn - gn) / d + 4.0
        }
        h = (h * 60.0 + 360.0).truncatingRemainder(dividingBy: 360.0)
        return (h, s * 100.0, l * 100.0)
    }

    private static func hslToHex(h: Double, s: Double, l: Double) -> String {
        let sn = s / 100.0
        let ln = l / 100.0
        let c = (1.0 - abs(2.0 * ln - 1.0)) * sn
        let hMod = ((h.truncatingRemainder(dividingBy: 360.0)) + 360.0).truncatingRemainder(dividingBy: 360.0)
        let x = c * (1.0 - abs((hMod / 60.0).truncatingRemainder(dividingBy: 2.0) - 1.0))
        let m = ln - c / 2.0
        let (rp, gp, bp): (Double, Double, Double)
        if hMod < 60.0 {
            (rp, gp, bp) = (c, x, 0.0)
        } else if hMod < 120.0 {
            (rp, gp, bp) = (x, c, 0.0)
        } else if hMod < 180.0 {
            (rp, gp, bp) = (0.0, c, x)
        } else if hMod < 240.0 {
            (rp, gp, bp) = (0.0, x, c)
        } else if hMod < 300.0 {
            (rp, gp, bp) = (x, 0.0, c)
        } else {
            (rp, gp, bp) = (c, 0.0, x)
        }
        return hexString(
            r: Int(((rp + m) * 255.0).rounded()),
            g: Int(((gp + m) * 255.0).rounded()),
            b: Int(((bp + m) * 255.0).rounded())
        )
    }

    /// Exact v2.5 `oneColorGradient(hex)` (`src/lib/gradientBuilder.ts:10-28`):
    /// 135°, HSL lightness clamped `[35, 85]`, stop 2 shifts hue `+18°` and lightness `±12%`.
    public static func oneColorGradient(hex: String) -> String {
        let norm = normalizeHex(hex) ?? "#3b82f6"
        guard let rgb = rgbComponents(from: norm) else {
            return "linear-gradient(135deg, #3b82f6, #8b5cf6)"
        }
        let (h, s, l) = rgbToHsl(r: rgb.r, g: rgb.g, b: rgb.b)
        let fromL = min(85.0, max(35.0, l))
        let toL = (fromL - 12.0 >= 35.0) ? (fromL - 12.0) : (fromL + 12.0)
        let from = hslToHex(h: h, s: s, l: fromL)
        let to = hslToHex(h: (h + 18.0).truncatingRemainder(dividingBy: 360.0), s: s, l: toL)
        return "linear-gradient(135deg, \(from), \(to))"
    }

    /// Builds a canonical 2-stop CSS linear gradient string.
    public static func customGradient(angleDeg: Double, startHex: String, endHex: String) -> String {
        let angle = Int(((angleDeg.isFinite ? angleDeg : 135.0).truncatingRemainder(dividingBy: 360.0) + 360.0)
            .truncatingRemainder(dividingBy: 360.0)
            .rounded())
        let c1 = normalizeHex(startHex) ?? "#3b82f6"
        let c2 = normalizeHex(endHex) ?? "#8b5cf6"
        return "linear-gradient(\(angle)deg, \(c1), \(c2))"
    }

    /// Extracts `(angleDeg, startHex, endHex)` from a CSS linear-gradient string.
    public static func gradientStops(_ css: String) -> (angleDeg: Double, startHex: String, endHex: String) {
        switch WebcamCustomBackgroundSpec.parse(css) {
        case let .gradient(angleDeg, startHex, endHex):
            return (
                angleDeg: angleDeg,
                startHex: normalizeHex(startHex) ?? "#3b82f6",
                endHex: normalizeHex(endHex) ?? "#8b5cf6"
            )
        case let .solid(hex):
            let norm = normalizeHex(hex) ?? "#3b82f6"
            return (135.0, norm, norm)
        case .image:
            return (135.0, "#3b82f6", "#8b5cf6")
        }
    }

    /// First color stop of a CSS gradient string (used to seed the one-color picker).
    public static func gradientSeedColor(_ css: String) -> String {
        gradientStops(css).startHex
    }

    /// Matches a CSS gradient string against the canonical 16 v2.5 presets (normalizing whitespace/case).
    public static func presetIndex(for css: String) -> Int? {
        let normalized = canonicalGradientKey(css)
        if let idx = gradPresets.firstIndex(where: { canonicalGradientKey($0) == normalized }) {
            return idx
        }
        return nil
    }

    private static func canonicalGradientKey(_ css: String) -> String {
        let parsed = gradientStops(css)
        return "\(Int(parsed.angleDeg.rounded()))|\(parsed.startHex)|\(parsed.endHex)"
    }

    /// Renders a CSS `linear-gradient(...)` into a SwiftUI `LinearGradient` respecting angle and stops.
    public static func swiftUIGradient(from css: String) -> LinearGradient {
        let stops = gradientStops(css)
        let rad = stops.angleDeg * .pi / 180.0
        let dx = sin(rad)
        let dy = -cos(rad)
        let start = UnitPoint(x: 0.5 - dx * 0.5, y: 0.5 - dy * 0.5)
        let end = UnitPoint(x: 0.5 + dx * 0.5, y: 0.5 + dy * 0.5)
        return LinearGradient(
            colors: [swiftUIColor(hex: stops.startHex), swiftUIColor(hex: stops.endHex)],
            startPoint: start,
            endPoint: end
        )
    }
}

// MARK: - v2.5 Aspect Ratio `Auto` / `Original` & Recording Fill Availability

public struct NativeFormatOption: Identifiable, Equatable, Sendable {
    public let token: String
    public let width: Int
    public let height: Int

    public var id: String { token }

    public var label: String {
        "\(token) · \(width)×\(height)"
    }

    public init(token: String, width: Int, height: Int) {
        self.token = token
        self.width = width
        self.height = height
    }
}

public enum FormatFillAvailability: Equatable, Sendable {
    case available
    case sameAspect
    case unsupportedLayout
    case deviceFrame
    case auto
}

/// Canonical v2.5 output format helpers matching `src/lib/ai-edition/document/outputFormat.ts`
/// and `src/components/ai-edition/RightPanes.tsx:2385-2534`.
public enum OutputFormatHelper {
    /// Exact 7 fixed aspect ratios in v2.5 4×2 grid order (following `"auto"` in slot 0).
    public static let fixedPresets: [String] = [
        "16:9",
        "9:16",
        "1:1",
        "4:3",
        "4:5",
        "16:10",
        "10:16",
    ]

    public static let aspectTolerance: Double = 0.01

    public static func gcd(_ a: Int, _ b: Int) -> Int {
        var x = abs(a)
        var y = abs(b)
        while y != 0 {
            let t = x % y
            x = y
            y = t
        }
        return max(1, x)
    }

    public static func toAspectRatioToken(width: Int, height: Int) -> String {
        let w = max(2, width)
        let h = max(2, height)
        let g = gcd(w, h)
        return "\(w / g):\(h / g)"
    }

    public static func parseAspectRatioValue(_ token: String) -> Double? {
        let trimmed = token.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = trimmed.split(separator: ":")
        guard parts.count == 2,
              let w = Double(parts[0]),
              let h = Double(parts[1]),
              w > 0, h > 0 else {
            return nil
        }
        return w / h
    }

    /// Post-crop, post-rotation effective dimensions for a single clip.
    public static func clipEffectiveDimensions(
        clip: AxcutClipModel,
        assets: [AxcutAssetModel]
    ) -> (width: Int, height: Int)? {
        guard let video = assets.first(where: { $0.id == clip.assetId })?.video,
              video.width > 0, video.height > 0 else {
            return nil
        }
        let cropW = clip.cropRegion.map { max(0.05, min(1.0, $0.width)) } ?? 1.0
        let cropH = clip.cropRegion.map { max(0.05, min(1.0, $0.height)) } ?? 1.0
        var rw = max(2, Int((Double(video.width) * cropW).rounded()))
        var rh = max(2, Int((Double(video.height) * cropH).rounded()))
        if let rot = clip.rotation, rot == 90 || rot == 270 {
            swap(&rw, &rh)
        }
        return (rw, rh)
    }

    /// Distinct post-crop clip shapes across the timeline, storing concrete `"W:H"` tokens.
    public static func collectNativeFormats(
        clips: [AxcutClipModel],
        assets: [AxcutAssetModel]
    ) -> [NativeFormatOption] {
        var seenTokens: Set<String> = []
        var options: [NativeFormatOption] = []
        for clip in clips {
            guard let dims = clipEffectiveDimensions(clip: clip, assets: assets) else { continue }
            let token = toAspectRatioToken(width: dims.width, height: dims.height)
            if seenTokens.insert(token).inserted {
                options.append(NativeFormatOption(token: token, width: dims.width, height: dims.height))
            }
        }
        return options
    }

    /// True iff all clips with known dimensions share the exact same effective pixel size (within 1px),
    /// matching `isAutoFormatAvailable` in `outputFormat.ts`.
    public static func isAutoFormatAvailable(
        clips: [AxcutClipModel],
        assets: [AxcutAssetModel]
    ) -> Bool {
        var firstDims: (Int, Int)?
        for clip in clips {
            guard let dims = clipEffectiveDimensions(clip: clip, assets: assets) else { continue }
            if let first = firstDims {
                if abs(first.0 - dims.width) > 1 || abs(first.1 - dims.height) > 1 {
                    return false
                }
            } else {
                firstDims = (dims.width, dims.height)
            }
        }
        return true
    }

    /// Live `W×H` dimensions when `Auto` is available and at least one clip has valid dimensions.
    public static func autoResolvedDimensions(
        clips: [AxcutClipModel],
        assets: [AxcutAssetModel]
    ) -> (width: Int, height: Int)? {
        guard isAutoFormatAvailable(clips: clips, assets: assets) else { return nil }
        for clip in clips {
            if let dims = clipEffectiveDimensions(clip: clip, assets: assets) {
                return dims
            }
        }
        return nil
    }

    /// Exact v2.5 `formatFillAvailability` gating for the `Recording: Whole | Follow cursor` control.
    /// Hidden whenever `Auto`/Original, device frame != none, camera layout is DualFrame/VerticalStack/CameraOnly,
    /// or every clip's aspect ratio already matches the target format within 1%.
    public static func formatFillAvailability(
        aspectRatio: String,
        clips: [AxcutClipModel],
        assets: [AxcutAssetModel],
        framePreset: FramePreset,
        layoutPreset: LayoutPresetModel
    ) -> FormatFillAvailability {
        let lower = aspectRatio.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower.isEmpty || lower == "auto" || lower == "original" || lower == "native" {
            return .auto
        }
        if framePreset != .none {
            return .deviceFrame
        }
        switch layoutPreset {
        case .dualFrame, .verticalStack, .cameraOnly:
            return .unsupportedLayout
        case .pictureInPicture, .noWebcam:
            break
        }
        guard let targetAr = parseAspectRatioValue(aspectRatio) else {
            return .sameAspect
        }
        var foundAnyClip = false
        for clip in clips {
            guard let dims = clipEffectiveDimensions(clip: clip, assets: assets),
                  dims.height > 0 else { continue }
            foundAnyClip = true
            let clipAr = Double(dims.width) / Double(dims.height)
            let relDiff = abs(clipAr - targetAr) / max(clipAr, targetAr)
            if relDiff > aspectTolerance {
                return .available
            }
        }
        return foundAnyClip ? .sameAspect : .sameAspect
    }
}

// MARK: - Cached One-Shot Webcam Thumbnail Segmentation (Inspector Live Preview)

/// Computes a one-shot transparent-background subject cutout `NSImage` for the Webcam Inspector
/// framing preview so Cutout, Blur, and Custom Wallpaper update live with zero re-segmentation
/// during interactive crop dragging.
/// Primary path: `NativeWebcamSegmenter` (ONNX, identical to export).
/// Fallback path: Apple Vision `VNGeneratePersonSegmentationRequest` (built into macOS 13+).
public enum WebcamThumbnailEffectCompositor {
    public static func segmentCutout(from image: NSImage, configDir: URL?) -> NSImage? {
        var rect = CGRect(origin: .zero, size: image.size)
        guard let cgImage = image.cgImage(forProposedRect: &rect, context: nil, hints: nil),
              cgImage.width > 0, cgImage.height > 0 else {
            return nil
        }

        if let onnxCutout = segmentViaOnnx(cgImage: cgImage, configDir: configDir) {
            return onnxCutout
        }
        return segmentViaVision(cgImage: cgImage)
    }

    private static func segmentViaOnnx(cgImage: CGImage, configDir: URL?) -> NSImage? {
        let modelPath = OnnxSegmentationProbe.resolveModelPath(configDir: configDir)
        let runtimePath = OnnxSegmentationProbe.resolveRuntimeDylibPath()
        guard let segmenter = try? NativeWebcamSegmenter(modelPath: modelPath, runtimePath: runtimePath) else {
            return nil
        }
        let width = cgImage.width
        let height = cgImage.height
        let bytesPerRow = width * 4
        var bgra = [UInt8](repeating: 0, count: bytesPerRow * height)
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGBitmapInfo(
            rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        )
        let drew: Bool = bgra.withUnsafeMutableBytes { rawBuf in
            guard let base = rawBuf.baseAddress,
                  let ctx = CGContext(
                    data: base,
                    width: width,
                    height: height,
                    bitsPerComponent: 8,
                    bytesPerRow: bytesPerRow,
                    space: colorSpace,
                    bitmapInfo: bitmapInfo.rawValue
                  ) else {
                return false
            }
            ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        guard drew else { return nil }
        var mask: [UInt8] = []
        do {
            try bgra.withUnsafeBufferPointer { buf in
                guard let base = buf.baseAddress else { return }
                try segmenter.segmentBGRA(
                    bytes: base,
                    width: width,
                    height: height,
                    bytesPerRow: bytesPerRow,
                    into: &mask
                )
            }
        } catch {
            return nil
        }
        guard mask.count == NativeWebcamSegmenter.maskByteCount else { return nil }
        return WebcamSegmentationController.applyMask(
            to: cgImage,
            mask: mask,
            maskWidth: NativeWebcamSegmenter.maskWidth,
            maskHeight: NativeWebcamSegmenter.maskHeight
        )
    }

    private static func segmentViaVision(cgImage: CGImage) -> NSImage? {
        let request = VNGeneratePersonSegmentationRequest()
        request.qualityLevel = .balanced
        request.outputPixelFormat = kCVPixelFormatType_OneComponent8
        let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
        do {
            try handler.perform([request])
        } catch {
            return nil
        }
        guard let maskBuffer = request.results?.first?.pixelBuffer else {
            return nil
        }
        CVPixelBufferLockBaseAddress(maskBuffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(maskBuffer, .readOnly) }
        let maskW = CVPixelBufferGetWidth(maskBuffer)
        let maskH = CVPixelBufferGetHeight(maskBuffer)
        let bpr = CVPixelBufferGetBytesPerRow(maskBuffer)
        guard maskW > 0, maskH > 0,
              let base = CVPixelBufferGetBaseAddress(maskBuffer)?.assumingMemoryBound(to: UInt8.self) else {
            return nil
        }
        var packed = [UInt8](repeating: 0, count: maskW * maskH)
        for row in 0..<maskH {
            let srcOffset = row * bpr
            let dstOffset = row * maskW
            for col in 0..<maskW {
                packed[dstOffset + col] = base[srcOffset + col]
            }
        }
        return WebcamSegmentationController.applyMask(
            to: cgImage,
            mask: packed,
            maskWidth: maskW,
            maskHeight: maskH
        )
    }
}

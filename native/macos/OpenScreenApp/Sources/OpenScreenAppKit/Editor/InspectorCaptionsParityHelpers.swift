import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers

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

    /// Persists Recording Fill (`Fit` / `Fill`) into `composition.formatFollowCursor`
    /// with undo history, Metal preview refresh, and core scene synchronization.
    func setRecordingFillMode(_ mode: RecordingFillMode) {
        let follow = (mode == .fill)
        mutateComposition { comp in
            comp.formatFollowCursor = follow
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

    /// Safely mutates a zoom region by stable ID (avoiding stale array indices).
    func updateZoomRegion(
        id: String,
        recordUndo: Bool = true,
        _ transform: (inout AxcutZoomRegionModel) -> Void
    ) {
        guard document.zoomRanges.contains(where: { $0.id == id }) else { return }
        if recordUndo {
            mutate { doc in
                guard let idx = doc.zoomRanges.firstIndex(where: { $0.id == id }) else { return }
                transform(&doc.zoomRanges[idx])
            }
        } else {
            guard let idx = document.zoomRanges.firstIndex(where: { $0.id == id }) else { return }
            transform(&document.zoomRanges[idx])
            dirty = true
            syncCoreDocumentFromModel()
        }
    }

    /// Safely mutates an annotation region by stable ID (supporting continuous drag without undo flood).
    func updateAnnotationRegion(
        id: String,
        recordUndo: Bool = true,
        _ transform: (inout AxcutAnnotationRegionModel) -> Void
    ) {
        guard document.annotations.contains(where: { $0.id == id }) else { return }
        if recordUndo {
            mutate { doc in
                guard let idx = doc.annotations.firstIndex(where: { $0.id == id }) else { return }
                transform(&doc.annotations[idx])
            }
        } else {
            guard let idx = document.annotations.firstIndex(where: { $0.id == id }) else { return }
            transform(&document.annotations[idx])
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

import Foundation
import OpenScreenCoreBridge
import SwiftUI

public enum TranscriptDirectionHelper {
    public static func isRTL(languageCode: String, textSample: String = "") -> Bool {
        let base = languageCode.split(whereSeparator: { $0 == "-" || $0 == "_" }).first.map(String.init)?.lowercased() ?? ""
        if base == "ar" || base == "fa" || base == "he" || base == "ur" {
            return true
        }
        return textSample.unicodeScalars.contains { scalar in
            (0x0590...0x08FF).contains(scalar.value)
        }
    }
}

public struct WhisperWordDTO: Codable, Equatable, Sendable {
    public let word: String
    public let start: Double
    public let end: Double
    public let probability: Double?
}

public struct WhisperSegmentDTO: Codable, Equatable, Sendable {
    public let id: Int?
    public let start: Double
    public let end: Double
    public let text: String
    public let words: [WhisperWordDTO]?
}

public struct WhisperInferenceResponseDTO: Codable, Equatable, Sendable {
    public let text: String
    public let language: String?
    public let segments: [WhisperSegmentDTO]?
}

/// Multipart HTTP client targeting loopback `whisper-stt-server` (`/inference`)
/// matching `crates/openscreen-core/src/stt.rs` (`TcpWhisperTransport`).
public final class WhisperSTTLoopbackClient: Sendable {
    public let host: String
    public let port: UInt16

    public init(host: String = "127.0.0.1", port: UInt16 = 8178) {
        self.host = host
        self.port = port
    }

    public func infer(
        audioData: Data,
        filename: String = "audio.wav",
        language: String = "auto",
        glossaryPrompt: String? = nil
    ) async throws -> WhisperInferenceResponseDTO {
        guard let url = URL(string: "http://\(host):\(port)/inference") else {
            throw URLError(.badURL)
        }
        let boundary = "OpenScreenBoundary-\(UUID().uuidString)"
        var body = Data()

        func appendField(name: String, value: String) {
            body.append(Data("--\(boundary)\r\n".utf8))
            body.append(Data("Content-Disposition: form-data; name=\"\(name)\"\r\n\r\n".utf8))
            body.append(Data("\(value)\r\n".utf8))
        }

        appendField(name: "response_format", value: "verbose_json")
        appendField(name: "language", value: language.isEmpty ? "auto" : language)
        if let glossaryPrompt, !glossaryPrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            appendField(name: "prompt", value: "Glossary: \(glossaryPrompt.trimmingCharacters(in: .whitespacesAndNewlines))")
        }

        body.append(Data("--\(boundary)\r\n".utf8))
        body.append(Data("Content-Disposition: form-data; name=\"file\"; filename=\"\(filename)\"\r\n".utf8))
        body.append(Data("Content-Type: application/octet-stream\r\n\r\n".utf8))
        body.append(audioData)
        body.append(Data("\r\n--\(boundary)--\r\n".utf8))

        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("multipart/form-data; boundary=\(boundary)", forHTTPHeaderField: "Content-Type")
        req.httpBody = body
        req.timeoutInterval = 60

        let (data, response) = try await URLSession.shared.data(for: req)
        if let http = response as? HTTPURLResponse, http.statusCode >= 400 {
            throw NSError(domain: "WhisperSTT", code: http.statusCode, userInfo: [NSLocalizedDescriptionKey: "whisper-stt-server HTTP \(http.statusCode)"])
        }
        return try JSONDecoder().decode(WhisperInferenceResponseDTO.self, from: data)
    }

    public static func toTranscriptModel(
        response: WhisperInferenceResponseDTO,
        assetId: String,
        fallbackLanguage: String
    ) -> AxcutTranscriptModel {
        let lang = response.language ?? fallbackLanguage
        var segments: [AxcutTranscriptSegmentModel] = []
        var words: [AxcutWordModel] = []
        var wordIdx = 0

        for (segIdx, seg) in (response.segments ?? []).enumerated() {
            let segId = "seg_\(segIdx + 1)"
            var segWordIds: [String] = []
            for w in seg.words ?? [] {
                let text = w.word.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !text.isEmpty else { continue }
                wordIdx += 1
                let wid = "w_\(wordIdx)"
                segWordIds.append(wid)
                words.append(
                    AxcutWordModel(
                        id: wid,
                        segmentId: segId,
                        startSec: w.start,
                        endSec: max(w.start + 0.02, w.end),
                        text: text,
                        originalText: nil,
                        source: .asr
                    )
                )
            }
            segments.append(
                AxcutTranscriptSegmentModel(
                    id: segId,
                    kind: .speech,
                    startSec: seg.start,
                    endSec: max(seg.start + 0.02, seg.end),
                    text: seg.text.trimmingCharacters(in: .whitespacesAndNewlines),
                    wordIds: segWordIds
                )
            )
        }
        return AxcutTranscriptModel(assetId: assetId, language: lang, segments: segments, words: words)
    }
}

/// Transcript & Captions Inspector pane backed by Rust `os_app_transcript_*`
/// (`15_inspector_transcript.png` & `16_inspector_captions.png`).
public struct TranscriptEditorView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore

    @Binding var showCaptionsSubpane: Bool
    @ObservedObject private var narration: NarrationModel
    private var openSettings: () -> Void
    @State private var captionFontSize: Double = 36
    @State private var captionPosition: String = "Bottom"

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        showCaptionsSubpane: Binding<Bool> = .constant(false),
        openSettings: @escaping () -> Void = {}
    ) {
        self.controller = controller
        self.narration = controller.narration
        self.i18n = i18n
        self.services = services
        self._showCaptionsSubpane = showCaptionsSubpane
        self.openSettings = openSettings
    }

    private var hasV9Transcripts: Bool {
        !controller.document.transcripts.isEmpty
    }

    public var body: some View {
        let p = services.palette
        VStack(alignment: .leading, spacing: 12) {
            if showCaptionsSubpane {
                captionsSubpane(palette: p)
            } else {
                transcriptSubpane(palette: p)
            }
        }
    }

    private var fr: Bool { i18n.currentLocale.hasPrefix("fr") }

    private var missingTranscript: AxcutAssetModel? {
        let doc = controller.document
        for clip in doc.timeline.clips where !doc.transcripts.contains(where: { $0.assetId == clip.assetId }) {
            if let asset = doc.assets.first(where: { $0.id == clip.assetId }), asset.audio != nil {
                return asset
            }
        }
        return nil
    }

    private func transcriptSubpane(palette p: ResolvedThemePalette) -> some View {
        VStack(spacing: 7) {
            if let asset = missingTranscript, !narration.busy {
                HStack {
                    Text(asset.label).lineLimit(1).font(.caption).foregroundStyle(p.muted)
                    Spacer()
                    Button(fr ? "Transcrire" : "Transcribe") {
                        narration.transcribe(path: asset.originalPath, duration: asset.durationSec ?? 0,
                            language: "auto", assetID: asset.id)
                    }
                    .controlSize(.small)
                }
                .padding(.horizontal, 12)
            }
            NarrationCanvas(model: narration, locale: i18n.currentLocale, palette: p)
                .frame(minHeight: 140, maxHeight: .infinity)
                .layoutPriority(1)
            if let error = narration.notice {
                Text(error).font(.caption).foregroundStyle(p.danger).lineLimit(3).help(error)
            }
            if let extra = narration.sheet?.shortageSec, extra > 0.001 {
                HStack {
                    Text(String(format: fr ? "Il manque %.1f s" : "%.1f s needed", extra))
                        .font(.caption).foregroundStyle(.orange)
                    Button(fr ? "Prolonger" : "Extend") { narration.perform(["extend": true]) }
                }
            }
            if let operation = narration.operation {
                HStack {
                    ProgressView().controlSize(.small)
                    Button(fr ? "Annuler" : "Cancel") { narration.cancel() }.controlSize(.small)
                    Text(operation).lineLimit(2).font(.caption)
                }
            }
            Divider()
            HStack(spacing: 8) {
                if narration.recording {
                    Button(fr ? "Annuler" : "Cancel") { narration.cancel() }.controlSize(.small)
                    Circle().fill(Color.red).frame(width: 8, height: 8)
                    Text(String(format: "%.1fs", narration.elapsed)).monospacedDigit()
                    ProgressView(value: Double(narration.level)).tint(p.brand)
                } else {
                    Button { narration.perform(["edit": ["op":"fill","voice":true,"camera":false] as [String:Any]]) } label: {
                        Label(fr ? "Voix" : "Voice", systemImage: "plus")
                    }
                    .help(fr ? "Ajouter la voix aux passages muets" : "Add voice to silent passages")
                    .disabled(narration.busy)
                    Button { narration.perform(["edit": ["op":"fill","voice":false,"camera":true] as [String:Any]]) } label: {
                        Label(fr ? "Caméra" : "Camera", systemImage: "plus")
                    }
                    .help(fr ? "Ajouter la caméra aux passages sans image" : "Add missing camera")
                    .disabled(narration.busy)
                    Spacer()
                }
                Button { narration.microphone(language: i18n.currentLocale) } label: {
                    Image(systemName: narration.recording ? "stop.fill" : "mic.fill")
                        .foregroundStyle(narration.recording ? Color.red : p.fg)
                        .frame(width: 22, height: 18)
                }
                .keyboardShortcut("m", modifiers: .control)
                .help(fr ? "Enregistrer · ⌃M" : "Record · ⌃M")
                .disabled(narration.operation != nil)
                if !narration.recording {
                    Button { narration.reviewMedia(store: services.secretStore) } label: {
                        Label(fr ? "Générer" : "Generate", systemImage: "sparkles")
                    }
                    .buttonStyle(.borderedProminent).tint(p.brand)
                    .disabled(narration.busy || (narration.sheet?.shortageSec ?? 0) > 0.001)
                }
            }
            .font(.system(size: 12, weight: .semibold))
            .controlSize(.regular)
            .padding(.horizontal, 11)
            .padding(.bottom, 10)
        }
        .onAppear { narration.reload(controller) }
        .onChange(of: controller.document) { _ in narration.reload(controller) }
        .onChange(of: controller.timelineSec) { position in
            if controller.playing || controller.isScrubbing { narration.editor?.followPlayback(position) }
        }
        .onChange(of: narration.operation) { progress in
            if progress == nil { narration.reload(controller) }
        }
        .onDisappear {
            if narration.recording { narration.finishRecording(language: i18n.currentLocale) }
        }
        .sheet(isPresented: $narration.reviewAudio) {
            VStack(alignment: .leading, spacing: 16) {
                Text(fr ? "Garder la voix enregistrée ?" : "Keep the recorded voice?").font(.headline)
                Text(fr ? "Le texte est déjà dans la transcription." : "The words are already in your transcript.")
                HStack {
                    Button(fr ? "Écouter" : "Listen") { narration.audition() }
                    Spacer()
                    Button(fr ? "Texte seul" : "Text only") { narration.keep(false) }
                    Button(fr ? "Garder la voix" : "Keep recording") { narration.keep(true) }
                        .buttonStyle(.borderedProminent).tint(p.brand)
                }
            }.padding(24).frame(width: 430).interactiveDismissDisabled()
        }
        .sheet(isPresented: Binding(get: { narration.review != nil }, set: { if !$0 { narration.review = nil } })) {
            if let review = narration.review {
                VStack(alignment: .leading, spacing: 16) {
                    Text(fr ? "Générer les médias" : "Generate media").font(.headline)
                    if let summary = review.summary { Text(summary) }
                    if let setup = review.setup { Text(setup).foregroundStyle(.orange) }
                    if review.paid == true {
                        Text(fr ? "Appels facturés par fal.ai" : "Paid fal.ai requests").foregroundStyle(.orange)
                    }
                    HStack {
                        Button(fr ? "Retour" : "Back") { narration.review = nil }
                        Spacer()
                        if review.ready {
                            Button(fr ? "Générer" : "Generate") { narration.generate(store: services.secretStore) }
                                .buttonStyle(.borderedProminent).tint(p.brand)
                        } else if review.setup != nil {
                            Button(fr ? "Réglages" : "Settings") {
                                narration.review = nil
                                openSettings()
                            }
                        }
                    }
                }.padding(24).frame(width: 430)
            }
        }
    }

    private func captionsSubpane(palette p: ResolvedThemePalette) -> some View {
        let hasTranscript = hasV9Transcripts
        return VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Show captions")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { !controller.document.timeline.captionRanges.isEmpty },
                    set: { enabled in
                        if enabled && hasTranscript {
                            let words = controller.transcriptWordsFromCore()
                            var ranges: [AxcutRangeModel] = []
                            var idx = 0
                            while idx < words.count {
                                let slice = words[idx..<min(words.count, idx + 5)]
                                if let first = slice.first, let last = slice.last {
                                    ranges.append(AxcutRangeModel(
                                        startSec: first.timelineStartSec,
                                        endSec: last.timelineEndSec,
                                        reason: slice.map(\.text).joined(separator: " ")
                                    ))
                                }
                                idx += 5
                            }
                            controller.mutate { $0.timeline.captionRanges = ranges }
                        } else {
                            controller.mutate { $0.timeline.captionRanges = [] }
                        }
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .disabled(!hasTranscript)
            }

            if !hasTranscript {
                Text("Captions are read from the media transcript. Transcribe this video to turn them on.")
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
                    .lineSpacing(2)
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10)
                            .strokeBorder(p.borderHi, style: StrokeStyle(lineWidth: 1, dash: [4]))
                    )
            }

            VStack(alignment: .leading, spacing: 8) {
                Text("Style")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fg2)
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 6), GridItem(.flexible(), spacing: 6)], spacing: 6) {
                    ForEach(["Classic", "Bold", "Minimal", "Light"], id: \.self) { styleName in
                        let active = captionPosition == styleName || (captionPosition == "Bottom" && styleName == "Classic")
                        Button(styleName) {
                            captionPosition = styleName
                        }
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 34)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
                    }
                }
            }

            VStack(alignment: .leading, spacing: 8) {
                Text("Language")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fg2)
                HStack(spacing: 8) {
                    HStack {
                        Text(controller.document.transcripts.first?.language ?? i18n.currentLocale)
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(p.fg)
                        Spacer()
                        LucideIconView("chevron-down", size: 13, strokeWidth: 2.0, fallback: "chevron.down")
                            .foregroundStyle(p.muted)
                    }
                    .padding(.horizontal, 10)
                    .frame(height: 34)
                    .frame(maxWidth: .infinity)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))

                    HStack(spacing: 5) {
                        LucideIconView("languages", size: 13, strokeWidth: 1.9, fallback: "globe")
                        Text("Translate")
                            .font(.system(size: 12.5, weight: .medium))
                    }
                    .foregroundStyle(p.muted)
                    .padding(.horizontal, 10)
                    .frame(height: 34)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                }
                Text("Translations are stored beside the transcript, never in it — the original text and its timings stay untouched.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
                    .lineSpacing(2)
            }
        }
    }
}

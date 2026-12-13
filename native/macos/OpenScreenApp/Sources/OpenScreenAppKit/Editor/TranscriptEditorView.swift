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

    @State private var showCaptionsSubpane: Bool = false
    @State private var searchQuery: String = ""
    @State private var editingWordKey: String?
    @State private var editingDraft: String = ""
    @State private var selectedLanguage: String = "auto"
    @State private var whisperPortText: String = "8178"
    @State private var isTranscribing: Bool = false
    @State private var statusBanner: String?
    @State private var captionFontSize: Double = 36
    @State private var captionPosition: String = "Bottom"

    public init(controller: AppDocumentController, i18n: LocalizationManager, services: AppServicesStore = .shared) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
    }

    private var rustWords: [TranscriptWordItemDTO] {
        let all = controller.transcriptWordsFromCore(lane: "recording")
        if searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return all
        }
        return all.filter { $0.text.localizedCaseInsensitiveContains(searchQuery) }
    }

    private var isTranscriptRTL: Bool {
        let lang = controller.document.transcripts.first?.language
            ?? controller.document.transcript?.language
            ?? i18n.currentLocale
        let sample = rustWords.prefix(5).map(\.text).joined(separator: " ")
        return TranscriptDirectionHelper.isRTL(languageCode: lang, textSample: sample)
    }

    public var body: some View {
        let p = services.palette
        VStack(alignment: .leading, spacing: 10) {
            // Subpane toggle: Transcript <-> Captions
            HStack {
                if showCaptionsSubpane {
                    Button {
                        showCaptionsSubpane = false
                    } label: {
                        HStack(spacing: 4) {
                            LucideIconView("chevron-left", size: 13, strokeWidth: 2.0, fallback: "chevron.left")
                            Text("Transcript")
                        }
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(p.fg2)
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    Spacer()
                } else {
                    TextField("Search words…", text: $searchQuery)
                        .textFieldStyle(.roundedBorder)
                        .controlSize(.small)

                    Button {
                        showCaptionsSubpane = true
                    } label: {
                        HStack(spacing: 4) {
                            LucideIconView("captions", size: 13, strokeWidth: 2.0, fallback: "captions.bubble")
                            Text("Captions")
                        }
                        .font(.system(size: 11.5, weight: .medium))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
            }

            if showCaptionsSubpane {
                captionsSubpane(palette: p)
            } else {
                transcriptSubpane(palette: p)
            }
        }
    }

    private func transcriptSubpane(palette p: ResolvedThemePalette) -> some View {
        let words = rustWords
        return VStack(alignment: .leading, spacing: 10) {
            // Quick actions powered by Rust `os_app_transcript_cut_fillers` & `os_app_transcript_cut_silences`
            HStack(spacing: 6) {
                Button("Cut Fillers") {
                    let added = controller.cutTranscriptFillersCore()
                    statusBanner = added > 0 ? "Trimmed \(added) filler word(s)" : "No untrimmed fillers found"
                }
                .buttonStyle(.bordered)
                .controlSize(.mini)

                Button("Cut Silences") {
                    let added = controller.cutTranscriptSilencesCore(minGapSec: 0.8)
                    statusBanner = added > 0 ? "Trimmed \(added) silence gap(s)" : "No silences >= 0.8s"
                }
                .buttonStyle(.bordered)
                .controlSize(.mini)

                Spacer()

                Button(isTranscribing ? "…" : "Transcribe") {
                    Task { await transcribeViaLoopback() }
                }
                .buttonStyle(.borderedProminent)
                .tint(p.brand)
                .controlSize(.mini)
                .disabled(isTranscribing)
            }

            if let statusBanner {
                Text(statusBanner)
                    .font(.caption2)
                    .foregroundStyle(p.brand)
            }

            if !words.isEmpty {
                ScrollView {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 52, maximum: 140), spacing: 4)], alignment: isTranscriptRTL ? .trailing : .leading, spacing: 5) {
                        ForEach(words) { word in
                            wordChip(word, palette: p)
                        }
                    }
                    .environment(\.layoutDirection, isTranscriptRTL ? .rightToLeft : .leftToRight)
                    .padding(8)
                }
                .background(p.surface2.opacity(0.45), in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
                .frame(minHeight: 190)

                HStack {
                    Text("\(words.count) words")
                        .font(.caption2)
                        .foregroundStyle(p.muted)
                    Spacer()
                    Text("Double-click to edit · Right-click to cut")
                        .font(.caption2)
                        .foregroundStyle(p.muted)
                }
            } else {
                VStack(spacing: 8) {
                    LucideIconView("file-text", size: 24, strokeWidth: 1.8, fallback: "doc.text")
                        .foregroundStyle(p.muted)
                    Text(i18n.string("transcript.empty"))
                        .font(.caption)
                        .foregroundStyle(p.muted)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity, minHeight: 180)
                .padding(14)
                .background(p.surface2.opacity(0.35), in: RoundedRectangle(cornerRadius: 10))
            }
        }
    }

    private func captionsSubpane(palette p: ResolvedThemePalette) -> some View {
        let hasWords = !controller.transcriptWordsFromCore().isEmpty
        return VStack(alignment: .leading, spacing: 12) {
            if !hasWords {
                Text("Transcribe your recording first to enable styled captions.")
                    .font(.caption)
                    .foregroundStyle(p.muted)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(p.surface2.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
            }

            Button("Generate Captions from Transcript") {
                let words = controller.transcriptWordsFromCore()
                guard !words.isEmpty else { return }
                // Group every 5 words into a caption cue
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
                statusBanner = "Generated \(ranges.count) caption cues"
            }
            .buttonStyle(.borderedProminent)
            .tint(p.brand)
            .controlSize(.small)
            .disabled(!hasWords)

            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text("Font size").font(.caption).foregroundStyle(p.fg2)
                    Spacer()
                    Text("\(Int(captionFontSize)) px")
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(p.muted)
                }
                Slider(value: $captionFontSize, in: 18...72)
                    .disabled(!hasWords)
            }

            Picker("Position", selection: $captionPosition) {
                Text("Top").tag("Top")
                Text("Center").tag("Center")
                Text("Bottom").tag("Bottom")
            }
            .pickerStyle(.segmented)
            .disabled(!hasWords)

            if !controller.document.timeline.captionRanges.isEmpty {
                Text("\(controller.document.timeline.captionRanges.count) active caption cues")
                    .font(.caption)
                    .foregroundStyle(p.brand)
            }
        }
    }

    @ViewBuilder
    private func wordChip(_ word: TranscriptWordItemDTO, palette p: ResolvedThemePalette) -> some View {
        let isActive = controller.timelineSec >= word.timelineStartSec && controller.timelineSec <= word.timelineEndSec
        if editingWordKey == word.id {
            TextField("", text: $editingDraft, onCommit: {
                controller.setTranscriptWordCore(assetId: word.assetId, wordId: word.wordId, text: editingDraft)
                editingWordKey = nil
            })
            .textFieldStyle(.roundedBorder)
            .frame(width: 90)
        } else {
            Text(word.text)
                .font(.system(size: 12, weight: isActive ? .semibold : .regular))
                .strikethrough(word.trimmed, color: p.danger)
                .foregroundStyle(word.trimmed ? p.muted : (isActive ? p.brand : (word.isFiller ? p.warn : p.fg)))
                .padding(.horizontal, 6)
                .padding(.vertical, 3)
                .background(
                    isActive ? p.accentSoft : (word.edited ? p.zoom.opacity(0.16) : p.surface2),
                    in: RoundedRectangle(cornerRadius: 5)
                )
                .onTapGesture(count: 2) {
                    editingWordKey = word.id
                    editingDraft = word.text
                }
                .onTapGesture {
                    controller.seek(to: word.timelineStartSec)
                }
                .contextMenu {
                    Button("Edit Word") {
                        editingWordKey = word.id
                        editingDraft = word.text
                    }
                    if word.edited {
                        Button("Revert to Original") {
                            controller.revertTranscriptWordCore(assetId: word.assetId, wordId: word.wordId)
                        }
                    }
                    Button(word.trimmed ? "Restore Word" : "Cut Word from Timeline") {
                        controller.toggleTranscriptTrimSpanCore(
                            assetId: word.assetId,
                            startSec: word.startSec,
                            endSec: word.endSec,
                            reason: "Cut word: \(word.text)"
                        )
                    }
                }
        }
    }

    private func transcribeViaLoopback() async {
        guard let asset = controller.document.assets.first else {
            statusBanner = "No media asset in project."
            return
        }
        isTranscribing = true
        statusBanner = nil
        defer { isTranscribing = false }

        let port = UInt16(whisperPortText) ?? 8178
        let url = URL(fileURLWithPath: asset.originalPath)

        if url.pathExtension.lowercased() == "wav", FileManager.default.fileExists(atPath: url.path) {
            let req = SttTranscribeRequestDTO(
                wavPath: url.path,
                host: "127.0.0.1",
                port: port,
                language: selectedLanguage,
                prompt: controller.document.project.vocabulary,
                backend: "whispercpp-metal",
                durationSec: asset.durationSec
            )
            if let coreResp = controller.transcribeCoreLoopback(request: req) {
                let segments = coreResp.segments.map { seg in
                    AxcutTranscriptSegmentModel(
                        id: seg.id,
                        kind: .speech,
                        startSec: seg.startSec,
                        endSec: seg.endSec,
                        text: seg.text,
                        wordIds: seg.words.map(\.id)
                    )
                }
                let words = coreResp.segments.flatMap { seg in
                    seg.words.map { w in
                        AxcutWordModel(
                            id: w.id,
                            segmentId: seg.id,
                            startSec: w.startSec,
                            endSec: w.endSec,
                            text: w.text,
                            originalText: nil,
                            source: .asr
                        )
                    }
                }
                let tr = AxcutTranscriptModel(
                    assetId: asset.id,
                    language: coreResp.detectedLanguage ?? (selectedLanguage == "auto" ? "en" : selectedLanguage),
                    segments: segments,
                    words: words
                )
                controller.mutate { doc in
                    doc.transcript = tr
                    doc.transcripts.removeAll { $0.assetId == asset.id }
                    doc.transcripts.append(tr)
                }
                return
            }
        }

        let client = WhisperSTTLoopbackClient(port: port)
        let mediaData = (try? Data(contentsOf: url)) ?? Data()
        do {
            let response = try await client.infer(
                audioData: mediaData,
                filename: url.lastPathComponent,
                language: selectedLanguage,
                glossaryPrompt: controller.document.project.vocabulary
            )
            let model = WhisperSTTLoopbackClient.toTranscriptModel(
                response: response,
                assetId: asset.id,
                fallbackLanguage: selectedLanguage == "auto" ? "en" : selectedLanguage
            )
            controller.mutate { doc in
                doc.transcript = model
                doc.transcripts.removeAll { $0.assetId == asset.id }
                doc.transcripts.append(model)
            }
        } catch {
            statusBanner = "whisper-stt-server (127.0.0.1:\(port)): \(error.localizedDescription)"
        }
    }
}

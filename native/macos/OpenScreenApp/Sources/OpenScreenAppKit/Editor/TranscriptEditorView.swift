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
    @State private var searchQuery: String = ""
    @State private var editingWordKey: String?
    @State private var editingDraft: String = ""
    @State private var selectedLanguage: String = "Français"
    @State private var whisperPortText: String = "8178"
    @State private var isTranscribing: Bool = false
    @State private var statusBanner: String?
    @State private var captionFontSize: Double = 36
    @State private var captionPosition: String = "Bottom"

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        showCaptionsSubpane: Binding<Bool> = .constant(false)
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self._showCaptionsSubpane = showCaptionsSubpane
    }

    private var hasV9Transcripts: Bool {
        !controller.document.transcripts.isEmpty
    }

    private var rustWords: [TranscriptWordItemDTO] {
        guard hasV9Transcripts else { return [] }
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
        VStack(alignment: .leading, spacing: 12) {
            if showCaptionsSubpane {
                captionsSubpane(palette: p)
            } else {
                transcriptSubpane(palette: p)
            }
        }
    }

    private func transcriptSubpane(palette p: ResolvedThemePalette) -> some View {
        let words = rustWords
        return Group {
            if words.isEmpty {
                // Exact `15_inspector_transcript.png` Empty State
                VStack(spacing: 12) {
                    LucideIconView("file-text", size: 28, strokeWidth: 1.7, fallback: "doc.text")
                        .foregroundStyle(p.muted.opacity(0.75))
                        .padding(.top, 18)

                    Text("No transcript yet")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)

                    Text("Transcribe uses local Whisper — runs on your computer, no data leaves the device.")
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                        .multilineTextAlignment(.center)
                        .lineSpacing(2)

                    Button {
                        Task { await transcribeViaLoopback() }
                    } label: {
                        Text(isTranscribing ? "Transcribing…" : "Transcribe now")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.accentOn)
                            .padding(.horizontal, 16)
                            .frame(height: 36)
                            .background(p.brand, in: RoundedRectangle(cornerRadius: 9))
                    }
                    .buttonStyle(.plain)
                    .disabled(isTranscribing)
                    .padding(.top, 4)
                    .padding(.bottom, 16)
                }
                .frame(maxWidth: .infinity)
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Select words and press Backspace to cut them from the video. Double-click a word to fix its text.")
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.muted)

                    if let statusBanner {
                        Text(statusBanner)
                            .font(.caption2)
                            .foregroundStyle(p.brand)
                    }

                    // Editorial flowing word stream backed by Rust `os_app_transcript_*`
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 54), spacing: 4)], alignment: .leading, spacing: 5) {
                        ForEach(words) { word in
                            let active = controller.timelineSec >= word.timelineStartSec && controller.timelineSec <= word.timelineEndSec
                            if editingWordKey == word.id {
                                TextField("", text: $editingDraft, onCommit: {
                                    controller.setTranscriptWordCore(assetId: word.assetId, wordId: word.wordId, text: editingDraft)
                                    editingWordKey = nil
                                })
                                .textFieldStyle(.plain)
                                .font(.system(size: 13))
                                .padding(.horizontal, 2)
                                .overlay(alignment: .bottom) { Rectangle().fill(p.brand).frame(height: 2) }
                            } else {
                                Text(word.text)
                                    .font(.system(size: 13, weight: word.trimmed ? .semibold : .regular))
                                    .strikethrough(word.trimmed, color: p.danger)
                                    .foregroundStyle(word.trimmed ? p.danger : p.fg)
                                    .overlay(alignment: .bottom) {
                                        if active {
                                            Rectangle().fill(p.brand).frame(height: 2)
                                        }
                                    }
                                    .onTapGesture(count: 2) {
                                        editingWordKey = word.id
                                        editingDraft = word.text
                                    }
                                    .onTapGesture(count: 1) {
                                        controller.seek(to: word.timelineStartSec)
                                    }
                                    .contextMenu {
                                        Button(word.trimmed ? "Restore word" : "Cut word from video") {
                                            controller.toggleTranscriptTrimSpanCore(
                                                assetId: word.assetId,
                                                startSec: word.timelineStartSec,
                                                endSec: word.timelineEndSec
                                            )
                                        }
                                        if word.edited {
                                            Button("Revert text edit") {
                                                controller.revertTranscriptWordCore(assetId: word.assetId, wordId: word.wordId)
                                            }
                                        }
                                    }
                            }
                        }
                    }
                    .environment(\.layoutDirection, isTranscriptRTL ? .rightToLeft : .leftToRight)
                }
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
                        Text(selectedLanguage)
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

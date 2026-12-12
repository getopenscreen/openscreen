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

public struct TranscriptEditorView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager

    @State private var searchQuery: String = ""
    @State private var editingWordId: String?
    @State private var editingDraft: String = ""
    @State private var selectedLanguage: String = "auto"
    @State private var whisperPortText: String = "8178"
    @State private var isTranscribing: Bool = false
    @State private var sttError: String?
    @State private var sttManifest: STTModelManifestDTO?

    public init(controller: AppDocumentController, i18n: LocalizationManager) {
        self.controller = controller
        self.i18n = i18n
    }

    private var transcript: AxcutTranscriptModel? {
        controller.document.transcript ?? controller.document.transcripts.first
    }

    private var isTranscriptRTL: Bool {
        let lang = transcript?.language ?? i18n.currentLocale
        let sample = transcript?.words.prefix(5).map(\.text).joined(separator: " ") ?? ""
        return TranscriptDirectionHelper.isRTL(languageCode: lang, textSample: sample)
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                TextField("Search words…", text: $searchQuery)
                    .textFieldStyle(.roundedBorder)

                Picker("Language", selection: $selectedLanguage) {
                    Text("Auto").tag("auto")
                    Text("EN").tag("en")
                    Text("FR").tag("fr")
                    Text("AR").tag("ar")
                    Text("FA").tag("fa")
                }
                .labelsHidden()
                .frame(width: 72)

                Button(isTranscribing ? "…" : "Transcribe") {
                    Task { await transcribeViaLoopback() }
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(isTranscribing)
            }

            if let sttError {
                Text(sttError)
                    .font(.caption2)
                    .foregroundStyle(.orange)
            }

            if let transcript, !transcript.words.isEmpty {
                ScrollView {
                    LazyVStack(alignment: isTranscriptRTL ? .trailing : .leading, spacing: 8) {
                        ForEach(transcript.segments) { segment in
                            segmentCard(segment, words: wordsForSegment(segment, in: transcript))
                        }
                    }
                    .environment(\.layoutDirection, isTranscriptRTL ? .rightToLeft : .leftToRight)
                }

                HStack {
                    Button("Generate Captions") {
                        controller.mutate { doc in
                            doc.timeline.captionRanges = transcript.segments.map {
                                AxcutRangeModel(startSec: $0.startSec, endSec: $0.endSec, reason: $0.text)
                            }
                        }
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)

                    Spacer()

                    Text("\(transcript.words.count) words · \(transcript.language.uppercased())")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
            } else {
                VStack(spacing: 8) {
                    Image(systemName: "text.bubble")
                        .font(.title)
                        .foregroundStyle(.secondary)
                    Text(i18n.string("transcript.empty"))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }

            if let sttManifest {
                Text("STT: \(sttManifest.models.map(\.id).joined(separator: ", "))")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
        }
        .task {
            if sttManifest == nil {
                sttManifest = try? OpenScreenEngine.sttModelManifest()
            }
        }
    }

    private func transcribeViaLoopback() async {
        guard let asset = controller.document.assets.first else {
            sttError = "No media asset in project."
            return
        }
        isTranscribing = true
        sttError = nil
        defer { isTranscribing = false }

        let port = UInt16(whisperPortText) ?? 8178
        let url = URL(fileURLWithPath: asset.originalPath)

        // Prefer shared Rust C-ABI `os_stt_transcribe_json` when WAV audio is on disk.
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
                controller.mutate { doc in
                    doc.transcript = AxcutTranscriptModel(
                        assetId: asset.id,
                        language: coreResp.detectedLanguage ?? (selectedLanguage == "auto" ? "en" : selectedLanguage),
                        segments: segments,
                        words: words
                    )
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
            }
        } catch {
            sttError = "whisper-stt-server (127.0.0.1:\(port)): \(error.localizedDescription)"
        }
    }

    private func wordsForSegment(_ segment: AxcutTranscriptSegmentModel, in transcript: AxcutTranscriptModel) -> [AxcutWordModel] {
        let filtered = transcript.words.filter { $0.segmentId == segment.id }
        if searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return filtered
        }
        return filtered.filter { $0.text.localizedCaseInsensitiveContains(searchQuery) }
    }

    private func segmentCard(_ segment: AxcutTranscriptSegmentModel, words: [AxcutWordModel]) -> some View {
        VStack(alignment: isTranscriptRTL ? .trailing : .leading, spacing: 6) {
            HStack {
                Text(String(format: "%.2fs – %.2fs", segment.startSec, segment.endSec))
                    .font(.system(.caption2, design: .monospaced))
                    .foregroundStyle(.secondary)
                Spacer()
                Text(isTranscriptRTL ? "RTL" : "LTR")
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(.secondary)
            }

            FlowWordWrap(words: words) { word in
                wordChip(word)
            }
        }
        .padding(8)
        .background(Color.secondary.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
    }

    @ViewBuilder
    private func wordChip(_ word: AxcutWordModel) -> some View {
        let isActive = controller.timelineSec >= word.startSec && controller.timelineSec <= word.endSec
        let isTrimmed = controller.document.timeline.trimRanges.contains {
            word.startSec >= $0.startSec - 0.02 && word.endSec <= $0.endSec + 0.02
        }

        if editingWordId == word.id {
            TextField("", text: $editingDraft, onCommit: {
                controller.updateWordText(wordId: word.id, newText: editingDraft)
                editingWordId = nil
            })
            .textFieldStyle(.roundedBorder)
            .frame(width: 90)
        } else {
            Text(word.text)
                .font(.caption.weight(isActive ? .bold : .regular))
                .strikethrough(isTrimmed, color: .red)
                .foregroundStyle(isTrimmed ? .secondary : (isActive ? Color.green : .primary))
                .padding(.horizontal, 6)
                .padding(.vertical, 3)
                .background(
                    isActive ? Color.green.opacity(0.16) : Color.secondary.opacity(0.12),
                    in: RoundedRectangle(cornerRadius: 5)
                )
                .onTapGesture(count: 2) {
                    editingWordId = word.id
                    editingDraft = word.text
                }
                .onTapGesture {
                    controller.seek(to: word.startSec)
                }
                .contextMenu {
                    Button("Edit Word") {
                        editingWordId = word.id
                        editingDraft = word.text
                    }
                    Button(isTrimmed ? "Restore Word" : "Cut Word from Timeline") {
                        controller.toggleTrimForWord(wordId: word.id)
                    }
                }
        }
    }
}

private struct FlowWordWrap<Content: View>: View {
    let words: [AxcutWordModel]
    @ViewBuilder let content: (AxcutWordModel) -> Content

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 54, maximum: 140), spacing: 4)], alignment: .leading, spacing: 4) {
            ForEach(words) { word in
                content(word)
            }
        }
    }
}

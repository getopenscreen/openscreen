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

public struct TranscriptEditorView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager

    @State private var searchQuery: String = ""
    @State private var editingWordId: String?
    @State private var editingDraft: String = ""
    @State private var selectedLanguage: String = "auto"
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
            HStack(spacing: 8) {
                TextField("Search words…", text: $searchQuery)
                    .textFieldStyle(.roundedBorder)

                Picker("Language", selection: $selectedLanguage) {
                    Text("Auto").tag("auto")
                    Text("English (en)").tag("en")
                    Text("Français (fr)").tag("fr")
                    Text("العربية (ar)").tag("ar")
                    Text("فارسی (fa)").tag("fa")
                }
                .labelsHidden()
                .frame(width: 110)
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
        // Adaptive grid keeps word chips crisp and bidirectional without GeometryReader layout loops.
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 54, maximum: 140), spacing: 4)], alignment: .leading, spacing: 4) {
            ForEach(words) { word in
                content(word)
            }
        }
    }
}

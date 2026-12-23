import SwiftUI

/// The live script and its captions are independent of any generation draft.
struct TranscriptWritingView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var narration: NarrationModel
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    let openSettings: () -> Void
    let openVoiceSettings: (() -> Void)?

    @State private var confirmRestore = false
    @State private var showGeneration = false

    private var fr: Bool { i18n.currentLocale.hasPrefix("fr") }

    private var missingTranscript: (clipID: String, asset: AxcutAssetModel, number: Int)? {
        let doc = controller.document
        let missing = doc.timeline.clips.enumerated().compactMap { index, clip -> (String, AxcutAssetModel, Int)? in
            guard clip.insertedSpeech == nil, clip.wordRefs.isEmpty,
                  doc.transcript?.assetId != clip.assetId,
                  !doc.transcripts.contains(where: { $0.assetId == clip.assetId }),
                  let asset = doc.assets.first(where: { $0.id == clip.assetId }), asset.audio != nil else { return nil }
            return (clip.id, asset, index + 1)
        }
        if case let .clip(id) = controller.selection, let selected = missing.first(where: { $0.0 == id }) {
            return selected
        }
        return missing.first
    }

    var body: some View {
        let p = services.palette
        VStack(spacing: 7) {
            NarrationCanvas(model: narration, locale: i18n.currentLocale, palette: p)
                .frame(minHeight: 140, maxHeight: .infinity)
                .layoutPriority(1)
            if let error = narration.notice {
                Text(error)
                    .font(.caption)
                    .foregroundStyle(p.muted)
                    .lineLimit(3)
                    .help(osNative: error)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
            }
            if let operation = narration.operation {
                HStack {
                    ProgressView().controlSize(.small)
                    Button(fr ? "Annuler" : "Cancel") { narration.cancel() }
                        .controlSize(.small)
                        .osInteractiveCursor()
                        .help(osNative: fr ? "Annuler l’opération en cours" : "Cancel current operation")
                    Text(operation).lineLimit(2).font(.caption)
                }
                .padding(.horizontal, 12)
            }
            Divider()
            if narration.recording { takeCard(p) } else {
            HStack(spacing: 8) {
                Menu {
                    if let target = missingTranscript {
                        Button(fr ? "Transcrire le clip" : "Transcribe clip") {
                            let langRaw = services.settings.ttsAudioConfig.sttLanguage
                                .trimmingCharacters(in: .whitespacesAndNewlines)
                            let sttLang = langRaw.isEmpty ? "auto" : langRaw
                            narration.transcribe(clipID: target.clipID, language: sttLang)
                        }
                        .disabled(narration.busy)
                    }
                    Divider()
                    Button(fr ? "Restaurer les originaux…" : "Restore originals…") {
                        confirmRestore = true
                    }.disabled(!narration.canRestore || narration.busy)
                    ForEach(narration.addedVoices, id: \.id) { voice in
                        Button(voice.title, role: .destructive) { narration.removeVoice(voice.id) }
                            .disabled(narration.busy)
                    }
                } label: { Image(systemName: "ellipsis.circle") }
                .menuStyle(.borderlessButton).fixedSize()
                .accessibilityLabel(fr ? "Options du transcript" : "Transcript options")
                Button { narration.toggleTake() } label: {
                    Label(fr ? "Enregistrer" : "Record", systemImage: "mic").frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                .osInteractiveCursor()
                .help(osNative: fr ? "Enregistrer votre voix" : "Record your voice")
                .disabled(narration.busy || narration.sheet == nil)
                Button {
                    showGeneration = narration.openReview(store: services.secretStore)
                } label: {
                    Label(fr ? "Générer…" : "Generate…", systemImage: "sparkles")
                }
                .buttonStyle(.osBorderedProminent).tint(p.brand)
                .disabled(narration.busy || narration.sheet == nil)
            }
            .font(.system(size: 12, weight: .semibold))
            .controlSize(.regular)
            .padding(.horizontal, 11)
            .padding(.bottom, 10)
            }
        }
        .onAppear { narration.reload(controller) }
        .onDisappear { narration.finishTake() }
        .onChange(of: controller.document) { _ in narration.reload(controller) }
        .onReceive(controller.clockStore.$timelineSec) { position in
            narration.editor?.followPlayback(position)
        }
        .onChange(of: controller.playing) { _ in narration.editor?.needsDisplay = true }
        .onChange(of: narration.operation) { progress in
            if progress == nil { narration.reload(controller) }
        }
        .confirmationDialog(fr ? "Restaurer les originaux ?" : "Restore originals?", isPresented: $confirmRestore, titleVisibility: .visible) {
            Button(fr ? "Restaurer" : "Restore", role: .destructive) { narration.restoreOriginals() }
            Button(fr ? "Annuler" : "Cancel", role: .cancel) {}
        } message: {
            Text(fr ? "Le script, ses coupes, ses insertions et les prises générées seront remplacés par les prises et transcriptions d’origine." :
                    "The script, its cuts, its insertions and the generated takes will be replaced by the original takes and transcripts.")
        }
        .sheet(isPresented: $showGeneration) {
            NarrationPreparationView(model: narration, store: services.secretStore, fr: fr, palette: p,
                                     openSettings: openVoiceSettings ?? openSettings)
        }
    }

    private func takeCard(_ p: ResolvedThemePalette) -> some View {
        let seconds = String(format: "%.1f s", narration.elapsed)
        return VStack(alignment: .leading, spacing: 8) {
            Label("\(fr ? "Enregistrement" : "Recording") · \(fr ? seconds.replacingOccurrences(of: ".", with: ",") : seconds)",
                  systemImage: "mic.fill")
                .font(.system(size: 12, weight: .semibold).monospacedDigit())
            ProgressView(value: narration.level).tint(p.brand)
                .accessibilityLabel(fr ? "Niveau du micro" : "Microphone level")
            Text(narration.takeHint).font(.caption).foregroundStyle(p.muted)
            HStack(spacing: 8) {
                Button { narration.cancelTake() } label: {
                    Text(fr ? "Annuler" : "Cancel").frame(maxWidth: .infinity)
                }.buttonStyle(.bordered)
                Button { narration.finishTake() } label: {
                    Text(fr ? "Terminer" : "Done").frame(maxWidth: .infinity)
                }.buttonStyle(.osBorderedProminent).tint(p.brand)
            }
            .font(.system(size: 12, weight: .semibold))
        }
        .padding(.horizontal, 11)
        .padding(.bottom, 10)
    }
}

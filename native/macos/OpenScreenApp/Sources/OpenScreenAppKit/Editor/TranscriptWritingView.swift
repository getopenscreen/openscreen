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

    var body: some View {
        let p = services.palette
        VStack(spacing: 7) {
            if let clip = narration.sheet?.untranscribed, !narration.busy {
                Button {
                    guard services.confirmSttModelDownloadIfNeeded(i18n: i18n) else { return }
                    let language = services.settings.ttsAudioConfig.sttLanguage
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                    narration.transcribe(clipID: clip, language: language.isEmpty ? "auto" : language)
                } label: {
                    Text(fr ? "Transcrire avec Whisper en local" : "Transcribe with local Whisper")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.osBordered)
                .osInteractiveCursor()
                .padding(.horizontal, 11)
            }
            let silenceCount = controller.transcriptSilenceCount
            if silenceCount > 0, !narration.busy, !narration.recording {
                let buttonLabel = i18n.string(
                    "settings.transcript.removeAllSilences",
                    fallback: "Remove all silences ({{n}})"
                ).replacingOccurrences(of: "{{n}}", with: "\(silenceCount)")
                let hint = i18n.string(
                    "settings.transcript.removeAllSilencesHint",
                    fallback: "Cut every [silence] pill out of the film in one step. Cmd+Z brings them all back."
                )
                Button {
                    controller.removeAllTranscriptSilences()
                } label: {
                    Label(buttonLabel, systemImage: "scissors")
                        .font(.system(size: 11.5, weight: .semibold))
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.osBordered)
                .osInteractiveCursor()
                .help(osNative: hint)
                .padding(.horizontal, 11)
            }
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
                .buttonStyle(.osBordered)
                .osInteractiveCursor()
                .help(osNative: fr ? "Enregistrer votre voix" : "Record your voice")
                .disabled(narration.busy || narration.sheet == nil)
                Button { narration.generate() } label: {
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
        .onAppear {
            narration.generate = { showGeneration = narration.openReview(store: services.secretStore) }
            narration.reload(controller)
        }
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
                }.buttonStyle(.osBordered)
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

import SwiftUI

/// The only step before anything is generated or paid.
struct NarrationPreparationView: View {
    @ObservedObject var model: NarrationModel
    let store: SecretStoreProtocol
    let fr: Bool
    let palette: ResolvedThemePalette
    let openSettings: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var editing = false
    @State private var confirmSimple = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(fr ? "Finaliser les modifications" : "Finalize changes").font(.headline)
            if !model.advanced { switches }
            VStack(alignment: .leading, spacing: 5) {
                Text(model.advanced ?
                     (fr ? "Préparation avancée" : "Advanced choices") :
                     (fr ? "Passages à modifier" : "Passages to change"))
                    .font(.caption).foregroundStyle(palette.muted)
                Text(model.plan?.summary ?? "")
                if let summary = model.jobs?.summary { Text(summary) }
                if let hint = model.jobs?.setup ?? model.notice { Text(hint).foregroundStyle(.orange) }
            }
            .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 16) {
                Button(model.advanced ?
                       (fr ? "Modifier la préparation avancée" : "Edit advanced choices") :
                       (fr ? "Contrôle avancé des voix et caméras" : "Advanced voice and camera control")) {
                    model.beginAdvanced()
                    editing = true
                }
                if model.advanced {
                    Button(fr ? "Revenir au mode simple…" : "Return to simple mode…") { confirmSimple = true }
                }
            }
            .buttonStyle(.link)
            HStack {
                Button(fr ? "Annuler" : "Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(action) {
                    if model.step == .settings {
                        model.resumeReviewAfterSettings = true
                        openSettings()
                    } else {
                        model.apply(store: store)
                    }
                    dismiss()
                }
                .buttonStyle(.osBorderedProminent).tint(palette.brand)
                .disabled(model.step == .nothing)
            }
        }
        .padding(22)
        .frame(width: 460)
        .foregroundStyle(palette.fg)
        .background(palette.surface)
        .sheet(isPresented: $confirmSimple) {
            VStack(alignment: .leading, spacing: 14) {
                Text(fr ? "Revenir au mode simple ?" : "Return to simple mode?")
                    .font(.headline)
                    .foregroundStyle(palette.fg)
                Text(fr ? "Les choix par passage seront remplacés par les réglages simples." :
                        "Per-passage choices will be replaced by the simple settings.")
                    .foregroundStyle(palette.muted)
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    Button(fr ? "Annuler" : "Cancel") { confirmSimple = false }
                        .keyboardShortcut(.cancelAction)
                    Spacer()
                    Button(fr ? "Réinitialiser mes choix" : "Reset my choices", role: .destructive) {
                        confirmSimple = false
                        model.returnToSimple(store: store)
                    }
                    .buttonStyle(.osBorderedProminent)
                    .tint(.red)
                }
            }
            .padding(20)
            .frame(width: 400)
            .background(palette.surface1)
        }
        .sheet(isPresented: $editing, onDismiss: { model.quote(store: store) }) {
            AdvancedNarrationView(model: model, fr: fr, palette: palette)
        }
    }

    private var action: String {
        switch model.step {
        case .generate: fr ? "Générer" : "Generate"
        case .settings: fr ? "Ouvrir les paramètres" : "Open settings"
        case .nothing, .apply: fr ? "Appliquer" : "Apply"
        }
    }

    /// Without a voice there is nothing for a camera to follow.
    private var switches: some View {
        VStack(spacing: 10) {
            row(fr ? "Générer les voix" : "Generate voices",
                model.voiceEnabled ?
                    (fr ? "Créer ou synchroniser les voix avec le texte." : "Create voices or sync them with the text.") :
                    (fr ? "Supprimer les voix décalées et leurs caméras." : "Remove mismatched voices and their cameras."),
                Binding(get: { model.voiceEnabled },
                        set: { model.setSwitches(voice: $0, camera: model.cameraEnabled, store: store) }))
            row(fr ? "Générer les caméras" : "Generate cameras",
                !model.voiceEnabled ?
                    (fr ? "Désactivé avec la voix. Les caméras concernées seront retirées." : "Off with the voice. Affected cameras will be removed.") :
                    model.cameraEnabled ?
                    (fr ? "Ajouter ou synchroniser les caméras avec la voix." : "Add cameras or sync them with the voice.") :
                    (fr ? "Supprimer les caméras décalées." : "Remove out-of-sync cameras."),
                Binding(get: { model.cameraEnabled },
                        set: { model.setSwitches(voice: model.voiceEnabled, camera: $0, store: store) }))
                .disabled(!model.voiceEnabled)
        }
    }

    private func row(_ title: String, _ detail: String, _ value: Binding<Bool>) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                Text(detail).font(.caption).foregroundStyle(palette.muted)
            }
            Spacer()
            Toggle(title, isOn: value).labelsHidden().toggleStyle(.switch)
        }
    }
}

/// The text is read-only here: going back to the transcript is how one edits it.
private struct AdvancedNarrationView: View {
    @ObservedObject var model: NarrationModel
    let fr: Bool
    let palette: ResolvedThemePalette
    @Environment(\.dismiss) private var dismiss
    @State private var height: CGFloat = 130

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(fr ? "Contrôle avancé" : "Advanced control").font(.headline)
            HStack(spacing: 20) {
                legend("voiceGap", fr ? "Voix à revoir" : "Voice to review")
                legend("cameraGap", fr ? "Caméra à revoir" : "Camera to review")
                legend("prepared", fr ? "Préparé" : "Prepared")
            }
            .font(.caption)
            NarrationCanvas(model: model, locale: fr ? "fr" : "en", palette: palette, reading: true) { height = $0 }
                .frame(height: min(420, max(130, height)))
            Text(fr ? "Traiter tous les passages désynchronisés" : "Handle every out-of-sync passage")
                .font(.caption).foregroundStyle(palette.muted)
            HStack {
                strategy(fr ? "Supprimer voix et caméra" : "Remove voice and camera", false, false)
                strategy(fr ? "Générer la voix seule" : "Generate voice only", true, false)
                strategy(fr ? "Générer voix et caméra" : "Generate voice and camera", true, true)
            }
            if let notice = model.notice { Text(notice).foregroundStyle(.orange) }
            HStack {
                Spacer()
                Button(fr ? "Retour au récapitulatif" : "Back to summary") { dismiss() }
                    .buttonStyle(.osBorderedProminent).tint(palette.brand)
                    // Escape closes the passage menu first.
                    .keyboardShortcut(model.plan?.selection == nil ? .cancelAction : nil)
            }
        }
        .padding(22)
        .frame(width: 720)
        .foregroundStyle(palette.fg)
        .background(palette.surface)
    }

    private func legend(_ status: String, _ label: String) -> some View {
        Text(label).underline(color: TranscriptWritingText.underline(status).map { Color(nsColor: $0) })
    }

    private func strategy(_ title: String, _ voice: Bool, _ camera: Bool) -> some View {
        Button { model.strategy(voice: voice, camera: camera) } label: { Text(title).frame(maxWidth: .infinity) }
    }
}

/// Voice and camera of the selected passage, shown right next to it.
struct PassageMenu: View {
    @ObservedObject var model: NarrationModel
    let fr: Bool
    var palette: ResolvedThemePalette = .loadFromRust(darkMode: true)

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(heading).font(.caption).foregroundStyle(palette.fg)
            choices(selection?.voice, present: selection?.hasVoice ?? true, locked: false,
                    keep: fr ? "Garder la voix" : "Keep voice",
                    without: fr ? "Rester sans voix" : "Stay without voice",
                    generate: fr ? "Générer la voix" : "Generate voice",
                    remove: fr ? "Supprimer la voix" : "Remove voice") { model.choose(voice: $0) }
            choices(selection?.camera, present: selection?.hasCamera ?? true, locked: noVoice,
                    keep: fr ? "Garder la caméra" : "Keep camera",
                    without: fr ? "Rester sans caméra" : "Stay without camera",
                    generate: fr ? "Générer la caméra" : "Generate camera",
                    remove: fr ? "Supprimer la caméra" : "Remove camera") { model.choose(camera: $0) }
        }
        .padding(12)
        .frame(width: 480)
        .foregroundStyle(palette.fg)
        .background(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(palette.surface1)
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .stroke(palette.border, lineWidth: 1)
                )
        )
    }

    private var selection: NarrationPlan.Selection? {
        model.plan?.selection.flatMap { $0.start < $0.end ? $0 : nil }
    }

    private var noVoice: Bool { selection?.voice == "remove" }

    private var heading: String {
        if noVoice {
            return fr ? "Supprimer la voix retire aussi la caméra du passage." : "Removing the voice also removes the camera."
        }
        if selection?.voice == nil || selection?.camera == nil {
            return fr ? "Sélection mixte. Les lignes sans choix ne changent pas." :
                "Mixed selection. Rows without a choice stay as they are."
        }
        return fr ? "Passage sélectionné" : "Selected passage"
    }

    private func choices(
        _ value: String?, present: Bool, locked: Bool, keep: String, without: String,
        generate: String, remove: String, choose: @escaping (String) -> Void
    ) -> some View {
        let first = value == nil ? (fr ? "Ne pas modifier" : "Leave as is") : present ? keep : without
        return HStack {
            ForEach([("keep", first), ("generate", generate), ("remove", remove)], id: \.0) { id, title in
                Toggle(isOn: Binding(get: { value == id }, set: { _ in choose(id) })) {
                    Text(title).frame(maxWidth: .infinity)
                }
                .toggleStyle(.button)
                .disabled(locked || id == "remove" && !present)
            }
        }
    }
}

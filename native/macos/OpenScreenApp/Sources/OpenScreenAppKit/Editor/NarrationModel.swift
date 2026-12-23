import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// A projection of the native document, never a second transcript store.
struct NarrationSheet: Decodable, Equatable {
    struct Piece: Decodable, Equatable {
        let start: Int
        let end: Int
        let clipId: String
        let startSec: Double
        let endSec: Double
        let sourceStartSec: Double
        let silence: Bool
        let erased: Bool
        var inserted: Bool? = nil
    }

    struct Cut: Decodable, Equatable {
        let clipId: String
        let sourceSec: Double
        let startSec: Double
        var text: String? = nil
    }

    let text: String
    var writingText: String? = nil
    let pieces: [Piece]
    let cuts: [Cut]
    var caret: Int? = nil
    var positionSec: Double? = nil
    struct SpeechSpan: Decodable, Equatable {
        let startSec: Double
        let endSec: Double
        let levels: [Float]
    }
    var speechPreview: [SpeechSpan]? = nil

    func at(_ index: Int) -> Piece? {
        pieces.last { $0.start <= index } ?? pieces.first
    }

    func position(_ index: Int) -> Double {
        guard let piece = at(index) else { return 0 }
        let count = max(1, piece.end - piece.start)
        let fraction = Double(min(count, max(0, index - piece.start))) / Double(count)
        return piece.startSec + (piece.endSec - piece.startSec) * fraction
    }

    /// Match Sheet::playhead over the immutable, already decoded projection.
    /// Exact boundaries belong to the next piece, except at the end of the sheet.
    func playhead(at time: Double) -> (piece: Piece, fraction: Double)? {
        guard time.isFinite, !pieces.isEmpty else { return nil }
        var lower = 0
        var upper = pieces.count - 1
        while lower < upper {
            let mid = lower + (upper - lower) / 2
            if pieces[mid].endSec <= time { lower = mid + 1 }
            else { upper = mid }
        }
        let piece = pieces[lower]
        let duration = max(piece.endSec - piece.startSec, 1e-6)
        return (piece, min(1, max(0, (time - piece.startSec) / duration)))
    }

    func offset(at time: Double) -> Int {
        guard let (piece, fraction) = playhead(at: time) else { return 0 }
        return piece.start + Int((Double(piece.end - piece.start) * fraction).rounded())
    }
}

/// Cocoa locations are UTF-16 offsets. Rust addresses Unicode scalar values.
struct NarrationIndices {
    private let offsets: [Int]
    private let decorations: [Int: Int]

    /// A cut occupies UTF-16 space on screen but zero scalars in the live script.
    /// Every click inside it resolves to its anchor in the editable text.
    init(_ text: String, decorations: [Int: Int] = [:]) {
        self.decorations = decorations
        var map = [0]
        map.reserveCapacity(text.utf8.count + 1)
        for scalar in text.unicodeScalars {
            let i = map.count - 1
            map.append(map[i] + (decorations[i] ?? 0) + scalar.utf16.count)
        }
        offsets = map
    }

    func utf16(_ scalar: Int) -> Int {
        let index = max(0, min(scalar, offsets.count - 1))
        return offsets[index] + (decorations[index] ?? 0)
    }

    func scalar(_ utf16: Int) -> Int {
        var low = 0
        var high = offsets.count
        while low + 1 < high {
            let mid = (low + high) / 2
            if offsets[mid] <= utf16 { low = mid } else { high = mid }
        }
        return low
    }

    func selection(_ range: NSRange) -> Range<Int> {
        scalar(range.location)..<scalar(NSMaxRange(range))
    }

    func range(_ piece: NarrationSheet.Piece) -> NSRange { range(piece.start, piece.end) }

    func range(_ from: Int, _ to: Int) -> NSRange {
        let start = utf16(from)
        let end = utf16(to) - (decorations[to] ?? 0)
        return NSRange(location: start, length: max(0, end - start))
    }
}

/// « Générer… » as computed by the shared core for one set of choices.
struct NarrationPlan: Decodable, Equatable {
    struct Mark: Decodable, Equatable {
        let start: Int
        let end: Int
        let status: String
    }

    /// No choice means that the selection mixes several of them.
    struct Selection: Decodable, Equatable {
        let start: Int
        let end: Int
        let voice: String?
        let camera: String?
        let hasVoice: Bool
        let hasCamera: Bool
    }

    let choices: [[String]]
    let marks: [Mark]
    let selection: Selection?
    let summary: String
    let empty: Bool
    let needsGeneration: Bool
}

/// The media jobs of a prepared document, before anything is sent or paid.
struct NarrationReview: Decodable, Equatable {
    let ready: Bool
    let setup: String?
    let reviewId: String?
    let summary: String?
    let paid: Bool?
}

@MainActor
final class NarrationModel: ObservableObject {
    @Published var sheet: NarrationSheet?
    @Published var notice: String?
    @Published var operation: String?
    weak var editor: NarrationTextView?
    weak var controller: AppDocumentController?
    private var project: (id: String, url: URL?)?
    var canRestore: Bool { controller?.document.originalNarration != nil }
    var busy: Bool { operation != nil }
    private var fr: Bool { LocalizationManager.shared.currentLocale.hasPrefix("fr") }

    // MARK: - Review

    // Rust owns every rule. This side only keeps the choices and the document
    // they were made on. The project changes once the user applies them.
    enum Step { case nothing, apply, generate, settings }

    @Published private(set) var plan: NarrationPlan?
    @Published private(set) var jobs: NarrationReview?
    @Published private(set) var voiceEnabled = true
    @Published private(set) var cameraEnabled = true
    /// Per-passage choices replace the two switches until an explicit reset.
    @Published private(set) var advanced = false
    private var planned: AxcutDocumentModel?
    private var prepared: String?
    private var choiceHistory: [[[String]]] = []

    /// What applying the plan would do, and the only button able to do it.
    var step: Step {
        guard let plan, !plan.empty, prepared != nil else { return .nothing }
        guard let jobs else { return .apply }
        if jobs.setup != nil { return .settings }
        return jobs.ready ? .generate : .nothing
    }

    /// Simple mode restarts from its switches. Advanced choices follow the text
    /// and only the passages that changed lose theirs.
    private func planRequest(_ change: [String: Any] = [:]) throws -> [String: Any] {
        var edit = change
        edit["op"] = "review"
        edit["fr"] = fr
        if advanced, let plan, let planned, let controller {
            edit["choices"] = change["choices"] ?? plan.choices
            if planned != controller.document {
                edit["previous"] = try JSONSerialization.jsonObject(with: JSONEncoder().encode(planned))
            }
        } else {
            edit["strategy"] = [voiceEnabled, cameraEnabled]
        }
        return ["edit": edit]
    }

    @discardableResult
    private func updatePlan(_ change: [String: Any] = [:]) -> Bool {
        guard let controller, !busy else { return false }
        do {
            let document = try OpenScreenDocument(json: controller.makeSnapshot())
            let raw = try NarrationCursor().step(document: document, request: planRequest(change))
            let next = try JSONDecoder().decode(NarrationPlan.self, from: Data(raw.utf8))
            if planned != controller.document { choiceHistory.removeAll() }
            planned = controller.document
            plan = next
            notice = nil
            return true
        } catch {
            notice = error.localizedDescription
            return false
        }
    }

    /// Changes made in advanced mode, one undo step each.
    private func choose(_ change: [String: Any]) {
        guard advanced, let before = plan?.choices else { return }
        if updatePlan(change), plan?.choices != before { choiceHistory.append(before) }
    }

    private func target(voice: String? = nil, camera: String? = nil) -> [String: Any]? {
        guard let selection = plan?.selection else { return nil }
        var pick: [String: Any] = ["start": selection.start, "end": selection.end]
        pick["voice"] = voice
        pick["camera"] = camera
        return pick
    }

    @discardableResult
    func openReview(store: SecretStoreProtocol) -> Bool {
        guard updatePlan() else { return false }
        quote(store: store)
        return true
    }

    func setSwitches(voice: Bool, camera: Bool, store: SecretStoreProtocol) {
        guard !advanced else { return }
        voiceEnabled = voice
        cameraEnabled = voice && camera
        openReview(store: store)
    }

    func beginAdvanced() {
        guard plan != nil else { return }
        advanced = true
        updatePlan()
    }

    func strategy(voice: Bool, camera: Bool) {
        var change: [String: Any] = ["strategy": [voice, camera]]
        change["pick"] = target()
        choose(change)
    }

    /// An empty range picks the whole passage around it.
    func pick(_ range: Range<Int>) {
        guard advanced else { return }
        updatePlan(["pick": ["start": range.lowerBound, "end": range.upperBound]])
    }

    func clearPick() {
        if plan?.selection != nil { updatePlan() }
    }

    func choose(voice: String? = nil, camera: String? = nil) {
        guard let pick = target(voice: voice, camera: camera) else { return }
        choose(["pick": pick])
    }

    func undoChoice() {
        guard advanced, let before = choiceHistory.popLast() else { return }
        var change: [String: Any] = ["choices": before]
        change["pick"] = target()
        updatePlan(change)
    }

    func returnToSimple(store: SecretStoreProtocol) {
        resetPlan()
        (voiceEnabled, cameraEnabled) = (true, true)
        openReview(store: store)
    }

    private func resetPlan() {
        plan = nil
        jobs = nil
        planned = nil
        prepared = nil
        choiceHistory.removeAll()
        advanced = false
    }

    /// Prepare the document and list its media jobs, without any side effect.
    func quote(store: SecretStoreProtocol) {
        jobs = nil
        prepared = nil
        guard !busy, let controller, let plan, !plan.empty else { return }
        // Normalize legacy default (`gemini`) to `fal` so the Rust bridge never throws a hardcoded provider error.
        let services = AppServicesStore.shared
        if services.settings.ttsAudioConfig.ttsProvider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() != "fal" {
            services.settings.ttsAudioConfig.ttsProvider = "fal"
            services.saveSettings()
        }
        do {
            let document = try OpenScreenDocument(json: controller.makeSnapshot())
            _ = try NarrationCursor().step(document: document, request: planRequest(["apply": true]))
            if plan.needsGeneration {
                let key = (try store.getSecret(account: OpenScreenSecretAccounts.llmProvider("fal")) ?? "")
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                jobs = key.isEmpty ? Self.makeMissingProviderReview(fr: fr) :
                    try JSONDecoder().decode(NarrationReview.self, from: Data(
                        NativeNarrationBatch().run(document: document, key: key, fr: fr).utf8))
            }
            prepared = try document.toJSON()
        } catch { notice = error.localizedDescription }
    }

    static func makeMissingProviderReview(fr: Bool) -> NarrationReview {
        NarrationReview(
            ready: false,
            setup: fr
                ? "Ajoutez votre clé API fal.ai dans Réglages IA → Voix & Synchro labiale pour générer la voix et la caméra."
                : "Add your fal.ai API key in AI Settings → Voice & Lip-Sync to generate voice and camera passages.",
            reviewId: nil,
            summary: nil,
            paid: false
        )
    }

    func apply(store: SecretStoreProtocol) {
        guard !busy, let controller, let prepared, planned == controller.document else { return }
        switch step {
        case .apply:
            do {
                publish(try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(prepared.utf8)), in: controller)
                reload(controller)
            } catch { notice = error.localizedDescription }
        case .generate: generate(prepared, store: store)
        case .nothing, .settings: break
        }
    }

    private func publish(_ document: AxcutDocumentModel, in owner: AppDocumentController) {
        owner.mutate { $0 = document }
        resetPlan()
        (voiceEnabled, cameraEnabled) = (true, true)
        stageHolds()
    }

    // MARK: - Originals and history

    func restoreOriginals() {
        if perform(["edit": ["op": "restoreOriginals"]]) != nil { resetPlan() }
    }

    func history(redo: Bool) {
        guard let controller else { return }
        if redo { controller.redo() } else { controller.undo() }
        reload(controller)
    }

    private var cursor = NarrationCursor()
    private var batch: NativeNarrationBatch?
    private var recognition: Task<Void, Never>?
    private var source: AxcutDocumentModel?
    private var holds: Task<Void, Never>?

    /// Real sound of each clip card, decoded away from the main thread.
    struct ClipWave: Decodable, Equatable {
        let clipId: String
        /// The voice, then every other sound. `others` is empty when there are none.
        let levels: [Double]
        let others: [Double]
    }
    @Published private(set) var waves: [ClipWave] = []
    private var heard: AxcutDocumentModel?
    private var listening: Task<Void, Never>?

    private func refreshWaves(_ owner: AppDocumentController) {
        guard heard != owner.document else { return }
        heard = owner.document
        listening?.cancel()
        listening = Task { [weak self] in
            // Typing changes the document on every key.
            try? await Task.sleep(nanoseconds: 120_000_000)
            guard !Task.isCancelled, let snapshot = try? owner.makeSnapshot() else { return }
            let next = try? await Task.detached(priority: .utility) {
                let doc = try OpenScreenDocument(json: snapshot)
                let raw = try NarrationCursor().step(document: doc, request: ["waves": true])
                return try JSONDecoder().decode([ClipWave].self, from: Data(raw.utf8))
            }.value
            if !Task.isCancelled { self?.waves = next ?? [] }
        }
    }

    func reload(_ owner: AppDocumentController) {
        controller = owner
        refreshWaves(owner)
        if project?.id != owner.document.project.id || project?.url != owner.currentProjectURL {
            project = (owner.document.project.id, owner.currentProjectURL)
            resetPlan()
            (voiceEnabled, cameraEnabled) = (true, true)
        }
        guard source != owner.document else { return }
        cursor = NarrationCursor()
        _ = perform([:])
    }

    @discardableResult
    func perform(_ request: [String: Any]) -> NarrationSheet? {
        guard let controller, !busy else { return nil }
        do {
            let document = try OpenScreenDocument(json: controller.makeSnapshot())
            let raw = try cursor.step(document: document, request: request)
            let next = try JSONDecoder().decode(NarrationSheet.self, from: Data(raw.utf8))
            if !request.isEmpty {
                let updated = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(try document.toJSON().utf8))
                if updated != controller.document {
                    controller.mutate { $0 = updated }
                    if updated.timeline.clips.contains(where: { $0.insertedSpeech != nil }) {
                        stageHolds()
                    }
                }
            }
            source = controller.document
            sheet = next
            notice = nil
            if let position = next.positionSec { controller.seek(to: position) }
            return next
        } catch {
            notice = error.localizedDescription
            return nil
        }
    }

    private func stageHolds() {
        guard let snapshot = try? controller?.makeSnapshot() else { return }
        holds?.cancel()
        holds = Task { [weak self] in
            do {
                try await Task.sleep(nanoseconds: 350_000_000)
                _ = try await Task.detached {
                    let doc = try OpenScreenDocument(json: snapshot)
                    return try NarrationCursor().step(document: doc, request: ["renderHolds": true])
                }.value
            } catch {
                if !Task.isCancelled { self?.notice = error.localizedDescription }
            }
        }
    }

    // MARK: - Generation

    private func generate(_ snapshot: String, store: SecretStoreProtocol) {
        guard let controller, let jobs, let id = jobs.reviewId else { return }
        let fr = self.fr
        let priorProject = controller.document.project.id
        let priorURL = controller.currentProjectURL
        do {
            let reviewedDocument = controller.document
            let key = try store.getSecret(account: OpenScreenSecretAccounts.llmProvider("fal")) ?? ""
            operation = jobs.summary ?? (fr ? "Préparation…" : "Preparing…")
            let worker = NativeNarrationBatch { [weak self] phase in
                Task { @MainActor in
                    guard let self, self.batch != nil else { return }
                    self.operation = phase
                }
            }
            batch = worker
            Task {
                defer {
                    batch = nil
                    operation = nil
                    let message = notice
                    reload(controller)
                    if let message { notice = message }
                }
                do {
                    try await Task.detached {
                        let doc = try OpenScreenDocument(json: snapshot)
                        _ = try worker.run(document: doc, key: key, reviewID: id,
                                           authorized: jobs.paid == true, fr: fr)
                    }.value
                    guard controller.document.project.id == priorProject, controller.currentProjectURL == priorURL else { return }
                    guard controller.document == reviewedDocument else {
                        notice = fr ? "Projet modifié. Veuillez revoir les passages." : "Project changed. Review the passages again."
                        return
                    }
                    let current = try OpenScreenDocument(json: snapshot)
                    let result = try worker.apply(to: current)
                    if result.applied {
                        let data = Data(try current.toJSON().utf8)
                        let completed = try JSONDecoder().decode(AxcutDocumentModel.self, from: data)
                        publish(completed, in: controller)
                    }
                    if result.skipped {
                        notice = fr ? "Les passages modifiés ont été ignorés. Les médias restent en cache." :
                            "Changed passages were skipped. Their media remain cached."
                    }
                } catch { notice = error.localizedDescription }
            }
        } catch { notice = error.localizedDescription }
    }

    func transcribe(clipID: String, language: String) {
        guard !busy, let controller else { return }
        let fr = self.fr
        do {
            let snapshot = try controller.makeSnapshot()
            let prior = controller.document
            let priorURL = controller.currentProjectURL
            operation = fr ? "Transcription locale…" : "Transcribing locally…"
            recognition = Task {
                defer { operation = nil; recognition = nil }
                do {
                    let result = try await Task.detached {
                        let doc = try OpenScreenDocument(json: snapshot)
                        _ = try NarrationCursor().step(document: doc, request: [
                            "transcribeClip": clipID, "language": language,
                            "prompt": prior.project.vocabulary ?? ""
                        ])
                        return try doc.toJSON()
                    }.value
                    guard !Task.isCancelled, controller.document.project.id == prior.project.id,
                          controller.currentProjectURL == priorURL else { return }
                    operation = nil
                    guard prior.timeline.clips == controller.document.timeline.clips,
                          prior.assets == controller.document.assets,
                          prior.transcripts == controller.document.transcripts else {
                        notice = fr ? "Le montage a changé. Relancez la transcription." :
                            "The timeline changed. Please transcribe again."
                        return
                    }
                    // Same occurrence-local import as the MCP transcribeClip tool.
                    let updated = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(result.utf8))
                    controller.mutate {
                        $0.assets = updated.assets
                        $0.transcripts = updated.transcripts
                        $0.transcript = updated.transcript
                        $0.timeline.clips = updated.timeline.clips
                    }
                    reload(controller)
                } catch {
                    if !Task.isCancelled { notice = error.localizedDescription }
                }
            }
        } catch { notice = error.localizedDescription }
    }

    func cancel() {
        guard batch != nil || recognition != nil else { return }
        batch?.cancel()
        recognition?.cancel()
        operation = fr ? "Annulation…" : "Cancelling…"
    }
}

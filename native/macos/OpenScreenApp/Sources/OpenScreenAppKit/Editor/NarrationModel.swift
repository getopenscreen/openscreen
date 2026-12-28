import AppKit
import AVFoundation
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
        /// Positions in this piece. A silence has more of them than of characters.
        var letters: Int? = nil
        var count: Int { max(1, letters ?? end - start) }
    }

    struct Cut: Decodable, Equatable {
        let clipId: String
        let sourceSec: Double
        let startSec: Double
        var text: String? = nil
    }

    let text: String
    var writingText: String? = nil
    /// The clip to offer a transcription for, on a blank sheet.
    var untranscribed: String? = nil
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
    /// Voices added in earlier versions, by language: identifier, then menu title.
    var addedVoices: [String: [[String]]]? = nil

    func at(_ index: Int) -> Piece? {
        pieces.last { $0.start <= index } ?? pieces.first
    }

    func position(_ index: Int) -> Double {
        guard let piece = at(index) else { return 0 }
        let fraction = Double(min(piece.end - piece.start, max(0, index - piece.start))) / Double(piece.count)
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

    /// Where the one line stands: on the caret's side of a boundary while the
    /// caret holds this time, else at the exact time.
    func spot(caret: Int, at time: Double) -> (piece: Piece, fraction: Double)? {
        guard let piece = at(caret), holds(caret, at: time) else { return playhead(at: time) }
        return (piece, Double(min(piece.end - piece.start, max(0, caret - piece.start))) / Double(piece.count))
    }

    func holds(_ caret: Int, at time: Double) -> Bool { abs(position(caret) - time) < 1e-3 }

    /// Match Sheet::at_time: the nearest letter of a word, the letter reached in a silence.
    func offset(at time: Double) -> Int {
        guard let (piece, _) = playhead(at: time + 1e-6) else { return 0 }
        let duration = max(piece.endSec - piece.startSec, 1e-6)
        let position = min(1, max(0, (time - piece.startSec) / duration)) * Double(piece.count)
        if piece.silence, time < piece.endSec - 1e-6 {
            return piece.start + min(Int(position + 1e-4), piece.count - 1)
        }
        return piece.start + Int(position.rounded())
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
    /// Opens « Générer… », also from the keyboard.
    var generate: () -> Void = {}
    weak var controller: AppDocumentController?
    private var project: (id: String, url: URL?)?
    var canRestore: Bool { controller?.document.originalNarration != nil }
    var busy: Bool { operation != nil || take != nil }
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
    /// Settings opened from the generation summary return to it when closed (TS-20).
    var resumeReviewAfterSettings = false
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
                let key = OpenScreenSecretAccounts.resolveFalKey(in: store)?.key ?? ""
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
    struct ClipWave: Decodable, Equatable, Sendable {
        let clipId: String
        /// The voice, then every other sound. `others` is empty when there are none.
        let levels: [Double]
        let others: [Double]
        /// Start fraction of the clip card covered by `levels` (`0.0` when unwindowed, #1715).
        let startFrac: Double
        /// End fraction of the clip card covered by `levels` (`1.0` when unwindowed, #1715).
        let endFrac: Double
        /// Effective peak density (samples per second) used to build `levels` (#1715).
        let samplesPerSec: Double

        enum CodingKeys: String, CodingKey {
            case clipId, levels, others, startFrac, endFrac, samplesPerSec
        }

        init(
            clipId: String,
            levels: [Double],
            others: [Double] = [],
            startFrac: Double = 0.0,
            endFrac: Double = 1.0,
            samplesPerSec: Double = 0.0
        ) {
            self.clipId = clipId
            self.levels = levels
            self.others = others
            self.startFrac = startFrac
            self.endFrac = endFrac
            self.samplesPerSec = samplesPerSec
        }

        init(dto: ClipWaveDTO) {
            self.clipId = dto.clipId
            self.levels = dto.levels
            self.others = dto.others
            self.startFrac = dto.startFrac
            self.endFrac = dto.endFrac
            self.samplesPerSec = dto.samplesPerSec
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            self.clipId = try c.decode(String.self, forKey: .clipId)
            self.levels = try c.decode([Double].self, forKey: .levels)
            self.others = try c.decodeIfPresent([Double].self, forKey: .others) ?? []
            self.startFrac = try c.decodeIfPresent(Double.self, forKey: .startFrac) ?? 0.0
            self.endFrac = try c.decodeIfPresent(Double.self, forKey: .endFrac) ?? 1.0
            self.samplesPerSec = try c.decodeIfPresent(Double.self, forKey: .samplesPerSec) ?? 0.0
        }
    }

    struct WaveViewport: Equatable, Sendable {
        let pxPerSec: Double
        let visibleStartSec: Double
        let visibleEndSec: Double

        func materiallyDiffers(from other: WaveViewport) -> Bool {
            if other.pxPerSec <= 0 || pxPerSec <= 0 {
                return abs(pxPerSec - other.pxPerSec) > 0.5
            }
            let ratio = max(pxPerSec / other.pxPerSec, other.pxPerSec / pxPerSec)
            if ratio >= 1.08 {
                return true
            }
            let span = max(0.25, visibleEndSec - visibleStartSec)
            let startShift = abs(visibleStartSec - other.visibleStartSec)
            let endShift = abs(visibleEndSec - other.visibleEndSec)
            return max(startShift, endShift) >= span * 0.15
        }
    }

    @Published private(set) var waves: [ClipWave] = []
    private var heard: AxcutDocumentModel?
    private var waveViewport: WaveViewport?
    private var listening: Task<Void, Never>?

    /// Updates the zoom-aware waveform viewport (`#1715`) and triggers a debounced Rust peak resample
    /// whenever zoom density (`pxPerSec`) or visible timeline span changes materially.
    func updateWaveViewport(
        owner: AppDocumentController,
        pxPerSec: Double,
        visibleStartSec: Double,
        visibleEndSec: Double
    ) {
        guard pxPerSec.isFinite, pxPerSec > 0,
              visibleStartSec.isFinite, visibleEndSec.isFinite,
              visibleEndSec > visibleStartSec else {
            return
        }
        let next = WaveViewport(
            pxPerSec: pxPerSec,
            visibleStartSec: max(0.0, visibleStartSec),
            visibleEndSec: visibleEndSec
        )
        let viewportChanged = waveViewport.map { next.materiallyDiffers(from: $0) } ?? true
        if !viewportChanged && heard == owner.document {
            return
        }
        waveViewport = next
        refreshWaves(owner, force: true)
    }

    private func refreshWaves(_ owner: AppDocumentController, force: Bool = false) {
        guard force || heard != owner.document else { return }
        heard = owner.document
        let vp = waveViewport
        listening?.cancel()
        listening = Task { [weak self] in
            // Typing or zooming updates rapidly; coalesce before invoking Rust peak extraction.
            try? await Task.sleep(nanoseconds: vp != nil ? 45_000_000 : 120_000_000)
            guard !Task.isCancelled, let snapshot = try? owner.makeSnapshot() else { return }
            let next: [ClipWave]? = try? await Task.detached(priority: .utility) {
                let doc = try OpenScreenDocument(json: snapshot)
                if let vp {
                    let dtos = try doc.clipWavesViewport(
                        pxPerSec: vp.pxPerSec,
                        visibleStartSec: vp.visibleStartSec,
                        visibleEndSec: vp.visibleEndSec,
                        includeAdded: true
                    )
                    return dtos.map(ClipWave.init(dto:))
                }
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
            cancelTake()
            resetPlan()
            (voiceEnabled, cameraEnabled) = (true, true)
        }
        findSilences(owner)
        guard source != owner.document else { return }
        cursor = NarrationCursor()
        _ = perform([:])
    }

    private var listened: [String] = []

    /// The sound says where the silences are. Look once per recording, off the main thread.
    private func findSilences(_ owner: AppDocumentController) {
        let id = owner.document.project.id
        let spoken = [id] + owner.document.transcripts.filter { !$0.words.isEmpty }.map(\.assetId)
        guard listened != spoken, let snapshot = try? owner.makeSnapshot() else { return }
        listened = spoken
        Task { [weak self] in
            let raw = try? await Task.detached(priority: .utility) {
                try NarrationCursor().step(document: OpenScreenDocument(json: snapshot), request: ["voices": true])
            }.value
            // A take only fits the text it started in.
            while self?.busy == true { try? await Task.sleep(nanoseconds: 80_000_000) }
            guard let self, let raw, owner.document.project.id == id,
                  let found = try? JSONSerialization.jsonObject(with: Data(raw.utf8)),
                  let current = try? OpenScreenDocument(json: owner.makeSnapshot()),
                  (try? NarrationCursor().step(document: current, request: ["followVoice": found])) != nil,
                  let updated = try? JSONDecoder().decode(AxcutDocumentModel.self, from: Data(current.toJSON().utf8)),
                  updated != owner.document else { return }
            owner.followVoice(updated)
            self.reload(owner)
        }
    }

    /// A question about the text. Nothing changes.
    func ask<Answer: Decodable>(_ request: [String: Any]) -> [Answer] {
        guard let controller, let document = try? OpenScreenDocument(json: controller.makeSnapshot()),
              let raw = try? NarrationCursor().step(document: document, request: request) else { return [] }
        return (try? JSONDecoder().decode([Answer].self, from: Data(raw.utf8))) ?? []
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
            let key = OpenScreenSecretAccounts.resolveFalKey(in: store)?.key ?? ""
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
                        $0.voiceSpans = updated.voiceSpans
                        $0.spokenVoices = updated.spokenVoices
                    }
                    reload(controller)
                } catch {
                    if !Task.isCancelled { notice = error.localizedDescription }
                }
            }
        } catch { notice = error.localizedDescription }
    }

    // MARK: - Microphone

    /// A take being recorded. The voice goes in the text, under its own clip.
    private struct Take {
        let file: MicFile
        let began = Date()
        let target: [String: Any]
        let timeline: AxcutTimelineModel
        let project: String
        var at: Double { target["at"] as? Double ?? 0 }
        var limit: Double { target["limit"] as? Double ?? 0 }
        var room: Double { target["room"] as? Double ?? 0 }
        var overVideo: Bool { target["place"] as? String == "Over" }
    }

    @Published private var take: Take?
    @Published private(set) var elapsed = 0.0
    @Published private(set) var level = 0.0
    private var meter: Timer?
    @Published private(set) var hearing = false
    var recording: Bool { take != nil }
    var takeHint: String {
        if take?.overVideo == true {
            return fr ? "La vidéo défile sans son pendant que vous parlez." : "The video plays silently while you speak."
        }
        return fr ? "Votre voix aura son propre clip, sur une image fixe." : "Your voice gets its own clip, on a still frame."
    }

    /// Start at the caret, or at the playhead when nobody is writing. Again to finish.
    func toggleTake() {
        if recording { return finishTake() }
        guard !busy, let controller else { return }
        notice = nil
        let before = controller.document
        // Capture selection before setting `operation` (which disables editor selectability while checking permission).
        let capturedSelection: Range<Int>? = if let editor, editor.window?.firstResponder === editor {
            editor.selection
        } else {
            nil
        }
        let capturedInsertMode = (editor?.window?.firstResponder === editor) && (editor?.insertMode == true)
        operation = fr ? "Accès au micro…" : "Opening the microphone…"
        Task {
            let allowed = await AVCaptureDevice.requestAccess(for: .audio)
            operation = nil
            guard allowed else {
                notice = fr ? "Autorisez le micro dans Réglages Système." : "Allow microphone access in System Settings."
                return
            }
            guard controller.document == before else { return }
            do {
                try startTake(controller, savedSelection: capturedSelection, savedInsertMode: capturedInsertMode)
            } catch { notice = error.localizedDescription }
        }
    }

    func startTake(
        _ controller: AppDocumentController,
        savedSelection: Range<Int>? = nil,
        savedInsertMode: Bool = false
    ) throws {
        var request: [String: Any] = ["at": controller.timelineSec]
        if let sel = savedSelection ?? (editor.flatMap { $0.window?.firstResponder === $0 ? $0.selection : nil }) {
            request["selection"] = [sel.lowerBound, sel.upperBound]
            if savedInsertMode || editor?.insertMode == true {
                request["mode"] = "insert"
            }
        }
        let document = try OpenScreenDocument(json: controller.makeSnapshot())
        let raw = try NarrationCursor().step(document: document, request: ["takeTarget": request])
        guard let target = try JSONSerialization.jsonObject(with: Data(raw.utf8), options: .fragmentsAllowed) as? [String: Any],
              let limit = target["limit"] as? Double else {
            if controller.document.timeline.clips.isEmpty {
                notice = fr ? "Ajoutez d’abord un clip." : "Add a clip first."
            } else {
                notice = fr
                    ? "Pas de temps disponible ici. Faites clic droit → Insérer un clip."
                    : "No time left here. Right-click → Insert clip."
            }
            return
        }
        let folder = AppServicesStore.shared.recordingsDirectory
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        // Everything stays paused: the microphone must not pick up the project.
        controller.stopPlayback()
        guard let file = MicFile(url: folder.appendingPathComponent("Narration-\(UUID().uuidString).wav"), limit: limit) else {
            notice = fr ? "Micro indisponible. Vérifiez les autorisations ou choisissez une autre entrée." :
                "Microphone unavailable. Check microphone access or choose another input."
            return
        }
        editor?.clearInsertMode()
        (elapsed, level) = (0, 0)
        let take = Take(file: file, target: target, timeline: controller.document.timeline,
                        project: controller.document.project.id)
        self.take = take
        controller.seek(to: take.at)
        meter = Timer.scheduledTimer(withTimeInterval: 1.0 / 30.0, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.followTake() }
        }
    }

    // The recorder is the only clock. The paused picture follows it.
    private func followTake() {
        guard let take else { return }
        elapsed = min(take.limit, max(elapsed, take.file.seconds))
        level = take.file.level
        if take.overVideo { controller?.seek(to: take.at + min(elapsed, take.room)) }
        // Catch a disconnected device even if it just stops sending sound.
        if take.file.ended || Date().timeIntervalSince(take.began) > elapsed + 3 { finishTake() }
    }

    private func stopTake() -> Take? {
        defer { take = nil }
        meter?.invalidate()
        meter = nil
        return take
    }

    /// The microphone is open, or the voice is being turned into text.
    var taking: Bool { recording || hearing }

    func cancelTake() {
        if hearing { return cancel() }
        guard let take = stopTake() else { return }
        Task { await take.file.discard() }
        if controller?.document.project.id == take.project { controller?.seek(to: take.at) }
    }

    func finishTake() {
        guard let take = stopTake(), let controller else { return }
        let url = take.file.url
        controller.seek(to: take.at)
        let allowStt = AppServicesStore.shared.confirmSttModelDownloadIfNeeded(i18n: .shared)
        operation = fr ? "Transcription de votre voix…" : "Turning your voice into text…"
        hearing = true
        recognition = Task {
            defer { hearing = false }
            await take.file.stop()
            let seconds = (try? AVAudioFile(forReading: url)).map { Double($0.length) / $0.fileFormat.sampleRate } ?? 0
            var heard: Any?
            if allowStt, let snapshot = try? controller.makeSnapshot() {
                let raw = try? await Task.detached {
                    let document = try OpenScreenDocument(json: snapshot)
                    return try NarrationCursor().step(document: document, request: ["hear": url.path])
                }.value
                heard = raw.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8), options: .fragmentsAllowed) }
            }
            operation = nil
            recognition = nil
            // ponytail: a cancelled recognition still runs to its end, unheard.
            if Task.isCancelled { return await take.file.discard() }
            if seconds == 0 {
                notice = fr ? "Aucun son reçu. Rebranchez le micro ou choisissez une autre entrée." :
                    "No microphone audio received. Reconnect the microphone or select another input."
                return await take.file.discard()
            }
            if heard is NSNull {
                notice = fr ? "Micro muet ou trop faible. Activez-le, augmentez le volume ou changez de micro." :
                    "Microphone silent or too quiet. Unmute it, raise the input level or choose another mic."
                return await take.file.discard()
            }
            // A voice is not something to record twice: the file outlives any failure.
            guard controller.document.project.id == take.project else { return }
            guard controller.document.timeline == take.timeline, perform(["edit": [
                "op": "recordVoice", "target": take.target, "seconds": seconds,
                "heard": heard ?? [Any](), "path": url.path
            ]]) != nil else {
                notice = (fr ? "La voix n’a pas pu être placée. Elle reste dans " : "The voice could not be placed. It is still in ") + url.path
                return
            }
            if heard == nil {
                notice = fr ? "Voix ajoutée sans texte : la transcription locale n’est pas disponible." :
                    "Voice added without text: local transcription is not available."
            } else if (heard as? [Any])?.isEmpty == true {
                notice = fr ? "Voix ajoutée sans texte : aucune parole reconnue." :
                    "Voice added without text: no speech was recognized."
            }
        }
    }

    /// Voices added in earlier versions are heard but have no words of their own.
    var addedVoices: [(id: String, title: String)] {
        (sheet?.addedVoices?[fr ? "fr" : "en"] ?? []).map { ($0[0], $0[1]) }
    }

    func removeVoice(_ id: String) { perform(["edit": ["op": "removeVoice", "id": id]]) }

    func cancel() {
        guard batch != nil || recognition != nil else { return }
        batch?.cancel()
        recognition?.cancel()
        operation = fr ? "Annulation…" : "Cancelling…"
    }
}

/// Records the microphone chosen in the recorder straight to a WAV file.
@MainActor
private final class MicFile: NSObject, AVCaptureFileOutputRecordingDelegate {
    let url: URL
    private(set) var ended = false
    private let session = AVCaptureSession()
    private let output = AVCaptureAudioFileOutput()
    private var waiting: CheckedContinuation<Void, Never>?

    init?(url: URL, limit: Double) {
        self.url = url
        super.init()
        let chosen = WebcamCaptureManager.shared.selectedMicrophoneId.flatMap { AVCaptureDevice(uniqueID: $0) }
        guard let mic = chosen ?? AVCaptureDevice.default(for: .audio),
              let input = try? AVCaptureDeviceInput(device: mic),
              session.canAddInput(input), session.canAddOutput(output) else { return nil }
        session.addInput(input)
        session.addOutput(output)
        output.audioSettings = [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 48000.0, AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false
        ]
        output.maxRecordedDuration = CMTime(seconds: limit, preferredTimescale: 48000)
        session.startRunning()
        guard session.isRunning else { return nil }
        output.startRecording(to: url, outputFileType: .wav, recordingDelegate: self)
    }

    var seconds: Double { max(0, output.recordedDuration.seconds) }
    var level: Double {
        let peak = output.connections.first?.audioChannels.map { Double($0.peakHoldLevel) }.max() ?? -160
        return min(1, pow(10, peak / 40))
    }

    func stop() async {
        if !ended {
            output.stopRecording()
            // A device that went away may never answer.
            Task { try? await Task.sleep(nanoseconds: 2_000_000_000); finish() }
            await withCheckedContinuation { waiting = $0 }
        }
        session.stopRunning()
    }

    func discard() async {
        await stop()
        try? FileManager.default.removeItem(at: url)
    }

    private func finish() {
        ended = true
        waiting?.resume()
        waiting = nil
    }

    nonisolated func fileOutput(_ output: AVCaptureFileOutput, didFinishRecordingTo outputFileURL: URL,
                                from connections: [AVCaptureConnection], error: Error?) {
        Task { @MainActor in self.finish() }
    }
}

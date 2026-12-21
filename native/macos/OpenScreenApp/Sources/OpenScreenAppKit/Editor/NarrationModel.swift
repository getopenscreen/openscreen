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
        let edited: Bool
        let voiceRequested: Bool
        let generatedVoice: Bool
        let cameraRequested: Bool
        let hasCamera: Bool
    }

    struct Cut: Decodable, Equatable {
        let clipId: String
        let sourceSec: Double
        let startSec: Double
    }

    let text: String
    let pieces: [Piece]
    let cuts: [Cut]
    let cameraPassages: [Cut]?
    let shortageSec: Double?
    let caret: Int?
    let positionSec: Double?
    var mediaStatus: String? = nil
    var mode: String? = nil
    // The Rust transcript projection includes both queued work and unfilled passages.
    struct Request: Decodable, Equatable {
        let missingVoice: Bool
        let missingCamera: Bool
    }

    var requests: [Request]? = nil

    func fillIcon(voice: Bool) -> String {
        guard let requests, !requests.isEmpty else { return "plus" }
        let missing = requests.contains { voice ? $0.missingVoice : $0.missingCamera }
        return missing ? "plus" : "checkmark"
    }

    func at(_ index: Int) -> Piece? {
        pieces.last { $0.start <= index } ?? pieces.first
    }

    func suggestsInsert(at selection: Range<Int>) -> Bool {
        guard selection.isEmpty else { return false }
        let offset = selection.lowerBound
        // At the right edge of a trailing pause there is no footage left
        // to overwrite. The last visible row still represents that pause.
        return offset >= (pieces.last?.end ?? 0) || at(offset)?.silence != true
    }

    func position(_ index: Int) -> Double {
        guard let piece = at(index) else { return 0 }
        let count = max(1, piece.end - piece.start)
        let fraction = Double(min(count, max(0, index - piece.start))) / Double(count)
        return piece.startSec + (piece.endSec - piece.startSec) * fraction
    }

    func offset(at time: Double) -> Int {
        guard let piece = pieces.last(where: { $0.startSec <= time }) else { return 0 }
        let fraction = (time - piece.startSec) / max(piece.endSec - piece.startSec, 0.0001)
        return piece.start + Int((Double(piece.end - piece.start) * min(1, fraction)).rounded())
    }
}

/// Cocoa locations are UTF-16 offsets. Rust addresses Unicode scalar values.
struct NarrationIndices {
    private let offsets: [Int]
    init(_ text: String) {
        var map = [0]
        map.reserveCapacity(text.utf8.count + 1)
        for scalar in text.unicodeScalars {
            map.append(map[map.count - 1] + scalar.utf16.count)
        }
        offsets = map
    }

    func utf16(_ scalar: Int) -> Int {
        offsets[max(0, min(scalar, offsets.count - 1))]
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

    func range(_ piece: NarrationSheet.Piece) -> NSRange {
        NSRange(location: utf16(piece.start), length: utf16(piece.end) - utf16(piece.start))
    }
}

struct NarrationTakeBounds: Decodable {
    let start: Double
    let limit: Double
    let insert: Bool

    @MainActor
    static func resolve(_ controller: AppDocumentController, selection: Range<Int>, insert: Bool) throws -> Self {
        let document = try OpenScreenDocument(json: controller.makeSnapshot())
        let target: [String: Any] = [
            "start": selection.lowerBound, "end": selection.upperBound, "insert": insert
        ]
        let raw = try NarrationCursor().step(document: document, request: ["takeBounds": target])
        return try JSONDecoder().decode(Self.self, from: Data(raw.utf8))
    }
}

struct NarrationReview: Decodable, Equatable {
    let ready: Bool
    let setup: String?
    let reviewId: String?
    let summary: String?
    let paid: Bool?
    let cached: Int?
    let voiceRequests: Int?
    let cameraRequests: Int?
    let skippedWithoutAudio: Int?
}

@MainActor
final class NarrationModel: ObservableObject {
    @Published var sheet: NarrationSheet?
    @Published var notice: String?
    @Published var operation: String?
    @Published var review: NarrationReview?
    @Published var reviewAudio = false
    @Published var recording = false
    @Published var level: Float = 0
    @Published var elapsed: Double = 0
    weak var editor: NarrationTextView?
    private var cursor = NarrationCursor()
    private var batch: NativeNarrationBatch?
    private var recognition: Task<Void, Never>?
    private var source: AxcutDocumentModel?
    private var holds: Task<Void, Never>?
    private var recorder: AVAudioRecorder?
    private var player: AVAudioPlayer?
    private var meter: Timer?
    private var take = NarrationTakeBounds(start: 0, limit: 0, insert: false)
    private var takeDuration: Double = 0
    private var takeURL: URL?
    weak var controller: AppDocumentController?

    var busy: Bool { operation != nil || recording }

    func reload(_ owner: AppDocumentController) {
        controller = owner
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

    func fill(voice: Bool, locale: String) {
        let edit: [String: Any] = ["op": "fill", "voice": voice, "camera": !voice]
        perform(["edit": edit, "locale": locale])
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

    static func makeMissingProviderReview(fr: Bool) -> NarrationReview {
        NarrationReview(
            ready: false,
            setup: fr
                ? "Ajoutez votre clé API fal.ai dans Réglages IA → Voix & Synchro labiale pour générer la voix et la caméra."
                : "Add your fal.ai API key in AI Settings → Voice & Lip-Sync to generate voice and camera passages.",
            reviewId: nil,
            summary: fr
                ? "La synthèse vocale et la synchro labiale nécessitent un compte fal.ai."
                : "Voice synthesis and lip-sync require a fal.ai API key.",
            paid: false,
            cached: 0,
            voiceRequests: 0,
            cameraRequests: 0,
            skippedWithoutAudio: 0
        )
    }

    func reviewMedia(store: SecretStoreProtocol, fr: Bool) {
        guard !busy, let controller else { return }
        // Normalize legacy default (`gemini`) to `fal` so the Rust bridge never throws a hardcoded provider error.
        let services = AppServicesStore.shared
        if services.settings.ttsAudioConfig.ttsProvider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() != "fal" {
            services.settings.ttsAudioConfig.ttsProvider = "fal"
            services.saveSettings()
        }
        let key = ((try? store.getSecret(account: OpenScreenSecretAccounts.llmProvider("fal"))) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else {
            notice = nil
            review = Self.makeMissingProviderReview(fr: fr)
            return
        }
        do {
            let document = try OpenScreenDocument(json: controller.makeSnapshot())
            let raw = try NativeNarrationBatch().run(document: document, key: key, fr: fr)
            notice = nil
            review = try JSONDecoder().decode(NarrationReview.self, from: Data(raw.utf8))
        } catch {
            let msg = error.localizedDescription
            let lower = msg.lowercased()
            if lower.contains("fal.ai") || lower.contains("choisis") || lower.contains("api key") || lower.contains("réglages de voix") {
                notice = nil
                review = Self.makeMissingProviderReview(fr: fr)
            } else {
                notice = msg
            }
        }
    }

    func generate(store: SecretStoreProtocol, fr: Bool) {
        guard !busy, let controller, let review, review.ready, let id = review.reviewId else { return }
        self.review = nil
        let priorProject = controller.document.project.id
        let priorURL = controller.currentProjectURL
        do {
            let snapshot = try controller.makeSnapshot()
            let key = try store.getSecret(account: OpenScreenSecretAccounts.llmProvider("fal")) ?? ""
            operation = review.summary ?? "Preparing media…"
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
                                           authorized: review.paid == true, fr: fr)
                    }.value
                    guard controller.document.project.id == priorProject, controller.currentProjectURL == priorURL else { return }
                    let current = try OpenScreenDocument(json: controller.makeSnapshot())
                    let result = try worker.apply(to: current)
                    if result.applied {
                        let data = Data(try current.toJSON().utf8)
                        let completed = try JSONDecoder().decode(AxcutDocumentModel.self, from: data)
                        controller.mutate { $0 = completed }
                    }
                    if result.skipped {
                        notice = fr ? "Les passages modifiés ont été ignorés. Les médias restent en cache." :
                            "Changed passages were skipped. Their media remain cached."
                    }
                } catch { notice = error.localizedDescription }
            }
        } catch { notice = error.localizedDescription }
    }

    func transcribe(path: String, duration: Double, language: String, clipID: String? = nil) {
        guard !busy, let controller else { return }
        let fr = LocalizationManager.shared.currentLocale.hasPrefix("fr")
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
                        var request: [String: Any] = ["language": language, "prompt": prior.project.vocabulary ?? ""]
                        if let clipID {
                            request["transcribeClip"] = clipID
                        } else {
                            request["transcribe"] = path
                            request["duration"] = duration
                        }
                        let raw = try NarrationCursor().step(document: doc, request: request)
                        return clipID == nil ? raw : try doc.toJSON()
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
                    if clipID != nil {
                        // Same occurrence-local import as the MCP transcribeClip tool.
                        let updated = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(result.utf8))
                        controller.mutate {
                            $0.assets = updated.assets
                            $0.transcripts = updated.transcripts
                            $0.transcript = updated.transcript
                            $0.timeline.clips = updated.timeline.clips
                        }
                        reload(controller)
                    } else {
                        let response = try JSONDecoder().decode(SttTranscribeResponseDTO.self, from: Data(result.utf8))
                        let text = response.segments.map(\.text).joined(separator: " ")
                        if perform(["take": ["start": take.start, "duration": takeDuration,
                                            "insert": take.insert, "text": text]]) != nil {
                            reviewAudio = true
                        }
                    }
                } catch {
                    if !Task.isCancelled { notice = error.localizedDescription }
                }
            }
        } catch { notice = error.localizedDescription }
    }

    // During a take the recorder is the only clock. Seeking the paused transport
    // avoids playing the source, music or effects into the microphone and cannot
    // cross the core's selected range, clip edge or next cut.
    func beginTakePreview(_ bounds: NarrationTakeBounds) {
        controller?.stopPlayback()
        take = bounds
        elapsed = 0
        recording = true
        controller?.seek(to: bounds.start)
    }

    func advanceTakePreview(_ time: Double) {
        guard recording else { return }
        elapsed = min(take.limit, max(0, time))
        let position = take.start + (take.insert ? 0 : elapsed)
        if controller?.timelineSec != position {
            controller?.seek(to: position)
            editor?.followPlayback(position)
        }
    }

    func microphone(language: String) {
        if recording {
            finishRecording(language: language)
            return
        }
        guard !busy, let controller, let sheet else { return }
        let fr = language.hasPrefix("fr")
        let offset = sheet.offset(at: controller.timelineSec)
        let range = editor?.selection ?? (offset..<offset)
        let bounds: NarrationTakeBounds
        do {
            bounds = try .resolve(controller, selection: range, insert: editor?.insertMode ?? false)
        } catch { notice = error.localizedDescription; return }
        guard bounds.limit >= 0.06 else {
            notice = fr ? "Sélectionnez un passage ou choisissez Insertion." :
                "Select a passage or choose Insert."
            return
        }
        let project = controller.currentProjectURL
        let before = controller.document
        operation = fr ? "Accès au micro…" : "Accessing microphone…"
        Task {
            let allowed = await AVCaptureDevice.requestAccess(for: .audio)
            operation = nil
            guard allowed else { notice = fr ? "Autorisez le micro dans Réglages Système." : "Allow microphone access in System Settings."; return }
            guard controller.currentProjectURL == project, controller.document == before else { return }
            do {
                let folder = AppServicesStore.shared.recordingsDirectory
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                let file = folder.appendingPathComponent("Narration-\(UUID().uuidString).wav")
                let mic = try AVAudioRecorder(url: file, settings: [
                    AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 48000.0,
                    AVNumberOfChannelsKey: 1, AVLinearPCMBitDepthKey: 16
                ])
                mic.isMeteringEnabled = true
                controller.stopPlayback()
                guard mic.record(forDuration: bounds.limit) else {
                    notice = fr ? "Micro indisponible." : "Microphone unavailable."
                    return
                }
                takeURL = file
                recorder = mic
                notice = nil
                beginTakePreview(bounds)
                meter = Timer.scheduledTimer(withTimeInterval: 1.0 / 30.0, repeats: true) { [weak self] _ in
                    Task { @MainActor in
                        guard let self, let mic = self.recorder else { return }
                        mic.updateMeters()
                        self.level = min(1, max(0, (mic.averagePower(forChannel: 0) + 60) / 60))
                        self.advanceTakePreview(mic.currentTime)
                        if !mic.isRecording || self.elapsed >= bounds.limit {
                            self.finishRecording(language: language)
                        }
                    }
                }
            } catch { notice = error.localizedDescription }
        }
    }

    func finishRecording(language: String) {
        guard let recorder, let url = takeURL else { return }
        meter?.invalidate()
        meter = nil
        let recorded = recorder.currentTime
        recorder.stop()
        self.recorder = nil
        // AVAudioRecorder.currentTime can return zero after an automatic stop.
        let audio = try? AVAudioFile(forReading: url)
        let duration = audio.map { Double($0.length) / $0.fileFormat.sampleRate } ?? recorded
        takeDuration = min(take.limit, duration)
        advanceTakePreview(takeDuration)
        recording = false
        guard takeDuration >= 0.25 else {
            notice = language.hasPrefix("fr") ? "Prise trop courte. Réessayez." : "Recording too short. Try again."
            try? FileManager.default.removeItem(at: url)
            takeURL = nil
            return
        }
        transcribe(path: url.path, duration: takeDuration, language: language)
    }

    func cancel() {
        if let batch {
            batch.cancel()
            operation = "Cancelling…"
            return
        }
        if let recognition {
            recognition.cancel()
            operation = "Cancelling…"
        }
        if recording {
            meter?.invalidate()
            meter = nil
            recorder?.stop()
            recorder = nil
            recording = false
        }
        if let url = takeURL { try? FileManager.default.removeItem(at: url) }
        takeURL = nil
    }

    func audition() {
        guard let url = takeURL else { return }
        do {
            player = try AVAudioPlayer(contentsOf: url)
            player?.play()
        } catch { notice = error.localizedDescription }
    }

    func keep(_ voice: Bool) {
        player?.stop()
        player = nil
        if let file = takeURL {
            if voice {
                perform(["take": ["start": take.start, "duration": takeDuration, "keep": file.path]])
            } else {
                try? FileManager.default.removeItem(at: file)
            }
        }
        takeURL = nil
        reviewAudio = false
    }
}

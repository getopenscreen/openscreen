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

    func at(_ index: Int) -> Piece? {
        pieces.last { $0.start <= index } ?? pieces.first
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

struct NarrationReview: Decodable {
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
    private var takeStart: Double = 0
    private var takeDuration: Double = 0
    private var takeInserts = false
    private var takeURL: URL?
    private var preTakeMute = false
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

    func reviewMedia(store: SecretStoreProtocol) {
        guard !busy, let controller else { return }
        do {
            let document = try OpenScreenDocument(json: controller.makeSnapshot())
            let key = try store.getSecret(account: OpenScreenSecretAccounts.llmProvider("fal")) ?? ""
            let raw = try NativeNarrationBatch().run(document: document, key: key)
            review = try JSONDecoder().decode(NarrationReview.self, from: Data(raw.utf8))
        } catch { notice = error.localizedDescription }
    }

    func generate(store: SecretStoreProtocol) {
        guard !busy, let controller, let review, review.ready, let id = review.reviewId else { return }
        self.review = nil
        let prior = controller.document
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
                defer { batch = nil; operation = nil }
                do {
                    let completed = try await Task.detached {
                        let doc = try OpenScreenDocument(json: snapshot)
                        _ = try worker.run(document: doc, key: key, reviewID: id, authorized: review.paid == true)
                        return try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(try doc.toJSON().utf8))
                    }.value
                    let current = controller.document
                    guard current.project.id == prior.project.id, current.timeline.clips == prior.timeline.clips,
                          current.timeline.trimRanges == prior.timeline.trimRanges, current.assets == prior.assets,
                          current.audioTracks == prior.audioTracks, current.transcripts == prior.transcripts else {
                        notice = "Media cached. Review the changed timeline before applying."
                        return
                    }
                    controller.mutate {
                        $0.assets = completed.assets
                        $0.transcripts = completed.transcripts
                        $0.transcript = completed.transcript
                        $0.audioTracks = completed.audioTracks
                        $0.timeline.clips = completed.timeline.clips
                        $0.timeline.erasedNarration = completed.timeline.erasedNarration
                        $0.timeline.muteRanges = completed.timeline.muteRanges
                    }
                } catch { notice = error.localizedDescription }
            }
        } catch { notice = error.localizedDescription }
    }

    func transcribe(path: String, duration: Double, language: String, assetID: String? = nil) {
        guard let controller else { return }
        do {
            let snapshot = try controller.makeSnapshot()
            let project = controller.document.project
            operation = "Transcribing locally…"
            recognition = Task {
                defer { operation = nil; recognition = nil }
                do {
                    let response = try await Task.detached {
                        let doc = try OpenScreenDocument(json: snapshot)
                        let raw = try NarrationCursor().step(document: doc, request: [
                            "transcribe": path, "duration": duration,
                            "language": language, "prompt": project.vocabulary ?? ""
                        ])
                        return try JSONDecoder().decode(SttTranscribeResponseDTO.self, from: Data(raw.utf8))
                    }.value
                    guard !Task.isCancelled, controller.document.project.id == project.id else { return }
                    operation = nil
                    if let id = assetID {
                        guard controller.document.assets.contains(where: { $0.id == id && $0.originalPath == path }) else { return }
                        let segments = response.segments.map { seg in
                            AxcutTranscriptSegmentModel(id: seg.id, kind: .speech, startSec: seg.startSec,
                                endSec: seg.endSec, text: seg.text, wordIds: seg.words.map(\.id))
                        }
                        let words = response.segments.flatMap { seg in
                            seg.words.map {
                                AxcutWordModel(id: $0.id, segmentId: seg.id, startSec: $0.startSec,
                                    endSec: $0.endSec, text: $0.text, originalText: nil, source: .asr)
                            }
                        }
                        let tr = AxcutTranscriptModel(assetId: id, language: response.detectedLanguage ?? language,
                            segments: segments, words: words)
                        controller.mutate {
                            $0.transcripts.removeAll { $0.assetId == id }
                            $0.transcripts.append(tr)
                            if $0.transcript?.assetId == id || $0.transcript == nil { $0.transcript = tr }
                        }
                    } else {
                        let text = response.segments.map(\.text).joined(separator: " ")
                        if perform(["take": ["start": takeStart, "duration": takeDuration,
                                            "insert": takeInserts, "text": text]]) != nil {
                            reviewAudio = true
                        }
                    }
                } catch { notice = error.localizedDescription }
            }
        } catch { notice = error.localizedDescription }
    }

    func microphone(language: String) {
        if recording {
            finishRecording(language: language)
            return
        }
        guard !busy, let controller, let sheet else { return }
        let offset = editor?.selection.lowerBound ?? sheet.offset(at: controller.timelineSec)
        takeStart = sheet.position(offset)
        takeInserts = editor?.insertMode ?? false
        let limit = takeInserts ? 600 : max(0, controller.totalDurationSec - takeStart)
        guard limit > 0 else { notice = "Choose Insert to extend the video."; return }
        Task {
            let allowed = await AVCaptureDevice.requestAccess(for: .audio)
            guard allowed else { notice = "Allow microphone access in System Settings."; return }
            do {
                let folder = AppServicesStore.shared.recordingsDirectory
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                let file = folder.appendingPathComponent("Narration-\(UUID().uuidString).wav")
                let mic = try AVAudioRecorder(url: file, settings: [
                    AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 48000.0,
                    AVNumberOfChannelsKey: 1, AVLinearPCMBitDepthKey: 16
                ])
                mic.isMeteringEnabled = true
                guard mic.record() else { notice = "Microphone unavailable."; return }
                takeURL = file
                recorder = mic
                elapsed = 0
                recording = true
                notice = nil
                preTakeMute = controller.muteRecording
                controller.stopPlayback()
                controller.seek(to: takeStart)
                controller.muteRecording = true
                if !takeInserts { controller.togglePlay() }
                meter = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] _ in
                    Task { @MainActor in
                        guard let self, let mic = self.recorder else { return }
                        mic.updateMeters()
                        self.level = min(1, max(0, (mic.averagePower(forChannel: 0) + 60) / 60))
                        self.elapsed = mic.currentTime
                        if self.elapsed >= limit { self.finishRecording(language: language) }
                    }
                }
            } catch { notice = error.localizedDescription }
        }
    }

    func finishRecording(language: String) {
        guard let recorder, let url = takeURL, let controller else { return }
        meter?.invalidate()
        meter = nil
        takeDuration = recorder.currentTime
        recorder.stop()
        self.recorder = nil
        controller.stopPlayback()
        controller.muteRecording = preTakeMute
        controller.refreshAudioMix()
        recording = false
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
            controller?.stopPlayback()
            controller?.muteRecording = preTakeMute
            controller?.refreshAudioMix()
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
                perform(["take": ["start": takeStart, "duration": takeDuration, "keep": file.path]])
            } else {
                try? FileManager.default.removeItem(at: file)
            }
        }
        takeURL = nil
        reviewAudio = false
    }
}

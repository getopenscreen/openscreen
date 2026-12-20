import AppKit
import AVFoundation
import CoreMedia
import Foundation
import OpenScreenCoreBridge
import QuartzCore
import SwiftUI
import UniformTypeIdentifiers

// MARK: - Shared AVPlayerLayer Host (used by AvatarScriptStudioSheet & EditClipModalView)

private final class PlayerLayerHostNSView: NSView {
    let playerLayer = AVPlayerLayer()
    var rotated180: Bool = false {
        didSet {
            if oldValue != rotated180 {
                needsLayout = true
            }
        }
    }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        let rootLayer = CALayer()
        rootLayer.backgroundColor = NSColor.black.cgColor
        rootLayer.masksToBounds = true
        layer = rootLayer
        playerLayer.videoGravity = .resizeAspect
        playerLayer.backgroundColor = NSColor.black.cgColor
        rootLayer.addSublayer(playerLayer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        playerLayer.setAffineTransform(.identity)
        playerLayer.frame = bounds
        if rotated180 {
            playerLayer.setAffineTransform(CGAffineTransform(rotationAngle: .pi))
        }
        CATransaction.commit()
    }
}

public struct NativeVideoPlayerLayerView: NSViewRepresentable {
    public let player: AVPlayer?
    public var videoGravity: AVLayerVideoGravity = .resizeAspect
    public var rotated180: Bool = false

    public init(
        player: AVPlayer?,
        videoGravity: AVLayerVideoGravity = .resizeAspect,
        rotated180: Bool = false
    ) {
        self.player = player
        self.videoGravity = videoGravity
        self.rotated180 = rotated180
    }

    public func makeNSView(context: Context) -> NSView {
        let host = PlayerLayerHostNSView(frame: .zero)
        host.playerLayer.player = player
        host.playerLayer.videoGravity = videoGravity
        host.rotated180 = rotated180
        return host
    }

    public func updateNSView(_ nsView: NSView, context: Context) {
        guard let host = nsView as? PlayerLayerHostNSView else { return }
        if host.playerLayer.player !== player {
            host.playerLayer.player = player
        }
        if host.playerLayer.videoGravity != videoGravity {
            host.playerLayer.videoGravity = videoGravity
        }
        if host.rotated180 != rotated180 {
            host.rotated180 = rotated180
        }
        host.needsLayout = true
    }
}

// MARK: - Persisted Personal Avatar Profile (`config_dir/avatar/profile.json`)

/// Exact camelCase Codable mirror of Rust `openscreen_app::avatar_store::AvatarProfile`.
public struct AvatarProfileRecord: Codable, Equatable, Sendable {
    public static let defaultAvatarModelId = "omnihuman-v1.5"
    public static let defaultAvatarResolution = "1080p"
    public static let idlePrompt =
        "Subtle natural breathing, occasional gentle eye blinking, relaxed closed mouth, calm neutral listening expression, minimal natural head and posture movement, static camera, no speaking."
    public static let idleLoopRawSec: Double = 4.0

    public static let photoAvatarModels: [FalMediaModelOption] = [
        FalMediaModelOption(id: "omnihuman-v1.5", label: "OmniHuman v1.5", hint: "Highest facial & gesture quality"),
        FalMediaModelOption(id: "kling-avatar-v2-pro", label: "Kling Avatar v2 Pro", hint: "HD & long-clip fast render"),
        FalMediaModelOption(id: "creatify-aurora", label: "Creatify Aurora", hint: "Studio talking presenter"),
    ]

    public static let videoResolutions: [String] = ["480p", "720p", "1080p"]

    public var portraitPath: String?
    public var voiceSamplePath: String?
    public var voiceTranscript: String
    public var voiceDurationSec: Double?
    public var videoSamplePath: String?
    public var idleLoopPath: String?
    public var avatarModel: String
    public var avatarResolution: String
    public var stylePrompt: String
    public var falMinimaxVoiceId: String?
    public var falQwenEmbeddingUrl: String?
    public var falChatterboxRefUrl: String?
    public var updatedAtEpochSec: UInt64

    public init(
        portraitPath: String? = nil,
        voiceSamplePath: String? = nil,
        voiceTranscript: String = "",
        voiceDurationSec: Double? = nil,
        videoSamplePath: String? = nil,
        idleLoopPath: String? = nil,
        avatarModel: String = AvatarProfileRecord.defaultAvatarModelId,
        avatarResolution: String = AvatarProfileRecord.defaultAvatarResolution,
        stylePrompt: String = "",
        falMinimaxVoiceId: String? = nil,
        falQwenEmbeddingUrl: String? = nil,
        falChatterboxRefUrl: String? = nil,
        updatedAtEpochSec: UInt64 = 0
    ) {
        self.portraitPath = portraitPath
        self.voiceSamplePath = voiceSamplePath
        self.voiceTranscript = voiceTranscript
        self.voiceDurationSec = voiceDurationSec
        self.videoSamplePath = videoSamplePath
        self.idleLoopPath = idleLoopPath
        self.avatarModel = avatarModel
        self.avatarResolution = avatarResolution
        self.stylePrompt = stylePrompt
        self.falMinimaxVoiceId = falMinimaxVoiceId
        self.falQwenEmbeddingUrl = falQwenEmbeddingUrl
        self.falChatterboxRefUrl = falChatterboxRefUrl
        self.updatedAtEpochSec = updatedAtEpochSec
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.portraitPath = try c.decodeIfPresent(String.self, forKey: .portraitPath)
        self.voiceSamplePath = try c.decodeIfPresent(String.self, forKey: .voiceSamplePath)
        self.voiceTranscript = try c.decodeIfPresent(String.self, forKey: .voiceTranscript) ?? ""
        self.voiceDurationSec = try c.decodeIfPresent(Double.self, forKey: .voiceDurationSec)
        self.videoSamplePath = try c.decodeIfPresent(String.self, forKey: .videoSamplePath)
        self.idleLoopPath = try c.decodeIfPresent(String.self, forKey: .idleLoopPath)
        self.avatarModel = Self.normalizeAvatarModel(
            try c.decodeIfPresent(String.self, forKey: .avatarModel) ?? Self.defaultAvatarModelId
        )
        self.avatarResolution = Self.normalizeVideoResolution(
            try c.decodeIfPresent(String.self, forKey: .avatarResolution) ?? Self.defaultAvatarResolution
        )
        self.stylePrompt = try c.decodeIfPresent(String.self, forKey: .stylePrompt) ?? ""
        self.falMinimaxVoiceId = try c.decodeIfPresent(String.self, forKey: .falMinimaxVoiceId)
        self.falQwenEmbeddingUrl = try c.decodeIfPresent(String.self, forKey: .falQwenEmbeddingUrl)
        self.falChatterboxRefUrl = try c.decodeIfPresent(String.self, forKey: .falChatterboxRefUrl)
        self.updatedAtEpochSec = try c.decodeIfPresent(UInt64.self, forKey: .updatedAtEpochSec) ?? 0
    }

    public static func normalizeAvatarModel(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines) {
        case "kling-avatar-v2-pro": return "kling-avatar-v2-pro"
        case "creatify-aurora": return "creatify-aurora"
        default: return defaultAvatarModelId
        }
    }

    public static func normalizeVideoResolution(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "480p": return "480p"
        case "1080p": return "1080p"
        default: return "720p"
        }
    }

    public static func avatarModelEndpoint(_ raw: String) -> String {
        switch normalizeAvatarModel(raw) {
        case "kling-avatar-v2-pro": return "fal-ai/kling-video/ai-avatar/v2/pro"
        case "creatify-aurora": return "fal-ai/creatify/aurora"
        default: return "fal-ai/bytedance/omnihuman/v1.5"
        }
    }

    public static func avatarModelLabel(_ raw: String) -> String {
        let norm = normalizeAvatarModel(raw)
        return photoAvatarModels.first(where: { $0.id == norm })?.label ?? "OmniHuman v1.5"
    }

    public static func voiceModelUsesCloning(_ modelId: String) -> Bool {
        let trimmed = modelId.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed != "elevenlabs-v4-turbo" && trimmed != "elevenlabs-v4"
    }

    private static func isRegularFile(_ path: String?) -> Bool {
        guard let p = path?.trimmingCharacters(in: .whitespacesAndNewlines), !p.isEmpty else {
            return false
        }
        var isDir: ObjCBool = false
        return FileManager.default.fileExists(atPath: p, isDirectory: &isDir) && !isDir.boolValue
    }

    public var hasPortrait: Bool { Self.isRegularFile(portraitPath) }
    public var hasVoiceSample: Bool { Self.isRegularFile(voiceSamplePath) }
    public var hasVideoSample: Bool { Self.isRegularFile(videoSamplePath) }
    public var hasIdleLoop: Bool { Self.isRegularFile(idleLoopPath) }
    public var readyForGeneration: Bool { hasPortrait }

    public var hasAnyCachedVoiceClone: Bool {
        let values = [falMinimaxVoiceId, falQwenEmbeddingUrl, falChatterboxRefUrl]
        return values.contains { v in
            guard let s = v?.trimmingCharacters(in: .whitespacesAndNewlines) else { return false }
            return !s.isEmpty
        }
    }

    public mutating func clearVoiceCloneCaches() {
        falMinimaxVoiceId = nil
        falQwenEmbeddingUrl = nil
        falChatterboxRefUrl = nil
    }

    public func cachedVoiceClone(for voiceModel: String) -> String? {
        let raw: String?
        switch voiceModel.trimmingCharacters(in: .whitespacesAndNewlines) {
        case "minimax-2.8-hd": raw = falMinimaxVoiceId
        case "qwen3-tts-1.7b": raw = falQwenEmbeddingUrl
        case "chatterbox-multilingual": raw = falChatterboxRefUrl
        default: raw = nil
        }
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }

    public mutating func setCachedVoiceClone(_ value: String, for voiceModel: String) {
        switch voiceModel.trimmingCharacters(in: .whitespacesAndNewlines) {
        case "minimax-2.8-hd": falMinimaxVoiceId = value
        case "qwen3-tts-1.7b": falQwenEmbeddingUrl = value
        case "chatterbox-multilingual": falChatterboxRefUrl = value
        default: break
        }
    }
}

public enum AvatarProfileDiskStore {
    public static func avatarDir(configDir: URL) -> URL {
        configDir.appendingPathComponent("avatar", isDirectory: true)
    }

    public static func profileURL(configDir: URL) -> URL {
        avatarDir(configDir: configDir).appendingPathComponent("profile.json")
    }

    public static func load(configDir: URL) -> AvatarProfileRecord {
        let url = profileURL(configDir: configDir)
        var profile: AvatarProfileRecord
        if let data = try? Data(contentsOf: url),
           let decoded = try? JSONDecoder().decode(AvatarProfileRecord.self, from: data) {
            profile = decoded
        } else {
            profile = AvatarProfileRecord()
        }
        profile.avatarModel = AvatarProfileRecord.normalizeAvatarModel(profile.avatarModel)
        profile.avatarResolution = AvatarProfileRecord.normalizeVideoResolution(profile.avatarResolution)
        if !profile.hasPortrait { profile.portraitPath = nil }
        if !profile.hasVoiceSample {
            profile.voiceSamplePath = nil
            profile.voiceDurationSec = nil
        }
        if !profile.hasVideoSample { profile.videoSamplePath = nil }
        if !profile.hasIdleLoop { profile.idleLoopPath = nil }
        return profile
    }

    public static func save(_ profile: AvatarProfileRecord, configDir: URL) throws {
        let dir = avatarDir(configDir: configDir)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        var normalized = profile
        normalized.avatarModel = AvatarProfileRecord.normalizeAvatarModel(profile.avatarModel)
        normalized.avatarResolution = AvatarProfileRecord.normalizeVideoResolution(profile.avatarResolution)
        normalized.updatedAtEpochSec = UInt64(Date().timeIntervalSince1970)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(normalized)
        let dst = profileURL(configDir: configDir)
        try data.write(to: dst, options: .atomic)
    }

    public static func clearProfile(configDir: URL) throws -> AvatarProfileRecord {
        let dir = avatarDir(configDir: configDir)
        if FileManager.default.fileExists(atPath: dir.path) {
            try? FileManager.default.removeItem(at: dir)
        }
        let fresh = AvatarProfileRecord()
        try save(fresh, configDir: configDir)
        clearTtsConfigVoiceClone(configDir: configDir)
        return fresh
    }

    public static func clearVoiceCloneCaches(configDir: URL) throws -> AvatarProfileRecord {
        var profile = load(configDir: configDir)
        profile.clearVoiceCloneCaches()
        try save(profile, configDir: configDir)
        clearTtsConfigVoiceClone(configDir: configDir)
        return profile
    }

    public static func importPortrait(from sourceURL: URL, configDir: URL) throws -> AvatarProfileRecord {
        let data = try Data(contentsOf: sourceURL)
        guard data.count >= 16 else {
            throw NSError(domain: "AvatarProfile", code: 1, userInfo: [NSLocalizedDescriptionKey: "Portrait image is empty or corrupted."])
        }
        let ext: String
        if data.starts(with: [0x89, 0x50, 0x4E, 0x47]) {
            ext = "png"
        } else if data.starts(with: [0xFF, 0xD8, 0xFF]) {
            ext = "jpg"
        } else if data.count >= 12, String(data: data[0..<4], encoding: .ascii) == "RIFF",
                  String(data: data[8..<12], encoding: .ascii) == "WEBP" {
            ext = "webp"
        } else {
            let lower = sourceURL.pathExtension.lowercased()
            switch lower {
            case "png": ext = "png"
            case "jpg", "jpeg": ext = "jpg"
            case "webp": ext = "webp"
            default:
                throw NSError(domain: "AvatarProfile", code: 2, userInfo: [NSLocalizedDescriptionKey: "Portrait must be a PNG, JPG, or WebP image."])
            }
        }
        let dir = avatarDir(configDir: configDir)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let dstName = "portrait.\(ext)"
        let dst = dir.appendingPathComponent(dstName)
        try data.write(to: dst, options: .atomic)
        for old in ["portrait.png", "portrait.jpg", "portrait.webp"] where old != dstName {
            try? FileManager.default.removeItem(at: dir.appendingPathComponent(old))
        }
        var profile = load(configDir: configDir)
        profile.portraitPath = dst.path
        if let oldIdle = profile.idleLoopPath {
            try? FileManager.default.removeItem(atPath: oldIdle)
            profile.idleLoopPath = nil
        }
        try save(profile, configDir: configDir)
        return profile
    }

    /// Imports a voice recording (`WAV`, `MP3`, `M4A`, `MOV`, `MP4`, etc.) into
    /// `configDir/avatar/voice_sample.wav`, clearing stale cached voice clones.
    public static func importVoiceSample(
        from sourceURL: URL,
        configDir: URL,
        transcript: String? = nil
    ) async throws -> AvatarProfileRecord {
        guard FileManager.default.fileExists(atPath: sourceURL.path) else {
            throw NSError(domain: "AvatarProfile", code: 3, userInfo: [NSLocalizedDescriptionKey: "Voice file not found."])
        }
        let dir = avatarDir(configDir: configDir)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let dstWav = dir.appendingPathComponent("voice_sample.wav")

        let durationSec: Double
        if sourceURL.pathExtension.lowercased() == "wav",
           let raw = try? Data(contentsOf: sourceURL),
           let measured = measureWavDurationSec(raw) {
            if sourceURL.standardizedFileURL != dstWav.standardizedFileURL {
                try raw.write(to: dstWav, options: .atomic)
            }
            durationSec = measured
        } else {
            durationSec = try await transcodeAudioToPCM16Wav(sourceURL: sourceURL, destinationURL: dstWav)
        }

        guard durationSec >= 1.0 else {
            try? FileManager.default.removeItem(at: dstWav)
            throw NSError(
                domain: "AvatarProfile",
                code: 4,
                userInfo: [NSLocalizedDescriptionKey: String(format: "Voice sample is too short (%.1fs) — provide at least 3–15 seconds of clear speech.", durationSec)]
            )
        }

        var profile = load(configDir: configDir)
        profile.voiceSamplePath = dstWav.path
        profile.voiceDurationSec = durationSec
        if let transcript {
            profile.voiceTranscript = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        profile.clearVoiceCloneCaches()
        try save(profile, configDir: configDir)
        clearTtsConfigVoiceClone(configDir: configDir)
        return profile
    }

    public static func writeSilentPCM16Wav(to url: URL, durationSec: Double, sampleRate: Int = 16_000) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        let sr = max(16_000, sampleRate)
        let frames = Int((max(0.5, durationSec) * Double(sr)).rounded())
        let pcm = Data(count: frames * 2)
        try writePCM16Wav(to: url, sampleRate: UInt32(sr), channels: 1, pcmBytes: pcm)
    }

    public static func writePCM16Wav(to url: URL, sampleRate: UInt32, channels: UInt16, pcmBytes: Data) throws {
        let ch = max(UInt16(1), channels)
        let sr = max(UInt32(8_000), sampleRate)
        let blockAlign = ch * 2
        let alignedLen = (pcmBytes.count / Int(blockAlign)) * Int(blockAlign)
        let dataBytes = UInt32(alignedLen)
        let byteRate = sr * UInt32(blockAlign)

        var out = Data(capacity: 44 + alignedLen)
        func appendLE<T: FixedWidthInteger>(_ value: T) {
            var le = value.littleEndian
            withUnsafeBytes(of: &le) { out.append(contentsOf: $0) }
        }
        out.append(contentsOf: "RIFF".utf8)
        appendLE(UInt32(36) &+ dataBytes)
        out.append(contentsOf: "WAVEfmt ".utf8)
        appendLE(UInt32(16))
        appendLE(UInt16(1))
        appendLE(ch)
        appendLE(sr)
        appendLE(byteRate)
        appendLE(blockAlign)
        appendLE(UInt16(16))
        out.append(contentsOf: "data".utf8)
        appendLE(dataBytes)
        out.append(pcmBytes.prefix(alignedLen))
        try out.write(to: url, options: .atomic)
    }

    public static func measureWavDurationSec(_ data: Data) -> Double? {
        guard data.count >= 44,
              String(data: data[0..<4], encoding: .ascii) == "RIFF",
              String(data: data[8..<12], encoding: .ascii) == "WAVE" else { return nil }
        var pos = 12
        var byteRate: UInt32 = 0
        var dataSize: UInt32 = 0
        while pos + 8 <= data.count {
            let tag = String(data: data[pos..<(pos + 4)], encoding: .ascii) ?? ""
            let size = data.subdata(in: (pos + 4)..<(pos + 8)).withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) }.littleEndian
            pos += 8
            let end = min(data.count, pos + Int(size))
            if tag == "fmt ", end - pos >= 12 {
                byteRate = data.subdata(in: (pos + 8)..<(pos + 12)).withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) }.littleEndian
            } else if tag == "data" {
                dataSize = UInt32(end - pos)
            }
            pos = end + Int(size & 1)
        }
        guard byteRate > 0, dataSize > 0 else { return nil }
        return Double(dataSize) / Double(byteRate)
    }

    public static func transcodeAudioToPCM16Wav(sourceURL: URL, destinationURL: URL) async throws -> Double {
        let asset = AVURLAsset(url: sourceURL)
        let audioTracks = try await asset.loadTracks(withMediaType: .audio)
        guard let audioTrack = audioTracks.first else {
            throw NSError(domain: "AvatarProfile", code: 5, userInfo: [NSLocalizedDescriptionKey: "Selected file contains no audio track."])
        }
        let reader = try AVAssetReader(asset: asset)
        let outputSettings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: 48_000,
            AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false,
        ]
        let output = AVAssetReaderTrackOutput(track: audioTrack, outputSettings: outputSettings)
        guard reader.canAdd(output) else {
            throw NSError(domain: "AvatarProfile", code: 6, userInfo: [NSLocalizedDescriptionKey: "Could not read audio track from file."])
        }
        reader.add(output)
        guard reader.startReading() else {
            throw reader.error ?? NSError(domain: "AvatarProfile", code: 7, userInfo: [NSLocalizedDescriptionKey: "Audio decode failed."])
        }
        var pcm = Data()
        while let sampleBuffer = output.copyNextSampleBuffer() {
            if let block = CMSampleBufferGetDataBuffer(sampleBuffer) {
                let len = CMBlockBufferGetDataLength(block)
                if len > 0 {
                    var chunk = Data(count: len)
                    chunk.withUnsafeMutableBytes { raw in
                        if let base = raw.baseAddress {
                            _ = CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: len, destination: base)
                        }
                    }
                    pcm.append(chunk)
                }
            }
        }
        if reader.status == .failed {
            throw reader.error ?? NSError(domain: "AvatarProfile", code: 8, userInfo: [NSLocalizedDescriptionKey: "Audio conversion failed."])
        }
        try writePCM16Wav(to: destinationURL, sampleRate: 48_000, channels: 1, pcmBytes: pcm)
        return Double(pcm.count) / Double(48_000 * 2)
    }

    // MARK: - Sync fal.ai fields with Rust `configDir/tts-config.json`

    public struct FalTtsDiskFields: Sendable {
        public let voiceModel: String?
        public let videoModel: String?
        public let resolution: String?
        public let lipsyncMode: String?
        public let minimaxVoiceId: String?
    }

    public static func readTtsConfigFalFields(configDir: URL) -> FalTtsDiskFields {
        let url = configDir.appendingPathComponent("tts-config.json")
        guard let data = try? Data(contentsOf: url),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return FalTtsDiskFields(voiceModel: nil, videoModel: nil, resolution: nil, lipsyncMode: nil, minimaxVoiceId: nil)
        }
        return FalTtsDiskFields(
            voiceModel: obj["falVoiceModel"] as? String,
            videoModel: obj["falVideoModel"] as? String,
            resolution: obj["falVideoResolution"] as? String,
            lipsyncMode: obj["falLipsyncMode"] as? String,
            minimaxVoiceId: obj["falMinimaxVoiceId"] as? String
        )
    }

    public static func patchTtsConfigFalFields(
        configDir: URL,
        voiceModel: String,
        videoModel: String,
        resolution: String,
        lipsyncMode: String
    ) {
        let url = configDir.appendingPathComponent("tts-config.json")
        var obj: [String: Any] = [:]
        if let data = try? Data(contentsOf: url),
           let existing = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            obj = existing
        }
        obj["ttsProvider"] = "fal"
        obj["falVoiceModel"] = voiceModel
        obj["falVideoModel"] = videoModel
        obj["falVideoResolution"] = AvatarProfileRecord.normalizeVideoResolution(resolution)
        obj["falLipsyncMode"] = lipsyncMode
        if let encoded = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted, .sortedKeys]) {
            try? FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
            try? encoded.write(to: url, options: .atomic)
        }
    }

    public static func clearTtsConfigVoiceClone(configDir: URL) {
        let url = configDir.appendingPathComponent("tts-config.json")
        guard let data = try? Data(contentsOf: url),
              var obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return
        }
        obj.removeValue(forKey: "falMinimaxVoiceId")
        if let encoded = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted, .sortedKeys]) {
            try? encoded.write(to: url, options: .atomic)
        }
    }
}

// MARK: - Speech Cue Draft Model

public struct AvatarStudioCueDraft: Identifiable, Codable, Equatable, Sendable {
    public var id: String
    public var startSec: Double
    public var text: String

    public init(id: String = "cue_\(UUID().uuidString.prefix(8))", startSec: Double, text: String) {
        self.id = id
        self.startSec = max(0, startSec)
        self.text = text
    }

    public static func estimateSpeechDurationSec(_ text: String) -> Double {
        let words = text.split(whereSeparator: { $0.isWhitespace }).count
        guard words > 0 else { return 1.5 }
        return max(1.2, Double(words) / 2.55)
    }

    public var estimatedDurationSec: Double {
        Self.estimateSpeechDurationSec(text)
    }

    public var estimatedEndSec: Double {
        startSec + estimatedDurationSec
    }

    public static func decodeFromCameraTrack(_ track: AxcutCameraTrackModel?) -> [AvatarStudioCueDraft] {
        guard let rawCues = track?.avatarCues else { return [] }
        var out: [AvatarStudioCueDraft] = []
        for raw in rawCues {
            guard case let .object(dict) = raw else { continue }
            let id: String = {
                if case let .string(s) = dict["id"], !s.isEmpty { return s }
                return "cue_\(UUID().uuidString.prefix(8))"
            }()
            let startSec: Double = {
                if case let .double(d) = dict["startSec"] { return max(0, d) }
                if case let .int(i) = dict["startSec"] { return max(0, Double(i)) }
                return 0
            }()
            let text: String = {
                if case let .string(s) = dict["text"] { return s }
                return ""
            }()
            out.append(AvatarStudioCueDraft(id: id, startSec: startSec, text: text))
        }
        return out.sorted { $0.startSec < $1.startSec }
    }

    public static func encodeToAnyCodable(_ cues: [AvatarStudioCueDraft], resolvedEndById: [String: Double] = [:]) -> [AnyCodableValue] {
        cues.sorted { $0.startSec < $1.startSec }.map { cue in
            let endSec = resolvedEndById[cue.id] ?? cue.estimatedEndSec
            return .object([
                "id": .string(cue.id),
                "startSec": .double(cue.startSec),
                "endSec": .double(max(cue.startSec + 0.2, endSec)),
                "text": .string(cue.text),
            ])
        }
    }
}

// MARK: - fal.ai Avatar Pipeline Client (Voice Clone + TTS + Idle Loop + Avatar Video + Composition)

public struct GeneratedAvatarTimelineResult: Sendable {
    public let videoURL: URL
    public let audioURL: URL
    public let durationSec: Double
    public let resolvedCues: [(id: String, startSec: Double, endSec: Double, text: String)]
    public let idleLoopURL: URL?
}

public enum FalAvatarPipelineClient {
    public enum PipelineError: LocalizedError, Sendable {
        case missingApiKey
        case missingPortrait
        case emptyScript
        case httpFailed(String)
        case invalidResponse(String)
        case cancelled

        public var errorDescription: String? {
            switch self {
            case .missingApiKey:
                return "Missing fal.ai API key — add your key in AI Settings → Voice & Lip-Sync."
            case .missingPortrait:
                return "No avatar portrait saved yet — record a 10 s reference or import a portrait photo first."
            case .emptyScript:
                return "Add at least one non-empty speech cue before generating."
            case let .httpFailed(msg):
                return msg
            case let .invalidResponse(msg):
                return msg
            case .cancelled:
                return "Avatar generation cancelled."
            }
        }
    }

    public static func uploadBytes(
        apiKey: String,
        fileName: String,
        contentType: String,
        data: Data
    ) async throws -> String {
        let key = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else { throw PipelineError.missingApiKey }
        try Task.checkCancellation()

        func dataUriFallback() -> String? {
            guard data.count <= 4 * 1024 * 1024 else { return nil }
            return "data:\(contentType);base64,\(data.base64EncodedString())"
        }

        guard let initURL = URL(string: "https://rest.alpha.fal.ai/storage/upload/initiate?storage_type=fal-cdn-v3") else {
            throw PipelineError.invalidResponse("Invalid fal.ai storage URL.")
        }
        var initReq = URLRequest(url: initURL, timeoutInterval: 30)
        initReq.httpMethod = "POST"
        initReq.setValue("Key \(key)", forHTTPHeaderField: "Authorization")
        initReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
        initReq.setValue("application/json", forHTTPHeaderField: "Accept")
        initReq.httpBody = try JSONSerialization.data(withJSONObject: [
            "file_name": fileName,
            "content_type": contentType,
        ])

        do {
            let (respData, resp) = try await URLSession.shared.data(for: initReq)
            let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            if (200...299).contains(status),
               let obj = try? JSONSerialization.jsonObject(with: respData) as? [String: Any],
               let uploadUrlStr = (obj["upload_url"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
               let fileUrlStr = (obj["file_url"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
               !uploadUrlStr.isEmpty, !fileUrlStr.isEmpty,
               let putURL = URL(string: uploadUrlStr) {
                var putReq = URLRequest(url: putURL, timeoutInterval: 120)
                putReq.httpMethod = "PUT"
                putReq.setValue(contentType, forHTTPHeaderField: "Content-Type")
                putReq.httpBody = data
                let (_, putResp) = try await URLSession.shared.data(for: putReq)
                let putStatus = (putResp as? HTTPURLResponse)?.statusCode ?? 0
                if (200...299).contains(putStatus) {
                    return fileUrlStr
                }
                if let fallback = dataUriFallback() { return fallback }
                throw PipelineError.httpFailed("fal.ai upload failed (HTTP \(putStatus)).")
            }
            if (401...403).contains(status) {
                throw PipelineError.httpFailed("fal.ai rejected your API key (HTTP \(status)).")
            }
            if let fallback = dataUriFallback() { return fallback }
            throw PipelineError.httpFailed("fal.ai storage initiate failed (HTTP \(status)).")
        } catch let err as PipelineError {
            throw err
        } catch {
            if let fallback = dataUriFallback() { return fallback }
            throw error
        }
    }

    public static func queueRunData(
        apiKey: String,
        modelPath: String,
        payloadData: Data,
        onProgress: @escaping @Sendable (String) -> Void
    ) async throws -> Data {
        let key = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else { throw PipelineError.missingApiKey }
        try Task.checkCancellation()

        let cleanPath = modelPath.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
        let base = "https://queue.fal.run"
        guard let submitURL = URL(string: "\(base)/\(cleanPath)") else {
            throw PipelineError.invalidResponse("Invalid fal.ai model URL: \(cleanPath)")
        }

        var submitReq = URLRequest(url: submitURL, timeoutInterval: 120)
        submitReq.httpMethod = "POST"
        submitReq.setValue("Key \(key)", forHTTPHeaderField: "Authorization")
        submitReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
        submitReq.setValue("application/json", forHTTPHeaderField: "Accept")
        submitReq.httpBody = payloadData

        onProgress("Submitting to fal.ai (\(cleanPath))…")
        let (submitData, submitResp) = try await URLSession.shared.data(for: submitReq)
        let submitStatus = (submitResp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200...299).contains(submitStatus) else {
            let bodyText = String(data: submitData, encoding: .utf8) ?? ""
            throw PipelineError.httpFailed("fal.ai \(cleanPath) failed (HTTP \(submitStatus)): \(bodyText.prefix(200))")
        }

        guard let ticket = try? JSONSerialization.jsonObject(with: submitData) as? [String: Any] else {
            throw PipelineError.invalidResponse("fal.ai \(cleanPath) returned invalid JSON.")
        }

        let statusUrlStr = (ticket["status_url"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let responseUrlStr = (ticket["response_url"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cancelUrlStr = (ticket["cancel_url"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let reqId = (ticket["request_id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let initialStatus = (ticket["status"] as? String ?? "").uppercased()

        let isQueued = (statusUrlStr?.isEmpty == false)
            || (responseUrlStr?.isEmpty == false)
            || (!reqId.isEmpty && (initialStatus == "IN_QUEUE" || initialStatus == "IN_PROGRESS"))
        if !isQueued {
            return submitData
        }

        let resolvedStatusURL = URL(string: (statusUrlStr?.isEmpty == false) ? statusUrlStr! : "\(base)/\(cleanPath)/requests/\(reqId)/status")
        let resolvedResponseURL = URL(string: (responseUrlStr?.isEmpty == false) ? responseUrlStr! : "\(base)/\(cleanPath)/requests/\(reqId)")
        guard let pollURL = resolvedStatusURL, let finalURL = resolvedResponseURL else {
            throw PipelineError.invalidResponse("fal.ai queue ticket missing status/response URLs.")
        }

        let deadline = Date().addingTimeInterval(900)
        while Date() < deadline {
            if Task.isCancelled {
                if let cancelStr = cancelUrlStr, cancelStr.hasPrefix(base), let cancelURL = URL(string: cancelStr) {
                    var cancelReq = URLRequest(url: cancelURL, timeoutInterval: 4)
                    cancelReq.httpMethod = "PUT"
                    cancelReq.setValue("Key \(key)", forHTTPHeaderField: "Authorization")
                    _ = try? await URLSession.shared.data(for: cancelReq)
                }
                throw PipelineError.cancelled
            }
            try await Task.sleep(nanoseconds: 1_500_000_000)

            var pollReq = URLRequest(url: pollURL, timeoutInterval: 30)
            pollReq.httpMethod = "GET"
            pollReq.setValue("Key \(key)", forHTTPHeaderField: "Authorization")
            pollReq.setValue("application/json", forHTTPHeaderField: "Accept")
            let (pollData, pollResp) = try await URLSession.shared.data(for: pollReq)
            let pollCode = (pollResp as? HTTPURLResponse)?.statusCode ?? 0
            if (200...299).contains(pollCode),
               let pollObj = try? JSONSerialization.jsonObject(with: pollData) as? [String: Any] {
                let st = (pollObj["status"] as? String ?? "").uppercased()
                if st == "COMPLETED" {
                    var resReq = URLRequest(url: finalURL, timeoutInterval: 60)
                    resReq.httpMethod = "GET"
                    resReq.setValue("Key \(key)", forHTTPHeaderField: "Authorization")
                    resReq.setValue("application/json", forHTTPHeaderField: "Accept")
                    let (finalData, finalResp) = try await URLSession.shared.data(for: resReq)
                    let finalCode = (finalResp as? HTTPURLResponse)?.statusCode ?? 0
                    guard (200...299).contains(finalCode) else {
                        throw PipelineError.httpFailed("fal.ai result fetch failed (HTTP \(finalCode)).")
                    }
                    return finalData
                } else if st == "FAILED" || st == "ERROR" {
                    let msg = (pollObj["error"] as? String) ?? "fal.ai generation failed."
                    throw PipelineError.httpFailed(msg)
                } else if st == "IN_QUEUE" {
                    if let pos = pollObj["queue_position"] as? Int {
                        onProgress("Queued on fal.ai (#\(pos))…")
                    } else {
                        onProgress("Queued on fal.ai…")
                    }
                } else if st == "IN_PROGRESS" {
                    onProgress("Processing on fal.ai…")
                }
            }
        }
        throw PipelineError.httpFailed("fal.ai request timed out.")
    }

    public static func generateIdleLoop(
        configDir: URL,
        apiKey: String,
        avatarModel: String,
        resolution: String,
        onProgress: @escaping @Sendable (String) -> Void
    ) async throws -> URL {
        var profile = AvatarProfileDiskStore.load(configDir: configDir)
        guard let portraitPath = profile.portraitPath, FileManager.default.fileExists(atPath: portraitPath) else {
            throw PipelineError.missingPortrait
        }
        let portraitURL = URL(fileURLWithPath: portraitPath)
        let portraitData = try Data(contentsOf: portraitURL)
        let mime: String = {
            switch portraitURL.pathExtension.lowercased() {
            case "jpg", "jpeg": return "image/jpeg"
            case "webp": return "image/webp"
            default: return "image/png"
            }
        }()

        let tmpSilent = FileManager.default.temporaryDirectory
            .appendingPathComponent("os_idle_silent_\(UUID().uuidString).wav")
        defer { try? FileManager.default.removeItem(at: tmpSilent) }
        try AvatarProfileDiskStore.writeSilentPCM16Wav(to: tmpSilent, durationSec: AvatarProfileRecord.idleLoopRawSec)
        let silentData = try Data(contentsOf: tmpSilent)

        onProgress("Uploading portrait & silent reference…")
        let imageRemoteURL = try await uploadBytes(
            apiKey: apiKey,
            fileName: portraitURL.lastPathComponent,
            contentType: mime,
            data: portraitData
        )
        let audioRemoteURL = try await uploadBytes(
            apiKey: apiKey,
            fileName: "idle_silence.wav",
            contentType: "audio/wav",
            data: silentData
        )

        let endpoint = AvatarProfileRecord.avatarModelEndpoint(avatarModel)
        let normRes = AvatarProfileRecord.normalizeVideoResolution(resolution)
        let payload: [String: Any] = [
            "image_url": imageRemoteURL,
            "audio_url": audioRemoteURL,
            "resolution": normRes,
            "prompt": AvatarProfileRecord.idlePrompt,
        ]
        let payloadData = try JSONSerialization.data(withJSONObject: payload)
        let resultData = try await queueRunData(
            apiKey: apiKey,
            modelPath: endpoint,
            payloadData: payloadData,
            onProgress: onProgress
        )

        guard let obj = try? JSONSerialization.jsonObject(with: resultData) as? [String: Any],
              let videoURLStr = ((obj["video"] as? [String: Any])?["url"] as? String)
                ?? (obj["video_url"] as? String),
              let dlURL = URL(string: videoURLStr) else {
            throw PipelineError.invalidResponse("fal.ai Idle Loop response missing video URL.")
        }

        onProgress("Downloading reusable Idle Loop…")
        let (videoBytes, dlResp) = try await URLSession.shared.data(from: dlURL)
        let dlStatus = (dlResp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200...299).contains(dlStatus), !videoBytes.isEmpty else {
            throw PipelineError.httpFailed("Failed to download Idle Loop video (HTTP \(dlStatus)).")
        }

        let dst = AvatarProfileDiskStore.avatarDir(configDir: configDir)
            .appendingPathComponent("idle_loop.mp4")
        try FileManager.default.createDirectory(at: dst.deletingLastPathComponent(), withIntermediateDirectories: true)
        try videoBytes.write(to: dst, options: .atomic)

        profile.idleLoopPath = dst.path
        profile.avatarModel = AvatarProfileRecord.normalizeAvatarModel(avatarModel)
        profile.avatarResolution = normRes
        try AvatarProfileDiskStore.save(profile, configDir: configDir)
        return dst
    }

    public static func generateAvatarTimeline(
        configDir: URL,
        apiKey: String,
        cues: [AvatarStudioCueDraft],
        targetDurationSec: Double,
        voiceModel: String,
        avatarModel: String,
        resolution: String,
        language: String,
        stylePrompt: String?,
        onProgress: @escaping @Sendable (String) -> Void
    ) async throws -> GeneratedAvatarTimelineResult {
        let key = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else { throw PipelineError.missingApiKey }

        let activeCues = cues
            .map { AvatarStudioCueDraft(id: $0.id, startSec: max(0, $0.startSec), text: $0.text.trimmingCharacters(in: .whitespacesAndNewlines)) }
            .filter { !$0.text.isEmpty }
            .sorted { $0.startSec < $1.startSec }
        guard !activeCues.isEmpty else { throw PipelineError.emptyScript }

        var profile = AvatarProfileDiskStore.load(configDir: configDir)
        guard let portraitPath = profile.portraitPath, FileManager.default.fileExists(atPath: portraitPath) else {
            throw PipelineError.missingPortrait
        }

        let normAvatarModel = AvatarProfileRecord.normalizeAvatarModel(avatarModel)
        let normRes = AvatarProfileRecord.normalizeVideoResolution(resolution)
        let effectiveVoiceModel: String = {
            if profile.hasVoiceSample {
                return voiceModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "minimax-2.8-hd" : voiceModel
            }
            return AvatarProfileRecord.voiceModelUsesCloning(voiceModel) ? "elevenlabs-v4-turbo" : voiceModel
        }()

        // Step 1: Clone voice once if needed and cache on AvatarProfileRecord
        var clonedVoiceRef = ""
        if profile.hasVoiceSample && AvatarProfileRecord.voiceModelUsesCloning(effectiveVoiceModel) {
            if let cached = profile.cachedVoiceClone(for: effectiveVoiceModel) {
                clonedVoiceRef = cached
            } else if let samplePath = profile.voiceSamplePath,
                      let sampleData = try? Data(contentsOf: URL(fileURLWithPath: samplePath)) {
                onProgress("[1/5] Cloning your voice on fal.ai…")
                let uploadedAudio = try await uploadBytes(
                    apiKey: key,
                    fileName: "voice_sample.wav",
                    contentType: "audio/wav",
                    data: sampleData
                )
                switch effectiveVoiceModel {
                case "chatterbox-multilingual":
                    clonedVoiceRef = uploadedAudio
                case "qwen3-tts-1.7b":
                    var body: [String: Any] = ["audio_url": uploadedAudio]
                    if !profile.voiceTranscript.isEmpty {
                        body["reference_text"] = profile.voiceTranscript
                    }
                    let resData = try await queueRunData(
                        apiKey: key,
                        modelPath: "fal-ai/qwen-3-tts/clone-voice/1.7b",
                        payloadData: try JSONSerialization.data(withJSONObject: body),
                        onProgress: onProgress
                    )
                    if let obj = try? JSONSerialization.jsonObject(with: resData) as? [String: Any],
                       let emb = ((obj["speaker_embedding"] as? [String: Any])?["url"] as? String)
                        ?? (obj["speaker_embedding_url"] as? String),
                       !emb.isEmpty {
                        clonedVoiceRef = emb
                    }
                default:
                    let body: [String: Any] = ["audio_url": uploadedAudio]
                    let resData = try await queueRunData(
                        apiKey: key,
                        modelPath: "fal-ai/minimax/voice-clone",
                        payloadData: try JSONSerialization.data(withJSONObject: body),
                        onProgress: onProgress
                    )
                    if let obj = try? JSONSerialization.jsonObject(with: resData) as? [String: Any],
                       let vid = (obj["custom_voice_id"] as? String) ?? (obj["voice_id"] as? String),
                       !vid.isEmpty {
                        clonedVoiceRef = vid
                    }
                }
                if !clonedVoiceRef.isEmpty {
                    profile.setCachedVoiceClone(clonedVoiceRef, for: effectiveVoiceModel)
                    try? AvatarProfileDiskStore.save(profile, configDir: configDir)
                }
            }
        }

        let cacheDir = configDir.appendingPathComponent("tts_cache", isDirectory: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)

        // Step 2: Synthesize each cue via fal.ai TTS
        var synthCues: [(id: String, startSec: Double, durationSec: Double, text: String, audioURL: URL, remoteAudioURL: String)] = []
        var prevEnd = 0.0
        for (idx, cue) in activeCues.enumerated() {
            try Task.checkCancellation()
            onProgress("[2/5] Synthesizing cue \(idx + 1)/\(activeCues.count)…")
            let (ttsEndpoint, ttsPayload, ext) = buildTtsRequest(
                voiceModel: effectiveVoiceModel,
                text: cue.text,
                voiceRef: clonedVoiceRef,
                language: language
            )
            let ttsData = try await queueRunData(
                apiKey: key,
                modelPath: ttsEndpoint,
                payloadData: try JSONSerialization.data(withJSONObject: ttsPayload),
                onProgress: onProgress
            )
            guard let obj = try? JSONSerialization.jsonObject(with: ttsData) as? [String: Any],
                  let audioUrlStr = ((obj["audio"] as? [String: Any])?["url"] as? String)
                    ?? (obj["audio_url"] as? String),
                  let dlURL = URL(string: audioUrlStr) else {
                throw PipelineError.invalidResponse("fal.ai TTS response missing audio URL.")
            }
            let (audioBytes, _) = try await URLSession.shared.data(from: dlURL)
            let localAudio = cacheDir.appendingPathComponent("avatar_cue_\(UUID().uuidString).\(ext)")
            try audioBytes.write(to: localAudio, options: .atomic)
            let avAsset = AVURLAsset(url: localAudio)
            let loadedDur = (try? await avAsset.load(.duration))?.seconds ?? cue.estimatedDurationSec
            let dur = (loadedDur.isFinite && loadedDur > 0.25) ? loadedDur : cue.estimatedDurationSec
            let start = idx == 0 ? max(0, cue.startSec) : max(cue.startSec, prevEnd + 0.15)
            prevEnd = start + dur
            synthCues.append((cue.id, start, dur, cue.text, localAudio, audioUrlStr))
        }

        // Step 3: Ensure reusable Idle Loop exists once
        let idleLoopURL: URL?
        if profile.hasIdleLoop, let path = profile.idleLoopPath {
            idleLoopURL = URL(fileURLWithPath: path)
        } else {
            onProgress("[3/5] Generating reusable Idle Loop (once)…")
            idleLoopURL = try? await generateIdleLoop(
                configDir: configDir,
                apiKey: key,
                avatarModel: normAvatarModel,
                resolution: normRes,
                onProgress: onProgress
            )
        }

        // Step 4: Upload portrait once and render each cue video on fal.ai
        let portraitURL = URL(fileURLWithPath: portraitPath)
        let portraitData = try Data(contentsOf: portraitURL)
        let portraitMime: String = {
            switch portraitURL.pathExtension.lowercased() {
            case "jpg", "jpeg": return "image/jpeg"
            case "webp": return "image/webp"
            default: return "image/png"
            }
        }()
        onProgress("[4/5] Uploading portrait for avatar animation…")
        let remotePortraitURL = try await uploadBytes(
            apiKey: key,
            fileName: portraitURL.lastPathComponent,
            contentType: portraitMime,
            data: portraitData
        )

        let avatarEndpoint = AvatarProfileRecord.avatarModelEndpoint(normAvatarModel)
        let trimmedPrompt = stylePrompt?.trimmingCharacters(in: .whitespacesAndNewlines)
        var renderedCues: [(id: String, startSec: Double, durationSec: Double, text: String, videoURL: URL, audioURL: URL)] = []

        for (idx, item) in synthCues.enumerated() {
            try Task.checkCancellation()
            onProgress("[4/5] Rendering avatar cue \(idx + 1)/\(synthCues.count)…")
            var body: [String: Any] = [
                "image_url": remotePortraitURL,
                "audio_url": item.remoteAudioURL,
                "resolution": normRes,
            ]
            if let p = trimmedPrompt, !p.isEmpty {
                body["prompt"] = p
            }
            let resData = try await queueRunData(
                apiKey: key,
                modelPath: avatarEndpoint,
                payloadData: try JSONSerialization.data(withJSONObject: body),
                onProgress: onProgress
            )
            guard let obj = try? JSONSerialization.jsonObject(with: resData) as? [String: Any],
                  let videoUrlStr = ((obj["video"] as? [String: Any])?["url"] as? String)
                    ?? (obj["video_url"] as? String),
                  let dlURL = URL(string: videoUrlStr) else {
                throw PipelineError.invalidResponse("fal.ai avatar video response missing video URL.")
            }
            let (videoBytes, _) = try await URLSession.shared.data(from: dlURL)
            let localVideo = cacheDir.appendingPathComponent("avatar_vid_\(UUID().uuidString).mp4")
            try videoBytes.write(to: localVideo, options: .atomic)
            renderedCues.append((item.id, item.startSec, item.durationSec, item.text, localVideo, item.audioURL))
        }

        // Step 5: Compose clip-length video + audio via native AVMutableComposition
        onProgress("[5/5] Composing avatar timeline video & audio…")
        let totalDur = max(targetDurationSec, prevEnd, 1.0)
        let finalVideoURL = cacheDir.appendingPathComponent("avatar_timeline_\(UUID().uuidString).mp4")
        let finalAudioURL = cacheDir.appendingPathComponent("avatar_timeline_\(UUID().uuidString).m4a")

        try await composeTimelineAssets(
            renderedCues: renderedCues,
            idleLoopURL: idleLoopURL,
            totalDurationSec: totalDur,
            outputVideoURL: finalVideoURL,
            outputAudioURL: finalAudioURL
        )

        let resolved = renderedCues.map { (id: $0.id, startSec: $0.startSec, endSec: $0.startSec + $0.durationSec, text: $0.text) }
        return GeneratedAvatarTimelineResult(
            videoURL: finalVideoURL,
            audioURL: finalAudioURL,
            durationSec: totalDur,
            resolvedCues: resolved,
            idleLoopURL: idleLoopURL
        )
    }

    private static func buildTtsRequest(
        voiceModel: String,
        text: String,
        voiceRef: String,
        language: String
    ) -> (endpoint: String, payload: [String: Any], ext: String) {
        let isURL = voiceRef.hasPrefix("http://") || voiceRef.hasPrefix("https://") || voiceRef.hasPrefix("data:")
        let langShort = language.lowercased().hasPrefix("fr") ? "french" : "english"
        switch voiceModel.trimmingCharacters(in: .whitespacesAndNewlines) {
        case "chatterbox-multilingual":
            if isURL {
                return (
                    "fal-ai/chatterbox/text-to-speech/multilingual",
                    ["text": text, "voice": voiceRef, "custom_audio_language": langShort],
                    "wav"
                )
            }
            return (
                "fal-ai/chatterbox/text-to-speech/multilingual",
                ["text": text, "voice": langShort],
                "wav"
            )
        case "qwen3-tts-1.7b":
            let qLang = language.lowercased().hasPrefix("fr") ? "French" : "English"
            if isURL {
                return (
                    "fal-ai/qwen-3-tts/text-to-speech/1.7b",
                    ["text": text, "speaker_voice_embedding_file_url": voiceRef, "language": qLang],
                    "wav"
                )
            }
            return (
                "fal-ai/qwen-3-tts/text-to-speech/1.7b",
                ["text": text, "voice": "Vivian", "language": qLang],
                "wav"
            )
        case "elevenlabs-v4-turbo":
            return ("elevenlabs/tts/eleven-v4-turbo", ["text": text], "mp3")
        case "elevenlabs-v4":
            return ("elevenlabs/tts/eleven-v4", ["text": text], "mp3")
        default:
            let effectiveVoice = (!voiceRef.isEmpty && !isURL) ? voiceRef : "Wise_Woman"
            return (
                "fal-ai/minimax/speech-2.8-hd",
                [
                    "prompt": text,
                    "voice_setting": ["voice_id": effectiveVoice, "emotion": "neutral"],
                    "audio_setting": ["sample_rate": 32000, "format": "mp3", "channel": 1],
                    "language_boost": "auto",
                ],
                "mp3"
            )
        }
    }

    private static func composeTimelineAssets(
        renderedCues: [(id: String, startSec: Double, durationSec: Double, text: String, videoURL: URL, audioURL: URL)],
        idleLoopURL: URL?,
        totalDurationSec: Double,
        outputVideoURL: URL,
        outputAudioURL: URL
    ) async throws {
        let timescale: CMTimeScale = 600
        let composition = AVMutableComposition()
        guard let compVideo = composition.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid),
              let compAudio = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) else {
            throw PipelineError.invalidResponse("Could not create AVFoundation composition tracks.")
        }

        let idleAsset = idleLoopURL.map { AVURLAsset(url: $0) }
        let idleVideoTrack = try? await idleAsset?.loadTracks(withMediaType: .video).first
        let idleDurSec: Double
        if let idleAsset,
           let loadedIdle = try? await idleAsset.load(.duration),
           loadedIdle.seconds.isFinite,
           loadedIdle.seconds > 0.2 {
            idleDurSec = loadedIdle.seconds
        } else {
            idleDurSec = 0
        }

        func fillGapWithIdle(from startSec: Double, to endSec: Double) throws {
            guard let idleVideoTrack, idleDurSec > 0.2, endSec - startSec > 0.05 else { return }
            var cursor = startSec
            while cursor < endSec - 0.04 {
                let slice = min(idleDurSec, endSec - cursor)
                let range = CMTimeRange(start: .zero, duration: CMTime(seconds: slice, preferredTimescale: timescale))
                try compVideo.insertTimeRange(range, of: idleVideoTrack, at: CMTime(seconds: cursor, preferredTimescale: timescale))
                cursor += slice
            }
        }

        var cursorSec = 0.0
        for cue in renderedCues {
            if cue.startSec > cursorSec + 0.05 {
                try fillGapWithIdle(from: cursorSec, to: cue.startSec)
            }
            let cueVideoAsset = AVURLAsset(url: cue.videoURL)
            if let vTrack = try await cueVideoAsset.loadTracks(withMediaType: .video).first {
                let vDur = (try await cueVideoAsset.load(.duration)).seconds
                let dur = max(0.1, min(cue.durationSec, vDur.isFinite && vDur > 0.1 ? vDur : cue.durationSec))
                let range = CMTimeRange(start: .zero, duration: CMTime(seconds: dur, preferredTimescale: timescale))
                try compVideo.insertTimeRange(range, of: vTrack, at: CMTime(seconds: cue.startSec, preferredTimescale: timescale))
            }
            let cueAudioAsset = AVURLAsset(url: cue.audioURL)
            if let aTrack = try await cueAudioAsset.loadTracks(withMediaType: .audio).first {
                let aDur = (try await cueAudioAsset.load(.duration)).seconds
                let dur = max(0.1, aDur.isFinite && aDur > 0.1 ? aDur : cue.durationSec)
                let range = CMTimeRange(start: .zero, duration: CMTime(seconds: dur, preferredTimescale: timescale))
                try compAudio.insertTimeRange(range, of: aTrack, at: CMTime(seconds: cue.startSec, preferredTimescale: timescale))
            }
            cursorSec = max(cursorSec, cue.startSec + cue.durationSec)
        }
        if totalDurationSec > cursorSec + 0.05 {
            try fillGapWithIdle(from: cursorSec, to: totalDurationSec)
        }

        // Export combined MP4 video
        try? FileManager.default.removeItem(at: outputVideoURL)
        if let videoExporter = AVAssetExportSession(asset: composition, presetName: AVAssetExportPresetHighestQuality) {
            videoExporter.outputURL = outputVideoURL
            videoExporter.outputFileType = .mp4
            videoExporter.shouldOptimizeForNetworkUse = true
            await videoExporter.export()
            if videoExporter.status != .completed {
                if let fallback = renderedCues.first?.videoURL {
                    try FileManager.default.copyItem(at: fallback, to: outputVideoURL)
                } else {
                    throw videoExporter.error ?? PipelineError.invalidResponse("Video composition export failed.")
                }
            }
        } else if let fallback = renderedCues.first?.videoURL {
            try FileManager.default.copyItem(at: fallback, to: outputVideoURL)
        }

        // Export audio-only M4A master track
        let audioOnly = AVMutableComposition()
        if let dstAudio = audioOnly.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) {
            for cue in renderedCues {
                let cueAudioAsset = AVURLAsset(url: cue.audioURL)
                if let aTrack = try await cueAudioAsset.loadTracks(withMediaType: .audio).first {
                    let aDur = (try await cueAudioAsset.load(.duration)).seconds
                    let dur = max(0.1, aDur.isFinite && aDur > 0.1 ? aDur : cue.durationSec)
                    let range = CMTimeRange(start: .zero, duration: CMTime(seconds: dur, preferredTimescale: timescale))
                    try dstAudio.insertTimeRange(range, of: aTrack, at: CMTime(seconds: cue.startSec, preferredTimescale: timescale))
                }
            }
        }
        try? FileManager.default.removeItem(at: outputAudioURL)
        if let audioExporter = AVAssetExportSession(asset: audioOnly, presetName: AVAssetExportPresetAppleM4A) {
            audioExporter.outputURL = outputAudioURL
            audioExporter.outputFileType = .m4a
            await audioExporter.export()
            if audioExporter.status != .completed, let fallbackAudio = renderedCues.first?.audioURL {
                try? FileManager.default.copyItem(at: fallbackAudio, to: outputAudioURL)
            }
        } else if let fallbackAudio = renderedCues.first?.audioURL {
            try? FileManager.default.copyItem(at: fallbackAudio, to: outputAudioURL)
        }
    }
}

// MARK: - Avatar Script Studio Modal (`dlg.avatar_studio`)

@MainActor
private final class AvatarStudioProgressBox: ObservableObject {
    @Published var message: String = ""
}

@MainActor
public struct AvatarScriptStudioSheet: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public let secretStore: SecretStoreProtocol
    public let initialClipId: String?
    public var hostSize: CGSize?
    public var onClose: (() -> Void)?
    @Environment(\.dismiss) private var dismiss

    @StateObject private var progressBox = AvatarStudioProgressBox()
    @State private var selectedClipId: String = ""
    @State private var cues: [AvatarStudioCueDraft] = []
    @State private var selectedCueId: String?
    @State private var playheadSec: Double = 0
    @State private var isPlaying: Bool = false
    @State private var previewPlayer: AVPlayer?
    @State private var playbackTask: Task<Void, Never>?
    @State private var profile: AvatarProfileRecord = AvatarProfileRecord()
    @State private var stylePrompt: String = ""
    @State private var isGenerating: Bool = false
    @State private var isGeneratingIdle: Bool = false
    @State private var errorMessage: String?
    @State private var activeTask: Task<Void, Never>?
    @State private var draggingCueStartOrigin: [String: Double] = [:]

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        secretStore: SecretStoreProtocol = KeychainSecretStore(),
        initialClipId: String? = nil,
        hostSize: CGSize? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.secretStore = secretStore
        self.initialClipId = initialClipId
        self.hostSize = hostSize
        self.onClose = onClose
    }

    private var isFr: Bool { i18n.currentLocale.hasPrefix("fr") }

    private var orderedClips: [AxcutClipModel] {
        controller.document.timeline.clips.sorted { $0.timelineStartSec < $1.timelineStartSec }
    }

    private var activeClip: AxcutClipModel? {
        orderedClips.first(where: { $0.id == selectedClipId }) ?? orderedClips.first
    }

    private var activeAsset: AxcutAssetModel? {
        guard let clip = activeClip else { return nil }
        return controller.document.assets.first(where: { $0.id == clip.assetId })
    }

    private var clipDurationSec: Double {
        if let clip = activeClip {
            let span = max(0.0, clip.timelineEndSec - clip.timelineStartSec)
            let srcEnd = clip.sourceEndSec ?? (clip.sourceStartSec + span)
            return max(1.0, srcEnd - clip.sourceStartSec)
        }
        return 10.0
    }

    private var maxCueEndSec: Double {
        cues.map(\.estimatedEndSec).max() ?? 0.0
    }

    private var scaleDurationSec: Double {
        max(clipDurationSec, maxCueEndSec + 0.5, 2.0)
    }

    private var nonEmptyCueCount: Int {
        cues.filter { !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.count
    }

    private var totalSpeechSec: Double {
        cues
            .filter { !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
            .reduce(0.0) { $0 + $1.estimatedDurationSec }
    }

    private var activeCueIndexAtPlayhead: Int? {
        cues.firstIndex { playheadSec >= $0.startSec && playheadSec <= $0.estimatedEndSec }
    }

    private var selectedCueIndex: Int? {
        guard let selectedCueId else { return nil }
        return cues.firstIndex(where: { $0.id == selectedCueId })
    }

    public var body: some View {
        let p = services.palette
        let bounds = EditorResponsiveLayout.modalBounds(idealWidth: 1020, idealHeight: 700, hostSize: hostSize)
        let resolvedHeight = bounds.height ?? 700
        let compactHeight = resolvedHeight < 680
        let rightColW = min(390, max(310, floor(bounds.width * 0.39)))
        VStack(spacing: 0) {
            headerSection(palette: p)
            Divider().overlay(p.borderSoft)

            // Main 2-column split (Clip Preview + Idle Loop | Speech Cue Editor & List)
            HStack(alignment: .top, spacing: compactHeight ? 14 : 18) {
                ScrollView(.vertical) {
                    leftPreviewColumn(palette: p)
                        .frame(maxWidth: .infinity)
                }
                .frame(maxWidth: .infinity)
                rightCueEditorColumn(palette: p)
                    .frame(width: rightColW)
            }
            .padding(.horizontal, 22)
            .padding(.top, compactHeight ? 10 : 14)
            .padding(.bottom, compactHeight ? 8 : 12)
            .frame(maxHeight: .infinity)

            Divider().overlay(p.borderSoft)

            // Bottom Interactive Clip Avatar Timeline
            timelineSection(palette: p)
                .padding(.horizontal, 22)
                .padding(.vertical, compactHeight ? 8 : 12)

            Divider().overlay(p.border)

            // Pinned Footer
            footerSection(palette: p)
                .padding(.horizontal, 22)
                .padding(.vertical, compactHeight ? 9 : 12)
                .background(p.surface1)
        }
        .frame(width: bounds.width, height: resolvedHeight)
        .background(p.surface)
        .osDefaultCursor()
        .onAppear {
            loadInitialState()
        }
        .onDisappear {
            stopPlayback()
            activeTask?.cancel()
            activeTask = nil
        }
    }

    // MARK: - Header

    private func headerSection(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center, spacing: 12) {
                LucideIconView("sparkles", size: 18, strokeWidth: 2.0, fallback: "sparkles")
                    .foregroundStyle(p.brand)
                VStack(alignment: .leading, spacing: 2) {
                    Text(isFr ? "Studio Script Avatar" : "Avatar Script Studio")
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(activeAsset?.label ?? (isFr ? "Aucun clip dans la timeline" : "No clip on timeline"))
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                }

                Spacer()

                // Avatar model picker
                Picker("", selection: Binding(
                    get: { profile.avatarModel },
                    set: { newModel in
                        profile.avatarModel = newModel
                        try? AvatarProfileDiskStore.save(profile, configDir: services.configDir)
                    }
                )) {
                    ForEach(AvatarProfileRecord.photoAvatarModels) { opt in
                        Text(opt.label).tag(opt.id)
                    }
                }
                .labelsHidden()
                .pickerStyle(.menu)
                .frame(width: 170)
                .osInteractiveCursor()
                .disabled(isGenerating || isGeneratingIdle)

                // Resolution segmented pills (480p / 720p / 1080p)
                HStack(spacing: 4) {
                    ForEach(AvatarProfileRecord.videoResolutions, id: \.self) { res in
                        let active = profile.avatarResolution == res
                        Button {
                            profile.avatarResolution = res
                            try? AvatarProfileDiskStore.save(profile, configDir: services.configDir)
                        } label: {
                            Text(res)
                                .font(.system(size: 11.5, weight: active ? .semibold : .medium, design: .monospaced))
                                .foregroundStyle(active ? p.fgEmphasis : p.muted)
                                .padding(.horizontal, 8)
                                .frame(height: 26)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 6))
                                .overlay(RoundedRectangle(cornerRadius: 6).stroke(active ? p.brand : p.border, lineWidth: 1))
                                .contentShape(RoundedRectangle(cornerRadius: 6))
                        }
                        .buttonStyle(.osPlain)
                        .disabled(isGenerating || isGeneratingIdle)
                    }
                }

                Button {
                    closeEditorModal(onClose, fallback: dismiss)
                } label: {
                    LucideIconView("close", size: 15, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                        .frame(width: 28, height: 28)
                        .background(p.surface2.opacity(0.6), in: RoundedRectangle(cornerRadius: 7))
                }
                .buttonStyle(.osPlain)
                .help(osNative: i18n.string("settings.cancel"))
            }

            if orderedClips.count > 1 {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(Array(orderedClips.enumerated()), id: \.element.id) { idx, clip in
                            let selected = clip.id == activeClip?.id
                            let label = controller.document.assets.first(where: { $0.id == clip.assetId })?.label ?? "Clip \(idx + 1)"
                            Button {
                                persistCuesToDocument()
                                selectClip(clip.id)
                            } label: {
                                Text("\(idx + 1). \(label)")
                                    .font(.system(size: 11.5, weight: selected ? .semibold : .medium))
                                    .foregroundStyle(selected ? p.fgEmphasis : p.fg2)
                                    .lineLimit(1)
                                    .padding(.horizontal, 10)
                                    .frame(height: 26)
                                    .background(selected ? p.accentSoft : p.surface2, in: Capsule())
                                    .overlay(Capsule().stroke(selected ? p.brand : p.border, lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }
            }
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 14)
    }

    // MARK: - Left Column: Preview + Transport + Idle Loop Card

    private func leftPreviewColumn(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            ZStack(alignment: .bottomTrailing) {
                if let previewPlayer {
                    NativeVideoPlayerLayerView(player: previewPlayer)
                        .background(Color.black)
                } else {
                    ZStack {
                        Color.black
                        VStack(spacing: 8) {
                            LucideIconView("film", size: 28, strokeWidth: 1.8, fallback: "film")
                                .foregroundStyle(p.muted)
                            Text(isFr ? "Aperçu du clip indisponible" : "Clip preview unavailable")
                                .font(.caption)
                                .foregroundStyle(p.muted)
                        }
                    }
                }

                // Avatar portrait pip preview badge
                HStack(spacing: 8) {
                    if let portraitPath = profile.portraitPath,
                       let img = NSImage(contentsOfFile: portraitPath) {
                        Image(nsImage: img)
                            .resizable()
                            .scaledToFill()
                            .frame(width: 44, height: 44)
                            .clipShape(RoundedRectangle(cornerRadius: 8))
                            .overlay(
                                RoundedRectangle(cornerRadius: 8)
                                    .stroke(activeCueIndexAtPlayhead != nil ? p.brand : Color.white.opacity(0.45), lineWidth: 2)
                            )
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        if let cueIdx = activeCueIndexAtPlayhead {
                            Text(isFr ? "Parole · Bloc #\(cueIdx + 1)" : "Speaking · Cue #\(cueIdx + 1)")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(p.brand)
                        } else {
                            Text(isFr ? "Boucle Idle (silence)" : "Idle Loop (silent)")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(.white)
                        }
                        Text(profile.hasPortrait
                            ? (profile.hasVoiceSample
                                ? (isFr ? "Portrait & voix prêts" : "Portrait & voice ready")
                                : (isFr ? "Portrait prêt (voix prédéfinie)" : "Portrait ready (preset voice)"))
                            : (isFr ? "Aucun portrait enregistré" : "No portrait configured"))
                            .font(.system(size: 10))
                            .foregroundStyle(.white.opacity(0.75))
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(Color.black.opacity(0.72), in: RoundedRectangle(cornerRadius: 10))
                .padding(10)
            }
            .frame(maxWidth: .infinity)
            .frame(height: 274)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))

            // Transport bar
            HStack(spacing: 10) {
                Button {
                    togglePlayback()
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView(isPlaying ? "pause" : "play", size: 13, strokeWidth: 2.1, fallback: isPlaying ? "pause.fill" : "play.fill")
                        Text(isPlaying ? (isFr ? "Pause" : "Pause") : (isFr ? "Lire" : "Play"))
                    }
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(isPlaying ? p.accentOn : p.fgEmphasis)
                    .padding(.horizontal, 12)
                    .frame(height: 30)
                    .background(isPlaying ? p.brand : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(isPlaying ? Color.clear : p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)

                Text("\(formatTime(playheadSec)) / \(formatTime(clipDurationSec))")
                    .font(.system(size: 12, weight: .medium, design: .monospaced))
                    .foregroundStyle(p.fg2)

                Spacer()

                Text(activeCueIndexAtPlayhead.map {
                    isFr ? "Bloc #\($0 + 1)" : "Cue #\($0 + 1)"
                } ?? (isFr ? "Silence (Idle)" : "Idle gap"))
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(activeCueIndexAtPlayhead != nil ? p.brand : p.muted)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 4)
                    .background(activeCueIndexAtPlayhead != nil ? p.accentSoft : p.surface2, in: Capsule())
            }

            // Idle Loop Status & On-Demand Generator Card
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Circle()
                            .fill(profile.hasIdleLoop ? p.brand : p.warn)
                            .frame(width: 7, height: 7)
                        Text(profile.hasIdleLoop
                            ? (isFr ? "Boucle Idle prête ✓" : "Idle Loop ready ✓")
                            : (isFr ? "Boucle Idle non générée" : "Idle Loop not generated yet"))
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                    }
                    Text(profile.hasIdleLoop
                        ? (isFr ? "Comble automatiquement les silences entre les blocs (0 $)." : "Automatically fills silent gaps between speech cues ($0 reuse).")
                        : (isFr ? "Générée une seule fois pour animer les pauses sans coût supplémentaire." : "Generated once from your portrait, then reused across every project."))
                        .font(.system(size: 11))
                        .foregroundStyle(p.muted)
                        .lineLimit(2)
                }

                Spacer()

                Button {
                    startGenerateIdleLoop()
                } label: {
                    HStack(spacing: 5) {
                        if isGeneratingIdle {
                            ProgressView().controlSize(.mini)
                        } else {
                            LucideIconView("refresh-cw", size: 12, strokeWidth: 2.0, fallback: "arrow.clockwise")
                        }
                        Text(profile.hasIdleLoop
                            ? (isFr ? "Régénérer Idle" : "Regenerate Idle")
                            : (isFr ? "Générer Idle" : "Generate Idle Loop"))
                    }
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                    .padding(.horizontal, 10)
                    .frame(height: 30)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                .disabled(isGenerating || isGeneratingIdle || !profile.hasPortrait)
            }
            .padding(12)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
        }
    }

    // MARK: - Right Column: Selected Speech Cue Editor & Cues List

    private func rightCueEditorColumn(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            if let idx = selectedCueIndex, cues.indices.contains(idx) {
                let cue = cues[idx]
                HStack {
                    Text(isFr ? "Bloc de parole #\(idx + 1)" : "Speech Cue #\(idx + 1)")
                        .font(.system(size: 13.5, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(String(format: "~%.1fs", cue.estimatedDurationSec))
                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(p.brand)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 2)
                        .background(p.accentSoft, in: Capsule())
                    Spacer()
                    Button {
                        deleteCue(id: cue.id)
                    } label: {
                        LucideIconView("trash-2", size: 13, strokeWidth: 2.0, fallback: "trash")
                            .foregroundStyle(p.danger)
                            .frame(width: 28, height: 28)
                            .background(p.danger.opacity(0.12), in: RoundedRectangle(cornerRadius: 7))
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: isFr ? "Supprimer ce bloc" : "Delete cue")
                }

                // Start time nudge & snap row
                HStack(spacing: 6) {
                    Text(isFr ? "Début" : "Start")
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(p.muted)
                    Button("-0.5s") { nudgeSelectedCue(by: -0.5) }
                        .buttonStyle(.osBordered)
                        .controlSize(.small)
                    Text(formatTime(cue.startSec))
                        .font(.system(size: 12, weight: .semibold, design: .monospaced))
                        .foregroundStyle(p.fgEmphasis)
                        .frame(minWidth: 48)
                    Button("+0.5s") { nudgeSelectedCue(by: 0.5) }
                        .buttonStyle(.osBordered)
                        .controlSize(.small)
                    Spacer()
                    Button(isFr ? "À la lecture" : "At playhead") {
                        setSelectedCueStart(playheadSec)
                    }
                    .buttonStyle(.osBordered)
                    .controlSize(.small)
                }

                // Multiline script text editor
                VStack(alignment: .leading, spacing: 4) {
                    Text(isFr ? "Script parlé" : "Spoken script")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(p.muted)
                    TextEditor(text: Binding(
                        get: { cues.indices.contains(idx) ? cues[idx].text : "" },
                        set: { newText in
                            guard cues.indices.contains(idx) else { return }
                            cues[idx].text = newText
                        }
                    ))
                    .font(.system(size: 13))
                    .scrollContentBackground(.hidden)
                    .padding(8)
                    .frame(height: 118)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(p.border, lineWidth: 1))
                    .osTextCursor()
                }
            } else {
                VStack(spacing: 8) {
                    Text(isFr
                        ? "Aucun bloc sélectionné — cliquez sur « + Ajouter parole » ou double-cliquez sur la timeline."
                        : "No speech cue selected — click “+ Add speech” or double-click on the timeline.")
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity)
                .frame(height: 186)
                .padding(12)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, style: StrokeStyle(lineWidth: 1, dash: [4, 4])))
            }

            // Optional Style / Direction Prompt
            VStack(alignment: .leading, spacing: 4) {
                Text(isFr ? "Style / attitude (optionnel)" : "Delivery / style prompt (optional)")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(p.muted)
                TextField(
                    isFr ? "ex. ton calme, gestes naturels face caméra" : "e.g. calm presenter tone, natural hand gestures",
                    text: $stylePrompt
                )
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 12))
                .osTextCursor()
            }

            // Compact Cues List
            VStack(alignment: .leading, spacing: 5) {
                HStack {
                    Text(isFr ? "Blocs de parole (\(cues.count))" : "Script cues (\(cues.count))")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.muted)
                    Spacer()
                    Button {
                        addCue(at: playheadSec)
                    } label: {
                        HStack(spacing: 4) {
                            LucideIconView("plus", size: 11, strokeWidth: 2.2, fallback: "plus")
                            Text(isFr ? "Ajouter" : "Add")
                        }
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(p.brand)
                    }
                    .buttonStyle(.osPlain)
                }

                ScrollView {
                    LazyVStack(spacing: 4) {
                        ForEach(Array(cues.enumerated()), id: \.element.id) { index, cue in
                            let selected = cue.id == selectedCueId
                            Button {
                                selectedCueId = cue.id
                                seekPreview(to: cue.startSec)
                            } label: {
                                HStack(spacing: 8) {
                                    Text("#\(index + 1)")
                                        .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
                                        .foregroundStyle(selected ? p.brand : p.muted)
                                    Text(formatTime(cue.startSec))
                                        .font(.system(size: 10.5, design: .monospaced))
                                        .foregroundStyle(p.muted)
                                    Text(cue.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                                        ? (isFr ? "(vide)" : "(empty)")
                                        : cue.text)
                                        .font(.system(size: 11.5))
                                        .foregroundStyle(p.fg)
                                        .lineLimit(1)
                                    Spacer()
                                }
                                .padding(.horizontal, 8)
                                .padding(.vertical, 5)
                                .background(selected ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(selected ? p.brand : p.border, lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }
                .frame(height: 84)
            }

            if let errorMessage {
                Text(errorMessage)
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.danger)
                    .fixedSize(horizontal: false, vertical: true)
            } else if maxCueEndSec > clipDurationSec + 0.1 {
                let overflow = maxCueEndSec - clipDurationSec
                Text(isFr
                    ? String(format: "Dépasse le clip de +%.1fs — la dernière image écran sera figée proprement.", overflow)
                    : String(format: "Extends +%.1fs past clip — final screen frame will hold smoothly.", overflow))
                    .font(.system(size: 11))
                    .foregroundStyle(p.warn)
            }
        }
        .padding(14)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
    }

    // MARK: - Bottom Interactive Clip Avatar Timeline

    private func timelineSection(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                VStack(alignment: .leading, spacing: 1) {
                    Text(isFr ? "Timeline avatar du clip" : "Clip Avatar Timeline")
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(isFr
                        ? "Glissez les pilules pour les placer · double-clic sur un espace Idle pour ajouter"
                        : "Drag pills to reposition · double-click an Idle gap to add speech")
                        .font(.system(size: 11))
                        .foregroundStyle(p.muted)
                }
                Spacer()
                Button {
                    addCue(at: playheadSec)
                } label: {
                    Text(isFr
                        ? "+ Ajouter parole à \(formatTime(playheadSec))"
                        : "+ Add speech at \(formatTime(playheadSec))")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                        .padding(.horizontal, 12)
                        .frame(height: 28)
                        .background(p.accentSoft, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.brand, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
            }

            GeometryReader { geo in
                let tw = max(1, geo.size.width)
                let scale = scaleDurationSec
                let playheadX = CGFloat(min(1, max(0, playheadSec / scale))) * tw

                ZStack(alignment: .topLeading) {
                    // Track groove (Idle Loop background)
                    RoundedRectangle(cornerRadius: 10)
                        .fill(p.surface1)
                        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))

                    // Ruler ticks
                    HStack {
                        Text("0:00.0")
                        Spacer()
                        Text(formatTime(scale * 0.25))
                        Spacer()
                        Text(formatTime(scale * 0.5))
                        Spacer()
                        Text(formatTime(scale * 0.75))
                        Spacer()
                        Text(formatTime(scale))
                    }
                    .font(.system(size: 10, design: .monospaced))
                    .foregroundStyle(p.muted)
                    .padding(.horizontal, 8)
                    .padding(.top, 5)

                    // Idle band baseline
                    RoundedRectangle(cornerRadius: 7)
                        .fill(p.surface2.opacity(0.65))
                        .overlay(
                            Text(isFr ? "Boucle Idle" : "Idle Loop")
                                .font(.system(size: 10, weight: .medium))
                                .foregroundStyle(p.muted.opacity(0.6))
                        )
                        .frame(height: 46)
                        .padding(.horizontal, 6)
                        .contentShape(Rectangle())
                        .osInteractiveCursor()
                        .onTapGesture(count: 2) {
                            addCue(at: playheadSec)
                        }
                        .gesture(
                            DragGesture(minimumDistance: 0)
                                .onChanged { val in
                                    let t = max(0, min(scale, Double(val.location.x / tw) * scale))
                                    seekPreview(to: (t * 10).rounded() / 10)
                                }
                        )
                        .offset(y: 26)

                    // Draggable speech cue pills
                    ForEach(Array(cues.enumerated()), id: \.element.id) { idx, cue in
                        let x0 = CGFloat(cue.startSec / scale) * tw
                        let rawW = CGFloat(cue.estimatedDurationSec / scale) * tw
                        let pw = min(max(56, rawW), max(56, tw - x0))
                        let px = min(max(0, x0), max(0, tw - pw))
                        let isSelected = cue.id == selectedCueId

                        HStack(spacing: 5) {
                            Text("#\(idx + 1)")
                                .font(.system(size: 10.5, weight: .bold, design: .monospaced))
                            Text(cue.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                                ? (isFr ? "Parole" : "Speech")
                                : cue.text)
                                .font(.system(size: 11, weight: .medium))
                                .lineLimit(1)
                        }
                        .foregroundStyle(isSelected ? p.accentOn : p.fgEmphasis)
                        .padding(.horizontal, 8)
                        .frame(width: pw, height: 38, alignment: .leading)
                        .background(
                            isSelected ? p.brand : p.brand.opacity(0.32),
                            in: RoundedRectangle(cornerRadius: 8)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 8)
                                .stroke(isSelected ? Color.white.opacity(0.85) : p.brand, lineWidth: isSelected ? 1.5 : 1)
                        )
                        .contentShape(RoundedRectangle(cornerRadius: 8))
                        .osCursor(draggingCueStartOrigin[cue.id] != nil ? .grabActive : .interactive)
                        .gesture(
                            DragGesture(minimumDistance: 0, coordinateSpace: .global)
                                .onChanged { val in
                                    if abs(val.translation.width) >= 3 || draggingCueStartOrigin[cue.id] != nil {
                                        if draggingCueStartOrigin[cue.id] == nil {
                                            draggingCueStartOrigin[cue.id] = cue.startSec
                                            selectedCueId = cue.id
                                        }
                                        let origin = draggingCueStartOrigin[cue.id] ?? cue.startSec
                                        let deltaSec = Double(val.translation.width / tw) * scale
                                        let updated = max(0, ((origin + deltaSec) * 10).rounded() / 10)
                                        if let curIdx = cues.firstIndex(where: { $0.id == cue.id }) {
                                            cues[curIdx].startSec = updated
                                        }
                                    }
                                }
                                .onEnded { _ in
                                    let didDrag = draggingCueStartOrigin.removeValue(forKey: cue.id) != nil
                                    if didDrag {
                                        cues.sort { $0.startSec < $1.startSec }
                                    } else {
                                        selectedCueId = cue.id
                                        seekPreview(to: cue.startSec)
                                    }
                                }
                        )
                        .offset(x: px, y: 30)
                    }

                    // Playhead needle
                    Rectangle()
                        .fill(p.playhead)
                        .frame(width: 2, height: 80)
                        .offset(x: playheadX)
                        .allowsHitTesting(false)
                }
            }
            .frame(height: 82)
        }
    }

    // MARK: - Footer

    private func footerSection(palette p: ResolvedThemePalette) -> some View {
        let effectiveSpan = max(clipDurationSec, maxCueEndSec)
        let idleSec = max(0, effectiveSpan - totalSpeechSec)
        let modelLabel = AvatarProfileRecord.avatarModelLabel(profile.avatarModel)

        return HStack(spacing: 10) {
            if isGenerating || isGeneratingIdle {
                ProgressView().controlSize(.small)
                Text(progressBox.message.isEmpty ? (isFr ? "Génération sur fal.ai…" : "Generating on fal.ai…") : progressBox.message)
                    .font(.system(size: 12))
                    .foregroundStyle(p.fg2)
                    .lineLimit(1)
            } else {
                Text(isFr
                    ? String(format: "%d bloc(s) · ~%.1fs parole · ~%.1fs Idle · %@ %@", nonEmptyCueCount, totalSpeechSec, idleSec, modelLabel, profile.avatarResolution)
                    : String(format: "%d cue(s) · ~%.1fs speech · ~%.1fs Idle · %@ %@", nonEmptyCueCount, totalSpeechSec, idleSec, modelLabel, profile.avatarResolution))
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
                    .lineLimit(1)
            }

            Spacer()

            if isGenerating || isGeneratingIdle {
                Button {
                    activeTask?.cancel()
                    activeTask = nil
                    isGenerating = false
                    isGeneratingIdle = false
                    progressBox.message = ""
                } label: {
                    Text(isFr ? "Annuler la génération" : "Cancel Generation")
                        .foregroundStyle(p.danger)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.osBordered)
            } else {
                Button(isFr ? "Enregistrer les blocs" : "Save Cues") {
                    persistCuesToDocument()
                    closeEditorModal(onClose, fallback: dismiss)
                }
                .buttonStyle(.osBordered)

                Button {
                    closeEditorModal(onClose, fallback: dismiss)
                } label: {
                    Text(i18n.string("settings.cancel"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .padding(.horizontal, 12)
                        .frame(height: 34)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)

                Button {
                    startGenerateAvatarCam()
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("sparkles", size: 13, strokeWidth: 2.0, fallback: "sparkles")
                        Text(isFr ? "Générer caméra avatar" : "Generate Avatar Cam")
                    }
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(nonEmptyCueCount > 0 ? p.accentOn : p.muted)
                    .padding(.horizontal, 16)
                    .frame(height: 34)
                    .background(nonEmptyCueCount > 0 ? p.brand : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)
                .disabled(nonEmptyCueCount == 0)
            }
        }
    }

    // MARK: - Actions & Pipeline Execution

    private func loadInitialState() {
        profile = AvatarProfileDiskStore.load(configDir: services.configDir)
        stylePrompt = profile.stylePrompt
        let targetId = initialClipId ?? orderedClips.first?.id ?? ""
        selectClip(targetId)
    }

    private func selectClip(_ clipId: String) {
        stopPlayback()
        selectedClipId = clipId
        playheadSec = 0
        errorMessage = nil

        if let asset = activeAsset {
            cues = AvatarStudioCueDraft.decodeFromCameraTrack(asset.cameraTrack)
            if cues.isEmpty {
                cues = [AvatarStudioCueDraft(startSec: 0, text: "")]
            }
            selectedCueId = cues.first?.id

            if !asset.originalPath.isEmpty, FileManager.default.fileExists(atPath: asset.originalPath) {
                let player = AVPlayer(url: URL(fileURLWithPath: asset.originalPath))
                player.isMuted = true
                previewPlayer = player
                seekPreview(to: 0)
            } else {
                previewPlayer = nil
            }
        } else {
            cues = [AvatarStudioCueDraft(startSec: 0, text: "")]
            selectedCueId = cues.first?.id
            previewPlayer = nil
        }
    }

    private func addCue(at timeSec: Double) {
        let clamped = max(0, (timeSec * 10).rounded() / 10)
        let cue = AvatarStudioCueDraft(startSec: clamped, text: "")
        cues.append(cue)
        cues.sort { $0.startSec < $1.startSec }
        selectedCueId = cue.id
    }

    private func deleteCue(id: String) {
        cues.removeAll { $0.id == id }
        if selectedCueId == id {
            selectedCueId = cues.first?.id
        }
    }

    private func nudgeSelectedCue(by delta: Double) {
        guard let idx = selectedCueIndex, cues.indices.contains(idx) else { return }
        let next = max(0, ((cues[idx].startSec + delta) * 10).rounded() / 10)
        cues[idx].startSec = next
        cues.sort { $0.startSec < $1.startSec }
    }

    private func setSelectedCueStart(_ targetSec: Double) {
        guard let idx = selectedCueIndex, cues.indices.contains(idx) else { return }
        cues[idx].startSec = max(0, (targetSec * 10).rounded() / 10)
        cues.sort { $0.startSec < $1.startSec }
    }

    private func togglePlayback() {
        if isPlaying {
            stopPlayback()
            return
        }
        if playheadSec >= clipDurationSec - 0.05 {
            seekPreview(to: 0)
        }
        isPlaying = true
        previewPlayer?.play()
        playbackTask?.cancel()
        playbackTask = Task { @MainActor in
            while !Task.isCancelled && isPlaying {
                try? await Task.sleep(nanoseconds: 33_333_333)
                guard !Task.isCancelled, isPlaying else { break }
                let next = playheadSec + (1.0 / 30.0)
                if next >= clipDurationSec {
                    playheadSec = clipDurationSec
                    stopPlayback()
                    break
                } else {
                    playheadSec = next
                }
            }
        }
    }

    private func stopPlayback() {
        isPlaying = false
        playbackTask?.cancel()
        playbackTask = nil
        previewPlayer?.pause()
    }

    private func seekPreview(to seconds: Double) {
        let clamped = max(0, min(seconds, scaleDurationSec))
        playheadSec = clamped
        guard let clip = activeClip, let previewPlayer else { return }
        let srcTime = clip.sourceStartSec + min(clamped, clipDurationSec)
        let cm = CMTime(seconds: max(0, srcTime), preferredTimescale: 600)
        previewPlayer.seek(to: cm, toleranceBefore: CMTime(seconds: 0.05, preferredTimescale: 600), toleranceAfter: CMTime(seconds: 0.05, preferredTimescale: 600))
    }

    private func persistCuesToDocument() {
        guard let clip = activeClip else { return }
        let encoded = AvatarStudioCueDraft.encodeToAnyCodable(cues)
        profile.stylePrompt = stylePrompt
        try? AvatarProfileDiskStore.save(profile, configDir: services.configDir)
        controller.mutate { doc in
            guard let assetIdx = doc.assets.firstIndex(where: { $0.id == clip.assetId }) else { return }
            if var cam = doc.assets[assetIdx].cameraTrack {
                cam.avatarCues = encoded
                doc.assets[assetIdx].cameraTrack = cam
            } else {
                var freshCam = AxcutCameraTrackModel(
                    sourcePath: "",
                    startMs: 0,
                    offsetMs: 0,
                    visible: false
                )
                freshCam.avatarCues = encoded
                doc.assets[assetIdx].cameraTrack = freshCam
            }
        }
    }

    private func startGenerateIdleLoop() {
        guard !isGenerating && !isGeneratingIdle else { return }
        let apiKey = ((try? secretStore.getSecret(account: OpenScreenSecretAccounts.llmProvider("fal"))) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !apiKey.isEmpty else {
            errorMessage = FalAvatarPipelineClient.PipelineError.missingApiKey.localizedDescription
            return
        }
        errorMessage = nil
        isGeneratingIdle = true
        progressBox.message = isFr ? "Préparation de la boucle Idle…" : "Preparing Idle Loop…"
        let configDir = services.configDir
        let model = profile.avatarModel
        let res = profile.avatarResolution
        let box = progressBox

        activeTask = Task { @MainActor in
            defer {
                isGeneratingIdle = false
                activeTask = nil
            }
            do {
                _ = try await FalAvatarPipelineClient.generateIdleLoop(
                    configDir: configDir,
                    apiKey: apiKey,
                    avatarModel: model,
                    resolution: res,
                    onProgress: { msg in
                        Task { @MainActor [weak box] in
                            box?.message = msg
                        }
                    }
                )
                profile = AvatarProfileDiskStore.load(configDir: configDir)
                progressBox.message = isFr ? "Boucle Idle prête ✓" : "Idle Loop ready ✓"
            } catch is CancellationError {
                progressBox.message = ""
            } catch {
                errorMessage = error.localizedDescription
                progressBox.message = ""
            }
        }
    }

    private func startGenerateAvatarCam() {
        guard !isGenerating && !isGeneratingIdle else { return }
        let apiKey = ((try? secretStore.getSecret(account: OpenScreenSecretAccounts.llmProvider("fal"))) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !apiKey.isEmpty else {
            errorMessage = FalAvatarPipelineClient.PipelineError.missingApiKey.localizedDescription
            return
        }
        guard profile.hasPortrait else {
            errorMessage = FalAvatarPipelineClient.PipelineError.missingPortrait.localizedDescription
            return
        }

        persistCuesToDocument()
        errorMessage = nil
        isGenerating = true
        progressBox.message = isFr ? "Lancement du pipeline fal.ai…" : "Starting fal.ai avatar pipeline…"

        let configDir = services.configDir
        let draftCues = cues
        let targetDur = clipDurationSec
        let falFields = AvatarProfileDiskStore.readTtsConfigFalFields(configDir: configDir)
        let voiceModel = falFields.voiceModel
            ?? UserDefaults.standard.string(forKey: "openscreen-fal-voice-model")
            ?? "minimax-2.8-hd"
        let avatarModel = profile.avatarModel
        let resolution = profile.avatarResolution
        let lang = i18n.currentLocale
        let prompt = stylePrompt
        let targetAssetId = activeClip?.assetId
        let box = progressBox

        activeTask = Task { @MainActor in
            defer {
                isGenerating = false
                activeTask = nil
            }
            do {
                let result = try await FalAvatarPipelineClient.generateAvatarTimeline(
                    configDir: configDir,
                    apiKey: apiKey,
                    cues: draftCues,
                    targetDurationSec: targetDur,
                    voiceModel: voiceModel,
                    avatarModel: avatarModel,
                    resolution: resolution,
                    language: lang,
                    stylePrompt: prompt,
                    onProgress: { msg in
                        Task { @MainActor [weak box] in
                            box?.message = msg
                        }
                    }
                )
                profile = AvatarProfileDiskStore.load(configDir: configDir)
                if let assetId = targetAssetId {
                    let endMap = Dictionary(uniqueKeysWithValues: result.resolvedCues.map { ($0.id, $0.endSec) })
                    let encodedCues = AvatarStudioCueDraft.encodeToAnyCodable(draftCues, resolvedEndById: endMap)
                    controller.mutate { doc in
                        guard let idx = doc.assets.firstIndex(where: { $0.id == assetId }) else { return }
                        var cam = doc.assets[idx].cameraTrack ?? AxcutCameraTrackModel(
                            sourcePath: result.videoURL.path,
                            startMs: 0,
                            offsetMs: 0,
                            visible: true
                        )
                        if cam.recordedSourcePath == nil, cam.activeSource != "avatar", !cam.sourcePath.isEmpty {
                            cam.recordedSourcePath = cam.sourcePath
                        }
                        cam.sourcePath = result.videoURL.path
                        cam.avatarSourcePath = result.videoURL.path
                        cam.avatarAudioPath = result.audioURL.path
                        cam.activeSource = "avatar"
                        cam.visible = true
                        cam.avatarCues = encodedCues
                        doc.assets[idx].cameraTrack = cam
                    }
                }
                closeEditorModal(onClose, fallback: dismiss)
            } catch is CancellationError {
                progressBox.message = ""
            } catch {
                errorMessage = error.localizedDescription
                progressBox.message = ""
            }
        }
    }

    private func formatTime(_ sec: Double) -> String {
        let clamped = max(0, sec)
        let mins = Int(clamped) / 60
        let rem = clamped - Double(mins * 60)
        return String(format: "%d:%04.1f", mins, rem)
    }
}

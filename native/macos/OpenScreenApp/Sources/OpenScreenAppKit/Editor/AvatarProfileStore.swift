import AppKit
import AVFoundation
import CoreMedia
import Foundation
import OpenScreenCoreBridge
import QuartzCore
import SwiftUI
import UniformTypeIdentifiers

// MARK: - Shared AVPlayerLayer Host (used by EditClipModalView)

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
                userInfo: [NSLocalizedDescriptionKey: String(format: "Voice sample is too short (%.1fs) â€” provide at least 3â€“15 seconds of clear speech.", durationSec)]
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


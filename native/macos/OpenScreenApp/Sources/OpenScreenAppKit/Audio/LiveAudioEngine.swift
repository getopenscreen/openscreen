import AVFAudio
import CoreAudio
import Foundation
import OpenScreenCoreBridge

public struct CoreAudioOutputDevice: Identifiable, Equatable, Sendable {
    public let id: AudioDeviceID
    public let name: String
}

public struct AudioTrackRuntimeState: Equatable, Sendable {
    public let trackId: String
    public let assetId: String
    public let effectiveGain: Float
    public let muted: Bool
    public let sourceTimeSec: Double
    public let playbackRate: Double
}

/// Live multi-track audio engine using `AVAudioEngine` + `CoreAudio` synchronized
/// strictly to `openscreen-core`'s `os_audio_resolve_mix_json` (`AudioMixerPlanDTO`).
@MainActor
public final class LiveAudioEngine: ObservableObject {
    public static let shared = LiveAudioEngine()

    @Published public private(set) var isEngineRunning: Bool = false
    @Published public private(set) var currentPlan: AudioMixerPlanDTO?
    @Published public private(set) var trackStates: [String: AudioTrackRuntimeState] = [:]
    @Published public private(set) var outputDevices: [CoreAudioOutputDevice] = []
    @Published public private(set) var primaryGainApplied: Float = 1.0
    @Published public private(set) var primaryMutedApplied: Bool = false

    private let engine = AVAudioEngine()
    private let primaryPlayer = AVAudioPlayerNode()
    private let primaryTimePitch = AVAudioUnitTimePitch()
    private var auxiliaryNodes: [String: (player: AVAudioPlayerNode, pitch: AVAudioUnitTimePitch)] = [:]
    private var loadedAssetURLs: [String: URL] = [:]

    public init() {
        engine.attach(primaryPlayer)
        engine.attach(primaryTimePitch)
        engine.connect(primaryPlayer, to: primaryTimePitch, format: nil)
        engine.connect(primaryTimePitch, to: engine.mainMixerNode, format: nil)
        refreshOutputDevices()
    }

    public func refreshOutputDevices() {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var dataSize: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &dataSize) == noErr,
              dataSize > 0 else {
            outputDevices = []
            return
        }
        let count = Int(dataSize) / MemoryLayout<AudioDeviceID>.size
        var ids = [AudioDeviceID](repeating: 0, count: count)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &dataSize, &ids) == noErr else {
            return
        }
        outputDevices = ids.compactMap { deviceId in
            var nameAddress = AudioObjectPropertyAddress(
                mSelector: kAudioDevicePropertyDeviceNameCFString,
                mScope: kAudioObjectPropertyScopeGlobal,
                mElement: kAudioObjectPropertyElementMain
            )
            var cfName: Unmanaged<CFString>?
            var nameSize = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
            let status = AudioObjectGetPropertyData(deviceId, &nameAddress, 0, nil, &nameSize, &cfName)
            guard status == noErr, let name = cfName?.takeRetainedValue() as String? else {
                return nil
            }
            return CoreAudioOutputDevice(id: deviceId, name: name)
        }
    }

    public func startEngineIfNeeded() {
        guard !engine.isRunning else {
            isEngineRunning = true
            return
        }
        do {
            try engine.start()
            isEngineRunning = true
        } catch {
            isEngineRunning = false
        }
    }

    public func stopEngine() {
        primaryPlayer.stop()
        for pair in auxiliaryNodes.values {
            pair.player.stop()
        }
        if engine.isRunning {
            engine.stop()
        }
        isEngineRunning = false
    }

    public func registerTrackAsset(trackId: String, fileURL: URL) {
        loadedAssetURLs[trackId] = fileURL
        if auxiliaryNodes[trackId] == nil {
            let player = AVAudioPlayerNode()
            let pitch = AVAudioUnitTimePitch()
            engine.attach(player)
            engine.attach(pitch)
            engine.connect(player, to: pitch, format: nil)
            engine.connect(pitch, to: engine.mainMixerNode, format: nil)
            auxiliaryNodes[trackId] = (player, pitch)
        }
    }

    /// Applies the exact gains, mute gates, fade envelopes, and playback rates returned
    /// by `os_audio_resolve_mix_json` (`AudioMixerPlanDTO`).
    public func applyMixerPlan(_ plan: AudioMixerPlanDTO) {
        currentPlan = plan
        primaryMutedApplied = plan.primaryMuted
        primaryGainApplied = plan.primaryMuted ? 0.0 : plan.primaryGain
        primaryPlayer.volume = primaryGainApplied
        primaryTimePitch.rate = Float(max(0.25, min(4.0, plan.playbackRate)))

        var nextStates: [String: AudioTrackRuntimeState] = [:]
        for track in plan.tracks {
            let effGain: Float = track.muted ? 0.0 : track.gain
            if let pair = auxiliaryNodes[track.trackId] {
                pair.player.volume = effGain
                pair.pitch.rate = Float(max(0.25, min(4.0, track.playbackRate)))
            }
            nextStates[track.trackId] = AudioTrackRuntimeState(
                trackId: track.trackId,
                assetId: track.assetId,
                effectiveGain: effGain,
                muted: track.muted,
                sourceTimeSec: track.sourceTimeSec,
                playbackRate: track.playbackRate
            )
        }
        trackStates = nextStates
    }
}

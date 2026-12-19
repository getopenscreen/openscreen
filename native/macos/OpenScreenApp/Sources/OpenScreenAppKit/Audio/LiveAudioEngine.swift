import AVFAudio
import CoreAudio
import Foundation
import OpenScreenCoreBridge
import QuartzCore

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

private final class MasterClockPublisherState: @unchecked Sendable {
    private let lock = NSLock()
    private var clock: OpenScreenPlaybackClock = OpenScreenPlaybackClock()
    private var playing: Bool = false
    private var anchorTimelineSec: Double = 0.0
    private var anchorHostSec: Double = 0.0
    private var rate: Double = 1.0
    private var durationSec: Double = 0.0
    private var loopEnabled: Bool = false

    func attach(_ newClock: OpenScreenPlaybackClock) {
        lock.lock()
        clock = newClock
        lock.unlock()
        newClock.isAudioActive = true
    }

    func start(atTimelineSec startSec: Double, durationSec dur: Double, rate r: Double, loopEnabled loop: Bool, clock newClock: OpenScreenPlaybackClock) {
        let now = CACurrentMediaTime()
        let clampedStart = max(0, dur > 0 ? min(startSec, dur) : startSec)
        let safeRate = max(0.1, min(16.0, r))
        lock.lock()
        clock = newClock
        playing = true
        anchorTimelineSec = clampedStart
        anchorHostSec = now
        rate = safeRate
        durationSec = max(0, dur)
        loopEnabled = loop
        lock.unlock()

        newClock.isAudioActive = true
        // Reset AtomicPlaybackClock's monotonic floor (`last_reported_bits`) in-place
        // without reallocating `os_clock_create()`.
        newClock.publishAudioState(heardSec: clampedStart, writtenSec: clampedStart, effectiveRate: safeRate, playing: false)
        newClock.publishAudioState(heardSec: clampedStart, writtenSec: clampedStart + 0.04, effectiveRate: safeRate, playing: true)
    }

    func update(rate r: Double, durationSec dur: Double, loopEnabled loop: Bool) {
        let now = CACurrentMediaTime()
        let safeRate = max(0.1, min(16.0, r))
        lock.lock()
        if playing {
            let current = anchorTimelineSec + (now - anchorHostSec) * rate
            anchorTimelineSec = max(0, current)
            anchorHostSec = now
        }
        rate = safeRate
        durationSec = max(0, dur)
        loopEnabled = loop
        lock.unlock()
    }

    func seek(to sec: Double, clock newClock: OpenScreenPlaybackClock) -> (wasPlaying: Bool, rate: Double) {
        let now = CACurrentMediaTime()
        let clamped = max(0, sec)
        lock.lock()
        clock = newClock
        let wasPlaying = playing
        let currentRate = rate
        anchorTimelineSec = clamped
        anchorHostSec = now
        lock.unlock()

        newClock.isAudioActive = true
        // Reset AtomicPlaybackClock's monotonic floor in-place so backward scrubs
        // reuse the existing Rust clock handle (zero `os_clock_create` heap churn).
        newClock.publishAudioState(
            heardSec: clamped,
            writtenSec: clamped,
            effectiveRate: currentRate,
            playing: false
        )
        if wasPlaying {
            newClock.publishAudioState(
                heardSec: clamped,
                writtenSec: clamped + 0.04,
                effectiveRate: currentRate,
                playing: true
            )
        }
        return (wasPlaying, currentRate)
    }

    func pause(at sec: Double, clock newClock: OpenScreenPlaybackClock) {
        let clamped = max(0, sec)
        lock.lock()
        clock = newClock
        playing = false
        anchorTimelineSec = clamped
        anchorHostSec = CACurrentMediaTime()
        let currentRate = rate
        lock.unlock()

        newClock.publishAudioState(heardSec: clamped, writtenSec: clamped, effectiveRate: currentRate, playing: false)
    }

    func isCurrentlyPlaying() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return playing
    }

    func readHeardState() -> (heardSec: Double, playing: Bool) {
        lock.lock()
        let clk = clock
        lock.unlock()
        return (try? clk.readHeardState()) ?? (0.0, false)
    }

    func publishTick() {
        let now = CACurrentMediaTime()
        lock.lock()
        guard playing else {
            lock.unlock()
            return
        }
        let clk = clock
        let elapsed = max(0.0, now - anchorHostSec)
        var heard = anchorTimelineSec + elapsed * rate
        let dur = durationSec
        let currentRate = rate
        let loop = loopEnabled
        var stillPlaying = true

        if dur > 0, heard >= dur {
            if loop {
                heard = heard.truncatingRemainder(dividingBy: dur)
                anchorTimelineSec = heard
                anchorHostSec = now
            } else {
                heard = dur
                anchorTimelineSec = dur
                anchorHostSec = now
                playing = false
                stillPlaying = false
            }
        }
        lock.unlock()

        clk.publishAudioState(
            heardSec: heard,
            writtenSec: stillPlaying ? (heard + 0.04) : heard,
            effectiveRate: currentRate,
            playing: stillPlaying
        )
    }
}

/// Live multi-track audio engine using `AVAudioEngine` + `CoreAudio` synchronized strictly to
/// `openscreen-core`'s `os_audio_resolve_mix_json` (`AudioMixerPlanDTO`) and lock-free
/// `AtomicPlaybackClock` (`os_clock_*`) as the **sole** author of 1.00x playback advancement.
@MainActor
public final class LiveAudioEngine: ObservableObject {
    public static let shared = LiveAudioEngine()

    @Published public private(set) var isEngineRunning: Bool = false
    public private(set) var currentPlan: AudioMixerPlanDTO?
    @Published public private(set) var trackStates: [String: AudioTrackRuntimeState] = [:]
    @Published public private(set) var outputDevices: [CoreAudioOutputDevice] = []
    @Published public private(set) var primaryGainApplied: Float = 1.0
    @Published public private(set) var primaryMutedApplied: Bool = false
    @Published public private(set) var activePrimaryAssetId: String?
    @Published public private(set) var activeAuxiliaryTrackIds: Set<String> = []

    private struct ScheduledPlaybackState {
        var assetURL: URL
        var startSourceSec: Double
        var startHostSec: Double
        var rate: Double
        var fileDurationSec: Double
        var active: Bool

        func estimatedSourceSec(at hostSec: Double) -> Double {
            startSourceSec + max(0.0, hostSec - startHostSec) * rate
        }

        func reachedFileEnd(at hostSec: Double) -> Bool {
            fileDurationSec > 0.05 && estimatedSourceSec(at: hostSec) >= fileDurationSec - 0.02
        }
    }

    private let engine = AVAudioEngine()
    private let primaryPlayer = AVAudioPlayerNode()
    private let primaryTimePitch = AVAudioUnitTimePitch()
    private var auxiliaryNodes: [String: (player: AVAudioPlayerNode, pitch: AVAudioUnitTimePitch)] = [:]
    private var loadedAssetURLs: [String: URL] = [:]
    private var documentAssetURLs: [String: URL] = [:]
    private var audioFileCache: [URL: AVAudioFile] = [:]
    private var primarySchedule: ScheduledPlaybackState?
    private var auxiliarySchedules: [String: ScheduledPlaybackState] = [:]

    private nonisolated let masterState = MasterClockPublisherState()
    private var clockTimer: DispatchSourceTimer?
    private let clockQueue = DispatchQueue(label: "com.getopenscreen.audio.masterclock", qos: .userInteractive)
    private var primaryAudioFile: AVAudioFile?
    private var primaryAudioURL: URL?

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
            if !isEngineRunning { isEngineRunning = true }
            return
        }
        do {
            try engine.start()
            if !isEngineRunning { isEngineRunning = true }
        } catch {
            if isEngineRunning { isEngineRunning = false }
        }
    }

    public func stopEngine() {
        stopClockPublisher()
        stopAllPlayers()
        if engine.isRunning {
            engine.stop()
        }
        if isEngineRunning { isEngineRunning = false }
    }

    private func stopAllPlayers() {
        primaryPlayer.stop()
        primarySchedule = nil
        for (trackId, pair) in auxiliaryNodes {
            pair.player.stop()
            auxiliarySchedules.removeValue(forKey: trackId)
        }
        if !activeAuxiliaryTrackIds.isEmpty {
            activeAuxiliaryTrackIds = []
        }
    }

    public func registerDocumentAssets(_ assetMap: [String: URL]) {
        documentAssetURLs = assetMap
    }

    private func audioFile(for url: URL) -> AVAudioFile? {
        if let cached = audioFileCache[url] {
            return cached
        }
        guard FileManager.default.fileExists(atPath: url.path),
              let file = try? AVAudioFile(forReading: url) else {
            return nil
        }
        audioFileCache[url] = file
        return file
    }

    public func loadPrimaryAudioIfNeeded(url: URL?) {
        guard url != primaryAudioURL else { return }
        primaryAudioURL = url
        primaryAudioFile = nil
        primaryPlayer.stop()
        primarySchedule = nil
        guard let url else { return }
        primaryAudioFile = audioFile(for: url)
    }

    // MARK: - Single Master Clock (`os_clock_*`) Coordination

    public func attachMasterClock(_ newClock: OpenScreenPlaybackClock) {
        masterState.attach(newClock)
    }

    public func startMasterPlayback(
        atTimelineSec startSec: Double,
        durationSec: Double,
        rate: Double = 1.0,
        loopEnabled: Bool = false,
        clock: OpenScreenPlaybackClock,
        initialPlan: AudioMixerPlanDTO? = nil,
        masterGain: Float = 1.0,
        transportRate: Double = 1.0
    ) {
        masterState.start(atTimelineSec: startSec, durationSec: durationSec, rate: rate, loopEnabled: loopEnabled, clock: clock)
        if let plan = initialPlan {
            applyMixerPlan(plan, masterGain: masterGain, playing: true, transportRate: transportRate)
        } else {
            schedulePrimaryAudio(atSourceSec: startSec, rate: rate, assetURL: primaryAudioURL)
        }
        ensureClockPublisherRunning()
    }

    public func updateMasterRateAndLoop(rate: Double, durationSec: Double, loopEnabled: Bool) {
        masterState.update(rate: rate, durationSec: durationSec, loopEnabled: loopEnabled)
        if rate > 4.0 {
            primaryPlayer.stop()
            primarySchedule = nil
        } else {
            primaryTimePitch.rate = Float(max(0.25, min(4.0, rate)))
        }
    }

    public func seekMasterClock(to sec: Double, clock: OpenScreenPlaybackClock) {
        let info = masterState.seek(to: sec, clock: clock)
        if info.wasPlaying {
            if currentPlan != nil {
                stopAllPlayers()
            } else {
                schedulePrimaryAudio(atSourceSec: sec, rate: info.rate, assetURL: primaryAudioURL)
            }
        } else {
            stopAllPlayers()
        }
    }

    public func pauseMasterPlayback(at sec: Double, clock: OpenScreenPlaybackClock) {
        stopClockPublisher()
        stopAllPlayers()
        masterState.pause(at: sec, clock: clock)
    }

    public nonisolated func readMasterClockState() -> (heardSec: Double, playing: Bool) {
        masterState.readHeardState()
    }

    private func schedulePrimaryAudio(atSourceSec sourceSec: Double, rate: Double, assetURL: URL?) {
        let targetURL = assetURL ?? primaryAudioURL
        let file = targetURL.flatMap { audioFile(for: $0) } ?? primaryAudioFile
        guard let file, let resolvedURL = targetURL ?? primaryAudioURL else {
            primaryPlayer.stop()
            primarySchedule = nil
            return
        }
        guard rate <= 4.0 else {
            primaryPlayer.stop()
            primarySchedule = nil
            return
        }
        startEngineIfNeeded()
        guard engine.isRunning else { return }
        primaryPlayer.stop()
        let sr = file.processingFormat.sampleRate
        let fileDurSec = sr > 0 ? (Double(file.length) / sr) : 0.0
        let startFrame = AVAudioFramePosition(max(0, sourceSec * sr))
        guard startFrame < file.length else {
            primarySchedule = nil
            return
        }
        let remaining = AVAudioFrameCount(max(1, file.length - startFrame))
        let safeRate = max(0.25, min(4.0, rate))
        primaryTimePitch.rate = Float(safeRate)
        primaryPlayer.scheduleSegment(file, startingFrame: startFrame, frameCount: remaining, at: nil, completionHandler: nil)
        primaryPlayer.play()
        primarySchedule = ScheduledPlaybackState(
            assetURL: resolvedURL,
            startSourceSec: sourceSec,
            startHostSec: CACurrentMediaTime(),
            rate: safeRate,
            fileDurationSec: fileDurSec,
            active: true
        )
    }

    private func ensureAuxiliaryPair(for trackId: String) -> (player: AVAudioPlayerNode, pitch: AVAudioUnitTimePitch) {
        if let existing = auxiliaryNodes[trackId] {
            return existing
        }
        let player = AVAudioPlayerNode()
        let pitch = AVAudioUnitTimePitch()
        engine.attach(player)
        engine.attach(pitch)
        engine.connect(player, to: pitch, format: nil)
        engine.connect(pitch, to: engine.mainMixerNode, format: nil)
        let pair = (player, pitch)
        auxiliaryNodes[trackId] = pair
        return pair
    }

    private func scheduleAuxiliaryTrack(
        trackId: String,
        assetURL: URL,
        sourceSec: Double,
        rate: Double,
        volume: Float
    ) {
        let pair = ensureAuxiliaryPair(for: trackId)
        pair.player.volume = volume
        guard rate <= 4.0 else {
            pair.player.stop()
            auxiliarySchedules.removeValue(forKey: trackId)
            return
        }
        let safeRate = max(0.25, min(4.0, rate))
        pair.pitch.rate = Float(safeRate)
        guard let file = audioFile(for: assetURL) else {
            pair.player.stop()
            auxiliarySchedules.removeValue(forKey: trackId)
            return
        }
        startEngineIfNeeded()
        guard engine.isRunning else { return }
        pair.player.stop()
        let sr = file.processingFormat.sampleRate
        let fileDurSec = sr > 0 ? (Double(file.length) / sr) : 0.0
        let wrappedSourceSec: Double = {
            guard fileDurSec > 1e-3 else { return max(0.0, sourceSec) }
            if sourceSec >= fileDurSec {
                return sourceSec.truncatingRemainder(dividingBy: fileDurSec)
            }
            return max(0.0, sourceSec)
        }()
        let startFrame = AVAudioFramePosition(max(0, wrappedSourceSec * sr))
        guard startFrame < file.length else {
            auxiliarySchedules.removeValue(forKey: trackId)
            return
        }
        let remaining = AVAudioFrameCount(max(1, file.length - startFrame))
        pair.player.scheduleSegment(file, startingFrame: startFrame, frameCount: remaining, at: nil, completionHandler: nil)
        pair.player.play()
        auxiliarySchedules[trackId] = ScheduledPlaybackState(
            assetURL: assetURL,
            startSourceSec: wrappedSourceSec,
            startHostSec: CACurrentMediaTime(),
            rate: safeRate,
            fileDurationSec: fileDurSec,
            active: true
        )
    }

    private func ensureClockPublisherRunning() {
        guard clockTimer == nil else { return }
        let state = masterState
        let timer = DispatchSource.makeTimerSource(queue: clockQueue)
        timer.schedule(deadline: .now(), repeating: .milliseconds(8), leeway: .milliseconds(1))
        timer.setEventHandler {
            state.publishTick()
        }
        clockTimer = timer
        timer.resume()
    }

    private func stopClockPublisher() {
        clockTimer?.cancel()
        clockTimer = nil
    }

    public func registerTrackAsset(trackId: String, fileURL: URL) {
        loadedAssetURLs[trackId] = fileURL
        _ = ensureAuxiliaryPair(for: trackId)
    }

    /// Applies the exact gains, mute gates, clip switches, fade envelopes, and playback rates returned
    /// by `os_audio_resolve_mix_json` (`AudioMixerPlanDTO`), scheduling both the active primary clip
    /// and every active auxiliary/voiceover/narration/music track at their exact source timestamps.
    public func applyMixerPlan(
        _ plan: AudioMixerPlanDTO,
        masterGain: Float = 1.0,
        playing: Bool? = nil,
        transportRate: Double = 1.0
    ) {
        let isPlaying = playing ?? masterState.isCurrentlyPlaying()
        let now = CACurrentMediaTime()
        let safeTransportRate = max(0.1, min(16.0, transportRate))
        currentPlan = plan
        let effectivePrimaryRate = max(0.1, min(16.0, plan.playbackRate * safeTransportRate))
        let shuttleSilent = effectivePrimaryRate > 4.0
        let nextPrimaryGain: Float = (plan.primaryMuted || shuttleSilent) ? 0.0 : (plan.primaryGain * masterGain)
        if primaryMutedApplied != plan.primaryMuted {
            primaryMutedApplied = plan.primaryMuted
        }
        if abs(primaryGainApplied - nextPrimaryGain) > 1e-5 {
            primaryGainApplied = nextPrimaryGain
        }
        primaryPlayer.volume = nextPrimaryGain
        let primaryRate = max(0.25, min(4.0, effectivePrimaryRate))
        primaryTimePitch.rate = Float(primaryRate)
        if activePrimaryAssetId != plan.primaryAssetId {
            activePrimaryAssetId = plan.primaryAssetId
        }

        let primaryURL: URL? = plan.primaryAssetId.flatMap { documentAssetURLs[$0] } ?? primaryAudioURL
        if isPlaying, !plan.primaryMuted, !shuttleSilent, let srcSec = plan.sourceTimeSec, let primaryURL {
            let needsReschedule: Bool = {
                guard let sched = primarySchedule, sched.active else { return true }
                if sched.assetURL != primaryURL { return true }
                if abs(sched.rate - primaryRate) > 0.01 { return true }
                if sched.reachedFileEnd(at: now) { return true }
                return abs(sched.estimatedSourceSec(at: now) - srcSec) > 0.16
            }()
            if needsReschedule {
                schedulePrimaryAudio(atSourceSec: srcSec, rate: primaryRate, assetURL: primaryURL)
            }
        } else if primarySchedule?.active == true {
            primaryPlayer.stop()
            primarySchedule = nil
        }

        var nextStates: [String: AudioTrackRuntimeState] = [:]
        var nextActiveAuxIds: Set<String> = []
        for track in plan.tracks {
            let effTrackRate = max(0.1, min(16.0, track.playbackRate * safeTransportRate))
            let trackShuttleSilent = effTrackRate > 4.0
            let effGain: Float = (track.muted || trackShuttleSilent) ? 0.0 : (track.gain * masterGain)
            let clampedTrackRate = max(0.25, min(4.0, effTrackRate))
            let resolvedURL = documentAssetURLs[track.assetId] ?? loadedAssetURLs[track.trackId]

            if let pair = auxiliaryNodes[track.trackId] {
                pair.player.volume = effGain
                pair.pitch.rate = Float(clampedTrackRate)
            }
            if isPlaying, !track.muted, !trackShuttleSilent, let url = resolvedURL {
                nextActiveAuxIds.insert(track.trackId)
                let needsReschedule: Bool = {
                    guard let sched = auxiliarySchedules[track.trackId], sched.active else { return true }
                    if sched.assetURL != url { return true }
                    if abs(sched.rate - clampedTrackRate) > 0.01 { return true }
                    if sched.reachedFileEnd(at: now) { return true }
                    return abs(sched.estimatedSourceSec(at: now) - track.sourceTimeSec) > 0.16
                }()
                if needsReschedule {
                    scheduleAuxiliaryTrack(
                        trackId: track.trackId,
                        assetURL: url,
                        sourceSec: track.sourceTimeSec,
                        rate: clampedTrackRate,
                        volume: effGain
                    )
                }
            } else if let pair = auxiliaryNodes[track.trackId], auxiliarySchedules[track.trackId]?.active == true {
                pair.player.stop()
                auxiliarySchedules.removeValue(forKey: track.trackId)
            }

            nextStates[track.trackId] = AudioTrackRuntimeState(
                trackId: track.trackId,
                assetId: track.assetId,
                effectiveGain: effGain,
                muted: track.muted,
                sourceTimeSec: track.sourceTimeSec,
                playbackRate: effTrackRate
            )
        }

        for (trackId, pair) in auxiliaryNodes where !nextActiveAuxIds.contains(trackId) {
            if auxiliarySchedules[trackId]?.active == true {
                pair.player.stop()
                auxiliarySchedules.removeValue(forKey: trackId)
            }
        }
        if activeAuxiliaryTrackIds != nextActiveAuxIds {
            activeAuxiliaryTrackIds = nextActiveAuxIds
        }
        if trackStates != nextStates {
            trackStates = nextStates
        }
    }
}

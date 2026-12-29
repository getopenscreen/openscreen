import AVFAudio
import AudioToolbox
import CoreAudio
import Foundation
import OpenScreenCoreBridge
import QuartzCore
import os

// MARK: - Real-Time Voice Enhance DSP (100% Parity with Export & Windows WASAPI)

/// Real-time Studio Neural Voice Enhance processor delegating directly to the shared Rust SSOT
/// (`openscreen_core::audio_dsp::VoiceEnhanceDsp`: DeepFilterNet3 48 kHz neural denoising +
/// 90 Hz HPF + de-mud + presence/air EQ + smooth compressor + `tanh` ceiling).
public final class VoiceEnhanceDSPProcessor: @unchecked Sendable {
    public static let highPassCutoffHz: Double = 85.0
    public static let gainLinear: Float = 1.496 // +3.5 dB

    private let lock = NSLock()
    private var handle: OpenScreenEngine.VoiceEnhanceHandle
    private var sampleRate: Double
    private var channels: Int

    public init(sampleRate: Double = 48_000.0, channels: Int = 2) {
        let sr = sampleRate > 1.0 ? sampleRate : 48_000.0
        let ch = max(1, min(2, channels))
        self.sampleRate = sr
        self.channels = ch
        self.handle = OpenScreenEngine.VoiceEnhanceHandle(sampleRateHz: Float(sr))
    }

    public func configure(sampleRate: Double, channels: Int) {
        let sr = sampleRate > 1.0 ? sampleRate : 48_000.0
        let ch = max(1, min(2, channels))
        lock.lock()
        let needsRecreate = abs(sr - self.sampleRate) > 0.5
        self.sampleRate = sr
        self.channels = ch
        if needsRecreate {
            self.handle = OpenScreenEngine.VoiceEnhanceHandle(sampleRateHz: Float(sr))
        } else {
            self.handle.reset()
        }
        self.handle.warmUp(channels: ch)
        lock.unlock()
    }

    public func reset() {
        lock.lock()
        handle.reset()
        lock.unlock()
    }

    /// Processes a single mono Float32 buffer in-place via the shared Rust DeepFilterNet3 engine.
    @inline(__always)
    public func processMono(_ samples: UnsafeMutablePointer<Float>, frameCount: Int) {
        guard frameCount > 0 else { return }
        lock.lock()
        handle.processMono(samples, count: frameCount)
        lock.unlock()
    }

    /// Processes planar stereo Float32 buffers `(left, right)` in-place via DeepFilterNet3.
    @inline(__always)
    public func processPlanarStereo(
        left: UnsafeMutablePointer<Float>,
        right: UnsafeMutablePointer<Float>,
        frameCount: Int
    ) {
        guard frameCount > 0 else { return }
        lock.lock()
        handle.processPlanarStereo(left: left, right: right, frameCount: frameCount)
        lock.unlock()
    }

    /// Processes interleaved Float32 samples in-place via raw pointer.
    @inline(__always)
    public func processInterleavedPointer(
        _ samples: UnsafeMutablePointer<Float>,
        frameCount: Int,
        channels: Int
    ) {
        guard frameCount > 0 else { return }
        lock.lock()
        if channels <= 1 {
            handle.processMono(samples, count: frameCount)
        } else {
            handle.processInterleavedStereo(samples, sampleCount: frameCount * 2)
        }
        lock.unlock()
    }

    /// Processes an interleaved Float32 Swift array in-place (used by unit tests & offline checks).
    public func processInterleaved(_ samples: inout [Float], channels: Int) {
        let ch = max(1, min(2, channels))
        let frameCount = samples.count / ch
        guard frameCount > 0 else { return }
        samples.withUnsafeMutableBufferPointer { buf in
            guard let base = buf.baseAddress else { return }
            processInterleavedPointer(base, frameCount: frameCount, channels: ch)
        }
    }

    /// Downmix interleaved stereo Float32 samples in place (`m = 0.5 * (L + R)` into L and R,
    /// `Issue #1868`), delegating to the shared Rust SSOT C-ABI.
    public static func mixInterleavedStereoToMono(_ samples: inout [Float]) {
        guard samples.count >= 2 else { return }
        samples.withUnsafeMutableBufferPointer { buf in
            guard let base = buf.baseAddress else { return }
            OpenScreenEngine.mixInterleavedStereoToMono(base, sampleCount: buf.count)
        }
    }
}

/// Real-time in-process `AUAudioUnit` effect running `VoiceEnhanceDSPProcessor` on CoreAudio's
/// render thread with zero allocations, zero ObjC calls during render, and instant lock-free bypass.
private final class VoiceEnhanceAUAudioUnit: AUAudioUnit {
    static let componentDescription = AudioComponentDescription(
        componentType: kAudioUnitType_Effect,
        componentSubType: 0x7665_6E68, // 'venh'
        componentManufacturer: 0x4F53_6372, // 'OScr'
        componentFlags: 0,
        componentFlagsMask: 0
    )

    private static let registerOnce: Void = {
        AUAudioUnit.registerSubclass(
            VoiceEnhanceAUAudioUnit.self,
            as: componentDescription,
            name: "OpenScreen: VoiceEnhance",
            version: 1
        )
    }()

    static func ensureRegistered() {
        _ = registerOnce
    }

    private let enabledLock = OSAllocatedUnfairLock<Bool>(initialState: false)
    private let mixToMonoLock = OSAllocatedUnfairLock<Bool>(initialState: false)
    private let wasEnabledLock = OSAllocatedUnfairLock<Bool>(initialState: false)
    private let dsp = VoiceEnhanceDSPProcessor(sampleRate: 48_000.0, channels: 2)
    private var scratchBuffer: AVAudioPCMBuffer?

    private var inputBus: AUAudioUnitBus!
    private var outputBus: AUAudioUnitBus!
    private var _inputBusses: AUAudioUnitBusArray!
    private var _outputBusses: AUAudioUnitBusArray!

    var isVoiceEnhanceEnabled: Bool {
        get { enabledLock.withLock { $0 } }
        set { enabledLock.withLock { $0 = newValue } }
    }

    var isMixToMonoEnabled: Bool {
        get { mixToMonoLock.withLock { $0 } }
        set { mixToMonoLock.withLock { $0 = newValue } }
    }

    override var inputBusses: AUAudioUnitBusArray { _inputBusses }
    override var outputBusses: AUAudioUnitBusArray { _outputBusses }

    override init(
        componentDescription: AudioComponentDescription,
        options: AudioComponentInstantiationOptions = []
    ) throws {
        try super.init(componentDescription: componentDescription, options: options)
        let defaultFormat = AVAudioFormat(standardFormatWithSampleRate: 48_000.0, channels: 2)!
        self.inputBus = try AUAudioUnitBus(format: defaultFormat)
        self.outputBus = try AUAudioUnitBus(format: defaultFormat)
        self._inputBusses = AUAudioUnitBusArray(audioUnit: self, busType: .input, busses: [inputBus])
        self._outputBusses = AUAudioUnitBusArray(audioUnit: self, busType: .output, busses: [outputBus])
        self.maximumFramesToRender = 4096
    }

    override func allocateRenderResources() throws {
        try super.allocateRenderResources()
        let format = outputBus.format
        let channels = max(1, Int(format.channelCount))
        dsp.configure(sampleRate: format.sampleRate, channels: channels)
        wasEnabledLock.withLock { $0 = false }
        scratchBuffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: maximumFramesToRender)
    }

    override func deallocateRenderResources() {
        scratchBuffer = nil
        dsp.reset()
        wasEnabledLock.withLock { $0 = false }
        super.deallocateRenderResources()
    }

    override var internalRenderBlock: AUInternalRenderBlock {
        let processor = self.dsp
        let enabledState = self.enabledLock
        let mixToMonoState = self.mixToMonoLock
        let prevEnabledState = self.wasEnabledLock
        let scratch = self.scratchBuffer
        let maxFrames = self.maximumFramesToRender
        let channels = max(1, Int(self.outputBus.format.channelCount))

        return { _, timestamp, frameCount, _, outputData, _, pullInputBlock in
            guard let pullInputBlock else { return kAudioUnitErr_NoConnection }
            guard frameCount <= maxFrames else { return kAudioUnitErr_TooManyFramesToProcess }

            let outABL = UnsafeMutableAudioBufferListPointer(outputData)
            if let scratch {
                let scratchABL = UnsafeMutableAudioBufferListPointer(scratch.mutableAudioBufferList)
                let count = min(outABL.count, scratchABL.count)
                for i in 0..<count {
                    if outABL[i].mData == nil {
                        outABL[i].mData = scratchABL[i].mData
                    }
                    outABL[i].mDataByteSize = frameCount * UInt32(MemoryLayout<Float>.size)
                }
            }

            var pullFlags: AudioUnitRenderActionFlags = []
            let status = pullInputBlock(&pullFlags, timestamp, frameCount, 0, outputData)
            guard status == noErr else { return status }

            let frames = Int(frameCount)
            let isMixToMono = mixToMonoState.withLock { $0 }
            if isMixToMono && channels >= 2 {
                if outABL.count == 1, let data = outABL[0].mData {
                    let ptr = data.assumingMemoryBound(to: Float.self)
                    var i = 0
                    let total = frames * channels
                    while i + 1 < total {
                        let m = 0.5 * (ptr[i] + ptr[i + 1])
                        ptr[i] = m
                        ptr[i + 1] = m
                        i += channels
                    }
                } else if outABL.count >= 2,
                          let leftData = outABL[0].mData,
                          let rightData = outABL[1].mData {
                    let leftPtr = leftData.assumingMemoryBound(to: Float.self)
                    let rightPtr = rightData.assumingMemoryBound(to: Float.self)
                    for i in 0..<frames {
                        let m = 0.5 * (leftPtr[i] + rightPtr[i])
                        leftPtr[i] = m
                        rightPtr[i] = m
                    }
                }
            }

            let isEnabled = enabledState.withLock { $0 }
            let wasEnabled = prevEnabledState.withLock { prev in
                let old = prev
                prev = isEnabled
                return old
            }

            guard isEnabled else {
                if wasEnabled {
                    processor.reset()
                }
                return noErr
            }
            if !wasEnabled {
                processor.reset()
            }

            if outABL.count == 1, channels > 1, let data = outABL[0].mData {
                let ptr = data.assumingMemoryBound(to: Float.self)
                processor.processInterleavedPointer(ptr, frameCount: frames, channels: channels)
            } else if outABL.count >= 2, channels >= 2,
                      let leftData = outABL[0].mData,
                      let rightData = outABL[1].mData {
                let leftPtr = leftData.assumingMemoryBound(to: Float.self)
                let rightPtr = rightData.assumingMemoryBound(to: Float.self)
                processor.processPlanarStereo(left: leftPtr, right: rightPtr, frameCount: frames)
            } else if let data = outABL.first?.mData {
                let ptr = data.assumingMemoryBound(to: Float.self)
                processor.processMono(ptr, frameCount: frames)
            }
            return noErr
        }
    }
}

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
    @Published public private(set) var voiceEnhanceEnabled: Bool = false
    @Published public private(set) var mixToMonoEnabled: Bool = false
    @Published public private(set) var activePrimaryAssetId: String?
    @Published public private(set) var activeAuxiliaryTrackIds: Set<String> = []

    struct ScheduledPlaybackState {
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

        func resumePosition(at hostSec: Double) -> Double? {
            guard active else { return nil }
            let position = estimatedSourceSec(at: hostSec)
            return position < fileDurationSec ? position : nil
        }
    }

    private var _engine: AVAudioEngine?
    private var _primaryPlayer: AVAudioPlayerNode?
    private var _primaryTimePitch: AVAudioUnitTimePitch?
    private var _preEnhanceMixer: AVAudioMixerNode?
    private var isGraphConfigured: Bool = false
    private var outputDeviceRefreshInFlight: Bool = false
    private var voiceEnhanceNode: AVAudioUnit?
    private var voiceEnhanceUnit: VoiceEnhanceAUAudioUnit?
    private var voiceEnhanceInstantiateStarted: Bool = false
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
    private var primaryConnectedFormat: AVAudioFormat?
    private var auxiliaryConnectedFormats: [String: AVAudioFormat] = [:]

    private typealias AudioGraphNodes = (
        engine: AVAudioEngine,
        primaryPlayer: AVAudioPlayerNode,
        primaryTimePitch: AVAudioUnitTimePitch,
        preEnhanceMixer: AVAudioMixerNode
    )

    public static func shouldReconnectPlayerConnection(
        connectedSampleRate: Double?,
        connectedChannelCount: AVAudioChannelCount?,
        fileFormat: AVAudioFormat
    ) -> Bool {
        guard let sr = connectedSampleRate, let ch = connectedChannelCount else { return true }
        return abs(sr - fileFormat.sampleRate) > 0.5 || ch != fileFormat.channelCount
    }

    private func resolvedMixFormat(for engine: AVAudioEngine) -> AVAudioFormat {
        let hw = engine.outputNode.outputFormat(forBus: 0)
        let sr = hw.sampleRate > 0 ? hw.sampleRate : 48_000.0
        let ch: AVAudioChannelCount = hw.channelCount >= 2 ? 2 : max(1, hw.channelCount)
        return AVAudioFormat(standardFormatWithSampleRate: sr, channels: ch)
            ?? AVAudioFormat(standardFormatWithSampleRate: 48_000.0, channels: 2)!
    }

    public func resolvedMixFormat() -> AVAudioFormat {
        let nodes = ensureGraphConfigured()
        return resolvedMixFormat(for: nodes.engine)
    }

    public func currentMixBusSampleRates() -> (preOut: Double, mainOut: Double, hwOut: Double) {
        let nodes = ensureGraphConfigured()
        return (
            nodes.preEnhanceMixer.outputFormat(forBus: 0).sampleRate,
            nodes.engine.mainMixerNode.outputFormat(forBus: 0).sampleRate,
            nodes.engine.outputNode.outputFormat(forBus: 0).sampleRate
        )
    }

    private func ensurePlayerGraphFormat(
        player: AVAudioPlayerNode,
        timePitch: AVAudioUnitTimePitch,
        currentFormat: AVAudioFormat?,
        targetFormat: AVAudioFormat,
        bypassVoiceEnhance: Bool = false
    ) -> AVAudioFormat {
        let nodes = ensureGraphConfigured()
        let engine = nodes.engine
        let targetMixer = bypassVoiceEnhance ? engine.mainMixerNode : nodes.preEnhanceMixer
        timePitch.pitch = 0.0
        timePitch.bypass = false
        guard Self.shouldReconnectPlayerConnection(
            connectedSampleRate: currentFormat?.sampleRate,
            connectedChannelCount: currentFormat?.channelCount,
            fileFormat: targetFormat
        ) else {
            return targetFormat
        }
        player.stop()
        // The engine keeps running: pausing it would make every other sound fall behind the picture.
        engine.disconnectNodeOutput(player)
        engine.disconnectNodeOutput(timePitch)
        // Once it has played, this unit refuses another channel count (-10868) until attached again.
        engine.detach(timePitch)
        engine.attach(timePitch)
        engine.connect(player, to: timePitch, format: targetFormat)
        engine.connect(timePitch, to: targetMixer, format: targetFormat)
        return targetFormat
    }

    /// Defers `AVAudioEngine` / `outputNode` creation and CoreAudio HAL queries until playback
    /// or explicit audio inspection so app launch never blocks on ungranted Mic TCC prompts.
    public init() {}

    @discardableResult
    private func ensureGraphConfigured() -> AudioGraphNodes {
        if isGraphConfigured,
           let engine = _engine,
           let primaryPlayer = _primaryPlayer,
           let primaryTimePitch = _primaryTimePitch,
           let preEnhanceMixer = _preEnhanceMixer {
            return (engine, primaryPlayer, primaryTimePitch, preEnhanceMixer)
        }
        let engine = AVAudioEngine()
        let primaryPlayer = AVAudioPlayerNode()
        let primaryTimePitch = AVAudioUnitTimePitch()
        let preEnhanceMixer = AVAudioMixerNode()
        primaryTimePitch.pitch = 0.0
        primaryTimePitch.overlap = 8.0
        primaryTimePitch.bypass = false
        engine.attach(primaryPlayer)
        engine.attach(primaryTimePitch)
        engine.attach(preEnhanceMixer)
        let mixFormat = resolvedMixFormat(for: engine)
        engine.connect(primaryPlayer, to: primaryTimePitch, format: mixFormat)
        engine.connect(primaryTimePitch, to: preEnhanceMixer, format: mixFormat)
        engine.connect(preEnhanceMixer, to: engine.mainMixerNode, format: mixFormat)
        engine.connect(engine.mainMixerNode, to: engine.outputNode, format: mixFormat)
        primaryPlayer.volume = primaryMutedApplied ? 0.0 : primaryGainApplied
        _engine = engine
        _primaryPlayer = primaryPlayer
        _primaryTimePitch = primaryTimePitch
        _preEnhanceMixer = preEnhanceMixer
        primaryConnectedFormat = mixFormat
        isGraphConfigured = true
        refreshOutputDevices()
        if voiceEnhanceEnabled || mixToMonoEnabled {
            installVoiceEnhanceNodeIfNeeded()
        }
        return (engine, primaryPlayer, primaryTimePitch, preEnhanceMixer)
    }

    /// Toggles real-time Voice Enhance DSP (`85 Hz HPF + 1.496x + tanh()`) immediately on the live mix bus.
    public func setVoiceEnhanceEnabled(_ enabled: Bool) {
        if voiceEnhanceEnabled != enabled {
            voiceEnhanceEnabled = enabled
        }
        guard isGraphConfigured else { return }
        voiceEnhanceUnit?.isVoiceEnhanceEnabled = enabled
        if enabled {
            installVoiceEnhanceNodeIfNeeded()
        }
    }

    /// Toggles real-time Mix Stereo -> Mono (`m = 0.5 * (L + R)`, `Issue #1868`) immediately on the
    /// live mix bus BEFORE DeepFilterNet3 Voice Enhance so both stages see balanced mono.
    public func setMixToMonoEnabled(_ enabled: Bool) {
        if mixToMonoEnabled != enabled {
            mixToMonoEnabled = enabled
        }
        guard isGraphConfigured else { return }
        voiceEnhanceUnit?.isMixToMonoEnabled = enabled
        if enabled {
            installVoiceEnhanceNodeIfNeeded()
        }
    }

    private func installVoiceEnhanceNodeIfNeeded() {
        guard isGraphConfigured, voiceEnhanceNode == nil, !voiceEnhanceInstantiateStarted else { return }
        voiceEnhanceInstantiateStarted = true
        VoiceEnhanceAUAudioUnit.ensureRegistered()
        AVAudioUnit.instantiate(
            with: VoiceEnhanceAUAudioUnit.componentDescription,
            options: .loadInProcess
        ) { [weak self] unit, _ in
            Task { @MainActor [weak self] in
                guard let self,
                      let engine = self._engine,
                      let preEnhanceMixer = self._preEnhanceMixer else {
                    self?.voiceEnhanceInstantiateStarted = false
                    return
                }
                guard let unit, let au = unit.auAudioUnit as? VoiceEnhanceAUAudioUnit else {
                    self.voiceEnhanceInstantiateStarted = false
                    return
                }
                au.isVoiceEnhanceEnabled = self.voiceEnhanceEnabled
                au.isMixToMonoEnabled = self.mixToMonoEnabled
                let wasRunning = engine.isRunning
                if wasRunning {
                    engine.pause()
                }
                let mixFormat = self.resolvedMixFormat(for: engine)
                engine.attach(unit)
                engine.disconnectNodeOutput(preEnhanceMixer)
                engine.connect(preEnhanceMixer, to: unit, format: mixFormat)
                engine.connect(unit, to: engine.mainMixerNode, format: mixFormat)
                engine.connect(engine.mainMixerNode, to: engine.outputNode, format: mixFormat)
                self.voiceEnhanceNode = unit
                self.voiceEnhanceUnit = au
                if wasRunning {
                    self.startEngineIfNeeded()
                    if engine.isRunning {
                        self.resumeScheduledAudioAfterRewire()
                    }
                }
            }
        }
    }

    // The effect can finish loading after the first Play. Disconnecting the mixer
    // invalidates player segments even though our transport still considers them active.
    private func resumeScheduledAudioAfterRewire() {
        let now = CACurrentMediaTime()
        if let primary = primarySchedule, let position = primary.resumePosition(at: now) {
            schedulePrimaryAudio(atSourceSec: position, rate: primary.rate, assetURL: primary.assetURL)
        }
        let tracks = auxiliarySchedules
        for (id, track) in tracks {
            guard let position = track.resumePosition(at: now),
                  let player = auxiliaryNodes[id]?.player else { continue }
            scheduleAuxiliaryTrack(
                trackId: id, assetURL: track.assetURL, sourceSec: position,
                rate: track.rate, volume: player.volume
            )
        }
    }

    private nonisolated static func queryOutputDevices() -> [CoreAudioOutputDevice] {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var dataSize: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &dataSize) == noErr,
              dataSize > 0 else {
            return []
        }
        let count = Int(dataSize) / MemoryLayout<AudioDeviceID>.size
        var ids = [AudioDeviceID](repeating: 0, count: count)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &dataSize, &ids) == noErr else {
            return []
        }
        return ids.compactMap { deviceId in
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

    public func refreshOutputDevices() {
        guard !outputDeviceRefreshInFlight else { return }
        outputDeviceRefreshInFlight = true
        DispatchQueue.global(qos: .utility).async { [weak self] in
            let devices = Self.queryOutputDevices()
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.outputDevices = devices
                self.outputDeviceRefreshInFlight = false
            }
        }
    }

    public func startEngineIfNeeded() {
        let engine = ensureGraphConfigured().engine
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
        if let engine = _engine, engine.isRunning {
            engine.stop()
        }
        if isEngineRunning { isEngineRunning = false }
    }

    private func stopAllPlayers() {
        _primaryPlayer?.stop()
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
        _primaryPlayer?.stop()
        primarySchedule = nil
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
            _primaryPlayer?.stop()
            primarySchedule = nil
        } else {
            _primaryTimePitch?.rate = Float(max(0.25, min(4.0, rate)))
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
            _primaryPlayer?.stop()
            primarySchedule = nil
            return
        }
        primaryAudioFile = file
        guard rate <= 4.0 else {
            _primaryPlayer?.stop()
            primarySchedule = nil
            return
        }
        let nodes = ensureGraphConfigured()
        let engine = nodes.engine
        let primaryPlayer = nodes.primaryPlayer
        let primaryTimePitch = nodes.primaryTimePitch
        primaryConnectedFormat = ensurePlayerGraphFormat(
            player: primaryPlayer,
            timePitch: primaryTimePitch,
            currentFormat: primaryConnectedFormat,
            targetFormat: file.processingFormat
        )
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
        let nodes = ensureGraphConfigured()
        let engine = nodes.engine
        // Route separated `#system` audio directly to `mainMixerNode`, bypassing `VoiceEnhanceAUAudioUnit`
        // so DeepFilterNet3 processes `#voice` alone without mangling stereo system audio.
        let targetMixer = trackId.hasSuffix("#system") ? engine.mainMixerNode : nodes.preEnhanceMixer
        let player = AVAudioPlayerNode()
        let pitch = AVAudioUnitTimePitch()
        pitch.pitch = 0.0
        pitch.overlap = 8.0
        pitch.bypass = false
        let mixFormat = resolvedMixFormat(for: engine)
        engine.attach(player)
        engine.attach(pitch)
        engine.connect(player, to: pitch, format: mixFormat)
        engine.connect(pitch, to: targetMixer, format: mixFormat)
        auxiliaryConnectedFormats[trackId] = mixFormat
        let pair = (player, pitch)
        auxiliaryNodes[trackId] = pair
        return pair
    }

    private func scheduleAuxiliaryTrack(
        trackId: String,
        assetURL: URL,
        sourceSec: Double,
        rate: Double,
        volume: Float,
        loops: Bool = true
    ) {
        let pair = ensureAuxiliaryPair(for: trackId)
        let engine = ensureGraphConfigured().engine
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
        auxiliaryConnectedFormats[trackId] = ensurePlayerGraphFormat(
            player: pair.player,
            timePitch: pair.pitch,
            currentFormat: auxiliaryConnectedFormats[trackId],
            targetFormat: file.processingFormat,
            bypassVoiceEnhance: trackId.hasSuffix("#system")
        )
        startEngineIfNeeded()
        guard engine.isRunning else { return }
        pair.player.stop()
        let sr = file.processingFormat.sampleRate
        let fileDurSec = sr > 0 ? (Double(file.length) / sr) : 0.0
        let wrappedSourceSec: Double = {
            // The sound of a take ends with its file, it never starts over.
            guard fileDurSec > 1e-3, loops else { return max(0.0, sourceSec) }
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
        let primaryRate = max(0.25, min(4.0, effectivePrimaryRate))
        if let primaryPlayer = _primaryPlayer {
            primaryPlayer.volume = nextPrimaryGain
        }
        if let primaryTimePitch = _primaryTimePitch {
            primaryTimePitch.rate = Float(primaryRate)
        }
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
            _primaryPlayer?.stop()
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
                        volume: effGain,
                        loops: !track.assetId.contains("#")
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

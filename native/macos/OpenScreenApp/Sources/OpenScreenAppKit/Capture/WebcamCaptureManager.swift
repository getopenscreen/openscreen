import AVFAudio
import AVFoundation
import CoreAudio
import CoreMedia
import Foundation
import QuartzCore
import SwiftUI

public struct CaptureDeviceDescriptor: Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let isDefault: Bool
}

public enum CameraQualityPreset: String, CaseIterable, Identifiable, Sendable {
    case p1080 = "1080p"
    case p1440 = "1440p"
    case p2160 = "4K"

    public var id: String { rawValue }

    public var avSessionPreset: AVCaptureSession.Preset {
        switch self {
        case .p1080: return .hd1920x1080
        case .p1440, .p2160: return .hd4K3840x2160
        }
    }

    public var dimensions: (width: Int, height: Int) {
        switch self {
        case .p1080: return (1920, 1080)
        case .p1440: return (2560, 1440)
        case .p2160: return (3840, 2160)
        }
    }
}

@MainActor
public final class WebcamCaptureManager: NSObject, ObservableObject {
    private static let qualityKey = "openscreen-camera-quality"
    public static let shared: WebcamCaptureManager = {
        let manager = WebcamCaptureManager()
        manager.restoreQuality()
        return manager
    }()

    func restoreQuality() {
        let saved = UserDefaults.standard.string(forKey: Self.qualityKey)
        qualityPreset = saved.flatMap(CameraQualityPreset.init) ?? qualityPreset
    }

    /// Filters out internal macOS CoreAudio aggregate devices (e.g. `CADefaultDeviceAggregate-*`).
    public static func filterUserAudioDevices(_ devices: [CaptureDeviceDescriptor]) -> [CaptureDeviceDescriptor] {
        devices.filter { dev in
            let idLower = dev.id.lowercased()
            let nameLower = dev.name.lowercased()
            return !idLower.contains("cadefaultdeviceaggregate")
                && !nameLower.contains("cadefaultdeviceaggregate")
        }
    }

    @Published public private(set) var cameras: [CaptureDeviceDescriptor] = []
    @Published public private(set) var microphones: [CaptureDeviceDescriptor] = []
    @Published public var selectedCameraId: String? {
        didSet {
            if isRunning && oldValue != selectedCameraId {
                restartPreview()
            }
        }
    }
    @Published public var selectedMicrophoneId: String? {
        didSet {
            if isMeteringMic && oldValue != selectedMicrophoneId {
                restartMicLevelMetering()
            }
        }
    }
    @Published public var qualityPreset: CameraQualityPreset = .p2160 {
        didSet {
            UserDefaults.standard.set(qualityPreset.rawValue, forKey: Self.qualityKey)
            if isRunning && oldValue != qualityPreset {
                restartPreview()
            }
        }
    }
    @Published public private(set) var isRunning: Bool = false
    @Published public private(set) var isRecordingWebcam: Bool = false
    @Published public private(set) var micInputLevel: Float = 0.0
    @Published public private(set) var micAccessDenied = false
    @Published public var lastError: String?
    public private(set) var latestPixelBuffer: CVPixelBuffer?

    public nonisolated let captureSession = AVCaptureSession()
    private nonisolated(unsafe) var videoOutput: AVCaptureVideoDataOutput?
    private let sessionQueue = DispatchQueue(label: "com.getopenscreen.webcam.session")
    private let webcamWriter = WebcamFileWriter()

    // Live AVCaptureSession microphone VU meter bound explicitly to `selectedMicrophoneId`
    private nonisolated let micMeterSession = AVCaptureSession()
    private nonisolated(unsafe) var micAudioOutput: AVCaptureAudioDataOutput?
    private let micMeterQueue = DispatchQueue(label: "com.getopenscreen.webcam.micmeter")
    private var isMeteringMic: Bool = false

    public var onVideoSampleBuffer: ((CVPixelBuffer, CMTime) -> Void)?

    private var deviceNotificationTokens: [NSObjectProtocol] = []

    public override init() {
        super.init()
        refreshDevices()
        installDeviceNotifications()
    }

    private func installDeviceNotifications() {
        let nc = NotificationCenter.default
        let names: [Notification.Name] = [
            .AVCaptureDeviceWasConnected,
            .AVCaptureDeviceWasDisconnected,
        ]
        for name in names {
            let token = nc.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.refreshDevices()
                }
            }
            deviceNotificationTokens.append(token)
        }
    }

    public func refreshDevices() {
        let videoTypes: [AVCaptureDevice.DeviceType]
        let audioTypes: [AVCaptureDevice.DeviceType]
        if #available(macOS 14.0, *) {
            videoTypes = [.builtInWideAngleCamera, .external, .continuityCamera]
            audioTypes = [.microphone, .external]
        } else {
            videoTypes = [.builtInWideAngleCamera, .externalUnknown]
            audioTypes = [.builtInMicrophone, .externalUnknown]
        }

        let camDiscovery = AVCaptureDevice.DiscoverySession(
            deviceTypes: videoTypes,
            mediaType: .video,
            position: .unspecified
        )
        let defaultCam = AVCaptureDevice.default(for: .video)?.uniqueID
        cameras = camDiscovery.devices.map {
            CaptureDeviceDescriptor(id: $0.uniqueID, name: $0.localizedName, isDefault: $0.uniqueID == defaultCam)
        }
        if let current = selectedCameraId, !cameras.contains(where: { $0.id == current }) {
            selectedCameraId = nil
        }
        if selectedCameraId == nil {
            selectedCameraId = defaultCam ?? cameras.first?.id
        }

        let micDiscovery = AVCaptureDevice.DiscoverySession(
            deviceTypes: audioTypes,
            mediaType: .audio,
            position: .unspecified
        )
        let defaultMic = AVCaptureDevice.default(for: .audio)?.uniqueID
        let rawMicrophones = micDiscovery.devices.map {
            CaptureDeviceDescriptor(id: $0.uniqueID, name: $0.localizedName, isDefault: $0.uniqueID == defaultMic)
        }
        microphones = Self.filterUserAudioDevices(rawMicrophones)
        if selectedMicrophoneId == nil || !microphones.contains(where: { $0.id == selectedMicrophoneId }) {
            selectedMicrophoneId = microphones.first(where: { $0.isDefault })?.id ?? microphones.first?.id
        }
    }

    public func startPreview() {
        guard !isRunning else { return }
        let camID = selectedCameraId
        let preset = qualityPreset.avSessionPreset
        sessionQueue.async { [weak self] in
            guard let self else { return }
            self.configureSessionLocked(camID: camID, preset: preset)
            if !self.captureSession.isRunning {
                self.captureSession.startRunning()
            }
            let running = self.captureSession.isRunning
            Task { @MainActor [weak self] in
                self?.isRunning = running
            }
        }
    }

    public func restartPreview() {
        let camID = selectedCameraId
        let preset = qualityPreset.avSessionPreset
        sessionQueue.async { [weak self] in
            guard let self else { return }
            self.configureSessionLocked(camID: camID, preset: preset)
            if !self.captureSession.isRunning {
                self.captureSession.startRunning()
            }
            let running = self.captureSession.isRunning
            Task { @MainActor [weak self] in
                self?.isRunning = running
            }
        }
    }

    private nonisolated func configureSessionLocked(camID: String?, preset: AVCaptureSession.Preset) {
        captureSession.beginConfiguration()

        // Remove previous inputs and reset to a broadly compatible baseline BEFORE
        // attaching the new device. Setting `.hd4K3840x2160` before `addInput` causes
        // `canAddInput` to return `false` for 1080p/720p cameras and CMIO virtual
        // cameras such as OBS Virtual Camera, silently leaving the session with zero inputs.
        for input in captureSession.inputs {
            captureSession.removeInput(input)
        }
        if captureSession.canSetSessionPreset(.high) {
            captureSession.sessionPreset = .high
        }

        let resolvedDevice: AVCaptureDevice? = {
            if let camID, let explicit = AVCaptureDevice(uniqueID: camID) {
                return explicit
            }
            if let def = AVCaptureDevice.default(for: .video) {
                return def
            }
            let types: [AVCaptureDevice.DeviceType]
            if #available(macOS 14.0, *) {
                types = [.builtInWideAngleCamera, .external, .continuityCamera]
            } else {
                types = [.builtInWideAngleCamera, .externalUnknown]
            }
            return AVCaptureDevice.DiscoverySession(
                deviceTypes: types,
                mediaType: .video,
                position: .unspecified
            ).devices.first
        }()

        if let device = resolvedDevice,
           let input = try? AVCaptureDeviceInput(device: device),
           captureSession.canAddInput(input) {
            captureSession.addInput(input)
        }

        // Now negotiate the highest preset supported by the attached camera. There is no preset
        // between 1080p and 4K, so a 1440p camera takes `.high`, its own best mode.
        let above1080p = resolvedDevice?.formats.contains {
            CMVideoFormatDescriptionGetDimensions($0.formatDescription).width > 1920
        } ?? false
        let candidates: [AVCaptureSession.Preset] = preset == .hd4K3840x2160 && above1080p
            ? [preset, .high]
            : [preset, .hd1920x1080, .hd1280x720, .high]
        for candidate in candidates {
            if captureSession.canSetSessionPreset(candidate) {
                captureSession.sessionPreset = candidate
                break
            }
        }

        if videoOutput == nil {
            let output = AVCaptureVideoDataOutput()
            output.videoSettings = [
                kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            ]
            output.alwaysDiscardsLateVideoFrames = true
            output.setSampleBufferDelegate(self, queue: sessionQueue)
            if captureSession.canAddOutput(output) {
                captureSession.addOutput(output)
                videoOutput = output
            }
        }
        captureSession.commitConfiguration()
    }

    public func stopPreview() {
        sessionQueue.async { [weak self] in
            guard let self else { return }
            if self.captureSession.isRunning {
                self.captureSession.stopRunning()
            }
            Task { @MainActor [weak self] in
                self?.isRunning = false
            }
        }
    }

    // MARK: - Concurrent Webcam MP4 Recording

    public func startRecordingWebcam(to url: URL) {
        if !isRunning {
            startPreview()
        }
        let dims = qualityPreset.dimensions
        do {
            try webcamWriter.start(outputURL: url, maxWidth: dims.width, maxHeight: dims.height)
            isRecordingWebcam = true
        } catch {
            lastError = "Webcam writer failed: \(error.localizedDescription)"
            isRecordingWebcam = false
        }
    }

    public func setWebcamRecordingPaused(_ paused: Bool) {
        webcamWriter.setPaused(paused)
    }

    public func stopRecordingWebcam() async -> URL? {
        guard isRecordingWebcam else { return nil }
        isRecordingWebcam = false
        return await webcamWriter.finish(on: sessionQueue)
    }

    public func cancelRecordingWebcam() {
        isRecordingWebcam = false
        webcamWriter.cancelAndDelete()
    }

    // MARK: - Live AVCaptureSession Mic VU Meter (bound explicitly to `selectedMicrophoneId`)

    /// Pure RMS/peak dBFS-to-`[0, 1]` meter mapping (`[-54, -4] dBFS`) shared by the live
    /// HUD Device Settings and Record-tab 12-segment microphone equalizers.
    public nonisolated static func normalizedMeterLevel(fromFloatSamples samples: [Float]) -> Float {
        guard !samples.isEmpty else { return 0.0 }
        var sumSq: Float = 0.0
        var peak: Float = 0.0
        for s in samples {
            let a = abs(s)
            if a > peak { peak = a }
            sumSq += s * s
        }
        let rms = sqrt(sumSq / Float(samples.count))
        let effective = max(rms, peak * 0.35)
        let db = 20.0 * log10(max(effective, 1e-6))
        return max(0.0, min(1.0, (db + 54.0) / 50.0))
    }

    nonisolated static func normalizedMeterLevel(from sampleBuffer: CMSampleBuffer) -> Float? {
        guard let fmtDesc = CMSampleBufferGetFormatDescription(sampleBuffer),
              let asbdPtr = CMAudioFormatDescriptionGetStreamBasicDescription(fmtDesc) else {
            return nil
        }
        let asbd = asbdPtr.pointee
        var neededSize = 0
        var status = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            sampleBuffer,
            bufferListSizeNeededOut: &neededSize,
            bufferListOut: nil,
            bufferListSize: 0,
            blockBufferAllocator: nil,
            blockBufferMemoryAllocator: nil,
            flags: 0,
            blockBufferOut: nil
        )
        guard status == noErr, neededSize > 0 else { return nil }
        let rawBufferList = UnsafeMutableRawPointer.allocate(
            byteCount: neededSize,
            alignment: MemoryLayout<AudioBufferList>.alignment
        )
        defer { rawBufferList.deallocate() }
        let audioBufferListPtr = rawBufferList.bindMemory(to: AudioBufferList.self, capacity: 1)
        var blockBuffer: CMBlockBuffer?
        status = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            sampleBuffer,
            bufferListSizeNeededOut: nil,
            bufferListOut: audioBufferListPtr,
            bufferListSize: neededSize,
            blockBufferAllocator: nil,
            blockBufferMemoryAllocator: nil,
            flags: kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment,
            blockBufferOut: &blockBuffer
        )
        guard status == noErr else { return nil }

        let buffers = UnsafeMutableAudioBufferListPointer(audioBufferListPtr)
        let isFloat = (asbd.mFormatFlags & kAudioFormatFlagIsFloat) != 0
        let bits = asbd.mBitsPerChannel

        var sumSq: Double = 0.0
        var peak: Double = 0.0
        var sampleCount: Int = 0

        for audioBuffer in buffers {
            guard let data = audioBuffer.mData, audioBuffer.mDataByteSize > 0 else { continue }
            let byteCount = Int(audioBuffer.mDataByteSize)
            if isFloat && bits == 32 {
                let count = byteCount / MemoryLayout<Float>.stride
                let ptr = data.assumingMemoryBound(to: Float.self)
                for i in 0..<count {
                    let s = Double(ptr[i])
                    if s.isFinite {
                        let a = abs(s)
                        if a > peak { peak = a }
                        sumSq += s * s
                        sampleCount += 1
                    }
                }
            } else if !isFloat && bits == 16 {
                let count = byteCount / MemoryLayout<Int16>.stride
                let ptr = data.assumingMemoryBound(to: Int16.self)
                for i in 0..<count {
                    let s = Double(ptr[i]) / 32768.0
                    let a = abs(s)
                    if a > peak { peak = a }
                    sumSq += s * s
                    sampleCount += 1
                }
            } else if !isFloat && bits == 32 {
                let count = byteCount / MemoryLayout<Int32>.stride
                let ptr = data.assumingMemoryBound(to: Int32.self)
                for i in 0..<count {
                    let s = Double(ptr[i]) / 2_147_483_648.0
                    let a = abs(s)
                    if a > peak { peak = a }
                    sumSq += s * s
                    sampleCount += 1
                }
            }
        }
        guard sampleCount > 0 else { return nil }
        let rms = sqrt(sumSq / Double(sampleCount))
        let effective = max(rms, peak * 0.35)
        let db = 20.0 * log10(max(effective, 1e-6))
        return Float(max(0.0, min(1.0, (db + 54.0) / 50.0)))
    }

    public func startMicLevelMetering() {
        guard !isMeteringMic else { return }
        let auth = AVCaptureDevice.authorizationStatus(for: .audio)
        micAccessDenied = auth == .denied || auth == .restricted
        switch auth {
        case .denied, .restricted:
            micInputLevel = 0.0
            return
        case .notDetermined:
            isMeteringMic = true
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.micAccessDenied = !granted
                    guard granted, self.isMeteringMic else {
                        self.isMeteringMic = false
                        self.micInputLevel = 0.0
                        return
                    }
                    self.launchMicMeterSession(micID: self.selectedMicrophoneId)
                }
            }
            return
        case .authorized:
            isMeteringMic = true
            launchMicMeterSession(micID: selectedMicrophoneId)
        @unknown default:
            return
        }
    }

    public func restartMicLevelMetering() {
        guard isMeteringMic else {
            if AVCaptureDevice.authorizationStatus(for: .audio) == .authorized {
                startMicLevelMetering()
            }
            return
        }
        micInputLevel = 0.0
        launchMicMeterSession(micID: selectedMicrophoneId)
    }

    private func launchMicMeterSession(micID: String?) {
        micMeterQueue.async { [weak self] in
            guard let self else { return }
            self.configureMicMeterSessionLocked(micID: micID)
            if !self.micMeterSession.inputs.isEmpty {
                if !self.micMeterSession.isRunning {
                    self.micMeterSession.startRunning()
                }
            } else {
                if self.micMeterSession.isRunning {
                    self.micMeterSession.stopRunning()
                }
                Task { @MainActor [weak self] in
                    self?.micInputLevel = 0.0
                }
            }
        }
    }

    private nonisolated func configureMicMeterSessionLocked(micID: String?) {
        micMeterSession.beginConfiguration()
        for input in micMeterSession.inputs {
            micMeterSession.removeInput(input)
        }

        let resolvedMic: AVCaptureDevice? = {
            if let micID, let explicit = AVCaptureDevice(uniqueID: micID) {
                return explicit
            }
            if let def = AVCaptureDevice.default(for: .audio) {
                return def
            }
            let audioTypes: [AVCaptureDevice.DeviceType]
            if #available(macOS 14.0, *) {
                audioTypes = [.microphone, .external]
            } else {
                audioTypes = [.builtInMicrophone, .externalUnknown]
            }
            return AVCaptureDevice.DiscoverySession(
                deviceTypes: audioTypes,
                mediaType: .audio,
                position: .unspecified
            ).devices.first
        }()

        if let mic = resolvedMic,
           let input = try? AVCaptureDeviceInput(device: mic),
           micMeterSession.canAddInput(input) {
            micMeterSession.addInput(input)
        }

        if micAudioOutput == nil {
            let output = AVCaptureAudioDataOutput()
            output.audioSettings = nil
            output.setSampleBufferDelegate(self, queue: micMeterQueue)
            if micMeterSession.canAddOutput(output) {
                micMeterSession.addOutput(output)
                micAudioOutput = output
            }
        }
        micMeterSession.commitConfiguration()
    }

    public func stopMicLevelMetering() {
        guard isMeteringMic else { return }
        isMeteringMic = false
        micInputLevel = 0.0
        micMeterQueue.async { [weak self] in
            guard let self else { return }
            if self.micMeterSession.isRunning {
                self.micMeterSession.stopRunning()
            }
            self.micMeterSession.beginConfiguration()
            for input in self.micMeterSession.inputs {
                self.micMeterSession.removeInput(input)
            }
            self.micMeterSession.commitConfiguration()
        }
    }
}

extension WebcamCaptureManager: AVCaptureVideoDataOutputSampleBufferDelegate, AVCaptureAudioDataOutputSampleBufferDelegate {
    public nonisolated func captureOutput(
        _ output: AVCaptureOutput,
        didOutput sampleBuffer: CMSampleBuffer,
        from connection: AVCaptureConnection
    ) {
        if output === micAudioOutput {
            if let level = Self.normalizedMeterLevel(from: sampleBuffer) {
                Task { @MainActor [weak self] in
                    guard let self, self.isMeteringMic else { return }
                    if level >= self.micInputLevel {
                        self.micInputLevel = level
                    } else {
                        self.micInputLevel = max(level, self.micInputLevel * 0.72 + level * 0.28)
                    }
                }
            }
            return
        }
        webcamWriter.append(sampleBuffer: sampleBuffer)
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        Task { @MainActor [weak self] in
            self?.latestPixelBuffer = pixelBuffer
            self?.onVideoSampleBuffer?(pixelBuffer, pts)
        }
    }
}

final class WebcamFileWriter: @unchecked Sendable {
    private let lock = NSLock()
    private var writer: AVAssetWriter?
    private var input: AVAssetWriterInput?
    private var maxSize = (width: 0, height: 0)
    private var outputURL: URL?
    private var startedSession = false
    private var paused = false
    private var pauseStartedAt: CMTime?
    private var totalPausedDuration: CMTime = .zero
    private var lastAppendedPTS: CMTime?

    /// The size to record: what the camera delivers, reduced to the chosen quality, never enlarged.
    static func outputSize(width: Int, height: Int, maxWidth: Int, maxHeight: Int) -> (width: Int, height: Int) {
        let long = Double(max(width, height)), short = Double(min(width, height))
        let scale = min(1, Double(maxWidth) / long, Double(maxHeight) / short)
        let even = { (side: Int) in max(2, Int((Double(side) * scale / 2).rounded(.down)) * 2) }
        return (even(width), even(height))
    }

    func start(outputURL: URL, maxWidth: Int, maxHeight: Int) throws {
        try? FileManager.default.removeItem(at: outputURL)
        let w = try AVAssetWriter(outputURL: outputURL, fileType: .mp4)
        lock.lock()
        self.writer = w
        self.input = nil
        self.maxSize = (maxWidth, maxHeight)
        self.outputURL = outputURL
        self.startedSession = false
        self.paused = false
        self.pauseStartedAt = nil
        self.totalPausedDuration = .zero
        self.lastAppendedPTS = nil
        lock.unlock()
    }

    /// The first image tells the size the camera really delivers.
    private func openInput(for sampleBuffer: CMSampleBuffer, in w: AVAssetWriter) -> AVAssetWriterInput? {
        guard w.status == .unknown, let image = CMSampleBufferGetImageBuffer(sampleBuffer) else { return nil }
        let size = Self.outputSize(
            width: CVPixelBufferGetWidth(image), height: CVPixelBufferGetHeight(image),
            maxWidth: maxSize.width, maxHeight: maxSize.height
        )
        let settings: [String: Any] = [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: size.width,
            AVVideoHeightKey: size.height,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: 4_000_000,
                AVVideoExpectedSourceFrameRateKey: 30,
            ],
        ]
        let vIn = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
        vIn.expectsMediaDataInRealTime = true
        guard w.canAdd(vIn) else { return nil }
        w.add(vIn)
        guard w.startWriting() else {
            logCaptureWarning("Webcam writer failed: \(w.error?.localizedDescription ?? "unknown")")
            return nil
        }
        return vIn
    }

    func setPaused(_ shouldPause: Bool) {
        let now = CMClockGetTime(CMClockGetHostTimeClock())
        lock.lock()
        if shouldPause {
            if !paused {
                paused = true
                pauseStartedAt = now
            }
        } else if paused {
            if let started = pauseStartedAt, now.isValid, now.isNumeric, started.isValid, started.isNumeric {
                let delta = CMTimeSubtract(now, started)
                if CMTimeCompare(delta, .zero) > 0 {
                    totalPausedDuration = CMTimeAdd(totalPausedDuration, delta)
                }
            }
            paused = false
            pauseStartedAt = nil
        }
        lock.unlock()
    }

    private func retimedSampleBuffer(_ sampleBuffer: CMSampleBuffer, offset: CMTime) -> CMSampleBuffer? {
        guard offset.isValid, offset.isNumeric, CMTimeCompare(offset, .zero) > 0 else {
            return sampleBuffer
        }
        var count: CMItemCount = 0
        guard CMSampleBufferGetSampleTimingInfoArray(
            sampleBuffer,
            entryCount: 0,
            arrayToFill: nil,
            entriesNeededOut: &count
        ) == noErr, count > 0 else {
            return nil
        }
        var timings = Array(repeating: CMSampleTimingInfo(), count: count)
        guard CMSampleBufferGetSampleTimingInfoArray(
            sampleBuffer,
            entryCount: count,
            arrayToFill: &timings,
            entriesNeededOut: &count
        ) == noErr else {
            return nil
        }
        for idx in 0..<timings.count {
            if timings[idx].presentationTimeStamp.isValid && timings[idx].presentationTimeStamp.isNumeric {
                timings[idx].presentationTimeStamp = CMTimeSubtract(timings[idx].presentationTimeStamp, offset)
            }
            if timings[idx].decodeTimeStamp.isValid && timings[idx].decodeTimeStamp.isNumeric {
                timings[idx].decodeTimeStamp = CMTimeSubtract(timings[idx].decodeTimeStamp, offset)
            }
        }
        var copy: CMSampleBuffer?
        let status = CMSampleBufferCreateCopyWithNewTiming(
            allocator: kCFAllocatorDefault,
            sampleBuffer: sampleBuffer,
            sampleTimingEntryCount: timings.count,
            sampleTimingArray: &timings,
            sampleBufferOut: &copy
        )
        return status == noErr ? copy : nil
    }

    func append(sampleBuffer: CMSampleBuffer) {
        guard sampleBuffer.isValid else { return }
        lock.lock()
        guard !paused, let writer, let input = input ?? openInput(for: sampleBuffer, in: writer) else {
            lock.unlock()
            return
        }
        self.input = input
        let pauseOffset = totalPausedDuration
        guard let adjusted = retimedSampleBuffer(sampleBuffer, offset: pauseOffset) else {
            lock.unlock()
            return
        }
        let pts = CMSampleBufferGetPresentationTimeStamp(adjusted)
        guard pts.isValid, pts.isNumeric else {
            lock.unlock()
            return
        }
        if let prev = lastAppendedPTS, CMTimeCompare(pts, prev) <= 0 {
            lock.unlock()
            return
        }
        if !startedSession {
            writer.startSession(atSourceTime: pts)
            startedSession = true
        }
        lastAppendedPTS = pts
        lock.unlock()
        if input.isReadyForMoreMediaData {
            input.append(adjusted)
        }
    }

    func finish(on queue: DispatchQueue) async -> URL? {
        lock.lock()
        let w = writer
        let vIn = input
        let url = outputURL
        let hadFrames = startedSession
        writer = nil
        input = nil
        outputURL = nil
        startedSession = false
        paused = false
        pauseStartedAt = nil
        totalPausedDuration = .zero
        lastAppendedPTS = nil
        lock.unlock()

        guard let w, let url else { return nil }
        if !hadFrames {
            if w.status == .writing { w.cancelWriting() }
            try? FileManager.default.removeItem(at: url)
            return nil
        }
        await withCheckedContinuation { continuation in
            queue.async {
                vIn?.markAsFinished()
                w.finishWriting {
                    continuation.resume()
                }
            }
        }
        return FileManager.default.fileExists(atPath: url.path) ? url : nil
    }

    func cancelAndDelete() {
        lock.lock()
        let w = writer
        let url = outputURL
        writer = nil
        input = nil
        outputURL = nil
        startedSession = false
        paused = false
        lock.unlock()
        if w?.status == .writing { w?.cancelWriting() }
        if let url {
            try? FileManager.default.removeItem(at: url)
        }
    }
}

private final class CameraPreviewHostView: NSView {
    let previewLayer: AVCaptureVideoPreviewLayer
    var mirrored: Bool = true {
        didSet { applyMirroring() }
    }
    var cornerRadius: CGFloat? {
        didSet { applyCornerMask() }
    }
    var isCircle: Bool = false {
        didSet { applyCornerMask() }
    }

    init(session: AVCaptureSession, mirrored: Bool, cornerRadius: CGFloat? = nil, isCircle: Bool = false) {
        self.previewLayer = AVCaptureVideoPreviewLayer(session: session)
        self.mirrored = mirrored
        self.cornerRadius = cornerRadius
        self.isCircle = isCircle
        super.init(frame: .zero)
        wantsLayer = true
        previewLayer.videoGravity = .resizeAspectFill
        layer = previewLayer
        applyCornerMask()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        previewLayer.frame = bounds
        applyCornerMask()
        CATransaction.commit()
        applyMirroring()
    }

    func applyCornerMask() {
        let resolvedRadius: CGFloat
        if isCircle {
            resolvedRadius = min(bounds.width, bounds.height) * 0.5
        } else {
            resolvedRadius = cornerRadius ?? 0
        }
        previewLayer.cornerRadius = resolvedRadius
        previewLayer.cornerCurve = isCircle ? .circular : .continuous
        previewLayer.masksToBounds = resolvedRadius > 0
    }

    func applyMirroring() {
        if let connection = previewLayer.connection, connection.isVideoMirroringSupported {
            connection.automaticallyAdjustsVideoMirroring = false
            connection.isVideoMirrored = mirrored
        }
    }
}

public struct CameraPreviewLayerView: NSViewRepresentable {
    public let session: AVCaptureSession
    public let mirrored: Bool
    public let cornerRadius: CGFloat?
    public let isCircle: Bool

    public init(
        session: AVCaptureSession,
        mirrored: Bool = true,
        cornerRadius: CGFloat? = nil,
        isCircle: Bool = false
    ) {
        self.session = session
        self.mirrored = mirrored
        self.cornerRadius = cornerRadius
        self.isCircle = isCircle
    }

    public func makeNSView(context: Context) -> NSView {
        CameraPreviewHostView(
            session: session,
            mirrored: mirrored,
            cornerRadius: cornerRadius,
            isCircle: isCircle
        )
    }

    public func updateNSView(_ nsView: NSView, context: Context) {
        guard let host = nsView as? CameraPreviewHostView else { return }
        if host.previewLayer.session !== session {
            host.previewLayer.session = session
        }
        host.mirrored = mirrored
        host.cornerRadius = cornerRadius
        host.isCircle = isCircle
        host.needsLayout = true
        host.applyCornerMask()
        host.applyMirroring()
    }
}

import AVFAudio
import AVFoundation
import CoreMedia
import Foundation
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
    public static let shared = WebcamCaptureManager()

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
    @Published public var selectedMicrophoneId: String?
    @Published public var qualityPreset: CameraQualityPreset = .p2160 {
        didSet {
            if isRunning && oldValue != qualityPreset {
                restartPreview()
            }
        }
    }
    @Published public private(set) var isRunning: Bool = false
    @Published public private(set) var isRecordingWebcam: Bool = false
    @Published public private(set) var micInputLevel: Float = 0.0
    @Published public var lastError: String?
    public private(set) var latestPixelBuffer: CVPixelBuffer?

    public nonisolated let captureSession = AVCaptureSession()
    private nonisolated(unsafe) var videoOutput: AVCaptureVideoDataOutput?
    private let sessionQueue = DispatchQueue(label: "com.getopenscreen.webcam.session")
    private let webcamWriter = WebcamFileWriter()

    // Live CoreAudio / AVAudioEngine microphone VU meter
    private var meterEngine: AVAudioEngine?
    private var isMeteringMic: Bool = false

    public var onVideoSampleBuffer: ((CVPixelBuffer, CMTime) -> Void)?

    public override init() {
        super.init()
        refreshDevices()
    }

    public func refreshDevices() {
        let videoTypes: [AVCaptureDevice.DeviceType]
        let audioTypes: [AVCaptureDevice.DeviceType]
        if #available(macOS 14.0, *) {
            videoTypes = [.builtInWideAngleCamera, .external]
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
        if captureSession.canSetSessionPreset(preset) {
            captureSession.sessionPreset = preset
        } else if captureSession.canSetSessionPreset(.hd1920x1080) {
            captureSession.sessionPreset = .hd1920x1080
        } else {
            captureSession.sessionPreset = .hd1280x720
        }

        for input in captureSession.inputs {
            captureSession.removeInput(input)
        }

        if let device = (camID.flatMap { AVCaptureDevice(uniqueID: $0) }) ?? AVCaptureDevice.default(for: .video),
           let input = try? AVCaptureDeviceInput(device: device),
           captureSession.canAddInput(input) {
            captureSession.addInput(input)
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
            try webcamWriter.start(outputURL: url, width: dims.width, height: dims.height)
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

    // MARK: - Live CoreAudio / AVAudioEngine Mic VU Meter

    public func startMicLevelMetering() {
        guard !isMeteringMic else { return }
        guard AVCaptureDevice.authorizationStatus(for: .audio) != .denied else { return }
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.channelCount > 0, format.sampleRate > 0 else { return }
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self] buffer, _ in
            guard let ch = buffer.floatChannelData?[0] else { return }
            let count = Int(buffer.frameLength)
            guard count > 0 else { return }
            var sumSq: Float = 0
            for i in 0..<count {
                let s = ch[i]
                sumSq += s * s
            }
            let rms = sqrt(sumSq / Float(count))
            // Map RMS dBFS [-54, -4] -> [0.0, 1.0] for 12-segment VU bar
            let db = 20.0 * log10(max(rms, 1e-6))
            let normalized = max(0.0, min(1.0, (db + 54.0) / 50.0))
            Task { @MainActor [weak self] in
                self?.micInputLevel = normalized
            }
        }
        do {
            try engine.start()
            meterEngine = engine
            isMeteringMic = true
        } catch {
            input.removeTap(onBus: 0)
            isMeteringMic = false
        }
    }

    public func stopMicLevelMetering() {
        guard isMeteringMic else { return }
        meterEngine?.inputNode.removeTap(onBus: 0)
        meterEngine?.stop()
        meterEngine = nil
        isMeteringMic = false
        micInputLevel = 0.0
    }
}

extension WebcamCaptureManager: AVCaptureVideoDataOutputSampleBufferDelegate {
    public nonisolated func captureOutput(
        _ output: AVCaptureOutput,
        didOutput sampleBuffer: CMSampleBuffer,
        from connection: AVCaptureConnection
    ) {
        webcamWriter.append(sampleBuffer: sampleBuffer)
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        Task { @MainActor [weak self] in
            self?.latestPixelBuffer = pixelBuffer
            self?.onVideoSampleBuffer?(pixelBuffer, pts)
        }
    }
}

private final class WebcamFileWriter: @unchecked Sendable {
    private let lock = NSLock()
    private var writer: AVAssetWriter?
    private var input: AVAssetWriterInput?
    private var outputURL: URL?
    private var startedSession = false
    private var paused = false

    func start(outputURL: URL, width: Int, height: Int) throws {
        try? FileManager.default.removeItem(at: outputURL)
        let w = try AVAssetWriter(outputURL: outputURL, fileType: .mp4)
        let settings: [String: Any] = [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: 4_000_000,
                AVVideoExpectedSourceFrameRateKey: 30,
            ],
        ]
        let vIn = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
        vIn.expectsMediaDataInRealTime = true
        if w.canAdd(vIn) {
            w.add(vIn)
        }
        w.startWriting()
        lock.lock()
        self.writer = w
        self.input = vIn
        self.outputURL = outputURL
        self.startedSession = false
        self.paused = false
        lock.unlock()
    }

    func setPaused(_ p: Bool) {
        lock.lock()
        paused = p
        lock.unlock()
    }

    func append(sampleBuffer: CMSampleBuffer) {
        guard sampleBuffer.isValid else { return }
        lock.lock()
        guard !paused, let writer, let input else {
            lock.unlock()
            return
        }
        if !startedSession {
            let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
            writer.startSession(atSourceTime: pts)
            startedSession = true
        }
        lock.unlock()
        if input.isReadyForMoreMediaData {
            input.append(sampleBuffer)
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
        lock.unlock()

        guard let w, let url else { return nil }
        if !hadFrames {
            w.cancelWriting()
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
        w?.cancelWriting()
        if let url {
            try? FileManager.default.removeItem(at: url)
        }
    }
}

public struct CameraPreviewLayerView: NSViewRepresentable {
    public let session: AVCaptureSession
    public let mirrored: Bool

    public init(session: AVCaptureSession, mirrored: Bool = true) {
        self.session = session
        self.mirrored = mirrored
    }

    public func makeNSView(context: Context) -> NSView {
        let view = NSView(frame: .zero)
        view.wantsLayer = true
        let previewLayer = AVCaptureVideoPreviewLayer(session: session)
        previewLayer.videoGravity = .resizeAspectFill
        previewLayer.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        view.layer = previewLayer
        return view
    }

    public func updateNSView(_ nsView: NSView, context: Context) {
        guard let layer = nsView.layer as? AVCaptureVideoPreviewLayer else { return }
        layer.frame = nsView.bounds
        if let connection = layer.connection, connection.isVideoMirroringSupported {
            connection.automaticallyAdjustsVideoMirroring = false
            connection.isVideoMirrored = mirrored
        }
    }
}

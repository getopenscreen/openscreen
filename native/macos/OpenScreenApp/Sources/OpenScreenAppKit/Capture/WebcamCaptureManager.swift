import AVFoundation
import CoreMedia
import Foundation
import SwiftUI

public struct CaptureDeviceDescriptor: Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let isDefault: Bool
}

@MainActor
public final class WebcamCaptureManager: NSObject, ObservableObject {
    public static let shared = WebcamCaptureManager()

    @Published public private(set) var cameras: [CaptureDeviceDescriptor] = []
    @Published public private(set) var microphones: [CaptureDeviceDescriptor] = []
    @Published public var selectedCameraId: String?
    @Published public var selectedMicrophoneId: String?
    @Published public private(set) var isRunning: Bool = false
    @Published public private(set) var micInputLevel: Float = 0.0
    @Published public var lastError: String?
    public private(set) var latestPixelBuffer: CVPixelBuffer?

    public nonisolated let captureSession = AVCaptureSession()
    private nonisolated(unsafe) var videoOutput: AVCaptureVideoDataOutput?
    private nonisolated(unsafe) var audioOutput: AVCaptureAudioDataOutput?
    private let sessionQueue = DispatchQueue(label: "com.getopenscreen.webcam.session")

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
        microphones = micDiscovery.devices.map {
            CaptureDeviceDescriptor(id: $0.uniqueID, name: $0.localizedName, isDefault: $0.uniqueID == defaultMic)
        }
        if selectedMicrophoneId == nil {
            selectedMicrophoneId = defaultMic ?? microphones.first?.id
        }
    }

    public func startPreview() {
        guard !isRunning else { return }
        let camID = selectedCameraId
        sessionQueue.async { [weak self] in
            guard let self else { return }
            self.captureSession.beginConfiguration()
            self.captureSession.sessionPreset = .hd1280x720

            for input in self.captureSession.inputs {
                self.captureSession.removeInput(input)
            }

            if let device = (camID.flatMap { AVCaptureDevice(uniqueID: $0) }) ?? AVCaptureDevice.default(for: .video),
               let input = try? AVCaptureDeviceInput(device: device),
               self.captureSession.canAddInput(input) {
                self.captureSession.addInput(input)
            }

            if self.videoOutput == nil {
                let output = AVCaptureVideoDataOutput()
                output.videoSettings = [
                    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
                ]
                output.alwaysDiscardsLateVideoFrames = true
                output.setSampleBufferDelegate(self, queue: self.sessionQueue)
                if self.captureSession.canAddOutput(output) {
                    self.captureSession.addOutput(output)
                    self.videoOutput = output
                }
            }

            self.captureSession.commitConfiguration()
            self.captureSession.startRunning()
            Task { @MainActor [weak self] in
                self?.isRunning = self?.captureSession.isRunning ?? false
            }
        }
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
}

extension WebcamCaptureManager: AVCaptureVideoDataOutputSampleBufferDelegate {
    public nonisolated func captureOutput(
        _ output: AVCaptureOutput,
        didOutput sampleBuffer: CMSampleBuffer,
        from connection: AVCaptureConnection
    ) {
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        Task { @MainActor [weak self] in
            self?.latestPixelBuffer = pixelBuffer
            self?.onVideoSampleBuffer?(pixelBuffer, pts)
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

import AppKit
import AVFoundation
import CoreMedia
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers

/// Dedicated background AVAssetWriter pipeline for the inline 10-second presenter capture.
/// Uses AVCaptureVideoDataOutput + AVCaptureAudioDataOutput instead of AVCaptureMovieFileOutput
/// so attaching/detaching SwiftUI's live `CameraPreviewLayerView` never mutates the recording graph
/// or aborts with `AVError.sessionConfigurationChanged` ("Recording Stopped").
private final class PresenterSampleWriter: NSObject, @unchecked Sendable,
    AVCaptureVideoDataOutputSampleBufferDelegate,
    AVCaptureAudioDataOutputSampleBufferDelegate
{
    let queue = DispatchQueue(label: "com.getopenscreen.presenter.capture", qos: .userInitiated)
    private let outputURL: URL
    private let targetSeconds: Double
    private let onProgress: @Sendable (Double) -> Void
    private let onFinished: @Sendable (Result<URL, Error>) -> Void

    private var writer: AVAssetWriter?
    private var videoInput: AVAssetWriterInput?
    private var pixelBufferAdaptor: AVAssetWriterInputPixelBufferAdaptor?
    private var audioInput: AVAssetWriterInput?
    private var startedSession = false
    private var sessionStartUptime: TimeInterval?
    private var lastVideoPTS: CMTime = .invalid
    private var audioSamplesAppended: Int64?
    private var finished = false
    private var cancelled = false

    init(
        outputURL: URL,
        targetSeconds: Double,
        onProgress: @escaping @Sendable (Double) -> Void,
        onFinished: @escaping @Sendable (Result<URL, Error>) -> Void
    ) {
        self.outputURL = outputURL
        self.targetSeconds = max(2.5, targetSeconds)
        self.onProgress = onProgress
        self.onFinished = onFinished
    }

    func stopAndFinish() {
        queue.async { [weak self] in
            self?.finishOnQueue(cancelled: false)
        }
    }

    func cancelAndAbort() {
        queue.async { [weak self] in
            self?.finishOnQueue(cancelled: true)
        }
    }

    func captureOutput(
        _ output: AVCaptureOutput,
        didOutput sampleBuffer: CMSampleBuffer,
        from connection: AVCaptureConnection
    ) {
        guard !finished, !cancelled, CMSampleBufferDataIsReady(sampleBuffer) else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        guard pts.isValid, !pts.isIndefinite else { return }

        let isVideo = output is AVCaptureVideoDataOutput
        let nowUptime = ProcessInfo.processInfo.systemUptime

        if !startedSession {
            guard isVideo, let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else {
                return
            }
            let rawW = CVPixelBufferGetWidth(pixelBuffer)
            let rawH = CVPixelBufferGetHeight(pixelBuffer)
            let (encW, encH) = Self.scaledEvenDimensions(width: rawW, height: rawH, maxWidth: 1280, maxHeight: 720)
            do {
                try FileManager.default.createDirectory(
                    at: outputURL.deletingLastPathComponent(),
                    withIntermediateDirectories: true
                )
                try? FileManager.default.removeItem(at: outputURL)
                let assetWriter = try AVAssetWriter(outputURL: outputURL, fileType: .mov)
                assetWriter.movieTimeScale = 600

                let vSettings: [String: Any] = [
                    AVVideoCodecKey: AVVideoCodecType.h264,
                    AVVideoWidthKey: encW,
                    AVVideoHeightKey: encH,
                    AVVideoCompressionPropertiesKey: [
                        AVVideoAverageBitRateKey: 5_000_000,
                        AVVideoExpectedSourceFrameRateKey: 30,
                    ],
                ]
                let vIn = AVAssetWriterInput(mediaType: .video, outputSettings: vSettings)
                vIn.expectsMediaDataInRealTime = true
                let adaptor = AVAssetWriterInputPixelBufferAdaptor(
                    assetWriterInput: vIn,
                    sourcePixelBufferAttributes: [
                        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
                    ]
                )
                guard assetWriter.canAdd(vIn) else {
                    throw NSError(
                        domain: "PresenterCapture",
                        code: 10,
                        userInfo: [NSLocalizedDescriptionKey: "Could not configure video encoder for reference capture."]
                    )
                }
                assetWriter.add(vIn)

                let aSettings: [String: Any] = [
                    AVFormatIDKey: kAudioFormatLinearPCM,
                    AVSampleRateKey: 48_000,
                    AVNumberOfChannelsKey: 1,
                    AVLinearPCMBitDepthKey: 16,
                    AVLinearPCMIsFloatKey: false,
                    AVLinearPCMIsBigEndianKey: false,
                    AVLinearPCMIsNonInterleaved: false,
                ]
                let aIn = AVAssetWriterInput(mediaType: .audio, outputSettings: aSettings)
                aIn.expectsMediaDataInRealTime = true
                if assetWriter.canAdd(aIn) {
                    assetWriter.add(aIn)
                }

                guard assetWriter.startWriting() else {
                    throw assetWriter.error ?? NSError(
                        domain: "PresenterCapture",
                        code: 11,
                        userInfo: [NSLocalizedDescriptionKey: "Failed to start reference capture writer."]
                    )
                }
                assetWriter.startSession(atSourceTime: .zero)
                self.writer = assetWriter
                self.videoInput = vIn
                self.pixelBufferAdaptor = adaptor
                self.audioInput = assetWriter.inputs.contains(aIn) ? aIn : nil
                self.sessionStartUptime = nowUptime
                self.lastVideoPTS = .invalid
                self.audioSamplesAppended = nil
                self.startedSession = true
            } catch {
                finished = true
                onFinished(.failure(error))
                return
            }
        }

        guard let writer, writer.status == .writing else {
            if let err = writer?.error, !finished {
                finished = true
                onFinished(.failure(err))
            }
            return
        }

        guard let startUptime = sessionStartUptime else { return }
        let elapsed = max(0.0, nowUptime - startUptime)

        if isVideo {
            if let vIn = videoInput,
               let adaptor = pixelBufferAdaptor,
               vIn.isReadyForMoreMediaData,
               let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer)
            {
                var framePTS = CMTime(seconds: elapsed, preferredTimescale: 600)
                if lastVideoPTS.isValid, CMTimeCompare(framePTS, lastVideoPTS) <= 0 {
                    framePTS = CMTimeAdd(lastVideoPTS, CMTime(value: 1, timescale: 600))
                }
                if adaptor.append(pixelBuffer, withPresentationTime: framePTS) {
                    lastVideoPTS = framePTS
                }
            }
            onProgress(elapsed)
            if elapsed >= targetSeconds {
                finishOnQueue(cancelled: false)
            }
        } else {
            let numSamples = CMSampleBufferGetNumSamples(sampleBuffer)
            guard numSamples > 0,
                  let aIn = audioInput,
                  aIn.isReadyForMoreMediaData
            else {
                return
            }
            let startSample: Int64
            if let existing = audioSamplesAppended {
                startSample = existing
            } else {
                startSample = Int64((elapsed * 48_000.0).rounded())
            }
            if let retimed = Self.retimeAudioSampleBuffer(sampleBuffer, startSample: startSample, sampleRate: 48_000) {
                if aIn.append(retimed) {
                    audioSamplesAppended = startSample + Int64(numSamples)
                }
            }
        }
    }

    private static func retimeAudioSampleBuffer(
        _ sampleBuffer: CMSampleBuffer,
        startSample: Int64,
        sampleRate: Int32
    ) -> CMSampleBuffer? {
        var timing = CMSampleTimingInfo(
            duration: CMTime(value: 1, timescale: sampleRate),
            presentationTimeStamp: CMTime(value: startSample, timescale: sampleRate),
            decodeTimeStamp: .invalid
        )
        var copy: CMSampleBuffer?
        let status = CMSampleBufferCreateCopyWithNewTiming(
            allocator: kCFAllocatorDefault,
            sampleBuffer: sampleBuffer,
            sampleTimingEntryCount: 1,
            sampleTimingArray: &timing,
            sampleBufferOut: &copy
        )
        return status == noErr ? copy : nil
    }

    private func finishOnQueue(cancelled: Bool) {
        guard !finished else { return }
        self.finished = true
        self.cancelled = cancelled

        guard let writer else {
            if !cancelled {
                onFinished(.failure(NSError(
                    domain: "PresenterCapture",
                    code: 12,
                    userInfo: [NSLocalizedDescriptionKey: "No video frames received from camera."]
                )))
            }
            return
        }

        if cancelled || writer.status != .writing {
            writer.cancelWriting()
            try? FileManager.default.removeItem(at: outputURL)
            if !cancelled {
                let err = writer.error ?? NSError(
                    domain: "PresenterCapture",
                    code: 13,
                    userInfo: [NSLocalizedDescriptionKey: "Reference recording stopped unexpectedly."]
                )
                onFinished(.failure(err))
            }
            return
        }

        videoInput?.markAsFinished()
        audioInput?.markAsFinished()
        let dest = outputURL
        let callback = onFinished
        writer.finishWriting {
            if writer.status == .completed {
                callback(.success(dest))
            } else {
                let err = writer.error ?? NSError(
                    domain: "PresenterCapture",
                    code: 14,
                    userInfo: [NSLocalizedDescriptionKey: "Failed to finalize reference video."]
                )
                callback(.failure(err))
            }
        }
    }

    private static func scaledEvenDimensions(width: Int, height: Int, maxWidth: Int, maxHeight: Int) -> (Int, Int) {
        let w = max(2, width)
        let h = max(2, height)
        let scale = min(1.0, min(Double(maxWidth) / Double(w), Double(maxHeight) / Double(h)))
        let sw = max(2, (Int((Double(w) * scale).rounded()) / 2) * 2)
        let sh = max(2, (Int((Double(h) * scale).rounded()) / 2) * 2)
        return (sw, sh)
    }
}

/// Lightweight NSView host that mounts a pre-bound `AVCaptureVideoPreviewLayer` without ever
/// mutating `AVCaptureSession` from the main thread while `startRunning()` executes in background.
private final class PreboundPreviewHostView: NSView {
    private weak var hostedLayer: AVCaptureVideoPreviewLayer?
    var mirrored: Bool = true {
        didSet { layoutHostedLayer() }
    }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.masksToBounds = true
        layer?.backgroundColor = NSColor.black.cgColor
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func attach(_ previewLayer: AVCaptureVideoPreviewLayer) {
        guard hostedLayer !== previewLayer else {
            layoutHostedLayer()
            return
        }
        hostedLayer?.removeFromSuperlayer()
        previewLayer.removeFromSuperlayer()
        previewLayer.videoGravity = .resizeAspectFill
        layer?.addSublayer(previewLayer)
        hostedLayer = previewLayer
        layoutHostedLayer()
    }

    override func layout() {
        super.layout()
        layoutHostedLayer()
    }

    private func layoutHostedLayer() {
        guard let hostedLayer else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        hostedLayer.transform = CATransform3DIdentity
        hostedLayer.frame = bounds
        if mirrored {
            hostedLayer.transform = CATransform3DMakeScale(-1, 1, 1)
        }
        CATransaction.commit()
    }
}

private struct PreboundPreviewLayerView: NSViewRepresentable {
    let previewLayer: AVCaptureVideoPreviewLayer
    var mirrored: Bool = true
    var cornerRadius: CGFloat = 10

    func makeNSView(context: Context) -> PreboundPreviewHostView {
        let view = PreboundPreviewHostView(frame: .zero)
        view.layer?.cornerRadius = cornerRadius
        view.mirrored = mirrored
        view.attach(previewLayer)
        return view
    }

    func updateNSView(_ nsView: PreboundPreviewHostView, context: Context) {
        nsView.layer?.cornerRadius = cornerRadius
        nsView.mirrored = mirrored
        nsView.attach(previewLayer)
    }
}

/// The reference is local. Saving it and recording it never call a provider.
@MainActor
private final class PresenterCapture: NSObject, ObservableObject {
    @Published var previewLayer: AVCaptureVideoPreviewLayer?
    @Published var elapsedSec: Double = 0
    @Published var isRecording = false
    @Published var isFinalizing = false
    @Published var errorMessage: String?
    @Published var statusNote: String?
    @Published var profile: NativePresenter?
    var onSaved: (() -> Void)?

    private static let hardwareQueue = DispatchQueue(
        label: "com.getopenscreen.presenter.hardware",
        qos: .userInitiated
    )
    private var session: AVCaptureSession?
    private var sampleWriter: PresenterSampleWriter?
    private var fallbackTimer: Timer?
    private var startDate: Date?
    private var folder: URL?
    private var locale = "en"

    var targetSeconds: Double { max(1, profile?.seconds ?? 10) }

    func load(_ locale: String) {
        self.locale = locale
        do { profile = try NativePresenter.profile(locale: locale) }
        catch { errorMessage = error.localizedDescription }
    }

    private var fr: Bool { locale.hasPrefix("fr") }

    func startCapture(camera: String?, mic: String?) {
        guard !isRecording, !isFinalizing else { return }
        guard let camera, let mic,
              let lens = AVCaptureDevice(uniqueID: camera),
              let microphone = AVCaptureDevice(uniqueID: mic)
        else {
            errorMessage = fr
                ? "Vérifiez qu'une caméra et un micro sont sélectionnés."
                : "Check that a camera and microphone are selected."
            return
        }

        errorMessage = nil
        statusNote = nil
        elapsedSec = 0
        isRecording = true

        Task { [weak self] in
            let camOK = await AVCaptureDevice.requestAccess(for: .video)
            let micOK = await AVCaptureDevice.requestAccess(for: .audio)
            guard let self else { return }
            guard camOK, micOK else {
                errorMessage = fr
                    ? "Autorisez la caméra et le micro dans Réglages Système."
                    : "Allow camera and microphone access in System Settings."
                isRecording = false
                return
            }
            guard isRecording else { return }

            do {
                let dir = FileManager.default.temporaryDirectory
                    .appendingPathComponent("OpenScreen-ref-\(UUID().uuidString)", isDirectory: true)
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                let outURL = dir.appendingPathComponent("capture.mov")
                let target = targetSeconds

                let captureSession = AVCaptureSession()
                captureSession.beginConfiguration()
                if captureSession.canSetSessionPreset(.hd1280x720) {
                    captureSession.sessionPreset = .hd1280x720
                } else if captureSession.canSetSessionPreset(.high) {
                    captureSession.sessionPreset = .high
                }

                let vDeviceIn = try AVCaptureDeviceInput(device: lens)
                guard captureSession.canAddInput(vDeviceIn) else {
                    captureSession.commitConfiguration()
                    throw NSError(
                        domain: "PresenterCapture",
                        code: 1,
                        userInfo: [NSLocalizedDescriptionKey: fr ? "Impossible d'ouvrir la caméra sélectionnée." : "Could not open the selected camera."]
                    )
                }
                captureSession.addInput(vDeviceIn)

                let aDeviceIn = try AVCaptureDeviceInput(device: microphone)
                guard captureSession.canAddInput(aDeviceIn) else {
                    captureSession.commitConfiguration()
                    throw NSError(
                        domain: "PresenterCapture",
                        code: 2,
                        userInfo: [NSLocalizedDescriptionKey: fr ? "Impossible d'ouvrir le micro sélectionné." : "Could not open the selected microphone."]
                    )
                }
                captureSession.addInput(aDeviceIn)

                let writer = PresenterSampleWriter(
                    outputURL: outURL,
                    targetSeconds: target,
                    onProgress: { [weak self] sec in
                        Task { @MainActor [weak self] in
                            guard let self, self.isRecording else { return }
                            self.elapsedSec = min(sec, self.targetSeconds)
                        }
                    },
                    onFinished: { [weak self] result in
                        Task { @MainActor [weak self] in
                            self?.handleWriterFinished(result)
                        }
                    }
                )

                let videoOut = AVCaptureVideoDataOutput()
                videoOut.videoSettings = [
                    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
                ]
                videoOut.alwaysDiscardsLateVideoFrames = true
                videoOut.setSampleBufferDelegate(writer, queue: writer.queue)
                guard captureSession.canAddOutput(videoOut) else {
                    captureSession.commitConfiguration()
                    throw NSError(
                        domain: "PresenterCapture",
                        code: 3,
                        userInfo: [NSLocalizedDescriptionKey: "Could not attach video capture output."]
                    )
                }
                captureSession.addOutput(videoOut)

                let audioOut = AVCaptureAudioDataOutput()
                audioOut.audioSettings = [
                    AVFormatIDKey: kAudioFormatLinearPCM,
                    AVSampleRateKey: 48_000,
                    AVNumberOfChannelsKey: 1,
                    AVLinearPCMBitDepthKey: 16,
                    AVLinearPCMIsFloatKey: false,
                    AVLinearPCMIsBigEndianKey: false,
                    AVLinearPCMIsNonInterleaved: false,
                ]
                audioOut.setSampleBufferDelegate(writer, queue: writer.queue)
                guard captureSession.canAddOutput(audioOut) else {
                    captureSession.commitConfiguration()
                    throw NSError(
                        domain: "PresenterCapture",
                        code: 4,
                        userInfo: [NSLocalizedDescriptionKey: "Could not attach audio capture output."]
                    )
                }
                captureSession.addOutput(audioOut)
                captureSession.commitConfiguration()

                // Bind the preview layer BEFORE dispatching `startRunning()` on the hardware queue so
                // AVFCapture's connection graph is never mutated concurrently while `_setRunning:` enumerates it,
                // and serialize startRunning() behind any prior session's stopRunning().
                let boundPreviewLayer = AVCaptureVideoPreviewLayer(session: captureSession)
                boundPreviewLayer.videoGravity = .resizeAspectFill

                self.folder = dir
                self.session = captureSession
                self.sampleWriter = writer
                self.previewLayer = boundPreviewLayer
                self.startDate = Date()

                nonisolated(unsafe) let sessionToStart = captureSession
                Self.hardwareQueue.async {
                    sessionToStart.startRunning()
                }

                // UI progress ticker + safety ceiling in case a stalled camera stops emitting frames
                fallbackTimer = Timer.scheduledTimer(withTimeInterval: 0.2, repeats: true) { [weak self] _ in
                    Task { @MainActor [weak self] in
                        guard let self, self.isRecording, let started = self.startDate else { return }
                        let wall = Date().timeIntervalSince(started)
                        if wall > self.elapsedSec && wall <= self.targetSeconds {
                            self.elapsedSec = min(wall, self.targetSeconds)
                        }
                        if wall >= self.targetSeconds + 1.5 {
                            self.stopAndSave()
                        }
                    }
                }
            } catch {
                errorMessage = error.localizedDescription
                tearDownSession(removeFolder: true)
            }
        }
    }

    func stopAndSave() {
        guard isRecording else { return }
        isRecording = false
        isFinalizing = true
        fallbackTimer?.invalidate()
        fallbackTimer = nil
        sampleWriter?.stopAndFinish()
    }

    func cancel() {
        isRecording = false
        isFinalizing = false
        fallbackTimer?.invalidate()
        fallbackTimer = nil
        sampleWriter?.cancelAndAbort()
        tearDownSession(removeFolder: true)
    }

    private func handleWriterFinished(_ result: Result<URL, Error>) {
        isRecording = false
        fallbackTimer?.invalidate()
        fallbackTimer = nil
        stopCaptureHardware()

        switch result {
        case let .failure(err):
            isFinalizing = false
            let ns = err as NSError
            if let reason = ns.localizedFailureReason, !reason.isEmpty, reason != ns.localizedDescription {
                errorMessage = "\(ns.localizedDescription) — \(reason)"
            } else {
                errorMessage = err.localizedDescription
            }
            cleanUpFolder()

        case let .success(url):
            isFinalizing = true
            let language = locale
            Task { @MainActor in
                defer {
                    self.isFinalizing = false
                    self.cleanUpFolder()
                }
                do {
                    self.profile = try await Task.detached {
                        try NativePresenter.profile(locale: language, capture: url)
                    }.value
                    self.errorMessage = nil
                    self.statusNote = self.fr
                        ? "Prise enregistrée sur cet appareil et disponible dans tous vos projets."
                        : "Saved on this device and available across projects."
                    self.onSaved?()
                } catch {
                    self.errorMessage = error.localizedDescription
                }
            }
        }
    }

    private func stopCaptureHardware() {
        let activeSession = session
        let activeLayer = previewLayer
        session = nil
        sampleWriter = nil
        previewLayer = nil
        activeLayer?.removeFromSuperlayer()
        if let activeSession {
            nonisolated(unsafe) let sessionToStop = activeSession
            nonisolated(unsafe) let layerToDetach = activeLayer
            Self.hardwareQueue.async {
                sessionToStop.stopRunning()
                layerToDetach?.session = nil
            }
        }
    }

    private func cleanUpFolder() {
        if let folder {
            try? FileManager.default.removeItem(at: folder)
        }
        folder = nil
    }

    private func tearDownSession(removeFolder: Bool) {
        isRecording = false
        isFinalizing = false
        fallbackTimer?.invalidate()
        fallbackTimer = nil
        stopCaptureHardware()
        if removeFolder { cleanUpFolder() }
    }
}

@MainActor
struct NarrationSettingsView: View {
    @ObservedObject var settings: SettingsViewModel
    let locale: String
    var showKeyField: Bool = true
    var onProfileChanged: (() -> Void)? = nil
    @StateObject private var capture = PresenterCapture()
    @StateObject private var devices = WebcamCaptureManager()
    @State private var diskProfile = AvatarProfileRecord()
    @State private var key = ""
    @State private var saved = false
    @State private var isImporting = false
    @State private var statusMessage: String?

    private var fr: Bool { locale.hasPrefix("fr") }
    private var account: String { OpenScreenSecretAccounts.llmProvider("fal") }

    private var hasVideo: Bool { diskProfile.hasVideoSample }
    private var hasVoice: Bool { diskProfile.hasVoiceSample }
    private var hasAnyReference: Bool {
        hasVideo || hasVoice || diskProfile.hasPortrait || (capture.profile?.ready == true)
    }

    private var statusBadgeText: String {
        if capture.isRecording {
            return fr ? "Enregistrement" : "Recording"
        }
        if capture.isFinalizing {
            return fr ? "Enregistrement…" : "Saving…"
        }
        if hasVideo && hasVoice {
            return fr ? "Vidéo et voix prêtes" : "Video and voice ready"
        }
        if hasVideo {
            return fr ? "Vidéo prête" : "Video ready"
        }
        if hasAnyReference {
            return fr ? "Vidéo manquante" : "Video missing"
        }
        return fr ? "Facultatif" : "Optional"
    }

    private var statusBadgeReady: Bool {
        hasVideo && !capture.isRecording
    }

    var body: some View {
        let p = settings.services.palette
        let targetInt = Int(capture.targetSeconds.rounded())
        let elapsedInt = min(targetInt, Int(capture.elapsedSec))
        let busy = capture.isRecording || capture.isFinalizing || isImporting

        VStack(alignment: .leading, spacing: 10) {
            if showKeyField {
                Label(fr ? "Voix et synchronisation labiale" : "Voice & lip-sync", systemImage: "waveform")
                    .font(.system(size: 14, weight: .semibold))
                HStack {
                    SecureField(saved ? (fr ? "Clé fal.ai enregistrée" : "fal.ai key stored") :
                                    (fr ? "Clé API fal.ai" : "fal.ai API key"), text: $key)
                        .osTextCursor()
                    Button(fr ? "Enregistrer" : "Save") {
                        do {
                            try settings.secretStore.setSecret(account: account, value: key.trimmingCharacters(in: .whitespacesAndNewlines))
                            key = ""
                            saved = true
                            settings.services.notifyCredentialsChanged()
                        } catch { settings.statusBanner = error.localizedDescription }
                    }
                    .buttonStyle(.osBordered)
                    .disabled(key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    if saved {
                        Button(fr ? "Retirer" : "Remove") {
                            do {
                                try settings.secretStore.deleteSecret(account: account)
                                try? settings.secretStore.deleteSecret(account: OpenScreenSecretAccounts.legacyTtsFal)
                                saved = false
                                settings.services.notifyCredentialsChanged()
                            } catch { settings.statusBanner = error.localizedDescription }
                        }
                        .buttonStyle(.osBordered)
                    }
                }
            }

            // Header: "My video reference" + status badge (matches Windows voice_reference.rs)
            HStack(alignment: .center, spacing: 8) {
                Text(fr ? "Ma vidéo de référence" : "My video reference")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Text(statusBadgeText)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(
                        capture.isRecording ? p.danger : (statusBadgeReady ? p.brand : p.muted)
                    )
                    .padding(.horizontal, 9)
                    .padding(.vertical, 3)
                    .background(
                        capture.isRecording
                            ? p.danger.opacity(0.14)
                            : (statusBadgeReady ? p.accentSoft : p.surface2),
                        in: Capsule()
                    )
            }

            if let err = capture.errorMessage, !capture.isRecording {
                Text(err)
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.danger)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(p.danger.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
                    .overlay(
                        RoundedRectangle(cornerRadius: 8)
                            .stroke(p.danger.opacity(0.45), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                    )
            }

            // Main row: 114x114 preview on left, inline camera/mic/Record 10s (or live script + Stop/Cancel) on right
            HStack(alignment: .top, spacing: 14) {
                referencePreviewBox(palette: p, targetInt: targetInt, elapsedInt: elapsedInt)

                VStack(alignment: .leading, spacing: 8) {
                    if capture.isRecording {
                        let scriptText = capture.profile?.script
                            ?? (fr
                                ? "Bonjour et bienvenue dans OpenScreen. Aujourd'hui je vais vous montrer comment j'enregistre mon écran et j'ajoute ma voix à une vidéo."
                                : "Hello and welcome to OpenScreen. Today I'll show you how I record my screen and add my voice to a video.")
                        Text(scriptText)
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(p.fgEmphasis)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(10)
                            .frame(maxWidth: .infinity, minHeight: 72, alignment: .topLeading)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(
                                RoundedRectangle(cornerRadius: 8)
                                    .stroke(p.brand.opacity(0.55), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                            )

                        HStack(spacing: 8) {
                            Button {
                                capture.stopAndSave()
                            } label: {
                                Text(fr ? "Terminer et garder" : "Stop and save")
                                    .font(.system(size: 12.5, weight: .semibold))
                                    .foregroundStyle(p.accentOn)
                                    .frame(maxWidth: .infinity, minHeight: 34)
                                    .background(p.brand, in: RoundedRectangle(cornerRadius: 8))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)

                            Button {
                                capture.cancel()
                            } label: {
                                Text(fr ? "Annuler" : "Cancel")
                                    .font(.system(size: 12.5, weight: .medium))
                                    .foregroundStyle(p.fg2)
                                    .frame(width: 96, height: 34)
                                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    } else {
                        // Camera selector row
                        HStack(spacing: 8) {
                            Text(fr ? "Caméra" : "Camera")
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(p.muted)
                                .frame(width: 78, alignment: .leading)
                            if devices.cameras.isEmpty {
                                Text(fr ? "Aucune caméra détectée" : "No camera found")
                                    .font(.system(size: 12))
                                    .foregroundStyle(p.muted)
                                    .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                                    .padding(.horizontal, 10)
                                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                            } else {
                                Picker("", selection: $devices.selectedCameraId) {
                                    ForEach(devices.cameras, id: \.id) { device in
                                        Text(device.name).tag(Optional(device.id))
                                    }
                                }
                                .labelsHidden()
                                .frame(maxWidth: .infinity)
                                .osInteractiveCursor()
                                .disabled(busy)
                            }
                        }

                        // Microphone selector row
                        HStack(spacing: 8) {
                            Text(fr ? "Micro" : "Microphone")
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(p.muted)
                                .frame(width: 78, alignment: .leading)
                            if devices.microphones.isEmpty {
                                Text(fr ? "Aucun micro détecté" : "No microphone found")
                                    .font(.system(size: 12))
                                    .foregroundStyle(p.muted)
                                    .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                                    .padding(.horizontal, 10)
                                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                            } else {
                                Picker("", selection: $devices.selectedMicrophoneId) {
                                    ForEach(devices.microphones, id: \.id) { device in
                                        Text(device.name).tag(Optional(device.id))
                                    }
                                }
                                .labelsHidden()
                                .frame(maxWidth: .infinity)
                                .osInteractiveCursor()
                                .disabled(busy)
                            }
                        }

                        // Primary action row: Record · 10s + Import voice… (or Delete when saved)
                        HStack(spacing: 8) {
                            let recordLabel: String = {
                                if capture.isFinalizing {
                                    return fr ? "Finalisation…" : "Saving…"
                                }
                                if hasVideo {
                                    return fr ? "Refaire la prise · \(targetInt) s" : "Re-record · \(targetInt)s"
                                }
                                return fr ? "Enregistrer · \(targetInt) s" : "Record · \(targetInt)s"
                            }()

                            Button {
                                statusMessage = nil
                                capture.startCapture(
                                    camera: devices.selectedCameraId,
                                    mic: devices.selectedMicrophoneId
                                )
                            } label: {
                                HStack(spacing: 6) {
                                    if capture.isFinalizing {
                                        ProgressView().controlSize(.small)
                                    }
                                    Text(recordLabel)
                                }
                                .font(.system(size: 12.5, weight: .semibold))
                                .foregroundStyle(hasVideo ? p.fgEmphasis : p.accentOn)
                                .frame(maxWidth: .infinity, minHeight: 34)
                                .background(hasVideo ? p.surface2 : p.brand, in: RoundedRectangle(cornerRadius: 8))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 8)
                                        .stroke(hasVideo ? p.border : Color.clear, lineWidth: 1)
                                )
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                            .disabled(busy || devices.cameras.isEmpty || devices.microphones.isEmpty)

                            if hasAnyReference {
                                Button {
                                    deleteReference()
                                } label: {
                                    Text(fr ? "Supprimer" : "Delete")
                                        .font(.system(size: 12.5, weight: .semibold))
                                        .foregroundStyle(p.danger)
                                        .frame(width: 112, height: 34)
                                        .background(p.danger.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
                                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.danger.opacity(0.45), lineWidth: 1))
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.osPlain)
                                .disabled(busy)
                            } else {
                                Button {
                                    importVoiceFromPanel()
                                } label: {
                                    Text(fr ? "Importer une voix…" : "Import voice…")
                                        .font(.system(size: 12.5, weight: .medium))
                                        .foregroundStyle(p.fg2)
                                        .frame(width: 142, height: 34)
                                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.osPlain)
                                .disabled(busy)
                            }
                        }
                    }
                }
            }

            if isImporting {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(fr ? "Conversion de l'échantillon vocal…" : "Converting voice sample…")
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.muted)
                }
            } else {
                Text(footerNote)
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .onAppear {
            devices.refreshDevices()
            capture.onSaved = {
                reloadDiskProfile()
                onProfileChanged?()
            }
            capture.load(locale)
            reloadDiskProfile()
            saved = (try? settings.secretStore.getSecret(account: account))?.isEmpty == false
        }
        .onDisappear { capture.cancel() }
    }

    @ViewBuilder
    private func referencePreviewBox(
        palette p: ResolvedThemePalette,
        targetInt: Int,
        elapsedInt: Int
    ) -> some View {
        ZStack(alignment: .bottom) {
            if let activeLayer = capture.previewLayer, capture.isRecording {
                PreboundPreviewLayerView(previewLayer: activeLayer, mirrored: true, cornerRadius: 10)
            } else if let portraitPath = diskProfile.portraitPath,
                      let img = NSImage(contentsOfFile: portraitPath) {
                Image(nsImage: img)
                    .resizable()
                    .scaledToFill()
                    .frame(width: 114, height: 114)
                    .clipped()
            } else {
                VStack(spacing: 6) {
                    LucideIconView("camera", size: 22, strokeWidth: 1.8, fallback: "camera")
                        .foregroundStyle(p.muted)
                    Text(fr ? "Aucune vidéo" : "No video")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(p.muted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(p.surface2)
            }

            if capture.isRecording {
                VStack(spacing: 3) {
                    Text(String(format: "● 0:%02d / 0:%02d", elapsedInt, targetInt))
                        .font(.system(size: 10, weight: .semibold, design: .monospaced))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color.black.opacity(0.68), in: Capsule())
                    GeometryReader { geo in
                        ZStack(alignment: .leading) {
                            Capsule().fill(Color.white.opacity(0.25))
                            Capsule()
                                .fill(p.brand)
                                .frame(width: geo.size.width * min(1, max(0, capture.elapsedSec / capture.targetSeconds)))
                        }
                    }
                    .frame(height: 4)
                    .padding(.horizontal, 6)
                }
                .padding(.bottom, 6)
            } else if hasVideo {
                HStack {
                    Spacer()
                    Text("✓")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(p.accentOn)
                        .frame(width: 20, height: 20)
                        .background(p.brand, in: Circle())
                        .padding(6)
                }
            }
        }
        .frame(width: 114, height: 114)
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(capture.isRecording ? p.brand : p.border, lineWidth: capture.isRecording ? 1.5 : 1)
        )
    }

    private var footerNote: String {
        if capture.isRecording {
            return capture.profile?.instruction
                ?? (fr ? "Regardez la caméra et lisez le texte à voix haute." : "Look at the camera and read the text aloud.")
        }
        if let msg = statusMessage ?? capture.statusNote {
            return msg
        }
        if hasVideo {
            return fr
                ? "La prise est enregistrée sur cet appareil et disponible dans tous vos projets."
                : "Saved on this device and available across projects."
        }
        if hasAnyReference {
            return fr
                ? "Vos fichiers sont conservés. Ajoutez une vidéo pour les clips sans caméra."
                : "Your existing files are saved. Record a video for clips without a camera."
        }
        return fr
            ? "Lisez un court texte face à la caméra. La prise reste sur cet appareil."
            : "Read a short prompt on camera. Your take is saved on this device."
    }

    private func reloadDiskProfile() {
        diskProfile = AvatarProfileDiskStore.load(configDir: settings.services.configDir)
    }

    private func importVoiceFromPanel() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = [.audio, .wav, .mp3, .mpeg4Audio, .movie, .mpeg4Movie, .quickTimeMovie]
        panel.title = fr ? "Importer un échantillon vocal" : "Import Voice Sample"
        guard panel.runModal() == .OK, let url = panel.url else { return }

        isImporting = true
        statusMessage = nil
        let configDir = settings.services.configDir
        Task { @MainActor in
            defer { isImporting = false }
            do {
                diskProfile = try await AvatarProfileDiskStore.importVoiceSample(from: url, configDir: configDir)
                capture.errorMessage = nil
                capture.load(locale)
                statusMessage = fr
                    ? "Échantillon vocal importé (clones en cache réinitialisés)."
                    : "Voice sample imported (cached voice clones reset)."
                onProfileChanged?()
            } catch {
                statusMessage = error.localizedDescription
            }
        }
    }

    private func deleteReference() {
        do {
            diskProfile = try AvatarProfileDiskStore.clearProfile(configDir: settings.services.configDir)
            capture.errorMessage = nil
            capture.statusNote = nil
            capture.load(locale)
            statusMessage = fr ? "Référence locale supprimée." : "Local reference deleted."
            onProfileChanged?()
        } catch {
            statusMessage = error.localizedDescription
        }
    }
}

import AppKit
import AVFoundation
import CoreMedia
import CoreVideo
import Foundation
import ScreenCaptureKit

public struct CaptureSourceDescriptor: Identifiable, Equatable, Sendable {
    public enum Kind: String, Sendable {
        case display
        case window
    }

    public let id: String
    public let kind: Kind
    public let title: String
    public let subtitle: String
    public let displayID: CGDirectDisplayID?
    public let windowID: CGWindowID?
    public let width: Int
    public let height: Int
}

public struct CaptureWindowInfo: Equatable, Sendable {
    public let windowID: UInt32
    public let bundleID: String?
    public let layer: Int

    public init(windowID: UInt32, bundleID: String?, layer: Int) {
        self.windowID = windowID
        self.bundleID = bundleID
        self.layer = layer
    }
}

public struct RecordedCursorSample: Codable, Equatable, Sendable {
    public let timeSec: Double
    public let nx: Double
    public let ny: Double
    public let clicked: Bool

    public init(timeSec: Double, nx: Double, ny: Double, clicked: Bool = false) {
        self.timeSec = timeSec
        self.nx = nx
        self.ny = ny
        self.clicked = clicked
    }
}

public struct RecordedCursorTrack: Codable, Equatable, Sendable {
    public let width: Int
    public let height: Int
    public let samples: [RecordedCursorSample]

    public init(width: Int, height: Int, samples: [RecordedCursorSample]) {
        self.width = width
        self.height = height
        self.samples = samples
    }
}

public struct CapturedSessionResult: Equatable, Sendable {
    public let videoURL: URL
    public let cursorURL: URL?
    public let webcamURL: URL?
    public let durationSec: Double
    public let width: UInt32
    public let height: UInt32
    public let cursorSamples: [RecordedCursorSample]
    public let sourceTitle: String

    public init(
        videoURL: URL,
        cursorURL: URL? = nil,
        webcamURL: URL? = nil,
        durationSec: Double,
        width: UInt32,
        height: UInt32,
        cursorSamples: [RecordedCursorSample] = [],
        sourceTitle: String = "Screen Recording"
    ) {
        self.videoURL = videoURL
        self.cursorURL = cursorURL
        self.webcamURL = webcamURL
        self.durationSec = durationSec
        self.width = width
        self.height = height
        self.cursorSamples = cursorSamples
        self.sourceTitle = sourceTitle
    }
}

/// Pure exclusion resolver enforcing the macOS 26+ HUD rule:
/// OpenScreen never uses `NSWindow.sharingType = .none`; instead own HUD/Notes/Camera
/// windows are excluded via `SCContentFilter(display:excludingWindows:)`.
public enum CaptureExclusionResolver {
    public static let notificationCenterBundleID = "com.apple.notificationcenterui"
    public static let finderBundleID = "com.apple.finder"

    public static func excludedWindowIDs(
        ownWindowIDs: [UInt32],
        availableWindows: [CaptureWindowInfo],
        hideDesktopIcons: Bool
    ) -> [UInt32] {
        let availableSet = Set(availableWindows.map(\.windowID))
        var seen = Set<UInt32>()
        var result: [UInt32] = []

        for wid in ownWindowIDs where availableSet.contains(wid) && seen.insert(wid).inserted {
            result.append(wid)
        }
        for win in availableWindows {
            if win.bundleID == notificationCenterBundleID && seen.insert(win.windowID).inserted {
                result.append(win.windowID)
            } else if hideDesktopIcons && win.bundleID == finderBundleID && win.layer < 0 && seen.insert(win.windowID).inserted {
                result.append(win.windowID)
            }
        }
        return result
    }
}

public enum CaptureError: Error, LocalizedError {
    case noDisplayAvailable
    case sourceNotFound(String)
    case writerSetupFailed(String)

    public var errorDescription: String? {
        switch self {
        case .noDisplayAvailable: return "No shareable display found."
        case let .sourceNotFound(id): return "Capture source '\(id)' is no longer available."
        case let .writerSetupFailed(msg): return "AVAssetWriter failed: \(msg)"
        }
    }
}

@MainActor
public final class NativeScreenCaptureManager: NSObject, ObservableObject {
    public static let shared = NativeScreenCaptureManager()

    @Published public private(set) var availableSources: [CaptureSourceDescriptor] = []
    @Published public var selectedSource: CaptureSourceDescriptor?
    @Published public private(set) var isRecording: Bool = false
    @Published public private(set) var isPaused: Bool = false
    @Published public private(set) var elapsedSeconds: TimeInterval = 0
    @Published public var captureSystemAudio: Bool = true
    @Published public var captureMicrophone: Bool = true
    @Published public var captureEditableCursor: Bool = true
    @Published public var hideDesktopIcons: Bool = false
    @Published public private(set) var lastOutputURL: URL?
    @Published public private(set) var lastSession: CapturedSessionResult?
    @Published public private(set) var lastError: String?

    /// Window numbers of HUD, Notes, and FloatingCameraPreview excluded via `SCContentFilter(excludingWindows:)`.
    public var ownExcludedWindowIDsProvider: () -> [UInt32] = { [] }
    public var onRecordingFinished: ((URL) -> Void)?
    public var onSessionCompleted: ((CapturedSessionResult) -> Void)?

    private var stream: SCStream?
    private let writerSink = CaptureWriterSink()
    private var timer: Timer?
    private var cursorTimer: Timer?
    private var clickMonitor: Any?
    private var cursorSamples: [RecordedCursorSample] = []
    private var captureBounds: CGRect = CGRect(x: 0, y: 0, width: 1920, height: 1080)
    private var captureTargetSize: (width: Int, height: Int) = (1920, 1080)
    private var recordingStartTime: Date?
    private var lastContent: SCShareableContent?
    private var pickerBridge: AnyObject?
    private var pendingPickerFilter: SCContentFilter?

    private let writerQueue = DispatchQueue(label: "com.getopenscreen.capture.writer")

    public override init() {
        super.init()
        configureSystemPickerIfAvailable()
    }

    private func configureSystemPickerIfAvailable() {
        if #available(macOS 14.0, *) {
            let bridge = SystemContentPickerBridge { [weak self] filter in
                Task { @MainActor [weak self] in
                    self?.pendingPickerFilter = filter
                    self?.selectedSource = CaptureSourceDescriptor(
                        id: "system-picker:\(UUID().uuidString.prefix(6))",
                        kind: .display,
                        title: "System Selected Source",
                        subtitle: "macOS Content Sharing Picker",
                        displayID: nil,
                        windowID: nil,
                        width: 1920,
                        height: 1080
                    )
                }
            }
            self.pickerBridge = bridge
        }
    }

    public func presentSystemContentPicker() {
        if #available(macOS 14.0, *) {
            let picker = SCContentSharingPicker.shared
            picker.isActive = true
            picker.present()
        }
    }

    public func refreshShareableSources() async {
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            lastContent = content
            var sources: [CaptureSourceDescriptor] = content.displays.enumerated().map { idx, disp in
                CaptureSourceDescriptor(
                    id: "screen:\(disp.displayID)",
                    kind: .display,
                    title: content.displays.count == 1 ? "Entire Screen" : "Display \(idx + 1)",
                    subtitle: "\(disp.width) × \(disp.height)",
                    displayID: disp.displayID,
                    windowID: nil,
                    width: disp.width,
                    height: disp.height
                )
            }
            for win in content.windows {
                let title = (win.title ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                let appName = win.owningApplication?.applicationName ?? "Window"
                guard !title.isEmpty, win.frame.width >= 100, win.frame.height >= 100 else { continue }
                sources.append(
                    CaptureSourceDescriptor(
                        id: "window:\(win.windowID)",
                        kind: .window,
                        title: title,
                        subtitle: appName,
                        displayID: nil,
                        windowID: win.windowID,
                        width: Int(win.frame.width),
                        height: Int(win.frame.height)
                    )
                )
            }
            availableSources = sources
            if selectedSource == nil {
                selectedSource = sources.first
            }
            lastError = nil
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func startRecording(outputDirectory: URL? = nil) async {
        guard !isRecording else { return }
        do {
            let content: SCShareableContent
            if let lastContent {
                content = lastContent
            } else {
                content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
                self.lastContent = content
            }

            let (filter, bounds) = try buildContentFilterAndBounds(content: content)
            self.captureBounds = bounds

            let config = SCStreamConfiguration()
            let targetW = max(2, (selectedSource?.width ?? Int(bounds.width)) & ~1)
            let targetH = max(2, (selectedSource?.height ?? Int(bounds.height)) & ~1)
            self.captureTargetSize = (targetW, targetH)

            config.width = targetW
            config.height = targetH
            config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
            config.pixelFormat = kCVPixelFormatType_32BGRA
            config.showsCursor = !captureEditableCursor
            config.capturesAudio = captureSystemAudio
            config.sampleRate = 48_000
            config.channelCount = 2
            if #available(macOS 15.0, *) {
                config.captureMicrophone = captureMicrophone
            }

            let dir = outputDirectory ?? Self.defaultRecordingsDirectory
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let stamp = Int(Date().timeIntervalSince1970)
            let outputURL = dir.appendingPathComponent("openscreen_\(stamp).mp4")

            let writer = try AVAssetWriter(outputURL: outputURL, fileType: .mp4)
            let videoSettings: [String: Any] = [
                AVVideoCodecKey: AVVideoCodecType.h264,
                AVVideoWidthKey: targetW,
                AVVideoHeightKey: targetH,
                AVVideoCompressionPropertiesKey: [
                    AVVideoAverageBitRateKey: 12_000_000,
                    AVVideoExpectedSourceFrameRateKey: 60,
                ],
            ]
            let vInput = AVAssetWriterInput(mediaType: .video, outputSettings: videoSettings)
            vInput.expectsMediaDataInRealTime = true
            guard writer.canAdd(vInput) else {
                throw CaptureError.writerSetupFailed("Cannot attach H.264 video input")
            }
            writer.add(vInput)

            var aInput: AVAssetWriterInput?
            if captureSystemAudio || captureMicrophone {
                let audioSettings: [String: Any] = [
                    AVFormatIDKey: kAudioFormatMPEG4AAC,
                    AVSampleRateKey: 48_000,
                    AVNumberOfChannelsKey: 2,
                    AVEncoderBitRateKey: 192_000,
                ]
                let audioWriterInput = AVAssetWriterInput(mediaType: .audio, outputSettings: audioSettings)
                audioWriterInput.expectsMediaDataInRealTime = true
                if writer.canAdd(audioWriterInput) {
                    writer.add(audioWriterInput)
                    aInput = audioWriterInput
                }
            }

            writer.startWriting()
            writerSink.configure(writer: writer, videoInput: vInput, audioInput: aInput)
            self.lastOutputURL = outputURL

            let scStream = SCStream(filter: filter, configuration: config, delegate: self)
            try scStream.addStreamOutput(self, type: .screen, sampleHandlerQueue: writerQueue)
            if captureSystemAudio {
                try scStream.addStreamOutput(self, type: .audio, sampleHandlerQueue: writerQueue)
            }
            if #available(macOS 15.0, *), captureMicrophone {
                try? scStream.addStreamOutput(self, type: .microphone, sampleHandlerQueue: writerQueue)
            }
            try await scStream.startCapture()

            self.stream = scStream
            self.isRecording = true
            self.isPaused = false
            self.elapsedSeconds = 0
            self.recordingStartTime = Date()
            self.lastError = nil

            startTimersAndCursorSampling()
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func togglePause() {
        isPaused.toggle()
    }

    public func stopRecording() async -> URL? {
        guard isRecording else { return nil }
        stopTimersAndCursorSampling()
        isRecording = false
        isPaused = false

        if let stream {
            try? await stream.stopCapture()
        }
        stream = nil
        pendingPickerFilter = nil

        let outURL = lastOutputURL
        await writerSink.finish(on: writerQueue)

        if let outURL {
            let cursorURL = persistCursorSidecar(videoURL: outURL)
            let session = CapturedSessionResult(
                videoURL: outURL,
                cursorURL: cursorURL,
                webcamURL: nil,
                durationSec: max(0.5, elapsedSeconds),
                width: UInt32(captureTargetSize.width),
                height: UInt32(captureTargetSize.height),
                cursorSamples: cursorSamples,
                sourceTitle: selectedSource?.title ?? "Screen Recording"
            )
            lastSession = session
            onRecordingFinished?(outURL)
            onSessionCompleted?(session)
        }
        return outURL
    }

    private static var defaultRecordingsDirectory: URL {
        let base = FileManager.default.urls(for: .moviesDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        return base.appendingPathComponent("OpenScreen Recordings", isDirectory: true)
    }

    private func startTimersAndCursorSampling() {
        cursorSamples.removeAll()
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.isRecording, !self.isPaused, let start = self.recordingStartTime else { return }
                self.elapsedSeconds = Date().timeIntervalSince(start)
            }
        }

        if captureEditableCursor {
            cursorTimer?.invalidate()
            cursorTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 60.0, repeats: true) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.recordCursorSample(clicked: false)
                }
            }
            clickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.recordCursorSample(clicked: true)
                }
            }
        }
    }

    private func stopTimersAndCursorSampling() {
        timer?.invalidate()
        timer = nil
        cursorTimer?.invalidate()
        cursorTimer = nil
        if let clickMonitor {
            NSEvent.removeMonitor(clickMonitor)
            self.clickMonitor = nil
        }
    }

    private func recordCursorSample(clicked: Bool) {
        guard isRecording, !isPaused, let start = recordingStartTime else { return }
        let screenPoint = NSEvent.mouseLocation
        let screenHeight = NSScreen.main?.frame.height ?? captureBounds.height
        let topDownY = screenHeight - screenPoint.y
        let nx = min(1.0, max(0.0, Double((screenPoint.x - captureBounds.minX) / max(1, captureBounds.width))))
        let ny = min(1.0, max(0.0, Double((topDownY - captureBounds.minY) / max(1, captureBounds.height))))
        cursorSamples.append(
            RecordedCursorSample(
                timeSec: Date().timeIntervalSince(start),
                nx: nx,
                ny: ny,
                clicked: clicked
            )
        )
    }

    private func persistCursorSidecar(videoURL: URL) -> URL? {
        guard !cursorSamples.isEmpty else { return nil }
        let cursorURL = videoURL.deletingPathExtension().appendingPathExtension("cursor.json")
        let track = RecordedCursorTrack(
            width: captureTargetSize.width,
            height: captureTargetSize.height,
            samples: cursorSamples
        )
        if let data = try? JSONEncoder().encode(track) {
            try? data.write(to: cursorURL, options: .atomic)
            return cursorURL
        }
        return nil
    }

    private func buildContentFilterAndBounds(content: SCShareableContent) throws -> (SCContentFilter, CGRect) {
        if let pendingPickerFilter {
            let bounds = NSScreen.main?.frame ?? CGRect(x: 0, y: 0, width: 1920, height: 1080)
            return (pendingPickerFilter, bounds)
        }
        let ownIDs = ownExcludedWindowIDsProvider()
        let windowInfos = content.windows.map {
            CaptureWindowInfo(
                windowID: $0.windowID,
                bundleID: $0.owningApplication?.bundleIdentifier,
                layer: Int($0.windowLayer)
            )
        }
        let excludedIDs = Set(
            CaptureExclusionResolver.excludedWindowIDs(
                ownWindowIDs: ownIDs,
                availableWindows: windowInfos,
                hideDesktopIcons: hideDesktopIcons
            )
        )
        let excludedWindows = content.windows.filter { excludedIDs.contains($0.windowID) }

        if let selected = selectedSource, selected.kind == .window, let wid = selected.windowID {
            guard let targetWin = content.windows.first(where: { $0.windowID == wid }) else {
                throw CaptureError.sourceNotFound(selected.id)
            }
            return (SCContentFilter(desktopIndependentWindow: targetWin), targetWin.frame)
        }

        let targetDisplay: SCDisplay?
        if let selected = selectedSource, let did = selected.displayID {
            targetDisplay = content.displays.first(where: { $0.displayID == did }) ?? content.displays.first
        } else {
            targetDisplay = content.displays.first
        }
        guard let display = targetDisplay else {
            throw CaptureError.noDisplayAvailable
        }
        return (SCContentFilter(display: display, excludingWindows: excludedWindows), display.frame)
    }
}

extension NativeScreenCaptureManager: SCStreamDelegate, SCStreamOutput {
    public nonisolated func stream(_ stream: SCStream, didStopWithError error: Error) {
        Task { @MainActor in
            self.lastError = error.localizedDescription
            self.isRecording = false
            self.stopTimersAndCursorSampling()
        }
    }

    public nonisolated func stream(
        _ stream: SCStream,
        didOutputSampleBuffer sampleBuffer: CMSampleBuffer,
        of type: SCStreamOutputType
    ) {
        writerSink.append(sampleBuffer: sampleBuffer, type: type)
    }
}

private final class CaptureWriterSink: @unchecked Sendable {
    private let lock = NSLock()
    private var assetWriter: AVAssetWriter?
    private var videoInput: AVAssetWriterInput?
    private var audioInput: AVAssetWriterInput?
    private var firstSamplePTS: CMTime?

    func configure(writer: AVAssetWriter, videoInput: AVAssetWriterInput, audioInput: AVAssetWriterInput?) {
        lock.lock()
        self.assetWriter = writer
        self.videoInput = videoInput
        self.audioInput = audioInput
        self.firstSamplePTS = nil
        lock.unlock()
    }

    func append(sampleBuffer: CMSampleBuffer, type: SCStreamOutputType) {
        guard sampleBuffer.isValid else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)

        lock.lock()
        let writer = assetWriter
        let vIn = videoInput
        let aIn = audioInput
        if firstSamplePTS == nil {
            firstSamplePTS = pts
            writer?.startSession(atSourceTime: pts)
        }
        lock.unlock()

        switch type {
        case .screen:
            if let vIn, vIn.isReadyForMoreMediaData {
                vIn.append(sampleBuffer)
            }
        case .audio, .microphone:
            if let aIn, aIn.isReadyForMoreMediaData {
                aIn.append(sampleBuffer)
            }
        @unknown default:
            break
        }
    }

    func finish(on queue: DispatchQueue) async {
        lock.lock()
        let writer = assetWriter
        let vIn = videoInput
        let aIn = audioInput
        assetWriter = nil
        videoInput = nil
        audioInput = nil
        firstSamplePTS = nil
        lock.unlock()

        guard let writer else { return }
        await withCheckedContinuation { continuation in
            queue.async {
                vIn?.markAsFinished()
                aIn?.markAsFinished()
                writer.finishWriting {
                    continuation.resume()
                }
            }
        }
    }
}

@available(macOS 14.0, *)
private final class SystemContentPickerBridge: NSObject, SCContentSharingPickerObserver {
    private let onFilter: (SCContentFilter) -> Void

    init(onFilter: @escaping (SCContentFilter) -> Void) {
        self.onFilter = onFilter
        super.init()
        SCContentSharingPicker.shared.add(self)
    }

    deinit {
        SCContentSharingPicker.shared.remove(self)
    }

    func contentSharingPicker(_ picker: SCContentSharingPicker, didCancelFor stream: SCStream?) {}

    func contentSharingPicker(_ picker: SCContentSharingPicker, didUpdateWith filter: SCContentFilter, for stream: SCStream?) {
        onFilter(filter)
    }

    func contentSharingPickerStartDidFailWithError(_ error: Error) {}
}

import AppKit
import AVFoundation
import CoreMedia
import CoreVideo
import Foundation
import QuartzCore
import ScreenCaptureKit

public struct CaptureSourceDescriptor: Identifiable, Equatable, @unchecked Sendable {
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
    public var thumbnail: NSImage?

    public init(
        id: String,
        kind: Kind,
        title: String,
        subtitle: String,
        displayID: CGDirectDisplayID?,
        windowID: CGWindowID?,
        width: Int,
        height: Int,
        thumbnail: NSImage? = nil
    ) {
        self.id = id
        self.kind = kind
        self.title = title
        self.subtitle = subtitle
        self.displayID = displayID
        self.windowID = windowID
        self.width = width
        self.height = height
        self.thumbnail = thumbnail
    }

    public static func == (lhs: CaptureSourceDescriptor, rhs: CaptureSourceDescriptor) -> Bool {
        lhs.id == rhs.id && lhs.kind == rhs.kind && lhs.title == rhs.title && lhs.width == rhs.width && lhs.height == rhs.height
    }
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
    public let visible: Bool
    public let cursorType: String

    public init(
        timeSec: Double,
        nx: Double,
        ny: Double,
        clicked: Bool = false,
        visible: Bool = true,
        cursorType: String = "arrow"
    ) {
        self.timeSec = timeSec
        self.nx = nx
        self.ny = ny
        self.clicked = clicked
        self.visible = visible
        self.cursorType = cursorType
    }

    enum CodingKeys: String, CodingKey {
        case timeSec, nx, ny, clicked, visible, cursorType
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.timeSec = try c.decode(Double.self, forKey: .timeSec)
        self.nx = try c.decode(Double.self, forKey: .nx)
        self.ny = try c.decode(Double.self, forKey: .ny)
        self.clicked = (try? c.decode(Bool.self, forKey: .clicked)) ?? false
        self.visible = (try? c.decode(Bool.self, forKey: .visible)) ?? true
        self.cursorType = (try? c.decode(String.self, forKey: .cursorType)) ?? "arrow"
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

/// Canonical v2.5.0 `.cursor.json` sidecar schema parsed directly by `os_app_plan_auto_zooms_json`.
public struct CursorSidecarV2Sample: Codable, Equatable, Sendable {
    public let timeMs: Double
    public let cx: Double
    public let cy: Double
    public let visible: Bool
    public let interactionType: String
    public let cursorType: String?

    public init(
        timeMs: Double,
        cx: Double,
        cy: Double,
        visible: Bool = true,
        interactionType: String = "move",
        cursorType: String? = nil
    ) {
        self.timeMs = timeMs
        self.cx = cx
        self.cy = cy
        self.visible = visible
        self.interactionType = interactionType
        self.cursorType = cursorType
    }

    enum CodingKeys: String, CodingKey {
        case timeMs, cx, cy, visible, interactionType, cursorType
        case cursorTypeSnake = "cursor_type"
        case shape
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.timeMs = try c.decode(Double.self, forKey: .timeMs)
        self.cx = try c.decode(Double.self, forKey: .cx)
        self.cy = try c.decode(Double.self, forKey: .cy)
        self.visible = (try? c.decode(Bool.self, forKey: .visible)) ?? true
        self.interactionType = (try? c.decode(String.self, forKey: .interactionType)) ?? "move"
        self.cursorType = (try? c.decodeIfPresent(String.self, forKey: .cursorType))
            ?? (try? c.decodeIfPresent(String.self, forKey: .cursorTypeSnake))
            ?? (try? c.decodeIfPresent(String.self, forKey: .shape))
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(timeMs, forKey: .timeMs)
        try c.encode(cx, forKey: .cx)
        try c.encode(cy, forKey: .cy)
        try c.encode(visible, forKey: .visible)
        try c.encode(interactionType, forKey: .interactionType)
        try c.encodeIfPresent(cursorType, forKey: .cursorType)
    }
}

public struct CursorSidecarV2File: Codable, Equatable, Sendable {
    public let version: Int
    public let provider: String
    public let samples: [CursorSidecarV2Sample]

    public init(version: Int = 2, provider: String = "native", samples: [CursorSidecarV2Sample]) {
        self.version = version
        self.provider = provider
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
    public let fps: Double
    public let cursorSamples: [RecordedCursorSample]
    public let sourceTitle: String
    public let appendToCurrentProject: Bool

    public init(
        videoURL: URL,
        cursorURL: URL? = nil,
        webcamURL: URL? = nil,
        durationSec: Double,
        width: UInt32,
        height: UInt32,
        fps: Double = 60.0,
        cursorSamples: [RecordedCursorSample] = [],
        sourceTitle: String = "Screen Recording",
        appendToCurrentProject: Bool = false
    ) {
        self.videoURL = videoURL
        self.cursorURL = cursorURL
        self.webcamURL = webcamURL
        self.durationSec = durationSec
        self.width = width
        self.height = height
        self.fps = fps
        self.cursorSamples = cursorSamples
        self.sourceTitle = sourceTitle
        self.appendToCurrentProject = appendToCurrentProject
    }
}

/// Pure exclusion resolver enforcing the macOS 26+ HUD rule:
/// OpenScreen never uses `NSWindow.sharingType = .none`; instead own HUD/Notes/Camera/Countdown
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

/// Non-destructive macOS desktop-icon hider that covers desktop icons with a borderless,
/// click-through wallpaper backdrop at `desktopIconWindow + 1` (below normal app windows & Dock,
/// above Finder desktop icons) during active recording, without touching Finder defaults or restarting Finder.
@MainActor
public final class DesktopIconsOverlayController: ObservableObject {
    public static let shared = DesktopIconsOverlayController()

    private final class WindowHolder: @unchecked Sendable {
        var windows: [NSWindow] = []
    }

    @Published public private(set) var isActive: Bool = false
    private let holder = WindowHolder()

    public static var overlayWindowLevel: NSWindow.Level {
        NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.desktopIconWindow)) + 1)
    }

    public init() {}

    deinit {
        let holder = self.holder
        Task { @MainActor in
            for win in holder.windows {
                win.orderOut(nil)
                win.close()
            }
            holder.windows.removeAll()
        }
    }

    public func show(for screens: [NSScreen] = NSScreen.screens) {
        hide()
        guard !screens.isEmpty else { return }
        var created: [NSWindow] = []
        for screen in screens {
            let frame = screen.frame
            let win = NSWindow(
                contentRect: frame,
                styleMask: [.borderless],
                backing: .buffered,
                defer: false,
                screen: screen
            )
            win.level = Self.overlayWindowLevel
            win.isOpaque = true
            win.hasShadow = false
            win.ignoresMouseEvents = true
            win.isReleasedWhenClosed = false
            win.backgroundColor = NSColor(srgbRed: 0.08, green: 0.10, blue: 0.14, alpha: 1.0)
            win.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]

            if let wallpaperURL = NSWorkspace.shared.desktopImageURL(for: screen),
               let wallpaperImage = NSImage(contentsOf: wallpaperURL) {
                if let cgImage = wallpaperImage.cgImage(forProposedRect: nil, context: nil, hints: nil) {
                    let backdrop = NSView(frame: NSRect(origin: .zero, size: frame.size))
                    backdrop.autoresizingMask = [.width, .height]
                    backdrop.wantsLayer = true
                    backdrop.layer?.contents = cgImage
                    backdrop.layer?.contentsGravity = .resizeAspectFill
                    backdrop.layer?.masksToBounds = true
                    win.contentView = backdrop
                } else {
                    let imageView = NSImageView(frame: NSRect(origin: .zero, size: frame.size))
                    imageView.autoresizingMask = [.width, .height]
                    imageView.imageScaling = .scaleProportionallyUpOrDown
                    imageView.image = wallpaperImage
                    win.contentView = imageView
                }
            } else {
                let backdrop = NSView(frame: NSRect(origin: .zero, size: frame.size))
                backdrop.autoresizingMask = [.width, .height]
                win.contentView = backdrop
            }
            win.setFrame(frame, display: true)
            win.orderFront(nil)
            created.append(win)
        }
        holder.windows = created
        isActive = !created.isEmpty
    }

    public func hide() {
        for win in holder.windows {
            win.orderOut(nil)
            win.close()
        }
        holder.windows.removeAll()
        isActive = false
    }
}

@MainActor
public final class NativeScreenCaptureManager: NSObject, ObservableObject {
    public static let shared = NativeScreenCaptureManager()

    @Published public private(set) var availableSources: [CaptureSourceDescriptor] = []
    @Published public var selectedSource: CaptureSourceDescriptor?
    @Published public private(set) var isRecording: Bool = false
    @Published public private(set) var isPaused: Bool = false
    @Published public private(set) var isSaving: Bool = false
    @Published public private(set) var elapsedSeconds: TimeInterval = 0
    @Published public var captureSystemAudio: Bool = false
    @Published public var captureMicrophone: Bool = false
    @Published public var captureWebcam: Bool = false
    @Published public var captureEditableCursor: Bool = true
    @Published public var hideDesktopIcons: Bool = UserDefaults.standard.bool(forKey: "openscreen-hide-desktop-icons") {
        didSet {
            UserDefaults.standard.set(hideDesktopIcons, forKey: "openscreen-hide-desktop-icons")
        }
    }
    @Published public var appendToCurrentProjectOnStop: Bool = false
    @Published public private(set) var lastOutputURL: URL?
    @Published public private(set) var lastSession: CapturedSessionResult?
    @Published public private(set) var lastError: String?

    /// Window numbers of HUD, Notes, FloatingCameraPreview, and Countdown excluded via `SCContentFilter(excludingWindows:)`.
    public var ownExcludedWindowIDsProvider: () -> [UInt32] = { [] }
    public var onRecordingFinished: ((URL) -> Void)?
    public var onSessionCompleted: ((CapturedSessionResult) -> Void)?
    public var onRecordingCancelled: ((Bool) -> Void)?

    private var stream: SCStream?
    private let writerSink = CaptureWriterSink()
    private var timer: Timer?
    private var cursorTimer: Timer?
    private var clickMonitor: Any?
    private var cursorSamples: [RecordedCursorSample] = []
    private var captureBounds: CGRect = CGRect(x: 0, y: 0, width: 1920, height: 1080)
    private var captureTargetSize: (width: Int, height: Int) = (1920, 1080)
    private var recordingStartTime: Date?
    private var pausedStartedAt: Date?
    private var totalPausedDuration: TimeInterval = 0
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
                        title: LocalizationManager.shared.string("rec.picker.systemSource"),
                        subtitle: LocalizationManager.shared.string("rec.picker.systemSharing"),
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
            let i18n = LocalizationManager.shared
            var sources: [CaptureSourceDescriptor] = []

            for (idx, disp) in content.displays.enumerated() {
                let thumb = await captureThumbnail(display: disp, excluding: [])
                sources.append(
                    CaptureSourceDescriptor(
                        id: "screen:\(disp.displayID)",
                        kind: .display,
                        title: content.displays.count == 1
                            ? i18n.string("rec.picker.entireScreen")
                            : "\(i18n.string("rec.picker.display")) \(idx + 1)",
                        subtitle: "\(disp.width) × \(disp.height)",
                        displayID: disp.displayID,
                        windowID: nil,
                        width: disp.width,
                        height: disp.height,
                        thumbnail: thumb
                    )
                )
            }

            let ownIDs = Set(ownExcludedWindowIDsProvider())
            var windowCount = 0
            for win in content.windows {
                guard !ownIDs.contains(win.windowID) else { continue }
                let title = (win.title ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                let appName = win.owningApplication?.applicationName ?? i18n.string("rec.picker.window")
                guard !title.isEmpty, win.frame.width >= 100, win.frame.height >= 100 else { continue }
                let thumb: NSImage? = windowCount < 12 ? await captureThumbnail(window: win) : nil
                windowCount += 1
                sources.append(
                    CaptureSourceDescriptor(
                        id: "window:\(win.windowID)",
                        kind: .window,
                        title: title,
                        subtitle: "\(appName) · \(Int(win.frame.width))×\(Int(win.frame.height))",
                        displayID: nil,
                        windowID: win.windowID,
                        width: Int(win.frame.width),
                        height: Int(win.frame.height),
                        thumbnail: thumb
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

    private func captureThumbnail(display: SCDisplay, excluding: [SCWindow]) async -> NSImage? {
        if #available(macOS 14.0, *) {
            let filter = SCContentFilter(display: display, excludingWindows: excluding)
            let cfg = SCStreamConfiguration()
            cfg.width = 320
            cfg.height = 180
            cfg.showsCursor = false
            if let cgImg = try? await SCScreenshotManager.captureImage(contentFilter: filter, configuration: cfg) {
                return NSImage(cgImage: cgImg, size: NSSize(width: 320, height: 180))
            }
        }
        return nil
    }

    private func captureThumbnail(window: SCWindow) async -> NSImage? {
        if #available(macOS 14.0, *) {
            let filter = SCContentFilter(desktopIndependentWindow: window)
            let cfg = SCStreamConfiguration()
            cfg.width = 320
            cfg.height = 180
            cfg.showsCursor = false
            if let cgImg = try? await SCScreenshotManager.captureImage(contentFilter: filter, configuration: cfg) {
                return NSImage(cgImage: cgImg, size: NSSize(width: 320, height: 180))
            }
        }
        return nil
    }

    public func startRecording(outputDirectory: URL? = nil, appendToCurrentProject: Bool? = nil) async {
        guard !isRecording, !isSaving else { return }
        if let appendToCurrentProject {
            self.appendToCurrentProjectOnStop = appendToCurrentProject
        }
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

            let dir = outputDirectory ?? AppServicesStore.shared.recordingsDirectory
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let stamp = Int(Date().timeIntervalSince1970 * 1000)
            let outputURL = dir.appendingPathComponent("recording-\(stamp).mp4")
            let webcamURL = dir.appendingPathComponent("recording-\(stamp)-webcam.mp4")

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

            if captureWebcam {
                WebcamCaptureManager.shared.startRecordingWebcam(to: webcamURL)
            }

            let scStream = SCStream(filter: filter, configuration: config, delegate: self)
            try scStream.addStreamOutput(self, type: .screen, sampleHandlerQueue: writerQueue)
            if captureSystemAudio {
                try scStream.addStreamOutput(self, type: .audio, sampleHandlerQueue: writerQueue)
            }
            if #available(macOS 15.0, *), captureMicrophone {
                try? scStream.addStreamOutput(self, type: .microphone, sampleHandlerQueue: writerQueue)
            }
            if hideDesktopIcons {
                DesktopIconsOverlayController.shared.show()
            }
            try await scStream.startCapture()

            self.stream = scStream
            self.isRecording = true
            self.isPaused = false
            self.elapsedSeconds = 0
            self.totalPausedDuration = 0
            self.pausedStartedAt = nil
            self.recordingStartTime = Date()
            self.lastError = nil

            startTimersAndCursorSampling()
        } catch {
            DesktopIconsOverlayController.shared.hide()
            lastError = error.localizedDescription
        }
    }

    public func togglePause() {
        guard isRecording else { return }
        if isPaused {
            if let ps = pausedStartedAt {
                totalPausedDuration += Date().timeIntervalSince(ps)
            }
            pausedStartedAt = nil
            isPaused = false
            writerSink.setPaused(false)
            WebcamCaptureManager.shared.setWebcamRecordingPaused(false)
        } else {
            pausedStartedAt = Date()
            isPaused = true
            writerSink.setPaused(true)
            WebcamCaptureManager.shared.setWebcamRecordingPaused(true)
        }
    }

    public func cancelRecording() async {
        guard isRecording else { return }
        let wasAppend = appendToCurrentProjectOnStop
        stopTimersAndCursorSampling()
        DesktopIconsOverlayController.shared.hide()
        isRecording = false
        isPaused = false
        appendToCurrentProjectOnStop = false

        if let stream {
            try? await stream.stopCapture()
        }
        stream = nil
        pendingPickerFilter = nil
        writerSink.cancel()
        WebcamCaptureManager.shared.cancelRecordingWebcam()

        if let outURL = lastOutputURL {
            try? FileManager.default.removeItem(at: outURL)
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: outURL.path + ".cursor.json"))
        }
        lastOutputURL = nil
        elapsedSeconds = 0
        onRecordingCancelled?(wasAppend)
    }

    public func restartRecording() async {
        let wasAppend = appendToCurrentProjectOnStop
        await cancelRecording()
        await startRecording(appendToCurrentProject: wasAppend)
    }

    public func stopRecording() async -> URL? {
        guard isRecording else { return nil }
        stopTimersAndCursorSampling()
        DesktopIconsOverlayController.shared.hide()
        isRecording = false
        isPaused = false
        isSaving = true
        defer { isSaving = false }

        if let stream {
            try? await stream.stopCapture()
        }
        stream = nil
        pendingPickerFilter = nil

        let outURL = lastOutputURL
        let appendFlag = appendToCurrentProjectOnStop
        appendToCurrentProjectOnStop = false

        await writerSink.finish(on: writerQueue)
        let webcamOutURL = await WebcamCaptureManager.shared.stopRecordingWebcam()

        if let outURL {
            let cursorURL = persistCursorSidecar(videoURL: outURL)
            let probed = await probeRecordedVideo(url: outURL)
            let session = CapturedSessionResult(
                videoURL: outURL,
                cursorURL: cursorURL,
                webcamURL: webcamOutURL,
                durationSec: max(0.25, probed.durationSec ?? elapsedSeconds),
                width: probed.width ?? UInt32(captureTargetSize.width),
                height: probed.height ?? UInt32(captureTargetSize.height),
                fps: probed.fps ?? 60.0,
                cursorSamples: cursorSamples,
                sourceTitle: selectedSource?.title ?? "Screen Recording",
                appendToCurrentProject: appendFlag
            )
            lastSession = session
            onRecordingFinished?(outURL)
            onSessionCompleted?(session)
        }
        return outURL
    }

    private func probeRecordedVideo(url: URL) async -> (durationSec: Double?, width: UInt32?, height: UInt32?, fps: Double?) {
        guard FileManager.default.fileExists(atPath: url.path) else { return (nil, nil, nil, nil) }
        let asset = AVURLAsset(url: url)
        let dur = try? await asset.load(.duration)
        let durSec = dur.map { CMTimeGetSeconds($0) }.flatMap { $0.isFinite && $0 > 0 ? $0 : nil }
        if let track = try? await asset.loadTracks(withMediaType: .video).first {
            let natural = (try? await track.load(.naturalSize)) ?? .zero
            let rate = (try? await track.load(.nominalFrameRate)) ?? 60
            let w = natural.width > 0 ? UInt32(natural.width.rounded()) : nil
            let h = natural.height > 0 ? UInt32(natural.height.rounded()) : nil
            return (durSec, w, h, rate > 0 ? Double(rate) : 60.0)
        }
        return (durSec, nil, nil, nil)
    }

    private func currentRecordingElapsedSec() -> TimeInterval {
        guard let start = recordingStartTime else { return 0 }
        let pausedExtra = pausedStartedAt.map { Date().timeIntervalSince($0) } ?? 0
        return max(0, Date().timeIntervalSince(start) - totalPausedDuration - pausedExtra)
    }

    private func startTimersAndCursorSampling() {
        cursorSamples.removeAll()
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 0.2, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.isRecording, !self.isPaused else { return }
                self.elapsedSeconds = self.currentRecordingElapsedSec()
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
        guard isRecording, !isPaused else { return }
        let screenPoint = NSEvent.mouseLocation
        let screenHeight = NSScreen.main?.frame.height ?? captureBounds.height
        let topDownY = screenHeight - screenPoint.y
        let nx = min(1.0, max(0.0, Double((screenPoint.x - captureBounds.minX) / max(1, captureBounds.width))))
        let ny = min(1.0, max(0.0, Double((topDownY - captureBounds.minY) / max(1, captureBounds.height))))
        cursorSamples.append(
            RecordedCursorSample(
                timeSec: currentRecordingElapsedSec(),
                nx: nx,
                ny: ny,
                clicked: clicked
            )
        )
    }

    private func persistCursorSidecar(videoURL: URL) -> URL? {
        guard !cursorSamples.isEmpty else { return nil }
        let cursorURL = URL(fileURLWithPath: videoURL.path + ".cursor.json")
        let v2 = CursorSidecarV2File(
            version: 2,
            provider: "native",
            samples: cursorSamples.map {
                CursorSidecarV2Sample(
                    timeMs: $0.timeSec * 1000.0,
                    cx: $0.nx,
                    cy: $0.ny,
                    visible: true,
                    interactionType: $0.clicked ? "click" : "move"
                )
            }
        )
        if let data = try? JSONEncoder().encode(v2) {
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
            DesktopIconsOverlayController.shared.hide()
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
    private var paused: Bool = false

    func configure(writer: AVAssetWriter, videoInput: AVAssetWriterInput, audioInput: AVAssetWriterInput?) {
        lock.lock()
        self.assetWriter = writer
        self.videoInput = videoInput
        self.audioInput = audioInput
        self.firstSamplePTS = nil
        self.paused = false
        lock.unlock()
    }

    func setPaused(_ p: Bool) {
        lock.lock()
        paused = p
        lock.unlock()
    }

    func append(sampleBuffer: CMSampleBuffer, type: SCStreamOutputType) {
        guard sampleBuffer.isValid else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)

        lock.lock()
        if paused {
            lock.unlock()
            return
        }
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

    func cancel() {
        lock.lock()
        let writer = assetWriter
        assetWriter = nil
        videoInput = nil
        audioInput = nil
        firstSamplePTS = nil
        paused = false
        lock.unlock()
        writer?.cancelWriting()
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
        paused = false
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

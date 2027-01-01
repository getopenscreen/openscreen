import AppKit
import ApplicationServices
import AVFoundation
import Carbon
import CoreAudio
import CoreGraphics
import CoreMedia
import CoreVideo
import Foundation
import OpenScreenCoreBridge
import os
import QuartzCore
import ScreenCaptureKit

private let captureLogger = Logger(subsystem: "com.getopenscreen.app", category: "ScreenCapture")

private func logCaptureInfo(_ message: String) {
    captureLogger.info("\(message, privacy: .public)")
    fputs("[OpenScreen][ScreenCapture] \(message)\n", stderr)
}

func logCaptureWarning(_ message: String) {
    captureLogger.warning("\(message, privacy: .public)")
    fputs("[OpenScreen][ScreenCapture][WARN] \(message)\n", stderr)
}

private func logCaptureError(_ message: String) {
    captureLogger.error("\(message, privacy: .public)")
    fputs("[OpenScreen][ScreenCapture][ERROR] \(message)\n", stderr)
}

private final class CaptureUncheckedSendableBox<Value>: @unchecked Sendable {
    let value: Value
    init(_ value: Value) {
        self.value = value
    }
}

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
    public let markersURL: URL?
    public let keystrokesURL: URL?
    public let webcamURL: URL?
    public let webcamWidth: UInt32?
    public let webcamHeight: UInt32?
    public let durationSec: Double
    public let width: UInt32
    public let height: UInt32
    public let fps: Double
    public let cursorSamples: [RecordedCursorSample]
    public let markers: [SidecarMarkerEntryDTO]
    public let sourceTitle: String
    public let appendToCurrentProject: Bool
    /// True when system audio was off in the UI, so loopback was captured exclusively into
    /// `-system.wav` as AEC3 reference and the imported clip must mute `sound.others`.
    public let aecReferenceOnly: Bool
    /// True when Echo Cancellation was pre-enabled in recording prefs with microphone active.
    public let echoCancellationPreEnabled: Bool

    public init(
        videoURL: URL,
        cursorURL: URL? = nil,
        markersURL: URL? = nil,
        keystrokesURL: URL? = nil,
        webcamURL: URL? = nil,
        webcamWidth: UInt32? = nil,
        webcamHeight: UInt32? = nil,
        durationSec: Double,
        width: UInt32,
        height: UInt32,
        fps: Double = 60.0,
        cursorSamples: [RecordedCursorSample] = [],
        markers: [SidecarMarkerEntryDTO] = [],
        sourceTitle: String = "Screen Recording",
        appendToCurrentProject: Bool = false,
        aecReferenceOnly: Bool = false,
        echoCancellationPreEnabled: Bool = false
    ) {
        self.videoURL = videoURL
        self.cursorURL = cursorURL
        self.markersURL = markersURL
        self.keystrokesURL = keystrokesURL
        self.webcamURL = webcamURL
        self.webcamWidth = webcamWidth
        self.webcamHeight = webcamHeight
        self.durationSec = durationSec
        self.width = width
        self.height = height
        self.fps = fps
        self.cursorSamples = cursorSamples
        self.markers = markers
        self.sourceTitle = sourceTitle
        self.appendToCurrentProject = appendToCurrentProject
        self.aecReferenceOnly = aecReferenceOnly
        self.echoCancellationPreEnabled = echoCancellationPreEnabled
    }
}

/// Pure exclusion resolver enforcing the macOS 26+ HUD rule:
/// OpenScreen never uses `NSWindow.sharingType = .none`; instead own HUD/Notes/Camera/Countdown
/// windows are excluded via `SCContentFilter(display:excludingWindows:)`.
public enum CaptureExclusionResolver {
    // The system picker supplies the final filter, bypassing our legacy SCContentFilter.
    // Exclude the app as well as existing panels so overlays opened after selection
    // (e.g. the webcam) stay out of display recordings. Keep the picker's TCC grant.
    @available(macOS 14.0, *)
    static func pickerConfiguration(
        basedOn current: SCContentSharingPickerConfiguration,
        ownWindowIDs: [UInt32],
        bundleID: String?
    ) -> SCContentSharingPickerConfiguration {
        // Swift's empty initializer only allows a single window on macOS 27.
        // Preserve the shared picker's modes, including full display capture.
        var configuration = current
        configuration.excludedWindowIDs = ownWindowIDs.map { Int($0) }
        if let bundleID, !bundleID.isEmpty {
            configuration.excludedBundleIDs = [bundleID]
        }
        return configuration
    }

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
    case recordingFailed(String)
    /// Already worded for the user.
    case notEnoughSpace(String)

    public var errorDescription: String? {
        switch self {
        case .noDisplayAvailable: return "No shareable display found."
        case let .sourceNotFound(id): return "Capture source '\(id)' is no longer available."
        case let .writerSetupFailed(msg): return "AVAssetWriter failed: \(msg)"
        case let .recordingFailed(msg): return "Screen recording failed: \(msg)"
        case let .notEnoughSpace(msg): return msg
        }
    }
}

/// Strictly increasing video PTS gate (ported from v2.5 `VideoTimestampGate`).
/// `AVAssetWriter` fails the entire recording (`-11800 / -16364`) if any video frame has a
/// presentation timestamp equal to or earlier than the previous appended frame (common across
/// pause/resume boundaries).
public struct CaptureVideoTimestampGate: Equatable, Sendable {
    public enum Verdict: Equatable, Sendable {
        case admit
        case invalid
        case notAfterPrevious(previous: CMTime)
    }

    public private(set) var lastRecorded: CMTime?
    public private(set) var rejectedCount: Int = 0

    public init() {}

    public mutating func check(_ presentationTime: CMTime) -> Verdict {
        guard presentationTime.isValid, presentationTime.isNumeric else {
            rejectedCount += 1
            return .invalid
        }
        if let lastRecorded, CMTimeCompare(presentationTime, lastRecorded) <= 0 {
            rejectedCount += 1
            return .notAfterPrevious(previous: lastRecorded)
        }
        return .admit
    }

    public mutating func record(_ presentationTime: CMTime) {
        lastRecorded = presentationTime
    }
}

/// Proportional Retina pixel sizing, dynamic bitrate, and keyframe interval (ported from v2.5 `CaptureSizing`).
public enum CaptureSizing {
    public static let maxCaptureWidth = 3840
    public static let maxCaptureHeight = 2160

    public static func captureOutputSize(
        contentSize: CGSize,
        pointPixelScale: CGFloat,
        maxWidth: Int = maxCaptureWidth,
        maxHeight: Int = maxCaptureHeight
    ) -> (width: Int, height: Int) {
        let ceilingWidth = evenFloor(max(2, maxWidth))
        let ceilingHeight = evenFloor(max(2, maxHeight))

        let scale = pointPixelScale.isFinite && pointPixelScale > 0 ? pointPixelScale : 1
        let pixelWidth = contentSize.width.isFinite ? contentSize.width * scale : 0
        let pixelHeight = contentSize.height.isFinite ? contentSize.height * scale : 0
        guard pixelWidth >= 1, pixelHeight >= 1 else {
            return (ceilingWidth, ceilingHeight)
        }

        let fit = min(1, min(CGFloat(ceilingWidth) / pixelWidth, CGFloat(ceilingHeight) / pixelHeight))
        return (
            evenFloor(Int((pixelWidth * fit).rounded())),
            evenFloor(Int((pixelHeight * fit).rounded()))
        )
    }

    public static func evenFloor(_ value: Int) -> Int {
        let clamped = max(2, value)
        return clamped - (clamped % 2)
    }

    public static func defaultVideoBitrate(width: Int, height: Int, fps: Int) -> Int {
        let bitsPerPixel = 0.1
        let pixelsPerSecond = Double(max(1, width)) * Double(max(1, height)) * Double(max(1, fps))
        return min(max(Int(pixelsPerSecond * bitsPerPixel), 2_000_000), 60_000_000)
    }

    public static func videoKeyFrameInterval(fps: Int) -> Int {
        max(1, fps)
    }
}

/// Canonical BT.709 color tagging matching v2.5 `VideoColor.swift` and the Rust compositor.
public enum CaptureVideoColor {
    public static var captureYCbCrMatrix: CFString {
        kCVImageBufferYCbCrMatrix_ITU_R_709_2
    }

    public static let videoColorProperties: [String: String] = [
        AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
        AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
        AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
    ]
}

public enum CaptureMicrophoneChoice: Equatable, Sendable {
    case unsupported
    case noInput
    case device(String?)
}

/// Resolves the user's selected microphone against live `AVCaptureDevice` audio inputs
/// (ported from v2.5 `MicrophoneDeviceSelection.swift`, guarding against #995 zero-input hangs).
public enum CaptureMicrophoneSelection {
    public static func resolveDeviceID(
        deviceID: String?,
        deviceName: String?,
        devices: [(id: String, name: String)]
    ) -> String? {
        if let id = deviceID?.trimmingCharacters(in: .whitespacesAndNewlines),
           !id.isEmpty,
           id != "default",
           devices.contains(where: { $0.id == id }) {
            return id
        }
        guard let name = deviceName?.trimmingCharacters(in: .whitespacesAndNewlines),
              !name.isEmpty else {
            return nil
        }
        let exact = devices.filter { $0.name == name }
        if exact.count == 1 { return exact[0].id }
        return nil
    }

    public static func resolveCapture(
        supported: Bool,
        deviceID: String?,
        deviceName: String?,
        devices: [(id: String, name: String)]
    ) -> CaptureMicrophoneChoice {
        guard supported else { return .unsupported }
        guard !devices.isEmpty else { return .noInput }
        return .device(resolveDeviceID(deviceID: deviceID, deviceName: deviceName, devices: devices))
    }
}

/// ScreenCaptureKit frame readiness/status validation and pause PTS retiming helpers.
public enum CaptureSampleTimingHelper {
    /// Returns `true` iff `sampleBuffer` is valid, data-ready, backed by a real `CVImageBuffer`,
    /// carries a valid numeric PTS, and (when an `SCStreamFrameInfo.status` attachment is present)
    /// has status `.complete`. Status-only `.idle` / `.blank` / `.started` / `.stopped` / `.suspended`
    /// buffers from ScreenCaptureKit MUST be rejected before `AVAssetWriterInput.append`.
    public static func isCompleteScreenFrame(_ sampleBuffer: CMSampleBuffer) -> Bool {
        guard CMSampleBufferIsValid(sampleBuffer),
              CMSampleBufferDataIsReady(sampleBuffer),
              CMSampleBufferGetImageBuffer(sampleBuffer) != nil else {
            return false
        }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        guard pts.isValid, pts.isNumeric else {
            return false
        }
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(
            sampleBuffer,
            createIfNecessary: false
        ) as? [[SCStreamFrameInfo: Any]],
           let first = attachments.first,
           let rawValue = first[SCStreamFrameInfo.status],
           let intValue = (rawValue as? Int) ?? (rawValue as? NSNumber)?.intValue {
            return intValue == SCFrameStatus.complete.rawValue
        }
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(
            sampleBuffer,
            createIfNecessary: false
        ) as? [[String: Any]],
           let first = attachments.first,
           let rawValue = first[SCStreamFrameInfo.status.rawValue],
           let intValue = (rawValue as? Int) ?? (rawValue as? NSNumber)?.intValue {
            return intValue == SCFrameStatus.complete.rawValue
        }
        return true
    }

    /// Shifts a sample buffer's presentation and decode timestamps back by `offset` (accumulated
    /// pause duration). Drops the sample (`nil`) on timing copy error rather than letting an
    /// unshifted buffer jump ahead of the timeline.
    public static func retimedSampleBuffer(_ sampleBuffer: CMSampleBuffer, subtracting offset: CMTime) -> CMSampleBuffer? {
        guard offset.isValid, offset.isNumeric, CMTimeCompare(offset, .zero) != 0 else {
            return sampleBuffer
        }
        var timingCount: CMItemCount = 0
        let countStatus = CMSampleBufferGetSampleTimingInfoArray(
            sampleBuffer,
            entryCount: 0,
            arrayToFill: nil,
            entriesNeededOut: &timingCount
        )
        guard countStatus == noErr, timingCount > 0 else {
            logCaptureWarning("Unable to query sample timing entry count (status=\(countStatus), count=\(timingCount)).")
            return nil
        }

        var timing = Array(repeating: CMSampleTimingInfo(), count: timingCount)
        let fillStatus = CMSampleBufferGetSampleTimingInfoArray(
            sampleBuffer,
            entryCount: timingCount,
            arrayToFill: &timing,
            entriesNeededOut: nil
        )
        guard fillStatus == noErr else {
            logCaptureWarning("Unable to read sample timing info (status=\(fillStatus)).")
            return nil
        }

        for index in timing.indices {
            if timing[index].presentationTimeStamp.isValid && timing[index].presentationTimeStamp.isNumeric {
                timing[index].presentationTimeStamp = CMTimeSubtract(timing[index].presentationTimeStamp, offset)
            }
            if timing[index].decodeTimeStamp.isValid && timing[index].decodeTimeStamp.isNumeric {
                timing[index].decodeTimeStamp = CMTimeSubtract(timing[index].decodeTimeStamp, offset)
            }
        }

        var retimedBuffer: CMSampleBuffer?
        let copyStatus = CMSampleBufferCreateCopyWithNewTiming(
            allocator: kCFAllocatorDefault,
            sampleBuffer: sampleBuffer,
            sampleTimingEntryCount: timingCount,
            sampleTimingArray: &timing,
            sampleBufferOut: &retimedBuffer
        )
        guard copyStatus == noErr else {
            logCaptureWarning("Unable to copy sample buffer with retimed PTS (status=\(copyStatus)).")
            return nil
        }
        return retimedBuffer
    }
}

public protocol CaptureMixedAudioSink: AnyObject {
    var canAcceptMediaData: Bool { get }
    var isReadyForMoreMediaData: Bool { get }
    @discardableResult
    func append(_ sampleBuffer: CMSampleBuffer) -> Bool
}

public typealias CaptureTimelineClock = @Sendable () -> CMTime

/// One capture source on its own, next to the take that mixes them all: only the voice is
/// transcribed, the timeline draws the voice apart from the rest, and AEC3 cancels speaker echo
/// against the full-band 48 kHz reference.
/// Voice is 48 kHz mono PCM16; system is 48 kHz stereo PCM16.
/// A source that was off leaves an empty file, which says so.
final class CaptureSourceWav {
    private static let sampleRate = 48_000
    private let channels: Int
    private var file: FileHandle?
    private var bytes: UInt32 = 0

    private static func url(take: URL, source: String) -> URL {
        let stem = take.deletingPathExtension().lastPathComponent
        return take.deletingLastPathComponent().appendingPathComponent("\(stem)-\(source).wav")
    }

    /// Drops a take with the sounds kept next to it.
    static func removeTake(at take: URL) {
        for file in [take] + ["voice", "system", "voice-aec"].map({ url(take: take, source: $0) }) {
            try? FileManager.default.removeItem(at: file)
        }
    }

    init(take: URL, source: String) {
        self.channels = (source == "system") ? 2 : 1
        let alone = Self.url(take: take, source: source)
        // Unknown length until `finish`: readers take a crashed take to its end.
        guard FileManager.default.createFile(atPath: alone.path, contents: Self.header(.max, channels: self.channels)),
              let file = try? FileHandle(forWritingTo: alone) else {
            logCaptureWarning("Could not keep the \(source) sound apart.")
            return
        }
        _ = try? file.seekToEnd()
        self.file = file
    }

    /// Writes interleaved 48 kHz stereo Float32 samples: downmixes stereo pairs to 48 kHz mono PCM16
    /// for voice (`channels == 1`), or preserves 48 kHz stereo PCM16 for system (`channels == 2`).
    func write(_ samples: [Float]) {
        guard let file else { return }
        var pcm: Data
        if channels == 2 {
            pcm = Data(capacity: samples.count * 2)
            for s in samples {
                let q = Int16(min(max(s, -1), 1) * 32_767).littleEndian
                withUnsafeBytes(of: q) { pcm.append(contentsOf: $0) }
            }
        } else {
            let frames = samples.count / 2
            pcm = Data(capacity: frames * 2)
            for frame in 0..<frames {
                let mean = (samples[frame * 2] + samples[frame * 2 + 1]) * 0.5
                let q = Int16(min(max(mean, -1), 1) * 32_767).littleEndian
                withUnsafeBytes(of: q) { pcm.append(contentsOf: $0) }
            }
        }
        do {
            try file.write(contentsOf: pcm)
            bytes &+= UInt32(pcm.count)
        } catch {
            logCaptureWarning("A sound is no longer kept apart: \(error.localizedDescription)")
            finish()
        }
    }

    func finish() {
        guard let file else { return }
        self.file = nil
        try? file.seek(toOffset: 0)
        try? file.write(contentsOf: Self.header(bytes, channels: channels))
        try? file.close()
    }

    private static func header(_ bytes: UInt32, channels: Int) -> Data {
        var data = Data()
        func number<T: FixedWidthInteger>(_ value: T) {
            withUnsafeBytes(of: value.littleEndian) { data.append(contentsOf: $0) }
        }
        let ch = UInt16(channels)
        let blockAlign = ch * 2
        data.append(contentsOf: "RIFF".utf8)
        number(bytes == .max ? bytes : bytes + 36)
        data.append(contentsOf: "WAVEfmt ".utf8)
        number(UInt32(16))
        number(UInt16(1))
        number(ch)
        number(UInt32(sampleRate))
        number(UInt32(sampleRate) * UInt32(blockAlign))
        number(blockAlign)
        number(UInt16(16))
        data.append(contentsOf: "data".utf8)
        number(bytes)
        return data
    }
}

/// Mixes ScreenCaptureKit `.audio` (system audio, typically 48 kHz non-interleaved stereo Float32)
/// and `.microphone` (often mono 24-bit integer or Float32 at device sample rate, #709) onto a
/// single strictly monotonic 48 kHz stereo Int16 PCM timeline feeding ONE AAC `AVAssetWriterInput`
/// (ported from battle-tested v2.5 `AudioTrackMixer.swift`).
///
/// A single mixed stereo AAC track ensures both `LiveAudioEngine` (`AVAudioFile(forReading:)`,
/// which reads audio track 0) and the Rust export compositor play both system audio and mic in sync,
/// and eliminates PTS collisions and channel/sample-format mismatches between audio outputs.
public final class CaptureAudioTrackMixer {
    public enum Source: Int, CaseIterable, Sendable {
        case system = 0
        case microphone = 1
    }

    public struct DeliveryReport: Equatable, Sendable {
        public let trackSeconds: Double
        public let undeliveredSeconds: Double
        public let longestHoleSeconds: Double
        public let droppedSeconds: Double
        public let trimmedSeconds: Double
    }

    private enum MixFormat {
        static let sampleRate = 48_000
        static let channelCount = 2
        static let bytesPerFrame = channelCount * MemoryLayout<Int16>.size
        static let chunkFrames = sampleRate / 100 // 10 ms
        static let emissionGraceFrames = sampleRate / 4 // 250 ms
        static let queueStallFrames = sampleRate / 10 // 100 ms
        static let maxSilencePadFrames = sampleRate * 2 // 2 s
        static let maxPendingChunks = 500 // 5 s
        static let finalFlushTimeout = 5.0
    }

    private let input: CaptureMixedAudioSink
    private let clock: CaptureTimelineClock
    private let includesSystemAudio: Bool
    private let includesMicrophone: Bool
    private let captureAecReference: Bool
    private let microphoneGain: Float
    private let outputFormatDescription: CMAudioFormatDescription?

    /// Each source alone, in `Source` order.
    private let alone: [CaptureSourceWav]
    private var sources = [SourceTimeline](repeating: SourceTimeline(), count: Source.allCases.count)
    private var anchor: CMTime?
    private var cursor: Int64 = 0
    private var deliveredThroughFrame = [Int64?](repeating: nil, count: Source.allCases.count)
    private var undeliveredFrames = [Int64](repeating: 0, count: Source.allCases.count)
    private var longestHoleFrames = [Int64](repeating: 0, count: Source.allCases.count)
    private var lastPassFrame: Int64?
    private var pending: [CMSampleBuffer] = []
    private var didWarnAboutBacklog = false
    private var didWarnAboutDecode: Set<Int> = []

    public init(
        input: CaptureMixedAudioSink,
        includesSystemAudio: Bool,
        includesMicrophone: Bool,
        microphoneGain: Double = 1.4,
        take: URL? = nil,
        captureAecReference: Bool = false,
        clock: @escaping CaptureTimelineClock
    ) {
        self.input = input
        self.alone = take.map { url in ["system", "voice"].map { CaptureSourceWav(take: url, source: $0) } } ?? []
        self.clock = clock
        self.includesSystemAudio = includesSystemAudio
        self.includesMicrophone = includesMicrophone
        self.captureAecReference = captureAecReference
        let sanitized = microphoneGain.isFinite ? max(0, microphoneGain) : 1
        self.microphoneGain = Float(sanitized)
        self.outputFormatDescription = Self.makeOutputFormatDescription()
    }

    public func beginTimeline(at sessionStart: CMTime) {
        guard anchor == nil, sessionStart.isValid, sessionStart.isNumeric else {
            return
        }
        anchor = CMTimeConvertScale(
            sessionStart,
            timescale: CMTimeScale(MixFormat.sampleRate),
            method: .roundHalfAwayFromZero
        )
    }

    public func ingest(_ sampleBuffer: CMSampleBuffer, from source: Source) {
        guard includes(source), let anchor else {
            return
        }
        let presentationTime = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        guard presentationTime.isValid, presentationTime.isNumeric else {
            return
        }
        let startFrame = frameIndex(of: presentationTime, from: anchor)
        guard let frames = decodeInterleavedStereo(
            sampleBuffer,
            gain: gain(for: source),
            presentationTime: presentationTime,
            anchor: anchor,
            startFrame: startFrame
        ),
              !frames.isEmpty else {
            warnAboutDecodeFailure(source, sampleBuffer)
            return
        }

        let now = clock()
        discountQueueStall(until: now)
        noteDelivery(source, from: startFrame, frameCount: Int64(frames.count / MixFormat.channelCount))
        sources[source.rawValue].ingest(frames, atFrame: startFrame)
        sources[source.rawValue].lastDeliveryFrame = frameIndex(of: now, from: anchor)
        drain(upTo: now, grace: Int64(MixFormat.emissionGraceFrames))
    }

    public func tick() {
        guard anchor != nil else {
            return
        }
        let now = clock()
        discountQueueStall(until: now)
        drain(upTo: now, grace: Int64(MixFormat.emissionGraceFrames))
    }

    public func finish(atSourceTime end: CMTime) {
        if anchor != nil {
            drain(upTo: end, grace: 0)
            closeDeliveryHoles()
        }
        alone.forEach { $0.finish() }
        flushPending(force: true)
    }

    public func deliveryReport(for source: Source) -> DeliveryReport {
        DeliveryReport(
            trackSeconds: seconds(cursor),
            undeliveredSeconds: seconds(undeliveredFrames[source.rawValue]),
            longestHoleSeconds: seconds(longestHoleFrames[source.rawValue]),
            droppedSeconds: seconds(sources[source.rawValue].droppedFrames),
            trimmedSeconds: seconds(sources[source.rawValue].trimmedFrames)
        )
    }

    private func discountQueueStall(until now: CMTime) {
        guard let anchor, now.isValid, now.isNumeric else {
            return
        }
        let nowFrame = frameIndex(of: now, from: anchor)
        if let lastPassFrame, nowFrame - lastPassFrame > Int64(MixFormat.queueStallFrames) {
            let stall = nowFrame - lastPassFrame - Int64(MixFormat.chunkFrames)
            for index in sources.indices {
                sources[index].lastDeliveryFrame += stall
            }
        }
        lastPassFrame = nowFrame
    }

    private func warnAboutDecodeFailure(_ source: Source, _ sampleBuffer: CMSampleBuffer) {
        guard !didWarnAboutDecode.contains(source.rawValue) else { return }
        didWarnAboutDecode.insert(source.rawValue)

        var description = "unknown format"
        if let formatDescription = CMSampleBufferGetFormatDescription(sampleBuffer),
           let asbd = CMAudioFormatDescriptionGetStreamBasicDescription(formatDescription)?.pointee {
            let interleaving = (asbd.mFormatFlags & kAudioFormatFlagIsNonInterleaved) != 0
                ? "non-interleaved" : "interleaved"
            description = "\(asbd.mSampleRate) Hz, \(asbd.mChannelsPerFrame) ch, \(asbd.mBitsPerChannel)-bit, \(interleaving)"
        }
        logCaptureWarning("Could not decode \(source == .system ? "system" : "microphone") audio (\(description)).")
    }

    private func noteDelivery(_ source: Source, from startFrame: Int64, frameCount: Int64) {
        let index = source.rawValue
        let start = max(0, startFrame)
        let previousEnd = deliveredThroughFrame[index] ?? 0
        if start > previousEnd {
            let hole = start - previousEnd
            undeliveredFrames[index] += hole
            longestHoleFrames[index] = max(longestHoleFrames[index], hole)
        }
        deliveredThroughFrame[index] = max(previousEnd, startFrame + frameCount)
    }

    private func closeDeliveryHoles() {
        for source in Source.allCases where includes(source) {
            let index = source.rawValue
            let tail = cursor - (deliveredThroughFrame[index] ?? 0)
            if tail > 0 {
                undeliveredFrames[index] += tail
                longestHoleFrames[index] = max(longestHoleFrames[index], tail)
            }
        }
    }

    private func seconds(_ frames: Int64) -> Double {
        Double(frames) / Double(MixFormat.sampleRate)
    }

    private func frameIndex(of time: CMTime, from anchor: CMTime) -> Int64 {
        CMTimeConvertScale(
            CMTimeSubtract(time, anchor),
            timescale: CMTimeScale(MixFormat.sampleRate),
            method: .roundHalfAwayFromZero
        ).value
    }

    private func includes(_ source: Source) -> Bool {
        switch source {
        case .system: return includesSystemAudio || (includesMicrophone && captureAecReference)
        case .microphone: return includesMicrophone
        }
    }

    private func gain(for source: Source) -> Float {
        switch source {
        case .system: return 1
        case .microphone: return microphoneGain
        }
    }

    private func drain(upTo limit: CMTime, grace: Int64) {
        guard let anchor, limit.isValid, limit.isNumeric else {
            return
        }
        let limitFrame = frameIndex(of: limit, from: anchor)

        while true {
            let chunkEnd = cursor + Int64(MixFormat.chunkFrames)
            guard chunkEnd <= limitFrame else {
                break
            }

            let live = sources.indices.filter { sources[$0].hasDelivered && !sources[$0].isStalled }
            let laggards = live.filter { sources[$0].endFrame < chunkEnd }
            if !laggards.isEmpty {
                guard laggards.allSatisfy({ limitFrame >= sources[$0].lastDeliveryFrame + grace }) else {
                    break
                }
                for index in laggards {
                    sources[index].isStalled = true
                }
            }

            emitChunk()
        }
    }

    private func emitChunk() {
        var mix = [Float](repeating: 0, count: MixFormat.chunkFrames * MixFormat.channelCount)
        for index in sources.indices {
            let source: Source = (index == Source.system.rawValue) ? .system : .microphone
            let mixIntoOutput = (source == .microphone) ? includesMicrophone : includesSystemAudio
            guard !alone.isEmpty else {
                if mixIntoOutput {
                    sources[index].drain(into: &mix, from: cursor, frameCount: MixFormat.chunkFrames)
                }
                continue
            }
            var own = [Float](repeating: 0, count: mix.count)
            sources[index].drain(into: &own, from: cursor, frameCount: MixFormat.chunkFrames)
            if includes(source) {
                alone[index].write(own)
            }
            if mixIntoOutput {
                for sample in mix.indices { mix[sample] += own[sample] }
            }
        }

        let presentationTime = CMTimeAdd(
            anchor ?? .zero,
            CMTime(value: cursor, timescale: CMTimeScale(MixFormat.sampleRate))
        )
        cursor += Int64(MixFormat.chunkFrames)

        guard let sampleBuffer = makeSampleBuffer(from: mix, at: presentationTime) else {
            return
        }
        pending.append(sampleBuffer)
        flushPending(force: false)
    }

    private func flushPending(force: Bool) {
        guard input.canAcceptMediaData else {
            pending.removeAll()
            return
        }
        while !pending.isEmpty && input.canAcceptMediaData && input.isReadyForMoreMediaData {
            if !input.append(pending.removeFirst()) {
                pending.removeAll()
                return
            }
        }
        if force {
            let deadline = Date().addingTimeInterval(MixFormat.finalFlushTimeout)
            while !pending.isEmpty {
                guard input.canAcceptMediaData else {
                    pending.removeAll()
                    return
                }
                if input.isReadyForMoreMediaData {
                    if !input.append(pending.removeFirst()) {
                        pending.removeAll()
                        return
                    }
                    continue
                }
                if Date() >= deadline {
                    logCaptureWarning("AAC audio input did not drain in time; dropped \(pending.count) trailing chunk(s).")
                    pending.removeAll()
                    break
                }
                Thread.sleep(forTimeInterval: 0.002)
            }
            return
        }
        guard pending.count > MixFormat.maxPendingChunks else {
            return
        }
        pending.removeFirst(pending.count - MixFormat.maxPendingChunks)
        if !didWarnAboutBacklog {
            didWarnAboutBacklog = true
            logCaptureWarning("AAC audio input stalled; dropped oldest queued audio chunks.")
        }
    }

    private func decodeInterleavedStereo(
        _ sampleBuffer: CMSampleBuffer,
        gain: Float,
        presentationTime: CMTime,
        anchor: CMTime,
        startFrame: Int64
    ) -> [Float]? {
        guard let formatDescription = CMSampleBufferGetFormatDescription(sampleBuffer),
              let streamDescription = CMAudioFormatDescriptionGetStreamBasicDescription(formatDescription) else {
            return nil
        }

        let asbd = streamDescription.pointee
        let sourceFrames = CMSampleBufferGetNumSamples(sampleBuffer)
        let sourceChannels = Int(asbd.mChannelsPerFrame)
        let bitsPerChannel = Int(asbd.mBitsPerChannel)
        let isFloat = (asbd.mFormatFlags & kAudioFormatFlagIsFloat) != 0
        let isNonInterleaved = (asbd.mFormatFlags & kAudioFormatFlagIsNonInterleaved) != 0
        let bytesPerSample = sourceChannels > 0 && asbd.mBytesPerFrame > 0
            ? Int(asbd.mBytesPerFrame) / (isNonInterleaved ? 1 : sourceChannels)
            : (bitsPerChannel + 7) / 8

        guard asbd.mFormatID == kAudioFormatLinearPCM,
              (asbd.mFormatFlags & kAudioFormatFlagIsBigEndian) == 0,
              sourceChannels > 0,
              asbd.mSampleRate > 0,
              sourceFrames > 0,
              isFloat
                ? (bitsPerChannel == 32 && bytesPerSample == 4)
                : ((8...32).contains(bitsPerChannel) && (1...4).contains(bytesPerSample)
                    && bitsPerChannel <= bytesPerSample * 8) else {
            return nil
        }

        let bufferCount = isNonInterleaved ? sourceChannels : 1
        let bufferList = AudioBufferList.allocate(maximumBuffers: bufferCount)
        defer { free(bufferList.unsafeMutablePointer) }

        var blockBuffer: CMBlockBuffer?
        let status = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            sampleBuffer,
            bufferListSizeNeededOut: nil,
            bufferListOut: bufferList.unsafeMutablePointer,
            bufferListSize: AudioBufferList.sizeInBytes(maximumBuffers: bufferCount),
            blockBufferAllocator: kCFAllocatorDefault,
            blockBufferMemoryAllocator: kCFAllocatorDefault,
            flags: kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment,
            blockBufferOut: &blockBuffer
        )
        guard status == noErr, blockBuffer != nil else {
            return nil
        }

        return withExtendedLifetime(blockBuffer) { () -> [Float]? in
            guard bufferList.count > 0 else { return nil }
            var readers: [ChannelReader] = []
            readers.reserveCapacity(MixFormat.channelCount)
            for channel in 0..<MixFormat.channelCount {
                let sourceChannel = min(channel, sourceChannels - 1)
                let buffer = isNonInterleaved
                    ? bufferList[min(sourceChannel, bufferList.count - 1)]
                    : bufferList[0]
                guard let data = buffer.mData else { return nil }
                readers.append(
                    ChannelReader(
                        base: UnsafeRawPointer(data),
                        sampleCount: Int(buffer.mDataByteSize) / bytesPerSample,
                        stride: isNonInterleaved ? 1 : sourceChannels,
                        start: isNonInterleaved ? 0 : sourceChannel,
                        bytesPerSample: bytesPerSample,
                        isFloat: isFloat,
                        padBits: bytesPerSample * 8 - bitsPerChannel,
                        isAlignedHigh: (asbd.mFormatFlags & kAudioFormatFlagIsAlignedHigh) != 0,
                        isSigned: (asbd.mFormatFlags & kAudioFormatFlagIsSignedInteger) != 0
                    )
                )
            }

            let targetFrames: Int
            if asbd.mSampleRate == Double(MixFormat.sampleRate) {
                targetFrames = sourceFrames
            } else {
                let duration: CMTime
                if let timescale = CMTimeScale(exactly: asbd.mSampleRate) {
                    duration = CMTime(value: Int64(sourceFrames), timescale: timescale)
                } else {
                    duration = CMTime(
                        seconds: Double(sourceFrames) / asbd.mSampleRate,
                        preferredTimescale: 1_000_000_000
                    )
                }
                // Round both endpoints on the same timeline grid. Rounding the length
                // independently can leave holes even when the source buffers touch.
                let endTime = CMTimeAdd(presentationTime, duration)
                let endFrame = frameIndex(of: endTime, from: anchor)
                targetFrames = max(1, Int(endFrame - startFrame))
            }
            let ratio = Double(sourceFrames) / Double(targetFrames)

            var output = [Float](repeating: 0, count: targetFrames * MixFormat.channelCount)
            for targetFrame in 0..<targetFrames {
                let sourceFrame = targetFrames == sourceFrames
                    ? targetFrame
                    : min(sourceFrames - 1, Int((Double(targetFrame) * ratio).rounded()))
                for channel in 0..<MixFormat.channelCount {
                    output[targetFrame * MixFormat.channelCount + channel] =
                        readers[channel].value(at: sourceFrame) * gain
                }
            }
            return output
        }
    }

    private func makeSampleBuffer(from mix: [Float], at presentationTime: CMTime) -> CMSampleBuffer? {
        guard let outputFormatDescription else { return nil }
        let frameCount = mix.count / MixFormat.channelCount
        guard frameCount > 0 else { return nil }

        var pcm = [Int16](repeating: 0, count: mix.count)
        for index in mix.indices {
            pcm[index] = Int16((min(max(mix[index], -1), 1) * 32_767).rounded())
        }

        let byteCount = pcm.count * MemoryLayout<Int16>.size
        var blockBuffer: CMBlockBuffer?
        var status = CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault,
            memoryBlock: nil,
            blockLength: byteCount,
            blockAllocator: kCFAllocatorDefault,
            customBlockSource: nil,
            offsetToData: 0,
            dataLength: byteCount,
            flags: kCMBlockBufferAssureMemoryNowFlag,
            blockBufferOut: &blockBuffer
        )
        guard status == kCMBlockBufferNoErr, let blockBuffer else { return nil }

        status = pcm.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else {
                return kCMBlockBufferBadPointerParameterErr
            }
            return CMBlockBufferReplaceDataBytes(
                with: base,
                blockBuffer: blockBuffer,
                offsetIntoDestination: 0,
                dataLength: byteCount
            )
        }
        guard status == kCMBlockBufferNoErr else { return nil }

        var timing = CMSampleTimingInfo(
            duration: CMTime(value: 1, timescale: CMTimeScale(MixFormat.sampleRate)),
            presentationTimeStamp: presentationTime,
            decodeTimeStamp: .invalid
        )
        var sampleSize = MixFormat.bytesPerFrame
        var sampleBuffer: CMSampleBuffer?
        guard CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault,
            dataBuffer: blockBuffer,
            formatDescription: outputFormatDescription,
            sampleCount: frameCount,
            sampleTimingEntryCount: 1,
            sampleTimingArray: &timing,
            sampleSizeEntryCount: 1,
            sampleSizeArray: &sampleSize,
            sampleBufferOut: &sampleBuffer
        ) == noErr else {
            return nil
        }
        return sampleBuffer
    }

    private static func makeOutputFormatDescription() -> CMAudioFormatDescription? {
        var asbd = AudioStreamBasicDescription(
            mSampleRate: Float64(MixFormat.sampleRate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked | kAudioFormatFlagsNativeEndian,
            mBytesPerPacket: UInt32(MixFormat.bytesPerFrame),
            mFramesPerPacket: 1,
            mBytesPerFrame: UInt32(MixFormat.bytesPerFrame),
            mChannelsPerFrame: UInt32(MixFormat.channelCount),
            mBitsPerChannel: 16,
            mReserved: 0
        )
        var formatDescription: CMAudioFormatDescription?
        guard CMAudioFormatDescriptionCreate(
            allocator: kCFAllocatorDefault,
            asbd: &asbd,
            layoutSize: 0,
            layout: nil,
            magicCookieSize: 0,
            magicCookie: nil,
            extensions: nil,
            formatDescriptionOut: &formatDescription
        ) == noErr else {
            return nil
        }
        return formatDescription
    }

    private struct ChannelReader {
        let base: UnsafeRawPointer
        let sampleCount: Int
        let stride: Int
        let start: Int
        let bytesPerSample: Int
        let isFloat: Bool
        let padBits: Int
        let isAlignedHigh: Bool
        let isSigned: Bool

        func value(at frame: Int) -> Float {
            let index = start + frame * stride
            guard index >= 0, index < sampleCount else { return 0 }
            let offset = index * bytesPerSample
            if isFloat {
                return base.loadUnaligned(fromByteOffset: offset, as: Float.self)
            }
            var word: UInt32 = 0
            for byte in 0..<bytesPerSample {
                let value = UInt32(base.load(fromByteOffset: offset + byte, as: UInt8.self))
                word |= value << UInt32(8 * (4 - bytesPerSample + byte))
            }
            if padBits > 0 && !isAlignedHigh {
                word <<= UInt32(padBits)
            }
            if !isSigned {
                word ^= 0x8000_0000
            }
            return Float(Int32(bitPattern: word)) / 2_147_483_648
        }
    }

    private struct SourceTimeline {
        private(set) var samples: [Float] = []
        private(set) var startFrame: Int64 = 0
        private(set) var hasDelivered = false
        var isStalled = false
        var lastDeliveryFrame: Int64 = 0
        private(set) var hasPlaced = false
        private(set) var droppedFrames: Int64 = 0
        private(set) var trimmedFrames: Int64 = 0

        var endFrame: Int64 { startFrame + Int64(samples.count / MixFormat.channelCount) }

        mutating func ingest(_ frames: [Float], atFrame frameIndex: Int64) {
            hasDelivered = true
            isStalled = false

            if samples.isEmpty {
                startFrame = frameIndex
                samples = frames
                return
            }

            if frameIndex >= endFrame {
                let gapFrames = Int(frameIndex - endFrame)
                if gapFrames > MixFormat.maxSilencePadFrames {
                    startFrame = frameIndex
                    samples = frames
                    return
                }
                samples.append(contentsOf: repeatElement(0, count: gapFrames * MixFormat.channelCount))
                samples.append(contentsOf: frames)
                return
            }

            let overlap = Int(endFrame - frameIndex) * MixFormat.channelCount
            guard overlap < frames.count else { return }
            samples.append(contentsOf: frames[overlap...])
        }

        mutating func drain(into mix: inout [Float], from cursor: Int64, frameCount: Int) {
            discardFrames(before: cursor)
            guard !samples.isEmpty else { return }
            let lead = Int(startFrame - cursor)
            guard lead < frameCount else { return }
            let usableFrames = min(frameCount - lead, samples.count / MixFormat.channelCount)
            guard usableFrames > 0 else { return }

            let base = lead * MixFormat.channelCount
            for index in 0..<(usableFrames * MixFormat.channelCount) {
                mix[base + index] += samples[index]
            }
            hasPlaced = true
            samples.removeFirst(usableFrames * MixFormat.channelCount)
            startFrame += Int64(usableFrames)
        }

        private mutating func discardFrames(before cursor: Int64) {
            guard startFrame < cursor else { return }
            let available = Int64(samples.count / MixFormat.channelCount)
            let discarded = min(cursor - startFrame, available)
            if discarded > 0 {
                if hasPlaced {
                    droppedFrames += discarded
                } else {
                    trimmedFrames += discarded
                }
                samples.removeFirst(Int(discarded) * MixFormat.channelCount)
                startFrame += discarded
            }
            if samples.isEmpty {
                startFrame = cursor
            }
        }
    }
}

public enum CaptureSampleKind: Equatable, Sendable {
    case screen
    case systemAudio
    case microphone
}

public struct CaptureWriterFinishResult: Equatable, Sendable {
    public let outputURL: URL
    public let status: AVAssetWriter.Status
    public let errorDescription: String?
    public let writtenVideoFrames: Int
    public let droppedVideoFrames: Int
    public let refusedVideoFrames: Int
    public let ignoredNonCompleteFrames: Int
    public let fileSizeBytes: UInt64

    public var succeeded: Bool {
        status == .completed && writtenVideoFrames > 0 && fileSizeBytes > 0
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
    @Published public var captureEchoCancellation: Bool = false
    @Published public var captureWebcam: Bool = false
    @Published public var captureEditableCursor: Bool = true
    @Published public var captureKeystrokes: Bool = false
    @Published public private(set) var recordingMarkers: [SidecarMarkerEntryDTO] = []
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
    /// A recording could not start. The message is for the user.
    public var onRecordingStartFailed: ((String) -> Void)?
    /// Replaced in tests.
    var freeSpace: (URL) -> UInt64? = NativeScreenCaptureManager.availableBytes

    private var activeAecReferenceOnly: Bool = false
    private var activeEchoCancellationPreEnabled: Bool = false
    private var stream: SCStream?
    private var systemAudioStream: SCStream?
    private let writerSink = CaptureWriterSink()
    private var timer: Timer?
    private var cursorTimer: Timer?
    private var clickMonitor: Any?
    private var keyDownGlobalMonitor: Any?
    private var keyDownLocalMonitor: Any?
    private var keyUpGlobalMonitor: Any?
    private var keyUpLocalMonitor: Any?
    private var heldPhysicalKeyCodes: Set<UInt16> = []
    private var lastResumedUptimeSec: TimeInterval = 0
    private var keystrokeEvents: [KeystrokeEventDTO] = []
    private var pauseToggleInFlight: Bool = false
    private var cursorSamples: [RecordedCursorSample] = []
    private var captureBounds: CGRect = CGRect(x: 0, y: 0, width: 1920, height: 1080)
    private var captureTargetSize: (width: Int, height: Int) = (1920, 1080)
    private var recordingStartTime: Date?
    private var pausedStartedAt: Date?
    private var totalPausedDuration: TimeInterval = 0
    private var lastContent: SCShareableContent?
    /// Restart is asking, or waiting for a source. The take has to stay paused until then.
    public private(set) var isChoosingRestartSource = false
    /// The Restart question, while it is open.
    private weak var restartAlertWindow: NSWindow?
    private var pickerBridge: AnyObject?
    private var pendingPickerFilter: SCContentFilter?
    private var pendingSystemPickerCompletion: ((CaptureSourceDescriptor?) -> Void)?

    // A source title survives Stop for the editor. It is not a grant for another stream.
    nonisolated static func needsSourceSelection(
        systemPicker: Bool, hasFilter: Bool, hasSource: Bool
    ) -> Bool {
        systemPicker ? !hasFilter : !hasSource
    }

    public var markerCount: Int {
        recordingMarkers.count
    }

    public var markerBadgeText: String? {
        Self.formatMarkerBadgeCount(recordingMarkers.count)
    }

    public nonisolated static func formatMarkerBadgeCount(_ count: Int) -> String? {
        if count <= 0 { return nil }
        return count > 99 ? "99+" : "\(count)"
    }

    /// Stamps a live mid-recording timeline marker at the current pause-excluded recording clock (PR #1575).
    /// Returns the new marker count when accepted, or `nil` when not actively recording, paused, or saving.
    @discardableResult
    public func addRecordingMarker(label: String? = nil) -> Int? {
        guard isRecording, !isPaused, !isSaving, !pauseToggleInFlight else {
            return nil
        }
        let elapsedMs = (currentRecordingElapsedSec() * 1000.0).rounded()
        guard elapsedMs.isFinite, elapsedMs >= 0 else { return nil }
        let trimmedLabel = label?.trimmingCharacters(in: .whitespacesAndNewlines)
        let entry = SidecarMarkerEntryDTO(
            id: nil,
            tMs: elapsedMs,
            label: (trimmedLabel?.isEmpty == false) ? trimmedLabel : nil,
            color: nil
        )
        recordingMarkers.append(entry)
        return recordingMarkers.count
    }

    public static func windowBoundsInTopDownPoints(windowID: CGWindowID) -> CGRect? {
        cgWindowBounds(UInt32(windowID))
    }

    /// Top-down frame of the macOS 15.2+ system Content Sharing Picker filter when active (PR #1632).
    public var pendingPickerTopDownFrame: CGRect? {
        guard let filter = pendingPickerFilter else { return nil }
        if #available(macOS 15.2, *),
           filter.includedWindows.count == 1,
           let wid = filter.includedWindows.first?.windowID,
           let bounds = Self.cgWindowBounds(wid) {
            return bounds
        }
        if #available(macOS 14.0, *) {
            let rect = filter.contentRect
            if rect.width > 0 && rect.height > 0 {
                return rect
            }
        }
        return nil
    }

    public var needsSourceSelection: Bool {
        Self.needsSourceSelection(
            systemPicker: PermissionsManager.usesSystemPickerByDefault(),
            hasFilter: pendingPickerFilter != nil,
            hasSource: selectedSource != nil
        )
    }

    private let writerQueue = DispatchQueue(label: "com.getopenscreen.capture.writer")

    public override init() {
        super.init()
        configureSystemPickerIfAvailable()
    }

    private func configureSystemPickerIfAvailable() {
        if #available(macOS 14.0, *) {
            let bridge = SystemContentPickerBridge(
                onFilter: { [weak self] filterBox in
                    Task { @MainActor [weak self] in
                        guard let self else { return }
                        let filter = filterBox.value
                        self.pendingPickerFilter = filter
                        let rect = filter.contentRect
                        let scale = CGFloat(filter.pointPixelScale)
                        let sized = CaptureSizing.captureOutputSize(
                            contentSize: rect.size,
                            pointPixelScale: scale > 0 ? scale : (NSScreen.main?.backingScaleFactor ?? 1)
                        )
                        let source = CaptureSourceDescriptor(
                            id: "system-picker:\(UUID().uuidString.prefix(6))",
                            kind: .display,
                            title: LocalizationManager.shared.string("rec.picker.systemSource"),
                            subtitle: LocalizationManager.shared.string("rec.picker.systemSharing"),
                            displayID: nil,
                            windowID: nil,
                            width: sized.width,
                            height: sized.height
                        )
                        self.selectedSource = source
                        let completion = self.pendingSystemPickerCompletion
                        self.pendingSystemPickerCompletion = nil
                        completion?(source)
                    }
                },
                onCancel: { [weak self] in
                    Task { @MainActor [weak self] in
                        guard let self else { return }
                        let completion = self.pendingSystemPickerCompletion
                        self.pendingSystemPickerCompletion = nil
                        completion?(nil)
                    }
                },
                onError: { [weak self] errorMessage in
                    Task { @MainActor [weak self] in
                        guard let self else { return }
                        self.lastError = errorMessage
                        let completion = self.pendingSystemPickerCompletion
                        self.pendingSystemPickerCompletion = nil
                        completion?(nil)
                    }
                }
            )
            self.pickerBridge = bridge
        }
    }

    public func presentSystemContentPicker(
        onSelected: ((CaptureSourceDescriptor?) -> Void)? = nil
    ) {
        if #available(macOS 14.0, *) {
            if pickerBridge == nil {
                configureSystemPickerIfAvailable()
            }
            guard pendingSystemPickerCompletion == nil else {
                onSelected?(nil)
                return
            }
            let picker = SCContentSharingPicker.shared
            picker.defaultConfiguration = CaptureExclusionResolver.pickerConfiguration(
                basedOn: picker.defaultConfiguration,
                ownWindowIDs: ownExcludedWindowIDsProvider(),
                bundleID: Bundle.main.bundleIdentifier
            )
            // Resolve exclusions before hiding the panel. Selection, cancellation
            // and presentation errors all finish through this callback.
            let restoreHUD = FloatingHUDController.shared.suspendForSystemPicker()
            pendingSystemPickerCompletion = { source in
                restoreHUD()
                onSelected?(source)
            }
            // Restart picks a source while the current take still runs. With the default of one
            // stream, macOS then shows nothing and never calls back.
            picker.maximumStreamCount = 2
            picker.isActive = true
            picker.present()
        } else {
            onSelected?(nil)
        }
    }

    private static let excludedPickerBundleIDs: Set<String> = [
        "com.apple.dock",
        "com.apple.WindowManager",
        "com.apple.controlcenter",
        "com.apple.notificationcenterui",
        "com.apple.systemuiserver",
        "com.apple.wallpaper.agent",
        "com.apple.Spotlight",
        "com.apple.loginwindow",
        "com.apple.UserNotificationCenter",
        "com.apple.universalaccessAuthWarn",
        "com.apple.screencaptureui",
        "com.apple.TextInputMenuAgent",
        "com.apple.ScreenContinuityShell",
    ]

    public static func shouldIncludePickerWindow(
        windowID: UInt32,
        ownWindowIDs: Set<CGWindowID>,
        bundleIdentifier: String?,
        ownBundleIdentifier: String?,
        windowLayer: Int,
        width: CGFloat,
        height: CGFloat,
        title: String?,
        appName: String?
    ) -> String? {
        guard !ownWindowIDs.contains(CGWindowID(windowID)) else { return nil }
        if let bid = bundleIdentifier, let ownBid = ownBundleIdentifier, !ownBid.isEmpty, bid == ownBid {
            return nil
        }
        guard windowLayer == 0 else { return nil }
        if let bid = bundleIdentifier, excludedPickerBundleIDs.contains(bid) {
            return nil
        }
        guard width >= 100, height >= 100 else { return nil }
        let trimmedTitle = (title ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedTitle.isEmpty {
            return trimmedTitle
        }
        let trimmedAppName = (appName ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        return !trimmedAppName.isEmpty ? trimmedAppName : nil
    }

    public func refreshShareableSources() async {
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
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
            let ownBundleID = Bundle.main.bundleIdentifier
            let candidateWindows: [(win: SCWindow, displayTitle: String, appName: String)] = content.windows.compactMap { win in
                let rawAppName = win.owningApplication?.applicationName
                guard let displayTitle = Self.shouldIncludePickerWindow(
                    windowID: win.windowID,
                    ownWindowIDs: ownIDs,
                    bundleIdentifier: win.owningApplication?.bundleIdentifier,
                    ownBundleIdentifier: ownBundleID,
                    windowLayer: win.windowLayer,
                    width: win.frame.width,
                    height: win.frame.height,
                    title: win.title,
                    appName: rawAppName
                ) else {
                    return nil
                }
                let appName = (rawAppName ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                return (win, displayTitle, appName.isEmpty ? i18n.string("rec.picker.window") : appName)
            }
            .sorted { lhs, rhs in
                if lhs.win.isOnScreen != rhs.win.isOnScreen {
                    return lhs.win.isOnScreen && !rhs.win.isOnScreen
                }
                return false
            }

            var windowCount = 0
            for candidate in candidateWindows {
                let win = candidate.win
                let thumb: NSImage? = windowCount < 12 ? await captureThumbnail(window: win) : nil
                windowCount += 1
                sources.append(
                    CaptureSourceDescriptor(
                        id: "window:\(win.windowID)",
                        kind: .window,
                        title: candidate.displayTitle,
                        subtitle: "\(candidate.appName) · \(Int(win.frame.width))×\(Int(win.frame.height))",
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

    private func fetchFreshShareableContent() async throws -> SCShareableContent {
        let ownIDs = ownExcludedWindowIDsProvider()
        let onScreen = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        let visibleIDs = Set(onScreen.windows.map(\.windowID))
        if ownIDs.allSatisfy(visibleIDs.contains) {
            lastContent = onScreen
            return onScreen
        }
        let allWindows = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false)
        lastContent = allWindows
        return allWindows
    }

    private static func displayScaleFactor(for displayID: CGDirectDisplayID) -> CGFloat {
        if let mode = CGDisplayCopyDisplayMode(displayID), mode.width > 0 {
            return max(1.0, CGFloat(mode.pixelWidth) / CGFloat(mode.width))
        }
        return NSScreen.main?.backingScaleFactor ?? 1.0
    }

    private static func cgWindowBounds(_ windowID: UInt32) -> CGRect? {
        guard let entries = CGWindowListCopyWindowInfo(.optionIncludingWindow, CGWindowID(windowID)) as? [[String: Any]],
              let raw = entries.first(where: {
                  ($0[kCGWindowNumber as String] as? NSNumber)?.uint32Value == windowID
              })?[kCGWindowBounds as String] as? NSDictionary else {
            return nil
        }
        var rect = CGRect.null
        guard CGRectMakeWithDictionaryRepresentation(raw, &rect), rect.width > 0, rect.height > 0 else {
            return nil
        }
        return rect
    }

    private static func captureContentFrame(for filter: SCContentFilter, fallback: CGRect) -> CGRect {
        if #available(macOS 15.2, *),
           filter.includedWindows.count == 1,
           let windowID = filter.includedWindows.first?.windowID,
           let bounds = cgWindowBounds(windowID) {
            return bounds
        }
        if #available(macOS 14.0, *) {
            let rect = filter.contentRect
            if rect.width > 0 && rect.height > 0 {
                return rect
            }
        }
        return fallback
    }

    private static func captureOutputPixelSize(
        for filter: SCContentFilter,
        fallbackPointSize: CGSize,
        fallbackDisplayID: CGDirectDisplayID
    ) -> (width: Int, height: Int) {
        let contentSize: CGSize
        let pointPixelScale: CGFloat
        if #available(macOS 14.0, *), filter.contentRect.width > 0, filter.contentRect.height > 0 {
            contentSize = filter.contentRect.size
            let scale = CGFloat(filter.pointPixelScale)
            pointPixelScale = scale > 0 ? scale : displayScaleFactor(for: fallbackDisplayID)
        } else {
            contentSize = fallbackPointSize
            pointPixelScale = displayScaleFactor(for: fallbackDisplayID)
        }
        return CaptureSizing.captureOutputSize(
            contentSize: contentSize,
            pointPixelScale: pointPixelScale,
            maxWidth: CaptureSizing.maxCaptureWidth,
            maxHeight: CaptureSizing.maxCaptureHeight
        )
    }

    private func makeAuxiliarySystemAudioStreamConfiguration() -> SCStreamConfiguration {
        let cfg = SCStreamConfiguration()
        cfg.width = 2
        cfg.height = 2
        cfg.minimumFrameInterval = CMTime(value: 1, timescale: 1)
        cfg.queueDepth = 3
        cfg.capturesAudio = true
        cfg.sampleRate = 48_000
        cfg.channelCount = 2
        cfg.excludesCurrentProcessAudio = true
        return cfg
    }

    nonisolated static func availableBytes(at dir: URL) -> UInt64? {
        let values = try? dir.resourceValues(forKeys: [
            .volumeAvailableCapacityForImportantUsageKey, .volumeAvailableCapacityKey,
        ])
        // The first one counts what macOS can purge, but reads 0 on some external and network disks.
        return [values?.volumeAvailableCapacityForImportantUsage, values?.volumeAvailableCapacity.map(Int64.init)]
            .compactMap { $0 }.max().map { UInt64(max(0, $0)) }
    }

    private func requireRecordingSpace(in directory: URL?) throws {
        let dir = directory ?? AppServicesStore.shared.recordingsDirectory
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        guard let free = freeSpace(dir),
              let mib = OpenScreenAppServices.lowRecordingSpaceMiB(freeBytes: free) else { return }
        let message = LocalizationManager.shared.string(
            "dialogs.recording.lowDiskSpace",
            fallback: "Not enough disk space to start recording (only {{availableMb}} MB free). Free up space or choose a different recordings folder, then try again."
        )
        throw CaptureError.notEnoughSpace(message.replacingOccurrences(of: "{{availableMb}}", with: String(mib)))
    }

    /// `false`, after telling the user why, when a recording cannot start. Asked before the source
    /// picker and the countdown, so they are not run for nothing.
    public func canStartRecording(outputDirectory: URL? = nil) -> Bool {
        do {
            try requireRecordingSpace(in: outputDirectory)
            return true
        } catch {
            lastError = error.localizedDescription
            onRecordingStartFailed?(error.localizedDescription)
            return false
        }
    }

    public func startRecording(outputDirectory: URL? = nil, appendToCurrentProject: Bool? = nil) async {
        guard !isRecording, !isSaving else { return }
        if let appendToCurrentProject {
            self.appendToCurrentProjectOnStop = appendToCurrentProject
        }

        var startedOutputURL: URL?
        var didStartWebcam = false
        var startedStream: SCStream?
        var startedAuxAudioStream: SCStream?

        do {
            try requireRecordingSpace(in: outputDirectory)
            let filter: SCContentFilter
            let fallbackBounds: CGRect
            let fallbackDisplayID: CGDirectDisplayID
            var auxAudioDisplay: SCDisplay?

            if let pendingPickerFilter {
                let fallback = NSScreen.main?.frame ?? CGRect(x: 0, y: 0, width: 1920, height: 1080)
                filter = pendingPickerFilter
                fallbackBounds = fallback
                fallbackDisplayID = CGMainDisplayID()
            } else {
                // Never fall back to global screen access if the picker grant expired.
                guard !PermissionsManager.usesSystemPickerByDefault() else {
                    throw CaptureError.sourceNotFound(selectedSource?.id ?? "system-picker")
                }
                let content: SCShareableContent
                do {
                    content = try await fetchFreshShareableContent()
                } catch {
                    if let cached = lastContent {
                        content = cached
                    } else {
                        throw error
                    }
                }
                let built = try buildContentFilterAndBounds(content: content)
                filter = built.filter
                fallbackBounds = built.bounds
                fallbackDisplayID = built.displayID
                let wantSystemOrAecRef = captureSystemAudio || (captureMicrophone && captureEchoCancellation)
                if built.isWindowSource && wantSystemOrAecRef {
                    auxAudioDisplay = content.displays.first
                }
            }

            let resolvedBounds = Self.captureContentFrame(for: filter, fallback: fallbackBounds)
            self.captureBounds = resolvedBounds

            let pixelSize = Self.captureOutputPixelSize(
                for: filter,
                fallbackPointSize: resolvedBounds.size,
                fallbackDisplayID: fallbackDisplayID
            )
            let targetW = pixelSize.width
            let targetH = pixelSize.height
            let targetFPS = 60
            self.captureTargetSize = (targetW, targetH)

            // Resolve native microphone capture (macOS 15+), honoring selected device and guarding
            // against zero-input hosts (#995).
            var nativeMicrophoneEnabled = false
            var resolvedMicDeviceID: String?
            if captureMicrophone {
                if #available(macOS 15.0, *) {
                    let authStatus = AVCaptureDevice.authorizationStatus(for: .audio)
                    let micAuthorized: Bool
                    switch authStatus {
                    case .authorized:
                        micAuthorized = true
                    case .notDetermined:
                        micAuthorized = await AVCaptureDevice.requestAccess(for: .audio)
                    default:
                        micAuthorized = false
                    }
                    if micAuthorized {
                        let discovered = AVCaptureDevice.DiscoverySession(
                            deviceTypes: [.microphone, .external],
                            mediaType: .audio,
                            position: .unspecified
                        ).devices.map { (id: $0.uniqueID, name: $0.localizedName) }
                        let selectedMicID = WebcamCaptureManager.shared.selectedMicrophoneId
                        let selectedMicName = WebcamCaptureManager.shared.microphones
                            .first(where: { $0.id == selectedMicID })?.name
                        switch CaptureMicrophoneSelection.resolveCapture(
                            supported: true,
                            deviceID: selectedMicID,
                            deviceName: selectedMicName,
                            devices: discovered
                        ) {
                        case .device(let deviceID):
                            nativeMicrophoneEnabled = true
                            resolvedMicDeviceID = deviceID
                        case .noInput:
                            logCaptureWarning("Microphone enabled but no audio input device is connected; recording without microphone.")
                        case .unsupported:
                            break
                        }
                    } else {
                        logCaptureWarning("Microphone permission is not authorized; recording without microphone.")
                    }
                } else {
                    logCaptureWarning("Native ScreenCaptureKit microphone capture requires macOS 15.0+; recording without microphone.")
                }
            }

            // For single-window takes with system audio, capture system audio from a display-wide
            // auxiliary stream so audio from other apps isn't dropped (v2.5 #1216).
            var candidateAuxAudioStream: SCStream?
            if let audioDisplay = auxAudioDisplay {
                let auxFilter = SCContentFilter(display: audioDisplay, excludingApplications: [], exceptingWindows: [])
                let auxCandidate = SCStream(
                    filter: auxFilter,
                    configuration: makeAuxiliarySystemAudioStreamConfiguration(),
                    delegate: self
                )
                do {
                    try auxCandidate.addStreamOutput(self, type: .audio, sampleHandlerQueue: writerQueue)
                    candidateAuxAudioStream = auxCandidate
                } catch {
                    logCaptureWarning("Could not attach auxiliary system audio stream for window capture: \(error.localizedDescription)")
                }
            }

            let captureAecReference = nativeMicrophoneEnabled && !captureSystemAudio && captureEchoCancellation
            let needsSystemAudioCapture = captureSystemAudio || captureAecReference
            let captureSystemAudioOnMainStream = needsSystemAudioCapture && (candidateAuxAudioStream == nil)
            self.activeAecReferenceOnly = captureAecReference
            self.activeEchoCancellationPreEnabled = nativeMicrophoneEnabled && captureEchoCancellation

            let config = SCStreamConfiguration()
            config.width = targetW
            config.height = targetH
            config.scalesToFit = true
            config.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(targetFPS))
            config.queueDepth = 6
            config.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
            config.colorMatrix = CaptureVideoColor.captureYCbCrMatrix
            config.colorSpaceName = CGColorSpace.sRGB
            config.showsCursor = !captureEditableCursor
            config.excludesCurrentProcessAudio = true
            config.sampleRate = 48_000
            config.channelCount = 2
            config.capturesAudio = captureSystemAudioOnMainStream || nativeMicrophoneEnabled
            if #available(macOS 15.0, *) {
                config.captureMicrophone = nativeMicrophoneEnabled
                if let resolvedMicDeviceID {
                    config.microphoneCaptureDeviceID = resolvedMicDeviceID
                }
            }

            let scStream = SCStream(filter: filter, configuration: config, delegate: self)
            try scStream.addStreamOutput(self, type: .screen, sampleHandlerQueue: writerQueue)
            if captureSystemAudioOnMainStream {
                try scStream.addStreamOutput(self, type: .audio, sampleHandlerQueue: writerQueue)
            }
            if #available(macOS 15.0, *), nativeMicrophoneEnabled {
                do {
                    try scStream.addStreamOutput(self, type: .microphone, sampleHandlerQueue: writerQueue)
                } catch {
                    nativeMicrophoneEnabled = false
                    logCaptureWarning("Could not attach microphone stream output: \(error.localizedDescription)")
                }
            }

            let dir = outputDirectory ?? AppServicesStore.shared.recordingsDirectory
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let stamp = Int(Date().timeIntervalSince1970 * 1000)
            let outputURL = dir.appendingPathComponent("recording-\(stamp).mp4")
            let webcamURL = dir.appendingPathComponent("recording-\(stamp)-webcam.mp4")
            startedOutputURL = outputURL

            let writerConfig = CaptureWriterSink.Configuration(
                outputURL: outputURL,
                width: targetW,
                height: targetH,
                fps: targetFPS,
                includesSystemAudio: captureSystemAudio,
                includesMicrophone: nativeMicrophoneEnabled,
                captureAecReference: captureAecReference
            )
            try writerSink.configure(
                configuration: writerConfig,
                queue: writerQueue,
                onWriterFailure: { [weak self] reason in
                    Task { @MainActor [weak self] in
                        guard let self else { return }
                        self.lastError = reason
                        if self.isRecording {
                            _ = await self.stopRecording()
                        }
                    }
                }
            )
            self.lastOutputURL = outputURL

            if captureWebcam {
                WebcamCaptureManager.shared.startRecordingWebcam(to: webcamURL)
                didStartWebcam = true
            }

            if hideDesktopIcons {
                DesktopIconsOverlayController.shared.show()
            }

            logCaptureInfo(
                "Starting capture: source='\(selectedSource?.title ?? "Display")' pixels=\(targetW)x\(targetH)@\(targetFPS)fps bitrate=\(writerConfig.bitrate) sysAudio=\(captureSystemAudio) mic=\(nativeMicrophoneEnabled) micDevice=\(resolvedMicDeviceID ?? "default") out=\(outputURL.lastPathComponent)"
            )

            try await scStream.startCapture()
            startedStream = scStream

            if let candidateAuxAudioStream {
                do {
                    try await candidateAuxAudioStream.startCapture()
                    startedAuxAudioStream = candidateAuxAudioStream
                } catch {
                    logCaptureWarning("Auxiliary system audio stream failed to start: \(error.localizedDescription)")
                }
            }

            self.stream = scStream
            self.systemAudioStream = startedAuxAudioStream
            self.isRecording = true
            self.isPaused = false
            self.elapsedSeconds = 0
            self.totalPausedDuration = 0
            self.pausedStartedAt = nil
            self.recordingStartTime = Date()
            self.recordingMarkers = []
            self.keystrokeEvents = []
            self.heldPhysicalKeyCodes.removeAll()
            self.lastResumedUptimeSec = 0
            self.lastError = nil

            startTimersAndCursorSampling()
        } catch {
            if let startedStream {
                try? await startedStream.stopCapture()
            }
            if let startedAuxAudioStream {
                try? await startedAuxAudioStream.stopCapture()
            }
            await writerSink.cancel(on: writerQueue)
            if didStartWebcam {
                WebcamCaptureManager.shared.cancelRecordingWebcam()
            }
            if let startedOutputURL {
                CaptureSourceWav.removeTake(at: startedOutputURL)
            }
            self.stream = nil
            self.systemAudioStream = nil
            self.lastOutputURL = nil
            DesktopIconsOverlayController.shared.hide()
            let errMsg = error.localizedDescription
            logCaptureError("startRecording failed: \(errMsg)")
            lastError = errMsg
            onRecordingStartFailed?(errMsg)
        }
    }

    public func togglePause() {
        guard isRecording, !pauseToggleInFlight, !isChoosingRestartSource else { return }
        pauseToggleInFlight = true
        defer { pauseToggleInFlight = false }
        heldPhysicalKeyCodes.removeAll()
        if isPaused {
            if let ps = pausedStartedAt {
                totalPausedDuration += Date().timeIntervalSince(ps)
            }
            pausedStartedAt = nil
            isPaused = false
            lastResumedUptimeSec = ProcessInfo.processInfo.systemUptime
            writerSink.setPaused(false)
            WebcamCaptureManager.shared.setWebcamRecordingPaused(false)
        } else {
            pausedStartedAt = Date()
            isPaused = true
            LiveKeystrokeOverlayController.shared.hide()
            writerSink.setPaused(true)
            WebcamCaptureManager.shared.setWebcamRecordingPaused(true)
        }
    }

    public func cancelRecording() async {
        guard isRecording else { return }
        let wasAppend = appendToCurrentProjectOnStop
        stopTimersAndCursorSampling()
        LiveKeystrokeOverlayController.shared.hide()
        DesktopIconsOverlayController.shared.hide()
        dismissRestartAlert()
        isRecording = false
        isPaused = false
        appendToCurrentProjectOnStop = false
        recordingMarkers = []
        keystrokeEvents = []
        heldPhysicalKeyCodes.removeAll()

        if let stream {
            try? await stream.stopCapture()
        }
        if let systemAudioStream {
            try? await systemAudioStream.stopCapture()
        }
        stream = nil
        systemAudioStream = nil
        pendingPickerFilter = nil
        await writerSink.cancel(on: writerQueue)
        WebcamCaptureManager.shared.cancelRecordingWebcam()

        if let outURL = lastOutputURL {
            CaptureSourceWav.removeTake(at: outURL)
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: outURL.path + ".cursor.json"))
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: outURL.path + ".markers.json"))
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: outURL.path + ".keys.json"))
        }
        lastOutputURL = nil
        elapsedSeconds = 0
        onRecordingCancelled?(wasAppend)
    }

    /// Synchronously cancels an active capture during immediate app termination ("Discard & Quit"),
    /// removing partial recording artifacts before returning so `applicationShouldTerminate` can
    /// safely return `.terminateNow`.
    public func cancelRecordingForQuit() {
        guard isRecording || isSaving else { return }
        stopTimersAndCursorSampling()
        LiveKeystrokeOverlayController.shared.hide()
        DesktopIconsOverlayController.shared.hide()
        isRecording = false
        isPaused = false
        isSaving = false
        appendToCurrentProjectOnStop = false
        recordingMarkers = []
        keystrokeEvents = []
        heldPhysicalKeyCodes.removeAll()

        let activeStream = stream
        let activeSystemAudioStream = systemAudioStream
        stream = nil
        systemAudioStream = nil
        pendingPickerFilter = nil
        if activeStream != nil || activeSystemAudioStream != nil {
            Task {
                if let activeStream { try? await activeStream.stopCapture() }
                if let activeSystemAudioStream { try? await activeSystemAudioStream.stopCapture() }
            }
        }

        writerSink.cancelSynchronously(on: writerQueue)
        WebcamCaptureManager.shared.cancelRecordingWebcam()

        if let outURL = lastOutputURL {
            CaptureSourceWav.removeTake(at: outURL)
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: outURL.path + ".cursor.json"))
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: outURL.path + ".markers.json"))
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: outURL.path + ".keys.json"))
        }
        lastOutputURL = nil
        elapsedSeconds = 0
    }

    public func restartRecording() async {
        guard isRecording, !isChoosingRestartSource, canStartRecording() else { return }
        // The current take waits while the user confirms and picks a source, and goes on if they
        // keep it or pick none.
        let take = lastOutputURL
        let wasPaused = isPaused
        if !wasPaused { togglePause() }
        isChoosingRestartSource = true
        let confirmed = await askBeforeRestart()
        isChoosingRestartSource = false
        // The take may have ended while the alert was open.
        guard isRecording, lastOutputURL == take else { return }
        guard confirmed else {
            if !wasPaused, isPaused { togglePause() }
            return
        }
        guard PermissionsManager.usesSystemPickerByDefault() else {
            pendingPickerFilter = nil
            await replaceTake()
            return
        }
        isChoosingRestartSource = true
        presentSystemContentPicker { [weak self] source in
            Task { @MainActor in
                guard let self else { return }
                self.isChoosingRestartSource = false
                if source != nil {
                    await self.replaceTake()
                } else if !wasPaused, self.isPaused {
                    self.togglePause()
                }
            }
        }
    }

    /// Shows the Restart question from the run loop rather than from this main-queue job: the
    /// main queue then keeps running while the alert is open, and a Stop shortcut ends the take
    /// right away instead of waiting for the answer.
    private func askBeforeRestart() async -> Bool {
        await withCheckedContinuation { continuation in
            RunLoop.main.perform(inModes: [.common]) {
                MainActor.assumeIsolated {
                    guard self.isRecording else {
                        continuation.resume(returning: false)
                        return
                    }
                    let confirmed = Self.confirmRestart { alert in
                        self.restartAlertWindow = alert.window
                        NSApp.activate(ignoringOtherApps: true)
                        return alert.runModal()
                    }
                    self.restartAlertWindow = nil
                    continuation.resume(returning: confirmed)
                }
            }
        }
    }

    /// Closes the Restart question when the take ends some other way. It then counts as "No".
    private func dismissRestartAlert() {
        guard let window = restartAlertWindow, NSApp.modalWindow === window else { return }
        NSApp.abortModal()
    }

    /// Asks before Restart deletes the current take. Return keeps it.
    static func confirmRestart(
        i18n: LocalizationManager? = nil,
        runAlert: (NSAlert) -> NSApplication.ModalResponse
    ) -> Bool {
        let i18n = i18n ?? .shared
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = i18n.string(
            "dialogs.recording.restartTitle",
            fallback: "Restart and delete this recording?"
        )
        alert.informativeText = i18n.string(
            "dialogs.recording.restartDetail",
            fallback: "Everything recorded so far will be deleted, and a new recording will start. This can't be undone."
        )
        // The first button is the default one.
        alert.addButton(
            withTitle: i18n.string("dialogs.recording.restartKeep", fallback: "No, keep this recording")
        )
        let restart = alert.addButton(
            withTitle: i18n.string("dialogs.recording.restartConfirm", fallback: "Yes, restart")
        )
        restart.hasDestructiveAction = true
        return runAlert(alert) == .alertSecondButtonReturn
    }

    /// Starts a new take, and deletes the current one only once the new one has an image.
    /// If the new take cannot start, the current one opens as if the user had pressed Stop.
    private func replaceTake() async {
        guard isRecording else { return }
        let wasAppend = appendToCurrentProjectOnStop
        let filter = pendingPickerFilter
        let previous = await finishTake()
        pendingPickerFilter = filter
        await startRecording(appendToCurrentProject: wasAppend)
        guard isRecording else {
            if let previous {
                deliver(previous)
            } else {
                onRecordingCancelled?(wasAppend)
            }
            return
        }
        guard let previous else { return }
        let current = lastOutputURL
        for _ in 0..<50 where isRecording && lastOutputURL == current {
            if writerQueue.sync(execute: { writerSink.hasStartedSession }) {
                Self.deleteTake(previous)
                return
            }
            try? await Task.sleep(nanoseconds: 100_000_000)
        }
        // No image yet: the previous take stays in the recordings folder.
    }

    static func deleteTake(_ session: CapturedSessionResult) {
        CaptureSourceWav.removeTake(at: session.videoURL)
        for file in [session.cursorURL, session.markersURL, session.keystrokesURL, session.webcamURL].compactMap({ $0 }) {
            try? FileManager.default.removeItem(at: file)
        }
        try? FileManager.default.removeItem(at: URL(fileURLWithPath: session.videoURL.path + ".markers.json"))
        try? FileManager.default.removeItem(at: URL(fileURLWithPath: session.videoURL.path + ".keys.json"))
    }

    public func stopRecording() async -> URL? {
        guard let session = await finishTake() else { return nil }
        lastError = nil
        deliver(session)
        return session.videoURL
    }

    private func deliver(_ session: CapturedSessionResult) {
        lastSession = session
        onRecordingFinished?(session.videoURL)
        onSessionCompleted?(session)
    }

    /// Ends the current take and saves its files, without opening it.
    private func finishTake() async -> CapturedSessionResult? {
        guard isRecording else { return nil }
        dismissRestartAlert()
        stopTimersAndCursorSampling()
        LiveKeystrokeOverlayController.shared.hide()
        DesktopIconsOverlayController.shared.hide()
        isRecording = false
        isPaused = false
        isSaving = true
        defer { isSaving = false }

        if let stream {
            try? await stream.stopCapture()
        }
        if let systemAudioStream {
            try? await systemAudioStream.stopCapture()
        }
        stream = nil
        systemAudioStream = nil
        pendingPickerFilter = nil

        let outURL = lastOutputURL
        let appendFlag = appendToCurrentProjectOnStop
        appendToCurrentProjectOnStop = false

        let finishResult = await writerSink.finish(on: writerQueue)
        let webcamOutURL = await WebcamCaptureManager.shared.stopRecordingWebcam()

        guard let outURL else {
            let msg = finishResult.errorDescription ?? "Screen recording stopped without an output file."
            logCaptureError(msg)
            lastError = msg
            return nil
        }

        guard finishResult.succeeded else {
            let msg = finishResult.errorDescription
                ?? "Screen recording failed to write video (status=\(finishResult.status.rawValue), frames=\(finishResult.writtenVideoFrames), bytes=\(finishResult.fileSizeBytes))."
            logCaptureError("Refusing broken recording '\(outURL.lastPathComponent)': \(msg)")
            lastError = msg
            CaptureSourceWav.removeTake(at: outURL)
            lastOutputURL = nil
            return nil
        }

        let probed = await probeRecordedVideo(url: outURL)
        guard let probedWidth = probed.width, let probedHeight = probed.height, probedWidth > 0, probedHeight > 0 else {
            let msg = "Recorded file '\(outURL.lastPathComponent)' (\(finishResult.fileSizeBytes) bytes) contains no readable video track."
            logCaptureError(msg)
            lastError = msg
            CaptureSourceWav.removeTake(at: outURL)
            lastOutputURL = nil
            return nil
        }

        let resolvedWebcamDims: (width: UInt32?, height: UInt32?)
        if let webcamOutURL {
            let wp = await probeRecordedVideo(url: webcamOutURL)
            resolvedWebcamDims = (wp.width, wp.height)
        } else {
            resolvedWebcamDims = (nil, nil)
        }

        let cursorURL = persistCursorSidecar(videoURL: outURL)
        let capturedMarkers = recordingMarkers
        let markersURL = persistMarkersSidecar(videoURL: outURL, entries: capturedMarkers)
        let capturedKeystrokes = keystrokeEvents
        let keystrokesURL = persistKeystrokesSidecar(videoURL: outURL, events: capturedKeystrokes)
        recordingMarkers = []
        keystrokeEvents = []
        heldPhysicalKeyCodes.removeAll()

        return CapturedSessionResult(
            videoURL: outURL,
            cursorURL: cursorURL,
            markersURL: markersURL,
            keystrokesURL: keystrokesURL,
            webcamURL: webcamOutURL,
            webcamWidth: resolvedWebcamDims.width,
            webcamHeight: resolvedWebcamDims.height,
            durationSec: max(0.25, probed.durationSec ?? elapsedSeconds),
            width: probedWidth,
            height: probedHeight,
            fps: probed.fps ?? 60.0,
            cursorSamples: cursorSamples,
            markers: capturedMarkers,
            sourceTitle: selectedSource?.title ?? "Screen Recording",
            appendToCurrentProject: appendFlag,
            aecReferenceOnly: activeAecReferenceOnly,
            echoCancellationPreEnabled: activeEchoCancellationPreEnabled
        )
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

        if captureKeystrokes {
            startKeystrokeMonitoring()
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
        stopKeystrokeMonitoring()
    }

    private func startKeystrokeMonitoring() {
        stopKeystrokeMonitoring()
        heldPhysicalKeyCodes.removeAll()
        keyDownGlobalMonitor = NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { [weak self] event in
            let keyCode = event.keyCode
            let chars = event.charactersIgnoringModifiers
            let mods = event.modifierFlags
            let isRepeat = event.isARepeat
            let ts = event.timestamp
            Task { @MainActor [weak self] in
                self?.handleCapturedKeyDown(
                    keyCode: keyCode,
                    charactersIgnoringModifiers: chars,
                    modifierFlags: mods,
                    isARepeat: isRepeat,
                    eventTimestamp: ts
                )
            }
        }
        keyUpGlobalMonitor = NSEvent.addGlobalMonitorForEvents(matching: .keyUp) { [weak self] event in
            let keyCode = event.keyCode
            Task { @MainActor [weak self] in
                self?.heldPhysicalKeyCodes.remove(keyCode)
            }
        }
        keyDownLocalMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            let keyCode = event.keyCode
            let chars = event.charactersIgnoringModifiers
            let mods = event.modifierFlags
            let isRepeat = event.isARepeat
            let ts = event.timestamp
            MainActor.assumeIsolated {
                self?.handleCapturedKeyDown(
                    keyCode: keyCode,
                    charactersIgnoringModifiers: chars,
                    modifierFlags: mods,
                    isARepeat: isRepeat,
                    eventTimestamp: ts
                )
            }
            return event
        }
        keyUpLocalMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyUp) { [weak self] event in
            let keyCode = event.keyCode
            MainActor.assumeIsolated {
                self?.heldPhysicalKeyCodes.remove(keyCode)
            }
            return event
        }
    }

    private func stopKeystrokeMonitoring() {
        if let keyDownGlobalMonitor {
            NSEvent.removeMonitor(keyDownGlobalMonitor)
            self.keyDownGlobalMonitor = nil
        }
        if let keyUpGlobalMonitor {
            NSEvent.removeMonitor(keyUpGlobalMonitor)
            self.keyUpGlobalMonitor = nil
        }
        if let keyDownLocalMonitor {
            NSEvent.removeMonitor(keyDownLocalMonitor)
            self.keyDownLocalMonitor = nil
        }
        if let keyUpLocalMonitor {
            NSEvent.removeMonitor(keyUpLocalMonitor)
            self.keyUpLocalMonitor = nil
        }
        heldPhysicalKeyCodes.removeAll()
    }

    public nonisolated static func mapNSEventModifiers(_ flags: NSEvent.ModifierFlags) -> UInt8 {
        var mask: UInt8 = 0
        if flags.contains(.control) { mask |= KeystrokeModifiers.ctrl }
        if flags.contains(.shift) { mask |= KeystrokeModifiers.shift }
        if flags.contains(.option) { mask |= KeystrokeModifiers.alt }
        if flags.contains(.command) { mask |= KeystrokeModifiers.meta }
        return mask
    }

    public nonisolated static func mapNSEventToVirtualKey(
        keyCode: UInt16,
        charactersIgnoringModifiers: String?
    ) -> UInt16 {
        switch Int(keyCode) {
        case kVK_Space: return 0x20
        case kVK_Delete: return 0x08
        case kVK_Tab: return 0x09
        case kVK_Return, kVK_ANSI_KeypadEnter: return 0x0D
        case kVK_Escape: return 0x1B
        case kVK_PageUp: return 0x21
        case kVK_PageDown: return 0x22
        case kVK_End: return 0x23
        case kVK_Home: return 0x24
        case kVK_LeftArrow: return 0x25
        case kVK_UpArrow: return 0x26
        case kVK_RightArrow: return 0x27
        case kVK_DownArrow: return 0x28
        case kVK_ForwardDelete: return 0x2E
        case kVK_F1: return 0x70
        case kVK_F2: return 0x71
        case kVK_F3: return 0x72
        case kVK_F4: return 0x73
        case kVK_F5: return 0x74
        case kVK_F6: return 0x75
        case kVK_F7: return 0x76
        case kVK_F8: return 0x77
        case kVK_F9: return 0x78
        case kVK_F10: return 0x79
        case kVK_F11: return 0x7A
        case kVK_F12: return 0x7B
        case kVK_F13: return 0x7C
        case kVK_F14: return 0x7D
        case kVK_F15: return 0x7E
        case kVK_F16: return 0x7F
        case kVK_F17: return 0x80
        case kVK_F18: return 0x81
        case kVK_F19: return 0x82
        case kVK_F20: return 0x83
        case kVK_ANSI_Semicolon: return 0xBA
        case kVK_ANSI_Equal: return 0xBB
        case kVK_ANSI_Comma: return 0xBC
        case kVK_ANSI_Minus: return 0xBD
        case kVK_ANSI_Period: return 0xBE
        case kVK_ANSI_Slash: return 0xBF
        case kVK_ANSI_Grave: return 0xC0
        case kVK_ANSI_LeftBracket: return 0xDB
        case kVK_ANSI_Backslash: return 0xDC
        case kVK_ANSI_RightBracket: return 0xDD
        case kVK_ANSI_Quote: return 0xDE
        default:
            if let ch = charactersIgnoringModifiers?.uppercased().unicodeScalars.first {
                let v = ch.value
                if (0x30...0x39).contains(v) || (0x41...0x5A).contains(v) {
                    return UInt16(v)
                }
            }
            return 0
        }
    }

    private func handleCapturedKeyDown(
        keyCode: UInt16,
        charactersIgnoringModifiers: String?,
        modifierFlags: NSEvent.ModifierFlags,
        isARepeat: Bool,
        eventTimestamp: TimeInterval
    ) {
        guard captureKeystrokes, isRecording, !isPaused, !isSaving else { return }
        // Privacy guard (PR #1633): never log or mutate repeat state when OS Secure Event Input
        // is active (password fields, Keychain prompts, sudo, 1Password, etc.).
        let isSecureInput = IsSecureEventInputEnabled()
        guard !isSecureInput else { return }

        // Drop stale events queued at or before the last Resume boundary.
        if lastResumedUptimeSec > 0 && eventTimestamp <= lastResumedUptimeSec {
            return
        }
        guard !isARepeat, heldPhysicalKeyCodes.insert(keyCode).inserted else { return }

        let rawVk = Self.mapNSEventToVirtualKey(
            keyCode: keyCode,
            charactersIgnoringModifiers: charactersIgnoringModifiers
        )
        guard rawVk != 0 else { return }
        let mods = Self.mapNSEventModifiers(modifierFlags)
        let tMs = UInt64(max(0.0, (currentRecordingElapsedSec() * 1000.0).rounded()))

        guard let sanitized = try? OpenScreenAppServices.sanitizeKeystroke(
            tMs: tMs,
            rawVk: rawVk,
            modifiers: mods,
            isSecureInput: isSecureInput,
            isPaused: isPaused,
            isMacos: true
        ) else {
            return
        }

        keystrokeEvents.append(sanitized)
        LiveKeystrokeOverlayController.shared.show(
            label: sanitized.label,
            durationMs: sanitized.durationMs
        )
    }

    private func persistMarkersSidecar(videoURL: URL, entries: [SidecarMarkerEntryDTO]) -> URL? {
        guard !entries.isEmpty else { return nil }
        do {
            try OpenScreenAppServices.writeMarkers(videoPath: videoURL.path, entries: entries)
            return URL(fileURLWithPath: videoURL.path + ".markers.json")
        } catch {
            logCaptureWarning("Could not write markers sidecar: \(error.localizedDescription)")
            return nil
        }
    }

    private func persistKeystrokesSidecar(videoURL: URL, events: [KeystrokeEventDTO]) -> URL? {
        guard !events.isEmpty else { return nil }
        let track = KeystrokeTrackDTO(version: 1, platform: "macos", events: events)
        do {
            try OpenScreenAppServices.writeKeystrokes(videoPath: videoURL.path, track: track)
            return URL(fileURLWithPath: videoURL.path + ".keys.json")
        } catch {
            logCaptureWarning("Could not write keystrokes sidecar: \(error.localizedDescription)")
            return nil
        }
    }

    private static let cachedSystemCursorFingerprints: [(data: Data, type: String)] = {
        let pairs: [(NSCursor, String)] = [
            (.pointingHand, "pointer"),
            (.iBeam, "text"),
            (.openHand, "grab"),
            (.closedHand, "grabbing"),
            (.crosshair, "crosshair"),
            (.resizeLeftRight, "resize-ew"),
            (.resizeUpDown, "resize-ns"),
            (.operationNotAllowed, "not-allowed"),
            (.arrow, "arrow"),
        ]
        return pairs.compactMap { cursor, kind in
            guard let tiff = cursor.image.tiffRepresentation else { return nil }
            return (tiff, kind)
        }
    }()

    public static func resolveSemanticCursorType(for cursor: NSCursor?) -> String {
        guard let cursor else { return "arrow" }
        if cursor === NSCursor.pointingHand { return "pointer" }
        if cursor === NSCursor.iBeam { return "text" }
        if cursor === NSCursor.openHand { return "grab" }
        if cursor === NSCursor.closedHand { return "grabbing" }
        if cursor === NSCursor.crosshair { return "crosshair" }
        if cursor === NSCursor.resizeLeftRight { return "resize-ew" }
        if cursor === NSCursor.resizeUpDown { return "resize-ns" }
        if cursor === NSCursor.operationNotAllowed { return "not-allowed" }
        if cursor === NSCursor.arrow { return "arrow" }
        if let tiff = cursor.image.tiffRepresentation {
            for entry in cachedSystemCursorFingerprints where entry.data == tiff {
                return entry.type
            }
        }
        return "arrow"
    }

    public static func convertCocoaScreenPointToTopDown(
        _ point: NSPoint,
        primaryScreenHeight: CGFloat
    ) -> NSPoint {
        NSPoint(x: point.x, y: primaryScreenHeight - point.y)
    }

    private func recordCursorSample(clicked: Bool) {
        guard isRecording, !isPaused else { return }
        let screenPoint = NSEvent.mouseLocation
        // Cocoa `NSEvent.mouseLocation` is anchored at the bottom-left of the primary display
        // (`NSScreen.screens.first`), NOT `NSScreen.main` (which shifts with the focused window).
        let primaryHeight = NSScreen.screens.first?.frame.height
            ?? NSScreen.main?.frame.height
            ?? captureBounds.height
        let topDown = Self.convertCocoaScreenPointToTopDown(screenPoint, primaryScreenHeight: primaryHeight)
        let nx = min(1.0, max(0.0, Double((topDown.x - captureBounds.minX) / max(1, captureBounds.width))))
        let ny = min(1.0, max(0.0, Double((topDown.y - captureBounds.minY) / max(1, captureBounds.height))))
        let cursorType = Self.resolveSemanticCursorType(for: NSCursor.currentSystem)
        cursorSamples.append(
            RecordedCursorSample(
                timeSec: currentRecordingElapsedSec(),
                nx: nx,
                ny: ny,
                clicked: clicked,
                visible: true,
                cursorType: cursorType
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
                    visible: $0.visible,
                    interactionType: $0.clicked ? "click" : "move",
                    cursorType: $0.cursorType
                )
            }
        )
        if let data = try? JSONEncoder().encode(v2) {
            try? data.write(to: cursorURL, options: .atomic)
            return cursorURL
        }
        return nil
    }

    private func buildContentFilterAndBounds(
        content: SCShareableContent
    ) throws -> (filter: SCContentFilter, bounds: CGRect, displayID: CGDirectDisplayID, isWindowSource: Bool) {
        if let pendingPickerFilter {
            let bounds = NSScreen.main?.frame ?? CGRect(x: 0, y: 0, width: 1920, height: 1080)
            return (pendingPickerFilter, bounds, CGMainDisplayID(), false)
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
            let matchingDisplay = content.displays.first {
                $0.frame.intersects(targetWin.frame)
                    || $0.frame.contains(CGPoint(x: targetWin.frame.midX, y: targetWin.frame.midY))
            }
            return (
                SCContentFilter(desktopIndependentWindow: targetWin),
                targetWin.frame,
                matchingDisplay?.displayID ?? CGMainDisplayID(),
                true
            )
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
        return (
            SCContentFilter(display: display, excludingWindows: excludedWindows),
            display.frame,
            display.displayID,
            false
        )
    }
}

extension NativeScreenCaptureManager: SCStreamDelegate, SCStreamOutput {
    public nonisolated func stream(_ stream: SCStream, didStopWithError error: Error) {
        let streamID = ObjectIdentifier(stream)
        let errText = error.localizedDescription
        Task { @MainActor [weak self] in
            guard let self else { return }
            if let auxStream = self.systemAudioStream, ObjectIdentifier(auxStream) == streamID {
                logCaptureWarning("Auxiliary system audio stream stopped: \(errText)")
                self.systemAudioStream = nil
                return
            }
            logCaptureError("ScreenCaptureKit stream stopped with error: \(errText)")
            if self.isRecording {
                let saved = await self.stopRecording()
                if saved == nil, self.lastError == nil {
                    self.lastError = errText
                }
            } else {
                self.lastError = errText
                self.stopTimersAndCursorSampling()
                DesktopIconsOverlayController.shared.hide()
            }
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

private final class AVAssetWriterAudioSink: CaptureMixedAudioSink {
    private weak var writer: AVAssetWriter?
    private let input: AVAssetWriterInput
    private let onAppendFailure: (String) -> Void

    init(
        writer: AVAssetWriter,
        input: AVAssetWriterInput,
        onAppendFailure: @escaping (String) -> Void
    ) {
        self.writer = writer
        self.input = input
        self.onAppendFailure = onAppendFailure
    }

    var canAcceptMediaData: Bool {
        writer?.status == .writing
    }

    var isReadyForMoreMediaData: Bool {
        guard writer?.status == .writing else { return false }
        return input.isReadyForMoreMediaData
    }

    @discardableResult
    func append(_ sampleBuffer: CMSampleBuffer) -> Bool {
        guard let writer, writer.status == .writing else { return false }
        guard input.isReadyForMoreMediaData else { return false }
        let ok = input.append(sampleBuffer)
        if !ok {
            let desc = writer.error.map { "\($0)" } ?? "AVAssetWriter status \(writer.status.rawValue)"
            onAppendFailure("Audio append failed: \(desc)")
        }
        return ok
    }
}

/// Hardened `AVAssetWriter` sink for ScreenCaptureKit video + mixed system/mic audio.
///
/// Key invariants enforced to prevent 0-byte / failed MP4 files:
/// 1. Validates `CMSampleBufferIsValid`, `CMSampleBufferDataIsReady`, non-nil `CVImageBuffer`,
///    valid numeric PTS, and `SCStreamFrameInfo.status == .complete` before accepting any video frame.
/// 2. Starts the `AVAssetWriter` session strictly on the FIRST valid `.complete` screen video frame,
///    dropping pre-session audio frames until the session origin is established.
/// 3. Enforces strictly increasing video PTS via `CaptureVideoTimestampGate` and subtracts
///    accumulated pause duration via `CaptureSampleTimingHelper.retimedSampleBuffer`.
/// 4. Mixes `.audio` and `.microphone` into ONE monotonic 48 kHz stereo AAC track via
///    `CaptureAudioTrackMixer` (handling mono/24-bit int/off-rate mic formats and preventing PTS collisions).
/// 5. Guards every `append` / `endSession` / `finishWriting` against `writer.status == .writing`
///    and surfaces failures cleanly via `CaptureWriterFinishResult`.
public final class CaptureWriterSink: @unchecked Sendable {
    public struct Configuration: Sendable {
        public let outputURL: URL
        public let width: Int
        public let height: Int
        public let fps: Int
        public let bitrate: Int
        public let includesSystemAudio: Bool
        public let includesMicrophone: Bool
        public let captureAecReference: Bool
        public let microphoneGain: Double
        public let enableAudioTicker: Bool
        public let movieFragmentInterval: CMTime

        public init(
            outputURL: URL,
            width: Int,
            height: Int,
            fps: Int = 60,
            bitrate: Int? = nil,
            includesSystemAudio: Bool = false,
            includesMicrophone: Bool = false,
            captureAecReference: Bool = false,
            microphoneGain: Double = 1.4,
            enableAudioTicker: Bool = true,
            movieFragmentInterval: CMTime = CMTime(seconds: 1, preferredTimescale: 600)
        ) {
            let safeW = CaptureSizing.evenFloor(width)
            let safeH = CaptureSizing.evenFloor(height)
            let safeFps = max(1, fps)
            self.outputURL = outputURL
            self.width = safeW
            self.height = safeH
            self.fps = safeFps
            self.bitrate = bitrate ?? CaptureSizing.defaultVideoBitrate(width: safeW, height: safeH, fps: safeFps)
            self.includesSystemAudio = includesSystemAudio
            self.includesMicrophone = includesMicrophone
            self.captureAecReference = captureAecReference
            self.microphoneGain = microphoneGain
            self.enableAudioTicker = enableAudioTicker
            self.movieFragmentInterval = movieFragmentInterval
        }
    }

    private let pauseLock = NSLock()
    private var paused: Bool = false
    private var pauseStartedAt: CMTime?
    private var totalPausedDuration: CMTime = .zero
    private var clock: CaptureTimelineClock = { CMClockGetTime(CMClockGetHostTimeClock()) }

    // Serialized on `writerQueue` in production (or the calling thread in deterministic unit tests).
    private var tickerQueue: DispatchQueue?
    private var audioTicker: DispatchSourceTimer?
    private var enableAudioTicker: Bool = true
    private var outputURL: URL?
    private var targetFPS: Int = 60
    private var assetWriter: AVAssetWriter?
    private var videoInput: AVAssetWriterInput?
    private var audioInput: AVAssetWriterInput?
    private var audioSink: AVAssetWriterAudioSink?
    private var audioMixer: CaptureAudioTrackMixer?
    private var videoTimestampGate = CaptureVideoTimestampGate()
    private var didStartSession: Bool = false
    private var sessionStartPTS: CMTime?
    private var writtenVideoFrames: Int = 0
    private var droppedVideoFrames: Int = 0
    private var ignoredNonCompleteFrames: Int = 0
    private var failureMessage: String?
    private var isClosed: Bool = true
    private var onWriterFailure: (@Sendable (String) -> Void)?

    public init() {}

    public var isVideoInputReady: Bool {
        guard !isClosed, let writer = assetWriter, writer.status == .writing, let vIn = videoInput else {
            return false
        }
        return vIn.isReadyForMoreMediaData
    }

    public var hasStartedSession: Bool {
        didStartSession
    }

    public var currentWriterStatus: AVAssetWriter.Status {
        assetWriter?.status ?? .unknown
    }

    public func configure(
        configuration: Configuration,
        queue: DispatchQueue? = nil,
        clock: CaptureTimelineClock? = nil,
        onWriterFailure: (@Sendable (String) -> Void)? = nil
    ) throws {
        stopAudioTicker()
        try? FileManager.default.removeItem(at: configuration.outputURL)
        try FileManager.default.createDirectory(
            at: configuration.outputURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )

        let writer = try AVAssetWriter(outputURL: configuration.outputURL, fileType: .mp4)
        if configuration.movieFragmentInterval.isValid,
           configuration.movieFragmentInterval.isNumeric,
           CMTimeCompare(configuration.movieFragmentInterval, .zero) > 0 {
            writer.movieFragmentInterval = configuration.movieFragmentInterval
        }

        let videoSettings: [String: Any] = [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: configuration.width,
            AVVideoHeightKey: configuration.height,
            AVVideoColorPropertiesKey: CaptureVideoColor.videoColorProperties,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: configuration.bitrate,
                AVVideoExpectedSourceFrameRateKey: configuration.fps,
                AVVideoAllowFrameReorderingKey: false,
                AVVideoMaxKeyFrameIntervalKey: CaptureSizing.videoKeyFrameInterval(fps: configuration.fps),
                AVVideoMaxKeyFrameIntervalDurationKey: 1,
            ],
        ]
        let vInput = AVAssetWriterInput(mediaType: .video, outputSettings: videoSettings)
        vInput.expectsMediaDataInRealTime = true
        guard writer.canAdd(vInput) else {
            throw CaptureError.writerSetupFailed(
                "Cannot attach H.264 video input (\(configuration.width)x\(configuration.height))"
            )
        }
        writer.add(vInput)

        var aInput: AVAssetWriterInput?
        var aSink: AVAssetWriterAudioSink?
        var mixer: CaptureAudioTrackMixer?
        if configuration.includesSystemAudio || configuration.includesMicrophone {
            let audioSettings: [String: Any] = [
                AVFormatIDKey: kAudioFormatMPEG4AAC,
                AVSampleRateKey: 48_000,
                AVNumberOfChannelsKey: 2,
                AVEncoderBitRateKey: 192_000,
            ]
            let audioWriterInput = AVAssetWriterInput(mediaType: .audio, outputSettings: audioSettings)
            audioWriterInput.expectsMediaDataInRealTime = true
            guard writer.canAdd(audioWriterInput) else {
                throw CaptureError.writerSetupFailed("Cannot attach AAC audio input")
            }
            writer.add(audioWriterInput)
            aInput = audioWriterInput

            let sink = AVAssetWriterAudioSink(writer: writer, input: audioWriterInput) { [weak self] reason in
                self?.recordFailure(reason)
            }
            aSink = sink
            mixer = CaptureAudioTrackMixer(
                input: sink,
                includesSystemAudio: configuration.includesSystemAudio,
                includesMicrophone: configuration.includesMicrophone,
                microphoneGain: configuration.microphoneGain,
                take: configuration.outputURL,
                captureAecReference: configuration.captureAecReference,
                clock: { [weak self] in self?.timelineNow() ?? .invalid }
            )
        }

        if mixer == nil {
            // Nothing to hear, so nothing to transcribe either.
            for source in ["voice", "system"] { CaptureSourceWav(take: configuration.outputURL, source: source).finish() }
        }

        guard writer.startWriting() else {
            let errMsg = writer.error.map { "\($0)" }
                ?? "AVAssetWriter.startWriting() returned false (status=\(writer.status.rawValue))"
            logCaptureError("AVAssetWriter.startWriting() failed for \(configuration.outputURL.lastPathComponent): \(errMsg)")
            throw CaptureError.writerSetupFailed(writer.error?.localizedDescription ?? errMsg)
        }

        pauseLock.lock()
        self.paused = false
        self.pauseStartedAt = nil
        self.totalPausedDuration = .zero
        self.clock = clock ?? { CMClockGetTime(CMClockGetHostTimeClock()) }
        pauseLock.unlock()

        self.tickerQueue = queue
        self.enableAudioTicker = configuration.enableAudioTicker
        self.outputURL = configuration.outputURL
        self.targetFPS = configuration.fps
        self.assetWriter = writer
        self.videoInput = vInput
        self.audioInput = aInput
        self.audioSink = aSink
        self.audioMixer = mixer
        self.videoTimestampGate = CaptureVideoTimestampGate()
        self.didStartSession = false
        self.sessionStartPTS = nil
        self.writtenVideoFrames = 0
        self.droppedVideoFrames = 0
        self.ignoredNonCompleteFrames = 0
        self.failureMessage = nil
        self.isClosed = false
        self.onWriterFailure = onWriterFailure
    }

    public func setPaused(_ shouldPause: Bool) {
        pauseLock.lock()
        let now = clock()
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
        pauseLock.unlock()
    }

    public func timelineNow() -> CMTime {
        pauseLock.lock()
        let isPaused = paused
        let offset = totalPausedDuration
        let pausedAt = pauseStartedAt
        let currentClock = clock
        pauseLock.unlock()

        let rawNow = isPaused ? (pausedAt ?? currentClock()) : currentClock()
        guard rawNow.isValid, rawNow.isNumeric else { return .invalid }
        guard offset.isValid, offset.isNumeric else { return rawNow }
        return CMTimeSubtract(rawNow, offset)
    }

    private func currentPauseState() -> (paused: Bool, offset: CMTime) {
        pauseLock.lock()
        let state = (paused, totalPausedDuration)
        pauseLock.unlock()
        return state
    }

    public func append(sampleBuffer: CMSampleBuffer, type: SCStreamOutputType) {
        switch type {
        case .screen:
            append(sampleBuffer: sampleBuffer, kind: .screen)
        case .audio:
            append(sampleBuffer: sampleBuffer, kind: .systemAudio)
        case .microphone:
            append(sampleBuffer: sampleBuffer, kind: .microphone)
        @unknown default:
            break
        }
    }

    public func append(sampleBuffer: CMSampleBuffer, kind: CaptureSampleKind) {
        guard !isClosed, let writer = assetWriter else { return }
        guard CMSampleBufferIsValid(sampleBuffer), CMSampleBufferDataIsReady(sampleBuffer) else {
            if kind == .screen {
                ignoredNonCompleteFrames += 1
            }
            return
        }

        if writer.status == .failed {
            let desc = writer.error.map { "\($0)" } ?? "status=\(writer.status.rawValue)"
            recordFailure("AVAssetWriter failed before append: \(desc)")
            return
        }
        guard writer.status == .writing else { return }

        let pauseState = currentPauseState()
        if pauseState.paused {
            return
        }

        switch kind {
        case .systemAudio:
            guard didStartSession else { return }
            guard let retimed = CaptureSampleTimingHelper.retimedSampleBuffer(
                sampleBuffer,
                subtracting: pauseState.offset
            ) else {
                return
            }
            audioMixer?.ingest(retimed, from: .system)

        case .microphone:
            guard didStartSession else { return }
            guard let retimed = CaptureSampleTimingHelper.retimedSampleBuffer(
                sampleBuffer,
                subtracting: pauseState.offset
            ) else {
                return
            }
            audioMixer?.ingest(retimed, from: .microphone)

        case .screen:
            guard CaptureSampleTimingHelper.isCompleteScreenFrame(sampleBuffer) else {
                ignoredNonCompleteFrames += 1
                return
            }
            guard let retimed = CaptureSampleTimingHelper.retimedSampleBuffer(
                sampleBuffer,
                subtracting: pauseState.offset
            ) else {
                return
            }
            guard let vIn = videoInput else { return }
            let pts = CMSampleBufferGetPresentationTimeStamp(retimed)
            switch videoTimestampGate.check(pts) {
            case .admit:
                break
            case .invalid:
                if videoTimestampGate.rejectedCount == 1 {
                    logCaptureWarning("Refused screen video frame with invalid/non-numeric PTS.")
                }
                return
            case .notAfterPrevious(let previous):
                if videoTimestampGate.rejectedCount == 1 {
                    logCaptureWarning(
                        "Refused non-monotonic screen frame (pts=\(CMTimeGetSeconds(pts))s <= prev=\(CMTimeGetSeconds(previous))s, pauseOffset=\(CMTimeGetSeconds(pauseState.offset))s)."
                    )
                }
                return
            }

            if !didStartSession {
                guard writer.status == .writing else {
                    let desc = writer.error.map { "\($0)" } ?? "status=\(writer.status.rawValue)"
                    recordFailure("AVAssetWriter not writing at session start: \(desc)")
                    return
                }
                writer.startSession(atSourceTime: pts)
                didStartSession = true
                sessionStartPTS = pts
                audioMixer?.beginTimeline(at: pts)
                if enableAudioTicker {
                    startAudioTickerIfNeeded()
                }
                if let pb = CMSampleBufferGetImageBuffer(retimed) {
                    let w = CVPixelBufferGetWidth(pb)
                    let h = CVPixelBufferGetHeight(pb)
                    let fmt = Self.fourCCString(CVPixelBufferGetPixelFormatType(pb))
                    logCaptureInfo(
                        "Session started on first complete frame: pts=\(String(format: "%.3f", CMTimeGetSeconds(pts)))s buffer=\(w)x\(h) fmt=\(fmt)"
                    )
                }
            }

            if writer.status == .failed {
                let desc = writer.error.map { "\($0)" } ?? "status=\(writer.status.rawValue)"
                recordFailure("AVAssetWriter failed after startSession: \(desc)")
                return
            }
            guard writer.status == .writing else { return }

            guard vIn.isReadyForMoreMediaData else {
                droppedVideoFrames += 1
                return
            }

            videoTimestampGate.record(pts)
            let appended = vIn.append(retimed)
            if appended {
                writtenVideoFrames += 1
            } else {
                droppedVideoFrames += 1
                let desc = writer.error.map { "\($0)" } ?? "AVAssetWriter status \(writer.status.rawValue)"
                recordFailure("Video append failed: \(desc)")
            }
        }
    }

    /// Advances the audio mixer cursor to `timelineNow()`. Called automatically by the 10 ms ticker
    /// in production and callable directly by deterministic unit tests.
    public func tickAudio() {
        guard !isClosed else { return }
        if let writer = assetWriter, writer.status == .failed {
            let desc = writer.error.map { "\($0)" } ?? "status=\(writer.status.rawValue)"
            recordFailure("AVAssetWriter failed during capture: \(desc)")
            return
        }
        audioMixer?.tick()
    }

    public func cancel(on queue: DispatchQueue? = nil) async {
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            let work: @Sendable () -> Void = {
                self.cancelOnCurrentQueue()
                continuation.resume()
            }
            if let queue {
                queue.async(execute: work)
            } else {
                work()
            }
        }
    }

    public func cancelSynchronously(on queue: DispatchQueue? = nil) {
        if let queue {
            queue.sync {
                self.cancelOnCurrentQueue()
            }
        } else {
            self.cancelOnCurrentQueue()
        }
    }

    private func cancelOnCurrentQueue() {
        stopAudioTicker()
        isClosed = true
        let writer = assetWriter
        assetWriter = nil
        videoInput = nil
        audioInput = nil
        audioSink = nil
        audioMixer = nil
        didStartSession = false
        sessionStartPTS = nil
        onWriterFailure = nil
        if let writer, writer.status == .writing {
            writer.cancelWriting()
        }
    }

    public func finish(
        on queue: DispatchQueue? = nil,
        atSourceTime explicitEnd: CMTime? = nil
    ) async -> CaptureWriterFinishResult {
        await withCheckedContinuation { (continuation: CheckedContinuation<CaptureWriterFinishResult, Never>) in
            let work: @Sendable () -> Void = {
                self.finishOnCurrentQueue(explicitEnd: explicitEnd) { result in
                    continuation.resume(returning: result)
                }
            }
            if let queue {
                queue.async(execute: work)
            } else {
                work()
            }
        }
    }

    private func finishOnCurrentQueue(
        explicitEnd: CMTime?,
        completion: @escaping @Sendable (CaptureWriterFinishResult) -> Void
    ) {
        stopAudioTicker()
        isClosed = true
        onWriterFailure = nil

        let url = outputURL ?? URL(fileURLWithPath: "/dev/null")
        let writer = assetWriter
        let vIn = videoInput
        let aIn = audioInput
        let hadSession = didStartSession
        let written = writtenVideoFrames
        let dropped = droppedVideoFrames
        let refused = videoTimestampGate.rejectedCount
        let ignored = ignoredNonCompleteFrames
        var priorFailure = failureMessage

        if let writer {
            if !hadSession || written == 0 {
                if writer.status == .writing {
                    writer.cancelWriting()
                }
                if priorFailure == nil {
                    priorFailure = "No valid screen video frames were captured before recording stopped (ignoredNonComplete=\(ignored), dropped=\(dropped), refused=\(refused))."
                }
            } else if writer.status == .writing {
                let endPTS = resolveSessionEndTime(explicitEnd: explicitEnd)
                audioMixer?.finish(atSourceTime: endPTS)
                if writer.status == .writing {
                    writer.endSession(atSourceTime: endPTS)
                    vIn?.markAsFinished()
                    aIn?.markAsFinished()
                } else if priorFailure == nil {
                    priorFailure = writer.error.map { "\($0)" }
                        ?? "AVAssetWriter left writing state during audio flush (status=\(writer.status.rawValue))."
                }
            } else if priorFailure == nil {
                priorFailure = writer.error.map { "\($0)" }
                    ?? "AVAssetWriter was not in writing state at finish (status=\(writer.status.rawValue))."
            }
        } else if priorFailure == nil {
            priorFailure = "AVAssetWriter was not configured."
        }

        let shouldFinishWriting = (writer?.status == .writing) && hadSession && written > 0

        assetWriter = nil
        videoInput = nil
        audioInput = nil
        audioSink = nil
        audioMixer = nil
        didStartSession = false
        sessionStartPTS = nil

        let capturedPriorFailure = priorFailure
        let finalizeResult: @Sendable (AVAssetWriter.Status, String?) -> CaptureWriterFinishResult = { finalStatus, writerErr in
            let fileSize: UInt64 = {
                guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
                      let num = attrs[.size] as? NSNumber else {
                    return 0
                }
                return num.uint64Value
            }()
            var errorDesc = capturedPriorFailure
            if finalStatus != .completed {
                errorDesc = errorDesc ?? writerErr ?? "AVAssetWriter finished with status \(finalStatus.rawValue)."
            } else if fileSize == 0 {
                errorDesc = errorDesc ?? "AVAssetWriter completed but produced a 0-byte MP4 file."
            }
            let result = CaptureWriterFinishResult(
                outputURL: url,
                status: finalStatus,
                errorDescription: errorDesc,
                writtenVideoFrames: written,
                droppedVideoFrames: dropped,
                refusedVideoFrames: refused,
                ignoredNonCompleteFrames: ignored,
                fileSizeBytes: fileSize
            )
            if result.succeeded {
                logCaptureInfo(
                    "Writer finished OK: file=\(url.lastPathComponent) bytes=\(fileSize) videoFrames=\(written) dropped=\(dropped) refused=\(refused) ignoredNonComplete=\(ignored)"
                )
            } else {
                logCaptureError(
                    "Writer FAILED: file=\(url.lastPathComponent) status=\(finalStatus.rawValue) bytes=\(fileSize) videoFrames=\(written) dropped=\(dropped) refused=\(refused) ignoredNonComplete=\(ignored) error=\(errorDesc ?? "unknown")"
                )
            }
            return result
        }

        if shouldFinishWriting, let writer {
            let writerBox = CaptureUncheckedSendableBox(writer)
            writer.finishWriting {
                let finishedWriter = writerBox.value
                let status = finishedWriter.status
                let err = finishedWriter.error.map { "\($0)" }
                completion(finalizeResult(status, err))
            }
        } else {
            let status = writer?.status ?? .failed
            let err = writer?.error.map { "\($0)" }
            completion(finalizeResult(status, err))
        }
    }

    private func resolveSessionEndTime(explicitEnd: CMTime?) -> CMTime {
        let candidate = explicitEnd ?? timelineNow()
        let lastVideo = videoTimestampGate.lastRecorded
        let start = sessionStartPTS

        var best = (candidate.isValid && candidate.isNumeric) ? candidate : (lastVideo ?? start ?? .zero)
        if let lastVideo, lastVideo.isValid, lastVideo.isNumeric {
            let minAfterLastVideo = CMTimeAdd(
                lastVideo,
                CMTime(value: 1, timescale: CMTimeScale(max(1, targetFPS)))
            )
            if CMTimeCompare(best, minAfterLastVideo) < 0 {
                best = minAfterLastVideo
            }
        }
        if let start, start.isValid, start.isNumeric, CMTimeCompare(best, start) < 0 {
            best = start
        }
        return best
    }

    private func startAudioTickerIfNeeded() {
        guard audioMixer != nil, audioTicker == nil, let queue = tickerQueue else { return }
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(
            deadline: .now() + .milliseconds(10),
            repeating: .milliseconds(10),
            leeway: .milliseconds(5)
        )
        timer.setEventHandler { [weak self] in
            self?.tickAudio()
        }
        audioTicker = timer
        timer.resume()
    }

    private func stopAudioTicker() {
        audioTicker?.cancel()
        audioTicker = nil
    }

    private func recordFailure(_ reason: String) {
        guard failureMessage == nil else { return }
        failureMessage = reason
        logCaptureError("CaptureWriterSink failure: \(reason)")
        let callback = onWriterFailure
        onWriterFailure = nil
        callback?(reason)
    }

    private static func fourCCString(_ code: OSType) -> String {
        let bytes: [UInt8] = [
            UInt8((code >> 24) & 0xFF),
            UInt8((code >> 16) & 0xFF),
            UInt8((code >> 8) & 0xFF),
            UInt8(code & 0xFF),
        ]
        return String(bytes: bytes, encoding: .ascii) ?? String(format: "0x%08x", code)
    }
}

@available(macOS 14.0, *)
private final class SystemContentPickerBridge: NSObject, SCContentSharingPickerObserver {
    private let onFilter: @Sendable (CaptureUncheckedSendableBox<SCContentFilter>) -> Void
    private let onCancel: @Sendable () -> Void
    private let onError: @Sendable (String) -> Void

    init(
        onFilter: @escaping @Sendable (CaptureUncheckedSendableBox<SCContentFilter>) -> Void,
        onCancel: @escaping @Sendable () -> Void = {},
        onError: @escaping @Sendable (String) -> Void = { _ in }
    ) {
        self.onFilter = onFilter
        self.onCancel = onCancel
        self.onError = onError
        super.init()
        SCContentSharingPicker.shared.add(self)
    }

    deinit {
        SCContentSharingPicker.shared.remove(self)
    }

    func contentSharingPicker(_ picker: SCContentSharingPicker, didCancelFor stream: SCStream?) {
        onCancel()
    }

    func contentSharingPicker(_ picker: SCContentSharingPicker, didUpdateWith filter: SCContentFilter, for stream: SCStream?) {
        onFilter(CaptureUncheckedSendableBox(filter))
    }

    func contentSharingPickerStartDidFailWithError(_ error: Error) {
        onError(error.localizedDescription)
    }
}

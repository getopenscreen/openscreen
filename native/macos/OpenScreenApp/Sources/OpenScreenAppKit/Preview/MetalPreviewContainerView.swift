import AppKit
import AVFoundation
import COpenScreenCore
import CoreGraphics
import CoreMedia
import CoreVideo
import Foundation
import OpenScreenCoreBridge
import QuartzCore
import SwiftUI

/// Non-blocking zero-copy VideoToolbox hardware video decoder with:
/// - Zero main-thread blocking (`copyPixelBuffer` returns in < 0.05ms with cached or held `CVPixelBuffer`)
/// - 100% zero-copy scrub decode via persistent `AVAssetReader` + `AVAssetReaderTrackOutput`
///   (`kCVPixelFormatType_32BGRA` + `kCVPixelBufferMetalCompatibilityKey` + IOSurface, ZERO `CGImage` roundtrip!)
/// - Latest-wins coalesced background scrub worker with strict generation & monotonic closer-to-target
///   acceptance (eliminating out-of-order / backward / ±0.35s keyframe-snap glitches)
/// - Exact-PTS LRU `CVPixelBuffer` cache that promotes `lastValidFrame` on every hit + EOF frame hold
/// - Coalesced continuous `AVPlayer` + `AVPlayerItemVideoOutput` zero-copy playback path with
///   `itemTimeForDisplay` validation (no overlapping seeks, no stale pre-seek cache poisoning)
/// - Full `os_perf_record_video_decode` (`videotoolbox`) telemetry reporting
public final class ZeroCopyPreviewPlayer: ObservableObject, @unchecked Sendable {
    private let lock = NSLock()
    private let decodeQueue = DispatchQueue(label: "com.getopenscreen.video.hwdecode", qos: .userInteractive)

    // Playback zero-copy AVPlayerItemVideoOutput
    private var player: AVPlayer?
    private var videoOutput: AVPlayerItemVideoOutput?
    private var asset: AVURLAsset?
    private var videoTrack: AVAssetTrack?
    private var loadedPath: String?

    // Coalesced playback seek state (prevents overlapping AVPlayer.seek bursts and stale pre-seek frames)
    private var playbackActive: Bool = false
    private var playbackTargetRate: Float = 1.0
    private var playbackSeekInFlight: Bool = false
    private var playbackSeekGeneration: UInt64 = 0
    private var playbackSeekTargetSec: Double = -1

    // Pure scrub/cache/generation state machine (synchronized under `lock`)
    private var coordinator = ScrubFrameCoordinator<CVPixelBuffer>(maxCacheFrames: 32)

    // Persistent zero-copy hardware reader (accessed EXCLUSIVELY on `decodeQueue`)
    private var readerSession: ZeroCopyAssetReaderSession?
    // Latest-wins paused-only still conversion handoff (synchronized under `lock`)
    private var pendingPausedStill: (buffer: CVPixelBuffer, targetSec: Double, loadGeneration: UInt64)?

    @Published public var previewFrameImage: NSImage?
    public var perfTelemetry: OpenScreenPerfTelemetry?

    public func pausedImage(path: String?) -> NSImage? {
        lock.lock()
        defer { lock.unlock() }
        return path != nil && loadedPath == path ? previewFrameImage : nil
    }

    public init(perfTelemetry: OpenScreenPerfTelemetry? = nil) {
        self.perfTelemetry = perfTelemetry
    }

    deinit {
        player?.pause()
    }

    public var hasHeldFrame: Bool {
        lock.lock()
        defer { lock.unlock() }
        return coordinator.lastValidFrame != nil
    }

    /// Actual presentation timestamp of the currently displayed `CVPixelBuffer` (`-1` if none).
    public var lastDisplayedSourceSec: Double {
        lock.lock()
        defer { lock.unlock() }
        return coordinator.lastValidFrameSec
    }

    /// Returns `true` during the brief settle window right after scrubbing or playback stops,
    /// keeping the live Metal frame visible until `previewFrameImage` catches up to `targetSec`.
    public func isSettlingPausedImage(path: String?, targetSec: Double) -> Bool {
        let now = CACurrentMediaTime()
        lock.lock()
        defer { lock.unlock() }
        guard let path, loadedPath == path else { return false }
        return coordinator.isSettlingPausedStill(targetSec: targetSec, hostTime: now)
    }

    public func loadIfNeeded(path: String?) {
        lock.lock()
        if path == loadedPath {
            lock.unlock()
            return
        }
        let previous = player
        loadedPath = path
        player = nil
        videoOutput = nil
        asset = nil
        videoTrack = nil
        playbackActive = false
        playbackSeekInFlight = false
        playbackSeekGeneration &+= 1
        playbackSeekTargetSec = -1
        pendingPausedStill = nil
        coordinator.resetForNewAsset()
        lock.unlock()

        previous?.pause()
        decodeQueue.async { [weak self] in
            self?.readerSession?.cancel()
            self?.readerSession = nil
        }
        DispatchQueue.main.async { [weak self] in self?.previewFrameImage = nil }
        guard let path, !path.isEmpty else { return }
        let url = URL(fileURLWithPath: path)
        guard FileManager.default.fileExists(atPath: url.path) else {
            return
        }

        let urlAsset = AVURLAsset(url: url, options: [AVURLAssetPreferPreciseDurationAndTimingKey: true])
        let item = AVPlayerItem(asset: urlAsset)
        let attrs: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferMetalCompatibilityKey as String: true,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:] as [String: Any],
        ]
        let output = AVPlayerItemVideoOutput(pixelBufferAttributes: attrs)
        item.add(output)
        let avPlayer = AVPlayer(playerItem: item)
        avPlayer.isMuted = true
        avPlayer.automaticallyWaitsToMinimizeStalling = false

        let durSec = CMTimeGetSeconds(urlAsset.duration)
        let track = urlAsset.tracks(withMediaType: .video).first
        let nominalFPS = Double(track?.nominalFrameRate ?? 0)
        let minDurSec = track.map { CMTimeGetSeconds($0.minFrameDuration) } ?? 0
        let frameDurSec: Double = {
            if nominalFPS.isFinite && nominalFPS >= 5.0 && nominalFPS <= 240.0 {
                return 1.0 / nominalFPS
            }
            if minDurSec.isFinite && minDurSec >= (1.0 / 240.0) && minDurSec <= 0.2 {
                return minDurSec
            }
            return 1.0 / 30.0
        }()

        lock.lock()
        guard self.loadedPath == path else {
            lock.unlock()
            avPlayer.pause()
            return
        }
        self.asset = urlAsset
        self.videoTrack = track
        self.player = avPlayer
        self.videoOutput = output
        self.coordinator.updateAssetMetadata(durationSec: durSec, nominalFrameDurationSec: frameDurSec)
        let shouldStart = self.coordinator.enqueueWarmDecode(sourceSec: 0.0, needsStillImage: true)
        lock.unlock()

        if shouldStart {
            decodeQueue.async { [weak self] in
                self?.drainDecodeLoop()
            }
        }
    }

    public func syncPlaybackTransport(playing: Bool, sourceSec: Double, rate: Double) {
        lock.lock()
        let avPlayer = player
        let dur = coordinator.assetDurationSec
        let loadGen = coordinator.loadGeneration
        let wasPlaying = playbackActive
        let seekInFlight = playbackSeekInFlight
        let seekTarget = playbackSeekTargetSec
        lock.unlock()
        guard let avPlayer else { return }

        let safeSec = ScrubFrameCoordinator<CVPixelBuffer>.clampSourceSec(sourceSec, duration: dur)
        if playing {
            if !wasPlaying {
                // Release scrub AVAssetReader while active playback runs on AVPlayer.
                decodeQueue.async { [weak self] in
                    self?.readerSession?.cancel()
                    self?.readerSession = nil
                }
            }
            let targetRate = Float(max(0.25, min(4.0, rate)))
            let currentSec = CMTimeGetSeconds(avPlayer.currentTime())
            let drifted = !currentSec.isFinite || abs(currentSec - safeSec) > 0.16
            let needsSeek = drifted && (!seekInFlight || abs(seekTarget - safeSec) > 0.5)

            if needsSeek {
                lock.lock()
                playbackActive = true
                playbackTargetRate = targetRate
                playbackSeekInFlight = true
                playbackSeekTargetSec = safeSec
                playbackSeekGeneration &+= 1
                let seekGen = playbackSeekGeneration
                lock.unlock()

                if avPlayer.rate != 0 {
                    avPlayer.pause()
                }
                let target = CMTime(seconds: safeSec, preferredTimescale: 600)
                let tol = CMTime(seconds: 0.03, preferredTimescale: 600)
                avPlayer.seek(to: target, toleranceBefore: tol, toleranceAfter: tol) { [weak self] _ in
                    self?.handlePlaybackSeekCompleted(
                        loadGeneration: loadGen,
                        seekGeneration: seekGen
                    )
                }
            } else {
                lock.lock()
                playbackActive = true
                playbackTargetRate = targetRate
                let stillSeeking = playbackSeekInFlight
                lock.unlock()
                if !stillSeeking && abs(avPlayer.rate - targetRate) > 0.01 {
                    avPlayer.rate = targetRate
                }
            }
        } else {
            lock.lock()
            playbackActive = false
            playbackSeekInFlight = false
            playbackSeekGeneration &+= 1
            lock.unlock()
            if avPlayer.rate != 0 {
                avPlayer.pause()
            }
        }
    }

    private func handlePlaybackSeekCompleted(
        loadGeneration loadGen: UInt64,
        seekGeneration seekGen: UInt64
    ) {
        lock.lock()
        guard coordinator.loadGeneration == loadGen,
              playbackSeekGeneration == seekGen else {
            lock.unlock()
            return
        }
        playbackSeekInFlight = false
        let shouldPlay = playbackActive
        lock.unlock()

        if shouldPlay {
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.lock.lock()
                let stillActive = self.coordinator.loadGeneration == loadGen
                    && self.playbackSeekGeneration == seekGen
                    && self.playbackActive
                let avPlayer = stillActive ? self.player : nil
                let targetRate = self.playbackTargetRate
                self.lock.unlock()
                if let avPlayer, abs(avPlayer.rate - targetRate) > 0.01 {
                    avPlayer.rate = targetRate
                }
            }
        }
    }

    /// Non-blocking frame fetch for both playback and high-frequency scrubbing.
    /// Returns immediately (< 0.2ms) with zero-copy `AVPlayerItemVideoOutput` buffer, LRU cache hit,
    /// or held `lastValidFrame`, while coalescing zero-copy `AVAssetReader` scrub decodes onto `decodeQueue`.
    public func copyPixelBuffer(
        atSourceSec sourceSec: Double,
        playing: Bool = false,
        scrubbing: Bool = false
    ) -> CVPixelBuffer? {
        let t0 = CACurrentMediaTime()

        // 1. Active playback path: non-blocking zero-copy IOSurface fetch from AVPlayerItemVideoOutput
        if playing && !scrubbing {
            lock.lock()
            let avPlayer = player
            let output = videoOutput
            let dur = coordinator.assetDurationSec
            let seekInFlight = playbackSeekInFlight
            let held = coordinator.lastValidFrame
            let perf = perfTelemetry
            lock.unlock()

            let clampedSec = ScrubFrameCoordinator<CVPixelBuffer>.clampSourceSec(sourceSec, duration: dur)
            if !seekInFlight, let avPlayer, let output {
                let itemTime = output.itemTime(forHostTime: CACurrentMediaTime())
                let lookupTime = (itemTime.isValid && itemTime.isNumeric)
                    ? itemTime
                    : CMTime(seconds: clampedSec, preferredTimescale: 600)
                if output.hasNewPixelBuffer(forItemTime: lookupTime) {
                    var displayTime = CMTime.invalid
                    if let fresh = output.copyPixelBuffer(forItemTime: lookupTime, itemTimeForDisplay: &displayTime) {
                        let actualSec = Self.resolveActualSeconds(
                            displayTime: displayTime,
                            fallbackTime: avPlayer.currentTime(),
                            defaultSec: clampedSec
                        )
                        lock.lock()
                        let accepted = coordinator.acceptPlaybackFrame(
                            fresh,
                            actualSec: actualSec,
                            expectedSec: clampedSec,
                            seekInFlight: seekInFlight
                        )
                        lock.unlock()
                        if accepted {
                            let decodeMs = (CACurrentMediaTime() - t0) * 1000.0
                            perf?.recordVideoDecode(
                                decodeMs: decodeMs,
                                cacheHit: false,
                                keyframePreview: false,
                                isHardware: true,
                                backend: "videotoolbox"
                            )
                            return fresh
                        }
                    }
                }

                // Fallback to current player time if host-time buffer was already latched
                let curTime = avPlayer.currentTime()
                if curTime.isValid && curTime.isNumeric {
                    var displayTime = CMTime.invalid
                    if let fresh = output.copyPixelBuffer(forItemTime: curTime, itemTimeForDisplay: &displayTime) {
                        let actualSec = Self.resolveActualSeconds(
                            displayTime: displayTime,
                            fallbackTime: curTime,
                            defaultSec: clampedSec
                        )
                        lock.lock()
                        let accepted = coordinator.acceptPlaybackFrame(
                            fresh,
                            actualSec: actualSec,
                            expectedSec: clampedSec,
                            seekInFlight: seekInFlight
                        )
                        lock.unlock()
                        if accepted {
                            return fresh
                        }
                    }
                }
            }

            // Between frames or while playback seek aligns: hold last valid frame (never flash black)
            if held == nil {
                lock.lock()
                let shouldStart = coordinator.enqueueWarmDecode(sourceSec: clampedSec, needsStillImage: false)
                lock.unlock()
                if shouldStart {
                    decodeQueue.async { [weak self] in
                        self?.drainDecodeLoop()
                    }
                }
            }
            return held
        }

        // 2. Scrub / Paused Seek path: zero-copy LRU cache hit OR latest-wins zero-copy AVAssetReader decode
        lock.lock()
        let outcome = coordinator.requestScrubOrPausedFrame(
            atSourceSec: sourceSec,
            scrubbing: scrubbing,
            hostTime: t0
        )
        let loadGen = coordinator.loadGeneration
        let targetSecForStill = coordinator.targetSec
        let perf = perfTelemetry
        let hasStillWork: Bool
        if let stillBuffer = outcome.stillSourceFrame {
            pendingPausedStill = (stillBuffer, targetSecForStill, loadGen)
            hasStillWork = true
        } else {
            hasStillWork = false
        }
        lock.unlock()

        if hasStillWork {
            decodeQueue.async { [weak self] in
                self?.drainPendingPausedStill()
            }
        }

        if outcome.shouldStartWorker {
            decodeQueue.async { [weak self] in
                self?.drainDecodeLoop()
            }
        }

        if outcome.cacheHit, let frame = outcome.frame {
            let decodeMs = (CACurrentMediaTime() - t0) * 1000.0
            perf?.recordVideoDecode(
                decodeMs: decodeMs,
                cacheHit: true,
                keyframePreview: false,
                isHardware: true,
                backend: "videotoolbox"
            )
            return frame
        }

        return outcome.frame
    }

    /// Synchronous warm-decode helper used by offline benchmarks/tests to verify zero-copy
    /// VideoToolbox `CVPixelBuffer` availability.
    public func decodeSynchronouslyForBenchmark(atSourceSec sourceSec: Double, keyframeFast: Bool) -> CVPixelBuffer? {
        decodeQueue.sync {
            lock.lock()
            let req = coordinator.makeDirectDecodeRequest(
                sourceSec: sourceSec,
                needsStillImage: !keyframeFast
            )
            lock.unlock()
            return performDecode(request: req)
        }
    }

    private func drainDecodeLoop() {
        while true {
            lock.lock()
            guard let req = coordinator.popNextRequest() else {
                lock.unlock()
                return
            }
            lock.unlock()

            _ = performDecode(request: req)
        }
    }

    @discardableResult
    private func performDecode(request: ScrubFrameCoordinator<CVPixelBuffer>.DecodeRequest) -> CVPixelBuffer? {
        let t0 = CACurrentMediaTime()
        lock.lock()
        guard request.loadGeneration == coordinator.loadGeneration,
              let path = loadedPath,
              let urlAsset = asset,
              let track = videoTrack else {
            lock.unlock()
            return nil
        }
        let frameDur = coordinator.nominalFrameDurationSec
        let perf = perfTelemetry
        lock.unlock()

        let session: ZeroCopyAssetReaderSession
        if let existing = readerSession, existing.path == path {
            session = existing
        } else {
            readerSession?.cancel()
            let created = ZeroCopyAssetReaderSession(
                path: path,
                asset: urlAsset,
                track: track,
                frameDurationSec: frameDur
            )
            readerSession = created
            session = created
        }

        guard let decoded = session.decodeFrame(at: request.sourceSec) else {
            lock.lock()
            coordinator.clearSettleIfIdle(loadGeneration: request.loadGeneration)
            lock.unlock()
            return nil
        }

        let decodeMs = (CACurrentMediaTime() - t0) * 1000.0
        lock.lock()
        let commit = coordinator.commitDecodedFrame(
            decoded.buffer,
            actualSec: decoded.ptsSec,
            for: request
        )
        let targetSecForStill = coordinator.targetSec
        lock.unlock()

        if commit.shouldPublishPausedStill {
            publishPausedStill(
                from: decoded.buffer,
                targetSec: targetSecForStill,
                loadGeneration: request.loadGeneration
            )
        }

        perf?.recordVideoDecode(
            decodeMs: decodeMs,
            cacheHit: false,
            keyframePreview: false,
            isHardware: true,
            backend: "videotoolbox"
        )
        return decoded.buffer
    }

    private func drainPendingPausedStill() {
        lock.lock()
        let job = pendingPausedStill
        pendingPausedStill = nil
        lock.unlock()
        guard let job else { return }
        publishPausedStill(
            from: job.buffer,
            targetSec: job.targetSec,
            loadGeneration: job.loadGeneration
        )
    }

    /// Converts a settled paused `CVPixelBuffer` into an `NSImage` for the static SwiftUI stage.
    /// Invoked strictly off-main-thread ONLY once when paused/settled (NEVER during live playback or scrubbing).
    private func publishPausedStill(
        from pixelBuffer: CVPixelBuffer,
        targetSec: Double,
        loadGeneration loadGen: UInt64
    ) {
        lock.lock()
        let stillValid = (coordinator.loadGeneration == loadGen && !coordinator.isScrubbing)
        lock.unlock()
        guard stillValid, let cgImage = Self.makePausedCGImage(from: pixelBuffer) else { return }

        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.lock.lock()
            let accepted = !self.coordinator.isScrubbing
                && self.coordinator.markPausedStillPublished(forTargetSec: targetSec, loadGeneration: loadGen)
            self.lock.unlock()
            if accepted {
                self.previewFrameImage = NSImage(
                    cgImage: cgImage,
                    size: NSSize(width: cgImage.width, height: cgImage.height)
                )
            }
        }
    }

    private static func resolveActualSeconds(
        displayTime: CMTime,
        fallbackTime: CMTime,
        defaultSec: Double
    ) -> Double {
        if displayTime.isValid && displayTime.isNumeric {
            let s = CMTimeGetSeconds(displayTime)
            if s.isFinite && s >= 0 { return s }
        }
        if fallbackTime.isValid && fallbackTime.isNumeric {
            let s = CMTimeGetSeconds(fallbackTime)
            if s.isFinite && s >= 0 { return s }
        }
        return defaultSec
    }

    /// Builds a paused-only `CGImage` directly from a settled `kCVPixelFormatType_32BGRA` buffer.
    /// Never called on the live Metal playback or scrubbing paths.
    private static func makePausedCGImage(from pixelBuffer: CVPixelBuffer) -> CGImage? {
        guard CVPixelBufferGetPixelFormatType(pixelBuffer) == kCVPixelFormatType_32BGRA else {
            return nil
        }
        CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly)
        let width = CVPixelBufferGetWidth(pixelBuffer)
        let height = CVPixelBufferGetHeight(pixelBuffer)
        let bytesPerRow = CVPixelBufferGetBytesPerRow(pixelBuffer)
        guard width > 0, height > 0, bytesPerRow >= width * 4,
              let base = CVPixelBufferGetBaseAddress(pixelBuffer) else {
            CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly)
            return nil
        }
        let pixelData = Data(bytes: base, count: bytesPerRow * height)
        CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly)

        guard let provider = CGDataProvider(data: pixelData as CFData) else { return nil }
        let bitmapInfo = CGBitmapInfo(
            rawValue: CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.noneSkipFirst.rawValue
        )
        return CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: bytesPerRow,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: bitmapInfo,
            provider: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        )
    }
}

/// Camera background segmentation modes matching `crates/openscreen-core/src/scene.rs`.
public enum WebcamBackgroundEffectMode: UInt32, Equatable, Sendable {
    case original = 0
    case cutout = 1
    case blur = 2
    case custom = 3

    public init(modeString: String) {
        switch modeString.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "transparent", "cutout":
            self = .cutout
        case "blur":
            self = .blur
        case "custom":
            self = .custom
        default:
            self = .original
        }
    }
}

/// Parsed custom camera background spec matching `parse_background_value` in `crates/openscreen-core/src/scene.rs`.
public enum WebcamCustomBackgroundSpec: Equatable, Sendable {
    case solid(hex: String)
    case gradient(angleDeg: Double, startHex: String, endHex: String)
    case image(value: String)

    public static func parse(_ raw: String) -> WebcamCustomBackgroundSpec {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty {
            return .solid(hex: "#10b981")
        }
        if trimmed.hasPrefix("#") {
            return .solid(hex: trimmed)
        }
        if trimmed.lowercased().hasPrefix("linear-gradient("), trimmed.hasSuffix(")") {
            let startIdx = trimmed.index(trimmed.startIndex, offsetBy: "linear-gradient(".count)
            let endIdx = trimmed.index(before: trimmed.endIndex)
            let inner = String(trimmed[startIdx..<endIdx])
            let parts = inner.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            var angleDeg = 135.0
            var stops: [String] = []
            for (idx, part) in parts.enumerated() where !part.isEmpty {
                if idx == 0 && !part.hasPrefix("#") && part.lowercased().hasSuffix("deg") {
                    let numStr = String(part.dropLast(3)).trimmingCharacters(in: .whitespacesAndNewlines)
                    if let parsed = Double(numStr), parsed.isFinite {
                        angleDeg = parsed.truncatingRemainder(dividingBy: 360.0)
                        if angleDeg < 0 { angleDeg += 360.0 }
                    }
                    continue
                }
                if let token = part.split(whereSeparator: { $0.isWhitespace }).first, token.hasPrefix("#") {
                    stops.append(String(token))
                }
            }
            let first = stops.first ?? "#10b981"
            let last = stops.count >= 2 ? stops.last! : first
            return .gradient(angleDeg: angleDeg, startHex: first, endHex: last)
        }
        return .image(value: trimmed)
    }

    public var gradientDirection: SIMD2<Float> {
        switch self {
        case let .gradient(angleDeg, _, _):
            let rad = Float(angleDeg * .pi / 180.0)
            return SIMD2<Float>(sin(rad), -cos(rad))
        case .solid, .image:
            return SIMD2<Float>(0.70710677, 0.70710677)
        }
    }

    public var resolvedImagePath: String? {
        guard case let .image(value) = self else { return nil }
        let fm = FileManager.default
        if !value.hasPrefix("/wallpapers/"), fm.fileExists(atPath: value) {
            return value
        }
        if let resolved = try? OpenScreenAppServices.resolveBundledAssetPath(value),
           !resolved.isEmpty,
           fm.fileExists(atPath: resolved) {
            return resolved
        }
        let filename = URL(fileURLWithPath: value).lastPathComponent
        if !filename.isEmpty,
           let res = Bundle.main.resourceURL {
            let bundled = res.appendingPathComponent("wallpapers", isDirectory: true).appendingPathComponent(filename)
            if fm.fileExists(atPath: bundled.path) {
                return bundled.path
            }
        }
        return nil
    }
}

/// Non-blocking, latest-wins background ONNX webcam segmentation worker for macOS live preview.
/// - Zero ONNX work when camera background mode is `Original` (`None`) or ONNX is unavailable.
/// - Rate-limited to 30 Hz during playback (matching `crates/compositor/src/segmentation.rs`),
///   with immediate latest-wins coalescing while scrubbing or paused.
/// - Feeds 256x144 R8 masks to `MetalZeroCopyHostView` for live Metal playback/scrubbing AND
///   pre-masked cutout `NSImage`s for the paused SwiftUI stage.
public final class WebcamSegmentationController: ObservableObject, @unchecked Sendable {
    private struct FrameKey: Equatable {
        let path: String
        let bucket: Int
        let bufferID: ObjectIdentifier
    }

    private struct PendingJob {
        let generation: UInt64
        let key: FrameKey
        let sourceSec: Double
        let pixelBuffer: CVPixelBuffer
        let producePausedImage: Bool
        let configDir: URL?
    }

    private let lock = NSLock()
    private let workerQueue = DispatchQueue(label: "com.getopenscreen.webcam.segmentation", qos: .userInitiated)
    private let minPlaybackIntervalSec: CFTimeInterval = 1.0 / 30.0

    private var segmenter: NativeWebcamSegmenter?
    private var loadFailed: Bool = false
    private var maskScratch: [UInt8] = []
    private var workerRunning: Bool = false
    private var generation: UInt64 = 0
    private var pendingJob: PendingJob?
    private var lastSubmitHostTime: CFTimeInterval = 0
    private var lastMaskKey: FrameKey?
    private var lastMaskBytes: [UInt8] = []
    private var lastMaskSize: (width: Int, height: Int) = (0, 0)
    private var lastPausedCutoutKey: FrameKey?
    private var scrubGate = WebcamMaskScrubGate()
    private var isActive: Bool = false

    private var pausedCutoutEntry: (path: String, image: NSImage)?
    @Published public private(set) var pausedCutoutRevision: UInt64 = 0

    /// Invoked off the main thread whenever a fresh 256x144 R8 mask is produced.
    public var onMaskReady: (([UInt8], Int, Int) -> Void)?

    public init() {}

    public func pausedCutoutImage(for path: String?) -> NSImage? {
        lock.lock()
        defer { lock.unlock() }
        guard let path, let entry = pausedCutoutEntry, entry.path == path else { return nil }
        return entry.image
    }

    public func submit(
        pixelBuffer: CVPixelBuffer,
        cameraPath: String,
        sourceSec: Double,
        playing: Bool,
        producePausedImage: Bool,
        configDir: URL?
    ) {
        let bucket = Int((max(0, sourceSec) * 30.0).rounded())
        let bufferID = ObjectIdentifier(pixelBuffer)
        let bufferToken = UInt(bitPattern: bufferID)
        let key = FrameKey(path: cameraPath, bucket: bucket, bufferID: bufferID)
        let now = CACurrentMediaTime()

        lock.lock()
        if loadFailed {
            lock.unlock()
            return
        }
        isActive = true
        let hasPausedForBuffer = (lastPausedCutoutKey?.path == cameraPath && lastPausedCutoutKey?.bufferID == bufferID)
        if !scrubGate.shouldSubmit(
            path: cameraPath,
            sourceSec: sourceSec,
            bufferToken: bufferToken,
            producePausedImage: producePausedImage,
            hasPausedCutoutForToken: hasPausedForBuffer
        ) {
            lock.unlock()
            return
        }
        if lastMaskKey == key && (!producePausedImage || lastPausedCutoutKey == key) {
            lock.unlock()
            return
        }
        if playing && lastMaskKey != nil && (now - lastSubmitHostTime) < minPlaybackIntervalSec {
            lock.unlock()
            return
        }
        lastSubmitHostTime = now
        let gen = generation
        pendingJob = PendingJob(
            generation: gen,
            key: key,
            sourceSec: sourceSec,
            pixelBuffer: pixelBuffer,
            producePausedImage: producePausedImage,
            configDir: configDir
        )
        if workerRunning {
            lock.unlock()
            return
        }
        workerRunning = true
        lock.unlock()

        workerQueue.async { [weak self] in
            self?.drainQueue()
        }
    }

    public func clearIfNeeded() {
        lock.lock()
        let needsClear = isActive || pausedCutoutEntry != nil || lastMaskKey != nil || pendingJob != nil
        guard needsClear else {
            lock.unlock()
            return
        }
        isActive = false
        generation &+= 1
        pendingJob = nil
        lastMaskKey = nil
        lastPausedCutoutKey = nil
        pausedCutoutEntry = nil
        scrubGate.reset()
        lock.unlock()

        DispatchQueue.main.async { [weak self] in
            self?.pausedCutoutRevision &+= 1
        }
    }

    private func drainQueue() {
        while true {
            lock.lock()
            guard let job = pendingJob else {
                workerRunning = false
                lock.unlock()
                return
            }
            pendingJob = nil
            let currentGen = generation
            let cachedMaskHit = (lastMaskKey == job.key && !lastMaskBytes.isEmpty)
            let cachedMask = cachedMaskHit ? lastMaskBytes : []
            let cachedSize = lastMaskSize
            let maskCb = onMaskReady
            lock.unlock()

            if job.generation != currentGen {
                continue
            }

            let maskBytes: [UInt8]
            let maskW: Int
            let maskH: Int
            if cachedMaskHit {
                maskBytes = cachedMask
                maskW = cachedSize.width
                maskH = cachedSize.height
            } else {
                guard let seg = ensureSegmenter(configDir: job.configDir) else {
                    lock.lock()
                    workerRunning = false
                    pendingJob = nil
                    lock.unlock()
                    return
                }
                do {
                    try seg.segment(pixelBuffer: job.pixelBuffer, into: &maskScratch)
                    maskBytes = maskScratch
                    maskW = NativeWebcamSegmenter.maskWidth
                    maskH = NativeWebcamSegmenter.maskHeight
                } catch {
                    continue
                }

                lock.lock()
                let hasNewer = (pendingJob != nil)
                let stillCurrent = (generation == job.generation)
                    && scrubGate.shouldPublishMask(
                        path: job.key.path,
                        sourceSec: job.sourceSec,
                        hasNewerPendingJob: hasNewer
                    )
                if stillCurrent {
                    lastMaskKey = job.key
                    lastMaskBytes = maskBytes
                    lastMaskSize = (maskW, maskH)
                }
                lock.unlock()

                if !stillCurrent {
                    continue
                }
                maskCb?(maskBytes, maskW, maskH)
            }

            if job.producePausedImage,
               let cutout = Self.applyMask(
                   to: job.pixelBuffer,
                   mask: maskBytes,
                   maskWidth: maskW,
                   maskHeight: maskH
               ) {
                lock.lock()
                let stillCurrent = (generation == job.generation)
                if stillCurrent {
                    lastPausedCutoutKey = job.key
                    pausedCutoutEntry = (path: job.key.path, image: cutout)
                }
                lock.unlock()

                if stillCurrent {
                    DispatchQueue.main.async { [weak self] in
                        self?.pausedCutoutRevision &+= 1
                    }
                }
            }
        }
    }

    private func ensureSegmenter(configDir: URL?) -> NativeWebcamSegmenter? {
        if let existing = segmenter {
            return existing
        }
        let modelPath = OnnxSegmentationProbe.resolveModelPath(configDir: configDir)
        let runtimePath = OnnxSegmentationProbe.resolveRuntimeDylibPath()
        do {
            let created = try NativeWebcamSegmenter(modelPath: modelPath, runtimePath: runtimePath)
            segmenter = created
            return created
        } catch {
            lock.lock()
            loadFailed = true
            lock.unlock()
            return nil
        }
    }

    /// Creates an 8-bit grayscale `CGImage` mask (`0` = transparent background, `255` = opaque subject).
    public static func makeMaskCGImage(mask: [UInt8], width: Int, height: Int) -> CGImage? {
        guard width > 0, height > 0, mask.count >= width * height else { return nil }
        let data = Data(mask.prefix(width * height))
        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        return CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 8,
            bytesPerRow: width,
            space: CGColorSpaceCreateDeviceGray(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
            provider: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        )
    }

    /// Applies an R8 ONNX alpha mask (`0` = background, `255` = subject) to a `CGImage`,
    /// returning a transparent-background cutout `NSImage` for paused SwiftUI composition.
    public static func applyMask(
        to cgImage: CGImage,
        mask: [UInt8],
        maskWidth: Int,
        maskHeight: Int
    ) -> NSImage? {
        let width = cgImage.width
        let height = cgImage.height
        guard width > 0, height > 0,
              let maskCG = makeMaskCGImage(mask: mask, width: maskWidth, height: maskHeight) else {
            return nil
        }
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
        guard let ctx = CGContext(
            data: nil,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: width * 4,
            space: colorSpace,
            bitmapInfo: bitmapInfo
        ) else {
            return nil
        }
        let rect = CGRect(x: 0, y: 0, width: width, height: height)
        ctx.clear(rect)
        ctx.interpolationQuality = .high
        ctx.clip(to: rect, mask: maskCG)
        ctx.draw(cgImage, in: rect)
        guard let outCG = ctx.makeImage() else { return nil }
        return NSImage(cgImage: outCG, size: NSSize(width: width, height: height))
    }

    /// Applies an R8 ONNX alpha mask to a `kCVPixelFormatType_32BGRA` `CVPixelBuffer`.
    public static func applyMask(
        to pixelBuffer: CVPixelBuffer,
        mask: [UInt8],
        maskWidth: Int,
        maskHeight: Int
    ) -> NSImage? {
        guard CVPixelBufferGetPixelFormatType(pixelBuffer) == kCVPixelFormatType_32BGRA else {
            return nil
        }
        CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly)
        let width = CVPixelBufferGetWidth(pixelBuffer)
        let height = CVPixelBufferGetHeight(pixelBuffer)
        let bytesPerRow = CVPixelBufferGetBytesPerRow(pixelBuffer)
        guard width > 0, height > 0, bytesPerRow >= width * 4,
              let base = CVPixelBufferGetBaseAddress(pixelBuffer) else {
            CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly)
            return nil
        }
        let pixelData = Data(bytes: base, count: bytesPerRow * height)
        CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly)

        guard let provider = CGDataProvider(data: pixelData as CFData),
              let camCG = CGImage(
                  width: width,
                  height: height,
                  bitsPerComponent: 8,
                  bitsPerPixel: 32,
                  bytesPerRow: bytesPerRow,
                  space: CGColorSpaceCreateDeviceRGB(),
                  bitmapInfo: CGBitmapInfo(
                      rawValue: CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.noneSkipFirst.rawValue
                  ),
                  provider: provider,
                  decode: nil,
                  shouldInterpolate: true,
                  intent: .defaultIntent
              ) else {
            return nil
        }
        return applyMask(to: camCG, mask: mask, maskWidth: maskWidth, maskHeight: maskHeight)
    }
}

/// A single frame calculation for the paused image, the Metal transport and
/// hit testing. Camera coordinates are relative to the background canvas.
struct PreviewStageLayout {
    let canvas: CGSize
    let screen: CGRect
    let border: CGFloat
    let camera: CGRect
    let screenOrigin: CGPoint
    let screenVisible: Bool
    let screenCover: Bool
    let cameraVisible: Bool
    let cameraCornerRadius: CGFloat

    init(
        size: CGSize,
        composition comp: EditorCompositionSettings,
        clip: TimelinePreview.Clip? = nil,
        hasCamera: Bool? = nil
    ) {
        let ratioLower = comp.aspectRatio.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isOriginalRatio = (ratioLower == "auto" || ratioLower == "original" || ratioLower == "native")
        let videoAspect: CGFloat = {
            if isOriginalRatio {
                return max(0.2, clip?.croppedAspect ?? (16.0 / 9.0))
            }
            switch ratioLower {
            case "16:10": return 16.0 / 10.0
            case "9:16": return 9.0 / 16.0
            case "1:1": return 1.0
            case "4:3": return 4.0 / 3.0
            case "4:5": return 4.0 / 5.0
            case "3:4": return 3.0 / 4.0
            case "21:9": return 21.0 / 9.0
            default:
                let parts = ratioLower.split(separator: ":")
                if parts.count == 2, let w = Double(parts[0]), let h = Double(parts[1]), w > 0, h > 0 {
                    return CGFloat(w / h)
                }
                return 16.0 / 9.0
            }
        }()
        // Even border ratio relative to video width (at padding=45, border ≈ 0.0626 * videoW -> 683x417 around 607x342)
        let borderRatio = max(0.0, min(0.20, CGFloat(comp.padding) * 0.00139))
        let canvasAspect = (1.0 + 2.0 * borderRatio) / ((1.0 / videoAspect) + 2.0 * borderRatio)
        let availW = max(1, size.width)
        let availH = max(1, size.height)
        let canvasW = min(availW, availH * canvasAspect)
        let canvasH = canvasW / canvasAspect
        let baseVideoW = canvasW / (1.0 + 2.0 * borderRatio)
        let baseVideoH = baseVideoW / videoAspect
        let borderPx = (canvasW - baseVideoW) * 0.5
        let canvasOrigin = CGPoint(x: (availW - canvasW) * 0.5, y: (availH - canvasH) * 0.5)

        let effectiveHasCamera = hasCamera ?? true
        let effectivePreset: LayoutPresetModel = effectiveHasCamera ? comp.layoutPreset : .noWebcam

        canvas = CGSize(width: canvasW, height: canvasH)
        border = borderPx

        switch effectivePreset {
        case .cameraOnly:
            var videoW = baseVideoW
            var videoH = baseVideoH
            if let aspect = clip?.croppedAspect {
                videoW = min(videoW, videoH * aspect)
                videoH = videoW / aspect
            }
            let sOrigin = CGPoint(x: (canvasW - videoW) * 0.5, y: (canvasH - videoH) * 0.5)
            screenOrigin = sOrigin
            screen = CGRect(x: canvasOrigin.x + sOrigin.x, y: canvasOrigin.y + sOrigin.y, width: videoW, height: videoH)
            camera = CGRect(x: 0, y: 0, width: canvasW, height: canvasH)
            screenVisible = false
            screenCover = false
            cameraVisible = true
            cameraCornerRadius = 0

        case .dualFrame, .verticalStack:
            // Match `openscreen_core::scene::compute_resolved_clip_layout` block geometry.
            let isRow = (effectivePreset == .dualFrame)
            let gap: CGFloat = 0.02
            let screenAR = max(0.2, clip?.croppedAspect ?? videoAspect)
            let unitSH = 1.0 / screenAR
            let contentW = max(1, canvasW - 2.0 * borderPx)
            let contentH = max(1, canvasH - 2.0 * borderPx)
            let contentAR = contentW / contentH
            let camCross: CGFloat = isRow ? unitSH : 1.0
            let alongForFill: CGFloat = isRow
                ? (contentAR * unitSH - 1.0 - gap)
                : (1.0 / contentAR - unitSH - gap)
            let camAlong = min(max(alongForFill, camCross / 1.25), camCross * 1.25)
            let unitCW = isRow ? camAlong : camCross
            let unitCH = isRow ? camCross : camAlong
            let bw = isRow ? (1.0 + gap + camAlong) : 1.0
            let bh = isRow ? unitSH : (unitSH + gap + camAlong)
            let scale = min(contentW / bw, contentH / bh)
            let ox = (canvasW - bw * scale) * 0.5
            let oy = (canvasH - bh * scale) * 0.5
            let sw = max(1, scale)
            let sh = max(1, unitSH * scale)
            let cw = max(1, unitCW * scale)
            let ch = max(1, unitCH * scale)
            let cx = isRow ? (ox + (1.0 + gap) * scale) : ox
            let cy = isRow ? oy : (oy + (unitSH + gap) * scale)

            screenOrigin = CGPoint(x: ox, y: oy)
            screen = CGRect(x: canvasOrigin.x + ox, y: canvasOrigin.y + oy, width: sw, height: sh)
            camera = CGRect(x: cx, y: cy, width: cw, height: ch)
            screenVisible = true
            screenCover = false
            cameraVisible = true
            let minR: CGFloat = isRow ? 12 : 8
            cameraCornerRadius = min(24, max(minR, (min(cw, ch) * 0.06).rounded()))

        case .noWebcam, .pictureInPicture:
            let useCover: Bool = {
                guard comp.formatFollowCursor, !isOriginalRatio, comp.framePreset == .none,
                      let aspect = clip?.croppedAspect else { return false }
                return abs((aspect / videoAspect) - 1.0) >= 0.01
            }()
            screenCover = useCover
            var videoW = baseVideoW
            var videoH = baseVideoH
            // Fit the source or its crop inside the original slot without
            // stretching it unless Recording Fill (formatFollowCursor) fills the frame.
            if !useCover, let aspect = clip?.croppedAspect {
                videoW = min(videoW, videoH * aspect)
                videoH = videoW / aspect
            }
            let sOrigin = CGPoint(x: (canvasW - videoW) * 0.5, y: (canvasH - videoH) * 0.5)
            screenOrigin = sOrigin
            screen = CGRect(x: canvasOrigin.x + sOrigin.x, y: canvasOrigin.y + sOrigin.y, width: videoW, height: videoH)

            let pipDiam = min(min(canvasW, canvasH), max(1, min(canvasW, canvasH) * CGFloat(comp.webcamSize)))
            let margin = min(10, max(0, (min(canvasW, canvasH) - pipDiam) * 0.5))
            let pipX: CGFloat = {
                switch comp.webcamAnchor {
                case "TopLeft", "Left", "BottomLeft": return margin
                case "Top", "Bottom", "Center": return (canvasW - pipDiam) * 0.5
                default: return canvasW - pipDiam - margin
                }
            }()
            let pipY: CGFloat = {
                switch comp.webcamAnchor {
                case "TopLeft", "Top", "TopRight": return margin
                case "Left", "Right", "Center": return (canvasH - pipDiam) * 0.5
                default: return canvasH - pipDiam - margin
                }
            }()
            camera = CGRect(x: pipX, y: pipY, width: pipDiam, height: pipDiam)
            screenVisible = true
            cameraVisible = (effectivePreset == .pictureInPicture)
            cameraCornerRadius = pipDiam * (comp.webcamShape == .circle ? 0.5 : (comp.webcamShape == .rounded ? 0.32 : 0))
        }
    }

    var viewport: OsViewportRect {
        OsViewportRect(x: Float(screen.minX), y: Float(screen.minY),
                       width: Float(screen.width), height: Float(screen.height), scale: 1)
    }

    var normalizedCamera: SIMD4<Float> {
        SIMD4(Float((camera.minX - screenOrigin.x) / max(1, screen.width)),
              Float((camera.minY - screenOrigin.y) / max(1, screen.height)),
              Float(camera.width / max(1, screen.width)),
              Float(camera.height / max(1, screen.height)))
    }
}

/// The same ordered texture coordinates drive SwiftUI stills and the
/// Metal vertex shader. Negative scales reverse only the screen layer.
struct PausedScreenTransform {
    let scale: CGSize
    let offset: CGSize

    init(uv: SIMD4<Float>, size: CGSize) {
        let w = CGFloat(uv.z - uv.x)
        let h = CGFloat(uv.w - uv.y)
        scale = CGSize(width: 1 / w, height: 1 / h)
        offset = CGSize(width: size.width * CGFloat(1 - uv.x - uv.z) / (2 * w),
                        height: size.height * CGFloat(1 - uv.y - uv.w) / (2 * h))
    }
}

/// Builds GPU `MetalSceneRenderParams` from `AppDocumentController` state without CPU readback.
@MainActor
public enum MetalSceneParamsBuilder {
    static func screen(from controller: AppDocumentController) -> MetalSceneRenderParams {
        var params = MetalSceneRenderParams()
        let comp = controller.composition
        let activeZoom = controller.activeZoom(at: controller.timelineSec)
        params.zoomScale = Float(activeZoom?.effectiveScale ?? 1.0)
        params.focusCenter = SIMD2<Float>(
            Float(activeZoom?.focus.cx ?? 0.5),
            Float(activeZoom?.focus.cy ?? 0.5)
        )

        params.rotate180 = controller.previewClip?.rotation == 180
        if let crop = controller.previewClip?.cropRegion {
            params.screenCrop = SIMD4(Float(crop.x), Float(crop.y), Float(crop.width), Float(crop.height))
        }
        if !controller.isEmptyProject
            && comp.editableCursorEnabled
            && controller.hasRecordedCursor
            && (activeZoom?.hideCursor != true) {
            let hasCamera = controller.previewClip?.camera != nil
            let activeLayout = controller.activeLayoutPreset(at: controller.timelineSec)
            if !(activeLayout == .cameraOnly && hasCamera) {
                let sample = controller.cursorSample(at: controller.timelineSec)
                if sample.visible {
                    let point = SIMD2<Float>(Float(sample.x), Float(sample.y))
                    if let visible = params.screenPoint(point) {
                        params.cursorNorm = visible
                        params.cursorScale = Float(comp.cursorScale)
                        params.cursorClickPulse = comp.cursorClickBounce > 0.05 ? sample.clickPulse : 0.0
                        let resolvedState = comp.cursorAsArrow.contains(sample.cursorType) ? "arrow" : sample.cursorType
                        if let sprite = CursorAssetCatalog.shared.sprite(theme: comp.cursorTheme, state: resolvedState) {
                            params.cursorSpritePath = sprite.path
                            params.cursorHotspot = SIMD2<Float>(sprite.hotspotX, sprite.hotspotY)
                            params.cursorSpriteAspect = sprite.aspectRatio
                        }
                    }
                }
            }
        }
        return params
    }

    public static func build(
        from controller: AppDocumentController,
        stageSize: CGSize = CGSize(width: 1280, height: 720),
        onnxAvailable: Bool = false
    ) -> MetalSceneRenderParams {
        var params = screen(from: controller)
        let comp = controller.composition

        let (top, bottom) = backdropColors(comp: comp)
        params.bgColorTop = top
        params.bgColorBottom = bottom
        params.bgMotionKind = {
            switch comp.backgroundMotion {
            case .none: return 0
            case .drift: return 1
            case .aurora: return 2
            case .waves: return 3
            }
        }()
        params.cornerRadiusPx = Float(comp.cornerRadius)
        params.shadowIntensity = Float(comp.shadowIntensity)

        let hasCamera = controller.previewClip?.camera != nil
        var effectiveComp = comp
        effectiveComp.layoutPreset = controller.activeLayoutPreset(at: controller.timelineSec)
        let stageLayout = PreviewStageLayout(
            size: stageSize,
            composition: effectiveComp,
            clip: controller.previewClip,
            hasCamera: hasCamera
        )
        params.hideScreenLayer = !stageLayout.screenVisible || controller.isEmptyProject

        if stageLayout.cameraVisible {
            params.webcamRectNorm = stageLayout.normalizedCamera
        } else {
            params.webcamRectNorm = .zero
        }
        params.webcamShape = {
            if hasCamera {
                switch effectiveComp.layoutPreset {
                case .cameraOnly: return 4
                case .dualFrame, .verticalStack: return 3
                case .pictureInPicture, .noWebcam: break
                }
            }
            switch effectiveComp.webcamShape {
            case .circle: return 0
            case .rounded: return 1
            case .square: return 2
            }
        }()
        params.webcamMirror = comp.webcamMirror
        let camBgMode = onnxAvailable ? WebcamBackgroundEffectMode(modeString: comp.webcamBackgroundMode) : .original
        params.webcamBgMode = camBgMode.rawValue
        params.webcamBlurIntensity = Float(max(0.0, min(1.0, comp.webcamBlurIntensity)))
        if camBgMode == .custom {
            let spec = WebcamCustomBackgroundSpec.parse(comp.webcamWallpaper)
            switch spec {
            case let .solid(hex):
                let c = rgbaFloat(hex: hex)
                params.webcamBgColorTop = c
                params.webcamBgColorBottom = c
                params.webcamBgImagePath = nil
            case let .gradient(_, startHex, endHex):
                params.webcamBgColorTop = rgbaFloat(hex: startHex)
                params.webcamBgColorBottom = rgbaFloat(hex: endHex)
                params.webcamBgGradientDir = spec.gradientDirection
                params.webcamBgImagePath = nil
            case .image:
                params.webcamBgColorTop = SIMD4<Float>(0.06, 0.09, 0.16, 1.0)
                params.webcamBgColorBottom = SIMD4<Float>(0.06, 0.09, 0.16, 1.0)
                params.webcamBgImagePath = spec.resolvedImagePath
            }
        } else {
            params.webcamBgImagePath = nil
        }

        params.annotations = controller.activeAnnotations(at: controller.timelineSec).map { ann in
            let kind: UInt32
            let fill: SIMD4<Float>
            let stroke: SIMD4<Float>
            switch ann.type {
            case .text:
                kind = 0
                fill = SIMD4<Float>(0.06, 0.08, 0.12, 0.72)
                stroke = SIMD4<Float>(0.06, 0.72, 0.51, 0.85)
            case .figure:
                kind = 1
                fill = SIMD4<Float>(0.06, 0.72, 0.51, 0.20)
                stroke = SIMD4<Float>(0.06, 0.72, 0.51, 0.95)
            case .blur:
                kind = 2
                fill = SIMD4<Float>(0.12, 0.14, 0.18, 0.85)
                stroke = SIMD4<Float>(0.9, 0.9, 0.95, 0.25)
            case .image:
                kind = 3
                fill = SIMD4<Float>(0.10, 0.12, 0.16, 0.55)
                stroke = SIMD4<Float>(0.9, 0.9, 0.95, 0.45)
            }
            return MetalAnnotationVector(
                xNorm: Float(ann.position.x / 100.0),
                yNorm: Float(ann.position.y / 100.0),
                wNorm: Float(ann.size.width / 100.0),
                hNorm: Float(ann.size.height / 100.0),
                kind: kind,
                fillColor: fill,
                strokeColor: stroke,
                cornerPx: 8
            )
        }

        return params
    }

    private static func backdropColors(comp: EditorCompositionSettings) -> (SIMD4<Float>, SIMD4<Float>) {
        if comp.backgroundKind == .solid {
            let c = rgbaFloat(hex: comp.backgroundColorHex)
            return (c, c)
        }
        switch comp.backgroundGradientIndex % 4 {
        case 1:
            return (SIMD4<Float>(0.06, 0.09, 0.16, 1), SIMD4<Float>(0.12, 0.23, 0.54, 1))
        case 2:
            return (SIMD4<Float>(0.02, 0.31, 0.23, 1), SIMD4<Float>(0.06, 0.09, 0.16, 1))
        case 3:
            return (SIMD4<Float>(0.23, 0.03, 0.39, 1), SIMD4<Float>(0.04, 0.05, 0.09, 1))
        default:
            return (SIMD4<Float>(0.04, 0.05, 0.07, 1), SIMD4<Float>(0.07, 0.09, 0.15, 1))
        }
    }

    private static func rgbaFloat(hex: String) -> SIMD4<Float> {
        let cleaned = hex.trimmingCharacters(in: CharacterSet.alphanumerics.inverted)
        var int: UInt64 = 0
        Scanner(string: cleaned).scanHexInt64(&int)
        guard cleaned.count == 6 else { return SIMD4<Float>(0.06, 0.09, 0.16, 1) }
        return SIMD4<Float>(
            Float((int >> 16) & 0xff) / 255.0,
            Float((int >> 8) & 0xff) / 255.0,
            Float(int & 0xff) / 255.0,
            1.0
        )
    }
}

/// NSViewRepresentable hosting `MetalZeroCopyHostView` (`CAMetalLayer`, single `MTLDevice`),
/// strictly driven by `LiveAudioEngine`'s `os_clock_*` 1.00x single master clock and instrumented
/// with `os_perf_*` (`OPENSCREEN_PERF_LOG`).
public struct MetalZeroCopyCanvasRepresentable: NSViewRepresentable {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var previewPlayer: ZeroCopyPreviewPlayer
    @ObservedObject var cameraPlayer: ZeroCopyPreviewPlayer
    @ObservedObject var webcam: WebcamCaptureManager
    @ObservedObject var webcamSegmenter: WebcamSegmentationController
    @ObservedObject var services: AppServicesStore
    @Binding var viewportRect: OsViewportRect

    public final class Coordinator {
        struct LayoutSignature: Equatable {
            let boundsWidth: Int
            let boundsHeight: Int
            let aspectRatio: String
            let padding: Double
            let layoutPreset: LayoutPresetModel
            let framePreset: FramePreset
            let formatFollowCursor: Bool
            let webcamSize: Double
            let webcamAnchor: String
            let webcamShape: WebcamShape
            let hasCamera: Bool
            let cropRegion: AxcutClipCropRegionModel?
            let sourceWidth: UInt32?
            let sourceHeight: UInt32?
        }

        var lastLayoutSignature: LayoutSignature?

        public init() {}
    }

    public func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    @MainActor
    public init(
        controller: AppDocumentController,
        previewPlayer: ZeroCopyPreviewPlayer,
        cameraPlayer: ZeroCopyPreviewPlayer,
        webcam: WebcamCaptureManager,
        webcamSegmenter: WebcamSegmentationController = WebcamSegmentationController(),
        services: AppServicesStore = .shared,
        viewportRect: Binding<OsViewportRect>
    ) {
        self.controller = controller
        self.previewPlayer = previewPlayer
        self.cameraPlayer = cameraPlayer
        self.webcam = webcam
        self.webcamSegmenter = webcamSegmenter
        self.services = services
        self._viewportRect = viewportRect
    }

    public func makeNSView(context: Context) -> MetalZeroCopyHostView {
        let host = MetalZeroCopyHostView(frame: .zero)
        previewPlayer.perfTelemetry = controller.perfTelemetry
        webcamSegmenter.onMaskReady = { [weak host] mask, width, height in
            guard let host else { return }
            host.updateWebcamMask(mask, width: width, height: height)
            DispatchQueue.main.async { [weak host] in
                host?.renderCurrentFrame()
            }
        }
        host.stageViewport = { size in
            var effectiveComp = controller.composition
            effectiveComp.layoutPreset = controller.activeLayoutPreset(at: controller.timelineSec)
            return PreviewStageLayout(
                size: size,
                composition: effectiveComp,
                clip: controller.previewClip,
                hasCamera: controller.previewClip?.camera != nil
            ).viewport
        }
        host.onViewportChanged = { rect in
            DispatchQueue.main.async {
                let current = self.viewportRect
                if current.x != rect.x || current.y != rect.y || current.width != rect.width || current.height != rect.height {
                    self.viewportRect = rect
                }
            }
        }
        let presentFrame: () -> Void = { [weak host] in
            guard let host else { return }
            let tickStart = CACurrentMediaTime()
            MainActor.assumeIsolated {
                // 1. Read strictly 1.00x time from `os_clock_*` (NEVER double-advance here!)
                if controller.playing && !controller.isScrubbing {
                    controller.syncFromMasterClock()
                }
                if !controller.isScrubbing, let plan = controller.latestAudioPlan {
                    LiveAudioEngine.shared.applyMixerPlan(
                        plan,
                        masterGain: controller.outputGain,
                        playing: controller.playing
                    )
                }

                // 2. Non-blocking VideoToolbox zero-copy frame acquisition
                guard let clip = controller.previewClip else {
                    previewPlayer.loadIfNeeded(path: nil)
                    cameraPlayer.loadIfNeeded(path: nil)
                    webcamSegmenter.clearIfNeeded()
                    host.clearSceneBuffers()
                    return
                }
                previewPlayer.loadIfNeeded(path: clip.path)
                cameraPlayer.loadIfNeeded(path: clip.camera)
                let source = clip.sourceTime(controller.timelineSec)
                let srcSec = clip.heldFrame ?? source
                let effectiveRate = (controller.latestAudioPlan?.playbackRate ?? 1.0) * controller.playbackRate
                let playing = controller.playing && !controller.isScrubbing
                let moving = playing && clip.heldFrame == nil
                previewPlayer.syncPlaybackTransport(playing: moving, sourceSec: srcSec, rate: effectiveRate)
                let screenBuffer = previewPlayer.copyPixelBuffer(
                    atSourceSec: srcSec,
                    playing: moving,
                    scrubbing: controller.isScrubbing
                )
                let camSec = max(0, source - clip.offset)
                cameraPlayer.syncPlaybackTransport(playing: playing, sourceSec: camSec, rate: effectiveRate)
                let webcamBuffer = clip.camera == nil ? nil : cameraPlayer.copyPixelBuffer(
                    atSourceSec: camSec, playing: playing, scrubbing: controller.isScrubbing)
                let onnxAvailable = services.onnxSegmentationAvailable
                let params = MetalSceneParamsBuilder.build(
                    from: controller,
                    stageSize: host.bounds.size,
                    onnxAvailable: onnxAvailable
                )
                if params.webcamBgMode != 0,
                   params.webcamRectNorm.z > 0.001,
                   let camPath = clip.camera,
                   let webcamBuffer {
                    let actualCamSec = cameraPlayer.lastDisplayedSourceSec >= 0
                        ? cameraPlayer.lastDisplayedSourceSec
                        : camSec
                    webcamSegmenter.submit(
                        pixelBuffer: webcamBuffer,
                        cameraPath: camPath,
                        sourceSec: actualCamSec,
                        playing: playing,
                        producePausedImage: !playing && !controller.isScrubbing,
                        configDir: services.configDir
                    )
                } else {
                    webcamSegmenter.clearIfNeeded()
                    host.clearWebcamMask()
                }
                host.submitZeroCopyScene(screenBuffer: screenBuffer, webcamBuffer: webcamBuffer, params: params)

                // 3. Record frame timing into `OPENSCREEN_PERF_LOG` (`os_perf_record_ui_frame`)
                let frameMs = (CACurrentMediaTime() - tickStart) * 1000.0
                let mouseToPresentMs: Double
                if controller.isScrubbing, let scrubStart = controller.lastScrubInputHostTime {
                    mouseToPresentMs = max(0, (CACurrentMediaTime() - scrubStart) * 1000.0)
                    controller.lastScrubInputHostTime = nil
                } else {
                    mouseToPresentMs = -1.0
                }
                controller.perfTelemetry.recordUIFrame(
                    frameMs: frameMs,
                    playing: controller.playing,
                    scrubbing: controller.isScrubbing,
                    timelineSec: controller.timelineSec,
                    mouseToPresentMs: mouseToPresentMs
                )
            }
        }
        host.onFrameTick = { _ in
            presentFrame()
        }
        controller.onScrubFrameRequested = { [weak host] in
            presentFrame()
            // When attached to a window, CADisplayLink presents cleanly at display vsync;
            // avoid off-vsync nextDrawable() bursts from 120-1000 Hz mouse events that can
            // starve CAMetalLayer's drawable pool and trip backpressure stalls.
            if host?.window == nil {
                host?.renderCurrentFrame()
            }
        }
        return host
    }

    public func updateNSView(_ nsView: MetalZeroCopyHostView, context: Context) {
        previewPlayer.perfTelemetry = controller.perfTelemetry
        let comp = controller.composition
        let clip = controller.previewClip
        let signature = Coordinator.LayoutSignature(
            boundsWidth: Int(nsView.bounds.width.rounded()),
            boundsHeight: Int(nsView.bounds.height.rounded()),
            aspectRatio: comp.aspectRatio,
            padding: comp.padding,
            layoutPreset: controller.activeLayoutPreset(at: controller.timelineSec),
            framePreset: comp.framePreset,
            formatFollowCursor: comp.formatFollowCursor,
            webcamSize: comp.webcamSize,
            webcamAnchor: comp.webcamAnchor,
            webcamShape: comp.webcamShape,
            hasCamera: clip?.camera != nil,
            cropRegion: clip?.cropRegion,
            sourceWidth: clip?.sourceVideo?.width,
            sourceHeight: clip?.sourceVideo?.height
        )
        if context.coordinator.lastLayoutSignature != signature {
            context.coordinator.lastLayoutSignature = signature
            nsView.needsLayout = true
        }
    }
}

/// Complete Zero-Copy Preview Stage with interactive zoom reticle, annotations, device frames, and webcam layouts.
public struct MetalPreviewContainerView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var webcam: WebcamCaptureManager
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var onRecordScreen: () -> Void
    public var onImportVideo: () -> Void
    public var onOpenProject: () -> Void

    @StateObject private var previewPlayer = ZeroCopyPreviewPlayer()
    @StateObject private var cameraPlayer = ZeroCopyPreviewPlayer()
    @StateObject private var webcamSegmenter = WebcamSegmentationController()
    @State private var viewportRect = OsViewportRect(x: 0, y: 0, width: 640, height: 360, scale: 1)
    @State private var reticleDragStart: (id: String, cx: Double, cy: Double)?
    @State private var annotationDragStart: (id: String, x: Double, y: Double, w: Double, h: Double)?
    @State private var annotationResizeStart: (id: String, x: Double, y: Double, w: Double, h: Double)?

    @MainActor
    public init(
        controller: AppDocumentController,
        webcam: WebcamCaptureManager = .shared,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        onRecordScreen: @escaping () -> Void = {},
        onImportVideo: @escaping () -> Void = {},
        onOpenProject: @escaping () -> Void = {}
    ) {
        self.controller = controller
        self.webcam = webcam
        self.i18n = i18n
        self.services = services
        self.onRecordScreen = onRecordScreen
        self.onImportVideo = onImportVideo
        self.onOpenProject = onOpenProject
    }

    public var body: some View {
        GeometryReader { geo in
            let hasCamera = controller.previewClip?.camera != nil
            let effectiveComp: EditorCompositionSettings = {
                var c = controller.composition
                c.layoutPreset = controller.activeLayoutPreset(at: controller.timelineSec)
                return c
            }()
            let layout = PreviewStageLayout(
                size: geo.size,
                composition: effectiveComp,
                clip: controller.previewClip,
                hasCamera: hasCamera
            )
            let clip = controller.previewClip
            let sourceSec = clip?.sourceTime(controller.timelineSec) ?? controller.timelineSec
            let screenSec = clip?.heldFrame ?? sourceSec
            let camSec = max(0, sourceSec - (clip?.offset ?? 0))
            let screenSettling = previewPlayer.isSettlingPausedImage(path: clip?.path, targetSec: screenSec)
            let cameraSettling = hasCamera && cameraPlayer.isSettlingPausedImage(path: clip?.camera, targetSec: camSec)
            let showLiveMetal = controller.playing || controller.isScrubbing || screenSettling || cameraSettling
            let hideStaticCamera = showLiveMetal && cameraPlayer.hasHeldFrame
            ZStack(alignment: .topLeading) {
                if controller.isEmptyProject {
                    emptyStageCTAView
                        .frame(width: geo.size.width, height: geo.size.height)
                } else {
                    composedStaticStageView(
                        in: geo.size,
                        layout: layout,
                        hasCamera: hasCamera,
                        hideStaticCamera: hideStaticCamera
                    )

                    MetalZeroCopyCanvasRepresentable(
                        controller: controller,
                        previewPlayer: previewPlayer,
                        cameraPlayer: cameraPlayer,
                        webcam: webcam,
                        webcamSegmenter: webcamSegmenter,
                        services: services,
                        viewportRect: $viewportRect
                    )
                    .frame(width: geo.size.width, height: geo.size.height)
                    .opacity(showLiveMetal ? 1.0 : 0.001)

                    // Device frame chrome layered cleanly around screen rect in BOTH paused & live Metal playback
                    if controller.composition.framePreset != .none && layout.screenVisible {
                        DeviceFrameChromeOverlay(
                            preset: controller.composition.framePreset,
                            theme: controller.composition.frameTheme,
                            cornerRadius: CGFloat(max(0, min(28, controller.composition.cornerRadius))),
                            screenRect: layout.screen
                        )
                        .allowsHitTesting(false)
                    }

                    if let plan = controller.previewPlan, let words = plan.caption(at: controller.timelineSec) {
                        let style = plan.style
                        let isTop = style.anchorV.lowercased() == "top"
                        let hAlign: HorizontalAlignment = {
                            switch style.anchorH.lowercased() {
                            case "left": return .leading
                            case "right": return .trailing
                            default: return .center
                            }
                        }()
                        let textAlign: TextAlignment = {
                            switch style.anchorH.lowercased() {
                            case "left": return .leading
                            case "right": return .trailing
                            default: return .center
                            }
                        }()
                        let boxAlignment = Alignment(
                            horizontal: hAlign,
                            vertical: isTop ? .top : .bottom
                        )
                        let fontSizePx = max(11, geo.size.height * style.fontSize / 1080.0)
                        let captionFont: Font = {
                            let weight: Font.Weight = style.fontWeight.lowercased() == "bold" ? .bold : .regular
                            if style.fontFamily.isEmpty || style.fontFamily.caseInsensitiveCompare("Inter") == .orderedSame || style.fontFamily.caseInsensitiveCompare("SF Pro") == .orderedSame {
                                return .system(size: fontSizePx, weight: weight)
                            }
                            return .custom(style.fontFamily, size: fontSizePx).weight(weight)
                        }()
                        let hInsetPx = max(12, geo.size.width * CGFloat(max(0, min(25, style.insetX)) / 100.0))
                        let vInsetPx = max(12, geo.size.height * CGFloat(max(0, min(50, style.insetY)) / 100.0))
                        Text(words)
                            .font(captionFont)
                            .multilineTextAlignment(textAlign)
                            .foregroundStyle(Color(hex: style.color))
                            .padding(.horizontal, 12).padding(.vertical, 5)
                            .background(
                                Color(hex: style.backgroundColor).opacity(style.backgroundEnabled ? style.backgroundOpacity : 0),
                                in: RoundedRectangle(cornerRadius: 6)
                            )
                            .padding(.horizontal, hInsetPx)
                            .padding(isTop ? .top : .bottom, vInsetPx)
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: boxAlignment)
                            .allowsHitTesting(false)
                    }

                    // Interactive Overlay Handles aligned to screen rect (ALWAYS above live Metal canvas!)
                    ZStack(alignment: .topLeading) {
                        if case .zoom = controller.selection, let zoom = selectedOrActiveZoom, layout.screenVisible {
                            zoomFocusFramingOverlay(zoom, screenSize: layout.screen.size)
                        }
                        ForEach(controller.activeAnnotations(at: controller.timelineSec)) { ann in
                            annotationOverlayView(ann, screenSize: layout.screen.size)
                        }
                    }
                    .frame(width: max(1, layout.screen.width), height: max(1, layout.screen.height))
                    .coordinateSpace(name: "previewAnnotationsStage")
                    .offset(x: layout.screen.minX, y: layout.screen.minY)
                }
            }
            .contentShape(Rectangle())
            .onTapGesture {
                NSApp.keyWindow?.makeFirstResponder(nil)
            }
            .onChange(of: controller.document.project.id) { _ in
                if controller.isEmptyProject {
                    previewPlayer.loadIfNeeded(path: nil)
                    cameraPlayer.loadIfNeeded(path: nil)
                    webcamSegmenter.clearIfNeeded()
                }
            }
            .onChange(of: controller.composition.webcamBackgroundMode) { newMode in
                if WebcamBackgroundEffectMode(modeString: newMode) == .original {
                    webcamSegmenter.clearIfNeeded()
                }
            }
        }
    }

    /// Exact Legacy v2.5.0 even-border composition framing + all 5 Camera Layout presets:
    /// Picture-in-Picture, Dual Frame, Vertical Stack, Camera Only, and No Webcam.
    private func composedStaticStageView(
        in size: CGSize,
        layout: PreviewStageLayout,
        hasCamera: Bool,
        hideStaticCamera: Bool = false
    ) -> some View {
        let comp = controller.composition
        let canvasW = layout.canvas.width
        let canvasH = layout.canvas.height
        let videoW = layout.screen.width
        let videoH = layout.screen.height
        let screen = MetalSceneParamsBuilder.screen(from: controller)
        let transform = PausedScreenTransform(uv: screen.screenUV, size: layout.screen.size)
        let radius = CGFloat(max(0, min(28, comp.cornerRadius)))

        return ZStack {
            Color.clear
            ZStack(alignment: .topLeading) {
                // 1. Wallpaper / Gradient / Solid backdrop filling `PreviewFrame` (`r=16`)
                Group {
                    if comp.backgroundKind == .image,
                       let wpImg = WallpaperAssetLoader.shared.image(for: comp.wallpaperValue, thumbnail: false) {
                        Image(nsImage: wpImg)
                            .resizable()
                            .scaledToFill()
                    } else if comp.backgroundKind == .solid {
                        Color(hex: comp.backgroundColorHex)
                    } else {
                        let (c1, c2): (Color, Color) = {
                            switch comp.backgroundGradientIndex % 4 {
                            case 1: return (Color(hex: "#0f172a"), Color(hex: "#1e3a8a"))
                            case 2: return (Color(hex: "#064e3b"), Color(hex: "#0f172a"))
                            case 3: return (Color(hex: "#3b0764"), Color(hex: "#0a0d12"))
                            default: return (Color(hex: "#0a0d12"), Color(hex: "#192030"))
                            }
                        }()
                        LinearGradient(colors: [c1, c2], startPoint: .topLeading, endPoint: .bottomTrailing)
                    }
                }
                .frame(width: canvasW, height: canvasH)
                .clipped()
                .blur(radius: comp.backgroundKind == .solid ? 0 : CGFloat(comp.backgroundBlur) * 16.0)

                // 2. Screen recording frame (hidden when Camera Only has an active camera)
                if layout.screenVisible {
                    let activeZoomTilt = controller.activeZoom(at: controller.timelineSec)?.rotationPreset?.lowercased()
                    let tiltAngleDeg: Double = {
                        switch activeZoomTilt {
                        case "left": return -10.0
                        case "right": return 10.0
                        case "orbit": return 8.0
                        default: return 0.0
                        }
                    }()
                    let tiltAxis: (x: CGFloat, y: CGFloat, z: CGFloat) = activeZoomTilt == "orbit"
                        ? (x: 0.35, y: 1.0, z: 0.0)
                        : (x: 0.0, y: 1.0, z: 0.0)
                    ZStack(alignment: .topLeading) {
                        if let frameImg = previewPlayer.pausedImage(path: controller.previewClip?.path) {
                            Image(nsImage: frameImg)
                                .resizable()
                                .aspectRatio(
                                    (layout.screenCover || controller.previewClip?.cropRegion == nil) ? nil : videoW / videoH,
                                    contentMode: .fill
                                )
                                .frame(width: videoW, height: videoH)
                                .scaleEffect(transform.scale)
                                .offset(transform.offset)
                                .clipped()
                                .clipShape(RoundedRectangle(cornerRadius: radius))
                                .shadow(
                                    color: Color.black.opacity(min(0.65, max(0.0, comp.shadowIntensity * 0.85))),
                                    radius: 18 * CGFloat(max(0.0, comp.shadowIntensity)),
                                    y: 8 * CGFloat(max(0.0, comp.shadowIntensity))
                                )
                        } else if !controller.document.assets.isEmpty {
                            RoundedRectangle(cornerRadius: radius)
                                .fill(Color(hex: "#11141c"))
                                .frame(width: videoW, height: videoH)
                        }

                        // 3. Editable themed cursor sprite at current cursor sample (matching compositor sizing & hotspot)
                        if screen.cursorNorm.x >= 0 {
                            let sample = screen.cursorNorm
                            let anchorX = CGFloat(sample.x) * videoW
                            let anchorY = CGFloat(sample.y) * videoH
                            let baseUnit = min(videoW, videoH)
                            let spriteH = max(10, (34.0 / 1080.0) * baseUnit * CGFloat(comp.cursorScale))
                            let curSample = controller.cursorSample(at: controller.timelineSec)
                            let resolvedState = comp.cursorAsArrow.contains(curSample.cursorType) ? "arrow" : curSample.cursorType
                            if let sprite = CursorAssetCatalog.shared.sprite(theme: comp.cursorTheme, state: resolvedState) {
                                let spriteW = spriteH * CGFloat(sprite.aspectRatio)
                                Image(nsImage: sprite.image)
                                    .resizable()
                                    .interpolation(.high)
                                    .antialiased(true)
                                    .frame(width: spriteW, height: spriteH)
                                    .offset(
                                        x: anchorX - CGFloat(sprite.hotspotX) * spriteW,
                                        y: anchorY - CGFloat(sprite.hotspotY) * spriteH
                                    )
                            } else {
                                StageCursorArrowShape()
                                    .fill(Color.black)
                                    .overlay(StageCursorArrowShape().stroke(Color.white, lineWidth: 1.25))
                                    .frame(width: spriteH * 0.65, height: spriteH)
                                    .offset(x: anchorX, y: anchorY)
                            }
                        }
                    }
                    .coordinateSpace(name: "previewScreenStage")
                    .rotation3DEffect(.degrees(tiltAngleDeg), axis: tiltAxis, perspective: 0.55)
                    .offset(x: layout.screenOrigin.x, y: layout.screenOrigin.y)
                }

                // 5. Webcam layer supporting PiP, Dual Frame, Vertical Stack, Fullscreen Camera Only,
                //    and live ONNX background segmentation (Cutout / Blur / Custom) matching Rust export.
                //    Hidden while live Metal renders a held webcam CVPixelBuffer so stale paused pixels
                //    never ghost behind Cutout transparency or rounded borders during scrubbing.
                if layout.cameraVisible, hasCamera, !hideStaticCamera,
                   let camImg = cameraPlayer.pausedImage(path: controller.previewClip?.camera) {
                    let camBgMode = services.onnxSegmentationAvailable
                        ? WebcamBackgroundEffectMode(modeString: comp.webcamBackgroundMode)
                        : .original
                    let cutoutImg = (camBgMode != .original)
                        ? webcamSegmenter.pausedCutoutImage(for: controller.previewClip?.camera)
                        : nil
                    let isCutoutActive = (camBgMode == .cutout && cutoutImg != nil)
                    let camShadow: Double = {
                        if comp.layoutPreset == .cameraOnly || isCutoutActive { return 0 }
                        switch comp.webcamShadow {
                        case "None": return 0
                        case "Light": return 0.25
                        case "Strong": return 0.65
                        default: return 0.45
                        }
                    }()
                    let camW = layout.camera.width
                    let camH = layout.camera.height
                    let cropZ = CGFloat(min(3.0, max(1.0, comp.webcamCropZoom)))
                    let cropPanX = CGFloat(min(1.0, max(-1.0, comp.webcamCropX))) * camW * (cropZ - 1.0) * 0.5 * (comp.webcamMirror ? 1.0 : -1.0)
                    let cropPanY = CGFloat(min(1.0, max(-1.0, comp.webcamCropY))) * camH * (cropZ - 1.0) * -0.5
                    Group {
                        if let cutoutImg, camBgMode == .cutout {
                            Image(nsImage: cutoutImg)
                                .resizable()
                                .scaledToFill()
                                .scaleEffect(x: (comp.webcamMirror ? -1 : 1) * cropZ, y: cropZ)
                                .offset(x: cropPanX, y: cropPanY)
                                .frame(width: camW, height: camH)
                                .clipped()
                        } else if let cutoutImg, camBgMode == .blur {
                            ZStack {
                                Image(nsImage: camImg)
                                    .resizable()
                                    .scaledToFill()
                                    .scaleEffect(x: (comp.webcamMirror ? -1 : 1) * cropZ, y: cropZ)
                                    .offset(x: cropPanX, y: cropPanY)
                                    .frame(width: camW, height: camH)
                                    .clipped()
                                    .blur(
                                        radius: CGFloat(max(0.0, min(1.0, comp.webcamBlurIntensity)) * 18.0 + 2.0),
                                        opaque: true
                                    )
                                Image(nsImage: cutoutImg)
                                    .resizable()
                                    .scaledToFill()
                                    .scaleEffect(x: (comp.webcamMirror ? -1 : 1) * cropZ, y: cropZ)
                                    .offset(x: cropPanX, y: cropPanY)
                                    .frame(width: camW, height: camH)
                                    .clipped()
                            }
                        } else if let cutoutImg, camBgMode == .custom {
                            ZStack {
                                webcamCustomBackgroundView(
                                    spec: WebcamCustomBackgroundSpec.parse(comp.webcamWallpaper)
                                )
                                .frame(width: camW, height: camH)
                                .clipped()
                                Image(nsImage: cutoutImg)
                                    .resizable()
                                    .scaledToFill()
                                    .scaleEffect(x: (comp.webcamMirror ? -1 : 1) * cropZ, y: cropZ)
                                    .offset(x: cropPanX, y: cropPanY)
                                    .frame(width: camW, height: camH)
                                    .clipped()
                            }
                        } else {
                            Image(nsImage: camImg)
                                .resizable()
                                .scaledToFill()
                                .scaleEffect(x: (comp.webcamMirror ? -1 : 1) * cropZ, y: cropZ)
                                .offset(x: cropPanX, y: cropPanY)
                                .frame(width: camW, height: camH)
                                .clipped()
                        }
                    }
                    .frame(width: camW, height: camH)
                    .clipped()
                    .clipShape(RoundedRectangle(cornerRadius: layout.cameraCornerRadius))
                    .shadow(color: .black.opacity(camShadow), radius: camShadow > 0 ? 8 : 0, y: camShadow > 0 ? 4 : 0)
                    .offset(x: layout.camera.minX, y: layout.camera.minY)
                }
            }
            .frame(width: canvasW, height: canvasH)
            .clipShape(RoundedRectangle(cornerRadius: 16))
            .shadow(color: Color.black.opacity(0.42), radius: 22, y: 10)
        }
        .frame(width: size.width, height: size.height)
    }

    @ViewBuilder
    private func webcamCustomBackgroundView(spec: WebcamCustomBackgroundSpec) -> some View {
        switch spec {
        case let .solid(hex):
            Color(hex: hex)
        case let .gradient(angleDeg, startHex, endHex):
            let rad = angleDeg * .pi / 180.0
            let dx = sin(rad) * 0.5
            let dy = -cos(rad) * 0.5
            LinearGradient(
                colors: [Color(hex: startHex), Color(hex: endHex)],
                startPoint: UnitPoint(x: 0.5 - dx, y: 0.5 - dy),
                endPoint: UnitPoint(x: 0.5 + dx, y: 0.5 + dy)
            )
        case let .image(value):
            if let img = WallpaperAssetLoader.shared.image(for: value, thumbnail: false) {
                Image(nsImage: img)
                    .resizable()
                    .scaledToFill()
            } else {
                Color(hex: "#0f172a")
            }
        }
    }

    private var emptyStageCTAView: some View {
        let p = services.palette
        return VStack(spacing: 18) {
            OpenScreenBrandMark(size: 48)

            VStack(spacing: 6) {
                Text(i18n.string("empty.title"))
                    .font(.system(size: 20, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Text(i18n.string("empty.subtitle"))
                    .font(.system(size: 13))
                    .foregroundStyle(p.muted)
                    .multilineTextAlignment(.center)
            }

            HStack(spacing: 10) {
                Button(action: onRecordScreen) {
                    HStack(spacing: 7) {
                        Circle()
                            .fill(Color(hex: "#f87171"))
                            .frame(width: 8, height: 8)
                        Text(i18n.string("empty.recordScreen"))
                            .font(.system(size: 13, weight: .semibold))
                    }
                    .foregroundStyle(p.accentOn)
                    .padding(.horizontal, 16)
                    .frame(height: 38)
                    .background(p.brand, in: RoundedRectangle(cornerRadius: 10))
                }
                .buttonStyle(.osPlain)

                Button(action: onImportVideo) {
                    HStack(spacing: 7) {
                        LucideIconView("film", size: 14, strokeWidth: 2.0, fallback: "film")
                        Text(i18n.string("empty.importVideo"))
                            .font(.system(size: 13, weight: .medium))
                    }
                    .foregroundStyle(p.fg)
                    .padding(.horizontal, 14)
                    .frame(height: 38)
                    .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)

                Button(action: onOpenProject) {
                    HStack(spacing: 7) {
                        LucideIconView("folder-open", size: 14, strokeWidth: 2.0, fallback: "folder")
                        Text(i18n.string("empty.openProject"))
                            .font(.system(size: 13, weight: .medium))
                    }
                    .foregroundStyle(p.fg)
                    .padding(.horizontal, 14)
                    .frame(height: 38)
                    .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
            }

            Text(i18n.string("empty.formats"))
                .font(.system(size: 11.5))
                .foregroundStyle(p.muted.opacity(0.85))
        }
        .padding(32)
        .background(p.surface.opacity(0.85), in: RoundedRectangle(cornerRadius: 18))
        .overlay(RoundedRectangle(cornerRadius: 18).stroke(p.border, lineWidth: 1))
    }

    private var selectedOrActiveZoom: AxcutZoomRegionModel? {
        if case let .zoom(id) = controller.selection {
            return controller.document.zoomRanges.first(where: { $0.id == id })
        }
        return controller.activeZoom(at: controller.timelineSec)
    }

    /// Interactive Zoom Focus Framing Box + Reticle rendered ABOVE the live Metal layer so it is
    /// never occluded during playback/scrubbing, drags smoothly by delta without jumping, and
    /// records a single clean undo checkpoint per drag.
    private func zoomFocusFramingOverlay(_ zoom: AxcutZoomRegionModel, screenSize: CGSize) -> some View {
        let videoW = max(1, screenSize.width)
        let videoH = max(1, screenSize.height)
        let scale = max(1.05, CGFloat(zoom.effectiveScale))
        let boxW = max(44, videoW / scale)
        let boxH = max(32, videoH / scale)
        let cx = CGFloat(zoom.focus.cx) * videoW
        let cy = CGFloat(zoom.focus.cy) * videoH
        let isDragging = reticleDragStart?.id == zoom.id

        return ZStack {
            RoundedRectangle(cornerRadius: 6)
                .fill(Color(hex: "#34B27B").opacity(0.20))
                .overlay(
                    RoundedRectangle(cornerRadius: 6)
                        .stroke(Color(hex: "#34B27B").opacity(0.90), lineWidth: 1.75)
                )
            Circle()
                .stroke(Color(hex: "#34B27B"), lineWidth: 1.5)
                .background(Circle().fill(Color(hex: "#34B27B").opacity(0.22)))
                .frame(width: 24, height: 24)
            Image(systemName: "plus")
                .font(.system(size: 10, weight: .bold))
                .foregroundStyle(.white)
            Text(String(format: "%.2f×", zoom.effectiveScale))
                .font(.system(size: 10, weight: .semibold, design: .monospaced))
                .padding(.horizontal, 6)
                .padding(.vertical, 2)
                .background(Color(hex: "#34B27B"), in: Capsule())
                .foregroundStyle(Color(hex: "#08090d"))
                .offset(y: min(boxH * 0.5 - 12, 22))
        }
        .frame(width: boxW, height: boxH)
        .contentShape(Rectangle())
        .osGrabCursor(active: isDragging)
        .gesture(
            DragGesture(coordinateSpace: .global)
                .onChanged { value in
                    let start: (cx: Double, cy: Double)
                    if let existing = reticleDragStart, existing.id == zoom.id {
                        start = (existing.cx, existing.cy)
                    } else {
                        controller.beginCompositionDragUndo()
                        reticleDragStart = (zoom.id, zoom.focus.cx, zoom.focus.cy)
                        start = (zoom.focus.cx, zoom.focus.cy)
                    }
                    let nx = min(1.0, max(0.0, start.cx + Double(value.translation.width / videoW)))
                    let ny = min(1.0, max(0.0, start.cy + Double(value.translation.height / videoH)))
                    controller.updateZoomRegion(id: zoom.id, recordUndo: false) { region in
                        region.focus = ZoomFocusModel(cx: nx, cy: ny)
                    }
                    controller.selection = .zoom(id: zoom.id)
                }
                .onEnded { _ in
                    if reticleDragStart != nil {
                        controller.commitCompositionDragUndo()
                        reticleDragStart = nil
                    }
                }
        )
        .position(x: cx, y: cy)
    }

    private func annotationOverlayView(_ ann: AxcutAnnotationRegionModel, screenSize: CGSize) -> some View {
        let w = max(1, screenSize.width)
        let h = max(1, screenSize.height)
        let boxW = max(48, CGFloat(ann.size.width / 100.0) * w)
        let boxH = max(28, CGFloat(ann.size.height / 100.0) * h)
        let centerX = CGFloat(ann.position.x / 100.0) * w + boxW * 0.5
        let centerY = CGFloat(ann.position.y / 100.0) * h + boxH * 0.5
        let isSelected = controller.selection == .annotation(id: ann.id)

        let plateFill: Color = {
            let bg = ann.style.backgroundColor.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if bg.isEmpty || bg == "none" || bg == "transparent" { return .clear }
            if bg.contains("255,255,255") || bg == "#ffffff" || bg == "light" { return Color.white.opacity(0.88) }
            return Color(hex: "#0a0d12").opacity(0.76)
        }()

        let textAlign: TextAlignment = {
            switch (ann.style.textAlign ?? "center").lowercased() {
            case "left": return .leading
            case "right": return .trailing
            default: return .center
            }
        }()

        let arrowAngle: Double = {
            switch (ann.figureData?.arrowDirection ?? "right").lowercased() {
            case "up": return -90
            case "down": return 90
            case "left": return 180
            case "up-right": return -45
            case "up-left": return -135
            case "down-right": return 45
            case "down-left": return 135
            default: return 0
            }
        }()

        let isDragging = annotationDragStart?.id == ann.id
        return ZStack(alignment: .topLeading) {
            Group {
                switch ann.type {
                case .text:
                    let baseFont = Font.system(
                        size: max(11, CGFloat(ann.style.fontSize) * 0.55),
                        weight: (ann.style.fontWeight ?? "bold") == "bold" ? .bold : .regular
                    )
                    Text(ann.textContent ?? ann.content)
                        .font((ann.style.fontStyle ?? "normal") == "italic" ? baseFont.italic() : baseFont)
                        .multilineTextAlignment(textAlign)
                        .foregroundStyle(Color(hex: ann.style.color))
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .frame(width: boxW, height: boxH)
                        .background(plateFill, in: RoundedRectangle(cornerRadius: 8))
                case .figure:
                    let stroke = max(2, CGFloat(ann.figureData?.strokeWidth ?? 4))
                    Image(systemName: "arrow.right")
                        .font(.system(size: max(18, min(boxW, boxH) * 0.55), weight: stroke >= 6 ? .heavy : .bold))
                        .foregroundStyle(Color(hex: ann.figureData?.color ?? "#10b981"))
                        .rotationEffect(.degrees(arrowAngle))
                        .frame(width: boxW, height: boxH)
                case .blur:
                    let isOval = (ann.blurData?.shape ?? "rectangle").lowercased() == "oval"
                    let isMosaic = (ann.blurData?.type ?? "mosaic").lowercased() == "mosaic"
                    ZStack {
                        if isMosaic {
                            Canvas { ctx, sz in
                                let step = max(6, CGFloat(ann.blurData?.blockSize ?? 14) * 0.7)
                                var y: CGFloat = 0
                                var row = 0
                                while y < sz.height {
                                    var x: CGFloat = 0
                                    var col = 0
                                    while x < sz.width {
                                        let shade = ((row + col) % 2 == 0) ? 0.24 : 0.36
                                        ctx.fill(Path(CGRect(x: x, y: y, width: step, height: step)), with: .color(.white.opacity(shade)))
                                        x += step
                                        col += 1
                                    }
                                    y += step
                                    row += 1
                                }
                            }
                            .background(Color.black.opacity(0.65))
                        } else {
                            Color.black.opacity(0.45)
                                .background(.ultraThinMaterial)
                        }
                    }
                    .frame(width: boxW, height: boxH)
                    .clipShape(isOval ? AnyShape(Ellipse()) : AnyShape(RoundedRectangle(cornerRadius: 8)))
                case .image:
                    if let path = ann.imageContent, !path.isEmpty, let nsImg = NSImage(contentsOfFile: path) {
                        Image(nsImage: nsImg)
                            .resizable()
                            .scaledToFit()
                            .frame(width: boxW, height: boxH)
                    } else {
                        ZStack {
                            RoundedRectangle(cornerRadius: 8).fill(Color.black.opacity(0.45))
                            Image(systemName: "photo")
                                .foregroundStyle(.white)
                        }
                        .frame(width: boxW, height: boxH)
                    }
                }
            }
            .overlay(
                RoundedRectangle(cornerRadius: 8)
                    .stroke(isSelected ? Color.yellow : Color.clear, lineWidth: 2)
            )
            .contentShape(Rectangle())
            .osGrabCursor(active: isDragging)
            .gesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .global)
                    .onChanged { value in
                        controller.selection = .annotation(id: ann.id)
                        guard abs(value.translation.width) > 2 || abs(value.translation.height) > 2
                            || annotationDragStart?.id == ann.id else {
                            return
                        }
                        let start: (x: Double, y: Double, w: Double, h: Double)
                        if let existing = annotationDragStart, existing.id == ann.id {
                            start = (existing.x, existing.y, existing.w, existing.h)
                        } else {
                            controller.beginCompositionDragUndo()
                            annotationDragStart = (ann.id, ann.position.x, ann.position.y, ann.size.width, ann.size.height)
                            start = (ann.position.x, ann.position.y, ann.size.width, ann.size.height)
                        }
                        let maxX = max(0.0, 100.0 - start.w)
                        let maxY = max(0.0, 100.0 - start.h)
                        let nx = min(maxX, max(0.0, start.x + Double(value.translation.width / w) * 100.0))
                        let ny = min(maxY, max(0.0, start.y + Double(value.translation.height / h) * 100.0))
                        controller.updateAnnotationRegion(id: ann.id, recordUndo: false) { region in
                            region.position = Point2DModel(x: nx, y: ny)
                        }
                    }
                    .onEnded { _ in
                        if annotationDragStart != nil {
                            controller.commitCompositionDragUndo()
                            annotationDragStart = nil
                        }
                    }
            )

            if isSelected {
                annotationResizeHandle(ann, leftEdge: true, topEdge: true, screenWidth: w, screenHeight: h)
                    .position(x: 0, y: 0)
                annotationResizeHandle(ann, leftEdge: false, topEdge: true, screenWidth: w, screenHeight: h)
                    .position(x: boxW, y: 0)
                annotationResizeHandle(ann, leftEdge: true, topEdge: false, screenWidth: w, screenHeight: h)
                    .position(x: 0, y: boxH)
                annotationResizeHandle(ann, leftEdge: false, topEdge: false, screenWidth: w, screenHeight: h)
                    .position(x: boxW, y: boxH)
            }
        }
        .frame(width: boxW, height: boxH)
        .position(x: centerX, y: centerY)
    }

    private func annotationResizeHandle(
        _ ann: AxcutAnnotationRegionModel,
        leftEdge: Bool,
        topEdge: Bool,
        screenWidth w: CGFloat,
        screenHeight h: CGFloat
    ) -> some View {
        ZStack {
            Circle()
                .fill(Color.white)
                .frame(width: 10, height: 10)
                .overlay(Circle().stroke(Color.yellow, lineWidth: 1.5))
                .shadow(color: .black.opacity(0.45), radius: 2, y: 1)
        }
        .frame(width: 22, height: 22)
        .contentShape(Rectangle())
        .osResizeCursor(horizontal: true)
        .highPriorityGesture(
            DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { value in
                    let start: (x: Double, y: Double, w: Double, h: Double)
                    if let existing = annotationResizeStart, existing.id == ann.id {
                        start = (existing.x, existing.y, existing.w, existing.h)
                    } else {
                        controller.beginCompositionDragUndo()
                        annotationResizeStart = (ann.id, ann.position.x, ann.position.y, ann.size.width, ann.size.height)
                        start = (ann.position.x, ann.position.y, ann.size.width, ann.size.height)
                    }
                    let dxPct = Double(value.translation.width / max(1, w)) * 100.0
                    let dyPct = Double(value.translation.height / max(1, h)) * 100.0
                    let minW = 8.0
                    let minH = 5.0
                    var nextX = start.x
                    var nextY = start.y
                    var nextW = start.w
                    var nextH = start.h
                    if leftEdge {
                        let right = start.x + start.w
                        nextX = min(right - minW, max(0.0, start.x + dxPct))
                        nextW = max(minW, right - nextX)
                    } else {
                        nextW = min(100.0 - start.x, max(minW, start.w + dxPct))
                    }
                    if topEdge {
                        let bottom = start.y + start.h
                        nextY = min(bottom - minH, max(0.0, start.y + dyPct))
                        nextH = max(minH, bottom - nextY)
                    } else {
                        nextH = min(100.0 - start.y, max(minH, start.h + dyPct))
                    }
                    controller.updateAnnotationRegion(id: ann.id, recordUndo: false) { region in
                        region.position = Point2DModel(x: nextX, y: nextY)
                        region.size = Size2DModel(width: nextW, height: nextH)
                    }
                }
                .onEnded { _ in
                    if annotationResizeStart != nil {
                        controller.commitCompositionDragUndo()
                        annotationResizeStart = nil
                    }
                }
        )
    }
}

public struct StageCursorArrowShape: Shape {
    public init() {}
    public func path(in rect: CGRect) -> Path {
        var p = Path()
        let w = rect.width
        let h = rect.height
        p.move(to: CGPoint(x: 0, y: 0))
        p.addLine(to: CGPoint(x: 0, y: h * 0.84))
        p.addLine(to: CGPoint(x: w * 0.30, y: h * 0.65))
        p.addLine(to: CGPoint(x: w * 0.50, y: h))
        p.addLine(to: CGPoint(x: w * 0.68, y: h * 0.92))
        p.addLine(to: CGPoint(x: w * 0.48, y: h * 0.58))
        p.addLine(to: CGPoint(x: w, y: h * 0.56))
        p.closeSubpath()
        return p
    }
}

/// Device bezel & macOS Window chrome overlay rendered around the active screen rect
/// in both paused preview and live Metal playback (`P1-10`).
public struct DeviceFrameChromeOverlay: View {
    public let preset: FramePreset
    public let theme: String
    public let cornerRadius: CGFloat
    public let screenRect: CGRect

    private var isLight: Bool {
        if preset == .windowLight { return true }
        if preset == .windowDark { return false }
        return theme.lowercased() == "light"
    }

    public var body: some View {
        let chromeBg = isLight ? Color(hex: "#eef1f6") : Color(hex: "#1c2029")
        let bezelColor = isLight ? Color(hex: "#d8dee9") : Color(hex: "#14171f")
        let rimColor = isLight ? Color.black.opacity(0.16) : Color.white.opacity(0.16)

        switch preset {
        case .none:
            EmptyView()

        case .window, .windowDark, .windowLight:
            let barH = max(18, min(30, screenRect.height * 0.068))
            let dotSize = max(6, min(9, barH * 0.36))
            let outerR = max(8, cornerRadius)
            ZStack(alignment: .topLeading) {
                // Titlebar chrome perched cleanly over the top edge of the screen rect
                VStack(spacing: 0) {
                    HStack(spacing: dotSize * 0.7) {
                        Circle().fill(Color(hex: "#ff5f56")).frame(width: dotSize, height: dotSize)
                        Circle().fill(Color(hex: "#ffbd2e")).frame(width: dotSize, height: dotSize)
                        Circle().fill(Color(hex: "#27c93f")).frame(width: dotSize, height: dotSize)
                        Spacer()
                    }
                    .padding(.horizontal, max(10, barH * 0.45))
                    .frame(width: screenRect.width, height: barH)
                    .background(chromeBg)

                    Rectangle()
                        .fill(rimColor)
                        .frame(width: screenRect.width, height: 1)

                    Color.clear
                        .frame(width: screenRect.width, height: screenRect.height)
                }
                .clipShape(RoundedRectangle(cornerRadius: outerR))
                .overlay(
                    RoundedRectangle(cornerRadius: outerR)
                        .stroke(rimColor, lineWidth: 1.2)
                )
            }
            .offset(x: screenRect.minX, y: screenRect.minY - barH)

        case .laptop:
            let bezel = max(7, min(14, screenRect.width * 0.02))
            let topBezel = max(12, bezel * 1.4)
            let lidW = screenRect.width + bezel * 2
            let lidH = screenRect.height + topBezel + bezel
            let baseW = lidW * 1.12
            let baseH = max(10, min(18, screenRect.height * 0.042))
            let deckColor = isLight ? Color(hex: "#cfd6e0") : Color(hex: "#262b36")
            ZStack(alignment: .top) {
                // Screen bezel ring (hollow center so Metal/video shows through)
                RoundedRectangle(cornerRadius: max(10, cornerRadius + 4))
                    .stroke(bezelColor, lineWidth: bezel * 2)
                    .frame(width: screenRect.width + bezel * 2, height: screenRect.height + bezel * 2)
                    .overlay(alignment: .top) {
                        ZStack {
                            Rectangle()
                                .fill(bezelColor)
                                .frame(width: screenRect.width + bezel * 2, height: topBezel)
                                .clipShape(RoundedRectangle(cornerRadius: 6))
                            Circle()
                                .fill(Color.white.opacity(0.28))
                                .frame(width: 4, height: 4)
                        }
                        .offset(y: -(topBezel - bezel))
                    }
                    .overlay(
                        RoundedRectangle(cornerRadius: max(10, cornerRadius + 4))
                            .stroke(rimColor, lineWidth: 1)
                    )
                    .offset(y: topBezel - bezel)

                // Laptop keyboard deck / lip beneath the display
                RoundedRectangle(cornerRadius: 4)
                    .fill(
                        LinearGradient(
                            colors: [deckColor, isLight ? Color(hex: "#aeb7c4") : Color(hex: "#161920")],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
                    .overlay(
                        Capsule()
                            .fill(isLight ? Color.black.opacity(0.18) : Color.white.opacity(0.22))
                            .frame(width: max(36, baseW * 0.14), height: 3),
                        alignment: .top
                    )
                    .frame(width: baseW, height: baseH)
                    .offset(y: lidH + 1)
            }
            .frame(width: baseW, height: lidH + baseH + 4, alignment: .top)
            .offset(x: screenRect.midX - baseW * 0.5, y: screenRect.minY - topBezel)

        case .phone:
            let bezel = max(8, min(16, min(screenRect.width, screenRect.height) * 0.035))
            let outerR = max(18, cornerRadius + bezel * 0.7)
            let pillW = max(38, min(72, screenRect.width * 0.20))
            let pillH = max(8, min(14, screenRect.height * 0.032))
            ZStack(alignment: .top) {
                RoundedRectangle(cornerRadius: outerR)
                    .stroke(bezelColor, lineWidth: bezel)
                    .overlay(
                        RoundedRectangle(cornerRadius: outerR)
                            .stroke(rimColor, lineWidth: 1.5)
                    )
                    .frame(width: screenRect.width + bezel, height: screenRect.height + bezel)

                Capsule()
                    .fill(Color.black.opacity(0.92))
                    .overlay(Capsule().stroke(Color.white.opacity(0.14), lineWidth: 0.7))
                    .frame(width: pillW, height: pillH)
                    .padding(.top, bezel * 0.75 + 4)
            }
            .offset(x: screenRect.minX - bezel * 0.5, y: screenRect.minY - bezel * 0.5)

        case .monitor:
            let bezel = max(7, min(14, screenRect.width * 0.018))
            let chinH = max(12, min(22, screenRect.height * 0.05))
            let standW = max(44, screenRect.width * 0.14)
            let standH = max(18, screenRect.height * 0.08)
            let footW = max(86, screenRect.width * 0.28)
            let footH = max(6, screenRect.height * 0.022)
            let metalCol = isLight ? Color(hex: "#d2d8e2") : Color(hex: "#282d38")
            let outerW = screenRect.width + bezel * 2
            let outerH = screenRect.height + bezel + chinH
            VStack(spacing: 0) {
                ZStack(alignment: .bottom) {
                    RoundedRectangle(cornerRadius: max(8, cornerRadius + 3))
                        .stroke(bezelColor, lineWidth: bezel * 2)
                        .frame(width: screenRect.width + bezel * 2, height: screenRect.height + bezel * 2)
                    Rectangle()
                        .fill(metalCol)
                        .frame(width: outerW, height: chinH)
                        .clipShape(RoundedRectangle(cornerRadius: 4))
                        .offset(y: chinH - bezel)
                }
                .frame(width: outerW, height: outerH, alignment: .top)
                .overlay(
                    RoundedRectangle(cornerRadius: max(8, cornerRadius + 3))
                        .stroke(rimColor, lineWidth: 1)
                )

                Rectangle()
                    .fill(
                        LinearGradient(
                            colors: [metalCol.opacity(0.85), metalCol],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
                    .frame(width: standW, height: standH)

                RoundedRectangle(cornerRadius: 3)
                    .fill(metalCol)
                    .overlay(RoundedRectangle(cornerRadius: 3).stroke(rimColor, lineWidth: 0.8))
                    .frame(width: footW, height: footH)
            }
            .offset(x: screenRect.midX - outerW * 0.5, y: screenRect.minY - bezel)
        }
    }
}

public extension Color {
    init(hex: String) {
        let cleaned = hex.trimmingCharacters(in: CharacterSet.alphanumerics.inverted)
        var int: UInt64 = 0
        Scanner(string: cleaned).scanHexInt64(&int)
        let r, g, b: Double
        if cleaned.count == 6 {
            r = Double((int >> 16) & 0xff) / 255.0
            g = Double((int >> 8) & 0xff) / 255.0
            b = Double(int & 0xff) / 255.0
        } else {
            r = 0.08
            g = 0.10
            b = 0.14
        }
        self.init(red: r, green: g, blue: b)
    }
}

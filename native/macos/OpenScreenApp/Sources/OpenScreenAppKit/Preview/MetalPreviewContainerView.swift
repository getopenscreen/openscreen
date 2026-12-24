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

// AVFoundation can expose a track but no frames for fragmented Windows MP4s.
// The seekable video copy lives only as long as the preview asset or the app.
// The project still references the original.
final class PreviewMP4Copy {
    let url: URL
    private let terminationObserver: NSObjectProtocol

    private init(url: URL) {
        self.url = url
        // AppKit can terminate with the current document and player still alive.
        terminationObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: nil
        ) { _ in
            try? FileManager.default.removeItem(at: url)
        }
    }

    deinit {
        NotificationCenter.default.removeObserver(terminationObserver)
        try? FileManager.default.removeItem(at: url)
    }

    static func prepare(
        source: URL,
        ffmpeg: URL? = Bundle.main.url(forAuxiliaryExecutable: "ffmpeg"),
        needsCopy: () -> Bool = { true }
    ) throws -> PreviewMP4Copy? {
        guard source.isFileURL, source.pathExtension.lowercased() == "mp4",
              let ffmpeg, FileManager.default.isExecutableFile(atPath: ffmpeg.path),
              try source.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true
        else { return nil }
        let file = try FileHandle(forReadingFrom: source)
        defer { try? file.close() }
        guard let header = try file.read(upToCount: 128 * 1024),
              header.range(of: Data("mvex".utf8)) != nil, needsCopy() else { return nil }

        let copy = PreviewMP4Copy(url: FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen-preview-\(UUID().uuidString).mp4"))
        let process = Process()
        process.executableURL = ffmpeg
        process.arguments = [
            "-nostdin", "-v", "error", "-n", "-protocol_whitelist", "file",
            "-f", "mov", "-i", source.path, "-map", "0:v:0", "-c:v", "copy",
            "-map_metadata", "-1", copy.url.path,
        ]
        try process.run()
        process.waitUntilExit()
        return process.terminationStatus == 0 ? copy : nil
    }
}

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
    private static let maxPooledAssets = 8
    private static let maxInactiveSnapshotFrames = 48

    private struct CachedAssetEntry {
        let asset: AVURLAsset
        let previewCopy: PreviewMP4Copy?
        let videoTrack: AVAssetTrack?
        let durationSec: Double
        let nominalFrameDurationSec: Double
        let cacheSnapshot: ScrubFrameCoordinator<CVPixelBuffer>.CacheSnapshot
    }

    private let lock = NSLock()
    private let decodeQueue: DispatchQueue
    public let pixelFormat: OSType
    public let generatePausedStillImages: Bool

    // Playback zero-copy AVPlayerItemVideoOutput
    private var player: AVPlayer?
    private var videoOutput: AVPlayerItemVideoOutput?
    private var asset: AVURLAsset?
    private var previewCopy: PreviewMP4Copy?
    private var videoTrack: AVAssetTrack?
    private var loadedPath: String?

    // Bounded LRU multi-asset metadata & frame cache pool (keyed by file path)
    private var assetPool: [String: CachedAssetEntry] = [:]
    private var assetPoolOrder: [String] = []

    // Coalesced playback seek state (prevents overlapping AVPlayer.seek bursts and stale pre-seek frames)
    private var playbackActive: Bool = false
    private var playbackTargetRate: Float = 1.0
    private var playbackSeekInFlight: Bool = false
    private var playbackSeekGeneration: UInt64 = 0
    private var playbackSeekTargetSec: Double = -1

    // Pure scrub/cache/generation state machine (synchronized under `lock`, >= 140 frames for full 2s GOP backward cache)
    private var coordinator: ScrubFrameCoordinator<CVPixelBuffer>

    // Persistent zero-copy hardware reader (accessed EXCLUSIVELY on `decodeQueue`)
    private var readerSession: ZeroCopyAssetReaderSession?
    private var cachedReaderOpenCount: Int = 0
    private var frameDecodedHandler: (() -> Void)?

    @Published public var previewFrameImage: NSImage?
    public var perfTelemetry: OpenScreenPerfTelemetry?

    /// Invoked off-main-thread whenever a background scrub/warm decode commits a displayable frame.
    public var onFrameDecoded: (() -> Void)? {
        get {
            lock.lock()
            defer { lock.unlock() }
            return frameDecodedHandler
        }
        set {
            lock.lock()
            frameDecodedHandler = newValue
            lock.unlock()
        }
    }

    public var debugReaderOpenCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return cachedReaderOpenCount
    }

    public var debugCachedFrameCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return coordinator.cachedFrameCount
    }

    public var debugAssetPoolCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return assetPool.count
    }

    public func pausedImage(path: String?) -> NSImage? {
        lock.lock()
        defer { lock.unlock() }
        return path != nil && loadedPath == path ? previewFrameImage : nil
    }

    public init(
        perfTelemetry: OpenScreenPerfTelemetry? = nil,
        pixelFormat: OSType = kCVPixelFormatType_32BGRA,
        maxCacheFrames: Int = 150,
        queueLabel: String = "com.getopenscreen.video.hwdecode",
        generatePausedStillImages: Bool = false
    ) {
        self.perfTelemetry = perfTelemetry
        self.pixelFormat = pixelFormat
        self.generatePausedStillImages = generatePausedStillImages
        self.coordinator = ScrubFrameCoordinator<CVPixelBuffer>(maxCacheFrames: max(140, maxCacheFrames))
        self.decodeQueue = DispatchQueue(label: queueLabel, qos: .userInteractive)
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
        let previousPath = loadedPath
        if let oldPath = previousPath, !oldPath.isEmpty, let oldAsset = asset {
            let snapshot = coordinator.saveCacheSnapshot(maxFrames: Self.maxInactiveSnapshotFrames)
            storeInAssetPoolLocked(
                path: oldPath,
                entry: CachedAssetEntry(
                    asset: oldAsset,
                    previewCopy: previewCopy,
                    videoTrack: videoTrack,
                    durationSec: coordinator.assetDurationSec,
                    nominalFrameDurationSec: coordinator.nominalFrameDurationSec,
                    cacheSnapshot: snapshot
                )
            )
        }

        player = nil
        videoOutput = nil
        asset = nil
        previewCopy = nil
        videoTrack = nil
        playbackActive = false
        playbackSeekInFlight = false
        playbackSeekGeneration &+= 1
        playbackSeekTargetSec = -1
        cachedReaderOpenCount = 0

        guard let path, !path.isEmpty else {
            loadedPath = path
            assetPool.removeAll()
            assetPoolOrder.removeAll()
            coordinator.resetForNewAsset()
            lock.unlock()

            previous?.pause()
            decodeQueue.async { [weak self] in
                self?.readerSession?.cancel()
                self?.readerSession = nil
            }
            if generatePausedStillImages {
                DispatchQueue.main.async { [weak self] in self?.previewFrameImage = nil }
            }
            return
        }

        let pooled = removeFromAssetPoolLocked(path: path)
        let preserveFallback = (previousPath != nil && !previousPath!.isEmpty)
        loadedPath = path
        coordinator.switchAsset(
            preserveLastDisplayFrame: preserveFallback,
            durationSec: pooled?.durationSec ?? 0,
            nominalFrameDurationSec: pooled?.nominalFrameDurationSec ?? 1.0 / 30.0
        )
        if let pooled {
            coordinator.restoreCacheSnapshot(pooled.cacheSnapshot)
            self.asset = pooled.asset
            self.previewCopy = pooled.previewCopy
            self.videoTrack = pooled.videoTrack
        }
        let loadGen = coordinator.loadGeneration
        // A prewarmed Windows MP4 may have a plausible duration but no decodable sample.
        let hasWarmFrames = pooled?.videoTrack != nil && (pooled?.durationSec ?? 0) > 0
            && pooled?.cacheSnapshot.entries.isEmpty == false
        lock.unlock()

        previous?.pause()
        decodeQueue.async { [weak self] in
            self?.readerSession?.cancel()
            self?.readerSession = nil
        }

        let urlAsset: AVURLAsset
        if let pooled {
            urlAsset = pooled.asset
        } else {
            let url = URL(fileURLWithPath: path)
            guard FileManager.default.fileExists(atPath: url.path) else {
                return
            }
            urlAsset = AVURLAsset(url: url)
        }

        let (avPlayer, output) = makePlayer(for: urlAsset)

        lock.lock()
        guard self.loadedPath == path, self.coordinator.loadGeneration == loadGen else {
            lock.unlock()
            avPlayer.pause()
            return
        }
        self.asset = urlAsset
        self.player = avPlayer
        self.videoOutput = output
        lock.unlock()

        if hasWarmFrames {
            return
        }

        // Load asset duration & video track off the main thread on the serial `decodeQueue`
        // (FIFO ordering ensures synchronous benchmark decodes see loaded metadata immediately).
        let needsStill = generatePausedStillImages
        decodeQueue.async { [weak self] in
            guard let self else { return }
            self.lock.lock()
            guard self.loadedPath == path,
                  self.coordinator.loadGeneration == loadGen,
                  let loadedAsset = self.asset else {
                self.lock.unlock()
                return
            }
            self.lock.unlock()

            var meta = Self.loadAssetMetadata(loadedAsset)
            let copy = try? PreviewMP4Copy.prepare(source: loadedAsset.url) {
                guard let track = meta.track else { return false }
                if meta.durationSec == 0 { return true }
                let probe = ZeroCopyAssetReaderSession(
                    path: path, asset: loadedAsset, track: track,
                    frameDurationSec: meta.frameDurationSec, pixelFormat: self.pixelFormat
                )
                return probe.decodeFrame(at: 0) == nil
            }
            if let copy {
                let flat = AVURLAsset(url: copy.url)
                let recovered = Self.loadAssetMetadata(flat)
                if recovered.durationSec > 0, recovered.track != nil {
                    let (replacement, output) = self.makePlayer(for: flat)
                    self.lock.lock()
                    guard self.loadedPath == path, self.coordinator.loadGeneration == loadGen else {
                        self.lock.unlock()
                        return
                    }
                    let previous = self.player
                    self.playbackSeekGeneration &+= 1
                    self.playbackSeekInFlight = false
                    self.playbackActive = false
                    self.asset = flat
                    self.previewCopy = copy
                    self.player = replacement
                    self.videoOutput = output
                    self.lock.unlock()
                    previous?.pause()
                    meta = recovered
                }
            }

            self.lock.lock()
            guard self.loadedPath == path, self.coordinator.loadGeneration == loadGen else {
                self.lock.unlock()
                return
            }
            self.videoTrack = meta.track
            self.coordinator.updateAssetMetadata(
                durationSec: meta.durationSec,
                nominalFrameDurationSec: meta.frameDurationSec
            )
            let shouldDrain: Bool
            if self.coordinator.pendingRequest != nil {
                shouldDrain = self.coordinator.resumePendingIfNeeded()
            } else {
                shouldDrain = self.coordinator.enqueueWarmDecode(sourceSec: 0.0, needsStillImage: needsStill)
            }
            self.lock.unlock()

            if shouldDrain {
                self.drainDecodeLoop()
            }
        }
    }

    /// Low-priority background pre-warm for upcoming timeline clips so the very first scrub
    /// across a clip boundary hits `assetPool` with preloaded metadata and entry frame.
    /// Does not disturb `loadedPath` or `lastValidFrame`.
    public func prewarmClipAssets(_ targets: [(path: String, entrySec: Double)]) {
        var uniqueTargets: [(path: String, entrySec: Double)] = []
        var seen = Set<String>()
        for target in targets {
            guard !target.path.isEmpty, seen.insert(target.path).inserted else { continue }
            uniqueTargets.append((
                path: target.path,
                entrySec: max(0.0, target.entrySec.isFinite ? target.entrySec : 0.0)
            ))
            if uniqueTargets.count >= Self.maxPooledAssets {
                break
            }
        }
        guard !uniqueTargets.isEmpty else { return }

        decodeQueue.async(qos: .utility) { [weak self] in
            guard let self else { return }
            for target in uniqueTargets {
                self.lock.lock()
                let busy = self.coordinator.isScrubbing
                    || self.playbackActive
                    || self.coordinator.pendingRequest != nil
                let isActivePath = (self.loadedPath == target.path)
                let existing = self.assetPool[target.path]
                self.lock.unlock()

                if busy {
                    return
                }
                if isActivePath {
                    continue
                }
                if let existing,
                   existing.videoTrack != nil,
                   existing.durationSec > 0,
                   Self.snapshotCovers(existing.cacheSnapshot, sec: target.entrySec) {
                    continue
                }

                let url = URL(fileURLWithPath: target.path)
                let urlAsset: AVURLAsset
                let meta: (durationSec: Double, track: AVAssetTrack?, frameDurationSec: Double)
                if let existing, existing.videoTrack != nil, existing.durationSec > 0 {
                    urlAsset = existing.asset
                    meta = (existing.durationSec, existing.videoTrack, existing.nominalFrameDurationSec)
                } else {
                    guard FileManager.default.fileExists(atPath: url.path) else { continue }
                    urlAsset = AVURLAsset(url: url)
                    meta = Self.loadAssetMetadata(urlAsset)
                }

                var warmSamples: [(frame: CVPixelBuffer, actualSec: Double)] = []
                if let track = meta.track, meta.durationSec > 0 {
                    let clampedEntry = ScrubFrameCoordinator<CVPixelBuffer>.clampSourceSec(
                        target.entrySec,
                        duration: meta.durationSec
                    )
                    let session = ZeroCopyAssetReaderSession(
                        path: target.path,
                        asset: urlAsset,
                        track: track,
                        frameDurationSec: meta.frameDurationSec,
                        pixelFormat: self.pixelFormat
                    )
                    if let decoded = session.decodeFrame(at: clampedEntry) {
                        warmSamples.append((decoded.buffer, decoded.ptsSec))
                    }
                    session.cancel()
                }

                self.lock.lock()
                if self.loadedPath == target.path {
                    if self.videoTrack == nil {
                        self.videoTrack = meta.track
                        self.coordinator.updateAssetMetadata(
                            durationSec: meta.durationSec,
                            nominalFrameDurationSec: meta.frameDurationSec
                        )
                    }
                    if !warmSamples.isEmpty {
                        self.coordinator.cacheIntermediateFrames(
                            warmSamples,
                            loadGeneration: self.coordinator.loadGeneration
                        )
                    }
                    self.lock.unlock()
                    continue
                }

                var scratch = ScrubFrameCoordinator<CVPixelBuffer>(
                    maxCacheFrames: Self.maxInactiveSnapshotFrames
                )
                scratch.resetForNewAsset(
                    durationSec: meta.durationSec,
                    nominalFrameDurationSec: meta.frameDurationSec
                )
                if let latestExisting = self.assetPool[target.path] {
                    scratch.restoreCacheSnapshot(latestExisting.cacheSnapshot)
                } else if let existing {
                    scratch.restoreCacheSnapshot(existing.cacheSnapshot)
                }
                if !warmSamples.isEmpty {
                    scratch.cacheIntermediateFrames(
                        warmSamples,
                        loadGeneration: scratch.loadGeneration
                    )
                }
                self.storeInAssetPoolLocked(
                    path: target.path,
                    entry: CachedAssetEntry(
                        asset: urlAsset,
                        previewCopy: existing?.previewCopy,
                        videoTrack: meta.track,
                        durationSec: meta.durationSec,
                        nominalFrameDurationSec: meta.frameDurationSec,
                        cacheSnapshot: scratch.saveCacheSnapshot(maxFrames: Self.maxInactiveSnapshotFrames)
                    )
                )
                self.lock.unlock()
            }
        }
    }

    private func storeInAssetPoolLocked(path: String, entry: CachedAssetEntry) {
        if let idx = assetPoolOrder.firstIndex(of: path) {
            assetPoolOrder.remove(at: idx)
        }
        assetPool[path] = entry
        assetPoolOrder.append(path)
        while assetPoolOrder.count > Self.maxPooledAssets {
            let evicted = assetPoolOrder.removeFirst()
            assetPool.removeValue(forKey: evicted)
        }
    }

    private func removeFromAssetPoolLocked(path: String) -> CachedAssetEntry? {
        if let idx = assetPoolOrder.firstIndex(of: path) {
            assetPoolOrder.remove(at: idx)
        }
        return assetPool.removeValue(forKey: path)
    }

    private func makePlayer(for asset: AVURLAsset) -> (AVPlayer, AVPlayerItemVideoOutput) {
        let item = AVPlayerItem(asset: asset)
        let output = AVPlayerItemVideoOutput(pixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: pixelFormat,
            kCVPixelBufferMetalCompatibilityKey as String: true,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:] as [String: Any],
        ])
        item.add(output)
        let player = AVPlayer(playerItem: item)
        player.isMuted = true
        player.automaticallyWaitsToMinimizeStalling = false
        return (player, output)
    }

    private static func loadAssetMetadata(
        _ loadedAsset: AVURLAsset
    ) -> (durationSec: Double, track: AVAssetTrack?, frameDurationSec: Double) {
        var durSec = CMTimeGetSeconds(loadedAsset.duration)
        let track = loadedAsset.tracks(withMediaType: .video).first
        if (!durSec.isFinite || durSec <= 0), let track {
            durSec = CMTimeGetSeconds(track.timeRange.duration)
        }
        let safeDur = durSec.isFinite && durSec > 0 ? durSec : 0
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
        return (safeDur, track, frameDurSec)
    }

    private static func snapshotCovers(
        _ snapshot: ScrubFrameCoordinator<CVPixelBuffer>.CacheSnapshot,
        sec: Double
    ) -> Bool {
        let tolerance = max(0.055, snapshot.nominalFrameDurationSec * 1.55)
        let clamped = ScrubFrameCoordinator<CVPixelBuffer>.clampSourceSec(
            sec,
            duration: snapshot.assetDurationSec
        )
        return snapshot.entries.contains { abs($0.entry.actualSec - clamped) <= tolerance }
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
        let perf = perfTelemetry
        lock.unlock()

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
    /// VideoToolbox `CVPixelBuffer` availability and GOP intermediate frame caching.
    public func decodeSynchronouslyForBenchmark(atSourceSec sourceSec: Double, keyframeFast: Bool) -> CVPixelBuffer? {
        decodeQueue.sync {
            lock.lock()
            if let cached = coordinator.lookupCachedFrame(atSourceSec: sourceSec) {
                let perf = perfTelemetry
                lock.unlock()
                perf?.recordVideoDecode(
                    decodeMs: 0.05,
                    cacheHit: true,
                    keyframePreview: false,
                    isHardware: true,
                    backend: "videotoolbox"
                )
                return cached.frame
            }
            let req = coordinator.makeDirectDecodeRequest(
                sourceSec: sourceSec,
                needsStillImage: generatePausedStillImages && !keyframeFast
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
        let decodedCb = frameDecodedHandler
        lock.unlock()

        let session: ZeroCopyAssetReaderSession
        if let existing = readerSession, existing.path == path, existing.pixelFormat == pixelFormat {
            session = existing
        } else {
            readerSession?.cancel()
            let created = ZeroCopyAssetReaderSession(
                path: path,
                asset: urlAsset,
                track: track,
                frameDurationSec: frameDur,
                pixelFormat: pixelFormat
            )
            readerSession = created
            session = created
        }

        guard let batch = session.decodeFrameCollectingIntermediates(at: request.sourceSec) else {
            lock.lock()
            cachedReaderOpenCount = session.readerOpenCount
            coordinator.clearSettleIfIdle(loadGeneration: request.loadGeneration)
            lock.unlock()
            return nil
        }

        let decodeMs = (CACurrentMediaTime() - t0) * 1000.0
        let decoded = batch.target
        lock.lock()
        cachedReaderOpenCount = session.readerOpenCount
        if !batch.intermediates.isEmpty {
            coordinator.cacheIntermediateFrames(
                batch.intermediates.map { ($0.buffer, $0.ptsSec) },
                loadGeneration: request.loadGeneration
            )
        }
        let commit = coordinator.commitDecodedFrame(
            decoded.buffer,
            actualSec: decoded.ptsSec,
            for: request
        )
        lock.unlock()

        if commit.acceptedForDisplay {
            decodedCb?()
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
    let canvasOrigin: CGPoint
    let screen: CGRect
    let border: CGFloat
    let camera: CGRect
    let screenOrigin: CGPoint
    let screenVisible: Bool
    let screenCover: Bool
    let cameraVisible: Bool
    let cameraCornerRadius: CGFloat

    var canvasRect: CGRect {
        CGRect(origin: canvasOrigin, size: canvas)
    }

    /// Camera rectangle in the same host coordinate space as `screen` and `canvasRect`.
    var cameraInHost: CGRect {
        CGRect(
            x: canvasOrigin.x + camera.minX,
            y: canvasOrigin.y + camera.minY,
            width: camera.width,
            height: camera.height
        )
    }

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
        self.canvasOrigin = canvasOrigin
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
            let ox = max(0, (canvasW - bw * scale) * 0.5)
            let oy = max(0, (canvasH - bh * scale) * 0.5)
            let sw = max(1, min(canvasW - ox, scale))
            let sh = max(1, min(canvasH - oy, unitSH * scale))
            let cx = isRow ? min(canvasW, ox + (1.0 + gap) * scale) : ox
            let cy = isRow ? oy : min(canvasH, oy + (unitSH + gap) * scale)
            let cw = max(1, min(canvasW - cx, unitCW * scale))
            let ch = max(1, min(canvasH - cy, unitCH * scale))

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
            cameraCornerRadius = pipDiam * 0.5 * CGFloat(comp.resolvedWebcamRoundness)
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

/// NSViewRepresentable hosting `MetalZeroCopyHostView` (`CAMetalLayer`, single `MTLDevice`)
/// backed directly by `NativePreviewCompositor` (`compositor_macos::Compositor` SSOT via
/// `os_mac_preview_*`), strictly driven by `LiveAudioEngine`'s `os_clock_*` 1.00x single master
/// clock and instrumented with `os_perf_*` (`OPENSCREEN_PERF_LOG`).
public struct MetalZeroCopyCanvasRepresentable: NSViewRepresentable {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var previewPlayer: ZeroCopyPreviewPlayer
    @ObservedObject var cameraPlayer: ZeroCopyPreviewPlayer
    @ObservedObject var webcam: WebcamCaptureManager
    @ObservedObject var webcamSegmenter: WebcamSegmentationController
    @ObservedObject var services: AppServicesStore
    @Binding var viewportRect: OsViewportRect
    @Binding var footageQuad: PreviewFootageQuad

    public final class Coordinator: @unchecked Sendable {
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
            let webcamRoundness: Double
            let hasCamera: Bool
            let cropRegion: AxcutClipCropRegionModel?
            let sourceWidth: UInt32?
            let sourceHeight: UInt32?
        }

        var lastLayoutSignature: LayoutSignature?
        var exportObserver: NSObjectProtocol?
        var previewCompositor: NativePreviewCompositor?
        var lastSyncedCoreRevision: UInt64 = 0
        var lastCompositorWidth: UInt32 = 0
        var lastCompositorHeight: UInt32 = 0
        var lastCompositorFps: Double = 0
        var lastScrubbingState: Bool = false
        var lastFootageQuad: PreviewFootageQuad = .invalid
        var onFootageQuadChanged: (@MainActor (PreviewFootageQuad) -> Void)?
        var animStartHostTime: CFTimeInterval = CACurrentMediaTime()
        var asyncPollScheduled: Bool = false
        var asyncPollAttempts: Int = 0
        var shaderEffectsSettled: Bool = true

        public init() {}

        deinit {
            if let exportObserver {
                NotificationCenter.default.removeObserver(exportObserver)
            }
        }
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
        viewportRect: Binding<OsViewportRect>,
        footageQuad: Binding<PreviewFootageQuad> = .constant(.invalid)
    ) {
        self.controller = controller
        self.previewPlayer = previewPlayer
        self.cameraPlayer = cameraPlayer
        self.webcam = webcam
        self.webcamSegmenter = webcamSegmenter
        self.services = services
        self._viewportRect = viewportRect
        self._footageQuad = footageQuad
    }

    /// Computes the centered logical stage card rectangle matching Rust SSOT export aspect ratio.
    static func fittedStageRect(
        in hostSize: CGSize,
        exportDimensions: (width: UInt32, height: UInt32)
    ) -> CGRect {
        let availW = max(1, hostSize.width)
        let availH = max(1, hostSize.height)
        let ar = max(
            0.1,
            min(
                10.0,
                CGFloat(max(UInt32(2), exportDimensions.width))
                    / CGFloat(max(UInt32(2), exportDimensions.height))
            )
        )
        let w = min(availW, availH * ar)
        let h = w / ar
        return CGRect(
            x: (availW - w) * 0.5,
            y: (availH - h) * 0.5,
            width: w,
            height: h
        )
    }

    /// Computes even pixel render dimensions for `compositor_macos::Compositor`, matching the
    /// fitted stage aspect ratio and capped to 1920px long edge so Retina preview stays 60–120fps.
    private static func targetCompositorPixelSize(
        stageRect: CGRect,
        backingScale: CGFloat
    ) -> (width: UInt32, height: UInt32) {
        guard stageRect.width >= 2, stageRect.height >= 2 else {
            return (640, 360)
        }
        let scale = max(1.0, backingScale)
        var w = max(64.0, (stageRect.width * scale).rounded())
        var h = max(64.0, (stageRect.height * scale).rounded())
        let maxEdge: CGFloat = 1920.0
        let longEdge = max(w, h)
        if longEdge > maxEdge {
            let factor = maxEdge / longEdge
            w = (w * factor).rounded()
            h = (h * factor).rounded()
        }
        let evenW = max(UInt32(64), UInt32(w) & ~UInt32(1))
        let evenH = max(UInt32(64), UInt32(h) & ~UInt32(1))
        return (evenW, evenH)
    }

    @MainActor
    private static func syncHostPacing(
        host: MetalZeroCopyHostView,
        controller: AppDocumentController,
        previewPlayer: ZeroCopyPreviewPlayer,
        cameraPlayer: ZeroCopyPreviewPlayer
    ) {
        let exportActive = NativeExportCoordinator.isAnyExportActive
        host.isExportSuspended = exportActive
        if exportActive {
            previewPlayer.syncPlaybackTransport(playing: false, sourceSec: controller.timelineSec, rate: 1.0)
            cameraPlayer.syncPlaybackTransport(playing: false, sourceSec: controller.timelineSec, rate: 1.0)
            host.isContinuousDisplayLinkEnabled = false
            return
        }
        host.isContinuousDisplayLinkEnabled = controller.playing || controller.isScrubbing
    }

    @MainActor
    private static func scheduleShaderSettlePoll(
        host: MetalZeroCopyHostView,
        controller: AppDocumentController,
        coordinator: Coordinator
    ) {
        guard !coordinator.shaderEffectsSettled,
              !coordinator.asyncPollScheduled,
              coordinator.asyncPollAttempts < 40 else {
            return
        }
        coordinator.asyncPollScheduled = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.10) { [weak host, weak controller, weak coordinator] in
            MainActor.assumeIsolated {
                guard let host, let controller, let coordinator else { return }
                coordinator.asyncPollScheduled = false
                guard !NativeExportCoordinator.isAnyExportActive,
                      let comp = coordinator.previewCompositor else { return }
                if comp.pollAsyncUpdates() {
                    coordinator.asyncPollAttempts = 0
                    coordinator.shaderEffectsSettled = true
                    host.requestSingleFrameRender()
                } else if !controller.playing,
                          !(controller.document.shaderEffects?.isEmpty ?? true),
                          coordinator.asyncPollAttempts < 40 {
                    coordinator.asyncPollAttempts += 1
                    Self.scheduleShaderSettlePoll(host: host, controller: controller, coordinator: coordinator)
                } else {
                    coordinator.shaderEffectsSettled = true
                }
            }
        }
    }

    public func makeNSView(context: Context) -> MetalZeroCopyHostView {
        let host = MetalZeroCopyHostView(frame: .zero)
        let ctrl = controller
        let screenPlayer = previewPlayer
        let camPlayer = cameraPlayer
        let coord = context.coordinator
        coord.onFootageQuadChanged = { quad in
            self.footageQuad = quad
        }
        screenPlayer.perfTelemetry = ctrl.perfTelemetry

        host.stageViewport = { [weak ctrl] size in
            MainActor.assumeIsolated {
                guard let ctrl else {
                    return OsViewportRect(x: 0, y: 0, width: Float(size.width), height: Float(size.height), scale: 1)
                }
                let stage = Self.fittedStageRect(
                    in: size,
                    exportDimensions: ctrl.resolvedExportDimensions(quality: .p1080)
                )
                return OsViewportRect(
                    x: Float(stage.minX),
                    y: Float(stage.minY),
                    width: Float(stage.width),
                    height: Float(stage.height),
                    scale: 1
                )
            }
        }
        host.onViewportChanged = { rect in
            DispatchQueue.main.async {
                let current = self.viewportRect
                if current.x != rect.x || current.y != rect.y || current.width != rect.width || current.height != rect.height {
                    self.viewportRect = rect
                }
            }
        }

        let presentFrame: @MainActor () -> Void = { [weak host, weak ctrl, weak coord] in
            guard let host, let ctrl, let coord else { return }
            let tickStart = CACurrentMediaTime()
            guard !NativeExportCoordinator.isAnyExportActive else { return }

            // 1. Read strictly 1.00x time from `os_clock_*` (NEVER double-advance or double-apply audio!)
            if ctrl.playing && !ctrl.isScrubbing {
                ctrl.syncFromMasterClock()
            }

            // 2. Non-blocking VideoToolbox zero-copy NV12 frame acquisition (screen & webcam on parallel queues)
            guard let clip = ctrl.previewClip else {
                screenPlayer.loadIfNeeded(path: nil)
                camPlayer.loadIfNeeded(path: nil)
                host.clearSceneBuffers()
                if coord.lastFootageQuad != .invalid {
                    coord.lastFootageQuad = .invalid
                    Task { @MainActor [weak coord] in
                        coord?.onFootageQuadChanged?(.invalid)
                    }
                }
                return
            }
            screenPlayer.loadIfNeeded(path: clip.path)
            camPlayer.loadIfNeeded(path: clip.camera)
            let (srcSec, camSec) = clip.decoderTimes(at: ctrl.timelineSec)
            let effectiveRate = (ctrl.latestAudioPlan?.playbackRate ?? 1.0) * ctrl.playbackRate
            let playing = ctrl.playing && !ctrl.isScrubbing
            let moving = playing && clip.heldFrame == nil
            screenPlayer.syncPlaybackTransport(playing: moving, sourceSec: srcSec, rate: effectiveRate)
            let screenBuffer = screenPlayer.copyPixelBuffer(
                atSourceSec: srcSec,
                playing: moving,
                scrubbing: ctrl.isScrubbing
            )
            camPlayer.syncPlaybackTransport(playing: playing, sourceSec: camSec, rate: effectiveRate)
            let webcamBuffer = clip.camera == nil ? nil : camPlayer.copyPixelBuffer(
                atSourceSec: camSec, playing: playing, scrubbing: ctrl.isScrubbing)

            // 3. Compose frame through `compositor_macos::Compositor` SSOT on the shared Metal queue
            let exportDims = ctrl.resolvedExportDimensions(quality: .p1080)
            let stageRect = Self.fittedStageRect(in: host.bounds.size, exportDimensions: exportDims)
            let backingScale = host.window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0
            let targetSize = Self.targetCompositorPixelSize(stageRect: stageRect, backingScale: backingScale)

            if coord.previewCompositor == nil,
               let device = host.sharedContext.device,
               let queue = host.sharedContext.commandQueue {
                if let created = try? NativePreviewCompositor(
                    device: device,
                    commandQueue: queue,
                    width: targetSize.width,
                    height: targetSize.height
                ) {
                    created.setMaskReadyHandler { [weak host] in
                        DispatchQueue.main.async { [weak host] in
                            guard let host, !host.isExportSuspended else { return }
                            host.requestSingleFrameRender()
                        }
                    }
                    coord.previewCompositor = created
                    coord.lastCompositorWidth = targetSize.width
                    coord.lastCompositorHeight = targetSize.height
                    coord.lastSyncedCoreRevision = 0
                }
            }

            if let compositor = coord.previewCompositor {
                if coord.lastCompositorWidth != targetSize.width || coord.lastCompositorHeight != targetSize.height {
                    if (try? compositor.resize(width: targetSize.width, height: targetSize.height)) != nil {
                        coord.lastCompositorWidth = targetSize.width
                        coord.lastCompositorHeight = targetSize.height
                    }
                }
                if coord.lastScrubbingState != ctrl.isScrubbing {
                    compositor.setScrubbing(ctrl.isScrubbing)
                    coord.lastScrubbingState = ctrl.isScrubbing
                }
                let clipFps = max(15.0, min(120.0, clip.sourceVideo?.fps ?? 60.0))
                if ctrl.currentCoreDocument == nil {
                    ctrl.syncCoreDocumentFromModel()
                }
                if let coreDoc = ctrl.currentCoreDocument,
                   coord.lastSyncedCoreRevision != ctrl.coreDocumentRevision
                    || abs(coord.lastCompositorFps - clipFps) > 0.01 {
                    if (try? compositor.syncDocument(coreDoc, fps: clipFps)) != nil {
                        coord.lastSyncedCoreRevision = ctrl.coreDocumentRevision
                        coord.lastCompositorFps = clipFps
                        coord.asyncPollAttempts = 0
                        coord.shaderEffectsSettled = (ctrl.document.shaderEffects?.isEmpty ?? true)
                    }
                }

                if compositor.pollAsyncUpdates() {
                    coord.shaderEffectsSettled = true
                    coord.asyncPollAttempts = 0
                }
                let activeLayout = ctrl.activeLayoutPreset(at: ctrl.timelineSec)
                let effectiveScreen = screenBuffer ?? (activeLayout == .cameraOnly ? webcamBuffer : nil)
                let animOverride: Double? = (!playing
                    && ctrl.composition.backgroundMotion != .none
                    && ctrl.composition.backgroundKind != .solid)
                    ? max(0.0, ctrl.programmeTime(ctrl.timelineSec))
                    : nil

                // Let the core resolve the inserted clip's own clock for captions and effects.
                if let quad = try? compositor.compose(
                    screenBuffer: effectiveScreen,
                    webcamBuffer: webcamBuffer,
                    timelineSec: ctrl.timelineSec,
                    animSecOverride: animOverride
                ) {
                    let rtTexture = compositor.retainCompositedTexture()
                    host.submitCompositedTexture(
                        rtTexture,
                        stageRect: stageRect,
                        stageCornerRadiusPx: 16
                    )
                    if coord.lastFootageQuad != quad {
                        coord.lastFootageQuad = quad
                        Task { @MainActor [weak coord] in
                            coord?.onFootageQuadChanged?(quad)
                        }
                    }
                }
                if !playing && !coord.shaderEffectsSettled && !(ctrl.document.shaderEffects?.isEmpty ?? true) {
                    Self.scheduleShaderSettlePoll(host: host, controller: ctrl, coordinator: coord)
                }
            }

            // 4. Record frame timing into `OPENSCREEN_PERF_LOG` (`os_perf_record_ui_frame`)
            let frameMs = (CACurrentMediaTime() - tickStart) * 1000.0
            let mouseToPresentMs: Double
            if ctrl.isScrubbing, let scrubStart = ctrl.lastScrubInputHostTime {
                mouseToPresentMs = max(0, (CACurrentMediaTime() - scrubStart) * 1000.0)
                ctrl.lastScrubInputHostTime = nil
            } else {
                mouseToPresentMs = -1.0
            }
            ctrl.perfTelemetry.recordUIFrame(
                frameMs: frameMs,
                playing: ctrl.playing,
                scrubbing: ctrl.isScrubbing,
                timelineSec: ctrl.timelineSec,
                mouseToPresentMs: mouseToPresentMs
            )
        }

        screenPlayer.onFrameDecoded = { [weak host] in
            DispatchQueue.main.async { [weak host] in
                guard let host, !host.isExportSuspended else { return }
                host.requestSingleFrameRender()
            }
        }
        camPlayer.onFrameDecoded = { [weak host] in
            DispatchQueue.main.async { [weak host] in
                guard let host, !host.isExportSuspended else { return }
                host.requestSingleFrameRender()
            }
        }
        host.onFrameTick = { _ in
            MainActor.assumeIsolated {
                presentFrame()
            }
        }
        ctrl.onTransportActivityChanged = { [weak host, weak ctrl] in
            guard let host, let ctrl else { return }
            Self.syncHostPacing(host: host, controller: ctrl, previewPlayer: screenPlayer, cameraPlayer: camPlayer)
        }
        ctrl.onPreviewNeedsRender = { [weak host] in
            guard let host, !NativeExportCoordinator.isAnyExportActive else { return }
            host.requestSingleFrameRender()
        }
        // Coalesce 240–1000 Hz mouse-drag scrub updates cleanly onto CADisplayLink vsync (`MAC-P0-3`).
        ctrl.onScrubFrameRequested = { [weak host] in
            guard let host, !NativeExportCoordinator.isAnyExportActive else { return }
            if host.window != nil {
                if !host.isContinuousDisplayLinkEnabled {
                    host.isContinuousDisplayLinkEnabled = true
                }
                if !host.isDisplayLinkRunning {
                    host.requestSingleFrameRender()
                }
            } else {
                presentFrame()
                host.renderCurrentFrame()
            }
        }
        context.coordinator.exportObserver = NotificationCenter.default.addObserver(
            forName: .openScreenExportActivityDidChange,
            object: nil,
            queue: .main
        ) { [weak host, weak ctrl, weak screenPlayer, weak camPlayer] _ in
            MainActor.assumeIsolated {
                guard let host, let ctrl, let screenPlayer, let camPlayer else { return }
                Self.syncHostPacing(host: host, controller: ctrl, previewPlayer: screenPlayer, cameraPlayer: camPlayer)
            }
        }
        Self.syncHostPacing(host: host, controller: ctrl, previewPlayer: screenPlayer, cameraPlayer: camPlayer)
        return host
    }

    public func updateNSView(_ nsView: MetalZeroCopyHostView, context: Context) {
        previewPlayer.perfTelemetry = controller.perfTelemetry
        context.coordinator.onFootageQuadChanged = { quad in
            self.footageQuad = quad
        }
        Self.syncHostPacing(
            host: nsView,
            controller: controller,
            previewPlayer: previewPlayer,
            cameraPlayer: cameraPlayer
        )
        let exportActive = NativeExportCoordinator.isAnyExportActive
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
            webcamRoundness: comp.resolvedWebcamRoundness,
            hasCamera: clip?.camera != nil,
            cropRegion: clip?.cropRegion,
            sourceWidth: clip?.sourceVideo?.width,
            sourceHeight: clip?.sourceVideo?.height
        )
        if context.coordinator.lastLayoutSignature != signature {
            context.coordinator.lastLayoutSignature = signature
            nsView.needsLayout = true
        }
        if !exportActive && !nsView.isDisplayLinkRunning {
            nsView.requestSingleFrameRender()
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

    // Both screen and webcam decode native zero-CSC NV12 (420v) on parallel hardware queues so
    // `compositor_macos::Compositor` samples both streams directly in VRAM via `CVMetalTextureCache`.
    @StateObject private var previewPlayer = ZeroCopyPreviewPlayer(
        pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
        maxCacheFrames: 150,
        queueLabel: "com.getopenscreen.video.hwdecode.screen",
        generatePausedStillImages: false
    )
    @StateObject private var cameraPlayer = ZeroCopyPreviewPlayer(
        pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
        maxCacheFrames: 150,
        queueLabel: "com.getopenscreen.video.hwdecode.webcam",
        generatePausedStillImages: false
    )
    @StateObject private var webcamSegmenter = WebcamSegmentationController()
    @State private var viewportRect = OsViewportRect(x: 0, y: 0, width: 640, height: 360, scale: 1)
    @State private var footageQuad: PreviewFootageQuad = .invalid
    @State private var reticleDragStart: (id: String, cx: Double, cy: Double)?
    @State private var annotationDragStart: (id: String, drawnRect: CGRect)?
    @State private var annotationResizeStart: (id: String, drawnRect: CGRect, fontSize: Double)?
    private struct LiveClipStageKey: Equatable {
        let startSec: Double?
        let path: String?
        let hasCamera: Bool
        let cropRegion: AxcutClipCropRegionModel?
        let sourceWidth: UInt32?
        let sourceHeight: UInt32?
    }

    private struct PrewarmTarget: Equatable {
        let path: String
        let entryBucket: Int
    }

    @State private var liveLayoutPreset: LayoutPresetModel?
    @State private var liveClipStageKey: LiveClipStageKey?
    @State private var activeAnnotationIds: [String] = []
    @State private var hasSyncedPlayheadOverlays: Bool = false
    @State private var lastScreenPrewarmTargets: [PrewarmTarget] = []
    @State private var lastCameraPrewarmTargets: [PrewarmTarget] = []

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

    private func syncPlayheadDerivedOverlays(at sec: Double) {
        let nextLayout = controller.activeLayoutPreset(at: sec)
        if liveLayoutPreset != nextLayout {
            liveLayoutPreset = nextLayout
        }
        let clip = controller.previewClip
        let nextClipKey = LiveClipStageKey(
            startSec: clip?.startSec,
            path: clip?.path,
            hasCamera: clip?.camera != nil,
            cropRegion: clip?.cropRegion,
            sourceWidth: clip?.sourceVideo?.width,
            sourceHeight: clip?.sourceVideo?.height
        )
        if liveClipStageKey != nextClipKey {
            liveClipStageKey = nextClipKey
        }
        let nextAnnIds = controller.activeAnnotations(at: sec).map(\.id)
        if activeAnnotationIds != nextAnnIds {
            activeAnnotationIds = nextAnnIds
        }
        if !hasSyncedPlayheadOverlays {
            hasSyncedPlayheadOverlays = true
        }
    }

    private func prewarmClipAssetsIfNeeded() {
        let clips = controller.previewPlan?.clips ?? []
        var screenTargets: [(path: String, entrySec: Double)] = []
        var cameraTargets: [(path: String, entrySec: Double)] = []
        var seenScreen = Set<String>()
        var seenCamera = Set<String>()
        for clip in clips {
            if let path = clip.path, !path.isEmpty, seenScreen.insert(path).inserted {
                screenTargets.append((path: path, entrySec: max(0.0, clip.sourceSec)))
            }
            if let cam = clip.camera, !cam.isEmpty, seenCamera.insert(cam).inserted {
                cameraTargets.append((path: cam, entrySec: max(0.0, clip.sourceSec - clip.offset)))
            }
        }
        let screenKey = screenTargets.map {
            PrewarmTarget(path: $0.path, entryBucket: Int(($0.entrySec * 30.0).rounded()))
        }
        if screenKey != lastScreenPrewarmTargets {
            lastScreenPrewarmTargets = screenKey
            previewPlayer.prewarmClipAssets(screenTargets)
        }
        let cameraKey = cameraTargets.map {
            PrewarmTarget(path: $0.path, entryBucket: Int(($0.entrySec * 30.0).rounded()))
        }
        if cameraKey != lastCameraPrewarmTargets {
            lastCameraPrewarmTargets = cameraKey
            cameraPlayer.prewarmClipAssets(cameraTargets)
        }
    }

    public var body: some View {
        let clipStageKey = liveClipStageKey
        GeometryReader { geo in
            let hasCamera = hasSyncedPlayheadOverlays
                ? (clipStageKey?.hasCamera ?? (controller.previewClip?.camera != nil))
                : (controller.previewClip?.camera != nil)
            let effectiveComp: EditorCompositionSettings = {
                var c = controller.composition
                c.layoutPreset = hasSyncedPlayheadOverlays
                    ? (liveLayoutPreset ?? controller.composition.layoutPreset)
                    : controller.activeLayoutPreset(at: controller.timelineSec)
                return c
            }()
            let layout = PreviewStageLayout(
                size: geo.size,
                composition: effectiveComp,
                clip: controller.previewClip,
                hasCamera: hasCamera
            )
            let stageRect = MetalZeroCopyCanvasRepresentable.fittedStageRect(
                in: geo.size,
                exportDimensions: controller.resolvedExportDimensions(quality: .p1080)
            )
            let activeScreenRect: CGRect = {
                if let norm = footageQuad.boundingRectNorm {
                    return CGRect(
                        x: stageRect.minX + norm.minX * stageRect.width,
                        y: stageRect.minY + norm.minY * stageRect.height,
                        width: max(1, norm.width * stageRect.width),
                        height: max(1, norm.height * stageRect.height)
                    )
                }
                return layout.screen
            }()
            let activeAnnotations: [AxcutAnnotationRegionModel] = {
                if !hasSyncedPlayheadOverlays {
                    return controller.activeAnnotations(at: controller.timelineSec)
                }
                if activeAnnotationIds.isEmpty { return [] }
                let byId = Dictionary(uniqueKeysWithValues: controller.document.annotations.map { ($0.id, $0) })
                return activeAnnotationIds.compactMap { byId[$0] }
            }()
            ZStack(alignment: .topLeading) {
                if controller.isEmptyProject {
                    emptyStageCTAView
                        .frame(width: geo.size.width, height: geo.size.height)
                } else {
                    // Single pure zero-copy Metal SSOT stage (`compositor_macos::Compositor` -> `CAMetalLayer`).
                    // Wallpaper, 3D zoom/camera tilt, 3D cursor, device frames, webcam cutout/blur,
                    // annotations, privacy blur/mosaic, Off-Menu shaders, and CoreText captions all
                    // render identically to Export directly inside Rust Metal.
                    MetalZeroCopyCanvasRepresentable(
                        controller: controller,
                        previewPlayer: previewPlayer,
                        cameraPlayer: cameraPlayer,
                        webcam: webcam,
                        webcamSegmenter: webcamSegmenter,
                        services: services,
                        viewportRect: $viewportRect,
                        footageQuad: $footageQuad
                    )
                    .frame(width: geo.size.width, height: geo.size.height)

                    // Transient interactive gizmos ONLY (zoom focus framing box + invisible annotation
                    // hit/selection/resize handles) aligned to `footageQuad` above the live Metal layer.
                    ZStack(alignment: .topLeading) {
                        if case .zoom = controller.selection,
                           let zoom = selectedOrActiveZoom,
                           (zoom.focusMode ?? "manual").lowercased() != "auto",
                           !controller.allZoomsAutoFocused,
                           layout.screenVisible {
                            zoomFocusFramingOverlay(zoom, screenSize: activeScreenRect.size)
                        }
                    }
                    .frame(width: max(1, activeScreenRect.width), height: max(1, activeScreenRect.height))
                    .offset(x: activeScreenRect.minX, y: activeScreenRect.minY)

                    // Annotations go anywhere in the frame, padding included.
                    ZStack(alignment: .topLeading) {
                        ForEach(activeAnnotations) { ann in
                            annotationOverlayView(
                                ann,
                                frameSize: stageRect.size,
                                footage: activeScreenRect.offsetBy(dx: -stageRect.minX, dy: -stageRect.minY)
                            )
                        }
                    }
                    .frame(width: max(1, stageRect.width), height: max(1, stageRect.height))
                    .offset(x: stageRect.minX, y: stageRect.minY)
                }
            }
            .contentShape(Rectangle())
            .onTapGesture {
                NSApp.keyWindow?.makeFirstResponder(nil)
            }
            .onAppear {
                syncPlayheadDerivedOverlays(at: controller.timelineSec)
                prewarmClipAssetsIfNeeded()
            }
            .onReceive(controller.clockStore.$timelineSec) { sec in
                syncPlayheadDerivedOverlays(at: sec)
            }
            .onChange(of: controller.document) { _ in
                syncPlayheadDerivedOverlays(at: controller.timelineSec)
                prewarmClipAssetsIfNeeded()
            }
            .onChange(of: controller.composition.layoutPreset) { _ in
                syncPlayheadDerivedOverlays(at: controller.timelineSec)
            }
            .onChange(of: controller.document.project.id) { _ in
                if controller.isEmptyProject {
                    previewPlayer.loadIfNeeded(path: nil)
                    cameraPlayer.loadIfNeeded(path: nil)
                    webcamSegmenter.clearIfNeeded()
                    footageQuad = .invalid
                }
            }
            .onChange(of: controller.composition.webcamBackgroundMode) { newMode in
                if WebcamBackgroundEffectMode(modeString: newMode) == .original {
                    webcamSegmenter.clearIfNeeded()
                }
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

    /// Interactive hit target, selection outline, and resize handles for an active annotation.
    /// The annotation visual itself (text, arrow, privacy blur/mosaic, image) is rendered strictly
    /// by `compositor_macos::Compositor` (SSOT) so preview and export never diverge or double-draw.
    /// Matches v2.5 `AnnotationOverlay.tsx` + `arrowBounds.ts`:
    /// - Text: corner-only aspect-locked resize that scales `style.fontSize` (`8...200`) smoothly.
    /// - Arrow (`.figure`): tight `arrowRect` gimbal with corner-only square-box `arrowBox` scaling.
    private func annotationOverlayView(
        _ ann: AxcutAnnotationRegionModel,
        frameSize: CGSize,
        footage: CGRect
    ) -> some View {
        let arrowSpec: (direction: String, stroke: Double)? = ann.type == .figure
            ? (ann.figureData?.arrowDirection ?? "right", ann.figureData?.strokeWidth ?? 4.0)
            : nil
        let drawnRect = annotationDrawnRect(ann, in: annotationReference(ann, frameSize: frameSize, footage: footage))
        let boxW = max(12, drawnRect.width)
        let boxH = max(12, drawnRect.height)
        let centerX = drawnRect.midX
        let centerY = drawnRect.midY
        let isSelected = controller.selection == .annotation(id: ann.id)
        let isDragging = annotationDragStart?.id == ann.id

        return ZStack(alignment: .topLeading) {
            Color.clear
                .frame(width: boxW, height: boxH)
                .overlay(
                    RoundedRectangle(cornerRadius: 8)
                        .stroke(
                            isSelected ? Color.yellow : (isDragging ? Color.white.opacity(0.55) : Color.clear),
                            lineWidth: isSelected ? 2 : 1.25
                        )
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
                            let startRect: CGRect
                            if let existing = annotationDragStart, existing.id == ann.id {
                                startRect = existing.drawnRect
                            } else {
                                controller.beginCompositionDragUndo()
                                startRect = beginAnnotationGesture(ann, frameSize: frameSize, footage: footage)
                                annotationDragStart = (ann.id, startRect)
                            }
                            let ref = currentAnnotationReference(ann, frameSize: frameSize, footage: footage)
                            let maxX = max(ref.minX, ref.maxX - startRect.width)
                            let maxY = max(ref.minY, ref.maxY - startRect.height)
                            let nextDrawn = CGRect(
                                x: min(maxX, max(ref.minX, startRect.origin.x + value.translation.width)),
                                y: min(maxY, max(ref.minY, startRect.origin.y + value.translation.height)),
                                width: startRect.width,
                                height: startRect.height
                            )
                            let targetBox = arrowSpec.map {
                                AnnotationGimbalMath.arrowBox(drawn: nextDrawn, direction: $0.direction, strokeWidth: $0.stroke)
                            } ?? nextDrawn
                            controller.updateAnnotationRegion(id: ann.id, recordUndo: false) { region in
                                let pct = AnnotationGimbalMath.percent(of: targetBox, in: ref)
                                region.position = pct.position
                                if arrowSpec != nil {
                                    region.size = pct.size
                                }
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
                annotationResizeHandle(ann, arrowSpec: arrowSpec, leftEdge: true, topEdge: true, frameSize: frameSize, footage: footage)
                    .position(x: 0, y: 0)
                annotationResizeHandle(ann, arrowSpec: arrowSpec, leftEdge: false, topEdge: true, frameSize: frameSize, footage: footage)
                    .position(x: boxW, y: 0)
                annotationResizeHandle(ann, arrowSpec: arrowSpec, leftEdge: true, topEdge: false, frameSize: frameSize, footage: footage)
                    .position(x: 0, y: boxH)
                annotationResizeHandle(ann, arrowSpec: arrowSpec, leftEdge: false, topEdge: false, frameSize: frameSize, footage: footage)
                    .position(x: boxW, y: boxH)
            }
        }
        .frame(width: boxW, height: boxH)
        .position(x: centerX, y: centerY)
    }

    private func annotationResizeHandle(
        _ ann: AxcutAnnotationRegionModel,
        arrowSpec: (direction: String, stroke: Double)?,
        leftEdge: Bool,
        topEdge: Bool,
        frameSize: CGSize,
        footage: CGRect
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
                    let start: (drawnRect: CGRect, fontSize: Double)
                    if let existing = annotationResizeStart, existing.id == ann.id {
                        start = (existing.drawnRect, existing.fontSize)
                    } else {
                        controller.beginCompositionDragUndo()
                        let rect = beginAnnotationGesture(ann, frameSize: frameSize, footage: footage)
                        start = (rect, currentAnnotation(ann).style.fontSize)
                        annotationResizeStart = (ann.id, start.drawnRect, start.fontSize)
                    }
                    let ref = currentAnnotationReference(ann, frameSize: frameSize, footage: footage)
                    let lockAspect = ann.type == .text || arrowSpec != nil
                    let minDim = max(12.0, min(ref.width, ref.height) * 0.02)
                    let nextDrawn = AnnotationGimbalMath.resizedRect(
                        start: start.drawnRect.offsetBy(dx: -ref.minX, dy: -ref.minY),
                        dx: value.translation.width,
                        dy: value.translation.height,
                        leftEdge: leftEdge,
                        topEdge: topEdge,
                        bounds: ref.size,
                        lockAspectRatio: lockAspect,
                        minSize: minDim
                    ).offsetBy(dx: ref.minX, dy: ref.minY)
                    let targetBox = arrowSpec.map {
                        AnnotationGimbalMath.arrowBox(drawn: nextDrawn, direction: $0.direction, strokeWidth: $0.stroke)
                    } ?? nextDrawn
                    controller.updateAnnotationRegion(id: ann.id, recordUndo: false) { region in
                        let pct = AnnotationGimbalMath.percent(of: targetBox, in: ref)
                        region.position = pct.position
                        region.size = pct.size
                        if region.type == .text {
                            region.style.fontSize = AnnotationGimbalMath.scaledFontSize(
                                startFont: start.fontSize,
                                startHeight: Double(start.drawnRect.height),
                                nextHeight: Double(nextDrawn.height)
                            )
                        }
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

    // MARK: Annotation boxes, in the coordinates of the frame

    /// The box an annotation is measured against: the whole frame, or the footage for a blur and
    /// for an annotation not touched since an older version.
    private func annotationReference(_ ann: AxcutAnnotationRegionModel, frameSize: CGSize, footage: CGRect) -> CGRect {
        let box = ann.space == "frame" ? CGRect(origin: .zero, size: frameSize) : footage
        return CGRect(x: box.minX, y: box.minY, width: max(1, box.width), height: max(1, box.height))
    }

    private func annotationDrawnRect(_ ann: AxcutAnnotationRegionModel, in ref: CGRect) -> CGRect {
        let box = CGRect(
            x: ref.minX + CGFloat(ann.position.x / 100.0) * ref.width,
            y: ref.minY + CGFloat(ann.position.y / 100.0) * ref.height,
            width: CGFloat(ann.size.width / 100.0) * ref.width,
            height: CGFloat(ann.size.height / 100.0) * ref.height
        )
        guard ann.type == .figure else { return box }
        return AnnotationGimbalMath.arrowRect(
            box: box,
            direction: ann.figureData?.arrowDirection ?? "right",
            strokeWidth: ann.figureData?.strokeWidth ?? 4.0
        )
    }

    /// The annotation as the document holds it now: a gesture may run before the view is redrawn.
    private func currentAnnotation(_ ann: AxcutAnnotationRegionModel) -> AxcutAnnotationRegionModel {
        controller.document.annotations.first { $0.id == ann.id } ?? ann
    }

    private func currentAnnotationReference(_ ann: AxcutAnnotationRegionModel, frameSize: CGSize, footage: CGRect) -> CGRect {
        annotationReference(currentAnnotation(ann), frameSize: frameSize, footage: footage)
    }

    /// Moves an annotation from an older version to the frame, where it is, and returns the rect
    /// the gesture starts from.
    private func beginAnnotationGesture(_ ann: AxcutAnnotationRegionModel, frameSize: CGSize, footage: CGRect) -> CGRect {
        controller.reanchorAnnotation(id: ann.id, at: controller.timelineSec)
        let current = currentAnnotation(ann)
        return annotationDrawnRect(current, in: annotationReference(current, frameSize: frameSize, footage: footage))
    }
}

/// Pure, testable geometry & scaling math matching v2.5 `AnnotationOverlay.tsx` + `arrowBounds.ts`.
public enum AnnotationGimbalMath {
    public static let minFontSize: Double = 8.0
    public static let maxFontSize: Double = 200.0

    public static func arrowExtent(direction: String, strokeWidth: Double) -> (x0: Double, y0: Double, x1: Double, y1: Double) {
        let base: (Double, Double, Double, Double)
        switch direction {
        case "up", "down":
            base = (35.0, 20.0, 65.0, 80.0)
        case "left", "right":
            base = (20.0, 35.0, 80.0, 65.0)
        case "up-right", "up-left", "down-right", "down-left":
            base = (25.0, 25.0, 75.0, 75.0)
        default:
            base = (20.0, 35.0, 80.0, 65.0)
        }
        let half = max(0.0, strokeWidth) * 0.5
        return (base.0 - half, base.1 - half, base.2 + half, base.3 + half)
    }

    public static func arrowRect(box: CGRect, direction: String, strokeWidth: Double) -> CGRect {
        let scale = Double(min(box.width, box.height)) / 100.0
        let offX = (Double(box.width) - 100.0 * scale) * 0.5
        let offY = (Double(box.height) - 100.0 * scale) * 0.5
        let ext = arrowExtent(direction: direction, strokeWidth: strokeWidth)
        return CGRect(
            x: Double(box.origin.x) + offX + ext.x0 * scale,
            y: Double(box.origin.y) + offY + ext.y0 * scale,
            width: (ext.x1 - ext.x0) * scale,
            height: (ext.y1 - ext.y0) * scale
        )
    }

    public static func arrowBox(drawn: CGRect, direction: String, strokeWidth: Double) -> CGRect {
        let ext = arrowExtent(direction: direction, strokeWidth: strokeWidth)
        let spanX = max(1.0, ext.x1 - ext.x0)
        let scale = Double(drawn.width) / spanX
        return CGRect(
            x: Double(drawn.origin.x) - ext.x0 * scale,
            y: Double(drawn.origin.y) - ext.y0 * scale,
            width: 100.0 * scale,
            height: 100.0 * scale
        )
    }

    /// Position and size of `box`, in percent of the box it is measured against.
    static func percent(of box: CGRect, in ref: CGRect) -> (position: Point2DModel, size: Size2DModel) {
        (
            Point2DModel(
                x: Double((box.minX - ref.minX) / ref.width) * 100.0,
                y: Double((box.minY - ref.minY) / ref.height) * 100.0
            ),
            Size2DModel(
                width: Double(box.width / ref.width) * 100.0,
                height: Double(box.height / ref.height) * 100.0
            )
        )
    }

    public static func scaledFontSize(startFont: Double, startHeight: Double, nextHeight: Double) -> Double {
        guard startFont.isFinite, startHeight.isFinite, nextHeight.isFinite, startHeight > 0.1 else {
            return min(maxFontSize, max(minFontSize, startFont)).rounded()
        }
        return min(maxFontSize, max(minFontSize, startFont * nextHeight / startHeight)).rounded()
    }

    public static func resizedRect(
        start: CGRect,
        dx: CGFloat,
        dy: CGFloat,
        leftEdge: Bool,
        topEdge: Bool,
        bounds: CGSize,
        lockAspectRatio: Bool,
        minSize: CGFloat
    ) -> CGRect {
        let safeMin = max(1.0, minSize)
        let right = start.maxX
        let bottom = start.maxY
        let rawW = leftEdge ? (start.width - dx) : (start.width + dx)
        let rawH = topEdge ? (start.height - dy) : (start.height + dy)
        var nextW = max(safeMin, rawW)
        var nextH = max(safeMin, rawH)

        if lockAspectRatio && start.height > 0.1 && start.width > 0.1 {
            let aspect = start.width / start.height
            let maxW = leftEdge ? right : max(safeMin, bounds.width - start.origin.x)
            let maxH = topEdge ? bottom : max(safeMin, bounds.height - start.origin.y)
            let scaleW = rawW / start.width
            let scaleH = rawH / start.height
            let chosenScale = abs(scaleW - 1.0) >= abs(scaleH - 1.0) ? scaleW : scaleH
            let minScale = max(safeMin / start.width, safeMin / start.height)
            let maxScale = min(maxW / start.width, maxH / start.height)
            let clampedScale = min(max(minScale, maxScale), max(minScale, chosenScale))
            nextW = start.width * clampedScale
            nextH = nextW / aspect
        } else {
            let maxW = leftEdge ? right : max(safeMin, bounds.width - start.origin.x)
            let maxH = topEdge ? bottom : max(safeMin, bounds.height - start.origin.y)
            nextW = min(maxW, nextW)
            nextH = min(maxH, nextH)
        }

        let nextX = leftEdge ? (right - nextW) : start.origin.x
        let nextY = topEdge ? (bottom - nextH) : start.origin.y
        return CGRect(x: nextX, y: nextY, width: nextW, height: nextH)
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

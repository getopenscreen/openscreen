import AVFoundation
import CoreMedia
import CoreVideo
import Foundation

/// Pure, deterministic state machine governing video frame scrubbing, latest-wins
/// request coalescing, exact-PTS LRU caching, and stale/out-of-order frame rejection.
///
/// Generic over `Frame` so `ZeroCopyPreviewPlayer` instantiates it with zero-copy
/// `CVPixelBuffer`s while unit tests can drive every concurrency and ordering corner
/// case deterministically without hardware sleeps.
public struct ScrubFrameCoordinator<Frame> {
    public struct CachedEntry {
        public let frame: Frame
        public let actualSec: Double

        public init(frame: Frame, actualSec: Double) {
            self.frame = frame
            self.actualSec = actualSec
        }
    }

    public struct DecodeRequest: Equatable, Sendable {
        public let loadGeneration: UInt64
        public let requestSeq: UInt64
        public let sourceSec: Double
        public let needsStillImage: Bool

        public init(
            loadGeneration: UInt64,
            requestSeq: UInt64,
            sourceSec: Double,
            needsStillImage: Bool
        ) {
            self.loadGeneration = loadGeneration
            self.requestSeq = requestSeq
            self.sourceSec = sourceSec
            self.needsStillImage = needsStillImage
        }
    }

    public struct LookupOutcome {
        public let frame: Frame?
        public let frameSec: Double
        public let cacheHit: Bool
        public let shouldStartWorker: Bool
        public let stillSourceFrame: Frame?

        public init(
            frame: Frame?,
            frameSec: Double,
            cacheHit: Bool,
            shouldStartWorker: Bool,
            stillSourceFrame: Frame? = nil
        ) {
            self.frame = frame
            self.frameSec = frameSec
            self.cacheHit = cacheHit
            self.shouldStartWorker = shouldStartWorker
            self.stillSourceFrame = stillSourceFrame
        }
    }

    public struct CommitOutcome: Equatable, Sendable {
        public let acceptedForDisplay: Bool
        public let shouldPublishPausedStill: Bool
        public let cachedBucket: Int

        public init(
            acceptedForDisplay: Bool,
            shouldPublishPausedStill: Bool,
            cachedBucket: Int
        ) {
            self.acceptedForDisplay = acceptedForDisplay
            self.shouldPublishPausedStill = shouldPublishPausedStill
            self.cachedBucket = cachedBucket
        }
    }

    public let maxCacheFrames: Int
    public private(set) var loadGeneration: UInt64 = 0
    public private(set) var requestSeq: UInt64 = 0
    public private(set) var targetSec: Double = 0
    public private(set) var isScrubbing: Bool = false
    public private(set) var lastModeWasLive: Bool = false
    public private(set) var nominalFrameDurationSec: Double = 1.0 / 30.0
    public private(set) var assetDurationSec: Double = 0

    public private(set) var pendingRequest: DecodeRequest?
    public private(set) var workerScheduled: Bool = false

    private var frameCache: [Int: CachedEntry] = [:]
    private var cacheOrder: [Int] = []

    public private(set) var lastValidFrame: Frame?
    public private(set) var lastValidFrameSec: Double = -1
    public private(set) var lastDisplayedRequestSeq: UInt64 = 0
    public private(set) var lastDecodedSourceSec: Double = -1

    public private(set) var requestedStillBucket: Int?
    public private(set) var publishedStillBucket: Int?
    public private(set) var settleStartedHostTime: Double = 0

    public init(maxCacheFrames: Int = 32) {
        self.maxCacheFrames = max(4, maxCacheFrames)
    }

    public static func bucket(for seconds: Double) -> Int {
        Int((max(0, seconds) * 30.0).rounded())
    }

    public static func clampSourceSec(_ sourceSec: Double, duration: Double) -> Double {
        let nonNegative = max(0, sourceSec.isFinite ? sourceSec : 0)
        guard duration.isFinite, duration > 0 else { return nonNegative }
        // Leave a tiny 5ms epsilon before nominal duration so the final frame is reachable.
        let upper = max(0, duration - 0.005)
        return min(nonNegative, upper)
    }

    public var cachedFrameCount: Int {
        frameCache.count
    }

    public mutating func resetForNewAsset(
        durationSec: Double = 0,
        nominalFrameDurationSec: Double = 1.0 / 30.0
    ) {
        loadGeneration &+= 1
        requestSeq = 0
        targetSec = 0
        isScrubbing = false
        lastModeWasLive = false
        assetDurationSec = durationSec.isFinite && durationSec > 0 ? durationSec : 0
        self.nominalFrameDurationSec = Self.sanitizedFrameDuration(nominalFrameDurationSec)
        pendingRequest = nil
        frameCache.removeAll()
        cacheOrder.removeAll()
        lastValidFrame = nil
        lastValidFrameSec = -1
        lastDisplayedRequestSeq = 0
        lastDecodedSourceSec = -1
        requestedStillBucket = nil
        publishedStillBucket = nil
        settleStartedHostTime = 0
    }

    public mutating func updateAssetMetadata(
        durationSec: Double,
        nominalFrameDurationSec: Double
    ) {
        assetDurationSec = durationSec.isFinite && durationSec > 0 ? durationSec : 0
        self.nominalFrameDurationSec = Self.sanitizedFrameDuration(nominalFrameDurationSec)
    }

    private static func sanitizedFrameDuration(_ raw: Double) -> Double {
        guard raw.isFinite, raw > 0 else { return 1.0 / 30.0 }
        return min(0.1, max(1.0 / 120.0, raw))
    }

    /// Queries the coordinator for a scrub or paused frame without blocking.
    ///
    /// Critical invariants:
    /// 1. Cache hits ALWAYS promote `lastValidFrame`, `lastValidFrameSec`, and
    ///    `lastDisplayedRequestSeq` so a subsequent cache miss never flashes back
    ///    to an older frame from seconds earlier.
    /// 2. Cache hits supersede any unstarted older scrub `pendingRequest`.
    /// 3. Cache misses coalesce latest-wins into `pendingRequest` while holding
    ///    `lastValidFrame` (never flashing black).
    public mutating func requestScrubOrPausedFrame(
        atSourceSec rawSourceSec: Double,
        scrubbing: Bool,
        hostTime: Double
    ) -> LookupOutcome {
        let clampedSec = Self.clampSourceSec(rawSourceSec, duration: assetDurationSec)
        let bucket = Self.bucket(for: clampedSec)
        let wasLive = lastModeWasLive || isScrubbing
        isScrubbing = scrubbing
        lastModeWasLive = scrubbing
        targetSec = clampedSec
        requestSeq &+= 1
        let currentSeq = requestSeq

        let needsStill = !scrubbing && (publishedStillBucket != bucket)
        if scrubbing {
            requestedStillBucket = nil
            settleStartedHostTime = 0
        } else if needsStill {
            if wasLive || settleStartedHostTime <= 0 {
                settleStartedHostTime = hostTime
            }
        }

        let cacheHitTolerance = max(0.055, nominalFrameDurationSec * 1.55)
        if let entry = frameCache[bucket], abs(entry.actualSec - clampedSec) <= cacheHitTolerance {
            lastValidFrame = entry.frame
            lastValidFrameSec = entry.actualSec
            lastDisplayedRequestSeq = currentSeq
            touchCacheBucket(bucket)
            // Cancel any stale unstarted scrub decode now that the cache satisfied the latest target.
            if !needsStill {
                pendingRequest = nil
            }
            var stillFrame: Frame? = nil
            if needsStill && requestedStillBucket != bucket {
                requestedStillBucket = bucket
                stillFrame = entry.frame
            }
            return LookupOutcome(
                frame: entry.frame,
                frameSec: entry.actualSec,
                cacheHit: true,
                shouldStartWorker: false,
                stillSourceFrame: stillFrame
            )
        }

        // If the held frame ALREADY covers this sub-frame timestamp (e.g. 120 Hz scrub
        // within a single 30 fps frame interval), hold it without redundant decoding.
        let sameFrameThreshold = min(0.014, nominalFrameDurationSec * 0.45)
        if let held = lastValidFrame,
           lastValidFrameSec >= 0,
           abs(clampedSec - lastValidFrameSec) <= sameFrameThreshold {
            if !needsStill {
                pendingRequest = nil
                return LookupOutcome(
                    frame: held,
                    frameSec: lastValidFrameSec,
                    cacheHit: true,
                    shouldStartWorker: false,
                    stillSourceFrame: nil
                )
            }
            var stillFrame: Frame? = nil
            if requestedStillBucket != bucket {
                requestedStillBucket = bucket
                stillFrame = held
            }
            return LookupOutcome(
                frame: held,
                frameSec: lastValidFrameSec,
                cacheHit: true,
                shouldStartWorker: false,
                stillSourceFrame: stillFrame
            )
        }

        let shouldScheduleStill = needsStill && requestedStillBucket != bucket
        if shouldScheduleStill {
            requestedStillBucket = bucket
        }

        let shouldStart = enqueueLatestLocked(
            sourceSec: clampedSec,
            needsStillImage: shouldScheduleStill || (pendingRequest?.needsStillImage == true && !scrubbing)
        )
        return LookupOutcome(
            frame: lastValidFrame,
            frameSec: lastValidFrameSec,
            cacheHit: false,
            shouldStartWorker: shouldStart,
            stillSourceFrame: nil
        )
    }

    public mutating func enqueueWarmDecode(sourceSec: Double, needsStillImage: Bool) -> Bool {
        let clampedSec = Self.clampSourceSec(sourceSec, duration: assetDurationSec)
        requestSeq &+= 1
        targetSec = clampedSec
        return enqueueLatestLocked(sourceSec: clampedSec, needsStillImage: needsStillImage)
    }

    public mutating func makeDirectDecodeRequest(
        sourceSec: Double,
        needsStillImage: Bool
    ) -> DecodeRequest {
        let clampedSec = Self.clampSourceSec(sourceSec, duration: assetDurationSec)
        requestSeq &+= 1
        targetSec = clampedSec
        return DecodeRequest(
            loadGeneration: loadGeneration,
            requestSeq: requestSeq,
            sourceSec: clampedSec,
            needsStillImage: needsStillImage
        )
    }

    private mutating func enqueueLatestLocked(sourceSec: Double, needsStillImage: Bool) -> Bool {
        pendingRequest = DecodeRequest(
            loadGeneration: loadGeneration,
            requestSeq: requestSeq,
            sourceSec: sourceSec,
            needsStillImage: needsStillImage
        )
        if workerScheduled {
            return false
        }
        workerScheduled = true
        return true
    }

    /// Pops the latest coalesced decode request for the background worker.
    public mutating func popNextRequest() -> DecodeRequest? {
        guard let req = pendingRequest else {
            workerScheduled = false
            return nil
        }
        pendingRequest = nil
        return req
    }

    /// Commits a decoded frame from the background worker, strictly guarding against
    /// clip changes, stale out-of-order completions, and backward jumps away from the
    /// active scrub target.
    public mutating func commitDecodedFrame(
        _ frame: Frame,
        actualSec rawActualSec: Double,
        for request: DecodeRequest
    ) -> CommitOutcome {
        let actualSec = Self.clampSourceSec(rawActualSec, duration: assetDurationSec)
        let actualBucket = Self.bucket(for: actualSec)
        guard request.loadGeneration == loadGeneration else {
            return CommitOutcome(
                acceptedForDisplay: false,
                shouldPublishPausedStill: false,
                cachedBucket: actualBucket
            )
        }

        // Always cache under the frame's TRUE presentation bucket.
        insertCache(frame: frame, actualSec: actualSec, bucket: actualBucket)

        // Only alias under the requested bucket when actualSec truly covers the requested time.
        let reqBucket = Self.bucket(for: request.sourceSec)
        let aliasTolerance = max(0.04, nominalFrameDurationSec * 1.15)
        if reqBucket != actualBucket && abs(actualSec - request.sourceSec) <= aliasTolerance {
            insertCache(frame: frame, actualSec: actualSec, bucket: reqBucket)
        }

        let accept: Bool
        if lastValidFrame == nil || lastValidFrameSec < 0 {
            accept = true
        } else if request.requestSeq < lastDisplayedRequestSeq {
            // A newer cache hit or newer decode is already displayed: NEVER jump backward.
            accept = false
        } else if pendingRequest == nil {
            // No newer scrub target is waiting: this is the latest settled target.
            accept = true
        } else {
            // Active continuous scrubbing: accept ONLY if this frame moves closer to (or lands on)
            // the user's current playhead target, preventing backward flashes on rapid reversal.
            let newDist = abs(actualSec - targetSec)
            let curDist = abs(lastValidFrameSec - targetSec)
            accept = newDist <= curDist + 0.004
        }

        if accept {
            lastValidFrame = frame
            lastValidFrameSec = actualSec
            lastDisplayedRequestSeq = max(lastDisplayedRequestSeq, request.requestSeq)
            lastDecodedSourceSec = actualSec
        }

        let publishStill = accept
            && !isScrubbing
            && pendingRequest == nil
            && (request.needsStillImage || publishedStillBucket != Self.bucket(for: targetSec))
        return CommitOutcome(
            acceptedForDisplay: accept,
            shouldPublishPausedStill: publishStill,
            cachedBucket: actualBucket
        )
    }

    /// Commits a hardware-decoded live playback frame from `AVPlayerItemVideoOutput`.
    /// Rejects frames whose actual `itemTimeForDisplay` is severely drifted (e.g. stale
    /// pre-seek buffers) so `frameCache` is never poisoned with wrong-timestamp frames.
    @discardableResult
    public mutating func acceptPlaybackFrame(
        _ frame: Frame,
        actualSec rawActualSec: Double,
        expectedSec rawExpectedSec: Double,
        seekInFlight: Bool
    ) -> Bool {
        let actualSec = Self.clampSourceSec(rawActualSec, duration: assetDurationSec)
        let expectedSec = Self.clampSourceSec(rawExpectedSec, duration: assetDurationSec)
        let drift = abs(actualSec - expectedSec)
        if seekInFlight && drift > 0.25 {
            return false
        }
        if drift > 0.45 {
            return false
        }
        isScrubbing = false
        lastModeWasLive = true
        requestedStillBucket = nil
        settleStartedHostTime = 0
        requestSeq &+= 1
        targetSec = actualSec
        lastValidFrame = frame
        lastValidFrameSec = actualSec
        lastDisplayedRequestSeq = requestSeq
        lastDecodedSourceSec = actualSec
        let actualBucket = Self.bucket(for: actualSec)
        insertCache(frame: frame, actualSec: actualSec, bucket: actualBucket)
        return true
    }

    public mutating func markPausedStillPublished(forTargetSec sourceSec: Double, loadGeneration gen: UInt64) -> Bool {
        guard gen == loadGeneration else { return false }
        let clamped = Self.clampSourceSec(sourceSec, duration: assetDurationSec)
        publishedStillBucket = Self.bucket(for: clamped)
        settleStartedHostTime = 0
        return true
    }

    public mutating func clearSettleIfIdle(loadGeneration gen: UInt64) {
        guard gen == loadGeneration, pendingRequest == nil else { return }
        settleStartedHostTime = 0
        lastModeWasLive = false
    }

    /// Returns `true` during the brief handoff window right after scrubbing/playback stops
    /// while the paused SwiftUI `NSImage` catches up to `targetSec`, so Metal holds the
    /// settled frame on screen instead of flashing back to a stale pre-scrub image.
    public func isSettlingPausedStill(targetSec rawTargetSec: Double, hostTime: Double) -> Bool {
        guard lastValidFrame != nil else { return false }
        let clamped = Self.clampSourceSec(rawTargetSec, duration: assetDurationSec)
        let targetBucket = Self.bucket(for: clamped)
        guard publishedStillBucket != targetBucket else { return false }
        if lastModeWasLive || isScrubbing {
            return true
        }
        guard settleStartedHostTime > 0 else { return false }
        // Bounded safety timeout (0.45s) so static stage can never be blocked indefinitely.
        return (hostTime - settleStartedHostTime) <= 0.45
    }

    private mutating func insertCache(frame: Frame, actualSec: Double, bucket: Int) {
        if frameCache[bucket] == nil {
            cacheOrder.append(bucket)
            if cacheOrder.count > maxCacheFrames {
                let evicted = cacheOrder.removeFirst()
                frameCache.removeValue(forKey: evicted)
            }
        } else {
            touchCacheBucket(bucket)
        }
        frameCache[bucket] = CachedEntry(frame: frame, actualSec: actualSec)
    }

    private mutating func touchCacheBucket(_ bucket: Int) {
        if let idx = cacheOrder.firstIndex(of: bucket) {
            cacheOrder.remove(at: idx)
            cacheOrder.append(bucket)
        }
    }
}

extension ScrubFrameCoordinator.CachedEntry: Sendable where Frame: Sendable {}
extension ScrubFrameCoordinator.LookupOutcome: Sendable where Frame: Sendable {}
extension ScrubFrameCoordinator: Sendable where Frame: Sendable {}

/// Pure, deterministic staleness and deduplication gate for `WebcamSegmentationController`
/// during rapid timeline scrubbing:
/// - Deduplicates identical held `CVPixelBuffer` submissions even while `sourceSec` changes.
/// - Rejects stale ONNX masks whose frame timestamp would jump backward away from the
///   user's current scrub target when a newer frame is already queued.
public struct WebcamMaskScrubGate: Sendable {
    public private(set) var latestPath: String = ""
    public private(set) var latestTargetSec: Double = 0
    public private(set) var lastSubmittedPath: String = ""
    public private(set) var lastSubmittedBufferToken: UInt = 0
    public private(set) var lastPublishedPath: String = ""
    public private(set) var lastPublishedSec: Double = -1

    public init() {}

    public mutating func reset() {
        latestPath = ""
        latestTargetSec = 0
        lastSubmittedPath = ""
        lastSubmittedBufferToken = 0
        lastPublishedPath = ""
        lastPublishedSec = -1
    }

    /// Returns `false` if the exact same pixel buffer was already submitted for this path
    /// (avoiding wasted ONNX inference while a scrub decode is in flight and holding a frame).
    public mutating func shouldSubmit(
        path: String,
        sourceSec: Double,
        bufferToken: UInt,
        producePausedImage: Bool,
        hasPausedCutoutForToken: Bool
    ) -> Bool {
        latestPath = path
        latestTargetSec = sourceSec
        if path == lastSubmittedPath
            && bufferToken == lastSubmittedBufferToken
            && (!producePausedImage || hasPausedCutoutForToken) {
            return false
        }
        lastSubmittedPath = path
        lastSubmittedBufferToken = bufferToken
        return true
    }

    /// Returns `true` if a finished ONNX mask should be uploaded to Metal.
    public mutating func shouldPublishMask(
        path: String,
        sourceSec: Double,
        hasNewerPendingJob: Bool
    ) -> Bool {
        guard path == latestPath else { return false }
        if hasNewerPendingJob, lastPublishedPath == path, lastPublishedSec >= 0 {
            let newDist = abs(sourceSec - latestTargetSec)
            let curDist = abs(lastPublishedSec - latestTargetSec)
            if newDist > curDist + 0.004 {
                return false
            }
        }
        lastPublishedPath = path
        lastPublishedSec = sourceSec
        return true
    }
}

/// Zero-copy VideoToolbox `AVAssetReader` scrub decoder.
///
/// Accessed exclusively on `ZeroCopyPreviewPlayer.decodeQueue`.
/// - Outputs IOSurface-backed, Metal-compatible `kCVPixelFormatType_32BGRA` `CVPixelBuffer`s
///   directly from VideoToolbox hardware decode (**ZERO `CGImage` roundtrip, ZERO CPU copy!**).
/// - Maintains a 1-frame lookahead (`current`, `next`) so every target timestamp `t` in
///   `[current.pts, next.pts)` resolves with exact frame-interval accuracy on both CFR and
///   VFR / OBS `.mp4` streams, with < 1ms incremental forward stepping inside the open reader.
/// - Recreates the reader cleanly on backward scrub or long forward jumps (> 0.75s) and
///   automatically rotates the reader after `maxSamplesPerSession` reads to avoid VideoToolbox
///   `CVPixelBufferPool` pressure.
internal final class ZeroCopyAssetReaderSession {
    struct DecodedSample {
        let buffer: CVPixelBuffer
        let ptsSec: Double
    }

    let path: String
    private let asset: AVURLAsset
    private let track: AVAssetTrack
    let frameDurationSec: Double

    private var reader: AVAssetReader?
    private var output: AVAssetReaderTrackOutput?
    private var currentSample: DecodedSample?
    private var nextSample: DecodedSample?
    private var reachedEOF: Bool = false
    private var samplesReadFromCurrentReader: Int = 0
    private let maxSamplesPerSession = 96
    private let maxForwardReuseGapSec = 0.75

    init(path: String, asset: AVURLAsset, track: AVAssetTrack, frameDurationSec: Double) {
        self.path = path
        self.asset = asset
        self.track = track
        self.frameDurationSec = min(0.1, max(1.0 / 120.0, frameDurationSec))
    }

    deinit {
        cancel()
    }

    func cancel() {
        reader?.cancelReading()
        reader = nil
        output = nil
        currentSample = nil
        nextSample = nil
        reachedEOF = false
        samplesReadFromCurrentReader = 0
    }

    /// Decodes the exact hardware `CVPixelBuffer` covering `targetSec` with zero CPU copy.
    func decodeFrame(at targetSec: Double) -> DecodedSample? {
        let target = max(0, targetSec.isFinite ? targetSec : 0)

        // Fast-path 1: target is ALREADY inside the held [current.pts, next.pts) interval (0ms).
        if let cur = currentSample {
            if let nxt = nextSample {
                if target >= cur.ptsSec - 0.004 && target < nxt.ptsSec - 0.002 {
                    return cur
                }
            } else if reachedEOF && target >= cur.ptsSec - 0.004 {
                return cur
            }
        }

        // Fast-path 2: incremental forward step within the active AVAssetReader (< 1-3ms).
        if let cur = currentSample,
           reader?.status == .reading,
           samplesReadFromCurrentReader < maxSamplesPerSession,
           target >= cur.ptsSec - 0.004,
           (target - cur.ptsSec) <= maxForwardReuseGapSec {
            if let stepped = advanceCurrentReader(to: target) {
                return stepped
            }
        }

        // Random seek / backward scrub / reader rotation: open a fresh hardware reader.
        let standardLeadIn = max(0.0, target - max(0.15, frameDurationSec * 4.0))
        if let sample = openAndSeek(leadInSec: standardLeadIn, targetSec: target, allowOvershootFallback: standardLeadIn <= 0.001) {
            return sample
        }

        // VFR gap or EOF tail fallback: widen lead-in to capture held VFR/tail frames.
        if standardLeadIn > 0.001 {
            let wideLeadIn = max(0.0, target - 2.0)
            if let sample = openAndSeek(leadInSec: wideLeadIn, targetSec: target, allowOvershootFallback: wideLeadIn <= 0.001) {
                return sample
            }
            if wideLeadIn > 0.001 {
                return openAndSeek(leadInSec: 0.0, targetSec: target, allowOvershootFallback: true)
            }
        }

        return currentSample
    }

    private func openAndSeek(
        leadInSec: Double,
        targetSec: Double,
        allowOvershootFallback: Bool
    ) -> DecodedSample? {
        cancel()
        guard let newReader = try? AVAssetReader(asset: asset) else { return nil }
        let outputSettings: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferMetalCompatibilityKey as String: true,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:] as [String: Any],
        ]
        let newOutput = AVAssetReaderTrackOutput(track: track, outputSettings: outputSettings)
        newOutput.alwaysCopiesSampleData = false
        guard newReader.canAdd(newOutput) else { return nil }
        newReader.add(newOutput)
        newReader.timeRange = CMTimeRange(
            start: CMTime(seconds: max(0, leadInSec), preferredTimescale: 600),
            duration: .positiveInfinity
        )
        guard newReader.startReading() else { return nil }

        reader = newReader
        output = newOutput
        samplesReadFromCurrentReader = 0
        reachedEOF = false

        guard let first = readNextSample() else {
            return nil
        }

        // If the very first sample already overshoots targetSec and we can search earlier,
        // let the caller widen the lead-in (handles long VFR static gaps accurately).
        if first.ptsSec > targetSec + 0.004 && !allowOvershootFallback {
            cancel()
            return nil
        }

        currentSample = first
        nextSample = readNextSample()
        if nextSample == nil {
            reachedEOF = true
        }
        return advanceCurrentReader(to: targetSec)
    }

    private func advanceCurrentReader(to targetSec: Double) -> DecodedSample? {
        while let nxt = nextSample, nxt.ptsSec <= targetSec + 0.002 {
            currentSample = nxt
            nextSample = readNextSample()
            if nextSample == nil {
                reachedEOF = true
                break
            }
        }
        return currentSample
    }

    private func readNextSample() -> DecodedSample? {
        guard let output else { return nil }
        while let sampleBuffer = output.copyNextSampleBuffer() {
            samplesReadFromCurrentReader += 1
            let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
            guard pts.isValid, pts.isNumeric else { continue }
            guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { continue }
            let ptsSec = CMTimeGetSeconds(pts)
            guard ptsSec.isFinite else { continue }
            return DecodedSample(buffer: pixelBuffer, ptsSec: max(0, ptsSec))
        }
        return nil
    }
}

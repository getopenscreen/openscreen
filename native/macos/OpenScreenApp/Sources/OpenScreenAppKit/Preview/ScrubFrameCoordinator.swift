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

    public struct CacheSnapshot {
        public let entries: [(bucket: Int, entry: CachedEntry)]
        public let order: [Int]
        public let assetDurationSec: Double
        public let nominalFrameDurationSec: Double

        public init(
            entries: [(bucket: Int, entry: CachedEntry)],
            order: [Int],
            assetDurationSec: Double,
            nominalFrameDurationSec: Double
        ) {
            self.entries = entries
            self.order = order
            self.assetDurationSec = assetDurationSec
            self.nominalFrameDurationSec = nominalFrameDurationSec
        }

        public var frameCount: Int {
            order.count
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

    public init(maxCacheFrames: Int = 150) {
        self.maxCacheFrames = max(4, maxCacheFrames)
    }

    public static func bucket(for seconds: Double) -> Int {
        Int((max(0, seconds) * 30.0).rounded())
    }

    /// Native PTS frame index using the clip's nominal frame duration (no 30 Hz aliasing on 60–120 fps clips).
    public func frameIndex(for seconds: Double) -> Int {
        let fps = 1.0 / Self.sanitizedFrameDuration(nominalFrameDurationSec)
        return Int((max(0, seconds) * fps).rounded())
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

    /// Transitions the coordinator to another clip/asset.
    ///
    /// When `preserveLastDisplayFrame` is `true`, `lastValidFrame` is retained as a
    /// non-cache-hit display fallback so scrubbing across clip boundaries never flashes
    /// a black frame. `lastValidFrameSec` is reset to `-1` so the incoming asset's
    /// first decoded frame is always accepted immediately and the old frame is never
    /// mistakenly treated as a cache hit for the new clip.
    public mutating func switchAsset(
        preserveLastDisplayFrame: Bool = true,
        durationSec: Double = 0,
        nominalFrameDurationSec: Double = 1.0 / 30.0
    ) {
        let held = preserveLastDisplayFrame ? lastValidFrame : nil
        resetForNewAsset(
            durationSec: durationSec,
            nominalFrameDurationSec: nominalFrameDurationSec
        )
        if let held {
            lastValidFrame = held
            lastValidFrameSec = -1
        }
    }

    /// Captures up to `maxFrames` most-recently-used cached entries and metadata for
    /// instant clip-switch restoration (`Clip A -> Clip B -> Clip A`).
    public func saveCacheSnapshot(maxFrames: Int = 48) -> CacheSnapshot {
        let limit = max(0, maxFrames)
        let keptOrder = limit == 0 ? [] : Array(cacheOrder.suffix(limit))
        var entries: [(bucket: Int, entry: CachedEntry)] = []
        entries.reserveCapacity(keptOrder.count)
        for bucket in keptOrder {
            if let entry = frameCache[bucket] {
                entries.append((bucket: bucket, entry: entry))
            }
        }
        return CacheSnapshot(
            entries: entries,
            order: entries.map(\.bucket),
            assetDurationSec: assetDurationSec,
            nominalFrameDurationSec: nominalFrameDurationSec
        )
    }

    /// Restores a previously captured cache snapshot into the active coordinator
    /// without altering the held `lastValidFrame` fallback until a lookup hits.
    public mutating func restoreCacheSnapshot(_ snapshot: CacheSnapshot) {
        if snapshot.assetDurationSec.isFinite && snapshot.assetDurationSec > 0 {
            assetDurationSec = snapshot.assetDurationSec
        }
        nominalFrameDurationSec = Self.sanitizedFrameDuration(snapshot.nominalFrameDurationSec)
        frameCache.removeAll(keepingCapacity: true)
        cacheOrder.removeAll(keepingCapacity: true)
        var byBucket: [Int: CachedEntry] = [:]
        byBucket.reserveCapacity(snapshot.entries.count)
        for item in snapshot.entries {
            byBucket[item.bucket] = item.entry
        }
        for bucket in snapshot.order.suffix(maxCacheFrames) {
            if let entry = byBucket[bucket], frameCache[bucket] == nil {
                frameCache[bucket] = entry
                cacheOrder.append(bucket)
            }
        }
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
        let bucket = frameIndex(for: clampedSec)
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

        if let (hitBucket, entry) = lookupCachedEntry(near: clampedSec, preferredBucket: bucket) {
            lastValidFrame = entry.frame
            lastValidFrameSec = entry.actualSec
            lastDisplayedRequestSeq = currentSeq
            touchCacheBucket(hitBucket)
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

    /// Re-arms the background worker if a request is already waiting (e.g. deferred
    /// until asset metadata loaded) and no worker is currently scheduled.
    public mutating func resumePendingIfNeeded() -> Bool {
        guard pendingRequest != nil, !workerScheduled else { return false }
        workerScheduled = true
        return true
    }

    /// Pops the latest coalesced decode request for the background worker.
    ///
    /// When asset metadata has not loaded yet (`assetDurationSec <= 0`), the pending
    /// request is intentionally preserved and `workerScheduled` is cleared so the
    /// metadata loader immediately re-drains it once the video track is ready.
    public mutating func popNextRequest() -> DecodeRequest? {
        guard let req = pendingRequest else {
            workerScheduled = false
            return nil
        }
        guard assetDurationSec > 0 else {
            workerScheduled = false
            return nil
        }
        pendingRequest = nil
        return req
    }

    /// Inserts intermediate decoded GOP frames into the LRU cache without altering
    /// `lastValidFrame` or display state, turning O(G^2) backward scrubs into O(1) cache hits.
    public mutating func cacheIntermediateFrames(
        _ samples: [(frame: Frame, actualSec: Double)],
        loadGeneration gen: UInt64
    ) {
        guard gen == loadGeneration, !samples.isEmpty else { return }
        for sample in samples {
            let clamped = Self.clampSourceSec(sample.actualSec, duration: assetDurationSec)
            let key = frameIndex(for: clamped)
            insertCache(frame: sample.frame, actualSec: clamped, bucket: key)
        }
    }

    /// Direct non-mutating/LRU-promoting cache lookup for synchronous benchmark & scrub paths.
    public mutating func lookupCachedFrame(atSourceSec rawSourceSec: Double) -> CachedEntry? {
        let clampedSec = Self.clampSourceSec(rawSourceSec, duration: assetDurationSec)
        let bucket = frameIndex(for: clampedSec)
        guard let (hitBucket, entry) = lookupCachedEntry(near: clampedSec, preferredBucket: bucket) else {
            return nil
        }
        touchCacheBucket(hitBucket)
        lastValidFrame = entry.frame
        lastValidFrameSec = entry.actualSec
        requestSeq &+= 1
        lastDisplayedRequestSeq = requestSeq
        targetSec = clampedSec
        return entry
    }

    private func lookupCachedEntry(near clampedSec: Double, preferredBucket: Int) -> (Int, CachedEntry)? {
        let exactTolerance = max(0.055, nominalFrameDurationSec * 1.55)
        if let entry = frameCache[preferredBucket], abs(entry.actualSec - clampedSec) <= exactTolerance {
            return (preferredBucket, entry)
        }
        // Adjacent frame-index check handles minor PTS / 600-timescale rounding without aliasing distinct frames.
        let neighborTolerance = nominalFrameDurationSec * 0.65
        var best: (Int, CachedEntry, Double)? = nil
        for candidate in [preferredBucket - 1, preferredBucket + 1] where candidate >= 0 {
            if let entry = frameCache[candidate] {
                let dist = abs(entry.actualSec - clampedSec)
                if dist <= neighborTolerance {
                    if best == nil || dist < best!.2 {
                        best = (candidate, entry, dist)
                    }
                }
            }
        }
        if let best {
            return (best.0, best.1)
        }
        return nil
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
        let actualBucket = frameIndex(for: actualSec)
        guard request.loadGeneration == loadGeneration else {
            return CommitOutcome(
                acceptedForDisplay: false,
                shouldPublishPausedStill: false,
                cachedBucket: actualBucket
            )
        }

        // Always cache under the frame's TRUE native PTS frame index.
        insertCache(frame: frame, actualSec: actualSec, bucket: actualBucket)

        // Only alias under the requested index when actualSec truly covers the requested time.
        let reqBucket = frameIndex(for: request.sourceSec)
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
            && (request.needsStillImage || publishedStillBucket != frameIndex(for: targetSec))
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
        let actualBucket = frameIndex(for: actualSec)
        insertCache(frame: frame, actualSec: actualSec, bucket: actualBucket)
        return true
    }

    public mutating func markPausedStillPublished(forTargetSec sourceSec: Double, loadGeneration gen: UInt64) -> Bool {
        guard gen == loadGeneration else { return false }
        let clamped = Self.clampSourceSec(sourceSec, duration: assetDurationSec)
        publishedStillBucket = frameIndex(for: clamped)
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
        let targetBucket = frameIndex(for: clamped)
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
extension ScrubFrameCoordinator.CacheSnapshot: Sendable where Frame: Sendable {}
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
/// Accessed exclusively on a player's dedicated serial `decodeQueue`.
/// - Outputs IOSurface-backed, Metal-compatible `CVPixelBuffer`s directly from VideoToolbox
///   hardware decode (`kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange` for zero-CSC screen
///   scrubbing or `kCVPixelFormatType_32BGRA` for ONNX-compatible webcam scrubbing — ZERO CPU copy!).
/// - Maintains a 1-frame lookahead (`current`, `next`) so every target timestamp `t` in
///   `[current.pts, next.pts)` resolves with exact frame-interval accuracy on both CFR and
///   VFR / OBS `.mp4` streams, with < 1ms incremental forward stepping inside the open reader.
/// - Collects EVERY intermediate decoded `CVPixelBuffer` across GOP sweeps and forward steps so
///   backward scrubbing across a 1–2s GOP hits the LRU cache in < 1ms (`O(G)` instead of `O(G^2)`!).
internal final class ZeroCopyAssetReaderSession {
    struct DecodedSample {
        let buffer: CVPixelBuffer
        let ptsSec: Double
    }

    struct DecodeBatch {
        let target: DecodedSample
        let intermediates: [DecodedSample]
    }

    let path: String
    let pixelFormat: OSType
    private let asset: AVURLAsset
    private let track: AVAssetTrack
    let frameDurationSec: Double

    private var reader: AVAssetReader?
    private var output: AVAssetReaderTrackOutput?
    private var currentSample: DecodedSample?
    private var nextSample: DecodedSample?
    private var lastRequestedTargetSec: Double?
    private var reachedEOF: Bool = false
    private var samplesReadFromCurrentReader: Int = 0
    private(set) var readerOpenCount: Int = 0
    private let maxSamplesPerSession = 720
    private let maxForwardReuseGapSec = 1.5
    private let maxCollectedIntermediates = 140

    init(
        path: String,
        asset: AVURLAsset,
        track: AVAssetTrack,
        frameDurationSec: Double,
        pixelFormat: OSType = kCVPixelFormatType_32BGRA
    ) {
        self.path = path
        self.asset = asset
        self.track = track
        self.frameDurationSec = min(0.1, max(1.0 / 120.0, frameDurationSec))
        self.pixelFormat = pixelFormat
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
        decodeFrameCollectingIntermediates(at: targetSec)?.target
    }

    /// Decodes `targetSec` and returns every intermediate decoded `CVPixelBuffer` encountered
    /// during forward stepping or backward GOP sweep so callers populate the LRU cache cleanly.
    func decodeFrameCollectingIntermediates(at targetSec: Double) -> DecodeBatch? {
        let target = max(0, targetSec.isFinite ? targetSec : 0)
        let isBackwardSeek = (lastRequestedTargetSec.map { target < $0 - 0.004 } ?? false)
            || (currentSample.map { target < $0.ptsSec - 0.004 } ?? false)
        lastRequestedTargetSec = target

        // Fast-path 1: target is ALREADY inside the held [current.pts, next.pts) interval (0ms).
        if let cur = currentSample {
            if let nxt = nextSample {
                if target >= cur.ptsSec - 0.004 && target < nxt.ptsSec - 0.002 {
                    return DecodeBatch(target: cur, intermediates: [])
                }
            } else if reachedEOF && target >= cur.ptsSec - 0.004 {
                return DecodeBatch(target: cur, intermediates: [])
            }
        }

        var intermediates: [DecodedSample] = []

        // Fast-path 2: incremental forward step within the active AVAssetReader (< 1-3ms).
        if let cur = currentSample,
           reader?.status == .reading,
           samplesReadFromCurrentReader < maxSamplesPerSession,
           target >= cur.ptsSec - 0.004,
           (target - cur.ptsSec) <= maxForwardReuseGapSec {
            if let stepped = advanceCurrentReader(to: target, collectingInto: &intermediates) {
                if let nxt = nextSample {
                    appendIntermediate(nxt, into: &intermediates)
                }
                return DecodeBatch(target: stepped, intermediates: intermediates)
            }
        }

        // Random seek / backward GOP sweep / reader rotation: open a fresh hardware reader.
        // On backward scrub, widen lead-in to sweep up to a full 2s GOP (~60-120 frames) ONCE
        // so all preceding frames land in the LRU cache for <1ms backward scrub hits!
        let gopSweepLeadInSec = isBackwardSeek
            ? min(2.0, max(1.0, frameDurationSec * 120.0))
            : max(0.20, frameDurationSec * 6.0)
        let standardLeadIn = max(0.0, target - gopSweepLeadInSec)
        if let sample = openAndSeek(
            leadInSec: standardLeadIn,
            targetSec: target,
            allowOvershootFallback: standardLeadIn <= 0.001,
            collectingInto: &intermediates
        ) {
            return DecodeBatch(target: sample, intermediates: intermediates)
        }

        // VFR gap or EOF tail fallback: widen lead-in to capture held VFR/tail frames.
        if standardLeadIn > 0.001 {
            intermediates.removeAll(keepingCapacity: true)
            let wideLeadIn = max(0.0, target - 2.5)
            if let sample = openAndSeek(
                leadInSec: wideLeadIn,
                targetSec: target,
                allowOvershootFallback: wideLeadIn <= 0.001,
                collectingInto: &intermediates
            ) {
                return DecodeBatch(target: sample, intermediates: intermediates)
            }
            if wideLeadIn > 0.001 {
                intermediates.removeAll(keepingCapacity: true)
                if let sample = openAndSeek(
                    leadInSec: 0.0,
                    targetSec: target,
                    allowOvershootFallback: true,
                    collectingInto: &intermediates
                ) {
                    return DecodeBatch(target: sample, intermediates: intermediates)
                }
            }
        }

        if let cur = currentSample {
            return DecodeBatch(target: cur, intermediates: intermediates)
        }
        return nil
    }

    private func openAndSeek(
        leadInSec: Double,
        targetSec: Double,
        allowOvershootFallback: Bool,
        collectingInto intermediates: inout [DecodedSample]
    ) -> DecodedSample? {
        cancel()
        guard let newReader = try? AVAssetReader(asset: asset) else { return nil }
        let outputSettings: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: pixelFormat,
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
        readerOpenCount += 1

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
        let targetSample = advanceCurrentReader(to: targetSec, collectingInto: &intermediates)
        if let nxt = nextSample {
            appendIntermediate(nxt, into: &intermediates)
        }
        return targetSample
    }

    private func advanceCurrentReader(
        to targetSec: Double,
        collectingInto intermediates: inout [DecodedSample]
    ) -> DecodedSample? {
        while let nxt = nextSample, nxt.ptsSec <= targetSec + 0.002 {
            if let prev = currentSample {
                appendIntermediate(prev, into: &intermediates)
            }
            currentSample = nxt
            nextSample = readNextSample()
            if nextSample == nil {
                reachedEOF = true
                break
            }
        }
        return currentSample
    }

    private func appendIntermediate(_ sample: DecodedSample, into intermediates: inout [DecodedSample]) {
        if intermediates.count >= maxCollectedIntermediates {
            intermediates.removeFirst()
        }
        intermediates.append(sample)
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

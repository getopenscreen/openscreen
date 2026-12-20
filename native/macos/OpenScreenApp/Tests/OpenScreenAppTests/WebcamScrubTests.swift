import AVFoundation
import CoreMedia
import CoreVideo
import Foundation
import Metal
import OpenScreenCoreBridge
import XCTest
@testable import OpenScreenAppKit

final class WebcamScrubTests: XCTestCase {
    // MARK: - Deterministic State-Machine Tests (`ScrubFrameCoordinator`)

    func testLatestWinsCoalescingUnderRapidScrubBurst() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 32)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)

        // Simulate 120 Hz rapid drag while background decode worker is busy on first request.
        var workerStarts = 0
        for i in 1...60 {
            let t = Double(i) * 0.1
            let outcome = coord.requestScrubOrPausedFrame(atSourceSec: t, scrubbing: true, hostTime: Double(i) * 0.008)
            if outcome.shouldStartWorker {
                workerStarts += 1
            }
            XCTAssertFalse(outcome.cacheHit)
            XCTAssertNil(outcome.frame)
        }

        XCTAssertEqual(workerStarts, 1, "Rapid scrub burst must coalesce into a single active worker loop")
        let popped = coord.popNextRequest()
        XCTAssertNotNil(popped)
        XCTAssertEqual(popped?.sourceSec ?? -1, 6.0, accuracy: 1e-6, "Worker must decode the latest scrub target")
        XCTAssertNil(coord.popNextRequest(), "Coalesced queue must have no stale intermediate backlog")
        XCTAssertFalse(coord.workerScheduled)
    }

    func testCacheHitPromotesLastValidFramePreventingBackwardFlashOnMiss() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 32)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)

        // Seed initial displayed frame at 0.0s, plus sparse cached frames at 1.0s and 1.2s
        // (matching playback or a previous scrub pass populating partial cache buckets).
        _ = coord.acceptPlaybackFrame(100, actualSec: 1.0, expectedSec: 1.0, seekInFlight: false)
        _ = coord.acceptPlaybackFrame(120, actualSec: 1.2, expectedSec: 1.2, seekInFlight: false)
        _ = coord.acceptPlaybackFrame(0, actualSec: 0.0, expectedSec: 0.0, seekInFlight: false)
        XCTAssertEqual(coord.lastValidFrame, 0)

        // Scrub lands on cached 1.0s bucket -> must return 100 AND promote lastValidFrame to 100!
        let hit = coord.requestScrubOrPausedFrame(atSourceSec: 1.0, scrubbing: true, hostTime: 1.0)
        XCTAssertTrue(hit.cacheHit)
        XCTAssertEqual(hit.frame, 100)
        XCTAssertEqual(coord.lastValidFrame, 100)
        XCTAssertEqual(coord.lastValidFrameSec, 1.0, accuracy: 1e-6)

        // Immediately scrub to uncached 1.07s -> must hold 100, NEVER flash back to 0!
        let miss = coord.requestScrubOrPausedFrame(atSourceSec: 1.07, scrubbing: true, hostTime: 1.008)
        XCTAssertFalse(miss.cacheHit)
        XCTAssertEqual(miss.frame, 100, "Cache miss after cache hit must hold the promoted frame, never snap back to 0.0s")

        // Moving back onto cached 1.2s must promote 120 and cancel the superseded unstarted 1.07s request.
        let hit2 = coord.requestScrubOrPausedFrame(atSourceSec: 1.2, scrubbing: true, hostTime: 1.016)
        XCTAssertTrue(hit2.cacheHit)
        XCTAssertEqual(hit2.frame, 120)
        XCTAssertNil(coord.pendingRequest, "Cache hit while scrubbing must cancel stale unstarted pending requests")

        // Next miss at 1.27s must hold 120 (not 100 or 0).
        let miss2 = coord.requestScrubOrPausedFrame(atSourceSec: 1.27, scrubbing: true, hostTime: 1.024)
        XCTAssertFalse(miss2.cacheHit)
        XCTAssertEqual(miss2.frame, 120)
    }

    func testStaleOutOfOrderDecodeRejectedAfterCacheHitAndDirectionReversal() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 32)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)

        // Pre-populate 2.5s in cache, then display 0.0s.
        _ = coord.acceptPlaybackFrame(250, actualSec: 2.5, expectedSec: 2.5, seekInFlight: false)
        _ = coord.acceptPlaybackFrame(0, actualSec: 0.0, expectedSec: 0.0, seekInFlight: false)

        // 1. Start async decode for 0.2s.
        _ = coord.requestScrubOrPausedFrame(atSourceSec: 0.2, scrubbing: true, hostTime: 1.0)
        let inFlightOld = coord.popNextRequest()!
        XCTAssertEqual(inFlightOld.sourceSec, 0.2, accuracy: 1e-6)

        // 2. While 0.2s decodes, user drags across cached 2.5s (hit!) and onto 3.0s (miss).
        let cacheHit = coord.requestScrubOrPausedFrame(atSourceSec: 2.5, scrubbing: true, hostTime: 1.01)
        XCTAssertEqual(cacheHit.frame, 250)
        _ = coord.requestScrubOrPausedFrame(atSourceSec: 3.0, scrubbing: true, hostTime: 1.02)

        // 3. Stale 0.2s decode finally finishes -> MUST be rejected for display (keep 250!),
        //    even though it is cleanly cached under its true 0.2s bucket.
        let staleCommit = coord.commitDecodedFrame(20, actualSec: 0.2, for: inFlightOld)
        XCTAssertFalse(staleCommit.acceptedForDisplay, "Stale older-seq decode must never overwrite a newer displayed frame")
        XCTAssertEqual(coord.lastValidFrame, 250)
        XCTAssertEqual(coord.lastValidFrameSec, 2.5, accuracy: 1e-6)

        // 4. Rapid direction reversal: start decode for 5.0s, then user immediately reverses to 1.0s.
        let req5 = coord.requestScrubOrPausedFrame(atSourceSec: 5.0, scrubbing: true, hostTime: 1.05)
        XCTAssertEqual(req5.frame, 250)
        let inFlight5 = coord.popNextRequest()!
        _ = coord.requestScrubOrPausedFrame(atSourceSec: 1.0, scrubbing: true, hostTime: 1.06)

        // 5.0s finishes while user is targeting 1.0s (displayed is 2.5s, dist 1.5s vs 5.0s dist 4.0s) -> REJECT!
        let reversedCommit = coord.commitDecodedFrame(500, actualSec: 5.0, for: inFlight5)
        XCTAssertFalse(reversedCommit.acceptedForDisplay, "Reversed-direction stale frame moving away from playhead must be rejected")
        XCTAssertEqual(coord.lastValidFrame, 250)

        // Next popped request is 1.0s -> accepted and displayed cleanly.
        let inFlight1 = coord.popNextRequest()!
        XCTAssertEqual(inFlight1.sourceSec, 1.0, accuracy: 1e-6)
        let finalCommit = coord.commitDecodedFrame(100, actualSec: 1.0, for: inFlight1)
        XCTAssertTrue(finalCommit.acceptedForDisplay)
        XCTAssertEqual(coord.lastValidFrame, 100)
        XCTAssertEqual(coord.lastValidFrameSec, 1.0, accuracy: 1e-6)
    }

    func testContinuousForwardAndBackwardScrubAcceptsCloserIntermediateFrames() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 32)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)
        _ = coord.acceptPlaybackFrame(0, actualSec: 0.0, expectedSec: 0.0, seekInFlight: false)

        // Continuous forward drag: worker decodes 0.5s while mouse already reached 1.2s.
        _ = coord.requestScrubOrPausedFrame(atSourceSec: 0.5, scrubbing: true, hostTime: 1.0)
        let reqFwd = coord.popNextRequest()!
        _ = coord.requestScrubOrPausedFrame(atSourceSec: 1.2, scrubbing: true, hostTime: 1.01)

        // 0.5s moves strictly closer to 1.2s than 0.0s -> MUST accept so live scrubbing stays fluid!
        let fwdCommit = coord.commitDecodedFrame(50, actualSec: 0.5, for: reqFwd)
        XCTAssertTrue(fwdCommit.acceptedForDisplay)
        XCTAssertEqual(coord.lastValidFrame, 50)

        // Continuous backward drag from 5.0s -> 4.2s -> 3.5s.
        _ = coord.acceptPlaybackFrame(500, actualSec: 5.0, expectedSec: 5.0, seekInFlight: false)
        _ = coord.requestScrubOrPausedFrame(atSourceSec: 4.2, scrubbing: true, hostTime: 2.0)
        let reqBwd = coord.popNextRequest()!
        _ = coord.requestScrubOrPausedFrame(atSourceSec: 3.5, scrubbing: true, hostTime: 2.01)

        let bwdCommit = coord.commitDecodedFrame(420, actualSec: 4.2, for: reqBwd)
        XCTAssertTrue(bwdCommit.acceptedForDisplay)
        XCTAssertEqual(coord.lastValidFrame, 420)
    }

    func testLoadGenerationSwitchRejectsPreviousClipDecode() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 32)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)

        _ = coord.requestScrubOrPausedFrame(atSourceSec: 2.0, scrubbing: true, hostTime: 1.0)
        let oldClipReq = coord.popNextRequest()!

        // Switch to another clip before oldClipReq completes.
        coord.resetForNewAsset(durationSec: 8.0, nominalFrameDurationSec: 1.0 / 30.0)
        let outcome = coord.commitDecodedFrame(200, actualSec: 2.0, for: oldClipReq)
        XCTAssertFalse(outcome.acceptedForDisplay)
        XCTAssertFalse(outcome.shouldPublishPausedStill)
        XCTAssertNil(coord.lastValidFrame)
        XCTAssertEqual(coord.cachedFrameCount, 0)
    }

    func testSwitchAssetPreservesLastValidFrameAndAcceptsFirstIncomingFrame() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 32)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)

        // Commit a displayed frame on Clip A.
        _ = coord.acceptPlaybackFrame(100, actualSec: 1.0, expectedSec: 1.0, seekInFlight: false)
        XCTAssertEqual(coord.lastValidFrame, 100)
        XCTAssertEqual(coord.lastValidFrameSec, 1.0, accuracy: 1e-6)

        // Switch to Clip B preserving display fallback so cross-clip scrub never flashes nil/black.
        coord.switchAsset(
            preserveLastDisplayFrame: true,
            durationSec: 12.0,
            nominalFrameDurationSec: 1.0 / 30.0
        )
        XCTAssertEqual(coord.lastValidFrame, 100)
        XCTAssertEqual(coord.lastValidFrameSec, -1.0, accuracy: 1e-6)
        XCTAssertEqual(coord.cachedFrameCount, 0)

        // Same timestamp on Clip B must be a cache miss (not a stale Clip A hit) while still holding 100.
        let missSameSec = coord.requestScrubOrPausedFrame(atSourceSec: 1.0, scrubbing: true, hostTime: 1.0)
        XCTAssertFalse(missSameSec.cacheHit)
        XCTAssertEqual(missSameSec.frame, 100, "Clip transition must hold previous frame instead of returning nil")
        XCTAssertTrue(missSameSec.shouldStartWorker)

        let reqB = coord.popNextRequest()!
        let missOtherSec = coord.requestScrubOrPausedFrame(atSourceSec: 5.0, scrubbing: true, hostTime: 1.01)
        XCTAssertFalse(missOtherSec.cacheHit)
        XCTAssertEqual(missOtherSec.frame, 100)

        // First decoded frame from Clip B must be accepted immediately even while a newer target is pending.
        let commitB = coord.commitDecodedFrame(200, actualSec: 1.0, for: reqB)
        XCTAssertTrue(commitB.acceptedForDisplay)
        XCTAssertEqual(coord.lastValidFrame, 200)
        XCTAssertEqual(coord.lastValidFrameSec, 1.0, accuracy: 1e-6)

        // Explicit unload clears lastValidFrame completely.
        coord.resetForNewAsset()
        XCTAssertNil(coord.lastValidFrame)
    }

    func testCacheSnapshotRoundTripAcrossClipSwitchABARestoresHits() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 80)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)

        // Seed 60 distinct frames (0.0s ..< 2.0s at 30fps) on Clip A.
        for i in 0..<60 {
            let sec = Double(i) / 30.0
            _ = coord.acceptPlaybackFrame(1000 + i, actualSec: sec, expectedSec: sec, seekInFlight: false)
        }
        // Touch oldest frame (0.0s) so it becomes most-recently-used and survives the 48-frame cap.
        let touched = coord.requestScrubOrPausedFrame(atSourceSec: 0.0, scrubbing: true, hostTime: 2.0)
        XCTAssertTrue(touched.cacheHit)
        XCTAssertEqual(touched.frame, 1000)

        let snapshotA = coord.saveCacheSnapshot(maxFrames: 48)
        XCTAssertEqual(snapshotA.frameCount, 48, "Inactive clip snapshot must be capped to maxFrames")

        // Switch to Clip B preserving fallback frame.
        coord.switchAsset(
            preserveLastDisplayFrame: true,
            durationSec: 8.0,
            nominalFrameDurationSec: 1.0 / 30.0
        )
        let missB = coord.requestScrubOrPausedFrame(atSourceSec: 1.5, scrubbing: true, hostTime: 2.1)
        XCTAssertFalse(missB.cacheHit)
        XCTAssertEqual(missB.frame, 1000)
        _ = coord.acceptPlaybackFrame(2000, actualSec: 0.5, expectedSec: 0.5, seekInFlight: false)

        // Switch back to Clip A and restore snapshot A.
        coord.switchAsset(
            preserveLastDisplayFrame: true,
            durationSec: snapshotA.assetDurationSec,
            nominalFrameDurationSec: snapshotA.nominalFrameDurationSec
        )
        coord.restoreCacheSnapshot(snapshotA)
        XCTAssertEqual(coord.cachedFrameCount, 48)

        // Touched frame 0.0s and recent frame 1.9s must hit immediately with exact Clip A frames.
        let hit0 = coord.requestScrubOrPausedFrame(atSourceSec: 0.0, scrubbing: true, hostTime: 2.2)
        XCTAssertTrue(hit0.cacheHit)
        XCTAssertEqual(hit0.frame, 1000)

        let hitRecent = coord.requestScrubOrPausedFrame(atSourceSec: 59.0 / 30.0, scrubbing: true, hostTime: 2.21)
        XCTAssertTrue(hitRecent.cacheHit)
        XCTAssertEqual(hitRecent.frame, 1059)

        // Frame 1 (1/30s) was evicted by the 48-frame LRU cap and must miss while holding 1059.
        let missEvicted = coord.requestScrubOrPausedFrame(atSourceSec: 1.0 / 30.0, scrubbing: true, hostTime: 2.22)
        XCTAssertFalse(missEvicted.cacheHit)
        XCTAssertEqual(missEvicted.frame, 1059)
    }

    func testPopNextRequestPreservesPendingRequestUntilMetadataReady() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 32)
        coord.switchAsset(preserveLastDisplayFrame: false, durationSec: 0, nominalFrameDurationSec: 1.0 / 30.0)

        // Scrub arrives before asset metadata finishes loading.
        let early = coord.requestScrubOrPausedFrame(atSourceSec: 2.4, scrubbing: true, hostTime: 1.0)
        XCTAssertFalse(early.cacheHit)
        XCTAssertTrue(early.shouldStartWorker)
        XCTAssertNotNil(coord.pendingRequest)

        // popNextRequest MUST NOT drop the pending request while assetDurationSec <= 0.
        XCTAssertNil(coord.popNextRequest())
        XCTAssertFalse(coord.workerScheduled)
        XCTAssertEqual(coord.pendingRequest?.sourceSec ?? -1, 2.4, accuracy: 1e-6)

        // Once metadata arrives, resumePendingIfNeeded re-arms draining and yields the exact request.
        coord.updateAssetMetadata(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)
        XCTAssertTrue(coord.resumePendingIfNeeded())
        XCTAssertTrue(coord.workerScheduled)

        let popped = coord.popNextRequest()
        XCTAssertNotNil(popped)
        XCTAssertEqual(popped?.sourceSec ?? -1, 2.4, accuracy: 1e-6)

        let committed = coord.commitDecodedFrame(240, actualSec: 2.4, for: popped!)
        XCTAssertTrue(committed.acceptedForDisplay)
        XCTAssertEqual(coord.lastValidFrame, 240)
    }

    func testPlaybackPostSeekGuardRejectsStalePreSeekFramesAndClampsEofConsistently() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 32)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)

        // Stale pre-seek playback frame (0.1s) arriving while seeking to 8.0s MUST be rejected.
        let rejected = coord.acceptPlaybackFrame(10, actualSec: 0.1, expectedSec: 8.0, seekInFlight: true)
        XCTAssertFalse(rejected, "Stale pre-seek playback buffer must not display or poison cache")
        XCTAssertNil(coord.lastValidFrame)
        XCTAssertEqual(coord.cachedFrameCount, 0)

        // Aligned frame (8.03s) accepted and cached under true PTS bucket.
        let accepted = coord.acceptPlaybackFrame(803, actualSec: 8.03, expectedSec: 8.0, seekInFlight: false)
        XCTAssertTrue(accepted)
        XCTAssertEqual(coord.lastValidFrame, 803)

        // EOF clamping consistency: requesting beyond duration clamps identically on lookup & commit.
        _ = coord.requestScrubOrPausedFrame(atSourceSec: 12.5, scrubbing: true, hostTime: 2.0)
        let eofReq = coord.popNextRequest()!
        XCTAssertEqual(eofReq.sourceSec, 9.995, accuracy: 1e-4)
        _ = coord.commitDecodedFrame(999, actualSec: 9.967, for: eofReq)
        let eofHit = coord.requestScrubOrPausedFrame(atSourceSec: 12.5, scrubbing: true, hostTime: 2.01)
        XCTAssertTrue(eofHit.cacheHit, "EOF lookup bucket must match clamped commit bucket")
        XCTAssertEqual(eofHit.frame, 999)
    }

    func testPausedStillSettleHandoffPreventsMouseUpFlash() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 32)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 30.0)
        let gen = coord.loadGeneration

        // Initial frame 0 published as paused still.
        _ = coord.enqueueWarmDecode(sourceSec: 0.0, needsStillImage: true)
        let req0 = coord.popNextRequest()!
        let c0 = coord.commitDecodedFrame(0, actualSec: 0.0, for: req0)
        XCTAssertTrue(c0.shouldPublishPausedStill)
        XCTAssertTrue(coord.markPausedStillPublished(forTargetSec: 0.0, loadGeneration: gen))
        XCTAssertFalse(coord.isSettlingPausedStill(targetSec: 0.0, hostTime: 1.0))

        // Scrub to 4.5s and decode live frame.
        _ = coord.requestScrubOrPausedFrame(atSourceSec: 4.5, scrubbing: true, hostTime: 2.0)
        let req45 = coord.popNextRequest()!
        let c45 = coord.commitDecodedFrame(450, actualSec: 4.5, for: req45)
        XCTAssertTrue(c45.acceptedForDisplay)
        XCTAssertFalse(c45.shouldPublishPausedStill, "Never convert paused NSImage while actively scrubbing")

        // The exact instant mouse-up occurs (before next display-link tick runs scrubbing=false):
        // isSettlingPausedStill MUST already be true so Metal stays visible with zero 1-frame flash!
        XCTAssertTrue(coord.isSettlingPausedStill(targetSec: 4.5, hostTime: 2.01))

        // Next display-link tick runs paused lookup -> returns cached CVPixelBuffer for fast still conversion.
        let pausedLookup = coord.requestScrubOrPausedFrame(atSourceSec: 4.5, scrubbing: false, hostTime: 2.02)
        XCTAssertEqual(pausedLookup.frame, 450)
        XCTAssertEqual(pausedLookup.stillSourceFrame, 450)
        XCTAssertTrue(coord.isSettlingPausedStill(targetSec: 4.5, hostTime: 2.03))

        // Safety timeout bounds settle window so static stage can never get stuck.
        XCTAssertFalse(coord.isSettlingPausedStill(targetSec: 4.5, hostTime: 2.60))

        // Publishing settled still immediately ends settle window cleanly.
        XCTAssertTrue(coord.markPausedStillPublished(forTargetSec: 4.5, loadGeneration: gen))
        XCTAssertFalse(coord.isSettlingPausedStill(targetSec: 4.5, hostTime: 2.04))
    }

    func testWebcamMaskScrubGateDeduplicatesHeldBuffersAndRejectsStaleMasks() {
        var gate = WebcamMaskScrubGate()

        // First submission for buffer token 101 at 1.0s -> submit.
        XCTAssertTrue(gate.shouldSubmit(
            path: "/tmp/cam.mp4",
            sourceSec: 1.0,
            bufferToken: 101,
            producePausedImage: false,
            hasPausedCutoutForToken: false
        ))
        // Duplicate tick while token 101 is still in flight -> skip redundant ONNX run!
        XCTAssertFalse(gate.shouldSubmit(
            path: "/tmp/cam.mp4",
            sourceSec: 1.02,
            bufferToken: 101,
            producePausedImage: false,
            hasPausedCutoutForToken: false
        ))
        XCTAssertTrue(gate.shouldPublishMask(path: "/tmp/cam.mp4", sourceSec: 1.0, hasNewerPendingJob: false))

        // Holding the exact same CVPixelBuffer while scrub timestamp moves to 1.05s -> skip duplicate ONNX run!
        XCTAssertFalse(gate.shouldSubmit(
            path: "/tmp/cam.mp4",
            sourceSec: 1.05,
            bufferToken: 101,
            producePausedImage: false,
            hasPausedCutoutForToken: false
        ))

        // New decoded buffer token 202 at 5.0s -> submit, then user rapidly reverses to 1.2s (token 303).
        XCTAssertTrue(gate.shouldSubmit(
            path: "/tmp/cam.mp4",
            sourceSec: 5.0,
            bufferToken: 202,
            producePausedImage: false,
            hasPausedCutoutForToken: false
        ))
        XCTAssertTrue(gate.shouldSubmit(
            path: "/tmp/cam.mp4",
            sourceSec: 1.2,
            bufferToken: 303,
            producePausedImage: false,
            hasPausedCutoutForToken: false
        ))

        // Stale 5.0s mask finishes while 1.2s job is pending (dist 3.8s > current 1.0s dist 0.2s) -> REJECT!
        XCTAssertFalse(gate.shouldPublishMask(path: "/tmp/cam.mp4", sourceSec: 5.0, hasNewerPendingJob: true))
        // Fresh 1.2s mask finishes -> PUBLISH!
        XCTAssertTrue(gate.shouldPublishMask(path: "/tmp/cam.mp4", sourceSec: 1.2, hasNewerPendingJob: false))
    }

    // MARK: - Real VideoToolbox Zero-Copy MP4 Scrub Integration Test

    func testZeroCopyRealMp4ScrubbingIsMonotonicAndIOSurfaceBacked() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-webcam-scrub-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let mp4URL = tmpDir.appendingPathComponent("synthetic-obs-webcam.mp4")
        try writeSyntheticColorCodedWebcamMP4(to: mp4URL, frameCount: 90, fps: 30, keyFrameInterval: 60)

        let player = ZeroCopyPreviewPlayer()
        player.loadIfNeeded(path: mp4URL.path)

        // Forward scrub across a 2-second GOP (keyframe at 0.0s and 2.0s):
        // Old ±0.35s AVAssetImageGenerator snapped to 0.0s/2.0s and broke monotonicity.
        // Zero-copy AVAssetReader must return strictly increasing color-coded IOSurface frames!
        let forwardTimes: [Double] = [0.10, 0.40, 0.70, 1.00, 1.30, 1.60, 1.90, 2.20, 2.50, 2.80]
        var forwardReds: [Double] = []

        for t in forwardTimes {
            let pb = try XCTUnwrap(
                player.decodeSynchronouslyForBenchmark(atSourceSec: t, keyframeFast: true),
                "Zero-copy decode at t=\(t)s must return a valid CVPixelBuffer"
            )
            XCTAssertEqual(
                CVPixelBufferGetPixelFormatType(pb),
                kCVPixelFormatType_32BGRA,
                "Decoded scrub frame must be single-plane 32BGRA for Metal zero-copy binding"
            )
            XCTAssertNotNil(
                CVPixelBufferGetIOSurface(pb),
                "Decoded scrub CVPixelBuffer must be IOSurface-backed for true zero-copy Metal rendering"
            )
            if SharedMetalContext.shared.textureCache != nil {
                XCTAssertNotNil(
                    SharedMetalContext.shared.makeZeroCopyTexture(from: pb),
                    "CVMetalTextureCache zero-copy MTLTexture binding must succeed"
                )
            }
            forwardReds.append(try averageCenterRedChannel(of: pb))
        }

        for idx in 1..<forwardReds.count {
            XCTAssertGreaterThan(
                forwardReds[idx],
                forwardReds[idx - 1] + 4.0,
                "Forward scrub must advance strictly monotonically without ±0.35s keyframe jumps: t=\(forwardTimes[idx - 1])->\(forwardTimes[idx]), R=\(forwardReds[idx - 1])->\(forwardReds[idx])"
            )
        }

        // Backward scrub across the same GOP boundary must decrease strictly monotonically.
        let backwardTimes: [Double] = [2.80, 2.00, 1.20, 0.40]
        var backwardReds: [Double] = []
        for t in backwardTimes {
            let pb = try XCTUnwrap(
                player.decodeSynchronouslyForBenchmark(atSourceSec: t, keyframeFast: true),
                "Backward zero-copy scrub at t=\(t)s must return a valid CVPixelBuffer"
            )
            XCTAssertNotNil(CVPixelBufferGetIOSurface(pb))
            backwardReds.append(try averageCenterRedChannel(of: pb))
        }
        for idx in 1..<backwardReds.count {
            XCTAssertLessThan(
                backwardReds[idx],
                backwardReds[idx - 1] - 6.0,
                "Backward scrub must retreat strictly monotonically: R=\(backwardReds[idx - 1])->\(backwardReds[idx])"
            )
        }

        // EOF scrub past nominal duration must still return a valid held IOSurface frame (never nil / black).
        let eofPB = try XCTUnwrap(
            player.decodeSynchronouslyForBenchmark(atSourceSec: 3.5, keyframeFast: true),
            "EOF scrub must return final valid frame"
        )
        XCTAssertNotNil(CVPixelBufferGetIOSurface(eofPB))

        // Non-blocking scrub calls must return immediately and NEVER flash nil once warmed.
        for step in 0..<25 {
            let sec = Double(step) * 0.12
            let livePB = player.copyPixelBuffer(atSourceSec: sec, playing: false, scrubbing: true)
            XCTAssertNotNil(livePB, "Non-blocking scrub fetch at \(sec)s must hold a valid frame and never flash black")
        }
    }

    // MARK: - Helpers

    /// Encodes a real H.264 `.mp4` with a 2-second GOP where frame `i` has solid color `(R = 20 + i*2, G = 64, B = 220 - i*2)`.
    private func writeSyntheticColorCodedWebcamMP4(
        to url: URL,
        frameCount: Int,
        fps: Int32,
        keyFrameInterval: Int
    ) throws {
        let width = 160
        let height = 120
        let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
        let settings: [String: Any] = [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: 1_500_000,
                AVVideoMaxKeyFrameIntervalKey: keyFrameInterval,
                AVVideoExpectedSourceFrameRateKey: Int(fps),
            ],
        ]
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
        input.expectsMediaDataInRealTime = false
        let adaptorAttrs: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: width,
            kCVPixelBufferHeightKey as String: height,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:] as [String: Any],
        ]
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(
            assetWriterInput: input,
            sourcePixelBufferAttributes: adaptorAttrs
        )
        XCTAssertTrue(writer.canAdd(input))
        writer.add(input)
        XCTAssertTrue(writer.startWriting())
        writer.startSession(atSourceTime: .zero)

        for i in 0..<frameCount {
            var retries = 0
            while !input.isReadyForMoreMediaData && retries < 250 {
                Thread.sleep(forTimeInterval: 0.002)
                retries += 1
            }
            XCTAssertTrue(input.isReadyForMoreMediaData, "AVAssetWriterInput stalled at frame \(i)")

            var pbOut: CVPixelBuffer?
            let status = CVPixelBufferCreate(
                kCFAllocatorDefault,
                width,
                height,
                kCVPixelFormatType_32BGRA,
                adaptorAttrs as CFDictionary,
                &pbOut
            )
            XCTAssertEqual(status, kCVReturnSuccess)
            let pb = try XCTUnwrap(pbOut)

            let red = UInt8(min(245, 20 + i * 2))
            let green: UInt8 = 64
            let blue = UInt8(max(10, 220 - i * 2))
            CVPixelBufferLockBaseAddress(pb, [])
            let stride = CVPixelBufferGetBytesPerRow(pb)
            let base = try XCTUnwrap(CVPixelBufferGetBaseAddress(pb)).assumingMemoryBound(to: UInt8.self)
            for y in 0..<height {
                for x in 0..<width {
                    let off = y * stride + x * 4
                    base[off] = blue
                    base[off + 1] = green
                    base[off + 2] = red
                    base[off + 3] = 255
                }
            }
            CVPixelBufferUnlockBaseAddress(pb, [])

            let pts = CMTime(value: CMTimeValue(i), timescale: fps)
            XCTAssertTrue(adaptor.append(pb, withPresentationTime: pts), "Failed appending synthetic frame \(i)")
        }

        input.markAsFinished()
        let sem = DispatchSemaphore(value: 0)
        writer.finishWriting {
            sem.signal()
        }
        XCTAssertEqual(sem.wait(timeout: .now() + 10.0), .success, "AVAssetWriter.finishWriting timed out")
        XCTAssertEqual(writer.status, .completed, "AVAssetWriter failed: \(String(describing: writer.error))")
    }

    private func averageCenterRedChannel(of pixelBuffer: CVPixelBuffer) throws -> Double {
        CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly) }
        let w = CVPixelBufferGetWidth(pixelBuffer)
        let h = CVPixelBufferGetHeight(pixelBuffer)
        let stride = CVPixelBufferGetBytesPerRow(pixelBuffer)
        let base = try XCTUnwrap(CVPixelBufferGetBaseAddress(pixelBuffer)).assumingMemoryBound(to: UInt8.self)
        let x0 = max(0, w / 4)
        let x1 = min(w, (3 * w) / 4)
        let y0 = max(0, h / 4)
        let y1 = min(h, (3 * h) / 4)
        var sum: Double = 0
        var count = 0
        for y in y0..<y1 {
            for x in x0..<x1 {
                sum += Double(base[y * stride + x * 4 + 2])
                count += 1
            }
        }
        return count > 0 ? sum / Double(count) : 0
    }
}

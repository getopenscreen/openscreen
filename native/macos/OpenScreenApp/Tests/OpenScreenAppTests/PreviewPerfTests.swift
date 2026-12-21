import AppKit
import AVFoundation
import Combine
import CoreMedia
import CoreVideo
import Foundation
import Metal
import OpenScreenCoreBridge
import SwiftUI
import XCTest
@testable import OpenScreenAppKit

@MainActor
private final class ExportNoticeCounter {
    var count: Int = 0
}

final class PreviewPerfTests: XCTestCase {
    func testFragmentedPreviewCopyPreservesSourceAndReleasesFile() throws {
        let env = ProcessInfo.processInfo.environment
        let ffmpeg = (env["OPENSCREEN_FFMPEG_BIN"].map { URL(fileURLWithPath: $0) }
            ?? Bundle.main.url(forAuxiliaryExecutable: "ffmpeg"))
        guard let ffmpeg, FileManager.default.isExecutableFile(atPath: ffmpeg.path) else {
            throw XCTSkip("Set OPENSCREEN_FFMPEG_BIN to exercise the packaged video remuxer.")
        }
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: root) }
        let original = root.appendingPathComponent("source.mp4")
        try writeSyntheticColorCodedMP4(to: original, frameCount: 60, fps: 30, keyFrameInterval: 30)
        XCTAssertNil(try PreviewMP4Copy.prepare(source: original, ffmpeg: ffmpeg))
        let fragmented = root.appendingPathComponent("fragmented clip.mp4")
        let process = Process()
        process.executableURL = ffmpeg
        process.arguments = ["-nostdin", "-v", "error", "-i", original.path, "-c", "copy",
                             "-movflags", "frag_keyframe+empty_moov", fragmented.path]
        try process.run()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0)
        let before = try Data(contentsOf: fragmented)
        XCTAssertNil(try PreviewMP4Copy.prepare(source: fragmented, ffmpeg: ffmpeg) { false })
        let output: URL
        do {
            let copy = try XCTUnwrap(PreviewMP4Copy.prepare(source: fragmented, ffmpeg: ffmpeg))
            output = copy.url
            let player = ZeroCopyPreviewPlayer(generatePausedStillImages: false)
            player.loadIfNeeded(path: output.path)
            XCTAssertNotNil(player.decodeSynchronouslyForBenchmark(atSourceSec: 1.3, keyframeFast: true))
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: output.path))
        XCTAssertEqual(try Data(contentsOf: fragmented), before)
    }

    // MARK: - 1. MAC-P0-2: GOP Intermediate Frame Cache Hits on Backward Scrub (Zero Reader Rebuilds) + NV12 Zero-Copy

    func testBackwardScrubAcrossGopHitsIntermediateCacheWithZeroReaderRebuilds() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-preview-perf-gop-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let mp4URL = tmpDir.appendingPathComponent("synthetic-2s-gop.mp4")
        try writeSyntheticColorCodedMP4(to: mp4URL, frameCount: 90, fps: 30, keyFrameInterval: 60)

        // (A) Forward pass -> reverse backward pass across the full 2s GOP must incur 0 reader rebuilds.
        let player = ZeroCopyPreviewPlayer(
            pixelFormat: kCVPixelFormatType_32BGRA,
            maxCacheFrames: 150,
            queueLabel: "com.getopenscreen.test.gop.fwdrev",
            generatePausedStillImages: false
        )
        player.loadIfNeeded(path: mp4URL.path)

        let forwardTimes: [Double] = [0.10, 0.50, 1.00, 1.50, 2.00, 2.50, 2.80]
        for t in forwardTimes {
            let pb = try XCTUnwrap(player.decodeSynchronouslyForBenchmark(atSourceSec: t, keyframeFast: true))
            XCTAssertNotNil(CVPixelBufferGetIOSurface(pb))
        }
        let opensAfterForward = player.debugReaderOpenCount
        XCTAssertEqual(opensAfterForward, 1, "Continuous forward scrub across 90 frames should reuse a single AVAssetReader")
        XCTAssertGreaterThanOrEqual(player.debugCachedFrameCount, 60, "Forward stepping must retain intermediate GOP frames in LRU cache")

        let backwardTimes: [Double] = [2.70, 2.50, 2.30, 2.10, 1.90, 1.70, 1.50, 1.30, 1.10, 0.90, 0.70, 0.50, 0.30]
        var backwardReds: [Double] = []
        for t in backwardTimes {
            let pb = try XCTUnwrap(player.decodeSynchronouslyForBenchmark(atSourceSec: t, keyframeFast: true))
            XCTAssertNotNil(CVPixelBufferGetIOSurface(pb))
            backwardReds.append(try averageCenterRedChannel(of: pb))
        }
        XCTAssertEqual(
            player.debugReaderOpenCount,
            opensAfterForward,
            "Backward scrub across cached GOP must hit intermediate CVPixelBuffer cache with ZERO AVAssetReader rebuilds"
        )
        for idx in 1..<backwardReds.count {
            XCTAssertLessThan(
                backwardReds[idx],
                backwardReds[idx - 1] - 3.0,
                "Cached backward scrub frames must decrease monotonically in timestamp/color: \(backwardReds[idx - 1]) -> \(backwardReds[idx])"
            )
        }

        // (B) Cold backward scrub from tail (no prior forward pass): ONE GOP sweep caches all preceding frames.
        let coldPlayer = ZeroCopyPreviewPlayer(
            pixelFormat: kCVPixelFormatType_32BGRA,
            maxCacheFrames: 150,
            queueLabel: "com.getopenscreen.test.gop.coldbwd",
            generatePausedStillImages: false
        )
        coldPlayer.loadIfNeeded(path: mp4URL.path)

        _ = try XCTUnwrap(coldPlayer.decodeSynchronouslyForBenchmark(atSourceSec: 2.80, keyframeFast: true))
        // Step backward outside the initial forward lead-in (2.60..2.80s) to trigger ONE 2s GOP sweep (0.50..2.50s).
        _ = try XCTUnwrap(coldPlayer.decodeSynchronouslyForBenchmark(atSourceSec: 2.50, keyframeFast: true))
        let opensAfterGopSweep = coldPlayer.debugReaderOpenCount

        var coldBwdReds: [Double] = []
        for t in [2.40, 2.25, 2.10, 1.95, 1.80, 1.65, 1.50, 1.35, 1.20, 1.05, 0.90, 0.75, 0.60] {
            let pb = try XCTUnwrap(coldPlayer.decodeSynchronouslyForBenchmark(atSourceSec: t, keyframeFast: true))
            XCTAssertNotNil(CVPixelBufferGetIOSurface(pb))
            coldBwdReds.append(try averageCenterRedChannel(of: pb))
        }
        XCTAssertEqual(
            coldPlayer.debugReaderOpenCount,
            opensAfterGopSweep,
            "Single backward GOP sweep must serve subsequent backward steps from cache with ZERO reader rebuilds"
        )
        for idx in 1..<coldBwdReds.count {
            XCTAssertLessThan(coldBwdReds[idx], coldBwdReds[idx - 1] - 2.0)
        }

        // (C) Native hardware NV12 (420v) screen path binds zero-copy dual-plane Metal textures.
        let nv12Player = ZeroCopyPreviewPlayer(
            pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            maxCacheFrames: 150,
            queueLabel: "com.getopenscreen.test.gop.nv12",
            generatePausedStillImages: false
        )
        nv12Player.loadIfNeeded(path: mp4URL.path)
        let nv12PB = try XCTUnwrap(nv12Player.decodeSynchronouslyForBenchmark(atSourceSec: 1.50, keyframeFast: true))
        XCTAssertEqual(
            CVPixelBufferGetPixelFormatType(nv12PB),
            kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            "Screen NV12 scrub decoder must output native 420v without VideoToolbox BGRA CSC"
        )
        XCTAssertNotNil(CVPixelBufferGetIOSurface(nv12PB))
        if let device = SharedMetalContext.shared.device, SharedMetalContext.shared.textureCache != nil {
            XCTAssertNotNil(MetalZeroCopyPipelines(device: device), "MetalZeroCopyPipelines (incl. screenNV12Pipeline) must compile")
            let yTex = SharedMetalContext.shared.makeZeroCopyTexture(from: nv12PB, pixelFormat: .r8Unorm, planeIndex: 0)
            let uvTex = SharedMetalContext.shared.makeZeroCopyTexture(from: nv12PB, pixelFormat: .rg8Unorm, planeIndex: 1)
            XCTAssertNotNil(yTex, "NV12 plane 0 (Y) zero-copy Metal texture binding must succeed")
            XCTAssertNotNil(uvTex, "NV12 plane 1 (CbCr) zero-copy Metal texture binding must succeed")
        }
    }

    func testScrubCoordinator60FpsNativePtsIndexingAvoids30HzAliasing() {
        var coord = ScrubFrameCoordinator<Int>(maxCacheFrames: 150)
        coord.resetForNewAsset(durationSec: 10.0, nominalFrameDurationSec: 1.0 / 60.0)
        let gen = coord.loadGeneration

        var samples: [(frame: Int, actualSec: Double)] = []
        for i in 0..<120 {
            samples.append((frame: i, actualSec: Double(i) / 60.0))
        }
        coord.cacheIntermediateFrames(samples, loadGeneration: gen)

        XCTAssertEqual(coord.cachedFrameCount, 120, "120 distinct 60 fps frames must not collide on 30 Hz buckets")
        for i in stride(from: 119, through: 0, by: -1) {
            let outcome = coord.requestScrubOrPausedFrame(
                atSourceSec: Double(i) / 60.0,
                scrubbing: true,
                hostTime: Double(120 - i) * 0.008
            )
            XCTAssertTrue(outcome.cacheHit, "60 fps backward scrub at frame \(i) must hit cache")
            XCTAssertEqual(outcome.frame, i, "60 fps frame \(i) must not alias adjacent frames")
        }
    }

    // MARK: - 2. MAC-P0-4: O(log N) CursorTrackIndex Binary Search Exact Parity

    @MainActor
    func testCursorTrackIndexBinarySearchMatchesLinearReferenceParity() {
        // Build 10,000 samples (60 Hz) covering movement, 2s stillness plateaus (autoHide), clicks, and hidden ranges.
        let count = 10_000
        var orderedSamples: [RecordedCursorSample] = []
        orderedSamples.reserveCapacity(count)
        for i in 0..<count {
            let t = Double(i) / 60.0
            // Still plateau between 30.0s and 36.0s (no movement, no click) to exercise cursorAutoHide.
            let inPlateau = (t >= 30.0 && t <= 36.0)
            let nx = inPlateau ? 0.42 : (0.1 + 0.8 * (sin(t * 0.9) * 0.5 + 0.5))
            let ny = inPlateau ? 0.58 : (0.1 + 0.8 * (cos(t * 0.7) * 0.5 + 0.5))
            let clicked = (i % 450 == 120) && !inPlateau
            let visible = !(t >= 60.0 && t < 62.0)
            let cType = (i % 300 < 100) ? "arrow" : ((i % 300 < 200) ? "pointer" : "text")
            orderedSamples.append(
                RecordedCursorSample(timeSec: t, nx: nx, ny: ny, clicked: clicked, visible: visible, cursorType: cType)
            )
        }

        // Feed intentionally shuffled samples into CursorTrackIndex to verify pre-sorting.
        let shuffled = stride(from: 0, to: count, by: 2).map { orderedSamples[$0] }
            + stride(from: 1, to: count, by: 2).map { orderedSamples[$0] }
        let index = CursorTrackIndex(samples: shuffled)

        func linearReference(at t: Double, autoHide: Bool) -> (x: Double, y: Double, clickPulse: Float, visible: Bool, cursorType: String) {
            guard let nearest = orderedSamples.min(by: { abs($0.timeSec - t) < abs($1.timeSec - t) }) else {
                return (0.5, 0.5, 0.0, false, "arrow")
            }
            if !nearest.visible {
                return (nearest.nx, nearest.ny, 0.0, false, nearest.cursorType)
            }
            if autoHide {
                let windowStart = t - 2.0
                let recentActivity = orderedSamples.contains { s in
                    s.timeSec >= windowStart && s.timeSec <= t && (
                        s.clicked || abs(s.nx - nearest.nx) > 0.005 || abs(s.ny - nearest.ny) > 0.005
                    )
                }
                if t >= 2.0 && !recentActivity {
                    return (nearest.nx, nearest.ny, 0.0, false, nearest.cursorType)
                }
            }
            let recentClick = orderedSamples.contains { $0.clicked && abs($0.timeSec - t) <= 0.25 }
            return (nearest.nx, nearest.ny, recentClick ? 1.0 : 0.0, true, nearest.cursorType)
        }

        // Probe edge timestamps: before start, exact samples, midpoints, plateau start/middle/end, clicks ±0.24/0.26, hidden, past end.
        var probes: [Double] = [
            0.0, 0.0083333, 0.5, 1.99, 2.0, 2.01, 2.24, 2.26,
            29.9, 30.0, 31.5, 32.05, 34.0, 36.0, 36.1,
            59.95, 60.5, 61.99, 62.05, 166.65, 180.0,
        ]
        for k in 0..<200 {
            probes.append(Double(k) * 0.831)
        }

        for autoHide in [false, true] {
            for t in probes {
                let fast = index.sample(at: t, autoHide: autoHide)
                let ref = linearReference(at: t, autoHide: autoHide)
                XCTAssertEqual(fast.x, ref.x, accuracy: 1e-12, "x mismatch at t=\(t) autoHide=\(autoHide)")
                XCTAssertEqual(fast.y, ref.y, accuracy: 1e-12, "y mismatch at t=\(t) autoHide=\(autoHide)")
                XCTAssertEqual(fast.clickPulse, ref.clickPulse, accuracy: 1e-6, "clickPulse mismatch at t=\(t) autoHide=\(autoHide)")
                XCTAssertEqual(fast.visible, ref.visible, "visible mismatch at t=\(t) autoHide=\(autoHide)")
                XCTAssertEqual(fast.cursorType, ref.cursorType, "cursorType mismatch at t=\(t) autoHide=\(autoHide)")
            }
        }

        // Verify AppDocumentController.cursorSample(at:) uses the indexed lookup accurately too.
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        controller.cursorSamples = shuffled
        controller.composition.cursorAutoHide = true
        let clickTime = Double(120) / 60.0
        let sampleAtClick = controller.cursorSample(at: clickTime)
        XCTAssertTrue(sampleAtClick.visible)
        XCTAssertEqual(sampleAtClick.clickPulse, 1.0, accuracy: 0.001)
    }

    // MARK: - 3. MAC-P0-1: LucideIconView & SVGPathParser Static Path Cache

    func testLucideIconAndSVGPathParserCacheHitsOnRepeatedLookups() {
        let uniqueSvg = "M 3 3 L 21 3 L 21 21 L 3 21 Z M 7 7 L 17 17"
        let missesBefore = SVGPathParser.parseMissCount
        let firstPath = SVGPathParser.parse(uniqueSvg)
        let missesAfterFirst = SVGPathParser.parseMissCount
        XCTAssertFalse(firstPath.isEmpty)
        XCTAssertGreaterThanOrEqual(missesAfterFirst, missesBefore)

        for _ in 0..<100 {
            let cachedPath = SVGPathParser.parse(uniqueSvg)
            XCTAssertEqual(cachedPath.boundingRect, firstPath.boundingRect)
        }
        XCTAssertEqual(
            SVGPathParser.parseMissCount,
            missesAfterFirst,
            "Repeated SVGPathParser.parse calls for identical path string must hit static cache with 0 re-parses"
        )

        // LucideIconView static icon path cache
        let scissorsFirst = LucideIconView.cachedPaths(for: "scissors")
        let zoomFirst = LucideIconView.cachedPaths(for: "zoom-in")
        let iconBuildsAfterWarm = LucideIconView.iconCacheBuildCount
        if let scissorsFirst, let zoomFirst {
            XCTAssertFalse(scissorsFirst.isEmpty)
            XCTAssertFalse(zoomFirst.isEmpty)
            XCTAssertGreaterThanOrEqual(LucideIconView.cachedIconCount, 2)
            for _ in 0..<100 {
                let sHit = LucideIconView.cachedPaths(for: "scissors")
                let zHit = LucideIconView.cachedPaths(for: "zoom-in")
                XCTAssertEqual(sHit?.count, scissorsFirst.count)
                XCTAssertEqual(zHit?.count, zoomFirst.count)
            }
            XCTAssertEqual(
                LucideIconView.iconCacheBuildCount,
                iconBuildsAfterWarm,
                "Repeated LucideIconView path lookups must hit static cache without rebuilding CGPaths"
            )
        }
    }

    // MARK: - 4. MAC-P0-1 & MAC-P0-3: PlaybackClockStore Isolation, Zero Clock Churn & Cached Audio Mix FFI

    @MainActor
    func testPlaybackClockStoreIsolatesControllerAndEliminatesClockAndAudioFFIChurn() {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let initialClock = controller.playbackClock

        var controllerEmissions = 0
        var clockStoreEmissions = 0
        let c1 = controller.objectWillChange.sink { _ in controllerEmissions += 1 }
        let c2 = controller.clockStore.objectWillChange.sink { _ in clockStoreEmissions += 1 }
        defer {
            c1.cancel()
            c2.cancel()
        }

        // 1. 120 playback frames inside a single constant clip -> 0 AppDocumentController invalidations, <= 1 FFI resolve!
        controller.playing = true
        controller.playbackClock.isAudioActive = false
        controller.refreshAudioMix(force: true)
        controllerEmissions = 0
        clockStoreEmissions = 0
        let ffiBeforePlayback = controller.debugAudioMixFFIResolveCount

        for _ in 0..<120 {
            controller.advancePlayback(deltaSec: 1.0 / 60.0)
        }

        XCTAssertEqual(
            controllerEmissions,
            0,
            "120 playback ticks must emit ZERO AppDocumentController.objectWillChange notifications"
        )
        XCTAssertEqual(clockStoreEmissions, 120, "PlaybackClockStore must notify playhead/timecode observers")
        XCTAssertEqual(
            controller.debugAudioMixFFIResolveCount,
            ffiBeforePlayback,
            "Continuous playback inside a piecewise-constant segment must execute ZERO redundant os_audio_resolve_mix_json FFI calls"
        )
        XCTAssertTrue(controller.playbackClock === initialClock, "Playback must reuse existing OpenScreenPlaybackClock")
        controller.playing = false

        // 2. Crossing into a mute range immediately triggers an audio mix FFI re-resolve.
        controller.toggleMuteRecordingRange(startSec: 4.0, endSec: 6.0)
        controller.seek(to: 3.5)
        XCTAssertEqual(controller.latestAudioPlan?.primaryMuted, false)
        let ffiBeforeBoundary = controller.debugAudioMixFFIResolveCount
        controller.playing = true
        controller.playbackClock.isAudioActive = false
        for _ in 0..<45 {
            controller.advancePlayback(deltaSec: 1.0 / 60.0) // advances 0.75s -> 4.25s (inside [4.0, 6.0])
        }
        XCTAssertGreaterThan(controller.debugAudioMixFFIResolveCount, ffiBeforeBoundary)
        XCTAssertLessThanOrEqual(
            controller.debugAudioMixFFIResolveCount - ffiBeforeBoundary,
            2,
            "45 ticks crossing 1 mute boundary must resolve FFI at most twice (state change + boundary), not 45 times"
        )
        XCTAssertEqual(controller.latestAudioPlan?.primaryMuted, true, "Crossing into mute range must update latestAudioPlan immediately")
        controller.playing = false

        // 2b. Grazing `edge - 1e-12` must never bucket into `[edge, nextEdge)`, and exiting the mute range flips back cleanly.
        controller.seek(to: 4.0 - 1e-12)
        XCTAssertEqual(controller.latestAudioPlan?.primaryMuted, false)
        controller.timelineSec = 4.0
        controller.refreshAudioMix()
        XCTAssertEqual(controller.latestAudioPlan?.primaryMuted, true, "Exact mute start boundary must re-resolve immediately after sub-epsilon graze")

        controller.seek(to: 5.5)
        XCTAssertEqual(controller.latestAudioPlan?.primaryMuted, true)
        let ffiBeforeExit = controller.debugAudioMixFFIResolveCount
        controller.playing = true
        controller.playbackClock.isAudioActive = false
        for _ in 0..<45 {
            controller.advancePlayback(deltaSec: 1.0 / 60.0) // advances 0.75s -> 6.25s (past [4.0, 6.0])
        }
        XCTAssertGreaterThan(controller.debugAudioMixFFIResolveCount, ffiBeforeExit)
        XCTAssertLessThanOrEqual(
            controller.debugAudioMixFFIResolveCount - ffiBeforeExit,
            2,
            "45 ticks exiting 1 mute boundary must resolve FFI at most twice (state change + boundary)"
        )
        XCTAssertEqual(controller.latestAudioPlan?.primaryMuted, false, "Exiting mute range must restore unmuted audio plan immediately")
        controller.playing = false

        // 3. 100 forward & backward scrub seeks -> 0 AppDocumentController invalidations & 0 os_clock_create reallocations!
        controllerEmissions = 0
        clockStoreEmissions = 0
        controller.isScrubbing = true
        for i in 0..<100 {
            let base = 5.0 + Double(i) * 0.1
            let t = (i % 2 == 0) ? base : (base - 0.75)
            controller.seek(to: t)
        }
        controller.isScrubbing = false

        XCTAssertEqual(
            controllerEmissions,
            0,
            "High-frequency forward/backward scrubbing must emit ZERO AppDocumentController.objectWillChange notifications"
        )
        XCTAssertGreaterThanOrEqual(clockStoreEmissions, 100)
        XCTAssertTrue(
            controller.playbackClock === initialClock,
            "Backward scrubbing must reuse existing OpenScreenPlaybackClock without os_clock_create() churn"
        )
    }

    @MainActor
    func testTimelinePlayheadClockTracksScrubPositionWithoutControllerInvalidation() {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        var controllerEmissions = 0
        var playheadClockEmissions = 0
        let c1 = controller.objectWillChange.sink { _ in controllerEmissions += 1 }
        let c2 = controller.playheadClock.objectWillChange.sink { _ in playheadClockEmissions += 1 }
        defer {
            c1.cancel()
            c2.cancel()
        }

        // Verify exact 1:1 coordinate parity across 1x and 4x zoom + scroll offset.
        let duration = 24.0
        let insetLeft: CGFloat = 22
        let pps4x = (1200.0 / duration) * 4.0
        let scrollPx4x = CGFloat((0.5 * duration) * pps4x)
        let pointerX: CGFloat = insetLeft + 432.5
        let sec = V4TimelineView.scrubTimeSec(
            viewportX: pointerX,
            trackInsetLeft: insetLeft,
            scrollOffsetPx: scrollPx4x,
            pixelsPerSecond: pps4x,
            timelineDuration: duration
        )
        let overlayLocalX = V4TimelineView.scrubOverlayLocalX(
            timeSec: sec,
            scrollOffsetPx: scrollPx4x,
            pixelsPerSecond: pps4x
        )
        XCTAssertEqual(overlayLocalX, pointerX - insetLeft, accuracy: 0.001)

        // Driving playheadClock directly must emit ZERO AppDocumentController.objectWillChange events.
        controller.isScrubbing = true
        controllerEmissions = 0
        playheadClockEmissions = 0
        for step in 1...60 {
            controller.playheadClock.activeLocalX = CGFloat(step) * 8.0
        }
        XCTAssertEqual(controllerEmissions, 0, "Playhead scrub overlay updates must not invalidate AppDocumentController")
        XCTAssertEqual(playheadClockEmissions, 60, "TimelinePlayheadClock must notify TimelinePlayheadOverlayView on each scrub move")

        // Ending scrub clears activeLocalX so playhead seamlessly returns to PlaybackClockStore.
        controller.isScrubbing = false
        XCTAssertNil(controller.playheadClock.activeLocalX)
    }

    // MARK: - 5. MAC-P1-1 & EXP-P0-1: 0 Hz Idle CADisplayLink & Unconditional Export Pause

    @MainActor
    func testDisplayLinkPausesWhenIdleAndDuringActiveExport() {
        let rect = NSRect(x: 0, y: 0, width: 640, height: 360)
        let window = NSWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        let host = MetalZeroCopyHostView(frame: rect)
        window.contentView = host
        window.alphaValue = 0
        window.isReleasedWhenClosed = false
        window.orderFront(nil)
        defer {
            host.stopDisplayLink()
            window.orderOut(nil)
        }

        // Default paused/idle state: display link is paused (0 Hz idle, 0 GPU wakeups).
        XCTAssertFalse(host.isContinuousDisplayLinkEnabled)
        XCTAssertFalse(host.shouldTickDisplayLink)
        XCTAssertFalse(host.isDisplayLinkRunning, "Paused/idle preview must keep CADisplayLink paused at 0 Hz")

        // Wakes cleanly when playback or scrubbing becomes active.
        host.isContinuousDisplayLinkEnabled = true
        XCTAssertTrue(host.shouldTickDisplayLink)
        XCTAssertTrue(host.isDisplayLinkRunning, "Active playback/scrubbing must wake CADisplayLink")

        // Wire NativeExportCoordinator notification just like MetalZeroCopyCanvasRepresentable does.
        let exportCoordinator = NativeExportCoordinator()
        defer { exportCoordinator.isExporting = false }

        let counter = ExportNoticeCounter()
        let token = NotificationCenter.default.addObserver(
            forName: .openScreenExportActivityDidChange,
            object: nil,
            queue: nil
        ) { [weak host] _ in
            MainActor.assumeIsolated {
                counter.count += 1
                host?.isExportSuspended = NativeExportCoordinator.isAnyExportActive
            }
        }
        defer { NotificationCenter.default.removeObserver(token) }

        // Active export unconditionally pauses CADisplayLink even if continuous mode was requested (`EXP-P0-1`).
        exportCoordinator.isExporting = true
        XCTAssertTrue(NativeExportCoordinator.isAnyExportActive)
        XCTAssertEqual(counter.count, 1)
        XCTAssertTrue(host.isExportSuspended)
        XCTAssertFalse(host.shouldTickDisplayLink)
        XCTAssertFalse(host.isDisplayLinkRunning, "CADisplayLink MUST pause unconditionally while export is active")

        // Export completes -> notification fires and display link restores cleanly.
        exportCoordinator.isExporting = false
        XCTAssertFalse(NativeExportCoordinator.isAnyExportActive)
        XCTAssertEqual(counter.count, 2)
        XCTAssertFalse(host.isExportSuspended)
        XCTAssertTrue(host.shouldTickDisplayLink)
        XCTAssertTrue(host.isDisplayLinkRunning, "CADisplayLink must resume cleanly after export finishes")

        // Returning to paused/idle pauses back to 0 Hz.
        host.isContinuousDisplayLinkEnabled = false
        XCTAssertFalse(host.isDisplayLinkRunning)
    }

    // MARK: - Helpers

    private func writeSyntheticColorCodedMP4(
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
            XCTAssertTrue(input.isReadyForMoreMediaData)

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
            XCTAssertTrue(adaptor.append(pb, withPresentationTime: pts))
        }

        input.markAsFinished()
        let sem = DispatchSemaphore(value: 0)
        writer.finishWriting { sem.signal() }
        XCTAssertEqual(sem.wait(timeout: .now() + 10.0), .success)
        XCTAssertEqual(writer.status, .completed)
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

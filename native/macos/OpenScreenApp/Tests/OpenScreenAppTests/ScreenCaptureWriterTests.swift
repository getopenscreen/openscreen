import AVFAudio
import AVFoundation
import CoreAudio
import CoreMedia
import CoreVideo
import Foundation
import ScreenCaptureKit
import XCTest
@testable import OpenScreenAppKit

final class ScreenCaptureWriterTests: XCTestCase {
    private final class TestClock: @unchecked Sendable {
        private let lock = NSLock()
        private var current: CMTime

        init(_ initial: CMTime) {
            self.current = initial
        }

        var now: CMTime {
            lock.lock()
            defer { lock.unlock() }
            return current
        }

        func set(_ time: CMTime) {
            lock.lock()
            current = time
            lock.unlock()
        }

        func advance(seconds: Double) {
            lock.lock()
            current = CMTimeAdd(current, CMTime(seconds: seconds, preferredTimescale: 48_000))
            lock.unlock()
        }
    }

    private final class RecordingAudioSink: CaptureMixedAudioSink {
        var canAcceptMediaData: Bool = true
        var isReadyForMoreMediaData: Bool = true
        var buffers: [CMSampleBuffer] = []

        @discardableResult
        func append(_ sampleBuffer: CMSampleBuffer) -> Bool {
            guard canAcceptMediaData, isReadyForMoreMediaData else { return false }
            buffers.append(sampleBuffer)
            return true
        }
    }

    // MARK: - Real AVAssetWriter End-to-End Tests

    /// P0 regression test for the 0-byte macOS screen recording bug:
    /// Feeds status-only `.idle`/`.started` buffers (no `CVImageBuffer`), a `.blank` buffer,
    /// an invalid-PTS buffer, pre-session audio/mic buffers, followed by real `420v`
    /// `CVPixelBuffer`-backed `.complete` frames interleaved with duplicate/out-of-order PTS
    /// and simultaneous system audio (non-interleaved stereo Float32) + microphone (interleaved
    /// mono 24-bit packed integer, #709). Verifies `AVAssetWriter` completes cleanly with a
    /// non-zero playable `.mp4` containing both video and a single mixed stereo AAC audio track.
    func testWriterIgnoresStatusOnlyBuffersAndProducesPlayableVideoAndMixedAudioMP4() async throws {
        let outputURL = makeTempMP4URL(prefix: "p0-status-and-mixed-audio")
        defer { try? FileManager.default.removeItem(at: outputURL) }

        let baseSec = 10.0
        let fps = 30
        let frameDuration = CMTime(value: 1, timescale: CMTimeScale(fps))
        let clock = TestClock(CMTime(seconds: baseSec, preferredTimescale: 48_000))

        let sink = CaptureWriterSink()
        try sink.configure(
            configuration: CaptureWriterSink.Configuration(
                outputURL: outputURL,
                width: 320,
                height: 180,
                fps: fps,
                includesSystemAudio: true,
                includesMicrophone: true,
                microphoneGain: 1.4,
                enableAudioTicker: false
            ),
            clock: { clock.now }
        )

        // 1. Pre-session audio & mic buffers MUST be dropped until first valid `.complete` screen frame.
        let preSysAudio = try makeFloatAudioBuffer(
            seconds: 0.05,
            channels: 2,
            nonInterleaved: true,
            left: 0.4,
            right: 0.0,
            at: CMTime(seconds: baseSec - 0.1, preferredTimescale: 48_000)
        )
        let preMicAudio = try makeMono24BitPackedMicBuffer(
            seconds: 0.05,
            amplitude: 0.4,
            at: CMTime(seconds: baseSec - 0.05, preferredTimescale: 48_000)
        )
        sink.append(sampleBuffer: preSysAudio, type: .audio)
        if #available(macOS 15.0, *) {
            sink.append(sampleBuffer: preMicAudio, type: .microphone)
        } else {
            sink.append(sampleBuffer: preMicAudio, kind: .microphone)
        }
        XCTAssertFalse(sink.hasStartedSession, "Audio must never open the AVAssetWriter session before video.")

        // 2. Status-only / non-complete / not-ready / invalid-PTS `.screen` buffers MUST be rejected.
        let idleStatusOnly = try makeStatusOnlyScreenBuffer(
            pts: CMTime(seconds: baseSec - 0.04, preferredTimescale: 600),
            status: .idle
        )
        let startedStatusOnly = try makeStatusOnlyScreenBuffer(
            pts: CMTime(seconds: baseSec - 0.03, preferredTimescale: 600),
            status: .started
        )
        let notReadyBuffer = try makeStatusOnlyScreenBuffer(
            pts: CMTime(seconds: baseSec - 0.02, preferredTimescale: 600),
            status: .complete,
            dataReady: false
        )
        let blankWithPixels = try makeVideoSampleBuffer(
            width: 320,
            height: 180,
            pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            pts: CMTime(seconds: baseSec - 0.01, preferredTimescale: 600),
            duration: frameDuration,
            frameIndex: 0,
            frameStatus: .blank
        )
        let invalidPTSWithPixels = try makeVideoSampleBuffer(
            width: 320,
            height: 180,
            pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            pts: .invalid,
            duration: frameDuration,
            frameIndex: 0,
            frameStatus: .complete
        )
        sink.append(sampleBuffer: idleStatusOnly, type: .screen)
        sink.append(sampleBuffer: startedStatusOnly, type: .screen)
        sink.append(sampleBuffer: notReadyBuffer, type: .screen)
        sink.append(sampleBuffer: blankWithPixels, type: .screen)
        sink.append(sampleBuffer: invalidPTSWithPixels, type: .screen)
        XCTAssertFalse(sink.hasStartedSession, "Non-complete/invalid buffers must not start the session.")
        XCTAssertEqual(sink.currentWriterStatus, .writing, "Rejecting bad buffers must keep AVAssetWriter healthy.")

        // 3. Real `420v` `.complete` video frames interleaved with duplicate/backwards PTS + system & mic audio.
        let totalFrames = 15
        for idx in 0..<totalFrames {
            let framePTS = CMTimeAdd(
                CMTime(seconds: baseSec, preferredTimescale: 600),
                CMTime(value: CMTimeValue(idx), timescale: CMTimeScale(fps))
            )
            clock.set(framePTS)
            waitUntilVideoInputReady(sink)
            let frame = try makeVideoSampleBuffer(
                width: 320,
                height: 180,
                pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                pts: framePTS,
                duration: frameDuration,
                frameIndex: idx,
                frameStatus: .complete
            )
            sink.append(sampleBuffer: frame, type: .screen)

            if idx == 3 {
                // Inject a mid-take `.idle` status-only buffer and a duplicate PTS frame.
                let midIdle = try makeStatusOnlyScreenBuffer(
                    pts: CMTimeAdd(framePTS, CMTime(value: 1, timescale: 600)),
                    status: .idle
                )
                sink.append(sampleBuffer: midIdle, type: .screen)
                sink.append(sampleBuffer: frame, type: .screen)
            }
            if idx == 7 {
                // Inject an out-of-order backwards PTS frame (must be refused cleanly, never failing writer).
                let backwardsPTS = CMTimeSubtract(framePTS, CMTime(value: 2, timescale: CMTimeScale(fps)))
                let backwardsFrame = try makeVideoSampleBuffer(
                    width: 320,
                    height: 180,
                    pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                    pts: backwardsPTS,
                    duration: frameDuration,
                    frameIndex: idx,
                    frameStatus: .complete
                )
                sink.append(sampleBuffer: backwardsFrame, type: .screen)
            }

            // Interleave BOTH system audio (non-interleaved stereo Float32) and microphone
            // (mono 24-bit packed integer, plus mono Float32 on odd ticks) with overlapping timestamps!
            let sysChunk = try makeFloatAudioBuffer(
                seconds: 1.0 / Double(fps),
                channels: 2,
                nonInterleaved: true,
                left: 0.35,
                right: 0.15,
                at: framePTS
            )
            sink.append(sampleBuffer: sysChunk, type: .audio)

            let micChunk: CMSampleBuffer
            if idx % 2 == 0 {
                micChunk = try makeMono24BitPackedMicBuffer(
                    seconds: 1.0 / Double(fps),
                    amplitude: 0.25,
                    at: framePTS
                )
            } else {
                micChunk = try makeFloatAudioBuffer(
                    seconds: 1.0 / Double(fps),
                    channels: 1,
                    nonInterleaved: false,
                    left: 0.25,
                    right: 0.25,
                    at: framePTS
                )
            }
            if #available(macOS 15.0, *) {
                sink.append(sampleBuffer: micChunk, type: .microphone)
            } else {
                sink.append(sampleBuffer: micChunk, kind: .microphone)
            }
            clock.advance(seconds: 1.0 / Double(fps))
            sink.tickAudio()
        }

        let finishResult = await sink.finish(atSourceTime: clock.now)
        XCTAssertTrue(
            finishResult.succeeded,
            "Writer should succeed; error=\(finishResult.errorDescription ?? "nil") status=\(finishResult.status.rawValue) bytes=\(finishResult.fileSizeBytes)"
        )
        XCTAssertEqual(finishResult.status, .completed)
        XCTAssertNil(finishResult.errorDescription)
        XCTAssertEqual(finishResult.writtenVideoFrames, totalFrames)
        XCTAssertEqual(finishResult.refusedVideoFrames, 2)
        XCTAssertGreaterThanOrEqual(finishResult.ignoredNonCompleteFrames, 6)
        XCTAssertGreaterThan(finishResult.fileSizeBytes, 0)

        // Probe real MP4 via AVURLAsset & AVAssetImageGenerator & AVAudioFile.
        let asset = AVURLAsset(url: outputURL)
        let duration = try await asset.load(.duration)
        XCTAssertGreaterThan(CMTimeGetSeconds(duration), 0.35)

        let videoTracks = try await asset.loadTracks(withMediaType: .video)
        XCTAssertEqual(videoTracks.count, 1)
        let naturalSize = try await videoTracks[0].load(.naturalSize)
        XCTAssertEqual(Int(naturalSize.width.rounded()), 320)
        XCTAssertEqual(Int(naturalSize.height.rounded()), 180)

        let audioTracks = try await asset.loadTracks(withMediaType: .audio)
        XCTAssertEqual(audioTracks.count, 1, "System audio and mic must be mixed into a single stereo AAC track.")

        let imageGen = AVAssetImageGenerator(asset: asset)
        imageGen.appliesPreferredTrackTransform = true
        let decoded = try await imageGen.image(at: .zero)
        XCTAssertEqual(decoded.image.width, 320)
        XCTAssertEqual(decoded.image.height, 180)

        let audioFile = try AVAudioFile(forReading: outputURL)
        XCTAssertGreaterThan(audioFile.length, 0)
        XCTAssertEqual(audioFile.processingFormat.channelCount, 2)
    }

    /// Pause/resume must retime subsequent video & audio buffers by subtracting accumulated pause
    /// duration so playback doesn't freeze across a pause, and must cleanly refuse a boundary frame
    /// whose shifted PTS lands slightly behind the last pre-pause frame (`-11800 / -16364` regression).
    func testPauseResumeRetimingProducesContinuousNonFrozenMP4() async throws {
        let outputURL = makeTempMP4URL(prefix: "pause-resume-retiming")
        defer { try? FileManager.default.removeItem(at: outputURL) }

        let fps = 30
        let frameDur = CMTime(value: 1, timescale: CMTimeScale(fps))
        let baseSec = 5.0
        let clock = TestClock(CMTime(seconds: baseSec, preferredTimescale: 48_000))

        let sink = CaptureWriterSink()
        try sink.configure(
            configuration: CaptureWriterSink.Configuration(
                outputURL: outputURL,
                width: 320,
                height: 180,
                fps: fps,
                includesSystemAudio: true,
                includesMicrophone: false,
                enableAudioTicker: false
            ),
            clock: { clock.now }
        )

        // Segment 1: 10 frames (~0.333s)
        for idx in 0..<10 {
            let pts = CMTime(seconds: baseSec + Double(idx) / Double(fps), preferredTimescale: 600)
            clock.set(pts)
            waitUntilVideoInputReady(sink)
            let frame = try makeVideoSampleBuffer(
                width: 320,
                height: 180,
                pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                pts: pts,
                duration: frameDur,
                frameIndex: idx
            )
            sink.append(sampleBuffer: frame, kind: .screen)
            let audio = try makeFloatAudioBuffer(
                seconds: 1.0 / Double(fps),
                channels: 2,
                nonInterleaved: true,
                left: 0.3,
                right: 0.3,
                at: pts
            )
            sink.append(sampleBuffer: audio, kind: .systemAudio)
            clock.advance(seconds: 1.0 / Double(fps))
            sink.tickAudio()
        }

        // Pause for 10 full seconds while frames & audio continue arriving from SCStream.
        sink.setPaused(true)
        let pausedStart = clock.now
        for idx in 0..<5 {
            clock.advance(seconds: 2.0)
            let pausedFrame = try makeVideoSampleBuffer(
                width: 320,
                height: 180,
                pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                pts: clock.now,
                duration: frameDur,
                frameIndex: 10 + idx
            )
            sink.append(sampleBuffer: pausedFrame, kind: .screen)
            sink.tickAudio()
        }
        sink.setPaused(false)

        // First frame after resume whose shifted PTS lands 1 ms behind the last pre-pause frame
        // (simulating ScreenCaptureKit PTS jitter across pause/resume).
        let overlapRawPTS = CMTimeAdd(
            CMTimeSubtract(pausedStart, CMTime(value: 34, timescale: 1_000)),
            CMTime(seconds: 10.0, preferredTimescale: 48_000)
        )
        let overlapFrame = try makeVideoSampleBuffer(
            width: 320,
            height: 180,
            pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            pts: overlapRawPTS,
            duration: frameDur,
            frameIndex: 20
        )
        sink.append(sampleBuffer: overlapFrame, kind: .screen)

        // Segment 2: 10 more valid resumed frames (~0.333s)
        for idx in 0..<10 {
            let pts = CMTimeAdd(clock.now, CMTime(value: 1, timescale: CMTimeScale(fps)))
            clock.set(pts)
            waitUntilVideoInputReady(sink)
            let frame = try makeVideoSampleBuffer(
                width: 320,
                height: 180,
                pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                pts: pts,
                duration: frameDur,
                frameIndex: 30 + idx
            )
            sink.append(sampleBuffer: frame, kind: .screen)
            let audio = try makeFloatAudioBuffer(
                seconds: 1.0 / Double(fps),
                channels: 2,
                nonInterleaved: true,
                left: 0.3,
                right: 0.3,
                at: pts
            )
            sink.append(sampleBuffer: audio, kind: .systemAudio)
            sink.tickAudio()
        }

        clock.advance(seconds: 1.0 / Double(fps))
        let result = await sink.finish(atSourceTime: sink.timelineNow())
        XCTAssertTrue(result.succeeded, "Paused/resumed recording failed: \(result.errorDescription ?? "nil")")
        XCTAssertEqual(result.status, .completed)
        XCTAssertEqual(result.writtenVideoFrames, 20)
        XCTAssertEqual(result.refusedVideoFrames, 1)
        XCTAssertGreaterThan(result.fileSizeBytes, 0)

        let asset = AVURLAsset(url: outputURL)
        let durSec = CMTimeGetSeconds(try await asset.load(.duration))
        XCTAssertGreaterThan(durSec, 0.5)
        XCTAssertLessThan(durSec, 2.5, "10-second pause gap must be stripped from output duration (got \(durSec)s)")
    }

    /// Finishing a writer that received ZERO valid `.complete` screen frames must fail cleanly
    /// without crashing (`NSInternalInconsistencyException`) and without reporting success.
    func testZeroVideoFramesFailsCleanlyWithoutZeroByteSuccess() async throws {
        let outputURL = makeTempMP4URL(prefix: "zero-frames-failure")
        defer { try? FileManager.default.removeItem(at: outputURL) }

        let sink = CaptureWriterSink()
        try sink.configure(
            configuration: CaptureWriterSink.Configuration(
                outputURL: outputURL,
                width: 320,
                height: 180,
                fps: 30,
                includesSystemAudio: true,
                includesMicrophone: true,
                enableAudioTicker: false
            )
        )

        let idle = try makeStatusOnlyScreenBuffer(
            pts: CMTime(seconds: 1.0, preferredTimescale: 600),
            status: .idle
        )
        let blank = try makeStatusOnlyScreenBuffer(
            pts: CMTime(seconds: 1.1, preferredTimescale: 600),
            status: .blank
        )
        sink.append(sampleBuffer: idle, kind: .screen)
        sink.append(sampleBuffer: blank, kind: .screen)

        let result = await sink.finish()
        XCTAssertFalse(result.succeeded)
        XCTAssertEqual(result.writtenVideoFrames, 0)
        XCTAssertEqual(result.ignoredNonCompleteFrames, 2)
        XCTAssertNotNil(result.errorDescription)
    }

    /// Static screen recording (1 initial `.complete` frame followed by 1.5s of `.idle` frames)
    /// must produce a playable MP4 holding the frame across the full session end duration.
    func testSingleStaticFrameWithHoldDurationWritesValidMP4() async throws {
        let outputURL = makeTempMP4URL(prefix: "static-single-frame")
        defer { try? FileManager.default.removeItem(at: outputURL) }

        let start = CMTime(seconds: 2.0, preferredTimescale: 600)
        let clock = TestClock(start)
        let sink = CaptureWriterSink()
        try sink.configure(
            configuration: CaptureWriterSink.Configuration(
                outputURL: outputURL,
                width: 320,
                height: 180,
                fps: 30,
                includesSystemAudio: false,
                includesMicrophone: false,
                enableAudioTicker: false
            ),
            clock: { clock.now }
        )

        waitUntilVideoInputReady(sink)
        let firstFrame = try makeVideoSampleBuffer(
            width: 320,
            height: 180,
            pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            pts: start,
            duration: CMTime(value: 1, timescale: 30),
            frameIndex: 0
        )
        sink.append(sampleBuffer: firstFrame, kind: .screen)

        clock.advance(seconds: 1.5)
        let idleFrame = try makeStatusOnlyScreenBuffer(pts: clock.now, status: .idle)
        sink.append(sampleBuffer: idleFrame, kind: .screen)

        let result = await sink.finish(atSourceTime: clock.now)
        XCTAssertTrue(result.succeeded, "Static frame write failed: \(result.errorDescription ?? "nil")")
        XCTAssertEqual(result.status, .completed)
        XCTAssertEqual(result.writtenVideoFrames, 1)
        XCTAssertGreaterThan(result.fileSizeBytes, 0)

        let asset = AVURLAsset(url: outputURL)
        let durSec = CMTimeGetSeconds(try await asset.load(.duration))
        XCTAssertGreaterThanOrEqual(durSec, 1.2)
        let videoTracks = try await asset.loadTracks(withMediaType: .video)
        XCTAssertEqual(videoTracks.count, 1)
    }

    func testBGRAFallbackPixelBufferAlsoEncodesCleanly() async throws {
        let outputURL = makeTempMP4URL(prefix: "bgra-pixel-buffer")
        defer { try? FileManager.default.removeItem(at: outputURL) }

        let fps = 30
        let clock = TestClock(CMTime(seconds: 1.0, preferredTimescale: 600))
        let sink = CaptureWriterSink()
        try sink.configure(
            configuration: CaptureWriterSink.Configuration(
                outputURL: outputURL,
                width: 320,
                height: 180,
                fps: fps,
                enableAudioTicker: false
            ),
            clock: { clock.now }
        )

        for idx in 0..<8 {
            let pts = CMTime(seconds: 1.0 + Double(idx) / Double(fps), preferredTimescale: 600)
            clock.set(pts)
            waitUntilVideoInputReady(sink)
            let frame = try makeVideoSampleBuffer(
                width: 320,
                height: 180,
                pixelFormat: kCVPixelFormatType_32BGRA,
                pts: pts,
                duration: CMTime(value: 1, timescale: CMTimeScale(fps)),
                frameIndex: idx
            )
            sink.append(sampleBuffer: frame, kind: .screen)
        }

        clock.advance(seconds: 1.0 / Double(fps))
        let result = await sink.finish(atSourceTime: clock.now)
        XCTAssertTrue(result.succeeded, "BGRA write failed: \(result.errorDescription ?? "nil")")
        XCTAssertEqual(result.status, .completed)
        XCTAssertEqual(result.writtenVideoFrames, 8)
        XCTAssertGreaterThan(result.fileSizeBytes, 0)
    }

    // MARK: - Pure Helper Tests

    func testVideoTimestampGateStrictMonotonicity() {
        var gate = CaptureVideoTimestampGate()
        let t1 = CMTime(seconds: 10.0, preferredTimescale: 1_000_000_000)
        let t2 = CMTime(seconds: 10.016, preferredTimescale: 1_000_000_000)

        XCTAssertEqual(gate.check(.invalid), .invalid)
        XCTAssertEqual(gate.check(.indefinite), .invalid)
        XCTAssertEqual(gate.check(t1), .admit)
        gate.record(t1)

        XCTAssertEqual(gate.check(t1), .notAfterPrevious(previous: t1))
        XCTAssertEqual(gate.check(CMTime(seconds: 9.999, preferredTimescale: 1_000_000_000)), .notAfterPrevious(previous: t1))
        XCTAssertEqual(gate.check(t2), .admit)
        XCTAssertEqual(gate.rejectedCount, 4)
    }

    func testCaptureSizingRetinaUltrawideAndEvenFloor() {
        let mbpRetina = CaptureSizing.captureOutputSize(
            contentSize: CGSize(width: 1512, height: 949),
            pointPixelScale: 2
        )
        XCTAssertEqual(mbpRetina.width, 3024)
        XCTAssertEqual(mbpRetina.height, 1898)

        let ultrawide = CaptureSizing.captureOutputSize(
            contentSize: CGSize(width: 5120, height: 1440),
            pointPixelScale: 1
        )
        XCTAssertEqual(ultrawide.width, 3840)
        XCTAssertEqual(ultrawide.height, 1080)

        let odd = CaptureSizing.captureOutputSize(
            contentSize: CGSize(width: 1023, height: 767),
            pointPixelScale: 1
        )
        XCTAssertEqual(odd.width, 1022)
        XCTAssertEqual(odd.height, 766)
        XCTAssertEqual(CaptureSizing.defaultVideoBitrate(width: 1920, height: 1080, fps: 60), 12_441_600)
        XCTAssertEqual(CaptureSizing.videoKeyFrameInterval(fps: 60), 60)
    }

    func testVideoColorPropertiesMatchBT709() {
        XCTAssertEqual(
            CaptureVideoColor.captureYCbCrMatrix as String,
            CaptureVideoColor.videoColorProperties[AVVideoYCbCrMatrixKey]
        )
        XCTAssertEqual(CaptureVideoColor.videoColorProperties[AVVideoColorPrimariesKey], "ITU_R_709_2")
        XCTAssertEqual(CaptureVideoColor.videoColorProperties[AVVideoTransferFunctionKey], "ITU_R_709_2")
        XCTAssertEqual(CaptureVideoColor.videoColorProperties[AVVideoYCbCrMatrixKey], "ITU_R_709_2")
    }

    func testMicrophoneSelectionResolvesExactAndHandlesNoInput() {
        let devices = [
            (id: "BlackHole2ch_UID", name: "BlackHole 2ch"),
            (id: "BuiltInMicrophoneDevice", name: "MacBook Pro Microphone"),
        ]
        XCTAssertEqual(
            CaptureMicrophoneSelection.resolveCapture(
                supported: true,
                deviceID: "BlackHole2ch_UID",
                deviceName: "BlackHole 2ch",
                devices: devices
            ),
            .device("BlackHole2ch_UID")
        )
        XCTAssertEqual(
            CaptureMicrophoneSelection.resolveCapture(
                supported: true,
                deviceID: nil,
                deviceName: nil,
                devices: []
            ),
            .noInput
        )
        XCTAssertEqual(
            CaptureMicrophoneSelection.resolveCapture(
                supported: false,
                deviceID: "BlackHole2ch_UID",
                deviceName: nil,
                devices: devices
            ),
            .unsupported
        )
    }

    func testAudioTrackMixerDecodesMono24BitAndMixesWithSystemAudio() throws {
        let audioSink = RecordingAudioSink()
        let start = CMTime(seconds: 20.0, preferredTimescale: 48_000)
        let clock = TestClock(start)
        let mixer = CaptureAudioTrackMixer(
            input: audioSink,
            includesSystemAudio: true,
            includesMicrophone: true,
            microphoneGain: 1.0,
            clock: { clock.now }
        )
        mixer.beginTimeline(at: start)

        // 100 ms leading silence
        clock.advance(seconds: 0.1)
        mixer.tick()

        // System audio on left channel only, mono 24-bit mic on both channels
        let sysBuf = try makeFloatAudioBuffer(
            seconds: 0.2,
            channels: 2,
            nonInterleaved: true,
            left: 0.4,
            right: 0.0,
            at: clock.now
        )
        let micBuf = try makeMono24BitPackedMicBuffer(
            seconds: 0.2,
            amplitude: 0.25,
            at: clock.now
        )
        mixer.ingest(sysBuf, from: .system)
        mixer.ingest(micBuf, from: .microphone)
        clock.advance(seconds: 0.2)
        mixer.tick()

        // 100 ms trailing silence
        clock.advance(seconds: 0.1)
        mixer.finish(atSourceTime: clock.now)

        XCTAssertFalse(audioSink.buffers.isEmpty)
        XCTAssertEqual(audioSink.buffers.first?.presentationTimeStamp, start)
        let totalSamples = audioSink.buffers.reduce(0) { $0 + CMSampleBufferGetNumSamples($1) }
        let totalSec = Double(totalSamples) / 48_000.0
        XCTAssertEqual(totalSec, 0.4, accuracy: 0.015)

        // Verify strictly increasing contiguous timestamps across emitted chunks.
        for idx in 1..<audioSink.buffers.count {
            let prev = audioSink.buffers[idx - 1].presentationTimeStamp
            let curr = audioSink.buffers[idx].presentationTimeStamp
            XCTAssertGreaterThan(CMTimeCompare(curr, prev), 0)
        }
    }

    func testVoiceIsKeptApartFromSystemAudio() throws {
        let take = makeTempMP4URL(prefix: "apart")
        defer { CaptureSourceWav.removeTake(at: take) }
        let start = CMTime(seconds: 20.0, preferredTimescale: 48_000)
        let clock = TestClock(start)
        let mixer = CaptureAudioTrackMixer(
            input: RecordingAudioSink(),
            includesSystemAudio: true,
            includesMicrophone: true,
            microphoneGain: 1.0,
            take: take,
            clock: { clock.now }
        )
        mixer.beginTimeline(at: start)
        mixer.ingest(
            try makeFloatAudioBuffer(seconds: 0.2, channels: 2, nonInterleaved: true, left: 0.4, right: 0.4, at: clock.now),
            from: .system
        )
        mixer.ingest(try makeMono24BitPackedMicBuffer(seconds: 0.2, amplitude: 0.25, at: clock.now), from: .microphone)
        clock.advance(seconds: 0.2)
        mixer.finish(atSourceTime: clock.now)

        for (source, channels, level) in [("voice", 1, 0.25), ("system", 2, 0.4)] {
            let stem = take.deletingPathExtension().lastPathComponent
            let wav = try Data(contentsOf: take.deletingLastPathComponent().appendingPathComponent("\(stem)-\(source).wav"))
            // 0.2 s at 48 kHz PCM16: mono voice (19,200 B) and stereo system (38,400 B).
            let expectedBytes = 9_600 * channels * 2
            XCTAssertEqual(wav.count, 44 + expectedBytes, source)
            let wavChannels = wav.withUnsafeBytes { $0.loadUnaligned(fromByteOffset: 22, as: UInt16.self) }
            let wavRate = wav.withUnsafeBytes { $0.loadUnaligned(fromByteOffset: 24, as: UInt32.self) }
            XCTAssertEqual(Int(wavChannels), channels, source)
            XCTAssertEqual(Int(wavRate), 48_000, source)
            let peak = wav.dropFirst(44).withUnsafeBytes { raw in
                stride(from: 0, to: raw.count, by: 2).map { abs(Int(raw.loadUnaligned(fromByteOffset: $0, as: Int16.self))) }.max() ?? 0
            }
            XCTAssertEqual(Double(peak) / 32_767, level, accuracy: 0.01, source)
        }
    }

    func testCaptureAecReferenceWritesSystemWavWithoutMixingIntoMp4() throws {
        let take = makeTempMP4URL(prefix: "aecref")
        defer { CaptureSourceWav.removeTake(at: take) }
        let start = CMTime(seconds: 5.0, preferredTimescale: 48_000)
        let clock = TestClock(start)
        let sink = RecordingAudioSink()
        let mixer = CaptureAudioTrackMixer(
            input: sink,
            includesSystemAudio: false,
            includesMicrophone: true,
            microphoneGain: 1.0,
            take: take,
            captureAecReference: true,
            clock: { clock.now }
        )
        mixer.beginTimeline(at: start)
        mixer.ingest(
            try makeFloatAudioBuffer(seconds: 0.1, channels: 2, nonInterleaved: true, left: 0.6, right: 0.6, at: clock.now),
            from: .system
        )
        mixer.ingest(try makeMono24BitPackedMicBuffer(seconds: 0.1, amplitude: 0.0, at: clock.now), from: .microphone)
        clock.advance(seconds: 0.1)
        mixer.finish(atSourceTime: clock.now)

        let stem = take.deletingPathExtension().lastPathComponent
        let sysWav = try Data(contentsOf: take.deletingLastPathComponent().appendingPathComponent("\(stem)-system.wav"))
        XCTAssertEqual(sysWav.count, 44 + 4_800 * 4)
        let sysPeak = sysWav.dropFirst(44).withUnsafeBytes { raw in
            stride(from: 0, to: raw.count, by: 2).map { abs(Int(raw.loadUnaligned(fromByteOffset: $0, as: Int16.self))) }.max() ?? 0
        }
        XCTAssertGreaterThan(sysPeak, 10_000, "AEC reference -system.wav must contain system audio")
    }

    /// Regression test for #1788 / PR #1802:
    /// 44.1 kHz microphone buffers resampled to the 48 kHz mix timeline must align their
    /// endpoints on the 48 kHz grid (`endFrame - startFrame`) so contiguous 512-sample buffers
    /// produce zero 1-frame silent holes, while a genuine 1-sample source gap still survives.
    func testOffRate44100HzContiguousBuffersProduceZeroSilentFrameGaps() throws {
        let audioSink = RecordingAudioSink()
        let clock = TestClock(.zero)
        let mixer = CaptureAudioTrackMixer(
            input: audioSink,
            includesSystemAudio: false,
            includesMicrophone: true,
            microphoneGain: 1.0,
            clock: { clock.now }
        )
        mixer.beginTimeline(at: clock.now)

        // 512 frames at 44.1 kHz span ~557.28 frames at 48 kHz. Rounding each buffer length
        // independently to 557 left a 1-frame silent hole before the third contiguous buffer.
        for start in [0, 512, 1024, 1537] {
            mixer.ingest(
                try makeMono16BitIntegerMicBuffer(
                    frames: 512,
                    sampleRate: 44_100,
                    amplitude: 0.5,
                    at: CMTime(value: Int64(start), timescale: 44_100)
                ),
                from: .microphone
            )
        }
        clock.advance(seconds: 0.05)
        mixer.finish(atSourceTime: clock.now)

        let samples = try extractMixedPCM16Samples(from: audioSink.buffers)
        let channelCount = 2
        // First 3 buffers cover 48 kHz frames 0..<1672. The 4th starts at 1673,
        // leaving one genuine timestamp gap at frame 1672 that must survive conversion.
        XCTAssertGreaterThanOrEqual(samples.count, 1674 * channelCount)
        guard samples.count >= 1674 * channelCount else { return }
        let silentFrames = (0..<1672).filter { samples[$0 * channelCount] == 0 }
        XCTAssertEqual(silentFrames, [], "Contiguous 44.1 kHz buffers must not leave silent 1-frame holes")
        XCTAssertEqual(samples[1672 * channelCount], 0, "Genuine 1-sample timestamp gap must survive")
        XCTAssertNotEqual(samples[1673 * channelCount], 0)

        // Longer ~1.2 s contiguous 44.1 kHz stream (105 × 512 frames): previously ticked ~1/s.
        let longSink = RecordingAudioSink()
        let longClock = TestClock(.zero)
        let longMixer = CaptureAudioTrackMixer(
            input: longSink,
            includesSystemAudio: false,
            includesMicrophone: true,
            microphoneGain: 1.0,
            clock: { longClock.now }
        )
        longMixer.beginTimeline(at: longClock.now)
        for idx in 0..<105 {
            let startSamples = Int64(idx * 512)
            let pts = CMTime(value: startSamples, timescale: 44_100)
            longClock.set(pts)
            longMixer.ingest(
                try makeMono16BitIntegerMicBuffer(
                    frames: 512,
                    sampleRate: 44_100,
                    amplitude: 0.5,
                    at: pts
                ),
                from: .microphone
            )
        }
        let endTime = CMTime(value: Int64(105 * 512), timescale: 44_100)
        longClock.set(endTime)
        longMixer.finish(atSourceTime: endTime)

        let longSamples = try extractMixedPCM16Samples(from: longSink.buffers)
        let coveredFrames = longSamples.count / channelCount
        XCTAssertGreaterThan(coveredFrames, 55_000)
        let longSilent = (0..<coveredFrames).filter { longSamples[$0 * channelCount] == 0 }
        XCTAssertEqual(longSilent, [], "Continuous 1.2 s 44.1 kHz stream must have zero silent ticks")
        let report = longMixer.deliveryReport(for: .microphone)
        XCTAssertEqual(report.longestHoleSeconds, 0, accuracy: 1e-9)
        XCTAssertEqual(report.undeliveredSeconds, 0, accuracy: 1e-9)
    }

    // MARK: - Sample Buffer Fixture Helpers

    private func makeTempMP4URL(prefix: String) -> URL {
        FileManager.default.temporaryDirectory
            .appendingPathComponent("\(prefix)-\(UUID().uuidString).mp4")
    }

    private func waitUntilVideoInputReady(_ sink: CaptureWriterSink, timeoutSec: TimeInterval = 2.0) {
        let deadline = Date().addingTimeInterval(timeoutSec)
        while !sink.isVideoInputReady && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.002)
        }
    }

    private func attachScreenFrameStatus(_ frameStatus: SCFrameStatus, to sampleBuffer: CMSampleBuffer) {
        guard let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: true),
              CFArrayGetCount(attachments) > 0 else {
            XCTFail("Expected sample attachments array")
            return
        }
        let rawDict = CFArrayGetValueAtIndex(attachments, 0)
        let dict = unsafeBitCast(rawDict, to: CFMutableDictionary.self)
        let key = SCStreamFrameInfo.status.rawValue as CFString
        let val = NSNumber(value: frameStatus.rawValue)
        withExtendedLifetime((key, val)) {
            CFDictionarySetValue(
                dict,
                Unmanaged.passUnretained(key).toOpaque(),
                Unmanaged.passUnretained(val).toOpaque()
            )
        }
    }

    private func makeStatusOnlyScreenBuffer(
        pts: CMTime,
        status frameStatus: SCFrameStatus,
        dataReady: Bool = true
    ) throws -> CMSampleBuffer {
        var timing = CMSampleTimingInfo(
            duration: .invalid,
            presentationTimeStamp: pts,
            decodeTimeStamp: .invalid
        )
        var sampleBuffer: CMSampleBuffer?
        let createStatus = CMSampleBufferCreate(
            allocator: kCFAllocatorDefault,
            dataBuffer: nil,
            dataReady: dataReady,
            makeDataReadyCallback: nil,
            refcon: nil,
            formatDescription: nil,
            sampleCount: 1,
            sampleTimingEntryCount: 1,
            sampleTimingArray: &timing,
            sampleSizeEntryCount: 0,
            sampleSizeArray: nil,
            sampleBufferOut: &sampleBuffer
        )
        XCTAssertEqual(createStatus, noErr)
        let buffer = try XCTUnwrap(sampleBuffer)
        attachScreenFrameStatus(frameStatus, to: buffer)
        return buffer
    }

    private func makeVideoSampleBuffer(
        width: Int,
        height: Int,
        pixelFormat: OSType,
        pts: CMTime,
        duration: CMTime,
        frameIndex: Int,
        frameStatus: SCFrameStatus? = .complete
    ) throws -> CMSampleBuffer {
        let attrs: [CFString: Any] = [
            kCVPixelBufferIOSurfacePropertiesKey: [:] as [CFString: Any],
        ]
        var pixelBufferOut: CVPixelBuffer?
        let pbStatus = CVPixelBufferCreate(
            kCFAllocatorDefault,
            width,
            height,
            pixelFormat,
            attrs as CFDictionary,
            &pixelBufferOut
        )
        XCTAssertEqual(pbStatus, kCVReturnSuccess)
        let pixelBuffer = try XCTUnwrap(pixelBufferOut)

        CVPixelBufferLockBaseAddress(pixelBuffer, [])
        defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, []) }
        if CVPixelBufferIsPlanar(pixelBuffer) {
            if let yBase = CVPixelBufferGetBaseAddressOfPlane(pixelBuffer, 0) {
                let yBytes = CVPixelBufferGetHeightOfPlane(pixelBuffer, 0)
                    * CVPixelBufferGetBytesPerRowOfPlane(pixelBuffer, 0)
                memset(yBase, Int32(64 + (frameIndex * 11) % 160), yBytes)
            }
            if let uvBase = CVPixelBufferGetBaseAddressOfPlane(pixelBuffer, 1) {
                let uvBytes = CVPixelBufferGetHeightOfPlane(pixelBuffer, 1)
                    * CVPixelBufferGetBytesPerRowOfPlane(pixelBuffer, 1)
                memset(uvBase, 128, uvBytes)
            }
        } else if let base = CVPixelBufferGetBaseAddress(pixelBuffer) {
            let totalBytes = CVPixelBufferGetHeight(pixelBuffer) * CVPixelBufferGetBytesPerRow(pixelBuffer)
            memset(base, Int32(48 + (frameIndex * 9) % 160), totalBytes)
        }

        var formatDescOut: CMVideoFormatDescription?
        let fmtStatus = CMVideoFormatDescriptionCreateForImageBuffer(
            allocator: kCFAllocatorDefault,
            imageBuffer: pixelBuffer,
            formatDescriptionOut: &formatDescOut
        )
        XCTAssertEqual(fmtStatus, noErr)
        let formatDesc = try XCTUnwrap(formatDescOut)

        var timing = CMSampleTimingInfo(
            duration: pts.isValid ? duration : .invalid,
            presentationTimeStamp: pts,
            decodeTimeStamp: .invalid
        )
        var sampleBufferOut: CMSampleBuffer?
        let sbStatus = CMSampleBufferCreateReadyWithImageBuffer(
            allocator: kCFAllocatorDefault,
            imageBuffer: pixelBuffer,
            formatDescription: formatDesc,
            sampleTiming: &timing,
            sampleBufferOut: &sampleBufferOut
        )
        XCTAssertEqual(sbStatus, noErr)
        let buffer = try XCTUnwrap(sampleBufferOut)
        if let frameStatus {
            attachScreenFrameStatus(frameStatus, to: buffer)
        }
        return buffer
    }

    private func makeFloatAudioBuffer(
        seconds: Double,
        sampleRate: Int = 48_000,
        channels: Int,
        nonInterleaved: Bool,
        left: Float,
        right: Float,
        at presentationTime: CMTime
    ) throws -> CMSampleBuffer {
        let frameCount = max(1, Int((seconds * Double(sampleRate)).rounded()))
        let bytesPerSample = MemoryLayout<Float>.size
        var asbd = AudioStreamBasicDescription(
            mSampleRate: Float64(sampleRate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked
                | kAudioFormatFlagsNativeEndian
                | (nonInterleaved ? kAudioFormatFlagIsNonInterleaved : 0),
            mBytesPerPacket: UInt32(nonInterleaved ? bytesPerSample : bytesPerSample * channels),
            mFramesPerPacket: 1,
            mBytesPerFrame: UInt32(nonInterleaved ? bytesPerSample : bytesPerSample * channels),
            mChannelsPerFrame: UInt32(channels),
            mBitsPerChannel: 32,
            mReserved: 0
        )

        var formatDescOut: CMAudioFormatDescription?
        XCTAssertEqual(
            CMAudioFormatDescriptionCreate(
                allocator: kCFAllocatorDefault,
                asbd: &asbd,
                layoutSize: 0,
                layout: nil,
                magicCookieSize: 0,
                magicCookie: nil,
                extensions: nil,
                formatDescriptionOut: &formatDescOut
            ),
            noErr
        )
        let formatDesc = try XCTUnwrap(formatDescOut)

        var sampleBufferOut: CMSampleBuffer?
        XCTAssertEqual(
            CMAudioSampleBufferCreateWithPacketDescriptions(
                allocator: kCFAllocatorDefault,
                dataBuffer: nil,
                dataReady: false,
                makeDataReadyCallback: nil,
                refcon: nil,
                formatDescription: formatDesc,
                sampleCount: frameCount,
                presentationTimeStamp: presentationTime,
                packetDescriptions: nil,
                sampleBufferOut: &sampleBufferOut
            ),
            noErr
        )
        let buffer = try XCTUnwrap(sampleBufferOut)

        let planeCount = nonInterleaved ? channels : 1
        let planeBytes = nonInterleaved
            ? frameCount * bytesPerSample
            : frameCount * bytesPerSample * channels
        var planes: [UnsafeMutableRawPointer] = []
        for plane in 0..<planeCount {
            let mem = UnsafeMutableRawPointer.allocate(byteCount: planeBytes, alignment: 16)
            let floats = mem.bindMemory(to: Float.self, capacity: planeBytes / bytesPerSample)
            if nonInterleaved {
                let amp = plane == 0 ? left : right
                for frame in 0..<frameCount {
                    floats[frame] = amp * (frame % 2 == 0 ? 1 : -1)
                }
            } else {
                for frame in 0..<frameCount {
                    let sign: Float = frame % 2 == 0 ? 1 : -1
                    for ch in 0..<channels {
                        floats[frame * channels + ch] = (ch == 0 ? left : right) * sign
                    }
                }
            }
            planes.append(mem)
        }
        defer { planes.forEach { $0.deallocate() } }

        let bufferList = AudioBufferList.allocate(maximumBuffers: planeCount)
        defer { free(bufferList.unsafeMutablePointer) }
        for plane in 0..<planeCount {
            bufferList[plane] = AudioBuffer(
                mNumberChannels: UInt32(nonInterleaved ? 1 : channels),
                mDataByteSize: UInt32(planeBytes),
                mData: planes[plane]
            )
        }

        XCTAssertEqual(
            CMSampleBufferSetDataBufferFromAudioBufferList(
                buffer,
                blockBufferAllocator: kCFAllocatorDefault,
                blockBufferMemoryAllocator: kCFAllocatorDefault,
                flags: 0,
                bufferList: bufferList.unsafePointer
            ),
            noErr
        )
        XCTAssertEqual(CMSampleBufferSetDataReady(buffer), noErr)
        return buffer
    }

    private func makeMono24BitPackedMicBuffer(
        seconds: Double,
        sampleRate: Int = 48_000,
        amplitude: Float,
        at presentationTime: CMTime
    ) throws -> CMSampleBuffer {
        let frameCount = max(1, Int((seconds * Double(sampleRate)).rounded()))
        let bytesPerSample = 3
        var asbd = AudioStreamBasicDescription(
            mSampleRate: Float64(sampleRate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
            mBytesPerPacket: UInt32(bytesPerSample),
            mFramesPerPacket: 1,
            mBytesPerFrame: UInt32(bytesPerSample),
            mChannelsPerFrame: 1,
            mBitsPerChannel: 24,
            mReserved: 0
        )
        var formatDescOut: CMAudioFormatDescription?
        XCTAssertEqual(
            CMAudioFormatDescriptionCreate(
                allocator: kCFAllocatorDefault,
                asbd: &asbd,
                layoutSize: 0,
                layout: nil,
                magicCookieSize: 0,
                magicCookie: nil,
                extensions: nil,
                formatDescriptionOut: &formatDescOut
            ),
            noErr
        )
        let formatDesc = try XCTUnwrap(formatDescOut)

        var sampleBufferOut: CMSampleBuffer?
        XCTAssertEqual(
            CMAudioSampleBufferCreateWithPacketDescriptions(
                allocator: kCFAllocatorDefault,
                dataBuffer: nil,
                dataReady: false,
                makeDataReadyCallback: nil,
                refcon: nil,
                formatDescription: formatDesc,
                sampleCount: frameCount,
                presentationTimeStamp: presentationTime,
                packetDescriptions: nil,
                sampleBufferOut: &sampleBufferOut
            ),
            noErr
        )
        let buffer = try XCTUnwrap(sampleBufferOut)

        let totalBytes = frameCount * bytesPerSample
        let mem = UnsafeMutableRawPointer.allocate(byteCount: totalBytes, alignment: 16)
        defer { mem.deallocate() }
        let out = mem.assumingMemoryBound(to: UInt8.self)
        for frame in 0..<frameCount {
            let sign: Float = frame % 2 == 0 ? 1 : -1
            let scaled = Int32((amplitude * sign * 8_388_607.0).rounded())
            let raw = UInt32(bitPattern: scaled)
            out[frame * 3] = UInt8(raw & 0xFF)
            out[frame * 3 + 1] = UInt8((raw >> 8) & 0xFF)
            out[frame * 3 + 2] = UInt8((raw >> 16) & 0xFF)
        }

        let bufferList = AudioBufferList.allocate(maximumBuffers: 1)
        defer { free(bufferList.unsafeMutablePointer) }
        bufferList[0] = AudioBuffer(
            mNumberChannels: 1,
            mDataByteSize: UInt32(totalBytes),
            mData: mem
        )

        XCTAssertEqual(
            CMSampleBufferSetDataBufferFromAudioBufferList(
                buffer,
                blockBufferAllocator: kCFAllocatorDefault,
                blockBufferMemoryAllocator: kCFAllocatorDefault,
                flags: 0,
                bufferList: bufferList.unsafePointer
            ),
            noErr
        )
        XCTAssertEqual(CMSampleBufferSetDataReady(buffer), noErr)
        return buffer
    }

    private func makeMono16BitIntegerMicBuffer(
        frames frameCount: Int,
        sampleRate: Int,
        amplitude: Float,
        at presentationTime: CMTime
    ) throws -> CMSampleBuffer {
        let bytesPerSample = MemoryLayout<Int16>.size
        var asbd = AudioStreamBasicDescription(
            mSampleRate: Float64(sampleRate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
            mBytesPerPacket: UInt32(bytesPerSample),
            mFramesPerPacket: 1,
            mBytesPerFrame: UInt32(bytesPerSample),
            mChannelsPerFrame: 1,
            mBitsPerChannel: 16,
            mReserved: 0
        )
        var formatDescOut: CMAudioFormatDescription?
        XCTAssertEqual(
            CMAudioFormatDescriptionCreate(
                allocator: kCFAllocatorDefault,
                asbd: &asbd,
                layoutSize: 0,
                layout: nil,
                magicCookieSize: 0,
                magicCookie: nil,
                extensions: nil,
                formatDescriptionOut: &formatDescOut
            ),
            noErr
        )
        let formatDesc = try XCTUnwrap(formatDescOut)

        var sampleBufferOut: CMSampleBuffer?
        XCTAssertEqual(
            CMAudioSampleBufferCreateWithPacketDescriptions(
                allocator: kCFAllocatorDefault,
                dataBuffer: nil,
                dataReady: false,
                makeDataReadyCallback: nil,
                refcon: nil,
                formatDescription: formatDesc,
                sampleCount: frameCount,
                presentationTimeStamp: presentationTime,
                packetDescriptions: nil,
                sampleBufferOut: &sampleBufferOut
            ),
            noErr
        )
        let buffer = try XCTUnwrap(sampleBufferOut)

        var pcm = [Int16](repeating: 0, count: frameCount)
        for frame in 0..<frameCount {
            let sign: Float = frame % 2 == 0 ? 1 : -1
            pcm[frame] = Int16((amplitude * sign * 32_767.0).rounded())
        }
        let totalBytes = pcm.count * bytesPerSample
        try pcm.withUnsafeMutableBytes { raw in
            let base = try XCTUnwrap(raw.baseAddress)
            let bufferList = AudioBufferList.allocate(maximumBuffers: 1)
            defer { free(bufferList.unsafeMutablePointer) }
            bufferList[0] = AudioBuffer(
                mNumberChannels: 1,
                mDataByteSize: UInt32(totalBytes),
                mData: base
            )
            XCTAssertEqual(
                CMSampleBufferSetDataBufferFromAudioBufferList(
                    buffer,
                    blockBufferAllocator: kCFAllocatorDefault,
                    blockBufferMemoryAllocator: kCFAllocatorDefault,
                    flags: 0,
                    bufferList: bufferList.unsafePointer
                ),
                noErr
            )
        }
        XCTAssertEqual(CMSampleBufferSetDataReady(buffer), noErr)
        return buffer
    }

    private func extractMixedPCM16Samples(from buffers: [CMSampleBuffer]) throws -> [Int16] {
        var expectedPTS: CMTime?
        var allSamples: [Int16] = []
        for buffer in buffers {
            let pts = CMSampleBufferGetPresentationTimeStamp(buffer)
            let count = CMSampleBufferGetNumSamples(buffer)
            if let expectedPTS {
                XCTAssertEqual(CMTimeCompare(pts, expectedPTS), 0, "Emitted audio chunks must be contiguous")
            }
            expectedPTS = CMTimeAdd(pts, CMTime(value: Int64(count), timescale: 48_000))
            let block = try XCTUnwrap(CMSampleBufferGetDataBuffer(buffer))
            let byteLength = CMBlockBufferGetDataLength(block)
            var bytes = [UInt8](repeating: 0, count: byteLength)
            let status = bytes.withUnsafeMutableBytes { raw in
                CMBlockBufferCopyDataBytes(
                    block,
                    atOffset: 0,
                    dataLength: byteLength,
                    destination: raw.baseAddress!
                )
            }
            XCTAssertEqual(status, kCMBlockBufferNoErr)
            bytes.withUnsafeBytes { raw in
                let ints = raw.bindMemory(to: Int16.self)
                allSamples.append(contentsOf: ints)
            }
        }
        return allSamples
    }
}

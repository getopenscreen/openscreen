import AppKit
import AVFoundation
import COpenScreenCore
import CoreGraphics
import CoreVideo
import Foundation
import OpenScreenCoreBridge
import QuartzCore
import SwiftUI

/// Non-blocking async VideoToolbox hardware video decoder with:
/// - Zero main-thread blocking (`submitTarget` returns in < 0.05ms with cached or last valid `CVPixelBuffer`)
/// - Latest-wins coalesced background scrub worker (`AVAssetImageGenerator` keyframe-fast while scrubbing, exact on settle)
/// - 64-frame LRU `CVPixelBuffer` cache (IOSurface/Metal compatible)
/// - Continuous `AVPlayer` + `AVPlayerItemVideoOutput` zero-copy playback path (only seeks on >150ms drift)
/// - EOF frame hold (never flashes black at end of clip)
/// - Full `os_perf_record_video_decode` (`videotoolbox`) telemetry reporting
public final class ZeroCopyPreviewPlayer: ObservableObject, @unchecked Sendable {
    private let lock = NSLock()
    private let decodeQueue = DispatchQueue(label: "com.getopenscreen.video.hwdecode", qos: .userInteractive)

    // Playback zero-copy AVPlayerItemVideoOutput
    private var player: AVPlayer?
    private var videoOutput: AVPlayerItemVideoOutput?
    private var asset: AVURLAsset?
    private var scrubGenerator: AVAssetImageGenerator?
    private var exactGenerator: AVAssetImageGenerator?
    private var loadedPath: String?
    private var assetDurationSec: Double = 0

    // Latest-wins coalesced scrub request state
    private var pendingRequest: (sourceSec: Double, keyframeFast: Bool)?
    private var workerScheduled: Bool = false

    // 64-frame LRU cache (quantized to 1/30s buckets) + EOF-held last valid frame
    private var frameCache: [Int: CVPixelBuffer] = [:]
    private var cacheOrder: [Int] = []
    private let maxCacheFrames = 64
    private var lastValidPixelBuffer: CVPixelBuffer?
    private var lastDecodedSourceSec: Double = -1

    @Published public var previewFrameImage: NSImage?
    public var perfTelemetry: OpenScreenPerfTelemetry?
    private var requestedStillBucket: Int?

    public func pausedImage(path: String?) -> NSImage? {
        lock.lock()
        defer { lock.unlock() }
        return path != nil && loadedPath == path ? previewFrameImage : nil
    }

    public init(perfTelemetry: OpenScreenPerfTelemetry? = nil) {
        self.perfTelemetry = perfTelemetry
    }

    public var hasHeldFrame: Bool {
        lock.lock()
        defer { lock.unlock() }
        return lastValidPixelBuffer != nil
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
        scrubGenerator = nil
        exactGenerator = nil
        requestedStillBucket = nil
        lastValidPixelBuffer = nil
        lastDecodedSourceSec = -1
        frameCache.removeAll()
        cacheOrder.removeAll()
        pendingRequest = nil
        lock.unlock()

        previous?.pause()
        DispatchQueue.main.async { [weak self] in self?.previewFrameImage = nil }
        guard let path, !path.isEmpty else { return }
        let url = URL(fileURLWithPath: path)
        guard FileManager.default.fileExists(atPath: url.path) else {
            lock.lock()
            player = nil
            videoOutput = nil
            asset = nil
            scrubGenerator = nil
            exactGenerator = nil
            lock.unlock()
            return
        }

        let urlAsset = AVURLAsset(url: url, options: [AVURLAssetPreferPreciseDurationAndTimingKey: true])
        let item = AVPlayerItem(asset: urlAsset)
        let attrs: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferMetalCompatibilityKey as String: true,
        ]
        let output = AVPlayerItemVideoOutput(pixelBufferAttributes: attrs)
        item.add(output)
        let avPlayer = AVPlayer(playerItem: item)
        avPlayer.isMuted = true
        avPlayer.automaticallyWaitsToMinimizeStalling = false

        let fastGen = AVAssetImageGenerator(asset: urlAsset)
        fastGen.appliesPreferredTrackTransform = true
        fastGen.requestedTimeToleranceBefore = CMTime(seconds: 0.35, preferredTimescale: 600)
        fastGen.requestedTimeToleranceAfter = CMTime(seconds: 0.35, preferredTimescale: 600)

        let exactGen = AVAssetImageGenerator(asset: urlAsset)
        exactGen.appliesPreferredTrackTransform = true
        exactGen.requestedTimeToleranceBefore = CMTime(seconds: 0.02, preferredTimescale: 600)
        exactGen.requestedTimeToleranceAfter = CMTime(seconds: 0.02, preferredTimescale: 600)

        let durSec = CMTimeGetSeconds(urlAsset.duration)

        lock.lock()
        self.asset = urlAsset
        self.player = avPlayer
        self.videoOutput = output
        self.scrubGenerator = fastGen
        self.exactGenerator = exactGen
        self.assetDurationSec = durSec.isFinite && durSec > 0 ? durSec : 0
        lock.unlock()

        // Pre-warm frame 0 asynchronously on decode queue
        enqueueAsyncDecode(sourceSec: 0.0, keyframeFast: false)
    }

    public func syncPlaybackTransport(playing: Bool, sourceSec: Double, rate: Double) {
        lock.lock()
        let avPlayer = player
        let dur = assetDurationSec
        lock.unlock()
        guard let avPlayer else { return }

        let safeSec = dur > 0 ? min(max(0, sourceSec), max(0, dur - 0.03)) : max(0, sourceSec)
        if playing {
            let currentSec = CMTimeGetSeconds(avPlayer.currentTime())
            if !currentSec.isFinite || abs(currentSec - safeSec) > 0.16 {
                let target = CMTime(seconds: safeSec, preferredTimescale: 600)
                avPlayer.seek(to: target, toleranceBefore: CMTime(seconds: 0.05, preferredTimescale: 600), toleranceAfter: CMTime(seconds: 0.05, preferredTimescale: 600))
            }
            let targetRate = Float(max(0.25, min(4.0, rate)))
            if abs(avPlayer.rate - targetRate) > 0.01 {
                avPlayer.rate = targetRate
            }
        } else if avPlayer.rate != 0 {
            avPlayer.pause()
        }
    }

    /// Non-blocking frame fetch for both playback and high-frequency scrubbing.
    /// Returns immediately (< 0.2ms) with zero-copy `AVPlayerItemVideoOutput` buffer, LRU cache hit,
    /// or EOF-held `lastValidPixelBuffer`, while coalescing scrub decode requests onto `decodeQueue`.
    public func copyPixelBuffer(
        atSourceSec sourceSec: Double,
        playing: Bool = false,
        scrubbing: Bool = false
    ) -> CVPixelBuffer? {
        let t0 = CACurrentMediaTime()
        lock.lock()
        let avPlayer = player
        let output = videoOutput
        let dur = assetDurationSec
        let held = lastValidPixelBuffer
        let bucket = Int((max(0, sourceSec) * 30.0).rounded())
        let cached = frameCache[bucket]
        let requestStill = !playing && !scrubbing && requestedStillBucket != bucket
        requestedStillBucket = playing || scrubbing ? nil : bucket
        let perf = perfTelemetry
        lock.unlock()

        let clampedSec = dur > 0 ? min(max(0, sourceSec), max(0, dur - 0.03)) : max(0, sourceSec)

        // 1. Active playback path: non-blocking zero-copy IOSurface fetch from AVPlayerItemVideoOutput
        if playing && !scrubbing, let avPlayer, let output {
            let itemTime = output.itemTime(forHostTime: CACurrentMediaTime())
            let lookupTime = (itemTime.isValid && itemTime.isNumeric)
                ? itemTime
                : CMTime(seconds: clampedSec, preferredTimescale: 600)
            if output.hasNewPixelBuffer(forItemTime: lookupTime),
               let fresh = output.copyPixelBuffer(forItemTime: lookupTime, itemTimeForDisplay: nil) {
                let decodeMs = (CACurrentMediaTime() - t0) * 1000.0
                storeFrame(fresh, bucket: bucket, sourceSec: clampedSec)
                perf?.recordVideoDecode(
                    decodeMs: decodeMs,
                    cacheHit: false,
                    keyframePreview: false,
                    isHardware: true,
                    backend: "videotoolbox"
                )
                return fresh
            }
            // Fallback to current player time if host-time buffer already presented
            let curTime = avPlayer.currentTime()
            if curTime.isValid && curTime.isNumeric,
               let fresh = output.copyPixelBuffer(forItemTime: curTime, itemTimeForDisplay: nil) {
                storeFrame(fresh, bucket: bucket, sourceSec: clampedSec)
                return fresh
            }
            // If near EOF or between frames, hold last valid frame (never flash black)
            if let cached {
                return cached
            }
            if held == nil {
                enqueueAsyncDecode(sourceSec: clampedSec, keyframeFast: true)
            }
            return held
        }

        // Cached pixel buffers can be from a playback or scrub frame. The
        // paused SwiftUI layer still needs an exact image at the new playhead.
        if requestStill { enqueueAsyncDecode(sourceSec: clampedSec, keyframeFast: false, force: true) }
        // 2. Scrub / Paused Seek path: instant LRU cache hit OR latest-wins async background decode
        if let cached {
            let decodeMs = (CACurrentMediaTime() - t0) * 1000.0
            perf?.recordVideoDecode(
                decodeMs: decodeMs,
                cacheHit: true,
                keyframePreview: scrubbing,
                isHardware: true,
                backend: "videotoolbox"
            )
            return cached
        }

        // Cache miss: schedule latest-wins async decode on background worker (zero main-thread block!)
        if !requestStill { enqueueAsyncDecode(sourceSec: clampedSec, keyframeFast: scrubbing) }
        return held
    }

    /// Synchronous warm-decode helper used by offline benchmarks/tests to verify decoded pixel buffer availability.
    public func decodeSynchronouslyForBenchmark(atSourceSec sourceSec: Double, keyframeFast: Bool) -> CVPixelBuffer? {
        decodeQueue.sync {
            performDecode(sourceSec: sourceSec, keyframeFast: keyframeFast)
        }
    }

    private func storeFrame(_ pb: CVPixelBuffer, bucket: Int, sourceSec: Double) {
        lock.lock()
        lastValidPixelBuffer = pb
        lastDecodedSourceSec = sourceSec
        if frameCache[bucket] == nil {
            cacheOrder.append(bucket)
            if cacheOrder.count > maxCacheFrames {
                let evicted = cacheOrder.removeFirst()
                frameCache.removeValue(forKey: evicted)
            }
        }
        frameCache[bucket] = pb
        lock.unlock()
    }

    private func enqueueAsyncDecode(sourceSec: Double, keyframeFast: Bool, force: Bool = false) {
        lock.lock()
        if !force && abs(sourceSec - lastDecodedSourceSec) < 0.016 && lastValidPixelBuffer != nil && pendingRequest == nil {
            lock.unlock()
            return
        }
        // Latest-wins coalescing: overwrite any older unstarted scrub target
        pendingRequest = (sourceSec, keyframeFast)
        if workerScheduled {
            lock.unlock()
            return
        }
        workerScheduled = true
        lock.unlock()

        decodeQueue.async { [weak self] in
            self?.drainDecodeLoop()
        }
    }

    private func drainDecodeLoop() {
        while true {
            lock.lock()
            guard let req = pendingRequest else {
                workerScheduled = false
                lock.unlock()
                return
            }
            pendingRequest = nil
            lock.unlock()

            _ = performDecode(sourceSec: req.sourceSec, keyframeFast: req.keyframeFast)
        }
    }

    @discardableResult
    private func performDecode(sourceSec: Double, keyframeFast: Bool) -> CVPixelBuffer? {
        let t0 = CACurrentMediaTime()
        lock.lock()
        let gen = keyframeFast ? scrubGenerator : exactGenerator
        let path = loadedPath
        let dur = assetDurationSec
        let perf = perfTelemetry
        lock.unlock()

        guard let gen else { return nil }
        let safeSec = dur > 0 ? min(max(0, sourceSec), max(0, dur - 0.03)) : max(0, sourceSec)
        let bucket = Int((safeSec * 30.0).rounded())
        let cmTime = CMTime(seconds: safeSec, preferredTimescale: 600)

        guard let cgImage = try? gen.copyCGImage(at: cmTime, actualTime: nil),
              let pb = Self.makeMetalCompatiblePixelBuffer(from: cgImage) else {
            return nil
        }
        let decodeMs = (CACurrentMediaTime() - t0) * 1000.0
        lock.lock()
        let current = loadedPath == path
        lock.unlock()
        guard current else { return nil }
        storeFrame(pb, bucket: bucket, sourceSec: safeSec)
        if !keyframeFast {
            let img = NSImage(cgImage: cgImage, size: NSSize(width: cgImage.width, height: cgImage.height))
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.lock.lock()
                let current = self.loadedPath == path
                self.lock.unlock()
                if current { self.previewFrameImage = img }
            }
        }
        perf?.recordVideoDecode(
            decodeMs: decodeMs,
            cacheHit: false,
            keyframePreview: keyframeFast,
            isHardware: true,
            backend: "videotoolbox"
        )
        return pb
    }

    private static func makeMetalCompatiblePixelBuffer(from cgImage: CGImage) -> CVPixelBuffer? {
        let width = cgImage.width
        let height = cgImage.height
        guard width > 0, height > 0 else { return nil }
        let attrs: [String: Any] = [
            kCVPixelBufferCGImageCompatibilityKey as String: true,
            kCVPixelBufferCGBitmapContextCompatibilityKey as String: true,
            kCVPixelBufferMetalCompatibilityKey as String: true,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:],
        ]
        var pbOut: CVPixelBuffer?
        let status = CVPixelBufferCreate(
            kCFAllocatorDefault,
            width,
            height,
            kCVPixelFormatType_32BGRA,
            attrs as CFDictionary,
            &pbOut
        )
        guard status == kCVReturnSuccess, let pb = pbOut else { return nil }
        CVPixelBufferLockBaseAddress(pb, [])
        defer { CVPixelBufferUnlockBaseAddress(pb, []) }
        guard let base = CVPixelBufferGetBaseAddress(pb) else { return nil }
        let bytesPerRow = CVPixelBufferGetBytesPerRow(pb)
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
        guard let ctx = CGContext(
            data: base,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: bytesPerRow,
            space: colorSpace,
            bitmapInfo: bitmapInfo
        ) else {
            return nil
        }
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))
        return pb
    }
}

/// A single frame calculation for the paused image, the Metal transport and
/// hit testing. Camera coordinates are relative to the background canvas.
struct PreviewStageLayout {
    let canvas: CGSize
    let screen: CGRect
    let border: CGFloat
    let camera: CGRect

    init(size: CGSize, composition comp: EditorCompositionSettings, clip: TimelinePreview.Clip? = nil) {
        let videoAspect: CGFloat = {
            switch comp.aspectRatio {
            case "16:10": return 16.0 / 10.0
            case "9:16": return 9.0 / 16.0
            case "1:1": return 1.0
            case "4:3": return 4.0 / 3.0
            default: return 16.0 / 9.0
            }
        }()
        // Even border ratio relative to video width (at padding=45, border ≈ 0.0626 * videoW -> 683x417 around 607x342)
        let borderRatio = max(0.0, min(0.20, CGFloat(comp.padding) * 0.00139))
        let canvasAspect = (1.0 + 2.0 * borderRatio) / ((1.0 / videoAspect) + 2.0 * borderRatio)
        let availW = max(1, size.width)
        let availH = max(1, size.height)
        let canvasW = min(availW, availH * canvasAspect)
        let canvasH = canvasW / canvasAspect
        var videoW = canvasW / (1.0 + 2.0 * borderRatio)
        var videoH = videoW / videoAspect
        let borderPx = (canvasW - videoW) * 0.5
        // Fit the source or its crop inside the original slot without
        // stretching it or changing the background and camera frames.
        if let aspect = clip?.croppedAspect {
            videoW = min(videoW, videoH * aspect)
            videoH = videoW / aspect
        }
        canvas = CGSize(width: canvasW, height: canvasH)
        screen = CGRect(x: (availW - videoW) * 0.5, y: (availH - videoH) * 0.5, width: videoW, height: videoH)
        border = borderPx
        let pipDiam = min(min(canvasW, canvasH), max(1, min(canvasW, canvasH) * CGFloat(comp.webcamSize)))
        let margin = min(10, max(0, (min(canvasW, canvasH) - pipDiam) * 0.5))
        let pipX: CGFloat = {
            switch comp.webcamAnchor {
            case "TopLeft", "Left", "BottomLeft": return margin
            case "Top", "Bottom": return (canvasW - pipDiam) * 0.5
            default: return canvasW - pipDiam - margin
            }
        }()
        let pipY: CGFloat = {
            switch comp.webcamAnchor {
            case "TopLeft", "Top", "TopRight": return margin
            case "Left", "Right": return (canvasH - pipDiam) * 0.5
            default: return canvasH - pipDiam - margin
            }
        }()
        camera = CGRect(x: pipX, y: pipY, width: pipDiam, height: pipDiam)
    }

    var viewport: OsViewportRect {
        OsViewportRect(x: Float(screen.minX), y: Float(screen.minY),
                       width: Float(screen.width), height: Float(screen.height), scale: 1)
    }

    var screenOrigin: CGPoint {
        CGPoint(x: (canvas.width - screen.width) / 2, y: (canvas.height - screen.height) / 2)
    }

    var normalizedCamera: SIMD4<Float> {
        SIMD4(Float((camera.minX - screenOrigin.x) / screen.width),
              Float((camera.minY - screenOrigin.y) / screen.height),
              Float(camera.width / screen.width), Float(camera.height / screen.height))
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
        if comp.editableCursorEnabled && controller.hasRecordedCursor {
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
        return params
    }

    public static func build(from controller: AppDocumentController, stageSize: CGSize = CGSize(width: 1280, height: 720)) -> MetalSceneRenderParams {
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

        if controller.previewClip?.camera != nil && (comp.layoutPreset == .pictureInPicture || comp.layoutPreset == .cameraOnly) {
            params.webcamRectNorm = PreviewStageLayout(size: stageSize, composition: comp, clip: controller.previewClip).normalizedCamera
        } else {
            params.webcamRectNorm = .zero
        }
        params.webcamShape = {
            switch comp.webcamShape {
            case .circle: return 0
            case .rounded: return 1
            case .square: return 2
            }
        }()
        params.webcamMirror = comp.webcamMirror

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
    @Binding var viewportRect: OsViewportRect

    public init(
        controller: AppDocumentController,
        previewPlayer: ZeroCopyPreviewPlayer,
        cameraPlayer: ZeroCopyPreviewPlayer,
        webcam: WebcamCaptureManager,
        viewportRect: Binding<OsViewportRect>
    ) {
        self.controller = controller
        self.previewPlayer = previewPlayer
        self.cameraPlayer = cameraPlayer
        self.webcam = webcam
        self._viewportRect = viewportRect
    }

    public func makeNSView(context: Context) -> MetalZeroCopyHostView {
        let host = MetalZeroCopyHostView(frame: .zero)
        previewPlayer.perfTelemetry = controller.perfTelemetry
        host.stageViewport = { size in
            PreviewStageLayout(size: size, composition: controller.composition, clip: controller.previewClip).viewport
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
                    host.submitZeroCopyScene(screenBuffer: nil, webcamBuffer: nil, params: MetalSceneParamsBuilder.build(from: controller, stageSize: host.bounds.size))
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
                let params = MetalSceneParamsBuilder.build(from: controller, stageSize: host.bounds.size)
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
            host?.renderCurrentFrame()
        }
        return host
    }

    public func updateNSView(_ nsView: MetalZeroCopyHostView, context: Context) {
        previewPlayer.perfTelemetry = controller.perfTelemetry
        nsView.needsLayout = true
    }
}

/// Complete Zero-Copy Preview Stage with interactive zoom reticle, annotations, and webcam PiP overlays.
public struct MetalPreviewContainerView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var webcam: WebcamCaptureManager
    @StateObject private var previewPlayer = ZeroCopyPreviewPlayer()
    @StateObject private var cameraPlayer = ZeroCopyPreviewPlayer()
    @State private var viewportRect = OsViewportRect(x: 0, y: 0, width: 640, height: 360, scale: 1)

    @MainActor
    public init(controller: AppDocumentController, webcam: WebcamCaptureManager = .shared) {
        self.controller = controller
        self.webcam = webcam
    }

    public var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .topLeading) {
                composedStaticStageView(in: geo.size)

                MetalZeroCopyCanvasRepresentable(
                    controller: controller,
                    previewPlayer: previewPlayer,
                    cameraPlayer: cameraPlayer,
                    webcam: webcam,
                    viewportRect: $viewportRect
                )
                .frame(width: geo.size.width, height: geo.size.height)
                .opacity((controller.playing || controller.isScrubbing) ? 1.0 : 0.001)

                if let plan = controller.previewPlan, let words = plan.caption(at: controller.timelineSec) {
                    let style = plan.style
                    Text(words)
                        .font(.system(size: max(11, geo.size.height * style.fontSize / 1080),
                                      weight: style.fontWeight == "bold" ? .bold : .regular))
                        .multilineTextAlignment(.center)
                        .foregroundStyle(Color(hex: style.color))
                        .padding(.horizontal, 12).padding(.vertical, 5)
                        .background(Color(hex: style.backgroundColor).opacity(style.backgroundEnabled ? style.backgroundOpacity : 0),
                                    in: RoundedRectangle(cornerRadius: 6))
                        .padding(.horizontal, 36)
                        .padding(.bottom, geo.size.height * 0.095)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
                        .allowsHitTesting(false)
                }

                // Interactive Overlay Handles aligned to C-ABI OsViewportRect
                ZStack(alignment: .topLeading) {
                    if controller.document.assets.isEmpty {
                        emptyStageHint
                    }

                    ForEach(controller.activeAnnotations(at: controller.timelineSec)) { ann in
                        annotationOverlayView(ann)
                    }
                }
                .frame(width: max(1, CGFloat(viewportRect.width)), height: max(1, CGFloat(viewportRect.height)))
                .offset(x: CGFloat(viewportRect.x), y: CGFloat(viewportRect.y))
            }
        }
    }

    /// Exact Legacy v2.5.0 even-border composition framing:
    /// `VideoFrame` (16:9) sits centered inside `PreviewFrame` with equal border `pad` on all 4 sides
    /// (`607×342` inside `683×417` at `padding=45` → aspect `1.6379:1`), plus rounded bezel, shadow,
    /// bottom-right webcam PiP circle, editable arrow cursor, and selection zoom rectangle (`17_selection_zoom`).
    private func composedStaticStageView(in size: CGSize) -> some View {
        let comp = controller.composition
        let layout = PreviewStageLayout(size: size, composition: comp, clip: controller.previewClip)
        let canvasW = layout.canvas.width
        let canvasH = layout.canvas.height
        let videoW = layout.screen.width
        let videoH = layout.screen.height
        let screen = MetalSceneParamsBuilder.screen(from: controller)
        let transform = PausedScreenTransform(uv: screen.screenUV, size: layout.screen.size)
        let radius = CGFloat(max(0, min(28, comp.cornerRadius)))
        let isZoomSelected: Bool = {
            if case .zoom = controller.selection { return true }
            return false
        }()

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
                .blur(radius: CGFloat(comp.backgroundBlur) * 16.0)

                // 2. Even-bordered rounded screen recording frame (`607×342` inside `683×417`)
                ZStack(alignment: .topLeading) {
                    if let frameImg = previewPlayer.pausedImage(path: controller.previewClip?.path) {
                        Image(nsImage: frameImg)
                            .resizable()
                            .aspectRatio(controller.previewClip?.cropRegion == nil ? nil : videoW / videoH, contentMode: .fill)
                            .frame(width: videoW, height: videoH)
                            .scaleEffect(transform.scale)
                            .offset(transform.offset)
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

                    // 4. Zoom Focus Framing Box when Zoom pill is selected (`17_selection_zoom.png`)
                    if isZoomSelected, let zoom = selectedOrActiveZoom {
                        let scale = max(1.05, CGFloat(zoom.effectiveScale))
                        let boxW = videoW / scale
                        let boxH = videoH / scale
                        let cx = CGFloat(zoom.focus.cx) * videoW
                        let cy = CGFloat(zoom.focus.cy) * videoH
                        RoundedRectangle(cornerRadius: 6)
                            .fill(Color(hex: "#34B27B").opacity(0.20))
                            .overlay(
                                RoundedRectangle(cornerRadius: 6)
                                    .stroke(Color(hex: "#34B27B").opacity(0.85), lineWidth: 1.5)
                            )
                            .frame(width: boxW, height: boxH)
                            .position(x: cx, y: cy)
                            .gesture(
                                DragGesture()
                                    .onChanged { value in
                                        let nx = min(1.0, max(0.0, Double(value.location.x / max(1, videoW))))
                                        let ny = min(1.0, max(0.0, Double(value.location.y / max(1, videoH))))
                                        controller.mutate { doc in
                                            if let idx = doc.zoomRanges.firstIndex(where: { $0.id == zoom.id }) {
                                                doc.zoomRanges[idx].focus = ZoomFocusModel(cx: nx, cy: ny)
                                            }
                                        }
                                    }
                            )
                    }
                }
                .offset(x: layout.screenOrigin.x, y: layout.screenOrigin.y)

                // 5. Webcam PiP overlay (`webcam.mp4` circular/rounded frame at bottom-right)
                if comp.layoutPreset == .pictureInPicture || comp.layoutPreset == .cameraOnly,
                   let camImg = cameraPlayer.pausedImage(path: controller.previewClip?.camera) {
                    let pipDiam = layout.camera.width
                    let pipCorner = pipDiam * (comp.webcamShape == .circle ? 0.5 : comp.webcamShape == .rounded ? 0.32 : 0)
                    Image(nsImage: camImg)
                        .resizable()
                        .scaledToFill()
                        .scaleEffect(x: comp.webcamMirror ? -1 : 1, y: 1)
                        .frame(width: pipDiam, height: pipDiam)
                        .clipShape(RoundedRectangle(cornerRadius: pipCorner))
                        .shadow(color: .black.opacity(0.45), radius: 8, y: 4)
                        .offset(x: layout.camera.minX, y: layout.camera.minY)
                }
            }
            .frame(width: canvasW, height: canvasH)
            .clipShape(RoundedRectangle(cornerRadius: 16))
            .shadow(color: Color.black.opacity(0.42), radius: 22, y: 10)
        }
        .frame(width: size.width, height: size.height)
    }

    private var emptyStageHint: some View {
        VStack(spacing: 8) {
            OpenScreenBrandMark(size: 40)
            Text("Metal Zero-Copy Stage Ready")
                .font(.headline)
                .foregroundStyle(.white)
            Text("CAMetalLayer · 5-Pass MSL Shaders · VideoToolbox · 1.00x Master Clock")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var selectedOrActiveZoom: AxcutZoomRegionModel? {
        if case let .zoom(id) = controller.selection {
            return controller.document.zoomRanges.first(where: { $0.id == id })
        }
        return controller.activeZoom(at: controller.timelineSec)
    }

    private func zoomFocusReticle(_ zoom: AxcutZoomRegionModel) -> some View {
        let w = max(1, CGFloat(viewportRect.width))
        let h = max(1, CGFloat(viewportRect.height))
        let px = CGFloat(zoom.focus.cx) * w
        let py = CGFloat(zoom.focus.cy) * h
        let isSelected = controller.selection == .zoom(id: zoom.id)

        return ZStack {
            Circle()
                .stroke(isSelected ? Color.blue : Color.blue.opacity(0.75), lineWidth: 2)
                .background(Circle().fill(Color.blue.opacity(0.18)))
                .frame(width: 44, height: 44)
            Image(systemName: "plus")
                .font(.caption.weight(.bold))
                .foregroundStyle(.white)
            Text(String(format: "%.2fx", zoom.effectiveScale))
                .font(.caption2.weight(.semibold))
                .padding(.horizontal, 5)
                .padding(.vertical, 2)
                .background(Color.blue, in: Capsule())
                .foregroundStyle(.white)
                .offset(y: 30)
        }
        .position(x: px, y: py)
        .gesture(
            DragGesture()
                .onChanged { value in
                    let nx = min(1.0, max(0.0, Double(value.location.x / w)))
                    let ny = min(1.0, max(0.0, Double(value.location.y / h)))
                    controller.mutate { doc in
                        if let idx = doc.zoomRanges.firstIndex(where: { $0.id == zoom.id }) {
                            doc.zoomRanges[idx].focus = ZoomFocusModel(cx: nx, cy: ny)
                        }
                    }
                    controller.selection = .zoom(id: zoom.id)
                }
        )
    }

    private func annotationOverlayView(_ ann: AxcutAnnotationRegionModel) -> some View {
        let w = max(1, CGFloat(viewportRect.width))
        let h = max(1, CGFloat(viewportRect.height))
        let boxW = max(48, CGFloat(ann.size.width / 100.0) * w)
        let boxH = max(28, CGFloat(ann.size.height / 100.0) * h)
        let centerX = CGFloat(ann.position.x / 100.0) * w + boxW * 0.5
        let centerY = CGFloat(ann.position.y / 100.0) * h + boxH * 0.5
        let isSelected = controller.selection == .annotation(id: ann.id)

        return Group {
            switch ann.type {
            case .text:
                Text(ann.textContent ?? ann.content)
                    .font(.system(size: max(12, CGFloat(ann.style.fontSize) * 0.55), weight: .bold))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .frame(width: boxW, height: boxH)
            case .figure:
                Image(systemName: "arrow.right")
                    .font(.title.weight(.bold))
                    .foregroundStyle(Color(hex: ann.figureData?.color ?? "#10b981"))
                    .frame(width: boxW, height: boxH)
            case .blur:
                Color.clear.frame(width: boxW, height: boxH)
            case .image:
                Image(systemName: "photo")
                    .foregroundStyle(.white)
                    .frame(width: boxW, height: boxH)
            }
        }
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .stroke(isSelected ? Color.yellow : Color.clear, lineWidth: 2)
        )
        .position(x: centerX, y: centerY)
        .onTapGesture {
            controller.selection = .annotation(id: ann.id)
        }
        .gesture(
            DragGesture()
                .onChanged { value in
                    let nx = min(95.0, max(0.0, Double((value.location.x - boxW * 0.5) / w) * 100.0))
                    let ny = min(95.0, max(0.0, Double((value.location.y - boxH * 0.5) / h) * 100.0))
                    controller.mutate { doc in
                        if let idx = doc.annotations.firstIndex(where: { $0.id == ann.id }) {
                            doc.annotations[idx].position = Point2DModel(x: nx, y: ny)
                        }
                    }
                    controller.selection = .annotation(id: ann.id)
                }
        )
    }

    private var webcamPiPOverlay: some View {
        let w = max(1, CGFloat(viewportRect.width))
        let h = max(1, CGFloat(viewportRect.height))
        let size = max(64, min(w, h) * CGFloat(controller.composition.webcamSize))
        let px = CGFloat(controller.composition.webcamNormalizedX) * w
        let py = CGFloat(controller.composition.webcamNormalizedY) * h

        return Color.clear
            .frame(width: size, height: size)
            .contentShape(Rectangle())
            .overlay(
                RoundedRectangle(cornerRadius: controller.composition.webcamShape == .circle ? size * 0.5 : 14)
                    .stroke(Color.white.opacity(0.22), lineWidth: 1)
            )
            .position(x: px, y: py)
            .gesture(
                DragGesture()
                    .onChanged { value in
                        controller.composition.webcamNormalizedX = min(0.95, max(0.05, Double(value.location.x / w)))
                        controller.composition.webcamNormalizedY = min(0.95, max(0.05, Double(value.location.y / h)))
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

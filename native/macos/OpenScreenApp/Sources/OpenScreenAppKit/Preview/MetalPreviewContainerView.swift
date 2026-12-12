import AppKit
import AVFoundation
import COpenScreenCore
import CoreVideo
import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// Bridges `AVPlayerItemVideoOutput` zero-copy `CVPixelBuffer`s directly into `MetalZeroCopyHostView`.
@MainActor
public final class ZeroCopyPreviewPlayer: ObservableObject {
    private var player: AVPlayer?
    private var videoOutput: AVPlayerItemVideoOutput?
    private var loadedPath: String?
    private var lastPixelBuffer: CVPixelBuffer?

    public init() {}

    public func loadIfNeeded(path: String?) {
        guard let path, !path.isEmpty, path != loadedPath else { return }
        loadedPath = path
        lastPixelBuffer = nil
        let url = URL(fileURLWithPath: path)
        guard FileManager.default.fileExists(atPath: url.path) else {
            player = nil
            videoOutput = nil
            return
        }
        let item = AVPlayerItem(url: url)
        let attrs: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferMetalCompatibilityKey as String: true,
        ]
        let output = AVPlayerItemVideoOutput(pixelBufferAttributes: attrs)
        item.add(output)
        let avPlayer = AVPlayer(playerItem: item)
        avPlayer.isMuted = true
        self.player = avPlayer
        self.videoOutput = output
    }

    public func copyPixelBuffer(atSourceSec sourceSec: Double) -> CVPixelBuffer? {
        guard let player, let output = videoOutput else { return nil }
        let target = CMTime(seconds: max(0, sourceSec), preferredTimescale: 600)
        if abs(CMTimeGetSeconds(player.currentTime()) - sourceSec) > 0.04 {
            player.seek(to: target, toleranceBefore: .zero, toleranceAfter: .zero)
        }
        if output.hasNewPixelBuffer(forItemTime: target),
           let fresh = output.copyPixelBuffer(forItemTime: target, itemTimeForDisplay: nil) {
            lastPixelBuffer = fresh
            return fresh
        }
        return lastPixelBuffer
    }
}

/// Builds GPU `MetalSceneRenderParams` from `AppDocumentController` state without CPU readback.
@MainActor
public enum MetalSceneParamsBuilder {
    public static func build(from controller: AppDocumentController) -> MetalSceneRenderParams {
        var params = MetalSceneRenderParams()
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

        let activeZoom = controller.activeZoom(at: controller.timelineSec)
        params.zoomScale = Float(activeZoom?.effectiveScale ?? 1.0)
        params.focusCenter = SIMD2<Float>(
            Float(activeZoom?.focus.cx ?? 0.5),
            Float(activeZoom?.focus.cy ?? 0.5)
        )

        if let pos = controller.resolveNativePosition(rawSec: controller.timelineSec),
           controller.document.timeline.clips.indices.contains(Int(pos.clipIndex)) {
            let clip = controller.document.timeline.clips[Int(pos.clipIndex)]
            params.rotate180 = (clip.rotation == 180)
        }

        if comp.layoutPreset == .pictureInPicture || comp.layoutPreset == .cameraOnly {
            let s = Float(comp.webcamSize)
            let cx = Float(comp.webcamNormalizedX)
            let cy = Float(comp.webcamNormalizedY)
            params.webcamRectNorm = SIMD4<Float>(cx - s * 0.5, cy - s * 0.5, s, s)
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

        if comp.editableCursorEnabled {
            let sample = controller.cursorSample(at: controller.timelineSec)
            params.cursorNorm = SIMD2<Float>(Float(sample.x), Float(sample.y))
            params.cursorScale = Float(comp.cursorScale)
            params.cursorClickPulse = sample.clickPulse
        } else {
            params.cursorNorm = SIMD2<Float>(-1, -1)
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

/// NSViewRepresentable hosting `MetalZeroCopyHostView` (`CAMetalLayer`, single `MTLDevice`).
public struct MetalZeroCopyCanvasRepresentable: NSViewRepresentable {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var previewPlayer: ZeroCopyPreviewPlayer
    @ObservedObject var webcam: WebcamCaptureManager
    @Binding var viewportRect: OsViewportRect

    public init(
        controller: AppDocumentController,
        previewPlayer: ZeroCopyPreviewPlayer,
        webcam: WebcamCaptureManager,
        viewportRect: Binding<OsViewportRect>
    ) {
        self.controller = controller
        self.previewPlayer = previewPlayer
        self.webcam = webcam
        self._viewportRect = viewportRect
    }

    public func makeNSView(context: Context) -> MetalZeroCopyHostView {
        let host = MetalZeroCopyHostView(frame: .zero)
        host.paddingPx = Float(controller.composition.padding)
        host.onViewportChanged = { rect in
            DispatchQueue.main.async {
                self.viewportRect = rect
            }
        }
        host.onFrameTick = { _ in
            Task { @MainActor in
                if controller.playing {
                    controller.advancePlayback(deltaSec: 1.0 / 60.0)
                }
                if let plan = controller.latestAudioPlan {
                    LiveAudioEngine.shared.applyMixerPlan(plan)
                }
                let assetPath = controller.document.assets.first(where: { $0.kind == .video })?.originalPath
                previewPlayer.loadIfNeeded(path: assetPath)
                let srcSec = controller.resolveNativePosition(rawSec: controller.timelineSec)?.sourceSec ?? controller.timelineSec
                let screenBuffer = previewPlayer.copyPixelBuffer(atSourceSec: srcSec)
                let webcamBuffer = webcam.latestPixelBuffer
                let params = MetalSceneParamsBuilder.build(from: controller)
                host.submitZeroCopyScene(screenBuffer: screenBuffer, webcamBuffer: webcamBuffer, params: params)
            }
        }
        return host
    }

    public func updateNSView(_ nsView: MetalZeroCopyHostView, context: Context) {
        nsView.paddingPx = Float(controller.composition.padding)
        let primaryVideo = controller.document.assets.first(where: { $0.kind == .video })?.video
        if let primaryVideo, primaryVideo.width > 0, primaryVideo.height > 0 {
            nsView.sceneWidth = Float(primaryVideo.width)
            nsView.sceneHeight = Float(primaryVideo.height)
        }
        let params = MetalSceneParamsBuilder.build(from: controller)
        nsView.submitZeroCopyScene(screenBuffer: nil, webcamBuffer: webcam.latestPixelBuffer, params: params)
        nsView.renderCurrentFrame()
    }
}

/// Complete Zero-Copy Preview Stage with interactive zoom reticle, annotations, and webcam PiP overlays.
public struct MetalPreviewContainerView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var webcam: WebcamCaptureManager
    @StateObject private var previewPlayer = ZeroCopyPreviewPlayer()
    @State private var viewportRect = OsViewportRect(x: 0, y: 0, width: 640, height: 360, scale: 1)

    @MainActor
    public init(controller: AppDocumentController, webcam: WebcamCaptureManager = .shared) {
        self.controller = controller
        self.webcam = webcam
    }

    public var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .topLeading) {
                MetalZeroCopyCanvasRepresentable(
                    controller: controller,
                    previewPlayer: previewPlayer,
                    webcam: webcam,
                    viewportRect: $viewportRect
                )
                .frame(width: geo.size.width, height: geo.size.height)

                // Interactive Overlay Handles aligned to C-ABI OsViewportRect
                ZStack(alignment: .topLeading) {
                    if controller.document.assets.isEmpty {
                        emptyStageHint
                    }

                    ForEach(controller.activeAnnotations(at: controller.timelineSec)) { ann in
                        annotationOverlayView(ann)
                    }

                    if let zoom = selectedOrActiveZoom {
                        zoomFocusReticle(zoom)
                    }

                    if controller.composition.layoutPreset == .pictureInPicture || controller.composition.layoutPreset == .cameraOnly {
                        webcamPiPOverlay
                    }
                }
                .frame(width: max(1, CGFloat(viewportRect.width)), height: max(1, CGFloat(viewportRect.height)))
                .offset(x: CGFloat(viewportRect.x), y: CGFloat(viewportRect.y))
            }
        }
        .background(Color.black)
    }

    private var emptyStageHint: some View {
        VStack(spacing: 8) {
            Image(systemName: "sparkles.tv")
                .font(.system(size: 32))
                .foregroundStyle(Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0))
            Text("Metal Zero-Copy Stage Ready")
                .font(.headline)
                .foregroundStyle(.white)
            Text("CAMetalLayer · 5-Pass MSL Shaders · CVMetalTextureCache · 60 fps")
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

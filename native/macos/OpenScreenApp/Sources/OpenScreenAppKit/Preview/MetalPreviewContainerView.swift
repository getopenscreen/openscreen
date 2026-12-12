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

    public init() {}

    public func loadIfNeeded(path: String?) {
        guard let path, !path.isEmpty, path != loadedPath else { return }
        loadedPath = path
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
        guard output.hasNewPixelBuffer(forItemTime: target) else { return nil }
        return output.copyPixelBuffer(forItemTime: target, itemTimeForDisplay: nil)
    }
}

/// NSViewRepresentable hosting `MetalZeroCopyHostView` (`CAMetalLayer`, single `MTLDevice`).
public struct MetalZeroCopyCanvasRepresentable: NSViewRepresentable {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var previewPlayer: ZeroCopyPreviewPlayer
    @Binding var viewportRect: OsViewportRect

    public init(
        controller: AppDocumentController,
        previewPlayer: ZeroCopyPreviewPlayer,
        viewportRect: Binding<OsViewportRect>
    ) {
        self.controller = controller
        self.previewPlayer = previewPlayer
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
                let pixelBuffer = previewPlayer.copyPixelBuffer(atSourceSec: srcSec)
                let activeZoom = controller.activeZoom(at: controller.timelineSec)
                let zoomScale = Float(activeZoom?.effectiveScale ?? 1.0)
                let focus = SIMD2<Float>(
                    Float(activeZoom?.focus.cx ?? 0.5),
                    Float(activeZoom?.focus.cy ?? 0.5)
                )
                host.submitZeroCopyFrame(pixelBuffer, zoomScale: zoomScale, focusCenter: focus)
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
        let activeZoom = controller.activeZoom(at: controller.timelineSec)
        let zoomScale = Float(activeZoom?.effectiveScale ?? 1.0)
        let focus = SIMD2<Float>(
            Float(activeZoom?.focus.cx ?? 0.5),
            Float(activeZoom?.focus.cy ?? 0.5)
        )
        nsView.submitZeroCopyFrame(nil, zoomScale: zoomScale, focusCenter: focus)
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
                backgroundBackdrop
                    .frame(width: geo.size.width, height: geo.size.height)

                MetalZeroCopyCanvasRepresentable(
                    controller: controller,
                    previewPlayer: previewPlayer,
                    viewportRect: $viewportRect
                )
                .frame(width: geo.size.width, height: geo.size.height)
                .clipShape(RoundedRectangle(cornerRadius: controller.composition.cornerRadius))
                .shadow(
                    color: .black.opacity(controller.composition.shadowIntensity * 0.7),
                    radius: CGFloat(controller.composition.shadowIntensity * 26),
                    y: 8
                )

                // Interactive Overlay Stage aligned to C-ABI OsViewportRect
                ZStack(alignment: .topLeading) {
                    if controller.document.assets.isEmpty {
                        emptyStageHint
                    }

                    // Active annotations at playhead
                    ForEach(controller.activeAnnotations(at: controller.timelineSec)) { ann in
                        annotationOverlayView(ann)
                    }

                    // Active or selected zoom focus target
                    if let zoom = selectedOrActiveZoom {
                        zoomFocusReticle(zoom)
                    }

                    // Webcam PiP overlay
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

    @ViewBuilder
    private var backgroundBackdrop: some View {
        switch controller.composition.backgroundKind {
        case .solid:
            Color(hex: controller.composition.backgroundColorHex)
        case .gradient:
            LinearGradient(
                colors: gradientPalette(controller.composition.backgroundGradientIndex),
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        case .image:
            LinearGradient(
                colors: [Color(red: 0.08, green: 0.12, blue: 0.18), Color(red: 0.04, green: 0.05, blue: 0.08)],
                startPoint: .top,
                endPoint: .bottom
            )
        }
    }

    private var emptyStageHint: some View {
        VStack(spacing: 8) {
            Image(systemName: "sparkles.tv")
                .font(.system(size: 32))
                .foregroundStyle(Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0))
            Text("Metal Zero-Copy Stage Ready")
                .font(.headline)
                .foregroundStyle(.white)
            Text("CAMetalLayer · bgra8Unorm · framebufferOnly · 60 fps")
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
                    .background(Color.black.opacity(0.65), in: RoundedRectangle(cornerRadius: 8))
            case .figure:
                Image(systemName: "arrow.right")
                    .font(.title.weight(.bold))
                    .foregroundStyle(Color(hex: ann.figureData?.color ?? "#10b981"))
                    .frame(width: boxW, height: boxH)
            case .blur:
                RoundedRectangle(cornerRadius: 8)
                    .fill(.ultraThinMaterial)
                    .frame(width: boxW, height: boxH)
            case .image:
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(style: StrokeStyle(lineWidth: 1.5, dash: [4]))
                    .overlay(Image(systemName: "photo").foregroundStyle(.white))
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
        let radius: CGFloat = {
            switch controller.composition.webcamShape {
            case .circle: return size * 0.5
            case .rounded: return 14
            case .square: return 4
            }
        }()

        return ZStack {
            if webcam.isRunning {
                CameraPreviewLayerView(session: webcam.captureSession, mirrored: controller.composition.webcamMirror)
            } else {
                ZStack {
                    Color(red: 0.1, green: 0.12, blue: 0.16)
                    Image(systemName: "person.crop.circle.fill")
                        .font(.system(size: size * 0.42))
                        .foregroundStyle(.white.opacity(0.65))
                }
            }
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: radius))
        .overlay(
            RoundedRectangle(cornerRadius: radius)
                .stroke(Color.white.opacity(0.28), lineWidth: 1.5)
        )
        .shadow(radius: 10)
        .position(x: px, y: py)
        .gesture(
            DragGesture()
                .onChanged { value in
                    controller.composition.webcamNormalizedX = min(0.95, max(0.05, Double(value.location.x / w)))
                    controller.composition.webcamNormalizedY = min(0.95, max(0.05, Double(value.location.y / h)))
                }
        )
    }

    private func gradientPalette(_ idx: Int) -> [Color] {
        switch idx % 4 {
        case 1: return [Color(hex: "#0f172a"), Color(hex: "#1e3a8a")]
        case 2: return [Color(hex: "#064e3b"), Color(hex: "#0f172a")]
        case 3: return [Color(hex: "#3b0764"), Color(hex: "#090d16")]
        default: return [Color(hex: "#0a0d12"), Color(hex: "#111827")]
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

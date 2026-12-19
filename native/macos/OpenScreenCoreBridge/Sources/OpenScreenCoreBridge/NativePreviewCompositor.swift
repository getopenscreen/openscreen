#if os(macOS)
import COpenScreenApp
import COpenScreenCore
import CoreVideo
import Foundation
import Metal

/// Projected screen footage quad returned by `compositor_macos::Compositor::footage_quad()`,
/// normalized in `[0..1]` canvas coordinates (`TL, TR, BR, BL`) so transient interactive gizmos
/// (zoom reticle, selected annotation drag/resize outline) stay aligned even under 3D zoom tilt.
public struct PreviewFootageQuad: Equatable, Sendable {
    public let valid: Bool
    public let projective: Bool
    public let corners: [SIMD2<Float>]

    public static let invalid = PreviewFootageQuad(valid: false, projective: false, corners: [])

    public init(valid: Bool, projective: Bool, corners: [SIMD2<Float>]) {
        self.valid = valid
        self.projective = projective
        self.corners = corners
    }

    init(cQuad: OsMacFootageQuad) {
        self.valid = cQuad.valid
        self.projective = cQuad.projective
        if cQuad.valid {
            self.corners = [
                SIMD2<Float>(cQuad.corners.0, cQuad.corners.1),
                SIMD2<Float>(cQuad.corners.2, cQuad.corners.3),
                SIMD2<Float>(cQuad.corners.4, cQuad.corners.5),
                SIMD2<Float>(cQuad.corners.6, cQuad.corners.7),
            ]
        } else {
            self.corners = []
        }
    }

    /// Axis-aligned bounding rect in normalized `[0..1]` canvas coordinates.
    public var boundingRectNorm: CGRect? {
        guard valid, corners.count == 4 else { return nil }
        var minX = corners[0].x
        var maxX = corners[0].x
        var minY = corners[0].y
        var maxY = corners[0].y
        for pt in corners.dropFirst() {
            minX = min(minX, pt.x)
            maxX = max(maxX, pt.x)
            minY = min(minY, pt.y)
            maxY = max(maxY, pt.y)
        }
        let w = max(0.001, maxX - minX)
        let h = max(0.001, maxY - minY)
        return CGRect(x: CGFloat(minX), y: CGFloat(minY), width: CGFloat(w), height: CGFloat(h))
    }
}

private final class PreviewMaskReadyBox: @unchecked Sendable {
    let handler: @Sendable () -> Void
    init(_ handler: @escaping @Sendable () -> Void) {
        self.handler = handler
    }
}

private let previewMaskReadyTrampoline: @convention(c) (UnsafeMutableRawPointer?) -> Void = { ctx in
    guard let ctx else { return }
    let box = Unmanaged<PreviewMaskReadyBox>.fromOpaque(ctx).takeUnretainedValue()
    box.handler()
}

/// Zero-copy macOS SSOT preview engine backed directly by `crates/compositor/src/compositor_macos.rs`
/// via `os_mac_preview_*`. Shares Swift's `MTLDevice` and `MTLCommandQueue` (`Gpu::from_existing`)
/// so live preview executes the exact same Metal shaders, 3D zoom/camera tilt, 3D sculpted cursor,
/// motion blur, Off-Menu `shader_effects`, device frames, animated wallpapers, ONNX webcam
/// cutout/blur, privacy blur/mosaic, and CoreText captions as Export — with zero CPU copies.
public typealias MacPreviewCompositor = NativePreviewCompositor

public final class NativePreviewCompositor {
    private let handle: OpaquePointer
    private var maskCallbackBoxPtr: UnsafeMutableRawPointer?

    public init(
        device: MTLDevice,
        commandQueue: MTLCommandQueue,
        width: UInt32,
        height: UInt32
    ) throws {
        var rawHandle: OpaquePointer?
        let devPtr = Unmanaged.passUnretained(device as AnyObject).toOpaque()
        let queuePtr = Unmanaged.passUnretained(commandQueue as AnyObject).toOpaque()
        try checkStatus(os_mac_preview_create(devPtr, queuePtr, width, height, &rawHandle))
        guard let rawHandle else {
            throw OpenScreenCoreError.status(code: InternalError, message: "os_mac_preview_create returned null")
        }
        self.handle = rawHandle
    }

    deinit {
        os_mac_preview_set_mask_ready_callback(handle, nil, nil)
        os_mac_preview_destroy(handle)
        if let boxPtr = maskCallbackBoxPtr {
            Unmanaged<PreviewMaskReadyBox>.fromOpaque(boxPtr).release()
            maskCallbackBoxPtr = nil
        }
    }

    public func resize(width: UInt32, height: UInt32) throws {
        try checkStatus(os_mac_preview_resize(handle, width, height))
    }

    public func syncDocument(_ document: OpenScreenDocument, fps: Double = 60.0) throws {
        try checkStatus(os_mac_preview_sync_document(handle, document.handle, fps))
    }

    public func setScrubbing(_ scrubbing: Bool) {
        os_mac_preview_set_scrubbing(handle, scrubbing)
    }

    public func setDeterministic(_ deterministic: Bool) {
        os_mac_preview_set_deterministic(handle, deterministic)
    }

    public func setMaskReadyHandler(_ handler: (@Sendable () -> Void)?) {
        os_mac_preview_set_mask_ready_callback(handle, nil, nil)
        if let prevPtr = maskCallbackBoxPtr {
            Unmanaged<PreviewMaskReadyBox>.fromOpaque(prevPtr).release()
            maskCallbackBoxPtr = nil
        }
        guard let handler else { return }
        let box = PreviewMaskReadyBox(handler)
        let retainedPtr = Unmanaged.passRetained(box).toOpaque()
        maskCallbackBoxPtr = retainedPtr
        os_mac_preview_set_mask_ready_callback(handle, retainedPtr, previewMaskReadyTrampoline)
    }

    public func pollAsyncUpdates() -> Bool {
        os_mac_preview_poll_async_updates(handle)
    }

    @discardableResult
    public func compose(
        screenBuffer: CVPixelBuffer?,
        webcamBuffer: CVPixelBuffer?,
        timelineSec: Double,
        sourceSecOverride: Double? = nil,
        animSecOverride: Double? = nil
    ) throws -> PreviewFootageQuad {
        let screenPtr = screenBuffer.map { Unmanaged.passUnretained($0).toOpaque() }
        let screenW = screenBuffer.map { UInt32(CVPixelBufferGetWidth($0)) } ?? 0
        let screenH = screenBuffer.map { UInt32(CVPixelBufferGetHeight($0)) } ?? 0
        let screenCS = Self.colorspaceCode(for: screenBuffer)

        let webcamPtr = webcamBuffer.map { Unmanaged.passUnretained($0).toOpaque() }
        let webcamW = webcamBuffer.map { UInt32(CVPixelBufferGetWidth($0)) } ?? 0
        let webcamH = webcamBuffer.map { UInt32(CVPixelBufferGetHeight($0)) } ?? 0
        let webcamCS = Self.colorspaceCode(for: webcamBuffer)

        var cQuad = OsMacFootageQuad(
            valid: false,
            projective: false,
            corners: (0, 0, 0, 0, 0, 0, 0, 0)
        )
        try checkStatus(
            os_mac_preview_compose(
                handle,
                screenPtr,
                screenW,
                screenH,
                screenCS,
                webcamPtr,
                webcamW,
                webcamH,
                webcamCS,
                timelineSec,
                sourceSecOverride ?? -1.0,
                animSecOverride ?? -1.0,
                &cQuad
            )
        )
        return PreviewFootageQuad(cQuad: cQuad)
    }

    /// Returns the zero-copy `RGBA8Unorm` Metal render target texture owned by
    /// `compositor_macos::Compositor` (`+1` retain balanced by `takeRetainedValue()`).
    public func retainCompositedTexture() -> MTLTexture? {
        guard let ptr = os_mac_preview_rt_texture_ptr(handle) else { return nil }
        return Unmanaged<AnyObject>.fromOpaque(ptr).takeRetainedValue() as? MTLTexture
    }

    public var renderSize: (width: UInt32, height: UInt32) {
        var w: UInt32 = 0
        var h: UInt32 = 0
        os_mac_preview_render_size(handle, &w, &h)
        return (w, h)
    }

    /// Test-only RGBA8 CPU readback strictly for CI `Preview == Export` pixel-parity tests.
    /// Never invoke on the live interactive preview path.
    public func readbackRGBA() throws -> (width: UInt32, height: UInt32, rgba: [UInt8]) {
        var w: UInt32 = 0
        var h: UInt32 = 0
        var ptr: UnsafeMutablePointer<UInt8>?
        var len: Int = 0
        try checkStatus(os_mac_preview_readback_rgba(handle, &w, &h, &ptr, &len))
        defer {
            if let ptr, len > 0 {
                os_mac_preview_free_bytes(ptr, len)
            }
        }
        guard let ptr, len > 0 else {
            return (w, h, [])
        }
        let bytes = Array(UnsafeBufferPointer(start: ptr, count: len))
        return (w, h, bytes)
    }

    private static func colorspaceCode(for pixelBuffer: CVPixelBuffer?) -> UInt32 {
        guard let pixelBuffer else { return 0 }
        guard let raw = CVBufferCopyAttachment(pixelBuffer, kCVImageBufferYCbCrMatrixKey, nil) else {
            return 0
        }
        guard let matrix = raw as? String else { return 0 }
        if matrix == (kCVImageBufferYCbCrMatrix_ITU_R_601_4 as String) {
            return 1
        }
        if matrix == (kCVImageBufferYCbCrMatrix_ITU_R_2020 as String) {
            return 2
        }
        return 0
    }
}

public extension OpenScreenDocument {
    /// Computes canonical even export dimensions directly from Rust SSOT
    /// `openscreen_core::scene::compute_export_dimensions` for the document's active aspect ratio,
    /// device frame footprint, layout preset, and quality tier.
    func computeExportDimensions(
        quality: String,
        aspectRatioOverride: String? = nil
    ) throws -> (width: UInt32, height: UInt32) {
        var w: UInt32 = 0
        var h: UInt32 = 0
        try quality.withCString { qPtr in
            if let ar = aspectRatioOverride, !ar.isEmpty {
                try ar.withCString { arPtr in
                    try checkStatus(os_mac_compute_export_dimensions(handle, qPtr, arPtr, &w, &h))
                }
            } else {
                try checkStatus(os_mac_compute_export_dimensions(handle, qPtr, nil, &w, &h))
            }
        }
        return (w, h)
    }
}
#endif

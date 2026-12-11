#if os(macOS)
import AppKit
import COpenScreenCore
import Metal
import QuartzCore

/// Zero-copy `CAMetalLayer` host view enforcing the 4 macOS Metal compositor invariants:
/// 1. `wantsLayer = true` backed directly by `CAMetalLayer`
/// 2. `framebufferOnly = true` + `.bgra8Unorm` (no CPU readback)
/// 3. `presentsWithTransaction = false` (non-blocking CADisplayLink presentation)
/// 4. `drawableSize` synced to `NSScreen.backingScaleFactor` and validated via `os_surface_validate_zero_copy`
public final class MetalZeroCopyHostView: NSView {
    public let metalLayer = CAMetalLayer()
    public let device: MTLDevice?

    public override init(frame frameRect: NSRect) {
        self.device = MTLCreateSystemDefaultDevice()
        super.init(frame: frameRect)
        configureZeroCopyLayer()
    }

    public required init?(coder: NSCoder) {
        self.device = MTLCreateSystemDefaultDevice()
        super.init(coder: coder)
        configureZeroCopyLayer()
    }

    private func configureZeroCopyLayer() {
        wantsLayer = true
        layerContentsRedrawPolicy = .duringViewResize
        metalLayer.device = device
        metalLayer.pixelFormat = .bgra8Unorm
        metalLayer.framebufferOnly = true
        metalLayer.presentsWithTransaction = false
        metalLayer.isOpaque = true
        self.layer = metalLayer
    }

    public override func makeBackingLayer() -> CALayer {
        metalLayer
    }

    public override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        syncDrawableSize()
    }

    public override func layout() {
        super.layout()
        syncDrawableSize()
    }

    @discardableResult
    public func syncDrawableSize() -> OsGpuSurfaceDesc? {
        let scale = Float(window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0)
        let pxW = max(1, UInt32((bounds.width * CGFloat(scale)).rounded()))
        let pxH = max(1, UInt32((bounds.height * CGFloat(scale)).rounded()))
        metalLayer.contentsScale = CGFloat(scale)
        metalLayer.drawableSize = CGSize(width: CGFloat(pxW), height: CGFloat(pxH))

        let layerPtr = Unmanaged.passUnretained(metalLayer).toOpaque()
        let devicePtr = device.map { Unmanaged.passUnretained($0 as AnyObject).toOpaque() }
        let desc = OsGpuSurfaceDesc(
            backend: Metal,
            width: pxW,
            height: pxH,
            scale_factor: scale,
            native_handle: layerPtr,
            device_handle: devicePtr
        )
        try? OpenScreenEngine.validateZeroCopySurface(desc)
        return desc
    }
}
#endif

#if os(macOS)
import AppKit
import COpenScreenCore
import CoreVideo
import Metal
import QuartzCore

/// Shared GPU context holding a single `MTLDevice`, `MTLCommandQueue`, and
/// `CVMetalTextureCache` so capture, preview, and compositor bind textures zero-copy.
public final class SharedMetalContext {
    public static let shared = SharedMetalContext()

    public let device: MTLDevice?
    public let commandQueue: MTLCommandQueue?
    public let textureCache: CVMetalTextureCache?

    public init(device: MTLDevice? = MTLCreateSystemDefaultDevice()) {
        self.device = device
        self.commandQueue = device?.makeCommandQueue()
        var cache: CVMetalTextureCache?
        if let device {
            CVMetalTextureCacheCreate(kCFAllocatorDefault, nil, device, nil, &cache)
        }
        self.textureCache = cache
    }

    /// Binds a `CVPixelBuffer` (IOSurface-backed) directly as a `MTLTexture` with zero CPU copy.
    public func makeZeroCopyTexture(
        from pixelBuffer: CVPixelBuffer,
        pixelFormat: MTLPixelFormat = .bgra8Unorm,
        planeIndex: Int = 0
    ) -> MTLTexture? {
        guard let textureCache else { return nil }
        let width = CVPixelBufferGetWidthOfPlane(pixelBuffer, planeIndex)
        let height = CVPixelBufferGetHeightOfPlane(pixelBuffer, planeIndex)
        guard width > 0, height > 0 else { return nil }

        var cvTexture: CVMetalTexture?
        let status = CVMetalTextureCacheCreateTextureFromImage(
            kCFAllocatorDefault,
            textureCache,
            pixelBuffer,
            nil,
            pixelFormat,
            width,
            height,
            planeIndex,
            &cvTexture
        )
        guard status == kCVReturnSuccess, let cvTexture else {
            return nil
        }
        return CVMetalTextureGetTexture(cvTexture)
    }
}

/// Zero-copy `CAMetalLayer` host view enforcing the 4 macOS Metal compositor invariants:
/// 1. `wantsLayer = true` backed directly by `CAMetalLayer`
/// 2. `framebufferOnly = true` + `.bgra8Unorm` (no CPU readback)
/// 3. `presentsWithTransaction = false` (non-blocking CADisplayLink/CVDisplayLink presentation)
/// 4. `drawableSize` synced to `NSScreen.backingScaleFactor` and validated via `os_surface_validate_zero_copy`
public final class MetalZeroCopyHostView: NSView {
    public let metalLayer = CAMetalLayer()
    public let sharedContext: SharedMetalContext
    public var device: MTLDevice? { sharedContext.device }

    public var sceneWidth: Float = 1920 {
        didSet { needsLayout = true }
    }
    public var sceneHeight: Float = 1080 {
        didSet { needsLayout = true }
    }
    public var paddingPx: Float = 16 {
        didSet { needsLayout = true }
    }

    public private(set) var lastSurfaceDesc: OsGpuSurfaceDesc?
    public private(set) var lastViewportRect: OsViewportRect?

    public var onFrameTick: ((CFTimeInterval) -> Void)?
    public var onViewportChanged: ((OsViewportRect) -> Void)?

    private var pipelineState: MTLRenderPipelineState?
    private var samplerState: MTLSamplerState?
    private var cvDisplayLink: CVDisplayLink?
    private var caDisplayLinkObj: AnyObject?
    private var currentPixelBuffer: CVPixelBuffer?
    private var currentZoomScale: Float = 1.0
    private var currentFocusCenter: SIMD2<Float> = SIMD2<Float>(0.5, 0.5)
    private let bufferLock = NSLock()

    public override init(frame frameRect: NSRect) {
        self.sharedContext = SharedMetalContext.shared
        super.init(frame: frameRect)
        configureZeroCopyLayer()
        configurePipeline()
    }

    public init(frame frameRect: NSRect, context: SharedMetalContext) {
        self.sharedContext = context
        super.init(frame: frameRect)
        configureZeroCopyLayer()
        configurePipeline()
    }

    public required init?(coder: NSCoder) {
        self.sharedContext = SharedMetalContext.shared
        super.init(coder: coder)
        configureZeroCopyLayer()
        configurePipeline()
    }

    deinit {
        stopDisplayLink()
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

    private func configurePipeline() {
        guard let device else { return }
        let mslSource = """
        #include <metal_stdlib>
        using namespace metal;

        struct VertexOut {
            float4 position [[position]];
            float2 uv;
        };

        struct Uniforms {
            float4 viewportNorm; // x, y, w, h in NDC [0..1]
            float zoomScale;
            float2 focusCenter;
            float padding;
        };

        vertex VertexOut os_quad_vertex(uint vid [[vertex_id]], constant Uniforms &u [[buffer(0)]]) {
            const float2 corners[4] = {
                float2(0.0, 0.0),
                float2(1.0, 0.0),
                float2(0.0, 1.0),
                float2(1.0, 1.0)
            };
            float2 c = corners[vid];
            float2 pos01 = u.viewportNorm.xy + c * u.viewportNorm.zw;
            float2 ndc = float2(pos01.x * 2.0 - 1.0, 1.0 - pos01.y * 2.0);
            float invZoom = 1.0 / max(u.zoomScale, 1.0);
            float2 zoomedUv = (c - 0.5) * invZoom + u.focusCenter;
            VertexOut out;
            out.position = float4(ndc, 0.0, 1.0);
            out.uv = clamp(zoomedUv, float2(0.0), float2(1.0));
            return out;
        }

        fragment float4 os_quad_fragment(VertexOut in [[stage_in]],
                                         texture2d<float> tex [[texture(0)]],
                                         sampler samp [[sampler(0)]]) {
            return tex.sample(samp, in.uv);
        }
        """
        guard let library = try? device.makeLibrary(source: mslSource, options: nil),
              let vertexFn = library.makeFunction(name: "os_quad_vertex"),
              let fragmentFn = library.makeFunction(name: "os_quad_fragment") else {
            return
        }
        let desc = MTLRenderPipelineDescriptor()
        desc.vertexFunction = vertexFn
        desc.fragmentFunction = fragmentFn
        desc.colorAttachments[0].pixelFormat = .bgra8Unorm
        pipelineState = try? device.makeRenderPipelineState(descriptor: desc)

        let sampDesc = MTLSamplerDescriptor()
        sampDesc.minFilter = .linear
        sampDesc.magFilter = .linear
        sampDesc.sAddressMode = .clampToEdge
        sampDesc.tAddressMode = .clampToEdge
        samplerState = device.makeSamplerState(descriptor: sampDesc)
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

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        syncDrawableSize()
        if window != nil {
            startDisplayLink()
        } else {
            stopDisplayLink()
        }
    }

    /// Updates the GPU frame without copying CPU pixel buffers.
    public func submitZeroCopyFrame(
        _ pixelBuffer: CVPixelBuffer?,
        zoomScale: Float = 1.0,
        focusCenter: SIMD2<Float> = SIMD2<Float>(0.5, 0.5)
    ) {
        bufferLock.lock()
        currentPixelBuffer = pixelBuffer
        currentZoomScale = max(1.0, zoomScale)
        currentFocusCenter = focusCenter
        bufferLock.unlock()
    }

    @discardableResult
    public func syncDrawableSize() -> OsGpuSurfaceDesc? {
        let scale = Float(window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0)
        let logicalW = max(1.0, Float(bounds.width))
        let logicalH = max(1.0, Float(bounds.height))
        let pxW = max(1, UInt32((CGFloat(logicalW) * CGFloat(scale)).rounded()))
        let pxH = max(1, UInt32((CGFloat(logicalH) * CGFloat(scale)).rounded()))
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
        do {
            try OpenScreenEngine.validateZeroCopySurface(desc)
            lastSurfaceDesc = desc
        } catch {
            lastSurfaceDesc = nil
        }

        if let vp = try? OpenScreenEngine.computeViewport(
            containerWidth: logicalW,
            containerHeight: logicalH,
            sceneWidth: sceneWidth,
            sceneHeight: sceneHeight,
            paddingPx: paddingPx
        ) {
            lastViewportRect = vp
            onViewportChanged?(vp)
        }
        return lastSurfaceDesc
    }

    public func renderCurrentFrame() {
        guard let queue = sharedContext.commandQueue,
              let drawable = metalLayer.nextDrawable() else {
            return
        }

        bufferLock.lock()
        let pixelBuffer = currentPixelBuffer
        let zoomScale = currentZoomScale
        let focusCenter = currentFocusCenter
        bufferLock.unlock()

        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = drawable.texture
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].storeAction = .store
        pass.colorAttachments[0].clearColor = MTLClearColor(red: 0.04, green: 0.05, blue: 0.07, alpha: 1.0)

        guard let cmd = queue.makeCommandBuffer(),
              let enc = cmd.makeRenderCommandEncoder(descriptor: pass) else {
            return
        }

        if let pixelBuffer,
           let texture = sharedContext.makeZeroCopyTexture(from: pixelBuffer),
           let pipelineState,
           let samplerState {
            let logicalW = max(1.0, Float(bounds.width))
            let logicalH = max(1.0, Float(bounds.height))
            let vp = lastViewportRect ?? OsViewportRect(x: 0, y: 0, width: logicalW, height: logicalH, scale: 1)

            struct ShaderUniforms {
                var viewportNorm: SIMD4<Float>
                var zoomScale: Float
                var focusCenter: SIMD2<Float>
                var padding: Float = 0
            }

            var uniforms = ShaderUniforms(
                viewportNorm: SIMD4<Float>(
                    vp.x / logicalW,
                    vp.y / logicalH,
                    vp.width / logicalW,
                    vp.height / logicalH
                ),
                zoomScale: zoomScale,
                focusCenter: focusCenter
            )
            enc.setRenderPipelineState(pipelineState)
            enc.setVertexBytes(&uniforms, length: MemoryLayout<ShaderUniforms>.stride, index: 0)
            enc.setFragmentTexture(texture, index: 0)
            enc.setFragmentSamplerState(samplerState, index: 0)
            enc.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }

        enc.endEncoding()
        cmd.present(drawable)
        cmd.commit()
    }

    public func startDisplayLink() {
        if #available(macOS 14.0, *) {
            guard caDisplayLinkObj == nil else { return }
            let link = self.displayLink(target: self, selector: #selector(handleCADisplayLink(_:)))
            link.add(to: .main, forMode: .common)
            caDisplayLinkObj = link
        } else {
            guard cvDisplayLink == nil else { return }
            var link: CVDisplayLink?
            CVDisplayLinkCreateWithActiveCGDisplays(&link)
            guard let link else { return }
            let userInfo = Unmanaged.passUnretained(self).toOpaque()
            CVDisplayLinkSetOutputCallback(link, { _, inNow, _, _, _, ctx in
                guard let ctx else { return kCVReturnSuccess }
                let host = Unmanaged<MetalZeroCopyHostView>.fromOpaque(ctx).takeUnretainedValue()
                let timestamp = CFTimeInterval(inNow.pointee.videoTime) / max(1.0, CFTimeInterval(inNow.pointee.videoTimeScale))
                DispatchQueue.main.async { [weak host] in
                    host?.tickFrame(timestamp: timestamp)
                }
                return kCVReturnSuccess
            }, userInfo)
            CVDisplayLinkStart(link)
            cvDisplayLink = link
        }
    }

    public func stopDisplayLink() {
        if #available(macOS 14.0, *) {
            if let link = caDisplayLinkObj as? CADisplayLink {
                link.invalidate()
            }
            caDisplayLinkObj = nil
        }
        if let link = cvDisplayLink {
            CVDisplayLinkStop(link)
            cvDisplayLink = nil
        }
    }

    @available(macOS 14.0, *)
    @objc private func handleCADisplayLink(_ link: CADisplayLink) {
        tickFrame(timestamp: link.targetTimestamp)
    }

    private func tickFrame(timestamp: CFTimeInterval) {
        onFrameTick?(timestamp)
        renderCurrentFrame()
    }
}
#endif

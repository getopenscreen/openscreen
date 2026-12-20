#if os(macOS)
import AppKit
import COpenScreenCore
import CoreVideo
import Metal
import QuartzCore

/// Shared GPU context holding a single `MTLDevice`, `MTLCommandQueue`, and
/// `CVMetalTextureCache` so capture, preview, and `compositor_macos::Compositor` share one
/// Metal device and command queue with zero CPU copies.
public final class SharedMetalContext: @unchecked Sendable {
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
    /// Supports both single-plane `32BGRA` and bi-planar NV12 (`420v`/`420f`) planes.
    public func makeZeroCopyTexture(
        from pixelBuffer: CVPixelBuffer,
        pixelFormat: MTLPixelFormat = .bgra8Unorm,
        planeIndex: Int = 0
    ) -> MTLTexture? {
        guard let textureCache else { return nil }
        let isPlanar = CVPixelBufferIsPlanar(pixelBuffer)
        let width = isPlanar ? CVPixelBufferGetWidthOfPlane(pixelBuffer, planeIndex) : CVPixelBufferGetWidth(pixelBuffer)
        let height = isPlanar ? CVPixelBufferGetHeightOfPlane(pixelBuffer, planeIndex) : CVPixelBufferGetHeight(pixelBuffer)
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

    /// Creates a minimal 2x2 fallback GPU texture when no composed frame is bound yet.
    public func makeSolidTexture(rgba: (UInt8, UInt8, UInt8, UInt8) = (18, 22, 31, 255)) -> MTLTexture? {
        guard let device else { return nil }
        let desc = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm,
            width: 2,
            height: 2,
            mipmapped: false
        )
        desc.usage = [.shaderRead]
        guard let tex = device.makeTexture(descriptor: desc) else { return nil }
        let pixel: [UInt8] = [
            rgba.2, rgba.1, rgba.0, rgba.3,
            rgba.2, rgba.1, rgba.0, rgba.3,
            rgba.2, rgba.1, rgba.0, rgba.3,
            rgba.2, rgba.1, rgba.0, rgba.3,
        ]
        tex.replace(region: MTLRegionMake2D(0, 0, 2, 2), mipmapLevel: 0, withBytes: pixel, bytesPerRow: 8)
        return tex
    }
}

/// Thin single-pass zero-copy Metal present pipeline blitting `compositor_macos::Compositor`'s
/// `RGBA8Unorm` render target directly into the `CAMetalLayer` `BGRA8Unorm` drawable with
/// anti-aliased continuous rounded stage corners. All video/effect/3D/cursor/webcam/caption
/// compositing executes strictly inside `crates/compositor/src/compositor_macos.rs` (SSOT).
public final class MetalZeroCopyPipelines {
    public let presentPipeline: MTLRenderPipelineState
    public let samplerState: MTLSamplerState

    public static let mslShaderSource = """
    #include <metal_stdlib>
    using namespace metal;

    struct PresentUniforms {
        float4 stageNorm;        // x, y, w, h in [0..1] host bounds
        float2 canvasSize;       // drawable width, height in pixels
        float cornerRadiusPx;    // stage card corner radius in pixels
        uint hasTexture;         // 1 when compositor rt is bound, 0 for transparent clear
    };

    struct PresentVertexOut {
        float4 position [[position]];
        float2 uv;
    };

    vertex PresentVertexOut os_ssot_present_vertex(uint vid [[vertex_id]]) {
        constexpr float2 pos[4] = {
            float2(-1.0,  1.0),
            float2( 1.0,  1.0),
            float2(-1.0, -1.0),
            float2( 1.0, -1.0)
        };
        constexpr float2 uv[4] = {
            float2(0.0, 0.0),
            float2(1.0, 0.0),
            float2(0.0, 1.0),
            float2(1.0, 1.0)
        };
        PresentVertexOut out;
        out.position = float4(pos[vid], 0.0, 1.0);
        out.uv = uv[vid];
        return out;
    }

    static float os_rounded_rect_sdf(float2 p, float2 halfSize, float radius) {
        float r = clamp(radius, 0.0, min(halfSize.x, halfSize.y));
        float2 q = abs(p) - (halfSize - float2(r));
        return length(max(q, float2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    }

    fragment float4 os_ssot_present_fragment(
        PresentVertexOut in [[stage_in]],
        constant PresentUniforms &u [[buffer(0)]],
        texture2d<float> compositorRT [[texture(0)]],
        sampler samp [[sampler(0)]]
    ) {
        if (u.hasTexture == 0u || u.stageNorm.z <= 1e-4 || u.stageNorm.w <= 1e-4) {
            return float4(0.0, 0.0, 0.0, 0.0);
        }
        float2 localUV = (in.uv - u.stageNorm.xy) / u.stageNorm.zw;
        float2 cardPx = u.stageNorm.zw * u.canvasSize;
        float2 halfCard = max(cardPx * 0.5, float2(1.0));
        float2 p = (localUV - float2(0.5)) * cardPx;
        float d = os_rounded_rect_sdf(p, halfCard, u.cornerRadiusPx);
        float edgeAlpha = 1.0 - smoothstep(-0.75, 0.75, d);
        float shadowDist = os_rounded_rect_sdf(p - float2(0.0, 10.0), halfCard, u.cornerRadiusPx);
        float shadow = exp(-max(shadowDist, 0.0) * 0.055) * 0.36;
        if (edgeAlpha <= 0.001) {
            return float4(0.0, 0.0, 0.0, shadow);
        }
        float2 clampedUV = clamp(localUV, float2(0.0), float2(1.0));
        float4 sampleColor = compositorRT.sample(samp, clampedUV);
        float outAlpha = edgeAlpha + shadow * (1.0 - edgeAlpha);
        return float4(sampleColor.rgb * edgeAlpha, outAlpha);
    }
    """

    public init?(device: MTLDevice) {
        guard let library = try? device.makeLibrary(source: Self.mslShaderSource, options: nil),
              let vs = library.makeFunction(name: "os_ssot_present_vertex"),
              let fs = library.makeFunction(name: "os_ssot_present_fragment") else {
            return nil
        }

        let desc = MTLRenderPipelineDescriptor()
        desc.vertexFunction = vs
        desc.fragmentFunction = fs
        desc.colorAttachments[0].pixelFormat = .bgra8Unorm
        desc.colorAttachments[0].isBlendingEnabled = true
        desc.colorAttachments[0].rgbBlendOperation = .add
        desc.colorAttachments[0].alphaBlendOperation = .add
        desc.colorAttachments[0].sourceRGBBlendFactor = .one
        desc.colorAttachments[0].destinationRGBBlendFactor = .oneMinusSourceAlpha
        desc.colorAttachments[0].sourceAlphaBlendFactor = .one
        desc.colorAttachments[0].destinationAlphaBlendFactor = .oneMinusSourceAlpha

        guard let present = try? device.makeRenderPipelineState(descriptor: desc) else {
            return nil
        }
        let sampDesc = MTLSamplerDescriptor()
        sampDesc.minFilter = .linear
        sampDesc.magFilter = .linear
        sampDesc.mipFilter = .notMipmapped
        sampDesc.sAddressMode = .clampToEdge
        sampDesc.tAddressMode = .clampToEdge
        guard let sampler = device.makeSamplerState(descriptor: sampDesc) else {
            return nil
        }
        self.presentPipeline = present
        self.samplerState = sampler
    }
}

/// Pure native AppKit `NSView` backed directly by a triple-buffered `CAMetalLayer` presenting
/// `compositor_macos::Compositor`'s `rt` `MTLTexture` VRAM->VRAM on the shared `MTLCommandQueue`
/// (zero CPU copies, zero `waitUntilCompleted`, 0 Hz idle `CADisplayLink`, unconditional export pause).
public final class MetalZeroCopyHostView: NSView {
    public let sharedContext: SharedMetalContext
    public let metalLayer = CAMetalLayer()
    public var device: MTLDevice? { sharedContext.device }
    public private(set) var pipelines: MetalZeroCopyPipelines?

    public var sceneWidth: Float = 1920
    public var sceneHeight: Float = 1080
    public var paddingPx: Float = 16
    public private(set) var lastSurfaceDesc: OsGpuSurfaceDesc?
    public private(set) var lastViewportRect: OsViewportRect?

    public var onFrameTick: ((CFTimeInterval) -> Void)?
    public var onViewportChanged: ((OsViewportRect) -> Void)?
    /// Optional fitted stage viewport callback; sets layer transparency so the rounded compositor
    /// card floats cleanly over the editor stage backdrop.
    public var stageViewport: ((CGSize) -> OsViewportRect)? {
        didSet {
            metalLayer.isOpaque = stageViewport == nil
            needsLayout = true
        }
    }

    nonisolated(unsafe) private var cvDisplayLink: CVDisplayLink?
    nonisolated(unsafe) private var cvDisplayLinkActive: Bool = false
    nonisolated(unsafe) private var caDisplayLinkObj: AnyObject?
    private var compositedTexture: MTLTexture?
    private var currentStageRect: CGRect?
    private var currentStageCornerRadiusPx: Float = 16
    private var fallbackTexture: MTLTexture?
    private let bufferLock = NSLock()
    private let inFlightSemaphore = DispatchSemaphore(value: 3)
    private var singleRenderScheduled: Bool = false

    /// Controls whether the display link ticks continuously (playing, scrubbing, or animated backdrop).
    /// When `false`, the display link is paused (0 Hz idle) and frames render strictly on demand.
    public var isContinuousDisplayLinkEnabled: Bool = false {
        didSet {
            if oldValue != isContinuousDisplayLinkEnabled {
                syncDisplayLinkRunningState()
            }
        }
    }

    /// Unconditionally suspends preview display-link ticks and Metal rendering while a native
    /// export is active (`EXP-P0-1`), preventing GPU contention with VideoToolbox / Metal export.
    public var isExportSuspended: Bool = false {
        didSet {
            if oldValue != isExportSuspended {
                syncDisplayLinkRunningState()
                if !isExportSuspended {
                    requestSingleFrameRender()
                }
            }
        }
    }

    /// Deterministic predicate reflecting whether continuous ticks are currently desired.
    public var shouldTickDisplayLink: Bool {
        !isExportSuspended && isContinuousDisplayLinkEnabled
    }

    /// Live display-link running state (`true` only while actively ticking at vsync).
    public var isDisplayLinkRunning: Bool {
        if #available(macOS 14.0, *) {
            guard let link = caDisplayLinkObj as? CADisplayLink else { return false }
            return !link.isPaused
        }
        return cvDisplayLink != nil && cvDisplayLinkActive
    }

    public override init(frame frameRect: NSRect) {
        self.sharedContext = SharedMetalContext.shared
        super.init(frame: frameRect)
        configureZeroCopyLayer()
        configurePipelines()
    }

    public init(frame frameRect: NSRect, context: SharedMetalContext) {
        self.sharedContext = context
        super.init(frame: frameRect)
        configureZeroCopyLayer()
        configurePipelines()
    }

    public required init?(coder: NSCoder) {
        self.sharedContext = SharedMetalContext.shared
        super.init(coder: coder)
        configureZeroCopyLayer()
        configurePipelines()
    }

    deinit {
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
        cvDisplayLinkActive = false
    }

    private func configureZeroCopyLayer() {
        wantsLayer = true
        layerContentsRedrawPolicy = .duringViewResize
        metalLayer.device = device
        metalLayer.pixelFormat = .bgra8Unorm
        metalLayer.framebufferOnly = true
        metalLayer.presentsWithTransaction = false
        metalLayer.maximumDrawableCount = 3
        metalLayer.allowsNextDrawableTimeout = true
        metalLayer.isOpaque = true
        self.layer = metalLayer
    }

    private func configurePipelines() {
        guard let device else { return }
        self.pipelines = MetalZeroCopyPipelines(device: device)
        self.fallbackTexture = sharedContext.makeSolidTexture()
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
            syncDisplayLinkRunningState()
            if !isExportSuspended && !isDisplayLinkRunning {
                requestSingleFrameRender()
            }
        } else {
            stopDisplayLink()
        }
    }

    /// Binds the zero-copy `RGBA8Unorm` render target returned by `NativePreviewCompositor.retainCompositedTexture()`
    /// along with the logical host stage rectangle where the composited canvas card should appear.
    public func submitCompositedTexture(
        _ texture: MTLTexture?,
        stageRect: CGRect?,
        stageCornerRadiusPx: Float = 16
    ) {
        bufferLock.lock()
        compositedTexture = texture
        currentStageRect = stageRect
        currentStageCornerRadiusPx = max(0, stageCornerRadiusPx)
        bufferLock.unlock()
    }

    /// Clears held compositor textures (e.g. when creating a new empty project).
    public func clearSceneBuffers() {
        bufferLock.lock()
        compositedTexture = nil
        currentStageRect = nil
        bufferLock.unlock()
    }

    @discardableResult
    public func syncDrawableSize() -> OsGpuSurfaceDesc? {
        let scale = Float(window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0)
        let logicalW = max(1.0, Float(bounds.width))
        let logicalH = max(1.0, Float(bounds.height))
        let pxW = max(1, UInt32((CGFloat(logicalW) * CGFloat(scale)).rounded()))
        let pxH = max(1, UInt32((CGFloat(logicalH) * CGFloat(scale)).rounded()))
        let previousDrawableSize = metalLayer.drawableSize
        let nextDrawableSize = CGSize(width: CGFloat(pxW), height: CGFloat(pxH))
        metalLayer.contentsScale = CGFloat(scale)
        metalLayer.drawableSize = nextDrawableSize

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

        if let vp = stageViewport?(bounds.size) ?? (try? OpenScreenEngine.computeViewport(
            containerWidth: logicalW,
            containerHeight: logicalH,
            sceneWidth: sceneWidth,
            sceneHeight: sceneHeight,
            paddingPx: paddingPx
        )) {
            lastViewportRect = vp
            onViewportChanged?(vp)
        }
        if window != nil,
           !isExportSuspended,
           !isDisplayLinkRunning,
           previousDrawableSize != nextDrawableSize,
           bounds.width >= 2,
           bounds.height >= 2 {
            requestSingleFrameRender()
        }
        return lastSurfaceDesc
    }

    /// Schedules a single coalesced on-demand frame render when the display link is paused (0 Hz idle).
    public func requestSingleFrameRender() {
        guard !isExportSuspended else { return }
        if isDisplayLinkRunning {
            return
        }
        guard !singleRenderScheduled else { return }
        singleRenderScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.singleRenderScheduled = false
            guard !self.isExportSuspended else { return }
            if self.isDisplayLinkRunning { return }
            self.tickFrame(timestamp: CACurrentMediaTime())
        }
    }

    public func renderCurrentFrame() {
        guard !isExportSuspended else {
            return
        }
        guard bounds.width >= 2, bounds.height >= 2,
              let queue = sharedContext.commandQueue,
              let pipelines else {
            return
        }
        // Single-frame non-blocking drop if all 3 in-flight slots or CAMetalLayer drawables are busy.
        guard inFlightSemaphore.wait(timeout: .now()) == .success else {
            return
        }
        guard let drawable = metalLayer.nextDrawable() else {
            inFlightSemaphore.signal()
            return
        }

        bufferLock.lock()
        let activeTexture = compositedTexture
        let stageRect = currentStageRect
        let cornerRadiusPt = currentStageCornerRadiusPx
        bufferLock.unlock()

        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = drawable.texture
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].storeAction = .store
        pass.colorAttachments[0].clearColor = MTLClearColor(red: 0, green: 0, blue: 0, alpha: 0)

        guard let cmd = queue.makeCommandBuffer(),
              let enc = cmd.makeRenderCommandEncoder(descriptor: pass) else {
            inFlightSemaphore.signal()
            return
        }
        let sem = inFlightSemaphore
        cmd.addCompletedHandler { _ in
            sem.signal()
        }

        let logicalW = max(1.0, Float(bounds.width))
        let logicalH = max(1.0, Float(bounds.height))
        let canvasW = Float(drawable.texture.width)
        let canvasH = Float(drawable.texture.height)
        let scaleFactor = Float(metalLayer.contentsScale)

        let stageNorm: SIMD4<Float> = {
            if let rect = stageRect, rect.width > 0.5, rect.height > 0.5 {
                return SIMD4<Float>(
                    Float(rect.minX) / logicalW,
                    Float(rect.minY) / logicalH,
                    Float(rect.width) / logicalW,
                    Float(rect.height) / logicalH
                )
            }
            return SIMD4<Float>(0, 0, 1, 1)
        }()

        struct PresentUniforms {
            var stageNorm: SIMD4<Float>
            var canvasSize: SIMD2<Float>
            var cornerRadiusPx: Float
            var hasTexture: UInt32
        }

        let textureToSample = activeTexture ?? fallbackTexture
        var uniforms = PresentUniforms(
            stageNorm: stageNorm,
            canvasSize: SIMD2<Float>(canvasW, canvasH),
            cornerRadiusPx: cornerRadiusPt * scaleFactor,
            hasTexture: activeTexture != nil ? 1 : 0
        )

        if let tex = textureToSample {
            enc.setRenderPipelineState(pipelines.presentPipeline)
            enc.setFragmentBytes(&uniforms, length: MemoryLayout<PresentUniforms>.stride, index: 0)
            enc.setFragmentTexture(tex, index: 0)
            enc.setFragmentSamplerState(pipelines.samplerState, index: 0)
            enc.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }

        enc.endEncoding()
        cmd.present(drawable)
        cmd.commit()
    }

    private func syncDisplayLinkRunningState() {
        guard window != nil else {
            stopDisplayLink()
            return
        }
        let shouldRun = shouldTickDisplayLink
        if #available(macOS 14.0, *) {
            if caDisplayLinkObj == nil {
                let link = self.displayLink(target: self, selector: #selector(handleCADisplayLink(_:)))
                link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
                link.isPaused = !shouldRun
                link.add(to: .main, forMode: .common)
                caDisplayLinkObj = link
            } else if let link = caDisplayLinkObj as? CADisplayLink {
                link.isPaused = !shouldRun
            }
        } else {
            if shouldRun {
                startCVDisplayLinkIfNeeded()
            } else if let link = cvDisplayLink, cvDisplayLinkActive {
                CVDisplayLinkStop(link)
                cvDisplayLinkActive = false
            }
        }
    }

    private func startCVDisplayLinkIfNeeded() {
        if let link = cvDisplayLink {
            if !cvDisplayLinkActive {
                CVDisplayLinkStart(link)
                cvDisplayLinkActive = true
            }
            return
        }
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
        cvDisplayLinkActive = true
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
        cvDisplayLinkActive = false
    }

    @available(macOS 14.0, *)
    @objc private func handleCADisplayLink(_ link: CADisplayLink) {
        guard !isExportSuspended else {
            link.isPaused = true
            return
        }
        tickFrame(timestamp: link.targetTimestamp)
    }

    private func tickFrame(timestamp: CFTimeInterval) {
        guard !isExportSuspended else { return }
        onFrameTick?(timestamp)
        renderCurrentFrame()
    }
}
#endif

#if os(macOS)
import AppKit
import COpenScreenCore
import CoreVideo
import Metal
import QuartzCore

/// Shared GPU context holding a single `MTLDevice`, `MTLCommandQueue`, and
/// `CVMetalTextureCache` so capture, preview, and compositor bind textures zero-copy.
public final class SharedMetalContext: @unchecked Sendable {
    public static let shared = SharedMetalContext()

    public let device: MTLDevice?
    public let commandQueue: MTLCommandQueue?
    public let textureCache: CVMetalTextureCache?
    private let statsLock = NSLock()
    private var _textureCacheFlushCount: UInt64 = 0

    public var textureCacheFlushCount: UInt64 {
        statsLock.lock()
        defer { statsLock.unlock() }
        return _textureCacheFlushCount
    }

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

    /// Flushes completed CoreVideo Metal texture cache entries to prevent IOSurface VRAM creep.
    public func flushTextureCache() {
        guard let textureCache else { return }
        CVMetalTextureCacheFlush(textureCache, 0)
        statsLock.lock()
        _textureCacheFlushCount &+= 1
        statsLock.unlock()
    }

    /// Creates a minimal 1x1 fallback GPU texture when no video frame is bound yet.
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

    /// Creates a minimal 2x2 fallback R8 mask texture (255 = fully opaque foreground).
    public func makeSolidMaskTexture(value: UInt8 = 255) -> MTLTexture? {
        guard let device else { return nil }
        let desc = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .r8Unorm,
            width: 2,
            height: 2,
            mipmapped: false
        )
        desc.usage = [.shaderRead]
        guard let tex = device.makeTexture(descriptor: desc) else { return nil }
        let bytes: [UInt8] = [value, value, value, value]
        tex.replace(region: MTLRegionMake2D(0, 0, 2, 2), mipmapLevel: 0, withBytes: bytes, bytesPerRow: 2)
        return tex
    }
}

public struct MetalAnnotationVector: Equatable, Sendable {
    public var xNorm: Float
    public var yNorm: Float
    public var wNorm: Float
    public var hNorm: Float
    public var kind: UInt32 // 0=text, 1=figure, 2=blur/mosaic, 3=image
    public var fillColor: SIMD4<Float>
    public var strokeColor: SIMD4<Float>
    public var cornerPx: Float

    public init(
        xNorm: Float,
        yNorm: Float,
        wNorm: Float,
        hNorm: Float,
        kind: UInt32,
        fillColor: SIMD4<Float> = SIMD4<Float>(0.06, 0.08, 0.12, 0.72),
        strokeColor: SIMD4<Float> = SIMD4<Float>(0.06, 0.72, 0.51, 0.9),
        cornerPx: Float = 10
    ) {
        self.xNorm = xNorm
        self.yNorm = yNorm
        self.wNorm = wNorm
        self.hNorm = hNorm
        self.kind = kind
        self.fillColor = fillColor
        self.strokeColor = strokeColor
        self.cornerPx = cornerPx
    }
}

public struct MetalSceneRenderParams: Equatable, Sendable {
    public var bgColorTop: SIMD4<Float> = SIMD4<Float>(0.04, 0.05, 0.07, 1.0)
    public var bgColorBottom: SIMD4<Float> = SIMD4<Float>(0.07, 0.10, 0.16, 1.0)
    public var bgMotionKind: UInt32 = 0 // 0=none, 1=drift, 2=aurora, 3=waves
    public var cornerRadiusPx: Float = 14
    public var shadowIntensity: Float = 0.45
    public var zoomScale: Float = 1.0
    public var focusCenter: SIMD2<Float> = SIMD2<Float>(0.5, 0.5)
    public var rotate180: Bool = false
    public var screenCrop = SIMD4<Float>(0, 0, 1, 1) // x, y, width, height in the source

    /// Opposite texture corners in display order. Zoom focus is relative
    /// to the displayed crop. Turning a clip keeps the same source pixels.
    public var screenUV: SIMD4<Float> {
        func interval(_ origin: Float, _ length: Float, _ focus: Float) -> (Float, Float) {
            let lo = max(0, origin)
            let hi = min(1, origin + length)
            guard hi > lo else { return rotate180 ? (1, 0) : (0, 1) }
            let span = (hi - lo) / max(1, zoomScale)
            let center = lo + (rotate180 ? 1 - focus : focus) * (hi - lo)
            let start = max(lo, min(hi - span, center - span / 2))
            return rotate180 ? (start + span, start) : (start, start + span)
        }
        let x = interval(screenCrop.x, screenCrop.z, focusCenter.x)
        let y = interval(screenCrop.y, screenCrop.w, focusCenter.y)
        return SIMD4(x.0, y.0, x.1, y.1)
    }

    /// Recorded cursor samples are normalized against the original frame.
    public func screenPoint(_ sample: SIMD2<Float>) -> SIMD2<Float>? {
        let uv = screenUV
        let x = (sample.x - uv.x) / (uv.z - uv.x)
        let y = (sample.y - uv.y) / (uv.w - uv.y)
        guard (0...1).contains(x), (0...1).contains(y) else { return nil }
        return SIMD2(x, y)
    }

    public var webcamRectNorm: SIMD4<Float> = .zero // x, y, w, h relative to viewport; w=0 hidden
    /// Authoritative logical screen viewport rect (`x, y, width, height` in host view points)
    /// computed atomically alongside `webcamRectNorm` so screen and webcam layers stay in sync
    /// across clip and layout transitions during high-frequency scrubbing.
    public var screenViewportRect: SIMD4<Float>? = nil
    /// Authoritative logical preview stage canvas rect (`x, y, width, height` in host view points)
    /// matching the rounded wallpaper card so every Metal layer stays clipped inside stage bounds.
    public var stageCanvasRect: SIMD4<Float>? = nil
    public var stageCornerRadiusPx: Float = 16
    public var webcamShape: UInt32 = 1 // 0=circle, 1=rounded, 2=square, 3=block-rounded (no ring), 4=fullscreen (no ring)
    public var webcamMirror: Bool = true
    public var webcamBgMode: UInt32 = 0 // 0=original, 1=cutout, 2=blur, 3=custom
    public var webcamBlurIntensity: Float = 0.5
    public var webcamBgColorTop: SIMD4<Float> = SIMD4<Float>(0.06, 0.72, 0.51, 1.0)
    public var webcamBgColorBottom: SIMD4<Float> = SIMD4<Float>(0.06, 0.72, 0.51, 1.0)
    public var webcamBgGradientDir: SIMD2<Float> = SIMD2<Float>(0.70710677, 0.70710677)
    public var webcamBgImagePath: String? = nil
    public var hideScreenLayer: Bool = false
    public var cursorNorm: SIMD2<Float> = SIMD2<Float>(-1, -1) // <0 hides cursor
    public var cursorScale: Float = 3.6
    public var cursorClickPulse: Float = 0.0
    public var cursorSpritePath: String? = nil
    public var cursorHotspot: SIMD2<Float> = SIMD2<Float>(0.1205, 0.0881)
    public var cursorSpriteAspect: Float = 1.0
    public var annotations: [MetalAnnotationVector] = []

    public init() {}
}

/// Compiled multi-stage Metal pipeline bundle (Background, Video/Shadow/Rounded, Webcam PiP,
/// Vector Annotations & Cursor). Exposed publicly for unit verification on Apple Silicon / Intel GPUs.
public final class MetalZeroCopyPipelines {
    public let backgroundPipeline: MTLRenderPipelineState
    public let screenPipeline: MTLRenderPipelineState
    public let screenNV12Pipeline: MTLRenderPipelineState
    public let webcamPipeline: MTLRenderPipelineState
    public let vectorOverlayPipeline: MTLRenderPipelineState
    public let cursorPipeline: MTLRenderPipelineState
    public let cursorSpritePipeline: MTLRenderPipelineState
    public let samplerState: MTLSamplerState

    public static let mslShaderSource = """
    #include <metal_stdlib>
    using namespace metal;

    struct SceneUniforms {
        float4 viewportNorm;
        float4 bgColorTop;
        float4 bgColorBottom;
        float4 webcamNorm;
        float4 cursorState;
        float4 screenUV;
        float4 stageCanvasNorm;
        float2 canvasSize;
        float cornerRadiusPx;
        float shadowIntensity;
        float timeSec;
        uint bgMotionKind;
        uint webcamShape;
        uint webcamMirror;
        uint screenColorRange;
        float stageCornerRadiusPx;
        uint _pad1;
        uint _pad2;
    };

    struct WebcamEffectUniforms {
        float4 customBgColorTop;
        float4 customBgColorBottom;
        float2 customBgGradDir;
        float blurIntensity;
        uint bgMode;
        uint hasMask;
        uint hasCustomImage;
        uint _pad0;
        uint _pad1;
    };

    // 21-tap golden-angle Vogel disk matching `crates/compositor/src/shaders.metal` (`blur_webcam_bg`).
    constant float3 OS_VOGEL_TAPS[21] = {
        float3( 0.154303,  0.000000, 0.942213),
        float3(-0.197070,  0.180532, 0.836464),
        float3( 0.030165, -0.343712, 0.742584),
        float3( 0.248394,  0.323986, 0.659241),
        float3(-0.455834, -0.080631, 0.585251),
        float3( 0.431806, -0.274679, 0.519566),
        float3(-0.144431,  0.537274, 0.461253),
        float3(-0.275445, -0.530352, 0.409484),
        float3( 0.597605,  0.218244, 0.363526),
        float3(-0.621708,  0.256632, 0.322726),
        float3( 0.299704, -0.640451, 0.286505),
        float3( 0.221474,  0.706094, 0.254349),
        float3(-0.667525, -0.386844, 0.225802),
        float3( 0.783083, -0.172159, 0.200460),
        float3(-0.477903,  0.679768, 0.177961),
        float3(-0.110407, -0.852001, 0.157988),
        float3( 0.677789,  0.571241, 0.140256),
        float3(-0.912091,  0.037718, 0.124514),
        float3( 0.665301, -0.662063, 0.110540),
        float3(-0.044511,  0.962596, 0.098133),
        float3(-0.633036, -0.758588, 0.087119)
    };

    struct AnnotationUniform {
        float4 boxNorm;
        float4 fillColor;
        float4 strokeColor;
        float2 canvasSize;
        uint kind;
        float cornerPx;
    };

    struct CursorSpriteUniform {
        float4 viewportNorm;
        float4 cursorState;   // x, y (norm in viewport), scale, clickPulse
        float4 spriteMeta;    // hotspotX, hotspotY, aspectRatio, reserved
        float2 canvasSize;
        float2 reserved2;
    };

    struct QuadOut {
        float4 position [[position]];
        float2 uv;
    };

    float sdRoundedBox(float2 p, float2 halfExtents, float radius) {
        float2 q = abs(p) - halfExtents + radius;
        return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
    }

    float stageClipAlpha(float2 fragPosPx, constant SceneUniforms &u) {
        if (u.stageCanvasNorm.z <= 0.0001 || u.stageCanvasNorm.w <= 0.0001) {
            return 1.0;
        }
        float2 stageOrigin = u.stageCanvasNorm.xy * u.canvasSize;
        float2 stageSize = max(float2(1.0), u.stageCanvasNorm.zw * u.canvasSize);
        float2 localPx = fragPosPx - stageOrigin;
        float d = sdRoundedBox(localPx - stageSize * 0.5, stageSize * 0.5, u.stageCornerRadiusPx);
        return 1.0 - smoothstep(-1.0, 1.0, d);
    }

    vertex QuadOut os_fullscreen_vertex(uint vid [[vertex_id]]) {
        const float2 pos[4] = { float2(-1, 1), float2(1, 1), float2(-1, -1), float2(1, -1) };
        const float2 uvs[4] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(1, 1) };
        QuadOut out;
        out.position = float4(pos[vid], 0.0, 1.0);
        out.uv = uvs[vid];
        return out;
    }

    fragment float4 os_background_fragment(QuadOut in [[stage_in]], constant SceneUniforms &u [[buffer(0)]]) {
        float t = clamp(in.uv.x * 0.35 + in.uv.y * 0.65, 0.0, 1.0);
        float4 base = mix(u.bgColorTop, u.bgColorBottom, t);
        if (u.bgMotionKind == 1u) {
            float wave = 0.04 * sin(in.uv.x * 6.0 + u.timeSec * 0.7) * cos(in.uv.y * 5.0 - u.timeSec * 0.5);
            base.rgb = clamp(base.rgb + wave, 0.0, 1.0);
        } else if (u.bgMotionKind == 2u) {
            float glow = 0.08 * sin(in.uv.x * 4.5 + u.timeSec * 0.9) + 0.05 * cos(in.uv.y * 3.5 + u.timeSec * 0.6);
            base.rgb = clamp(base.rgb + float3(0.0, glow, glow * 0.8), 0.0, 1.0);
        } else if (u.bgMotionKind == 3u) {
            float band = 0.05 * sin((in.uv.x + in.uv.y) * 9.0 - u.timeSec * 1.1);
            base.rgb = clamp(base.rgb + band, 0.0, 1.0);
        }
        // Soft drop-shadow halo under the screen viewport rect
        if (u.shadowIntensity > 0.001) {
            float2 vpCenter = (u.viewportNorm.xy + u.viewportNorm.zw * 0.5) * u.canvasSize;
            float2 vpHalf = max(float2(1.0), u.viewportNorm.zw * u.canvasSize * 0.5);
            float2 fragPx = in.uv * u.canvasSize - float2(0.0, 10.0);
            float d = sdRoundedBox(fragPx - vpCenter, vpHalf, u.cornerRadiusPx);
            float shadow = exp(-max(d, 0.0) * 0.045) * u.shadowIntensity * 0.75;
            base.rgb = mix(base.rgb, float3(0.0), clamp(shadow, 0.0, 0.85));
        }
        return base;
    }

    vertex QuadOut os_screen_vertex(uint vid [[vertex_id]], constant SceneUniforms &u [[buffer(0)]]) {
        const float2 corners[4] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(1, 1) };
        float2 c = corners[vid];
        float2 pos01 = u.viewportNorm.xy + c * u.viewportNorm.zw;
        float2 ndc = float2(pos01.x * 2.0 - 1.0, 1.0 - pos01.y * 2.0);
        QuadOut out;
        out.position = float4(ndc, 0.0, 1.0);
        out.uv = mix(u.screenUV.xy, u.screenUV.zw, c);
        return out;
    }

    fragment float4 os_screen_fragment(QuadOut in [[stage_in]],
                                       constant SceneUniforms &u [[buffer(0)]],
                                       texture2d<float> tex [[texture(0)]],
                                       sampler samp [[sampler(0)]]) {
        float4 col = tex.sample(samp, in.uv);
        float2 vpOrigin = u.viewportNorm.xy * u.canvasSize;
        float2 vpSize = max(float2(1.0), u.viewportNorm.zw * u.canvasSize);
        float2 localPx = in.position.xy - vpOrigin;
        float d = sdRoundedBox(localPx - vpSize * 0.5, vpSize * 0.5, u.cornerRadiusPx);
        float alpha = (1.0 - smoothstep(-1.0, 1.0, d)) * stageClipAlpha(in.position.xy, u);
        return float4(col.rgb, col.a * alpha);
    }

    fragment float4 os_screen_nv12_fragment(QuadOut in [[stage_in]],
                                            constant SceneUniforms &u [[buffer(0)]],
                                            texture2d<float> yTex [[texture(0)]],
                                            texture2d<float> cbcrTex [[texture(1)]],
                                            sampler samp [[sampler(0)]]) {
        float y = yTex.sample(samp, in.uv).r;
        float2 cbcr = cbcrTex.sample(samp, in.uv).rg - float2(0.5, 0.5);
        float3 rgb;
        if (u.screenColorRange == 1u) {
            // Full-range BT.709 (420f)
            rgb.r = y + 1.5748 * cbcr.y;
            rgb.g = y - 0.187324 * cbcr.x - 0.468124 * cbcr.y;
            rgb.b = y + 1.8556 * cbcr.x;
        } else {
            // Video-range BT.709 (420v)
            float yLin = (y - (16.0 / 255.0)) * (255.0 / 219.0);
            float2 uvLin = cbcr * (255.0 / 224.0);
            rgb.r = yLin + 1.5748 * uvLin.y;
            rgb.g = yLin - 0.187324 * uvLin.x - 0.468124 * uvLin.y;
            rgb.b = yLin + 1.8556 * uvLin.x;
        }
        rgb = clamp(rgb, 0.0, 1.0);
        float2 vpOrigin = u.viewportNorm.xy * u.canvasSize;
        float2 vpSize = max(float2(1.0), u.viewportNorm.zw * u.canvasSize);
        float2 localPx = in.position.xy - vpOrigin;
        float d = sdRoundedBox(localPx - vpSize * 0.5, vpSize * 0.5, u.cornerRadiusPx);
        float alpha = (1.0 - smoothstep(-1.0, 1.0, d)) * stageClipAlpha(in.position.xy, u);
        return float4(rgb, alpha);
    }

    vertex QuadOut os_webcam_vertex(uint vid [[vertex_id]], constant SceneUniforms &u [[buffer(0)]]) {
        const float2 corners[4] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(1, 1) };
        float2 c = corners[vid];
        float2 vpRectPos = u.viewportNorm.xy + u.webcamNorm.xy * u.viewportNorm.zw;
        float2 vpRectSize = u.webcamNorm.zw * u.viewportNorm.zw;
        float2 pos01 = vpRectPos + c * vpRectSize;
        float2 ndc = float2(pos01.x * 2.0 - 1.0, 1.0 - pos01.y * 2.0);
        QuadOut out;
        out.position = float4(ndc, 0.0, 1.0);
        out.uv = float2(u.webcamMirror != 0u ? (1.0 - c.x) : c.x, c.y);
        return out;
    }

    fragment float4 os_webcam_fragment(QuadOut in [[stage_in]],
                                       constant SceneUniforms &u [[buffer(0)]],
                                       constant WebcamEffectUniforms &fx [[buffer(1)]],
                                       texture2d<float> tex [[texture(0)]],
                                       texture2d<float> maskTex [[texture(1)]],
                                       texture2d<float> customBgTex [[texture(2)]],
                                       sampler samp [[sampler(0)]]) {
        float2 source = max(float2(1.0), float2(tex.get_width(), tex.get_height()));
        float2 pipOrigin = (u.viewportNorm.xy + u.webcamNorm.xy * u.viewportNorm.zw) * u.canvasSize;
        float2 pipSize = max(float2(1.0), u.webcamNorm.zw * u.viewportNorm.zw * u.canvasSize);
        float srcAspect = source.x / source.y;
        float dstAspect = pipSize.x / pipSize.y;
        float2 scaleUV = srcAspect > dstAspect
            ? float2(dstAspect / srcAspect, 1.0)
            : float2(1.0, srcAspect / dstAspect);
        float2 uv = (in.uv - 0.5) * scaleUV + 0.5;
        float4 col = tex.sample(samp, uv);
        float2 localPx = in.position.xy - pipOrigin;
        float minDim = min(pipSize.x, pipSize.y);
        float radius = u.webcamShape == 0u ? (minDim * 0.5)
                     : (u.webcamShape == 1u ? (minDim * 0.32)
                     : (u.webcamShape == 3u ? clamp(minDim * 0.06, 8.0, 24.0)
                     : 0.0));
        float d = sdRoundedBox(localPx - pipSize * 0.5, pipSize * 0.5, radius);
        float shapeMask = (1.0 - smoothstep(-1.0, 1.0, d)) * stageClipAlpha(in.position.xy, u);
        float showRing = (u.webcamShape <= 2u) ? 1.0 : 0.0;
        float ring = showRing * smoothstep(-2.5, -1.0, d) * (1.0 - smoothstep(-1.0, 0.5, d));

        if (fx.bgMode != 0u && fx.hasMask != 0u) {
            float person = clamp(maskTex.sample(samp, uv).r, 0.0, 1.0);
            if (fx.bgMode == 1u) {
                return float4(col.rgb, shapeMask * person);
            } else if (fx.bgMode == 2u) {
                float max_r_px = max(fx.blurIntensity, 0.0) * 22.0 + 1.5;
                float2 step = (max_r_px / max(pipSize, float2(1.0))) * scaleUV;
                float noise = fract(52.9829189 * fract(0.06711056 * localPx.x + 0.00583715 * localPx.y));
                float angle = noise * 6.2831853;
                float s = sin(angle);
                float c = cos(angle);
                float3 blurSum = float3(0.0);
                float weightSum = 0.0;
                for (int k = 0; k < 21; k++) {
                    float2 p = OS_VOGEL_TAPS[k].xy;
                    float w = OS_VOGEL_TAPS[k].z;
                    float2 rot = float2(p.x * c - p.y * s, p.x * s + p.y * c);
                    float2 suv = clamp(uv + rot * step, float2(0.0), float2(1.0));
                    blurSum += tex.sample(samp, suv).rgb * w;
                    weightSum += w;
                }
                float3 blurred = blurSum / max(weightSum, 1e-4);
                float3 blended = mix(blurred, col.rgb, person);
                float3 rgb = mix(blended, float3(1.0), ring * 0.35);
                return float4(rgb, shapeMask);
            } else if (fx.bgMode == 3u) {
                float2 gp = clamp(localPx / pipSize, float2(0.0), float2(1.0));
                float3 customBg;
                if (fx.hasCustomImage != 0u) {
                    float2 bgSrc = max(float2(1.0), float2(customBgTex.get_width(), customBgTex.get_height()));
                    float bgAspect = bgSrc.x / bgSrc.y;
                    float2 bgScale = bgAspect > dstAspect
                        ? float2(dstAspect / bgAspect, 1.0)
                        : float2(1.0, bgAspect / dstAspect);
                    float2 bgUV = clamp((gp - 0.5) * bgScale + 0.5, float2(0.0), float2(1.0));
                    customBg = customBgTex.sample(samp, bgUV).rgb;
                } else {
                    float2 dir = fx.customBgGradDir;
                    float denom = max(abs(dir.x) + abs(dir.y), 1e-4);
                    float t = clamp(0.5 + dot(gp - 0.5, dir) / denom, 0.0, 1.0);
                    customBg = mix(fx.customBgColorTop.rgb, fx.customBgColorBottom.rgb, t);
                }
                float3 blended = mix(customBg, col.rgb, person);
                float3 rgb = mix(blended, float3(1.0), ring * 0.35);
                return float4(rgb, shapeMask);
            }
        }

        float3 rgb = mix(col.rgb, float3(1.0), ring * 0.35);
        return float4(rgb, shapeMask);
    }

    vertex QuadOut os_annotation_vertex(uint vid [[vertex_id]], constant AnnotationUniform &a [[buffer(0)]]) {
        const float2 corners[4] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(1, 1) };
        float2 c = corners[vid];
        float2 pos01 = a.boxNorm.xy + c * a.boxNorm.zw;
        float2 ndc = float2(pos01.x * 2.0 - 1.0, 1.0 - pos01.y * 2.0);
        QuadOut out;
        out.position = float4(ndc, 0.0, 1.0);
        out.uv = c;
        return out;
    }

    fragment float4 os_annotation_fragment(QuadOut in [[stage_in]], constant AnnotationUniform &a [[buffer(0)]]) {
        float2 boxOrigin = a.boxNorm.xy * a.canvasSize;
        float2 boxSize = max(float2(1.0), a.boxNorm.zw * a.canvasSize);
        float2 localPx = in.position.xy - boxOrigin;
        float d = sdRoundedBox(localPx - boxSize * 0.5, boxSize * 0.5, a.cornerPx);
        float fillMask = 1.0 - smoothstep(-1.0, 1.0, d);
        float borderMask = smoothstep(-2.5, -1.0, d) * (1.0 - smoothstep(-1.0, 0.5, d));
        if (a.kind == 2u) {
            float2 cell = floor(in.uv * 12.0);
            float checker = fmod(cell.x + cell.y, 2.0) * 0.08;
            return float4(a.fillColor.rgb + checker, a.fillColor.a * fillMask);
        }
        float4 col = mix(a.fillColor, a.strokeColor, borderMask);
        return float4(col.rgb, col.a * fillMask);
    }

    vertex QuadOut os_cursor_vertex(uint vid [[vertex_id]], constant SceneUniforms &u [[buffer(0)]]) {
        const float2 corners[4] = { float2(-1, -1), float2(1, -1), float2(-1, 1), float2(1, 1) };
        float2 c = corners[vid];
        float2 center01 = u.viewportNorm.xy + u.cursorState.xy * u.viewportNorm.zw;
        float radiusPx = 18.0 * max(0.5, u.cursorState.z);
        float2 halfSize01 = float2(radiusPx) / max(float2(1.0), u.canvasSize);
        float2 pos01 = center01 + c * halfSize01;
        float2 ndc = float2(pos01.x * 2.0 - 1.0, 1.0 - pos01.y * 2.0);
        QuadOut out;
        out.position = float4(ndc, 0.0, 1.0);
        out.uv = c;
        return out;
    }

    fragment float4 os_cursor_fragment(QuadOut in [[stage_in]], constant SceneUniforms &u [[buffer(0)]]) {
        float dist = length(in.uv);
        float dotAlpha = 1.0 - smoothstep(0.22, 0.28, dist);
        float ring = smoothstep(0.32, 0.36, dist) * (1.0 - smoothstep(0.42, 0.48, dist));
        float pulseRing = smoothstep(0.55, 0.62, dist) * (1.0 - smoothstep(0.82, 0.92, dist)) * u.cursorState.w;
        float3 col = mix(float3(1.0), float3(0.06, 0.72, 0.51), clamp(ring + pulseRing, 0.0, 1.0));
        float alpha = clamp(dotAlpha + ring * 0.9 + pulseRing * 0.8, 0.0, 1.0);
        return float4(col, alpha);
    }

    vertex QuadOut os_cursor_sprite_vertex(uint vid [[vertex_id]], constant CursorSpriteUniform &c [[buffer(0)]]) {
        const float2 corners[4] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(1, 1) };
        float2 uv = corners[vid];
        float2 vpPx = max(float2(1.0), c.viewportNorm.zw * c.canvasSize);
        float baseUnit = min(vpPx.x, vpPx.y);
        float bounceScale = max(0.65, 1.0 - 0.16 * clamp(c.cursorState.w, 0.0, 1.0));
        float spriteH = (34.0 / 1080.0) * baseUnit * max(0.5, c.cursorState.z) * bounceScale;
        float spriteW = spriteH * max(0.2, c.spriteMeta.z);
        float2 anchorPx = (c.viewportNorm.xy + c.cursorState.xy * c.viewportNorm.zw) * c.canvasSize;
        float2 originPx = anchorPx - float2(c.spriteMeta.x * spriteW, c.spriteMeta.y * spriteH);
        float2 posPx = originPx + uv * float2(spriteW, spriteH);
        float2 pos01 = posPx / max(float2(1.0), c.canvasSize);
        float2 ndc = float2(pos01.x * 2.0 - 1.0, 1.0 - pos01.y * 2.0);
        QuadOut out;
        out.position = float4(ndc, 0.0, 1.0);
        out.uv = uv;
        return out;
    }

    fragment float4 os_cursor_sprite_fragment(QuadOut in [[stage_in]],
                                              texture2d<float> tex [[texture(0)]],
                                              sampler samp [[sampler(0)]]) {
        float4 c = tex.sample(samp, in.uv);
        float3 rgb = c.a > 0.001 ? clamp(c.rgb / c.a, 0.0, 1.0) : float3(0.0);
        return float4(rgb, c.a);
    }
    """

    public init?(device: MTLDevice) {
        guard let library = try? device.makeLibrary(source: Self.mslShaderSource, options: nil) else {
            return nil
        }

        func makePipeline(vertex: String, fragment: String, blending: Bool) -> MTLRenderPipelineState? {
            guard let vFn = library.makeFunction(name: vertex),
                  let fFn = library.makeFunction(name: fragment) else {
                return nil
            }
            let desc = MTLRenderPipelineDescriptor()
            desc.vertexFunction = vFn
            desc.fragmentFunction = fFn
            let att = desc.colorAttachments[0]!
            att.pixelFormat = .bgra8Unorm
            att.isBlendingEnabled = blending
            if blending {
                att.rgbBlendOperation = .add
                att.alphaBlendOperation = .add
                att.sourceRGBBlendFactor = .sourceAlpha
                att.destinationRGBBlendFactor = .oneMinusSourceAlpha
                att.sourceAlphaBlendFactor = .one
                att.destinationAlphaBlendFactor = .oneMinusSourceAlpha
            }
            return try? device.makeRenderPipelineState(descriptor: desc)
        }

        guard let bg = makePipeline(vertex: "os_fullscreen_vertex", fragment: "os_background_fragment", blending: false),
              let screen = makePipeline(vertex: "os_screen_vertex", fragment: "os_screen_fragment", blending: true),
              let screenNV12 = makePipeline(vertex: "os_screen_vertex", fragment: "os_screen_nv12_fragment", blending: true),
              let webcam = makePipeline(vertex: "os_webcam_vertex", fragment: "os_webcam_fragment", blending: true),
              let vector = makePipeline(vertex: "os_annotation_vertex", fragment: "os_annotation_fragment", blending: true),
              let cursor = makePipeline(vertex: "os_cursor_vertex", fragment: "os_cursor_fragment", blending: true),
              let cursorSprite = makePipeline(vertex: "os_cursor_sprite_vertex", fragment: "os_cursor_sprite_fragment", blending: true) else {
            return nil
        }

        let sampDesc = MTLSamplerDescriptor()
        sampDesc.minFilter = .linear
        sampDesc.magFilter = .linear
        sampDesc.sAddressMode = .clampToEdge
        sampDesc.tAddressMode = .clampToEdge
        guard let sampler = device.makeSamplerState(descriptor: sampDesc) else {
            return nil
        }

        self.backgroundPipeline = bg
        self.screenPipeline = screen
        self.screenNV12Pipeline = screenNV12
        self.webcamPipeline = webcam
        self.vectorOverlayPipeline = vector
        self.cursorPipeline = cursor
        self.cursorSpritePipeline = cursorSprite
        self.samplerState = sampler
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
    public private(set) var pipelines: MetalZeroCopyPipelines?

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
    /// Supply the SwiftUI stage's fitted screen when it already draws the
    /// wallpaper and shadow. Standalone Metal hosts still paint a backdrop.
    public var stageViewport: ((CGSize) -> OsViewportRect)? {
        didSet {
            metalLayer.isOpaque = stageViewport == nil
            needsLayout = true
        }
    }

    private var cvDisplayLink: CVDisplayLink?
    private var cvDisplayLinkActive: Bool = false
    private var caDisplayLinkObj: AnyObject?
    private var currentScreenBuffer: CVPixelBuffer?
    private var currentWebcamBuffer: CVPixelBuffer?
    private var currentParams = MetalSceneRenderParams()
    private var fallbackTexture: MTLTexture?
    private var fallbackMaskTexture: MTLTexture?
    private var webcamMaskTexture: MTLTexture?
    private var pendingWebcamMask: (bytes: [UInt8], width: Int, height: Int, version: UInt64)?
    private var uploadedWebcamMaskVersion: UInt64 = 0
    private var hasUploadedWebcamMask: Bool = false
    private var cursorTextureCache: [String: MTLTexture] = [:]
    private var customBgTextureCache: [String: MTLTexture] = [:]
    private var startTimestamp = CACurrentMediaTime()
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
        stopDisplayLink()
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
        self.fallbackMaskTexture = sharedContext.makeSolidMaskTexture()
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

    public func submitZeroCopyFrame(
        _ pixelBuffer: CVPixelBuffer?,
        zoomScale: Float = 1.0,
        focusCenter: SIMD2<Float> = SIMD2<Float>(0.5, 0.5)
    ) {
        bufferLock.lock()
        if let pixelBuffer {
            currentScreenBuffer = pixelBuffer
        }
        currentParams.zoomScale = max(1.0, zoomScale)
        currentParams.focusCenter = focusCenter
        bufferLock.unlock()
    }

    /// Clears held screen and webcam pixel buffers (e.g. when creating a new empty project).
    public func clearSceneBuffers() {
        bufferLock.lock()
        currentScreenBuffer = nil
        currentWebcamBuffer = nil
        currentParams = MetalSceneRenderParams()
        pendingWebcamMask = nil
        hasUploadedWebcamMask = false
        bufferLock.unlock()
    }

    /// Thread-safe upload queue for the latest ONNX R8 webcam segmentation mask (`256x144`).
    /// Uploaded lazily to `MTLTexture` on the Metal render pass without blocking the caller.
    public func updateWebcamMask(_ maskBytes: [UInt8], width: Int, height: Int) {
        guard width > 0, height > 0, maskBytes.count >= width * height else { return }
        bufferLock.lock()
        let nextVersion = (pendingWebcamMask?.version ?? uploadedWebcamMaskVersion) &+ 1
        pendingWebcamMask = (maskBytes, width, height, nextVersion == 0 ? 1 : nextVersion)
        bufferLock.unlock()
    }

    /// Clears any active webcam segmentation mask so the shader renders raw webcam video.
    public func clearWebcamMask() {
        bufferLock.lock()
        pendingWebcamMask = nil
        hasUploadedWebcamMask = false
        bufferLock.unlock()
    }

    /// Submits screen + webcam `CVPixelBuffer`s and full scene render uniforms without CPU copy.
    public func submitZeroCopyScene(
        screenBuffer: CVPixelBuffer?,
        webcamBuffer: CVPixelBuffer?,
        params: MetalSceneRenderParams
    ) {
        bufferLock.lock()
        if let screenBuffer {
            currentScreenBuffer = screenBuffer
        }
        if let webcamBuffer {
            currentWebcamBuffer = webcamBuffer
        }
        currentParams = params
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
    /// No-ops during active export suspension or when the continuous display link is already ticking.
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
        let screenBuffer = currentScreenBuffer
        let webcamBuffer = currentWebcamBuffer
        let params = currentParams
        let maskUpload = pendingWebcamMask
        var maskReady = hasUploadedWebcamMask
        bufferLock.unlock()

        if let maskUpload, maskUpload.version != uploadedWebcamMaskVersion {
            if uploadWebcamMaskTexture(maskUpload.bytes, width: maskUpload.width, height: maskUpload.height) {
                uploadedWebcamMaskVersion = maskUpload.version
                maskReady = true
                bufferLock.lock()
                if pendingWebcamMask?.version == maskUpload.version {
                    hasUploadedWebcamMask = true
                }
                bufferLock.unlock()
            }
        }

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
        let vp: OsViewportRect
        if let rawVP = params.screenViewportRect,
           rawVP.z > 0.5,
           rawVP.w > 0.5 {
            let authoritativeVP = OsViewportRect(x: rawVP.x, y: rawVP.y, width: rawVP.z, height: rawVP.w, scale: 1)
            vp = authoritativeVP
            let changed = lastViewportRect.map { prev in
                abs(prev.x - authoritativeVP.x) > 0.25
                    || abs(prev.y - authoritativeVP.y) > 0.25
                    || abs(prev.width - authoritativeVP.width) > 0.25
                    || abs(prev.height - authoritativeVP.height) > 0.25
            } ?? true
            if changed {
                lastViewportRect = authoritativeVP
                onViewportChanged?(authoritativeVP)
            }
        } else {
            vp = lastViewportRect ?? OsViewportRect(x: 0, y: 0, width: logicalW, height: logicalH, scale: 1)
        }
        let canvasW = Float(drawable.texture.width)
        let canvasH = Float(drawable.texture.height)
        let scaleFactor = Float(metalLayer.contentsScale)

        struct SceneUniforms {
            var viewportNorm: SIMD4<Float>
            var bgColorTop: SIMD4<Float>
            var bgColorBottom: SIMD4<Float>
            var webcamNorm: SIMD4<Float>
            var cursorState: SIMD4<Float>
            var screenUV: SIMD4<Float>
            var stageCanvasNorm: SIMD4<Float>
            var canvasSize: SIMD2<Float>
            var cornerRadiusPx: Float
            var shadowIntensity: Float
            var timeSec: Float
            var bgMotionKind: UInt32
            var webcamShape: UInt32
            var webcamMirror: UInt32
            var screenColorRange: UInt32
            var stageCornerRadiusPx: Float
            var _pad1: UInt32
            var _pad2: UInt32
        }

        let screenFmt = screenBuffer.map { CVPixelBufferGetPixelFormatType($0) }
        let isScreenNV12 = (screenFmt == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
            || screenFmt == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)
        let screenColorRange: UInt32 = (screenFmt == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange) ? 1 : 0

        let vpNorm = SIMD4<Float>(vp.x / logicalW, vp.y / logicalH, vp.width / logicalW, vp.height / logicalH)
        let stageCanvasNorm: SIMD4<Float> = {
            guard let rect = params.stageCanvasRect, rect.z > 0.5, rect.w > 0.5 else {
                return .zero
            }
            return SIMD4<Float>(
                rect.x / logicalW,
                rect.y / logicalH,
                rect.z / logicalW,
                rect.w / logicalH
            )
        }()
        var uniforms = SceneUniforms(
            viewportNorm: vpNorm,
            bgColorTop: params.bgColorTop,
            bgColorBottom: params.bgColorBottom,
            webcamNorm: params.webcamRectNorm,
            cursorState: SIMD4<Float>(params.cursorNorm.x, params.cursorNorm.y, params.cursorScale, params.cursorClickPulse),
            screenUV: params.screenUV,
            stageCanvasNorm: stageCanvasNorm,
            canvasSize: SIMD2<Float>(canvasW, canvasH),
            cornerRadiusPx: params.cornerRadiusPx * scaleFactor,
            shadowIntensity: params.shadowIntensity,
            timeSec: Float(CACurrentMediaTime() - startTimestamp),
            bgMotionKind: params.bgMotionKind,
            webcamShape: params.webcamShape,
            webcamMirror: params.webcamMirror ? 1 : 0,
            screenColorRange: screenColorRange,
            stageCornerRadiusPx: params.stageCornerRadiusPx * scaleFactor,
            _pad1: 0,
            _pad2: 0
        )

        // 1. Background + Gradient + Motion + Drop Shadow pass
        if stageViewport == nil {
            enc.setRenderPipelineState(pipelines.backgroundPipeline)
            enc.setFragmentBytes(&uniforms, length: MemoryLayout<SceneUniforms>.stride, index: 0)
            enc.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }

        // Enforce hard GPU scissor bounds to the preview stage card so neither Dual Frame / Vertical
        // webcam tiles nor cursor/annotation overlays can ever bleed outside the stage rectangle.
        if let stageRect = params.stageCanvasRect, stageRect.z > 0.5, stageRect.w > 0.5 {
            let texW = drawable.texture.width
            let texH = drawable.texture.height
            let sx = max(0, min(texW - 1, Int(floor(Double(stageRect.x * scaleFactor)))))
            let sy = max(0, min(texH - 1, Int(floor(Double(stageRect.y * scaleFactor)))))
            let sMaxX = max(sx, min(texW, Int(ceil(Double((stageRect.x + stageRect.z) * scaleFactor)))))
            let sMaxY = max(sy, min(texH, Int(ceil(Double((stageRect.y + stageRect.w) * scaleFactor)))))
            let sw = max(0, sMaxX - sx)
            let sh = max(0, sMaxY - sy)
            if sw > 0 && sh > 0 {
                enc.setScissorRect(MTLScissorRect(x: sx, y: sy, width: sw, height: sh))
            }
        }

        // 2. Screen Video Texture Zero-Copy pass (CVPixelBuffer -> CVMetalTextureCache -> MTLTexture)
        // Supports native bi-planar NV12 (420v/420f) AND single-plane 32BGRA with zero CPU copy.
        if !params.hideScreenLayer {
            if isScreenNV12,
               let sb = screenBuffer,
               let yTex = sharedContext.makeZeroCopyTexture(from: sb, pixelFormat: .r8Unorm, planeIndex: 0),
               let cbcrTex = sharedContext.makeZeroCopyTexture(from: sb, pixelFormat: .rg8Unorm, planeIndex: 1) {
                enc.setRenderPipelineState(pipelines.screenNV12Pipeline)
                enc.setVertexBytes(&uniforms, length: MemoryLayout<SceneUniforms>.stride, index: 0)
                enc.setFragmentBytes(&uniforms, length: MemoryLayout<SceneUniforms>.stride, index: 0)
                enc.setFragmentTexture(yTex, index: 0)
                enc.setFragmentTexture(cbcrTex, index: 1)
                enc.setFragmentSamplerState(pipelines.samplerState, index: 0)
                enc.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
            } else if let screenTex = (screenBuffer.flatMap { sharedContext.makeZeroCopyTexture(from: $0) }
                ?? (stageViewport == nil ? fallbackTexture : nil)) {
                enc.setRenderPipelineState(pipelines.screenPipeline)
                enc.setVertexBytes(&uniforms, length: MemoryLayout<SceneUniforms>.stride, index: 0)
                enc.setFragmentBytes(&uniforms, length: MemoryLayout<SceneUniforms>.stride, index: 0)
                enc.setFragmentTexture(screenTex, index: 0)
                enc.setFragmentSamplerState(pipelines.samplerState, index: 0)
                enc.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
            }
        }

        // 3. Webcam PiP pass (zero-copy CVPixelBuffer + optional ONNX R8 segmentation mask)
        if params.webcamRectNorm.z > 0.001,
           let webcamTex = webcamBuffer.flatMap({ sharedContext.makeZeroCopyTexture(from: $0) }) {
            struct WebcamEffectUniforms {
                var customBgColorTop: SIMD4<Float>
                var customBgColorBottom: SIMD4<Float>
                var customBgGradDir: SIMD2<Float>
                var blurIntensity: Float
                var bgMode: UInt32
                var hasMask: UInt32
                var hasCustomImage: UInt32
                var _pad0: UInt32
                var _pad1: UInt32
            }

            let activeMaskTex = (params.webcamBgMode != 0 && maskReady) ? webcamMaskTexture : nil
            let customBgTex: MTLTexture? = (params.webcamBgMode == 3 && activeMaskTex != nil)
                ? params.webcamBgImagePath.flatMap { loadCustomBgTexture(path: $0) }
                : nil
            var fxUniform = WebcamEffectUniforms(
                customBgColorTop: params.webcamBgColorTop,
                customBgColorBottom: params.webcamBgColorBottom,
                customBgGradDir: params.webcamBgGradientDir,
                blurIntensity: params.webcamBlurIntensity,
                bgMode: params.webcamBgMode,
                hasMask: activeMaskTex != nil ? 1 : 0,
                hasCustomImage: customBgTex != nil ? 1 : 0,
                _pad0: 0,
                _pad1: 0
            )
            enc.setRenderPipelineState(pipelines.webcamPipeline)
            enc.setVertexBytes(&uniforms, length: MemoryLayout<SceneUniforms>.stride, index: 0)
            enc.setFragmentBytes(&uniforms, length: MemoryLayout<SceneUniforms>.stride, index: 0)
            enc.setFragmentBytes(&fxUniform, length: MemoryLayout<WebcamEffectUniforms>.stride, index: 1)
            enc.setFragmentTexture(webcamTex, index: 0)
            enc.setFragmentTexture(activeMaskTex ?? fallbackMaskTexture, index: 1)
            enc.setFragmentTexture(customBgTex ?? fallbackTexture, index: 2)
            enc.setFragmentSamplerState(pipelines.samplerState, index: 0)
            enc.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }

        // 4. Vector Annotations pass
        struct AnnotationUniform {
            var boxNorm: SIMD4<Float>
            var fillColor: SIMD4<Float>
            var strokeColor: SIMD4<Float>
            var canvasSize: SIMD2<Float>
            var kind: UInt32
            var cornerPx: Float
        }

        if !params.annotations.isEmpty {
            enc.setRenderPipelineState(pipelines.vectorOverlayPipeline)
            for ann in params.annotations {
                var aUniform = AnnotationUniform(
                    boxNorm: SIMD4<Float>(
                        vpNorm.x + ann.xNorm * vpNorm.z,
                        vpNorm.y + ann.yNorm * vpNorm.w,
                        ann.wNorm * vpNorm.z,
                        ann.hNorm * vpNorm.w
                    ),
                    fillColor: ann.fillColor,
                    strokeColor: ann.strokeColor,
                    canvasSize: SIMD2<Float>(canvasW, canvasH),
                    kind: ann.kind,
                    cornerPx: ann.cornerPx * scaleFactor
                )
                enc.setVertexBytes(&aUniform, length: MemoryLayout<AnnotationUniform>.stride, index: 0)
                enc.setFragmentBytes(&aUniform, length: MemoryLayout<AnnotationUniform>.stride, index: 0)
                enc.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
            }
        }

        // 5. Editable Cursor pass (real themed PNG sprite texture with hotspot, dot fallback)
        if params.cursorNorm.x >= 0 && params.cursorNorm.y >= 0 {
            if let spritePath = params.cursorSpritePath,
               let spriteTex = loadCursorSpriteTexture(path: spritePath) {
                struct CursorSpriteUniform {
                    var viewportNorm: SIMD4<Float>
                    var cursorState: SIMD4<Float>
                    var spriteMeta: SIMD4<Float>
                    var canvasSize: SIMD2<Float>
                    var reserved2: SIMD2<Float>
                }
                var cUniform = CursorSpriteUniform(
                    viewportNorm: vpNorm,
                    cursorState: SIMD4<Float>(params.cursorNorm.x, params.cursorNorm.y, params.cursorScale, params.cursorClickPulse),
                    spriteMeta: SIMD4<Float>(params.cursorHotspot.x, params.cursorHotspot.y, params.cursorSpriteAspect, 0),
                    canvasSize: SIMD2<Float>(canvasW, canvasH),
                    reserved2: .zero
                )
                enc.setRenderPipelineState(pipelines.cursorSpritePipeline)
                enc.setVertexBytes(&cUniform, length: MemoryLayout<CursorSpriteUniform>.stride, index: 0)
                enc.setFragmentTexture(spriteTex, index: 0)
                enc.setFragmentSamplerState(pipelines.samplerState, index: 0)
                enc.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
            } else {
                enc.setRenderPipelineState(pipelines.cursorPipeline)
                enc.setVertexBytes(&uniforms, length: MemoryLayout<SceneUniforms>.stride, index: 0)
                enc.setFragmentBytes(&uniforms, length: MemoryLayout<SceneUniforms>.stride, index: 0)
                enc.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
            }
        }

        enc.endEncoding()
        cmd.present(drawable)
        cmd.commit()
        sharedContext.flushTextureCache()
    }

    private func uploadWebcamMaskTexture(_ bytes: [UInt8], width: Int, height: Int) -> Bool {
        guard let device, width > 0, height > 0, bytes.count >= width * height else { return false }
        if webcamMaskTexture == nil || webcamMaskTexture?.width != width || webcamMaskTexture?.height != height {
            let desc = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: .r8Unorm,
                width: width,
                height: height,
                mipmapped: false
            )
            desc.usage = [.shaderRead]
            webcamMaskTexture = device.makeTexture(descriptor: desc)
        }
        guard let tex = webcamMaskTexture else { return false }
        bytes.withUnsafeBytes { raw in
            if let base = raw.baseAddress {
                tex.replace(
                    region: MTLRegionMake2D(0, 0, width, height),
                    mipmapLevel: 0,
                    withBytes: base,
                    bytesPerRow: width
                )
            }
        }
        return true
    }

    private func loadCustomBgTexture(path: String) -> MTLTexture? {
        if let cached = customBgTextureCache[path] {
            return cached
        }
        guard let tex = loadBgraImageTexture(path: path) else { return nil }
        if customBgTextureCache.count >= 8 {
            customBgTextureCache.removeAll()
        }
        customBgTextureCache[path] = tex
        return tex
    }

    private func loadCursorSpriteTexture(path: String) -> MTLTexture? {
        if let cached = cursorTextureCache[path] {
            return cached
        }
        guard let tex = loadBgraImageTexture(path: path) else { return nil }
        cursorTextureCache[path] = tex
        return tex
    }

    private func loadBgraImageTexture(path: String) -> MTLTexture? {
        guard let device,
              let nsImg = NSImage(contentsOfFile: path),
              let cgImage = nsImg.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            return nil
        }
        let width = cgImage.width
        let height = cgImage.height
        guard width > 0, height > 0 else { return nil }
        let bytesPerRow = width * 4
        var pixels = [UInt8](repeating: 0, count: bytesPerRow * height)
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
        guard let ctx = CGContext(
            data: &pixels,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: bytesPerRow,
            space: colorSpace,
            bitmapInfo: bitmapInfo
        ) else {
            return nil
        }
        ctx.clear(CGRect(x: 0, y: 0, width: width, height: height))
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))

        let desc = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm,
            width: width,
            height: height,
            mipmapped: false
        )
        desc.usage = [.shaderRead]
        guard let tex = device.makeTexture(descriptor: desc) else { return nil }
        pixels.withUnsafeBytes { raw in
            if let base = raw.baseAddress {
                tex.replace(
                    region: MTLRegionMake2D(0, 0, width, height),
                    mipmapLevel: 0,
                    withBytes: base,
                    bytesPerRow: bytesPerRow
                )
            }
        }
        return tex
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

    public func startDisplayLink() {
        isContinuousDisplayLinkEnabled = true
        if window != nil {
            syncDisplayLinkRunningState()
        } else if !isExportSuspended {
            if #available(macOS 14.0, *) {
                if let link = caDisplayLinkObj as? CADisplayLink {
                    link.isPaused = false
                }
            } else {
                startCVDisplayLinkIfNeeded()
            }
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

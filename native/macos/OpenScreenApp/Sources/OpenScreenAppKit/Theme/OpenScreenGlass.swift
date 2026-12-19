import AppKit
import OpenScreenCoreBridge
import QuartzCore
import SwiftUI

/// Surface tier for pure-native macOS glass and vibrancy chrome.
public enum OpenScreenGlassRole: Equatable, Hashable, Sendable {
    /// Floating overlay surfaces inside a transparent `NSPanel` (HUD bar, HUD popovers).
    case floatingHud
    /// Floating in-window chrome surfaces (floating Inspector card, Facet Rail, Wordmark menu).
    case popoverChrome
    /// Compact in-chrome Liquid Glass control capsule (e.g. `Media | Edit | Record` switcher).
    case controlPill
}

/// Pure-native AppKit `NSVisualEffectView` wrapper with `.continuous` squircle corners and
/// diff-guarded `updateNSView` (zero redundant AppKit layer mutations on SwiftUI ticks).
public struct VisualEffectBackdropView: NSViewRepresentable {
    public let material: NSVisualEffectView.Material
    public let blendingMode: NSVisualEffectView.BlendingMode
    public let state: NSVisualEffectView.State
    public let cornerRadius: CGFloat
    public let isCapsule: Bool

    public init(
        material: NSVisualEffectView.Material,
        blendingMode: NSVisualEffectView.BlendingMode,
        state: NSVisualEffectView.State = .active,
        cornerRadius: CGFloat = 0,
        isCapsule: Bool = false
    ) {
        self.material = material
        self.blendingMode = blendingMode
        self.state = state
        self.cornerRadius = cornerRadius
        self.isCapsule = isCapsule
    }

    @MainActor
    public func makeNSView(context: Context) -> ContinuousVisualEffectNSView {
        let view = ContinuousVisualEffectNSView()
        view.material = material
        view.blendingMode = blendingMode
        view.state = state
        view.isEmphasized = false
        view.wantsLayer = true
        view.targetCornerRadius = cornerRadius
        view.isCapsuleShape = isCapsule
        view.applyContinuousCornerMaskIfNeeded()
        return view
    }

    @MainActor
    public func updateNSView(_ nsView: ContinuousVisualEffectNSView, context: Context) {
        if nsView.material != material {
            nsView.material = material
        }
        if nsView.blendingMode != blendingMode {
            nsView.blendingMode = blendingMode
        }
        if nsView.state != state {
            nsView.state = state
        }
        if nsView.targetCornerRadius != cornerRadius || nsView.isCapsuleShape != isCapsule {
            nsView.targetCornerRadius = cornerRadius
            nsView.isCapsuleShape = isCapsule
            nsView.applyContinuousCornerMaskIfNeeded()
        }
    }
}

/// `NSVisualEffectView` subclass that preserves `.continuous` squircle curvature across resizes
/// (including capsule pills whose radius tracks `min(width, height) * 0.5`).
public final class ContinuousVisualEffectNSView: NSVisualEffectView {
    var targetCornerRadius: CGFloat = 0
    var isCapsuleShape: Bool = false
    private var lastMaskRadius: CGFloat = -1

    public override func layout() {
        super.layout()
        applyContinuousCornerMaskIfNeeded()
    }

    private static func makeStretchableMaskImage(cornerRadius: CGFloat) -> NSImage {
        let r = max(1, ceil(cornerRadius))
        let edge = 2 * r + 1
        let size = NSSize(width: edge, height: edge)
        let image = NSImage(size: size, flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: cornerRadius, yRadius: cornerRadius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: r, left: r, bottom: r, right: r)
        image.resizingMode = .stretch
        return image
    }

    func applyContinuousCornerMaskIfNeeded() {
        if !wantsLayer {
            wantsLayer = true
        }
        guard let layer else { return }
        let resolvedRadius = isCapsuleShape
            ? min(bounds.width, bounds.height) * 0.5
            : targetCornerRadius
        if layer.cornerCurve != .continuous {
            layer.cornerCurve = .continuous
        }
        if layer.cornerRadius != resolvedRadius {
            layer.cornerRadius = resolvedRadius
        }
        let shouldMask = resolvedRadius > 0
        if layer.masksToBounds != shouldMask {
            layer.masksToBounds = shouldMask
        }
        if shouldMask {
            if abs(lastMaskRadius - resolvedRadius) > 0.25 {
                lastMaskRadius = resolvedRadius
                maskImage = Self.makeStretchableMaskImage(cornerRadius: resolvedRadius)
            }
        } else if lastMaskRadius > 0 || maskImage != nil {
            lastMaskRadius = 0
            maskImage = nil
        }
    }
}

/// Non-hit-testing tint + specular rim overlay used inside legacy `NSVisualEffectView` panels.
private final class NonInteractiveTintBorderView: NSView {
    private let tintFillColor: NSColor
    private let rimBorderColor: NSColor
    private var targetCornerRadius: CGFloat

    init(frame: NSRect, cornerRadius: CGFloat, tintColor: NSColor, borderColor: NSColor) {
        self.targetCornerRadius = cornerRadius
        self.tintFillColor = tintColor
        self.rimBorderColor = borderColor
        super.init(frame: frame)
        wantsLayer = true
        autoresizingMask = [.width, .height]
        applyLayerStyle()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }

    override func layout() {
        super.layout()
        applyLayerStyle()
    }

    func updateCornerRadius(_ cornerRadius: CGFloat) {
        if targetCornerRadius != cornerRadius {
            targetCornerRadius = cornerRadius
        }
        applyLayerStyle()
    }

    private func applyLayerStyle() {
        guard let layer else { return }
        layer.backgroundColor = tintFillColor.cgColor
        layer.borderWidth = 1.0
        layer.borderColor = rimBorderColor.cgColor
        layer.cornerRadius = targetCornerRadius
        layer.cornerCurve = .continuous
        layer.masksToBounds = true
    }
}

/// 100% opaque continuous-corner backdrop view used when Reduce Transparency or Increase Contrast is active.
private final class OpaqueFloatingPanelBackdropView: NSView {
    private let fillColor: NSColor
    private let borderColor: NSColor
    private var targetCornerRadius: CGFloat
    private let borderWidth: CGFloat

    init(
        frame: NSRect,
        cornerRadius: CGFloat,
        fillColor: NSColor,
        borderColor: NSColor,
        borderWidth: CGFloat = 1.5
    ) {
        self.targetCornerRadius = cornerRadius
        self.fillColor = fillColor
        self.borderColor = borderColor
        self.borderWidth = borderWidth
        super.init(frame: frame)
        wantsLayer = true
        autoresizingMask = [.width, .height]
        applyLayerStyle()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func layout() {
        super.layout()
        applyLayerStyle()
    }

    func updateCornerRadius(_ cornerRadius: CGFloat) {
        if targetCornerRadius != cornerRadius {
            targetCornerRadius = cornerRadius
        }
        applyLayerStyle()
    }

    private func applyLayerStyle() {
        guard let layer else { return }
        layer.backgroundColor = fillColor.cgColor
        layer.borderWidth = borderWidth
        layer.borderColor = borderColor.cgColor
        layer.cornerRadius = targetCornerRadius
        layer.cornerCurve = .continuous
        layer.masksToBounds = true
    }
}

/// Pure-native AppKit root-view factory for tight-sized floating `NSPanel` chrome (HUD bar & popovers):
/// - Reduce Transparency / Increase Contrast: opaque solid surface with `.continuous` squircle corners + 1.5pt border.
/// - macOS 26+ (Tahoe / SDK 26+): native AppKit `NSGlassEffectView` directly as `panel.contentView` with
///   `contentView` hosting the transparent, corner-masked SwiftUI `NSHostingView` (single unified continuous
///   squircle backdrop — zero double border, zero corner bleed, zero rectangular shadow halo).
/// - macOS 13–15: `ContinuousVisualEffectNSView(.hudWindow, .behindWindow, .active)` with smoked tint + rim border.
@MainActor
public enum OpenScreenFloatingGlassHost {
    public static let defaultFloatingHudTint = NSColor(srgbRed: 0.06, green: 0.08, blue: 0.12, alpha: 0.62)
    public static let defaultFloatingPopoverTint = NSColor(srgbRed: 0.06, green: 0.08, blue: 0.12, alpha: 0.54)

    /// Ensures the embedded SwiftUI `NSHostingView` has a 100% transparent layer masked to the
    /// exact continuous squircle corner radius so child subviews (AppKit tracking views, camera
    /// preview layers, hover backgrounds) never bleed past the glass rim or poison WindowServer's
    /// rounded window shadow silhouette.
    private static func configureEmbeddedHostingLayer(_ embeddedView: NSView, cornerRadius: CGFloat) {
        if !embeddedView.wantsLayer {
            embeddedView.wantsLayer = true
        }
        if let layer = embeddedView.layer {
            layer.backgroundColor = NSColor.clear.cgColor
            layer.isOpaque = false
            layer.cornerRadius = cornerRadius
            layer.cornerCurve = .continuous
            layer.masksToBounds = cornerRadius > 0
        }
    }

    /// Detaches an embedded content view from an existing floating glass root view before rebuilding.
    public static func detachContentView(_ contentView: NSView, from rootView: NSView?) {
        #if compiler(>=6.2)
        if #available(macOS 26.0, *), let glassView = rootView as? NSGlassEffectView {
            if glassView.contentView === contentView {
                glassView.contentView = nil
            }
        }
        #endif
        contentView.removeFromSuperview()
    }

    /// Synchronizes an existing floating glass root view + embedded `NSHostingView` after
    /// `panel.setFrame(...)` changes dimensions (e.g. Camera Eye, Recording controls, Update
    /// pill, or Device Settings popover layout) so `NSGlassEffectView` / `NSVisualEffectView`
    /// never clips its rounded corners or caches stale backing-surface geometry.
    public static func syncPanelRootView(
        _ rootView: NSView?,
        wrapping embeddedView: NSView,
        size: CGSize,
        cornerRadius: CGFloat
    ) {
        guard let rootView else { return }
        let bounds = NSRect(origin: .zero, size: size)
        if rootView.frame.size != size {
            rootView.frame = bounds
        }
        if embeddedView.frame != bounds {
            embeddedView.frame = bounds
        }
        configureEmbeddedHostingLayer(embeddedView, cornerRadius: cornerRadius)
        #if compiler(>=6.2)
        if #available(macOS 26.0, *), let glassView = rootView as? NSGlassEffectView {
            if !glassView.wantsLayer {
                glassView.wantsLayer = true
            }
            glassView.cornerRadius = cornerRadius
            if let layer = glassView.layer {
                layer.backgroundColor = NSColor.clear.cgColor
                layer.isOpaque = false
                layer.cornerRadius = cornerRadius
                layer.cornerCurve = .continuous
                layer.masksToBounds = cornerRadius > 0
            }
            if glassView.contentView !== embeddedView {
                glassView.contentView = embeddedView
            }
        }
        #endif
        if let vfx = rootView as? ContinuousVisualEffectNSView {
            vfx.targetCornerRadius = cornerRadius
            vfx.applyContinuousCornerMaskIfNeeded()
        }
        if let opaqueView = rootView as? OpaqueFloatingPanelBackdropView {
            opaqueView.updateCornerRadius(cornerRadius)
        }
        for subview in rootView.subviews where subview !== embeddedView {
            if subview.frame != bounds {
                subview.frame = bounds
            }
            if let tintBorder = subview as? NonInteractiveTintBorderView {
                tintBorder.updateCornerRadius(cornerRadius)
            }
        }
        rootView.needsLayout = true
        embeddedView.needsLayout = true
        rootView.layoutSubtreeIfNeeded()
        rootView.needsDisplay = true
        embeddedView.needsDisplay = true
    }

    /// Creates the tight panel's root `contentView` wrapping `embeddedView` (e.g. a transparent `NSHostingView`).
    public static func makePanelRootView(
        wrapping embeddedView: NSView,
        size: CGSize,
        cornerRadius: CGFloat,
        tintColor: NSColor = defaultFloatingHudTint,
        opaqueFill: NSColor,
        opaqueBorder: NSColor
    ) -> NSView {
        let bounds = NSRect(origin: .zero, size: size)
        embeddedView.frame = bounds
        embeddedView.autoresizingMask = [.width, .height]
        configureEmbeddedHostingLayer(embeddedView, cornerRadius: cornerRadius)

        let reduceTransparency = NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency
        let increaseContrast = NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
        let profile = OpenScreenDesignProfileCache.shared.resolve(
            darkMode: true,
            reduceTransparency: reduceTransparency,
            highContrast: increaseContrast
        )
        let forceOpaque = reduceTransparency || increaseContrast || !profile.chromeUsesOsMaterial

        if forceOpaque {
            let resolvedBorder = increaseContrast
                ? NSColor.white.withAlphaComponent(0.45)
                : opaqueBorder
            let opaqueView = OpaqueFloatingPanelBackdropView(
                frame: bounds,
                cornerRadius: cornerRadius,
                fillColor: opaqueFill,
                borderColor: resolvedBorder,
                borderWidth: 1.5
            )
            opaqueView.addSubview(embeddedView)
            return opaqueView
        }

        #if compiler(>=6.2)
        if #available(macOS 26.0, *) {
            let glassView = NSGlassEffectView(frame: bounds)
            glassView.autoresizingMask = [.width, .height]
            glassView.wantsLayer = true
            glassView.style = .regular
            glassView.cornerRadius = cornerRadius
            glassView.tintColor = tintColor
            if let layer = glassView.layer {
                layer.backgroundColor = NSColor.clear.cgColor
                layer.isOpaque = false
                layer.cornerRadius = cornerRadius
                layer.cornerCurve = .continuous
                layer.masksToBounds = cornerRadius > 0
            }
            glassView.contentView = embeddedView
            return glassView
        }
        #endif

        let vfx = ContinuousVisualEffectNSView(frame: bounds)
        vfx.autoresizingMask = [.width, .height]
        vfx.material = .hudWindow
        vfx.blendingMode = .behindWindow
        vfx.state = .active
        vfx.isEmphasized = false
        vfx.targetCornerRadius = cornerRadius
        vfx.isCapsuleShape = false
        vfx.applyContinuousCornerMaskIfNeeded()

        let tintOverlay = NonInteractiveTintBorderView(
            frame: bounds,
            cornerRadius: cornerRadius,
            tintColor: tintColor,
            borderColor: NSColor.white.withAlphaComponent(0.14)
        )
        vfx.addSubview(tintOverlay)
        vfx.addSubview(embeddedView)
        return vfx
    }
}

/// Batches sibling macOS 26 Tahoe Liquid Glass surfaces into a single Metal pass via
/// `GlassEffectContainer`, while degrading cleanly to a zero-overhead passthrough on macOS 13–15
/// or when Reduce Transparency / Increase Contrast is enabled.
/// Note: Only wrap *stable* sibling glass surfaces (never dynamic hover tooltips whose bounds shift).
public struct OpenScreenGlassContainer<Content: View>: View {
    public let spacing: CGFloat?
    private let content: Content

    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var colorSchemeContrast

    public init(spacing: CGFloat? = nil, @ViewBuilder content: () -> Content) {
        self.spacing = spacing
        self.content = content()
    }

    public var body: some View {
        #if compiler(>=6.2)
        if #available(macOS 26, *), !reduceTransparency, colorSchemeContrast != .increased {
            GlassEffectContainer(spacing: spacing) {
                content
            }
        } else {
            content
        }
        #else
        content
        #endif
    }
}

/// Equatable macOS 13–15 backdrop helper so 60Hz parent re-evaluations skip redundant material diffs.
private struct LegacyGlassBackdropView: View, Equatable {
    let role: OpenScreenGlassRole
    let cornerRadius: CGFloat
    let isCapsule: Bool
    let isDark: Bool
    let solidFill: Color
    let tintColor: Color?

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.role == rhs.role
            && lhs.cornerRadius == rhs.cornerRadius
            && lhs.isCapsule == rhs.isCapsule
            && lhs.isDark == rhs.isDark
            && lhs.solidFill == rhs.solidFill
            && lhs.tintColor == rhs.tintColor
    }

    var body: some View {
        let tintOverlay: Color = {
            if let tintColor {
                return tintColor
            }
            switch role {
            case .floatingHud:
                return Color(red: 0.06, green: 0.08, blue: 0.12).opacity(0.60)
            case .popoverChrome:
                return isDark
                    ? Color(red: 0.07, green: 0.09, blue: 0.13).opacity(0.48)
                    : Color.white.opacity(0.38)
            case .controlPill:
                return isDark
                    ? Color(red: 0.09, green: 0.11, blue: 0.16).opacity(0.42)
                    : Color.white.opacity(0.36)
            }
        }()

        ZStack {
            switch role {
            case .floatingHud:
                VisualEffectBackdropView(
                    material: .hudWindow,
                    blendingMode: .behindWindow,
                    state: .active,
                    cornerRadius: cornerRadius,
                    isCapsule: isCapsule
                )
            case .popoverChrome, .controlPill:
                Color.clear
                    .background(.regularMaterial)
            }
            tintOverlay
        }
        .allowsHitTesting(false)
    }
}

/// Pure-native macOS glass surface modifier:
/// - Reduce Transparency or Increase Contrast (`accessibilityReduceTransparency || colorSchemeContrast == .increased`):
///   100% opaque solid surface + 1.5pt high-contrast border (zero translucency).
/// - macOS 26+ (Tahoe / SDK 26+): native SwiftUI `.glassEffect(.regular.tint(...), in: ...)` with
///   role-calibrated smoked dark/light tint so icons & text maintain crisp contrast over bright footage
///   or light wallpapers while preserving true Tahoe optical refraction.
/// - macOS 13–15: `NSVisualEffectView(.hudWindow, .behindWindow, .active)` for floating HUD surfaces
///   and `.regularMaterial` + subtle tint + 1pt specular top hairline for in-window chrome.
public struct OpenScreenGlassSurface: ViewModifier {
    public let role: OpenScreenGlassRole
    public let cornerRadius: CGFloat
    public let isCapsule: Bool
    public let isDark: Bool
    public let solidFill: Color
    public let solidBorder: Color
    public let tintColor: Color?
    public let interactive: Bool
    public let shadowRadius: CGFloat
    public let shadowY: CGFloat

    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var colorSchemeContrast

    public init(
        role: OpenScreenGlassRole,
        cornerRadius: CGFloat = 14,
        isCapsule: Bool = false,
        isDark: Bool,
        solidFill: Color,
        solidBorder: Color,
        tintColor: Color? = nil,
        interactive: Bool = false,
        shadowRadius: CGFloat = 14,
        shadowY: CGFloat = 6
    ) {
        self.role = role
        self.cornerRadius = cornerRadius
        self.isCapsule = isCapsule
        self.isDark = isDark
        self.solidFill = solidFill
        self.solidBorder = solidBorder
        self.tintColor = tintColor
        self.interactive = interactive
        self.shadowRadius = shadowRadius
        self.shadowY = shadowY
    }

    public func body(content: Content) -> some View {
        let highContrast = colorSchemeContrast == .increased
        let profile = OpenScreenDesignProfileCache.shared.resolve(
            darkMode: isDark,
            reduceTransparency: reduceTransparency,
            highContrast: highContrast
        )
        let forceOpaque = reduceTransparency || highContrast || !profile.chromeUsesOsMaterial

        if forceOpaque {
            opaqueSurface(content, highContrast: highContrast)
        } else {
            #if compiler(>=6.2)
            if #available(macOS 26, *) {
                tahoeLiquidGlassSurface(content)
            } else {
                legacyMaterialSurface(content)
            }
            #else
            legacyMaterialSurface(content)
            #endif
        }
    }

    @ViewBuilder
    private func opaqueSurface(_ content: Content, highContrast: Bool) -> some View {
        let borderColor: Color = highContrast
            ? (isDark ? Color.white.opacity(0.45) : Color.black.opacity(0.45))
            : solidBorder
        if isCapsule {
            content
                .background(solidFill, in: Capsule(style: .continuous))
                .overlay(Capsule(style: .continuous).strokeBorder(borderColor, lineWidth: 1.5))
                .shadow(color: .black.opacity(isDark ? 0.42 : 0.14), radius: shadowRadius, y: shadowY)
        } else {
            let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
            content
                .background(solidFill, in: shape)
                .overlay(shape.strokeBorder(borderColor, lineWidth: 1.5))
                .shadow(color: .black.opacity(isDark ? 0.42 : 0.14), radius: shadowRadius, y: shadowY)
        }
    }

    #if compiler(>=6.2)
    @available(macOS 26, *)
    @ViewBuilder
    private func tahoeLiquidGlassSurface(_ content: Content) -> some View {
        let resolvedTint: Color = {
            if let tintColor {
                return tintColor
            }
            switch role {
            case .floatingHud:
                return Color(red: 0.06, green: 0.08, blue: 0.12).opacity(0.62)
            case .popoverChrome:
                return isDark
                    ? Color(red: 0.07, green: 0.09, blue: 0.13).opacity(0.42)
                    : Color.white.opacity(0.28)
            case .controlPill:
                return isDark
                    ? Color(red: 0.13, green: 0.16, blue: 0.22).opacity(0.38)
                    : Color.white.opacity(0.45)
            }
        }()
        let glass = interactive ? Glass.regular.tint(resolvedTint).interactive() : Glass.regular.tint(resolvedTint)
        if isCapsule {
            content
                .glassEffect(glass, in: Capsule(style: .continuous))
        } else {
            content
                .glassEffect(glass, in: RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
        }
    }
    #endif

    @ViewBuilder
    private func legacyMaterialSurface(_ content: Content) -> some View {
        let rimGradient = LinearGradient(
            colors: [
                Color.white.opacity(isDark ? 0.22 : 0.72),
                solidBorder.opacity(isDark ? 0.85 : 0.65),
            ],
            startPoint: .top,
            endPoint: .bottom
        )
        let backdrop = LegacyGlassBackdropView(
            role: role,
            cornerRadius: cornerRadius,
            isCapsule: isCapsule,
            isDark: isDark,
            solidFill: solidFill,
            tintColor: tintColor
        ).equatable()

        if isCapsule {
            content
                .background(backdrop.clipShape(Capsule(style: .continuous)))
                .overlay(Capsule(style: .continuous).strokeBorder(rimGradient, lineWidth: 1))
                .shadow(color: .black.opacity(isDark ? 0.42 : 0.12), radius: shadowRadius, y: shadowY)
        } else {
            let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
            content
                .background(backdrop.clipShape(shape))
                .overlay(shape.strokeBorder(rimGradient, lineWidth: 1))
                .shadow(color: .black.opacity(isDark ? 0.42 : 0.12), radius: shadowRadius, y: shadowY)
        }
    }
}

/// Keeps native SwiftUI `.popover` content clear so AppKit's native `NSPopover` material
/// (and macOS 26 Tahoe Liquid Glass) renders cleanly without glass-on-glass nesting or opaque
/// occlusion, switching automatically to solid `solidFill` on Reduce Transparency / High Contrast.
public struct OpenScreenNativePopoverBackground: ViewModifier {
    public let solidFill: Color

    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var colorSchemeContrast

    public init(solidFill: Color) {
        self.solidFill = solidFill
    }

    public func body(content: Content) -> some View {
        if reduceTransparency || colorSchemeContrast == .increased {
            content.background(solidFill)
        } else {
            content.background(Color.clear)
        }
    }
}

public extension View {
    func openScreenGlassSurface(
        _ role: OpenScreenGlassRole,
        cornerRadius: CGFloat = 14,
        isCapsule: Bool = false,
        isDark: Bool,
        solidFill: Color,
        solidBorder: Color,
        tintColor: Color? = nil,
        interactive: Bool = false,
        shadowRadius: CGFloat = 14,
        shadowY: CGFloat = 6
    ) -> some View {
        modifier(
            OpenScreenGlassSurface(
                role: role,
                cornerRadius: cornerRadius,
                isCapsule: isCapsule,
                isDark: isDark,
                solidFill: solidFill,
                solidBorder: solidBorder,
                tintColor: tintColor,
                interactive: interactive,
                shadowRadius: shadowRadius,
                shadowY: shadowY
            )
        )
    }

    func openScreenNativePopoverBackground(solidFill: Color) -> some View {
        modifier(OpenScreenNativePopoverBackground(solidFill: solidFill))
    }
}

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

    public override func layout() {
        super.layout()
        applyContinuousCornerMaskIfNeeded()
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

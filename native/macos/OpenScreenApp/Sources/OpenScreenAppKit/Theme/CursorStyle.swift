import AppKit
import SwiftUI

/// Semantic pointer/cursor roles enforced uniformly across `OpenScreenAppKit`:
/// - Clickable interactive controls -> `.interactive` (pointing hand; auto-falls back to `.default` when disabled)
/// - Editable text inputs / selectable text fields -> `.text` (I-Beam)
/// - Panel dividers & trim/resize edges -> `.columnResize` / `.rowResize`
/// - Draggable handles / scrubbers / reorderable cards -> `.grabIdle` / `.grabActive`
/// - Non-interactive surfaces / labels / chrome -> `.default` (standard arrow)
public enum OSCursorKind: Equatable, Hashable, Sendable {
    case `default`
    case interactive
    case text
    case columnResize
    case rowResize
    case grabIdle
    case grabActive
    case crosshair

    static func resolved(
        _ kind: OSCursorKind,
        enabled: Bool,
        environmentEnabled: Bool
    ) -> OSCursorKind {
        if kind == .default {
            return .default
        }
        return (enabled && environmentEnabled) ? kind : .default
    }

    #if compiler(>=6.0)
    @available(macOS 15.0, *)
    var nativePointerStyle: PointerStyle {
        switch self {
        case .default:
            return .default
        case .interactive:
            return .link
        case .text:
            return .horizontalText
        case .columnResize:
            return .columnResize
        case .rowResize:
            return .rowResize
        case .grabIdle:
            return .grabIdle
        case .grabActive:
            return .grabActive
        case .crosshair:
            return .rectSelection
        }
    }
    #endif

    @MainActor
    var legacyNSCursor: NSCursor {
        switch self {
        case .default:
            return .arrow
        case .interactive:
            return .pointingHand
        case .text:
            return .iBeam
        case .columnResize:
            return .resizeLeftRight
        case .rowResize:
            return .resizeUpDown
        case .grabIdle:
            return .openHand
        case .grabActive:
            return .closedHand
        case .crosshair:
            return .crosshair
        }
    }
}

private struct OSCursorModifier: ViewModifier {
    let kind: OSCursorKind
    let enabled: Bool
    let respectsEnvironmentEnabled: Bool

    @Environment(\.isEnabled) private var environmentEnabled
    @State private var isHovered: Bool = false
    @State private var isLegacyCursorPushed: Bool = false

    private var effectiveKind: OSCursorKind {
        OSCursorKind.resolved(
            kind,
            enabled: enabled,
            environmentEnabled: respectsEnvironmentEnabled ? environmentEnabled : true
        )
    }

    @ViewBuilder
    func body(content: Content) -> some View {
        #if compiler(>=6.0)
        if #available(macOS 15.0, *) {
            content.pointerStyle(effectiveKind.nativePointerStyle)
        } else {
            legacyHoverBody(content)
        }
        #else
        legacyHoverBody(content)
        #endif
    }

    @ViewBuilder
    private func legacyHoverBody(_ content: Content) -> some View {
        let resolved = effectiveKind
        content
            .onHover { hovering in
                isHovered = hovering
                syncLegacyCursor(hovered: hovering, target: resolved)
            }
            .onChange(of: resolved) { next in
                syncLegacyCursor(hovered: isHovered, target: next)
            }
            .onDisappear {
                isHovered = false
                popLegacyCursorIfNeeded()
            }
    }

    @MainActor
    private func syncLegacyCursor(hovered: Bool, target: OSCursorKind) {
        if hovered && target != .default {
            popLegacyCursorIfNeeded()
            target.legacyNSCursor.push()
            isLegacyCursorPushed = true
        } else {
            popLegacyCursorIfNeeded()
        }
    }

    @MainActor
    private func popLegacyCursorIfNeeded() {
        if isLegacyCursorPushed {
            NSCursor.pop()
            isLegacyCursorPushed = false
        }
    }
}

public extension View {
    /// Applies a semantic macOS cursor style (`.pointerStyle` on macOS 15+, balanced `NSCursor` fallback on macOS 13–14).
    /// Disabled controls automatically fall back to the standard `.default` arrow cursor.
    func osCursor(_ kind: OSCursorKind, enabled: Bool = true) -> some View {
        modifier(
            OSCursorModifier(
                kind: kind,
                enabled: enabled,
                respectsEnvironmentEnabled: kind != .default
            )
        )
    }

    /// Pointing-hand cursor for clickable interactive controls. Automatically shows the standard arrow when disabled.
    func osInteractiveCursor(enabled: Bool = true) -> some View {
        osCursor(.interactive, enabled: enabled)
    }

    /// I-Beam text insertion cursor for text fields, secure fields, and text editors.
    func osTextCursor(enabled: Bool = true) -> some View {
        osCursor(.text, enabled: enabled)
    }

    /// Explicit standard arrow pointer for non-interactive chrome, labels, and empty surfaces.
    func osDefaultCursor() -> some View {
        modifier(
            OSCursorModifier(
                kind: .default,
                enabled: true,
                respectsEnvironmentEnabled: false
            )
        )
    }

    /// Column (`horizontal == true`) or row (`horizontal == false`) resize cursor for dividers and trim edges.
    func osResizeCursor(horizontal: Bool, enabled: Bool = true) -> some View {
        osCursor(horizontal ? .columnResize : .rowResize, enabled: enabled)
    }

    /// Open/closed grab hand cursor for draggable handles and reorderable cards.
    func osGrabCursor(active: Bool = false, enabled: Bool = true) -> some View {
        osCursor(active ? .grabActive : .grabIdle, enabled: enabled)
    }
}

// MARK: - Interactive Button Styles (Automatic Pointing Hand When Enabled, Arrow When Disabled)

/// Visual feedback metrics for `OSInteractivePlainButtonStyle` across enabled, hovered,
/// pressed (`:active`), and Reduce Motion states.
public struct OSInteractivePlainFeedbackMetrics: Equatable, Sendable {
    public let opacity: Double
    public let brightness: Double
    public let scale: CGFloat

    public static let neutral = OSInteractivePlainFeedbackMetrics(
        opacity: 1.0,
        brightness: 0.0,
        scale: 1.0
    )

    public static func resolve(
        isEnabled: Bool,
        isHovered: Bool,
        isPressed: Bool,
        reduceMotion: Bool
    ) -> OSInteractivePlainFeedbackMetrics {
        guard isEnabled else {
            return .neutral
        }
        let opacity: Double = isPressed ? 0.78 : 1.0
        let brightness: Double = isPressed ? -0.05 : (isHovered ? 0.04 : 0.0)
        let scale: CGFloat = (!reduceMotion && isPressed) ? 0.985 : 1.0
        return OSInteractivePlainFeedbackMetrics(
            opacity: opacity,
            brightness: brightness,
            scale: scale
        )
    }
}

private struct OSInteractivePlainPressedStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isHovered: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        let activeHover = isEnabled && isHovered
        let metrics = OSInteractivePlainFeedbackMetrics.resolve(
            isEnabled: isEnabled,
            isHovered: activeHover,
            isPressed: configuration.isPressed,
            reduceMotion: reduceMotion
        )
        configuration.label
            .contentShape(Rectangle())
            .opacity(metrics.opacity)
            .brightness(metrics.brightness)
            .scaleEffect(metrics.scale)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.08), value: configuration.isPressed)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.08), value: activeHover)
            .onHover { hovering in
                isHovered = isEnabled ? hovering : false
            }
            .onChange(of: isEnabled) { enabled in
                if !enabled {
                    isHovered = false
                }
            }
            .onDisappear {
                isHovered = false
            }
    }
}

/// Plain button style with automatic pointing-hand cursor (respecting `@Environment(\.isEnabled)`),
/// subtle hover/pressed (`:active`) tactile feedback, and full-bounds hit-testing on the button's
/// label so icon-only buttons reliably receive clicks, hover cursors, and `.help(...)` tooltips.
public struct OSInteractivePlainButtonStyle: PrimitiveButtonStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        Button(role: configuration.role, action: { configuration.trigger() }) {
            configuration.label
        }
        .buttonStyle(OSInteractivePlainPressedStyle())
        .osInteractiveCursor()
    }
}

/// Bordered button style with automatic pointing-hand cursor (respecting `@Environment(\.isEnabled)`).
public struct OSInteractiveBorderedButtonStyle: PrimitiveButtonStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        Button(configuration)
            .buttonStyle(.bordered)
            .osInteractiveCursor()
    }
}

/// Prominent bordered button style with automatic pointing-hand cursor (respecting `@Environment(\.isEnabled)`).
public struct OSInteractiveBorderedProminentButtonStyle: PrimitiveButtonStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        Button(configuration)
            .buttonStyle(.borderedProminent)
            .osInteractiveCursor()
    }
}

/// Borderless button style with automatic pointing-hand cursor (respecting `@Environment(\.isEnabled)`).
public struct OSInteractiveBorderlessButtonStyle: PrimitiveButtonStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        Button(configuration)
            .buttonStyle(.borderless)
            .osInteractiveCursor()
    }
}

public extension PrimitiveButtonStyle where Self == OSInteractivePlainButtonStyle {
    static var osPlain: OSInteractivePlainButtonStyle { OSInteractivePlainButtonStyle() }
}

public extension PrimitiveButtonStyle where Self == OSInteractiveBorderedButtonStyle {
    static var osBordered: OSInteractiveBorderedButtonStyle { OSInteractiveBorderedButtonStyle() }
}

public extension PrimitiveButtonStyle where Self == OSInteractiveBorderedProminentButtonStyle {
    static var osBorderedProminent: OSInteractiveBorderedProminentButtonStyle { OSInteractiveBorderedProminentButtonStyle() }
}

public extension PrimitiveButtonStyle where Self == OSInteractiveBorderlessButtonStyle {
    static var osBorderless: OSInteractiveBorderlessButtonStyle { OSInteractiveBorderlessButtonStyle() }
}

// MARK: - Native AppKit Tooltip Anchors (Deterministic Studio Tooltips on macOS 13–27)

@MainActor
public protocol OSNativeToolTipHost: AnyObject {
    func registerToolTipAnchor(_ anchor: OSNativeToolTipAnchorNSView)
    func unregisterToolTipAnchor(_ anchor: OSNativeToolTipAnchorNSView)
    func scheduleToolTipSyncFromAnchor()
}

private struct OSToolTipLayerEnvironmentKey: EnvironmentKey {
    static let defaultValue: Int = 0
}

public extension EnvironmentValues {
    /// Overlay layer index for `EditorToolTipContainerView` (`0` = base Editor, `1` = in-window
    /// menu, `2` = in-window modal) so controls behind modal/menu scrims never leak tooltips.
    var osToolTipLayer: Int {
        get { self[OSToolTipLayerEnvironmentKey.self] }
        set { self[OSToolTipLayerEnvironmentKey.self] = newValue }
    }
}

/// Zero-overhead non-hit-testing AppKit anchor view attached behind `.help(osNative:)` controls
/// so `EditorToolTipContainerView` registers real native AppKit `NSView.addToolTip(_:owner:userData:)`
/// rects directly from SwiftUI layout — zero Accessibility/VoiceOver dependency, zero timers.
@MainActor
public final class OSNativeToolTipAnchorNSView: NSView {
    public var toolTipText: String = "" {
        didSet {
            guard toolTipText != oldValue else { return }
            registeredHost?.scheduleToolTipSyncFromAnchor()
        }
    }

    public var toolTipLayer: Int = 0 {
        didSet {
            guard toolTipLayer != oldValue else { return }
            registeredHost?.scheduleToolTipSyncFromAnchor()
        }
    }

    private weak var registeredHost: (any OSNativeToolTipHost)?

    public override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }

    public override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        if newWindow == nil, let host = registeredHost {
            host.unregisterToolTipAnchor(self)
            registeredHost = nil
        }
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if let oldHost = registeredHost {
            oldHost.unregisterToolTipAnchor(self)
            registeredHost = nil
        }
        if let host = enclosingHost {
            registeredHost = host
            host.registerToolTipAnchor(self)
        }
    }

    public override func layout() {
        super.layout()
        registeredHost?.scheduleToolTipSyncFromAnchor()
    }

    public override func setFrameSize(_ newSize: NSSize) {
        let changed = frame.size != newSize
        super.setFrameSize(newSize)
        if changed {
            registeredHost?.scheduleToolTipSyncFromAnchor()
        }
    }

    public override func setFrameOrigin(_ newOrigin: NSPoint) {
        let changed = frame.origin != newOrigin
        super.setFrameOrigin(newOrigin)
        if changed {
            registeredHost?.scheduleToolTipSyncFromAnchor()
        }
    }

    private var enclosingHost: (any OSNativeToolTipHost)? {
        var current = superview
        while let view = current {
            if let host = view as? any OSNativeToolTipHost {
                return host
            }
            current = view.superview
        }
        return window?.contentView as? any OSNativeToolTipHost
    }
}

private struct OSNativeToolTipAnchorRepresentable: NSViewRepresentable {
    let text: String
    @Environment(\.osToolTipLayer) private var layer

    func makeNSView(context: Context) -> OSNativeToolTipAnchorNSView {
        let view = OSNativeToolTipAnchorNSView(frame: .zero)
        view.toolTipText = text
        view.toolTipLayer = layer
        return view
    }

    func updateNSView(_ nsView: OSNativeToolTipAnchorNSView, context: Context) {
        if nsView.toolTipText != text {
            nsView.toolTipText = text
        }
        if nsView.toolTipLayer != layer {
            nsView.toolTipLayer = layer
        }
    }
}

public extension View {
    /// Attaches BOTH SwiftUI `.help(Text(verbatim: text))` (for `AXHelp` Accessibility parity and
    /// auxiliary/popover windows) AND a lightweight `OSNativeToolTipAnchorNSView` so
    /// `EditorToolTipContainerView` registers deterministic native AppKit `NSToolTipPanel` tracking
    /// rects without depending on an active Accessibility/VoiceOver client.
    func help(osNative text: String) -> some View {
        background(OSNativeToolTipAnchorRepresentable(text: text))
            .help(Text(verbatim: text))
    }
}

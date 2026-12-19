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

/// Plain button style with automatic pointing-hand cursor (respecting `@Environment(\.isEnabled)`)
/// and full-bounds hit-testing on the button's label so icon-only buttons reliably receive clicks,
/// hover cursors, and `.help(...)` tooltips across their entire frame.
public struct OSInteractivePlainButtonStyle: PrimitiveButtonStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        Button(role: configuration.role, action: { configuration.trigger() }) {
            configuration.label
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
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

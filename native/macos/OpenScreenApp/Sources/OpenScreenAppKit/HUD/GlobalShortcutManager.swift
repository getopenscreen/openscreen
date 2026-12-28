import Carbon
import Foundation
import OpenScreenCoreBridge

public struct GlobalShortcutRegistrationReport: Equatable, Sendable {
    public let succeeded: Bool
    public let registeredActions: [ShortcutActionIdDTO]
    public let failedActions: [ShortcutActionIdDTO]

    public init(
        succeeded: Bool,
        registeredActions: [ShortcutActionIdDTO],
        failedActions: [ShortcutActionIdDTO]
    ) {
        self.succeeded = succeeded
        self.registeredActions = registeredActions
        self.failedActions = failedActions
    }
}

/// Registers all 5 configurable global recording & HUD hotkeys via Carbon `RegisterEventHotKey`
/// (`startRecording`, `pauseResumeRecording`, `stopRecording`, `addMarker`, `toggleRecording`),
/// with suspension during key capture and atomic re-registration / rollback on failure (PR #1809).
public final class GlobalShortcutManager {
    public static let shared = GlobalShortcutManager()

    private static let hotKeySignature: OSType = 0x4F53_4352 // 'OSCR'

    private var eventHandlerRef: EventHandlerRef?
    private var hotKeyRefs: [UInt32: EventHotKeyRef] = [:]
    private var idToAction: [UInt32: ShortcutActionIdDTO] = [:]
    private var activeBindings: [ShortcutActionIdDTO: ShortcutBindingDTO] = [:]
    private var handlers: [ShortcutActionIdDTO: @MainActor () -> Void] = [:]

    public private(set) var isRegistered: Bool = false
    public private(set) var isSuspended: Bool = false

    public init() {}

    deinit {
        unregister()
    }

    public static func hotKeyNumericID(for action: ShortcutActionIdDTO) -> UInt32 {
        switch action {
        case .toggleRecording: return 1
        case .startRecording: return 2
        case .pauseResumeRecording: return 3
        case .stopRecording: return 4
        case .addMarker: return 5
        default: return 100
        }
    }

    public static func carbonModifiers(for binding: ShortcutBindingDTO) -> UInt32 {
        var mods: UInt32 = 0
        if binding.ctrl { mods |= UInt32(cmdKey) }
        if binding.shift { mods |= UInt32(shiftKey) }
        if binding.alt { mods |= UInt32(optionKey) }
        return mods
    }

    /// Maps canonical virtual-key codes (`ShortcutBindingDTO.vk`) to Carbon `kVK_*` key codes.
    public static func carbonKeyCode(fromVirtualKey vk: UInt16) -> UInt32? {
        switch vk {
        case 0x41: return UInt32(kVK_ANSI_A)
        case 0x42: return UInt32(kVK_ANSI_B)
        case 0x43: return UInt32(kVK_ANSI_C)
        case 0x44: return UInt32(kVK_ANSI_D)
        case 0x45: return UInt32(kVK_ANSI_E)
        case 0x46: return UInt32(kVK_ANSI_F)
        case 0x47: return UInt32(kVK_ANSI_G)
        case 0x48: return UInt32(kVK_ANSI_H)
        case 0x49: return UInt32(kVK_ANSI_I)
        case 0x4A: return UInt32(kVK_ANSI_J)
        case 0x4B: return UInt32(kVK_ANSI_K)
        case 0x4C: return UInt32(kVK_ANSI_L)
        case 0x4D: return UInt32(kVK_ANSI_M)
        case 0x4E: return UInt32(kVK_ANSI_N)
        case 0x4F: return UInt32(kVK_ANSI_O)
        case 0x50: return UInt32(kVK_ANSI_P)
        case 0x51: return UInt32(kVK_ANSI_Q)
        case 0x52: return UInt32(kVK_ANSI_R)
        case 0x53: return UInt32(kVK_ANSI_S)
        case 0x54: return UInt32(kVK_ANSI_T)
        case 0x55: return UInt32(kVK_ANSI_U)
        case 0x56: return UInt32(kVK_ANSI_V)
        case 0x57: return UInt32(kVK_ANSI_W)
        case 0x58: return UInt32(kVK_ANSI_X)
        case 0x59: return UInt32(kVK_ANSI_Y)
        case 0x5A: return UInt32(kVK_ANSI_Z)
        case 0x30: return UInt32(kVK_ANSI_0)
        case 0x31: return UInt32(kVK_ANSI_1)
        case 0x32: return UInt32(kVK_ANSI_2)
        case 0x33: return UInt32(kVK_ANSI_3)
        case 0x34: return UInt32(kVK_ANSI_4)
        case 0x35: return UInt32(kVK_ANSI_5)
        case 0x36: return UInt32(kVK_ANSI_6)
        case 0x37: return UInt32(kVK_ANSI_7)
        case 0x38: return UInt32(kVK_ANSI_8)
        case 0x39: return UInt32(kVK_ANSI_9)
        case 0x20: return UInt32(kVK_Space)
        case 0x0D: return UInt32(kVK_Return)
        case 0x09: return UInt32(kVK_Tab)
        case 0x08: return UInt32(kVK_Delete)
        case 0x2E: return UInt32(kVK_ForwardDelete)
        case 0x1B: return UInt32(kVK_Escape)
        case 0x25: return UInt32(kVK_LeftArrow)
        case 0x26: return UInt32(kVK_UpArrow)
        case 0x27: return UInt32(kVK_RightArrow)
        case 0x28: return UInt32(kVK_DownArrow)
        case 0x24: return UInt32(kVK_Home)
        case 0x23: return UInt32(kVK_End)
        case 0x21: return UInt32(kVK_PageUp)
        case 0x22: return UInt32(kVK_PageDown)
        case 0x70: return UInt32(kVK_F1)
        case 0x71: return UInt32(kVK_F2)
        case 0x72: return UInt32(kVK_F3)
        case 0x73: return UInt32(kVK_F4)
        case 0x74: return UInt32(kVK_F5)
        case 0x75: return UInt32(kVK_F6)
        case 0x76: return UInt32(kVK_F7)
        case 0x77: return UInt32(kVK_F8)
        case 0x78: return UInt32(kVK_F9)
        case 0x79: return UInt32(kVK_F10)
        case 0x7A: return UInt32(kVK_F11)
        case 0x7B: return UInt32(kVK_F12)
        case 0x7C: return UInt32(kVK_F13)
        case 0x7D: return UInt32(kVK_F14)
        case 0x7E: return UInt32(kVK_F15)
        case 0x7F: return UInt32(kVK_F16)
        case 0x80: return UInt32(kVK_F17)
        case 0x81: return UInt32(kVK_F18)
        case 0x82: return UInt32(kVK_F19)
        case 0x83: return UInt32(kVK_F20)
        default: return nil
        }
    }

    private func ensureEventHandlerInstalled() -> Bool {
        if eventHandlerRef != nil { return true }
        var eventType = EventTypeSpec(
            eventClass: OSType(kEventClassKeyboard),
            eventKind: UInt32(kEventHotKeyPressed)
        )
        let userData = Unmanaged.passUnretained(self).toOpaque()
        let installStatus = InstallEventHandler(
            GetApplicationEventTarget(),
            { _, eventRef, ptr -> OSStatus in
                guard let ptr, let eventRef else { return noErr }
                var hotKeyID = EventHotKeyID()
                let status = GetEventParameter(
                    eventRef,
                    EventParamName(kEventParamDirectObject),
                    EventParamType(typeEventHotKeyID),
                    nil,
                    MemoryLayout<EventHotKeyID>.size,
                    nil,
                    &hotKeyID
                )
                guard status == noErr else { return noErr }
                let manager = Unmanaged<GlobalShortcutManager>.fromOpaque(ptr).takeUnretainedValue()
                let firedID = hotKeyID.id
                DispatchQueue.main.async {
                    guard !manager.isSuspended,
                          let action = manager.idToAction[firedID],
                          let handler = manager.handlers[action] else {
                        return
                    }
                    Task { @MainActor in
                        handler()
                    }
                }
                return noErr
            },
            1,
            &eventType,
            userData,
            &eventHandlerRef
        )
        return installStatus == noErr
    }

    private func unregisterCarbonHotKeysOnly() {
        for (_, ref) in hotKeyRefs {
            UnregisterEventHotKey(ref)
        }
        hotKeyRefs.removeAll()
        idToAction.removeAll()
        isRegistered = false
    }

    /// Atomically registers all 5 global actions from `map`, rolling back cleanly to the
    /// previous working registrations if macOS rejects any binding.
    @discardableResult
    public func registerGlobalShortcuts(
        from map: ShortcutMapDTO,
        handlers newHandlers: [ShortcutActionIdDTO: @MainActor () -> Void]? = nil
    ) -> GlobalShortcutRegistrationReport {
        if let newHandlers {
            self.handlers = newHandlers
        }

        let previousBindings = activeBindings
        let defaults = (try? OpenScreenAppServices.defaultShortcuts()) ?? ShortcutMapDTO()
        var desired: [ShortcutActionIdDTO: ShortcutBindingDTO] = [:]
        for action in ShortcutActionIdDTO.globalActions {
            if let binding = map.binding(for: action) ?? defaults.binding(for: action) {
                desired[action] = binding
            }
        }

        // If currently suspended for shortcut capture, stage the bindings without registering yet.
        if isSuspended {
            activeBindings = desired
            return GlobalShortcutRegistrationReport(
                succeeded: true,
                registeredActions: Array(desired.keys),
                failedActions: []
            )
        }

        let report = applyCarbonBindings(desired)
        if report.succeeded {
            activeBindings = desired
            return report
        }

        // Atomic rollback to previous working bindings.
        if !previousBindings.isEmpty {
            _ = applyCarbonBindings(previousBindings)
            activeBindings = previousBindings
        }
        return report
    }

    private func applyCarbonBindings(
        _ bindings: [ShortcutActionIdDTO: ShortcutBindingDTO]
    ) -> GlobalShortcutRegistrationReport {
        unregisterCarbonHotKeysOnly()
        guard ensureEventHandlerInstalled() else {
            return GlobalShortcutRegistrationReport(
                succeeded: false,
                registeredActions: [],
                failedActions: Array(bindings.keys)
            )
        }

        var registered: [ShortcutActionIdDTO] = []
        var failed: [ShortcutActionIdDTO] = []

        for action in ShortcutActionIdDTO.globalActions {
            guard let binding = bindings[action] else { continue }
            guard binding.isValidGlobalBinding,
                  let keyCode = Self.carbonKeyCode(fromVirtualKey: binding.vk) else {
                failed.append(action)
                continue
            }
            let numID = Self.hotKeyNumericID(for: action)
            let hotKeyID = EventHotKeyID(signature: Self.hotKeySignature, id: numID)
            let modifiers = Self.carbonModifiers(for: binding)
            var ref: EventHotKeyRef?
            let status = RegisterEventHotKey(
                keyCode,
                modifiers,
                hotKeyID,
                GetApplicationEventTarget(),
                0,
                &ref
            )
            if status == noErr, let ref {
                hotKeyRefs[numID] = ref
                idToAction[numID] = action
                registered.append(action)
            } else {
                failed.append(action)
            }
        }

        if !failed.isEmpty {
            unregisterCarbonHotKeysOnly()
            return GlobalShortcutRegistrationReport(
                succeeded: false,
                registeredActions: [],
                failedActions: failed
            )
        }

        isRegistered = !registered.isEmpty
        return GlobalShortcutRegistrationReport(
            succeeded: true,
            registeredActions: registered,
            failedActions: []
        )
    }

    /// Temporarily suspends all global Carbon hotkeys while the user records a new key binding.
    public func suspendAll() {
        guard !isSuspended else { return }
        isSuspended = true
        unregisterCarbonHotKeysOnly()
    }

    /// Re-registers the stored global Carbon hotkeys after key capture finishes.
    public func resumeAll() {
        guard isSuspended else { return }
        isSuspended = false
        guard !activeBindings.isEmpty else { return }
        _ = applyCarbonBindings(activeBindings)
    }

    /// Legacy convenience wrapper registering only the Toggle HUD / Open App shortcut (`Cmd+Shift+O`).
    @discardableResult
    public func registerToggleAppShortcut(action: @escaping @MainActor () -> Void) -> Bool {
        let binding = ShortcutBindingDTO(vk: 0x4F, ctrl: true, shift: true, alt: false)
        var map = ShortcutMapDTO()
        map.bindings[ShortcutActionIdDTO.toggleRecording.rawValue] = binding
        handlers[.toggleRecording] = action
        let report = applyCarbonBindings([.toggleRecording: binding])
        if report.succeeded {
            activeBindings = [.toggleRecording: binding]
        }
        return report.succeeded
    }

    public func unregister() {
        unregisterCarbonHotKeysOnly()
        activeBindings.removeAll()
        if let eventHandlerRef {
            RemoveEventHandler(eventHandlerRef)
            self.eventHandlerRef = nil
        }
        isSuspended = false
    }
}

import Carbon
import Foundation

/// Registers the global `Cmd+Shift+O` hotkey via Carbon `RegisterEventHotKey`
/// to bring the HUD or Editor window to front from any Space or app.
public final class GlobalShortcutManager {
    public static let shared = GlobalShortcutManager()

    private var hotKeyRef: EventHotKeyRef?
    private var eventHandlerRef: EventHandlerRef?
    private var handler: (() -> Void)?

    public private(set) var isRegistered: Bool = false

    public init() {}

    deinit {
        unregister()
    }

    @discardableResult
    public func registerToggleAppShortcut(action: @escaping () -> Void) -> Bool {
        unregister()
        self.handler = action

        var eventType = EventTypeSpec(
            eventClass: OSType(kEventClassKeyboard),
            eventKind: UInt32(kEventHotKeyPressed)
        )
        let userData = Unmanaged.passUnretained(self).toOpaque()
        let installStatus = InstallEventHandler(
            GetApplicationEventTarget(),
            { _, _, ptr -> OSStatus in
                guard let ptr else { return noErr }
                let manager = Unmanaged<GlobalShortcutManager>.fromOpaque(ptr).takeUnretainedValue()
                DispatchQueue.main.async {
                    manager.handler?()
                }
                return noErr
            },
            1,
            &eventType,
            userData,
            &eventHandlerRef
        )
        guard installStatus == noErr else { return false }

        let hotKeyID = EventHotKeyID(signature: 0x4F53_4352, id: 1) // 'OSCR'
        let modifiers = UInt32(cmdKey | shiftKey)
        let status = RegisterEventHotKey(
            UInt32(kVK_ANSI_O),
            modifiers,
            hotKeyID,
            GetApplicationEventTarget(),
            0,
            &hotKeyRef
        )
        isRegistered = (status == noErr)
        return isRegistered
    }

    public func unregister() {
        if let hotKeyRef {
            UnregisterEventHotKey(hotKeyRef)
            self.hotKeyRef = nil
        }
        if let eventHandlerRef {
            RemoveEventHandler(eventHandlerRef)
            self.eventHandlerRef = nil
        }
        isRegistered = false
    }
}

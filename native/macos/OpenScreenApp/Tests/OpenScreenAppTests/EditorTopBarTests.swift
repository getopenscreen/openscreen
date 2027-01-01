import AppKit
import SwiftUI
import XCTest
@testable import OpenScreenAppKit

final class EditorTopBarTests: XCTestCase {
    @MainActor
    func testModeTabsAcceptClicksInsideTheirPadding() throws {
        _ = NSApplication.shared
        let config = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: config) }
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        controller.mode = .edit
        let i18n = LocalizationManager(locale: "fr")
        let topBar = EditorTopBar(
            controller: controller, i18n: i18n, services: AppServicesStore(configDir: config),
            onOpenExport: {}, onOpenSettings: {}, onOpenPermissions: {}, onImportVideo: {}
        )
        let rect = NSRect(x: 0, y: 0, width: 1440, height: 58)
        let window = NSWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        let host = NSHostingView(rootView: topBar)
        window.contentView = host
        host.frame = rect
        // SwiftUI installs the button tracking areas when the window is ordered.
        // Dispatch only to this invisible test window, without moving the system pointer.
        window.alphaValue = 0
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        let width = EditorTopBar.modeTabWidth(i18n)

        func click(_ x: CGFloat) throws {
            host.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            for kind in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                let event = try XCTUnwrap(NSEvent.mouseEvent(
                    with: kind, location: NSPoint(x: x, y: rect.midY), modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                    context: nil, eventNumber: 1, clickCount: 1, pressure: 1
                ))
                window.sendEvent(event)
            }
        }

        try click(rect.midX + width + 2)
        XCTAssertEqual(controller.mode, .rec, "center")
        // The three equal tabs have a 2 pt gap. Click 6 pt inside the side edges.
        try click(rect.midX + width / 2 - 6)
        XCTAssertEqual(controller.mode, .edit, "Edit right edge")
        try click(rect.midX)
        XCTAssertEqual(controller.mode, .edit, "center")
        try click(rect.midX + width / 2 + 8)
        XCTAssertEqual(controller.mode, .rec, "Record left edge")
        try click(rect.midX - width / 2 - 8)
        XCTAssertEqual(controller.mode, .media, "Media right edge")
    }

    @MainActor
    func testTopBarLayoutRemainsCollisionFreeWithPromotedSettingsGearButton() {
        let widths: [CGFloat] = [960, 1024, 1100, 1280, 1440, 1920]
        for isFrench in [false, true] {
            let i18n = LocalizationManager(locale: isFrench ? "fr" : "en")
            let baseTabW = EditorTopBar.modeTabWidth(i18n)
            for width in widths {
                for showChat in [false, true] {
                    for hasUpdate in [false, true] {
                        let layout = EditorTopBarLayout.compute(
                            availableWidth: width,
                            baseTabWidth: baseTabW,
                            showChatButton: showChat,
                            hasUpdatePill: hasUpdate,
                            isFrench: isFrench,
                            leadingInset: 90,
                            trailingInset: 24
                        )
                        XCTAssertLessThanOrEqual(
                            layout.estimatedLeftEndX,
                            layout.estimatedCenterMinX,
                            "Left/Center overlap at w=\(width) FR=\(isFrench) chat=\(showChat) upd=\(hasUpdate)"
                        )
                        XCTAssertLessThanOrEqual(
                            layout.estimatedCenterMaxX,
                            layout.estimatedRightStartX,
                            "Center/Right overlap at w=\(width) FR=\(isFrench) chat=\(showChat) upd=\(hasUpdate)"
                        )
                    }
                }
            }
        }
    }
}

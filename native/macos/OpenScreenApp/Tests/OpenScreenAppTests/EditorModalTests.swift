import AppKit
import SwiftUI
import XCTest
@testable import OpenScreenAppKit

final class EditorModalTests: XCTestCase {
    @MainActor
    func testExportUsesItsOwnerOrDismissesTheSheet() throws {
        _ = NSApplication.shared
        let config = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: config) }
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let services = AppServicesStore(configDir: config)
        let i18n = LocalizationManager(locale: "en")

        // A real sheet gives @Environment(\.dismiss) an observable parent.
        // Closing an embedded Export must notify its owner without dismissing this sheet.
        for (embedded, cancel) in [(true, false), (true, true), (false, false), (false, true)] {
            var closes = 0
            var presented = true
            let sheet = Binding(get: { presented }, set: { presented = $0 })
            let onClose: (() -> Void)? = embedded ? { closes += 1 } : nil
            let root = Color.clear.frame(width: 1040, height: 500)
                .sheet(isPresented: sheet) {
                    ExportSheetView(controller: controller, i18n: i18n, services: services, onClose: onClose)
                }
            let window = NSWindow(contentViewController: NSHostingController(rootView: root))
            window.alphaValue = 0
            window.isReleasedWhenClosed = false
            window.orderFront(nil)
            defer {
                if let panel = window.attachedSheet { window.endSheet(panel) }
                window.orderOut(nil)
            }
            let deadline = Date().addingTimeInterval(2)
            while window.attachedSheet == nil && Date() < deadline {
                RunLoop.main.run(until: Date().addingTimeInterval(0.01))
            }
            let panel = try XCTUnwrap(window.attachedSheet)
            panel.alphaValue = 0
            panel.contentView?.layoutSubtreeIfNeeded()
            panel.displayIfNeeded()
            let bounds = try XCTUnwrap(panel.contentView?.bounds)
            // The body has a 24 pt inset and a 28 pt close icon. Target
            // the Cancel label in the footer, clear of the Export action.
            let point = cancel ? NSPoint(x: bounds.maxX - 198, y: 42)
                               : NSPoint(x: bounds.maxX - 38, y: bounds.maxY - 38)
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                let event = try XCTUnwrap(NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: panel.windowNumber,
                    context: nil, eventNumber: 1, clickCount: 1, pressure: 1
                ))
                panel.sendEvent(event)
            }
            RunLoop.main.run(until: Date().addingTimeInterval(0.1))
            let context = "embedded=\(embedded), cancel=\(cancel)"
            XCTAssertEqual(closes, embedded ? 1 : 0, context)
            XCTAssertEqual(presented, embedded, context)
        }
    }
}

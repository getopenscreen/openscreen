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

    func testExportProgressSnapshotMonotonicPhasesAndETA() throws {
        var snap = ExportProgressSnapshot()
        XCTAssertEqual(snap.phase, .idle)
        XCTAssertFalse(snap.isBusy)
        XCTAssertEqual(snap.percentage, 0)

        snap.begin(totalFrames: 120)
        XCTAssertEqual(snap.phase, .preparing)
        XCTAssertTrue(snap.isBusy)
        XCTAssertEqual(snap.percentage, 0)
        XCTAssertNil(snap.etaSeconds)

        snap.advance(frame: 60, elapsedSec: 3.0)
        XCTAssertEqual(snap.phase, .rendering)
        XCTAssertEqual(snap.currentFrame, 60)
        XCTAssertEqual(snap.percentage, 50)
        XCTAssertEqual(try XCTUnwrap(snap.etaSeconds), 3.0, accuracy: 0.01)

        // Out-of-order callback must never regress progress backwards.
        snap.advance(frame: 40, elapsedSec: 2.0)
        XCTAssertEqual(snap.currentFrame, 60)
        XCTAssertEqual(snap.percentage, 50)

        // Final frame enters finalizing (`writing`) state capped at 99% until file commit.
        snap.advance(frame: 120, elapsedSec: 6.0)
        XCTAssertEqual(snap.phase, .writing)
        XCTAssertEqual(snap.percentage, 99)

        snap.finish(elapsedSec: 6.4)
        XCTAssertEqual(snap.phase, .done)
        XCTAssertFalse(snap.isBusy)
        XCTAssertEqual(snap.percentage, 100)
    }

    @MainActor
    func testExportRecapFormattingAndOneTimeStarPromptPolicy() throws {
        XCTAssertEqual(ExportRecapFormatter.formatHms(0), "00:00:00")
        XCTAssertEqual(ExportRecapFormatter.formatHms(12.4), "00:00:12")
        XCTAssertEqual(ExportRecapFormatter.formatHms(3661), "01:01:01")

        XCTAssertFalse(ExportStarPromptPolicy.shouldOffer(successfulExports: 0, dismissed: false))
        XCTAssertTrue(ExportStarPromptPolicy.shouldOffer(successfulExports: 1, dismissed: false))
        XCTAssertFalse(ExportStarPromptPolicy.shouldOffer(successfulExports: 2, dismissed: false))
        XCTAssertFalse(ExportStarPromptPolicy.shouldOffer(successfulExports: 1, dismissed: true))
        XCTAssertFalse(ExportStarPromptPolicy.shouldOffer(successfulExports: 1, dismissed: false, recording: true))
        XCTAssertEqual(ExportStarPromptPolicy.repoURL.absoluteString, "https://github.com/getopenscreen/openscreen")

        let suiteName = "openscreen-star-prompt-test-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let coord = NativeExportCoordinator(userDefaults: defaults)
        coord.recordSuccessfulExport()
        XCTAssertTrue(coord.showStarPrompt)
        coord.dismissStarPrompt()
        XCTAssertFalse(coord.showStarPrompt)
        // Subsequent exports never re-offer after dismissal.
        coord.recordSuccessfulExport()
        XCTAssertFalse(coord.showStarPrompt)
    }

    func testCustomAnnotationColorReadsEveryStoredForm() {
        XCTAssertEqual(BackgroundPaletteCatalog.opaqueHex(css: "#ABC"), "#aabbcc")
        XCTAssertEqual(BackgroundPaletteCatalog.opaqueHex(css: "rgba(10,13,18,0.76)"), "#0a0d12")
        XCTAssertNil(BackgroundPaletteCatalog.opaqueHex(css: "transparent"))
        XCTAssertNil(BackgroundPaletteCatalog.opaqueHex(css: "rgba(0,0,0,0)"))
    }

    @MainActor
    func testAnnotationsLiveOnTheFrameAndABlurOnTheFootage() throws {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        controller.addAnnotation(type: .text, at: 0.5)
        guard case let .annotation(id)? = controller.selection else { return XCTFail("nothing added") }
        func annotation() throws -> AxcutAnnotationRegionModel {
            try XCTUnwrap(controller.document.annotations.first { $0.id == id })
        }
        XCTAssertEqual(try annotation().space, "frame")

        controller.mutate { doc in
            let index = doc.annotations.firstIndex { $0.id == id }!
            doc.annotations[index].type = .blur
        }
        controller.reanchorAnnotation(id: id, at: 0.5)
        XCTAssertNil(try annotation().space)
        controller.undo()
        XCTAssertEqual(try annotation().space, "frame", "One undo step covers the type and the box")

        controller.mutateComposition { $0.aspectRatio = "16:9" }
        let wide = try annotation().size
        controller.mutateComposition { $0.aspectRatio = "1:1" }
        XCTAssertGreaterThan(try annotation().size.width, wide.width * 1.5, "It keeps its shape")
        controller.undo()
        XCTAssertEqual(try annotation().size, wide)
    }

    func testAnnotationGimbalMathMatchesV25TextAndArrowBounds() {
        // Canonical text font size scaling bounds (`8...200`, matching v2.5 `SETTING_BOUNDS.annotationFontSize`).
        XCTAssertEqual(AnnotationGimbalMath.scaledFontSize(startFont: 32, startHeight: 100, nextHeight: 200), 64)
        XCTAssertEqual(AnnotationGimbalMath.scaledFontSize(startFont: 20, startHeight: 200, nextHeight: 40), 8)
        XCTAssertEqual(AnnotationGimbalMath.scaledFontSize(startFont: 80, startHeight: 100, nextHeight: 400), 200)

        // Exact round-trip between stored square box and tight arrow gimbal rect (`arrowBounds.ts`).
        let box = CGRect(x: 100, y: 80, width: 200, height: 200)
        for dir in ["up", "down", "left", "right", "up-right", "up-left", "down-right", "down-left"] {
            let drawn = AnnotationGimbalMath.arrowRect(box: box, direction: dir, strokeWidth: 4.0)
            XCTAssertLessThan(drawn.width, box.width)
            XCTAssertLessThan(drawn.height, box.height)
            let roundTripped = AnnotationGimbalMath.arrowBox(drawn: drawn, direction: dir, strokeWidth: 4.0)
            XCTAssertEqual(roundTripped.origin.x, box.origin.x, accuracy: 0.01, dir)
            XCTAssertEqual(roundTripped.origin.y, box.origin.y, accuracy: 0.01, dir)
            XCTAssertEqual(roundTripped.width, box.width, accuracy: 0.01, dir)
            XCTAssertEqual(roundTripped.height, box.height, accuracy: 0.01, dir)
        }

        // Aspect-locked corner resize preserves proportions while anchoring the opposite corner.
        let start = CGRect(x: 100, y: 100, width: 200, height: 100)
        let grown = AnnotationGimbalMath.resizedRect(
            start: start,
            dx: 100,
            dy: 20,
            leftEdge: false,
            topEdge: false,
            bounds: CGSize(width: 1280, height: 720),
            lockAspectRatio: true,
            minSize: 12
        )
        XCTAssertEqual(grown.origin.x, 100, accuracy: 0.01)
        XCTAssertEqual(grown.origin.y, 100, accuracy: 0.01)
        XCTAssertEqual(grown.width / grown.height, 2.0, accuracy: 0.001)
    }
}

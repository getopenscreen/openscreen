import Foundation
import XCTest
@testable import OpenScreenAppKit

final class PermissionsAndUpdaterTests: XCTestCase {
    @MainActor
    func testPermissionsEvaluateSnapshotTransitionsFromGrantAccessToOpenSettingsAndRequested() {
        // 1. Fresh install on macOS 15.2+ using Apple's picker: systemAudio & accessibility start notDetermined.
        let initial = PermissionsManager.evaluateSnapshot(
            appScreenGranted: false,
            freshScreenGranted: false,
            accessibilityTrusted: false,
            microphoneStatus: .notDetermined,
            cameraStatus: .notDetermined,
            usesSystemPicker: true,
            requestedScreen: false,
            requestedAccessibility: false,
            requestedSystemAudio: false,
            macOSMajorVersion: 26
        )
        XCTAssertEqual(initial.screenRequired, false)
        XCTAssertEqual(initial.systemAudio, .notDetermined)
        XCTAssertEqual(initial.accessibility, .notDetermined)

        // 2. Once user clicked Grant Access for System Audio & Accessibility, buttons must NOT stay stuck on Grant Access.
        let afterRequest = PermissionsManager.evaluateSnapshot(
            appScreenGranted: false,
            freshScreenGranted: false,
            accessibilityTrusted: false,
            microphoneStatus: .granted,
            cameraStatus: .granted,
            usesSystemPicker: true,
            requestedScreen: false,
            requestedAccessibility: true,
            requestedSystemAudio: true,
            macOSMajorVersion: 26
        )
        XCTAssertEqual(afterRequest.systemAudio, .requested)
        XCTAssertEqual(afterRequest.accessibility, .denied)

        // 3. Legacy picker: fresh subprocess probe detects grant made while running and flags relaunch.
        let freshGranted = PermissionsManager.evaluateSnapshot(
            appScreenGranted: false,
            freshScreenGranted: true,
            accessibilityTrusted: true,
            microphoneStatus: .granted,
            cameraStatus: .granted,
            usesSystemPicker: false,
            requestedScreen: true,
            requestedAccessibility: true,
            requestedSystemAudio: false,
            macOSMajorVersion: 15
        )
        XCTAssertEqual(freshGranted.screen, .granted)
        XCTAssertEqual(freshGranted.systemAudio, .granted)
        XCTAssertEqual(freshGranted.accessibility, .granted)
        XCTAssertTrue(freshGranted.screenRequiresRelaunch)
    }

    @MainActor
    func testNativeUpdateControllerParsesV3ManifestAndDetectsTranslocation() throws {
        let validSha = String(repeating: "a", count: 64)
        let manifestJSON = """
        {
          "schemaVersion": 1,
          "version": "9.9.9",
          "releaseUrl": "https://github.com/getopenscreen/openscreen/releases/tag/v9.9.9",
          "targets": {
            "macos-arm64-zip": {
              "url": "http://127.0.0.1:8768/OpenScreen-macOS-arm64-9.9.9.zip",
              "sha256": "\(validSha)",
              "size": 1024,
              "fileName": "OpenScreen-macOS-arm64-9.9.9.zip"
            }
          }
        }
        """.data(using: .utf8)!

        let parsed = try NativeUpdateController.parseFeed(
            currentVersion: "3.0.0-rc.1",
            data: manifestJSON,
            targetKey: "macos-arm64-zip"
        )
        XCTAssertTrue(parsed.result.updateAvailable)
        XCTAssertEqual(parsed.result.latestVersion, "9.9.9")
        XCTAssertEqual(parsed.target?.sha256, validSha)
        XCTAssertEqual(parsed.target?.size, 1024)

        // GitHub release with attached latest-v3.json asset resolves manifestAssetURL.
        let ghJSON = """
        {
          "tag_name": "v9.9.9",
          "html_url": "https://github.com/getopenscreen/openscreen/releases/tag/v9.9.9",
          "assets": [
            { "name": "latest-v3.json", "browser_download_url": "http://127.0.0.1:8768/latest-v3.json" }
          ]
        }
        """.data(using: .utf8)!
        let parsedGh = try NativeUpdateController.parseFeed(
            currentVersion: "3.0.0-rc.1",
            data: ghJSON,
            targetKey: "macos-arm64-zip"
        )
        XCTAssertTrue(parsedGh.result.updateAvailable)
        XCTAssertEqual(parsedGh.manifestAssetURL, "http://127.0.0.1:8768/latest-v3.json")

        // App Translocation / Downloads path must be rejected; /Applications/OpenScreen.app allowed.
        XCTAssertTrue(NativeUpdateController.isInApplicationsFolder(bundleURL: URL(fileURLWithPath: "/Applications/OpenScreen.app")))
        XCTAssertFalse(NativeUpdateController.isInApplicationsFolder(bundleURL: URL(fileURLWithPath: "/private/var/folders/xx/AppTranslocation/abc/d/OpenScreen.app")))
        XCTAssertFalse(NativeUpdateController.isInApplicationsFolder(bundleURL: URL(fileURLWithPath: "/Users/test/Downloads/OpenScreen.app")))
    }
}

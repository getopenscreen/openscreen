import AVFoundation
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

        // Pre-release /releases array with low-SemVer marker tag extracts latest-v3.json asset URL.
        let listJSON = """
        [
          { "tag_name": "0.0.0-native.3.0.0.rc.99", "draft": true, "prerelease": true, "assets": [] },
          {
            "tag_name": "0.0.0-native.3.0.0.rc.2",
            "draft": false,
            "prerelease": true,
            "html_url": "https://github.com/getopenscreen/openscreen/releases/tag/0.0.0-native.3.0.0.rc.2",
            "assets": [
              { "name": "latest-v3.json", "browser_download_url": "http://127.0.0.1:8768/rc2-latest-v3.json" }
            ]
          },
          { "tag_name": "v2.5.0", "draft": false, "prerelease": false, "assets": [] }
        ]
        """.data(using: .utf8)!
        let parsedList = try NativeUpdateController.parseFeed(
            currentVersion: "3.0.0-rc.1",
            data: listJSON,
            targetKey: "macos-arm64-zip"
        )
        XCTAssertEqual(parsedList.manifestAssetURL, "http://127.0.0.1:8768/rc2-latest-v3.json")

        // App Translocation / Downloads path must be rejected; /Applications/OpenScreen.app allowed.
        XCTAssertTrue(NativeUpdateController.isInApplicationsFolder(bundleURL: URL(fileURLWithPath: "/Applications/OpenScreen.app")))
        XCTAssertFalse(NativeUpdateController.isInApplicationsFolder(bundleURL: URL(fileURLWithPath: "/private/var/folders/xx/AppTranslocation/abc/d/OpenScreen.app")))
        XCTAssertFalse(NativeUpdateController.isInApplicationsFolder(bundleURL: URL(fileURLWithPath: "/Users/test/Downloads/OpenScreen.app")))
    }

    @MainActor
    func testPermissionsShouldShowAtLaunchMatchesV25Rules() {
        let legacyMissing = PermissionsSnapshot(
            screen: .notDetermined,
            systemAudio: .notDetermined,
            accessibility: .notDetermined,
            microphone: .notDetermined,
            camera: .notDetermined,
            screenRequired: true,
            screenRequiresRelaunch: false,
            macOSMajorVersion: 14
        )
        XCTAssertTrue(PermissionsManager.shouldShowAtLaunch(snapshot: legacyMissing, requestedScreen: false, completed: false))
        XCTAssertTrue(PermissionsManager.shouldShowAtLaunch(snapshot: legacyMissing, requestedScreen: true, completed: true))

        let legacyGrantedRelaunch = PermissionsSnapshot(
            screen: .granted,
            systemAudio: .granted,
            accessibility: .granted,
            microphone: .granted,
            camera: .granted,
            screenRequired: true,
            screenRequiresRelaunch: true,
            macOSMajorVersion: 14
        )
        XCTAssertTrue(PermissionsManager.shouldShowAtLaunch(snapshot: legacyGrantedRelaunch, requestedScreen: true, completed: true))

        let legacyGrantedDone = PermissionsSnapshot(
            screen: .granted,
            systemAudio: .granted,
            accessibility: .granted,
            microphone: .granted,
            camera: .granted,
            screenRequired: true,
            screenRequiresRelaunch: false,
            macOSMajorVersion: 14
        )
        XCTAssertTrue(PermissionsManager.shouldShowAtLaunch(snapshot: legacyGrantedDone, requestedScreen: true, completed: false))
        XCTAssertFalse(PermissionsManager.shouldShowAtLaunch(snapshot: legacyGrantedDone, requestedScreen: true, completed: true))
        XCTAssertFalse(PermissionsManager.shouldShowAtLaunch(snapshot: legacyGrantedDone, requestedScreen: false, completed: false))

        let legacyMissingOptional = PermissionsSnapshot(
            screen: .granted,
            systemAudio: .granted,
            accessibility: .granted,
            microphone: .denied,
            camera: .granted,
            screenRequired: true,
            screenRequiresRelaunch: false,
            macOSMajorVersion: 14
        )
        XCTAssertTrue(PermissionsManager.shouldShowAtLaunch(snapshot: legacyMissingOptional, requestedScreen: false, completed: false))
        XCTAssertFalse(PermissionsManager.shouldShowAtLaunch(snapshot: legacyMissingOptional, requestedScreen: false, completed: true))

        let modernUnasked = PermissionsSnapshot(
            screen: .notDetermined,
            systemAudio: .notDetermined,
            accessibility: .granted,
            microphone: .granted,
            camera: .granted,
            screenRequired: false,
            screenRequiresRelaunch: false,
            macOSMajorVersion: 15
        )
        XCTAssertTrue(PermissionsManager.shouldShowAtLaunch(snapshot: modernUnasked, requestedScreen: false, completed: false))
        XCTAssertFalse(PermissionsManager.shouldShowAtLaunch(snapshot: modernUnasked, requestedScreen: false, completed: true))

        // After "Quit & Reopen" (`completed == false`), window must reopen while any permission is not granted.
        let modernPartialAfterQuitReopen = PermissionsSnapshot(
            screen: .notDetermined,
            systemAudio: .requested,
            accessibility: .denied,
            microphone: .granted,
            camera: .denied,
            screenRequired: false,
            screenRequiresRelaunch: false,
            macOSMajorVersion: 15
        )
        XCTAssertTrue(PermissionsManager.shouldShowAtLaunch(snapshot: modernPartialAfterQuitReopen, requestedScreen: false, completed: false))
        XCTAssertFalse(PermissionsManager.shouldShowAtLaunch(snapshot: modernPartialAfterQuitReopen, requestedScreen: false, completed: true))

        // Once all permissions are granted (and systemAudio was granted or requested), do not reopen.
        let modernAllGranted = PermissionsSnapshot(
            screen: .notDetermined,
            systemAudio: .requested,
            accessibility: .granted,
            microphone: .granted,
            camera: .granted,
            screenRequired: false,
            screenRequiresRelaunch: false,
            macOSMajorVersion: 15
        )
        XCTAssertFalse(PermissionsManager.shouldShowAtLaunch(snapshot: modernAllGranted, requestedScreen: false, completed: false))
    }

    @MainActor
    func testRequiredScreenRevocationRestartsCompletedReviewAcrossSystemRelaunch() throws {
        let suite = "OpenScreen.PermissionReview.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        var snapshot = PermissionsSnapshot(
            screen: .granted, systemAudio: .granted, accessibility: .denied,
            microphone: .granted, camera: .granted, screenRequired: false
        )
        PermissionsManager.markCompleted(defaults: defaults)
        XCTAssertFalse(PermissionsManager.beginReviewIfNeeded(snapshot: snapshot, defaults: defaults))

        snapshot.screenRequired = true
        snapshot.screen = .denied
        XCTAssertTrue(PermissionsManager.beginReviewIfNeeded(snapshot: snapshot, defaults: defaults))
        XCTAssertFalse(PermissionsManager.isCompleted(defaults: defaults))

        snapshot.screen = .granted
        snapshot.screenRequired = false
        XCTAssertTrue(PermissionsManager.beginReviewIfNeeded(snapshot: snapshot, defaults: defaults))
        snapshot.accessibility = .granted
        XCTAssertFalse(PermissionsManager.beginReviewIfNeeded(snapshot: snapshot, defaults: defaults))
    }

    @MainActor
    func testQuitAndReopenResumesReviewWhenAccessibilityRemainsMissing() throws {
        let suite = "OpenScreen.PermissionQuitReopen.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        // Prior dismissal left `completed == true`, while Accessibility is still missing on macOS 15.2+.
        let partialAfterScreenGrant = PermissionsSnapshot(
            screen: .granted,
            systemAudio: .granted,
            accessibility: .denied,
            microphone: .granted,
            camera: .granted,
            screenRequired: false,
            screenRequiresRelaunch: false,
            macOSMajorVersion: 15
        )
        PermissionsManager.markCompleted(defaults: defaults)
        XCTAssertFalse(PermissionsManager.beginReviewIfNeeded(snapshot: partialAfterScreenGrant, defaults: defaults))

        // Reopening Permissions or opening System Settings clears `completed` so a System Settings
        // "Quit & Reopen" brings the window back while Accessibility (or another grant) is missing.
        PermissionsManager.clearCompleted(defaults: defaults)
        XCTAssertFalse(PermissionsManager.isCompleted(defaults: defaults))

        // App termination triggers `windowWillClose` (never `windowShouldClose`), which must NOT
        // mark `completed == true` even synchronously before any async main-actor Task can run.
        let win = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 200), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        PermissionsWindowController.shared.windowWillClose(Notification(name: NSWindow.willCloseNotification, object: win))
        XCTAssertFalse(PermissionsManager.isCompleted(defaults: defaults))
        XCTAssertTrue(PermissionsManager.beginReviewIfNeeded(snapshot: partialAfterScreenGrant, defaults: defaults))

        // Explicit user close (`noteWindowClosed` via `windowShouldClose`) marks `completed == true`.
        let mgr = PermissionsManager()
        mgr.noteWindowClosed(snapshot: partialAfterScreenGrant, defaults: defaults)
        XCTAssertTrue(PermissionsManager.isCompleted(defaults: defaults))
        XCTAssertFalse(PermissionsManager.beginReviewIfNeeded(snapshot: partialAfterScreenGrant, defaults: defaults))
    }

    @MainActor
    func testShouldIncludePickerWindowFiltersSystemChromeAndFallsBackToAppName() {
        let ownIDs: Set<CGWindowID> = [42]
        let ownBid = "com.getopenscreen.app"

        XCTAssertNil(NativeScreenCaptureManager.shouldIncludePickerWindow(
            windowID: 1, ownWindowIDs: ownIDs, bundleIdentifier: "com.apple.dock",
            ownBundleIdentifier: ownBid, windowLayer: 0, width: 800, height: 600,
            title: "Dock", appName: "Dock"
        ))
        XCTAssertNil(NativeScreenCaptureManager.shouldIncludePickerWindow(
            windowID: 2, ownWindowIDs: ownIDs, bundleIdentifier: "com.apple.wallpaper.agent",
            ownBundleIdentifier: ownBid, windowLayer: 0, width: 1920, height: 1080,
            title: "Wallpaper", appName: "Wallpaper"
        ))
        XCTAssertNil(NativeScreenCaptureManager.shouldIncludePickerWindow(
            windowID: 3, ownWindowIDs: ownIDs, bundleIdentifier: "com.apple.Safari",
            ownBundleIdentifier: ownBid, windowLayer: 25, width: 1200, height: 800,
            title: "Overlay", appName: "Safari"
        ))
        XCTAssertNil(NativeScreenCaptureManager.shouldIncludePickerWindow(
            windowID: 42, ownWindowIDs: ownIDs, bundleIdentifier: "com.example.other",
            ownBundleIdentifier: ownBid, windowLayer: 0, width: 1200, height: 800,
            title: "Own Window", appName: "Other"
        ))
        XCTAssertNil(NativeScreenCaptureManager.shouldIncludePickerWindow(
            windowID: 5, ownWindowIDs: ownIDs, bundleIdentifier: ownBid,
            ownBundleIdentifier: ownBid, windowLayer: 0, width: 1200, height: 800,
            title: "OpenScreen", appName: "OpenScreen"
        ))
        XCTAssertNil(NativeScreenCaptureManager.shouldIncludePickerWindow(
            windowID: 6, ownWindowIDs: ownIDs, bundleIdentifier: "com.apple.Safari",
            ownBundleIdentifier: ownBid, windowLayer: 0, width: 80, height: 600,
            title: "Tiny", appName: "Safari"
        ))
        XCTAssertEqual(NativeScreenCaptureManager.shouldIncludePickerWindow(
            windowID: 7, ownWindowIDs: ownIDs, bundleIdentifier: "com.apple.Safari",
            ownBundleIdentifier: ownBid, windowLayer: 0, width: 1280, height: 800,
            title: "   ", appName: "Safari"
        ), "Safari")
        XCTAssertEqual(NativeScreenCaptureManager.shouldIncludePickerWindow(
            windowID: 8, ownWindowIDs: ownIDs, bundleIdentifier: "com.apple.Safari",
            ownBundleIdentifier: ownBid, windowLayer: 0, width: 1280, height: 800,
            title: "Apple", appName: "Safari"
        ), "Apple")
    }

    @MainActor
    func testLiveAudioEngineResumesOnlyActiveSegmentsAtCurrentSourceTime() {
        var segment = LiveAudioEngine.ScheduledPlaybackState(
            assetURL: URL(fileURLWithPath: "/tmp/voice.wav"),
            startSourceSec: 1.5, startHostSec: 12, rate: 1.5, fileDurationSec: 6, active: true
        )
        XCTAssertEqual(segment.resumePosition(at: 12.5), 2.25)
        XCTAssertEqual(segment.resumePosition(at: 11), 1.5)
        XCTAssertNil(segment.resumePosition(at: 15))
        segment.active = false
        XCTAssertNil(segment.resumePosition(at: 13))
    }

    @MainActor
    func testLiveAudioEngineReconnectsOnSampleRateOrChannelMismatch() {
        let fmt44Stereo = AVAudioFormat(standardFormatWithSampleRate: 44_100, channels: 2)!
        let fmt48Stereo = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2)!
        let fmt48Mono = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1)!

        XCTAssertTrue(LiveAudioEngine.shouldReconnectPlayerConnection(
            connectedSampleRate: nil,
            connectedChannelCount: nil,
            fileFormat: fmt48Stereo
        ))
        XCTAssertTrue(LiveAudioEngine.shouldReconnectPlayerConnection(
            connectedSampleRate: 48_000,
            connectedChannelCount: 2,
            fileFormat: fmt44Stereo
        ))
        XCTAssertTrue(LiveAudioEngine.shouldReconnectPlayerConnection(
            connectedSampleRate: 48_000,
            connectedChannelCount: 2,
            fileFormat: fmt48Mono
        ))
        XCTAssertFalse(LiveAudioEngine.shouldReconnectPlayerConnection(
            connectedSampleRate: 48_000,
            connectedChannelCount: 2,
            fileFormat: fmt48Stereo
        ))
        XCTAssertFalse(LiveAudioEngine.shouldReconnectPlayerConnection(
            connectedSampleRate: 44_100,
            connectedChannelCount: 2,
            fileFormat: fmt44Stereo
        ))
    }

    @MainActor
    func testLiveAudioEngineLocksMixBusSampleRateAcrossNodes() {
        let engine = LiveAudioEngine()
        let expectedSr = engine.resolvedMixFormat().sampleRate
        let rates = engine.currentMixBusSampleRates()
        XCTAssertGreaterThan(expectedSr, 0)
        XCTAssertEqual(rates.preOut, expectedSr, accuracy: 0.5)
        XCTAssertEqual(rates.mainOut, expectedSr, accuracy: 0.5)
        if rates.hwOut > 0 {
            XCTAssertEqual(rates.preOut, rates.hwOut, accuracy: 0.5)
            XCTAssertEqual(rates.mainOut, rates.hwOut, accuracy: 0.5)
        }
    }

    @MainActor
    func testManualUpdateCheckOutcomeHandlesErrorsWithoutFalseUpToDateAlert() async {
        let updater = NativeUpdateController()

        // 1. Network offline error produces `.failed`, never `.upToDate`.
        let networkOutcome = await updater.checkAndPrepareOutcome(
            endpointOverride: "https://example.invalid/latest-v3.json"
        ) { _, _ in
            throw NSError(
                domain: NSURLErrorDomain,
                code: NSURLErrorNotConnectedToInternet,
                userInfo: [NSLocalizedDescriptionKey: "The Internet connection appears to be offline."]
            )
        }
        XCTAssertEqual(networkOutcome, .failed("The Internet connection appears to be offline."))
        XCTAssertNotEqual(networkOutcome, .upToDate)
        XCTAssertTrue(updater.lastCheckFailed)
        XCTAssertEqual(updater.lastCheckError, "The Internet connection appears to be offline.")
        XCTAssertEqual(
            NativeUpdateController.alertKind(for: networkOutcome),
            .error("The Internet connection appears to be offline.")
        )

        // 2. HTTP error also maps strictly to `.error`, never `.upToDate`.
        let httpOutcome = await updater.checkAndPrepareOutcome(
            endpointOverride: "https://example.invalid/latest-v3.json"
        ) { _, _ in
            throw NSError(
                domain: "OpenScreenUpdate",
                code: 503,
                userInfo: [NSLocalizedDescriptionKey: "HTTP 503"]
            )
        }
        XCTAssertEqual(httpOutcome, .failed("HTTP 503"))
        XCTAssertTrue(updater.lastCheckFailed)
        XCTAssertEqual(NativeUpdateController.alertKind(for: httpOutcome), .error("HTTP 503"))

        // 3. Invalid endpoint URL produces `.failed`, never `.upToDate`.
        let badURLOutcome = await updater.checkAndPrepareOutcome(
            endpointOverride: "ht tp://bad endpoint"
        )
        if case .failed = badURLOutcome {
            // expected
        } else {
            XCTFail("Expected .failed for invalid URL, got \(badURLOutcome)")
        }
        XCTAssertTrue(updater.lastCheckFailed)
        if case .error = NativeUpdateController.alertKind(for: badURLOutcome) {
            // expected
        } else {
            XCTFail("Expected .error alert kind for invalid URL")
        }

        // 4. Successful up-to-date feed clears `lastCheckFailed` and maps to `.upToDate`.
        let upToDateJSON = """
        {
          "schemaVersion": 1,
          "version": "0.0.1",
          "releaseUrl": "https://github.com/getopenscreen/openscreen/releases/tag/v0.0.1",
          "targets": {}
        }
        """.data(using: .utf8)!
        let upToDateOutcome = await updater.checkAndPrepareOutcome(
            endpointOverride: "https://example.invalid/latest-v3.json"
        ) { _, _ in upToDateJSON }
        XCTAssertEqual(upToDateOutcome, .upToDate)
        XCTAssertFalse(updater.lastCheckFailed)
        XCTAssertNil(updater.lastCheckError)
        XCTAssertEqual(NativeUpdateController.alertKind(for: upToDateOutcome), .upToDate)

        // 5. Successful newer feed produces `.updateAvailable` and release-page/ready alert kind.
        let newerJSON = """
        {
          "schemaVersion": 1,
          "version": "99.9.9",
          "releaseUrl": "https://github.com/getopenscreen/openscreen/releases/tag/v99.9.9",
          "targets": {}
        }
        """.data(using: .utf8)!
        let updateOutcome = await updater.checkAndPrepareOutcome(
            endpointOverride: "https://example.invalid/latest-v3.json"
        ) { _, _ in newerJSON }
        guard case .updateAvailable(let prepared) = updateOutcome else {
            return XCTFail("Expected .updateAvailable, got \(updateOutcome)")
        }
        XCTAssertEqual(prepared.version, "99.9.9")
        XCTAssertFalse(updater.lastCheckFailed)
        XCTAssertEqual(
            NativeUpdateController.alertKind(for: updateOutcome, isInApplicationsFolder: false),
            .updateReleasePage(prepared)
        )

        // 6. Concurrent `.alreadyChecking` never produces a false `.upToDate` alert.
        XCTAssertEqual(NativeUpdateController.alertKind(for: .alreadyChecking), .none)
    }

    @MainActor
    func testManualCheckingPanelBuildsLocalizedNonBlockingDialog() {
        let updater = NativeUpdateController()
        let enPanel = updater.makeManualCheckingPanel(i18n: LocalizationManager(locale: "en"))
        XCTAssertEqual(enPanel.title, "Check for Updates")
        XCTAssertEqual(enPanel.level, .floating)
        XCTAssertFalse(enPanel.hidesOnDeactivate)

        let frPanel = updater.makeManualCheckingPanel(i18n: LocalizationManager(locale: "fr"))
        XCTAssertEqual(frPanel.title, "Rechercher des mises à jour")

        let faPanel = updater.makeManualCheckingPanel(i18n: LocalizationManager(locale: "fa"))
        XCTAssertEqual(faPanel.title, "بررسی به‌روزرسانی‌ها")
    }

    @MainActor
    func testCheckOrJoinInFlightOutcomeDeliversTerminalResultInsteadOfAlreadyChecking() async {
        let updater = NativeUpdateController()
        let upToDateJSON = """
        {
          "schemaVersion": 1,
          "version": "0.0.1",
          "releaseUrl": "https://github.com/getopenscreen/openscreen/releases/tag/v0.0.1",
          "targets": {}
        }
        """.data(using: .utf8)!

        var fetchStarted = false
        var fetchStartedWaiter: CheckedContinuation<Void, Never>?
        var releaseFetch: CheckedContinuation<Void, Never>?
        var fetchCount = 0

        let bgTask = Task { @MainActor in
            await updater.checkAndPrepareOutcome(
                endpointOverride: "https://example.invalid/latest-v3.json"
            ) { _, _ in
                fetchCount += 1
                fetchStarted = true
                fetchStartedWaiter?.resume()
                fetchStartedWaiter = nil
                await withCheckedContinuation { continuation in
                    releaseFetch = continuation
                }
                return upToDateJSON
            }
        }

        if !fetchStarted {
            await withCheckedContinuation { continuation in
                fetchStartedWaiter = continuation
            }
        }
        XCTAssertTrue(updater.isChecking)

        let joinTask = Task { @MainActor in
            await updater.checkOrJoinInFlightOutcome(
                endpointOverride: "https://example.invalid/latest-v3.json"
            ) { _, _ in
                XCTFail("Expected join path without triggering a second network fetch")
                return upToDateJSON
            }
        }
        var joinYields = 0
        while updater.inFlightCheckWaiterCount == 0 && joinYields < 200 {
            joinYields += 1
            await Task.yield()
        }
        XCTAssertEqual(
            updater.inFlightCheckWaiterCount,
            1,
            "Timed out waiting for checkOrJoinInFlightOutcome to join the in-flight check"
        )

        releaseFetch?.resume()
        releaseFetch = nil

        let joinedOutcome = await joinTask.value
        let bgOutcome = await bgTask.value
        XCTAssertEqual(fetchCount, 1)
        XCTAssertEqual(bgOutcome, .upToDate)
        XCTAssertEqual(joinedOutcome, .upToDate)
    }

    @MainActor
    func testMenuBarAboutActionInvokesStandaloneHandlerWithoutOpeningEditor() throws {
        let menuBar = MenuBarStatusController()
        var aboutCalls = 0
        menuBar.onAbout = {
            aboutCalls += 1
        }
        let editorWasVisible = EditorMainWindowController.shared.isVisible
        let menu = menuBar.buildContextMenu(isRecording: false, i18n: LocalizationManager(locale: "en"))
        let aboutIndex = try XCTUnwrap(menu.items.firstIndex { $0.title == "About OpenScreen" })
        menu.performActionForItem(at: aboutIndex)

        XCTAssertEqual(aboutCalls, 1)
        XCTAssertEqual(EditorMainWindowController.shared.isVisible, editorWasVisible)
    }
}

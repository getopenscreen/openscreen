import Foundation
import OpenScreenCoreBridge
import XCTest
@testable import OpenScreenAppKit

/// Deterministic macOS UI parity contract test against the SSOT
/// `technical-documentation/ui-spec/ui-spec.json` (generated from `crates/openscreen-app/src/ui_spec.rs`).
///
/// Any new control added to `ui_spec.rs` for `all` / `win_and_macos` / `macos_only`
/// immediately fails this test until wired on macOS. Any resolved `knownGaps` entry
/// also fails until removed from `known_ui_parity_gaps()` in `ui_spec.rs`.
final class UiSpecParityTests: XCTestCase {
    private struct UiSpecFile: Decodable {
        let schema: Int
        let version: String
        let surfaces: [Surface]
        let knownGaps: [KnownGap]
    }

    private struct Surface: Decodable {
        let id: String
        let title: String
        let controls: [Control]
    }

    private struct Control: Decodable {
        let id: String
        let scope: String
    }

    private struct KnownGap: Decodable {
        let controlId: String
        let platform: String
        let priority: String
    }

    private func repoRootURL() -> URL {
        // .../native/macos/OpenScreenApp/Tests/OpenScreenAppTests/UiSpecParityTests.swift
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<6 {
            url.deleteLastPathComponent()
        }
        return url
    }

    private func appliesToMacos(_ scope: String) -> Bool {
        scope == "all" || scope == "win_and_macos" || scope == "macos_only"
    }

    @MainActor
    func testMacosWiredControlsMatchCanonicalUiSpecContract() throws {
        let specURL = repoRootURL()
            .appendingPathComponent("technical-documentation/ui-spec/ui-spec.json")
        let data = try Data(contentsOf: specURL)
        let spec = try JSONDecoder().decode(UiSpecFile.self, from: data)
        XCTAssertEqual(spec.schema, 1)
        XCTAssertEqual(spec.surfaces.count, 8)

        // Instantiate real core controllers to ensure macOS UI services are linked & live.
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-ui-spec-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let controller = AppDocumentController(projectsDirectory: tmpDir)
        let updater = NativeUpdateController()
        let permissions = PermissionsManager.shared
        let webcam = WebcamCaptureManager.shared
        XCTAssertNotNil(controller)
        XCTAssertFalse(updater.isInstalling)
        XCTAssertNotNil(permissions)
        XCTAssertNotNil(webcam)

        // Verify live parity contracts on core controllers/helpers:
        // 1. Timeline zoom & navigator viewport math (1.0x...12.0x)
        var viewport = TimelineViewportMath(zoomMultiplier: 1.0, scrollOffsetFrac: 0.0)
        viewport.zoomIn(factor: 4.0)
        XCTAssertEqual(viewport.zoomMultiplier, 4.0, accuracy: 0.001)
        viewport.panByFraction(0.25)
        XCTAssertGreaterThan(viewport.scrollOffsetFrac, 0.0)
        viewport.fitAll()
        XCTAssertEqual(viewport.zoomMultiplier, 1.0, accuracy: 0.001)
        XCTAssertEqual(viewport.scrollOffsetFrac, 0.0, accuracy: 0.001)

        // 2. Effects Recording Fill (Fit / Fill) defaults to Fit and persists Fill
        XCTAssertEqual(controller.recordingFillMode, .fit)
        controller.setRecordingFillMode(.fill)
        XCTAssertEqual(controller.recordingFillMode, .fill)
        XCTAssertTrue(controller.composition.formatFollowCursor)
        controller.setRecordingFillMode(.fit)
        XCTAssertFalse(controller.composition.formatFollowCursor)

        // 3. Menu bar tray context menu gating (recording vs idle, managed vs unmanaged, recordings folder)
        let en = LocalizationManager(locale: "en")
        let recDir = tmpDir.appendingPathComponent("recordings", isDirectory: true)
        try FileManager.default.createDirectory(at: recDir, withIntermediateDirectories: true)
        let sampleRec = recDir.appendingPathComponent("capture_01.mp4")
        try Data([0x00, 0x00, 0x00, 0x18]).write(to: sampleRec)

        let recMenu = MenuBarStatusController.shared.buildContextMenu(
            isRecording: true,
            i18n: en,
            isManagedChannel: false,
            recordingsDirectory: recDir
        )
        XCTAssertEqual(recMenu.items.count, 1)
        let managedMenu = MenuBarStatusController.shared.buildContextMenu(
            isRecording: false,
            i18n: en,
            isManagedChannel: true,
            recordingsDirectory: recDir
        )
        let unmanagedMenu = MenuBarStatusController.shared.buildContextMenu(
            isRecording: false,
            i18n: en,
            isManagedChannel: false,
            recordingsDirectory: recDir
        )
        let checkTitle = en.string("menu.checkUpdates")
        XCTAssertFalse(managedMenu.items.contains { $0.title == checkTitle })
        XCTAssertTrue(unmanagedMenu.items.contains { $0.title == checkTitle })
        let openFolderTitle = en.string("common.actions.openRecordingsFolder", fallback: "Open Recordings Folder")
        let revealLatestTitle = en.string("common.actions.revealLatestRecording", fallback: "Reveal Latest Recording")
        XCTAssertTrue(unmanagedMenu.items.contains { $0.title == openFolderTitle })
        XCTAssertTrue(unmanagedMenu.items.contains { $0.title == revealLatestTitle })

        // 3b. Chantier E live parity contracts (chroma key, touch trail, transport clock, export credit)
        let isolatedServices = AppServicesStore(configDir: tmpDir, secretStore: InMemorySecretStore(), environment: [:])
        XCTAssertEqual(isolatedServices.transportClockMode, .timeline)
        isolatedServices.toggleTransportClockMode()
        XCTAssertEqual(isolatedServices.transportClockMode, .output)
        let readout = controller.transportClockReadout(rawSec: 0.0, mode: isolatedServices.transportClockMode)
        XCTAssertEqual(readout.mode, .output)

        XCTAssertFalse(isolatedServices.exportCreditEnabled)
        isolatedServices.exportCreditEnabled = true
        XCTAssertTrue(isolatedServices.exportCreditEnabled)
        XCTAssertTrue(SettingsTab.allCases.contains(.sharing))
        let shareStatus = try OpenScreenAppServices.shareStatus(configDir: tmpDir, vault: [:])
        XCTAssertFalse(shareStatus.googleConnected)

        let exportSheetSource = try String(
            contentsOf: repoRootURL().appendingPathComponent(
                "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/ExportSheet.swift"
            ),
            encoding: .utf8
        )
        let forbiddenShareXLabel = ["Share", "on", "X"].joined(separator: " ")
        XCTAssertFalse(
            exportSheetSource.contains(forbiddenShareXLabel),
            "ExportSheet.swift must contain zero legacy X share button references"
        )

        controller.mutateComposition { comp in
            comp.webcamBackgroundMode = "Transparent"
            comp.webcamKeyingMethod = "chromakey"
            comp.webcamChromaKeyColor = "#00FF00"
            comp.webcamChromaKeySimilarity = 0.45
            comp.cursorTheme = "touch"
            comp.cursorTouchTrail = true
            comp.lutPreset = "teal-orange"
            comp.lutIntensity = 0.75
        }
        let chromaScene = try XCTUnwrap(controller.buildSceneJSON())
        XCTAssertTrue(chromaScene.contains("\"touch\""))
        XCTAssertTrue(chromaScene.contains("\"touchTrail\":true"))
        XCTAssertTrue(chromaScene.contains("\"colorLut\""))
        XCTAssertTrue(chromaScene.contains("\"teal-orange\""))

        // 4. Unified ACP Chat timeline state, wizard badge classification, permission scopes & auth remediation
        let openCodeReady = AcpHarnessEntryDTO(
            id: "opencode",
            label: "OpenCode",
            tagline: "Zero-Node native ACP agent",
            status: .ready(
                command: "/opt/homebrew/bin/opencode",
                args: ["acp"],
                resolvedPath: "/opt/homebrew/bin/opencode",
                adapterPath: nil,
                source: .nativeBinary
            ),
            supportsFalOption: true,
            supportsManagedInstall: true,
            loginCommand: "opencode auth login",
            installCommands: ["brew install anomalyco/tap/opencode"]
        )
        let wizardBadge: AcpWizardBadgeKind = AcpWizardHelper.badgeKind(for: openCodeReady)
        XCTAssertTrue(wizardBadge.isReady)
        XCTAssertTrue(
            AcpWizardHelper.canConnect(
                entry: openCodeReady,
                config: AcpHarnessConfigDTO(harnessId: "opencode", useFalWithOpencode: true),
                hasFalKey: true
            )
        )

        var acpState = AcpChatTimelineState()
        acpState.apply(
            event: .initialized(
                agentName: "OpenCode",
                agentVersion: "1.0.0",
                supportsSystemPrompt: true,
                supportsLoadSession: true,
                models: [AcpModelOptionDTO(id: "google/gemini-4-hydrogen", name: "Gemini 4 Hydrogen", description: nil)],
                modes: [AcpModeOptionDTO(id: "edit", name: "Edit", description: nil)],
                authMethods: []
            ),
            activeHarnessId: "opencode",
            defaultLoginCommand: "opencode auth login"
        )
        XCTAssertEqual(acpState.selectedModelId, "google/gemini-4-hydrogen")
        XCTAssertEqual(acpState.selectedModeId, "edit")

        _ = acpState.beginUserPrompt("Add zoom at 2s")
        let permEffect = acpState.apply(
            event: .permissionRequest(
                requestId: "req_parity_1",
                toolName: "mcp__openscreen__generateNarration",
                title: "Generate voiceover",
                description: "Paid fal.ai synthesis",
                scope: .openScreenPaidMedia,
                options: [
                    AcpPermissionOptionDTO(optionId: "allow_once", name: "Allow", kind: .allowOnce),
                    AcpPermissionOptionDTO(optionId: "reject_once", name: "Deny", kind: .rejectOnce),
                ]
            )
        )
        if case let .permissionRequested(pending) = permEffect {
            XCTAssertEqual(pending.badgeKind, AcpPermissionBadgeKind.paidMedia)
        } else {
            XCTFail("Expected .permissionRequested effect")
        }
        XCTAssertEqual(AcpPermissionBadgeKind(scope: .openScreenMcpMutation), .openScreenEdit)
        XCTAssertEqual(AcpPermissionBadgeKind(scope: .externalLocalAction), .externalLocal)
        XCTAssertFalse(AcpWizardHelper.isAutoApprovable(scope: .openScreenPaidMedia, allowOpenscreenEdits: true))
        XCTAssertFalse(AcpWizardHelper.isAutoApprovable(scope: .externalLocalAction, allowOpenscreenEdits: true))

        let authEffect = acpState.apply(
            event: .authRequired(
                harnessId: "claude-code",
                message: "Login required",
                loginCommand: "claude login",
                authMethods: [AcpAuthMethodDTO(id: "oauth", name: "OAuth", description: nil)],
                suggestFalFallback: true
            ),
            activeHarnessId: "claude-code",
            defaultLoginCommand: "claude login"
        )
        XCTAssertEqual(authEffect, .authOrQuotaFailed)
        XCTAssertEqual(acpState.authBanner?.loginCommand, "claude login")
        XCTAssertEqual(acpState.authBanner?.suggestFalFallback, true)

        let wired: Set<String> = [
            // 1. Floating Recording HUD
            "hud.drag_handle",
            "hud.orient_toggle",
            "hud.source_picker",
            "hud.sys_audio_toggle",
            "hud.mic_toggle",
            "hud.cam_toggle",
            "hud.cam_preview_eye",
            "hud.device_settings_btn",
            "hud.cursor_mode_toggle",
            "hud.record_btn",
            "hud.stop_btn",
            "hud.pause_btn",
            "hud.marker_btn",
            "hud.restart_btn",
            "hud.cancel_btn",
            "hud.studio_btn",
            "hud.notes_btn",
            "hud.update_btn",
            "hud.lang_menu",
            "hud.hide_btn",
            "hud.quit_btn",
            "hud.dev.mic_select",
            "hud.dev.mic_vu_meter",
            "hud.dev.cam_select",
            "hud.dev.cam_quality",
            "hud.dev.countdown_toggle",
            "hud.dev.auto_zoom_toggle",
            "hud.dev.keystrokes_toggle",
            "hud.device.echo_cancellation",
            "hud.dev.check_updates_btn",
            "hud.cam_bubble.controls",
            "notes.toolbar",
            "notes.teleprompter_scroll",
            // 2. Editor Top Bar & Menus
            "topbar.chat_toggle",
            "topbar.brand_menu",
            "menu.new_project",
            "menu.open_project",
            "menu.save_project",
            "menu.manage_recordings",
            "menu.shortcuts",
            "menu.ai_settings",
            "menu.theme_toggle",
            "menu.lang_submenu",
            "menu.permissions",
            "menu.check_updates",
            "menu.about",
            "menu.save_diagnostics",
            "menu.quit",
            "topbar.project_title",
            "topbar.mode_switcher",
            "topbar.undo",
            "topbar.redo",
            "topbar.presets_menu",
            "presets.crud_full",
            "topbar.settings",
            "topbar.update_btn",
            "topbar.export_btn",
            // 3. Media Tab
            "media.search_input",
            "media.import_btn",
            "media.record_cta",
            "media.card_grid",
            "media.card_add",
            "media.card_context_menu",
            "media.empty_state",
            "media.drawer.detail",
            "media.drawer.vocab_and_regen",
            "media.drawer.transcript_preview",
            // 4. Record Tab
            "rec.preview_canvas",
            "rec.preview_mic_vu_pill",
            "rec.source_select",
            "rec.sys_audio_toggle",
            "rec.mic_toggle",
            "rec.mic_device_select",
            "rec.mic_vu_meter",
            "rec.cam_toggle",
            "rec.cam_device_select",
            "rec.editable_cursor_toggle",
            "rec.auto_zoom_toggle",
            "rec.hide_desktop_icons_toggle",
            "rec.countdown_toggle",
            "rec.keystrokes_toggle",
            "rec.folder_picker",
            "rec.folder_reset",
            "rec.add_to_project_toggle",
            "rec.start_btn",
            "rec.cancel_btn",
            // 5. Stage & Timeline
            "stage.canvas",
            "stage.empty_state",
            "stage.play_pause",
            "tl.transport_clock_toggle",
            "tl.auto_enhance_menu",
            "tl.auto_enhance.cut_audio_silences",
            "tl.add_trim",
            "tl.add_annotation",
            "tl.import_audio",
            "tl.add_speed",
            "tl.add_zoom",
            "tl.auto_focus_all",
            "tl.change_layout_menu",
            "tl.split_clip",
            "tl.clear_timeline",
            "tl.lane.clips",
            "tl.clip_context_menu",
            "tl.lane.layout",
            "tl.lane.zoom",
            "tl.lane.trim",
            "tl.lane.speed",
            "tl.lane.annotations",
            "tl.lane.audio",
            "tl.markers",
            "tl.zoom_and_navigator",
            // 6. Inspector, Transcript & Chat
            "rail.tabs_canonical",
            "fx.background",
            "fx.format_and_fill",
            "fx.frame_and_polish",
            "fx.color_lut",
            "lay.presets_and_transform",
            "lay.pip_positioned_presets",
            "lay.onnx_bg_mode",
            "lay.bg_keying_method",
            "lay.framing_crop_interactive",
            "aud.controls",
            "insp.audio.echo_cancellation",
            "aud.mix_to_mono",
            "aud.loudness_preset",
            "cur.controls",
            "cur.touch_trail",
            "cur.click_sound",
            "cur.types_override",
            "cur.keystrokes",
            "sel.zoom_full",
            "sel.audio_full",
            "tr.continuous_editor",
            "tr.remove_all_silences",
            "cap.style_and_position",
            "cap.translate_and_export",
            "chat.composer_and_controls",
            "chat.acp_wizard",
            "chat.acp_permission_card",
            "chat.acp_auth_remediation",
            "chat.acp_model_mode",
            // 7. Modals
            "dlg.export.mp4_options",
            "dlg.export.gif_options",
            "dlg.export.made_with_credit",
            "dlg.export.post_actions",
            "dlg.export.copy_video",
            "dlg.export.share_destinations",
            "dlg.settings.mcp",
            "dlg.settings.acp_harness",
            "dlg.settings.stt",
            "dlg.settings.voice",
            "dlg.settings.sharing",
            "dlg.settings.hotkeys",
            "dlg.edit_clip.full",
            "dlg.recordings.full",
            "dlg.shortcuts.full",
            "dlg.projects.full",
            "dlg.permissions",
            "dlg.about_and_update",
            // 8. Menu Bar Tray
            "tray.stop_recording",
            "tray.open",
            "tray.recordings_folder",
            "tray.update_now",
            "tray.check_updates",
            "tray.permissions",
            "tray.about",
            "tray.save_diagnostics",
            "tray.quit",
        ]

        let allSpecIds = Set(spec.surfaces.flatMap { $0.controls.map(\.id) })
        let requiredIds = Set(
            spec.surfaces.flatMap { $0.controls.filter { appliesToMacos($0.scope) }.map(\.id) }
        )
        let knownMacGaps = Set(
            spec.knownGaps.filter { $0.platform == "macos" }.map(\.controlId)
        )

        let missingUntracked = requiredIds.subtracting(wired).subtracting(knownMacGaps).sorted()
        let staleKnownGaps = knownMacGaps.intersection(wired).sorted()
        let unknownIds = wired.subtracting(allSpecIds).sorted()

        XCTAssertTrue(
            knownMacGaps.isEmpty,
            "macOS expected 0 remaining known parity gaps in ui-spec.json, found: \(knownMacGaps.sorted().joined(separator: ", "))"
        )
        XCTAssertTrue(
            missingUntracked.isEmpty,
            "macOS missing untracked ui_spec controls: \(missingUntracked.joined(separator: ", "))"
        )
        XCTAssertTrue(
            staleKnownGaps.isEmpty,
            "macOS stale known_gaps already wired (remove from ui_spec.rs): \(staleKnownGaps.joined(separator: ", "))"
        )
        XCTAssertTrue(
            unknownIds.isEmpty,
            "macOS wired unknown control IDs (declare in ui_spec.rs first): \(unknownIds.joined(separator: ", "))"
        )
    }

    @MainActor
    func testChantierDContractsOnMacos() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-chantier-d-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        // #1820: Bottom-centered clamped HUD placement on active cursor display via Rust SSOT.
        let secondaryVis = NSRect(x: 1920, y: 40, width: 2560, height: 1360)
        let hudFrame = HUDPanelGeometry.hudDefaultBoundsMacos(
            barSize: CGSize(width: 560, height: 72),
            visibleFrame: secondaryVis
        )
        XCTAssertEqual(hudFrame.midX, secondaryVis.midX, accuracy: 1.0)
        XCTAssertGreaterThanOrEqual(hudFrame.minY, secondaryVis.minY)
        XCTAssertLessThanOrEqual(hudFrame.maxX, secondaryVis.maxX)

        // #1632: Target-display countdown + marquee ring geometry & SSOT sample.
        XCTAssertEqual(CountdownOverlayGeometry.recordingMarqueeTotalMs, 1_400)
        let flipped = CountdownOverlayGeometry.cocoaFrame(
            fromTopDownCGRect: CGRect(x: 100, y: 200, width: 800, height: 500),
            primaryScreenHeight: 1080
        )
        XCTAssertEqual(flipped.origin.x, 100, accuracy: 0.01)
        XCTAssertEqual(flipped.origin.y, 380, accuracy: 0.01)
        let sample0 = CountdownOverlayController.sampleMarquee(elapsedMs: 0)
        let sampleDone = CountdownOverlayController.sampleMarquee(elapsedMs: 1_400)
        XCTAssertFalse(sample0.finished)
        XCTAssertTrue(sampleDone.finished)

        // #1575: Live marker badge formatting + DocumentCommand projection + Undo/Redo.
        XCTAssertNil(NativeScreenCaptureManager.formatMarkerBadgeCount(0))
        XCTAssertEqual(NativeScreenCaptureManager.formatMarkerBadgeCount(1), "1")
        XCTAssertEqual(NativeScreenCaptureManager.formatMarkerBadgeCount(99), "99")
        XCTAssertEqual(NativeScreenCaptureManager.formatMarkerBadgeCount(100), "99+")

        let controller = AppDocumentController(projectsDirectory: tmpDir)
        let syntheticAsset = AxcutAssetModel(
            id: "asset_m1",
            kind: .video,
            label: "Recording",
            originalPath: tmpDir.appendingPathComponent("take.mp4").path,
            proxyPath: nil,
            waveformPath: nil,
            durationSec: 10.0,
            sizeBytes: 100_000,
            video: AxcutAssetVideoModel(codec: "h264", width: 1920, height: 1080, fps: 30),
            audio: nil,
            cameraTrack: nil
        )
        let syntheticClip = AxcutClipModel(
            id: "clip_m1",
            assetId: "asset_m1",
            sourceStartSec: 0.0,
            sourceEndSec: 10.0,
            timelineStartSec: 0.0,
            timelineEndSec: 10.0,
            wordRefs: [],
            origin: .user,
            reason: "Take",
            cropRegion: nil,
            rotation: nil
        )
        controller.mutate { doc in
            doc.assets = [syntheticAsset]
            doc.timeline.clips = [syntheticClip]
        }
        let markerId = try XCTUnwrap(
            controller.addTimelineMarker(assetId: "asset_m1", tMs: 2_500, label: "Chapter 1")
        )
        let projected = controller.projectedMarkers()
        XCTAssertEqual(projected.count, 1)
        XCTAssertEqual(projected.first?.id, markerId)
        XCTAssertEqual(projected.first?.label, "Chapter 1")
        XCTAssertEqual(projected.first?.rawSec ?? -1, 2.5, accuracy: 0.01)

        controller.updateTimelineMarker(id: markerId, label: .some("Renamed"))
        XCTAssertEqual(controller.projectedMarkers().first?.label, "Renamed")
        controller.removeTimelineMarker(id: markerId)
        XCTAssertTrue(controller.projectedMarkers().isEmpty)
        controller.undo()
        XCTAssertEqual(controller.projectedMarkers().count, 1)

        // #1809: Settings Hotkeys tab + 5 global actions + Rust SSOT validation.
        XCTAssertTrue(SettingsTab.allCases.contains(.hotkeys))
        XCTAssertEqual(ShortcutActionIdDTO.globalActions.count, 5)
        XCTAssertFalse(ShortcutBindingDTO(vk: 0x52).isValidGlobalBinding)
        XCTAssertTrue(ShortcutBindingDTO(vk: 0x52, shift: true, alt: true).isValidGlobalBinding)
        XCTAssertTrue(ShortcutBindingDTO(vk: 0x78).isValidGlobalBinding) // F9

        let services = AppServicesStore(configDir: tmpDir)
        let rejected = services.validateAndRebindShortcut(
            action: .startRecording,
            binding: ShortcutBindingDTO(vk: 0x52)
        )
        XCTAssertEqual(rejected?.ok, false)
        XCTAssertEqual(rejected?.error, .modifierRequiredForGlobal)

        // #1633: Opt-in keystrokes default OFF + Inspector SSOT settings with Undo/Redo.
        XCTAssertFalse(PersistedNativeSettingsDTO().recordingPrefs.keystrokeOverlayEnabled)
        XCTAssertFalse(controller.keystrokeSettings.showKeystrokes)
        let updatedKeystrokes = KeystrokeOverlaySettingsDTO(
            showKeystrokes: true,
            position: .topRight,
            size: .large,
            theme: .glass
        )
        controller.setKeystrokeSettings(updatedKeystrokes)
        XCTAssertEqual(controller.keystrokeSettings, updatedKeystrokes)
        controller.undo()
        XCTAssertFalse(controller.keystrokeSettings.showKeystrokes)
    }

    func testEditClipSecondClipUsesSourceDurationInsteadOfTimelineEnd() {
        let asset2 = AxcutAssetModel(
            id: "asset_2",
            kind: .video,
            label: "Clip 2",
            originalPath: "/tmp/clip2.mp4",
            proxyPath: nil,
            waveformPath: nil,
            durationSec: 6.0,
            sizeBytes: 1_500_000,
            video: AxcutAssetVideoModel(codec: "h264", width: 1920, height: 1080, fps: 30),
            audio: nil,
            cameraTrack: nil
        )
        let clip2 = AxcutClipModel(
            id: "clip_2",
            assetId: "asset_2",
            sourceStartSec: 0.0,
            sourceEndSec: nil,
            timelineStartSec: 8.0,
            timelineEndSec: 14.0,
            wordRefs: [],
            origin: .user,
            reason: "Second clip",
            cropRegion: nil,
            rotation: nil
        )

        // Must resolve 6.0s source duration (never timelineEndSec 14.0s).
        XCTAssertEqual(
            EditClipModalView.resolvedOriginalDurationSec(for: clip2, asset: asset2),
            6.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            EditClipModalView.resolvedSourceEndSec(for: clip2, asset: asset2),
            6.0,
            accuracy: 0.001
        )
        // Even without asset metadata, clipSpan (14.0 - 8.0 = 6.0) must be used instead of 14.0.
        XCTAssertEqual(
            EditClipModalView.resolvedOriginalDurationSec(for: clip2, asset: nil),
            6.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            EditClipModalView.resolvedSourceEndSec(for: clip2, asset: nil),
            6.0,
            accuracy: 0.001
        )

        // Trimmed 2nd clip preserves full asset duration as original max while keeping explicit sourceEndSec.
        let trimmedClip2 = AxcutClipModel(
            id: "clip_2_trimmed",
            assetId: "asset_2",
            sourceStartSec: 1.0,
            sourceEndSec: 5.0,
            timelineStartSec: 8.0,
            timelineEndSec: 12.0,
            wordRefs: [],
            origin: .user,
            reason: "Trimmed second clip",
            cropRegion: nil,
            rotation: nil
        )
        XCTAssertEqual(
            EditClipModalView.resolvedOriginalDurationSec(for: trimmedClip2, asset: asset2),
            6.0,
            accuracy: 0.001
        )
        XCTAssertEqual(
            EditClipModalView.resolvedSourceEndSec(for: trimmedClip2, asset: asset2),
            5.0,
            accuracy: 0.001
        )
    }
}

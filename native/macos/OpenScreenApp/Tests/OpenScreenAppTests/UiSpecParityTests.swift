import Foundation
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

        let wired: Set<String> = [
            // 1. Floating Recording HUD
            "hud.drag_handle",
            "hud.orient_toggle",
            "hud.source_picker",
            "hud.sys_audio_toggle",
            "hud.mic_toggle",
            "hud.cam_toggle",
            "hud.device_settings_btn",
            "hud.cursor_mode_toggle",
            "hud.record_btn",
            "hud.stop_btn",
            "hud.pause_btn",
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
            "hud.cam_bubble.controls",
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
            "menu.about",
            "menu.save_diagnostics",
            "menu.quit",
            "topbar.project_title",
            "topbar.mode_switcher",
            "topbar.undo",
            "topbar.redo",
            "topbar.presets_menu",
            "presets.crud_full",
            "topbar.update_btn",
            "topbar.export_btn",
            // 3. Media Tab
            "media.search_input",
            "media.import_btn",
            "media.record_cta",
            "media.card_grid",
            "media.card_add",
            "media.empty_state",
            // 4. Record Tab
            "rec.preview_canvas",
            "rec.source_select",
            "rec.sys_audio_toggle",
            "rec.mic_toggle",
            "rec.mic_device_select",
            "rec.mic_vu_meter",
            "rec.cam_toggle",
            "rec.cam_device_select",
            "rec.editable_cursor_toggle",
            "rec.countdown_toggle",
            "rec.folder_picker",
            "rec.add_to_project_toggle",
            "rec.start_btn",
            "rec.cancel_btn",
            // 5. Stage & Timeline
            "stage.canvas",
            "stage.empty_state",
            "stage.play_pause",
            "tl.auto_enhance_menu",
            "tl.add_trim",
            "tl.add_annotation",
            "tl.add_speed",
            "tl.add_zoom",
            "tl.split_clip",
            "tl.clear_timeline",
            "tl.lane.clips",
            "tl.lane.zoom",
            "tl.lane.trim",
            "tl.lane.speed",
            "tl.lane.annotations",
            "tl.lane.audio",
            // 6. Inspector, Transcript & Chat
            "rail.tabs_canonical",
            "fx.background",
            "fx.frame_and_polish",
            "lay.presets_and_transform",
            "lay.onnx_bg_mode",
            "aud.controls",
            "cur.controls",
            "cur.click_sound",
            "cur.types_override",
            "tr.continuous_editor",
            // 7. Modals
            "dlg.export.mp4_options",
            "dlg.export.post_actions",
            "dlg.settings.mcp",
            "dlg.settings.chat_ai",
            "dlg.settings.stt",
            "dlg.permissions",
            "dlg.about_and_update",
            // 8. Menu Bar Tray
            "tray.stop_recording",
            "tray.open",
            "tray.update_now",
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
}

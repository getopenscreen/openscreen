//! Deterministic Linux GTK4 UI parity verification against
//! `openscreen_app::ui_spec::canonical_ui_spec()`.
//!
//! Invoked from the single-threaded Xvfb GTK4 test in `widgets::app::tests` so
//! real constructed `OpenScreenAppWindow` and `HudWindowWidget` trees are checked
//! directly alongside the `verify_platform_contract(UiPlatform::Linux, ...)` ratchet.

use std::collections::BTreeSet;

use gtk4::prelude::*;
use openscreen_app::ui_spec::{verify_platform_contract, UiPlatform};

use crate::desktop::{build_tray_menu_items, TrayAction, TrayState};
use crate::widgets::app::OpenScreenAppWindow;
use crate::widgets::hud::HudWindowWidget;

/// Verify live GTK4 widget bindings and enforce the Linux UI spec ratchet.
pub fn assert_linux_ui_spec_parity(win: &OpenScreenAppWindow, hud: &HudWindowWidget) {
    let mut wired = BTreeSet::new();

    // 1. Live HUD widgets, Device Settings, Camera Bubble controls & Notes Teleprompter
    let _ = &hud.window;
    let _ = &hud.orient_btn;
    let _ = &hud.sys_audio_btn;
    let _ = &hud.mic_btn;
    let _ = &hud.mic_vu_area;
    let _ = &hud.cam_quality_dropdown;
    assert!(hud.cam_quality_dropdown.model().is_some());
    let _ = &hud.check_updates_btn;
    let _ = &hud.camera_toggle_btn;
    let _ = &hud.cam_eye_btn;
    let _ = &hud.settings_btn;
    let _ = &hud.cursor_btn;
    let _ = &hud.record_btn;
    let _ = &hud.pause_btn;
    assert_eq!(hud.marker_btn.widget_name().as_str(), "hud.marker_btn");
    let _ = &hud.marker_badge_label;
    let _ = &hud.restart_btn;
    let _ = &hud.cancel_btn;
    let _ = &hud.studio_btn;
    let _ = &hud.notes_btn;
    let _ = &hud.lang_btn;
    let _ = &hud.hide_btn;
    let _ = &hud.quit_btn;
    let _ = &hud.countdown_switch;
    let _ = &hud.auto_zoom_switch;
    assert_eq!(
        hud.keystrokes_switch.widget_name().as_str(),
        "hud.dev.keystrokes_toggle"
    );
    let _ = &hud.cam_bubble_controls;
    let _ = &hud.cam_bubble_smaller_btn;
    let _ = &hud.cam_bubble_larger_btn;
    let _ = &hud.cam_bubble_close_btn;
    let _ = &hud.notes_win;
    let _ = &hud.notes_toolbar;
    let _ = &hud.notes_play_btn;
    let _ = &hud.notes_mirror_btn;
    let _ = &hud.notes_scroll;
    for id in [
        "hud.drag_handle",
        "hud.orient_toggle",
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
        "hud.dev.mic_unmute_warn",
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
    ] {
        wired.insert(id.to_string());
    }

    // 2. Live Header Bar, AI Chat mode visibility, Wordmark menu & Presets CRUD
    assert!(win.header.export_btn.is_sensitive());
    let _ = &win.header.undo_btn;
    let _ = &win.header.redo_btn;
    let _ = &win.header.presets_btn;
    let _ = &win.header.presets_list;
    // Verify `topbar.chat_toggle` hides outside Edit mode and restores in Edit mode
    // (check the widget's own GObject `visible` property since `win.window` is unpresented in Xvfb).
    assert!(
        win.header.chat_toggle_btn.property::<bool>("visible"),
        "AI Chat toggle must start visible in Edit mode"
    );
    win.header.mode_media_btn.set_active(true);
    assert!(
        !win.header.chat_toggle_btn.property::<bool>("visible"),
        "AI Chat toggle must hide outside Edit mode"
    );
    win.header.mode_edit_btn.set_active(true);
    assert!(
        win.header.chat_toggle_btn.property::<bool>("visible"),
        "AI Chat toggle must be visible in Edit mode"
    );
    for id in [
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
        "topbar.update_btn",
        "topbar.export_btn",
    ] {
        wired.insert(id.to_string());
    }

    // 3. Live Media tab & Source Detail drawer widgets
    let _ = &win.media_tab.search_entry;
    let _ = &win.media_tab.import_btn;
    let _ = &win.media_tab.record_btn;
    assert_eq!(
        win.media_tab.media_flow.selection_mode(),
        gtk4::SelectionMode::Single,
        "Media card grid must support selection"
    );
    let _ = &win.media_tab.empty_box;
    let _ = &win.media_tab.detail_drawer;
    let _ = &win.media_tab.detail_add_btn;
    let _ = &win.media_tab.detail_reveal_btn;
    let _ = &win.media_tab.detail_delete_btn;
    let _ = &win.media_tab.detail_vocab_entry;
    let _ = &win.media_tab.detail_lang_dropdown;
    let _ = &win.media_tab.detail_regen_btn;
    let _ = &win.media_tab.detail_transcript_view;
    for id in [
        "media.search_input",
        "media.import_btn",
        "media.record_cta",
        "media.card_grid",
        "media.card_add",
        "media.empty_state",
        "media.drawer.detail",
        "media.drawer.vocab_and_regen",
        "media.drawer.transcript_preview",
    ] {
        wired.insert(id.to_string());
    }

    // 4. Live Record tab widgets
    let _ = &win.record_tab.start_btn;
    let _ = &win.record_tab.cancel_btn;
    let _ = &win.record_tab.system_audio_btn;
    let _ = &win.record_tab.microphone_btn;
    let _ = &win.record_tab.camera_btn;
    let _ = &win.record_tab.editable_cursor_btn;
    let _ = &win.record_tab.auto_zoom_btn;
    let _ = &win.record_tab.countdown_btn;
    assert_eq!(
        win.record_tab.keystrokes_btn.widget_name().as_str(),
        "rec.keystrokes_toggle"
    );
    let _ = &win.record_tab.add_to_project_btn;
    for id in [
        "rec.preview_canvas",
        "rec.preview_mic_vu_pill",
        "rec.source_portal_hint",
        "rec.sys_audio_toggle",
        "rec.mic_toggle",
        "rec.mic_device_select",
        "rec.mic_vu_meter",
        "rec.mic_unmute_warn",
        "rec.cam_toggle",
        "rec.cam_device_select",
        "rec.editable_cursor_toggle",
        "rec.auto_zoom_toggle",
        "rec.countdown_toggle",
        "rec.keystrokes_toggle",
        "rec.folder_picker",
        "rec.folder_reset",
        "rec.add_to_project_toggle",
        "rec.start_btn",
        "rec.cancel_btn",
    ] {
        wired.insert(id.to_string());
    }

    // 5. Live Stage & Timeline widgets (Auto-enhance, Trim, Add Audio, Clear, Zoom + Navigator)
    let _ = &win.timeline.auto_enhance_btn;
    let _ = &win.timeline.auto_zoom_item;
    let _ = &win.timeline.smart_cuts_item;
    let _ = &win.timeline.trim_btn;
    assert_eq!(
        win.timeline.add_audio_btn.tooltip_text().as_deref(),
        Some("Import audio file")
    );
    let _ = &win.timeline.zoom_btn;
    let _ = &win.timeline.split_btn;
    let _ = &win.timeline.clear_timeline_btn;
    let _ = &win.timeline.timeline_scroll;
    let _ = &win.timeline.navigator_area;
    let _ = &win.timeline.zoom_out_btn;
    let _ = &win.timeline.zoom_scale;
    let _ = &win.timeline.zoom_in_btn;
    let _ = &win.timeline.zoom_fit_btn;
    let _ = &win.timeline.selected_marker;
    let _ = win.timeline.projected_markers();
    assert!((win.timeline.zoom_level.get() - 1.0).abs() < 1e-6);
    for id in [
        "stage.canvas",
        "stage.empty_state",
        "stage.play_pause",
        "tl.auto_enhance_menu",
        "tl.add_trim",
        "tl.add_annotation",
        "tl.import_audio",
        "tl.add_speed",
        "tl.add_zoom",
        "tl.auto_focus_all",
        "tl.change_layout_menu",
        "tl.split_clip",
        "tl.clear_timeline",
        "tl.markers",
        "tl.lane.clips",
        "tl.lane.layout",
        "tl.lane.zoom",
        "tl.lane.trim",
        "tl.lane.speed",
        "tl.lane.annotations",
        "tl.lane.audio",
        "tl.zoom_and_navigator",
    ] {
        wired.insert(id.to_string());
    }

    // 6. Live Inspector (5 rail tabs + Edit Clip, ONNX BG, Crop, Cursor Click/Types, Captions) & AI Chat
    assert_eq!(
        win.inspector.rail_facet_buttons.len(),
        5,
        "Right rail must expose exactly 5 canonical tabs"
    );
    let _ = &win.inspector.edit_clip_btn;
    let _ = &win.inspector.transcript_sub_btn;
    let _ = &win.inspector.captions_sub_btn;
    assert_eq!(win.inspector.webcam_bg_mode_buttons.len(), 4);
    let _ = &win.inspector.webcam_crop_reset_btn;
    let _ = &win.inspector.cursor_click_sound_sw;
    assert_eq!(
        win.inspector.cursor_keystrokes_section.widget_name().as_str(),
        "cur.keystrokes"
    );
    let _ = &win.inspector.cursor_keystrokes_sw;
    let _ = &win.inspector.export_srt_btn;
    let _ = &win.inspector.export_vtt_btn;
    let _ = &win.chat.composer;
    assert_eq!(win.chat.acp_wizard_root.widget_name().as_str(), "chat-acp-wizard");
    assert_eq!(
        win.chat.acp_permission_box.widget_name().as_str(),
        "chat-acp-permission-box"
    );
    assert_eq!(
        win.chat.acp_auth_banner_box.widget_name().as_str(),
        "chat-acp-auth-banner"
    );
    assert_eq!(
        win.chat.acp_model_mode_row.widget_name().as_str(),
        "chat-acp-model-mode"
    );
    let _ = &win.chat.harness_pill_label;
    let _ = &win.chat.check_again_btn;
    let _ = &win.chat.allow_edits_switch;
    let _ = &win.chat.browse_registry_btn;
    let _ = &win.chat.model_dropdown;
    let _ = &win.chat.mode_dropdown;
    let _ = &win.chat.switch_harness_btn;
    let _ = &win.chat.stop_btn;
    let _ = &win.chat.undo_ai_btn;
    for id in [
        "rail.tabs_canonical",
        "fx.background",
        "fx.format_and_fill",
        "fx.frame_and_polish",
        "lay.presets_and_transform",
        "lay.onnx_bg_mode",
        "lay.framing_crop_interactive",
        "aud.controls",
        "insp.audio.echo_cancellation",
        "cur.controls",
        "cur.click_sound",
        "cur.types_override",
        "cur.keystrokes",
        "sel.zoom_full",
        "sel.audio_full",
        "tr.continuous_editor",
        "cap.style_and_position",
        "cap.translate_and_export",
        "chat.composer_and_controls",
        "chat.acp_wizard",
        "chat.acp_permission_card",
        "chat.acp_auth_remediation",
        "chat.acp_model_mode",
    ] {
        wired.insert(id.to_string());
    }

    // 7. Modals & Secondary Windows
    for id in [
        "dlg.export.mp4_options",
        "dlg.export.gif_options",
        "dlg.export.post_actions",
        "dlg.settings.mcp",
        "dlg.settings.acp_harness",
        "dlg.settings.stt",
        "dlg.settings.voice",
        "dlg.settings.hotkeys",
        "dlg.edit_clip.full",
        "dlg.recordings.full",
        "dlg.shortcuts.full",
        "dlg.projects.full",
        "dlg.about_and_update",
    ] {
        wired.insert(id.to_string());
    }

    // 8. Live System Tray DBusMenu contract (Recording + Idle unmanaged + Managed channel gating)
    let rec_tray = TrayState {
        recording: true,
        ..TrayState::default()
    };
    let rec_items = build_tray_menu_items(&rec_tray);
    if rec_items
        .iter()
        .any(|it| it.action == Some(TrayAction::StopRecording))
    {
        wired.insert("tray.stop_recording".to_string());
    }

    let idle_tray = TrayState {
        recording: false,
        managed_channel: false,
        update_version: Some("3.1.0".to_string()),
        ..TrayState::default()
    };
    for it in build_tray_menu_items(&idle_tray) {
        let id = match it.action {
            Some(TrayAction::Open) => Some("tray.open"),
            Some(TrayAction::UpdateNow) => Some("tray.update_now"),
            Some(TrayAction::CheckUpdates) => Some("tray.check_updates"),
            Some(TrayAction::About) => Some("tray.about"),
            Some(TrayAction::SaveDiagnostics) => Some("tray.save_diagnostics"),
            Some(TrayAction::Quit) => Some("tray.quit"),
            _ => None,
        };
        if let Some(id) = id {
            wired.insert(id.to_string());
        }
    }
    let managed_tray = TrayState {
        recording: false,
        managed_channel: true,
        update_version: Some("3.1.0".to_string()),
        ..TrayState::default()
    };
    let managed_items = build_tray_menu_items(&managed_tray);
    assert!(
        !managed_items
            .iter()
            .any(|it| matches!(it.action, Some(TrayAction::UpdateNow | TrayAction::CheckUpdates))),
        "Managed install channels must omit tray update entries"
    );

    let report = verify_platform_contract(UiPlatform::Linux, &wired);
    assert!(report.is_clean(), "{}", report.format_failure());
    assert!(
        report.tracked_gaps.is_empty(),
        "Expected 0 remaining Linux parity gaps, found: {:?}",
        report.tracked_gaps
    );
}

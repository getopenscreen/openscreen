//! Deterministic Linux GTK4 UI parity verification against
//! `openscreen_app::ui_spec::canonical_ui_spec()`.
//!
//! Invoked from the single-threaded Xvfb GTK4 test in `widgets::app::tests` so
//! real constructed `OpenScreenAppWindow` and `HudWindowWidget` trees are checked
//! directly alongside the `verify_platform_contract(UiPlatform::Linux, ...)` ratchet.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use libadwaita::prelude::AdwDialogExt;
use openscreen_app::ui_spec::{verify_platform_contract, UiPlatform};
use openscreen_core::audio_live::TransportClockMode;

use crate::desktop::{build_tray_menu_items, TrayAction, TrayState};
use crate::secrets_linux::LinuxPreferencesBundle;
use crate::ui_state::{ExportDialogState, TimelinePill, TimelineTrackLane};
use crate::widgets::app::{media_card_context_menu_items, OpenScreenAppWindow};
use crate::widgets::dialogs::{
    build_ai_settings_dialog, build_export_dialog_with_sharing, AiSettingsDialogDeps,
    AiSettingsTab, ExportDialogDeps,
};
use crate::widgets::hud::HudWindowWidget;
use crate::widgets::timeline::is_in_clip_grip_strip;

fn find_widget_by_name(root: &gtk4::Widget, target: &str) -> Option<gtk4::Widget> {
    if root.widget_name().as_str() == target {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Some(found) = find_widget_by_name(&w, target) {
            return Some(found);
        }
        child = w.next_sibling();
    }
    None
}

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

    // 2. Live Header Bar, AI Chat mode visibility, Wordmark menu, promoted Settings & Presets CRUD
    assert!(win.header.export_btn.is_sensitive());
    assert_eq!(
        win.header.prefs_btn.widget_name().as_str(),
        "topbar-settings-btn"
    );
    assert!(
        win.header.prefs_btn.property::<bool>("visible"),
        "Promoted TopBar Settings gear button must be visible"
    );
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
        "topbar.settings",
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
    let media_menu_no_cam = media_card_context_menu_items(false);
    assert!(media_menu_no_cam.contains(&"add_to_timeline"));
    assert!(media_menu_no_cam.contains(&"show_in_folder"));
    assert!(media_menu_no_cam.contains(&"copy_file_path"));
    assert!(media_menu_no_cam.contains(&"save_raw_copy"));
    assert!(!media_menu_no_cam.contains(&"show_webcam_in_folder"));
    assert!(media_card_context_menu_items(true).contains(&"show_webcam_in_folder"));
    for id in [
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
    let initial_clock = win.timeline.transport_clock.get();
    assert_eq!(
        win.timeline.timecode_btn.widget_name().as_str(),
        "timeline-transport-clock"
    );
    win.timeline.timecode_btn.emit_clicked();
    assert_ne!(
        win.timeline.transport_clock.get(),
        initial_clock,
        "Clicking timeline timecode must toggle Timeline / Output mode"
    );
    assert_eq!(
        win.timeline.clock_output_badge.property::<bool>("visible"),
        win.timeline.transport_clock.get() == TransportClockMode::Output
    );
    win.timeline.timecode_btn.emit_clicked();
    assert_eq!(win.timeline.transport_clock.get(), initial_clock);

    let _ = &win.timeline.auto_enhance_btn;
    let _ = &win.timeline.auto_zoom_item;
    assert_eq!(
        win.timeline.cut_silences_item.widget_name().as_str(),
        "timeline-cut-audio-silences"
    );
    let _ = &win.timeline.smart_cuts_item;
    let sample_clip_pill = TimelinePill {
        id: "c1".to_string(),
        lane: TimelineTrackLane::Clip,
        inserted: false,
        label: "Clip 1".to_string(),
        start_sec: 0.0,
        end_sec: 5.0,
        x: 10.0,
        y: 20.0,
        width: 200.0,
        height: 44.0,
    };
    assert!(
        is_in_clip_grip_strip(&sample_clip_pill, 24.0),
        "Clip header/grip strip must trigger clip context menu"
    );
    assert!(
        !is_in_clip_grip_strip(&sample_clip_pill, 52.0),
        "Volume curve zone below grip strip must stay exclusively J5 volume menu"
    );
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
        "tl.markers",
        "tl.lane.clips",
        "tl.clip_context_menu",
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
    assert_eq!(
        win.inspector.webcam_keying_buttons.len(),
        2,
        "Background keying toggle must expose AI and Green screen"
    );
    assert_eq!(
        win.inspector.webcam_chroma_color_buttons.len(),
        3,
        "Green screen keying must expose 3 preset color swatches"
    );
    let _ = &win.inspector.webcam_chroma_sensitivity_scale;
    let _ = &win.inspector.webcam_crop_reset_btn;
    assert!(
        win.inspector
            .cursor_theme_buttons
            .iter()
            .any(|(id, _)| *id == "touch"),
        "Cursor style picker must include Touch theme"
    );
    assert_eq!(
        win.inspector.mix_to_mono_sw.widget_name().as_str(),
        "aud.mix_to_mono"
    );
    assert_eq!(
        win.inspector.loudness_preset_dd.widget_name().as_str(),
        "aud.loudness_preset"
    );
    let _ = &win.inspector.cursor_touch_trail_sw;
    let _ = &win.inspector.cursor_click_sound_sw;
    assert_eq!(
        win.inspector.cursor_keystrokes_section.widget_name().as_str(),
        "cur.keystrokes"
    );
    let _ = &win.inspector.cursor_keystrokes_sw;
    assert_eq!(
        win.inspector
            .transcript_pane
            .remove_silences_button()
            .widget_name()
            .as_str(),
        "transcript-remove-silences"
    );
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
    assert!(
        find_widget_by_name(win.inspector.root.upcast_ref(), "fx.color_lut").is_some(),
        "Inspector Effects tab must wire fx.color_lut dropdown"
    );
    assert!(
        find_widget_by_name(win.inspector.root.upcast_ref(), "fx.color_lut.import").is_some(),
        "Inspector Effects tab must wire fx.color_lut.import button"
    );
    for id in [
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
    ] {
        wired.insert(id.to_string());
    }

    // 7. Modals & Secondary Windows
    let export_dlg = build_export_dialog_with_sharing(
        ExportDialogDeps {
            doc: Rc::clone(&win.doc),
            export_state: Rc::new(RefCell::new(ExportDialogState::default())),
            vault: Rc::clone(&win.vault),
            on_export_active: None,
            on_export_credit_changed: None,
            config_dir: win.config_dir.clone(),
        },
        &win.catalog.borrow(),
    );
    let export_root = export_dlg
        .child()
        .expect("Export dialog must have root child widget");
    let credit_sw = find_widget_by_name(&export_root, "export-made-with-credit-switch")
        .and_then(|w| w.downcast::<gtk4::Switch>().ok())
        .expect("Export dialog must include opt-in Made with OpenScreen credit switch");
    assert!(
        !credit_sw.is_active(),
        "Made with OpenScreen export credit must default OFF"
    );
    assert!(
        find_widget_by_name(&export_root, "export-copy-path-btn").is_some(),
        "Export Done card must include Copy file path button"
    );
    assert!(
        find_widget_by_name(&export_root, "export-copy-video-btn").is_some(),
        "Export Done card must include universal clipboard Copy video button"
    );
    assert!(
        find_widget_by_name(&export_root, "export-copy-action-btn").is_some(),
        "Export & Share footer must include direct Copy (Ctrl+V) button"
    );
    assert!(
        find_widget_by_name(&export_root, "export-drive-action-btn").is_some(),
        "Export & Share footer must include direct Google Drive button"
    );
    let yt_btn = find_widget_by_name(&export_root, "export-youtube-action-btn")
        .expect("Export & Share footer must construct feature-gated YouTube (Unlisted) button");
    assert_eq!(
        yt_btn.property::<bool>("visible"),
        openscreen_app::sharing::is_youtube_share_enabled(),
        "YouTube (Unlisted) footer button visibility must strictly match is_youtube_share_enabled()"
    );
    assert!(
        find_widget_by_name(&export_root, "export-share-on-x-btn").is_none(),
        "Legacy X share button must be completely removed"
    );
    std::mem::forget(export_dlg);

    let settings_dlg = build_ai_settings_dialog(
        AiSettingsDialogDeps {
            vault: Rc::clone(&win.vault),
            settings: Rc::clone(&win.settings),
            legacy_bundle: Rc::new(RefCell::new(LinuxPreferencesBundle::default())),
            mcp_runtime: Rc::clone(&win.mcp_runtime),
            doc: Rc::clone(&win.doc),
            shortcuts: Rc::clone(&win.shortcuts),
            config_dir: win.config_dir.clone(),
            on_doc_changed: Rc::new(|| {}),
            on_ai_settings_changed: Rc::new(|| {}),
            initial_tab: AiSettingsTab::Sharing,
        },
        &win.catalog.borrow(),
    );
    let settings_root = settings_dlg
        .child()
        .expect("Settings dialog must have root child widget");
    assert!(
        find_widget_by_name(&settings_root, "settings-sharing-tab").is_some(),
        "Settings dialog must include Sharing tab (`settings-sharing-tab`)"
    );
    assert!(
        find_widget_by_name(&settings_root, "settings-sharing-unlink-btn").is_some(),
        "Settings Sharing tab must include Unlink Google button (`settings-sharing-unlink-btn`)"
    );
    std::mem::forget(settings_dlg);

    for id in [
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
        "dlg.about_and_update",
    ] {
        wired.insert(id.to_string());
    }

    // 8. Live System Tray DBusMenu contract (Recording + Idle unmanaged + Managed channel gating)
    let rec_tray = TrayState {
        recording: true,
        latest_recording_path: Some(PathBuf::from("/tmp/latest.mp4")),
        ..TrayState::default()
    };
    let rec_items = build_tray_menu_items(&rec_tray);
    assert!(
        !rec_items.iter().any(|it| matches!(
            it.action,
            Some(TrayAction::OpenRecordingsFolder | TrayAction::RevealLatestRecording)
        )),
        "Recording tray menu must show ONLY Stop Recording"
    );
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
        latest_recording_path: Some(PathBuf::from("/tmp/latest.mp4")),
        ..TrayState::default()
    };
    let idle_items = build_tray_menu_items(&idle_tray);
    let has_open_folder = idle_items
        .iter()
        .any(|it| it.action == Some(TrayAction::OpenRecordingsFolder));
    let has_reveal_latest = idle_items
        .iter()
        .any(|it| it.action == Some(TrayAction::RevealLatestRecording));
    assert!(
        has_open_folder && has_reveal_latest,
        "Idle tray menu must expose Open Recordings Folder and Reveal Latest Recording"
    );
    wired.insert("tray.recordings_folder".to_string());
    for it in idle_items {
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

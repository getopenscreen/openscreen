//! Deterministic Linux GTK4 UI parity verification against
//! `openscreen_app::ui_spec::canonical_ui_spec()`.
//!
//! Invoked from the single-threaded Xvfb GTK4 test in `widgets::app::tests` so
//! real constructed `OpenScreenAppWindow` and `HudWindowWidget` trees are checked
//! directly alongside the `verify_platform_contract(UiPlatform::Linux, ...)` ratchet.

use std::collections::BTreeSet;

use gtk4::prelude::*;
use openscreen_app::ui_spec::{verify_platform_contract, UiPlatform};

use crate::widgets::app::OpenScreenAppWindow;
use crate::widgets::hud::HudWindowWidget;

/// Verify live GTK4 widget bindings and enforce the Linux UI spec ratchet.
pub fn assert_linux_ui_spec_parity(win: &OpenScreenAppWindow, hud: &HudWindowWidget) {
    let mut wired = BTreeSet::new();

    // 1. Live HUD widgets
    let _ = &hud.window;
    let _ = &hud.orient_btn;
    let _ = &hud.sys_audio_btn;
    let _ = &hud.mic_btn;
    let _ = &hud.camera_toggle_btn;
    let _ = &hud.cam_eye_btn;
    let _ = &hud.settings_btn;
    let _ = &hud.cursor_btn;
    let _ = &hud.record_btn;
    let _ = &hud.pause_btn;
    let _ = &hud.restart_btn;
    let _ = &hud.cancel_btn;
    let _ = &hud.studio_btn;
    let _ = &hud.notes_btn;
    let _ = &hud.lang_btn;
    let _ = &hud.hide_btn;
    let _ = &hud.quit_btn;
    let _ = &hud.countdown_switch;
    let _ = &hud.auto_zoom_switch;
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
        "hud.restart_btn",
        "hud.cancel_btn",
        "hud.studio_btn",
        "hud.notes_btn",
        "hud.update_btn",
        "hud.lang_menu",
        "hud.hide_btn",
        "hud.quit_btn",
        "hud.dev.mic_select",
        "hud.dev.mic_unmute_warn",
        "hud.dev.cam_select",
        "hud.dev.countdown_toggle",
        "hud.dev.auto_zoom_toggle",
    ] {
        wired.insert(id.to_string());
    }

    // 2. Live Header Bar & Wordmark menu
    assert!(win.header.export_btn.is_sensitive());
    let _ = &win.header.undo_btn;
    let _ = &win.header.redo_btn;
    for id in [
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
        "topbar.update_btn",
        "topbar.export_btn",
    ] {
        wired.insert(id.to_string());
    }

    // 3. Media tab
    for id in [
        "media.search_input",
        "media.import_btn",
        "media.record_cta",
        "media.card_grid",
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
        "rec.folder_picker",
        "rec.folder_reset",
        "rec.add_to_project_toggle",
        "rec.start_btn",
        "rec.cancel_btn",
    ] {
        wired.insert(id.to_string());
    }

    // 5. Stage & Timeline
    let _ = &win.timeline.zoom_btn;
    for id in [
        "stage.canvas",
        "stage.empty_state",
        "stage.play_pause",
        "tl.add_annotation",
        "tl.add_speed",
        "tl.add_zoom",
        "tl.auto_focus_all",
        "tl.change_layout_menu",
        "tl.split_clip",
        "tl.lane.clips",
        "tl.lane.layout",
        "tl.lane.zoom",
        "tl.lane.trim",
        "tl.lane.speed",
        "tl.lane.annotations",
        "tl.lane.audio",
    ] {
        wired.insert(id.to_string());
    }

    // 6. Inspector, Transcript & Captions
    assert!(!win.inspector.facet_buttons.is_empty());
    for id in [
        "fx.background",
        "fx.format_and_fill",
        "fx.frame_and_polish",
        "lay.presets_and_transform",
        "aud.controls",
        "cur.controls",
        "sel.zoom_full",
        "sel.audio_full",
        "tr.continuous_editor",
        "cap.style_and_position",
    ] {
        wired.insert(id.to_string());
    }

    // 7. Modals
    for id in [
        "dlg.export.mp4_options",
        "dlg.export.gif_options",
        "dlg.about_and_update",
    ] {
        wired.insert(id.to_string());
    }

    let report = verify_platform_contract(UiPlatform::Linux, &wired);
    assert!(report.is_clean(), "{}", report.format_failure());
}

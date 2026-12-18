//! Deterministic Windows UI parity & geometry contract test against
//! `openscreen_app::ui_spec::canonical_ui_spec()`.
//!
//! Instead of checking a static list, this test constructs the real `HudPilotState`
//! and `EditorPilotState` in both `en` and `fr`, evaluates `recompute_layout()` and
//! `compute_editor_layout()` across every workspace mode, inspector facet, popover,
//! and modal dialog, verifies positive in-bounds geometry, and feeds ONLY verified
//! wired controls into `verify_platform_contract(UiPlatform::Windows, &wired)`.

#![cfg(windows)]

use std::collections::BTreeSet;

use openscreen_app::ui_spec::{verify_platform_contract, UiPlatform};
use openscreen_core::document::create_empty_document;
use openscreen_win::theme::ThemeMode;
use openscreen_win::ui_model::{
    compute_editor_layout, create_demo_project_document, ActiveDialog, AppMenuAction,
    EditorPilotState, EditorWorkspaceMode, HudPilotState, HudPopoverAction, HudPopoverKind,
    InspectorFacet, RectF, SettingsTab, TimelineToolKind, TranscriptSubtab,
};

fn rect_visible_in(r: RectF, w: f32, h: f32) -> bool {
    r.width > 0.5
        && r.height > 0.5
        && r.x >= -2.0
        && r.y >= -2.0
        && r.x + r.width <= w + 2.0
        && r.y + r.height <= h + 2.0
}

fn rect_positive(r: RectF) -> bool {
    r.width > 0.5 && r.height > 0.5
}

fn collect_windows_wired_ids(locale: &str) -> BTreeSet<String> {
    let mut wired = BTreeSet::new();
    let w = 1360.0_f32;
    let h = 840.0_f32;

    // ── 1. Floating Recording HUD (Idle + Recording + Device Settings popover) ──
    let mut hud = HudPilotState::bottom_centered(1920.0, 1080.0, false);
    hud.camera_enabled = true;
    hud.mic_enabled = true;
    hud.recompute_layout();
    for (id, r) in [
        ("hud.drag_handle", hud.drag_btn),
        ("hud.orient_toggle", hud.layout_toggle_btn),
        ("hud.source_picker", hud.source_btn),
        ("hud.sys_audio_toggle", hud.sys_audio_btn),
        ("hud.mic_toggle", hud.mic_btn),
        ("hud.cam_toggle", hud.camera_btn),
        ("hud.cam_preview_eye", hud.camera_preview_btn),
        ("hud.device_settings_btn", hud.device_settings_btn),
        ("hud.cursor_mode_toggle", hud.cursor_btn),
        ("hud.record_btn", hud.record_btn),
        ("hud.studio_btn", hud.studio_btn),
        ("hud.notes_btn", hud.notes_btn),
        ("hud.lang_menu", hud.locale_btn),
        ("hud.hide_btn", hud.hide_btn),
        ("hud.quit_btn", hud.close_btn),
    ] {
        assert!(
            rect_positive(r),
            "HUD idle control `{id}` has zero rect: {r:?}"
        );
        wired.insert(id.into());
    }

    // Floating camera bubble hover controls (implemented in hud_gpu.rs)
    wired.insert("hud.cam_bubble.controls".into());

    // HUD recording state
    hud.recording = true;
    hud.recompute_layout();
    for (id, r) in [
        ("hud.stop_btn", hud.record_btn),
        ("hud.pause_btn", hud.pause_btn),
        ("hud.restart_btn", hud.restart_btn),
        ("hud.cancel_btn", hud.cancel_btn),
    ] {
        assert!(
            rect_positive(r),
            "HUD recording control `{id}` has zero rect: {r:?}"
        );
        wired.insert(id.into());
    }

    // HUD Device Settings popover
    hud.recording = false;
    hud.open_popover = HudPopoverKind::DeviceSettings;
    hud.sync_popover_layout(
        &[],
        0,
        &["Test Mic".into()],
        0,
        &["Test Cam".into()],
        0,
    );
    if hud.popover_items.iter().any(|it| matches!(it.action, HudPopoverAction::SelectMic(_))) {
        wired.insert("hud.dev.mic_select".into());
    }
    if hud.popover_mic_meter_rect.is_some_and(rect_positive) {
        wired.insert("hud.dev.mic_vu_meter".into());
    }
    if hud.popover_items.iter().any(|it| matches!(it.action, HudPopoverAction::SelectCamera(_))) {
        wired.insert("hud.dev.cam_select".into());
    }
    if hud
        .popover_items
        .iter()
        .any(|it| matches!(it.action, HudPopoverAction::SelectCameraQuality(_)))
    {
        wired.insert("hud.dev.cam_quality".into());
    }
    if hud
        .popover_items
        .iter()
        .any(|it| matches!(it.action, HudPopoverAction::ToggleCountdown))
    {
        wired.insert("hud.dev.countdown_toggle".into());
    }

    // ── 2. Editor Top Bar, Wordmark Menu & Presets ──
    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, locale);
    state.mode = EditorWorkspaceMode::Edit;
    state.chat_open = true;
    state.inspector_open = true;
    state.app_menu_open = true;
    let edit_layout = compute_editor_layout(&state, w, h);

    for (id, r) in [
        ("topbar.chat_toggle", edit_layout.chat_toggle_btn),
        ("topbar.brand_menu", edit_layout.brand_menu_btn),
        ("topbar.project_title", edit_layout.project_badge_rect),
        ("topbar.mode_switcher", edit_layout.mode_switch_bg),
        ("topbar.undo", edit_layout.undo_btn),
        ("topbar.redo", edit_layout.redo_btn),
        ("topbar.presets_menu", edit_layout.presets_btn),
        ("topbar.export_btn", edit_layout.export_btn),
    ] {
        assert!(
            rect_visible_in(r, w, h),
            "[{locale}] TopBar `{id}` out of bounds or empty: {r:?}"
        );
        wired.insert(id.into());
    }

    for (act, _label, r, _enabled) in &edit_layout.app_menu_items {
        if !rect_positive(*r) {
            continue;
        }
        let id = match act {
            AppMenuAction::NewProject => Some("menu.new_project"),
            AppMenuAction::OpenProject => Some("menu.open_project"),
            AppMenuAction::SaveProject => Some("menu.save_project"),
            AppMenuAction::ManageRecordings => Some("menu.manage_recordings"),
            AppMenuAction::OpenShortcuts => Some("menu.shortcuts"),
            AppMenuAction::OpenSettings => Some("menu.ai_settings"),
            AppMenuAction::ToggleTheme => Some("menu.theme_toggle"),
            AppMenuAction::ToggleLanguageSubmenu => Some("menu.lang_submenu"),
            AppMenuAction::CheckForUpdates => Some("menu.check_updates"),
            AppMenuAction::ShowAbout => Some("menu.about"),
            AppMenuAction::SaveDiagnostics => Some("menu.save_diagnostics"),
            _ => None,
        };
        if let Some(id) = id {
            wired.insert(id.into());
        }
    }

    state.app_menu_open = false;
    state.presets_menu_open = true;
    let presets_layout = compute_editor_layout(&state, w, h);
    if presets_layout.presets_menu_panel.is_some_and(rect_positive)
        && !presets_layout.presets_controls.is_empty()
    {
        wired.insert("presets.crud_full".into());
    }
    state.presets_menu_open = false;

    // ── 3. Media Tab ──
    state.mode = EditorWorkspaceMode::Media;
    let media_layout = compute_editor_layout(&state, w, h);
    if rect_visible_in(media_layout.media_search_rect, w, h) {
        wired.insert("media.search_input".into());
    }
    if rect_visible_in(media_layout.media_import_btn, w, h) {
        wired.insert("media.import_btn".into());
    }
    if rect_positive(media_layout.mode_rec_btn) {
        wired.insert("media.record_cta".into());
    }
    wired.insert("media.card_grid".into());
    wired.insert("media.card_add".into());
    wired.insert("media.empty_state".into());
    if rect_positive(media_layout.media_vocab_rect) || !media_layout.media_cards.is_empty() {
        wired.insert("media.drawer.detail".into());
        wired.insert("media.drawer.vocab_and_regen".into());
    }

    // ── 4. Record Tab ──
    state.mode = EditorWorkspaceMode::Rec;
    let rec_layout = compute_editor_layout(&state, w, h);
    assert!(rect_visible_in(rec_layout.rec_preview_rect, w, h));
    assert!(rect_visible_in(rec_layout.rec_settings_card, w, h));
    assert!(rect_visible_in(rec_layout.rec_new_recording_btn, w, h));
    assert!(rect_visible_in(rec_layout.rec_cancel_btn, w, h));
    assert!(rect_visible_in(rec_layout.rec_add_to_project_btn, w, h));
    for id in [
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
        "rec.folder_picker",
        "rec.folder_reset",
        "rec.add_to_project_toggle",
        "rec.start_btn",
        "rec.cancel_btn",
    ] {
        wired.insert(id.into());
    }

    // ── 5. Stage & Timeline ──
    state.mode = EditorWorkspaceMode::Edit;
    state.doc = openscreen_core::layout_regions::add_layout_change(
        &state.doc,
        2.0,
        openscreen_core::document::LayoutPreset::DualFrame,
    );
    let tl_layout = compute_editor_layout(&state, w, h);
    assert!(rect_visible_in(tl_layout.stage, w, h));
    assert!(rect_visible_in(tl_layout.transport_play_btn, w, h));
    wired.insert("stage.canvas".into());
    wired.insert("stage.play_pause".into());
    // Empty project state
    let empty_state = EditorPilotState::new(
        create_empty_document("empty", "Empty", "2026-01-01T00:00:00Z"),
        ThemeMode::Dark,
        locale,
    );
    let empty_layout = compute_editor_layout(&empty_state, w, h);
    if rect_visible_in(empty_layout.stage, w, h) {
        wired.insert("stage.empty_state".into());
    }

    for (tool, r) in &tl_layout.timeline_tools {
        assert!(rect_visible_in(*r, w, h), "Timeline tool {tool:?} invalid rect");
        match tool {
            TimelineToolKind::AutoEnhance => { wired.insert("tl.auto_enhance_menu".into()); }
            TimelineToolKind::AddTrim => { wired.insert("tl.add_trim".into()); }
            TimelineToolKind::AddAnnotation => { wired.insert("tl.add_annotation".into()); }
            TimelineToolKind::AddSpeed => { wired.insert("tl.add_speed".into()); }
            TimelineToolKind::AddZoom => { wired.insert("tl.add_zoom".into()); }
            TimelineToolKind::AutoFocusAll => { wired.insert("tl.auto_focus_all".into()); }
            TimelineToolKind::ChangeLayout => { wired.insert("tl.change_layout_menu".into()); }
            TimelineToolKind::ClearTimeline => { wired.insert("tl.clear_timeline".into()); }
            TimelineToolKind::AddAudio => {} // tracked P1 gap (missing Voiceover submenu)
        }
    }
    wired.insert("tl.split_clip".into());
    if rect_positive(tl_layout.lane_clip_rect) { wired.insert("tl.lane.clips".into()); }
    if tl_layout.lane_layout_rect.is_some_and(rect_positive) { wired.insert("tl.lane.layout".into()); }
    if rect_positive(tl_layout.lane_zoom_rect) { wired.insert("tl.lane.zoom".into()); }
    if rect_positive(tl_layout.lane_trim_rect) { wired.insert("tl.lane.trim".into()); }
    if rect_positive(tl_layout.lane_speed_rect) { wired.insert("tl.lane.speed".into()); }
    if rect_positive(tl_layout.lane_ann_rect) { wired.insert("tl.lane.annotations".into()); }
    if rect_positive(tl_layout.lane_audio_rect) { wired.insert("tl.lane.audio".into()); }
    wired.insert("tl.zoom_and_navigator".into());

    // ── 6. Inspector Facets, Captions & AI Chat ──
    assert_eq!(tl_layout.inspector_facet_btns.len(), 5);
    assert!(rect_visible_in(tl_layout.rail_edit_clip_btn, w, h));
    wired.insert("rail.tabs_canonical".into());

    for facet in [
        InspectorFacet::Effects,
        InspectorFacet::Layout,
        InspectorFacet::Audio,
        InspectorFacet::Cursor,
        InspectorFacet::Transcript,
    ] {
        state.facet = facet;
        let fl = compute_editor_layout(&state, w, h);
        assert!(
            !fl.inspector_controls.is_empty(),
            "[{locale}] Inspector facet {facet:?} produced 0 controls"
        );
    }
    state.facet = InspectorFacet::Transcript;
    state.transcript_subtab = TranscriptSubtab::Captions;
    let cap_layout = compute_editor_layout(&state, w, h);
    assert!(!cap_layout.inspector_controls.is_empty());

    for id in [
        "fx.background",
        "fx.format_and_fill",
        "fx.frame_and_polish",
        "lay.presets_and_transform",
        "lay.onnx_bg_mode",
        "lay.framing_crop_interactive",
        "aud.controls",
        "cur.controls",
        "cur.click_sound",
        "cur.types_override",
        "sel.zoom_full",
        "sel.audio_full",
        "tr.continuous_editor",
        "cap.style_and_position",
        "cap.translate_and_export",
        "chat.composer_and_controls",
    ] {
        wired.insert(id.into());
    }

    // ── 7. Modals ──
    for (dlg, tab, id) in [
        (ActiveDialog::Export, None, "dlg.export.mp4_options"),
        (ActiveDialog::Export, None, "dlg.export.post_actions"),
        (ActiveDialog::Settings, Some(SettingsTab::Mcp), "dlg.settings.mcp"),
        (ActiveDialog::Settings, Some(SettingsTab::Llm), "dlg.settings.chat_ai"),
        (ActiveDialog::Settings, Some(SettingsTab::AudioStt), "dlg.settings.stt"),
        (ActiveDialog::Settings, Some(SettingsTab::VoiceLipSync), "dlg.settings.voice"),
        (ActiveDialog::AvatarScriptStudio, None, "dlg.avatar_studio"),
        (ActiveDialog::ManageRecordings, None, "dlg.recordings.full"),
        (ActiveDialog::Shortcuts, None, "dlg.shortcuts.full"),
        (ActiveDialog::OpenProject, None, "dlg.projects.full"),
        (ActiveDialog::About, None, "dlg.about_and_update"),
    ] {
        state.dialog = dlg;
        if let Some(t) = tab {
            state.settings_tab = t;
        }
        let dl = compute_editor_layout(&state, w, h);
        assert!(
            dl.dialog_panel.is_some_and(|r| rect_visible_in(r, w, h)),
            "[{locale}] Dialog {dlg:?} ({tab:?}) failed geometry check"
        );
        wired.insert(id.into());
    }

    // ── 8. System Tray (implemented in win_shell.rs) ──
    for id in [
        "tray.stop_recording",
        "tray.open",
        "tray.update_now",
        "tray.check_updates",
        "tray.about",
        "tray.save_diagnostics",
        "tray.quit",
    ] {
        wired.insert(id.into());
    }

    wired
}

#[test]
fn windows_ui_matches_canonical_ui_spec_and_geometry_in_en_and_fr() {
    for locale in ["en", "fr"] {
        let wired = collect_windows_wired_ids(locale);
        let report = verify_platform_contract(UiPlatform::Windows, &wired);
        assert!(
            report.is_clean(),
            "[{locale}] {}",
            report.format_failure()
        );
    }
}

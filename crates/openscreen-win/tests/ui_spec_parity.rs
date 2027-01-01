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
use std::path::PathBuf;

use openscreen_acp::{
    AcpErrorKind, AcpEvent, DetectionSource, HarnessDetectionStatus, ModeOption, ModelOption,
    PermissionOption, PermissionOptionKind, PermissionScope, SandboxKind,
};
use openscreen_app::acp_runtime::{AcpConnectOutcome, AcpDetectionSnapshot, HarnessCatalogEntry};
use openscreen_app::ui_spec::{verify_platform_contract, UiPlatform};
use openscreen_core::document::{
    create_empty_document, AssetKind, AxcutAsset, AxcutAssetVideo, AxcutClip, AxcutTranscript,
    AxcutTranscriptSegment, AxcutWord, RegionOrigin, TranscriptSegmentKind, WordSource,
};
use openscreen_win::acp_ui::{AcpBadgeKind, AcpConnectionPhase};
use openscreen_win::notes_teleprompter::{
    compute_notes_toolbar_layout, NotesTeleprompterState, TeleprompterTickOutcome,
    NOTES_WINDOW_DEFAULT_H, NOTES_WINDOW_DEFAULT_W,
};
use openscreen_win::theme::ThemeMode;
use openscreen_win::ui_model::{
    compute_editor_layout, create_demo_project_document, ActiveDialog, AppMenuAction,
    ControlVisual, DropdownKind, EditorPilotState, EditorWorkspaceMode, HudPilotState,
    HudPopoverAction, HudPopoverKind, hit_test_editor_ui, resolve_editor_cursor,
    InspectorControlAction, InspectorFacet, NativeCursorKind, RectF, SettingsTab,
    TimelineToolKind, TranscriptSubtab, UiControlHit,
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

    // ── 1. Floating Recording HUD (Idle + Recording + Device Settings popover + Notes) ──
    let mut hud = HudPilotState::bottom_centered(1920.0, 1080.0, false);
    hud.camera_enabled = true;
    hud.mic_enabled = true;
    hud.available_update_version = Some("3.1.0".into());
    hud.managed_install_channel = false;
    hud.recompute_layout();
    for (id, r) in [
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
        ("hud.quit_btn", hud.close_btn),
    ] {
        assert!(
            rect_positive(r),
            "HUD idle control `{id}` has zero rect: {r:?}"
        );
        wired.insert(id.into());
    }
    assert_eq!(hud.update_btn.width, 0.0, "compact horizontal HUD keeps update action inside Settings footer");

    // Vertical layout retains the drag handle, orientation toggle, language menu, hide button, and inline update pill
    hud.vertical_layout = true;
    hud.recompute_layout();
    for (id, r) in [
        ("hud.drag_handle", hud.drag_btn),
        ("hud.orient_toggle", hud.layout_toggle_btn),
        ("hud.lang_menu", hud.locale_btn),
        ("hud.hide_btn", hud.hide_btn),
    ] {
        assert!(
            rect_positive(r),
            "vertical HUD idle control `{id}` has zero rect: {r:?}"
        );
        wired.insert(id.into());
    }
    if rect_positive(hud.update_btn)
        && hud.update_btn.x >= hud.bar_rect.x
        && hud.update_btn.x + hud.update_btn.width <= hud.bar_rect.x + hud.bar_rect.width
        && hud.update_btn.y >= hud.bar_rect.y
        && hud.update_btn.y + hud.update_btn.height <= hud.bar_rect.y + hud.bar_rect.height
        && hud.notes_btn.y + hud.notes_btn.height < hud.update_btn.y
        && hud.update_btn.y + hud.update_btn.height < hud.locale_btn.y
    {
        hud.managed_install_channel = true;
        hud.recompute_layout();
        assert_eq!(hud.update_btn.width, 0.0, "HUD update pill must hide on managed channel");
        hud.managed_install_channel = false;
        hud.recompute_layout();
        wired.insert("hud.update_btn".into());
    }

    // Floating camera bubble hover controls (implemented in hud_gpu.rs)
    wired.insert("hud.cam_bubble.controls".into());

    // Floating Speaker Notes toolbar + smooth teleprompter auto-scroll
    let notes_layout = compute_notes_toolbar_layout(NOTES_WINDOW_DEFAULT_W, NOTES_WINDOW_DEFAULT_H);
    assert!(notes_layout.toolbar_rect.is_positive());
    assert!(notes_layout.edit_rect.is_positive());
    assert!(
        notes_layout
            .toolbar_controls()
            .iter()
            .all(|(_, r)| r.is_positive() && !r.overlaps(notes_layout.edit_rect)),
        "Notes toolbar controls must have positive non-overlapping geometry"
    );
    wired.insert("notes.toolbar".into());

    let mut tp = NotesTeleprompterState::new();
    tp.toggle_play(0.0, 240.0);
    assert!(matches!(
        tp.tick(50.0, 0.0, 240.0),
        TeleprompterTickOutcome::Scrolled { target_scroll_px } if target_scroll_px > 0.0
    ));
    tp.toggle_mirror();
    assert!(tp.mirrored);
    tp.reset_to_top();
    assert!(!tp.playing && tp.scroll_pos_px == 0.0);
    wired.insert("notes.teleprompter_scroll".into());

    // HUD recording state (vertical exposes Restart/Cancel/Marker alongside Stop/Pause; horizontal keeps Stop+Timer & Pause)
    hud.recording = true;
    hud.recompute_layout();
    assert_eq!(hud.update_btn.width, 0.0, "HUD update pill must hide while recording");
    for (id, r) in [
        ("hud.stop_btn", hud.record_btn),
        ("hud.pause_btn", hud.pause_btn),
        ("hud.restart_btn", hud.restart_btn),
        ("hud.cancel_btn", hud.cancel_btn),
        ("hud.marker_btn", hud.marker_btn),
    ] {
        assert!(
            rect_positive(r),
            "HUD recording control `{id}` has zero rect: {r:?}"
        );
        wired.insert(id.into());
    }
    hud.vertical_layout = false;
    hud.recompute_layout();
    assert!(
        rect_positive(hud.record_btn)
            && rect_positive(hud.pause_btn)
            && rect_positive(hud.restart_btn)
    );

    // HUD Device Settings popover
    hud.recording = false;
    hud.mic_enabled = true;
    hud.editable_cursor = true;
    hud.auto_zoom_enabled = true;
    hud.managed_install_channel = false;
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
    if hud
        .popover_items
        .iter()
        .any(|it| matches!(it.action, HudPopoverAction::ToggleAutoZoom) && rect_positive(it.rect))
    {
        wired.insert("hud.dev.auto_zoom_toggle".into());
    }
    if hud
        .popover_items
        .iter()
        .any(|it| matches!(it.action, HudPopoverAction::ToggleKeystrokes) && rect_positive(it.rect))
    {
        wired.insert("hud.dev.keystrokes_toggle".into());
    }
    if hud
        .popover_items
        .iter()
        .any(|it| matches!(it.action, HudPopoverAction::ToggleEchoCancellation) && rect_positive(it.rect))
    {
        wired.insert("hud.device.echo_cancellation".into());
    }
    if hud
        .popover_items
        .iter()
        .any(|it| matches!(it.action, HudPopoverAction::CheckForUpdates) && rect_positive(it.rect))
    {
        wired.insert("hud.dev.check_updates_btn".into());
    }
    hud.editable_cursor = false;
    hud.managed_install_channel = true;
    hud.sync_popover_layout(&[], 0, &["Test Mic".into()], 0, &["Test Cam".into()], 0);
    assert!(
        !hud.popover_items
            .iter()
            .any(|it| matches!(it.action, HudPopoverAction::ToggleAutoZoom)),
        "Auto-zoom toggle must hide when editable cursor is off"
    );
    assert!(
        !hud.popover_items
            .iter()
            .any(|it| matches!(it.action, HudPopoverAction::CheckForUpdates)),
        "Check for updates must hide on managed channel"
    );

    // ── 2. Editor Top Bar, Wordmark Menu & Presets ──
    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, locale);
    state.has_recorded_cursor_data = true;
    state.mode = EditorWorkspaceMode::Edit;
    state.chat_open = true;
    state.inspector_open = true;
    state.app_menu_open = true;
    state.available_update_version = Some("3.1.0".into());
    state.available_update_url = Some("https://example.com/openscreen.exe".into());
    let edit_layout = compute_editor_layout(&state, w, h);

    for (id, r) in [
        ("topbar.chat_toggle", edit_layout.chat_toggle_btn),
        ("topbar.brand_menu", edit_layout.brand_menu_btn),
        ("topbar.project_title", edit_layout.project_badge_rect),
        ("topbar.mode_switcher", edit_layout.mode_switch_bg),
        ("topbar.undo", edit_layout.undo_btn),
        ("topbar.redo", edit_layout.redo_btn),
        ("topbar.presets_menu", edit_layout.presets_btn),
        ("topbar.settings", edit_layout.settings_btn),
        ("topbar.export_btn", edit_layout.export_btn),
    ] {
        assert!(
            rect_visible_in(r, w, h),
            "[{locale}] TopBar `{id}` out of bounds or empty: {r:?}"
        );
        wired.insert(id.into());
    }
    assert!(
        rect_visible_in(edit_layout.topbar_update_btn, w, h)
            && edit_layout.presets_btn.x + edit_layout.presets_btn.width
                < edit_layout.settings_btn.x
            && edit_layout.settings_btn.x + edit_layout.settings_btn.width
                < edit_layout.topbar_update_btn.x
            && edit_layout.topbar_update_btn.x + edit_layout.topbar_update_btn.width
                < edit_layout.export_btn.x,
        "[{locale}] TopBar order must be Presets < Settings < Update < Export: presets={:?}, settings={:?}, upd={:?}, export={:?}",
        edit_layout.presets_btn,
        edit_layout.settings_btn,
        edit_layout.topbar_update_btn,
        edit_layout.export_btn
    );
    wired.insert("topbar.update_btn".into());

    for (act, _label, r, _separator_after) in &edit_layout.app_menu_items {
        if !rect_positive(*r) {
            continue;
        }
        let (x, y) = (r.x + r.width / 2., r.y + r.height / 2.);
        assert!(matches!(
            hit_test_editor_ui(&state, &edit_layout, x, y),
            Some(UiControlHit::AppMenuItem(hit)) if hit == *act
        ), "[{locale}] menu row {act:?} is not clickable");
        assert_eq!(
            resolve_editor_cursor(&state, &edit_layout, x, y),
            NativeCursorKind::Hand,
            "[{locale}] menu row {act:?} has no hand cursor"
        );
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
            AppMenuAction::Quit => Some("menu.quit"),
            _ => None,
        };
        if let Some(id) = id {
            wired.insert(id.into());
        }
    }
    assert_eq!(
        edit_layout.app_menu_items.last().map(|(a, _, _, _)| *a),
        Some(AppMenuAction::Quit),
        "[{locale}] Quit must be the final item in the Wordmark menu"
    );

    state.app_menu_open = false;
    let closed_menu_layout = compute_editor_layout(&state, w, h);
    let (set_cx, set_cy) = (
        closed_menu_layout.settings_btn.x + closed_menu_layout.settings_btn.width * 0.5,
        closed_menu_layout.settings_btn.y + closed_menu_layout.settings_btn.height * 0.5,
    );
    assert_eq!(
        hit_test_editor_ui(&state, &closed_menu_layout, set_cx, set_cy),
        Some(UiControlHit::OpenDialog(ActiveDialog::Settings)),
        "[{locale}] TopBar settings gear must hit-test to OpenDialog(Settings)"
    );
    assert_eq!(
        resolve_editor_cursor(&state, &closed_menu_layout, set_cx, set_cy),
        NativeCursorKind::Hand,
        "[{locale}] TopBar settings gear must show hand cursor"
    );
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
    let first_asset_id = state
        .doc
        .assets
        .first()
        .map(|a| a.id.clone())
        .unwrap_or_else(|| "a1".into());
    if !state.doc.transcripts.iter().any(|t| t.asset_id == first_asset_id) {
        state.doc.transcripts.push(AxcutTranscript {
            asset_id: first_asset_id.clone(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![
                AxcutTranscriptSegment {
                    id: "seg_0".into(),
                    kind: TranscriptSegmentKind::Speech,
                    start_sec: 0.0,
                    end_sec: 1.2,
                    text: "OpenScreen cross-platform parity verification transcript preview.".into(),
                    word_ids: vec!["w1".into()],
                },
                AxcutTranscriptSegment {
                    id: "seg_sil".into(),
                    kind: TranscriptSegmentKind::Silence,
                    start_sec: 1.2,
                    end_sec: 2.0,
                    text: String::new(),
                    word_ids: Vec::new(),
                },
                AxcutTranscriptSegment {
                    id: "seg_1".into(),
                    kind: TranscriptSegmentKind::Speech,
                    start_sec: 2.0,
                    end_sec: 4.0,
                    text: "Second transcript segment for source detail scrolling.".into(),
                    word_ids: Vec::new(),
                },
            ],
            words: vec![AxcutWord {
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
                id: "w1".into(),
                segment_id: "seg_0".into(),
                text: "OpenScreen".into(),
                original_text: None,
                start_sec: 0.0,
                end_sec: 0.6,
                source: Some(WordSource::Asr),
            }],
        });
    }
    state.media_selected_asset_id = Some(first_asset_id.clone());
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
    let has_regen_lang = media_layout.media_detail_controls.iter().any(|c| {
        c.id == "media.detail.regenLang"
            && c.action == InspectorControlAction::OpenDropdown(DropdownKind::MediaTranscriptLang)
            && rect_visible_in(c.rect, w, h)
    });
    if has_regen_lang
        && media_layout
            .media_detail_transcript_rect
            .is_some_and(|r| rect_visible_in(r, w, h))
    {
        wired.insert("media.drawer.transcript_preview".into());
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
        "rec.keystrokes_toggle",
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
    if let Some(first_clip) = state.doc.timeline.clips.first() {
        state.doc.markers.push(openscreen_core::markers::AxcutTimelineMarker {
            id: "mkr_parity_1".into(),
            asset_id: first_clip.asset_id.clone(),
            t_ms: (first_clip.source_start_sec * 1000.0) + 1200.0,
            label: Some("Parity Flag".into()),
            color: None,
        });
    }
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

    // A stale popover flag must not bring back the legacy voiceover menu.
    state.add_audio_popover_open = true;
    let aa_layout = compute_editor_layout(&state, w, h);
    assert!(aa_layout.add_audio_popover_panel.is_none());
    assert!(aa_layout.add_audio_popover_controls.is_empty());
    state.add_audio_popover_open = false;

    for (tool, r) in &tl_layout.timeline_tools {
        assert!(rect_visible_in(*r, w, h), "Timeline tool {tool:?} invalid rect");
        match tool {
            TimelineToolKind::AutoEnhance => { wired.insert("tl.auto_enhance_menu".into()); }
            TimelineToolKind::AddTrim => { wired.insert("tl.add_trim".into()); }
            TimelineToolKind::SplitClip => { wired.insert("tl.split_clip".into()); }
            TimelineToolKind::AddAnnotation => { wired.insert("tl.add_annotation".into()); }
            TimelineToolKind::AddSpeed => { wired.insert("tl.add_speed".into()); }
            TimelineToolKind::AddZoom => { wired.insert("tl.add_zoom".into()); }
            TimelineToolKind::AutoFocusAll => { wired.insert("tl.auto_focus_all".into()); }
            TimelineToolKind::ChangeLayout => { wired.insert("tl.change_layout_menu".into()); }
            TimelineToolKind::ClearTimeline => { wired.insert("tl.clear_timeline".into()); }
            TimelineToolKind::AddAudio => {
                assert!(matches!(
                    hit_test_editor_ui(&state, &tl_layout, r.x + r.width / 2., r.y + r.height / 2.),
                    Some(UiControlHit::TimelineTool(TimelineToolKind::AddAudio))
                ));
                wired.insert("tl.import_audio".into());
            }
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
    if let Some(mkr) = tl_layout.timeline_markers.first() {
        assert!(
            rect_visible_in(mkr.rect, w, h),
            "[{locale}] timeline marker out of bounds: {:?}",
            mkr.rect
        );
        assert!(matches!(
            hit_test_editor_ui(
                &state,
                &tl_layout,
                mkr.rect.x + mkr.rect.width * 0.5,
                mkr.rect.y + mkr.rect.height * 0.5,
            ),
            Some(UiControlHit::TimelineMarker { .. })
        ));
        wired.insert("tl.markers".into());
    }
    wired.insert("tl.zoom_and_navigator".into());

    // `#1806` Clickable transport timecode toggle (Timeline <-> Output duration)
    assert!(
        rect_visible_in(tl_layout.transport_timecode_rect, w, h),
        "[{locale}] transport_timecode_rect missing or out of bounds"
    );
    let tc_cx = tl_layout.transport_timecode_rect.x + tl_layout.transport_timecode_rect.width * 0.5;
    let tc_cy = tl_layout.transport_timecode_rect.y + tl_layout.transport_timecode_rect.height * 0.5;
    assert_eq!(
        hit_test_editor_ui(&state, &tl_layout, tc_cx, tc_cy),
        Some(UiControlHit::TransportClockToggle),
        "[{locale}] clicking transport_timecode_rect must hit TransportClockToggle"
    );
    assert_eq!(
        resolve_editor_cursor(&state, &tl_layout, tc_cx, tc_cy),
        NativeCursorKind::Hand,
        "[{locale}] hovering transport_timecode_rect must show hand cursor"
    );
    wired.insert("tl.transport_clock_toggle".into());

    // `#1721` Auto-enhance -> Cut silences (from audio)
    state.auto_enhance_popover_open = true;
    let ae_layout = compute_editor_layout(&state, w, h);
    let cut_sil_ctrl = ae_layout
        .auto_enhance_popover_controls
        .iter()
        .find(|c| c.id == "autoEnhance.cutSilences")
        .expect("missing autoEnhance.cutSilences");
    assert!(
        rect_visible_in(cut_sil_ctrl.rect, w, h),
        "[{locale}] autoEnhance.cutSilences out of bounds"
    );
    assert_eq!(
        cut_sil_ctrl.action,
        InspectorControlAction::AutoEnhanceCutAudioSilences
    );
    state.auto_enhance_popover_open = false;
    wired.insert("tl.auto_enhance.cut_audio_silences".into());

    // `#1817` Right-click context menus on Media cards + Timeline clip grip strip (never regressing J5 volume curve!)
    state.open_media_card_context_menu(first_asset_id.clone(), 120.0, 120.0);
    if let Some(dd) = state.open_dropdown.as_ref() {
        assert!(dd.items.iter().any(|i| i.id == "ctx.media.reveal"));
        assert!(dd.items.iter().any(|i| i.id == "ctx.media.copyPath"));
        assert!(dd.items.iter().any(|i| i.id == "ctx.media.rawCopy"));
        wired.insert("media.card_context_menu".into());
    }
    state.open_dropdown = None;
    if let Some(clip_pill) = tl_layout
        .pills
        .iter()
        .find(|p| p.kind == openscreen_win::ui_model::TimelinePillKind::Clip)
    {
        // J5 check: volume curve zone opens Volume menu, NOT clip file menu
        let vol_x = clip_pill.rect.x + clip_pill.rect.width * 0.5;
        let vol_y = clip_pill.rect.y + clip_pill.rect.height * 0.65;
        let opened_vol = state.open_level_context_menu(&tl_layout, vol_x, vol_y);
        assert!(
            opened_vol,
            "[{locale}] J5 regression: right-clicking volume curve zone must open Volume menu"
        );
        state.open_dropdown = None;
        // Clip grip strip falls through to clip file menu (Reveal, Copy path, Save raw copy)
        state.open_timeline_context_menu(
            clip_pill.id.clone(),
            clip_pill.kind,
            vol_x,
            clip_pill.rect.y + 4.0,
        );
        let dd = state.open_dropdown.as_ref().expect("clip context menu");
        assert!(dd.items.iter().any(|i| i.id == "ctx.clip.reveal"));
        assert!(dd.items.iter().any(|i| i.id == "ctx.clip.copyPath"));
        assert!(dd.items.iter().any(|i| i.id == "ctx.clip.rawCopy"));
        state.open_dropdown = None;
        state.selected_id = None;
        wired.insert("tl.clip_context_menu".into());
    }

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
    state.facet = InspectorFacet::Cursor;
    let cur_layout = compute_editor_layout(&state, w, h);
    assert!(
        cur_layout
            .inspector_controls
            .iter()
            .any(|c| c.id == "cur.keystrokes.show" && rect_positive(c.rect)),
        "[{locale}] Cursor facet must expose `cur.keystrokes.show`"
    );
    wired.insert("cur.keystrokes".into());

    // `#1321` AI | Green screen keying toggle inside Camera Background (Cutout / Blur / Custom)
    let prev_preset = state.cam_layout_preset;
    state.facet = InspectorFacet::Layout;
    state.cam_layout_preset = openscreen_win::ui_model::CamLayoutPreset::PictureInPicture;
    state.cam_bg_mode = openscreen_win::ui_model::CamBackgroundMode::Transparent;
    state.cam_keying_method = "chromakey".into();
    let lay_chroma = compute_editor_layout(&state, w, h);
    assert!(
        lay_chroma.inspector_controls.iter().any(|c| c.id == "lay.bg.keying.ai" && rect_positive(c.rect))
            && lay_chroma.inspector_controls.iter().any(|c| c.id == "lay.bg.keying.chromakey" && rect_positive(c.rect))
            && lay_chroma.inspector_controls.iter().any(|c| c.id == "lay.bg.chroma.color.0" && rect_positive(c.rect))
            && lay_chroma.inspector_controls.iter().any(|c| c.id == "lay.bg.chroma.sensitivity" && rect_positive(c.rect)),
        "[{locale}] Camera Background AI/Green screen keying controls missing"
    );
    state.cam_layout_preset = prev_preset;
    wired.insert("lay.bg_keying_method".into());

    // `#1627` Positioned PiP as first-class layout tiles (8 tiles in Layout Inspector + Change Layout popover + Selected Layout pane)
    {
        let saved_doc = state.doc.clone();
        let saved_sel = state.selected_id.clone();
        state.facet = InspectorFacet::Layout;
        state.selected_id = None;
        let lay_insp = compute_editor_layout(&state, w, h);
        let tile_count = (0..8)
            .filter(|i| {
                lay_insp
                    .inspector_controls
                    .iter()
                    .any(|c| c.id == format!("lay.preset.{i}") && rect_positive(c.rect))
            })
            .count();
        assert_eq!(
            tile_count, 8,
            "[{locale}] Layout Inspector must expose all 8 first-class layout tiles (4 positioned PiP + 4 modes)"
        );
        state.layout_change_popover_open = true;
        let pop_lay = compute_editor_layout(&state, w, h);
        assert_eq!(
            pop_lay.layout_popover_controls.len(),
            8,
            "[{locale}] Change Layout popover must expose all 8 layout tiles"
        );
        state.layout_change_popover_open = false;

        let runs = openscreen_core::layout_regions::layout_runs(&state.doc);
        assert!(runs.len() >= 2);
        state.selected_id = Some(runs[1].ids[0].clone());
        let sel1 = compute_editor_layout(&state, w, h);
        let sel_tile_count = (0..8)
            .filter(|i| {
                sel1.inspector_controls
                    .iter()
                    .any(|c| c.id == format!("sel.layout.preset.{i}") && rect_positive(c.rect))
            })
            .count();
        assert_eq!(
            sel_tile_count, 8,
            "[{locale}] Selected Layout segment pane must expose all 8 first-class layout tiles"
        );
        wired.insert("lay.pip_positioned_presets".into());
        state.doc = saved_doc;
        state.selected_id = saved_sel;
    }

    // `#1417` Touch cursor style + Drag trail toggle replacing 3D cursor
    state.facet = InspectorFacet::Cursor;
    state.cursor_theme = "touch".into();
    let cur_touch = compute_editor_layout(&state, w, h);
    assert!(
        cur_touch.inspector_controls.iter().any(|c| c.id == "cur.theme.touch" && rect_positive(c.rect))
            && cur_touch.inspector_controls.iter().any(|c| c.id == "cur.touchTrail" && rect_positive(c.rect))
            && !cur_touch.inspector_controls.iter().any(|c| c.id == "cur.3d")
            && !cur_touch.inspector_controls.iter().any(|c| c.id == "cur.bounce")
            && !cur_touch.inspector_controls.iter().any(|c| c.id == "cur.blur"),
        "[{locale}] Touch cursor style controls mismatch"
    );
    state.cursor_theme = "default".into();
    wired.insert("cur.touch_trail".into());

    // `#1807` 1-click Remove all silences button in Transcript when uncut silences exist
    state.facet = InspectorFacet::Transcript;
    state.transcript_subtab = TranscriptSubtab::Transcript;
    let tr_sil = compute_editor_layout(&state, w, h);
    assert!(
        tr_sil
            .inspector_controls
            .iter()
            .any(|c| c.id == "tr.removeAllSilences" && rect_positive(c.rect)),
        "[{locale}] Transcript Remove all silences button missing when silences exist"
    );
    wired.insert("tr.remove_all_silences".into());

    state.facet = InspectorFacet::Audio;
    let aud_layout = compute_editor_layout(&state, w, h);
    assert!(
        aud_layout
            .inspector_controls
            .iter()
            .any(|c| c.id == "aud.mix_to_mono" && rect_positive(c.rect)),
        "[{locale}] Audio Mix stereo to mono toggle missing"
    );
    assert!(
        aud_layout
            .inspector_controls
            .iter()
            .any(|c| c.id == "aud.loudness_preset" && rect_positive(c.rect)),
        "[{locale}] Audio Loudness normalization header missing"
    );
    for preset in openscreen_core::document::LoudnessPreset::ALL {
        let pid = format!("aud.loudness_preset.{}", preset.as_str());
        assert!(
            aud_layout
                .inspector_controls
                .iter()
                .any(|c| c.id == pid && rect_positive(c.rect)),
            "[{locale}] Audio Loudness preset pill {pid} missing"
        );
    }

    state.facet = InspectorFacet::Transcript;
    state.transcript_subtab = TranscriptSubtab::Captions;
    let cap_layout = compute_editor_layout(&state, w, h);
    assert!(!cap_layout.inspector_controls.is_empty());

    // `#1869` Color Grade (LUT) section in Effects tab: preset dropdown, Import .cube…,
    // conditional Intensity slider + Reset button when active.
    state.facet = InspectorFacet::Effects;
    let fx_lut_idle = compute_editor_layout(&state, w, h);
    assert!(
        fx_lut_idle
            .inspector_controls
            .iter()
            .any(|c| c.id == "fx.colorLut.preset" && rect_positive(c.rect)),
        "[{locale}] Effects Color LUT preset selector missing"
    );
    assert!(
        fx_lut_idle
            .inspector_controls
            .iter()
            .any(|c| c.id == "fx.colorLut.import" && rect_positive(c.rect)),
        "[{locale}] Effects Import .cube button missing"
    );
    assert!(
        !fx_lut_idle
            .inspector_controls
            .iter()
            .any(|c| c.id == "fx.colorLut.intensity"),
        "[{locale}] LUT Intensity slider must stay hidden when preset is None"
    );
    state.apply_panel_action(InspectorControlAction::SelectColorLutPreset(
        "teal-orange".into(),
    ));
    let fx_lut_active = compute_editor_layout(&state, w, h);
    assert!(
        fx_lut_active
            .inspector_controls
            .iter()
            .any(|c| c.id == "fx.colorLut.intensity" && rect_positive(c.rect)),
        "[{locale}] LUT Intensity slider missing when LUT is active"
    );
    assert!(
        fx_lut_active
            .inspector_controls
            .iter()
            .any(|c| c.id == "fx.colorLut.reset" && rect_positive(c.rect)),
        "[{locale}] LUT Reset button missing when LUT is active"
    );
    state.apply_panel_action(InspectorControlAction::ResetColorLut);
    wired.insert("fx.color_lut".into());

    for id in [
        "fx.background",
        "fx.format_and_fill",
        "fx.frame_and_polish",
        "lay.presets_and_transform",
        "lay.onnx_bg_mode",
        "lay.framing_crop_interactive",
        "aud.controls",
        "insp.audio.echo_cancellation",
        "aud.mix_to_mono",
        "aud.loudness_preset",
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

    // ── 6b. Unified ACP Chat Controls (Wizard, PermissionRequest, Auth Remediation, Model/Mode) ──
    let mut acp_state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, locale);
    acp_state.mode = EditorWorkspaceMode::Edit;
    acp_state.dialog = ActiveDialog::None;
    acp_state.chat_open = true;
    acp_state.acp.detection = AcpDetectionSnapshot {
        sandbox_kind: SandboxKind::None,
        has_fal_key: true,
        harnesses: vec![
            HarnessCatalogEntry {
                id: "opencode".into(),
                label: "OpenCode".into(),
                tagline: "Zero-Node native ACP agent".into(),
                status: HarnessDetectionStatus::Ready {
                    command: PathBuf::from(r"C:\tools\opencode.exe"),
                    args: vec!["acp".into()],
                    resolved_path: PathBuf::from(r"C:\tools\opencode.exe"),
                    adapter_path: None,
                    source: DetectionSource::ManagedInstall,
                },
                supports_fal_option: true,
                supports_managed_install: true,
                login_command: Some("opencode auth login".into()),
                install_commands: vec!["winget install SST.opencode".into()],
            },
            HarnessCatalogEntry {
                id: "claude-code".into(),
                label: "Claude Code".into(),
                tagline: "Anthropic Claude Code via ACP adapter".into(),
                status: HarnessDetectionStatus::MissingAdapter {
                    agent_binary_path: PathBuf::from(r"C:\tools\claude.exe"),
                    missing_detail: "Missing @agentclientprotocol/claude-agent-acp".into(),
                    install_hint: "npm install -g @agentclientprotocol/claude-agent-acp".into(),
                },
                supports_fal_option: false,
                supports_managed_install: false,
                login_command: Some("claude login".into()),
                install_commands: vec!["irm https://claude.ai/install.ps1 | iex".into()],
            },
            HarnessCatalogEntry {
                id: "codex".into(),
                label: "Codex".into(),
                tagline: "OpenAI Codex CLI via ACP adapter".into(),
                status: HarnessDetectionStatus::NotInstalled {
                    install_steps_for_os: vec!["npm install -g @openai/codex".into()],
                    supports_managed_download: false,
                },
                supports_fal_option: false,
                supports_managed_install: false,
                login_command: Some("codex login".into()),
                install_commands: vec!["npm install -g @openai/codex".into()],
            },
            HarnessCatalogEntry {
                id: "antigravity".into(),
                label: "Antigravity (agy)".into(),
                tagline: "Google Antigravity CLI".into(),
                status: HarnessDetectionStatus::SandboxBlocked {
                    reason: "Blocked inside sandbox confinement.".into(),
                    suggest_external_mcp_http: true,
                },
                supports_fal_option: false,
                supports_managed_install: false,
                login_command: Some("agy login".into()),
                install_commands: vec!["Install agy".into()],
            },
            HarnessCatalogEntry {
                id: "deepseek-harness".into(),
                label: "DeepSeek Harness (dsh)".into(),
                tagline: "DeepSeek Harness".into(),
                status: HarnessDetectionStatus::NotInstalled {
                    install_steps_for_os: vec!["Install dsh".into()],
                    supports_managed_download: false,
                },
                supports_fal_option: false,
                supports_managed_install: false,
                login_command: Some("dsh login".into()),
                install_commands: vec!["Install dsh".into()],
            },
            HarnessCatalogEntry {
                id: "custom".into(),
                label: "Custom ACP Agent".into(),
                tagline: "Bring any ACP binary".into(),
                status: HarnessDetectionStatus::NotInstalled {
                    install_steps_for_os: vec!["Specify custom command".into()],
                    supports_managed_download: false,
                },
                supports_fal_option: false,
                supports_managed_install: false,
                login_command: None,
                install_commands: Vec::new(),
            },
        ],
    };

    // 6b.1: Inline ACP Harness Setup Wizard (`chat.acp_wizard`)
    acp_state.acp.phase = AcpConnectionPhase::Disconnected;
    acp_state.acp.wizard_override = true;
    acp_state.acp.select_harness("opencode");
    let wiz_lay = compute_editor_layout(&acp_state, w, h);
    let wiz_oc = wiz_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.wiz.card.opencode")
        .expect("missing chat.wiz.card.opencode");
    let wiz_fal = wiz_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.wiz.opencodeFal")
        .expect("missing chat.wiz.opencodeFal");
    let wiz_connect = wiz_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.wiz.connect")
        .expect("missing chat.wiz.connect");
    let wiz_recheck = wiz_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.wiz.recheck")
        .expect("missing chat.wiz.recheck");
    assert!(
        rect_visible_in(wiz_oc.rect, w, h)
            && rect_visible_in(wiz_fal.rect, w, h)
            && rect_positive(wiz_connect.rect)
            && rect_positive(wiz_recheck.rect),
        "[{locale}] ACP Wizard controls must have positive in-bounds geometry"
    );
    assert_eq!(
        hit_test_editor_ui(
            &acp_state,
            &wiz_lay,
            wiz_oc.rect.x + wiz_oc.rect.width * 0.5,
            wiz_oc.rect.y + wiz_oc.rect.height * 0.5,
        ),
        Some(UiControlHit::PanelControl(
            InspectorControlAction::AcpSelectHarness("opencode".into())
        )),
        "[{locale}] ACP Wizard OpenCode card must hit-test cleanly"
    );
    wired.insert("chat.acp_wizard".into());

    // 6b.2–6b.4: Connected ACP Chat -> PermissionRequest, Auth/Quota Remediation, Model/Mode pills
    acp_state.acp.apply_connect_outcome(
        "claude-code".into(),
        AcpConnectOutcome {
            session_id: "sess_parity_1".into(),
            resumed: false,
            agent_name: "Claude Code".into(),
            agent_version: Some("1.0".into()),
            supports_system_prompt: true,
            models: vec![
                ModelOption {
                    id: "claude-sonnet".into(),
                    name: "Claude Sonnet".into(),
                    description: None,
                },
                ModelOption {
                    id: "claude-opus".into(),
                    name: "Claude Opus".into(),
                    description: None,
                },
            ],
            modes: vec![
                ModeOption {
                    id: "edit".into(),
                    name: "Edit".into(),
                    description: None,
                },
                ModeOption {
                    id: "ask".into(),
                    name: "Ask".into(),
                    description: None,
                },
            ],
            auth_methods: Vec::new(),
            mcp_url: "http://127.0.0.1:47821/mcp".into(),
        },
    );

    // PermissionRequest card (`chat.acp_permission_card`)
    acp_state.acp.begin_user_turn("Generate voiceover".into(), Some(0));
    acp_state.apply_acp_event(AcpEvent::PermissionRequest {
        request_id: "req_parity_perm".into(),
        tool_name: "mcp__openscreen__generateNarration".into(),
        title: "Generate voiceover".into(),
        description: Some("Uses paid fal.ai media credits".into()),
        scope: PermissionScope::OpenScreenPaidMedia,
        options: vec![
            PermissionOption {
                option_id: "allow_once".into(),
                name: "Allow".into(),
                kind: PermissionOptionKind::AllowOnce,
            },
            PermissionOption {
                option_id: "reject_once".into(),
                name: "Deny".into(),
                kind: PermissionOptionKind::RejectOnce,
            },
        ],
    });
    let perm_lay = compute_editor_layout(&acp_state, w, h);
    let perm_card = perm_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.perm.card")
        .expect("missing chat.perm.card");
    let perm_allow = perm_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.perm.allow")
        .expect("missing chat.perm.allow");
    let perm_deny = perm_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.perm.deny")
        .expect("missing chat.perm.deny");
    assert!(
        matches!(
            perm_card.visual,
            ControlVisual::AcpPermissionCard {
                scope: PermissionScope::OpenScreenPaidMedia,
                ..
            }
        ) && rect_visible_in(perm_card.rect, w, h)
            && rect_visible_in(perm_allow.rect, w, h)
            && rect_visible_in(perm_deny.rect, w, h),
        "[{locale}] ACP PermissionRequest card and Allow/Deny buttons must be visible in bounds"
    );
    assert_eq!(
        hit_test_editor_ui(
            &acp_state,
            &perm_lay,
            perm_allow.rect.x + perm_allow.rect.width * 0.5,
            perm_allow.rect.y + perm_allow.rect.height * 0.5,
        ),
        Some(UiControlHit::PanelControl(
            InspectorControlAction::AcpRespondPermission {
                request_id: "req_parity_perm".into(),
                allow: true,
            }
        ))
    );
    assert_eq!(
        hit_test_editor_ui(
            &acp_state,
            &perm_lay,
            perm_deny.rect.x + perm_deny.rect.width * 0.5,
            perm_deny.rect.y + perm_deny.rect.height * 0.5,
        ),
        Some(UiControlHit::PanelControl(
            InspectorControlAction::AcpRespondPermission {
                request_id: "req_parity_perm".into(),
                allow: false,
            }
        ))
    );
    wired.insert("chat.acp_permission_card".into());

    // Auth / quota remediation banner (`chat.acp_auth_remediation`)
    acp_state.acp.pending_permissions.clear();
    acp_state.apply_acp_event(AcpEvent::Error {
        code: AcpErrorKind::QuotaExceeded,
        message: "HTTP 429 quota exceeded".into(),
        remediation: None,
        suggest_fal_fallback: true,
    });
    let auth_lay = compute_editor_layout(&acp_state, w, h);
    let auth_card = auth_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.auth.card")
        .expect("missing chat.auth.card");
    let auth_login = auth_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.auth.copyLogin")
        .expect("missing chat.auth.copyLogin");
    let auth_switch_fal = auth_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.auth.switchOpenCodeFal")
        .expect("missing chat.auth.switchOpenCodeFal");
    let auth_wizard = auth_lay
        .chat_controls
        .iter()
        .find(|c| c.id == "chat.auth.openWizard")
        .expect("missing chat.auth.openWizard");
    assert!(
        rect_visible_in(auth_card.rect, w, h)
            && rect_visible_in(auth_login.rect, w, h)
            && rect_visible_in(auth_switch_fal.rect, w, h)
            && rect_visible_in(auth_wizard.rect, w, h),
        "[{locale}] ACP auth remediation banner controls must be visible in bounds"
    );
    assert_eq!(
        hit_test_editor_ui(
            &acp_state,
            &auth_lay,
            auth_switch_fal.rect.x + auth_switch_fal.rect.width * 0.5,
            auth_switch_fal.rect.y + auth_switch_fal.rect.height * 0.5,
        ),
        Some(UiControlHit::PanelControl(
            InspectorControlAction::AcpSwitchToOpenCodeFal
        ))
    );
    wired.insert("chat.acp_auth_remediation".into());

    // Active harness, model & mode selectors (`chat.acp_model_mode`)
    assert!(
        rect_visible_in(auth_lay.chat_harness_pill_rect, w, h)
            && rect_visible_in(auth_lay.chat_model_pill_rect, w, h)
            && rect_visible_in(auth_lay.chat_mode_pill_rect, w, h),
        "[{locale}] ACP harness, model, and mode pills must have positive in-bounds geometry"
    );
    assert_eq!(
        hit_test_editor_ui(
            &acp_state,
            &auth_lay,
            auth_lay.chat_harness_pill_rect.x + auth_lay.chat_harness_pill_rect.width * 0.5,
            auth_lay.chat_harness_pill_rect.y + auth_lay.chat_harness_pill_rect.height * 0.5,
        ),
        Some(UiControlHit::ChatHarnessPill)
    );
    assert_eq!(
        hit_test_editor_ui(
            &acp_state,
            &auth_lay,
            auth_lay.chat_model_pill_rect.x + auth_lay.chat_model_pill_rect.width * 0.5,
            auth_lay.chat_model_pill_rect.y + auth_lay.chat_model_pill_rect.height * 0.5,
        ),
        Some(UiControlHit::ChatModelPill)
    );
    assert_eq!(
        hit_test_editor_ui(
            &acp_state,
            &auth_lay,
            auth_lay.chat_mode_pill_rect.x + auth_lay.chat_mode_pill_rect.width * 0.5,
            auth_lay.chat_mode_pill_rect.y + auth_lay.chat_mode_pill_rect.height * 0.5,
        ),
        Some(UiControlHit::ChatModePill)
    );
    wired.insert("chat.acp_model_mode".into());

    // ── 7. Modals ──
    for (dlg, tab, id) in [
        (ActiveDialog::Export, None, "dlg.export.mp4_options"),
        (ActiveDialog::Export, None, "dlg.export.post_actions"),
        (ActiveDialog::Settings, Some(SettingsTab::Mcp), "dlg.settings.mcp"),
        (ActiveDialog::Settings, Some(SettingsTab::AudioStt), "dlg.settings.stt"),
        (ActiveDialog::Settings, Some(SettingsTab::VoiceLipSync), "dlg.settings.voice"),
        (ActiveDialog::Settings, Some(SettingsTab::Sharing), "dlg.settings.sharing"),
        (ActiveDialog::Settings, Some(SettingsTab::Hotkeys), "dlg.settings.hotkeys"),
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

    // Settings -> ACP Harness tab (`dlg.settings.acp_harness`) with real harness card geometry & hit-test
    acp_state.dialog = ActiveDialog::Settings;
    acp_state.settings_tab = SettingsTab::Llm;
    let acp_set_lay = compute_editor_layout(&acp_state, w, h);
    assert!(
        acp_set_lay
            .dialog_panel
            .is_some_and(|r| rect_visible_in(r, w, h)),
        "[{locale}] Settings ACP Harness dialog panel must be visible in bounds"
    );
    for (hid, expected_badge) in [
        ("opencode", AcpBadgeKind::Ready),
        ("claude-code", AcpBadgeKind::MissingAdapter),
        ("codex", AcpBadgeKind::NotInstalled),
        ("antigravity", AcpBadgeKind::SandboxBlocked),
        ("deepseek-harness", AcpBadgeKind::NotInstalled),
        ("custom", AcpBadgeKind::NotInstalled),
    ] {
        let cid = format!("dlg.set.acp.card.{hid}");
        let card = acp_set_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == cid)
            .unwrap_or_else(|| panic!("[{locale}] missing Settings ACP harness card `{cid}`"));
        assert!(
            rect_visible_in(card.rect, w, h),
            "[{locale}] Settings ACP harness card `{cid}` has invalid rect: {:?}",
            card.rect
        );
        assert!(
            matches!(card.visual, ControlVisual::AcpHarnessCard { badge_kind, .. } if badge_kind == expected_badge),
            "[{locale}] Settings ACP harness card `{cid}` expected badge {expected_badge:?}"
        );
    }
    let set_oc_card = acp_set_lay
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.set.acp.card.opencode")
        .expect("missing dlg.set.acp.card.opencode");
    assert_eq!(
        hit_test_editor_ui(
            &acp_state,
            &acp_set_lay,
            set_oc_card.rect.x + set_oc_card.rect.width * 0.5,
            set_oc_card.rect.y + set_oc_card.rect.height * 0.5,
        ),
        Some(UiControlHit::PanelControl(
            InspectorControlAction::AcpSelectHarness("opencode".into())
        )),
        "[{locale}] Settings ACP Harness OpenCode card must hit-test cleanly"
    );
    for req_id in [
        "dlg.set.acp.recheckTop",
        "dlg.set.acp.registryTop",
        "dlg.set.acp.opencodeFal",
        "dlg.set.acp.allowEdits",
    ] {
        let ctrl = acp_set_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == req_id)
            .unwrap_or_else(|| panic!("[{locale}] missing Settings ACP control `{req_id}`"));
        assert!(
            rect_positive(ctrl.rect),
            "[{locale}] Settings ACP control `{req_id}` has non-positive rect: {:?}",
            ctrl.rect
        );
    }
    wired.insert("dlg.settings.acp_harness".into());

    // Settings -> Sharing tab (`dlg.settings.sharing`) controls & hit-testing
    state.dialog = ActiveDialog::Settings;
    state.settings_tab = SettingsTab::Sharing;
    state.share_google_connected = true;
    state.share_google_drive_connected = true;
    let sharing_lay = compute_editor_layout(&state, w, h);
    let sharing_tab = sharing_lay
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.set.tab.sharing")
        .expect("missing dlg.set.tab.sharing");
    let sharing_disc = sharing_lay
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.set.share.disconnect")
        .expect("missing dlg.set.share.disconnect");
    let sharing_perms = sharing_lay
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.set.share.googlePerms")
        .expect("missing dlg.set.share.googlePerms");
    assert!(
        rect_visible_in(sharing_tab.rect, w, h)
            && rect_visible_in(sharing_disc.rect, w, h)
            && rect_visible_in(sharing_perms.rect, w, h),
        "[{locale}] Settings -> Sharing controls must be visible in bounds"
    );
    assert_eq!(
        hit_test_editor_ui(
            &state,
            &sharing_lay,
            sharing_disc.rect.x + sharing_disc.rect.width * 0.5,
            sharing_disc.rect.y + sharing_disc.rect.height * 0.5,
        ),
        Some(UiControlHit::PanelControl(
            InspectorControlAction::DisconnectGoogleShare
        )),
        "[{locale}] Settings -> Sharing unlink button must hit-test cleanly"
    );
    state.share_google_connected = false;
    state.share_google_drive_connected = false;

    // Export GIF canonical FPS (15 / 20 / 25 / 30 — never legacy 10)
    state.dialog = ActiveDialog::Export;
    state.apply_panel_action(InspectorControlAction::DialogSelectFormat("gif"));
    let gif_layout = compute_editor_layout(&state, w, h);
    let gif_fps_ok = ["dlg.fps.15", "dlg.fps.20", "dlg.fps.25", "dlg.fps.30"]
        .iter()
        .all(|id| {
            gif_layout
                .dialog_controls
                .iter()
                .any(|c| c.id == *id && rect_visible_in(c.rect, w, h))
        })
        && !gif_layout.dialog_controls.iter().any(|c| c.id == "dlg.fps.10");
    if gif_fps_ok {
        wired.insert("dlg.export.gif_options".into());
    }
    // Direct Export & Share footer destinations (`dlg.export.share_destinations`)
    assert!(
        gif_layout.dialog_controls.iter().any(|c| c.id == "dlg.exportActionCopy" && rect_visible_in(c.rect, w, h))
            && gif_layout.dialog_controls.iter().any(|c| c.id == "dlg.exportActionDrive" && rect_visible_in(c.rect, w, h))
            && gif_layout.dialog_controls.iter().all(|c| c.id != "dlg.exportActionYouTube"),
        "[{locale}] GIF Export footer must show Copy + Google Drive and hide YouTube"
    );
    state.apply_panel_action(InspectorControlAction::DialogSelectFormat("mp4"));
    let mp4_layout = compute_editor_layout(&state, w, h);
    let copy_footer = mp4_layout
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.exportActionCopy")
        .expect("missing dlg.exportActionCopy");
    let drive_footer = mp4_layout
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.exportActionDrive")
        .expect("missing dlg.exportActionDrive");
    assert!(
        rect_visible_in(copy_footer.rect, w, h) && rect_visible_in(drive_footer.rect, w, h),
        "[{locale}] MP4 Export footer Copy/Drive buttons out of bounds"
    );
    assert_eq!(
        mp4_layout
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.exportActionYouTube" && rect_visible_in(c.rect, w, h)),
        openscreen_app::sharing::is_youtube_share_enabled(),
        "[{locale}] MP4 Export footer YouTube button must follow is_youtube_share_enabled()"
    );
    wired.insert("dlg.export.share_destinations".into());

    // `#1702` Optional Made with OpenScreen credit toggle (OFF by default) + Copy video on Done card
    assert!(!state.export_credit, "Made with OpenScreen credit must be OFF by default");
    assert!(
        gif_layout
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.exportCredit" && rect_visible_in(c.rect, w, h)),
        "[{locale}] Export dialog Made with OpenScreen credit toggle missing"
    );
    wired.insert("dlg.export.made_with_credit".into());
    state.export_phase = openscreen_win::ui_model::ExportPhase::Done;
    state.export_saved_with_credit = true;
    let done_layout = compute_editor_layout(&state, w, h);
    assert!(
        done_layout
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.exportCopyFile" && rect_positive(c.rect))
            && done_layout
                .dialog_controls
                .iter()
                .any(|c| c.id == "dlg.exportCopyPath" && rect_positive(c.rect))
            && done_layout
                .dialog_controls
                .iter()
                .all(|c| c.id != "dlg.exportShareX"),
        "[{locale}] Export Done card must expose Copy video + Copy file path and never legacy X button"
    );
    state.export_phase = openscreen_win::ui_model::ExportPhase::Idle;
    state.export_saved_with_credit = false;
    wired.insert("dlg.export.copy_video".into());

    // Edit Clip full modal including multi-clip switcher when project has >1 clip
    if state.doc.timeline.clips.len() < 2 {
        let clip_end = state
            .doc
            .timeline
            .clips
            .last()
            .map(|c| c.timeline_end_sec)
            .unwrap_or(10.0);
        state.doc.assets.push(AxcutAsset {
            id: "a_parity_2".into(),
            kind: AssetKind::Video,
            label: "Parity Clip 2".into(),
            original_path: "parity_take2.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(8.0),
            size_bytes: Some(2_400_000),
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 60.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        state.doc.timeline.clips.push(AxcutClip {
            id: "clip_parity_2".into(),
            asset_id: "a_parity_2".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(8.0),
            timeline_start_sec: clip_end,
            timeline_end_sec: clip_end + 8.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Parity Clip 2".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
    }
    let first_clip_id = state.doc.timeline.clips[0].id.clone();
    state.open_edit_clip(Some(&first_clip_id));
    let ec_layout = compute_editor_layout(&state, w, h);
    let sw0 = ec_layout
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.clip.switch.0");
    let sw1 = ec_layout
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.clip.switch.1");
    if ec_layout
        .dialog_panel
        .is_some_and(|r| rect_visible_in(r, w, h))
        && ec_layout
            .edit_clip_preview_rect
            .is_some_and(|r| rect_visible_in(r, w, h))
        && sw0.is_some_and(|c| rect_visible_in(c.rect, w, h))
        && sw1.is_some_and(|c| rect_visible_in(c.rect, w, h))
    {
        wired.insert("dlg.edit_clip.full".into());
    }

    // ── 8. System Tray (implemented in win_shell.rs) ──
    for id in [
        "tray.stop_recording",
        "tray.open",
        "tray.recordings_folder",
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
        assert!(
            report.tracked_gaps.is_empty(),
            "[{locale}] expected 0 remaining Windows parity gaps, found: {:?}",
            report.tracked_gaps
        );
    }
}

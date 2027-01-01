//! Comprehensive Windows interactive, cursor, tooltip, help popover, timeline/transcript/HUD parity,
//! and responsive resize contract tests across `1024×680`, `1280×720`, `1440×900`, and `1920×1080`.

#![cfg(windows)]

use openscreen_core::document::{
    AnnotationStyle, AnnotationType, AudioTrackKind, AxcutAnnotationRegion, AxcutAudioTrack,
    AxcutTranscript, AxcutTranscriptSegment, AxcutWord, LayoutPreset, Point2D, RegionOrigin,
    Size2D, TranscriptSegmentKind, WordSource,
};
use openscreen_win::narration::{Action as NarrationAction, Sheet};
use openscreen_win::theme::ThemeMode;
use openscreen_win::ui_model::{
    clip_delete_badge_rect, clip_edit_badge_rect, compute_editor_layout,
    create_demo_project_document, hit_test_editor_ui, hit_test_preview_annotation,
    inspector_help_popover_rect, nearest_cam_anchor, resolve_editor_cursor, resolve_editor_tooltip,
    resolve_hud_cursor, settings_sync_help_popover_rect, ActiveDialog, ActiveDrag, CamAnchorKind,
    CamLayoutPreset, CropHandleKind, EditorPilotState, EditorWorkspaceMode, ExportPhase,
    HudHitAction, HudPilotState, HudPopoverAction, HudPopoverKind, HudSettingsTab,
    InspectorControlAction,
    InspectorFacet, NativeCursorKind, RectF, SettingsTab, TimelinePillKind, TimelineToolKind,
    TranscriptSubtab, UiControlHit,
};

fn rects_overlap(a: RectF, b: RectF) -> bool {
    if a.width <= 0.5 || a.height <= 0.5 || b.width <= 0.5 || b.height <= 0.5 {
        return false;
    }
    a.x < b.x + b.width - 0.5
        && a.x + a.width > b.x + 0.5
        && a.y < b.y + b.height - 0.5
        && a.y + a.height > b.y + 0.5
}

fn rect_inside_viewport(r: RectF, vw: f32, vh: f32) -> bool {
    r.width > 0.5
        && r.height > 0.5
        && r.x >= -0.5
        && r.y >= -0.5
        && r.x + r.width <= vw + 0.5
        && r.y + r.height <= vh + 0.5
}

fn demo_state(locale: &str) -> EditorPilotState {
    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, locale);
    state.mode = EditorWorkspaceMode::Edit;
    state.inspector_open = true;
    state
}

#[test]
fn responsive_headerbar_preview_inspector_and_timeline_invariants() {
    let sizes = [
        (960.0_f32, 640.0_f32),
        (1024.0_f32, 680.0_f32),
        (1040.0_f32, 680.0_f32),
        (1280.0, 720.0),
        (1440.0, 900.0),
        (1920.0, 1080.0),
    ];

    for locale in ["en", "fr", "ar"] {
        for with_update in [false, true] {
            for with_chat in [false, true] {
                for &(w, h) in &sizes {
                    let mut state = demo_state(locale);
                    state.chat_open = with_chat;
                    // Cover Chat + Transcript drawer stress case (`WIN-09`)
                    if with_chat {
                        state.facet = InspectorFacet::Transcript;
                    }
                    if with_update {
                        state.available_update_version = Some("3.2.0".into());
                        state.available_update_url = Some("https://example.com/os.exe".into());
                    }
                    // Stress-test max Inspector & Timeline panel drags at every viewport size.
                    state.panel_sizes.inspector_width = Some(999.0);
                    state.panel_sizes.timeline_height = Some(999.0);

                    let lay = compute_editor_layout(&state, w, h);

                    // 1. HeaderBar: zero overlap across all visible controls and clean mode tab widths.
                    let header_items: [(&str, RectF); 13] = [
                        ("chat_toggle", lay.chat_toggle_btn),
                        ("brand_menu", lay.brand_menu_btn),
                        ("project_badge", lay.project_badge_rect),
                        ("mode_switch", lay.mode_switch_bg),
                        ("undo", lay.undo_btn),
                        ("redo", lay.redo_btn),
                        ("presets", lay.presets_btn),
                        ("settings", lay.settings_btn),
                        ("update", lay.topbar_update_btn),
                        ("export", lay.export_btn),
                        ("win_min", lay.win_min_btn),
                        ("win_max", lay.win_max_btn),
                        ("win_close", lay.win_close_btn),
                    ];
                    for (name, r) in header_items {
                        if r.width > 0.0 {
                            assert!(
                                rect_inside_viewport(r, w, lay.topbar.height + 1.0),
                                "[{locale} upd={with_update} {w}x{h}] Header item `{name}` clipped: {r:?}"
                            );
                        }
                    }
                    for i in 0..header_items.len() {
                        for j in (i + 1)..header_items.len() {
                            let (na, ra) = header_items[i];
                            let (nb, rb) = header_items[j];
                            assert!(
                                !rects_overlap(ra, rb),
                                "[{locale} upd={with_update} {w}x{h}] Header overlap `{na}` ({ra:?}) vs `{nb}` ({rb:?})"
                            );
                        }
                    }
                    assert!(
                        lay.mode_media_btn.width >= 75.5
                            && lay.mode_edit_btn.width >= 75.5
                            && lay.mode_rec_btn.width >= 75.5,
                        "[{locale} upd={with_update} {w}x{h}] Mode tabs crushed: {:?}",
                        lay.mode_media_btn
                    );

                    // 2. Preview keeps generous positive area >= 320×180 even with max dragged panels.
                    assert!(
                        lay.viewport.width >= 320.0 && lay.viewport.height >= 180.0,
                        "[{locale} chat={with_chat} {w}x{h}] Preview too small: {}x{}",
                        lay.viewport.width,
                        lay.viewport.height
                    );

                    // 3. Inspector and Rail keep >= 8px bottom breathing margin above Timeline.
                    let insp_bottom_gap = lay.timeline_dock.y - (lay.inspector.y + lay.inspector.height);
                    let rail_bottom_gap = lay.timeline_dock.y - (lay.rail.y + lay.rail.height);
                    assert!(
                        insp_bottom_gap >= 8.0,
                        "[{locale} {w}x{h}] Inspector bottom gap {insp_bottom_gap} < 8px"
                    );
                    assert!(
                        rail_bottom_gap >= 8.0,
                        "[{locale} {w}x{h}] Rail bottom gap {rail_bottom_gap} < 8px"
                    );

                    // 4. Timeline toolbar: zero overlap between left tools, center play/timecode, and zoom controls.
                    for &(kind, tr) in &lay.timeline_tools {
                        assert!(
                            !rects_overlap(tr, lay.transport_play_btn),
                            "[{locale} {w}x{h}] Tool {kind:?} overlaps Play"
                        );
                        assert!(
                            !rects_overlap(tr, lay.transport_timecode_rect),
                            "[{locale} {w}x{h}] Tool {kind:?} overlaps Timecode"
                        );
                        assert!(
                            !rects_overlap(tr, lay.timeline_zoom_out_btn),
                            "[{locale} {w}x{h}] Tool {kind:?} overlaps ZoomOut"
                        );
                    }
                    assert!(
                        !rects_overlap(lay.transport_timecode_rect, lay.timeline_zoom_out_btn),
                        "[{locale} {w}x{h}] Timecode overlaps ZoomOut"
                    );
                    assert!(
                        !rects_overlap(lay.timeline_zoom_out_btn, lay.timeline_zoom_fit_btn)
                            && !rects_overlap(lay.timeline_zoom_fit_btn, lay.timeline_zoom_in_btn),
                        "[{locale} {w}x{h}] Zoom controls overlap"
                    );
                }
            }
        }
    }
}

#[test]
fn responsive_all_modals_fit_viewport_and_export_scrolls_cleanly() {
    let sizes = [
        (1024.0_f32, 680.0_f32),
        (1280.0, 720.0),
        (1440.0, 900.0),
        (1920.0, 1080.0),
    ];
    let dialogs = [
        ActiveDialog::Export,
        ActiveDialog::Settings,
        ActiveDialog::EditClip,
        ActiveDialog::Shortcuts,
        ActiveDialog::ManageRecordings,
        ActiveDialog::OpenProject,
        ActiveDialog::ChatHistory,
        ActiveDialog::RecordSourcePicker,
        ActiveDialog::About,
        ActiveDialog::UnsavedChanges,
        ActiveDialog::NewProject,
        ActiveDialog::ElevenLabsSetupGuide,
        ActiveDialog::TranscriptReview,
    ];

    for &(w, h) in &sizes {
        for dlg in dialogs {
            let mut state = demo_state("en");
    state.has_recorded_cursor_data = true;
            state.dialog = dlg;
            if dlg == ActiveDialog::Export {
                // Verify Idle configure view footer buttons fit cleanly below scrollable body
                state.export_format = "gif".into();
                state.export_phase = ExportPhase::Idle;
                let idle_lay = compute_editor_layout(&state, w, h);
                let idle_body = idle_lay
                    .dialog_body_rect
                    .expect("Export Idle must have scrollable body_rect");
                let idle_cancel = idle_lay
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.cancel")
                    .expect("Export Idle Cancel footer");
                let idle_copy = idle_lay
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.exportActionCopy")
                    .expect("Export Idle Copy footer");
                let idle_drive = idle_lay
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.exportActionDrive")
                    .expect("Export Idle Drive footer");
                let idle_confirm = idle_lay
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.confirm")
                    .expect("Export Idle confirm footer");
                for btn in [idle_cancel, idle_copy, idle_drive, idle_confirm] {
                    assert!(
                        rect_inside_viewport(btn.rect, w, h),
                        "Export Idle footer `{}` clipped at {w}x{h}",
                        btn.id
                    );
                    assert!(
                        btn.rect.y >= idle_body.y + idle_body.height - 1.0,
                        "Export Idle footer `{}` must sit below scrollable body at {w}x{h}",
                        btn.id
                    );
                }
                assert!(!rects_overlap(idle_cancel.rect, idle_copy.rect));
                assert!(!rects_overlap(idle_copy.rect, idle_drive.rect));
                assert!(!rects_overlap(idle_drive.rect, idle_confirm.rect));

                // Also verify unified Done overlay + star prompt fit cleanly
                state.export_phase = ExportPhase::Done;
                state.export_star_prompt_visible = true;
            }
            let lay = compute_editor_layout(&state, w, h);
            let panel = lay
                .dialog_panel
                .unwrap_or_else(|| panic!("modal {dlg:?} missing panel at {w}x{h}"));
            assert!(
                rect_inside_viewport(panel, w, h),
                "Modal {dlg:?} overflows viewport {w}x{h}: {panel:?}"
            );

            if dlg == ActiveDialog::Export {
                let body = lay.dialog_body_rect.expect("Export Done must have scrollable body_rect");
                let done_close = lay
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.cancel")
                    .expect("Export Done footer button");
                assert!(
                    rect_inside_viewport(done_close.rect, w, h),
                    "Export Done footer clipped at {w}x{h}"
                );
                assert!(
                    done_close.rect.y >= body.y + body.height - 1.0,
                    "Export Done footer must sit below scrollable body at {w}x{h}: body={body:?}, done={:?}",
                    done_close.rect
                );
                // After ExportPhase::Done, export_is_busy() must be false so Escape dismisses cleanly!
                assert!(!state.export_is_busy());
            }
        }
    }
}

#[test]
fn responsive_record_and_media_tabs_preserve_all_controls_at_compact_sizes() {
    for &(w, h) in &[(1024.0_f32, 680.0_f32), (1280.0, 720.0)] {
        // Record tab with BOTH Mic + Camera expanded must keep all 9 rows + both device pickers + footer in-bounds
        let mut rec = demo_state("en");
        rec.mode = EditorWorkspaceMode::Rec;
        rec.rec_mic = true;
        rec.rec_camera = true;
        rec.rec_mic_devices = vec!["Studio Mic".into()];
        rec.rec_cam_devices = vec!["USB Webcam".into()];
        let rec_lay = compute_editor_layout(&rec, w, h);
        for req_id in [
            "rec.source.row",
            "rec.sys",
            "rec.mic",
            "rec.mic.device",
            "rec.cam",
            "rec.cam.device",
            "rec.cur",
            "rec.zoom",
            "rec.icons",
            "rec.countdown",
            "rec.folder.row",
        ] {
            let ctrl = rec_lay
                .inspector_controls
                .iter()
                .find(|c| c.id == req_id)
                .unwrap_or_else(|| panic!("Record row `{req_id}` dropped at {w}x{h}"));
            assert!(
                rect_inside_viewport(ctrl.rect, w, h),
                "Record row `{req_id}` out of viewport at {w}x{h}: {:?}",
                ctrl.rect
            );
            assert!(
                ctrl.rect.y + ctrl.rect.height <= rec_lay.rec_add_to_project_btn.y + 2.0,
                "Record row `{req_id}` overlaps Add-to-project button at {w}x{h}"
            );
        }
        assert!(rect_inside_viewport(rec_lay.rec_new_recording_btn, w, h));
        assert!(rect_inside_viewport(rec_lay.rec_cancel_btn, w, h));

        // Media tab with Detail Drawer open stays cleanly in-bounds above timeline dock
        let mut med = demo_state("en");
        med.mode = EditorWorkspaceMode::Media;
        med.media_selected_asset_id = med.doc.assets.first().map(|a| a.id.clone());
        let med_lay = compute_editor_layout(&med, w, h);
        let dp = med_lay.media_detail_panel.expect("media detail drawer");
        assert!(rect_inside_viewport(dp, w, h));
        assert!(dp.y + dp.height <= med_lay.timeline_dock.y + 1.0);
    }
}

#[test]
fn cursor_consistency_across_all_surfaces_and_drag_release() {
    let mut state = demo_state("en");
    state.has_recorded_cursor_data = true;
    state.cam_layout_preset = CamLayoutPreset::PictureInPicture;
    state.cam_pip_enabled = true;
    state.doc.annotations.push(AxcutAnnotationRegion {
        id: "ann_cursor_test".into(),
        start_ms: 0.0,
        end_ms: 5000.0,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        kind: AnnotationType::Text,
        content: "Note".into(),
        text_content: Some("Note".into()),
        image_content: None,
        space: None,
        position: Point2D { x: 20.0, y: 20.0 },
        size: Size2D { width: 30.0, height: 20.0 },
        style: AnnotationStyle {
            color: "#ffffff".into(),
            background_color: "transparent".into(),
            last_background_color: None,
            font_size: 24.0,
            font_family: "Geist".into(),
            font_weight: Default::default(),
            font_style: Default::default(),
            text_decoration: Default::default(),
            text_align: Default::default(),
            text_animation: None,
        },
        z_index: 99,
        annotation_source: None,
        figure_data: None,
        blur_data: None,
    });
    state.doc.audio_tracks.push(AxcutAudioTrack {
        id: "aud_cur".into(),
        asset_id: "bgm_asset".into(),
        label: "BGM".into(),
        start_ms: 1000.0,
        end_ms: 7000.0,
        offset_ms: 0,
        duration_sec: 10.0,
        gain_db: 0.0,
        fade_in_ms: 0,
        fade_out_ms: 0,
        end_overflow_ms: None,
        muted: false,
        loop_enabled: false,
        loop_start_sec: None,
        kind: AudioTrackKind::Music,
        track_id: None,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        origin: RegionOrigin::User,
        level_keys: Vec::new(),
    });
    state.doc = openscreen_core::layout_regions::add_layout_change(
        &state.doc,
        4.0,
        LayoutPreset::DualFrame,
    );
    state.timeline_sec = 2.0;

    let lay = compute_editor_layout(&state, 1440.0, 900.0);

    // Disabled Undo/Redo -> Arrow; enabled Mode/Presets/Export -> Hand; Project badge -> TextIbeam
    assert_eq!(
        resolve_editor_cursor(&state, &lay, lay.undo_btn.x + 10.0, lay.undo_btn.y + 10.0),
        NativeCursorKind::Arrow
    );
    assert_eq!(
        resolve_editor_cursor(&state, &lay, lay.redo_btn.x + 10.0, lay.redo_btn.y + 10.0),
        NativeCursorKind::Arrow
    );
    assert_eq!(
        resolve_editor_cursor(&state, &lay, lay.presets_btn.x + 10.0, lay.presets_btn.y + 10.0),
        NativeCursorKind::Hand
    );
    assert_eq!(
        resolve_editor_cursor(
            &state,
            &lay,
            lay.project_badge_rect.x + 10.0,
            lay.project_badge_rect.y + 10.0
        ),
        NativeCursorKind::TextIbeam
    );

    // Once history has an undo entry, Undo -> Hand while Redo stays Arrow
    state.history.push_snapshot("Test", state.doc.clone());
    assert_eq!(
        resolve_editor_cursor(&state, &lay, lay.undo_btn.x + 10.0, lay.undo_btn.y + 10.0),
        NativeCursorKind::Hand
    );
    assert_eq!(
        resolve_editor_cursor(&state, &lay, lay.redo_btn.x + 10.0, lay.redo_btn.y + 10.0),
        NativeCursorKind::Arrow
    );

    // Splitters -> ResizeEw / ResizeNs
    assert_eq!(
        resolve_editor_cursor(&state, &lay, lay.inspector.x, lay.inspector.y + 80.0),
        NativeCursorKind::ResizeEw
    );
    assert_eq!(
        resolve_editor_cursor(&state, &lay, 300.0, lay.timeline_dock.y),
        NativeCursorKind::ResizeNs
    );

    // Preview annotation selected: corners -> ResizeNwse/ResizeNesw, body -> GrabMove; PiP -> GrabMove
    state.selected_id = Some("ann_cursor_test".into());
    let lay_sel = compute_editor_layout(&state, 1440.0, 900.0);
    let ov = lay_sel
        .overlays
        .iter()
        .find(|o| o.id == "ann_cursor_test")
        .expect("ann_cursor_test overlay");
    assert_eq!(
        hit_test_preview_annotation(&lay_sel.overlays, Some("ann_cursor_test"), ov.x, ov.y),
        Some(("ann_cursor_test".into(), CropHandleKind::Nw))
    );
    assert_eq!(
        resolve_editor_cursor(&state, &lay_sel, ov.x, ov.y),
        NativeCursorKind::ResizeNwse
    );
    assert_eq!(
        resolve_editor_cursor(&state, &lay_sel, ov.x + ov.width, ov.y),
        NativeCursorKind::ResizeNesw
    );
    assert_eq!(
        resolve_editor_cursor(&state, &lay_sel, ov.x + ov.width * 0.5, ov.y + ov.height * 0.5),
        NativeCursorKind::GrabMove
    );
    let pip = lay_sel.webcam_pip_preview_rect.expect("PiP rect");
    assert_eq!(
        resolve_editor_cursor(&state, &lay_sel, pip.x + pip.width * 0.5, pip.y + pip.height * 0.5),
        NativeCursorKind::GrabMove
    );
    assert_eq!(
        nearest_cam_anchor(
            RectF {
                x: lay_sel.viewport.x,
                y: lay_sel.viewport.y,
                width: lay_sel.viewport.width,
                height: lay_sel.viewport.height,
            },
            lay_sel.viewport.x + 8.0,
            lay_sel.viewport.y + 8.0
        ),
        CamAnchorKind::TopLeft
    );

    // Strip on top of the audio pill: edges -> ResizeEw, middle -> GrabMove; Layout seam -> ResizeEw
    let aud_pill = lay_sel
        .pills
        .iter()
        .find(|p| p.kind == TimelinePillKind::Audio && p.id == "aud_cur")
        .expect("audio pill");
    assert_eq!(
        resolve_editor_cursor(&state, &lay_sel, aud_pill.rect.x + 2.0, aud_pill.rect.y + 3.0),
        NativeCursorKind::ResizeEw
    );
    assert_eq!(
        resolve_editor_cursor(
            &state,
            &lay_sel,
            aud_pill.rect.x + aud_pill.rect.width - 2.0,
            aud_pill.rect.y + 3.0
        ),
        NativeCursorKind::ResizeEw
    );
    assert_eq!(
        resolve_editor_cursor(
            &state,
            &lay_sel,
            aud_pill.rect.x + aud_pill.rect.width * 0.5,
            aud_pill.rect.y + 3.0
        ),
        NativeCursorKind::GrabMove
    );
    let seam = lay_sel
        .layout_segments
        .iter()
        .find_map(|s| s.boundary_handle)
        .expect("layout seam handle");
    assert_eq!(
        resolve_editor_cursor(&state, &lay_sel, seam.x + seam.width * 0.5, seam.y + seam.height * 0.5),
        NativeCursorKind::ResizeEw
    );

    // Drag active -> ResizeNwse, drag released -> immediately re-resolves to Arrow on empty stage
    state.active_drag = Some(ActiveDrag::PreviewAnnotation {
        id: "ann_cursor_test".into(),
        handle: CropHandleKind::Se,
        anchor_x: 0.0,
        anchor_y: 0.0,
        viewport_rect: RectF { x: 0.0, y: 0.0, width: 100.0, height: 100.0 },
        orig_doc: Box::new(state.doc.clone()),
        start_doc: Box::new(state.doc.clone()),
    });
    assert_eq!(
        resolve_editor_cursor(&state, &lay_sel, lay_sel.stage.x + 4.0, lay_sel.stage.y + 4.0),
        NativeCursorKind::ResizeNwse
    );
    state.active_drag = None;
    assert_eq!(
        resolve_editor_cursor(&state, &lay_sel, lay_sel.stage.x + 4.0, lay_sel.stage.y + 4.0),
        NativeCursorKind::Arrow
    );

    // The final flag describes a separator after the row, not whether it is enabled.
    state.selected_id = None;
    state.dirty = false;
    state.app_menu_open = true;
    let menu_lay = compute_editor_layout(&state, 1440.0, 900.0);
    assert!(!menu_lay.app_menu_items.is_empty());
    for (id, _, rect, _) in &menu_lay.app_menu_items {
        assert_eq!(
            resolve_editor_cursor(&state, &menu_lay, rect.x + 12.0, rect.y + 8.0),
            NativeCursorKind::Hand,
            "{id:?}"
        );
        assert!(hit_test_editor_ui(&state, &menu_lay, rect.x + 12.0, rect.y + 8.0).is_some());
    }
    state.app_menu_open = false;

    // ManageRecordings Close footer (`dlg.mr.close`) must be clickable & Hand (regression test!)
    state.dialog = ActiveDialog::ManageRecordings;
    let mr_lay = compute_editor_layout(&state, 1440.0, 900.0);
    let close_btn = mr_lay
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.mr.close")
        .expect("dlg.mr.close");
    assert_eq!(
        resolve_editor_cursor(&state, &mr_lay, close_btn.rect.x + 10.0, close_btn.rect.y + 10.0),
        NativeCursorKind::Hand
    );
    assert!(
        hit_test_editor_ui(&state, &mr_lay, close_btn.rect.x + 10.0, close_btn.rect.y + 10.0)
            .is_some()
    );
}

#[test]
fn tooltips_and_help_popovers_including_settings_sync_mode_and_modals() {
    // 1. All 5 Inspector facets `?` button + open popover click absorption & Arrow cursor
    let mut state = demo_state("en");
    state.has_recorded_cursor_data = true;
    for facet in [
        InspectorFacet::Effects,
        InspectorFacet::Layout,
        InspectorFacet::Audio,
        InspectorFacet::Cursor,
        InspectorFacet::Transcript,
    ] {
        state.facet = facet;
        state.transcript_subtab = TranscriptSubtab::Transcript;
        state.help_popover_open = true;
        let lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            resolve_editor_tooltip(
                &state,
                &lay,
                lay.inspector_help_btn.x + 8.0,
                lay.inspector_help_btn.y + 8.0
            )
            .is_some(),
            "Facet {facet:?} `?` button missing tooltip"
        );
        let pop = inspector_help_popover_rect(lay.inspector);
        assert_eq!(
            resolve_editor_cursor(&state, &lay, pop.x + 20.0, pop.y + 20.0),
            NativeCursorKind::Arrow
        );
        assert!(hit_test_editor_ui(&state, &lay, pop.x + 20.0, pop.y + 20.0).is_none());
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &lay,
                lay.inspector_help_btn.x + 8.0,
                lay.inspector_help_btn.y + 8.0
            ),
            Some(UiControlHit::ToggleInspectorHelp)
        );
    }
    state.help_popover_open = false;

    // 2. Settings -> Voice & Lip-Sync -> Sync Mode `?` help button & interactive popover
    state.dialog = ActiveDialog::Settings;
    state.settings_tab = SettingsTab::VoiceLipSync;
    state.apply_panel_action(InspectorControlAction::SelectFalVideoModel(
        "sync-lipsync-v2-pro".into(),
    ));
    state.dialog_scroll_y = 260.0;
    let set_lay = compute_editor_layout(&state, 1440.0, 900.0);
    let sync_help = set_lay
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.set.tts.syncHelp")
        .expect("Settings Sync Mode `?` help button");
    assert_eq!(sync_help.action, InspectorControlAction::ToggleSettingsSyncHelp);
    assert!(resolve_editor_tooltip(
        &state,
        &set_lay,
        sync_help.rect.x + 8.0,
        sync_help.rect.y + 8.0
    )
    .is_some());
    state.apply_panel_action(InspectorControlAction::ToggleSettingsSyncHelp);
    assert!(state.settings_sync_help_open);
    let set_open_lay = compute_editor_layout(&state, 1440.0, 900.0);
    let panel = set_open_lay.dialog_panel.expect("settings panel");
    let pop = settings_sync_help_popover_rect(panel, Some(sync_help.rect));
    assert!(rect_inside_viewport(pop, 1440.0, 900.0));
    assert_eq!(
        resolve_editor_cursor(&state, &set_open_lay, pop.x + 12.0, pop.y + 12.0),
        NativeCursorKind::Arrow
    );
    assert!(hit_test_editor_ui(&state, &set_open_lay, pop.x + 12.0, pop.y + 12.0).is_none());
    // Closing dialog or switching tab dismisses popover cleanly
    state.apply_panel_action(InspectorControlAction::DialogSettingsTab(SettingsTab::Llm));
    assert!(!state.settings_sync_help_open);

    // 3. Modal icon-only buttons resolve tooltips & never leak background Undo tooltip
    state.dialog = ActiveDialog::Export;
    let exp_lay = compute_editor_layout(&state, 1440.0, 900.0);
    let close_x = exp_lay
        .dialog_controls
        .iter()
        .find(|c| c.id == "dlg.closeX")
        .expect("Export closeX");
    assert!(resolve_editor_tooltip(
        &state,
        &exp_lay,
        close_x.rect.x + 8.0,
        close_x.rect.y + 8.0
    )
    .is_some());
    assert!(resolve_editor_tooltip(
        &state,
        &exp_lay,
        exp_lay.undo_btn.x + 8.0,
        exp_lay.undo_btn.y + 8.0
    )
    .is_none());

    state.dialog = ActiveDialog::RecordSourcePicker;
    let src_lay = compute_editor_layout(&state, 1440.0, 900.0);
    let src_ref = src_lay
        .dialog_controls
        .iter()
        .find(|c| c.id == "src.refresh")
        .expect("src.refresh");
    assert!(resolve_editor_tooltip(
        &state,
        &src_lay,
        src_ref.rect.x + 8.0,
        src_ref.rect.y + 8.0
    )
    .is_some());

    // 4. Full-width (`1440x900`, `WIN-10`) AND compact TopBar Presets buttons get tooltips;
    //    Timeline SplitClip & Zoom buttons get tooltips.
    let full_en = demo_state("en");
    let full_lay = compute_editor_layout(&full_en, 1440.0, 900.0);
    assert!(full_lay.presets_btn.width > 40.0);
    assert!(
        resolve_editor_tooltip(
            &full_en,
            &full_lay,
            full_lay.presets_btn.x + 12.0,
            full_lay.presets_btn.y + 10.0
        )
        .is_some(),
        "Full-width HeaderBar Presets must expose hover tooltip (`WIN-10`)"
    );
    let mut compact_fr = demo_state("fr");
    compact_fr.available_update_version = Some("3.2.0".into());
    compact_fr.available_update_url = Some("https://example.com/os.exe".into());
    let compact_lay = compute_editor_layout(&compact_fr, 1024.0, 680.0);
    assert!(compact_lay.presets_btn.width <= 40.0);
    assert!(resolve_editor_tooltip(
        &compact_fr,
        &compact_lay,
        compact_lay.presets_btn.x + 8.0,
        compact_lay.presets_btn.y + 8.0
    )
    .is_some());
    let (_, split_r) = compact_lay
        .timeline_tools
        .iter()
        .find(|(k, _)| *k == TimelineToolKind::SplitClip)
        .copied()
        .expect("SplitClip tool");
    assert!(resolve_editor_tooltip(&compact_fr, &compact_lay, split_r.x + 8.0, split_r.y + 8.0).is_some());
    for zr in [
        compact_lay.timeline_zoom_out_btn,
        compact_lay.timeline_zoom_fit_btn,
        compact_lay.timeline_zoom_in_btn,
    ] {
        assert!(resolve_editor_tooltip(&compact_fr, &compact_lay, zr.x + 8.0, zr.y + 8.0).is_some());
    }
}

#[test]
fn layout_zero_gap_seam_clip_badges_and_transcript_floating_toolbar() {
    // 1. Layout lane zero-gap interior boundary slide + pinned outer edges + live Inspector range
    let mut state = demo_state("en");
    state.has_recorded_cursor_data = true;
    state.doc = openscreen_core::layout_regions::add_layout_change(
        &state.doc,
        4.0,
        LayoutPreset::DualFrame,
    );
    let runs_before = openscreen_core::layout_regions::layout_runs(&state.doc);
    assert_eq!(runs_before.len(), 2);
    let seg_id = runs_before[1].ids[0].clone();
    state.selected_id = Some(seg_id.clone());
    let before_lbl = compute_editor_layout(&state, 1440.0, 900.0)
        .inspector_controls
        .into_iter()
        .find(|c| c.id == "sel.layout.range")
        .expect("sel.layout.range before")
        .label;

    state.doc = openscreen_core::layout_regions::move_layout_boundary(&state.doc, &seg_id, 6.0);
    let runs_after = openscreen_core::layout_regions::layout_runs(&state.doc);
    assert_eq!(runs_after.len(), 2);
    assert!((runs_after[0].start - 0.0).abs() < 1e-6, "left outer edge pinned");
    assert!(
        (runs_after[0].end - runs_after[1].start).abs() < 1e-6,
        "zero gap between adjacent layout segments"
    );
    assert!((runs_after[1].start - 6.0).abs() < 1e-3);
    assert!((runs_after[1].end - 12.4).abs() < 1e-3, "right outer edge pinned");
    let after_lbl = compute_editor_layout(&state, 1440.0, 900.0)
        .inspector_controls
        .into_iter()
        .find(|c| c.id == "sel.layout.range")
        .expect("sel.layout.range after")
        .label;
    assert_ne!(before_lbl, after_lbl, "Inspector layout range must update live");

    // 2. Clip edit & delete badge thresholds allow compact clips cleanly
    assert!(clip_edit_badge_rect(RectF { x: 0.0, y: 0.0, width: 42.0, height: 60.0 }).is_some());
    assert!(clip_delete_badge_rect(RectF { x: 0.0, y: 0.0, width: 80.0, height: 60.0 }).is_some());
    assert!(clip_delete_badge_rect(RectF { x: 0.0, y: 0.0, width: 70.0, height: 60.0 }).is_none());

    // 3. Transcript floating contextual toolbar cursor + stay-open on mode/voice/camera + blur dismiss
    let mut tr_state = demo_state("en");
    tr_state.doc.transcripts.push(AxcutTranscript {
        asset_id: "asset_screen_1".into(),
        language: "en".into(),
        source_dsl_path: None,
        source_json_path: None,
        segments: vec![AxcutTranscriptSegment {
            id: "seg_0".into(),
            kind: TranscriptSegmentKind::Speech,
            start_sec: 0.0,
            end_sec: 3.0,
            text: "Hello native Windows editor".into(),
            word_ids: vec!["w0".into(), "w1".into(), "w2".into(), "w3".into()],
        }],
        words: vec![
            AxcutWord {
                id: "w0".into(),
                segment_id: "seg_0".into(),
                text: "Hello".into(),
                original_text: None,
                start_sec: 0.0,
                end_sec: 0.6,
                source: Some(WordSource::Asr),
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
            },
            AxcutWord {
                id: "w1".into(),
                segment_id: "seg_0".into(),
                text: "native".into(),
                original_text: None,
                start_sec: 0.7,
                end_sec: 1.3,
                source: Some(WordSource::Asr),
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
            },
            AxcutWord {
                id: "w2".into(),
                segment_id: "seg_0".into(),
                text: "Windows".into(),
                original_text: None,
                start_sec: 1.4,
                end_sec: 2.1,
                source: Some(WordSource::Asr),
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
            },
            AxcutWord {
                id: "w3".into(),
                segment_id: "seg_0".into(),
                text: "editor".into(),
                original_text: None,
                start_sec: 2.2,
                end_sec: 2.9,
                source: Some(WordSource::Asr),
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
            },
        ],
    });
    tr_state.facet = InspectorFacet::Transcript;
    tr_state.transcript_subtab = TranscriptSubtab::Transcript;
    let sheet = Sheet::new(&tr_state.doc);
    tr_state.narration_place(&sheet, 0, false);
    tr_state.narration_place(&sheet, 5, true);
    assert!(tr_state.narration.focused);

    let tr_lay = compute_editor_layout(&tr_state, 1440.0, 900.0);
    // Floating menu action buttons must show IDC_HAND (NEVER IDC_IBEAM!)
    let cut_btn = tr_lay
        .inspector_controls
        .iter()
        .find(|c| matches!(c.action, InspectorControlAction::Narration(NarrationAction::Cut)))
        .expect("Transcript floating Cut button");
    assert_eq!(
        resolve_editor_cursor(&tr_state, &tr_lay, cut_btn.rect.x + 8.0, cut_btn.rect.y + 8.0),
        NativeCursorKind::Hand
    );
    // Outside click blurs & dismisses floating contextual toolbar
    tr_state.narration.blur();
    assert!(!tr_state.narration.focused);
}

#[test]
fn hud_top_edge_drag_in_place_pivot_popover_flip_and_device_settings_parity() {
    let work_720 = RectF { x: 0.0, y: 0.0, width: 1280.0, height: 680.0 };
    let mut hud = HudPilotState::bottom_centered_in_work_area(
        work_720.x,
        work_720.y,
        work_720.width,
        work_720.height,
        false,
    );

    // 1. Empty bar padding resolves GrabMove (horizontal bar drags from any empty area), clickable buttons resolve Hand
    assert_eq!(
        resolve_hud_cursor(
            &hud,
            hud.bar_rect.x - hud.bounds.x + 62.0,
            hud.bar_rect.y - hud.bounds.y + 27.0
        ),
        NativeCursorKind::GrabMove
    );
    assert_eq!(
        resolve_hud_cursor(
            &hud,
            hud.record_btn.x - hud.bounds.x + 8.0,
            hud.record_btn.y - hud.bounds.y + 8.0
        ),
        NativeCursorKind::Hand
    );

    // 2. Drag all the way to the top edge of the monitor work area
    hud.move_bar_to_screen(220.0, 0.0, work_720, 4.0);
    assert!(hud.bar_rect.y >= work_720.y + 3.5 && hud.bar_rect.y <= work_720.y + 8.0);
    assert!(hud.bounds.y >= work_720.y - 0.5, "HUD window bounds stay inside work area");

    // 3. Horizontal popover near top edge auto-flips BELOW the bar (never off-screen above!)
    hud.open_popover = HudPopoverKind::DeviceSettings;
    hud.sync_popover_layout(&[], 0, &["Mic".into()], 0, &[], 0);
    let pop = hud.popover_rect.expect("DeviceSettings popover rect");
    assert!(
        pop.y >= hud.bar_rect.y + hud.bar_rect.height,
        "Top-edge HUD popover must flip below bar: bar={:?}, pop={pop:?}",
        hud.bar_rect
    );
    // Device Settings hides Camera quality when no camera is available
    assert!(
        !hud.popover_items
            .iter()
            .any(|it| matches!(it.action, HudPopoverAction::SelectCameraQuality(_))),
        "Camera quality chips must stay hidden when cameras list is empty"
    );
    // Popover Close & Refresh icon buttons provide tooltips
    assert_eq!(
        hud.tooltip_text_for(&HudHitAction::PopoverItem(HudPopoverAction::Close))
            .as_deref(),
        Some("Close")
    );
    assert_eq!(
        hud.tooltip_text_for(&HudHitAction::PopoverItem(HudPopoverAction::RefreshSources))
            .as_deref(),
        Some("Refresh")
    );
    hud.open_popover = HudPopoverKind::None;

    // 4. In-place H <-> V pivot at 720p keeps bar 100% inside work area with no off-screen clipping
    hud.move_bar_to_screen(40.0, 300.0, work_720, 8.0);
    let h_center_x = hud.bar_rect.x + hud.bar_rect.width * 0.5;
    hud.toggle_orientation_in_place(work_720, 8.0);
    assert!(hud.vertical_layout);
    assert!(
        hud.bar_rect.y >= work_720.y + 7.5
            && hud.bar_rect.y + hud.bar_rect.height <= work_720.y + work_720.height - 7.5,
        "Vertical HUD must fit cleanly inside 720p work area: {:?}",
        hud.bar_rect
    );
    assert!(
        hud.close_btn.y + hud.close_btn.height <= hud.bar_rect.y + hud.bar_rect.height + 0.5,
        "Quit button must stay inside vertical HUD bar: close={:?}, bar={:?}",
        hud.close_btn,
        hud.bar_rect
    );
    // Pivot back to Horizontal keeps it anchored near its previous x without jumping to bottom-center
    let v_center_x = hud.bar_rect.x + hud.bar_rect.width * 0.5;
    assert!((v_center_x - h_center_x).abs() < 400.0);
    hud.toggle_orientation_in_place(work_720, 8.0);
    assert!(!hud.vertical_layout);
    assert!(
        hud.bar_rect.x >= work_720.x + 7.5
            && hud.bar_rect.x + hud.bar_rect.width <= work_720.x + work_720.width - 7.5,
        "Horizontal HUD after V->H pivot must stay inside work area: {:?}",
        hud.bar_rect
    );

    // 5. Horizontal pivot after dragging (pre_vertical_bar_pos = None) keeps bar near pivot
    hud.vertical_layout = true;
    hud.recompute_layout();
    hud.move_bar_to_screen(520.0, 200.0, work_720, 8.0);
    let dragged_cx = hud.bar_rect.x + hud.bar_rect.width * 0.5;
    hud.toggle_orientation_in_place(work_720, 8.0);
    let pivoted_cx = hud.bar_rect.x + hud.bar_rect.width * 0.5;
    assert!(
        (pivoted_cx - dragged_cx).abs() < 4.0,
        "V->H pivot after drag must stay anchored around bar center: dragged={dragged_cx}, pivoted={pivoted_cx}"
    );

    // 6. Horizontal LanguageMenu anchors near Settings button instead of screen x=0
    hud.open_popover = HudPopoverKind::LanguageMenu;
    hud.sync_popover_layout(&[], 0, &[], 0, &[], 0);
    let lang_pop = hud.popover_rect.expect("LanguageMenu popover rect");
    let settings_cx = hud.device_settings_btn.x + hud.device_settings_btn.width * 0.5;
    let lang_cx = lang_pop.x + lang_pop.width * 0.5;
    assert!(
        (lang_cx - settings_cx).abs() < 120.0,
        "LanguageMenu must anchor near Settings: settings_cx={settings_cx}, lang_cx={lang_cx}"
    );
    hud.open_popover = HudPopoverKind::None;

    // 7. Recording unlocks Settings (for General actions) while locking device mutations
    hud.recording = true;
    assert!(!hud.is_action_locked(&HudHitAction::OpenDeviceSettings));
    assert!(hud.is_popover_action_locked(&HudPopoverAction::SelectMic(0)));
    assert!(!hud.is_popover_action_locked(&HudPopoverAction::ToggleBarLayout));
    assert!(!hud.is_popover_action_locked(&HudPopoverAction::HideHudFromSettings));
    assert_eq!(
        hud.tooltip_shortcut_for(&HudHitAction::ToggleRecord).as_deref(),
        Some("Shift+Alt+S")
    );
    assert_eq!(
        hud.tooltip_shortcut_for(&HudHitAction::PauseResume).as_deref(),
        Some("Shift+Alt+P")
    );
    assert_eq!(hud.tooltip_shortcut_for(&HudHitAction::ToggleMic), None);
    assert_eq!(hud.tooltip_shortcut_for(&HudHitAction::CloseHud), None);
    assert_eq!(hud.tooltip_shortcut_for(&HudHitAction::ToggleCursor), None);
    hud.recording = false;
    hud.saving = true;
    assert!(hud.is_action_locked(&HudHitAction::OpenDeviceSettings));
    hud.saving = false;

    // 8. French locale translates Settings title, tabs, General rows, and Notes tooltips
    hud.set_locale("fr");
    assert_eq!(
        hud.tooltip_text_for(&HudHitAction::OpenDeviceSettings).as_deref(),
        Some("Paramètres")
    );
    hud.notes_open = true;
    assert_eq!(
        hud.tooltip_text_for(&HudHitAction::ToggleNotes).as_deref(),
        Some("Fermer les notes")
    );
    hud.notes_open = false;
    hud.open_popover = HudPopoverKind::DeviceSettings;
    hud.settings_tab = HudSettingsTab::General;
    hud.sync_popover_layout(&[], 0, &[], 0, &[], 0);
    assert!(hud
        .popover_items
        .iter()
        .any(|it| it.id == "hud.pop.settingsTab.devices" && it.label == "Périphériques"));
    assert!(hud
        .popover_items
        .iter()
        .any(|it| it.id == "hud.pop.settingsTab.general" && it.label == "Général"));
    assert!(hud
        .popover_items
        .iter()
        .any(|it| it.id == "hud.pop.general.hotkeys"
            && it.label == "Raccourcis globaux"
            && !it.sublabel.is_empty()));
}

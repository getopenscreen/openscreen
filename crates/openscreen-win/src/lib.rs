//! Windows native zero-copy pilot shell (`Win32` + `D3D11` + `DirectComposition` +
//! `Direct2D` + `DirectWrite`).
//!
//! Compiles on all platforms (cross-platform UI model, tokens `v4.css`, UIA tree,
//! IME state, hit-testing) and enables the real GPU/Win32 backend under `#[cfg(windows)]`.

pub mod audio_wasapi;
pub mod bitmap_cache;
pub mod capture;
pub mod chat_store;
pub mod dialogs_layout;
pub mod icons;
pub mod inspector_layout;
pub mod lucide_data;
pub mod mcp_runtime;
pub mod presets_store;
pub mod recordings_store;
pub mod settings_store;
pub mod shortcuts_store;
pub mod theme;
pub mod transcript_ops;
pub mod uia;
pub mod ui_model;
pub mod vault;

#[cfg(all(windows, feature = "compositor-bridge"))]
pub mod compositor_bridge;
#[cfg(windows)]
pub mod gpu_dialogs;
#[cfg(windows)]
pub mod win_gpu;
#[cfg(windows)]
pub mod win_shell;

#[cfg(test)]
mod tests {
    use openscreen_core::document::{
        create_empty_document, AnnotationStyle, AnnotationType, AssetKind, AxcutAnnotationRegion,
        AxcutAsset, AxcutClip, AxcutZoomRegion, Point2D, RegionOrigin, Size2D, ZoomFocus,
    };

    use crate::theme::{is_rtl_locale, LocaleBundle, ThemeMode, ThemeTokens, SUPPORTED_LOCALES};
    use crate::ui_model::{
        build_uia_tree, compute_editor_layout, hit_test_editor_ui, ActiveDialog, EditorPilotState,
        EditorWorkspaceMode, HudPilotState, ImeCompositionState, InspectorFacet, UiControlHit,
        UiaRole,
    };

    fn pilot_sample_doc() -> openscreen_core::document::AxcutDocument {
        let mut doc = create_empty_document("win_pilot", "Win32 Pilot Demo", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(20.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "clip_1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(20.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 20.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main Clip".into(),
            crop_region: None,
            rotation: None,
        });
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "zoom_1".into(),
            start_ms: 4000.0,
            end_ms: 10000.0,
            clip_id: Some("clip_1".into()),
            source_start_sec: Some(4.0),
            source_end_sec: Some(10.0),
            depth: 2,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: None,
            rotation_preset: None,
            custom_scale: None,
            source: None,
            hide_cursor: None,
        });
        doc.annotations.push(AxcutAnnotationRegion {
            id: "ann_1".into(),
            start_ms: 0.0,
            end_ms: 15000.0,
            clip_id: Some("clip_1".into()),
            source_start_sec: Some(0.0),
            source_end_sec: Some(15.0),
            kind: AnnotationType::Text,
            content: "Callout".into(),
            text_content: Some("Callout".into()),
            image_content: None,
            space: None,
            position: Point2D { x: 20.0, y: 20.0 },
            size: Size2D {
                width: 30.0,
                height: 20.0,
            },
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
            z_index: 2,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });
        doc
    }

    #[test]
    fn v4_tokens_18_locales_uia_ime_and_hud_click_through_harness() {
        assert_eq!(SUPPORTED_LOCALES.len(), 18);
        assert!(is_rtl_locale("ar"));
        assert!(is_rtl_locale("fa"));
        assert!(!is_rtl_locale("ja-JP"));

        let locales_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../src/i18n/locales");
        if locales_dir.is_dir() {
            let fr_bundle = LocaleBundle::load_from_dir(&locales_dir, "fr");
            assert!(!fr_bundle.strings.is_empty());
            assert!(!fr_bundle.rtl);
            assert_eq!(fr_bundle.get("editor.topbar.export", "Export"), "Exporter");
            let ar_bundle = LocaleBundle::load_from_dir(&locales_dir, "ar");
            assert!(ar_bundle.rtl);
        }

        let dark = ThemeTokens::dark();
        let light = ThemeTokens::light();
        assert_eq!(dark.playhead, light.playhead);
        assert!(dark.bg.r < light.bg.r);

        // HUD click-through hit testing
        let hud = HudPilotState::bottom_centered(1920.0, 1080.0, true);
        assert!(!hud.hit_test_interactive(hud.bounds.x + 8.0, hud.bounds.y + 8.0));
        assert!(hud.hit_test_interactive(hud.record_btn.x + 8.0, hud.record_btn.y + 8.0));
        assert!(hud.hit_test_interactive(hud.studio_btn.x + 12.0, hud.studio_btn.y + 10.0));

        // Editor layout + hit-testing + RTL UIA tree
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "ar");
        state.timeline_sec = 5.0;
        let layout = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(layout.rtl);
        assert!(layout.inspector.x < layout.stage.x);

        // TopBar mode, chat toggle, 5-facet inspector rail hits
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &layout,
                layout.chat_toggle_btn.x + 10.0,
                layout.chat_toggle_btn.y + 10.0,
            ),
            Some(UiControlHit::ToggleChatPanel)
        );
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &layout,
                layout.mode_rec_btn.x + 10.0,
                layout.mode_rec_btn.y + 8.0,
            ),
            Some(UiControlHit::SetMode(EditorWorkspaceMode::Rec))
        );
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &layout,
                layout.export_btn.x + 10.0,
                layout.export_btn.y + 8.0,
            ),
            Some(UiControlHit::OpenDialog(ActiveDialog::Export))
        );
        assert_eq!(layout.inspector_facet_btns.len(), 5);
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &layout,
                layout.inspector_facet_btns[3].1.x + 10.0,
                layout.inspector_facet_btns[3].1.y + 10.0,
            ),
            Some(UiControlHit::SelectFacet(InspectorFacet::Cursor))
        );

        // Transport button hit
        let play_hit = hit_test_editor_ui(
            &state,
            &layout,
            layout.transport_play_btn.x + 10.0,
            layout.transport_play_btn.y + 10.0,
        );
        assert_eq!(play_hit, Some(UiControlHit::PlayPause));

        // Scrub bar hit in RTL reverses fraction cleanly
        let scrub_hit = hit_test_editor_ui(
            &state,
            &layout,
            layout.scrub_track.x + layout.scrub_track.width * 0.25,
            layout.scrub_track.y + 8.0,
        );
        match scrub_hit {
            Some(UiControlHit::ScrubToSec(sec)) => assert!((sec - 15.0).abs() < 0.1),
            other => panic!("expected ScrubToSec, got {other:?}"),
        }

        // UIA accessibility tree preserves roles & locale across 18 locales
        let uia = build_uia_tree(&state, &layout);
        assert_eq!(uia.role, UiaRole::Window);
        assert_eq!(uia.locale, "ar");
        assert!(uia.rtl);
        assert_eq!(uia.children.len(), 4);

        // IME CJK composition -> commit cycle
        let mut ime = ImeCompositionState::default();
        ime.start_composition();
        ime.update_composition("nihon", 5);
        assert_eq!(ime.display_text(), "nihon");
        ime.commit_result("日本");
        ime.end_composition();
        assert_eq!(ime.display_text(), "日本");
        ime.push_char('語');
        assert_eq!(ime.display_text(), "日本語");

        // Undo/Redo commands + ExportPlan + AgentLoop wiring on EditorPilotState
        state
            .apply_command(openscreen_core::commands::DocumentCommand::SplitClip {
                clip_id: "clip_1".into(),
                at_timeline_sec: 10.0,
            })
            .unwrap();
        assert_eq!(state.doc.timeline.clips.len(), 2);
        assert_eq!(state.undo().as_deref(), Some("Split clip"));
        assert_eq!(state.doc.timeline.clips.len(), 1);
        assert_eq!(state.redo().as_deref(), Some("Split clip"));
        assert_eq!(state.doc.timeline.clips.len(), 2);

        let plan = state
            .build_current_export_plan(std::path::PathBuf::from("render.mp4"))
            .unwrap();
        assert_eq!(plan.total_frames, 1200);

        let mut mock = openscreen_core::ai::MockWireTransport::from_turns([
            openscreen_core::ai::ModelTurnOutput {
                text: "Done inspecting project.".into(),
                tool_calls: Vec::new(),
                usage: None,
                raw_sse: None,
            },
        ]);
        let reply = state.trigger_chat_turn("Status?", &mut mock).unwrap();
        assert_eq!(reply, "Done inspecting project.");
    }

    #[cfg(windows)]
    #[test]
    fn windows_offscreen_d3d11_hlsl_d2d_directwrite_and_dcomp_smoke() {
        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new()
            .expect("D3D11 + D2D + DirectWrite + DirectComposition init failed");

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.timeline_sec = 4.5;

        let summary = pipeline
            .run_offscreen_smoke(&state)
            .expect("Offscreen zero-copy render pass failed");
        assert_eq!(summary.width, 1280);
        assert_eq!(summary.height, 720);
        assert!(summary.zero_copy_valid);
        assert!(summary.ltr_hit_test.layout_width > 40.0);
        assert!(!summary.ltr_hit_test.rtl);
        assert!(summary.rtl_hit_test.rtl);
        assert!(summary.rtl_hit_test.layout_width > 20.0);
    }

    #[test]
    fn electron_legacy_editor_units_and_wallpaper_controls_parity() {
        use crate::ui_model::{BgTabKind, InspectorControlAction};
        let mut doc = pilot_sample_doc();
        if let Some(asset) = doc.assets.first_mut() {
            asset.video = Some(openscreen_core::document::AxcutAssetVideo {
                codec: "h264".into(),
                width: 960,
                height: 540,
                fps: 60.0,
            });
        }
        doc.legacy_editor = Some(serde_json::json!({
            "wallpaper": "/wallpapers/wallpaper9.jpg",
            "frame": "none",
            "shadowIntensity": 0,
            "backgroundBlur": 0,
            "motionBlurAmount": 0,
            "borderRadius": 0,
            "padding": 59
        }));
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        assert_eq!(state.padding_pct, 59.0);
        assert_eq!(state.roundness_px, 0.0);
        assert_eq!(state.bg_tab, BgTabKind::Image);
        assert_eq!(state.auto_dims_label(), "960×602");

        let layout = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(layout.inspector_content_height > layout.inspector_body_rect.height);
        assert_eq!(layout.inspector_controls.iter().filter(|c| c.id.starts_with("fx.wp.")).count(), 19);

        state.apply_panel_action(InspectorControlAction::SelectWallpaperNum(1));
        assert_eq!(state.wallpaper_value, "/wallpapers/wallpaper1.jpg");
        state.apply_panel_action(InspectorControlAction::SelectGradientPreset(1));
        assert!(state.doc.legacy_editor.as_ref().unwrap().get("wallpaperGradient").is_some());

        // Slice 4B parity checks: audio hint placeholders resolved, 5 TTS providers incl. HeyGen,
        // Style Presets, and GenerateVoiceover adding a real timeline Lane 5 pill
        let aud_hint = state.tr_audio_hint();
        assert!(aud_hint.contains('M') && aud_hint.contains('V'));
        assert!(!aud_hint.contains("{{"));
        assert!(crate::ui_model::TTS_PROVIDERS.contains(&"HeyGen"));
        assert_eq!(crate::ui_model::TTS_PROVIDERS.len(), 5);

        state.apply_panel_action(InspectorControlAction::ApplyStudioPreset(1));
        assert_eq!(state.wallpaper_value, "/wallpapers/wallpaper1.jpg");
        assert_eq!(state.padding_pct, 48.0);
        assert!(!state.presets_menu_open);

        assert_eq!(state.doc.audio_tracks.len(), 0);
        state.apply_panel_action(InspectorControlAction::GenerateVoiceover);
        assert_eq!(state.doc.audio_tracks.len(), 1);
        let lay_after = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_after
            .pills
            .iter()
            .any(|p| p.kind == crate::ui_model::TimelinePillKind::Audio));
    }

    #[test]
    fn native_cursor_pill_resize_handles_and_zoom_trails_parity() {
        use crate::ui_model::{
            pill_resize_edge_hit, resolve_editor_cursor, resolve_hud_cursor, zoom_transition_sec,
            ActiveDrag, HudPilotState, NativeCursorKind, PillEdge, TimelinePillKind,
            ZoomTrailKind,
        };
        let mut doc = pilot_sample_doc();
        // Two close zooms (<1.5s gap) plus trim overlap test
        doc.zoom_ranges = vec![
            openscreen_core::document::AxcutZoomRegion {
                id: "z1".into(),
                start_ms: 2000.0,
                end_ms: 4000.0,
                clip_id: None,
                source_start_sec: None,
                source_end_sec: None,
                depth: 3, // 1.80x -> ~0.92s transition
                focus: openscreen_core::document::ZoomFocus { cx: 0.5, cy: 0.5 },
                focus_mode: None,
                rotation_preset: None,
                custom_scale: None,
                source: None,
                hide_cursor: None,
            },
            openscreen_core::document::AxcutZoomRegion {
                id: "z2".into(),
                start_ms: 4800.0,
                end_ms: 7000.0,
                clip_id: None,
                source_start_sec: None,
                source_end_sec: None,
                depth: 3,
                focus: openscreen_core::document::ZoomFocus { cx: 0.5, cy: 0.5 },
                focus_mode: None,
                rotation_preset: None,
                custom_scale: None,
                source: None,
                hide_cursor: None,
            },
        ];
        doc.timeline.trim_ranges.push(openscreen_core::document::AxcutTrimRange {
            id: "tr1".into(),
            asset_id: "asset_screen_1".into(),
            clip_id: None,
            start_sec: 7.2,
            end_sec: 8.5,
            reason: "cut".into(),
            origin: openscreen_core::document::RegionOrigin::User,
        });
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        let layout = compute_editor_layout(&state, 1440.0, 900.0);

        // Physics zoom trails: z1 ZoomIn, z1->z2 Pan bridge, z2 ZoomOut with trim cut_rect
        assert!((zoom_transition_sec(1.8) - 0.923).abs() < 0.02);
        assert!(layout
            .zoom_trails
            .iter()
            .any(|t| t.zoom_id == "z1" && t.kind == ZoomTrailKind::ZoomIn));
        assert!(layout
            .zoom_trails
            .iter()
            .any(|t| t.zoom_id == "z1" && t.kind == ZoomTrailKind::Pan));
        let z2_out = layout
            .zoom_trails
            .iter()
            .find(|t| t.zoom_id == "z2" && t.kind == ZoomTrailKind::ZoomOut)
            .expect("z2 zoom out trail");
        assert!(z2_out.cut_rect.is_some());

        // Cursor resolution across buttons, inputs, stage, and pill handles
        let exp_c = layout.export_btn;
        assert_eq!(
            resolve_editor_cursor(&state, &layout, exp_c.x + 10.0, exp_c.y + 10.0),
            NativeCursorKind::Hand
        );
        let badge = layout.project_badge_rect;
        assert_eq!(
            resolve_editor_cursor(&state, &layout, badge.x + 12.0, badge.y + 12.0),
            NativeCursorKind::TextIbeam
        );
        assert_eq!(
            resolve_editor_cursor(&state, &layout, layout.stage.x + 8.0, layout.stage.y + 8.0),
            NativeCursorKind::Arrow
        );

        let z1_pill = layout.pills.iter().find(|p| p.id == "z1").unwrap();
        assert_eq!(
            pill_resize_edge_hit(z1_pill.rect, TimelinePillKind::Zoom, z1_pill.rect.x + 2.0, z1_pill.rect.y + 8.0),
            Some(PillEdge::Left)
        );
        assert_eq!(
            pill_resize_edge_hit(
                z1_pill.rect,
                TimelinePillKind::Zoom,
                z1_pill.rect.x + z1_pill.rect.width - 2.0,
                z1_pill.rect.y + 8.0
            ),
            Some(PillEdge::Right)
        );
        assert_eq!(
            resolve_editor_cursor(&state, &layout, z1_pill.rect.x + 2.0, z1_pill.rect.y + 8.0),
            NativeCursorKind::ResizeEw
        );
        assert_eq!(
            resolve_editor_cursor(
                &state,
                &layout,
                z1_pill.rect.x + z1_pill.rect.width * 0.5,
                z1_pill.rect.y + 8.0
            ),
            NativeCursorKind::GrabMove
        );

        // Compact narrow pill outside handles
        let tiny_rect = crate::ui_model::RectF {
            x: 300.0,
            y: 700.0,
            width: 10.0,
            height: 22.0,
        };
        assert_eq!(
            pill_resize_edge_hit(tiny_rect, TimelinePillKind::Zoom, 296.0, 710.0),
            Some(PillEdge::Left)
        );
        assert_eq!(
            pill_resize_edge_hit(tiny_rect, TimelinePillKind::Zoom, 314.0, 710.0),
            Some(PillEdge::Right)
        );

        // Active resize forces ResizeEw regardless of coordinate
        state.active_drag = Some(ActiveDrag::TimelinePillResizeRight {
            id: "z1".into(),
            kind: TimelinePillKind::Zoom,
            orig_start_sec: 2.0,
            orig_end_sec: 4.0,
        });
        assert_eq!(
            resolve_editor_cursor(&state, &layout, 10.0, 10.0),
            NativeCursorKind::ResizeEw
        );

        // HUD cursor resolution
        let hud = HudPilotState::bottom_centered(1920.0, 1080.0, false);
        assert_eq!(
            resolve_hud_cursor(&hud, hud.studio_btn.x - hud.bounds.x + 12.0, 24.0),
            NativeCursorKind::Hand
        );
        assert_eq!(
            resolve_hud_cursor(&hud, hud.drag_btn.x - hud.bounds.x + 6.0, 24.0),
            NativeCursorKind::GrabMove
        );

        // Rail edit-clip button & clip pencil badge show Hand; EditClip sliders show ResizeEw; Settings TextInput shows TextIbeam
        state.active_drag = None;
        let rail_edit = layout.rail_edit_clip_btn;
        assert_eq!(
            resolve_editor_cursor(&state, &layout, rail_edit.x + 10.0, rail_edit.y + 10.0),
            NativeCursorKind::Hand
        );
        let clip_pill = layout
            .pills
            .iter()
            .find(|p| p.kind == TimelinePillKind::Clip)
            .expect("clip pill");
        let badge_r = crate::ui_model::clip_edit_badge_rect(clip_pill.rect).expect("clip edit badge");
        assert_eq!(
            resolve_editor_cursor(&state, &layout, badge_r.x + 6.0, badge_r.y + 6.0),
            NativeCursorKind::Hand
        );
        state.open_edit_clip(Some(&clip_pill.id));
        let dlg_layout = compute_editor_layout(&state, 1440.0, 900.0);
        let crop_r = dlg_layout.edit_clip_crop_rect.expect("edit clip crop rect");
        assert_eq!(
            resolve_editor_cursor(&state, &dlg_layout, crop_r.x, crop_r.y),
            NativeCursorKind::ResizeNwse
        );
        assert_eq!(
            resolve_editor_cursor(&state, &dlg_layout, crop_r.x + crop_r.width, crop_r.y),
            NativeCursorKind::ResizeNesw
        );
        assert_eq!(
            resolve_editor_cursor(&state, &dlg_layout, crop_r.x + crop_r.width * 0.5, crop_r.y),
            NativeCursorKind::ResizeNs
        );
        assert_eq!(
            resolve_editor_cursor(&state, &dlg_layout, crop_r.x + crop_r.width, crop_r.y + crop_r.height * 0.5),
            NativeCursorKind::ResizeEw
        );
        assert_eq!(
            resolve_editor_cursor(
                &state,
                &dlg_layout,
                crop_r.x + crop_r.width * 0.5,
                crop_r.y + crop_r.height * 0.5
            ),
            NativeCursorKind::GrabMove
        );
        let trim_r = dlg_layout
            .edit_clip_trim_track_rect
            .expect("edit clip trim track rect");
        assert_eq!(
            resolve_editor_cursor(&state, &dlg_layout, trim_r.x + 1.0, trim_r.y + trim_r.height * 0.5),
            NativeCursorKind::ResizeEw
        );
        state.dialog = ActiveDialog::Settings;
        let set_layout = compute_editor_layout(&state, 1440.0, 900.0);
        let input_ctrl = set_layout
            .dialog_controls
            .iter()
            .find(|c| c.kind == crate::ui_model::PanelControlKind::TextInput)
            .expect("settings text input");
        assert_eq!(
            resolve_editor_cursor(&state, &set_layout, input_ctrl.rect.x + 10.0, input_ctrl.rect.y + 10.0),
            NativeCursorKind::TextIbeam
        );
    }

    #[test]
    fn inspector_auto_sizing_never_overlaps_timeline_and_scrolls_to_bottom() {
        use crate::ui_model::{InspectorFacet, ALL_INSPECTOR_FACETS};
        for &(vw, vh) in &[(960.0_f32, 640.0), (1280.0, 720.0), (1440.0, 900.0), (1920.0, 1080.0)] {
            for &facet in &ALL_INSPECTOR_FACETS {
                let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "fr");
                state.facet = facet;
                state.inspector_open = true;
                let base_layout = compute_editor_layout(&state, vw, vh);
                assert!(
                    base_layout.inspector.y + base_layout.inspector.height <= base_layout.timeline_dock.y - 11.5,
                    "inspector overlapped timeline at {vw}x{vh} facet={facet:?}: insp_bottom={}, timeline_y={}",
                    base_layout.inspector.y + base_layout.inspector.height,
                    base_layout.timeline_dock.y
                );
                assert!(
                    base_layout.inspector_body_rect.y + base_layout.inspector_body_rect.height
                        <= base_layout.inspector.y + base_layout.inspector.height,
                    "inspector body overflowed card at {vw}x{vh}"
                );
                let max_scroll = (base_layout.inspector_content_height
                    - base_layout.inspector_body_rect.height)
                    .max(0.0);
                state.inspector_scroll_y = max_scroll;
                let scrolled = compute_editor_layout(&state, vw, vh);
                if let Some(last) = scrolled.inspector_controls.last() {
                    let last_bottom = last.rect.y + last.rect.height;
                    let body_bottom =
                        scrolled.inspector_body_rect.y + scrolled.inspector_body_rect.height;
                    assert!(
                        last_bottom <= body_bottom + 1.0,
                        "last control truncated below inspector body at {vw}x{vh} facet={facet:?}: {last_bottom} > {body_bottom}"
                    );
                }
                let _ = InspectorFacet::Effects;
            }
        }
    }

    #[test]
    fn edit_clip_badge_rail_button_and_apply_mutate_document_with_undo() {
        use crate::ui_model::{clip_edit_badge_rect, InspectorControlAction, TimelinePillKind};
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        let layout = compute_editor_layout(&state, 1440.0, 900.0);

        // 1. Clicking right rail Pencil opens EditClip
        let rail_btn = layout.rail_edit_clip_btn;
        assert_eq!(
            hit_test_editor_ui(&state, &layout, rail_btn.x + 8.0, rail_btn.y + 8.0),
            Some(UiControlHit::OpenEditClip(None))
        );

        // 2. Clicking Pencil badge directly on clip pill opens EditClip for that clip ID
        let clip_pill = layout
            .pills
            .iter()
            .find(|p| p.kind == TimelinePillKind::Clip)
            .expect("clip pill");
        let badge = clip_edit_badge_rect(clip_pill.rect).expect("badge rect");
        assert_eq!(
            hit_test_editor_ui(&state, &layout, badge.x + 6.0, badge.y + 6.0),
            Some(UiControlHit::OpenEditClip(Some("clip_1".into())))
        );

        // 3. Open modal, mutate trim + crop + rotation, apply, verify, and undo
        state.open_edit_clip(Some("clip_1"));
        assert_eq!(state.dialog, ActiveDialog::EditClip);
        state.apply_panel_action(InspectorControlAction::EditClipSetStart(2.0));
        state.apply_panel_action(InspectorControlAction::EditClipSetEnd(14.0));
        state.apply_panel_action(InspectorControlAction::EditClipSetCropX(0.1));
        state.apply_panel_action(InspectorControlAction::EditClipSetCropW(0.75));
        state.apply_panel_action(InspectorControlAction::EditClipSetRotation(90));
        state.apply_panel_action(InspectorControlAction::EditClipApply);

        assert_eq!(state.dialog, ActiveDialog::None);
        let c = &state.doc.timeline.clips[0];
        assert!((c.source_start_sec - 2.0).abs() < 1e-6);
        assert_eq!(c.source_end_sec, Some(14.0));
        assert!((c.timeline_end_sec - c.timeline_start_sec - 12.0).abs() < 1e-6);
        assert_eq!(c.rotation, Some(90));
        assert!(c.crop_region.is_some());

        assert!(state.undo().is_some());
        let restored = &state.doc.timeline.clips[0];
        assert_eq!(restored.source_start_sec, 0.0);
        assert_eq!(restored.source_end_sec, Some(20.0));
        assert_eq!(restored.rotation, None);
        assert!(restored.crop_region.is_none());
    }

    #[test]
    fn settings_persistence_and_vault_roundtrip_for_llm_stt_tts() {
        use crate::settings_store::{
            load_persisted_settings, resolve_tts_api_key, save_persisted_settings,
            tts_secret_account, LLM_PROVIDER_SPECS,
        };
        use crate::ui_model::{InspectorControlAction, SettingsTab};
        use openscreen_core::ai_http::HttpsTransportConfig;
        use openscreen_core::secrets::{
            llm_secret_account, resolve_provider_api_key, InMemorySecretStore, SecretStore,
            SecretString,
        };

        let temp_dir = std::env::temp_dir().join(format!(
            "openscreen_win_settings_{}",
            openscreen_core::store::next_unique_id("t")
        ));
        let vault = InMemorySecretStore::new();
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "fr");
        state.hydrate_settings(temp_dir.clone(), &vault);

        // Canonical LLM provider ID ("google", not "gemini") + transport config works for every registered provider
        assert_eq!(state.provider_id, "google");
        for (idx, (pid, _)) in LLM_PROVIDER_SPECS.iter().enumerate() {
            state.apply_panel_action(InspectorControlAction::SelectLlmProvider(idx));
            assert_eq!(&state.provider_id, pid);
            let base = (!state.llm_base_url.is_empty()).then_some(state.llm_base_url.as_str());
            let cfg = HttpsTransportConfig::for_provider(pid, SecretString::new("sk-test-123"), base);
            assert!(cfg.is_ok(), "for_provider failed for {pid}: {cfg:?}");
        }

        // Save LLM + TTS secrets into vault & round-trip persisted JSON settings
        state.apply_panel_action(InspectorControlAction::SelectLlmProvider(0));
        state.model_id = "gemini-3-flash-preview".into();
        state.apply_panel_action(InspectorControlAction::SelectSttLanguage("fr"));
        state.apply_panel_action(InspectorControlAction::SelectTtsProvider(4)); // HeyGen
        state.tts_voice = "voice_fr_studio".into();
        vault
            .set_secret(&llm_secret_account("google"), &SecretString::new("AIza-roundtrip-key"))
            .unwrap();
        vault
            .set_secret(&tts_secret_account("heygen"), &SecretString::new("hg-roundtrip-key"))
            .unwrap();
        save_persisted_settings(&temp_dir, &state.to_persisted_settings()).unwrap();

        let loaded = load_persisted_settings(&temp_dir);
        assert_eq!(loaded.llm_config.provider, "google");
        assert_eq!(loaded.llm_config.model, "gemini-3-flash-preview");
        assert_eq!(loaded.tts_audio_config.tts_provider, "heygen");
        assert_eq!(loaded.tts_audio_config.tts_voice, "voice_fr_studio");
        assert_eq!(loaded.tts_audio_config.stt_language, "fr");

        let mut reloaded = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "fr");
        reloaded.hydrate_settings(temp_dir.clone(), &vault);
        assert_eq!(reloaded.model_id, "gemini-3-flash-preview");
        assert_eq!(reloaded.tts_voice, "voice_fr_studio");
        assert_eq!(reloaded.stt_language, "fr");
        let (llm_key, _) = resolve_provider_api_key(&vault, "google", &[]).unwrap();
        assert_eq!(llm_key.unwrap().expose(), "AIza-roundtrip-key");
        let (tts_key, _) = resolve_tts_api_key(&vault, "heygen").unwrap();
        assert_eq!(tts_key.unwrap().expose(), "hg-roundtrip-key");

        reloaded.dialog = ActiveDialog::Settings;
        reloaded.settings_tab = SettingsTab::TtsHeygen;
        let dlg_layout = compute_editor_layout(&reloaded, 1440.0, 900.0);
        assert!(dlg_layout
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.voice" && c.value_label == "voice_fr_studio"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn edit_clip_crop_handles_ratio_lock_and_trim_track_interactions() {
        use crate::ui_model::{
            apply_crop_drag, fit_crop_to_ratio, hit_test_crop_handles, hit_test_edit_clip_trim,
            CropHandleKind, EditClipTrimHandle, InspectorControlAction,
        };

        let r = crate::ui_model::RectF {
            x: 100.0,
            y: 80.0,
            width: 320.0,
            height: 180.0,
        };
        assert_eq!(hit_test_crop_handles(r, 100.0, 80.0, false), Some(CropHandleKind::Nw));
        assert_eq!(hit_test_crop_handles(r, 420.0, 80.0, false), Some(CropHandleKind::Ne));
        assert_eq!(hit_test_crop_handles(r, 100.0, 260.0, false), Some(CropHandleKind::Sw));
        assert_eq!(hit_test_crop_handles(r, 420.0, 260.0, false), Some(CropHandleKind::Se));
        assert_eq!(hit_test_crop_handles(r, 260.0, 80.0, false), Some(CropHandleKind::N));
        assert_eq!(hit_test_crop_handles(r, 260.0, 260.0, false), Some(CropHandleKind::S));
        assert_eq!(hit_test_crop_handles(r, 100.0, 170.0, false), Some(CropHandleKind::W));
        assert_eq!(hit_test_crop_handles(r, 420.0, 170.0, false), Some(CropHandleKind::E));
        assert_eq!(hit_test_crop_handles(r, 260.0, 170.0, false), Some(CropHandleKind::Move));

        // Corner drag shrinks bottom-right freely, and ratio-locked keeps 1:1 square aspect
        let shrunk = apply_crop_drag([0.0, 0.0, 1.0, 1.0], CropHandleKind::Se, -0.25, -0.35, None, 16.0 / 9.0);
        assert!((shrunk[2] - 0.75).abs() < 1e-4 && (shrunk[3] - 0.65).abs() < 1e-4);

        let moved = apply_crop_drag([0.1, 0.2, 0.5, 0.4], CropHandleKind::Move, 0.2, -0.1, None, 1.0);
        assert!((moved[0] - 0.3).abs() < 1e-4 && (moved[1] - 0.1).abs() < 1e-4);

        let sq = fit_crop_to_ratio(1.0, 16.0 / 9.0);
        let visual_ratio = (sq[2] * 16.0) / (sq[3] * 9.0);
        assert!((visual_ratio - 1.0).abs() < 1e-3);

        // Trim track handle hit testing
        let track = crate::ui_model::RectF { x: 40.0, y: 300.0, width: 400.0, height: 38.0 };
        // orig_dur = 20s, start = 2s (x=80), end = 14s (x=320)
        assert_eq!(hit_test_edit_clip_trim(track, 2.0, 14.0, 20.0, 81.0, 319.0), Some(EditClipTrimHandle::Start));
        assert_eq!(hit_test_edit_clip_trim(track, 2.0, 14.0, 20.0, 319.0, 319.0), Some(EditClipTrimHandle::End));
        assert_eq!(hit_test_edit_clip_trim(track, 2.0, 14.0, 20.0, 200.0, 319.0), Some(EditClipTrimHandle::Playhead));

        // Ratio action updates crop region directly in dialog state
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "fr");
        state.open_edit_clip(Some("clip_1"));
        state.apply_panel_action(InspectorControlAction::EditClipSetCropRatio(Some(1.0)));
        let applied_ratio = (state.edit_clip_crop_w * 16.0) / (state.edit_clip_crop_h * 9.0);
        assert!((applied_ratio - 1.0).abs() < 1e-3);
        state.apply_panel_action(InspectorControlAction::EditClipReset);
        assert_eq!(state.edit_clip_crop_ratio, None);
        assert!((state.edit_clip_crop_w - 1.0).abs() < 1e-5);
    }

    #[test]
    fn camera_layout_framing_anchors_and_background_modes_sync_to_scene() {
        use crate::ui_model::{
            apply_webcam_framing_drag, resolve_editor_cursor, webcam_crop_region_from_framing,
            CamAnchorKind, CamBackgroundMode, CamLayoutPreset, CamMaskShape, CropHandleKind,
            InspectorControlAction, NativeCursorKind, WEBCAM_MIN_CROP_SIZE,
        };
        use openscreen_core::scene::{build_scene_description, SceneOutput};

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "fr");
        state.facet = InspectorFacet::Layout;

        // 1. WebcamFraming corner zoom clamps to [1/3, 1.0] (max 300%) and pans
        let (sz, pan) = apply_webcam_framing_drag(1.0, [0.5, 0.5], CropHandleKind::Se, -0.4, -0.4);
        assert!((sz - 0.6).abs() < 1e-4, "expected 0.6 crop size, got {sz}");
        let (min_sz, _) = apply_webcam_framing_drag(sz, pan, CropHandleKind::Se, -0.9, -0.9);
        assert!((min_sz - WEBCAM_MIN_CROP_SIZE).abs() < 1e-4);

        let crop_region = webcam_crop_region_from_framing(0.5, 1.0, 0.0);
        assert!((crop_region[0] - 0.5).abs() < 1e-4);
        assert!((crop_region[1] - 0.0).abs() < 1e-4);
        assert!((crop_region[2] - 0.5).abs() < 1e-4);

        // 2. Apply camera controls & check synced scene output
        state.cam_crop_size = 0.5;
        state.cam_crop_pan_x = 0.2;
        state.cam_crop_pan_y = 0.8;
        state.apply_panel_action(InspectorControlAction::SetCamAnchor(CamAnchorKind::TopLeft));
        state.apply_panel_action(InspectorControlAction::SetCamShape(CamMaskShape::Square));
        state.apply_panel_action(InspectorControlAction::SetCamRoundness(80.0));
        state.apply_panel_action(InspectorControlAction::SetCamBgMode(CamBackgroundMode::Transparent));
        state.apply_panel_action(InspectorControlAction::SetCamPreset(CamLayoutPreset::PictureInPicture));
        state.sync_camera_to_doc();

        let layout = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(layout.webcam_framing_box_rect.is_some());
        let wf_crop = layout.webcam_framing_crop_rect.expect("webcam framing crop rect");
        assert_eq!(
            resolve_editor_cursor(&state, &layout, wf_crop.x, wf_crop.y),
            NativeCursorKind::ResizeNwse
        );
        assert_eq!(
            resolve_editor_cursor(
                &state,
                &layout,
                wf_crop.x + wf_crop.width * 0.5,
                wf_crop.y + wf_crop.height * 0.5
            ),
            NativeCursorKind::GrabMove
        );
        // Shadow slider/pills are hidden when background mode is Transparent (cutout)
        assert!(!layout.inspector_controls.iter().any(|c| c.id.starts_with("lay.shadow.")));

        let scene = build_scene_description(
            &state.doc,
            SceneOutput { width: 1280, height: 720, fps: Some(60.0) },
        );
        assert_eq!(scene.layout.webcam_anchor.as_deref(), Some("top-left"));
        assert!((scene.layout.webcam_crop.unwrap().width - 0.5).abs() < 1e-4);
        assert_eq!(scene.effects.webcam_shadow, Some(0.0));
        assert_eq!(
            scene.webcam_effect.as_ref().map(|e| e.mode.as_str()),
            Some("transparent")
        );
    }
}

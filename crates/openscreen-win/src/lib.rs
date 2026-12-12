//! Windows native zero-copy pilot shell (`Win32` + `D3D11` + `DirectComposition` +
//! `Direct2D` + `DirectWrite`).
//!
//! Compiles on all platforms (cross-platform UI model, tokens `v4.css`, UIA tree,
//! IME state, hit-testing) and enables the real GPU/Win32 backend under `#[cfg(windows)]`.

pub mod audio_wasapi;
pub mod bitmap_cache;
pub mod capture;
pub mod icons;
pub mod lucide_data;
pub mod theme;
pub mod uia;
pub mod ui_model;
pub mod vault;

#[cfg(all(windows, feature = "compositor-bridge"))]
pub mod compositor_bridge;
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
}

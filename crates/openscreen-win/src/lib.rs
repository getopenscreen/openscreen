//! Windows native zero-copy pilot shell (`Win32` + `D3D11` + `DirectComposition` +
//! `Direct2D` + `DirectWrite`).
//!
//! Compiles on all platforms (cross-platform UI model, tokens `v4.css`, UIA tree,
//! IME state, hit-testing) and enables the real GPU/Win32 backend under `#[cfg(windows)]`.

pub use openscreen_app::{
    acp_runtime, avatar_store, chat_store, lucide_data, mcp_runtime, settings_store,
    shortcuts_store, theme, transcript_ops,
};
pub use openscreen_core::perf_telemetry;

pub mod acp_ui;
pub mod audio_wasapi;
pub mod bitmap_cache;
pub mod camera_preview;
pub mod capture;
pub mod dialogs_layout;
pub mod icons;
pub mod inspector_layout;
#[cfg(target_os = "macos")]
pub mod mac_bridge;
pub mod media_grid;
pub mod narration;
pub mod transcript_review;
pub mod narration_media;
pub mod narration_view;
pub mod notes_teleprompter;
pub mod panel_resize;
pub mod clip_reorder;
mod pill_ops;
pub mod presets_store;
pub mod recordings_store;
pub mod uia;
pub mod ui_model;
pub mod vault;
pub mod win_design;

#[cfg(all(windows, feature = "compositor-bridge"))]
pub mod compositor_bridge;
#[cfg(feature = "compositor-bridge")]
pub use openscreen_app::native_export;
#[cfg(windows)]
pub mod fonts;
#[cfg(windows)]
pub mod gpu_dialogs;
#[cfg(windows)]
pub mod gpu_timeline;
#[cfg(windows)]
pub mod hud_gpu;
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
        EditorWorkspaceMode, HudPilotState, ImeCompositionState, InputFocusTarget,
        InspectorControlAction, InspectorFacet, TimelinePillKind, UiControlHit, UiaRole,
    };

    #[cfg(windows)]
    #[test]
    fn localized_record_buttons_fit_their_labels_and_share_hit_bounds() {
        use crate::win_gpu::{FontFamilyKind, ZeroCopyGpuPipeline};
        use windows::Win32::Graphics::DirectWrite::{DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM};

        let gpu = ZeroCopyGpuPipeline::new().unwrap();
        for &locale in SUPPORTED_LOCALES {
            let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, locale);
            state.mode = EditorWorkspaceMode::Rec;
            let start = state.tr("editor.rec.startRecording", "");
            let cancel = state.tr("editor.rec.cancel", "");
            assert!(!state.tr("editor.rec.startRecordingHint", "").is_empty(), "{locale}");
            assert!(!start.is_empty() && !cancel.is_empty(), "{locale}");
            let width = |s, size, weight| gpu.measure_text_width(s, size, weight, FontFamilyKind::Ui, locale);
            for w in [760., 1024., 1802.] {
                let view = compute_editor_layout(&state, w, 768.);
                let c = view.rec_cancel_btn;
                let b = view.rec_new_recording_btn;
                assert!(c.x >= view.stage.x && c.x + c.width + 10. <= b.x);
                assert!(b.x + b.width <= view.stage.x + view.stage.width);
                assert!(c.width >= width(cancel, 13.5, DWRITE_FONT_WEIGHT_MEDIUM) + 12., "{locale}: {cancel}");
                assert!(b.width >= width(start, 14., DWRITE_FONT_WEIGHT_BOLD) + 40., "{locale}: {start}");
                assert_eq!(
                    hit_test_editor_ui(&state, &view, b.x + b.width - 4., b.y + 26.),
                    Some(UiControlHit::RecNewRecording)
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn compact_media_details_use_localized_labels_and_fit_the_vocabulary_example() {
        use crate::ui_model::editable_text_box_geometry_for_control;
        use crate::win_gpu::{FontFamilyKind, ZeroCopyGpuPipeline};
        use windows::Win32::Graphics::DirectWrite::{DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL};

        let gpu = ZeroCopyGpuPipeline::new().unwrap();
        for &locale in SUPPORTED_LOCALES {
            let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, locale);
            state.mode = EditorWorkspaceMode::Media;
            state.media_selected_asset_id = Some("a1".into());
            let layout = compute_editor_layout(&state, 1024., 720.);
            let control = |id: &str| layout.media_detail_controls.iter().find(|c| c.id == id).unwrap();
            let vocab = control("media.detail.vocab");
            assert_eq!(vocab.label, state.tr("editor.mediaStage.namesAndTerms", ""));
            assert_eq!(control("media.detail.regen").label, state.tr("editor.mediaStage.regenerate", ""));
            assert!(control("media.detail.add").label.contains(state.tr("editor.mediaStage.addToTimeline", "")));
            let geom = editable_text_box_geometry_for_control(vocab).unwrap();
            let (family, weight) = if geom.monospace {
                (FontFamilyKind::Mono, DWRITE_FONT_WEIGHT_MEDIUM)
            } else {
                (FontFamilyKind::Ui, DWRITE_FONT_WEIGHT_NORMAL)
            };
            let width = gpu.measure_text_width(&vocab.value_label, geom.font_size, weight, family, locale);
            assert!(width <= geom.inner_rect.width, "{locale}: {}", vocab.value_label);
        }
    }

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
            video: Some(openscreen_core::document::AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 60.0,
            }),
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
            inserted_speech: None,
            sound: None,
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
        state.has_recorded_cursor_data = true;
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

        // Scrub bar stays strictly chronological LTR even in RTL locales (`I18N-RTL-FA`)
        let scrub_hit = hit_test_editor_ui(
            &state,
            &layout,
            layout.scrub_track.x + layout.scrub_track.width * 0.25,
            layout.scrub_track.y + 8.0,
        );
        match scrub_hit {
            Some(UiControlHit::ScrubToSec(sec)) => assert!((sec - 5.0).abs() < 0.1),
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

        // ACP Chat event reducer updates assistant turn cleanly on EditorPilotState
        state.acp.begin_user_turn("Status?".into(), Some(0));
        state.apply_acp_event(openscreen_acp::AcpEvent::TextDelta {
            text: "Done inspecting project.".into(),
        });
        state.apply_acp_event(openscreen_acp::AcpEvent::TurnComplete {
            stop_reason: "end_turn".into(),
        });
        assert!(matches!(
            state.acp.items.last(),
            Some(crate::acp_ui::AcpChatItem::AssistantTurn { text, streaming: false, .. })
            if text == "Done inspecting project."
        ));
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

    #[cfg(windows)]
    #[test]
    fn windows_persian_rtl_directwrite_alignment_tooltip_and_empty_caret() {
        use crate::ui_model::{EditorTooltipSpec, RectF, TooltipSide};
        use crate::win_gpu::{TextAlignKind, ZeroCopyGpuPipeline};

        let pipeline = ZeroCopyGpuPipeline::new()
            .expect("D3D11 + D2D + DirectWrite + DirectComposition init failed");

        // DirectWrite reading direction RTL already maps LEADING -> right edge.
        // A short Persian label inside a 280px layout must hit-test inside near the right edge,
        // NOT double-flipped to the left edge.
        let fa_right = pipeline
            .measure_and_hittest_text("خروجی", "fa", 270.0, 8.0)
            .expect("fa right hit-test failed");
        let fa_left = pipeline
            .measure_and_hittest_text("خروجی", "fa", 4.0, 8.0)
            .expect("fa left hit-test failed");
        assert!(fa_right.rtl);
        assert!(fa_right.layout_width > 12.0 && fa_right.layout_width < 160.0);
        assert!(
            fa_right.is_inside,
            "Persian Natural RTL text must align to right edge (metrics={fa_right:?})"
        );
        assert!(
            !fa_left.is_inside,
            "Short Persian Natural RTL text must not align to left edge (metrics={fa_left:?})"
        );

        let en_left = pipeline
            .measure_and_hittest_text("Export", "en", 10.0, 8.0)
            .expect("en left hit-test failed");
        let en_right = pipeline
            .measure_and_hittest_text("Export", "en", 270.0, 8.0)
            .expect("en right hit-test failed");
        assert!(!en_left.rtl);
        assert!(en_left.is_inside);
        assert!(!en_right.is_inside);

        // Caption physical anchors preserve physical left/right in RTL locales.
        assert_eq!(
            ZeroCopyGpuPipeline::caption_anchor_text_align("left", "fa"),
            TextAlignKind::Trailing
        );
        assert_eq!(
            ZeroCopyGpuPipeline::caption_anchor_text_align("right", "fa"),
            TextAlignKind::Natural
        );
        assert_eq!(
            ZeroCopyGpuPipeline::caption_anchor_text_align("left", "en"),
            TextAlignKind::Natural
        );
        assert_eq!(
            ZeroCopyGpuPipeline::caption_anchor_text_align("right", "en"),
            TextAlignKind::Trailing
        );
        assert_eq!(
            ZeroCopyGpuPipeline::caption_anchor_text_align("center", "fa"),
            TextAlignKind::Center
        );

        // Empty-input caret starts at right reading edge in RTL and left edge in LTR.
        let inner = RectF {
            x: 20.0,
            y: 10.0,
            width: 240.0,
            height: 28.0,
        };
        assert!((ZeroCopyGpuPipeline::empty_text_box_caret_x(inner, "en") - 20.5).abs() < 0.01);
        assert!((ZeroCopyGpuPipeline::empty_text_box_caret_x(inner, "fa") - 259.0).abs() < 0.01);

        // Offscreen hover tooltip in Persian must render bright glyph pixels inside its shrunk
        // tooltip pill rather than drawing right-aligned outside into clipped space.
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "fa");
        state.timeline_sec = 2.0;
        let anchor = RectF {
            x: 600.0,
            y: 300.0,
            width: 40.0,
            height: 28.0,
        };
        let (baseline, _) = pipeline
            .render_to_bgra_pixels(1280, 720, 96.0, &state)
            .expect("baseline fa render failed");
        state.hover_tooltip_visible = true;
        state.hover_tooltip_target = Some(EditorTooltipSpec {
            id: "test.fa.tooltip".into(),
            text: "ذخیره".into(),
            shortcut: None,
            anchor,
            preferred_side: TooltipSide::Bottom,
        });
        let (with_tip, _) = pipeline
            .render_to_bgra_pixels(1280, 720, 96.0, &state)
            .expect("tooltip fa render failed");
        // Tooltip renders below anchor around y in [336..372], x in [560..680].
        // Count bright foreground glyph pixels (#f4f4f5) that were not present in baseline.
        let mut bright_glyph_px = 0usize;
        for y in 332..376usize {
            for x in 550..690usize {
                let idx = (y * 1280 + x) * 4;
                let (b, g, r) = (with_tip[idx], with_tip[idx + 1], with_tip[idx + 2]);
                let (bb, bg, br) = (baseline[idx], baseline[idx + 1], baseline[idx + 2]);
                if r > 160 && g > 160 && b > 160 && (r != br || g != bg || b != bb) {
                    bright_glyph_px += 1;
                }
            }
        }
        assert!(
            bright_glyph_px >= 12,
            "Expected visible unclipped Persian tooltip glyphs inside shrunk tooltip box, got {bright_glyph_px}"
        );
    }

    #[test]
    fn persian_rtl_timeline_chronological_ltr_visible_ruler_ticks_and_unclipped_opencode_card() {
        let mut doc = pilot_sample_doc();
        // Two sequential clips: [0..4s] and [4..10s] to verify strict chronological LTR order!
        doc.timeline.clips = vec![
            openscreen_core::document::AxcutClip {
                id: "clip_a".into(),
                asset_id: "asset_1".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(4.0),
                timeline_start_sec: 0.0,
                timeline_end_sec: 4.0,
                word_refs: Vec::new(),
                origin: openscreen_core::document::RegionOrigin::User,
                reason: "first".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            },
            openscreen_core::document::AxcutClip {
                id: "clip_b".into(),
                asset_id: "asset_1".into(),
                source_start_sec: 4.0,
                source_end_sec: Some(10.0),
                timeline_start_sec: 4.0,
                timeline_end_sec: 10.0,
                word_refs: Vec::new(),
                origin: openscreen_core::document::RegionOrigin::User,
                reason: "second".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            },
        ];
        doc.markers.push(openscreen_core::markers::AxcutTimelineMarker {
            id: "mk_2s".into(),
            asset_id: "asset_1".into(),
            t_ms: 2000.0,
            label: Some("intro".into()),
            color: None,
        });
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "fa");
        state.mode = EditorWorkspaceMode::Edit;
        state.chat_open = true;
        state.timeline_sec = 2.0;

        let lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay.rtl, "Persian UI chrome must be RTL");
        assert!(
            lay.inspector.x < lay.stage.x,
            "Inspector flips to left in RTL while timeline tracks stay chronological LTR"
        );

        // Clips stay strictly chronological LTR (`clip_a` on left, `clip_b` on right).
        let clip_a = lay
            .pills
            .iter()
            .find(|p| p.id == "clip_a" && p.kind == TimelinePillKind::Clip)
            .expect("clip_a pill");
        let clip_b = lay
            .pills
            .iter()
            .find(|p| p.id == "clip_b" && p.kind == TimelinePillKind::Clip)
            .expect("clip_b pill");
        assert!(
            clip_a.rect.x < clip_b.rect.x,
            "clip_a ({:?}) must sit LEFT of clip_b ({:?}) in Persian RTL",
            clip_a.rect,
            clip_b.rect
        );
        assert!(
            (clip_a.rect.x - lay.scrub_track.x).abs() < 1.5,
            "clip_a must anchor at 0:00 on the left edge of scrub_track"
        );

        // Playhead & marker at t=2.0s/10.0s sit at 20% from the LEFT, and scrub hit-testing matches.
        let expected_2s_x = lay.scrub_track.x + lay.scrub_track.width * 0.20;
        assert!(
            (lay.playhead_x - expected_2s_x).abs() < 1.5,
            "2s playhead must sit at 20% LTR x={expected_2s_x}, got {}",
            lay.playhead_x
        );
        let mk = lay.timeline_markers.first().expect("marker at 2s");
        assert!(
            (mk.x - expected_2s_x).abs() < 1.5,
            "2s marker must sit at 20% LTR x={expected_2s_x}, got {}",
            mk.x
        );
        let scrubbed = crate::ui_model::scrub_sec_from_x(
            &state,
            &lay,
            lay.scrub_track.x + lay.scrub_track.width * 0.25,
        );
        assert!(
            (scrubbed - 2.5).abs() < 0.05,
            "25% from left must scrub to 2.5s (not 7.5s), got {scrubbed}"
        );

        // Offscreen GPU render under Persian MUST draw visible ruler tick labels across the full ruler
        // (not just 0:00 on the far right!).
        #[cfg(windows)]
        {
            let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new().expect("D3D11 pipeline");
            let (bgra, _) = pipeline
                .render_to_bgra_pixels(1440, 900, 96.0, &state)
                .expect("Persian RTL render");
            let label_y0 = (lay.scrub_track.y + 24.0).round() as usize;
            let label_y1 = (lay.scrub_track.y + 40.0).round() as usize;
            let mut quarters_with_ticks = 0usize;
            for q in 0..4usize {
                let x0 = (lay.scrub_track.x + (q as f32) * lay.scrub_track.width * 0.25 + 16.0) as usize;
                let x1 = (lay.scrub_track.x + ((q + 1) as f32) * lay.scrub_track.width * 0.25 - 16.0) as usize;
                let mut lit_px = 0usize;
                for y in label_y0..label_y1.min(900) {
                    for x in x0..x1.min(1440) {
                        let idx = (y * 1440 + x) * 4;
                        let (b, g, r) = (bgra[idx], bgra[idx + 1], bgra[idx + 2]);
                        if r > 60 || g > 60 || b > 70 {
                            lit_px += 1;
                        }
                    }
                }
                if lit_px >= 10 {
                    quarters_with_ticks += 1;
                }
            }
            assert_eq!(
                quarters_with_ticks, 4,
                "All 4 quarters of the Persian timeline ruler must render visible tick labels 0:00..0:10"
            );

            // OpenCode ACP card tagline fits cleanly without left-edge clipping in RTL.
            let tagline = "Zero-Node native ACP agent with 1-click fal.ai key support";
            let oc_card = lay
                .chat_controls
                .iter()
                .find(|c| c.id.ends_with(".card.opencode"))
                .expect("OpenCode ACP card present in chat setup");
            let avail_w = (oc_card.rect.width - 24.0).max(40.0);
            let measured_w = pipeline.measure_text_width(
                tagline,
                10.5,
                windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_NORMAL,
                crate::win_gpu::FontFamilyKind::Ui,
                "en",
            );
            assert!(
                measured_w <= avail_w + 1.0,
                "OpenCode tagline ({measured_w:.1}px) must fit inside full card inner width ({avail_w:.1}px) with zero clipping"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn aec_legacy_noref_hint_wraps_unclipped_across_en_fr_fa_and_compact_widths() {
        use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;
        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new().expect("D3D11 pipeline");
        for locale in ["en", "fr", "fa"] {
            for (w, h) in [(1440.0_f32, 900.0_f32), (1024.0_f32, 720.0_f32)] {
                let mut st = EditorPilotState::new(
                    crate::ui_model::create_demo_project_document(),
                    ThemeMode::Dark,
                    locale,
                );
                st.mode = EditorWorkspaceMode::Edit;
                st.facet = InspectorFacet::Audio;
                let lay = compute_editor_layout(&st, w, h);
                let hint = lay
                    .inspector_controls
                    .iter()
                    .find(|c| c.id == "insp.audio.echo_cancellation.hint")
                    .unwrap_or_else(|| {
                        panic!("missing insp.audio.echo_cancellation.hint for {locale} @ {w}x{h}")
                    });
                assert!(
                    hint.rect.height >= 28.0,
                    "AEC hint ({locale} @ {w}x{h}) must use wrapped height >= 28px, got {}",
                    hint.rect.height
                );
                let tl = pipeline
                    .create_text_layout(
                        &hint.label,
                        locale,
                        11.5,
                        hint.rect.width,
                        hint.rect.height,
                    )
                    .expect("create_text_layout for AEC hint");
                let mut metrics = DWRITE_TEXT_METRICS::default();
                unsafe { tl.GetMetrics(&mut metrics) }.expect("GetMetrics");
                assert!(
                    metrics.width <= hint.rect.width + 0.5
                        && metrics.height <= hint.rect.height + 0.5,
                    "AEC hint clipped for {locale} @ {w}x{h}: text={:?}, rect={}x{}, metrics={}x{} (lines={})",
                    hint.label,
                    hint.rect.width,
                    hint.rect.height,
                    metrics.width,
                    metrics.height,
                    metrics.lineCount
                );
            }
        }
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
        // Studio presets and clip-based narration.
        let aud_hint = state.tr_audio_hint();
        assert!(aud_hint.contains('M') && !aud_hint.contains('V'));
        assert!(!aud_hint.contains("{{"));
        assert!(crate::ui_model::TTS_PROVIDERS.contains(&"HeyGen"));
        assert!(crate::ui_model::TTS_PROVIDERS.contains(&"fal.ai"));
        assert_eq!(crate::ui_model::TTS_PROVIDERS.len(), 6);

        state.apply_panel_action(InspectorControlAction::ApplyStudioPreset(1));
        assert_eq!(state.wallpaper_value, "/wallpapers/wallpaper1.jpg");
        assert_eq!(state.padding_pct, 48.0);
        assert!(!state.presets_menu_open);

        // Existing voice takes are never independently draggable, even in old projects.
        state.doc.audio_tracks.push(openscreen_core::document::AxcutAudioTrack {
            id: "vo_real_1".into(),
            track_id: Some("voiceover".into()),
            start_ms: 500.0,
            end_ms: 2500.0,
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(2.0),
            asset_id: "tts_real".into(),
            kind: openscreen_core::document::AudioTrackKind::Voiceover,
            duration_sec: 2.0,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            loop_start_sec: None,
            fade_in_ms: 40,
            fade_out_ms: 60,
            end_overflow_ms: None,
            muted: false,
            label: "Voiceover".into(),
            origin: openscreen_core::document::RegionOrigin::Agent,
            level_keys: Vec::new(),
        });
        let lay_after = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!lay_after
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
            // The trail must reflect a real cut on the fixture's footage.
            asset_id: doc.timeline.clips[0].asset_id.clone(),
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
            anchor_x: 0.0,
            id: "z1".into(),
            kind: TimelinePillKind::Zoom,
            orig_start_sec: 2.0,
            orig_end_sec: 4.0,
        });
        assert_eq!(
            resolve_editor_cursor(&state, &layout, 10.0, 10.0),
            NativeCursorKind::ResizeEw
        );

        // HUD cursor resolution (bar lives at local y = 620..674 inside the 906×694 transparent reserve)
        let hud = HudPilotState::bottom_centered(1920.0, 1080.0, false);
        assert_eq!(
            resolve_hud_cursor(
                &hud,
                hud.studio_btn.x - hud.bounds.x + 12.0,
                hud.studio_btn.y - hud.bounds.y + 12.0
            ),
            NativeCursorKind::Hand
        );
        assert_eq!(
            resolve_hud_cursor(
                &hud,
                hud.bar_rect.x - hud.bounds.x + 62.0,
                hud.bar_rect.y - hud.bounds.y + 27.0
            ),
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
        state.settings_tab = crate::ui_model::SettingsTab::Llm;
        state.apply_panel_action(InspectorControlAction::AcpSelectHarness("custom".into()));
        let set_layout_unscrolled = compute_editor_layout(&state, 1440.0, 900.0);
        let input_unscrolled = set_layout_unscrolled
            .dialog_controls
            .iter()
            .find(|c| c.kind == crate::ui_model::PanelControlKind::TextInput)
            .expect("settings text input");
        if let Some(body) = set_layout_unscrolled.dialog_body_rect {
            if !body.contains(input_unscrolled.rect.x + 10.0, input_unscrolled.rect.y + 10.0) {
                // Scrolled-out dialog input must NOT leak TextIbeam outside dialog_body_rect (`#228`).
                assert_eq!(
                    resolve_editor_cursor(
                        &state,
                        &set_layout_unscrolled,
                        input_unscrolled.rect.x + 10.0,
                        input_unscrolled.rect.y + 10.0
                    ),
                    NativeCursorKind::Arrow
                );
                state.dialog_scroll_y = (input_unscrolled.rect.y - body.y - 20.0).max(0.0);
            }
        }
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
        state.apply_panel_action(InspectorControlAction::EditClipSetRotation(180));
        state.apply_panel_action(InspectorControlAction::EditClipApply);

        assert_eq!(state.dialog, ActiveDialog::None);
        let c = &state.doc.timeline.clips[0];
        assert!((c.source_start_sec - 2.0).abs() < 1e-6);
        assert_eq!(c.source_end_sec, Some(14.0));
        assert!((c.timeline_end_sec - c.timeline_start_sec - 12.0).abs() < 1e-6);
        assert_eq!(c.rotation, Some(180));
        assert!(c.crop_region.is_some());

        assert!(state.undo().is_some());
        let restored = &state.doc.timeline.clips[0];
        assert_eq!(restored.source_start_sec, 0.0);
        assert_eq!(restored.source_end_sec, Some(20.0));
        assert_eq!(restored.rotation, None);
        assert!(restored.crop_region.is_none());
    }

    #[test]
    fn settings_persistence_and_vault_roundtrip_for_acp_stt_tts() {
        use crate::settings_store::{
            load_persisted_settings, resolve_tts_api_key, save_persisted_settings,
            tts_secret_account,
        };
        use crate::ui_model::{InspectorControlAction, SettingsTab};
        use openscreen_core::secrets::{
            resolve_provider_api_key, InMemorySecretStore, SecretStore, SecretString,
        };

        let temp_dir = std::env::temp_dir().join(format!(
            "openscreen_win_settings_{}",
            openscreen_core::store::next_unique_id("t")
        ));
        let vault = InMemorySecretStore::new();
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "fr");
        state.hydrate_settings(temp_dir.clone(), &vault);

        // Fresh install defaults ACP live edits ON and shows 6 canonical harnesses.
        assert!(state.acp.config.allow_openscreen_edits);
        assert_eq!(state.acp.detection.harnesses.len(), 6);

        // Save ACP config + fal.ai Voice/Lip-Sync/Translation key into vault & round-trip.
        state.apply_panel_action(InspectorControlAction::AcpSelectHarness("opencode".into()));
        state.acp.config.harness_id = Some("opencode".into());
        state.apply_panel_action(InspectorControlAction::AcpToggleUseFalWithOpenCode);
        state.acp.persist_config(&temp_dir).unwrap();

        state.apply_panel_action(InspectorControlAction::SelectSttLanguage("fr"));
        state.apply_panel_action(InspectorControlAction::SelectTtsProvider(5)); // fal.ai
        state.apply_panel_action(InspectorControlAction::SelectFalVoiceModel(
            "qwen3-tts-1.7b".into(),
        ));
        state.apply_panel_action(InspectorControlAction::SelectFalVideoModel(
            "sync-lipsync-v2-pro".into(),
        ));
        state.fal_minimax_voice_id = Some("mm_voice_cached_99".into());
        vault
            .set_secret(&tts_secret_account("fal"), &SecretString::new("fal-roundtrip-key"))
            .unwrap();
        save_persisted_settings(&temp_dir, &state.to_persisted_settings()).unwrap();

        let loaded = load_persisted_settings(&temp_dir);
        assert_eq!(loaded.tts_audio_config.tts_provider, "fal");
        assert_eq!(loaded.tts_audio_config.fal_voice_model, "qwen3-tts-1.7b");
        assert_eq!(loaded.tts_audio_config.fal_video_model, "sync-lipsync-v2-pro");
        assert_eq!(
            loaded.tts_audio_config.fal_minimax_voice_id.as_deref(),
            Some("mm_voice_cached_99")
        );
        assert_eq!(loaded.tts_audio_config.stt_language, "fr");

        let mut reloaded = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "fr");
        reloaded.hydrate_settings(temp_dir.clone(), &vault);
        assert_eq!(reloaded.acp.config.harness_id.as_deref(), Some("opencode"));
        assert!(reloaded.acp.config.use_fal_with_opencode);
        assert!(reloaded.fal_key_saved);
        assert!(reloaded.acp.detection.has_fal_key);
        assert_eq!(reloaded.fal_voice_model, "qwen3-tts-1.7b");
        assert_eq!(reloaded.fal_video_model, "sync-lipsync-v2-pro");
        assert_eq!(
            reloaded.fal_minimax_voice_id.as_deref(),
            Some("mm_voice_cached_99")
        );
        assert_eq!(reloaded.stt_language, "fr");
        let (tts_key, _) = resolve_tts_api_key(&vault, "fal").unwrap();
        assert_eq!(tts_key.unwrap().expose(), "fal-roundtrip-key");
        let (fal_key, _) = resolve_provider_api_key(&vault, "fal", &[]).unwrap();
        assert_eq!(fal_key.unwrap().expose(), "fal-roundtrip-key");

        reloaded.dialog = ActiveDialog::Settings;
        reloaded.settings_tab = SettingsTab::VoiceLipSync;
        let dlg_layout = compute_editor_layout(&reloaded, 1440.0, 900.0);
        assert!(dlg_layout
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.falVoiceModel" && c.value_label.contains("Qwen3-TTS")));
        assert!(dlg_layout
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.falVideoModel" && c.value_label.contains("Sync Lipsync v2 Pro")));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn edit_clip_turned_crop_roundtrips_in_source_coordinates() {
        use crate::ui_model::InspectorControlAction::*;
        use openscreen_core::document::AxcutClipCropRegion;

        let mut doc = pilot_sample_doc();
        let crop = AxcutClipCropRegion { x: 0.1, y: 0.2, width: 0.5, height: 0.3 };
        doc.timeline.clips[0].crop_region = Some(crop);
        doc.timeline.clips[0].rotation = Some(180);
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "fr");
        state.open_edit_clip(Some("clip_1"));
        assert!((state.edit_clip_crop_x - 0.4).abs() < 1e-6);
        assert!((state.edit_clip_crop_y - 0.5).abs() < 1e-6);
        assert!(!state.edit_clip_is_dirty());
        state.apply_panel_action(EditClipSetRotation(0));
        assert!((state.edit_clip_crop_x - 0.1).abs() < 1e-6);
        state.apply_panel_action(EditClipApply);
        assert_eq!(state.doc.timeline.clips[0].crop_region, Some(crop));

        state.open_edit_clip(Some("clip_1"));
        state.apply_panel_action(EditClipSetRotation(180));
        state.nudge_edit_clip_crop_px(1., 1.);
        let dx = 1. / f64::from(state.edit_clip_video_w);
        let dy = 1. / f64::from(state.edit_clip_video_h);
        state.apply_panel_action(EditClipApply);
        let saved = state.doc.timeline.clips[0].crop_region.unwrap();
        assert!((saved.x - (0.1 - dx)).abs() < 1e-6);
        assert!((saved.y - (0.2 - dy)).abs() < 1e-6);
        state.open_edit_clip(Some("clip_1"));
        assert!(!state.edit_clip_is_dirty());
        state.nudge_edit_clip_crop_px(1., 0.);
        assert!(state.edit_clip_is_dirty());
        state.apply_panel_action(EditClipReset);
        assert!(!state.edit_clip_is_dirty());
        assert!((f64::from(state.edit_clip_crop_x) - (0.4 + dx)).abs() < 1e-6);
        state.nudge_edit_clip_crop_px(10000., 10000.);
        state.apply_panel_action(EditClipApply);
        let edge = state.doc.timeline.clips[0].crop_region.unwrap();
        assert!((0.0..1e-6).contains(&edge.x) && (0.0..1e-6).contains(&edge.y));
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

        let initial_layout = compute_editor_layout(&state, 1440.0, 900.0);
        // Webcam crop now sits at the bottom of the Camera inspector (`12_inspector_camera_cutout_bottom.png`)
        state.inspector_scroll_y = (initial_layout.inspector_content_height
            - initial_layout.inspector_body_rect.height)
            .max(0.0);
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

    #[test]
    fn wave_a_shell_layout_matches_v250_1438x898_split_and_lanes() {
        let state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        let layout = compute_editor_layout(&state, 1438.0, 898.0);

        assert!((layout.topbar.height - 57.0).abs() <= 1.0, "topbar_h={}", layout.topbar.height);
        assert!(
            (layout.timeline_dock.y - 506.0).abs() <= 1.5,
            "timeline_dock.y={}",
            layout.timeline_dock.y
        );
        assert!(
            (layout.inspector.x - 1040.0).abs() <= 2.0
                && (layout.inspector.width - 316.0).abs() <= 2.0
                && (layout.inspector.y - 77.0).abs() <= 2.0
                && (layout.inspector.y + layout.inspector.height - 486.0).abs() <= 2.0,
            "inspector={:?}",
            layout.inspector
        );
        assert!(
            (layout.rail.x - 1366.0).abs() <= 2.0
                && (layout.rail.width - 52.0).abs() <= 1.0
                && (layout.rail.y - 77.0).abs() <= 2.0,
            "rail={:?}",
            layout.rail
        );
        assert!(
            (layout.lane_clip_rect.y - 780.0).abs() <= 2.0
                && (layout.lane_clip_rect.height - 82.0).abs() <= 1.0,
            "lane_clip_rect={:?}",
            layout.lane_clip_rect
        );
    }

    #[test]
    fn wave_a_composition_edits_push_undo_snapshots_and_revert_cached_state() {
        use crate::ui_model::{BgTabKind, FrameStyleKind, InspectorControlAction};

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        assert!(!state.history.can_undo());
        assert!(!state.history.can_redo());

        let orig_wp = state.wallpaper_value.clone();
        let orig_frame = state.frame_style;

        state.apply_panel_action(InspectorControlAction::SelectWallpaperNum(3));
        assert!(state.history.can_undo());
        assert_eq!(state.wallpaper_value, "/wallpapers/wallpaper3.jpg");

        state.apply_panel_action(InspectorControlAction::SetBgTab(BgTabKind::Gradient));
        state.apply_panel_action(InspectorControlAction::SelectGradientPreset(2));
        let grad_wp = state.wallpaper_value.clone();
        assert!(grad_wp.starts_with("linear-gradient("));

        state.apply_panel_action(InspectorControlAction::SetFrameStyle(FrameStyleKind::Browser));
        assert_eq!(state.frame_style, FrameStyleKind::Browser);

        // Undo frame style -> reverts frame_style to orig_frame
        assert!(state.undo().is_some());
        assert_eq!(state.frame_style, orig_frame);
        assert!(state.history.can_redo());

        // Undo gradient preset -> reverts wallpaper back to wallpaper3
        assert!(state.undo().is_some());
        assert_eq!(state.wallpaper_value, "/wallpapers/wallpaper3.jpg");
        assert_eq!(state.bg_tab, BgTabKind::Image);

        // Undo wallpaper3 -> reverts to initial wallpaper
        assert!(state.undo().is_some());
        assert_eq!(state.wallpaper_value, orig_wp);
        assert!(!state.history.can_undo());

        // Redo restores wallpaper3
        assert!(state.redo().is_some());
        assert_eq!(state.wallpaper_value, "/wallpapers/wallpaper3.jpg");
    }

    #[test]
    fn wave_a_playhead_survives_transcript_trim_and_captions_toggle() {
        use crate::transcript_ops::build_transcript_words;
        use crate::ui_model::InspectorControlAction;
        use openscreen_core::document::{
            AxcutTranscript, AxcutTranscriptSegment, AxcutWord, TranscriptSegmentKind, WordSource,
        };

        let mut doc = pilot_sample_doc();
        let asset_id = doc.timeline.clips[0].asset_id.clone();
        doc.transcripts.push(AxcutTranscript {
            asset_id,
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "s1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.4,
                end_sec: 3.0,
                text: "Welcome to OpenScreen".into(),
                word_ids: vec!["w1".into(), "w2".into(), "w3".into()],
            }],
            words: vec![
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w1".into(), segment_id: "s1".into(), start_sec: 0.4, end_sec: 0.9, text: "Welcome".into(), original_text: None, source: Some(WordSource::Asr) },
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w2".into(), segment_id: "s1".into(), start_sec: 1.0, end_sec: 1.3, text: "to".into(), original_text: None, source: Some(WordSource::Asr) },
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w3".into(), segment_id: "s1".into(), start_sec: 2.2, end_sec: 2.8, text: "OpenScreen".into(), original_text: None, source: Some(WordSource::Asr) },
            ],
        });
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        let words = build_transcript_words(&state.doc, "recording");
        let w = words.get(2).expect("sample transcript has >= 3 words");
        state.apply_panel_action(InspectorControlAction::SelectTranscriptWord(
            w.word_id.clone(),
            w.start_sec,
        ));
        let sought_sec = state.timeline_sec;
        assert!(sought_sec > 2.0, "expected seek past 2.0s, got {sought_sec}");

        state.apply_panel_action(InspectorControlAction::ToggleTrimSelectedWord);
        assert!(
            (state.timeline_sec - sought_sec).abs() < 1e-6,
            "trimming transcript word must not reset playhead: before={sought_sec}, after={}",
            state.timeline_sec
        );

        state.apply_panel_action(InspectorControlAction::ToggleCaptions);
        assert!(
            (state.timeline_sec - sought_sec).abs() < 1e-6,
            "toggling captions must not reset playhead: before={sought_sec}, after={}",
            state.timeline_sec
        );
    }

    #[test]
    fn round3_wave_b_transcript_prose_captions_media_search_9_16_and_lang_picker() {
        use crate::ui_model::{
            AppMenuAction, ControlVisual, EditorWorkspaceMode, InspectorControlAction,
            TranscriptSubtab,
        };
        use openscreen_core::document::{
            AxcutTranscript, AxcutTranscriptSegment, AxcutWord, TranscriptSegmentKind, WordSource,
        };

        // 1. Schema v9 document with ONLY singular legacy `transcript` (no `transcripts[]`)
        //    must render the exact v2.5.0 Empty Transcript state (`h ~= 308px`) & Captions disabled notice.
        let mut empty_v9 = pilot_sample_doc();
        let asset_id = empty_v9.timeline.clips[0].asset_id.clone();
        empty_v9.transcripts.clear();
        empty_v9.transcript = Some(AxcutTranscript {
            asset_id: asset_id.clone(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "s1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.5,
                end_sec: 1.5,
                text: "Legacy".into(),
                word_ids: vec!["w1".into()],
            }],
            words: vec![AxcutWord {
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
                id: "w1".into(),
                segment_id: "s1".into(),
                start_sec: 0.5,
                end_sec: 1.5,
                text: "Legacy".into(),
                original_text: None,
                source: Some(WordSource::Asr),
            }],
        });
        let mut state = EditorPilotState::new(empty_v9, ThemeMode::Dark, "en");
        state.facet = InspectorFacet::Transcript;
        state.transcript_subtab = TranscriptSubtab::Transcript;
        let layout_empty = compute_editor_layout(&state, 1438.0, 898.0);
        assert!(
            layout_empty.inspector_header_action_btn.is_some(),
            "Transcript header must expose [Captions] pill button"
        );
        assert!(
            layout_empty
                .inspector_controls
                .iter()
                .any(|c| matches!(c.action, InspectorControlAction::TranscribeActiveClip)),
            "The blank sheet must offer local transcription"
        );
        assert!(
            layout_empty.inspector_controls.iter().any(|c|
                matches!(c.visual,ControlVisual::Narration(crate::narration_view::Decoration::InlineGap(..))))
            && !layout_empty.inspector_controls.iter().any(|c|
                matches!(c.visual,ControlVisual::ProseWord{..})),
            "A v9 project with no transcripts[] must expose the footage as editable silence"
        );

        // Switching to Captions view shows disabled toggle + dashed notice + close X button (no ?)
        state.apply_panel_action(InspectorControlAction::SetTranscriptSubtab(
            TranscriptSubtab::Captions,
        ));
        let layout_cap = compute_editor_layout(&state, 1438.0, 898.0);
        assert_eq!(layout_cap.inspector_help_btn.width, 0.0);
        assert!(layout_cap.inspector_header_action_btn.is_some());
        assert!(
            layout_cap
                .inspector_controls
                .iter()
                .any(|c| matches!(c.visual, ControlVisual::DashedNotice)),
            "Captions without transcript must render DashedNotice"
        );

        // 2. Populated v9 `transcripts[]` renders flowing ProseWord + ClipBlockHead + trim/restore + edit/revert
        state.doc.transcripts.push(AxcutTranscript {
            asset_id,
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "seg1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.5,
                end_sec: 2.8,
                text: "Welcome to OpenScreen".into(),
                word_ids: vec!["w1".into(), "w2".into(), "w3".into()],
            }],
            words: vec![
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w1".into(), segment_id: "seg1".into(), start_sec: 0.5, end_sec: 1.0, text: "Welcome".into(), original_text: None, source: Some(WordSource::Asr) },
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w2".into(), segment_id: "seg1".into(), start_sec: 1.4, end_sec: 1.8, text: "to".into(), original_text: None, source: Some(WordSource::Asr) },
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w3".into(), segment_id: "seg1".into(), start_sec: 2.0, end_sec: 2.8, text: "OpenScreen".into(), original_text: None, source: Some(WordSource::Asr) },
            ],
        });
        state.transcript_subtab = TranscriptSubtab::Transcript;
        let layout_filled = compute_editor_layout(&state, 1438.0, 898.0);
        let prose_words: Vec<_> = layout_filled
            .inspector_controls
            .iter()
            .filter(|c| matches!(c.visual, ControlVisual::ProseWord { .. }))
            .collect();
        assert_eq!(prose_words.len(), 3, "expected 3 flowing ProseWord controls");
        assert!(
            (prose_words[0].rect.y - prose_words[1].rect.y).abs() < 1.0
                && prose_words[1].rect.x > prose_words[0].rect.x,
            "ProseWord controls must flow horizontally on the same line"
        );
        assert!(
            layout_filled
                .inspector_controls
                .iter()
                .any(|c| matches!(c.visual, ControlVisual::Narration(crate::narration_view::Decoration::InlineGap(..)))),
            "0.4s gap between w1 and w2 must remain selectable inline"
        );

        // Trim word w2, then restore it
        let trims_before = state.doc.timeline.trim_ranges.len();
        state.apply_panel_action(InspectorControlAction::SelectTranscriptWord("w2".into(), 1.4));
        state.apply_panel_action(InspectorControlAction::ToggleTrimSelectedWord);
        assert_eq!(state.doc.timeline.trim_ranges.len(), trims_before + 1);
        state.apply_panel_action(InspectorControlAction::RestoreTrimmedWord("w2".into()));
        assert_eq!(state.doc.timeline.trim_ranges.len(), trims_before);

        // Inline edit w3 -> marks edited -> revert restores original_text
        state.apply_panel_action(InspectorControlAction::SelectTranscriptWord("w3".into(), 2.0));
        state.apply_panel_action(InspectorControlAction::StartEditSelectedWord);
        state.transcript_word_edit_draft = "OpenScreen25".into();
        state.apply_panel_action(InspectorControlAction::CommitEditSelectedWord);
        assert_eq!(state.doc.transcripts[0].words[2].text, "OpenScreen25");
        assert_eq!(
            state.doc.transcripts[0].words[2].original_text.as_deref(),
            Some("OpenScreen")
        );
        state.apply_panel_action(InspectorControlAction::RevertEditedWord("w3".into()));
        assert_eq!(state.doc.transcripts[0].words[2].text, "OpenScreen");

        // A narrow caption inspector uses the existing locale strings, including
        // the line count, without changing the preset identifier on disk.
        state.set_locale("fr");
        state.apply_panel_action(InspectorControlAction::SetTranscriptSubtab(
            TranscriptSubtab::Captions,
        ));
        state.caption_settings.enabled = true;
        state.captions_enabled = true;
        let fr = compute_editor_layout(&state, 1024.0, 720.0);
        let count = fr.inspector_controls.iter().find(|c| c.id == "cap.cueCount").unwrap();
        assert!(count.label.contains("sous-titres") && !count.label.contains("{{count}}"));
        assert!(count.rect.height >= 28.0);
        assert!(fr.inspector_controls.iter().any(|c| c.id == "cap.style.Classic" && c.label == "Classique"));
        state.set_locale("en");

        // 3. Media mode live search filtering
        state.mode = EditorWorkspaceMode::Media;
        let lay_media_all = compute_editor_layout(&state, 1438.0, 898.0);
        assert_eq!(lay_media_all.media_cards.len(), 1);
        state.media_search_query = "no-such-clip".into();
        let lay_media_none = compute_editor_layout(&state, 1438.0, 898.0);
        assert_eq!(lay_media_none.media_cards.len(), 0);
        state.media_search_query.clear();

        // 4. 9:16 portrait format exposes `Recording: Whole | Follow cursor`
        state.mode = EditorWorkspaceMode::Edit;
        state.facet = InspectorFacet::Effects;
        state.apply_panel_action(InspectorControlAction::SetAspectRatio("9:16".into()));
        assert!(state.format_fill_available());
        let lay_916 = compute_editor_layout(&state, 1438.0, 898.0);
        assert!(
            lay_916
                .inspector_controls
                .iter()
                .any(|c| c.id == "fx.recfill.1" && c.label == "Follow cursor"),
            "9:16 must reveal Follow cursor control"
        );

        // 5. Wordmark Change language inline scrollable locale list (7 visible rows)
        state.app_menu_open = true;
        state.app_menu_lang_open = true;
        let lay_menu = compute_editor_layout(&state, 1438.0, 898.0);
        let locale_rows = lay_menu
            .app_menu_items
            .iter()
            .filter(|(a, _, _, _)| matches!(a, AppMenuAction::SelectLocale(_)))
            .count();
        assert_eq!(locale_rows, 7, "inline language list should show 7 scrollable rows");
    }

    #[test]
    fn round4_wave_ab_micro_nudges_and_wave_c_record_source_modal_t001_and_hud_uia() {
        use crate::ui_model::{
            build_hud_uia_tree, build_uia_tree, hit_test_editor_ui, ActiveDialog, ControlVisual,
            DisplaySourceOption, EditorWorkspaceMode, HudPilotState, InspectorControlAction,
            UiControlHit,
        };

        // 1. Wave A/B exact micro-nudge checks at 1440×900 (1px window border -> 1438×898 inner)
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.padding_pct = 45.0; // ISO Audit Fixture padding=45 -> Auto 1280×782 (aspect 1.6378)
        let lay_ed = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            (lay_ed.viewport.width - 683.0).abs() <= 1.5
                && (lay_ed.viewport.height - 417.0).abs() <= 1.0
                && (lay_ed.viewport.x - 178.5).abs() <= 1.5
                && (lay_ed.viewport.y - 74.0).abs() <= 1.0,
            "Stage viewport should match v2.5.0 683×417 at (178.5, 74): {:?}",
            lay_ed.viewport
        );
        assert!(
            (lay_ed.lane_clip_rect.x - 21.0).abs() <= 0.5,
            "Edit clip track x should be 21px: {:?}",
            lay_ed.lane_clip_rect
        );

        // Media mode card height (141px = 84px thumb + 57px meta) & import button spacing (44px)
        state.mode = EditorWorkspaceMode::Media;
        let lay_med = compute_editor_layout(&state, 1440.0, 900.0);
        assert_eq!(lay_med.media_cards.len(), 1);
        assert!((lay_med.media_cards[0].2.height - 141.0).abs() <= 0.5);
        assert!((lay_med.media_import_btn.height - 44.0).abs() <= 0.5);

        // Wordmark popover keeps its anchor and grows to fit the build version.
        state.mode = EditorWorkspaceMode::Edit;
        state.app_menu_open = true;
        let lay_pop = compute_editor_layout(&state, 1440.0, 900.0);
        let pop = lay_pop.app_menu_panel.expect("app menu panel");
        assert!((pop.x - 80.0).abs() <= 0.5, "pop.x={}", pop.x);
        assert!((pop.y - 51.0).abs() <= 0.5, "pop.y={}", pop.y);
        assert!(pop.width >= 230.0 && pop.x + pop.width <= 1440.0, "pop.w={}", pop.width);
        assert!((pop.height - 474.0).abs() <= 6.0, "pop.h={}", pop.height);
        assert_eq!(
            lay_pop.app_menu_items.last().map(|(a, _, _, _)| *a),
            Some(crate::ui_model::AppMenuAction::Quit)
        );
        state.app_menu_open = false;

        // 2. Wave C: Record mode exact 8 rows, defaults, T-001 button & SourceModal flow
        state.mode = EditorWorkspaceMode::Rec;
        state.rec_sources = vec![
            DisplaySourceOption {
                id: "0".into(),
                source_type: "display".into(),
                label: "Display 1 · 1920×1080".into(),
                width: 1920,
                height: 1080,
                x: 0,
                y: 0,
                display_id: 1,
                is_primary: true,
            },
            DisplaySourceOption {
                id: "9001".into(),
                source_type: "window".into(),
                label: "Browser Window · 1280×720".into(),
                width: 1280,
                height: 720,
                x: 0,
                y: 0,
                display_id: 0,
                is_primary: false,
            },
        ];
        assert!(!state.rec_system_audio);
        assert!(!state.rec_mic);
        assert!(!state.rec_camera);
        assert!(state.rec_editable_cursor);
        assert!(state.rec_auto_zoom);
        assert!(!state.rec_hide_icons);
        assert!(!state.rec_source_chosen);

        let lay_rec = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            (lay_rec.rec_settings_card.width - 360.0).abs() <= 1.0
                && (lay_rec.rec_preview_rect.width - 720.0).abs() <= 1.0
                && (lay_rec.rec_preview_rect.height - 405.0).abs() <= 1.0,
            "Record card/preview geometry mismatch: card={:?}, pv={:?}",
            lay_rec.rec_settings_card,
            lay_rec.rec_preview_rect
        );
        assert_eq!(
            lay_rec.inspector_controls.len(),
            10,
            "Record card must show 10 default rows (including Countdown and Show keystrokes)"
        );
        // Verify Add to current project is a toggle row (default ON when project has clips, OFF when empty)
        assert!(
            state.rec_add_to_current_project,
            "Add to current project must default ON for a project with clips"
        );
        let empty_state = EditorPilotState::new(
            create_empty_document("empty_rec", "Empty", "2026-12-21T00:00:00Z"),
            ThemeMode::Dark,
            "en",
        );
        assert!(
            !empty_state.rec_add_to_current_project,
            "Add to current project must default OFF for an empty project"
        );
        let add_cx = lay_rec.rec_add_to_project_btn.x + lay_rec.rec_add_to_project_btn.width * 0.5;
        let add_cy = lay_rec.rec_add_to_project_btn.y + lay_rec.rec_add_to_project_btn.height * 0.5;
        assert_eq!(
            hit_test_editor_ui(&state, &lay_rec, add_cx, add_cy),
            Some(UiControlHit::RecAddToCurrentProject)
        );
        let rec_uia = build_uia_tree(&state, &lay_rec);
        let stage_uia = rec_uia
            .children
            .iter()
            .find(|n| n.automation_id == "openscreen.stage")
            .expect("stage UIA node");
        let add_uia = stage_uia
            .children
            .iter()
            .find(|n| n.automation_id == "rec.addToProject")
            .expect("rec.addToProject UIA node");
        assert_eq!(add_uia.value.as_deref(), Some("On"));
        state.rec_add_to_current_project = false;
        let rec_uia_off = build_uia_tree(&state, &compute_editor_layout(&state, 1440.0, 900.0));
        let stage_uia_off = rec_uia_off
            .children
            .iter()
            .find(|n| n.automation_id == "openscreen.stage")
            .expect("stage UIA node");
        assert_eq!(
            stage_uia_off
                .children
                .iter()
                .find(|n| n.automation_id == "rec.addToProject")
                .and_then(|n| n.value.as_deref()),
            Some("Off")
        );
        state.rec_add_to_current_project = true;
        assert!(stage_uia.children.iter().any(|n| n.automation_id == "rec.startRecording"));
        assert!(stage_uia.children.iter().any(|n| n.automation_id == "rec.cancel"));

        // Toggling Mic On expands inline Mic device selector row
        state.apply_panel_action(InspectorControlAction::RecToggleMic);
        assert!(state.rec_mic);
        let lay_rec_mic = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            lay_rec_mic.inspector_controls.iter().any(|c| c.id == "rec.mic.device"),
            "turning Mic On must reveal inline Mic device selector"
        );

        // Clicking Source row opens 660×540 visual SourceModal with Screens/Windows tabs & selection
        state.apply_panel_action(InspectorControlAction::OpenRecordSourcePicker);
        assert_eq!(state.dialog, ActiveDialog::RecordSourcePicker);
        let lay_src = compute_editor_layout(&state, 1440.0, 900.0);
        let dlg = lay_src.dialog_panel.expect("SourceModal dialog panel");
        assert!((dlg.width - 660.0).abs() <= 1.0 && (dlg.height - 540.0).abs() <= 1.0);
        assert!(lay_src.dialog_controls.iter().any(|c| c.id == "src.tab.screens" && c.active));
        assert!(lay_src
            .dialog_controls
            .iter()
            .any(|c| matches!(c.visual, ControlVisual::SourceThumbCard { is_window: false, .. })));

        // Switch to Windows tab and pick the window source
        state.apply_panel_action(InspectorControlAction::SetRecordSourceModalTab("windows"));
        let lay_win = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_win
            .dialog_controls
            .iter()
            .any(|c| matches!(c.visual, ControlVisual::SourceThumbCard { is_window: true, .. })));
        state.apply_panel_action(InspectorControlAction::SelectRecordSourceById("9001".into()));
        assert_eq!(state.dialog, ActiveDialog::None);
        assert!(state.rec_source_chosen);
        assert_eq!(state.rec_source_idx, 1);

        // 3. Compact full-pill Adaptive Smart Glass HUD: 906×694 reserve with 453×54 idle pill & 10 visible UIA buttons
        let hud = HudPilotState::bottom_centered(1440.0, 900.0, false);
        assert!((hud.bounds.width - 906.0).abs() <= 1.0);
        assert!((hud.bounds.height - 694.0).abs() <= 1.0);
        assert!((hud.bar_rect.width - 453.0).abs() <= 1.0);
        assert!((hud.bar_rect.height - 54.0).abs() <= 1.0);
        assert!((hud.bar_rect.x - hud.bounds.x - 226.5).abs() <= 1.0);
        assert!((hud.bar_rect.y - hud.bounds.y - 620.0).abs() <= 1.0);
        assert_eq!(hud.source_label, "Screen");
        assert_eq!(hud.locale_label, "EN");
        assert!(!hud.system_audio_enabled);
        assert!(!hud.mic_enabled);
        assert!(!hud.camera_enabled);
        assert!(hud.editable_cursor);

        let hud_uia = build_hud_uia_tree(&hud);
        assert_eq!(hud_uia.automation_id, "openscreen.hud.root");
        assert_eq!(hud_uia.children.len(), 10, "compact idle horizontal HUD must expose 10 visible UIA child buttons");
        for child in &hud_uia.children {
            assert!(
                child.bounds.x >= 0.0
                    && child.bounds.y >= 0.0
                    && child.bounds.x + child.bounds.width <= hud.bounds.width + 0.5
                    && child.bounds.y + child.bounds.height <= hud.bounds.height + 0.5,
                "HUD UIA child {} out of local bounds: {:?}",
                child.automation_id,
                child.bounds
            );
        }
    }

    #[test]
    fn round5_wave_d_modals_inspectors_presets_chat_and_nudges() {
        use crate::shortcuts_store::{ShortcutActionId, ShortcutMap};
        use crate::ui_model::{
            build_uia_tree, compute_editor_layout, ActiveDialog, ControlVisual,
            InspectorControlAction, InspectorFacet,
        };

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.padding_pct = 45.0;

        // 1. Viewport integer snapping & Edit track_x = 21.0
        let base = compute_editor_layout(&state, 1440.0, 900.0);
        assert_eq!(base.viewport.x.fract(), 0.0);
        assert_eq!(base.viewport.y.fract(), 0.0);
        assert_eq!(base.viewport.width.fract(), 0.0);
        assert_eq!(base.viewport.height.fract(), 0.0);
        assert!((base.scrub_track.x - 21.0).abs() < 0.01);

        // 2. Export modal: 960×434 compact card (incl. #1702 Made with OpenScreen toggle) + canonical GIF FPS ladder switch (15/20/25/30)
        state.dialog = ActiveDialog::Export;
        let exp_mp4 = compute_editor_layout(&state, 1440.0, 900.0);
        let ep = exp_mp4.dialog_panel.expect("export dialog");
        assert!((ep.width - 960.0).abs() <= 1.0 && (ep.height - 434.0).abs() <= 1.0);
        assert!(exp_mp4.dialog_controls.iter().any(|c| c.id == "dlg.exportCredit" && !c.active));
        assert!(exp_mp4.dialog_controls.iter().any(|c| c.id == "dlg.fps.60" && c.active));
        state.apply_panel_action(InspectorControlAction::DialogSelectFormat("gif"));
        assert_eq!(state.export_fps, 15);
        let exp_gif = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!exp_gif.dialog_controls.iter().any(|c| c.id == "dlg.fps.10"));
        assert!(exp_gif.dialog_controls.iter().any(|c| c.id == "dlg.fps.15" && c.active));
        assert!(exp_gif.dialog_controls.iter().any(|c| c.id == "dlg.fps.20"));
        assert!(exp_gif.dialog_controls.iter().any(|c| c.id == "dlg.fps.25"));
        assert!(exp_gif.dialog_controls.iter().any(|c| c.id == "dlg.fps.30"));

        // Four settings tabs share one scrollable body. Switching resets the scroll position.
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = crate::ui_model::SettingsTab::Llm;
        state.dialog_scroll_y = 0.0;
        let set_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let sp = set_lay.dialog_panel.expect("settings panel");
        assert!((sp.width - 696.0).abs() <= 1.0 && (sp.height - 660.0).abs() <= 1.0);
        for tab_id in [
            "dlg.set.tab.mcp",
            "dlg.set.tab.chat",
            "dlg.set.tab.transcription",
            "dlg.set.tab.voice",
        ] {
            assert!(
                set_lay.dialog_controls.iter().any(|c| c.id == tab_id),
                "AI settings must render fixed tab `{tab_id}`"
            );
        }
        let acp_cards = set_lay
            .dialog_controls
            .iter()
            .filter(|c| matches!(c.visual, ControlVisual::AcpHarnessCard { .. }))
            .count();
        assert_eq!(
            acp_cards, 6,
            "ACP Harness tab must display all 6 canonical harness cards (OpenCode + 4 built-ins + Custom)"
        );
        assert!(
            !set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.hdr"),
            "Voice & Lip-Sync controls must stay compartmentalized off the ACP Harness tab"
        );
        state.apply_panel_action(InspectorControlAction::AcpSelectHarness("custom".into()));
        let custom_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(custom_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.acp.customCmd"));
        assert!(custom_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.acp.customArgs"));
        state.apply_panel_action(InspectorControlAction::AcpSelectHarness("opencode".into()));

        // Switching tabs resets scroll and shows each compartment cleanly
        state.dialog_scroll_y = 120.0;
        state.apply_panel_action(InspectorControlAction::DialogSettingsTab(
            crate::ui_model::SettingsTab::VoiceLipSync,
        ));
        assert_eq!(state.dialog_scroll_y, 0.0);
        let voice_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(voice_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.hdr"));
        assert!(voice_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.falVoiceModel"));
        assert!(voice_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.falVideoModel"));
        assert!(voice_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.disclosure"));

        state.apply_panel_action(InspectorControlAction::DialogSettingsTab(
            crate::ui_model::SettingsTab::AudioStt,
        ));
        let stt_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(stt_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tr.hdr"));
        assert!(stt_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.whisper"));
        // Redundant legacy STT footer (`Download models` / `Delete models` / `Check Runtime`) removed!
        assert!(!stt_lay.dialog_controls.iter().any(|c| {
            matches!(
                c.id.as_str(),
                "dlg.set.stt.status"
                    | "dlg.set.stt.download"
                    | "dlg.set.stt.delete"
                    | "dlg.set.stt.probe"
            )
        }));

        state.apply_panel_action(InspectorControlAction::DialogSettingsTab(
            crate::ui_model::SettingsTab::Mcp,
        ));
        let mcp_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(mcp_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.mcp.hdr"));
        state.apply_panel_action(InspectorControlAction::DialogSettingsTab(
            crate::ui_model::SettingsTab::Llm,
        ));

        // 4. Shortcuts modal: 420×815 + exact Legacy bindings (C=Change layout, A=Add Annotation, M=Add Audio, Ctrl+D=Duplicate)
        let sc_map = ShortcutMap::default_bindings();
        assert_eq!(sc_map.binding_for(ShortcutActionId::ChangeLayout).format_keycap(), "C");
        assert_eq!(sc_map.binding_for(ShortcutActionId::AddAnnotation).format_keycap(), "A");
        assert_eq!(sc_map.binding_for(ShortcutActionId::AddAudio).format_keycap(), "M");
        assert_eq!(ShortcutActionId::Duplicate.label(), "Duplicate Selected");
        state.dialog = ActiveDialog::Shortcuts;
        let sc_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let scp = sc_lay.dialog_panel.expect("shortcuts panel");
        assert!((scp.width - 420.0).abs() <= 1.0 && (scp.height - 764.0).abs() <= 1.0);
        assert!(sc_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.sc.fix.1" && c.value_label.starts_with("Ctrl + Shift + Z")));

        // 5. Edit Clip modal: 720×805 + portalled clip picker
        state.dialog = ActiveDialog::None;
        state.clip_picker_open = true;
        let cp_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(cp_lay.clip_picker_panel.is_some());
        assert!(cp_lay.clip_picker_controls.iter().any(|c| c.id == "clipPicker.0"));
        state.open_edit_clip(None);
        assert!(!state.clip_picker_open);
        let ec_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let ecp = ec_lay.dialog_panel.expect("edit clip panel");
        assert!((ecp.width - 720.0).abs() <= 1.0 && (ecp.height - 824.0).abs() <= 1.0);

        // 6. Presets popover (216px, single OpenScreen Built-in row) & Left Chat (392px + History modal)
        state.dialog = ActiveDialog::None;
        state.presets_menu_open = true;
        let pm_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let pmp = pm_lay.presets_menu_panel.expect("presets panel");
        assert!((pmp.width - 216.0).abs() <= 1.0);
        assert!(pm_lay
            .presets_controls
            .iter()
            .any(|c| c.label == "OpenScreen" && c.value_label == "Built-in"));
        state.presets_menu_open = false;

        state.chat_open = true;
        let ch_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let chp = ch_lay.chat_panel.expect("chat panel");
        assert!((chp.width - 392.0).abs() <= 1.0);
        assert!(ch_lay.inspector.width >= 240.0, "right inspector must remain open alongside chat");
        assert!(ch_lay.chat_resize_handle_rect.width >= 6.0);
        let ch_uia = build_uia_tree(&state, &ch_lay);
        assert!(ch_uia.children.iter().any(|n| n.automation_id == "openscreen.chat"));
        state.apply_panel_action(InspectorControlAction::OpenChatHistory);
        assert_eq!(state.dialog, ActiveDialog::ChatHistory);
        state.dialog = ActiveDialog::None;

        // 7. Wave D Inspectors: Cursor (5-col, auto_hide off), Audio (compact Reset, 0 duplicate TTS), Zoom (4 icon 3D cards, single header ×)
        assert!(!state.cursor_auto_hide);
        state.selected_id = None;
        state.facet = InspectorFacet::Audio;
        let aud_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(aud_lay.inspector_controls.iter().any(|c| c.id == "aud.enhance"));
        assert!(
            !aud_lay.inspector_controls.iter().any(|c| c.id.starts_with("aud.tts.")),
            "Round 16: duplicate AI Speech (TTS) section must NOT exist on Audio tab"
        );
        state.selected_id = Some(state.doc.zoom_ranges[0].id.clone());
        let zm_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert_eq!(zm_lay.inspector_help_btn.width, 0.0);
        assert_eq!(zm_lay.inspector_collapse_btn.width, 0.0);
        assert!(zm_lay.inspector_header_action_btn.is_some());
        assert_eq!(
            zm_lay
                .inspector_controls
                .iter()
                .filter(|c| matches!(c.visual, ControlVisual::Zoom3dCard(_)))
                .count(),
            4
        );
    }

    #[test]
    fn round6_surgical_polish_and_p1_fixes() {
        use crate::ui_model::{
            compute_editor_layout, hit_test_editor_ui, ActiveDialog, ControlVisual,
            EditorWorkspaceMode, InspectorControlAction, InspectorFacet, UiControlHit,
        };

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.padding_pct = 45.0;

        // 1. Centered 4-tab AI Settings (`696×660` -> y=119 at 898h) & ACP harness card hit-testing
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = crate::ui_model::SettingsTab::Llm;
        let det_lay = compute_editor_layout(&state, 1438.0, 898.0);
        let sp = det_lay.dialog_panel.expect("settings panel");
        assert!((sp.y - 119.0).abs() <= 1.0, "centered AI settings panel.y={}", sp.y);
        let body_r = det_lay.dialog_body_rect.expect("settings body rect");
        let oc_card = det_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.set.acp.card.opencode")
            .expect("dlg.set.acp.card.opencode control");
        assert!(
            oc_card.rect.y >= body_r.y
                && oc_card.rect.y + oc_card.rect.height <= body_r.y + body_r.height,
            "OpenCode card should sit cleanly inside body_rect: {:?} vs {:?}",
            oc_card.rect,
            body_r
        );
        let hit = hit_test_editor_ui(
            &state,
            &det_lay,
            oc_card.rect.x + oc_card.rect.width * 0.5,
            oc_card.rect.y + oc_card.rect.height * 0.5,
        );
        assert_eq!(
            hit,
            Some(UiControlHit::PanelControl(
                InspectorControlAction::AcpSelectHarness("opencode".into())
            ))
        );

        // 2. Export modal exact Legacy label "Quality" & exact y=54..488 (h=434 incl. #1702 credit row) geometry
        state.dialog = ActiveDialog::Export;
        let exp_lay = compute_editor_layout(&state, 1438.0, 898.0);
        let ep = exp_lay.dialog_panel.expect("export panel");
        assert!((ep.y - 54.0).abs() <= 0.5 && (ep.height - 434.0).abs() <= 0.5);
        let q_hdr = exp_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.q.hdr")
            .expect("quality header");
        assert_eq!(q_hdr.label, "Quality");

        // 3. Shortcuts modal exact Legacy y=66..830 (h=764) & ghost buttons
        state.dialog = ActiveDialog::Shortcuts;
        let sc_lay = compute_editor_layout(&state, 1438.0, 898.0);
        let scp = sc_lay.dialog_panel.expect("shortcuts panel");
        assert!((scp.y - 66.0).abs() <= 0.5 && (scp.height - 764.0).abs() <= 0.5);
        assert!(sc_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.sc.cancel" && matches!(c.visual, ControlVisual::GhostButton)));

        // 4. Edit Clip modal: y=52, preview y=144, trim y=604, single-row Ratio+Rotation, dirty-gated Apply
        state.open_edit_clip(None);
        let ec_lay = compute_editor_layout(&state, 1438.0, 898.0);
        assert!(!state.edit_clip_is_dirty());
        let apply_btn = ec_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.clip.apply")
            .expect("apply button");
        assert!(!apply_btn.active, "Apply must render muted/inactive before any edit");
        let ratio0 = ec_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.clip.ratio.0")
            .expect("ratio 0");
        let rot0 = ec_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.clip.rot.0")
            .expect("rot 0");
        assert!((ratio0.rect.y - rot0.rect.y).abs() <= 0.5, "Ratio and Rotation must share one row");
        assert!((ec_lay.edit_clip_preview_rect.expect("pv").y - 144.0).abs() <= 1.0);
        assert!((ec_lay.edit_clip_trim_track_rect.expect("tr").y - 602.0).abs() <= 1.0);
        assert!((ec_lay.edit_clip_trim_track_rect.expect("tr").height - 36.0).abs() <= 0.5);
        for h in [576., 640., 720., 768., 898.] {
            let lay = compute_editor_layout(&state, 1024., h);
            let field = |id: &str| lay.dialog_controls.iter().find(|c| c.id == id).unwrap().rect;
            let pv = lay.edit_clip_preview_rect.unwrap();
            let track = lay.edit_clip_trim_track_rect.unwrap();
            assert!(pv.y + pv.height < field("dlg.clip.play").y);
            assert!(track.y + track.height < field("dlg.clip.ratio.0").y);
            assert!(field("dlg.clip.w").y + 30. < field("dlg.clip.apply").y);
            assert!(field("dlg.clip.apply").y + 32. <= h);
        }
        state.apply_panel_action(InspectorControlAction::EditClipSetRotation(180));
        assert!(state.edit_clip_is_dirty());
        let ec_dirty = compute_editor_layout(&state, 1438.0, 898.0);
        assert!(
            ec_dirty
                .dialog_controls
                .iter()
                .any(|c| c.id == "dlg.clip.apply" && c.active),
            "Apply must activate mint once clip is edited"
        );

        // 5. Inspectors: exact Legacy padding, square wallpaper swatches, 38px Camera tiles, Zoom [1.5×, 1.8×, 2.2×, custom]
        state.dialog = ActiveDialog::None;
        state.selected_id = None;
        state.facet = InspectorFacet::Effects;
        let fx_lay = compute_editor_layout(&state, 1438.0, 898.0);
        let wp_ctrl = fx_lay
            .inspector_controls
            .iter()
            .find(|c| c.id == "fx.wp.11")
            .expect("wallpaper 11 swatch");
        assert!(
            (wp_ctrl.rect.width - wp_ctrl.rect.height).abs() <= 0.5,
            "Wallpaper swatches must be square: {:?}",
            wp_ctrl.rect
        );
        state.facet = InspectorFacet::Layout;
        let cam_lay = compute_editor_layout(&state, 1438.0, 898.0);
        let preset0 = cam_lay
            .inspector_controls
            .iter()
            .find(|c| c.id == "lay.preset.0")
            .expect("cam preset 0");
        assert!((preset0.rect.height - 38.0).abs() <= 0.5);
        assert!(cam_lay.inspector_controls.iter().any(|c| {
            c.id == "lay.preset.hdr"
                && c.value_label == "PiP · Bottom right"
                && matches!(c.visual, ControlVisual::InlineSectionHeader)
        }));

        state.selected_id = Some(state.doc.zoom_ranges[0].id.clone());
        let zm_lay = compute_editor_layout(&state, 1438.0, 898.0);
        let z2 = zm_lay.inspector_controls.iter().find(|c| c.id == "sel.zoom.2").expect("1.5x");
        let z3 = zm_lay.inspector_controls.iter().find(|c| c.id == "sel.zoom.3").expect("1.8x");
        let z4 = zm_lay.inspector_controls.iter().find(|c| c.id == "sel.zoom.4").expect("2.2x");
        assert!(z2.rect.x < z3.rect.x && z3.rect.x < z4.rect.x);
        assert!(zm_lay.inspector_controls.iter().any(|c| {
            c.id == "sel.zoom.3dHdr" && matches!(c.visual, ControlVisual::InlineSectionHeader)
        }));

        // 6. Record mode Start recording footer exact y=796
        state.selected_id = None;
        state.mode = EditorWorkspaceMode::Rec;
        let rec_lay = compute_editor_layout(&state, 1438.0, 898.0);
        assert!(
            (rec_lay.rec_new_recording_btn.y - 796.0).abs() <= 2.0,
            "Start recording button y={} should match Legacy 796",
            rec_lay.rec_new_recording_btn.y
        );
    }

    #[test]
    fn round7_mute_isolation_and_final_polish() {
        use crate::ui_model::{
            compute_editor_layout, ActiveDialog, InspectorControlAction, InspectorFacet,
        };

        let dir = std::env::temp_dir().join(format!(
            "openscreen_round7_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");

        // 1. P2 Regression Guard: global `tts-config.json` with `muteRecording: true` must NEVER
        // bleed into a clean project whose `legacyEditor.recordingMuted` is false/absent.
        std::fs::write(
            dir.join("tts-config.json"),
            r#"{"ttsProvider":"openai","ttsVoice":"alloy","whisperModel":"base","sttLanguage":"auto","autoTranscribeImport":false,"voiceEnhanceEnabled":false,"muteRecording":true}"#,
        )
        .expect("write tts-config.json");

        let vault = openscreen_core::secrets::InMemorySecretStore::default();
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        assert!(!state.mute_recording, "fresh document starts unmuted");
        state.hydrate_settings(dir.clone(), &vault);
        assert!(
            !state.mute_recording,
            "global tts-config.json muteRecording=true must not overwrite clean project"
        );

        // Toggling mute updates the project's `legacyEditor.recordingMuted`, never global persisted settings.
        state.apply_panel_action(InspectorControlAction::ToggleMuteRecording);
        assert!(state.mute_recording);
        assert_eq!(
            state
                .doc
                .legacy_editor
                .as_ref()
                .and_then(|v| v.get("recordingMuted")),
            Some(&serde_json::json!(true))
        );
        assert!(
            !state.to_persisted_settings().tts_audio_config.mute_recording,
            "to_persisted_settings must not leak project mute state globally"
        );

        // Reloading a clean project resets mute_recording to false; reloading the muted project preserves true.
        let muted_doc = state.doc.clone();
        state.doc = pilot_sample_doc();
        state.sync_cached_fields_from_doc();
        assert!(!state.mute_recording, "clean project must open unmuted");
        state.doc = muted_doc;
        state.sync_cached_fields_from_doc();
        assert!(state.mute_recording, "project with legacyEditor.recordingMuted=true stays muted");

        // 2. Composition conditional ResetIconButton (`fx.padding.reset`, `fx.roundness.reset`, `fx.motionblur.reset`)
        state.facet = InspectorFacet::Effects;
        state.padding_pct = 50.0;
        state.roundness_px = 12.0;
        state.motion_blur_pct = 0.0;
        let def_lay = compute_editor_layout(&state, 1438.0, 898.0);
        assert!(!def_lay.inspector_controls.iter().any(|c| c.id == "fx.padding.reset"));
        assert!(!def_lay.inspector_controls.iter().any(|c| c.id == "fx.roundness.reset"));
        assert!(!def_lay.inspector_controls.iter().any(|c| c.id == "fx.motionblur.reset"));

        state.apply_panel_action(InspectorControlAction::SetPadding(25.0));
        state.apply_panel_action(InspectorControlAction::SetRoundness(24.0));
        state.apply_panel_action(InspectorControlAction::SetMotionBlur(30.0));
        let mod_lay = compute_editor_layout(&state, 1438.0, 898.0);
        assert!(mod_lay.inspector_controls.iter().any(|c| c.id == "fx.padding.reset"));
        assert!(mod_lay.inspector_controls.iter().any(|c| c.id == "fx.roundness.reset"));
        assert!(mod_lay.inspector_controls.iter().any(|c| c.id == "fx.motionblur.reset"));
        let pad_rst = mod_lay
            .inspector_controls
            .iter()
            .find(|c| c.id == "fx.padding.reset")
            .unwrap()
            .action
            .clone();
        state.apply_panel_action(pad_rst);
        assert!((state.padding_pct - 50.0).abs() < 0.01);

        // 3. Export modal exact top alignment (y=54 -> top border y=53, MP4 y=145/143)
        state.dialog = ActiveDialog::Export;
        let exp_lay = compute_editor_layout(&state, 1438.0, 898.0);
        assert!((exp_lay.dialog_panel.expect("export panel").y - 54.0).abs() <= 0.5);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round8_hud_states_popovers_click_through_and_clean_defaults() {
        use crate::ui_model::{
            build_hud_uia_tree, DisplaySourceOption, HudHitAction, HudPilotState, HudPopoverKind,
            HudSourceTab,
        };

        // 1. Fresh EditorPilotState starts with zero fake hardcoded mic/camera device strings
        let state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        assert!(
            state.rec_mic_devices.is_empty(),
            "rec_mic_devices must start empty until real OS enumeration"
        );
        assert!(
            state.rec_cam_devices.is_empty(),
            "rec_cam_devices must start empty until real OS enumeration"
        );

        // 2. Transparent 906×694 HUD reserve + click-through hit test
        let mut hud = HudPilotState::bottom_centered_in_work_area(0.0, 0.0, 1920.0, 1040.0, false);
        assert!((hud.bounds.width - 906.0).abs() <= 0.5);
        assert!((hud.bounds.height - 694.0).abs() <= 0.5);
        assert!(!hud.hit_test_interactive_local(8.0, 8.0), "empty reserve must be click-through");
        assert!(
            hud.hit_test_interactive_local(453.0, 647.0),
            "idle HUD bar center must accept clicks"
        );

        // 3. Active recording state expands Stop+Timer pill, exposes Pause/Restart/Cancel, locks pre-take toggles
        hud.recording = true;
        hud.elapsed_sec = 73.0;
        hud.recompute_layout();
        assert!(hud.record_btn.width >= 80.0, "active record Stop+Timer pill must expand to >= 80px");
        assert!(hud.is_action_locked(&HudHitAction::ToggleSourcePicker));
        assert!(hud.is_action_locked(&HudHitAction::ToggleMic));
        assert!(hud.is_action_locked(&HudHitAction::OpenStudio));
        assert!(!hud.is_action_locked(&HudHitAction::PauseResume));
        assert!(!hud.is_action_locked(&HudHitAction::ToggleNotes));
        assert!(!hud.is_action_locked(&HudHitAction::CloseHud));
        let rec_uia = build_hud_uia_tree(&hud);
        assert!(rec_uia.children.iter().any(|c| c.automation_id == "hud.pause"));
        assert!(rec_uia.children.iter().any(|c| c.automation_id == "hud.restart"));
        assert!(!rec_uia.children.iter().any(|c| c.automation_id == "hud.cancel"));
        assert!(rec_uia.children.iter().any(|c| c.automation_id == "hud.notes"));
        assert!(rec_uia.children.iter().any(|c| c.automation_id == "hud.deviceSettings"));
        assert!(rec_uia.children.iter().any(|c| c.automation_id == "hud.quit"));
        assert!(!rec_uia.children.iter().any(|c| c.automation_id == "hud.openStudio"));

        // 4. Vertical layout + conditional Camera Preview toggle
        hud.recording = false;
        hud.camera_enabled = true;
        hud.vertical_layout = true;
        hud.recompute_layout();
        assert!((hud.bar_rect.width - 54.0).abs() <= 1.0, "vertical idle bar must be 54px wide");
        let vert_uia = build_hud_uia_tree(&hud);
        assert!(
            vert_uia
                .children
                .iter()
                .any(|c| c.automation_id == "hud.cameraPreview"),
            "Camera On must reveal conditional camera preview eye toggle"
        );

        // 5. Floating popovers fit inside the 906×694 reserve and expose hud.pop.* UIA controls
        hud.vertical_layout = false;
        hud.recompute_layout();
        let sources = vec![
            DisplaySourceOption {
                id: "0".into(),
                source_type: "display".into(),
                label: "Display 1 · 1920×1080".into(),
                width: 1920,
                height: 1080,
                x: 0,
                y: 0,
                display_id: 1,
                is_primary: true,
            },
            DisplaySourceOption {
                id: "42".into(),
                source_type: "window".into(),
                label: "Code Editor · 1280×800".into(),
                width: 1280,
                height: 800,
                x: 0,
                y: 0,
                display_id: 0,
                is_primary: false,
            },
        ];
        let mics = vec!["Real Studio Mic".to_string()];
        let cams = vec!["Real USB Webcam".to_string()];

        for kind in [
            HudPopoverKind::SourcePicker { tab: HudSourceTab::Screens, record_after_select: false },
            HudPopoverKind::DeviceSettings,
            HudPopoverKind::LanguageMenu,
        ] {
            hud.open_popover = kind;
            hud.sync_popover_layout(&sources, 0, &mics, 0, &cams, 0);
            let pop = hud.popover_rect.expect("popover rect");
            assert!(pop.x >= hud.bounds.x - 0.5 && pop.y >= hud.bounds.y - 0.5);
            assert!(pop.x + pop.width <= hud.bounds.x + hud.bounds.width + 0.5);
            assert!(pop.y + pop.height <= hud.bounds.y + hud.bounds.height + 0.5);
            assert!(hud.hit_test_interactive(pop.x + 12.0, pop.y + 12.0));
            let pop_uia = build_hud_uia_tree(&hud);
            assert!(
                pop_uia.children.iter().any(|c| c.automation_id.starts_with("hud.pop.")),
                "popover {kind:?} must expose hud.pop.* UIA controls"
            );
            if matches!(kind, HudPopoverKind::DeviceSettings) {
                let mr = hud.popover_mic_meter_rect.expect("mic meter rect");
                let cam0 = hud
                    .popover_items
                    .iter()
                    .find(|it| it.id == "hud.pop.cam.0")
                    .expect("first camera row");
                assert!(
                    cam0.rect.y >= mr.y + 52.0,
                    "Camera heading (mr.y+36..52) must never overlap first camera row (y={})",
                    cam0.rect.y
                );
            }
        }

        // 6. Selecting "Display 1" keeps compact horizontal source pill icon-only while surfacing the name in tooltip
        let idle_src_w = hud.source_btn.width;
        hud.source_chosen = true;
        hud.source_label = "Display 1".into();
        hud.recording = true;
        hud.recompute_layout();
        assert!(
            (hud.source_btn.width - idle_src_w).abs() <= 0.5 && (hud.source_btn.width - 50.0).abs() <= 0.5,
            "compact icon-only source pill must remain 50px wide (was {idle_src_w}, now {})",
            hud.source_btn.width
        );
        assert!(
            hud.tooltip_text_for(&HudHitAction::ToggleSourcePicker)
                .as_deref()
                .is_some_and(|t| t.contains("Display 1")),
            "source pill tooltip must surface selected Display 1 label"
        );
        assert!(
            hud.bar_rect.width <= hud.bounds.width,
            "recording HUD bar must remain within 906px reserve (w={})",
            hud.bar_rect.width
        );
    }

    #[test]
    fn round10_5_rec_stage_countdown_and_source_modal_wiring() {
        use crate::ui_model::{
            build_uia_tree, compute_editor_layout, create_demo_project_document,
            hit_test_editor_ui, ActiveDialog, DisplaySourceOption, EditorWorkspaceMode,
            HudPilotState, HudPopoverAction, HudPopoverKind, InspectorControlAction, UiControlHit,
        };

        let mut state = EditorPilotState::new(
            create_demo_project_document(),
            ThemeMode::Dark,
            "en",
        );
        state.mode = EditorWorkspaceMode::Rec;
        state.rec_mic = true;
        state.rec_camera = true;
        state.rec_sources = vec![
            DisplaySourceOption {
                id: "screen:0:0".into(),
                source_type: "display".into(),
                label: "Display 1 · 1920×1080".into(),
                width: 1920,
                height: 1080,
                x: 0,
                y: 0,
                display_id: 1,
                is_primary: true,
            },
            DisplaySourceOption {
                id: "12345".into(),
                source_type: "window".into(),
                label: "Terminal · 1200×800".into(),
                width: 1200,
                height: 800,
                x: 100,
                y: 100,
                display_id: 0,
                is_primary: false,
            },
        ];

        // 1. Countdown toggle (`rec.countdown`) is present even with both Mic & Camera expanded!
        let rec_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let cd_ctrl = rec_lay
            .inspector_controls
            .iter()
            .find(|c| c.id == "rec.countdown")
            .expect("rec.countdown toggle must be present in RecStage");
        assert_eq!(cd_ctrl.value_label, "Off");
        assert!(!cd_ctrl.active);
        assert!(
            rec_lay.inspector_controls.iter().any(|c| c.id == "rec.folder.row"),
            "Recordings folder row must remain visible alongside Countdown when Mic+Cam expanded"
        );
        let hit_cd = hit_test_editor_ui(
            &state,
            &rec_lay,
            cd_ctrl.rect.x + cd_ctrl.rect.width * 0.5,
            cd_ctrl.rect.y + cd_ctrl.rect.height * 0.5,
        );
        assert_eq!(
            hit_cd,
            Some(UiControlHit::PanelControl(
                InspectorControlAction::RecToggleCountdown
            ))
        );
        state.apply_panel_action(InspectorControlAction::RecToggleCountdown);
        assert_eq!(state.rec_countdown_sec, 3);
        let rec_lay2 = compute_editor_layout(&state, 1440.0, 900.0);
        let cd_ctrl2 = rec_lay2
            .inspector_controls
            .iter()
            .find(|c| c.id == "rec.countdown")
            .unwrap();
        assert_eq!(cd_ctrl2.value_label, "3s");
        assert!(cd_ctrl2.active);

        // 2. UIA inspector pane in Rec mode carries rec_settings_card bounds (non-zero width!)
        let uia = build_uia_tree(&state, &rec_lay2);
        let insp = uia
            .children
            .iter()
            .find(|c| c.automation_id == "openscreen.inspector")
            .expect("inspector pane");
        assert!(insp.bounds.width >= 300.0);
        assert!(insp.children.iter().any(|c| c.automation_id == "ctrl.rec.countdown"));

        // 3. Clicking `rec_source_pill` opens `RecordSourcePicker`, and fixed tabs/refresh/cancel hit cleanly!
        let pill_hit = hit_test_editor_ui(
            &state,
            &rec_lay2,
            rec_lay2.rec_source_pill.x + 20.0,
            rec_lay2.rec_source_pill.y + 15.0,
        );
        assert_eq!(
            pill_hit,
            Some(UiControlHit::PanelControl(
                InspectorControlAction::OpenRecordSourcePicker
            ))
        );
        state.apply_panel_action(InspectorControlAction::OpenRecordSourcePicker);
        assert_eq!(state.dialog, ActiveDialog::RecordSourcePicker);
        let dlg_lay = compute_editor_layout(&state, 1440.0, 900.0);
        for (cid, expected) in [
            (
                "src.tab.windows",
                InspectorControlAction::SetRecordSourceModalTab("windows"),
            ),
            ("src.refresh", InspectorControlAction::RefreshRecordSources),
            ("src.cancel", InspectorControlAction::DialogCancel),
        ] {
            let ctrl = dlg_lay
                .dialog_controls
                .iter()
                .find(|c| c.id == cid)
                .unwrap_or_else(|| panic!("missing {cid}"));
            let h = hit_test_editor_ui(
                &state,
                &dlg_lay,
                ctrl.rect.x + ctrl.rect.width * 0.5,
                ctrl.rect.y + ctrl.rect.height * 0.5,
            );
            assert_eq!(
                h,
                Some(UiControlHit::PanelControl(expected)),
                "fixed control {cid} must remain clickable outside dialog_body_rect"
            );
        }

        // 4. HUD DeviceSettings also exposes `hud.pop.countdown`
        let mut hud = HudPilotState::bottom_centered(1920.0, 1080.0, false);
        hud.countdown_sec = 3;
        hud.open_popover = HudPopoverKind::DeviceSettings;
        hud.sync_popover_layout(&state.rec_sources, 0, &["Mic".into()], 0, &["Cam".into()], 0);
        let hcd = hud
            .popover_items
            .iter()
            .find(|it| it.id == "hud.pop.countdown")
            .expect("hud.pop.countdown chip");
        assert_eq!(hcd.action, HudPopoverAction::ToggleCountdown);
        assert!(hcd.active && hcd.label == "Countdown: 3s");
    }

    #[test]
    fn round12a_waves_1_2_3_audio_format_fill_clip_crud_copy_paste_duplicate_and_undo() {
        use crate::ui_model::{
            clip_delete_badge_rect, hit_test_editor_ui, ActiveDialog, CamLayoutPreset,
            FrameStyleKind, InspectorControlAction, TimelinePillKind, UiControlHit,
        };

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");

        // 1. Wave 1 (`A2-4`, `A2-5`): canonical `audioGainDb` + `recordingMuted` + linear gain math.
        // `SetOutputGain(150.0)` maps `150%` -> `+6.0 dB`.
        state.apply_panel_action(InspectorControlAction::SetOutputGain(150.0));
        assert!((state.output_gain_pct - 150.0).abs() < 1e-4);
        assert!((state.output_gain_linear() - 10.0_f32.powf(6.0 / 20.0)).abs() < 1e-3);
        assert_eq!(
            state
                .doc
                .legacy_editor
                .as_ref()
                .and_then(|v| v.get("audioGainDb"))
                .and_then(|v| v.as_f64()),
            Some(6.0)
        );
        state.apply_panel_action(InspectorControlAction::ToggleMuteRecording);
        assert!(state.mute_recording);
        assert_eq!(
            state
                .doc
                .legacy_editor
                .as_ref()
                .and_then(|v| v.get("recordingMuted"))
                .and_then(|v| v.as_bool()),
            Some(true)
        );
        // An old project that mutes its recording shows it in the Audio tab, until it is off.
        let old_mute = |state: &EditorPilotState| {
            compute_editor_layout(state, 1280.0, 800.0).inspector_controls.iter().any(|c| c.id == "aud.oldMute")
        };
        state.facet = InspectorFacet::Audio;
        assert!(old_mute(&state));
        state.apply_panel_action(InspectorControlAction::ToggleMuteRecording);
        assert!(!old_mute(&state));
        state.apply_panel_action(InspectorControlAction::ResetAudio);
        assert!(!state.mute_recording);
        assert!((state.output_gain_pct - 100.0).abs() < 1e-4);

        // 2. Wave 2 (`E-3`): `format_fill_available()` requires `FrameStyleKind::None` and non-block layout.
        state.apply_panel_action(InspectorControlAction::SetAspectRatio("9:16".into()));
        state.frame_style = FrameStyleKind::None;
        state.cam_layout_preset = CamLayoutPreset::PictureInPicture;
        assert!(state.format_fill_available(), "9:16 without frame or block layout allows format fill");
        state.frame_style = FrameStyleKind::Laptop;
        assert!(!state.format_fill_available(), "Laptop frame disables format fill");
        state.frame_style = FrameStyleKind::None;
        state.doc.assets[0].camera_track = Some(openscreen_core::document::AxcutCameraTrack {
            source_path: "cam.mp4".into(),
            offset_ms: 0,
            visible: true,
            width: Some(1280),
            height: Some(720),
            ..Default::default()
        });
        state.cam_layout_preset = CamLayoutPreset::DualFrame;
        assert!(!state.format_fill_available(), "DualFrame disables format fill");
        state.cam_layout_preset = CamLayoutPreset::VerticalStack;
        assert!(!state.format_fill_available(), "VerticalStack disables format fill");
        state.doc.assets[0].camera_track = None;
        state.cam_layout_preset = CamLayoutPreset::PictureInPicture;

        // 3. Wave 3 (`D-1`): Export dialog quality cards reflect shared `compute_export_dimensions` for 9:16.
        state.dialog = ActiveDialog::Export;
        let exp_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let card_1080 = exp_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.q.1080p")
            .expect("dlg.q.1080p card");
        assert_eq!(card_1080.value_label, "1080 × 1920 · Upscale");
        state.dialog = ActiveDialog::None;

        // 4. Wave 3 (`C-1`, `C-2`, `C-5`): Clip delete badge hit-test + DeleteSelectedRegion + Undo.
        let clip_id = state.doc.timeline.clips[0].id.clone();
        state.selected_id = Some(clip_id.clone());
        let lay = compute_editor_layout(&state, 1440.0, 900.0);
        let clip_pill = lay
            .pills
            .iter()
            .find(|p| p.kind == TimelinePillKind::Clip && p.id == clip_id)
            .expect("selected clip pill");
        assert!(clip_pill.selected);
        let del_badge = clip_delete_badge_rect(clip_pill.rect).expect("delete badge rect");
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &lay,
                del_badge.x + del_badge.width * 0.5,
                del_badge.y + del_badge.height * 0.5
            ),
            Some(UiControlHit::DeleteClip(clip_id.clone()))
        );

        let hist_before_noop = state.history.undo_labels().len();
        state.selected_id = Some("nonexistent_id".into());
        state.apply_panel_action(InspectorControlAction::DeleteSelectedRegion);
        assert_eq!(
            state.history.undo_labels().len(),
            hist_before_noop,
            "deleting a nonexistent selection must not push an empty undo snapshot"
        );

        state.selected_id = Some(clip_id.clone());
        state.apply_panel_action(InspectorControlAction::DeleteSelectedRegion);
        assert!(state.doc.timeline.clips.is_empty());
        assert!(!state.doc.assets.is_empty(), "deleting clip preserves source assets");
        assert!(state.undo().is_some(), "Undo restores deleted clip");
        assert_eq!(state.doc.timeline.clips.len(), 1);

        // 5. Wave 3 (`C-3`): Duplicate & Copy/Paste work for clips and regions (never delete!).
        state.selected_id = Some(clip_id.clone());
        assert!(state.duplicate_selected_region());
        assert_eq!(state.doc.timeline.clips.len(), 2, "Duplicate appends a second clip");
        assert!(state.copy_selected_region());
        assert!(state.paste_copied_region());
        assert_eq!(state.doc.timeline.clips.len(), 3, "Paste appends a third clip");
    }

    #[test]
    fn round12b_dropdowns_inspector_coupling_and_functional_gaps() {
        use crate::ui_model::{
            compute_editor_layout, hit_test_editor_ui, ActiveDialog, CamMaskShape, DropdownKind,
            DropdownOptionAction, EditorPilotState, EditorWorkspaceMode, HudPilotState,
            HudPopoverKind, InspectorControlAction, InspectorFacet, OpenDropdownState, RectF,
            TimelinePillKind, TranscriptSubtab, UiControlHit,
        };
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");

        // 1. Priority B (B-1..B-9): Reusable floating OpenDropdownState (open, scroll >8 rows, keyboard nav, hit-test priority #0).
        let mut lay = compute_editor_layout(&state, 1440.0, 900.0);
        // When TopBar locale button is visible, clicking it emits OpenLocaleDropdown (not CycleLocale) (B-7).
        lay.locale_btn = RectF { x: 920.0, y: 10.0, width: 44.0, height: 32.0 };
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &lay,
                lay.locale_btn.x + lay.locale_btn.width * 0.5,
                lay.locale_btn.y + lay.locale_btn.height * 0.5
            ),
            Some(UiControlHit::OpenLocaleDropdown)
        );
        state.toggle_dropdown_for_kind(DropdownKind::Locale, lay.locale_btn);
        {
            let dd = state.open_dropdown.as_mut().expect("Locale dropdown open");
            assert_eq!(dd.items.len(), 18, "all 18 locales listed in dropdown");
            assert!(dd.max_scroll() > 0.0, "18 rows > 8 visible rows must scroll");
            dd.scroll_by(120.0);
            assert!(dd.scroll_y > 0.0 && dd.scroll_y <= dd.max_scroll());
            dd.scroll_by(-9999.0);
            assert_eq!(dd.scroll_y, 0.0);
            dd.hovered_idx = Some(0);
            dd.move_selection(1);
            assert_eq!(dd.hovered_idx, Some(1));
            dd.move_selection(-1);
            assert_eq!(dd.hovered_idx, Some(0));
            assert!(matches!(
                dd.active_action(),
                Some(DropdownOptionAction::SelectLocale(_))
            ));
        }
        // Hit-test Priority #0: clicking row 0 returns DropdownOption(0), clicking outside returns DismissDropdown.
        let panel = state
            .open_dropdown
            .as_ref()
            .unwrap()
            .panel_rect(lay.width, lay.height);
        let row0 = state.open_dropdown.as_ref().unwrap().row_rect(panel, 0);
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &lay,
                row0.x + row0.width * 0.5,
                row0.y + row0.height * 0.5
            ),
            Some(UiControlHit::DropdownOption(0))
        );
        assert_eq!(
            hit_test_editor_ui(&state, &lay, 5.0, lay.height - 5.0),
            Some(UiControlHit::DismissDropdown)
        );
        state.open_dropdown = None;

        // Verify all formerly cycling selectors emit OpenDropdown(...) instead of Cycle* (B-1..B-6, B-8).
        state.rec_mic = true;
        state.rec_camera = true;
        state.rec_mic_devices = vec!["Mic A".into(), "Mic B".into()];
        state.rec_cam_devices = vec!["Cam A".into(), "Cam B".into()];
        state.mode = EditorWorkspaceMode::Rec;
        state.recordings_dir_override = Some(std::path::PathBuf::from("D:\\Recs"));
        let rec_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(rec_lay
            .inspector_controls
            .iter()
            .any(|c| c.action == InspectorControlAction::OpenDropdown(DropdownKind::RecMicDevice)));
        assert!(rec_lay
            .inspector_controls
            .iter()
            .any(|c| c.action == InspectorControlAction::OpenDropdown(DropdownKind::RecCamDevice)));
        // B-10: sibling Reset folder button is present when recordings_dir_override is set.
        assert!(rec_lay
            .inspector_controls
            .iter()
            .any(|c| c.id == "rec.folder.reset" && c.action == InspectorControlAction::RecResetFolder));

        // B-9: Media Stage Transcript Language dropdown & Regenerate button exist while preserving 141px cards.
        state.mode = EditorWorkspaceMode::Media;
        let media_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(media_lay.media_stt_lang_btn.width > 40.0);
        assert!(media_lay.media_regen_btn.width > 60.0);
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &media_lay,
                media_lay.media_stt_lang_btn.x + 10.0,
                media_lay.media_stt_lang_btn.y + 10.0
            ),
            Some(UiControlHit::MediaTranscriptLangDropdown)
        );
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &media_lay,
                media_lay.media_regen_btn.x + 10.0,
                media_lay.media_regen_btn.y + 10.0
            ),
            Some(UiControlHit::MediaRegenerateTranscript)
        );
        state.mode = EditorWorkspaceMode::Edit;

        // B-3, B-4: Round 16 removes duplicate TTS from Audio tab; Voice & Lip-Sync settings + Captions emit OpenDropdown.
        state.facet = InspectorFacet::Audio;
        state.audio_tts_expanded = true;
        let aud_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            !aud_lay
                .inspector_controls
                .iter()
                .any(|c| c.id.starts_with("aud.tts.")
                    || c.action == InspectorControlAction::OpenDropdown(DropdownKind::TtsProvider)),
            "Round 16 removes duplicate AI Speech (TTS) controls from InspectorFacet::Audio"
        );
        state.facet = InspectorFacet::Transcript;
        state.transcript_subtab = TranscriptSubtab::Captions;
        state.captions_enabled = true;
        let cap_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(cap_lay
            .inspector_controls
            .iter()
            .any(|c| c.action == InspectorControlAction::OpenDropdown(DropdownKind::CaptionTargetLang)));

        // B-6, B-8: Settings Voice & Lip-Sync, Whisper Model, LLM Model List & Reasoning Effort emit OpenDropdown.
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = crate::ui_model::SettingsTab::VoiceLipSync;
        let voice_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(voice_lay.dialog_controls.iter().any(|c| {
            c.action == InspectorControlAction::OpenDropdown(DropdownKind::SettingsFalVoiceModel)
        }));
        assert!(voice_lay.dialog_controls.iter().any(|c| {
            c.action == InspectorControlAction::OpenDropdown(DropdownKind::SettingsFalVideoModel)
        }));
        state.settings_tab = crate::ui_model::SettingsTab::AudioStt;
        let stt_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(stt_lay
            .dialog_controls
            .iter()
            .any(|c| c.action == InspectorControlAction::OpenDropdown(DropdownKind::WhisperModel)));
        state.settings_tab = crate::ui_model::SettingsTab::Llm;
        let acp_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(acp_lay
            .dialog_controls
            .iter()
            .any(|c| c.action == InspectorControlAction::AcpConnect));
        assert!(acp_lay
            .dialog_controls
            .iter()
            .any(|c| c.action == InspectorControlAction::AcpRecheckHarnesses));
        state.dialog = ActiveDialog::None;

        // 2. B-11: HUD DeviceSettings renders 6 mics and 5 cams without `.take(4)` cap and scrolls.
        let mut hud = HudPilotState::bottom_centered(1920.0, 1080.0, false);
        hud.open_popover = HudPopoverKind::DeviceSettings;
        let six_mics: Vec<String> = (1..=6).map(|i| format!("Microphone {i}")).collect();
        let five_cams: Vec<String> = (1..=5).map(|i| format!("Webcam {i}")).collect();
        hud.sync_popover_layout(&[], 0, &six_mics, 0, &five_cams, 0);
        let mic_count_top = hud
            .popover_items
            .iter()
            .filter(|it| it.id.starts_with("hud.pop.mic."))
            .count();
        assert_eq!(mic_count_top, 6, "all 6 microphones must be rendered (no .take(4) cap)");
        hud.popover_scroll_y = 220.0;
        hud.sync_popover_layout(&[], 0, &six_mics, 0, &five_cams, 4);
        assert!(
            hud.popover_items.iter().any(|it| it.id == "hud.pop.cam.4"),
            "scrolling HUD DeviceSettings exposes the 5th camera (`hud.pop.cam.4`)"
        );

        // 3. Priority E (E-5..E-10): Inspector-to-Scene coupling parity.
        // E-5: ApplyStudioPreset writes "frame" and "shadowIntensity".
        state.apply_panel_action(InspectorControlAction::ApplyStudioPreset(1));
        let leg = state.doc.legacy_editor.as_ref().unwrap();
        assert!(leg.get("frame").is_some(), "E-5: ApplyStudioPreset must write legacyEditor.frame");
        assert!(
            leg.get("shadowIntensity").is_some(),
            "E-5: ApplyStudioPreset must write legacyEditor.shadowIntensity"
        );

        // E-6: Cursor size defaults to 180.0 (3.60x), allows down to 25.0 (0.50x, #1847),
        // and ResetCursorSize writes 3.6.
        let fresh = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        assert!((fresh.cursor_size_pct - 180.0).abs() < 1e-4, "E-6 default cursor_size_pct=180.0");
        assert!(
            !fresh.auto_transcribe_import,
            "#1733: auto_transcribe_import must default to false (opt-in STT download)"
        );
        state.apply_panel_action(InspectorControlAction::SetCursorSize(25.0));
        assert!((state.cursor_size_pct - 25.0).abs() < 1e-4, "#1847 min cursor size 0.50x");
        assert!(
            (state.doc.legacy_editor.as_ref().unwrap()["cursorSize"].as_f64().unwrap() - 0.5).abs()
                < 1e-4
        );
        state.apply_panel_action(InspectorControlAction::SetCursorSize(10.0));
        assert!((state.cursor_size_pct - 25.0).abs() < 1e-4, "#1847 clamp below 0.50x");
        state.facet = InspectorFacet::Cursor;
        let cur_layout = compute_editor_layout(&state, 1280.0, 800.0);
        let cur_slider = cur_layout
            .inspector_controls
            .iter()
            .find(|c| c.id == "cur.size")
            .expect("cur.size slider");
        assert_eq!(cur_slider.value_label, "0.50×");
        assert!(cur_slider.slider_frac.abs() < 1e-4);
        assert_eq!(
            crate::ui_model::slider_value_from_x(
                cur_slider.rect,
                cur_slider.rect.x,
                &InspectorControlAction::SetCursorSize(180.0)
            ),
            Some(InspectorControlAction::SetCursorSize(25.0))
        );
        assert_eq!(
            crate::ui_model::slider_value_from_x(
                cur_slider.rect,
                cur_slider.rect.x + cur_slider.rect.width,
                &InspectorControlAction::SetCursorSize(180.0)
            ),
            Some(InspectorControlAction::SetCursorSize(300.0))
        );
        state.apply_panel_action(InspectorControlAction::SetCursorSize(250.0));
        state.apply_panel_action(InspectorControlAction::ResetCursorSize);
        assert!((state.cursor_size_pct - 180.0).abs() < 1e-4);
        assert!(
            (state.doc.legacy_editor.as_ref().unwrap()["cursorSize"].as_f64().unwrap() - 3.6).abs()
                < 1e-4
        );

        // E-7: ToggleClickBounce writes 1.0 when enabled (matching v2.5.0).
        state.cursor_click_bounce = false;
        state.apply_panel_action(InspectorControlAction::ToggleClickBounce);
        assert!(state.cursor_click_bounce);
        assert!(
            (state.doc.legacy_editor.as_ref().unwrap()["cursorClickBounce"]
                .as_f64()
                .unwrap()
                - 1.0)
                .abs()
                < 1e-6
        );

        // E-8: sync_cached_fields_from_doc defaults cursorAutoHide to false when absent.
        state.cursor_auto_hide = true;
        if let Some(obj) = state
            .doc
            .legacy_editor
            .as_mut()
            .and_then(|v| v.as_object_mut())
        {
            obj.remove("cursorAutoHide");
        }
        state.sync_cached_fields_from_doc();
        assert!(!state.cursor_auto_hide, "E-8: cursorAutoHide fallback must be false");

        // E-9: ToggleVoiceEnhance persists "voiceEnhance" and syncs into SceneAudio.
        assert!(!state.voice_enhance_enabled);
        state.apply_panel_action(InspectorControlAction::ToggleVoiceEnhance);
        assert!(state.voice_enhance_enabled);
        assert_eq!(
            state.doc.legacy_editor.as_ref().unwrap()["voiceEnhance"].as_bool(),
            Some(true)
        );
        let sc = openscreen_core::scene::build_scene_description(
            &state.doc,
            openscreen_core::scene::SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(60.0),
            },
        );
        assert!(sc.audio.voice_enhance);

        // E-9b: ToggleEchoCancellation persists "echoCancellation" and syncs into SceneAudio.
        assert!(!state.echo_cancellation_enabled);
        state.apply_panel_action(InspectorControlAction::ToggleEchoCancellation);
        assert!(state.echo_cancellation_enabled);
        assert_eq!(
            state.doc.legacy_editor.as_ref().unwrap()["echoCancellation"].as_bool(),
            Some(true)
        );
        let sc_aec = openscreen_core::scene::build_scene_description(
            &state.doc,
            openscreen_core::scene::SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(60.0),
            },
        );
        assert!(sc_aec.audio.echo_cancellation);

        // Issue #1868 & #1853: ToggleMixToMono + SetLoudnessPreset persist and sync into SceneAudio.
        assert!(!state.mix_to_mono);
        assert_eq!(
            state.loudness_preset,
            openscreen_core::document::LoudnessPreset::Podcast
        );
        state.apply_panel_action(InspectorControlAction::ToggleMixToMono);
        state.apply_panel_action(InspectorControlAction::SetLoudnessPreset(
            openscreen_core::document::LoudnessPreset::YouTube,
        ));
        assert!(state.mix_to_mono);
        assert_eq!(
            state.loudness_preset,
            openscreen_core::document::LoudnessPreset::YouTube
        );
        assert_eq!(
            state.doc.legacy_editor.as_ref().unwrap()["mixToMono"].as_bool(),
            Some(true)
        );
        assert_eq!(
            state.doc.legacy_editor.as_ref().unwrap()["loudnessPreset"].as_str(),
            Some("youtube")
        );
        assert_eq!(
            state.doc.legacy_editor.as_ref().unwrap()["loudnessTargetLufs"].as_f64(),
            Some(-14.0)
        );
        let sc_audio = openscreen_core::scene::build_scene_description(
            &state.doc,
            openscreen_core::scene::SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(60.0),
            },
        );
        assert!(sc_audio.audio.mix_to_mono);
        assert_eq!(
            sc_audio.audio.loudness_preset,
            openscreen_core::document::LoudnessPreset::YouTube
        );
        assert_eq!(sc_audio.audio.loudness_target_lufs, Some(-14.0));
        state.apply_panel_action(InspectorControlAction::SetLoudnessPreset(
            openscreen_core::document::LoudnessPreset::Off,
        ));
        assert_eq!(
            state.doc.loudness_target_lufs(),
            None,
            "Off preset must clear loudness_target_lufs"
        );
        state.apply_panel_action(InspectorControlAction::ToggleMixToMono);
        state.apply_panel_action(InspectorControlAction::SetLoudnessPreset(
            openscreen_core::document::LoudnessPreset::Podcast,
        ));

        // E-10: SetCamShape preserves user-customized roundness.
        state.apply_panel_action(InspectorControlAction::SetCamRoundness(42.0));
        state.apply_panel_action(InspectorControlAction::SetCamShape(CamMaskShape::Square));
        assert!(
            (state.cam_roundness_pct - 42.0).abs() < 1e-4,
            "E-10: SetCamShape must preserve user-customized roundness"
        );

        // 4. D-5: active_clip_for_edit resolves Clip #2 when playhead is inside Clip #2.
        state.selected_id = Some(state.doc.timeline.clips[0].id.clone());
        assert!(state.duplicate_selected_region());
        assert_eq!(state.doc.timeline.clips.len(), 2);
        let c2_id = state.doc.timeline.clips[1].id.clone();
        let c2_mid = (state.doc.timeline.clips[1].timeline_start_sec
            + state.doc.timeline.clips[1].timeline_end_sec)
            * 0.5;
        state.selected_id = None;
        state.timeline_sec = c2_mid;
        assert_eq!(
            state.active_clip_for_edit().map(|c| c.id.as_str()),
            Some(c2_id.as_str()),
            "D-5: active_clip_for_edit must resolve clip at playhead"
        );

        // 5. D-12: Context menus open cleanly for timeline pills and Media cards.
        state.open_timeline_context_menu(c2_id.clone(), TimelinePillKind::Clip, 240.0, 620.0);
        let ctx_dd = state.open_dropdown.as_ref().expect("timeline context menu");
        assert_eq!(ctx_dd.kind, DropdownKind::TimelineContext);
        assert!(ctx_dd
            .items
            .iter()
            .any(|it| it.action == DropdownOptionAction::ContextDeleteItem(c2_id.clone())));
        assert!(ctx_dd
            .items
            .iter()
            .any(|it| it.action == DropdownOptionAction::ContextSplitClipAtPlayhead(c2_id.clone())));

        let a_id = state.doc.assets[0].id.clone();
        state.open_media_card_context_menu(a_id.clone(), 180.0, 220.0);
        let m_dd = state.open_dropdown.as_ref().expect("media card context menu");
        assert_eq!(m_dd.kind, DropdownKind::MediaCardContext);
        assert!(m_dd
            .items
            .iter()
            .any(|it| it.action == DropdownOptionAction::ContextAddMediaToTimeline(a_id.clone())));
        assert!(m_dd
            .items
            .iter()
            .any(|it| it.action == DropdownOptionAction::ContextRevealInExplorer(a_id.clone())));

        // 6. Verify OpenDropdownState clamps cleanly to viewport edges.
        let edge_dd = OpenDropdownState {
            kind: DropdownKind::Locale,
            anchor: RectF { x: 1400.0, y: 880.0, width: 60.0, height: 28.0 },
            items: m_dd.items.clone(),
            scroll_y: 0.0,
            hovered_idx: Some(0),
            min_width: 210.0,
        };
        let clamped = edge_dd.panel_rect(1440.0, 900.0);
        assert!(clamped.x + clamped.width <= 1440.0 - 11.0);
        assert!(clamped.y >= 12.0 && clamped.y + clamped.height <= 900.0 - 11.0);
    }

    #[cfg(windows)]
    #[test]
    fn round12_5_portrait_9_16_and_small_window_never_panic_on_render_or_layout() {
        use crate::ui_model::{
            safe_clamp_pos, safe_clamp_size, ActiveDialog, DropdownKind, EditorPilotState,
            FrameStyleKind, InspectorControlAction, InspectorFacet, RectF,
        };

        // Unit sanity for panic-free clamp helpers (inverted bounds & NaN)
        assert_eq!(safe_clamp_size(28.0, 56.0, 55.14), 55.14);
        assert_eq!(safe_clamp_size(28.0, 120.0, -4.0), 1.0);
        assert_eq!(safe_clamp_size(f32::NAN, 56.0, 55.14), 55.14);
        assert_eq!(safe_clamp_pos(100.0, 8.0, -20.0), 8.0);
        assert_eq!(safe_clamp_pos(f32::NAN, 8.0, 400.0), 8.0);

        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new()
            .expect("D3D11 + D2D + DirectWrite init failed");
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.apply_panel_action(InspectorControlAction::SetAspectRatio("9:16".into()));
        state.apply_panel_action(InspectorControlAction::SetPadding(50.0));
        state.cam_pip_enabled = true;
        state.captions_enabled = true;
        state.caption_settings.enabled = true;
        state.timeline_sec = 2.0;
        state.selected_id = state.doc.zoom_ranges.first().map(|z| z.id.clone());

        // Render 9:16 portrait fallback card (win_rect.width ~114px!) + annotations + captions + webcam PiP
        // across normal (1440x900), compact (640x480), and extreme tiny (320x240) windows without panicking.
        for &(w, h) in &[(1440u32, 900u32), (640, 480), (320, 240)] {
            let (px, lay) = pipeline
                .render_to_bgra_pixels(w, h, 96.0, &state)
                .expect("9:16 portrait render must not panic or fail");
            assert_eq!(px.len(), (w * h * 4) as usize);
            assert!(lay.viewport.width > 0.0 && lay.viewport.height > 0.0);
        }

        // Also stress-render 9:16 with Laptop/Phone frame, open dropdown, AppMenu, Presets, Transcript & EditClip!
        state.apply_panel_action(InspectorControlAction::SetFrameStyle(FrameStyleKind::Phone));
        state.facet = InspectorFacet::Transcript;
        state.toggle_dropdown_for_kind(
            DropdownKind::Locale,
            RectF { x: 10.0, y: 10.0, width: 40.0, height: 28.0 },
        );
        let _ = pipeline
            .render_to_bgra_pixels(640, 480, 96.0, &state)
            .expect("9:16 Phone + dropdown render");
        state.open_dropdown = None;
        state.app_menu_open = true;
        state.presets_menu_open = true;
        let _ = pipeline
            .render_to_bgra_pixels(320, 240, 96.0, &state)
            .expect("320x240 menus render");
        state.app_menu_open = false;
        state.presets_menu_open = false;
        state.open_edit_clip(None);
        assert_eq!(state.dialog, ActiveDialog::EditClip);
        let _ = pipeline
            .render_to_bgra_pixels(640, 480, 96.0, &state)
            .expect("640x480 EditClip dialog render");
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn round13a_stt_export_lifecycle_voiceover_tts_separation_and_audio_track_pane() {
        use crate::ui_model::{
            compute_editor_layout, hit_test_editor_ui, ActiveDialog, DropdownKind,
            EditorPilotState, ExportPhase, InspectorControlAction, InspectorFacet, RectF,
            TimelinePillKind, UiControlHit,
        };
        use openscreen_core::document::{AudioTrackKind, AxcutAudioTrack, RegionOrigin};
        use openscreen_core::export::GifSizePreset;

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");

        // 1. Wave 0: all 101 Whisper languages exposed in MediaTranscriptLang dropdown (`STT-8`)
        state.toggle_dropdown_for_kind(
            DropdownKind::MediaTranscriptLang,
            RectF { x: 100.0, y: 100.0, width: 140.0, height: 32.0 },
        );
        assert_eq!(
            state.open_dropdown.as_ref().unwrap().items.len(),
            openscreen_core::stt::WHISPER_LANGUAGES.len(),
            "MediaTranscriptLang dropdown must include Auto + all Whisper languages"
        );
        state.open_dropdown = None;

        // 2. Wave 1: Export Dialog stays open across Idle -> Rendering (blocks backdrop/format) -> Done + Star Callout (`EXP-1..EXP-8`)
        state.dialog = ActiveDialog::Export;
        state.export_phase = ExportPhase::Rendering;
        state.export_current_frame = 120;
        state.export_total_frames = 360;
        state.export_elapsed_sec = 2.5;
        let lay_busy = compute_editor_layout(&state, 1440.0, 900.0);
        // Backdrop click outside dialog must NOT close while busy!
        assert_eq!(hit_test_editor_ui(&state, &lay_busy, 5.0, 5.0), None);
        // Format switching must be locked while busy!
        state.apply_panel_action(InspectorControlAction::DialogSelectFormat("gif"));
        assert_eq!(state.export_format, "mp4");
        // Cancel dialog must be ignored while busy!
        state.apply_panel_action(InspectorControlAction::DialogCancel);
        assert_eq!(state.dialog, ActiveDialog::Export);

        // Transition to Done on first export -> Star callout visible (`EXP-8`)
        state.export_phase = ExportPhase::Idle;
        state.apply_panel_action(InspectorControlAction::DialogConfirmExport);
        assert_eq!(state.dialog, ActiveDialog::Export, "Export modal must stay open in Done state");
        assert_eq!(state.export_phase, ExportPhase::Done);
        assert_eq!(state.successful_exports, 1);
        assert!(state.export_star_prompt_visible);
        let lay_done = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_done.dialog_controls.iter().any(|c| c.id == "dlg.exportReveal"));
        assert!(lay_done.dialog_controls.iter().any(|c| c.id == "dlg.exportOpen"));
        assert!(lay_done.dialog_controls.iter().any(|c| c.id == "dlg.exportStar"));
        state.apply_panel_action(InspectorControlAction::DismissExportStarPrompt);
        assert!(!state.export_star_prompt_visible && state.star_prompt_dismissed);

        // GIF mode 2x2 non-upscaling sizes & Loop toggle (`EXP-6`)
        state.apply_panel_action(InspectorControlAction::DialogSelectFormat("gif"));
        state.apply_panel_action(InspectorControlAction::SetExportGifSize(GifSizePreset::Large));
        state.apply_panel_action(InspectorControlAction::ToggleExportGifLoop);
        assert!(!state.export_gif_loop);
        let lay_gif = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_gif.dialog_controls.iter().any(|c| c.id == "dlg.gifSize.original"));
        assert!(lay_gif.dialog_controls.iter().any(|c| c.id == "dlg.gifSize.large"));
        assert!(lay_gif.dialog_controls.iter().any(|c| c.id == "dlg.gifLoop"));

        // Close Export modal resets cleanly
        state.apply_panel_action(InspectorControlAction::CloseExportModal);
        assert_eq!(state.dialog, ActiveDialog::None);
        assert_eq!(state.export_phase, ExportPhase::Idle);

        // 3. Round 16 (`#295`): AudioPane has ZERO duplicate AI Speech (TTS) controls;
        //    only Recording Audio + Studio AI Voice Enhance (+ AudioTrackPane on track selection).
        state.selected_id = None;
        state.facet = InspectorFacet::Audio;
        state.audio_tts_expanded = true;
        let lay_aud = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            lay_aud.inspector_controls.iter().any(|c| c.id == "aud.enhance"),
            "AudioPane must keep Studio AI Voice Enhance"
        );
        assert!(
            !lay_aud.inspector_controls.iter().any(|c| c.id.starts_with("aud.tts.")),
            "Round 16: AudioPane must have 0 aud.tts.* duplicate TTS controls"
        );
        assert!(
            !lay_aud.inspector_controls.iter().any(|c| c.id == "aud.vo.rec"),
            "Mic Record voiceover button must NOT live inside AudioPane"
        );

        // 4. Wave 1B: AudioTrackPane & Multi-row audio pill stacking (`AUD-2`, `AUD-4`)
        state.doc.audio_tracks.push(AxcutAudioTrack {
            id: "aud_track_1".into(),
            track_id: Some("aud_track_1".into()),
            start_ms: 0.0,
            end_ms: 4000.0,
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            asset_id: "a_music".into(),
            kind: AudioTrackKind::Music,
            duration_sec: 4.0,
            offset_ms: 0,
            gain_db: -18.0,
            loop_enabled: false,
            loop_start_sec: None,
            fade_in_ms: 1000,
            fade_out_ms: 1000,
            end_overflow_ms: None,
            muted: false,
            label: "BGM.mp3".into(),
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
        });
        state.doc.audio_tracks.push(AxcutAudioTrack {
            id: "vo_track_1".into(),
            track_id: Some("vo_track_1".into()),
            start_ms: 500.0,
            end_ms: 3500.0,
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(3.0),
            asset_id: "a_vo".into(),
            kind: AudioTrackKind::Voiceover,
            duration_sec: 3.0,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            loop_start_sec: None,
            fade_in_ms: 0,
            fade_out_ms: 0,
            end_overflow_ms: None,
            muted: false,
            label: "Mic voiceover".into(),
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
        });
        let audio_layout = compute_editor_layout(&state, 1440.0, 900.0);
        let original = audio_layout.inspector_controls.iter()
            .find(|c| c.id == "aud.take.vo_track_1").unwrap();
        state.apply_panel_action(original.action.clone());
        assert_eq!(state.selected_id.as_deref(), Some("vo_track_1"));
        assert_eq!(audio_layout.pills.iter().filter(|p| p.kind == TimelinePillKind::Audio).count(), 1);
        let mut effect = state.doc.audio_tracks[0].clone();
        effect.id = "aud_track_2".into();
        effect.track_id = Some(effect.id.clone());
        state.doc.audio_tracks.push(effect);
        state.selected_id = Some("aud_track_1".into());
        let lay_track = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_track.inspector_controls.iter().any(|c| c.id == "sel.aud.gain"));
        assert!(lay_track.inspector_controls.iter().any(|c| c.id == "sel.aud.fadeIn"));
        assert!(lay_track.inspector_controls.iter().any(|c| c.id == "sel.aud.fadeOut"));
        assert!(lay_track.inspector_controls.iter().any(|c| c.id == "sel.aud.mute"));
        assert!(lay_track.inspector_controls.iter().any(|c| c.id == "sel.aud.loop"));
        // Overlapping audio pills must stack on distinct vertical rows!
        let aud_pills: Vec<_> = lay_track
            .pills
            .iter()
            .filter(|p| p.kind == TimelinePillKind::Audio)
            .collect();
        assert_eq!(aud_pills.len(), 2);
        assert!(
            (aud_pills[0].rect.y - aud_pills[1].rect.y).abs() > 10.0,
            "overlapping audio tracks must stack on distinct rows: {:?} vs {:?}",
            aud_pills[0].rect,
            aud_pills[1].rect
        );
        // AudioTrackPane actions: Gain, Fade, Mute, Loop (auto-extends to timeline end!), Reset
        state.apply_panel_action(InspectorControlAction::SetAudioTrackGainDb(4.0));
        state.apply_panel_action(InspectorControlAction::SetAudioTrackFadeInMs(2000));
        state.apply_panel_action(InspectorControlAction::ToggleAudioTrackMute);
        state.apply_panel_action(InspectorControlAction::ToggleAudioTrackLoop);
        {
            let tr = state.doc.audio_tracks.iter().find(|t| t.id == "aud_track_1").unwrap();
            assert!((tr.gain_db - 4.0).abs() < 0.01);
            assert_eq!(tr.fade_in_ms, 2000);
            assert!(tr.muted);
            assert!(tr.loop_enabled);
            assert!(tr.end_ms > 4000.0, "Loop must auto-extend end_ms to program end");
        }
        state.apply_panel_action(InspectorControlAction::ResetSelectedAudioTrack);
        {
            let tr = state.doc.audio_tracks.iter().find(|t| t.id == "aud_track_1").unwrap();
            assert!((tr.gain_db - (-18.0)).abs() < 0.01, "Music reset must restore -18 dB");
            assert_eq!(tr.fade_in_ms, 1000);
            assert_eq!(tr.fade_out_ms, 1000);
            assert!(!tr.muted && !tr.loop_enabled);
        }

        // Imported music and sound effects leave the transport accessible.
        let lay_vo2 = compute_editor_layout(&state, 1440.0, 900.0);
        let play_cx = lay_vo2.transport_play_btn.x + lay_vo2.transport_play_btn.width * 0.5;
        let play_cy = lay_vo2.transport_play_btn.y + lay_vo2.transport_play_btn.height * 0.5;
        assert_eq!(
            hit_test_editor_ui(&state, &lay_vo2, play_cx, play_cy),
            Some(UiControlHit::PlayPause)
        );

        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new()
            .expect("D3D11 + D2D + DirectWrite init failed");
        let _ = pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Multi-row imports and audio inspector render");
        state.dialog = ActiveDialog::Export;
        state.export_phase = ExportPhase::Done;
        state.export_star_prompt_visible = true;
        let _ = pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Export Done + First-Export Star Callout render");
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn round13b_wave2_and_wave3_edit_clip_ripple_cursor_sfx_gating_and_dialogs() {
        use crate::audio_wasapi::SharedAudioMixerState;
        use crate::ui_model::{
            turn_crop_region, ActiveDialog, EditorWorkspaceMode, HudPilotState, HudPopoverAction,
            HudPopoverKind, InspectorControlAction, InspectorFacet, PendingUnsavedAction,
            TimelineToolKind,
        };
        use openscreen_core::commands::DocumentCommand;
        use openscreen_core::document::{AnnotationType, AxcutClip, RegionOrigin};

        // 1. `F6-1` & `F6-2`: EditClip ripple recomputes subsequent clip timeline bounds,
        // clamps clip-anchored zooms, and `turn_crop_region` transforms crop coords on rotation.
        let rotated = turn_crop_region(0.1, 0.2, 0.4, 0.3, 0, 90);
        assert!((rotated[0] - 0.5).abs() < 1e-4, "expected x=0.5, got {}", rotated[0]);
        assert!((rotated[1] - 0.1).abs() < 1e-4, "expected y=0.1, got {}", rotated[1]);
        assert!((rotated[2] - 0.3).abs() < 1e-4, "expected w=0.3, got {}", rotated[2]);
        assert!((rotated[3] - 0.4).abs() < 1e-4, "expected h=0.4, got {}", rotated[3]);

        let mut doc = pilot_sample_doc();
        doc.timeline.clips[0].source_start_sec = 0.0;
        doc.timeline.clips[0].source_end_sec = Some(10.0);
        doc.timeline.clips[0].timeline_start_sec = 0.0;
        doc.timeline.clips[0].timeline_end_sec = 10.0;
        doc.timeline.clips.push(AxcutClip {
            id: "clip_2".into(),
            asset_id: "asset_1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(6.0),
            timeline_start_sec: 10.0,
            timeline_end_sec: 16.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Clip 2".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.zoom_ranges.clear();
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        state
            .apply_command(DocumentCommand::AddZoomRegion {
                start_ms: 5000.0,
                end_ms: 9500.0,
                depth: 2,
                cx: 0.5,
                cy: 0.5,
                clip_id: Some("clip_1".into()),
            })
            .unwrap();
        state.open_edit_clip(Some("clip_1"));
        state.apply_panel_action(InspectorControlAction::EditClipSetEnd(7.0));
        state.apply_panel_action(InspectorControlAction::EditClipApply);
        assert!((state.doc.timeline.clips[0].timeline_end_sec - 7.0).abs() < 1e-4);
        assert!((state.doc.timeline.clips[1].timeline_start_sec - 7.0).abs() < 1e-4);
        assert!((state.doc.timeline.clips[1].timeline_end_sec - 13.0).abs() < 1e-4);
        assert!(
            state.doc.zoom_ranges[0].end_ms <= 7000.5,
            "clip-1 anchored zoom must clamp to new clip end 7000ms, got {}",
            state.doc.zoom_ranges[0].end_ms
        );

        // 2. `CHK-6`: ClearTimeline is hidden when 0 regions exist and shown when regions exist;
        // Auto-Enhance popover exposes Zooms + Smart Cuts.
        state.doc.zoom_ranges.clear();
        state.doc.timeline.trim_ranges.clear();
        state.doc.timeline.speed_ranges.clear();
        state.doc.annotations.clear();
        state.doc.layout_regions = None;
        let lay_empty = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            !lay_empty
                .timeline_tools
                .iter()
                .any(|(k, _)| *k == TimelineToolKind::ClearTimeline),
            "ClearTimeline must be hidden when no clearable regions exist"
        );
        state
            .apply_command(DocumentCommand::AddAnnotation {
                kind: AnnotationType::Text,
                start_ms: 1000.0,
                end_ms: 2500.0,
                content: "Hi".into(),
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 10.0,
            })
            .unwrap();
        state.auto_enhance_popover_open = true;
        let lay_nonempty = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_nonempty
            .timeline_tools
            .iter()
            .any(|(k, _)| *k == TimelineToolKind::ClearTimeline));
        assert!(lay_nonempty.auto_enhance_popover_panel.is_some());
        assert!(lay_nonempty
            .auto_enhance_popover_controls
            .iter()
            .any(|c| c.action == InspectorControlAction::AutoEnhanceZooms));
        assert!(lay_nonempty
            .auto_enhance_popover_controls
            .iter()
            .any(|c| c.action == InspectorControlAction::AutoEnhanceSmartCuts));

        // With the chat open, the menu lies over the composer and must keep its clicks.
        state.chat_open = true;
        let over_chat = compute_editor_layout(&state, 1440.0, 900.0);
        let under = over_chat.chat_input_rect;
        let ctrl = over_chat.auto_enhance_popover_controls.iter().map(|c| c.rect);
        let (x, y) = ctrl
            .map(|r| (r.x + 12.0, r.y + r.height * 0.5))
            .find(|(x, y)| under.contains(*x, *y))
            .expect("menu overlaps the composer");
        assert!(crate::ui_model::find_editable_text_box_at(&state, &over_chat, x, y).is_none());
        state.auto_enhance_popover_open = false;
        assert!(crate::ui_model::find_editable_text_box_at(
            &state,
            &compute_editor_layout(&state, 1440.0, 900.0),
            x,
            y
        )
        .is_some());
        state.chat_open = false;

        // 3. `CHK-3`: Cursor Mouse clicks toggle + conditional volume slider + preview click SFX mixing
        state.facet = InspectorFacet::Cursor;
        state.selected_id = None;
        state.cursor_visible = false;
        let lay_cur_off = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!lay_cur_off.inspector_controls.iter().any(|c| c.id == "cur.clickSound"));
        state.cursor_visible = true;
        state.cursor_click_sound = false;
        let lay_cur_on = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_cur_on.inspector_controls.iter().any(|c| c.id == "cur.clickSound"));
        assert!(!lay_cur_on.inspector_controls.iter().any(|c| c.id == "cur.clickVol"));
        state.apply_panel_action(InspectorControlAction::ToggleCursorClickSound);
        state.apply_panel_action(InspectorControlAction::SetCursorClickVolumeDb(-9.0));
        let lay_cur_sfx = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_cur_sfx.inspector_controls.iter().any(|c| c.id == "cur.clickVol"));
        let legacy_obj = state.doc.legacy_editor.as_ref().and_then(|v| v.as_object()).unwrap();
        assert_eq!(legacy_obj.get("cursorClickSound").and_then(|v| v.as_bool()), Some(true));

        let tmp_dir = std::env::temp_dir().join(format!(
            "openscreen_click_sfx_{}",
            openscreen_core::store::next_unique_id("t")
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let fake_vid = tmp_dir.join("take.mp4");
        let _ = std::fs::write(&fake_vid, b"");
        let cursor_json = format!("{}.cursor.json", fake_vid.display());
        let _ = std::fs::write(
            &cursor_json,
            r#"{"samples":[{"timeMs":50,"x":100,"y":100,"interactionType":"click"},{"timeMs":120,"x":100,"y":100,"interactionType":"mouseup"}]}"#,
        );
        let mut sfx_doc = pilot_sample_doc();
        sfx_doc.assets[0].original_path = fake_vid.to_string_lossy().into_owned();
        let mut mixer = SharedAudioMixerState::new(sfx_doc, 48_000);
        mixer.clock.playing = true;
        mixer.clock.timeline_sec = 0.04;
        mixer.sync_click_sound(true, -6.0);
        let mut out_pcm = vec![0.0_f32; 4800 * 2]; // 100ms stereo at 48kHz
        mixer.render_block(&mut out_pcm);
        let peak = out_pcm.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
        assert!(peak > 0.01, "click SFX must synthesize audible peak on silent video, got {peak}");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // 4. `CHK-5` + `#1321`: Camera background stays available via GPU Green screen even without ONNX;
        //    the `AI` keying toggle is disabled (`None`) when `!onnx_ready` and enabled when `onnx_ready`.
        state.facet = InspectorFacet::Layout;
        state.cam_bg_mode = crate::ui_model::CamBackgroundMode::Transparent;
        state.onnx_ready = false;
        let lay_no_onnx = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            lay_no_onnx.inspector_controls.iter().any(|c| c.id == "lay.bg.hdr"),
            "Camera background section must remain visible for GPU Green screen when ONNX is unavailable"
        );
        assert!(
            lay_no_onnx
                .inspector_controls
                .iter()
                .any(|c| c.id == "lay.bg.keying.ai" && c.action == InspectorControlAction::None),
            "AI keying option must be disabled when ONNX is unavailable"
        );
        assert!(
            lay_no_onnx
                .inspector_controls
                .iter()
                .any(|c| c.id == "lay.bg.keying.chromakey"
                    && c.action == InspectorControlAction::SetCamKeyingMethod("chromakey")),
            "Green screen keying option must remain selectable when ONNX is unavailable"
        );
        state.onnx_ready = true;
        let lay_onnx = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_onnx.inspector_controls.iter().any(|c| c.id == "lay.bg.hdr"));
        assert!(lay_onnx.inspector_controls.iter().any(|c| c.id == "lay.bg.1"));
        assert!(lay_onnx
            .inspector_controls
            .iter()
            .any(|c| c.id == "lay.bg.keying.ai"
                && c.action == InspectorControlAction::SetCamKeyingMethod("ai")));
        state.cam_bg_mode = crate::ui_model::CamBackgroundMode::None;

        // 5. `CHK-2`: HUD DeviceSettings hides camera quality when no cameras & uses 1080p/1440p/4K with default 2160p
        let mut hud = HudPilotState::bottom_centered_in_work_area(0.0, 0.0, 1920.0, 1040.0, false);
        assert_eq!(hud.camera_quality, "2160p");
        hud.open_popover = HudPopoverKind::DeviceSettings;
        hud.sync_popover_layout(&[], 0, &[], 0, &[], 0);
        assert!(!hud
            .popover_items
            .iter()
            .any(|i| matches!(i.action, HudPopoverAction::SelectCameraQuality(_))));
        hud.sync_popover_layout(&[], 0, &[], 0, &["Integrated Webcam".into()], 0);
        let q_labels: Vec<&str> = hud
            .popover_items
            .iter()
            .filter(|i| matches!(i.action, HudPopoverAction::SelectCameraQuality(_)))
            .map(|i| i.label.as_str())
            .collect();
        assert_eq!(q_labels, vec!["1080p", "1440p", "4K"]);

        // 6. D2D GPU render smoke pass across all Wave 2 & 3 dialogs + update pill + Media detail drawer
        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new()
            .expect("D3D11 + D2D + DirectWrite init failed");
        state.available_update_version = Some("2.6.0".into());
        state.pending_unsaved_action = Some(PendingUnsavedAction::Close);
        for dlg in [
            ActiveDialog::UnsavedChanges,
            ActiveDialog::OpenProject,
            ActiveDialog::NewProject,
            ActiveDialog::ManageRecordings,
            ActiveDialog::Shortcuts,
            ActiveDialog::About,
        ] {
            state.dialog = dlg;
            let _ = pipeline
                .render_to_bgra_pixels(1440, 900, 96.0, &state)
                .unwrap_or_else(|e| panic!("D2D render failed for dialog {dlg:?}: {e:#}"));
        }
        state.dialog = ActiveDialog::None;
        state.mode = EditorWorkspaceMode::Media;
        state.media_selected_asset_id = Some("asset_1".into());
        let _ = pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Media detail drawer D2D render failed");
    }

    #[test]
    fn round13c_def1_through_def8_regressions() {
        use crate::settings_store::APP_VERSION;
        use crate::ui_model::{
            build_uia_tree, compute_editor_layout, ActiveDialog, ControlVisual, EditorPilotState,
            EditorWorkspaceMode, InputFocusTarget, InspectorControlAction, UiAutomationNode,
        };
        use openscreen_core::document::{
            AssetKind, AudioTrackKind, AxcutAsset, AxcutAudioTrack, AxcutClip, AxcutTranscript,
            AxcutWord, RegionOrigin,
        };

        fn find_uia<'a>(node: &'a UiAutomationNode, id: &str) -> Option<&'a UiAutomationNode> {
            if node.automation_id == id {
                return Some(node);
            }
            for ch in &node.children {
                if let Some(found) = find_uia(ch, id) {
                    return Some(found);
                }
            }
            None
        }

        // DEF-5: About and the menu must match the packaged binary, including its RC suffix.
        assert_eq!(APP_VERSION, env!("CARGO_PKG_VERSION"));
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.dialog = ActiveDialog::About;
        let lay_about = compute_editor_layout(&state, 1440.0, 900.0);
        let about_ver = lay_about
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.about.version")
            .expect("About version row");
        assert_eq!(about_ver.value_label, format!("v{APP_VERSION}"));
        assert!(lay_about.dialog_controls.iter().any(|c| matches!(
            c.action,
            InspectorControlAction::AboutOpenUrl("https://github.com/getopenscreen/openscreen")
        )));
        state.dialog = ActiveDialog::None;
        state.app_menu_open = true;
        let lay_menu = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_menu
            .app_menu_items
            .iter()
            .any(|(_, lbl, _, _)| lbl.ends_with(APP_VERSION)));
        state.app_menu_open = false;

        // DEF-1: Media card UIA + detail drawer UIA (`media.card.0` + `openscreen.mediaDetail`)
        state.mode = EditorWorkspaceMode::Media;
        state.media_selected_asset_id = None;
        let lay_m0 = compute_editor_layout(&state, 1440.0, 900.0);
        let uia_m0 = build_uia_tree(&state, &lay_m0);
        assert!(
            find_uia(&uia_m0, "media.card.0").is_some(),
            "media.card.0 must be exposed in UIA"
        );
        assert!(find_uia(&uia_m0, "openscreen.mediaDetail").is_none());
        let first_aid = lay_m0.media_cards[0].0.clone();
        state.media_selected_asset_id = Some(first_aid);
        let lay_m1 = compute_editor_layout(&state, 1440.0, 900.0);
        let uia_m1 = build_uia_tree(&state, &lay_m1);
        assert!(find_uia(&uia_m1, "openscreen.mediaDetail").is_some());
        assert!(find_uia(&uia_m1, "ctrl.media.detail.add").is_some());
        assert!(find_uia(&uia_m1, "ctrl.media.detail.close").is_some());
        state.mode = EditorWorkspaceMode::Edit;

        // DEF-2: Multi-clip caption isolation (Clip 0 FR never leaks into Clip 1 EN)
        {
            let mut mdoc = openscreen_core::document::create_empty_document(
                "multi_cap",
                "Multi Clip",
                "2026-12-13T00:00:00Z",
            );
            mdoc.assets.push(AxcutAsset {
                id: "a_fr".into(),
                kind: AssetKind::Video,
                label: "FR Clip".into(),
                original_path: "fr.mp4".into(),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(6.0),
                size_bytes: None,
                video: None,
                audio: None,
                transcription_failure: None,
                camera_track: None,
            });
            mdoc.assets.push(AxcutAsset {
                id: "a_en".into(),
                kind: AssetKind::Video,
                label: "EN Clip".into(),
                original_path: "en.mp4".into(),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(6.0),
                size_bytes: None,
                video: None,
                audio: None,
                transcription_failure: None,
                camera_track: None,
            });
            mdoc.timeline.clips.push(AxcutClip {
                id: "c0".into(),
                asset_id: "a_fr".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(6.0),
                timeline_start_sec: 0.0,
                timeline_end_sec: 6.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: String::new(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
            mdoc.timeline.clips.push(AxcutClip {
                id: "c1".into(),
                asset_id: "a_en".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(6.0),
                timeline_start_sec: 6.0,
                timeline_end_sec: 12.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: String::new(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
            mdoc.transcripts.push(AxcutTranscript {
                asset_id: "a_fr".into(),
                language: "fr".into(),
                source_dsl_path: None,
                source_json_path: None,
                segments: Vec::new(),
                words: vec![AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w_fr_1".into(),
                    segment_id: "seg_fr_1".into(),
                    start_sec: 1.0,
                    end_sec: 2.0,
                    text: "Bonjour".into(),
                    original_text: None,
                    source: None,
                }],
            });
            mdoc.transcripts.push(AxcutTranscript {
                asset_id: "a_en".into(),
                language: "en".into(),
                source_dsl_path: None,
                source_json_path: None,
                segments: Vec::new(),
                words: vec![AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w_en_1".into(),
                    segment_id: "seg_en_1".into(),
                    start_sec: 1.0,
                    end_sec: 2.0,
                    text: "Hello".into(),
                    original_text: None,
                    source: None,
                }],
            });
            mdoc.legacy_editor = Some(serde_json::json!({
                "captionSettings": { "enabled": true }
            }));
            let cfg = openscreen_core::captions::read_caption_settings(&mdoc);
            let cues = openscreen_core::captions::derive_caption_cues(&mdoc, &cfg);
            assert!(cues.iter().any(|c| c.clip_index == Some(0) && c.text.contains("Bonjour")));
            assert!(cues.iter().any(|c| c.clip_index == Some(1) && c.text.contains("Hello")));
            #[cfg(feature = "compositor-bridge")]
            {
                let sd = openscreen_core::scene::build_scene_description(
                    &mdoc,
                    openscreen_core::scene::SceneOutput {
                        width: 1920,
                        height: 1080,
                        fps: Some(60.0),
                    },
                );
                let json = serde_json::to_string(&sd).unwrap();
                let full = openscreen_compositor::scene::Scene::from_json(&json).unwrap();
                let sc0 = full.for_clip_window(0, 0.0, 6.0);
                assert!(sc0
                    .annotations
                    .iter()
                    .any(|a| a.text.as_ref().is_some_and(|t| t.content.contains("Bonjour"))));
                assert!(
                    !sc0.annotations
                        .iter()
                        .any(|a| a.text.as_ref().is_some_and(|t| t.content.contains("Hello"))),
                    "Clip 0 scene must NOT contain Clip 1 EN captions"
                );
                let sc1 = full.for_clip_window(1, 0.0, 6.0);
                assert!(sc1
                    .annotations
                    .iter()
                    .any(|a| a.text.as_ref().is_some_and(|t| t.content.contains("Hello"))));
                assert!(
                    !sc1.annotations
                        .iter()
                        .any(|a| a.text.as_ref().is_some_and(|t| t.content.contains("Bonjour"))),
                    "Clip 1 scene must NOT contain Clip 0 FR captions"
                );
            }
        }

        // DEF-3: NewProject modal cards both use 2-line stacked ExportQualityCard visual
        state.dialog = ActiveDialog::NewProject;
        let lay_np = compute_editor_layout(&state, 1440.0, 900.0);
        for id in ["dlg.np.media", "dlg.np.record"] {
            let c = lay_np
                .dialog_controls
                .iter()
                .find(|c| c.id == id)
                .expect("NewProject card missing");
            assert!(
                matches!(c.visual, ControlVisual::ExportQualityCard),
                "{id} must use stacked ExportQualityCard visual to prevent horizontal text overlap"
            );
        }
        state.dialog = ActiveDialog::None;

        // DEF-4c & DEF-4d: AudioTrackPane fits at 1440x900 without clipping Remove + normalized peaks
        state.doc.audio_tracks.push(AxcutAudioTrack {
            id: "aud_fit_1".into(),
            track_id: Some("aud_fit_1".into()),
            start_ms: 0.0,
            end_ms: 4000.0,
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            asset_id: "a_music".into(),
            kind: AudioTrackKind::Music,
            duration_sec: 4.0,
            offset_ms: 0,
            gain_db: -18.0,
            loop_enabled: false,
            loop_start_sec: None,
            fade_in_ms: 0,
            fade_out_ms: 0,
            muted: false,
            end_overflow_ms: None,
            origin: RegionOrigin::User,
            label: "BGM".into(),
            level_keys: Vec::new(),
        });
        state.selected_id = Some("aud_fit_1".into());
        let lay_aud = compute_editor_layout(&state, 1440.0, 900.0);
        let del_ctrl = lay_aud
            .inspector_controls
            .iter()
            .find(|c| c.id == "sel.delete")
            .expect("sel.delete missing in AudioTrackPane");
        assert!(
            del_ctrl.rect.y + del_ctrl.rect.height
                <= lay_aud.inspector_body_rect.y + lay_aud.inspector_body_rect.height + 0.5,
            "AudioTrackPane Remove button must not clip at 1440x900 (bottom={} > body_bottom={})",
            del_ctrl.rect.y + del_ctrl.rect.height,
            lay_aud.inspector_body_rect.y + lay_aud.inspector_body_rect.height
        );
        state.selected_id = None;

        // DEF-6: Windows single-instance mutex locks duplicate launch and releases on Drop
        #[cfg(windows)]
        {
            let lock_dir = std::env::temp_dir().join(format!(
                "openscreen_r13c_lock_{}",
                openscreen_core::store::next_unique_id("lk")
            ));
            let g1 = crate::win_shell::acquire_single_instance(&lock_dir, None)
                .expect("primary single-instance lock must succeed");
            assert!(
                crate::win_shell::acquire_single_instance(&lock_dir, None).is_none(),
                "second launch for same settings_dir must be rejected"
            );
            drop(g1);
            assert!(
                crate::win_shell::acquire_single_instance(&lock_dir, None).is_some(),
                "lock must release cleanly on drop"
            );
        }

        // DEF-7a: Picking a record source closes RecordSourcePicker modal cleanly
        state.dialog = ActiveDialog::RecordSourcePicker;
        state.apply_panel_action(InspectorControlAction::SelectRecordSourceById(
            state
                .rec_sources
                .first()
                .map(|s| s.id.clone())
                .unwrap_or_else(|| "screen:0".into()),
        ));
        assert_eq!(state.dialog, ActiveDialog::None);

        // DEF-8c: UIA exposes timeline.tool.* + openscreen.autoEnhancePopover + ctrl.preset.nameInput
        state.auto_enhance_popover_open = true;
        state.presets_menu_open = true;
        state.apply_panel_action(InspectorControlAction::PresetStartCreate);
        assert_eq!(state.focused_input, Some(InputFocusTarget::PresetNameInput));
        let lay_uia = compute_editor_layout(&state, 1440.0, 900.0);
        let uia_all = build_uia_tree(&state, &lay_uia);
        assert!(find_uia(&uia_all, "timeline.tool.autoEnhance").is_some());
        assert!(find_uia(&uia_all, "timeline.tool.addAudio").is_some());
        assert!(find_uia(&uia_all, "openscreen.autoEnhancePopover").is_some());
        assert!(find_uia(&uia_all, "ctrl.preset.nameInput").is_some());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn round14a_slider_endpoints_camera_defaults_sidebar_cutout_and_seg_teardown() {
        use crate::bitmap_cache::WebcamSidebarAssets;
        use crate::ui_model::{
            slider_frac_from_x, slider_value_from_x, ActiveDialog, CamBackgroundMode, CamMaskShape,
            EditorPilotState, InspectorControlAction, InspectorFacet, RectF, SLIDER_THUMB_RADIUS,
        };

        // 1. Slider visual left/right thumb stops hit exact 0.0% and 100.0% (`#197`)
        let r = RectF { x: 100.0, y: 200.0, width: 272.0, height: 36.0 };
        assert_eq!(slider_frac_from_x(r, r.x + SLIDER_THUMB_RADIUS), 0.0);
        assert_eq!(slider_frac_from_x(r, r.x + r.width - SLIDER_THUMB_RADIUS), 1.0);
        assert_eq!(
            slider_value_from_x(
                r,
                r.x + r.width - SLIDER_THUMB_RADIUS,
                &InspectorControlAction::SetCamRoundness(0.0),
            ),
            Some(InspectorControlAction::SetCamRoundness(100.0)),
            "dragging/clicking to visual right thumb stop must produce exact 100.0% roundness"
        );

        // 2. Unset Square / Rectangle defaults align with v2.5.0 (70% / 40%) in both UI and Scene
        let mut empty_doc = openscreen_core::document::create_empty_document(
            "r14a_def",
            "Defaults",
            "2026-12-14T00:00:00Z",
        );
        let st_sq = EditorPilotState::new(empty_doc.clone(), ThemeMode::Dark, "en");
        assert_eq!(st_sq.cam_mask_shape, CamMaskShape::Square);
        assert!((st_sq.cam_roundness_pct - 70.0).abs() < 0.01);
        let sd_sq = openscreen_core::scene::build_scene_description(
            &empty_doc,
            openscreen_core::scene::SceneOutput { width: 1920, height: 1080, fps: Some(60.0) },
        );
        assert_eq!(sd_sq.layout.webcam_shape, "square");

        empty_doc.legacy_editor = Some(serde_json::json!({ "webcamMaskShape": "rectangle" }));
        let st_rect = EditorPilotState::new(empty_doc, ThemeMode::Dark, "en");
        assert_eq!(st_rect.cam_mask_shape, CamMaskShape::Rectangle);
        assert!((st_rect.cam_roundness_pct - 40.0).abs() < 0.01);

        // 3. Sidebar cached bitmaps render cleanly across all 4 CamBackgroundModes + EditClip modal
        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new()
            .expect("D3D11 + D2D + DirectWrite init failed");
        let w = 32u32;
        let h = 18u32;
        let px_count = (w * h) as usize;
        let mut static_bgra = vec![0u8; px_count * 4];
        let mut blur_bgra = vec![0u8; px_count * 4];
        let mut cutout_bgra = vec![0u8; px_count * 4];
        for i in 0..px_count {
            static_bgra[i * 4..i * 4 + 4].copy_from_slice(&[80, 120, 200, 255]);
            blur_bgra[i * 4..i * 4 + 4].copy_from_slice(&[60, 90, 160, 255]);
            let a = if (i % w as usize) > 8 && (i % w as usize) < 24 { 255 } else { 0 };
            cutout_bgra[i * 4..i * 4 + 4].copy_from_slice(&[
                ((80u16 * a as u16) / 255) as u8,
                ((120u16 * a as u16) / 255) as u8,
                ((200u16 * a as u16) / 255) as u8,
                a,
            ]);
        }
        pipeline.set_webcam_sidebar_bitmaps(&WebcamSidebarAssets {
            cam_path: "dummy-webcam.mp4".into(),
            width: w,
            height: h,
            static_bgra,
            blur_bgra,
            cutout_bgra: Some(cutout_bgra),
        });
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.facet = InspectorFacet::Layout;
        state.cam_roundness_pct = 100.0;
        for mode in [
            CamBackgroundMode::None,
            CamBackgroundMode::Transparent,
            CamBackgroundMode::Blur,
            CamBackgroundMode::Custom,
        ] {
            state.cam_bg_mode = mode;
            let _ = pipeline
                .render_to_bgra_pixels(1440, 900, 96.0, &state)
                .unwrap_or_else(|e| panic!("Camera sidebar render failed for {mode:?}: {e:#}"));
        }
        state.open_edit_clip(None);
        assert_eq!(state.dialog, ActiveDialog::EditClip);
        let _ = pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("EditClip modal D2D render failed");
        pipeline.clear_webcam_sidebar_bitmaps();

        // 4. Compositor::disable_segmentation cleanly tears down mask & worker (`#196`, `#200`)
        #[cfg(feature = "compositor-bridge")]
        {
            let gpu = openscreen_compositor::d3d::Gpu::create_backend(
                openscreen_compositor::d3d::Backend::Cpu,
                false,
            )
            .expect("CPU/WARP Gpu init");
            let comp = openscreen_compositor::compositor::Compositor::new_sized(&gpu, 320, 180)
                .expect("Compositor init");
            let mask = vec![255u8; (256 * 144) as usize];
            comp.set_webcam_mask(&mask, 256, 144).expect("set_webcam_mask");
            assert!(comp.has_webcam_mask());
            comp.disable_segmentation();
            assert!(!comp.has_webcam_mask());
            assert!(!comp.has_segmentation_worker());
        }
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn round14b_change_layout_lane_hints_and_global_editor_tooltips() {
        use std::time::{Duration, Instant};
        use crate::shortcuts_store::{ShortcutActionId, ShortcutBinding};
        use crate::ui_model::{
            resolve_editor_tooltip, CamLayoutPreset, ControlVisual, InspectorControlAction,
            TimelineToolKind, TooltipSide,
        };
        use crate::win_gpu::ZeroCopyGpuPipeline;
        use openscreen_core::document::{AxcutCameraTrack, LayoutPreset};
        use openscreen_core::layout_regions::{
            add_layout_change, has_layout_lane, layout_runs, move_layout_boundary,
            remove_layout_change,
        };
        use openscreen_core::scene::{build_scene_description, SceneOutput};

        // 1. ChangeLayout (`C`) NEVER splits clips, updates `doc.layout_regions` with Undo,
        //    populates `SceneDescription::layout_regions`, shows `LayoutLane` only when > 1 segment,
        //    and exposes contextual Layout segment SelectionPane + boundary handles.
        let mut doc = pilot_sample_doc();
        let initial_clips = doc.timeline.clips.len();
        // Give the primary asset a webcam so all 5 layout presets are available
        if let Some(asset) = doc.assets.first_mut() {
            asset.camera_track = Some(AxcutCameraTrack {
                source_path: "webcam.mp4".into(),
                visible: true,
                offset_ms: 0,
                start_ms: 0.0,
                width: Some(960),
                height: Some(720),
                ..Default::default()
            });
        }
        assert!(!has_layout_lane(&doc));

        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        state.timeline_sec = 4.0;
        let lay_before = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            lay_before.lane_layout_rect.is_none(),
            "LayoutLane must stay hidden when <= 1 segment"
        );
        assert!(
            lay_before
                .timeline_tools
                .iter()
                .any(|(k, _)| *k == TimelineToolKind::ChangeLayout),
            "PanelsTopLeft toolbar tool must be ChangeLayout"
        );

        // Open LayoutChangeMenu popover (348 px wide, header + 8 first-class layout tiles)
        state.layout_change_popover_open = true;
        let lay_pop = compute_editor_layout(&state, 1440.0, 900.0);
        let lp_rect = lay_pop
            .layout_popover_panel
            .expect("layout_popover_panel must open");
        assert!((lp_rect.width - 348.0).abs() <= 0.5);
        assert!(lay_pop.layout_popover_header.starts_with("From "));
        assert_eq!(lay_pop.layout_popover_controls.len(), 8);
        assert!(!lay_pop.layout_popover_no_camera);

        // Apply layout change -> NEVER splits clips, creates 2 runs, populates scene.layout_regions!
        state.apply_panel_action(InspectorControlAction::AddLayoutChange(
            CamLayoutPreset::DualFrame,
        ));
        assert!(!state.layout_change_popover_open);
        assert_eq!(
            state.doc.timeline.clips.len(),
            initial_clips,
            "ChangeLayout must NEVER split clips!"
        );
        assert!(has_layout_lane(&state.doc));
        let runs = layout_runs(&state.doc);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].member.preset, LayoutPreset::PictureInPicture);
        assert_eq!(runs[1].member.preset, LayoutPreset::DualFrame);

        let scene = build_scene_description(
            &state.doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(60.0),
            },
        );
        assert_eq!(
            scene.layout_regions.len(),
            2,
            "scene.layout_regions must be populated for preview & export"
        );
        assert_eq!(scene.layout_regions[1].preset, "dual-frame");
        assert!(
            scene.layout_regions[1].from_layout.is_some()
                && scene.layout_regions[1].transition_sec > 0.0,
            "second layout region must carry from_layout & smooth transition_sec"
        );

        // LayoutLane renders directly below Zoom lane with boundary handle on segment 1
        let lay_after = compute_editor_layout(&state, 1440.0, 900.0);
        let ll_rect = lay_after
            .lane_layout_rect
            .expect("LayoutLane must appear when > 1 layout segment");
        assert!(
            ll_rect.y > lay_after.lane_zoom_rect.y,
            "LayoutLane must sit directly below Zoom lane"
        );
        assert_eq!(lay_after.layout_segments.len(), 2);
        assert!(lay_after.layout_segments[0].boundary_handle.is_none());
        let bh = lay_after.layout_segments[1]
            .boundary_handle
            .expect("segment index 1 must have a draggable boundary handle");
        assert!(matches!(
            hit_test_editor_ui(
                &state,
                &lay_after,
                bh.x + bh.width * 0.5,
                bh.y + bh.height * 0.5
            ),
            Some(UiControlHit::LayoutBoundaryHandle { .. })
        ));

        // Move boundary & select segment 1 -> contextual Layout SelectionPane with 8 layout tiles + Remove button
        let seg1_id = runs[1].ids[0].clone();
        state.doc = move_layout_boundary(&state.doc, &seg1_id, 5.5);
        assert!((layout_runs(&state.doc)[1].start - 5.5).abs() < 0.05);
        state.selected_id = Some(seg1_id.clone());
        let lay_sel = compute_editor_layout(&state, 1440.0, 900.0);
        assert_eq!(
            (0..8)
                .filter(|i| lay_sel
                    .inspector_controls
                    .iter()
                    .any(|c| c.id == format!("sel.layout.preset.{i}")))
                .count(),
            8,
            "Selected layout segment must expose all 8 first-class layout tiles"
        );
        assert!(
            lay_sel
                .inspector_controls
                .iter()
                .any(|c| c.id == "sel.layout.remove"),
            "Selected layout segment (index > 0) must expose Remove this change button"
        );

        // `#1627` Switch segment 1 to PiP Top-Right via positioned PiP tile -> distinct from segment 0 PiP Bottom-Right!
        state.apply_panel_action(InspectorControlAction::SetLayoutSegmentTile {
            segment_id: seg1_id.clone(),
            tile: openscreen_core::layout_regions::LayoutTile::PipTopRight,
        });
        let pip_runs = layout_runs(&state.doc);
        assert_eq!(pip_runs.len(), 2, "PiP-BR and PiP-TR must NOT coalesce");
        assert_eq!(
            pip_runs[1].member.pip_anchor,
            Some(openscreen_core::document::CameraAnchor::TopRight)
        );
        assert!(state.undo().is_some());
        assert_eq!(layout_runs(&state.doc)[1].member.preset, LayoutPreset::DualFrame);

        // Remove change merges back to single uniform preset and hides LayoutLane; Undo restores it!
        state.apply_panel_action(InspectorControlAction::RemoveLayoutChange(seg1_id));
        assert!(!has_layout_lane(&state.doc));
        assert!(state.undo().is_some());
        assert!(has_layout_lane(&state.doc));

        // Also test standalone core add/remove cycle + no-webcam disabling in LayoutChangeMenu
        let no_cam_doc = pilot_sample_doc();
        let mut no_cam_state = EditorPilotState::new(no_cam_doc, ThemeMode::Dark, "en");
        no_cam_state.layout_change_popover_open = true;
        let nc_lay = compute_editor_layout(&no_cam_state, 1440.0, 900.0);
        assert!(nc_lay.layout_popover_no_camera);
        let disabled_cnt = nc_lay
            .layout_popover_controls
            .iter()
            .filter(|c| {
                matches!(
                    c.visual,
                    ControlVisual::CamPresetDisabled(_) | ControlVisual::LayoutTileDisabled(_)
                )
            })
            .count();
        assert_eq!(disabled_cnt, 7, "7 camera layout tiles must be disabled when clip has no webcam");
        let _ = (add_layout_change, remove_layout_change);

        // 2. Dynamic Timeline Lane Shortcut Hints (`#198.1`) across all 5 lanes & custom rebinds
        state.selected_id = None;
        state.layout_change_popover_open = false;
        assert_eq!(state.tr_annotation_hint(), "Press A to add annotation");
        assert_eq!(state.tr_speed_hint(), "Press S to add speed");
        assert_eq!(state.tr_trim_hint(), "Press T to add trim");
        assert_eq!(state.tr_zoom_hint(), "Press Z to add zoom");
        assert_eq!(
            state.tr_audio_hint(),
            "Press M to import music or sound effects"
        );
        state.shortcuts.rebind(
            ShortcutActionId::AddZoom,
            ShortcutBinding {
                vk: b'Q' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        state.shortcuts.rebind(
            ShortcutActionId::AddAudio,
            ShortcutBinding {
                vk: b'B' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        assert_eq!(state.tr_zoom_hint(), "Press Q to add zoom");
        assert_eq!(
            state.tr_audio_hint(),
            "Press B to import music or sound effects"
        );
        // Switching to Persian localizes all 5 lane hints via LocaleBundle (zero English leaks!)
        state.set_locale("fa");
        assert!(
            state.tr_audio_hint().contains("موسیقی یا یک فایل صوتی وارد کنید")
                && state.tr_audio_hint().contains('B')
                && !state.tr_audio_hint().contains("Press "),
            "audio hint must localize to Persian, got {:?}",
            state.tr_audio_hint()
        );
        state.set_locale("en");

        // 3. Global Editor Hover Tooltips (`#198.2`, `tooltips.md` parity)
        let tip_lay = compute_editor_layout(&state, 1440.0, 900.0);
        // Text-labelled tabs & Export pill MUST NOT show tooltips (`tooltips.md §2`)
        assert!(resolve_editor_tooltip(
            &state,
            &tip_lay,
            tip_lay.mode_edit_btn.x + 10.0,
            tip_lay.mode_edit_btn.y + 10.0
        )
        .is_none());
        assert!(resolve_editor_tooltip(
            &state,
            &tip_lay,
            tip_lay.export_btn.x + 10.0,
            tip_lay.export_btn.y + 10.0
        )
        .is_none());
        // TopBar Undo (even if disabled) -> Undo + `Ctrl + Z` chip on Bottom
        let undo_tip = resolve_editor_tooltip(
            &state,
            &tip_lay,
            tip_lay.undo_btn.x + 8.0,
            tip_lay.undo_btn.y + 8.0,
        )
        .expect("Undo tooltip");
        assert_eq!(undo_tip.text, "Undo");
        assert_eq!(undo_tip.shortcut.as_deref(), Some("Ctrl + Z"));
        assert_eq!(undo_tip.preferred_side, TooltipSide::Bottom);

        // Timeline ChangeLayout tool -> "Change layout here" + dynamic `C` chip on Top
        let (_, cl_rect) = tip_lay
            .timeline_tools
            .iter()
            .find(|(k, _)| *k == TimelineToolKind::ChangeLayout)
            .copied()
            .expect("ChangeLayout rect");
        let cl_tip = resolve_editor_tooltip(
            &state,
            &tip_lay,
            cl_rect.x + 8.0,
            cl_rect.y + 8.0,
        )
        .expect("ChangeLayout tooltip");
        assert_eq!(cl_tip.text, "Change layout here");
        assert_eq!(cl_tip.shortcut.as_deref(), Some("C"));
        assert_eq!(cl_tip.preferred_side, TooltipSide::Top);

        // Timeline AddZoom tool -> reflects rebound `Q` chip!
        let (_, zm_rect) = tip_lay
            .timeline_tools
            .iter()
            .find(|(k, _)| *k == TimelineToolKind::AddZoom)
            .copied()
            .expect("AddZoom rect");
        let zm_tip = resolve_editor_tooltip(&state, &tip_lay, zm_rect.x + 8.0, zm_rect.y + 8.0)
            .expect("AddZoom tooltip");
        assert_eq!(zm_tip.shortcut.as_deref(), Some("Q"));

        // Right Facet Rail -> Left side
        let (_, eff_rect) = tip_lay.inspector_facet_btns[0];
        let rail_tip = resolve_editor_tooltip(&state, &tip_lay, eff_rect.x + 8.0, eff_rect.y + 8.0)
            .expect("Right rail tooltip");
        assert_eq!(rail_tip.preferred_side, TooltipSide::Left);

        // Timing state machine: 400ms initial delay -> 0ms instant neighbor switch -> immediate dismiss
        let t0 = Instant::now();
        assert!(!state.update_hover_tooltip(Some(undo_tip.clone()), t0));
        assert!(!state.hover_tooltip_visible);
        assert!(state.tooltip_remaining_delay_ms(t0).is_some());
        assert!(!state.poll_hover_tooltip(t0 + Duration::from_millis(250)));
        assert!(state.poll_hover_tooltip(t0 + Duration::from_millis(410)));
        assert!(state.hover_tooltip_visible);

        // Instant switch (0 ms) to neighboring control while visible
        assert!(state.update_hover_tooltip(Some(cl_tip.clone()), t0 + Duration::from_millis(420)));
        assert!(state.hover_tooltip_visible);
        assert_eq!(
            state.hover_tooltip_target.as_ref().map(|t| t.id.as_str()),
            Some("tl.changeLayout")
        );

        // Leave -> close window (< 300ms) -> re-enter new button -> instant 0 ms open
        assert!(state.update_hover_tooltip(None, t0 + Duration::from_millis(450)));
        assert!(!state.hover_tooltip_visible);
        assert!(state.update_hover_tooltip(Some(zm_tip.clone()), t0 + Duration::from_millis(600)));
        assert!(state.hover_tooltip_visible);

        // Render live Direct2D frame with tooltip AND LayoutLane visible (zero panic!)
        let pipeline = ZeroCopyGpuPipeline::new().expect("GPU init");
        let _ = pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Direct2D render with LayoutLane + hover tooltip failed");

        // Immediate dismissal on click (record_closed_window = false -> next hover waits full 400ms!)
        assert!(state.dismiss_hover_tooltip(t0 + Duration::from_millis(620), false));
        assert!(!state.hover_tooltip_visible);
        assert!(!state.update_hover_tooltip(Some(undo_tip), t0 + Duration::from_millis(650)));
        assert!(!state.hover_tooltip_visible);

        // 4. DEF-R14-1: Unset `webcamSizePreset` defaults to 40% matching `scene.rs:819` so clicking
        //    Cutout -> Original never shrinks the webcam from 40% -> 24%!
        let mut bare_doc = pilot_sample_doc();
        if let Some(obj) = bare_doc.legacy_editor.as_mut().and_then(|v| v.as_object_mut()) {
            obj.remove("webcamSizePreset");
        }
        let mut bare_state = EditorPilotState::new(bare_doc, ThemeMode::Dark, "en");
        assert!(
            (bare_state.cam_size_pct - 40.0).abs() < 1e-4,
            "unset webcamSizePreset must default to 40.0% (got {})",
            bare_state.cam_size_pct
        );
        bare_state.apply_panel_action(InspectorControlAction::SetCamBgMode(
            crate::ui_model::CamBackgroundMode::Transparent,
        ));
        let synced_sz = bare_state
            .doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.get("webcamSizePreset"))
            .and_then(|v| v.as_f64())
            .expect("webcamSizePreset synced");
        assert!(
            (synced_sz - 40.0).abs() < 1e-4,
            "clicking Cutout must keep webcamSizePreset=40.0 (got {synced_sz})"
        );

        // 5. DEF-R14-2: Edit Clip Play/Pause button sits cleanly above the `0:00..orig` labels (`tr.y - 20`).
        bare_state.open_edit_clip(None);
        let ec_lay = compute_editor_layout(&bare_state, 1440.0, 900.0);
        let tr = ec_lay
            .edit_clip_trim_track_rect
            .expect("edit_clip_trim_track_rect");
        let play_btn = ec_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.clip.play")
            .expect("dlg.clip.play");
        assert!(
            play_btn.rect.y + play_btn.rect.height <= tr.y - 24.0,
            "Play/Pause button bottom ({}) must clear duration label top ({})",
            play_btn.rect.y + play_btn.rect.height,
            tr.y - 20.0
        );
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn round14_5_sidebar_gaussian_blur_scales_dynamically_with_zero_sharp_bleed() {
        use crate::bitmap_cache::WebcamSidebarAssets;
        use crate::ui_model::{
            compute_editor_layout, CamBackgroundMode, EditorPilotState, InspectorFacet,
        };
        use crate::win_gpu::ZeroCopyGpuPipeline;
        use openscreen_core::document::AxcutCameraTrack;

        let mut doc = pilot_sample_doc();
        if let Some(asset) = doc.assets.first_mut() {
            asset.camera_track = Some(AxcutCameraTrack {
                source_path: "dummy-webcam.mp4".into(),
                visible: true,
                offset_ms: 0,
                start_ms: 0.0,
                width: Some(480),
                height: Some(270),
                ..Default::default()
            });
        }

        // Synthesize high-contrast 16px alternating black/white vertical stripes in the background
        // (left & right thirds) and a vivid emerald foreground cutout in the center third.
        let (bw, bh) = (240u32, 135u32);
        let px_count = (bw * bh) as usize;
        let mut static_bgra = vec![0u8; px_count * 4];
        let mut blur_bgra = vec![0u8; px_count * 4];
        let mut cutout_bgra = vec![0u8; px_count * 4];
        for y in 0..bh as usize {
            for x in 0..bw as usize {
                let off = (y * bw as usize + x) * 4;
                let stripe = if (x / 12) % 2 == 0 { 245u8 } else { 15u8 };
                static_bgra[off..off + 4].copy_from_slice(&[stripe, stripe, stripe, 255]);
                blur_bgra[off..off + 4].copy_from_slice(&[130, 130, 130, 255]);
                if (88..152).contains(&x) && (24..116).contains(&y) {
                    cutout_bgra[off..off + 4].copy_from_slice(&[110, 210, 40, 255]);
                } else {
                    cutout_bgra[off..off + 4].copy_from_slice(&[0, 0, 0, 0]);
                }
            }
        }

        let pipeline = ZeroCopyGpuPipeline::new().expect("GPU init");
        pipeline.set_webcam_sidebar_bitmaps(&WebcamSidebarAssets {
            cam_path: "dummy-webcam.mp4".into(),
            width: bw,
            height: bh,
            static_bgra,
            blur_bgra,
            cutout_bgra: Some(cutout_bgra),
        });

        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        state.facet = InspectorFacet::Layout;
        state.cam_crop_size = 1.0; // full-frame crop so inner sample avoids crop handles/border

        let render_and_measure = |st: &mut EditorPilotState| -> (Vec<u8>, crate::ui_model::RectF, f64) {
            // Re-scroll to bottom after mode changes because Blur adds the Blur intensity slider!
            let probe = compute_editor_layout(st, 1440.0, 900.0);
            st.inspector_scroll_y = (probe.inspector_content_height - probe.inspector_body_rect.height).max(0.0);
            let (frame, lay) = pipeline
                .render_to_bgra_pixels(1440, 900, 96.0, st)
                .expect("render");
            let box_r = lay
                .webcam_framing_box_rect
                .expect("webcam_framing_box_rect must be laid out");
            // Sample strictly inside the left background stripe band (avoiding crop border & center cutout)
            let x0 = (box_r.x + 14.0).round() as usize;
            let x1 = (box_r.x + box_r.width * 0.28).round() as usize;
            let y0 = (box_r.y + 18.0).round() as usize;
            let y1 = (box_r.y + box_r.height - 18.0).round() as usize;
            let mut sum = 0.0f64;
            let mut sum_sq = 0.0f64;
            let mut n = 0.0f64;
            for py in y0..y1 {
                for px in x0..x1 {
                    let off = (py * 1440 + px) * 4;
                    let luma = 0.299 * frame[off + 2] as f64
                        + 0.587 * frame[off + 1] as f64
                        + 0.114 * frame[off] as f64;
                    sum += luma;
                    sum_sq += luma * luma;
                    n += 1.0;
                }
            }
            let mean = sum / n.max(1.0);
            let std = (sum_sq / n.max(1.0) - mean * mean).max(0.0).sqrt();
            (frame, box_r, std)
        };

        // Use 24px-wide stripes so 20% blur attenuates partially and 100% blur flattens even further!
        let mut wide_static = vec![0u8; px_count * 4];
        let mut wide_blur = vec![0u8; px_count * 4];
        let mut wide_cutout = vec![0u8; px_count * 4];
        for y in 0..bh as usize {
            for x in 0..bw as usize {
                let off = (y * bw as usize + x) * 4;
                let stripe = if (x / 20) % 2 == 0 { 245u8 } else { 15u8 };
                wide_static[off..off + 4].copy_from_slice(&[stripe, stripe, stripe, 255]);
                wide_blur[off..off + 4].copy_from_slice(&[130, 130, 130, 255]);
                if (88..152).contains(&x) && (24..116).contains(&y) {
                    wide_cutout[off..off + 4].copy_from_slice(&[110, 210, 40, 255]);
                } else {
                    wide_cutout[off..off + 4].copy_from_slice(&[0, 0, 0, 0]);
                }
            }
        }
        pipeline.set_webcam_sidebar_bitmaps(&WebcamSidebarAssets {
            cam_path: "dummy-webcam.mp4".into(),
            width: bw,
            height: bh,
            static_bgra: wide_static,
            blur_bgra: wide_blur,
            cutout_bgra: Some(wide_cutout),
        });

        state.cam_bg_mode = crate::ui_model::CamBackgroundMode::None;
        let (_, _, std_orig) = render_and_measure(&mut state);

        state.cam_bg_mode = CamBackgroundMode::Blur;
        state.cam_blur_intensity_pct = 25.0;
        let (_, _, std_blur25) = render_and_measure(&mut state);

        state.cam_blur_intensity_pct = 50.0;
        let (_, _, std_blur50) = render_and_measure(&mut state);

        state.cam_blur_intensity_pct = 100.0;
        let (frame_blur100, box_r100, std_blur100) = render_and_measure(&mut state);

        assert!(
            std_orig > 70.0,
            "Original striped background must have high contrast (got std={std_orig:.2})"
        );
        assert!(
            std_blur50 < std_orig * 0.45,
            "Blur 50% must heavily attenuate background stripes with zero sharp bleed (orig={std_orig:.2}, blur25={std_blur25:.2}, blur50={std_blur50:.2}, blur100={std_blur100:.2})"
        );
        assert!(
            std_blur100 < std_blur25,
            "Blur 100% must blur strictly stronger than Blur 25% (blur25={std_blur25:.2}, blur50={std_blur50:.2}, blur100={std_blur100:.2})"
        );
        // Verify foreground cutout center stays vivid green (not blurred away!)
        let cx = (box_r100.x + box_r100.width * 0.5).round() as usize;
        let cy = (box_r100.y + box_r100.height * 0.5).round() as usize;
        let coff = (cy * 1440 + cx) * 4;
        assert!(
            frame_blur100[coff + 1] > frame_blur100[coff + 2].saturating_add(40),
            "Foreground cutout must remain razor-sharp on top of Blur 100% backdrop (bgr=({},{},{}))",
            frame_blur100[coff],
            frame_blur100[coff + 1],
            frame_blur100[coff + 2]
        );
    }

    #[test]
    fn round14_5b_part1_scroll_viewport_clipping_and_nav_bar_cursor() {
        use crate::ui_model::{
            compute_editor_layout, hit_test_editor_ui, is_chat_control_clipped,
            is_dialog_control_clipped, resolve_editor_cursor, ActiveDialog, EditorPilotState,
            InspectorFacet, NativeCursorKind, PanelControlKind, RectF,
        };

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.facet = InspectorFacet::Effects;
        state.inspector_open = true;
        // Scroll inspector down far enough that top controls are above `inspector_body_rect`.
        state.inspector_scroll_y = 220.0;
        let layout = compute_editor_layout(&state, 1440.0, 900.0);
        let body = layout.inspector_body_rect;
        // Any scrolled-out inspector slider above `body.y` must NOT hijack hits outside `body`.
        let above_y = (body.y - 18.0).max(4.0);
        let hit_above = hit_test_editor_ui(&state, &layout, body.x + 40.0, above_y);
        assert!(
            !matches!(hit_above, Some(crate::ui_model::UiControlHit::PanelControl(_))),
            "Scrolled-out inspector controls must never intercept hits above inspector_body_rect: {hit_above:?}"
        );

        // Dialog scroll clipping: scrolled-out body control is clipped while fixed closeX is NOT.
        state.dialog = ActiveDialog::Settings;
        let dlg_layout = compute_editor_layout(&state, 1440.0, 900.0);
        let dlg_body = dlg_layout.dialog_body_rect.expect("settings dialog body");
        assert!(is_dialog_control_clipped(
            "dlg.set.slider",
            Some(dlg_body),
            dlg_body.x + 20.0,
            dlg_body.y - 25.0
        ));
        assert!(!is_dialog_control_clipped(
            "dlg.closeX",
            Some(dlg_body),
            dlg_body.x + 20.0,
            dlg_body.y - 25.0
        ));
        assert!(!is_dialog_control_clipped(
            "dlg.set.tab.voice",
            Some(dlg_body),
            dlg_body.x + 20.0,
            dlg_body.y - 25.0
        ));

        // Chat message buttons (`chat.copy.*`) clip to `chat_messages_rect`; footer buttons don't.
        let msg_rect = RectF {
            x: 16.0,
            y: 100.0,
            width: 300.0,
            height: 200.0,
        };
        assert!(is_chat_control_clipped("chat.copy.0", msg_rect, 40.0, 320.0));
        assert!(!is_chat_control_clipped("chat.copy.0", msg_rect, 40.0, 150.0));
        assert!(!is_chat_control_clipped("chat.undoAi", msg_rect, 40.0, 320.0));

        // Bottom Timeline Navigator bar cursor parity (`ResizeEw` on grips, `GrabMove` on thumb).
        state.dialog = ActiveDialog::None;
        state.timeline_zoom = 2.0;
        let nav_layout = compute_editor_layout(&state, 1440.0, 900.0);
        let lg = nav_layout.nav_left_grip.expect("nav_left_grip");
        let rg = nav_layout.nav_right_grip.expect("nav_right_grip");
        let th = nav_layout.nav_thumb_rect.expect("nav_thumb_rect");
        assert_eq!(
            resolve_editor_cursor(&state, &nav_layout, lg.x + 2.0, lg.y + lg.height * 0.5),
            NativeCursorKind::ResizeEw
        );
        assert_eq!(
            resolve_editor_cursor(&state, &nav_layout, rg.x + 2.0, rg.y + rg.height * 0.5),
            NativeCursorKind::ResizeEw
        );
        assert_eq!(
            resolve_editor_cursor(
                &state,
                &nav_layout,
                th.x + th.width * 0.5,
                th.y + th.height * 0.5
            ),
            NativeCursorKind::GrabMove
        );
        // Confirm at least one inspector slider exists so our scroll-clip test is non-vacuous.
        assert!(
            layout
                .inspector_controls
                .iter()
                .any(|c| c.kind == PanelControlKind::Slider)
        );
    }

    #[test]
    fn round14_5b_part2_custom_gradient_color_picker_and_cam_bg_tabs() {
        use crate::ui_model::{
            compute_editor_layout, gradient_seed_color, hit_test_editor_ui, one_color_gradient,
            parse_css_gradient_stops_and_angle, BgTabKind, CamBackgroundMode, ColorPickerHitKind,
            ColorPickerTarget, EditorPilotState, InspectorControlAction, InspectorFacet,
            UiControlHit,
        };

        // 1. Exact Legacy v2.5.0 `oneColorGradient` & `gradientSeedColor` parity
        let grad = one_color_gradient("#10b981");
        assert!(grad.starts_with("linear-gradient(135deg, #"));
        let (ang, c1, c2) =
            parse_css_gradient_stops_and_angle(&grad).expect("parsed one_color_gradient");
        assert!((ang - 135.0).abs() < 0.01);
        assert_ne!(c1, c2, "one_color_gradient must step hue (+18°) & lightness (±12%)");
        assert_eq!(gradient_seed_color(&grad), Some(format!("#{c1:06x}")));

        // 2. Background -> Gradient & Color expose `Custom` swatch opening ColorPickerPopoverState
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.facet = InspectorFacet::Effects;
        state.bg_tab = BgTabKind::Gradient;
        let lay_g = compute_editor_layout(&state, 1440.0, 900.0);
        let custom_grad_ctrl = lay_g
            .inspector_controls
            .iter()
            .find(|c| {
                matches!(
                    c.action,
                    InspectorControlAction::OpenColorPicker(ColorPickerTarget::BgGradient)
                )
            })
            .expect("Background -> Gradient must expose Custom swatch");

        // Open picker, live-edit via SV/Hue/Hex + 2-stop + angle, verify 1 single Undo snapshot on close!
        let undo_before = state.history.undo_labels().len();
        state.open_color_picker(ColorPickerTarget::BgGradient, custom_grad_ctrl.rect);
        assert!(state.color_picker.is_some());
        if let Some(ref mut cp) = state.color_picker {
            cp.hex_draft = "ff5500".into(); // implicit '#'
        }
        state.apply_color_picker_hex_draft();
        assert!(state.wallpaper_value.starts_with("linear-gradient(135deg, #"));
        if let Some(ref mut cp) = state.color_picker {
            cp.two_stop_mode = true;
            cp.stop1_hex = "#ff0000".into();
            cp.stop2_hex = "#0000ff".into();
            cp.angle_deg = 45.0;
        }
        state.apply_color_picker_live();
        assert_eq!(state.wallpaper_value, "linear-gradient(45deg, #ff0000, #0000ff)");
        // Still 0 undo entries pushed during live drag/typing!
        assert_eq!(state.history.undo_labels().len(), undo_before);
        // Hit-test preset swatch inside floating 216px popover
        let lay_pop = compute_editor_layout(&state, 1440.0, 900.0);
        let geom = state
            .color_picker
            .as_ref()
            .unwrap()
            .geometry(lay_pop.width, lay_pop.height, lay_pop.rtl);
        assert!((geom.panel.width - 216.0).abs() < 0.1);
        let (pr0, _, _) = geom.preset_rects[0];
        assert_eq!(
            hit_test_editor_ui(&state, &lay_pop, pr0.x + 4.0, pr0.y + 4.0),
            Some(UiControlHit::ColorPickerHit(ColorPickerHitKind::Preset(0)))
        );
        // Commit & close pushes EXACTLY ONE Undo entry
        state.commit_and_close_color_picker();
        assert!(state.color_picker.is_none());
        assert_eq!(state.history.undo_labels().len(), undo_before + 1);

        // 3. Camera -> Custom background exposes all 3 tabs (`Image | Gradient | Color`) + `Custom` swatches
        state.facet = InspectorFacet::Layout;
        state.cam_bg_mode = CamBackgroundMode::Custom;
        state.cam_bg_tab = BgTabKind::Gradient;
        // Availability of AI keying depends on the staged ONNX runtime, while GPU Green screen
        // (`#1321`) keeps Custom background tabs (`Image | Gradient | Color`) usable without ONNX.
        state.onnx_ready = false;
        let lay_cam_no_onnx = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_cam_no_onnx
            .inspector_controls
            .iter()
            .any(|c| c.id == "lay.bg.keying.ai" && c.action == InspectorControlAction::None));
        assert!(lay_cam_no_onnx
            .inspector_controls
            .iter()
            .any(|c| matches!(c.action, InspectorControlAction::SetCamBgTab(_))));
        state.onnx_ready = true;
        let lay_cam_g = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_cam_g
            .inspector_controls
            .iter()
            .any(|c| matches!(c.action, InspectorControlAction::SetCamBgTab(BgTabKind::Image))));
        assert!(lay_cam_g
            .inspector_controls
            .iter()
            .any(|c| matches!(c.action, InspectorControlAction::SetCamBgTab(BgTabKind::Gradient))));
        assert!(lay_cam_g
            .inspector_controls
            .iter()
            .any(|c| matches!(c.action, InspectorControlAction::SetCamBgTab(BgTabKind::Color))));
        assert!(lay_cam_g.inspector_controls.iter().any(|c| matches!(
            c.action,
            InspectorControlAction::OpenColorPicker(ColorPickerTarget::CamBgGradient)
        )));

        state.cam_bg_tab = BgTabKind::Color;
        let lay_cam_c = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_cam_c.inspector_controls.iter().any(|c| matches!(
            c.action,
            InspectorControlAction::OpenColorPicker(ColorPickerTarget::CamBgSolid)
        )));
    }

    #[test]
    fn round14_5b_part3_transcript_hybrid_selection_breathe_cut_and_blanked_word() {
        use crate::ui_model::{
            compute_editor_layout, nearest_transcript_word, resolve_editor_cursor, ControlVisual,
            EditorPilotState, InspectorControlAction, InspectorFacet, NativeCursorKind,
            TranscriptSubtab,
        };
        use openscreen_core::document::{
            AxcutTranscript, AxcutTranscriptSegment, AxcutWord, TranscriptSegmentKind, WordSource,
        };

        let mut doc = pilot_sample_doc();
        doc.transcripts = vec![AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            segments: vec![AxcutTranscriptSegment {
                id: "seg_1".into(),
                start_sec: 0.0,
                end_sec: 3.0,
                text: "Hello wonderful world today".into(),
                kind: TranscriptSegmentKind::Speech,
                word_ids: vec!["w1".into(), "w2".into(), "w3".into(), "w4".into()],
            }],
            words: vec![
                AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w1".into(),
                    segment_id: "seg_1".into(),
                    text: "Hello".into(),
                    original_text: None,
                    start_sec: 0.0,
                    end_sec: 0.5,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w2".into(),
                    segment_id: "seg_1".into(),
                    text: "wonderful".into(),
                    original_text: None,
                    start_sec: 0.5,
                    end_sec: 1.2,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w3".into(),
                    segment_id: "seg_1".into(),
                    text: "world".into(),
                    original_text: None,
                    start_sec: 1.2,
                    end_sec: 1.8,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w4".into(),
                    segment_id: "seg_1".into(),
                    text: "today".into(),
                    original_text: None,
                    start_sec: 1.8,
                    end_sec: 2.4,
                    source: Some(WordSource::Asr),
                },
            ],
            source_dsl_path: None,
            source_json_path: None,
        }];

        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        state.inspector_open = true;
        state.facet = InspectorFacet::Transcript;
        state.transcript_subtab = TranscriptSubtab::Transcript;
        let layout = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!layout.transcript_prose_rects.is_empty());

        // 1. Native `TextIbeam` cursor over prose words AND over the 4px inter-word gap!
        let w1_ctrl = layout
            .inspector_controls
            .iter()
            .find(|c| matches!(&c.action, InspectorControlAction::SelectTranscriptWord(id, _) if id == "w1"))
            .expect("w1 control");
        let w2_ctrl = layout
            .inspector_controls
            .iter()
            .find(|c| matches!(&c.action, InspectorControlAction::SelectTranscriptWord(id, _) if id == "w2"))
            .expect("w2 control");
        assert_eq!(
            resolve_editor_cursor(&state, &layout, w1_ctrl.rect.x + 5.0, w1_ctrl.rect.y + 8.0),
            NativeCursorKind::TextIbeam
        );
        let gap_x = (w1_ctrl.rect.x + w1_ctrl.rect.width + w2_ctrl.rect.x) * 0.5;
        assert_eq!(
            resolve_editor_cursor(&state, &layout, gap_x, w1_ctrl.rect.y + 8.0),
            NativeCursorKind::TextIbeam
        );
        assert!(nearest_transcript_word(&layout, gap_x, w1_ctrl.rect.y + 8.0).is_some());

        // 2. Select all + plain text copy + Arrow / Shift+Arrow navigation
        assert_eq!(state.select_all_transcript_words(), 4);
        assert_eq!(state.selected_transcript_plain_text(), "Hello wonderful world today");

        state.apply_panel_action(InspectorControlAction::SelectTranscriptWord("w2".into(), 0.5));
        assert!(state.navigate_transcript_caret(1, true).is_some());
        assert_eq!(state.transcript_prose_selected_ids, vec!["w2", "w3"]);
        assert_eq!(state.selected_transcript_plain_text(), "wonderful world");

        // 3. Cut-only Backspace/Delete with `breatheCut` (0.04s inward margin) + caret advance!
        state.apply_panel_action(InspectorControlAction::CutSelectedTranscriptWords {
            backward: true,
        });
        assert_eq!(state.doc.timeline.trim_ranges.len(), 1);
        let trim = &state.doc.timeline.trim_ranges[0];
        assert!(
            (trim.start_sec - 0.54).abs() < 1e-4 && (trim.end_sec - 1.76).abs() < 1e-4,
            "breatheCut must leave 0.04s inward margin from adjacent kept w1/w4, got [{:.3}, {:.3}]",
            trim.start_sec,
            trim.end_sec
        );
        // Caret advanced backward to previous kept word `w1`!
        assert_eq!(state.selected_transcript_word_id.as_deref(), Some("w1"));

        // Pressing cut again on already-trimmed word `w2` must NEVER toggle-restore it!
        state.selected_transcript_word_id = Some("w2".into());
        state.transcript_prose_selected_ids = vec!["w2".into()];
        state.apply_panel_action(InspectorControlAction::CutSelectedTranscriptWords {
            backward: false,
        });
        assert_eq!(state.doc.timeline.trim_ranges.len(), 1);

        // A collapsed cut is accessible in the time rail without requiring
        // a caret inside the removed text.
        let sheet = crate::narration::Sheet::new(&state.doc);
        assert!(sheet.pieces.iter().all(|p| p.word.as_deref() != Some("w2")));
        let cut_layout = compute_editor_layout(&state, 1440.0, 900.0);
        let restore_badge = cut_layout
            .inspector_controls
            .iter()
            .find(|c| matches!(c.action, InspectorControlAction::Narration(crate::narration::Action::RestoreCut { .. })))
            .expect("the active cut must expose the restore action");
        assert_eq!(
            resolve_editor_cursor(
                &state,
                &cut_layout,
                restore_badge.rect.x + 6.0,
                restore_badge.rect.y + 6.0
            ),
            NativeCursorKind::Hand
        );

        // 4. Emptying a word via inline edit stores `""` and renders `[removed]` (`blanked: true`)
        state.selected_transcript_word_id = Some("w4".into());
        state.transcript_word_edit_draft = "   ".into();
        state.apply_panel_action(InspectorControlAction::CommitEditSelectedWord);
        let blank_layout = compute_editor_layout(&state, 1440.0, 900.0);
        let w4_ctrl = blank_layout
            .inspector_controls
            .iter()
            .find(|c| matches!(&c.action, InspectorControlAction::SelectTranscriptWord(id, _) if id == "w4"))
            .expect("blanked w4 must still render");
        assert!(w4_ctrl.label.is_empty());
        assert!(matches!(
            w4_ctrl.visual,
            ControlVisual::ProseWord { blanked: true, edited: true, .. }
        ));
    }

    #[cfg(windows)]
    #[test]
    fn round14_5b_part4_async_camera_and_mic_controllers_never_block_ui_thread() {
        use crate::audio_wasapi::wasapi::MicMeterController;
        use crate::camera_preview::{CameraPreviewController, CameraStreamStatus, CameraTarget};

        let cam = CameraPreviewController::new().expect("CameraPreviewController::new");
        let mic = MicMeterController::new().expect("MicMeterController::new");

        // Rapid Edit -> Record -> Edit -> Media -> Record -> Edit burst must never block UI thread!
        let t0 = std::time::Instant::now();
        for i in 0..10 {
            let target = if i % 2 == 0 {
                Some(CameraTarget {
                    device_id: format!("__nonexistent_cam_{i}__"),
                    device_name: format!("Nonexistent Cam {i}"),
                    directshow_clsid: String::new(),
                })
            } else {
                None
            };
            cam.set_desired(target);
            mic.set_desired(if i % 2 == 0 { Some("") } else { None });
        }
        cam.set_desired(None);
        mic.set_desired(None);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(
            elapsed_ms < 25.0,
            "10 rapid async camera/mic desired-state transitions must stay < 25 ms on UI thread (took {elapsed_ms:.2} ms)"
        );
        assert_eq!(cam.status(), CameraStreamStatus::Idle);
        assert_eq!(mic.level(), 0.0);
    }

    #[cfg(windows)]
    #[test]
    fn round14_6_official_app_and_tray_icons_build_valid_hicons_and_ico_parses() {
        use windows::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP};
        use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

        // 1. Both official PNG tray/app assets decode and produce valid 32bpp Win32 HICONs.
        for (name, bytes, size) in [
            ("openscreen.png (16px)", crate::win_shell::OFFICIAL_APP_ICON_PNG, 16u32),
            ("openscreen.png (24px)", crate::win_shell::OFFICIAL_APP_ICON_PNG, 24u32),
            ("openscreen.png (32px)", crate::win_shell::OFFICIAL_APP_ICON_PNG, 32u32),
            ("rec-button.png (24px)", crate::win_shell::OFFICIAL_REC_TRAY_PNG, 24u32),
        ] {
            let hicon = crate::win_shell::create_hicon_from_png_bytes(bytes, size)
                .unwrap_or_else(|e| panic!("create_hicon_from_png_bytes({name}) failed: {e:#}"));
            assert!(!hicon.0.is_null(), "{name} produced null HICON");
            let mut ii = ICONINFO::default();
            unsafe {
                GetIconInfo(hicon, &mut ii)
                    .unwrap_or_else(|e| panic!("GetIconInfo({name}) failed: {e:?}"));
                assert!(ii.fIcon.as_bool(), "{name} must be an icon (not cursor)");
                assert!(!ii.hbmColor.0.is_null(), "{name} must have color bitmap");
                assert!(!ii.hbmMask.0.is_null(), "{name} must have mask bitmap");
                let mut bm = BITMAP::default();
                let got = GetObjectW(
                    ii.hbmColor,
                    std::mem::size_of::<BITMAP>() as i32,
                    Some((&mut bm as *mut BITMAP).cast()),
                );
                assert!(got > 0, "{name} GetObjectW failed");
                assert_eq!(bm.bmWidth, size as i32, "{name} width mismatch");
                assert_eq!(bm.bmHeight.abs(), size as i32, "{name} height mismatch");
                assert_eq!(bm.bmBitsPixel, 32, "{name} must be 32bpp ARGB");
                let _ = DeleteObject(ii.hbmColor);
                let _ = DeleteObject(ii.hbmMask);
                let _ = DestroyIcon(hicon);
            }
        }

        // 2. Official multi-resolution Windows icon (`icons/icons/win/icon.ico`) is present & valid.
        let ico_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../icons/icons/win/icon.ico");
        let ico_bytes = std::fs::read(&ico_path)
            .unwrap_or_else(|e| panic!("read {} failed: {e}", ico_path.display()));
        assert!(ico_bytes.len() > 22, "icon.ico too small");
        assert_eq!(&ico_bytes[0..4], &[0, 0, 1, 0], "valid ICO header signature");
        let count = u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]);
        assert_eq!(
            count, 10,
            "official icon.ico must contain all 10 multi-resolution entries (got {count})"
        );
        assert!(
            crate::bitmap_cache::OPENSCREEN_MARK_PNG.starts_with(b"\x89PNG\r\n\x1a\n"),
            "embedded openscreen-mark.png must be a valid PNG"
        );
        assert_eq!(
            crate::theme::BRAND,
            crate::theme::RgbaColor::from_hex(0x009c65, 1.0),
            "Windows native brand green must match canonical #009C65"
        );
    }

    #[test]
    fn round15_ui_transcript_insert_card_synth_timeline_card_and_inspector() {
        let mut doc = pilot_sample_doc();
        doc.transcripts.push(openscreen_core::document::AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![openscreen_core::document::AxcutTranscriptSegment {
                id: "seg1".into(),
                kind: openscreen_core::document::TranscriptSegmentKind::Speech,
                start_sec: 0.5,
                end_sec: 4.0,
                text: "Hello world".into(),
                word_ids: vec!["w1".into(), "w2".into()],
            }],
            words: vec![
                openscreen_core::document::AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w1".into(),
                    segment_id: "seg1".into(),
                    start_sec: 0.5,
                    end_sec: 1.5,
                    text: "Hello".into(),
                    original_text: None,
                    source: Some(openscreen_core::document::WordSource::Asr),
                },
                openscreen_core::document::AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w2".into(),
                    segment_id: "seg1".into(),
                    start_sec: 2.0,
                    end_sec: 3.0,
                    text: "world".into(),
                    original_text: None,
                    source: Some(openscreen_core::document::WordSource::Asr),
                },
            ],
        });

        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        // Round 18: Unified `fal.ai` defaults (`minimax-2.8-hd` + `sync-lipsync-v2` + Auto-clone);
        // ElevenLabs, Gemini, HeyGen, Kokoro, & Piper gated off cleanly.
        assert_eq!(state.transcript_insert_provider, "fal");
        assert_eq!(state.transcript_insert_voice, crate::settings_store::AUTO_CLONE_VOICE_ID);
        assert_eq!(state.inserted_clip_edit_provider, "fal");
        assert_eq!(
            state.fal_voice_model,
            crate::settings_store::DEFAULT_FAL_VOICE_MODEL_ID
        );
        assert_eq!(
            state.fal_video_model,
            crate::settings_store::DEFAULT_FAL_VIDEO_MODEL_ID
        );
        assert_eq!(
            crate::settings_store::TTS_PROVIDER_SPECS[state.tts_provider_idx].0,
            "fal"
        );

        // Verify AI Settings 4-tab pixel hit-testing + UIA exposure (`DEF-R15_5-1` / `DEF-R15_5-2`)
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = crate::ui_model::SettingsTab::Llm;
        let lay_chat = compute_editor_layout(&state, 1440.0, 900.0);
        let tab_voice_ctrl = lay_chat
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.set.tab.voice")
            .expect("dlg.set.tab.voice tab button");
        assert_eq!(
            crate::ui_model::hit_test_editor_ui(
                &state,
                &lay_chat,
                tab_voice_ctrl.rect.x + tab_voice_ctrl.rect.width * 0.5,
                tab_voice_ctrl.rect.y + tab_voice_ctrl.rect.height * 0.5,
            ),
            Some(crate::ui_model::UiControlHit::PanelControl(
                InspectorControlAction::DialogSettingsTab(crate::ui_model::SettingsTab::VoiceLipSync)
            ))
        );
        state.apply_panel_action(InspectorControlAction::DialogSettingsTab(
            crate::ui_model::SettingsTab::VoiceLipSync,
        ));
        let lay_set = compute_editor_layout(&state, 1440.0, 900.0);
        let uia_set = crate::ui_model::build_uia_tree(&state, &lay_set);
        let dlg_node = uia_set
            .children
            .iter()
            .find(|n| n.automation_id == "openscreen.dialog")
            .expect("openscreen.dialog UIA pane");
        assert!(dlg_node.children.iter().any(|n| {
            n.automation_id == "ctrl.dlg.set.tts.falVoiceModel"
                && n.value.as_deref().is_some_and(|v| v.contains("MiniMax Speech 2.8 HD"))
        }));
        // Round 18: Clean `fal.ai`-only Voice & Lip-Sync hides ElevenLabs/Kokoro/Piper & SetupGuide clutter
        assert!(!lay_set.dialog_controls.iter().any(|c| c.id == "dlg.set.div.ttsEngines"));
        assert!(!lay_set.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.enginesHdr"));
        assert!(!lay_set.dialog_controls.iter().any(|c| c.id.starts_with("dlg.set.tts.prov.")));
        assert!(!lay_set.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.setupGuide"));
        assert!(lay_set.dialog_controls.iter().any(|c| {
            c.id == "dlg.set.tts.docs"
                && c.action == InspectorControlAction::OpenExternalUrl("https://docs.fal.ai")
        }));
        assert!(lay_set.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.key" && c.label == "API Key"));
        assert!(lay_set.dialog_controls.iter().any(|c| {
            c.id == "dlg.set.tts.falVoiceModel"
                && c.value_label.contains("MiniMax Speech 2.8 HD")
        }));
        assert!(lay_set.dialog_controls.iter().any(|c| {
            c.id == "dlg.set.tts.falVideoModel"
                && c.value_label.contains("Sync Lipsync v2 (Default)")
        }));
        assert!(lay_set.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.disclosure"));
        assert!(!lay_set.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.animatePip"));
        assert!(!lay_set.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.resetClone"));
        state.apply_panel_action(InspectorControlAction::SelectFalVoiceModel(
            "chatterbox-multilingual".into(),
        ));
        assert_eq!(state.fal_voice_model, "chatterbox-multilingual");
        state.apply_panel_action(InspectorControlAction::SelectFalVoiceModel(
            crate::settings_store::DEFAULT_FAL_VOICE_MODEL_ID.into(),
        ));
        state.fal_minimax_voice_id = Some("v_cached_fal_mm".into());
        let lay_set_cached = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_set_cached.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.resetClone"));
        state.fal_minimax_voice_id = None;
        state.dialog = ActiveDialog::None;

        // Round 16 (`#295`): Transcript tab has 0 giant drawer controls (`tr.insertSpeechBtn`, `tr.insertCard.*`),
        // calm Descript hint, seamless caret navigation, no shortcut hijacks, pure inline typing, and clean error banner!
        state.facet = crate::ui_model::InspectorFacet::Transcript;
        state.selected_id = None;
        let sheet = crate::narration::Sheet::new(&state.doc);
        state.narration_place(&sheet, 0, false);
        let lay_tr = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!lay_tr.inspector_controls.iter().any(|c| c.id == "tr.insertSpeechBtn"));
        assert!(!lay_tr.inspector_controls.iter().any(|c| c.id.starts_with("tr.insertCard.")));
        assert_eq!(state.narration.mode, crate::narration::Mode::Overtype);
        assert!(!lay_tr.inspector_controls.iter().any(|c| matches!(c.action,
            InspectorControlAction::Narration(crate::narration::Action::Mode(_)))));
        assert!(lay_tr.inspector_controls.iter().any(|c| c.id == "tr.generate"));

        // Verify Audio tab has 0 `aud.tts.*` controls
        state.facet = crate::ui_model::InspectorFacet::Audio;
        let lay_aud = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!lay_aud.inspector_controls.iter().any(|c| c.id.starts_with("aud.tts.")));
        state.facet = crate::ui_model::InspectorFacet::Transcript;

        // Verify `fal.ai` Voice Model & PiP Video Model dropdowns
        let dd_voice_model = state
            .build_dropdown_for_kind(
                crate::ui_model::DropdownKind::SettingsFalVoiceModel,
                crate::ui_model::RectF { x: 0.0, y: 0.0, width: 260.0, height: 28.0 },
            )
            .unwrap();
        assert_eq!(dd_voice_model.items.len(), crate::settings_store::FAL_VOICE_MODELS.len());
        assert_eq!(dd_voice_model.items[0].id, "dd.falVoice.minimax-2.8-hd");
        assert!(dd_voice_model.items[0].checked);

        let dd_video_model = state
            .build_dropdown_for_kind(
                crate::ui_model::DropdownKind::SettingsFalVideoModel,
                crate::ui_model::RectF { x: 0.0, y: 0.0, width: 260.0, height: 28.0 },
            )
            .unwrap();
        assert_eq!(dd_video_model.items.len(), crate::settings_store::FAL_VIDEO_MODELS.len());
        assert_eq!(dd_video_model.items[0].id, "dd.falVideo.sync-lipsync-v2");
        assert!(dd_video_model.items[0].checked);

        // Verify seamless ArrowLeft / ArrowRight caret stepping (`|w1` <-> `w1|` <-> `w2|`)
        // and single-key shortcut blocking (`C`, `S`, `Z`, `V`, `A`, `I`, `M` blocked; `Space` & `Ctrl+Z` allowed!)
        state.selected_transcript_word_id = Some("w1".into());
        state.transcript_caret_on_left = false;
        state.transcript_insert_side_after = true;
        assert!(state.transcript_caret_ready_for_inline_typing());
        for vk in [0x43u16 /* C */, 0x53 /* S */, 0x5A /* Z */, 0x56 /* V */, 0x41 /* A */, 0x49 /* I */, 0x4D /* M */] {
            assert!(
                state.should_block_single_key_shortcut_for_transcript(vk, false, false),
                "single-letter vk=0x{vk:02x} must NOT hijack timeline shortcuts while transcript caret is active"
            );
        }
        assert!(
            state.should_block_single_key_shortcut_for_transcript(0x20 /* Space */, false, false),
            "Space must NOT trigger timeline PlayPause while transcript caret is active (Round 19)"
        );
        assert!(!state.should_block_single_key_shortcut_for_transcript(0x5A /* Ctrl+Z */, true, false));
        assert!(state.navigate_transcript_caret(-1, false).is_some());
        assert_eq!(state.selected_transcript_word_id.as_deref(), Some("w1"));
        assert!(state.transcript_caret_on_left);
        assert!(!state.transcript_insert_side_after);
        assert!(state.navigate_transcript_caret(1, false).is_some());
        assert_eq!(state.selected_transcript_word_id.as_deref(), Some("w1"));
        assert!(!state.transcript_caret_on_left);
        assert!(state.transcript_insert_side_after);
        assert!(state.navigate_transcript_caret(1, false).is_some());
        assert_eq!(state.selected_transcript_word_id.as_deref(), Some("w2"));
        assert!(!state.transcript_caret_on_left);
        // Step back to `w1|` (`after w1`) and start pure Descript inline typing (`'c'` + `'é'` + `" était cool"`)
        assert!(state.navigate_transcript_caret(-1, false).is_some());
        assert_eq!(state.selected_transcript_word_id.as_deref(), Some("w1"));

        state.begin_inline_transcript_insert(Some('c'));
        assert!(state.transcript_insert_open);
        assert_eq!(state.focused_input, Some(InputFocusTarget::TranscriptInsertText));
        state.transcript_insert_text.push('é');
        state.transcript_insert_text.push_str(" était génial");
        let layout_inline = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!layout_inline.inspector_controls.iter().any(|c| c.id.starts_with("tr.insertCard.")));
        assert!(layout_inline.inspector_controls.iter().any(|c| c.id == "tr.inline.draft" && c.label.contains("cé")));
        assert!(layout_inline.inspector_controls.iter().any(|c| c.id == "tr.inline.commit" && c.active));
        assert!(layout_inline.inspector_controls.iter().any(|c| c.id == "tr.inline.cancel"));

        // Verify clean wrapped error banner NEVER clips multi-line errors, clears stale status on dismiss/close (`DEF-R16-3`), & keeps draft intact on dismiss!
        let err_msg = "Auto-clone needs the 'Voices -> Write' permission on your ElevenLabs key. Enable it in ElevenLabs or pick an existing voice in AI Settings.";
        state.transcript_insert_status = "Step 1/2 · Cloning speaker voice from recording…".into();
        state.inserted_clip_status = "Step 1/2 · Cloning speaker voice from recording…".into();
        state.transcript_insert_error = Some(err_msg.into());
        // Exercise the same three-line wrap as before the wider Transcript
        // default. At the new width the same error fits on two lines.
        let wide = compute_editor_layout(&state, 1440.0, 900.0);
        let wide_box = wide.inspector_controls.iter().find(|c| c.id == "tr.inlineErr.box").unwrap();
        assert_eq!(wide_box.label, err_msg);
        assert!(wide_box.rect.height >= 48.);
        state.panel_sizes.inspector_width = Some(316.);
        let layout_err = compute_editor_layout(&state, 1440.0, 900.0);
        state.panel_sizes.inspector_width = None;
        let err_box = layout_err
            .inspector_controls
            .iter()
            .find(|c| c.id == "tr.inlineErr.box")
            .expect("clean error banner must render");
        assert!(
            err_box.rect.height >= 64.0 && err_box.rect.height >= wide_box.rect.height,
            "multi-line error banner must allocate >= 64px height so nothing clips (got {})",
            err_box.rect.height
        );
        assert!(layout_err.inspector_controls.iter().any(|c| c.id == "tr.inlineErr.settings"));
        assert!(layout_err.inspector_controls.iter().any(|c| {
            c.id == "tr.inlineErr.guide"
                && c.label == "fal.ai Docs ↗"
                && c.action == InspectorControlAction::OpenExternalUrl("https://fal.ai/dashboard/keys")
        }));
        assert!(layout_err.inspector_controls.iter().any(|c| c.id == "tr.inlineErr.dismiss"));
        state.apply_panel_action(InspectorControlAction::DismissTranscriptInsertBanner);
        assert!(state.transcript_insert_error.is_none());
        assert!(state.transcript_insert_status.is_empty());
        assert!(state.inserted_clip_status.is_empty());
        assert_eq!(state.transcript_insert_text, "cé était génial");
        let layout_after_dismiss = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            !layout_after_dismiss
                .inspector_controls
                .iter()
                .any(|c| c.id == "tr.inlineErr.box"),
            "dismissing error banner must never reveal a stale status ghost banner (DEF-R16-3)"
        );

        // Escape / Cancel closes inline draft cleanly and clears any stale progress status (`DEF-R16-3`)
        state.transcript_insert_status = "Step 1/2 · Cloning speaker voice from recording…".into();
        state.inserted_clip_status = "Step 1/2 · Cloning speaker voice from recording…".into();
        state.apply_panel_action(InspectorControlAction::CloseTranscriptInsertCard);
        assert!(!state.transcript_insert_open);
        assert!(state.transcript_insert_text.is_empty());
        assert!(state.transcript_insert_status.is_empty());
        assert!(state.inserted_clip_status.is_empty());
        assert!(state.focused_input.is_none());
        let layout_after_esc = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            !layout_after_esc
                .inspector_controls
                .iter()
                .any(|c| c.id == "tr.inlineErr.box"),
            "Escape after error must leave zero ghost status banner (DEF-R16-3)"
        );

        // Splice an atomic inserted-speech clip and verify Main Clip Track card + compact 1-row mini-bar + Delete rejoin!
        let outcome = crate::transcript_ops::splice_inserted_speech_clip(
            &mut state.doc,
            crate::transcript_ops::SpliceInsertedSpeechInput {
                text: "Inserted forgotten passage".into(),
                provider: "elevenlabs".into(),
                voice_id: "v_pro_user".into(),
                mode: openscreen_core::document::InsertedSpeechMode::Voice,
                webcam_mode: openscreen_core::document::InsertedWebcamMode::HideWebcam,
                clip_media_path: "synth_ui.mp4".into(),
                audio_path: Some("synth_ui.wav".into()),
                animated_webcam_path: None,
                duration_sec: 3.2,
                host_asset_id: None,
                anchor_word_id: Some("w1".into()),
                side: crate::transcript_ops::InsertSpeechSide::After,
                caption_lane: "recording".into(),
                language: "en".into(),
            },
        )
        .unwrap();
        assert!(state.select_inserted_speech_clip(&outcome.clip_id));
        assert!(
            state.selected_transcript_word_id.is_none(),
            "selecting an inserted clip clears normal word selection cleanly (DEF-R16-2)"
        );
        let lay_sel = compute_editor_layout(&state, 1440.0, 900.0);
        let hello_word_hits = lay_sel
            .inspector_controls
            .iter()
            .filter(|c| {
                matches!(c.visual, crate::ui_model::ControlVisual::ProseWord { .. })
                    && c.label == "Hello"
            })
            .count();
        assert_eq!(
            hello_word_hits, 1,
            "boundary word 'Hello' must appear once, never duplicated across split (DEF-R16-1)"
        );
        let sheet = crate::narration::Sheet::new(&state.doc);
        assert!(lay_sel.inspector_controls.iter().any(|c| match c.action {
            InspectorControlAction::Narration(crate::narration::Action::Place(at)) if c.label == "Inserted" =>
                sheet.piece(at).is_some_and(|p| state.doc.timeline.clips[p.clip].id == outcome.clip_id),
            _ => false,
        }), "inserted words retain the host clip identity and accept a text caret");
        let synth_pill = lay_sel
            .pills
            .iter()
            .find(|p| p.id == outcome.clip_id && p.kind == TimelinePillKind::Clip)
            .expect("atomic synth clip must appear in Main Clip Track");
        assert!(synth_pill.is_synth_speech);
        assert!(synth_pill.label.starts_with('✨'), "got {}", synth_pill.label);
        // Top-left circular Pencil badge on synth clip pills opens Edit Clip just like any clip
        let edit_badge = crate::ui_model::clip_edit_badge_rect(synth_pill.rect)
            .expect("synth clip pill must expose top-left Edit Clip badge");
        let badge_hit = hit_test_editor_ui(
            &state,
            &lay_sel,
            edit_badge.x + edit_badge.width * 0.5,
            edit_badge.y + edit_badge.height * 0.5,
        );
        assert_eq!(
            badge_hit,
            Some(UiControlHit::OpenEditClip(Some(outcome.clip_id.clone()))),
            "clicking top-left pencil badge on a purple synth clip pill must open Edit Clip"
        );
        // Round 21: ZERO top `tr.synthBar.*` clutter — everything lives inside the Transcript prose!
        assert!(!lay_sel.inspector_controls.iter().any(|c| c.id.starts_with("tr.synthBar.")));
        assert!(!lay_sel.inspector_controls.iter().any(|c| c.id.starts_with("tr.synthInspector.")));
        assert!(state.doc.layout_regions.is_none());

        // Header AI Settings gear button sits cleanly between Captions and Help without overlapping
        let set_btn = lay_sel
            .inspector_settings_btn
            .expect("Transcript header must expose AI Settings shortcut button");
        let cap_btn = lay_sel.inspector_header_action_btn.unwrap();
        assert!(cap_btn.x + cap_btn.width < set_btn.x);
        assert!(set_btn.x + set_btn.width < lay_sel.inspector_help_btn.x);
        assert!(
            lay_sel.inspector_help_btn.x + lay_sel.inspector_help_btn.width
                < lay_sel.inspector_collapse_btn.x
        );

        // Inline re-edit existing inserted clip renders inline draft + commit + cancel + inline trash right in prose
        assert!(state.begin_inline_edit_inserted_clip(&outcome.clip_id));
        let lay_edit = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_edit.inspector_controls.iter().any(|c| c.id == "tr.inline.editDraft"));
        assert!(lay_edit.inspector_controls.iter().any(|c| c.id == "tr.inline.commit"));
        assert!(lay_edit.inspector_controls.iter().any(|c| c.id == "tr.inline.cancel"));
        assert!(lay_edit.inspector_controls.iter().any(|c| {
            c.id == "tr.inline.delete"
                && c.action == InspectorControlAction::DeleteInsertedSpeechClip(outcome.clip_id.clone())
        }));

        // Delete via inline prose trash / Backspace cleanly rejoins Clip 1A + Clip 1B in 1 Undo snapshot!
        state.apply_panel_action(InspectorControlAction::DeleteInsertedSpeechClip(
            outcome.clip_id.clone(),
        ));
        assert_eq!(state.doc.timeline.clips.len(), 1);
        assert!(state.selected_inserted_clip_id.is_none());
        assert!(state.undo().is_some());
        assert_eq!(state.doc.timeline.clips.len(), 3);
    }

    #[test]
    fn round18_fal_unified_ui_chat_ai_voice_avatar_and_snug_notice() {
        use openscreen_core::secrets::{llm_secret_account, InMemorySecretStore, SecretStore, SecretString};

        let mut state = EditorPilotState::new(
            openscreen_core::document::create_empty_document(
                "r18_fal_ui",
                "Round 18",
                "2026-12-15T19:30:00Z",
            ),
            ThemeMode::Dark,
            "en",
        );

        // 1. ACP Harness tab shows 6 canonical harnesses (OpenCode 1st-class featured + 4 built-ins + Custom)
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = crate::ui_model::SettingsTab::Llm;
        let chat_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let cards: Vec<_> = chat_lay
            .dialog_controls
            .iter()
            .filter(|c| matches!(c.visual, crate::ui_model::ControlVisual::AcpHarnessCard { .. }))
            .collect();
        assert_eq!(cards.len(), 6, "OpenCode + 4 built-in ACP harnesses + Custom");
        let card_ids: Vec<&str> = cards.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            card_ids,
            vec![
                "dlg.set.acp.card.opencode",
                "dlg.set.acp.card.claude-code",
                "dlg.set.acp.card.codex",
                "dlg.set.acp.card.antigravity",
                "dlg.set.acp.card.deepseek-harness",
                "dlg.set.acp.card.custom",
            ]
        );
        assert_eq!(cards[0].label, "OpenCode");
        // Featured OpenCode card must not overlap the row below it
        assert!(cards[0].rect.y + cards[0].rect.height < cards[1].rect.y);
        assert!(chat_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.acp.opencodeFal"));
        assert!(chat_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.acp.registryTop"));
        assert!(chat_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.acp.recheck"));
        assert!(chat_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.acp.connect"));
        assert!(chat_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.acp.allowEdits"));

        // Saving fal key in vault updates Voice, Lip-Sync & Translation status AND OpenCode's fal.ai awareness
        let vault = InMemorySecretStore::new();
        vault
            .set_secret(&llm_secret_account("fal"), &SecretString::new("fal-live-demo-9999"))
            .unwrap();
        state.refresh_credential_statuses(&vault);
        assert!(state.fal_key_saved);
        assert!(state.acp.detection.has_fal_key);
        assert!(state.settings_tts_key_status.as_ref().is_ok_and(|s| s.starts_with("Vault (")));

        // 2. Voice & Lip-Sync tab renders clean `fal.ai` controls with ZERO ElevenLabs/Kokoro/Piper/SetupGuide clutter
        state.apply_panel_action(InspectorControlAction::DialogSettingsTab(
            crate::ui_model::SettingsTab::VoiceLipSync,
        ));
        let set_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.div.ttsEngines"));
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.enginesHdr"));
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id.starts_with("dlg.set.tts.prov.")));
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.setupGuide"));
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.voicePick"));
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.refreshVoices"));
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.cloneVoice"));
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.caps"));
        assert!(!set_lay.dialog_controls.iter().any(|c| {
            c.action == InspectorControlAction::OpenElevenLabsSetupGuide
        }));

        let hdr = set_lay.dialog_controls.iter().find(|c| c.id == "dlg.set.tts.hdr").unwrap();
        assert_eq!(hdr.label, "fal.ai");
        assert_eq!(hdr.value_label, "Connected ✓");
        let docs_btn = set_lay.dialog_controls.iter().find(|c| c.id == "dlg.set.tts.docs").unwrap();
        assert_eq!(docs_btn.label, "fal.ai Docs ↗");
        assert_eq!(
            docs_btn.action,
            InspectorControlAction::OpenExternalUrl("https://docs.fal.ai")
        );
        assert!(hdr.rect.x + hdr.rect.width < docs_btn.rect.x, "header and docs button must not overlap");
        assert!(set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.saveKey"));
        assert!(set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.clearKey"));
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.test"));
        assert!(set_lay.dialog_controls.iter().any(|c| {
            c.id == "dlg.set.tts.getKey"
                && c.action == InspectorControlAction::OpenExternalUrl("https://fal.ai/dashboard/keys")
        }));
        assert!(set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.falVoiceModel"));
        assert!(set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.falVideoModel"));
        assert!(!set_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.animatePip"));

        // Pairwise non-overlap across all Voice & Lip-Sync body controls
        let fal_body: Vec<_> = set_lay
            .dialog_controls
            .iter()
            .filter(|c| c.id.starts_with("dlg.set.tts."))
            .collect();
        for i in 0..fal_body.len() {
            for j in (i + 1)..fal_body.len() {
                let a = fal_body[i].rect;
                let b = fal_body[j].rect;
                let overlap_x = a.x < b.x + b.width - 0.5 && b.x < a.x + a.width - 0.5;
                let overlap_y = a.y < b.y + b.height - 0.5 && b.y < a.y + a.height - 0.5;
                assert!(
                    !(overlap_x && overlap_y),
                    "Voice & Lip-Sync controls {} and {} must not overlap: {:?} vs {:?}",
                    fal_body[i].id,
                    fal_body[j].id,
                    a,
                    b
                );
            }
        }

        // Selecting Pipeline A lip-sync HD model & caching a clone shows `Reset cloned voice` cleanly
        state.apply_panel_action(InspectorControlAction::SelectFalVideoModel(
            "sync-lipsync-v2-pro".into(),
        ));
        state.fal_minimax_voice_id = Some("mm_clone_1".into());
        let cached_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(cached_lay.dialog_controls.iter().any(|c| {
            c.id == "dlg.set.tts.falVideoModel"
                && c.value_label.contains("Sync Lipsync v2 Pro")
        }));
        assert!(cached_lay.dialog_controls.iter().any(|c| {
            c.id == "dlg.set.tts.resetClone" && c.label == "Reset cloned voice"
        }));

        // 3. Transcript error/notice banner has snug height & non-overlapping `AI Settings`, `fal.ai Docs ↗`, `×`
        state.dialog = ActiveDialog::None;
        state.facet = crate::ui_model::InspectorFacet::Transcript;
        state.transcript_insert_notice = Some(
            "Inserted as subtitle clip — add a fal.ai key in AI Settings to generate voice".into(),
        );
        let tr_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let box_c = tr_lay.inspector_controls.iter().find(|c| c.id == "tr.inlineErr.box").unwrap();
        assert!(
            (40.0..=86.0).contains(&box_c.rect.height),
            "notice height must be snug (40..=86px), got {}",
            box_c.rect.height
        );
        let b_set = tr_lay.inspector_controls.iter().find(|c| c.id == "tr.inlineErr.settings").unwrap();
        assert_eq!(b_set.label, "AI Settings");
        assert!(!b_set.label.contains("Open AI"));
        let b_gd = tr_lay.inspector_controls.iter().find(|c| c.id == "tr.inlineErr.guide").unwrap();
        let b_x = tr_lay.inspector_controls.iter().find(|c| c.id == "tr.inlineErr.dismiss").unwrap();
        assert_eq!(b_gd.label, "fal.ai Docs ↗");
        assert_eq!(
            b_gd.action,
            InspectorControlAction::OpenExternalUrl("https://fal.ai/dashboard/keys")
        );
        assert!(b_set.rect.x + b_set.rect.width < b_gd.rect.x);
        assert!(b_gd.rect.x + b_gd.rect.width < b_x.rect.x);

        // 4. Round 21: Routine success notices produce ZERO green top banner clutter!
        state.transcript_insert_notice = Some("fal.ai Sync Lipsync v2 (Default) webcam lip-sync ready".into());
        let ok_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!ok_lay.inspector_controls.iter().any(|c| c.id == "tr.inlineErr.box"));
        assert!(!ok_lay.inspector_controls.iter().any(|c| c.id == "tr.inlineErr.dismiss"));
        assert!(!ok_lay.inspector_controls.iter().any(|c| c.id == "tr.inlineErr.settings"));
        assert!(!ok_lay.inspector_controls.iter().any(|c| c.id == "tr.inlineErr.guide"));

        // 5. DEF-R18-2: Switching AI Settings tab clears stale status line
        state.settings_status_line = "Type or paste an API key first".into();
        state.apply_panel_action(InspectorControlAction::DialogSettingsTab(
            crate::ui_model::SettingsTab::VoiceLipSync,
        ));
        assert!(state.settings_status_line.is_empty());

        // 6. DEF-R18-1: Short connected ACP chat with `chat_scroll_y = f32::MAX` clamps to 0.0 so Copy stays visible
        state.dialog = ActiveDialog::None;
        state.chat_open = true;
        state.acp.phase = crate::acp_ui::AcpConnectionPhase::Connected;
        state.acp.config.harness_id = Some("opencode".into());
        state.acp.items = vec![
            crate::acp_ui::AcpChatItem::UserMessage {
                text: "Say OK".into(),
                checkpoint_idx: None,
            },
            crate::acp_ui::AcpChatItem::AssistantTurn {
                text: "OK".into(),
                thought: String::new(),
                thought_expanded: false,
                tool_calls: Vec::new(),
                streaming: false,
            },
        ];
        state.chat_scroll_y = f32::MAX;
        let chat_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let copy_btn = chat_lay
            .chat_controls
            .iter()
            .find(|c| c.id == "chat.copy.1")
            .expect("short chat Copy button must stay inside visible feed even when chat_scroll_y = f32::MAX");
        assert!(
            copy_btn.rect.y >= chat_lay.chat_messages_rect.y
                && copy_btn.rect.y + copy_btn.rect.height
                    <= chat_lay.chat_messages_rect.y + chat_lay.chat_messages_rect.height,
            "copy_btn {:?} must sit inside {:?}",
            copy_btn.rect,
            chat_lay.chat_messages_rect
        );
    }

    #[test]
    fn round19_airy_editorial_transcript_free_caret_and_webcam_toggle() {
        let mut doc = pilot_sample_doc();
        // Attach a webcam track to host asset `a1` so mini-bar webcam controls appear
        doc.assets[0].camera_track = Some(openscreen_core::document::AxcutCameraTrack {
            source_path: "host_cam.mp4".into(),
            start_ms: 0.0,
            offset_ms: 0,
            visible: true,
            width: Some(1280),
            height: Some(720),
            ..Default::default()
        });
        doc.transcripts.push(openscreen_core::document::AxcutTranscript {
            asset_id: "a1".into(),
            language: "fr".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![openscreen_core::document::AxcutTranscriptSegment {
                id: "seg1".into(),
                start_sec: 0.0,
                end_sec: 6.0,
                text: "Salut tout le monde".into(),
                kind: openscreen_core::document::TranscriptSegmentKind::Speech,
                word_ids: vec!["w1".into(), "w2".into(), "w3".into(), "w4".into()],
            }],
            words: vec![
                openscreen_core::document::AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w1".into(),
                    segment_id: "seg1".into(),
                    start_sec: 0.0,
                    end_sec: 0.8,
                    text: "Salut".into(),
                    original_text: None,
                    source: None,
                },
                openscreen_core::document::AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w2".into(),
                    segment_id: "seg1".into(),
                    start_sec: 1.5, // 0.7s silence gap -> SilencePill
                    end_sec: 2.2,
                    text: "tout".into(),
                    original_text: None,
                    source: None,
                },
                openscreen_core::document::AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w3".into(),
                    segment_id: "seg1".into(),
                    start_sec: 2.3,
                    end_sec: 2.8,
                    text: "le".into(),
                    original_text: None,
                    source: None,
                },
                openscreen_core::document::AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w4".into(),
                    segment_id: "seg1".into(),
                    start_sec: 2.9,
                    end_sec: 3.6,
                    text: "monde".into(),
                    original_text: None,
                    source: None,
                },
            ],
        });

        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        state.facet = InspectorFacet::Transcript;
        state.inspector_open = true;

        // 1. UTF-8 French accent free-caret editing (mid-sentence insert, Backspace, Delete, Ctrl+arrows, Shift selection, double-click word select)
        state.selected_transcript_word_id = Some("w1".into());
        state.begin_inline_transcript_insert(None);
        assert_eq!(state.focused_input, Some(InputFocusTarget::TranscriptInsertText));
        assert_eq!(state.inline_caret_char, 0);
        assert!(state.inline_sel_range().is_none());

        state.inline_insert_str("bonjour à tous");
        assert_eq!(state.transcript_insert_text, "bonjour à tous");
        assert_eq!(state.inline_caret_char, 14);

        // Insert " très" right at char 7 (`"bonjour| à tous"`)
        state.inline_set_caret(7, false);
        state.inline_insert_str(" très");
        assert_eq!(state.transcript_insert_text, "bonjour très à tous");
        assert_eq!(state.inline_caret_char, 12);

        // Backspace & forward Delete mid-sentence across accented UTF-8 chars (`è` is 2 bytes!)
        assert!(state.inline_backspace()); // deletes 's'
        assert_eq!(state.transcript_insert_text, "bonjour trè à tous");
        assert_eq!(state.inline_caret_char, 11);
        state.inline_set_caret(10, false); // right before 'è'
        state.inline_delete_forward(); // deletes 'è' cleanly without UTF-8 panic!
        assert_eq!(state.transcript_insert_text, "bonjour tr à tous");
        state.inline_insert_str("ès");
        assert_eq!(state.transcript_insert_text, "bonjour très à tous");

        // Ctrl+Left / Ctrl+Right word jumping across accents
        state.inline_set_caret(state.transcript_insert_text.chars().count(), false);
        state.inline_move_word_left(false);
        assert_eq!(state.inline_caret_char, 15); // "|tous"
        state.inline_move_word_left(false);
        assert_eq!(state.inline_caret_char, 13); // "|à tous"
        state.inline_move_word_left(false);
        assert_eq!(state.inline_caret_char, 8); // "|très à tous"
        state.inline_move_word_right(false);
        assert_eq!(state.inline_caret_char, 13); // "|à tous"

        // Shift selection + replacement
        state.inline_set_caret(8, false);
        state.inline_move_word_right(true); // selects "très "
        assert_eq!(state.inline_selected_text().as_deref(), Some("très "));
        state.inline_insert_str("cher ");
        assert_eq!(state.transcript_insert_text, "bonjour cher à tous");

        // Double-click word select (`inline_select_word_at`) & Ctrl+A (`inline_select_all`)
        state.inline_select_word_at(10); // inside "cher"
        assert_eq!(state.inline_selected_text().as_deref(), Some("cher"));
        state.inline_select_all();
        assert_eq!(
            state.inline_selected_text().as_deref(),
            Some("bonjour cher à tous")
        );
        assert!(state.inline_backspace());
        assert!(state.transcript_insert_text.is_empty());
        assert!(
            !state.inline_backspace(),
            "Backspace on already-empty buffer returns false so empty new draft closes cleanly"
        );

        // 2. Wrapped InlineInsertDraft segments, airy editorial rhythm (line_h=30, word_h=24, spacing=5.5, SilencePill=21), & hit-testing
        let long_fr = "bonjour à tous aujourd'hui nous allons découvrir cette fonctionnalité éditoriale";
        state.inline_insert_str(long_fr);
        let segs = crate::inspector_layout::wrap_inline_draft_segments(long_fr, 180.0, 220.0);
        assert!(segs.len() >= 2, "long French sentence must wrap across >= 2 segments");
        let mut rebuilt = String::new();
        let mut expect_start = 0usize;
        for (txt, _w, _nl, cs, ce) in &segs {
            assert_eq!(*cs, expect_start, "segments must be strictly contiguous");
            assert_eq!(*ce - *cs, txt.chars().count());
            rebuilt.push_str(txt);
            expect_start = *ce;
        }
        assert_eq!(expect_start, long_fr.chars().count());
        assert_eq!(rebuilt, long_fr);

        let lay = compute_editor_layout(&state, 1440.0, 900.0);
        let hint = lay
            .inspector_controls
            .iter()
            .find(|c| c.id == "tr.hint")
            .unwrap();
        assert_eq!(
            hint.label,
            "Click anywhere to place cursor & type · Double-click to fix spelling · Backspace cuts"
        );
        let draft_ctrls: Vec<_> = lay
            .inspector_controls
            .iter()
            .filter(|c| {
                matches!(
                    c.visual,
                    crate::ui_model::ControlVisual::InlineInsertDraft { busy: false, .. }
                )
            })
            .collect();
        assert!(draft_ctrls.len() >= 2);
        assert!((draft_ctrls[0].rect.height - 24.0).abs() < 0.1);
        assert!(
            ((draft_ctrls[1].rect.y - draft_ctrls[0].rect.y) - 30.0).abs() < 0.1,
            "transcript prose line_h must be 30.0 px (got {})",
            draft_ctrls[1].rect.y - draft_ctrls[0].rect.y
        );

        let prose_words: Vec<_> = lay
            .inspector_controls
            .iter()
            .filter(|c| matches!(c.visual, crate::ui_model::ControlVisual::ProseWord { .. }))
            .collect();
        assert!(prose_words.iter().all(|w| (w.rect.height - 24.0).abs() < 0.1));
        // Find two words on the same line ("le" and "monde") to verify 5.5 px airy word spacing
        let w_le = prose_words.iter().find(|w| w.label == "le").unwrap();
        let w_monde = prose_words.iter().find(|w| w.label == "monde").unwrap();
        if (w_le.rect.y - w_monde.rect.y).abs() < 1.0 {
            let gap = w_monde.rect.x - (w_le.rect.x + w_le.rect.width);
            assert!(
                (gap - 5.5).abs() < 0.2,
                "inter-word spacing must be 5.5 px (got {gap})"
            );
        }
        let sil = lay
            .inspector_controls
            .iter()
            .find(|c| matches!(c.visual, crate::ui_model::ControlVisual::SilencePill { .. }))
            .expect("silence chip must exist");
        assert!((sil.rect.height - 21.0).abs() < 0.1);

        // Hit-test proportional mid-word char offset (narrow vs wide chars)
        let test_rect = crate::ui_model::RectF {
            x: 100.0,
            y: 50.0,
            width: 80.0,
            height: 24.0,
        };
        assert_eq!(
            crate::ui_model::hit_test_inline_char_in_segment("bonjour", test_rect, 10, 100.0),
            10
        );
        let mid_c = crate::ui_model::hit_test_inline_char_in_segment("bonjour", test_rect, 10, 140.0);
        assert!((12..=15).contains(&mid_c), "mid-word click expected 12..=15, got {mid_c}");
        assert_eq!(
            crate::ui_model::hit_test_inline_char_in_segment("bonjour", test_rect, 10, 190.0),
            17
        );
        // Narrow 'iiii' vs wide 'MMMM': clicking at 35% width should already be past 'iiii' (index >= 4)!
        let nw_c = crate::ui_model::hit_test_inline_char_in_segment("iiiiMMMM", test_rect, 0, 128.0);
        assert!(nw_c >= 4, "narrow 'iiii' take <35% width so click lands at char >= 4 (got {nw_c})");

        // Close new draft and test 1-click purple word editing + non-destructive webcam toggle
        state.apply_panel_action(InspectorControlAction::CloseTranscriptInsertCard);

        // Create a real temp file for the generated webcam video so `is_file()` returns true
        let tmp_cam = std::env::temp_dir().join(format!(
            "os_r19_cam_{}.mp4",
            openscreen_core::store::next_unique_id("c")
        ));
        std::fs::write(&tmp_cam, b"fake mp4 bytes for unit test").unwrap();
        let tmp_cam_str = tmp_cam.to_string_lossy().into_owned();

        let outcome = crate::transcript_ops::splice_inserted_speech_clip(
            &mut state.doc,
            crate::transcript_ops::SpliceInsertedSpeechInput {
                text: "bonjour à tous".into(),
                provider: "fal".into(),
                voice_id: "mm_v1".into(),
                mode: openscreen_core::document::InsertedSpeechMode::Voice,
                webcam_mode: openscreen_core::document::InsertedWebcamMode::AnimatePip,
                clip_media_path: "synth_r19.mp4".into(),
                audio_path: Some("synth_r19.wav".into()),
                animated_webcam_path: Some(tmp_cam_str.clone()),
                duration_sec: 2.4,
                host_asset_id: Some("a1".into()),
                anchor_word_id: Some("w1".into()),
                side: crate::transcript_ops::InsertSpeechSide::After,
                caption_lane: "recording".into(),
                language: "fr".into(),
            },
        )
        .unwrap();

        // A click in an inserted word addresses the same sheet as its neighbors.
        let lay_synth = compute_editor_layout(&state, 1440.0, 900.0);
        let tous = lay_synth.inspector_controls.iter()
            .find(|c| c.label == "tous").expect("inserted word 'tous' must be laid out");
        let offset = crate::narration_view::offset(tous).unwrap();
        assert_eq!(tous.action, InspectorControlAction::Narration(crate::narration::Action::Place(offset)));
        let click = crate::ui_model::hit_test_inline_char_in_segment(
            &tous.label, tous.rect, offset, tous.rect.x + tous.rect.width * 0.5,
        );
        let sheet = crate::narration::Sheet::new(&state.doc);
        state.narration_place(&sheet, click, false);
        assert!(state.narration.focused && state.focused_input.is_none());
        assert!((offset+1..=offset+3).contains(&state.narration.caret));
        assert_eq!(state.doc.timeline.clips[sheet.piece(click).unwrap().clip].id, outcome.clip_id);

        // The separate clip editor still supports exiting to the prior word.
        assert!(state.begin_inline_edit_inserted_clip(&outcome.clip_id));
        state.inline_set_caret(0, false);
        assert!(state.exit_inline_edit_to_adjacent_normal_word(-1).is_some());
        assert!(state.focused_input.is_none());
        assert_eq!(state.selected_transcript_word_id.as_deref(), Some("w1"));

        // 4. Round 21: Pure SSOT — ZERO `Cam On/Off` / `tr.synthBar.*` buttons, inline prose delete
        //    + identical inline AI progress badge during update/regeneration (even if focus drops)!
        assert!(state.select_inserted_speech_clip(&outcome.clip_id));
        let lay_no_bar = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            !lay_no_bar.inspector_controls.iter().any(|c| c.id.starts_with("tr.synthBar.")),
            "top synthBar (badge / Cam On-Off / refresh / trash) must be completely removed"
        );
        // Header AI Settings shortcut hits OpenVoiceSettings
        let set_btn = lay_no_bar.inspector_settings_btn.expect("header AI Settings gear");
        let hit = crate::ui_model::hit_test_editor_ui(
            &state,
            &lay_no_bar,
            set_btn.x + set_btn.width * 0.5,
            set_btn.y + set_btn.height * 0.5,
        );
        assert_eq!(
            hit,
            Some(crate::ui_model::UiControlHit::PanelControl(
                InspectorControlAction::OpenVoiceSettings
            ))
        );

        // Old jobs have an explicit inline editor. Selecting the clip alone now
        // keeps the full sheet and never opens a generation draft.
        assert!(state.narration_panel());
        assert!(state.begin_inline_edit_inserted_clip(&outcome.clip_id));
        // Updating/regenerating an existing inserted clip renders the EXACT SAME inline AI badge
        // right inside the prose (`tr.inline.busy` + `tr.inline.cancel`) even when `focused_input` is None,
        // and Step 1/2 Generating NEVER falsely shows "Cloning voice…"
        state.focused_input = None;
        state.transcript_insert_busy = true;
        state.updating_inserted_clip_id = Some(outcome.clip_id.clone());
        state.transcript_insert_status = "Step 1/2 · Generating speech…".into();
        let lay_upd_gen = compute_editor_layout(&state, 1440.0, 900.0);
        let busy_gen = lay_upd_gen
            .inspector_controls
            .iter()
            .find(|c| c.id == "tr.inline.busy")
            .expect("updating an inserted clip must show inline busy badge right inside prose");
        assert_eq!(busy_gen.label, "✨ Generating…");
        assert!(lay_upd_gen.inspector_controls.iter().any(|c| c.id == "tr.inline.cancel"));

        state.transcript_insert_status = "Step 2/2 · Animating webcam lip-sync…".into();
        let lay_upd_cam = compute_editor_layout(&state, 1440.0, 900.0);
        let busy_cam = lay_upd_cam
            .inspector_controls
            .iter()
            .find(|c| c.id == "tr.inline.busy")
            .unwrap();
        assert_eq!(busy_cam.label, "✨ Animating webcam…");

        state.transcript_insert_busy = false;
        state.updating_inserted_clip_id = None;
        state.transcript_insert_status.clear();
        let _ = std::fs::remove_file(&tmp_cam);

        // 5. Voice & Lip-Sync dialog renders clear Webcam Lip-Sync section, Resolution, & Sync Mode controls
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = crate::ui_model::SettingsTab::VoiceLipSync;
        let dlg_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(dlg_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.div.webcam"));
        assert!(dlg_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.webcamHdr" && c.label == "Webcam Lip-Sync"));
        assert!(dlg_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.res.480p"));
        assert!(dlg_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.res.720p" && c.active));
        assert!(dlg_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.res.1080p"));
        assert!(dlg_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.sync.bounce" && c.active));
        assert!(dlg_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.sync.loop"));
        assert!(dlg_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.sync.cut_off"));
        assert!(dlg_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.syncHint" && c.label.contains("forward & back")));

        // Hovering Sync Mode & Resolution controls inside AI Settings resolves crisp tooltips,
        // while hovering editor controls behind the modal backdrop remains suppressed!
        for (cid, needle) in [
            ("dlg.set.tts.sync.bounce", "Bounce"),
            ("dlg.set.tts.sync.loop", "Loop"),
            ("dlg.set.tts.sync.cut_off", "Cut off"),
            ("dlg.set.tts.res.480p", "480p"),
            ("dlg.set.tts.res.720p", "720p"),
            ("dlg.set.tts.res.1080p", "1080p"),
        ] {
            let ctrl = dlg_lay.dialog_controls.iter().find(|c| c.id == cid).unwrap();
            let tip = crate::ui_model::resolve_editor_tooltip(
                &state,
                &dlg_lay,
                ctrl.rect.x + ctrl.rect.width * 0.5,
                ctrl.rect.y + ctrl.rect.height * 0.5,
            )
            .unwrap_or_else(|| panic!("expected hover tooltip for {cid}"));
            assert!(tip.text.contains(needle), "tooltip for {cid} was: {}", tip.text);
        }
        assert!(
            crate::ui_model::resolve_editor_tooltip(
                &state,
                &dlg_lay,
                dlg_lay.undo_btn.x + 4.0,
                dlg_lay.undo_btn.y + 4.0,
            )
            .is_none(),
            "background editor buttons must NOT leak tooltips while Settings dialog is open"
        );

        // Selecting Resolution & Sync Mode updates state + inline hint + persists cleanly
        state.apply_panel_action(InspectorControlAction::SelectFalVideoResolution("1080p".into()));
        state.apply_panel_action(InspectorControlAction::SelectFalLipsyncMode("cut_off".into()));
        assert_eq!(state.fal_video_resolution, "1080p");
        assert_eq!(state.fal_lipsync_mode, "cut_off");
        let cut_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(cut_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.syncHint" && c.label.contains("shorter duration")));
        let persisted = state.to_persisted_settings();
        assert_eq!(persisted.tts_audio_config.fal_video_resolution, "1080p");
        assert_eq!(persisted.tts_audio_config.fal_lipsync_mode, "cut_off");

        // Pipeline A (existing webcam) isolates Video-to-Video Sync Lipsync from Pipeline B photo
        // avatars: a legacy persisted "omnihuman-v1.5" normalizes cleanly to Sync Lipsync v2 and
        // keeps Resolution + Sync Mode visible.
        state.apply_panel_action(InspectorControlAction::SelectFalVideoModel("omnihuman-v1.5".into()));
        let av_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(av_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.res.1080p" && c.active));
        assert!(av_lay.dialog_controls.iter().any(|c| {
            c.id == "dlg.set.tts.falVideoModel" && c.value_label.contains("Sync Lipsync v2 (Default)")
        }));
        assert!(av_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.sync.cut_off" && c.active));
    }

    #[test]
    fn avatar_capture_devices_and_error_in_settings() {
        use crate::ui_model::{DropdownKind, SettingsTab};

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "fr");
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = SettingsTab::VoiceLipSync;
        state.rec_cam_devices = vec!["Camera A".into(), "Camera B".into()];
        state.rec_cam_device_ids = vec!["cam-a".into(), "cam-b".into()];
        state.rec_mic_devices = vec!["Default".into(), "USB Mic".into()];
        state.rec_mic_device_ids = vec![String::new(), "usb".into()];
        state.apply_panel_action(InspectorControlAction::SelectRecMicDevice(1));
        state.apply_panel_action(InspectorControlAction::SelectRecCamDevice(1));
        assert_eq!(state.rec_preferred_cam_id.as_deref(), Some("cam-b"));
        assert_eq!(state.rec_preferred_mic_id.as_deref(), Some("usb"));
        state.avatar_capture_error = true;
        state.avatar_status_msg = "Microphone indisponible".into();
        let lay = compute_editor_layout(&state, 1280.0, 720.0);
        let control = |id: &str| lay.dialog_controls.iter().find(|c| c.id == id).unwrap();
        let error = control("dlg.set.av.captureError");
        assert!(error.active && error.label == state.avatar_status_msg);
        assert!(error.rect.y + error.rect.height <= control("dlg.set.av.camera").rect.y);
        for (id, name, kind) in [
            ("dlg.set.av.camera", "Camera B", DropdownKind::RecCamDevice),
            ("dlg.set.av.mic", "USB Mic", DropdownKind::RecMicDevice),
        ] {
            let c = control(id);
            assert_eq!(c.action, InspectorControlAction::OpenDropdown(kind));
            assert!(c.value_label.contains(name));
            let menu = state.build_dropdown_for_kind(kind, c.rect).unwrap();
            assert!(menu.items[1].checked && menu.items[1].label == name);
        }
        state.avatar_capture_recording = true;
        let live = compute_editor_layout(&state, 1280.0, 720.0);
        assert!(!live.dialog_controls.iter().any(|c| matches!(
            c.id.as_str(),
            "dlg.set.av.camera" | "dlg.set.av.mic" | "dlg.set.av.captureError"
        )));
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn voice_lipsync_settings_include_local_reference_and_preserve_legacy_profiles() {
        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = crate::ui_model::SettingsTab::VoiceLipSync;
        let lay = compute_editor_layout(&state, 1440.0, 900.0);

        assert_eq!(lay.dialog_controls.iter().filter(|c| c.id.starts_with("dlg.set.tab.")).count(), 6);
        for old in ["avatars", "tts-heygen"] {
            let tab: crate::ui_model::SettingsTab = serde_json::from_value(serde_json::json!(old)).unwrap();
            assert_eq!(tab, state.settings_tab);
        }
        let expected_tabs = [
            ("dlg.set.tab.mcp", "MCP"),
            ("dlg.set.tab.chat", "ACP Harness"),
            ("dlg.set.tab.transcription", "Transcription"),
            ("dlg.set.tab.voice", "Voice, Lip-Sync & Translation"),
            ("dlg.set.tab.sharing", "Sharing"),
            ("dlg.set.tab.hotkeys", "Hotkeys"),
        ];
        let mut prev_right = -1.0_f32;
        for (tid, lbl) in expected_tabs {
            let tab = lay
                .dialog_controls
                .iter()
                .find(|c| c.id == tid)
                .unwrap_or_else(|| panic!("missing Settings tab {tid}"));
            assert_eq!(tab.label, lbl);
            assert!(
                tab.rect.x > prev_right,
                "tab {tid} ({}) must sit strictly right of previous tab ({prev_right})",
                tab.rect.x
            );
            prev_right = tab.rect.x + tab.rect.width;
        }

        for name in [
            "av.preview", "av.rec", "av.importVoice", "av.camera", "av.mic",
            "tts.falVoiceModel", "tts.falVideoModel", "tts.res.720p",
        ] {
            assert!(lay.dialog_controls.iter().any(|c| c.id == format!("dlg.set.{name}")));
        }
        assert!(!lay.dialog_controls.iter().any(|c|
            matches!(c.id.as_str(),"dlg.set.av.importPhoto" | "dlg.set.av.model" | "dlg.set.av.genHdr" | "dlg.set.tab.avatars")
            || c.id.starts_with("dlg.set.av.res.")));
        assert!(lay.dialog_controls.iter().any(|c| c.id == "dlg.set.av.rec" && c.label.contains("10s")));

        // All controls in the combined view must be disjoint.
        let av_ctrls: Vec<_> = lay
            .dialog_controls
            .iter()
            .filter(|c| c.id.starts_with("dlg.set.av.") || c.id.starts_with("dlg.set.tts."))
            .collect();
        for i in 0..av_ctrls.len() {
            for j in (i + 1)..av_ctrls.len() {
                let a = av_ctrls[i].rect;
                let b = av_ctrls[j].rect;
                let ox = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
                let oy = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
                assert!(
                    ox <= 0.5 || oy <= 0.5,
                    "Avatars tab controls `{}` and `{}` overlap ({ox:.1}x{oy:.1})",
                    av_ctrls[i].id,
                    av_ctrls[j].id
                );
            }
        }

        // The recording duration is also visible in the tooltip.
        let rec_c = lay.dialog_controls.iter().find(|c| c.id == "dlg.set.av.rec").unwrap();
        let rec_tip = crate::ui_model::resolve_editor_tooltip(
            &state,
            &lay,
            rec_c.rect.x + 12.0,
            rec_c.rect.y + 12.0,
        )
        .expect("Record Avatar button must expose tooltip");
        assert!(rec_tip.text.contains("10s"));

        // 3. Guided recording state swaps Record -> Stop & Save + Cancel, hides imports, renders on D2D
        state.avatar_capture_recording = true;
        state.avatar_capture_elapsed_sec = 7.4;
        let lay_rec = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_rec.dialog_controls.iter().any(|c| c.id == "dlg.set.av.stop"));
        assert!(lay_rec.dialog_controls.iter().any(|c| c.id == "dlg.set.av.cancel"));
        assert!(!lay_rec.dialog_controls.iter().any(|c| c.id == "dlg.set.av.rec"));
        assert!(!lay_rec.dialog_controls.iter().any(|c| c.id == "dlg.set.av.importPhoto"));
        assert!(!lay_rec.dialog_controls.iter().any(|c| c.id == "dlg.set.av.importVoice"));
        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new().expect("GPU init");
        let _ = pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Direct2D render of Avatars Studio recording frame failed");

        // A legacy portrait and voice alone do not provide motion for lip-sync.
        state.avatar_capture_recording = false;
        let tmp_dir = std::env::temp_dir().join(format!("os_av_ready_ui_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let p_png = tmp_dir.join("portrait.png");
        let p_wav = tmp_dir.join("voice.wav");
        let png_bytes = crate::avatar_store::encode_bgra_to_png(8, 8, &[180u8; 256]).unwrap();
        std::fs::write(&p_png, &png_bytes).unwrap();
        std::fs::write(&p_wav, b"RIFF\x24\x00\x00\x00WAVEfmt ").unwrap();
        state.avatar_profile.portrait_path = Some(p_png.to_string_lossy().into_owned());
        state.avatar_profile.voice_sample_path = Some(p_wav.to_string_lossy().into_owned());
        state.avatar_profile.voice_duration_sec = Some(15.0);

        let legacy = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(legacy.dialog_controls.iter().any(|c| c.id == "dlg.set.av.hdr" && !c.active && c.value_label == "Video missing"));
        let video = tmp_dir.join("sample.mp4");
        std::fs::write(&video, [7;100]).unwrap();
        state.avatar_profile.video_sample_path = Some(video.to_string_lossy().into_owned());
        let lay_ready = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_ready.dialog_controls.iter().any(|c| c.id == "dlg.set.av.hdr" && c.active));
        assert!(lay_ready.dialog_controls.iter().any(|c| c.id == "dlg.set.av.rec" && !c.active));
        assert!(lay_ready.dialog_controls.iter().any(|c| c.id == "dlg.set.av.clear"));
        assert!(!lay_ready.dialog_controls.iter().any(|c| c.id == "dlg.set.av.script"));
        assert!(!lay_ready.dialog_controls.iter().any(|c| c.id == "dlg.set.av.importPhoto"));
        assert!(!lay_ready.dialog_controls.iter().any(|c| c.id == "dlg.set.av.importVoice"));
        let ready_ctrls: Vec<_> = lay_ready
            .dialog_controls
            .iter()
            .filter(|c| c.id.starts_with("dlg.set.av."))
            .collect();
        for i in 0..ready_ctrls.len() {
            for j in (i + 1)..ready_ctrls.len() {
                let a = ready_ctrls[i].rect;
                let b = ready_ctrls[j].rect;
                let ox = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
                let oy = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
                assert!(
                    ox <= 0.5 || oy <= 0.5,
                    "Ready state Avatars controls `{}` and `{}` overlap ({ox:.1}x{oy:.1})",
                    ready_ctrls[i].id,
                    ready_ctrls[j].id
                );
            }
        }
        let _ = pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Direct2D render of Avatars Studio Ready frame failed");
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn camera_layout_keeps_existing_sources_and_moves_generation_to_transcript() {
        let mut state = EditorPilotState::new(
            crate::ui_model::create_demo_project_document(),
            crate::theme::ThemeMode::Dark,
            "en",
        );
        state.facet = crate::ui_model::InspectorFacet::Layout;
        state.cam_layout_preset = crate::ui_model::CamLayoutPreset::NoWebcam;

        let lay_empty = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!lay_empty.inspector_controls.iter().any(|c| c.id.starts_with("lay.av.")));
        state.apply_panel_action(InspectorControlAction::OpenAvatarStudioSettings);
        assert_eq!(state.dialog, ActiveDialog::Settings);
        assert_eq!(state.settings_tab, crate::ui_model::SettingsTab::VoiceLipSync);
        state.dialog = ActiveDialog::None;

        // Having a profile should not revive the old paid generation buttons.
        let tmp_dir = std::env::temp_dir().join(format!("os_lay_av_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let p_png = tmp_dir.join("portrait.png");
        let png = crate::avatar_store::encode_bgra_to_png(8, 8, &[200u8; 256]).unwrap();
        std::fs::write(&p_png, &png).unwrap();
        state.avatar_profile.portrait_path = Some(p_png.to_string_lossy().into_owned());

        let lay_audio = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!lay_audio.inspector_controls.iter().any(|c| c.id.starts_with("lay.av.")));
        state.facet = crate::ui_model::InspectorFacet::Transcript;
        let sheet = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(sheet.inspector_controls.iter().any(|c|
            c.action == InspectorControlAction::Narration(crate::narration::Action::Generate)));
        state.facet = crate::ui_model::InspectorFacet::Layout;

        // Even old projects with two sources have a single camera workflow in Transcript.
        if let Some(asset) = state.doc.assets.first_mut() {
            let mut cam = openscreen_core::document::AxcutCameraTrack {
                source_path: "filmed_cam.mp4".into(),
                visible: true,
                ..Default::default()
            };
            cam.set_avatar_source(
                "avatar_cam.mp4".into(),
                Some("avatar_voice.wav".into()),
                Some(1920),
                Some(1080),
            );
            asset.camera_track = Some(cam);
        }
        let both = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(!both.inspector_controls.iter().any(|c| c.id.starts_with("lay.av.")));
        assert_eq!(state.doc.assets[0].effective_audio_source_path(), "avatar_voice.wav");

        // 4. Round 24: Stage parser + engaging Studio Progress Card rendering & non-overlap
        assert_eq!(
            EditorPilotState::parse_avatar_gen_stage("[3/5] Uploading portrait & speech…"),
            (Some((3, 5)), "Uploading portrait & speech…")
        );
        assert_eq!(
            EditorPilotState::parse_avatar_gen_stage("Plain message"),
            (None, "Plain message")
        );
        state.layout_avatar_busy = true;
        state.layout_avatar_from_script = true;
        state.layout_avatar_step = 4;
        state.layout_avatar_total_steps = 5;
        state.layout_avatar_progress = "Rendering avatar on fal.ai (IN_PROGRESS)…".into();
        let lay_busy = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_busy.inspector_controls.iter().any(|c| c.id == "lay.av.progressCard"));
        assert!(lay_busy.inspector_controls.iter().any(|c| c.id == "lay.av.cancel"));
        let busy_ctrls: Vec<_> = lay_busy
            .inspector_controls
            .iter()
            .filter(|c| c.id.starts_with("lay.av."))
            .collect();
        for i in 0..busy_ctrls.len() {
            for j in (i + 1)..busy_ctrls.len() {
                let a = busy_ctrls[i].rect;
                let b = busy_ctrls[j].rect;
                let ox = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
                let oy = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
                assert!(
                    ox <= 0.5 || oy <= 0.5,
                    "Busy avatar controls `{}` and `{}` overlap ({ox:.1}x{oy:.1})",
                    busy_ctrls[i].id,
                    busy_ctrls[j].id
                );
            }
        }
        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new().expect("GPU init");
        let _ = pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Direct2D render of Camera layout AI Avatar progress card failed");
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn selected_speed_accepts_french_decimals_and_keeps_other_regions_intact() {
        use crate::ui_model::{InputFocusTarget, InspectorControlAction};
        use openscreen_core::document::AxcutRange;
        let mut state = EditorPilotState::new(
            crate::ui_model::create_demo_project_document(),
            crate::theme::ThemeMode::Dark,
            "fr",
        );
        state.doc.timeline.speed_ranges = vec![
            AxcutRange { start_sec: 1., end_sec: 3., reason: "1.5x".into() },
            AxcutRange { start_sec: 5., end_sec: 7., reason: "2x".into() },
        ];
        state.selected_id = Some("speed_0".into());
        let target = InputFocusTarget::SpeedMultiplier;
        assert_eq!(state.text_buffer_for(target).as_deref(), Some("1,5"));
        state.focus_text_input(target, None, false);
        assert!(state.text_insert_str("1,125"));
        assert_eq!(state.selected_speed(), Some(1.5));
        state.finish_speed_input(true);
        assert_eq!(state.selected_speed(), Some(1.13));
        assert_eq!(state.doc.timeline.speed_ranges[1].reason, "2x");
        for (text, commit) in [("0,5", false), ("0", true), ("16,01", true), ("NaN", true)] {
            state.focus_text_input(target, Some(0), false);
            state.text_insert_str(text);
            state.finish_speed_input(commit);
            assert_eq!(state.selected_speed(), Some(1.13));
        }
        state.apply_panel_action(InspectorControlAction::SetSpeedMultiplier(0.5));
        assert_eq!(state.selected_speed(), Some(0.5));
        state.undo().unwrap();
        assert_eq!(state.selected_speed(), Some(1.13));
        state.focus_text_input(target, None, false);
        state.text_insert_str("16x");
        state.finish_speed_input(true);
        assert_eq!(state.selected_speed(), Some(16.0));
        assert_eq!(state.doc.timeline.speed_ranges[1].reason, "2x");
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn round23b_native_textarea_ibeam_caret_selection_and_directwrite_hit_test() {
        let mut state = EditorPilotState::new(
            crate::ui_model::create_demo_project_document(),
            crate::theme::ThemeMode::Dark,
            "en",
        );
        state.facet = crate::ui_model::InspectorFacet::Layout;
        state.cam_layout_preset = crate::ui_model::CamLayoutPreset::NoWebcam;

        let tmp_dir = std::env::temp_dir().join(format!("os_txt_eng_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let p_png = tmp_dir.join("portrait.png");
        let png = crate::avatar_store::encode_bgra_to_png(8, 8, &[200u8; 256]).unwrap();
        std::fs::write(&p_png, &png).unwrap();
        state.avatar_profile.portrait_path = Some(p_png.to_string_lossy().into_owned());

        // Open AI Chat sidebar and verify I-beam cursor over multiline `ChatInput` composer
        state.chat_open = true;
        state.ime.committed = "Bonjour OpenScreen natif\nLigne deux".into();
        state.focus_text_input(
            crate::ui_model::InputFocusTarget::ChatInput,
            None,
            false,
        );
        let lay = compute_editor_layout(&state, 1440.0, 900.0);
        let chat_r = lay.chat_input_rect;
        let cur = crate::ui_model::resolve_editor_cursor(
            &state,
            &lay,
            chat_r.x + 20.0,
            chat_r.y + 18.0,
        );
        assert_eq!(
            cur,
            crate::ui_model::NativeCursorKind::TextIbeam,
            "hovering multiline AI Chat composer MUST show I-beam cursor"
        );

        // Word selection, cut, mid-string caret insert, Shift+Arrows, Home/End, Ctrl+A
        state.text_select_word_at(10); // inside "OpenScreen"
        assert_eq!(state.text_selected_slice().as_deref(), Some("OpenScreen"));
        assert_eq!(state.text_cut().as_deref(), Some("OpenScreen"));
        assert_eq!(state.ime.committed, "Bonjour  natif\nLigne deux");
        assert!(state.text_insert_str("Studio"));
        assert_eq!(state.ime.committed, "Bonjour Studio natif\nLigne deux");

        state.text_move_home(false);
        assert_eq!(state.text_caret_clamped(), 0);
        state.text_move_right(true, true); // Shift+Ctrl+Right selects "Bonjour "
        assert_eq!(state.text_selected_slice().as_deref(), Some("Bonjour "));
        assert!(state.text_delete_forward(false));
        assert_eq!(state.ime.committed, "Studio natif\nLigne deux");

        state.text_select_all();
        assert_eq!(
            state.text_selected_slice().as_deref(),
            Some("Studio natif\nLigne deux")
        );

        // DirectWrite hit-testing + vertical line movement + D2D render with active selection
        let geom = crate::ui_model::find_editable_text_box_at(
            &state,
            &lay,
            chat_r.x + 20.0,
            chat_r.y + 18.0,
        )
        .expect("find_editable_text_box_at must resolve chat_input_rect");
        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new().expect("GPU init");
        let hit_start = pipeline.hit_test_text_box(
            &state.ime.committed,
            &state.locale,
            geom,
            geom.inner_rect.x + 1.0,
            geom.inner_rect.y + 4.0,
        );
        let hit_end = pipeline.hit_test_text_box(
            &state.ime.committed,
            &state.locale,
            geom,
            geom.inner_rect.x + geom.inner_rect.width - 2.0,
            geom.inner_rect.y + geom.inner_rect.height - 2.0,
        );
        assert!(
            hit_start < hit_end && hit_end == state.ime.committed.chars().count(),
            "DirectWrite hit_test_text_box must distinguish start ({hit_start}) vs end ({hit_end})"
        );
        let moved_down = pipeline.move_caret_vertical(
            &state.ime.committed,
            &state.locale,
            geom,
            2,
            1,
        );
        assert!(
            moved_down > 12,
            "move_caret_vertical down from line 1 must land on line 2 (got {moved_down})"
        );
        let _ = pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Direct2D render of highlighted native textarea failed");
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn round20_multi_clip_trim_pill_renders_at_raw_timeline_not_source_offset() {
        use openscreen_core::document::{AxcutClip, AxcutTrimRange, RegionOrigin};
        let mut state = EditorPilotState::new(
            crate::ui_model::create_demo_project_document(),
            crate::theme::ThemeMode::Dark,
            "en",
        );
        // Clip 1: [0..4] (src 0..4), Clip 2: [4..10] (src 0..6 of a second asset)
        state.doc.timeline.clips = vec![
            AxcutClip {
                id: "c1".into(),
                asset_id: "asset_screen_1".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(4.0),
                timeline_start_sec: 0.0,
                timeline_end_sec: 4.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::System,
                reason: "c1".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            },
            AxcutClip {
                id: "c2".into(),
                asset_id: "asset_screen_2".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(6.0),
                timeline_start_sec: 4.0,
                timeline_end_sec: 10.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::System,
                reason: "c2".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            },
        ];
        // Trim on clip 2 at SOURCE [1.0..2.5] -> RAW ruler [5.0..6.5] (NOT [1.0..2.5]!)
        state.doc.timeline.trim_ranges = vec![AxcutTrimRange {
            id: "tr_c2".into(),
            asset_id: "asset_screen_2".into(),
            clip_id: Some("c2".into()),
            start_sec: 1.0,
            end_sec: 2.5,
            reason: "cut on clip 2".into(),
            origin: RegionOrigin::User,
        }];
        let lay = compute_editor_layout(&state, 1440.0, 900.0);
        let c2_pill = lay
            .pills
            .iter()
            .find(|p| p.kind == crate::ui_model::TimelinePillKind::Clip && p.id == "c2")
            .expect("clip 2 pill");
        let tr_pill = lay
            .pills
            .iter()
            .find(|p| p.kind == crate::ui_model::TimelinePillKind::Trim && p.id == "tr_c2")
            .expect("trim pill");
        assert!(
            tr_pill.rect.x > c2_pill.rect.x,
            "trim on clip 2 (source 1.0..2.5 = RAW 5.0..6.5) must render inside clip 2 (x={}), got x={}",
            c2_pill.rect.x,
            tr_pill.rect.x
        );
        let parts = openscreen_core::timeline::pills::trim_fragments(
            &state.doc.timeline.clips,
            &state.doc.timeline.trim_ranges[0],
            openscreen_core::timeline::SpanBounds { start: 5.0, end: 6.5 },
        );
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].clip_id.as_deref(), Some("c2"));
        assert_eq!(parts[0].asset_id, "asset_screen_2");
        assert!((parts[0].start_sec - 1.0).abs() < 1e-6);
        assert!((parts[0].end_sec - 2.5).abs() < 1e-6);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn round26_avatar_script_studio_modal_pills_dynamic_resize_drag_and_inline_insertion()
    {
        let mut state = EditorPilotState::new(
            crate::ui_model::create_demo_project_document(),
            crate::theme::ThemeMode::Dark,
            "en",
        );

        // PART A: A single paragraph can span three clips including one insertion
        let first_clip = state.doc.timeline.clips[0].clone();
        let mid_word_id = state
            .doc
            .transcripts
            .iter()
            .find(|t| t.asset_id == first_clip.asset_id)
            .and_then(|t| t.words.get(t.words.len() / 2))
            .map(|w| w.id.clone())
            .expect("demo transcript middle word");
        let splice = crate::transcript_ops::splice_inserted_speech_clip(
            &mut state.doc,
            crate::transcript_ops::SpliceInsertedSpeechInput {
                text: "Quick missing point inserted here".into(),
                provider: "fal".into(),
                voice_id: "qwen3-tts-1.7b".into(),
                mode: openscreen_core::document::InsertedSpeechMode::Voice,
                webcam_mode: openscreen_core::document::InsertedWebcamMode::HideWebcam,
                clip_media_path: "synth_insert.mp4".into(),
                audio_path: None,
                animated_webcam_path: None,
                duration_sec: 2.8,
                host_asset_id: Some(first_clip.asset_id.clone()),
                anchor_word_id: Some(mid_word_id),
                side: crate::transcript_ops::InsertSpeechSide::After,
                caption_lane: "en".into(),
                language: "en".into(),
            },
        )
        .unwrap();
        assert_eq!(state.doc.timeline.clips.len(), 3);
        state.facet = crate::ui_model::InspectorFacet::Transcript;
        let lay_tr = compute_editor_layout(&state, 1440.0, 900.0);
        let controls = &lay_tr.inspector_controls;
        assert!(!controls.iter().any(|c| c.id.starts_with("tr.clipHdr.")));
        let sheet = crate::narration::Sheet::new(&state.doc);
        for (index, clip) in state.doc.timeline.clips.iter().enumerate() {
            let piece = sheet.pieces.iter().find(|p| p.clip == index && p.has_text).unwrap();
            let word = controls.iter().find(|c| crate::narration_view::offset(c) == Some(piece.range.start)).unwrap();
            assert_eq!(word.label, sheet.slice(piece.range.clone()));
            let hold = controls.iter().any(|c| c.id == format!("tr.hold.{}",piece.range.start));
            assert_eq!(hold, clip.id == splice.clip_id);
        }
        assert!(!sheet.pieces.iter().any(|p| p.clip == 1 && p.gap()),
            "Inserted clip must not add trailing silence");
    }

    #[test]
    fn wave3_p0_1_annotation_inspector_all_types_and_undo() {
        use crate::ui_model::{
            compute_editor_layout, create_demo_project_document, EditorPilotState,
            InputFocusTarget, InspectorControlAction,
        };
        use openscreen_core::document::{
            AnnotationType, ArrowDirection, BlurShape, BlurType, TextAnimationKind,
        };
        use openscreen_core::scene::{build_scene_description, SceneOutput};

        let mut state =
            EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en-US");
        let ann_id = state.doc.annotations[0].id.clone();
        state.selected_id = Some(ann_id.clone());
        state.inspector_open = true;

        // Text type controls
        let lay_text = compute_editor_layout(&state, 1280.0, 800.0);
        for required_id in [
            "sel.ann.type.text",
            "sel.ann.type.figure",
            "sel.ann.type.blur",
            "sel.ann.type.image",
            "sel.ann.text",
            "sel.ann.color.0",
            "sel.ann.plate.none",
            "sel.ann.plate.dark",
            "sel.ann.plate.light",
            "sel.ann.anim.none",
            "sel.ann.anim.fade",
            "sel.ann.anim.rise",
            "sel.ann.anim.pop",
            "sel.ann.anim.slide",
            "sel.ann.anim.typewriter",
            "sel.ann.anim.pulse",
            "sel.delete",
        ] {
            assert!(
                lay_text.inspector_controls.iter().any(|c| c.id == required_id),
                "Annotation Text inspector missing `{required_id}`"
            );
        }

        // Editable text input updates doc + scene_dirty + supports Undo
        state.focus_text_input(InputFocusTarget::AnnotationText, None, true);
        state.scene_dirty = false;
        state.text_insert_str("Hello Wave 3");
        assert_eq!(state.doc.annotations[0].content, "Hello Wave 3");
        assert_eq!(
            state.doc.annotations[0].text_content.as_deref(),
            Some("Hello Wave 3")
        );
        assert!(state.scene_dirty);
        assert!(state.undo().is_some());
        assert_ne!(state.doc.annotations[0].content, "Hello Wave 3");

        // Font size, color, dark/light plate, animation
        state.apply_panel_action(InspectorControlAction::SetAnnotationFontSize(48.0));
        state.apply_panel_action(InspectorControlAction::SetAnnotationBgPlate("light"));
        state.apply_panel_action(InspectorControlAction::SetAnnotationTextAnimation(
            TextAnimationKind::Pop,
        ));
        assert_eq!(state.doc.annotations[0].style.font_size, 48.0);
        assert_eq!(
            state.doc.annotations[0].style.background_color,
            "rgba(255, 255, 255, 0.85)"
        );
        assert_eq!(
            state.doc.annotations[0].style.text_animation,
            Some(TextAnimationKind::Pop)
        );

        // Arrow (Figure) type
        state.apply_panel_action(InspectorControlAction::SetAnnotationType(
            AnnotationType::Figure,
        ));
        let lay_arrow = compute_editor_layout(&state, 1280.0, 800.0);
        for required_id in [
            "sel.ann.dir.up",
            "sel.ann.dir.down",
            "sel.ann.dir.left",
            "sel.ann.dir.right",
            "sel.ann.dir.nw",
            "sel.ann.dir.ne",
            "sel.ann.dir.sw",
            "sel.ann.dir.se",
            "sel.ann.arrowColor.0",
            "sel.ann.strokeWidth",
        ] {
            assert!(
                lay_arrow.inspector_controls.iter().any(|c| c.id == required_id),
                "Annotation Arrow inspector missing `{required_id}`"
            );
        }
        state.scene_dirty = false;
        state.apply_panel_action(InspectorControlAction::SetAnnotationArrowDirection(
            ArrowDirection::UpRight,
        ));
        state.apply_panel_action(InspectorControlAction::SetAnnotationArrowColor("#ef4444"));
        state.apply_panel_action(InspectorControlAction::SetAnnotationArrowStrokeWidth(10.0));
        assert!(state.scene_dirty);
        let fg = state.doc.annotations[0].figure_data.as_ref().unwrap();
        assert_eq!(fg.arrow_direction, ArrowDirection::UpRight);
        assert_eq!(fg.color, "#ef4444");
        assert_eq!(fg.stroke_width, 10.0);

        // Blur type
        state.apply_panel_action(InspectorControlAction::SetAnnotationType(
            AnnotationType::Blur,
        ));
        let lay_blur = compute_editor_layout(&state, 1280.0, 800.0);
        for required_id in [
            "sel.ann.blurType.smooth",
            "sel.ann.blurType.mosaic",
            "sel.ann.blurShape.rectangle",
            "sel.ann.blurShape.oval",
        ] {
            assert!(
                lay_blur.inspector_controls.iter().any(|c| c.id == required_id),
                "Annotation Blur inspector missing `{required_id}`"
            );
        }
        state.apply_panel_action(InspectorControlAction::SetAnnotationBlurType(BlurType::Blur));
        state.apply_panel_action(InspectorControlAction::SetAnnotationBlurShape(
            BlurShape::Oval,
        ));
        let bd = state.doc.annotations[0].blur_data.as_ref().unwrap();
        assert_eq!(bd.kind, BlurType::Blur);
        assert_eq!(bd.shape, BlurShape::Oval);

        // Every type can be animated; a blur only fades.
        let animations = |lay: &crate::ui_model::EditorLayout| -> Vec<String> {
            lay.inspector_controls
                .iter()
                .filter_map(|c| c.id.strip_prefix("sel.ann.anim.").map(str::to_owned))
                .collect()
        };
        assert_eq!(animations(&lay_arrow), ["none", "fade", "rise", "pop", "slide", "pulse"]);
        assert_eq!(animations(&lay_blur), ["none", "fade"]);

        // Image type + Scene projection
        state.apply_panel_action(InspectorControlAction::SetAnnotationType(
            AnnotationType::Image,
        ));
        let lay_img = compute_editor_layout(&state, 1280.0, 800.0);
        assert!(lay_img.inspector_controls.iter().any(|c| c.id == "sel.ann.imgPick"));
        state.apply_panel_action(InspectorControlAction::SetAnnotationImagePath(
            r"C:\tmp\badge.png".into(),
        ));
        assert_eq!(
            state.doc.annotations[0].image_content.as_deref(),
            Some(r"C:\tmp\badge.png")
        );
        let scene = build_scene_description(
            &state.doc,
            SceneOutput {
                width: 1280,
                height: 720,
                fps: Some(30.0),
            },
        );
        assert!(scene
            .annotations
            .iter()
            .any(|a| a.kind == "image" && a.image_path.as_deref() == Some(r"C:\tmp\badge.png")));
    }

    #[test]
    fn wave3_p1_4_zoom_fourth_preset_never_blank() {
        use crate::ui_model::{
            compute_editor_layout, create_demo_project_document, EditorPilotState,
        };

        let mut state =
            EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en-US");
        state.selected_id = Some(state.doc.zoom_ranges[0].id.clone());
        state.doc.zoom_ranges[0].depth = 2;
        state.doc.zoom_ranges[0].custom_scale = None;
        state.inspector_open = true;

        let lay = compute_editor_layout(&state, 1280.0, 800.0);
        let fourth = lay
            .inspector_controls
            .iter()
            .find(|c| c.id == "sel.zoom.5")
            .expect("4th zoom preset button");
        assert_eq!(fourth.label, "3.5×");
        assert!(!fourth.label.is_empty());

        state.doc.zoom_ranges[0].custom_scale = Some(2.75);
        let lay_custom = compute_editor_layout(&state, 1280.0, 800.0);
        let fourth_custom = lay_custom
            .inspector_controls
            .iter()
            .find(|c| c.id == "sel.zoom.5")
            .expect("4th zoom preset button with custom scale");
        assert_eq!(fourth_custom.label, "3.5×");
        assert!(!fourth_custom.active);
        let hdr_custom = lay_custom
            .inspector_controls
            .iter()
            .find(|c| c.id == "sel.zoom.lvlHdr")
            .expect("zoom level header with custom scale");
        assert_eq!(hdr_custom.value_label, "2.8×");
    }

    #[test]
    fn wave3_p1_2_chat_acp_wizard_fits_cleanly_above_composer_at_1024x768() {
        use crate::ui_model::{
            compute_editor_layout, create_demo_project_document, EditorPilotState,
        };

        let mut state =
            EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en-US");
        state.chat_open = true;
        state.acp.config.harness_id = None;
        state.acp.phase = crate::acp_ui::AcpConnectionPhase::Disconnected;
        assert!(state.acp.should_show_wizard());

        for (w, h) in [(1024.0_f32, 768.0_f32), (1024.0_f32, 720.0_f32)] {
            let lay = compute_editor_layout(&state, w, h);
            let feed_bottom = lay.chat_messages_rect.y + lay.chat_messages_rect.height;
            assert!(
                feed_bottom <= lay.chat_input_rect.y,
                "At {w}x{h} wizard feed ({feed_bottom}) must sit strictly above chat_input_rect ({})",
                lay.chat_input_rect.y
            );
            assert!(lay.chat_controls.iter().any(|c| c.id == "chat.wiz.card.opencode"));
            assert!(lay.chat_controls.iter().any(|c| c.id == "chat.wiz.connect"));
            assert!(lay.chat_controls.iter().any(|c| c.id == "chat.wiz.recheck"));
        }
    }

    #[test]
    fn wave3_p1_5_hud_vertical_to_horizontal_clamps_inside_work_area() {
        use crate::ui_model::{HudPilotState, RectF};

        let work = RectF {
            x: 0.0,
            y: 0.0,
            width: 1024.0,
            height: 728.0,
        };
        let mut hud = HudPilotState::bottom_centered_in_work_area(
            work.x, work.y, work.width, work.height, false,
        );
        hud.vertical_layout = true;
        hud.recompute_layout();
        // Drag vertical bar near the right edge of 1024×768
        hud.translate_by(320.0, 0.0);
        // Toggle back to horizontal
        hud.vertical_layout = false;
        hud.recompute_layout();
        assert!(
            hud.bar_rect.x + hud.bar_rect.width > work.width,
            "precondition: unclamped horizontal bar overflows right edge"
        );
        let (dx, _dy) = hud.clamp_bar_to_work_area(work, 8.0);
        assert!(dx < 0.0, "clamp must shift bar left");
        assert!(hud.bar_rect.x >= 8.0);
        assert!(hud.bar_rect.x + hud.bar_rect.width <= work.width - 8.0);
        assert!(hud.hide_btn.x + hud.hide_btn.width <= work.width - 8.0);
        assert!(hud.close_btn.x + hud.close_btn.width <= work.width - 8.0);
    }

    #[test]
    fn wave3_p2_9_p2_10_p2_11_wordmark_casing_empty_export_frame_theme_and_projects_dir() {
        use crate::ui_model::{
            compute_editor_layout, create_demo_project_document, hit_test_editor_ui, AppMenuAction,
            EditorPilotState, FrameStyleKind, FrameThemeKind, InspectorControlAction,
        };
        use openscreen_core::document::create_empty_document;
        use openscreen_core::scene::{build_scene_description, SceneFrameTheme, SceneOutput};
        use openscreen_core::store::next_unique_id;

        // P2-10: Empty New Project disables Export button hit-testing
        let empty_doc = create_empty_document("empty", "Untitled Project", "2026-12-18T00:00:00Z");
        let mut empty_state = EditorPilotState::new(empty_doc, ThemeMode::Dark, "en-US");
        let empty_lay = compute_editor_layout(&empty_state, 1024.0, 768.0);
        assert_eq!(
            hit_test_editor_ui(
                &empty_state,
                &empty_lay,
                empty_lay.export_btn.x + empty_lay.export_btn.width * 0.5,
                empty_lay.export_btn.y + empty_lay.export_btn.height * 0.5,
            ),
            None,
            "Export button must ignore clicks when project has zero clips"
        );

        // P2-9: Wordmark Save project as… casing normalized
        empty_state.app_menu_open = true;
        let menu_lay = compute_editor_layout(&empty_state, 1024.0, 768.0);
        let save_as_lbl = menu_lay
            .app_menu_items
            .iter()
            .find(|(a, _, _, _)| *a == AppMenuAction::SaveProjectAs)
            .map(|(_, l, _, _)| l.as_str())
            .expect("SaveProjectAs menu item");
        assert_eq!(save_as_lbl, "Save project as…");

        // P2-11a: Selecting Window frame with default Dark theme persists frameTheme=dark into Scene
        let mut state =
            EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en-US");
        assert_eq!(state.frame_theme, FrameThemeKind::Dark);
        state.apply_panel_action(InspectorControlAction::SetFrameStyle(FrameStyleKind::Window));
        let scene = build_scene_description(
            &state.doc,
            SceneOutput {
                width: 1280,
                height: 720,
                fps: Some(30.0),
            },
        );
        assert_eq!(scene.effects.frame_theme, SceneFrameTheme::Dark);

        // P2-11b: `--projects-dir` override controls `effective_projects_dir` & Open Project scan
        let tmp_dir = std::env::temp_dir().join(format!("os3_w3_projdir_{}", next_unique_id("p")));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let proj_file = tmp_dir.join("CustomAudit.openscreen");
        std::fs::write(&proj_file, serde_json::to_vec(&state.doc).unwrap()).unwrap();
        state.projects_dir_override = Some(tmp_dir.clone());
        assert_eq!(state.effective_projects_dir(), tmp_dir);
        let entries = crate::recordings_store::scan_open_projects(
            &state.effective_projects_dir(),
            &state.effective_projects_dir(),
            &[],
            None,
            None,
        );
        assert!(
            entries.iter().any(|e| e.path == proj_file),
            "Open project scan must find projects in overridden --projects-dir"
        );
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[cfg(windows)]
    #[test]
    fn wave3_p1_3_p2_8_p2_12_hud_version_v_char_suppressor_and_tray_icon() {
        // P1-3: HUD Device Settings footer uses live APP_VERSION, never stale 2.5.0
        let footer = crate::hud_gpu::hud_device_settings_footer();
        assert!(
            footer.contains(crate::settings_store::APP_VERSION),
            "HUD footer `{footer}` must contain APP_VERSION"
        );
        assert!(
            !footer.contains("2.5.0"),
            "HUD footer `{footer}` must not contain stale 2.5.0"
        );

        // P2-8: CharSuppressor drops the single synthesized WM_CHAR after V shortcut
        let mut sup = crate::win_shell::CharSuppressor::default();
        assert!(!sup.take_wm_char());
        sup.on_keydown();
        sup.suppress_next();
        assert!(sup.take_wm_char(), "must suppress matching WM_CHAR for 'v'");
        assert!(!sup.take_wm_char(), "must not suppress subsequent typing");
        sup.suppress_next();
        sup.on_keydown();
        assert!(
            !sup.take_wm_char(),
            "next keydown clears pending suppression if no WM_CHAR arrived"
        );

        // P2-12: Native Windows tray HICON creation succeeds for both idle and recording states
        let idle = crate::win_shell::create_tray_icon(false);
        let rec = crate::win_shell::create_tray_icon(true);
        assert!(!idle.0.is_null(), "idle tray HICON must be valid");
        assert!(!rec.0.is_null(), "recording tray HICON must be valid");
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(idle);
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(rec);
        }
    }

    #[cfg(windows)]
    #[test]
    fn win_iso_all_11_ui_parity_gaps_geometry_interactions_and_gpu_render() {
        use crate::ui_model::{
            build_uia_tree, AppMenuAction, DropdownKind, HudHitAction,
            HudPilotState, HudPopoverAction, HudPopoverKind,
        };
        use openscreen_core::document::{
            AxcutTranscript, AxcutTranscriptSegment, AxcutWord, TranscriptSegmentKind, WordSource,
        };

        // 1. HUD inline update pill (`hud.update_btn`): hidden in compact horizontal mode (lives in Settings footer),
        //    retained in vertical mode between Notes and Language with recording/managed gating
        let mut hud = HudPilotState::bottom_centered(1920.0, 1080.0, false);
        hud.available_update_version = Some("3.1.0".into());
        hud.managed_install_channel = false;
        hud.recompute_layout();
        assert_eq!(hud.update_btn.width, 0.0, "compact horizontal HUD keeps update action inside Settings footer");
        hud.vertical_layout = true;
        hud.recompute_layout();
        assert!(hud.update_btn.width > 0.0 && hud.update_btn.height > 20.0);
        assert!(
            hud.update_btn.x >= hud.bar_rect.x
                && hud.update_btn.x + hud.update_btn.width <= hud.bar_rect.x + hud.bar_rect.width
                && hud.update_btn.y >= hud.bar_rect.y
                && hud.update_btn.y + hud.update_btn.height <= hud.bar_rect.y + hud.bar_rect.height,
            "vertical HUD update pill must sit inline inside bar_rect: {:?} vs {:?}",
            hud.update_btn,
            hud.bar_rect
        );
        assert!(hud.notes_btn.y + hud.notes_btn.height < hud.update_btn.y);
        assert!(hud.update_btn.y + hud.update_btn.height < hud.locale_btn.y);
        assert_eq!(
            hud.hit_screen(
                hud.update_btn.x + hud.update_btn.width * 0.5,
                hud.update_btn.y + hud.update_btn.height * 0.5
            )
            .map(|(a, _)| a),
            Some(HudHitAction::UpdateAvailable)
        );
        hud.recording = true;
        hud.recompute_layout();
        assert_eq!(hud.update_btn.width, 0.0, "HUD update pill hidden while recording");
        hud.recording = false;
        hud.managed_install_channel = true;
        hud.recompute_layout();
        assert_eq!(hud.update_btn.width, 0.0, "HUD update pill hidden on managed channel");
        hud.vertical_layout = false;
        hud.recompute_layout();

        // 2. HUD Device Settings (`hud.dev.auto_zoom_toggle`, `hud.dev.check_updates_btn`)
        hud.managed_install_channel = false;
        hud.editable_cursor = true;
        hud.auto_zoom_enabled = true;
        hud.open_popover = HudPopoverKind::DeviceSettings;
        hud.sync_popover_layout(
            &[],
            0,
            &["Studio Mic".into()],
            0,
            &["HD Webcam".into()],
            0,
        );
        let az = hud
            .popover_items
            .iter()
            .find(|it| it.action == HudPopoverAction::ToggleAutoZoom)
            .expect("Auto-zoom toggle present when editable cursor is on");
        let cu = hud
            .popover_items
            .iter()
            .find(|it| it.action == HudPopoverAction::CheckForUpdates)
            .expect("Check for updates button present when idle & unmanaged");
        let cd = hud
            .popover_items
            .iter()
            .find(|it| it.action == HudPopoverAction::ToggleCountdown)
            .expect("Countdown button present");
        assert!(az.rect.y + az.rect.height < cu.rect.y, "Auto-zoom must not overlap Check for updates");
        assert!(cu.rect.y + cu.rect.height < cd.rect.y, "Check for updates must not overlap Countdown");
        hud.editable_cursor = false;
        hud.managed_install_channel = true;
        hud.sync_popover_layout(&[], 0, &["Studio Mic".into()], 0, &["HD Webcam".into()], 0);
        assert!(!hud.popover_items.iter().any(|it| it.action == HudPopoverAction::ToggleAutoZoom));
        assert!(!hud.popover_items.iter().any(|it| it.action == HudPopoverAction::CheckForUpdates));

        // 3. TopBar update pill (`topbar.update_btn`) between Presets and Export (LTR & RTL) + Wordmark Quit (`menu.quit`)
        let mut doc = pilot_sample_doc();
        doc.assets.push(AxcutAsset {
            id: "a2".into(),
            kind: AssetKind::Video,
            label: "Demo Take 2".into(),
            original_path: "take2.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(12.0),
            size_bytes: Some(4_200_000),
            video: Some(openscreen_core::document::AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 60.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "clip_2".into(),
            asset_id: "a2".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 20.0,
            timeline_end_sec: 32.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Demo Take 2".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.transcripts.push(AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: (0..18)
                .map(|i| AxcutTranscriptSegment {
                    id: format!("seg_{i}"),
                    kind: TranscriptSegmentKind::Speech,
                    start_sec: i as f64 * 1.1,
                    end_sec: (i + 1) as f64 * 1.1,
                    text: format!(
                        "Segment {i}: OpenScreen renders deterministic cross-platform UI parity previews."
                    ),
                    word_ids: Vec::new(),
                })
                .collect(),
            words: vec![AxcutWord {
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
                id: "w1".into(),
                segment_id: "seg_0".into(),
                text: "OpenScreen".into(),
                original_text: None,
                start_sec: 0.0,
                end_sec: 0.5,
                source: Some(WordSource::Asr),
            }],
        });

        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        state.available_update_version = Some("3.1.0".into());
        state.available_update_url = Some("https://example.com/openscreen.exe".into());
        state.app_menu_open = true;
        let lay_ltr = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_ltr.topbar_update_btn.width > 100.0);
        assert!(
            lay_ltr.presets_btn.x + lay_ltr.presets_btn.width < lay_ltr.topbar_update_btn.x
                && lay_ltr.topbar_update_btn.x + lay_ltr.topbar_update_btn.width < lay_ltr.export_btn.x,
            "TopBar update pill must sit between Presets and Export: presets={:?}, upd={:?}, export={:?}",
            lay_ltr.presets_btn,
            lay_ltr.topbar_update_btn,
            lay_ltr.export_btn
        );
        assert!(lay_ltr.undo_btn.x < lay_ltr.redo_btn.x && lay_ltr.redo_btn.x < lay_ltr.presets_btn.x);
        assert_eq!(
            lay_ltr.app_menu_items.last().map(|(a, _, _, _)| *a),
            Some(AppMenuAction::Quit)
        );
        state.app_menu_open = false;

        // RTL ordering check
        state.set_locale("ar");
        let lay_rtl = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            lay_rtl.export_btn.x + lay_rtl.export_btn.width < lay_rtl.topbar_update_btn.x
                && lay_rtl.topbar_update_btn.x + lay_rtl.topbar_update_btn.width < lay_rtl.presets_btn.x
        );
        state.set_locale("en");

        // 4. Media detail drawer transcript preview & interactive regen language dropdown (`media.drawer.transcript_preview`)
        state.mode = EditorWorkspaceMode::Media;
        state.media_selected_asset_id = Some("a1".into());
        let lay_media = compute_editor_layout(&state, 1440.0, 900.0);
        let dp = lay_media.media_detail_panel.expect("media detail panel");
        let lang_ctrl = lay_media
            .media_detail_controls
            .iter()
            .find(|c| c.id == "media.detail.regenLang")
            .expect("interactive regen lang dropdown");
        assert_eq!(
            lang_ctrl.action,
            InspectorControlAction::OpenDropdown(DropdownKind::MediaTranscriptLang)
        );
        let regen_ctrl = lay_media
            .media_detail_controls
            .iter()
            .find(|c| c.id == "media.detail.regen")
            .expect("regenerate button");
        assert!(lang_ctrl.rect.x + lang_ctrl.rect.width < regen_ctrl.rect.x);
        let tr_rect = lay_media
            .media_detail_transcript_rect
            .expect("media detail transcript preview rect");
        assert!(
            tr_rect.y > regen_ctrl.rect.y + regen_ctrl.rect.height
                && tr_rect.y + tr_rect.height <= dp.y + dp.height
        );
        assert!(
            lay_media.media_detail_transcript_content_h > tr_rect.height,
            "18-segment transcript must scroll inside preview box"
        );
        state.media_detail_transcript_scroll_y = 9999.0;
        let lay_scrolled = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_scrolled.media_detail_transcript_scroll_y > 0.0);
        let uia_media = build_uia_tree(&state, &lay_media);
        let uia_json = serde_json::to_string(&uia_media).unwrap();
        assert!(uia_json.contains("media.detail.transcriptPreview"));
        assert!(uia_json.contains("media.detail.regenLang"));

        // 5. Timeline Add Audio tool directly imports audio files (no legacy Record Voiceover popover).
        state.mode = EditorWorkspaceMode::Edit;
        state.add_audio_popover_open = true;
        let lay_aa = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(
            lay_aa.add_audio_popover_panel.is_none(),
            "legacy Record Voiceover popover must be removed"
        );
        assert!(
            !lay_aa
                .add_audio_popover_controls
                .iter()
                .any(|c| c.label.contains("Record Voiceover")),
            "Record Voiceover option must not appear in Add Audio popover"
        );
        let uia_aa = build_uia_tree(&state, &lay_aa);
        assert!(
            serde_json::to_string(&uia_aa).unwrap().contains("Import audio file"),
            "Add Audio UIA name must be Import audio file"
        );
        // A voice is handled in the Transcript tab, whatever version recorded it.
        let mut voice = state.doc.audio_tracks.iter().find(|t| crate::ui_model::is_timeline_audio_lane_track(t)).cloned();
        if let Some(track) = &mut voice {
            track.kind = openscreen_core::document::AudioTrackKind::Voiceover;
            assert!(!crate::ui_model::is_timeline_audio_lane_track(track));
        }

        // 6. Export GIF canonical FPS (`dlg.export.gif_options`: 15/20/25/30)
        state.dialog = ActiveDialog::Export;
        state.apply_panel_action(InspectorControlAction::DialogSelectFormat("gif"));
        state.apply_panel_action(InspectorControlAction::DialogSelectFps(25));
        assert_eq!(state.export_fps, 25);
        let lay_gif = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_gif.dialog_controls.iter().any(|c| c.id == "dlg.fps.25" && c.active));
        assert!(!lay_gif.dialog_controls.iter().any(|c| c.id == "dlg.fps.10"));

        // 7. Edit Clip multi-clip switcher (`dlg.edit_clip.full`)
        state.open_edit_clip(Some("clip_1"));
        let lay_ec = compute_editor_layout(&state, 1440.0, 900.0);
        let sw0 = lay_ec
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.clip.switch.0")
            .expect("Clip 1 switcher pill");
        let sw1 = lay_ec
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.clip.switch.1")
            .expect("Clip 2 switcher pill");
        assert!(sw0.active && !sw1.active);
        assert!(sw0.rect.x + sw0.rect.width < sw1.rect.x);
        let pv = lay_ec.edit_clip_preview_rect.expect("edit clip preview rect");
        assert!(sw0.rect.y + sw0.rect.height < pv.y);
        state.apply_panel_action(InspectorControlAction::EditClipSelectClip("clip_2".into()));
        assert_eq!(state.editing_clip_id.as_deref(), Some("clip_2"));
        let lay_ec2 = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(lay_ec2
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.clip.switch.1" && c.active));

        // 8. Offscreen D2D GPU render smoke pass across every newly implemented UI surface
        let pipeline = crate::win_gpu::ZeroCopyGpuPipeline::new()
            .expect("D3D11 + D2D + DirectWrite init failed");
        pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Multi-clip Edit Clip D2D render failed");
        state.dialog = ActiveDialog::None;
        state.add_audio_popover_open = true;
        pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Add Audio popover D2D render failed");
        state.add_audio_popover_open = false;
        state.mode = EditorWorkspaceMode::Media;
        state.media_selected_asset_id = Some("a1".into());
        pipeline
            .render_to_bgra_pixels(1440, 900, 96.0, &state)
            .expect("Media detail transcript preview D2D render failed");
    }

    #[cfg(windows)]
    #[test]
    fn win_visual_qa_fixes_gif_small_source_avatar_trigger_edit_clip_ellipsis_and_menu_fit() {
        use crate::ui_model::{
            format_update_available_label, AppMenuAction, HudHitAction, HudPilotState, SettingsTab,
        };

        // 1. [P0] Export GIF on <1280px source (`640×360` and `320×240`) must never panic
        for (vw, vh) in [(640u32, 360u32), (320u32, 240u32)] {
            let mut small_doc = pilot_sample_doc();
            small_doc.assets[0].video = Some(openscreen_core::document::AxcutAssetVideo {
                codec: "h264".into(),
                width: vw,
                height: vh,
                fps: 30.0,
            });
            let mut st = EditorPilotState::new(small_doc, ThemeMode::Dark, "en");
            st.dialog = ActiveDialog::Export;
            st.apply_panel_action(InspectorControlAction::DialogSelectFormat("gif"));
            st.export_gif_size = openscreen_core::export::GifSizePreset::Large;
            let lay = compute_editor_layout(&st, 1280.0, 720.0);
            let loop_ctrl = lay
                .dialog_controls
                .iter()
                .find(|c| c.id == "dlg.gifLoop")
                .expect("GIF Loop control must render for small source");
            assert!(loop_ctrl.value_label.contains("FPS"));
        }

        // 2. [P1] AI Settings -> Voice & Lip-Sync exposes inline 10s video reference capture and NO legacy Avatar Script Studio launcher
        let mut st = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        st.dialog = ActiveDialog::Settings;
        st.settings_tab = SettingsTab::VoiceLipSync;
        let voice_lay = compute_editor_layout(&st, 1440.0, 900.0);
        let rec_btn = voice_lay
            .dialog_controls
            .iter()
            .find(|c| c.action == InspectorControlAction::AvatarStartGuidedCapture)
            .expect("Voice & Lip-Sync tab must contain the inline 10s Record button");
        assert!(rec_btn.rect.width > 80.0 && rec_btn.rect.height >= 26.0);
        assert!(
            !voice_lay.dialog_controls.iter().any(|c| c.id == "dlg.set.tts.avatarStudio"),
            "Legacy Avatar Script Studio button must be removed from Voice & Lip-Sync"
        );

        // 3. [P1] Edit Clip multi-clip switcher truncates long clip names cleanly inside pill bounds
        let mut multi_doc = pilot_sample_doc();
        multi_doc.assets[0].label = "Screen + Camera Take Very Long Recording Title 2026".into();
        multi_doc.assets.push(AxcutAsset {
            id: "a2".into(),
            kind: AssetKind::Video,
            label: "Second Long Recording Label For Truncation Check".into(),
            original_path: "take2.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: Some(openscreen_core::document::AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 60.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        multi_doc.timeline.clips.push(AxcutClip {
            id: "clip_2".into(),
            asset_id: "a2".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 20.0,
            timeline_end_sec: 30.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Clip 2".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        let mut st_ec = EditorPilotState::new(multi_doc, ThemeMode::Dark, "en");
        st_ec.open_edit_clip(Some("clip_1"));
        let ec_lay = compute_editor_layout(&st_ec, 1440.0, 900.0);
        let sw0 = ec_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.clip.switch.0")
            .expect("clip 0 switcher pill");
        assert!(
            sw0.label.ends_with('…') && sw0.label.chars().count() <= 24,
            "long switcher label must be ellipsized to fit pill: {:?}",
            sw0.label
        );

        // 4. [P2] Open Project currently-open row uses `"Current"` / `"Actuel"` (never duplicate `"Open"`)
        st_ec.dialog = ActiveDialog::OpenProject;
        st_ec.open_project_entries = vec![crate::recordings_store::OpenProjectEntry {
            path: std::path::PathBuf::from("active.openscreen"),
            project_id: Some("proj_active".into()),
            title: "Active Project".into(),
            modified_epoch_secs: 1_700_000_000,
            size_bytes: 2048,
            is_currently_open: true,
            owned_recordings: Vec::new(),
            owned_recordings_bytes: 0,
            shared_recordings_count: 0,
        }];
        let op_en = compute_editor_layout(&st_ec, 1280.0, 720.0);
        assert_eq!(
            op_en.dialog_controls.iter().find(|c| c.id == "dlg.op.del.0").map(|c| c.label.as_str()),
            Some("Current")
        );
        st_ec.set_locale("fr");
        let op_fr = compute_editor_layout(&st_ec, 1280.0, 720.0);
        assert_eq!(
            op_fr.dialog_controls.iter().find(|c| c.id == "dlg.op.del.0").map(|c| c.label.as_str()),
            Some("Actuel")
        );

        // 5. [P2] FR Update label localization across TopBar, Wordmark menu, and HUD tooltip
        assert_eq!(format_update_available_label("en", "3.1.0"), "Update to v3.1.0");
        assert_eq!(format_update_available_label("fr", "3.1.0"), "Mettre à jour v3.1.0");
        let mut hud_fr = HudPilotState::bottom_centered(1920.0, 1080.0, false);
        hud_fr.active_locale = "fr".into();
        hud_fr.available_update_version = Some("3.1.0".into());
        assert_eq!(
            hud_fr.tooltip_text_for(&HudHitAction::UpdateAvailable).as_deref(),
            Some("Mettre à jour v3.1.0")
        );

        // 6. [P2] Wordmark menu at 1024×768 & 1024×720 with Language accordion + Update row keeps Quit inside window
        st_ec.dialog = ActiveDialog::None;
        st_ec.available_update_version = Some("3.1.0".into());
        st_ec.available_update_url = Some("https://example.com/openscreen.exe".into());
        st_ec.app_menu_open = true;
        st_ec.app_menu_lang_open = true;
        for (ww, wh) in [(1024.0_f32, 768.0_f32), (1024.0_f32, 720.0_f32)] {
            let lay = compute_editor_layout(&st_ec, ww, wh);
            let panel = lay.app_menu_panel.expect("wordmark menu panel");
            assert!(
                panel.y + panel.height <= wh,
                "Wordmark menu overflowed {ww}×{wh}: y={} h={}",
                panel.y,
                panel.height
            );
            let quit_rect = lay
                .app_menu_items
                .iter()
                .find(|(a, _, _, _)| *a == AppMenuAction::Quit)
                .map(|(_, _, r, _)| *r)
                .expect("Quit item present");
            assert!(
                quit_rect.y + quit_rect.height <= wh - 2.0,
                "Quit item clipped at {ww}×{wh}: {quit_rect:?}"
            );
            let upd_lbl = lay
                .app_menu_items
                .iter()
                .find(|(a, _, _, _)| *a == AppMenuAction::UpdateAvailable)
                .map(|(_, l, _, _)| l.as_str())
                .expect("Update item present");
            assert_eq!(upd_lbl, "Mettre à jour v3.1.0");
        }
    }

    #[test]
    fn empty_timeline_scrub_region_margins_playhead_cap_and_cursors() {
        use crate::ui_model::{
            is_timeline_empty_scrub_region, is_timeline_ruler_scrub_hit, playhead_cap_rect,
            resolve_editor_cursor, scrub_sec_from_x, ActiveDrag, EditorWorkspaceMode,
            NativeCursorKind, TimelinePillKind, UiControlHit,
        };
        let mut doc = pilot_sample_doc();
        doc.annotations.clear();
        doc.timeline.speed_ranges.clear();
        doc.timeline.trim_ranges.clear();
        doc.zoom_ranges = vec![openscreen_core::document::AxcutZoomRegion {
            id: "z_mid".into(),
            start_ms: 4000.0,
            end_ms: 7000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            depth: 2,
            focus: openscreen_core::document::ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: None,
            rotation_preset: None,
            custom_scale: None,
            source: None,
            hide_cursor: None,
        }];
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        state.timeline_sec = 0.0;
        let layout = compute_editor_layout(&state, 1440.0, 900.0);

        // 1. Playhead map-pin cap (even the 4px overshoot above ruler and left half at t=0)
        //    is hit-tested for scrubbing and shows Hand cursor on hover.
        let cap = playhead_cap_rect(&state, &layout).expect("playhead cap in Edit mode");
        let cap_top_left_x = layout.scrub_track.x - 4.0;
        let cap_overshoot_y = layout.timeline_dock.y + layout.timeline_toolbar_rect.height - 2.0;
        assert!(cap.contains(cap_top_left_x, cap_overshoot_y));
        assert!(is_timeline_ruler_scrub_hit(&state, &layout, cap_top_left_x, cap_overshoot_y));
        assert!(matches!(
            hit_test_editor_ui(&state, &layout, cap_top_left_x, cap_overshoot_y),
            Some(UiControlHit::ScrubToSec(s)) if s.abs() < 1e-6
        ));
        assert_eq!(
            resolve_editor_cursor(&state, &layout, cap_top_left_x, cap_overshoot_y),
            NativeCursorKind::Hand
        );

        // 2. Full ruler band including left/right margins and 1px seam below toolbar scrubs cleanly
        //    and clamps to [0, total_dur].
        let seam_y = layout.timeline_dock.y + layout.timeline_toolbar_rect.height + 0.25;
        assert!(is_timeline_ruler_scrub_hit(&state, &layout, 4.0, seam_y));
        assert!(is_timeline_ruler_scrub_hit(&state, &layout, layout.width - 4.0, seam_y));
        assert_eq!(scrub_sec_from_x(&state, &layout, 4.0), 0.0);
        assert!((scrub_sec_from_x(&state, &layout, layout.width - 4.0) - 20.0).abs() < 1e-6);

        // 3. Empty track lanes (annotations, speed, trim, zoom empty part, audio, left/right margin)
        //    all fall inside `is_timeline_empty_scrub_region`, return `None` from `hit_test_editor_ui`,
        //    and show default Arrow cursor (never I-Beam or stale resize).
        for (lane_x, lane_y) in [
            (layout.scrub_track.x + 120.0, layout.lane_ann_rect.y + 8.0),
            (layout.scrub_track.x + 120.0, layout.lane_speed_rect.y + 8.0),
            (layout.scrub_track.x + 120.0, layout.lane_trim_rect.y + 8.0),
            (layout.scrub_track.x + 40.0, layout.lane_zoom_rect.y + 8.0),
            (layout.scrub_track.x + 120.0, layout.lane_audio_rect.y + 8.0),
            (6.0, layout.lane_zoom_rect.y + 8.0),
            (layout.width - 6.0, layout.lane_audio_rect.y + 8.0),
        ] {
            assert!(
                is_timeline_empty_scrub_region(&state, &layout, lane_x, lane_y),
                "expected empty scrub region at ({lane_x}, {lane_y})"
            );
            assert_eq!(
                hit_test_editor_ui(&state, &layout, lane_x, lane_y),
                None,
                "empty lane at ({lane_x}, {lane_y}) must not hit a control"
            );
            assert_eq!(
                resolve_editor_cursor(&state, &layout, lane_x, lane_y),
                NativeCursorKind::Arrow,
                "empty timeline lane at ({lane_x}, {lane_y}) must use default Arrow cursor"
            );
        }

        // 4. Clips, pills, resize edges, toolbar buttons, and navigator bar retain their own hits & cursors.
        let zoom_pill = layout
            .pills
            .iter()
            .find(|p| p.id == "z_mid" && p.kind == TimelinePillKind::Zoom)
            .expect("z_mid pill");
        assert!(matches!(
            hit_test_editor_ui(
                &state,
                &layout,
                zoom_pill.rect.x + zoom_pill.rect.width * 0.5,
                zoom_pill.rect.y + 8.0,
            ),
            Some(UiControlHit::TimelinePill { id, kind: TimelinePillKind::Zoom }) if id == "z_mid"
        ));
        assert_eq!(
            resolve_editor_cursor(&state, &layout, zoom_pill.rect.x + 2.0, zoom_pill.rect.y + 8.0),
            NativeCursorKind::ResizeEw
        );

        let clip_pill = layout
            .pills
            .iter()
            .find(|p| p.kind == TimelinePillKind::Clip)
            .expect("clip pill");
        assert!(matches!(
            hit_test_editor_ui(
                &state,
                &layout,
                clip_pill.rect.x + clip_pill.rect.width * 0.5,
                clip_pill.rect.y + 20.0,
            ),
            Some(UiControlHit::TimelinePill { kind: TimelinePillKind::Clip, .. })
        ));
        assert_eq!(
            resolve_editor_cursor(
                &state,
                &layout,
                clip_pill.rect.x + clip_pill.rect.width * 0.5,
                clip_pill.rect.y + 8.0,
            ),
            NativeCursorKind::Hand
        );

        // Toolbar buttons and navigator bar are excluded from empty-timeline scrub.
        let play_btn = layout.transport_play_btn;
        assert!(!is_timeline_empty_scrub_region(
            &state,
            &layout,
            play_btn.x + play_btn.width * 0.5,
            play_btn.y + play_btn.height * 0.5,
        ));
        assert_eq!(
            resolve_editor_cursor(
                &state,
                &layout,
                play_btn.x + play_btn.width * 0.5,
                play_btn.y + play_btn.height * 0.5,
            ),
            NativeCursorKind::Hand
        );
        let nav = layout.nav_thumb_rect.expect("nav thumb");
        assert!(!is_timeline_empty_scrub_region(
            &state,
            &layout,
            nav.x + nav.width * 0.5,
            nav.y + nav.height * 0.5,
        ));

        // 5. Active TimelineScrub shows ResizeEw and immediately returns to Arrow on release.
        let empty_x = layout.scrub_track.x + 120.0;
        let empty_y = layout.lane_ann_rect.y + 8.0;
        state.active_drag = Some(ActiveDrag::TimelineScrub);
        assert_eq!(
            resolve_editor_cursor(&state, &layout, empty_x, empty_y),
            NativeCursorKind::ResizeEw
        );
        state.active_drag = None;
        assert_eq!(
            resolve_editor_cursor(&state, &layout, empty_x, empty_y),
            NativeCursorKind::Arrow
        );

        // 6. Media mode has no playhead cap and does not scrub empty arrange-clips area.
        state.mode = EditorWorkspaceMode::Media;
        let media_layout = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(playhead_cap_rect(&state, &media_layout).is_none());
        assert!(!is_timeline_empty_scrub_region(
            &state,
            &media_layout,
            6.0,
            media_layout.track_viewport.y + 10.0,
        ));
    }

    #[test]
    fn acp_wizard_settings_badges_chat_panels_permissions_auth_undo_and_zero_legacy_refs() {
        use crate::acp_runtime::{AcpConnectOutcome, AcpDetectionSnapshot, HarnessCatalogEntry};
        use crate::acp_ui::{AcpBadgeKind, AcpChatItem, AcpConnectionPhase, AcpToolCallStatus};
        use crate::settings_store::tts_secret_account;
        use crate::ui_model::{
            compute_editor_layout, hit_test_editor_ui, ActiveDialog, ControlVisual,
            EditorPilotState, InspectorControlAction, SettingsTab, UiControlHit,
        };
        use openscreen_acp::{
            AcpErrorKind, AcpEvent, DetectionSource, HarnessDetectionStatus, ModeOption,
            ModelOption, PermissionOption, PermissionOptionKind, PermissionScope, PlanEntry,
            SandboxKind,
        };
        use openscreen_core::secrets::{InMemorySecretStore, SecretStore, SecretString};
        use std::path::PathBuf;

        let temp_dir = std::env::temp_dir().join(format!(
            "openscreen_win_acp_e2e_{}",
            openscreen_core::store::next_unique_id("a")
        ));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let vault = InMemorySecretStore::new();
        vault
            .set_secret(&tts_secret_account("fal"), &SecretString::new("fal-voice-key-1234"))
            .unwrap();

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.hydrate_settings(temp_dir.clone(), &vault);
        state.chat_open = true;

        // Inject deterministic snapshot exercising ALL 4 granular badge states
        state.acp.detection = AcpDetectionSnapshot {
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
                        agent_binary_path: PathBuf::from(r"C:\Users\me\claude.exe"),
                        missing_detail: "Found `claude`, but `@agentclientprotocol/claude-agent-acp` / `npx` is missing.".into(),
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
                        reason: "Host binary blocked inside sandbox confinement.".into(),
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

        // 1. Settings -> ACP Harness renders all 4 badge kinds cleanly with zero overlap
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = SettingsTab::Llm;
        let set_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let badge_of = |id: &str| {
            let c = set_lay
                .dialog_controls
                .iter()
                .find(|c| c.id == format!("dlg.set.acp.card.{id}"))
                .unwrap_or_else(|| panic!("missing card {id}"));
            match c.visual {
                ControlVisual::AcpHarnessCard { badge_kind, .. } => badge_kind,
                ref other => panic!("unexpected visual for {id}: {other:?}"),
            }
        };
        assert_eq!(badge_of("opencode"), AcpBadgeKind::Ready);
        assert_eq!(badge_of("claude-code"), AcpBadgeKind::MissingAdapter);
        assert_eq!(badge_of("codex"), AcpBadgeKind::NotInstalled);
        assert_eq!(badge_of("antigravity"), AcpBadgeKind::SandboxBlocked);

        // Verify pairwise non-overlap across all ACP Harness Settings body controls
        let acp_body: Vec<_> = set_lay
            .dialog_controls
            .iter()
            .filter(|c| c.id.starts_with("dlg.set.acp."))
            .collect();
        for i in 0..acp_body.len() {
            for j in (i + 1)..acp_body.len() {
                let a = acp_body[i].rect;
                let b = acp_body[j].rect;
                let ox = a.x < b.x + b.width - 0.5 && b.x < a.x + a.width - 0.5;
                let oy = a.y < b.y + b.height - 0.5 && b.y < a.y + a.height - 0.5;
                assert!(
                    !(ox && oy),
                    "ACP Settings controls {} and {} overlapped: {:?} vs {:?}",
                    acp_body[i].id,
                    acp_body[j].id,
                    a,
                    b
                );
            }
        }

        // Selecting SandboxBlocked harness exposes 1-click Live MCP HTTP snippet button
        state.apply_panel_action(InspectorControlAction::AcpSelectHarness("antigravity".into()));
        let sb_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(sb_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.acp.copyMcpSnippet"
                && c.action == InspectorControlAction::AcpCopyLiveMcpSnippet));

        // Selecting MissingAdapter harness exposes exact missing adapter detail + copy install cmd
        state.apply_panel_action(InspectorControlAction::AcpSelectHarness("claude-code".into()));
        let ma_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let ma_diag = ma_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.set.acp.diag")
            .expect("missing adapter diag");
        assert!(matches!(
            &ma_diag.visual,
            ControlVisual::AcpStatusBanner { subtitle, .. }
            if subtitle.contains("claude-agent-acp")
        ));
        assert!(ma_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.acp.copyInstall"));

        // Voice, Lip-Sync & Translation tab keeps fal.ai key UI intact
        state.settings_tab = SettingsTab::VoiceLipSync;
        let voice_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(voice_lay
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tts.falSharedNote"));

        // 2. Inline Chat Panel ACP Setup Wizard renders & hit-tests Connect when disconnected
        state.dialog = ActiveDialog::None;
        state.apply_panel_action(InspectorControlAction::AcpSelectHarness("opencode".into()));
        assert!(state.acp.should_show_wizard());
        let wiz_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(wiz_lay.chat_controls.iter().any(|c| c.id == "chat.wiz.card.opencode"));
        assert!(wiz_lay.chat_controls.iter().any(|c| c.id == "chat.wiz.opencodeFal"));
        assert!(wiz_lay.chat_controls.iter().any(|c| c.id == "chat.wiz.connect"));

        // 3. Connect ACP session -> active Chat panel with model/mode pills, thought toggle,
        //    tool cards, plan strip, OpenScreen MCP vs External permission cards, Auth/Quota
        //    remediation, and Undo AI full-turn rewind!
        state.acp.apply_connect_outcome(
            "claude-code".into(),
            AcpConnectOutcome {
                session_id: "sess_live_42".into(),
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
                mcp_url: "http://127.0.0.1:50123/mcp".into(),
            },
        );
        assert!(!state.acp.should_show_wizard());
        assert_eq!(state.acp.phase, AcpConnectionPhase::Connected);

        // Capture pre-turn Undo AI snapshot before prompt, mutate doc, verify Undo AI rewinds
        let orig_zoom_count = state.doc.zoom_ranges.len();
        state.chat_undo_batch_doc = Some(state.doc.clone());
        state.doc.zoom_ranges.clear();
        assert_eq!(state.doc.zoom_ranges.len(), 0);

        state.acp.begin_user_turn("Polish zooms".into(), Some(0));
        state.apply_acp_event(AcpEvent::ThoughtDelta {
            text: "Checking zooms on clip_1".into(),
        });
        state.apply_acp_event(AcpEvent::PlanUpdate {
            entries: vec![PlanEntry {
                content: "Review timeline".into(),
                priority: None,
                status: "completed".into(),
            }],
        });
        state.apply_acp_event(AcpEvent::ToolCallStart {
            id: "tc_z".into(),
            name: "mcp__openscreen__addZoom".into(),
            title: "Add zoom".into(),
            scope: PermissionScope::OpenScreenMcpMutation,
            args_summary: Some("{\"depth\":2}".into()),
        });
        state.apply_acp_event(AcpEvent::ToolCallUpdate {
            id: "tc_z".into(),
            status: "completed".into(),
            result_summary: Some("Added zoom".into()),
            is_error: false,
        });
        state.apply_acp_event(AcpEvent::PermissionRequest {
            request_id: "req_paid".into(),
            tool_name: "mcp__openscreen__generateNarration".into(),
            title: "Generate voiceover".into(),
            description: Some("fal.ai paid generation".into()),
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
        state.apply_acp_event(AcpEvent::TextDelta {
            text: "Updated your zooms.".into(),
        });

        let active_lay = compute_editor_layout(&state, 1440.0, 900.0);
        assert!(active_lay.chat_model_pill_rect.width > 0.0);
        assert!(active_lay.chat_mode_pill_rect.width > 0.0);
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &active_lay,
                active_lay.chat_model_pill_rect.x + active_lay.chat_model_pill_rect.width * 0.5,
                active_lay.chat_model_pill_rect.y + active_lay.chat_model_pill_rect.height * 0.5,
            ),
            Some(UiControlHit::ChatModelPill)
        );
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &active_lay,
                active_lay.chat_mode_pill_rect.x + active_lay.chat_mode_pill_rect.width * 0.5,
                active_lay.chat_mode_pill_rect.y + active_lay.chat_mode_pill_rect.height * 0.5,
            ),
            Some(UiControlHit::ChatModePill)
        );
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &active_lay,
                active_lay.chat_harness_pill_rect.x + active_lay.chat_harness_pill_rect.width * 0.5,
                active_lay.chat_harness_pill_rect.y + active_lay.chat_harness_pill_rect.height * 0.5,
            ),
            Some(UiControlHit::ChatHarnessPill)
        );
        assert!(active_lay.chat_controls.iter().any(|c| c.id == "chat.plan"));
        assert!(active_lay.chat_controls.iter().any(|c| c.id == "chat.thought.1"));
        assert!(active_lay.chat_controls.iter().any(|c| c.id == "chat.tool.1.0"));
        assert!(active_lay.chat_controls.iter().any(|c| c.id == "chat.undoAi"));
        assert!(active_lay.chat_controls.iter().any(|c| c.id == "chat.switchHarness"));
        let perm_card = active_lay
            .chat_controls
            .iter()
            .find(|c| c.id == "chat.perm.card")
            .expect("permission card");
        assert!(matches!(
            perm_card.visual,
            ControlVisual::AcpPermissionCard {
                scope: PermissionScope::OpenScreenPaidMedia,
                ..
            }
        ));
        let allow_btn = active_lay
            .chat_controls
            .iter()
            .find(|c| c.id == "chat.perm.allow")
            .expect("allow button");
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &active_lay,
                allow_btn.rect.x + allow_btn.rect.width * 0.5,
                allow_btn.rect.y + allow_btn.rect.height * 0.5
            ),
            Some(UiControlHit::PanelControl(
                InspectorControlAction::AcpRespondPermission {
                    request_id: "req_paid".into(),
                    allow: true
                }
            ))
        );

        // Toggle thinking expand/collapse via PanelControl action
        state.apply_panel_action(InspectorControlAction::AcpToggleThought(1));
        assert!(matches!(
            &state.acp.items[1],
            AcpChatItem::AssistantTurn {
                thought_expanded: true,
                tool_calls,
                ..
            } if tool_calls.len() == 1 && tool_calls[0].status == AcpToolCallStatus::Done
        ));

        // Undo AI rewinds entire AI turn back to pre-turn document snapshot
        state.apply_panel_action(InspectorControlAction::ChatUndoBatch);
        assert_eq!(state.doc.zoom_ranges.len(), orig_zoom_count);
        assert!(state.chat_undo_batch_doc.is_none());

        // Quota error surfaces remediation banner + 1-click Switch to OpenCode + fal.ai
        state.apply_acp_event(AcpEvent::Error {
            code: AcpErrorKind::QuotaExceeded,
            message: "HTTP 429 Extra Usage quota limit".into(),
            remediation: None,
            suggest_fal_fallback: true,
        });
        let err_lay = compute_editor_layout(&state, 1440.0, 900.0);
        let sw_fal = err_lay
            .chat_controls
            .iter()
            .find(|c| c.id == "chat.auth.switchOpenCodeFal")
            .expect("1-click Switch to OpenCode + fal.ai button");
        assert_eq!(
            hit_test_editor_ui(
                &state,
                &err_lay,
                sw_fal.rect.x + sw_fal.rect.width * 0.5,
                sw_fal.rect.y + sw_fal.rect.height * 0.5
            ),
            Some(UiControlHit::PanelControl(
                InspectorControlAction::AcpSwitchToOpenCodeFal
            ))
        );

        // 4. Static hygiene check: ZERO legacy agent-loop / 9-provider Chat symbols remain in openscreen-win/src!
        let src_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        let forbidden = [
            "run_agent_loop",
            "run_agent_loop_with_host",
            "AgentToolHost",
            "agent_host",
            "SseParser",
            "PROVIDER_DEFINITIONS",
            "translate_segments_via_llm",
            "HttpsSseTransport",
        ];
        fn visit_rs(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    visit_rs(&p, out);
                } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(p);
                }
            }
        }
        let mut rs_files = Vec::new();
        visit_rs(&src_dir, &mut rs_files);
        for file in rs_files {
            if file.file_name().and_then(|n| n.to_str()) == Some("lib.rs") {
                continue;
            }
            let content = std::fs::read_to_string(&file).unwrap();
            for pat in forbidden {
                assert!(
                    !content.contains(pat),
                    "legacy symbol `{pat}` must not remain in {}",
                    file.display()
                );
            }
        }

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn hud_close_action_unlocked_during_recording_and_saving() {
        use crate::ui_model::{resolve_hud_cursor, HudHitAction, NativeCursorKind};

        let mut hud = HudPilotState::bottom_centered_in_work_area(0.0, 0.0, 1920.0, 1040.0, false);
        hud.recording = true;
        hud.recompute_layout();

        // Quit (`X` button / Alt+F4) must NOT be locked during active recording so it invokes
        // the Save/Discard/Cancel quit-while-recording guard.
        assert!(!hud.is_action_locked(&HudHitAction::CloseHud));
        assert!(!hud.is_action_locked(&HudHitAction::PauseResume));
        assert!(!hud.is_action_locked(&HudHitAction::ToggleNotes));
        assert!(!hud.is_action_locked(&HudHitAction::HideHud));

        // Unsafe mid-take actions remain strictly locked.
        assert!(hud.is_action_locked(&HudHitAction::ToggleSourcePicker));
        assert!(hud.is_action_locked(&HudHitAction::ToggleSysAudio));
        assert!(hud.is_action_locked(&HudHitAction::ToggleMic));
        assert!(hud.is_action_locked(&HudHitAction::ToggleCamera));
        assert!(!hud.is_action_locked(&HudHitAction::OpenDeviceSettings));
        assert!(hud.is_action_locked(&HudHitAction::ToggleCursor));
        assert!(hud.is_action_locked(&HudHitAction::ToggleLanguageMenu));
        assert!(hud.is_action_locked(&HudHitAction::OpenStudio));

        // Hit-testing and cursor resolution over the HUD Close button remain interactive.
        let close_lx = (hud.close_btn.x - hud.bounds.x) + hud.close_btn.width * 0.5;
        let close_ly = (hud.close_btn.y - hud.bounds.y) + hud.close_btn.height * 0.5;
        assert_eq!(hud.hit_local(close_lx, close_ly), Some(HudHitAction::CloseHud));
        assert_eq!(resolve_hud_cursor(&hud, close_lx, close_ly), NativeCursorKind::Hand);

        // Even while saving/finalizing a recording, CloseHud stays unlocked so the saving quit
        // guard remains reachable, while all capture toggles stay locked.
        hud.recording = false;
        hud.saving = true;
        assert!(!hud.is_action_locked(&HudHitAction::CloseHud));
        assert!(hud.is_action_locked(&HudHitAction::ToggleSourcePicker));
        assert!(hud.is_action_locked(&HudHitAction::ToggleRecord));
        assert!(hud.is_action_locked(&HudHitAction::OpenDeviceSettings));
        assert!(hud.is_action_locked(&HudHitAction::OpenStudio));
    }

    #[test]
    fn acp_settings_subtitle_never_clips_at_standard_or_narrow_widths() {
        use crate::ui_model::SettingsTab;

        for locale in ["en", "fr"] {
            let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, locale);
            state.dialog = ActiveDialog::Settings;
            state.settings_tab = SettingsTab::Llm;

            for (w, h) in [(1280.0_f32, 720.0_f32), (960.0_f32, 680.0_f32), (520.0_f32, 600.0_f32)]
            {
                let lay = compute_editor_layout(&state, w, h);
                let panel = lay.dialog_panel.expect("settings dialog panel");
                let body = lay.dialog_body_rect.expect("settings dialog body");
                let hdr = crate::dialogs_layout::settings_dialog_header_layout(&state, panel);

                // Subtitle rect stays strictly inside the dialog with symmetric 28px padding.
                assert!(hdr.subtitle_rect.x >= panel.x + 27.5);
                assert!(hdr.subtitle_rect.x + hdr.subtitle_rect.width <= panel.x + panel.width - 27.5);
                // Subtitle never touches or overlaps the tab bar track below it.
                assert!(
                    hdr.subtitle_rect.y + hdr.subtitle_rect.height < hdr.track_rect.y,
                    "subtitle overlapped tab track at {w}x{h} ({locale}): {:?} vs {:?}",
                    hdr.subtitle_rect,
                    hdr.track_rect
                );
                // Tabs sit inside the track and strictly above the scrollable body.
                let chat_tab = lay
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.set.tab.chat")
                    .expect("ACP Harness tab");
                assert!(chat_tab.rect.y >= hdr.track_rect.y);
                assert!(
                    chat_tab.rect.y + chat_tab.rect.height <= hdr.track_rect.y + hdr.track_rect.height
                );
                assert!(hdr.track_rect.y + hdr.track_rect.height < body.y);
                assert!(body.y + body.height <= panel.y + panel.height);

                if w >= 960.0 {
                    // Standard (1280x720) and narrow (960x680) fit ACP Harness subtitle on 1 crisp line
                    // with ample horizontal headroom (no right-edge clipping).
                    assert_eq!(hdr.subtitle_lines, 1, "expected 1-line ACP subtitle at {w}x{h} ({locale})");
                    let est_px = (hdr.subtitle.chars().count() as f32) * 6.2;
                    assert!(
                        est_px < hdr.subtitle_rect.width - 24.0,
                        "ACP subtitle too close to right edge at {w}x{h} ({locale}): {est_px:.1}px vs {:.1}px",
                        hdr.subtitle_rect.width
                    );
                } else {
                    // Ultra-narrow dialog cleanly expands to 2 lines and shifts tabs down.
                    assert_eq!(hdr.subtitle_lines, 2);
                    assert!(hdr.subtitle_rect.height >= 34.0);
                }
            }

            // VoiceLipSync has a longer 2-line subtitle and must also wrap without clipping or overlap.
            state.settings_tab = SettingsTab::VoiceLipSync;
            let voice_lay = compute_editor_layout(&state, 1280.0, 720.0);
            let voice_panel = voice_lay.dialog_panel.expect("voice settings panel");
            let voice_hdr = crate::dialogs_layout::settings_dialog_header_layout(&state, voice_panel);
            assert_eq!(voice_hdr.subtitle_lines, 2);
            assert!(voice_hdr.subtitle_rect.height >= 34.0);
            assert!(voice_hdr.subtitle_rect.y + voice_hdr.subtitle_rect.height < voice_hdr.track_rect.y);
        }
    }

    #[test]
    fn acp_install_error_banner_grows_dynamically_without_overlap_or_clip() {
        use crate::ui_model::SettingsTab;

        let mut state = EditorPilotState::new(pilot_sample_doc(), ThemeMode::Dark, "en");
        state.dialog = ActiveDialog::Settings;
        state.settings_tab = SettingsTab::Llm;

        let short_err = "Network unavailable";
        let rc12_404_err = "failed to download OpenCode checksums from https://github.com/anomalyco/opencode/releases/latest/download/checksums.txt: HTTP 404 Not Found";
        let long_err = "failed to download OpenCode checksums from https://github.com/anomalyco/opencode/releases/latest/download/checksums.txt: HTTP 404 Not Found\nRetry from AI Settings or install manually via winget install SST.opencode and click Check again.";

        // 1. Short error vs multi-line RC12 404 error vs 3+ line error in Settings dialog (1280x720 & 960x680)
        for (w, h) in [(1280.0_f32, 720.0_f32), (960.0_f32, 680.0_f32)] {
            state.acp.install_error = Some(short_err.into());
            let short_lay = compute_editor_layout(&state, w, h);
            let short_banner = short_lay
                .dialog_controls
                .iter()
                .find(|c| c.id == "dlg.set.acp.installErr")
                .expect("short installErr banner");

            state.acp.install_error = Some(rc12_404_err.into());
            let err_lay = compute_editor_layout(&state, w, h);
            let body = err_lay.dialog_body_rect.expect("settings body rect");
            let err_banner = err_lay
                .dialog_controls
                .iter()
                .find(|c| c.id == "dlg.set.acp.installErr")
                .expect("rc12 installErr banner");
            let claude_card = err_lay
                .dialog_controls
                .iter()
                .find(|c| c.id == "dlg.set.acp.card.claude-code")
                .expect("claude-code card below installErr");

            assert!(
                err_banner.rect.height > short_banner.rect.height && err_banner.rect.height >= 60.0,
                "multi-line OpenCode install error banner must grow vertically (short={}, multi={})",
                short_banner.rect.height,
                err_banner.rect.height
            );
            // DirectWrite subtitle clip region (`height - 24.0`) must comfortably fit all wrapped lines.
            let wrapped = crate::dialogs_layout::estimate_wrapped_lines(
                rc12_404_err,
                (err_banner.rect.width - 20.0).max(40.0),
                6.0,
                6,
            );
            assert!(wrapped >= 2);
            assert!(
                (err_banner.rect.height - 24.0) >= (wrapped as f32) * 15.0,
                "banner clip height {:.1}px must fit {} wrapped lines (>= {:.1}px)",
                err_banner.rect.height - 24.0,
                wrapped,
                (wrapped as f32) * 15.0
            );
            // Banner stays horizontally inside body container and cards below shift down cleanly.
            assert!(err_banner.rect.x >= body.x);
            assert!(err_banner.rect.x + err_banner.rect.width <= body.x + body.width);
            assert!(
                claude_card.rect.y >= err_banner.rect.y + err_banner.rect.height + 5.0,
                "following harness card must shift strictly below taller error banner: card.y={}, banner.bottom={}",
                claude_card.rect.y,
                err_banner.rect.y + err_banner.rect.height
            );

            // Pairwise non-overlap across every ACP Settings control when multi-line error is active.
            let acp_ctrls: Vec<_> = err_lay
                .dialog_controls
                .iter()
                .filter(|c| c.id.starts_with("dlg.set.acp."))
                .collect();
            for i in 0..acp_ctrls.len() {
                for j in (i + 1)..acp_ctrls.len() {
                    let a = acp_ctrls[i].rect;
                    let b = acp_ctrls[j].rect;
                    let ox = a.x < b.x + b.width - 0.5 && b.x < a.x + a.width - 0.5;
                    let oy = a.y < b.y + b.height - 0.5 && b.y < a.y + a.height - 0.5;
                    assert!(
                        !(ox && oy),
                        "ACP Settings controls {} and {} overlapped with multi-line install error: {:?} vs {:?}",
                        acp_ctrls[i].id,
                        acp_ctrls[j].id,
                        a,
                        b
                    );
                }
            }

            state.acp.install_error = Some(long_err.into());
            let long_lay = compute_editor_layout(&state, w, h);
            let long_banner = long_lay
                .dialog_controls
                .iter()
                .find(|c| c.id == "dlg.set.acp.installErr")
                .expect("long installErr banner");
            assert!(
                long_banner.rect.height > err_banner.rect.height,
                "3+ line error banner ({}) must grow taller than 2-line error banner ({})",
                long_banner.rect.height,
                err_banner.rect.height
            );
        }

        // 2. Compact inline Chat Setup Wizard sidebar also grows taller and stays unclipped & non-overlapping.
        state.dialog = ActiveDialog::None;
        state.chat_open = true;
        state.acp.install_error = Some(rc12_404_err.into());
        let wiz_lay = compute_editor_layout(&state, 1280.0, 720.0);
        let wiz_banner = wiz_lay
            .chat_controls
            .iter()
            .find(|c| c.id == "chat.wiz.installErr")
            .expect("compact chat wizard installErr banner");
        assert!(
            wiz_banner.rect.height >= 76.0,
            "narrow compact wizard error banner must expand for 3+ wrapped lines, got {}",
            wiz_banner.rect.height
        );
        let chat_panel = wiz_lay.chat_panel.expect("chat panel rect");
        assert!(wiz_banner.rect.x >= chat_panel.x);
        assert!(wiz_banner.rect.x + wiz_banner.rect.width <= chat_panel.x + chat_panel.width);
        let wiz_ctrls: Vec<_> = wiz_lay
            .chat_controls
            .iter()
            .filter(|c| c.id.starts_with("chat.wiz."))
            .collect();
        for i in 0..wiz_ctrls.len() {
            for j in (i + 1)..wiz_ctrls.len() {
                let a = wiz_ctrls[i].rect;
                let b = wiz_ctrls[j].rect;
                let ox = a.x < b.x + b.width - 0.5 && b.x < a.x + a.width - 0.5;
                let oy = a.y < b.y + b.height - 0.5 && b.y < a.y + a.height - 0.5;
                assert!(
                    !(ox && oy),
                    "Chat wizard controls {} and {} overlapped with multi-line install error: {:?} vs {:?}",
                    wiz_ctrls[i].id,
                    wiz_ctrls[j].id,
                    a,
                    b
                );
            }
        }
    }
}

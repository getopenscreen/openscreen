#![cfg(windows)]

use openscreen_core::document::create_empty_document;
use openscreen_core::scene::{build_scene_description, SceneOutput};
use openscreen_win::audio_wasapi::SharedAudioMixerState;
use openscreen_win::theme::ThemeMode;
use openscreen_win::ui_model::{
    create_demo_project_document, load_document_any_version, EditorPilotState,
    InspectorControlAction,
};
use openscreen_win::win_gpu::ZeroCopyGpuPipeline;

fn viewport_pixel_diff_ratio(
    a: &[u8],
    b: &[u8],
    stride_w: u32,
    height: u32,
    x0: f32,
    y0: f32,
    vw: f32,
    vh: f32,
) -> f64 {
    let sx = (x0.round().max(0.0) as u32).min(stride_w.saturating_sub(1));
    let sy = (y0.round().max(0.0) as u32).min(height.saturating_sub(1));
    let ex = ((x0 + vw).round().max(0.0) as u32).min(stride_w);
    let ey = ((y0 + vh).round().max(0.0) as u32).min(height);
    let mut changed = 0_u64;
    let mut total = 0_u64;
    for y in sy..ey {
        for x in sx..ex {
            let idx = ((y * stride_w + x) as usize) * 4;
            if idx + 3 >= a.len() || idx + 3 >= b.len() {
                continue;
            }
            total += 1;
            let dr = (a[idx] as i32 - b[idx] as i32).abs();
            let dg = (a[idx + 1] as i32 - b[idx + 1] as i32).abs();
            let db = (a[idx + 2] as i32 - b[idx + 2] as i32).abs();
            if dr + dg + db > 12 {
                changed += 1;
            }
        }
    }
    if total == 0 {
        0.0
    } else {
        changed as f64 / total as f64
    }
}

#[test]
fn fallback_wallpaper_controls_mutate_viewport_pixels() {
    let gpu = ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");
    // Empty project with no decoded video -> exercises fallback D2D stage card path.
    let doc = create_empty_document("wp_fallback", "Fallback Test", "2026-12-12T00:00:00Z");
    let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");

    state.apply_panel_action(InspectorControlAction::SelectWallpaperNum(1));
    let (px_wp1, layout1) = gpu
        .render_to_bgra_pixels(960, 600, 96.0, &state)
        .expect("render wp1");

    state.apply_panel_action(InspectorControlAction::SelectWallpaperNum(4));
    let (px_wp4, _) = gpu
        .render_to_bgra_pixels(960, 600, 96.0, &state)
        .expect("render wp4");

    state.apply_panel_action(InspectorControlAction::SelectGradientPreset(1));
    let (px_grad, _) = gpu
        .render_to_bgra_pixels(960, 600, 96.0, &state)
        .expect("render grad");

    state.apply_panel_action(InspectorControlAction::SelectSolidColor(5));
    let (px_col, _) = gpu
        .render_to_bgra_pixels(960, 600, 96.0, &state)
        .expect("render color");

    let vp = layout1.viewport;
    let d14 = viewport_pixel_diff_ratio(&px_wp1, &px_wp4, 960, 600, vp.x, vp.y, vp.width, vp.height);
    let d4g = viewport_pixel_diff_ratio(&px_wp4, &px_grad, 960, 600, vp.x, vp.y, vp.width, vp.height);
    let dgc = viewport_pixel_diff_ratio(&px_grad, &px_col, 960, 600, vp.x, vp.y, vp.width, vp.height);

    assert!(d14 > 0.05, "wallpaper1 vs wallpaper4 must change viewport pixels (got {d14:.4})");
    assert!(d4g > 0.05, "wallpaper4 vs gradient must change viewport pixels (got {d4g:.4})");
    assert!(dgc > 0.05, "gradient vs solid color must change viewport pixels (got {dgc:.4})");
}

#[cfg(feature = "compositor-bridge")]
#[test]
fn compositor_bridge_visual_controls_mutate_stage_pixels() {
    use std::path::PathBuf;

    use openscreen_win::compositor_bridge::CompositorLiveSession;
    use openscreen_win::ui_model::FrameStyleKind;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    let fix_path = PathBuf::from(
        r"C:\Users\etien\.gemini\antigravity\brain\baa87836-e0be-41cd-81bf-e664dbbd0e60\scratch\evidence-dossier\fixture\evidence-project.openscreen",
    );
    if !fix_path.is_file() {
        eprintln!(
            "Skipping compositor_bridge_visual_controls_mutate_stage_pixels (fixture absent at {})",
            fix_path.display()
        );
        return;
    }

    let raw = std::fs::read_to_string(&fix_path).expect("read fixture");
    let doc = load_document_any_version(&raw, "Fixture").expect("parse fixture");
    let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");

    let gpu = ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");

    // Verify CompositorLiveSession::sync_document returns Ok directly too.
    let mut live = CompositorLiveSession::new(
        gpu.d3d_device.clone(),
        gpu.d3d_context.clone(),
        gpu.used_warp_fallback,
        960,
        540,
    )
    .expect("CompositorLiveSession::new");
    live.sync_document(&state.doc, 60.0)
        .expect("initial sync_document Ok");
    let td = D3D11_TEXTURE2D_DESC {
        Width: 960,
        Height: 540,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut rt_tex = None;
    unsafe { gpu.d3d_device.CreateTexture2D(&td, None, Some(&mut rt_tex)) }.expect("CreateTexture2D");
    let rt_tex = rt_tex.unwrap();
    let mut rtv = None;
    unsafe { gpu.d3d_device.CreateRenderTargetView(&rt_tex, None, Some(&mut rtv)) }.expect("CreateRTV");
    drop(rtv);

    let (base_px, layout) = gpu
        .render_to_bgra_pixels(1280, 720, 96.0, &state)
        .expect("render base");
    let vp = layout.viewport;

    let mutations: [(&str, InspectorControlAction, f64); 7] = [
        ("wp1", InspectorControlAction::SelectWallpaperNum(1), 0.005),
        ("blur60", InspectorControlAction::SetBgBlur(60.0), 0.005),
        ("grad1", InspectorControlAction::SelectGradientPreset(1), 0.005),
        ("col5", InspectorControlAction::SelectSolidColor(5), 0.005),
        ("pad15", InspectorControlAction::SetPadding(15.0), 0.005),
        ("round48", InspectorControlAction::SetRoundness(48.0), 0.001),
        ("frameWin", InspectorControlAction::SetFrameStyle(FrameStyleKind::Window), 0.005),
    ];

    let mut prev = base_px;
    for (label, act, min_diff) in mutations {
        state.apply_panel_action(act);
        live.sync_document(&state.doc, 60.0)
            .unwrap_or_else(|e| panic!("sync_document failed on {label}: {e:#}"));
        let (next_px, _) = gpu
            .render_to_bgra_pixels(1280, 720, 96.0, &state)
            .unwrap_or_else(|e| panic!("render failed on {label}: {e:#}"));
        let diff = viewport_pixel_diff_ratio(&prev, &next_px, 1280, 720, vp.x, vp.y, vp.width, vp.height);
        assert!(
            diff > min_diff,
            "mutation `{label}` must visibly change compositor viewport pixels (diff={diff:.5}, expected>{min_diff:.5})"
        );
        prev = next_px;
    }
}

#[test]
fn cursor_3d_writes_scene_model_3d_key() {
    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    assert!(!state.cursor_3d);
    state.apply_panel_action(InspectorControlAction::ToggleCursor3d);
    assert!(state.cursor_3d);
    let legacy = state.doc.legacy_editor.as_ref().expect("legacy_editor");
    assert_eq!(legacy.get("cursorModel3d").and_then(|v| v.as_bool()), Some(true));

    let scene = build_scene_description(
        &state.doc,
        SceneOutput {
            width: 1920,
            height: 1080,
            fps: Some(60.0),
        },
    );
    assert!(scene.cursor.model3d, "SceneDescription cursor.model3d must be true");
}

#[test]
fn load_document_any_version_parses_v9_and_legacy_v2() {
    let v9_doc = create_demo_project_document();
    let v9_json = serde_json::to_string(&v9_doc).expect("serialize v9");
    let parsed_v9 = load_document_any_version(&v9_json, "V9 Fallback").expect("parse v9");
    assert_eq!(parsed_v9.project.title, v9_doc.project.title);

    let v2_json = serde_json::json!({
        "version": 2,
        "videoPath": "C:\\videos\\screen.mp4",
        "editor": {
            "wallpaper": "/wallpapers/wallpaper3.jpg",
            "padding": 40,
            "zoomRegions": [
                {
                    "id": "z_legacy",
                    "startMs": 1000,
                    "endMs": 3000,
                    "depth": 2,
                    "focus": { "cx": 0.4, "cy": 0.6 }
                }
            ]
        }
    })
    .to_string();
    let parsed_v2 = load_document_any_version(&v2_json, "Legacy Recording").expect("parse v2");
    assert_eq!(parsed_v2.project.title, "Legacy Recording");
    assert_eq!(parsed_v2.zoom_ranges.len(), 1);
    assert_eq!(
        parsed_v2
            .legacy_editor
            .as_ref()
            .and_then(|v| v.get("wallpaper"))
            .and_then(|v| v.as_str()),
        Some("/wallpapers/wallpaper3.jpg")
    );
}

#[test]
fn new_project_resets_document_and_duplicate_region_shifts_selection() {
    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    let orig_zooms = state.doc.zoom_ranges.len();
    assert!(orig_zooms >= 1);
    state.selected_id = Some(state.doc.zoom_ranges[0].id.clone());
    let orig_start = state.doc.zoom_ranges[0].start_ms;

    assert!(state.duplicate_selected_region());
    assert_eq!(state.doc.zoom_ranges.len(), orig_zooms + 1);
    let new_sel = state.selected_id.clone().expect("new selection");
    let dup = state
        .doc
        .zoom_ranges
        .iter()
        .find(|z| z.id == new_sel)
        .expect("duplicated zoom");
    assert!((dup.start_ms - (orig_start + 500.0)).abs() < 1e-6);

    state.reset_to_new_project();
    assert!(state.doc.timeline.clips.is_empty());
    assert!(state.doc.assets.is_empty());
    assert!(state.doc.zoom_ranges.is_empty());
    assert!(state.project_path.is_none());
    assert!(state.scene_dirty);
    assert!(!state.dirty);
}

#[test]
fn audio_output_gain_scales_rendered_pcm() {
    let doc = create_demo_project_document();
    let mut mixer = SharedAudioMixerState::new(doc, 48_000);
    mixer.synthesize_test_tone = true;
    mixer.clock.playing = true;

    let mut buf_full = vec![0.0_f32; 960 * 2];
    mixer.output_gain_linear = 1.0;
    let snap_full = mixer.render_block(&mut buf_full);

    mixer.clock.timeline_sec = 0.0;
    let mut buf_half = vec![0.0_f32; 960 * 2];
    mixer.output_gain_linear = 0.5;
    let snap_half = mixer.render_block(&mut buf_half);

    assert!(snap_full.peak_level > 0.01);
    assert!(
        (snap_half.peak_level - snap_full.peak_level * 0.5).abs() < 0.01,
        "half gain peak ({}) should be half of full gain peak ({})",
        snap_half.peak_level,
        snap_full.peak_level
    );
}

#[test]
fn document_mutating_panel_actions_always_set_scene_dirty() {
    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    state.selected_id = Some(state.doc.zoom_ranges[0].id.clone());

    let actions = [
        InspectorControlAction::SetOutputGain(140.0),
        InspectorControlAction::ToggleVoiceEnhance,
        InspectorControlAction::ToggleCaptions,
        InspectorControlAction::SelectCaptionStyle(1),
        InspectorControlAction::CycleCaptionLanguage,
        InspectorControlAction::SelectWallpaperNum(3),
        InspectorControlAction::ToggleCursor3d,
        InspectorControlAction::SetZoomDepth(3),
    ];

    for act in actions {
        state.scene_dirty = false;
        let label = format!("{act:?}");
        state.apply_panel_action(act);
        assert!(
            state.scene_dirty,
            "action `{label}` must mark scene_dirty = true"
        );
    }
}

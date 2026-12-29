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

#[allow(clippy::too_many_arguments)]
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

    let (base_px, _) = gpu
        .render_to_bgra_pixels(1280, 720, 96.0, &state)
        .expect("render base");

    let mutations: [(&str, InspectorControlAction, f64); 7] = [
        ("wp1", InspectorControlAction::SelectWallpaperNum(1), 0.005),
        ("blur60", InspectorControlAction::SetBgBlur(60.0), 0.005),
        ("grad1", InspectorControlAction::SelectGradientPreset(1), 0.005),
        ("col5", InspectorControlAction::SelectSolidColor(5), 0.005),
        ("pad15", InspectorControlAction::SetPadding(15.0), 0.005),
        ("round48", InspectorControlAction::SetRoundness(48.0), 0.0008),
        ("frameWin", InspectorControlAction::SetFrameStyle(FrameStyleKind::Window), 0.005),
    ];

    let mut prev = base_px;
    for (label, act, min_diff) in mutations {
        state.apply_panel_action(act);
        live.sync_document(&state.doc, 60.0)
            .unwrap_or_else(|e| panic!("sync_document failed on {label}: {e:#}"));
        let (next_px, next_layout) = gpu
            .render_to_bgra_pixels(1280, 720, 96.0, &state)
            .unwrap_or_else(|e| panic!("render failed on {label}: {e:#}"));
        let vp = next_layout.viewport;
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
    let clip = &state.doc.timeline.clips[0];
    assert_eq!(dup.clip_id.as_deref(), Some(clip.id.as_str()));
    assert!((dup.source_start_sec.unwrap() - (clip.source_start_sec +
        dup.start_ms / 1000.0 - clip.timeline_start_sec)).abs() < 1e-6);
    assert!((dup.end_ms - state.doc.zoom_ranges[0].end_ms - 500.0).abs() < 1e-6);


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
        InspectorControlAction::ToggleEchoCancellation,
        InspectorControlAction::ToggleMixToMono,
        InspectorControlAction::SetLoudnessPreset(openscreen_core::document::LoudnessPreset::YouTube),
        InspectorControlAction::ToggleCaptions,
        InspectorControlAction::SelectCaptionStyle(1),
        InspectorControlAction::SelectCaptionDisplayLang(Some("fr".into())),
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

#[test]
fn mcp_http_server_enforces_bearer_and_allow_edits_gate() {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    use openscreen_core::secrets::{InMemorySecretStore, McpSettings};
    use openscreen_core::store::{next_unique_id, ProjectStore};
    use openscreen_win::mcp_runtime::{load_or_create_mcp_token, McpRuntimeController};

    let root = std::env::temp_dir().join(format!("os_mcp_e2e_{}", next_unique_id("w")));
    let proj_dir = root.join("projects");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let store = ProjectStore::new(&proj_dir);
    let doc = create_demo_project_document();
    store.save_project(doc.clone()).unwrap();

    let vault = InMemorySecretStore::new();
    let token = load_or_create_mcp_token(&vault, &root);
    let mut ctrl = McpRuntimeController::new(proj_dir);
    let st = ctrl.apply_settings(
        &McpSettings {
            enabled: true,
            port: 0,
            allow_edits: false,
        },
        &token,
    );
    assert!(st.running, "MCP server should bind cleanly: {:?}", st.error);
    let port = st.port;

    let send_http = |auth: Option<&str>, json_body: &str| -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let auth_hdr = auth
            .map(|t| format!("Authorization: Bearer {t}\r\n"))
            .unwrap_or_default();
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth_hdr}Content-Length: {}\r\n\r\n{}",
            json_body.len(),
            json_body
        );
        s.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        resp
    };

    let init_req = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    assert!(send_http(None, init_req).contains("401 Unauthorized"));
    let ok_init = send_http(Some(&token), init_req);
    assert!(ok_init.contains("200 OK") && ok_init.contains("openscreen-mcp"), "{ok_init}");

    let tools_list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;
    let tools_resp = send_http(Some(&token), tools_list);
    assert!(tools_resp.contains("createCheckpoint"), "{tools_resp}");

    let trim_call = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "addTrim",
            "arguments": { "projectId": doc.project.id, "startSec": 0.2, "endSec": 0.4 }
        }
    })
    .to_string();
    let blocked = send_http(Some(&token), &trim_call);
    assert!(
        blocked.contains("consentRequired"),
        "expected consentRequired when allow_edits=false: {blocked}"
    );

    let st2 = ctrl.apply_settings(
        &McpSettings {
            enabled: true,
            port,
            allow_edits: true,
        },
        &token,
    );
    assert!(st2.running, "MCP server should rebind when edits are enabled: {:?}", st2.error);
    let ckpt_call = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {
            "name": "createCheckpoint",
            "arguments": { "projectId": doc.project.id, "label": "PreTest" }
        }
    })
    .to_string();
    let ckpt_resp = send_http(Some(&token), &ckpt_call);
    assert!(
        ckpt_resp.contains("200 OK") && !ckpt_resp.contains("\"isError\":true"),
        "{ckpt_resp}"
    );
    let allowed = send_http(Some(&token), &trim_call);
    assert!(
        allowed.contains("200 OK")
            && !allowed.contains("consentRequired")
            && !allowed.contains("\"isError\":true"),
        "{allowed}"
    );

    ctrl.stop();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn style_preset_crud_and_apply_mutates_stage_pixels() {
    use openscreen_core::store::next_unique_id;
    use openscreen_win::presets_store::{appearance_from_editor_state, StylePresetStore};

    let root = std::env::temp_dir().join(format!("os_presets_e2e_{}", next_unique_id("p")));
    std::fs::create_dir_all(&root).unwrap();
    let store = StylePresetStore::new(&root);

    let mut state = EditorPilotState::new(
        create_empty_document("preset_px", "Preset Render", "2026-12-12T00:00:00Z"),
        ThemeMode::Dark,
        "en",
    );
    state.apply_panel_action(InspectorControlAction::SelectWallpaperNum(1));
    let created = store
        .create("Neon Desk", appearance_from_editor_state(&state))
        .unwrap();
    let renamed = store.rename(&created.id, "Neon Studio").unwrap();
    assert_eq!(renamed.name, "Neon Studio");
    store.set_default_for_new(Some(&renamed.id)).unwrap();
    assert_eq!(store.default_preset_id().as_deref(), Some(renamed.id.as_str()));

    state.apply_panel_action(InspectorControlAction::SelectSolidColor(9));
    let gpu = ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");
    let (px_before, layout) = gpu.render_to_bgra_pixels(960, 600, 96.0, &state).unwrap();
    state.apply_style_preset_entry(&renamed);
    let (px_after, _) = gpu.render_to_bgra_pixels(960, 600, 96.0, &state).unwrap();
    let vp = layout.viewport;
    let diff = viewport_pixel_diff_ratio(&px_before, &px_after, 960, 600, vp.x, vp.y, vp.width, vp.height);
    assert!(diff > 0.02, "applying style preset must change stage pixels (diff={diff:.4})");

    store.delete(&renamed.id).unwrap();
    assert!(store.list().iter().all(|e| e.id != renamed.id));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn transcript_edits_and_captions_overlay_mutate_stage_pixels() {
    use openscreen_win::transcript_ops::{build_transcript_words, cut_silences, set_word_text, toggle_trim_for_word};

    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    let words = build_transcript_words(&state.doc, "recording");
    assert!(!words.is_empty());
    let first_word = words[0].clone();
    assert!(set_word_text(
        &mut state.doc,
        &first_word.asset_id,
        &first_word.word_id,
        "Bonjour"
    ));
    assert!(toggle_trim_for_word(&mut state.doc, &first_word));
    let _ = cut_silences(&mut state.doc, 0.4);

    // Un-trim first word so a caption cue is active at playhead 0.6s
    assert!(toggle_trim_for_word(&mut state.doc, &first_word));
    let words_after = build_transcript_words(&state.doc, "recording");
    assert_eq!(words_after[0].text, "Bonjour");
    assert!(!words_after[0].trimmed);
    state.timeline_sec = first_word.start_sec + 0.05;
    state.caption_settings.enabled = false;
    state.sync_caption_settings_to_doc();

    let gpu = ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");
    let (px_off, layout) = gpu.render_to_bgra_pixels(960, 600, 96.0, &state).unwrap();

    state.apply_panel_action(InspectorControlAction::ToggleCaptions);
    state.apply_panel_action(InspectorControlAction::SelectCaptionStyle(1));
    let (px_on, _) = gpu.render_to_bgra_pixels(960, 600, 96.0, &state).unwrap();
    let vp = layout.viewport;
    let diff = viewport_pixel_diff_ratio(&px_off, &px_on, 960, 600, vp.x, vp.y, vp.width, vp.height);
    assert!(diff > 0.001, "enabling captions must visibly render overlay on stage (diff={diff:.5})");
}

#[test]
fn chat_sessions_persist_and_compact_tokens() {
    use openscreen_core::ai::{ChatMessage, ChatRole};
    use openscreen_core::store::next_unique_id;
    use openscreen_win::chat_store::ChatSessionStore;

    let root = std::env::temp_dir().join(format!("os_chat_e2e_{}", next_unique_id("c")));
    let mut store = ChatSessionStore::load(&root, "proj_1");
    let second_id = store.create_session().id.clone();
    assert!(store.select_session(&second_id));
    for i in 0..14 {
        store.active_session_mut().messages.push(ChatMessage {
            id: format!("m_{i}"),
            role: if i % 2 == 0 { ChatRole::User } else { ChatRole::Assistant },
            content: "Tighten pauses, zoom in on active button, keep narration crisp and rhythmic. ".repeat(10),
            created_at: "2026-12-12T00:00:00Z".into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        });
    }
    store.save(&root).unwrap();
    let mut reloaded = ChatSessionStore::load(&root, "proj_1");
    assert_eq!(reloaded.sessions.len(), 2);
    let (reduced, before, after) = reloaded.compact_active_session();
    assert!(reduced, "expected compaction reduction (before={before}, after={after})");
    assert!(after < before);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn shortcuts_rebind_persist_and_reset() {
    use openscreen_core::store::next_unique_id;
    use openscreen_win::shortcuts_store::{ShortcutActionId, ShortcutBinding, ShortcutMap};

    let root = std::env::temp_dir().join(format!("os_sc_e2e_{}", next_unique_id("s")));
    let mut map = ShortcutMap::default_bindings();
    let swapped = ShortcutBinding { vk: b'Z' as u16, ctrl: false, shift: false, alt: false };
    // Rebind AddTrim to 'Z' (held by AddZoom) -> verifies swap + persistence + reset
    map.rebind(ShortcutActionId::AddTrim, swapped);
    assert_eq!(map.match_keydown(b'Z' as u16, false, false, false), Some(ShortcutActionId::AddTrim));
    assert_eq!(map.binding_for(ShortcutActionId::AddZoom).vk, b'T' as u16);
    map.save(&root).unwrap();

    let mut loaded = ShortcutMap::load(&root);
    assert_eq!(loaded.binding_for(ShortcutActionId::AddTrim), swapped);
    loaded.reset_defaults();
    assert_eq!(loaded.binding_for(ShortcutActionId::AddZoom).vk, b'Z' as u16);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn recordings_scan_diagnostics_zip_and_phase3_controls() {
    use openscreen_core::store::next_unique_id;
    use openscreen_win::capture::WgcCaptureConfig;
    use openscreen_win::recordings_store::{build_diagnostics_zip_bytes, scan_recordings_dir};
    use openscreen_win::ui_model::TimelineToolKind;

    let root = std::env::temp_dir().join(format!("os_rec_e2e_{}", next_unique_id("r")));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("take_1.mp4"), vec![7u8; 4096]).unwrap();
    std::fs::write(root.join("proj_1.openscreen"), b"{}").unwrap();
    std::fs::write(root.join("notes.txt"), b"skip").unwrap();
    let entries = scan_recordings_dir(&root);
    assert_eq!(entries.len(), 2);

    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    state.apply_panel_action(InspectorControlAction::ToggleClickImpact);
    assert!(state.click_impact);
    state.apply_panel_action(InspectorControlAction::SetCamCustomBg("C:/bg/studio.png".into()));
    let leg = state.doc.legacy_editor.as_ref().unwrap();
    assert_eq!(
        leg.get("webcamWallpaper").and_then(|v| v.as_str()),
        Some("C:/bg/studio.png")
    );
    assert_eq!(
        leg.get("cursorClickImpact").and_then(|v| v.as_bool()),
        Some(true)
    );
    let _ = TimelineToolKind::AutoFocusAll;

    let zip = build_diagnostics_zip_bytes(&state);
    assert!(zip.starts_with(b"PK\x03\x04"));
    assert_eq!(&zip[zip.len() - 22..zip.len() - 18], b"PK\x05\x06");

    let cfg = WgcCaptureConfig {
        source_type: "window".into(),
        source_id: "12345".into(),
        ..WgcCaptureConfig::default()
    };
    let json = serde_json::to_string(&cfg).unwrap();
    assert!(json.contains("\"sourceType\":\"window\""));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn p0_1_output_gain_unification_label_linear_load_and_undo() {
    use openscreen_win::ui_model::InspectorFacet;

    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    state.facet = InspectorFacet::Audio;

    // Canonical SSOT mapping: 0% -> -12.0 dB, 100% -> 0.0 dB, 150% -> +6.0 dB, 200% -> +12.0 dB
    for (pct, expected_db) in [
        (0.0_f32, -12.0_f32),
        (100.0_f32, 0.0_f32),
        (150.0_f32, 6.0_f32),
        (200.0_f32, 12.0_f32),
    ] {
        state.apply_panel_action(InspectorControlAction::SetOutputGain(pct));
        assert!((state.output_gain_db() - expected_db).abs() < 1e-4);
        assert!(
            (state.output_gain_linear() - 10.0_f32.powf(expected_db / 20.0)).abs() < 1e-4,
            "linear gain mismatch at {pct}%"
        );
        let stored_db = state
            .doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.get("audioGainDb"))
            .and_then(|v| v.as_f64())
            .expect("audioGainDb stored");
        assert!((stored_db as f32 - expected_db).abs() < 1e-4);
    }

    // Fresh load MUST restore persisted `audioGainDb` instead of hardcoding 100%.
    let mut doc_with_gain = create_demo_project_document();
    doc_with_gain.legacy_editor = Some(serde_json::json!({ "audioGainDb": -6.0 }));
    let loaded = EditorPilotState::new(doc_with_gain, ThemeMode::Dark, "en");
    assert!((loaded.output_gain_pct - 50.0).abs() < 1e-4);
    assert!((loaded.output_gain_db() - (-6.0)).abs() < 1e-4);
    assert!((loaded.output_gain_linear() - 10.0_f32.powf(-6.0 / 20.0)).abs() < 1e-4);

    // Legacy `outputGainDb` alias also restores cleanly on load & mixer init.
    let mut doc_alias = create_demo_project_document();
    doc_alias.legacy_editor = Some(serde_json::json!({ "outputGainDb": 9.0 }));
    let loaded_alias = EditorPilotState::new(doc_alias.clone(), ThemeMode::Dark, "en");
    assert!((loaded_alias.output_gain_db() - 9.0).abs() < 1e-4);
    let mixer = SharedAudioMixerState::new(doc_alias, 48_000);
    assert!((mixer.output_gain_linear - 10.0_f32.powf(9.0 / 20.0)).abs() < 1e-4);

    // Undo reverts gain back to previous value (and 100% / 0 dB when key absent).
    let mut undo_state =
        EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    undo_state.apply_panel_action(InspectorControlAction::SetOutputGain(175.0));
    assert!((undo_state.output_gain_db() - 9.0).abs() < 1e-4);
    assert!(undo_state.undo().is_some());
    assert!((undo_state.output_gain_pct - 100.0).abs() < 1e-4);
    assert!(undo_state.output_gain_db().abs() < 1e-4);

    // SSOT single-application guarantee: setting `audioGainDb = +6.0` on `doc` AND syncing
    // `mixer.output_gain_linear = state.output_gain_linear()` must apply `+6 dB` ONCE (`1.995x`),
    // NEVER double-applying `audio_live` + `output_gain_linear` (`+12 dB = 3.98x`).
    let mut gain_state =
        EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    let mut m_zero = SharedAudioMixerState::new(gain_state.doc.clone(), 48_000);
    m_zero.synthesize_test_tone = true;
    m_zero.clock.playing = true;
    let mut buf0 = vec![0.0_f32; 960 * 2];
    let snap0 = m_zero.render_block(&mut buf0);

    gain_state.apply_panel_action(InspectorControlAction::SetOutputGain(150.0)); // +6.0 dB
    let mut m_six = SharedAudioMixerState::new(gain_state.doc.clone(), 48_000);
    m_six.output_gain_linear = gain_state.output_gain_linear();
    m_six.synthesize_test_tone = true;
    m_six.clock.playing = true;
    let mut buf6 = vec![0.0_f32; 960 * 2];
    let snap6 = m_six.render_block(&mut buf6);
    let expected_ratio = 10.0_f32.powf(6.0 / 20.0);
    assert!(
        (snap6.peak_level / snap0.peak_level - expected_ratio).abs() < 0.03,
        "expected single +6 dB ratio ({expected_ratio:.3}x), got {:.3}x (peak0={}, peak6={})",
        snap6.peak_level / snap0.peak_level,
        snap0.peak_level,
        snap6.peak_level
    );
}

#[test]
fn p0_3_style_preset_persists_all_fields_including_3d_cursor_theme() {
    use openscreen_win::presets_store::{StylePresetAppearance, StylePresetEntry};
    use openscreen_win::ui_model::{
        CamAnchorKind, CamBackgroundMode, CamLayoutPreset, CamMaskShape, FrameStyleKind,
        FrameThemeKind, ShadowLevelKind, WallpaperMotionKind,
    };

    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    // Pre-populate a stale wallpaperGradient to verify style presets clear it too.
    state.apply_panel_action(InspectorControlAction::SelectGradientPreset(0));
    assert!(
        state
            .doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.get("wallpaperGradient"))
            .is_some()
    );

    let preset = StylePresetEntry {
        id: "preset_3d_studio".into(),
        name: "3D Studio Full".into(),
        builtin: false,
        default_for_new: false,
        appearance: StylePresetAppearance {
            wallpaper_value: "/wallpapers/wallpaper7.jpg".into(),
            wallpaper_motion: WallpaperMotionKind::Aurora,
            bg_blur_pct: 40.0,
            aspect_ratio: "9:16".into(),
            frame_style: FrameStyleKind::Laptop,
            frame_theme: FrameThemeKind::Light,
            shadow_level: ShadowLevelKind::Strong,
            padding_pct: 28.0,
            roundness_px: 24.0,
            motion_blur_pct: 45.0,
            cam_preset: CamLayoutPreset::DualFrame,
            cam_shape: CamMaskShape::Rectangle,
            cam_anchor: CamAnchorKind::TopLeft,
            cam_size_pct: 32.0,
            cam_bg_mode: CamBackgroundMode::Blur,
            cam_shadow: ShadowLevelKind::Light,
            cursor_theme: "studio-ink".into(),
            cursor_size: 225.0,
            cursor_smooth: false,
            cursor_3d: true,
            click_bounce: false,
            click_impact: true,
            loudness_preset: Some(openscreen_core::document::LoudnessPreset::YouTube),
            lut_preset: Some("cinematic-warm".into()),
            lut_custom_path: None,
            lut_intensity: 0.75,
        },
    };
    state.style_presets.push(preset);
    state.apply_panel_action(InspectorControlAction::ApplyStylePresetById(
        "preset_3d_studio".into(),
    ));

    let leg = state
        .doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .expect("legacy_editor object");
    assert!(leg.get("wallpaperGradient").is_none());
    assert_eq!(leg.get("wallpaper").and_then(|v| v.as_str()), Some("/wallpapers/wallpaper7.jpg"));
    assert_eq!(leg.get("wallpaperMotion").and_then(|v| v.as_str()), Some("aurora"));
    assert!((leg.get("backgroundBlur").and_then(|v| v.as_f64()).unwrap() - 0.40).abs() < 1e-4);
    assert_eq!(leg.get("aspectRatio").and_then(|v| v.as_str()), Some("9:16"));
    assert_eq!(leg.get("frame").and_then(|v| v.as_str()), Some("laptop"));
    assert_eq!(leg.get("frameTheme").and_then(|v| v.as_str()), Some("light"));
    assert!((leg.get("shadowIntensity").and_then(|v| v.as_f64()).unwrap() - 0.90).abs() < 1e-4);
    assert!((leg.get("padding").and_then(|v| v.as_f64()).unwrap() - 28.0).abs() < 1e-4);
    assert!((leg.get("borderRadius").and_then(|v| v.as_f64()).unwrap() - 24.0).abs() < 1e-4);
    assert!((leg.get("motionBlurAmount").and_then(|v| v.as_f64()).unwrap() - 0.45).abs() < 1e-4);
    assert_eq!(leg.get("webcamLayoutPreset").and_then(|v| v.as_str()), Some("dual-frame"));
    assert_eq!(leg.get("showWebcam").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(leg.get("webcamMaskShape").and_then(|v| v.as_str()), Some("rectangle"));
    assert_eq!(leg.get("webcamAnchor").and_then(|v| v.as_str()), Some("top-left"));
    assert!((leg.get("webcamSizePreset").and_then(|v| v.as_f64()).unwrap() - 32.0).abs() < 1e-4);
    assert_eq!(leg.get("webcamBackgroundMode").and_then(|v| v.as_str()), Some("blur"));
    assert!((leg.get("webcamShadowIntensity").and_then(|v| v.as_f64()).unwrap() - 0.30).abs() < 1e-4);
    assert_eq!(leg.get("cursorTheme").and_then(|v| v.as_str()), Some("studio-ink"));
    assert!((leg.get("cursorSize").and_then(|v| v.as_f64()).unwrap() - 4.5).abs() < 1e-4);
    assert!((leg.get("cursorSmoothing").and_then(|v| v.as_f64()).unwrap() - 0.0).abs() < 1e-4);
    assert_eq!(leg.get("cursorModel3d").and_then(|v| v.as_bool()), Some(true));
    assert!((leg.get("cursorClickBounce").and_then(|v| v.as_f64()).unwrap() - 0.0).abs() < 1e-4);
    assert_eq!(leg.get("cursorClickImpact").and_then(|v| v.as_bool()), Some(true));

    // Verify full save -> reload round-trip preserves ALL 20+ fields cleanly.
    let reloaded = EditorPilotState::new(state.doc.clone(), ThemeMode::Dark, "en");
    assert_eq!(reloaded.wallpaper_motion, WallpaperMotionKind::Aurora);
    assert_eq!(reloaded.shadow_level, ShadowLevelKind::Strong);
    assert!((reloaded.motion_blur_pct - 45.0).abs() < 1e-3);
    assert_eq!(reloaded.cam_layout_preset, CamLayoutPreset::DualFrame);
    assert_eq!(reloaded.cam_mask_shape, CamMaskShape::Rectangle);
    assert_eq!(reloaded.cam_anchor, CamAnchorKind::TopLeft);
    assert_eq!(reloaded.cam_bg_mode, CamBackgroundMode::Blur);
    assert_eq!(reloaded.cursor_theme, "studio-ink");
    assert!((reloaded.cursor_size_pct - 225.0).abs() < 1e-3);
    assert!(!reloaded.cursor_smoothing);
    assert!(reloaded.cursor_3d);
    assert!(!reloaded.cursor_click_bounce);
    assert!(reloaded.click_impact);
}

#[test]
fn p0_5_studio_preset_clears_prior_wallpaper_gradient() {
    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    state.apply_panel_action(InspectorControlAction::SelectGradientPreset(1));
    assert!(
        state
            .doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.get("wallpaperGradient"))
            .is_some(),
        "precondition: gradient preset sets wallpaperGradient"
    );

    state.apply_panel_action(InspectorControlAction::ApplyStudioPreset(0));
    let leg = state
        .doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .expect("legacy_editor object");
    assert!(
        leg.get("wallpaperGradient").is_none(),
        "ApplyStudioPreset MUST clear stale wallpaperGradient so it never overrides the preset"
    );
    let scene = build_scene_description(
        &state.doc,
        SceneOutput {
            width: 1280,
            height: 720,
            fps: Some(60.0),
        },
    );
    assert_ne!(
        serde_json::to_string(&scene.background).unwrap().contains("gradient"),
        !state.wallpaper_value.contains("gradient"),
        "Scene background must reflect studio preset wallpaper, not stale gradient"
    );
}

#[test]
fn p1_cursor_smoothing_bounce_click_sound_and_as_arrow_persist_across_load_and_undo() {
    let mut state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
    assert!(state.cursor_smoothing);
    assert!(state.cursor_click_bounce);
    assert!(!state.cursor_click_sound);
    assert!(state.cursor_as_arrow.is_empty());

    state.apply_panel_action(InspectorControlAction::ToggleCursorSmooth);
    state.apply_panel_action(InspectorControlAction::ToggleClickBounce);
    state.apply_panel_action(InspectorControlAction::ToggleCursorClickSound);
    state.apply_panel_action(InspectorControlAction::SetCursorClickVolumeDb(-9.0));
    state.apply_panel_action(InspectorControlAction::ToggleCursorType("text".into()));
    state.apply_panel_action(InspectorControlAction::ToggleCursorType("pointer".into()));

    assert!(!state.cursor_smoothing);
    assert!(!state.cursor_click_bounce);
    assert!(state.cursor_click_sound);
    assert!((state.cursor_click_volume_db - (-9.0)).abs() < 1e-4);
    assert_eq!(state.cursor_as_arrow, vec!["text".to_string(), "pointer".to_string()]);

    // Fresh reload MUST read persisted cursorSmoothing/cursorClickBounce (not hardcoded true!).
    let reloaded = EditorPilotState::new(state.doc.clone(), ThemeMode::Dark, "en");
    assert!(!reloaded.cursor_smoothing);
    assert!(!reloaded.cursor_click_bounce);
    assert!(reloaded.cursor_click_sound);
    assert!((reloaded.cursor_click_volume_db - (-9.0)).abs() < 1e-4);
    assert_eq!(reloaded.cursor_as_arrow, vec!["text".to_string(), "pointer".to_string()]);

    // Undo step-by-step restores every single cursor field via `sync_cached_fields_from_doc`.
    assert!(state.undo().is_some());
    assert_eq!(state.cursor_as_arrow, vec!["text".to_string()]);
    assert!(state.undo().is_some());
    assert!(state.cursor_as_arrow.is_empty());
    assert!(state.undo().is_some());
    assert!((state.cursor_click_volume_db - 0.0).abs() < 1e-4);
    assert!(state.undo().is_some());
    assert!(!state.cursor_click_sound);
    assert!(state.undo().is_some());
    assert!(state.cursor_click_bounce);
    assert!(state.undo().is_some());
    assert!(state.cursor_smoothing);
}

#[test]
fn p1_wasapi_loudness_gain_scales_primary_and_voiceover_not_music() {
    use openscreen_core::document::{AssetKind, AudioTrackKind, AxcutAsset, AxcutAudioTrack};
    use openscreen_win::audio_wasapi::DecodedAssetPcm;
    use std::sync::Arc;

    let mut doc = create_demo_project_document();
    let primary_id = doc.timeline.clips[0].asset_id.clone();
    doc.assets.push(AxcutAsset {
        id: "vo_asset".into(),
        kind: AssetKind::Audio,
        label: "VO".into(),
        original_path: "vo.wav".into(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(5.0),
        size_bytes: None,
        video: None,
        audio: None,
        transcription_failure: None,
        camera_track: None,
    });
    doc.assets.push(AxcutAsset {
        id: "mus_asset".into(),
        kind: AssetKind::Audio,
        label: "Music".into(),
        original_path: "music.wav".into(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(5.0),
        size_bytes: None,
        video: None,
        audio: None,
        transcription_failure: None,
        camera_track: None,
    });
    doc.audio_tracks.push(AxcutAudioTrack {
        id: "tr_vo".into(),
        track_id: None,
        start_ms: 0.0,
        end_ms: 4000.0,
        clip_id: None,
        source_start_sec: Some(0.0),
        source_end_sec: Some(4.0),
        asset_id: "vo_asset".into(),
        kind: AudioTrackKind::Voiceover,
        gain_db: 0.0,
        fade_in_ms: 0,
        fade_out_ms: 0,
        muted: false,
        offset_ms: 0,
        duration_sec: 4.0,
        loop_enabled: false,
        loop_start_sec: None,
        end_overflow_ms: None,
        label: "VO".into(),
        origin: openscreen_core::document::RegionOrigin::User,
        level_keys: Vec::new(),
    });
    doc.audio_tracks.push(AxcutAudioTrack {
        id: "tr_mus".into(),
        track_id: None,
        start_ms: 0.0,
        end_ms: 4000.0,
        clip_id: None,
        source_start_sec: Some(0.0),
        source_end_sec: Some(4.0),
        asset_id: "mus_asset".into(),
        kind: AudioTrackKind::Music,
        gain_db: 0.0,
        fade_in_ms: 0,
        fade_out_ms: 0,
        muted: false,
        offset_ms: 0,
        duration_sec: 4.0,
        loop_enabled: false,
        loop_start_sec: None,
        end_overflow_ms: None,
        label: "Music".into(),
        origin: openscreen_core::document::RegionOrigin::User,
        level_keys: Vec::new(),
    });

    let const_pcm = Arc::new(DecodedAssetPcm::from_mono(vec![0.1_f32; 48_000], 48_000));

    // 1. Primary clip scales with `asset_loudness_gain`.
    let mut mixer_primary = SharedAudioMixerState::new(doc.clone(), 48_000);
    mixer_primary.clock.playing = true;
    mixer_primary.asset_pcm.insert(primary_id.clone(), Arc::clone(&const_pcm));
    let mut buf1 = vec![0.0_f32; 480 * 2];
    let s1 = mixer_primary.render_block(&mut buf1);
    mixer_primary.clock.timeline_sec = 0.0;
    mixer_primary.asset_loudness_gain.insert(primary_id.clone(), 2.0);
    let mut buf2 = vec![0.0_f32; 480 * 2];
    let s2 = mixer_primary.render_block(&mut buf2);
    assert!(
        (s2.peak_level - s1.peak_level * 2.0).abs() < 1e-3,
        "primary loudness gain 2x expected {} got {}",
        s1.peak_level * 2.0,
        s2.peak_level
    );

    // 2. Voiceover track scales with `asset_loudness_gain`.
    let mut mixer_vo = SharedAudioMixerState::new(doc.clone(), 48_000);
    mixer_vo.clock.playing = true;
    mixer_vo.clock.mute_recording = true;
    mixer_vo.asset_pcm.insert("vo_asset".into(), Arc::clone(&const_pcm));
    let mut bv1 = vec![0.0_f32; 480 * 2];
    let sv1 = mixer_vo.render_block(&mut bv1);
    mixer_vo.clock.timeline_sec = 0.0;
    mixer_vo.asset_loudness_gain.insert("vo_asset".into(), 2.0);
    let mut bv2 = vec![0.0_f32; 480 * 2];
    let sv2 = mixer_vo.render_block(&mut bv2);
    assert!(
        (sv2.peak_level - sv1.peak_level * 2.0).abs() < 1e-3,
        "voiceover loudness gain 2x expected {} got {}",
        sv1.peak_level * 2.0,
        sv2.peak_level
    );

    // 3. Music track ignores `asset_loudness_gain` (matching Export `audio.rs:2216`).
    let mut mixer_mus = SharedAudioMixerState::new(doc, 48_000);
    mixer_mus.clock.playing = true;
    mixer_mus.clock.mute_recording = true;
    mixer_mus.asset_pcm.insert("mus_asset".into(), Arc::clone(&const_pcm));
    let mut bm1 = vec![0.0_f32; 480 * 2];
    let sm1 = mixer_mus.render_block(&mut bm1);
    mixer_mus.clock.timeline_sec = 0.0;
    mixer_mus.asset_loudness_gain.insert("mus_asset".into(), 2.0);
    let mut bm2 = vec![0.0_f32; 480 * 2];
    let sm2 = mixer_mus.render_block(&mut bm2);
    assert!(
        (sm2.peak_level - sm1.peak_level).abs() < 1e-4,
        "music track must NOT apply voice loudness gain (before={}, after={})",
        sm1.peak_level,
        sm2.peak_level
    );
}

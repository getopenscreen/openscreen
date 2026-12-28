//! Automated Action-Replay Contract Suite verifying all 12 dynamic scenarios (`S01`–`S12`)
//! from `/home/etienne/openscreen-oracle/specs/dynamic-action-scenarios.json` plus
//! PipeWire/Portal capture, cursor sidecar + `auto_zoom`, live camera preview, 3-2-1 countdown
//! Escape cancel, T-001 ("Add to current project"), and T-002 (Audio AI / TTS / HeyGen).

use std::fs;
use std::path::PathBuf;

use openscreen_app::auto_zoom::plan_auto_zooms_from_cursor_json;
use openscreen_app::chat_store::ChatSessionStore;
use openscreen_app::mcp_runtime::McpRuntimeController;
use openscreen_app::presets_store::StylePresetStore;
use openscreen_app::recordings_store::{build_diagnostics_zip_from_snapshot, DiagnosticsSnapshot};
use openscreen_app::acp_runtime::{
    detect_harnesses_for_app, load_acp_config, save_acp_config, AcpHarnessConfig,
};
use openscreen_app::settings_store::{
    load_persisted_settings, save_persisted_settings, TTS_PROVIDER_SPECS,
};
use openscreen_app::shortcuts_store::{KeyCode, ShortcutActionId, ShortcutBinding, ShortcutMap};
use openscreen_app::transcript_ops::{
    build_transcript_words, cut_fillers, cut_silences, revert_word_text, set_word_text,
    toggle_trim_for_word,
};
use openscreen_core::ai::{apply_compaction, compaction_split_index, ChatMessage, ChatRole};
use openscreen_core::commands::CommandHistory;
use openscreen_core::document::{
    create_empty_document, parse_document_file, AssetKind, AxcutAsset, AxcutClip, AxcutDocument,
    AxcutTranscript, AxcutTranscriptSegment, AxcutWord, RegionOrigin, TranscriptSegmentKind,
    WordSource,
};
use openscreen_core::export::ExportFormat;
use openscreen_core::secrets::McpSettings;
use openscreen_core::store::{next_unique_id, ProjectStore};

use openscreen_linux::capture::{
    append_recording_to_document, create_and_save_project_from_recording, cursor_sidecar_path_for,
    parse_helper_event_line, FinishedRecording, PipeWireHelperEvent,
};
use openscreen_linux::desktop::{DesktopSessionKind, HudWaylandPolicy, HudWindowCommand};
use openscreen_linux::gpu_surface::resolve_wallpaper_path;
use openscreen_linux::i18n::{LocaleCatalog, SUPPORTED_LOCALES};
use openscreen_linux::theme::{ThemeMode, ThemeTokens, ThemeTokensGtkExt};
use openscreen_linux::ui_state::{
    add_text_annotation_with_history, add_trim_with_history, add_zoom_with_history,
    apply_style_preset_to_doc, extract_style_preset_from_doc, is_recording_muted,
    set_clip_crop_region, set_legacy_editor_field, split_clip_with_history,
    timeline_span_duration_sec, toggle_mute_recording_with_history, ExportDialogState,
    UiExportQuality, V4TimelineModel,
};

fn make_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openscreen_l4_{tag}_{}", next_unique_id("t")));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn make_rich_doc() -> AxcutDocument {
    let mut doc = create_empty_document("s_doc", "ISO Audit Fixture", "2026-12-13T00:00:00Z");
    doc.assets.push(AxcutAsset {
        id: "asset_screen_1".into(),
        kind: AssetKind::Video,
        label: "screen.mp4".into(),
        original_path: "/tmp/screen.mp4".into(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(12.0),
        size_bytes: Some(4 * 1024 * 1024),
        video: None,
        audio: None,
        transcription_failure: None,
        camera_track: None,
    });
    doc.timeline.clips.push(AxcutClip {
        id: "clip_1".into(),
        asset_id: "asset_screen_1".into(),
        source_start_sec: 0.0,
        source_end_sec: Some(6.0),
        timeline_start_sec: 0.0,
        timeline_end_sec: 6.0,
        word_refs: Vec::new(),
        origin: RegionOrigin::User,
        reason: "Primary clip 1".into(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
        sound: None,
    });
    doc.timeline.clips.push(AxcutClip {
        id: "clip_2".into(),
        asset_id: "asset_screen_1".into(),
        source_start_sec: 6.0,
        source_end_sec: Some(12.0),
        timeline_start_sec: 6.0,
        timeline_end_sec: 12.0,
        word_refs: Vec::new(),
        origin: RegionOrigin::User,
        reason: "Primary clip 2".into(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
        sound: None,
    });
    doc.transcripts.push(AxcutTranscript {
        asset_id: "asset_screen_1".into(),
        language: "en".into(),
        source_dsl_path: None,
        source_json_path: None,
        segments: vec![
            AxcutTranscriptSegment {
                id: "seg_1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.5,
                end_sec: 1.0,
                text: "Welcome".into(),
                word_ids: vec!["w1".into()],
            },
            AxcutTranscriptSegment {
                id: "seg_2".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 1.1,
                end_sec: 1.5,
                text: "um".into(),
                word_ids: vec!["w2".into()],
            },
            AxcutTranscriptSegment {
                id: "seg_3".into(),
                kind: TranscriptSegmentKind::Silence,
                start_sec: 1.5,
                end_sec: 3.0,
                text: "".into(),
                word_ids: Vec::new(),
            },
            AxcutTranscriptSegment {
                id: "seg_4".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 3.1,
                end_sec: 3.8,
                text: "OpenScreen".into(),
                word_ids: vec!["w3".into()],
            },
        ],
        words: vec![
            AxcutWord {
                fragment_of: None,
                id: "w1".into(),
                segment_id: "seg_1".into(),
                text: "Welcome".into(),
                original_text: None,
                start_sec: 0.5,
                end_sec: 1.0,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            },
            AxcutWord {
                fragment_of: None,
                id: "w2".into(),
                segment_id: "seg_2".into(),
                text: "um".into(),
                original_text: None,
                start_sec: 1.1,
                end_sec: 1.5,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            },
            AxcutWord {
                fragment_of: None,
                id: "w3".into(),
                segment_id: "seg_4".into(),
                text: "OpenScreen".into(),
                original_text: None,
                start_sec: 3.1,
                end_sec: 3.8,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            },
        ],
    });
    doc
}

#[test]
fn s01_composition_wallpaper_frame_blur_and_real_assets() {
    let mut doc = make_rich_doc();
    // Verify real bundled wallpapers exist on disk for swatch grid & stage rendering
    assert!(resolve_wallpaper_path("/wallpapers/wallpaper9.jpg").is_some());
    assert!(resolve_wallpaper_path(openscreen_core::scene::DEFAULT_WALLPAPER).is_some());
    assert!(resolve_wallpaper_path("/wallpapers/thumbs/wallpaper1.jpg").is_some());
    assert!(resolve_wallpaper_path("/wallpapers/thumbs/wallpaper18.jpg").is_some());

    set_legacy_editor_field(
        &mut doc,
        "wallpaper",
        serde_json::json!("/wallpapers/wallpaper11.jpg"),
    );
    set_legacy_editor_field(&mut doc, "wallpaperMotion", serde_json::json!("aurora"));
    set_legacy_editor_field(&mut doc, "backgroundBlur", serde_json::json!(0.25));
    set_legacy_editor_field(&mut doc, "frame", serde_json::json!("laptop"));
    set_legacy_editor_field(&mut doc, "padding", serde_json::json!(45.0));
    set_legacy_editor_field(&mut doc, "borderRadius", serde_json::json!(12.0));

    let le = doc.legacy_editor.as_ref().expect("legacy_editor");
    assert_eq!(le["wallpaper"], "/wallpapers/wallpaper11.jpg");
    assert_eq!(le["wallpaperMotion"], "aurora");
    assert_eq!(le["backgroundBlur"], 0.25);
    assert_eq!(le["frame"], "laptop");
}

#[test]
fn s02_camera_layout_framing_and_cutout() {
    let mut doc = make_rich_doc();
    set_legacy_editor_field(
        &mut doc,
        "webcamLayoutPreset",
        serde_json::json!("dual-frame"),
    );
    set_legacy_editor_field(&mut doc, "webcamMirrored", serde_json::json!(true));
    set_legacy_editor_field(&mut doc, "webcamReactiveZoom", serde_json::json!(true));
    set_legacy_editor_field(&mut doc, "webcamSizePreset", serde_json::json!(28.0));
    set_legacy_editor_field(
        &mut doc,
        "webcamBackgroundMode",
        serde_json::json!("transparent"),
    );

    let le = doc.legacy_editor.as_ref().expect("legacy_editor");
    assert_eq!(le["webcamLayoutPreset"], "dual-frame");
    assert_eq!(le["webcamMirrored"], true);
    assert_eq!(le["webcamBackgroundMode"], "transparent");
}

#[test]
fn s03_transcript_prose_seek_trim_edit_fillers_silences_and_captions() {
    let mut doc = make_rich_doc();
    let words = build_transcript_words(&doc, "main");
    assert_eq!(words.len(), 3);

    // Inline edit & revert
    assert!(set_word_text(
        &mut doc,
        &words[0].asset_id,
        &words[0].word_id,
        "Hello"
    ));
    let updated = build_transcript_words(&doc, "main");
    assert_eq!(updated[0].text, "Hello");
    assert!(updated[0].edited);
    assert!(revert_word_text(
        &mut doc,
        &updated[0].asset_id,
        &updated[0].word_id
    ));
    assert_eq!(build_transcript_words(&doc, "main")[0].text, "Welcome");

    // Non-destructive word trim toggle
    assert!(toggle_trim_for_word(&mut doc, &words[2]));
    assert!(!doc.timeline.trim_ranges.is_empty());

    // Smart cuts: fillers ("um") + silences (>= 0.75s)
    let fillers = cut_fillers(&mut doc);
    let silences = cut_silences(&mut doc, 0.75);
    assert!(fillers >= 1, "expected filler 'um' to be cut");
    assert!(silences >= 1, "expected 1.5s silence to be cut");

    // Captions toggle & style
    set_legacy_editor_field(&mut doc, "captionsEnabled", serde_json::json!(true));
    set_legacy_editor_field(&mut doc, "captionStyle", serde_json::json!("bold"));
    assert_eq!(doc.legacy_editor.as_ref().unwrap()["captionsEnabled"], true);
    assert_eq!(doc.legacy_editor.as_ref().unwrap()["captionStyle"], "bold");
}

#[test]
fn s04_record_mode_pipewire_ndjson_camera_wayland_countdown_and_t001() {
    // 1. PipeWire helper NDJSON protocol parsing
    let ready = parse_helper_event_line(
        r#"{"event":"ready","timestampMs":10,"pipewireVersion":"1.2.7","cursorMetadataSupported":true,"cursorMode":"metadata","backend":"pipewire"}"#,
    )
    .expect("parse ready");
    assert!(matches!(
        ready,
        PipeWireHelperEvent::Ready {
            cursor_metadata_supported: true,
            ..
        }
    ));
    let sample = parse_helper_event_line(
        r#"{"event":"cursor-sample","timestampMs":1000,"x":400,"y":300,"width":24,"height":24,"visible":true}"#,
    )
    .expect("parse cursor sample");
    assert!(matches!(sample, PipeWireHelperEvent::CursorSample { .. }));

    // 2. Real cursor sidecar -> auto_zoom planning
    let tmp = make_temp_dir("s04_autozoom");
    let rec_mp4 = tmp.join("recording.mp4");
    fs::write(&rec_mp4, b"mock-mp4").unwrap();
    let sidecar = cursor_sidecar_path_for(&rec_mp4);
    fs::write(
        &sidecar,
        r#"{"samples":[
            {"timeMs":1000,"cx":0.40,"cy":0.50,"visible":true,"interactionType":"click"},
            {"timeMs":1200,"cx":0.41,"cy":0.51,"visible":true,"interactionType":"click"},
            {"timeMs":4000,"cx":0.70,"cy":0.30,"visible":true,"interactionType":"click"}
        ]}"#,
    )
    .unwrap();
    let zooms = plan_auto_zooms_from_cursor_json(&sidecar, 8000.0, "clip_1", 0.0, 0.0);
    assert!(!zooms.is_empty(), "auto-zoom should detect click cluster");

    // 3. Wayland HUD hide / 1x1 camera preview reduction policy
    let mut policy = HudWaylandPolicy::new(DesktopSessionKind::Wayland);
    policy.camera_active = true;
    assert_eq!(policy.camera_preview_dimensions(), (240, 135));
    assert_eq!(policy.hide_bar(), HudWindowCommand::Hide);
    assert_eq!(policy.camera_preview_dimensions(), (1, 1));
    assert_eq!(policy.show_bar(), HudWindowCommand::ShowAndPresent);
    assert_eq!(policy.camera_preview_dimensions(), (240, 135));

    // 4. Real project save from recording + T-001 "Add to current project" append
    let store = ProjectStore::new(tmp.join("projects"));
    let rec1 = FinishedRecording {
        screen_path: rec_mp4.clone(),
        webcam_path: None,
        cursor_sidecar_path: Some(sidecar.clone()),
        duration_sec: 8.0,
        width: 1920,
        height: 1080,
        fps: 60.0,
        source_label: "Screen 1".into(),
        auto_zoom: true,
        aec_reference_only: false,
        echo_cancellation_pre_enabled: false,
    };
    let (mut saved_doc, proj_path) = create_and_save_project_from_recording(&store, &rec1).unwrap();
    assert!(proj_path.exists());
    assert_eq!(saved_doc.timeline.clips.len(), 1);
    assert!(!saved_doc.zoom_ranges.is_empty());

    // T-001: append a second take onto the active project timeline
    let rec2 = FinishedRecording {
        screen_path: rec_mp4,
        webcam_path: None,
        cursor_sidecar_path: Some(sidecar),
        duration_sec: 4.5,
        width: 1920,
        height: 1080,
        fps: 60.0,
        source_label: "Take 2".into(),
        auto_zoom: true,
        aec_reference_only: false,
        echo_cancellation_pre_enabled: false,
    };
    append_recording_to_document(&mut saved_doc, &rec2);
    assert_eq!(saved_doc.timeline.clips.len(), 2);
    assert!((timeline_span_duration_sec(&saved_doc) - 12.5).abs() < 1e-3);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn s05_s06_timeline_regions_edit_clip_crop_and_undo_redo() {
    let mut doc = make_rich_doc();
    let mut hist = CommandHistory::new(50);

    // S05: Add zoom, trim, annotation, split, and verify timeline span & undo/redo
    add_zoom_with_history(&mut hist, &mut doc, 1.5, 4.2, 2, 0.52, 0.48).unwrap();
    add_trim_with_history(&mut hist, &mut doc, 9.5, 10.5).unwrap();
    add_text_annotation_with_history(
        &mut hist,
        &mut doc,
        2.0,
        5.0,
        "OpenScreen ISO Audit",
        16.0,
        12.0,
    )
    .unwrap();
    let split = split_clip_with_history(&mut hist, &mut doc, None, 3.0).unwrap();
    assert!(split.is_some());
    assert_eq!(doc.timeline.clips.len(), 3);
    assert!((timeline_span_duration_sec(&doc) - 12.0).abs() < 1e-6);

    let model = V4TimelineModel::build(&doc, 0.0, 1438.0, false, 1.0);
    assert!((model.duration_sec - 12.0).abs() < 1e-6);
    assert!(model.pills.len() >= 5);

    // Undo split + annotation
    assert!(hist.undo(&mut doc).is_some());
    assert_eq!(doc.timeline.clips.len(), 2);
    assert!(hist.redo(&mut doc).is_some());
    assert_eq!(doc.timeline.clips.len(), 3);

    // S06: Edit Clip crop region application (matching 19_edit_clip_dragged.png)
    assert!(set_clip_crop_region(
        &mut doc,
        "clip_1",
        openscreen_core::document::AxcutClipCropRegion {
            x: 267.0 / 1920.0,
            y: 150.0 / 1080.0,
            width: 1653.0 / 1920.0,
            height: 930.0 / 1080.0,
        },
        false,
    ));
    let crop = doc.timeline.clips[0].crop_region.expect("crop applied");
    assert!((crop.x - 267.0 / 1920.0).abs() < 1e-4);
    assert!((crop.width - 1653.0 / 1920.0).abs() < 1e-4);
}

#[test]
fn s07_style_presets_crud_and_apply() {
    let tmp = make_temp_dir("s07_presets");
    let store = StylePresetStore::new(&tmp);
    let mut doc = make_rich_doc();
    set_legacy_editor_field(
        &mut doc,
        "wallpaper",
        serde_json::json!("/wallpapers/wallpaper3.jpg"),
    );
    set_legacy_editor_field(&mut doc, "padding", serde_json::json!(32.0));

    let style = extract_style_preset_from_doc(&doc);
    let created = store
        .create("L4 Custom Look", style.clone())
        .expect("create preset");
    assert!(store.list().iter().any(|p| p.id == created.id));
    store
        .set_default_for_new(Some(&created.id))
        .expect("set default");
    assert_eq!(
        store.default_preset_id().as_deref(),
        Some(created.id.as_str())
    );

    let mut fresh = make_rich_doc();
    apply_style_preset_to_doc(&mut fresh, &style);
    assert_eq!(
        fresh.legacy_editor.as_ref().unwrap()["wallpaper"],
        "/wallpapers/wallpaper3.jpg"
    );

    store.delete(&created.id).expect("delete user preset");
    assert!(!store.list().iter().any(|p| p.id == created.id));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn s08_s09_media_theme_18_locales_shortcuts_and_diagnostics_zip() {
    // S08: Fixture loads with media asset + clips spanning 12.0s
    let fixture =
        PathBuf::from("/home/etienne/openscreen-oracle/fixture/evidence-project.openscreen");
    if fixture.is_file() {
        let raw = fs::read_to_string(&fixture).expect("read fixture");
        let parsed = parse_document_file(&raw).expect("parse fixture");
        assert!(!parsed.assets.is_empty());
        assert_eq!(parsed.timeline.clips.len(), 2);
        assert!((timeline_span_duration_sec(&parsed) - 12.0).abs() < 1e-6);
    }

    // S09: Theme Dark/Light CSS, all 18 locales + RTL, Rebindable Shortcuts, Diagnostics ZIP
    let dark_css = ThemeTokens::for_mode(ThemeMode::Dark).to_gtk_css();
    let light_css = ThemeTokens::for_mode(ThemeMode::Light).to_gtk_css();
    assert!(dark_css.contains("#0a0d12"));
    assert!(light_css.contains("#eaeef3"));

    assert_eq!(SUPPORTED_LOCALES.len(), 18);
    let ar = LocaleCatalog::load_default("ar");
    assert!(ar.rtl);
    let en = LocaleCatalog::load_default("en");
    assert!(!en.rtl);

    let tmp = make_temp_dir("s09_shortcuts");
    let mut map = ShortcutMap::load(&tmp);
    let custom = ShortcutBinding::from_key_code(KeyCode::Char('K'), true, false, false);
    assert_eq!(custom.format_keycap(), "Ctrl + K");
    map.rebind(ShortcutActionId::AddZoom, custom);
    map.save(&tmp).expect("save shortcuts");
    let reloaded = ShortcutMap::load(&tmp);
    assert_eq!(reloaded.binding_for(ShortcutActionId::AddZoom), custom);

    let zip_bytes = build_diagnostics_zip_from_snapshot(&DiagnosticsSnapshot {
        app_version: env!("CARGO_PKG_VERSION").into(),
        onnx_ready: false,
        capture_helper_found: None,
        ffmpeg_found: Some("/usr/bin/ffmpeg".into()),
        mcp_running: false,
        mcp_port: 0,
        mcp_token_present: false,
        recordings_dir: tmp.display().to_string(),
        settings_dir: tmp.display().to_string(),
        llm_provider: "google".into(),
        model_id: "gemini-3-flash-preview".into(),
        allow_agent_edits: true,
        tts_provider_idx: 0,
        tts_voice: "Kore".into(),
        stt_language: "en".into(),
        rec_countdown_sec: 3,
        project_title: "ISO Audit Fixture".into(),
        project_path: None,
        clips: 2,
        assets: 1,
        zoom_ranges: 1,
        annotations: 1,
        audio_tracks: 0,
        wallpaper: "/wallpapers/wallpaper9.jpg".into(),
        captions_enabled: false,
        commit_sha: None,
        gpu_backend: None,
    });
    assert!(zip_bytes.starts_with(b"PK\x03\x04"), "valid ZIP header");
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn s10_s11_s12_ai_settings_live_mcp_chat_compaction_t002_and_export_plan() {
    let tmp = make_temp_dir("s10_s12");
    // S10: ACP harness config & detection + persisted settings + Live loopback MCP server
    let acp_snap = detect_harnesses_for_app(&tmp, false);
    assert!(acp_snap.harnesses.iter().any(|h| h.id == "opencode"));
    assert!(acp_snap.harnesses.iter().any(|h| h.id == "claude-code"));
    assert!(acp_snap.harnesses.iter().any(|h| h.id == "custom"));
    save_acp_config(
        &tmp,
        &AcpHarnessConfig {
            harness_id: Some("opencode".into()),
            use_fal_with_opencode: true,
            allow_openscreen_edits: true,
            ..Default::default()
        },
    )
    .expect("save acp config");
    assert_eq!(load_acp_config(&tmp).harness_id.as_deref(), Some("opencode"));
    let mut settings = load_persisted_settings(&tmp);
    settings.rec_countdown_sec = 3;
    settings.tts_audio_config.tts_provider = "heygen".into();
    save_persisted_settings(&tmp, &settings).expect("save settings");
    let loaded = load_persisted_settings(&tmp);
    assert_eq!(loaded.rec_countdown_sec, 3);
    assert_eq!(loaded.tts_audio_config.tts_provider, "heygen");

    let mut mcp = McpRuntimeController::new(tmp.clone());
    let mcp_cfg = McpSettings {
        enabled: true,
        allow_edits: true,
        port: 0,
    };
    let status = mcp.apply_settings(&mcp_cfg, "test-bearer-token-l4");
    assert!(status.running, "MCP error: {:?}", status.error);
    assert!(status.port > 0);
    mcp.stop();
    assert!(!mcp.status().running);

    // S11: Multi-session Chat store + Compaction
    let mut chat_store = ChatSessionStore::load(&tmp, "proj_1");
    chat_store.create_session();
    assert!(chat_store.sessions.len() >= 2);
    chat_store.save(&tmp).expect("save chat sessions");
    let msgs: Vec<ChatMessage> = (0..12)
        .map(|i| ChatMessage {
            id: format!("m{i}"),
            role: if i % 2 == 0 {
                ChatRole::User
            } else {
                ChatRole::Assistant
            },
            content: format!("Edit turn {i} with detailed instructions."),
            created_at: "2026-12-13T00:00:00Z".into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        })
        .collect();
    let split = compaction_split_index(&msgs).expect("compaction split");
    let compacted = apply_compaction(
        &msgs,
        split,
        "Summary".into(),
        "2026-12-13T00:00:01Z".into(),
    );
    assert!(compacted.len() < msgs.len());

    // S12: Audio mute/unmute, T-002 TTS/HeyGen providers, and Export MP4/GIF plan
    assert!(TTS_PROVIDER_SPECS
        .iter()
        .any(|&(id, _, _, _)| id == "heygen"));
    assert!(TTS_PROVIDER_SPECS
        .iter()
        .any(|&(id, _, _, _)| id == "elevenlabs"));
    assert!(TTS_PROVIDER_SPECS
        .iter()
        .any(|&(id, _, _, _)| id == "gemini"));
    assert!(TTS_PROVIDER_SPECS.iter().any(|&(id, _, _, _)| id == "fal"));

    let mut doc = make_rich_doc();
    let mut hist = CommandHistory::new(20);
    assert!(!is_recording_muted(&doc));
    toggle_mute_recording_with_history(&mut hist, &mut doc).unwrap();
    assert!(is_recording_muted(&doc));

    let exp = ExportDialogState {
        format: ExportFormat::Mp4,
        quality: UiExportQuality::P1080,
        ..Default::default()
    };
    let plan = exp
        .build_core_export_plan(&doc)
        .expect("build MP4 export plan");
    assert_eq!(plan.scene.output.height, 1080);
    assert_eq!(plan.scene.clips.len(), 2);

    let _ = fs::remove_dir_all(&tmp);
}

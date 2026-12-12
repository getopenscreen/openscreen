use std::collections::HashMap;
use std::path::PathBuf;

use openscreen_core::ai::{MockWireTransport, ModelTurnOutput, AgentLoopConfig};
use openscreen_core::document::{
    AssetKind, AxcutAsset, AxcutClip, AxcutTranscript, AxcutWord, RegionOrigin, WordSource,
};
use openscreen_core::secrets::{
    llm_secret_account, ElectronCredentialRow, MigrationStatus, NativeVaultBackend,
    SafeStorageHandoffPayload, SecretStore,
};
use openscreen_core::store::{next_unique_id, ProjectStore};

use openscreen_linux::audio::{CaptureRingSink, LiveAudioEngine};
use openscreen_linux::capture::{parse_helper_event_line, CursorCaptureMode, PipeWireHelperEvent};
use openscreen_linux::desktop::{default_openscreen_shortcuts, DesktopSessionKind, HudWaylandPolicy, HudWindowCommand};
use openscreen_linux::gpu_surface::{
    DmabufFrameDesc, DmabufPlane, InteractiveStageModel, ZeroCopySurfaceHandle,
    DRM_FORMAT_ARGB8888, DRM_FORMAT_MOD_LINEAR,
};
use openscreen_linux::i18n::{is_cjk_locale, is_rtl_locale, LocaleCatalog, SUPPORTED_LOCALES};
use openscreen_linux::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore, TtsProviderKind};
use openscreen_linux::theme::{ThemeMode, ThemeTokens};
use openscreen_linux::ui_state::{
    correct_transcript_word, extract_transcript_words, markdown_to_pango_markup, toggle_word_cut,
    InspectorFacet, LinuxEditorState,
};
use openscreen_linux::webcam::WebcamPreviewState;

#[test]
fn end_to_end_linux_headless_contracts() {
    // 1. 18 locales + RTL + CJK + v4.css tokens
    assert_eq!(SUPPORTED_LOCALES.len(), 18);
    assert!(is_rtl_locale("ar"));
    assert!(is_rtl_locale("fa"));
    assert!(is_cjk_locale("ja-JP"));
    assert!(is_cjk_locale("zh-TW"));
    let dark = ThemeTokens::dark();
    let light = ThemeTokens::light();
    assert_eq!(dark.playhead, light.playhead);
    assert!(dark.to_gtk_css().contains(".openscreen-hud-bar"));

    // 2. Vulkan/DMA-BUF zero-copy surface descriptor
    let handle = ZeroCopySurfaceHandle::VulkanDmabuf {
        dmabuf_fd: 11,
        vk_device: 0x1234,
        width: 1920,
        height: 1080,
        fourcc: DRM_FORMAT_ARGB8888,
        modifier: DRM_FORMAT_MOD_LINEAR,
        scale_factor: 1.0,
    };
    assert!(handle.validate().is_ok());
    let dmabuf = DmabufFrameDesc {
        width: 1920,
        height: 1080,
        fourcc: DRM_FORMAT_ARGB8888,
        modifier: DRM_FORMAT_MOD_LINEAR,
        scale_factor: 1.0,
        planes: vec![DmabufPlane {
            fd: 11,
            offset: 0,
            stride: 1920 * 4,
        }],
    };
    assert!(dmabuf.validate().is_ok());

    // 3. ProjectStore + Editor state + 6 facets + Transcript + Chat AI loop + Export
    let root = std::env::temp_dir().join(format!("os_linux_e2e_{}", next_unique_id("c")));
    let store = ProjectStore::new(root.clone());
    let mut doc = store.create_project("Linux E2E").unwrap();
    doc.assets.push(AxcutAsset {
        id: "a1".into(),
        kind: AssetKind::Video,
        label: "Wayland Screen".into(),
        original_path: "screen.mp4".into(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(10.0),
        size_bytes: None,
        video: None,
        audio: None,
        transcription_failure: None,
        camera_track: None,
    });
    doc.timeline.clips.push(AxcutClip {
        id: "c1".into(),
        asset_id: "a1".into(),
        source_start_sec: 0.0,
        source_end_sec: Some(10.0),
        timeline_start_sec: 0.0,
        timeline_end_sec: 10.0,
        word_refs: vec!["w1".into()],
        origin: RegionOrigin::System,
        reason: "Intro".into(),
        crop_region: None,
        rotation: None,
    });
    doc.transcript = Some(AxcutTranscript {
        asset_id: "a1".into(),
        language: "fr".into(),
        source_dsl_path: None,
        source_json_path: None,
        segments: Vec::new(),
        words: vec![AxcutWord {
            id: "w1".into(),
            segment_id: "s1".into(),
            start_sec: 0.5,
            end_sec: 1.2,
            text: "Bonjour".into(),
            original_text: None,
            source: Some(WordSource::Asr),
        }],
    });
    doc = store.save_project(doc).unwrap();

    assert_eq!(InspectorFacet::ALL.len(), 6);
    let mut ed = LinuxEditorState::new(doc, ThemeMode::Dark, "fr");
    assert_eq!(ed.locale.locale, "fr");
    assert!(!LocaleCatalog::load_default("ja-JP").t("editor.topbar.export").is_empty());

    assert!(toggle_word_cut(&mut ed.doc, "w1"));
    assert!(correct_transcript_word(&mut ed.doc, "w1", "Salut"));
    assert_eq!(extract_transcript_words(&ed.doc)[0].text, "Salut");

    let mut mock = MockWireTransport::from_turns([ModelTurnOutput {
        text: "- Checked `openscreen-core`".into(),
        tool_calls: Vec::new(),
        usage: None,
        raw_sse: None,
    }]);
    let ai_res = ed
        .run_ai_prompt("Check timeline", &AgentLoopConfig::default(), &mut mock)
        .unwrap();
    assert!(markdown_to_pango_markup(&ai_res.answer).contains("<tt>openscreen-core</tt>"));

    // Cutting word w1 [0.5..1.2] inside [0.0..10.0] yields 2 exported segments
    let scene = ed.export.build_scene_for_export(&ed.doc);
    assert_eq!(scene.clips.len(), 2);

    // 4. Audio live mixer
    let mut audio = LiveAudioEngine::new(Box::new(CaptureRingSink::default()));
    audio.clock.playing = true;
    let plan = audio.tick_and_mix(&ed.doc, 0.02, &[0.5_f32; 4], &[]).unwrap();
    assert!(!plan.primary_muted);

    // 5. Wayland HUD + 1x1 camera shrink + portal cursor mode + shortcuts
    let mut hud = HudWaylandPolicy::new(DesktopSessionKind::Wayland);
    hud.camera_active = true;
    assert_eq!(hud.hide_bar(), HudWindowCommand::Hide);
    assert_eq!(hud.camera_preview_dimensions(), (1, 1));
    let mut cam = WebcamPreviewState::new(true);
    cam.set_enabled(true);
    cam.set_minimized(true);
    assert_eq!(cam.surface_dimensions(), (1, 1));
    assert_eq!(default_openscreen_shortcuts().len(), 2);

    // 6. PipeWire NDJSON + Secret Service + safeStorage migration
    let ev = parse_helper_event_line(
        r#"{"event":"capture-started","timestampMs":42}"#,
    )
    .unwrap();
    assert_eq!(ev, PipeWireHelperEvent::CaptureStarted { timestamp_ms: 42 });
    assert_eq!(
        CursorCaptureMode::Metadata.resolve(&[CursorCaptureMode::Metadata]),
        CursorCaptureMode::Metadata
    );

    let vault = LinuxSecretServiceStore::new("openscreen-contract", root.join("vault.json"));
    assert_eq!(vault.backend(), NativeVaultBackend::LinuxSecretService);
    let mut prefs = LinuxPreferencesBundle::default();
    prefs.media_providers.tts_provider = TtsProviderKind::OpenAiTts;
    let handoff = SafeStorageHandoffPayload {
        version: 1,
        source_platform: Some("linux".into()),
        llm_config: None,
        llm_credentials: HashMap::from([(
            "openai".into(),
            ElectronCredentialRow::Plain("sk-test-linux-123".into()),
        )]),
        mcp_settings: None,
        mcp_token: None,
        audio_config: None,
    };
    let report = prefs
        .run_safestorage_migration(&root, Some(&handoff), &vault, false)
        .unwrap();
    assert_eq!(report.status, MigrationStatus::Migrated);
    assert_eq!(
        vault
            .get_secret(&llm_secret_account("openai"))
            .unwrap()
            .unwrap()
            .expose(),
        "sk-test-linux-123"
    );

    let stage = InteractiveStageModel::default();
    assert!(stage.viewport().width > 0.0);

    // 7. Jalon 2: Undo/Redo, timeline split/trim/zoom/annotation, export planner & stage drag
    let mut undo = openscreen_linux::ui_state::UndoStack::new(20);
    undo.push_snapshot(&ed.doc);
    assert!(openscreen_linux::ui_state::split_clip_at(&mut ed.doc, 4.0));
    assert_eq!(ed.doc.timeline.clips.len(), 2);
    let zoom_id = openscreen_linux::ui_state::add_zoom_region_at(&mut ed.doc, 1.0, 3.0, 2, 0.5, 0.5);
    assert!(openscreen_linux::ui_state::move_zoom_focus(&mut ed.doc, &zoom_id, 0.7, 0.3));
    assert!(openscreen_linux::ui_state::toggle_mute_recording(&mut ed.doc));
    let plan = openscreen_linux::exporter::build_ffmpeg_export_plan(&ed.export, &ed.doc).unwrap();
    assert!(plan.audio_plan.primary_muted);
    assert!(undo.undo(&mut ed.doc));
    assert_eq!(ed.doc.timeline.clips.len(), 1);
    assert!(undo.redo(&mut ed.doc));
    assert_eq!(ed.doc.timeline.clips.len(), 2);

    let _ = PathBuf::from(&root);
    let _ = std::fs::remove_dir_all(&root);
}

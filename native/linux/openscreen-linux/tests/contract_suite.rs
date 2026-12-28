use std::collections::HashMap;
use std::path::PathBuf;

use openscreen_acp::{AcpEvent, PermissionScope};
use openscreen_app::hud_bounds::{
    marquee_ring_sweep_state, CountdownOverlayPhase, CountdownOverlayStateMachine,
    DisplayWorkArea, RecordingKeystrokeSession, RecordingMarkerSession,
    RECORDING_MARQUEE_TOTAL_MS,
};
use openscreen_app::shortcuts_store::{ShortcutActionId, ShortcutMap};
use openscreen_core::document::{
    AssetKind, AxcutAsset, AxcutClip, AxcutTranscript, AxcutWord, RegionOrigin, WordSource,
};
use openscreen_core::keystrokes::KEY_MOD_CTRL;
use openscreen_core::secrets::{
    llm_secret_account, ElectronCredentialRow, MigrationStatus, NativeVaultBackend,
    SafeStorageHandoffPayload, SecretStore,
};
use openscreen_core::store::{next_unique_id, ProjectStore};

use openscreen_linux::audio::{CaptureRingSink, LiveAudioEngine};
use openscreen_linux::capture::{parse_helper_event_line, CursorCaptureMode, PipeWireHelperEvent};
use openscreen_linux::desktop::{
    compute_hud_cursor_display_target, default_openscreen_shortcuts, diff_x11_keymap,
    shortcut_action_from_portal_id, shortcut_specs_from_map, DesktopSessionKind, HudWaylandPolicy,
    HudWindowCommand, X11MonitorInfo,
};
use openscreen_linux::gpu_surface::{
    DmabufFrameDesc, DmabufPlane, InteractiveStageModel, ZeroCopySurfaceHandle,
    DRM_FORMAT_ARGB8888, DRM_FORMAT_MOD_LINEAR,
};
use openscreen_linux::i18n::{is_cjk_locale, is_rtl_locale, LocaleCatalog, SUPPORTED_LOCALES};
use openscreen_linux::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore, TtsProviderKind};
use openscreen_linux::theme::{ThemeMode, ThemeTokens, ThemeTokensGtkExt};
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
        inserted_speech: None,
        sound: None,
    });
    doc.transcript = Some(AxcutTranscript {
        asset_id: "a1".into(),
        language: "fr".into(),
        source_dsl_path: None,
        source_json_path: None,
        segments: Vec::new(),
        words: vec![AxcutWord {
            fragment_of: None,
            id: "w1".into(),
            segment_id: "s1".into(),
            start_sec: 0.5,
            end_sec: 1.2,
            text: "Bonjour".into(),
            original_text: None,
            source: Some(WordSource::Asr),
            camera_requested: None,
            keep_voice: false,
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

    // ACP Chat reducer + Markdown-to-Pango contract
    let mut acp_reducer = openscreen_linux::acp_ui::AcpChatReducer::new();
    acp_reducer.begin_user_turn("Check timeline", ed.doc.clone());
    acp_reducer.apply_event(
        AcpEvent::ToolCallStart {
            id: "tc_1".into(),
            name: "mcp__openscreen__getProjectSummary".into(),
            title: "Get project summary".into(),
            scope: PermissionScope::OpenScreenMcpRead,
            args_summary: None,
        },
        false,
    );
    acp_reducer.apply_event(
        AcpEvent::TextDelta {
            text: "- Checked `openscreen-core`".into(),
        },
        false,
    );
    acp_reducer.apply_event(
        AcpEvent::TurnComplete {
            stop_reason: "end_turn".into(),
        },
        false,
    );
    assert!(markdown_to_pango_markup("- Checked `openscreen-core`").contains("<tt>openscreen-core</tt>"));
    assert_eq!(acp_reducer.entries.len(), 3);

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
    assert_eq!(default_openscreen_shortcuts().len(), 5);
    let specs = shortcut_specs_from_map(&ShortcutMap::default());
    assert_eq!(specs.len(), 5);
    for spec in &specs {
        assert!(shortcut_action_from_portal_id(&spec.id).is_some());
    }
    assert_eq!(
        shortcut_action_from_portal_id("add-marker"),
        Some(ShortcutActionId::AddMarker)
    );

    // 5b. Chantier D headless contracts (#1820, #1632, #1575, #1633)
    let mon = X11MonitorInfo {
        display_id: 2,
        geometry: DisplayWorkArea {
            x: 1920.0,
            y: 0.0,
            width: 2560.0,
            height: 1440.0,
        },
        work_area: DisplayWorkArea {
            x: 1920.0,
            y: 32.0,
            width: 2560.0,
            height: 1408.0,
        },
        scale: 1,
    };
    assert!(compute_hud_cursor_display_target(
        1,
        &mon,
        660.0,
        54.0,
        false,
        false,
        DesktopSessionKind::X11,
        false
    )
    .is_some());
    assert!(compute_hud_cursor_display_target(
        1,
        &mon,
        660.0,
        54.0,
        false,
        false,
        DesktopSessionKind::Wayland,
        true
    )
    .is_none());

    let mut cd_sm = CountdownOverlayStateMachine::default();
    let run_id = cd_sm.begin(3);
    assert_eq!(
        cd_sm.tick_countdown_second(run_id),
        CountdownOverlayPhase::Counting { run_id, value: 2 }
    );
    assert_eq!(
        cd_sm.tick_countdown_second(run_id),
        CountdownOverlayPhase::Counting { run_id, value: 1 }
    );
    assert_eq!(
        cd_sm.tick_countdown_second(run_id),
        CountdownOverlayPhase::Marquee {
            run_id,
            elapsed_ms: 0
        }
    );
    assert!(!marquee_ring_sweep_state(500).finished);
    assert!(cd_sm.tick_marquee(run_id, RECORDING_MARQUEE_TOTAL_MS));
    assert!(cd_sm.cleared_before_capture);

    let mut marker_sess = RecordingMarkerSession::new();
    marker_sess.reset_for_new_take();
    assert_eq!(
        marker_sess.stamp(1200.0, true, false, false, false, None),
        Some(1)
    );
    assert_eq!(marker_sess.badge_text().as_deref(), Some("1"));

    let mut ks_sess = RecordingKeystrokeSession::new();
    ks_sess.reset_for_new_take();
    let ev = ks_sess
        .on_key_down(500, Some(100), b'C' as u16, KEY_MOD_CTRL, false, false, false, false)
        .expect("Ctrl+C shortcut accepted");
    assert_eq!(ev.label, "Ctrl + C");
    let prev_km = [0u8; 32];
    let mut next_km = [0u8; 32];
    next_km[4] |= 1 << 5; // keycode 37 (Ctrl_L)
    next_km[6] |= 1 << 6; // keycode 54 ('c')
    let samples = diff_x11_keymap(
        &prev_km,
        &next_km,
        |kc| match kc {
            37 => 0xFFE3,
            54 => 0x0063,
            _ => 0,
        },
        150,
    );
    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].vk, b'C' as u16);
    assert_eq!(samples[0].modifiers, KEY_MOD_CTRL);

    // 6. PipeWire NDJSON + Secret Service + safeStorage migration
    let ev = parse_helper_event_line(
        r#"{"event":"capture-started","timestampMs":42}"#,
    )
    .unwrap();
    assert_eq!(
        ev,
        PipeWireHelperEvent::CaptureStarted {
            timestamp_ms: 42,
            path: None,
            width: None,
            height: None,
            fps: None,
        }
    );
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

    // 7. Jalon 3: Convergence with openscreen_core::commands::CommandHistory & openscreen_core::export
    let mut history = openscreen_core::commands::CommandHistory::new(20);
    assert!(openscreen_linux::ui_state::split_clip_with_history(&mut history, &mut ed.doc, None, 4.0)
        .unwrap()
        .is_some());
    assert_eq!(ed.doc.timeline.clips.len(), 2);
    let zoom_outcome = openscreen_linux::ui_state::add_zoom_with_history(
        &mut history,
        &mut ed.doc,
        1.0,
        3.0,
        2,
        0.5,
        0.5,
    )
    .unwrap();
    let zoom_id = zoom_outcome.created_id.expect("zoom created_id");
    assert!(openscreen_linux::ui_state::move_zoom_focus(&mut ed.doc, &zoom_id, 0.7, 0.3));
    assert!(
        openscreen_linux::ui_state::toggle_mute_recording_with_history(&mut history, &mut ed.doc)
            .unwrap()
    );
    let plan = ed.export.build_core_export_plan(&ed.doc).unwrap();
    assert!(plan.initial_audio_mix.primary_muted);
    let cancel_flag = std::sync::atomic::AtomicBool::new(true);
    let export_progress =
        openscreen_linux::exporter::execute_core_export(&plan, &cancel_flag, |_| {}).unwrap();
    assert!(export_progress.cancelled);

    // Undo mute + zoom + split via CommandHistory, then redo split
    assert!(history.undo(&mut ed.doc).is_some());
    assert!(!openscreen_linux::ui_state::is_recording_muted(&ed.doc));
    assert!(history.undo(&mut ed.doc).is_some());
    assert_eq!(ed.doc.zoom_ranges.len(), 0);
    assert!(history.undo(&mut ed.doc).is_some());
    assert_eq!(ed.doc.timeline.clips.len(), 1);
    assert!(history.redo(&mut ed.doc).is_some());
    assert_eq!(ed.doc.timeline.clips.len(), 2);

    let _ = PathBuf::from(&root);
    let _ = std::fs::remove_dir_all(&root);
}

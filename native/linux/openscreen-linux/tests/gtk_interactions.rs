//! Headless GTK4 + Libadwaita behavioral interaction test suite (executed under `xvfb-run`
//! in `Native Linux GTK4 / Libadwaita CI`).
//!
//! Guards against regressions in:
//! 1. App-wide cursor consistency (`pointer` on enabled clickables, `default` on disabled/chrome,
//!    `text` on text inputs, `col-resize`/`row-resize`/`ew-resize` on dividers & handles).
//! 2. Icon-only button tooltips and real interactive `?` help `MenuButton` + `Popover`s.
//! 3. Timeline interactions (empty-lane scrub, pill move/trim, clip Edit pencil & Delete trash).
//! 4. Transcript floating contextual toolbar cursors, stay-open toggles, dismiss on blur/Esc,
//!    and unclipped left-gutter geometry.
//! 5. HUD H↔V pivot, Inspector bottom breathing margin, and Edit Clip 720p scrollable layout.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use libadwaita as adw;
use openscreen_app::mcp_runtime::McpRuntimeController;
use openscreen_app::settings_store::PersistedNativeSettings;
use openscreen_app::shortcuts_store::ShortcutMap;
use openscreen_core::commands::CommandHistory;
use openscreen_core::document::{
    create_empty_document, AnnotationStyle, AnnotationType, AssetKind, AudioTrackKind,
    AxcutAnnotationRegion, AxcutAsset, AxcutAudioTrack, AxcutClip, AxcutDocument, AxcutTranscript,
    AxcutTranscriptSegment, AxcutWord, AxcutZoomRegion, LayoutPreset, Point2D, RegionOrigin,
    Size2D, TranscriptSegmentKind, WordSource, ZoomFocus,
};
use openscreen_core::store::next_unique_id;
use openscreen_core::timeline::SpanBounds;

use openscreen_linux::gpu_surface::{
    nearest_webcam_anchor, stage_hover_cursor_name, InteractiveStageModel, StageDragTarget,
};
use openscreen_linux::i18n::LocaleCatalog;
use openscreen_linux::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore};
use openscreen_linux::theme::{clamp_dialog_content_size, CUSTOM_CURSOR_CLASS};
use openscreen_linux::ui_state::{
    add_trim_with_history, ExportDialogState, TimelineSelection, TimelineTrackLane, V4TimelineModel,
};
use openscreen_linux::widgets::app::{
    compute_responsive_editor_layout, OpenScreenAppWindow,
};
use openscreen_linux::widgets::dialogs::{
    build_ai_settings_dialog, build_edit_clip_dialog, build_export_dialog, build_shortcuts_dialog,
    AiSettingsDialogDeps, EditClipDialogDeps,
};
use openscreen_linux::widgets::hud::{clamp_hud_origin_to_monitor, HudWindowWidget};
use openscreen_linux::widgets::project_dialogs::{
    build_new_project_dialog, build_open_project_dialog, build_unsaved_changes_dialog,
    OpenProjectDialogDeps,
};
use openscreen_linux::widgets::timeline::{
    classify_timeline_press, clip_pencil_badge_hit, clip_trash_badge_center, clip_trash_badge_hit,
    fit_lanes, nav_hover_cursor_name, timeline_hover_cursor_name, TimelineEdit,
    TimelinePressTarget,
};
use openscreen_linux::widgets::inspector::{
    doc_has_camera_track, resolve_webcam_crop_preview_state, WebcamCropPreviewState,
};
use openscreen_linux::widgets::transcript::{
    clamp_transcript_menu_position, should_dismiss_menu_on_click, transcript_hover_cursor_name,
};

fn init_gtk_app() -> Option<adw::Application> {
    if gtk4::init().is_err() || adw::init().is_err() {
        return None;
    }
    let app = adw::Application::builder()
        .application_id("com.getopenscreen.OpenScreen.GtkInteractionsTest")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let _ = app.register(gtk4::gio::Cancellable::NONE);
    Some(app)
}

fn cursor_name<W: IsA<gtk4::Widget>>(w: &W) -> Option<String> {
    w.as_ref()
        .cursor()
        .and_then(|c| c.name())
        .map(|s| s.to_string())
}

fn paned_separator_cursor(paned: &gtk4::Paned) -> Option<String> {
    let mut ch = paned.first_child();
    while let Some(w) = ch {
        if w.css_name() == "separator" {
            return cursor_name(&w);
        }
        ch = w.next_sibling();
    }
    None
}

fn make_two_clip_transcribed_doc() -> AxcutDocument {
    let mut doc = create_empty_document("gtk_qa", "Linux QA Fixture", "2026-12-19T00:00:00Z");
    doc.assets.push(AxcutAsset {
        id: "a1".into(),
        kind: AssetKind::Video,
        label: "screen.mp4".into(),
        original_path: "/tmp/screen.mp4".into(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(10.0),
        size_bytes: Some(2_048_000),
        video: None,
        audio: None,
        transcription_failure: None,
        camera_track: None,
    });
    doc.timeline.clips.push(AxcutClip {
        id: "c1".into(),
        asset_id: "a1".into(),
        source_start_sec: 0.0,
        source_end_sec: Some(5.0),
        timeline_start_sec: 0.0,
        timeline_end_sec: 5.0,
        word_refs: vec!["w1".into(), "w2".into()],
        origin: RegionOrigin::User,
        reason: "Clip 1".into(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
        sound: None,
    });
    doc.timeline.clips.push(AxcutClip {
        id: "c2".into(),
        asset_id: "a1".into(),
        source_start_sec: 5.0,
        source_end_sec: Some(10.0),
        timeline_start_sec: 5.0,
        timeline_end_sec: 10.0,
        word_refs: vec!["w3".into()],
        origin: RegionOrigin::User,
        reason: "Clip 2".into(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
        sound: None,
    });
    doc.zoom_ranges.push(AxcutZoomRegion {
        id: "z1".into(),
        start_ms: 2000.0,
        end_ms: 4500.0,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        depth: 2,
        focus: ZoomFocus { cx: 0.5, cy: 0.5 },
        focus_mode: None,
        rotation_preset: None,
        custom_scale: None,
        source: None,
        hide_cursor: None,
    });
    doc.transcripts.push(AxcutTranscript {
        asset_id: "a1".into(),
        language: "en".into(),
        source_dsl_path: None,
        source_json_path: None,
        segments: vec![AxcutTranscriptSegment {
            id: "s1".into(),
            kind: TranscriptSegmentKind::Speech,
            start_sec: 0.0,
            end_sec: 6.5,
            text: "Hello OpenScreen Linux".into(),
            word_ids: vec!["w1".into(), "w2".into(), "w3".into()],
        }],
        words: vec![
            AxcutWord {
                fragment_of: None,
                id: "w1".into(),
                segment_id: "s1".into(),
                start_sec: 0.0,
                end_sec: 1.0,
                text: "Hello".into(),
                original_text: None,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            },
            AxcutWord {
                fragment_of: None,
                id: "w2".into(),
                segment_id: "s1".into(),
                start_sec: 1.2,
                end_sec: 2.0,
                text: "OpenScreen".into(),
                original_text: None,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            },
            AxcutWord {
                fragment_of: None,
                id: "w3".into(),
                segment_id: "s1".into(),
                start_sec: 5.2,
                end_sec: 6.2,
                text: "Linux".into(),
                original_text: None,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            },
        ],
    });
    doc
}

fn collect_widgets<W: IsA<gtk4::Widget>>(root: &W, out: &mut Vec<gtk4::Widget>) {
    fn walk(w: &gtk4::Widget, out: &mut Vec<gtk4::Widget>) {
        if out.contains(w) {
            return;
        }
        out.push(w.clone());
        if let Some(pop) = w
            .downcast_ref::<gtk4::MenuButton>()
            .and_then(|mb| mb.popover())
        {
            walk(pop.upcast_ref::<gtk4::Widget>(), out);
            if let Some(ch) = pop.child() {
                walk(&ch, out);
            }
        }
        let mut child = w.first_child();
        while let Some(ch) = child {
            walk(&ch, out);
            child = ch.next_sibling();
        }
    }
    walk(root.as_ref(), out);
}

fn has_non_empty_label_descendant(w: &gtk4::Widget) -> bool {
    if w.downcast_ref::<gtk4::Label>()
        .is_some_and(|lbl| !lbl.text().trim().is_empty())
    {
        return true;
    }
    let mut ch = w.first_child();
    while let Some(c) = ch {
        if has_non_empty_label_descendant(&c) {
            return true;
        }
        ch = c.next_sibling();
    }
    false
}

fn has_image_descendant(w: &gtk4::Widget) -> bool {
    if w.is::<gtk4::Image>() {
        return true;
    }
    let mut ch = w.first_child();
    while let Some(c) = ch {
        if has_image_descendant(&c) {
            return true;
        }
        ch = c.next_sibling();
    }
    false
}

fn is_gtk_internal_button(w: &gtk4::Widget) -> bool {
    let is_back_btn = w.has_css_class("back");
    let mut cur = w.parent();
    while let Some(p) = cur {
        if p.is::<gtk4::SpinButton>()
            || p.is::<gtk4::DropDown>()
            || p.is::<gtk4::MenuButton>()
            || p.is::<gtk4::Entry>()
            || p.is::<gtk4::SearchEntry>()
            || p.is::<gtk4::PasswordEntry>()
            || p.is::<gtk4::WindowControls>()
            || p.css_name() == "windowcontrols"
            || p.type_().name() == "AdwBackButton"
            || (is_back_btn && p.is::<adw::HeaderBar>())
        {
            return true;
        }
        cur = p.parent();
    }
    false
}

fn assert_all_icon_buttons_have_tooltips<W: IsA<gtk4::Widget>>(root: &W, context: &str) {
    let mut all = Vec::new();
    collect_widgets(root, &mut all);
    for w in &all {
        if is_gtk_internal_button(w) {
            continue;
        }
        let is_btn = w.is::<gtk4::Button>() || w.is::<gtk4::MenuButton>();
        if !is_btn {
            continue;
        }
        if !w.can_target() {
            continue;
        }
        // Check icon-only buttons (have an Image child or icon_name, no visible text Label).
        let is_icon_only = if let Some(b) = w.downcast_ref::<gtk4::Button>() {
            let has_text = b
                .label()
                .is_some_and(|l| !l.trim().is_empty())
                || has_non_empty_label_descendant(w);
            let has_icon = b.icon_name().is_some() || has_image_descendant(w);
            has_icon && !has_text
        } else if let Some(mb) = w.downcast_ref::<gtk4::MenuButton>() {
            let has_text = mb
                .label()
                .is_some_and(|l| !l.trim().is_empty())
                || has_non_empty_label_descendant(w);
            let has_icon = mb.icon_name().is_some() || has_image_descendant(w);
            has_icon && !has_text
        } else {
            false
        };
        if is_icon_only {
            let tip = w.tooltip_text().map(|s| s.to_string()).unwrap_or_default();
            if tip.trim().is_empty() {
                let classes: Vec<String> = w.css_classes().iter().map(|c| c.to_string()).collect();
                let icon = w
                    .downcast_ref::<gtk4::Button>()
                    .and_then(|b| b.icon_name())
                    .or_else(|| {
                        w.downcast_ref::<gtk4::MenuButton>()
                            .and_then(|mb| mb.icon_name())
                    })
                    .map(|s| s.to_string());
                let mut parents = Vec::new();
                let mut cur = w.parent();
                while let Some(p) = cur {
                    parents.push(format!("{}({})", p.type_().name(), p.css_name()));
                    cur = p.parent();
                }
                panic!(
                    "icon-only button in {context} (type={}, css={}, classes={classes:?}, visible={}, icon={icon:?}, parents={parents:?}) is missing a tooltip",
                    w.type_().name(),
                    w.css_name(),
                    w.is_visible(),
                );
            }
        }
    }
}

fn collect_help_buttons<W: IsA<gtk4::Widget>>(root: &W) -> Vec<gtk4::MenuButton> {
    let mut all = Vec::new();
    collect_widgets(root, &mut all);
    all.into_iter()
        .filter(|w| w.has_css_class("openscreen-help-btn"))
        .map(|w| {
            w.downcast::<gtk4::MenuButton>()
                .expect("every .openscreen-help-btn must be a real interactive gtk4::MenuButton")
        })
        .collect()
}

fn assert_help_button_popover_contract(btn: &gtk4::MenuButton, context: &str) {
    assert_eq!(
        cursor_name(btn).as_deref(),
        Some("pointer"),
        "help button in {context} must use pointer cursor"
    );
    let tip = btn
        .tooltip_text()
        .map(|s| s.to_string())
        .unwrap_or_default();
    assert!(
        !tip.trim().is_empty(),
        "help button in {context} must carry a tooltip"
    );
    let popover = btn
        .popover()
        .unwrap_or_else(|| panic!("help button in {context} must have a real gtk4::Popover"));
    assert_eq!(
        cursor_name(&popover).as_deref(),
        Some("default"),
        "help popover in {context} must reset cursor to default"
    );
    let pop_child = popover
        .child()
        .unwrap_or_else(|| panic!("help popover in {context} must have content child"));
    let mut desc = Vec::new();
    collect_widgets(&pop_child, &mut desc);
    let label_texts: Vec<String> = desc
        .iter()
        .filter_map(|w| w.downcast_ref::<gtk4::Label>())
        .map(|l| l.text().trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    assert!(
        label_texts.len() >= 2,
        "help popover in {context} must show title + body labels, got {label_texts:?}"
    );
}

fn finish_unpresented_dialog(dlg: adw::Dialog) {
    // Work around a libadwaita 1.5.0 UAF in `adw_dialog_dispose` when an `AdwDialog` is dropped
    // without ever being presented (`g_object_ref_sink`/`g_object_unref` criticals + intermittent
    // SIGSEGV). Real app flows always `present()` dialogs before disposal.
    std::mem::forget(dlg);
}

/// Single-thread GTK4 + Libadwaita entry point (`libtest` spawns a new OS thread per `#[test]`,
/// whereas GTK4 requires all widget creation and `gtk4::init()` to run on one thread).
#[test]
fn gtk4_interactive_behaviors_under_xvfb() {
    let Some(app) = init_gtk_app() else {
        return;
    };
    check_cursor_consistency_across_app_window_hud_and_dialogs(&app);
    check_icon_buttons_carry_tooltips_and_help_buttons_open_real_popovers(&app);
    check_transcript_selection_and_writing_surface(&app);
    check_hud_orientation_pivot_inspector_margin_and_edit_clip_720p_layout(&app);
    check_responsive_window_resize_and_dialogs_across_resolutions(&app);
    check_acp_chat_panel_and_settings_wizard(&app);
    check_acp_chat_reopen_with_persisted_harness_never_panics(&app);
    check_camera_layout_webcam_crop_preview_state(&app);
    check_restart_keeps_the_take_until_the_next_one_records(&app);
    check_rc15_precut_defect_regressions(&app);
    check_wordmark_inline_language_selector_and_theme_locale_persist(&app);
    check_standalone_about_and_update_windows_in_hud_mode(&app);
}

fn check_acp_chat_panel_and_settings_wizard(app: &adw::Application) {
    let root = std::env::temp_dir().join(format!("os_gtk_acp_{}", next_unique_id("a")));
    let cfg = root.join("config");
    let catalog = LocaleCatalog::load_default("en");
    let doc = make_two_clip_transcribed_doc();
    let win = OpenScreenAppWindow::build(app, Some(doc), root.clone());

    // 1. Canonical ACP GTK4 widget handles exist with stable widget names for parity checks.
    assert_eq!(win.chat.acp_wizard_root.widget_name(), "chat-acp-wizard");
    assert_eq!(
        win.chat.acp_model_mode_row.widget_name(),
        "chat-acp-model-mode"
    );
    assert_eq!(
        win.chat.acp_auth_banner_box.widget_name(),
        "chat-acp-auth-banner"
    );
    assert_eq!(
        win.chat.acp_permission_box.widget_name(),
        "chat-acp-permission-box"
    );
    assert!(!win.chat.acp_permission_box.get_visible());
    assert!(!win.chat.acp_auth_banner_box.get_visible());
    assert!(!win.chat.acp_model_mode_row.get_visible());

    // 2. Wizard displays the canonical 6 harnesses (OpenCode featured first) and toggles cleanly.
    let mut wiz_widgets = Vec::new();
    collect_widgets(&win.chat.acp_wizard_root, &mut wiz_widgets);
    let labels: Vec<String> = wiz_widgets
        .iter()
        .filter_map(|w| w.downcast_ref::<gtk4::Label>().map(|l| l.text().to_string()))
        .collect();
    for expected in [
        "OpenCode",
        "Claude Code",
        "Codex",
        "Antigravity (agy)",
        "DeepSeek Harness (dsh)",
        "Custom ACP Agent",
    ] {
        assert!(
            labels.iter().any(|l| l == expected),
            "ACP Wizard missing canonical harness `{expected}`; found labels: {labels:?}"
        );
    }

    // 3. Promoted TopBar Settings gear button & unified 6-tab Settings dialog (ACP Harness, MCP,
    //    Transcription, Voice, Lip-Sync & Translation, Sharing, Hotkeys).
    assert_eq!(win.header.prefs_btn.widget_name(), "topbar-settings-btn");
    assert!(
        win.header.prefs_btn.get_visible(),
        "Promoted TopBar Settings button must be visible"
    );
    assert_eq!(
        win.header.prefs_btn.tooltip_text().as_deref(),
        Some("Settings (Ctrl+,)")
    );

    let vault = Rc::new(LinuxSecretServiceStore::new(
        "openscreen-gtk-acp-test",
        root.join("vault.json"),
    ));
    let settings = Rc::new(RefCell::new(PersistedNativeSettings::default()));
    let legacy_bundle = Rc::new(RefCell::new(LinuxPreferencesBundle::default()));
    let mcp = Rc::new(RefCell::new(McpRuntimeController::new(root.clone())));
    let ai_dlg = build_ai_settings_dialog(
        AiSettingsDialogDeps {
            vault: Rc::clone(&vault),
            settings: Rc::clone(&settings),
            legacy_bundle,
            mcp_runtime: mcp,
            doc: Rc::clone(&win.doc),
            shortcuts: Rc::clone(&win.shortcuts),
            config_dir: cfg.clone(),
            on_doc_changed: Rc::new(|| {}),
            on_ai_settings_changed: Rc::new(|| {}),
            initial_tab: Default::default(),
        },
        &catalog,
    );
    assert_eq!(ai_dlg.title().as_str(), "Settings");
    let child = ai_dlg.child().expect("SettingsDialog child");
    let mut dlg_widgets = Vec::new();
    collect_widgets(&child, &mut dlg_widgets);
    assert!(
        dlg_widgets
            .iter()
            .any(|w| w.widget_name() == "settings-acp-harness"),
        "SettingsDialog must expose `settings-acp-harness`"
    );
    assert!(
        dlg_widgets
            .iter()
            .any(|w| w.widget_name() == "settings-sharing-tab"),
        "SettingsDialog must expose `settings-sharing-tab`"
    );
    let unlink_btn = dlg_widgets
        .iter()
        .find(|w| w.widget_name() == "settings-sharing-unlink-btn")
        .expect("SettingsDialog must expose `settings-sharing-unlink-btn`");
    assert!(
        !unlink_btn.get_visible(),
        "Unlink Google button must stay hidden when no Google account is linked"
    );
    assert!(
        dlg_widgets
            .iter()
            .any(|w| w.widget_name() == "dlg.settings.hotkeys"),
        "SettingsDialog must expose `dlg.settings.hotkeys`"
    );
    let tab_labels: Vec<String> = dlg_widgets
        .iter()
        .filter_map(|w| {
            w.downcast_ref::<gtk4::ToggleButton>()
                .and_then(|b| b.label().map(|s| s.to_string()))
        })
        .collect();
    for expected_tab in [
        "ACP Harness",
        "MCP",
        "Transcription",
        "Voice, Lip-Sync & Translation",
        "Sharing",
        "Hotkeys",
    ] {
        assert!(
            tab_labels.iter().any(|l| l == expected_tab),
            "SettingsDialog missing canonical tab `{expected_tab}`; got: {tab_labels:?}"
        );
    }
    finish_unpresented_dialog(ai_dlg);

    // 3b. Linked Google Drive account -> Settings Sharing tab shows Unlink button; clicking it
    //     purges the vault synchronously and hides the Unlink button immediately.
    {
        use openscreen_app::sharing::{
            is_provider_connected, save_provider_tokens, GoogleOAuthTokens, ShareProvider,
            GOOGLE_DRIVE_SCOPE,
        };
        use openscreen_linux::widgets::dialogs::AiSettingsTab;
        use std::collections::BTreeSet;

        let mut scopes = BTreeSet::new();
        scopes.insert(GOOGLE_DRIVE_SCOPE.to_string());
        save_provider_tokens(
            vault.as_ref(),
            ShareProvider::GoogleDrive,
            &GoogleOAuthTokens {
                access_token: "test-drive-acc".into(),
                refresh_token: None,
                expires_at_epoch_sec: 4_000_000_000,
                scopes,
            },
        )
        .unwrap();
        assert!(is_provider_connected(
            vault.as_ref(),
            ShareProvider::GoogleDrive
        ));

        let sharing_dlg = build_ai_settings_dialog(
            AiSettingsDialogDeps {
                vault: Rc::clone(&vault),
                settings: Rc::clone(&settings),
                legacy_bundle: Rc::new(RefCell::new(LinuxPreferencesBundle::default())),
                mcp_runtime: Rc::new(RefCell::new(McpRuntimeController::new(root.clone()))),
                doc: Rc::clone(&win.doc),
                shortcuts: Rc::clone(&win.shortcuts),
                config_dir: cfg.clone(),
                on_doc_changed: Rc::new(|| {}),
                on_ai_settings_changed: Rc::new(|| {}),
                initial_tab: AiSettingsTab::Sharing,
            },
            &catalog,
        );
        let sharing_child = sharing_dlg.child().expect("Settings Sharing child");
        let mut sharing_widgets = Vec::new();
        collect_widgets(&sharing_child, &mut sharing_widgets);
        let unlink_btn = sharing_widgets
            .iter()
            .find_map(|w| {
                (w.widget_name() == "settings-sharing-unlink-btn")
                    .then(|| w.downcast_ref::<gtk4::Button>().cloned())
                    .flatten()
            })
            .expect("Unlink Google button in Settings -> Sharing");
        assert!(
            unlink_btn.get_visible(),
            "Unlink Google button must be visible when Google Drive is linked"
        );
        unlink_btn.emit_clicked();
        assert!(
            !is_provider_connected(vault.as_ref(), ShareProvider::GoogleDrive),
            "Clicking Unlink Google must purge vault immediately"
        );
        assert!(
            !unlink_btn.get_visible(),
            "Unlink Google button must hide immediately after unlinking"
        );
        finish_unpresented_dialog(sharing_dlg);
    }

    // 4. Clean disconnect & shutdown are idempotent with zero panics or leaks.
    win.chat.disconnect();
    win.chat.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}

/// Regression test for RC12 P0 blocker (`ACP-CHAT` SIGABRT: `RefCell already borrowed`
/// at `chat_panel.rs:891:31`): restarting OpenScreen with a persisted harness in
/// `acp-config.json` (`claude-code` or `custom`), reopening the Chat panel, switching
/// harness / model / mode, creating a new session, submitting while disconnected, and
/// closing + reopening Chat must NEVER double-borrow any `RefCell`.
fn check_acp_chat_reopen_with_persisted_harness_never_panics(app: &adw::Application) {
    use openscreen_acp::{ModeOption, ModelOption};
    use openscreen_app::acp_runtime::{load_acp_config, save_acp_config, AcpHarnessConfig};

    for (harness_id, custom_cmd) in [
        ("claude-code", None),
        ("custom", Some("/nonexistent/openscreen-rc13-acp-dummy")),
    ] {
        let root = std::env::temp_dir().join(format!(
            "os_gtk_acp_reopen_{harness_id}_{}",
            next_unique_id("r")
        ));
        let cfg_dir = root.join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();

        let persisted = AcpHarnessConfig {
            harness_id: Some(harness_id.to_string()),
            custom_command: custom_cmd.map(str::to_string),
            allow_openscreen_edits: true,
            ..AcpHarnessConfig::default()
        };
        save_acp_config(&cfg_dir, &persisted).expect("persist acp-config.json");

        // Simulate app restart: construct fresh OpenScreenAppWindow reading persisted `acp-config.json`.
        let doc = make_two_clip_transcribed_doc();
        let win = OpenScreenAppWindow::build(app, Some(doc), root.clone());
        assert_eq!(
            win.chat.stack.visible_child_name().as_deref(),
            Some("chat"),
            "persisted harness `{harness_id}` should land on chat page"
        );

        // Open Chat panel -> fires `root.connect_visible_notify` -> `connect_harness` (RC12 crash site!).
        win.header.chat_toggle_btn.set_active(true);
        assert!(win.chat.root.get_visible());

        // Populate agent-advertised models & modes and switch both dropdowns without re-entrant panics.
        win.chat.set_advertised_options(
            vec![
                ModelOption {
                    id: "model-alpha".into(),
                    name: "Model Alpha".into(),
                    description: None,
                },
                ModelOption {
                    id: "model-beta".into(),
                    name: "Model Beta".into(),
                    description: None,
                },
            ],
            vec![
                ModeOption {
                    id: "ask".into(),
                    name: "Ask".into(),
                    description: None,
                },
                ModeOption {
                    id: "edit".into(),
                    name: "Edit".into(),
                    description: None,
                },
            ],
        );
        assert!(win.chat.acp_model_mode_row.get_visible());
        win.chat.model_dropdown.set_selected(1);
        win.chat.mode_dropdown.set_selected(1);
        let reloaded = load_acp_config(&cfg_dir);
        assert_eq!(reloaded.model_id.as_deref(), Some("model-beta"));
        assert_eq!(reloaded.mode_id.as_deref(), Some("edit"));

        // Switch to Wizard -> toggle edits -> switch back to Chat -> refresh -> new session -> send while disconnected.
        win.chat.switch_harness_btn.emit_clicked();
        assert_eq!(win.chat.stack.visible_child_name().as_deref(), Some("wizard"));
        win.chat.allow_edits_switch.set_active(false);
        win.chat.allow_edits_switch.set_active(true);
        win.chat.switch_harness_btn.emit_clicked();
        assert_eq!(win.chat.stack.visible_child_name().as_deref(), Some("chat"));

        win.chat.refresh(&LocaleCatalog::load_default("en"));
        win.chat.new_session_btn.emit_clicked();
        win.chat.disconnect();
        win.chat.composer.buffer().set_text("trim silences");
        win.chat.send_btn.emit_clicked();

        // Close and reopen the Chat panel -> must NEVER panic on second visible_notify!
        win.header.chat_toggle_btn.set_active(false);
        assert!(!win.chat.root.get_visible());
        win.chat.disconnect();
        win.header.chat_toggle_btn.set_active(true);
        assert!(win.chat.root.get_visible());

        win.chat.disconnect();
        win.chat.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Regression test for RC12 `CAP-CAM`: Camera Layout `Webcam crop` box must never display
/// the `"No webcam"` placeholder when an active clip has a webcam track, and must transition
/// cleanly from `Loading` to `LiveFrame` when a decoded webcam frame arrives on the stage.
fn check_camera_layout_webcam_crop_preview_state(app: &adw::Application) {
    let root = std::env::temp_dir().join(format!("os_gtk_camcrop_{}", next_unique_id("cc")));
    let mut doc = make_two_clip_transcribed_doc();
    doc.assets[0].camera_track = Some(openscreen_core::document::AxcutCameraTrack {
        source_path: "/tmp/nonexistent-cam-preview.mp4".into(),
        offset_ms: 0,
        visible: true,
        ..Default::default()
    });
    assert!(doc_has_camera_track(&doc));

    let win = OpenScreenAppWindow::build(app, Some(doc), root.clone());
    // Select Camera Layout facet in Inspector.
    if let Some((_, layout_btn)) = win
        .inspector
        .rail_facet_buttons
        .iter()
        .find(|(f, _)| *f == openscreen_linux::ui_state::InspectorFacet::Layout)
    {
        layout_btn.set_active(true);
    }

    // Notice card `no-webcam-notice` must be hidden whenever a webcam track exists.
    let mut insp_widgets = Vec::new();
    collect_widgets(&win.inspector.root, &mut insp_widgets);
    let notice = insp_widgets
        .iter()
        .find(|w| w.widget_name() == "no-webcam-notice")
        .expect("no-webcam-notice widget");
    assert!(
        !notice.get_visible(),
        "no-webcam-notice must stay hidden when project has a webcam track"
    );

    // Before first decoded webcam frame arrives, crop box is in `Loading` state (never `NoWebcam`).
    assert_eq!(
        resolve_webcam_crop_preview_state(
            win.stage.latest_webcam.borrow().is_some(),
            doc_has_camera_track(&win.doc.borrow())
        ),
        WebcamCropPreviewState::Loading
    );

    // Once `stage.update_decoded_frames` delivers a webcam frame, crop box enters `LiveFrame`!
    let fake_cam = openscreen_linux::video_player::DecodedFrame {
        width: 16,
        height: 9,
        pts_sec: 0.0,
        bgra: std::sync::Arc::new(vec![0x80; 16 * 9 * 4]),
        seq: 77,
    };
    assert!(win
        .stage
        .update_decoded_frames(None, Some(fake_cam), std::sync::Arc::new(Vec::new())));
    win.inspector.queue_webcam_crop_redraw();
    assert_eq!(
        resolve_webcam_crop_preview_state(
            win.stage.latest_webcam.borrow().is_some(),
            doc_has_camera_track(&win.doc.borrow())
        ),
        WebcamCropPreviewState::LiveFrame
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Drives the real HUD against a stand-in for the capture helper.
fn check_restart_keeps_the_take_until_the_next_one_records(app: &adw::Application) {
    use openscreen_linux::widgets::hud::HudOptions;
    use std::os::unix::fs::PermissionsExt;

    let root = std::env::temp_dir().join(format!("os_gtk_restart_{}", next_unique_id("r")));
    let recordings = root.join("recordings");
    std::fs::create_dir_all(&recordings).unwrap();
    std::fs::write(
        root.join("recording-settings.json"),
        serde_json::json!({ "recordingsDir": recordings, "recCountdownSec": 0 }).to_string(),
    )
    .unwrap();
    let helper = root.join("helper.sh");
    std::fs::write(
        &helper,
        r#"#!/bin/bash
if [ -e "$(dirname "$0")/refuse" ]; then
  echo '{"event":"error","code":"portal-cancelled","message":"cancelled"}'
  exit 1
fi
out=$(grep -oE '"outputPath":"[^"]+"' <<<"$1" | cut -d'"' -f4)
echo '{"event":"source-selected","timestampMs":1,"nodeId":1}'
while read -r command; do
  case $command in
    record) echo take > "$out"; echo '{"event":"capture-started","timestampMs":2}' ;;
    stop) exit 0 ;;
  esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("OPENSCREEN_PIPEWIRE_HELPER", &helper);

    let finished = Rc::new(RefCell::new(Vec::new()));
    let finished_cb = Rc::clone(&finished);
    let hud = HudWindowWidget::build(
        app,
        &LocaleCatalog::load_default("en"),
        HudOptions {
            config_dir: root.clone(),
            add_to_current_project: false,
            on_open_studio: Rc::new(|| {}),
            on_toggle_record: Rc::new(|_| {}),
            on_recording_finished: Rc::new(move |take, _| {
                finished_cb.borrow_mut().push(take.screen_path);
            }),
            on_locale_changed: Rc::new(|_| {}),
            on_update_ready: Rc::new(|_| {}),
            on_quit: Rc::new(|close_hud| close_hud()),
        },
    );
    let takes = || -> Vec<std::path::PathBuf> {
        std::fs::read_dir(&recordings)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "mp4"))
            .collect()
    };
    let wait_for = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out: {what} ({})",
                hud.status_notice.text()
            );
            gtk4::glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };

    hud.record_btn.emit_clicked();
    wait_for("first take", &|| {
        takes().len() == 1 && hud.is_capture_started()
    });
    let first = takes().remove(0);
    let answer = |response: &str| {
        let prompt = hud
            .restart_prompt
            .borrow()
            .clone()
            .expect("Restart asks first");
        prompt.emit_by_name::<()>("response", &[&response]);
        prompt.force_close();
    };
    let is_paused = || !hud.marker_btn.is_sensitive();

    // Keeping the recording leaves it running, and pressing Restart twice asks once.
    hud.restart_btn.emit_clicked();
    let prompt = hud.restart_prompt.borrow().clone();
    hud.restart_btn.emit_clicked();
    assert_eq!(*hud.restart_prompt.borrow(), prompt);
    assert!(is_paused(), "the recording waits for the answer");
    assert_eq!(hud.toggle_pause_recording(), None);
    assert!(
        is_paused(),
        "the pause shortcut does not resume it behind the question"
    );
    answer("keep");
    assert!(!is_paused(), "the recording goes on");
    assert!(first.exists() && hud.policy.borrow().recording);
    assert!(hud.restart_prompt.borrow().is_none());

    // A recording the user had paused stays paused.
    assert_eq!(hud.toggle_pause_recording(), Some(true));
    hud.restart_btn.emit_clicked();
    answer("keep");
    assert!(is_paused());

    // A second take that records replaces the first one.
    hud.restart_btn.emit_clicked();
    answer("restart");
    assert!(first.exists(), "deleted before the next take recorded");
    wait_for("second take", &|| !first.exists() && takes().len() == 1);
    let second = takes().remove(0);
    assert!(finished.borrow().is_empty());

    // No second take: the one already recorded is kept and opened.
    wait_for("second take live", &|| {
        hud.policy.borrow().recording && hud.is_capture_started()
    });
    std::fs::write(root.join("refuse"), "").unwrap();
    hud.restart_btn.emit_clicked();
    answer("restart");
    wait_for("kept take opened", &|| !finished.borrow().is_empty());
    assert_eq!(*finished.borrow(), std::slice::from_ref(&second));
    assert!(second.exists());

    // Stopping the recording some other way closes the question.
    std::fs::remove_file(root.join("refuse")).unwrap();
    hud.record_btn.emit_clicked();
    wait_for("third take", &|| {
        hud.policy.borrow().recording && hud.is_capture_started()
    });
    hud.restart_btn.emit_clicked();
    let prompt = hud
        .restart_prompt
        .borrow()
        .clone()
        .expect("Restart asks first");
    assert!(hud.stop_recording_now());
    assert!(hud.restart_prompt.borrow().is_none());
    prompt.emit_by_name::<()>("response", &[&"restart"]);
    assert!(
        !hud.policy.borrow().recording,
        "a late answer starts nothing"
    );
    assert_eq!(finished.borrow().len(), 2);

    std::env::remove_var("OPENSCREEN_PIPEWIRE_HELPER");
    hud.window.close();
    let _ = std::fs::remove_dir_all(&root);
}

fn check_cursor_consistency_across_app_window_hud_and_dialogs(app: &adw::Application) {
    let root = std::env::temp_dir().join(format!("os_gtk_cur_{}", next_unique_id("c")));
    let doc = make_two_clip_transcribed_doc();
    let win = OpenScreenAppWindow::build(app, Some(doc), root.clone());

    // 1. HeaderBar clickable controls -> "pointer" when enabled, "default" when insensitive.
    for btn in [
        win.header.mode_media_btn.upcast_ref::<gtk4::Widget>(),
        win.header.mode_edit_btn.upcast_ref::<gtk4::Widget>(),
        win.header.mode_rec_btn.upcast_ref::<gtk4::Widget>(),
        win.header.chat_toggle_btn.upcast_ref::<gtk4::Widget>(),
        win.header.wordmark_btn.upcast_ref::<gtk4::Widget>(),
        win.header.presets_btn.upcast_ref::<gtk4::Widget>(),
        win.header.export_btn.upcast_ref::<gtk4::Widget>(),
    ] {
        assert_eq!(cursor_name(btn).as_deref(), Some("pointer"));
    }
    // Undo/Redo start insensitive -> "default", and flip to "pointer" automatically when enabled!
    assert!(!win.header.undo_btn.is_sensitive());
    assert_eq!(cursor_name(&win.header.undo_btn).as_deref(), Some("default"));
    assert!(!win.header.redo_btn.is_sensitive());
    assert_eq!(cursor_name(&win.header.redo_btn).as_deref(), Some("default"));

    win.timeline.zoom_btn.emit_clicked();
    assert!(win.header.undo_btn.is_sensitive());
    assert_eq!(cursor_name(&win.header.undo_btn).as_deref(), Some("pointer"));
    assert!(win.timeline.clear_timeline_btn.is_sensitive());
    assert_eq!(
        cursor_name(&win.timeline.clear_timeline_btn).as_deref(),
        Some("pointer")
    );

    win.header.undo_btn.emit_clicked();
    assert!(!win.header.undo_btn.is_sensitive());
    assert_eq!(cursor_name(&win.header.undo_btn).as_deref(), Some("default"));
    assert!(win.header.redo_btn.is_sensitive());
    assert_eq!(cursor_name(&win.header.redo_btn).as_deref(), Some("pointer"));

    // 2. Inspector rail buttons + Edit Clip button -> "pointer".
    for (_, btn) in &win.inspector.rail_facet_buttons {
        assert_eq!(cursor_name(btn).as_deref(), Some("pointer"));
    }
    assert_eq!(
        cursor_name(&win.inspector.edit_clip_btn).as_deref(),
        Some("pointer")
    );

    // 3. Timeline controls + zoom scale -> "pointer".
    for w in [
        win.timeline.play_btn.upcast_ref::<gtk4::Widget>(),
        win.timeline.trim_btn.upcast_ref::<gtk4::Widget>(),
        win.timeline.zoom_btn.upcast_ref::<gtk4::Widget>(),
        win.timeline.annotate_btn.upcast_ref::<gtk4::Widget>(),
        win.timeline.split_btn.upcast_ref::<gtk4::Widget>(),
        win.timeline.zoom_out_btn.upcast_ref::<gtk4::Widget>(),
        win.timeline.zoom_scale.upcast_ref::<gtk4::Widget>(),
        win.timeline.zoom_in_btn.upcast_ref::<gtk4::Widget>(),
        win.timeline.zoom_fit_btn.upcast_ref::<gtk4::Widget>(),
        win.timeline.auto_enhance_btn.upcast_ref::<gtk4::Widget>(),
        win.timeline.add_audio_btn.upcast_ref::<gtk4::Widget>(),
    ] {
        assert_eq!(cursor_name(w).as_deref(), Some("pointer"));
    }

    // 4. Text inputs -> "text" (I-Beam).
    assert_eq!(cursor_name(&win.chat.composer).as_deref(), Some("text"));
    assert_eq!(
        cursor_name(&win.media_tab.search_entry).as_deref(),
        Some("text")
    );
    assert_eq!(
        cursor_name(&win.media_tab.detail_vocab_entry).as_deref(),
        Some("text")
    );

    // 5. Resize dividers (Inspector horizontal Paned & Timeline vertical Paned).
    assert_eq!(
        paned_separator_cursor(&win.workspace_paned).as_deref(),
        Some("col-resize")
    );
    assert_eq!(
        paned_separator_cursor(&win.timeline_paned).as_deref(),
        Some("row-resize")
    );

    // 6. Non-interactive chrome/labels must NOT show "pointer" or "text".
    for lbl in [
        &win.header.title_label,
        &win.timeline.timecode_label,
        &win.timeline.zoom_label,
    ] {
        let cur = cursor_name(lbl);
        assert!(
            cur.is_none() || cur.as_deref() == Some("default"),
            "non-interactive label should keep default cursor, got {cur:?}"
        );
    }

    // 7. Custom dynamic cursor canvases are tagged so recursive policy never clobbers them.
    for canvas in [
        win.timeline.drawing_area.upcast_ref::<gtk4::Widget>(),
        win.timeline.navigator_area.upcast_ref::<gtk4::Widget>(),
        win.stage.overlay_canvas.upcast_ref::<gtk4::Widget>(),
        win.media_tab.arrange_canvas.upcast_ref::<gtk4::Widget>(),
        win.inspector.transcript_pane.view().upcast_ref::<gtk4::Widget>(),
    ] {
        assert!(canvas.has_css_class(CUSTOM_CURSOR_CLASS));
    }

    // 8. HUD clickable controls -> "pointer", camera bubble drag -> "grab", disabled -> "default".
    let hud = HudWindowWidget::new(
        app,
        &LocaleCatalog::load_default("en"),
        Rc::new(|| {}),
        Rc::new(|_| {}),
    );
    for w in [
        hud.orient_btn.upcast_ref::<gtk4::Widget>(),
        hud.sys_audio_btn.upcast_ref::<gtk4::Widget>(),
        hud.mic_btn.upcast_ref::<gtk4::Widget>(),
        hud.camera_toggle_btn.upcast_ref::<gtk4::Widget>(),
        hud.settings_btn.upcast_ref::<gtk4::Widget>(),
        hud.cursor_btn.upcast_ref::<gtk4::Widget>(),
        hud.record_btn.upcast_ref::<gtk4::Widget>(),
        hud.studio_btn.upcast_ref::<gtk4::Widget>(),
        hud.notes_btn.upcast_ref::<gtk4::Widget>(),
        hud.lang_btn.upcast_ref::<gtk4::Widget>(),
        hud.hide_btn.upcast_ref::<gtk4::Widget>(),
        hud.quit_btn.upcast_ref::<gtk4::Widget>(),
        hud.countdown_switch.upcast_ref::<gtk4::Widget>(),
        hud.auto_zoom_switch.upcast_ref::<gtk4::Widget>(),
    ] {
        assert_eq!(cursor_name(w).as_deref(), Some("pointer"));
    }
    // Camera quality row is hidden & dropdown insensitive when no camera exists (LIN-11).
    assert_eq!(
        hud.cam_quality_row.get_visible(),
        hud.cam_quality_dropdown.is_sensitive()
    );
    assert_eq!(
        cursor_name(&hud.cam_quality_dropdown).as_deref(),
        Some(if hud.cam_quality_dropdown.is_sensitive() {
            "pointer"
        } else {
            "default"
        })
    );
    assert_eq!(cursor_name(&hud.camera_preview).as_deref(), Some("grab"));
    hud.mic_btn.set_sensitive(false);
    assert_eq!(cursor_name(&hud.mic_btn).as_deref(), Some("default"));
    hud.mic_btn.set_sensitive(true);
    assert_eq!(cursor_name(&hud.mic_btn).as_deref(), Some("pointer"));

    let _ = std::fs::remove_dir_all(&root);
}

fn check_icon_buttons_carry_tooltips_and_help_buttons_open_real_popovers(app: &adw::Application) {
    let root = std::env::temp_dir().join(format!("os_gtk_tips_{}", next_unique_id("t")));
    let cfg = root.join("config");
    let catalog = LocaleCatalog::load_default("en");
    let doc = make_two_clip_transcribed_doc();
    let win = OpenScreenAppWindow::build(app, Some(doc), root.clone());
    let hud = HudWindowWidget::new(app, &catalog, Rc::new(|| {}), Rc::new(|_| {}));

    // 1. Every icon-only button across Main Window & HUD has a non-empty tooltip.
    assert_all_icon_buttons_have_tooltips(&win.window, "OpenScreenAppWindow");
    assert_all_icon_buttons_have_tooltips(&hud.window, "HudWindowWidget");
    assert_all_icon_buttons_have_tooltips(&hud.floating_camera_win, "HudCameraBubble");
    assert_all_icon_buttons_have_tooltips(&hud.notes_win, "HudNotesWindow");

    // 2. Inspector has real `?` help MenuButton + Popover on all 5 facet pages + Transcript header = 6!
    let inspector_help_btns = collect_help_buttons(&win.inspector.root);
    assert_eq!(
        inspector_help_btns.len(),
        6,
        "expected 5 inspector facet `?` help popovers + 1 transcript header `?` help popover"
    );
    for (idx, btn) in inspector_help_btns.iter().enumerate() {
        assert_help_button_popover_contract(btn, &format!("InspectorHelp[{idx}]"));
    }
    assert_help_button_popover_contract(
        win.inspector.transcript_pane.help_button(),
        "TranscriptHeaderHelp",
    );

    // 3. Build every major modal dialog and verify icon tooltips, cursors, and Settings Sync Mode `?` popover!
    let vault = Rc::new(LinuxSecretServiceStore::new(
        "openscreen-gtk-test",
        root.join("vault.json"),
    ));
    let settings = Rc::new(RefCell::new(PersistedNativeSettings::default()));
    let legacy_bundle = Rc::new(RefCell::new(LinuxPreferencesBundle::default()));
    let mcp = Rc::new(RefCell::new(McpRuntimeController::new(root.clone())));

    let ai_dlg = build_ai_settings_dialog(
        AiSettingsDialogDeps {
            vault: Rc::clone(&vault),
            settings: Rc::clone(&settings),
            legacy_bundle,
            mcp_runtime: mcp,
            doc: Rc::clone(&win.doc),
            shortcuts: Rc::clone(&win.shortcuts),
            config_dir: cfg.clone(),
            on_doc_changed: Rc::new(|| {}),
            on_ai_settings_changed: Rc::new(|| {}),
            initial_tab: Default::default(),
        },
        &catalog,
    );
    let ai_child = ai_dlg.child().expect("AI Settings dialog child");
    assert_all_icon_buttons_have_tooltips(&ai_child, "AiSettingsDialog");
    let ai_help_btns = collect_help_buttons(&ai_child);
    assert!(
        !ai_help_btns.is_empty(),
        "AI Settings Sync Mode must include a real `?` help popover"
    );
    for btn in &ai_help_btns {
        assert_help_button_popover_contract(btn, "AiSettingsSyncModeHelp");
    }

    let edit_clip_dlg = build_edit_clip_dialog(
        EditClipDialogDeps {
            doc: Rc::clone(&win.doc),
            history: Rc::clone(&win.history),
            clip_id: "c1".into(),
            preview_frame: None,
            crop_override: None,
            video_worker: None,
            audio_worker: None,
            on_doc_changed: Rc::new(|| {}),
        },
        &catalog,
    );
    assert_all_icon_buttons_have_tooltips(
        &edit_clip_dlg.child().expect("EditClip child"),
        "EditClipDialog",
    );

    let export_dlg = build_export_dialog(
        Rc::clone(&win.doc),
        Rc::new(RefCell::new(ExportDialogState::default())),
        &catalog,
    );
    assert_all_icon_buttons_have_tooltips(
        &export_dlg.child().expect("Export child"),
        "ExportDialog",
    );

    let shortcuts_dlg = build_shortcuts_dialog(
        Rc::new(RefCell::new(ShortcutMap::default())),
        cfg.clone(),
        &catalog,
    );
    assert_all_icon_buttons_have_tooltips(
        &shortcuts_dlg.child().expect("Shortcuts child"),
        "ShortcutsDialog",
    );

    let new_proj_dlg = build_new_project_dialog(&catalog, Rc::new(|_, _| {}));
    assert_all_icon_buttons_have_tooltips(
        &new_proj_dlg.child().expect("NewProject child"),
        "NewProjectDialog",
    );

    let open_proj_dlg = build_open_project_dialog(
        OpenProjectDialogDeps {
            projects_root: root.clone(),
            recordings_dir: root.clone(),
            config_dir: cfg.clone(),
            open_project_path: Rc::new(RefCell::new(None)),
            doc: Rc::clone(&win.doc),
            on_open_path: Rc::new(|_| {}),
        },
        &catalog,
    );
    assert_all_icon_buttons_have_tooltips(
        &open_proj_dlg.child().expect("OpenProject child"),
        "OpenProjectDialog",
    );

    let unsaved_dlg = build_unsaved_changes_dialog(
        "Linux QA Fixture",
        &catalog,
        Rc::new(|| {}),
        Rc::new(|| {}),
    );
    assert_all_icon_buttons_have_tooltips(
        &unsaved_dlg.child().expect("UnsavedChanges child"),
        "UnsavedChangesDialog",
    );

    for dlg in [
        ai_dlg,
        edit_clip_dlg,
        export_dlg,
        shortcuts_dlg,
        new_proj_dlg,
        open_proj_dlg,
        unsaved_dlg,
    ] {
        finish_unpresented_dialog(dlg);
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn timeline_empty_scrub_pill_edit_and_clip_pencil_trash_dispatch() {
    let mut doc = make_two_clip_transcribed_doc();
    let mut history = CommandHistory::new(20);
    let width = 1040.0;
    let height = 220.0;
    let mut model = V4TimelineModel::build(&doc, 1.5, width, false, 1.0);
    let (top, step) = fit_lanes(&mut model, height);

    // 1. Empty track lane press -> immediate ScrubPlayhead + default arrow cursor.
    let empty_y = top + step * 0.5;
    let empty_x = 120.0;
    assert!(matches!(
        classify_timeline_press(&model, width, 1, empty_x, empty_y),
        TimelinePressTarget::ScrubPlayhead(sec) if (sec - 1.0).abs() < 1e-6
    ));
    assert_eq!(
        timeline_hover_cursor_name(&model, width, empty_x, empty_y),
        "default"
    );

    // 2. Zoom pill body -> SelectPill + pointer; trim edges -> ew-resize.
    let z_pill = model
        .pills
        .iter()
        .find(|p| p.id == "z1")
        .expect("z1 zoom pill")
        .clone();
    let z_mid_y = z_pill.y + z_pill.height * 0.5;
    assert!(matches!(
        classify_timeline_press(&model, width, 1, z_pill.x + z_pill.width * 0.5, z_mid_y),
        TimelinePressTarget::SelectPill {
            selection: TimelineSelection::Zoom(ref id),
            ..
        } if id == "z1"
    ));
    assert_eq!(
        timeline_hover_cursor_name(&model, width, z_pill.x + z_pill.width * 0.5, z_mid_y),
        "pointer"
    );
    assert_eq!(
        timeline_hover_cursor_name(&model, width, z_pill.x + 2.0, z_mid_y),
        "ew-resize"
    );
    assert_eq!(
        timeline_hover_cursor_name(&model, width, z_pill.x + z_pill.width - 2.0, z_mid_y),
        "ew-resize"
    );

    // 3. Clip pill has BOTH disjoint Edit (pencil) AND Delete (trash) badges in its top strip!
    let c1_pill = model
        .pills
        .iter()
        .find(|p| p.id == "c1")
        .expect("c1 clip pill")
        .clone();
    let (trash_x, trash_y, trash_r) =
        clip_trash_badge_center(&c1_pill).expect("clip pill must render trash badge");
    let pencil_x = trash_x - (trash_r * 2.0 + 4.0);
    let pencil_y = trash_y;

    assert!(clip_pencil_badge_hit(&c1_pill, pencil_x, pencil_y));
    assert!(!clip_trash_badge_hit(&c1_pill, pencil_x, pencil_y));
    assert!(clip_trash_badge_hit(&c1_pill, trash_x, trash_y));
    assert!(!clip_pencil_badge_hit(&c1_pill, trash_x, trash_y));

    assert_eq!(
        classify_timeline_press(&model, width, 1, pencil_x, pencil_y),
        TimelinePressTarget::OpenClipEditor("c1".into())
    );
    assert_eq!(
        classify_timeline_press(&model, width, 1, trash_x, trash_y),
        TimelinePressTarget::DeleteClip("c1".into())
    );
    assert_eq!(
        timeline_hover_cursor_name(&model, width, trash_x, trash_y),
        "pointer"
    );

    // 4. Executing TimelineEdit::Delete deletes c1 cleanly and Undo restores both clips.
    TimelineEdit::Delete("c1".into())
        .apply(&mut doc, &mut history)
        .unwrap();
    assert_eq!(doc.timeline.clips.len(), 1);
    assert_eq!(doc.timeline.clips[0].id, "c2");
    assert!(history.undo(&mut doc).is_some());
    assert_eq!(doc.timeline.clips.len(), 2);

    // 5. Reordering clips works and undoes cleanly.
    TimelineEdit::Reorder("c2".into(), 0)
        .apply(&mut doc, &mut history)
        .unwrap();
    assert_eq!(doc.timeline.clips[0].id, "c2");
    assert!(history.undo(&mut doc).is_some());
    assert_eq!(doc.timeline.clips[0].id, "c1");

    // 6. Navigator hover cursors.
    assert_eq!(nav_hover_cursor_name(width, 2.0, 0.25, 270.0), "ew-resize");
    assert_eq!(nav_hover_cursor_name(width, 2.0, 0.25, 520.0), "pointer");
    assert_eq!(nav_hover_cursor_name(width, 2.0, 0.25, 4.0), "default");

    // 7. Layout shared boundary slides contiguously with zero gap (LIN-06) + AudioTrack edge-trim handles (LIN-07).
    TimelineEdit::Layout(5.0, LayoutPreset::DualFrame)
        .apply(&mut doc, &mut history)
        .unwrap();
    doc.assets.push(AxcutAsset {
        id: "aud1".into(),
        kind: AssetKind::Audio,
        label: "bgm.wav".into(),
        original_path: "/tmp/bgm.wav".into(),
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
        id: "trk1".into(),
        track_id: None,
        start_ms: 1000.0,
        end_ms: 6000.0,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        asset_id: "aud1".into(),
        kind: AudioTrackKind::Music,
        duration_sec: 5.0,
        offset_ms: 0,
        gain_db: 0.0,
        loop_enabled: false,
        loop_start_sec: None,
        fade_in_ms: 0,
        fade_out_ms: 0,
        end_overflow_ms: None,
        muted: false,
        label: "bgm.wav".into(),
        origin: RegionOrigin::User,
        level_keys: Vec::new(),
    });
    let mut model2 = V4TimelineModel::build(&doc, 1.0, width, false, 1.0);
    fit_lanes(&mut model2, height);
    let lay0 = model2
        .pills
        .iter()
        .find(|p| p.lane == TimelineTrackLane::Layout && p.start_sec < 0.1)
        .expect("first layout pill")
        .clone();
    let lay0_y = lay0.y + lay0.height * 0.5;
    // Outer pinned left edge stays pointer; shared interior right edge shows ew-resize!
    assert_eq!(
        timeline_hover_cursor_name(&model2, width, lay0.x + 2.0, lay0_y),
        "pointer"
    );
    assert_eq!(
        timeline_hover_cursor_name(&model2, width, lay0.x + lay0.width - 2.0, lay0_y),
        "ew-resize"
    );
    TimelineEdit::Resize(
        TimelineTrackLane::Layout,
        lay0.id.clone(),
        SpanBounds {
            start: 0.0,
            end: 3.5,
        },
    )
    .apply(&mut doc, &mut history)
    .unwrap();
    let lay_runs = openscreen_core::layout_regions::layout_runs(&doc);
    assert_eq!(lay_runs.len(), 2);
    assert!((lay_runs[0].end - 3.5).abs() < 1e-3);
    assert!(
        (lay_runs[1].start - 3.5).abs() < 1e-3,
        "layout boundary slide must keep adjacent segment flush with zero gap"
    );

    let aud_pill = model2
        .pills
        .iter()
        .find(|p| p.lane == TimelineTrackLane::AudioTrack && p.id == "trk1")
        .expect("audio track pill")
        .clone();
    let aud_y = aud_pill.y + aud_pill.height * 0.5;
    assert_eq!(
        timeline_hover_cursor_name(&model2, width, aud_pill.x + 2.0, aud_y),
        "ew-resize"
    );
    assert_eq!(
        timeline_hover_cursor_name(&model2, width, aud_pill.x + aud_pill.width - 2.0, aud_y),
        "ew-resize"
    );
    assert_eq!(
        timeline_hover_cursor_name(&model2, width, aud_pill.x + aud_pill.width * 0.5, aud_y),
        "pointer"
    );
    TimelineEdit::Resize(
        TimelineTrackLane::AudioTrack,
        "trk1".into(),
        SpanBounds {
            start: 1.0,
            end: 4.0,
        },
    )
    .apply(&mut doc, &mut history)
    .unwrap();
    assert_eq!(
        (doc.audio_tracks[0].start_ms, doc.audio_tracks[0].end_ms),
        (1000.0, 4000.0)
    );
}

#[test]
fn scrubbing_reuses_the_speech_projection_until_the_document_changes() {
    use openscreen_core::narration::{Editor, Mode, Session, Sheet};
    use openscreen_linux::widgets::timeline::TimelineModelCache;
    use std::sync::Arc;

    let mut doc = make_two_clip_transcribed_doc();
    let mut cache = TimelineModelCache::default();
    let size = (1280., 220.);
    let (_, initial) = cache.get_or_build(&doc, 1, 0., size, false, 1.);
    let spans = initial.speech.clone();
    assert!(spans.is_empty(), "recorded speech shows its real waveform");
    for step in 0..600 {
        let t = f64::from(step) / 60.;
        let (_, model) = cache.get_or_build(&doc, 1, t, size, false, 1.);
        assert!(Arc::ptr_eq(&spans, &model.speech));
    }
    assert_eq!(cache.stats(), (600, 1));

    // Typing without a voice is the only thing the dotted guide stands for.
    let mut editor = Editor::<Option<()>>::default();
    editor.place(&Sheet::new(&doc), 0, false);
    editor.switch(Mode::Insert);
    Session::new(&mut doc, &mut editor, "en")
        .write_script("Hi")
        .unwrap();
    let (_, edited) = cache.get_or_build(&doc, 2, 0., size, false, 1.);
    assert_ne!(spans, edited.speech);
    assert_eq!(cache.stats(), (600, 2));
}

fn check_transcript_selection_and_writing_surface(app: &adw::Application) {
    assert_eq!(transcript_hover_cursor_name(false, true, 12., 12), "pointer");
    assert_eq!(transcript_hover_cursor_name(false, false, 13., 12), "text");
    assert_eq!(transcript_hover_cursor_name(true, false, 13., 12), "default");

    let root = std::env::temp_dir().join(format!("os_gtk_tr_{}", next_unique_id("tr")));
    let doc = make_two_clip_transcribed_doc();
    let win = OpenScreenAppWindow::build(app, Some(doc), root.clone());
    let tp = &win.inspector.transcript_pane;

    let surface = tp.view();
    assert_eq!(surface.widget_name(), "transcript-writing");
    assert_eq!(surface.left_margin(), 12);
    let b = surface.buffer();
    let visible = b.text(&b.start_iter(), &b.end_iter(), false);
    assert!(!visible.contains("0.0s"));
    assert!(visible.matches('\n').count() <= 1);
    check_review_controls(&tp.root);

    // 3. Floating contextual toolbar container has "default" (NOT "text" I-Beam!),
    //    its gap-absorbing GestureClick runs strictly in Target phase (LIN-12, never Bubble),
    //    and every toolbar button has "pointer" cursor + non-empty tooltip.
    assert_eq!(cursor_name(tp.floating_menu()).as_deref(), Some("default"));
    let menu_controllers = tp.floating_menu().observe_controllers();
    let mut click_ctrl_count = 0u32;
    for i in 0..menu_controllers.n_items() {
        if let Some(obj) = menu_controllers.item(i) {
            if let Ok(click_ctrl) = obj.downcast::<gtk4::GestureClick>() {
                click_ctrl_count += 1;
                assert_eq!(
                    click_ctrl.propagation_phase(),
                    gtk4::PropagationPhase::Target,
                    "floating_menu GestureClick must stay in Target phase so child buttons receive real clicks (LIN-12)"
                );
            }
        }
    }
    assert!(
        click_ctrl_count >= 1,
        "floating_menu should have a Target-phase gap-absorbing GestureClick"
    );
    for btn in [
        tp.insert_button().upcast_ref::<gtk4::Widget>(),
        tp.cut_button().upcast_ref::<gtk4::Widget>(),
    ] {
        assert_eq!(cursor_name(btn).as_deref(), Some("pointer"));
        assert!(
            btn.tooltip_text()
                .is_some_and(|t| !t.trim().is_empty()),
            "transcript floating menu button must have a tooltip"
        );
    }

    // Typing never offers media controls or a persistent mode selector.
    tp.simulate_focus_and_place(0);
    assert!(!tp.floating_menu().is_visible());
    assert_eq!(tp.insert_button().label().as_deref(), Some("Insert clip"));

    // 4b. RC12 J7 regression: `[Insert clip | Delete inserted clip]` floating popup measures its
    //     real non-zero width when made visible before `measure()` and clamps strictly inside the
    //     Transcript pane so it never overflows behind the right Inspector rail.
    tp.insert_button().set_visible(true);
    tp.remove_button().set_visible(true);
    tp.cut_button().set_visible(false);
    tp.floating_menu().set_visible(true);
    let (min_w, nat_w, _, _) = tp
        .floating_menu()
        .measure(gtk4::Orientation::Horizontal, -1);
    let menu_w = nat_w.max(min_w);
    assert!(
        menu_w > 120,
        "visible [Insert clip | Delete inserted clip] menu must measure real width (>120px), got {menu_w}"
    );
    let pane_w = 340;
    let (clamped_x, _) = clamp_transcript_menu_position(325, 100, 20, menu_w, 38, pane_w, 480);
    assert!(
        clamped_x >= 6 && clamped_x + menu_w <= pane_w - 6,
        "clamped menu [{clamped_x}..{}] must stay strictly inside {pane_w}px Transcript pane",
        clamped_x + menu_w
    );
    tp.floating_menu().set_visible(false);
    tp.remove_button().set_visible(false);

    // 5. Escape, focus-leave, and outside-click (even on non-focusable canvas) dismiss the popup.
    assert!(!should_dismiss_menu_on_click(true, false));
    assert!(!should_dismiss_menu_on_click(false, true));
    assert!(should_dismiss_menu_on_click(false, false));

    tp.simulate_escape();
    assert!(!tp.is_menu_active());
    assert!(!tp.floating_menu().is_visible());

    tp.simulate_focus_and_place(0);
    assert!(tp.is_menu_active());
    tp.simulate_focus_leave();
    assert!(!tp.is_menu_active());
    assert!(!tp.floating_menu().is_visible());

    tp.simulate_focus_and_place(0);
    assert!(tp.is_menu_active());
    tp.simulate_outside_click();
    assert!(!tp.is_menu_active());
    assert!(!tp.floating_menu().is_visible());

    let _ = std::fs::remove_dir_all(&root);
}

fn check_hud_orientation_pivot_inspector_margin_and_edit_clip_720p_layout(app: &adw::Application) {
    let root = std::env::temp_dir().join(format!("os_gtk_lay_{}", next_unique_id("l")));
    let catalog = LocaleCatalog::load_default("en");
    let doc = make_two_clip_transcribed_doc();
    let win = OpenScreenAppWindow::build(app, Some(doc.clone()), root.clone());
    let hud = HudWindowWidget::new(app, &catalog, Rc::new(|| {}), Rc::new(|_| {}));

    // 1. HUD H <-> V pivot updates bar orientation & compact vertical class cleanly both ways (LIN-10 / LIN-A3).
    assert!(!hud.is_vertical());
    assert_eq!(hud.bar_box.orientation(), gtk4::Orientation::Horizontal);
    assert!(!hud.bar_box.has_css_class("openscreen-hud-bar-vertical"));
    hud.orient_btn.emit_clicked();
    assert!(hud.is_vertical());
    assert_eq!(hud.bar_box.orientation(), gtk4::Orientation::Vertical);
    assert!(hud.bar_box.has_css_class("openscreen-hud-bar-vertical"));
    let (_, vert_nat_h, _, _) = hud.bar_box.measure(gtk4::Orientation::Vertical, -1);
    assert!(
        vert_nat_h <= 620,
        "Vertical HUD natural height ({vert_nat_h}px) must fit inside a 720p monitor"
    );
    hud.orient_btn.emit_clicked();
    assert!(!hud.is_vertical());
    assert_eq!(hud.bar_box.orientation(), gtk4::Orientation::Horizontal);
    assert!(!hud.bar_box.has_css_class("openscreen-hud-bar-vertical"));

    // 1a. HUD Device Settings hides the 16:9 camera preview area when no camera is attached (LIN-A4),
    //     and all 7 Record-tab switches are native gtk4::Switch widgets with proper cursors (LIN-A5).
    assert_eq!(
        hud.popover_cam_area.get_visible(),
        hud.cam_quality_dropdown.is_sensitive(),
        "HUD Device Settings camera preview must be hidden when no camera is detected (LIN-A4)"
    );
    for sw in [
        &win.record_tab.system_audio_btn,
        &win.record_tab.microphone_btn,
        &win.record_tab.camera_btn,
        &win.record_tab.editable_cursor_btn,
        &win.record_tab.auto_zoom_btn,
        &win.record_tab.countdown_btn,
        &win.record_tab.add_to_project_btn,
    ] {
        let expected = if sw.is_sensitive() {
            "pointer"
        } else {
            "default"
        };
        assert_eq!(
            cursor_name(sw).as_deref(),
            Some(expected),
            "Record-tab native gtk4::Switch must carry {expected} cursor (LIN-A5)"
        );
    }

    // 1b. Open Inspector Trim card refreshes live duration text when Trim pill is resized externally (LIN-08).
    {
        let mut d = win.doc.borrow_mut();
        let mut h = win.history.borrow_mut();
        add_trim_with_history(&mut h, &mut d, 1.0, 2.5).unwrap();
    }
    let trim_id = win.doc.borrow().timeline.trim_ranges[0].id.clone();
    win.inspector
        .show_selection(Some(&TimelineSelection::Trim(trim_id.clone())));
    let mut sel_widgets = Vec::new();
    collect_widgets(&win.inspector.selection_body, &mut sel_widgets);
    assert!(
        sel_widgets
            .iter()
            .filter_map(|w| w.downcast_ref::<gtk4::Label>())
            .any(|l| l.text().contains("1.5s")),
        "Trim selection card should initially display 1.5s"
    );
    {
        let mut d = win.doc.borrow_mut();
        let mut h = win.history.borrow_mut();
        TimelineEdit::Resize(
            TimelineTrackLane::Trim,
            trim_id,
            SpanBounds {
                start: 1.0,
                end: 5.0,
            },
        )
        .apply(&mut d, &mut h)
        .unwrap();
    }
    let snap = win.doc.borrow().clone();
    win.inspector.sync_from_doc(&snap);
    let mut sel_widgets_after = Vec::new();
    collect_widgets(&win.inspector.selection_body, &mut sel_widgets_after);
    assert!(
        sel_widgets_after
            .iter()
            .filter_map(|w| w.downcast_ref::<gtk4::Label>())
            .any(|l| l.text().contains("4.0s")),
        "Trim selection card must update to 4.0s live after timeline pill resize"
    );

    // 2. Inspector has clean bottom breathing margin above Timeline.
    assert!(
        win.inspector.root.margin_bottom() >= 12,
        "inspector bottom margin ({}) should not be glued to timeline",
        win.inspector.root.margin_bottom()
    );

    // 3. Edit Clip modal fits 720p (<= 700px height), has top padding, and wraps body in ScrolledWindow.
    let edit_dlg = build_edit_clip_dialog(
        EditClipDialogDeps {
            doc: Rc::clone(&win.doc),
            history: Rc::clone(&win.history),
            clip_id: "c1".into(),
            preview_frame: None,
            crop_override: None,
            video_worker: None,
            audio_worker: None,
            on_doc_changed: Rc::new(|| {}),
        },
        &catalog,
    );
    assert!(
        edit_dlg.content_height() <= 700,
        "Edit Clip modal content height ({}) must fit 720p without clipping bottom controls",
        edit_dlg.content_height()
    );
    let child = edit_dlg.child().expect("EditClip dialog child");
    assert!(
        child.margin_top() >= 16,
        "Edit Clip modal top padding ({}) should provide clear breathing room",
        child.margin_top()
    );
    let mut widgets = Vec::new();
    collect_widgets(&child, &mut widgets);
    assert!(
        widgets.iter().any(|w| w.is::<gtk4::ScrolledWindow>()),
        "Edit Clip modal must wrap body controls in a ScrolledWindow so footer never clips at 720p"
    );
    assert!(
        widgets
            .iter()
            .filter(|w| w.is::<gtk4::Entry>())
            .all(|e| cursor_name(e).as_deref() == Some("text")),
        "all Edit Clip numeric entries must have text cursor"
    );

    // 4. Stage hover cursor returns default on empty canvas and grab over PiP overlay.
    let stage_model = InteractiveStageModel::default();
    assert_eq!(stage_hover_cursor_name(&stage_model, &doc, 10.0, 10.0), "default");
    let vp = stage_model.viewport();
    let pip_cx = vp.x + (0.76 + 0.10) * vp.width;
    let pip_cy = vp.y + (0.72 + 0.11) * vp.height;
    assert_eq!(
        stage_hover_cursor_name(&stage_model, &doc, pip_cx, pip_cy),
        "grab"
    );

    finish_unpresented_dialog(edit_dlg);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stage_pip_zoom_annotation_resize_and_hud_monitor_clamping() {
    // 1. LIN-A1: 3x3 webcam anchor mapping + PiP drag persists `webcamAnchor`.
    assert_eq!(nearest_webcam_anchor(0.1, 0.1), "top-left");
    assert_eq!(nearest_webcam_anchor(0.5, 0.1), "top");
    assert_eq!(nearest_webcam_anchor(0.9, 0.1), "top-right");
    assert_eq!(nearest_webcam_anchor(0.1, 0.5), "left");
    assert_eq!(nearest_webcam_anchor(0.5, 0.5), "center");
    assert_eq!(nearest_webcam_anchor(0.9, 0.5), "right");
    assert_eq!(nearest_webcam_anchor(0.1, 0.9), "bottom-left");
    assert_eq!(nearest_webcam_anchor(0.5, 0.9), "bottom");
    assert_eq!(nearest_webcam_anchor(0.9, 0.9), "bottom-right");

    let mut doc = make_two_clip_transcribed_doc();
    doc.annotations.push(AxcutAnnotationRegion {
        id: "ann_resize".into(),
        start_ms: 0.0,
        end_ms: 5000.0,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        kind: AnnotationType::Text,
        content: "Note".into(),
        text_content: Some("Note".into()),
        image_content: None,
        space: Some("frame".into()),
        position: Point2D { x: 10.0, y: 10.0 },
        size: Size2D {
            width: 24.0,
            height: 16.0,
        },
        style: AnnotationStyle {
            color: "#ffffff".into(),
            background_color: "transparent".into(),
            last_background_color: None,
            font_size: 20.0,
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

    let mut stage = InteractiveStageModel::default();
    let vp = stage.viewport();
    assert!(stage.apply_drag(
        &mut doc,
        &StageDragTarget::Pip,
        -vp.width * 0.72,
        -vp.height * 0.70,
    ));
    let persisted_anchor = doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.get("webcamAnchor"))
        .and_then(|v| v.as_str());
    assert_eq!(
        persisted_anchor,
        Some("top-left"),
        "dragging PiP to top-left must persist webcamAnchor in legacy_editor (LIN-A1)"
    );

    // 2. LIN-A2: Selected zoom focus reticle is hittable & draggable even outside its time window.
    stage.timeline_sec = 0.0; // z1 is [1000ms..3000ms]
    stage.selected_overlay_id = Some("z1".into());
    let z_cx = vp.x + 0.5 * vp.width;
    let z_cy = vp.y + 0.5 * vp.height;
    assert_eq!(stage_hover_cursor_name(&stage, &doc, z_cx, z_cy), "grab");
    assert_eq!(
        stage.pick_drag_target(&doc, z_cx, z_cy),
        Some(StageDragTarget::ZoomFocus("z1".into()))
    );
    assert!(stage.apply_drag(
        &mut doc,
        &StageDragTarget::ZoomFocus("z1".into()),
        vp.width * 0.15,
        -vp.height * 0.10,
    ));
    assert!((doc.zoom_ranges[0].focus.cx - 0.65).abs() < 1e-4);
    assert!((doc.zoom_ranges[0].focus.cy - 0.40).abs() < 1e-4);

    // 3. LIN-A2: Selected annotation bottom-right handle shows nwse-resize & resizes cleanly.
    stage.selected_overlay_id = Some("ann_resize".into());
    let ann_box = stage
        .overlays(&doc)
        .into_iter()
        .find(|b| b.id == "ann_resize")
        .expect("annotation overlay box");
    let handle_x = ann_box.x + ann_box.width;
    let handle_y = ann_box.y + ann_box.height;
    assert_eq!(
        stage_hover_cursor_name(&stage, &doc, handle_x, handle_y),
        "nwse-resize"
    );
    assert_eq!(
        stage.pick_drag_target(&doc, handle_x, handle_y),
        Some(StageDragTarget::AnnotationResize("ann_resize".into()))
    );
    assert!(stage.apply_drag(
        &mut doc,
        &StageDragTarget::AnnotationResize("ann_resize".into()),
        ann_box.width * 0.5,
        0.0,
    ));
    let resized = stage.overlays(&doc).into_iter().find(|b| b.id == "ann_resize").unwrap();
    assert!((resized.width / ann_box.width - 1.5).abs() < 0.02);
    assert!((resized.height / ann_box.height - 1.5).abs() < 0.02, "it keeps its shape");

    // 4. LIN-A3: HUD H <-> V X11 monitor clamping keeps pivoted pill 100% on-screen at 720p & multi-monitor.
    assert_eq!(
        clamp_hud_origin_to_monitor(600, 640, 46, 460, (0, 0, 1280, 720), 24),
        (600, 236)
    );
    assert_eq!(
        clamp_hud_origin_to_monitor(1200, 100, 640, 52, (0, 0, 1280, 720), 24),
        (616, 100)
    );
    assert_eq!(
        clamp_hud_origin_to_monitor(3100, 650, 48, 480, (1920, 0, 1280, 720), 24),
        (3100, 216)
    );
}

#[test]
fn responsive_layout_and_dialog_clamping_math_across_resolutions() {
    for &(w, h) in &[
        (960, 680),
        (1024, 680),
        (1280, 720),
        (1440, 900),
        (1920, 1080),
    ] {
        for chat_open in [false, true] {
            for transcript_open in [false, true] {
                let l = compute_responsive_editor_layout(w, h, chat_open, transcript_open, None);
                assert!(
                    l.preview_width >= 320,
                    "preview_width {} < 320 at {w}x{h} chat={chat_open} tr={transcript_open}",
                    l.preview_width
                );
                assert!(
                    l.preview_height >= 180,
                    "preview_height {} < 180 at {w}x{h} chat={chat_open} tr={transcript_open}",
                    l.preview_height
                );
                assert!(
                    l.inspector_margin_bottom >= 12,
                    "inspector_margin_bottom {} < 12 at {w}x{h}",
                    l.inspector_margin_bottom
                );
                assert_eq!(l.compact_toolbar, w < 1080);
                assert!(l.inspector_card_width <= l.max_inspector_card_width);
            }
        }
    }

    // Dialog clamping keeps wide/tall dialogs comfortably inside 960x680 and 1024x680 windows.
    assert_eq!(clamp_dialog_content_size(920, 600, 960, 680), (912, 600));
    // Allow 64 px for the dialog chrome, including the bottom action row.
    assert_eq!(clamp_dialog_content_size(920, 648, 1024, 680), (920, 616));
    assert_eq!(clamp_dialog_content_size(920, 680, 1280, 720), (920, 656));
    assert_eq!(clamp_dialog_content_size(740, 610, 1440, 900), (740, 610));
}

fn check_responsive_window_resize_and_dialogs_across_resolutions(app: &adw::Application) {
    let root = std::env::temp_dir().join(format!("os_gtk_resp_{}", next_unique_id("r")));
    let cfg = root.join("config");
    let catalog = LocaleCatalog::load_default("en");
    let doc = make_two_clip_transcribed_doc();
    let win = OpenScreenAppWindow::build(app, Some(doc), root.clone());

    // 1. Resize across compact & desktop resolutions: Preview >= 320x180, bottom margin >= 12px,
    //    HeaderBar & Timeline compact mode toggles cleanly, and GTK4 minimum size fits 960x680.
    for &(w, h) in &[
        (960, 680),
        (1024, 680),
        (1280, 720),
        (1440, 900),
        (1920, 1080),
    ] {
        let layout = win.apply_responsive_layout(w, h);
        assert!(layout.preview_width >= 320);
        assert!(layout.preview_height >= 180);
        assert!(win.workspace_paned.position() >= 320);
        assert!(win.timeline_paned.position() >= 204);
        assert!(
            win.inspector.root.margin_bottom() >= 12,
            "inspector bottom breathing margin lost at {w}x{h}"
        );
        let expect_compact = w < 1080;
        assert_eq!(
            win.header.bar.has_css_class("openscreen-header-compact"),
            expect_compact,
            "HeaderBar compact class mismatch at {w}x{h}"
        );
        assert_eq!(
            win.timeline.zoom_label.get_visible(),
            !expect_compact,
            "Timeline zoom label compact toggle mismatch at {w}x{h}"
        );
    }

    // 2. At 960x680, actual GTK4 minimum measure of HeaderBar, Timeline, and Window fits cleanly!
    win.apply_responsive_layout(960, 680);
    let (hdr_min_w, _, _, _) = win.header.bar.measure(gtk4::Orientation::Horizontal, -1);
    assert!(
        hdr_min_w <= 960,
        "HeaderBar minimum width ({hdr_min_w}px) exceeds 960px and would clip Export on narrow windows"
    );
    let (tl_min_w, _, _, _) = win.timeline.root.measure(gtk4::Orientation::Horizontal, -1);
    assert!(
        tl_min_w <= 960,
        "Timeline toolbar minimum width ({tl_min_w}px) exceeds 960px and would overlap controls"
    );
    let (win_min_w, _, _, _) = win.window.measure(gtk4::Orientation::Horizontal, -1);
    let (win_min_h, _, _, _) = win.window.measure(gtk4::Orientation::Vertical, -1);
    assert!(
        win_min_w <= 960,
        "Window minimum width ({win_min_w}px) exceeds 960px"
    );
    assert!(
        win_min_h <= 680,
        "Window minimum height ({win_min_h}px) exceeds 680px"
    );

    // 3. Toggling Chat + Transcript at 1024x680 clamps Inspector so Preview keeps >= 320px,
    //    and widening back to 1440x900 restores full 456px Transcript width!
    win.header.chat_toggle_btn.set_active(true);
    let narrow_chat = win.apply_responsive_layout(1024, 680);
    assert!(narrow_chat.preview_width >= 320);
    assert!(win.chat.root.width_request() <= 272);
    if let Some((_, tr_btn)) = win
        .inspector
        .rail_facet_buttons
        .iter()
        .find(|(f, _)| *f == openscreen_linux::ui_state::InspectorFacet::Transcript)
    {
        tr_btn.set_active(true);
    }
    let narrow_tr = win.apply_responsive_layout(1024, 680);
    assert!(narrow_tr.preview_width >= 320);
    assert!(win.inspector.card_frame.width_request() <= narrow_tr.max_inspector_card_width);
    let wide_tr = win.apply_responsive_layout(1440, 900);
    assert_eq!(wide_tr.inspector_card_width, 456);
    assert_eq!(win.inspector.card_frame.width_request(), 456);
    win.header.chat_toggle_btn.set_active(false);

    // 4. Every major modal fits 1024x680 (width <= 960, height <= 624) and wraps its body in a ScrolledWindow.
    let vault = Rc::new(LinuxSecretServiceStore::new(
        "openscreen-gtk-resp-test",
        root.join("vault.json"),
    ));
    let settings = Rc::new(RefCell::new(PersistedNativeSettings::default()));
    let legacy_bundle = Rc::new(RefCell::new(LinuxPreferencesBundle::default()));
    let mcp = Rc::new(RefCell::new(McpRuntimeController::new(root.clone())));

    let dialogs: Vec<(&str, adw::Dialog)> = vec![
        (
            "ExportDialog",
            build_export_dialog(
                Rc::clone(&win.doc),
                Rc::new(RefCell::new(ExportDialogState::default())),
                &catalog,
            ),
        ),
        (
            "EditClipDialog",
            build_edit_clip_dialog(
                EditClipDialogDeps {
                    doc: Rc::clone(&win.doc),
                    history: Rc::clone(&win.history),
                    clip_id: "c1".into(),
                    preview_frame: None,
                    crop_override: None,
                    video_worker: None,
                    audio_worker: None,
                    on_doc_changed: Rc::new(|| {}),
                },
                &catalog,
            ),
        ),
        (
            "AiSettingsDialog",
            build_ai_settings_dialog(
                AiSettingsDialogDeps {
                    vault: Rc::clone(&vault),
                    settings: Rc::clone(&settings),
                    legacy_bundle,
                    mcp_runtime: mcp,
                    doc: Rc::clone(&win.doc),
                    shortcuts: Rc::clone(&win.shortcuts),
                    config_dir: cfg.clone(),
                    on_doc_changed: Rc::new(|| {}),
                    on_ai_settings_changed: Rc::new(|| {}),
                    initial_tab: Default::default(),
                },
                &catalog,
            ),
        ),
        (
            "ShortcutsDialog",
            build_shortcuts_dialog(
                Rc::new(RefCell::new(ShortcutMap::default())),
                cfg.clone(),
                &catalog,
            ),
        ),
        (
            "OpenProjectDialog",
            build_open_project_dialog(
                OpenProjectDialogDeps {
                    projects_root: root.clone(),
                    recordings_dir: root.clone(),
                    config_dir: cfg,
                    open_project_path: Rc::new(RefCell::new(None)),
                    doc: Rc::clone(&win.doc),
                    on_open_path: Rc::new(|_| {}),
                },
                &catalog,
            ),
        ),
    ];

    for (name, dlg) in dialogs {
        assert!(
            dlg.content_width() <= 960,
            "{name} content_width ({}) exceeds 1024px window budget",
            dlg.content_width()
        );
        assert!(
            dlg.content_height() <= 624,
            "{name} content_height ({}) exceeds 680px window budget",
            dlg.content_height()
        );
        let child = dlg
            .child()
            .unwrap_or_else(|| panic!("{name} must have content child"));
        let mut desc = Vec::new();
        collect_widgets(&child, &mut desc);
        assert!(
            desc.iter().any(|w| w.is::<gtk4::ScrolledWindow>()),
            "{name} must wrap body in ScrolledWindow so footer buttons never clip at 1024x680"
        );
        finish_unpresented_dialog(dlg);
    }

    let _ = std::fs::remove_dir_all(&root);
}

fn check_review_controls(root: &gtk4::Box) {
    fn window(name: &str) -> gtk4::Window {
        gtk4::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk4::Window>().ok())
            .find(|w| w.widget_name() == name && w.is_visible())
            .expect("visible transcript dialog")
    }
    fn named(root: &impl IsA<gtk4::Widget>, name: &str) -> gtk4::Widget {
        let mut widgets = vec![];
        collect_widgets(root, &mut widgets);
        widgets
            .into_iter()
            .find(|w| w.widget_name() == name)
            .expect("transcript control")
    }
    let generate = named(root, "transcript-generate")
        .downcast::<gtk4::Button>()
        .unwrap();
    generate.emit_clicked();
    let review = window("transcript-review");
    let voice = named(&review, "transcript-review-voice")
        .downcast::<gtk4::Switch>()
        .unwrap();
    let camera = named(&review, "transcript-review-camera")
        .downcast::<gtk4::Switch>()
        .unwrap();
    assert!(voice.is_active() && camera.is_active());
    voice.set_active(false);
    assert!(!camera.is_active() && !camera.is_sensitive());
    voice.set_active(true);
    assert!(camera.is_sensitive());
    camera.set_active(true);
    named(&review, "transcript-advanced")
        .downcast::<gtk4::Button>()
        .unwrap()
        .emit_clicked();
    let editor = window("transcript-editor");
    let selection_view = named(&editor, "transcript-selection").downcast::<gtk4::TextView>().unwrap();
    assert!(!selection_view.is_editable());
    assert!(!selection_view.is_cursor_visible());
    let buffer = selection_view.buffer();
    buffer.select_range(&buffer.start_iter(), &buffer.end_iter());
    let choice = |name: &str| {
        named(&editor, name)
            .downcast::<gtk4::ToggleButton>()
            .unwrap()
    };
    choice("transcript-voice-1").emit_clicked();
    assert!(choice("transcript-voice-1").is_active());
    assert!(choice("transcript-camera-1").is_sensitive());
    named(&editor, "transcript-return")
        .downcast::<gtk4::Button>()
        .unwrap()
        .emit_clicked();
    let summary = window("transcript-review");
    // Per-passage choices replace the switches until an explicit reset.
    let mut shown = vec![];
    collect_widgets(&summary, &mut shown);
    assert!(shown.iter().all(|w| w.widget_name() != "transcript-review-voice"));
    assert!(named(&summary, "transcript-reset").is_visible());
    named(&summary, "transcript-cancel")
        .downcast::<gtk4::Button>()
        .unwrap()
        .emit_clicked();
}

fn pump_glib_ms(ms: u64) {
    let ctx = gtk4::glib::MainContext::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < deadline {
        while ctx.iteration(false) {}
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    while ctx.iteration(false) {}
}

#[cfg(target_os = "linux")]
fn x11_send_keys_to_window(
    win: &impl IsA<gtk4::Native>,
    combos: &[(&[&str], &str)],
) -> bool {
    use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CString};

    let Some(surface) = win.surface() else {
        return false;
    };
    if !surface.type_().name().starts_with("GdkX11") {
        return false;
    }

    type GetXidFn = unsafe extern "C" fn(*mut c_void) -> c_ulong;
    type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type XCloseDisplayFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type XSetInputFocusFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_ulong) -> c_int;
    type XSyncFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
    type XFlushFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type XStringToKeysymFn = unsafe extern "C" fn(*const c_char) -> c_ulong;
    type XKeysymToKeycodeFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_uint;
    type XTestFakeKeyEventFn = unsafe extern "C" fn(*mut c_void, c_uint, c_int, c_ulong) -> c_int;

    unsafe {
        let p_xid = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_surface_get_xid".as_ptr());
        let lib_x11 = libc::dlopen(c"libX11.so.6".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
        let lib_xtst = libc::dlopen(c"libXtst.so.6".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
        if p_xid.is_null() || lib_x11.is_null() || lib_xtst.is_null() {
            return false;
        }
        let get_xid: GetXidFn = std::mem::transmute(p_xid);
        let xopen: XOpenDisplayFn =
            std::mem::transmute(libc::dlsym(lib_x11, c"XOpenDisplay".as_ptr()));
        let xclose: XCloseDisplayFn =
            std::mem::transmute(libc::dlsym(lib_x11, c"XCloseDisplay".as_ptr()));
        let xfocus: XSetInputFocusFn =
            std::mem::transmute(libc::dlsym(lib_x11, c"XSetInputFocus".as_ptr()));
        let xsync: XSyncFn = std::mem::transmute(libc::dlsym(lib_x11, c"XSync".as_ptr()));
        let xflush: XFlushFn = std::mem::transmute(libc::dlsym(lib_x11, c"XFlush".as_ptr()));
        let str_to_sym: XStringToKeysymFn =
            std::mem::transmute(libc::dlsym(lib_x11, c"XStringToKeysym".as_ptr()));
        let sym_to_kc: XKeysymToKeycodeFn =
            std::mem::transmute(libc::dlsym(lib_x11, c"XKeysymToKeycode".as_ptr()));
        let xtest_key: XTestFakeKeyEventFn =
            std::mem::transmute(libc::dlsym(lib_xtst, c"XTestFakeKeyEvent".as_ptr()));

        let xid = get_xid(gtk4::glib::object::ObjectType::as_ptr(&surface).cast::<c_void>());
        let dpy = xopen(std::ptr::null());
        if xid == 0 || dpy.is_null() {
            return false;
        }
        // RevertToPointerRoot = 1, CurrentTime = 0
        xfocus(dpy, xid, 1, 0);
        xsync(dpy, 0);

        for &(mods, key) in combos {
            let mut mod_kcs = Vec::new();
            for &m in mods {
                let c_m = CString::new(m).unwrap();
                let kc = sym_to_kc(dpy, str_to_sym(c_m.as_ptr()));
                if kc != 0 {
                    xtest_key(dpy, kc, 1, 0);
                    mod_kcs.push(kc);
                }
            }
            let c_k = CString::new(key).unwrap();
            let kc = sym_to_kc(dpy, str_to_sym(c_k.as_ptr()));
            if kc != 0 {
                xtest_key(dpy, kc, 1, 0);
                xtest_key(dpy, kc, 0, 0);
            }
            for &mkc in mod_kcs.iter().rev() {
                xtest_key(dpy, mkc, 0, 0);
            }
            xflush(dpy);
        }
        xclose(dpy);
    }
    true
}

/// Regression suite covering all 6 Linux RC15 pre-cut defects (#198/#202):
/// 1. HUD hide / Device Settings stream release never double-borrows `runtime`.
/// 2. Keyboard Shortcuts capture (`k`, `F9`, `Ctrl+Alt+R`, `Ctrl+Shift+K`) + `Save`
///    (and `Save` while still capturing) never panics/aborts and persists cleanly.
/// 3. Countdown overlay window is resizable with transparent `.openscreen-countdown-window` styling.
/// 4. Editor timeline stays chronologically LTR (`TextDirection::Ltr`, `rtl == false`) in `fa` RTL.
/// 5. Live locale switch `EN -> FA -> EN` updates HUD tooltips/Device Settings, Editor Transcript,
///    Cursor `Show keystrokes`, timeline toolbar tooltips, and `OpenScreen menu`/`Style presets`.
/// 6. Cursor keystrokes theme label reads `Theme`/`پوسته` (never `Cursor style`), and Export
///    dialog output path entry stays unclipped with explicit height.
fn check_rc15_precut_defect_regressions(app: &adw::Application) {
    use openscreen_app::shortcuts_store::ShortcutActionId;
    use openscreen_linux::desktop::are_global_shortcuts_suspended;
    use openscreen_linux::i18n::apply_gtk_locale_direction;

    let root = std::env::temp_dir().join(format!("os_gtk_rc15_{}", next_unique_id("rc15")));
    let cfg = root.join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    let en = LocaleCatalog::load_default("en");
    let fa = LocaleCatalog::load_default("fa");

    // --- Defects #1, #3, #5 (HUD) ---
    let hud = HudWindowWidget::new(app, &en, Rc::new(|| {}), Rc::new(|_| {}));
    assert!(
        hud.countdown_win.is_resizable(),
        "countdown_win must be resizable so Wayland compositors do not clamp it to 240x256"
    );
    assert!(
        hud.countdown_win.has_css_class("openscreen-countdown-window"),
        "countdown_win must carry .openscreen-countdown-window for transparent background styling"
    );
    hud.window.present();
    pump_glib_ms(40);
    hud.window.set_visible(false);
    pump_glib_ms(30);

    // Live locale switch on HUD: EN -> FA -> EN updates every HUD tooltip & Device Settings label.
    let en_studio_tip = hud.studio_btn.tooltip_text().unwrap_or_default().to_string();
    let en_hide_tip = hud.hide_btn.tooltip_text().unwrap_or_default().to_string();
    let en_quit_tip = hud.quit_btn.tooltip_text().unwrap_or_default().to_string();
    let en_rec_tip = hud.record_btn.tooltip_text().unwrap_or_default().to_string();
    let en_settings_tip = hud
        .settings_btn
        .tooltip_text()
        .unwrap_or_default()
        .to_string();
    hud.apply_locale(&fa);
    assert_ne!(
        hud.studio_btn.tooltip_text().unwrap_or_default().as_str(),
        en_studio_tip
    );
    assert_ne!(
        hud.hide_btn.tooltip_text().unwrap_or_default().as_str(),
        en_hide_tip
    );
    assert_ne!(
        hud.quit_btn.tooltip_text().unwrap_or_default().as_str(),
        en_quit_tip
    );
    assert_ne!(
        hud.record_btn.tooltip_text().unwrap_or_default().as_str(),
        en_rec_tip
    );
    assert_ne!(
        hud.settings_btn.tooltip_text().unwrap_or_default().as_str(),
        en_settings_tip
    );
    assert_eq!(
        hud.marker_btn.tooltip_text().as_deref(),
        Some(fa.t("shortcuts.actions.addMarker").as_str())
    );
    if let Some(pop) = hud.settings_btn.popover() {
        let mut pop_widgets = Vec::new();
        collect_widgets(&pop, &mut pop_widgets);
        let pop_labels: Vec<String> = pop_widgets
            .iter()
            .filter_map(|w| w.downcast_ref::<gtk4::Label>().map(|l| l.text().to_string()))
            .collect();
        assert!(
            pop_labels.iter().any(|l| l == "نمایش کلیدها"),
            "HUD Device Settings must localize `Show keystrokes` to Persian, got {pop_labels:?}"
        );
        assert!(
            pop_labels
                .iter()
                .any(|l| l == fa.t("launch.deviceSettings.title").as_str()),
            "HUD Device Settings title must localize to Persian, got {pop_labels:?}"
        );
        assert!(
            pop_labels
                .iter()
                .any(|l| l == fa.t("editor.rec.autoZoom").as_str()),
            "HUD Device Settings Auto-zoom label must localize to Persian, got {pop_labels:?}"
        );
    }
    hud.apply_locale(&en);
    assert_eq!(
        hud.studio_btn.tooltip_text().as_deref(),
        Some(en_studio_tip.as_str())
    );
    hud.close_without_prompt();

    // --- Defects #2, #4, #5, #6 (Editor + Dialogs) ---
    let doc = make_two_clip_transcribed_doc();
    let win = OpenScreenAppWindow::build(app, Some(doc), root.clone());
    win.window.present();
    pump_glib_ms(80);

    // Defect #6 (Cursor keystrokes theme label reads `Theme`, never `Cursor style`).
    let collect_labels = |w: &gtk4::Widget| -> Vec<String> {
        let mut all = Vec::new();
        collect_widgets(w, &mut all);
        all.into_iter()
            .filter_map(|item| {
                item.downcast_ref::<gtk4::Label>()
                    .map(|l| l.text().to_string())
            })
            .collect()
    };
    let mut insp_all = Vec::new();
    collect_widgets(win.inspector.root.upcast_ref::<gtk4::Widget>(), &mut insp_all);
    let keystrokes_card = insp_all
        .iter()
        .find(|w| w.widget_name() == "cur.keystrokes")
        .cloned()
        .expect("Cursor inspector must contain `cur.keystrokes` card");
    let en_ks_labels = collect_labels(&keystrokes_card);
    assert!(
        en_ks_labels.iter().any(|l| l == "Show keystrokes"),
        "Cursor keystrokes card must show `Show keystrokes`, got {en_ks_labels:?}"
    );
    assert!(
        en_ks_labels.iter().any(|l| l == "Theme"),
        "Cursor keystrokes theme row must be labeled `Theme`, got {en_ks_labels:?}"
    );
    assert!(
        !en_ks_labels.iter().any(|l| l == "Cursor style"),
        "Cursor keystrokes theme row must NOT be mislabeled `Cursor style`, got {en_ks_labels:?}"
    );

    // Defect #4 & #5 (Switch Editor live EN -> FA -> EN).
    apply_gtk_locale_direction(&fa);
    win.apply_locale(&fa);
    assert_eq!(
        gtk4::Widget::default_direction(),
        gtk4::TextDirection::Rtl,
        "Persian locale must set GTK default direction to RTL"
    );
    // Timeline & transport clock stay strictly LTR!
    assert_eq!(win.timeline.root.direction(), gtk4::TextDirection::Ltr);
    assert_eq!(
        win.timeline.drawing_area.direction(),
        gtk4::TextDirection::Ltr
    );
    assert_eq!(
        win.timeline.navigator_area.direction(),
        gtk4::TextDirection::Ltr
    );
    assert_eq!(
        win.timeline.timecode_btn.direction(),
        gtk4::TextDirection::Ltr
    );
    assert_eq!(
        win.timeline.timecode_label.direction(),
        gtk4::TextDirection::Ltr
    );
    assert_eq!(
        win.timeline.timecode_label.pango_context().base_dir(),
        gtk4::pango::Direction::Ltr
    );
    // Header tooltips localized to Persian.
    assert_eq!(
        win.header.wordmark_btn.tooltip_text().as_deref(),
        Some(fa.t_or("editor.topbar.openScreenMenu", "OpenScreen menu").as_str())
    );
    assert_eq!(
        win.header.presets_btn.tooltip_text().as_deref(),
        Some(fa.t_or("settings.stylePresets.menuLabel", "Style presets").as_str())
    );
    // Timeline toolbar tooltips localized to Persian.
    assert_eq!(
        win.timeline.auto_enhance_btn.tooltip_text().as_deref(),
        Some(fa.t("timeline.toolbar.autoEnhance").as_str())
    );
    assert_eq!(
        win.timeline.trim_btn.tooltip_text().as_deref(),
        Some(fa.t("timeline.buttons.addTrim").as_str())
    );
    assert_eq!(
        win.timeline.add_audio_btn.tooltip_text().as_deref(),
        Some(fa.t("timeline.audio.importFile").as_str())
    );
    assert_eq!(
        win.timeline.zoom_btn.tooltip_text().as_deref(),
        Some(fa.t("timeline.buttons.addZoom").as_str())
    );
    // Inspector Cursor keystrokes + Transcript labels localized to Persian.
    let fa_insp_labels = collect_labels(win.inspector.root.upcast_ref());
    assert!(
        fa_insp_labels.iter().any(|l| l == "نمایش کلیدها"),
        "Cursor `Show keystrokes` must localize to Persian, got sample: {:?}",
        &fa_insp_labels[..fa_insp_labels.len().min(30)]
    );
    assert!(
        fa_insp_labels.iter().any(|l| l == "پوسته"),
        "Cursor keystrokes `Theme` must localize to Persian `پوسته`"
    );
    assert!(
        fa_insp_labels
            .iter()
            .any(|l| l == fa.t("settings.transcript.title").as_str()),
        "Transcript heading must localize to Persian"
    );
    assert!(
        fa_insp_labels
            .iter()
            .any(|l| l == fa.t_or("editor.transcript.generate", "Generate…").as_str()),
        "Transcript `Generate…` button must localize to Persian"
    );

    // Revert cleanly back to EN + LTR.
    apply_gtk_locale_direction(&en);
    win.apply_locale(&en);
    assert_eq!(gtk4::Widget::default_direction(), gtk4::TextDirection::Ltr);
    assert_eq!(
        win.timeline.add_audio_btn.tooltip_text().as_deref(),
        Some("Import audio file")
    );

    // Option C v5 Export & Share dialog: responsive sizing, direct footer actions, smart-cache
    // live invalidation, and zero legacy X share controls.
    std::fs::create_dir_all(&root).unwrap();
    let cached_file = root.join("cached_render.mp4");
    std::fs::write(&cached_file, b"mock-mp4").unwrap();
    let exp_state = Rc::new(RefCell::new(ExportDialogState::default()));
    {
        let fp = exp_state.borrow().current_render_fingerprint(&win.doc.borrow());
        exp_state
            .borrow_mut()
            .record_completed_render(fp, cached_file.clone(), 10.0, 1.2);
    }
    let export_dlg = build_export_dialog(Rc::clone(&win.doc), Rc::clone(&exp_state), &en);
    assert!(
        export_dlg.content_height() >= 600 && export_dlg.content_height() <= 624,
        "Export & Share dialog content_height ({}) must fit 1024x680 cleanly",
        export_dlg.content_height()
    );
    let mut exp_widgets = Vec::new();
    collect_widgets(&export_dlg.child().unwrap(), &mut exp_widgets);
    for required_name in [
        "export-copy-action-btn",
        "export-drive-action-btn",
        "export-copy-video-btn",
        "export-copy-path-btn",
        "export-smart-cache-banner",
    ] {
        assert!(
            exp_widgets.iter().any(|w| w.widget_name() == required_name),
            "Export & Share dialog missing required widget `{required_name}`"
        );
    }
    assert!(
        !exp_widgets
            .iter()
            .any(|w| w.widget_name() == "export-share-on-x-btn"),
        "Export & Share dialog must never contain legacy X share button"
    );
    let cache_banner = exp_widgets
        .iter()
        .find(|w| w.widget_name() == "export-smart-cache-banner")
        .unwrap();
    assert!(
        cache_banner.get_visible(),
        "Smart-cache banner must be visible when cached render matches current settings"
    );
    let credit_sw = exp_widgets
        .iter()
        .find_map(|w| {
            (w.widget_name() == "export-made-with-credit-switch")
                .then(|| w.downcast_ref::<gtk4::Switch>().cloned())
                .flatten()
        })
        .expect("Made with OpenScreen credit switch");
    credit_sw.set_active(true);
    assert!(
        !cache_banner.get_visible(),
        "Toggling Made with OpenScreen credit must immediately invalidate smart-cache banner"
    );
    credit_sw.set_active(false);
    assert!(
        cache_banner.get_visible(),
        "Restoring matching settings must re-enable smart-cache banner"
    );
    finish_unpresented_dialog(export_dlg);

    // Defect #2 (Keyboard Shortcuts live capture + Save under Xvfb with real XTest key events).
    let sc_map = Rc::new(RefCell::new(ShortcutMap::default()));
    let sc_dlg = build_shortcuts_dialog(Rc::clone(&sc_map), cfg.clone(), &en);
    sc_dlg.present(Some(&win.window));
    pump_glib_ms(120);

    let mut sc_widgets = Vec::new();
    collect_widgets(&sc_dlg.child().unwrap(), &mut sc_widgets);
    let start_rec_btn = sc_widgets
        .iter()
        .find_map(|w| {
            let b = w.downcast_ref::<gtk4::Button>()?;
            (b.label().as_deref() == Some("Shift + Alt + R")).then(|| b.clone())
        })
        .expect("Start Recording shortcut button (`Shift + Alt + R`)");
    let save_btn = sc_widgets
        .iter()
        .find_map(|w| {
            let b = w.downcast_ref::<gtk4::Button>()?;
            (b.label().as_deref() == Some("Save")).then(|| b.clone())
        })
        .expect("Shortcuts dialog Save button");

    start_rec_btn.emit_clicked();
    start_rec_btn.grab_focus();
    pump_glib_ms(40);
    assert_eq!(start_rec_btn.label().as_deref(), Some("Press keys…"));
    assert!(are_global_shortcuts_suspended());

    #[cfg(target_os = "linux")]
    let xtest_ran = x11_send_keys_to_window(&win.window, &[(&[], "k")]);
    #[cfg(not(target_os = "linux"))]
    let xtest_ran = false;

    if xtest_ran {
        pump_glib_ms(80);
        // Bare 'k' must be rejected for global hotkeys and restore the previous binding.
        assert_eq!(start_rec_btn.label().as_deref(), Some("Shift + Alt + R"));
        assert!(!are_global_shortcuts_suspended());

        // Capture F9 -> exits `Press keys…` cleanly without BorrowMutError!
        start_rec_btn.emit_clicked();
        start_rec_btn.grab_focus();
        pump_glib_ms(40);
        assert_eq!(start_rec_btn.label().as_deref(), Some("Press keys…"));
        assert!(x11_send_keys_to_window(&win.window, &[(&[], "F9")]));
        pump_glib_ms(80);
        assert_eq!(
            start_rec_btn.label().as_deref(),
            Some("F9"),
            "F9 must exit `Press keys…` and bind cleanly"
        );

        // Capture Ctrl+Alt+R -> exits `Press keys…` cleanly!
        start_rec_btn.emit_clicked();
        start_rec_btn.grab_focus();
        pump_glib_ms(40);
        assert!(x11_send_keys_to_window(
            &win.window,
            &[(&["Control_L", "Alt_L"], "r")]
        ));
        pump_glib_ms(80);
        assert_eq!(
            start_rec_btn.label().as_deref(),
            Some("Ctrl + Alt + R"),
            "Ctrl+Alt+R must exit `Press keys…` and bind cleanly"
        );

        // Capture Ctrl+Shift+K -> exits `Press keys…` cleanly!
        start_rec_btn.emit_clicked();
        start_rec_btn.grab_focus();
        pump_glib_ms(40);
        assert!(x11_send_keys_to_window(
            &win.window,
            &[(&["Control_L", "Shift_L"], "k")]
        ));
        pump_glib_ms(80);
        assert_eq!(
            start_rec_btn.label().as_deref(),
            Some("Ctrl + Shift + K"),
            "Ctrl+Shift+K must exit `Press keys…` and bind cleanly"
        );
    }

    // Click Save -> must persist cleanly without crashing or leaving global shortcuts suspended.
    save_btn.emit_clicked();
    pump_glib_ms(80);
    assert!(!are_global_shortcuts_suspended());
    let expected_saved = if xtest_ran {
        "Ctrl + Shift + K"
    } else {
        "Shift + Alt + R"
    };
    assert_eq!(
        sc_map
            .borrow()
            .binding_for(ShortcutActionId::StartRecording)
            .format_keycap(),
        expected_saved
    );
    assert_eq!(
        ShortcutMap::load(&cfg)
            .binding_for(ShortcutActionId::StartRecording)
            .format_keycap(),
        expected_saved
    );

    // Also verify clicking Save while STILL in `Press keys…` mode never aborts.
    let sc_dlg2 = build_shortcuts_dialog(Rc::clone(&sc_map), cfg.clone(), &en);
    sc_dlg2.present(Some(&win.window));
    pump_glib_ms(80);
    let mut sc_widgets2 = Vec::new();
    collect_widgets(&sc_dlg2.child().unwrap(), &mut sc_widgets2);
    let start_rec_btn2 = sc_widgets2
        .iter()
        .find_map(|w| {
            let b = w.downcast_ref::<gtk4::Button>()?;
            (b.label().as_deref() == Some(expected_saved)).then(|| b.clone())
        })
        .expect("rebound Start Recording button");
    let save_btn2 = sc_widgets2
        .iter()
        .find_map(|w| {
            let b = w.downcast_ref::<gtk4::Button>()?;
            (b.label().as_deref() == Some("Save")).then(|| b.clone())
        })
        .expect("second Shortcuts dialog Save button");
    start_rec_btn2.emit_clicked();
    pump_glib_ms(30);
    assert_eq!(start_rec_btn2.label().as_deref(), Some("Press keys…"));
    assert!(are_global_shortcuts_suspended());
    save_btn2.emit_clicked();
    pump_glib_ms(80);
    assert!(!are_global_shortcuts_suspended());

    win.window.close();
    let _ = std::fs::remove_dir_all(&root);
}

fn check_wordmark_inline_language_selector_and_theme_locale_persist(app: &adw::Application) {
    use openscreen_app::settings_store::load_persisted_settings;
    use openscreen_linux::i18n::apply_gtk_locale_direction;
    use openscreen_linux::theme::{apply_adwaita_theme, ThemeMode};

    let root = std::env::temp_dir().join(format!(
        "openscreen_linux_ui_shell_persist_{}",
        next_unique_id("ui")
    ));
    let _ = std::fs::create_dir_all(&root);
    let doc = make_two_clip_transcribed_doc();

    // 1. First launch: inline Wayland-safe language menu expands inside wordmark_popover
    // (no nested DropDown), selects Persian ("fa"), and toggles Light theme.
    let win1 = OpenScreenAppWindow::build(app, Some(doc.clone()), root.clone());
    assert!(!win1.header.lang_list_revealer.reveals_child());
    assert_eq!(win1.header.lang_buttons.len(), 18);

    win1.header.lang_toggle_btn.emit_clicked();
    pump_glib_ms(40);
    assert!(
        win1.header.lang_list_revealer.reveals_child(),
        "clicking language row must reveal inline 18-locale list without nested DropDown"
    );

    let fa_btn = win1
        .header
        .lang_buttons
        .iter()
        .find(|(code, _, _)| *code == "fa")
        .map(|(_, _, btn)| btn.clone())
        .expect("Persian locale button present");
    fa_btn.emit_clicked();
    pump_glib_ms(60);
    assert!(!win1.header.lang_list_revealer.reveals_child());
    assert_eq!(win1.catalog.borrow().locale, "fa");
    assert_eq!(gtk4::Widget::default_direction(), gtk4::TextDirection::Rtl);

    win1.header.theme_btn.emit_clicked();
    pump_glib_ms(60);
    assert_eq!(win1.tokens.borrow().mode, ThemeMode::Light);

    let saved = load_persisted_settings(&root.join("config"));
    assert_eq!(saved.recording_prefs.ui_locale.as_deref(), Some("fa"));
    assert_eq!(saved.recording_prefs.ui_theme.as_deref(), Some("light"));
    win1.window.close();
    pump_glib_ms(60);

    // 2. Simulated relaunch on the same profile: both Persian (RTL + localized cold-boot
    // timeline Output badge) and Light theme must be restored automatically.
    let win2 = OpenScreenAppWindow::build(app, Some(doc), root.clone());
    assert_eq!(win2.catalog.borrow().locale, "fa");
    assert_eq!(win2.tokens.borrow().mode, ThemeMode::Light);
    assert_eq!(gtk4::Widget::default_direction(), gtk4::TextDirection::Rtl);
    assert_eq!(
        win2.timeline.clock_output_badge.text().as_str(),
        "خروجی",
        "cold-boot Output clock badge must be localized to Persian"
    );

    // Restore LTR English + Dark defaults so other tests in the process stay unaffected.
    let en = LocaleCatalog::load_default("en");
    apply_gtk_locale_direction(&en);
    let _ = apply_adwaita_theme(ThemeMode::Dark);
    win2.apply_locale(&en);
    win2.window.close();
    let _ = std::fs::remove_dir_all(&root);
}

fn check_standalone_about_and_update_windows_in_hud_mode(app: &adw::Application) {
    use std::cell::Cell;

    use openscreen_app::updater::InstallChannel;
    use openscreen_linux::desktop::HudWindowCommand;
    use openscreen_linux::widgets::header_bar::{
        build_standalone_about_window, build_standalone_update_check_window,
        present_standalone_about_window, present_standalone_diagnostics_saved_window,
        STANDALONE_ABOUT_WINDOW_NAME, STANDALONE_DIAGNOSTICS_WINDOW_NAME,
        STANDALONE_UPDATE_CHECK_WINDOW_NAME,
    };

    let en = LocaleCatalog::load_default("en");
    let fr = LocaleCatalog::load_default("fr");
    let hud = HudWindowWidget::new(app, &en, Rc::new(|| {}), Rc::new(|_| {}));
    // Keep HUD hidden (simulating hidden/minimized HUD mode with no Editor open).
    hud.window.set_visible(false);
    assert!(!hud.window.is_visible());

    // 1. Standalone About window builder properties & content parity.
    let diag_clicks = Rc::new(Cell::new(0usize));
    let diag_spy = Rc::clone(&diag_clicks);
    let about_win = build_standalone_about_window(
        app,
        &en,
        Some(Rc::new(move || diag_spy.set(diag_spy.get() + 1))),
    );
    assert_eq!(about_win.widget_name(), STANDALONE_ABOUT_WINDOW_NAME);
    assert!(about_win.application().is_some());
    assert_eq!(about_win.default_width(), 400);
    assert!(!about_win.is_resizable());
    assert!(about_win.has_css_class("openscreen-root"));
    assert!(
        about_win.transient_for().is_none(),
        "standalone About window must NOT be attached to the 54px HUD bar"
    );
    assert_eq!(
        about_win.title().as_deref(),
        Some(en.t_or("common.actions.about", "About OpenScreen").as_str())
    );

    let mut about_widgets = Vec::new();
    collect_widgets(&about_win, &mut about_widgets);
    let about_labels: Vec<String> = about_widgets
        .iter()
        .filter_map(|w| w.downcast_ref::<gtk4::Label>().map(|l| l.text().to_string()))
        .collect();
    let expected_ver = format!("v{}", env!("CARGO_PKG_VERSION"));
    assert!(about_labels.iter().any(|l| l == "OpenScreen"));
    assert!(about_labels.iter().any(|l| l == &expected_ver));
    assert!(about_labels.iter().any(|l| l == "MIT License"));

    about_win.present();
    pump_glib_ms(40);
    assert!(about_win.is_visible());
    assert!(
        !hud.window.is_visible(),
        "presenting standalone About window must never forcibly unhide a hidden HUD"
    );

    // Save Diagnostics button fires callback and closes the standalone About window.
    let diag_label = en.t_or("common.actions.saveDiagnostics", "Save Diagnostics");
    let diag_btn = about_widgets
        .iter()
        .find_map(|w| {
            let b = w.downcast_ref::<gtk4::Button>()?;
            (b.label().as_deref() == Some(diag_label.as_str())).then(|| b.clone())
        })
        .expect("standalone About window must contain Save Diagnostics button");
    diag_btn.emit_clicked();
    pump_glib_ms(40);
    assert_eq!(diag_clicks.get(), 1);
    assert!(!about_win.is_visible());
    assert!(!hud.window.is_visible());

    // `present_standalone_about_window` presents a single window, deduplicates a second call,
    // and closes cleanly on the Close button.
    let presented_about = present_standalone_about_window(app, &en, None);
    pump_glib_ms(40);
    assert!(presented_about.is_visible());
    let presented_again = present_standalone_about_window(app, &en, None);
    assert_eq!(presented_about, presented_again);
    let mut presented_widgets = Vec::new();
    collect_widgets(&presented_about, &mut presented_widgets);
    let close_label = en.t_or("common.actions.close", "Close");
    let close_btn = presented_widgets
        .iter()
        .find_map(|w| {
            let b = w.downcast_ref::<gtk4::Button>()?;
            (b.label().as_deref() == Some(close_label.as_str())).then(|| b.clone())
        })
        .expect("standalone About window must contain Close button");
    close_btn.emit_clicked();
    pump_glib_ms(40);
    assert!(!presented_about.is_visible());
    assert!(!hud.window.is_visible());

    // 2. Standalone Check-for-Updates window builder properties, localization & Close button.
    let upd_en = build_standalone_update_check_window(app, &en, InstallChannel::AppImage);
    assert_eq!(upd_en.widget_name(), STANDALONE_UPDATE_CHECK_WINDOW_NAME);
    assert!(upd_en.application().is_some());
    assert_eq!(upd_en.default_width(), 400);
    assert!(!upd_en.is_resizable());
    assert!(upd_en.has_css_class("openscreen-root"));
    assert!(upd_en.transient_for().is_none());
    assert_eq!(
        upd_en.title().as_deref(),
        Some(
            en.t_or("common.actions.checkForUpdates", "Check for Updates")
                .as_str()
        )
    );
    let mut upd_widgets = Vec::new();
    collect_widgets(&upd_en, &mut upd_widgets);
    let upd_labels: Vec<String> = upd_widgets
        .iter()
        .filter_map(|w| w.downcast_ref::<gtk4::Label>().map(|l| l.text().to_string()))
        .collect();
    assert!(upd_labels.iter().any(|l| l == "Checking for updates…"));
    upd_en.present();
    pump_glib_ms(40);
    assert!(upd_en.is_visible());
    assert!(
        !hud.window.is_visible(),
        "presenting standalone Check-for-Updates window must never unhide a hidden HUD"
    );
    let upd_close_btn = upd_widgets
        .iter()
        .find_map(|w| {
            let b = w.downcast_ref::<gtk4::Button>()?;
            (b.label().as_deref() == Some(close_label.as_str())).then(|| b.clone())
        })
        .expect("standalone Check-for-Updates window must contain Close button");
    upd_close_btn.emit_clicked();
    pump_glib_ms(40);
    assert!(!upd_en.is_visible());

    let upd_fr = build_standalone_update_check_window(app, &fr, InstallChannel::AppImage);
    let mut upd_fr_widgets = Vec::new();
    collect_widgets(&upd_fr, &mut upd_fr_widgets);
    let upd_fr_labels: Vec<String> = upd_fr_widgets
        .iter()
        .filter_map(|w| w.downcast_ref::<gtk4::Label>().map(|l| l.text().to_string()))
        .collect();
    assert!(upd_fr_labels
        .iter()
        .any(|l| l == "Recherche de mises à jour…"));
    upd_fr.present();
    pump_glib_ms(80);
    #[cfg(target_os = "linux")]
    if x11_send_keys_to_window(&upd_fr, &[(&[], "Escape")]) {
        pump_glib_ms(80);
        assert!(
            !upd_fr.is_visible(),
            "pressing Escape must close standalone Check-for-Updates window"
        );
    } else {
        upd_fr.close();
    }
    #[cfg(not(target_os = "linux"))]
    upd_fr.close();

    // Verify Escape closes standalone About window as well.
    let esc_about = build_standalone_about_window(app, &en, None);
    esc_about.present();
    pump_glib_ms(80);
    #[cfg(target_os = "linux")]
    if x11_send_keys_to_window(&esc_about, &[(&[], "Escape")]) {
        pump_glib_ms(80);
        assert!(
            !esc_about.is_visible(),
            "pressing Escape must close standalone About window"
        );
    } else {
        esc_about.close();
    }
    #[cfg(not(target_os = "linux"))]
    esc_about.close();
    assert!(!hud.window.is_visible());

    // 3. Standalone diagnostics-saved confirmation surfaces the ZIP path while keeping HUD hidden.
    let diag_zip = std::path::Path::new("/tmp/openscreen-diagnostics-test.zip");
    let diag_win = present_standalone_diagnostics_saved_window(app, &en, diag_zip);
    pump_glib_ms(40);
    assert_eq!(diag_win.widget_name(), STANDALONE_DIAGNOSTICS_WINDOW_NAME);
    assert!(diag_win.is_visible());
    assert!(
        !hud.window.is_visible(),
        "standalone diagnostics confirmation must keep a hidden HUD hidden"
    );
    let mut diag_widgets = Vec::new();
    collect_widgets(&diag_win, &mut diag_widgets);
    assert!(diag_widgets.iter().any(|w| {
        w.downcast_ref::<gtk4::Label>()
            .is_some_and(|l| l.text().contains("openscreen-diagnostics-test.zip"))
    }));
    diag_win.close();
    pump_glib_ms(40);

    // 4. `restore_wayland_safe` restores both hidden and minimized HUDs cleanly (`unminimize()` + present).
    hud.window.set_visible(false);
    hud.policy.borrow_mut().hud_visible = false;
    pump_glib_ms(40);
    assert!(!hud.window.is_visible());
    hud.restore_wayland_safe();
    pump_glib_ms(40);
    assert!(hud.policy.borrow().hud_visible);
    assert!(hud.window.is_visible());

    // When a window manager is active and reports `gdk::ToplevelState::MINIMIZED`, verify
    // `minimize()` actually enters the minimized state and `restore_wayland_safe()` clears it.
    let is_hud_minimized = || {
        hud.window
            .surface()
            .and_downcast::<gtk4::gdk::Toplevel>()
            .is_some_and(|t| t.state().contains(gtk4::gdk::ToplevelState::MINIMIZED))
    };
    assert_eq!(
        hud.policy.borrow_mut().hide_bar_for_user(true),
        HudWindowCommand::Minimize
    );
    hud.window.minimize();
    let mut observed_minimized = false;
    for _ in 0..8 {
        pump_glib_ms(25);
        if is_hud_minimized() {
            observed_minimized = true;
            break;
        }
    }
    assert!(!hud.policy.borrow().hud_visible);
    hud.restore_wayland_safe();
    if observed_minimized {
        let mut cleared_minimized = false;
        for _ in 0..12 {
            pump_glib_ms(25);
            if !is_hud_minimized() {
                cleared_minimized = true;
                break;
            }
        }
        assert!(
            cleared_minimized,
            "restore_wayland_safe must clear gdk::ToplevelState::MINIMIZED after minimize()"
        );
    } else {
        pump_glib_ms(40);
    }
    assert!(hud.policy.borrow().hud_visible);
    assert!(hud.window.is_visible());

    hud.close_without_prompt();
}

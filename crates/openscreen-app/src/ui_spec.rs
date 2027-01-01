//! Canonical Cross-Platform UI Specification (SSOT) for OpenScreen V3.
//!
//! Spec-Driven UI workflow:
//! 1. Every user-facing control across all 8 OpenScreen surfaces is declared here first
//!    with a stable canonical ID (e.g. `rec.add_to_project`, `topbar.update_btn`).
//! 2. `scripts/generate-ui-spec.mjs` exports `technical-documentation/ui-spec/ui-spec.json`
//!    and generates an interactive clickable HTML guideline (`index.html`) for fast UX review.
//! 3. Windows, macOS, and Linux CI parity tests call [`verify_platform_contract`] with the
//!    real control IDs wired in each native frontend:
//!    - Any required control missing from a platform (and not in [`KNOWN_PARITY_GAPS`]) fails CI.
//!    - Any entry in [`KNOWN_PARITY_GAPS`] that is now implemented fails CI (ratchet: remove it!).
//!    - Any unknown/undeclared control ID fails CI (update the SSOT first!).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiPlatform {
    Windows,
    Macos,
    Linux,
}

impl UiPlatform {
    pub const ALL: [UiPlatform; 3] = [UiPlatform::Windows, UiPlatform::Macos, UiPlatform::Linux];

    pub const fn as_str(self) -> &'static str {
        match self {
            UiPlatform::Windows => "windows",
            UiPlatform::Macos => "macos",
            UiPlatform::Linux => "linux",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformScope {
    /// Required on Windows, macOS, and Linux.
    All,
    /// Required on Windows and macOS (Linux uses the desktop portal / omits desktop icon toggle).
    WinAndMacos,
    /// macOS-specific surface or control (e.g. TCC Permissions window).
    MacosOnly,
    /// Linux-specific control (e.g. PipeWire OS-muted unmute prompt).
    LinuxOnly,
    /// Windows-specific control.
    WindowsOnly,
}

impl PlatformScope {
    pub const fn applies_to(self, platform: UiPlatform) -> bool {
        match self {
            PlatformScope::All => true,
            PlatformScope::WinAndMacos => matches!(platform, UiPlatform::Windows | UiPlatform::Macos),
            PlatformScope::MacosOnly => matches!(platform, UiPlatform::Macos),
            PlatformScope::LinuxOnly => matches!(platform, UiPlatform::Linux),
            PlatformScope::WindowsOnly => matches!(platform, UiPlatform::Windows),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlKind {
    Button,
    Toggle,
    Dropdown,
    Slider,
    Meter,
    TextInput,
    Canvas,
    Menu,
    Tab,
    Badge,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisibilityRule {
    Always,
    WhenIdle,
    WhenRecording,
    WhenEditMode,
    WhenUpdateReady,
    NotManagedChannel,
    WhenHasCamera,
    WhenHasCursor,
    WhenOnnxAvailable,
    WhenMicEnabled,
    WhenEditableCursorEnabled,
    WhenHasClips,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum GapPriority {
    P0,
    P1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiControlSpec {
    pub id: String,
    pub group: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub i18n_key: Option<String>,
    pub kind: ControlKind,
    pub scope: PlatformScope,
    pub visibility: Vec<VisibilityRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiSurfaceSpec {
    pub id: String,
    pub title: String,
    pub description: String,
    pub controls: Vec<UiControlSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownParityGap {
    pub control_id: String,
    pub platform: UiPlatform,
    pub priority: GapPriority,
    pub source_ref: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiSpecDocument {
    pub schema: u32,
    pub version: String,
    pub surfaces: Vec<UiSurfaceSpec>,
    pub known_gaps: Vec<KnownParityGap>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityVerificationReport {
    pub platform: UiPlatform,
    pub required_count: usize,
    pub implemented_count: usize,
    pub missing_untracked: Vec<String>,
    pub stale_known_gaps: Vec<String>,
    pub unknown_ids: Vec<String>,
    pub tracked_gaps: Vec<String>,
}

impl ParityVerificationReport {
    pub fn is_clean(&self) -> bool {
        self.missing_untracked.is_empty()
            && self.stale_known_gaps.is_empty()
            && self.unknown_ids.is_empty()
    }

    pub fn format_failure(&self) -> String {
        let mut lines = vec![format!(
            "UI spec parity contract failed for {} ({}/{} required controls wired):",
            self.platform.as_str(),
            self.implemented_count,
            self.required_count
        )];
        if !self.missing_untracked.is_empty() {
            lines.push(format!(
                "  Missing untracked controls (implement them or declare explicit debt): {}",
                self.missing_untracked.join(", ")
            ));
        }
        if !self.stale_known_gaps.is_empty() {
            lines.push(format!(
                "  Stale known_gaps (already implemented — remove from known_ui_parity_gaps!): {}",
                self.stale_known_gaps.join(", ")
            ));
        }
        if !self.unknown_ids.is_empty() {
            lines.push(format!(
                "  Unknown control IDs (declare in ui_spec.rs SSOT first!): {}",
                self.unknown_ids.join(", ")
            ));
        }
        lines.join("\n")
    }
}

#[allow(clippy::too_many_arguments)]
fn ctrl(
    id: &str,
    group: &str,
    label: &str,
    i18n_key: Option<&str>,
    kind: ControlKind,
    scope: PlatformScope,
    visibility: &[VisibilityRule],
    options: &[&str],
    notes: Option<&str>,
) -> UiControlSpec {
    UiControlSpec {
        id: id.to_string(),
        group: group.to_string(),
        label: label.to_string(),
        i18n_key: i18n_key.map(str::to_string),
        kind,
        scope,
        visibility: visibility.to_vec(),
        options: options.iter().map(|s| (*s).to_string()).collect(),
        notes: notes.map(str::to_string),
    }
}

#[cfg(test)]
fn gap(
    control_id: &str,
    platform: UiPlatform,
    priority: GapPriority,
    source_ref: &str,
    reason: &str,
) -> KnownParityGap {
    KnownParityGap {
        control_id: control_id.to_string(),
        platform,
        priority,
        source_ref: source_ref.to_string(),
        reason: reason.to_string(),
    }
}

/// Canonical SSOT of all 8 OpenScreen UI surfaces and controls.
pub fn canonical_ui_spec() -> UiSpecDocument {
    use ControlKind::*;
    use PlatformScope::*;
    use VisibilityRule::*;

    let surfaces = vec![
        // 1. Floating Recording HUD
        UiSurfaceSpec {
            id: "hud".into(),
            title: "Floating Recording HUD".into(),
            description: "Always-on-top recording pill, device settings popover, floating camera bubble, and speaker notes / teleprompter window.".into(),
            controls: vec![
                ctrl("hud.drag_handle", "Bar", "Drag handle", None, Button, All, &[Always], &[], None),
                ctrl("hud.orient_toggle", "Bar", "Horizontal / Vertical toggle", None, Toggle, All, &[Always], &["Horizontal", "Vertical"], None),
                ctrl("hud.source_picker", "Bar", "Screen / Window source", Some("hud.screen"), Button, WinAndMacos, &[Always], &[], Some("Linux delegates selection to XDG ScreenCast portal")),
                ctrl("hud.sys_audio_toggle", "Bar", "System audio", Some("hud.systemAudio"), Toggle, All, &[Always], &[], None),
                ctrl("hud.mic_toggle", "Bar", "Microphone", Some("hud.microphone"), Toggle, All, &[Always], &[], None),
                ctrl("hud.cam_toggle", "Bar", "Camera", Some("hud.camera"), Toggle, All, &[Always], &[], None),
                ctrl("hud.cam_preview_eye", "Bar", "Camera preview eye", Some("hud.toggleCameraPreview"), Toggle, All, &[WhenHasCamera], &[], Some("Must use eye / eye-off icon, never video-off")),
                ctrl("hud.device_settings_btn", "Bar", "Device settings", Some("hud.deviceSettings"), Button, All, &[Always], &[], None),
                ctrl("hud.cursor_mode_toggle", "Bar", "Editable / System cursor", Some("hud.editableCursor"), Toggle, All, &[Always], &["Editable", "System"], None),
                ctrl("hud.record_btn", "Bar", "Record", Some("hud.record"), Button, All, &[WhenIdle], &[], None),
                ctrl("hud.stop_btn", "Bar", "Stop recording", Some("hud.stop"), Button, All, &[WhenRecording], &[], None),
                ctrl("hud.pause_btn", "Bar", "Pause / Resume", Some("hud.pause"), Button, All, &[WhenRecording], &[], None),
                ctrl("hud.restart_btn", "Bar", "Restart take", Some("hud.restart"), Button, All, &[WhenRecording], &[], Some("Pauses the take and asks before deleting it; No is the default")),
                ctrl("hud.cancel_btn", "Bar", "Cancel take", Some("hud.cancel"), Button, All, &[WhenRecording], &[], None),
                ctrl("hud.marker_btn", "Bar", "Add timeline marker", Some("launch.tooltips.addTimelineMarker"), Button, All, &[WhenRecording], &[], Some("PR #1575 mid-recording flag button with count badge")),
                ctrl("hud.studio_btn", "Bar", "Open Studio", Some("hud.openStudio"), Button, All, &[WhenIdle], &[], None),
                ctrl("hud.notes_btn", "Bar", "Speaker notes", Some("hud.notes"), Button, All, &[Always], &[], None),
                ctrl("hud.update_btn", "Bar", "Update available pill", None, Button, All, &[WhenIdle, WhenUpdateReady, NotManagedChannel], &[], Some("Inline before Language; never installs on quit")),
                ctrl("hud.lang_menu", "Bar", "Language selector", None, Menu, All, &[Always], &["18 locales"], None),
                ctrl("hud.hide_btn", "Bar", "Hide recording bar", Some("hud.hide"), Button, All, &[Always], &[], None),
                ctrl("hud.quit_btn", "Bar", "Quit OpenScreen", Some("hud.quit"), Button, All, &[Always], &[], None),
                // Device Settings Popover
                ctrl("hud.dev.mic_select", "Device Settings", "Microphone device", None, Dropdown, All, &[Always], &[], None),
                ctrl("hud.dev.mic_vu_meter", "Device Settings", "12-segment mic VU meter", None, Meter, All, &[WhenMicEnabled], &[], None),
                ctrl("hud.dev.mic_unmute_warn", "Device Settings", "OS-muted mic warning & Unmute", None, Button, LinuxOnly, &[WhenMicEnabled], &[], None),
                ctrl("hud.dev.cam_select", "Device Settings", "Camera device", None, Dropdown, All, &[Always], &[], None),
                ctrl("hud.dev.cam_quality", "Device Settings", "Camera quality", None, Dropdown, All, &[Always], &["1080p", "1440p", "4K"], None),
                ctrl("hud.dev.countdown_toggle", "Device Settings", "3s Countdown", Some("editor.rec.countdown"), Toggle, All, &[Always], &[], None),
                ctrl("hud.dev.auto_zoom_toggle", "Device Settings", "Auto-zoom on clicks", None, Toggle, All, &[WhenEditableCursorEnabled], &[], None),
                ctrl("hud.dev.keystrokes_toggle", "Device Settings", "Show keystrokes", Some("editor.rec.keystrokeOverlay"), Toggle, All, &[Always], &[], Some("PR #1633 opt-in sanitized shortcut keystroke capture (off by default)")),
                ctrl("hud.device.echo_cancellation", "Device Settings", "Speaker echo cancellation", Some("settings.audio.echoCancellation"), Toggle, All, &[WhenMicEnabled], &[], Some("Pre-enables pure-Rust AEC3 and captures silent system loopback reference when Mic is ON and System audio is OFF")),
                ctrl("hud.dev.check_updates_btn", "Device Settings", "Check for updates", None, Button, All, &[WhenIdle, NotManagedChannel], &[], None),
                // Camera Bubble & Notes
                ctrl("hud.cam_bubble.controls", "Camera Bubble", "Floating camera hover controls (resize/close/drag)", None, Button, All, &[WhenHasCamera], &[], None),
                ctrl("notes.toolbar", "Speaker Notes", "Rich-text formatting & teleprompter toolbar", None, Button, All, &[Always], &["Bold", "Italic", "Play/Pause", "Speed", "Font", "Mirror"], None),
                ctrl("notes.teleprompter_scroll", "Speaker Notes", "Auto-scrolling teleprompter viewport", None, Canvas, All, &[Always], &[], None),
            ],
        },
        // 2. Editor Top Bar & Wordmark Menu
        UiSurfaceSpec {
            id: "topbar".into(),
            title: "Editor Top Bar & Menus".into(),
            description: "Primary studio header, wordmark application menu, mode switcher, history, style presets popover, update button, and export trigger.".into(),
            controls: vec![
                ctrl("topbar.chat_toggle", "Left", "Toggle AI Chat sidebar", None, Toggle, All, &[WhenEditMode], &[], Some("Hidden outside Edit mode")),
                ctrl("topbar.brand_menu", "Left", "OpenScreen wordmark menu", None, Menu, All, &[Always], &[], None),
                ctrl("menu.new_project", "Wordmark Menu", "New project", None, Button, All, &[Always], &[], None),
                ctrl("menu.open_project", "Wordmark Menu", "Open project", None, Button, All, &[Always], &[], None),
                ctrl("menu.save_project", "Wordmark Menu", "Save project", None, Button, All, &[Always], &[], None),
                ctrl("menu.manage_recordings", "Wordmark Menu", "Manage recordings", None, Button, All, &[Always], &[], None),
                ctrl("menu.shortcuts", "Wordmark Menu", "Keyboard shortcuts", None, Button, All, &[Always], &[], None),
                ctrl("menu.ai_settings", "Wordmark Menu", "Settings…", None, Button, All, &[Always], &[], Some("Opens unified Settings dialog (Ctrl+, / Cmd+,); retains canonical ID menu.ai_settings")),
                ctrl("menu.theme_toggle", "Wordmark Menu", "Dark / Light theme", None, Toggle, All, &[Always], &["Dark", "Light"], None),
                ctrl("menu.lang_submenu", "Wordmark Menu", "Language submenu", None, Menu, All, &[Always], &["18 locales"], None),
                ctrl("menu.permissions", "Wordmark Menu", "Permissions…", None, Button, MacosOnly, &[Always], &[], None),
                ctrl("menu.check_updates", "Wordmark Menu", "Check for Updates", None, Button, All, &[WhenIdle, NotManagedChannel], &[], Some("Must be hidden on Store/Flatpak/Snap/Nix and while recording")),
                ctrl("menu.about", "Wordmark Menu", "About OpenScreen", None, Button, All, &[Always], &[], None),
                ctrl("menu.save_diagnostics", "Wordmark Menu", "Save Diagnostics", None, Button, All, &[Always], &[], None),
                ctrl("menu.quit", "Wordmark Menu", "Quit", None, Button, All, &[Always], &[], None),
                ctrl("topbar.project_title", "Center", "Editable project title", None, TextInput, All, &[Always], &[], None),
                ctrl("topbar.mode_switcher", "Center", "Mode tabs", None, Tab, All, &[Always], &["Media", "Edit", "Record"], None),
                ctrl("topbar.undo", "Right", "Undo", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("topbar.redo", "Right", "Redo", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("topbar.presets_menu", "Right", "Style Presets popover", None, Menu, All, &[WhenEditMode], &[], None),
                ctrl("presets.crud_full", "Presets Popover", "Create, Apply, Update current, Rename, Set/Clear default, Delete confirm", None, Menu, All, &[WhenEditMode], &[], None),
                ctrl("topbar.settings", "Right", "Settings gear button (Ctrl+, / Cmd+,)", None, Button, All, &[Always], &[], Some("Opens unified Settings modal directly; paired with Settings… top wordmark menu item and Ctrl+, / Cmd+, shortcut")),
                ctrl("topbar.update_btn", "Right", "Update to vX.Y.Z pill", None, Button, All, &[WhenIdle, WhenUpdateReady, NotManagedChannel], &[], Some("Placed between Presets and Export; never installs on quit")),
                ctrl("topbar.export_btn", "Right", "Export video", Some("editor.export"), Button, All, &[Always], &[], Some("Disabled when timeline has 0 clips")),
            ],
        },
        // 3. Media Tab
        UiSurfaceSpec {
            id: "media".into(),
            title: "Media Library Tab".into(),
            description: "Project & library recordings browser with search, import, drag/add to timeline, and source transcript detail drawer.".into(),
            controls: vec![
                ctrl("media.search_input", "Toolbar", "Search media", None, TextInput, All, &[Always], &[], None),
                ctrl("media.import_btn", "Toolbar", "Import media", None, Button, All, &[Always], &[], None),
                ctrl("media.record_cta", "Toolbar", "New recording CTA", None, Button, All, &[Always], &[], None),
                ctrl("media.card_grid", "Library", "Video media cards (filter audio-only)", None, List, All, &[Always], &[], None),
                ctrl("media.card_add", "Library", "Click/Add card to timeline", None, Button, All, &[Always], &[], None),
                ctrl("media.card_context_menu", "Library", "Media card right-click menu (Reveal in folder, Copy file path, Save raw copy)", Some("editor.contextMenu.saveRawCopy"), Menu, All, &[Always], &["Show in Folder", "Copy File Path", "Save Raw Copy"], None),
                ctrl("media.empty_state", "Library", "Empty state", None, Badge, All, &[Always], &[], None),
                ctrl("media.drawer.detail", "Detail Drawer", "Source detail drawer (Reveal, Delete, Add)", None, Button, All, &[Always], &[], None),
                ctrl("media.drawer.vocab_and_regen", "Detail Drawer", "Names & terms vocabulary + Regenerate transcript", None, TextInput, All, &[Always], &[], None),
                ctrl("media.drawer.transcript_preview", "Detail Drawer", "Read-only source transcript preview", None, Canvas, All, &[Always], &[], None),
            ],
        },
        // 4. Record Tab
        UiSurfaceSpec {
            id: "record".into(),
            title: "Record Workspace Tab".into(),
            description: "Unified in-studio recording setup: 16:9 live camera preview, source picker / portal handoff, audio/mic VU equalizer, camera, cursor, folder, and append mode.".into(),
            controls: vec![
                ctrl("rec.preview_canvas", "Preview", "16:9 live camera / screen preview", None, Canvas, All, &[Always], &[], None),
                ctrl("rec.preview_mic_vu_pill", "Preview", "Frosted mic VU overlay pill on preview", None, Meter, All, &[WhenMicEnabled], &[], None),
                ctrl("rec.source_select", "Settings", "Screen / Window source picker", None, Dropdown, WinAndMacos, &[Always], &[], None),
                ctrl("rec.source_portal_hint", "Settings", "Wayland ScreenCast portal hint", Some("editor.rec.systemPicker"), Badge, LinuxOnly, &[Always], &[], None),
                ctrl("rec.sys_audio_toggle", "Settings", "System audio", None, Toggle, All, &[Always], &[], None),
                ctrl("rec.mic_toggle", "Settings", "Microphone toggle", None, Toggle, All, &[Always], &[], None),
                ctrl("rec.mic_device_select", "Settings", "Microphone device selector", None, Dropdown, All, &[WhenMicEnabled], &[], None),
                ctrl("rec.mic_vu_meter", "Settings", "Live 12-segment microphone equalizer", None, Meter, All, &[WhenMicEnabled], &[], None),
                ctrl("rec.mic_unmute_warn", "Settings", "OS-muted mic warning & Unmute", None, Button, LinuxOnly, &[WhenMicEnabled], &[], None),
                ctrl("rec.cam_toggle", "Settings", "Camera toggle", None, Toggle, All, &[Always], &[], None),
                ctrl("rec.cam_device_select", "Settings", "Camera device selector", None, Dropdown, All, &[WhenHasCamera], &[], None),
                ctrl("rec.editable_cursor_toggle", "Settings", "Editable cursor", None, Toggle, All, &[Always], &[], None),
                ctrl("rec.auto_zoom_toggle", "Settings", "Auto-zoom on clicks (wired to capture)", None, Toggle, All, &[WhenEditableCursorEnabled], &[], None),
                ctrl("rec.hide_desktop_icons_toggle", "Settings", "Hide desktop icons (wired to capture)", None, Toggle, WinAndMacos, &[Always], &[], None),
                ctrl("rec.countdown_toggle", "Settings", "3s Countdown", Some("editor.rec.countdown"), Toggle, All, &[Always], &[], None),
                ctrl("rec.keystrokes_toggle", "Settings", "Show keystrokes", Some("editor.rec.keystrokeOverlay"), Toggle, All, &[Always], &[], Some("PR #1633 opt-in sanitized shortcut keystroke capture (off by default)")),
                ctrl("rec.folder_picker", "Settings", "Recordings folder picker", None, Button, All, &[Always], &[], None),
                ctrl("rec.folder_reset", "Settings", "Reset recordings folder", Some("editor.rec.resetRecordingsFolder"), Button, All, &[Always], &[], None),
                ctrl("rec.add_to_project_toggle", "Settings", "Add to current project (T-001)", None, Toggle, All, &[Always], &[], None),
                ctrl("rec.start_btn", "Footer", "Start recording (immediate capture / portal)", None, Button, All, &[Always], &[], None),
                ctrl("rec.cancel_btn", "Footer", "Cancel back to Edit", None, Button, All, &[Always], &[], None),
            ],
        },
        // 5. Editor Stage & Timeline
        UiSurfaceSpec {
            id: "timeline".into(),
            title: "Editor Stage & Timeline".into(),
            description: "GPU preview canvas, playback transport, multi-lane timeline (clips, layout, zoom, trim, speed, annotations, audio), and zoomable navigator bar.".into(),
            controls: vec![
                ctrl("stage.canvas", "Stage", "Live GPU composited preview canvas", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("stage.empty_state", "Stage", "Empty project CTA (New recording / Import / Open)", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("stage.play_pause", "Transport", "Play / Pause & timecode", None, Button, All, &[WhenEditMode, WhenHasClips], &[], None),
                ctrl("tl.transport_clock_toggle", "Transport", "Clickable timeline timecode (Timeline / Output duration)", Some("editor.transport.output"), Toggle, All, &[WhenEditMode, WhenHasClips], &["Timeline", "Output"], Some("Clicking the timeline header timecode toggles between raw timeline time and real exported duration")),
                ctrl("tl.auto_enhance_menu", "Toolbar", "Auto-enhance popover (Auto-zooms + Smart cuts)", None, Menu, All, &[WhenEditMode], &[], None),
                ctrl("tl.auto_enhance.cut_audio_silences", "Toolbar", "Cut silences (from audio) in Auto-enhance", Some("timeline.toolbar.cutSilences"), Button, All, &[WhenEditMode, WhenHasClips], &[], Some("Pure-Rust RMS silence detection without requiring Whisper transcript; 1 atomic Undo step")),
                ctrl("tl.add_trim", "Toolbar", "Add trim range (scissors)", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.add_annotation", "Toolbar", "Add annotation", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.import_audio", "Toolbar", "Import audio file", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.add_speed", "Toolbar", "Add speed range", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.add_zoom", "Toolbar", "Add zoom range", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.auto_focus_all", "Toolbar", "Auto-focus all zoom regions", None, Toggle, All, &[WhenEditMode], &[], None),
                ctrl("tl.change_layout_menu", "Toolbar", "Change layout popover", None, Menu, All, &[WhenEditMode], &[], None),
                ctrl("tl.split_clip", "Toolbar", "Split clip at playhead", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.clear_timeline", "Toolbar", "Clear timeline (eraser)", None, Button, All, &[WhenEditMode, WhenHasClips], &[], None),
                ctrl("tl.lane.clips", "Tracks", "Clips & waveform lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.clip_context_menu", "Tracks", "Clip grip strip right-click menu (Reveal, Copy path, Save raw copy)", Some("editor.contextMenu.saveRawCopy"), Menu, All, &[WhenEditMode, WhenHasClips], &["Show in Folder", "Copy File Path", "Save Raw Copy"], Some("Triggered ONLY from the clip header/grip strip; never overrides J5 volume curve right-click")),
                ctrl("tl.lane.layout", "Tracks", "Camera layout lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.zoom", "Tracks", "Zoom lane (resizable edges + trails)", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.trim", "Tracks", "Trim / Cut lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.speed", "Tracks", "Speed lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.annotations", "Tracks", "Annotations lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.audio", "Tracks", "Audio / Voiceover lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.markers", "Tracks", "Timeline ruler markers (click to seek, edit/delete with Undo)", None, Canvas, All, &[WhenEditMode], &[], Some("PR #1575 mid-recording flags rendered on timeline ruler")),
                ctrl("tl.zoom_and_navigator", "Navigation", "Interactive timeline zoom & navigator bar", None, Slider, All, &[WhenEditMode], &[], None),
            ],
        },
        // 6. Inspector, Transcript/Captions & AI Chat
        UiSurfaceSpec {
            id: "inspector".into(),
            title: "Inspector, Transcript/Captions & AI Chat".into(),
            description: "5-tab right rail + Edit Clip action, Effects, Camera/ONNX/Crop, Audio, Cursor, Continuous Transcript + Captions subpane, Selection panes, and AI Chat sidebar.".into(),
            controls: vec![
                ctrl("rail.tabs_canonical", "Right Rail", "5 inspector tabs (Effects, Layout, Audio, Cursor, Transcript) + Edit Clip", None, Tab, All, &[WhenEditMode], &["Effects", "Layout", "Audio", "Cursor", "Transcript", "Edit Clip"], None),
                ctrl("fx.background", "Effects", "Background tabs (Image / Gradient / Color) + Motion + Blur", None, Tab, All, &[WhenEditMode], &["Image", "Gradient", "Color"], None),
                ctrl("fx.format_and_fill", "Effects", "Aspect ratio (Original/16:9/9:16/1:1/4:3) + Recording fill (Fit/Fill)", None, Dropdown, All, &[WhenEditMode], &["Original", "16:9", "9:16", "1:1", "4:3"], None),
                ctrl("fx.frame_and_polish", "Effects", "Frame style/theme + Shadow + Padding + Roundness + Motion blur", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("fx.color_lut", "Effects", "Color grade (LUT): 8 built-in presets, Import .cube…, Intensity slider (0–100%), Reset", Some("settings.effects.colorGrade"), Dropdown, All, &[WhenEditMode], &["None", "Crisp Studio", "Cinematic Warm", "Teal & Orange", "Moody Film", "Film 2383", "Classic Chrome", "Clean B&W", "Custom .cube"], Some("Issue #1869 GPU-accelerated 3D LUT color grading on footage layers with 100% Preview==Export parity")),
                ctrl("lay.presets_and_transform", "Camera / Layout", "8 layout tiles (4 positioned PiP corners + Side by side, Top / bottom, Camera only, Screen only), Mirror, Shrink on zoom, Shadow, Shape (Square/Original) + Roundness, 9-grid, Size", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("lay.pip_positioned_presets", "Camera / Layout", "Positioned PiP layout tiles (Bottom-right, Bottom-left, Top-left, Top-right) on equal footing with DualFrame, VerticalStack, CameraOnly & NoWebcam in Layout Inspector, Timeline Change Layout popover & Selected Layout segment pane", Some("settings.layout.preset"), List, All, &[WhenEditMode], &["PiP Bottom-Right", "PiP Bottom-Left", "PiP Top-Left", "PiP Top-Right", "Side by side", "Top / bottom", "Camera only", "Screen only"], Some("Issue #1627 — PiP is chosen together with its corner position as a first-class layout tile")),
                ctrl("lay.onnx_bg_mode", "Camera / Layout", "Webcam background mode (Original / Cutout / Blur / Custom)", None, Tab, All, &[WhenEditMode, WhenOnnxAvailable], &["Original", "Cutout", "Blur", "Custom"], None),
                ctrl("lay.bg_keying_method", "Camera / Layout", "Background keying toggle (AI / Green screen) + key color & sensitivity", Some("settings.layout.keyingMethod"), Toggle, All, &[WhenEditMode, WhenHasCamera], &["AI", "Green screen"], Some("Lives strictly inside the existing Camera Background section without duplicating Cutout/Blur/Custom")),
                ctrl("lay.framing_crop_interactive", "Camera / Layout", "Interactive webcam crop framing box + Reset", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("aud.controls", "Audio", "Volume and mute of each sound of the selected clip", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("insp.audio.echo_cancellation", "Audio", "Speaker echo cancellation", Some("settings.audio.echoCancellation"), Toggle, All, &[WhenEditMode], &[], Some("Pure-Rust WebRTC AEC3 on separated 48 kHz stems; shows subtle hint when clip has no system-audio reference")),
                ctrl("aud.mix_to_mono", "Audio", "Mix stereo to mono (downmix L+R to balanced mono before Voice Enhance & limiter)", Some("settings.audio.mixToMono"), Toggle, All, &[WhenEditMode], &[], Some("Issue #1868: fixes single-channel R-only or L-only XLR/interface microphone captures identically in live preview and export")),
                ctrl("aud.loudness_preset", "Audio", "Loudness normalization preset (Off / Broadcast -23 / Podcast -16 / YouTube -14 / Loud -12 LUFS)", Some("settings.audio.loudnessPreset"), Dropdown, All, &[WhenEditMode], &["Off", "Broadcast (−23 LUFS)", "Podcast (−16 LUFS)", "YouTube (−14 LUFS)", "Loud (−12 LUFS)"], Some("Issue #1853 / PR #1860: defaults to Podcast (-16 LUFS) for 100% backward compatibility; applies identically across preview, waveforms, Style Presets, and export")),
                ctrl("cur.controls", "Cursor", "Show, Auto-hide, Style grid (incl. Touch), Size, Smoothing, Motion blur, Click bounce, Impact", None, Slider, All, &[WhenEditMode, WhenHasCursor], &[], None),
                ctrl("cur.touch_trail", "Cursor", "Touch cursor drag trail toggle", Some("settings.cursor.touchTrail"), Toggle, All, &[WhenEditMode, WhenHasCursor], &[], Some("Replaces 3D toggle when Touch cursor style is active")),
                ctrl("cur.click_sound", "Cursor", "Click sound toggle + volume gain", None, Toggle, All, &[WhenEditMode, WhenHasCursor], &[], None),
                ctrl("cur.types_override", "Cursor", "Per-cursor-type override grid", None, List, All, &[WhenEditMode, WhenHasCursor], &[], None),
                ctrl("cur.keystrokes", "Cursor", "Keystroke overlay toggle + Position / Size / Theme (SSOT compositor)", None, Toggle, All, &[WhenEditMode], &[], Some("PR #1633 non-destructive Preview==Export keystroke badge settings")),
                ctrl("sel.zoom_full", "Selection", "Zoom selection: depth presets, custom scale, focus mode, interactive 3D tilt, per-zoom hide cursor, delete", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("sel.audio_full", "Selection", "Audio selection: gain, fade in/out, mute, loop, reset, delete", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("tr.continuous_editor", "Transcript", "Unified continuous prose transcript + inline generative insert/cut/restore", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tr.remove_all_silences", "Transcript", "1-click Remove all silences button", Some("settings.transcript.removeAllSilences"), Button, All, &[WhenEditMode], &[], Some("Cuts all remaining [silence] pills atomically in 1 Undo step")),
                ctrl("cap.style_and_position", "Captions", "Enable, style presets, 6-anchor position, V/H insets, font/size/bold/color/plate, min/max words", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("cap.translate_and_export", "Captions", "Real caption translation + Export SRT / VTT", None, Button, All, &[WhenEditMode], &["SRT", "VTT"], None),
                ctrl("chat.composer_and_controls", "AI Chat", "ACP Chat composer, Stop (session/cancel), Copy, Rewind, Undo AI, Switch harness, History delete", None, TextInput, All, &[WhenEditMode], &[], None),
                ctrl("chat.acp_wizard", "AI Chat", "ACP Harness Setup Wizard (OpenCode + fal.ai toggle + opt-in managed install, Claude Code, Codex, Antigravity, DeepSeek, Custom + ACP Registry, Ready/MissingAdapter/NotInstalled/Sandbox badges)", None, List, All, &[WhenEditMode], &[], None),
                ctrl("chat.acp_permission_card", "AI Chat", "Interactive ACP PermissionRequest card (Allow / Deny, visually distinguishing OpenScreen MCP vs paid fal.ai vs external local action)", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("chat.acp_auth_remediation", "AI Chat", "ACP AuthRequired / quota remediation banner (official login command + 1-click Switch to OpenCode + fal.ai + Wizard)", None, Badge, All, &[WhenEditMode], &[], None),
                ctrl("chat.acp_model_mode", "AI Chat", "ACP active harness pill, model selector & mode selector (when advertised by agent)", None, Dropdown, All, &[WhenEditMode], &[], None),
            ],
        },
        // 7. Modals & Secondary Windows
        UiSurfaceSpec {
            id: "modals".into(),
            title: "Modals & Secondary Windows".into(),
            description: "Export & Share dialog, Settings (6 tabs), Edit Clip, Manage Recordings, Shortcuts, Project dialogs, Permissions (macOS), About & Update.".into(),
            controls: vec![
                ctrl("dlg.export.mp4_options", "Export", "MP4 quality (720p/1080p/Source) + FPS (24/30/60)", None, Dropdown, All, &[Always], &["720p", "1080p", "Source"], None),
                ctrl("dlg.export.gif_options", "Export", "GIF size + canonical FPS (15/20/25/30) + Loop", None, Dropdown, All, &[Always], &["15", "20", "25", "30"], Some("Must use identical 15/20/25/30 FPS on all 3 OSes")),
                ctrl("dlg.export.made_with_credit", "Export", "Optional 'Made with OpenScreen' credit toggle", Some("editor.exportDialog.madeWithCredit"), Toggle, All, &[Always], &[], Some("Opt-in (OFF by default); appends 3s end-credit via SSOT compositor without modifying saved project")),
                ctrl("dlg.export.post_actions", "Export", "Post-export Reveal in folder, Copy file path + Open file", None, Button, All, &[Always], &[], None),
                ctrl("dlg.export.copy_video", "Export", "Copy video to OS clipboard (Ctrl+V / Cmd+V)", None, Button, All, &[Always], &[], Some("Universal OS file-list clipboard copy replacing Share on X; pastes directly into Slack, Discord, Mail, Finder/Explorer")),
                ctrl("dlg.export.share_destinations", "Export", "Direct Export & Share footer buttons (Copy, Google Drive, feature-gated YouTube Unlisted) + unified floating progress/result overlay + ExportRenderFingerprint smart-cache", None, Button, All, &[Always], &["Copy", "Google Drive", "YouTube (Unlisted)", "Export MP4/GIF"], Some("Zero-server sharing destinations reusing cached renders when ExportRenderFingerprint matches; YouTube button hidden whenever !is_youtube_share_enabled() || is_gif")),
                ctrl("dlg.settings.mcp", "Settings", "MCP tab: Enable, Allow edits, Port+Apply, Reveal/Copy/Regen token, Copy Claude/Codex", None, TextInput, All, &[Always], &[], None),
                ctrl("dlg.settings.acp_harness", "Settings", "ACP Harness tab: 6 harnesses (OpenCode + fal.ai toggle + managed install, Claude Code, Codex, Antigravity, DeepSeek, Custom + Registry), Check again, Connect/Disconnect, Allow OpenScreen edits", None, List, All, &[Always], &[], None),
                ctrl("dlg.settings.stt", "Settings", "Transcription tab: Auto-transcribe, Whisper model list (Download/Activate/Delete), Language, Vocabulary", None, List, All, &[Always], &[], None),
                ctrl("dlg.settings.voice", "Settings", "Voice, Lip-Sync & Translation tab: 10s inline video/voice reference capture, fal.ai key (Save/Clear, shared with OpenCode & caption translation), Voice model, Video model, Resolution (480p/720p/1080p), Sync mode, Reset clone", None, Dropdown, All, &[Always], &["480p", "720p", "1080p"], None),
                ctrl("dlg.settings.hotkeys", "Settings", "Hotkeys / Shortcuts tab: Start, Pause/Resume, Stop, Add Marker, Toggle HUD + conflict detection & Reset to Defaults", None, List, All, &[Always], &[], Some("PR #1809 unified global recording hotkeys settings section")),
                ctrl("dlg.settings.sharing", "Settings", "Sharing tab: linked services (Google Drive / YouTube), OS credential vault note, Unlink & revoke, Google security permissions link", None, List, All, &[Always], &[], Some("Manages isolated OS SecretStore credentials with local purge and best-effort remote POST /revoke")),
                ctrl("dlg.edit_clip.full", "Edit Clip", "Edit Clip: preview + Play/Pause, dual In/Out trim, aspect ratios, rotation, editable X/Y/W/H, multi-clip switcher", None, Canvas, All, &[Always], &[], None),
                ctrl("dlg.recordings.full", "Manage Recordings", "Folder change/open/refresh, Select unused/all, delete confirm", None, List, All, &[Always], &[], None),
                ctrl("dlg.shortcuts.full", "Shortcuts", "Draft Cancel/Save, conflict Swap banner, per-row Reset, Fixed shortcuts list", None, List, All, &[Always], &[], None),
                ctrl("dlg.projects.full", "Project Dialogs", "Open Project (search/delete), New Project, Unsaved Changes confirmation", None, List, All, &[Always], &[], None),
                ctrl("dlg.permissions", "Permissions", "macOS TCC permissions (Screen/System Audio, Accessibility, Microphone, Camera)", None, List, MacosOnly, &[Always], &[], None),
                ctrl("dlg.about_and_update", "About & Update", "About dialog + click-only Update confirmation modal", None, Button, All, &[Always], &[], None),
            ],
        },
        // 8. System Tray / Menu Bar
        UiSurfaceSpec {
            id: "tray".into(),
            title: "System Tray / Menu Bar".into(),
            description: "OS notification tray / status bar menu when idle and while recording.".into(),
            controls: vec![
                ctrl("tray.stop_recording", "Recording Menu", "Stop Recording", None, Button, All, &[WhenRecording], &[], None),
                ctrl("tray.open", "Idle Menu", "Open OpenScreen", None, Button, All, &[WhenIdle], &[], None),
                ctrl("tray.recordings_folder", "Idle Menu", "Open Recordings Folder & Reveal Latest Recording", Some("common.actions.openRecordingsFolder"), Button, All, &[WhenIdle], &[], None),
                ctrl("tray.update_now", "Idle Menu", "Update to vX.Y.Z", None, Button, All, &[WhenIdle, WhenUpdateReady, NotManagedChannel], &[], None),
                ctrl("tray.check_updates", "Idle Menu", "Check for Updates", None, Button, All, &[WhenIdle, NotManagedChannel], &[], None),
                ctrl("tray.permissions", "Idle Menu", "Permissions…", None, Button, MacosOnly, &[WhenIdle], &[], None),
                ctrl("tray.about", "Idle Menu", "About OpenScreen", None, Button, All, &[WhenIdle], &[], None),
                ctrl("tray.save_diagnostics", "Idle Menu", "Save Diagnostics", None, Button, All, &[WhenIdle], &[], None),
                ctrl("tray.quit", "Idle Menu", "Quit", None, Button, All, &[WhenIdle], &[], None),
            ],
        },
    ];

    UiSpecDocument {
        schema: 1,
        version: crate::settings_store::APP_VERSION.to_string(),
        surfaces,
        known_gaps: known_ui_parity_gaps(),
    }
}

/// Explicit ratchet ledger of currently known cross-platform parity gaps.
///
/// All 3 native platforms (Windows, macOS, Linux) are converged at 100% parity
/// (`0 P0`, `0 P1`).
///
/// Rules enforced by CI:
/// - New features MUST NOT be added here; implement them on all required platforms.
/// - Any gap tracked here fails CI as stale the moment it is implemented.
pub fn known_ui_parity_gaps() -> Vec<KnownParityGap> {
    Vec::new()
}

/// Deterministic parity verification ratchet for one platform against a given spec document.
fn verify_platform_contract_with_spec(
    spec: &UiSpecDocument,
    platform: UiPlatform,
    implemented_ids: &BTreeSet<String>,
) -> ParityVerificationReport {
    let mut all_spec_ids = BTreeSet::new();
    let mut required_ids = BTreeSet::new();
    for surface in &spec.surfaces {
        for c in &surface.controls {
            all_spec_ids.insert(c.id.clone());
            if c.scope.applies_to(platform) {
                required_ids.insert(c.id.clone());
            }
        }
    }

    let known_for_platform: BTreeSet<String> = spec
        .known_gaps
        .iter()
        .filter(|g| g.platform == platform)
        .map(|g| g.control_id.clone())
        .collect();

    let mut missing_untracked = Vec::new();
    let mut stale_known_gaps = Vec::new();
    let mut tracked_gaps = Vec::new();
    let mut implemented_count = 0usize;

    for req in &required_ids {
        let is_impl = implemented_ids.contains(req);
        let is_known = known_for_platform.contains(req);
        if is_impl {
            implemented_count += 1;
            if is_known {
                stale_known_gaps.push(req.clone());
            }
        } else if is_known {
            tracked_gaps.push(req.clone());
        } else {
            missing_untracked.push(req.clone());
        }
    }

    let unknown_ids: Vec<String> = implemented_ids
        .iter()
        .filter(|id| !all_spec_ids.contains(*id))
        .cloned()
        .collect();

    ParityVerificationReport {
        platform,
        required_count: required_ids.len(),
        implemented_count,
        missing_untracked,
        stale_known_gaps,
        unknown_ids,
        tracked_gaps,
    }
}

/// Deterministic parity verification ratchet for one platform.
pub fn verify_platform_contract(
    platform: UiPlatform,
    implemented_ids: &BTreeSet<String>,
) -> ParityVerificationReport {
    verify_platform_contract_with_spec(&canonical_ui_spec(), platform, implemented_ids)
}

/// Serialize the canonical UI spec to pretty JSON for `scripts/generate-ui-spec.mjs` and Swift/JS consumers.
pub fn ui_spec_json_pretty() -> String {
    serde_json::to_string_pretty(&canonical_ui_spec())
        .expect("canonical UI spec serialization is infallible")
}

/// Return a summary of `(implemented_expected, total_required, p0_gaps, p1_gaps)` per platform.
pub fn spec_parity_summary() -> BTreeMap<UiPlatform, (usize, usize, usize, usize)> {
    let spec = canonical_ui_spec();
    let mut out = BTreeMap::new();
    for p in UiPlatform::ALL {
        let total = spec
            .surfaces
            .iter()
            .flat_map(|s| s.controls.iter())
            .filter(|c| c.scope.applies_to(p))
            .count();
        let p0 = spec
            .known_gaps
            .iter()
            .filter(|g| g.platform == p && g.priority == GapPriority::P0)
            .count();
        let p1 = spec
            .known_gaps
            .iter()
            .filter(|g| g.platform == p && g.priority == GapPriority::P1)
            .count();
        out.insert(p, (total.saturating_sub(p0 + p1), total, p0, p1));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_has_unique_ids_across_all_surfaces() {
        let spec = canonical_ui_spec();
        assert_eq!(spec.surfaces.len(), 8);
        let mut seen = BTreeSet::new();
        for s in &spec.surfaces {
            assert!(!s.controls.is_empty(), "surface {} has no controls", s.id);
            for c in &s.controls {
                assert!(
                    seen.insert(c.id.clone()),
                    "duplicate canonical control id: {}",
                    c.id
                );
            }
        }
    }

    #[test]
    fn known_gaps_reference_valid_required_controls_without_duplicates() {
        let spec = canonical_ui_spec();
        let by_id: BTreeMap<String, &UiControlSpec> = spec
            .surfaces
            .iter()
            .flat_map(|s| s.controls.iter())
            .map(|c| (c.id.clone(), c))
            .collect();

        let mut seen_pair = BTreeSet::new();
        for g in &spec.known_gaps {
            let ctrl = by_id
                .get(&g.control_id)
                .unwrap_or_else(|| panic!("known_gap references unknown control {}", g.control_id));
            assert!(
                ctrl.scope.applies_to(g.platform),
                "known_gap {} for {:?} references a control not applicable to that platform",
                g.control_id,
                g.platform
            );
            assert!(
                seen_pair.insert((g.platform, g.control_id.clone())),
                "duplicate known_gap ({:?}, {})",
                g.platform,
                g.control_id
            );
        }
    }

    #[test]
    fn ratchet_catches_missing_control_stale_gap_and_unknown_id() {
        let spec = canonical_ui_spec();
        assert!(
            spec.known_gaps.is_empty(),
            "All 3 native platforms should have 0 remaining parity gaps"
        );

        // Exact 100% implementation set passes cleanly with zero tracked gaps.
        let mut baseline: BTreeSet<String> = spec
            .surfaces
            .iter()
            .flat_map(|s| s.controls.iter())
            .filter(|c| c.scope.applies_to(UiPlatform::Windows))
            .map(|c| c.id.clone())
            .collect();

        let ok = verify_platform_contract(UiPlatform::Windows, &baseline);
        assert!(ok.is_clean(), "{}", ok.format_failure());
        assert!(ok.tracked_gaps.is_empty());
        assert_eq!(ok.implemented_count, ok.required_count);

        // 1. Removing a wired control fails immediately as missing_untracked.
        baseline.remove("rec.add_to_project_toggle");
        let missing = verify_platform_contract(UiPlatform::Windows, &baseline);
        assert!(!missing.is_clean());
        assert_eq!(missing.missing_untracked, vec!["rec.add_to_project_toggle"]);

        // 2. Implementing a tracked gap without clearing the ledger fails as stale_known_gaps.
        baseline.insert("rec.add_to_project_toggle".into());
        let mut spec_with_gap = spec.clone();
        spec_with_gap.known_gaps.push(gap(
            "notes.toolbar",
            UiPlatform::Windows,
            GapPriority::P0,
            "test",
            "synthetic gap for ratchet coverage",
        ));
        let stale =
            verify_platform_contract_with_spec(&spec_with_gap, UiPlatform::Windows, &baseline);
        assert!(!stale.is_clean());
        assert_eq!(stale.stale_known_gaps, vec!["notes.toolbar"]);

        let mut without_notes = baseline.clone();
        without_notes.remove("notes.toolbar");
        let tracked =
            verify_platform_contract_with_spec(&spec_with_gap, UiPlatform::Windows, &without_notes);
        assert!(tracked.is_clean(), "{}", tracked.format_failure());
        assert_eq!(tracked.tracked_gaps, vec!["notes.toolbar"]);

        // 3. Adding an undeclared control ID fails as unknown_ids (must update SSOT first).
        baseline.insert("rec.secret_untracked_button".into());
        let unknown = verify_platform_contract(UiPlatform::Windows, &baseline);
        assert!(!unknown.is_clean());
        assert_eq!(unknown.unknown_ids, vec!["rec.secret_untracked_button"]);
    }

    #[test]
    fn json_export_round_trips_and_reports_parity_summary() {
        let json = ui_spec_json_pretty();
        let parsed: UiSpecDocument = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(parsed.schema, 1);
        assert_eq!(parsed.surfaces.len(), 8);
        assert!(parsed.known_gaps.is_empty());
        let summary = spec_parity_summary();
        for p in UiPlatform::ALL {
            let (wired, total, p0, p1) = summary[&p];
            assert!(total > 100);
            assert_eq!(p0, 0, "Expected 0 P0 parity gaps on {:?}", p);
            assert_eq!(p1, 0, "Expected 0 P1 parity gaps on {:?}", p);
            assert_eq!(wired, total);
        }
    }
}

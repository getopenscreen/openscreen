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
                ctrl("hud.restart_btn", "Bar", "Restart take", Some("hud.restart"), Button, All, &[WhenRecording], &[], None),
                ctrl("hud.cancel_btn", "Bar", "Cancel take", Some("hud.cancel"), Button, All, &[WhenRecording], &[], None),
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
                ctrl("menu.ai_settings", "Wordmark Menu", "AI Settings", None, Button, All, &[Always], &[], None),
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
                ctrl("tl.auto_enhance_menu", "Toolbar", "Auto-enhance popover (Auto-zooms + Smart cuts)", None, Menu, All, &[WhenEditMode], &[], None),
                ctrl("tl.add_trim", "Toolbar", "Add trim range (scissors)", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.add_annotation", "Toolbar", "Add annotation", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.add_audio_menu", "Toolbar", "Add audio menu (Music/SFX + Voiceover)", None, Menu, All, &[WhenEditMode], &[], None),
                ctrl("tl.add_speed", "Toolbar", "Add speed range", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.add_zoom", "Toolbar", "Add zoom range", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.auto_focus_all", "Toolbar", "Auto-focus all zoom regions", None, Toggle, All, &[WhenEditMode], &[], None),
                ctrl("tl.change_layout_menu", "Toolbar", "Change layout popover", None, Menu, All, &[WhenEditMode], &[], None),
                ctrl("tl.split_clip", "Toolbar", "Split clip at playhead", None, Button, All, &[WhenEditMode], &[], None),
                ctrl("tl.clear_timeline", "Toolbar", "Clear timeline (eraser)", None, Button, All, &[WhenEditMode, WhenHasClips], &[], None),
                ctrl("tl.lane.clips", "Tracks", "Clips & waveform lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.layout", "Tracks", "Camera layout lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.zoom", "Tracks", "Zoom lane (resizable edges + trails)", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.trim", "Tracks", "Trim / Cut lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.speed", "Tracks", "Speed lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.annotations", "Tracks", "Annotations lane", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("tl.lane.audio", "Tracks", "Audio / Voiceover lane", None, Canvas, All, &[WhenEditMode], &[], None),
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
                ctrl("lay.presets_and_transform", "Camera / Layout", "5 layout presets, Mirror, Shrink on zoom, Shadow, Shape (Square/Original) + Roundness, 9-grid, Size", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("lay.onnx_bg_mode", "Camera / Layout", "Webcam AI background mode (Original / Cutout / Blur / Custom)", None, Tab, All, &[WhenEditMode, WhenOnnxAvailable], &["Original", "Cutout", "Blur", "Custom"], None),
                ctrl("lay.framing_crop_interactive", "Camera / Layout", "Interactive webcam crop framing box + Reset", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("aud.controls", "Audio", "Output gain, Mute recording, Reset", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("cur.controls", "Cursor", "Show, Auto-hide, Style grid, Size, Smoothing, Motion blur, Click bounce, Impact", None, Slider, All, &[WhenEditMode, WhenHasCursor], &[], None),
                ctrl("cur.click_sound", "Cursor", "Click sound toggle + volume gain", None, Toggle, All, &[WhenEditMode, WhenHasCursor], &[], None),
                ctrl("cur.types_override", "Cursor", "Per-cursor-type override grid", None, List, All, &[WhenEditMode, WhenHasCursor], &[], None),
                ctrl("sel.zoom_full", "Selection", "Zoom selection: depth presets, custom scale, focus mode, interactive 3D tilt, per-zoom hide cursor, delete", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("sel.audio_full", "Selection", "Audio selection: gain, fade in/out, mute, loop, reset, delete", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("tr.continuous_editor", "Transcript", "Unified continuous prose transcript + inline generative insert/cut/restore", None, Canvas, All, &[WhenEditMode], &[], None),
                ctrl("cap.style_and_position", "Captions", "Enable, style presets, 6-anchor position, V/H insets, font/size/bold/color/plate, min/max words", None, Slider, All, &[WhenEditMode], &[], None),
                ctrl("cap.translate_and_export", "Captions", "Real caption translation + Export SRT / VTT", None, Button, All, &[WhenEditMode], &["SRT", "VTT"], None),
                ctrl("chat.composer_and_controls", "AI Chat", "Multiline composer, Stop streaming, Copy, Rewind, Undo AI, History delete, Reasoning effort", None, TextInput, All, &[WhenEditMode], &[], None),
            ],
        },
        // 7. Modals & Secondary Windows
        UiSurfaceSpec {
            id: "modals".into(),
            title: "Modals & Secondary Windows".into(),
            description: "Export dialog, AI Settings (4 tabs), Avatar Script Studio, Edit Clip, Manage Recordings, Shortcuts, Project dialogs, Permissions (macOS), About & Update.".into(),
            controls: vec![
                ctrl("dlg.export.mp4_options", "Export", "MP4 quality (720p/1080p/Source) + FPS (24/30/60)", None, Dropdown, All, &[Always], &["720p", "1080p", "Source"], None),
                ctrl("dlg.export.gif_options", "Export", "GIF size + canonical FPS (15/20/25/30) + Loop", None, Dropdown, All, &[Always], &["15", "20", "25", "30"], Some("Must use identical 15/20/25/30 FPS on all 3 OSes")),
                ctrl("dlg.export.post_actions", "Export", "Post-export Reveal in folder + Open file", None, Button, All, &[Always], &[], None),
                ctrl("dlg.settings.mcp", "AI Settings", "MCP tab: Enable, Allow edits, Port+Apply, Reveal/Copy/Regen token, Copy Claude/Codex", None, TextInput, All, &[Always], &[], None),
                ctrl("dlg.settings.chat_ai", "AI Settings", "Chat AI tab: Provider, Key, Base URL, Model picker/refresh, Reasoning effort, Test, Clear", None, TextInput, All, &[Always], &[], None),
                ctrl("dlg.settings.stt", "AI Settings", "Transcription tab: Auto-transcribe, Whisper model list (Download/Activate/Delete), Language, Vocabulary", None, List, All, &[Always], &[], None),
                ctrl("dlg.settings.voice", "AI Settings", "Voice & Lip-Sync tab: fal.ai key (Save/Clear), Voice model, Video model, Resolution (480p/720p/1080p), Sync mode, Reset clone, Reference capture", None, Dropdown, All, &[Always], &["480p", "720p", "1080p"], None),
                ctrl("dlg.avatar_studio", "Avatar Studio", "Avatar Script Studio modal (timeline cues + idle loops + generate)", None, Canvas, All, &[Always], &[], None),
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
/// Rules enforced by CI:
/// - New features MUST NOT be added here; implement them on all required platforms.
/// - As soon as a gap below is fixed on a platform, CI fails until its entry is deleted here.
pub fn known_ui_parity_gaps() -> Vec<KnownParityGap> {
    use GapPriority::*;
    use UiPlatform::*;

    vec![
        // --- HUD ---
        gap("hud.update_btn", Windows, P1, "crates/openscreen-win/src/hud_gpu.rs:95", "Update pill floats detached above bar instead of inline before Language"),
        gap("hud.cam_preview_eye", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/HUD/FloatingHUDController.swift:674", "Uses video-off icon instead of eye / eye-off"),
        gap("hud.dev.cam_quality", Linux, P1, "native/linux/openscreen-linux/src/widgets/hud.rs:438", "Camera quality selector (1080p/1440p/4K) missing in HUD Device Settings"),
        gap("hud.dev.mic_vu_meter", Linux, P1, "native/linux/openscreen-linux/src/widgets/hud.rs:428", "Uses flat ProgressBar instead of 12-segment VU meter"),
        gap("hud.dev.auto_zoom_toggle", Windows, P1, "crates/openscreen-win/src/ui_model.rs:2126", "Auto-zoom toggle missing in HUD Device Settings"),
        gap("hud.dev.check_updates_btn", Windows, P1, "crates/openscreen-win/src/hud_gpu.rs:907", "Check for updates button missing in HUD Device Settings"),
        gap("hud.dev.check_updates_btn", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/HUD/FloatingHUDController.swift:1142", "Check for updates button missing in HUD Device Settings"),
        gap("hud.dev.check_updates_btn", Linux, P1, "native/linux/openscreen-linux/src/widgets/hud.rs:523", "Check for updates button missing in HUD Device Settings"),
        gap("hud.cam_bubble.controls", Linux, P1, "native/linux/openscreen-linux/src/widgets/hud.rs:788", "Floating camera preview has zero hover controls (resize/close/drag)"),
        gap("notes.toolbar", Windows, P0, "crates/openscreen-win/src/win_shell.rs:14239", "Notes window is plain text without formatting or teleprompter toolbar"),
        gap("notes.toolbar", Linux, P0, "native/linux/openscreen-linux/src/widgets/hud.rs:667", "Notes window is plain text without formatting or teleprompter toolbar"),
        gap("notes.toolbar", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/HUD/SourceSelectorAndOverlays.swift:504", "Notes toolbar lacks rich-text controls and Mirror toggle"),
        gap("notes.teleprompter_scroll", Windows, P0, "crates/openscreen-win/src/win_shell.rs:14239", "No teleprompter auto-scroll in Notes window"),
        gap("notes.teleprompter_scroll", Linux, P0, "native/linux/openscreen-linux/src/widgets/hud.rs:667", "No teleprompter auto-scroll in Notes window"),
        gap("notes.teleprompter_scroll", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/HUD/SourceSelectorAndOverlays.swift:542", "scrollOffset state never scrolls TextEditor"),
        // --- Top Bar ---
        gap("topbar.chat_toggle", Linux, P1, "native/linux/openscreen-linux/src/widgets/header_bar.rs:87", "AI Chat toggle remains visible outside Edit mode"),
        gap("topbar.update_btn", Windows, P1, "crates/openscreen-win/src/ui_model.rs:11828", "Update pill placed left of Undo instead of between Presets and Export"),
        gap("menu.quit", Windows, P1, "crates/openscreen-win/src/ui_model.rs:639", "Wordmark menu lacks explicit Quit item (present on macOS/Linux/Electron)"),
        gap("menu.check_updates", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorTopBar.swift:501", "Not gated on managed install channel or active recording"),
        gap("presets.crud_full", Linux, P1, "native/linux/openscreen-linux/src/widgets/header_bar.rs:716", "Missing Update Current, Rename, Clear Default, and Delete confirmation"),
        // --- Media Tab ---
        gap("media.card_add", Linux, P0, "native/linux/openscreen-linux/src/widgets/app.rs:1103", "SelectionMode::None; cards lack click selection and + add button"),
        gap("media.empty_state", Linux, P1, "native/linux/openscreen-linux/src/widgets/app.rs:1074", "Missing empty state and filters audio-only assets incorrectly"),
        gap("media.drawer.detail", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorShellView.swift:612", "Source detail drawer (Reveal, Delete, Add) missing"),
        gap("media.drawer.detail", Linux, P0, "native/linux/openscreen-linux/src/widgets/app.rs:1074", "Source detail drawer (Reveal, Delete, Add) missing"),
        gap("media.drawer.vocab_and_regen", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorShellView.swift:612", "Source Names & terms + Regenerate transcript missing"),
        gap("media.drawer.vocab_and_regen", Linux, P0, "native/linux/openscreen-linux/src/widgets/app.rs:1074", "Source Names & terms + Regenerate transcript missing"),
        gap("media.drawer.transcript_preview", Windows, P1, "crates/openscreen-win/src/ui_model.rs:12478", "Detail drawer lacks read-only source transcript preview & interactive regen language dropdown"),
        gap("media.drawer.transcript_preview", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorShellView.swift:612", "Source transcript preview missing"),
        gap("media.drawer.transcript_preview", Linux, P0, "native/linux/openscreen-linux/src/widgets/app.rs:1074", "Source transcript preview missing"),
        // --- Record Tab ---
        gap("rec.preview_mic_vu_pill", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorShellView.swift:798", "Mic VU meter rendered inline only, missing preview card overlay pill"),
        gap("rec.auto_zoom_toggle", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorShellView.swift:153", "Local @State recAutoZoom is never passed to capture"),
        gap("rec.hide_desktop_icons_toggle", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorShellView.swift:154", "Local @State recHideDesktopIcons is never wired"),
        gap("rec.folder_reset", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorShellView.swift:879", "Recordings folder Reset button missing"),
        // --- Timeline ---
        gap("tl.auto_enhance_menu", Linux, P1, "native/linux/openscreen-linux/src/widgets/timeline.rs:95", "Single-click AutoZoom only; missing Auto-enhance popover with Smart cuts"),
        gap("tl.add_trim", Linux, P0, "native/linux/openscreen-linux/src/widgets/timeline.rs:96", "Scissors icon triggers Split instead of Add Trim"),
        gap("tl.add_audio_menu", Windows, P1, "crates/openscreen-win/src/ui_model.rs:12720", "Opens music file picker directly; missing Add Voiceover menu item"),
        gap("tl.add_audio_menu", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Timeline/V4TimelineView.swift:248", "Imports music only; missing Add Voiceover option"),
        gap("tl.add_audio_menu", Linux, P1, "native/linux/openscreen-linux/src/widgets/timeline/tools.rs:42", "Opens file picker directly; missing Add Voiceover option"),
        gap("tl.auto_focus_all", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Timeline/V4TimelineView.swift:284", "Toggles dead local @State without mutating zoom regions"),
        gap("tl.change_layout_menu", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Timeline/V4TimelineView.swift:296", "Button toggles showLayoutPopover with no popover attached"),
        gap("tl.clear_timeline", Linux, P0, "native/linux/openscreen-linux/src/widgets/timeline.rs:166", "Eraser triggers Add Trim; no Clear Timeline button exists"),
        gap("tl.lane.layout", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Timeline/V4TimelineView.swift:89", "Camera layout lane missing from timeline"),
        gap("tl.zoom_and_navigator", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Timeline/V4TimelineView.swift:747", "zoomMultiplier never changes and navigator bar is non-interactive"),
        gap("tl.zoom_and_navigator", Linux, P0, "native/linux/openscreen-linux/src/widgets/timeline.rs:266", "Zoom hardcoded to 1.0; no interactive zoom or navigator bar"),
        // --- Inspector, Captions & AI Chat ---
        gap("rail.tabs_canonical", Linux, P0, "native/linux/openscreen-linux/src/widgets/inspector.rs:413", "Splits Captions into 6th rail tab and omits Edit Clip button"),
        gap("fx.format_and_fill", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/FloatingInspectorView.swift:567", "Missing Original aspect ratio and Recording fill (Fit/Fill)"),
        gap("lay.onnx_bg_mode", Linux, P0, "native/linux/openscreen-linux/src/widgets/inspector.rs:3783", "Webcam ONNX background mode (Cutout/Blur/Custom) omitted from inspector"),
        gap("lay.framing_crop_interactive", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/FloatingInspectorView.swift:881", "Webcam crop preview box is static with no drag/zoom gesture"),
        gap("lay.framing_crop_interactive", Linux, P0, "native/linux/openscreen-linux/src/widgets/inspector.rs:3796", "Webcam crop preview box is static with no drag/zoom gesture"),
        gap("cur.click_sound", Linux, P0, "native/linux/openscreen-linux/src/widgets/inspector.rs:4012", "Click sound toggle and volume slider missing"),
        gap("cur.types_override", Linux, P1, "native/linux/openscreen-linux/src/widgets/inspector.rs:4080", "Only single Always-arrow switch instead of per-type override grid"),
        gap("sel.zoom_full", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/FloatingInspectorView.swift:1373", "3D tilt is inert, custom scale missing, and hideCursor mutates global cursor toggle"),
        gap("sel.audio_full", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/FloatingInspectorView.swift:1473", "Missing Fade In, Fade Out, Loop, Reset, and Delete"),
        gap("cap.style_and_position", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Transcript/TranscriptEditorView.swift:352", "Missing 6-anchor grid, insets, font/size/bold/color/plate, and min/max words"),
        gap("cap.translate_and_export", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Transcript/TranscriptEditorView.swift:417", "Translate button/language picker are static non-interactive HStacks; SRT/VTT missing"),
        gap("cap.translate_and_export", Linux, P0, "native/linux/openscreen-linux/src/widgets/inspector.rs:4644", "Translate button only changes label without translating; SRT/VTT export missing"),
        gap("chat.composer_and_controls", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Chat/ChatStripView.swift:586", "Missing Reasoning effort UI, Stop streaming, Copy, Undo AI"),
        gap("chat.composer_and_controls", Linux, P1, "native/linux/openscreen-linux/src/widgets/chat_panel.rs:89", "Single-line entry; missing Rewind, Copy, Reasoning effort, Stop streaming, Steps, Undo AI"),
        // --- Modals ---
        gap("dlg.export.gif_options", Windows, P1, "crates/openscreen-win/src/dialogs_layout.rs:276", "GIF FPS uses 10/15/20/30 instead of canonical 15/20/25/30"),
        gap("dlg.export.gif_options", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Export/ExportSheet.swift:260", "GIF FPS uses 15/24/30 instead of canonical 15/20/25/30"),
        gap("dlg.export.post_actions", Linux, P1, "native/linux/openscreen-linux/src/widgets/dialogs.rs:644", "Missing post-export Reveal in folder and Open file buttons"),
        gap("dlg.settings.mcp", Linux, P1, "native/linux/openscreen-linux/src/widgets/dialogs.rs:1612", "Missing Port input/Apply, Reveal/Copy token, and Copy Claude/Codex buttons"),
        gap("dlg.settings.chat_ai", Linux, P1, "native/linux/openscreen-linux/src/widgets/dialogs.rs:1778", "Missing curated model picker/refresh, Test Connection, Clear Key, Reasoning effort"),
        gap("dlg.settings.stt", Linux, P0, "native/linux/openscreen-linux/src/widgets/dialogs.rs:2055", "Whisper model manager (list/download/activate/delete) and Vocabulary missing"),
        gap("dlg.settings.voice", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/SettingsView.swift:1159", "Missing Resolution (480p/720p/1080p), Reset Clone, Import Voice; still shows legacy HeyGen section"),
        gap("dlg.settings.voice", Linux, P1, "native/linux/openscreen-linux/src/widgets/dialogs.rs:2167", "Missing Clear fal.ai key and Reset Clone"),
        gap("dlg.avatar_studio", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/SettingsView.swift", "Avatar Script Studio modal not yet ported from Windows"),
        gap("dlg.avatar_studio", Linux, P1, "native/linux/openscreen-linux/src/widgets/dialogs.rs", "Avatar Script Studio modal not yet ported from Windows"),
        gap("dlg.edit_clip.full", Macos, P0, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorModalsView.swift:848", "Trim drag only edits start (cannot drag End), X/Y/W/H read-only, missing Play/Pause & clip switcher"),
        gap("dlg.edit_clip.full", Linux, P1, "native/linux/openscreen-linux/src/widgets/dialogs.rs:701", "Missing Play/Pause toggle inside Edit Clip dialog"),
        gap("dlg.edit_clip.full", Windows, P1, "crates/openscreen-win/src/dialogs_layout.rs:2224", "Missing multi-clip switcher inside Edit Clip dialog"),
        gap("dlg.recordings.full", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorModalsView.swift:482", "Missing Change folder, Select unused/all, and Delete confirmation"),
        gap("dlg.recordings.full", Linux, P1, "native/linux/openscreen-linux/src/widgets/dialogs.rs:2607", "Missing Change/Open folder, Refresh, Select unused/all, and Delete confirmation"),
        gap("dlg.shortcuts.full", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorModalsView.swift:265", "Commits immediately (Cancel does not revert); missing Swap conflict & per-row Reset"),
        gap("dlg.shortcuts.full", Linux, P1, "native/linux/openscreen-linux/src/widgets/dialogs.rs:2405", "Missing conflict Swap banner, per-row Reset, and full fixed shortcuts list"),
        gap("dlg.projects.full", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/EditorModalsView.swift:1006", "Open Project lacks search/delete; New Project modal missing"),
        gap("dlg.projects.full", Linux, P1, "native/linux/openscreen-linux/src/widgets/app.rs:596", "Uses raw FileDialog; Open/New Project and Unsaved Changes modals missing"),
        // --- System Tray ---
        gap("tray.stop_recording", Linux, P0, "native/linux/openscreen-linux/src/desktop.rs:202", "SNI exports no com.canonical.dbusmenu context menu"),
        gap("tray.open", Linux, P0, "native/linux/openscreen-linux/src/desktop.rs:202", "SNI exports no com.canonical.dbusmenu context menu"),
        gap("tray.update_now", Linux, P0, "native/linux/openscreen-linux/src/desktop.rs:202", "SNI exports no com.canonical.dbusmenu context menu"),
        gap("tray.check_updates", Linux, P0, "native/linux/openscreen-linux/src/desktop.rs:202", "SNI exports no com.canonical.dbusmenu context menu"),
        gap("tray.check_updates", Macos, P1, "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/HUD/MenuBarStatusController.swift:100", "Not gated on managed install channel"),
        gap("tray.about", Linux, P0, "native/linux/openscreen-linux/src/desktop.rs:202", "SNI exports no com.canonical.dbusmenu context menu"),
        gap("tray.save_diagnostics", Linux, P0, "native/linux/openscreen-linux/src/desktop.rs:202", "SNI exports no com.canonical.dbusmenu context menu"),
        gap("tray.quit", Linux, P0, "native/linux/openscreen-linux/src/desktop.rs:202", "SNI exports no com.canonical.dbusmenu context menu"),
    ]
}

/// Deterministic parity verification ratchet for one platform.
pub fn verify_platform_contract(
    platform: UiPlatform,
    implemented_ids: &BTreeSet<String>,
) -> ParityVerificationReport {
    let spec = canonical_ui_spec();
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
        let known_win: BTreeSet<String> = spec
            .known_gaps
            .iter()
            .filter(|g| g.platform == UiPlatform::Windows)
            .map(|g| g.control_id.clone())
            .collect();

        // Exact baseline implementation set passes cleanly.
        let mut baseline: BTreeSet<String> = spec
            .surfaces
            .iter()
            .flat_map(|s| s.controls.iter())
            .filter(|c| c.scope.applies_to(UiPlatform::Windows) && !known_win.contains(&c.id))
            .map(|c| c.id.clone())
            .collect();

        let ok = verify_platform_contract(UiPlatform::Windows, &baseline);
        assert!(ok.is_clean(), "{}", ok.format_failure());

        // 1. Removing a wired control fails immediately as missing_untracked.
        baseline.remove("rec.add_to_project_toggle");
        let missing = verify_platform_contract(UiPlatform::Windows, &baseline);
        assert!(!missing.is_clean());
        assert_eq!(missing.missing_untracked, vec!["rec.add_to_project_toggle"]);

        // 2. Implementing a known gap without clearing the ledger fails as stale_known_gaps.
        baseline.insert("rec.add_to_project_toggle".into());
        baseline.insert("notes.toolbar".into());
        let stale = verify_platform_contract(UiPlatform::Windows, &baseline);
        assert!(!stale.is_clean());
        assert_eq!(stale.stale_known_gaps, vec!["notes.toolbar"]);

        // 3. Adding an undeclared control ID fails as unknown_ids (must update SSOT first).
        baseline.remove("notes.toolbar");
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
        let summary = spec_parity_summary();
        for p in UiPlatform::ALL {
            let (wired, total, p0, p1) = summary[&p];
            assert!(total > 100);
            assert_eq!(wired + p0 + p1, total);
        }
    }
}

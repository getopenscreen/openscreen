//! Keystroke overlay schema, privacy-preserving sanitizer, `<video>.keys.json` sidecar I/O,
//! Inspector style settings, and `SceneKeystrokes` wire contract (PR #1633).
//!
//! Single source of truth shared across Windows, macOS, Linux, and `crates/compositor`:
//! - Never captures keys when OS secure input is active (e.g. macOS `IsSecureEventInputEnabled()`,
//!   Windows `ES_PASSWORD` / secure desktop, Linux password fields) or when recording is paused.
//! - Sanitizes capture to modifier+shortcut combos, function keys, and special action/navigation
//!   keys — bare alphanumeric/punctuation typing is never recorded so passwords cannot leak.
//! - Renders non-destructively inside `crates/compositor` (Preview == Export bit-for-bit).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::document::{AxcutClip, AxcutDocument};
use crate::store::write_file_atomic;

pub const KEYSTROKES_SIDECAR_VERSION: u32 = 1;
pub const DEFAULT_KEYSTROKE_BADGE_DURATION_MS: u64 = 1_300;
pub const MAX_KEYSTROKE_BADGES_SIMULTANEOUS: usize = 3;
/// Z-index base above captions (`100_000`) so keystroke pills always remain legible on top.
pub const KEYSTROKE_Z_INDEX_BASE: i32 = 120_000;

/// Portable modifier bitmask shared across OS capture hooks, sidecars, and label formatting.
pub const KEY_MOD_CTRL: u8 = 1 << 0;
pub const KEY_MOD_SHIFT: u8 = 1 << 1;
pub const KEY_MOD_ALT: u8 = 1 << 2;
pub const KEY_MOD_META: u8 = 1 << 3;

/// One sanitized keystroke press captured during a recording take (source-clock ms).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeystrokeEvent {
    pub t_ms: u64,
    #[serde(default = "default_badge_duration_ms")]
    pub duration_ms: u64,
    pub vk: u16,
    #[serde(default)]
    pub modifiers: u8,
    pub label: String,
}

fn default_badge_duration_ms() -> u64 {
    DEFAULT_KEYSTROKE_BADGE_DURATION_MS
}

/// Persisted `<video>.keys.json` sidecar written alongside a screen recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeystrokeTrack {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub events: Vec<KeystrokeEvent>,
}

fn default_version() -> u32 {
    KEYSTROKES_SIDECAR_VERSION
}

impl Default for KeystrokeTrack {
    fn default() -> Self {
        Self {
            version: KEYSTROKES_SIDECAR_VERSION,
            platform: current_platform_tag().to_owned(),
            events: Vec::new(),
        }
    }
}

pub const fn current_platform_tag() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

/// Anchored screen-frame placement for composited keystroke overlay badges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeystrokePosition {
    #[default]
    BottomCenter,
    BottomLeft,
    BottomRight,
    TopCenter,
    TopLeft,
    TopRight,
}

impl KeystrokePosition {
    pub const ALL: [Self; 6] = [
        Self::BottomCenter,
        Self::BottomLeft,
        Self::BottomRight,
        Self::TopCenter,
        Self::TopLeft,
        Self::TopRight,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BottomCenter => "bottom-center",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
            Self::TopCenter => "top-center",
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bottom-left" => Self::BottomLeft,
            "bottom-right" => Self::BottomRight,
            "top-center" => Self::TopCenter,
            "top-left" => Self::TopLeft,
            "top-right" => Self::TopRight,
            _ => Self::BottomCenter,
        }
    }
}

/// Visual size preset for composited keystroke overlay badges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeystrokeSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl KeystrokeSize {
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "small" => Self::Small,
            "large" => Self::Large,
            _ => Self::Medium,
        }
    }
}

/// Visual color theme preset for composited keystroke overlay badges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeystrokeTheme {
    #[default]
    Dark,
    Light,
    Glass,
}

impl KeystrokeTheme {
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::Glass];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Glass => "glass",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "glass" => Self::Glass,
            _ => Self::Dark,
        }
    }
}

/// Non-destructive keystroke overlay appearance settings persisted on `AxcutDocument.legacy_editor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeystrokeOverlaySettings {
    #[serde(default)]
    pub show_keystrokes: bool,
    #[serde(default)]
    pub position: KeystrokePosition,
    #[serde(default)]
    pub size: KeystrokeSize,
    #[serde(default)]
    pub theme: KeystrokeTheme,
}

impl Default for KeystrokeOverlaySettings {
    fn default() -> Self {
        Self {
            show_keystrokes: false,
            position: KeystrokePosition::BottomCenter,
            size: KeystrokeSize::Medium,
            theme: KeystrokeTheme::Dark,
        }
    }
}

/// One time-ranged keystroke pill sent inside `SceneDescription.keystrokes` to `crates/compositor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneKeystrokeBadge {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_index: Option<usize>,
    pub start_sec: f64,
    pub end_sec: f64,
    pub label: String,
}

/// Keystroke overlay contract serialized inside `SceneDescription` and consumed by `crates/compositor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneKeystrokes {
    pub enabled: bool,
    pub position: KeystrokePosition,
    pub size: KeystrokeSize,
    pub theme: KeystrokeTheme,
    #[serde(default)]
    pub badges: Vec<SceneKeystrokeBadge>,
}

/// Read keystroke overlay appearance settings from `doc.legacy_editor`.
pub fn read_keystroke_settings(doc: &AxcutDocument) -> KeystrokeOverlaySettings {
    let legacy = doc.legacy_editor.as_ref().and_then(Value::as_object);
    let show_keystrokes = legacy
        .and_then(|m| m.get("showKeystrokes"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let position = legacy
        .and_then(|m| m.get("keystrokePosition"))
        .and_then(Value::as_str)
        .map(KeystrokePosition::parse)
        .unwrap_or_default();
    let size = legacy
        .and_then(|m| m.get("keystrokeSize"))
        .and_then(Value::as_str)
        .map(KeystrokeSize::parse)
        .unwrap_or_default();
    let theme = legacy
        .and_then(|m| m.get("keystrokeTheme"))
        .and_then(Value::as_str)
        .map(KeystrokeTheme::parse)
        .unwrap_or_default();
    KeystrokeOverlaySettings {
        show_keystrokes,
        position,
        size,
        theme,
    }
}

/// Write keystroke overlay appearance settings into `doc.legacy_editor` without touching sidecars.
pub fn write_keystroke_settings(doc: &mut AxcutDocument, settings: &KeystrokeOverlaySettings) {
    let obj = doc
        .legacy_editor
        .get_or_insert_with(|| Value::Object(Map::new()));
    if !obj.is_object() {
        *obj = Value::Object(Map::new());
    }
    if let Some(map) = obj.as_object_mut() {
        map.insert("showKeystrokes".into(), Value::Bool(settings.show_keystrokes));
        map.insert(
            "keystrokePosition".into(),
            Value::String(settings.position.as_str().to_owned()),
        );
        map.insert(
            "keystrokeSize".into(),
            Value::String(settings.size.as_str().to_owned()),
        );
        map.insert(
            "keystrokeTheme".into(),
            Value::String(settings.theme.as_str().to_owned()),
        );
    }
}

/// Canonical sidecar path next to a recorded screen video (`<video>.keys.json`).
pub fn keystrokes_sidecar_path(video_path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.keys.json", video_path.display()))
}

/// Write sanitized keystroke events atomically to `<video>.keys.json`.
pub fn write_keystrokes_sidecar(video_path: &Path, track: &KeystrokeTrack) -> Result<bool> {
    if track.events.is_empty() {
        return Ok(false);
    }
    let mut normalized = track.clone();
    normalized.version = KEYSTROKES_SIDECAR_VERSION;
    if normalized.platform.trim().is_empty() {
        normalized.platform = current_platform_tag().to_owned();
    }
    normalized
        .events
        .retain(|e| !e.label.trim().is_empty() && e.duration_ms > 0);
    if normalized.events.is_empty() {
        return Ok(false);
    }
    normalized.events.sort_by_key(|e| e.t_ms);

    let sidecar = keystrokes_sidecar_path(video_path);
    if let Some(parent) = sidecar.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create keystrokes dir {}", parent.display()))?;
        }
    }
    let json = serde_json::to_string_pretty(&normalized)?;
    write_file_atomic(&sidecar, json.as_bytes())?;
    Ok(true)
}

/// Read `<video>.keys.json` beside `video_path`. Returns `None` when absent or empty.
pub fn read_keystrokes_sidecar(video_path: &Path) -> Option<KeystrokeTrack> {
    let candidates = [
        keystrokes_sidecar_path(video_path),
        video_path.with_extension("keys.json"),
    ];
    for path in candidates {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(mut parsed) = serde_json::from_str::<KeystrokeTrack>(&raw) else {
            continue;
        };
        parsed
            .events
            .retain(|e| !e.label.trim().is_empty() && e.duration_ms > 0);
        parsed.events.sort_by_key(|e| e.t_ms);
        if !parsed.events.is_empty() {
            return Some(parsed);
        }
    }
    None
}

/// Normalize left/right modifier virtual key codes to generic modifier VKs (matches PR #1633).
pub const fn normalize_modifier_vk(vk: u16) -> u16 {
    match vk {
        0xA0 | 0xA1 => 0x10, // LSHIFT / RSHIFT -> SHIFT
        0xA2 | 0xA3 => 0x11, // LCONTROL / RCONTROL -> CONTROL
        0xA4 | 0xA5 => 0x12, // LMENU / RMENU -> ALT
        0x5C => 0x5B,        // RWIN -> LWIN / META
        other => other,
    }
}

pub const fn is_modifier_vk(vk: u16) -> bool {
    matches!(normalize_modifier_vk(vk), 0x10 | 0x11 | 0x12 | 0x5B)
}

pub const fn is_function_or_action_vk(vk: u16) -> bool {
    matches!(
        vk,
        0x08       // Backspace
        | 0x09     // Tab
        | 0x0D     // Enter
        | 0x1B     // Escape
        | 0x21..=0x28 // PgUp, PgDn, End, Home, Left, Up, Right, Down
        | 0x2C     // PrintScreen
        | 0x2D     // Insert
        | 0x2E     // Delete
        | 0x70..=0x87 // F1..F24
    )
}

/// Privacy-preserving keystroke sanitizer (SSOT).
///
/// - Drops ALL events while OS secure input is active (password fields, e.g. macOS
///   `IsSecureEventInputEnabled()`, Windows `ES_PASSWORD` / secure desktop) or recording is paused.
/// - Drops bare printable character typing (alphanumeric/punctuation without Ctrl/Alt/Meta) so
///   typed passwords or sensitive prose are never persisted to `<video>.keys.json`.
/// - Permits modifier+shortcut combos (Ctrl/Cmd/Alt/Meta + key), function keys (`F1..F24`), and
///   special action/navigation keys (`Esc`, `Tab`, `Enter`, `Arrows`, `Delete`, etc.).
pub fn sanitize_keystroke_event(
    t_ms: u64,
    raw_vk: u16,
    modifiers: u8,
    is_secure_input: bool,
    is_paused: bool,
    is_macos: bool,
) -> Option<KeystrokeEvent> {
    if is_secure_input || is_paused {
        return None;
    }
    let vk = normalize_modifier_vk(raw_vk);
    let has_shortcut_mod = (modifiers & (KEY_MOD_CTRL | KEY_MOD_ALT | KEY_MOD_META)) != 0;

    // Never record standalone Shift + letter/number/punctuation (could leak mixed-case passwords).
    // Allow:
    //   1. Any key combined with Ctrl / Cmd / Alt / Meta (real shortcuts like Ctrl+C, Cmd+Shift+P)
    //   2. Function keys F1..F24 and navigation/action keys (Esc, Enter, Tab, Arrows, Delete)
    //   3. Standalone Ctrl/Cmd/Alt/Meta presses only when combined (not bare modifier noise)
    if is_modifier_vk(vk) {
        return None;
    }
    if !has_shortcut_mod && !is_function_or_action_vk(vk) {
        return None;
    }

    let label = format_keystroke_label(vk, modifiers, is_macos)?;
    Some(KeystrokeEvent {
        t_ms,
        duration_ms: DEFAULT_KEYSTROKE_BADGE_DURATION_MS,
        vk,
        modifiers,
        label,
    })
}

/// Format a virtual-key + modifier mask into a crisp keycap badge label (aligned with PR #1633).
pub fn format_keystroke_label(raw_vk: u16, modifiers: u8, is_macos: bool) -> Option<String> {
    let vk = normalize_modifier_vk(raw_vk);
    let key_name = vk_display_name(vk, is_macos)?;

    let mut parts: Vec<String> = Vec::with_capacity(5);
    if (modifiers & KEY_MOD_CTRL) != 0 && vk != 0x11 {
        parts.push(if is_macos { "⌃".to_owned() } else { "Ctrl".to_owned() });
    }
    if (modifiers & KEY_MOD_ALT) != 0 && vk != 0x12 {
        parts.push(if is_macos { "⌥".to_owned() } else { "Alt".to_owned() });
    }
    if (modifiers & KEY_MOD_SHIFT) != 0 && vk != 0x10 {
        parts.push(if is_macos { "⇧".to_owned() } else { "Shift".to_owned() });
    }
    if (modifiers & KEY_MOD_META) != 0 && vk != 0x5B {
        parts.push(if is_macos { "⌘".to_owned() } else { "Win".to_owned() });
    }
    parts.push(key_name);

    let sep = if is_macos { " " } else { " + " };
    Some(parts.join(sep))
}

/// Map canonical Win32/USB virtual-key codes to human-readable keycap glyphs.
pub fn vk_display_name(vk: u16, is_macos: bool) -> Option<String> {
    let s: &str = match vk {
        0x08 => if is_macos { "⌫" } else { "Backspace" },
        0x09 => if is_macos { "⇥" } else { "Tab" },
        0x0D => if is_macos { "↩" } else { "Enter" },
        0x10 => if is_macos { "⇧" } else { "Shift" },
        0x11 => if is_macos { "⌃" } else { "Ctrl" },
        0x12 => if is_macos { "⌥" } else { "Alt" },
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "PgUp",
        0x22 => "PgDn",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "←",
        0x26 => "↑",
        0x27 => "→",
        0x28 => "↓",
        0x2C => "PrtSc",
        0x2D => "Ins",
        0x2E => if is_macos { "⌦" } else { "Del" },
        0x30..=0x39 => return Some(((vk as u8) as char).to_string()),
        0x41..=0x5A => return Some(((vk as u8) as char).to_string()),
        0x5B => if is_macos { "⌘" } else { "Win" },
        0x70..=0x87 => return Some(format!("F{}", vk - 0x70 + 1)),
        0xBA => ";",
        0xBB => "=",
        0xBC => ",",
        0xBD => "-",
        0xBE => ".",
        0xBF => "/",
        0xC0 => "`",
        0xDB => "[",
        0xDC => "\\",
        0xDD => "]",
        0xDE => "'",
        _ => return None,
    };
    Some(s.to_owned())
}

/// Per-physical-key + extended-flag auto-repeat filter (matches PR #1633 `bf6223b7` / `d7ad95fb`).
#[derive(Debug, Default, Clone)]
pub struct KeystrokeRepeatFilter {
    held: HashSet<(u16, bool)>,
}

impl KeystrokeRepeatFilter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` for a fresh physical keydown; `false` for OS auto-repeat while held.
    pub fn on_key_down(&mut self, physical_vk: u16, extended: bool) -> bool {
        self.held.insert((physical_vk, extended))
    }

    pub fn on_key_up(&mut self, physical_vk: u16, extended: bool) {
        self.held.remove(&(physical_vk, extended));
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }
}

/// Project recorded `<video>.keys.json` events into clip-scoped `SceneKeystrokeBadge` intervals.
///
/// Ensures badges stay inside each clip's `[source_start_sec, source_end_sec]` window and caps
/// overlapping badges cleanly so rapid shortcut bursts supersede the previous badge rather than
/// cluttering the frame.
pub fn project_keystrokes_for_visible_clips(
    clips: &[AxcutClip],
    tracks_by_clip_index: &[(usize, &KeystrokeTrack)],
) -> Vec<SceneKeystrokeBadge> {
    let mut out = Vec::new();
    for &(clip_index, track) in tracks_by_clip_index {
        let Some(clip) = clips.get(clip_index) else {
            continue;
        };
        let clip_start = clip.source_start_sec;
        let clip_end = clip
            .source_end_sec
            .unwrap_or(clip_start + (clip.timeline_end_sec - clip.timeline_start_sec));
        if clip_end <= clip_start {
            continue;
        }

        let mut clip_badges: Vec<SceneKeystrokeBadge> = Vec::new();
        for ev in &track.events {
            if ev.label.trim().is_empty() || ev.duration_ms == 0 {
                continue;
            }
            let start_sec = (ev.t_ms as f64) / 1000.0;
            let raw_end = ((ev.t_ms + ev.duration_ms) as f64) / 1000.0;
            if raw_end <= clip_start || start_sec >= clip_end {
                continue;
            }
            let clamped_start = start_sec.max(clip_start);
            let clamped_end = raw_end.min(clip_end);
            if clamped_end <= clamped_start + 1e-3 {
                continue;
            }
            // Trim previous badge when a newer shortcut arrives so the single crisp keystroke pill
            // updates cleanly without overlapping text on top of itself.
            if let Some(prev) = clip_badges.last_mut() {
                if prev.end_sec > clamped_start {
                    prev.end_sec = clamped_start;
                }
            }
            clip_badges.push(SceneKeystrokeBadge {
                clip_index: Some(clip_index),
                start_sec: clamped_start,
                end_sec: clamped_end,
                label: ev.label.clone(),
            });
        }
        clip_badges.retain(|b| b.end_sec > b.start_sec + 1e-3);
        out.extend(clip_badges);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{create_empty_document, RegionOrigin};
    use crate::store::next_unique_id;

    #[test]
    fn sanitizer_blocks_secure_input_paused_and_plain_password_typing() {
        // Secure input ALWAYS blocked, even for shortcuts
        assert!(sanitize_keystroke_event(100, b'C' as u16, KEY_MOD_CTRL, true, false, false).is_none());
        // Paused ALWAYS blocked
        assert!(sanitize_keystroke_event(100, b'C' as u16, KEY_MOD_CTRL, false, true, false).is_none());
        // Plain letters / Shift+letter blocked (prevents password capture)
        assert!(sanitize_keystroke_event(100, b'A' as u16, 0, false, false, false).is_none());
        assert!(sanitize_keystroke_event(100, b'A' as u16, KEY_MOD_SHIFT, false, false, false).is_none());
        assert!(sanitize_keystroke_event(100, b'5' as u16, 0, false, false, false).is_none());

        // Real shortcuts pass with platform-appropriate labels
        let win_copy =
            sanitize_keystroke_event(250, b'C' as u16, KEY_MOD_CTRL, false, false, false).unwrap();
        assert_eq!(win_copy.label, "Ctrl + C");
        assert_eq!(win_copy.duration_ms, DEFAULT_KEYSTROKE_BADGE_DURATION_MS);

        let mac_cmd = sanitize_keystroke_event(
            300,
            b'K' as u16,
            KEY_MOD_META | KEY_MOD_SHIFT,
            false,
            false,
            true,
        )
        .unwrap();
        assert_eq!(mac_cmd.label, "⇧ ⌘ K");

        // Function & action keys pass
        let esc = sanitize_keystroke_event(400, 0x1B, 0, false, false, false).unwrap();
        assert_eq!(esc.label, "Esc");
        let f5 = sanitize_keystroke_event(500, 0x74, 0, false, false, false).unwrap();
        assert_eq!(f5.label, "F5");
    }

    #[test]
    fn repeat_filter_separates_physical_and_extended_keys() {
        let mut filter = KeystrokeRepeatFilter::new();
        assert!(filter.on_key_down(0x0D, false)); // Main Enter
        assert!(!filter.on_key_down(0x0D, false)); // Auto-repeat suppressed
        assert!(filter.on_key_down(0x0D, true)); // Numpad Enter (extended) allowed
        filter.on_key_up(0x0D, false);
        assert!(filter.on_key_down(0x0D, false)); // Fresh press after release
    }

    #[test]
    fn settings_roundtrip_and_sidecar_io() {
        let mut doc = create_empty_document("ks", "Keys", "2026-12-28T00:00:00Z");
        assert!(!read_keystroke_settings(&doc).show_keystrokes);

        let custom = KeystrokeOverlaySettings {
            show_keystrokes: true,
            position: KeystrokePosition::TopRight,
            size: KeystrokeSize::Large,
            theme: KeystrokeTheme::Glass,
        };
        write_keystroke_settings(&mut doc, &custom);
        assert_eq!(read_keystroke_settings(&doc), custom);

        let dir = std::env::temp_dir().join(format!("os_keys_test_{}", next_unique_id("k")));
        fs::create_dir_all(&dir).unwrap();
        let video = dir.join("rec.mp4");
        fs::write(&video, b"mp4").unwrap();
        let track = KeystrokeTrack {
            version: KEYSTROKES_SIDECAR_VERSION,
            platform: "windows".into(),
            events: vec![
                KeystrokeEvent {
                    t_ms: 2000,
                    duration_ms: 1300,
                    vk: b'V' as u16,
                    modifiers: KEY_MOD_CTRL,
                    label: "Ctrl + V".into(),
                },
                KeystrokeEvent {
                    t_ms: 1000,
                    duration_ms: 1300,
                    vk: b'C' as u16,
                    modifiers: KEY_MOD_CTRL,
                    label: "Ctrl + C".into(),
                },
            ],
        };
        assert!(write_keystrokes_sidecar(&video, &track).unwrap());
        let loaded = read_keystrokes_sidecar(&video).unwrap();
        assert_eq!(loaded.events.len(), 2);
        assert_eq!(loaded.events[0].label, "Ctrl + C");
        assert_eq!(loaded.events[1].label, "Ctrl + V");

        let clip = AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(5.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 5.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "take".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        };
        let badges = project_keystrokes_for_visible_clips(&[clip], &[(0, &loaded)]);
        assert_eq!(badges.len(), 2);
        // First badge [1.0..2.3] was trimmed to [1.0..2.0] when Ctrl+V arrived at 2.0s.
        assert!((badges[0].start_sec - 1.0).abs() < 1e-6);
        assert!((badges[0].end_sec - 2.0).abs() < 1e-6);
        assert!((badges[1].start_sec - 2.0).abs() < 1e-6);
        assert!((badges[1].end_sec - 3.3).abs() < 1e-6);

        let _ = fs::remove_dir_all(&dir);
    }
}

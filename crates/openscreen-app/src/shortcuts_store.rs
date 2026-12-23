//! Rebindable editor keyboard shortcuts persisted to `<config_dir>/shortcuts.json`.
//!
//! Stores canonical virtual-key codes (`vk`) for backwards compatibility with existing
//! `shortcuts.json` files while exposing portable [`KeyCode`] conversion and OS-aware
//! keycap formatting (`Cmd` on macOS, `Ctrl` on Windows/Linux).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use openscreen_core::store::write_file_atomic;

const SHORTCUTS_FILE: &str = "shortcuts.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShortcutActionId {
    ToggleRecording,
    AddZoom,
    AddTrim,
    AddSpeed,
    AddAnnotation,
    AddAudio,
    #[serde(alias = "splitClip", alias = "addCameraFullscreen")]
    ChangeLayout,
    RecordVoiceover,
    VolumeMode,
    Duplicate,
    PlayPause,
    Copy,
    Paste,
}

impl ShortcutActionId {
    pub fn all() -> &'static [ShortcutActionId] {
        &[
            Self::ToggleRecording,
            Self::AddZoom,
            Self::AddTrim,
            Self::AddSpeed,
            Self::ChangeLayout,
            Self::AddAnnotation,
            Self::AddAudio,
            Self::RecordVoiceover,
            Self::VolumeMode,
            Self::Duplicate,
            Self::PlayPause,
            Self::Copy,
            Self::Paste,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ToggleRecording => "Open App",
            Self::AddZoom => "Add Zoom",
            Self::AddTrim => "Add Trim",
            Self::AddSpeed => "Add Speed",
            Self::ChangeLayout => "Change layout here",
            Self::AddAnnotation => "Add Annotation",
            Self::AddAudio => "Import music or sound effects",
            // Keep the stored binding readable in existing profiles.
            Self::RecordVoiceover => "Open Transcript",
            Self::VolumeMode => "Adjust volume on the timeline",
            Self::Duplicate => "Duplicate Selected",
            Self::PlayPause => "Play / Pause",
            Self::Copy => "Copy Selected",
            Self::Paste => "Paste",
        }
    }
}

/// Portable logical key representation mapped losslessly to/from `ShortcutBinding::vk`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum KeyCode {
    Space,
    Left,
    Up,
    Right,
    Down,
    Backspace,
    Delete,
    Enter,
    Escape,
    Function(u8),
    Char(char),
    Raw(u16),
}

impl KeyCode {
    pub fn from_vk(vk: u16) -> Self {
        match vk {
            0x20 => Self::Space,
            0x25 => Self::Left,
            0x26 => Self::Up,
            0x27 => Self::Right,
            0x28 => Self::Down,
            0x08 => Self::Backspace,
            0x2E => Self::Delete,
            0x0D => Self::Enter,
            0x1B => Self::Escape,
            0x70..=0x7B => Self::Function((vk - 0x70 + 1) as u8),
            0x30..=0x39 | 0x41..=0x5A => Self::Char((vk as u8) as char),
            other => Self::Raw(other),
        }
    }

    pub fn to_vk(self) -> u16 {
        match self {
            Self::Space => 0x20,
            Self::Left => 0x25,
            Self::Up => 0x26,
            Self::Right => 0x27,
            Self::Down => 0x28,
            Self::Backspace => 0x08,
            Self::Delete => 0x2E,
            Self::Enter => 0x0D,
            Self::Escape => 0x1B,
            Self::Function(n) if (1..=12).contains(&n) => 0x70 + (n as u16 - 1),
            Self::Function(n) => n as u16,
            Self::Char(ch) => ch.to_ascii_uppercase() as u16,
            Self::Raw(v) => v,
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Space => "Space".to_owned(),
            Self::Left => "Left".to_owned(),
            Self::Up => "Up".to_owned(),
            Self::Right => "Right".to_owned(),
            Self::Down => "Down".to_owned(),
            Self::Backspace => "Backspace".to_owned(),
            Self::Delete => "Delete".to_owned(),
            Self::Enter => "Enter".to_owned(),
            Self::Escape => "Esc".to_owned(),
            Self::Function(n) => format!("F{n}"),
            Self::Char(c) => c.to_ascii_uppercase().to_string(),
            Self::Raw(other) => format!("Key({other:#x})"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutBinding {
    pub vk: u16,
    /// Primary command modifier (`Ctrl` on Windows/Linux, `Cmd` on macOS).
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

impl ShortcutBinding {
    pub fn from_key_code(key: KeyCode, primary_mod: bool, shift: bool, alt: bool) -> Self {
        Self {
            vk: key.to_vk(),
            ctrl: primary_mod,
            shift,
            alt,
        }
    }

    pub fn key_code(&self) -> KeyCode {
        KeyCode::from_vk(self.vk)
    }

    pub fn format_keycap_for_os(&self, is_macos: bool) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push(if is_macos {
                "Cmd".to_owned()
            } else {
                "Ctrl".to_owned()
            });
        }
        if self.shift {
            parts.push("Shift".to_owned());
        }
        if self.alt {
            parts.push(if is_macos {
                "Option".to_owned()
            } else {
                "Alt".to_owned()
            });
        }
        parts.push(self.key_code().label());
        parts.join(" + ")
    }

    pub fn format_keycap(&self) -> String {
        self.format_keycap_for_os(cfg!(target_os = "macos"))
    }
}

/// Read-only fixed editor shortcuts shown in the Shortcuts dialog (`F7-3`).
pub const FIXED_SHORTCUTS: &[(&str, &str)] = &[
    ("Undo", "Ctrl + Z"),
    ("Redo", "Ctrl + Shift + Z / Ctrl + Y"),
    ("Save Project", "Ctrl + S"),
    ("Save Project As", "Ctrl + Shift + S"),
    ("Open Project", "Ctrl + O"),
    ("Delete Selected", "Delete / Backspace"),
    ("Cancel / Deselect", "Esc"),
    ("Step Frame", "Left / Right"),
    ("Pan Timeline", "Shift + Scroll"),
    ("Zoom Timeline", "Ctrl + Scroll"),
];

/// Returns the fixed shortcut name if `binding` collides with a non-rebindable built-in shortcut (`F7-2`).
pub fn fixed_shortcut_conflict_label(binding: ShortcutBinding) -> Option<&'static str> {
    match (binding.ctrl, binding.shift, binding.alt, binding.vk) {
        (true, false, false, 0x5A) => Some("Undo (Ctrl + Z)"),
        (true, false, false, 0x4D) => Some("Transcript microphone (Ctrl + M)"),
        (true, true, false, 0x5A) | (true, false, false, 0x59) => Some("Redo"),
        (true, false, false, 0x53) => Some("Save Project (Ctrl + S)"),
        (true, true, false, 0x53) => Some("Save Project As (Ctrl + Shift + S)"),
        (true, false, false, 0x4F) => Some("Open Project (Ctrl + O)"),
        (false, false, false, 0x2E) | (false, false, false, 0x08) => {
            Some("Delete Selected (Delete / Backspace)")
        }
        (false, false, false, 0x1B) => Some("Cancel / Deselect (Esc)"),
        (false, false, false, 0x25) | (false, false, false, 0x27) => {
            Some("Step Frame (Left / Right)")
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutMap {
    pub bindings: BTreeMap<ShortcutActionId, ShortcutBinding>,
}

impl Default for ShortcutMap {
    fn default() -> Self {
        Self::default_bindings()
    }
}

impl ShortcutMap {
    pub fn default_bindings() -> Self {
        let mut bindings = BTreeMap::new();
        bindings.insert(
            ShortcutActionId::ToggleRecording,
            ShortcutBinding {
                vk: b'O' as u16,
                ctrl: true,
                shift: true,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::AddZoom,
            ShortcutBinding {
                vk: b'Z' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::AddTrim,
            ShortcutBinding {
                vk: b'T' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::AddSpeed,
            ShortcutBinding {
                vk: b'S' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::ChangeLayout,
            ShortcutBinding {
                vk: b'C' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::AddAnnotation,
            ShortcutBinding {
                vk: b'A' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::AddAudio,
            ShortcutBinding {
                vk: b'M' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::RecordVoiceover,
            ShortcutBinding {
                vk: b'V' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::VolumeMode,
            ShortcutBinding {
                vk: b'L' as u16,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::Duplicate,
            ShortcutBinding {
                vk: b'D' as u16,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::PlayPause,
            ShortcutBinding {
                vk: 0x20,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::Copy,
            ShortcutBinding {
                vk: b'C' as u16,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            ShortcutActionId::Paste,
            ShortcutBinding {
                vk: b'V' as u16,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        Self { bindings }
    }

    pub fn file_path(config_dir: &Path) -> PathBuf {
        config_dir.join(SHORTCUTS_FILE)
    }

    pub fn load(config_dir: &Path) -> Self {
        let mut defaults = Self::default_bindings();
        let Ok(raw) = fs::read_to_string(Self::file_path(config_dir)) else {
            return defaults;
        };
        if let Ok(parsed) = serde_json::from_str::<ShortcutMap>(&raw) {
            for (k, v) in parsed.bindings {
                defaults.bindings.insert(k, v);
            }
            // Migrate stale pre-Round-5 rotated defaults (`ChangeLayout=M, AddAnnotation=C, AddAudio=A`)
            // back to v2.5.0 canonical defaults (`C, A, M`) without clobbering genuine user rebinds.
            let plain = |ch: u8| ShortcutBinding {
                vk: ch as u16,
                ctrl: false,
                shift: false,
                alt: false,
            };
            if defaults.bindings.get(&ShortcutActionId::ChangeLayout) == Some(&plain(b'M'))
                && defaults.bindings.get(&ShortcutActionId::AddAnnotation) == Some(&plain(b'C'))
                && defaults.bindings.get(&ShortcutActionId::AddAudio) == Some(&plain(b'A'))
            {
                defaults
                    .bindings
                    .insert(ShortcutActionId::ChangeLayout, plain(b'C'));
                defaults
                    .bindings
                    .insert(ShortcutActionId::AddAnnotation, plain(b'A'));
                defaults
                    .bindings
                    .insert(ShortcutActionId::AddAudio, plain(b'M'));
                let _ = defaults.save(config_dir);
            }
        }
        defaults
    }

    pub fn save(&self, config_dir: &Path) -> Result<()> {
        fs::create_dir_all(config_dir)?;
        let json = serde_json::to_string_pretty(self)?;
        write_file_atomic(&Self::file_path(config_dir), json.as_bytes())?;
        Ok(())
    }

    /// Rebind `action` to `binding`, swapping with any existing action that held the same combo.
    pub fn rebind(&mut self, action: ShortcutActionId, binding: ShortcutBinding) {
        let prev = self.bindings.get(&action).copied();
        let conflict = self
            .bindings
            .iter()
            .find(|&(k, v)| *k != action && *v == binding)
            .map(|(k, _)| *k);
        if let Some(other) = conflict {
            if let Some(old_bind) = prev {
                self.bindings.insert(other, old_bind);
            } else {
                self.bindings.remove(&other);
            }
        }
        self.bindings.insert(action, binding);
    }

    /// Find another configurable action currently using `binding` (`F7-2`).
    pub fn find_conflict(
        &self,
        action: ShortcutActionId,
        binding: ShortcutBinding,
    ) -> Option<ShortcutActionId> {
        self.bindings
            .iter()
            .find(|&(k, v)| *k != action && *v == binding)
            .map(|(k, _)| *k)
    }

    /// Whether `action` differs from its canonical default binding (`F7-3`).
    pub fn is_modified(&self, action: ShortcutActionId) -> bool {
        let def = Self::default_bindings();
        self.binding_for(action) != def.binding_for(action)
    }

    /// Reset a single action back to its canonical default binding (`F7-3`).
    pub fn reset_action(&mut self, action: ShortcutActionId) {
        let def = Self::default_bindings();
        if let Some(b) = def.bindings.get(&action).copied() {
            self.bindings.insert(action, b);
        }
    }

    pub fn reset_defaults(&mut self) {
        *self = Self::default_bindings();
    }

    pub fn binding_for(&self, action: ShortcutActionId) -> ShortcutBinding {
        self.bindings
            .get(&action)
            .copied()
            .unwrap_or_else(|| Self::default_bindings().bindings[&action])
    }

    pub fn match_keydown(
        &self,
        vk: u16,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> Option<ShortcutActionId> {
        self.bindings
            .iter()
            .find(|(_, b)| b.vk == vk && b.ctrl == ctrl && b.shift == shift && b.alt == alt)
            .map(|(act, _)| *act)
    }

    pub fn match_key_code(
        &self,
        key: KeyCode,
        primary_mod: bool,
        shift: bool,
        alt: bool,
    ) -> Option<ShortcutActionId> {
        self.match_keydown(key.to_vk(), primary_mod, shift, alt)
    }

    /// Return the human-readable label of a non-rebindable fixed editor shortcut that conflicts
    /// with `binding`, or `None` when the combo is free to bind.
    pub fn fixed_conflict_label(binding: ShortcutBinding) -> Option<&'static str> {
        match (binding.ctrl, binding.shift, binding.alt, binding.vk) {
            (true, false, false, 0x5A) => Some("Undo (Ctrl/Cmd + Z)"),
            (true, false, false, 0x4D) => Some("Transcript microphone (Ctrl/Cmd + M)"),
            (true, true, false, 0x5A) | (true, false, false, 0x59) => {
                Some("Redo (Ctrl/Cmd + Shift + Z / Ctrl/Cmd + Y)")
            }
            (true, false, false, 0x53) => Some("Save Project (Ctrl/Cmd + S)"),
            (true, true, false, 0x53) => Some("Save Project As (Ctrl/Cmd + Shift + S)"),
            (true, false, false, 0x4F) => Some("Open Project (Ctrl/Cmd + O)"),
            (false, false, false, 0x2E) | (false, false, false, 0x08) => {
                Some("Delete Selected (Delete / Backspace)")
            }
            (false, false, false, 0x1B) => Some("Cancel / Deselect (Esc)"),
            (false, false, false, 0x25) | (false, false, false, 0x27) => {
                Some("Step Frame (Left / Right)")
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_persist_rebind_and_reset_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_shortcuts_test_{}",
            openscreen_core::store::next_unique_id("sc")
        ));
        let mut map = ShortcutMap::default_bindings();
        let custom = ShortcutBinding {
            vk: b'K' as u16,
            ctrl: true,
            shift: false,
            alt: false,
        };
        map.rebind(ShortcutActionId::AddZoom, custom);
        assert_eq!(
            map.match_keydown(b'K' as u16, true, false, false),
            Some(ShortcutActionId::AddZoom)
        );
        assert_eq!(
            map.match_key_code(KeyCode::Char('k'), true, false, false),
            Some(ShortcutActionId::AddZoom)
        );
        assert_eq!(
            map.binding_for(ShortcutActionId::AddZoom)
                .format_keycap_for_os(false),
            "Ctrl + K"
        );
        assert_eq!(
            map.binding_for(ShortcutActionId::AddZoom)
                .format_keycap_for_os(true),
            "Cmd + K"
        );

        map.save(&dir).unwrap();
        let reloaded = ShortcutMap::load(&dir);
        assert_eq!(reloaded.binding_for(ShortcutActionId::AddZoom), custom);

        let mut reset_map = reloaded;
        reset_map.reset_defaults();
        assert_eq!(
            reset_map.binding_for(ShortcutActionId::AddZoom).format_keycap(),
            "Z"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_pre_round5_rotated_defaults_migrate_to_canonical_cam() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_shortcuts_mig_{}",
            openscreen_core::store::next_unique_id("mig")
        ));
        let plain = |ch: u8| ShortcutBinding {
            vk: ch as u16,
            ctrl: false,
            shift: false,
            alt: false,
        };
        let mut stale = ShortcutMap::default_bindings();
        stale
            .bindings
            .insert(ShortcutActionId::ChangeLayout, plain(b'M'));
        stale
            .bindings
            .insert(ShortcutActionId::AddAnnotation, plain(b'C'));
        stale
            .bindings
            .insert(ShortcutActionId::AddAudio, plain(b'A'));
        stale.save(&dir).unwrap();

        let migrated = ShortcutMap::load(&dir);
        assert_eq!(
            migrated
                .binding_for(ShortcutActionId::ChangeLayout)
                .format_keycap(),
            "C"
        );
        assert_eq!(
            migrated
                .binding_for(ShortcutActionId::AddAnnotation)
                .format_keycap(),
            "A"
        );
        assert_eq!(
            migrated.binding_for(ShortcutActionId::AddAudio).format_keycap(),
            "M"
        );

        // Verify migrated bindings were persisted back to disk
        let raw = fs::read_to_string(ShortcutMap::file_path(&dir)).unwrap();
        let parsed: ShortcutMap = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            parsed.binding_for(ShortcutActionId::ChangeLayout),
            plain(b'C')
        );
        // Verify legacy `splitClip` and `addCameraFullscreen` JSON keys deserialize losslessly
        let legacy_json = r#"{"bindings":{"splitClip":{"vk":75,"ctrl":false,"shift":false,"alt":false}}}"#;
        let legacy_parsed: ShortcutMap = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(
            legacy_parsed
                .binding_for(ShortcutActionId::ChangeLayout)
                .format_keycap(),
            "K"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_label_conflicts_fixed_list_and_single_reset() {
        assert_eq!(ShortcutActionId::Duplicate.label(), "Duplicate Selected");
        assert!(FIXED_SHORTCUTS.len() >= 8);
        let ctrl_z = ShortcutBinding {
            vk: b'Z' as u16,
            ctrl: true,
            shift: false,
            alt: false,
        };
        assert!(fixed_shortcut_conflict_label(ctrl_z).is_some());

        let mut map = ShortcutMap::default_bindings();
        let t_key = map.binding_for(ShortcutActionId::AddTrim);
        assert_eq!(
            map.find_conflict(ShortcutActionId::AddZoom, t_key),
            Some(ShortcutActionId::AddTrim)
        );
        assert!(!map.is_modified(ShortcutActionId::AddZoom));
        map.rebind(ShortcutActionId::AddZoom, t_key);
        assert!(map.is_modified(ShortcutActionId::AddZoom));
        assert!(map.is_modified(ShortcutActionId::AddTrim));
        map.reset_action(ShortcutActionId::AddZoom);
        assert!(!map.is_modified(ShortcutActionId::AddZoom));
    }
}

//! Rebindable editor keyboard shortcuts persisted to `<config_dir>/shortcuts.json`.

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
    SplitClip,
    RecordVoiceover,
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
            Self::SplitClip,
            Self::AddAnnotation,
            Self::AddAudio,
            Self::RecordVoiceover,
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
            Self::SplitClip => "Change layout here",
            Self::AddAnnotation => "Add Annotation",
            Self::AddAudio => "Add Audio",
            Self::RecordVoiceover => "Record Voiceover",
            Self::Duplicate => "Delete Selected",
            Self::PlayPause => "Play / Pause",
            Self::Copy => "Copy Selected",
            Self::Paste => "Paste",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutBinding {
    pub vk: u16,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

impl ShortcutBinding {
    pub fn format_keycap(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_owned());
        }
        if self.shift {
            parts.push("Shift".to_owned());
        }
        if self.alt {
            parts.push("Alt".to_owned());
        }
        parts.push(vk_label(self.vk));
        parts.join(" + ")
    }
}

fn vk_label(vk: u16) -> String {
    match vk {
        0x20 => "Space".to_owned(),
        0x25 => "Left".to_owned(),
        0x26 => "Up".to_owned(),
        0x27 => "Right".to_owned(),
        0x28 => "Down".to_owned(),
        0x08 => "Backspace".to_owned(),
        0x2E => "Delete".to_owned(),
        0x0D => "Enter".to_owned(),
        0x70..=0x7B => format!("F{}", vk - 0x70 + 1),
        0x30..=0x39 | 0x41..=0x5A => ((vk as u8) as char).to_string(),
        other => format!("Key({other:#x})"),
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
            ShortcutBinding { vk: b'O' as u16, ctrl: true, shift: true, alt: false },
        );
        bindings.insert(
            ShortcutActionId::AddZoom,
            ShortcutBinding { vk: b'Z' as u16, ctrl: false, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::AddTrim,
            ShortcutBinding { vk: b'T' as u16, ctrl: false, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::AddSpeed,
            ShortcutBinding { vk: b'S' as u16, ctrl: false, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::SplitClip,
            ShortcutBinding { vk: b'C' as u16, ctrl: false, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::AddAnnotation,
            ShortcutBinding { vk: b'A' as u16, ctrl: false, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::AddAudio,
            ShortcutBinding { vk: b'M' as u16, ctrl: false, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::RecordVoiceover,
            ShortcutBinding { vk: b'V' as u16, ctrl: false, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::Duplicate,
            ShortcutBinding { vk: b'D' as u16, ctrl: true, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::PlayPause,
            ShortcutBinding { vk: 0x20, ctrl: false, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::Copy,
            ShortcutBinding { vk: b'C' as u16, ctrl: true, shift: false, alt: false },
        );
        bindings.insert(
            ShortcutActionId::Paste,
            ShortcutBinding { vk: b'V' as u16, ctrl: true, shift: false, alt: false },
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
            // Migrate stale pre-Round-5 rotated defaults (`SplitClip=M, AddAnnotation=C, AddAudio=A`)
            // back to v2.5.0 canonical defaults (`C, A, M`) without clobbering genuine user rebinds.
            let plain = |ch: u8| ShortcutBinding {
                vk: ch as u16,
                ctrl: false,
                shift: false,
                alt: false,
            };
            if defaults.bindings.get(&ShortcutActionId::SplitClip) == Some(&plain(b'M'))
                && defaults.bindings.get(&ShortcutActionId::AddAnnotation) == Some(&plain(b'C'))
                && defaults.bindings.get(&ShortcutActionId::AddAudio) == Some(&plain(b'A'))
            {
                defaults.bindings.insert(ShortcutActionId::SplitClip, plain(b'C'));
                defaults.bindings.insert(ShortcutActionId::AddAnnotation, plain(b'A'));
                defaults.bindings.insert(ShortcutActionId::AddAudio, plain(b'M'));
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

    pub fn reset_defaults(&mut self) {
        *self = Self::default_bindings();
    }

    pub fn binding_for(&self, action: ShortcutActionId) -> ShortcutBinding {
        self.bindings
            .get(&action)
            .copied()
            .unwrap_or_else(|| Self::default_bindings().bindings[&action])
    }

    pub fn match_keydown(&self, vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<ShortcutActionId> {
        self.bindings
            .iter()
            .find(|(_, b)| b.vk == vk && b.ctrl == ctrl && b.shift == shift && b.alt == alt)
            .map(|(act, _)| *act)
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
        assert_eq!(map.match_keydown(b'K' as u16, true, false, false), Some(ShortcutActionId::AddZoom));
        assert_eq!(map.binding_for(ShortcutActionId::AddZoom).format_keycap(), "Ctrl + K");

        map.save(&dir).unwrap();
        let reloaded = ShortcutMap::load(&dir);
        assert_eq!(reloaded.binding_for(ShortcutActionId::AddZoom), custom);

        let mut reset_map = reloaded;
        reset_map.reset_defaults();
        assert_eq!(reset_map.binding_for(ShortcutActionId::AddZoom).format_keycap(), "Z");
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
        stale.bindings.insert(ShortcutActionId::SplitClip, plain(b'M'));
        stale.bindings.insert(ShortcutActionId::AddAnnotation, plain(b'C'));
        stale.bindings.insert(ShortcutActionId::AddAudio, plain(b'A'));
        stale.save(&dir).unwrap();

        let migrated = ShortcutMap::load(&dir);
        assert_eq!(migrated.binding_for(ShortcutActionId::SplitClip).format_keycap(), "C");
        assert_eq!(migrated.binding_for(ShortcutActionId::AddAnnotation).format_keycap(), "A");
        assert_eq!(migrated.binding_for(ShortcutActionId::AddAudio).format_keycap(), "M");

        // Verify migrated bindings were persisted back to disk
        let raw = fs::read_to_string(ShortcutMap::file_path(&dir)).unwrap();
        let parsed: ShortcutMap = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.binding_for(ShortcutActionId::SplitClip), plain(b'C'));
        let _ = fs::remove_dir_all(&dir);
    }
}

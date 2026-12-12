//! Disk-persisted Style Presets CRUD matching `src/lib/ai-edition/stylePresets.ts`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::ui_model::{
    CamAnchorKind, CamBackgroundMode, CamLayoutPreset, CamMaskShape, EditorPilotState,
    FrameStyleKind, FrameThemeKind, ShadowLevelKind, WallpaperMotionKind, STUDIO_PRESETS,
};

const PRESETS_DIR_NAME: &str = "style-presets";
const DEFAULT_PRESET_FILE: &str = "style-preset-default.txt";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StylePresetAppearance {
    pub wallpaper_value: String,
    pub wallpaper_motion: WallpaperMotionKind,
    pub bg_blur_pct: f32,
    pub aspect_ratio: String,
    pub frame_style: FrameStyleKind,
    pub frame_theme: FrameThemeKind,
    pub shadow_level: ShadowLevelKind,
    pub padding_pct: f32,
    pub roundness_px: f32,
    pub motion_blur_pct: f32,
    pub cam_preset: CamLayoutPreset,
    pub cam_shape: CamMaskShape,
    pub cam_anchor: CamAnchorKind,
    pub cam_size_pct: f32,
    pub cam_bg_mode: CamBackgroundMode,
    pub cam_shadow: ShadowLevelKind,
    pub cursor_theme: String,
    pub cursor_size: f32,
    pub cursor_smooth: bool,
    pub cursor_3d: bool,
    pub click_bounce: bool,
    #[serde(default)]
    pub click_impact: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PresetInlineMode {
    #[default]
    Idle,
    Create,
    Rename(String),
}

impl StylePresetAppearance {
    pub fn from_state(state: &EditorPilotState) -> Self {
        Self {
            wallpaper_value: state.wallpaper_value.clone(),
            wallpaper_motion: state.wallpaper_motion,
            bg_blur_pct: state.bg_blur_pct,
            aspect_ratio: state.aspect_ratio.clone(),
            frame_style: state.frame_style,
            frame_theme: state.frame_theme,
            shadow_level: state.shadow_level,
            padding_pct: state.padding_pct,
            roundness_px: state.roundness_px,
            motion_blur_pct: state.motion_blur_pct,
            cam_preset: state.cam_layout_preset,
            cam_shape: state.cam_mask_shape,
            cam_anchor: state.cam_anchor,
            cam_size_pct: state.cam_size_pct,
            cam_bg_mode: state.cam_bg_mode,
            cam_shadow: state.cam_shadow_level,
            cursor_theme: state.cursor_theme.to_owned(),
            cursor_size: state.cursor_size_pct,
            cursor_smooth: state.cursor_smoothing,
            cursor_3d: state.cursor_3d,
            click_bounce: state.cursor_click_bounce,
            click_impact: state.click_impact,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StylePresetEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub default_for_new: bool,
    pub appearance: StylePresetAppearance,
}

pub fn sanitize_preset_name(raw: &str) -> Result<String> {
    let clean: String = raw
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect::<String>()
        .trim()
        .to_owned();
    if clean.is_empty() {
        bail!("Preset name is required");
    }
    Ok(clean)
}

fn slug_for_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch == ' ' || ch == '-' || ch == '_') && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "preset".to_owned()
    } else {
        out
    }
}

pub fn builtin_style_presets() -> Vec<StylePresetEntry> {
    STUDIO_PRESETS
        .iter()
        .enumerate()
        .map(|(i, spec)| StylePresetEntry {
            id: format!("builtin_{i}"),
            name: spec.label.to_owned(),
            builtin: true,
            default_for_new: false,
            appearance: StylePresetAppearance {
                wallpaper_value: spec.wallpaper.to_owned(),
                wallpaper_motion: WallpaperMotionKind::None,
                bg_blur_pct: 12.0,
                aspect_ratio: spec.ratio.to_owned(),
                frame_style: spec.frame,
                frame_theme: FrameThemeKind::Dark,
                shadow_level: spec.shadow,
                padding_pct: spec.padding_pct,
                roundness_px: spec.roundness_px,
                motion_blur_pct: 20.0,
                cam_preset: CamLayoutPreset::PictureInPicture,
                cam_shape: CamMaskShape::Square,
                cam_anchor: CamAnchorKind::BottomRight,
                cam_size_pct: 24.0,
                cam_bg_mode: CamBackgroundMode::None,
                cam_shadow: ShadowLevelKind::Medium,
                cursor_theme: "default".to_owned(),
                cursor_size: 100.0,
                cursor_smooth: true,
                cursor_3d: false,
                click_bounce: true,
                click_impact: false,
            },
        })
        .collect()
}

pub struct StylePresetStore {
    config_dir: PathBuf,
}

impl StylePresetStore {
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
        }
    }

    pub fn presets_dir(&self) -> PathBuf {
        self.config_dir.join(PRESETS_DIR_NAME)
    }

    pub fn default_preset_id(&self) -> Option<String> {
        fs::read_to_string(self.config_dir.join(DEFAULT_PRESET_FILE))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    pub fn set_default_for_new(&self, id: Option<&str>) -> Result<()> {
        fs::create_dir_all(&self.config_dir)?;
        let path = self.config_dir.join(DEFAULT_PRESET_FILE);
        match id {
            Some(v) if !v.trim().is_empty() => fs::write(path, v.trim().as_bytes())?,
            _ => {
                if path.exists() {
                    fs::remove_file(path)?;
                }
            }
        }
        Ok(())
    }

    pub fn list(&self) -> Vec<StylePresetEntry> {
        let def_id = self.default_preset_id();
        let mut all = builtin_style_presets();
        let dir = self.presets_dir();
        let mut custom = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                if let Ok(raw) = fs::read_to_string(&p) {
                    if let Ok(mut parsed) = serde_json::from_str::<StylePresetEntry>(&raw) {
                        parsed.builtin = false;
                        custom.push(parsed);
                    }
                }
            }
        }
        custom.sort_by_key(|a| a.name.to_lowercase());
        all.extend(custom);
        for item in &mut all {
            item.default_for_new = def_id.as_deref() == Some(item.id.as_str());
        }
        all
    }

    pub fn create(&self, raw_name: &str, appearance: StylePresetAppearance) -> Result<StylePresetEntry> {
        let name = sanitize_preset_name(raw_name)?;
        let existing = self.list();
        if existing
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&name))
        {
            bail!("A preset named \"{name}\" already exists");
        }
        fs::create_dir_all(self.presets_dir())?;
        let base = slug_for_name(&name);
        let mut id = format!("user_{base}");
        let mut n = 2usize;
        while existing.iter().any(|p| p.id == id) || self.preset_path(&id).exists() {
            id = format!("user_{base}_{n}");
            n += 1;
        }
        let entry = StylePresetEntry {
            id,
            name,
            builtin: false,
            default_for_new: false,
            appearance,
        };
        fs::write(
            self.preset_path(&entry.id),
            serde_json::to_string_pretty(&entry)?,
        )
        .with_context(|| format!("failed to write preset {}", entry.id))?;
        Ok(entry)
    }

    pub fn rename(&self, id: &str, raw_name: &str) -> Result<StylePresetEntry> {
        let name = sanitize_preset_name(raw_name)?;
        let existing = self.list();
        if existing
            .iter()
            .any(|p| p.id != id && p.name.eq_ignore_ascii_case(&name))
        {
            bail!("A preset named \"{name}\" already exists");
        }
        let path = self.preset_path(id);
        let raw = fs::read_to_string(&path).context("Preset not found")?;
        let mut entry: StylePresetEntry = serde_json::from_str(&raw)?;
        entry.name = name;
        entry.builtin = false;
        fs::write(&path, serde_json::to_string_pretty(&entry)?)?;
        Ok(entry)
    }

    pub fn update(&self, id: &str, appearance: StylePresetAppearance) -> Result<StylePresetEntry> {
        let path = self.preset_path(id);
        let raw = fs::read_to_string(&path).context("Preset not found")?;
        let mut entry: StylePresetEntry = serde_json::from_str(&raw)?;
        entry.appearance = appearance;
        fs::write(&path, serde_json::to_string_pretty(&entry)?)?;
        Ok(entry)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let path = self.preset_path(id);
        if path.exists() {
            fs::remove_file(&path)?;
        }
        if self.default_preset_id().as_deref() == Some(id) {
            self.set_default_for_new(None)?;
        }
        Ok(())
    }

    fn preset_path(&self, id: &str) -> PathBuf {
        self.presets_dir().join(format!("{id}.json"))
    }
}

pub fn preset_dir_or_fallback(config_dir: &Path) -> PathBuf {
    let dir = StylePresetStore::new(config_dir).presets_dir();
    if let Err(err) = fs::create_dir_all(&dir) {
        eprintln!("[presets_store] create dir {} failed: {err}", dir.display());
    }
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;
    use crate::ui_model::create_demo_project_document;
    use openscreen_core::store::next_unique_id;

    #[test]
    fn style_presets_crud_create_rename_update_default_delete() {
        let dir = std::env::temp_dir().join(format!("os_presets_{}", next_unique_id("p")));
        let store = StylePresetStore::new(&dir);
        let state = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        let app = StylePresetAppearance::from_state(&state);

        let created = store.create("My Studio Look", app.clone()).unwrap();
        assert!(!created.builtin);
        assert_eq!(created.name, "My Studio Look");
        assert!(store.create("my studio look", app.clone()).is_err());

        let renamed = store.rename(&created.id, "Client Brand").unwrap();
        assert_eq!(renamed.name, "Client Brand");

        let mut updated_app = app;
        updated_app.padding_pct = 25.0;
        let updated = store.update(&created.id, updated_app).unwrap();
        assert!((updated.appearance.padding_pct - 25.0).abs() < 1e-5);

        store.set_default_for_new(Some(&created.id)).unwrap();
        let list = store.list();
        assert!(list.iter().any(|p| p.id == created.id && p.default_for_new));

        store.delete(&created.id).unwrap();
        assert!(store.default_preset_id().is_none());
        assert!(!store.list().iter().any(|p| p.id == created.id));
        let _ = fs::remove_dir_all(&dir);
    }
}

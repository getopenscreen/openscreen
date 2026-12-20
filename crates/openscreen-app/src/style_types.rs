//! Cross-platform editor style enums and curated Studio presets.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BgTabKind {
    Image,
    Gradient,
    Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameStyleKind {
    None,
    Window,
    Browser,
    Laptop,
    Phone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameThemeKind {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WallpaperMotionKind {
    None,
    Drift,
    Aurora,
    Waves,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShadowLevelKind {
    None,
    Light,
    Medium,
    Strong,
}

impl ShadowLevelKind {
    /// Canonical v2.5 shadow intensity (`0.0 / 0.3 / 0.6 / 0.9`).
    pub const fn intensity(self) -> f64 {
        match self {
            Self::None => 0.0,
            Self::Light => 0.3,
            Self::Medium => 0.6,
            Self::Strong => 0.9,
        }
    }

    /// Map a numeric shadow intensity back to the nearest canonical level.
    pub fn from_intensity(value: f64) -> Self {
        if !value.is_finite() || value <= 0.15 {
            Self::None
        } else if value <= 0.45 {
            Self::Light
        } else if value <= 0.75 {
            Self::Medium
        } else {
            Self::Strong
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamCornerKind {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamLayoutPreset {
    PictureInPicture,
    DualFrame,
    VerticalStack,
    CameraOnly,
    NoWebcam,
}

impl CamLayoutPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PictureInPicture => "picture-in-picture",
            Self::DualFrame => "dual-frame",
            Self::VerticalStack => "vertical-stack",
            Self::CameraOnly => "camera-only",
            Self::NoWebcam => "no-webcam",
        }
    }

    pub fn from_key(raw: &str) -> Self {
        match raw {
            "dual-frame" => Self::DualFrame,
            "vertical-stack" => Self::VerticalStack,
            "camera-only" => Self::CameraOnly,
            "no-webcam" => Self::NoWebcam,
            _ => Self::PictureInPicture,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamMaskShape {
    Square,
    Rectangle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamAnchorKind {
    TopLeft,
    Top,
    TopRight,
    Left,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl CamAnchorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::Top => "top",
            Self::TopRight => "top-right",
            Self::Left => "left",
            Self::Right => "right",
            Self::BottomLeft => "bottom-left",
            Self::Bottom => "bottom",
            Self::BottomRight => "bottom-right",
        }
    }

    pub fn from_key(raw: &str) -> Self {
        match raw {
            "top-left" => Self::TopLeft,
            "top" => Self::Top,
            "top-right" => Self::TopRight,
            "left" => Self::Left,
            "right" => Self::Right,
            "bottom-left" => Self::BottomLeft,
            "bottom" => Self::Bottom,
            _ => Self::BottomRight,
        }
    }

    pub fn fractions(self) -> (f32, f32) {
        match self {
            Self::TopLeft => (0.0, 0.0),
            Self::Top => (0.5, 0.0),
            Self::TopRight => (1.0, 0.0),
            Self::Left => (0.0, 0.5),
            Self::Right => (1.0, 0.5),
            Self::BottomLeft => (0.0, 1.0),
            Self::Bottom => (0.5, 1.0),
            Self::BottomRight => (1.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamBackgroundMode {
    None,
    Transparent,
    Blur,
    Custom,
}

impl CamBackgroundMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Transparent => "transparent",
            Self::Blur => "blur",
            Self::Custom => "custom",
        }
    }

    pub fn from_key(raw: &str) -> Self {
        match raw {
            "transparent" => Self::Transparent,
            "blur" => Self::Blur,
            "custom" => Self::Custom,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioPresetSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub bg_tab: BgTabKind,
    pub wallpaper: &'static str,
    pub padding_pct: f32,
    pub roundness_px: f32,
    pub shadow: ShadowLevelKind,
    pub frame: FrameStyleKind,
    pub ratio: &'static str,
}

pub const STUDIO_PRESETS: &[StudioPresetSpec] = &[
    StudioPresetSpec {
        id: "clean_studio",
        label: "Clean Studio",
        bg_tab: BgTabKind::Image,
        wallpaper: "/wallpapers/wallpaper9.jpg",
        padding_pct: 59.0,
        roundness_px: 12.0,
        shadow: ShadowLevelKind::Medium,
        frame: FrameStyleKind::None,
        ratio: "Auto",
    },
    StudioPresetSpec {
        id: "warm_sunset",
        label: "Warm Sunset",
        bg_tab: BgTabKind::Image,
        wallpaper: "/wallpapers/wallpaper1.jpg",
        padding_pct: 48.0,
        roundness_px: 16.0,
        shadow: ShadowLevelKind::Strong,
        frame: FrameStyleKind::Window,
        ratio: "16:9",
    },
    StudioPresetSpec {
        id: "ocean_glass",
        label: "Ocean Glass",
        bg_tab: BgTabKind::Gradient,
        wallpaper: "linear-gradient(135deg, #3b82f6, #8b5cf6)",
        padding_pct: 42.0,
        roundness_px: 14.0,
        shadow: ShadowLevelKind::Medium,
        frame: FrameStyleKind::Browser,
        ratio: "16:9",
    },
    StudioPresetSpec {
        id: "minimal_frame",
        label: "Minimal Frame",
        bg_tab: BgTabKind::Color,
        wallpaper: "#18181b",
        padding_pct: 28.0,
        roundness_px: 8.0,
        shadow: ShadowLevelKind::Light,
        frame: FrameStyleKind::None,
        ratio: "16:10",
    },
    StudioPresetSpec {
        id: "social_vertical",
        label: "Social 9:16",
        bg_tab: BgTabKind::Gradient,
        wallpaper: "linear-gradient(135deg, #ec4899, #f97316)",
        padding_pct: 32.0,
        roundness_px: 16.0,
        shadow: ShadowLevelKind::Strong,
        frame: FrameStyleKind::Phone,
        ratio: "9:16",
    },
];

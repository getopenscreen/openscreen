//! Native Linux GTK4 + Libadwaita application for OpenScreen.
//!
//! Linked directly in-memory against `openscreen-core` and `openscreen-app` (zero FFI).

pub mod acp_ui;
pub mod ai_client;
pub mod audio;
pub mod capture;
pub mod compositor_bridge;
pub mod desktop;
pub mod exporter;
pub mod gpu_surface;
pub mod hyprland;
pub mod i18n;
pub mod icons;
pub mod secrets_linux;
pub mod stt_client;
pub mod theme;
pub mod ui_parity;
pub mod ui_state;
pub mod video_player;
pub mod webcam;
pub mod webcam_format;
pub mod widgets;

//! Native Linux GTK4 + Libadwaita application for OpenScreen.
//!
//! Linked directly in-memory against `openscreen-core` (zero FFI).

pub mod audio;
pub mod capture;
pub mod desktop;
pub mod gpu_surface;
pub mod i18n;
pub mod secrets_linux;
pub mod theme;
pub mod ui_state;
pub mod webcam;
pub mod widgets;

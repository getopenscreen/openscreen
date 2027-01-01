//! Cross-platform OpenScreen application services shared by native Windows, macOS, and Linux UIs.
//!
//! Strictly platform-portable (zero `windows` crate dependency):
//! - [`style_types`]: Studio style preset enums and built-in curated presets
//! - [`theme`]: Exact `v4.css` Dark/Light design tokens & 18-locale bundle loader
//! - [`lucide_data`]: Canonical Lucide v0.545.0 SVG icon vector geometry
//! - [`presets_store`]: Disk-persisted Style Presets CRUD
//! - [`shortcuts_store`]: Rebindable keyboard shortcuts with OS-aware keycap formatting
//! - [`settings_store`]: Persisted AI/STT/TTS/MCP/Recording settings & binary/model discovery
//! - [`chat_store`]: Multi-session AI chat history, compaction, and model listing
//! - [`transcript_ops`]: Transcript word stream, inline edit/trim, filler/silence cuts, translation
//! - [`mcp_runtime`]: Loopback HTTP/JSON-RPC MCP server lifecycle & CSPRNG bearer tokens
//! - [`acp_runtime`]: Unified cross-platform ACP chat orchestrator, harness discovery & managed install
//! - [`recordings_store`]: Recordings folder scanner, pure-Rust diagnostics ZIP, portable trash
//! - [`scene_assets`]: Portable scene wallpaper/clip/cursor/ONNX asset path resolution
//! - [`auto_zoom`]: Deterministic click-clustered auto-zoom planner (`zoom-suggestions.ts` parity)
//! - [`ffi`]: Pure C-ABI (`openscreen_app.h`) for macOS SwiftUI and external native consumers

pub mod acp_runtime;
pub mod aec_cache;
pub mod app_channel;
pub mod audio_report;
pub mod auto_zoom;
pub mod avatar_store;
pub mod catalogs;
pub mod chat_store;
pub mod clip_wave;
pub mod contact_sheet;
pub mod cursor_track;
pub use openscreen_core::take_sounds;
pub mod ffi;
pub mod file_actions;
pub mod frame_extract;
pub mod hud_bounds;
pub mod live_mix;
pub mod local_stt;
pub mod lucide_data;
pub mod mcp_runtime;
pub mod media_probe;
pub mod narration_generate;
pub mod narration_media;
pub mod narration_clips;
#[cfg(feature = "compositor-bridge")]
pub mod native_export;
#[cfg(feature = "compositor-bridge")]
pub use openscreen_compositor;
pub mod presets_store;
pub mod recordings_store;
pub mod scene_assets;
pub mod settings_store;
pub mod sharing;
pub mod shortcuts_store;
pub mod silence_detect;
pub mod style_types;
pub mod theme;
pub mod transcript_ops;
pub mod ui_spec;
pub mod updater;

//! Shared native core for OpenScreen.
//!
//! Phase 0 establishes the platform-independent domain core:
//! - [`document`]: `AxcutDocument` v9 SSOT, validation, and forward-only migrations (`v2..v8 -> v9`)
//! - [`timeline`]: `RAW virtual` <-> `SOURCE` <-> `COMPRESSED` coordinate math (`timelineMap`)
//! - [`scene`]: `SceneDescription` wire contract aligned 1:1 with `crates/compositor/src/scene.rs`
//! - [`ffi_abi`]: pure C-ABI (`cbindgen`-ready) opaque handles and zero-copy GPU surface descriptors

pub mod ai;
pub mod ai_http;
pub mod annotation_content;
pub mod annotation_space;
pub mod audio_aec;
pub mod audio_dsp;
pub mod audio_live;
pub mod camera;
pub mod captions;
pub mod clip_sound;
pub mod level_lane;
pub mod clip_wave;
pub mod commands;
pub mod document;
pub mod export;
pub mod ffi_abi;
pub mod fonts;
pub mod keystrokes;
pub mod layout_regions;
pub mod lut;
pub mod markers;
pub mod narration;
pub mod narration_clips;
pub mod narration_dsl;
pub mod perf_telemetry;
pub mod region_clipboard;
pub mod scene;
pub mod secrets;
pub mod shader_effects;
pub mod silence_detect;
pub mod store;
pub mod stt;
pub mod style_math;
pub mod surface;
pub mod take_sounds;
pub mod text_plate;
pub mod timeline;
pub mod transcript_ops;

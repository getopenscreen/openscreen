//! MCP tool registry and execution against `openscreen-core`.
//!
//! Mirrors `electron/mcp/openscreen-mcp-server.ts` semantics:
//! - Read-only vs mutating tool classification
//! - `mcpEditsEnabled` consent gating returning `consentRequired` payload
//! - Mandatory checkpoint requirement before mutating a closed project on disk
//! - Optimistic concurrency (`save_project_if_unchanged` + `open-in-editor` guard)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use openscreen_core::document::{
    parse_document_file, validate_document, AssetKind, AxcutAsset, AxcutClip, AxcutDocument,
    AxcutTranscript, AxcutTranscriptSegment, AxcutTrimRange, AxcutWord, AxcutZoomRegion,
    InsertedSpeechMeta, InsertedSpeechMode, InsertedWebcamMode, RegionOrigin,
    TranscriptSegmentKind, WordSource, ZoomFocus, ZoomFocusMode, ZoomSource,
};
use openscreen_core::scene::{build_scene_description, SceneOutput};
use openscreen_core::store::{next_unique_id, ProjectStore, SaveIfUnchangedOutcome};
use openscreen_core::timeline::{pills, resequence_clips, SpanBounds};

mod narration;
mod timeline;
mod transcript;

fn shader_effect_params_schema() -> Value {
    json!({
        "type": "array",
        "description": "Shader parameter declarations exposed as `params.<name>` in WGSL.",
        "items": {
            "oneOf": [
                {
                    "type": "object",
                    "properties": {
                        "type": { "type": "string", "enum": ["number"] },
                        "name": { "type": "string" },
                        "label": { "type": "string" },
                        "default": { "type": "number" },
                        "min": { "type": "number" },
                        "max": { "type": "number" }
                    },
                    "required": ["type", "name", "default", "min", "max"],
                    "additionalProperties": false
                },
                {
                    "type": "object",
                    "properties": {
                        "type": { "type": "string", "enum": ["toggle"] },
                        "name": { "type": "string" },
                        "label": { "type": "string" },
                        "default": { "type": "boolean" }
                    },
                    "required": ["type", "name", "default"],
                    "additionalProperties": false
                },
                {
                    "type": "object",
                    "properties": {
                        "type": { "type": "string", "enum": ["color"] },
                        "name": { "type": "string" },
                        "label": { "type": "string" },
                        "default": { "type": "string" }
                    },
                    "required": ["type", "name", "default"],
                    "additionalProperties": false
                },
                {
                    "type": "object",
                    "properties": {
                        "type": { "type": "string", "enum": ["point"] },
                        "name": { "type": "string" },
                        "label": { "type": "string" },
                        "default": {
                            "type": "object",
                            "properties": {
                                "x": { "type": "number" },
                                "y": { "type": "number" }
                            },
                            "required": ["x", "y"]
                        }
                    },
                    "required": ["type", "name", "default"],
                    "additionalProperties": false
                }
            ]
        }
    })
}

pub const MCP_EDITS_SETTING: &str = "mcpEditsEnabled";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolAnnotations {
    pub read_only_hint: bool,
    pub destructive_hint: bool,
    pub open_world_hint: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolDefinition {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    pub annotations: McpToolAnnotations,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpTextContent {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCallToolResult {
    pub content: Vec<McpTextContent>,
    #[serde(default)]
    pub is_error: bool,
}

impl McpCallToolResult {
    pub fn ok_json(value: &impl Serialize) -> Result<Self> {
        Ok(Self {
            content: vec![McpTextContent {
                kind: "text".to_string(),
                text: serde_json::to_string(value)?,
            }],
            is_error: false,
        })
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            content: vec![McpTextContent {
                kind: "text".to_string(),
                text: message.into(),
            }],
            is_error: true,
        }
    }

    pub fn err_json(value: &impl Serialize) -> Result<Self> {
        Ok(Self {
            content: vec![McpTextContent {
                kind: "text".to_string(),
                text: serde_json::to_string(value)?,
            }],
            is_error: true,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpInsertSpeechRequest {
    pub text: String,
    pub provider: String,
    pub voice: Option<String>,
    pub subtitle_only: bool,
    pub asset_id: Option<String>,
    pub anchor_word_id: Option<String>,
    pub side: String,
    pub animate_webcam_pip: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpInsertSpeechOutcome {
    pub clip_id: String,
    pub asset_id: String,
    pub word_ids: Vec<String>,
    pub audio_path: Option<String>,
    pub video_path: Option<String>,
    pub duration_sec: f64,
    pub provider: String,
    pub webcam_mode: String,
    pub fallback_notice: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAvatarStatus {
    pub configured: bool,
    pub ready: bool,
    pub has_portrait: bool,
    pub has_voice_sample: bool,
    pub has_video_sample: bool,
    #[serde(default)]
    pub has_idle_loop: bool,
    pub voice_duration_sec: Option<f64>,
    pub portrait_path: Option<String>,
    pub voice_sample_path: Option<String>,
    #[serde(default)]
    pub idle_loop_path: Option<String>,
    pub avatar_model: String,
    pub avatar_resolution: String,
    pub fal_key_configured: bool,
    pub capture_script_en: String,
    pub capture_script_fr: String,
    pub next_steps: Vec<String>,
}

/// A short-lived fallback for a single review or generation call. Unlike
/// configureAvatar it has no profile, capture, or device configuration fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpAvatarReference {
    pub video_sample_path: String,
    pub voice_sample_path: Option<String>,
    pub voice_transcript: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConfigureAvatarRequest {
    pub video_sample_path: Option<String>,
    pub portrait_path: Option<String>,
    pub voice_sample_path: Option<String>,
    pub voice_transcript: Option<String>,
    pub avatar_model: Option<String>,
    pub resolution: Option<String>,
    pub style_prompt: Option<String>,
    pub open_studio: bool,
    pub clear: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGenerateAvatarClipRequest {
    pub script: String,
    pub mode: String,
    #[serde(default)]
    pub from_clip_audio: bool,
    pub target_clip_id: Option<String>,
    pub avatar_model: Option<String>,
    pub resolution: Option<String>,
    pub prompt: Option<String>,
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGenerateAvatarClipOutcome {
    pub clip_id: String,
    pub asset_id: String,
    pub video_path: String,
    pub duration_sec: f64,
    pub avatar_model: String,
    pub resolution: String,
    pub voice_model: String,
    pub used_cloned_voice: bool,
    pub word_count: usize,
    pub placement: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpEnsureAvatarIdleLoopRequest {
    pub avatar_model: Option<String>,
    pub resolution: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpEnsureAvatarIdleLoopOutcome {
    pub ready: bool,
    pub idle_loop_path: String,
    pub generated_now: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAvatarTimelineSegmentInput {
    pub start_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAvatarTimelineSegmentResolved {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGenerateAvatarTimelineRequest {
    pub clip_id: Option<String>,
    pub segments: Vec<McpAvatarTimelineSegmentInput>,
    pub avatar_model: Option<String>,
    pub resolution: Option<String>,
    pub prompt: Option<String>,
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpGenerateAvatarTimelineOutcome {
    pub clip_id: String,
    pub asset_id: String,
    pub video_path: String,
    pub audio_path: String,
    pub duration_sec: f64,
    pub cues: Vec<McpAvatarTimelineSegmentResolved>,
    pub idle_loop_path: Option<String>,
    pub avatar_model: String,
    pub resolution: String,
    pub voice_model: String,
    pub used_cloned_voice: bool,
    pub word_count: usize,
}

/// Optional host-runtime backend injected by `openscreen-app` so MCP tools can inspect
/// redacted vault status and invoke real TTS synthesis + FFmpeg clip building + Pipeline B
/// personal avatar generation without introducing a circular crate dependency.
pub trait McpSpeechBackend: Send + Sync {
    fn import_recording(&self, _doc: &mut AxcutDocument, _path: &std::path::Path,
                        _camera: Option<&std::path::Path>) -> Result<Value> {
        bail!("The host has no recording importer")
    }
    fn transcribe_file(&self, _path: &str, _language: Option<&str>, _prompt: Option<&str>) -> Result<Value> {
        bail!("The host has no local transcription service")
    }
    fn transcribe_clip(&self, _doc: &mut AxcutDocument, _clip_id: &str,
                       _language: Option<&str>, _prompt: Option<&str>) -> Result<Value> {
        bail!("The host has no local transcription service")
    }
    fn validate_narration_take(&self, _path: &std::path::Path, _duration_sec: f64) -> Result<()> {
        bail!("The host has no WAV validator")
    }
    fn render_narration_holds(&self, _doc: &AxcutDocument) -> Result<()> {
        bail!("The host has no local freeze-frame renderer")
    }
    fn review_narration(&self, _doc: &AxcutDocument, _reference: Option<&McpAvatarReference>) -> Result<Value> {
        bail!("The host has no narration planner")
    }
    fn generate_narration(
        &self,
        _doc: &mut AxcutDocument,
        _allow_paid: bool,
        _review_id: Option<&str>,
        _reference: Option<&McpAvatarReference>,
    ) -> Result<Value> {
        bail!("The host has no narration renderer")
    }
    fn provider_configured(&self, provider_id: &str) -> bool;
    fn provider_enabled(&self, provider_id: &str) -> bool {
        provider_id == "fal"
    }
    fn insert_speech_into_doc(
        &self,
        doc: &mut AxcutDocument,
        req: &McpInsertSpeechRequest,
    ) -> Result<McpInsertSpeechOutcome>;
    fn avatar_status(&self) -> McpAvatarStatus {
        McpAvatarStatus {
            configured: false,
            ready: false,
            has_portrait: false,
            has_voice_sample: false,
            has_video_sample: false,
            has_idle_loop: false,
            voice_duration_sec: None,
            portrait_path: None,
            voice_sample_path: None,
            idle_loop_path: None,
            avatar_model: "omnihuman-v1.5".into(),
            avatar_resolution: "1080p".into(),
            fal_key_configured: self.provider_configured("fal"),
            capture_script_en: "Hi, I'm recording my personal avatar in OpenScreen. I can now narrate product demos, intros, and walkthroughs naturally in my own voice.".into(),
            capture_script_fr: "Bonjour, j'enregistre mon avatar personnel dans OpenScreen. Je peux désormais présenter mes démos, introductions et tutoriels naturellement avec ma propre voix.".into(),
            next_steps: vec![
                "Open AI Settings -> Voice & Lip-Sync (or call configureAvatar with openStudio: true) so the user can record a guided 10s take with camera & mic.".into(),
                "Or ask the user for local portraitPath (PNG/JPG) + optional voiceSamplePath (WAV/MP3) and call configureAvatar.".into(),
            ],
        }
    }
    fn configure_avatar(&self, _req: &McpConfigureAvatarRequest) -> Result<McpAvatarStatus> {
        anyhow::bail!("Avatar backend is unavailable in headless mode")
    }
    fn generate_avatar_clip_into_doc(
        &self,
        _doc: &mut AxcutDocument,
        _req: &McpGenerateAvatarClipRequest,
    ) -> Result<McpGenerateAvatarClipOutcome> {
        anyhow::bail!("Avatar generation backend is unavailable in headless mode")
    }
    fn ensure_avatar_idle_loop(
        &self,
        _req: &McpEnsureAvatarIdleLoopRequest,
    ) -> Result<McpEnsureAvatarIdleLoopOutcome> {
        anyhow::bail!("Avatar idle-loop backend is unavailable in headless mode")
    }
    fn generate_avatar_timeline_into_doc(
        &self,
        _doc: &mut AxcutDocument,
        _req: &McpGenerateAvatarTimelineRequest,
    ) -> Result<McpGenerateAvatarTimelineOutcome> {
        anyhow::bail!("Avatar timeline backend is unavailable in headless mode")
    }
    fn switch_clip_camera_source_in_doc(
        &self,
        _doc: &mut AxcutDocument,
        _clip_id: Option<&str>,
        _source: openscreen_core::document::CameraTrackSource,
    ) -> Result<Value> {
        anyhow::bail!("Camera source switching backend is unavailable in headless mode")
    }
}

pub type ProjectSavedCallback = Arc<dyn Fn(&str) + Send + Sync>;
pub type VideoExporter = fn(&AxcutDocument, &VideoExport) -> Result<Value>;
pub type ShaderEffectChecker = fn(
    &str,
    &[openscreen_core::scene::ShaderParamDecl],
    bool,
) -> std::result::Result<openscreen_core::document::ShaderEffectCost, String>;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoExport {
    pub output_path: std::path::PathBuf,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub mute_recording: Option<bool>,
    pub gif_loop: Option<bool>,
    pub quality: Option<String>,
}

impl VideoExport {
    /// Support the same small canvas in portrait and landscape.
    pub const MIN_SIDE: u32 = 180;
    pub const MAX_SIDE: u32 = 8192;
}

pub struct McpCoreContext {
    pub store: ProjectStore,
    pub exporter: Option<VideoExporter>,
    /// Optional compositor-backed WGSL shader validator (`shader_fx::check_for_agent`).
    pub shader_checker: Option<ShaderEffectChecker>,
    /// Optional local lookup after ProjectStore has relinked saved media.
    pub media_probe: Option<fn(&mut AxcutDocument)>,
    pub mcp_edits_enabled: Arc<AtomicBool>,
    pub require_checkpoint_for_closed: bool,
    pub speech_backend: Option<Arc<dyn McpSpeechBackend>>,
    pub on_project_saved: Option<ProjectSavedCallback>,
}

impl McpCoreContext {
    pub fn new(store: ProjectStore, edits_enabled: bool) -> Self {
        Self {
            store,
            mcp_edits_enabled: Arc::new(AtomicBool::new(edits_enabled)),
            require_checkpoint_for_closed: true,
            speech_backend: None,
            exporter: None,
            shader_checker: None,
            media_probe: None,
            on_project_saved: None,
        }
    }

    fn read_project(&self, id: &str) -> Result<AxcutDocument> {
        let mut doc = self.store.get_project(id)?;
        if let Some(resolve) = self.media_probe {
            resolve(&mut doc);
        }
        Ok(doc)
    }

    pub fn with_speech_backend(mut self, backend: Arc<dyn McpSpeechBackend>) -> Self {
        self.speech_backend = Some(backend);
        self
    }

    pub fn with_on_project_saved(mut self, cb: ProjectSavedCallback) -> Self {
        self.on_project_saved = Some(cb);
        self
    }

    pub fn edits_enabled(&self) -> bool {
        self.mcp_edits_enabled.load(Ordering::Relaxed)
    }

    pub fn set_edits_enabled(&self, enabled: bool) {
        self.mcp_edits_enabled.store(enabled, Ordering::Relaxed);
    }
}

pub fn list_tool_definitions() -> Vec<McpToolDefinition> {
    let mut tools = Vec::from(narration::definitions());
    tools.extend(transcript::definitions());
    tools.extend(timeline::definitions());
    tools.extend([
        McpToolDefinition {
            name: "listProjects",
            description: "List OpenScreen `.openscreen` projects sorted by updatedAt descending.",
            input_schema: json!({ "type": "object", "properties": {} }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "getProjectSummary",
            description: "Return document metadata, asset inventory, timeline counts, and transcript status.",
            input_schema: json!({
                "type": "object",
                "properties": { "projectId": { "type": "string" } },
                "required": ["projectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "validateDocument",
            description: "Validate an inline `document` JSON object or a stored `projectId` against schema v9.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "document": { "type": "object" }
                }
            }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "buildScene",
            description: "Build the compositor SceneDescription JSON from a project or inline document.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "document": { "type": "object" },
                    "width": { "type": "integer", "minimum": 1, "default": 1920 },
                    "height": { "type": "integer", "minimum": 1, "default": 1080 },
                    "fps": { "type": "number", "exclusiveMinimum": 0 }
                }
            }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "exportVideo",
            description: "Export a saved project through the same native renderer as the editor, including clip timing, voice and camera. Requires edits enabled and a new absolute .mp4 or .gif outputPath. No provider calls.",
            input_schema: json!({
                "type":"object", "additionalProperties":false,
                "properties":{
                    "projectId":{"type":"string"},
                    "outputPath":{"type":"string","minLength":1},
                    "width":{"type":"integer","minimum":VideoExport::MIN_SIDE,"maximum":VideoExport::MAX_SIDE,"default":1920},
                    "height":{"type":"integer","minimum":VideoExport::MIN_SIDE,"maximum":VideoExport::MAX_SIDE,"default":1080},
                    "fps":{"type":"integer","minimum":1,"maximum":120,"default":30},
                    "quality":{"enum":["balanced","high"],"default":"balanced"},
                    "muteRecording":{"type":"boolean","default":false},
                    "gifLoop":{"type":"boolean","default":true}
                },
                "required":["projectId","outputPath"]
            }),
            annotations: McpToolAnnotations { read_only_hint:false,destructive_hint:false,open_world_hint:false },
        },
        McpToolDefinition {
            name: "readCheckpoint",
            description: "Inspect the latest or named checkpoint snapshot for a project.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "checkpointId": { "type": "string" }
                },
                "required": ["projectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "createCheckpoint",
            description: "Save an in-memory rollback checkpoint for a project before mutating it.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "label": { "type": "string" }
                },
                "required": ["projectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "restoreCheckpoint",
            description: "Restore a project to a previous checkpoint while preserving newly computed transcripts.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "checkpointId": { "type": "string" }
                },
                "required": ["projectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: true,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "setProjectInfo",
            description: "Update a project's title and/or transcription glossary vocabulary.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "title": { "type": "string" },
                    "vocabulary": { "type": ["string", "null"] }
                },
                "required": ["projectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "addTrim",
            description: "Add a timeline trim/cut range `[startSec, endSec]` to a project.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "assetId": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "exclusiveMinimum": 0 },
                    "reason": { "type": "string" }
                },
                "required": ["projectId", "startSec", "endSec"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "removeTrim",
            description: "Remove a trim range by ID from a project.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "trimId": { "type": "string" }
                },
                "required": ["projectId", "trimId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: true,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "addZoom",
            description: "Add a zoom region `[startMs, endMs]` with depth and normalized focus `(cx, cy)`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "startMs": { "type": "number", "minimum": 0 },
                    "endMs": { "type": "number", "exclusiveMinimum": 0 },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 6, "default": 2 },
                    "cx": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.5 },
                    "cy": { "type": "number", "minimum": 0, "maximum": 1, "default": 0.5 }
                },
                "required": ["projectId", "startMs", "endMs"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "removeModifier",
            description: "Remove a timeline trim, zoom region, annotation, or shader effect range by its modifier `id` (pruning unused shader definitions).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "id": { "type": "string" },
                    "kind": { "type": "string", "enum": ["trim", "zoom", "annotation", "shaderEffect"] }
                },
                "required": ["projectId", "id"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: true,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "addEffect",
            description: "Place an Off-Menu runtime WGSL shader effect over `[startSec, endSec]`. Pass `effect` (`{ name, description, code, params?, image? }`) defining `fn effect(uv: vec2<f32>) -> vec4<f32>` to author a new shader effect, or `effectId` to reuse an existing project definition.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "startSec": { "type": "number" },
                    "endSec": { "type": "number" },
                    "effectId": { "type": "string" },
                    "effect": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string" },
                            "description": { "type": "string" },
                            "code": { "type": "string" },
                            "params": { "type": "array" },
                            "image": { "type": ["string", "object"] }
                        },
                        "required": ["name", "code"]
                    },
                    "values": { "type": "object" },
                    "animate": { "type": "object" },
                    "target": { "type": "string", "enum": ["image", "text", "both"] }
                },
                "required": ["projectId", "startSec", "endSec"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "setEffect",
            description: "Move, tune parameter values, keyframe-animate, or switch target on a placed shader effect region (`effectRegionId`).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "effectRegionId": { "type": "string" },
                    "startSec": { "type": "number" },
                    "endSec": { "type": "number" },
                    "values": { "type": "object" },
                    "animate": { "type": "object" },
                    "target": { "type": "string", "enum": ["image", "text", "both"] }
                },
                "required": ["projectId", "effectRegionId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "setEffectDefinition",
            description: "Update a shader effect definition (`name`, `description`, WGSL `code`, `params`, or `image`) across all placed regions using `effectId`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "effectId": { "type": "string" },
                    "name": { "type": "string" },
                    "description": { "type": "string" },
                    "code": { "type": "string" },
                    "params": { "type": "array" },
                    "image": { "type": ["string", "object", "null"] }
                },
                "required": ["projectId", "effectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "getEffect",
            description: "Inspect a shader effect definition (including WGSL source `code`, `params`, `cost`) and all regions where it is placed.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "effectId": { "type": "string" }
                },
                "required": ["projectId", "effectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "checkShaderEffect",
            description: "Compile-check a custom WGSL Off-Menu shader (`fn effect(uv: vec2<f32>) -> vec4<f32>`) on the native GPU backend and return its cost tier without modifying any project.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "code": { "type": "string" },
                    "params": shader_effect_params_schema(),
                    "image": { "type": "boolean" }
                },
                "required": ["code"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "updateCaptions",
            description: "Correct caption text by word ID, without requesting generation. Specify clipId for duplicated or split footage so only that occurrence changes.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "assetId": { "type": "string" },
                    "clipId": { "type": "string" },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "wordId": { "type": "string" },
                                "text": { "type": "string" }
                            },
                            "required": ["wordId", "text"]
                        }
                    }
                },
                "required": ["projectId", "edits"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "getAudioProviders",
            description: "List available TTS/voiceover providers (fal.ai active; ElevenLabs, Gemini, Kokoro, Piper, HeyGen gated) and Studio AI voice enhancement capabilities.",
            input_schema: json!({ "type": "object", "properties": {} }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "setAudioSettings",
            description: "Update project recording mute state, output gain dB, and Studio AI voice enhancement settings.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "muteRecording": { "type": "boolean" },
                    "outputGainDb": { "type": "number", "minimum": -60, "maximum": 24 },
                    "voiceEnhance": {
                        "type": "object",
                        "properties": {
                            "enabled": { "type": "boolean" },
                            "strength": { "type": "number", "minimum": 0, "maximum": 1 },
                            "preset": { "type": "string" }
                        }
                    }
                },
                "required": ["projectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "generateTranscriptVoice",
            description: "Legacy scheduling shortcut. Prepare transcript speech locally without generating. Use getNarration and editNarration for precise edits, then reviewNarration and generateNarration.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "provider": { "type": "string", "enum": ["fal", "elevenlabs", "kokoro", "piper", "gemini", "heygen"], "default": "fal" },
                    "text": { "type": "string" },
                    "startMs": { "type": "number", "minimum": 0, "default": 0 },
                    "endMs": { "type": "number", "exclusiveMinimum": 0 }
                },
                "required": ["projectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "insertTranscriptSpeech",
            description: "Legacy direct insertion. Voice is the default and webcam animation is optional. This can charge fal.ai immediately without a review. Obtain explicit user approval first. For V3 use editNarration, reviewNarration and generateNarration.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "text": { "type": "string" },
                    "provider": { "type": "string", "enum": ["fal", "elevenlabs", "kokoro", "piper", "gemini", "heygen"], "default": "fal" },
                    "voice": { "type": "string" },
                    "mode": { "type": "string", "enum": ["voice", "subtitle-only"], "default": "voice" },
                    "assetId": { "type": "string" },
                    "anchorWordId": { "type": "string" },
                    "side": { "type": "string", "enum": ["before", "after"], "default": "after" },
                    "webcamMode": { "type": "string", "enum": ["hide-webcam", "animate-pip"], "default": "hide-webcam" }
                },
                "required": ["projectId", "text"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: true,
            },
        },
        McpToolDefinition {
            name: "getAvatarStatus",
            description: "Check for an avatar video reference and voice sample. reviewNarration checks the actual project, including filmed camera references and reusable local media.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "configureAvatar",
            description: "Update the global avatar profile across projects. For one V3 request pass avatarReference to reviewNarration and generateNarration instead. Import a consented local MP4, WAV and optional transcript. In the interactive app openStudio can invite the user to record 10s. Never capture camera or microphone silently.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "videoSamplePath": { "type": "string", "description": "Path to a local MP4 recording of the consenting presenter." },
                    "portraitPath": { "type": "string", "description": "Absolute path to a clear portrait photo (PNG, JPG, WebP)." },
                    "voiceSamplePath": { "type": "string", "description": "Absolute path to a 10–15s clean voice recording (WAV, MP3, M4A)." },
                    "voiceTranscript": { "type": "string", "description": "Optional spoken text matching voiceSamplePath." },
                    "avatarModel": { "type": "string", "enum": ["omnihuman-v1.5", "kling-avatar-v2-pro", "creatify-aurora"], "default": "omnihuman-v1.5" },
                    "resolution": { "type": "string", "enum": ["480p", "720p", "1080p"], "default": "1080p" },
                    "stylePrompt": { "type": "string", "description": "Optional subtle visual/lighting guidance (never spoken words)." },
                    "openStudio": { "type": "boolean", "default": false, "description": "Open OpenScreen AI Settings -> Voice & Lip-Sync so the user can record a 10s video and voice sample with live preview." },
                    "clear": { "type": "boolean", "default": false, "description": "Reset the stored personal avatar." }
                }
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "generateAvatarClip",
            description: "Legacy photo-avatar generation from a script or recorded clip audio. This can charge fal.ai immediately without a review. Obtain explicit user approval first. For V3 camera lip-sync use editNarration, reviewNarration and generateNarration.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "script": { "type": "string", "description": "Exact spoken text the avatar will deliver (required unless fromClipAudio is true)." },
                    "fromClipAudio": { "type": "boolean", "default": false, "description": "When true, animate the avatar directly from targetClipId's existing recorded audio track as a camera_overlay (no TTS)." },
                    "mode": { "type": "string", "enum": ["append_clip", "prepend_clip", "camera_overlay"], "default": "append_clip" },
                    "targetClipId": { "type": "string", "description": "Optional clip ID when mode is camera_overlay or fromClipAudio is true." },
                    "avatarModel": { "type": "string", "enum": ["omnihuman-v1.5", "kling-avatar-v2-pro", "creatify-aurora"] },
                    "resolution": { "type": "string", "enum": ["480p", "720p", "1080p"] },
                    "prompt": { "type": "string", "description": "Optional subtle visual/lighting guidance." },
                    "language": { "type": "string", "default": "en" }
                },
                "required": ["projectId"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: true,
            },
        },
        McpToolDefinition {
            name: "ensureAvatarIdleLoop",
            description: "Legacy shared avatar loop. Creating a missing loop can charge fal.ai immediately without a review. Obtain explicit user approval first. For V3 use editNarration, reviewNarration and generateNarration with an existing video reference.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "avatarModel": { "type": "string", "enum": ["omnihuman-v1.5", "kling-avatar-v2-pro", "creatify-aurora"] },
                    "resolution": { "type": "string", "enum": ["480p", "720p", "1080p"] }
                }
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: true,
            },
        },
        McpToolDefinition {
            name: "generateAvatarTimeline",
            description: "Legacy photo-avatar generation from timed speech cues. This can charge fal.ai immediately without a review. Obtain explicit user approval first. For V3 use editNarration, reviewNarration and generateNarration.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "clipId": { "type": "string", "description": "Optional target clip ID (defaults to first non-synth clip). Scoped strictly to this single clip." },
                    "segments": {
                        "type": "array",
                        "minItems": 1,
                        "description": "Ordered timed speech cues for this clip (in seconds from clip start). Gaps before/between/after cues are filled with the silent Idle Loop.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "startSec": { "type": "number", "minimum": 0 },
                                "text": { "type": "string" }
                            },
                            "required": ["startSec", "text"]
                        }
                    },
                    "avatarModel": { "type": "string", "enum": ["omnihuman-v1.5", "kling-avatar-v2-pro", "creatify-aurora"] },
                    "resolution": { "type": "string", "enum": ["480p", "720p", "1080p"] },
                    "prompt": { "type": "string", "description": "Optional subtle visual/lighting guidance." },
                    "language": { "type": "string", "default": "en" }
                },
                "required": ["projectId", "segments"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: true,
            },
        },
        McpToolDefinition {
            name: "switchClipCameraSource",
            description: "Legacy whole-clip switch between filmed webcam and generated avatar, including linked audio and captions. For a single V3 camera passage use editNarration with setMedia or restore and layer camera.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "clipId": { "type": "string", "description": "Optional target clip ID (defaults to first non-synth clip)." },
                    "source": { "type": "string", "enum": ["recorded", "avatar"] }
                },
                "required": ["projectId", "source"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                open_world_hint: false,
            },
        },
    ]);
    tools
}

pub fn call_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> McpCallToolResult {
    match dispatch_tool(ctx, name, args) {
        Ok(res) => res,
        Err(err) => McpCallToolResult::err(format!("Tool `{name}` failed: {err:#}")),
    }
}

fn require_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required string argument `{key}`"))
}

fn consent_refusal(tool: &str) -> Result<McpCallToolResult> {
    McpCallToolResult::err_json(&json!({
        "error": "consent_required",
        "consentRequired": true,
        "setting": MCP_EDITS_SETTING,
        "tool": tool,
        "message": format!("MCP edits are disabled (`{MCP_EDITS_SETTING}` is false). Enable external MCP edits to run `{tool}`.")
    }))
}

fn resolve_inline_or_stored_doc(ctx: &McpCoreContext, args: &Value) -> Result<AxcutDocument> {
    if let Some(inline) = args.get("document") {
        let raw = serde_json::to_string(inline)?;
        return parse_document_file(&raw);
    }
    let project_id = require_str(args, "projectId")?;
    ctx.read_project(project_id)
}

fn apply_project_mutation<F>(
    ctx: &McpCoreContext,
    tool_name: &str,
    project_id: &str,
    require_checkpoint: bool,
    mutate: F,
) -> Result<McpCallToolResult>
where
    F: FnOnce(&mut AxcutDocument) -> Result<Value>,
{
    if !ctx.edits_enabled() {
        return consent_refusal(tool_name);
    }
    if require_checkpoint
        && ctx.require_checkpoint_for_closed
        && !ctx.store.has_checkpoint(project_id)
    {
        return McpCallToolResult::err_json(&json!({
            "error": "checkpoint_required",
            "projectId": project_id,
            "message": format!("Project `{project_id}` is closed on disk and has no checkpoint yet. Call `createCheckpoint` first before calling `{tool_name}`.")
        }));
    }

    // Do not run FFmpeg or issue a provider request for an already open
    // project. save_project_if_unchanged also checks for races after the work.
    if ctx.store.project_open_in_editor()?.as_deref() == Some(project_id) {
        return McpCallToolResult::err_json(&json!({
            "error": "project_open_in_editor", "projectId": project_id,
            "message": "Close the project in the editor before using headless edits."
        }));
    }
    let (mut doc, version) = ctx.store.get_project_for_update(project_id)?;
    if let Some(resolve) = ctx.media_probe {
        resolve(&mut doc);
    }
    let summary_payload = mutate(&mut doc)?;
    validate_document(&doc)?;

    match ctx.store.save_project_if_unchanged(doc, &version)? {
        SaveIfUnchangedOutcome::Saved(_) => {
            if let Some(cb) = ctx.on_project_saved.as_ref() {
                cb(project_id);
            }
            McpCallToolResult::ok_json(&summary_payload)
        }
        SaveIfUnchangedOutcome::OpenInEditor(open_id) => McpCallToolResult::err_json(&json!({
            "error": "project_open_in_editor",
            "projectId": open_id,
            "message": format!("Project `{open_id}` is currently open in the editor; save refused to prevent overwriting live edits.")
        })),
        SaveIfUnchangedOutcome::Conflict => McpCallToolResult::err_json(&json!({
            "error": "project_changed",
            "projectId": project_id,
            "message": format!("Project `{project_id}` changed on disk or in memory while `{tool_name}` was running.")
        })),
    }
}

fn dispatch_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    // These legacy tools can call a provider directly. Check consent before
    // touching the profile or credentials, including the project-free idle loop.
    if !ctx.edits_enabled()
        && matches!(
            name,
            "insertTranscriptSpeech"
                | "generateAvatarClip"
                | "generateAvatarTimeline"
                | "ensureAvatarIdleLoop"
        )
    {
        return consent_refusal(name);
    }
    match name {
        "getNarration" | "editNarration" | "reviewNarration" | "generateNarration" => {
            narration::call(ctx, name, args)
        }
        "createProject" | "importRecording" | "transcribeFile" | "transcribeClip" | "getCaptionSettings"
        | "setCaptionSettings" | "exportCaptions" => transcript::call(ctx, name, args),
        "addAnnotation" | "moveAnnotation" | "moveZoom" | "setLayoutRegion"
        | "removeLayoutRegion" => timeline::call(ctx, name, args),
        "listProjects" => {
            let open_id = ctx.store.project_open_in_editor()?;
            let projects: Vec<Value> = ctx
                .store
                .list_projects()?
                .into_iter()
                .map(|p| {
                    let is_open = open_id.as_deref() == Some(p.id.as_str());
                    let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
                    if let Value::Object(ref mut map) = v {
                        map.insert("open".to_string(), Value::Bool(is_open));
                    }
                    v
                })
                .collect();
            McpCallToolResult::ok_json(&json!({ "projects": projects }))
        }

        "getProjectSummary" => {
            let project_id = require_str(args, "projectId")?;
            let doc = ctx.read_project(project_id)?;
            let primary = doc
                .project
                .primary_asset_id
                .as_deref()
                .and_then(|pid| doc.assets.iter().find(|a| a.id == pid))
                .or_else(|| doc.assets.first());
            let (effects, effect_definitions) = openscreen_core::ai::shader_effect_summary_json(&doc);
            McpCallToolResult::ok_json(&json!({
                "project": doc.project,
                "schemaVersion": doc.schema_version,
                "assets": doc.assets.iter().map(|a| json!({
                    "id": a.id,
                    "kind": a.kind,
                    "label": a.label,
                    "originalPath": a.original_path,
                    "durationSec": a.duration_sec,
                    "hasTranscript": doc.transcripts.iter().any(|t| t.asset_id == a.id)
                        || doc.transcript.as_ref().is_some_and(|t| t.asset_id == a.id),
                })).collect::<Vec<_>>(),
                "primaryAssetId": primary.map(|a| &a.id),
                "effects": effects,
                "effectDefinitions": effect_definitions,
                "counts": {
                    "clips": doc.timeline.clips.len(),
                    "trims": doc.timeline.trim_ranges.len(),
                    "zooms": doc.zoom_ranges.len(),
                    "annotations": doc.annotations.len(),
                    "shaderEffects": doc.shader_effect_ranges.as_ref().map_or(0, |r| r.len()),
                    "audioTracks": doc.audio_tracks.len(),
                }
            }))
        }

        "validateDocument" => {
            let doc = resolve_inline_or_stored_doc(ctx, args)?;
            validate_document(&doc)?;
            McpCallToolResult::ok_json(&json!({
                "valid": true,
                "schemaVersion": doc.schema_version,
                "projectId": doc.project.id,
                "title": doc.project.title,
            }))
        }

        "buildScene" => {
            let doc = resolve_inline_or_stored_doc(ctx, args)?;
            let width = args
                .get("width")
                .and_then(Value::as_u64)
                .unwrap_or(1920)
                .max(1) as u32;
            let height = args
                .get("height")
                .and_then(Value::as_u64)
                .unwrap_or(1080)
                .max(1) as u32;
            let fps = args.get("fps").and_then(Value::as_f64).filter(|f| *f > 0.0);
            let scene = build_scene_description(&doc, SceneOutput { width, height, fps });
            McpCallToolResult::ok_json(&scene)
        }

        "exportVideo" => {
            if !ctx.edits_enabled() {
                return consent_refusal(name);
            }
            let export = ctx.exporter.ok_or_else(|| {
                anyhow::anyhow!("This build does not include the native compositor")
            })?;
            let doc = ctx.read_project(require_str(args, "projectId")?)?;
            let options: VideoExport = serde_json::from_value(args.clone())?;
            if !options.output_path.is_absolute() {
                bail!("Choose an absolute outputPath")
            }
            McpCallToolResult::ok_json(&export(&doc, &options)?)
        }
        "readCheckpoint" => {
            let project_id = require_str(args, "projectId")?;
            let ckpt_id = args.get("checkpointId").and_then(Value::as_str);
            match ctx.store.read_checkpoint(project_id, ckpt_id)? {
                Some(doc) => McpCallToolResult::ok_json(&json!({
                    "found": true,
                    "projectId": doc.project.id,
                    "title": doc.project.title,
                    "trims": doc.timeline.trim_ranges.len(),
                    "zooms": doc.zoom_ranges.len(),
                    "annotations": doc.annotations.len(),
                })),
                None => McpCallToolResult::ok_json(&json!({ "found": false })),
            }
        }

        "createCheckpoint" => {
            let project_id = require_str(args, "projectId")?;
            let label = args
                .get("label")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let doc = ctx.store.get_project(project_id)?;
            let summary = ctx.store.create_checkpoint(&doc, label)?;
            McpCallToolResult::ok_json(&summary)
        }

        "restoreCheckpoint" => {
            if !ctx.edits_enabled() {
                return consent_refusal("restoreCheckpoint");
            }
            let project_id = require_str(args, "projectId")?;
            let ckpt_id = args.get("checkpointId").and_then(Value::as_str);
            let (current_doc, version) = ctx.store.get_project_for_update(project_id)?;
            let restored = ctx.store.restore_checkpoint(&current_doc, ckpt_id)?;
            match ctx.store.save_project_if_unchanged(restored, &version)? {
                SaveIfUnchangedOutcome::Saved(saved) => McpCallToolResult::ok_json(&json!({
                    "restored": true,
                    "projectId": saved.project.id,
                    "title": saved.project.title,
                    "trims": saved.timeline.trim_ranges.len(),
                    "zooms": saved.zoom_ranges.len(),
                })),
                SaveIfUnchangedOutcome::OpenInEditor(open_id) => McpCallToolResult::err_json(&json!({
                    "error": "project_open_in_editor",
                    "projectId": open_id,
                })),
                SaveIfUnchangedOutcome::Conflict => McpCallToolResult::err_json(&json!({
                    "error": "project_changed",
                    "projectId": project_id,
                })),
            }
        }

        "setProjectInfo" => {
            let project_id = require_str(args, "projectId")?;
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string());
            let has_vocab = args.get("vocabulary").is_some();
            let vocab = args
                .get("vocabulary")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            apply_project_mutation(ctx, name, project_id, true, |doc| {
                if let Some(t) = title {
                    if t.is_empty() {
                        bail!("project title cannot be empty");
                    }
                    doc.project.title = t;
                }
                if has_vocab {
                    doc.project.vocabulary = vocab;
                }
                Ok(json!({
                    "projectId": doc.project.id,
                    "title": doc.project.title,
                    "vocabulary": doc.project.vocabulary,
                }))
            })
        }

        "addTrim" => {
            let project_id = require_str(args, "projectId")?;
            let start_sec = args
                .get("startSec")
                .and_then(Value::as_f64)
                .ok_or_else(|| anyhow::anyhow!("missing `startSec`"))?;
            let end_sec = args
                .get("endSec")
                .and_then(Value::as_f64)
                .ok_or_else(|| anyhow::anyhow!("missing `endSec`"))?;
            if !start_sec.is_finite() || !end_sec.is_finite() || start_sec < 0.0 || end_sec <= start_sec {
                bail!("invalid trim range [{start_sec}, {end_sec}]");
            }
            let requested_asset = args
                .get("assetId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let reason = args
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("mcp trim")
                .to_string();

            apply_project_mutation(ctx, name, project_id, true, |doc| {
                let source_trim = requested_asset.is_some() || doc.timeline.clips.is_empty();
                let asset_id = requested_asset
                    .or_else(|| doc.project.primary_asset_id.clone())
                    .or_else(|| doc.assets.first().map(|a| a.id.clone()))
                    .unwrap_or_else(|| "asset_primary".to_string());
                let trim_id = next_unique_id("trim");
                let trim = AxcutTrimRange {
                    id: trim_id.clone(),
                    asset_id: asset_id.clone(),
                    clip_id: None,
                    start_sec,
                    end_sec,
                    reason,
                    origin: RegionOrigin::Agent,
                };
                let parts = if source_trim {
                    vec![trim]
                } else {
                    pills::trim_fragments(
                        &doc.timeline.clips,
                        &trim,
                        SpanBounds {
                            start: start_sec,
                            end: end_sec,
                        },
                    )
                };
                let Some(first) = parts.first() else {
                    bail!("trim is outside the timeline");
                };
                let asset_id = first.asset_id.clone();
                doc.timeline.trim_ranges.extend(parts);
                Ok(json!({
                    "trimId": trim_id,
                    "assetId": asset_id,
                    "startSec": start_sec,
                    "endSec": end_sec,
                    "totalTrims": doc.timeline.trim_ranges.len(),
                }))
            })
        }

        "removeTrim" => {
            let project_id = require_str(args, "projectId")?;
            let trim_id = require_str(args, "trimId")?;
            apply_project_mutation(ctx, name, project_id, true, |doc| {
                if !pills::remove_trim_pill(doc, trim_id) {
                    bail!("trim `{trim_id}` not found");
                }
                Ok(json!({ "removed": trim_id, "totalTrims": doc.timeline.trim_ranges.len() }))
            })
        }

        "addZoom" => {
            let project_id = require_str(args, "projectId")?;
            let start_ms = args
                .get("startMs")
                .and_then(Value::as_f64)
                .ok_or_else(|| anyhow::anyhow!("missing `startMs`"))?;
            let end_ms = args
                .get("endMs")
                .and_then(Value::as_f64)
                .ok_or_else(|| anyhow::anyhow!("missing `endMs`"))?;
            if !start_ms.is_finite() || !end_ms.is_finite() || start_ms < 0.0 || end_ms <= start_ms {
                bail!("invalid zoom range [{start_ms}, {end_ms}]");
            }
            let depth = args.get("depth").and_then(Value::as_u64).unwrap_or(2).clamp(1, 6) as u8;
            let cx = args.get("cx").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0, 1.0);
            let cy = args.get("cy").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0, 1.0);

            apply_project_mutation(ctx, name, project_id, true, |doc| {
                let zoom_id = next_unique_id("zoom");
                let zoom = AxcutZoomRegion {
                    id: zoom_id.clone(),
                    start_ms,
                    end_ms,
                    clip_id: None,
                    source_start_sec: None,
                    source_end_sec: None,
                    depth,
                    focus: ZoomFocus { cx, cy },
                    focus_mode: Some(ZoomFocusMode::Manual),
                    rotation_preset: None,
                    custom_scale: None,
                    source: Some(ZoomSource::Manual),
                    hide_cursor: None,
                };
                let parts = pills::region_fragments(
                    &doc.timeline.clips,
                    &zoom,
                    SpanBounds {
                        start: start_ms / 1000.,
                        end: end_ms / 1000.,
                    },
                );
                if parts.is_empty() {
                    doc.zoom_ranges.push(zoom);
                } else {
                    doc.zoom_ranges.extend(parts);
                }
                Ok(json!({
                    "zoomId": zoom_id,
                    "startMs": start_ms,
                    "endMs": end_ms,
                    "depth": depth,
                    "totalZooms": doc.zoom_ranges.len(),
                }))
            })
        }

        "removeModifier" => {
            let project_id = require_str(args, "projectId")?;
            let id = require_str(args, "id")?;
            let kind = args.get("kind").and_then(Value::as_str);
            apply_project_mutation(ctx, name, project_id, true, |doc| {
                let mut removed = false;
                let mut removed_shader = false;
                if matches!(kind, None | Some("trim")) {
                    removed |= pills::remove_trim_pill(doc, id);
                }
                if matches!(kind, None | Some("zoom")) {
                    removed |= pills::remove_region_pill(&mut doc.zoom_ranges, id);
                }
                if matches!(kind, None | Some("annotation")) {
                    removed |= pills::remove_region_pill(&mut doc.annotations, id);
                }
                if matches!(kind, None | Some("shaderEffect")) {
                    let hit = doc
                        .shader_effect_ranges
                        .as_mut()
                        .is_some_and(|ranges| pills::remove_region_pill(ranges, id));
                    if hit {
                        openscreen_core::ai::prune_unused_shader_effects(doc);
                        removed = true;
                        removed_shader = true;
                    }
                }
                if !removed {
                    bail!("modifier `{id}` not found");
                }
                if removed_shader {
                    Ok(json!({ "removed": id, "kind": "shaderEffect" }))
                } else {
                    Ok(json!({ "removed": id }))
                }
            })
        }

        "checkShaderEffect" => {
            let empty = openscreen_core::document::create_empty_document(
                "shader_check",
                "Shader Check",
                "1970-01-01T00:00:00Z",
            );
            let args_json = serde_json::to_string(args)?;
            let checker_fn = ctx.shader_checker;
            let checker_ref: Option<&openscreen_core::ai::ShaderEffectChecker<'_>> =
                checker_fn.as_ref().map(|f| f as &openscreen_core::ai::ShaderEffectChecker<'_>);
            let exec = openscreen_core::ai::execute_agent_tool_with_checker(
                &empty,
                "checkShaderEffect",
                &args_json,
                false,
                checker_ref,
            );
            let val: Value =
                serde_json::from_str(&exec.result_json).unwrap_or_else(|_| json!({ "raw": exec.result_json }));
            if exec.ok {
                McpCallToolResult::ok_json(&val)
            } else {
                McpCallToolResult::err_json(&val)
            }
        }

        "getEffect" => {
            let project_id = require_str(args, "projectId")?;
            let doc = ctx.read_project(project_id)?;
            let args_json = serde_json::to_string(args)?;
            let exec = openscreen_core::ai::execute_agent_tool(&doc, "getEffect", &args_json, false);
            let val: Value =
                serde_json::from_str(&exec.result_json).unwrap_or_else(|_| json!({ "raw": exec.result_json }));
            if exec.ok {
                McpCallToolResult::ok_json(&val)
            } else {
                McpCallToolResult::err_json(&val)
            }
        }

        "addEffect" | "setEffect" | "setEffectDefinition" => {
            let project_id = require_str(args, "projectId")?;
            let args_json = serde_json::to_string(args)?;
            let checker_fn = ctx.shader_checker;
            apply_project_mutation(ctx, name, project_id, true, |doc| {
                let checker_ref: Option<&openscreen_core::ai::ShaderEffectChecker<'_>> =
                    checker_fn.as_ref().map(|f| f as &openscreen_core::ai::ShaderEffectChecker<'_>);
                let exec = openscreen_core::ai::execute_agent_tool_with_checker(
                    doc,
                    name,
                    &args_json,
                    true,
                    checker_ref,
                );
                let val: Value = serde_json::from_str(&exec.result_json)
                    .unwrap_or_else(|_| json!({ "error": exec.result_json }));
                if !exec.ok {
                    let msg = val
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("shader effect edit failed");
                    bail!("{msg}");
                }
                if let Some(updated) = exec.document {
                    *doc = updated;
                }
                Ok(val)
            })
        }

        "updateCaptions" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Edit {
                word_id: String,
                text: String,
            }
            let project_id = require_str(args, "projectId")?;
            let asset_id = args.get("assetId").and_then(Value::as_str).map(ToString::to_string);
            let edits_val = args
                .get("edits")
                .ok_or_else(|| anyhow::anyhow!("missing `edits` array"))?;
            let edits: Vec<Edit> = serde_json::from_value(edits_val.clone())?;
            if edits.is_empty() {
                bail!("`edits` array must not be empty");
            }

            apply_project_mutation(ctx, name, project_id, true, |doc| {
                use openscreen_core::commands::{apply_command_raw, DocumentCommand};
                let asset_id = if let Some(id) = args.get("clipId") {
                    let id = id
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("Invalid clipId"))?;
                    let c = doc
                        .timeline
                        .clips
                        .iter()
                        .find(|c| c.id == id)
                        .ok_or_else(|| anyhow::anyhow!("Unknown clipId"))?;
                    if asset_id.as_ref().is_some_and(|a| a != &c.asset_id) {
                        bail!("The selected clip no longer uses this asset");
                    }
                    let sheet = openscreen_core::narration::Sheet::new(doc);
                    if !edits.iter().all(|edit| {
                        sheet.pieces.iter().any(|p| {
                            doc.timeline.clips[p.clip].id == id
                                && p.word.as_ref() == Some(&edit.word_id)
                        })
                    }) {
                        bail!("A word is outside the selected clip");
                    }
                    Some(openscreen_core::narration_clips::isolate_clip(doc, id)?)
                } else {
                    asset_id
                };
                let count = edits.len();
                for edit in edits {
                    apply_command_raw(
                        doc,
                        DocumentCommand::UpdateTranscriptWord {
                            asset_id: asset_id.clone(),
                            word_id: edit.word_id,
                            text: edit.text,
                        },
                    )?;
                }
                Ok(json!({ "updatedWords": count }))
            })
        }

        "getAudioProviders" => {
            let env_has = |keys: &[&str]| -> bool {
                keys.iter()
                    .any(|k| std::env::var(k).ok().is_some_and(|v| !v.trim().is_empty()))
            };
            let is_configured = |id: &str| -> bool {
                if let Some(backend) = ctx.speech_backend.as_ref() {
                    backend.provider_configured(id)
                } else {
                    match id {
                        "fal" => env_has(&["FAL_KEY", "FAL_API_KEY"]),
                        "gemini" => env_has(&[
                            "GEMINI_API_KEY",
                            "GOOGLE_API_KEY",
                            "GOOGLE_GENERATIVE_AI_API_KEY",
                        ]),
                        "elevenlabs" => env_has(&["ELEVENLABS_API_KEY"]),
                        "heygen" => env_has(&["HEYGEN_API_KEY"]),
                        _ => false,
                    }
                }
            };
            let is_enabled = |id: &str| -> bool {
                if let Some(backend) = ctx.speech_backend.as_ref() {
                    backend.provider_enabled(id)
                } else {
                    id == "fal"
                }
            };
            McpCallToolResult::ok_json(&json!({
                "defaultProvider": "fal",
                "providers": [
                    { "id": "fal", "name": "fal.ai", "local": false, "enabled": is_enabled("fal"), "configured": is_configured("fal"), "supportsVideoContinuity": true },
                    { "id": "elevenlabs", "name": "ElevenLabs", "local": false, "enabled": is_enabled("elevenlabs"), "configured": is_configured("elevenlabs"), "supportsVideoContinuity": true },
                    { "id": "kokoro", "name": "Kokoro ONNX", "local": true, "enabled": is_enabled("kokoro"), "configured": is_configured("kokoro"), "supportsVideoContinuity": false },
                    { "id": "piper", "name": "Piper ONNX", "local": true, "enabled": is_enabled("piper"), "configured": is_configured("piper"), "supportsVideoContinuity": false },
                    { "id": "gemini", "name": "Gemini TTS", "local": false, "enabled": is_enabled("gemini"), "configured": is_configured("gemini"), "supportsVideoContinuity": true },
                    { "id": "heygen", "name": "HeyGen", "local": false, "enabled": is_enabled("heygen"), "configured": is_configured("heygen"), "supportsVideoContinuity": true }
                ],
                "voiceEnhance": {
                    "supported": true,
                    "presets": ["studio", "podcast", "clear-voice"]
                }
            }))
        }

        "setAudioSettings" => {
            let project_id = require_str(args, "projectId")?;
            let mute_rec = args.get("muteRecording").and_then(Value::as_bool);
            let gain_db = args.get("outputGainDb").and_then(Value::as_f64);
            let voice_enhance = args.get("voiceEnhance").cloned();
            if mute_rec.is_none() && gain_db.is_none() && voice_enhance.is_none() {
                bail!("at least one audio setting field must be specified");
            }
            apply_project_mutation(ctx, name, project_id, true, |doc| {
                if !doc.legacy_editor.as_ref().is_some_and(Value::is_object) {
                    doc.legacy_editor = Some(json!({}));
                }
                let obj = doc
                    .legacy_editor
                    .as_mut()
                    .and_then(Value::as_object_mut)
                    .expect("legacyEditor object");
                if let Some(m) = mute_rec {
                    obj.insert("muteRecording".into(), Value::Bool(m));
                    obj.insert("recordingMuted".into(), Value::Bool(m));
                }
                if let Some(g) = gain_db {
                    obj.insert("outputGainDb".into(), json!(g.clamp(-60.0, 24.0)));
                }
                if let Some(ve) = voice_enhance {
                    obj.insert("voiceEnhance".into(), ve);
                }
                Ok(json!({
                    "projectId": doc.project.id,
                    "audioSettings": doc.legacy_editor,
                }))
            })
        }

        "generateTranscriptVoice" => {
            let project_id = require_str(args, "projectId")?;
            let provider = args
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("fal")
                .to_ascii_lowercase();
            if !["fal", "gemini", "elevenlabs", "kokoro", "piper", "heygen"]
                .contains(&provider.as_str())
            {
                bail!("unsupported TTS provider `{provider}`");
            }
            let provider_enabled = ctx
                .speech_backend
                .as_ref()
                .map(|b| b.provider_enabled(&provider))
                .unwrap_or_else(|| provider == "fal");
            if !provider_enabled {
                bail!("Temporarily disabled; use fal (provider `{provider}`)");
            }
            let explicit_text = args
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let start_ms = args
                .get("startMs")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .max(0.0);
            let req_end_ms = args.get("endMs").and_then(Value::as_f64);

            apply_project_mutation(ctx, name, project_id, true, |doc| {
                narration::schedule_voice(ctx, doc, explicit_text, start_ms, req_end_ms)
            })
        }

        "insertTranscriptSpeech" => {
            let project_id = require_str(args, "projectId")?;
            let text = require_str(args, "text")?.trim().to_owned();
            if text.is_empty() {
                bail!("`text` must not be empty");
            }
            let provider = args
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("fal")
                .to_ascii_lowercase();
            if !["fal", "gemini", "elevenlabs", "heygen", "kokoro", "piper"]
                .contains(&provider.as_str())
            {
                bail!("unsupported TTS provider `{provider}`");
            }
            let mode_str = args
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("voice")
                .to_ascii_lowercase();
            let subtitle_only = matches!(mode_str.as_str(), "subtitle-only" | "subtitle");
            let provider_enabled = ctx
                .speech_backend
                .as_ref()
                .map(|b| b.provider_enabled(&provider))
                .unwrap_or_else(|| provider == "fal");
            if !subtitle_only && !provider_enabled {
                bail!("Temporarily disabled; use fal (provider `{provider}`)");
            }
            let voice = args
                .get("voice")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let asset_id = args
                .get("assetId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let anchor_word_id = args
                .get("anchorWordId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let side = match args
                .get("side")
                .and_then(Value::as_str)
                .unwrap_or("after")
                .to_ascii_lowercase()
                .as_str()
            {
                "before" => "before".to_owned(),
                _ => "after".to_owned(),
            };
            let webcam_mode_str = args
                .get("webcamMode")
                .and_then(Value::as_str)
                .unwrap_or("hide-webcam")
                .to_ascii_lowercase();
            let animate_webcam_pip =
                matches!(webcam_mode_str.as_str(), "animate-pip" | "video" | "pip");

            let req = McpInsertSpeechRequest {
                text: text.clone(),
                provider: provider.clone(),
                voice: voice.clone(),
                subtitle_only,
                asset_id: asset_id.clone(),
                anchor_word_id: anchor_word_id.clone(),
                side: side.clone(),
                animate_webcam_pip,
            };

            apply_project_mutation(ctx, name, project_id, true, |doc| {
                if let Some(backend) = ctx.speech_backend.as_ref() {
                    let out = backend.insert_speech_into_doc(doc, &req)?;
                    return Ok(serde_json::to_value(out)?);
                }
                if !subtitle_only {
                    bail!("no live TTS backend attached to MCP context (pass mode='subtitle-only' or run through OpenScreen's built-in MCP server)");
                }
                // Standalone subtitle-only atomic clip fallback using pure openscreen-core types.
                let dur = ((text.split_whitespace().count() as f64) * 0.42).clamp(1.2, 12.0);
                let synth_asset_id = format!("ext:{}", next_unique_id("synth"));
                let synth_clip_id = next_unique_id("clip_synth");
                let parent_asset_id = asset_id
                    .clone()
                    .or_else(|| doc.timeline.clips.last().map(|c| c.asset_id.clone()))
                    .unwrap_or_default();
                let split_src = doc
                    .timeline
                    .clips
                    .last()
                    .map(|c| c.resolved_source_end_sec())
                    .unwrap_or(0.0);
                let seg_id = next_unique_id("seg_synth");
                let tokens: Vec<&str> = text.split_whitespace().collect();
                let step = dur / (tokens.len().max(1) as f64);
                let mut words = Vec::with_capacity(tokens.len());
                let mut word_ids = Vec::with_capacity(tokens.len());
                for (i, tok) in tokens.into_iter().enumerate() {
                    let wid = next_unique_id("word_synth");
                    word_ids.push(wid.clone());
                    words.push(AxcutWord {
                        fragment_of: None,
                        keep_voice: false,
                        camera_requested: None,
                        id: wid,
                        segment_id: seg_id.clone(),
                        start_sec: i as f64 * step,
                        end_sec: ((i + 1) as f64 * step).min(dur),
                        text: tok.to_owned(),
                        original_text: None,
                        source: Some(WordSource::Synth),
                    });
                }
                doc.assets.push(AxcutAsset {
                    id: synth_asset_id.clone(),
                    kind: AssetKind::Video,
                    label: text.chars().take(36).collect(),
                    original_path: String::new(),
                    proxy_path: None,
                    waveform_path: None,
                    duration_sec: Some(dur),
                    size_bytes: None,
                    video: None,
                    audio: None,
                    transcription_failure: None,
                    camera_track: None,
                });
                doc.transcripts.push(AxcutTranscript {
                    asset_id: synth_asset_id.clone(),
                    language: "en".into(),
                    source_dsl_path: None,
                    source_json_path: None,
                    segments: vec![AxcutTranscriptSegment {
                        id: seg_id,
                        kind: TranscriptSegmentKind::Speech,
                        start_sec: 0.0,
                        end_sec: dur,
                        text: text.clone(),
                        word_ids: word_ids.clone(),
                    }],
                    words,
                });
                doc.timeline.clips.push(AxcutClip {
                    id: synth_clip_id.clone(),
                    asset_id: synth_asset_id.clone(),
                    source_start_sec: 0.0,
                    source_end_sec: Some(dur),
                    timeline_start_sec: 0.0,
                    timeline_end_sec: dur,
                    word_refs: word_ids.clone(),
                    origin: RegionOrigin::Agent,
                    reason: "AI Speech (subtitle-only)".into(),
                    crop_region: None,
                    rotation: None,
                    inserted_speech: Some(InsertedSpeechMeta {
                        text: text.clone(),
                        provider: "subtitle".into(),
                        voice_id: String::new(),
                        mode: InsertedSpeechMode::SubtitleOnly,
                        webcam_mode: InsertedWebcamMode::HideWebcam,
                        parent_source_asset_id: parent_asset_id,
                        split_source_sec: split_src,
                        animated_webcam_path: None,
                    }),
                    sound: None,
                });
                doc.timeline.clips = resequence_clips(&doc.timeline.clips);
                Ok(serde_json::to_value(McpInsertSpeechOutcome {
                    clip_id: synth_clip_id,
                    asset_id: synth_asset_id,
                    word_ids,
                    audio_path: None,
                    video_path: None,
                    duration_sec: dur,
                    provider: "subtitle".into(),
                    webcam_mode: "hide-webcam".into(),
                    fallback_notice: None,
                })?)
            })
        }

        "getAvatarStatus" => {
            let status = if let Some(backend) = ctx.speech_backend.as_ref() {
                backend.avatar_status()
            } else {
                McpAvatarStatus {
                    configured: false,
                    ready: false,
                    has_portrait: false,
                    has_voice_sample: false,
                    has_video_sample: false,
                    has_idle_loop: false,
                    voice_duration_sec: None,
                    portrait_path: None,
                    voice_sample_path: None,
                    idle_loop_path: None,
                    avatar_model: "omnihuman-v1.5".into(),
                    avatar_resolution: "1080p".into(),
                    fal_key_configured: std::env::var("FAL_KEY")
                        .ok()
                        .is_some_and(|v| !v.trim().is_empty()),
                    capture_script_en: "Hi, I'm recording my personal avatar in OpenScreen. I can now narrate product demos, intros, and walkthroughs naturally in my own voice.".into(),
                    capture_script_fr: "Bonjour, j'enregistre mon avatar personnel dans OpenScreen. Je peux désormais présenter mes démos, introductions et tutoriels naturellement avec ma propre voix.".into(),
                    next_steps: vec![
                        "Open AI Settings -> Voice & Lip-Sync (or call configureAvatar with openStudio: true) so the user can record a guided 10s take with camera & mic.".into(),
                        "Or ask the user for local portraitPath (PNG/JPG) + optional voiceSamplePath (WAV/MP3) and call configureAvatar.".into(),
                    ],
                }
            };
            McpCallToolResult::ok_json(&json!(status))
        }

        "configureAvatar" => {
            if !ctx.edits_enabled() {
                return consent_refusal(name);
            }
            let Some(backend) = ctx.speech_backend.as_ref() else {
                return McpCallToolResult::err_json(&json!({
                    "error": "avatar_backend_unavailable",
                    "message": "Avatar configuration requires the running OpenScreen app MCP server."
                }));
            };
            let req = McpConfigureAvatarRequest {
                video_sample_path: args
                    .get("videoSamplePath")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                portrait_path: args
                    .get("portraitPath")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                voice_sample_path: args
                    .get("voiceSamplePath")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                voice_transcript: args
                    .get("voiceTranscript")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                avatar_model: args
                    .get("avatarModel")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                resolution: args
                    .get("resolution")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                style_prompt: args
                    .get("stylePrompt")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                open_studio: args
                    .get("openStudio")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                clear: args.get("clear").and_then(Value::as_bool).unwrap_or(false),
            };
            let status = backend.configure_avatar(&req)?;
            McpCallToolResult::ok_json(&json!({
                "status": status,
                "openedStudio": req.open_studio
            }))
        }

        "generateAvatarClip" => {
            let project_id = require_str(args, "projectId")?;
            let from_clip_audio = args
                .get("fromClipAudio")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let script = args
                .get("script")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            if !from_clip_audio && script.is_empty() {
                return Ok(McpCallToolResult::err(
                    "`script` must not be empty unless `fromClipAudio` is true",
                ));
            }
            let Some(backend) = ctx.speech_backend.as_ref() else {
                return McpCallToolResult::err_json(&json!({
                    "error": "avatar_backend_unavailable",
                    "message": "Avatar generation requires the running OpenScreen app MCP server."
                }));
            };
            let status = backend.avatar_status();
            if !status.has_portrait {
                return McpCallToolResult::err_json(&json!({
                    "error": "avatar_not_configured",
                    "message": "Personal Avatar is not configured yet (portrait missing). Ask the user to either record a guided 10s take via configureAvatar({ openStudio: true }) or provide portraitPath + voiceSamplePath.",
                    "status": status
                }));
            }
            if !status.fal_key_configured {
                return McpCallToolResult::err_json(&json!({
                    "error": "missing_fal_key",
                    "message": "fal.ai API key is not configured. Ask the user to add their fal.ai key in AI Settings -> Voice & Lip-Sync."
                }));
            }
            let req = McpGenerateAvatarClipRequest {
                script,
                mode: if from_clip_audio {
                    "camera_overlay".to_owned()
                } else {
                    args.get("mode")
                        .and_then(Value::as_str)
                        .unwrap_or("append_clip")
                        .to_owned()
                },
                from_clip_audio,
                target_clip_id: args
                    .get("targetClipId")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                avatar_model: args
                    .get("avatarModel")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                resolution: args
                    .get("resolution")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                prompt: args
                    .get("prompt")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                language: args
                    .get("language")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            };
            let backend = Arc::clone(backend);
            apply_project_mutation(ctx, name, project_id, true, |doc| {
                let out = backend.generate_avatar_clip_into_doc(doc, &req)?;
                Ok(serde_json::to_value(out)?)
            })
        }

        "ensureAvatarIdleLoop" => {
            let Some(backend) = ctx.speech_backend.as_ref() else {
                return McpCallToolResult::err_json(&json!({
                    "error": "avatar_backend_unavailable",
                    "message": "Avatar idle-loop generation requires the running OpenScreen app MCP server."
                }));
            };
            let status = backend.avatar_status();
            if !status.has_portrait {
                return McpCallToolResult::err_json(&json!({
                    "error": "avatar_not_configured",
                    "message": "Personal Avatar is not configured yet (portrait missing).",
                    "status": status
                }));
            }
            if !status.has_idle_loop && !status.fal_key_configured {
                return McpCallToolResult::err_json(&json!({
                    "error": "missing_fal_key",
                    "message": "fal.ai API key is not configured."
                }));
            }
            let req = McpEnsureAvatarIdleLoopRequest {
                avatar_model: args
                    .get("avatarModel")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                resolution: args
                    .get("resolution")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            };
            let out = backend.ensure_avatar_idle_loop(&req)?;
            McpCallToolResult::ok_json(&out)
        }

        "generateAvatarTimeline" => {
            let project_id = require_str(args, "projectId")?;
            let segs_arr = args
                .get("segments")
                .and_then(Value::as_array)
                .ok_or_else(|| anyhow::anyhow!("missing required array argument `segments`"))?;
            let mut segments = Vec::with_capacity(segs_arr.len());
            for item in segs_arr {
                let start_sec = item
                    .get("startSec")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    .max(0.0);
                let text = item
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                if !text.is_empty() {
                    segments.push(McpAvatarTimelineSegmentInput { start_sec, text });
                }
            }
            if segments.is_empty() {
                return Ok(McpCallToolResult::err(
                    "`segments` must contain at least one cue with non-empty `text`",
                ));
            }
            let Some(backend) = ctx.speech_backend.as_ref() else {
                return McpCallToolResult::err_json(&json!({
                    "error": "avatar_backend_unavailable",
                    "message": "Avatar timeline generation requires the running OpenScreen app MCP server."
                }));
            };
            let status = backend.avatar_status();
            if !status.has_portrait {
                return McpCallToolResult::err_json(&json!({
                    "error": "avatar_not_configured",
                    "message": "Personal Avatar is not configured yet (portrait missing).",
                    "status": status
                }));
            }
            if !status.fal_key_configured {
                return McpCallToolResult::err_json(&json!({
                    "error": "missing_fal_key",
                    "message": "fal.ai API key is not configured."
                }));
            }
            let req = McpGenerateAvatarTimelineRequest {
                clip_id: args
                    .get("clipId")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                segments,
                avatar_model: args
                    .get("avatarModel")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                resolution: args
                    .get("resolution")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                prompt: args
                    .get("prompt")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                language: args
                    .get("language")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            };
            let backend = Arc::clone(backend);
            apply_project_mutation(ctx, name, project_id, true, |doc| {
                let out = backend.generate_avatar_timeline_into_doc(doc, &req)?;
                Ok(serde_json::to_value(out)?)
            })
        }

        "switchClipCameraSource" => {
            let project_id = require_str(args, "projectId")?;
            let source_str = require_str(args, "source")?;
            let target = match source_str.to_ascii_lowercase().as_str() {
                "recorded" => openscreen_core::document::CameraTrackSource::Recorded,
                "avatar" => openscreen_core::document::CameraTrackSource::Avatar,
                other => {
                    return Ok(McpCallToolResult::err(format!(
                        "invalid `source` `{other}` — expected `recorded` or `avatar`"
                    )));
                }
            };
            let clip_id = args.get("clipId").and_then(Value::as_str).map(str::to_owned);
            let Some(backend) = ctx.speech_backend.as_ref() else {
                return McpCallToolResult::err_json(&json!({
                    "error": "avatar_backend_unavailable",
                    "message": "Camera source switching requires the running OpenScreen app MCP server."
                }));
            };
            let backend = Arc::clone(backend);
            apply_project_mutation(ctx, name, project_id, false, |doc| {
                backend.switch_clip_camera_source_in_doc(doc, clip_id.as_deref(), target)
            })
        }

        _ => Ok(McpCallToolResult::err(format!("Unknown MCP tool `{name}`"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::create_empty_document;
    use openscreen_core::store::ProjectStore;

    #[test]
    fn audio_ai_and_tts_mcp_tools_respect_gates_and_mutate_project() {
        let dir = std::env::temp_dir().join(format!("os_mcp_tts_{}", next_unique_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let store = ProjectStore::new(&dir);
        let doc = create_empty_document("p1", "TTS Test", "2026-12-12T00:00:00Z");
        store.save_project(doc.clone()).unwrap();

        let ctx = McpCoreContext::new(ProjectStore::new(&dir), false);
        let prov = call_tool(&ctx, "getAudioProviders", &json!({}));
        assert!(!prov.is_error);
        assert!(prov.content[0].text.contains("heygen"));
        assert!(prov.content[0].text.contains("kokoro"));

        // Consent refusal when mcpEditsEnabled is false
        let denied = call_tool(
            &ctx,
            "setAudioSettings",
            &json!({ "projectId": "p1", "muteRecording": true }),
        );
        assert!(denied.is_error);
        assert!(denied.content[0].text.contains("consent_required"));

        // Enable edits without checkpoint -> checkpoint_required (with active provider `fal`)
        ctx.set_edits_enabled(true);
        let no_ckpt = call_tool(
            &ctx,
            "generateTranscriptVoice",
            &json!({ "projectId": "p1", "provider": "fal", "text": "Bonjour" }),
        );
        assert!(no_ckpt.is_error);
        assert!(no_ckpt.content[0].text.contains("checkpoint_required"));

        // Create checkpoint and run both mutating tools
        assert!(!call_tool(&ctx, "createCheckpoint", &json!({ "projectId": "p1" })).is_error);
        let upd = call_tool(
            &ctx,
            "setAudioSettings",
            &json!({
                "projectId": "p1",
                "muteRecording": true,
                "outputGainDb": 3.5,
                "voiceEnhance": { "enabled": true, "strength": 0.8, "preset": "studio" }
            }),
        );
        assert!(!upd.is_error, "{}", upd.content[0].text);

        // Disabled providers (`elevenlabs`, `heygen`) return clear message
        let disabled_el = call_tool(
            &ctx,
            "generateTranscriptVoice",
            &json!({ "projectId": "p1", "provider": "elevenlabs", "text": "Hello from ElevenLabs" }),
        );
        assert!(disabled_el.is_error);
        assert!(disabled_el.content[0].text.contains("Temporarily disabled; use fal"));

        let disabled_hg = call_tool(
            &ctx,
            "generateTranscriptVoice",
            &json!({ "projectId": "p1", "provider": "heygen", "text": "Hello from HeyGen" }),
        );
        assert!(disabled_hg.is_error);
        assert!(disabled_hg.content[0].text.contains("Temporarily disabled; use fal"));

        let gen = call_tool(
            &ctx,
            "generateTranscriptVoice",
            &json!({
                "projectId": "p1",
                "provider": "fal",
                "text": "Hello from fal.ai",
                "startMs": 500,
                "endMs": 2500
            }),
        );
        // A project without footage cannot take an overtype. In particular
        // never manufacture a voiceover with an asset ID and no backing file.
        assert!(gen.is_error);
        assert!(gen.content[0].text.contains("footage"));
        let saved = store.get_project("p1").unwrap();
        assert!(saved.audio_tracks.is_empty());
        assert_eq!(
            saved.legacy_editor.as_ref().unwrap()["muteRecording"],
            Value::Bool(true)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round15_mcp_get_audio_providers_redacted_and_insert_transcript_speech() {
        struct MockSpeechBackend;
        impl McpSpeechBackend for MockSpeechBackend {
            fn provider_configured(&self, provider_id: &str) -> bool {
                provider_id == "fal"
            }
            fn insert_speech_into_doc(
                &self,
                doc: &mut AxcutDocument,
                req: &McpInsertSpeechRequest,
            ) -> Result<McpInsertSpeechOutcome> {
                let cid = "clip_mock_synth".to_owned();
                let aid = "ext:synth_mock".to_owned();
                doc.timeline.clips.push(AxcutClip {
                    id: cid.clone(),
                    asset_id: aid.clone(),
                    source_start_sec: 0.0,
                    source_end_sec: Some(2.4),
                    timeline_start_sec: 0.0,
                    timeline_end_sec: 2.4,
                    word_refs: vec!["w_mock_1".into()],
                    origin: RegionOrigin::Agent,
                    reason: format!("AI Speech ({})", req.provider),
                    crop_region: None,
                    rotation: None,
                    inserted_speech: Some(InsertedSpeechMeta {
                        text: req.text.clone(),
                        provider: req.provider.clone(),
                        voice_id: req.voice.clone().unwrap_or_else(|| "Kore".into()),
                        mode: InsertedSpeechMode::Voice,
                        webcam_mode: InsertedWebcamMode::HideWebcam,
                        parent_source_asset_id: "a1".into(),
                        split_source_sec: 0.0,
                        animated_webcam_path: None,
                    }),
                    sound: None,
                });
                Ok(McpInsertSpeechOutcome {
                    clip_id: cid,
                    asset_id: aid,
                    word_ids: vec!["w_mock_1".into()],
                    audio_path: Some("mock.wav".into()),
                    video_path: Some("mock.mp4".into()),
                    duration_sec: 2.4,
                    provider: req.provider.clone(),
                    webcam_mode: "hide-webcam".into(),
                    fallback_notice: None,
                })
            }
        }

        let dir = std::env::temp_dir().join(format!("os_mcp_r15_{}", next_unique_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let store = ProjectStore::new(&dir);
        let doc = create_empty_document("p_r15", "R15 MCP", "2026-12-14T00:00:00Z");
        store.save_project(doc).unwrap();

        // 1. getAudioProviders returns redacted `configured`, `enabled`, & `supportsVideoContinuity`
        let ctx = McpCoreContext::new(ProjectStore::new(&dir), false)
            .with_speech_backend(Arc::new(MockSpeechBackend));
        let provs = call_tool(&ctx, "getAudioProviders", &json!({}));
        assert!(!provs.is_error);
        let prov_json: Value = serde_json::from_str(&provs.content[0].text).unwrap();
        assert_eq!(prov_json["defaultProvider"], "fal");
        let list = prov_json["providers"].as_array().unwrap();
        let fal = list.iter().find(|p| p["id"] == "fal").unwrap();
        assert_eq!(fal["enabled"], Value::Bool(true));
        assert_eq!(fal["configured"], Value::Bool(true));
        assert_eq!(fal["supportsVideoContinuity"], Value::Bool(true));
        let el = list.iter().find(|p| p["id"] == "elevenlabs").unwrap();
        assert_eq!(el["enabled"], Value::Bool(false));
        assert_eq!(el["configured"], Value::Bool(false));
        let gem = list.iter().find(|p| p["id"] == "gemini").unwrap();
        assert_eq!(gem["enabled"], Value::Bool(false));
        assert_eq!(gem["configured"], Value::Bool(false));
        let hg = list.iter().find(|p| p["id"] == "heygen").unwrap();
        assert_eq!(hg["enabled"], Value::Bool(false));
        assert!(!provs.content[0].text.contains("sk_"));

        // 2. Consent gate enforced when allowEdits is OFF
        let blocked = call_tool(
            &ctx,
            "insertTranscriptSpeech",
            &json!({ "projectId": "p_r15", "text": "Missed sentence" }),
        );
        assert!(blocked.is_error);
        assert!(blocked.content[0].text.contains("consent_required"));

        // 3. Disabled ElevenLabs/Gemini rejected cleanly while enabled `fal` succeeds with ZERO layout_regions
        ctx.set_edits_enabled(true);
        let cp = call_tool(&ctx, "createCheckpoint", &json!({ "projectId": "p_r15" }));
        assert!(!cp.is_error);
        let gem_denied = call_tool(
            &ctx,
            "insertTranscriptSpeech",
            &json!({
                "projectId": "p_r15",
                "text": "Should reject disabled Gemini",
                "provider": "gemini"
            }),
        );
        assert!(gem_denied.is_error);
        assert!(gem_denied.content[0].text.contains("Temporarily disabled; use fal"));
        let el_denied = call_tool(
            &ctx,
            "insertTranscriptSpeech",
            &json!({
                "projectId": "p_r15",
                "text": "Should reject disabled ElevenLabs",
                "provider": "elevenlabs"
            }),
        );
        assert!(el_denied.is_error);
        assert!(el_denied.content[0].text.contains("Temporarily disabled; use fal"));
        let ins = call_tool(
            &ctx,
            "insertTranscriptSpeech",
            &json!({
                "projectId": "p_r15",
                "text": "Let me show export presets",
                "webcamMode": "hide-webcam"
            }),
        );
        assert!(!ins.is_error, "{}", ins.content[0].text);
        let saved = store.get_project("p_r15").unwrap();
        assert_eq!(saved.timeline.clips.len(), 1);
        assert!(saved.timeline.clips[0].is_synth_speech());
        assert_eq!(
            saved.timeline.clips[0]
                .inserted_speech
                .as_ref()
                .unwrap()
                .provider,
            "fal"
        );
        assert!(saved.layout_regions.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn offmenu_mcp_tools_add_get_set_definition_check_and_remove_shader_effect() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_mcp_offmenu_{}",
            next_unique_id("t")
        ));
        let store = ProjectStore::new(&dir);
        let mut doc = openscreen_core::document::create_empty_document(
            "p_fx",
            "Off-Menu FX",
            "2026-12-19T00:00:00Z",
        );
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        store.save_project(doc).unwrap();
        let mut ctx = McpCoreContext::new(ProjectStore::new(&dir), true);
        ctx.require_checkpoint_for_closed = false;

        let check = call_tool(
            &ctx,
            "checkShaderEffect",
            &json!({ "code": "fn effect(uv: vec2<f32>) -> vec4<f32> { return frame(uv); }" }),
        );
        assert!(!check.is_error, "checkShaderEffect failed: {}", check.content[0].text);

        let add = call_tool(
            &ctx,
            "addEffect",
            &json!({
                "projectId": "p_fx",
                "startSec": 1.0,
                "endSec": 5.0,
                "effect": {
                    "name": "Sepia",
                    "description": "Warm sepia look",
                    "code": "fn effect(uv: vec2<f32>) -> vec4<f32> { let c = frame(uv); return vec4<f32>(c.rgb * vec3<f32>(1.0, 0.9, 0.7), c.a); }"
                }
            }),
        );
        assert!(!add.is_error, "addEffect failed: {}", add.content[0].text);
        let add_val: Value = serde_json::from_str(&add.content[0].text).unwrap();
        let effect_id = add_val["effectId"].as_str().unwrap().to_owned();
        let region_id = add_val["effectRegionId"].as_str().unwrap().to_owned();

        let summary = call_tool(&ctx, "getProjectSummary", &json!({ "projectId": "p_fx" }));
        assert!(!summary.is_error);
        let summary_val: Value = serde_json::from_str(&summary.content[0].text).unwrap();
        assert_eq!(summary_val["effects"].as_array().unwrap().len(), 1);
        assert_eq!(summary_val["effectDefinitions"].as_array().unwrap().len(), 1);

        let got = call_tool(
            &ctx,
            "getEffect",
            &json!({ "projectId": "p_fx", "effectId": effect_id }),
        );
        assert!(!got.is_error);
        assert!(got.content[0].text.contains("Sepia"));

        let removed = call_tool(
            &ctx,
            "removeModifier",
            &json!({ "projectId": "p_fx", "id": region_id, "kind": "shaderEffect" }),
        );
        assert!(!removed.is_error, "removeModifier failed: {}", removed.content[0].text);
        let final_doc = store.get_project("p_fx").unwrap();
        assert!(final_doc.shader_effect_ranges.as_deref().unwrap_or(&[]).is_empty());
        assert!(final_doc.shader_effects.as_deref().unwrap_or(&[]).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_shader_effect_schema_documents_exact_param_variants() {
        let defs = list_tool_definitions();
        let tool = defs
            .iter()
            .find(|d| d.name == "checkShaderEffect")
            .expect("checkShaderEffect tool must be listed");
        let variants = tool.input_schema["properties"]["params"]["items"]["oneOf"]
            .as_array()
            .expect("params.items.oneOf must list parameter variants");
        let types: Vec<&str> = variants
            .iter()
            .filter_map(|v| v["properties"]["type"]["enum"][0].as_str())
            .collect();
        assert_eq!(types, vec!["number", "toggle", "color", "point"]);
        let num_req: Vec<&str> = variants[0]["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(num_req.contains(&"min"));
        assert!(num_req.contains(&"max"));
        assert!(num_req.contains(&"default"));
    }

    #[test]
    fn timeline_mcp_tools_cover_annotations_zoom_move_layout_and_custom_filename() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_mcp_timeline_{}",
            next_unique_id("t")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut doc = openscreen_core::document::create_empty_document(
            "proj_custom",
            "Timeline MCP",
            "2026-12-20T00:00:00Z",
        );
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        let custom_path = dir.join("my-demo-project.openscreen");
        openscreen_core::store::write_file_atomic(
            &custom_path,
            serde_json::to_string_pretty(&doc).unwrap().as_bytes(),
        )
        .unwrap();

        let ctx = McpCoreContext::new(ProjectStore::new(&dir), true);

        // Custom-filename project works through listProjects, getProjectSummary,
        // validateDocument, buildScene, and createCheckpoint.
        let listed = call_tool(&ctx, "listProjects", &json!({}));
        assert!(!listed.is_error, "{}", listed.content[0].text);
        let listed_val: Value = serde_json::from_str(&listed.content[0].text).unwrap();
        assert_eq!(
            listed_val["projects"][0]["filePath"].as_str().unwrap(),
            custom_path.to_string_lossy().as_ref()
        );
        assert!(!call_tool(&ctx, "getProjectSummary", &json!({ "projectId": "proj_custom" })).is_error);
        assert!(!call_tool(&ctx, "validateDocument", &json!({ "projectId": "proj_custom" })).is_error);
        assert!(!call_tool(&ctx, "buildScene", &json!({ "projectId": "proj_custom" })).is_error);
        assert!(!call_tool(&ctx, "createCheckpoint", &json!({ "projectId": "proj_custom" })).is_error);

        // addAnnotation for all 4 kinds (text, figure, blur, image)
        let ann_text = call_tool(
            &ctx,
            "addAnnotation",
            &json!({
                "projectId": "proj_custom",
                "kind": "text",
                "startMs": 500,
                "endMs": 2500,
                "content": "Hello",
                "x": 15,
                "y": 25,
                "width": 30,
                "height": 12
            }),
        );
        assert!(!ann_text.is_error, "{}", ann_text.content[0].text);
        let text_id = serde_json::from_str::<Value>(&ann_text.content[0].text).unwrap()
            ["annotationId"]
            .as_str()
            .unwrap()
            .to_owned();

        let ann_fig = call_tool(
            &ctx,
            "addAnnotation",
            &json!({
                "projectId": "proj_custom",
                "kind": "figure",
                "startMs": 1000,
                "endMs": 3000,
                "figureData": { "arrowDirection": "up-right", "color": "#ff0000", "strokeWidth": 6 }
            }),
        );
        assert!(!ann_fig.is_error, "{}", ann_fig.content[0].text);

        let ann_blur = call_tool(
            &ctx,
            "addAnnotation",
            &json!({
                "projectId": "proj_custom",
                "kind": "blur",
                "startMs": 2000,
                "endMs": 4000,
                "blurData": { "type": "blur", "shape": "oval", "color": "black", "intensity": 18, "blockSize": 10 }
            }),
        );
        assert!(!ann_blur.is_error, "{}", ann_blur.content[0].text);

        let ann_img = call_tool(
            &ctx,
            "addAnnotation",
            &json!({
                "projectId": "proj_custom",
                "kind": "image",
                "startMs": 3000,
                "endMs": 5000,
                "content": "https://example.com/logo.png"
            }),
        );
        assert!(!ann_img.is_error, "{}", ann_img.content[0].text);

        // moveAnnotation updates range + position + size + content.
        let moved_ann = call_tool(
            &ctx,
            "moveAnnotation",
            &json!({
                "projectId": "proj_custom",
                "id": text_id,
                "startMs": 1500,
                "endMs": 4500,
                "x": 40,
                "y": 60,
                "width": 35,
                "height": 18,
                "content": "Moved!"
            }),
        );
        assert!(!moved_ann.is_error, "{}", moved_ann.content[0].text);
        let moved_ann_val: Value = serde_json::from_str(&moved_ann.content[0].text).unwrap();
        assert_eq!(moved_ann_val["startMs"], 1500.0);
        assert_eq!(moved_ann_val["endMs"], 4500.0);
        assert_eq!(moved_ann_val["position"]["x"], 40.0);
        assert_eq!(moved_ann_val["size"]["width"], 35.0);

        // addZoom + moveZoom (time range, focus, depth, rotationPreset)
        let added_zoom = call_tool(
            &ctx,
            "addZoom",
            &json!({ "projectId": "proj_custom", "startMs": 1000, "endMs": 2000, "depth": 2 }),
        );
        assert!(!added_zoom.is_error, "{}", added_zoom.content[0].text);
        let zoom_id = serde_json::from_str::<Value>(&added_zoom.content[0].text).unwrap()["zoomId"]
            .as_str()
            .unwrap()
            .to_owned();
        let moved_zoom = call_tool(
            &ctx,
            "moveZoom",
            &json!({
                "projectId": "proj_custom",
                "id": zoom_id,
                "startMs": 2500,
                "endMs": 5500,
                "cx": 0.25,
                "cy": 0.75,
                "depth": 4,
                "rotationPreset": "orbit"
            }),
        );
        assert!(!moved_zoom.is_error, "{}", moved_zoom.content[0].text);
        let moved_zoom_val: Value = serde_json::from_str(&moved_zoom.content[0].text).unwrap();
        assert_eq!(moved_zoom_val["startMs"], 2500.0);
        assert_eq!(moved_zoom_val["endMs"], 5500.0);
        assert_eq!(moved_zoom_val["depth"], 4);
        assert_eq!(moved_zoom_val["focus"]["cx"], 0.25);
        assert_eq!(moved_zoom_val["rotationPreset"], "orbit");

        // setLayoutRegion over range [2, 6] creates 3 runs (pip / camera-only / pip).
        let set_lr = call_tool(
            &ctx,
            "setLayoutRegion",
            &json!({
                "projectId": "proj_custom",
                "startSec": 2.0,
                "endSec": 6.0,
                "preset": "camera-only"
            }),
        );
        assert!(!set_lr.is_error, "{}", set_lr.content[0].text);
        let lr_val: Value = serde_json::from_str(&set_lr.content[0].text).unwrap();
        let lr_id = lr_val["layoutRegionId"].as_str().unwrap().to_owned();
        assert_eq!(lr_val["startSec"], 2.0);
        assert_eq!(lr_val["endSec"], 6.0);
        assert_eq!(lr_val["totalLayoutRegions"], 3);

        // setLayoutRegion by id switches preset via SetLayoutPreset.
        let upd_lr = call_tool(
            &ctx,
            "setLayoutRegion",
            &json!({
                "projectId": "proj_custom",
                "id": lr_id,
                "preset": "dual-frame"
            }),
        );
        assert!(!upd_lr.is_error, "{}", upd_lr.content[0].text);
        let upd_lr_val: Value = serde_json::from_str(&upd_lr.content[0].text).unwrap();
        assert_eq!(upd_lr_val["preset"], "dual-frame");

        // removeLayoutRegion removes the layout change.
        let rem_lr = call_tool(
            &ctx,
            "removeLayoutRegion",
            &json!({ "projectId": "proj_custom", "id": lr_id }),
        );
        assert!(!rem_lr.is_error, "{}", rem_lr.content[0].text);

        // All changes persisted to the custom filename without creating proj_custom.openscreen.
        assert!(custom_path.is_file());
        assert!(!dir.join("proj_custom.openscreen").exists());
        let saved = ctx.store.get_project("proj_custom").unwrap();
        assert_eq!(saved.annotations.len(), 4);
        assert_eq!(
            saved
                .annotations
                .iter()
                .find(|a| a.id == text_id)
                .unwrap()
                .content,
            "Moved!"
        );
        assert_eq!(saved.zoom_ranges.len(), 1);
        assert_eq!(saved.zoom_ranges[0].rotation_preset, Some(openscreen_core::document::Rotation3DPreset::Orbit));

        // Invalid annotation kind is rejected cleanly.
        let bad_ann = call_tool(
            &ctx,
            "addAnnotation",
            &json!({
                "projectId": "proj_custom",
                "kind": "hologram",
                "startMs": 0,
                "endMs": 1000
            }),
        );
        assert!(bad_ann.is_error);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

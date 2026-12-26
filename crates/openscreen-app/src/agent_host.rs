//! Single Source of Truth (SSOT) `AgentToolHost` bridging `openscreen-core`'s
//! multi-turn `AgentLoop` directly to `openscreen-mcp`'s canonical tool registry
//! and in-process live document execution.
//!
//! Zero duplicated tool definitions: schemas, mutability classification, and
//! dispatch all derive directly from `openscreen_mcp::tools::list_tool_definitions()`
//! and `openscreen_mcp::tools::call_tool()`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use openscreen_core::ai::{
    run_agent_loop_with_host, AgentLoopConfig, AgentRunResult, AgentToolExecution, AgentToolHost,
    AgentTransport, ChatMessage,
};
use openscreen_core::document::AxcutDocument;
use openscreen_core::secrets::SecretStore;
use openscreen_core::store::ProjectStore;
use openscreen_mcp::tools::{
    call_tool, list_tool_definitions, McpCoreContext, McpToolDefinition,
};
use serde_json::{json, Value};

/// Recommended turn budget for in-app AI Chat so multi-step Transcript V3 workflows
/// (`getNarration` -> `editNarration` -> `reviewNarration` -> `generateNarration`)
/// and iterative timeline/shader edits never prematurely exhaust turns.
pub const DEFAULT_CHAT_MAX_TURNS: usize = 12;

/// Minimal explicit exclusion list of MCP tools that do not belong inside an
/// open single-project Chat panel (disk project-store management, closed-project
/// disk checkpoints, and full video export). Every other MCP tool is exposed
/// directly from `openscreen_mcp::tools::list_tool_definitions()`.
pub const CHAT_EXCLUDED_MCP_TOOLS: &[&str] = &[
    "listProjects",
    "createProject",
    "readCheckpoint",
    "createCheckpoint",
    "restoreCheckpoint",
    "exportVideo",
];

fn normalize_nested_schema(val: &mut Value) {
    match val {
        Value::Object(map) => {
            if let Some(const_val) = map.remove("const") {
                if const_val.is_string() && !map.contains_key("type") {
                    map.insert("type".into(), json!("string"));
                }
                map.insert("enum".into(), Value::Array(vec![const_val]));
            }
            if let Some(Value::Array(enum_vals)) = map.get("enum") {
                if !map.contains_key("type")
                    && !enum_vals.is_empty()
                    && enum_vals.iter().all(Value::is_string)
                {
                    map.insert("type".into(), json!("string"));
                }
            }
            if map.contains_key("properties") && !map.contains_key("type") {
                map.insert("type".into(), json!("object"));
            }
            if map.get("type").and_then(Value::as_str) == Some("array")
                && !map.contains_key("items")
            {
                map.insert("items".into(), json!({ "type": "object" }));
            }
            for v in map.values_mut() {
                normalize_nested_schema(v);
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                normalize_nested_schema(item);
            }
        }
        _ => {}
    }
}

fn normalize_chat_parameters_schema(mut schema: Value) -> Value {
    let mut stripped_project_id = false;
    if let Some(obj) = schema.as_object_mut() {
        if let Some(props) = obj.get_mut("properties").and_then(Value::as_object_mut) {
            if props.remove("projectId").is_some() {
                stripped_project_id = true;
            }
        } else {
            obj.insert("properties".into(), json!({}));
        }
        if let Some(req) = obj.get_mut("required").and_then(Value::as_array_mut) {
            req.retain(|v| v.as_str() != Some("projectId"));
            if req.is_empty() {
                obj.remove("required");
            }
        }
        if stripped_project_id {
            if let Some(min_props) = obj.get("minProperties").and_then(Value::as_u64) {
                let adjusted = min_props.saturating_sub(1).max(1);
                obj.insert("minProperties".into(), json!(adjusted));
            }
        }
        obj.insert("type".into(), json!("object"));
        obj.remove("oneOf");
        obj.remove("anyOf");
        obj.remove("allOf");
    } else {
        schema = json!({ "type": "object", "properties": {} });
    }
    normalize_nested_schema(&mut schema);
    schema
}

/// Live in-process `AgentToolHost` backed directly by `openscreen-mcp`.
pub struct McpAgentToolHost {
    ctx: McpCoreContext,
    live_doc: Arc<Mutex<AxcutDocument>>,
    definitions: Vec<McpToolDefinition>,
}

impl McpAgentToolHost {
    /// Construct a live-document MCP tool host using environment credentials (no OS vault).
    pub fn new(config_dir: PathBuf, doc: &AxcutDocument, allow_agent_edits: bool) -> Self {
        Self::with_vault(config_dir, doc, allow_agent_edits, None)
    }

    /// Construct a live-document MCP tool host with an optional OS/in-memory secret vault
    /// so `reviewNarration` / `generateNarration` / avatar tools resolve stored provider keys.
    pub fn with_vault(
        config_dir: PathBuf,
        doc: &AxcutDocument,
        allow_agent_edits: bool,
        vault: Option<Arc<dyn SecretStore + Send + Sync>>,
    ) -> Self {
        let live_doc = Arc::new(Mutex::new(doc.clone()));
        let mut ctx = McpCoreContext::new(
            ProjectStore::new(config_dir.join("projects")),
            allow_agent_edits,
        )
        .with_live_document(Arc::clone(&live_doc));
        ctx.require_checkpoint_for_closed = false;
        ctx.media_probe = Some(crate::media_probe::prepare_document);
        #[cfg(feature = "compositor-bridge")]
        {
            ctx.shader_checker = Some(crate::mcp_runtime::check_shader_effect_native);
        }
        ctx.perception = Some(crate::mcp_runtime::perception_backend(config_dir.clone()));
        ctx.speech_backend = Some(crate::mcp_runtime::narration_backend(config_dir, vault));

        let definitions: Vec<McpToolDefinition> = list_tool_definitions()
            .into_iter()
            .filter(|d| !CHAT_EXCLUDED_MCP_TOOLS.contains(&d.name))
            .collect();

        Self {
            ctx,
            live_doc,
            definitions,
        }
    }

    /// Inspect the filtered MCP tool definitions owned by this host.
    pub fn definitions(&self) -> &[McpToolDefinition] {
        &self.definitions
    }

    fn tool_definition(&self, name: &str) -> Option<&McpToolDefinition> {
        self.definitions.iter().find(|d| d.name == name)
    }

    fn tool_expects_project_id(&self, name: &str) -> bool {
        self.tool_definition(name).is_some_and(|def| {
            def.input_schema
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|props| props.contains_key("projectId"))
        })
    }
}

impl AgentToolHost for McpAgentToolHost {
    fn tool_schemas(&self) -> Vec<Value> {
        self.definitions
            .iter()
            .map(|def| {
                json!({
                    "type": "function",
                    "function": {
                        "name": def.name,
                        "description": def.description,
                        "parameters": normalize_chat_parameters_schema(def.input_schema.clone()),
                    }
                })
            })
            .collect()
    }

    fn is_mutating(&self, name: &str) -> bool {
        self.tool_definition(name)
            .map(|d| !d.annotations.read_only_hint)
            .unwrap_or(true)
    }

    fn system_prompt_extra(&self, allow_agent_edits: bool) -> String {
        let mut lines = vec![
            "## OpenScreen MCP Toolset (Live Editor Project)".to_string(),
            "You are connected directly to the active open project in memory; `projectId` is injected automatically (no disk checkpoint is required, and edits are undoable via Undo AI).".to_string(),
            "Inspect the open project with `getCurrentDocument` (or `getProjectSummary`), Transcript V3 with `getNarration`, visual output with `getFrames` / `getContactSheet`, pointer telemetry with `getCursorTrack`, audio loudness with `getAudioReport`, and embedded workflow guides/cookbooks with `listSkills` / `getSkill`.".to_string(),
            "For Transcript V3 narration, voiceover, and camera lip-sync: (1) call `getNarration` to inspect current text, offsets, and pending voice/camera items; (2) use `editNarration` for text edits, erase/cut, `setMedia`/`fill`, or `restore`; (3) call `reviewNarration` to preview the exact plan, cache hits, setup checks, and any paid provider cost (no network upload or charges); (4) if paid provider generation is required (`paid: true`), explain the plan and obtain explicit user approval first; (5) then call `generateNarration` with that `reviewId` and `allowPaid: true` (or `allowPaid: false` when cached-only).".to_string(),
            "You can also run local transcription (`transcribeClip`, `transcribeFile`), edit captions (`getCaptionSettings`, `setCaptionSettings`, `updateCaptions`, `exportCaptions`), edit timeline/layout (`addTrim`, `removeTrim`, `addZoom`, `moveZoom`, `addAnnotation`, `moveAnnotation`, `setLayoutRegion`, `removeLayoutRegion`, `removeModifier`, `setProjectInfo`), adjust audio/avatar (`getAudioProviders`, `setAudioSettings`, `getAvatarStatus`, `configureAvatar`, `switchClipCameraSource`), and author Off-Menu WGSL shader effects (`checkShaderEffect`, `addEffect`, `setEffect`, `setEffectDefinition`, `getEffect`).".to_string(),
        ];
        if !allow_agent_edits {
            lines.push(
                "Edits are currently DISABLED (`allowAgentEdits=false`). Only call read-only inspection tools (`getProjectSummary`, `getNarration`, `reviewNarration`, `getCaptionSettings`, `getAudioProviders`, `getAvatarStatus`, `getEffect`, `checkShaderEffect`, `validateDocument`, `buildScene`) and ask the user to enable AI edits before making changes."
                    .to_string(),
            );
        }
        lines.join("\n")
    }

    fn execute(
        &mut self,
        doc: &AxcutDocument,
        name: &str,
        args_json: &str,
        allow_agent_edits: bool,
    ) -> AgentToolExecution {
        if CHAT_EXCLUDED_MCP_TOOLS.contains(&name) || self.tool_definition(name).is_none() {
            return AgentToolExecution {
                ok: false,
                mutated: false,
                result_json: json!({
                    "error": format!("tool `{name}` is not available in live editor chat")
                })
                .to_string(),
                document: None,
            };
        }

        let trimmed = args_json.trim();
        let mut args: Value = if trimmed.is_empty() {
            json!({})
        } else {
            match serde_json::from_str(trimmed) {
                Ok(v) => v,
                Err(err) => {
                    return AgentToolExecution {
                        ok: false,
                        mutated: false,
                        result_json: json!({
                            "error": format!("invalid tool arguments JSON: {err}")
                        })
                        .to_string(),
                        document: None,
                    };
                }
            }
        };

        if self.tool_expects_project_id(name) {
            if let Some(obj) = args.as_object_mut() {
                let inline_doc = matches!(name, "validateDocument" | "buildScene")
                    && obj.contains_key("document");
                let has_project_id = obj
                    .get("projectId")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                if !inline_doc && !has_project_id {
                    obj.insert("projectId".into(), Value::String(doc.project.id.clone()));
                }
            }
        }

        if let Ok(mut guard) = self.live_doc.lock() {
            *guard = doc.clone();
        }
        self.ctx.set_edits_enabled(allow_agent_edits);

        let res = call_tool(&self.ctx, name, &args);
        let raw_text = res.joined_text();
        let result_json = if raw_text.trim().is_empty() {
            json!({ "ok": !res.is_error }).to_string()
        } else if serde_json::from_str::<Value>(&raw_text).is_ok() {
            raw_text
        } else if res.is_error {
            json!({ "error": raw_text }).to_string()
        } else {
            json!({ "text": raw_text }).to_string()
        };

        let updated = self
            .live_doc
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| doc.clone());
        let mutated = !res.is_error && updated != *doc;

        AgentToolExecution {
            ok: !res.is_error,
            mutated,
            result_json,
            document: mutated.then_some(updated),
        }
    }
}

/// Run a multi-turn AI Chat loop backed directly by the SSOT `openscreen-mcp` tool host.
pub fn run_mcp_chat_turn(
    config_dir: &Path,
    doc: &AxcutDocument,
    history: &[ChatMessage],
    user_prompt: &str,
    config: &AgentLoopConfig,
    transport: &mut dyn AgentTransport,
) -> Result<AgentRunResult> {
    run_mcp_chat_turn_with_vault(config_dir, doc, history, user_prompt, config, transport, None)
}

/// Run a multi-turn AI Chat loop backed directly by `openscreen-mcp`, passing an optional
/// OS/in-memory `SecretStore` so `reviewNarration`, `generateNarration`, and avatar tools
/// can read stored provider keys (e.g., `fal.ai`).
pub fn run_mcp_chat_turn_with_vault(
    config_dir: &Path,
    doc: &AxcutDocument,
    history: &[ChatMessage],
    user_prompt: &str,
    config: &AgentLoopConfig,
    transport: &mut dyn AgentTransport,
    vault: Option<Arc<dyn SecretStore + Send + Sync>>,
) -> Result<AgentRunResult> {
    let mut host = McpAgentToolHost::with_vault(
        config_dir.to_path_buf(),
        doc,
        config.allow_agent_edits,
        vault,
    );
    run_agent_loop_with_host(doc, history, user_prompt, config, transport, &mut host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    use openscreen_core::ai::{MockWireTransport, ModelToolCall, ModelTurnOutput};
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutTranscript,
        AxcutTranscriptSegment, AxcutWord, RegionOrigin, TranscriptSegmentKind, WordSource,
    };
    use openscreen_core::store::next_unique_id;

    fn sample_narration_doc() -> AxcutDocument {
        let mut doc = create_empty_document(
            "proj_ssot_narration",
            "SSOT Narration Demo",
            "2026-12-26T00:00:00Z",
        );
        doc.assets.push(AxcutAsset {
            id: "asset_1".into(),
            kind: AssetKind::Video,
            label: "demo.mp4".into(),
            original_path: "/nonexistent/demo.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.project.primary_asset_id = Some("asset_1".into());
        doc.timeline.clips.push(AxcutClip {
            id: "clip_1".into(),
            asset_id: "asset_1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: vec!["w1".into(), "w2".into()],
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        let tr = AxcutTranscript {
            asset_id: "asset_1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "seg_1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.0,
                end_sec: 2.5,
                text: "Hello world".into(),
                word_ids: vec!["w1".into(), "w2".into()],
            }],
            words: vec![
                AxcutWord {
                    id: "w1".into(),
                    segment_id: "seg_1".into(),
                    start_sec: 0.0,
                    end_sec: 1.2,
                    text: "Hello".into(),
                    original_text: Some("Original".into()),
                    source: Some(WordSource::User),
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                },
                AxcutWord {
                    id: "w2".into(),
                    segment_id: "seg_1".into(),
                    start_sec: 1.3,
                    end_sec: 2.5,
                    text: "world".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                },
            ],
        };
        doc.transcripts.push(tr.clone());
        doc.transcript = Some(tr);
        doc
    }

    fn assert_schema_provider_compatible(tool_name: &str, val: &Value, path: &str) {
        match val {
            Value::Object(map) => {
                assert!(
                    !map.contains_key("const"),
                    "tool `{tool_name}` at `{path}` must not contain raw `const` (convert to `enum`)"
                );
                if map.get("type").and_then(Value::as_str) == Some("array") {
                    assert!(
                        map.contains_key("items"),
                        "tool `{tool_name}` at `{path}` has `type: array` without `items`"
                    );
                }
                for (k, v) in map {
                    assert_schema_provider_compatible(tool_name, v, &format!("{path}.{k}"));
                }
            }
            Value::Array(arr) => {
                for (i, item) in arr.iter().enumerate() {
                    assert_schema_provider_compatible(tool_name, item, &format!("{path}[{i}]"));
                }
            }
            _ => {}
        }
    }

    #[test]
    fn ssot_lock_tool_schemas_match_openscreen_mcp_exactly_and_are_provider_valid() {
        let tmp = std::env::temp_dir().join(format!("os_ssot_lock_{}", next_unique_id("t")));
        let doc = sample_narration_doc();
        let host = McpAgentToolHost::new(tmp.clone(), &doc, true);

        let expected: BTreeSet<&str> = list_tool_definitions()
            .into_iter()
            .map(|d| d.name)
            .filter(|name| !CHAT_EXCLUDED_MCP_TOOLS.contains(name))
            .collect();

        let schemas = host.tool_schemas();
        let actual: BTreeSet<&str> = schemas
            .iter()
            .map(|s| s["function"]["name"].as_str().expect("function name"))
            .collect();

        assert_eq!(
            actual, expected,
            "McpAgentToolHost::tool_schemas() MUST equal list_tool_definitions() \\ CHAT_EXCLUDED_MCP_TOOLS"
        );

        // Explicitly assert key narration, transcript, timeline, layout, and shader tools exist.
        for required_tool in [
            "getNarration",
            "editNarration",
            "reviewNarration",
            "generateNarration",
            "transcribeClip",
            "getProjectSummary",
            "addZoom",
            "moveZoom",
            "addTrim",
            "removeTrim",
            "addAnnotation",
            "moveAnnotation",
            "setLayoutRegion",
            "removeLayoutRegion",
            "addEffect",
            "setEffect",
            "setEffectDefinition",
            "getEffect",
            "checkShaderEffect",
            "removeModifier",
            "updateCaptions",
            "getCaptionSettings",
            "setCaptionSettings",
            "setAudioSettings",
            "getAudioProviders",
            "getAvatarStatus",
            "configureAvatar",
            "switchClipCameraSource",
        ] {
            assert!(
                actual.contains(required_tool),
                "expected MCP tool `{required_tool}` to be exposed in Chat"
            );
        }

        for excluded in CHAT_EXCLUDED_MCP_TOOLS {
            assert!(
                !actual.contains(excluded),
                "excluded MCP tool `{excluded}` must not be exposed in Chat"
            );
        }

        // Every schema must be a valid provider-compatible OpenAI function tool with `projectId` stripped.
        for schema in &schemas {
            assert_eq!(schema["type"], "function");
            let func = &schema["function"];
            let name = func["name"].as_str().unwrap();
            let params = &func["parameters"];
            assert_eq!(
                params["type"], "object",
                "tool `{name}` parameters must have top-level type=object"
            );
            assert!(
                params.get("oneOf").is_none()
                    && params.get("anyOf").is_none()
                    && params.get("allOf").is_none(),
                "tool `{name}` parameters must not have top-level oneOf/anyOf/allOf"
            );
            let props = params["properties"]
                .as_object()
                .expect("parameters.properties must be an object");
            assert!(
                !props.contains_key("projectId"),
                "tool `{name}` must strip `projectId` from properties"
            );
            if let Some(req) = params.get("required").and_then(Value::as_array) {
                assert!(
                    !req.iter().any(|v| v.as_str() == Some("projectId")),
                    "tool `{name}` must strip `projectId` from required"
                );
            }
            assert_schema_provider_compatible(name, params, "parameters");
        }

        // Mutability mirrors McpToolDefinition.annotations.read_only_hint.
        assert!(!host.is_mutating("getNarration"));
        assert!(!host.is_mutating("reviewNarration"));
        assert!(!host.is_mutating("getProjectSummary"));
        assert!(host.is_mutating("editNarration"));
        assert!(host.is_mutating("generateNarration"));
        assert!(host.is_mutating("addZoom"));
        assert!(host.is_mutating("setLayoutRegion"));
    }

    #[test]
    fn in_process_multi_turn_narration_get_edit_review_mutates_memory_without_disk_writes() {
        let tmp = std::env::temp_dir().join(format!("os_ssot_nar_{}", next_unique_id("t")));
        let projects_dir = tmp.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();

        let disk_doc = sample_narration_doc();
        let store = ProjectStore::new(&projects_dir);
        store.save_project(disk_doc.clone()).unwrap();
        let disk_before = std::fs::read_to_string(
            projects_dir.join(format!("{}.openscreen", disk_doc.project.id)),
        )
        .unwrap();

        let mut live_doc = disk_doc.clone();
        live_doc.project.title = "Unsaved Editor Title".into();

        // Multi-turn flow:
        // Turn 1: getNarration
        // Turn 2: editNarration (overtype "Hello" -> "Bonjour" + setMedia voice=true)
        // Turn 3: reviewNarration (plans the pending voice passage)
        // Turn 4: final answer
        let mut transport = MockWireTransport::from_turns([
            ModelTurnOutput {
                text: String::new(),
                tool_calls: vec![ModelToolCall {
                    id: "call_1".into(),
                    name: "getNarration".into(),
                    arguments_json: "{}".into(),
                }],
                usage: None,
                raw_sse: None,
            },
            ModelTurnOutput {
                text: String::new(),
                tool_calls: vec![
                    ModelToolCall {
                        id: "call_2a".into(),
                        name: "editNarration".into(),
                        arguments_json: json!({
                            "edit": {
                                "op": "write",
                                "target": { "start": 0, "end": 5 },
                                "mode": "overtype",
                                "text": "Salut"
                            }
                        })
                        .to_string(),
                    },
                    ModelToolCall {
                        id: "call_2b".into(),
                        name: "editNarration".into(),
                        arguments_json: json!({
                            "edit": {
                                "op": "setMedia",
                                "target": { "start": 0, "end": 5 },
                                "voice": true
                            }
                        })
                        .to_string(),
                    },
                ],
                usage: None,
                raw_sse: None,
            },
            ModelTurnOutput {
                text: String::new(),
                tool_calls: vec![ModelToolCall {
                    id: "call_3".into(),
                    name: "reviewNarration".into(),
                    arguments_json: "{}".into(),
                }],
                usage: None,
                raw_sse: None,
            },
            ModelTurnOutput {
                text: "Reviewed the pending voice passage; please confirm to generate.".into(),
                tool_calls: Vec::new(),
                usage: None,
                raw_sse: None,
            },
        ]);

        let cfg = AgentLoopConfig {
            provider_id: "openai".into(),
            model: "gpt-4o".into(),
            allow_agent_edits: true,
            reasoning_effort: None,
            max_turns: DEFAULT_CHAT_MAX_TURNS,
        };
        let res = run_mcp_chat_turn(
            &tmp,
            &live_doc,
            &[],
            "Check my narration, change Hello to Salut, and prepare to generate voice.",
            &cfg,
            &mut transport,
        )
        .unwrap();

        assert_eq!(res.turns, 4);
        assert_eq!(res.wire_calls.len(), 4);
        assert!(res.wire_calls[0].ok, "getNarration failed: {}", res.wire_calls[0].result_json);
        assert!(!res.wire_calls[0].mutated_document);
        assert!(res.wire_calls[0].result_json.contains("Hello world"));

        assert!(res.wire_calls[1].ok, "editNarration(write) failed: {}", res.wire_calls[1].result_json);
        assert!(res.wire_calls[1].mutated_document);
        assert!(res.wire_calls[1].result_json.contains("Salut"));

        assert!(res.wire_calls[2].ok, "editNarration(setMedia) failed: {}", res.wire_calls[2].result_json);

        assert!(res.wire_calls[3].ok, "reviewNarration failed: {}", res.wire_calls[3].result_json);
        assert!(!res.wire_calls[3].mutated_document);
        let review_val: Value = serde_json::from_str(&res.wire_calls[3].result_json).unwrap();
        assert!(
            review_val.get("reviewId").is_some() || review_val.get("setup").is_some(),
            "reviewNarration must return real review payload: {review_val}"
        );

        assert!(res.mutated);
        assert_eq!(res.after.project.title, "Unsaved Editor Title");

        // Disk project file MUST be byte-for-byte untouched!
        let disk_after = std::fs::read_to_string(
            projects_dir.join(format!("{}.openscreen", disk_doc.project.id)),
        )
        .unwrap();
        assert_eq!(disk_before, disk_after, "in-process chat must never overwrite disk .openscreen");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn consent_guard_refuses_mutating_mcp_tools_when_allow_agent_edits_is_false() {
        let tmp = std::env::temp_dir().join(format!("os_ssot_consent_{}", next_unique_id("t")));
        let doc = sample_narration_doc();

        let mut transport = MockWireTransport::from_turns([
            ModelTurnOutput {
                text: String::new(),
                tool_calls: vec![ModelToolCall {
                    id: "c_zoom".into(),
                    name: "addZoom".into(),
                    arguments_json: json!({ "startMs": 1000, "endMs": 3000, "depth": 2 }).to_string(),
                }],
                usage: None,
                raw_sse: None,
            },
            ModelTurnOutput {
                text: "AI edits are disabled; please enable them to add the zoom.".into(),
                tool_calls: Vec::new(),
                usage: None,
                raw_sse: None,
            },
        ]);

        let cfg = AgentLoopConfig {
            provider_id: "openai".into(),
            model: "gpt-4o".into(),
            allow_agent_edits: false,
            reasoning_effort: None,
            max_turns: DEFAULT_CHAT_MAX_TURNS,
        };
        let res = run_mcp_chat_turn(&tmp, &doc, &[], "Zoom in at 1-3s.", &cfg, &mut transport)
            .unwrap();

        assert!(!res.mutated);
        assert_eq!(res.after, doc);
        assert_eq!(res.wire_calls.len(), 1);
        assert!(!res.wire_calls[0].ok);
        assert!(!res.wire_calls[0].mutated_document);
        assert!(res.wire_calls[0].result_json.contains("consent_required"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}

//! Automated 100% v2.5 + V3 MCP parity contract test.
//!
//! Reads the canonical plugin tool catalog (`plugin/evals/mocks/openscreen/_tools.json`)
//! and every `plugin/skills/openscreen-*/SKILL.md`, starts `McpServer::new(...)` (with
//! exporter enabled), calls `tools/list`, and verifies:
//! 1. 100% of tools in `_tools.json` are exposed by `openscreen-mcp`.
//! 2. 100% of OpenScreen MCP tools referenced in `plugin/skills/openscreen-*/SKILL.md`
//!    are exposed by `openscreen-mcp`.
//! 3. 100% of V3 native tools (`getNarration`, `editNarration`, `reviewNarration`,
//!    `generateNarration`, `transcribeClip`, `transcribeFile`, `checkShaderEffect`,
//!    `listSkills`, `getSkill`, etc.) are exposed by `openscreen-mcp`.
//! 4. Every registered tool has a unique name and valid `"type": "object"` JSON schema,
//!    with optional `projectId` (never in `"required"`).
//! 5. `listSkills` returns all 8 OpenScreen skills and `getSkill` returns the full
//!    WGSL cookbook (`openscreen-effects/references/cookbook.md`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use openscreen_core::document::AxcutDocument;
use openscreen_core::store::{next_unique_id, ProjectStore};
use openscreen_mcp::tools::VideoExport;
use openscreen_mcp::McpServer;
use serde_json::{json, Value};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve repo root from CARGO_MANIFEST_DIR")
}

fn stub_exporter(_doc: &AxcutDocument, _opts: &VideoExport) -> anyhow::Result<Value> {
    Ok(json!({ "ok": true }))
}

fn call_rpc(server: &McpServer, id: i64, method: &str, params: Value) -> Value {
    let raw = server
        .handle_json_str(
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            })
            .to_string(),
        )
        .expect("non-notification RPC response");
    serde_json::from_str(&raw).expect("valid JSON-RPC response")
}

/// Extract every backticked identifier from markdown text (`...`).
fn extract_backticked_tokens(markdown: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let bytes = markdown.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            // Skip fenced code blocks (```...```) so WGSL/JS sample code doesn't pollute tool extraction.
            if i + 2 < bytes.len() && bytes[i + 1] == b'`' && bytes[i + 2] == b'`' {
                i += 3;
                while i + 2 < bytes.len() {
                    if bytes[i] == b'`' && bytes[i + 1] == b'`' && bytes[i + 2] == b'`' {
                        i += 3;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'`' && bytes[end] != b'\n' {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'`' {
                let candidate = &markdown[start..end];
                if !candidate.is_empty()
                    && candidate
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric())
                    && candidate.as_bytes()[0].is_ascii_lowercase()
                {
                    tokens.insert(candidate.to_owned());
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    tokens
}

#[test]
fn plugin_100_percent_v25_and_v3_parity_contract() {
    let root = repo_root();
    let tools_json_path = root.join("plugin/evals/mocks/openscreen/_tools.json");
    let tools_json_raw = fs::read_to_string(&tools_json_path)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", tools_json_path.display()));
    let tools_json: Value = serde_json::from_str(&tools_json_raw).expect("valid _tools.json");

    let mock_tools: BTreeSet<String> = tools_json["tools"]
        .as_array()
        .expect("_tools.json must contain tools array")
        .iter()
        .map(|t| t["name"].as_str().expect("tool name").to_owned())
        .collect();
    assert!(
        mock_tools.len() >= 30,
        "expected >=30 v2.5 tools in _tools.json, got {}",
        mock_tools.len()
    );

    // Build canonical skill-referenced OpenScreen MCP tools by scanning every SKILL.md.
    let skill_dirs = [
        "openscreen-demo",
        "openscreen-capture",
        "openscreen-motion",
        "openscreen-effects",
        "openscreen-sound",
        "openscreen-review",
        "openscreen-deliver",
        "openscreen-avatar",
    ];

    // Canonical set of all known OpenScreen MCP tool names that appear in the 8 plugin SKILL.md files.
    // Every backticked verb-prefixed tool token in SKILL.md is also verified against `live_tools`!
    let expected_skill_tools: BTreeSet<&str> = [
        // Core project & checkpoint
        "listProjects",
        "createProject",
        "createCheckpoint",
        "restoreCheckpoint",
        "setProjectInfo",
        "getCurrentDocument",
        // Capture & pointer
        "listSources",
        "startRecording",
        "stopRecording",
        "waitForRecording",
        "setPointerTrack",
        // Media
        "importMedia",
        "removeMedia",
        // Perception & audio
        "getFrames",
        "getContactSheet",
        "getBeforeAfter",
        "getCursorTrack",
        "getAudioReport",
        "exportAudio",
        "exportVideo",
        "exportCaptions",
        // Editing, zoom, trims, clips, speed, annotations, layout, audio tracks, style
        "addZooms",
        "addAutoZooms",
        "setZoom",
        "addTrims",
        "setTrim",
        "setClipRange",
        "moveClip",
        "insertClip",
        "duplicateClip",
        "removeClip",
        "replaceTimeline",
        "addSpeed",
        "setSpeed",
        "addAnnotation",
        "setAnnotation",
        "addLayoutChange",
        "setLayoutPreset",
        "moveLayoutBoundary",
        "addAudio",
        "setAudio",
        "setAspectRatio",
        "setEditorSettings",
        "listStylePresets",
        "applyStylePreset",
        "removeModifier",
        // Shader effects
        "addEffect",
        "setEffect",
        "setEffectDefinition",
        "getEffect",
        // Transcript & captions
        "transcribe",
        "getTranscriptWords",
        "setWordText",
        "removeWords",
        "getCaptions",
        "setCaptionSettings",
        "getCaptionTranslationUnits",
        "putCaptionTranslation",
        "removeCaptionTranslation",
        "setVocabulary",
        // Avatar
        "getAvatarStatus",
        "configureAvatar",
        "ensureAvatarIdleLoop",
        "generateAvatarTimeline",
        "generateAvatarClip",
        "switchClipCameraSource",
    ]
    .into_iter()
    .collect();

    // Start live McpServer with exporter enabled.
    let tmp = std::env::temp_dir().join(format!("os_parity_contract_{}", next_unique_id("p")));
    fs::create_dir_all(&tmp).unwrap();
    let mut server = McpServer::new(ProjectStore::new(&tmp), true);
    server.ctx.exporter = Some(stub_exporter);

    let list_resp = call_rpc(&server, 1, "tools/list", json!({}));
    let live_list = list_resp["result"]["tools"]
        .as_array()
        .expect("tools/list must return tools array");

    let mut live_by_name: BTreeMap<String, &Value> = BTreeMap::new();
    for tool in live_list {
        let name = tool["name"].as_str().expect("tool name").to_owned();
        assert!(
            live_by_name.insert(name.clone(), tool).is_none(),
            "duplicate MCP tool registered: `{name}`"
        );
        let schema = &tool["inputSchema"];
        assert_eq!(
            schema["type"], "object",
            "tool `{name}` must have inputSchema.type == \"object\""
        );
        if let Some(req) = schema.get("required").and_then(Value::as_array) {
            assert!(
                !req.iter().any(|v| v.as_str() == Some("projectId")),
                "tool `{name}` must NOT put `projectId` in `required` (must support omitting projectId in Live Mode)"
            );
        }
    }
    let live_names: BTreeSet<String> = live_by_name.keys().cloned().collect();

    // 1. 100% of tools in `_tools.json` are present!
    let missing_from_mock: Vec<&String> = mock_tools.difference(&live_names).collect();
    assert!(
        missing_from_mock.is_empty(),
        "Missing _tools.json tools in openscreen-mcp: {missing_from_mock:?}"
    );

    // 2. Scan all 8 plugin SKILL.md files and verify every cited MCP tool is present!
    let verb_prefixes = [
        "get", "set", "add", "remove", "list", "create", "restore", "export", "import",
        "start", "stop", "waitFor", "put", "apply", "move", "insert", "duplicate", "replace",
        "configure", "ensure", "generate", "switch", "check", "edit", "review",
    ];
    let mut cited_in_skills = BTreeSet::new();
    for dir in skill_dirs {
        let p = root.join("plugin/skills").join(dir).join("SKILL.md");
        let raw = fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("failed reading {}: {e}", p.display()));
        for tok in extract_backticked_tokens(&raw) {
            if tok == "openscreenSetup" {
                // External plugin-launcher-only diagnostic tool (not an OpenScreen MCP server tool).
                continue;
            }
            if tok == "transcribe"
                || expected_skill_tools.contains(tok.as_str())
                || (verb_prefixes.iter().any(|pref| {
                    tok.starts_with(pref)
                        && tok.len() > pref.len()
                        && tok.as_bytes()[pref.len()].is_ascii_uppercase()
                }) && !matches!(tok.as_str(), "setInterval" | "setTimeout" | "startSec"))
            {
                cited_in_skills.insert(tok);
            }
        }
    }
    assert!(
        cited_in_skills.len() >= 45,
        "expected >=45 OpenScreen MCP tools cited across SKILL.md files, found {}",
        cited_in_skills.len()
    );
    let missing_skill_tools: Vec<&String> = cited_in_skills.difference(&live_names).collect();
    assert!(
        missing_skill_tools.is_empty(),
        "Missing SKILL.md cited MCP tools in openscreen-mcp: {missing_skill_tools:?}"
    );
    let missing_canonical: Vec<&&str> = expected_skill_tools
        .iter()
        .filter(|t| !live_names.contains(**t))
        .collect();
    assert!(
        missing_canonical.is_empty(),
        "Missing canonical v2.5 skill tools: {missing_canonical:?}"
    );

    // 3. 100% of V3 native tools are present!
    for v3_tool in [
        "getNarration",
        "editNarration",
        "reviewNarration",
        "generateNarration",
        "transcribeClip",
        "transcribeFile",
        "checkShaderEffect",
        "listSkills",
        "getSkill",
        "getProjectSummary",
        "validateDocument",
        "buildScene",
        "readCheckpoint",
        "importRecording",
        "getCaptionSettings",
        "updateCaptions",
        "getAudioProviders",
        "setAudioSettings",
        "addTrim",
        "removeTrim",
        "addZoom",
        "moveZoom",
        "moveAnnotation",
        "setLayoutRegion",
        "removeLayoutRegion",
    ] {
        assert!(
            live_names.contains(v3_tool),
            "Missing V3 native MCP tool `{v3_tool}`"
        );
    }

    // 4. Embedded skills verification (`listSkills` + `getSkill` WGSL cookbook).
    let ls_resp = call_rpc(
        &server,
        2,
        "tools/call",
        json!({ "name": "listSkills", "arguments": {} }),
    );
    assert_ne!(ls_resp["result"]["isError"], true);
    let ls_payload: Value =
        serde_json::from_str(ls_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let skills = ls_payload["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 8, "listSkills must return all 8 OpenScreen skills");
    for expected in skill_dirs {
        assert!(
            skills.iter().any(|s| s["id"] == expected),
            "listSkills missing `{expected}`"
        );
    }

    let cb_resp = call_rpc(
        &server,
        3,
        "tools/call",
        json!({
            "name": "getSkill",
            "arguments": {
                "name": "openscreen-effects",
                "reference": "references/cookbook.md"
            }
        }),
    );
    assert_ne!(cb_resp["result"]["isError"], true);
    let cb_payload: Value =
        serde_json::from_str(cb_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let cb_content = cb_payload["content"].as_str().unwrap();
    assert!(
        cb_content.contains("fn effect(uv: vec2<f32>) -> vec4<f32>"),
        "WGSL cookbook must contain real shader functions"
    );

    // 5. Initialize instructions mention Live Mode, Closed-Project Mode, embedded skills, and V3 approval gate.
    let init_resp = call_rpc(&server, 4, "initialize", json!({}));
    let instructions = init_resp["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("Live Mode"));
    assert!(instructions.contains("listSkills"));
    assert!(instructions.contains("getSkill"));
    assert!(instructions.contains("reviewNarration"));
    assert!(instructions.contains("allowPaid"));

    let _ = fs::remove_dir_all(&tmp);
}

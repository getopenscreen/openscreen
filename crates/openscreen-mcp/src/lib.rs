//! Pure-Rust Model Context Protocol (MCP) JSON-RPC 2.0 server backed directly by
//! `openscreen-core`, supporting stdio and loopback HTTP transports.

pub mod http;
pub mod tools;

use std::io::{BufRead, Write};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use openscreen_core::store::ProjectStore;
pub use tools::{
    LiveApplyResult, LiveCaptureHost, LiveEditorHost, LiveEditorSnapshot, McpBeforeAfterPair,
    McpBeforeAfterSheet, McpCallToolResult, McpContactSheetTile, McpContent, McpExtractedFrame,
    McpFrameRegion, McpPerceptionBackend, McpProbedMedia, McpStillClip,
};
use tools::{call_tool, list_tool_definitions, McpCoreContext};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

impl JsonRpcResponse {
    fn ok(id: Option<Value>, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        }
    }

    fn err(id: Option<Value>, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

pub struct McpServer {
    pub ctx: McpCoreContext,
    /// Optional release availability notice prepended to `initialize.instructions`
    /// (loaded from cached `mcp-update-check.json` without blocking handshake).
    pub update_notice: Option<String>,
}

impl McpServer {
    pub fn new(store: ProjectStore, mcp_edits_enabled: bool) -> Self {
        Self {
            ctx: McpCoreContext::new(store, mcp_edits_enabled),
            update_notice: None,
        }
    }

    /// Process one raw JSON-RPC 2.0 payload. Returns `None` for notifications (`id` omitted).
    pub fn handle_json_str(&self, raw: &str) -> Option<String> {
        let req: JsonRpcRequest = match serde_json::from_str(raw) {
            Ok(req) => req,
            Err(err) => {
                let resp = JsonRpcResponse::err(None, -32700, format!("Parse error: {err}"));
                return serde_json::to_string(&resp).ok();
            }
        };

        let is_notification = req.id.is_none();
        let response = self.dispatch(req);
        if is_notification {
            None
        } else {
            serde_json::to_string(&response).ok()
        }
    }

    fn dispatch(&self, req: JsonRpcRequest) -> JsonRpcResponse {
        let id = req.id.clone();
        match req.method.as_str() {
            "initialize" => {
                const BASE_INSTRUCTIONS: &str = "\
OpenScreen native MCP. Full v2.5 + V3 native toolset.\n\
\n\
## Live Mode vs Closed-Project Mode\n\
- **Live Mode (project open in OpenScreen desktop editor):** Omit `projectId` (or pass the open project's ID from `listProjects`, where `open: true`) to read and edit the live in-memory document directly. No `createCheckpoint` is required and every edit is atomic and undoable with Ctrl+Z / Cmd+Z.\n\
- **Closed-Project Mode (stored `.openscreen` on disk):** Pass `projectId` from `listProjects` and call `createCheckpoint` first before mutating; `restoreCheckpoint` reverts all edits in one step. Edits require MCP edits enabled (`--allow-edits` or the app's MCP edits toggle).\n\
\n\
## Inspection & Visual/Audio Perception Workflow\n\
- Inspect structure, clips, regions, settings, and inactive knobs with `getCurrentDocument` (or `getProjectSummary`) and Transcript V3 text/offsets with `getNarration`.\n\
- Visually verify edits and exports with multimodal image tools: `getFrames` (up to 12 JPEGs, with optional full-res `region` crop), `getContactSheet` (up to 36 timestamped tiles in one 1280px JPEG), and `getBeforeAfter` (paired checkpoint vs current diff sheet with `changedRegion` boxes).\n\
- Inspect recorded pointer telemetry with `getCursorTrack`, measure loudness/true-peak/RMS/silences with `getAudioReport`, and export mixed or solo audio with `exportAudio`.\n\
\n\
## Embedded OpenScreen Skills (Self-Sufficient)\n\
- Call `listSkills` and `getSkill` (e.g. `openscreen-demo`, `openscreen-capture`, `openscreen-motion`, `openscreen-effects` + `references/cookbook.md`, `openscreen-sound`, `openscreen-review`, `openscreen-deliver`, `openscreen-avatar`) whenever you need workflow guidance, motion rules, review checklists, or WGSL shader recipes—even without filesystem access.\n\
\n\
## Transcript V3 & Explicit Paid-Provider Approval Gate\n\
- For Transcript V3 narration, voiceover, and camera lip-sync, call `getNarration` -> `editNarration` -> `reviewNarration` -> `generateNarration`.\n\
- NEVER call `generateNarration` with `allowPaid: true` until the user has explicitly approved the reviewed `reviewNarration` plan (passing that exact `reviewId` + `allowPaid: true`). Legacy direct speech/photo-avatar tools (`insertTranscriptSpeech`, `generateAvatarClip`, `generateAvatarTimeline`, `ensureAvatarIdleLoop`) can charge immediately without review—prefer the V3 workflow.";
                let instructions = match self.update_notice.as_deref() {
                    Some(notice) if !notice.trim().is_empty() => {
                        format!("{notice}\n\n{BASE_INSTRUCTIONS}")
                    }
                    _ => BASE_INSTRUCTIONS.to_string(),
                };
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "protocolVersion": MCP_PROTOCOL_VERSION,
                        "capabilities": {
                            "tools": { "listChanged": false },
                            "resources": { "listChanged": false }
                        },
                        "serverInfo": {
                            "name": "openscreen-mcp",
                            "version": env!("CARGO_PKG_VERSION"),
                        },
                        "instructions": instructions,
                    }),
                )
            }
            "notifications/initialized" | "ping" => JsonRpcResponse::ok(id, json!({})),
            "tools/list" => {
                let mut tools = list_tool_definitions();
                if self.ctx.exporter.is_none() {
                    tools.retain(|d| d.name != "exportVideo");
                }
                JsonRpcResponse::ok(id, json!({ "tools": tools }))
            }
            "tools/call" => {
                let Some(tool_name) = req.params.get("name").and_then(Value::as_str) else {
                    return JsonRpcResponse::err(id, -32602, "tools/call missing `params.name`");
                };
                let args = req
                    .params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let result = call_tool(&self.ctx, tool_name, &args);
                match serde_json::to_value(result) {
                    Ok(v) => JsonRpcResponse::ok(id, v),
                    Err(err) => JsonRpcResponse::err(id, -32603, format!("Serialization failed: {err}")),
                }
            }
            "resources/list" => JsonRpcResponse::ok(
                id,
                json!({
                    "resources": [
                        {
                            "uri": "openscreen://schema/v9",
                            "name": "AxcutDocument v9",
                            "description": "OpenScreen native project schema version 9",
                            "mimeType": "application/json"
                        },
                        {
                            "uri": "openscreen://effects/contract",
                            "name": "OpenScreen Off-Menu WGSL Effects Contract",
                            "description": "WGSL shader effect guide and validated cookbook for addEffect/setEffectDefinition",
                            "mimeType": "text/markdown"
                        }
                    ]
                }),
            ),
            "resources/read" => {
                let uri = req.params.get("uri").and_then(Value::as_str).unwrap_or("");
                if uri == "openscreen://schema/v9" {
                    JsonRpcResponse::ok(
                        id,
                        json!({
                            "contents": [{
                                "uri": uri,
                                "mimeType": "application/json",
                                "text": json!({ "schemaVersion": openscreen_core::document::AXCUT_SCHEMA_VERSION }).to_string()
                            }]
                        }),
                    )
                } else if uri == "openscreen://effects/contract" {
                    let guide = include_str!("../../../plugin/skills/openscreen-effects/SKILL.md");
                    let cookbook = include_str!("../../../plugin/skills/openscreen-effects/references/cookbook.md");
                    JsonRpcResponse::ok(
                        id,
                        json!({
                            "contents": [{
                                "uri": uri,
                                "mimeType": "text/markdown",
                                "text": format!("{guide}\n\n---\n\n{cookbook}")
                            }]
                        }),
                    )
                } else {
                    JsonRpcResponse::err(id, -32002, format!("Resource not found: {uri}"))
                }
            }
            other => JsonRpcResponse::err(id, -32601, format!("Method not found: {other}")),
        }
    }

    /// Serve line-delimited JSON-RPC 2.0 messages over stdin/stdout streams.
    pub fn serve_stdio_streams<R: BufRead, W: Write>(
        &self,
        mut reader: R,
        mut writer: W,
    ) -> Result<()> {
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(resp) = self.handle_json_str(trimmed) {
                writeln!(writer, "{resp}")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    pub fn serve_stdio(&self) -> Result<()> {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        self.serve_stdio_streams(stdin.lock(), stdout.lock())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor, Read, Write};
    use std::net::TcpStream;
    use std::path::PathBuf;
    use std::sync::Arc;

    use openscreen_core::document::{
        AxcutTranscript, AxcutTranscriptSegment, AxcutWord, TranscriptSegmentKind,
    };
    use openscreen_core::store::next_unique_id;

    use crate::http::McpHttpServer;

    fn temp_projects_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_mcp_test_{name}_{}",
            next_unique_id("m")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn call_rpc(server: &McpServer, id: i64, method: &str, params: Value) -> Value {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        let raw = server.handle_json_str(&req.to_string()).unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    fn parse_tool_payload(rpc_resp: &Value) -> (bool, Value) {
        let res = &rpc_resp["result"];
        let is_err = res["isError"].as_bool().unwrap_or(false);
        let text = res["content"][0]["text"].as_str().unwrap();
        let parsed = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()));
        (is_err, parsed)
    }

    #[test]
    fn mcp_stdio_tools_gating_checkpoint_and_edits() {
        let dir = temp_projects_dir("stdio");
        let store = ProjectStore::new(&dir);
        let mut doc = store.create_project("MCP Demo").unwrap();
        let pid = doc.project.id.clone();

        // Seed a transcript so updateCaptions can also be exercised end-to-end.
        let transcript = AxcutTranscript {
            asset_id: "asset_1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "seg_1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.0,
                end_sec: 2.0,
                text: "helo world".into(),
                word_ids: vec!["w1".into(), "w2".into()],
            }],
            words: vec![
                AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w1".into(),
                    segment_id: "seg_1".into(),
                    start_sec: 0.1,
                    end_sec: 0.5,
                    text: "helo".into(),
                    original_text: None,
                    source: None,
                },
                AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w2".into(),
                    segment_id: "seg_1".into(),
                    start_sec: 0.6,
                    end_sec: 1.0,
                    text: "world".into(),
                    original_text: None,
                    source: None,
                },
            ],
        };
        doc.transcripts.push(transcript.clone());
        doc.transcript = Some(transcript);
        store.save_project(doc).unwrap();

        // Start with mcpEditsEnabled = false.
        let server = McpServer::new(store, false);

        // Stdio round-trip for initialize + notification + listProjects.
        let input = [
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }).to_string(),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "listProjects", "arguments": {} } }).to_string(),
        ]
        .join("\n")
            + "\n";
        let mut out_buf = Vec::new();
        server
            .serve_stdio_streams(BufReader::new(Cursor::new(input)), &mut out_buf)
            .unwrap();
        let out_str = String::from_utf8(out_buf).unwrap();
        let lines: Vec<&str> = out_str.lines().collect();
        // Notification produces no response line -> exactly 2 lines.
        assert_eq!(lines.len(), 2);
        let init_resp: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "openscreen-mcp");
        let list_resp: Value = serde_json::from_str(lines[1]).unwrap();
        let (is_err, list_payload) = parse_tool_payload(&list_resp);
        assert!(!is_err);
        assert_eq!(list_payload["projects"].as_array().unwrap().len(), 1);

        // Mutation rejected when mcpEditsEnabled == false.
        let denied = call_rpc(
            &server,
            3,
            "tools/call",
            json!({ "name": "addTrim", "arguments": { "projectId": pid, "startSec": 0.5, "endSec": 1.0 } }),
        );
        let (is_err, payload) = parse_tool_payload(&denied);
        assert!(is_err);
        assert_eq!(payload["consentRequired"], true);
        assert_eq!(payload["setting"], "mcpEditsEnabled");

        // Enable edits: still rejected until checkpoint exists for closed project.
        server.ctx.set_edits_enabled(true);
        let no_ckpt = call_rpc(
            &server,
            4,
            "tools/call",
            json!({ "name": "addTrim", "arguments": { "projectId": pid, "startSec": 0.5, "endSec": 1.0 } }),
        );
        let (is_err, payload) = parse_tool_payload(&no_ckpt);
        assert!(is_err);
        assert_eq!(payload["error"], "checkpoint_required");

        // Create checkpoint, then mutate trim, zoom, captions, and validate + buildScene.
        let ckpt = call_rpc(
            &server,
            5,
            "tools/call",
            json!({ "name": "createCheckpoint", "arguments": { "projectId": pid, "label": "before" } }),
        );
        assert!(!parse_tool_payload(&ckpt).0);

        let trim = call_rpc(
            &server,
            6,
            "tools/call",
            json!({ "name": "addTrim", "arguments": { "projectId": pid, "startSec": 0.2, "endSec": 0.4 } }),
        );
        assert!(!parse_tool_payload(&trim).0);

        let zoom = call_rpc(
            &server,
            7,
            "tools/call",
            json!({ "name": "addZoom", "arguments": { "projectId": pid, "startMs": 1000, "endMs": 2000, "depth": 3 } }),
        );
        assert!(!parse_tool_payload(&zoom).0);

        let cap = call_rpc(
            &server,
            8,
            "tools/call",
            json!({ "name": "updateCaptions", "arguments": { "projectId": pid, "edits": [{ "wordId": "w1", "text": "hello" }] } }),
        );
        let (is_err, cap_payload) = parse_tool_payload(&cap);
        assert!(!is_err);
        assert_eq!(cap_payload["updatedWords"], 1);

        let scene = call_rpc(
            &server,
            9,
            "tools/call",
            json!({ "name": "buildScene", "arguments": { "projectId": pid, "width": 1280, "height": 720, "fps": 60 } }),
        );
        let (is_err, scene_payload) = parse_tool_payload(&scene);
        assert!(!is_err);
        assert_eq!(scene_payload["output"]["width"], 1280);
        assert_eq!(scene_payload["zoomRegions"].as_array().unwrap().len(), 1);

        // Restore checkpoint rolls back trims/zooms.
        let restored = call_rpc(
            &server,
            10,
            "tools/call",
            json!({ "name": "restoreCheckpoint", "arguments": { "projectId": pid } }),
        );
        let (is_err, restored_payload) = parse_tool_payload(&restored);
        assert!(!is_err);
        assert_eq!(restored_payload["trims"], 0);
        assert_eq!(restored_payload["zooms"], 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn send_raw_http(port: u16, req_text: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(req_text.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    }

    #[test]
    fn mcp_http_transport_enforces_host_origin_and_bearer() {
        let dir = temp_projects_dir("http");
        let server = Arc::new(McpServer::new(ProjectStore::new(&dir), true));
        let http = McpHttpServer::bind(0, "secret-token-123", Arc::clone(&server)).unwrap();
        let port = http.port();

        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }).to_string();

        // 1. Valid Host + Bearer -> 200 OK
        let h1 = std::thread::spawn({
            let r = format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer secret-token-123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            move || send_raw_http(port, &r)
        });
        http.accept_one().unwrap();
        let resp1 = h1.join().unwrap();
        assert!(resp1.starts_with("HTTP/1.1 200 OK"));
        assert!(resp1.contains("validateDocument"));

        // 2. Wrong Bearer -> 401 Unauthorized
        let h2 = std::thread::spawn({
            let r = format!(
                "POST /mcp HTTP/1.1\r\nHost: localhost:{port}\r\nAuthorization: Bearer wrong\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            move || send_raw_http(port, &r)
        });
        http.accept_one().unwrap();
        assert!(h2.join().unwrap().starts_with("HTTP/1.1 401 Unauthorized"));

        // 3. Evil Origin -> 403 Forbidden (DNS rebinding protection)
        let h3 = std::thread::spawn({
            let r = format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\nAuthorization: Bearer secret-token-123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            move || send_raw_http(port, &r)
        });
        http.accept_one().unwrap();
        assert!(h3.join().unwrap().starts_with("HTTP/1.1 403 Forbidden"));

        // 4. Spoofed Host -> 403 Forbidden
        let h4 = std::thread::spawn({
            let r = format!(
                "POST /mcp HTTP/1.1\r\nHost: attacker.local:{port}\r\nAuthorization: Bearer secret-token-123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            move || send_raw_http(port, &r)
        });
        http.accept_one().unwrap();
        assert!(h4.join().unwrap().starts_with("HTTP/1.1 403 Forbidden"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn initialize_prepends_update_notice_when_set() {
        let dir = temp_projects_dir("upd-notice");
        let mut server = McpServer::new(ProjectStore::new(&dir), false);
        let init_req = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }).to_string();

        let base_resp: Value = serde_json::from_str(&server.handle_json_str(&init_req).unwrap()).unwrap();
        let base_instr = base_resp["result"]["instructions"].as_str().unwrap();
        assert!(base_instr.starts_with("OpenScreen native MCP."));

        server.update_notice = Some(
            "OpenScreen 9.9.9 is available; this is 3.0.0-rc.1. Tell the user once, when it fits, that the OpenScreen app shows an update button for it once they open it. Never update OpenScreen yourself.".into()
        );
        let with_notice: Value = serde_json::from_str(&server.handle_json_str(&init_req).unwrap()).unwrap();
        let notice_instr = with_notice["result"]["instructions"].as_str().unwrap();
        assert!(notice_instr.starts_with("OpenScreen 9.9.9 is available"));
        assert!(notice_instr.contains("Never update OpenScreen yourself."));
        assert!(notice_instr.contains("OpenScreen native MCP."));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

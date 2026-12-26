//! End-to-end integration test:
//! Mock ACP stdio agent (self-re-exec, zero external deps) -> REAL Ephemeral Live MCP HTTP Server
//! (`127.0.0.1:<free_port>/mcp` + CSPRNG Bearer token) -> Live Editor `AxcutDocument` mutation!
//!
//! Also exercises:
//! - Full `AcpChatController` lifecycle + normalized `poll_events()` stream
//! - `os_app_acp_*` C-ABI surface (`detect_harnesses`, `load/save config`, `create/connect/prompt/set_model/poll/disconnect/destroy`)
//! - Clean teardown on `Drop` of BOTH the mock ACP child process AND the ephemeral Live MCP HTTP server.

use std::collections::BTreeMap;
use std::ffi::c_char;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::slice;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use openscreen_acp::{AcpEvent, PermissionScope, ProjectContextSummary};
use openscreen_app::acp_runtime::{
    AcpChatController, AcpConnectRequest, AcpDetectionSnapshot, AcpHarnessConfig,
};
use openscreen_app::chat_store::{build_resume_history_summary, ChatSessionStore};
use openscreen_app::ffi::{
    os_app_acp_connect_json, os_app_acp_create, os_app_acp_destroy,
    os_app_acp_detect_harnesses_json, os_app_acp_disconnect, os_app_acp_load_config_json,
    os_app_acp_poll_events_json, os_app_acp_prompt_json, os_app_acp_save_config_json,
    os_app_acp_set_mode_json, os_app_acp_set_model_json, os_app_mcp_create, os_app_mcp_destroy,
};
use openscreen_app::mcp_runtime::{
    LiveApplyResult, LiveEditorHost, LiveEditorSnapshot, McpRuntimeController,
};
use openscreen_core::ai::ChatRole;
use openscreen_core::document::{
    create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutDocument, AxcutTranscript,
    AxcutTranscriptSegment, AxcutWord, RegionOrigin, TranscriptSegmentKind, WordSource,
};
use openscreen_core::ffi_abi::{os_str_free, OsOwnedStr, OsStatusCode};
use openscreen_core::store::next_unique_id;
use serde_json::{json, Value};

const ENV_MOCK_AGENT: &str = "OPENSCREEN_MOCK_ACP_LIVE_MCP_AGENT";
const ENV_MOCK_MODE: &str = "OPENSCREEN_MOCK_ACP_LIVE_MCP_MODE";

fn main() {
    if std::env::var(ENV_MOCK_AGENT).as_deref() == Ok("1") {
        let mode = std::env::var(ENV_MOCK_MODE).unwrap_or_else(|_| "live_mcp".to_string());
        run_mock_acp_agent_stdio(&mode);
        return;
    }

    let filter = std::env::args().nth(1);
    let tests: &[(&str, fn())] = &[
        (
            "mock_acp_agent_mutates_live_editor_via_real_ephemeral_mcp_and_tears_down_on_drop",
            test_mock_acp_agent_mutates_live_editor_via_real_ephemeral_mcp_and_tears_down_on_drop,
        ),
        (
            "c_abi_os_app_acp_smoke_and_session_roundtrip",
            test_c_abi_os_app_acp_smoke_and_session_roundtrip,
        ),
    ];

    let mut passed = 0usize;
    for (name, func) in tests {
        if let Some(f) = filter.as_deref() {
            if !f.starts_with('-') && !name.contains(f) {
                continue;
            }
        }
        print!("test acp_live_mcp_integration::{name} ... ");
        let _ = io::stdout().flush();
        func();
        println!("ok");
        passed += 1;
    }
    println!("\ntest result: ok. {passed} passed; 0 failed");
}

// ===========================================================================
// Self-re-exec Mock ACP Stdio Agent (actually calls Live MCP over TCP HTTP!)
// ===========================================================================

fn mock_send(stdout: &Arc<Mutex<io::Stdout>>, msg: &Value) {
    if let Ok(mut out) = stdout.lock() {
        let _ = writeln!(out, "{msg}");
        let _ = out.flush();
    }
}

fn call_mcp_http(url: &str, auth_header: &str, req_body: &Value) -> Result<Value, String> {
    let stripped = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("expected http:// URL, got {url}"))?;
    let (host_port, path) = match stripped.find('/') {
        Some(idx) => (&stripped[..idx], &stripped[idx..]),
        None => (stripped, "/"),
    };
    let mut stream = TcpStream::connect(host_port)
        .map_err(|e| format!("failed to connect to Live MCP {host_port}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let body_str = req_body.to_string();
    let http_req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: {auth_header}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body_str.len(),
        body_str
    );
    stream
        .write_all(http_req.as_bytes())
        .map_err(|e| format!("failed writing MCP request: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("failed flushing MCP request: {e}"))?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("failed reading MCP response: {e}"))?;
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response from Live MCP".to_string())?;
    let head = String::from_utf8_lossy(&raw[..split]);
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") {
        let body_preview = String::from_utf8_lossy(&raw[split + 4..]);
        return Err(format!("unexpected MCP HTTP status: {head} | {body_preview}"));
    }
    serde_json::from_slice(&raw[split + 4..])
        .map_err(|e| format!("invalid JSON from Live MCP: {e}"))
}

fn run_mock_acp_agent_stdio(mode: &str) {
    let stdout = Arc::new(Mutex::new(io::stdout()));
    let mcp_endpoint: Arc<Mutex<Option<(String, String)>>> = Arc::new(Mutex::new(None));
    let mode_owned = mode.to_string();

    let stdin = io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let mut line = String::new();

    loop {
        line.clear();
        let n = match reader.read_line(&mut line) {
            Ok(n) => n,
            Err(_) => break,
        };
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            continue;
        };
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        match method {
            "initialize" => {
                mock_send(
                    &stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentInfo": { "name": "MockLiveMcpAgent", "version": "1.0.0" },
                            "agentCapabilities": {
                                "loadSession": false,
                                "promptCapabilities": { "systemPrompt": false },
                                "mcpCapabilities": { "http": true }
                            },
                            "models": [
                                { "modelId": "mock/hydrogen", "name": "Mock Hydrogen" },
                                { "modelId": "mock/neon", "name": "Mock Neon" }
                            ],
                            "modes": [
                                { "id": "edit", "name": "Edit" },
                                { "id": "ask", "name": "Ask" }
                            ]
                        }
                    }),
                );
            }
            "session/new" => {
                let servers = params["mcpServers"].as_array().cloned().unwrap_or_default();
                let Some(srv) = servers.iter().find(|s| s["name"] == "openscreen") else {
                    mock_send(
                        &stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32602, "message": "missing openscreen MCP server" }
                        }),
                    );
                    continue;
                };
                let url = srv["url"].as_str().unwrap_or("").to_string();
                let auth = srv["headers"]
                    .as_array()
                    .and_then(|arr| {
                        arr.iter().find_map(|h| {
                            h["name"]
                                .as_str()
                                .filter(|k| k.eq_ignore_ascii_case("authorization"))
                                .and_then(|_| h["value"].as_str())
                        })
                    })
                    .unwrap_or("")
                    .to_string();

                if !url.starts_with("http://127.0.0.1:") || !auth.starts_with("Bearer ") {
                    mock_send(
                        &stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32602, "message": "invalid openscreen MCP URL or Bearer token" }
                        }),
                    );
                    continue;
                }

                if let Ok(mut slot) = mcp_endpoint.lock() {
                    *slot = Some((url, auth));
                }

                mock_send(
                    &stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "sessionId": "sess_live_mcp_01" }
                    }),
                );
            }
            "session/set_model" | "session/set_mode" => {
                mock_send(&stdout, &json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
            }
            "session/cancel" => {}
            "session/prompt" => {
                let ep = mcp_endpoint.lock().ok().and_then(|g| g.clone());
                let prompt_text = params["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let stdout_c = Arc::clone(&stdout);
                let mode_c = mode_owned.clone();

                thread::spawn(move || {
                    if mode_c == "simple_cabi" {
                        mock_send(
                            &stdout_c,
                            &json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "update": {
                                        "sessionUpdate": "agent_message_chunk",
                                        "content": { "type": "text", "text": "C-ABI OK" }
                                    }
                                }
                            }),
                        );
                        mock_send(
                            &stdout_c,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "stopReason": "end_turn" }
                            }),
                        );
                        return;
                    }

                    let Some((url, auth)) = ep else {
                        mock_send(
                            &stdout_c,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": { "code": -32000, "message": "MCP endpoint missing" }
                            }),
                        );
                        return;
                    };

                    // Stream ThoughtDelta first
                    mock_send(
                        &stdout_c,
                        &json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "sess_live_mcp_01",
                                "update": {
                                    "sessionUpdate": "agent_thought_chunk",
                                    "content": {
                                        "type": "text",
                                        "text": "Connecting to OpenScreen Live MCP to inspect skills, current document, and add a zoom."
                                    }
                                }
                            }
                        }),
                    );

                    // 1. Live MCP `initialize`
                    let init_resp = match call_mcp_http(
                        &url,
                        &auth,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "initialize",
                            "params": {}
                        }),
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            mock_send(
                                &stdout_c,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": { "code": -32001, "message": e }
                                }),
                            );
                            return;
                        }
                    };
                    if init_resp.get("error").is_some() {
                        mock_send(
                            &stdout_c,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": { "code": -32002, "message": format!("MCP initialize failed: {init_resp}") }
                            }),
                        );
                        return;
                    }

                    // Helper to stream ToolCallStart -> real TCP HTTP MCP call -> ToolCallUpdate
                    let run_mcp_tool =
                        |rpc_id: i64, tc_id: &str, name: &str, title: &str, args: Value| -> Result<Value, String> {
                            mock_send(
                                &stdout_c,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "sess_live_mcp_01",
                                        "update": {
                                            "sessionUpdate": "tool_call",
                                            "toolCallId": tc_id,
                                            "name": format!("mcp__openscreen__{name}"),
                                            "title": title,
                                            "rawInput": args
                                        }
                                    }
                                }),
                            );
                            let resp = call_mcp_http(
                                &url,
                                &auth,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "id": rpc_id,
                                    "method": "tools/call",
                                    "params": { "name": name, "arguments": args }
                                }),
                            )?;
                            let is_err = resp["result"]["isError"].as_bool().unwrap_or(false)
                                || resp.get("error").is_some();
                            let text = resp["result"]["content"][0]["text"]
                                .as_str()
                                .unwrap_or("")
                                .to_string();
                            mock_send(
                                &stdout_c,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "sess_live_mcp_01",
                                        "update": {
                                            "sessionUpdate": "tool_call_update",
                                            "toolCallId": tc_id,
                                            "status": if is_err { "failed" } else { "completed" },
                                            "isError": is_err,
                                            "rawOutput": text
                                        }
                                    }
                                }),
                            );
                            if is_err {
                                return Err(format!("MCP tool `{name}` returned error: {resp}"));
                            }
                            Ok(resp)
                        };

                    // 2. listSkills
                    let skills_resp = match run_mcp_tool(2, "tc_skills", "listSkills", "List OpenScreen skills", json!({})) {
                        Ok(v) => v,
                        Err(e) => {
                            mock_send(&stdout_c, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32003, "message": e } }));
                            return;
                        }
                    };
                    let skills_text = skills_resp["result"]["content"][0]["text"].as_str().unwrap_or("");
                    if !skills_text.contains("openscreen-effects") {
                        mock_send(&stdout_c, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32004, "message": "listSkills missing openscreen-effects" } }));
                        return;
                    }

                    // 3. getSkill("openscreen-effects")
                    let skill_resp = match run_mcp_tool(
                        3,
                        "tc_get_skill",
                        "getSkill",
                        "Read openscreen-effects skill",
                        json!({ "name": "openscreen-effects" }),
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            mock_send(&stdout_c, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32005, "message": e } }));
                            return;
                        }
                    };
                    let skill_text = skill_resp["result"]["content"][0]["text"].as_str().unwrap_or("");
                    if !skill_text.contains("openscreen-effects") {
                        mock_send(&stdout_c, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32006, "message": "getSkill returned unexpected content" } }));
                        return;
                    }

                    // 4. getCurrentDocument (omitting projectId -> reads live in-memory doc!)
                    let doc_resp = match run_mcp_tool(
                        4,
                        "tc_doc",
                        "getCurrentDocument",
                        "Inspect live open document",
                        json!({}),
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            mock_send(&stdout_c, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32007, "message": e } }));
                            return;
                        }
                    };
                    let doc_text = doc_resp["result"]["content"][0]["text"].as_str().unwrap_or("");
                    if !doc_text.contains("Live ACP Demo") {
                        mock_send(&stdout_c, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32008, "message": format!("getCurrentDocument did not return live doc: {doc_text}") } }));
                        return;
                    }

                    // 5. addZoom (omitting projectId -> mutates live in-memory doc directly!)
                    if let Err(e) = run_mcp_tool(
                        5,
                        "tc_zoom",
                        "addZoom",
                        "Add 3x zoom to live timeline",
                        json!({ "startMs": 1200, "endMs": 3200, "depth": 3, "cx": 0.4, "cy": 0.6 }),
                    ) {
                        mock_send(&stdout_c, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32009, "message": e } }));
                        return;
                    }

                    // Verify first-turn header + resume context arrived cleanly on prompt 1
                    let ctx_ok = prompt_text.contains("OpenScreen Live MCP")
                        && prompt_text.contains("Previous conversation context");
                    let answer = if ctx_ok {
                        "Added a 3x zoom from 1.2s to 3.2s directly on Live ACP Demo."
                    } else {
                        "Added zoom (missing expected context header)."
                    };

                    mock_send(
                        &stdout_c,
                        &json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "sess_live_mcp_01",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": answer }
                                }
                            }
                        }),
                    );
                    mock_send(
                        &stdout_c,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "stopReason": "end_turn" }
                        }),
                    );
                });
            }
            other => {
                if let Some(req_id) = id {
                    mock_send(
                        &stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "error": { "code": -32601, "message": format!("unknown method {other}") }
                        }),
                    );
                }
            }
        }
    }
}

// ===========================================================================
// Mock LiveEditorHost & Test Helpers
// ===========================================================================

struct MockLiveEditor {
    state: Mutex<(AxcutDocument, u64, Vec<String>)>,
}

impl LiveEditorHost for MockLiveEditor {
    fn snapshot(&self) -> Option<LiveEditorSnapshot> {
        let g = self.state.lock().ok()?;
        Some(LiveEditorSnapshot {
            project_id: g.0.project.id.clone(),
            revision: g.1,
            document: g.0.clone(),
        })
    }

    fn apply(
        &self,
        expected_revision: u64,
        next_doc: AxcutDocument,
        summary: &str,
    ) -> LiveApplyResult {
        let Ok(mut g) = self.state.lock() else {
            return LiveApplyResult::Failed("mutex poisoned".into());
        };
        if g.1 != expected_revision {
            return LiveApplyResult::StaleRevision {
                current_revision: g.1,
            };
        }
        g.0 = next_doc;
        g.1 += 1;
        g.2.push(summary.to_string());
        LiveApplyResult::Applied { new_revision: g.1 }
    }
}

fn build_sample_live_document() -> AxcutDocument {
    let mut doc = create_empty_document("proj_live_acp", "Live ACP Demo", "2026-12-26T00:00:00Z");
    doc.project.primary_asset_id = Some("asset_1".into());
    doc.assets.push(AxcutAsset {
        id: "asset_1".into(),
        kind: AssetKind::Video,
        label: "demo_screen.mp4".into(),
        original_path: "/tmp/demo_screen.mp4".into(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(12.0),
        size_bytes: None,
        video: None,
        audio: None,
        transcription_failure: None,
        camera_track: None,
    });
    doc.timeline.clips.push(AxcutClip {
        id: "clip_1".into(),
        asset_id: "asset_1".into(),
        source_start_sec: 0.0,
        source_end_sec: Some(12.0),
        timeline_start_sec: 0.0,
        timeline_end_sec: 12.0,
        word_refs: vec!["w1".into(), "w2".into()],
        origin: RegionOrigin::User,
        reason: "Primary take".into(),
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
            start_sec: 0.5,
            end_sec: 2.5,
            text: "Hello OpenScreen".into(),
            word_ids: vec!["w1".into(), "w2".into()],
        }],
        words: vec![
            AxcutWord {
                id: "w1".into(),
                segment_id: "seg_1".into(),
                start_sec: 0.5,
                end_sec: 1.2,
                text: "Hello".into(),
                original_text: None,
                source: Some(WordSource::Asr),
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
            },
            AxcutWord {
                id: "w2".into(),
                segment_id: "seg_1".into(),
                start_sec: 1.3,
                end_sec: 2.5,
                text: "OpenScreen".into(),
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

fn make_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "openscreen_acp_live_mcp_{label}_{}",
        next_unique_id("t")
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn is_pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const STILL_ACTIVE: u32 = 259;
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(
                dw_desired_access: u32,
                b_inherit_handle: i32,
                dw_process_id: u32,
            ) -> *mut c_void;
            fn GetExitCodeProcess(h_process: *mut c_void, lp_exit_code: *mut u32) -> i32;
            fn CloseHandle(h_object: *mut c_void) -> i32;
        }
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(h, &mut code);
            let _ = CloseHandle(h);
            ok != 0 && code == STILL_ACTIVE
        }
    }
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe { kill(pid as i32, 0) == 0 }
    }
}

fn extract_host_port(url: &str) -> String {
    let stripped = url.strip_prefix("http://").unwrap_or(url);
    stripped.split('/').next().unwrap_or("").to_string()
}

// ===========================================================================
// Tests
// ===========================================================================

fn test_mock_acp_agent_mutates_live_editor_via_real_ephemeral_mcp_and_tears_down_on_drop() {
    let root = make_temp_dir("e2e");
    let config_dir = root.join("config");
    let projects_dir = root.join("projects");
    fs::create_dir_all(&config_dir).unwrap();
    fs::create_dir_all(&projects_dir).unwrap();

    // 1. Create mock LiveEditorHost holding open AxcutDocument (1 clip + transcript).
    let live_editor = Arc::new(MockLiveEditor {
        state: Mutex::new((build_sample_live_document(), 1, Vec::new())),
    });

    // 2. Attach it to McpRuntimeController (note: external HTTP MCP stays OFF!).
    let mut mcp_rt = McpRuntimeController::new(projects_dir.clone());
    mcp_rt.set_live_editor(Some(Arc::clone(&live_editor) as Arc<dyn LiveEditorHost>));
    assert!(
        !mcp_rt.status().running,
        "external HTTP MCP must remain OFF while ACP uses its own ephemeral Live MCP server"
    );

    // Prepare prior chat history summary (simulating resuming a non-loadSession agent).
    let mut chat_store = ChatSessionStore::load(&config_dir, "proj_live_acp");
    chat_store.push_message(ChatRole::User, "Can we inspect the demo?");
    chat_store.push_message(ChatRole::Assistant, "Ready to edit Live ACP Demo.");
    let resume_summary = build_resume_history_summary(chat_store.active_session(), 6).unwrap();

    let exe_path = std::env::current_exe().unwrap();
    let mut extra_env = BTreeMap::new();
    extra_env.insert(ENV_MOCK_AGENT.to_string(), "1".to_string());
    extra_env.insert(ENV_MOCK_MODE.to_string(), "live_mcp".to_string());

    let child_pid: u32;
    let mcp_host_port: String;

    {
        let mut acp = AcpChatController::new(config_dir.clone(), mcp_rt.acp_live_handle());
        let outcome = acp
            .connect(AcpConnectRequest {
                harness_id: Some("custom".into()),
                custom_command: Some(exe_path.to_string_lossy().into_owned()),
                extra_env,
                cwd: Some(root.clone()),
                model_id: Some("mock/hydrogen".into()),
                mode_id: Some("edit".into()),
                allow_openscreen_edits: true,
                ..Default::default()
            })
            .expect("AcpChatController::connect must succeed");

        assert_eq!(outcome.agent_name, "MockLiveMcpAgent");
        assert_eq!(outcome.session_id, "sess_live_mcp_01");
        assert!(!outcome.resumed);
        assert!(outcome.mcp_url.starts_with("http://127.0.0.1:"));
        assert!(outcome.mcp_url.ends_with("/mcp"));
        assert!(!mcp_rt.status().running, "external HTTP MCP still OFF");

        child_pid = acp.child_pid().expect("child pid present");
        mcp_host_port = extract_host_port(&outcome.mcp_url);

        // 3. Send prompt -> mock ACP agent hits REAL ephemeral Live MCP HTTP server over TCP!
        let mut ctx = ProjectContextSummary::new("Live ACP Demo", 12.0, 1, 1, true);
        ctx.has_transcript = true;
        acp.send_prompt(
            "Please add a 3x zoom from 1.2s to 3.2s.",
            Some(&ctx),
            Some(&resume_summary),
        )
        .expect("send_prompt must succeed");

        // 4. Poll events until TurnComplete.
        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut done = false;
        while Instant::now() < deadline && !done {
            let batch = acp.poll_events();
            for ev in batch {
                if matches!(
                    ev,
                    AcpEvent::TurnComplete { .. } | AcpEvent::Error { .. }
                ) {
                    done = true;
                }
                events.push(ev);
            }
            if !done {
                thread::sleep(Duration::from_millis(15));
            }
        }
        assert!(done, "timed out waiting for TurnComplete; events={events:?}");

        // Verify normalized event sequence
        assert!(
            events
                .iter()
                .any(|e| matches!(e, AcpEvent::Initialized { agent_name, .. } if agent_name == "MockLiveMcpAgent")),
            "missing Initialized event: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, AcpEvent::SessionReady { session_id, resumed: false } if session_id == "sess_live_mcp_01")),
            "missing SessionReady event: {events:?}"
        );
        assert!(
            events.iter().any(|e| matches!(e, AcpEvent::ThoughtDelta { .. })),
            "missing ThoughtDelta: {events:?}"
        );

        let tool_starts: Vec<(&str, PermissionScope)> = events
            .iter()
            .filter_map(|e| match e {
                AcpEvent::ToolCallStart { name, scope, .. } => Some((name.as_str(), *scope)),
                _ => None,
            })
            .collect();
        assert_eq!(tool_starts.len(), 4, "expected 4 MCP tool calls: {tool_starts:?}");
        assert_eq!(
            tool_starts[0],
            ("mcp__openscreen__listSkills", PermissionScope::OpenScreenMcpRead)
        );
        assert_eq!(
            tool_starts[1],
            ("mcp__openscreen__getSkill", PermissionScope::OpenScreenMcpRead)
        );
        assert_eq!(
            tool_starts[2],
            ("mcp__openscreen__getCurrentDocument", PermissionScope::OpenScreenMcpRead)
        );
        assert_eq!(
            tool_starts[3],
            ("mcp__openscreen__addZoom", PermissionScope::OpenScreenMcpMutation)
        );

        let tool_updates_ok = events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    AcpEvent::ToolCallUpdate {
                        status,
                        is_error: false,
                        ..
                    } if status == "completed"
                )
            })
            .count();
        assert_eq!(tool_updates_ok, 4, "expected 4 completed tool updates: {events:?}");

        let text: String = events
            .iter()
            .filter_map(|e| match e {
                AcpEvent::TextDelta { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            text.contains("Added a 3x zoom from 1.2s to 3.2s directly on Live ACP Demo"),
            "unexpected answer text: {text}"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, AcpEvent::TurnComplete { stop_reason } if stop_reason == "end_turn")),
            "expected TurnComplete(end_turn): {events:?}"
        );

        // 5. Verify the LiveEditorHost's in-memory AxcutDocument ACTUALLY received the live zoom!
        {
            let g = live_editor.state.lock().unwrap();
            assert_eq!(
                g.0.zoom_ranges.len(),
                1,
                "live editor document must contain the newly added zoom"
            );
            assert_eq!(g.1, 2, "live editor revision must increment from 1 to 2");
            let z = &g.0.zoom_ranges[0];
            assert!((z.start_ms - 1200.0).abs() < 1e-6);
            assert!((z.end_ms - 3200.0).abs() < 1e-6);
            assert_eq!(z.depth, 3);
            assert!((z.focus.cx - 0.4).abs() < 1e-6);
            assert!((z.focus.cy - 0.6).abs() < 1e-6);
        }

        // `acp` drops at the end of this block!
    }

    // 6. Verify Drop cleanly terminated BOTH the mock ACP child process AND the ephemeral Live MCP server!
    let wait_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < wait_deadline && is_pid_alive(child_pid) {
        thread::sleep(Duration::from_millis(25));
    }
    assert!(
        !is_pid_alive(child_pid),
        "mock ACP child process {child_pid} must be terminated after AcpChatController Drop"
    );
    assert!(
        TcpStream::connect(&mcp_host_port).is_err(),
        "ephemeral Live MCP HTTP server at {mcp_host_port} must be closed after Drop"
    );

    drop(mcp_rt);
    let _ = fs::remove_dir_all(&root);
}

unsafe fn take_owned_str(s: OsOwnedStr) -> String {
    let out = std::str::from_utf8(slice::from_raw_parts(s.ptr as *const u8, s.len))
        .unwrap()
        .to_string();
    os_str_free(s);
    out
}

fn test_c_abi_os_app_acp_smoke_and_session_roundtrip() {
    let root = make_temp_dir("cabi");
    let config_dir = root.join("config");
    let projects_dir = root.join("projects");
    fs::create_dir_all(&config_dir).unwrap();
    fs::create_dir_all(&projects_dir).unwrap();

    let cfg_str = config_dir.to_string_lossy().into_owned();
    let proj_str = projects_dir.to_string_lossy().into_owned();
    let exe_path = std::env::current_exe().unwrap();

    unsafe {
        // 1. Detect harnesses over C-ABI
        let mut det_out = OsOwnedStr::empty();
        assert_eq!(
            os_app_acp_detect_harnesses_json(
                cfg_str.as_ptr() as *const c_char,
                cfg_str.len(),
                true,
                &mut det_out,
            )
            .code,
            OsStatusCode::Ok
        );
        let det_json = take_owned_str(det_out);
        let snap: AcpDetectionSnapshot = serde_json::from_str(&det_json).unwrap();
        assert!(snap.has_fal_key);
        assert!(snap.harnesses.iter().any(|h| h.id == "opencode" && h.supports_fal_option));

        // 2. Save & load config over C-ABI
        let cfg = AcpHarnessConfig {
            harness_id: Some("opencode".into()),
            use_fal_with_opencode: true,
            model_id: Some("google/gemini-4-hydrogen".into()),
            allow_openscreen_edits: true,
            ..Default::default()
        };
        let cfg_payload = serde_json::to_string(&cfg).unwrap();
        assert_eq!(
            os_app_acp_save_config_json(
                cfg_str.as_ptr() as *const c_char,
                cfg_str.len(),
                cfg_payload.as_ptr() as *const c_char,
                cfg_payload.len(),
            )
            .code,
            OsStatusCode::Ok
        );
        let mut load_out = OsOwnedStr::empty();
        assert_eq!(
            os_app_acp_load_config_json(
                cfg_str.as_ptr() as *const c_char,
                cfg_str.len(),
                &mut load_out,
            )
            .code,
            OsStatusCode::Ok
        );
        let loaded: AcpHarnessConfig = serde_json::from_str(&take_owned_str(load_out)).unwrap();
        assert_eq!(loaded, cfg);

        // 3. Create OsMcpRuntime + OsAcpController, connect, set model/mode, prompt, poll, disconnect, destroy
        let mcp_rt = os_app_mcp_create(proj_str.as_ptr() as *const c_char, proj_str.len());
        assert!(!mcp_rt.is_null());
        let acp = os_app_acp_create(mcp_rt, cfg_str.as_ptr() as *const c_char, cfg_str.len());
        assert!(!acp.is_null());

        let connect_req = json!({
            "harnessId": "custom",
            "customCommand": exe_path.to_string_lossy(),
            "extraEnv": {
                ENV_MOCK_AGENT: "1",
                ENV_MOCK_MODE: "simple_cabi"
            },
            "cwd": root.to_string_lossy()
        })
        .to_string();
        let mut conn_out = OsOwnedStr::empty();
        let conn_st = os_app_acp_connect_json(
            acp,
            connect_req.as_ptr() as *const c_char,
            connect_req.len(),
            &mut conn_out,
        );
        assert_eq!(conn_st.code, OsStatusCode::Ok);
        let conn_val: Value = serde_json::from_str(&take_owned_str(conn_out)).unwrap();
        assert_eq!(conn_val["sessionId"], "sess_live_mcp_01");
        assert!(conn_val["mcpUrl"].as_str().unwrap().starts_with("http://127.0.0.1:"));

        let model_arg = "mock/neon";
        assert_eq!(
            os_app_acp_set_model_json(acp, model_arg.as_ptr() as *const c_char, model_arg.len())
                .code,
            OsStatusCode::Ok
        );
        let mode_arg = r#"{"modeId":"ask"}"#;
        assert_eq!(
            os_app_acp_set_mode_json(acp, mode_arg.as_ptr() as *const c_char, mode_arg.len()).code,
            OsStatusCode::Ok
        );

        let prompt_req = json!({ "text": "ping" }).to_string();
        assert_eq!(
            os_app_acp_prompt_json(acp, prompt_req.as_ptr() as *const c_char, prompt_req.len())
                .code,
            OsStatusCode::Ok
        );

        let mut got_ok_text = false;
        let mut got_done = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !got_done {
            let mut ev_out = OsOwnedStr::empty();
            assert_eq!(os_app_acp_poll_events_json(acp, &mut ev_out).code, OsStatusCode::Ok);
            let ev_json = take_owned_str(ev_out);
            let batch: Vec<AcpEvent> = serde_json::from_str(&ev_json).unwrap();
            for ev in batch {
                match ev {
                    AcpEvent::TextDelta { text } if text.contains("C-ABI OK") => {
                        got_ok_text = true;
                    }
                    AcpEvent::TurnComplete { .. } => {
                        got_done = true;
                    }
                    _ => {}
                }
            }
            if !got_done {
                thread::sleep(Duration::from_millis(15));
            }
        }
        assert!(got_ok_text && got_done, "C-ABI prompt stream did not finish cleanly");

        os_app_acp_disconnect(acp);
        os_app_acp_destroy(acp);
        os_app_mcp_destroy(mcp_rt);
    }

    let _ = fs::remove_dir_all(&root);
}

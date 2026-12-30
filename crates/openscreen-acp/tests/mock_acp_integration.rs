//! End-to-end integration tests for `openscreen-acp` using a pure-Rust,
//! cross-platform self-re-exec mock ACP stdio agent (zero Python/Node deps).

use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use openscreen_acp::{
    build_openscreen_system_prompt, detect_harness_with_env, parse_registry_json,
    prepare_opencode_fal_config, AcpClientHandle, AcpErrorKind, AcpEvent, AcpLaunchSpec,
    DetectionSource, HarnessDetectionStatus, HarnessId, LaunchEnv, McpServerSpec, PermissionScope,
    ProjectContextSummary, SandboxKind, SearchEnv, TargetOs, FAL_OPENROUTER_BASE_URL,
};
use serde_json::{json, Value};

const ENV_MOCK_SERVER: &str = "OPENSCREEN_MOCK_ACP_SERVER";
const ENV_MOCK_SCENARIO: &str = "OPENSCREEN_MOCK_ACP_SCENARIO";

fn main() {
    if std::env::var(ENV_MOCK_SERVER).as_deref() == Ok("1") {
        let scenario =
            std::env::var(ENV_MOCK_SCENARIO).unwrap_or_else(|_| "standard_stream".to_string());
        run_mock_acp_agent_stdio(&scenario);
        return;
    }

    let filter = std::env::args().nth(1);
    let tests: &[(&str, fn())] = &[
        (
            "handshake_streaming_and_capabilities",
            test_handshake_streaming_and_capabilities,
        ),
        (
            "system_prompt_ignored_injects_first_turn_context",
            test_system_prompt_ignored_injects_first_turn_context,
        ),
        (
            "permission_request_allow_openscreen_and_deny_external",
            test_permission_request_allow_openscreen_and_deny_external,
        ),
        (
            "mid_stream_cancel_stops_turn_cleanly",
            test_mid_stream_cancel_stops_turn_cleanly,
        ),
        (
            "cancel_answers_pending_permission_requests",
            test_cancel_answers_pending_permission_requests,
        ),
        (
            "auth_required_and_quota_429_remediation",
            test_auth_required_and_quota_429_remediation,
        ),
        (
            "drop_terminates_child_process_cleanly",
            test_drop_terminates_child_process_cleanly,
        ),
        (
            "opencode_fal_isolation_and_secret_redaction",
            test_opencode_fal_isolation_and_secret_redaction,
        ),
        (
            "cross_platform_detection_degraded_wizard_and_registry",
            test_cross_platform_detection_degraded_wizard_and_registry,
        ),
    ];

    let mut passed = 0usize;
    for (name, func) in tests {
        if let Some(f) = filter.as_deref() {
            if !f.starts_with('-') && !name.contains(f) {
                continue;
            }
        }
        print!("test mock_acp_integration::{name} ... ");
        let _ = io::stdout().flush();
        func();
        println!("ok");
        passed += 1;
    }
    println!("\ntest result: ok. {passed} passed; 0 failed");
}

// ===========================================================================
// Self-re-exec Mock ACP Stdio Agent
// ===========================================================================

fn mock_send(stdout: &Arc<Mutex<io::Stdout>>, msg: &Value) {
    if let Ok(mut out) = stdout.lock() {
        let _ = writeln!(out, "{msg}");
        let _ = out.flush();
    }
}

fn run_mock_acp_agent_stdio(scenario: &str) {
    if scenario == "hang_forever" {
        // Deliberately ignore stdin EOF and sleep until forcefully killed.
        let stdout = Arc::new(Mutex::new(io::stdout()));
        let stdin = io::stdin();
        let mut reader = BufReader::new(stdin.lock());
        let mut line = String::new();
        // Answer initialize so the client knows the mock is live, then hang forever.
        if reader.read_line(&mut line).unwrap_or(0) > 0 {
            if let Ok(val) = serde_json::from_str::<Value>(line.trim()) {
                if let Some(id) = val.get("id") {
                    mock_send(
                        &stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": 1,
                                "agentInfo": { "name": "mock-hang", "version": "1.0.0" },
                                "agentCapabilities": {}
                            }
                        }),
                    );
                }
            }
        }
        loop {
            thread::sleep(Duration::from_secs(60));
        }
    }

    let stdout = Arc::new(Mutex::new(io::stdout()));
    let cancelled = Arc::new(AtomicBool::new(false));
    let client_reply_slot: Arc<Mutex<Option<mpsc::Sender<Value>>>> = Arc::new(Mutex::new(None));
    let turn_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let received_system_prompt: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let scenario_owned = scenario.to_string();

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

        // Incoming JSON-RPC response from client (for permission / disabled capability checks).
        if msg.get("method").is_none() && msg.get("id").is_some() {
            if let Ok(mut slot) = client_reply_slot.lock() {
                if let Some(tx) = slot.take() {
                    let _ = tx.send(msg);
                }
            }
            continue;
        }

        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            continue;
        };
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        match method {
            "initialize" => {
                // Validate OpenScreen disables fs & terminal capabilities!
                let fs_read = params["clientCapabilities"]["fs"]["readTextFile"].as_bool();
                let fs_write = params["clientCapabilities"]["fs"]["writeTextFile"].as_bool();
                let terminal = params["clientCapabilities"]["terminal"].as_bool();
                let client_name = params["clientInfo"]["name"].as_str();
                if fs_read != Some(false)
                    || fs_write != Some(false)
                    || terminal != Some(false)
                    || client_name != Some("openscreen")
                {
                    mock_send(
                        &stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32602, "message": "invalid client capabilities or clientInfo" }
                        }),
                    );
                    continue;
                }

                let supports_sp = scenario_owned != "no_system_prompt";
                let supports_load = scenario_owned == "standard_stream";
                mock_send(
                    &stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentInfo": { "name": "MockACP", "version": "0.9.0" },
                            "agentCapabilities": {
                                "loadSession": supports_load,
                                "promptCapabilities": { "systemPrompt": supports_sp },
                                "mcpCapabilities": { "http": true }
                            },
                            "models": [
                                { "modelId": "mock/fast", "name": "Mock Fast" },
                                { "modelId": "mock/pro", "name": "Mock Pro" }
                            ],
                            "modes": [
                                { "id": "edit", "name": "Edit" },
                                { "id": "ask", "name": "Ask" }
                            ],
                            "authMethods": [
                                { "id": "oauth", "name": "CLI Login", "description": "Sign in via official CLI" }
                            ]
                        }
                    }),
                );
            }
            "session/new" => {
                // Assert OpenScreen MCP HTTP server + Authorization header arrived intact.
                let servers = params["mcpServers"].as_array().cloned().unwrap_or_default();
                let openscreen_mcp = servers.iter().find(|s| s["name"] == "openscreen");
                if scenario_owned == "standard_stream" {
                    let Some(srv) = openscreen_mcp else {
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
                    let url_ok = srv["url"]
                        .as_str()
                        .is_some_and(|u| u.starts_with("http://127.0.0.1:"));
                    let auth_header = srv["headers"][0]["value"].as_str().unwrap_or("");
                    if !url_ok || !auth_header.starts_with("Bearer ") {
                        mock_send(
                            &stdout,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": { "code": -32602, "message": "invalid openscreen MCP URL or bearer header" }
                            }),
                        );
                        continue;
                    }
                    // Deliberately echo auth header to stderr to prove client redacts it!
                    eprintln!("mock-debug: connected MCP with {auth_header}");
                }

                // In `no_system_prompt` scenario, intentionally IGNORE any `systemPrompt`.
                if scenario_owned != "no_system_prompt" {
                    if let Some(sp) = params.get("systemPrompt").and_then(Value::as_str) {
                        if let Ok(mut guard) = received_system_prompt.lock() {
                            *guard = Some(sp.to_string());
                        }
                    }
                }

                mock_send(
                    &stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "sessionId": "sess_mock_001"
                        }
                    }),
                );
            }
            "session/load" => {
                let sid = params["sessionId"].as_str().unwrap_or("");
                if sid == "sess_mock_001" {
                    mock_send(
                        &stdout,
                        &json!({ "jsonrpc": "2.0", "id": id, "result": { "loaded": true } }),
                    );
                } else {
                    mock_send(
                        &stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32002, "message": "session not found" }
                        }),
                    );
                }
            }
            "session/set_model" | "session/set_mode" => {
                mock_send(
                    &stdout,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                );
            }
            "session/cancel" => {
                cancelled.store(true, Ordering::SeqCst);
            }
            "session/prompt" => {
                cancelled.store(false, Ordering::SeqCst);
                let turn_idx = turn_counter.fetch_add(1, Ordering::SeqCst) + 1;
                let prompt_text = params["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();

                let stdout_c = Arc::clone(&stdout);
                let cancelled_c = Arc::clone(&cancelled);
                let reply_slot_c = Arc::clone(&client_reply_slot);
                let sp_c = Arc::clone(&received_system_prompt);
                let scenario_c = scenario_owned.clone();

                thread::spawn(move || {
                    handle_mock_prompt_turn(
                        &scenario_c,
                        id,
                        turn_idx,
                        &prompt_text,
                        &stdout_c,
                        &cancelled_c,
                        &reply_slot_c,
                        &sp_c,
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

#[allow(clippy::too_many_arguments)]
fn handle_mock_prompt_turn(
    scenario: &str,
    rpc_id: Option<Value>,
    turn_idx: usize,
    prompt_text: &str,
    stdout: &Arc<Mutex<io::Stdout>>,
    cancelled: &Arc<AtomicBool>,
    client_reply_slot: &Arc<Mutex<Option<mpsc::Sender<Value>>>>,
    received_system_prompt: &Arc<Mutex<Option<String>>>,
) {
    match scenario {
        "standard_stream" => {
            let had_sp = received_system_prompt
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .is_some();
            if !had_sp {
                mock_send(
                    stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": rpc_id,
                        "error": { "code": -32602, "message": "expected systemPrompt when supported" }
                    }),
                );
                return;
            }
            // Stream ThoughtDelta, PlanUpdate, ToolCallStart/Update (read + mutation), and TextDelta (nested + flat).
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess_mock_001",
                        "update": {
                            "sessionUpdate": "agent_thought_chunk",
                            "content": { "type": "text", "text": "Checking project timeline first." }
                        }
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess_mock_001",
                        "update": {
                            "sessionUpdate": "plan",
                            "entries": [
                                { "content": "Inspect summary", "priority": "high", "status": "completed" },
                                { "content": "Add zoom at 1s", "priority": "medium", "status": "in_progress" }
                            ]
                        }
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess_mock_001",
                        "update": {
                            "sessionUpdate": "tool_call",
                            "toolCallId": "tc_read",
                            "name": "mcp__openscreen__getProjectSummary",
                            "title": "Inspect project summary",
                            "rawInput": {}
                        }
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess_mock_001",
                        "update": {
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": "tc_read",
                            "status": "completed",
                            "rawOutput": { "durationSec": 42.5 }
                        }
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess_mock_001",
                        "update": {
                            "sessionUpdate": "tool_call",
                            "toolCallId": "tc_zoom",
                            "name": "mcp__openscreen__addZoom",
                            "title": "Add 2x zoom",
                            "rawInput": { "startMs": 1000, "endMs": 3000, "depth": 3 }
                        }
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess_mock_001",
                        "update": {
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": "tc_zoom",
                            "status": "completed",
                            "rawOutput": "Zoom added"
                        }
                    }
                }),
            );
            // Nested text chunk
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess_mock_001",
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Done! " }
                        }
                    }
                }),
            );
            // Flat camelCase text chunk (variant used by some adapters)
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess_mock_001",
                        "sessionUpdate": "agentMessageChunk",
                        "text": "Added a 2x zoom from 1s to 3s."
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": rpc_id,
                    "result": { "stopReason": "end_turn" }
                }),
            );
        }
        "no_system_prompt" => {
            if turn_idx == 1 {
                let ok = prompt_text.contains("OpenScreen Live MCP")
                    && prompt_text.contains("listSkills")
                    && prompt_text.contains("getSkill")
                    && prompt_text.contains("Launch Demo");
                if !ok {
                    mock_send(
                        stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": rpc_id,
                            "error": { "code": -32602, "message": format!("missing first-turn context header in: {prompt_text}") }
                        }),
                    );
                    return;
                }
            } else if prompt_text.contains("OpenScreen Live MCP") {
                mock_send(
                    stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": rpc_id,
                        "error": { "code": -32602, "message": "first-turn context header was duplicated on turn 2" }
                    }),
                );
                return;
            }
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": format!("turn-{turn_idx}-ok") }
                        }
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": rpc_id,
                    "result": { "stopReason": "end_turn" }
                }),
            );
        }
        "permission_flow" => {
            // Helper to send an agent->client JSON-RPC request and wait for reply.
            let ask_client = |req_id: &str, method: &str, params: Value| -> Option<Value> {
                let (tx, rx) = mpsc::channel();
                if let Ok(mut slot) = client_reply_slot.lock() {
                    *slot = Some(tx);
                }
                mock_send(
                    stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "method": method,
                        "params": params
                    }),
                );
                rx.recv_timeout(Duration::from_secs(5)).ok()
            };

            // 1. OpenScreen MCP mutation -> expect Allow
            let r1 = ask_client(
                "perm-1",
                "session/request_permission",
                json!({
                    "sessionId": "sess_mock_001",
                    "toolCall": {
                        "toolCallId": "tc_1",
                        "name": "mcp__openscreen__addZoom",
                        "title": "Add zoom region",
                        "rawInput": { "startMs": 500, "endMs": 1500 }
                    },
                    "options": [
                        { "optionId": "allow_once", "name": "Allow once", "kind": "allow_once" },
                        { "optionId": "reject_once", "name": "Deny", "kind": "reject_once" }
                    ]
                }),
            );
            let r1_opt = r1
                .as_ref()
                .and_then(|v| v["result"]["outcome"]["optionId"].as_str())
                .unwrap_or("");
            assert_eq!(r1_opt, "allow_once");

            // 2. OpenScreen paid fal.ai media -> expect Allow
            let r2 = ask_client(
                "perm-2",
                "session/request_permission",
                json!({
                    "sessionId": "sess_mock_001",
                    "toolCall": {
                        "toolCallId": "tc_2",
                        "name": "mcp__openscreen__generateNarration",
                        "title": "Generate fal.ai narration",
                        "rawInput": { "reviewId": "rev_1", "allowPaid": true }
                    },
                    "options": [
                        { "optionId": "approve_paid", "name": "Approve paid generation", "kind": "allow_once" },
                        { "optionId": "deny_paid", "name": "Deny", "kind": "reject_once" }
                    ]
                }),
            );
            let r2_opt = r2
                .as_ref()
                .and_then(|v| v["result"]["outcome"]["optionId"].as_str())
                .unwrap_or("");
            assert_eq!(r2_opt, "approve_paid");

            // 3. External local action (`bash`) -> expect Deny/Reject!
            let r3 = ask_client(
                "perm-3",
                "session/request_permission",
                json!({
                    "sessionId": "sess_mock_001",
                    "toolCall": {
                        "toolCallId": "tc_3",
                        "name": "bash",
                        "title": "Run shell command",
                        "rawInput": { "command": "rm -rf /tmp/unrelated" }
                    },
                    "options": [
                        { "optionId": "allow_shell", "name": "Allow", "kind": "allow_once" },
                        { "optionId": "deny_shell", "name": "Deny", "kind": "reject_once" }
                    ]
                }),
            );
            let r3_outcome = r3
                .as_ref()
                .and_then(|v| v["result"]["outcome"]["outcome"].as_str())
                .unwrap_or("");
            let r3_opt = r3
                .as_ref()
                .and_then(|v| v["result"]["outcome"]["optionId"].as_str())
                .unwrap_or("");
            let denied_cleanly = r3_outcome == "cancelled" || r3_opt == "deny_shell";
            assert!(denied_cleanly, "expected bash denial, got {r3:?}");

            // 4. Attempt disabled client fs capability -> expect immediate -32601 rejection!
            let r4 = ask_client(
                "fs-1",
                "fs/read_text_file",
                json!({ "path": "/etc/passwd" }),
            );
            let r4_code = r4.as_ref().and_then(|v| v["error"]["code"].as_i64());
            assert_eq!(r4_code, Some(-32601));

            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Permissions enforced cleanly." }
                        }
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": rpc_id,
                    "result": { "stopReason": "end_turn" }
                }),
            );
        }
        "cancel_during_permission" => {
            let ask_permission = |req_id: &str| -> Option<Value> {
                let (tx, rx) = mpsc::channel();
                if let Ok(mut slot) = client_reply_slot.lock() {
                    *slot = Some(tx);
                }
                mock_send(
                    stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "method": "session/request_permission",
                        "params": {
                            "sessionId": "sess_mock_001",
                            "toolCall": { "toolCallId": req_id, "name": "bash", "title": "Run shell command" },
                            "options": [
                                { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
                                { "optionId": "deny", "name": "Deny", "kind": "reject_once" }
                            ]
                        }
                    }),
                );
                rx.recv_timeout(Duration::from_secs(2)).ok()
            };
            let outcome = |reply: Option<Value>| {
                reply.map_or("no reply".to_string(), |v| {
                    v["result"]["outcome"]["outcome"]
                        .as_str()
                        .unwrap_or("")
                        .to_string()
                })
            };

            let stop_reason = if turn_idx == 1 {
                // The second request stands for one already on its way when the user pressed Stop.
                let pending = outcome(ask_permission("perm-pending"));
                let late = outcome(ask_permission("perm-late"));
                if pending == "cancelled" && late == "cancelled" && cancelled.load(Ordering::SeqCst)
                {
                    "cancelled".to_string()
                } else {
                    format!("pending: {pending}, late: {late}")
                }
            } else {
                outcome(ask_permission("perm-next-turn"))
            };
            mock_send(
                stdout,
                &json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "stopReason": stop_reason } }),
            );
        }
        "slow_cancel" => {
            if turn_idx == 1 {
                for i in 0..50 {
                    if cancelled.load(Ordering::SeqCst) {
                        mock_send(
                            stdout,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": rpc_id,
                                "result": { "stopReason": "cancelled" }
                            }),
                        );
                        return;
                    }
                    mock_send(
                        stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": format!("chunk-{i} ") }
                                }
                            }
                        }),
                    );
                    thread::sleep(Duration::from_millis(40));
                }
            }
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "post-cancel-ok" }
                        }
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": rpc_id,
                    "result": { "stopReason": "end_turn" }
                }),
            );
        }
        "auth_required" => {
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": rpc_id,
                    "error": {
                        "code": -32000,
                        "message": "Not logged in (auth_required). Please run claude login.",
                        "data": { "code": "auth_required" }
                    }
                }),
            );
        }
        "quota_429" => {
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": rpc_id,
                    "error": {
                        "code": -32001,
                        "message": "HTTP 429: Credit balance / Extra Usage quota exceeded for this account."
                    }
                }),
            );
        }
        "echo_env_to_stderr" => {
            let fal_key = std::env::var("FAL_KEY").unwrap_or_default();
            let opencode_cfg = std::env::var("OPENCODE_CONFIG").unwrap_or_default();
            // Deliberately log secret to stderr so the test verifies client redaction!
            eprintln!("mock-stderr: FAL_KEY={fal_key} OPENCODE_CONFIG={opencode_cfg}");
            let status = if !fal_key.is_empty() && !opencode_cfg.is_empty() {
                format!("env-ok:len={}", fal_key.len())
            } else {
                "env-missing".to_string()
            };
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": status }
                        }
                    }
                }),
            );
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": rpc_id,
                    "result": { "stopReason": "end_turn" }
                }),
            );
        }
        _ => {
            mock_send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": rpc_id,
                    "result": { "stopReason": "end_turn" }
                }),
            );
        }
    }
}

// ===========================================================================
// Helpers for test spawning & OS process liveness checks
// ===========================================================================

fn spawn_mock(
    harness_id: HarnessId,
    scenario: &str,
    extra_env: Option<LaunchEnv>,
) -> (AcpClientHandle, mpsc::Receiver<AcpEvent>) {
    let exe = std::env::current_exe().expect("current_exe");
    let mut spec = AcpLaunchSpec::new(harness_id, exe, Vec::new());
    spec.launch_env.set(ENV_MOCK_SERVER, "1");
    spec.launch_env.set(ENV_MOCK_SCENARIO, scenario);
    if let Some(env) = extra_env {
        spec.launch_env.merge(env);
    }
    let (tx, rx) = mpsc::channel();
    let client = AcpClientHandle::start(spec, tx).expect("spawn mock ACP agent");
    (client, rx)
}

fn recv_event(rx: &mpsc::Receiver<AcpEvent>, timeout: Duration) -> AcpEvent {
    rx.recv_timeout(timeout)
        .expect("timed out waiting for AcpEvent")
}

fn make_temp_dir(label: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "openscreen_acp_it_{label}_{}_{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(windows)]
fn is_process_alive(pid: u32) -> bool {
    use std::ffi::c_void;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(handle: *mut c_void, exit_code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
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
fn is_process_alive(pid: u32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    unsafe { kill(pid as i32, 0) == 0 }
}

// ===========================================================================
// 8 Integration Test Scenarios
// ===========================================================================

fn test_handshake_streaming_and_capabilities() {
    let (client, rx) = spawn_mock(HarnessId::OpenCode, "standard_stream", None);
    let init = client.initialize().expect("initialize");
    assert_eq!(init.agent_name, "MockACP");
    assert_eq!(init.agent_version.as_deref(), Some("0.9.0"));
    assert!(init.supports_system_prompt);
    assert!(init.supports_load_session);
    assert_eq!(init.models.len(), 2);
    assert_eq!(init.modes.len(), 2);

    assert!(matches!(
        recv_event(&rx, Duration::from_secs(3)),
        AcpEvent::Initialized {
            supports_system_prompt: true,
            supports_load_session: true,
            ..
        }
    ));

    let ctx = ProjectContextSummary::new("Product Demo", 42.5, 2, 3, true);
    let sp = build_openscreen_system_prompt(&ctx);
    let mcp_secret = "tok_live_mcp_secret_xyz";
    let session_id = client
        .new_session(
            std::env::temp_dir(),
            vec![McpServerSpec::openscreen_http(
                "http://127.0.0.1:41234/mcp",
                mcp_secret,
            )],
            Some(sp),
        )
        .expect("new_session");
    assert_eq!(session_id, "sess_mock_001");
    assert!(matches!(
        recv_event(&rx, Duration::from_secs(3)),
        AcpEvent::SessionReady { resumed: false, .. }
    ));

    // Verify `session/load` resume + `set_model` + `set_mode`.
    assert!(client
        .load_session(
            &session_id,
            std::env::temp_dir(),
            vec![McpServerSpec::openscreen_http(
                "http://127.0.0.1:41234/mcp",
                mcp_secret,
            )]
        )
        .expect("load_session"));
    assert!(matches!(
        recv_event(&rx, Duration::from_secs(3)),
        AcpEvent::SessionReady { resumed: true, .. }
    ));
    client
        .set_model(&session_id, "mock/pro")
        .expect("set_model");
    client.set_mode(&session_id, "edit").expect("set_mode");

    client
        .send_prompt(&session_id, "Add a 2x zoom at 1 second", None)
        .expect("send_prompt");

    let mut saw_thought = false;
    let mut saw_plan = false;
    let mut saw_read_tool = false;
    let mut saw_mutation_tool = false;
    let mut saw_tool_updates = 0usize;
    let mut full_text = String::new();
    let stop_reason;

    loop {
        match recv_event(&rx, Duration::from_secs(5)) {
            AcpEvent::ThoughtDelta { text } => {
                assert!(text.contains("timeline"));
                saw_thought = true;
            }
            AcpEvent::PlanUpdate { entries } => {
                assert_eq!(entries.len(), 2);
                saw_plan = true;
            }
            AcpEvent::ToolCallStart { name, scope, .. } => {
                if name.contains("getProjectSummary") {
                    assert_eq!(scope, PermissionScope::OpenScreenMcpRead);
                    saw_read_tool = true;
                } else if name.contains("addZoom") {
                    assert_eq!(scope, PermissionScope::OpenScreenMcpMutation);
                    saw_mutation_tool = true;
                }
            }
            AcpEvent::ToolCallUpdate {
                status, is_error, ..
            } => {
                assert_eq!(status, "completed");
                assert!(!is_error);
                saw_tool_updates += 1;
            }
            AcpEvent::TextDelta { text } => full_text.push_str(&text),
            AcpEvent::TurnComplete { stop_reason: sr } => {
                stop_reason = sr;
                break;
            }
            other => panic!("unexpected event in standard stream: {other:?}"),
        }
    }

    assert!(saw_thought);
    assert!(saw_plan);
    assert!(saw_read_tool);
    assert!(saw_mutation_tool);
    assert_eq!(saw_tool_updates, 2);
    assert_eq!(full_text, "Done! Added a 2x zoom from 1s to 3s.");
    assert_eq!(stop_reason, "end_turn");

    // Verify bearer token was redacted from stderr tail!
    thread::sleep(Duration::from_millis(50));
    let stderr_joined = client.stderr_tail().join("\n");
    assert!(
        !stderr_joined.contains(mcp_secret),
        "MCP bearer token leaked in stderr: {stderr_joined}"
    );
}

fn test_system_prompt_ignored_injects_first_turn_context() {
    let (client, rx) = spawn_mock(HarnessId::ClaudeCode, "no_system_prompt", None);
    let init = client.initialize().expect("initialize");
    assert!(!init.supports_system_prompt);
    let _ = recv_event(&rx, Duration::from_secs(3)); // Initialized

    let session_id = client
        .new_session(
            std::env::temp_dir(),
            vec![McpServerSpec::openscreen_http(
                "http://127.0.0.1:41234/mcp",
                "tok_sp_test",
            )],
            Some("this will be ignored".to_string()),
        )
        .expect("new_session");
    let _ = recv_event(&rx, Duration::from_secs(3)); // SessionReady

    let mut ctx = ProjectContextSummary::new("Launch Demo", 65.0, 3, 2, true);
    ctx.always_inject_first_turn_header = false; // Proves auto-injection triggers solely because supportsSystemPrompt == false!

    // Turn 1: client MUST auto-inject first-turn context header.
    client
        .send_prompt(&session_id, "Tighten pauses", Some(&ctx))
        .expect("turn 1");
    let mut turn1_text = String::new();
    loop {
        match recv_event(&rx, Duration::from_secs(5)) {
            AcpEvent::TextDelta { text } => turn1_text.push_str(&text),
            AcpEvent::TurnComplete { stop_reason } => {
                assert_eq!(stop_reason, "end_turn");
                break;
            }
            other => panic!("unexpected event on turn 1: {other:?}"),
        }
    }
    assert_eq!(turn1_text, "turn-1-ok");

    // Turn 2: header MUST NOT be duplicated.
    client
        .send_prompt(&session_id, "Now add captions", Some(&ctx))
        .expect("turn 2");
    let mut turn2_text = String::new();
    loop {
        match recv_event(&rx, Duration::from_secs(5)) {
            AcpEvent::TextDelta { text } => turn2_text.push_str(&text),
            AcpEvent::TurnComplete { stop_reason } => {
                assert_eq!(stop_reason, "end_turn");
                break;
            }
            other => panic!("unexpected event on turn 2: {other:?}"),
        }
    }
    assert_eq!(turn2_text, "turn-2-ok");
}

fn test_permission_request_allow_openscreen_and_deny_external() {
    let (client, rx) = spawn_mock(HarnessId::ClaudeCode, "permission_flow", None);
    let _ = client.initialize().expect("initialize");
    let _ = recv_event(&rx, Duration::from_secs(3));
    let session_id = client
        .new_session(std::env::temp_dir(), vec![], None)
        .expect("new_session");
    let _ = recv_event(&rx, Duration::from_secs(3));

    client
        .send_prompt(&session_id, "Edit and narrate", None)
        .expect("send_prompt");

    let mut saw_mutation_perm = false;
    let mut saw_paid_perm = false;
    let mut saw_external_perm = false;
    let mut final_text = String::new();

    loop {
        match recv_event(&rx, Duration::from_secs(5)) {
            AcpEvent::PermissionRequest {
                request_id,
                tool_name,
                scope,
                ..
            } => match scope {
                PermissionScope::OpenScreenMcpMutation => {
                    assert!(tool_name.contains("addZoom"));
                    saw_mutation_perm = true;
                    client
                        .respond_permission(&request_id, None, true)
                        .expect("allow mutation");
                }
                PermissionScope::OpenScreenPaidMedia => {
                    assert!(tool_name.contains("generateNarration"));
                    saw_paid_perm = true;
                    client
                        .respond_permission(&request_id, None, true)
                        .expect("allow paid media");
                }
                PermissionScope::ExternalLocalAction => {
                    assert_eq!(tool_name, "bash");
                    saw_external_perm = true;
                    client
                        .respond_permission(&request_id, None, false)
                        .expect("deny external bash");
                }
                PermissionScope::OpenScreenMcpRead => {
                    client
                        .respond_permission(&request_id, None, true)
                        .expect("allow read");
                }
            },
            AcpEvent::TextDelta { text } => final_text.push_str(&text),
            AcpEvent::TurnComplete { stop_reason } => {
                assert_eq!(stop_reason, "end_turn");
                break;
            }
            other => panic!("unexpected event in permission flow: {other:?}"),
        }
    }

    assert!(saw_mutation_perm);
    assert!(saw_paid_perm);
    assert!(saw_external_perm);
    assert_eq!(final_text, "Permissions enforced cleanly.");
}

fn test_mid_stream_cancel_stops_turn_cleanly() {
    let (client, rx) = spawn_mock(HarnessId::OpenCode, "slow_cancel", None);
    let _ = client.initialize().expect("initialize");
    let _ = recv_event(&rx, Duration::from_secs(3));
    let session_id = client
        .new_session(std::env::temp_dir(), vec![], None)
        .expect("new_session");
    let _ = recv_event(&rx, Duration::from_secs(3));

    client
        .send_prompt(&session_id, "Long streaming answer", None)
        .expect("turn 1");

    let mut cancelled_sent = false;
    let started = Instant::now();
    loop {
        match recv_event(&rx, Duration::from_secs(5)) {
            AcpEvent::TextDelta { .. } => {
                if !cancelled_sent {
                    client.cancel(&session_id).expect("cancel");
                    cancelled_sent = true;
                }
            }
            AcpEvent::TurnComplete { stop_reason } => {
                assert_eq!(stop_reason, "cancelled");
                break;
            }
            other => panic!("unexpected event during cancel: {other:?}"),
        }
    }
    assert!(cancelled_sent);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "cancel took too long: {:?}",
        started.elapsed()
    );

    // Session must remain clean for the next turn.
    client
        .send_prompt(&session_id, "Follow-up turn", None)
        .expect("turn 2");
    let mut text = String::new();
    loop {
        match recv_event(&rx, Duration::from_secs(5)) {
            AcpEvent::TextDelta { text: t } => text.push_str(&t),
            AcpEvent::TurnComplete { stop_reason } => {
                assert_eq!(stop_reason, "end_turn");
                break;
            }
            other => panic!("unexpected event after cancel: {other:?}"),
        }
    }
    assert_eq!(text, "post-cancel-ok");
}

fn test_cancel_answers_pending_permission_requests() {
    let (client, rx) = spawn_mock(HarnessId::OpenCode, "cancel_during_permission", None);
    let _ = client.initialize().expect("initialize");
    let _ = recv_event(&rx, Duration::from_secs(3));
    let session_id = client
        .new_session(std::env::temp_dir(), vec![], None)
        .expect("new_session");
    let _ = recv_event(&rx, Duration::from_secs(3));

    client
        .send_prompt(&session_id, "Run a command", None)
        .expect("turn 1");
    let AcpEvent::PermissionRequest { request_id, .. } = recv_event(&rx, Duration::from_secs(5))
    else {
        panic!("expected a permission request");
    };
    client.cancel(&session_id).expect("cancel");
    match recv_event(&rx, Duration::from_secs(5)) {
        AcpEvent::TurnComplete { stop_reason } => assert_eq!(stop_reason, "cancelled"),
        other => panic!("unexpected event after cancel: {other:?}"),
    }
    assert!(
        client.respond_permission(&request_id, None, true).is_err(),
        "a cancelled request must not be answered twice"
    );

    // The next turn asks for permission as usual.
    client
        .send_prompt(&session_id, "Try again", None)
        .expect("turn 2");
    let AcpEvent::PermissionRequest { request_id, .. } = recv_event(&rx, Duration::from_secs(5))
    else {
        panic!("expected a permission request");
    };
    client
        .respond_permission(&request_id, None, true)
        .expect("allow");
    match recv_event(&rx, Duration::from_secs(5)) {
        AcpEvent::TurnComplete { stop_reason } => assert_eq!(stop_reason, "selected"),
        other => panic!("unexpected event in turn 2: {other:?}"),
    }
}

fn test_auth_required_and_quota_429_remediation() {
    // Subtest A: auth_required (-32000) on ClaudeCode -> AuthRequired with `claude login` + fal fallback.
    {
        let (client, rx) = spawn_mock(HarnessId::ClaudeCode, "auth_required", None);
        let _ = client.initialize().expect("initialize");
        let _ = recv_event(&rx, Duration::from_secs(3));
        let session_id = client
            .new_session(std::env::temp_dir(), vec![], None)
            .expect("new_session");
        let _ = recv_event(&rx, Duration::from_secs(3));
        client
            .send_prompt(&session_id, "Hello", None)
            .expect("send_prompt");

        match recv_event(&rx, Duration::from_secs(5)) {
            AcpEvent::AuthRequired {
                harness_id,
                login_command,
                suggest_fal_fallback,
                auth_methods,
                ..
            } => {
                assert_eq!(harness_id.as_deref(), Some("claude-code"));
                assert_eq!(login_command.as_deref(), Some("claude login"));
                assert!(suggest_fal_fallback);
                assert!(!auth_methods.is_empty());
            }
            other => panic!("expected AuthRequired, got {other:?}"),
        }
    }

    // Subtest B: HTTP 429 / Extra Usage quota on Codex -> QuotaExceeded + remediation + fal fallback.
    {
        let (client, rx) = spawn_mock(HarnessId::Codex, "quota_429", None);
        let _ = client.initialize().expect("initialize");
        let _ = recv_event(&rx, Duration::from_secs(3));
        let session_id = client
            .new_session(std::env::temp_dir(), vec![], None)
            .expect("new_session");
        let _ = recv_event(&rx, Duration::from_secs(3));
        client
            .send_prompt(&session_id, "Hello", None)
            .expect("send_prompt");

        match recv_event(&rx, Duration::from_secs(5)) {
            AcpEvent::Error {
                code,
                remediation,
                suggest_fal_fallback,
                ..
            } => {
                assert_eq!(code, AcpErrorKind::QuotaExceeded);
                assert!(suggest_fal_fallback);
                assert!(remediation.unwrap().contains("codex login"));
            }
            other => panic!("expected QuotaExceeded Error, got {other:?}"),
        }
    }
}

fn test_drop_terminates_child_process_cleanly() {
    let (client, _rx) = spawn_mock(HarnessId::OpenCode, "hang_forever", None);
    let _ = client.initialize().expect("initialize hung mock");
    let pid = client.child_pid();
    assert!(is_process_alive(pid), "child pid {pid} should be running");

    let start = Instant::now();
    drop(client);
    let elapsed = start.elapsed();

    // Give OS a brief tick to finalize exit status if needed.
    let deadline = Instant::now() + Duration::from_secs(2);
    while is_process_alive(pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }

    assert!(
        !is_process_alive(pid),
        "child process {pid} survived Drop (orphan leak)!"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "shutdown took too long: {elapsed:?}"
    );
}

fn test_opencode_fal_isolation_and_secret_redaction() {
    let root = make_temp_dir("opencode_isolation");
    let config_dir = root.join("openscreen-config");
    let fake_home = root.join("fake-home");
    fs::create_dir_all(&config_dir).unwrap();
    fs::create_dir_all(&fake_home).unwrap();

    let secret = "fal_super_secret_key_99999";
    let fal_cfg = prepare_opencode_fal_config(&config_dir, secret, None)
        .expect("prepare_opencode_fal_config");

    // 1. Written strictly inside `<configDir>/acp/opencode/opencode.json`.
    assert_eq!(
        fal_cfg.config_path,
        config_dir
            .join("acp")
            .join("opencode")
            .join("opencode.json")
    );
    assert!(fal_cfg.config_path.is_file());
    assert!(
        !fake_home.join(".config").join("opencode").exists(),
        "must never touch user's global ~/.config/opencode"
    );

    // 2. Contains `fal.ai` OpenRouter URL + `{env:FAL_KEY}` placeholder + ZERO plaintext secret.
    let disk_json = fs::read_to_string(&fal_cfg.config_path).unwrap();
    assert!(disk_json.contains(FAL_OPENROUTER_BASE_URL));
    assert!(disk_json.contains("Key {env:FAL_KEY}"));
    assert!(disk_json.contains("{env:FAL_KEY}"));
    assert!(disk_json.contains("google/gemini-4-hydrogen"));
    assert!(
        !disk_json.contains(secret),
        "plaintext FAL_KEY leaked into opencode.json!"
    );

    // 3. `Debug` output of LaunchEnv never reveals secret.
    let dbg_str = format!("{:?}", fal_cfg.launch_env);
    assert!(!dbg_str.contains(secret));
    assert!(dbg_str.contains("[REDACTED]"));

    // 4. Child actually receives `FAL_KEY` + `OPENCODE_CONFIG`, and client redacts stderr!
    let (client, rx) = spawn_mock(
        HarnessId::OpenCode,
        "echo_env_to_stderr",
        Some(fal_cfg.launch_env),
    );
    let _ = client.initialize().expect("initialize");
    let _ = recv_event(&rx, Duration::from_secs(3));
    let session_id = client
        .new_session(std::env::temp_dir(), vec![], None)
        .expect("new_session");
    let _ = recv_event(&rx, Duration::from_secs(3));
    client
        .send_prompt(&session_id, "Check env", None)
        .expect("send_prompt");

    let mut text = String::new();
    loop {
        match recv_event(&rx, Duration::from_secs(5)) {
            AcpEvent::TextDelta { text: t } => text.push_str(&t),
            AcpEvent::TurnComplete { .. } => break,
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert_eq!(text, format!("env-ok:len={}", secret.len()));

    // Wait briefly for stderr thread to drain.
    thread::sleep(Duration::from_millis(60));
    let stderr_joined = client.stderr_tail().join("\n");
    assert!(
        stderr_joined.contains("OPENCODE_CONFIG="),
        "expected stderr line to be captured, got: {stderr_joined}"
    );
    assert!(
        !stderr_joined.contains(secret),
        "FAL_KEY leaked into stderr_tail: {stderr_joined}"
    );
    assert!(stderr_joined.contains("[REDACTED]"));

    let _ = fs::remove_dir_all(&root);
}

fn test_cross_platform_detection_degraded_wizard_and_registry() {
    let root = make_temp_dir("detect_matrix");
    let cfg_dir = root.join("config");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();

    let touch = |p: PathBuf| {
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, b"fake-binary").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
    };

    // Setup Linux-style fake home/.local/bin (`agy` ready, `opencode` managed — placed in
    // `home/.local/bin` rather than `current_path` so Windows drive letters `C:\...` are never
    // split by Linux's `:` PATH separator), plus a hermetic Windows-style `isolated_env` for
    // `MissingAdapter` / `NotInstalled` so host `/usr/bin/npx` or `/usr/local/bin/npx` on
    // Linux/macOS machines with system Node installed never leaks into the test.
    let linux_home = root.join("home");
    touch(linux_home.join(".local").join("bin").join("agy"));
    touch(cfg_dir.join("tools").join("opencode").join("opencode"));
    let isolated_bin = root.join("isolated_bin");
    fs::create_dir_all(&isolated_bin).unwrap();
    touch(isolated_bin.join("claude.exe"));

    let env = SearchEnv {
        os: TargetOs::Linux,
        home_dir: Some(linux_home),
        config_dir: Some(cfg_dir.clone()),
        local_app_data: None,
        app_data: None,
        program_files: None,
        nvm_home: None,
        nvm_symlink: None,
        xdg_data_home: Some(root.join("xdg")),
        current_path: None,
    };
    let isolated_env = SearchEnv {
        os: TargetOs::Windows,
        home_dir: Some(root.join("home")),
        config_dir: Some(cfg_dir.clone()),
        local_app_data: None,
        app_data: None,
        program_files: None,
        nvm_home: None,
        nvm_symlink: None,
        xdg_data_home: None,
        current_path: Some(isolated_bin.to_string_lossy().to_string()),
    };

    // Ready managed OpenCode
    assert!(matches!(
        detect_harness_with_env(HarnessId::OpenCode, &env, SandboxKind::None),
        HarnessDetectionStatus::Ready {
            source: DetectionSource::ManagedInstall,
            ..
        }
    ));
    // Ready Antigravity
    assert!(matches!(
        detect_harness_with_env(HarnessId::Antigravity, &env, SandboxKind::None),
        HarnessDetectionStatus::Ready {
            source: DetectionSource::NativeBinary,
            ..
        }
    ));
    // MissingAdapter for ClaudeCode (claude exists, no claude-agent-acp, no node/npx — hermetic)
    assert!(matches!(
        detect_harness_with_env(HarnessId::ClaudeCode, &isolated_env, SandboxKind::None),
        HarnessDetectionStatus::MissingAdapter { .. }
    ));
    // NotInstalled for DeepSeekHarness (hermetic)
    assert!(matches!(
        detect_harness_with_env(HarnessId::DeepSeekHarness, &isolated_env, SandboxKind::None),
        HarnessDetectionStatus::NotInstalled {
            supports_managed_download: false,
            ..
        }
    ));
    // Snap sandbox blocks Antigravity & ClaudeCode, while managed OpenCode stays Ready!
    assert!(matches!(
        detect_harness_with_env(HarnessId::Antigravity, &env, SandboxKind::Snap),
        HarnessDetectionStatus::SandboxBlocked {
            suggest_external_mcp_http: true,
            ..
        }
    ));
    assert!(matches!(
        detect_harness_with_env(HarnessId::OpenCode, &env, SandboxKind::Snap),
        HarnessDetectionStatus::Ready {
            source: DetectionSource::ManagedInstall,
            ..
        }
    ));

    // ACP Registry JSON parsing
    let registry_json = r#"{
        "agents": [
            {
                "id": "codex-acp",
                "name": "Codex ACP",
                "version": "0.5.0",
                "distribution": {
                    "npx": { "package": "@agentclientprotocol/codex-acp" }
                }
            }
        ]
    }"#;
    let parsed = parse_registry_json(registry_json).expect("parse_registry_json");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].id, "codex-acp");
    assert_eq!(parsed[0].command, "npx");

    let _ = fs::remove_dir_all(&root);
}

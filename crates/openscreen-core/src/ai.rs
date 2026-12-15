//! Pure-Rust multi-provider AI engine, SSE stream parser, manual chat compaction,
//! and document-bound `AgentLoop`.
//!
//! Mirrors `electron/ai-edition/provider-registry.ts`,
//! `electron/ai-edition/chat-compaction.ts`, `electron/ai-edition/agent-tools.ts`,
//! and `technical-documentation/architecture/{ai-agent.md,llm-providers.md}`.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::document::{
    validate_document, AxcutDocument, AxcutTrimRange, AxcutZoomRegion, RegionOrigin, ZoomFocus,
    ZoomFocusMode, ZoomSource,
};
use crate::scene::{build_scene_description, SceneOutput};
use crate::store::{next_unique_id, now_iso8601};
use crate::timeline::resequence_clips;

pub const ANTHROPIC_API_MAX_OUTPUT_TOKENS: u32 = 16_384;
pub const CHARS_PER_TOKEN: usize = 4;
pub const DEFAULT_BUDGET_TOKENS: usize = 80_000;

pub const COMPACTION_SYSTEM_PROMPT: &str = "Summarize the conversation so far in 8 short bullet points and 2 short paragraphs. Keep user goals, decisions, todos, and any document edits that were agreed on. Drop empty pleasantries; preserve concrete numbers, timecodes, and names. Reply with plain text. No JSON, no headings.";

// ---------------------------------------------------------------------------
// Provider Registry & Reasoning Effort (`provider-registry.ts`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WireProtocol {
    OpenAi,
    Anthropic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDefinition {
    pub id: &'static str,
    pub label: &'static str,
    pub default_model: &'static str,
    pub supports_reasoning_effort: bool,
    pub requires_base_url: bool,
    pub wire_protocol: WireProtocol,
    pub base_url: Option<&'static str>,
    pub env_keys: &'static [&'static str],
    pub setup_hint: &'static str,
}

pub const PROVIDER_DEFINITIONS: &[ProviderDefinition] = &[
    ProviderDefinition {
        id: "anthropic",
        label: "Claude API",
        default_model: "claude-haiku-4-5",
        supports_reasoning_effort: true,
        requires_base_url: false,
        wire_protocol: WireProtocol::Anthropic,
        base_url: Some("https://api.anthropic.com"),
        env_keys: &["ANTHROPIC_LLM_API_KEY", "ANTHROPIC_API_KEY"],
        setup_hint: "Use ANTHROPIC_API_KEY or paste a Claude API key.",
    },
    ProviderDefinition {
        id: "openai",
        label: "OpenAI API",
        default_model: "gpt-4o",
        supports_reasoning_effort: true,
        requires_base_url: false,
        wire_protocol: WireProtocol::OpenAi,
        base_url: Some("https://api.openai.com/v1"),
        env_keys: &["OPENAI_LLM_API_KEY", "OPENAI_API_KEY"],
        setup_hint: "Use OPENAI_API_KEY or paste an OpenAI API key.",
    },
    ProviderDefinition {
        id: "google",
        label: "Gemini API",
        default_model: "gemini-3-flash-preview",
        supports_reasoning_effort: true,
        requires_base_url: false,
        wire_protocol: WireProtocol::OpenAi,
        base_url: Some("https://generativelanguage.googleapis.com/v1beta/openai"),
        env_keys: &[
            "GOOGLE_GENERATIVE_AI_API_KEY",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "GEMINI_LLM_API_KEY",
            "GOOGLE_LLM_API_KEY",
        ],
        setup_hint: "Use GOOGLE_GENERATIVE_AI_API_KEY, GEMINI_API_KEY, or paste a Gemini API key.",
    },
    ProviderDefinition {
        id: "mistral",
        label: "Mistral API",
        default_model: "mistral-large-latest",
        supports_reasoning_effort: false,
        requires_base_url: false,
        wire_protocol: WireProtocol::OpenAi,
        base_url: Some("https://api.mistral.ai/v1"),
        env_keys: &["MISTRAL_LLM_API_KEY", "MISTRAL_API_KEY"],
        setup_hint: "Use MISTRAL_API_KEY or paste a Mistral API key.",
    },
    ProviderDefinition {
        id: "openrouter",
        label: "OpenRouter API",
        default_model: "anthropic/claude-3.5-sonnet",
        supports_reasoning_effort: true,
        requires_base_url: false,
        wire_protocol: WireProtocol::OpenAi,
        base_url: Some("https://openrouter.ai/api/v1"),
        env_keys: &["OPENROUTER_LLM_API_KEY", "OPENROUTER_API_KEY"],
        setup_hint: "Use OPENROUTER_API_KEY or paste an OpenRouter API key.",
    },
    ProviderDefinition {
        id: "minimax",
        label: "MiniMax API",
        default_model: "MiniMax-M3",
        supports_reasoning_effort: true,
        requires_base_url: false,
        wire_protocol: WireProtocol::Anthropic,
        base_url: Some("https://api.minimax.io/anthropic"),
        env_keys: &["MINIMAX_API_KEY"],
        setup_hint: "Use MINIMAX_API_KEY or paste a MiniMax API key.",
    },
    ProviderDefinition {
        id: "minimax-token-plan",
        label: "MiniMax Token Plan",
        default_model: "MiniMax-M3",
        supports_reasoning_effort: true,
        requires_base_url: false,
        wire_protocol: WireProtocol::Anthropic,
        base_url: Some("https://api.minimax.io/anthropic"),
        env_keys: &["MINIMAX_TOKEN_PLAN_API_KEY"],
        setup_hint: "Use MINIMAX_TOKEN_PLAN_API_KEY or paste a MiniMax token-plan API key.",
    },
    ProviderDefinition {
        id: "openai-compatible",
        label: "OpenAI Compatible",
        default_model: "",
        supports_reasoning_effort: false,
        requires_base_url: true,
        wire_protocol: WireProtocol::OpenAi,
        base_url: None,
        env_keys: &["OPENAI_COMPATIBLE_API_KEY"],
        setup_hint: "Use a custom OpenAI-compatible base URL.",
    },
    ProviderDefinition {
        id: "fal",
        label: "fal.ai (All-in-One)",
        default_model: "google/gemini-4-hydrogen",
        supports_reasoning_effort: true,
        requires_base_url: false,
        wire_protocol: WireProtocol::OpenAi,
        base_url: Some("https://fal.run/openrouter/router/openai/v1"),
        env_keys: &["FAL_KEY", "FAL_API_KEY"],
        setup_hint: "One fal.ai API key powers Chat AI, Voice Cloning, and PiP Lip-Sync (pay-as-you-go).",
    },
];

pub fn normalize_provider_id(provider: &str) -> Option<&'static str> {
    let lower = provider.trim().to_ascii_lowercase();
    match lower.as_str() {
        "" => None,
        "claude" | "anthropic-proxy" => Some("anthropic"),
        "gemini" => Some("google"),
        "fal" | "fal.ai" | "fal-ai" => Some("fal"),
        other => PROVIDER_DEFINITIONS
            .iter()
            .find(|p| p.id == other)
            .map(|p| p.id),
    }
}

pub fn get_provider_definition(id: &str) -> Option<&'static ProviderDefinition> {
    let normalized = normalize_provider_id(id)?;
    PROVIDER_DEFINITIONS.iter().find(|p| p.id == normalized)
}

pub fn get_reasoning_effort_options(provider_id: &str) -> &'static [ReasoningEffort] {
    if matches!(
        normalize_provider_id(provider_id),
        Some("minimax" | "minimax-token-plan")
    ) {
        &[ReasoningEffort::None, ReasoningEffort::Medium]
    } else {
        &[
            ReasoningEffort::None,
            ReasoningEffort::Minimal,
            ReasoningEffort::Low,
            ReasoningEffort::Medium,
            ReasoningEffort::High,
            ReasoningEffort::Xhigh,
        ]
    }
}

pub fn get_reasoning_effort_label(provider_id: &str, effort: ReasoningEffort) -> &'static str {
    if matches!(
        normalize_provider_id(provider_id),
        Some("minimax" | "minimax-token-plan")
    ) && effort == ReasoningEffort::Medium
    {
        return "On";
    }
    match effort {
        ReasoningEffort::None => "None",
        ReasoningEffort::Minimal => "Minimal",
        ReasoningEffort::Low => "Low",
        ReasoningEffort::Medium => "Medium",
        ReasoningEffort::High => "High",
        ReasoningEffort::Xhigh => "Extra high",
    }
}

/// Build the provider-specific JSON wire payload (`/chat/completions` or `/v1/messages`).
pub fn build_wire_request(
    provider_id: &str,
    model: &str,
    system_prompt: &str,
    messages: &[ChatMessage],
    tools: &[Value],
    reasoning_effort: Option<ReasoningEffort>,
    stream: bool,
) -> Result<(WireProtocol, Value)> {
    let def = get_provider_definition(provider_id)
        .ok_or_else(|| anyhow::anyhow!("unsupported LLM provider `{provider_id}`"))?;
    let effective_model = if model.trim().is_empty() {
        def.default_model
    } else {
        model.trim()
    };

    match def.wire_protocol {
        WireProtocol::Anthropic => {
            let wire_msgs: Vec<Value> = messages
                .iter()
                .filter(|m| m.role != ChatRole::System)
                .map(|m| {
                    let role = match m.role {
                        ChatRole::Assistant => "assistant",
                        ChatRole::User | ChatRole::Tool | ChatRole::System => "user",
                    };
                    if m.role == ChatRole::Tool {
                        json!({
                            "role": "user",
                            "content": [{
                                "type": "tool_result",
                                "tool_use_id": m.tool_call_id.clone().unwrap_or_default(),
                                "content": m.content,
                            }]
                        })
                    } else if !m.tool_calls.is_empty() {
                        let mut blocks = Vec::new();
                        if !m.content.is_empty() {
                            blocks.push(json!({ "type": "text", "text": m.content }));
                        }
                        for tc in &m.tool_calls {
                            let input: Value =
                                serde_json::from_str(&tc.arguments_json).unwrap_or_else(|_| json!({}));
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": tc.id,
                                "name": tc.name,
                                "input": input,
                            }));
                        }
                        json!({ "role": "assistant", "content": blocks })
                    } else {
                        json!({ "role": role, "content": m.content })
                    }
                })
                .collect();

            let mut body = json!({
                "model": effective_model,
                "system": system_prompt,
                "messages": wire_msgs,
                "stream": stream,
            });
            // MiniMax & non-Claude Anthropic-compat endpoints require explicit 16k max_tokens floor.
            let is_claude_slug = effective_model.starts_with("claude-");
            if def.id == "minimax" || def.id == "minimax-token-plan" || !is_claude_slug {
                body["max_tokens"] = json!(ANTHROPIC_API_MAX_OUTPUT_TOKENS);
            } else {
                body["max_tokens"] = json!(8192);
            }
            if !tools.is_empty() {
                body["tools"] = json!(tools
                    .iter()
                    .map(|t| json!({
                        "name": t["function"]["name"],
                        "description": t["function"]["description"],
                        "input_schema": t["function"]["parameters"],
                    }))
                    .collect::<Vec<_>>());
            }
            if matches!(reasoning_effort, Some(e) if e != ReasoningEffort::None)
                && def.supports_reasoning_effort
            {
                if def.id == "minimax" || def.id == "minimax-token-plan" {
                    body["thinking"] = json!({ "type": "adaptive" });
                } else {
                    body["thinking"] = json!({ "type": "enabled", "budget_tokens": 2048 });
                }
            }
            Ok((WireProtocol::Anthropic, body))
        }
        WireProtocol::OpenAi => {
            let mut wire_msgs = vec![json!({ "role": "system", "content": system_prompt })];
            for m in messages {
                if m.role == ChatRole::System {
                    continue;
                }
                if m.role == ChatRole::Tool {
                    wire_msgs.push(json!({
                        "role": "tool",
                        "tool_call_id": m.tool_call_id.clone().unwrap_or_default(),
                        "content": m.content,
                    }));
                } else if !m.tool_calls.is_empty() {
                    wire_msgs.push(json!({
                        "role": "assistant",
                        "content": if m.content.is_empty() { Value::Null } else { json!(m.content) },
                        "tool_calls": m.tool_calls.iter().map(|tc| json!({
                            "id": tc.id,
                            "type": "function",
                            "function": {
                                "name": tc.name,
                                "arguments": tc.arguments_json,
                            }
                        })).collect::<Vec<_>>()
                    }));
                } else {
                    let role = match m.role {
                        ChatRole::Assistant => "assistant",
                        ChatRole::User => "user",
                        ChatRole::Tool => "tool",
                        ChatRole::System => "system",
                    };
                    wire_msgs.push(json!({ "role": role, "content": m.content }));
                }
            }

            let mut body = json!({
                "model": effective_model,
                "messages": wire_msgs,
                "stream": stream,
            });
            if !tools.is_empty() {
                body["tools"] = Value::Array(tools.to_vec());
            }
            if let Some(effort) = reasoning_effort {
                if effort != ReasoningEffort::None && def.supports_reasoning_effort {
                    let effort_str = match effort {
                        ReasoningEffort::Minimal | ReasoningEffort::Low => "low",
                        ReasoningEffort::Medium => "medium",
                        ReasoningEffort::High | ReasoningEffort::Xhigh => "high",
                        ReasoningEffort::None => "none",
                    };
                    body["reasoning_effort"] = json!(effort_str);
                }
            }
            Ok((WireProtocol::OpenAi, body))
        }
    }
}

// ---------------------------------------------------------------------------
// Chat History & Manual Context Compaction (`chat-compaction.ts`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelToolCall {
    pub id: String,
    pub name: String,
    pub arguments_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: ChatRole,
    pub content: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ModelToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionBudget {
    pub used_tokens: usize,
    pub budget_tokens: usize,
    pub ratio: f64,
}

pub fn estimate_history_tokens(messages: &[ChatMessage]) -> usize {
    let chars: usize = messages.iter().map(|m| m.content.len()).sum();
    chars.div_ceil(CHARS_PER_TOKEN)
}

pub fn budget_snapshot(messages: &[ChatMessage], budget_tokens: usize) -> CompactionBudget {
    let used_tokens = estimate_history_tokens(messages);
    CompactionBudget {
        used_tokens,
        budget_tokens,
        ratio: if budget_tokens > 0 {
            used_tokens as f64 / budget_tokens as f64
        } else {
            0.0
        },
    }
}

pub fn compaction_split_index(messages: &[ChatMessage]) -> Option<usize> {
    if messages.len() < 4 {
        return None;
    }
    let split = messages.len() / 2;
    for (idx, msg) in messages.iter().enumerate().skip(split) {
        if msg.role == ChatRole::User {
            return Some(idx);
        }
    }
    Some(split)
}

pub fn apply_compaction(
    messages: &[ChatMessage],
    split_index: usize,
    summary: String,
    summary_at: String,
) -> Vec<ChatMessage> {
    let tail = &messages[split_index.min(messages.len())..];
    let mut compacted = Vec::with_capacity(1 + tail.len());
    compacted.push(ChatMessage {
        id: next_unique_id("summary"),
        role: ChatRole::Assistant,
        content: summary,
        created_at: summary_at,
        tool_calls: Vec::new(),
        tool_call_id: None,
    });
    compacted.extend_from_slice(tail);
    compacted
}

pub fn compaction_reduces_history(original: &[ChatMessage], compacted: &[ChatMessage]) -> bool {
    estimate_history_tokens(compacted) < estimate_history_tokens(original)
}

// ---------------------------------------------------------------------------
// Incremental Streaming SSE Parser (OpenAI `/chat/completions` & Anthropic `/messages`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseStreamEvent {
    TextDelta(String),
    ToolCallReady(ModelToolCall),
    Usage(TokenUsage),
    Done,
}

#[derive(Debug, Default)]
struct PendingToolCall {
    id: String,
    name: String,
    args: String,
}

/// Pure-Rust streaming SSE accumulator handling both OpenAI & Anthropic wire formats.
pub struct SseParser {
    protocol: WireProtocol,
    line_buf: String,
    current_event: Option<String>,
    pending_tools: BTreeMap<usize, PendingToolCall>,
    emitted_tools: bool,
}

impl SseParser {
    pub fn new(protocol: WireProtocol) -> Self {
        Self {
            protocol,
            line_buf: String::new(),
            current_event: None,
            pending_tools: BTreeMap::new(),
            emitted_tools: false,
        }
    }

    pub fn feed(&mut self, chunk: &str) -> Result<Vec<SseStreamEvent>> {
        self.line_buf.push_str(chunk);
        let mut events = Vec::new();
        while let Some(pos) = self.line_buf.find('\n') {
            let line = self.line_buf[..pos].trim_end_matches('\r').to_string();
            self.line_buf.drain(..=pos);
            self.process_line(&line, &mut events)?;
        }
        Ok(events)
    }

    pub fn finish(&mut self) -> Result<Vec<SseStreamEvent>> {
        let mut events = Vec::new();
        if !self.line_buf.is_empty() {
            let tail = std::mem::take(&mut self.line_buf);
            self.process_line(tail.trim_end_matches('\r'), &mut events)?;
        }
        self.flush_pending_tools(&mut events);
        Ok(events)
    }

    fn flush_pending_tools(&mut self, events: &mut Vec<SseStreamEvent>) {
        if self.emitted_tools || self.pending_tools.is_empty() {
            return;
        }
        self.emitted_tools = true;
        let map = std::mem::take(&mut self.pending_tools);
        for (_, tc) in map {
            events.push(SseStreamEvent::ToolCallReady(ModelToolCall {
                id: if tc.id.is_empty() {
                    next_unique_id("call")
                } else {
                    tc.id
                },
                name: tc.name,
                arguments_json: if tc.args.is_empty() {
                    "{}".to_string()
                } else {
                    tc.args
                },
            }));
        }
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<SseStreamEvent>) -> Result<()> {
        if line.is_empty() {
            self.current_event = None;
            return Ok(());
        }
        if let Some(ev) = line.strip_prefix("event:") {
            self.current_event = Some(ev.trim().to_string());
            return Ok(());
        }
        let Some(data_raw) = line.strip_prefix("data:") else {
            return Ok(());
        };
        let data = data_raw.trim();
        if data == "[DONE]" {
            self.flush_pending_tools(out);
            out.push(SseStreamEvent::Done);
            return Ok(());
        }

        let val: Value = serde_json::from_str(data)?;
        match self.protocol {
            WireProtocol::OpenAi => {
                if let Some(usage) = val.get("usage").filter(|u| !u.is_null()) {
                    out.push(SseStreamEvent::Usage(TokenUsage {
                        input_tokens: usage.get("prompt_tokens").and_then(Value::as_u64),
                        output_tokens: usage.get("completion_tokens").and_then(Value::as_u64),
                    }));
                }
                if let Some(choices) = val.get("choices").and_then(Value::as_array) {
                    if let Some(choice) = choices.first() {
                        let delta = &choice["delta"];
                        if let Some(txt) = delta.get("content").and_then(Value::as_str) {
                            if !txt.is_empty() {
                                out.push(SseStreamEvent::TextDelta(txt.to_string()));
                            }
                        }
                        if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                            for tc in tcs {
                                let idx = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                                let entry = self.pending_tools.entry(idx).or_default();
                                if let Some(id) = tc.get("id").and_then(Value::as_str) {
                                    entry.id = id.to_string();
                                }
                                if let Some(func) = tc.get("function") {
                                    if let Some(name) = func.get("name").and_then(Value::as_str) {
                                        entry.name.push_str(name);
                                    }
                                    if let Some(arg_part) =
                                        func.get("arguments").and_then(Value::as_str)
                                    {
                                        entry.args.push_str(arg_part);
                                    }
                                }
                            }
                        }
                        if choice
                            .get("finish_reason")
                            .and_then(Value::as_str)
                            .is_some_and(|r| r == "tool_calls" || r == "stop")
                        {
                            self.flush_pending_tools(out);
                        }
                    }
                }
            }
            WireProtocol::Anthropic => {
                let ev_type = self
                    .current_event
                    .as_deref()
                    .or_else(|| val.get("type").and_then(Value::as_str))
                    .unwrap_or("");
                match ev_type {
                    "content_block_start" => {
                        let idx = val.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        if let Some(block) = val.get("content_block") {
                            if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                                let entry = self.pending_tools.entry(idx).or_default();
                                if let Some(id) = block.get("id").and_then(Value::as_str) {
                                    entry.id = id.to_string();
                                }
                                if let Some(name) = block.get("name").and_then(Value::as_str) {
                                    entry.name = name.to_string();
                                }
                            }
                        }
                    }
                    "content_block_delta" => {
                        let idx = val.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        if let Some(delta) = val.get("delta") {
                            match delta.get("type").and_then(Value::as_str) {
                                Some("text_delta") => {
                                    if let Some(txt) = delta.get("text").and_then(Value::as_str) {
                                        out.push(SseStreamEvent::TextDelta(txt.to_string()));
                                    }
                                }
                                Some("input_json_delta") => {
                                    if let Some(partial) =
                                        delta.get("partial_json").and_then(Value::as_str)
                                    {
                                        self.pending_tools
                                            .entry(idx)
                                            .or_default()
                                            .args
                                            .push_str(partial);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    "content_block_stop" => {
                        let idx = val.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        if let Some(tc) = self.pending_tools.remove(&idx) {
                            out.push(SseStreamEvent::ToolCallReady(ModelToolCall {
                                id: if tc.id.is_empty() {
                                    next_unique_id("toolu")
                                } else {
                                    tc.id
                                },
                                name: tc.name,
                                arguments_json: if tc.args.is_empty() {
                                    "{}".to_string()
                                } else {
                                    tc.args
                                },
                            }));
                        }
                    }
                    "message_delta" => {
                        if let Some(usage) = val.get("usage") {
                            out.push(SseStreamEvent::Usage(TokenUsage {
                                input_tokens: usage.get("input_tokens").and_then(Value::as_u64),
                                output_tokens: usage.get("output_tokens").and_then(Value::as_u64),
                            }));
                        }
                    }
                    "message_stop" => {
                        self.flush_pending_tools(out);
                        out.push(SseStreamEvent::Done);
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

/// Parse a complete raw SSE stream string into a [`ModelTurnOutput`].
pub fn parse_sse_turn(protocol: WireProtocol, raw_sse: &str) -> Result<ModelTurnOutput> {
    let mut parser = SseParser::new(protocol);
    let mut events = parser.feed(raw_sse)?;
    events.extend(parser.finish()?);

    let mut text = String::new();
    let mut tool_calls = Vec::new();
    let mut usage = None;
    for ev in events {
        match ev {
            SseStreamEvent::TextDelta(t) => text.push_str(&t),
            SseStreamEvent::ToolCallReady(tc) => tool_calls.push(tc),
            SseStreamEvent::Usage(u) => usage = Some(u),
            SseStreamEvent::Done => {}
        }
    }
    Ok(ModelTurnOutput {
        text,
        tool_calls,
        usage,
        raw_sse: Some(raw_sse.to_string()),
    })
}

// ---------------------------------------------------------------------------
// Document-Bound Tool Executor & AgentLoop (`agent-tools.ts`)
// ---------------------------------------------------------------------------

pub fn is_mutating_tool(name: &str) -> bool {
    !matches!(
        name,
        "getCurrentDocument" | "getTranscript" | "buildScene"
    )
}

pub fn agent_tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "getCurrentDocument",
                "description": "Inspect the current project, assets (including durationSec), clips, trims, zoomRanges, and annotations.",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "getTranscript",
                "description": "Return transcript segments and word timecodes for the project.",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "buildScene",
                "description": "Compute the compositor SceneDescription preview summary.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "width": { "type": "integer", "default": 1920 },
                        "height": { "type": "integer", "default": 1080 }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "addTrim",
                "description": "Cut/trim a virtual timeline span `[startSec, endSec]` inside playable clips.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "startSec": { "type": "number" },
                        "endSec": { "type": "number" },
                        "reason": { "type": "string" }
                    },
                    "required": ["startSec", "endSec"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "addZoom",
                "description": "Add a zoom region `[startSec, endSec]` anchored to a visible clip.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "startSec": { "type": "number" },
                        "endSec": { "type": "number" },
                        "depth": { "type": "integer", "default": 2 },
                        "cx": { "type": "number", "default": 0.5 },
                        "cy": { "type": "number", "default": 0.5 }
                    },
                    "required": ["startSec", "endSec"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "removeModifier",
                "description": "Remove a trim, zoom, or annotation region by id.",
                "parameters": {
                    "type": "object",
                    "properties": { "id": { "type": "string" } },
                    "required": ["id"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "reorderClips",
                "description": "Move a timeline clip to a new zero-based index and resequence clips.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "clipId": { "type": "string" },
                        "targetIndex": { "type": "integer", "minimum": 0 }
                    },
                    "required": ["clipId", "targetIndex"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "setProjectInfo",
                "description": "Update project title or transcription vocabulary.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "vocabulary": { "type": ["string", "null"] }
                    }
                }
            }
        }),
    ]
}

pub fn build_agent_system_prompt(allow_agent_edits: bool, doc: &AxcutDocument) -> String {
    let consent_clause = if allow_agent_edits {
        "Project edits are enabled. Always read `getCurrentDocument` before placing or targeting timeline edits, and never invent clip/region IDs or out-of-range bounds."
    } else {
        "IMPORTANT: `allowAgentEdits` is FALSE. You MUST NOT emit any mutating tool calls (`addTrim`, `addZoom`, `removeModifier`, `reorderClips`, `setProjectInfo`). Ask the user for permission or to enable project edits first."
    };
    format!(
        "You are OpenScreen's native editing assistant for project \"{}\" (id={}, schemaVersion={}). {consent_clause}",
        doc.project.title, doc.project.id, doc.schema_version
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentToolExecution {
    pub ok: bool,
    pub mutated: bool,
    pub result_json: String,
    pub document: Option<AxcutDocument>,
}

/// Pure document-level executor matching `electron/ai-edition/agent-tools.ts`.
pub fn execute_agent_tool(
    doc: &AxcutDocument,
    name: &str,
    args_json: &str,
    allow_agent_edits: bool,
) -> AgentToolExecution {
    let args: Value = match serde_json::from_str(args_json) {
        Ok(v) => v,
        Err(err) => {
            return AgentToolExecution {
                ok: false,
                mutated: false,
                result_json: json!({ "error": format!("invalid tool arguments JSON: {err}") }).to_string(),
                document: None,
            }
        }
    };

    if is_mutating_tool(name) && !allow_agent_edits {
        return AgentToolExecution {
            ok: false,
            mutated: false,
            result_json: json!({
                "error": "consent_required",
                "consentRequired": true,
                "setting": "allowAgentEdits",
                "tool": name,
                "message": format!("Project edits are disabled (`allowAgentEdits=false`). Ask the user for confirmation before running `{name}`.")
            })
            .to_string(),
            document: None,
        };
    }

    match name {
        "getCurrentDocument" => {
            let timeline_end = doc
                .timeline
                .clips
                .iter()
                .map(|c| c.timeline_end_sec)
                .fold(0.0_f64, f64::max);
            let payload = json!({
                "project": doc.project,
                "timelineEndSec": timeline_end,
                "assets": doc.assets.iter().map(|a| json!({
                    "id": a.id,
                    "kind": a.kind,
                    "label": a.label,
                    "durationSec": a.duration_sec,
                    "hasTranscript": doc.transcripts.iter().any(|t| t.asset_id == a.id)
                        || doc.transcript.as_ref().is_some_and(|t| t.asset_id == a.id),
                })).collect::<Vec<_>>(),
                "clips": doc.timeline.clips,
                "trimRanges": doc.timeline.trim_ranges,
                "zoomRanges": doc.zoom_ranges,
                "annotations": doc.annotations,
            });
            AgentToolExecution {
                ok: true,
                mutated: false,
                result_json: payload.to_string(),
                document: None,
            }
        }

        "getTranscript" => {
            let tr = doc.transcript.as_ref().or_else(|| doc.transcripts.first());
            let payload = match tr {
                Some(t) => json!({
                    "assetId": t.asset_id,
                    "language": t.language,
                    "segments": t.segments,
                    "wordCount": t.words.len(),
                }),
                None => json!({ "segments": [], "wordCount": 0 }),
            };
            AgentToolExecution {
                ok: true,
                mutated: false,
                result_json: payload.to_string(),
                document: None,
            }
        }

        "buildScene" => {
            let w = args.get("width").and_then(Value::as_u64).unwrap_or(1920).max(1) as u32;
            let h = args.get("height").and_then(Value::as_u64).unwrap_or(1080).max(1) as u32;
            let scene = build_scene_description(
                doc,
                SceneOutput {
                    width: w,
                    height: h,
                    fps: None,
                },
            );
            AgentToolExecution {
                ok: true,
                mutated: false,
                result_json: serde_json::to_string(&scene).unwrap_or_default(),
                document: None,
            }
        }

        "addZoom" => {
            let start_sec = args
                .get("startSec")
                .and_then(Value::as_f64)
                .or_else(|| args.get("startMs").and_then(Value::as_f64).map(|m| m / 1000.0));
            let end_sec = args
                .get("endSec")
                .and_then(Value::as_f64)
                .or_else(|| args.get("endMs").and_then(Value::as_f64).map(|m| m / 1000.0));
            let (Some(s), Some(e)) = (start_sec, end_sec) else {
                return err_exec("missing startSec/endSec for addZoom");
            };
            if !s.is_finite() || !e.is_finite() || s < 0.0 || e <= s {
                return err_exec(format!("invalid zoom span [{s}, {e}]"));
            }

            // Anchor onto a playable clip covering [s, e]; refuse spans covering no clip.
            let Some((clip, src_s, src_e)) = find_anchor_clip(&doc.timeline.clips, s, e) else {
                let timeline_end = doc
                    .timeline
                    .clips
                    .iter()
                    .map(|c| c.timeline_end_sec)
                    .fold(0.0_f64, f64::max);
                return err_exec(format!(
                    "The span {s:.1}–{e:.1} s covers no clip, so no zoom was placed (it could never play). The timeline runs 0.0–{timeline_end:.1} s."
                ));
            };

            let depth = args.get("depth").and_then(Value::as_u64).unwrap_or(2).clamp(1, 6) as u8;
            let cx = args.get("cx").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0, 1.0);
            let cy = args.get("cy").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0, 1.0);

            let mut next = doc.clone();
            let zoom_id = next_unique_id("zoom");
            let clamped_s = s.max(clip.timeline_start_sec);
            let clamped_e = e.min(clip.timeline_end_sec);
            next.zoom_ranges.push(AxcutZoomRegion {
                id: zoom_id.clone(),
                start_ms: clamped_s * 1000.0,
                end_ms: clamped_e * 1000.0,
                clip_id: Some(clip.id.clone()),
                source_start_sec: Some(src_s),
                source_end_sec: Some(src_e),
                depth,
                focus: ZoomFocus { cx, cy },
                focus_mode: Some(ZoomFocusMode::Manual),
                rotation_preset: None,
                custom_scale: None,
                source: Some(ZoomSource::Manual),
                hide_cursor: None,
            });
            if let Err(err) = validate_document(&next) {
                return err_exec(format!("document validation failed: {err}"));
            }
            AgentToolExecution {
                ok: true,
                mutated: true,
                result_json: json!({
                    "ok": true,
                    "id": zoom_id,
                    "clipId": clip.id,
                    "startSec": clamped_s,
                    "endSec": clamped_e,
                })
                .to_string(),
                document: Some(next),
            }
        }

        "addTrim" => {
            let (Some(s), Some(e)) = (
                args.get("startSec").and_then(Value::as_f64),
                args.get("endSec").and_then(Value::as_f64),
            ) else {
                return err_exec("missing startSec/endSec for addTrim");
            };
            if !s.is_finite() || !e.is_finite() || s < 0.0 || e <= s {
                return err_exec(format!("invalid trim span [{s}, {e}]"));
            }
            let Some((clip, src_s, src_e)) = find_anchor_clip(&doc.timeline.clips, s, e) else {
                return err_exec(format!(
                    "The trim span {s:.1}–{e:.1} s covers no playable clip."
                ));
            };
            let reason = args
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("agent trim")
                .to_string();
            let mut next = doc.clone();
            let trim_id = next_unique_id("trim");
            next.timeline.trim_ranges.push(AxcutTrimRange {
                id: trim_id.clone(),
                asset_id: clip.asset_id.clone(),
                clip_id: Some(clip.id.clone()),
                start_sec: src_s,
                end_sec: src_e,
                reason,
                origin: RegionOrigin::Agent,
            });
            if let Err(err) = validate_document(&next) {
                return err_exec(format!("document validation failed: {err}"));
            }
            AgentToolExecution {
                ok: true,
                mutated: true,
                result_json: json!({
                    "ok": true,
                    "id": trim_id,
                    "clipId": clip.id,
                    "startSec": src_s,
                    "endSec": src_e,
                })
                .to_string(),
                document: Some(next),
            }
        }

        "removeModifier" => {
            let Some(id) = args.get("id").and_then(Value::as_str) else {
                return err_exec("missing modifier `id`");
            };
            let mut next = doc.clone();
            let before = next.timeline.trim_ranges.len()
                + next.zoom_ranges.len()
                + next.annotations.len();
            next.timeline.trim_ranges.retain(|r| r.id != id);
            next.zoom_ranges.retain(|r| r.id != id);
            next.annotations.retain(|r| r.id != id);
            let after = next.timeline.trim_ranges.len()
                + next.zoom_ranges.len()
                + next.annotations.len();
            if after == before {
                return err_exec(format!("modifier `{id}` not found"));
            }
            AgentToolExecution {
                ok: true,
                mutated: true,
                result_json: json!({ "ok": true, "removed": id }).to_string(),
                document: Some(next),
            }
        }

        "reorderClips" => {
            let Some(clip_id) = args.get("clipId").and_then(Value::as_str) else {
                return err_exec("missing `clipId`");
            };
            let Some(target_idx) = args.get("targetIndex").and_then(Value::as_u64) else {
                return err_exec("missing `targetIndex`");
            };
            let mut next = doc.clone();
            let Some(from_idx) = next.timeline.clips.iter().position(|c| c.id == clip_id) else {
                return err_exec(format!("clip `{clip_id}` not found"));
            };
            let clip = next.timeline.clips.remove(from_idx);
            let dest = (target_idx as usize).min(next.timeline.clips.len());
            next.timeline.clips.insert(dest, clip);
            next.timeline.clips = resequence_clips(&next.timeline.clips);
            AgentToolExecution {
                ok: true,
                mutated: true,
                result_json: json!({ "ok": true, "clipId": clip_id, "targetIndex": dest }).to_string(),
                document: Some(next),
            }
        }

        "setProjectInfo" => {
            let mut next = doc.clone();
            if let Some(title) = args.get("title").and_then(Value::as_str) {
                let t = title.trim();
                if t.is_empty() {
                    return err_exec("project title cannot be empty");
                }
                next.project.title = t.to_string();
            }
            if args.get("vocabulary").is_some() {
                next.project.vocabulary = args
                    .get("vocabulary")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
            }
            AgentToolExecution {
                ok: true,
                mutated: true,
                result_json: json!({ "ok": true, "title": next.project.title }).to_string(),
                document: Some(next),
            }
        }

        other => err_exec(format!("unknown agent tool `{other}`")),
    }
}

fn err_exec(msg: impl Into<String>) -> AgentToolExecution {
    AgentToolExecution {
        ok: false,
        mutated: false,
        result_json: json!({ "error": msg.into() }).to_string(),
        document: None,
    }
}

fn find_anchor_clip(
    clips: &[crate::document::AxcutClip],
    start_sec: f64,
    end_sec: f64,
) -> Option<(&crate::document::AxcutClip, f64, f64)> {
    // Prefer the clip with largest overlap with virtual [start_sec, end_sec].
    clips
        .iter()
        .filter_map(|clip| {
            let ov_s = start_sec.max(clip.timeline_start_sec);
            let ov_e = end_sec.min(clip.timeline_end_sec);
            let overlap = ov_e - ov_s;
            if overlap <= 1e-6 {
                return None;
            }
            let tl_dur = (clip.timeline_end_sec - clip.timeline_start_sec).max(1e-6);
            let src_end = clip.resolved_source_end_sec();
            let src_dur = (src_end - clip.source_start_sec).max(0.0);
            let ratio_s = (ov_s - clip.timeline_start_sec) / tl_dur;
            let ratio_e = (ov_e - clip.timeline_start_sec) / tl_dur;
            let mapped_s = clip.source_start_sec + ratio_s * src_dur;
            let mapped_e = clip.source_start_sec + ratio_e * src_dur;
            Some((overlap, clip, mapped_s, mapped_e))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, clip, s, e)| (clip, s, e))
}

// ---------------------------------------------------------------------------
// Wire Recording & Multi-Turn `AgentLoop`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTurnOutput {
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ModelToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sse: Option<String>,
}

/// Recorded wire-level tool call emitted by the LLM (single source of truth for `openscreen-eval`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireToolCallRecord {
    pub turn_index: usize,
    pub tool_call_id: String,
    pub name: String,
    pub args_json: String,
    pub mutating: bool,
    pub ok: bool,
    pub mutated_document: bool,
    pub result_json: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentRunResult {
    pub answer: String,
    pub before: AxcutDocument,
    pub after: AxcutDocument,
    pub mutated: bool,
    pub wire_calls: Vec<WireToolCallRecord>,
    pub final_history: Vec<ChatMessage>,
    pub turns: usize,
    pub usage: TokenUsage,
}

pub trait AgentTransport {
    fn complete_turn(&mut self, wire_request_body: &Value) -> Result<ModelTurnOutput>;
}

/// Deterministic offline transport replaying scripted turns or raw SSE cassettes.
#[derive(Debug, Default)]
pub struct MockWireTransport {
    pub protocol: Option<WireProtocol>,
    pub turns: std::collections::VecDeque<ModelTurnOutput>,
    pub recorded_requests: Vec<Value>,
}

impl MockWireTransport {
    pub fn from_turns(turns: impl IntoIterator<Item = ModelTurnOutput>) -> Self {
        Self {
            protocol: None,
            turns: turns.into_iter().collect(),
            recorded_requests: Vec::new(),
        }
    }

    pub fn from_sse_turns(
        protocol: WireProtocol,
        raw_sse_turns: impl IntoIterator<Item = String>,
    ) -> Result<Self> {
        let mut turns = std::collections::VecDeque::new();
        for sse in raw_sse_turns {
            turns.push_back(parse_sse_turn(protocol, &sse)?);
        }
        Ok(Self {
            protocol: Some(protocol),
            turns,
            recorded_requests: Vec::new(),
        })
    }
}

impl AgentTransport for MockWireTransport {
    fn complete_turn(&mut self, wire_request_body: &Value) -> Result<ModelTurnOutput> {
        self.recorded_requests.push(wire_request_body.clone());
        self.turns
            .pop_front()
            .ok_or_else(|| anyhow::anyhow!("MockWireTransport ran out of scripted turns"))
    }
}

pub struct AgentLoopConfig {
    pub provider_id: String,
    pub model: String,
    pub allow_agent_edits: bool,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub max_turns: usize,
}

impl Default for AgentLoopConfig {
    fn default() -> Self {
        Self {
            provider_id: "openai".to_string(),
            model: "gpt-4o".to_string(),
            allow_agent_edits: true,
            reasoning_effort: None,
            max_turns: 8,
        }
    }
}

pub fn run_agent_loop(
    initial_doc: &AxcutDocument,
    history: &[ChatMessage],
    user_prompt: &str,
    config: &AgentLoopConfig,
    transport: &mut dyn AgentTransport,
) -> Result<AgentRunResult> {
    let before = initial_doc.clone();
    let mut current_doc = initial_doc.clone();
    let mut messages = history.to_vec();
    messages.push(ChatMessage {
        id: next_unique_id("msg"),
        role: ChatRole::User,
        content: user_prompt.to_string(),
        created_at: now_iso8601(),
        tool_calls: Vec::new(),
        tool_call_id: None,
    });

    let tools = agent_tool_schemas();
    let mut wire_calls = Vec::new();
    let mut total_usage = TokenUsage::default();
    let mut turns = 0usize;
    let mut final_answer = String::new();

    for turn_idx in 0..config.max_turns.max(1) {
        turns = turn_idx + 1;
        let system_prompt = build_agent_system_prompt(config.allow_agent_edits, &current_doc);
        let (_, wire_req) = build_wire_request(
            &config.provider_id,
            &config.model,
            &system_prompt,
            &messages,
            &tools,
            config.reasoning_effort,
            true,
        )?;
        let out = transport.complete_turn(&wire_req)?;
        if let Some(u) = out.usage {
            total_usage.input_tokens = Some(
                total_usage.input_tokens.unwrap_or(0) + u.input_tokens.unwrap_or(0),
            );
            total_usage.output_tokens = Some(
                total_usage.output_tokens.unwrap_or(0) + u.output_tokens.unwrap_or(0),
            );
        }

        messages.push(ChatMessage {
            id: next_unique_id("msg"),
            role: ChatRole::Assistant,
            content: out.text.clone(),
            created_at: now_iso8601(),
            tool_calls: out.tool_calls.clone(),
            tool_call_id: None,
        });

        if out.tool_calls.is_empty() {
            final_answer = out.text;
            break;
        }

        for tc in out.tool_calls {
            let mutating = is_mutating_tool(&tc.name);
            let exec = execute_agent_tool(
                &current_doc,
                &tc.name,
                &tc.arguments_json,
                config.allow_agent_edits,
            );
            if let Some(updated) = exec.document {
                current_doc = updated;
            }
            wire_calls.push(WireToolCallRecord {
                turn_index: turn_idx,
                tool_call_id: tc.id.clone(),
                name: tc.name.clone(),
                args_json: tc.arguments_json.clone(),
                mutating,
                ok: exec.ok,
                mutated_document: exec.mutated,
                result_json: exec.result_json.clone(),
            });
            messages.push(ChatMessage {
                id: next_unique_id("msg"),
                role: ChatRole::Tool,
                content: exec.result_json,
                created_at: now_iso8601(),
                tool_calls: Vec::new(),
                tool_call_id: Some(tc.id),
            });
        }
    }

    if final_answer.is_empty() {
        final_answer = messages
            .iter()
            .rev()
            .find(|m| m.role == ChatRole::Assistant && !m.content.is_empty())
            .map(|m| m.content.clone())
            .unwrap_or_default();
    }

    let mutated = current_doc != before;
    if !mutated && wire_calls.iter().any(|w| w.mutated_document) {
        bail!("internal invariant violation: wire tool reported mutation without document change");
    }

    Ok(AgentRunResult {
        answer: final_answer,
        before,
        after: current_doc,
        mutated,
        wire_calls,
        final_history: messages,
        turns,
        usage: total_usage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{create_empty_document, AxcutAsset, AssetKind, AxcutClip};

    fn sample_doc() -> AxcutDocument {
        let mut doc = create_empty_document("ai_proj", "AI Demo", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Demo".into(),
            original_path: "demo.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(25.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.project.primary_asset_id = Some("a1".into());
        doc.timeline.clips.push(AxcutClip {
            id: "clip_1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(25.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 25.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        });
        doc
    }

    #[test]
    fn provider_registry_normalization_and_wire_request_invariants() {
        assert_eq!(normalize_provider_id("claude"), Some("anthropic"));
        assert_eq!(normalize_provider_id("gemini"), Some("google"));
        assert_eq!(get_reasoning_effort_label("minimax", ReasoningEffort::Medium), "On");

        let msg = ChatMessage {
            id: "m1".into(),
            role: ChatRole::User,
            content: "Summarize".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        };
        let (proto, body) = build_wire_request(
            "minimax",
            "MiniMax-M3",
            "System",
            &[msg],
            &agent_tool_schemas(),
            Some(ReasoningEffort::Medium),
            true,
        )
        .unwrap();
        assert_eq!(proto, WireProtocol::Anthropic);
        assert_eq!(body["max_tokens"], ANTHROPIC_API_MAX_OUTPUT_TOKENS);
        assert_eq!(body["thinking"]["type"], "adaptive");
    }

    #[test]
    fn sse_parser_accumulates_openai_and_anthropic_tool_calls() {
        let openai_sse = "\
data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"getCurrent\",\"arguments\":\"\"}}]}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"Document\",\"arguments\":\"{}\"}}]}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"content\":\"Checking project.\"},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":42,\"completion_tokens\":9}}\n\n\
data: [DONE]\n\n";
        let parsed = parse_sse_turn(WireProtocol::OpenAi, openai_sse).unwrap();
        assert_eq!(parsed.text, "Checking project.");
        assert_eq!(parsed.tool_calls.len(), 1);
        assert_eq!(parsed.tool_calls[0].id, "call_1");
        assert_eq!(parsed.tool_calls[0].name, "getCurrentDocument");
        assert_eq!(parsed.usage.unwrap().input_tokens, Some(42));

        let anthropic_sse = "\
event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"addZoom\"}}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"startSec\\\":2,\"}}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"endSec\\\":5}\"}}\n\n\
event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"input_tokens\":10,\"output_tokens\":20}}\n\n\
event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        let ant = parse_sse_turn(WireProtocol::Anthropic, anthropic_sse).unwrap();
        assert_eq!(ant.tool_calls.len(), 1);
        assert_eq!(ant.tool_calls[0].name, "addZoom");
        assert_eq!(ant.tool_calls[0].arguments_json, r#"{"startSec":2,"endSec":5}"#);
        assert_eq!(ant.usage.unwrap().output_tokens, Some(20));
    }

    #[test]
    fn manual_compaction_and_agent_loop_sse_replay() {
        let msgs: Vec<ChatMessage> = (0..4)
            .map(|i| ChatMessage {
                id: format!("m{i}"),
                role: if i % 2 == 0 {
                    ChatRole::User
                } else {
                    ChatRole::Assistant
                },
                content: "A reasonably long message about clip timing and zoom decisions.".into(),
                created_at: "2026-01-01T00:00:00Z".into(),
                tool_calls: Vec::new(),
                tool_call_id: None,
            })
            .collect();
        let split = compaction_split_index(&msgs).unwrap();
        assert_eq!(split, 2);
        let compacted = apply_compaction(&msgs, split, "Summary.".into(), "2026-01-01T00:01:00Z".into());
        assert!(compaction_reduces_history(&msgs, &compacted));
        assert_eq!(budget_snapshot(&compacted, DEFAULT_BUDGET_TOKENS).budget_tokens, 80_000);

        // AgentLoop multi-turn replay over SSE: read -> addZoom -> final answer
        let turn1_sse = "\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"getCurrentDocument\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n\
data: [DONE]\n\n".to_string();
        let turn2_sse = "\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c2\",\"function\":{\"name\":\"addZoom\",\"arguments\":\"{\\\"startSec\\\":2,\\\"endSec\\\":6}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n\
data: [DONE]\n\n".to_string();
        let turn3_sse = "\
data: {\"choices\":[{\"delta\":{\"content\":\"Added zoom from 2.0s to 6.0s on clip_1.\"},\"finish_reason\":\"stop\"}]}\n\n\
data: [DONE]\n\n".to_string();

        let mut transport =
            MockWireTransport::from_sse_turns(WireProtocol::OpenAi, [turn1_sse, turn2_sse, turn3_sse])
                .unwrap();
        let res = run_agent_loop(
            &sample_doc(),
            &[],
            "Zoom in at 2s-6s.",
            &AgentLoopConfig::default(),
            &mut transport,
        )
        .unwrap();
        assert!(res.mutated);
        assert_eq!(res.turns, 3);
        assert_eq!(res.wire_calls.len(), 2);
        assert_eq!(res.after.zoom_ranges.len(), 1);
        assert_eq!(res.after.zoom_ranges[0].clip_id.as_deref(), Some("clip_1"));

        // Out-of-bounds zoom is refused cleanly without mutating document.
        let bad_exec = execute_agent_tool(&sample_doc(), "addZoom", r#"{"startSec":90,"endSec":95}"#, true);
        assert!(!bad_exec.ok);
        assert!(!bad_exec.mutated);
        assert!(bad_exec.result_json.contains("covers no clip"));
    }
}

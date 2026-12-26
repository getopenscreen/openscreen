//! Lightweight shared AI chat session data types and manual context-compaction helpers.
//!
//! All agentic chat execution in OpenScreen V3 runs over the Agent Client Protocol (ACP)
//! in `openscreen-acp` + `openscreen-app::acp_runtime` paired with `openscreen-mcp` Live MCP.
//! Off-Menu WGSL shader effect operations live in [`crate::shader_effects`].

use serde::{Deserialize, Serialize};

use crate::store::next_unique_id;

pub use crate::shader_effects::{
    prune_unused_shader_effects, shader_effect_summary_json, ShaderCheckVerdict,
    ShaderEffectChecker,
};

pub const CHARS_PER_TOKEN: usize = 4;
pub const DEFAULT_BUDGET_TOKENS: usize = 80_000;

// ---------------------------------------------------------------------------
// Chat History & Manual Context Compaction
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_compaction_reduces_history_tokens() {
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
        let compacted = apply_compaction(
            &msgs,
            split,
            "Summary.".into(),
            "2026-01-01T00:01:00Z".into(),
        );
        assert!(compaction_reduces_history(&msgs, &compacted));
        assert_eq!(
            budget_snapshot(&compacted, DEFAULT_BUDGET_TOKENS).budget_tokens,
            80_000
        );
    }
}

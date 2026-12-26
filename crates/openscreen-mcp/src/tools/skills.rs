//! Compile-time embedded OpenScreen skills (`listSkills`, `getSkill`) so any MCP
//! or ACP agent—even one with filesystem access disabled (`fs: false`)—can load
//! every workflow guide and the full WGSL Off-Menu effects cookbook directly over MCP.

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::{require_str, McpCallToolResult, McpCoreContext, McpToolAnnotations, McpToolDefinition};

pub const SKILLS_TOOL_NAMES: &[&str] = &["listSkills", "getSkill"];

struct EmbeddedSkillRef {
    path: &'static str,
    content: &'static str,
}

struct EmbeddedSkill {
    id: &'static str,
    short_alias: &'static str,
    content: &'static str,
    references: &'static [EmbeddedSkillRef],
}

const EFFECTS_REFS: &[EmbeddedSkillRef] = &[EmbeddedSkillRef {
    path: "references/cookbook.md",
    content: include_str!("../../../../plugin/skills/openscreen-effects/references/cookbook.md"),
}];

const EMBEDDED_SKILLS: &[EmbeddedSkill] = &[
    EmbeddedSkill {
        id: "openscreen-demo",
        short_alias: "demo",
        content: include_str!("../../../../plugin/skills/openscreen-demo/SKILL.md"),
        references: &[],
    },
    EmbeddedSkill {
        id: "openscreen-capture",
        short_alias: "capture",
        content: include_str!("../../../../plugin/skills/openscreen-capture/SKILL.md"),
        references: &[],
    },
    EmbeddedSkill {
        id: "openscreen-motion",
        short_alias: "motion",
        content: include_str!("../../../../plugin/skills/openscreen-motion/SKILL.md"),
        references: &[],
    },
    EmbeddedSkill {
        id: "openscreen-effects",
        short_alias: "effects",
        content: include_str!("../../../../plugin/skills/openscreen-effects/SKILL.md"),
        references: EFFECTS_REFS,
    },
    EmbeddedSkill {
        id: "openscreen-sound",
        short_alias: "sound",
        content: include_str!("../../../../plugin/skills/openscreen-sound/SKILL.md"),
        references: &[],
    },
    EmbeddedSkill {
        id: "openscreen-review",
        short_alias: "review",
        content: include_str!("../../../../plugin/skills/openscreen-review/SKILL.md"),
        references: &[],
    },
    EmbeddedSkill {
        id: "openscreen-deliver",
        short_alias: "deliver",
        content: include_str!("../../../../plugin/skills/openscreen-deliver/SKILL.md"),
        references: &[],
    },
    EmbeddedSkill {
        id: "openscreen-avatar",
        short_alias: "avatar",
        content: include_str!("../../../../plugin/skills/openscreen-avatar/SKILL.md"),
        references: &[],
    },
];

pub(super) fn definitions() -> [McpToolDefinition; 2] {
    let read = McpToolAnnotations {
        read_only_hint: true,
        destructive_hint: false,
        open_world_hint: false,
    };
    [
        McpToolDefinition {
            name: "listSkills",
            description: "List all built-in OpenScreen workflow guides and reference cookbooks bundled inside the MCP server (demo, capture, motion, effects + WGSL cookbook, sound, review, deliver, avatar). Call getSkill to read any guide without needing filesystem access.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            annotations: read.clone(),
        },
        McpToolDefinition {
            name: "getSkill",
            description: "Load the full Markdown content of an embedded OpenScreen workflow guide or reference (e.g. `openscreen-effects`, short alias `effects`, or `openscreen-effects/references/cookbook.md`).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Skill ID (e.g. \"openscreen-effects\", \"effects\") or slash-qualified reference path (e.g. \"openscreen-effects/references/cookbook.md\")."
                    },
                    "reference": {
                        "type": "string",
                        "description": "Optional reference path within the skill (e.g. \"references/cookbook.md\")."
                    }
                },
                "required": ["name"]
            }),
            annotations: read,
        },
    ]
}

fn parse_title(markdown: &str, fallback: &str) -> String {
    for line in markdown.lines() {
        if let Some(rest) = line.strip_prefix("# ") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    fallback.to_owned()
}

fn parse_summary(markdown: &str) -> String {
    let mut lines = markdown.lines();
    if lines.next().map(str::trim) != Some("---") {
        return String::new();
    }
    let mut collecting_desc = false;
    let mut desc = String::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if let Some(rest) = line.strip_prefix("description:") {
            collecting_desc = true;
            desc.push_str(rest.trim());
        } else if collecting_desc {
            if line.starts_with(' ') || line.starts_with('\t') {
                if !desc.is_empty() {
                    desc.push(' ');
                }
                desc.push_str(trimmed);
            } else {
                collecting_desc = false;
            }
        }
    }
    desc
}

fn find_skill(raw: &str) -> Option<&'static EmbeddedSkill> {
    let key = raw.trim().to_ascii_lowercase();
    EMBEDDED_SKILLS
        .iter()
        .find(|s| s.id == key || s.short_alias == key)
}

pub(super) fn call(_ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    match name {
        "listSkills" => {
            let skills: Vec<Value> = EMBEDDED_SKILLS
                .iter()
                .map(|s| {
                    let refs: Vec<&str> = s.references.iter().map(|r| r.path).collect();
                    json!({
                        "id": s.id,
                        "title": parse_title(s.content, s.id),
                        "summary": parse_summary(s.content),
                        "references": refs,
                    })
                })
                .collect();
            McpCallToolResult::ok_json(&json!({ "skills": skills }))
        }
        "getSkill" => {
            let raw_name = require_str(args, "name")?.trim();
            let explicit_ref = args
                .get("reference")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let (skill_key, ref_key) = if let Some(r) = explicit_ref {
                (raw_name, Some(r))
            } else if let Some((head, tail)) = raw_name.split_once('/') {
                (head, Some(tail))
            } else {
                (raw_name, None)
            };

            let Some(skill) = find_skill(skill_key) else {
                let valid: Vec<&str> = EMBEDDED_SKILLS.iter().map(|s| s.id).collect();
                bail!(
                    "Unknown skill `{raw_name}`. Available skills: {}.",
                    valid.join(", ")
                );
            };

            if let Some(req_ref) = ref_key {
                let norm = req_ref.trim_start_matches("./").to_ascii_lowercase();
                let found = skill.references.iter().find(|r| {
                    let rp = r.path.to_ascii_lowercase();
                    let basename = rp.rsplit('/').next().unwrap_or(&rp);
                    let stem = basename.strip_suffix(".md").unwrap_or(basename);
                    rp == norm || basename == norm || stem == norm
                });
                let Some(reference) = found else {
                    if skill.references.is_empty() {
                        bail!("Skill `{}` has no references.", skill.id);
                    }
                    let valid: Vec<&str> = skill.references.iter().map(|r| r.path).collect();
                    bail!(
                        "Unknown reference `{req_ref}` for skill `{}`. Available references: {}.",
                        skill.id,
                        valid.join(", ")
                    );
                };
                return McpCallToolResult::ok_json(&json!({
                    "id": format!("{}/{}", skill.id, reference.path),
                    "skillId": skill.id,
                    "reference": reference.path,
                    "content": reference.content,
                }));
            }

            let refs: Vec<&str> = skill.references.iter().map(|r| r.path).collect();
            McpCallToolResult::ok_json(&json!({
                "id": skill.id,
                "title": parse_title(skill.content, skill.id),
                "references": refs,
                "content": skill.content,
            }))
        }
        _ => bail!("Unknown skills MCP tool `{name}`"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::store::{next_unique_id, ProjectStore};

    #[test]
    fn list_and_get_all_embedded_skills_and_cookbook() {
        let dir = std::env::temp_dir().join(format!("os_mcp_skills_{}", next_unique_id("s")));
        let ctx = McpCoreContext::new(ProjectStore::new(&dir), false);

        let listed = call(&ctx, "listSkills", &json!({})).unwrap();
        assert!(!listed.is_error);
        let list_val: Value = serde_json::from_str(&listed.first_text()).unwrap();
        let skills = list_val["skills"].as_array().unwrap();
        assert_eq!(skills.len(), 8);

        for expected in [
            "openscreen-demo",
            "openscreen-capture",
            "openscreen-motion",
            "openscreen-effects",
            "openscreen-sound",
            "openscreen-review",
            "openscreen-deliver",
            "openscreen-avatar",
        ] {
            assert!(
                skills.iter().any(|s| s["id"] == expected),
                "missing skill {expected}"
            );
            let got = call(&ctx, "getSkill", &json!({ "name": expected })).unwrap();
            assert!(!got.is_error);
            let val: Value = serde_json::from_str(&got.first_text()).unwrap();
            assert_eq!(val["id"], expected);
            assert!(val["content"].as_str().unwrap().len() > 500);
        }

        // Short alias & reference resolution both work.
        let alias = call(&ctx, "getSkill", &json!({ "name": "effects" })).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&alias.first_text()).unwrap()["id"],
            "openscreen-effects"
        );

        let cb1 = call(
            &ctx,
            "getSkill",
            &json!({ "name": "openscreen-effects", "reference": "references/cookbook.md" }),
        )
        .unwrap();
        let cb1_val: Value = serde_json::from_str(&cb1.first_text()).unwrap();
        assert_eq!(cb1_val["id"], "openscreen-effects/references/cookbook.md");
        assert!(cb1_val["content"].as_str().unwrap().contains("fn effect("));

        let cb2 = call(
            &ctx,
            "getSkill",
            &json!({ "name": "openscreen-effects/references/cookbook.md" }),
        )
        .unwrap();
        assert_eq!(cb1.first_text(), cb2.first_text());
    }
}

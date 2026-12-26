//! Pure document-level Off-Menu WGSL shader effect operations (`checkShaderEffect`,
//! `getEffect`, `addEffect`, `setEffect`, `setEffectDefinition`), summaries, and cleanup.
//!
//! Shared cleanly by `openscreen-mcp` and `openscreen-app` with zero LLM loop coupling.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::document::{
    validate_document, AxcutDocument, AxcutShaderEffect, AxcutShaderEffectRange, RegionOrigin,
    ShaderCostTier, ShaderEffectCost, ShaderEffectImage, ShaderEffectKeyframe, ShaderEffectParam,
    ShaderEffectTarget, ShaderEffectValue,
};
use crate::scene::{ShaderParamDecl, ShaderParamType};
use crate::store::next_unique_id;
use crate::timeline::{pills, SpanBounds};

/// Optional compositor-backed WGSL compiler + cost estimator injected by `openscreen-app` /
/// `openscreen-mcp` (`openscreen_compositor::shader_fx::check_for_agent`).
pub type ShaderEffectChecker<'a> =
    dyn Fn(&str, &[ShaderParamDecl], bool) -> std::result::Result<ShaderEffectCost, String> + 'a;

/// Structured verdict returned by WGSL shader validation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderCheckVerdict {
    pub ok: bool,
    pub validated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<ShaderEffectCost>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Pure result returned by document-level shader effect operations.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderEffectOpResult {
    pub ok: bool,
    pub mutated: bool,
    pub result_json: String,
    pub document: Option<AxcutDocument>,
}

/// Remove shader effect definitions that no longer have any placed ranges in `doc`.
pub fn prune_unused_shader_effects(doc: &mut AxcutDocument) {
    let used: HashSet<String> = doc
        .shader_effect_ranges
        .iter()
        .flatten()
        .map(|r| r.effect_id.clone())
        .collect();
    if let Some(effects) = &mut doc.shader_effects {
        effects.retain(|e| used.contains(&e.id));
    }
}

/// Canonical `(effects, effectDefinitions)` JSON summaries shared across MCP document views
/// (`getCurrentDocument` and `getProjectSummary`).
pub fn shader_effect_summary_json(doc: &AxcutDocument) -> (Value, Value) {
    let ranges = doc.shader_effect_ranges.as_deref().unwrap_or(&[]);
    let definitions = doc.shader_effects.as_deref().unwrap_or(&[]);
    let by_id: HashMap<&str, &AxcutShaderEffect> =
        definitions.iter().map(|e| (e.id.as_str(), e)).collect();

    let effects: Vec<Value> = pills::region_pills(ranges)
        .into_iter()
        .map(|pill| {
            let r = &pill.member;
            let mut obj = json!({
                "id": r.id,
                "effectId": r.effect_id,
                "name": by_id.get(r.effect_id.as_str()).map(|e| e.name.as_str()),
                "startSec": (pill.start * 1000.0).round() / 1000.0,
                "endSec": (pill.end * 1000.0).round() / 1000.0,
                "target": r.target,
                "values": r.values,
            });
            if let Some(anim) = &r.animate {
                if !anim.is_empty() {
                    obj["animate"] = json!(anim);
                }
            }
            obj
        })
        .collect();

    let effect_definitions: Vec<Value> = definitions
        .iter()
        .map(|e| {
            let matching: Vec<AxcutShaderEffectRange> = ranges
                .iter()
                .filter(|r| r.effect_id == e.id)
                .cloned()
                .collect();
            let region_count = pills::region_pills(&matching).len();
            let mut obj = json!({
                "effectId": e.id,
                "name": e.name,
                "description": e.description,
                "contract": e.contract,
                "lines": e.code.lines().count().max(1),
                "regions": region_count,
                "cost": e.cost,
                "params": e.params,
            });
            if let Some(img) = &e.image {
                obj["image"] = json!({ "width": img.width, "height": img.height });
            }
            obj
        })
        .collect();

    (Value::Array(effects), Value::Array(effect_definitions))
}

fn shader_param_decls(params: &[ShaderEffectParam]) -> Vec<ShaderParamDecl> {
    params
        .iter()
        .map(|p| ShaderParamDecl {
            name: p.name().to_owned(),
            ty: match p {
                ShaderEffectParam::Number { .. } => ShaderParamType::Number,
                ShaderEffectParam::Toggle { .. } => ShaderParamType::Toggle,
                ShaderEffectParam::Color { .. } => ShaderParamType::Color,
                ShaderEffectParam::Point { .. } => ShaderParamType::Point,
            },
        })
        .collect()
}

fn shader_cost_advice(tier: ShaderCostTier, span_sec: f64) -> Option<String> {
    let (limit, lighter) = match tier {
        ShaderCostTier::Light => return None,
        ShaderCostTier::Medium => (60.0, "light"),
        ShaderCostTier::Heavy => (10.0, "medium or light"),
        ShaderCostTier::VeryHeavy => (3.0, "heavy or lighter"),
    };
    if span_sec <= limit {
        return None;
    }
    let tier_str = match tier {
        ShaderCostTier::Light => "light",
        ShaderCostTier::Medium => "medium",
        ShaderCostTier::Heavy => "heavy",
        ShaderCostTier::VeryHeavy => "very-heavy",
    };
    Some(format!(
        "{tier_str} over {span_sec:.1} s: this tier is meant for at most {limit:.0} s; for a region this long, aim {lighter}. It is a recommendation, not a limit."
    ))
}

fn effect_cost_report(cost: Option<&ShaderEffectCost>, span_sec: f64) -> Value {
    match cost {
        Some(c) => {
            let mut obj = json!({
                "tier": c.tier,
                "frameReads": c.frame_reads,
            });
            if let Some(advice) = shader_cost_advice(c.tier, span_sec) {
                obj["advice"] = json!(advice);
            }
            obj
        }
        None => Value::Null,
    }
}

fn is_valid_hex_color(hex: &str) -> bool {
    let Some(body) = hex.strip_prefix('#') else {
        return false;
    };
    (body.len() == 6 || body.len() == 8) && body.chars().all(|c| c.is_ascii_hexdigit())
}

fn resolve_shader_value_clamped(
    param: &ShaderEffectParam,
    value: &ShaderEffectValue,
) -> Option<ShaderEffectValue> {
    match (param, value) {
        (ShaderEffectParam::Number { min, max, .. }, ShaderEffectValue::Number(v))
            if v.is_finite() =>
        {
            Some(ShaderEffectValue::Number(v.clamp(*min, *max)))
        }
        (ShaderEffectParam::Toggle { .. }, ShaderEffectValue::Toggle(b)) => {
            Some(ShaderEffectValue::Toggle(*b))
        }
        (ShaderEffectParam::Color { .. }, ShaderEffectValue::Color(hex))
            if is_valid_hex_color(hex) =>
        {
            Some(ShaderEffectValue::Color(hex.clone()))
        }
        (ShaderEffectParam::Point { .. }, ShaderEffectValue::Point(pt))
            if pt.x.is_finite() && pt.y.is_finite() =>
        {
            Some(ShaderEffectValue::Point(crate::document::Point2D {
                x: pt.x.clamp(0.0, 1.0),
                y: pt.y.clamp(0.0, 1.0),
            }))
        }
        _ => None,
    }
}

fn stored_shader_values(
    params: &[ShaderEffectParam],
    incoming: &HashMap<String, ShaderEffectValue>,
) -> HashMap<String, ShaderEffectValue> {
    let mut stored = HashMap::new();
    for p in params {
        if let Some(raw) = incoming.get(p.name()) {
            if let Some(clamped) = resolve_shader_value_clamped(p, raw) {
                let is_default = match (p, &clamped) {
                    (ShaderEffectParam::Number { default, .. }, ShaderEffectValue::Number(v)) => {
                        (*v - *default).abs() <= 1e-9
                    }
                    (ShaderEffectParam::Toggle { default, .. }, ShaderEffectValue::Toggle(b)) => {
                        b == default
                    }
                    (ShaderEffectParam::Color { default, .. }, ShaderEffectValue::Color(s)) => {
                        s.eq_ignore_ascii_case(default)
                    }
                    (ShaderEffectParam::Point { default, .. }, ShaderEffectValue::Point(pt)) => {
                        (pt.x - default.x).abs() <= 1e-9 && (pt.y - default.y).abs() <= 1e-9
                    }
                    _ => false,
                };
                if !is_default {
                    stored.insert(p.name().to_owned(), clamped);
                }
            }
        }
    }
    stored
}

fn stored_shader_animate(
    params: &[ShaderEffectParam],
    incoming: &HashMap<String, Vec<ShaderEffectKeyframe>>,
) -> std::result::Result<Option<HashMap<String, Vec<ShaderEffectKeyframe>>>, String> {
    let mut out = HashMap::new();
    for (name, track) in incoming {
        let Some(param) = params.iter().find(|p| p.name() == name) else {
            let declared = if params.is_empty() {
                "none".to_string()
            } else {
                params
                    .iter()
                    .map(ShaderEffectParam::name)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            return Err(format!(
                "animate: \"{name}\" is not a parameter of this effect. Declared: {declared}."
            ));
        };
        if track.is_empty() {
            continue;
        }
        let mut cleaned = Vec::with_capacity(track.len());
        for (idx, kf) in track.iter().enumerate() {
            if !kf.at_sec.is_finite() || kf.at_sec < 0.0 {
                return Err(format!(
                    "animate.{name}[{idx}]: atSec must be finite and >= 0."
                ));
            }
            let Some(val) = resolve_shader_value_clamped(param, &kf.value) else {
                return Err(format!(
                    "animate.{name}[{idx}]: value type does not match parameter \"{name}\"."
                ));
            };
            cleaned.push(ShaderEffectKeyframe {
                at_sec: kf.at_sec,
                value: val,
                ease: kf.ease.clone(),
            });
        }
        cleaned.sort_by(|a, b| a.at_sec.total_cmp(&b.at_sec));
        out.insert(name.clone(), cleaned);
    }
    Ok((!out.is_empty()).then_some(out))
}

fn effect_blocked_msg(
    ranges: &[AxcutShaderEffectRange],
    start_ms: f64,
    end_ms: f64,
    except: &HashSet<String>,
) -> Option<String> {
    let others: Vec<AxcutShaderEffectRange> = ranges
        .iter()
        .filter(|r| !except.contains(&r.id))
        .cloned()
        .collect();
    let wall = pills::region_pills(&others)
        .into_iter()
        .find(|p| p.start * 1000.0 < end_ms - 0.5 && p.end * 1000.0 > start_ms + 0.5)?;
    Some(format!(
        "{:.2} – {:.2} s would run into effect {} at {:.2} – {:.2} s, and one effect runs at a time. To combine two looks, write them in one shader (setEffectDefinition); otherwise pick a span clear of it.",
        start_ms / 1000.0,
        end_ms / 1000.0,
        wall.ids
            .first()
            .map(String::as_str)
            .unwrap_or(&wall.member.id),
        wall.start,
        wall.end
    ))
}

fn validate_wgsl_basic(code: &str) -> std::result::Result<(), String> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return Err("WGSL shader `code` cannot be empty".to_string());
    }
    if trimmed.len() > 65_536 {
        return Err("WGSL shader `code` exceeds 65536 bytes".to_string());
    }
    if !trimmed.contains("fn effect") {
        return Err("WGSL shader must define `fn effect(uv: vec2<f32>) -> vec4<f32>`".to_string());
    }
    Ok(())
}

fn err_op(msg: impl Into<String>) -> ShaderEffectOpResult {
    ShaderEffectOpResult {
        ok: false,
        mutated: false,
        result_json: json!({ "error": msg.into() }).to_string(),
        document: None,
    }
}

/// Validate a WGSL shader effect against the basic contract and optional native GPU checker.
pub fn check_shader_effect(
    code: &str,
    params: &[ShaderEffectParam],
    has_image: bool,
    shader_checker: Option<&ShaderEffectChecker<'_>>,
) -> std::result::Result<ShaderCheckVerdict, String> {
    validate_wgsl_basic(code)?;
    let decls = shader_param_decls(params);
    match shader_checker {
        Some(checker) => match checker(code, &decls, has_image) {
            Ok(cost) => Ok(ShaderCheckVerdict {
                ok: true,
                validated: true,
                cost: Some(cost),
                message: None,
            }),
            Err(err) => Err(format!("The effect does not compile:\n{err}")),
        },
        None => Ok(ShaderCheckVerdict {
            ok: true,
            validated: false,
            cost: None,
            message: Some(
                "Basic WGSL contract passed (no GPU compiler attached in this context)."
                    .to_string(),
            ),
        }),
    }
}

/// Execute `checkShaderEffect` from JSON arguments.
pub fn check_shader_effect_json(
    args: &Value,
    shader_checker: Option<&ShaderEffectChecker<'_>>,
) -> ShaderEffectOpResult {
    let Some(code) = args.get("code").and_then(Value::as_str) else {
        return err_op("missing `code` for checkShaderEffect");
    };
    let params: Vec<ShaderEffectParam> = match args.get("params") {
        Some(v) => match serde_json::from_value(v.clone()) {
            Ok(p) => p,
            Err(err) => return err_op(format!("invalid `params`: {err}")),
        },
        None => Vec::new(),
    };
    let has_image = args.get("image").and_then(Value::as_bool).unwrap_or(false);
    match check_shader_effect(code, &params, has_image, shader_checker) {
        Ok(verdict) => {
            let payload = match verdict.cost {
                Some(cost) => json!({
                    "ok": true,
                    "validated": verdict.validated,
                    "tier": cost.tier,
                    "frameReads": cost.frame_reads,
                }),
                None => json!({
                    "ok": true,
                    "validated": verdict.validated,
                    "message": verdict.message.unwrap_or_default(),
                }),
            };
            ShaderEffectOpResult {
                ok: true,
                mutated: false,
                result_json: payload.to_string(),
                document: None,
            }
        }
        Err(msg) => err_op(msg),
    }
}

/// Execute `getEffect` from JSON arguments against `doc`.
pub fn get_shader_effect_json(doc: &AxcutDocument, args: &Value) -> ShaderEffectOpResult {
    let Some(effect_id) = args.get("effectId").and_then(Value::as_str) else {
        return err_op("missing `effectId` for getEffect");
    };
    let Some(effect) = doc
        .shader_effects
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|e| e.id == effect_id)
    else {
        return err_op(format!("Unknown effect: {effect_id}."));
    };
    let matching: Vec<AxcutShaderEffectRange> = doc
        .shader_effect_ranges
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|r| r.effect_id == effect.id)
        .cloned()
        .collect();
    let regions: Vec<Value> = pills::region_pills(&matching)
        .into_iter()
        .map(|p| {
            let mut obj = json!({
                "id": p.member.id,
                "startSec": (p.start * 1000.0).round() / 1000.0,
                "endSec": (p.end * 1000.0).round() / 1000.0,
                "target": p.member.target,
                "values": p.member.values,
            });
            if let Some(anim) = &p.member.animate {
                if !anim.is_empty() {
                    obj["animate"] = json!(anim);
                }
            }
            obj
        })
        .collect();
    let mut payload = serde_json::to_value(effect).unwrap_or_else(|_| json!({}));
    payload["regions"] = Value::Array(regions);
    ShaderEffectOpResult {
        ok: true,
        mutated: false,
        result_json: payload.to_string(),
        document: None,
    }
}

/// Execute any pure shader-effect operation (`checkShaderEffect`, `getEffect`,
/// `addEffect`, `setEffect`, `setEffectDefinition`) against `doc`.
pub fn apply_shader_effect_op(
    doc: &AxcutDocument,
    op: &str,
    args: &Value,
    shader_checker: Option<&ShaderEffectChecker<'_>>,
) -> ShaderEffectOpResult {
    match op {
        "checkShaderEffect" => check_shader_effect_json(args, shader_checker),
        "getEffect" => get_shader_effect_json(doc, args),
        "addEffect" => apply_add_effect(doc, args, shader_checker),
        "setEffect" => apply_set_effect(doc, args),
        "setEffectDefinition" => apply_set_effect_definition(doc, args, shader_checker),
        other => err_op(format!("unknown shader effect operation `{other}`")),
    }
}

fn apply_add_effect(
    doc: &AxcutDocument,
    args: &Value,
    shader_checker: Option<&ShaderEffectChecker<'_>>,
) -> ShaderEffectOpResult {
    let (Some(raw_s), Some(raw_e)) = (
        args.get("startSec").and_then(Value::as_f64),
        args.get("endSec").and_then(Value::as_f64),
    ) else {
        return err_op("missing startSec/endSec for addEffect");
    };
    if !raw_s.is_finite() || !raw_e.is_finite() || raw_s < 0.0 || raw_e < 0.0 {
        return err_op(format!("invalid effect span [{raw_s}, {raw_e}]"));
    }
    let start_sec = raw_s.min(raw_e);
    let end_sec = raw_s.max(raw_e);
    if end_sec <= start_sec {
        return err_op(format!("invalid effect span [{start_sec}, {end_sec}]"));
    }
    let effect_id_arg = args.get("effectId").and_then(Value::as_str);
    let effect_obj_arg = args.get("effect");
    if effect_id_arg.is_some() == effect_obj_arg.is_some() {
        return err_op("Pass either `effect` to write a new effect, or `effectId` to reuse one of this project's (getCurrentDocument lists them under effectDefinitions), not both.");
    }
    let created = effect_obj_arg.is_some();
    let mut validated = false;
    let definition: AxcutShaderEffect = if let Some(eff_val) = effect_obj_arg {
        let Some(obj) = eff_val.as_object() else {
            return err_op("`effect` must be an object");
        };
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let Some(name) = name else {
            return err_op("`effect.name` must be non-empty");
        };
        let description = obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let Some(code) = obj.get("code").and_then(Value::as_str) else {
            return err_op("`effect.code` is required");
        };
        if let Err(e) = validate_wgsl_basic(code) {
            return err_op(e);
        }
        let params: Vec<ShaderEffectParam> = match obj.get("params") {
            Some(v) => match serde_json::from_value(v.clone()) {
                Ok(p) => p,
                Err(err) => return err_op(format!("invalid `effect.params`: {err}")),
            },
            None => Vec::new(),
        };
        let image: Option<ShaderEffectImage> = match obj.get("image") {
            Some(Value::String(path)) if !path.trim().is_empty() => Some(ShaderEffectImage {
                path: path.clone(),
                width: 1,
                height: 1,
            }),
            Some(Value::Object(_)) => {
                match serde_json::from_value::<ShaderEffectImage>(
                    obj.get("image").cloned().unwrap_or(Value::Null),
                ) {
                    Ok(img) => Some(img),
                    Err(err) => return err_op(format!("invalid `effect.image`: {err}")),
                }
            }
            _ => None,
        };
        let cost = if let Some(checker) = shader_checker {
            let decls = shader_param_decls(&params);
            match checker(code, &decls, image.is_some()) {
                Ok(c) => {
                    validated = true;
                    Some(c)
                }
                Err(err) => return err_op(format!("The effect does not compile:\n{err}")),
            }
        } else {
            None
        };
        AxcutShaderEffect {
            id: next_unique_id("fx"),
            name,
            description,
            contract: 1,
            code: code.to_owned(),
            params,
            image,
            origin: RegionOrigin::Agent,
            cost,
        }
    } else {
        let eid = effect_id_arg.unwrap_or("");
        let Some(existing) = doc
            .shader_effects
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .find(|e| e.id == eid)
        else {
            return err_op(format!("Unknown effect: {eid}."));
        };
        existing.clone()
    };

    let start_ms = (start_sec * 1000.0).round();
    let end_ms = (end_sec * 1000.0).round();
    let empty_set = HashSet::new();
    if let Some(msg) = effect_blocked_msg(
        doc.shader_effect_ranges.as_deref().unwrap_or(&[]),
        start_ms,
        end_ms,
        &empty_set,
    ) {
        return err_op(format!("The effect was NOT placed: {msg}"));
    }
    let incoming_values: HashMap<String, ShaderEffectValue> = match args.get("values") {
        Some(v) => match serde_json::from_value(v.clone()) {
            Ok(m) => m,
            Err(err) => return err_op(format!("invalid `values`: {err}")),
        },
        None => HashMap::new(),
    };
    let incoming_animate: HashMap<String, Vec<ShaderEffectKeyframe>> = match args.get("animate") {
        Some(v) => match serde_json::from_value(v.clone()) {
            Ok(m) => m,
            Err(err) => return err_op(format!("invalid `animate`: {err}")),
        },
        None => HashMap::new(),
    };
    let animate = match stored_shader_animate(&definition.params, &incoming_animate) {
        Ok(a) => a,
        Err(e) => return err_op(format!("The effect was NOT placed: {e}")),
    };
    let target: ShaderEffectTarget = match args.get("target") {
        Some(v) => match serde_json::from_value(v.clone()) {
            Ok(t) => t,
            Err(err) => return err_op(format!("invalid `target`: {err}")),
        },
        None => ShaderEffectTarget::Image,
    };

    let base_range = AxcutShaderEffectRange {
        id: next_unique_id("fxr"),
        start_ms,
        end_ms,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        effect_id: definition.id.clone(),
        values: stored_shader_values(&definition.params, &incoming_values),
        animate,
        target,
    };
    let parts = pills::region_fragments(
        &doc.timeline.clips,
        &base_range,
        SpanBounds {
            start: start_sec,
            end: end_sec,
        },
    );
    if !doc.timeline.clips.is_empty() && parts.is_empty() {
        let timeline_end = doc
            .timeline
            .clips
            .iter()
            .map(|c| c.timeline_end_sec)
            .fold(0.0_f64, f64::max);
        return err_op(format!(
            "The span {start_sec:.1}–{end_sec:.1} s covers no clip, so no effect was placed (it could never play). The timeline runs 0.0–{timeline_end:.1} s."
        ));
    }
    let mut next = doc.clone();
    if created {
        next.shader_effects
            .get_or_insert_with(Vec::new)
            .push(definition.clone());
    }
    let (region_id, land_s, land_e) = if parts.is_empty() {
        let rid = base_range.id.clone();
        next.shader_effect_ranges
            .get_or_insert_with(Vec::new)
            .push(base_range);
        (rid, start_sec, end_sec)
    } else {
        let rid = parts[0].id.clone();
        let ls = parts
            .iter()
            .map(|p| p.start_ms / 1000.0)
            .fold(f64::INFINITY, f64::min);
        let le = parts
            .iter()
            .map(|p| p.end_ms / 1000.0)
            .fold(0.0_f64, f64::max);
        next.shader_effect_ranges
            .get_or_insert_with(Vec::new)
            .extend(parts);
        (rid, ls, le)
    };
    if let Err(err) = validate_document(&next) {
        return err_op(format!("document validation failed: {err}"));
    }
    let mut payload = json!({
        "ok": true,
        "effectRegionId": region_id,
        "effectId": definition.id,
        "startSec": (land_s * 1000.0).round() / 1000.0,
        "endSec": (land_e * 1000.0).round() / 1000.0,
        "cost": effect_cost_report(definition.cost.as_ref(), (land_e - land_s).max(0.0)),
    });
    if created {
        payload["validated"] = json!(validated);
    }
    ShaderEffectOpResult {
        ok: true,
        mutated: true,
        result_json: payload.to_string(),
        document: Some(next),
    }
}

fn apply_set_effect(doc: &AxcutDocument, args: &Value) -> ShaderEffectOpResult {
    let Some(region_id) = args.get("effectRegionId").and_then(Value::as_str) else {
        return err_op("missing `effectRegionId` for setEffect");
    };
    let prev = doc.shader_effect_ranges.as_deref().unwrap_or(&[]);
    let Some(pill) = pills::region_pills(prev)
        .into_iter()
        .find(|p| p.ids.iter().any(|id| id == region_id))
    else {
        return err_op(format!("Unknown effect region: {region_id}"));
    };
    let Some(definition) = doc
        .shader_effects
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|e| e.id == pill.member.effect_id)
    else {
        return err_op(format!(
            "Effect {} is missing from the project.",
            pill.member.effect_id
        ));
    };
    let pill_ids: HashSet<String> = pill.ids.iter().cloned().collect();
    let start_sec = args
        .get("startSec")
        .and_then(Value::as_f64)
        .unwrap_or(pill.start);
    let end_sec = args
        .get("endSec")
        .and_then(Value::as_f64)
        .unwrap_or(pill.end);
    if !start_sec.is_finite() || !end_sec.is_finite() || start_sec < 0.0 || end_sec <= start_sec {
        return err_op(format!("invalid effect span [{start_sec}, {end_sec}]"));
    }
    let start_ms = (start_sec * 1000.0).round();
    let end_ms = (end_sec * 1000.0).round();
    if let Some(msg) = effect_blocked_msg(prev, start_ms, end_ms, &pill_ids) {
        return err_op(format!("The effect was NOT changed: {msg}"));
    }
    let mut merged_values = pill.member.values.clone();
    if let Some(v) = args.get("values") {
        let patch: HashMap<String, ShaderEffectValue> = match serde_json::from_value(v.clone()) {
            Ok(m) => m,
            Err(err) => return err_op(format!("invalid `values`: {err}")),
        };
        for (k, val) in patch {
            merged_values.insert(k, val);
        }
    }
    let stored_values = stored_shader_values(&definition.params, &merged_values);

    let new_animate = if let Some(v) = args.get("animate") {
        let patch: HashMap<String, Vec<ShaderEffectKeyframe>> =
            match serde_json::from_value(v.clone()) {
                Ok(m) => m,
                Err(err) => return err_op(format!("invalid `animate`: {err}")),
            };
        let mut merged = pill.member.animate.clone().unwrap_or_default();
        for (k, track) in patch {
            if track.is_empty() {
                merged.remove(&k);
            } else {
                merged.insert(k, track);
            }
        }
        match stored_shader_animate(&definition.params, &merged) {
            Ok(a) => a,
            Err(e) => return err_op(format!("The effect was NOT changed: {e}")),
        }
    } else {
        pill.member.animate.clone()
    };
    let new_target = match args.get("target") {
        Some(v) => match serde_json::from_value::<ShaderEffectTarget>(v.clone()) {
            Ok(t) => t,
            Err(err) => return err_op(format!("invalid `target`: {err}")),
        },
        None => pill.member.target,
    };

    let mut next = doc.clone();
    let moved = args.get("startSec").is_some() || args.get("endSec").is_some();
    let (out_region_id, land_s, land_e) = if moved {
        let mut template = pill.member.clone();
        template.start_ms = start_ms;
        template.end_ms = end_ms;
        template.values = stored_values;
        template.animate = new_animate;
        template.target = new_target;
        let parts = pills::region_fragments(
            &next.timeline.clips,
            &template,
            SpanBounds {
                start: start_sec,
                end: end_sec,
            },
        );
        if !next.timeline.clips.is_empty() && parts.is_empty() {
            return err_op(format!(
                "The span {start_sec:.1}–{end_sec:.1} s covers no playable clip."
            ));
        }
        let ranges = next.shader_effect_ranges.get_or_insert_with(Vec::new);
        ranges.retain(|r| !pill_ids.contains(&r.id));
        if parts.is_empty() {
            let rid = template.id.clone();
            ranges.push(template);
            (rid, start_sec, end_sec)
        } else {
            let rid = parts[0].id.clone();
            let ls = parts
                .iter()
                .map(|p| p.start_ms / 1000.0)
                .fold(f64::INFINITY, f64::min);
            let le = parts
                .iter()
                .map(|p| p.end_ms / 1000.0)
                .fold(0.0_f64, f64::max);
            ranges.extend(parts);
            (rid, ls, le)
        }
    } else {
        let ranges = next.shader_effect_ranges.get_or_insert_with(Vec::new);
        for r in ranges.iter_mut().filter(|r| pill_ids.contains(&r.id)) {
            r.values.clone_from(&stored_values);
            r.animate.clone_from(&new_animate);
            r.target = new_target;
        }
        (region_id.to_owned(), pill.start, pill.end)
    };
    if let Err(err) = validate_document(&next) {
        return err_op(format!("document validation failed: {err}"));
    }
    ShaderEffectOpResult {
        ok: true,
        mutated: true,
        result_json: json!({
            "ok": true,
            "effectRegionId": out_region_id,
            "effectId": definition.id,
            "startSec": (land_s * 1000.0).round() / 1000.0,
            "endSec": (land_e * 1000.0).round() / 1000.0,
            "cost": effect_cost_report(definition.cost.as_ref(), (land_e - land_s).max(0.0)),
        })
        .to_string(),
        document: Some(next),
    }
}

fn apply_set_effect_definition(
    doc: &AxcutDocument,
    args: &Value,
    shader_checker: Option<&ShaderEffectChecker<'_>>,
) -> ShaderEffectOpResult {
    let Some(effect_id) = args.get("effectId").and_then(Value::as_str) else {
        return err_op("missing `effectId` for setEffectDefinition");
    };
    let Some(existing) = doc
        .shader_effects
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|e| e.id == effect_id)
        .cloned()
    else {
        return err_op(format!("Unknown effect: {effect_id}."));
    };
    let mut candidate = existing.clone();
    if let Some(n) = args.get("name").and_then(Value::as_str) {
        let t = n.trim();
        if t.is_empty() {
            return err_op("`name` cannot be empty");
        }
        candidate.name = t.to_owned();
    }
    if let Some(d) = args.get("description").and_then(Value::as_str) {
        candidate.description = d.to_owned();
    }
    let code_changed = args.get("code").is_some();
    if let Some(c) = args.get("code").and_then(Value::as_str) {
        if let Err(e) = validate_wgsl_basic(c) {
            return err_op(e);
        }
        candidate.code = c.to_owned();
    }
    let params_changed = args.get("params").is_some();
    if let Some(p) = args.get("params") {
        candidate.params = match serde_json::from_value(p.clone()) {
            Ok(v) => v,
            Err(err) => return err_op(format!("invalid `params`: {err}")),
        };
    }
    let image_changed = args.get("image").is_some();
    if let Some(img_val) = args.get("image") {
        candidate.image = match img_val {
            Value::Null => None,
            Value::String(path) if !path.trim().is_empty() => Some(ShaderEffectImage {
                path: path.clone(),
                width: 1,
                height: 1,
            }),
            Value::Object(_) => match serde_json::from_value(img_val.clone()) {
                Ok(img) => Some(img),
                Err(err) => return err_op(format!("invalid `image`: {err}")),
            },
            _ => return err_op("invalid `image` value"),
        };
    }
    let recompile = code_changed || params_changed || image_changed;
    let mut validated = false;
    if recompile {
        candidate.cost = None;
        if let Some(checker) = shader_checker {
            let decls = shader_param_decls(&candidate.params);
            match checker(&candidate.code, &decls, candidate.image.is_some()) {
                Ok(cost) => {
                    validated = true;
                    candidate.cost = Some(cost);
                }
                Err(err) => return err_op(format!("The effect does not compile:\n{err}")),
            }
        }
    }
    let mut next = doc.clone();
    if let Some(effects) = &mut next.shader_effects {
        for e in effects.iter_mut() {
            if e.id == effect_id {
                *e = candidate.clone();
            }
        }
    }
    for r in next
        .shader_effect_ranges
        .iter_mut()
        .flatten()
        .filter(|r| r.effect_id == effect_id)
    {
        r.values = stored_shader_values(&candidate.params, &r.values);
        if let Some(anim) = r.animate.take() {
            let kept: HashMap<String, Vec<ShaderEffectKeyframe>> = anim
                .into_iter()
                .filter(|(k, _)| {
                    let old_ty = existing
                        .params
                        .iter()
                        .find(|p| p.name() == k)
                        .map(std::mem::discriminant);
                    let new_ty = candidate
                        .params
                        .iter()
                        .find(|p| p.name() == k)
                        .map(std::mem::discriminant);
                    old_ty.is_some() && old_ty == new_ty
                })
                .collect();
            r.animate = stored_shader_animate(&candidate.params, &kept)
                .ok()
                .flatten();
        }
    }
    if let Err(err) = validate_document(&next) {
        return err_op(format!("document validation failed: {err}"));
    }
    let matching: Vec<AxcutShaderEffectRange> = next
        .shader_effect_ranges
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|r| r.effect_id == effect_id)
        .cloned()
        .collect();
    let region_count = pills::region_pills(&matching).len();
    let mut payload = json!({
        "ok": true,
        "effectId": effect_id,
        "regions": region_count,
    });
    if recompile {
        payload["validated"] = json!(validated);
    }
    if let Some(cost) = &candidate.cost {
        payload["cost"] = json!(cost);
    }
    ShaderEffectOpResult {
        ok: true,
        mutated: true,
        result_json: payload.to_string(),
        document: Some(next),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{create_empty_document, AssetKind, AxcutAsset, AxcutClip};
    use crate::scene::{build_scene_description, SceneOutput};

    fn sample_doc() -> AxcutDocument {
        let mut doc = create_empty_document("fx_proj", "FX Demo", "2026-01-01T00:00:00Z");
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
            sound: None,
        });
        doc
    }

    #[test]
    fn offmenu_shader_effect_ops_end_to_end_and_scene_compilation() {
        let doc = sample_doc();
        let add = apply_shader_effect_op(
            &doc,
            "addEffect",
            &json!({
                "startSec": 1.0,
                "endSec": 5.0,
                "effect": {
                    "name": "Neon Invert",
                    "description": "Invert colors with strength control",
                    "code": "fn effect(uv: vec2<f32>) -> vec4<f32> { let c = frame(uv); return vec4<f32>(mix(c.rgb, 1.0 - c.rgb, params.strength), c.a); }",
                    "params": [{ "type": "number", "name": "strength", "label": "Strength", "default": 1.0, "min": 0.0, "max": 1.0 }]
                },
                "values": { "strength": 0.8 },
                "target": "image"
            }),
            None,
        );
        assert!(add.ok, "addEffect failed: {}", add.result_json);
        let add_val: Value = serde_json::from_str(&add.result_json).unwrap();
        let effect_id = add_val["effectId"].as_str().unwrap().to_owned();
        let region_id = add_val["effectRegionId"].as_str().unwrap().to_owned();
        let doc = add.document.unwrap();

        // Overlapping placement must be refused.
        let overlap = apply_shader_effect_op(
            &doc,
            "addEffect",
            &json!({ "startSec": 3.0, "endSec": 7.0, "effectId": effect_id }),
            None,
        );
        assert!(!overlap.ok);
        assert!(overlap.result_json.contains("one effect runs at a time"));

        // `getEffect` returns code + regions, and `build_scene_description` populates `Scene.shader_effects`.
        let got = get_shader_effect_json(&doc, &json!({ "effectId": effect_id }));
        assert!(got.ok);
        assert!(got.result_json.contains("Neon Invert"));

        let tuned = apply_shader_effect_op(
            &doc,
            "setEffect",
            &json!({
                "effectRegionId": region_id,
                "values": { "strength": 0.6 },
                "target": "both"
            }),
            None,
        );
        assert!(tuned.ok, "setEffect failed: {}", tuned.result_json);
        let doc = tuned.document.unwrap();

        let scene = build_scene_description(
            &doc,
            SceneOutput {
                width: 1280,
                height: 720,
                fps: Some(30.0),
            },
        );
        assert_eq!(scene.shader_effects.len(), 1);
        assert_eq!(
            scene.shader_effects[0].target,
            crate::scene::ShaderEffectTarget::Both
        );
        assert_eq!(
            scene.shader_effects[0].values.get("strength"),
            Some(&crate::scene::ShaderParamValue::Scalar(0.6))
        );

        let updated_def = apply_shader_effect_op(
            &doc,
            "setEffectDefinition",
            &json!({ "effectId": effect_id, "name": "Cyber Invert" }),
            None,
        );
        assert!(updated_def.ok);
        let mut doc = updated_def.document.unwrap();
        assert_eq!(
            doc.shader_effects.as_ref().unwrap()[0].name,
            "Cyber Invert"
        );

        // Removing the range and pruning drops the unused definition.
        assert!(pills::remove_region_pill(
            doc.shader_effect_ranges.as_mut().unwrap(),
            &region_id
        ));
        prune_unused_shader_effects(&mut doc);
        assert!(doc.shader_effect_ranges.as_deref().unwrap_or(&[]).is_empty());
        assert!(doc.shader_effects.as_deref().unwrap_or(&[]).is_empty());
    }

    #[test]
    fn check_shader_effect_json_runs_checker_and_reports_compile_errors() {
        let ok_checker = |_code: &str, _params: &[ShaderParamDecl], _img: bool| {
            Ok(ShaderEffectCost {
                tier: ShaderCostTier::Light,
                frame_reads: 1.0,
            })
        };
        let checker_ref: &ShaderEffectChecker<'_> = &ok_checker;
        let res = check_shader_effect_json(
            &json!({ "code": "fn effect(uv: vec2<f32>) -> vec4<f32> { return frame(uv); }" }),
            Some(checker_ref),
        );
        assert!(res.ok);
        let val: Value = serde_json::from_str(&res.result_json).unwrap();
        assert_eq!(val["validated"], true);
        assert_eq!(val["frameReads"], 1.0);

        let bad_checker = |_code: &str, _params: &[ShaderParamDecl], _img: bool| {
            Err("line 1: unknown identifier `oops`".to_string())
        };
        let bad_ref: &ShaderEffectChecker<'_> = &bad_checker;
        let err_res = check_shader_effect_json(
            &json!({ "code": "fn effect(uv: vec2<f32>) -> vec4<f32> { return oops; }" }),
            Some(bad_ref),
        );
        assert!(!err_res.ok);
        assert!(err_res.result_json.contains("does not compile"));
    }
}

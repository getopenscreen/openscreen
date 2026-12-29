//! MCP tools for annotations, zoom editing, and layout regions.
//! All edits execute through `openscreen_core::commands::apply_command_raw`
//! inside the checked checkpoint transaction (`apply_project_mutation`).

use std::collections::HashSet;

use anyhow::{bail, Result};
use openscreen_core::commands::{
    apply_command_raw, AnnotationPatch, DocumentCommand, ZoomRegionPatch,
};
use openscreen_core::document::{
    AnnotationStyle, AnnotationType, BlurData, FigureData, Point2D, Rotation3DPreset, Size2D,
    ZoomFocus, ZoomFocusMode,
};
use openscreen_core::layout_regions::layout_runs;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use super::{
    apply_project_mutation, project_id_property, require_str, resolve_project_id,
    McpCallToolResult, McpCoreContext, McpToolAnnotations, McpToolDefinition,
};

fn add_annotation_schema() -> Value {
    let figure_data = json!({
        "type": "object",
        "properties": {
            "arrowDirection": { "type": "string", "enum": ["up", "down", "left", "right", "up-right", "up-left", "down-right", "down-left"] },
            "color": { "type": "string" },
            "strokeWidth": { "type": "number", "exclusiveMinimum": 0 }
        }
    });
    let blur_data = json!({
        "type": "object",
        "properties": {
            "type": { "type": "string", "enum": ["blur", "mosaic"] },
            "shape": { "type": "string", "enum": ["rectangle", "oval", "freehand"] },
            "color": { "type": "string", "enum": ["white", "black"] },
            "intensity": { "type": "number", "minimum": 0 },
            "blockSize": { "type": "number", "exclusiveMinimum": 0 },
            "freehandPoints": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "number" },
                        "y": { "type": "number" }
                    },
                    "required": ["x", "y"]
                }
            }
        }
    });
    let mut props = serde_json::Map::new();
    for (k, v) in [
        ("projectId", project_id_property()),
        ("type", json!({ "type": "string", "enum": ["text", "figure", "blur"] })),
        ("kind", json!({ "type": "string", "enum": ["text", "figure", "blur", "image"], "default": "text" })),
        ("startSec", json!({ "type": "number", "minimum": 0 })),
        ("endSec", json!({ "type": "number", "exclusiveMinimum": 0 })),
        ("startMs", json!({ "type": "number", "minimum": 0 })),
        ("endMs", json!({ "type": "number", "exclusiveMinimum": 0 })),
        ("text", json!({ "type": "string" })),
        ("content", json!({ "type": "string", "default": "" })),
        ("x", json!({ "type": "number", "minimum": 0, "maximum": 100 })),
        ("y", json!({ "type": "number", "minimum": 0, "maximum": 100 })),
        ("width", json!({ "type": "number", "exclusiveMinimum": 0, "maximum": 100 })),
        ("height", json!({ "type": "number", "exclusiveMinimum": 0, "maximum": 100 })),
        ("fontSize", json!({ "type": "number", "minimum": 8, "maximum": 200 })),
        ("fontFamily", json!({ "type": "string" })),
        ("color", json!({ "type": "string" })),
        ("background", json!({ "type": ["string", "null"] })),
        ("bold", json!({ "type": "boolean" })),
        ("animation", json!({ "type": "string", "enum": ["none", "fade", "pop", "slide-up", "slide-down", "typewriter"] })),
        ("space", json!({ "type": ["string", "null"] })),
        ("zIndex", json!({ "type": "integer", "minimum": 0 })),
        ("style", json!({ "type": "object" })),
        ("figureData", figure_data),
        ("blurData", blur_data),
    ] {
        props.insert(k.to_owned(), v);
    }
    json!({
        "type": "object",
        "properties": Value::Object(props)
    })
}

pub(super) fn definitions() -> [McpToolDefinition; 5] {
    let project_id = project_id_property();
    let write = McpToolAnnotations {
        read_only_hint: false,
        destructive_hint: false,
        open_world_hint: false,
    };
    let delete = McpToolAnnotations {
        read_only_hint: false,
        destructive_hint: true,
        open_world_hint: false,
    };
    [
        McpToolDefinition {
            name: "addAnnotation",
            description: "Add a text, figure (arrow), blur, or image annotation. Accepts v2.5 arguments (`startSec`, `endSec`, `type`, `text`, `x`/`y` centre, `width`, `height`, `fontSize`, `fontFamily`, `color`, `background`, `bold`, `animation`, `figureData`, `blurData`) as well as legacy V3 arguments (`startMs`, `endMs`, `kind`, `content`, `style`).",
            input_schema: add_annotation_schema(),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "moveAnnotation",
            description: "Move/resize an annotation's time range (`startMs`, `endMs`), position (`x`, `y`), size (`width`, `height`), or styling fields.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "startMs": { "type": "number", "minimum": 0 },
                    "endMs": { "type": "number", "exclusiveMinimum": 0 },
                    "x": { "type": "number", "minimum": 0, "maximum": 100 },
                    "y": { "type": "number", "minimum": 0, "maximum": 100 },
                    "width": { "type": "number", "minimum": 1, "maximum": 100 },
                    "height": { "type": "number", "minimum": 1, "maximum": 100 },
                    "content": { "type": "string" },
                    "space": { "type": ["string", "null"] },
                    "zIndex": { "type": "integer", "minimum": 0 },
                    "style": { "type": "object" },
                    "figureData": { "type": ["object", "null"] },
                    "blurData": { "type": ["object", "null"] }
                },
                "required": ["id"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "moveZoom",
            description: "Move/resize a zoom region's time range (`startMs`, `endMs`) and/or update its focus (`cx`, `cy`), `depth`, `focusMode`, `rotationPreset`, `customScale`, or `hideCursor`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "startMs": { "type": "number", "minimum": 0 },
                    "endMs": { "type": "number", "exclusiveMinimum": 0 },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 6 },
                    "cx": { "type": "number", "minimum": 0, "maximum": 1 },
                    "cy": { "type": "number", "minimum": 0, "maximum": 1 },
                    "focusMode": { "type": ["string", "null"], "enum": ["manual", "auto", null] },
                    "rotationPreset": { "type": ["string", "null"], "enum": ["left", "right", "orbit", null] },
                    "customScale": { "type": ["number", "null"], "exclusiveMinimum": 0 },
                    "hideCursor": { "type": ["boolean", "null"] }
                },
                "required": ["id"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setLayoutRegion",
            description: "Add or update a webcam/screen layout region preset. Pass `id` to update an existing region via `SetLayoutPreset`, or `startSec` (and optional `endSec`) to apply `preset` over a range via `AddLayoutChange`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "exclusiveMinimum": 0 },
                    "preset": {
                        "type": "string",
                        "enum": [
                            "pip-bottom-right",
                            "pip-bottom-left",
                            "pip-top-left",
                            "pip-top-right",
                            "picture-in-picture",
                            "dual-frame",
                            "vertical-stack",
                            "camera-only",
                            "no-webcam"
                        ]
                    },
                    "pipAnchor": {
                        "type": "string",
                        "enum": ["top-left", "top", "top-right", "left", "right", "bottom-left", "bottom", "bottom-right"]
                    }
                },
                "required": ["preset"]
            }),
            annotations: write,
        },
        McpToolDefinition {
            name: "removeLayoutRegion",
            description: "Remove a layout region change by `id` (routed through `DocumentCommand::RemoveLayoutChange`).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" }
                },
                "required": ["id"]
            }),
            annotations: delete,
        },
    ]
}

fn optional_finite(args: &Value, key: &str) -> Result<Option<f64>> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    let n = val
        .as_f64()
        .ok_or_else(|| anyhow::anyhow!("`{key}` must be a number"))?;
    if !n.is_finite() {
        bail!("`{key}` must be finite");
    }
    Ok(Some(n))
}

fn require_finite(args: &Value, key: &str) -> Result<f64> {
    optional_finite(args, key)?.ok_or_else(|| anyhow::anyhow!("missing required number `{key}`"))
}

fn parse_double_option<T: DeserializeOwned>(args: &Value, key: &str) -> Result<Option<Option<T>>> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(Some(None));
    }
    Ok(Some(Some(serde_json::from_value(val.clone())?)))
}

fn parse_optional<T: DeserializeOwned>(args: &Value, key: &str) -> Result<Option<T>> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    Ok(Some(serde_json::from_value(val.clone())?))
}

fn has_annotation_patch(patch: &AnnotationPatch) -> bool {
    patch.content.is_some()
        || patch.text_content.is_some()
        || patch.image_content.is_some()
        || patch.space.is_some()
        || patch.position.is_some()
        || patch.size.is_some()
        || patch.style.is_some()
        || patch.z_index.is_some()
        || patch.figure_data.is_some()
        || patch.blur_data.is_some()
}

fn has_zoom_patch(patch: &ZoomRegionPatch) -> bool {
    patch.depth.is_some()
        || patch.focus.is_some()
        || patch.focus_mode.is_some()
        || patch.rotation_preset.is_some()
        || patch.custom_scale.is_some()
        || patch.source.is_some()
        || patch.hide_cursor.is_some()
}

pub(super) fn call(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    match name {
        "addAnnotation" => add_annotation(ctx, name, args),
        "moveAnnotation" => move_annotation(ctx, name, args),
        "moveZoom" => move_zoom(ctx, name, args),
        "setLayoutRegion" => set_layout_region(ctx, name, args),
        "removeLayoutRegion" => remove_layout_region(ctx, name, args),
        _ => bail!("Unknown timeline MCP tool `{name}`"),
    }
}

fn add_annotation(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let is_v25 = args.get("startMs").is_none()
        && (args.get("startSec").is_some()
            || args.get("type").is_some()
            || args.get("text").is_some()
            || args.get("fontSize").is_some()
            || args.get("fontFamily").is_some()
            || args.get("color").is_some()
            || args.get("background").is_some()
            || args.get("bold").is_some()
            || args.get("animation").is_some());
    if is_v25 {
        return apply_project_mutation(ctx, name, &project_id, true, |doc| {
            super::editing::add_annotation_v25_into_doc(doc, args)
        });
    }
    let kind: AnnotationType = match args.get("kind") {
        Some(v) => serde_json::from_value(v.clone())?,
        None => AnnotationType::Text,
    };
    let start_ms = require_finite(args, "startMs")?;
    let end_ms = require_finite(args, "endMs")?;
    if start_ms < 0.0 || end_ms <= start_ms {
        bail!("invalid annotation range [{start_ms}, {end_ms}]");
    }
    let content = args
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let x = optional_finite(args, "x")?.unwrap_or(20.0);
    let y = optional_finite(args, "y")?.unwrap_or(20.0);
    let width = optional_finite(args, "width")?.unwrap_or(30.0);
    let height = optional_finite(args, "height")?.unwrap_or(15.0);
    if width <= 0.0 || height <= 0.0 {
        bail!("annotation width and height must be positive");
    }

    let space: Option<Option<String>> = parse_double_option(args, "space")?;
    let z_index: Option<u32> = parse_optional(args, "zIndex")?;
    let style: Option<AnnotationStyle> = parse_optional(args, "style")?;
    let figure_data: Option<FigureData> = parse_optional(args, "figureData")?;
    let blur_data: Option<BlurData> = parse_optional(args, "blurData")?;
    let patch = AnnotationPatch {
        space,
        z_index,
        style,
        figure_data: figure_data.map(Some),
        blur_data: blur_data.map(Some),
        ..AnnotationPatch::default()
    };

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let before_ids: HashSet<String> = doc.annotations.iter().map(|a| a.id.clone()).collect();
        let outcome = apply_command_raw(
            doc,
            DocumentCommand::AddAnnotation {
                kind,
                start_ms,
                end_ms,
                content,
                x,
                y,
                width,
                height,
            },
        )?;
        let ann_id = outcome
            .1
            .ok_or_else(|| anyhow::anyhow!("annotation creation did not return an id"))?;
        if has_annotation_patch(&patch) {
            let sibling_ids: Vec<String> = doc
                .annotations
                .iter()
                .filter(|a| !before_ids.contains(&a.id) && a.id != ann_id)
                .map(|a| a.id.clone())
                .collect();
            apply_command_raw(
                doc,
                DocumentCommand::UpdateAnnotation {
                    id: ann_id.clone(),
                    sibling_ids,
                    patch,
                },
            )?;
        }
        let created = doc
            .annotations
            .iter()
            .find(|a| a.id == ann_id)
            .or_else(|| doc.annotations.iter().find(|a| !before_ids.contains(&a.id)));
        Ok(json!({
            "annotationId": created.map_or(ann_id.as_str(), |a| a.id.as_str()),
            "kind": kind,
            "startMs": start_ms,
            "endMs": end_ms,
            "totalAnnotations": doc.annotations.len(),
        }))
    })
}

fn move_annotation(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let id = require_str(args, "id")?.to_string();
    let start_ms = optional_finite(args, "startMs")?;
    let end_ms = optional_finite(args, "endMs")?;
    let x = optional_finite(args, "x")?;
    let y = optional_finite(args, "y")?;
    let width = optional_finite(args, "width")?;
    let height = optional_finite(args, "height")?;
    if width.is_some_and(|w| w <= 0.0) || height.is_some_and(|h| h <= 0.0) {
        bail!("annotation width and height must be positive");
    }
    let content: Option<String> = parse_optional(args, "content")?;
    let space: Option<Option<String>> = parse_double_option(args, "space")?;
    let z_index: Option<u32> = parse_optional(args, "zIndex")?;
    let style: Option<AnnotationStyle> = parse_optional(args, "style")?;
    let figure_data: Option<Option<FigureData>> = parse_double_option(args, "figureData")?;
    let blur_data: Option<Option<BlurData>> = parse_double_option(args, "blurData")?;

    let wants_time_move = start_ms.is_some() || end_ms.is_some();
    let wants_any_patch = x.is_some()
        || y.is_some()
        || width.is_some()
        || height.is_some()
        || content.is_some()
        || space.is_some()
        || z_index.is_some()
        || style.is_some()
        || figure_data.is_some()
        || blur_data.is_some();
    if !wants_time_move && !wants_any_patch {
        bail!("moveAnnotation requires at least one field to update");
    }

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let existing = doc
            .annotations
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("annotation `{id}` not found"))?;

        let position = (x.is_some() || y.is_some()).then(|| Point2D {
            x: x.unwrap_or(existing.position.x).clamp(0.0, 100.0),
            y: y.unwrap_or(existing.position.y).clamp(0.0, 100.0),
        });
        let size = (width.is_some() || height.is_some()).then(|| Size2D {
            width: width.unwrap_or(existing.size.width).clamp(1.0, 100.0),
            height: height.unwrap_or(existing.size.height).clamp(1.0, 100.0),
        });
        let text_content = match (&content, existing.kind) {
            (Some(c), AnnotationType::Text) => Some(Some(c.clone())),
            _ => None,
        };
        let image_content = match (&content, existing.kind) {
            (Some(c), AnnotationType::Image) => Some(Some(c.clone())),
            _ => None,
        };
        let patch = AnnotationPatch {
            content,
            text_content,
            image_content,
            space,
            position,
            size,
            style,
            z_index,
            figure_data,
            blur_data,
        };
        // Update fields before resizing/moving so multi-clip fragments inherit them.
        if has_annotation_patch(&patch) {
            apply_command_raw(
                doc,
                DocumentCommand::UpdateAnnotation {
                    id: id.clone(),
                    sibling_ids: Vec::new(),
                    patch,
                },
            )?;
        }

        let final_id = if wants_time_move {
            let new_start = start_ms.unwrap_or(existing.start_ms);
            let new_end = end_ms.unwrap_or(existing.end_ms);
            if new_start < 0.0 || new_end <= new_start {
                bail!("invalid annotation range [{new_start}, {new_end}]");
            }
            apply_command_raw(
                doc,
                DocumentCommand::MoveOrResizeAnnotation {
                    id: id.clone(),
                    start_ms: new_start,
                    end_ms: new_end,
                },
            )?
            .1
            .unwrap_or(id)
        } else {
            id
        };

        let updated = doc
            .annotations
            .iter()
            .find(|a| a.id == final_id)
            .ok_or_else(|| anyhow::anyhow!("updated annotation `{final_id}` not found"))?;
        Ok(json!({
            "annotationId": updated.id,
            "startMs": updated.start_ms,
            "endMs": updated.end_ms,
            "position": updated.position,
            "size": updated.size,
            "totalAnnotations": doc.annotations.len(),
        }))
    })
}

fn move_zoom(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let id = require_str(args, "id")?.to_string();
    let start_ms = optional_finite(args, "startMs")?;
    let end_ms = optional_finite(args, "endMs")?;
    let depth: Option<u8> = match args.get("depth") {
        Some(v) => {
            let d = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("`depth` must be an integer between 1 and 6"))?;
            Some(d.clamp(1, 6) as u8)
        }
        None => None,
    };
    let cx = optional_finite(args, "cx")?;
    let cy = optional_finite(args, "cy")?;
    let focus_mode: Option<Option<ZoomFocusMode>> = parse_double_option(args, "focusMode")?;
    let rotation_preset: Option<Option<Rotation3DPreset>> =
        parse_double_option(args, "rotationPreset")?;
    let custom_scale: Option<Option<f64>> = parse_double_option(args, "customScale")?;
    if let Some(Some(s)) = custom_scale {
        if !s.is_finite() || s <= 0.0 {
            bail!("`customScale` must be a positive finite number");
        }
    }
    let hide_cursor: Option<Option<bool>> = parse_double_option(args, "hideCursor")?;

    let wants_time_move = start_ms.is_some() || end_ms.is_some();
    let wants_any_patch = depth.is_some()
        || cx.is_some()
        || cy.is_some()
        || focus_mode.is_some()
        || rotation_preset.is_some()
        || custom_scale.is_some()
        || hide_cursor.is_some();
    if !wants_time_move && !wants_any_patch {
        bail!("moveZoom requires at least one field to update");
    }

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let existing = doc
            .zoom_ranges
            .iter()
            .find(|z| z.id == id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("zoom region `{id}` not found"))?;

        let focus = (cx.is_some() || cy.is_some()).then(|| ZoomFocus {
            cx: cx.unwrap_or(existing.focus.cx).clamp(0.0, 1.0),
            cy: cy.unwrap_or(existing.focus.cy).clamp(0.0, 1.0),
        });
        let patch = ZoomRegionPatch {
            depth,
            focus,
            focus_mode,
            rotation_preset,
            custom_scale,
            source: None,
            hide_cursor,
        };
        // Apply parameter updates before moving/resizing so fragments inherit them.
        if has_zoom_patch(&patch) {
            apply_command_raw(
                doc,
                DocumentCommand::UpdateZoomRegion {
                    id: id.clone(),
                    sibling_ids: Vec::new(),
                    patch,
                },
            )?;
        }

        let final_id = if wants_time_move {
            let new_start = start_ms.unwrap_or(existing.start_ms);
            let new_end = end_ms.unwrap_or(existing.end_ms);
            if new_start < 0.0 || new_end <= new_start {
                bail!("invalid zoom range [{new_start}, {new_end}]");
            }
            apply_command_raw(
                doc,
                DocumentCommand::MoveOrResizeZoomRegion {
                    id: id.clone(),
                    start_ms: new_start,
                    end_ms: new_end,
                },
            )?
            .1
            .unwrap_or(id)
        } else {
            id
        };

        let updated = doc
            .zoom_ranges
            .iter()
            .find(|z| z.id == final_id)
            .ok_or_else(|| anyhow::anyhow!("updated zoom region `{final_id}` not found"))?;
        Ok(json!({
            "zoomId": updated.id,
            "startMs": updated.start_ms,
            "endMs": updated.end_ms,
            "depth": updated.depth,
            "focus": updated.focus,
            "rotationPreset": updated.rotation_preset,
            "totalZooms": doc.zoom_ranges.len(),
        }))
    })
}

fn set_layout_region(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let preset_raw = args
        .get("preset")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing required string argument `preset`"))?;
    let explicit_anchor = match args.get("pipAnchor") {
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| anyhow::anyhow!("`pipAnchor` must be a string"))?,
        ),
        None => None,
    };
    let (preset, pip_anchor) =
        openscreen_core::layout_regions::parse_layout_choice(preset_raw, explicit_anchor)
            .ok_or_else(|| anyhow::anyhow!("invalid layout preset `{preset_raw}`"))?;
    let id = args.get("id").and_then(Value::as_str).map(ToOwned::to_owned);
    let start_sec = optional_finite(args, "startSec")?;
    let end_sec = optional_finite(args, "endSec")?;

    if id.is_none() && start_sec.is_none() {
        bail!("setLayoutRegion requires either `id` or `startSec`");
    }
    if let Some(s) = start_sec {
        if s < 0.0 {
            bail!("invalid layout region startSec {s}");
        }
        if let Some(e) = end_sec {
            if e <= s {
                bail!("invalid layout region range [{s}, {e}]");
            }
        }
    }

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        if let Some(region_id) = id {
            apply_command_raw(
                doc,
                DocumentCommand::SetLayoutPreset {
                    id: region_id.clone(),
                    preset,
                    pip_anchor,
                },
            )?;
            let runs = layout_runs(doc);
            let matched = runs
                .iter()
                .find(|r| r.ids.iter().any(|x| x == &region_id))
                .or_else(|| runs.first());
            return Ok(json!({
                "layoutRegionId": matched
                    .and_then(|r| r.ids.first().cloned())
                    .unwrap_or(region_id),
                "preset": preset,
                "pipAnchor": matched.and_then(|r| openscreen_core::layout_regions::effective_pip_anchor(doc, &r.member)),
                "startSec": matched.map(|r| r.start),
                "endSec": matched.map(|r| r.end),
                "totalLayoutRegions": doc.layout_regions.as_ref().map_or(0, Vec::len),
            }));
        }

        let start = start_sec.expect("checked above");
        let before_runs = layout_runs(doc);
        if before_runs.is_empty() {
            bail!("cannot set layout region on a timeline with no clips");
        }
        let trailing_state = end_sec.and_then(|e| {
            before_runs
                .iter()
                .find(|r| e >= r.start && e < r.end - 0.001)
                .map(|r| {
                    (
                        r.member.preset,
                        openscreen_core::layout_regions::effective_pip_anchor(doc, &r.member),
                    )
                })
        });

        apply_command_raw(
            doc,
            DocumentCommand::AddLayoutChange {
                time_sec: start,
                preset,
                pip_anchor,
            },
        )?;

        if let Some(end) = end_sec {
            let resolved_anchor = if preset == openscreen_core::document::LayoutPreset::PictureInPicture {
                pip_anchor.or_else(|| Some(openscreen_core::layout_regions::default_webcam_anchor(doc)))
            } else {
                None
            };
            let mid_ids: Vec<String> = layout_runs(doc)
                .into_iter()
                .filter(|r| {
                    r.start > start + 0.001
                        && r.start < end - 0.001
                        && (r.member.preset != preset
                            || openscreen_core::layout_regions::effective_pip_anchor(doc, &r.member)
                                != resolved_anchor)
                })
                .filter_map(|r| r.ids.into_iter().next())
                .collect();
            for mid_id in mid_ids {
                apply_command_raw(
                    doc,
                    DocumentCommand::SetLayoutPreset {
                        id: mid_id,
                        preset,
                        pip_anchor,
                    },
                )?;
            }
            if let Some((restore_preset, restore_anchor)) = trailing_state {
                if restore_preset != preset || restore_anchor != resolved_anchor {
                    apply_command_raw(
                        doc,
                        DocumentCommand::AddLayoutChange {
                            time_sec: end,
                            preset: restore_preset,
                            pip_anchor: restore_anchor,
                        },
                    )?;
                }
            }
        }

        let after_runs = layout_runs(doc);
        let active = after_runs
            .iter()
            .find(|r| start >= r.start && start < r.end)
            .or_else(|| after_runs.last());
        let region_id = active
            .and_then(|r| r.ids.first().cloned())
            .ok_or_else(|| anyhow::anyhow!("layout region could not be resolved"))?;
        Ok(json!({
            "layoutRegionId": region_id,
            "preset": preset,
            "pipAnchor": active.and_then(|r| openscreen_core::layout_regions::effective_pip_anchor(doc, &r.member)),
            "startSec": active.map(|r| r.start),
            "endSec": active.map(|r| r.end),
            "totalLayoutRegions": doc.layout_regions.as_ref().map_or(0, Vec::len),
        }))
    })
}

fn remove_layout_region(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let id = require_str(args, "id")?.to_string();
    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        apply_command_raw(doc, DocumentCommand::RemoveLayoutChange { id: id.clone() })?;
        Ok(json!({
            "removed": id,
            "totalLayoutRegions": doc.layout_regions.as_ref().map_or(0, Vec::len),
        }))
    })
}

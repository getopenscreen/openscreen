//! v2.5 editing, timeline, layout, audio, editor settings, and style-preset MCP tools.
//!
//! Mirrors `electron/ai-edition/agent-tools.ts`,
//! `electron/ai-edition/editor-settings-tool.ts`, and
//! `crates/openscreen-app/src/auto_zoom.rs`, executing against `openscreen-core`
//! inside `apply_project_mutation` (with `validate_document` enforced on every write).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use anyhow::{bail, ensure, Result};
use openscreen_core::annotation_space::{default_space, footage_rect_at, refit_after};
use openscreen_core::audio_live::{doc_speed_spans, parse_speed_multiplier};
use openscreen_core::commands::{apply_command_raw, DocumentCommand};
use openscreen_core::document::{
    AnnotationStyle, AnnotationType, ArrowDirection, AssetKind, AudioTrackKind,
    AxcutAnnotationRegion, AxcutAudioTrack, AxcutClip, AxcutClipCropRegion, AxcutDocument,
    AxcutRange, AxcutTrimRange, AxcutZoomRegion, BlurColor, BlurData, BlurShape, BlurType,
    FigureData, FontStyleKind, FontWeightKind, LayoutPreset, Point2D, RegionOrigin,
    Rotation3DPreset, Size2D, TextAlignKind, TextAnimationKind, TextDecorationKind, WordSource,
    ZoomFocus, ZoomFocusMode, ZoomSource,
};
use openscreen_core::layout_regions::{
    add_layout_change_with_anchor as core_add_layout_change_with_anchor, effective_pip_anchor,
    layout_runs, move_layout_boundary as core_move_layout_boundary, parse_layout_choice,
    set_default_layout_preset, set_layout_segment as core_set_layout_segment,
};
use openscreen_core::scene::{
    build_scene_description, compute_export_dimensions, effective_zoom_scale,
    resolve_document_aspect_ratio, zoom_scale_for_depth, SceneOutput, DEFAULT_WALLPAPER,
    MAX_ZOOM_SCALE, MIN_ZOOM_SCALE,
};
use openscreen_core::store::next_unique_id;
use openscreen_core::style_math::{
    apply_zoom_rotation_preset, collect_native_formats, is_auto_format_available,
    resolve_webcam_roundness_for_shape,
};
use openscreen_core::timeline::{
    pills, project_regions_to_source, resequence_clips, resolve_playback_segments,
    scope_asset_trims, sync_clip_words, total_virtual_duration, trim_applies_to_clip,
    ventilate_span_across_clips, ClipAnchorSpan, Interval, SpanBounds, MAX_PLAYBACK_SPEED,
    MIN_PLAYBACK_SPEED,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::document_view::{
    annotation_for_agent, collapse_audio_tracks_to_pills, cut_transitions_report, dropped_by_edit,
    elide_data_url, has_any_clip_with_camera, inactive_settings, probe_cursor_sidecar,
    read_effective_editor_settings, resolve_text_font_family, round3,
    round_sec_from_ms, settings_for_model, track_group_id, CursorProbeResult, CursorSidecarSample,
    EffectiveEditorSettings, ASPECT_RATIO_PRESETS, CURSOR_KIND_IDS, CURSOR_THEME_ENTRIES,
    DEFAULT_CURSOR_AS_ARROW, FRAME_THEMES, RECORDING_FRAMES, TEXT_FONT_FAMILIES,
    WALLPAPER_MOTIONS, WEBCAM_ANCHORS, WEBCAM_BACKGROUND_MODES, WEBCAM_KEYING_METHODS,
};
use super::{
    apply_project_mutation, project_id_property, require_str, resolve_project_id,
    McpCallToolResult, McpCoreContext, McpToolAnnotations, McpToolDefinition,
};

const AUDIO_FADE_MAX_MS: u64 = 5000;
const DEFAULT_AGENT_AUDIO_SEC: f64 = 10.0;
const DEFAULT_TEXT_PLATE: &str = "rgba(0, 0, 0, 0.7)";
const DEFAULT_ANNOTATION_BOX_W: f64 = 30.0;
const DEFAULT_ANNOTATION_BOX_H: f64 = 20.0;
const MIN_WEBCAM_CROP_SIZE: f64 = 1.0 / 3.0;
const REGION_WINDOW_EPSILON_SEC: f64 = 0.001;
const FACTORY_STYLE_PRESET_ID: &str = "openscreen-factory";
const FACTORY_STYLE_PRESET_NAME: &str = "OpenScreen";
const MAX_SOURCE_MAGNIFICATION: f64 = 2.0;
const STYLE_PRESET_DATA_URL_MAX_LEN: usize = 15 * 1024 * 1024;
const CSS_WALLPAPER_MAX_LEN: usize = 10_000;

pub const EDITING_TOOL_NAMES: &[&str] = &[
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
];

fn focus_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "cx": { "type": "number", "minimum": 0, "maximum": 1 },
            "cy": { "type": "number", "minimum": 0, "maximum": 1 }
        },
        "required": ["cx", "cy"]
    })
}

fn zoom_entry_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "startSec": { "type": "number", "minimum": 0 },
            "endSec": { "type": "number", "minimum": 0 },
            "startMs": { "type": "number", "minimum": 0 },
            "endMs": { "type": "number", "minimum": 0 },
            "depth": { "type": "integer", "minimum": 1, "maximum": 6 },
            "customScale": { "type": "number", "minimum": 1, "maximum": 5 },
            "focus": focus_schema(),
            "cx": { "type": "number", "minimum": 0, "maximum": 1 },
            "cy": { "type": "number", "minimum": 0, "maximum": 1 },
            "focusMode": { "type": "string", "enum": ["manual", "auto"] },
            "rotationPreset": { "type": "string", "enum": ["none", "left", "right", "orbit"] },
            "hideCursor": { "type": "boolean" }
        }
    })
}

fn trim_entry_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "startSec": { "type": "number", "minimum": 0 },
            "endSec": { "type": "number", "minimum": 0 },
            "assetId": { "type": "string" },
            "clipId": { "type": "string" },
            "reason": { "type": "string" }
        },
        "required": ["startSec", "endSec"]
    })
}

fn set_editor_settings_schema(layout_enum: &Value) -> Value {
    let cursor_schema = json!({
        "type": "object",
        "properties": {
            "show": { "type": "boolean" },
            "autoHide": { "type": "boolean" },
            "theme": {
                "type": "string",
                "enum": ["default", "studio-ink", "prism-glow", "pop-coral", "pixel-candy", "star-sprout", "glass-lens", "touch"]
            },
            "asArrow": {
                "type": "array",
                "items": { "type": "string", "enum": CURSOR_KIND_IDS }
            },
            "size": { "type": "number", "minimum": 0.5, "maximum": 6 },
            "smoothing": { "type": "number", "minimum": 0, "maximum": 1 },
            "motionBlur": { "type": "number", "minimum": 0, "maximum": 1 },
            "clickBounce": { "type": "number", "minimum": 0, "maximum": 2 },
            "clickImpact": { "type": "boolean" },
            "clickSound": { "type": "boolean" },
            "clickSoundGainDb": { "type": "number", "minimum": -24, "maximum": 0 },
            "model3d": { "type": "boolean" },
            "touchTrail": { "type": "boolean" }
        }
    });
    let webcam_crop_region = json!({
        "type": "object",
        "properties": {
            "x": { "type": "number", "minimum": 0, "maximum": 1 },
            "y": { "type": "number", "minimum": 0, "maximum": 1 },
            "width": { "type": "number", "minimum": 0.3333333333333333, "maximum": 1 },
            "height": { "type": "number", "minimum": 0.3333333333333333, "maximum": 1 }
        },
        "required": ["x", "y", "width", "height"]
    });
    let webcam_crop_pan = json!({
        "type": "object",
        "properties": {
            "x": { "type": "number", "minimum": 0, "maximum": 1 },
            "y": { "type": "number", "minimum": 0, "maximum": 1 }
        },
        "required": ["x", "y"]
    });

    let mut props = Map::new();
    for (k, v) in [
        ("projectId", project_id_property()),
        ("wallpaper", json!({ "type": "string" })),
        ("wallpaperMotion", json!({ "type": "string", "enum": WALLPAPER_MOTIONS })),
        ("frame", json!({ "type": "string", "enum": RECORDING_FRAMES })),
        ("frameTheme", json!({ "type": "string", "enum": FRAME_THEMES })),
        ("aspectRatio", json!({ "type": "string" })),
        ("formatFollowCursor", json!({ "type": "boolean" })),
        ("shadowIntensity", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
        ("backgroundBlur", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
        ("motionBlurAmount", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
        ("depthOfField", json!({ "type": "boolean" })),
        ("lutPreset", json!({
            "type": "string",
            "description": "Built-in color grading LUT preset ID (`none`, `crisp-studio`, `cinematic-warm`, `teal-orange`, `moody-film`, `kodak-2383`, `fuji-classic`, `clean-bw`) or `custom` / `custom:<path>`."
        })),
        ("lutCustomPath", json!({
            "type": ["string", "null"],
            "description": "Absolute filesystem path to an Adobe `.cube` LUT file (or null/empty to clear)."
        })),
        ("lutIntensity", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
        ("colorLut", json!({
            "type": ["object", "null"],
            "properties": {
                "preset": { "type": ["string", "null"] },
                "customPath": { "type": ["string", "null"] },
                "intensity": { "type": "number", "minimum": 0, "maximum": 1 }
            }
        })),
        ("borderRadius", json!({ "type": "number", "minimum": 0, "maximum": 64 })),
        ("padding", json!({ "type": "number", "minimum": 0, "maximum": 100 })),
        ("webcamLayoutPreset", json!({ "type": "string", "enum": layout_enum })),
        ("webcamMaskShape", json!({ "type": "string", "enum": ["rectangle", "square"] })),
        ("webcamRoundness", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
        ("webcamMirrored", json!({ "type": "boolean" })),
        ("webcamReactiveZoom", json!({ "type": "boolean" })),
        ("webcamSizePreset", json!({ "type": "number", "minimum": 15, "maximum": 60 })),
        ("webcamAnchor", json!({ "type": "string", "enum": WEBCAM_ANCHORS })),
        ("webcamCropRegion", webcam_crop_region),
        ("webcamCropPan", webcam_crop_pan),
        ("webcamBackgroundMode", json!({ "type": "string", "enum": WEBCAM_BACKGROUND_MODES })),
        ("webcamKeyingMethod", json!({ "type": "string", "enum": WEBCAM_KEYING_METHODS })),
        ("webcamChromaKeyColor", json!({ "type": "string" })),
        ("webcamChromaKeySimilarity", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
        ("webcamChromaKeySmoothness", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
        ("webcamChromaKeySpill", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
        ("webcamWallpaper", json!({ "type": "string" })),
        ("webcamBlurIntensity", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
        ("audioGainDb", json!({ "type": "number", "minimum": -12, "maximum": 12 })),
        ("recordingMuted", json!({ "type": "boolean" })),
        ("mixToMono", json!({ "type": "boolean" })),
        ("loudnessPreset", json!({ "type": "string", "enum": ["off", "broadcast", "podcast", "youtube", "loud"] })),
        ("loudnessTargetLufs", json!({ "type": ["number", "null"], "enum": [-23, -16, -14, -12, null] })),
        ("autoFocusAll", json!({ "type": "boolean" })),
        ("cursor", cursor_schema),
    ] {
        props.insert(k.to_owned(), v);
    }

    json!({
        "type": "object",
        "properties": Value::Object(props)
    })
}

fn figure_data_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "arrowDirection": {
                "type": "string",
                "enum": ["up", "down", "left", "right", "up-right", "up-left", "down-right", "down-left"]
            },
            "color": { "type": "string" },
            "strokeWidth": { "type": "number", "minimum": 0 }
        }
    })
}

fn blur_data_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "type": { "type": "string", "enum": ["blur", "mosaic"] },
            "shape": { "type": "string", "enum": ["rectangle", "oval"] },
            "color": { "type": "string", "enum": ["white", "black"] },
            "intensity": { "type": "number", "minimum": 0 },
            "blockSize": { "type": "number", "minimum": 0 }
        }
    })
}

pub(super) fn definitions() -> Vec<McpToolDefinition> {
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
    let read = McpToolAnnotations {
        read_only_hint: true,
        destructive_hint: false,
        open_world_hint: false,
    };
    let layout_enum = json!([
        "pip-bottom-right",
        "pip-bottom-left",
        "pip-top-left",
        "pip-top-right",
        "picture-in-picture",
        "dual-frame",
        "vertical-stack",
        "camera-only",
        "no-webcam"
    ]);
    let project_id = project_id_property();
    vec![
        McpToolDefinition {
            name: "addZooms",
            description: "Add many zoom regions in one batch (`zooms` or `regions`). Each entry stands or falls alone; fails only when 0 landed. Depth table: 1=1.25×, 2=1.50×, 3=1.80×, 4=2.20×, 5=3.50×, 6=5.00×.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "zooms": { "type": "array", "minItems": 1, "items": zoom_entry_schema() },
                    "regions": { "type": "array", "minItems": 1, "items": zoom_entry_schema() }
                }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "addAutoZooms",
            description: "Plan click-clustered automatic zooms from recorded cursor sidecars across timeline clips, skipping existing zooms. Reports `{ added, zooms, telemetry }` (`added: 0` is not an error).",
            input_schema: json!({
                "type": "object",
                "properties": { "projectId": project_id }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setZoom",
            description: "Move, resize, or restyle an existing zoom region by `id` (or `zoomId`). Pass either `depth` (1–6, clearing any customScale) or `customScale` (1–5), never both.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "zoomId": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "startMs": { "type": "number", "minimum": 0 },
                    "endMs": { "type": "number", "minimum": 0 },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 6 },
                    "customScale": { "type": "number", "minimum": 1, "maximum": 5 },
                    "focus": focus_schema(),
                    "cx": { "type": "number", "minimum": 0, "maximum": 1 },
                    "cy": { "type": "number", "minimum": 0, "maximum": 1 },
                    "focusMode": { "type": "string", "enum": ["manual", "auto"] },
                    "rotationPreset": { "type": "string", "enum": ["none", "left", "right", "orbit"] },
                    "hideCursor": { "type": "boolean" }
                }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "addTrims",
            description: "Add many source-time trim ranges in one batch (`trims` or `ranges`). Each entry stands or falls alone; fails only when 0 landed.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "trims": { "type": "array", "minItems": 1, "items": trim_entry_schema() },
                    "ranges": { "type": "array", "minItems": 1, "items": trim_entry_schema() }
                }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setTrim",
            description: "Move or resize an existing source-time trim range by `id` (or `trimRangeId`).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "trimRangeId": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "reason": { "type": "string" }
                },
                "required": ["startSec", "endSec"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setClipRange",
            description: "Update a clip's `sourceStartSec` / `sourceEndSec` (bounded by asset duration), `cropRegion` (0–1 normalized or null to clear), and/or `rotation` (`0` or `180`). Re-lays clips back-to-back and keeps anchored regions consistent.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "clipId": { "type": "string" },
                    "sourceStartSec": { "type": "number", "minimum": 0 },
                    "sourceEndSec": { "type": "number", "minimum": 0 },
                    "cropRegion": {
                        "type": ["object", "null"],
                        "properties": {
                            "x": { "type": "number", "minimum": 0, "maximum": 1 },
                            "y": { "type": "number", "minimum": 0, "maximum": 1 },
                            "width": { "type": "number", "exclusiveMinimum": 0, "maximum": 1 },
                            "height": { "type": "number", "exclusiveMinimum": 0, "maximum": 1 }
                        }
                    },
                    "rotation": { "type": "integer", "enum": [0, 180] }
                },
                "required": ["clipId"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "moveClip",
            description: "Reorder a placed clip (`clipId`) before `beforeClipId` (or null/omitted to move last), preserving all clip IDs, trims, and anchored modifiers.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "clipId": { "type": "string" },
                    "beforeClipId": { "type": ["string", "null"] }
                },
                "required": ["clipId"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "insertClip",
            description: "Place an existing project video asset onto the timeline before `beforeClipId` (or at the end).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "assetId": { "type": "string" },
                    "sourceStartSec": { "type": "number", "minimum": 0, "default": 0 },
                    "sourceEndSec": { "type": "number", "exclusiveMinimum": 0 },
                    "beforeClipId": { "type": ["string", "null"] },
                    "label": { "type": "string" }
                },
                "required": ["assetId"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "duplicateClip",
            description: "Duplicate a placed clip immediately after the original, copying its clip-scoped trims and anchored modifiers.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "clipId": { "type": "string" }
                },
                "required": ["clipId"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "removeClip",
            description: "Remove a placed clip (`clipId`), closing the timeline gap and reporting dropped anchored modifiers and trims.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "clipId": { "type": "string" }
                },
                "required": ["clipId"]
            }),
            annotations: delete,
        },
        McpToolDefinition {
            name: "replaceTimeline",
            description: "Rebuild the primary-asset timeline from ascending kept source-time intervals, preserving matching clip IDs/origins/trims and refusing non-ascending or clip-dropping destructive requests.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "intervals": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "startSec": { "type": "number", "minimum": 0 },
                                "endSec": { "type": "number", "minimum": 0 }
                            },
                            "required": ["startSec", "endSec"]
                        }
                    },
                    "reason": { "type": "string" }
                },
                "required": ["intervals"]
            }),
            annotations: McpToolAnnotations {
                read_only_hint: false,
                destructive_hint: true,
                open_world_hint: false,
            },
        },
        McpToolDefinition {
            name: "addSpeed",
            description: "Add a speed region over `[startSec, endSec]` in virtual timeline seconds (`speed` in 0.25–16, default 1.5).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "speed": { "type": "number", "minimum": 0.25, "maximum": 16, "default": 1.5 }
                },
                "required": ["startSec", "endSec"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setSpeed",
            description: "Move, resize, or change multiplier on an existing speed region (`id` or `speedId`).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "speedId": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "speed": { "type": "number", "minimum": 0.25, "maximum": 16 }
                }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setAnnotation",
            description: "Move, resize, retype (`text`/`figure`/`blur`), or restyle an existing annotation (`id` or `annotationId`). Rejects cross-kind mismatched arguments and freehand blurs.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "annotationId": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "type": { "type": "string", "enum": ["text", "figure", "blur"] },
                    "text": { "type": "string" },
                    "x": { "type": "number", "minimum": 0, "maximum": 100 },
                    "y": { "type": "number", "minimum": 0, "maximum": 100 },
                    "width": { "type": "number", "exclusiveMinimum": 0, "maximum": 100 },
                    "height": { "type": "number", "exclusiveMinimum": 0, "maximum": 100 },
                    "fontSize": { "type": "number", "minimum": 8, "maximum": 200 },
                    "fontFamily": { "type": "string", "enum": TEXT_FONT_FAMILIES },
                    "color": { "type": "string" },
                    "background": { "type": "string" },
                    "bold": { "type": "boolean" },
                    "animation": { "type": "string", "enum": ["none", "fade", "rise", "pop", "slide-left", "typewriter", "pulse"] },
                    "figureData": figure_data_schema(),
                    "blurData": blur_data_schema()
                }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "addLayoutChange",
            description: "Add a layout partition change at raw timeline time `atSec` (or `timeSec`/`startSec`) with `preset` (including positioned PiP tiles `pip-bottom-right`, `pip-bottom-left`, `pip-top-left`, `pip-top-right`, or `picture-in-picture` + optional `pipAnchor`). Camera presets require linked webcam footage.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "atSec": { "type": "number", "minimum": 0 },
                    "timeSec": { "type": "number", "minimum": 0 },
                    "startSec": { "type": "number", "minimum": 0 },
                    "preset": { "type": "string", "enum": layout_enum },
                    "pipAnchor": { "type": "string", "enum": WEBCAM_ANCHORS }
                },
                "required": ["preset"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setLayoutPreset",
            description: "Update one layout segment's `preset` (including positioned PiP tiles or optional `pipAnchor`) by `id` (or `layoutId`), merging equal neighbors and refusing unchanged no-ops.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "layoutId": { "type": "string" },
                    "preset": { "type": "string", "enum": layout_enum },
                    "pipAnchor": { "type": "string", "enum": WEBCAM_ANCHORS }
                },
                "required": ["preset"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "moveLayoutBoundary",
            description: "Move a non-first layout segment boundary (`id` or `layoutId`) to raw timeline time `atSec` (or `timeSec`), atomically updating both neighbors.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "layoutId": { "type": "string" },
                    "atSec": { "type": "number", "minimum": 0 },
                    "timeSec": { "type": "number", "minimum": 0 }
                }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "addAudio",
            description: "Place an already-imported `audio` asset onto the timeline (`voiceover` or `music` lane) with optional `endSec`, `offsetSec`, `gainDb` (-60..12), and `fadeInMs`/`fadeOutMs` (0..5000).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "assetId": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "kind": { "type": "string", "enum": ["voiceover", "music"], "default": "music" },
                    "offsetSec": { "type": "number", "minimum": 0, "default": 0 },
                    "gainDb": { "type": "number", "minimum": -60, "maximum": 12, "default": 0 },
                    "fadeInMs": { "type": "integer", "minimum": 0, "maximum": 5000, "default": 0 },
                    "fadeOutMs": { "type": "integer", "minimum": 0, "maximum": 5000, "default": 0 }
                },
                "required": ["assetId", "startSec"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setAudio",
            description: "Move, resize, or adjust gain, fades, lane (`kind`), offset, mute, or loop on an existing audio track (`id` or `audioId`).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "id": { "type": "string" },
                    "audioId": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "kind": { "type": "string", "enum": ["voiceover", "music"] },
                    "offsetSec": { "type": "number", "minimum": 0 },
                    "gainDb": { "type": "number", "minimum": -60, "maximum": 12 },
                    "muted": { "type": "boolean" },
                    "loop": { "type": "boolean" },
                    "fadeInMs": { "type": "integer", "minimum": 0, "maximum": 5000 },
                    "fadeOutMs": { "type": "integer", "minimum": 0, "maximum": 5000 }
                }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setAspectRatio",
            description: "Set the project output aspect ratio (`auto`, `16:9`, `9:16`, `1:1`, `4:3`, `4:5`, `16:10`, `10:16`, or a native clip token), refitting frame annotations.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "aspectRatio": { "type": "string" }
                },
                "required": ["aspectRatio"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "setEditorSettings",
            description: "Apply a validated EditorSettingsPatch (wallpaper, frame, padding, shadow, borderRadius, motionBlur, webcam layout/shape/size/anchor/crop/background, cursor, audioGainDb, recordingMuted, mixToMono, loudnessPreset, loudnessTargetLufs, autoFocusAll). Rejects arbitrary local file paths or web URLs in wallpaper fields and reports effective settings + inactive knobs.",
            input_schema: set_editor_settings_schema(&layout_enum),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "listStylePresets",
            description: "List built-in and saved style presets with their look and whether each matches the project's current appearance.",
            input_schema: json!({
                "type": "object",
                "properties": { "projectId": project_id }
            }),
            annotations: read,
        },
        McpToolDefinition {
            name: "applyStylePreset",
            description: "Apply a built-in or saved style preset's look onto `legacyEditor` without touching timeline clips, trims, zooms, annotations, or transcripts.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "presetId": { "type": "string" }
                },
                "required": ["presetId"]
            }),
            annotations: write,
        },
    ]
}

pub(super) fn call(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    match name {
        "addZooms" => add_zooms(ctx, name, args),
        "addAutoZooms" => add_auto_zooms(ctx, name, args),
        "setZoom" => set_zoom(ctx, name, args),
        "addTrims" => add_trims(ctx, name, args),
        "setTrim" => set_trim(ctx, name, args),
        "setClipRange" => set_clip_range(ctx, name, args),
        "moveClip" => move_clip_tool(ctx, name, args),
        "insertClip" => insert_clip_tool(ctx, name, args),
        "duplicateClip" => duplicate_clip_tool(ctx, name, args),
        "removeClip" => remove_clip_tool(ctx, name, args),
        "replaceTimeline" => replace_timeline_tool(ctx, name, args),
        "addSpeed" => add_speed_tool(ctx, name, args),
        "setSpeed" => set_speed_tool(ctx, name, args),
        "setAnnotation" => set_annotation_tool(ctx, name, args),
        "addLayoutChange" => add_layout_change_tool(ctx, name, args),
        "setLayoutPreset" => set_layout_preset_tool(ctx, name, args),
        "moveLayoutBoundary" => move_layout_boundary_tool(ctx, name, args),
        "addAudio" => add_audio_tool(ctx, name, args),
        "setAudio" => set_audio_tool(ctx, name, args),
        "setAspectRatio" => set_aspect_ratio_tool(ctx, name, args),
        "setEditorSettings" => set_editor_settings_tool(ctx, name, args),
        "listStylePresets" => list_style_presets_tool(ctx, args),
        "applyStylePreset" => apply_style_preset_tool(ctx, name, args),
        _ => bail!("Unknown editing MCP tool `{name}`"),
    }
}

// ---------------------------------------------------------------------------
// Shared validation & geometry helpers
// ---------------------------------------------------------------------------

fn opt_finite(args: &Value, key: &str) -> Result<Option<f64>> {
    let Some(v) = args.get(key) else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    let n = v
        .as_f64()
        .ok_or_else(|| anyhow::anyhow!("`{key}` must be a number"))?;
    ensure!(n.is_finite(), "`{key}` must be finite");
    Ok(Some(n))
}

fn req_finite(args: &Value, key: &str) -> Result<f64> {
    opt_finite(args, key)?.ok_or_else(|| anyhow::anyhow!("missing required number `{key}`"))
}

fn require_id_alias<'a>(args: &'a Value, primary: &str, alias: &str) -> Result<&'a str> {
    args.get(primary)
        .or_else(|| args.get(alias))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required string argument `{primary}`"))
}

fn to_ms(sec: f64) -> f64 {
    (sec * 1000.0).round().max(0.0)
}

fn clip_roster(doc: &AxcutDocument) -> String {
    if doc.timeline.clips.is_empty() {
        return "The timeline has no clips.".to_owned();
    }
    let items: Vec<String> = doc
        .timeline
        .clips
        .iter()
        .map(|c| {
            if c.reason.is_empty() {
                c.id.clone()
            } else {
                format!("{} ({})", c.id, c.reason)
            }
        })
        .collect();
    format!("The timeline is: {}.", items.join(", "))
}

fn is_generated_asset_id(asset_id: &str) -> bool {
    asset_id.starts_with("ext:") || asset_id.starts_with("gen:")
}

/// Pure port of `src/lib/ai-edition/timeline/cut-breath.ts` (`breatheCut` & `mergeCloseCuts`).
pub(super) struct BreathWord {
    pub start_sec: f64,
    pub end_sec: f64,
    pub kept: bool,
}

pub(super) fn breathe_cut(start_sec: f64, end_sec: f64, words: &[BreathWord]) -> (f64, f64) {
    const CUT_BREATH_SEC: f64 = 0.07;
    const EPS: f64 = 1e-6;
    let spoken: Vec<&BreathWord> = words.iter().filter(|w| w.end_sec > w.start_sec).collect();
    let mut s = start_sec;
    let mut e = end_sec;

    let before = spoken
        .iter()
        .copied()
        .filter(|w| w.end_sec <= start_sec + EPS)
        .max_by(|a, b| a.end_sec.total_cmp(&b.end_sec));
    if let Some(b) = before.filter(|w| w.kept) {
        let gap_end = spoken
            .iter()
            .copied()
            .filter(|w| !std::ptr::eq(*w, b) && w.start_sec >= b.end_sec - EPS)
            .map(|w| w.start_sec)
            .fold(f64::INFINITY, f64::min);
        if gap_end >= start_sec - EPS {
            let target = (b.end_sec + CUT_BREATH_SEC).min((b.end_sec + gap_end) * 0.5);
            if target > s && target < end_sec {
                s = target;
            }
        }
    }

    let after = spoken
        .iter()
        .copied()
        .filter(|w| w.start_sec >= end_sec - EPS)
        .min_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    if let Some(a) = after.filter(|w| w.kept) {
        let gap_start = spoken
            .iter()
            .copied()
            .filter(|w| !std::ptr::eq(*w, a) && w.end_sec <= a.start_sec + EPS)
            .map(|w| w.end_sec)
            .fold(f64::NEG_INFINITY, f64::max);
        if gap_start <= end_sec + EPS {
            let target = (a.start_sec - CUT_BREATH_SEC).max((gap_start + a.start_sec) * 0.5);
            if target < e && target > start_sec {
                e = target;
            }
        }
    }

    if e > s { (s, e) } else { (start_sec, end_sec) }
}

pub(super) fn merge_close_cuts(
    start_sec: f64,
    end_sec: f64,
    neighbours: &[(f64, f64)],
    fps: f64,
) -> (f64, f64) {
    let eff_fps = if fps.is_finite() && fps > 0.0 { fps } else { 30.0 };
    let max_gap = 2.0 / eff_fps;
    let mut s = start_sec;
    let mut e = end_sec;
    for &(ns, ne) in neighbours {
        let gap_before = start_sec - ne;
        if gap_before > 0.0 && gap_before < max_gap {
            s = s.min(ne);
        }
        let gap_after = ns - end_sec;
        if gap_after > 0.0 && gap_after < max_gap {
            e = e.max(ns);
        }
    }
    (s, e)
}

fn zoom_level_for_scale(scale: f64) -> (Option<u8>, Option<f64>) {
    let rounded = (scale * 100.0).round() / 100.0;
    for d in 1u8..=6 {
        if (zoom_scale_for_depth(d) - rounded).abs() < 1e-6 {
            return (Some(d), None);
        }
    }
    (None, Some(rounded))
}

/// Deepest zoom scale a placed zoom region can take before blurring (`zoomScaleLimit`).
fn zoom_scale_limit_for_ids(doc: &AxcutDocument, region_ids: &[String]) -> f64 {
    let (out_w, out_h) = compute_export_dimensions(doc, "1080p", None);
    let scene = build_scene_description(
        doc,
        SceneOutput {
            width: out_w,
            height: out_h,
            fps: None,
        },
    );
    let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let mut limit = MAX_ZOOM_SCALE;
    for rid in region_ids {
        let Some(region) = doc.zoom_ranges.iter().find(|z| &z.id == rid) else {
            continue;
        };
        let pieces = project_regions_to_source(
            std::slice::from_ref(region),
            &visible,
            &doc.timeline.clips,
            &mut || String::new(),
        );
        for piece in pieces {
            let Some(ci) = piece.clip_index else {
                continue;
            };
            let Some(clip) = visible.get(ci) else {
                continue;
            };
            let Some(video) = doc
                .assets
                .iter()
                .find(|a| a.id == clip.asset_id)
                .and_then(|a| a.video.as_ref())
            else {
                continue;
            };
            if video.width == 0 || video.height == 0 {
                continue;
            }
            let rect = scene
                .layout
                .layout_by_clip
                .get(ci)
                .and_then(|l| l.as_ref().map(|r| r.screen_rect))
                .or(scene.layout.screen_rect);
            let Some(rect) = rect else {
                continue;
            };
            let (cw, ch) = match clip.crop_region {
                Some(c) => (c.width.clamp(0.01, 1.0), c.height.clamp(0.01, 1.0)),
                None => (1.0, 1.0),
            };
            let src_w = video.width as f64 * cw;
            let src_h = video.height as f64 * ch;
            let rest_mag = ((f64::from(rect.width) * f64::from(out_w)) / src_w)
                .max((f64::from(rect.height) * f64::from(out_h)) / src_h);
            if rest_mag > 0.0 {
                let s = ((MAX_SOURCE_MAGNIFICATION / rest_mag) * 100.0).floor() / 100.0;
                limit = limit.min(s.clamp(MIN_ZOOM_SCALE, MAX_ZOOM_SCALE));
            }
        }
    }
    limit
}

fn parse_rotation_preset_opt(args: &Value) -> Result<Option<Option<Rotation3DPreset>>> {
    let Some(v) = args.get("rotationPreset") else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(Some(None));
    }
    let s = v
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("`rotationPreset` must be a string"))?;
    match s {
        "none" => Ok(Some(None)),
        "left" | "iso" => Ok(Some(Some(Rotation3DPreset::Left))),
        "right" => Ok(Some(Some(Rotation3DPreset::Right))),
        "orbit" => Ok(Some(Some(Rotation3DPreset::Orbit))),
        other => bail!("invalid `rotationPreset` `{other}`; expected none, left, right, or orbit"),
    }
}

fn parse_focus_mode_opt(args: &Value) -> Result<Option<ZoomFocusMode>> {
    let Some(v) = args.get("focusMode") else {
        return Ok(None);
    };
    let s = v
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("`focusMode` must be a string"))?;
    match s {
        "manual" => Ok(Some(ZoomFocusMode::Manual)),
        "auto" => Ok(Some(ZoomFocusMode::Auto)),
        other => bail!("invalid `focusMode` `{other}`; expected manual or auto"),
    }
}

fn parse_focus_arg(args: &Value, default_focus: Option<ZoomFocus>) -> Result<Option<ZoomFocus>> {
    if let Some(fobj) = args.get("focus") {
        let obj = fobj
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("`focus` must be an object with cx and cy"))?;
        let cx = obj
            .get("cx")
            .and_then(Value::as_f64)
            .ok_or_else(|| anyhow::anyhow!("`focus.cx` must be a number"))?;
        let cy = obj
            .get("cy")
            .and_then(Value::as_f64)
            .ok_or_else(|| anyhow::anyhow!("`focus.cy` must be a number"))?;
        ensure!(
            cx.is_finite() && cy.is_finite() && (0.0..=1.0).contains(&cx) && (0.0..=1.0).contains(&cy),
            "`focus` coordinates must be in [0, 1]"
        );
        return Ok(Some(ZoomFocus { cx, cy }));
    }
    let cx = opt_finite(args, "cx")?;
    let cy = opt_finite(args, "cy")?;
    if cx.is_none() && cy.is_none() {
        return Ok(None);
    }
    let base = default_focus.unwrap_or(ZoomFocus { cx: 0.5, cy: 0.5 });
    let cx = cx.unwrap_or(base.cx);
    let cy = cy.unwrap_or(base.cy);
    ensure!(
        (0.0..=1.0).contains(&cx) && (0.0..=1.0).contains(&cy),
        "`cx` and `cy` must be in [0, 1]"
    );
    Ok(Some(ZoomFocus { cx, cy }))
}

fn parse_span_sec_or_ms(args: &Value) -> Result<(f64, f64)> {
    let has_sec = args.get("startSec").is_some() || args.get("endSec").is_some();
    let has_ms = args.get("startMs").is_some() || args.get("endMs").is_some();
    let (s, e) = if has_sec {
        (req_finite(args, "startSec")?, req_finite(args, "endSec")?)
    } else if has_ms {
        (
            req_finite(args, "startMs")? / 1000.0,
            req_finite(args, "endMs")? / 1000.0,
        )
    } else {
        bail!("missing required span (`startSec`/`endSec` or `startMs`/`endMs`)");
    };
    ensure!(s >= 0.0 && e >= 0.0, "span boundaries must be non-negative");
    let (lo, hi) = if s <= e { (s, e) } else { (e, s) };
    ensure!(hi > lo, "span must have positive duration ([{lo}, {hi}])");
    Ok((lo, hi))
}

fn covers_no_clip_err(kind: &str, start_sec: f64, end_sec: f64, doc: &AxcutDocument) -> anyhow::Error {
    let end = total_virtual_duration(&doc.timeline.clips);
    anyhow::anyhow!(
        "The span {start_sec:.2}–{end_sec:.2} s covers no clip, so no {kind} was placed. The edited timeline runs 0.00–{end:.2} s."
    )
}

// ---------------------------------------------------------------------------
// 1. Zooms: addZooms, addAutoZooms, setZoom
// ---------------------------------------------------------------------------

fn apply_single_zoom(doc: &mut AxcutDocument, entry: &Value) -> Result<Value> {
    let before = doc.clone();
    if entry.get("depth").is_some() && entry.get("customScale").is_some() {
        bail!("Pass depth or customScale, not both: they set the same zoom level.");
    }
    let (start_sec, end_sec) = parse_span_sec_or_ms(entry)?;
    let start_ms = to_ms(start_sec);
    let end_ms = to_ms(end_sec);

    let depth_arg = match entry.get("depth") {
        Some(v) => {
            let d = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("`depth` must be an integer 1..=6"))?;
            ensure!((1..=6).contains(&d), "`depth` must be between 1 and 6");
            Some(d as u8)
        }
        None => None,
    };
    let custom_scale_arg = match opt_finite(entry, "customScale")? {
        Some(s) => {
            ensure!(
                (MIN_ZOOM_SCALE..=MAX_ZOOM_SCALE).contains(&s),
                "`customScale` must be between {MIN_ZOOM_SCALE} and {MAX_ZOOM_SCALE}"
            );
            Some(s)
        }
        None => None,
    };

    let (depth, custom_scale) = if let Some(cs) = custom_scale_arg {
        match zoom_level_for_scale(cs) {
            (Some(d), None) => (d, None),
            (_, Some(s)) => (3, Some(s)),
            _ => (3, None),
        }
    } else {
        (depth_arg.unwrap_or(3), None)
    };

    let focus = parse_focus_arg(entry, None)?.unwrap_or(ZoomFocus { cx: 0.5, cy: 0.5 });
    let focus_mode = parse_focus_mode_opt(entry)?.unwrap_or(ZoomFocusMode::Manual);
    let rotation_preset = parse_rotation_preset_opt(entry)?.flatten();
    let hide_cursor = entry
        .get("hideCursor")
        .and_then(Value::as_bool)
        .filter(|&b| b);

    let zoom_id = next_unique_id("zoom");
    let mut zoom = AxcutZoomRegion {
        id: zoom_id.clone(),
        start_ms,
        end_ms,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        depth,
        focus,
        focus_mode: Some(focus_mode),
        rotation_preset: None,
        custom_scale,
        source: Some(ZoomSource::Manual),
        hide_cursor,
    };
    if let Some(rp) = rotation_preset {
        apply_zoom_rotation_preset(&mut zoom, Some(rp));
        if entry.get("focusMode").is_some() {
            zoom.focus_mode = Some(focus_mode);
        }
    }

    let placed = pills::region_fragments(
        &doc.timeline.clips,
        &zoom,
        SpanBounds {
            start: start_ms / 1000.0,
            end: end_ms / 1000.0,
        },
    );
    if placed.is_empty() {
        return Err(covers_no_clip_err("zoom", start_sec, end_sec, doc));
    }

    let placed_ids: Vec<String> = placed.iter().map(|z| z.id.clone()).collect();
    let landed_start_sec = placed
        .iter()
        .map(|z| z.start_ms)
        .fold(f64::INFINITY, f64::min)
        / 1000.0;
    let landed_end_sec = placed
        .iter()
        .map(|z| z.end_ms)
        .fold(0.0_f64, f64::max)
        / 1000.0;

    doc.zoom_ranges.extend(placed);
    if let Some(cs) = custom_scale_arg {
        let scale = (cs * 100.0).round() / 100.0;
        let limit = zoom_scale_limit_for_ids(doc, &placed_ids);
        if scale > limit + 1e-9 {
            *doc = before;
            bail!(
                "The zoom was NOT written: customScale {scale} is deeper than this clip takes ({limit}× at most), past which its recording blurs. Pick {limit} or less."
            );
        }
    }

    let rendered_scale = effective_zoom_scale(depth, custom_scale);
    let mut out = Map::new();
    out.insert("zoomId".into(), json!(placed_ids[0]));
    out.insert("ids".into(), json!(placed_ids));
    out.insert("startSec".into(), json!(round3(landed_start_sec)));
    out.insert("endSec".into(), json!(round3(landed_end_sec)));
    out.insert("depth".into(), json!(depth));
    out.insert("renderedScale".into(), json!(rendered_scale));
    if let Some(cs) = custom_scale {
        out.insert("customScale".into(), json!(cs));
    }
    if let Some(rp) = zoom.rotation_preset {
        out.insert("rotationPreset".into(), serde_json::to_value(rp)?);
    }
    out.insert("focus".into(), json!(zoom.focus));
    out.insert(
        "focusMode".into(),
        serde_json::to_value(if doc.auto_focus_all() {
            ZoomFocusMode::Auto
        } else {
            zoom.focus_mode.unwrap_or(ZoomFocusMode::Manual)
        })?,
    );
    if zoom.hide_cursor == Some(true) {
        out.insert("hideCursor".into(), json!(true));
    }
    if (landed_start_sec - start_sec).abs() > 0.001 || (landed_end_sec - end_sec).abs() > 0.001 {
        out.insert("clamped".into(), json!(true));
        out.insert("requestedStartSec".into(), json!(start_sec));
        out.insert("requestedEndSec".into(), json!(end_sec));
    }
    if let Some(cuts) = cut_transitions_report(&before, doc) {
        out.insert("cutTransitions".into(), cuts);
    }
    Ok(Value::Object(out))
}

fn add_zooms(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let items = args
        .get("zooms")
        .or_else(|| args.get("regions"))
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| anyhow::anyhow!("`zooms` (or `regions`) must be a non-empty array"))?
        .clone();

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let mut applied = Vec::new();
        let mut refused = Vec::new();
        let mut results = Vec::new();
        for (index, item) in items.iter().enumerate() {
            match apply_single_zoom(doc, item) {
                Ok(mut payload) => {
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert("index".into(), json!(index));
                    }
                    let mut entry_res = payload.clone();
                    if let Some(obj) = entry_res.as_object_mut() {
                        obj.insert("ok".into(), json!(true));
                    }
                    applied.push(payload);
                    results.push(entry_res);
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    refused.push(json!({ "index": index, "error": msg }));
                    results.push(json!({ "index": index, "ok": false, "error": msg }));
                }
            }
        }
        if applied.is_empty() {
            let reasons: Vec<String> = refused
                .iter()
                .map(|r| format!("[{}] {}", r["index"], r["error"].as_str().unwrap_or("")))
                .collect();
            bail!("No zoom was added. {} Nothing was modified.", reasons.join(" | "));
        }
        let mut out = Map::new();
        out.insert("requested".into(), json!(items.len()));
        out.insert("appliedCount".into(), json!(applied.len()));
        out.insert("refusedCount".into(), json!(refused.len()));
        out.insert("applied".into(), Value::Array(applied));
        if !refused.is_empty() {
            out.insert("refused".into(), Value::Array(refused));
        }
        out.insert("results".into(), Value::Array(results));
        Ok(Value::Object(out))
    })
}

/// Deterministic click-clustered auto-zoom planner matching `crates/openscreen-app/src/auto_zoom.rs`.
pub(super) fn plan_auto_zooms_for_clip(
    raw_samples: &[CursorSidecarSample],
    clip: &AxcutClip,
) -> Vec<AxcutZoomRegion> {
    const OPENING_WIDE_MS: f64 = 2500.0;
    const CLOSING_WIDE_MS: f64 = 1000.0;
    const STOP_CLICK_GUARD_MS: f64 = 1000.0;
    const SHOT_MERGE_GAP_MS: f64 = 3000.0;
    const SHOT_LEAD_MS: f64 = 500.0;
    const SHOT_TAIL_MS: f64 = 1500.0;
    const MIN_SHOT_HOLD_MS: f64 = 1800.0;
    const MIN_WIDE_BETWEEN_MS: f64 = 1500.0;
    const SHOT_FIT_MARGIN: f64 = 0.12;
    const UNRELEASED_PRESS_GRACE_MS: f64 = 150.0;

    fn depth_scale(d: u8) -> f64 {
        match d {
            1 => 1.25,
            2 => 1.5,
            3 => 1.8,
            _ => 1.5,
        }
    }
    fn ramp_ms(d: u8) -> f64 {
        (360.0 + (depth_scale(d) - 1.0) * 240.0).round()
    }
    fn fit_depth(min_x: f64, max_x: f64, min_y: f64, max_y: f64) -> Option<u8> {
        let size = (max_x - min_x).max(max_y - min_y) + 2.0 * SHOT_FIT_MARGIN;
        [1u8, 2, 3].into_iter().rfind(|&d| depth_scale(d) * size <= 1.0)
    }

    let clip_src_start_ms = clip.source_start_sec * 1000.0;
    let clip_src_end_ms = clip.resolved_source_end_sec() * 1000.0;
    let clip_dur_ms = (clip_src_end_ms - clip_src_start_ms)
        .max((clip.timeline_end_sec - clip.timeline_start_sec) * 1000.0);
    if clip_dur_ms < OPENING_WIDE_MS + MIN_SHOT_HOLD_MS + CLOSING_WIDE_MS {
        return Vec::new();
    }

    let mut samples: Vec<CursorSidecarSample> = raw_samples
        .iter()
        .filter(|s| {
            s.time_ms.is_finite()
                && s.cx.is_finite()
                && s.cy.is_finite()
                && s.time_ms >= clip_src_start_ms
                && s.time_ms <= clip_src_start_ms + clip_dur_ms
        })
        .cloned()
        .map(|mut s| {
            s.time_ms = (s.time_ms - clip_src_start_ms).clamp(0.0, clip_dur_ms);
            s.cx = s.cx.clamp(0.0, 1.0);
            s.cy = s.cy.clamp(0.0, 1.0);
            s
        })
        .collect();
    samples.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
    if samples.is_empty() {
        return Vec::new();
    }

    let ignore_from_ms = (clip_dur_ms - STOP_CLICK_GUARD_MS).max(0.0);
    let mut clicks: Vec<(f64, f64, f64)> = Vec::new();
    let mut pending: Option<CursorSidecarSample> = None;
    let mut hidden_at: Option<f64> = None;

    let mut finish_press = |released: bool,
                            pending: &mut Option<CursorSidecarSample>,
                            hidden_at: &mut Option<f64>| {
        if let Some(p) = pending.take() {
            let hidden_during = hidden_at
                .is_some_and(|ht| released || (ht - p.time_ms) <= UNRELEASED_PRESS_GRACE_MS);
            if !hidden_during && p.time_ms < ignore_from_ms {
                clicks.push((p.time_ms, p.cx, p.cy));
            }
        }
        *hidden_at = None;
    };

    for s in &samples {
        let itype = s.interaction_type.as_deref().unwrap_or("");
        if matches!(
            itype,
            "click" | "double-click" | "right-click" | "middle-click"
        ) {
            finish_press(false, &mut pending, &mut hidden_at);
            pending = if s.visible == Some(false) {
                None
            } else {
                Some(s.clone())
            };
        } else if itype == "mouseup" {
            finish_press(true, &mut pending, &mut hidden_at);
        } else if pending.is_some() && s.visible == Some(false) && hidden_at.is_none() {
            hidden_at = Some(s.time_ms);
        }
    }
    finish_press(false, &mut pending, &mut hidden_at);
    if clicks.is_empty() {
        return Vec::new();
    }

    struct Group {
        times: Vec<f64>,
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
    }
    let mut groups: Vec<Group> = Vec::new();
    for &(t, cx, cy) in &clicks {
        if let Some(last) = groups.last_mut() {
            if t - *last.times.last().unwrap_or(&t) <= SHOT_MERGE_GAP_MS {
                let nmin_x = last.min_x.min(cx);
                let nmax_x = last.max_x.max(cx);
                let nmin_y = last.min_y.min(cy);
                let nmax_y = last.max_y.max(cy);
                if fit_depth(nmin_x, nmax_x, nmin_y, nmax_y).is_some() {
                    last.times.push(t);
                    last.min_x = nmin_x;
                    last.max_x = nmax_x;
                    last.min_y = nmin_y;
                    last.max_y = nmax_y;
                    continue;
                }
            }
        }
        groups.push(Group {
            times: vec![t],
            min_x: cx,
            max_x: cx,
            min_y: cy,
            max_y: cy,
        });
    }

    #[derive(Clone)]
    struct Shot {
        start: f64,
        end: f64,
        depth: u8,
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
        clicks: usize,
    }
    let mut shots: Vec<Shot> = Vec::new();
    let wide_from_ms = (clip_dur_ms - CLOSING_WIDE_MS).max(OPENING_WIDE_MS);
    for g in groups {
        let depth = fit_depth(g.min_x, g.max_x, g.min_y, g.max_y).unwrap_or(1);
        let ramp = ramp_ms(depth);
        let earliest = (OPENING_WIDE_MS + ramp).ceil().max(0.0);
        let latest = (wide_from_ms - ramp).floor().min(clip_dur_ms);
        let first = g.times[0];
        let last = *g.times.last().unwrap_or(&first);
        let start = (first - SHOT_LEAD_MS)
            .round()
            .min(latest - MIN_SHOT_HOLD_MS)
            .max(earliest);
        let end = (last + SHOT_TAIL_MS)
            .round()
            .max(start + MIN_SHOT_HOLD_MS)
            .min(latest);
        if end - start < MIN_SHOT_HOLD_MS {
            continue;
        }
        if !g.times.iter().any(|&t| t >= start && t <= end) {
            continue;
        }
        shots.push(Shot {
            start,
            end,
            depth,
            min_x: g.min_x,
            max_x: g.max_x,
            min_y: g.min_y,
            max_y: g.max_y,
            clicks: g.times.len(),
        });
    }

    let mut i = 0;
    while i + 1 < shots.len() {
        let gap = shots[i + 1].start
            - shots[i].end
            - ramp_ms(shots[i].depth)
            - ramp_ms(shots[i + 1].depth);
        if gap < MIN_WIDE_BETWEEN_MS {
            let nmin_x = shots[i].min_x.min(shots[i + 1].min_x);
            let nmax_x = shots[i].max_x.max(shots[i + 1].max_x);
            let nmin_y = shots[i].min_y.min(shots[i + 1].min_y);
            let nmax_y = shots[i].max_y.max(shots[i + 1].max_y);
            if let Some(merged_depth) = fit_depth(nmin_x, nmax_x, nmin_y, nmax_y) {
                shots[i].end = shots[i + 1].end;
                shots[i].depth = merged_depth;
                shots[i].min_x = nmin_x;
                shots[i].max_x = nmax_x;
                shots[i].min_y = nmin_y;
                shots[i].max_y = nmax_y;
                shots[i].clicks += shots[i + 1].clicks;
                shots.remove(i + 1);
            } else if shots[i + 1].clicks > shots[i].clicks {
                shots.remove(i);
            } else {
                shots.remove(i + 1);
            }
        } else {
            i += 1;
        }
    }

    let turned = clip.rotation == Some(180);
    shots
        .into_iter()
        .map(|s| {
            let mut cx = ((s.min_x + s.max_x) * 0.5).clamp(0.05, 0.95);
            let mut cy = ((s.min_y + s.max_y) * 0.5).clamp(0.05, 0.95);
            if turned {
                cx = 1.0 - cx;
                cy = 1.0 - cy;
            }
            let tl_start_ms = (clip.timeline_start_sec * 1000.0 + s.start).round();
            let tl_end_ms = (clip.timeline_start_sec * 1000.0 + s.end).round();
            AxcutZoomRegion {
                id: next_unique_id("zoom"),
                start_ms: tl_start_ms,
                end_ms: tl_end_ms,
                clip_id: Some(clip.id.clone()),
                source_start_sec: Some(clip.source_start_sec + s.start / 1000.0),
                source_end_sec: Some(clip.source_start_sec + s.end / 1000.0),
                depth: s.depth,
                focus: ZoomFocus { cx, cy },
                focus_mode: Some(ZoomFocusMode::Auto),
                rotation_preset: None,
                custom_scale: None,
                source: Some(ZoomSource::Auto),
                hide_cursor: None,
            }
        })
        .collect()
}

fn add_auto_zooms(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        if doc.timeline.clips.is_empty() {
            bail!("The timeline has no clips, so there is nothing to zoom on.");
        }
        let before = doc.clone();

        let mut seen_assets = HashSet::new();
        let mut telemetry = Vec::new();
        let mut samples_by_asset: HashMap<String, Vec<CursorSidecarSample>> = HashMap::new();

        for clip in &doc.timeline.clips {
            if !seen_assets.insert(clip.asset_id.clone()) {
                continue;
            }
            let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
                telemetry.push(json!({ "assetId": clip.asset_id, "status": "unavailable" }));
                continue;
            };
            if asset.kind != AssetKind::Video {
                continue;
            }
            match probe_cursor_sidecar(asset) {
                CursorProbeResult::Ok { samples } => {
                    telemetry.push(json!({ "assetId": asset.id, "status": "ok" }));
                    samples_by_asset.insert(asset.id.clone(), samples);
                }
                CursorProbeResult::NoSidecar => {
                    telemetry.push(json!({ "assetId": asset.id, "status": "no-sidecar" }));
                }
                CursorProbeResult::Unavailable => {
                    telemetry.push(json!({ "assetId": asset.id, "status": "unavailable" }));
                }
            }
        }

        if !telemetry.is_empty()
            && telemetry
                .iter()
                .all(|t| t["status"].as_str() == Some("unavailable"))
        {
            bail!(
                "The recorded clicks could not be read from here, so no zoom was planned. This says nothing about whether the recording has any."
            );
        }

        let mut planned: Vec<AxcutZoomRegion> = Vec::new();
        for clip in &doc.timeline.clips {
            if let Some(samples) = samples_by_asset.get(&clip.asset_id) {
                let sidecar_path = doc
                    .assets
                    .iter()
                    .find(|a| a.id == clip.asset_id)
                    .and_then(|a| {
                        let direct = PathBuf::from(format!("{}.cursor.json", a.original_path));
                        if direct.is_file() {
                            return Some(direct);
                        }
                        let p = std::path::Path::new(&a.original_path);
                        let alt = p
                            .parent()?
                            .join(format!("{}.cursor.json", p.file_stem()?.to_str()?));
                        alt.is_file().then_some(alt)
                    });
                if let (Some(perception), Some(cpath)) = (ctx.perception.as_deref(), sidecar_path) {
                    let clip_dur_ms = ((clip.resolved_source_end_sec() - clip.source_start_sec)
                        .max(clip.timeline_end_sec - clip.timeline_start_sec))
                        * 1000.0;
                    planned.extend(perception.plan_auto_zooms_for_clip(
                        &cpath,
                        clip_dur_ms,
                        &clip.id,
                        clip.timeline_start_sec,
                        clip.source_start_sec,
                    ));
                } else {
                    planned.extend(plan_auto_zooms_for_clip(samples, clip));
                }
            }
        }

        // Keep clear of existing zooms and previously accepted planned zooms.
        let mut added_zooms: Vec<AxcutZoomRegion> = Vec::new();
        for cand in planned {
            let overlaps = doc
                .zoom_ranges
                .iter()
                .chain(added_zooms.iter())
                .any(|z| z.start_ms < cand.end_ms && z.end_ms > cand.start_ms);
            if !overlaps {
                added_zooms.push(cand);
            }
        }

        doc.zoom_ranges.extend(added_zooms.iter().cloned());
        let zooms_json: Vec<Value> = added_zooms
            .iter()
            .map(|z| {
                json!({
                    "id": z.id,
                    "startSec": round_sec_from_ms(z.start_ms),
                    "endSec": round_sec_from_ms(z.end_ms),
                    "depth": z.depth,
                    "renderedScale": effective_zoom_scale(z.depth, z.custom_scale),
                    "focus": z.focus,
                })
            })
            .collect();

        let mut out = Map::new();
        out.insert("added".into(), json!(zooms_json.len()));
        out.insert("zooms".into(), Value::Array(zooms_json));
        out.insert("telemetry".into(), Value::Array(telemetry));
        if added_zooms.is_empty() {
            out.insert(
                "note".into(),
                json!("No click on the timeline calls for a new zoom: none was recorded, each one is already under a zoom, or they fall in the opening/closing guard."),
            );
        } else if let Some(cuts) = cut_transitions_report(&before, doc) {
            out.insert("cutTransitions".into(), cuts);
        }
        Ok(Value::Object(out))
    })
}

fn set_zoom(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let zoom_id = require_id_alias(args, "id", "zoomId")?.to_owned();
    if args.get("depth").is_some() && args.get("customScale").is_some() {
        bail!("Pass depth or customScale, not both: they set the same zoom level.");
    }

    let start_sec = match (opt_finite(args, "startSec")?, opt_finite(args, "startMs")?) {
        (Some(s), _) => Some(s),
        (None, Some(ms)) => Some(ms / 1000.0),
        _ => None,
    };
    let end_sec = match (opt_finite(args, "endSec")?, opt_finite(args, "endMs")?) {
        (Some(e), _) => Some(e),
        (None, Some(ms)) => Some(ms / 1000.0),
        _ => None,
    };
    let depth_arg = match args.get("depth") {
        Some(v) => {
            let d = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("`depth` must be an integer 1..=6"))?;
            ensure!((1..=6).contains(&d), "`depth` must be between 1 and 6");
            Some(d as u8)
        }
        None => None,
    };
    let custom_scale_arg = match opt_finite(args, "customScale")? {
        Some(s) => {
            ensure!(
                (MIN_ZOOM_SCALE..=MAX_ZOOM_SCALE).contains(&s),
                "`customScale` must be between {MIN_ZOOM_SCALE} and {MAX_ZOOM_SCALE}"
            );
            Some(s)
        }
        None => None,
    };
    let focus_mode_arg = parse_focus_mode_opt(args)?;
    let rotation_preset_arg = parse_rotation_preset_opt(args)?;
    let hide_cursor_arg = args.get("hideCursor").and_then(Value::as_bool);

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let before = doc.clone();
        let groups = pills::region_pills(&doc.zoom_ranges);
        let Some(pill) = groups.iter().find(|p| p.ids.iter().any(|x| x == &zoom_id)) else {
            bail!("Unknown zoom: {zoom_id}");
        };
        let pill_ids: HashSet<String> = pill.ids.iter().cloned().collect();
        let focus_arg = parse_focus_arg(args, Some(pill.member.focus))?;

        let new_start_sec = start_sec.unwrap_or(pill.start);
        let new_end_sec = end_sec.unwrap_or(pill.end);
        let (lo_sec, hi_sec) = if new_start_sec <= new_end_sec {
            (new_start_sec, new_end_sec)
        } else {
            (new_end_sec, new_start_sec)
        };
        ensure!(
            lo_sec >= 0.0 && hi_sec > lo_sec,
            "invalid zoom range [{lo_sec}, {hi_sec}]"
        );

        // Refuse if the requested span would run into another zoom pill (v2.5 `refuseIfBlocked`).
        if start_sec.is_some() || end_sec.is_some() {
            if let Some(wall) = groups.iter().find(|other| {
                !other.ids.iter().any(|x| x == &zoom_id)
                    && (other.end <= pill.start + 1e-6 || other.start >= pill.end - 1e-6)
                    && other.start < hi_sec - 1e-6
                    && other.end > lo_sec + 1e-6
            }) {
                bail!(
                    "The zoom was NOT changed: {lo_sec:.2}–{hi_sec:.2} s would run into zoom {} at {:.2}–{:.2} s, and two zooms cannot overlap.",
                    wall.ids[0],
                    wall.start,
                    wall.end
                );
            }
        }

        let cleared_custom_scale = depth_arg.is_some()
            && doc
                .zoom_ranges
                .iter()
                .any(|z| pill_ids.contains(&z.id) && z.custom_scale.is_some());

        let mut template = pill.member.clone();
        template.id = pill.ids[0].clone();
        if let Some(d) = depth_arg {
            template.depth = d;
            template.custom_scale = None;
        }
        if let Some(cs) = custom_scale_arg {
            match zoom_level_for_scale(cs) {
                (Some(d), None) => {
                    template.depth = d;
                    template.custom_scale = None;
                }
                (_, Some(s)) => {
                    template.custom_scale = Some(s);
                }
                _ => {}
            }
        }
        if let Some(f) = focus_arg {
            template.focus = f;
        }
        if let Some(rp_opt) = rotation_preset_arg {
            apply_zoom_rotation_preset(&mut template, rp_opt);
        }
        if let Some(fm) = focus_mode_arg {
            template.focus_mode = Some(fm);
        }
        if let Some(hc) = hide_cursor_arg {
            template.hide_cursor = hc.then_some(true);
        }

        let start_ms = to_ms(lo_sec);
        let end_ms = to_ms(hi_sec);
        template.start_ms = start_ms;
        template.end_ms = end_ms;

        let parts = pills::region_fragments(
            &doc.timeline.clips,
            &template,
            SpanBounds {
                start: start_ms / 1000.0,
                end: end_ms / 1000.0,
            },
        );
        if parts.is_empty() {
            return Err(covers_no_clip_err("zoom", lo_sec, hi_sec, doc));
        }

        let landed_ids: Vec<String> = parts.iter().map(|z| z.id.clone()).collect();
        let landed_start_sec = parts
            .iter()
            .map(|z| z.start_ms)
            .fold(f64::INFINITY, f64::min)
            / 1000.0;
        let landed_end_sec = parts
            .iter()
            .map(|z| z.end_ms)
            .fold(0.0_f64, f64::max)
            / 1000.0;

        let anchor_id = pill.ids[0].clone();
        let old = std::mem::take(&mut doc.zoom_ranges);
        let mut pending = Some(parts);
        for z in old {
            if z.id == anchor_id {
                if let Some(rep) = pending.take() {
                    doc.zoom_ranges.extend(rep);
                }
            } else if !pill_ids.contains(&z.id) {
                doc.zoom_ranges.push(z);
            }
        }

        if let Some(cs) = custom_scale_arg {
            let scale = (cs * 100.0).round() / 100.0;
            let limit = zoom_scale_limit_for_ids(doc, &landed_ids);
            if scale > limit + 1e-9 {
                *doc = before;
                bail!(
                    "The zoom was NOT written: customScale {scale} is deeper than this clip takes ({limit}× at most), past which its recording blurs. Pick {limit} or less."
                );
            }
        }

        let final_zoom = doc
            .zoom_ranges
            .iter()
            .find(|z| z.id == landed_ids[0])
            .cloned()
            .unwrap_or(template);
        let rendered_scale = effective_zoom_scale(final_zoom.depth, final_zoom.custom_scale);

        let mut out = Map::new();
        out.insert("zoomId".into(), json!(final_zoom.id));
        out.insert("id".into(), json!(final_zoom.id));
        out.insert("ids".into(), json!(landed_ids));
        out.insert("startSec".into(), json!(round3(landed_start_sec)));
        out.insert("endSec".into(), json!(round3(landed_end_sec)));
        out.insert("depth".into(), json!(final_zoom.depth));
        out.insert("renderedScale".into(), json!(rendered_scale));
        if let Some(cs) = final_zoom.custom_scale {
            out.insert("customScale".into(), json!(cs));
        }
        if cleared_custom_scale {
            out.insert("clearedCustomScale".into(), json!(true));
        }
        if let Some(rp) = final_zoom.rotation_preset {
            out.insert("rotationPreset".into(), serde_json::to_value(rp)?);
        }
        out.insert("focus".into(), json!(final_zoom.focus));
        out.insert(
            "focusMode".into(),
            serde_json::to_value(if doc.auto_focus_all() {
                ZoomFocusMode::Auto
            } else {
                final_zoom.focus_mode.unwrap_or(ZoomFocusMode::Manual)
            })?,
        );
        if final_zoom.hide_cursor == Some(true) {
            out.insert("hideCursor".into(), json!(true));
        }
        if let Some(cuts) = cut_transitions_report(&before, doc) {
            out.insert("cutTransitions".into(), cuts);
        }
        Ok(Value::Object(out))
    })
}

// ---------------------------------------------------------------------------
// 2. Trims: addTrims, setTrim
// ---------------------------------------------------------------------------

pub(super) fn apply_single_trim_source(doc: &mut AxcutDocument, entry: &Value) -> Result<Value> {
    let before = doc.clone();
    let s = req_finite(entry, "startSec")?;
    let e = req_finite(entry, "endSec")?;
    ensure!(s >= 0.0 && e >= 0.0, "trim bounds must be non-negative");
    let (mut start_sec, mut end_sec) = if s <= e { (s, e) } else { (e, s) };
    ensure!(end_sec > start_sec, "trim range [{start_sec}, {end_sec}] must have positive duration");

    let asset_id = entry
        .get("assetId")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| doc.project.primary_asset_id.clone())
        .or_else(|| doc.assets.first().map(|a| a.id.clone()))
        .ok_or_else(|| anyhow::anyhow!("Project has no assets — nothing to trim."))?;
    ensure!(
        doc.assets.iter().any(|a| a.id == asset_id),
        "Unknown asset: {asset_id}"
    );

    let covering: Vec<&AxcutClip> = doc
        .timeline
        .clips
        .iter()
        .filter(|c| {
            let c_end = c.source_end_sec.unwrap_or(f64::INFINITY);
            c.asset_id == asset_id && end_sec > c.source_start_sec && start_sec < c_end
        })
        .collect();

    let mut clip_id = entry
        .get("clipId")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned);
    if let Some(ref cid) = clip_id {
        let Some(target) = doc.timeline.clips.iter().find(|c| &c.id == cid) else {
            bail!("Unknown clip: {cid}");
        };
        ensure!(
            target.asset_id == asset_id,
            "Clip {cid} does not use asset {asset_id}."
        );
    } else if covering.len() == 1 {
        clip_id = Some(covering[0].id.clone());
    } else if covering.len() > 1 {
        let ids: Vec<&str> = covering.iter().map(|c| c.id.as_str()).collect();
        bail!(
            "{} clips use asset {asset_id} over {start_sec:.2}–{end_sec:.2} s ({}). Pass clipId to say which one to trim.",
            covering.len(),
            ids.join(", ")
        );
    }

    let clip = clip_id
        .as_deref()
        .and_then(|cid| doc.timeline.clips.iter().find(|c| c.id == cid));
    let siblings: Vec<(f64, f64)> = doc
        .timeline
        .trim_ranges
        .iter()
        .filter(|t| match clip {
            Some(c) => trim_applies_to_clip(t, c),
            None => t.asset_id == asset_id,
        })
        .map(|t| (t.start_sec, t.end_sec))
        .collect();

    let transcript = doc
        .transcripts
        .iter()
        .find(|t| t.asset_id == asset_id)
        .or_else(|| doc.transcript.as_ref().filter(|t| t.asset_id == asset_id));
    if let Some(tr) = transcript {
        let words: Vec<BreathWord> = tr
            .words
            .iter()
            .filter(|w| w.source != Some(WordSource::Synth))
            .map(|w| {
                let mid = (w.start_sec + w.end_sec) * 0.5;
                let in_clip = clip.is_none_or(|c| {
                    mid >= c.source_start_sec && mid < c.source_end_sec.unwrap_or(f64::INFINITY)
                });
                let cut = siblings.iter().any(|&(ts, te)| mid >= ts && mid < te);
                BreathWord {
                    start_sec: w.start_sec,
                    end_sec: w.end_sec,
                    kept: in_clip && !cut,
                }
            })
            .collect();
        (start_sec, end_sec) = breathe_cut(start_sec, end_sec, &words);
    }
    let fps = doc
        .assets
        .iter()
        .find(|a| a.id == asset_id)
        .and_then(|a| a.video.as_ref())
        .map_or(0.0, |v| v.fps);
    (start_sec, end_sec) = merge_close_cuts(start_sec, end_sec, &siblings, fps);

    let reason = entry
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let trim_id = next_unique_id("trim");
    doc.timeline.trim_ranges.push(AxcutTrimRange {
        id: trim_id.clone(),
        asset_id: asset_id.clone(),
        clip_id: clip_id.clone(),
        start_sec,
        end_sec,
        reason,
        origin: RegionOrigin::Agent,
    });

    let mut out = Map::new();
    out.insert("trimRangeId".into(), json!(trim_id));
    out.insert("trimId".into(), json!(trim_id));
    out.insert("assetId".into(), json!(asset_id));
    if let Some(cid) = clip_id {
        out.insert("clipId".into(), json!(cid));
    }
    out.insert("startSec".into(), json!(start_sec));
    out.insert("endSec".into(), json!(end_sec));
    if let Some(cuts) = cut_transitions_report(&before, doc) {
        out.insert("cutTransitions".into(), cuts);
    }
    Ok(Value::Object(out))
}

fn add_trims(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let items = args
        .get("trims")
        .or_else(|| args.get("ranges"))
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| anyhow::anyhow!("`trims` (or `ranges`) must be a non-empty array"))?
        .clone();

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let mut applied = Vec::new();
        let mut refused = Vec::new();
        let mut results = Vec::new();
        for (index, item) in items.iter().enumerate() {
            match apply_single_trim_source(doc, item) {
                Ok(mut payload) => {
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert("index".into(), json!(index));
                    }
                    let mut entry_res = payload.clone();
                    if let Some(obj) = entry_res.as_object_mut() {
                        obj.insert("ok".into(), json!(true));
                    }
                    applied.push(payload);
                    results.push(entry_res);
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    refused.push(json!({ "index": index, "error": msg }));
                    results.push(json!({ "index": index, "ok": false, "error": msg }));
                }
            }
        }
        if applied.is_empty() {
            let reasons: Vec<String> = refused
                .iter()
                .map(|r| format!("[{}] {}", r["index"], r["error"].as_str().unwrap_or("")))
                .collect();
            bail!("No trim was added. {} Nothing was modified.", reasons.join(" | "));
        }
        let mut out = Map::new();
        out.insert("requested".into(), json!(items.len()));
        out.insert("appliedCount".into(), json!(applied.len()));
        out.insert("refusedCount".into(), json!(refused.len()));
        out.insert("applied".into(), Value::Array(applied));
        if !refused.is_empty() {
            out.insert("refused".into(), Value::Array(refused));
        }
        out.insert("results".into(), Value::Array(results));
        Ok(Value::Object(out))
    })
}

fn set_trim(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let trim_id = require_id_alias(args, "id", "trimRangeId")?.to_owned();
    let s = req_finite(args, "startSec")?;
    let e = req_finite(args, "endSec")?;
    ensure!(s >= 0.0 && e >= 0.0, "trim bounds must be non-negative");
    let (start_sec, end_sec) = if s <= e { (s, e) } else { (e, s) };
    ensure!(end_sec > start_sec, "trim range [{start_sec}, {end_sec}] must have positive duration");
    let reason = args
        .get("reason")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let before = doc.clone();
        let Some(idx) = doc.timeline.trim_ranges.iter().position(|r| r.id == trim_id) else {
            bail!("Unknown trim range: {trim_id}");
        };
        let asset_id = doc.timeline.trim_ranges[idx].asset_id.clone();
        let old_clip_id = doc.timeline.trim_ranges[idx].clip_id.clone();
        let new_clip_id = if let Some(ref cid) = old_clip_id {
            let covers = |c: &AxcutClip| {
                end_sec > c.source_start_sec && start_sec < c.source_end_sec.unwrap_or(f64::INFINITY)
            };
            if doc
                .timeline
                .clips
                .iter()
                .find(|c| &c.id == cid)
                .is_some_and(covers)
            {
                Some(cid.clone())
            } else {
                let cands: Vec<&AxcutClip> = doc
                    .timeline
                    .clips
                    .iter()
                    .filter(|c| c.asset_id == asset_id && covers(c))
                    .collect();
                if cands.len() == 1 {
                    Some(cands[0].id.clone())
                } else {
                    Some(cid.clone())
                }
            }
        } else {
            None
        };

        let trim = &mut doc.timeline.trim_ranges[idx];
        trim.clip_id = new_clip_id;
        trim.start_sec = start_sec;
        trim.end_sec = end_sec;
        if let Some(r) = reason {
            trim.reason = r;
        }

        let mut out = Map::new();
        out.insert("trimRangeId".into(), json!(trim_id));
        out.insert("id".into(), json!(trim_id));
        out.insert("startSec".into(), json!(start_sec));
        out.insert("endSec".into(), json!(end_sec));
        out.insert("reason".into(), json!(doc.timeline.trim_ranges[idx].reason));
        if let Some(cuts) = cut_transitions_report(&before, doc) {
            out.insert("cutTransitions".into(), cuts);
        }
        Ok(Value::Object(out))
    })
}

// ---------------------------------------------------------------------------
// 3. Clips & Timeline: setClipRange, moveClip, insertClip, duplicateClip,
//    removeClip, replaceTimeline
// ---------------------------------------------------------------------------

fn parse_crop_region_arg(args: &Value) -> Result<Option<Option<AxcutClipCropRegion>>> {
    let Some(val) = args.get("cropRegion").or_else(|| args.get("crop")) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(Some(None));
    }
    let crop: AxcutClipCropRegion = serde_json::from_value(val.clone())
        .map_err(|e| anyhow::anyhow!("invalid `cropRegion`: {e}"))?;
    ensure!(
        crop.x.is_finite()
            && crop.y.is_finite()
            && crop.width.is_finite()
            && crop.height.is_finite()
            && crop.x >= 0.0
            && crop.y >= 0.0
            && crop.width > 0.0
            && crop.height > 0.0
            && crop.x + crop.width <= 1.0 + 1e-6
            && crop.y + crop.height <= 1.0 + 1e-6,
        "cropRegion must be a non-empty rectangle inside [0, 1]"
    );
    let whole_frame = (crop.x - 0.0).abs() < 1e-9
        && (crop.y - 0.0).abs() < 1e-9
        && (crop.width - 1.0).abs() < 1e-9
        && (crop.height - 1.0).abs() < 1e-9;
    Ok(Some(if whole_frame { None } else { Some(crop) }))
}

fn mirror_clip_overlays_on_turn(doc: &mut AxcutDocument, clip_id: &str) {
    for z in &mut doc.zoom_ranges {
        if z.clip_id.as_deref() == Some(clip_id) {
            z.focus.cx = (1.0 - z.focus.cx).clamp(0.0, 1.0);
            z.focus.cy = (1.0 - z.focus.cy).clamp(0.0, 1.0);
        }
    }
    for a in &mut doc.annotations {
        if a.clip_id.as_deref() == Some(clip_id)
            && a.kind == AnnotationType::Blur
            && a.space.as_deref() != Some("frame")
        {
            a.position.x = (100.0 - a.position.x - a.size.width).max(0.0);
            a.position.y = (100.0 - a.position.y - a.size.height).max(0.0);
            if let Some(bd) = a.blur_data.as_mut() {
                if let Some(pts) = bd.freehand_points.as_mut() {
                    for p in pts {
                        p.x = (100.0 - p.x).max(0.0);
                        p.y = (100.0 - p.y).max(0.0);
                    }
                }
            }
        }
    }
}

fn set_clip_range(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let clip_id = require_str(args, "clipId")?.to_owned();
    let req_start = opt_finite(args, "sourceStartSec")?;
    let req_end = opt_finite(args, "sourceEndSec")?;
    let crop_arg = parse_crop_region_arg(args)?;
    let rot_arg: Option<u16> = match args.get("rotation") {
        None => None,
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("`rotation` must be 0 or 180"))?;
            ensure!(n == 0 || n == 180, "`rotation` must be 0 or 180");
            Some(n as u16)
        }
    };
    let ranged = req_start.is_some() || req_end.is_some();
    if !ranged && crop_arg.is_none() && rot_arg.is_none() {
        bail!("Pass sourceStartSec / sourceEndSec, cropRegion, rotation, or any combination: nothing to change.");
    }

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let before = doc.clone();
        let Some(idx) = doc.timeline.clips.iter().position(|c| c.id == clip_id) else {
            bail!("Unknown clip: {clip_id}. {}", clip_roster(doc));
        };
        let clip_snap = doc.timeline.clips[idx].clone();
        let media_sec = doc
            .assets
            .iter()
            .find(|a| a.id == clip_snap.asset_id)
            .and_then(|a| a.duration_sec);

        let raw_start = req_start.unwrap_or(clip_snap.source_start_sec);
        let raw_end = req_end
            .or(clip_snap.source_end_sec)
            .or(media_sec)
            .ok_or_else(|| anyhow::anyhow!("Clip {clip_id} has no known end yet: pass sourceEndSec too."))?;
        ensure!(raw_start >= 0.0 && raw_end >= 0.0, "clip source bounds must be non-negative");

        let bound = |sec: f64| match media_sec {
            Some(m) => sec.min(m),
            None => sec,
        };
        let (lo, hi) = if raw_start <= raw_end {
            (bound(raw_start), bound(raw_end))
        } else {
            (bound(raw_end), bound(raw_start))
        };
        if ranged {
            if let Some(m) = media_sec {
                ensure!(
                    lo < m,
                    "That range starts at or past the end of {}, which lasts {m:.2} s.",
                    clip_snap.asset_id
                );
            }
            ensure!(hi > lo, "Clip source range [{lo}, {hi}] must have positive duration");
        }

        pills::prepare_clip_edit(doc);
        let previous = doc.timeline.clips.clone();

        if let Some(new_rot) = rot_arg {
            let old_rot = clip_snap.rotation.unwrap_or(0);
            if old_rot != new_rot {
                mirror_clip_overlays_on_turn(doc, &clip_id);
            }
            doc.timeline.clips[idx].rotation = (new_rot == 180).then_some(180);
        }
        if let Some(new_crop) = crop_arg {
            doc.timeline.clips[idx].crop_region = new_crop;
        }
        if ranged {
            let c = &mut doc.timeline.clips[idx];
            c.source_start_sec = lo;
            c.source_end_sec = Some(hi);
            c.timeline_end_sec = c.timeline_start_sec + (hi - lo);
        }

        doc.timeline.clips = resequence_clips(&doc.timeline.clips);
        pills::follow_clips(&mut doc.audio_tracks, &previous, &doc.timeline.clips, false);
        pills::reanchor_clip_links(doc, &previous);
        // Drop clip-scoped trims that fall completely outside the new source range, clamp partial ones.
        if ranged {
            doc.timeline.trim_ranges.retain_mut(|t| {
                if t.clip_id.as_deref() != Some(clip_id.as_str()) {
                    return true;
                }
                t.start_sec = t.start_sec.max(lo);
                t.end_sec = t.end_sec.min(hi);
                t.end_sec - t.start_sec > REGION_WINDOW_EPSILON_SEC
            });
        }

        let dropped = dropped_by_edit(&before, doc);
        let after = doc.timeline.clips.iter().find(|c| c.id == clip_id);
        let mut out = Map::new();
        out.insert("clipId".into(), json!(clip_id));
        out.insert("sourceStartSec".into(), json!(lo));
        out.insert("sourceEndSec".into(), json!(hi));
        out.insert(
            "cropRegion".into(),
            match after.and_then(|c| c.crop_region) {
                Some(cr) => serde_json::to_value(cr)?,
                None => Value::Null,
            },
        );
        out.insert(
            "rotation".into(),
            json!(after.and_then(|c| c.rotation).unwrap_or(0)),
        );
        for (k, v) in dropped {
            out.insert(k.into(), json!(v));
        }
        Ok(Value::Object(out))
    })
}

fn move_clip_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let clip_id = require_str(args, "clipId")?.to_owned();
    let before_clip_id = args
        .get("beforeClipId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let before = doc.clone();
        if !doc.timeline.clips.iter().any(|c| c.id == clip_id) {
            bail!("Unknown clip: {clip_id}. {}", clip_roster(doc));
        }
        if before_clip_id.as_deref() == Some(clip_id.as_str()) {
            bail!("beforeClipId must name a different clip than clipId (both were {clip_id}); pass null to move it last.");
        }
        let remaining: Vec<&AxcutClip> = doc
            .timeline
            .clips
            .iter()
            .filter(|c| c.id != clip_id)
            .collect();
        let insert_index = match before_clip_id.as_deref() {
            None => remaining.len(),
            Some(target_id) => remaining
                .iter()
                .position(|c| c.id == target_id)
                .ok_or_else(|| anyhow::anyhow!("Unknown clip: {target_id}. {}", clip_roster(doc)))?,
        };
        apply_command_raw(
            doc,
            DocumentCommand::ReorderClip {
                clip_id: clip_id.clone(),
                to_index: insert_index,
            },
        )?;
        let order: Vec<&str> = doc.timeline.clips.iter().map(|c| c.id.as_str()).collect();
        let dropped = dropped_by_edit(&before, doc);
        let mut out = Map::new();
        out.insert("clipId".into(), json!(clip_id));
        out.insert("beforeClipId".into(), json!(before_clip_id));
        out.insert("clipOrder".into(), json!(order));
        out.insert("trimCount".into(), json!(doc.timeline.trim_ranges.len()));
        for (k, v) in dropped {
            out.insert(k.into(), json!(v));
        }
        Ok(Value::Object(out))
    })
}

fn insert_clip_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let asset_id = require_str(args, "assetId")?.to_owned();
    let req_start = opt_finite(args, "sourceStartSec")?.unwrap_or(0.0);
    let req_end = opt_finite(args, "sourceEndSec")?;
    ensure!(req_start >= 0.0, "`sourceStartSec` must be non-negative");
    let before_clip_id = args
        .get("beforeClipId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let label = args
        .get("label")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let Some(asset) = doc.assets.iter().find(|a| a.id == asset_id).cloned() else {
            bail!("Unknown asset: {asset_id}.");
        };
        if asset.kind == AssetKind::Audio {
            bail!("Asset {asset_id} is audio, not footage: lay it over the recording with addAudio.");
        }
        if is_generated_asset_id(&asset_id) {
            bail!("Asset {asset_id} is generated media, not footage you can place.");
        }

        let insert_idx = match before_clip_id.as_deref() {
            None => doc.timeline.clips.len(),
            Some(target) => doc
                .timeline
                .clips
                .iter()
                .position(|c| c.id == target)
                .ok_or_else(|| anyhow::anyhow!("Unknown clip: {target}. {}", clip_roster(doc)))?,
        };

        let duration_sec = asset.duration_sec;
        let requested_end = req_end.or(duration_sec).ok_or_else(|| {
            anyhow::anyhow!(
                "The length of {asset_id} is not known yet: pass sourceEndSec to say where the clip ends."
            )
        })?;
        let bound = |s: f64| match duration_sec {
            Some(d) => s.min(d),
            None => s,
        };
        let source_start_sec = bound(req_start);
        let source_end_sec = bound(requested_end);
        ensure!(
            source_end_sec > source_start_sec,
            "The clip would be empty: {source_start_sec:.2}–{source_end_sec:.2} s of {asset_id}."
        );

        pills::prepare_clip_edit(doc);
        scope_asset_trims(doc, &asset_id);
        let previous = doc.timeline.clips.clone();

        let clip_id = next_unique_id("clip");
        let len = source_end_sec - source_start_sec;
        let mut clip = AxcutClip {
            id: clip_id.clone(),
            asset_id: asset_id.clone(),
            source_start_sec,
            source_end_sec: Some(source_end_sec),
            timeline_start_sec: 0.0,
            timeline_end_sec: len,
            word_refs: Vec::new(),
            origin: RegionOrigin::Agent,
            reason: label.unwrap_or_else(|| asset.label.clone()),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        };
        if let Some(tr) = doc
            .transcripts
            .iter()
            .chain(doc.transcript.iter())
            .find(|t| t.asset_id == asset_id)
        {
            sync_clip_words(&mut clip, tr);
        }
        if doc.project.primary_asset_id.is_none() {
            doc.project.primary_asset_id = Some(asset_id.clone());
        }
        doc.timeline.clips.insert(insert_idx, clip);
        doc.timeline.clips = resequence_clips(&doc.timeline.clips);
        pills::follow_clips(&mut doc.audio_tracks, &previous, &doc.timeline.clips, false);
        pills::reanchor_clip_links(doc, &previous);

        let placed = doc
            .timeline
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("inserted clip missing"))?;
        let clip_order: Vec<&str> = doc.timeline.clips.iter().map(|c| c.id.as_str()).collect();
        Ok(json!({
            "clipId": placed.id,
            "assetId": placed.asset_id,
            "sourceStartSec": placed.source_start_sec,
            "sourceEndSec": placed.source_end_sec,
            "timelineStartSec": placed.timeline_start_sec,
            "timelineEndSec": placed.timeline_end_sec,
            "clipOrder": clip_order,
        }))
    })
}

fn duplicate_clip_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let clip_id = require_str(args, "clipId")?.to_owned();
    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        if !doc.timeline.clips.iter().any(|c| c.id == clip_id) {
            bail!("Unknown clip: {clip_id}. {}", clip_roster(doc));
        }
        let new_id = openscreen_core::narration_clips::duplicate_clip(doc, &clip_id)?;
        let copy = doc
            .timeline
            .clips
            .iter()
            .find(|c| c.id == new_id)
            .ok_or_else(|| anyhow::anyhow!("duplicated clip `{new_id}` not found"))?;
        let copied_trim_ids: Vec<&str> = doc
            .timeline
            .trim_ranges
            .iter()
            .filter(|t| t.clip_id.as_deref() == Some(new_id.as_str()))
            .map(|t| t.id.as_str())
            .collect();
        let clip_order: Vec<&str> = doc.timeline.clips.iter().map(|c| c.id.as_str()).collect();
        Ok(json!({
            "clipId": copy.id,
            "of": clip_id,
            "timelineStartSec": copy.timeline_start_sec,
            "timelineEndSec": copy.timeline_end_sec,
            "clipOrder": clip_order,
            "copiedTrimIds": copied_trim_ids,
        }))
    })
}

fn remove_clip_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let clip_id = require_str(args, "clipId")?.to_owned();
    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let before = doc.clone();
        if !doc.timeline.clips.iter().any(|c| c.id == clip_id) {
            bail!("Unknown clip: {clip_id}. {}", clip_roster(doc));
        }
        apply_command_raw(
            doc,
            DocumentCommand::DeleteClip {
                clip_id: clip_id.clone(),
            },
        )?;
        let dropped = dropped_by_edit(&before, doc);
        let mut out = Map::new();
        out.insert("removed".into(), json!(clip_id));
        out.insert("clipCount".into(), json!(doc.timeline.clips.len()));
        for (k, v) in dropped {
            out.insert(k.into(), json!(v));
        }
        Ok(Value::Object(out))
    })
}

fn same_interval(a: Interval, b: Interval) -> bool {
    (a.start_sec - b.start_sec).abs() <= REGION_WINDOW_EPSILON_SEC
        && (a.end_sec - b.end_sec).abs() <= REGION_WINDOW_EPSILON_SEC
}

fn intersect_intervals(a: Interval, b: Interval) -> Option<Interval> {
    let s = a.start_sec.max(b.start_sec);
    let e = a.end_sec.min(b.end_sec);
    (e - s > REGION_WINDOW_EPSILON_SEC).then_some(Interval {
        start_sec: s,
        end_sec: e,
    })
}

fn replace_timeline_tool(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let arr = args
        .get("intervals")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| anyhow::anyhow!("`intervals` must be a non-empty array"))?;
    let mut raw_intervals = Vec::with_capacity(arr.len());
    for item in arr {
        let s = req_finite(item, "startSec")?;
        let e = req_finite(item, "endSec")?;
        ensure!(s >= 0.0 && e >= 0.0, "interval bounds must be non-negative");
        raw_intervals.push(Interval {
            start_sec: s,
            end_sec: e,
        });
    }
    let reason = args
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let primary_asset = doc
            .project
            .primary_asset_id
            .as_deref()
            .and_then(|pid| doc.assets.iter().find(|a| a.id == pid))
            .or_else(|| doc.assets.first())
            .ok_or_else(|| anyhow::anyhow!("Cannot update timeline without a primary asset."))?;
        let asset_id = primary_asset.id.clone();
        let duration = primary_asset.duration_sec.unwrap_or_else(|| {
            raw_intervals
                .iter()
                .map(|iv| iv.end_sec)
                .fold(0.0_f64, f64::max)
        });

        let bounded: Vec<Interval> = raw_intervals
            .iter()
            .map(|iv| Interval {
                start_sec: iv.start_sec.clamp(0.0, duration),
                end_sec: iv.end_sec.clamp(0.0, duration),
            })
            .filter(|iv| iv.end_sec > iv.start_sec)
            .collect();
        ensure!(
            !bounded.is_empty(),
            "No non-empty interval lies within [0, {duration:.2}] s."
        );

        let reorder_requested = bounded
            .windows(2)
            .any(|w| w[1].start_sec < w[0].start_sec - REGION_WINDOW_EPSILON_SEC);

        // Match intervals to existing clips of the primary asset.
        let mut sorted = bounded.clone();
        sorted.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        let mut claimed: HashSet<String> = HashSet::new();
        struct Slot {
            interval: Interval,
            keep_clip_id: Option<String>,
        }
        let mut slots: Vec<Slot> = Vec::new();
        for iv in sorted {
            let matched = doc
                .timeline
                .clips
                .iter()
                .find(|c| {
                    !claimed.contains(&c.id)
                        && c.asset_id == asset_id
                        && c.source_end_sec.is_some_and(|ce| {
                            same_interval(
                                Interval {
                                    start_sec: c.source_start_sec,
                                    end_sec: ce,
                                },
                                iv,
                            )
                        })
                })
                .map(|c| c.id.clone());
            if let Some(ref mid) = matched {
                claimed.insert(mid.clone());
            }
            if let Some(last) = slots.last_mut() {
                let overlaps = iv.start_sec < last.interval.end_sec - REGION_WINDOW_EPSILON_SEC;
                let touches = (iv.start_sec - last.interval.end_sec).abs() <= REGION_WINDOW_EPSILON_SEC;
                if overlaps || (touches && last.keep_clip_id.is_none() && matched.is_none()) {
                    last.interval.end_sec = last.interval.end_sec.max(iv.end_sec);
                    if overlaps {
                        last.keep_clip_id = None;
                    }
                    continue;
                }
            }
            slots.push(Slot {
                interval: iv,
                keep_clip_id: matched,
            });
        }

        let kept_ids: HashSet<String> = slots
            .iter()
            .filter_map(|s| s.keep_clip_id.clone())
            .collect();
        let lost_clip_ids: Vec<String> = doc
            .timeline
            .clips
            .iter()
            .filter(|c| !kept_ids.contains(&c.id))
            .map(|c| c.id.clone())
            .collect();

        let mut slid_region_ids: Vec<String> = Vec::new();
        for z in &doc.zoom_ranges {
            if let Some(ref cid) = z.clip_id {
                if !kept_ids.contains(cid) {
                    slid_region_ids.push(z.id.clone());
                }
            }
        }
        for a in &doc.annotations {
            if let Some(ref cid) = a.clip_id {
                if !kept_ids.contains(cid) {
                    slid_region_ids.push(a.id.clone());
                }
            }
        }
        if let Some(fxs) = &doc.shader_effect_ranges {
            for fx in fxs {
                if let Some(ref cid) = fx.clip_id {
                    if !kept_ids.contains(cid) {
                        slid_region_ids.push(fx.id.clone());
                    }
                }
            }
        }

        if reorder_requested || !lost_clip_ids.is_empty() || !slid_region_ids.is_empty() {
            let mut reasons = Vec::new();
            if reorder_requested {
                reasons.push("intervals are not in ascending order — use moveClip to reorder clips without destroying IDs/trims".to_owned());
            }
            if !lost_clip_ids.is_empty() {
                reasons.push(format!(
                    "these clips would be merged away or dropped: {} — use setClipRange, removeClip, moveClip, or addTrim instead",
                    lost_clip_ids.join(", ")
                ));
            }
            if !slid_region_ids.is_empty() {
                reasons.push(format!(
                    "these anchored modifiers would lose their clip: {}",
                    slid_region_ids.join(", ")
                ));
            }
            bail!(
                "Refused (would_destroy): replaceTimeline would destroy existing work. Nothing was modified. {}",
                reasons.join("; ")
            );
        }

        let clip_by_id: HashMap<String, AxcutClip> = doc
            .timeline
            .clips
            .iter()
            .map(|c| (c.id.clone(), c.clone()))
            .collect();
        let tr_opt = doc
            .transcripts
            .iter()
            .find(|t| t.asset_id == asset_id)
            .or_else(|| doc.transcript.as_ref().filter(|t| t.asset_id == asset_id))
            .cloned();

        let mut cursor = 0.0;
        let mut new_clips = Vec::with_capacity(slots.len());
        let mut preserved_clip_ids = Vec::new();
        for slot in &slots {
            let len = slot.interval.end_sec - slot.interval.start_sec;
            let existing = slot
                .keep_clip_id
                .as_ref()
                .and_then(|id| clip_by_id.get(id));
            if let Some(ex) = existing {
                preserved_clip_ids.push(ex.id.clone());
            }
            let mut clip = AxcutClip {
                id: existing
                    .map(|c| c.id.clone())
                    .unwrap_or_else(|| next_unique_id("clip")),
                asset_id: asset_id.clone(),
                source_start_sec: slot.interval.start_sec,
                source_end_sec: Some(slot.interval.end_sec),
                timeline_start_sec: cursor,
                timeline_end_sec: cursor + len,
                word_refs: existing.map(|c| c.word_refs.clone()).unwrap_or_default(),
                origin: existing.map(|c| c.origin).unwrap_or(RegionOrigin::Agent),
                reason: existing
                    .map(|c| c.reason.clone())
                    .unwrap_or_else(|| reason.clone()),
                crop_region: existing.and_then(|c| c.crop_region),
                rotation: existing.and_then(|c| c.rotation),
                inserted_speech: None,
                sound: existing.and_then(|c| c.sound.clone()),
            };
            if existing.is_none() {
                if let Some(ref tr) = tr_opt {
                    sync_clip_words(&mut clip, tr);
                }
            }
            cursor += len;
            new_clips.push(clip);
        }

        let kept_intervals: Vec<Interval> = slots.iter().map(|s| s.interval).collect();
        let mut absorbed_trim_ids = Vec::new();
        let mut clipped_trim_ids = Vec::new();
        let mut new_trims = Vec::new();
        for trim in &doc.timeline.trim_ranges {
            if trim.asset_id != asset_id {
                new_trims.push(trim.clone());
                continue;
            }
            let iv = Interval {
                start_sec: trim.start_sec,
                end_sec: trim.end_sec,
            };
            let pieces: Vec<Interval> = kept_intervals
                .iter()
                .filter_map(|&k| intersect_intervals(k, iv))
                .collect();
            if pieces.is_empty() {
                absorbed_trim_ids.push(trim.id.clone());
            } else {
                if pieces.len() > 1 || !same_interval(pieces[0], iv) {
                    clipped_trim_ids.push(trim.id.clone());
                }
                for (i, piece) in pieces.into_iter().enumerate() {
                    let mut copy = trim.clone();
                    if i > 0 {
                        copy.id = next_unique_id("trim");
                    }
                    copy.start_sec = piece.start_sec;
                    copy.end_sec = piece.end_sec;
                    new_trims.push(copy);
                }
            }
        }
        new_trims.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

        let previous = std::mem::replace(&mut doc.timeline.clips, new_clips);
        doc.timeline.trim_ranges = new_trims;
        doc.timeline.gaps.clear();
        pills::follow_clips(&mut doc.audio_tracks, &previous, &doc.timeline.clips, false);
        pills::reanchor_clip_links(doc, &previous);

        let mut out = Map::new();
        out.insert("clipCount".into(), json!(doc.timeline.clips.len()));
        out.insert("trimCount".into(), json!(doc.timeline.trim_ranges.len()));
        out.insert("preservedClipIds".into(), json!(preserved_clip_ids));
        if !absorbed_trim_ids.is_empty() {
            out.insert("absorbedTrimIds".into(), json!(absorbed_trim_ids));
        }
        if !clipped_trim_ids.is_empty() {
            out.insert("clippedTrimIds".into(), json!(clipped_trim_ids));
        }
        Ok(Value::Object(out))
    })
}

// ---------------------------------------------------------------------------
// 4. Speed regions: addSpeed, setSpeed
// ---------------------------------------------------------------------------

fn ensure_speed_ranges_synced(doc: &mut AxcutDocument) {
    if doc.timeline.speed_ranges.is_empty() {
        doc.timeline.speed_ranges = doc_speed_spans(doc)
            .into_iter()
            .map(|sp| AxcutRange {
                start_sec: sp.start_sec,
                end_sec: sp.end_sec,
                reason: format!("{}×", sp.speed),
            })
            .collect();
    }
}

fn add_speed_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let s = req_finite(args, "startSec")?;
    let e = req_finite(args, "endSec")?;
    ensure!(s >= 0.0 && e >= 0.0, "speed bounds must be non-negative");
    let (lo, hi) = if s <= e { (s, e) } else { (e, s) };
    ensure!(hi > lo, "speed range [{lo}, {hi}] must have positive duration");
    let speed = opt_finite(args, "speed")?.unwrap_or(1.5);
    ensure!(
        (MIN_PLAYBACK_SPEED..=MAX_PLAYBACK_SPEED).contains(&speed),
        "`speed` must be between {MIN_PLAYBACK_SPEED} and {MAX_PLAYBACK_SPEED}"
    );

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let total = total_virtual_duration(&doc.timeline.clips);
        if total <= 0.0 || lo >= total {
            return Err(covers_no_clip_err("speed region", lo, hi, doc));
        }
        let landed_start = lo.max(0.0);
        let landed_end = hi.min(total);
        if landed_end <= landed_start {
            return Err(covers_no_clip_err("speed region", lo, hi, doc));
        }

        ensure_speed_ranges_synced(doc);
        let idx = doc.timeline.speed_ranges.len();
        doc.timeline.speed_ranges.push(AxcutRange {
            start_sec: landed_start,
            end_sec: landed_end,
            reason: format!("{speed}×"),
        });
        pills::sync_speed_cache(doc);

        let speed_id = format!("speed_{idx}");
        let mut out = Map::new();
        out.insert("speedId".into(), json!(speed_id));
        out.insert("id".into(), json!(speed_id));
        out.insert("speed".into(), json!(speed));
        out.insert("startSec".into(), json!(round3(landed_start)));
        out.insert("endSec".into(), json!(round3(landed_end)));
        if (landed_start - lo).abs() > 0.001 || (landed_end - hi).abs() > 0.001 {
            out.insert("clamped".into(), json!(true));
            out.insert("requestedStartSec".into(), json!(lo));
            out.insert("requestedEndSec".into(), json!(hi));
        }
        Ok(Value::Object(out))
    })
}

fn parse_speed_index(raw_id: &str) -> Option<usize> {
    let rest = raw_id.strip_prefix("speed_")?;
    let first_part = rest.split('_').next()?;
    first_part.parse::<usize>().ok()
}

fn set_speed_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let speed_id = require_id_alias(args, "id", "speedId")?.to_owned();
    let req_start = opt_finite(args, "startSec")?;
    let req_end = opt_finite(args, "endSec")?;
    let req_speed = opt_finite(args, "speed")?;
    if let Some(sp) = req_speed {
        ensure!(
            (MIN_PLAYBACK_SPEED..=MAX_PLAYBACK_SPEED).contains(&sp),
            "`speed` must be between {MIN_PLAYBACK_SPEED} and {MAX_PLAYBACK_SPEED}"
        );
    }
    if req_start.is_none() && req_end.is_none() && req_speed.is_none() {
        bail!("setSpeed requires at least one of `startSec`, `endSec`, or `speed`.");
    }

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        ensure_speed_ranges_synced(doc);
        let Some(idx) = parse_speed_index(&speed_id) else {
            bail!("Unknown speed region: {speed_id}");
        };
        let Some(existing) = doc.timeline.speed_ranges.get(idx).cloned() else {
            bail!("Unknown speed region: {speed_id}");
        };
        let canonical_id = format!("speed_{idx}");
        let groups = pills::speed_pills(&doc.timeline.speed_ranges);
        let pill = groups
            .iter()
            .find(|g| g.ids.iter().any(|x| x == &canonical_id))
            .cloned();
        let pill_start = pill.as_ref().map_or(existing.start_sec, |p| p.start);
        let pill_end = pill.as_ref().map_or(existing.end_sec, |p| p.end);

        let s = req_start.unwrap_or(pill_start);
        let e = req_end.unwrap_or(pill_end);
        ensure!(s >= 0.0 && e >= 0.0, "speed bounds must be non-negative");
        let (lo, hi) = if s <= e { (s, e) } else { (e, s) };
        ensure!(hi > lo, "speed range [{lo}, {hi}] must have positive duration");

        // Refuse running into another speed region.
        if req_start.is_some() || req_end.is_some() {
            if let Some(wall) = groups.iter().find(|other| {
                !other.ids.iter().any(|x| x == &canonical_id)
                    && (other.end <= pill_start + 1e-6 || other.start >= pill_end - 1e-6)
                    && other.start < hi - 1e-6
                    && other.end > lo + 1e-6
            }) {
                bail!(
                    "The speed region was NOT changed: {lo:.2}–{hi:.2} s would run into speed region {} at {:.2}–{:.2} s.",
                    wall.ids[0],
                    wall.start,
                    wall.end
                );
            }
        }

        let total = total_virtual_duration(&doc.timeline.clips);
        if total <= 0.0 || lo >= total {
            return Err(covers_no_clip_err("speed region", lo, hi, doc));
        }
        let landed_start = lo.max(0.0);
        let landed_end = hi.min(total);
        if landed_end <= landed_start {
            return Err(covers_no_clip_err("speed region", lo, hi, doc));
        }

        let final_speed = req_speed.unwrap_or_else(|| parse_speed_multiplier(&existing.reason));
        let mut indices: Vec<usize> = pill
            .as_ref()
            .map(|p| {
                p.ids
                    .iter()
                    .filter_map(|id| parse_speed_index(id))
                    .collect()
            })
            .unwrap_or_else(|| vec![idx]);
        indices.sort_unstable();
        indices.dedup();
        let primary_idx = indices[0];
        for &rm in indices[1..].iter().rev() {
            doc.timeline.speed_ranges.remove(rm);
        }
        let target = &mut doc.timeline.speed_ranges[primary_idx];
        target.start_sec = landed_start;
        target.end_sec = landed_end;
        target.reason = format!("{final_speed}×");
        pills::sync_speed_cache(doc);

        let out_id = format!("speed_{primary_idx}");
        Ok(json!({
            "speedId": out_id,
            "id": out_id,
            "speed": final_speed,
            "startSec": round3(landed_start),
            "endSec": round3(landed_end),
        }))
    })
}

// ---------------------------------------------------------------------------
// 5. Annotations: shared v2.5 placement + setAnnotation (+ addAnnotation alignment)
// ---------------------------------------------------------------------------

fn apply_annotation_look(style: &mut AnnotationStyle, args: &Value) -> Result<()> {
    if let Some(fs) = opt_finite(args, "fontSize")? {
        ensure!((8.0..=200.0).contains(&fs), "`fontSize` must be between 8 and 200");
        style.font_size = fs;
    }
    if let Some(ff) = args.get("fontFamily").and_then(Value::as_str) {
        ensure!(
            TEXT_FONT_FAMILIES.iter().any(|f| f.eq_ignore_ascii_case(ff)),
            "Unknown `fontFamily` `{ff}`; use one of: {}",
            TEXT_FONT_FAMILIES.join(", ")
        );
        style.font_family = resolve_text_font_family(ff).to_owned();
    }
    if let Some(col) = args.get("color").and_then(Value::as_str) {
        style.color = col.to_owned();
    }
    if let Some(bg) = args.get("background").and_then(Value::as_str) {
        if bg.eq_ignore_ascii_case("none") {
            if !style.background_color.eq_ignore_ascii_case("transparent") {
                style.last_background_color = Some(style.background_color.clone());
            }
            style.background_color = "transparent".to_owned();
        } else {
            style.background_color = bg.to_owned();
        }
    }
    if let Some(bold) = args.get("bold").and_then(Value::as_bool) {
        style.font_weight = if bold {
            FontWeightKind::Bold
        } else {
            FontWeightKind::Normal
        };
    }
    if let Some(anim_str) = args.get("animation").and_then(Value::as_str) {
        let anim = match anim_str {
            "none" => TextAnimationKind::None,
            "fade" => TextAnimationKind::Fade,
            "rise" => TextAnimationKind::Rise,
            "pop" => TextAnimationKind::Pop,
            "slide-left" => TextAnimationKind::SlideLeft,
            "typewriter" => TextAnimationKind::Typewriter,
            "pulse" => TextAnimationKind::Pulse,
            other => bail!("invalid `animation` `{other}`"),
        };
        style.text_animation = Some(anim);
    }
    Ok(())
}

fn refuse_annotation_shape_mismatch(
    target_kind: AnnotationType,
    args: &Value,
    has_text: bool,
) -> Result<()> {
    let has_w_or_h = args.get("width").is_some() || args.get("height").is_some();
    if target_kind == AnnotationType::Text && has_w_or_h {
        bail!("A text box is sized to its words: change fontSize, not width or height.");
    }
    if target_kind != AnnotationType::Text && has_text {
        bail!("`text` is for a text annotation; pass type \"text\" with it.");
    }
    if target_kind != AnnotationType::Figure && args.get("figureData").is_some() {
        bail!("`figureData` is for a figure (arrow) annotation; pass type \"figure\".");
    }
    if target_kind != AnnotationType::Blur && args.get("blurData").is_some() {
        bail!("`blurData` is for a blur annotation; pass type \"blur\".");
    }
    if let Some(bd) = args.get("blurData").and_then(Value::as_object) {
        if bd.get("shape").and_then(Value::as_str) == Some("freehand") {
            bail!("A freehand blur is not offered: use shape \"rectangle\" or \"oval\".");
        }
    }
    Ok(())
}

fn fit_text_box_around_center(ann: &mut AxcutAnnotationRegion, cx: f64, cy: f64, frame_aspect: f64) {
    const FALLBACK_ADVANCE_EM: f64 = 0.56;
    const FALLBACK_LINE_EM: f64 = 1.25;
    const PLATE_PAD_X_EM: f64 = 0.2;
    const PLATE_PAD_Y_EM: f64 = 0.1;
    const MEASURE_SLACK_EM: f64 = 0.25;
    const MIN_TEXT_WIDTH_EM: f64 = 1.0;
    const REF_HEIGHT: f64 = 1080.0;

    let measure = |text: &str, font_size: f64| -> (f64, f64) {
        let lines: Vec<&str> = text.split('\n').collect();
        let longest = lines
            .iter()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0) as f64;
        let w_px = (longest * FALLBACK_ADVANCE_EM * font_size).max(MIN_TEXT_WIDTH_EM * font_size)
            + (2.0 * PLATE_PAD_X_EM + MEASURE_SLACK_EM) * font_size;
        let h_px = (lines.len().max(1) as f64 * FALLBACK_LINE_EM * font_size)
            + (2.0 * PLATE_PAD_Y_EM + MEASURE_SLACK_EM * 0.5) * font_size;
        let aspect = if frame_aspect > 0.0 {
            frame_aspect
        } else {
            16.0 / 9.0
        };
        (
            (w_px / (REF_HEIGHT * aspect)) * 100.0,
            (h_px / REF_HEIGHT) * 100.0,
        )
    };

    let text = if !ann.content.is_empty() {
        ann.content.clone()
    } else {
        ann.text_content.clone().unwrap_or_default()
    };
    let (mut w_pct, mut h_pct) = measure(&text, ann.style.font_size);
    if w_pct > 100.0 {
        let scaled = (ann.style.font_size * (100.0 / w_pct))
            .floor()
            .clamp(8.0, 200.0);
        ann.style.font_size = scaled;
        (w_pct, h_pct) = measure(&text, scaled);
    }
    let w = w_pct.max(0.1);
    let h = h_pct.max(0.1);
    ann.space = Some("frame".to_owned());
    ann.position = Point2D {
        x: (cx - w * 0.5).clamp(0.0, (100.0 - w).max(0.0)),
        y: (cy - h * 0.5).clamp(0.0, (100.0 - h).max(0.0)),
    };
    ann.size = Size2D {
        width: w,
        height: h,
    };
}

fn patch_figure_data(existing: Option<FigureData>, raw: Option<&Value>) -> Result<FigureData> {
    let mut fd = existing.unwrap_or(FigureData {
        arrow_direction: ArrowDirection::Right,
        color: "#34B27B".to_owned(),
        stroke_width: 4.0,
    });
    if let Some(obj) = raw.and_then(Value::as_object) {
        if let Some(dir) = obj.get("arrowDirection") {
            fd.arrow_direction = serde_json::from_value(dir.clone())?;
        }
        if let Some(col) = obj.get("color").and_then(Value::as_str) {
            fd.color = col.to_owned();
        }
        if let Some(sw) = obj.get("strokeWidth").and_then(Value::as_f64) {
            ensure!(sw.is_finite() && sw >= 0.0, "`figureData.strokeWidth` must be >= 0");
            fd.stroke_width = sw;
        }
    }
    Ok(fd)
}

fn patch_blur_data(existing: Option<BlurData>, raw: Option<&Value>) -> Result<BlurData> {
    let mut bd = existing.unwrap_or(BlurData {
        kind: BlurType::Mosaic,
        shape: BlurShape::Rectangle,
        color: BlurColor::White,
        intensity: 12.0,
        block_size: 12.0,
        freehand_points: None,
    });
    if let Some(obj) = raw.and_then(Value::as_object) {
        if let Some(k) = obj.get("type") {
            bd.kind = serde_json::from_value(k.clone())?;
        }
        if let Some(sh) = obj.get("shape") {
            let parsed: BlurShape = serde_json::from_value(sh.clone())?;
            ensure!(
                parsed != BlurShape::Freehand,
                "A freehand blur is not offered: use shape \"rectangle\" or \"oval\"."
            );
            bd.shape = parsed;
        }
        if let Some(col) = obj.get("color") {
            bd.color = serde_json::from_value(col.clone())?;
        }
        if let Some(i) = obj.get("intensity").and_then(Value::as_f64) {
            ensure!(i.is_finite() && i >= 0.0, "`blurData.intensity` must be >= 0");
            bd.intensity = i;
        }
        if let Some(bs) = obj.get("blockSize").and_then(Value::as_f64) {
            ensure!(bs.is_finite() && bs >= 0.0, "`blurData.blockSize` must be >= 0");
            bd.block_size = bs;
        }
    }
    Ok(bd)
}

fn shape_non_text_annotation(
    ann: &mut AxcutAnnotationRegion,
    cx: f64,
    cy: f64,
    width: f64,
    height: f64,
    args: &Value,
) -> Result<()> {
    ensure!(
        width > 0.0 && width <= 100.0 && height > 0.0 && height <= 100.0,
        "width and height must be in (0, 100]"
    );
    ann.position = Point2D {
        x: (cx - width * 0.5).clamp(0.0, (100.0 - width).max(0.0)),
        y: (cy - height * 0.5).clamp(0.0, (100.0 - height).max(0.0)),
    };
    ann.size = Size2D { width, height };
    if ann.kind == AnnotationType::Figure {
        ann.figure_data = Some(patch_figure_data(ann.figure_data.clone(), args.get("figureData"))?);
    } else if ann.kind == AnnotationType::Blur {
        ann.blur_data = Some(patch_blur_data(ann.blur_data.clone(), args.get("blurData"))?);
    }
    Ok(())
}

/// Shared v2.5 `addAnnotation` implementation called by `timeline.rs` when `startSec`/`endSec`
/// or `type` is provided, preserving 100% backwards compatibility with V3 `startMs`/`kind` callers.
pub(super) fn add_annotation_v25_into_doc(
    doc: &mut AxcutDocument,
    args: &Value,
) -> Result<Value> {
    let kind_val = args.get("type").or_else(|| args.get("kind"));
    let kind: AnnotationType = match kind_val {
        Some(v) => {
            let parsed: AnnotationType = serde_json::from_value(v.clone())?;
            ensure!(
                parsed != AnnotationType::Image,
                "Image annotations are not available via v2.5 `type`; use legacy `kind: \"image\"` with `startMs`/`endMs`."
            );
            parsed
        }
        None => AnnotationType::Text,
    };
    let text_arg = args
        .get("text")
        .or_else(|| args.get("content"))
        .and_then(Value::as_str);
    let has_non_empty_text = text_arg.is_some_and(|s| !s.is_empty());
    refuse_annotation_shape_mismatch(kind, args, has_non_empty_text)?;

    let (start_sec, end_sec) = parse_span_sec_or_ms(args)?;
    let start_ms = to_ms(start_sec);
    let end_ms = to_ms(end_sec);

    let cx = opt_finite(args, "x")?.unwrap_or(50.0);
    let cy = opt_finite(args, "y")?.unwrap_or(50.0);
    ensure!(
        (0.0..=100.0).contains(&cx) && (0.0..=100.0).contains(&cy),
        "`x` and `y` must be in [0, 100]"
    );

    let mut style = AnnotationStyle {
        color: "#ffffff".to_owned(),
        background_color: DEFAULT_TEXT_PLATE.to_owned(),
        last_background_color: None,
        font_size: 32.0,
        font_family: "Inter".to_owned(),
        font_weight: FontWeightKind::Bold,
        font_style: FontStyleKind::Normal,
        text_decoration: TextDecorationKind::None,
        text_align: TextAlignKind::Center,
        text_animation: Some(TextAnimationKind::None),
    };
    apply_annotation_look(&mut style, args)?;

    let next_z = doc.annotations.iter().map(|a| a.z_index).max().unwrap_or(0) + 1;
    let text_str = text_arg.unwrap_or("").to_owned();
    let ann_id = next_unique_id("ann");
    let mut ann = AxcutAnnotationRegion {
        id: ann_id.clone(),
        start_ms,
        end_ms,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        kind,
        content: if kind == AnnotationType::Text {
            text_str.clone()
        } else {
            String::new()
        },
        text_content: Some(text_str),
        image_content: None,
        space: default_space(kind),
        position: Point2D { x: 0.0, y: 0.0 },
        size: Size2D {
            width: DEFAULT_ANNOTATION_BOX_W,
            height: DEFAULT_ANNOTATION_BOX_H,
        },
        style,
        z_index: next_z,
        annotation_source: None,
        figure_data: None,
        blur_data: None,
    };

    let frame_aspect = f64::from(resolve_document_aspect_ratio(doc, None));
    if kind == AnnotationType::Text {
        fit_text_box_around_center(&mut ann, cx, cy, frame_aspect);
    } else {
        let w = opt_finite(args, "width")?.unwrap_or(DEFAULT_ANNOTATION_BOX_W);
        let h = opt_finite(args, "height")?.unwrap_or(DEFAULT_ANNOTATION_BOX_H);
        shape_non_text_annotation(&mut ann, cx, cy, w, h, args)?;
    }

    let placed = pills::region_fragments(
        &doc.timeline.clips,
        &ann,
        SpanBounds {
            start: start_ms / 1000.0,
            end: end_ms / 1000.0,
        },
    );
    if placed.is_empty() {
        return Err(covers_no_clip_err("annotation", start_sec, end_sec, doc));
    }

    let ids: Vec<String> = placed.iter().map(|a| a.id.clone()).collect();
    let landed_start_sec = placed
        .iter()
        .map(|a| a.start_ms)
        .fold(f64::INFINITY, f64::min)
        / 1000.0;
    let landed_end_sec = placed
        .iter()
        .map(|a| a.end_ms)
        .fold(0.0_f64, f64::max)
        / 1000.0;
    let first_view = annotation_for_agent(&placed[0]);
    doc.annotations.extend(placed);

    let mut out = first_view;
    out.insert("annotationId".into(), json!(ids[0]));
    out.insert("id".into(), json!(ids[0]));
    out.insert("kind".into(), serde_json::to_value(kind)?);
    out.insert("ids".into(), json!(ids));
    out.insert("startMs".into(), json!(landed_start_sec * 1000.0));
    out.insert("endMs".into(), json!(landed_end_sec * 1000.0));
    out.insert("startSec".into(), json!(round3(landed_start_sec)));
    out.insert("endSec".into(), json!(round3(landed_end_sec)));
    out.insert("totalAnnotations".into(), json!(doc.annotations.len()));
    Ok(Value::Object(out))
}

fn convert_annotation_kind_in_place(
    ann: &mut AxcutAnnotationRegion,
    next_kind: AnnotationType,
    doc: &AxcutDocument,
    frame_aspect: f64,
) {
    if ann.kind == next_kind {
        return;
    }
    let old_kind = ann.kind;
    match old_kind {
        AnnotationType::Text => ann.text_content = Some(ann.content.clone()),
        AnnotationType::Image => ann.image_content = Some(ann.content.clone()),
        _ => {}
    }
    ann.content = match next_kind {
        AnnotationType::Text => ann.text_content.clone().unwrap_or_default(),
        AnnotationType::Image => ann.image_content.clone().unwrap_or_default(),
        AnnotationType::Figure | AnnotationType::Blur => String::new(),
    };
    ann.kind = next_kind;

    let footage = footage_rect_at(doc, ann.start_ms / 1000.0);
    let was_on_frame = ann.space.as_deref() == Some("frame");
    let frame_rect = if was_on_frame {
        Some((ann.position.x, ann.position.y, ann.size.width, ann.size.height))
    } else {
        footage.map(|f| {
            (
                f64::from(f.x) * 100.0 + ann.position.x * f64::from(f.width),
                f64::from(f.y) * 100.0 + ann.position.y * f64::from(f.height),
                ann.size.width * f64::from(f.width),
                ann.size.height * f64::from(f.height),
            )
        })
    };

    if next_kind == AnnotationType::Blur {
        ann.space = None;
        if let (Some((fx, fy, fw, fh)), Some(f)) = (frame_rect, footage) {
            let cx = ((fx + fw * 0.5) - f64::from(f.x) * 100.0) / f64::from(f.width).max(1e-4);
            let cy = ((fy + fh * 0.5) - f64::from(f.y) * 100.0) / f64::from(f.height).max(1e-4);
            let (w, h) = if old_kind == AnnotationType::Text {
                (DEFAULT_ANNOTATION_BOX_W, DEFAULT_ANNOTATION_BOX_H)
            } else {
                (
                    (fw / f64::from(f.width).max(1e-4)).clamp(1.0, 100.0),
                    (fh / f64::from(f.height).max(1e-4)).clamp(1.0, 100.0),
                )
            };
            ann.position = Point2D {
                x: (cx - w * 0.5).clamp(0.0, (100.0 - w).max(0.0)),
                y: (cy - h * 0.5).clamp(0.0, (100.0 - h).max(0.0)),
            };
            ann.size = Size2D { width: w, height: h };
        }
    } else {
        ann.space = Some("frame".to_owned());
        if let Some((fx, fy, fw, fh)) = frame_rect {
            let cx = fx + fw * 0.5;
            let cy = fy + fh * 0.5;
            if next_kind == AnnotationType::Text {
                fit_text_box_around_center(ann, cx, cy, frame_aspect);
            } else if old_kind == AnnotationType::Text {
                let (w, h) = (DEFAULT_ANNOTATION_BOX_W, DEFAULT_ANNOTATION_BOX_H);
                ann.position = Point2D {
                    x: (cx - w * 0.5).clamp(0.0, (100.0 - w).max(0.0)),
                    y: (cy - h * 0.5).clamp(0.0, (100.0 - h).max(0.0)),
                };
                ann.size = Size2D { width: w, height: h };
            } else {
                ann.position = Point2D {
                    x: (cx - fw * 0.5).clamp(0.0, (100.0 - fw).max(0.0)),
                    y: (cy - fh * 0.5).clamp(0.0, (100.0 - fh).max(0.0)),
                };
                ann.size = Size2D {
                    width: fw.clamp(1.0, 100.0),
                    height: fh.clamp(1.0, 100.0),
                };
            }
        }
    }
}

fn set_annotation_tool(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let ann_id = require_id_alias(args, "id", "annotationId")?.to_owned();
    let req_start = match (opt_finite(args, "startSec")?, opt_finite(args, "startMs")?) {
        (Some(s), _) => Some(s),
        (None, Some(ms)) => Some(ms / 1000.0),
        _ => None,
    };
    let req_end = match (opt_finite(args, "endSec")?, opt_finite(args, "endMs")?) {
        (Some(e), _) => Some(e),
        (None, Some(ms)) => Some(ms / 1000.0),
        _ => None,
    };
    let req_type: Option<AnnotationType> = match args.get("type") {
        None => None,
        Some(v) => {
            let t: AnnotationType = serde_json::from_value(v.clone())?;
            ensure!(t != AnnotationType::Image, "Cannot convert an annotation to type \"image\".");
            Some(t)
        }
    };
    let req_x = opt_finite(args, "x")?;
    let req_y = opt_finite(args, "y")?;
    if let Some(x) = req_x {
        ensure!((0.0..=100.0).contains(&x), "`x` must be in [0, 100]");
    }
    if let Some(y) = req_y {
        ensure!((0.0..=100.0).contains(&y), "`y` must be in [0, 100]");
    }
    let req_w = opt_finite(args, "width")?;
    let req_h = opt_finite(args, "height")?;
    let req_text = args.get("text").and_then(Value::as_str).map(ToOwned::to_owned);

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let groups = pills::region_pills(&doc.annotations);
        let Some(pill) = groups.iter().find(|p| p.ids.iter().any(|x| x == &ann_id)) else {
            bail!("Unknown annotation: {ann_id}");
        };
        let target_kind = req_type.unwrap_or(pill.member.kind);
        refuse_annotation_shape_mismatch(target_kind, args, req_text.is_some())?;

        let frame_aspect = f64::from(resolve_document_aspect_ratio(doc, None));
        let pill_ids: HashSet<String> = pill.ids.iter().cloned().collect();

        let s = req_start.unwrap_or(pill.start);
        let e = req_end.unwrap_or(pill.end);
        let (lo, hi) = if s <= e { (s, e) } else { (e, s) };
        ensure!(lo >= 0.0 && hi > lo, "invalid annotation range [{lo}, {hi}]");

        let mut template = pill.member.clone();
        template.id = pill.ids[0].clone();
        let converted = req_type.is_some_and(|t| t != template.kind);
        if let Some(next_k) = req_type {
            convert_annotation_kind_in_place(&mut template, next_k, doc, frame_aspect);
        }
        if let Some(ref txt) = req_text {
            template.content = txt.clone();
            template.text_content = Some(txt.clone());
        }
        apply_annotation_look(&mut template.style, args)?;

        let cx = req_x.unwrap_or(template.position.x + template.size.width * 0.5);
        let cy = req_y.unwrap_or(template.position.y + template.size.height * 0.5);
        let moved = req_x.is_some() || req_y.is_some();

        if template.kind == AnnotationType::Text {
            let resized = req_text.is_some()
                || args.get("fontSize").is_some()
                || args.get("fontFamily").is_some()
                || args.get("bold").is_some();
            if moved || converted || (resized && template.space.as_deref() == Some("frame")) {
                fit_text_box_around_center(&mut template, cx, cy, frame_aspect);
            }
        } else {
            let reshaped = moved
                || converted
                || req_w.is_some()
                || req_h.is_some()
                || args.get("figureData").is_some()
                || args.get("blurData").is_some();
            if reshaped {
                let w = req_w.unwrap_or(template.size.width);
                let h = req_h.unwrap_or(template.size.height);
                shape_non_text_annotation(&mut template, cx, cy, w, h, args)?;
            }
        }

        let start_ms = to_ms(lo);
        let end_ms = to_ms(hi);
        template.start_ms = start_ms;
        template.end_ms = end_ms;

        let parts = pills::region_fragments(
            &doc.timeline.clips,
            &template,
            SpanBounds {
                start: start_ms / 1000.0,
                end: end_ms / 1000.0,
            },
        );
        if parts.is_empty() {
            return Err(covers_no_clip_err("annotation", lo, hi, doc));
        }

        let ids: Vec<String> = parts.iter().map(|a| a.id.clone()).collect();
        let landed_start_sec = parts
            .iter()
            .map(|a| a.start_ms)
            .fold(f64::INFINITY, f64::min)
            / 1000.0;
        let landed_end_sec = parts
            .iter()
            .map(|a| a.end_ms)
            .fold(0.0_f64, f64::max)
            / 1000.0;
        let first_view = annotation_for_agent(&parts[0]);

        let anchor_id = pill.ids[0].clone();
        let old = std::mem::take(&mut doc.annotations);
        let mut pending = Some(parts);
        for a in old {
            if a.id == anchor_id {
                if let Some(rep) = pending.take() {
                    doc.annotations.extend(rep);
                }
            } else if !pill_ids.contains(&a.id) {
                doc.annotations.push(a);
            }
        }

        let mut out = first_view;
        out.insert("annotationId".into(), json!(ids[0]));
        out.insert("id".into(), json!(ids[0]));
        out.insert("ids".into(), json!(ids));
        out.insert("startSec".into(), json!(round3(landed_start_sec)));
        out.insert("endSec".into(), json!(round3(landed_end_sec)));
        Ok(Value::Object(out))
    })
}

// ---------------------------------------------------------------------------
// 6. Layout: addLayoutChange, setLayoutPreset, moveLayoutBoundary
// ---------------------------------------------------------------------------

fn check_camera_under_span(doc: &AxcutDocument, start_sec: f64, end_sec: f64) -> Result<()> {
    let covered: Vec<&AxcutClip> = doc
        .timeline
        .clips
        .iter()
        .filter(|c| end_sec.min(c.timeline_end_sec) - start_sec.max(c.timeline_start_sec) > 0.0)
        .collect();
    if covered.is_empty() {
        return Ok(());
    }
    let with_cam = covered.iter().any(|c| {
        doc.assets
            .iter()
            .find(|a| a.id == c.asset_id)
            .and_then(|a| a.camera_track.as_ref())
            .is_some()
    });
    if !with_cam {
        let anywhere = has_any_clip_with_camera(doc);
        if anywhere {
            bail!(
                "No webcam is linked to the footage under {start_sec:.2}–{end_sec:.2} s. Pick a span over a clip with assets[].hasCameraTrack = true."
            );
        } else {
            bail!(
                "No asset in this project carries a cameraTrack (hasCameraTrack is false everywhere): camera layouts require linked webcam footage."
            );
        }
    }
    Ok(())
}

fn layout_segments_json(doc: &AxcutDocument) -> Value {
    Value::Array(
        layout_runs(doc)
            .into_iter()
            .map(|r| {
                let mut obj = Map::new();
                obj.insert("id".into(), json!(r.ids[0]));
                obj.insert("startSec".into(), json!(round3(r.start)));
                obj.insert("endSec".into(), json!(round3(r.end)));
                obj.insert("preset".into(), json!(r.member.preset));
                if let Some(anc) = effective_pip_anchor(doc, &r.member) {
                    obj.insert("pipAnchor".into(), json!(anc));
                }
                Value::Object(obj)
            })
            .collect(),
    )
}

fn add_layout_change_tool(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let time_sec = opt_finite(args, "atSec")?
        .or(opt_finite(args, "timeSec")?)
        .or(opt_finite(args, "startSec")?)
        .ok_or_else(|| anyhow::anyhow!("missing required number `atSec` (or `timeSec`/`startSec`)"))?;
    ensure!(time_sec >= 0.0, "layout change time must be non-negative");
    let preset_str = require_str(args, "preset")?;
    let explicit_anchor = match args.get("pipAnchor") {
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| anyhow::anyhow!("`pipAnchor` must be a string"))?,
        ),
        None => None,
    };
    let (preset, pip_anchor) = parse_layout_choice(preset_str, explicit_anchor)
        .ok_or_else(|| anyhow::anyhow!("invalid layout `preset` `{preset_str}` / `pipAnchor`"))?;

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let runs = layout_runs(doc);
        let Some(run) = runs
            .iter()
            .find(|r| time_sec >= r.start && time_sec < r.end)
        else {
            bail!("The layout change must be inside a clip.");
        };
        if preset != LayoutPreset::NoWebcam {
            check_camera_under_span(doc, time_sec, run.end.min(time_sec + 0.001))?;
        }
        let next = core_add_layout_change_with_anchor(doc, time_sec, preset, pip_anchor);
        if next == *doc {
            bail!("This layout already applies here; nothing to change.");
        }
        *doc = next;
        Ok(json!({ "layoutSegments": layout_segments_json(doc) }))
    })
}

fn set_layout_preset_tool(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let layout_id = require_id_alias(args, "id", "layoutId")?.to_owned();
    let preset_str = require_str(args, "preset")?;
    let explicit_anchor = match args.get("pipAnchor") {
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| anyhow::anyhow!("`pipAnchor` must be a string"))?,
        ),
        None => None,
    };
    let (preset, pip_anchor) = parse_layout_choice(preset_str, explicit_anchor)
        .ok_or_else(|| anyhow::anyhow!("invalid layout `preset` `{preset_str}` / `pipAnchor`"))?;

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let runs = layout_runs(doc);
        let Some(run) = runs
            .iter()
            .find(|r| r.ids.iter().any(|x| x == &layout_id))
        else {
            bail!("Unknown layout: {layout_id}");
        };
        if preset != LayoutPreset::NoWebcam {
            check_camera_under_span(doc, run.start, run.end)?;
        }
        let next = core_set_layout_segment(doc, &layout_id, preset, pip_anchor);
        if next == *doc {
            bail!("This passage already uses this layout; nothing to change.");
        }
        *doc = next;
        Ok(json!({ "layoutSegments": layout_segments_json(doc) }))
    })
}

fn move_layout_boundary_tool(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let layout_id = require_id_alias(args, "id", "layoutId")?.to_owned();
    let time_sec = opt_finite(args, "atSec")?
        .or(opt_finite(args, "timeSec")?)
        .ok_or_else(|| anyhow::anyhow!("missing required number `atSec` (or `timeSec`)"))?;
    ensure!(time_sec >= 0.0, "layout boundary time must be non-negative");

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let runs = layout_runs(doc);
        let Some(idx) = runs
            .iter()
            .position(|r| r.ids.iter().any(|x| x == &layout_id))
        else {
            bail!("Unknown layout: {layout_id}");
        };
        if idx == 0 {
            bail!("Only an existing change after the first passage can be moved.");
        }
        let next = core_move_layout_boundary(doc, &layout_id, time_sec);
        *doc = next;
        Ok(json!({ "layoutSegments": layout_segments_json(doc) }))
    })
}

// ---------------------------------------------------------------------------
// 7. Audio tracks: addAudio, setAudio
// ---------------------------------------------------------------------------

fn first_free_head_ms(others: &[(f64, f64)], head_ms: f64, span_ms: f64) -> f64 {
    let mut sorted = others.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut head = head_ms.max(0.0);
    for (s, e) in sorted {
        if e <= head {
            continue;
        }
        if s >= head + span_ms {
            break;
        }
        head = e;
    }
    head
}

fn anchor_audio_fragments(
    pill: &AxcutAudioTrack,
    clips: &[AxcutClip],
) -> Vec<AxcutAudioTrack> {
    let group_id = track_group_id(pill).to_owned();
    if clips.is_empty() {
        return Vec::new();
    }
    let spans: Vec<ClipAnchorSpan> = clips.iter().map(ClipAnchorSpan::from).collect();
    let frags = ventilate_span_across_clips(pill.start_ms / 1000.0, pill.end_ms / 1000.0, &spans);
    if frags.is_empty() {
        return Vec::new();
    }
    let last_idx = frags.len() - 1;
    let mut elapsed_ms: u64 = 0;
    let mut out = Vec::with_capacity(frags.len());
    for (idx, f) in frags.into_iter().enumerate() {
        let c = &clips[f.clip_index];
        let f_start_ms = ((c.timeline_start_sec + f.local_start_sec) * 1000.0).round();
        let f_end_ms = ((c.timeline_start_sec + f.local_end_sec) * 1000.0).round();
        let span_ms = (f_end_ms - f_start_ms).max(0.0).round() as u64;
        if span_ms == 0 {
            continue;
        }
        let mut next = pill.clone();
        next.id = if idx == 0 {
            group_id.clone()
        } else {
            next_unique_id("audio")
        };
        next.track_id = Some(group_id.clone());
        next.clip_id = Some(c.id.clone());
        next.source_start_sec = Some(c.source_start_sec + f.local_start_sec);
        next.source_end_sec = Some(c.source_start_sec + f.local_end_sec);
        next.start_ms = f_start_ms;
        next.end_ms = f_end_ms;
        next.offset_ms = if pill.loop_enabled {
            pill.offset_ms
        } else {
            pill.offset_ms.saturating_add(elapsed_ms)
        };
        next.fade_in_ms = if idx == 0 { pill.fade_in_ms } else { 0 };
        next.fade_out_ms = if idx == last_idx { pill.fade_out_ms } else { 0 };
        elapsed_ms = elapsed_ms.saturating_add(span_ms);
        out.push(next);
    }
    out
}

fn place_audio_pill_in_doc(doc: &mut AxcutDocument, pill: AxcutAudioTrack) -> Result<Vec<AxcutAudioTrack>> {
    let group_id = track_group_id(&pill).to_owned();
    let others: Vec<(f64, f64)> = collapse_audio_tracks_to_pills(&doc.audio_tracks)
        .into_iter()
        .filter(|p| p.kind == pill.kind && track_group_id(p) != group_id)
        .map(|p| (p.start_ms, p.end_ms))
        .collect();
    let span_ms = (pill.end_ms - pill.start_ms).max(0.0);
    let placed_start = first_free_head_ms(&others, pill.start_ms, span_ms);
    let mut placed_pill = pill;
    placed_pill.start_ms = placed_start;
    placed_pill.end_ms = placed_start + span_ms;

    let fragments = anchor_audio_fragments(&placed_pill, &doc.timeline.clips);
    if fragments.is_empty() {
        return Err(covers_no_clip_err(
            "audio track",
            placed_pill.start_ms / 1000.0,
            placed_pill.end_ms / 1000.0,
            doc,
        ));
    }
    doc.audio_tracks
        .retain(|t| track_group_id(t) != group_id);
    doc.audio_tracks.extend(fragments.iter().cloned());
    Ok(fragments)
}

fn parse_audio_kind(raw: &str) -> Result<AudioTrackKind> {
    match raw {
        "voiceover" => Ok(AudioTrackKind::Voiceover),
        "music" => Ok(AudioTrackKind::Music),
        other => bail!("invalid audio `kind` `{other}`; expected \"voiceover\" or \"music\""),
    }
}

fn add_audio_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let asset_id = require_str(args, "assetId")?.to_owned();
    let start_sec = req_finite(args, "startSec")?;
    ensure!(start_sec >= 0.0, "`startSec` must be non-negative");
    let req_end_sec = opt_finite(args, "endSec")?;
    let kind = match args.get("kind").and_then(Value::as_str) {
        Some(k) => parse_audio_kind(k)?,
        None => AudioTrackKind::Music,
    };
    let offset_sec = opt_finite(args, "offsetSec")?.unwrap_or(0.0);
    ensure!(offset_sec >= 0.0, "`offsetSec` must be non-negative");
    let gain_db = opt_finite(args, "gainDb")?.unwrap_or(0.0);
    ensure!(
        (-60.0..=12.0).contains(&gain_db),
        "`gainDb` must be between -60 and 12"
    );
    let fade_in_ms = args.get("fadeInMs").and_then(Value::as_u64).unwrap_or(0);
    let fade_out_ms = args.get("fadeOutMs").and_then(Value::as_u64).unwrap_or(0);
    ensure!(
        fade_in_ms <= AUDIO_FADE_MAX_MS && fade_out_ms <= AUDIO_FADE_MAX_MS,
        "fadeInMs and fadeOutMs must be in 0..={AUDIO_FADE_MAX_MS}"
    );

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let Some(asset) = doc.assets.iter().find(|a| a.id == asset_id).cloned() else {
            let avail: Vec<String> = doc
                .assets
                .iter()
                .filter(|a| a.kind == AssetKind::Audio)
                .map(|a| format!("{} ({})", a.id, a.label))
                .collect();
            if avail.is_empty() {
                bail!("Unknown asset: {asset_id}. This project has no imported audio assets.");
            } else {
                bail!(
                    "Unknown asset: {asset_id}. Imported audio in this project: {}.",
                    avail.join(", ")
                );
            }
        };
        if asset.kind != AssetKind::Audio {
            bail!("Asset {asset_id} is video, not audio. Use insertClip to place video footage.");
        }
        let duration_sec = asset.duration_sec.unwrap_or(0.0);
        if duration_sec > 0.0 && offset_sec >= duration_sec {
            bail!("offsetSec {offset_sec}s is at or past the end of {asset_id} ({duration_sec}s).");
        }
        let end_sec = req_end_sec.unwrap_or_else(|| {
            let len = if duration_sec > 0.0 {
                duration_sec
            } else {
                DEFAULT_AGENT_AUDIO_SEC
            };
            start_sec + (len - offset_sec).max(0.1)
        });
        let (lo, hi) = if start_sec <= end_sec {
            (start_sec, end_sec)
        } else {
            (end_sec, start_sec)
        };
        ensure!(hi > lo, "audio span [{lo}, {hi}] must have positive duration");

        let track_id = next_unique_id("audio");
        let pill = AxcutAudioTrack {
            id: track_id.clone(),
            track_id: Some(track_id.clone()),
            start_ms: to_ms(lo),
            end_ms: to_ms(hi),
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            asset_id: asset.id.clone(),
            kind,
            duration_sec,
            offset_ms: to_ms(offset_sec) as u64,
            gain_db,
            level_keys: Vec::new(),
            loop_enabled: false,
            loop_start_sec: None,
            fade_in_ms,
            fade_out_ms,
            end_overflow_ms: None,
            muted: false,
            label: asset.label.clone(),
            origin: RegionOrigin::Agent,
        };
        let frags = place_audio_pill_in_doc(doc, pill)?;
        let ids: Vec<String> = frags.iter().map(|f| f.id.clone()).collect();
        let landed_start = frags
            .iter()
            .map(|f| f.start_ms)
            .fold(f64::INFINITY, f64::min)
            / 1000.0;
        let landed_end = frags.iter().map(|f| f.end_ms).fold(0.0_f64, f64::max) / 1000.0;
        Ok(json!({
            "audioId": track_id,
            "id": track_id,
            "ids": ids,
            "assetId": asset.id,
            "kind": kind,
            "startSec": round3(landed_start),
            "endSec": round3(landed_end),
            "offsetSec": round3(offset_sec),
            "gainDb": gain_db,
            "fadeInMs": fade_in_ms,
            "fadeOutMs": fade_out_ms,
        }))
    })
}

fn set_audio_tool(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let audio_id = require_id_alias(args, "id", "audioId")?.to_owned();
    let req_start = opt_finite(args, "startSec")?;
    let req_end = opt_finite(args, "endSec")?;
    let req_kind = match args.get("kind").and_then(Value::as_str) {
        Some(k) => Some(parse_audio_kind(k)?),
        None => None,
    };
    let req_offset = opt_finite(args, "offsetSec")?;
    if let Some(o) = req_offset {
        ensure!(o >= 0.0, "`offsetSec` must be non-negative");
    }
    let req_gain = opt_finite(args, "gainDb")?;
    if let Some(g) = req_gain {
        ensure!((-60.0..=12.0).contains(&g), "`gainDb` must be between -60 and 12");
    }
    let req_muted = args.get("muted").and_then(Value::as_bool);
    let req_loop = args.get("loop").and_then(Value::as_bool);
    let req_fade_in = args.get("fadeInMs").and_then(Value::as_u64);
    let req_fade_out = args.get("fadeOutMs").and_then(Value::as_u64);
    if let Some(fi) = req_fade_in {
        ensure!(fi <= AUDIO_FADE_MAX_MS, "`fadeInMs` must be <= {AUDIO_FADE_MAX_MS}");
    }
    if let Some(fo) = req_fade_out {
        ensure!(fo <= AUDIO_FADE_MAX_MS, "`fadeOutMs` must be <= {AUDIO_FADE_MAX_MS}");
    }

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let Some(pill) = collapse_audio_tracks_to_pills(&doc.audio_tracks)
            .into_iter()
            .find(|p| track_group_id(p) == audio_id)
        else {
            bail!("Unknown audio track: {audio_id}");
        };

        if let Some(offset_sec) = req_offset {
            let dur = doc
                .assets
                .iter()
                .find(|a| a.id == pill.asset_id)
                .and_then(|a| a.duration_sec)
                .unwrap_or(0.0);
            if dur > 0.0 && offset_sec >= dur {
                bail!("offsetSec {offset_sec}s is at or past the end of {} ({dur}s).", pill.asset_id);
            }
        }

        // Patch payload across all fragments of the track group.
        let mut group_indices: Vec<usize> = doc
            .audio_tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| track_group_id(t) == audio_id)
            .map(|(i, _)| i)
            .collect();
        group_indices.sort_by(|&a, &b| {
            doc.audio_tracks[a]
                .start_ms
                .total_cmp(&doc.audio_tracks[b].start_ms)
        });
        let first_idx = group_indices[0];
        let last_idx = *group_indices.last().unwrap();
        let base_offset_ms = doc.audio_tracks[first_idx].offset_ms as i64;
        let offset_delta_ms = req_offset.map(|s| to_ms(s) as i64 - base_offset_ms);

        for &i in &group_indices {
            let t = &mut doc.audio_tracks[i];
            if let Some(g) = req_gain {
                t.gain_db = g;
            }
            if let Some(m) = req_muted {
                t.muted = m;
            }
            if let Some(l) = req_loop {
                t.loop_enabled = l;
            }
            if let Some(fi) = req_fade_in {
                t.fade_in_ms = if i == first_idx { fi } else { 0 };
            }
            if let Some(fo) = req_fade_out {
                t.fade_out_ms = if i == last_idx { fo } else { 0 };
            }
            if let Some(delta) = offset_delta_ms {
                t.offset_ms = (t.offset_ms as i64 + delta).max(0) as u64;
            }
        }

        if req_start.is_some() || req_end.is_some() || req_kind.is_some() {
            let mut updated = collapse_audio_tracks_to_pills(&doc.audio_tracks)
                .into_iter()
                .find(|p| track_group_id(p) == audio_id)
                .unwrap_or(pill);
            let s = req_start.unwrap_or(updated.start_ms / 1000.0);
            let e = req_end.unwrap_or(updated.end_ms / 1000.0);
            let (lo, hi) = if s <= e { (s, e) } else { (e, s) };
            ensure!(lo >= 0.0 && hi > lo, "invalid audio span [{lo}, {hi}]");
            updated.id = audio_id.clone();
            updated.track_id = Some(audio_id.clone());
            updated.start_ms = to_ms(lo);
            updated.end_ms = to_ms(hi);
            if let Some(k) = req_kind {
                updated.kind = k;
            }
            place_audio_pill_in_doc(doc, updated)?;
        }

        let after = collapse_audio_tracks_to_pills(&doc.audio_tracks)
            .into_iter()
            .find(|p| track_group_id(p) == audio_id)
            .ok_or_else(|| anyhow::anyhow!("updated audio track `{audio_id}` not found"))?;
        Ok(json!({
            "audioId": audio_id,
            "id": audio_id,
            "kind": after.kind,
            "startSec": round_sec_from_ms(after.start_ms),
            "endSec": round_sec_from_ms(after.end_ms),
            "offsetSec": round_sec_from_ms(after.offset_ms as f64),
            "gainDb": after.gain_db,
            "muted": after.muted,
            "loop": after.loop_enabled,
            "fadeInMs": after.fade_in_ms,
            "fadeOutMs": after.fade_out_ms,
        }))
    })
}

// ---------------------------------------------------------------------------
// 8. Editor Settings, Aspect Ratio, & Style Presets
// ---------------------------------------------------------------------------

/// Security boundary validating wallpaper / webcamWallpaper (`parseStylePresetWallpaper` in v2.5).
/// Accepts only bundled `/wallpapers/wallpaper<N>.jpg`, CSS colours/gradients (no `url(`),
/// or base64 PNG/JPEG data URLs. Rejects arbitrary local paths and web URLs.
pub(super) fn validate_wallpaper_value(value: &str, key: &str) -> Result<String> {
    if value.starts_with("data:") {
        ensure!(
            value.len() <= STYLE_PRESET_DATA_URL_MAX_LEN,
            "{key} image is too large ({} characters; limit is {STYLE_PRESET_DATA_URL_MAX_LEN}).",
            value.len()
        );
        let b64 = value
            .strip_prefix("data:image/png;base64,")
            .or_else(|| value.strip_prefix("data:image/jpeg;base64,"))
            .ok_or_else(|| {
                anyhow::anyhow!("{key} image must be a base64 PNG or JPEG data URL.")
            })?;
        ensure!(
            !b64.is_empty()
                && b64
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'='),
            "{key} image must be a valid base64 PNG or JPEG data URL."
        );
        return Ok(value.to_owned());
    }

    // Legacy bundled `file://.../(resources/(assets/)?|public/)wallpapers/wallpaper<N>.jpg`
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("file://") {
        for marker in [
            "/resources/assets/wallpapers/",
            "/resources/wallpapers/",
            "/public/wallpapers/",
        ] {
            if let Some(idx) = lower.rfind(marker) {
                let tail = &lower[idx + marker.len()..];
                if let Some(digits) = tail
                    .strip_prefix("wallpaper")
                    .and_then(|s| s.strip_suffix(".jpg"))
                {
                    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                        return Ok(format!("/wallpapers/wallpaper{digits}.jpg"));
                    }
                }
            }
        }
        bail!("{key} must not be a local file path; use a bundled wallpaper, CSS colour/gradient, or PNG/JPEG data URL.");
    }

    if let Some(digits) = value
        .strip_prefix("/wallpapers/wallpaper")
        .and_then(|s| s.strip_suffix(".jpg"))
    {
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(value.to_owned());
        }
    }

    let trimmed = value.trim();
    if trimmed.len() <= CSS_WALLPAPER_MAX_LEN
        && !trimmed.to_ascii_lowercase().contains("url(")
        && (is_valid_hex_color(trimmed)
            || is_valid_css_color_fn(trimmed)
            || is_valid_css_gradient(trimmed))
    {
        return Ok(trimmed.to_owned());
    }

    bail!(
        "{key} must be a CSS colour, a CSS gradient, a bundled wallpaper (/wallpapers/wallpaper<N>.jpg), or an embedded base64 PNG/JPEG data URL — never a file path or web URL."
    );
}

fn is_valid_hex_color(s: &str) -> bool {
    let Some(hex) = s.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_css_color_fn(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if !lower.ends_with(')') {
        return false;
    }
    [
        "rgb(", "rgba(", "hsl(", "hsla(", "hwb(", "lab(", "lch(", "oklab(", "oklch(", "color(",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
}

fn is_valid_css_gradient(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if !lower.ends_with(')') {
        return false;
    }
    [
        "linear-gradient(",
        "radial-gradient(",
        "conic-gradient(",
        "repeating-linear-gradient(",
        "repeating-radial-gradient(",
        "repeating-conic-gradient(",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
}

fn validate_aspect_ratio_choice(doc: &AxcutDocument, value: &str) -> Result<()> {
    let current = read_effective_editor_settings(doc).aspect_ratio;
    if value == current || value == "native" {
        return Ok(());
    }
    let mut allowed: Vec<String> = Vec::new();
    if is_auto_format_available(doc) {
        allowed.push("auto".to_owned());
    }
    for &p in ASPECT_RATIO_PRESETS {
        allowed.push(p.to_owned());
    }
    for nf in collect_native_formats(doc) {
        if !allowed.contains(&nf.token) {
            allowed.push(nf.token);
        }
    }
    if allowed.iter().any(|a| a == value) {
        Ok(())
    } else {
        bail!(
            "aspectRatio {value:?} is not offered for this project. Use one of: {}.",
            allowed.join(", ")
        )
    }
}

fn apply_editor_settings_patch(doc: &mut AxcutDocument, patch_obj: &Map<String, Value>) -> Result<Vec<String>> {
    const ALLOWED_KEYS: &[&str] = &[
        "projectId",
        "wallpaper",
        "wallpaperMotion",
        "frame",
        "frameTheme",
        "aspectRatio",
        "formatFollowCursor",
        "shadowIntensity",
        "backgroundBlur",
        "motionBlurAmount",
        "depthOfField",
        "lutPreset",
        "lutCustomPath",
        "lutIntensity",
        "colorLut",
        "borderRadius",
        "padding",
        "webcamLayoutPreset",
        "webcamMaskShape",
        "webcamRoundness",
        "webcamMirrored",
        "webcamReactiveZoom",
        "webcamSizePreset",
        "webcamAnchor",
        "webcamCropRegion",
        "webcamCropPan",
        "webcamBackgroundMode",
        "webcamKeyingMethod",
        "webcamChromaKeyColor",
        "webcamChromaKeySimilarity",
        "webcamChromaKeySmoothness",
        "webcamChromaKeySpill",
        "webcamWallpaper",
        "webcamBlurIntensity",
        "audioGainDb",
        "recordingMuted",
        "mixToMono",
        "loudnessPreset",
        "loudnessTargetLufs",
        "recordingNormalization",
        "autoFocusAll",
        "cursor",
    ];
    for k in patch_obj.keys() {
        ensure!(
            ALLOWED_KEYS.contains(&k.as_str()),
            "Unknown editor setting `{k}`."
        );
    }

    let current = read_effective_editor_settings(doc);
    let mut writes: Map<String, Value> = Map::new();
    let mut applied_keys: Vec<String> = Vec::new();

    if let Some(v) = patch_obj.get("wallpaper") {
        let s = v.as_str().ok_or_else(|| anyhow::anyhow!("`wallpaper` must be a string"))?;
        let clean = validate_wallpaper_value(s, "wallpaper")?;
        writes.insert("wallpaper".into(), json!(clean));
        applied_keys.push("wallpaper".into());
    }
    if let Some(v) = patch_obj.get("wallpaperMotion") {
        let s = v.as_str().ok_or_else(|| anyhow::anyhow!("`wallpaperMotion` must be a string"))?;
        ensure!(WALLPAPER_MOTIONS.contains(&s), "invalid `wallpaperMotion` `{s}`");
        writes.insert("wallpaperMotion".into(), json!(s));
        applied_keys.push("wallpaperMotion".into());
    }
    if let Some(v) = patch_obj.get("frame") {
        let s = v.as_str().ok_or_else(|| anyhow::anyhow!("`frame` must be a string"))?;
        ensure!(RECORDING_FRAMES.contains(&s), "invalid `frame` `{s}`");
        writes.insert("frame".into(), json!(s));
        applied_keys.push("frame".into());
    }
    if let Some(v) = patch_obj.get("frameTheme") {
        let s = v.as_str().ok_or_else(|| anyhow::anyhow!("`frameTheme` must be a string"))?;
        ensure!(FRAME_THEMES.contains(&s), "invalid `frameTheme` `{s}`");
        writes.insert("frameTheme".into(), json!(s));
        applied_keys.push("frameTheme".into());
    }
    if let Some(v) = patch_obj.get("aspectRatio") {
        let s = v.as_str().ok_or_else(|| anyhow::anyhow!("`aspectRatio` must be a string"))?;
        validate_aspect_ratio_choice(doc, s)?;
        writes.insert("aspectRatio".into(), json!(s));
        applied_keys.push("aspectRatio".into());
        if s != "auto"
            && patch_obj.get("formatFollowCursor").is_none()
            && current.format_follow_cursor.is_none()
        {
            writes.insert("formatFollowCursor".into(), json!(true));
            applied_keys.push("formatFollowCursor".into());
        }
    }
    if let Some(v) = patch_obj.get("formatFollowCursor") {
        let b = v
            .as_bool()
            .ok_or_else(|| anyhow::anyhow!("`formatFollowCursor` must be a boolean"))?;
        writes.insert("formatFollowCursor".into(), json!(b));
        applied_keys.push("formatFollowCursor".into());
    }

    let check_bounded = |key: &str, min: f64, max: f64, writes: &mut Map<String, Value>, applied: &mut Vec<String>| -> Result<()> {
        if let Some(v) = patch_obj.get(key) {
            let n = v
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("`{key}` must be a number"))?;
            ensure!(
                n.is_finite() && (min..=max).contains(&n),
                "`{key}` must be in [{min}, {max}] (got {n})"
            );
            writes.insert(key.into(), json!(n));
            applied.push(key.into());
        }
        Ok(())
    };
    check_bounded("shadowIntensity", 0.0, 1.0, &mut writes, &mut applied_keys)?;
    check_bounded("backgroundBlur", 0.0, 1.0, &mut writes, &mut applied_keys)?;
    check_bounded("motionBlurAmount", 0.0, 1.0, &mut writes, &mut applied_keys)?;
    check_bounded("lutIntensity", 0.0, 1.0, &mut writes, &mut applied_keys)?;
    check_bounded("borderRadius", 0.0, 64.0, &mut writes, &mut applied_keys)?;
    check_bounded("padding", 0.0, 100.0, &mut writes, &mut applied_keys)?;
    check_bounded("webcamRoundness", 0.0, 1.0, &mut writes, &mut applied_keys)?;
    check_bounded("webcamSizePreset", 15.0, 60.0, &mut writes, &mut applied_keys)?;
    check_bounded("webcamBlurIntensity", 0.0, 1.0, &mut writes, &mut applied_keys)?;
    check_bounded("webcamChromaKeySimilarity", 0.0, 1.0, &mut writes, &mut applied_keys)?;
    check_bounded("webcamChromaKeySmoothness", 0.0, 1.0, &mut writes, &mut applied_keys)?;
    check_bounded("webcamChromaKeySpill", 0.0, 1.0, &mut writes, &mut applied_keys)?;
    check_bounded("audioGainDb", -12.0, 12.0, &mut writes, &mut applied_keys)?;

    for bool_key in [
        "depthOfField",
        "webcamMirrored",
        "webcamReactiveZoom",
        "recordingMuted",
        "mixToMono",
        "autoFocusAll",
    ] {
        if let Some(v) = patch_obj.get(bool_key) {
            let b = v
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("`{bool_key}` must be a boolean"))?;
            writes.insert(bool_key.into(), json!(b));
            if bool_key == "recordingMuted" {
                writes.insert("muteRecording".into(), json!(b));
            }
            applied_keys.push(bool_key.into());
        }
    }

    if let Some(v) = patch_obj
        .get("loudnessPreset")
        .or_else(|| patch_obj.get("recordingNormalization"))
    {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`loudnessPreset` must be a string"))?;
        let preset = openscreen_core::document::LoudnessPreset::parse_str(s).ok_or_else(|| {
            anyhow::anyhow!(
                "invalid `loudnessPreset` `{s}` (expected off, broadcast, podcast, youtube, or loud)"
            )
        })?;
        writes.insert("loudnessPreset".into(), json!(preset.as_str()));
        match preset.target_lufs() {
            Some(lufs) => {
                writes.insert("loudnessTargetLufs".into(), json!(lufs));
            }
            None => {
                writes.insert("loudnessTargetLufs".into(), Value::Null);
            }
        }
        applied_keys.push("loudnessPreset".into());
    } else if let Some(v) = patch_obj.get("loudnessTargetLufs") {
        let preset = if v.is_null() {
            openscreen_core::document::LoudnessPreset::Off
        } else {
            let n = v
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("`loudnessTargetLufs` must be a number or null"))?;
            openscreen_core::document::LoudnessPreset::from_target_lufs(Some(n)).ok_or_else(
                || {
                    anyhow::anyhow!(
                        "`loudnessTargetLufs` must be -23, -16, -14, -12, or null (got {n})"
                    )
                },
            )?
        };
        writes.insert("loudnessPreset".into(), json!(preset.as_str()));
        match preset.target_lufs() {
            Some(lufs) => {
                writes.insert("loudnessTargetLufs".into(), json!(lufs));
            }
            None => {
                writes.insert("loudnessTargetLufs".into(), Value::Null);
            }
        }
        applied_keys.push("loudnessTargetLufs".into());
    }

    if let Some(v) = patch_obj.get("colorLut") {
        if v.is_null() {
            writes.insert("lutPreset".into(), json!(openscreen_core::lut::LUT_PRESET_NONE));
            writes.insert("lutCustomPath".into(), Value::Null);
            writes.insert("lutIntensity".into(), json!(1.0));
            applied_keys.push("colorLut".into());
        } else {
            let obj = v
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("`colorLut` must be an object or null"))?;
            if let Some(p) = obj.get("preset") {
                if p.is_null() {
                    writes.insert("lutPreset".into(), json!(openscreen_core::lut::LUT_PRESET_NONE));
                } else {
                    let s = p
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("`colorLut.preset` must be a string"))?
                        .trim();
                    if let Some(rest) = s.strip_prefix(openscreen_core::lut::LUT_CUSTOM_PREFIX) {
                        let cp = rest.trim();
                        ensure!(!cp.is_empty(), "`colorLut.preset` custom path cannot be empty");
                        openscreen_core::lut::validate_cube_file(std::path::Path::new(cp))?;
                        writes.insert("lutPreset".into(), json!(openscreen_core::lut::LUT_PRESET_CUSTOM));
                        writes.insert("lutCustomPath".into(), json!(cp));
                    } else {
                        ensure!(
                            openscreen_core::lut::is_builtin_lut_id(s)
                                || s == openscreen_core::lut::LUT_PRESET_CUSTOM,
                            "invalid `colorLut.preset` `{s}`"
                        );
                        writes.insert("lutPreset".into(), json!(s));
                        if s != openscreen_core::lut::LUT_PRESET_CUSTOM {
                            writes.insert("lutCustomPath".into(), Value::Null);
                        }
                    }
                }
            }
            if let Some(cp_val) = obj.get("customPath") {
                if cp_val.is_null() {
                    writes.insert("lutCustomPath".into(), Value::Null);
                } else {
                    let cp = cp_val
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("`colorLut.customPath` must be a string or null"))?
                        .trim();
                    if cp.is_empty() {
                        writes.insert("lutCustomPath".into(), Value::Null);
                    } else {
                        openscreen_core::lut::validate_cube_file(std::path::Path::new(cp))?;
                        writes.insert("lutPreset".into(), json!(openscreen_core::lut::LUT_PRESET_CUSTOM));
                        writes.insert("lutCustomPath".into(), json!(cp));
                    }
                }
            }
            if let Some(iv) = obj.get("intensity") {
                let n = iv
                    .as_f64()
                    .ok_or_else(|| anyhow::anyhow!("`colorLut.intensity` must be a number"))?;
                ensure!(
                    n.is_finite() && (0.0..=1.0).contains(&n),
                    "`colorLut.intensity` must be in [0, 1] (got {n})"
                );
                writes.insert("lutIntensity".into(), json!(n));
            }
            applied_keys.push("colorLut".into());
        }
    }

    if let Some(v) = patch_obj.get("lutPreset") {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`lutPreset` must be a string"))?
            .trim();
        if let Some(rest) = s.strip_prefix(openscreen_core::lut::LUT_CUSTOM_PREFIX) {
            let cp = rest.trim();
            ensure!(!cp.is_empty(), "`lutPreset` custom path cannot be empty");
            openscreen_core::lut::validate_cube_file(std::path::Path::new(cp))?;
            writes.insert("lutPreset".into(), json!(openscreen_core::lut::LUT_PRESET_CUSTOM));
            writes.insert("lutCustomPath".into(), json!(cp));
        } else {
            ensure!(
                openscreen_core::lut::is_builtin_lut_id(s)
                    || s == openscreen_core::lut::LUT_PRESET_CUSTOM,
                "invalid `lutPreset` `{s}`; expected one of: {}, custom",
                openscreen_core::lut::BUILTIN_LUT_IDS.join(", ")
            );
            writes.insert("lutPreset".into(), json!(s));
            if s != openscreen_core::lut::LUT_PRESET_CUSTOM && patch_obj.get("lutCustomPath").is_none() {
                writes.insert("lutCustomPath".into(), Value::Null);
            }
        }
        applied_keys.push("lutPreset".into());
    }

    if let Some(v) = patch_obj.get("lutCustomPath") {
        if v.is_null() {
            writes.insert("lutCustomPath".into(), Value::Null);
            if patch_obj.get("lutPreset").is_none() && current.lut_preset == openscreen_core::lut::LUT_PRESET_CUSTOM {
                writes.insert("lutPreset".into(), json!(openscreen_core::lut::LUT_PRESET_NONE));
            }
        } else {
            let cp = v
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("`lutCustomPath` must be a string or null"))?
                .trim();
            if cp.is_empty() {
                writes.insert("lutCustomPath".into(), Value::Null);
                if patch_obj.get("lutPreset").is_none() && current.lut_preset == openscreen_core::lut::LUT_PRESET_CUSTOM {
                    writes.insert("lutPreset".into(), json!(openscreen_core::lut::LUT_PRESET_NONE));
                }
            } else {
                openscreen_core::lut::validate_cube_file(std::path::Path::new(cp))?;
                writes.insert("lutCustomPath".into(), json!(cp));
                if patch_obj.get("lutPreset").is_none() {
                    writes.insert("lutPreset".into(), json!(openscreen_core::lut::LUT_PRESET_CUSTOM));
                }
            }
        }
        applied_keys.push("lutCustomPath".into());
    }

    let mut new_layout_preset: Option<LayoutPreset> = None;
    if let Some(v) = patch_obj.get("webcamLayoutPreset") {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`webcamLayoutPreset` must be a string"))?;
        let (preset, pip_anchor) = parse_layout_choice(s, None)
            .ok_or_else(|| anyhow::anyhow!("invalid `webcamLayoutPreset` `{s}`"))?;
        writes.insert("webcamLayoutPreset".into(), json!(preset.as_str()));
        applied_keys.push("webcamLayoutPreset".into());
        if let Some(anc) = pip_anchor {
            if patch_obj.get("webcamAnchor").is_none() {
                writes.insert("webcamAnchor".into(), json!(anc.as_str()));
                applied_keys.push("webcamAnchor".into());
            }
        }
        new_layout_preset = Some(preset);
    }

    if let Some(v) = patch_obj.get("webcamMaskShape") {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`webcamMaskShape` must be a string"))?;
        ensure!(
            matches!(s, "rectangle" | "square"),
            "invalid `webcamMaskShape` `{s}`; expected rectangle or square"
        );
        writes.insert("webcamMaskShape".into(), json!(s));
        applied_keys.push("webcamMaskShape".into());
        if patch_obj.get("webcamRoundness").is_none() {
            let next_r = resolve_webcam_roundness_for_shape(
                &current.webcam_mask_shape,
                s,
                current.webcam_roundness,
            );
            if (next_r - current.webcam_roundness).abs() > 1e-6 {
                writes.insert("webcamRoundness".into(), json!(next_r));
                applied_keys.push("webcamRoundness".into());
            }
        }
    }

    if let Some(v) = patch_obj.get("webcamAnchor") {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`webcamAnchor` must be a string"))?;
        ensure!(WEBCAM_ANCHORS.contains(&s), "invalid `webcamAnchor` `{s}`");
        writes.insert("webcamAnchor".into(), json!(s));
        applied_keys.push("webcamAnchor".into());
    }

    let crop_in = if let Some(v) = patch_obj.get("webcamCropRegion") {
        let obj = v
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("`webcamCropRegion` must be an object"))?;
        let x = req_finite(v, "x")?;
        let y = req_finite(v, "y")?;
        let w = req_finite(v, "width")?;
        let h = req_finite(v, "height")?;
        ensure!(obj.len() == 4, "`webcamCropRegion` only accepts x, y, width, height");
        ensure!(
            (0.0..=1.0).contains(&x)
                && (0.0..=1.0).contains(&y)
                && (MIN_WEBCAM_CROP_SIZE - 1e-6..=1.0).contains(&w)
                && (MIN_WEBCAM_CROP_SIZE - 1e-6..=1.0).contains(&h),
            "`webcamCropRegion` out of bounds"
        );
        ensure!(
            (w - h).abs() < 1e-6,
            "width and height must be equal: the framing keeps the camera's proportions."
        );
        ensure!(
            x + w <= 1.0 + 1e-6 && y + h <= 1.0 + 1e-6,
            "The framing must stay inside the picture: x + width and y + height <= 1."
        );
        Some((x, y, w, h))
    } else {
        None
    };

    let pan_in = if let Some(v) = patch_obj.get("webcamCropPan") {
        let obj = v
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("`webcamCropPan` must be an object"))?;
        let x = req_finite(v, "x")?;
        let y = req_finite(v, "y")?;
        ensure!(obj.len() == 2, "`webcamCropPan` only accepts x and y");
        ensure!(
            (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y),
            "`webcamCropPan` coordinates must be in [0, 1]"
        );
        Some((x, y))
    } else {
        None
    };

    if let (Some((rx, ry, rw, rh)), Some((px, py))) = (crop_in, pan_in) {
        let agrees = (rx - px * (1.0 - rw)).abs() < 1e-6 && (ry - py * (1.0 - rh)).abs() < 1e-6;
        ensure!(
            agrees,
            "webcamCropRegion and webcamCropPan place the framing in two different spots."
        );
    }

    if crop_in.is_some() || pan_in.is_some() {
        let size = crop_in.map(|c| c.2).unwrap_or(current.webcam_crop_region.width);
        let (px, py) = pan_in.unwrap_or_else(|| {
            if let Some((rx, ry, rw, rh)) = crop_in {
                let x = if rw < 1.0 - 1e-6 {
                    (rx / (1.0 - rw)).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                let y = if rh < 1.0 - 1e-6 {
                    (ry / (1.0 - rh)).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                (x, y)
            } else {
                (current.webcam_crop_pan.x, current.webcam_crop_pan.y)
            }
        });
        writes.insert("webcamCropPan".into(), json!({ "x": px, "y": py }));
        writes.insert(
            "webcamCropRegion".into(),
            json!({
                "x": px * (1.0 - size),
                "y": py * (1.0 - size),
                "width": size,
                "height": size,
            }),
        );
        applied_keys.push("webcamCropPan".into());
        applied_keys.push("webcamCropRegion".into());
    }

    if let Some(v) = patch_obj.get("webcamBackgroundMode") {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`webcamBackgroundMode` must be a string"))?;
        ensure!(
            WEBCAM_BACKGROUND_MODES.contains(&s),
            "invalid `webcamBackgroundMode` `{s}`"
        );
        writes.insert("webcamBackgroundMode".into(), json!(s));
        applied_keys.push("webcamBackgroundMode".into());
    }
    if let Some(v) = patch_obj.get("webcamKeyingMethod") {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`webcamKeyingMethod` must be a string"))?;
        ensure!(
            WEBCAM_KEYING_METHODS.contains(&s),
            "invalid `webcamKeyingMethod` `{s}`; expected ai or chromakey"
        );
        writes.insert("webcamKeyingMethod".into(), json!(s));
        applied_keys.push("webcamKeyingMethod".into());
    }
    if let Some(v) = patch_obj.get("webcamChromaKeyColor") {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`webcamChromaKeyColor` must be a hex string"))?
            .trim();
        ensure!(
            s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid `webcamChromaKeyColor` `{s}`; expected #RRGGBB"
        );
        writes.insert("webcamChromaKeyColor".into(), json!(s.to_ascii_uppercase()));
        applied_keys.push("webcamChromaKeyColor".into());
    }
    if let Some(v) = patch_obj.get("webcamWallpaper") {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`webcamWallpaper` must be a string"))?;
        let clean = validate_wallpaper_value(s, "webcamWallpaper")?;
        writes.insert("webcamWallpaper".into(), json!(clean));
        applied_keys.push("webcamWallpaper".into());
    }

    if let Some(cv) = patch_obj.get("cursor") {
        let cobj = cv
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("`cursor` must be an object"))?;
        const ALLOWED_CURSOR: &[&str] = &[
            "show",
            "autoHide",
            "theme",
            "asArrow",
            "size",
            "smoothing",
            "motionBlur",
            "clickBounce",
            "clickImpact",
            "clickSound",
            "clickSoundGainDb",
            "model3d",
            "touchTrail",
        ];
        for ck in cobj.keys() {
            ensure!(
                ALLOWED_CURSOR.contains(&ck.as_str()),
                "Unknown cursor setting `cursor.{ck}`."
            );
        }
        if let Some(v) = cobj.get("show") {
            let b = v.as_bool().ok_or_else(|| anyhow::anyhow!("`cursor.show` must be boolean"))?;
            writes.insert("cursorShow".into(), json!(b));
            applied_keys.push("cursor.show".into());
        }
        if let Some(v) = cobj.get("autoHide") {
            let b = v
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("`cursor.autoHide` must be boolean"))?;
            writes.insert("cursorAutoHide".into(), json!(b));
            applied_keys.push("cursor.autoHide".into());
        }
        if let Some(v) = cobj.get("theme") {
            let s = v
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("`cursor.theme` must be string"))?;
            ensure!(
                CURSOR_THEME_ENTRIES.iter().any(|(id, _)| *id == s),
                "Unknown `cursor.theme` `{s}`."
            );
            writes.insert("cursorTheme".into(), json!(s));
            applied_keys.push("cursor.theme".into());
        }
        if let Some(v) = cobj.get("asArrow") {
            let arr = v
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("`cursor.asArrow` must be an array"))?;
            let mut list = Vec::new();
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("`cursor.asArrow` items must be strings"))?;
                ensure!(
                    CURSOR_KIND_IDS.contains(&s),
                    "Unknown cursor kind `{s}` in `cursor.asArrow`"
                );
                if !list.contains(&s) {
                    list.push(s);
                }
            }
            writes.insert("cursorAsArrow".into(), json!(list));
            applied_keys.push("cursor.asArrow".into());
        }
        for (ck, lk, min, max) in [
            ("size", "cursorSize", 0.5, 6.0),
            ("smoothing", "cursorSmoothing", 0.0, 1.0),
            ("motionBlur", "cursorMotionBlur", 0.0, 1.0),
            ("clickBounce", "cursorClickBounce", 0.0, 2.0),
            ("clickSoundGainDb", "cursorClickSoundGainDb", -24.0, 0.0),
        ] {
            if let Some(v) = cobj.get(ck) {
                let n = v
                    .as_f64()
                    .ok_or_else(|| anyhow::anyhow!("`cursor.{ck}` must be a number"))?;
                ensure!(
                    n.is_finite() && (min..=max).contains(&n),
                    "`cursor.{ck}` must be in [{min}, {max}]"
                );
                writes.insert(lk.into(), json!(n));
                applied_keys.push(format!("cursor.{ck}"));
            }
        }
        for (ck, lk) in [
            ("clickImpact", "cursorClickImpact"),
            ("clickSound", "cursorClickSound"),
            ("model3d", "cursorModel3d"),
            ("touchTrail", "cursorTouchTrail"),
        ] {
            if let Some(v) = cobj.get(ck) {
                let b = v
                    .as_bool()
                    .ok_or_else(|| anyhow::anyhow!("`cursor.{ck}` must be boolean"))?;
                writes.insert(lk.into(), json!(b));
                applied_keys.push(format!("cursor.{ck}"));
            }
        }
    }

    if applied_keys.is_empty() {
        bail!("Pass at least one setting; getCurrentDocument lists them under settings.");
    }

    // Apply writes inside `refit_after` so frame-placed annotations stay centred & fitted on aspect change.
    refit_after(doc, |d| {
        let root = d
            .legacy_editor
            .get_or_insert_with(|| Value::Object(Map::new()));
        if !root.is_object() {
            *root = Value::Object(Map::new());
        }
        if let Some(map) = root.as_object_mut() {
            for (k, v) in writes {
                map.insert(k, v);
            }
        }
        if let Some(preset) = new_layout_preset {
            if d.layout_regions.as_ref().is_some_and(|r| !r.is_empty()) {
                *d = set_default_layout_preset(d, preset);
            }
        }
    });

    Ok(applied_keys)
}

fn set_aspect_ratio_tool(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let aspect_ratio = require_str(args, "aspectRatio")?.to_owned();
    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let previous = read_effective_editor_settings(doc).aspect_ratio;
        let mut patch = Map::new();
        patch.insert("aspectRatio".into(), json!(aspect_ratio));
        apply_editor_settings_patch(doc, &patch)?;
        Ok(json!({
            "aspectRatio": aspect_ratio,
            "previous": previous,
        }))
    })
}

fn set_editor_settings_tool(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let obj = args
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("setEditorSettings arguments must be an object"))?
        .clone();

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let applied = apply_editor_settings_patch(doc, &obj)?;
        let inactive = inactive_settings(doc);
        let mut still_inactive = Map::new();
        for k in &applied {
            if let Some(reason) = inactive.get(k) {
                still_inactive.insert(k.clone(), reason.clone());
            }
        }
        let mut out = Map::new();
        out.insert("applied".into(), json!(applied));
        out.insert("settings".into(), settings_for_model(doc));
        if !still_inactive.is_empty() {
            out.insert("inactive".into(), Value::Object(still_inactive));
            out.insert(
                "inactiveNote".into(),
                json!("Stored, but these change nothing in the current state, for the reason given."),
            );
        }
        Ok(Value::Object(out))
    })
}

// ---------------------------------------------------------------------------
// Style Presets (built-in factory + optional disk presets under style-presets/)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresetCursorLook {
    size: f64,
    smoothing: f64,
    motion_blur: f64,
    click_bounce: f64,
    model3d: bool,
    #[serde(default)]
    touch_trail: bool,
    as_arrow: Vec<String>,
    click_impact: bool,
    click_sound: bool,
    click_sound_gain_db: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresetLook {
    wallpaper: String,
    wallpaper_motion: String,
    frame: String,
    frame_theme: String,
    aspect_ratio: String,
    shadow_intensity: f64,
    background_blur: f64,
    motion_blur_amount: f64,
    depth_of_field: bool,
    #[serde(default = "default_preset_lut")]
    lut_preset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lut_custom_path: Option<String>,
    #[serde(default = "default_preset_lut_intensity")]
    lut_intensity: f64,
    border_radius: f64,
    padding: f64,
    webcam_layout_preset: String,
    webcam_mask_shape: String,
    webcam_roundness: f64,
    webcam_mirrored: bool,
    webcam_reactive_zoom: bool,
    webcam_size_preset: f64,
    webcam_background_mode: String,
    webcam_wallpaper: String,
    webcam_blur_intensity: f64,
    cursor: PresetCursorLook,
    cursor_show: bool,
    cursor_auto_hide: bool,
    cursor_theme: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    loudness_preset: Option<String>,
}

#[derive(Debug, Clone)]
struct LoadedStylePreset {
    id: String,
    name: String,
    built_in: bool,
    for_new_projects: bool,
    look: PresetLook,
}

fn default_preset_lut() -> String {
    openscreen_core::lut::LUT_PRESET_NONE.to_owned()
}

fn default_preset_lut_intensity() -> f64 {
    1.0
}

fn factory_preset_look() -> PresetLook {
    PresetLook {
        wallpaper: DEFAULT_WALLPAPER.to_owned(),
        wallpaper_motion: "none".to_owned(),
        frame: "none".to_owned(),
        frame_theme: "light".to_owned(),
        aspect_ratio: "auto".to_owned(),
        shadow_intensity: 0.6,
        background_blur: 0.0,
        motion_blur_amount: 0.2,
        depth_of_field: true,
        lut_preset: openscreen_core::lut::LUT_PRESET_NONE.to_owned(),
        lut_custom_path: None,
        lut_intensity: 1.0,
        border_radius: 40.0,
        padding: 50.0,
        webcam_layout_preset: "picture-in-picture".to_owned(),
        webcam_mask_shape: "square".to_owned(),
        webcam_roundness: 0.7,
        webcam_mirrored: false,
        webcam_reactive_zoom: true,
        webcam_size_preset: 40.0,
        webcam_background_mode: "none".to_owned(),
        webcam_wallpaper: DEFAULT_WALLPAPER.to_owned(),
        webcam_blur_intensity: 0.5,
        cursor: PresetCursorLook {
            size: 3.6,
            smoothing: 0.3,
            motion_blur: 0.35,
            click_bounce: 1.0,
            model3d: false,
            touch_trail: false,
            as_arrow: DEFAULT_CURSOR_AS_ARROW
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            click_impact: false,
            click_sound: false,
            click_sound_gain_db: 0.0,
        },
        cursor_show: true,
        cursor_auto_hide: false,
        cursor_theme: "default".to_owned(),
        loudness_preset: None,
    }
}

fn preset_look_from_settings(s: &EffectiveEditorSettings) -> PresetLook {
    PresetLook {
        wallpaper: s.wallpaper.clone(),
        wallpaper_motion: s.wallpaper_motion.clone(),
        frame: s.frame.clone(),
        frame_theme: s.frame_theme.clone(),
        aspect_ratio: s.aspect_ratio.clone(),
        shadow_intensity: s.shadow_intensity,
        background_blur: s.background_blur,
        motion_blur_amount: s.motion_blur_amount,
        depth_of_field: s.depth_of_field,
        lut_preset: s.lut_preset.clone(),
        lut_custom_path: s.lut_custom_path.clone(),
        lut_intensity: s.lut_intensity,
        border_radius: s.border_radius,
        padding: s.padding,
        webcam_layout_preset: s.webcam_layout_preset.clone(),
        webcam_mask_shape: s.webcam_mask_shape.clone(),
        webcam_roundness: s.webcam_roundness,
        webcam_mirrored: s.webcam_mirrored,
        webcam_reactive_zoom: s.webcam_reactive_zoom,
        webcam_size_preset: s.webcam_size_preset,
        webcam_background_mode: s.webcam_background_mode.clone(),
        webcam_wallpaper: s.webcam_wallpaper.clone(),
        webcam_blur_intensity: s.webcam_blur_intensity,
        cursor: PresetCursorLook {
            size: s.cursor.size,
            smoothing: s.cursor.smoothing,
            motion_blur: s.cursor.motion_blur,
            click_bounce: s.cursor.click_bounce,
            model3d: s.cursor.model3d,
            touch_trail: s.cursor.touch_trail,
            as_arrow: s.cursor.as_arrow.clone(),
            click_impact: s.cursor.click_impact,
            click_sound: s.cursor.click_sound,
            click_sound_gain_db: s.cursor.click_sound_gain_db,
        },
        cursor_show: s.cursor.show,
        cursor_auto_hide: s.cursor.auto_hide,
        cursor_theme: s.cursor.theme.clone(),
        loudness_preset: Some(s.loudness_preset.clone()),
    }
}

fn parse_saved_preset_value(val: &Value, fallback_id: Option<&str>) -> Option<LoadedStylePreset> {
    let obj = val.as_object()?;
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| fallback_id.map(ToOwned::to_owned))?;
    if id == FACTORY_STYLE_PRESET_ID || id == "builtin_openscreen" {
        return None;
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())?
        .trim()
        .to_owned();
    let app = obj.get("appearance")?.as_object()?;

    // Support both v2.5 `.openscreenpreset` appearance shape and native V3 `StylePresetAppearance`.
    let base = factory_preset_look();
    let look = if let Ok(v25) = serde_json::from_value::<PresetLook>(Value::Object(app.clone())) {
        v25
    } else {
        // Native `presets_store.rs` schema adapter
        let wallpaper = app
            .get("wallpaperValue")
            .and_then(Value::as_str)
            .unwrap_or(&base.wallpaper)
            .to_owned();
        let wallpaper_motion = app
            .get("wallpaperMotion")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
            .filter(|s| WALLPAPER_MOTIONS.contains(&s.as_str()))
            .unwrap_or(base.wallpaper_motion);
        let bg_blur = app
            .get("bgBlurPct")
            .and_then(Value::as_f64)
            .map(|p| (p / 100.0).clamp(0.0, 1.0))
            .unwrap_or(base.background_blur);
        let aspect_ratio = app
            .get("aspectRatio")
            .and_then(Value::as_str)
            .unwrap_or(&base.aspect_ratio)
            .to_owned();
        let frame = app
            .get("frameStyle")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
            .filter(|s| RECORDING_FRAMES.contains(&s.as_str()))
            .unwrap_or(base.frame);
        let frame_theme = app
            .get("frameTheme")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
            .filter(|s| FRAME_THEMES.contains(&s.as_str()))
            .unwrap_or(base.frame_theme);
        let shadow_intensity = match app.get("shadowLevel").and_then(Value::as_str) {
            Some("none" | "None") => 0.0,
            Some("subtle" | "Subtle" | "low" | "Low") => 0.3,
            Some("medium" | "Medium") => 0.6,
            Some("strong" | "Strong" | "high" | "High") => 1.0,
            _ => base.shadow_intensity,
        };
        let padding = app
            .get("paddingPct")
            .and_then(Value::as_f64)
            .map(|v| v.clamp(0.0, 100.0))
            .unwrap_or(base.padding);
        let border_radius = app
            .get("roundnessPx")
            .and_then(Value::as_f64)
            .map(|v| v.clamp(0.0, 64.0))
            .unwrap_or(base.border_radius);
        let motion_blur_amount = app
            .get("motionBlurPct")
            .and_then(Value::as_f64)
            .map(|p| (p / 100.0).clamp(0.0, 1.0))
            .unwrap_or(base.motion_blur_amount);
        let cursor_theme = app
            .get("cursorTheme")
            .and_then(Value::as_str)
            .filter(|id| CURSOR_THEME_ENTRIES.iter().any(|(tid, _)| tid == id))
            .unwrap_or("default")
            .to_owned();
        let loudness_preset = app
            .get("loudnessPreset")
            .and_then(Value::as_str)
            .and_then(openscreen_core::document::LoudnessPreset::parse_str)
            .map(|p| p.as_str().to_owned());
        let lut_preset = app
            .get("lutPreset")
            .and_then(Value::as_str)
            .filter(|id| {
                openscreen_core::lut::is_builtin_lut_id(id)
                    || *id == openscreen_core::lut::LUT_PRESET_CUSTOM
            })
            .unwrap_or(openscreen_core::lut::LUT_PRESET_NONE)
            .to_owned();
        let lut_custom_path = app
            .get("lutCustomPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let lut_intensity = app
            .get("lutIntensity")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(1.0);
        PresetLook {
            wallpaper,
            wallpaper_motion,
            frame,
            frame_theme,
            aspect_ratio,
            shadow_intensity,
            background_blur: bg_blur,
            motion_blur_amount,
            lut_preset,
            lut_custom_path,
            lut_intensity,
            border_radius,
            padding,
            cursor_theme,
            loudness_preset,
            ..base
        }
    };

    // Enforce wallpaper security boundary even on disk-loaded presets.
    if validate_wallpaper_value(&look.wallpaper, "wallpaper").is_err()
        || validate_wallpaper_value(&look.webcam_wallpaper, "webcamWallpaper").is_err()
    {
        return None;
    }

    let for_new_projects = obj
        .get("defaultForNew")
        .or_else(|| obj.get("forNewProjects"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    Some(LoadedStylePreset {
        id,
        name,
        built_in: false,
        for_new_projects,
        look,
    })
}

fn parse_saved_preset_file(path: &std::path::Path) -> Option<LoadedStylePreset> {
    let raw = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let stem = path.file_stem()?.to_str()?;
    parse_saved_preset_value(&val, Some(stem))
}

fn load_all_style_presets(ctx: &McpCoreContext) -> Vec<LoadedStylePreset> {
    let mut rows = vec![LoadedStylePreset {
        id: FACTORY_STYLE_PRESET_ID.to_owned(),
        name: FACTORY_STYLE_PRESET_NAME.to_owned(),
        built_in: true,
        for_new_projects: false,
        look: factory_preset_look(),
    }];

    let mut custom = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::from([
        FACTORY_STYLE_PRESET_ID.to_owned(),
        "builtin_openscreen".to_owned(),
    ]);

    if let Some(perception) = ctx.perception.as_deref() {
        for raw_entry in perception.list_style_presets() {
            let entry_id = raw_entry.get("id").and_then(Value::as_str).unwrap_or("");
            if entry_id == FACTORY_STYLE_PRESET_ID || entry_id == "builtin_openscreen" {
                if raw_entry
                    .get("defaultForNew")
                    .or_else(|| raw_entry.get("forNewProjects"))
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    rows[0].for_new_projects = true;
                }
                continue;
            }
            if let Some(preset) = parse_saved_preset_value(&raw_entry, None) {
                if seen_ids.insert(preset.id.clone()) {
                    custom.push(preset);
                }
            }
        }
    }

    let mut candidate_dirs: Vec<PathBuf> = Vec::new();
    let root = ctx.store.projects_root();
    if let Some(parent) = root.parent() {
        candidate_dirs.push(parent.join("style-presets"));
    }
    candidate_dirs.push(root.join("style-presets"));

    for dir in candidate_dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for ent in entries.flatten() {
            let p = ent.path();
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
            if !matches!(ext, "json" | "openscreenpreset") {
                continue;
            }
            if let Some(preset) = parse_saved_preset_file(&p) {
                if seen_ids.insert(preset.id.clone()) {
                    custom.push(preset);
                }
            }
        }
    }
    custom.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    rows.extend(custom);
    rows
}

fn look_for_model(look: &PresetLook) -> Value {
    let mut copy = look.clone();
    copy.wallpaper = elide_data_url(&copy.wallpaper);
    copy.webcam_wallpaper = elide_data_url(&copy.webcam_wallpaper);
    serde_json::to_value(copy).unwrap_or_else(|_| json!({}))
}

fn list_style_presets_tool(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let doc = ctx.read_project(&project_id)?;
    let current_look = preset_look_from_settings(&read_effective_editor_settings(&doc));
    let rows = load_all_style_presets(ctx);
    let active_id = rows
        .iter()
        .find(|r| {
            let mut candidate = current_look.clone();
            if r.look.loudness_preset.is_none() {
                candidate.loudness_preset = None;
            }
            if (r.look.lut_intensity - candidate.lut_intensity).abs() <= 1e-4 {
                candidate.lut_intensity = r.look.lut_intensity;
            }
            r.look == candidate
        })
        .map(|r| r.id.clone());

    let presets: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut obj = Map::new();
            obj.insert("id".into(), json!(r.id));
            obj.insert("name".into(), json!(r.name));
            obj.insert("builtIn".into(), json!(r.built_in));
            obj.insert("active".into(), json!(active_id.as_deref() == Some(r.id.as_str())));
            if r.for_new_projects {
                obj.insert("forNewProjects".into(), json!(true));
            }
            obj.insert("look".into(), look_for_model(&r.look));
            Value::Object(obj)
        })
        .collect();

    McpCallToolResult::ok_json(&json!({ "presets": presets }))
}

fn apply_style_preset_tool(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let requested_id = require_str(args, "presetId")?.to_owned();
    let canonical_req = if requested_id == "builtin_openscreen" {
        FACTORY_STYLE_PRESET_ID.to_owned()
    } else {
        requested_id.clone()
    };

    let rows = load_all_style_presets(ctx);
    let Some(row) = rows.iter().find(|r| r.id == canonical_req).cloned() else {
        let known: Vec<String> = rows
            .iter()
            .map(|r| format!("{} ({})", r.id, r.name))
            .collect();
        bail!(
            "Unknown style preset: {requested_id}. The presets are: {}.",
            known.join(", ")
        );
    };

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let look = &row.look;
        let mut patch = Map::new();
        patch.insert("wallpaper".into(), json!(look.wallpaper));
        patch.insert("wallpaperMotion".into(), json!(look.wallpaper_motion));
        patch.insert("frame".into(), json!(look.frame));
        patch.insert("frameTheme".into(), json!(look.frame_theme));
        // Only apply aspectRatio if offered for this project (fallback keeps current aspect).
        if validate_aspect_ratio_choice(doc, &look.aspect_ratio).is_ok() {
            patch.insert("aspectRatio".into(), json!(look.aspect_ratio));
        }
        patch.insert("shadowIntensity".into(), json!(look.shadow_intensity));
        patch.insert("backgroundBlur".into(), json!(look.background_blur));
        patch.insert("motionBlurAmount".into(), json!(look.motion_blur_amount));
        patch.insert("depthOfField".into(), json!(look.depth_of_field));
        if let Some(cp) = look.lut_custom_path.as_deref() {
            if std::path::Path::new(cp).is_file() {
                patch.insert("lutPreset".into(), json!(look.lut_preset));
                patch.insert("lutCustomPath".into(), json!(cp));
            } else {
                patch.insert(
                    "lutPreset".into(),
                    json!(openscreen_core::lut::LUT_PRESET_NONE),
                );
                patch.insert("lutCustomPath".into(), Value::Null);
            }
        } else {
            patch.insert("lutPreset".into(), json!(look.lut_preset));
            patch.insert("lutCustomPath".into(), Value::Null);
        }
        patch.insert("lutIntensity".into(), json!(look.lut_intensity));
        patch.insert("borderRadius".into(), json!(look.border_radius));
        patch.insert("padding".into(), json!(look.padding));
        patch.insert("webcamLayoutPreset".into(), json!(look.webcam_layout_preset));
        patch.insert("webcamMaskShape".into(), json!(look.webcam_mask_shape));
        patch.insert("webcamRoundness".into(), json!(look.webcam_roundness));
        patch.insert("webcamMirrored".into(), json!(look.webcam_mirrored));
        patch.insert("webcamReactiveZoom".into(), json!(look.webcam_reactive_zoom));
        patch.insert("webcamSizePreset".into(), json!(look.webcam_size_preset));
        patch.insert("webcamBackgroundMode".into(), json!(look.webcam_background_mode));
        patch.insert("webcamWallpaper".into(), json!(look.webcam_wallpaper));
        patch.insert("webcamBlurIntensity".into(), json!(look.webcam_blur_intensity));
        patch.insert(
            "cursor".into(),
            json!({
                "show": look.cursor_show,
                "autoHide": look.cursor_auto_hide,
                "theme": look.cursor_theme,
                "asArrow": look.cursor.as_arrow,
                "size": look.cursor.size,
                "smoothing": look.cursor.smoothing,
                "motionBlur": look.cursor.motion_blur,
                "clickBounce": look.cursor.click_bounce,
                "clickImpact": look.cursor.click_impact,
                "clickSound": look.cursor.click_sound,
                "clickSoundGainDb": look.cursor.click_sound_gain_db,
                "model3d": look.cursor.model3d,
                "touchTrail": look.cursor.touch_trail,
            }),
        );
        if let Some(ref lp) = look.loudness_preset {
            patch.insert("loudnessPreset".into(), json!(lp));
        }

        apply_editor_settings_patch(doc, &patch)?;
        let inactive = inactive_settings(doc);
        let mut out = Map::new();
        out.insert("presetId".into(), json!(row.id));
        out.insert("name".into(), json!(row.name));
        out.insert("settings".into(), settings_for_model(doc));
        if !inactive.is_empty() {
            out.insert("inactive".into(), Value::Object(inactive));
        }
        Ok(Value::Object(out))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{call_tool, McpCoreContext};
    use openscreen_core::document::{
        create_empty_document, validate_document, AxcutAsset, AxcutAssetVideo, AxcutCameraTrack,
    };
    use openscreen_core::store::ProjectStore;

    fn setup_project(with_camera: bool, with_cursor: bool) -> (PathBuf, McpCoreContext, String) {
        let dir = std::env::temp_dir().join(format!("os_mcp_edit_{}", next_unique_id("t")));
        let projects_dir = dir.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();

        let vid1 = dir.join("take1.mp4");
        std::fs::write(&vid1, b"video1").unwrap();
        if with_cursor {
            std::fs::write(
                format!("{}.cursor.json", vid1.display()),
                r#"{"samples":[
                    {"timeMs":4000,"cx":0.30,"cy":0.40,"visible":true,"interactionType":"click"},
                    {"timeMs":4100,"cx":0.30,"cy":0.40,"visible":true,"interactionType":"mouseup"},
                    {"timeMs":4600,"cx":0.32,"cy":0.42,"visible":true,"interactionType":"click"},
                    {"timeMs":4700,"cx":0.32,"cy":0.42,"visible":true,"interactionType":"mouseup"}
                ]}"#,
            )
            .unwrap();
        }
        let vid2 = dir.join("take2.mp4");
        std::fs::write(&vid2, b"video2").unwrap();
        let music = dir.join("bed.mp3");
        std::fs::write(&music, b"audio").unwrap();

        let store = ProjectStore::new(&projects_dir);
        let mut doc = create_empty_document("p_edit", "Editing Test", "2026-12-26T00:00:00Z");
        doc.project.primary_asset_id = Some("a1".into());
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Take 1".into(),
            original_path: vid1.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(20.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 3840,
                height: 2160,
                fps: 60.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: with_camera.then(|| AxcutCameraTrack {
                source_path: "cam.mp4".into(),
                visible: true,
                ..Default::default()
            }),
        });
        doc.assets.push(AxcutAsset {
            id: "a2".into(),
            kind: AssetKind::Video,
            label: "Take 2".into(),
            original_path: vid2.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 30.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.assets.push(AxcutAsset {
            id: "aud1".into(),
            kind: AssetKind::Audio,
            label: "Music Bed".into(),
            original_path: music.to_string_lossy().into_owned(),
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
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(20.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 20.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Intro".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        store.save_project(doc).unwrap();

        let mut ctx = McpCoreContext::new(ProjectStore::new(&projects_dir), true);
        ctx.require_checkpoint_for_closed = false;
        (dir, ctx, "p_edit".into())
    }

    #[test]
    fn zooms_add_batch_auto_and_set_with_validation() {
        let (dir, ctx, pid) = setup_project(false, true);

        // addZooms: 2 valid + 1 out-of-range -> partial success (appliedCount=2, refusedCount=1)
        let batch = call_tool(
            &ctx,
            "addZooms",
            &json!({
                "projectId": pid,
                "zooms": [
                    { "startSec": 1.0, "endSec": 3.0, "depth": 3, "focus": { "cx": 0.4, "cy": 0.5 } },
                    { "startSec": 8.0, "endSec": 10.0, "customScale": 2.5 },
                    { "startSec": 50.0, "endSec": 55.0, "depth": 2 }
                ]
            }),
        );
        assert!(!batch.is_error, "{}", batch.first_text());
        let bval: Value = serde_json::from_str(&batch.first_text()).unwrap();
        assert_eq!(bval["requested"], 3);
        assert_eq!(bval["appliedCount"], 2);
        assert_eq!(bval["refusedCount"], 1);
        assert_eq!(bval["applied"][0]["renderedScale"], 1.8);
        assert_eq!(bval["applied"][1]["renderedScale"], 2.5);
        let z2_id = bval["applied"][1]["zoomId"].as_str().unwrap().to_owned();

        // addZooms fails when 0 land
        let all_bad = call_tool(
            &ctx,
            "addZooms",
            &json!({ "projectId": pid, "zooms": [{ "startSec": 90.0, "endSec": 95.0, "depth": 2 }] }),
        );
        assert!(all_bad.is_error);

        // setZoom refuses depth + customScale together
        let both = call_tool(
            &ctx,
            "setZoom",
            &json!({ "projectId": pid, "id": z2_id, "depth": 4, "customScale": 2.0 }),
        );
        assert!(both.is_error);

        // setZoom depth clears customScale and reports clearedCustomScale
        let upd = call_tool(
            &ctx,
            "setZoom",
            &json!({
                "projectId": pid,
                "id": z2_id,
                "depth": 4,
                "rotationPreset": "left",
                "hideCursor": true
            }),
        );
        assert!(!upd.is_error, "{}", upd.first_text());
        let uval: Value = serde_json::from_str(&upd.first_text()).unwrap();
        assert_eq!(uval["renderedScale"], 2.2);
        assert_eq!(uval["clearedCustomScale"], true);
        assert_eq!(uval["hideCursor"], true);

        // setZoom refuses overlap into z1
        let overlap = call_tool(
            &ctx,
            "setZoom",
            &json!({ "projectId": pid, "id": z2_id, "startSec": 2.0, "endSec": 4.0 }),
        );
        assert!(overlap.is_error);

        // addAutoZooms plans click zoom at ~4s (clear of existing [1,3] and [8,10])
        let auto = call_tool(&ctx, "addAutoZooms", &json!({ "projectId": pid }));
        assert!(!auto.is_error, "{}", auto.first_text());
        let aval: Value = serde_json::from_str(&auto.first_text()).unwrap();
        assert_eq!(aval["added"], 1);
        assert_eq!(aval["telemetry"][0]["status"], "ok");

        // Second addAutoZooms returns added: 0 (not an error!)
        let auto2 = call_tool(&ctx, "addAutoZooms", &json!({ "projectId": pid }));
        assert!(!auto2.is_error, "{}", auto2.first_text());
        let aval2: Value = serde_json::from_str(&auto2.first_text()).unwrap();
        assert_eq!(aval2["added"], 0);

        validate_document(&ctx.store.get_project(&pid).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trims_clips_replace_timeline_and_speed_tools() {
        let (dir, ctx, pid) = setup_project(false, false);

        // addTrims batch: 2 valid + 1 invalid
        let tr = call_tool(
            &ctx,
            "addTrims",
            &json!({
                "projectId": pid,
                "trims": [
                    { "startSec": 1.0, "endSec": 2.0, "reason": "um" },
                    { "startSec": 5.0, "endSec": 6.0, "reason": "pause" },
                    { "startSec": 3.0, "endSec": 3.0 }
                ]
            }),
        );
        assert!(!tr.is_error, "{}", tr.first_text());
        let tr_val: Value = serde_json::from_str(&tr.first_text()).unwrap();
        assert_eq!(tr_val["appliedCount"], 2);
        assert_eq!(tr_val["refusedCount"], 1);
        let trim_id = tr_val["applied"][0]["trimRangeId"].as_str().unwrap().to_owned();

        // setTrim
        let moved_tr = call_tool(
            &ctx,
            "setTrim",
            &json!({ "projectId": pid, "id": trim_id, "startSec": 1.2, "endSec": 2.4, "reason": "edited" }),
        );
        assert!(!moved_tr.is_error, "{}", moved_tr.first_text());

        // insertClip places a2 before c1
        let ins = call_tool(
            &ctx,
            "insertClip",
            &json!({
                "projectId": pid,
                "assetId": "a2",
                "sourceStartSec": 1.0,
                "sourceEndSec": 6.0,
                "beforeClipId": "c1",
                "label": "B-roll"
            }),
        );
        assert!(!ins.is_error, "{}", ins.first_text());
        let ins_val: Value = serde_json::from_str(&ins.first_text()).unwrap();
        let c2_id = ins_val["clipId"].as_str().unwrap().to_owned();
        assert_eq!(ins_val["clipOrder"], json!([c2_id, "c1"]));

        // insertClip rejects audio asset
        let bad_ins = call_tool(
            &ctx,
            "insertClip",
            &json!({ "projectId": pid, "assetId": "aud1" }),
        );
        assert!(bad_ins.is_error);

        // moveClip reorders c2 to the end
        let mv = call_tool(
            &ctx,
            "moveClip",
            &json!({ "projectId": pid, "clipId": c2_id, "beforeClipId": null }),
        );
        assert!(!mv.is_error, "{}", mv.first_text());
        let mv_val: Value = serde_json::from_str(&mv.first_text()).unwrap();
        assert_eq!(mv_val["clipOrder"], json!(["c1", c2_id]));

        // setClipRange updates range + crop + rotation=180
        let rng = call_tool(
            &ctx,
            "setClipRange",
            &json!({
                "projectId": pid,
                "clipId": c2_id,
                "sourceStartSec": 2.0,
                "sourceEndSec": 8.0,
                "cropRegion": { "x": 0.1, "y": 0.1, "width": 0.8, "height": 0.8 },
                "rotation": 180
            }),
        );
        assert!(!rng.is_error, "{}", rng.first_text());
        let rng_val: Value = serde_json::from_str(&rng.first_text()).unwrap();
        assert_eq!(rng_val["rotation"], 180);

        // duplicateClip
        let dup = call_tool(
            &ctx,
            "duplicateClip",
            &json!({ "projectId": pid, "clipId": c2_id }),
        );
        assert!(!dup.is_error, "{}", dup.first_text());
        let dup_id = serde_json::from_str::<Value>(&dup.first_text()).unwrap()["clipId"]
            .as_str()
            .unwrap()
            .to_owned();

        // removeClip removes duplicate & c2
        assert!(!call_tool(&ctx, "removeClip", &json!({ "projectId": pid, "clipId": dup_id })).is_error);
        assert!(!call_tool(&ctx, "removeClip", &json!({ "projectId": pid, "clipId": c2_id })).is_error);

        // replaceTimeline refuses non-ascending intervals
        let bad_rep = call_tool(
            &ctx,
            "replaceTimeline",
            &json!({
                "projectId": pid,
                "intervals": [{ "startSec": 10.0, "endSec": 20.0 }, { "startSec": 0.0, "endSec": 10.0 }]
            }),
        );
        assert!(bad_rep.is_error);

        // replaceTimeline succeeds on exact matching clip interval preserving clip ID
        let ok_rep = call_tool(
            &ctx,
            "replaceTimeline",
            &json!({ "projectId": pid, "intervals": [{ "startSec": 0.0, "endSec": 20.0 }] }),
        );
        assert!(!ok_rep.is_error, "{}", ok_rep.first_text());
        let ok_rep_val: Value = serde_json::from_str(&ok_rep.first_text()).unwrap();
        assert_eq!(ok_rep_val["preservedClipIds"], json!(["c1"]));

        // addSpeed + setSpeed
        let sp = call_tool(
            &ctx,
            "addSpeed",
            &json!({ "projectId": pid, "startSec": 3.0, "endSec": 7.0, "speed": 2.0 }),
        );
        assert!(!sp.is_error, "{}", sp.first_text());
        let sp_id = serde_json::from_str::<Value>(&sp.first_text()).unwrap()["speedId"]
            .as_str()
            .unwrap()
            .to_owned();

        let sp_upd = call_tool(
            &ctx,
            "setSpeed",
            &json!({ "projectId": pid, "id": sp_id, "startSec": 4.0, "endSec": 9.0, "speed": 3.0 }),
        );
        assert!(!sp_upd.is_error, "{}", sp_upd.first_text());
        let sp_upd_val: Value = serde_json::from_str(&sp_upd.first_text()).unwrap();
        assert_eq!(sp_upd_val["speed"], 3.0);

        validate_document(&ctx.store.get_project(&pid).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn annotations_layout_audio_settings_and_style_presets() {
        let (dir, ctx, pid) = setup_project(true, false);

        // addAnnotation (v2.5 mode) + setAnnotation retype + mismatch refusal
        let ann = call_tool(
            &ctx,
            "addAnnotation",
            &json!({
                "projectId": pid,
                "type": "text",
                "startSec": 1.0,
                "endSec": 4.0,
                "text": "Launch Day",
                "x": 50,
                "y": 25,
                "fontSize": 64,
                "fontFamily": "Oswald",
                "background": "none",
                "bold": true,
                "animation": "pop"
            }),
        );
        assert!(!ann.is_error, "{}", ann.first_text());
        let ann_val: Value = serde_json::from_str(&ann.first_text()).unwrap();
        let ann_id = ann_val["annotationId"].as_str().unwrap().to_owned();
        assert_eq!(ann_val["fontFamily"], "Oswald");
        assert_eq!(ann_val["background"], "none");

        // Reject blurData on a text annotation
        let bad_kind = call_tool(
            &ctx,
            "setAnnotation",
            &json!({
                "projectId": pid,
                "id": ann_id,
                "blurData": { "type": "blur", "shape": "rectangle" }
            }),
        );
        assert!(bad_kind.is_error);

        // Reject freehand blur
        let bad_free = call_tool(
            &ctx,
            "setAnnotation",
            &json!({
                "projectId": pid,
                "id": ann_id,
                "type": "blur",
                "blurData": { "type": "mosaic", "shape": "freehand" }
            }),
        );
        assert!(bad_free.is_error);

        // Retype text -> blur cleanly
        let to_blur = call_tool(
            &ctx,
            "setAnnotation",
            &json!({
                "projectId": pid,
                "id": ann_id,
                "type": "blur",
                "width": 25,
                "height": 15,
                "blurData": { "type": "blur", "shape": "oval", "intensity": 16 }
            }),
        );
        assert!(!to_blur.is_error, "{}", to_blur.first_text());
        let blur_val: Value = serde_json::from_str(&to_blur.first_text()).unwrap();
        assert_eq!(blur_val["type"], "blur");
        assert_eq!(blur_val["box"], "footage");

        // Layout: addLayoutChange + setLayoutPreset + moveLayoutBoundary
        let lc = call_tool(
            &ctx,
            "addLayoutChange",
            &json!({ "projectId": pid, "atSec": 5.0, "preset": "camera-only" }),
        );
        assert!(!lc.is_error, "{}", lc.first_text());
        let lc_val: Value = serde_json::from_str(&lc.first_text()).unwrap();
        let segs = lc_val["layoutSegments"].as_array().unwrap();
        assert_eq!(segs.len(), 2);
        let seg0_id = segs[0]["id"].as_str().unwrap().to_owned();
        let seg1_id = segs[1]["id"].as_str().unwrap().to_owned();

        // Moving first boundary refused
        assert!(call_tool(
            &ctx,
            "moveLayoutBoundary",
            &json!({ "projectId": pid, "id": seg0_id, "atSec": 2.0 }),
        )
        .is_error);

        // Move second boundary to 7.0s
        let mv_b = call_tool(
            &ctx,
            "moveLayoutBoundary",
            &json!({ "projectId": pid, "id": seg1_id, "atSec": 7.0 }),
        );
        assert!(!mv_b.is_error, "{}", mv_b.first_text());
        let mv_segs = serde_json::from_str::<Value>(&mv_b.first_text()).unwrap();
        assert_eq!(mv_segs["layoutSegments"][1]["startSec"], 7.0);

        // No-op setLayoutPreset refused; valid preset change succeeds
        assert!(call_tool(
            &ctx,
            "setLayoutPreset",
            &json!({ "projectId": pid, "id": seg1_id, "preset": "camera-only" }),
        )
        .is_error);
        let lp = call_tool(
            &ctx,
            "setLayoutPreset",
            &json!({ "projectId": pid, "id": seg1_id, "preset": "dual-frame" }),
        );
        assert!(!lp.is_error, "{}", lp.first_text());
        let lp_val: Value = serde_json::from_str(&lp.first_text()).unwrap();
        assert_eq!(lp_val["layoutSegments"][1]["preset"], "dual-frame");

        // Positioned PiP layout change (`pip-top-right`) creates a distinct PiP segment (#1627)
        let pip_tr = call_tool(
            &ctx,
            "addLayoutChange",
            &json!({ "projectId": pid, "atSec": 3.0, "preset": "pip-top-right" }),
        );
        assert!(!pip_tr.is_error, "{}", pip_tr.first_text());
        let pip_val: Value = serde_json::from_str(&pip_tr.first_text()).unwrap();
        let pip_segs = pip_val["layoutSegments"].as_array().unwrap();
        assert_eq!(pip_segs.len(), 3);
        assert_eq!(pip_segs[0]["preset"], "picture-in-picture");
        assert_eq!(pip_segs[0]["pipAnchor"], "bottom-right");
        assert_eq!(pip_segs[1]["preset"], "picture-in-picture");
        assert_eq!(pip_segs[1]["pipAnchor"], "top-right");
        assert_eq!(pip_segs[2]["preset"], "dual-frame");

        // Audio: addAudio + setAudio
        let aud = call_tool(
            &ctx,
            "addAudio",
            &json!({
                "projectId": pid,
                "assetId": "aud1",
                "startSec": 2.0,
                "endSec": 10.0,
                "kind": "music",
                "gainDb": -12.0,
                "fadeInMs": 500,
                "fadeOutMs": 1000
            }),
        );
        assert!(!aud.is_error, "{}", aud.first_text());
        let aud_id = serde_json::from_str::<Value>(&aud.first_text()).unwrap()["audioId"]
            .as_str()
            .unwrap()
            .to_owned();
        let aud_upd = call_tool(
            &ctx,
            "setAudio",
            &json!({
                "projectId": pid,
                "id": aud_id,
                "gainDb": -18.0,
                "muted": true,
                "kind": "voiceover"
            }),
        );
        assert!(!aud_upd.is_error, "{}", aud_upd.first_text());

        // setAspectRatio + setEditorSettings security boundary
        let ar = call_tool(
            &ctx,
            "setAspectRatio",
            &json!({ "projectId": pid, "aspectRatio": "9:16" }),
        );
        assert!(!ar.is_error, "{}", ar.first_text());

        // Wallpaper security boundary rejects arbitrary file paths & web URLs
        assert!(call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "wallpaper": "C:\\Users\\secret.png" }),
        )
        .is_error);
        assert!(call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "wallpaper": "https://evil.example/bg.png" }),
        )
        .is_error);
        assert!(call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "wallpaper": "linear-gradient(url(http://x))" }),
        )
        .is_error);

        // Valid editor settings patch succeeds and reports inactive knobs
        let es = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "wallpaper": "#1e1e2e",
                "wallpaperMotion": "drift",
                "padding": 30,
                "borderRadius": 24,
                "frame": "laptop",
                "frameTheme": "dark",
                "cursor": { "theme": "studio-ink", "size": 4.0, "clickImpact": true }
            }),
        );
        assert!(!es.is_error, "{}", es.first_text());
        let es_val: Value = serde_json::from_str(&es.first_text()).unwrap();
        assert_eq!(es_val["settings"]["padding"], 30.0);
        assert!(es_val["inactive"]["wallpaperMotion"].is_string());

        // Cursor size range accepts down to 0.5× (#1847) and rejects < 0.5× or > 6.0×
        let cs_min = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "cursor": { "size": 0.5 } }),
        );
        assert!(!cs_min.is_error, "{}", cs_min.first_text());
        let cs_min_val: Value = serde_json::from_str(&cs_min.first_text()).unwrap();
        assert_eq!(cs_min_val["settings"]["cursor"]["size"], 0.5);
        assert!(call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "cursor": { "size": 0.4 } }),
        )
        .is_error);
        assert!(call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "cursor": { "size": 6.1 } }),
        )
        .is_error);

        // Style presets: list + apply built-in factory preset without touching content
        let lp_res = call_tool(&ctx, "listStylePresets", &json!({ "projectId": pid }));
        assert!(!lp_res.is_error, "{}", lp_res.first_text());
        let lp_val: Value = serde_json::from_str(&lp_res.first_text()).unwrap();
        assert_eq!(lp_val["presets"][0]["id"], FACTORY_STYLE_PRESET_ID);
        assert_eq!(lp_val["presets"][0]["active"], false);

        let before_clips = ctx.store.get_project(&pid).unwrap().timeline.clips.clone();
        let ap_res = call_tool(
            &ctx,
            "applyStylePreset",
            &json!({ "projectId": pid, "presetId": FACTORY_STYLE_PRESET_ID }),
        );
        assert!(!ap_res.is_error, "{}", ap_res.first_text());
        let after_doc = ctx.store.get_project(&pid).unwrap();
        assert_eq!(after_doc.timeline.clips, before_clips);
        assert_eq!(read_effective_editor_settings(&after_doc).padding, 50.0);
        validate_document(&after_doc).unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn touch_cursor_and_chroma_key_settings_and_inactive_rules_work() {
        let (dir, ctx, pid) = setup_project(true, true);

        // 1. Touch cursor theme + Drag trail + pointer-only knobs reported inactive (#1417)
        let touch_res = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "cursor": {
                    "theme": "touch",
                    "touchTrail": true,
                    "model3d": true,
                    "motionBlur": 0.4,
                    "clickBounce": 1.2
                }
            }),
        );
        assert!(!touch_res.is_error, "{}", touch_res.first_text());
        let tv: Value = serde_json::from_str(&touch_res.first_text()).unwrap();
        assert_eq!(tv["settings"]["cursor"]["theme"], "touch");
        assert_eq!(tv["settings"]["cursor"]["touchTrail"], true);
        assert!(tv["inactive"]["cursor.model3d"].is_string());
        assert!(tv["inactive"]["cursor.motionBlur"].is_string());
        assert!(tv["inactive"]["cursor.clickBounce"].is_string());
        assert!(tv["inactive"]["cursor.touchTrail"].is_null());

        // Switching back to default marks touchTrail inactive
        let def_res = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "cursor": { "theme": "default", "touchTrail": true }
            }),
        );
        assert!(!def_res.is_error, "{}", def_res.first_text());
        let dv: Value = serde_json::from_str(&def_res.first_text()).unwrap();
        assert!(dv["inactive"]["cursor.touchTrail"].is_string());

        // 2. Green screen keying inside Cutout/Blur/Custom (#1321)
        let ck_res = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "webcamBackgroundMode": "blur",
                "webcamKeyingMethod": "chromakey",
                "webcamChromaKeyColor": "#00ff00",
                "webcamChromaKeySimilarity": 0.45,
                "webcamChromaKeySmoothness": 0.15,
                "webcamChromaKeySpill": 0.5
            }),
        );
        assert!(!ck_res.is_error, "{}", ck_res.first_text());
        let ckv: Value = serde_json::from_str(&ck_res.first_text()).unwrap();
        assert_eq!(ckv["settings"]["webcamBackgroundMode"], "blur");
        assert_eq!(ckv["settings"]["webcamKeyingMethod"], "chromakey");
        assert_eq!(ckv["settings"]["webcamChromaKeyColor"], "#00FF00");
        assert!(ckv["inactive"]["webcamChromaKeyColor"].is_null());

        // Invalid chroma key hex is refused cleanly
        assert!(call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "webcamChromaKeyColor": "green" }),
        )
        .is_error);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mix_to_mono_and_loudness_preset_round_trip_via_mcp_editor_settings() {
        let (dir, ctx, pid) = setup_project(false, false);

        // Defaults preserve backward compatibility: mixToMono = false, loudnessPreset = "podcast" (-16 LUFS).
        let doc0 = ctx.store.get_project(&pid).unwrap();
        let s0 = read_effective_editor_settings(&doc0);
        assert!(!s0.mix_to_mono);
        assert_eq!(s0.loudness_preset, "podcast");
        assert_eq!(s0.loudness_target_lufs, Some(-16.0));

        // Update mixToMono + loudnessPreset via setEditorSettings
        let res = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "mixToMono": true,
                "loudnessPreset": "youtube"
            }),
        );
        assert!(!res.is_error, "{}", res.first_text());
        let v: Value = serde_json::from_str(&res.first_text()).unwrap();
        assert_eq!(v["settings"]["mixToMono"], true);
        assert_eq!(v["settings"]["loudnessPreset"], "youtube");
        assert_eq!(v["settings"]["loudnessTargetLufs"], -14.0);

        // Set loudnessPreset to "off" -> loudnessTargetLufs omitted/null
        let off_res = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "loudnessPreset": "off"
            }),
        );
        assert!(!off_res.is_error, "{}", off_res.first_text());
        let off_v: Value = serde_json::from_str(&off_res.first_text()).unwrap();
        assert_eq!(off_v["settings"]["loudnessPreset"], "off");
        assert!(off_v["settings"]["loudnessTargetLufs"].is_null());

        // Set via loudnessTargetLufs (-23 -> broadcast, -12 -> loud)
        let bc_res = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "loudnessTargetLufs": -23.0
            }),
        );
        assert!(!bc_res.is_error, "{}", bc_res.first_text());
        let bc_v: Value = serde_json::from_str(&bc_res.first_text()).unwrap();
        assert_eq!(bc_v["settings"]["loudnessPreset"], "broadcast");
        assert_eq!(bc_v["settings"]["loudnessTargetLufs"], -23.0);

        // Invalid preset rejected cleanly
        assert!(call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "loudnessPreset": "cinema" }),
        )
        .is_error);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn color_lut_settings_and_custom_cube_validation_work() {
        let (dir, ctx, pid) = setup_project(true, true);

        // Built-in preset + intensity round-trip
        let res = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "lutPreset": "teal-orange",
                "lutIntensity": 0.65
            }),
        );
        assert!(!res.is_error, "{}", res.first_text());
        let val: Value = serde_json::from_str(&res.first_text()).unwrap();
        assert_eq!(val["settings"]["lutPreset"], "teal-orange");
        assert!((val["settings"]["lutIntensity"].as_f64().unwrap() - 0.65).abs() < 1e-5);
        assert!(val["inactive"]["lutIntensity"].is_null());

        // Unknown built-in preset is rejected cleanly
        assert!(call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "lutPreset": "not-a-lut" }),
        )
        .is_error);

        // Valid custom .cube file succeeds
        let cube_path = dir.join("studio_grade.cube");
        std::fs::write(
            &cube_path,
            "TITLE \"Studio\"\nLUT_3D_SIZE 2\n\
             0 0 0\n1 0 0\n0 1 0\n1 1 0\n\
             0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
        )
        .unwrap();
        let custom_res = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "lutCustomPath": cube_path.to_string_lossy().to_string(),
                "lutIntensity": 0.8
            }),
        );
        assert!(!custom_res.is_error, "{}", custom_res.first_text());
        let cv: Value = serde_json::from_str(&custom_res.first_text()).unwrap();
        assert_eq!(cv["settings"]["lutPreset"], "custom");
        assert_eq!(
            cv["settings"]["lutCustomPath"],
            cube_path.to_string_lossy().to_string()
        );

        // Malformed custom .cube file is refused cleanly
        let bad_cube = dir.join("broken.cube");
        std::fs::write(&bad_cube, "LUT_3D_SIZE 4\n0 0 0\n").unwrap();
        assert!(call_tool(
            &ctx,
            "setEditorSettings",
            &json!({
                "projectId": pid,
                "lutCustomPath": bad_cube.to_string_lossy().to_string()
            }),
        )
        .is_error);

        // Resetting to "none" clears active LUT and reports lutIntensity inactive
        let reset_res = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "lutPreset": "none", "lutIntensity": 0.5 }),
        );
        assert!(!reset_res.is_error, "{}", reset_res.first_text());
        let rv: Value = serde_json::from_str(&reset_res.first_text()).unwrap();
        assert_eq!(rv["settings"]["lutPreset"], "none");
        assert!(rv["inactive"]["lutIntensity"].is_string());

        // Factory preset resets color LUT cleanly
        let _ = call_tool(
            &ctx,
            "setEditorSettings",
            &json!({ "projectId": pid, "lutPreset": "clean-bw", "lutIntensity": 1.0 }),
        );
        let ap_res = call_tool(
            &ctx,
            "applyStylePreset",
            &json!({ "projectId": pid, "presetId": FACTORY_STYLE_PRESET_ID }),
        );
        assert!(!ap_res.is_error, "{}", ap_res.first_text());
        let after_doc = ctx.store.get_project(&pid).unwrap();
        assert_eq!(read_effective_editor_settings(&after_doc).lut_preset, "none");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

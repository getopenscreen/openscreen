//! Transcript V3 tools. The native document engine owns projection, edits and
//! restoration. Rendering and credentials live in the host, never in the DSL.
use super::{
    apply_project_mutation, consent_refusal, require_str, McpAvatarReference, McpCallToolResult,
    McpCoreContext, McpSpeechBackend, McpToolAnnotations, McpToolDefinition,
};
use anyhow::{ensure, Context, Result};
use openscreen_core::{
    document::AxcutDocument,
    narration::{self, Sheet},
    narration_dsl::{NarrationEdit, NarrationMode, NarrationTarget},
};
use serde_json::{json, Value};
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn definitions() -> [McpToolDefinition; 4] {
    let target = json!({
        "type":"object","additionalProperties":false,
        "description":"Unicode scalar offsets in getNarration.text, [start,end). Equal offsets place a caret. Re-read offsets after each edit.",
        "properties":{"start":{"type":"integer","minimum":0},"end":{"type":"integer","minimum":0}},
        "required":["start","end"]
    });
    let reference = json!({
        "type":"object","additionalProperties":false,
        "description":"Optional consented local fallback for this call only. Repeat the identical reference at generation with the latest reviewId. Does not change the saved avatar or open a device.",
        "properties":{
            "videoSamplePath":{"type":"string","minLength":1,"description":"Absolute local MP4, 1–60 seconds, up to 128 MiB."},
            "voiceSamplePath":{"type":"string","minLength":1,"description":"Optional absolute WAV, 1–60 seconds, up to 16 MiB, for automatic speaker cloning."},
            "voiceTranscript":{"type":"string","maxLength":4096}
        },"required":["videoSamplePath"]
    });
    let project = json!({"type":"string","minLength":1});
    let read = json!({
        "type":"object","additionalProperties":false,"properties":{"projectId":project},"required":["projectId"]
    });
    let read_only = McpToolAnnotations {
        read_only_hint: true,
        destructive_hint: false,
        open_world_hint: false,
    };
    [
        McpToolDefinition{
            name:"getNarration",
            description:"Read the current multi-clip Transcript, including silence, cut markers, restorable cameraPassages, source and timeline times, voice and camera requests. Use piece offsets for editNarration.",
            input_schema:read.clone(),annotations:read_only.clone(),
        },
        McpToolDefinition{
            name:"editNarration",
            description:"Edit a closed project locally after createCheckpoint. Insert creates a freeze-frame clip. Overtype uses existing time. Preview a write with preview=true and use extendIfNeeded for a freeze frame only when the text needs more time. Erase keeps footage, cut shortens playback. Set voice and camera independently or fill missing media. Restore one layer by occurrence and source time. This never calls a provider.",
            input_schema:json!({
                "type":"object","additionalProperties":false,
                "properties":{
                    "projectId":project,
                    "preview":{"type":"boolean","default":false,"description":"Simulate a write without rendering or saving. Returns the original revision, projected text, shortageSec and extendedBySec."},
                    "expectedRevision":{"type":"string","description":"Optional revision from the previous getNarration or editNarration. Reject stale character offsets."},
                    "edit":{"type":"object","oneOf":[
                        {"properties":{"op":{"const":"write"},"target":target,"mode":{"enum":["insert","overtype"]},"text":{"type":"string","minLength":1},"extendIfNeeded":{"type":"boolean","default":false}},"required":["op","target","mode","text"],"additionalProperties":false},
                        {"properties":{"op":{"const":"take"},"mode":{"enum":["insert","overtype"]},"atSec":{"type":"number","minimum":0},"durationSec":{"type":"number","exclusiveMinimum":0},"text":{"type":"string"},"voicePath":{"type":"string","description":"Optional absolute path to the recorded WAV. Omit for text only. Keep the referenced file."}},"required":["op","atSec","mode","durationSec","text"],"additionalProperties":false},
                        {"properties":{"op":{"enum":["erase","cut"]},"target":target},"required":["op","target"],"additionalProperties":false},
                        {"properties":{"op":{"const":"setMedia"},"target":target,"voice":{"type":"boolean"},"camera":{"type":"boolean"}},"required":["op","target"],"anyOf":[{"required":["voice"]},{"required":["camera"]}],"additionalProperties":false},
                        {"properties":{"op":{"const":"fill"},"voice":{"type":"boolean"},"camera":{"type":"boolean"}},"required":["op","voice","camera"],"additionalProperties":false},
                        {"properties":{"op":{"const":"restore"},"clipId":{"type":"string"},"sourceSec":{"type":"number","minimum":0},"layer":{"enum":["voice","camera","cut"]}},"required":["op","clipId","sourceSec","layer"],"additionalProperties":false},
                        {"properties":{"op":{"const":"duplicate"},"clipId":{"type":"string"}},"required":["op","clipId"],"additionalProperties":false}
                    ]}
                },"required":["projectId","edit"]
            }),
            annotations:McpToolAnnotations{read_only_hint:false,destructive_hint:true,open_world_hint:false},
        },
        McpToolDefinition{
            name:"reviewNarration",
            description:"Preview pending voice and video-to-video lip-sync, cache hits, costs requiring confirmation, skipped silent spans and setup issues. No rendering, network upload or provider charges.",
            input_schema:json!({"type":"object","additionalProperties":false,
                "properties":{"projectId":project,"avatarReference":reference},"required":["projectId"]
            }),annotations:read_only,
        },
        McpToolDefinition{
            name:"generateNarration",
            description:"Apply pending voice and camera with the shared native renderer. Cached-only by default. For paid jobs, obtain explicit user approval for the latest reviewNarration result, then supply that reviewId and allowPaid=true.",
            input_schema:json!({
                "type":"object","additionalProperties":false,"properties":{
                    "projectId":project,
                    "avatarReference":reference,
                    "allowPaid":{"type":"boolean","default":false},
                    "reviewId":{"type":"string","description":"Confirmation bound to the reviewed media plan, required for provider calls."}
                },"required":["projectId"]
            }),
            annotations:McpToolAnnotations{read_only_hint:false,destructive_hint:false,open_world_hint:true},
        },
    ]
}

fn host(ctx: &McpCoreContext) -> Result<&dyn McpSpeechBackend> {
    ctx.speech_backend
        .as_deref()
        .context("No native media host. Use openscreen-cli mcp or openscreen-mcp")
}

fn revision(view: &Value) -> String {
    let mut hash = DefaultHasher::new();
    for field in ["text", "pieces", "cuts", "cameraPassages", "requests"] {
        view[field].to_string().hash(&mut hash);
    }
    format!("{:016x}", hash.finish())
}

fn with_revision(mut view: Value) -> Value {
    view["revision"] = Value::String(revision(&view));
    view
}

fn apply(ctx: &McpCoreContext, doc: &mut AxcutDocument, edit: NarrationEdit) -> Result<Value> {
    if let NarrationEdit::Take {
        voice_path: Some(path),
        duration_sec,
        ..
    } = &edit
    {
        host(ctx)?.validate_narration_take(path, *duration_sec)?;
    }
    let view = narration::edit(doc, edit)?;
    // Core creates immutable paths for holds. A headless transaction must
    // produce the actual MP4 before the project referring to it can be saved.
    if doc.timeline.clips.iter().any(|clip| {
        clip.inserted_speech
            .as_ref()
            .is_some_and(|meta| meta.provider == openscreen_core::narration_clips::PROVIDER)
    }) {
        host(ctx)?.render_narration_holds(doc)?;
    }
    Ok(with_revision(view))
}

fn checked_revision(doc: &AxcutDocument, args: &Value) -> Result<String> {
    let current = revision(&narration::inspect(doc)?);
    if let Some(expected) = args.get("expectedRevision") {
        ensure!(
            expected.as_str() == Some(current.as_str()),
            "Transcript changed. Call getNarration for the current offsets."
        );
    }
    Ok(current)
}

pub(super) fn call(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let id = require_str(args, "projectId")?;
    let reference: Option<McpAvatarReference> = if let Some(value) = args.get("avatarReference") {
        ensure!(
            matches!(name, "reviewNarration" | "generateNarration"),
            "Use avatarReference only for review and generation"
        );
        if !ctx.edits_enabled() {
            return consent_refusal(name);
        }
        Some(serde_json::from_value(value.clone())?)
    } else {
        None
    };
    match name {
        "getNarration" => {
            McpCallToolResult::ok_json(&with_revision(narration::inspect(&ctx.read_project(id)?)?))
        }
        "reviewNarration" => McpCallToolResult::ok_json(
            &host(ctx)?.review_narration(&ctx.read_project(id)?, reference.as_ref())?,
        ),
        "editNarration" => {
            let preview = args
                .get("preview")
                .map(|v| v.as_bool().context("preview must be a boolean"))
                .transpose()?
                .unwrap_or(false);
            let edit = serde_json::from_value(args.get("edit").context("Missing edit")?.clone())?;
            if preview {
                ensure!(
                    matches!(edit, NarrationEdit::Write { .. }),
                    "Only write supports preview"
                );
                let mut scratch = ctx.read_project(id)?;
                let current = checked_revision(&scratch, args)?;
                let view = narration::edit(&mut scratch, edit)?;
                // Newly allocated hold IDs belong to the simulation only.
                // Keep the original revision for a subsequent guarded write.
                return McpCallToolResult::ok_json(&json!({
                    "preview": true, "revision": current, "text": view["text"],
                    "shortageSec": view["shortageSec"], "extendedBySec": view["extendedBySec"],
                    "rawDurationSec": openscreen_core::audio_live::raw_timeline_duration_sec(&scratch)
                }));
            }
            apply_project_mutation(ctx, name, id, true, |doc| {
                if args.get("expectedRevision").is_some() {
                    checked_revision(doc, args)?;
                }
                apply(ctx, doc, edit)
            })
        }
        "generateNarration" => apply_project_mutation(ctx, name, id, true, |doc| {
            let paid = args
                .get("allowPaid")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let review = args
                .get("reviewId")
                .map(|_| require_str(args, "reviewId"))
                .transpose()?;
            ensure!(
                reference.is_none() || review.is_some(),
                "Review this avatarReference with reviewNarration before generating"
            );
            host(ctx)?.generate_narration(doc, paid, review, reference.as_ref())
        }),
        _ => unreachable!(),
    }
}

/// Keep old clients working without creating a dangling voiceover track or
/// treating a legacy "generate" request as permission to spend.
pub(super) fn schedule_voice(
    ctx: &McpCoreContext,
    doc: &mut AxcutDocument,
    text: Option<String>,
    start_ms: f64,
    end_ms: Option<f64>,
) -> Result<Value> {
    let sheet = Sheet::new(doc);
    let Some(last) = doc.timeline.clips.last() else {
        anyhow::bail!("Add footage before scheduling speech")
    };
    ensure!(
        start_ms / 1000. < last.timeline_end_sec
            && end_ms.is_none_or(|t| t > start_ms && t / 1000. <= last.timeline_end_sec),
        "Invalid speech interval"
    );
    let start = sheet.at_time(start_ms / 1000.);
    let end = end_ms.map(|v| sheet.at_time(v / 1000.)).unwrap_or(start);
    let mut view = if let Some(text) = text {
        let written = apply(
            ctx,
            doc,
            NarrationEdit::Write {
                target: NarrationTarget { start, end },
                mode: NarrationMode::Overtype,
                text,
                extend_if_needed: false,
            },
        )?;
        let caret = written["caret"]
            .as_u64()
            .context("Missing transcript caret")? as usize;
        ensure!(caret > start, "No speech to schedule");
        apply(
            ctx,
            doc,
            NarrationEdit::SetMedia {
                target: NarrationTarget { start, end: caret },
                voice: Some(true),
                camera: None,
            },
        )?
    } else {
        let end = if end_ms.is_some() {
            end
        } else {
            sheet.text.len()
        };
        apply(
            ctx,
            doc,
            NarrationEdit::SetMedia {
                target: NarrationTarget { start, end },
                voice: Some(true),
                camera: None,
            },
        )?
    };
    view["nextStep"] = json!("reviewNarration");
    Ok(view)
}

//! v2.5 transcript editing, transcription, caption inspection, translation layers,
//! and vocabulary MCP tools.
//!
//! Mirrors `electron/ai-edition/caption-tools.ts` and the transcript/word tools in
//! `electron/ai-edition/agent-tools.ts`, executing against `openscreen-core` inside
//! `apply_project_mutation` (with `validate_document` enforced on every write).

use std::collections::{BTreeMap, HashSet};

use anyhow::{bail, ensure, Context, Result};
use openscreen_core::captions::{
    self, caption_plate_of, caption_translation_units, delete_caption_translation,
    read_caption_settings, read_caption_translations, translation_coverage,
    write_caption_translation, CAPTION_STYLE_NAMES, VOCABULARY_MAX_CHARS,
};
use openscreen_core::document::{
    AudioTrackKind, AxcutDocument, AxcutTranscript, WordSource,
};
use openscreen_core::timeline::trim_applies_to_clip;
use openscreen_core::transcript_ops::has_voiceover_lane;
use serde_json::{json, Map, Value};

use super::document_view::{cut_transitions_report, round3, TEXT_FONT_FAMILIES};
use super::editing::apply_single_trim_source;
use super::{
    apply_project_mutation, project_id_property, require_str, resolve_project_id,
    McpCallToolResult, McpCoreContext, McpToolAnnotations, McpToolDefinition,
};

pub(super) const CAPTION_V25_TOOL_NAMES: &[&str] = &[
    "getTranscript",
    "getTranscriptWords",
    "setWordText",
    "removeWords",
    "transcribe",
    "getCaptions",
    "getCaptionTranslationUnits",
    "putCaptionTranslation",
    "removeCaptionTranslation",
    "setVocabulary",
];

pub(super) fn definitions() -> Vec<McpToolDefinition> {
    let read = McpToolAnnotations {
        read_only_hint: true,
        destructive_hint: false,
        open_world_hint: false,
    };
    let write = McpToolAnnotations {
        read_only_hint: false,
        destructive_hint: false,
        open_world_hint: false,
    };
    let destructive = McpToolAnnotations {
        read_only_hint: false,
        destructive_hint: true,
        open_world_hint: false,
    };
    let lang_pattern = "^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$";
    let project_id = project_id_property();

    vec![
        McpToolDefinition {
            name: "getTranscript",
            description: "Return the full transcript segments and word count for an asset (defaults to the project's primary asset). Never truncates segments.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "assetId": { "type": "string", "description": "Optional asset ID; defaults to primaryAssetId." }
                }
            }),
            annotations: read.clone(),
        },
        McpToolDefinition {
            name: "getTranscriptWords",
            description: "Return indexed transcript words with stable IDs (`id`, `text`, `startSec`, `endSec`, `trimmed`, `assetId`), optionally filtered to a `[startSec, endSec]` window. Use these IDs for `setWordText` and `removeWords`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "assetId": { "type": "string" },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 }
                }
            }),
            annotations: read.clone(),
        },
        McpToolDefinition {
            name: "setWordText",
            description: "Correct a single misheard transcript word's text by `wordId` without moving timings or audio. Pass an empty string to blank a misheard filler from captions without cutting audio.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "wordId": { "type": "string" },
                    "text": { "type": "string" },
                    "assetId": { "type": "string" }
                },
                "required": ["wordId", "text"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "removeWords",
            description: "Cut spoken words out of the timeline by their `getTranscriptWords` IDs. Validates all IDs atomically, merges consecutive words on the same clip into a single clip-anchored trim, and shapes cut margins around neighbouring speech.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "wordIds": {
                        "type": "array",
                        "minItems": 1,
                        "items": { "type": "string", "minLength": 1 }
                    },
                    "assetId": { "type": "string" }
                },
                "required": ["wordIds"]
            }),
            annotations: destructive.clone(),
        },
        McpToolDefinition {
            name: "transcribe",
            description: "Transcribe a project clip or asset locally with installed Whisper (v2.5 entry point backed by the native transcription pipeline). Defaults to the primary asset's first clip and uses the project's vocabulary when no explicit prompt is supplied.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "assetId": { "type": "string" },
                    "clipId": { "type": "string" },
                    "language": { "type": "string", "description": "Optional BCP-47/Whisper language code; omit or pass \"auto\" for automatic detection." },
                    "vocabulary": { "type": "string", "description": "Optional vocabulary/glossary hint passed to Whisper." },
                    "prompt": { "type": "string", "description": "Alias for `vocabulary`." }
                }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "getCaptions",
            description: "Read effective caption settings, active named style, plate, resolved lane (`recording` or `voiceover`), captioned assets, translation layers with coverage metrics, and valid style/font/plate choices.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id
                }
            }),
            annotations: read.clone(),
        },
        McpToolDefinition {
            name: "getCaptionTranslationUnits",
            description: "Return phrase-level translatable caption units (`u:<firstSegId>`) and coverage metrics for a target BCP-47 `language`. By default returns only untranslated units; pass `includeTranslated: true` to inspect existing translations too.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "language": { "type": "string", "pattern": lang_pattern },
                    "assetId": { "type": "string" },
                    "includeTranslated": { "type": "boolean" }
                },
                "required": ["language"]
            }),
            annotations: read,
        },
        McpToolDefinition {
            name: "putCaptionTranslation",
            description: "Write translated unit texts for a BCP-47 `language` and `assetId` (plus optional display `label`) without modifying the source transcript. Every unit `id` must come from `getCaptionTranslationUnits`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "language": { "type": "string", "pattern": lang_pattern },
                    "assetId": { "type": "string" },
                    "label": { "type": "string", "minLength": 1, "maxLength": 40 },
                    "units": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string", "minLength": 1 },
                                "text": { "type": "string", "minLength": 1 }
                            },
                            "required": ["id", "text"]
                        }
                    }
                },
                "required": ["language", "assetId", "units"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "removeCaptionTranslation",
            description: "Delete a saved caption translation layer by BCP-47 `language`. If captions are currently showing that language, they fall back to the source transcript.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "language": { "type": "string", "pattern": lang_pattern }
                },
                "required": ["language"]
            }),
            annotations: destructive,
        },
        McpToolDefinition {
            name: "setVocabulary",
            description: "Set or clear the project's transcription vocabulary/glossary (max 600 characters) primed into Whisper on subsequent transcriptions.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "vocabulary": { "type": "string", "maxLength": VOCABULARY_MAX_CHARS }
                },
                "required": ["vocabulary"]
            }),
            annotations: write,
        },
    ]
}

pub(super) fn call(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    match name {
        "getTranscript" => get_transcript(ctx, args),
        "getTranscriptWords" => get_transcript_words(ctx, args),
        "setWordText" => set_word_text(ctx, name, args),
        "removeWords" => remove_words(ctx, name, args),
        "transcribe" => transcribe_v25(ctx, name, args),
        "getCaptions" => get_captions(ctx, args),
        "getCaptionTranslationUnits" => get_caption_translation_units(ctx, args),
        "putCaptionTranslation" => put_caption_translation(ctx, name, args),
        "removeCaptionTranslation" => remove_caption_translation(ctx, name, args),
        "setVocabulary" => set_vocabulary(ctx, name, args),
        _ => bail!("Unknown v2.5 caption/transcript MCP tool `{name}`"),
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("`{key}` must be a string"))?;
            if s.is_empty() {
                Ok(None)
            } else {
                Ok(Some(s))
            }
        }
    }
}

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

fn is_generated_asset_id(asset_id: &str) -> bool {
    asset_id.starts_with("ext:") || asset_id.starts_with("gen:")
}

/// Validates a BCP-47 language code matching `^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$`.
pub(super) fn is_valid_bcp47(code: &str) -> bool {
    let mut parts = code.split('-');
    let Some(primary) = parts.next() else {
        return false;
    };
    if !(2..=3).contains(&primary.len()) || !primary.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    parts.all(|sub| {
        (2..=8).contains(&sub.len()) && sub.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

fn require_bcp47<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    let code = require_str(args, key)?;
    ensure!(
        is_valid_bcp47(code),
        "`{key}` must be a valid BCP-47 language code such as \"fr\" or \"pt-BR\", got \"{code}\"."
    );
    Ok(code)
}

fn resolve_target_asset_id<'a>(doc: &'a AxcutDocument, explicit: Option<&'a str>) -> Option<&'a str> {
    explicit
        .or(doc.project.primary_asset_id.as_deref())
        .or_else(|| doc.assets.first().map(|a| a.id.as_str()))
}

fn all_transcripts(doc: &AxcutDocument) -> Vec<&AxcutTranscript> {
    let mut out: Vec<&AxcutTranscript> = doc.transcripts.iter().collect();
    if let Some(legacy) = doc.transcript.as_ref() {
        if !out.iter().any(|t| t.asset_id == legacy.asset_id) {
            out.push(legacy);
        }
    }
    out
}

fn find_transcript<'a>(doc: &'a AxcutDocument, asset_id: &str) -> Option<&'a AxcutTranscript> {
    doc.transcripts
        .iter()
        .find(|t| t.asset_id == asset_id)
        .or_else(|| doc.transcript.as_ref().filter(|t| t.asset_id == asset_id))
}

fn resolved_caption_lane(doc: &AxcutDocument, settings: &captions::CaptionSettings) -> &'static str {
    if settings.caption_lane == "voiceover" && has_voiceover_lane(doc) {
        "voiceover"
    } else {
        "recording"
    }
}

fn captioned_transcripts<'a>(
    doc: &'a AxcutDocument,
    settings: &captions::CaptionSettings,
) -> Vec<&'a AxcutTranscript> {
    let lane = resolved_caption_lane(doc, settings);
    let placed_assets: HashSet<&str> = if lane == "voiceover" {
        doc.audio_tracks
            .iter()
            .filter(|t| t.kind == AudioTrackKind::Voiceover)
            .map(|t| t.asset_id.as_str())
            .collect()
    } else {
        doc.timeline
            .clips
            .iter()
            .map(|c| c.asset_id.as_str())
            .collect()
    };
    all_transcripts(doc)
        .into_iter()
        .filter(|t| placed_assets.contains(t.asset_id.as_str()))
        .collect()
}

fn transcript_has_speech(tr: &AxcutTranscript) -> bool {
    tr.words.iter().any(|w| !w.text.trim().is_empty())
        || tr.segments.iter().any(|s| !s.text.trim().is_empty())
}

fn word_is_trimmed(doc: &AxcutDocument, asset_id: &str, start_sec: f64, end_sec: f64) -> bool {
    let mid = (start_sec + end_sec) * 0.5;
    let covering_clips: Vec<_> = doc
        .timeline
        .clips
        .iter()
        .filter(|c| {
            let c_end = c.source_end_sec.unwrap_or(f64::INFINITY);
            c.asset_id == asset_id && mid >= c.source_start_sec && mid < c_end
        })
        .collect();
    if covering_clips.is_empty() {
        return doc
            .timeline
            .trim_ranges
            .iter()
            .any(|t| t.asset_id == asset_id && mid >= t.start_sec && mid < t.end_sec);
    }
    covering_clips.iter().all(|clip| {
        doc.timeline
            .trim_ranges
            .iter()
            .any(|t| trim_applies_to_clip(t, clip) && mid >= t.start_sec && mid < t.end_sec)
    })
}

fn rebuild_segment_text(transcript: &mut AxcutTranscript, segment_id: &str) {
    let joined = transcript
        .words
        .iter()
        .filter(|w| w.segment_id == segment_id)
        .map(|w| w.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(seg) = transcript.segments.iter_mut().find(|s| s.id == segment_id) {
        seg.text = joined;
    }
}

// ---------------------------------------------------------------------------
// 1. Transcript tools: getTranscript, getTranscriptWords, setWordText,
//    removeWords, transcribe
// ---------------------------------------------------------------------------

fn get_transcript(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let doc = ctx.read_project(&project_id)?;
    let explicit = opt_str(args, "assetId")?;
    let asset_id = resolve_target_asset_id(&doc, explicit);
    let Some(aid) = asset_id else {
        bail!("No transcript for asset (none).");
    };
    let Some(tr) = find_transcript(&doc, aid) else {
        bail!("No transcript for asset {aid}.");
    };
    let segments: Vec<Value> = tr
        .segments
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "kind": s.kind,
                "startSec": s.start_sec,
                "endSec": s.end_sec,
                "text": s.text,
            })
        })
        .collect();
    McpCallToolResult::ok_json(&json!({
        "assetId": aid,
        "language": tr.language,
        "wordCount": tr.words.len(),
        "segments": segments,
    }))
}

fn get_transcript_words(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let doc = ctx.read_project(&project_id)?;
    let explicit = opt_str(args, "assetId")?;
    let from_arg = opt_finite(args, "startSec")?;
    let to_arg = opt_finite(args, "endSec")?;
    if let Some(s) = from_arg {
        ensure!(s >= 0.0, "`startSec` must be non-negative");
    }
    if let Some(e) = to_arg {
        ensure!(e >= 0.0, "`endSec` must be non-negative");
    }
    if let (Some(s), Some(e)) = (from_arg, to_arg) {
        ensure!(e >= s, "`endSec` ({e}) cannot be less than `startSec` ({s})");
    }

    let asset_id = resolve_target_asset_id(&doc, explicit);
    let Some(aid) = asset_id else {
        bail!("No transcript for asset (none).");
    };
    let Some(tr) = find_transcript(&doc, aid) else {
        bail!("No transcript for asset {aid}.");
    };
    let from = from_arg.unwrap_or(f64::NEG_INFINITY);
    let to = to_arg.unwrap_or(f64::INFINITY);

    let words: Vec<Value> = tr
        .words
        .iter()
        .filter(|w| w.end_sec >= from && w.start_sec <= to)
        .map(|w| {
            let trimmed = word_is_trimmed(&doc, aid, w.start_sec, w.end_sec);
            let mut obj = Map::new();
            obj.insert("id".into(), json!(w.id));
            obj.insert("text".into(), json!(w.text));
            obj.insert("startSec".into(), json!(w.start_sec));
            obj.insert("endSec".into(), json!(w.end_sec));
            obj.insert("trimmed".into(), json!(trimmed));
            obj.insert("assetId".into(), json!(aid));
            if let Some(src) = w.source {
                if let Ok(v) = serde_json::to_value(src) {
                    obj.insert("source".into(), v);
                }
            }
            if let Some(ref orig) = w.original_text {
                obj.insert("originalText".into(), json!(orig));
            }
            Value::Object(obj)
        })
        .collect();

    McpCallToolResult::ok_json(&json!({
        "assetId": aid,
        "language": tr.language,
        "total": tr.words.len(),
        "returned": words.len(),
        "words": words,
    }))
}

fn set_word_text(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let word_id = require_str(args, "wordId")?.to_owned();
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing required string argument `text`"))?
        .to_owned();
    let explicit_asset = opt_str(args, "assetId")?.map(ToOwned::to_owned);

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let asset_id = resolve_target_asset_id(doc, explicit_asset.as_deref())
            .ok_or_else(|| anyhow::anyhow!("Project has no assets — nothing to correct."))?
            .to_owned();
        if is_generated_asset_id(&asset_id) {
            bail!(
                "Word {word_id} was added to the transcript, not heard — it cannot be rewritten here."
            );
        }

        let apply_on_transcript = |tr: &mut AxcutTranscript| -> Result<(String, Option<String>)> {
            let Some(word) = tr.words.iter_mut().find(|w| w.id == word_id) else {
                bail!(
                    "No word {word_id} in the transcript for asset {asset_id}. Call getTranscriptWords to read the ids."
                );
            };
            if word.source == Some(WordSource::Synth) {
                bail!(
                    "Word {word_id} was added to the transcript, not heard — it cannot be rewritten here."
                );
            }
            if word.text == text {
                bail!("Word {word_id} already reads \"{text}\" — nothing to change.");
            }
            let was = word.text.clone();
            let seg_id = word.segment_id.clone();
            let baseline = word
                .original_text
                .clone()
                .unwrap_or_else(|| word.text.clone());
            word.text = text.clone();
            if text == baseline {
                word.original_text = None;
                word.source = None;
            } else {
                word.original_text = Some(baseline);
                word.source = Some(WordSource::User);
            }
            let final_orig = word.original_text.clone();
            rebuild_segment_text(tr, &seg_id);
            Ok((was, final_orig))
        };

        let (was, final_orig) = if let Some(tr) =
            doc.transcripts.iter_mut().find(|t| t.asset_id == asset_id)
        {
            let res = apply_on_transcript(tr)?;
            if let Some(legacy) = doc
                .transcript
                .as_mut()
                .filter(|t| t.asset_id == asset_id)
            {
                let _ = apply_on_transcript(legacy);
            }
            res
        } else if let Some(legacy) = doc
            .transcript
            .as_mut()
            .filter(|t| t.asset_id == asset_id)
        {
            apply_on_transcript(legacy)?
        } else {
            bail!(
                "No word {word_id} in the transcript for asset {asset_id}. Call getTranscriptWords to read the ids."
            );
        };

        let mut out = Map::new();
        out.insert("wordId".into(), json!(word_id));
        out.insert("assetId".into(), json!(asset_id));
        out.insert("text".into(), json!(text));
        out.insert("was".into(), json!(was));
        if let Some(orig) = final_orig {
            out.insert("originalText".into(), json!(orig));
        }
        out.insert("blanked".into(), json!(text.trim().is_empty()));
        Ok(Value::Object(out))
    })
}

struct ResolvedWordCut {
    word_id: String,
    text: String,
    asset_id: String,
    clip_id: String,
    index: usize,
    start_sec: f64,
    end_sec: f64,
}

fn remove_words(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let selected_asset = opt_str(args, "assetId")?.map(ToOwned::to_owned);
    let raw_ids = args
        .get("wordIds")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| anyhow::anyhow!("`wordIds` must be a non-empty array of strings"))?;

    let mut word_ids = Vec::with_capacity(raw_ids.len());
    let mut seen = HashSet::new();
    for item in raw_ids {
        let id = item
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("every entry in `wordIds` must be a non-empty string"))?;
        if !seen.insert(id.to_owned()) {
            bail!("Duplicate word IDs in one request. Nothing was modified.");
        }
        word_ids.push(id.to_owned());
    }

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let before = doc.clone();
        let transcripts = all_transcripts(doc);

        // Validate every requested word atomically before writing any trim.
        let mut selected: Vec<ResolvedWordCut> = Vec::with_capacity(word_ids.len());
        for word_id in &word_ids {
            let mut matches = Vec::new();
            for tr in &transcripts {
                if selected_asset
                    .as_deref()
                    .is_some_and(|aid| tr.asset_id != aid)
                {
                    continue;
                }
                for (index, w) in tr.words.iter().enumerate() {
                    if w.id == *word_id {
                        matches.push((tr.asset_id.as_str(), w, index));
                    }
                }
            }
            if matches.is_empty() {
                bail!(
                    "Unknown transcript word ID: {word_id}. Call getTranscriptWords to read the IDs. Nothing was modified."
                );
            }
            if matches.len() > 1 {
                bail!(
                    "Word ID {word_id} appears more than once in the transcripts. Pass the assetId used for getTranscriptWords. Nothing was modified."
                );
            }

            let (asset_id, word, index) = matches[0];
            let asset = doc.assets.iter().find(|a| a.id == asset_id);
            if asset.is_none()
                || is_generated_asset_id(asset_id)
                || word.source == Some(WordSource::Synth)
            {
                bail!("Word {word_id} has no recorded source asset. Nothing was modified.");
            }
            let asset = asset.expect("checked above");
            let start_sec = word.start_sec;
            let end_sec = word.end_sec;
            if !start_sec.is_finite()
                || !end_sec.is_finite()
                || start_sec < 0.0
                || end_sec <= start_sec
                || asset
                    .duration_sec
                    .is_some_and(|dur| !dur.is_finite() || end_sec > dur + 1e-6)
            {
                bail!("Word {word_id} has invalid source timestamps. Nothing was modified.");
            }

            let covering_clips: Vec<_> = doc
                .timeline
                .clips
                .iter()
                .filter(|clip| {
                    let clip_end = clip.source_end_sec.or(asset.duration_sec);
                    clip.asset_id == asset_id
                        && clip_end.is_some_and(|ce| {
                            ce.is_finite()
                                && start_sec >= clip.source_start_sec - 1e-6
                                && end_sec <= ce + 1e-6
                        })
                })
                .collect();
            if covering_clips.len() != 1 {
                bail!(
                    "Word {word_id} must be fully contained in exactly one clip; found {}. Nothing was modified.",
                    covering_clips.len()
                );
            }
            let clip = covering_clips[0];
            if doc.timeline.trim_ranges.iter().any(|trim| {
                trim_applies_to_clip(trim, clip)
                    && start_sec < trim.end_sec
                    && end_sec > trim.start_sec
            }) {
                bail!("Word {word_id} is already cut by a trim. Nothing was modified.");
            }

            selected.push(ResolvedWordCut {
                word_id: word_id.clone(),
                text: word.text.clone(),
                asset_id: asset_id.to_owned(),
                clip_id: clip.id.clone(),
                index,
                start_sec,
                end_sec,
            });
        }

        // Merge consecutive words on the same (assetId, clipId) into one cut run.
        selected.sort_by(|a, b| {
            a.asset_id
                .cmp(&b.asset_id)
                .then_with(|| a.index.cmp(&b.index))
        });
        let mut runs: Vec<Vec<ResolvedWordCut>> = Vec::new();
        for item in selected {
            let merge = runs
                .last()
                .and_then(|run| run.last())
                .is_some_and(|prev| {
                    prev.asset_id == item.asset_id
                        && prev.clip_id == item.clip_id
                        && prev.index + 1 == item.index
                });
            if merge {
                runs.last_mut().expect("non-empty").push(item);
            } else {
                runs.push(vec![item]);
            }
        }

        let mut removed = Vec::new();
        for run in runs {
            let first = &run[0];
            let last = run.last().expect("non-empty run");
            let entry = json!({
                "assetId": first.asset_id,
                "clipId": first.clip_id,
                "startSec": first.start_sec,
                "endSec": last.end_sec,
                "reason": "removed words",
            });
            let res = apply_single_trim_source(doc, &entry)?;
            let trim_id = res
                .get("trimRangeId")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("trim creation did not return trimRangeId"))?
                .to_owned();

            // Keep the shaped trim strictly inside its clip bounds.
            let clip_bounds = doc
                .timeline
                .clips
                .iter()
                .find(|c| c.id == first.clip_id)
                .and_then(|c| {
                    let asset_dur = doc
                        .assets
                        .iter()
                        .find(|a| a.id == first.asset_id)
                        .and_then(|a| a.duration_sec);
                    c.source_end_sec.or(asset_dur).map(|ce| (c.source_start_sec, ce))
                });
            let (trim_start, trim_end) = {
                let trim = doc
                    .timeline
                    .trim_ranges
                    .iter_mut()
                    .find(|t| t.id == trim_id)
                    .ok_or_else(|| anyhow::anyhow!("created trim `{trim_id}` missing"))?;
                if let Some((c_start, c_end)) = clip_bounds {
                    trim.start_sec = trim.start_sec.max(c_start);
                    trim.end_sec = trim.end_sec.min(c_end);
                }
                ensure!(
                    trim.end_sec > trim.start_sec,
                    "Cut for {} left its clip. Nothing was modified.",
                    first.word_id
                );
                (trim.start_sec, trim.end_sec)
            };

            for w in &run {
                removed.push(json!({
                    "wordId": w.word_id,
                    "text": w.text,
                    "assetId": w.asset_id,
                    "clipId": w.clip_id,
                    "wordStartSec": w.start_sec,
                    "wordEndSec": w.end_sec,
                    "trimRangeId": trim_id,
                    "startSec": trim_start,
                    "endSec": trim_end,
                }));
            }
        }

        let mut out = Map::new();
        out.insert("requested".into(), json!(word_ids.len()));
        out.insert("removedCount".into(), json!(removed.len()));
        out.insert("removed".into(), Value::Array(removed));
        if let Some(cuts) = cut_transitions_report(&before, doc) {
            out.insert("cutTransitions".into(), cuts);
        }
        Ok(Value::Object(out))
    })
}

fn transcribe_v25(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let explicit_clip = opt_str(args, "clipId")?.map(ToOwned::to_owned);
    let explicit_asset = opt_str(args, "assetId")?.map(ToOwned::to_owned);
    let language = opt_str(args, "language")?
        .filter(|s| !s.eq_ignore_ascii_case("auto"))
        .map(ToOwned::to_owned);
    let explicit_prompt = opt_str(args, "vocabulary")?
        .or(opt_str(args, "prompt")?)
        .map(ToOwned::to_owned);

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let host = ctx
            .speech_backend
            .as_deref()
            .context("Use the native OpenScreen media host")?;

        let target_clip_id = if let Some(ref cid) = explicit_clip {
            let clip = doc
                .timeline
                .clips
                .iter()
                .find(|c| c.id == *cid)
                .ok_or_else(|| anyhow::anyhow!("Unknown clip: {cid}"))?;
            if let Some(ref aid) = explicit_asset {
                ensure!(
                    clip.asset_id == *aid,
                    "Clip {cid} does not belong to asset {aid}."
                );
            }
            cid.clone()
        } else if let Some(ref aid) = explicit_asset {
            ensure!(
                doc.assets.iter().any(|a| a.id == *aid),
                "Unknown asset: {aid}"
            );
            doc.timeline
                .clips
                .iter()
                .find(|c| c.asset_id == *aid)
                .map(|c| c.id.clone())
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "Asset {aid} has no clip on the timeline to transcribe. Place it with insertClip first or use transcribeFile."
                    )
                })?
        } else {
            let primary = doc.project.primary_asset_id.as_deref();
            primary
                .and_then(|pid| doc.timeline.clips.iter().find(|c| c.asset_id == pid))
                .or_else(|| doc.timeline.clips.first())
                .map(|c| c.id.clone())
                .ok_or_else(|| anyhow::anyhow!("The timeline has no clips to transcribe."))?
        };

        let prompt: Option<String> = explicit_prompt
            .clone()
            .or_else(|| doc.project.vocabulary.clone())
            .filter(|s| !s.trim().is_empty());

        host.transcribe_clip(doc, &target_clip_id, language.as_deref(), prompt.as_deref())
    })
}

// ---------------------------------------------------------------------------
// 2. Captions, translation layers & vocabulary
// ---------------------------------------------------------------------------

fn captions_report(doc: &AxcutDocument) -> Map<String, Value> {
    let settings = read_caption_settings(doc);
    let lane = resolved_caption_lane(doc, &settings);
    let transcripts = captioned_transcripts(doc, &settings);
    let translations = read_caption_translations(doc);
    let nothing_to_caption = transcripts.iter().all(|t| !transcript_has_speech(t));

    let captioned_assets: Vec<Value> = transcripts
        .iter()
        .map(|t| {
            json!({
                "assetId": t.asset_id,
                "language": t.language,
                "words": t.words.len(),
            })
        })
        .collect();

    let translation_layers: Vec<Value> = translations
        .values()
        .map(|layer| {
            let coverage: Vec<Value> = transcripts
                .iter()
                .map(|t| {
                    let (translated, total) =
                        translation_coverage(t, &translations, &layer.language);
                    json!({
                        "assetId": t.asset_id,
                        "translated": translated,
                        "total": total,
                    })
                })
                .collect();
            json!({
                "language": layer.language,
                "label": layer.label,
                "updatedAt": layer.updated_at,
                "coverage": coverage,
            })
        })
        .collect();

    let mut report = Map::new();
    report.insert(
        "settings".into(),
        serde_json::to_value(&settings).unwrap_or(Value::Null),
    );
    report.insert(
        "style".into(),
        json!(settings.active_style_id().unwrap_or("custom")),
    );
    report.insert("plate".into(), json!(caption_plate_of(&settings)));
    report.insert("resolvedLane".into(), json!(lane));
    report.insert("captionedAssets".into(), Value::Array(captioned_assets));
    if settings.enabled && nothing_to_caption {
        report.insert(
            "warning".into(),
            json!(
                "Captions are on, but no transcript with speech is on their lane, so nothing shows: the media needs a transcript first (assets[].hasTranscript in getCurrentDocument)."
            ),
        );
    }
    report.insert("translations".into(), Value::Array(translation_layers));
    report
}

fn get_captions(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let doc = ctx.read_project(&project_id)?;
    let mut report = captions_report(&doc);
    report.insert(
        "choices".into(),
        json!({
            "styles": CAPTION_STYLE_NAMES,
            "fonts": TEXT_FONT_FAMILIES,
            "plates": ["none", "dark", "light"],
        }),
    );
    McpCallToolResult::ok_json(&Value::Object(report))
}

fn get_caption_translation_units(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let language = require_bcp47(args, "language")?;
    let explicit_asset = opt_str(args, "assetId")?;
    let include_translated = args
        .get("includeTranslated")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let doc = ctx.read_project(&project_id)?;
    let settings = read_caption_settings(&doc);
    let transcripts: Vec<&AxcutTranscript> = if let Some(aid) = explicit_asset {
        all_transcripts(&doc)
            .into_iter()
            .filter(|t| t.asset_id == aid)
            .collect()
    } else {
        captioned_transcripts(&doc, &settings)
    };
    if transcripts.is_empty() {
        if let Some(aid) = explicit_asset {
            bail!("Asset {aid} has no transcript to translate yet.");
        }
        bail!("No transcript is on the captions' lane to translate yet.");
    }

    let translations = read_caption_translations(&doc);
    let assets: Vec<Value> = transcripts
        .into_iter()
        .map(|tr| {
            let done = translations
                .get(language)
                .and_then(|layer| layer.by_asset.get(&tr.asset_id));
            let (translated, total) = translation_coverage(tr, &translations, language);
            let units: Vec<Value> = caption_translation_units(tr)
                .into_iter()
                .filter(|unit| {
                    include_translated
                        || done
                            .and_then(|m| m.get(&unit.id))
                            .is_none_or(|s| s.trim().is_empty())
                })
                .map(|unit| {
                    let mut obj = Map::new();
                    obj.insert("id".into(), json!(unit.id));
                    obj.insert("startSec".into(), json!(round3(unit.start_sec)));
                    obj.insert("endSec".into(), json!(round3(unit.end_sec)));
                    obj.insert("text".into(), json!(unit.text));
                    if let Some(existing) = done.and_then(|m| m.get(&unit.id)) {
                        if !existing.trim().is_empty() {
                            obj.insert("translation".into(), json!(existing));
                        }
                    }
                    Value::Object(obj)
                })
                .collect();
            json!({
                "assetId": tr.asset_id,
                "sourceLanguage": tr.language,
                "coverage": { "translated": translated, "total": total },
                "units": units,
            })
        })
        .collect();

    McpCallToolResult::ok_json(&json!({
        "language": language,
        "assets": assets,
    }))
}

fn put_caption_translation(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let language = require_bcp47(args, "language")?.to_owned();
    let asset_id = require_str(args, "assetId")?.to_owned();
    let explicit_label = match args.get("label") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let raw = v
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("`label` must be a string"))?
                .trim();
            ensure!(
                !raw.is_empty() && raw.chars().count() <= 40,
                "`label` must be between 1 and 40 characters"
            );
            Some(raw.to_owned())
        }
    };

    let raw_units = args
        .get("units")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| anyhow::anyhow!("`units` must be a non-empty array"))?;

    let mut pairs: Vec<(String, String)> = Vec::with_capacity(raw_units.len());
    let mut seen_ids = HashSet::new();
    for item in raw_units {
        let obj = item
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("each unit must be an object with `id` and `text`"))?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("each unit requires a non-empty string `id`"))?;
        let text = obj
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("unit `{id}` requires a non-empty `text`"))?;
        if !seen_ids.insert(id.to_owned()) {
            bail!("A unit id is given twice. Nothing was modified.");
        }
        pairs.push((id.to_owned(), text.to_owned()));
    }

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let transcript = find_transcript(doc, &asset_id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Asset {asset_id} has no transcript to translate."))?;
        let known: HashSet<String> = caption_translation_units(&transcript)
            .into_iter()
            .map(|u| u.id)
            .collect();
        let unknown: Vec<&str> = pairs
            .iter()
            .map(|(id, _)| id.as_str())
            .filter(|id| !known.contains(*id))
            .collect();
        if !unknown.is_empty() {
            let preview: Vec<&str> = unknown.iter().copied().take(5).collect();
            let extra = if unknown.len() > 5 {
                format!(" and {} more", unknown.len() - 5)
            } else {
                String::new()
            };
            bail!(
                "Unknown unit id(s) for asset {asset_id}: {}{}. Take the ids from getCaptionTranslationUnits. Nothing was modified.",
                preview.join(", "),
                extra
            );
        }

        let existing_translations = read_caption_translations(doc);
        let label = explicit_label
            .clone()
            .or_else(|| {
                existing_translations
                    .get(&language)
                    .map(|l| l.label.clone())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| language.clone());

        let segments: BTreeMap<String, String> = pairs.iter().cloned().collect();
        write_caption_translation(doc, &language, &label, &asset_id, segments, None);

        let updated_translations = read_caption_translations(doc);
        let (translated, total) =
            translation_coverage(&transcript, &updated_translations, &language);
        let shown = read_caption_settings(doc).language.as_deref() == Some(language.as_str());

        let mut out = Map::new();
        out.insert("language".into(), json!(language));
        out.insert("assetId".into(), json!(asset_id));
        out.insert("written".into(), json!(pairs.len()));
        out.insert(
            "coverage".into(),
            json!({ "translated": translated, "total": total }),
        );
        out.insert("shown".into(), json!(shown));
        if !shown {
            out.insert(
                "next".into(),
                json!(
                    "The captions still show another language: setCaptionSettings with this language shows it."
                ),
            );
        }
        Ok(Value::Object(out))
    })
}

fn remove_caption_translation(
    ctx: &McpCoreContext,
    name: &str,
    args: &Value,
) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let language = require_bcp47(args, "language")?.to_owned();

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let layers = read_caption_translations(doc);
        if !layers.contains_key(&language) {
            let detail = if layers.is_empty() {
                "This project has none.".to_owned()
            } else {
                let keys: Vec<&str> = layers.keys().map(String::as_str).collect();
                format!("This project has: {}.", keys.join(", "))
            };
            bail!("No \"{language}\" translation to remove. {detail}");
        }
        delete_caption_translation(doc, &language);
        let shown_language = read_caption_settings(doc).language;
        Ok(json!({
            "removed": language,
            "shownLanguage": shown_language,
        }))
    })
}

fn set_vocabulary(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let raw = args
        .get("vocabulary")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing required string argument `vocabulary`"))?;
    let char_count = raw.chars().count();
    ensure!(
        char_count <= VOCABULARY_MAX_CHARS,
        "`vocabulary` must be at most {VOCABULARY_MAX_CHARS} characters (got {char_count})."
    );
    let trimmed = raw.trim().to_owned();

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        doc.project.vocabulary = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.clone())
        };
        Ok(json!({
            "vocabulary": doc.project.vocabulary.as_deref().unwrap_or(""),
            "note": "Whisper reads it on the next transcription. An existing transcript is unchanged: transcribe with a language redoes it.",
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use openscreen_core::document::{
        validate_document, AssetKind, AxcutAsset, AxcutAssetVideo, AxcutClip,
        AxcutTranscriptSegment, AxcutWord, RegionOrigin, TranscriptSegmentKind,
    };
    use openscreen_core::store::ProjectStore;

    use crate::tools::{call_tool, McpInsertSpeechOutcome, McpInsertSpeechRequest, McpSpeechBackend};

    struct TestDir(std::path::PathBuf);
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    type SpeechCallRecord = (String, Option<String>, Option<String>);

    struct MockSpeechBackend {
        calls: Mutex<Vec<SpeechCallRecord>>,
    }

    impl MockSpeechBackend {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl McpSpeechBackend for MockSpeechBackend {
        fn provider_configured(&self, _provider_id: &str) -> bool {
            false
        }

        fn insert_speech_into_doc(
            &self,
            _doc: &mut AxcutDocument,
            _req: &McpInsertSpeechRequest,
        ) -> Result<McpInsertSpeechOutcome> {
            bail!("not implemented in mock")
        }

        fn transcribe_clip(
            &self,
            doc: &mut AxcutDocument,
            clip_id: &str,
            language: Option<&str>,
            prompt: Option<&str>,
        ) -> Result<Value> {
            self.calls.lock().unwrap().push((
                clip_id.to_owned(),
                language.map(ToOwned::to_owned),
                prompt.map(ToOwned::to_owned),
            ));
            let clip = doc
                .timeline
                .clips
                .iter()
                .find(|c| c.id == clip_id)
                .ok_or_else(|| anyhow::anyhow!("clip not found"))?;
            let aid = clip.asset_id.clone();
            doc.transcripts.retain(|t| t.asset_id != aid);
            doc.transcripts.push(AxcutTranscript {
                asset_id: aid.clone(),
                language: language.unwrap_or("en").to_owned(),
                source_dsl_path: None,
                source_json_path: None,
                words: vec![
                    AxcutWord {
                        id: "w_new_1".into(),
                        fragment_of: None,
                        segment_id: "seg_new_1".into(),
                        text: "Fresh".into(),
                        start_sec: 0.2,
                        end_sec: 0.6,
                        source: None,
                        original_text: None,
                        camera_requested: None,
                        keep_voice: false,
                    },
                    AxcutWord {
                        id: "w_new_2".into(),
                        fragment_of: None,
                        segment_id: "seg_new_1".into(),
                        text: "transcript.".into(),
                        start_sec: 0.7,
                        end_sec: 1.2,
                        source: None,
                        original_text: None,
                        camera_requested: None,
                        keep_voice: false,
                    },
                ],
                segments: vec![AxcutTranscriptSegment {
                    id: "seg_new_1".into(),
                    kind: TranscriptSegmentKind::Speech,
                    start_sec: 0.2,
                    end_sec: 1.2,
                    text: "Fresh transcript.".into(),
                    word_ids: vec!["w_new_1".into(), "w_new_2".into()],
                }],
            });
            Ok(json!({
                "clipId": clip_id,
                "assetId": aid,
                "language": language.unwrap_or("en"),
                "wordCount": 2,
            }))
        }
    }

    fn make_ctx_with_transcript(tag: &str) -> (TestDir, McpCoreContext, String) {
        let dir_path = std::env::temp_dir().join(format!(
            "openscreen-mcp-captions-{tag}-{}-{}",
            std::process::id(),
            openscreen_core::store::next_unique_id("t")
        ));
        std::fs::create_dir_all(&dir_path).expect("mkdir");
        let dir = TestDir(dir_path.clone());
        let store = ProjectStore::new(dir_path);
        let mut doc = store.create_project("Captions Test").expect("create");
        let pid = doc.project.id.clone();
        doc.project.primary_asset_id = Some("asset_1".into());
        doc.assets.push(AxcutAsset {
            id: "asset_1".into(),
            kind: AssetKind::Video,
            label: "Demo".into(),
            original_path: "/tmp/demo.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(12.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 30.0,
            }),
            camera_track: None,
            audio: None,
            transcription_failure: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "clip_1".into(),
            asset_id: "asset_1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: vec!["w1".into(), "w2".into(), "w3".into(), "w4".into()],
            reason: "Intro".into(),
            origin: RegionOrigin::System,
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.transcripts.push(AxcutTranscript {
            asset_id: "asset_1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            words: vec![
                AxcutWord {
                    id: "w1".into(),
                    fragment_of: None,
                    segment_id: "seg_1".into(),
                    text: "Hello".into(),
                    start_sec: 0.5,
                    end_sec: 0.9,
                    source: None,
                    original_text: None,
                    camera_requested: None,
                    keep_voice: false,
                },
                AxcutWord {
                    id: "w2".into(),
                    fragment_of: None,
                    segment_id: "seg_1".into(),
                    text: "world.".into(),
                    start_sec: 1.0,
                    end_sec: 1.5,
                    source: None,
                    original_text: None,
                    camera_requested: None,
                    keep_voice: false,
                },
                AxcutWord {
                    id: "w3".into(),
                    fragment_of: None,
                    segment_id: "seg_2".into(),
                    text: "OpenScren".into(),
                    start_sec: 3.0,
                    end_sec: 3.6,
                    source: None,
                    original_text: None,
                    camera_requested: None,
                    keep_voice: false,
                },
                AxcutWord {
                    id: "w4".into(),
                    fragment_of: None,
                    segment_id: "seg_2".into(),
                    text: "rocks!".into(),
                    start_sec: 3.7,
                    end_sec: 4.3,
                    source: None,
                    original_text: None,
                    camera_requested: None,
                    keep_voice: false,
                },
            ],
            segments: vec![
                AxcutTranscriptSegment {
                    id: "seg_1".into(),
                    kind: TranscriptSegmentKind::Speech,
                    start_sec: 0.5,
                    end_sec: 1.5,
                    text: "Hello world.".into(),
                    word_ids: vec!["w1".into(), "w2".into()],
                },
                AxcutTranscriptSegment {
                    id: "seg_2".into(),
                    kind: TranscriptSegmentKind::Speech,
                    start_sec: 3.0,
                    end_sec: 4.3,
                    text: "OpenScren rocks!".into(),
                    word_ids: vec!["w3".into(), "w4".into()],
                },
            ],
        });
        let saved = store.save_project(doc).expect("save");
        store
            .create_checkpoint(&saved, Some("init".to_owned()))
            .expect("checkpoint");
        let ctx = McpCoreContext::new(store, true);
        (dir, ctx, pid)
    }

    fn parse_ok(res: McpCallToolResult) -> Value {
        assert!(!res.is_error, "expected ok, got error: {:?}", res.content);
        serde_json::from_str(&res.first_text()).expect("valid json")
    }

    #[test]
    fn transcript_read_edit_and_remove_words_roundtrip() {
        let (_dir, ctx, pid) = make_ctx_with_transcript("words");

        // getTranscript
        let tr = parse_ok(call_tool(&ctx, "getTranscript", &json!({ "projectId": pid })));
        assert_eq!(tr["assetId"], "asset_1");
        assert_eq!(tr["wordCount"], 4);
        assert_eq!(tr["segments"].as_array().unwrap().len(), 2);

        // getTranscriptWords with window filter
        let words = parse_ok(call_tool(
            &ctx,
            "getTranscriptWords",
            &json!({ "projectId": pid, "startSec": 2.5, "endSec": 5.0 }),
        ));
        assert_eq!(words["total"], 4);
        assert_eq!(words["returned"], 2);
        assert_eq!(words["words"][0]["id"], "w3");
        assert_eq!(words["words"][0]["trimmed"], false);

        // setWordText happy path + segment rebuild + revert clears originalText
        let edited = parse_ok(call_tool(
            &ctx,
            "setWordText",
            &json!({ "projectId": pid, "wordId": "w3", "text": "OpenScreen" }),
        ));
        assert_eq!(edited["was"], "OpenScren");
        assert_eq!(edited["text"], "OpenScreen");
        assert_eq!(edited["originalText"], "OpenScren");
        assert_eq!(edited["blanked"], false);

        let tr_after = parse_ok(call_tool(&ctx, "getTranscript", &json!({ "projectId": pid })));
        assert_eq!(tr_after["segments"][1]["text"], "OpenScreen rocks!");

        // No-op edit is refused
        let noop = call_tool(
            &ctx,
            "setWordText",
            &json!({ "projectId": pid, "wordId": "w3", "text": "OpenScreen" }),
        );
        assert!(noop.is_error);

        // Reverting back to originalText clears originalText
        let reverted = parse_ok(call_tool(
            &ctx,
            "setWordText",
            &json!({ "projectId": pid, "wordId": "w3", "text": "OpenScren" }),
        ));
        assert!(reverted.get("originalText").is_none());

        // removeWords rejects duplicates atomically without modifying doc
        let dup_err = call_tool(
            &ctx,
            "removeWords",
            &json!({ "projectId": pid, "wordIds": ["w1", "w1"] }),
        );
        assert!(dup_err.is_error);

        // removeWords merges consecutive words w1 + w2 into ONE trim
        let removed = parse_ok(call_tool(
            &ctx,
            "removeWords",
            &json!({ "projectId": pid, "wordIds": ["w1", "w2"] }),
        ));
        assert_eq!(removed["requested"], 2);
        assert_eq!(removed["removedCount"], 2);
        let r0 = &removed["removed"][0];
        let r1 = &removed["removed"][1];
        assert_eq!(r0["trimRangeId"], r1["trimRangeId"]);

        // Already-trimmed word is refused
        let already = call_tool(
            &ctx,
            "removeWords",
            &json!({ "projectId": pid, "wordIds": ["w1"] }),
        );
        assert!(already.is_error);

        // getTranscriptWords now marks w1, w2 trimmed=true and w3 trimmed=false
        let all_words = parse_ok(call_tool(
            &ctx,
            "getTranscriptWords",
            &json!({ "projectId": pid }),
        ));
        assert_eq!(all_words["words"][0]["trimmed"], true);
        assert_eq!(all_words["words"][1]["trimmed"], true);
        assert_eq!(all_words["words"][2]["trimmed"], false);

        let doc = ctx.store.get_project(&pid).unwrap();
        validate_document(&doc).expect("valid document after transcript edits");
    }

    #[test]
    fn captions_translations_vocabulary_and_transcribe_roundtrip() {
        let (_dir, mut ctx, pid) = make_ctx_with_transcript("captions");
        let backend = Arc::new(MockSpeechBackend::new());
        ctx = ctx.with_speech_backend(backend.clone());

        // setVocabulary + max-length validation
        let vocab_ok = parse_ok(call_tool(
            &ctx,
            "setVocabulary",
            &json!({ "projectId": pid, "vocabulary": "OpenScreen, AxcutDocument, WGSL" }),
        ));
        assert_eq!(vocab_ok["vocabulary"], "OpenScreen, AxcutDocument, WGSL");

        let too_long = "a".repeat(VOCABULARY_MAX_CHARS + 1);
        let vocab_err = call_tool(
            &ctx,
            "setVocabulary",
            &json!({ "projectId": pid, "vocabulary": too_long }),
        );
        assert!(vocab_err.is_error);

        // getCaptions
        let caps = parse_ok(call_tool(&ctx, "getCaptions", &json!({ "projectId": pid })));
        assert_eq!(caps["style"], "classic");
        assert_eq!(caps["plate"], "dark");
        assert_eq!(caps["resolvedLane"], "recording");
        assert_eq!(caps["captionedAssets"].as_array().unwrap().len(), 1);
        assert!(caps["choices"]["styles"].as_array().unwrap().len() >= 4);

        // getCaptionTranslationUnits (invalid BCP-47 refused)
        let bad_lang = call_tool(
            &ctx,
            "getCaptionTranslationUnits",
            &json!({ "projectId": pid, "language": "not a lang!" }),
        );
        assert!(bad_lang.is_error);

        let units_res = parse_ok(call_tool(
            &ctx,
            "getCaptionTranslationUnits",
            &json!({ "projectId": pid, "language": "fr" }),
        ));
        let units = units_res["assets"][0]["units"].as_array().unwrap();
        assert_eq!(units.len(), 2);
        let u0 = units[0]["id"].as_str().unwrap().to_owned();
        let u1 = units[1]["id"].as_str().unwrap().to_owned();
        assert!(u0.starts_with("u:"));

        // putCaptionTranslation rejects unknown unit ID
        let bad_unit = call_tool(
            &ctx,
            "putCaptionTranslation",
            &json!({
                "projectId": pid,
                "language": "fr",
                "assetId": "asset_1",
                "units": [{ "id": "u:does_not_exist", "text": "Nope" }]
            }),
        );
        assert!(bad_unit.is_error);

        // putCaptionTranslation happy path + verify subtitle rendering uses translated units!
        let put_ok = parse_ok(call_tool(
            &ctx,
            "putCaptionTranslation",
            &json!({
                "projectId": pid,
                "language": "fr",
                "label": "Français",
                "assetId": "asset_1",
                "units": [
                    { "id": u0, "text": "Bonjour le monde." },
                    { "id": u1, "text": "OpenScreen assure !" }
                ]
            }),
        ));
        assert_eq!(put_ok["written"], 2);
        assert_eq!(put_ok["coverage"]["translated"], 2);
        assert_eq!(put_ok["coverage"]["total"], 2);
        assert_eq!(put_ok["shown"], false);

        // Source transcript must remain untouched
        let doc = ctx.store.get_project(&pid).unwrap();
        assert_eq!(doc.transcripts[0].segments[0].text, "Hello world.");
        let srt_fr = captions::format_subtitle_file(&doc, Some("fr"), captions::SubtitleFormat::Srt);
        assert!(srt_fr.contains("Bonjour le monde."), "SRT should use French unit translation: {srt_fr}");

        // Activate French captions via setCaptionSettings, then removeCaptionTranslation resets language
        parse_ok(call_tool(
            &ctx,
            "setCaptionSettings",
            &json!({ "projectId": pid, "enabled": true, "language": "fr" }),
        ));
        let rm_ok = parse_ok(call_tool(
            &ctx,
            "removeCaptionTranslation",
            &json!({ "projectId": pid, "language": "fr" }),
        ));
        assert_eq!(rm_ok["removed"], "fr");
        assert!(rm_ok["shownLanguage"].is_null());

        // Removing again fails naming absent layer
        let rm_again = call_tool(
            &ctx,
            "removeCaptionTranslation",
            &json!({ "projectId": pid, "language": "fr" }),
        );
        assert!(rm_again.is_error);

        // transcribe delegates to speech_backend using project vocabulary when prompt omitted
        let tr_res = parse_ok(call_tool(
            &ctx,
            "transcribe",
            &json!({ "projectId": pid, "language": "auto" }),
        ));
        assert_eq!(tr_res["clipId"], "clip_1");
        assert_eq!(tr_res["wordCount"], 2);
        let recorded = backend.calls.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].0, "clip_1");
        assert_eq!(recorded[0].1, None); // "auto" stripped
        assert_eq!(
            recorded[0].2.as_deref(),
            Some("OpenScreen, AxcutDocument, WGSL")
        );

        let final_doc = ctx.store.get_project(&pid).unwrap();
        validate_document(&final_doc).expect("valid document after caption/transcribe roundtrip");
    }

    #[test]
    fn registry_has_unique_names_all_v25_tools_and_preserves_v3_tools_and_caption_plate() {
        let defs = crate::tools::list_tool_definitions();
        let mut names = HashSet::new();
        for def in &defs {
            assert!(
                names.insert(def.name),
                "duplicate MCP tool name registered: {}",
                def.name
            );
        }
        for required_v25 in [
            "getCurrentDocument",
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
            "addAnnotation",
            "addLayoutChange",
            "setLayoutPreset",
            "moveLayoutBoundary",
            "addAudio",
            "setAudio",
            "setAspectRatio",
            "setEditorSettings",
            "listStylePresets",
            "applyStylePreset",
            "getTranscript",
            "getTranscriptWords",
            "setWordText",
            "removeWords",
            "transcribe",
            "getCaptions",
            "getCaptionTranslationUnits",
            "putCaptionTranslation",
            "removeCaptionTranslation",
            "setVocabulary",
        ] {
            assert!(
                names.contains(required_v25),
                "missing v2.5 MCP tool `{required_v25}`"
            );
        }
        for required_v3 in [
            "getProjectSummary",
            "moveZoom",
            "moveAnnotation",
            "setLayoutRegion",
            "removeLayoutRegion",
            "getNarration",
            "editNarration",
            "reviewNarration",
            "generateNarration",
            "transcribeClip",
            "transcribeFile",
            "updateCaptions",
            "getCaptionSettings",
            "setCaptionSettings",
            "exportCaptions",
        ] {
            assert!(
                names.contains(required_v3),
                "missing preserved V3 MCP tool `{required_v3}`"
            );
        }

        // Verify v2.5 setCaptionSettings fields (plate, fontFamily, fontWeight, plateOpacity, lane)
        // preserve the exact V3 caption_state return shape!
        let (_dir, ctx, pid) = make_ctx_with_transcript("settings_v25");
        let set_res = parse_ok(call_tool(
            &ctx,
            "setCaptionSettings",
            &json!({
                "projectId": pid,
                "enabled": true,
                "plate": "light",
                "fontFamily": "Lora",
                "fontWeight": "normal",
                "plateOpacity": 0.85,
                "lane": "recording"
            }),
        ));
        assert_eq!(set_res["settings"]["fontFamily"], "Lora");
        assert_eq!(set_res["settings"]["fontWeight"], "normal");
        assert_eq!(set_res["settings"]["backgroundColor"], "#ffffff");
        assert_ne!(set_res["settings"]["color"], "#ffffff");
        assert!(set_res.get("translations").is_some());
        let get_res = parse_ok(call_tool(
            &ctx,
            "getCaptionSettings",
            &json!({ "projectId": pid }),
        ));
        assert_eq!(set_res, get_res);
    }
}

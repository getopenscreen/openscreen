//! Local recording import, recognition and subtitle delivery. All edits use
//! the same checked checkpoint transaction as the Transcript sheet.
use super::{
    apply_project_mutation, consent_refusal, project_id_property, require_str, resolve_project_id,
    McpCallToolResult, McpCoreContext, McpToolAnnotations, McpToolDefinition,
};
use anyhow::{bail, ensure, Context, Result};
use openscreen_core::{
    captions::{self, CaptionSettings, SubtitleFormat},
    document::AxcutDocument,
};
use serde_json::{json, Value};
use std::{fs::File, io::Write, path::Path};

pub(super) fn definitions() -> [McpToolDefinition; 7] {
    let string = json!({"type":"string","minLength":1});
    let project = project_id_property();
    let change = McpToolAnnotations {
        read_only_hint: false,
        destructive_hint: false,
        open_world_hint: false,
    };
    let read = McpToolAnnotations {
        read_only_hint: true,
        ..change.clone()
    };
    let color = json!({"type":"string","pattern":"^#[0-9a-fA-F]{6}$"});
    let words = json!({"type":"integer","minimum":captions::CAPTION_WORDS_PER_LINE_MIN,"maximum":captions::CAPTION_WORDS_PER_LINE_MAX});
    let language = json!({"type":["string","null"],"description":"A saved caption translation code, or null for the source transcript."});
    [
        McpToolDefinition{
            name:"createProject",description:"Create a new native project (empty, or initialized from an absolute local `videoPath` with one clip, click-planned auto-zooms, and an initial checkpoint).",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"title":string,"videoPath":string}}),
            annotations:change.clone()
        },
        McpToolDefinition{
            name:"importRecording",description:"Append a local video recording as one new clip, optionally with a separate webcam video. Supply absolute file paths. Keep the referenced files in place. Requires local FFmpeg (and a checkpoint for closed projects).",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"projectId":project,"path":string,"cameraPath":string},"required":["path"]}),
            annotations:change.clone()
        },
        McpToolDefinition{
            name:"transcribeFile",description:"Transcribe an absolute local audio or video path using installed Whisper. Returns text, timed segments and durationSec. For a WAV use the result with editNarration take. Requires file access (--allow-edits), no checkpoint or project.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"path":string,"language":{"type":"string"},"prompt":{"type":"string"}},"required":["path"]}),
            annotations:read.clone()
        },
        McpToolDefinition{
            name:"transcribeClip",description:"Run installed Whisper locally on the original audio of one recorded clip without a transcript. Returns the language and word count. Read getNarration for text and timings. Requires FFmpeg, whisper-stt-server and a local model (and a checkpoint for closed projects). No cloud API or model download.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"projectId":project,"clipId":string,"language":{"type":"string","description":"Optional Whisper language code. Omit for automatic detection."},"prompt":{"type":"string","description":"Optional vocabulary hint for Whisper."}},"required":["clipId"]}),
            annotations:change.clone()
        },
        McpToolDefinition{
            name:"getCaptionSettings",description:"Read the current caption settings, active style and available translations.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"projectId":project}}),
            annotations:read
        },
        McpToolDefinition{
            name:"setCaptionSettings",description:"Patch project caption settings (after a checkpoint for closed projects). Named styles apply first, then any individual overrides. This does not edit words or generate media.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{
                "projectId":project,"enabled":{"type":"boolean"},"language":language,"style":{"enum":captions::CAPTION_STYLE_NAMES},
                "fontFamily":{"enum":super::document_view::TEXT_FONT_FAMILIES},
                "fontWeight":{"enum":["normal","bold"]},
                "fontSize":{"type":"number","minimum":captions::CAPTION_FONT_SIZE_MIN,"maximum":captions::CAPTION_FONT_SIZE_MAX},
                "color":color,"backgroundColor":color,"backgroundEnabled":{"type":"boolean"},
                "plate":{"enum":["none","dark","light"]},
                "plateOpacity":{"type":"number","minimum":captions::CAPTION_PLATE_OPACITY_MIN,"maximum":captions::CAPTION_PLATE_OPACITY_MAX},
                "backgroundOpacity":{"type":"number","minimum":captions::CAPTION_PLATE_OPACITY_MIN,"maximum":captions::CAPTION_PLATE_OPACITY_MAX},
                "anchorV":{"enum":["top","bottom"]},"anchorH":{"enum":["left","center","right"]},
                "insetX":{"type":"number","minimum":0,"maximum":captions::CAPTION_INSET_X_MAX},
                "insetY":{"type":"number","minimum":0,"maximum":captions::CAPTION_INSET_Y_MAX},
                "minWordsPerLine":words,"maxWordsPerLine":words,
                "lane":{"enum":["recording","voiceover"]}
            },"minProperties":1}),
            annotations:change.clone()
        },
        McpToolDefinition{
            name:"exportCaptions",description:"Write a new local .srt or .vtt file from the edited timeline, even when burn-in is off. Choose an absolute unused `outputPath` (or `path`). Omit language to use the current setting.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"projectId":project,"outputPath":string,"path":string,"language":language}}),
            annotations:change
        },
    ]
}

fn caption_state(doc: &AxcutDocument) -> Value {
    let settings = captions::read_caption_settings(doc);
    let languages = captions::read_caption_translations(doc)
        .into_keys()
        .collect::<Vec<_>>();
    json!({"settings":settings,"style":settings.active_style_id(),"translations":languages})
}

fn caption_language<'a>(doc: &AxcutDocument, args: &'a Value) -> Result<Option<&'a str>> {
    match args.get("language") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some("")),
        Some(_) => {
            let code = require_str(args, "language")?;
            ensure!(
                captions::read_caption_translations(doc).contains_key(code),
                "No saved translation for {code}"
            );
            Ok(Some(code))
        }
    }
}

fn update_settings(doc: &mut AxcutDocument, args: &Value) -> Result<Value> {
    let mut settings = captions::read_caption_settings(doc);
    if args.get("style").is_some() {
        let style = require_str(args, "style")?;
        ensure!(
            captions::CAPTION_STYLE_NAMES.contains(&style),
            "Unknown caption style"
        );
        captions::apply_named_caption_style(&mut settings, style);
    }
    if args.get("plate").is_some() {
        let plate = require_str(args, "plate")?;
        ensure!(
            matches!(plate, "none" | "dark" | "light"),
            "Unknown caption plate"
        );
        captions::apply_caption_plate(&mut settings, plate);
    }
    caption_language(doc, args)?;
    let fields = args.as_object().context("Expected caption settings")?;
    let setting_count = fields.keys().filter(|k| k.as_str() != "projectId").count();
    ensure!(setting_count > 0, "Choose at least one caption setting");
    let mut value = serde_json::to_value(settings)?;
    for (key, val) in fields {
        match key.as_str() {
            "projectId" | "style" | "plate" => continue,
            "color" | "backgroundColor" => {
                let color = val
                    .as_str()
                    .and_then(|s| s.strip_prefix('#'))
                    .context("Expected #RRGGBB")?;
                ensure!(
                    color.len() == 6 && color.bytes().all(|c| c.is_ascii_hexdigit()),
                    "Expected #RRGGBB"
                );
            }
            "fontFamily" => {
                let raw = val.as_str().context("Expected fontFamily string")?;
                let resolved = super::document_view::TEXT_FONT_FAMILIES
                    .iter()
                    .copied()
                    .find(|f| f.eq_ignore_ascii_case(raw))
                    .context("Unsupported caption fontFamily")?;
                value["fontFamily"] = json!(resolved);
                continue;
            }
            "fontWeight" => {
                let w = val.as_str().context("Expected fontWeight string")?;
                ensure!(
                    matches!(w, "normal" | "bold"),
                    "Expected fontWeight \"normal\" or \"bold\""
                );
            }
            "plateOpacity" => {
                value["backgroundOpacity"] = val.clone();
                continue;
            }
            "lane" => {
                let lane = val.as_str().context("Expected lane string")?;
                ensure!(
                    matches!(lane, "recording" | "voiceover"),
                    "Expected lane \"recording\" or \"voiceover\""
                );
                value["captionLane"] = val.clone();
                continue;
            }
            "enabled" | "language" | "fontSize" | "backgroundEnabled" | "backgroundOpacity"
            | "anchorV" | "anchorH" | "insetX" | "insetY" | "minWordsPerLine"
            | "maxWordsPerLine" => {}
            _ => bail!("Unknown caption setting {key}"),
        }
        value[key] = val.clone();
    }
    let settings: CaptionSettings = serde_json::from_value(value)?;
    ensure!(settings==settings.clone().clamped(),"Caption setting outside the supported range. Check anchors, opacity, font size and minimum/maximum words");
    captions::write_caption_settings(doc, &settings);
    Ok(caption_state(doc))
}

fn export_captions(doc: &AxcutDocument, args: &Value) -> Result<Value> {
    let out_str = args
        .get("outputPath")
        .or_else(|| args.get("path"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .context("missing required string argument `outputPath`")?;
    let path = Path::new(out_str);
    ensure!(path.is_absolute(), "Choose an absolute outputPath");
    let format = match path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("srt") => SubtitleFormat::Srt,
        Some("vtt") => SubtitleFormat::Vtt,
        _ => bail!("Choose an .srt or .vtt outputPath"),
    };
    let contents = captions::format_subtitle_file(doc, caption_language(doc, args)?, format);
    let cues = contents
        .lines()
        .filter(|line| line.contains(" --> "))
        .count();
    ensure!(cues > 0, "No timed captions in this project");
    let mut file =
        File::create_new(path).context("Choose an unused subtitle path in a writable directory")?;
    file.write_all(contents.as_bytes())?;
    file.flush()?;
    Ok(json!({"outputPath":path,"cueCount":cues,"bytes":contents.len()}))
}

fn recognition_options(args: &Value) -> Result<(Option<&str>, Option<&str>)> {
    let optional = |field| {
        args.get(field)
            .map(|_| require_str(args, field))
            .transpose()
    };
    Ok((
        optional("language")?.filter(|s| *s != "auto"),
        optional("prompt")?,
    ))
}

pub(super) fn call(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    if name != "getCaptionSettings" && !ctx.edits_enabled() {
        return consent_refusal(name);
    }
    if name == "transcribeFile" {
        let host = ctx
            .speech_backend
            .as_deref()
            .context("Use the native OpenScreen media host")?;
        let (language, prompt) = recognition_options(args)?;
        return McpCallToolResult::ok_json(&host.transcribe_file(
            require_str(args, "path")?,
            language,
            prompt,
        )?);
    }
    if name == "createProject" {
        let video_path = args
            .get("videoPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let explicit_title = args.get("title").and_then(Value::as_str).map(str::trim);
        if let Some(t) = explicit_title {
            ensure!(!t.is_empty(), "Choose a project title");
        }
        let resolved_title = explicit_title
            .map(ToOwned::to_owned)
            .or_else(|| {
                video_path
                    .and_then(|p| Path::new(p).file_stem())
                    .and_then(|s| s.to_str())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| "Untitled Project".to_owned());

        let Some(vp_str) = video_path else {
            let project = ctx.store.create_project(&resolved_title)?.project;
            return McpCallToolResult::ok_json(
                &json!({"projectId":project.id,"title":project.title}),
            );
        };

        let vp = Path::new(vp_str);
        ensure!(
            vp.is_absolute() && vp.is_file(),
            "Choose an absolute path to an existing local video file"
        );
        let mut doc = ctx.store.create_project(&resolved_title)?;
        let probed = ctx.perception.as_deref().and_then(|p| p.probe_media(vp));
        let duration_sec = probed
            .as_ref()
            .and_then(|p| p.duration_sec)
            .filter(|d| d.is_finite() && *d > 0.0)
            .ok_or_else(|| {
                anyhow::anyhow!("Could not read duration of \"{vp_str}\". Check the file and local FFmpeg installation.")
            })?;
        let asset_id = openscreen_core::store::next_unique_id("asset");
        let clip_id = openscreen_core::store::next_unique_id("clip");
        let label = vp
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video")
            .to_owned();
        let video_meta = probed
            .as_ref()
            .filter(|p| p.width > 0 && p.height > 0)
            .map(|p| openscreen_core::document::AxcutAssetVideo {
                codec: p.codec.clone(),
                width: p.width,
                height: p.height,
                fps: p.fps,
            });
        let audio_meta = probed.and_then(|p| p.audio);
        doc.project.primary_asset_id = Some(asset_id.clone());
        doc.assets.push(openscreen_core::document::AxcutAsset {
            id: asset_id.clone(),
            kind: openscreen_core::document::AssetKind::Video,
            label: label.clone(),
            original_path: vp_str.to_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(duration_sec),
            size_bytes: std::fs::metadata(vp).ok().map(|m| m.len()),
            video: video_meta,
            audio: audio_meta,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(openscreen_core::document::AxcutClip {
            id: clip_id.clone(),
            asset_id,
            source_start_sec: 0.0,
            source_end_sec: Some(duration_sec),
            timeline_start_sec: 0.0,
            timeline_end_sec: duration_sec,
            word_refs: Vec::new(),
            origin: openscreen_core::document::RegionOrigin::User,
            reason: label,
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        let sidecar = std::path::PathBuf::from(format!("{vp_str}.cursor.json"));
        let mut auto_zooms = 0usize;
        if sidecar.is_file() {
            if let Some(perception) = ctx.perception.as_deref() {
                let zooms = perception.plan_auto_zooms_for_clip(
                    &sidecar,
                    duration_sec * 1000.0,
                    &clip_id,
                    0.0,
                    0.0,
                );
                auto_zooms = zooms.len();
                doc.zoom_ranges.extend(zooms);
            }
        }
        let saved = ctx.store.save_project(doc)?;
        let ckpt = ctx
            .store
            .create_checkpoint(&saved, Some("initial".to_owned()))?;
        return McpCallToolResult::ok_json(&json!({
            "projectId": saved.project.id,
            "title": saved.project.title,
            "checkpointId": ckpt.checkpoint_id,
            "durationSec": duration_sec,
            "autoZooms": auto_zooms,
        }));
    }
    let id = resolve_project_id(ctx, args)?;
    match name {
        "getCaptionSettings" => McpCallToolResult::ok_json(&caption_state(&ctx.read_project(&id)?)),
        "exportCaptions" => {
            McpCallToolResult::ok_json(&export_captions(&ctx.read_project(&id)?, args)?)
        }
        "setCaptionSettings" => {
            apply_project_mutation(ctx, name, &id, true, |doc| update_settings(doc, args))
        }
        "importRecording" | "transcribeClip" => {
            apply_project_mutation(ctx, name, &id, true, |doc| {
                let host = ctx
                    .speech_backend
                    .as_deref()
                    .context("Use the native OpenScreen media host")?;
                if name == "importRecording" {
                    let path = Path::new(require_str(args, "path")?);
                    let camera = args
                        .get("cameraPath")
                        .map(|_| require_str(args, "cameraPath").map(Path::new))
                        .transpose()?;
                    host.import_recording(doc, path, camera)
                } else {
                    let (language, prompt) = recognition_options(args)?;
                    host.transcribe_clip(doc, require_str(args, "clipId")?, language, prompt)
                }
            })
        }
        _ => bail!("Unknown transcript tool {name}"),
    }
}

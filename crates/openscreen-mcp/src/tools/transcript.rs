//! Local recording import, recognition and subtitle delivery. All edits use
//! the same checked checkpoint transaction as the Transcript sheet.
use super::{
    apply_project_mutation, consent_refusal, require_str, McpCallToolResult, McpCoreContext,
    McpToolAnnotations, McpToolDefinition,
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
            name:"createProject",description:"Create a new, empty native project with a fresh ID. Call createCheckpoint before importing footage.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"title":string},"required":["title"]}),
            annotations:change.clone()
        },
        McpToolDefinition{
            name:"importRecording",description:"Append a local video recording as one new clip, optionally with a separate webcam video. Supply absolute file paths. Keep the referenced files in place. Requires local FFmpeg and a checkpoint.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"projectId":string,"path":string,"cameraPath":string},"required":["projectId","path"]}),
            annotations:change.clone()
        },
        McpToolDefinition{
            name:"transcribeFile",description:"Transcribe an absolute local audio or video path using installed Whisper. Returns text, timed segments and durationSec. For a WAV use the result with editNarration take. Requires file access (--allow-edits), no checkpoint or project.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"path":string,"language":{"type":"string"},"prompt":{"type":"string"}},"required":["path"]}),
            annotations:read.clone()
        },
        McpToolDefinition{
            name:"transcribeClip",description:"Run installed Whisper locally on the original audio of one recorded clip without a transcript. Returns the language and word count. Read getNarration for text and timings. Requires a checkpoint, FFmpeg, whisper-stt-server and a local model. No cloud API or model download.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"projectId":string,"clipId":string,"language":{"type":"string","description":"Optional Whisper language code. Omit for automatic detection."},"prompt":{"type":"string","description":"Optional vocabulary hint for Whisper."}},"required":["projectId","clipId"]}),
            annotations:change.clone()
        },
        McpToolDefinition{
            name:"getCaptionSettings",description:"Read the current caption settings, active style and available translations.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"projectId":string},"required":["projectId"]}),
            annotations:read
        },
        McpToolDefinition{
            name:"setCaptionSettings",description:"Patch project caption settings after a checkpoint. Named styles apply first, then any individual overrides. This does not edit words or generate media.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{
                "projectId":string,"enabled":{"type":"boolean"},"language":language,"style":{"enum":captions::CAPTION_STYLE_NAMES},
                "fontSize":{"type":"number","minimum":captions::CAPTION_FONT_SIZE_MIN,"maximum":captions::CAPTION_FONT_SIZE_MAX},
                "color":color,"backgroundColor":color,"backgroundEnabled":{"type":"boolean"},
                "backgroundOpacity":{"type":"number","minimum":captions::CAPTION_PLATE_OPACITY_MIN,"maximum":captions::CAPTION_PLATE_OPACITY_MAX},
                "anchorV":{"enum":["top","bottom"]},"anchorH":{"enum":["left","center","right"]},
                "insetX":{"type":"number","minimum":0,"maximum":captions::CAPTION_INSET_X_MAX},
                "insetY":{"type":"number","minimum":0,"maximum":captions::CAPTION_INSET_Y_MAX},
                "minWordsPerLine":words,"maxWordsPerLine":words
            },"required":["projectId"],"minProperties":2}),
            annotations:change.clone()
        },
        McpToolDefinition{
            name:"exportCaptions",description:"Write a new local .srt or .vtt file from the edited timeline, even when burn-in is off. Choose an absolute unused path. Omit language to use the current setting.",
            input_schema:json!({"type":"object","additionalProperties":false,"properties":{"projectId":string,"outputPath":string,"language":language},"required":["projectId","outputPath"]}),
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
    caption_language(doc, args)?;
    let fields = args.as_object().context("Expected caption settings")?;
    ensure!(fields.len() > 1, "Choose at least one caption setting");
    let mut value = serde_json::to_value(settings)?;
    for (key, val) in fields {
        match key.as_str() {
            "projectId" | "style" => continue,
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
    let path = Path::new(require_str(args, "outputPath")?);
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
        let title = require_str(args, "title")?.trim();
        ensure!(!title.is_empty(), "Choose a project title");
        let project = ctx.store.create_project(title)?.project;
        return McpCallToolResult::ok_json(&json!({"projectId":project.id,"title":project.title}));
    }
    let id = require_str(args, "projectId")?;
    match name {
        "getCaptionSettings" => McpCallToolResult::ok_json(&caption_state(&ctx.read_project(id)?)),
        "exportCaptions" => {
            McpCallToolResult::ok_json(&export_captions(&ctx.read_project(id)?, args)?)
        }
        "setCaptionSettings" => {
            apply_project_mutation(ctx, name, id, true, |doc| update_settings(doc, args))
        }
        "importRecording" | "transcribeClip" => {
            apply_project_mutation(ctx, name, id, true, |doc| {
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

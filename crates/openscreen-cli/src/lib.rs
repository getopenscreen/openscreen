//! Headless native OpenScreen CLI replacing hidden Electron `Cli*Runner` windows.
//!
//! Subcommands: `info`, `validate`, `migrate`, `migrate-keys`, `scene`, `projects`, `mcp`, `eval`.

use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use openscreen_app::{
    app_channel::AppChannelClient, mcp_runtime::headless_server, media_probe::prepare_document,
    settings_store::default_app_config_dir,
};
use openscreen_core::document::{
    migrate_v2_project_to_axcut_document, parse_document_file, validate_document, AxcutDocument,
};
use openscreen_core::scene::{build_scene_description, SceneOutput};
use openscreen_core::secrets::{
    migrate_electron_safestorage, InMemorySecretStore, NativeSafeStorageDecryptor,
    SafeStorageHandoffPayload,
};
use openscreen_core::store::{now_iso8601, write_file_atomic, ProjectStore};
use openscreen_eval::{
    load_cassette, run_all_built_in_scenarios, run_scenario_with_cassette, scenarios,
};
use openscreen_mcp::http::McpHttpServer;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyV2Media {
    screen_video_path: Option<String>,
    webcam_video_path: Option<String>,
    cursor_capture_mode: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyV2File {
    version: Option<u32>,
    video_path: Option<String>,
    media: Option<LegacyV2Media>,
    editor: Option<Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfoSummary {
    pub project_path: PathBuf,
    pub version: Option<u32>,
    pub screen_video_path: Option<String>,
    pub screen_video_exists: bool,
    pub webcam_video_path: Option<String>,
    pub cursor_capture_mode: Option<String>,
    pub export_format: Option<String>,
    pub export_quality: Option<String>,
    pub aspect_ratio: Option<String>,
    pub zoom_regions: usize,
    pub trim_regions: usize,
    pub speed_regions: usize,
    pub annotation_regions: usize,
    pub shader_effect_regions: usize,
}

pub fn default_projects_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("OPENSCREEN_PROJECTS_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("openscreen-projects")
}

pub fn print_help(out: &mut dyn Write) -> Result<()> {
    writeln!(
        out,
        "openscreen-cli {}\n\nUSAGE:\n  openscreen-cli <COMMAND> [OPTIONS]\n\nCOMMANDS:\n  info <project-file> [--json]\n  validate <project-file> [--json]\n  migrate <input-file> [--v2] [--id <id>] [--title <title>] [--out <file>]\n  migrate-keys --user-data <dir> [--handoff <file>] [--dry-run] [--json]\n  scene <project-file> [--width <W>] [--height <H>] [--fps <F>] [--out <file>]\n  export <project-file> --out <new.mp4|new.gif> [--width <W>] [--height <H>] [--fps <F>] [--quality balanced|high] [--mute-recording]\n  share <video-file> --to <google-drive|youtube> [--title <title>] [--project <file>] [--config-dir <dir>] [--json]\n  share --history [--config-dir <dir>] [--json]\n  projects <list|create|migrate-extensions> [--projects-dir <dir>] [--json] [<title>]\n  mcp [--projects-dir <dir>] [--http <port>] [--token <token>] [--allow-edits] [--no-live]\n  eval [--scenario <id|all>] [--cassette <file>] [--json]",
        env!("CARGO_PKG_VERSION")
    )?;
    Ok(())
}

/// Execute the CLI with explicit arguments and output writers; returns an OS exit code.
pub fn run_cli(
    args: &[String],
    out: &mut dyn Write,
    err_out: &mut dyn Write,
) -> Result<i32> {
    let Some(cmd) = args.first().map(String::as_str) else {
        print_help(out)?;
        return Ok(0);
    };

    match cmd {
        "-h" | "--help" | "help" => {
            print_help(out)?;
            Ok(0)
        }
        "-V" | "--version" => {
            writeln!(out, "openscreen-cli {}", env!("CARGO_PKG_VERSION"))?;
            Ok(0)
        }
        "info" => cmd_info(&args[1..], out),
        "validate" => cmd_validate(&args[1..], out),
        "migrate" => cmd_migrate(&args[1..], out),
        "migrate-keys" => cmd_migrate_keys(&args[1..], out),
        "scene" => cmd_scene(&args[1..], out),
        "export" => cmd_export(&args[1..], out),
        "share" => cmd_share(&args[1..], out),
        "projects" => cmd_projects(&args[1..], out),
        "mcp" => cmd_mcp(&args[1..], err_out),
        "eval" => cmd_eval(&args[1..], out),
        other => bail!("unknown command `{other}`; run `openscreen-cli --help`"),
    }
}

fn take_flag_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String> {
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("flag `{flag}` requires a value"))
}

fn info_from_document(project_path: PathBuf, doc: &AxcutDocument) -> ProjectInfoSummary {
    let primary = doc
        .project
        .primary_asset_id
        .as_deref()
        .and_then(|pid| doc.assets.iter().find(|a| a.id == pid))
        .or_else(|| doc.assets.first());
    let editor = doc.legacy_editor.as_ref();
    let str_field = |k: &str| {
        editor
            .and_then(|e| e.get(k))
            .and_then(Value::as_str)
            .map(ToString::to_string)
    };
    let speed_regions = editor
        .and_then(|e| e.get("speedRegions"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);

    let screen_video_path = primary.map(|a| a.original_path.clone());
    let screen_video_exists = screen_video_path
        .as_deref()
        .is_some_and(|p| Path::new(p).is_file());

    ProjectInfoSummary {
        project_path,
        version: Some(doc.schema_version),
        screen_video_path,
        screen_video_exists,
        webcam_video_path: primary
            .and_then(|a| a.camera_track.as_ref())
            .map(|c| c.source_path.clone()),
        cursor_capture_mode: None,
        export_format: str_field("exportFormat"),
        export_quality: str_field("exportQuality"),
        aspect_ratio: str_field("aspectRatio"),
        zoom_regions: doc.zoom_ranges.len(),
        trim_regions: doc.timeline.trim_ranges.len(),
        speed_regions,
        annotation_regions: doc.annotations.len(),
        shader_effect_regions: doc.shader_effect_ranges.as_ref().map_or(0, Vec::len),
    }
}

fn info_from_v2(project_path: PathBuf, v2: &LegacyV2File) -> ProjectInfoSummary {
    let editor = v2.editor.as_ref();
    let count = |k: &str| {
        editor
            .and_then(|e| e.get(k))
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    };
    let str_field = |k: &str| {
        editor
            .and_then(|e| e.get(k))
            .and_then(Value::as_str)
            .map(ToString::to_string)
    };
    let screen_video_path = v2
        .media
        .as_ref()
        .and_then(|m| m.screen_video_path.clone())
        .or_else(|| v2.video_path.clone());
    let screen_video_exists = screen_video_path
        .as_deref()
        .is_some_and(|p| Path::new(p).is_file());

    ProjectInfoSummary {
        project_path,
        version: v2.version,
        screen_video_path,
        screen_video_exists,
        webcam_video_path: v2.media.as_ref().and_then(|m| m.webcam_video_path.clone()),
        cursor_capture_mode: v2.media.as_ref().and_then(|m| m.cursor_capture_mode.clone()),
        export_format: str_field("exportFormat"),
        export_quality: str_field("exportQuality"),
        aspect_ratio: str_field("aspectRatio"),
        zoom_regions: count("zoomRegions"),
        trim_regions: count("trimRegions"),
        speed_regions: count("speedRegions"),
        annotation_regions: count("annotationRegions"),
        shader_effect_regions: 0,
    }
}

fn cmd_info(args: &[String], out: &mut dyn Write) -> Result<i32> {
    let mut path: Option<PathBuf> = None;
    let mut json_mode = false;
    for arg in args {
        if arg == "--json" {
            json_mode = true;
        } else if arg.starts_with('-') {
            bail!("unknown flag `{arg}` for `info`");
        } else if path.is_none() {
            path = Some(PathBuf::from(arg));
        } else {
            bail!("unexpected positional argument `{arg}`");
        }
    }
    let project_path = path.context("usage: openscreen-cli info <project-file> [--json]")?;
    let raw = fs::read_to_string(&project_path)
        .with_context(|| format!("failed to read {}", project_path.display()))?;
    let value: Value = serde_json::from_str(&raw)?;

    let summary = if value.get("schemaVersion").is_some() {
        let doc = parse_document_file(&raw)?;
        info_from_document(project_path, &doc)
    } else {
        let v2: LegacyV2File = serde_json::from_value(value)?;
        info_from_v2(project_path, &v2)
    };

    if json_mode {
        writeln!(out, "{}", serde_json::to_string(&summary)?)?;
    } else {
        let missing = if summary.screen_video_exists {
            ""
        } else {
            "  [MISSING]"
        };
        writeln!(
            out,
            "Project:  {} (version {})\nVideo:    {}{}\nWebcam:   {}\nCursor:   {}\nExport:   {} / {} / {}\nTimeline: {} zooms, {} trims, {} speed regions, {} annotations, {} effects",
            summary.project_path.display(),
            summary
                .version
                .map_or_else(|| "?".to_string(), |v| v.to_string()),
            summary.screen_video_path.as_deref().unwrap_or("(none)"),
            missing,
            summary.webcam_video_path.as_deref().unwrap_or("(none)"),
            summary
                .cursor_capture_mode
                .as_deref()
                .unwrap_or("(unknown)"),
            summary.export_format.as_deref().unwrap_or("?"),
            summary.export_quality.as_deref().unwrap_or("?"),
            summary.aspect_ratio.as_deref().unwrap_or("?"),
            summary.zoom_regions,
            summary.trim_regions,
            summary.speed_regions,
            summary.annotation_regions,
            summary.shader_effect_regions,
        )?;
    }

    if summary.screen_video_path.is_some() && !summary.screen_video_exists {
        Ok(1)
    } else {
        Ok(0)
    }
}

fn cmd_validate(args: &[String], out: &mut dyn Write) -> Result<i32> {
    let mut path: Option<PathBuf> = None;
    let mut json_mode = false;
    for arg in args {
        if arg == "--json" {
            json_mode = true;
        } else if arg.starts_with('-') {
            bail!("unknown flag `{arg}` for `validate`");
        } else if path.is_none() {
            path = Some(PathBuf::from(arg));
        } else {
            bail!("unexpected positional argument `{arg}`");
        }
    }
    let project_path = path.context("usage: openscreen-cli validate <project-file> [--json]")?;
    let raw = fs::read_to_string(&project_path)
        .with_context(|| format!("failed to read {}", project_path.display()))?;
    let doc = parse_document_file(&raw)?;
    validate_document(&doc)?;

    if json_mode {
        writeln!(
            out,
            "{}",
            json!({
                "valid": true,
                "schemaVersion": doc.schema_version,
                "projectId": doc.project.id,
                "title": doc.project.title,
                "assets": doc.assets.len(),
                "clips": doc.timeline.clips.len(),
            })
        )?;
    } else {
        writeln!(
            out,
            "VALID: {} (schema v{}, id={}, title=\"{}\")",
            project_path.display(),
            doc.schema_version,
            doc.project.id,
            doc.project.title
        )?;
    }
    Ok(0)
}

fn resolve_project_media(doc: AxcutDocument, path: &Path) -> AxcutDocument {
    let mut doc = openscreen_core::store::relink_document_media(doc, None, path.parent());
    prepare_document(&mut doc);
    doc
}

fn cmd_migrate(args: &[String], out: &mut dyn Write) -> Result<i32> {
    let mut input: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut force_v2 = false;
    let mut project_id: Option<String> = None;
    let mut title: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--v2" => force_v2 = true,
            "--out" => out_path = Some(PathBuf::from(take_flag_value(args, &mut i, "--out")?)),
            "--id" => project_id = Some(take_flag_value(args, &mut i, "--id")?),
            "--title" => title = Some(take_flag_value(args, &mut i, "--title")?),
            other if other.starts_with('-') => bail!("unknown flag `{other}` for `migrate`"),
            pos if input.is_none() => input = Some(PathBuf::from(pos)),
            pos => bail!("unexpected argument `{pos}`"),
        }
        i += 1;
    }

    let input_path = input.context(
        "usage: openscreen-cli migrate <input-file> [--v2] [--id <id>] [--title <title>] [--out <file>]",
    )?;
    let raw = fs::read_to_string(&input_path)
        .with_context(|| format!("failed to read {}", input_path.display()))?;
    let val: Value = serde_json::from_str(&raw)?;

    let doc = if force_v2 || val.get("schemaVersion").is_none() {
        let stem = input_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("migrated_project");
        let id = project_id.unwrap_or_else(|| {
            stem.chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
                .collect()
        });
        let proj_title = title.unwrap_or_else(|| stem.to_string());
        migrate_v2_project_to_axcut_document(&raw, &id, &proj_title, &now_iso8601())?
    } else {
        parse_document_file(&raw)?
    };
    let doc = resolve_project_media(doc, &input_path);
    validate_document(&doc)?;

    let pretty = serde_json::to_string_pretty(&doc)?;
    if let Some(target) = out_path {
        if target.exists() && fs::canonicalize(&target)? == fs::canonicalize(&input_path)? {
            bail!("Choose a different output file to preserve the original project")
        }
        write_file_atomic(&target, pretty.as_bytes())?;
        writeln!(out, "Migrated to v{} at {}", doc.schema_version, target.display())?;
    } else {
        writeln!(out, "{pretty}")?;
    }
    Ok(0)
}

fn cmd_scene(args: &[String], out: &mut dyn Write) -> Result<i32> {
    let mut input: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut width: u32 = 1920;
    let mut height: u32 = 1080;
    let mut fps: Option<f64> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--width" => {
                width = take_flag_value(args, &mut i, "--width")?.parse()?;
            }
            "--height" => {
                height = take_flag_value(args, &mut i, "--height")?.parse()?;
            }
            "--fps" => {
                fps = Some(take_flag_value(args, &mut i, "--fps")?.parse()?);
            }
            "--out" => out_path = Some(PathBuf::from(take_flag_value(args, &mut i, "--out")?)),
            other if other.starts_with('-') => bail!("unknown flag `{other}` for `scene`"),
            pos if input.is_none() => input = Some(PathBuf::from(pos)),
            pos => bail!("unexpected argument `{pos}`"),
        }
        i += 1;
    }

    let input_path = input.context(
        "usage: openscreen-cli scene <project-file> [--width W] [--height H] [--fps F] [--out <file>]",
    )?;
    let raw = fs::read_to_string(&input_path)?;
    let doc = resolve_project_media(parse_document_file(&raw)?, &input_path);
    let scene = build_scene_description(&doc, SceneOutput { width, height, fps });
    let json = serde_json::to_string_pretty(&scene)?;

    if let Some(target) = out_path {
        write_file_atomic(&target, json.as_bytes())?;
        writeln!(out, "Wrote scene JSON to {}", target.display())?;
    } else {
        writeln!(out, "{json}")?;
    }
    Ok(0)
}

fn cmd_projects(args: &[String], out: &mut dyn Write) -> Result<i32> {
    let Some(sub) = args.first().map(String::as_str) else {
        bail!("usage: openscreen-cli projects <list|create|migrate-extensions> [--projects-dir <dir>] [--json]");
    };
    let mut projects_dir = default_projects_dir();
    let mut json_mode = false;
    let mut positionals: Vec<String> = Vec::new();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--projects-dir" => {
                projects_dir = PathBuf::from(take_flag_value(args, &mut i, "--projects-dir")?);
            }
            "--json" => json_mode = true,
            other if other.starts_with('-') => bail!("unknown flag `{other}` for `projects`"),
            pos => positionals.push(pos.to_string()),
        }
        i += 1;
    }

    let store = ProjectStore::new(&projects_dir);
    match sub {
        "list" => {
            let list = store.list_projects()?;
            if json_mode {
                writeln!(out, "{}", serde_json::to_string(&list)?)?;
            } else if list.is_empty() {
                writeln!(out, "No projects found in {}", projects_dir.display())?;
            } else {
                for p in list {
                    writeln!(
                        out,
                        "{}  \"{}\"  ({} assets, {} clips, updated {})",
                        p.id, p.title, p.asset_count, p.clip_count, p.updated_at
                    )?;
                }
            }
            Ok(0)
        }
        "create" => {
            let title = if positionals.is_empty() {
                "Untitled Project".to_string()
            } else {
                positionals.join(" ")
            };
            let doc = store.create_project(&title)?;
            if json_mode {
                writeln!(out, "{}", serde_json::to_string(&doc)?)?;
            } else {
                writeln!(
                    out,
                    "Created project {} (\"{}\") at {}",
                    doc.project.id,
                    doc.project.title,
                    store.file_for(&doc.project.id).display()
                )?;
            }
            Ok(0)
        }
        "migrate-extensions" => {
            let count = store.migrate_legacy_axcut_extensions()?;
            if json_mode {
                writeln!(out, "{}", json!({ "migrated": count }))?;
            } else {
                writeln!(out, "Migrated {count} legacy .axcut file(s)")?;
            }
            Ok(0)
        }
        other => bail!("unknown `projects` subcommand `{other}`"),
    }
}

#[cfg(not(feature = "compositor-bridge"))]
fn cmd_export(_args: &[String], _out: &mut dyn Write) -> Result<i32> {
    bail!("Native export requires a build with --features compositor-bridge")
}

#[cfg(feature = "compositor-bridge")]
fn cmd_export(args: &[String], out: &mut dyn Write) -> Result<i32> {
    let file = args.first().context("missing project file")?;
    let doc = resolve_project_media(parse_document_file(&fs::read_to_string(file)?)?, Path::new(file));
    let mut options = openscreen_mcp::tools::VideoExport {
        output_path: PathBuf::new(),
        width: None,
        height: None,
        fps: None,
        mute_recording: None,
        gif_loop: None,
        quality: None,
        gif_size: None,
    };
    let mut i = 1;
    while i < args.len() {
        let flag = args[i].as_str();
        match flag {
            "--out" => options.output_path = PathBuf::from(take_flag_value(args, &mut i, flag)?),
            "--width" => options.width = Some(take_flag_value(args, &mut i, flag)?.parse()?),
            "--height" => options.height = Some(take_flag_value(args, &mut i, flag)?.parse()?),
            "--fps" => options.fps = Some(take_flag_value(args, &mut i, flag)?.parse()?),
            "--quality" => options.quality = Some(take_flag_value(args, &mut i, flag)?),
            "--gif-size" => options.gif_size = Some(take_flag_value(args, &mut i, flag)?),
            "--mute-recording" => options.mute_recording = Some(true),
            "--no-loop" => options.gif_loop = Some(false),
            other => bail!("unknown export option {other}"),
        }
        i += 1;
    }
    if options.output_path.as_os_str().is_empty() {
        bail!("missing --out")
    }
    let response = openscreen_app::mcp_runtime::export_snapshot(&doc, &options)?;
    writeln!(out, "{response}")?;
    Ok(0)
}

fn is_mutating_mcp_tool_request(raw_line: &str) -> (bool, Option<Value>) {
    let Ok(val) = serde_json::from_str::<Value>(raw_line) else {
        return (false, None);
    };
    let id = val.get("id").cloned();
    if val.get("method").and_then(Value::as_str) != Some("tools/call") {
        return (false, id);
    }
    let Some(tool_name) = val
        .get("params")
        .and_then(|p| p.get("name"))
        .and_then(Value::as_str)
    else {
        return (false, id);
    };
    let is_read_only = openscreen_mcp::tools::list_tool_definitions()
        .into_iter()
        .find(|d| d.name == tool_name)
        .is_some_and(|d| d.annotations.read_only_hint);
    (!is_read_only, id)
}

/// Serve stdio MCP lines, forwarding transparently to a running OpenScreen app over its
/// authenticated local app channel (`mcp-app.json`) when available and falling back cleanly
/// to the local disk-backed `McpServer` when the app is not running.
pub fn serve_stdio_with_app_channel<R: BufRead, W: Write>(
    mut reader: R,
    mut writer: W,
    local_server: &openscreen_mcp::McpServer,
    config_dir: &Path,
    explicit_projects_dir: Option<&Path>,
    allow_live: bool,
) -> Result<()> {
    let mut live_client: Option<AppChannelClient> = None;
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if allow_live {
            if live_client.is_none() {
                live_client = AppChannelClient::connect_if_running_for_projects(
                    config_dir,
                    explicit_projects_dir,
                );
            }
            if let Some(conn) = live_client.as_mut() {
                match conn.forward_json_line(trimmed) {
                    Ok(Some(resp)) => {
                        writeln!(writer, "{resp}")?;
                        writer.flush()?;
                        continue;
                    }
                    Ok(None) => {
                        continue;
                    }
                    Err(_) => {
                        live_client = None;
                        let (mutating, req_id) = is_mutating_mcp_tool_request(trimmed);
                        if mutating {
                            if let Some(id) = req_id {
                                let lost = json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "content": [{
                                            "type": "text",
                                            "text": "OpenScreen stopped answering during this call, so whether it took effect is unknown. Check the project before retrying."
                                        }],
                                        "isError": true
                                    }
                                });
                                writeln!(writer, "{lost}")?;
                                writer.flush()?;
                            }
                            continue;
                        }
                    }
                }
            }
        }

        if let Some(resp) = local_server.handle_json_str(trimmed) {
            writeln!(writer, "{resp}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

pub fn cmd_mcp(args: &[String], err_out: &mut dyn Write) -> Result<i32> {
    if matches!(args.first().map(String::as_str), Some("--help" | "-h")) {
        writeln!(err_out, "openscreen-mcp {}\n\nUSAGE:\n  openscreen-mcp [--projects-dir <dir>] [--http <port>] [--token <token>] [--allow-edits] [--no-live]", env!("CARGO_PKG_VERSION"))?;
        return Ok(0);
    }
    let mut explicit_projects_dir: Option<PathBuf> = None;
    let mut http_port: Option<u16> = None;
    let mut token: Option<String> = None;
    let mut allow_edits = false;
    let mut no_live = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--projects-dir" => {
                explicit_projects_dir =
                    Some(PathBuf::from(take_flag_value(args, &mut i, "--projects-dir")?));
            }
            "--http" => {
                http_port = Some(take_flag_value(args, &mut i, "--http")?.parse()?);
            }
            "--token" => token = Some(take_flag_value(args, &mut i, "--token")?),
            "--allow-edits" => allow_edits = true,
            "--no-live" => no_live = true,
            other => bail!("unknown flag `{other}` for `mcp`"),
        }
        i += 1;
    }

    let projects_dir = explicit_projects_dir
        .clone()
        .unwrap_or_else(default_projects_dir);

    let server = Arc::new(headless_server(
        ProjectStore::new(&projects_dir),
        allow_edits,
    ));
    if let Some(port) = http_port {
        let auth_token = token
            .or_else(|| std::env::var("OPENSCREEN_MCP_TOKEN").ok())
            .filter(|value| !value.trim().is_empty())
            .context("HTTP MCP requires --token or OPENSCREEN_MCP_TOKEN")?;
        let http = McpHttpServer::bind(port, auth_token, server)?;
        writeln!(
            err_out,
            "openscreen-mcp HTTP listening on http://{} (projects={}, allowEdits={})",
            http.local_addr(),
            projects_dir.display(),
            allow_edits
        )?;
        http.run()?;
    } else {
        let config_dir = default_app_config_dir();
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        serve_stdio_with_app_channel(
            stdin.lock(),
            stdout.lock(),
            &server,
            &config_dir,
            explicit_projects_dir.as_deref(),
            !no_live,
        )?;
    }
    Ok(0)
}

fn cmd_share(args: &[String], out: &mut dyn Write) -> Result<i32> {
    use openscreen_app::sharing::{
        build_youtube_description, load_share_history, open_url_in_system_browser, publish_export,
        ShareEndpoints, ShareProgress, ShareProvider, ShareRequest,
    };
    use std::sync::atomic::AtomicBool;

    if matches!(args.first().map(String::as_str), Some("--help" | "-h")) {
        writeln!(
            out,
            "openscreen-cli share {}\n\nUSAGE:\n  openscreen-cli share <video-file> --to <google-drive|youtube> [--title <title>] [--project <file>] [--config-dir <dir>] [--json]\n  openscreen-cli share --history [--config-dir <dir>] [--json]",
            env!("CARGO_PKG_VERSION")
        )?;
        return Ok(0);
    }

    let mut file_path: Option<PathBuf> = None;
    let mut provider: Option<ShareProvider> = None;
    let mut title: Option<String> = None;
    let mut project_path: Option<PathBuf> = None;
    let mut config_dir: Option<PathBuf> = None;
    let mut history_mode = false;
    let mut json_mode = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--to" => {
                let raw = take_flag_value(args, &mut i, "--to")?;
                provider = Some(
                    ShareProvider::from_id(&raw).ok_or_else(|| {
                        anyhow::anyhow!(
                            "unknown share target `{raw}`; expected `google-drive` or `youtube`"
                        )
                    })?,
                );
            }
            "--title" => {
                title = Some(take_flag_value(args, &mut i, "--title")?);
            }
            "--project" => {
                project_path = Some(PathBuf::from(take_flag_value(args, &mut i, "--project")?));
            }
            "--config-dir" => {
                config_dir = Some(PathBuf::from(take_flag_value(
                    args,
                    &mut i,
                    "--config-dir",
                )?));
            }
            "--history" => history_mode = true,
            "--json" => json_mode = true,
            flag if flag.starts_with('-') => bail!("unknown flag `{flag}` for `share`"),
            pos => {
                if file_path.is_none() {
                    file_path = Some(PathBuf::from(pos));
                } else {
                    bail!("unexpected positional argument `{pos}` for `share`");
                }
            }
        }
        i += 1;
    }

    let cfg_dir = config_dir.unwrap_or_else(openscreen_app::settings_store::default_app_config_dir);
    if history_mode {
        let entries = load_share_history(&cfg_dir);
        if json_mode {
            writeln!(out, "{}", serde_json::to_string_pretty(&entries)?)?;
        } else if entries.is_empty() {
            writeln!(out, "No shared links recorded yet.")?;
        } else {
            for e in entries {
                writeln!(out, "[{}] {} — {}", e.provider.id(), e.title, e.url)?;
            }
        }
        return Ok(0);
    }

    let file = file_path.ok_or_else(|| {
        anyhow::anyhow!("usage: openscreen-cli share <video-file> --to <google-drive|youtube>")
    })?;
    let target = provider.unwrap_or(ShareProvider::GoogleDrive);
    let doc = match project_path {
        Some(ref p) => {
            let raw = fs::read_to_string(p)
                .with_context(|| format!("failed to read project file {}", p.display()))?;
            Some(parse_document_file(&raw)?)
        }
        None => None,
    };
    let resolved_title = title.unwrap_or_else(|| {
        doc.as_ref()
            .map(|d| d.project.title.clone())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                file.file_stem()
                    .and_then(|s| s.to_str())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| "OpenScreen Recording".to_string())
    });
    let description = doc
        .as_ref()
        .map(build_youtube_description)
        .unwrap_or_default();

    let req = ShareRequest::for_file(target, file, resolved_title, description);
    let store = InMemorySecretStore::new();
    let cancel = AtomicBool::new(false);
    let endpoints = ShareEndpoints::from_env();
    let outcome = publish_export(
        &cfg_dir,
        &store,
        &req,
        &endpoints,
        open_url_in_system_browser,
        &cancel,
        |prog| {
            if !json_mode {
                match prog {
                    ShareProgress::Authorizing => {
                        let _ = writeln!(out, "Waiting for Google sign-in in your browser…");
                    }
                    ShareProgress::Initiating => {
                        let _ = writeln!(out, "Starting upload to {}…", target.display_name(false));
                    }
                    ShareProgress::Uploading {
                        uploaded_bytes,
                        total_bytes,
                    } if total_bytes > 0 => {
                        let pct = (uploaded_bytes as f64 / total_bytes as f64) * 100.0;
                        let _ = writeln!(out, "Uploading… {pct:.0}%");
                    }
                    ShareProgress::Finalizing => {
                        let _ = writeln!(out, "Finalizing share link…");
                    }
                    _ => {}
                }
            }
        },
    )?;

    if json_mode {
        writeln!(out, "{}", serde_json::to_string_pretty(&outcome)?)?;
    } else {
        writeln!(out, "Shared ({}): {}", outcome.provider.id(), outcome.url)?;
    }
    Ok(0)
}

fn cmd_migrate_keys(args: &[String], out: &mut dyn Write) -> Result<i32> {
    let mut user_data_dir: Option<PathBuf> = None;
    let mut handoff_path: Option<PathBuf> = None;
    let mut dry_run = false;
    let mut json_mode = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--user-data" => {
                user_data_dir = Some(PathBuf::from(take_flag_value(args, &mut i, "--user-data")?));
            }
            "--handoff" => {
                handoff_path = Some(PathBuf::from(take_flag_value(args, &mut i, "--handoff")?));
            }
            "--dry-run" => dry_run = true,
            "--json" => json_mode = true,
            other => bail!("unknown flag `{other}` for `migrate-keys`"),
        }
        i += 1;
    }

    let dir = user_data_dir.unwrap_or_else(default_projects_dir);
    let handoff: Option<SafeStorageHandoffPayload> = match handoff_path {
        Some(p) => {
            let raw = fs::read_to_string(&p)
                .with_context(|| format!("failed to read handoff file {}", p.display()))?;
            Some(serde_json::from_str(&raw)?)
        }
        None => None,
    };

    let vault = InMemorySecretStore::new();
    let report = migrate_electron_safestorage(
        &dir,
        handoff.as_ref(),
        &NativeSafeStorageDecryptor,
        &vault,
        dry_run,
    )?;

    if json_mode {
        writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
    } else {
        writeln!(
            out,
            "Migration status: {:?} (dryRun={}, backend={:?}, providers={:?}, mcpToken={})",
            report.status,
            report.dry_run,
            report.vault_backend,
            report.migrated_providers,
            report.migrated_mcp_token
        )?;
        for w in &report.warnings {
            writeln!(out, "  warning: {w}")?;
        }
    }
    Ok(0)
}

fn cmd_eval(args: &[String], out: &mut dyn Write) -> Result<i32> {
    let mut scenario_id = "all".to_string();
    let mut cassette_path: Option<PathBuf> = None;
    let mut json_mode = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--scenario" => scenario_id = take_flag_value(args, &mut i, "--scenario")?,
            "--cassette" => {
                cassette_path = Some(PathBuf::from(take_flag_value(args, &mut i, "--cassette")?));
            }
            "--json" => json_mode = true,
            other => bail!("unknown flag `{other}` for `eval`"),
        }
        i += 1;
    }

    if scenario_id == "all" && cassette_path.is_none() {
        let summary = run_all_built_in_scenarios()?;
        if json_mode {
            writeln!(out, "{}", serde_json::to_string_pretty(&summary)?)?;
        } else {
            for r in &summary.results {
                writeln!(
                    out,
                    "[{}] {} — beh={:.2} dsl={:.2} gate={:.2} (threshold {:.2})",
                    if r.passed { "PASS" } else { "FAIL" },
                    r.scenario_id,
                    r.behaviour.score,
                    r.dsl.score,
                    r.gate_score,
                    r.gate_threshold
                )?;
            }
            writeln!(
                out,
                "Eval summary: {}/{} passed (min gate {:.2})",
                summary.passed, summary.total, summary.min_gate_score
            )?;
        }
        return Ok(if summary.failed == 0 { 0 } else { 1 });
    }

    if scenario_id == "mcp-checkpoint-guard" {
        let res = scenarios::run_mcp_checkpoint_guard_scenario();
        if json_mode {
            writeln!(out, "{}", serde_json::to_string_pretty(&res)?)?;
        } else {
            writeln!(
                out,
                "[{}] {} — beh={:.2} dsl={:.2} gate={:.2}",
                if res.passed { "PASS" } else { "FAIL" },
                res.scenario_id,
                res.behaviour.score,
                res.dsl.score,
                res.gate_score
            )?;
        }
        return Ok(if res.passed { 0 } else { 1 });
    }

    let scn = scenarios::built_in_scenarios()
        .into_iter()
        .find(|s| s.id == scenario_id)
        .ok_or_else(|| anyhow::anyhow!("unknown eval scenario `{scenario_id}`"))?;
    let cassette = match cassette_path {
        Some(p) => load_cassette(&p)?,
        None => (scn.default_cassette)(),
    };
    let res = run_scenario_with_cassette(&scn, cassette)?;
    if json_mode {
        writeln!(out, "{}", serde_json::to_string_pretty(&res)?)?;
    } else {
        writeln!(
            out,
            "[{}] {} — beh={:.2} dsl={:.2} gate={:.2}",
            if res.passed { "PASS" } else { "FAIL" },
            res.scenario_id,
            res.behaviour.score,
            res.dsl.score,
            res.gate_score
        )?;
    }
    Ok(if res.passed { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::create_empty_document;
    use openscreen_core::store::next_unique_id;

    fn temp_cli_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_cli_test_{name}_{}",
            next_unique_id("c")
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn cli_projects_create_list_validate_info_and_scene() {
        let dir = temp_cli_dir("e2e");
        let dir_str = dir.to_string_lossy().into_owned();

        // Create a project via `projects create`
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_cli(
            &s(&[
                "projects",
                "create",
                "CLI Demo",
                "--projects-dir",
                &dir_str,
                "--json",
            ]),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let created: AxcutDocument = serde_json::from_slice(&out).unwrap();
        assert_eq!(created.project.title, "CLI Demo");

        // List projects
        out.clear();
        let code = run_cli(
            &s(&["projects", "list", "--projects-dir", &dir_str, "--json"]),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let list: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(list.as_array().unwrap().len(), 1);

        let proj_file = dir.join(format!("{}.openscreen", created.project.id));
        let proj_str = proj_file.to_string_lossy().into_owned();

        // Validate project file
        out.clear();
        let code = run_cli(&s(&["validate", &proj_str, "--json"]), &mut out, &mut err).unwrap();
        assert_eq!(code, 0);
        let val_json: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(val_json["valid"], true);

        // Info command
        out.clear();
        let code = run_cli(&s(&["info", &proj_str, "--json"]), &mut out, &mut err).unwrap();
        assert_eq!(code, 0);
        let info_json: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(info_json["version"], 9);

        // Scene command
        let scene_out = dir.join("scene.json");
        let scene_out_str = scene_out.to_string_lossy().into_owned();
        out.clear();
        let code = run_cli(
            &s(&[
                "scene",
                &proj_str,
                "--width",
                "1280",
                "--height",
                "720",
                "--fps",
                "30",
                "--out",
                &scene_out_str,
            ]),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let scene_val: Value =
            serde_json::from_str(&fs::read_to_string(&scene_out).unwrap()).unwrap();
        assert_eq!(scene_val["output"]["width"], 1280);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_migrate_v2_and_info_missing_media_exit_code() {
        let dir = temp_cli_dir("migrate");
        let v2_path = dir.join("legacy.openscreen");
        let v2_json = json!({
            "version": 2,
            "media": { "screenVideoPath": "/does/not/exist/screen.mp4" },
            "editor": {
                "aspectRatio": "16:9",
                "zoomRegions": [{ "id": "z1", "startMs": 100, "endMs": 600, "depth": 2, "focus": { "cx": 0.5, "cy": 0.5 } }],
                "trimRegions": []
            }
        });
        fs::write(&v2_path, v2_json.to_string()).unwrap();

        // `info` on legacy v2 with missing screen video exits with code 1.
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_cli(
            &s(&["info", &v2_path.to_string_lossy(), "--json"]),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 1);
        let info: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(info["screenVideoExists"], false);
        assert_eq!(info["zoomRegions"], 1);

        // `migrate --v2` converts to v9 AxcutDocument
        let out_v9 = dir.join("migrated.openscreen");
        out.clear();
        let code = run_cli(
            &s(&[
                "migrate",
                &v2_path.to_string_lossy(),
                "--v2",
                "--id",
                "migrated_1",
                "--title",
                "Migrated Recording",
                "--out",
                &out_v9.to_string_lossy(),
            ]),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);

        let migrated_doc = parse_document_file(&fs::read_to_string(&out_v9).unwrap()).unwrap();
        assert_eq!(migrated_doc.schema_version, 9);
        assert_eq!(migrated_doc.project.id, "migrated_1");
        assert_eq!(migrated_doc.zoom_ranges.len(), 1);

        // Sanity check empty doc validation too
        let empty = create_empty_document("e1", "Empty", "2026-01-01T00:00:00Z");
        assert!(validate_document(&empty).is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_eval_and_migrate_keys_commands() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_cli(&s(&["eval", "--json"]), &mut out, &mut err).unwrap();
        assert_eq!(code, 0);
        let summary: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(summary["total"], 4);
        assert_eq!(summary["failed"], 0);

        let dir = temp_cli_dir("keys");
        let handoff = dir.join("handoff.json");
        fs::write(
            &handoff,
            r#"{"version":1,"llmCredentials":{"openai":{"kind":"api-key","apiKey":"sk-test-123"}}}"#,
        )
        .unwrap();
        out.clear();
        let code = run_cli(
            &s(&[
                "migrate-keys",
                "--user-data",
                &dir.to_string_lossy(),
                "--handoff",
                &handoff.to_string_lossy(),
                "--dry-run",
                "--json",
            ]),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let rep: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(rep["status"], "migrated");
        assert_eq!(rep["migratedProviders"][0], "openai");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stdio_mcp_forwards_to_live_app_channel_and_falls_back_when_app_absent() {
        use std::io::{BufReader, Cursor};
        use std::sync::Mutex;
        use openscreen_app::app_channel::AppChannelServer;
        use openscreen_core::document::{AxcutClip, RegionOrigin};
        use openscreen_mcp::{LiveApplyResult, LiveEditorHost, LiveEditorSnapshot, McpServer};

        struct MockEditor(Mutex<(AxcutDocument, u64)>);
        impl LiveEditorHost for MockEditor {
            fn snapshot(&self) -> Option<LiveEditorSnapshot> {
                let g = self.0.lock().unwrap();
                Some(LiveEditorSnapshot {
                    project_id: g.0.project.id.clone(),
                    revision: g.1,
                    document: g.0.clone(),
                })
            }
            fn apply(&self, expected_revision: u64, next_doc: AxcutDocument, _summary: &str) -> LiveApplyResult {
                let mut g = self.0.lock().unwrap();
                if g.1 != expected_revision {
                    return LiveApplyResult::StaleRevision { current_revision: g.1 };
                }
                g.0 = next_doc;
                g.1 += 1;
                LiveApplyResult::Applied { new_revision: g.1 }
            }
        }

        let dir = temp_cli_dir("stdio_live");
        let projects_dir = dir.join("projects");
        fs::create_dir_all(&projects_dir).unwrap();

        let mut doc = create_empty_document("proj_live_cli", "Live CLI", "2026-12-26T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        let mock = Arc::new(MockEditor(Mutex::new((doc, 1))));
        let mut app_srv = McpServer::new(ProjectStore::new(&projects_dir), true);
        app_srv.ctx.live_editor = Some(Arc::clone(&mock) as Arc<dyn LiveEditorHost>);

        let mut app_channel =
            AppChannelServer::start(dir.clone(), Some(projects_dir.clone()), Arc::new(app_srv))
                .unwrap();

        let local_srv = McpServer::new(ProjectStore::new(&projects_dir), false);
        let input = [
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }).to_string(),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "addZoom", "arguments": { "startMs": 1000, "endMs": 2500, "depth": 2 } }
            })
            .to_string(),
        ]
        .join("\n")
            + "\n";
        let mut out = Vec::new();
        serve_stdio_with_app_channel(
            BufReader::new(Cursor::new(input.as_bytes())),
            &mut out,
            &local_srv,
            &dir,
            None,
            true,
        )
        .unwrap();
        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["result"]["isError"], false, "{:?}", lines[1]);
        assert_eq!(mock.0.lock().unwrap().0.zoom_ranges.len(), 1);

        // Close app channel -> stdio cleanly falls back to local disk server.
        app_channel.close();
        let mut out2 = Vec::new();
        let fallback_in =
            json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": "listProjects", "arguments": {} } })
                .to_string()
                + "\n";
        serve_stdio_with_app_channel(
            BufReader::new(Cursor::new(fallback_in.as_bytes())),
            &mut out2,
            &local_srv,
            &dir,
            None,
            true,
        )
        .unwrap();
        let resp2: Value = serde_json::from_slice(&out2).unwrap();
        assert_eq!(resp2["result"]["isError"], false);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_share_history_and_target_validation() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-cli-share-test-{}",
            openscreen_core::store::next_unique_id("s")
        ));
        fs::create_dir_all(&dir).unwrap();

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_cli(
            &[
                "share".into(),
                "--history".into(),
                "--config-dir".into(),
                dir.to_string_lossy().into_owned(),
                "--json".into(),
            ],
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let parsed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed, json!([]));

        let mut help_out = Vec::new();
        let help_code =
            run_cli(&["share".into(), "--help".into()], &mut help_out, &mut Vec::new()).unwrap();
        assert_eq!(help_code, 0);
        assert!(String::from_utf8(help_out)
            .unwrap()
            .contains("--to <google-drive|youtube>"));

        let bad = run_cli(
            &[
                "share".into(),
                "video.mp4".into(),
                "--to".into(),
                "invalid".into(),
            ],
            &mut Vec::new(),
            &mut Vec::new(),
        );
        assert!(bad.is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}

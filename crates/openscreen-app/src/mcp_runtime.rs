//! In-process loopback HTTP/JSON-RPC controller wrapping `openscreen-mcp`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{ensure, Context};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{avatar_store, narration_clips, narration_generate, narration_media, settings_store};

use openscreen_core::document::{
    AxcutDocument, InsertedSpeechMode, InsertedWebcamMode,
};
use openscreen_core::secrets::{
    McpSettings, SecretStore, SecretString, DEFAULT_MCP_PORT, MCP_TOKEN_FILE,
};
use openscreen_core::store::{next_unique_id, ProjectStore};
use openscreen_mcp::http::McpHttpServer;
pub use openscreen_mcp::tools::{
    LiveApplyResult, LiveCaptureHost, LiveEditorHost, LiveEditorSnapshot,
};
use openscreen_mcp::tools::{
    McpAvatarReference, McpAvatarStatus, McpAvatarTimelineSegmentResolved,
    McpBeforeAfterPair, McpBeforeAfterSheet, McpConfigureAvatarRequest, McpContactSheetTile,
    McpEnsureAvatarIdleLoopOutcome, McpEnsureAvatarIdleLoopRequest, McpExtractedFrame,
    McpFrameRegion, McpGenerateAvatarClipOutcome, McpGenerateAvatarClipRequest,
    McpGenerateAvatarTimelineOutcome, McpGenerateAvatarTimelineRequest, McpInsertSpeechOutcome,
    McpInsertSpeechRequest, McpPerceptionBackend, McpProbedMedia, McpSpeechBackend, McpStillClip,
};
use openscreen_mcp::McpServer;

use crate::app_channel::AppChannelServer;

const VAULT_MCP_TOKEN_ACCOUNT: &str = "openscreen.mcp.token";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpRuntimeStatus {
    pub running: bool,
    pub enabled: bool,
    pub allow_edits: bool,
    pub port: u16,
    pub url: String,
    pub token: String,
    pub error: Option<String>,
}

impl Default for McpRuntimeStatus {
    fn default() -> Self {
        Self {
            running: false,
            enabled: false,
            allow_edits: false,
            port: DEFAULT_MCP_PORT,
            url: format!("http://127.0.0.1:{DEFAULT_MCP_PORT}/mcp"),
            token: String::new(),
            error: None,
        }
    }
}

pub fn claude_code_command(url: &str, token: &str) -> String {
    format!(
        "claude mcp add --transport http openscreen {url} --header \"Authorization: Bearer {token}\""
    )
}

pub fn codex_command(url: &str) -> String {
    format!("codex mcp add openscreen --url {url} --bearer-token-env-var OPENSCREEN_MCP_TOKEN")
}

pub fn generate_secure_token() -> String {
    let mut bytes = [0u8; 24];
    fill_entropy(&mut bytes);
    let mut out = String::with_capacity(48);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn fill_entropy(buf: &mut [u8]) {
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(
                h_algorithm: *mut std::ffi::c_void,
                pb_buffer: *mut u8,
                cb_buffer: u32,
                dw_flags: u32,
            ) -> i32;
        }
        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status == 0 {
            return;
        }
    }
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = fs::File::open("/dev/urandom") {
            if f.read_exact(buf).is_ok() {
                return;
            }
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0) as u64;
    let pid = std::process::id() as u64;
    let mut state = nanos ^ pid.rotate_left(17) ^ 0x9E37_79B9_7F4A_7C15;
    for b in buf.iter_mut() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *b = (state & 0xff) as u8;
    }
}

pub fn load_or_create_mcp_token(vault: &dyn SecretStore, config_dir: &Path) -> String {
    if let Ok(Some(sec)) = vault.get_secret(VAULT_MCP_TOKEN_ACCOUNT) {
        let s = sec.expose().trim().to_owned();
        if !s.is_empty() {
            return s;
        }
    }
    let token_path = config_dir.join(MCP_TOKEN_FILE);
    if let Ok(raw) = fs::read_to_string(&token_path) {
        let s = raw.trim().to_owned();
        if !s.is_empty() {
            if let Err(err) =
                vault.set_secret(VAULT_MCP_TOKEN_ACCOUNT, &SecretString::new(s.clone()))
            {
                eprintln!("[mcp_runtime] vault set_secret failed: {err:#}");
            }
            return s;
        }
    }
    let fresh = generate_secure_token();
    store_mcp_token(vault, config_dir, &fresh);
    fresh
}

pub fn regenerate_mcp_token(vault: &dyn SecretStore, config_dir: &Path) -> String {
    let fresh = generate_secure_token();
    store_mcp_token(vault, config_dir, &fresh);
    fresh
}

fn store_mcp_token(vault: &dyn SecretStore, config_dir: &Path, token: &str) {
    if let Err(err) = vault.set_secret(
        VAULT_MCP_TOKEN_ACCOUNT,
        &SecretString::new(token.to_owned()),
    ) {
        eprintln!("[mcp_runtime] vault set_secret failed: {err:#}");
    }
    if let Err(err) = fs::create_dir_all(config_dir) {
        eprintln!("[mcp_runtime] create config dir failed: {err}");
    } else if let Err(err) = fs::write(config_dir.join(MCP_TOKEN_FILE), token.as_bytes()) {
        eprintln!("[mcp_runtime] write mcp token file failed: {err}");
    }
}

fn render_holds(doc: &AxcutDocument) -> anyhow::Result<()> {
    for clip in &doc.timeline.clips {
        if let Some(hold) = narration_clips::pending_hold(doc, &clip.id) {
            hold.render()
                .with_context(|| format!("Cannot render freeze frame for clip {}", clip.id))?;
        }
    }
    Ok(())
}

/// Export only a new local file. The renderer stages a sibling and renames
/// it over our own reservation on success. Never overwrite user media.
#[cfg(feature = "compositor-bridge")]
pub fn export_snapshot(
    doc: &AxcutDocument,
    options: &openscreen_mcp::tools::VideoExport,
) -> anyhow::Result<Value> {
    use crate::native_export::{
        export_project_native_cancellable, new_export_control, NativeExportRequest,
    };
    use openscreen_mcp::tools::VideoExport;
    let path = &options.output_path;
    let format = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ensure!(
        matches!(format.as_str(), "mp4" | "gif"),
        "Choose an MP4 or GIF output"
    );
    let raw_quality = options.quality.as_deref().unwrap_or("balanced");
    let (quality, default_dims) = match raw_quality {
        "balanced" => ("balanced", None),
        "high" => ("high", None),
        "medium" => ("balanced", Some(openscreen_core::scene::compute_export_dimensions(doc, "medium", None))),
        "good" => ("balanced", Some(openscreen_core::scene::compute_export_dimensions(doc, "good", None))),
        "source" => ("high", Some(openscreen_core::scene::compute_export_dimensions(doc, "source", None))),
        _ => anyhow::bail!("Invalid quality"),
    };
    let (default_w, default_h) = if format == "gif" && options.width.is_none() && options.height.is_none() {
        let max_h: u32 = match options.gif_size.as_deref().unwrap_or("medium") {
            "small" => 480,
            "large" => 1080,
            "original" => 2160,
            _ => 720,
        };
        let (bw, bh) = openscreen_core::scene::compute_export_dimensions(doc, "good", None);
        if bh > max_h && bh > 0 {
            let scaled_w = (((u64::from(bw) * u64::from(max_h)) / u64::from(bh)) as u32).max(VideoExport::MIN_SIDE);
            (scaled_w + (scaled_w % 2), max_h + (max_h % 2))
        } else {
            (bw, bh)
        }
    } else {
        default_dims.unwrap_or((1920, 1080))
    };
    let (width, height, fps) = (
        options.width.unwrap_or(default_w),
        options.height.unwrap_or(default_h),
        options.fps.unwrap_or(if format == "gif" { 15 } else { 30 }),
    );
    let sides = VideoExport::MIN_SIDE..=VideoExport::MAX_SIDE;
    ensure!(
        sides.contains(&width) && sides.contains(&height) && (1..=120).contains(&fps),
        "Invalid export dimensions or frame rate"
    );
    ensure!(
        format != "gif" || (5..=30).contains(&fps),
        "GIF accepts 5 to 30 fps"
    );
    openscreen_core::document::validate_document(doc)?;
    ensure!(!doc.timeline.clips.is_empty(), "No footage to export");
    ensure!(
        !doc.assets
            .iter()
            .any(|a| Path::new(&a.original_path) == path),
        "Do not export over a project source"
    );
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::File::create_new(path).context("Choose a new, writable export destination")?;
    let result=export_project_native_cancellable(
        NativeExportRequest{ doc, format:&format, width,height,fps,quality_tier:quality,
            gif_loop:options.gif_loop.unwrap_or(true),mute_recording:options.mute_recording.unwrap_or(false),out_path:path },
        Arc::new(AtomicBool::new(false)),new_export_control(),|_|{}
    ).and_then(|rendered|{
        ensure!(!rendered.cancelled && rendered.frames>0 && rendered.output_bytes>0,"Export contains no frames");
        Ok(json!({
            "projectId":doc.project.id,"outputPath":rendered.output_path,
            "durationSec":rendered.video_duration_s,"frames":rendered.frames,"fps":fps,
            "wallSec":rendered.wall_s,"throughputFps":rendered.frames as f64 / rendered.wall_s.max(f64::EPSILON),
            "bytes":rendered.output_bytes,"usedCpuFallback":rendered.used_cpu_fallback
        }))
    });
    if result.is_err() && fs::metadata(path).is_ok_and(|m| m.len() == 0) {
        let _ = fs::remove_file(path);
    }
    result
}

/// Both stdio launchers and the optional HTTP server share the editor's
/// planner, cache and renderer. A command-line process has no desktop vault
/// handle, so provider keys must be supplied by the launching environment.
pub fn headless_server(store: ProjectStore, allow_edits: bool) -> McpServer {
    let config_dir = settings_store::default_app_config_dir();
    let channel = crate::updater::probe_install_channel();
    let cached = crate::updater::read_mcp_update_cache(&config_dir);
    let notice = crate::updater::format_mcp_update_notice(
        settings_store::APP_VERSION,
        channel,
        cached.as_ref(),
    );

    // Non-blocking background refresh (6 h TTL) so `initialize` never waits on the network.
    if !channel.platform_owns_updates() && channel != crate::updater::InstallChannel::Dev {
        let refresh_dir = config_dir.clone();
        let _ = std::thread::Builder::new()
            .name("openscreen-mcp-update-check".into())
            .spawn(move || {
                let _ = crate::updater::refresh_mcp_update_cache_if_stale(
                    &refresh_dir,
                    settings_store::APP_VERSION,
                    channel,
                    None,
                    crate::updater::now_epoch_ms(),
                );
            });
    }

    let mut server = McpServer::new(store, allow_edits);
    server.update_notice = notice;
    server.ctx.media_probe = Some(crate::media_probe::prepare_document);
    #[cfg(feature = "compositor-bridge")]
    {
        server.ctx.exporter = Some(export_snapshot);
        server.ctx.shader_checker = Some(check_shader_effect_native);
    }
    server.ctx.perception = Some(perception_backend(config_dir.clone()));
    server.ctx.speech_backend = Some(narration_backend(config_dir, None));
    server
}

/// Pure-Rust perception, audio, media probing, style-preset, and auto-zoom backend shared by
/// headless stdio MCP, loopback HTTP MCP, the local app channel, and in-app AI Chat.
pub fn perception_backend(config_dir: PathBuf) -> Arc<dyn McpPerceptionBackend> {
    Arc::new(AppMcpPerceptionBackend { config_dir })
}

pub struct AppMcpPerceptionBackend {
    config_dir: PathBuf,
}

impl AppMcpPerceptionBackend {
    fn still_frame_size(width: u32, height: u32) -> (Option<(u32, u32)>, u32, u32) {
        const MAX_W: f64 = 3840.0;
        const MAX_H: f64 = 2160.0;
        let k = (MAX_W / f64::from(width.max(1))).min(MAX_H / f64::from(height.max(1)));
        let scaled = if k < 1.0 {
            Some((
                ((f64::from(width) * k).round() as u32).max(2),
                ((f64::from(height) * k).round() as u32).max(2),
            ))
        } else {
            None
        };
        let (w, h) = scaled.unwrap_or((width.max(2), height.max(2)));
        (scaled, w + (w % 2), h + (h % 2))
    }

    fn probe_image_dimensions(ffmpeg: &Path, image_path: &Path) -> anyhow::Result<(u32, u32)> {
        if let Ok(reader) = image::ImageReader::open(image_path) {
            if let Ok(guessed) = reader.with_guessed_format() {
                if let Ok((w, h)) = guessed.into_dimensions() {
                    if w > 0 && h > 0 {
                        return Ok((w, h));
                    }
                }
            }
        }
        // Fallback via FFmpeg (covers formats like WebP or EXIF-rotated photos).
        let mut cmd = std::process::Command::new(ffmpeg);
        settings_store::configure_hidden_command(&mut cmd);
        let out = cmd
            .args(["-hide_banner", "-nostdin", "-i"])
            .arg(image_path)
            .args(["-frames:v", "1", "-vf", "showinfo", "-f", "null", "-"])
            .output()
            .context("failed to probe image dimensions via FFmpeg")?;
        let stderr = String::from_utf8_lossy(&out.stderr);
        for line in stderr.lines() {
            if line.contains("Parsed_showinfo") {
                if let Some(after) = line.split(" s:").nth(1) {
                    if let Some(tok) = after.split_whitespace().next() {
                        if let Some((ws, hs)) = tok.split_once('x') {
                            if let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                                if w > 0 && h > 0 {
                                    return Ok((w, h));
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(probe) = crate::media_probe::parse_ffmpeg_probe_output(&stderr) {
            if probe.width > 0 && probe.height > 0 {
                return Ok((probe.width, probe.height));
            }
        }
        anyhow::bail!("\"{}\" could not be read as an image.", image_path.display())
    }
}

impl McpPerceptionBackend for AppMcpPerceptionBackend {
    fn render_project_frames(
        &self,
        doc: &AxcutDocument,
        ruler_times: &[f64],
        max_width: u32,
    ) -> anyhow::Result<Vec<McpExtractedFrame>> {
        let frames = crate::frame_extract::render_project_frames(doc, ruler_times, max_width)?;
        Ok(frames
            .into_iter()
            .map(|f| McpExtractedFrame {
                sec: f.sec,
                width: f.width,
                height: f.height,
                jpeg: f.jpeg,
            })
            .collect())
    }

    fn extract_video_file_frames(
        &self,
        path: &Path,
        times: &[f64],
        max_width: u32,
    ) -> anyhow::Result<Vec<McpExtractedFrame>> {
        let frames = crate::frame_extract::extract_video_file_frames(path, times, max_width)?;
        Ok(frames
            .into_iter()
            .map(|f| McpExtractedFrame {
                sec: f.sec,
                width: f.width,
                height: f.height,
                jpeg: f.jpeg,
            })
            .collect())
    }

    fn crop_jpeg(
        &self,
        jpeg: &[u8],
        region: &McpFrameRegion,
        max_width: u32,
    ) -> anyhow::Result<Vec<u8>> {
        crate::contact_sheet::crop_jpeg(
            jpeg,
            &crate::contact_sheet::FrameRegion {
                x: region.x,
                y: region.y,
                width: region.width,
                height: region.height,
            },
            max_width,
        )
    }

    fn compose_contact_sheet(
        &self,
        tiles: &[McpContactSheetTile],
        columns: usize,
    ) -> anyhow::Result<(Vec<u8>, u32, u32)> {
        let native_tiles: Vec<crate::contact_sheet::ContactSheetTile> = tiles
            .iter()
            .map(|t| crate::contact_sheet::ContactSheetTile {
                jpeg: t.jpeg.clone(),
                label: t.label.clone(),
            })
            .collect();
        crate::contact_sheet::compose_contact_sheet(&native_tiles, columns)
    }

    fn compose_before_after_sheet(
        &self,
        pairs: &[McpBeforeAfterPair],
        region: Option<&McpFrameRegion>,
    ) -> anyhow::Result<McpBeforeAfterSheet> {
        let native_pairs: Vec<crate::contact_sheet::BeforeAfterPair> = pairs
            .iter()
            .map(|p| crate::contact_sheet::BeforeAfterPair {
                sec: p.sec,
                before_jpeg: p.before_jpeg.clone(),
                after_jpeg: p.after_jpeg.clone(),
            })
            .collect();
        let native_region = region.map(|r| crate::contact_sheet::FrameRegion {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        });
        let sheet = crate::contact_sheet::compose_before_after_sheet(
            &native_pairs,
            native_region.as_ref(),
        )?;
        Ok(McpBeforeAfterSheet {
            jpeg: sheet.jpeg,
            width: sheet.width,
            height: sheet.height,
            moments: serde_json::to_value(&sheet.moments)?,
        })
    }

    fn read_document_cursor_track(
        &self,
        doc: &AxcutDocument,
        asset_id: Option<&str>,
        max_points: Option<usize>,
    ) -> anyhow::Result<Value> {
        let resolved_id = asset_id
            .or(doc.project.primary_asset_id.as_deref())
            .or_else(|| doc.assets.first().map(|a| a.id.as_str()))
            .unwrap_or("");
        let status = crate::cursor_track::read_document_cursor_track_with_max_points(
            doc, asset_id, max_points,
        )?;
        Ok(status.to_tool_json(resolved_id))
    }

    fn probe_asset_cursor_telemetry(&self, video_path: Option<&Path>) -> Option<bool> {
        crate::cursor_track::probe_asset_cursor_telemetry(video_path)
    }

    fn measure_document_audio(
        &self,
        doc: &AxcutDocument,
        audio_id: Option<&str>,
    ) -> anyhow::Result<Value> {
        let report = crate::audio_report::measure_document_audio(doc, audio_id)?;
        Ok(serde_json::to_value(report)?)
    }

    fn measure_media_audio(&self, path: &Path) -> anyhow::Result<Value> {
        let report = crate::audio_report::measure_media_audio(path)?;
        Ok(serde_json::to_value(report)?)
    }

    fn export_audio_track_file(
        &self,
        doc: &AxcutDocument,
        output_path: &Path,
        format: &str,
        audio_id: Option<&str>,
    ) -> anyhow::Result<()> {
        crate::audio_report::export_audio_track_file(doc, output_path, format, audio_id)
    }

    fn probe_media(&self, path: &Path) -> Option<McpProbedMedia> {
        let info = crate::media_probe::probe_media_metadata(path)?;
        Some(McpProbedMedia {
            duration_sec: info.duration_sec,
            width: info.width,
            height: info.height,
            fps: info.fps,
            codec: info.codec,
            has_audio: info.has_audio,
            audio: info.audio,
        })
    }

    fn make_still_clip(&self, image_path: &Path, hold_sec: f64) -> anyhow::Result<McpStillClip> {
        let ffmpeg = settings_store::resolve_ffmpeg_executable()
            .or_else(settings_store::find_ffmpeg_binary)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "OpenScreen found no FFmpeg executable to convert the image into a silent video clip."
                )
            })?;
        let (img_w, img_h) = Self::probe_image_dimensions(&ffmpeg, image_path)?;
        let (scaled, out_w, out_h) = Self::still_frame_size(img_w, img_h);

        let stills_dir = self.config_dir.join("stills");
        fs::create_dir_all(&stills_dir)?;
        let stem = image_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("still");
        let meta = fs::metadata(image_path)?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        image_path.to_string_lossy().hash(&mut hasher);
        mtime.hash(&mut hasher);
        meta.len().hash(&mut hasher);
        hold_sec.to_bits().hash(&mut hasher);
        let hash8 = format!("{:08x}", (hasher.finish() & 0xffff_ffff) as u32);
        let hold_ms = (hold_sec * 1000.0).round() as u64;
        let out_path = stills_dir.join(format!("{stem}_{hash8}_{hold_ms}.still.mp4"));

        if !out_path.is_file() {
            let part_path = stills_dir.join(format!(
                ".{stem}_{hash8}_{}.partial.mp4",
                next_unique_id("still")
            ));
            let size_filter = match scaled {
                Some((sw, sh)) => format!("scale={sw}:{sh}:flags=lanczos,"),
                None => String::new(),
            };
            let vf = format!("{size_filter}pad={out_w}:{out_h}:0:0:black,format=yuv420p");
            let enc_args = settings_store::select_h264_encoder_args(&ffmpeg);
            let mut cmd = std::process::Command::new(&ffmpeg);
            settings_store::configure_hidden_command(&mut cmd);
            cmd.args([
                "-y",
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-loop",
                "1",
                "-framerate",
                "30",
                "-i",
            ])
            .arg(image_path)
            .args(["-t", &format!("{hold_sec:.3}"), "-an", "-vf", &vf])
            .args(enc_args)
            .args(["-g", "60", "-movflags", "+faststart", "-f", "mp4"])
            .arg(&part_path);
            let output = cmd.output().context("failed to run FFmpeg for image still clip")?;
            if !output.status.success() {
                let _ = fs::remove_file(&part_path);
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                anyhow::bail!(
                    "FFmpeg failed converting image \"{}\" to a still clip: {}",
                    image_path.display(),
                    if stderr.is_empty() {
                        format!("exit status {}", output.status)
                    } else {
                        stderr
                    }
                );
            }
            if let Err(err) = fs::rename(&part_path, &out_path) {
                let _ = fs::remove_file(&part_path);
                return Err(err).context("failed moving generated still clip into place");
            }
        }
        let size_bytes = fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
        Ok(McpStillClip {
            path: out_path.to_string_lossy().into_owned(),
            width: out_w,
            height: out_h,
            duration_sec: hold_sec,
            size_bytes,
        })
    }

    fn list_style_presets(&self) -> Vec<Value> {
        crate::presets_store::StylePresetStore::new(&self.config_dir)
            .list()
            .into_iter()
            .filter_map(|entry| serde_json::to_value(entry).ok())
            .collect()
    }

    fn plan_auto_zooms_for_clip(
        &self,
        cursor_path: &Path,
        clip_duration_ms: f64,
        clip_id: &str,
        clip_timeline_start_sec: f64,
        clip_source_start_sec: f64,
    ) -> Vec<openscreen_core::document::AxcutZoomRegion> {
        crate::auto_zoom::plan_auto_zooms_from_cursor_json(
            cursor_path,
            clip_duration_ms,
            clip_id,
            clip_timeline_start_sec,
            clip_source_start_sec,
        )
    }
}

#[cfg(feature = "compositor-bridge")]
pub fn check_shader_effect_native(
    code: &str,
    params: &[openscreen_core::scene::ShaderParamDecl],
    has_image: bool,
) -> std::result::Result<openscreen_core::document::ShaderEffectCost, String> {
    let comp_params: Vec<openscreen_compositor::scene::ShaderParamDecl> = params
        .iter()
        .map(|p| openscreen_compositor::scene::ShaderParamDecl {
            name: p.name.clone(),
            ty: match p.ty {
                openscreen_core::scene::ShaderParamType::Number => {
                    openscreen_compositor::scene::ShaderParamType::Number
                }
                openscreen_core::scene::ShaderParamType::Toggle => {
                    openscreen_compositor::scene::ShaderParamType::Toggle
                }
                openscreen_core::scene::ShaderParamType::Color => {
                    openscreen_compositor::scene::ShaderParamType::Color
                }
                openscreen_core::scene::ShaderParamType::Point => {
                    openscreen_compositor::scene::ShaderParamType::Point
                }
            },
        })
        .collect();
    let report = openscreen_compositor::shader_fx::check_for_agent(code, &comp_params, has_image)?;
    let tier = match report.tier {
        openscreen_compositor::shader_fx::Tier::Light => {
            openscreen_core::document::ShaderCostTier::Light
        }
        openscreen_compositor::shader_fx::Tier::Medium => {
            openscreen_core::document::ShaderCostTier::Medium
        }
        openscreen_compositor::shader_fx::Tier::Heavy => {
            openscreen_core::document::ShaderCostTier::Heavy
        }
        openscreen_compositor::shader_fx::Tier::VeryHeavy => {
            openscreen_core::document::ShaderCostTier::VeryHeavy
        }
    };
    Ok(openscreen_core::document::ShaderEffectCost {
        tier,
        frame_reads: report.frame_reads as f64,
    })
}

/// The same renderer, cache and permission check used by native shells and MCP.
pub fn narration_backend(
    config_dir: PathBuf,
    vault: Option<Arc<dyn SecretStore + Send + Sync>>,
) -> Arc<AppMcpSpeechBackend> {
    Arc::new(AppMcpSpeechBackend {
        config_dir,
        vault,
        open_avatar_studio_flag: None,
        avatar_changed_flag: Arc::new(AtomicBool::new(false)),
    })
}

pub struct AppMcpSpeechBackend {
    config_dir: PathBuf,
    vault: Option<Arc<dyn SecretStore + Send + Sync>>,
    open_avatar_studio_flag: Option<Arc<AtomicBool>>,
    avatar_changed_flag: Arc<AtomicBool>,
}

impl AppMcpSpeechBackend {
    pub fn review_narration(&self, doc: &AxcutDocument) -> anyhow::Result<Value> {
        self.review_narration_localized(doc, false)
    }

    pub fn review_narration_localized(&self, doc: &AxcutDocument, fr: bool) -> anyhow::Result<Value> {
        self.review_with_reference(doc, fr, None)
    }

    fn review_with_reference(
        &self, doc: &AxcutDocument, fr: bool, reference: Option<&McpAvatarReference>
    ) -> anyhow::Result<Value> {
        let plan = match self.plan(doc, reference) {
            Ok(p) => p,
            Err(e) if e.is::<narration_media::Setup>() => {
                let setup = e.downcast::<narration_media::Setup>()?;
                return Ok(
                    json!({"ready":false, "setup":setup.hint(fr,!self.provider_configured("fal"))}),
                );
            }
            Err(e) => return Err(e),
        };
        let mut review = plan.review_json();
        review["reviewId"] = json!(plan.review_id());
        review["summary"] = json!(narration_media::summary(fr, &plan));
        if let Some(reference) = &plan.reference {
            review["avatarReference"] = json!({
                "scope":"request",
                "videoUsed":plan.cameras.iter().any(|cam| reference.supplies_video(&cam.reference)),
                "voiceSampleUsed":plan.speaker.from_profile && !plan.voices.is_empty()
            });
        }
        let configured = !plan.needs_key() || self.provider_configured("fal");
        let setup = narration_media::check_setup(&plan, configured).err();
        review["ready"] = json!(setup.is_none() && !plan.empty());
        if let Some(err) = setup {
            let reason = err.downcast::<narration_media::Setup>()?;
            review["setup"] = json!(reason.hint(fr, !configured));
        }
        Ok(review)
    }

    pub fn generate_narration(
        &self,
        doc: &mut AxcutDocument,
        allow_paid: bool,
        review_id: Option<&str>,
    ) -> anyhow::Result<Value> {
        self.generate_narration_with_progress(
            doc, allow_paid, review_id, &AtomicBool::new(false), |_| {}
        )
    }

    /// Shells can observe the shared worker and cancel the current batch.
    /// The caller still owns the scratch document until the whole batch succeeds.
    pub fn generate_narration_with_progress(
        &self,
        doc: &mut AxcutDocument,
        allow_paid: bool,
        review_id: Option<&str>,
        cancel: &AtomicBool,
        report: impl Fn(narration_generate::Update),
    ) -> anyhow::Result<Value> {
        let (id,plan) = self.render_narration_plan_with_progress(
            doc, allow_paid, review_id, cancel, report,
        )?;
        Self::apply_plan(doc, id, plan)
    }

    fn apply_plan(doc: &mut AxcutDocument, id: String, plan: narration_media::Plan) -> anyhow::Result<Value> {
        *doc = narration_media::apply(doc.clone(), &plan)?;
        Ok(
            json!({"applied":true,"reviewId":id,"voicePassages":plan.voices.len(),"cameraClips":plan.cameras.len(),"skippedWithoutAudio":plan.missing_voice_count()}),
        )
    }

    /// Background workers can retain the plan and reconcile it with the
    /// latest timeline before committing, without replacing concurrent edits.
    pub fn render_narration_plan_with_progress(
        &self,
        doc: &AxcutDocument,
        allow_paid: bool,
        review_id: Option<&str>,
        cancel: &AtomicBool,
        report: impl Fn(narration_generate::Update),
    ) -> anyhow::Result<(String, narration_media::Plan)> {
        self.render_with_reference(doc, allow_paid, review_id, None, cancel, report)
    }

    fn render_with_reference(
        &self,
        doc: &AxcutDocument,
        allow_paid: bool,
        review_id: Option<&str>,
        reference: Option<&McpAvatarReference>,
        cancel: &AtomicBool,
        report: impl Fn(narration_generate::Update),
    ) -> anyhow::Result<(String, narration_media::Plan)> {
        ensure!(!cancel.load(Ordering::Relaxed), "Generation cancelled");
        report(narration_generate::Update::Task(narration_generate::Task::Check, 0, 1));
        ensure!(reference.is_none() || review_id.is_some(), "Review the temporary avatar before generating");
        let mut plan = self.plan(doc, reference)?;
        ensure!(!plan.empty(), "{}", narration_media::summary(false, &plan));
        let id = plan.review_id();
        if review_id.is_some() {
            ensure!(
                review_id == Some(id.as_str()),
                "The media plan changed. Call reviewNarration again."
            );
        }
        let key = if plan.needs_key() {
            ensure!(allow_paid && review_id.is_some(), "Provider approval required. Call reviewNarration, obtain explicit user approval, then pass the matching reviewId and allowPaid=true.");
            self.resolve_key("fal").map(SecretString::new)
        } else {
            None
        };
        narration_media::check_setup(&plan, !plan.needs_key() || key.is_some())?;
        self.render_narration_holds(doc)?;
        let _samples = plan.reference.as_ref()
            .map(|r| r.stage(&mut plan.cameras, &mut plan.speaker)).transpose()?;
        let plan = narration_generate::run(
            &self.config_dir,
            plan,
            cancel,
            report,
            key.as_ref(),
        )?;
        ensure!(!cancel.load(Ordering::Relaxed), "Generation cancelled");
        Ok((id, plan))
    }

    fn plan(&self, doc: &AxcutDocument, reference: Option<&McpAvatarReference>) -> anyhow::Result<narration_media::Plan> {
        let audio = settings_store::load_persisted_settings(&self.config_dir).tts_audio_config;
        if let Some(reference) = reference {
            return narration_media::plan_with_reference(doc, &self.config_dir, audio, reference);
        }
        let profile = avatar_store::load_avatar_profile(&self.config_dir);
        narration_media::plan(&narration_media::Inputs {
            doc,
            settings_dir: &self.config_dir,
            avatar_profile: &profile,
            audio,
        })
    }

    /// Keep a private local copy. Decode a real frame before replacing the
    /// saved video. A portrait alone cannot serve as a lip-sync reference.
    fn import_presenter_video(&self, source: &Path) -> anyhow::Result<()> {
        narration_media::reference::check_video(source)?;
        let dir = avatar_store::avatar_dir(&self.config_dir);
        fs::create_dir_all(&dir)?;
        let dest = dir.join("video_sample.mp4");
        if source != dest {
            openscreen_core::store::write_file_atomic(&dest, &fs::read(source)?)?;
        }
        let mut profile = avatar_store::load_avatar_profile(&self.config_dir);
        profile.video_sample_path = Some(dest.to_string_lossy().into_owned());
        profile.idle_loop_path = None;
        avatar_store::save_avatar_profile(&self.config_dir, &profile)
    }

    fn resolve_key(&self, provider_id: &str) -> Option<String> {
        if let Some(v) = self.vault.as_ref() {
            if let Ok((Some(sec), _)) =
                crate::settings_store::resolve_tts_api_key(v.as_ref(), provider_id)
            {
                return Some(sec.expose().to_owned());
            }
            return None;
        }
        let env_keys: &[&str] = match provider_id {
            "fal" => &["FAL_KEY", "FAL_API_KEY"],
            "elevenlabs" => &["ELEVENLABS_API_KEY"],
            "heygen" => &["HEYGEN_API_KEY"],
            "gemini" => &[
                "GEMINI_API_KEY",
                "GOOGLE_API_KEY",
                "GOOGLE_GENERATIVE_AI_API_KEY",
            ],
            _ => &[],
        };
        for k in env_keys {
            if let Ok(v) = std::env::var(k) {
                if !v.trim().is_empty() {
                    return Some(v);
                }
            }
        }
        None
    }
}

impl McpSpeechBackend for AppMcpSpeechBackend {
    fn import_recording(&self, doc: &mut AxcutDocument, path: &Path,
                        camera: Option<&Path>) -> anyhow::Result<Value> {
        crate::media_probe::import_recording(doc, path, camera)
    }

    fn transcribe_file(&self, path: &str, language: Option<&str>, prompt: Option<&str>) -> anyhow::Result<Value> {
        crate::local_stt::transcribe_file(&self.config_dir, path, language, prompt)
    }

    fn transcribe_clip(&self, doc: &mut AxcutDocument, clip_id: &str,
                       language: Option<&str>, prompt: Option<&str>) -> anyhow::Result<Value> {
        crate::local_stt::transcribe_clip(&self.config_dir, doc, clip_id, language, prompt)
    }

    fn validate_narration_take(&self, path: &Path, duration_sec: f64) -> anyhow::Result<()> {
        ensure!(
            path.is_absolute() && path.is_file(),
            "voicePath must be an absolute path to a local WAV file"
        );
        let actual = settings_store::measure_wav_duration_sec(&fs::read(path)?)
            .context("Invalid WAV recording")?;
        ensure!(
            (actual - duration_sec).abs() <= 0.001,
            "durationSec does not match the WAV recording ({actual} s)"
        );
        Ok(())
    }

    fn render_narration_holds(&self, doc: &AxcutDocument) -> anyhow::Result<()> {
        render_holds(doc)
    }

    fn review_narration(&self, doc: &AxcutDocument, reference: Option<&McpAvatarReference>) -> anyhow::Result<Value> {
        self.review_with_reference(doc, false, reference)
    }

    fn generate_narration(
        &self,
        doc: &mut AxcutDocument,
        allow_paid: bool,
        review_id: Option<&str>,
        reference: Option<&McpAvatarReference>,
    ) -> anyhow::Result<Value> {
        let (id,plan) = self.render_with_reference(
            doc, allow_paid, review_id, reference, &AtomicBool::new(false), |_| {},
        )?;
        Self::apply_plan(doc, id, plan)
    }

    fn provider_configured(&self, provider_id: &str) -> bool {
        match provider_id {
            "kokoro" | "piper" => crate::settings_store::probe_local_tts_runtime(provider_id).0,
            _ => self.resolve_key(provider_id).is_some(),
        }
    }

    fn provider_enabled(&self, provider_id: &str) -> bool {
        crate::settings_store::is_tts_provider_enabled(provider_id)
    }

    fn insert_speech_into_doc(
        &self,
        doc: &mut AxcutDocument,
        req: &McpInsertSpeechRequest,
    ) -> anyhow::Result<McpInsertSpeechOutcome> {
        let mode = if req.subtitle_only {
            InsertedSpeechMode::SubtitleOnly
        } else {
            InsertedSpeechMode::Voice
        };
        let side = if req.side == "before" {
            crate::transcript_ops::InsertSpeechSide::Before
        } else {
            crate::transcript_ops::InsertSpeechSide::After
        };
        let words = crate::transcript_ops::build_transcript_words(doc, "recording");
        let anchor = req
            .anchor_word_id
            .as_deref()
            .and_then(|wid| words.iter().find(|w| w.word_id == wid));
        let (host_asset_id, cut_src) = if let Some(w) = anchor {
            let s = match side {
                crate::transcript_ops::InsertSpeechSide::Before => w.start_sec,
                crate::transcript_ops::InsertSpeechSide::After => w.end_sec,
            };
            (Some(w.asset_id.clone()), s)
        } else if let Some(c) = doc.timeline.clips.iter().rev().find(|c| !c.is_synth_speech()) {
            (Some(c.asset_id.clone()), c.resolved_source_end_sec())
        } else {
            (req.asset_id.clone(), 0.0)
        };

        let host_asset = host_asset_id
            .as_deref()
            .and_then(|aid| doc.assets.iter().find(|a| a.id == aid))
            .cloned();
        let host_path = host_asset
            .as_ref()
            .map(|a| PathBuf::from(&a.original_path));

        let requested_voice = req.voice.clone().unwrap_or_else(|| {
            crate::settings_store::default_voice_for_tts_provider(&req.provider).to_owned()
        });
        let mut voice_id = requested_voice.clone();
        let mut persisted_settings =
            crate::settings_store::load_persisted_settings(&self.config_dir);
        let fal_voice_model = persisted_settings.tts_audio_config.fal_voice_model.clone();
        let fal_video_model = persisted_settings.tts_audio_config.fal_video_model.clone();
        let fal_video_resolution = persisted_settings
            .tts_audio_config
            .fal_video_resolution
            .clone();
        let fal_lipsync_mode = persisted_settings.tts_audio_config.fal_lipsync_mode.clone();
        let (audio_wav, dur_sec) = if req.subtitle_only {
            let est = ((req.text.split_whitespace().count() as f64) * 0.42).clamp(1.2, 12.0);
            (None, est)
        } else {
            let api_key = match req.provider.as_str() {
                "kokoro" | "piper" => String::new(),
                p => self.resolve_key(p).ok_or_else(|| {
                    anyhow::anyhow!("API key for `{p}` is not configured in env or OS vault")
                })?,
            };
            if req.provider == "fal"
                && voice_id == crate::settings_store::AUTO_CLONE_VOICE_ID
                && crate::settings_store::fal_voice_model_uses_cloning(&fal_voice_model)
            {
                let cached_fal = match fal_voice_model.as_str() {
                    "minimax-2.8-hd" => persisted_settings
                        .tts_audio_config
                        .fal_minimax_voice_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    "qwen3-tts-1.7b" => doc
                        .legacy_editor
                        .as_ref()
                        .and_then(|v| v.get("falQwenSpeakerEmbeddingUrl"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    "chatterbox-multilingual" => doc
                        .legacy_editor
                        .as_ref()
                        .and_then(|v| v.get("falChatterboxRefAudioUrl"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    _ => None,
                };
                if let Some(cid) = cached_fal {
                    voice_id = cid;
                } else if let Some(media) = host_path.as_deref().filter(|p| p.is_file()) {
                    let first_speech_sec = words
                        .iter()
                        .find(|w| !w.trimmed)
                        .map(|w| w.start_sec)
                        .unwrap_or(0.0);
                    let ref_text: String = words
                        .iter()
                        .filter(|w| !w.trimmed && w.start_sec <= first_speech_sec + 35.0)
                        .map(|w| w.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let tmp_wav = self
                        .config_dir
                        .join("tts_cache")
                        .join(format!("{}.wav", next_unique_id("mcp_fal_clone")));
                    let cancel = AtomicBool::new(false);
                    let cloned = crate::settings_store::extract_voice_clone_sample_wav(
                        media,
                        &tmp_wav,
                        first_speech_sec,
                        35.0,
                    )
                    .and_then(|_| {
                        crate::settings_store::fal_clone_voice_from_recording(
                            &api_key,
                            &fal_voice_model,
                            &tmp_wav,
                            (!ref_text.trim().is_empty()).then_some(ref_text.as_str()),
                            &cancel,
                            &mut |_| {},
                        )
                    });
                    let _ = fs::remove_file(&tmp_wav);
                    let cloned_ref = cloned?;
                    voice_id = cloned_ref.clone();
                    match fal_voice_model.as_str() {
                        "minimax-2.8-hd" => {
                            persisted_settings.tts_audio_config.fal_minimax_voice_id =
                                Some(cloned_ref);
                            let _ = crate::settings_store::save_persisted_settings(
                                &self.config_dir,
                                &persisted_settings,
                            );
                        }
                        "qwen3-tts-1.7b" => {
                            if !doc
                                .legacy_editor
                                .as_ref()
                                .is_some_and(serde_json::Value::is_object)
                            {
                                doc.legacy_editor = Some(serde_json::json!({}));
                            }
                            if let Some(obj) = doc
                                .legacy_editor
                                .as_mut()
                                .and_then(serde_json::Value::as_object_mut)
                            {
                                obj.insert(
                                    "falQwenSpeakerEmbeddingUrl".into(),
                                    serde_json::Value::String(cloned_ref),
                                );
                            }
                        }
                        "chatterbox-multilingual" => {
                            if !doc
                                .legacy_editor
                                .as_ref()
                                .is_some_and(serde_json::Value::is_object)
                            {
                                doc.legacy_editor = Some(serde_json::json!({}));
                            }
                            if let Some(obj) = doc
                                .legacy_editor
                                .as_mut()
                                .and_then(serde_json::Value::as_object_mut)
                            {
                                obj.insert(
                                    "falChatterboxRefAudioUrl".into(),
                                    serde_json::Value::String(cloned_ref),
                                );
                            }
                        }
                        _ => {}
                    }
                }
            } else if req.provider == "elevenlabs"
                && voice_id == crate::settings_store::AUTO_CLONE_VOICE_ID
            {
                let cached = doc
                    .legacy_editor
                    .as_ref()
                    .and_then(|v| v.get("autoClonedVoiceId"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                if let Some(cid) = cached {
                    voice_id = cid;
                } else {
                    let media = host_path
                        .as_deref()
                        .filter(|p| p.is_file())
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "auto-clone requires a recording media file on disk"
                            )
                        })?;
                    let first_speech_sec = words
                        .iter()
                        .find(|w| !w.trimmed)
                        .map(|w| w.start_sec)
                        .unwrap_or(0.0);
                    let tmp_wav = self
                        .config_dir
                        .join("tts_cache")
                        .join(format!("{}.wav", next_unique_id("mcp_clone_sample")));
                    let clone_name = format!(
                        "OpenScreen — {}",
                        if doc.project.title.trim().is_empty() {
                            "Recording"
                        } else {
                            doc.project.title.trim()
                        }
                    );
                    let cloned = crate::settings_store::extract_voice_clone_sample_wav(
                        media,
                        &tmp_wav,
                        first_speech_sec,
                        40.0,
                    )
                    .and_then(|_| {
                        crate::settings_store::clone_elevenlabs_voice(
                            &api_key,
                            &clone_name,
                            &tmp_wav,
                        )
                    });
                    let _ = fs::remove_file(&tmp_wav);
                    let cloned_opt = cloned?;
                    voice_id = cloned_opt.voice_id.clone();
                    if !doc
                        .legacy_editor
                        .as_ref()
                        .is_some_and(serde_json::Value::is_object)
                    {
                        doc.legacy_editor = Some(serde_json::json!({}));
                    }
                    if let Some(obj) = doc
                        .legacy_editor
                        .as_mut()
                        .and_then(serde_json::Value::as_object_mut)
                    {
                        obj.insert(
                            "autoClonedVoiceId".into(),
                            serde_json::Value::String(voice_id.clone()),
                        );
                    }
                }
            }
            let persisted_model = if req.provider == "fal" {
                fal_voice_model.as_str()
            } else {
                persisted_settings.tts_audio_config.elevenlabs_model_id.as_str()
            };
            let out = crate::settings_store::synthesize_tts_take_with_model(
                &self.config_dir,
                &req.provider,
                &voice_id,
                &req.text,
                &api_key,
                Some(persisted_model),
            )?;
            (Some(out.file_path), out.duration_sec.max(0.35))
        };
        let (w, h, fps) = host_asset
            .as_ref()
            .and_then(|a| a.video.as_ref())
            .map(|v| (v.width.max(320), v.height.max(180), v.fps.clamp(15.0, 60.0)))
            .unwrap_or((1920, 1080, 30.0));

        let clip_mp4 = self
            .config_dir
            .join("tts_cache")
            .join(format!("{}.mp4", next_unique_id("mcp_synth")));
        let clip_media_path = if crate::settings_store::build_freeze_frame_extension_clip(
            host_path.as_deref(),
            cut_src,
            audio_wav.as_deref(),
            dur_sec,
            w,
            h,
            fps,
            &clip_mp4,
        )
        .is_ok()
        {
            Some(clip_mp4.to_string_lossy().into_owned())
        } else {
            None
        };

        let mut webcam_mode = InsertedWebcamMode::HideWebcam;
        let mut animated_webcam_path: Option<String> = None;
        let mut fallback_notice: Option<String> = None;

        if req.animate_webcam_pip {
            if let Some(cam) = host_asset
                .as_ref()
                .and_then(|a| a.camera_track.as_ref())
                .filter(|c| c.visible && !c.source_path.is_empty())
            {
                let api_key = self.resolve_key(&req.provider).unwrap_or_default();
                let cancel = AtomicBool::new(false);
                match crate::settings_store::generate_webcam_continuity_clip_with_options(
                    &self.config_dir,
                    &req.provider,
                    &api_key,
                    &req.text,
                    Path::new(&cam.source_path),
                    cut_src,
                    audio_wav.as_deref(),
                    dur_sec,
                    cam.width.unwrap_or(1280),
                    cam.height.unwrap_or(720),
                    fps,
                    (req.provider == "fal").then_some(fal_video_model.as_str()),
                    (req.provider == "fal").then_some(fal_video_resolution.as_str()),
                    (req.provider == "fal").then_some(fal_lipsync_mode.as_str()),
                    &cancel,
                )? {
                    crate::settings_store::ContinuityVideoOutcome::Ready {
                        webcam_mp4_path,
                        ..
                    } => {
                        webcam_mode = InsertedWebcamMode::AnimatePip;
                        animated_webcam_path =
                            Some(webcam_mp4_path.to_string_lossy().into_owned());
                    }
                    crate::settings_store::ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason,
                    } => {
                        fallback_notice = Some(reason);
                    }
                }
            } else {
                fallback_notice = Some("Host clip has no webcam track — using HideWebcam".into());
            }
        }

        let audio_str = audio_wav.as_ref().map(|p| p.to_string_lossy().into_owned());
        let outcome = crate::transcript_ops::splice_inserted_speech_clip(
            doc,
            crate::transcript_ops::SpliceInsertedSpeechInput {
                text: req.text.clone(),
                provider: req.provider.clone(),
                voice_id,
                mode,
                webcam_mode,
                clip_media_path: clip_media_path.clone().unwrap_or_default(),
                audio_path: audio_str.clone(),
                animated_webcam_path,
                duration_sec: dur_sec,
                host_asset_id,
                anchor_word_id: req.anchor_word_id.clone(),
                side,
                caption_lane: "recording".into(),
                language: "en".into(),
            },
        )?;

        Ok(McpInsertSpeechOutcome {
            clip_id: outcome.clip_id,
            asset_id: outcome.asset_id,
            word_ids: outcome.word_ids,
            audio_path: audio_str,
            video_path: clip_media_path,
            duration_sec: outcome.duration_sec,
            provider: req.provider.clone(),
            webcam_mode: match webcam_mode {
                InsertedWebcamMode::HideWebcam => "hide-webcam".into(),
                InsertedWebcamMode::AnimatePip => "animate-pip".into(),
            },
            fallback_notice,
        })
    }

    fn avatar_status(&self) -> McpAvatarStatus {
        let prof = crate::avatar_store::load_avatar_profile(&self.config_dir);
        let has_portrait = prof.has_portrait();
        let has_voice = prof.has_voice_sample();
        let has_video = prof.has_video_sample();
        let fal_ok = self.provider_configured("fal");
        let mut next_steps = Vec::new();
        if !fal_ok {
            next_steps.push(
                "Ask the user to add their fal.ai API key in AI Settings -> Voice & Lip-Sync."
                    .into(),
            );
        }
        let lip_sync_ready = narration_media::saved_video(&prof).is_some();
        if !lip_sync_ready {
            next_steps.push(
                "Use filmed project footage or supply a consented 10s reference via configureAvatar(videoSamplePath). In the desktop app the user can also record it in Voice & Lip-Sync.".into()
            );
        }
        if !has_voice {
            next_steps.push(
                "Use a preset voice or import a consented voiceSamplePath for voice cloning."
                    .into(),
            );
        }
        McpAvatarStatus {
            configured: has_portrait || has_voice || lip_sync_ready,
            ready: lip_sync_ready,
            has_portrait,
            has_voice_sample: has_voice,
            has_video_sample: has_video,
            has_idle_loop: prof.has_idle_loop(),
            voice_duration_sec: prof.voice_duration_sec,
            portrait_path: prof.portrait_path,
            voice_sample_path: prof.voice_sample_path,
            idle_loop_path: prof.idle_loop_path,
            avatar_model: prof.avatar_model,
            avatar_resolution: prof.avatar_resolution,
            fal_key_configured: fal_ok,
            capture_script_en: crate::avatar_store::AVATAR_CAPTURE_SCRIPT_EN.into(),
            capture_script_fr: crate::avatar_store::AVATAR_CAPTURE_SCRIPT_FR.into(),
            next_steps,
        }
    }

    fn configure_avatar(&self, req: &McpConfigureAvatarRequest) -> anyhow::Result<McpAvatarStatus> {
        ensure!(!req.open_studio || self.open_avatar_studio_flag.is_some(), "This server runs headlessly. Supply a consented videoSamplePath instead of openStudio.");
        let mut changed = false;
        if req.clear {
            let _ = crate::avatar_store::clear_avatar_profile(&self.config_dir)?;
            changed = true;
        }
        if let Some(video) = req.video_sample_path.as_deref() {
            self.import_presenter_video(Path::new(video))?;
            changed = true;
        }
        if let Some(p) = req
            .portrait_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = crate::avatar_store::import_avatar_portrait(&self.config_dir, Path::new(p))?;
            changed = true;
        }
        if let Some(v) = req
            .voice_sample_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = crate::avatar_store::import_avatar_voice_sample(
                &self.config_dir,
                Path::new(v),
                req.voice_transcript.as_deref(),
            )?;
            changed = true;
        }
        let mut prof = crate::avatar_store::load_avatar_profile(&self.config_dir);
        let mut mutated = false;
        if let Some(m) = req.avatar_model.as_deref().filter(|s| !s.trim().is_empty()) {
            prof.avatar_model = crate::settings_store::fal_normalize_avatar_model(m).to_owned();
            mutated = true;
        }
        if let Some(r) = req.resolution.as_deref().filter(|s| !s.trim().is_empty()) {
            prof.avatar_resolution =
                crate::settings_store::fal_normalize_video_resolution(r).to_owned();
            mutated = true;
        }
        if let Some(sp) = req.style_prompt.as_deref() {
            prof.style_prompt = sp.trim().to_owned();
            mutated = true;
        }
        if let Some(tx) = req.voice_transcript.as_deref() {
            if req.voice_sample_path.is_none() {
                prof.voice_transcript = tx.trim().to_owned();
                mutated = true;
            }
        }
        if mutated {
            crate::avatar_store::save_avatar_profile(&self.config_dir, &prof)?;
            changed = true;
        }
        if changed {
            self.avatar_changed_flag.store(true, Ordering::Relaxed);
        }
        if req.open_studio {
            if let Some(flag) = &self.open_avatar_studio_flag {
                flag.store(true, Ordering::Relaxed);
            }
        }
        Ok(self.avatar_status())
    }

    fn generate_avatar_clip_into_doc(
        &self,
        doc: &mut AxcutDocument,
        req: &McpGenerateAvatarClipRequest,
    ) -> anyhow::Result<McpGenerateAvatarClipOutcome> {
        let api_key = self
            .resolve_key("fal")
            .ok_or_else(|| anyhow::anyhow!("Missing fal.ai API key in vault"))?;
        let cancel = AtomicBool::new(false);
        let (gen, placement, attach_audio) = if req.from_clip_audio {
            let clip = req
                .target_clip_id
                .as_deref()
                .and_then(|cid| doc.timeline.clips.iter().find(|c| c.id == cid))
                .or_else(|| doc.timeline.clips.iter().find(|c| !c.is_synth_speech()))
                .ok_or_else(|| anyhow::anyhow!("No clip found in project to animate from audio"))?;
            let asset = doc
                .assets
                .iter()
                .find(|a| a.id == clip.asset_id)
                .ok_or_else(|| anyhow::anyhow!("Clip asset `{}` not found", clip.asset_id))?;
            let src_start = clip.source_start_sec;
            let src_dur = (clip.resolved_source_end_sec() - src_start).max(0.5);
            let out = crate::avatar_store::generate_avatar_from_clip_audio(
                &self.config_dir,
                &api_key,
                Path::new(&asset.original_path),
                src_start,
                src_dur,
                req.avatar_model.as_deref(),
                req.resolution.as_deref(),
                req.prompt.as_deref(),
                &cancel,
                &mut |_| {},
            )?;
            (out, crate::transcript_ops::AvatarClipPlacement::CameraOverlay, false)
        } else {
            let persisted = crate::settings_store::load_persisted_settings(&self.config_dir);
            let pl = match req.mode.as_str() {
                "prepend_clip" => crate::transcript_ops::AvatarClipPlacement::PrependClip,
                "camera_overlay" => crate::transcript_ops::AvatarClipPlacement::CameraOverlay,
                _ => crate::transcript_ops::AvatarClipPlacement::AppendClip,
            };
            let target_clip_dur = if pl == crate::transcript_ops::AvatarClipPlacement::CameraOverlay
            {
                req.target_clip_id
                    .as_deref()
                    .and_then(|cid| doc.timeline.clips.iter().find(|c| c.id == cid))
                    .or_else(|| doc.timeline.clips.iter().find(|c| !c.is_synth_speech()))
                    .map(|c| (c.timeline_end_sec - c.timeline_start_sec).max(0.5))
            } else {
                None
            };
            let out = crate::avatar_store::generate_from_scratch_avatar_clip(
                &self.config_dir,
                &api_key,
                &crate::avatar_store::GenerateAvatarClipRequest {
                    script: req.script.clone(),
                    voice_model: Some(persisted.tts_audio_config.fal_voice_model),
                    avatar_model: req.avatar_model.clone(),
                    resolution: req.resolution.clone(),
                    prompt: req.prompt.clone(),
                    language: req.language.clone(),
                    target_duration_sec: target_clip_dur,
                },
                &cancel,
                &mut |_| {},
            )?;
            (out, pl, true)
        };
        let (w, h) = match gen.resolution.as_str() {
            "480p" => (854, 480),
            "1080p" => (1920, 1080),
            _ => (1280, 720),
        };
        let video_str = gen.video_path.to_string_lossy().into_owned();
        let audio_str = gen.audio_path.to_string_lossy().into_owned();
        let lang = req.language.as_deref().unwrap_or("en");
        let speech_dur = if gen.speech_duration_sec > 0.1 {
            gen.speech_duration_sec
        } else {
            gen.duration_sec
        };
        let attached = crate::transcript_ops::attach_generated_avatar_clip_to_doc(
            doc,
            &video_str,
            attach_audio.then_some(audio_str.as_str()),
            &req.script,
            speech_dur,
            w,
            h,
            30.0,
            lang,
            placement,
            req.target_clip_id.as_deref(),
        )?;
        Ok(McpGenerateAvatarClipOutcome {
            clip_id: attached.clip_id,
            asset_id: attached.asset_id,
            video_path: video_str,
            duration_sec: attached.duration_sec,
            avatar_model: gen.avatar_model,
            resolution: gen.resolution,
            voice_model: gen.voice_model,
            used_cloned_voice: gen.used_cloned_voice,
            word_count: attached.word_ids.len(),
            placement: if req.from_clip_audio {
                "camera_overlay".into()
            } else {
                req.mode.clone()
            },
        })
    }

    fn ensure_avatar_idle_loop(
        &self,
        req: &McpEnsureAvatarIdleLoopRequest,
    ) -> anyhow::Result<McpEnsureAvatarIdleLoopOutcome> {
        let prof_before = crate::avatar_store::load_avatar_profile(&self.config_dir);
        let had_before = prof_before.has_idle_loop();
        if let Some(existing) = prof_before
            .idle_loop_path
            .filter(|p| Path::new(p).is_file())
        {
            return Ok(McpEnsureAvatarIdleLoopOutcome {
                ready: true,
                idle_loop_path: existing,
                generated_now: false,
            });
        }
        let api_key = self
            .resolve_key("fal")
            .ok_or_else(|| anyhow::anyhow!("Missing fal.ai API key in vault"))?;
        let cancel = AtomicBool::new(false);
        let loop_path = crate::avatar_store::ensure_avatar_idle_loop(
            &self.config_dir,
            &api_key,
            req.avatar_model.as_deref(),
            req.resolution.as_deref(),
            &cancel,
            &mut |_| {},
        )?;
        self.avatar_changed_flag.store(true, Ordering::Relaxed);
        Ok(McpEnsureAvatarIdleLoopOutcome {
            ready: loop_path.is_file(),
            idle_loop_path: loop_path.to_string_lossy().into_owned(),
            generated_now: !had_before,
        })
    }

    fn generate_avatar_timeline_into_doc(
        &self,
        doc: &mut AxcutDocument,
        req: &McpGenerateAvatarTimelineRequest,
    ) -> anyhow::Result<McpGenerateAvatarTimelineOutcome> {
        let api_key = self
            .resolve_key("fal")
            .ok_or_else(|| anyhow::anyhow!("Missing fal.ai API key in vault"))?;
        let clip = req
            .clip_id
            .as_deref()
            .and_then(|cid| doc.timeline.clips.iter().find(|c| c.id == cid))
            .or_else(|| doc.timeline.clips.iter().find(|c| !c.is_synth_speech()))
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("No target clip found in project"))?;
        let target_dur = (clip.timeline_end_sec - clip.timeline_start_sec).max(0.5);
        let persisted = crate::settings_store::load_persisted_settings(&self.config_dir);
        let cancel = AtomicBool::new(false);
        let out = crate::avatar_store::generate_avatar_timeline(
            &self.config_dir,
            &api_key,
            &crate::avatar_store::GenerateAvatarTimelineRequest {
                target_duration_sec: target_dur,
                segments: req
                    .segments
                    .iter()
                    .map(|s| crate::avatar_store::AvatarTimelineCueInput {
                        start_sec: s.start_sec,
                        text: s.text.clone(),
                    })
                    .collect(),
                voice_model: Some(persisted.tts_audio_config.fal_voice_model),
                avatar_model: req.avatar_model.clone(),
                resolution: req.resolution.clone(),
                prompt: req.prompt.clone(),
                language: req.language.clone(),
            },
            &cancel,
            &mut |_| {},
        )?;
        self.avatar_changed_flag.store(true, Ordering::Relaxed);

        let (w, h) = match out.resolution.as_str() {
            "480p" => (854, 480),
            "1080p" => (1920, 1080),
            _ => (1280, 720),
        };
        let video_str = out.video_path.to_string_lossy().into_owned();
        let audio_str = out.audio_path.to_string_lossy().into_owned();
        let lang = req.language.as_deref().unwrap_or("en");
        let cue_tuples: Vec<(f64, f64, String)> = out
            .cues
            .iter()
            .map(|c| (c.start_sec, c.end_sec, c.text.clone()))
            .collect();
        let attached = crate::transcript_ops::attach_generated_avatar_timeline_to_doc(
            doc,
            &video_str,
            &audio_str,
            &cue_tuples,
            out.duration_sec,
            w,
            h,
            lang,
            Some(&clip.id),
        )?;

        Ok(McpGenerateAvatarTimelineOutcome {
            clip_id: attached.clip_id,
            asset_id: attached.asset_id,
            video_path: video_str,
            audio_path: audio_str,
            duration_sec: attached.duration_sec,
            cues: out
                .cues
                .into_iter()
                .map(|c| McpAvatarTimelineSegmentResolved {
                    start_sec: c.start_sec,
                    end_sec: c.end_sec,
                    text: c.text,
                })
                .collect(),
            idle_loop_path: out
                .idle_loop_path
                .map(|p| p.to_string_lossy().into_owned()),
            avatar_model: out.avatar_model,
            resolution: out.resolution,
            voice_model: out.voice_model,
            used_cloned_voice: out.used_cloned_voice,
            word_count: attached.word_ids.len(),
        })
    }

    fn switch_clip_camera_source_in_doc(
        &self,
        doc: &mut AxcutDocument,
        clip_id: Option<&str>,
        source: openscreen_core::document::CameraTrackSource,
    ) -> anyhow::Result<serde_json::Value> {
        let id = match clip_id {
            Some(id) => id.to_owned(),
            None => doc
                .timeline
                .clips
                .iter()
                .find(|c| !c.is_synth_speech())
                .context("No target clip found in project")?
                .id
                .clone(),
        };
        let asset_id = openscreen_core::narration_clips::isolate_clip(doc, &id)?;
        let asset_idx = doc
            .assets
            .iter()
            .position(|a| a.id == asset_id)
            .context("Clip asset not found")?;
        let switched =
            crate::transcript_ops::switch_asset_camera_source(doc, asset_idx, source).is_some();
        let cam = doc.assets[asset_idx].camera_track.as_ref();
        Ok(serde_json::json!({
            "clipId": id,
            "assetId": asset_id,
            "switched": switched,
            "activeSource": cam.map(|c| c.active_source),
            "sourcePath": cam.map(|c| c.source_path.as_str()),
            "effectiveAudioPath": doc.assets[asset_idx].effective_audio_source_path(),
        }))
    }
}

struct DynamicLiveEditorHost {
    inner: std::sync::RwLock<Option<Arc<dyn LiveEditorHost>>>,
}

impl DynamicLiveEditorHost {
    fn new() -> Self {
        Self {
            inner: std::sync::RwLock::new(None),
        }
    }

    fn set(&self, host: Option<Arc<dyn LiveEditorHost>>) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = host;
        }
    }
}

impl LiveEditorHost for DynamicLiveEditorHost {
    fn snapshot(&self) -> Option<LiveEditorSnapshot> {
        let host = self.inner.read().ok().and_then(|g| g.clone())?;
        host.snapshot()
    }

    fn apply(
        &self,
        expected_revision: u64,
        next_doc: AxcutDocument,
        summary: &str,
    ) -> LiveApplyResult {
        let host = self.inner.read().ok().and_then(|g| g.clone());
        match host {
            Some(h) => h.apply(expected_revision, next_doc, summary),
            None => LiveApplyResult::NoEditor,
        }
    }
}

struct DynamicLiveCaptureHost {
    inner: std::sync::RwLock<Option<Arc<dyn LiveCaptureHost>>>,
}

impl DynamicLiveCaptureHost {
    fn new() -> Self {
        Self {
            inner: std::sync::RwLock::new(None),
        }
    }

    fn set(&self, host: Option<Arc<dyn LiveCaptureHost>>) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = host;
        }
    }
}

impl LiveCaptureHost for DynamicLiveCaptureHost {
    fn list_sources(&self) -> anyhow::Result<Value> {
        let host = self
            .inner
            .read()
            .ok()
            .and_then(|g| g.clone())
            .context("Live screen capture is unavailable (no desktop capture host attached)")?;
        host.list_sources()
    }

    fn start_recording(&self, request: &Value) -> anyhow::Result<Value> {
        let host = self
            .inner
            .read()
            .ok()
            .and_then(|g| g.clone())
            .context("Live screen capture is unavailable (no desktop capture host attached)")?;
        host.start_recording(request)
    }

    fn stop_recording(&self, title: Option<&str>) -> anyhow::Result<Value> {
        let host = self
            .inner
            .read()
            .ok()
            .and_then(|g| g.clone())
            .context("Live screen capture is unavailable (no desktop capture host attached)")?;
        host.stop_recording(title)
    }

    fn wait_for_recording(&self, timeout_ms: u64) -> anyhow::Result<Value> {
        let host = self
            .inner
            .read()
            .ok()
            .and_then(|g| g.clone())
            .context("Live screen capture is unavailable (no desktop capture host attached)")?;
        host.wait_for_recording(timeout_ms)
    }

    fn is_recording(&self) -> bool {
        self.inner
            .read()
            .ok()
            .and_then(|g| g.clone())
            .is_some_and(|h| h.is_recording())
    }
}

struct AcpEphemeralHttp {
    url: String,
    token: String,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

struct McpSharedState {
    projects_dir: std::sync::RwLock<PathBuf>,
    config_dir: std::sync::RwLock<PathBuf>,
    vault: std::sync::RwLock<Option<Arc<dyn SecretStore + Send + Sync>>>,
    open_avatar_studio_flag: Arc<AtomicBool>,
    avatar_changed_flag: Arc<AtomicBool>,
    mutated_project_id: Arc<std::sync::Mutex<Option<String>>>,
    live_editor: Arc<DynamicLiveEditorHost>,
    live_capture: Arc<DynamicLiveCaptureHost>,
    acp_http: std::sync::Mutex<Option<AcpEphemeralHttp>>,
}

impl McpSharedState {
    fn new(projects_dir: PathBuf, config_dir: PathBuf) -> Self {
        Self {
            projects_dir: std::sync::RwLock::new(projects_dir),
            config_dir: std::sync::RwLock::new(config_dir),
            vault: std::sync::RwLock::new(None),
            open_avatar_studio_flag: Arc::new(AtomicBool::new(false)),
            avatar_changed_flag: Arc::new(AtomicBool::new(false)),
            mutated_project_id: Arc::new(std::sync::Mutex::new(None)),
            live_editor: Arc::new(DynamicLiveEditorHost::new()),
            live_capture: Arc::new(DynamicLiveCaptureHost::new()),
            acp_http: std::sync::Mutex::new(None),
        }
    }

    fn build_mcp_server(&self, allow_edits: bool) -> McpServer {
        let projects_dir = self
            .projects_dir
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| crate::settings_store::default_app_config_dir().join("projects"));
        let config_dir = self
            .config_dir
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| crate::settings_store::default_app_config_dir());
        let vault = self.vault.read().ok().and_then(|g| g.clone());

        let store = ProjectStore::new(&projects_dir);
        let mut srv = McpServer::new(store, allow_edits);
        srv.ctx.media_probe = Some(crate::media_probe::prepare_document);
        #[cfg(feature = "compositor-bridge")]
        {
            srv.ctx.exporter = Some(export_snapshot);
            srv.ctx.shader_checker = Some(check_shader_effect_native);
        }
        let mutated_slot = Arc::clone(&self.mutated_project_id);
        srv.ctx.on_project_saved = Some(Arc::new(move |pid: &str| {
            if let Ok(mut guard) = mutated_slot.lock() {
                *guard = Some(pid.to_owned());
            }
        }));
        srv.ctx.perception = Some(perception_backend(config_dir.clone()));
        srv.ctx.speech_backend = Some(Arc::new(AppMcpSpeechBackend {
            config_dir,
            vault,
            open_avatar_studio_flag: Some(Arc::clone(&self.open_avatar_studio_flag)),
            avatar_changed_flag: Arc::clone(&self.avatar_changed_flag),
        }));
        srv.ctx.live_editor = Some(Arc::clone(&self.live_editor) as Arc<dyn LiveEditorHost>);
        srv.ctx.live_capture = Some(Arc::clone(&self.live_capture) as Arc<dyn LiveCaptureHost>);
        srv
    }

    fn ensure_acp_live_endpoint(&self) -> anyhow::Result<(String, String)> {
        let mut guard = self
            .acp_http
            .lock()
            .map_err(|_| anyhow::anyhow!("ACP Live MCP mutex poisoned"))?;
        if let Some(ref ep) = *guard {
            return Ok((ep.url.clone(), ep.token.clone()));
        }
        let token = generate_secure_token();
        // Dedicated internal loopback HTTP MCP server for ACP Chat:
        // - Always binds `127.0.0.1:0` (OS-assigned free port) with a fresh CSPRNG bearer token
        // - Always enables `allow_edits = true` (mutations are gated by ACP permission prompts)
        // - Shares the EXACT live editor, live capture, speech, perception, and project store!
        let server = Arc::new(self.build_mcp_server(true));
        let http = McpHttpServer::bind(0, token.clone(), server)?;
        let bound_port = http.port();
        let url = format!("http://127.0.0.1:{bound_port}/mcp");
        let shutdown = http.shutdown_handle();
        let thread = std::thread::Builder::new()
            .name("openscreen-acp-mcp-http".to_owned())
            .spawn(move || {
                if let Err(err) = http.run() {
                    eprintln!("[mcp-runtime] ACP ephemeral HTTP loop stopped: {err:#}");
                }
            })
            .context("failed to spawn ephemeral ACP Live MCP HTTP thread")?;

        *guard = Some(AcpEphemeralHttp {
            url: url.clone(),
            token: token.clone(),
            shutdown,
            thread: Some(thread),
        });
        Ok((url, token))
    }

    fn stop_acp_live_endpoint(&self) {
        let taken = self.acp_http.lock().ok().and_then(|mut g| g.take());
        if let Some(mut ep) = taken {
            ep.shutdown.store(true, Ordering::Relaxed);
            if let Some(handle) = ep.thread.take() {
                let _ = handle.join();
            }
        }
    }

    fn active_acp_url(&self) -> Option<String> {
        self.acp_http
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|ep| ep.url.clone()))
    }

    fn resolve_fal_key(&self) -> Option<String> {
        if let Some(v) = self.vault.read().ok().and_then(|g| g.clone()) {
            if let Ok((Some(sec), _)) = crate::settings_store::resolve_tts_api_key(v.as_ref(), "fal")
            {
                let trimmed = sec.expose().trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
            if let Ok((Some(sec), _)) = openscreen_core::secrets::resolve_provider_api_key(
                v.as_ref(),
                "fal",
                &["FAL_KEY", "FAL_API_KEY"],
            ) {
                let trimmed = sec.expose().trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
        for env_key in ["FAL_KEY", "FAL_API_KEY"] {
            if let Ok(val) = std::env::var(env_key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
        None
    }
}

/// Thread-safe handle linking [`crate::acp_runtime::AcpChatController`] to
/// [`McpRuntimeController`]'s live editor, live capture, speech/perception backends,
/// and ephemeral loopback HTTP MCP server.
#[derive(Clone)]
pub struct AcpLiveMcpHandle {
    shared: Arc<McpSharedState>,
}

impl AcpLiveMcpHandle {
    /// Create a standalone handle when no [`McpRuntimeController`] was provided.
    pub fn standalone(projects_dir: PathBuf, config_dir: PathBuf) -> Self {
        Self {
            shared: Arc::new(McpSharedState::new(projects_dir, config_dir)),
        }
    }

    /// Ensure the dedicated ephemeral loopback Live MCP HTTP server is running on
    /// `127.0.0.1:<free_port>/mcp` and return `(url, bearer_token)`.
    pub fn ensure_endpoint(&self) -> anyhow::Result<(String, String)> {
        self.shared.ensure_acp_live_endpoint()
    }

    /// Stop the dedicated ephemeral ACP Live MCP HTTP server cleanly.
    pub fn stop(&self) {
        self.shared.stop_acp_live_endpoint();
    }

    /// Return the currently running ephemeral ACP Live MCP URL, if any.
    pub fn active_url(&self) -> Option<String> {
        self.shared.active_acp_url()
    }

    /// Resolve a `fal.ai` API key from the shared vault (or `FAL_KEY` / `FAL_API_KEY` env).
    pub fn resolve_fal_key(&self) -> Option<String> {
        self.shared.resolve_fal_key()
    }
}

pub struct McpRuntimeController {
    projects_dir: PathBuf,
    config_dir: PathBuf,
    shared: Arc<McpSharedState>,
    app_channel: Option<AppChannelServer>,
    shutdown: Option<Arc<AtomicBool>>,
    thread: Option<JoinHandle<()>>,
    status: McpRuntimeStatus,
}

impl McpRuntimeController {
    pub fn new(projects_dir: PathBuf) -> Self {
        let config_dir = crate::settings_store::default_app_config_dir();
        let shared = Arc::new(McpSharedState::new(projects_dir.clone(), config_dir.clone()));
        Self {
            projects_dir,
            config_dir,
            shared,
            app_channel: None,
            shutdown: None,
            thread: None,
            status: McpRuntimeStatus::default(),
        }
    }

    pub fn projects_dir(&self) -> &Path {
        &self.projects_dir
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    /// Obtain a cloneable handle sharing this controller's live editor/capture hosts,
    /// vault, and ephemeral ACP Live MCP HTTP server.
    pub fn acp_live_handle(&self) -> AcpLiveMcpHandle {
        AcpLiveMcpHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Start (or reuse) the dedicated ephemeral loopback HTTP MCP server for ACP Chat
    /// (`127.0.0.1:0` with a fresh CSPRNG bearer token and `allow_edits = true`),
    /// completely independent of the user's external HTTP MCP port toggle.
    pub fn ensure_acp_live_endpoint(&mut self) -> anyhow::Result<(String, String)> {
        self.shared.ensure_acp_live_endpoint()
    }

    /// Alias for [`Self::ensure_acp_live_endpoint`].
    pub fn ensure_acp_mcp_endpoint(&mut self) -> anyhow::Result<(String, String)> {
        self.ensure_acp_live_endpoint()
    }

    /// Stop the dedicated ephemeral ACP Live MCP HTTP server (leaving external HTTP MCP
    /// and the local app channel untouched).
    pub fn stop_acp_live_endpoint(&mut self) {
        self.shared.stop_acp_live_endpoint();
    }

    pub fn take_open_avatar_studio_request(&self) -> bool {
        self.shared
            .open_avatar_studio_flag
            .swap(false, Ordering::Relaxed)
    }

    pub fn take_avatar_profile_changed(&self) -> bool {
        self.shared
            .avatar_changed_flag
            .swap(false, Ordering::Relaxed)
    }

    pub fn take_mutated_project_id(&self) -> Option<String> {
        self.shared
            .mutated_project_id
            .lock()
            .ok()
            .and_then(|mut g| g.take())
    }

    pub fn set_speech_runtime(
        &mut self,
        config_dir: PathBuf,
        vault: Arc<dyn SecretStore + Send + Sync>,
    ) {
        self.config_dir = config_dir.clone();
        if let Ok(mut g) = self.shared.config_dir.write() {
            *g = config_dir;
        }
        if let Ok(mut g) = self.shared.vault.write() {
            *g = Some(vault);
        }
    }

    pub fn set_projects_dir(&mut self, projects_dir: PathBuf) {
        self.projects_dir = projects_dir.clone();
        if let Ok(mut g) = self.shared.projects_dir.write() {
            *g = projects_dir;
        }
    }

    /// Attach or detach the live native editor host. Takes effect immediately for the
    /// external loopback HTTP MCP server, the ephemeral ACP Live MCP server, and the
    /// local `app_channel` without restarting transports.
    pub fn set_live_editor(&mut self, host: Option<Arc<dyn LiveEditorHost>>) {
        self.shared.live_editor.set(host);
    }

    /// Attach or detach the live native capture host. Takes effect immediately for all
    /// transports without restarting them.
    pub fn set_live_capture(&mut self, host: Option<Arc<dyn LiveCaptureHost>>) {
        self.shared.live_capture.set(host);
    }

    fn build_mcp_server(&self, allow_edits: bool) -> McpServer {
        self.shared.build_mcp_server(allow_edits)
    }

    /// Start the local authenticated app channel (`<config_dir>/mcp-app.json` + Named Pipe /
    /// Unix socket) so `openscreen-mcp` stdio clients can edit the live open project directly.
    /// Always runs with `edits_enabled = true` (same-user local stdio rights), independent of
    /// the optional HTTP port toggle.
    pub fn start_app_channel(&mut self) -> anyhow::Result<()> {
        self.start_app_channel_in(self.config_dir.clone())
    }

    pub fn start_app_channel_in(&mut self, config_dir: PathBuf) -> anyhow::Result<()> {
        self.stop_app_channel();
        let server = Arc::new(self.build_mcp_server(true));
        let channel =
            AppChannelServer::start(config_dir, Some(self.projects_dir.clone()), server)?;
        self.app_channel = Some(channel);
        Ok(())
    }

    pub fn stop_app_channel(&mut self) {
        if let Some(mut ch) = self.app_channel.take() {
            ch.close();
        }
    }

    pub fn app_channel_endpoint(&self) -> Option<&str> {
        self.app_channel.as_ref().map(AppChannelServer::endpoint)
    }

    pub fn status(&self) -> &McpRuntimeStatus {
        &self.status
    }

    /// Stop the optional loopback HTTP MCP server (leaving any local app channel running).
    pub fn stop(&mut self) {
        if let Some(flag) = self.shutdown.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        self.status.running = false;
    }

    /// Stop the external HTTP MCP server, the local app channel (`mcp-app.json`), and the
    /// ephemeral ACP Live MCP HTTP server cleanly.
    pub fn stop_all(&mut self) {
        self.stop();
        self.stop_app_channel();
        self.stop_acp_live_endpoint();
    }

    pub fn apply_settings(&mut self, settings: &McpSettings, token: &str) -> McpRuntimeStatus {
        self.stop();
        let active_token = if token.trim().is_empty() {
            generate_secure_token()
        } else {
            token.trim().to_owned()
        };
        let requested_port = if settings.port == 0 {
            0
        } else {
            settings.port.max(1024)
        };
        self.status.enabled = settings.enabled;
        self.status.allow_edits = settings.allow_edits;
        self.status.port = requested_port;
        self.status.url = format!("http://127.0.0.1:{requested_port}/mcp");
        self.status.token = active_token.clone();
        self.status.error = None;

        if !settings.enabled {
            return self.status.clone();
        }

        let server = Arc::new(self.build_mcp_server(settings.allow_edits));
        match McpHttpServer::bind(requested_port, active_token, server) {
            Ok(http) => {
                let bound_port = http.port();
                let flag = http.shutdown_handle();
                self.status.port = bound_port;
                self.status.url = format!("http://127.0.0.1:{bound_port}/mcp");
                self.status.running = true;
                self.status.error = None;
                self.shutdown = Some(flag);
                match std::thread::Builder::new()
                    .name("openscreen-mcp-http".to_owned())
                    .spawn(move || {
                        if let Err(err) = http.run() {
                            eprintln!("[mcp-runtime] HTTP loop stopped: {err:#}");
                        }
                    }) {
                    Ok(h) => {
                        self.thread = Some(h);
                    }
                    Err(err) => {
                        self.status.running = false;
                        self.status.error = Some(format!("Failed to spawn MCP thread: {err}"));
                    }
                }
            }
            Err(err) => {
                self.status.running = false;
                self.status.error = Some(format!("{err}"));
            }
        }
        self.status.clone()
    }
}

impl Drop for McpRuntimeController {
    fn drop(&mut self) {
        self.stop_all();
    }
}

pub fn mask_token(token: &str) -> &'static str {
    if token.is_empty() {
        "Not generated"
    } else {
        "••••••••"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::secrets::InMemorySecretStore;
    use openscreen_core::store::next_unique_id;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    #[test]
    fn mcp_runtime_binds_serves_bearer_protected_jsonrpc_and_stops() {
        let dir = std::env::temp_dir().join(format!("os_mcp_rt_{}", next_unique_id("t")));
        fs::create_dir_all(&dir).unwrap();
        let vault = InMemorySecretStore::new();
        let token = load_or_create_mcp_token(&vault, &dir);
        assert_eq!(token.len(), 48);

        let mut ctrl = McpRuntimeController::new(dir.join("projects"));
        let status = ctrl.apply_settings(
            &McpSettings {
                enabled: true,
                port: 0,
                allow_edits: true,
            },
            &token,
        );
        assert!(status.running, "MCP server must run: {:?}", status.error);
        assert_ne!(status.port, 0);

        // Unauthorized call -> 401
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        let mut s1 = TcpStream::connect(("127.0.0.1", status.port)).unwrap();
        let req1 = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n\r\n{}",
            status.port,
            body.len(),
            body
        );
        s1.write_all(req1.as_bytes()).unwrap();
        let mut resp1 = String::new();
        let _ = s1.read_to_string(&mut resp1);
        assert!(resp1.contains("401 Unauthorized"), "got {resp1}");

        // Authorized call -> 200 OK with protocolVersion
        let mut s2 = TcpStream::connect(("127.0.0.1", status.port)).unwrap();
        let req2 = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{}",
            status.port,
            token,
            body.len(),
            body
        );
        s2.write_all(req2.as_bytes()).unwrap();
        let mut resp2 = String::new();
        let _ = s2.read_to_string(&mut resp2);
        assert!(resp2.contains("200 OK"), "got {resp2}");
        assert!(resp2.contains("openscreen-mcp"), "got {resp2}");

        ctrl.stop();
        assert!(!ctrl.status().running);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn round22_mcp_avatar_status_configure_open_studio_and_attach_clip() {
        let dir = std::env::temp_dir().join(format!("os_mcp_av_{}", next_unique_id("t")));
        fs::create_dir_all(&dir).unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let changed_flag = Arc::new(AtomicBool::new(false));
        let backend = AppMcpSpeechBackend {
            config_dir: dir.clone(),
            vault: Some(Arc::new(InMemorySecretStore::new())),
            open_avatar_studio_flag: Some(Arc::clone(&flag)),
            avatar_changed_flag: Arc::clone(&changed_flag),
        };

        // 1. Fresh state: not ready, quality-first OmniHuman v1.5 @ 1080p, explicit nextSteps
        let st0 = backend.avatar_status();
        assert!(!st0.ready);
        assert_eq!(st0.avatar_model, "omnihuman-v1.5");
        assert_eq!(st0.avatar_resolution, "1080p");
        assert!(!st0.next_steps.is_empty());

        // 2. configureAvatar({ openStudio: true }) flips the host studio open flag cleanly
        let png = crate::avatar_store::encode_bgra_to_png(4, 4, &[200u8; 64]).unwrap();
        let src_png = dir.join("face.png");
        fs::write(&src_png, &png).unwrap();
        let st1 = backend
            .configure_avatar(&McpConfigureAvatarRequest {
                portrait_path: Some(src_png.to_string_lossy().into_owned()),
                avatar_model: Some("kling-avatar-v2-pro".into()),
                resolution: Some("1080p".into()),
                open_studio: true,
                ..Default::default()
            })
            .unwrap();
        assert!(!st1.ready, "a portrait cannot be used for lip-sync");
        assert!(st1.has_portrait);
        assert_eq!(st1.avatar_model, "kling-avatar-v2-pro");
        assert!(flag.swap(false, Ordering::Relaxed));
        assert!(changed_flag.swap(false, Ordering::Relaxed));

        // 3. Attaching generated avatar clip supports AppendClip, PrependClip, and CameraOverlay
        let mut doc = openscreen_core::document::create_empty_document(
            "p_av",
            "Avatar Demo",
            "2026-12-16T00:00:00Z",
        );
        let out_app = crate::transcript_ops::attach_generated_avatar_clip_to_doc(
            &mut doc,
            "avatar_outro.mp4",
            None,
            "Thanks for watching this demo",
            4.0,
            1920,
            1080,
            30.0,
            "en",
            crate::transcript_ops::AvatarClipPlacement::AppendClip,
            None,
        )
        .unwrap();
        assert_eq!(doc.timeline.clips.len(), 1);
        assert_eq!(out_app.word_ids.len(), 5);

        let out_pre = crate::transcript_ops::attach_generated_avatar_clip_to_doc(
            &mut doc,
            "avatar_intro.mp4",
            None,
            "Welcome to OpenScreen",
            2.5,
            1920,
            1080,
            30.0,
            "en",
            crate::transcript_ops::AvatarClipPlacement::PrependClip,
            None,
        )
        .unwrap();
        assert_eq!(doc.timeline.clips.len(), 2);
        assert_eq!(doc.timeline.clips[0].id, out_pre.clip_id);
        assert!((doc.timeline.clips[1].timeline_start_sec - 2.5).abs() < 1e-4);

        // CameraOverlay attaches avatar video + optional narration WAV directly onto the clip's
        // SSOT `camera_track` (preserving any filmed webcam in `recorded_source_path`, zero
        // orphan voiceover pills in `doc.audio_tracks`), AND upgrades `no-webcam` -> `picture-in-picture`.
        if let Some(a) = doc.assets.iter_mut().find(|a| a.id == out_app.asset_id) {
            a.camera_track = Some(openscreen_core::document::AxcutCameraTrack {
                source_path: "filmed_webcam.mp4".into(),
                visible: true,
                ..Default::default()
            });
        }
        doc.legacy_editor = Some(serde_json::json!({
            "showWebcam": false,
            "webcamLayoutPreset": "no-webcam"
        }));
        let out_ov = crate::transcript_ops::attach_generated_avatar_clip_to_doc(
            &mut doc,
            "avatar_cam.mp4",
            Some("avatar_cam.wav"),
            "Overlay narration",
            3.0,
            1280,
            720,
            30.0,
            "en",
            crate::transcript_ops::AvatarClipPlacement::CameraOverlay,
            Some(&out_app.clip_id),
        )
        .unwrap();
        assert_eq!(out_ov.clip_id, out_app.clip_id);
        assert!(
            doc.audio_tracks.is_empty(),
            "CameraOverlay must keep avatar narration on SSOT camera_track, not as an orphan timeline pill"
        );
        let target_asset = doc.assets.iter().find(|a| a.id == out_app.asset_id).unwrap();
        let ct = target_asset.camera_track.as_ref().expect("camera_track");
        assert_eq!(ct.source_path, "avatar_cam.mp4");
        assert_eq!(ct.active_source, openscreen_core::document::CameraTrackSource::Avatar);
        assert_eq!(ct.recorded_path(), Some("filmed_webcam.mp4"));
        assert_eq!(ct.avatar_path(), Some("avatar_cam.mp4"));
        assert!(ct.has_both_sources());
        assert_eq!(ct.active_override_audio_path(), Some("avatar_cam.wav"));
        assert_eq!(target_asset.effective_audio_source_path(), "avatar_cam.wav");
        assert_eq!(
            doc.legacy_editor
                .as_ref()
                .and_then(|v| v.get("webcamLayoutPreset"))
                .and_then(serde_json::Value::as_str),
            Some("picture-in-picture")
        );

        // Switching camera source back to Recorded restores BOTH filmed webcam AND original mic audio!
        let target_idx = doc.assets.iter().position(|a| a.id == out_app.asset_id).unwrap();
        assert_eq!(
            doc.transcripts
                .iter()
                .find(|t| t.asset_id == out_app.asset_id)
                .map(|t| t.segments[0].text.as_str()),
            Some("Overlay narration"),
            "CameraOverlay with script must update doc.transcripts immediately"
        );
        // Regenerate with a SECOND different script: transcript updates to the new text while
        // `recorded_transcript` keeps the original pre-avatar transcript intact!
        let _ = crate::transcript_ops::attach_generated_avatar_clip_to_doc(
            &mut doc,
            "avatar_cam_v2.mp4",
            Some("avatar_cam_v2.wav"),
            "Updated second narration",
            3.5,
            1280,
            720,
            30.0,
            "en",
            crate::transcript_ops::AvatarClipPlacement::CameraOverlay,
            Some(&out_app.clip_id),
        )
        .unwrap();
        assert_eq!(
            doc.transcripts
                .iter()
                .find(|t| t.asset_id == out_app.asset_id)
                .map(|t| t.segments[0].text.as_str()),
            Some("Updated second narration")
        );
        assert!(crate::transcript_ops::switch_asset_camera_source(
            &mut doc,
            target_idx,
            openscreen_core::document::CameraTrackSource::Recorded,
        )
        .is_some());
        let target_after = &doc.assets[target_idx];
        assert_eq!(
            target_after.camera_track.as_ref().unwrap().source_path,
            "filmed_webcam.mp4"
        );
        assert_eq!(
            target_after
                .camera_track
                .as_ref()
                .unwrap()
                .active_override_audio_path(),
            None
        );
        assert_eq!(
            target_after.effective_audio_source_path(),
            target_after.original_path.as_str()
        );
        assert_eq!(
            doc.transcripts
                .iter()
                .find(|t| t.asset_id == out_app.asset_id)
                .map(|t| t.segments[0].text.as_str()),
            Some("Thanks for watching this demo"),
            "Switching back to Recorded must restore original pre-avatar transcript"
        );
        // Switching back to Avatar restores the latest avatar script transcript too!
        assert!(crate::transcript_ops::switch_asset_camera_source(
            &mut doc,
            target_idx,
            openscreen_core::document::CameraTrackSource::Avatar,
        )
        .is_some());
        assert_eq!(
            doc.transcripts
                .iter()
                .find(|t| t.asset_id == out_app.asset_id)
                .map(|t| t.segments[0].text.as_str()),
            Some("Updated second narration")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn round26_atomic_mcp_avatar_timeline_idle_loop_and_per_clip_camera_switch() {
        let dir = std::env::temp_dir().join(format!("os_mcp_r26_{}", next_unique_id("t")));
        fs::create_dir_all(&dir).unwrap();

        // 1. MCP tool schema exposes all 3 atomic per-clip Round 26 Avatar tools
        let defs = openscreen_mcp::tools::list_tool_definitions();
        for tool_name in [
            "ensureAvatarIdleLoop",
            "generateAvatarTimeline",
            "switchClipCameraSource",
        ] {
            assert!(
                defs.iter().any(|t| t.name == tool_name),
                "MCP tool `{tool_name}` must be registered in list_tool_definitions()"
            );
        }

        // 2. Cached Idle Loop hit returns immediately with zero network call
        let idle_file = dir.join("cached_idle_loop.mp4");
        fs::write(&idle_file, b"mock-idle-mp4").unwrap();
        let mut prof = crate::avatar_store::load_avatar_profile(&dir);
        prof.idle_loop_path = Some(idle_file.to_string_lossy().into_owned());
        crate::avatar_store::save_avatar_profile(&dir, &prof).unwrap();

        let backend = AppMcpSpeechBackend {
            config_dir: dir.clone(),
            vault: Some(Arc::new(InMemorySecretStore::new())),
            open_avatar_studio_flag: Some(Arc::new(AtomicBool::new(false))),
            avatar_changed_flag: Arc::new(AtomicBool::new(false)),
        };
        assert!(backend.avatar_status().has_idle_loop);
        let idle_res = backend
            .ensure_avatar_idle_loop(&McpEnsureAvatarIdleLoopRequest {
                avatar_model: None,
                resolution: None,
            })
            .unwrap();
        assert!(idle_res.ready && !idle_res.generated_now);
        assert_eq!(
            idle_res.idle_loop_path,
            idle_file.to_string_lossy().as_ref()
        );

        // 3. Per-clip multi-cue attachment extends Clip 1 cleanly, ripples Clip 2, leaves Clip 2
        //    transcript untouched, persists `avatar_cues`, and supports reversible `Recorded <-> Avatar`!
        let mut doc = openscreen_core::document::create_empty_document(
            "p_r26",
            "Per-Clip Timeline",
            "2026-12-16T00:00:00Z",
        );
        let c1_out = crate::transcript_ops::attach_generated_avatar_clip_to_doc(
            &mut doc,
            "clip1_screen.mp4",
            None,
            "Original clip one",
            8.0,
            1920,
            1080,
            30.0,
            "en",
            crate::transcript_ops::AvatarClipPlacement::AppendClip,
            None,
        )
        .unwrap();
        let c2_out = crate::transcript_ops::attach_generated_avatar_clip_to_doc(
            &mut doc,
            "clip2_screen.mp4",
            None,
            "Second clip untouched",
            6.0,
            1920,
            1080,
            30.0,
            "en",
            crate::transcript_ops::AvatarClipPlacement::AppendClip,
            None,
        )
        .unwrap();
        if let Some(a1) = doc.assets.iter_mut().find(|a| a.id == c1_out.asset_id) {
            a1.camera_track = Some(openscreen_core::document::AxcutCameraTrack {
                source_path: "filmed_cam_c1.mp4".into(),
                visible: true,
                ..Default::default()
            });
        }

        let cues = vec![
            (1.0_f64, 2.5_f64, "Hello intro".to_owned()),
            (5.0_f64, 9.2_f64, "Closing summary".to_owned()),
        ];
        let tl_out = crate::transcript_ops::attach_generated_avatar_timeline_to_doc(
            &mut doc,
            "avatar_tl_c1.mp4",
            "avatar_tl_c1.wav",
            &cues,
            9.2,
            1920,
            1080,
            "en",
            Some(&c1_out.clip_id),
        )
        .unwrap();
        assert_eq!(tl_out.clip_id, c1_out.clip_id);
        // Clip 1 extended from 8.0s -> 9.2s, Clip 2 rippled to [9.2..15.2s]
        let c1 = doc.timeline.clips.iter().find(|c| c.id == c1_out.clip_id).unwrap();
        let c2 = doc.timeline.clips.iter().find(|c| c.id == c2_out.clip_id).unwrap();
        assert!((c1.timeline_end_sec - 9.2).abs() < 0.05);
        assert!((c2.timeline_start_sec - 9.2).abs() < 0.05);
        assert!((c2.timeline_end_sec - 15.2).abs() < 0.05);

        let a1 = doc.assets.iter().find(|a| a.id == c1_out.asset_id).unwrap();
        let ct1 = a1.camera_track.as_ref().unwrap();
        assert_eq!(ct1.avatar_cues.len(), 2);
        assert_eq!(ct1.avatar_cues[0].text, "Hello intro");
        assert!((ct1.avatar_cues[1].start_sec - 5.0).abs() < 1e-6);
        assert_eq!(ct1.active_source, openscreen_core::document::CameraTrackSource::Avatar);

        // Clip 1 transcript has exact 2 segments aligned to [1.0..2.5] and [5.0..9.2]
        let tr1 = doc.transcripts.iter().find(|t| t.asset_id == c1_out.asset_id).unwrap();
        assert_eq!(tr1.segments.len(), 2);
        assert!((tr1.segments[0].start_sec - 1.0).abs() < 1e-6);
        assert!((tr1.segments[0].end_sec - 2.5).abs() < 1e-6);
        assert!((tr1.segments[1].start_sec - 5.0).abs() < 1e-6);
        assert!((tr1.segments[1].end_sec - 9.2).abs() < 1e-6);

        // Clip 2 transcript remained 100% isolated & untouched!
        let tr2 = doc.transcripts.iter().find(|t| t.asset_id == c2_out.asset_id).unwrap();
        assert_eq!(tr2.segments[0].text, "Second clip untouched");

        // Save project into ProjectStore and dispatch real JSON-RPC `switchClipCameraSource`
        let projects_dir = dir.join("projects");
        fs::create_dir_all(&projects_dir).unwrap();
        let store = ProjectStore::new(&projects_dir);
        store.save_project(doc).unwrap();
        let mut srv = McpServer::new(ProjectStore::new(&projects_dir), true);
        srv.ctx.speech_backend = Some(Arc::new(backend));

        let req_rec = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "switchClipCameraSource",
                "arguments": {
                    "projectId": "p_r26",
                    "clipId": c1_out.clip_id,
                    "source": "recorded"
                }
            }
        });
        let resp_rec = srv.handle_json_str(&req_rec.to_string()).unwrap();
        assert!(
            !resp_rec.contains("\"isError\":true"),
            "switchClipCameraSource(recorded) failed: {resp_rec}"
        );
        let reloaded_rec = store.get_project("p_r26").unwrap();
        let a1_rec = reloaded_rec.assets.iter().find(|a| a.id == c1_out.asset_id).unwrap();
        assert_eq!(a1_rec.camera_track.as_ref().unwrap().source_path, "filmed_cam_c1.mp4");
        let tr1_rec = reloaded_rec.transcripts.iter().find(|t| t.asset_id == c1_out.asset_id).unwrap();
        assert_eq!(tr1_rec.segments[0].text, "Original clip one");

        let req_av = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "switchClipCameraSource",
                "arguments": {
                    "projectId": "p_r26",
                    "clipId": c1_out.clip_id,
                    "source": "avatar"
                }
            }
        });
        let resp_av = srv.handle_json_str(&req_av.to_string()).unwrap();
        assert!(
            !resp_av.contains("\"isError\":true"),
            "switchClipCameraSource(avatar) failed: {resp_av}"
        );
        let reloaded_av = store.get_project("p_r26").unwrap();
        let a1_av = reloaded_av.assets.iter().find(|a| a.id == c1_out.asset_id).unwrap();
        assert_eq!(a1_av.camera_track.as_ref().unwrap().source_path, "avatar_tl_c1.mp4");
        let tr1_av = reloaded_av.transcripts.iter().find(|t| t.asset_id == c1_out.asset_id).unwrap();
        assert_eq!(tr1_av.segments.len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "compositor-bridge")]
    #[test]
    fn mcp_runtime_wires_native_shader_checker_for_offmenu_tools() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-mcp-fx-{}",
            next_unique_id("t")
        ));
        let projects_dir = dir.join("projects");
        fs::create_dir_all(&projects_dir).unwrap();
        let mut doc = openscreen_core::document::create_empty_document(
            "p_fx_native",
            "Native FX MCP",
            "2026-12-19T00:00:00Z",
        );
        doc.assets.push(
            serde_json::from_value(json!({
                "id": "a1",
                "kind": "video",
                "label": "take.mp4",
                "originalPath": "/tmp/take.mp4",
                "durationSec": 8.0,
                "video": { "width": 1920, "height": 1080, "fps": 60.0 }
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 8.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 8.0,
                "origin": "user"
            }))
            .unwrap(),
        );
        let store = ProjectStore::new(&projects_dir);
        store.save_project(doc).unwrap();
        let srv = headless_server(ProjectStore::new(&projects_dir), true);

        // 1. Valid WGSL compiles natively via `shader_fx::check_for_agent` and returns cost tier.
        let check_ok = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "checkShaderEffect",
                "arguments": {
                    "code": "fn effect(uv: vec2<f32>) -> vec4<f32> {\n    return frame(uv) * vec4<f32>(vec3<f32>(params.gain), 1.0);\n}\n",
                    "params": [
                        { "name": "gain", "label": "Gain", "type": "number", "default": 0.8, "min": 0.0, "max": 2.0 }
                    ]
                }
            }
        });
        let resp_ok = srv.handle_json_str(&check_ok.to_string()).unwrap();
        assert!(
            !resp_ok.contains("\"isError\":true") && resp_ok.contains("light"),
            "valid WGSL must pass native GPU compilation: {resp_ok}"
        );

        // 2. Invalid WGSL is rejected by native compiler before mutating any project!
        let check_bad = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "addEffect",
                "arguments": {
                    "projectId": "p_fx_native",
                    "name": "Broken",
                    "startSec": 1.0,
                    "endSec": 3.0,
                    "code": "fn effect(uv: vec2<f32>) -> vec4<f32> { return nonexistent_fn(uv); }"
                }
            }
        });
        let resp_bad = srv.handle_json_str(&check_bad.to_string()).unwrap();
        assert!(
            resp_bad.contains("\"isError\":true"),
            "invalid WGSL must be rejected by native compiler: {resp_bad}"
        );
        let unchanged = store.get_project("p_fx_native").unwrap();
        assert!(unchanged.shader_effects.as_deref().unwrap_or(&[]).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    fn write_test_wav_with_silence(path: &Path) {
        let sample_rate = 48_000u32;
        let total_samples = (sample_rate as usize * 3) / 2; // 1.5 s mono
        let mut pcm = Vec::with_capacity(total_samples * 2);
        for i in 0..total_samples {
            let t = i as f64 / f64::from(sample_rate);
            let sample = if t < 0.45 || t >= 1.15 {
                let amp = 0.25 * 32_767.0;
                (amp * (2.0 * std::f64::consts::PI * 440.0 * t).sin()) as i16
            } else {
                0i16 // 0.7 s silence span (>= 0.5 s threshold)
            };
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
        let data_len = pcm.len() as u32;
        let mut wav = Vec::with_capacity(44 + pcm.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        wav.extend_from_slice(&pcm);
        fs::write(path, wav).unwrap();
    }

    fn rpc_call(srv: &McpServer, id: i64, name: &str, args: Value) -> Value {
        let raw = srv
            .handle_json_str(
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "tools/call",
                    "params": { "name": name, "arguments": args }
                })
                .to_string(),
            )
            .expect("RPC response");
        serde_json::from_str(&raw).expect("valid JSON-RPC response")
    }

    fn first_text_json(resp: &Value) -> Value {
        let text = resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("expected text content in {resp}"));
        serde_json::from_str(text).unwrap_or_else(|e| panic!("expected JSON text ({e}): {text}"))
    }

    #[test]
    fn mcp_perception_audio_presets_skills_and_media_end_to_end() {
        let dir = std::env::temp_dir().join(format!(
            "os_mcp_e2e_v25_{}",
            next_unique_id("t")
        ));
        let config_dir = dir.join("config");
        let projects_dir = dir.join("projects");
        fs::create_dir_all(&config_dir).unwrap();
        fs::create_dir_all(&projects_dir).unwrap();

        // Save a custom user Style Preset in config_dir so listStylePresets / applyStylePreset see it.
        let mut custom_appearance = crate::presets_store::builtin_style_presets()[0].appearance.clone();
        custom_appearance.padding_pct = 14.0;
        custom_appearance.roundness_px = 20.0;
        let saved_preset = crate::presets_store::StylePresetStore::new(&config_dir)
            .create("Brand Mint", custom_appearance)
            .unwrap();

        // Build an MCP server wired exactly like McpRuntimeController / headless_server.
        let mut srv = McpServer::new(ProjectStore::new(&projects_dir), true);
        srv.ctx.media_probe = Some(crate::media_probe::prepare_document);
        srv.ctx.perception = Some(perception_backend(config_dir.clone()));
        srv.ctx.speech_backend = Some(narration_backend(config_dir.clone(), None));

        // 1. Embedded Skills (`listSkills` + `getSkill` including WGSL cookbook).
        let skills_resp = rpc_call(&srv, 1, "listSkills", json!({}));
        assert_ne!(skills_resp["result"]["isError"], true);
        let skills_payload = first_text_json(&skills_resp);
        assert_eq!(skills_payload["skills"].as_array().unwrap().len(), 8);

        let cookbook_resp = rpc_call(
            &srv,
            2,
            "getSkill",
            json!({ "name": "openscreen-effects", "reference": "references/cookbook.md" }),
        );
        assert_ne!(cookbook_resp["result"]["isError"], true);
        let cookbook_payload = first_text_json(&cookbook_resp);
        assert!(
            cookbook_payload["content"]
                .as_str()
                .unwrap()
                .contains("fn effect("),
            "cookbook must contain real WGSL effect recipes"
        );

        // 2. Project creation + Style Presets (`listStylePresets` returns saved user preset + `applyStylePreset`).
        let created = first_text_json(&rpc_call(
            &srv,
            3,
            "createProject",
            json!({ "title": "Audio & Media E2E" }),
        ));
        let pid = created["projectId"].as_str().unwrap().to_owned();
        let _cp = first_text_json(&rpc_call(
            &srv,
            4,
            "createCheckpoint",
            json!({ "projectId": pid }),
        ));

        let presets_payload = first_text_json(&rpc_call(
            &srv,
            5,
            "listStylePresets",
            json!({ "projectId": pid }),
        ));
        let presets_arr = presets_payload["presets"].as_array().unwrap();
        assert!(
            presets_arr
                .iter()
                .any(|p| p["id"].as_str() == Some(saved_preset.id.as_str())),
            "saved user preset must appear in listStylePresets: {presets_payload}"
        );
        let applied_preset = rpc_call(
            &srv,
            6,
            "applyStylePreset",
            json!({ "projectId": pid, "presetId": saved_preset.id }),
        );
        assert_ne!(
            applied_preset["result"]["isError"], true,
            "applyStylePreset failed: {applied_preset}"
        );

        // 3. Real WAV -> `importMedia`, `getAudioReport` (file + project mix), `exportAudio`, `removeMedia` guard.
        let wav_path = dir.join("tone_and_silence.wav");
        write_test_wav_with_silence(&wav_path);

        let imported_audio = first_text_json(&rpc_call(
            &srv,
            7,
            "importMedia",
            json!({ "projectId": pid, "path": wav_path.to_string_lossy() }),
        ));
        assert_eq!(imported_audio["ok"], true);
        assert_eq!(imported_audio["kind"], "audio");
        let audio_asset_id = imported_audio["assetId"].as_str().unwrap().to_owned();

        // Direct file audio report
        let file_audio_report = first_text_json(&rpc_call(
            &srv,
            8,
            "getAudioReport",
            json!({ "path": wav_path.to_string_lossy() }),
        ));
        assert!(
            file_audio_report["integratedLufs"].as_f64().is_some(),
            "expected LUFS in file audio report: {file_audio_report}"
        );
        assert!(
            !file_audio_report["silences"].as_array().unwrap().is_empty(),
            "expected detected silence span in WAV: {file_audio_report}"
        );

        // Place a 3.0 s timeline clip on `pid` (still MP4 if FFmpeg is present, else a clip record)
        // so `addAudio` has a valid timeline span `[0.0..3.0]` to anchor onto.
        let ffmpeg_bin = settings_store::resolve_ffmpeg_executable()
            .or_else(settings_store::find_ffmpeg_binary);
        let clip_video_path = if let Some(ref ffmpeg) = ffmpeg_bin {
            let p = dir.join("base_clip.mp4");
            let mut cmd = std::process::Command::new(ffmpeg);
            settings_store::configure_hidden_command(&mut cmd);
            let st = cmd
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=0x1e293b:s=320x180:r=15:d=3",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ])
                .arg(&p)
                .status()
                .unwrap();
            assert!(st.success(), "FFmpeg failed creating base silent MP4");
            p
        } else {
            let p = dir.join("base_clip_stub.mp4");
            fs::write(&p, b"stub").unwrap();
            p
        };
        {
            let store = ProjectStore::new(&projects_dir);
            let mut d = store.get_project(&pid).unwrap();
            d.project.primary_asset_id = Some("a_base".into());
            d.assets.push(
                serde_json::from_value(json!({
                    "id": "a_base",
                    "kind": "video",
                    "label": "base_clip.mp4",
                    "originalPath": clip_video_path.to_string_lossy(),
                    "durationSec": 3.0,
                    "video": { "width": 320, "height": 180, "fps": 15.0 }
                }))
                .unwrap(),
            );
            d.timeline.clips.push(
                serde_json::from_value(json!({
                    "id": "c_base",
                    "assetId": "a_base",
                    "sourceStartSec": 0.0,
                    "sourceEndSec": 3.0,
                    "timelineStartSec": 0.0,
                    "timelineEndSec": 3.0,
                    "origin": "user"
                }))
                .unwrap(),
            );
            store.save_project(d).unwrap();
        }
        let _cp_after_clip = first_text_json(&rpc_call(
            &srv,
            80,
            "createCheckpoint",
            json!({ "projectId": pid }),
        ));

        // Place audio track on timeline so `removeMedia` refuses while referenced and project `getAudioReport`/`exportAudio` work.
        let added_track = first_text_json(&rpc_call(
            &srv,
            9,
            "addAudio",
            json!({
                "projectId": pid,
                "assetId": audio_asset_id,
                "startSec": 0.0,
                "endSec": 1.5
            }),
        ));
        let track_id = added_track["id"].as_str().unwrap().to_owned();

        let proj_audio_report = first_text_json(&rpc_call(
            &srv,
            10,
            "getAudioReport",
            json!({ "projectId": pid, "audioId": track_id }),
        ));
        assert!(proj_audio_report["truePeakDbtp"].as_f64().is_some());

        let exported_wav = dir.join("mix_export.wav");
        let export_audio_resp = rpc_call(
            &srv,
            11,
            "exportAudio",
            json!({
                "projectId": pid,
                "audioId": track_id,
                "outputPath": exported_wav.to_string_lossy()
            }),
        );
        assert_ne!(
            export_audio_resp["result"]["isError"], true,
            "exportAudio failed: {export_audio_resp}"
        );
        assert!(exported_wav.is_file() && fs::metadata(&exported_wav).unwrap().len() > 44);
        // Existing destination must be refused cleanly.
        let export_overwrite = rpc_call(
            &srv,
            111,
            "exportAudio",
            json!({
                "projectId": pid,
                "audioId": track_id,
                "outputPath": exported_wav.to_string_lossy()
            }),
        );
        assert_eq!(export_overwrite["result"]["isError"], true);

        // `removeMedia` must refuse while referenced by audio track.
        let remove_busy = rpc_call(
            &srv,
            12,
            "removeMedia",
            json!({ "projectId": pid, "assetId": audio_asset_id }),
        );
        assert_eq!(remove_busy["result"]["isError"], true);

        // Remove audio track, then `removeMedia` succeeds without deleting file on disk!
        let rm_track = rpc_call(
            &srv,
            13,
            "removeModifier",
            json!({ "projectId": pid, "kind": "audio", "id": track_id }),
        );
        assert_ne!(rm_track["result"]["isError"], true, "removeModifier(audio) failed: {rm_track}");
        let remove_ok = rpc_call(
            &srv,
            14,
            "removeMedia",
            json!({ "projectId": pid, "assetId": audio_asset_id }),
        );
        assert_ne!(remove_ok["result"]["isError"], true, "removeMedia failed: {remove_ok}");
        assert!(wav_path.is_file(), "removeMedia must NEVER delete media on disk");

        // 4. Cursor track (`no-sidecar` -> `setPointerTrack` -> `ok` with sampled points).
        let fake_video = dir.join("cursor_take.mp4");
        fs::write(&fake_video, b"not-decoded-for-cursor-only").unwrap();
        let store = ProjectStore::new(&projects_dir);
        let mut cursor_doc = openscreen_core::document::create_empty_document(
            "p_cursor_e2e",
            "Cursor E2E",
            "2026-12-26T00:00:00Z",
        );
        cursor_doc.project.primary_asset_id = Some("a_cur".into());
        cursor_doc.assets.push(
            serde_json::from_value(json!({
                "id": "a_cur",
                "kind": "video",
                "label": "cursor_take.mp4",
                "originalPath": fake_video.to_string_lossy(),
                "durationSec": 4.0,
                "video": { "width": 1280, "height": 720, "fps": 30.0 }
            }))
            .unwrap(),
        );
        cursor_doc.timeline.clips.push(
            serde_json::from_value(json!({
                "id": "c_cur",
                "assetId": "a_cur",
                "sourceStartSec": 0.0,
                "sourceEndSec": 4.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 4.0,
                "origin": "user"
            }))
            .unwrap(),
        );
        store.save_project(cursor_doc).unwrap();
        let _ = rpc_call(&srv, 15, "createCheckpoint", json!({ "projectId": "p_cursor_e2e" }));
        let no_sc = first_text_json(&rpc_call(
            &srv,
            16,
            "getCursorTrack",
            json!({ "projectId": "p_cursor_e2e" }),
        ));
        assert_eq!(no_sc["available"], false);
        assert_eq!(no_sc["reason"], "no-sidecar");

        let set_ptr = rpc_call(
            &srv,
            17,
            "setPointerTrack",
            json!({
                "projectId": "p_cursor_e2e",
                "recordingStartedAt": 1000.0,
                "events": [
                    { "type": "move", "x": 0.2, "y": 0.3, "at": 1500.0 },
                    { "type": "click", "x": 0.6, "y": 0.5, "at": 2500.0 }
                ]
            }),
        );
        assert_ne!(set_ptr["result"]["isError"], true, "setPointerTrack failed: {set_ptr}");
        let has_sc = first_text_json(&rpc_call(
            &srv,
            18,
            "getCursorTrack",
            json!({ "projectId": "p_cursor_e2e", "maxPoints": 8 }),
        ));
        assert_eq!(has_sc["available"], true);
        assert!(has_sc["points"].as_array().is_some_and(|s| !s.is_empty()));

        // 5. Real FFmpeg multimodal visual tools: image `importMedia` (still MP4), `getFrames`,
        //    `getContactSheet`, and `getBeforeAfter` with real pixel diff!
        if let Some(ffmpeg) = settings_store::resolve_ffmpeg_executable()
            .or_else(settings_store::find_ffmpeg_binary)
        {
            // Create a real PNG image and verify `importMedia` turns it into a silent `.still.mp4`.
            let png_path = dir.join("slide.png");
            let img = image::RgbImage::from_fn(160, 90, |x, y| {
                image::Rgb([(x as u8).wrapping_mul(2), (y as u8).wrapping_mul(2), 180])
            });
            img.save(&png_path).unwrap();
            let still_import = first_text_json(&rpc_call(
                &srv,
                19,
                "importMedia",
                json!({ "projectId": pid, "path": png_path.to_string_lossy(), "holdSec": 2.0 }),
            ));
            assert_eq!(still_import["ok"], true, "still import failed: {still_import}");
            assert_eq!(still_import["still"], true);
            assert_eq!(still_import["width"], 160);
            assert_eq!(still_import["height"], 90);

            // Generate a real synthetic 2.0 s MP4 video via FFmpeg.
            let mp4_path = dir.join("synthetic.mp4");
            let mut cmd = std::process::Command::new(&ffmpeg);
            settings_store::configure_hidden_command(&mut cmd);
            let st = cmd
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=320x180:rate=15:duration=2",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ])
                .arg(&mp4_path)
                .status()
                .unwrap();
            assert!(st.success(), "FFmpeg failed creating synthetic MP4");

            let vis_proj = first_text_json(&rpc_call(
                &srv,
                20,
                "createProject",
                json!({ "title": "Visual Perception E2E", "videoPath": mp4_path.to_string_lossy() }),
            ));
            let vis_pid = vis_proj["projectId"].as_str().unwrap().to_owned();
            let vis_cp = vis_proj["checkpointId"].as_str().unwrap().to_owned();

            // `getFrames` returns real base64 JPEG `image` content blocks.
            let frames_resp = rpc_call(
                &srv,
                21,
                "getFrames",
                json!({ "projectId": vis_pid, "count": 2, "maxWidth": 320 }),
            );
            assert_ne!(frames_resp["result"]["isError"], true, "getFrames failed: {frames_resp}");
            let content = frames_resp["result"]["content"].as_array().unwrap();
            let image_blocks: Vec<&Value> = content
                .iter()
                .filter(|b| b["type"].as_str() == Some("image"))
                .collect();
            assert_eq!(image_blocks.len(), 2, "expected 2 JPEG image blocks: {frames_resp}");
            assert_eq!(image_blocks[0]["mimeType"], "image/jpeg");
            assert!(
                image_blocks[0]["data"]
                    .as_str()
                    .unwrap()
                    .starts_with("/9j/"),
                "JPEG base64 must start with /9j/ (SOI 0xFF 0xD8 0xFF)"
            );

            // `getContactSheet` returns a single 2x2 JPEG contact sheet image block.
            let sheet_resp = rpc_call(
                &srv,
                22,
                "getContactSheet",
                json!({ "projectId": vis_pid, "count": 4, "columns": 2 }),
            );
            assert_ne!(
                sheet_resp["result"]["isError"], true,
                "getContactSheet failed: {sheet_resp}"
            );
            let sheet_imgs: Vec<&Value> = sheet_resp["result"]["content"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|b| b["type"].as_str() == Some("image"))
                .collect();
            assert_eq!(sheet_imgs.len(), 1);
            assert!(sheet_imgs[0]["data"].as_str().unwrap().starts_with("/9j/"));

            // Mutate document (add zoom) and run `getBeforeAfter` against the initial checkpoint!
            let z_resp = rpc_call(
                &srv,
                23,
                "addZooms",
                json!({
                    "projectId": vis_pid,
                    "zooms": [{ "startSec": 0.2, "endSec": 1.6, "depth": 2, "cx": 0.3, "cy": 0.3 }]
                }),
            );
            assert_ne!(z_resp["result"]["isError"], true, "addZooms failed: {z_resp}");

            let ba_resp = rpc_call(
                &srv,
                24,
                "getBeforeAfter",
                json!({ "projectId": vis_pid, "checkpointId": vis_cp, "atSec": [0.5, 1.2] }),
            );
            assert_ne!(ba_resp["result"]["isError"], true, "getBeforeAfter failed: {ba_resp}");
            let ba_blocks = ba_resp["result"]["content"].as_array().unwrap();
            let ba_img = ba_blocks
                .iter()
                .find(|b| b["type"].as_str() == Some("image"))
                .expect("expected before/after JPEG image block");
            assert!(ba_img["data"].as_str().unwrap().starts_with("/9j/"));
            let ba_meta: Value = serde_json::from_str(
                ba_blocks[1]["text"]
                    .as_str()
                    .expect("expected JSON metadata block in getBeforeAfter"),
            )
            .unwrap();
            assert_eq!(ba_meta["moments"].as_array().unwrap().len(), 2);
        }

        let _ = fs::remove_dir_all(&dir);
    }
}

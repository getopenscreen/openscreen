//! C ABI used only by the Swift shell. The mutable document and the typing
//! session stay on the UI thread. Export owns a separate document snapshot.
use anyhow::{ensure, Context, Result};
use openscreen_core::{
    ffi_abi::{OsDocument, OsOwnedStr, OsStatus, OsStatusCode},
    narration::{self, recording, Editor, Mode, Session, Sheet},
    narration_dsl::{NarrationEdit, NarrationMode},
};
use serde_json::{json, Value};
use std::ffi::c_char;

fn status(result: Result<()>) -> OsStatus {
    match result {
        Ok(()) => OsStatus::ok(),
        Err(e) => OsStatus::err(OsStatusCode::ValidationError, format!("{e:#}")),
    }
}

/// The sheet, with the voices added in earlier versions that can be deleted.
fn inspect(doc: &openscreen_core::document::AxcutDocument) -> Result<Value> {
    let mut view = narration::inspect(doc)?;
    let voices = |fr| recording::added_voices(doc, fr);
    view["addedVoices"] = json!({"en":voices(false),"fr":voices(true)});
    Ok(view)
}

/// Migrate the original version-2 recording envelope with the same converter
/// as the CLI. Resolve relative paths before probing the recording in Swift.
///
/// # Safety
/// The JSON buffer must be valid for len bytes. The UTF-8 stem is a
/// NUL-terminated string. On success free the owned result with os_str_free.
#[no_mangle]
pub unsafe extern "C" fn os_mac_migrate_v2(
    ptr: *const c_char,
    len: usize,
    stem: *const c_char,
    out: *mut OsOwnedStr,
) -> OsStatus {
    status((|| {
        let out = unsafe { out.as_mut() }.context("Missing output")?;
        ensure!(!ptr.is_null() && !stem.is_null(), "Missing project");
        let raw =
            std::str::from_utf8(unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) })?;
        let title = unsafe { std::ffi::CStr::from_ptr(stem) }.to_str()?;
        let id: String = title
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let doc = openscreen_core::document::migrate_v2_project_to_axcut_document(
            raw,
            &id,
            title,
            &openscreen_core::store::now_iso8601(),
        )?;
        *out = OsOwnedStr::from_string(serde_json::to_string(&doc)?);
        Ok(())
    })())
}

#[no_mangle]
pub extern "C" fn os_mac_cursor_create() -> *mut Editor {
    Box::into_raw(Box::default())
}

/// # Safety
/// The pointer must be null or a live cursor returned by os_mac_cursor_create.
#[no_mangle]
pub unsafe extern "C" fn os_mac_cursor_destroy(cursor: *mut Editor) {
    if !cursor.is_null() {
        drop(unsafe { Box::from_raw(cursor) });
    }
}

/// Grouped trim pills are a derived projection. Never persist a ruler
/// coordinate as the media timestamp of a duplicated occurrence.
fn ruler(doc: &mut openscreen_core::document::AxcutDocument, request: &Value) -> Result<Value> {
    use openscreen_core::timeline::{pills, SpanBounds};
    let mut scoped = doc.clone();
    if scoped
        .timeline
        .trim_ranges
        .iter()
        .any(|t| t.clip_id.is_none())
    {
        pills::prepare_clip_edit(&mut scoped);
    }
    let groups = pills::trim_pills(&scoped);
    let Some(index) = request["index"].as_u64() else {
        return Ok(Value::Array(
            groups
                .iter()
                .map(|g| {
                    json!({
                        "id":g.ids.first(),"startSec":g.start,"endSec":g.end
                    })
                })
                .collect(),
        ));
    };
    let group = groups
        .get(index as usize)
        .context("The trim no longer exists")?;
    let original = scoped
        .timeline
        .trim_ranges
        .iter()
        .find(|t| group.ids.contains(&t.id))
        .cloned()
        .context("Missing trim")?;
    scoped
        .timeline
        .trim_ranges
        .retain(|t| !group.ids.contains(&t.id));
    if request["remove"] != true {
        let start = request["startSec"].as_f64().context("Missing trim start")?;
        let end = request["endSec"].as_f64().context("Missing trim end")?;
        ensure!(start >= 0. && end > start, "Invalid trim interval");
        let span = openscreen_core::timeline::clamp_span_against_neighbours(
            SpanBounds { start, end },
            &groups
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index as usize)
                .map(|(_, g)| SpanBounds {
                    start: g.start,
                    end: g.end,
                })
                .collect::<Vec<_>>(),
            SpanBounds {
                start: group.start,
                end: group.end,
            },
        );
        let parts = pills::trim_fragments(&scoped.timeline.clips, &original, span);
        ensure!(!parts.is_empty(), "This cut lies outside the timeline");
        scoped.timeline.trim_ranges.extend(parts);
    }
    openscreen_core::document::validate_document(&scoped)?;
    *doc = scoped;
    Ok(Value::Null)
}

/// # Safety
/// Caller retains an immutable live document for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn os_mac_programme_time(doc: *const OsDocument, raw: f64) -> f64 {
    unsafe { doc.as_ref() }.map_or(raw, |d| {
        openscreen_core::audio_live::transport_times(d.doc(), raw).0
    })
}

/// The mix plan at the levels of the export. `settled` is false while a voice is measured:
/// ask again soon.
///
/// # Safety
/// Caller retains an immutable live document for the duration of this call. On success free
/// the result with os_str_free.
#[no_mangle]
pub unsafe extern "C" fn os_mac_live_mix(
    doc: *const OsDocument,
    at: f64,
    mute_recording: bool,
    out: *mut OsOwnedStr,
    settled: *mut bool,
) -> OsStatus {
    status((|| {
        let doc = unsafe { doc.as_ref() }.context("Missing document")?;
        let out = unsafe { out.as_mut() }.context("Missing output")?;
        let settled = unsafe { settled.as_mut() }.context("Missing output")?;
        ensure!(at.is_finite() && at >= 0., "Invalid time");
        let (plan, done) = openscreen_app::live_mix::live_mix(doc.doc(), at, mute_recording);
        *settled = done;
        *out = OsOwnedStr::from_string(serde_json::to_string(&plan)?);
        Ok(())
    })())
}

/// What the trims hide, so that a playhead parked in a cut shows the frame under it.
fn cut_segments(
    doc: &openscreen_core::document::AxcutDocument,
    kept: &[(openscreen_core::timeline::Interval, openscreen_core::document::AxcutClip)],
) -> Vec<(openscreen_core::timeline::Interval, openscreen_core::document::AxcutClip)> {
    use openscreen_core::timeline::Interval;
    const EPS: f64 = 1e-4;
    let mut kept: Vec<_> = kept.iter().map(|(span, _)| *span).collect();
    kept.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let mut cuts = Vec::new();
    for clip in &doc.timeline.clips {
        let has_file =
            |a: &openscreen_core::document::AxcutAsset| a.id == clip.asset_id && !a.original_path.is_empty();
        if !doc.assets.iter().any(has_file) {
            continue;
        }
        let mut add = |from: f64, to: f64| {
            if to > from + EPS {
                let mut cut = clip.clone();
                cut.source_start_sec += from - clip.timeline_start_sec;
                cut.source_end_sec = Some(cut.source_start_sec + to - from);
                cuts.push((Interval { start_sec: from, end_sec: to }, cut));
            }
        };
        let mut from = clip.timeline_start_sec;
        for span in &kept {
            if span.end_sec > from && span.start_sec < clip.timeline_end_sec {
                add(from, span.start_sec);
                from = span.end_sec;
            }
        }
        add(from, clip.timeline_end_sec);
    }
    cuts
}

/// Preview and export share the core's visible segments, camera layers and
/// caption cues. The Swift shell caches this projection until a document edit.
fn preview_plan(doc: &openscreen_core::document::AxcutDocument) -> Value {
    use openscreen_core::{captions, scene, timeline::segment_raw_span_sec};
    let mut segments: Vec<_> = scene::resolve_visible_clips(doc)
        .into_iter()
        .map(|clip| (segment_raw_span_sec(&clip, &doc.timeline.clips), clip))
        .collect();
    let cuts = cut_segments(doc, &segments);
    segments.extend(cuts);
    segments.sort_by(|a, b| a.0.start_sec.total_cmp(&b.0.start_sec));
    let clips: Vec<_> = segments
        .iter()
        .map(|(span, clip)| {
            let asset = doc.assets.iter().find(|a| a.id == clip.asset_id);
            let camera = asset.and_then(|a| scene::clip_camera(a, clip));
            // A typing burst may precede the local freeze-file render.
            let hold = clip
                .inserted_speech
                .as_ref()
                .filter(|m| m.provider == openscreen_app::narration_clips::PROVIDER)
                .and_then(|m| {
                    doc.assets
                        .iter()
                        .find(|a| a.id == m.parent_source_asset_id)
                        .map(|a| (m, a))
                });
            let source = hold.map(|(_, a)| a).or(asset);
            let path = source.map(|a| a.original_path.as_str());
            let last_frame = asset.and_then(|a| {
                scene::camera_preview_last_frame(a, clip, a.video.as_ref()?.fps)
            });
            json!({"startSec":span.start_sec,"endSec":span.end_sec,
            "sourceSec":clip.source_start_sec,"path":path,
            "cameraLastFrameSec":last_frame,
            "rotation":clip.rotation,"cropRegion":clip.crop_region,
            "sourceVideo": source.and_then(|a| a.video.as_ref()),
            "heldFrame":hold.map(|(m,_)|m.split_source_sec),
            "camera":camera.map(|c|c.path),"offset":camera.map_or(0.,|c|c.offset_ms as f64/1000.)})
        })
        .collect();
    let settings = captions::read_caption_settings(doc);
    let cues: Vec<_> = if settings.enabled {
        captions::raw_caption_cues(doc, &settings)
            .iter()
            .map(|cue| json!({"startSec":cue.start_sec,"endSec":cue.end_sec,"text":cue.text}))
            .collect()
    } else {
        vec![]
    };
    json!({"clips":clips,"cues":cues,"style":settings, "styleID":settings.active_style_id()})
}

fn step(
    doc: &mut openscreen_core::document::AxcutDocument,
    cursor: &mut Editor,
    input: Value,
) -> Result<Value> {
    if input["resolveLegacy"] == true {
        use openscreen_core::captions::{read_caption_settings, write_caption_settings};
        openscreen_app::media_probe::prepare_document(doc);
        // Earlier Mac builds used non-empty caption ranges as a visibility
        // toggle. Migrate once in memory so playback and export agree even
        // before the user visits Captions. An explicit setting wins.
        if !doc.timeline.caption_ranges.is_empty()
            && doc
                .legacy_editor
                .as_ref()
                .and_then(|l| l.get("captions").or_else(|| l.get("captionSettings")))
                .is_none()
        {
            let mut settings = read_caption_settings(doc);
            settings.enabled = true;
            write_caption_settings(doc, &settings);
            doc.timeline.caption_ranges.clear();
        }
        return Ok(Value::Null);
    }
    if input["preview"] == true {
        return Ok(preview_plan(doc));
    }
    if let Some(asset_id) = input["appendVideoAsset"].as_str() {
        let id = openscreen_core::timeline::append_video_asset(doc, asset_id)
            .context("This video is no longer in the media library")?;
        return Ok(json!({"clipId":id}));
    }
    if let Some(path) = input["importVideo"].as_str() {
        return openscreen_app::media_probe::import_recording(
            doc,
            std::path::Path::new(path),
            None,
        );
    }
    if input["waves"] == true {
        return Ok(serde_json::to_value(openscreen_app::clip_wave::all_waves(doc))?);
    }
    if let Some(request) = input.get("captions") {
        use openscreen_core::captions::{
            apply_named_caption_style, read_caption_settings, write_caption_settings,
        };
        let mut settings = read_caption_settings(doc);
        if let Some(enable) = request["enabled"].as_bool() {
            settings.enabled = enable;
        }
        if let Some(style) = request["style"].as_str() {
            apply_named_caption_style(&mut settings, style);
        }
        write_caption_settings(doc, &settings);
        // Earlier Mac builds stored a second, static copy of the words.
        doc.timeline.caption_ranges.clear();
        return Ok(Value::Null);
    }
    if let Some(ask) = input.get("levels") {
        use openscreen_core::level_lane::{answer, LevelAsk};
        return Ok(answer(doc, serde_json::from_value::<LevelAsk>(ask.clone())?)?);
    }
    if let Some(request) = input.get("ruler") {
        return ruler(doc, request);
    }
    if input["renderHolds"] == true {
        for clip in &doc.timeline.clips {
            if let Some(job) = openscreen_app::narration_clips::pending_hold(doc, &clip.id) {
                job.render()?;
            }
        }
        return Ok(json!({}));
    }
    if let Some(id) = input["transcribeClip"].as_str() {
        return openscreen_app::local_stt::transcribe_clip(
            &openscreen_app::settings_store::default_app_config_dir(),
            doc,
            id,
            input["language"].as_str(),
            input["prompt"].as_str(),
        );
    }
    if let Some(path) = input["transcribe"].as_str() {
        if openscreen_app::take_sounds::echo_cancellation_enabled(doc) {
            let _ = openscreen_app::aec_cache::ensure_aec_ready_for_doc(doc, || false);
        }
        return openscreen_app::local_stt::recognize(
            path,
            input["language"].as_str(),
            input["prompt"].as_str(),
            input["duration"].as_f64(),
        );
    }
    if input["voices"] == true {
        let dir = openscreen_app::settings_store::default_app_config_dir();
        return Ok(serde_json::to_value(openscreen_app::local_stt::voices(&dir, doc))?);
    }
    if let Some(found) = input.get("followVoice") {
        return Ok(json!([openscreen_core::stt::learn(doc, serde_json::from_value(found.clone())?)]));
    }
    if let Some(transcript) = input.get("applyRecognition") {
        openscreen_app::local_stt::apply_recognition(doc, serde_json::from_value(transcript.clone())?, None)?;
        return Ok(Value::Null);
    }
    if let Some(at) = input["unit"].as_u64() {
        let unit = Sheet::new(doc).unit(at as usize);
        return Ok(json!([unit.start, unit.end]));
    }
    if let Some(at) = input["jump"].as_u64() {
        return Ok(json!([Sheet::new(doc).jump(at as usize, input["back"] == true)]));
    }
    if let Some((start, end)) = serde_json::from_value::<Option<(usize, usize)>>(input["copied"].clone())? {
        return Ok(json!([Sheet::new(doc).copied(start..end)]));
    }
    if let Some(request) = input.get("takeTarget") {
        cursor.blur();
        if let Some((start, end)) = serde_json::from_value(request["selection"].clone())? {
            cursor.place(&Sheet::new(doc), start, false);
            cursor.caret = end;
            if request["mode"].as_str() == Some("insert") {
                cursor.switch(Mode::Insert);
            }
        }
        let at = request["at"].as_f64().context("Missing position")?;
        return Ok(serde_json::to_value(recording::target(doc, cursor, at))?);
    }
    if let Some(path) = input["hear"].as_str() {
        let heard = openscreen_app::local_stt::hear(
            &openscreen_app::settings_store::default_app_config_dir(),
            std::path::Path::new(path),
            doc.project.vocabulary.as_deref().unwrap_or_default(),
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        return Ok(serde_json::to_value(heard)?);
    }
    let Some(command) = input.get("edit") else {
        cursor.blur();
        return inspect(doc);
    };
    match command["op"].as_str() {
        Some("review") => return review(doc, command),
        Some("restoreOriginals") => narration::review::restore(doc)?,
        Some("recordVoice") => {
            let target = serde_json::from_value(command["target"].clone())?;
            let heard: Vec<_> = serde_json::from_value(command["heard"].clone())?;
            let seconds = command["seconds"].as_f64().context("Missing length")?;
            let path = command["path"].as_str().context("Missing recording")?;
            Session::new(doc, cursor, "en").record_voice(&target, seconds, &heard, path.as_ref())?;
        }
        Some("removeVoice") => {
            let id = command["id"].as_str().context("Missing voice")?.to_owned();
            let sheet = Sheet::new(doc);
            Session::new(doc, cursor, "en").apply(&sheet, narration::Action::RemoveVoice(id))?;
        }
        _ => return existing_narration_edit(doc, cursor, command, &input),
    }
    inspect(doc)
}

/// The review is stateless on this side: the shell keeps the choices and the
/// document they were made on, every rule stays in the shared plan.
fn review(doc: &mut openscreen_core::document::AxcutDocument, command: &Value) -> Result<Value> {
    use narration::review::{Choice, Plan};
    #[derive(serde::Deserialize)]
    struct Pick {
        start: usize,
        end: usize,
        voice: Option<Choice>,
        camera: Option<Choice>,
    }
    let read = |key: &str| Some(&command[key]).filter(|v| !v.is_null()).cloned();
    let choices = read("choices").map(serde_json::from_value).transpose()?;
    let mut plan = match read("previous") {
        Some(old) => Plan::new(&serde_json::from_value(old)?, choices)?,
        None => Plan::new(doc, choices)?,
    };
    if plan.source() != doc {
        plan.rebase(doc)?;
    }
    if let Some(strategy) = read("strategy") {
        let (voice, camera) = serde_json::from_value(strategy)?;
        plan.strategy(voice, camera)?;
    }
    let mut pick = read("pick").map(serde_json::from_value::<Pick>).transpose()?;
    if let Some(p) = &mut pick {
        let picked = plan.pick(p.start..p.end);
        (p.start, p.end) = (picked.start, picked.end);
        if p.voice.is_some() || p.camera.is_some() {
            plan.choose(p.start..p.end, p.voice, p.camera)?;
        }
    }
    if command["apply"] == true {
        *doc = plan.into_document();
        return inspect(doc);
    }
    let selection = pick.map(|p| {
        let (voice, camera) = plan.chosen(p.start..p.end);
        let (has_voice, has_camera) = plan.present(p.start..p.end);
        json!({"start":p.start,"end":p.end,"voice":voice,"camera":camera,"hasVoice":has_voice,"hasCamera":has_camera})
    });
    let marks: Vec<_> = plan
        .marks()
        .into_iter()
        .map(|(r, status)| json!({"start":r.start,"end":r.end,"status":status}))
        .collect();
    Ok(json!({"choices":plan.choices(),"marks":marks,"selection":selection,
        "summary":plan.summary(command["fr"] == true),"empty":plan.is_empty(),
        "needsGeneration":plan.needs_generation()}))
}

fn existing_narration_edit(doc: &mut openscreen_core::document::AxcutDocument, cursor: &mut Editor, command: &Value, input: &Value) -> Result<Value> {
    let command = serde_json::from_value::<NarrationEdit>(command.clone())?;
    let sheet = Sheet::new(doc);
    let mut s = Session::new(doc, cursor, "en");
    match &command {
        NarrationEdit::Write { target, .. }
        | NarrationEdit::Erase { target }
        | NarrationEdit::Cut { target } => {
            ensure!(
                target.start <= target.end && target.end <= sheet.text.len(),
                "Invalid transcript selection"
            );
            if !s.narration.focused
                || !input["continue"].as_bool().unwrap_or(false)
                || s.narration.selection() != (target.start..target.end)
            {
                s.narration.place(&sheet, target.start, false);
                s.narration.caret = target.end;
            }
            // The exact time, even inside a letter, as long as the caret stands there.
            s.timeline_sec = input["at"].as_f64().filter(|at| sheet.at_time(*at) == target.start)
                .unwrap_or_else(|| sheet.at(target.start));
            if let NarrationEdit::Write {
                mode,
                text,
                extend_if_needed,
                ..
            } = &command
            {
                let next = if *mode == NarrationMode::Insert {
                    Mode::Insert
                } else {
                    Mode::Overtype
                };
                if s.narration.mode != next {
                    s.narration.switch(next);
                }
                s.write_script(text)?;
                if *extend_if_needed && s.narration_shortage() > narration::EPS {
                    let current = Sheet::new(s.doc);
                    s.apply(&current, narration::Action::Extend)?;
                }
            } else {
                let back = !input["forward"].as_bool().unwrap_or(false);
                if matches!(&command, NarrationEdit::Cut { .. }) {
                    s.narration_erase(back, true)?;
                } else if input["word"].as_bool() == Some(true) && target.start == target.end {
                    let span = sheet.word_deletion(target.start, back);
                    if !span.is_empty() {
                        s.narration.anchor = span.start;
                        s.narration.caret = span.end;
                        s.erase_script(back)?;
                    }
                } else {
                    s.erase_script(back)?;
                }
            }
            let mut view = inspect(s.doc)?;
            view["caret"] = json!(s.narration.caret);
            view["positionSec"] = json!(s.timeline_sec);
            view["shortageSec"] = json!(s.narration_shortage());
            view["mode"] = json!(if s.narration.mode == Mode::Insert {
                "insert"
            } else {
                "overtype"
            });
            Ok(view)
        }
        _ => {
            s.narration.blur();
            narration::edit(s.doc, command)?;
            inspect(s.doc)
        }
    }
}

/// # Safety
/// Document, cursor, input bytes and result storage must remain valid and
/// exclusively borrowed for the call. On success free the result with os_str_free.
#[no_mangle]
pub unsafe extern "C" fn os_mac_narration_step(
    doc: *mut OsDocument,
    cursor: *mut Editor,
    ptr: *const c_char,
    len: usize,
    out: *mut OsOwnedStr,
) -> OsStatus {
    status((|| {
        let doc = unsafe { doc.as_mut() }.context("Missing document")?;
        let cursor = unsafe { cursor.as_mut() }.context("Missing editor")?;
        let out = unsafe { out.as_mut() }.context("Missing output")?;
        ensure!(!ptr.is_null(), "Missing request");
        let req =
            serde_json::from_slice(unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) })?;
        let view = step(doc.doc_mut(), cursor, req)?;
        *out = OsOwnedStr::from_string(serde_json::to_string(&view)?);
        Ok(())
    })())
}

#[cfg(feature = "compositor-bridge")]
mod export {
    use super::*;
    use crate::native_export::{export_project_native_cancellable, NativeExportRequest};
    use openscreen_compositor::export_control::ExportControl;
    use openscreen_core::export::{ExportConfig, ExportFormat, ExportQuality};
    use std::{
        ffi::c_void,
        sync::{atomic::AtomicBool, Arc},
    };

    #[no_mangle]
    pub extern "C" fn os_mac_export_create() -> *mut ExportControl {
        Box::into_raw(Box::default())
    }

    /// # Safety
    /// Pass a live export control returned by os_mac_export_create.
    #[no_mangle]
    pub unsafe extern "C" fn os_mac_export_cancel(control: *const ExportControl) {
        if let Some(ctrl) = unsafe { control.as_ref() } {
            ctrl.cancel();
        }
    }

    /// # Safety
    /// The control must be unused and previously created by os_mac_export_create.
    #[no_mangle]
    pub unsafe extern "C" fn os_mac_export_destroy(control: *mut ExportControl) {
        if !control.is_null() {
            drop(unsafe { Box::from_raw(control) });
        }
    }

    /// # Safety
    /// All pointers must remain valid until this synchronous call returns.
    /// The callback and context are never retained after this call.
    #[no_mangle]
    pub unsafe extern "C" fn os_mac_export_run(
        control: *const ExportControl,
        doc: *const OsDocument,
        cfg: *const c_char,
        len: usize,
        loop_gif: bool,
        context: *mut c_void,
        progress: extern "C" fn(*mut c_void, u64),
    ) -> OsStatus {
        status((|| {
            let ctrl = unsafe { control.as_ref() }.context("Missing export control")?;
            ctrl.check()?;
            let doc = unsafe { doc.as_ref() }.context("Missing document")?.doc();
            ensure!(!cfg.is_null(), "Missing export config");
            let cfg: ExportConfig = serde_json::from_slice(unsafe {
                std::slice::from_raw_parts(cfg.cast::<u8>(), len)
            })?;
            ensure!(
                (1.0..=120.).contains(&cfg.fps)
                    && (1..=8192).contains(&cfg.width)
                    && (1..=8192).contains(&cfg.height),
                "Invalid export dimensions or frame rate"
            );
            ensure!(
                !doc.assets
                    .iter()
                    .any(|a| std::path::Path::new(&a.original_path) == cfg.output_path),
                "Choose a destination other than the original media"
            );
            let result = export_project_native_cancellable(
                NativeExportRequest {
                    doc,
                    format: if cfg.format == ExportFormat::Gif {
                        "gif"
                    } else {
                        "mp4"
                    },
                    width: cfg.width,
                    height: cfg.height,
                    fps: cfg.fps.round() as u32,
                    quality_tier: match cfg.quality {
                        ExportQuality::Draft => "draft",
                        ExportQuality::Balanced => "balanced",
                        ExportQuality::High => "high",
                        ExportQuality::Master => "master",
                    },
                    gif_loop: loop_gif,
                    mute_recording: cfg.mute_recording,
                    out_path: &cfg.output_path,
                },
                Arc::new(AtomicBool::new(false)),
                ctrl.clone(),
                |frames| progress(context, frames),
            )?;
            ensure!(!result.cancelled, "Cancelled");
            ensure!(
                result.frames > 0 && result.output_bytes > 0,
                "Export contains no frames"
            );
            Ok(())
        })())
    }
}

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

/// The worker never writes to the editor. Its completed plan is consumed
/// on the UI thread after rechecking the target occurrences against the
/// current project, including changes made while rendering.
#[derive(Default)]
pub struct MacBatch {
    cancel: AtomicBool,
    completed: std::sync::Mutex<
        Option<(
            openscreen_core::document::AxcutDocument,
            openscreen_app::narration_media::Plan,
        )>,
    >,
}

#[no_mangle]
pub extern "C" fn os_mac_batch_create() -> *mut MacBatch {
    Box::into_raw(Box::default())
}

/// # Safety
/// Caller retains the live cancellation token.
#[no_mangle]
pub unsafe extern "C" fn os_mac_batch_cancel(control: *const MacBatch) {
    if let Some(ctrl) = unsafe { control.as_ref() } {
        ctrl.cancel.store(true, Ordering::Relaxed);
    }
}

/// # Safety
/// A live, now unused token from os_mac_batch_create, or null.
#[no_mangle]
pub unsafe extern "C" fn os_mac_batch_destroy(control: *mut MacBatch) {
    if !control.is_null() {
        drop(unsafe { Box::from_raw(control) });
    }
}

/// # Safety
/// UTF-8 input strings, when present, and result storage must remain valid
/// until return. A null movie path means inspect the local profile only.
#[no_mangle]
pub unsafe extern "C" fn os_mac_presenter(
    locale: *const c_char,
    movie: *const c_char,
    out: *mut OsOwnedStr,
) -> OsStatus {
    use openscreen_app::{avatar_store as avatar, settings_store as cfg};
    use std::{ffi::CStr, path::Path, process::Command};
    status((|| {
        let out = unsafe { out.as_mut() }.context("Missing presenter output")?;
        ensure!(!locale.is_null(), "Missing locale");
        let locale = unsafe { CStr::from_ptr(locale) }.to_str()?;
        let dir = cfg::default_app_config_dir();
        let prompt = avatar::avatar_capture_prompt(locale);
        let profile = if movie.is_null() {
            avatar::load_avatar_profile(&dir)
        } else {
            let path = Path::new(unsafe { CStr::from_ptr(movie) }.to_str()?);
            ensure!(path.is_file(), "No recorded reference");
            let parent = path.parent().context("Missing capture folder")?;
            let voice = parent.join("voice.wav");
            let video = parent.join("clip.mp4");
            let tool = cfg::find_ffmpeg_binary().context("Missing FFmpeg")?;
            let result = Command::new(tool)
                .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-n", "-i"])
                .arg(path)
                .args(["-vn", "-ac", "1", "-ar", "48000", "-acodec", "pcm_s16le"])
                .arg(&voice)
                .args([
                    "-an",
                    "-fps_mode",
                    "cfr",
                    "-r",
                    "30",
                    "-video_track_timescale",
                    "30000",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:v",
                    "h264_videotoolbox",
                    "-allow_sw",
                    "1",
                    "-b:v",
                    "5M",
                    "-movflags",
                    "+faststart",
                ])
                .arg(&video)
                .args([
                    "-ss",
                    "0.5",
                    "-frames:v",
                    "1",
                    "-c:v",
                    "png",
                    "-f",
                    "image2pipe",
                    "pipe:1",
                ])
                .output()?;
            ensure!(
                result.status.success()
                    && result.stdout.len() > 16
                    && voice.is_file()
                    && video.is_file(),
                "Capture failed: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            let wav = std::fs::read(&voice)?;
            ensure!(
                cfg::measure_wav_duration_sec(&wav).unwrap_or_default() > 2.0,
                "Recording too short"
            );
            ensure!(
                wav.as_chunks::<2>()
                    .0
                    .iter()
                    .skip(128)
                    .any(|p| i16::from_le_bytes(*p).unsigned_abs() > 260),
                "Microphone is silent"
            );
            avatar::save_avatar_capture_bundle(
                &dir,
                Some(&result.stdout),
                &voice,
                prompt.script,
                Some(&video),
            )?
        };
        let response = json!({"script":prompt.script,"instruction":prompt.instruction,"seconds":avatar::AVATAR_CAPTURE_TARGET_SEC,
            "ready":profile.has_video_sample() && profile.has_voice_sample()});
        *out = OsOwnedStr::from_string(response.to_string());
        Ok(())
    })())
}

/// Review and generation use the exact same plan, consent and stale-cache checks
/// as MCP. The secret passes separately from JSON, never through an edit or log.
///
/// # Safety
/// Caller retains the document, optional C strings and result storage for the
/// duration of the call. Free the result with os_str_free.
#[no_mangle]
pub unsafe extern "C" fn os_mac_narration_media(
    doc: *mut OsDocument,
    key: *const c_char,
    review: *const c_char,
    allow_paid: bool,
    fr: bool,
    control: *const MacBatch,
    context: *mut c_void,
    progress: extern "C" fn(*mut c_void, *const c_char),
    out: *mut OsOwnedStr,
) -> OsStatus {
    use openscreen_app::{mcp_runtime::narration_backend, settings_store as cfg};
    use openscreen_core::secrets::{InMemorySecretStore, SecretStore, SecretString};
    use std::{ffi::CStr, sync::Arc};
    status((|| {
        let doc = unsafe { doc.as_mut() }.context("Missing document")?;
        let out = unsafe { out.as_mut() }.context("Missing result storage")?;
        let vault = Arc::new(InMemorySecretStore::new());
        if !key.is_null() {
            let key = unsafe { CStr::from_ptr(key) }.to_str()?.trim();
            if !key.is_empty() {
                vault.set_secret(
                    &cfg::tts_secret_account("fal"),
                    &SecretString::new(key.to_owned()),
                )?;
            }
        }
        let backend = narration_backend(cfg::default_app_config_dir(), Some(vault));
        let result = if review.is_null() {
            backend.review_narration_localized(doc.doc(), fr)?
        } else {
            let review_id = unsafe { CStr::from_ptr(review) }.to_str()?;
            let batch = unsafe { control.as_ref() }.context("Missing cancel token")?;
            use openscreen_app::narration_generate::Update;
            let (id, plan) = backend.render_narration_plan_with_progress(
                doc.doc(),
                allow_paid,
                Some(review_id),
                &batch.cancel,
                |event| {
                    let description = match event {
                        Update::Cancel => if fr { "Annulation…" } else { "Cancelling…" }.to_owned(),
                        Update::Task(task, current, total) => {
                            format!("{} · {current}/{total}", task.stage().label(fr))
                        }
                        Update::Remote(status) => format!("fal.ai · {status:?}"),
                    };
                    if let Ok(msg) = std::ffi::CString::new(description) {
                        progress(context, msg.as_ptr());
                    }
                },
            )?;
            *batch
                .completed
                .lock()
                .map_err(|_| anyhow::anyhow!("Cannot save media plan"))? =
                Some((doc.doc().clone(), plan));
            json!({"reviewId":id})
        };
        *out = OsOwnedStr::from_string(serde_json::to_string(&result)?);
        Ok(())
    })())
}

/// # Safety
/// Keep the batch alive and the current document exclusively borrowed.
/// On success the caller frees the result using os_str_free.
#[no_mangle]
pub unsafe extern "C" fn os_mac_narration_apply(
    control: *const MacBatch,
    current: *mut OsDocument,
    out: *mut OsOwnedStr,
) -> OsStatus {
    status((|| {
        let batch = unsafe { control.as_ref() }.context("Missing batch")?;
        let current = unsafe { current.as_mut() }
            .context("Missing document")?
            .doc_mut();
        let out = unsafe { out.as_mut() }.context("Missing result storage")?;
        ensure!(
            !batch.cancel.load(Ordering::Relaxed),
            "Generation cancelled"
        );
        let (before, mut plan) = batch
            .completed
            .lock()
            .map_err(|_| anyhow::anyhow!("Cannot access media plan"))?
            .take()
            .context("No completed media")?;
        let skipped = plan.retain_current(&before, current);
        let applied = !plan.empty();
        if applied {
            *current = openscreen_app::narration_media::apply(current.clone(), &plan)?;
        }
        *out = OsOwnedStr::from_string(json!({"applied":applied,"skipped":skipped}).to_string());
        Ok(())
    })())
}

/// Mask dimensions matching `openscreen_compositor::segmentation::MODEL_WIDTH/HEIGHT`.
pub const SEGMENTATION_MASK_WIDTH: u32 = 256;
pub const SEGMENTATION_MASK_HEIGHT: u32 = 144;

/// Bilinearly downsample an interleaved BGRA8 frame (`width` x `height`, `bytes_per_row` stride)
/// into a `256x144` interleaved RGB8 buffer matching `openscreen_compositor::segmentation::Segmenter`.
#[cfg(any(feature = "compositor-bridge", test))]
pub(crate) fn bgra_to_model_rgb(
    bgra: &[u8],
    width: u32,
    height: u32,
    bytes_per_row: usize,
    dst_rgb: &mut [u8],
) -> Result<()> {
    bgra_to_rgb_sized(
        bgra,
        width,
        height,
        bytes_per_row,
        SEGMENTATION_MASK_WIDTH as usize,
        SEGMENTATION_MASK_HEIGHT as usize,
        dst_rgb,
    )
}

#[cfg(any(feature = "compositor-bridge", test))]
pub(crate) fn bgra_to_rgb_sized(
    bgra: &[u8],
    width: u32,
    height: u32,
    bytes_per_row: usize,
    dst_w: usize,
    dst_h: usize,
    dst_rgb: &mut [u8],
) -> Result<()> {
    let src_w = width as usize;
    let src_h = height as usize;
    ensure!(src_w > 0 && src_h > 0, "Invalid webcam frame dimensions");
    ensure!(dst_w > 0 && dst_h > 0, "Invalid model RGB dimensions");
    let min_row = src_w
        .checked_mul(4)
        .context("Webcam frame row stride overflow")?;
    ensure!(bytes_per_row >= min_row, "Webcam bytes_per_row too small");
    let required_bytes = src_h
        .checked_sub(1)
        .and_then(|rows| rows.checked_mul(bytes_per_row))
        .and_then(|prefix| prefix.checked_add(min_row))
        .context("Webcam BGRA buffer size overflow")?;
    ensure!(bgra.len() >= required_bytes, "Webcam BGRA buffer truncated");
    ensure!(
        dst_rgb.len() == dst_w * dst_h * 3,
        "Destination RGB scratch size mismatch"
    );

    let mut x0s = vec![0usize; dst_w];
    let mut x1s = vec![0usize; dst_w];
    let mut wxs = vec![0u32; dst_w];
    let max_x = (src_w - 1) as f32;
    for dx in 0..dst_w {
        let sx = (((dx as f32 + 0.5) * src_w as f32 / dst_w as f32) - 0.5).clamp(0.0, max_x);
        let x0 = sx.floor() as usize;
        let x1 = (x0 + 1).min(src_w - 1);
        let wx = ((sx - x0 as f32) * 256.0).round() as u32;
        x0s[dx] = x0 * 4;
        x1s[dx] = x1 * 4;
        wxs[dx] = wx;
    }

    let max_y = (src_h - 1) as f32;
    for dy in 0..dst_h {
        let sy = (((dy as f32 + 0.5) * src_h as f32 / dst_h as f32) - 0.5).clamp(0.0, max_y);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let wy = ((sy - y0 as f32) * 256.0).round() as u32;
        let inv_wy = 256 - wy;
        let row0 = &bgra[y0 * bytes_per_row..y0 * bytes_per_row + min_row];
        let row1 = &bgra[y1 * bytes_per_row..y1 * bytes_per_row + min_row];
        let dst_row = &mut dst_rgb[dy * dst_w * 3..(dy + 1) * dst_w * 3];

        for dx in 0..dst_w {
            let o0 = x0s[dx];
            let o1 = x1s[dx];
            let wx = wxs[dx];
            let inv_wx = 256 - wx;

            let w00 = inv_wx * inv_wy;
            let w10 = wx * inv_wy;
            let w01 = inv_wx * wy;
            let w11 = wx * wy;

            // BGRA8 memory order [B, G, R, A] -> model NHWC RGB8 [R, G, B].
            let r = (row0[o0 + 2] as u32 * w00
                + row0[o1 + 2] as u32 * w10
                + row1[o0 + 2] as u32 * w01
                + row1[o1 + 2] as u32 * w11
                + 32_768)
                >> 16;
            let g = (row0[o0 + 1] as u32 * w00
                + row0[o1 + 1] as u32 * w10
                + row1[o0 + 1] as u32 * w01
                + row1[o1 + 1] as u32 * w11
                + 32_768)
                >> 16;
            let b = (row0[o0] as u32 * w00
                + row0[o1] as u32 * w10
                + row1[o0] as u32 * w01
                + row1[o1] as u32 * w11
                + 32_768)
                >> 16;

            let out_i = dx * 3;
            dst_row[out_i] = r as u8;
            dst_row[out_i + 1] = g as u8;
            dst_row[out_i + 2] = b as u8;
        }
    }
    Ok(())
}

#[cfg(feature = "compositor-bridge")]
struct MacSegmenterState {
    segmenter: openscreen_compositor::segmentation::Segmenter,
    rgb_scratch: Vec<u8>,
}

/// Thread-safe, stateful ONNX selfie segmenter backing macOS live preview
/// with the exact same `openscreen_compositor::segmentation::Segmenter` used by export.
pub struct MacSegmenter {
    #[cfg(feature = "compositor-bridge")]
    inner: std::sync::Mutex<MacSegmenterState>,
    #[cfg(not(feature = "compositor-bridge"))]
    _private: (),
}

#[no_mangle]
pub extern "C" fn os_mac_segmenter_mask_width() -> u32 {
    SEGMENTATION_MASK_WIDTH
}

#[no_mangle]
pub extern "C" fn os_mac_segmenter_mask_height() -> u32 {
    SEGMENTATION_MASK_HEIGHT
}

/// Create a cached ONNX selfie segmenter. Pass null for `model_path` or `runtime_path`
/// to auto-resolve the bundled MediaPipe model and `libonnxruntime.dylib`.
///
/// # Safety
/// Optional C strings must be valid NUL-terminated UTF-8 strings if non-null.
/// `out` must point to writable storage for the returned pointer; destroy it with
/// `os_mac_segmenter_destroy`.
#[no_mangle]
pub unsafe extern "C" fn os_mac_segmenter_create(
    model_path: *const c_char,
    runtime_path: *const c_char,
    out: *mut *mut MacSegmenter,
) -> OsStatus {
    status((|| {
        let out_slot = unsafe { out.as_mut() }.context("Missing segmenter output pointer")?;
        *out_slot = std::ptr::null_mut();

        #[cfg(feature = "compositor-bridge")]
        {
            use std::ffi::CStr;
            use std::path::{Path, PathBuf};

            const _: () = assert!(
                SEGMENTATION_MASK_WIDTH == openscreen_compositor::segmentation::MODEL_WIDTH
                    && SEGMENTATION_MASK_HEIGHT
                        == openscreen_compositor::segmentation::MODEL_HEIGHT
            );

            let explicit_runtime = if runtime_path.is_null() {
                None
            } else {
                let s = unsafe { CStr::from_ptr(runtime_path) }.to_str()?.trim();
                (!s.is_empty()).then(|| PathBuf::from(s))
            };
            if let Some(ref rt) = explicit_runtime {
                if rt.is_file()
                    && std::env::var_os("ORT_DYLIB_PATH").is_none_or(|v| !Path::new(&v).is_file())
                {
                    std::env::set_var("ORT_DYLIB_PATH", rt);
                }
            }
            let _ = openscreen_app::scene_assets::ensure_onnx_runtime_env();

            let model = if model_path.is_null() {
                openscreen_app::scene_assets::resolve_selfie_segmentation_model()
                    .context("Selfie segmentation ONNX model not found")?
            } else {
                let s = unsafe { CStr::from_ptr(model_path) }.to_str()?.trim();
                if s.is_empty() {
                    openscreen_app::scene_assets::resolve_selfie_segmentation_model()
                        .context("Selfie segmentation ONNX model not found")?
                } else {
                    PathBuf::from(s)
                }
            };

            let segmenter = openscreen_compositor::segmentation::Segmenter::load(&model)?;
            let rgb_scratch = vec![
                0u8;
                (segmenter.input_width() * segmenter.input_height() * 3) as usize
            ];
            *out_slot = Box::into_raw(Box::new(MacSegmenter {
                inner: std::sync::Mutex::new(MacSegmenterState {
                    segmenter,
                    rgb_scratch,
                }),
            }));
            Ok(())
        }

        #[cfg(not(feature = "compositor-bridge"))]
        {
            let _ = (model_path, runtime_path);
            anyhow::bail!("ONNX segmentation requires the compositor-bridge feature")
        }
    })())
}

/// # Safety
/// Pass a pointer returned by `os_mac_segmenter_create`, or null.
#[no_mangle]
pub unsafe extern "C" fn os_mac_segmenter_destroy(seg: *mut MacSegmenter) {
    if !seg.is_null() {
        drop(unsafe { Box::from_raw(seg) });
    }
}

/// Run ONNX selfie segmentation on a BGRA8 webcam frame, writing the `256x144` R8 mask
/// (`0` = background, `255` = subject) into `out_mask`.
///
/// # Safety
/// `seg` must be a live handle from `os_mac_segmenter_create`.
/// `bgra` must be readable for at least `(height - 1) * bytes_per_row + width * 4` bytes.
/// `out_mask` must be writable for `out_mask_len` bytes (>= `256 * 144`).
#[no_mangle]
pub unsafe extern "C" fn os_mac_segmenter_segment_bgra(
    seg: *const MacSegmenter,
    bgra: *const u8,
    width: u32,
    height: u32,
    bytes_per_row: usize,
    out_mask: *mut u8,
    out_mask_len: usize,
) -> OsStatus {
    status((|| {
        let seg = unsafe { seg.as_ref() }.context("Missing segmenter handle")?;
        ensure!(!bgra.is_null(), "Missing BGRA frame pointer");
        ensure!(!out_mask.is_null(), "Missing output mask pointer");
        let expected_mask = (SEGMENTATION_MASK_WIDTH * SEGMENTATION_MASK_HEIGHT) as usize;
        ensure!(
            out_mask_len >= expected_mask,
            "Output mask buffer too small ({out_mask_len} < {expected_mask})"
        );
        ensure!(width > 0 && height > 0, "Invalid webcam frame dimensions");
        let min_row = (width as usize)
            .checked_mul(4)
            .context("Webcam row stride overflow")?;
        ensure!(bytes_per_row >= min_row, "Webcam bytes_per_row too small");
        let buf_len = (height as usize)
            .checked_sub(1)
            .and_then(|rows| rows.checked_mul(bytes_per_row))
            .and_then(|prefix| prefix.checked_add(min_row))
            .context("Webcam BGRA buffer size overflow")?;

        let bgra_slice = unsafe { std::slice::from_raw_parts(bgra, buf_len) };
        let mask_out = unsafe { std::slice::from_raw_parts_mut(out_mask, expected_mask) };

        #[cfg(feature = "compositor-bridge")]
        {
            let mut state = seg
                .inner
                .lock()
                .map_err(|_| anyhow::anyhow!("Segmenter mutex poisoned"))?;
            let MacSegmenterState {
                segmenter,
                rgb_scratch,
            } = &mut *state;
            let mw = segmenter.input_width() as usize;
            let mh = segmenter.input_height() as usize;
            bgra_to_rgb_sized(bgra_slice, width, height, bytes_per_row, mw, mh, rgb_scratch)?;
            let mask = segmenter.run(rgb_scratch)?;
            ensure!(
                mask.len() == mw * mh,
                "Unexpected mask length {} (expected {})",
                mask.len(),
                mw * mh
            );
            let out_w = SEGMENTATION_MASK_WIDTH as usize;
            let out_h = SEGMENTATION_MASK_HEIGHT as usize;
            if mw == out_w && mh == out_h {
                mask_out.copy_from_slice(mask);
            } else {
                // Bilinear resample model matte (e.g. 320x192) -> 256x144 Swift ABI mask buffer.
                let max_x = (mw - 1) as f32;
                let max_y = (mh - 1) as f32;
                for dy in 0..out_h {
                    let sy = (((dy as f32 + 0.5) * mh as f32 / out_h as f32) - 0.5)
                        .clamp(0.0, max_y);
                    let y0 = sy.floor() as usize;
                    let y1 = (y0 + 1).min(mh - 1);
                    let ty = sy - y0 as f32;
                    for dx in 0..out_w {
                        let sx = (((dx as f32 + 0.5) * mw as f32 / out_w as f32) - 0.5)
                            .clamp(0.0, max_x);
                        let x0 = sx.floor() as usize;
                        let x1 = (x0 + 1).min(mw - 1);
                        let tx = sx - x0 as f32;
                        let m00 = mask[y0 * mw + x0] as f32;
                        let m10 = mask[y0 * mw + x1] as f32;
                        let m01 = mask[y1 * mw + x0] as f32;
                        let m11 = mask[y1 * mw + x1] as f32;
                        let m0 = m00 + (m10 - m00) * tx;
                        let m1 = m01 + (m11 - m01) * tx;
                        mask_out[dy * out_w + dx] = (m0 + (m1 - m0) * ty).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
            Ok(())
        }

        #[cfg(not(feature = "compositor-bridge"))]
        {
            let _ = (seg, bgra_slice, mask_out);
            anyhow::bail!("ONNX segmentation requires the compositor-bridge feature")
        }
    })())
}

/// # Safety
/// Caller retains a live `OsDocument` and writable output slots for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn os_mac_compute_export_dimensions(
    doc: *const OsDocument,
    quality: *const c_char,
    aspect_ratio_override: *const c_char,
    out_width: *mut u32,
    out_height: *mut u32,
) -> OsStatus {
    status((|| {
        let doc = unsafe { doc.as_ref() }.context("Missing document")?.doc();
        let out_w = unsafe { out_width.as_mut() }.context("Missing out_width")?;
        let out_h = unsafe { out_height.as_mut() }.context("Missing out_height")?;
        let quality_str = if quality.is_null() {
            "1080p"
        } else {
            unsafe { std::ffi::CStr::from_ptr(quality) }.to_str()?
        };
        let ar_override = if aspect_ratio_override.is_null() {
            None
        } else {
            let s = unsafe { std::ffi::CStr::from_ptr(aspect_ratio_override) }
                .to_str()?
                .trim();
            (!s.is_empty()).then_some(s)
        };
        let (w, h) =
            openscreen_core::scene::compute_export_dimensions(doc, quality_str, ar_override);
        *out_w = w;
        *out_h = h;
        Ok(())
    })())
}

/// Projected screen footage quad returned by `os_mac_preview_compose` in normalized `[0..1]`
/// canvas coordinates (`TL, TR, BR, BL`) so transient interactive gizmos stay aligned even under
/// 3D zoom tilt (`left`, `right`, `orbit`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct OsMacFootageQuad {
    pub valid: bool,
    pub projective: bool,
    pub corners: [f32; 8],
}

#[cfg(feature = "compositor-bridge")]
mod preview_support {
    use std::path::Path;

    use anyhow::Result;
    use openscreen_compositor::{
        compositor_macos::Compositor, config::Cfg, cursor::CursorTrack, ffi::AVColorSpace,
        scene::Scene,
    };
    use openscreen_core::{
        document::{AxcutClip, AxcutDocument},
        scene::{build_scene_description, SceneOutput},
        timeline::NativePosition,
    };

    pub(crate) fn resolve_cursor_sidecar_path(screen_file: &str) -> Option<String> {
        let p = Path::new(screen_file);
        let mut candidates = vec![
            Path::new(&format!("{screen_file}.cursor.json")).to_path_buf(),
            p.with_extension("cursor.json"),
        ];
        if let (Some(parent), Some(stem)) = (p.parent(), p.file_stem().and_then(|s| s.to_str())) {
            candidates.push(parent.join(format!("{stem}.cursor.json")));
        }
        candidates
            .into_iter()
            .find(|cand| cand.is_file())
            .map(|cand| cand.to_string_lossy().into_owned())
    }

    #[derive(Default)]
    pub(crate) struct PreviewCursorState {
        loaded_screen: Option<String>,
        raw_cursor: Option<CursorTrack>,
        active_key: Option<(String, bool, Vec<u32>, u32)>,
    }

    impl PreviewCursorState {
        pub(crate) fn has_cursor(&self) -> bool {
            self.raw_cursor.is_some()
        }

        pub(crate) fn sync_for_clip(
            &mut self,
            comp: &Compositor,
            screen_file: &str,
            full_scene: Option<&Scene>,
            clip_index: usize,
            clip_turned: bool,
        ) {
            let screen_changed = self.loaded_screen.as_deref() != Some(screen_file);
            if screen_changed {
                self.raw_cursor = resolve_cursor_sidecar_path(screen_file)
                    .and_then(|path| CursorTrack::load(&path, 0.0, 24.0 * 3600.0).ok());
                self.loaded_screen = Some(screen_file.to_owned());
                self.active_key = None;
            }
            let smoothing = full_scene.map(|s| s.cursor.smoothing).unwrap_or(0.0);
            let breaks: Vec<f32> = full_scene
                .and_then(|s| s.cursor_breaks(clip_index))
                .map(|b| b.active_set().to_vec())
                .unwrap_or_default();
            let breaks_bits: Vec<u32> = breaks.iter().map(|b| b.to_bits()).collect();
            let want_key = (
                screen_file.to_owned(),
                clip_turned,
                breaks_bits,
                smoothing.to_bits(),
            );
            if self.active_key.as_ref() != Some(&want_key) {
                if let Some(ref raw) = self.raw_cursor {
                    let oriented = if clip_turned {
                        raw.turned()
                    } else {
                        raw.clone()
                    };
                    let track = oriented.smoothed_with_breaks(smoothing, &breaks);
                    comp.set_cursor(track);
                } else {
                    comp.clear_cursor();
                }
                self.active_key = Some(want_key);
            }
        }
    }

    pub(crate) fn build_preview_scene_and_cfg(
        doc: &AxcutDocument,
        width: u32,
        height: u32,
        fps: f64,
    ) -> Result<(Scene, Cfg, u32)> {
        let mut scene_desc = build_scene_description(
            doc,
            SceneOutput {
                width,
                height,
                fps: Some(fps.max(1.0)),
            },
        );
        openscreen_app::scene_assets::resolve_scene_assets_for_document(doc, &mut scene_desc);
        let json = serde_json::to_string(&scene_desc)?;
        let scene = Scene::from_json(&json)?;
        let mut cfg = Cfg::c8();
        cfg.cursor = scene.cursor.show;
        cfg.bg_blur = scene.effects.blur;
        let full_mblur_n = if scene.effects.motion_blur > 0.01 {
            8
        } else {
            1
        };
        cfg.mblur_n = full_mblur_n;
        Ok((scene, cfg, full_mblur_n))
    }

    pub(crate) fn scene_clip_window_from_position(
        pos: Option<&NativePosition>,
        fallback_clip: &AxcutClip,
    ) -> (usize, f64, f64) {
        if let Some(p) = pos {
            let s0 = p.clip.source_start_sec;
            let s1 = p
                .clip
                .source_end_sec
                .unwrap_or(s0 + (p.clip.timeline_end_sec - p.clip.timeline_start_sec).max(0.1));
            return (p.clip_index, s0, s1);
        }
        let s0 = fallback_clip.source_start_sec;
        let s1 = fallback_clip.source_end_sec.unwrap_or(
            s0 + (fallback_clip.timeline_end_sec - fallback_clip.timeline_start_sec).max(0.1),
        );
        (0, s0, s1)
    }

    pub(crate) fn map_colorspace(code: u32) -> AVColorSpace::Type {
        match code {
            1 => AVColorSpace::AVCOL_SPC_SMPTE170M,
            2 => AVColorSpace::AVCOL_SPC_BT2020_NCL,
            _ => AVColorSpace::AVCOL_SPC_BT709,
        }
    }
}

/// Zero-copy macOS live preview session backed directly by `compositor_macos::Compositor`
/// sharing Swift's `MTLDevice` + `MTLCommandQueue` (`Gpu::from_existing`) so Preview == Export
/// by construction with zero CPU copies and zero `waitUntilCompleted`.
pub struct MacPreview {
    #[cfg(feature = "compositor-bridge")]
    compositor: Option<openscreen_compositor::compositor_macos::Compositor>,
    #[cfg(feature = "compositor-bridge")]
    width: u32,
    #[cfg(feature = "compositor-bridge")]
    height: u32,
    #[cfg(feature = "compositor-bridge")]
    fps: f64,
    #[cfg(feature = "compositor-bridge")]
    cfg: openscreen_compositor::config::Cfg,
    #[cfg(feature = "compositor-bridge")]
    full_mblur_n: u32,
    #[cfg(feature = "compositor-bridge")]
    scrubbing: bool,
    #[cfg(feature = "compositor-bridge")]
    last_doc: Option<openscreen_core::document::AxcutDocument>,
    #[cfg(feature = "compositor-bridge")]
    full_scene: Option<openscreen_compositor::scene::Scene>,
    #[cfg(feature = "compositor-bridge")]
    synced_clip_idx: Option<usize>,
    #[cfg(feature = "compositor-bridge")]
    synced_clip_turned: bool,
    #[cfg(feature = "compositor-bridge")]
    cursor_state: preview_support::PreviewCursorState,
    #[cfg(feature = "compositor-bridge")]
    screen_frame: *mut openscreen_compositor::ffi::AVFrame,
    #[cfg(feature = "compositor-bridge")]
    webcam_frame: *mut openscreen_compositor::ffi::AVFrame,
    #[cfg(not(feature = "compositor-bridge"))]
    _private: (),
}

impl Drop for MacPreview {
    fn drop(&mut self) {
        #[cfg(feature = "compositor-bridge")]
        {
            if let Some(comp) = self.compositor.as_ref() {
                comp.set_segmentation_mask_ready_callback(None);
                comp.disable_segmentation();
            }
            unsafe {
                if !self.screen_frame.is_null() {
                    (*self.screen_frame).data[3] = std::ptr::null_mut();
                    (*self.screen_frame).format = -1;
                    openscreen_compositor::ffi::av_frame_free(&mut self.screen_frame);
                }
                if !self.webcam_frame.is_null() {
                    (*self.webcam_frame).data[3] = std::ptr::null_mut();
                    (*self.webcam_frame).format = -1;
                    openscreen_compositor::ffi::av_frame_free(&mut self.webcam_frame);
                }
            }
        }
    }
}

#[cfg(feature = "compositor-bridge")]
impl MacPreview {
    fn rebuild_scene_from_last_doc(&mut self) -> Result<()> {
        let Some(ref doc) = self.last_doc else {
            return Ok(());
        };
        let Some(comp) = self.compositor.as_ref() else {
            anyhow::bail!("MacPreview compositor missing");
        };
        let (scene, cfg, full_mblur_n) =
            preview_support::build_preview_scene_and_cfg(doc, self.width, self.height, self.fps)?;
        let lp = openscreen_compositor::frame_geometry::live_params_from_scene(&scene);
        comp.set_live_params(lp);
        self.cfg = cfg;
        self.full_mblur_n = full_mblur_n;
        self.full_scene = Some(scene);
        self.synced_clip_idx = None;
        self.synced_clip_turned = false;
        Ok(())
    }
}

/// Create a zero-copy macOS SSOT preview compositor bound to Swift's existing `MTLDevice` and
/// `MTLCommandQueue` via `Gpu::from_existing`.
///
/// # Safety
/// `mtl_device_ptr` must be a valid `id<MTLDevice>`, `mtl_queue_ptr` a valid `id<MTLCommandQueue>`
/// from that device, and `out_handle` writable storage. Destroy with `os_mac_preview_destroy`.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_create(
    mtl_device_ptr: *mut c_void,
    mtl_queue_ptr: *mut c_void,
    width: u32,
    height: u32,
    out_handle: *mut *mut MacPreview,
) -> OsStatus {
    status((|| {
        let out_slot = unsafe { out_handle.as_mut() }.context("Missing preview output pointer")?;
        *out_slot = std::ptr::null_mut();

        #[cfg(feature = "compositor-bridge")]
        {
            use openscreen_compositor::{
                compositor_macos::Compositor,
                config::Cfg,
                d3d::Gpu,
                ffi::{av_frame_alloc, av_frame_free},
            };

            let _ = openscreen_app::scene_assets::ensure_onnx_runtime_env();
            let gpu = unsafe { Gpu::from_existing(mtl_device_ptr, mtl_queue_ptr)? };
            let (norm_w, norm_h) = Compositor::normalize_render_size(width.max(2), height.max(2));
            let compositor = Compositor::new_sized(&gpu, norm_w, norm_h)?;
            compositor.set_shader_fx_blocking(false);

            let screen_frame = unsafe { av_frame_alloc() };
            let webcam_frame = unsafe { av_frame_alloc() };
            if screen_frame.is_null() || webcam_frame.is_null() {
                unsafe {
                    let mut sf = screen_frame;
                    let mut wf = webcam_frame;
                    if !sf.is_null() {
                        av_frame_free(&mut sf);
                    }
                    if !wf.is_null() {
                        av_frame_free(&mut wf);
                    }
                }
                anyhow::bail!("av_frame_alloc failed for MacPreview");
            }

            *out_slot = Box::into_raw(Box::new(MacPreview {
                compositor: Some(compositor),
                width: norm_w,
                height: norm_h,
                fps: 60.0,
                cfg: Cfg::c8(),
                full_mblur_n: 1,
                scrubbing: false,
                last_doc: None,
                full_scene: None,
                synced_clip_idx: None,
                synced_clip_turned: false,
                cursor_state: preview_support::PreviewCursorState::default(),
                screen_frame,
                webcam_frame,
            }));
            Ok(())
        }

        #[cfg(not(feature = "compositor-bridge"))]
        {
            let _ = (mtl_device_ptr, mtl_queue_ptr, width, height);
            anyhow::bail!("macOS SSOT live preview requires the compositor-bridge feature")
        }
    })())
}

/// Destroy a `MacPreview` created by `os_mac_preview_create`. Null is a safe no-op.
///
/// # Safety
/// `handle` must be null or a live, no-longer-used handle returned by `os_mac_preview_create`.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_destroy(handle: *mut MacPreview) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// Resize the compositor's Metal render targets in-place (reusing compiled MSL pipelines).
///
/// # Safety
/// `handle` must be a live handle returned by `os_mac_preview_create`.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_resize(
    handle: *mut MacPreview,
    width: u32,
    height: u32,
) -> OsStatus {
    status((|| {
        let preview = unsafe { handle.as_mut() }.context("Missing preview handle")?;
        #[cfg(feature = "compositor-bridge")]
        {
            use openscreen_compositor::compositor_macos::Compositor;
            let (norm_w, norm_h) = Compositor::normalize_render_size(width.max(2), height.max(2));
            if norm_w == preview.width && norm_h == preview.height {
                return Ok(());
            }
            let comp = preview
                .compositor
                .take()
                .context("MacPreview compositor missing during resize")?;
            let resized = comp.resized(norm_w, norm_h)?;
            preview.compositor = Some(resized);
            preview.width = norm_w;
            preview.height = norm_h;
            preview.rebuild_scene_from_last_doc()?;
            Ok(())
        }
        #[cfg(not(feature = "compositor-bridge"))]
        {
            let _ = (preview, width, height);
            anyhow::bail!("macOS SSOT live preview requires the compositor-bridge feature")
        }
    })())
}

/// Sync the latest `AxcutDocument` into the SSOT `compositor_macos::Compositor` using the exact
/// same `build_scene_description` + `resolve_scene_assets_for_document` + `Scene::from_json` +
/// `live_params_from_scene` path used by Export.
///
/// # Safety
/// `handle` and `doc` must be valid live pointers for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_sync_document(
    handle: *mut MacPreview,
    doc: *const OsDocument,
    fps: f64,
) -> OsStatus {
    status((|| {
        let preview = unsafe { handle.as_mut() }.context("Missing preview handle")?;
        let doc = unsafe { doc.as_ref() }.context("Missing document")?.doc();
        #[cfg(feature = "compositor-bridge")]
        {
            preview.fps = if fps.is_finite() && fps >= 1.0 {
                fps
            } else {
                60.0
            };
            preview.last_doc = Some(doc.clone());
            preview.rebuild_scene_from_last_doc()?;
            Ok(())
        }
        #[cfg(not(feature = "compositor-bridge"))]
        {
            let _ = (preview, doc, fps);
            anyhow::bail!("macOS SSOT live preview requires the compositor-bridge feature")
        }
    })())
}

/// Toggle scrub mode (disables multi-tap motion blur and throttles ONNX segmentation to 10 Hz
/// while scrubbing, then triggers an immediate refine on settle).
///
/// # Safety
/// `handle` must be null or a live `MacPreview` pointer.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_set_scrubbing(handle: *mut MacPreview, scrubbing: bool) {
    #[cfg(feature = "compositor-bridge")]
    if let Some(preview) = unsafe { handle.as_mut() } {
        preview.scrubbing = scrubbing;
        if let Some(comp) = preview.compositor.as_ref() {
            comp.set_segmentation_scrubbing(scrubbing);
        }
    }
    #[cfg(not(feature = "compositor-bridge"))]
    let _ = (handle, scrubbing);
}

/// Switch shader-FX compilation and ONNX webcam segmentation between live async mode (`false`)
/// and deterministic synchronous mode (`true`, used by CI `Preview == Export` pixel-parity tests).
///
/// # Safety
/// `handle` must be null or a live `MacPreview` pointer.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_set_deterministic(
    handle: *mut MacPreview,
    deterministic: bool,
) {
    #[cfg(feature = "compositor-bridge")]
    if let Some(preview) = unsafe { handle.as_ref() } {
        if let Some(comp) = preview.compositor.as_ref() {
            comp.set_shader_fx_blocking(deterministic);
            comp.set_segmentation_deterministic(deterministic);
        }
    }
    #[cfg(not(feature = "compositor-bridge"))]
    let _ = (handle, deterministic);
}

/// Register (or clear when `callback` is null) a wakeup callback fired from the background ONNX
/// segmentation worker when a fresh webcam mask lands so paused preview recomposes immediately.
///
/// # Safety
/// `handle` must be null or a live `MacPreview`. When `callback` is non-null, `context` must
/// remain valid until cleared with a null callback or until `os_mac_preview_destroy` returns.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_set_mask_ready_callback(
    handle: *mut MacPreview,
    context: *mut c_void,
    callback: Option<extern "C" fn(*mut c_void)>,
) {
    #[cfg(feature = "compositor-bridge")]
    if let Some(preview) = unsafe { handle.as_ref() } {
        if let Some(comp) = preview.compositor.as_ref() {
            if let Some(cb) = callback {
                #[derive(Clone, Copy)]
                struct SendCtx(*mut c_void);
                unsafe impl Send for SendCtx {}
                unsafe impl Sync for SendCtx {}

                let ctx = SendCtx(context);
                comp.set_segmentation_mask_ready_callback(Some(std::sync::Arc::new(move || {
                    let c = ctx;
                    cb(c.0);
                })));
            } else {
                comp.set_segmentation_mask_ready_callback(None);
            }
        }
    }
    #[cfg(not(feature = "compositor-bridge"))]
    let _ = (handle, context, callback);
}

/// Poll edge-triggered asynchronous Off-Menu shader compilation completion; returns `true`
/// when a newly compiled shader pipeline just landed and requires recomposing a paused frame.
/// (ONNX webcam segmentation wakes preview directly via `os_mac_preview_set_mask_ready_callback`.)
///
/// # Safety
/// `handle` must be null or a live `MacPreview`.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_poll_async_updates(handle: *mut MacPreview) -> bool {
    #[cfg(feature = "compositor-bridge")]
    if let Some(preview) = unsafe { handle.as_ref() } {
        if let Some(comp) = preview.compositor.as_ref() {
            return comp.shader_fx_landed();
        }
    }
    #[cfg(not(feature = "compositor-bridge"))]
    let _ = handle;
    false
}

/// Compose one live preview frame directly inside `compositor_macos::Compositor` from zero-copy
/// VideoToolbox NV12 (`420v`/`420f`/`P010`) `CVPixelBufferRef`s, updating `self.rt` on the shared
/// `MTLCommandQueue` with zero CPU copies and zero `waitUntilCompleted`.
///
/// # Safety
/// `handle` must be live. Non-null `CVPixelBufferRef` pointers must remain retained by the caller
/// until this call returns. `out_quad` may be null.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_compose(
    handle: *mut MacPreview,
    screen_pixel_buffer: *mut c_void,
    screen_width: u32,
    screen_height: u32,
    screen_colorspace: u32,
    webcam_pixel_buffer: *mut c_void,
    webcam_width: u32,
    webcam_height: u32,
    webcam_colorspace: u32,
    timeline_sec: f64,
    source_sec_override: f64,
    anim_sec_override: f64,
    out_quad: *mut OsMacFootageQuad,
) -> OsStatus {
    status((|| {
        let preview = unsafe { handle.as_mut() }.context("Missing preview handle")?;
        if let Some(q) = unsafe { out_quad.as_mut() } {
            *q = OsMacFootageQuad::default();
        }

        #[cfg(feature = "compositor-bridge")]
        {
            use openscreen_compositor::ffi::{AVFrame, AVPixelFormat};
            use openscreen_core::{
                audio_live::project_doc_raw_to_programme_sec, scene::resolve_visible_clips,
                timeline::resolve_native_position,
            };

            let comp = preview
                .compositor
                .as_ref()
                .context("MacPreview compositor missing")?;
            let _ = comp.shader_fx_landed();

            let mut resolved_source_sec =
                if source_sec_override.is_finite() && source_sec_override >= 0.0 {
                    source_sec_override
                } else {
                    timeline_sec.max(0.0)
                };
            let mut programme_sec = if anim_sec_override.is_finite() && anim_sec_override >= 0.0 {
                anim_sec_override
            } else {
                timeline_sec.max(0.0)
            };

            if let Some(ref doc) = preview.last_doc {
                let visible = resolve_visible_clips(doc);
                let pos = resolve_native_position(timeline_sec, &visible, &doc.timeline.clips);
                if let Some(clip) = pos
                    .as_ref()
                    .map(|p| &p.clip)
                    .or_else(|| doc.timeline.clips.first())
                {
                    let (clip_idx, win_s0, win_s1) =
                        preview_support::scene_clip_window_from_position(pos.as_ref(), clip);
                    if preview.synced_clip_idx != Some(clip_idx) {
                        if let Some(full) = preview.full_scene.as_ref() {
                            let clip_scene = full.for_clip_window(clip_idx, win_s0, win_s1);
                            preview.synced_clip_turned = clip_scene.screen_turned();
                            comp.set_scene(Some(clip_scene));
                            preview.synced_clip_idx = Some(clip_idx);
                        }
                    }
                    if let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) {
                        let screen_file = openscreen_app::scene_assets::resolve_scene_asset_path(
                            &asset.original_path,
                        );
                        preview.cursor_state.sync_for_clip(
                            comp,
                            &screen_file,
                            preview.full_scene.as_ref(),
                            clip_idx,
                            preview.synced_clip_turned,
                        );
                    }
                }
                if !(source_sec_override.is_finite() && source_sec_override >= 0.0) {
                    if let Some(ref p) = pos {
                        resolved_source_sec = p.source_time_sec;
                    }
                }
                if !(anim_sec_override.is_finite() && anim_sec_override >= 0.0) {
                    programme_sec = project_doc_raw_to_programme_sec(doc, timeline_sec);
                }
            }

            comp.set_timeline_time(Some(resolved_source_sec as f32));
            if preview.cursor_state.has_cursor() {
                comp.set_cursor_time(Some(resolved_source_sec as f32));
            } else {
                comp.set_cursor_time(None);
            }
            comp.set_programme_time(Some(programme_sec as f32));
            comp.set_has_webcam(!webcam_pixel_buffer.is_null());

            let mut eff_cfg = preview.cfg.clone();
            eff_cfg.mblur_n = if preview.scrubbing {
                1
            } else {
                preview.full_mblur_n
            };

            let sf_ptr: *const AVFrame = if screen_pixel_buffer.is_null() {
                std::ptr::null()
            } else {
                unsafe {
                    (*preview.screen_frame).format = AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX as i32;
                    (*preview.screen_frame).data[3] = screen_pixel_buffer.cast::<u8>();
                    (*preview.screen_frame).width = screen_width as i32;
                    (*preview.screen_frame).height = screen_height as i32;
                    (*preview.screen_frame).colorspace =
                        preview_support::map_colorspace(screen_colorspace);
                }
                preview.screen_frame.cast_const()
            };

            let wf_ptr: *const AVFrame = if webcam_pixel_buffer.is_null() {
                std::ptr::null()
            } else {
                unsafe {
                    (*preview.webcam_frame).format = AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX as i32;
                    (*preview.webcam_frame).data[3] = webcam_pixel_buffer.cast::<u8>();
                    (*preview.webcam_frame).width = webcam_width as i32;
                    (*preview.webcam_frame).height = webcam_height as i32;
                    (*preview.webcam_frame).colorspace =
                        preview_support::map_colorspace(webcam_colorspace);
                }
                preview.webcam_frame.cast_const()
            };

            let frame_idx = (programme_sec * preview.fps.max(1.0)).round().max(0.0) as f32;
            let compose_res = unsafe { comp.compose_frame(sf_ptr, wf_ptr, frame_idx, &eff_cfg) };
            // Never retain borrowed Swift CVPixelBuffer pointers past the synchronous call.
            unsafe {
                (*preview.screen_frame).data[3] = std::ptr::null_mut();
                (*preview.webcam_frame).data[3] = std::ptr::null_mut();
            }
            comp.flush_texture_cache();
            compose_res?;

            if let (Some(q), Some(fq)) = (unsafe { out_quad.as_mut() }, comp.footage_quad()) {
                q.valid = true;
                q.projective = fq.projective;
                q.corners = [
                    fq.corners[0][0],
                    fq.corners[0][1],
                    fq.corners[1][0],
                    fq.corners[1][1],
                    fq.corners[2][0],
                    fq.corners[2][1],
                    fq.corners[3][0],
                    fq.corners[3][1],
                ];
            }
            Ok(())
        }

        #[cfg(not(feature = "compositor-bridge"))]
        {
            let _ = (
                preview,
                screen_pixel_buffer,
                screen_width,
                screen_height,
                screen_colorspace,
                webcam_pixel_buffer,
                webcam_width,
                webcam_height,
                webcam_colorspace,
                timeline_sec,
                source_sec_override,
                anim_sec_override,
            );
            anyhow::bail!("macOS SSOT live preview requires the compositor-bridge feature")
        }
    })())
}

/// Returns a `+1` retained `id<MTLTexture>` pointer (`RGBA8Unorm`, `StorageMode::Private`) to the
/// composited render target from `Compositor::rt_texture_ptr()` for zero-copy VRAM->VRAM
/// `CAMetalLayer` presentation on the shared `MTLCommandQueue`.
///
/// # Safety
/// `handle` must be null or a live `MacPreview`. When non-null, the caller owns the `+1` retain
/// count (adopt with `Unmanaged<MTLTexture>.fromOpaque(ptr).takeRetainedValue()` in Swift).
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_rt_texture_ptr(handle: *const MacPreview) -> *mut c_void {
    #[cfg(feature = "compositor-bridge")]
    if let Some(preview) = unsafe { handle.as_ref() } {
        if let Some(comp) = preview.compositor.as_ref() {
            return comp.rt_texture_ptr();
        }
    }
    #[cfg(not(feature = "compositor-bridge"))]
    let _ = handle;
    std::ptr::null_mut()
}

/// Query the normalized even `(width, height)` of the preview compositor's Metal render target.
///
/// # Safety
/// `handle` may be null; non-null output pointers must be writable.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_render_size(
    handle: *const MacPreview,
    out_width: *mut u32,
    out_height: *mut u32,
) {
    #[cfg(feature = "compositor-bridge")]
    let (w, h) = unsafe { handle.as_ref() }
        .and_then(|p| p.compositor.as_ref().map(|c| c.render_size()))
        .unwrap_or((0, 0));
    #[cfg(not(feature = "compositor-bridge"))]
    let (w, h) = {
        let _ = handle;
        (0, 0)
    };
    if let Some(slot) = unsafe { out_width.as_mut() } {
        *slot = w;
    }
    if let Some(slot) = unsafe { out_height.as_mut() } {
        *slot = h;
    }
}

/// Test-only RGBA8 CPU readback strictly for CI `Preview == Export` pixel-parity verification.
/// Never called on the live preview path. Free the returned buffer with `os_mac_preview_free_bytes`.
///
/// # Safety
/// `handle` and all output pointers must be valid for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_readback_rgba(
    handle: *const MacPreview,
    out_width: *mut u32,
    out_height: *mut u32,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> OsStatus {
    status((|| {
        let preview = unsafe { handle.as_ref() }.context("Missing preview handle")?;
        let out_w = unsafe { out_width.as_mut() }.context("Missing out_width")?;
        let out_h = unsafe { out_height.as_mut() }.context("Missing out_height")?;
        let ptr_slot = unsafe { out_ptr.as_mut() }.context("Missing out_ptr")?;
        let len_slot = unsafe { out_len.as_mut() }.context("Missing out_len")?;
        *out_w = 0;
        *out_h = 0;
        *ptr_slot = std::ptr::null_mut();
        *len_slot = 0;

        #[cfg(feature = "compositor-bridge")]
        {
            let comp = preview
                .compositor
                .as_ref()
                .context("MacPreview compositor missing")?;
            let (w, h, rgba) = unsafe { comp.readback_direct()? };
            let boxed: Box<[u8]> = rgba.into_boxed_slice();
            let len = boxed.len();
            let raw = Box::into_raw(boxed).cast::<u8>();
            *out_w = w;
            *out_h = h;
            *ptr_slot = raw;
            *len_slot = len;
            Ok(())
        }
        #[cfg(not(feature = "compositor-bridge"))]
        {
            let _ = preview;
            anyhow::bail!("macOS SSOT live preview requires the compositor-bridge feature")
        }
    })())
}

/// Free a byte buffer returned by `os_mac_preview_readback_rgba`.
///
/// # Safety
/// `(ptr, len)` must be an exact pair returned by `os_mac_preview_readback_rgba`, or null/0.
#[no_mangle]
pub unsafe extern "C" fn os_mac_preview_free_bytes(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::*;

    #[test]
    fn a_playhead_in_a_cut_previews_the_frame_under_it() {
        let mut doc = fixture();
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "t".into(),
            asset_id: "a".into(),
            clip_id: Some("clip0".into()),
            start_sec: 2.,
            end_sec: 5.,
            reason: String::new(),
            origin: RegionOrigin::User,
        });
        let plan = preview_plan(&doc);
        let spans: Vec<_> = plan["clips"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| ["startSec", "endSec", "sourceSec"].map(|k| c[k].as_f64().unwrap()))
            .collect();
        assert_eq!(spans, [[0., 2., 0.], [2., 5., 2.], [5., 10., 5.], [10., 20., 0.]]);
    }

    fn fixture() -> AxcutDocument {
        let mut doc = create_empty_document("mac", "Editing", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a".into(),
            kind: AssetKind::Video,
            label: "A".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.project.primary_asset_id = Some("a".into());
        for i in 0..2 {
            doc.timeline.clips.push(AxcutClip {
                id: format!("clip{i}"),
                asset_id: "a".into(),
                source_start_sec: 0.,
                source_end_sec: Some(10.),
                timeline_start_sec: i as f64 * 10.,
                timeline_end_sec: (i + 1) as f64 * 10.,
                word_refs: vec![],
                origin: RegionOrigin::System,
                reason: "test".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
        }
        doc
    }

    #[test]
    fn mac_preview_projects_crop_and_turn_per_occurrence() {
        let mut doc = fixture();
        doc.assets[0].video = Some(AxcutAssetVideo {
            width: 640,
            height: 360,
            codec: "h264".into(),
            fps: 24.,
        });
        let crop = AxcutClipCropRegion {
            x: 0.1,
            y: 0.2,
            width: 0.5,
            height: 0.3,
        };
        doc.timeline.clips[1].crop_region = Some(crop);
        doc.timeline.clips[1].rotation = Some(180);
        let plan = preview_plan(&doc);
        let clips = plan["clips"].as_array().unwrap();
        assert_eq!(clips.len(), 2);
        assert!(clips[0]["cropRegion"].is_null());
        assert!(clips[0]["rotation"].is_null());
        assert_eq!(clips[1]["cropRegion"], json!(crop));
        assert_eq!(clips[1]["rotation"], 180);
        assert_eq!(clips[1]["sourceVideo"]["width"], 640);
    }

    #[test]
    fn mac_legacy_caption_toggle_migrates_to_the_shared_export_settings() {
        use openscreen_core::captions::{read_caption_settings, write_caption_settings};
        let mut doc = fixture();
        let mut cursor = Editor::default();
        let range = AxcutRange {
            start_sec: 0.1,
            end_sec: 2.,
            reason: "archived text".into(),
        };
        doc.timeline.caption_ranges.push(range.clone());
        step(&mut doc, &mut cursor, json!({"resolveLegacy":true})).unwrap();
        assert!(read_caption_settings(&doc).enabled);
        assert!(doc.timeline.caption_ranges.is_empty());
        assert_eq!(preview_plan(&doc)["style"]["enabled"], true);
        let mut disabled = read_caption_settings(&doc);
        disabled.enabled = false;
        write_caption_settings(&mut doc, &disabled);
        doc.timeline.caption_ranges.push(range);
        step(&mut doc, &mut cursor, json!({"resolveLegacy":true})).unwrap();
        assert!(!read_caption_settings(&doc).enabled);
        assert_eq!(preview_plan(&doc)["style"]["enabled"], false);
    }

    #[test]
    fn mac_trim_on_duplicate_moves_across_join_and_is_restored_as_one_pill() {
        let mut doc = fixture();
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "trim1".into(),
            asset_id: "a".into(),
            clip_id: Some("clip1".into()),
            start_sec: 1.,
            end_sec: 2.,
            reason: "cut".into(),
            origin: RegionOrigin::User,
        });
        let pills = ruler(&mut doc, &json!({})).unwrap();
        assert_eq!(pills[0]["startSec"], json!(11.0));
        ruler(&mut doc, &json!({"index":0,"startSec":9.0,"endSec":12.0})).unwrap();
        assert_eq!(doc.timeline.trim_ranges.len(), 2);
        let pills = ruler(&mut doc, &json!({})).unwrap();
        assert_eq!(pills.as_array().unwrap().len(), 1);
        assert_eq!(pills[0]["startSec"], json!(9.0));
        assert_eq!(pills[0]["endSec"], json!(12.0));
        ruler(&mut doc, &json!({"index":0,"remove":true})).unwrap();
        assert!(doc.timeline.trim_ranges.is_empty());
    }

    #[test]
    fn mac_failed_edit_is_non_destructive_and_an_insertion_extends_the_same_clip() {
        let mut doc = fixture();
        let initial = doc.clone();
        let mut cursor = Editor::default();
        let write = |mode: &str, pos: usize, text: &str| json!({"edit":{"op":"write","mode":mode,"target":{"start":pos,"end":pos},"text":text},"continue":true});
        assert!(step(&mut doc, &mut cursor, write("insert", 100000, "outside")).is_err());
        assert_eq!(doc, initial);
        let first = step(&mut doc, &mut cursor, write("insert", 1, "é")).unwrap();
        // One insertion makes one clip, then typing goes on inside it.
        assert_eq!(first["mode"], json!("overtype"));
        let end = first["caret"].as_u64().unwrap() as usize;
        let next = step(&mut doc, &mut cursor, write("overtype", end, "cole")).unwrap();
        assert!(next["text"].as_str().unwrap().contains("école"));
        assert_eq!(
            doc.timeline
                .clips
                .iter()
                .filter(|c| c.inserted_speech.is_some())
                .count(),
            1
        );
        assert!(doc.timeline.clips.last().unwrap().timeline_end_sec > 20.);
    }

    #[test]
    fn mac_records_a_voice_where_the_text_says_and_deletes_an_old_one() {
        let mut doc = fixture();
        let initial_clips = doc.timeline.clips.len();
        let mut cursor = Editor::default();
        let target = step(&mut doc, &mut cursor, json!({"takeTarget":{"at":0.0,"selection":[0,0]}})).unwrap();
        assert_eq!(target["place"], "Over", "{target}");
        assert!(target["limit"].as_f64().unwrap() > 0.06, "{target}");
        let insert_target = step(
            &mut doc,
            &mut cursor,
            json!({"takeTarget":{"at":0.0,"selection":[0,0],"mode":"insert"}}),
        )
        .unwrap();
        assert_eq!(insert_target["place"], "Insert", "{insert_target}");
        let edit = json!({"op":"recordVoice","target":target,"seconds":0.5,"path":"take.wav",
            "heard":[{"text":"voice","start":0.1,"end":0.4}]});
        let view = step(&mut doc, &mut cursor, json!({"edit":edit})).unwrap();
        assert_eq!(doc.timeline.clips.len(), initial_clips);
        assert!(view["text"].as_str().unwrap().contains("voice"), "{view}");
        assert_eq!(view["addedVoices"]["en"], json!([]));
        doc.audio_tracks.push(serde_json::from_value(json!({"id":"old","assetId":doc.assets[0].id,
            "kind":"voiceover","startMs":0.0,"endMs":500.0})).unwrap());
        let view = step(&mut doc, &mut cursor, json!({})).unwrap();
        assert_eq!(view["addedVoices"]["fr"][0][0], "old");
        let view = step(&mut doc, &mut cursor, json!({"edit":{"op":"removeVoice","id":"old"}})).unwrap();
        assert_eq!(view["addedVoices"]["fr"], json!([]));
    }

    #[test]
    fn mac_selects_crosses_and_copies_like_the_shared_sheet() {
        let mut doc = fixture();
        let sheet = Sheet::new(&doc);
        let ask = |doc: &mut _, input| step(doc, &mut Editor::default(), input).unwrap();
        for at in 0..=sheet.text.len() {
            let unit = sheet.unit(at);
            assert_eq!(ask(&mut doc, json!({"unit":at})), json!([unit.start, unit.end]));
            for back in [false, true] {
                assert_eq!(ask(&mut doc, json!({"jump":at,"back":back})), json!([sheet.jump(at, back)]));
            }
        }
        assert_eq!(ask(&mut doc, json!({"copied":[0, sheet.text.len()]})), json!([sheet.copied(0..sheet.text.len())]));
        ask(&mut doc, json!({"followVoice":{"spans":{"a.mp4":[[0.5, 1.5]]},"words":{}}}));
        assert_eq!(doc.voice_spans["a.mp4"], [(0.5, 1.5)]);
    }

    #[test]
    fn mac_segmenter_bgra_to_model_rgb_converts_and_downscales_with_stride() {
        assert_eq!(os_mac_segmenter_mask_width(), 256);
        assert_eq!(os_mac_segmenter_mask_height(), 144);

        // 4x2 BGRA image with padded stride (32 bytes/row instead of 16):
        // Left half pure red (BGRA = 0,0,255,255), right half pure blue (BGRA = 255,0,0,255).
        let stride = 32usize;
        let mut bgra = vec![0xAAu8; stride * 2];
        for y in 0..2 {
            let row = &mut bgra[y * stride..y * stride + 16];
            for x in 0..4 {
                let (b, g, r) = if x < 2 {
                    (10u8, 20u8, 240u8)
                } else {
                    (230u8, 40u8, 15u8)
                };
                row[x * 4] = b;
                row[x * 4 + 1] = g;
                row[x * 4 + 2] = r;
                row[x * 4 + 3] = 255;
            }
        }
        let mut rgb = vec![0u8; (SEGMENTATION_MASK_WIDTH * SEGMENTATION_MASK_HEIGHT * 3) as usize];
        bgra_to_model_rgb(&bgra, 4, 2, stride, &mut rgb).expect("downscale BGRA -> RGB");

        // Left edge pixel should be near (R=240, G=20, B=10)
        assert_eq!((rgb[0], rgb[1], rgb[2]), (240, 20, 10));
        // Right edge pixel of first row should be near (R=15, G=40, B=230)
        let right_i = (SEGMENTATION_MASK_WIDTH as usize - 1) * 3;
        assert_eq!(
            (rgb[right_i], rgb[right_i + 1], rgb[right_i + 2]),
            (15, 40, 230)
        );

        // Reject invalid dimensions / truncated buffer / undersized stride
        assert!(bgra_to_model_rgb(&bgra, 0, 2, stride, &mut rgb).is_err());
        assert!(bgra_to_model_rgb(&bgra, 4, 2, 8, &mut rgb).is_err());
        assert!(bgra_to_model_rgb(&bgra[..16], 4, 2, stride, &mut rgb).is_err());
    }

    #[test]
    fn mac_segmenter_c_abi_handles_invalid_inputs_and_missing_model_safely() {
        unsafe {
            // Destroying null is a safe no-op.
            os_mac_segmenter_destroy(std::ptr::null_mut());

            // Missing model path returns an error status rather than panicking.
            let missing = std::ffi::CString::new("/definitely/missing/selfie.onnx").unwrap();
            let mut handle: *mut MacSegmenter = std::ptr::null_mut();
            let st = os_mac_segmenter_create(missing.as_ptr(), std::ptr::null(), &mut handle);
            assert_ne!(st.code, OsStatusCode::Ok);
            assert!(handle.is_null());
            openscreen_core::ffi_abi::os_str_free(st.message);

            // Segmenting with null handle returns an error status.
            let mut mask = vec![0u8; (SEGMENTATION_MASK_WIDTH * SEGMENTATION_MASK_HEIGHT) as usize];
            let pixel = [0u8; 4];
            let st2 = os_mac_segmenter_segment_bgra(
                std::ptr::null(),
                pixel.as_ptr(),
                1,
                1,
                4,
                mask.as_mut_ptr(),
                mask.len(),
            );
            assert_ne!(st2.code, OsStatusCode::Ok);
            openscreen_core::ffi_abi::os_str_free(st2.message);
        }
    }

    #[cfg(feature = "compositor-bridge")]
    #[test]
    fn mac_segmenter_runs_real_onnx_inference_when_runtime_available() {
        let Some(rt) = openscreen_app::scene_assets::ensure_onnx_runtime_env() else {
            eprintln!("skipping mac_segmenter ONNX test: runtime library not found");
            return;
        };
        let Some(model) = openscreen_app::scene_assets::resolve_selfie_segmentation_model() else {
            eprintln!("skipping mac_segmenter ONNX test: selfie model not found");
            return;
        };
        let model_c = std::ffi::CString::new(model.to_string_lossy().as_ref()).unwrap();
        let rt_c = std::ffi::CString::new(rt.to_string_lossy().as_ref()).unwrap();

        unsafe {
            let mut handle: *mut MacSegmenter = std::ptr::null_mut();
            let st = os_mac_segmenter_create(model_c.as_ptr(), rt_c.as_ptr(), &mut handle);
            assert_eq!(st.code, OsStatusCode::Ok, "os_mac_segmenter_create failed");
            assert!(!handle.is_null());
            openscreen_core::ffi_abi::os_str_free(st.message);

            // 640x360 BGRA frame with 16-byte padded stride.
            let (w, h) = (640u32, 360u32);
            let stride = (w as usize) * 4 + 16;
            let bgra = vec![128u8; stride * (h as usize)];
            let mut mask =
                vec![0x5Au8; (SEGMENTATION_MASK_WIDTH * SEGMENTATION_MASK_HEIGHT) as usize];

            // Undersized mask output is cleanly rejected.
            let bad = os_mac_segmenter_segment_bgra(
                handle,
                bgra.as_ptr(),
                w,
                h,
                stride,
                mask.as_mut_ptr(),
                16,
            );
            assert_ne!(bad.code, OsStatusCode::Ok);
            openscreen_core::ffi_abi::os_str_free(bad.message);

            // Full segmentation succeeds and overwrites mask with uniform-bg predictions.
            let ok = os_mac_segmenter_segment_bgra(
                handle,
                bgra.as_ptr(),
                w,
                h,
                stride,
                mask.as_mut_ptr(),
                mask.len(),
            );
            assert_eq!(
                ok.code,
                OsStatusCode::Ok,
                "os_mac_segmenter_segment_bgra failed"
            );
            openscreen_core::ffi_abi::os_str_free(ok.message);

            let fg_pixels = mask.iter().filter(|&&v| v > 128).count();
            assert!(
                fg_pixels * 10 < mask.len(),
                "expected mostly background for uniform gray frame, got {fg_pixels}/{}",
                mask.len()
            );

            os_mac_segmenter_destroy(handle);
        }
    }
}

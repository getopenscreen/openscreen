//! Editor Media Library tab (`EditorMode::Media`):
//! - Search bar + New Recording CTA + Import Media button
//! - Video-only media card grid (filtering out audio-only assets), real duration/size metadata
//!   (never fake fallbacks), card selection, explicit `+` Add-to-timeline button, drag-to-strip
//! - Clean empty states (no project media vs. no search matches with Clear Search)
//! - Right Source Detail drawer: metadata, Add to timeline, Reveal in folder, Delete (with
//!   inline confirmation when referenced on timeline & Undo), STT status, Names & terms
//!   vocabulary persisted to `doc.project.vocabulary`, Regenerate language picker + real local
//!   Whisper regeneration (`openscreen_app::local_stt`), and read-only source transcript preview
//! - Bottom "Arrange clips" timeline strip sharing raw clip order and undo stack with Edit.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result};
use gtk4::{gdk, glib, prelude::*};
use libadwaita as adw;
use adw::prelude::{AdwDialogExt, AlertDialogExt};
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::recordings_store::format_bytes_human;
use openscreen_app::settings_store::STT_LANGUAGE_CODES;
use openscreen_core::{
    commands::CommandHistory,
    document::{
        AssetKind, AxcutAsset, AxcutDocument, AxcutTranscript, AxcutTranscriptSegment, AxcutWord,
        TranscriptSegmentKind, WordSource,
    },
    stt::SttPhraseSegment,
    timeline::{append_video_asset, resequence_clips},
};

use super::{timeline_span_duration_sec, TimelineEdit};
use crate::i18n::{LocaleCatalog, LocaleRegistry};
use crate::icons::lucide_image;
use crate::theme::{apply_interactive_cursors, mark_custom_cursor, set_default_cursor};
use crate::widgets::timeline::attach_audio;

pub struct MediaTabDeps {
    pub window: adw::ApplicationWindow,
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub history: Rc<RefCell<CommandHistory>>,
    pub catalog: Rc<RefCell<LocaleCatalog>>,
    pub locale_reg: Rc<LocaleRegistry>,
    pub config_dir: PathBuf,
    pub on_doc_changed: Rc<dyn Fn()>,
    pub on_import_media: Rc<dyn Fn()>,
    pub on_new_recording: Rc<dyn Fn()>,
    pub on_toast: Rc<dyn Fn(&str)>,
}

pub struct MediaTabWidget {
    pub root: gtk4::Box,
    pub search_entry: gtk4::SearchEntry,
    pub import_btn: gtk4::Button,
    pub record_btn: gtk4::Button,
    pub media_flow: gtk4::FlowBox,
    pub empty_box: gtk4::Box,
    pub detail_drawer: gtk4::Box,
    pub detail_add_btn: gtk4::Button,
    pub detail_reveal_btn: gtk4::Button,
    pub detail_delete_btn: gtk4::Button,
    pub detail_vocab_entry: gtk4::Entry,
    pub detail_lang_dropdown: gtk4::DropDown,
    pub detail_regen_btn: gtk4::Button,
    pub detail_transcript_view: gtk4::TextView,
    pub arrange_canvas: gtk4::DrawingArea,
    refresh_fn: Rc<dyn Fn()>,
}

impl MediaTabWidget {
    pub fn refresh(&self) {
        (self.refresh_fn)();
    }
}

pub(super) fn format_media_duration(sec: f64) -> String {
    let s = sec.max(0.0);
    let mins = (s / 60.0).floor() as u64;
    let rem = s - (mins as f64) * 60.0;
    format!("{mins}:{rem:04.1}")
}

pub(super) fn format_asset_duration(asset: &AxcutAsset) -> String {
    asset
        .duration_sec
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(format_media_duration)
        .unwrap_or_else(|| "—".to_string())
}

pub(super) fn format_asset_size(asset: &AxcutAsset) -> String {
    asset
        .size_bytes
        .or_else(|| std::fs::metadata(&asset.original_path).ok().map(|m| m.len()))
        .map(format_bytes_human)
        .unwrap_or_else(|| "—".to_string())
}

pub(super) fn filter_video_assets<'a>(doc: &'a AxcutDocument, query: &str) -> Vec<&'a AxcutAsset> {
    let needle = query.trim().to_lowercase();
    doc.assets
        .iter()
        .filter(|asset| asset.kind == AssetKind::Video)
        .filter(|asset| needle.is_empty() || asset.label.to_lowercase().contains(&needle))
        .collect()
}

// Still images are represented by video assets with a fixed duration.
fn is_thumbnail_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg", "webp"]
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

async fn load_thumbnail(path: &Path) -> Result<gtk4::gdk_pixbuf::Pixbuf> {
    let stream = gtk4::gio::File::for_path(path)
        .read_future(glib::Priority::DEFAULT)
        .await?;
    // Two device pixels per logical pixel of the 248 × 92 card.
    Ok(gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale_future(&stream, 496, 184, true).await?)
}

pub(super) fn format_asset_metadata_summary(asset: &AxcutAsset, timeline_uses: usize) -> String {
    let mut parts = vec![format_asset_duration(asset)];
    if let Some(ref v) = asset.video {
        if v.width > 0 && v.height > 0 {
            if v.fps.is_finite() && v.fps > 0.0 {
                parts.push(format!("{}×{} · {:.0} fps", v.width, v.height, v.fps));
            } else {
                parts.push(format!("{}×{}", v.width, v.height));
            }
        }
    }
    let size = format_asset_size(asset);
    if size != "—" {
        parts.push(size);
    }
    if asset.camera_track.is_some() {
        parts.push("Webcam".to_string());
    }
    if timeline_uses > 0 {
        parts.push(format!("In timeline ({timeline_uses})"));
    }
    parts.join(" · ")
}

fn stt_language_label(code: &str) -> &'static str {
    match code {
        "auto" => "Auto",
        "en" => "English (en)",
        "fr" => "Français (fr)",
        "es" => "Español (es)",
        "de" => "Deutsch (de)",
        "ja" => "日本語 (ja)",
        "ar" => "العربية (ar)",
        _ => "Auto",
    }
}

/// Canonical action IDs exposed by the Media Library card right-click context menu (`#1817`).
pub fn media_card_context_menu_items(has_camera: bool) -> Vec<&'static str> {
    let mut items = vec!["add_to_timeline", "show_in_folder"];
    if has_camera {
        items.push("show_webcam_in_folder");
    }
    items.push("copy_file_path");
    items.push("save_raw_copy");
    items
}

fn reveal_asset_in_folder(
    original_path: &str,
    on_toast: Rc<dyn Fn(&str)>,
    reveal_failed_msg: String,
) {
    let path = PathBuf::from(original_path);
    glib::MainContext::default().spawn_local(async move {
        let res = gtk4::gio::spawn_blocking(move || {
            openscreen_app::file_actions::reveal_in_folder(&path)
        })
        .await;
        if !matches!(res, Ok(Ok(()))) {
            on_toast(&reveal_failed_msg);
        }
    });
}

pub(super) fn add_asset_to_timeline(
    doc: &mut AxcutDocument,
    history: &mut CommandHistory,
    asset_id: &str,
) -> Result<bool> {
    let asset = doc
        .assets
        .iter()
        .find(|a| a.id == asset_id)
        .context("Media unavailable.")?;
    if asset.kind == AssetKind::Audio && doc.audio_tracks.iter().any(|t| t.asset_id == asset_id) {
        return Ok(false);
    }
    let mut next = doc.clone();
    let label = match asset.kind {
        // A library drop or + add appends a full, independent occurrence.
        AssetKind::Video => {
            append_video_asset(&mut next, asset_id).context("Video unavailable.")?;
            "Add media clip"
        }
        AssetKind::Audio => {
            attach_audio(&mut next, 0., asset)?;
            "Add audio"
        }
    };
    history.push_snapshot(label, std::mem::replace(doc, next));
    Ok(true)
}

pub(super) fn delete_asset_from_project(
    doc: &mut AxcutDocument,
    history: &mut CommandHistory,
    asset_id: &str,
) -> bool {
    if !doc.assets.iter().any(|a| a.id == asset_id) {
        return false;
    }
    let before = doc.clone();
    doc.assets.retain(|a| a.id != asset_id);
    let clips_before = doc.timeline.clips.len();
    doc.timeline.clips.retain(|c| c.asset_id != asset_id);
    if doc.timeline.clips.len() != clips_before {
        doc.timeline.clips = resequence_clips(&doc.timeline.clips);
    }
    doc.timeline.trim_ranges.retain(|t| t.asset_id != asset_id);
    doc.audio_tracks.retain(|t| t.asset_id != asset_id);
    doc.transcripts.retain(|t| t.asset_id != asset_id);
    if doc
        .transcript
        .as_ref()
        .is_some_and(|t| t.asset_id == asset_id)
    {
        doc.transcript = doc.transcripts.first().cloned();
    }
    if doc.project.primary_asset_id.as_deref() == Some(asset_id) {
        doc.project.primary_asset_id = doc.assets.first().map(|a| a.id.clone());
    }
    history.push_snapshot("Remove media asset", before);
    true
}

pub(super) fn find_asset_transcript<'a>(
    doc: &'a AxcutDocument,
    asset_id: &str,
) -> Option<&'a AxcutTranscript> {
    doc.transcripts
        .iter()
        .find(|t| t.asset_id == asset_id)
        .or_else(|| doc.transcript.as_ref().filter(|t| t.asset_id == asset_id))
}

pub(super) fn format_asset_transcript_preview(doc: &AxcutDocument, asset_id: &str) -> Option<String> {
    let tr = find_asset_transcript(doc, asset_id)?;
    if !tr.segments.is_empty() {
        let lines: Vec<String> = tr
            .segments
            .iter()
            .filter(|s| !s.text.trim().is_empty())
            .map(|s| {
                let total = s.start_sec.max(0.0).floor() as u64;
                format!("[{}:{:02}] {}", total / 60, total % 60, s.text.trim())
            })
            .collect();
        if !lines.is_empty() {
            return Some(lines.join("\n"));
        }
    }
    if !tr.words.is_empty() {
        let joined = tr
            .words
            .iter()
            .map(|w| w.text.trim())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    None
}

pub(super) fn transcribe_asset_file(
    config_dir: &Path,
    asset_id: &str,
    original_path: &str,
    language: Option<&str>,
    vocabulary: Option<&str>,
) -> Result<AxcutTranscript> {
    let lang_arg = language.filter(|l| !l.trim().is_empty() && !l.eq_ignore_ascii_case("auto"));
    let prompt_arg = vocabulary.map(str::trim).filter(|s| !s.is_empty());
    let val = openscreen_app::local_stt::transcribe_file(
        config_dir,
        original_path,
        lang_arg,
        prompt_arg,
    )?;
    let detected = val
        .get("detectedLanguage")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let segments: Vec<SttPhraseSegment> = val
        .get("segments")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .context("Invalid segments payload from local STT")?
        .unwrap_or_default();
    let mut tr = AxcutTranscript {
        asset_id: asset_id.to_string(),
        language: detected
            .or_else(|| lang_arg.map(str::to_owned))
            .unwrap_or_else(|| "auto".to_string()),
        source_dsl_path: None,
        source_json_path: None,
        segments: Vec::with_capacity(segments.len()),
        words: Vec::new(),
    };
    for seg in segments {
        let seg_id = format!("{asset_id}_{}", seg.id);
        let mut word_ids = Vec::with_capacity(seg.words.len());
        for word in seg.words {
            let word_id = format!("{asset_id}_{}", word.id);
            word_ids.push(word_id.clone());
            tr.words.push(AxcutWord {
                fragment_of: None,
                id: word_id,
                segment_id: seg_id.clone(),
                start_sec: word.start_sec,
                end_sec: word.end_sec,
                text: word.text,
                original_text: None,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            });
        }
        tr.segments.push(AxcutTranscriptSegment {
            id: seg_id,
            kind: TranscriptSegmentKind::Speech,
            start_sec: seg.start_sec,
            end_sec: seg.end_sec,
            text: seg.text,
            word_ids,
        });
    }
    Ok(tr)
}

pub(super) const MARGIN: f64 = 18.;
pub(super) const TOP: f64 = 62.;
pub(super) const HEIGHT: f64 = 66.;

pub(super) fn usable_width(width: f64) -> f64 {
    (width - MARGIN * 2.).max(120.)
}

fn time_at(doc: &AxcutDocument, width: f64, x: f64) -> f64 {
    ((x - MARGIN) / usable_width(width)).clamp(0., 1.) * timeline_span_duration_sec(doc).max(1.)
}

// Keep the payload private to the application. External filenames and text
// must continue to go through the normal importer.
#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "OpenScreenMediaDrag")]
enum Item {
    Asset(String),
    Clip(String),
}

impl Item {
    fn apply(self, doc: &mut AxcutDocument, history: &mut CommandHistory, at: f64) -> Result<bool> {
        match self {
            Self::Asset(id) => return add_asset_to_timeline(doc, history, &id),
            Self::Clip(id) => {
                let clips = &doc.timeline.clips;
                let from = clips
                    .iter()
                    .position(|c| c.id == id)
                    .context("Clip unavailable.")?;
                let to = clips
                    .iter()
                    .filter(|c| {
                        c.id != id && at >= (c.timeline_start_sec + c.timeline_end_sec) * 0.5
                    })
                    .count();
                if from == to {
                    return Ok(false);
                }
                TimelineEdit::Reorder(id, to).apply(doc, history)?;
            }
        }
        Ok(true)
    }
}

pub(super) fn bind_card(card: &gtk4::Box, asset_id: &str) {
    let source = gtk4::DragSource::new();
    source.set_actions(gdk::DragAction::COPY);
    let id = asset_id.to_owned();
    source.connect_prepare(move |source, x, y| {
        let widget = source.widget()?;
        source.set_icon(
            Some(&gtk4::WidgetPaintable::new(Some(&widget))),
            x as i32,
            y as i32,
        );
        Some(gdk::ContentProvider::for_value(
            &Item::Asset(id.clone()).to_value(),
        ))
    });
    card.add_controller(source);
}

pub(super) fn bind_strip(
    canvas: &gtk4::DrawingArea,
    parent: &adw::ApplicationWindow,
    doc: Rc<RefCell<AxcutDocument>>,
    history: Rc<RefCell<CommandHistory>>,
    changed: Rc<dyn Fn()>,
    drop_hover_x: Rc<Cell<Option<f64>>>,
) {
    let source = gtk4::DragSource::new();
    source.set_actions(gdk::DragAction::MOVE);
    let current = doc.clone();
    source.connect_prepare(move |source, x, y| {
        if !(TOP..=TOP + HEIGHT).contains(&y) {
            return None;
        }
        let doc = current.borrow();
        let at = time_at(&doc, source.widget()?.width() as f64, x);
        let clip = doc
            .timeline
            .clips
            .iter()
            .find(|c| (c.timeline_start_sec..c.timeline_end_sec).contains(&at))?;
        Some(gdk::ContentProvider::for_value(
            &Item::Clip(clip.id.clone()).to_value(),
        ))
    });
    canvas.add_controller(source);

    let drop = gtk4::DropTarget::new(
        Item::static_type(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    {
        let hx = Rc::clone(&drop_hover_x);
        let cv = canvas.clone();
        drop.connect_enter(move |_, x, _| {
            hx.set(Some(x));
            cv.queue_draw();
            gdk::DragAction::COPY | gdk::DragAction::MOVE
        });
    }
    {
        let hx = Rc::clone(&drop_hover_x);
        let cv = canvas.clone();
        drop.connect_motion(move |_, x, _| {
            hx.set(Some(x));
            cv.queue_draw();
            gdk::DragAction::COPY | gdk::DragAction::MOVE
        });
    }
    {
        let hx = Rc::clone(&drop_hover_x);
        let cv = canvas.clone();
        drop.connect_leave(move |_| {
            hx.set(None);
            cv.queue_draw();
        });
    }
    let parent = parent.downgrade();
    let doc_drop = Rc::clone(&doc);
    let hx_drop = Rc::clone(&drop_hover_x);
    let cv_drop = canvas.clone();
    drop.connect_drop(move |target, value, x, _| {
        hx_drop.set(None);
        cv_drop.queue_draw();
        let (Ok(item), Some(widget)) = (value.get::<Item>(), target.widget()) else {
            return false;
        };
        let at = time_at(&doc_drop.borrow(), widget.width() as f64, x);
        let outcome = item.apply(&mut doc_drop.borrow_mut(), &mut history.borrow_mut(), at);
        match outcome {
            Ok(modified) => {
                if modified {
                    // Media refresh rebuilds the drag source. Let GTK finish
                    // the drop first, including its cursor and drag icon.
                    let changed = changed.clone();
                    glib::idle_add_local_once(move || changed());
                }
                true
            }
            Err(err) => {
                gtk4::AlertDialog::builder()
                    .message(err.to_string())
                    .build()
                    .show(parent.upgrade().as_ref());
                false
            }
        }
    });
    canvas.add_controller(drop);

    mark_custom_cursor(canvas);
    canvas.set_cursor_from_name(Some("default"));
    let motion = gtk4::EventControllerMotion::new();
    let last_cur = Rc::new(Cell::new("default"));
    {
        let doc_m = Rc::clone(&doc);
        let area_m = canvas.clone();
        let cur_m = Rc::clone(&last_cur);
        motion.connect_motion(move |_, x, y| {
            let over_clip = (TOP..=TOP + HEIGHT).contains(&y) && {
                let d = doc_m.borrow();
                let at = time_at(&d, f64::from(area_m.width().max(1)), x);
                d.timeline
                    .clips
                    .iter()
                    .any(|c| (c.timeline_start_sec..c.timeline_end_sec).contains(&at))
            };
            let next = if over_clip { "grab" } else { "default" };
            if cur_m.replace(next) != next {
                area_m.set_cursor_from_name(Some(next));
            }
        });
    }
    {
        let area_l = canvas.clone();
        let cur_l = Rc::clone(&last_cur);
        motion.connect_leave(move |_| {
            if cur_l.replace("default") != "default" {
                area_l.set_cursor_from_name(Some("default"));
            }
        });
    }
    canvas.add_controller(motion);
}

fn draw_arrange_strip(
    cr: &gtk4::cairo::Context,
    wf: f64,
    hf: f64,
    d: &AxcutDocument,
    drop_hover_x: Option<f64>,
) {
    cr.set_source_rgb(0.062, 0.074, 0.102);
    cr.rectangle(0.0, 0.0, wf, hf);
    let _ = cr.fill();

    let dur = timeline_span_duration_sec(d).max(1.0);
    let margin = MARGIN;
    let usable = usable_width(wf);
    let ticks = (dur.round() as usize).clamp(4, 24);
    cr.set_line_width(1.0);
    cr.set_font_size(10.5);
    for i in 0..=ticks {
        let frac = i as f64 / ticks as f64;
        let tx = margin + frac * usable;
        cr.set_source_rgba(0.55, 0.60, 0.68, 0.45);
        cr.move_to(tx, 8.0);
        cr.line_to(tx, 16.0);
        let _ = cr.stroke();
        cr.set_source_rgba(0.55, 0.60, 0.68, 0.80);
        let sec = (frac * dur).round() as u64;
        let lx = if i == 0 {
            6.0
        } else if i == ticks {
            wf - 30.0
        } else {
            tx - 12.0
        };
        cr.move_to(lx, 30.0);
        let _ = cr.show_text(&format!("{}:{:02}", sec / 60, sec % 60));
    }

    for c in &d.timeline.clips {
        let x0 = margin + (c.timeline_start_sec / dur).clamp(0.0, 1.0) * usable + 3.0;
        let x1 = margin + (c.timeline_end_sec / dur).clamp(0.0, 1.0) * usable - 3.0;
        let cw = (x1 - x0).max(20.0);
        let cy = TOP;
        let ch = HEIGHT;
        let deg = std::f64::consts::PI / 180.0;
        let r = 10.0;
        cr.new_sub_path();
        cr.arc(x0 + cw - r, cy + r, r, -90.0 * deg, 0.0);
        cr.arc(x0 + cw - r, cy + ch - r, r, 0.0, 90.0 * deg);
        cr.arc(x0 + r, cy + ch - r, r, 90.0 * deg, 180.0 * deg);
        cr.arc(x0 + r, cy + r, r, 180.0 * deg, 270.0 * deg);
        cr.close_path();
        let g = gtk4::cairo::LinearGradient::new(x0, cy, x0, cy + ch);
        g.add_color_stop_rgb(0.0, 0.36, 0.84, 0.60);
        g.add_color_stop_rgb(1.0, 0.16, 0.69, 0.48);
        let _ = cr.set_source(&g);
        let _ = cr.fill();

        cr.set_source_rgba(0.07, 0.10, 0.14, 0.82);
        cr.arc(x0 + 24.0, cy + 24.0, 13.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        cr.set_source_rgba(0.04, 0.07, 0.10, 0.92);
        cr.set_font_size(12.0);
        let cdur = (c.timeline_end_sec - c.timeline_start_sec).max(0.0);
        cr.move_to(x0 + 44.0, cy + 28.0);
        let _ = cr.show_text(&format_media_duration(cdur));
    }

    if let Some(hx) = drop_hover_x {
        let deg = std::f64::consts::PI / 180.0;
        let zx = (margin - 4.0).max(2.0);
        let zy = TOP - 5.0;
        let zw = (usable + 8.0).max(16.0);
        let zh = HEIGHT + 10.0;
        let zr = 12.0;
        cr.new_sub_path();
        cr.arc(zx + zw - zr, zy + zr, zr, -90.0 * deg, 0.0);
        cr.arc(zx + zw - zr, zy + zh - zr, zr, 0.0, 90.0 * deg);
        cr.arc(zx + zr, zy + zh - zr, zr, 90.0 * deg, 180.0 * deg);
        cr.arc(zx + zr, zy + zr, zr, 180.0 * deg, 270.0 * deg);
        cr.close_path();
        cr.set_source_rgba(0.063, 0.725, 0.506, 0.12);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(0.063, 0.725, 0.506, 0.78);
        cr.set_line_width(1.75);
        cr.set_dash(&[6.0, 4.0], 0.0);
        let _ = cr.stroke();
        cr.set_dash(&[], 0.0);

        let marker_x = hx.clamp(margin, margin + usable);
        cr.set_source_rgba(0.063, 0.725, 0.506, 0.28);
        cr.rectangle(marker_x - 5.0, zy - 2.0, 10.0, zh + 4.0);
        let _ = cr.fill();
        cr.set_source_rgba(0.20, 0.92, 0.66, 0.98);
        cr.rectangle(marker_x - 1.5, zy - 4.0, 3.0, zh + 8.0);
        let _ = cr.fill();
        cr.arc(marker_x, zy - 4.0, 4.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        cr.arc(marker_x, zy + zh + 4.0, 4.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
}

fn media_new_recording_label(c: &LocaleCatalog) -> String {
    c.t_or(
        "editor.mediaStage.newRecording",
        if c.locale.starts_with("fr") {
            "Nouvel enregistrement"
        } else {
            "New recording"
        },
    )
}

fn media_in_timeline_label(c: &LocaleCatalog) -> String {
    c.t_or(
        "editor.mediaStage.inTimeline",
        if c.locale.starts_with("fr") {
            "Dans la timeline"
        } else {
            "In timeline"
        },
    )
}

pub fn build_media_tab(deps: MediaTabDeps) -> MediaTabWidget {
    let MediaTabDeps {
        window,
        doc,
        history,
        catalog,
        locale_reg,
        config_dir,
        on_doc_changed,
        on_import_media,
        on_new_recording,
        on_toast,
    } = deps;

    let cat_init = catalog.borrow().clone();

    let query: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
    let selected_asset_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let displayed_asset_ids: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let transcribing_asset_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let stt_notice: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let regen_lang_idx: Rc<Cell<usize>> = Rc::new(Cell::new(0));
    let confirm_delete_asset: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let rebuilding_grid: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let syncing_drawer: Rc<Cell<bool>> = Rc::new(Cell::new(false));

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    root.set_vexpand(true);
    root.set_hexpand(true);

    let top_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 14);
    top_hbox.set_vexpand(true);
    top_hbox.set_hexpand(true);
    top_hbox.set_margin_top(14);
    top_hbox.set_margin_bottom(10);
    top_hbox.set_margin_start(18);
    top_hbox.set_margin_end(18);

    // ── Left Library Column ──
    let lib_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    lib_vbox.set_vexpand(true);
    lib_vbox.set_hexpand(true);

    let toolbar_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let search_entry = gtk4::SearchEntry::new();
    search_entry.set_hexpand(true);
    search_entry.set_height_request(40);
    search_entry.set_placeholder_text(Some(
        &cat_init.t_or("editor.mediaStage.searchPlaceholder", "Search media..."),
    ));
    {
        let sw = search_entry.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(e) = sw.upgrade() {
                e.set_placeholder_text(Some(
                    &c.t_or("editor.mediaStage.searchPlaceholder", "Search media..."),
                ));
            }
        });
    }

    let record_btn = gtk4::Button::new();
    record_btn.add_css_class("openscreen-export-btn");
    record_btn.set_height_request(40);
    let rec_btn_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    rec_btn_inner.append(&lucide_image(
        VectorIcon::RecordDot,
        13,
        "#0a0d12",
        "media-record-symbolic",
    ));
    let rec_btn_lbl = gtk4::Label::new(Some(&media_new_recording_label(&cat_init)));
    {
        let rw = rec_btn_lbl.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(l) = rw.upgrade() {
                l.set_text(&media_new_recording_label(c));
            }
        });
    }
    rec_btn_inner.append(&rec_btn_lbl);
    record_btn.set_child(Some(&rec_btn_inner));
    {
        let cb = Rc::clone(&on_new_recording);
        record_btn.connect_clicked(move |_| cb());
    }

    let import_btn = gtk4::Button::new();
    import_btn.add_css_class("openscreen-seg-btn");
    import_btn.set_height_request(40);
    let imp_btn_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    imp_btn_inner.append(&lucide_image(
        VectorIcon::Plus,
        14,
        "#8b95a3",
        "list-add-symbolic",
    ));
    let imp_btn_lbl = gtk4::Label::new(Some(
        &cat_init.t_or("editor.mediaStage.importMedia", "Import media"),
    ));
    locale_reg.bind_label(&imp_btn_lbl, "editor.mediaStage.importMedia", "Import media");
    imp_btn_inner.append(&imp_btn_lbl);
    import_btn.set_child(Some(&imp_btn_inner));
    {
        let cb = Rc::clone(&on_import_media);
        import_btn.connect_clicked(move |_| cb());
    }

    toolbar_row.append(&search_entry);
    toolbar_row.append(&import_btn);
    toolbar_row.append(&record_btn);
    lib_vbox.append(&toolbar_row);

    // Content stack: Video cards grid vs Empty state
    let content_stack = gtk4::Stack::new();
    content_stack.set_vexpand(true);
    content_stack.set_hexpand(true);

    let grid_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    grid_vbox.set_vexpand(true);
    grid_vbox.set_hexpand(true);

    let media_flow = gtk4::FlowBox::new();
    media_flow.set_selection_mode(gtk4::SelectionMode::Single);
    media_flow.set_row_spacing(14);
    media_flow.set_column_spacing(14);
    media_flow.set_max_children_per_line(3);
    media_flow.set_valign(gtk4::Align::Start);

    let media_scroll = gtk4::ScrolledWindow::new();
    media_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    media_scroll.set_min_content_height(0);
    media_scroll.set_vexpand(true);
    media_scroll.set_hexpand(true);
    media_scroll.set_child(Some(&media_flow));
    grid_vbox.append(&media_scroll);

    let drag_hint = gtk4::Label::new(Some(&format!(
        "↓ {}",
        cat_init.t_or(
            "editor.mediaStage.dragHint",
            "Drag a clip onto the timeline below or click + to add it"
        )
    )));
    drag_hint.add_css_class("caption");
    drag_hint.add_css_class("openscreen-muted");
    drag_hint.set_halign(gtk4::Align::Center);
    {
        let dw = drag_hint.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(l) = dw.upgrade() {
                l.set_text(&format!(
                    "↓ {}",
                    c.t_or(
                        "editor.mediaStage.dragHint",
                        "Drag a clip onto the timeline below or click + to add it"
                    )
                ));
            }
        });
    }
    grid_vbox.append(&drag_hint);

    // Empty state page (`media.empty_state`)
    let empty_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    empty_box.set_valign(gtk4::Align::Center);
    empty_box.set_halign(gtk4::Align::Center);
    empty_box.set_vexpand(true);
    empty_box.set_hexpand(true);
    empty_box.append(&lucide_image(
        VectorIcon::Film,
        36,
        "#64748b",
        "video-x-generic-symbolic",
    ));
    let empty_title = gtk4::Label::new(Some(
        &cat_init.t_or("editor.mediaStage.emptyTitle", "No media in this project"),
    ));
    empty_title.add_css_class("title-3");
    let empty_desc = gtk4::Label::new(Some(&cat_init.t_or(
        "editor.mediaStage.emptyDescription",
        "Record your screen or import a video to get started.",
    )));
    empty_desc.add_css_class("openscreen-muted");
    empty_desc.set_wrap(true);
    empty_desc.set_justify(gtk4::Justification::Center);

    let empty_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    empty_actions.set_halign(gtk4::Align::Center);
    let empty_rec_btn = gtk4::Button::with_label(
        &cat_init.t_or("editor.emptyState.recordButton", "Record your screen"),
    );
    empty_rec_btn.add_css_class("openscreen-export-btn");
    locale_reg.bind_button(
        &empty_rec_btn,
        "editor.emptyState.recordButton",
        "Record your screen",
    );
    {
        let cb = Rc::clone(&on_new_recording);
        empty_rec_btn.connect_clicked(move |_| cb());
    }
    let empty_imp_btn = gtk4::Button::with_label(
        &cat_init.t_or("editor.mediaStage.importMedia", "Import media"),
    );
    empty_imp_btn.add_css_class("openscreen-seg-btn");
    locale_reg.bind_button(
        &empty_imp_btn,
        "editor.mediaStage.importMedia",
        "Import media",
    );
    {
        let cb = Rc::clone(&on_import_media);
        empty_imp_btn.connect_clicked(move |_| cb());
    }
    let empty_clear_search_btn = gtk4::Button::with_label(&cat_init.t_or(
        "editor.mediaStage.clearSearch",
        if cat_init.locale.starts_with("fr") {
            "Effacer la recherche"
        } else {
            "Clear search"
        },
    ));
    empty_clear_search_btn.add_css_class("openscreen-seg-btn");
    empty_clear_search_btn.set_visible(false);
    {
        let bw = empty_clear_search_btn.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(b) = bw.upgrade() {
                b.set_label(&c.t_or(
                    "editor.mediaStage.clearSearch",
                    if c.locale.starts_with("fr") {
                        "Effacer la recherche"
                    } else {
                        "Clear search"
                    },
                ));
            }
        });
    }
    {
        let se = search_entry.clone();
        empty_clear_search_btn.connect_clicked(move |_| {
            se.set_text("");
        });
    }
    empty_actions.append(&empty_rec_btn);
    empty_actions.append(&empty_imp_btn);
    empty_actions.append(&empty_clear_search_btn);

    empty_box.append(&empty_title);
    empty_box.append(&empty_desc);
    empty_box.append(&empty_actions);

    content_stack.add_named(&grid_vbox, Some("grid"));
    content_stack.add_named(&empty_box, Some("empty"));
    lib_vbox.append(&content_stack);
    top_hbox.append(&lib_vbox);

    // ── Right Source Detail Drawer (`media.drawer.detail` / `vocab_and_regen` / `transcript_preview`) ──
    let detail_drawer = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    detail_drawer.add_css_class("openscreen-panel");
    detail_drawer.set_width_request(300);
    detail_drawer.set_hexpand(false);
    detail_drawer.set_vexpand(true);
    detail_drawer.set_visible(false);

    let detail_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    detail_hdr.set_margin_top(12);
    detail_hdr.set_margin_start(14);
    detail_hdr.set_margin_end(10);
    let detail_title = gtk4::Label::new(None);
    detail_title.add_css_class("title-4");
    detail_title.set_xalign(0.0);
    detail_title.set_hexpand(true);
    detail_title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let detail_close_btn = gtk4::Button::new();
    detail_close_btn.add_css_class("flat");
    detail_close_btn.set_tooltip_text(Some(&cat_init.t_or("common.actions.close", "Close")));
    detail_close_btn.set_child(Some(&lucide_image(
        VectorIcon::Close,
        15,
        "#8b95a3",
        "window-close-symbolic",
    )));
    detail_hdr.append(&detail_title);
    detail_hdr.append(&detail_close_btn);
    detail_drawer.append(&detail_hdr);

    let detail_inner = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    detail_inner.set_margin_top(4);
    detail_inner.set_margin_bottom(12);
    detail_inner.set_margin_start(14);
    detail_inner.set_margin_end(14);
    detail_inner.set_vexpand(true);

    let detail_meta_lbl = gtk4::Label::new(None);
    detail_meta_lbl.add_css_class("caption");
    detail_meta_lbl.add_css_class("openscreen-muted");
    detail_meta_lbl.set_xalign(0.0);
    detail_meta_lbl.set_wrap(true);
    detail_inner.append(&detail_meta_lbl);

    let detail_path_lbl = gtk4::Label::new(None);
    detail_path_lbl.add_css_class("caption");
    detail_path_lbl.add_css_class("openscreen-muted");
    detail_path_lbl.set_xalign(0.0);
    detail_path_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    detail_inner.append(&detail_path_lbl);

    // Primary drawer actions: Add to timeline, Reveal, Delete
    let detail_add_btn = gtk4::Button::new();
    detail_add_btn.add_css_class("openscreen-export-btn");
    let add_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    add_inner.set_halign(gtk4::Align::Center);
    add_inner.append(&lucide_image(
        VectorIcon::Plus,
        14,
        "#0a0d12",
        "list-add-symbolic",
    ));
    let add_lbl = gtk4::Label::new(Some(
        &cat_init.t_or("editor.mediaStage.addToTimeline", "Add to timeline"),
    ));
    locale_reg.bind_label(&add_lbl, "editor.mediaStage.addToTimeline", "Add to timeline");
    add_inner.append(&add_lbl);
    detail_add_btn.set_child(Some(&add_inner));
    detail_inner.append(&detail_add_btn);

    let detail_action_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    detail_action_row.set_homogeneous(true);

    let detail_reveal_btn = gtk4::Button::new();
    detail_reveal_btn.add_css_class("openscreen-seg-btn");
    let rev_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    rev_inner.set_halign(gtk4::Align::Center);
    rev_inner.append(&lucide_image(
        VectorIcon::FolderOpen,
        14,
        "#8b95a3",
        "folder-open-symbolic",
    ));
    let rev_lbl = gtk4::Label::new(Some(&cat_init.t_or(
        "editor.mediaStage.reveal",
        if cat_init.locale.starts_with("fr") {
            "Afficher"
        } else {
            "Reveal"
        },
    )));
    {
        let rw = rev_lbl.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(l) = rw.upgrade() {
                l.set_text(&c.t_or(
                    "editor.mediaStage.reveal",
                    if c.locale.starts_with("fr") {
                        "Afficher"
                    } else {
                        "Reveal"
                    },
                ));
            }
        });
    }
    rev_inner.append(&rev_lbl);
    detail_reveal_btn.set_child(Some(&rev_inner));

    let detail_delete_btn = gtk4::Button::new();
    detail_delete_btn.add_css_class("openscreen-danger-btn");
    let del_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    del_inner.set_halign(gtk4::Align::Center);
    del_inner.append(&lucide_image(
        VectorIcon::Trash2,
        14,
        "#f87171",
        "user-trash-symbolic",
    ));
    let del_lbl = gtk4::Label::new(Some(&cat_init.t_or("common.actions.delete", "Delete")));
    locale_reg.bind_label(&del_lbl, "common.actions.delete", "Delete");
    del_inner.append(&del_lbl);
    detail_delete_btn.set_child(Some(&del_inner));

    detail_action_row.append(&detail_reveal_btn);
    detail_action_row.append(&detail_delete_btn);
    detail_inner.append(&detail_action_row);

    // Inline confirmation bar when deleting an asset currently referenced on timeline
    let detail_del_confirm_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    detail_del_confirm_row.set_visible(false);
    let detail_del_confirm_lbl = gtk4::Label::new(None);
    detail_del_confirm_lbl.add_css_class("caption");
    detail_del_confirm_lbl.set_xalign(0.0);
    detail_del_confirm_lbl.set_hexpand(true);
    detail_del_confirm_lbl.set_wrap(true);
    let detail_del_cancel_btn = gtk4::Button::with_label("Cancel");
    detail_del_cancel_btn.add_css_class("openscreen-seg-btn");
    let detail_del_ok_btn = gtk4::Button::with_label("Remove");
    detail_del_ok_btn.add_css_class("openscreen-danger-btn");
    detail_del_confirm_row.append(&detail_del_confirm_lbl);
    detail_del_confirm_row.append(&detail_del_cancel_btn);
    detail_del_confirm_row.append(&detail_del_ok_btn);
    detail_inner.append(&detail_del_confirm_row);

    detail_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // STT Status + Vocabulary + Language Picker + Regenerate
    let stt_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let stt_hdr_lbl = gtk4::Label::new(Some(
        &cat_init.t_or("editor.mediaStage.sourceTranscript", "Source transcript"),
    ));
    stt_hdr_lbl.add_css_class("heading");
    stt_hdr_lbl.set_xalign(0.0);
    stt_hdr_lbl.set_hexpand(true);
    locale_reg.bind_label(
        &stt_hdr_lbl,
        "editor.mediaStage.sourceTranscript",
        "Source transcript",
    );
    let detail_stt_badge = gtk4::Label::new(Some("No transcript"));
    detail_stt_badge.add_css_class("openscreen-badge-muted");
    stt_hdr_row.append(&stt_hdr_lbl);
    stt_hdr_row.append(&detail_stt_badge);
    detail_inner.append(&stt_hdr_row);

    let vocab_lbl = gtk4::Label::new(Some(
        &cat_init.t_or("editor.mediaStage.namesAndTerms", "Names and terms"),
    ));
    vocab_lbl.add_css_class("caption");
    vocab_lbl.add_css_class("openscreen-muted");
    vocab_lbl.set_xalign(0.0);
    locale_reg.bind_label(
        &vocab_lbl,
        "editor.mediaStage.namesAndTerms",
        "Names and terms",
    );
    detail_inner.append(&vocab_lbl);

    let detail_vocab_entry = gtk4::Entry::new();
    detail_vocab_entry.set_placeholder_text(Some(
        &cat_init.t_or("editor.mediaStage.termsExample", "e.g. OpenScreen, Wayland"),
    ));
    detail_inner.append(&detail_vocab_entry);

    let regen_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let lang_labels: Vec<&str> = STT_LANGUAGE_CODES
        .iter()
        .map(|code| stt_language_label(code))
        .collect();
    let detail_lang_dropdown = gtk4::DropDown::from_strings(&lang_labels);
    detail_lang_dropdown.set_selected(0);

    let detail_regen_btn = gtk4::Button::new();
    detail_regen_btn.add_css_class("openscreen-seg-btn");
    detail_regen_btn.set_hexpand(true);
    let regen_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    regen_inner.set_halign(gtk4::Align::Center);
    regen_inner.append(&lucide_image(
        VectorIcon::RefreshCw,
        14,
        "#10b981",
        "view-refresh-symbolic",
    ));
    let detail_regen_lbl = gtk4::Label::new(Some(
        &cat_init.t_or("editor.mediaStage.regenerate", "Regenerate"),
    ));
    regen_inner.append(&detail_regen_lbl);
    detail_regen_btn.set_child(Some(&regen_inner));

    regen_row.append(&detail_lang_dropdown);
    regen_row.append(&detail_regen_btn);
    detail_inner.append(&regen_row);

    let detail_stt_status_lbl = gtk4::Label::new(None);
    detail_stt_status_lbl.add_css_class("caption");
    detail_stt_status_lbl.add_css_class("openscreen-muted");
    detail_stt_status_lbl.set_xalign(0.0);
    detail_stt_status_lbl.set_wrap(true);
    detail_stt_status_lbl.set_visible(false);
    detail_inner.append(&detail_stt_status_lbl);

    // Read-only scrollable source transcript preview (`media.drawer.transcript_preview`)
    let detail_transcript_view = gtk4::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .top_margin(8)
        .bottom_margin(8)
        .left_margin(8)
        .right_margin(8)
        .build();
    detail_transcript_view.add_css_class("openscreen-card");
    let transcript_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .min_content_height(110)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&detail_transcript_view)
        .build();
    detail_inner.append(&transcript_scroll);

    let detail_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .propagate_natural_height(false)
        .min_content_height(0)
        .vexpand(true)
        .hexpand(true)
        .child(&detail_inner)
        .build();
    detail_drawer.append(&detail_scroll);
    top_hbox.append(&detail_drawer);
    root.append(&top_hbox);

    // ── Bottom 188px "Arrange clips" timeline strip ──
    let arrange_strip = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    arrange_strip.add_css_class("openscreen-timeline");
    arrange_strip.set_height_request(164);
    arrange_strip.set_vexpand(false);
    arrange_strip.set_valign(gtk4::Align::End);

    let arr_title = gtk4::Label::new(Some(if cat_init.locale.starts_with("fr") {
        "Organiser les clips"
    } else {
        "Arrange clips"
    }));
    arr_title.add_css_class("heading");
    arr_title.set_margin_top(12);
    {
        let aw = arr_title.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(l) = aw.upgrade() {
                l.set_text(if c.locale.starts_with("fr") {
                    "Organiser les clips"
                } else {
                    "Arrange clips"
                });
            }
        });
    }
    let arr_sub = gtk4::Label::new(Some(if cat_init.locale.starts_with("fr") {
        "Glissez les clips ci-dessous pour réordonner ou déposez-en de nouveaux"
    } else {
        "Drag clips below to reorder or drop new ones in"
    }));
    arr_sub.add_css_class("caption");
    arr_sub.add_css_class("openscreen-muted");
    arr_sub.set_margin_bottom(6);
    {
        let sw = arr_sub.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(l) = sw.upgrade() {
                l.set_text(if c.locale.starts_with("fr") {
                    "Glissez les clips ci-dessous pour réordonner ou déposez-en de nouveaux"
                } else {
                    "Drag clips below to reorder or drop new ones in"
                });
            }
        });
    }
    arrange_strip.append(&arr_title);
    arrange_strip.append(&arr_sub);

    let arrange_canvas = gtk4::DrawingArea::new();
    arrange_canvas.set_hexpand(true);
    arrange_canvas.set_vexpand(false);
    arrange_canvas.set_content_height(116);
    let drop_hover_x: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
    {
        let doc_ref = Rc::clone(&doc);
        let hx_ref = Rc::clone(&drop_hover_x);
        arrange_canvas.set_draw_func(move |_area, cr, w, h| {
            draw_arrange_strip(cr, w as f64, h as f64, &doc_ref.borrow(), hx_ref.get());
        });
    }
    bind_strip(
        &arrange_canvas,
        &window,
        Rc::clone(&doc),
        Rc::clone(&history),
        Rc::clone(&on_doc_changed),
        drop_hover_x,
    );
    arrange_strip.append(&arrange_canvas);
    root.append(&arrange_strip);

    // ── Drawer refresh helper ──
    let refresh_drawer: Rc<dyn Fn()> = {
        let doc_ref = Rc::clone(&doc);
        let sel_ref = Rc::clone(&selected_asset_id);
        let busy_ref = Rc::clone(&transcribing_asset_id);
        let notice_ref = Rc::clone(&stt_notice);
        let lang_ref = Rc::clone(&regen_lang_idx);
        let confirm_del = Rc::clone(&confirm_delete_asset);
        let sync_guard = Rc::clone(&syncing_drawer);
        let drawer = detail_drawer.clone();
        let title_lbl = detail_title.clone();
        let meta_lbl = detail_meta_lbl.clone();
        let path_lbl = detail_path_lbl.clone();
        let stt_badge = detail_stt_badge.clone();
        let vocab_entry = detail_vocab_entry.clone();
        let lang_dd = detail_lang_dropdown.clone();
        let regen_btn = detail_regen_btn.clone();
        let regen_lbl = detail_regen_lbl.clone();
        let status_lbl = detail_stt_status_lbl.clone();
        let tr_view = detail_transcript_view.clone();
        let del_confirm_row = detail_del_confirm_row.clone();
        let del_confirm_lbl = detail_del_confirm_lbl.clone();
        let cat_ref = Rc::clone(&catalog);
        Rc::new(move || {
            let sel_id = sel_ref.borrow().clone();
            let d = doc_ref.borrow();
            let asset = sel_id
                .as_deref()
                .and_then(|aid| d.assets.iter().find(|a| a.id == aid && a.kind == AssetKind::Video));
            let Some(asset) = asset else {
                drawer.set_visible(false);
                del_confirm_row.set_visible(false);
                confirm_del.set(false);
                return;
            };
            drawer.set_visible(true);
            title_lbl.set_text(&asset.label);
            let timeline_uses = d
                .timeline
                .clips
                .iter()
                .filter(|c| c.asset_id == asset.id)
                .count();
            meta_lbl.set_text(&format_asset_metadata_summary(asset, timeline_uses));
            path_lbl.set_text(&asset.original_path);
            path_lbl.set_tooltip_text(Some(&asset.original_path));

            if confirm_del.get() && timeline_uses > 0 {
                del_confirm_lbl.set_text(&format!(
                    "Remove asset and {timeline_uses} clip(s) from timeline?"
                ));
                del_confirm_row.set_visible(true);
            } else {
                del_confirm_row.set_visible(false);
            }

            let is_busy = busy_ref.borrow().is_some();
            let is_this_busy = busy_ref.borrow().as_deref() == Some(asset.id.as_str());
            let tr = find_asset_transcript(&d, &asset.id);

            let cat = cat_ref.borrow();
            stt_badge.remove_css_class("openscreen-badge-accent");
            stt_badge.remove_css_class("openscreen-badge-warn");
            stt_badge.remove_css_class("openscreen-badge-muted");
            if is_this_busy {
                stt_badge.add_css_class("openscreen-badge-warn");
                stt_badge.set_text(&cat.t_or("editor.mediaStage.transcribing", "Transcribing…"));
            } else if let Some(t) = tr {
                stt_badge.add_css_class("openscreen-badge-accent");
                stt_badge.set_text(&format!("{} words · {}", t.words.len(), t.language));
            } else if asset.transcription_failure.is_some() {
                stt_badge.add_css_class("openscreen-badge-warn");
                stt_badge.set_text(&cat.t_or("editor.mediaStage.transcriptionFailed", "Failed"));
            } else {
                stt_badge.add_css_class("openscreen-badge-muted");
                stt_badge.set_text(&cat.t_or("editor.mediaStage.noTranscript", "No transcript"));
            }

            sync_guard.set(true);
            let vocab = d.project.vocabulary.as_deref().unwrap_or("");
            if vocab_entry.text().as_str() != vocab {
                vocab_entry.set_text(vocab);
            }
            let target_lang_idx = lang_ref.get().min(STT_LANGUAGE_CODES.len() - 1);
            if lang_dd.selected() as usize != target_lang_idx {
                lang_dd.set_selected(target_lang_idx as u32);
            }
            sync_guard.set(false);

            regen_btn.set_sensitive(!is_busy);
            lang_dd.set_sensitive(!is_busy);
            if is_this_busy {
                regen_lbl.set_text(&cat.t_or("editor.mediaStage.transcribing", "Transcribing…"));
            } else if tr.is_some() {
                regen_lbl.set_text(&cat.t_or("editor.mediaStage.regenerate", "Regenerate"));
            } else {
                regen_lbl.set_text(&cat.t_or(
                    "editor.mediaStage.transcribe",
                    if cat.locale.starts_with("fr") {
                        "Transcrire"
                    } else {
                        "Transcribe"
                    },
                ));
            }

            if let Some(msg) = notice_ref.borrow().as_deref() {
                status_lbl.set_text(msg);
                status_lbl.set_visible(true);
            } else if let Some(ref fail) = asset.transcription_failure {
                status_lbl.set_text(&fail.message);
                status_lbl.set_visible(!fail.message.trim().is_empty());
            } else {
                status_lbl.set_visible(false);
            }

            let preview_text = format_asset_transcript_preview(&d, &asset.id).unwrap_or_else(|| {
                cat.t_or(
                    "editor.mediaStage.notGeneratedHint",
                    "No transcript available for this source yet. Click Transcribe to run local Whisper.",
                )
            });
            tr_view.buffer().set_text(&preview_text);
        })
    };

    // ── Grid + Empty State + Drawer + Arrange Strip unified refresh ──
    let refresh_all: Rc<dyn Fn()> = {
        let doc_ref = Rc::clone(&doc);
        let hist_ref = Rc::clone(&history);
        let query_ref = Rc::clone(&query);
        let sel_ref = Rc::clone(&selected_asset_id);
        let disp_ref = Rc::clone(&displayed_asset_ids);
        let rebuild_guard = Rc::clone(&rebuilding_grid);
        let flow = media_flow.clone();
        let stack = content_stack.clone();
        let e_title = empty_title.clone();
        let e_desc = empty_desc.clone();
        let e_rec = empty_rec_btn.clone();
        let e_imp = empty_imp_btn.clone();
        let e_clr = empty_clear_search_btn.clone();
        let canvas = arrange_canvas.clone();
        let win_weak = window.downgrade();
        let changed_cb = Rc::clone(&on_doc_changed);
        let toast_cb = Rc::clone(&on_toast);
        let drawer_fn = Rc::clone(&refresh_drawer);
        let cat_ref = Rc::clone(&catalog);
        Rc::new(move || {
            rebuild_guard.set(true);
            while let Some(ch) = flow.first_child() {
                flow.remove(&ch);
            }
            let d = doc_ref.borrow();
            let q = query_ref.borrow().clone();
            let total_videos = d
                .assets
                .iter()
                .filter(|a| a.kind == AssetKind::Video)
                .count();
            let matched = filter_video_assets(&d, &q);

            // Clear stale selection if asset was removed from document
            {
                let mut sel = sel_ref.borrow_mut();
                if let Some(ref aid) = *sel {
                    if !d
                        .assets
                        .iter()
                        .any(|a| a.id == *aid && a.kind == AssetKind::Video)
                    {
                        *sel = None;
                    }
                }
            }
            let active_sel = sel_ref.borrow().clone();

            let mut next_ids = Vec::with_capacity(matched.len());
            let mut selected_idx: Option<i32> = None;
            let (in_timeline_text, add_tooltip, transcript_tooltip) = {
                let cat = cat_ref.borrow();
                (
                    media_in_timeline_label(&cat),
                    cat.t_or("editor.mediaStage.addToTimeline", "Add to timeline"),
                    cat.t_or("editor.mediaStage.transcriptReady", "Transcript available"),
                )
            };

            for (idx, asset) in matched.iter().enumerate() {
                next_ids.push(asset.id.clone());
                let is_selected = active_sel.as_deref() == Some(asset.id.as_str());
                if is_selected {
                    selected_idx = Some(idx as i32);
                }

                let card = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                card.add_css_class("openscreen-panel");
                if is_selected {
                    card.add_css_class("openscreen-card-active");
                }
                card.set_width_request(248);

                let thumb_overlay = gtk4::Overlay::new();
                let thumb = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                thumb.add_css_class("openscreen-media-thumb");
                let film_icon = lucide_image(
                    VectorIcon::Film,
                    28,
                    "#ffffff",
                    "video-x-generic-symbolic",
                );
                film_icon.set_valign(gtk4::Align::Center);
                film_icon.set_halign(gtk4::Align::Center);
                film_icon.set_vexpand(true);
                thumb.append(&film_icon);
                thumb_overlay.set_child(Some(&thumb));
                let path = Path::new(&asset.original_path);
                if is_thumbnail_image(path) {
                    // Overlay children do not change the grid's natural size. Insert
                    // below the badge and add button, before either is attached.
                    let picture = gtk4::Picture::new();
                    picture.set_content_fit(gtk4::ContentFit::Cover);
                    picture.set_can_target(false);
                    thumb_overlay.set_overflow(gtk4::Overflow::Hidden);
                    thumb_overlay.add_overlay(&picture);
                    let picture = picture.downgrade();
                    let path = path.to_owned();
                    glib::MainContext::default().spawn_local(async move {
                        let Ok(pixels) = load_thumbnail(&path).await else {
                            return; // Missing or damaged files retain the film icon.
                        };
                        if let Some(picture) = picture.upgrade() {
                            picture.set_paintable(Some(&gdk::Texture::for_pixbuf(&pixels)));
                        }
                    });
                }

                let in_timeline = d.timeline.clips.iter().any(|c| c.asset_id == asset.id);
                if in_timeline {
                    let badge = gtk4::Label::new(Some(&in_timeline_text));
                    badge.add_css_class("openscreen-rec-badge");
                    badge.set_halign(gtk4::Align::Start);
                    badge.set_valign(gtk4::Align::Start);
                    badge.set_margin_top(8);
                    badge.set_margin_start(8);
                    thumb_overlay.add_overlay(&badge);
                }

                // Explicit `+` Add-to-timeline button (`media.card_add`)
                let card_add_btn = gtk4::Button::new();
                card_add_btn.add_css_class("openscreen-export-btn");
                card_add_btn.set_halign(gtk4::Align::End);
                card_add_btn.set_valign(gtk4::Align::Start);
                card_add_btn.set_margin_top(8);
                card_add_btn.set_margin_end(8);
                card_add_btn.set_tooltip_text(Some(&add_tooltip));
                card_add_btn.set_child(Some(&lucide_image(
                    VectorIcon::Plus,
                    14,
                    "#0a0d12",
                    "list-add-symbolic",
                )));
                {
                    let d_ref = Rc::clone(&doc_ref);
                    let h_ref = Rc::clone(&hist_ref);
                    let ch = Rc::clone(&changed_cb);
                    let parent_w = win_weak.clone();
                    let aid = asset.id.clone();
                    card_add_btn.connect_clicked(move |_| {
                        let outcome = add_asset_to_timeline(
                            &mut d_ref.borrow_mut(),
                            &mut h_ref.borrow_mut(),
                            &aid,
                        );
                        match outcome {
                            Ok(true) => ch(),
                            Ok(false) => {}
                            Err(err) => {
                                gtk4::AlertDialog::builder()
                                    .message(err.to_string())
                                    .build()
                                    .show(parent_w.upgrade().as_ref());
                            }
                        }
                    });
                }
                thumb_overlay.add_overlay(&card_add_btn);
                card.append(&thumb_overlay);

                let info = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                info.set_margin_top(10);
                info.set_margin_bottom(10);
                info.set_margin_start(12);
                info.set_margin_end(12);
                let title = gtk4::Label::new(Some(&asset.label));
                title.add_css_class("heading");
                title.set_xalign(0.0);
                title.set_ellipsize(gtk4::pango::EllipsizeMode::End);

                let meta_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                let dur_lbl = gtk4::Label::new(Some(&format_asset_duration(asset)));
                dur_lbl.add_css_class("caption");
                dur_lbl.add_css_class("openscreen-muted");
                dur_lbl.set_hexpand(true);
                dur_lbl.set_xalign(0.0);
                let size_lbl = gtk4::Label::new(Some(&format_asset_size(asset)));
                size_lbl.add_css_class("caption");
                size_lbl.add_css_class("openscreen-muted");
                meta_row.append(&dur_lbl);
                meta_row.append(&size_lbl);
                if find_asset_transcript(&d, &asset.id).is_some() {
                    let dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
                    dot.add_css_class("openscreen-saved-dot");
                    dot.set_size_request(8, 8);
                    dot.set_valign(gtk4::Align::Center);
                    dot.set_halign(gtk4::Align::Center);
                    dot.set_tooltip_text(Some(&transcript_tooltip));
                    meta_row.append(&dot);
                }
                info.append(&title);
                info.append(&meta_row);
                card.append(&info);

                bind_card(&card, &asset.id);

                // Right-click context menu on every Media Library card (`media.card_context_menu`, `#1817`)
                {
                    let rclick = gtk4::GestureClick::new();
                    rclick.set_button(gdk::BUTTON_SECONDARY);
                    let card_w = card.downgrade();
                    let aid = asset.id.clone();
                    let orig_path = asset.original_path.clone();
                    let cam_path = asset
                        .camera_track
                        .as_ref()
                        .map(|c| c.source_path.trim().to_string())
                        .filter(|s| !s.is_empty());
                    let d_ref = Rc::clone(&doc_ref);
                    let h_ref = Rc::clone(&hist_ref);
                    let ch = Rc::clone(&changed_cb);
                    let toast = Rc::clone(&toast_cb);
                    let parent_w = win_weak.clone();
                    let c_ref = Rc::clone(&cat_ref);
                    rclick.connect_pressed(move |g, _, x, y| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        let Some(card_obj) = card_w.upgrade() else {
                            return;
                        };
                        let (
                            add_lbl,
                            show_lbl,
                            show_cam_lbl,
                            copy_lbl,
                            save_raw_lbl,
                            save_raw_title,
                            path_copied_msg,
                            copy_failed_msg,
                            reveal_failed_msg,
                            raw_saved_msg,
                            raw_failed_msg,
                        ) = {
                            let cat = c_ref.borrow();
                            (
                                cat.t_or("editor.mediaStage.addToTimeline", "Add to timeline"),
                                cat.t_or("editor.contextMenu.showInFolder", "Show in Folder"),
                                cat.t_or(
                                    "editor.contextMenu.showWebcamInFolder",
                                    "Show webcam file in folder",
                                ),
                                cat.t_or("editor.contextMenu.copyFilePath", "Copy file path"),
                                cat.t_or(
                                    "editor.contextMenu.saveRawCopy",
                                    "Save a copy of the original…",
                                ),
                                cat.t_or(
                                    "dialogs.fileDialogs.saveRawCopy",
                                    "Save Original Recording",
                                ),
                                cat.t_or(
                                    "editor.contextMenu.pathCopied",
                                    "File path copied to clipboard",
                                ),
                                cat.t_or(
                                    "editor.contextMenu.copyFailed",
                                    "Couldn't copy file path",
                                ),
                                cat.t_or(
                                    "editor.contextMenu.revealFailed",
                                    "Couldn't open file location",
                                ),
                                cat.t_or(
                                    "editor.contextMenu.rawCopySaved",
                                    "Original copy saved",
                                ),
                                cat.t_or(
                                    "editor.contextMenu.rawCopyFailed",
                                    "Couldn't save a copy of the original file",
                                ),
                            )
                        };

                        let menu = gtk4::Popover::new();
                        menu.set_has_arrow(false);
                        menu.set_autohide(true);
                        set_default_cursor(&menu);
                        menu.set_parent(&card_obj);
                        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                        menu.connect_closed(|p| {
                            if p.parent().is_some() {
                                p.unparent();
                            }
                        });

                        let buttons = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                        buttons.set_margin_top(4);
                        buttons.set_margin_bottom(4);
                        buttons.set_margin_start(4);
                        buttons.set_margin_end(4);

                        let make_btn = |label: &str| {
                            let b = gtk4::Button::with_label(label);
                            b.add_css_class("flat");
                            if let Some(lbl) = b.child().and_then(|w| w.downcast::<gtk4::Label>().ok()) {
                                lbl.set_xalign(0.0);
                            }
                            b
                        };

                        // 1. Add to timeline
                        let add_btn = make_btn(&add_lbl);
                        {
                            let d_r = Rc::clone(&d_ref);
                            let h_r = Rc::clone(&h_ref);
                            let ch_r = Rc::clone(&ch);
                            let pw = parent_w.clone();
                            let id_c = aid.clone();
                            let pop_w = menu.downgrade();
                            add_btn.connect_clicked(move |_| {
                                if let Some(p) = pop_w.upgrade() {
                                    p.popdown();
                                    if p.parent().is_some() {
                                        p.unparent();
                                    }
                                }
                                match add_asset_to_timeline(
                                    &mut d_r.borrow_mut(),
                                    &mut h_r.borrow_mut(),
                                    &id_c,
                                ) {
                                    Ok(true) => ch_r(),
                                    Ok(false) => {}
                                    Err(err) => {
                                        gtk4::AlertDialog::builder()
                                            .message(err.to_string())
                                            .build()
                                            .show(pw.upgrade().as_ref());
                                    }
                                }
                            });
                        }
                        buttons.append(&add_btn);
                        buttons.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

                        // 2. Show in Folder
                        let show_btn = make_btn(&show_lbl);
                        {
                            let path_c = orig_path.clone();
                            let t_r = Rc::clone(&toast);
                            let fail_c = reveal_failed_msg.clone();
                            let pop_w = menu.downgrade();
                            show_btn.connect_clicked(move |_| {
                                if let Some(p) = pop_w.upgrade() {
                                    p.popdown();
                                }
                                reveal_asset_in_folder(&path_c, Rc::clone(&t_r), fail_c.clone());
                            });
                        }
                        buttons.append(&show_btn);

                        // 3. Show webcam file in folder (only when a camera track exists)
                        if let Some(ref cam) = cam_path {
                            let show_cam_btn = make_btn(&show_cam_lbl);
                            let cam_c = cam.clone();
                            let t_r = Rc::clone(&toast);
                            let fail_c = reveal_failed_msg.clone();
                            let pop_w = menu.downgrade();
                            show_cam_btn.connect_clicked(move |_| {
                                if let Some(p) = pop_w.upgrade() {
                                    p.popdown();
                                }
                                reveal_asset_in_folder(&cam_c, Rc::clone(&t_r), fail_c.clone());
                            });
                            buttons.append(&show_cam_btn);
                        }

                        // 4. Copy file path
                        let copy_btn = make_btn(&copy_lbl);
                        {
                            let path_c = orig_path.clone();
                            let t_r = Rc::clone(&toast);
                            let ok_msg = path_copied_msg.clone();
                            let fail_msg = copy_failed_msg.clone();
                            let pop_w = menu.downgrade();
                            copy_btn.connect_clicked(move |_| {
                                if let Some(p) = pop_w.upgrade() {
                                    p.popdown();
                                }
                                if let Some(display) = gdk::Display::default() {
                                    display.clipboard().set_text(&path_c);
                                    t_r(&ok_msg);
                                } else {
                                    t_r(&fail_msg);
                                }
                            });
                        }
                        buttons.append(&copy_btn);

                        // 5. Save a copy of the original…
                        let save_raw_btn = make_btn(&save_raw_lbl);
                        {
                            let path_c = orig_path.clone();
                            let title_c = save_raw_title.clone();
                            let ok_msg = raw_saved_msg.clone();
                            let fail_msg = raw_failed_msg.clone();
                            let t_r = Rc::clone(&toast);
                            let pw = parent_w.clone();
                            let pop_w = menu.downgrade();
                            save_raw_btn.connect_clicked(move |_| {
                                if let Some(p) = pop_w.upgrade() {
                                    p.popdown();
                                }
                                let src = PathBuf::from(&path_c);
                                let suggested =
                                    openscreen_app::file_actions::suggested_raw_copy_filename(&src);
                                let saver = gtk4::FileDialog::builder()
                                    .title(&title_c)
                                    .initial_name(&suggested)
                                    .build();
                                let parent = pw.upgrade();
                                let t_done = Rc::clone(&t_r);
                                let ok_c = ok_msg.clone();
                                let fail_c = fail_msg.clone();
                                saver.save(
                                    parent.as_ref(),
                                    gtk4::gio::Cancellable::NONE,
                                    move |res| {
                                        let Some(dest) = res.ok().and_then(|f| f.path()) else {
                                            return;
                                        };
                                        let src_run = src.clone();
                                        let t_fin = Rc::clone(&t_done);
                                        let ok_fin = ok_c.clone();
                                        let fail_fin = fail_c.clone();
                                        glib::MainContext::default().spawn_local(async move {
                                            let copy_res = gtk4::gio::spawn_blocking(move || {
                                                openscreen_app::file_actions::save_raw_copy(
                                                    &src_run, &dest,
                                                )
                                            })
                                            .await;
                                            match copy_res {
                                                Ok(Ok(_)) => t_fin(&ok_fin),
                                                Ok(Err(err)) => {
                                                    t_fin(&format!("{fail_fin}: {err}"))
                                                }
                                                Err(_) => t_fin(&fail_fin),
                                            }
                                        });
                                    },
                                );
                            });
                        }
                        buttons.append(&save_raw_btn);

                        apply_interactive_cursors(&buttons);
                        menu.set_child(Some(&buttons));
                        menu.popup();
                    });
                    card.add_controller(rclick);
                }

                flow.insert(&card, -1);
            }
            apply_interactive_cursors(&flow);
            let matched_empty = matched.is_empty();
            drop(matched);
            drop(d);

            *disp_ref.borrow_mut() = next_ids;

            if matched_empty {
                let cat = cat_ref.borrow();
                if total_videos == 0 {
                    e_title.set_text(
                        &cat.t_or("editor.mediaStage.emptyTitle", "No media in this project"),
                    );
                    e_desc.set_text(&cat.t_or(
                        "editor.mediaStage.emptyDescription",
                        "Record your screen or import a video to get started.",
                    ));
                    e_rec.set_visible(true);
                    e_imp.set_visible(true);
                    e_clr.set_visible(false);
                } else {
                    e_title.set_text(
                        &cat.t_or("editor.mediaStage.noSearchMatches", "No matching media"),
                    );
                    e_desc.set_text(&format!("No video clips matched \"{}\".", q.trim()));
                    e_rec.set_visible(false);
                    e_imp.set_visible(false);
                    e_clr.set_visible(true);
                }
                stack.set_visible_child_name("empty");
            } else {
                stack.set_visible_child_name("grid");
                if let Some(idx) = selected_idx {
                    if let Some(child) = flow.child_at_index(idx) {
                        flow.select_child(&child);
                    }
                }
            }
            rebuild_guard.set(false);
            drawer_fn();
            canvas.queue_draw();
        })
    };

    // ── Wire search, live locale refresh, card selection, and drawer actions ──
    {
        let refresh = Rc::clone(&refresh_all);
        locale_reg.bind_custom(move |_| {
            refresh();
        });
    }
    {
        let q_ref = Rc::clone(&query);
        let refresh = Rc::clone(&refresh_all);
        search_entry.connect_search_changed(move |entry| {
            *q_ref.borrow_mut() = entry.text().trim().to_string();
            refresh();
        });
    }

    {
        let rebuild_guard = Rc::clone(&rebuilding_grid);
        let disp_ref = Rc::clone(&displayed_asset_ids);
        let sel_ref = Rc::clone(&selected_asset_id);
        let notice_ref = Rc::clone(&stt_notice);
        let confirm_del = Rc::clone(&confirm_delete_asset);
        let drawer_fn = Rc::clone(&refresh_drawer);
        let flow_ref = media_flow.clone();
        media_flow.connect_selected_children_changed(move |flow| {
            if rebuild_guard.get() {
                return;
            }
            let picked = flow
                .selected_children()
                .first()
                .and_then(|ch| disp_ref.borrow().get(ch.index() as usize).cloned());
            *sel_ref.borrow_mut() = picked;
            *notice_ref.borrow_mut() = None;
            confirm_del.set(false);
            let active_id = sel_ref.borrow().clone();
            let ids = disp_ref.borrow();
            for (idx, aid) in ids.iter().enumerate() {
                if let Some(fc) = flow_ref.child_at_index(idx as i32) {
                    if let Some(card) = fc.child() {
                        if active_id.as_deref() == Some(aid.as_str()) {
                            card.add_css_class("openscreen-card-active");
                        } else {
                            card.remove_css_class("openscreen-card-active");
                        }
                    }
                }
            }
            drop(ids);
            drawer_fn();
        });
    }

    // Drawer Close button
    {
        let sel_ref = Rc::clone(&selected_asset_id);
        let confirm_del = Rc::clone(&confirm_delete_asset);
        let flow = media_flow.clone();
        let drawer_fn = Rc::clone(&refresh_drawer);
        detail_close_btn.connect_clicked(move |_| {
            *sel_ref.borrow_mut() = None;
            confirm_del.set(false);
            flow.unselect_all();
            drawer_fn();
        });
    }

    // Drawer Add to timeline button
    {
        let sel_ref = Rc::clone(&selected_asset_id);
        let doc_ref = Rc::clone(&doc);
        let hist_ref = Rc::clone(&history);
        let ch = Rc::clone(&on_doc_changed);
        let win_weak = window.downgrade();
        detail_add_btn.connect_clicked(move |_| {
            let Some(aid) = sel_ref.borrow().clone() else {
                return;
            };
            let outcome = add_asset_to_timeline(
                &mut doc_ref.borrow_mut(),
                &mut hist_ref.borrow_mut(),
                &aid,
            );
            match outcome {
                Ok(true) => ch(),
                Ok(false) => {}
                Err(err) => {
                    gtk4::AlertDialog::builder()
                        .message(err.to_string())
                        .build()
                        .show(win_weak.upgrade().as_ref());
                }
            }
        });
    }

    // Drawer Reveal in folder button
    {
        let sel_ref = Rc::clone(&selected_asset_id);
        let doc_ref = Rc::clone(&doc);
        let toast_r = Rc::clone(&on_toast);
        let cat_r = Rc::clone(&catalog);
        detail_reveal_btn.connect_clicked(move |_| {
            let path = {
                let sel = sel_ref.borrow();
                let d = doc_ref.borrow();
                sel.as_deref().and_then(|aid| {
                    d.assets
                        .iter()
                        .find(|a| a.id == aid)
                        .map(|a| a.original_path.clone())
                })
            };
            if let Some(p) = path {
                let fail_msg = cat_r
                    .borrow()
                    .t_or("editor.contextMenu.revealFailed", "Couldn't open file location");
                reveal_asset_in_folder(&p, Rc::clone(&toast_r), fail_msg);
            }
        });
    }

    // Drawer Delete button (immediate when unused, inline confirmation when referenced on timeline)
    {
        let sel_ref = Rc::clone(&selected_asset_id);
        let doc_ref = Rc::clone(&doc);
        let hist_ref = Rc::clone(&history);
        let confirm_del = Rc::clone(&confirm_delete_asset);
        let drawer_fn = Rc::clone(&refresh_drawer);
        let ch = Rc::clone(&on_doc_changed);
        detail_delete_btn.connect_clicked(move |_| {
            let Some(aid) = sel_ref.borrow().clone() else {
                return;
            };
            let in_timeline = doc_ref
                .borrow()
                .timeline
                .clips
                .iter()
                .any(|c| c.asset_id == aid);
            if in_timeline {
                confirm_del.set(true);
                drawer_fn();
                return;
            }
            let removed = delete_asset_from_project(
                &mut doc_ref.borrow_mut(),
                &mut hist_ref.borrow_mut(),
                &aid,
            );
            if removed {
                *sel_ref.borrow_mut() = None;
                confirm_del.set(false);
                ch();
            }
        });
    }
    {
        let confirm_del = Rc::clone(&confirm_delete_asset);
        let drawer_fn = Rc::clone(&refresh_drawer);
        detail_del_cancel_btn.connect_clicked(move |_| {
            confirm_del.set(false);
            drawer_fn();
        });
    }
    {
        let sel_ref = Rc::clone(&selected_asset_id);
        let doc_ref = Rc::clone(&doc);
        let hist_ref = Rc::clone(&history);
        let confirm_del = Rc::clone(&confirm_delete_asset);
        let ch = Rc::clone(&on_doc_changed);
        detail_del_ok_btn.connect_clicked(move |_| {
            let Some(aid) = sel_ref.borrow().clone() else {
                return;
            };
            let removed = delete_asset_from_project(
                &mut doc_ref.borrow_mut(),
                &mut hist_ref.borrow_mut(),
                &aid,
            );
            if removed {
                *sel_ref.borrow_mut() = None;
                confirm_del.set(false);
                ch();
            }
        });
    }

    // Drawer Vocabulary (`doc.project.vocabulary`)
    {
        let sync_guard = Rc::clone(&syncing_drawer);
        let doc_ref = Rc::clone(&doc);
        detail_vocab_entry.connect_changed(move |entry| {
            if sync_guard.get() {
                return;
            }
            let txt = entry.text().trim().to_string();
            doc_ref.borrow_mut().project.vocabulary = if txt.is_empty() { None } else { Some(txt) };
        });
    }

    // Drawer Language Dropdown
    {
        let sync_guard = Rc::clone(&syncing_drawer);
        let lang_ref = Rc::clone(&regen_lang_idx);
        detail_lang_dropdown.connect_selected_notify(move |dd| {
            if sync_guard.get() {
                return;
            }
            lang_ref.set((dd.selected() as usize).min(STT_LANGUAGE_CODES.len() - 1));
        });
    }

    // Drawer Regenerate Transcript (`openscreen_app::local_stt` on background worker thread)
    {
        let sel_ref = Rc::clone(&selected_asset_id);
        let doc_ref = Rc::clone(&doc);
        let hist_ref = Rc::clone(&history);
        let busy_ref = Rc::clone(&transcribing_asset_id);
        let notice_ref = Rc::clone(&stt_notice);
        let lang_ref = Rc::clone(&regen_lang_idx);
        let cfg_dir = config_dir;
        let drawer_fn = Rc::clone(&refresh_drawer);
        let ch = Rc::clone(&on_doc_changed);
        let drawer_weak = detail_drawer.downgrade();
        let win_ref = window.clone();
        let cat_ref = Rc::clone(&catalog);
        let run_regen: Rc<dyn Fn(String, String, Option<String>, String)> = {
            let doc_ref = Rc::clone(&doc_ref);
            let hist_ref = Rc::clone(&hist_ref);
            let busy_ref = Rc::clone(&busy_ref);
            let notice_ref = Rc::clone(&notice_ref);
            let cfg_dir = cfg_dir.clone();
            let drawer_fn = Rc::clone(&drawer_fn);
            let ch = Rc::clone(&ch);
            let drawer_weak = drawer_weak.clone();
            Rc::new(move |aid: String, orig_path: String, vocab: Option<String>, lang_code: String| {
                if busy_ref.borrow().is_some() {
                    return;
                }
                *busy_ref.borrow_mut() = Some(aid.clone());
                *notice_ref.borrow_mut() = Some("Transcribing source audio locally…".to_string());
                drawer_fn();

                let (tx, rx) = mpsc::channel::<std::result::Result<AxcutTranscript, String>>();
                let worker_cfg = cfg_dir.clone();
                let worker_aid = aid;
                std::thread::spawn(move || {
                    let res = transcribe_asset_file(
                        &worker_cfg,
                        &worker_aid,
                        &orig_path,
                        Some(&lang_code),
                        vocab.as_deref(),
                    )
                    .map_err(|e| format!("{e:#}"));
                    let _ = tx.send(res);
                });

                let d_poll = Rc::clone(&doc_ref);
                let h_poll = Rc::clone(&hist_ref);
                let busy_poll = Rc::clone(&busy_ref);
                let notice_poll = Rc::clone(&notice_ref);
                let drawer_poll = Rc::clone(&drawer_fn);
                let ch_poll = Rc::clone(&ch);
                let w_weak = drawer_weak.clone();
                glib::timeout_add_local(Duration::from_millis(80), move || {
                    if w_weak.upgrade().is_none() {
                        return glib::ControlFlow::Break;
                    }
                    match rx.try_recv() {
                        Ok(Ok(transcript)) => {
                            let apply_res = {
                                let mut d = d_poll.borrow_mut();
                                let before = d.clone();
                                match openscreen_app::local_stt::apply_recognition(
                                    &mut d, transcript, None,
                                ) {
                                    Ok(()) => {
                                        h_poll
                                            .borrow_mut()
                                            .push_snapshot("Regenerate transcript", before);
                                        Ok(())
                                    }
                                    Err(err) => Err(format!("{err:#}")),
                                }
                            };
                            *busy_poll.borrow_mut() = None;
                            match apply_res {
                                Ok(()) => {
                                    *notice_poll.borrow_mut() =
                                        Some("Transcript regenerated.".to_string());
                                    ch_poll();
                                }
                                Err(msg) => {
                                    *notice_poll.borrow_mut() = Some(msg);
                                    drawer_poll();
                                }
                            }
                            glib::ControlFlow::Break
                        }
                        Ok(Err(err_msg)) => {
                            *busy_poll.borrow_mut() = None;
                            *notice_poll.borrow_mut() = Some(err_msg);
                            drawer_poll();
                            glib::ControlFlow::Break
                        }
                        Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            *busy_poll.borrow_mut() = None;
                            *notice_poll.borrow_mut() =
                                Some("Transcription worker stopped unexpectedly.".to_string());
                            drawer_poll();
                            glib::ControlFlow::Break
                        }
                    }
                });
            })
        };
        detail_regen_btn.connect_clicked(move |_| {
            if busy_ref.borrow().is_some() {
                return;
            }
            let target = {
                let sel = sel_ref.borrow();
                let d = doc_ref.borrow();
                sel.as_deref().and_then(|aid| {
                    d.assets.iter().find(|a| a.id == aid).map(|a| {
                        (
                            a.id.clone(),
                            a.original_path.clone(),
                            d.project.vocabulary.clone(),
                        )
                    })
                })
            };
            let Some((aid, orig_path, vocab)) = target else {
                return;
            };
            let lang_code = STT_LANGUAGE_CODES
                .get(lang_ref.get())
                .copied()
                .unwrap_or("auto")
                .to_string();

            let configured_model = openscreen_app::settings_store::load_persisted_settings(&cfg_dir)
                .tts_audio_config
                .whisper_model;
            if crate::stt_client::needs_whisper_model_download(&cfg_dir, Some(&configured_model)) {
                let cat = cat_ref.borrow().clone();
                let dlg = crate::widgets::dialogs::build_whisper_download_opt_in_dialog(&cat, false);
                let run_cb = Rc::clone(&run_regen);
                let cfg_cb = cfg_dir.clone();
                dlg.connect_response(None, move |_, resp| {
                    if crate::stt_client::WhisperDownloadChoice::from_response(resp)
                        == crate::stt_client::WhisperDownloadChoice::Download
                    {
                        crate::stt_client::enable_auto_transcribe_after_download_opt_in(&cfg_cb);
                        run_cb(aid.clone(), orig_path.clone(), vocab.clone(), lang_code.clone());
                    }
                });
                dlg.present(Some(&win_ref));
                return;
            }
            run_regen(aid, orig_path, vocab, lang_code);
        });
    }

    refresh_all();
    apply_interactive_cursors(&root);

    MediaTabWidget {
        root,
        search_entry,
        import_btn,
        record_btn,
        media_flow,
        empty_box,
        detail_drawer,
        detail_add_btn,
        detail_reveal_btn,
        detail_delete_btn,
        detail_vocab_entry,
        detail_lang_dropdown,
        detail_regen_btn,
        detail_transcript_view,
        arrange_canvas,
        refresh_fn: refresh_all,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::create_empty_document;

    #[test]
    fn still_card_loads_a_scaled_png_and_handles_missing_media() -> Result<()> {
        assert!(is_thumbnail_image(Path::new("cover.PNG")));
        assert!(!is_thumbnail_image(Path::new("cover.png.mp4")));
        let png = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../public/openscreen.png");
        glib::MainContext::new().block_on(async {
            let image = load_thumbnail(&png).await?;
            assert!(image.width() > 0 && image.width() <= 496);
            assert!(image.height() > 0 && image.height() <= 184);
            assert!(load_thumbnail(&png.with_extension("missing")).await.is_err());
            Ok(())
        })
    }

    #[test]
    fn library_adds_full_clips_once_per_drop_and_reorders_without_copying() -> Result<()> {
        let mut doc = create_empty_document("qa", "QA", "2026-01-01T00:00:00Z");
        let mut history = CommandHistory::default();
        for (id, kind) in [("a", "video"), ("b", "audio")] {
            doc.assets.push(serde_json::from_value(serde_json::json!({
                "id":id, "kind":kind, "label":id, "originalPath":id, "durationSec":5.
            }))?);
        }
        assert!(Item::Asset("a".into()).apply(&mut doc, &mut history, 0.)?);
        assert!(Item::Asset("a".into()).apply(&mut doc, &mut history, 0.)?);
        let second = doc.timeline.clips[1].id.clone();
        assert_ne!(second, doc.timeline.clips[0].id);
        assert_eq!(doc.timeline.clips[1].timeline_start_sec, 5.);
        assert_eq!(time_at(&doc, 236., 118.), 5.);
        assert!(Item::Clip(second.clone()).apply(&mut doc, &mut history, 0.)?);
        assert_eq!(doc.timeline.clips.len(), 2);
        assert_eq!(doc.timeline.clips[0].id, second);
        assert!(!Item::Clip(second.clone()).apply(&mut doc, &mut history, 0.)?);
        assert!(Item::Asset("b".into()).apply(&mut doc, &mut history, 0.)?);
        assert!(!Item::Asset("b".into()).apply(&mut doc, &mut history, 0.)?);
        assert_eq!(doc.audio_tracks.len(), 1);
        assert_eq!(doc.timeline.clips.len(), 2);
        assert_eq!(doc.assets.len(), 2);
        history.undo(&mut doc);
        assert!(doc.audio_tracks.is_empty());
        history.undo(&mut doc);
        assert_eq!(doc.timeline.clips[1].id, second);
        history.undo(&mut doc);
        assert_eq!(doc.timeline.clips.len(), 1);
        assert!(delete_asset_from_project(&mut doc, &mut history, "a"));
        assert!(doc.timeline.clips.is_empty());
        assert_eq!(doc.assets.len(), 1);
        history.undo(&mut doc);
        assert_eq!(doc.assets.len(), 2);
        assert_eq!(doc.timeline.clips.len(), 1);
        assert_eq!(format_media_duration(65.4), "1:05.4");
        Ok(())
    }

    #[test]
    fn video_filter_excludes_audio_only_and_avoids_fake_fallbacks() -> Result<()> {
        let mut doc = create_empty_document("qa2", "QA2", "2026-01-01T00:00:00Z");
        doc.assets.push(serde_json::from_value(serde_json::json!({
            "id": "v1", "kind": "video", "label": "Demo Screen", "originalPath": "/nonexistent/demo.mp4"
        }))?);
        doc.assets.push(serde_json::from_value(serde_json::json!({
            "id": "a1", "kind": "audio", "label": "Demo Voiceover", "originalPath": "/nonexistent/vo.wav"
        }))?);

        let all_videos = filter_video_assets(&doc, "");
        assert_eq!(all_videos.len(), 1);
        assert_eq!(all_videos[0].id, "v1");
        assert_eq!(format_asset_duration(all_videos[0]), "—");
        assert_eq!(format_asset_size(all_videos[0]), "—");
        assert!(filter_video_assets(&doc, "voiceover").is_empty());
        assert_eq!(filter_video_assets(&doc, "screen").len(), 1);

        doc.transcripts.push(AxcutTranscript {
            asset_id: "v1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "s1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 65.0,
                end_sec: 70.0,
                text: "Hello world".into(),
                word_ids: vec![],
            }],
            words: vec![],
        });
        assert_eq!(
            format_asset_transcript_preview(&doc, "v1").as_deref(),
            Some("[1:05] Hello world")
        );
        assert_eq!(
            media_card_context_menu_items(false),
            vec![
                "add_to_timeline",
                "show_in_folder",
                "copy_file_path",
                "save_raw_copy"
            ]
        );
        assert_eq!(
            media_card_context_menu_items(true),
            vec![
                "add_to_timeline",
                "show_in_folder",
                "show_webcam_in_folder",
                "copy_file_path",
                "save_raw_copy"
            ]
        );
        Ok(())
    }
}

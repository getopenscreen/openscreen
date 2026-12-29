//! Both toolbar clicks and keyboard shortcuts feed the same undoable edits.
use std::{
    cell::{Cell, RefCell},
    fs,
    path::Path,
    rc::Rc,
};

use anyhow::{ensure, Context, Result};
use gtk4::{gdk, gio, glib, prelude::*};
use libadwaita as adw;
use libadwaita::prelude::AdwDialogExt;
use openscreen_app::{
    auto_zoom::plan_auto_zooms_from_cursor_json,
    media_probe::probe_media_metadata,
    transcript_ops::{build_transcript_words, cut_fillers, cut_silences},
};
use openscreen_core::{
    commands::{apply_command_raw, DocumentCommand},
    document::{
        AssetKind, AudioTrackKind, AxcutAsset, AxcutDocument, AxcutRange, LayoutPreset,
    },
    layout_regions::{add_layout_change, add_layout_change_with_anchor, LayoutTile, LAYOUT_TILES},
    store::next_unique_id,
    timeline::pills::sync_speed_cache,
};

use super::TimelineEdit;
use crate::capture::cursor_sidecar_path_for;
use crate::i18n::LocaleCatalog;
use crate::theme::apply_interactive_cursors;

#[derive(Clone, Copy)]
pub enum Tool {
    Audio,
    Speed,
    Layout,
    AutoZoom,
    SmartCuts,
    CutAudioSilences,
    AutoFocus,
    ClearTimeline,
}

pub type ToolCallback = Rc<dyn Fn(Tool, f64)>;

pub fn tool_callback(
    parent: &impl IsA<gtk4::Window>,
    edit: Rc<dyn Fn(TimelineEdit)>,
) -> ToolCallback {
    let parent = parent.as_ref().clone();
    let noop_doc = Rc::new(RefCell::new(openscreen_core::document::create_empty_document(
        "",
        "",
        "",
    )));
    let noop_cat = Rc::new(RefCell::new(LocaleCatalog::load_default("en")));
    let noop_toast: Rc<dyn Fn(&str)> = Rc::new(|_| {});
    tool_callback_with_context(&parent, noop_doc, noop_cat, noop_toast, edit)
}

pub fn tool_callback_with_context(
    parent: &impl IsA<gtk4::Window>,
    doc: Rc<RefCell<AxcutDocument>>,
    catalog: Rc<RefCell<LocaleCatalog>>,
    on_toast: Rc<dyn Fn(&str)>,
    edit: Rc<dyn Fn(TimelineEdit)>,
) -> ToolCallback {
    let parent = parent.as_ref().clone();
    let silence_scan_busy = Rc::new(Cell::new(false));
    Rc::new(move |tool, sec| match tool {
        Tool::Audio => {
            let parent = parent.clone();
            let edit = Rc::clone(&edit);
            glib::spawn_future_local(async move {
                let filter = gtk4::FileFilter::new();
                filter.set_name(Some("Music and sound effects"));
                filter.add_mime_type("audio/*");
                let chooser = gtk4::FileDialog::builder()
                    .title("Import music or a sound effect")
                    .default_filter(&filter)
                    .build();
                let file = match chooser.open_future(Some(&parent)).await {
                    Ok(file) => file,
                    Err(e)
                        if e.matches(gtk4::DialogError::Dismissed)
                            || e.matches(gtk4::DialogError::Cancelled) =>
                    {
                        return
                    }
                    Err(e) => {
                        show_error(&parent, &e.to_string());
                        return;
                    }
                };
                let Some(path) = file.path() else {
                    show_error(&parent, "Choose a local audio file.");
                    return;
                };
                // Probing can launch FFmpeg. Keep the GTK event loop free.
                let result = gio::spawn_blocking(move || probe_audio(&path)).await;
                match result {
                    Ok(Ok(asset)) => edit(TimelineEdit::ImportAudio(sec, Box::new(asset))),
                    Ok(Err(err)) => show_error(&parent, &err.to_string()),
                    Err(_) => show_error(&parent, "Could not read the audio file."),
                }
            });
        }
        Tool::Layout => {
            let edit = Rc::clone(&edit);
            let dialog = adw::Dialog::new();
            let cat = super::catalog();
            let title_text = cat.t_or("timeline.layouts.changeHere", "Change layout here");
            dialog.set_title(&title_text);
            dialog.set_content_width(340);

            let card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
            card.set_margin_top(18);
            card.set_margin_bottom(18);
            card.set_margin_start(20);
            card.set_margin_end(20);

            let title = gtk4::Label::new(Some(&title_text));
            title.add_css_class("title-4");
            title.set_xalign(0.0);
            card.append(&title);

            let grid = gtk4::Grid::new();
            grid.set_column_homogeneous(true);
            grid.set_row_homogeneous(true);
            grid.set_column_spacing(6);
            grid.set_row_spacing(6);
            for (idx, tile) in LAYOUT_TILES.iter().enumerate() {
                let label = match tile {
                    LayoutTile::PipBottomRight => cat.t_or("timeline.layouts.pip-bottom-right", "PiP · Bottom right"),
                    LayoutTile::PipBottomLeft => cat.t_or("timeline.layouts.pip-bottom-left", "PiP · Bottom left"),
                    LayoutTile::PipTopLeft => cat.t_or("timeline.layouts.pip-top-left", "PiP · Top left"),
                    LayoutTile::PipTopRight => cat.t_or("timeline.layouts.pip-top-right", "PiP · Top right"),
                    LayoutTile::DualFrame => cat.t_or("timeline.layouts.dual-frame", "Side by side"),
                    LayoutTile::VerticalStack => cat.t_or("timeline.layouts.vertical-stack", "Top / bottom"),
                    LayoutTile::CameraOnly => cat.t_or("timeline.layouts.camera-only", "Camera only"),
                    LayoutTile::NoWebcam => cat.t_or("timeline.layouts.no-webcam", "Screen only"),
                };
                let b = gtk4::Button::with_label(&label);
                b.add_css_class("openscreen-seg-btn");
                let edit_c = Rc::clone(&edit);
                let dlg = dialog.clone();
                let chosen = *tile;
                b.connect_clicked(move |_| {
                    dlg.close();
                    edit_c(TimelineEdit::LayoutTile(sec, chosen));
                });
                grid.attach(&b, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
            }
            card.append(&grid);

            let cancel = gtk4::Button::with_label(&cat.t_or("settings.cancel", "Cancel"));
            cancel.add_css_class("flat");
            {
                let dlg = dialog.clone();
                cancel.connect_clicked(move |_| {
                    dlg.close();
                });
            }
            card.append(&cancel);

            let esc = gtk4::EventControllerKey::new();
            {
                let dlg = dialog.downgrade();
                esc.connect_key_pressed(move |_, keyval, _, _| {
                    if keyval == gdk::Key::Escape {
                        if let Some(d) = dlg.upgrade() {
                            d.close();
                        }
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                });
            }
            card.add_controller(esc);

            apply_interactive_cursors(&card);
            dialog.set_child(Some(&card));
            dialog.present(Some(&parent));
        }
        Tool::ClearTimeline => {
            let dlg = gtk4::AlertDialog::builder()
                .message("Clear timeline?")
                .detail(
                    "Remove all zooms, trims, speeds, annotations and layout changes. Clips, audio and captions stay.",
                )
                .cancel_button(0)
                .default_button(0)
                .build();
            dlg.set_buttons(&["Cancel", "Clear timeline"]);
            let edit = Rc::clone(&edit);
            dlg.choose(Some(&parent), gio::Cancellable::NONE, move |answer| {
                if matches!(answer, Ok(1)) {
                    edit(TimelineEdit::ClearTimeline);
                }
            });
        }
        Tool::Speed => edit(TimelineEdit::Speed(sec)),
        Tool::AutoZoom => edit(TimelineEdit::AutoZoom),
        Tool::SmartCuts => edit(TimelineEdit::SmartCuts),
        Tool::CutAudioSilences => {
            if silence_scan_busy.get() {
                return;
            }
            let doc_snap = doc.borrow().clone();
            let clip_count_before = doc_snap.timeline.clips.len();
            if clip_count_before == 0 {
                let msg = catalog.borrow().t_or(
                    "timeline.toolbar.noRecordedSound",
                    "No recorded sound to cut silences from",
                );
                on_toast(&msg);
                return;
            }
            let project_id = doc_snap.project.id.clone();
            let had_voiceover = openscreen_core::transcript_ops::has_voiceover_lane(&doc_snap);
            silence_scan_busy.set(true);
            let busy_flag = Rc::clone(&silence_scan_busy);
            let doc_live = Rc::clone(&doc);
            let cat_live = Rc::clone(&catalog);
            let toast_cb = Rc::clone(&on_toast);
            let edit_cb = Rc::clone(&edit);
            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || {
                    openscreen_app::silence_detect::detect_document_audio_silences(&doc_snap)
                })
                .await;
                busy_flag.set(false);
                let cat = cat_live.borrow().clone();
                let scan = match outcome {
                    Ok(s) => s,
                    Err(_) => {
                        toast_cb(&cat.t_or(
                            "timeline.toolbar.silenceDetectionFailed",
                            "Silence detection failed",
                        ));
                        return;
                    }
                };
                // Stale-scan guards: abort cleanly if the project changed, a voiceover was added,
                // or clip count changed while background analysis was running (#1721).
                {
                    let live = doc_live.borrow();
                    if live.project.id != project_id {
                        return;
                    }
                    if !had_voiceover && openscreen_core::transcript_ops::has_voiceover_lane(&live) {
                        toast_cb(&cat.t_or(
                            "timeline.toolbar.silenceCutsVoiceover",
                            "No silences cut: the timeline now has a voiceover",
                        ));
                        return;
                    }
                    if live.timeline.clips.len() != clip_count_before {
                        toast_cb(&cat.t_or(
                            "timeline.toolbar.silenceCutsNewRecording",
                            "No silences cut: a recording was added during the analysis. Run Cut silences again",
                        ));
                        return;
                    }
                }
                if scan.cuts.is_empty() {
                    let msg = match scan.skipped_reason.as_deref() {
                        Some("no_audio") | Some("no_clips") => cat.t_or(
                            "timeline.toolbar.noRecordedSound",
                            "No recorded sound to cut silences from",
                        ),
                        _ => cat.t_or("timeline.toolbar.noSilences", "No silences to cut"),
                    };
                    toast_cb(&msg);
                    return;
                }
                let count = scan.cuts.len();
                let dur = format!("{:.1}", scan.total_cut_sec);
                edit_cb(TimelineEdit::Command(Box::new(
                    DocumentCommand::ApplyAudioSilenceCuts { cuts: scan.cuts },
                )));
                let msg = if count == 1 {
                    cat.t_or(
                        "timeline.toolbar.cutSilence",
                        "Cut {{count}} silence ({{duration}} s)",
                    )
                } else {
                    cat.t_or(
                        "timeline.toolbar.cutSilencePlural",
                        "Cut {{count}} silences ({{duration}} s)",
                    )
                }
                .replace("{{count}}", &count.to_string())
                .replace("{{duration}}", &dur);
                toast_cb(&msg);
            });
        }
        Tool::AutoFocus => edit(TimelineEdit::AutoFocus),
    })
}

fn show_error(parent: &gtk4::Window, message: &str) {
    let dlg = gtk4::AlertDialog::builder()
        .message("OpenScreen")
        .detail(message)
        .cancel_button(0)
        .default_button(0)
        .build();
    dlg.set_buttons(&["OK"]);
    dlg.show(Some(parent));
}

fn probe_audio(path: &Path) -> Result<AxcutAsset> {
    let meta = probe_media_metadata(path).context("Could not read the audio file.")?;
    ensure!(meta.has_audio, "Choose a file with an audio stream.");
    Ok(AxcutAsset {
        id: next_unique_id("audio"),
        label: path
            .file_name()
            .context("Missing file name.")?
            .to_string_lossy()
            .into_owned(),
        kind: AssetKind::Audio,
        original_path: path.to_string_lossy().into_owned(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: meta.duration_sec,
        size_bytes: fs::metadata(path).ok().map(|m| m.len()),
        video: None,
        audio: meta.audio,
        transcription_failure: None,
        camera_track: None,
    })
}

fn end_at(doc: &AxcutDocument, sec: f64, duration: f64) -> Result<f64> {
    let last = doc.timeline.clips.last().context("Add footage first.")?;
    ensure!(
        sec.is_finite() && sec >= 0. && sec < last.timeline_end_sec,
        "Place the playhead before the end of the video."
    );
    Ok((sec + duration).min(last.timeline_end_sec))
}

/// The part of a sound past the end of the film, when there is one.
pub(super) fn overflow_ms(ms: f64) -> Option<u64> {
    (ms >= 1.).then(|| ms.round() as u64)
}

pub(super) fn import_audio(doc: &mut AxcutDocument, sec: f64, asset: AxcutAsset) -> Result<()> {
    attach_audio(doc, sec, &asset)?;
    doc.assets.push(asset);
    Ok(())
}

pub(crate) fn attach_audio(doc: &mut AxcutDocument, sec: f64, asset: &AxcutAsset) -> Result<()> {
    let duration = asset
        .duration_sec
        .filter(|d| d.is_finite() && *d > 0.)
        .context("Could not read the audio duration.")?;
    let end = end_at(doc, sec, duration)?;
    apply_command_raw(
        doc,
        DocumentCommand::AddAudioTrack {
            asset_id: asset.id.clone(),
            start_ms: sec * 1000.,
            end_ms: end * 1000.,
            kind: AudioTrackKind::Music,
            gain_db: 0.,
            label: Some(asset.label.clone()),
        },
    )?;
    // The film may end before the sound: keep the rest, so that its fade-out stays at its own end.
    if let Some(track) = doc.audio_tracks.last_mut() {
        track.duration_sec = duration;
        track.source_end_sec = Some(duration);
        track.end_overflow_ms = overflow_ms((sec + duration - end) * 1000.);
    }
    Ok(())
}

pub(super) fn speed(doc: &mut AxcutDocument, sec: f64) -> Result<()> {
    let mut end = end_at(doc, sec, 1.5)?;
    for r in &doc.timeline.speed_ranges {
        ensure!(
            sec < r.start_sec || sec >= r.end_sec,
            "There is already a speed change here."
        );
        if r.start_sec > sec {
            end = end.min(r.start_sec);
        }
    }
    doc.timeline.speed_ranges.push(AxcutRange {
        start_sec: sec,
        end_sec: end,
        reason: "1.50×".into(),
    });
    doc.timeline
        .speed_ranges
        .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    sync_speed_cache(doc);
    Ok(())
}

pub(super) fn change_layout(
    doc: &AxcutDocument,
    sec: f64,
    preset: LayoutPreset,
) -> Result<AxcutDocument> {
    end_at(doc, sec, 0.)?;
    let next = add_layout_change(doc, sec, preset);
    ensure!(
        next.layout_regions != doc.layout_regions,
        "This layout is already active here."
    );
    Ok(next)
}

pub(super) fn change_layout_tile(
    doc: &AxcutDocument,
    sec: f64,
    tile: LayoutTile,
) -> Result<AxcutDocument> {
    end_at(doc, sec, 0.)?;
    let next = add_layout_change_with_anchor(doc, sec, tile.preset(), tile.pip_anchor());
    ensure!(
        next != *doc,
        "This layout is already active here."
    );
    Ok(next)
}

pub(super) fn auto_zoom(doc: &mut AxcutDocument) -> Result<()> {
    let before = doc.zoom_ranges.len();
    for clip in &doc.timeline.clips {
        let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
            continue;
        };
        let path = cursor_sidecar_path_for(Path::new(&asset.original_path));
        let duration = (clip.timeline_end_sec - clip.timeline_start_sec) * 1000.0;
        for zoom in plan_auto_zooms_from_cursor_json(
            &path,
            duration,
            &clip.id,
            clip.timeline_start_sec,
            clip.source_start_sec,
        ) {
            if !doc
                .zoom_ranges
                .iter()
                .any(|z| z.start_ms < zoom.end_ms && z.end_ms > zoom.start_ms)
            {
                doc.zoom_ranges.push(zoom);
            }
        }
    }
    ensure!(
        before < doc.zoom_ranges.len(),
        "No new click clusters found in cursor recordings."
    );
    doc.zoom_ranges
        .sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    Ok(())
}

pub(super) fn smart_cuts(doc: &mut AxcutDocument) -> Result<usize> {
    ensure!(
        !build_transcript_words(doc, "recording").is_empty(),
        "Transcribe a clip first to run Smart cuts."
    );
    let silences = cut_silences(doc, 0.7);
    let fillers = cut_fillers(doc);
    let total = silences + fillers;
    ensure!(total > 0, "No silences or filler words found to cut.");
    Ok(total)
}

pub(super) fn auto_focus(doc: &mut AxcutDocument) -> Result<()> {
    ensure!(!doc.zoom_ranges.is_empty(), "Add a zoom region first.");
    doc.toggle_auto_focus_all();
    Ok(())
}

pub(super) fn has_clearable_timeline_regions(doc: &AxcutDocument) -> bool {
    !doc.zoom_ranges.is_empty()
        || !doc.annotations.is_empty()
        || !doc.timeline.speed_ranges.is_empty()
        || !doc.timeline.trim_ranges.is_empty()
        || !doc.timeline.mute_ranges.is_empty()
        || doc.layout_regions.as_ref().is_some_and(|r| !r.is_empty())
        || doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("cameraFullscreenRegions"))
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty())
}

pub(super) fn clear_timeline(doc: &mut AxcutDocument) -> Result<()> {
    ensure!(
        has_clearable_timeline_regions(doc),
        "Timeline has no edits to clear."
    );
    doc.zoom_ranges.clear();
    doc.annotations.clear();
    doc.timeline.speed_ranges.clear();
    doc.timeline.trim_ranges.clear();
    doc.timeline.mute_ranges.clear();
    doc.layout_regions = None;
    if let Some(obj) = doc.legacy_editor.as_mut().and_then(|v| v.as_object_mut()) {
        obj.remove("cameraFullscreenRegions");
    }
    // Never wipe `doc.audio_tracks`, clips, transcripts, or captions (v2.5.0 AUD-4 parity).
    sync_speed_cache(doc);
    Ok(())
}

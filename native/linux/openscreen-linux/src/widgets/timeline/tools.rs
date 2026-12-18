//! Both toolbar clicks and keyboard shortcuts feed the same undoable edits.
use std::{path::Path, rc::Rc};

use anyhow::{ensure, Context, Result};
use gtk4::{gio, glib, prelude::*};
use openscreen_app::{
    auto_zoom::plan_auto_zooms_from_cursor_json, media_probe::probe_media_metadata,
};
use openscreen_core::{
    commands::{apply_command_raw, DocumentCommand},
    document::{
        AssetKind, AudioTrackKind, AxcutAsset, AxcutDocument, AxcutRange, LayoutPreset,
        ZoomFocusMode,
    },
    layout_regions::add_layout_change,
    store::next_unique_id,
    timeline::pills::sync_speed_cache,
};

use super::TimelineEdit;
use crate::capture::cursor_sidecar_path_for;

#[derive(Clone, Copy)]
pub enum Tool {
    Audio,
    Speed,
    Layout,
    AutoZoom,
    AutoFocus,
}

pub type ToolCallback = Rc<dyn Fn(Tool, f64)>;

pub fn tool_callback(
    parent: &impl IsA<gtk4::Window>,
    edit: Rc<dyn Fn(TimelineEdit)>,
) -> ToolCallback {
    let parent = parent.as_ref().clone();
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
            let presets = [
                LayoutPreset::PictureInPicture,
                LayoutPreset::DualFrame,
                LayoutPreset::VerticalStack,
                LayoutPreset::CameraOnly,
                LayoutPreset::NoWebcam,
            ];
            gtk4::AlertDialog::builder()
                .message("Change layout here")
                .buttons([
                    "Picture in picture",
                    "Side by side",
                    "Stacked",
                    "Camera only",
                    "Screen only",
                    "Cancel",
                ])
                .cancel_button(5)
                .build()
                .choose(Some(&parent), gio::Cancellable::NONE, move |result| {
                    if let Some(&preset) = result.ok().and_then(|i| presets.get(i as usize)) {
                        edit(TimelineEdit::Layout(sec, preset));
                    }
                });
        }
        Tool::Speed => edit(TimelineEdit::Speed(sec)),
        Tool::AutoZoom => edit(TimelineEdit::AutoZoom),
        Tool::AutoFocus => edit(TimelineEdit::AutoFocus),
    })
}

fn show_error(parent: &gtk4::Window, message: &str) {
    gtk4::AlertDialog::builder()
        .message(message)
        .build()
        .show(Some(parent));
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
        size_bytes: std::fs::metadata(path).ok().map(|m| m.len()),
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
    // A timeline import is always an independent audio bed. Voice edits
    // are owned by Transcript and never create a free-floating pill.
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

pub(super) fn auto_focus(doc: &mut AxcutDocument) -> Result<()> {
    ensure!(!doc.zoom_ranges.is_empty(), "Add a zoom region first.");
    ensure!(
        doc.zoom_ranges
            .iter()
            .any(|z| z.focus_mode != Some(ZoomFocusMode::Auto)),
        "All zoom regions already use auto-focus."
    );
    for zoom in &mut doc.zoom_ranges {
        zoom.focus_mode = Some(ZoomFocusMode::Auto);
    }
    Ok(())
}

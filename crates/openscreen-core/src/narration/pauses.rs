//! One rule for the camera of a pause, on the final montage: between two pictures that show it,
//! a pause shorter than `REST_SEC` keeps it. Otherwise it leaves after the last word.
use super::{source, Piece, Sheet, EPS, PAUSE_SEC};
use crate::{audio_live::project_doc_raw_to_programme_sec, document::AxcutDocument, narration_clips::isolate_clip};
use anyhow::Result;
use std::ops::Range;

pub const REST_SEC: f64 = 5.0;

/// A pause of a clip, in its source time.
type Pause = (String, Range<f64>);

/// The pauses that keep the camera, and those that lose it.
fn pauses(doc: &AxcutDocument) -> (Vec<Pause>, Vec<Pause>) {
    let sheet = Sheet::new(doc);
    let blank = |p: &Piece| {
        let clip = &doc.timeline.clips[p.clip];
        let at = source(clip, (p.time.start + p.time.end) / 2.);
        p.gap()
            && (clip.is_synth_speech()
                || doc.assets.iter().find(|a| a.id == clip.asset_id).and_then(|a| a.camera_track.as_ref())
                    .is_some_and(|t| t.resting_camera.iter().any(|r| r.contains(&at))))
    };
    // The start and the end of the montage count as pictures with a camera.
    let shows = |p: Option<&Piece>| p.is_none_or(|p| p.camera || p.has_camera);
    let (mut kept, mut lost) = (Vec::<Pause>::new(), Vec::<Pause>::new());
    let mut i = 0;
    while i < sheet.pieces.len() {
        let run = sheet.pieces[i..].iter().take_while(|p| blank(p)).count();
        if run == 0 {
            i += 1;
            continue;
        }
        let blanks = &sheet.pieces[i..i + run];
        let seen = |raw| project_doc_raw_to_programme_sec(doc, raw);
        let length = seen(blanks[run - 1].time.end) - seen(blanks[0].time.start);
        let around = shows(i.checked_sub(1).map(|i| &sheet.pieces[i])) && shows(sheet.pieces.get(i + run));
        let rests = run < sheet.pieces.len() && around && length < REST_SEC;
        let out = if rests { &mut kept } else { &mut lost };
        for p in blanks {
            let clip = &doc.timeline.clips[p.clip];
            let span = source(clip, p.time.start)..source(clip, p.time.end);
            match out.last_mut() {
                Some((id, last)) if *id == clip.id && (last.end - span.start).abs() < EPS => last.end = span.end,
                _ => out.push((clip.id.clone(), span)),
            }
        }
        i += run;
    }
    (kept, lost)
}

/// The pauses the lip-sync around them goes on through.
pub fn resting_pauses(doc: &AxcutDocument) -> Vec<Pause> {
    pauses(doc).0
}

/// Once an inserted clip has its voice and camera, remove the camera from its other pauses.
pub fn hide_long_pauses(doc: &mut AxcutDocument, clip_id: &str) -> Result<()> {
    let lost = pauses(doc).1;
    for (id, span) in lost.into_iter().filter(|(id, r)| id == clip_id && r.end - r.start >= PAUSE_SEC - EPS) {
        if !doc.timeline.clips.iter().any(|c| c.id == id && c.is_synth_speech()) {
            continue;
        }
        let asset = isolate_clip(doc, &id)?;
        if let Some(track) = doc.assets.iter_mut().find(|a| a.id == asset).and_then(|a| a.camera_track.as_mut()) {
            track.exclude_camera(span);
        }
    }
    Ok(())
}

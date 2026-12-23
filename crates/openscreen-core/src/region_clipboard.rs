//! Copy and paste of one timeline item, shared by the three native editors.
use serde::{Deserialize, Serialize};

use crate::document::{
    AxcutAnnotationRegion, AxcutAudioTrack, AxcutClip, AxcutDocument, AxcutRange, AxcutTrimRange,
    AxcutZoomRegion,
};
use crate::narration_clips::append_duplicate;
use crate::store::next_unique_id;
use crate::timeline::{pills, resequence_clips, SpanBounds};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "item", rename_all = "camelCase")]
pub enum CopiedRegion {
    Clip(AxcutClip),
    Zoom(AxcutZoomRegion),
    Annotation(Box<AxcutAnnotationRegion>),
    Speed(AxcutRange),
    Trim(AxcutTrimRange),
    AudioTrack(AxcutAudioTrack),
}

/// Copy the displayed duration. Anchor fields are replaced on paste, so the
/// clipboard does not depend on the continued existence of the source clips.
/// Speed ranges have no saved id: they are addressed as `speed_N`.
pub fn copy(doc: &AxcutDocument, id: &str) -> Option<(CopiedRegion, SpanBounds)> {
    let has = |ids: &[String]| ids.iter().any(|member| member == id);
    let span = |start, end| SpanBounds { start, end };
    if let Some(c) = doc.timeline.clips.iter().find(|c| c.id == id) {
        return Some((
            CopiedRegion::Clip(c.clone()),
            span(c.timeline_start_sec, c.timeline_end_sec),
        ));
    }
    if let Some(z) = doc.zoom_ranges.iter().find(|z| z.id == id) {
        let pill = pills::region_pills(&doc.zoom_ranges).into_iter().find(|p| has(&p.ids))?;
        let mut copy = z.clone();
        copy.start_ms = pill.start * 1000.;
        copy.end_ms = pill.end * 1000.;
        return Some((CopiedRegion::Zoom(copy), span(pill.start, pill.end)));
    }
    if let Some(a) = doc.annotations.iter().find(|a| a.id == id) {
        let pill = pills::region_pills(&doc.annotations).into_iter().find(|p| has(&p.ids))?;
        let mut copy = a.clone();
        copy.start_ms = pill.start * 1000.;
        copy.end_ms = pill.end * 1000.;
        return Some((CopiedRegion::Annotation(Box::new(copy)), span(pill.start, pill.end)));
    }
    if let Some(t) = doc.timeline.trim_ranges.iter().find(|t| t.id == id) {
        let pill = pills::trim_pills(doc).into_iter().find(|p| has(&p.ids))?;
        let mut copy = t.clone();
        copy.start_sec = pill.start;
        copy.end_sec = pill.end;
        return Some((CopiedRegion::Trim(copy), span(pill.start, pill.end)));
    }
    if let Some(a) = doc.audio_tracks.iter().find(|a| a.id == id) {
        return Some((
            CopiedRegion::AudioTrack(a.clone()),
            span(a.start_ms / 1000., a.end_ms / 1000.),
        ));
    }
    let ranges = &doc.timeline.speed_ranges;
    let idx: usize = id.strip_prefix("speed_")?.parse().ok()?;
    let reason = ranges.get(idx)?.reason.clone();
    let pill = pills::speed_pills(ranges).into_iter().find(|p| has(&p.ids))?;
    let speed = AxcutRange { start_sec: pill.start, end_sec: pill.end, reason };
    Some((CopiedRegion::Speed(speed), span(pill.start, pill.end)))
}

/// Paste at `start` and return the new id. Clips always go to the end. Other
/// regions stop at the end of the footage and may cross any number of seams.
pub fn paste(doc: &mut AxcutDocument, item: CopiedRegion, start: f64) -> Option<String> {
    let limit = doc.timeline.clips.last().map(|c| c.timeline_end_sec);
    if let CopiedRegion::Clip(clip) = item {
        return paste_clip(doc, clip);
    }
    if !start.is_finite() || start < 0. {
        return None;
    }
    if let CopiedRegion::AudioTrack(mut track) = item {
        if !doc.assets.iter().any(|a| a.id == track.asset_id) {
            return None;
        }
        let duration = track.end_ms - track.start_ms;
        track.id = next_unique_id("audio");
        track.start_ms = start * 1000.;
        track.end_ms = track.start_ms + duration;
        track.clip_id = None;
        track.source_start_sec = None;
        track.source_end_sec = None;
        let id = track.id.clone();
        doc.audio_tracks.push(track);
        return Some(id);
    }
    let limit = limit.filter(|end| start < *end)?;
    let clips = &doc.timeline.clips;
    let span = |len: f64| SpanBounds { start, end: (start + len).min(limit) };
    match item {
        CopiedRegion::Trim(mut tr) => {
            let id = next_unique_id("trim");
            tr.id = id.clone();
            let parts = pills::trim_fragments(clips, &tr, span(tr.end_sec - tr.start_sec));
            if parts.is_empty() {
                return None;
            }
            doc.timeline.trim_ranges.extend(parts);
            Some(id)
        }
        CopiedRegion::Zoom(mut z) => {
            let id = next_unique_id("zoom");
            z.id = id.clone();
            let parts = pills::region_fragments(clips, &z, span((z.end_ms - z.start_ms) / 1000.));
            if parts.is_empty() {
                return None;
            }
            doc.zoom_ranges.extend(parts);
            Some(id)
        }
        CopiedRegion::Annotation(mut a) => {
            let id = next_unique_id("ann");
            a.id = id.clone();
            // A pasted annotation is a new top layer. Otherwise identical
            // fragments on both sides of a seam cannot be paired safely.
            let top = doc.annotations.iter().map(|r| r.z_index).max().unwrap_or(0);
            a.z_index = top.saturating_add(1);
            let parts = pills::region_fragments(clips, &*a, span((a.end_ms - a.start_ms) / 1000.));
            if parts.is_empty() {
                return None;
            }
            doc.annotations.extend(parts);
            Some(id)
        }
        CopiedRegion::Speed(mut sp) => {
            let id = format!("speed_{}", doc.timeline.speed_ranges.len());
            sp.end_sec = span(sp.end_sec - sp.start_sec).end;
            sp.start_sec = start;
            doc.timeline.speed_ranges.push(sp);
            pills::sync_speed_cache(doc);
            Some(id)
        }
        CopiedRegion::Clip(_) | CopiedRegion::AudioTrack(_) => None,
    }
}

fn paste_clip(doc: &mut AxcutDocument, mut clip: AxcutClip) -> Option<String> {
    if doc.timeline.clips.iter().any(|c| c.id == clip.id) {
        return append_duplicate(doc, &clip.id).ok();
    }
    if !doc.assets.iter().any(|a| a.id == clip.asset_id) {
        return None;
    }
    let duration = (clip.timeline_end_sec - clip.timeline_start_sec).max(0.1);
    let end = doc.timeline.clips.last().map_or(0., |c| c.timeline_end_sec);
    clip.id = next_unique_id("clip");
    clip.timeline_start_sec = end;
    clip.timeline_end_sec = end + duration;
    let id = clip.id.clone();
    doc.timeline.clips.push(clip);
    doc.timeline.clips = resequence_clips(&doc.timeline.clips);
    Some(id)
}

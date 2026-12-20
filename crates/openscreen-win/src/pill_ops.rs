//! Projection of the native document onto the timeline. Hit testing, the clipboard,
//! inspector and pointer edits address the same pill as the one drawn on screen.
use crate::ui_model::{
    pill_resize_edge_hit, ActiveDrag, CopiedRegion, EditorPilotState, PillEdge,
    TimelinePillKind as Kind, TimelinePillRect,
};
use openscreen_core::document::{
    AxcutAnnotationRegion, AxcutClip, AxcutDocument, AxcutRange, AxcutZoomRegion,
};
use openscreen_core::store::next_unique_id;
use openscreen_core::timeline::{
    clamp_span_against_neighbours, pills, resolve_region_ids, RegionPillOptions, SpanBounds,
    DEFAULT_COALESCE_EPSILON_SEC,
};

pub(crate) fn selected(ids: &[String], sel: Option<&str>) -> bool {
    sel.is_some_and(|id| ids.iter().any(|member| member == id))
}

/// Keep the selected handle after a move lands flush with another pill.
pub(crate) fn handle<'a>(ids: &'a [String], sel: Option<&str>) -> &'a str {
    ids.iter()
        .find(|id| Some(id.as_str()) == sel)
        .unwrap_or(&ids[0])
}

fn speed_index(id: &str) -> Option<usize> {
    id.strip_prefix("speed_")?.parse().ok()
}

fn speed_indices(doc: &AxcutDocument, id: &str) -> Vec<usize> {
    pills::speed_pills(&doc.timeline.speed_ranges)
        .into_iter()
        .find(|g| selected(&g.ids, Some(id)))
        .map(|g| g.ids.iter().filter_map(|s| speed_index(s)).collect())
        .unwrap_or_default()
}

pub(crate) fn delete_speed(doc: &mut AxcutDocument, id: &str) -> bool {
    let mut ids = speed_indices(doc, id);
    ids.sort_unstable();
    for &idx in ids.iter().rev() {
        doc.timeline.speed_ranges.remove(idx);
    }
    if ids.is_empty() {
        return false;
    }
    pills::sync_speed_cache(doc);
    true
}

pub(crate) fn set_speed(doc: &mut AxcutDocument, id: &str, reason: &str) {
    for idx in speed_indices(doc, id) {
        doc.timeline.speed_ranges[idx].reason = reason.to_owned();
    }
    pills::sync_speed_cache(doc);
}

pub(crate) fn edit_zoom(
    doc: &mut AxcutDocument,
    id: &str,
    mut edit: impl FnMut(&mut AxcutZoomRegion),
) -> bool {
    let ids = resolve_region_ids(
        &doc.zoom_ranges,
        id,
        DEFAULT_COALESCE_EPSILON_SEC,
        RegionPillOptions::default(),
    );
    let mut found = false;
    for z in &mut doc.zoom_ranges {
        if ids.contains(&z.id) {
            edit(z);
            found = true;
        }
    }
    found
}

pub(crate) fn edit_annotation(
    doc: &mut AxcutDocument,
    id: &str,
    mut edit: impl FnMut(&mut AxcutAnnotationRegion),
) -> bool {
    let ids = resolve_region_ids(
        &doc.annotations,
        id,
        DEFAULT_COALESCE_EPSILON_SEC,
        RegionPillOptions::default(),
    );
    let mut found = false;
    for a in &mut doc.annotations {
        if ids.contains(&a.id) {
            edit(a);
            found = true;
        }
    }
    found
}

struct Pill {
    ids: Vec<String>,
    bounds: SpanBounds,
}

impl Pill {
    fn new(ids: Vec<String>, start: f64, end: f64) -> Self {
        Self {
            ids,
            bounds: SpanBounds { start, end },
        }
    }

    fn contains(&self, id: &str) -> bool {
        selected(&self.ids, Some(id))
    }
}

fn lane(doc: &AxcutDocument, kind: Kind) -> Vec<Pill> {
    match kind {
        Kind::Zoom => pills::region_pills(&doc.zoom_ranges)
            .into_iter()
            .map(|r| Pill::new(r.ids, r.start, r.end))
            .collect(),
        Kind::Annotation => pills::region_pills(&doc.annotations)
            .into_iter()
            .map(|r| Pill::new(r.ids, r.start, r.end))
            .collect(),
        Kind::Trim => pills::trim_pills(doc)
            .into_iter()
            .map(|r| Pill::new(r.ids, r.start, r.end))
            .collect(),
        Kind::Speed => pills::speed_pills(&doc.timeline.speed_ranges)
            .into_iter()
            .map(|r| Pill::new(r.ids, r.start, r.end))
            .collect(),
        Kind::Audio => doc
            .audio_tracks
            .iter()
            .map(|a| Pill::new(vec![a.id.clone()], a.start_ms / 1000., a.end_ms / 1000.))
            .collect(),
        Kind::ShaderEffect => doc
            .shader_effect_ranges
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|r| Pill::new(vec![r.id.clone()], r.start_ms / 1000., r.end_ms / 1000.))
            .collect(),
        Kind::Clip | Kind::Layout => vec![],
    }
}

pub(crate) fn lookup(doc: &AxcutDocument, id: &str, kind: Kind) -> Option<SpanBounds> {
    lane(doc, kind)
        .into_iter()
        .find(|p| p.contains(id))
        .map(|p| p.bounds)
}

/// Pack whole annotation pills. A later annotation on the same saved layer
/// is composited on top. Touching, disjoint spans can share a row.
type AnnotationPill =
    openscreen_core::timeline::RegionPill<openscreen_core::document::AxcutAnnotationRegion>;

pub(crate) fn annotation_rows(
    annotations: &[openscreen_core::document::AxcutAnnotationRegion],
) -> Vec<(usize, AnnotationPill)> {
    let order: std::collections::HashMap<_, _> = annotations
        .iter()
        .enumerate()
        .map(|(index, a)| (a.id.as_str(), index))
        .collect();
    let mut groups = pills::region_pills(annotations);
    groups.sort_by_key(|g| std::cmp::Reverse((g.member.z_index, order[g.member.id.as_str()])));
    let mut rows: Vec<(usize, AnnotationPill)> = Vec::with_capacity(groups.len());
    for group in groups {
        let row = rows
            .iter()
            .filter(|(_, above)| above.start < group.end && group.start < above.end)
            .map(|(row, _)| row + 1)
            .max()
            .unwrap_or(0);
        rows.push((row, group));
    }
    rows
}

/// Press captures the full visible span, including the offset of a handle
/// placed outside a very short pill. No inspector side effects on press.
pub(crate) fn begin_pointer(
    doc: &AxcutDocument,
    pill: &TimelinePillRect,
    x: f32,
    y: f32,
    rtl: bool,
    alt: bool,
) -> Option<ActiveDrag> {
    let kind = pill.kind;
    let id = pill.id.clone();
    let bounds = lookup(doc, &id, kind)?;
    let orig_start_sec = bounds.start;
    let orig_end_sec = bounds.end;
    let drag = match pill_resize_edge_hit(pill.rect, kind, x, y) {
        Some(edge) if (edge == PillEdge::Left) != rtl => ActiveDrag::TimelinePillResizeLeft {
            id,
            kind,
            anchor_x: x,
            orig_start_sec,
            orig_end_sec,
        },
        Some(_) => ActiveDrag::TimelinePillResizeRight {
            id,
            kind,
            anchor_x: x,
            orig_start_sec,
            orig_end_sec,
        },
        None if kind == Kind::Audio && alt => {
            let tr = doc.audio_tracks.iter().find(|a| a.id == id)?;
            ActiveDrag::TimelineAudioSlip {
                id,
                anchor_x: x,
                orig_offset_ms: tr.offset_ms as i64,
                duration_sec: tr.duration_sec,
            }
        }
        None => ActiveDrag::TimelinePillMove {
            id,
            kind,
            anchor_x: x,
            anchor_y: y,
            orig_start_sec,
            orig_end_sec,
        },
    };
    Some(drag)
}

pub(crate) fn drag_to(
    state: &mut EditorPilotState,
    original: &AxcutDocument,
    drag: &ActiveDrag,
    x: f32,
    sec_per_pixel: f64,
    duration: f64,
) {
    let delta = |origin: f32| f64::from(x - origin) * sec_per_pixel;
    match *drag {
        ActiveDrag::TimelinePillMove {
            ref id,
            kind: Kind::Audio,
            anchor_x,
            orig_start_sec: start,
            orig_end_sec: end,
            ..
        } => {
            let Some(orig_track) = original.audio_tracks.iter().find(|a| a.id == *id) else {
                return;
            };
            let len = (end - start).max(0.1);
            let max_start = (duration - len).max(0.0);
            let at = (start + delta(anchor_x)).clamp(0.0, max_start);
            if let Some(track) = state.doc.audio_tracks.iter_mut().find(|a| a.id == *id) {
                track.start_ms = at * 1000.0;
                track.end_ms = (at + len) * 1000.0;
                track.offset_ms = orig_track.offset_ms;
                track.source_start_sec = orig_track.source_start_sec;
                track.duration_sec = orig_track.duration_sec;
                state.scene_dirty = true;
                state.dirty = true;
            }
            return;
        }
        ActiveDrag::TimelinePillResizeLeft {
            ref id,
            kind: Kind::Audio,
            anchor_x,
            orig_start_sec: start,
            orig_end_sec: end,
        } => {
            let Some(orig_track) = original.audio_tracks.iter().find(|a| a.id == *id) else {
                return;
            };
            let orig_off_sec = (orig_track.offset_ms as f64) / 1000.0;
            let min_len = (end - start).min(0.2);
            let min_start = if orig_track.loop_enabled {
                0.0
            } else {
                (start - orig_off_sec).max(0.0)
            };
            let max_start = (end - min_len).max(min_start);
            let at = (start + delta(anchor_x)).clamp(min_start, max_start);
            let next_off_sec = (orig_off_sec + (at - start)).max(0.0);
            let next_off_ms = (next_off_sec * 1000.0).round() as u64;
            if let Some(track) = state.doc.audio_tracks.iter_mut().find(|a| a.id == *id) {
                track.start_ms = at * 1000.0;
                track.end_ms = end * 1000.0;
                track.offset_ms = next_off_ms;
                if orig_track.source_start_sec.is_some() {
                    track.source_start_sec = Some(next_off_sec);
                }
                track.duration_sec = orig_track.duration_sec;
                state.scene_dirty = true;
                state.dirty = true;
            }
            return;
        }
        ActiveDrag::TimelinePillResizeRight {
            ref id,
            kind: Kind::Audio,
            anchor_x,
            orig_start_sec: start,
            orig_end_sec: end,
        } => {
            let Some(orig_track) = original.audio_tracks.iter().find(|a| a.id == *id) else {
                return;
            };
            let orig_off_sec = (orig_track.offset_ms as f64) / 1000.0;
            let min_len = (end - start).min(0.2);
            let min_end = start + min_len;
            let timeline_cap = duration.max(end).max(min_end);
            let max_end = if !orig_track.loop_enabled && orig_track.duration_sec > 0.1 {
                let source_cap = start + (orig_track.duration_sec - orig_off_sec).max(min_len);
                source_cap.min(timeline_cap).max(min_end)
            } else {
                timeline_cap
            };
            let at = (end + delta(anchor_x)).clamp(min_end, max_end);
            if let Some(track) = state.doc.audio_tracks.iter_mut().find(|a| a.id == *id) {
                track.start_ms = start * 1000.0;
                track.end_ms = at * 1000.0;
                track.offset_ms = orig_track.offset_ms;
                track.source_start_sec = orig_track.source_start_sec;
                track.duration_sec = orig_track.duration_sec;
                state.scene_dirty = true;
                state.dirty = true;
            }
            return;
        }
        _ => {}
    }
    let (id, kind, start, end) = match *drag {
        ActiveDrag::TimelinePillMove {
            ref id,
            kind,
            anchor_x,
            orig_start_sec: start,
            orig_end_sec: end,
            ..
        } => {
            let len = end - start;
            let at = (start + delta(anchor_x)).clamp(0., (duration - len).max(0.));
            (id, kind, at, at + len)
        }
        ActiveDrag::TimelinePillResizeLeft {
            ref id,
            kind,
            anchor_x,
            orig_start_sec: start,
            orig_end_sec: end,
        } => {
            let min_len = (end - start).min(0.2);
            let at = (start + delta(anchor_x)).clamp(0., (end - min_len).max(0.));
            (id, kind, at, end)
        }
        ActiveDrag::TimelinePillResizeRight {
            ref id,
            kind,
            anchor_x,
            orig_start_sec: start,
            orig_end_sec: end,
        } => {
            let min_end = start + (end - start).min(0.2);
            let at = (end + delta(anchor_x)).clamp(min_end, duration.max(min_end));
            (id, kind, start, at)
        }
        _ => return,
    };
    move_pill(state, original, id, kind, start, end);
}

/// Only a deliberate body click opens the inspector. Resizes, even with no
/// movement, and lost capture must leave the active transcript unchanged.
pub(crate) fn activate_body_on_release(
    state: &mut EditorPilotState,
    original: &AxcutDocument,
    x: f32,
    y: f32,
) {
    let Some(ActiveDrag::TimelinePillMove {
        id,
        anchor_x,
        anchor_y,
        ..
    }) = &state.active_drag
    else {
        return;
    };
    if (x - anchor_x).abs() <= 2. && (y - anchor_y).abs() <= 2. && state.doc == *original {
        state.selected_id = Some(id.clone());
        state.inspector_open = true;
    }
}

/// Replace a whole visible run, retaining the original stacking order of
/// annotations. Never cascade into the next pill on a later drag event.
fn moved_regions<T: pills::EditableRegion>(
    src: &[T],
    clips: &[AxcutClip],
    id: &str,
    group: &Pill,
    span: SpanBounds,
) -> Vec<T> {
    let mut out = Vec::with_capacity(src.len());
    for r in src {
        if r.region_id() == group.ids[0] {
            let mut item = r.clone();
            item.set_id(id.to_owned());
            out.extend(pills::region_fragments(clips, &item, span));
        } else if !group.contains(r.region_id()) {
            out.push(r.clone());
        }
    }
    out
}

pub(crate) fn move_pill(
    state: &mut EditorPilotState,
    original: &AxcutDocument,
    id: &str,
    kind: Kind,
    start: f64,
    end: f64,
) {
    let groups = lane(original, kind);
    let Some(pill) = groups.iter().find(|p| p.contains(id)) else {
        return;
    };
    let clips = &original.timeline.clips;
    let limit = clips.last().map_or(0., |c| c.timeline_end_sec);
    let mut span = SpanBounds {
        start: start.max(0.),
        end: if kind == Kind::Audio {
            end
        } else {
            end.min(limit)
        },
    };
    if !matches!(kind, Kind::Annotation | Kind::Audio) {
        let walls: Vec<_> = groups
            .iter()
            .filter(|p| !p.contains(id))
            .map(|p| p.bounds)
            .collect();
        span = clamp_span_against_neighbours(span, &walls, pill.bounds);
    }
    if span.end <= span.start {
        return;
    }
    let doc = &mut state.doc;
    let unchanged =
        (pill.bounds.start - span.start).abs() < 1e-7 && (pill.bounds.end - span.end).abs() < 1e-7;
    if unchanged && doc == original {
        return;
    }
    match kind {
        Kind::Zoom => {
            doc.zoom_ranges = if unchanged {
                original.zoom_ranges.clone()
            } else {
                moved_regions(&original.zoom_ranges, clips, id, pill, span)
            };
        }
        Kind::Annotation => {
            doc.annotations = if unchanged {
                original.annotations.clone()
            } else {
                moved_regions(&original.annotations, clips, id, pill, span)
            };
        }
        Kind::Trim => {
            let Some(template) = original.timeline.trim_ranges.iter().find(|tr| tr.id == id) else {
                return;
            };
            doc.timeline
                .trim_ranges
                .clone_from(&original.timeline.trim_ranges);
            if !unchanged {
                let parts = pills::trim_fragments(clips, template, span);
                if parts.is_empty() {
                    return;
                }
                doc.timeline.trim_ranges.retain(|t| !pill.contains(&t.id));
                doc.timeline.trim_ranges.extend(parts);
            }
        }
        Kind::Speed => {
            doc.timeline
                .speed_ranges
                .clone_from(&original.timeline.speed_ranges);
            if !unchanged {
                let mut ids: Vec<_> = pill.ids.iter().filter_map(|s| speed_index(s)).collect();
                ids.sort_unstable();
                let Some((&idx, others)) = ids.split_first() else {
                    return;
                };
                for &i in others.iter().rev() {
                    doc.timeline.speed_ranges.remove(i);
                }
                let range = &mut doc.timeline.speed_ranges[idx];
                range.start_sec = span.start;
                range.end_sec = span.end;
                if selected(&pill.ids, state.selected_id.as_deref()) {
                    state.selected_id = Some(format!("speed_{idx}"));
                }
            }
            pills::sync_speed_cache(doc);
        }
        Kind::Audio => {
            if let Some(track) = doc.audio_tracks.iter_mut().find(|a| a.id == id) {
                track.start_ms = span.start * 1000.;
                track.end_ms = span.end * 1000.;
                if track.duration_sec <= 0.0 {
                    track.duration_sec = (span.end - span.start).max(0.1);
                }
            }
        }
        Kind::ShaderEffect => {
            if let Some(ranges) = doc.shader_effect_ranges.as_mut() {
                if let Some(range) = ranges.iter_mut().find(|r| r.id == id) {
                    range.start_ms = span.start * 1000.;
                    range.end_ms = span.end * 1000.;
                }
            }
        }
        Kind::Layout | Kind::Clip => return,
    }
    state.scene_dirty = true;
    state.dirty = true;
}

/// Copy the displayed duration. Anchor fields are replaced on paste, so the
/// clipboard does not depend on the continued existence of the source clips.
pub(crate) fn copy(doc: &AxcutDocument, id: &str) -> Option<(CopiedRegion, SpanBounds)> {
    if let Some(z) = doc.zoom_ranges.iter().find(|z| z.id == id) {
        let span = lookup(doc, id, Kind::Zoom)?;
        let mut copy = z.clone();
        copy.start_ms = span.start * 1000.;
        copy.end_ms = span.end * 1000.;
        Some((CopiedRegion::Zoom(copy), span))
    } else if let Some(a) = doc.annotations.iter().find(|a| a.id == id) {
        let span = lookup(doc, id, Kind::Annotation)?;
        let mut copy = a.clone();
        copy.start_ms = span.start * 1000.;
        copy.end_ms = span.end * 1000.;
        Some((CopiedRegion::Annotation(Box::new(copy)), span))
    } else if let Some(t) = doc.timeline.trim_ranges.iter().find(|t| t.id == id) {
        let span = lookup(doc, id, Kind::Trim)?;
        let mut copy = t.clone();
        copy.start_sec = span.start;
        copy.end_sec = span.end;
        Some((CopiedRegion::Trim(copy), span))
    } else {
        let idx = speed_index(id)?;
        let span = lookup(doc, id, Kind::Speed)?;
        let speed = AxcutRange {
            start_sec: span.start,
            end_sec: span.end,
            reason: doc.timeline.speed_ranges.get(idx)?.reason.clone(),
        };
        Some((CopiedRegion::Speed(speed), span))
    }
}

/// New regions stop at the end of the footage and may cross any number of seams.
pub(crate) fn paste(doc: &mut AxcutDocument, item: CopiedRegion, start: f64) -> Option<String> {
    let clips = &doc.timeline.clips;
    let limit = clips.last()?.timeline_end_sec;
    let span = |len: f64| SpanBounds {
        start,
        end: (start + len).min(limit),
    };
    if start >= limit {
        return None;
    }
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
            a.z_index = doc
                .annotations
                .iter()
                .map(|r| r.z_index)
                .max()
                .unwrap_or(0)
                .saturating_add(1);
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
        CopiedRegion::AudioTrack(_) | CopiedRegion::Clip(_) => None,
    }
}

/// Slice & resample an audio asset's waveform `peaks` according to the active pill's
/// `offset_ms`, visible `span_ms`, source `duration_sec`, and `loop_enabled` flag (`WIN-07`).
/// Ensures non-destructive left/right edge trimming and Alt+slip visually lock the waveform
/// to source media time instead of squashing or shifting the entire asset across the pill.
pub fn slice_audio_waveform_peaks(
    peaks: &[f32],
    offset_ms: u64,
    span_ms: f64,
    duration_sec: f64,
    loop_enabled: bool,
) -> Vec<f32> {
    let n = peaks.len();
    if n < 2 || duration_sec <= 0.01 {
        return peaks.to_vec();
    }
    let src_dur_ms = duration_sec * 1000.0;
    let span_ms = span_ms.max(10.0);
    let offset = offset_ms as f64;
    if !loop_enabled && offset <= 0.5 && (span_ms - src_dur_ms).abs() <= 1.0 {
        return peaks.to_vec();
    }
    let out_len = n.clamp(32, 256);
    let max_idx = (n - 1) as f64;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let t_ms = offset + (i as f64 / (out_len - 1) as f64) * span_ms;
        let sample_t = if loop_enabled {
            t_ms.rem_euclid(src_dur_ms)
        } else if t_ms < 0.0 || t_ms > src_dur_ms {
            out.push(0.0);
            continue;
        } else {
            t_ms
        };
        let pos = (sample_t / src_dur_ms).clamp(0.0, 1.0) * max_idx;
        let idx0 = (pos.floor() as usize).min(n - 1);
        let idx1 = (idx0 + 1).min(n - 1);
        let frac = (pos - idx0 as f64) as f32;
        out.push(peaks[idx0] * (1.0 - frac) + peaks[idx1] * frac);
    }
    out
}

#[cfg(test)]
mod tests;

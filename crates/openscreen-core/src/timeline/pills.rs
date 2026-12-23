//! Editing on the RAW ruler, preserving source anchors by clip occurrence.
//! A pill is a view, never an extra persisted group or a second set of times.
use super::*;
use crate::document::{
    AudioTrackKind, AxcutAnnotationRegion, AxcutAudioTrack, AxcutRange, AxcutShaderEffectRange, AxcutZoomRegion, LayoutRegion,
};

/// All four effect types have the same persisted fields, with clip/source as
/// the authority and startMs/endMs as the derived ruler cache.
pub trait EditableRegion: RulerRegion {
    const PREFIX: &'static str;
    const ANNOTATION: bool = false;
    fn set_id(&mut self, id: String);
    fn set_span(&mut self, clip: &AxcutClip, start: f64, end: f64);
    fn set_raw_ms(&mut self, start_ms: f64, end_ms: f64);
}

macro_rules! editable {
    ($ty:ty, $prefix:literal, $ann:literal) => {
        impl EditableRegion for $ty {
            const PREFIX: &'static str = $prefix;
            const ANNOTATION: bool = $ann;
            fn set_id(&mut self, id: String) {
                self.id = id;
            }
            fn set_span(&mut self, clip: &AxcutClip, start: f64, end: f64) {
                self.clip_id = Some(clip.id.clone());
                self.source_start_sec = Some(start);
                self.source_end_sec = Some(end);
                self.start_ms = (clip.timeline_start_sec + (start - clip.source_start_sec)) * 1000.;
                self.end_ms = (clip.timeline_start_sec + (end - clip.source_start_sec)) * 1000.;
            }
            fn set_raw_ms(&mut self, start_ms: f64, end_ms: f64) {
                self.start_ms = start_ms;
                self.end_ms = end_ms;
            }
        }
    };
}

editable!(AxcutZoomRegion, "zoom", false);
editable!(AxcutAnnotationRegion, "ann", true);
editable!(AxcutShaderEffectRange, "shader", false);
editable!(LayoutRegion, "layout", false);

macro_rules! ruler {
    ($ty:ty) => {
        impl RulerRegion for $ty {
            fn region_id(&self) -> &str {
                &self.id
            }
            fn start_ms(&self) -> f64 {
                self.start_ms
            }
            fn end_ms(&self) -> f64 {
                self.end_ms
            }
            fn clip_id(&self) -> Option<&str> {
                self.clip_id.as_deref()
            }
            fn source_start_sec(&self) -> Option<f64> {
                self.source_start_sec
            }
            fn source_end_sec(&self) -> Option<f64> {
                self.source_end_sec
            }
            fn identity_key(&self) -> String {
                // In particular, text with the same content but different style,
                // position, blur or stacking order must remain separate.
                serde_json::to_value(self)
                    .ok()
                    .and_then(|v| v.as_object().map(region_identity_key))
                    .unwrap_or_else(|| self.id.clone())
            }
        }
    };
}

ruler!(AxcutZoomRegion);
ruler!(AxcutAnnotationRegion);
ruler!(AxcutShaderEffectRange);

/// Clip-local intersections, excluding sub-millisecond rounding slivers at seams.
fn fragments(clips: &[AxcutClip], span: SpanBounds) -> Vec<ClipFragment> {
    let anchors: Vec<_> = clips.iter().map(ClipAnchorSpan::from).collect();
    ventilate_span_across_clips(span.start, span.end, &anchors)
        .into_iter()
        .filter(|f| !rounds_to_nothing(&anchors[f.clip_index], f))
        .collect()
}

pub fn region_fragments<T: EditableRegion>(
    clips: &[AxcutClip],
    region: &T,
    span: SpanBounds,
) -> Vec<T> {
    fragments(clips, span)
        .into_iter()
        .enumerate()
        .map(|(i, f)| {
            let c = &clips[f.clip_index];
            let mut r = region.clone();
            if i > 0 {
                r.set_id(next_unique_id(T::PREFIX));
            }
            r.set_span(
                c,
                c.source_start_sec + f.local_start_sec,
                c.source_start_sec + f.local_end_sec,
            );
            r
        })
        .collect()
}

pub fn trim_fragments(
    clips: &[AxcutClip],
    trim: &AxcutTrimRange,
    span: SpanBounds,
) -> Vec<AxcutTrimRange> {
    fragments(clips, span)
        .into_iter()
        .enumerate()
        .map(|(i, f)| {
            let c = &clips[f.clip_index];
            AxcutTrimRange {
                id: if i == 0 {
                    trim.id.clone()
                } else {
                    next_unique_id("trim")
                },
                clip_id: Some(c.id.clone()),
                asset_id: c.asset_id.clone(),
                start_sec: c.source_start_sec + f.local_start_sec,
                end_sec: c.source_start_sec + f.local_end_sec,
                ..trim.clone()
            }
        })
        .collect()
}

pub fn region_pills<T: EditableRegion>(regions: &[T]) -> Vec<RegionPill<T>> {
    coalesce_regions_for_ruler(
        regions,
        DEFAULT_COALESCE_EPSILON_SEC,
        RegionPillOptions {
            annotations: T::ANNOTATION,
        },
    )
}

pub fn trim_pills(doc: &AxcutDocument) -> Vec<CoalescedTrimGroup> {
    coalesced_trim_groups(
        &doc.timeline.trim_ranges,
        &doc.timeline.clips,
        DEFAULT_COALESCE_EPSILON_SEC,
    )
}

/// Regions that share a pill stay separate edits: the member drawn at `sec`,
/// or `id` itself when none is.
pub fn member_at(doc: &AxcutDocument, id: &str, sec: f64) -> String {
    let ms = sec * 1000.;
    let has = |ids: &[String]| ids.iter().any(|m| m == id);
    let find = |ids: &[String], hit: &dyn Fn(&str) -> bool| ids.iter().find(|m| hit(m)).cloned();
    let speeds = &doc.timeline.speed_ranges;
    let member = if let Some(p) = speed_pills(speeds).iter().find(|p| has(&p.ids)) {
        find(&p.ids, &|m| {
            let range = m.strip_prefix("speed_").and_then(|i| speeds.get(i.parse::<usize>().ok()?));
            range.is_some_and(|r| r.start_sec <= sec && sec < r.end_sec)
        })
    } else if let Some(p) = region_pills(&doc.zoom_ranges).iter().find(|p| has(&p.ids)) {
        find(&p.ids, &|m| {
            doc.zoom_ranges.iter().any(|z| z.id == m && z.start_ms <= ms && ms < z.end_ms)
        })
    } else {
        None
    };
    member.unwrap_or_else(|| id.to_owned())
}

/// AxcutRange has no persisted ID in v9. Keep the existing speed_N handles,
/// derived from the exact list used by the inspector and the audio clock.
pub fn speed_pills(ranges: &[AxcutRange]) -> Vec<MergedSpan> {
    let spans: Vec<_> = ranges
        .iter()
        .enumerate()
        .map(|(i, r)| IdentifiedSpan {
            id: format!("speed_{i}"),
            start: r.start_sec,
            end: r.end_sec,
            identity: crate::audio_live::parse_speed_multiplier(&r.reason).to_string(),
        })
        .collect();
    coalesce_by_identity(&spans, DEFAULT_COALESCE_EPSILON_SEC)
}

pub fn remove_trim_pill(doc: &mut AxcutDocument, id: &str) -> bool {
    let removed = resolve_trim_pill_ids(
        &doc.timeline.trim_ranges,
        &doc.timeline.clips,
        id,
        DEFAULT_COALESCE_EPSILON_SEC,
    );
    let mut next = doc.clone();
    let mut affected = std::collections::BTreeSet::new();
    next.timeline.trim_ranges.retain(|t| {
        if !removed.contains(&t.id) {
            return true;
        }
        if let Some(id) = &t.clip_id {
            affected.insert(id.clone());
        }
        false
    });
    if next.timeline.trim_ranges.len() == doc.timeline.trim_ranges.len() {
        return false;
    }
    for clip_id in affected {
        if crate::narration::rejoin_word_fragments(&mut next, &clip_id).is_err() {
            return false;
        }
    }
    *doc = next;
    true
}

pub fn remove_region_pill<T: EditableRegion>(regions: &mut Vec<T>, id: &str) -> bool {
    let old_len = regions.len();
    *regions = drop_pill_by_id(
        regions,
        id,
        RegionPillOptions {
            annotations: T::ANNOTATION,
        },
    );
    old_len != regions.len()
}

/// Replace the coalesced ruler pill containing `id` with canonical source-anchored
/// fragments covering `span` (RAW timeline seconds), preserving stacking order and
/// every non-positional region property. When `clamp_neighbours` is true, the target
/// span is clamped against neighbouring pills on the same lane so regions never overlap.
/// Returns the primary surviving region ID.
pub fn replace_region<T: EditableRegion>(
    regions: &mut Vec<T>,
    clips: &[AxcutClip],
    id: &str,
    span: SpanBounds,
    clamp_neighbours: bool,
) -> anyhow::Result<String> {
    if !span.start.is_finite()
        || !span.end.is_finite()
        || span.start < 0.0
        || span.end <= span.start
    {
        anyhow::bail!("invalid region span [{}, {}]", span.start, span.end);
    }
    let groups = region_pills(regions);
    let Some(pill) = groups.iter().find(|p| p.ids.iter().any(|x| x == id)) else {
        anyhow::bail!("region `{id}` not found");
    };
    let total_dur = total_virtual_duration(clips);
    let mut target = SpanBounds {
        start: span.start.max(0.0),
        end: if total_dur > 0.0 {
            span.end.min(total_dur)
        } else {
            span.end
        },
    };
    if clamp_neighbours {
        let walls: Vec<SpanBounds> = groups
            .iter()
            .filter(|p| !p.ids.iter().any(|x| x == id))
            .map(|p| SpanBounds {
                start: p.start,
                end: p.end,
            })
            .collect();
        target = clamp_span_against_neighbours(
            target,
            &walls,
            SpanBounds {
                start: pill.start,
                end: pill.end,
            },
        );
    }
    if target.end <= target.start {
        anyhow::bail!(
            "region span [{:.3}, {:.3}] collapsed against bounds or neighbour",
            span.start,
            span.end
        );
    }

    let pill_ids: HashSet<String> = pill.ids.iter().cloned().collect();
    let anchor_id = pill.ids[0].clone();
    let mut template = pill.member.clone();
    template.set_id(id.to_owned());

    let parts = region_fragments(clips, &template, target);
    if total_dur > 0.0 && parts.is_empty() {
        anyhow::bail!(
            "region span [{:.3}, {:.3}] covers no playable clip",
            target.start,
            target.end
        );
    }
    let replacement = if parts.is_empty() {
        template.set_raw_ms(target.start * 1000.0, target.end * 1000.0);
        vec![template]
    } else {
        parts
    };
    let primary_id = replacement[0].region_id().to_owned();

    let old = std::mem::take(regions);
    let mut pending = Some(replacement);
    for r in old {
        if r.region_id() == anchor_id {
            if let Some(rep) = pending.take() {
                regions.extend(rep);
            }
        } else if !pill_ids.contains(r.region_id()) {
            regions.push(r);
        }
    }
    Ok(primary_id)
}

/// Anchor legacy or programmatically created RAW regions BEFORE the clip list
/// changes. Never overwrite a complete source anchor with stale ruler times.
fn prepare<T: EditableRegion>(regions: &mut Vec<T>, clips: &[AxcutClip]) {
    let anchored = |r: &T| {
        r.clip_id().is_some() && r.source_start_sec().is_some() && r.source_end_sec().is_some()
    };
    if regions.iter().all(anchored) {
        return;
    }
    let old = std::mem::take(regions);
    for r in old {
        if !anchored(&r) {
            let parts = region_fragments(
                clips,
                &r,
                SpanBounds {
                    start: r.start_ms() / 1000.,
                    end: r.end_ms() / 1000.,
                },
            );
            if !parts.is_empty() {
                regions.extend(parts);
                continue;
            }
        }
        // Unprobed media has no extent yet. Preserve it until it can be anchored.
        regions.push(r);
    }
}

pub fn prepare_clip_edit(doc: &mut AxcutDocument) {
    // Pre-v9 cuts can be stored once per source. Expand once so the visible
    // occurrences match playback and can subsequently be moved independently.
    let unscoped: HashSet<_> = doc
        .timeline
        .trim_ranges
        .iter()
        .filter(|t| t.clip_id.is_none())
        .map(|t| t.asset_id.clone())
        .collect();
    for asset in unscoped {
        scope_asset_trims(doc, &asset);
    }
    let clips = &doc.timeline.clips;
    prepare(&mut doc.zoom_ranges, clips);
    prepare(&mut doc.annotations, clips);
    if let Some(items) = &mut doc.layout_regions {
        prepare(items, clips);
    }
    if let Some(items) = &mut doc.shader_effect_ranges {
        prepare(items, clips);
    }
    if doc.timeline.speed_ranges.is_empty() {
        doc.timeline.speed_ranges = crate::audio_live::doc_speed_spans(doc)
            .into_iter()
            .map(|sp| AxcutRange {
                start_sec: sp.start_sec,
                end_sec: sp.end_sec,
                reason: format!("{}×", sp.speed),
            })
            .collect();
    }
}

pub fn rederive_region_times(doc: &mut AxcutDocument) {
    fn sync<T: EditableRegion>(items: &mut Vec<T>, clips: &HashMap<&str, &AxcutClip>) {
        items.retain_mut(|r| {
            let (Some(cid), Some(start), Some(end)) =
                (r.clip_id(), r.source_start_sec(), r.source_end_sec())
            else {
                return true;
            };
            let Some(clip) = clips.get(cid) else {
                return false;
            };
            let a = start.max(clip.source_start_sec);
            let b = end.min(clip.resolved_source_end_sec());
            if b <= a {
                return false;
            }
            r.set_span(clip, a, b);
            true
        });
    }
    let clips: HashMap<_, _> = doc
        .timeline
        .clips
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    sync(&mut doc.zoom_ranges, &clips);
    sync(&mut doc.annotations, &clips);
    if let Some(items) = &mut doc.layout_regions {
        sync(items, &clips);
    }
    if let Some(items) = &mut doc.shader_effect_ranges {
        sync(items, &clips);
    }
}

/// Range-only lanes are encoded on the raw ruler. Intersect BEFORE the move,
/// follow the same occurrence through source time, then write the new ruler.
/// Imported audio follows through `follow_clips`, which commands call themselves.
pub fn reanchor_clip_links(doc: &mut AxcutDocument, previous: &[AxcutClip]) {
    reanchor_narration(doc, previous);
    rederive_region_times(doc);
    let clips = &doc.timeline.clips;
    let old: HashMap<_, _> = previous.iter().map(|c| (c.id.as_str(), c)).collect();
    for (ranges, mutes) in [
        (&mut doc.timeline.speed_ranges, false),
        (&mut doc.timeline.caption_ranges, false),
        (&mut doc.timeline.mute_ranges, true),
    ] {
        let original = std::mem::take(ranges);
        for r in original {
            if mutes && r.reason == "narration" {
                ranges.push(r);
                continue;
            }
            for c in clips {
                let Some(before) = old.get(c.id.as_str()) else {
                    continue;
                };
                let offset = before.source_start_sec - before.timeline_start_sec;
                let start = (r.start_sec + offset)
                    .max(before.source_start_sec)
                    .max(c.source_start_sec);
                let end = (r.end_sec + offset)
                    .min(before.resolved_source_end_sec())
                    .min(c.resolved_source_end_sec());
                if end > start + 1e-7 {
                    ranges.push(AxcutRange {
                        start_sec: c.timeline_start_sec + (start - c.source_start_sec),
                        end_sec: c.timeline_start_sec + (end - c.source_start_sec),
                        reason: r.reason.clone(),
                    });
                }
            }
        }
    }
    sync_speed_cache(doc);
}

/// Keep imported audio over the picture it was placed on when `before` becomes `after`.
/// A sound that fits inside one clip moves, and goes, with that clip. A longer bed plays
/// across clips: it follows the clip it starts on, but stays put when clips swap places.
pub fn follow_clips(
    tracks: &mut Vec<AxcutAudioTrack>,
    before: &[AxcutClip],
    after: &[AxcutClip],
    reordered: bool,
) {
    const EPS_MS: f64 = 1.;
    // Projects from 2.5 store one bed as a fragment per clip, sharing a track id.
    let group = |t: &AxcutAudioTrack| t.track_id.clone().unwrap_or_else(|| t.id.clone());
    let mut spans: HashMap<String, (f64, f64)> = HashMap::new();
    for t in tracks.iter().filter(|t| t.kind != AudioTrackKind::Voiceover) {
        let span = spans.entry(group(t)).or_insert((t.start_ms, t.end_ms));
        *span = (span.0.min(t.start_ms), span.1.max(t.end_ms));
    }
    tracks.retain_mut(|t| {
        let Some(&(start, end)) = spans.get(&group(t)) else {
            return true;
        };
        // `before` may already be in its new order, still carrying the old times.
        let Some(host) = before
            .iter()
            .filter(|c| start >= c.timeline_start_sec * 1000. - EPS_MS)
            .max_by(|a, b| a.timeline_start_sec.total_cmp(&b.timeline_start_sec))
        else {
            return true;
        };
        let inside = end <= host.timeline_end_sec * 1000. + EPS_MS;
        if !inside && reordered {
            return true;
        }
        let shift = match after.iter().find(|c| c.id == host.id) {
            Some(now) => {
                let source = host.source_start_sec + start / 1000. - host.timeline_start_sec;
                let kept = source.clamp(
                    now.source_start_sec,
                    now.resolved_source_end_sec().max(now.source_start_sec),
                );
                (now.timeline_start_sec + kept - now.source_start_sec) * 1000. - start
            }
            None if inside => return false,
            None => host.timeline_start_sec * 1000. - start,
        };
        t.start_ms = (t.start_ms + shift).max(0.);
        t.end_ms = (t.end_ms + shift).max(t.start_ms);
        true
    });
}

/// A compatibility view only. In particular removing the last speed must
/// clear the old fallback, otherwise the compositor resurrects it.
pub fn sync_speed_cache(doc: &mut AxcutDocument) {
    if doc.timeline.speed_ranges.is_empty() {
        if let Some(editor) = doc.legacy_editor.as_mut().and_then(Value::as_object_mut) {
            editor.remove("speedRegions");
        }
        return;
    }
    let mut list = Vec::new();
    for (i, r) in doc.timeline.speed_ranges.iter().enumerate() {
        let speed = crate::audio_live::parse_speed_multiplier(&r.reason);
        for f in fragments(
            &doc.timeline.clips,
            SpanBounds {
                start: r.start_sec,
                end: r.end_sec,
            },
        ) {
            let c = &doc.timeline.clips[f.clip_index];
            list.push(serde_json::json!({
                "id":format!("speed_{i}_{}",f.clip_index), "clipId":c.id,
                "sourceStartSec":c.source_start_sec+f.local_start_sec,
                "sourceEndSec":c.source_start_sec+f.local_end_sec,
                "startMs":(c.timeline_start_sec+f.local_start_sec)*1000.,
                "endMs":(c.timeline_start_sec+f.local_end_sec)*1000.,
                "speed":speed
            }));
        }
    }
    if let Some(editor) = doc
        .legacy_editor
        .get_or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
    {
        editor.insert("speedRegions".into(), Value::Array(list));
    }
}

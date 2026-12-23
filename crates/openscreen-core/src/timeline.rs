//! Timeline coordinate model — `RAW virtual` <-> `SOURCE` <-> `COMPRESSED`.
//!
//! Mirrors:
//! - `src/lib/ai-edition/timeline/intervals.ts`
//! - `src/lib/ai-edition/timeline/region-ventilation.ts`
//! - `src/lib/ai-edition/timeline/trim-mapping.ts`
//! - `src/lib/ai-edition/timeline/virtual-preview.ts`
//! - `src/lib/ai-edition/timeline/programme-time.ts`
//! - `src/lib/ai-edition/timeline/timelineMap.ts`
//! - `src/lib/ai-edition/document/timeline.ts` (`resolvePlaybackSegments`, `resequenceClips`)
//! - `technical-documentation/architecture/timeline-model.md`

pub mod pills;

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Map, Value};

use crate::document::{AudioTrackKind, AxcutClip, AxcutDocument, AxcutTranscript, AxcutTrimRange};
use crate::store::next_unique_id;

/// ~1 frame @ 30fps margin before segment/clip EOF so decoders never seek past EOF.
pub const NATIVE_EOF_MARGIN_SEC: f64 = 0.033;

/// Same bounds as SETTING_BOUNDS.playbackSpeed in the 2.5 editor.
/// Imported speed regions retain their source precision.
pub const MIN_PLAYBACK_SPEED: f64 = 0.25;
pub const MAX_PLAYBACK_SPEED: f64 = 16.0;

pub fn clamp_playback_speed(speed: f64) -> f64 {
    speed.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
}

/// Default adjacency tolerance (1 ms) when coalescing touching ruler pills.
pub const DEFAULT_COALESCE_EPSILON_SEC: f64 = 0.001;

const NON_IDENTITY_FIELDS: &[&str] = &[
    "id",
    "clipId",
    "assetId",
    "sourceStartSec",
    "sourceEndSec",
    "startMs",
    "endMs",
    "startSec",
    "endSec",
    "reason",
    "origin",
    "source",
    "annotationSource",
    "groupId",
];

// ---------------------------------------------------------------------------
// Intervals & basic clip spans
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    pub start_sec: f64,
    pub end_sec: f64,
}

/// `intervals` minus `cut`. An interval straddling `cut` splits in two; one wholly
/// inside it disappears. Order of surviving pieces is preserved.
pub fn subtract_interval(intervals: &[Interval], cut: Interval) -> Vec<Interval> {
    let mut output = Vec::with_capacity(intervals.len());
    for &iv in intervals {
        if cut.end_sec <= iv.start_sec || cut.start_sec >= iv.end_sec {
            output.push(iv);
            continue;
        }
        if cut.start_sec > iv.start_sec {
            output.push(Interval {
                start_sec: iv.start_sec,
                end_sec: cut.start_sec,
            });
        }
        if cut.end_sec < iv.end_sec {
            output.push(Interval {
                start_sec: cut.end_sec,
                end_sec: iv.end_sec,
            });
        }
    }
    output
}

/// Lightweight clip span used by both typed `AxcutClip` operations and raw JSON migrations.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipAnchorSpan {
    pub id: String,
    pub asset_id: String,
    pub source_start_sec: f64,
    pub source_end_sec: Option<f64>,
    pub timeline_start_sec: f64,
    pub timeline_end_sec: f64,
}

impl From<&AxcutClip> for ClipAnchorSpan {
    fn from(c: &AxcutClip) -> Self {
        Self {
            id: c.id.clone(),
            asset_id: c.asset_id.clone(),
            source_start_sec: c.source_start_sec,
            source_end_sec: c.source_end_sec,
            timeline_start_sec: c.timeline_start_sec,
            timeline_end_sec: c.timeline_end_sec,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClipFragment {
    pub clip_id: String,
    pub clip_index: usize,
    pub local_start_sec: f64,
    pub local_end_sec: f64,
}

/// Decompose a RAW-virtual span into clip-local offsets across `clips`.
pub fn ventilate_span_across_clips(
    start_sec: f64,
    end_sec: f64,
    clips: &[ClipAnchorSpan],
) -> Vec<ClipFragment> {
    let lo = start_sec.min(end_sec);
    let hi = start_sec.max(end_sec);
    let mut out = Vec::new();
    for (clip_index, c) in clips.iter().enumerate() {
        let s = lo.max(c.timeline_start_sec);
        let e = hi.min(c.timeline_end_sec);
        if e > s {
            out.push(ClipFragment {
                clip_id: c.id.clone(),
                clip_index,
                local_start_sec: s - c.timeline_start_sec,
                local_end_sec: e - c.timeline_start_sec,
            });
        }
    }
    out
}

fn rounds_to_nothing(clip: &ClipAnchorSpan, fragment: &ClipFragment) -> bool {
    let ms = |local_sec: f64| ((clip.timeline_start_sec + local_sec) * 1000.0).round() as i64;
    ms(fragment.local_end_sec) <= ms(fragment.local_start_sec)
}

/// Anchor raw JSON regions onto clips (`v4 -> v5` migration and `replacePillSpan` backend).
/// Regions covering no clip (or un-anchorable on an unprobed timeline) pass through unchanged.
pub fn anchor_json_regions_with_derived_ms<F>(
    regions: Vec<Value>,
    clips: &[ClipAnchorSpan],
    make_id: &mut F,
) -> Vec<Value>
where
    F: FnMut() -> String,
{
    let by_id: HashMap<&str, &ClipAnchorSpan> =
        clips.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut out = Vec::new();

    for region in regions {
        let Some(obj) = region.as_object() else {
            out.push(region);
            continue;
        };
        let (Some(orig_id), Some(start_ms), Some(end_ms)) = (
            obj.get("id").and_then(Value::as_str),
            obj.get("startMs").and_then(Value::as_f64),
            obj.get("endMs").and_then(Value::as_f64),
        ) else {
            out.push(region);
            continue;
        };

        let frags: Vec<ClipFragment> =
            ventilate_span_across_clips(start_ms / 1000.0, end_ms / 1000.0, clips)
                .into_iter()
                .filter(|f| {
                    by_id
                        .get(f.clip_id.as_str())
                        .is_some_and(|clip| !rounds_to_nothing(clip, f))
                })
                .collect();

        if frags.is_empty() {
            out.push(region);
            continue;
        }

        for (i, frag) in frags.into_iter().enumerate() {
            let Some(clip) = by_id.get(frag.clip_id.as_str()) else {
                continue;
            };
            let source_start_sec = clip.source_start_sec + frag.local_start_sec;
            let source_end_sec = clip.source_start_sec + frag.local_end_sec;
            let raw_start_sec = clip.timeline_start_sec + (source_start_sec - clip.source_start_sec);
            let raw_end_sec = clip.timeline_start_sec + (source_end_sec - clip.source_start_sec);

            let mut next = obj.clone();
            next.remove("groupId");
            next.insert(
                "id".to_owned(),
                Value::String(if i == 0 {
                    orig_id.to_owned()
                } else {
                    make_id()
                }),
            );
            next.insert("clipId".to_owned(), Value::String(clip.id.clone()));
            next.insert("sourceStartSec".to_owned(), Value::from(source_start_sec));
            next.insert("sourceEndSec".to_owned(), Value::from(source_end_sec));
            next.insert(
                "startMs".to_owned(),
                Value::from((raw_start_sec * 1000.0).round()),
            );
            next.insert(
                "endMs".to_owned(),
                Value::from((raw_end_sec * 1000.0).round()),
            );
            out.push(Value::Object(next));
        }
    }

    out
}

/// Forward map from a clip-anchored fragment to its current RAW ruler span in seconds.
pub fn anchored_to_raw_span_sec(
    clip_id: &str,
    source_start_sec: f64,
    source_end_sec: f64,
    clips: &[AxcutClip],
) -> Option<Interval> {
    let clip = clips.iter().find(|c| c.id == clip_id)?;
    Some(Interval {
        start_sec: clip.timeline_start_sec + (source_start_sec - clip.source_start_sec),
        end_sec: clip.timeline_start_sec + (source_end_sec - clip.source_start_sec),
    })
}

// ---------------------------------------------------------------------------
// Trim mapping & playback segment resolution
// ---------------------------------------------------------------------------

/// Single source of truth for "does this trim belong to this clip?" (`trim-mapping.ts`).
pub fn trim_applies_to_clip(trim: &AxcutTrimRange, clip: &AxcutClip) -> bool {
    if let Some(ref trim_clip_id) = trim.clip_id {
        return trim_clip_id == &clip.id;
    }
    trim.asset_id == clip.asset_id
}

/// Older projects can carry one source-wide cut. As soon as an occurrence is
/// edited, give each intersection its own ruler pill and independently restorable ID.
pub fn scope_asset_trims(doc: &mut AxcutDocument, asset_id: &str) {
    let mut additional = Vec::new();
    for trim in &mut doc.timeline.trim_ranges {
        if trim.clip_id.is_some() || trim.asset_id != asset_id {
            continue;
        }
        let original = trim.clone();
        for clip in doc.timeline.clips.iter().filter(|c| c.asset_id == asset_id) {
            let a = original.start_sec.max(clip.source_start_sec);
            let b = original.end_sec.min(clip.resolved_source_end_sec());
            if a >= b {
                continue;
            }
            if trim.clip_id.is_none() {
                trim.clip_id = Some(clip.id.clone());
                trim.start_sec = a;
                trim.end_sec = b;
            } else {
                additional.push(AxcutTrimRange {
                    id: next_unique_id("trim"),
                    clip_id: Some(clip.id.clone()),
                    start_sec: a,
                    end_sec: b,
                    ..original.clone()
                });
            }
        }
    }
    doc.timeline.trim_ranges.extend(additional);
}

/// Add the entire source, not a copy of an edited occurrence. The media
/// library and new recordings use the raw end even when the tail is trimmed.
pub fn append_video_asset(doc: &mut AxcutDocument, asset_id: &str) -> Option<String> {
    use crate::document::{AssetKind, RegionOrigin};

    let asset = doc
        .assets
        .iter()
        .find(|a| a.id == asset_id && a.kind == AssetKind::Video)?;
    let duration = asset
        .duration_sec
        .filter(|t| t.is_finite() && *t > 0.0)
        .unwrap_or(6.0);
    let start = crate::audio_live::raw_timeline_duration_sec(doc);
    let id = next_unique_id("clip");
    let mut clip = AxcutClip {
        id: id.clone(),
        asset_id: asset.id.clone(),
        source_start_sec: 0.0,
        source_end_sec: Some(duration),
        timeline_start_sec: start,
        timeline_end_sec: start + duration,
        word_refs: Vec::new(),
        origin: RegionOrigin::User,
        reason: asset.label.clone(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
        sound: None,
    };
    if let Some(tr) = doc
        .transcripts
        .iter()
        .chain(doc.transcript.iter())
        .find(|tr| tr.asset_id == asset_id)
    {
        sync_clip_words(&mut clip, tr);
    }
    scope_asset_trims(doc, asset_id);
    if doc.project.primary_asset_id.is_none() {
        doc.project.primary_asset_id = Some(asset_id.to_owned());
    }
    doc.timeline.clips.push(clip);
    Some(id)
}

/// Keep both halves in the transcript. Each occurrence only references the
/// words in its half-open source window, including after a nested hold.
pub fn sync_clip_words(clip: &mut AxcutClip, tr: &AxcutTranscript) {
    let start = clip.source_start_sec;
    let end = clip.resolved_source_end_sec();
    let words = tr.words.iter().filter(|w| {
        let mid = 0.5 * (w.start_sec + w.end_sec);
        start <= mid && mid < end
    });
    clip.word_refs = words.clone().map(|w| w.id.clone()).collect();
    if let Some(meta) = &mut clip.inserted_speech {
        meta.text.clear();
        let mut previous = None;
        for word in words {
            word.append_text(&mut meta.text, previous);
            previous = Some(word);
        }
    }
}

/// Re-project narration when the same occurrences move or change source bounds.
/// A raw mute can cross a clip boundary, so intersect with the old window for
/// each occurrence before moving it. An unrelated copy may share the same video.
pub fn reanchor_narration(doc: &mut AxcutDocument, previous: &[AxcutClip]) {
    let old: HashMap<_, _> = previous.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut mutes = Vec::new();
    for clip in &mut doc.timeline.clips {
        let Some(before) = old.get(clip.id.as_str()) else {
            continue;
        };
        let old_zero = before.timeline_start_sec - before.source_start_sec;
        let new_zero = clip.timeline_start_sec - clip.source_start_sec;
        let start = before.source_start_sec.max(clip.source_start_sec);
        let end = before.resolved_source_end_sec().min(clip.resolved_source_end_sec());
        if clip.source_start_sec != before.source_start_sec
            || clip.resolved_source_end_sec() != before.resolved_source_end_sec()
        {
            if let Some(tr) = doc.transcripts.iter().find(|t| t.asset_id == clip.asset_id) {
                sync_clip_words(clip, tr);
            }
        }
        for mute in doc.timeline.mute_ranges.iter().filter(|r| r.reason == "narration") {
            let a = (mute.start_sec - old_zero).max(start);
            let b = (mute.end_sec - old_zero).min(end);
            if b > a + 1e-7 {
                let mut moved = mute.clone();
                moved.start_sec = new_zero + a;
                moved.end_sec = new_zero + b;
                mutes.push(moved);
            }
        }
        doc.audio_tracks.retain_mut(|take| {
            if take.kind != AudioTrackKind::Voiceover || take.clip_id.as_ref() != Some(&clip.id) {
                return true;
            }
            let at = take.start_ms / 1000. - old_zero;
            let a = at.max(start);
            let b = (take.end_ms / 1000. - old_zero).min(end);
            if b <= a + 1e-7 {
                return false;
            }
            take.start_ms = (new_zero + a) * 1000.;
            take.end_ms = (new_zero + b) * 1000.;
            if crate::audio_live::is_narration(take) {
                take.source_start_sec = Some(a);
                take.source_end_sec = Some(b);
            }
            take.offset_ms = take.offset_ms.saturating_add(((a - at) * 1000.).round() as u64);
            true
        });
    }
    doc.timeline.mute_ranges.retain(|r| r.reason != "narration");
    doc.timeline.mute_ranges.extend(mutes);
}

/// Shared by the timeline split command and by transcript insertions. Region
/// times remain on the pre-insertion ruler until the caller applies the ripple.
pub fn split_clip_links(
    doc: &mut AxcutDocument,
    left_id: &str,
    right_id: &str,
    split_src: f64,
    split_raw: f64,
) {
    let split_ms = split_raw * 1000.;
    // An insertion can split a silent interval. Keep recovery local to each
    // side, just like live words and their takes.
    let mut right_words = Vec::new();
    doc.timeline.erased_narration.retain_mut(|e| {
        if e.clip_id != left_id || e.word.end_sec <= split_src {
            return true;
        }
        let mut right = e.clone();
        right.clip_id = right_id.to_owned();
        right.word.start_sec = split_src.max(e.word.start_sec);
        right_words.push(right);
        e.word.end_sec = split_src;
        e.word.start_sec < split_src
    });
    doc.timeline.erased_narration.extend(right_words);
    if let Some(host) = doc.timeline.clips.iter().find(|c| c.id == left_id) {
        let asset_id = host.asset_id.clone();
        scope_asset_trims(doc, &asset_id);
    }
    for clip in &mut doc.timeline.clips {
        if clip.id == left_id || clip.id == right_id {
            if let Some(tr) = doc.transcripts.iter().find(|t| t.asset_id == clip.asset_id) {
                sync_clip_words(clip, tr);
            }
        }
    }
    let mut trims = Vec::new();
    for t in &mut doc.timeline.trim_ranges {
        if t.clip_id.as_deref() != Some(left_id) {
            continue;
        }
        if t.start_sec >= split_src {
            t.clip_id = Some(right_id.to_owned());
        } else if t.end_sec > split_src {
            trims.push(AxcutTrimRange {
                id: next_unique_id("trim"),
                clip_id: Some(right_id.to_owned()),
                start_sec: split_src,
                ..t.clone()
            });
            t.end_sec = split_src;
        }
    }
    doc.timeline.trim_ranges.extend(trims);

    // The four typed region lists use identical source anchors and ruler fields.
    macro_rules! split_regions {
        ($items:expr, $prefix:literal) => {{
            let items = $items;
            let mut tails = Vec::new();
            for item in items.iter_mut() {
                if item.clip_id.as_deref() != Some(left_id) {
                    continue;
                }
                let Some((a, b)) = item.source_start_sec.zip(item.source_end_sec) else {
                    continue;
                };
                if a >= split_src {
                    item.clip_id = Some(right_id.to_owned());
                } else if b > split_src {
                    let mut right = item.clone();
                    right.id = next_unique_id($prefix);
                    right.clip_id = Some(right_id.to_owned());
                    right.source_start_sec = Some(split_src);
                    right.start_ms = split_ms;
                    item.source_end_sec = Some(split_src);
                    item.end_ms = split_ms;
                    tails.push(right);
                }
            }
            items.extend(tails);
        }};
    }
    split_regions!(&mut doc.zoom_ranges, "zoom");
    split_regions!(&mut doc.annotations, "ann");
    if let Some(layouts) = &mut doc.layout_regions {
        split_regions!(layouts, "layout");
    }
    if let Some(effects) = &mut doc.shader_effect_ranges {
        split_regions!(effects, "shader");
    }

    let mut tails = Vec::new();
    for take in &mut doc.audio_tracks {
        if take.kind != AudioTrackKind::Voiceover || take.clip_id.as_deref() != Some(left_id) {
            continue;
        }
        if take.start_ms >= split_ms - 1e-4 {
            take.clip_id = Some(right_id.to_owned());
        } else if take.end_ms > split_ms + 1e-4 {
            let elapsed_ms = split_ms - take.start_ms;
            let at = take.source_start_sec.unwrap_or(take.offset_ms as f64 / 1000.)
                + elapsed_ms / 1000.;
            let mut right = take.clone();
            right.id = next_unique_id("voiceover");
            right.clip_id = Some(right_id.to_owned());
            right.start_ms = split_ms;
            right.source_start_sec = Some(at);
            right.offset_ms = right.offset_ms.saturating_add(elapsed_ms.round() as u64);
            take.end_ms = split_ms;
            take.source_end_sec = Some(at);
            tails.push(right);
        }
    }
    doc.audio_tracks.extend(tails);
}

/// Map a source-time trim to its RAW timeline span through the carrying clip.
pub fn trim_to_timeline_span(trim: &AxcutTrimRange, clips: &[AxcutClip]) -> Option<Interval> {
    for c in clips {
        if !trim_applies_to_clip(trim, c) {
            continue;
        }
        let src_end = c.resolved_source_end_sec();
        let carries = if trim.clip_id.is_some() {
            trim.end_sec > c.source_start_sec && trim.start_sec < src_end
        } else {
            trim.start_sec >= c.source_start_sec && trim.start_sec <= src_end
        };
        if carries {
            let map = |s: f64| {
                c.timeline_start_sec
                    + (s.max(c.source_start_sec).min(src_end) - c.source_start_sec)
            };
            return Some(Interval {
                start_sec: map(trim.start_sec),
                end_sec: map(trim.end_sec),
            });
        }
    }
    None
}

/// Lay clips back-to-back from t = 0, preserving each clip's length.
pub fn resequence_clips(clips: &[AxcutClip]) -> Vec<AxcutClip> {
    let mut cursor = 0.0;
    clips
        .iter()
        .map(|c| {
            let timeline_len = c.timeline_end_sec - c.timeline_start_sec;
            let source_len = c.resolved_source_end_sec() - c.source_start_sec;
            let len = (if timeline_len > 0.0 {
                timeline_len
            } else {
                source_len
            })
            .max(0.001);
            let mut next = c.clone();
            next.timeline_start_sec = cursor;
            next.timeline_end_sec = cursor + len;
            cursor += len;
            next
        })
        .collect()
}

/// Build the trim-COMPRESSED playback segment list (`resolvePlaybackSegments` in TS).
pub fn resolve_playback_segments(
    clips: &[AxcutClip],
    trim_ranges: &[AxcutTrimRange],
) -> Vec<AxcutClip> {
    let mut ordered = clips.to_vec();
    ordered.sort_by(|a, b| a.timeline_start_sec.total_cmp(&b.timeline_start_sec));

    let mut result = Vec::new();
    let mut timeline_cursor = 0.0;

    for clip in ordered {
        let source_end = clip.resolved_source_end_sec();
        if source_end <= clip.source_start_sec {
            let dur = clip.timeline_end_sec - clip.timeline_start_sec;
            let mut seg = clip.clone();
            seg.timeline_start_sec = timeline_cursor;
            seg.timeline_end_sec = timeline_cursor + dur;
            result.push(seg);
            timeline_cursor += dur;
            continue;
        }

        let mut kept = vec![Interval {
            start_sec: clip.source_start_sec,
            end_sec: source_end,
        }];
        for trim in trim_ranges {
            if !trim_applies_to_clip(trim, &clip) {
                continue;
            }
            kept = subtract_interval(
                &kept,
                Interval {
                    start_sec: trim.start_sec,
                    end_sec: trim.end_sec,
                },
            );
        }

        let pieces: Vec<Interval> = kept
            .into_iter()
            .filter(|piece| piece.end_sec > piece.start_sec)
            .collect();
        let piece_count = pieces.len();
        for (i, piece) in pieces.into_iter().enumerate() {
            let dur = piece.end_sec - piece.start_sec;
            let mut seg = clip.clone();
            seg.id = if piece_count == 1 {
                clip.id.clone()
            } else {
                format!("{}_seg{}", clip.id, i + 1)
            };
            seg.source_start_sec = piece.start_sec;
            seg.source_end_sec = Some(piece.end_sec);
            seg.timeline_start_sec = timeline_cursor;
            seg.timeline_end_sec = timeline_cursor + dur;
            result.push(seg);
            timeline_cursor += dur;
        }
    }

    result
}

// ---------------------------------------------------------------------------
// Programme-time projection (`programme-time.ts` + `document/timeline.ts`)
// ---------------------------------------------------------------------------

/// Speed region span on the RAW ruler (seconds) with a positive playback multiplier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeedSpan {
    pub start_sec: f64,
    pub end_sec: f64,
    pub speed: f64,
}

/// Every stretch of the RAW ruler that survives `trim_ranges`, in playback order
/// (`keptRawSpans` in `src/lib/ai-edition/timeline/programme-time.ts`).
pub fn kept_raw_spans(clips: &[AxcutClip], trim_ranges: &[AxcutTrimRange]) -> Vec<Interval> {
    let mut ordered = clips.to_vec();
    ordered.sort_by(|a, b| a.timeline_start_sec.total_cmp(&b.timeline_start_sec));
    let mut spans = Vec::new();
    for clip in ordered {
        let source_end = clip.resolved_source_end_sec();
        if source_end <= clip.source_start_sec {
            if clip.timeline_end_sec > clip.timeline_start_sec {
                spans.push(Interval {
                    start_sec: clip.timeline_start_sec,
                    end_sec: clip.timeline_end_sec,
                });
            }
            continue;
        }
        let mut kept = vec![Interval {
            start_sec: clip.source_start_sec,
            end_sec: source_end,
        }];
        for trim in trim_ranges {
            if !trim_applies_to_clip(trim, &clip) {
                continue;
            }
            kept = subtract_interval(
                &kept,
                Interval {
                    start_sec: trim.start_sec,
                    end_sec: trim.end_sec,
                },
            );
        }
        for iv in kept {
            let start_sec = clip.timeline_start_sec + (iv.start_sec - clip.source_start_sec);
            let end_sec = clip.timeline_start_sec + (iv.end_sec - clip.source_start_sec);
            if end_sec > start_sec + 1e-9 {
                spans.push(Interval { start_sec, end_sec });
            }
        }
    }
    spans
}

/// Output (wall-clock) duration of a RAW interval `[from_sec, to_sec)` under `speed_spans`
/// (`outputDurationOfRawSpan` in `src/lib/ai-edition/document/timeline.ts`).
pub fn output_duration_of_raw_span(from_sec: f64, to_sec: f64, speed_spans: &[SpeedSpan]) -> f64 {
    if !from_sec.is_finite() || !to_sec.is_finite() || to_sec <= from_sec {
        return 0.0;
    }
    if speed_spans.is_empty() {
        return to_sec - from_sec;
    }
    let mut edges = vec![from_sec, to_sec];
    for sp in speed_spans {
        if sp.start_sec > from_sec && sp.start_sec < to_sec {
            edges.push(sp.start_sec);
        }
        if sp.end_sec > from_sec && sp.end_sec < to_sec {
            edges.push(sp.end_sec);
        }
    }
    edges.sort_by(f64::total_cmp);
    edges.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut out = 0.0;
    for win in edges.windows(2) {
        let (a, b) = (win[0], win[1]);
        if b <= a {
            continue;
        }
        let mid = 0.5 * (a + b);
        let speed = speed_spans
            .iter()
            .find(|r| mid >= r.start_sec && mid < r.end_sec && r.speed > 0.0)
            .map(|r| clamp_playback_speed(r.speed))
            .unwrap_or(1.0);
        out += (b - a) / speed;
    }
    out
}

/// Inverse of [`output_duration_of_raw_span`] within one RAW span `[from_sec, to_sec]`:
/// walks forward by `target_out_sec` of wall-clock playback time and returns `(raw_sec, consumed_out_sec)`.
fn advance_within_raw_span(
    from_sec: f64,
    to_sec: f64,
    target_out_sec: f64,
    speed_spans: &[SpeedSpan],
) -> (f64, f64) {
    if to_sec <= from_sec || target_out_sec <= 0.0 {
        return (from_sec, 0.0);
    }
    if speed_spans.is_empty() {
        let max_d = to_sec - from_sec;
        let used = target_out_sec.min(max_d);
        return (from_sec + used, used);
    }
    let mut edges = vec![from_sec, to_sec];
    for sp in speed_spans {
        if sp.start_sec > from_sec && sp.start_sec < to_sec {
            edges.push(sp.start_sec);
        }
        if sp.end_sec > from_sec && sp.end_sec < to_sec {
            edges.push(sp.end_sec);
        }
    }
    edges.sort_by(f64::total_cmp);
    edges.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut rem = target_out_sec;
    let mut consumed = 0.0;
    for win in edges.windows(2) {
        let (a, b) = (win[0], win[1]);
        if b <= a {
            continue;
        }
        let mid = 0.5 * (a + b);
        let speed = speed_spans
            .iter()
            .find(|r| mid >= r.start_sec && mid < r.end_sec && r.speed > 0.0)
            .map(|r| clamp_playback_speed(r.speed))
            .unwrap_or(1.0);
        let piece_out = (b - a) / speed;
        if rem <= piece_out + 1e-12 {
            let raw_pos = (a + rem * speed).clamp(a, b);
            return (raw_pos, consumed + rem.min(piece_out));
        }
        rem -= piece_out;
        consumed += piece_out;
    }
    (to_sec, consumed)
}

/// Project a RAW ruler second onto the trim- & speed-adjusted output programme clock
/// (`projectRawTimelineSecToPlayback` in `src/lib/ai-edition/document/timeline.ts`).
pub fn project_raw_timeline_sec_to_playback(
    clips: &[AxcutClip],
    trim_ranges: &[AxcutTrimRange],
    raw_sec: f64,
    speed_spans: &[SpeedSpan],
) -> f64 {
    let kept = kept_raw_spans(clips, trim_ranges);
    playback_position_and_duration(&kept, raw_sec, speed_spans).0
}

/// Return the position and programme duration from one walk of the kept spans.
/// The mixer's position can intentionally run past the last playable frame.
pub(crate) fn playback_position_and_duration(
    kept: &[Interval],
    raw_sec: f64,
    speed_spans: &[SpeedSpan],
) -> (f64, f64) {
    let raw = if raw_sec.is_finite() { raw_sec.max(0.0) } else { 0.0 };
    let mut out_cursor = 0.0;
    let mut last_raw_end = 0.0;
    let mut landed: Option<f64> = None;

    for seg in kept {
        if landed.is_none() && raw < seg.end_sec {
            let within = raw.clamp(seg.start_sec, seg.end_sec);
            landed = Some(out_cursor + output_duration_of_raw_span(seg.start_sec, within, speed_spans));
        }
        out_cursor += output_duration_of_raw_span(seg.start_sec, seg.end_sec, speed_spans);
        last_raw_end = seg.end_sec;
    }
    let position = landed.unwrap_or_else(|| out_cursor + (raw - last_raw_end).max(0.0));
    (position, out_cursor)
}

/// Exact inverse of [`project_raw_timeline_sec_to_playback`]: maps programme seconds `out_sec`
/// to the RAW ruler second playing at that instant. A boundary between two kept spans separated
/// by a cut lands on the kept side that follows the cut; past EOF clamps to the last kept end.
pub fn project_playback_sec_to_raw_timeline(
    clips: &[AxcutClip],
    trim_ranges: &[AxcutTrimRange],
    out_sec: f64,
    speed_spans: &[SpeedSpan],
) -> f64 {
    let spans = kept_raw_spans(clips, trim_ranges);
    playback_to_raw_in_spans(&spans, out_sec, speed_spans)
}

pub(crate) fn playback_to_raw_in_spans(
    spans: &[Interval], out_sec: f64, speed_spans: &[SpeedSpan],
) -> f64 {
    if spans.is_empty() {
        return if out_sec.is_finite() { out_sec.max(0.0) } else { 0.0 };
    }
    let target = if out_sec.is_finite() { out_sec.max(0.0) } else { 0.0 };
    if target <= 1e-12 {
        return spans[0].start_sec;
    }
    let mut rem = target;
    let last_idx = spans.len() - 1;
    for (i, seg) in spans.iter().enumerate() {
        let seg_out = output_duration_of_raw_span(seg.start_sec, seg.end_sec, speed_spans);
        let is_last = i == last_idx;
        if rem < seg_out - 1e-9 || (is_last && rem <= seg_out + 1e-9) {
            let (raw_pos, _) = advance_within_raw_span(seg.start_sec, seg.end_sec, rem, speed_spans);
            return raw_pos;
        }
        if !is_last && (rem - seg_out).abs() <= 1e-9 {
            return spans[i + 1].start_sec;
        }
        rem -= seg_out;
    }
    spans[last_idx].end_sec
}

/// Total wall-clock output duration (seconds) of all kept spans, honoring both trims and speed regions.
pub fn total_programme_duration_sec(
    clips: &[AxcutClip],
    trim_ranges: &[AxcutTrimRange],
    speed_spans: &[SpeedSpan],
) -> f64 {
    kept_raw_spans(clips, trim_ranges)
        .into_iter()
        .map(|seg| output_duration_of_raw_span(seg.start_sec, seg.end_sec, speed_spans))
        .sum()
}

/// True when `raw_sec` lies inside a kept (non-trimmed) stretch of the film.
pub fn is_raw_sec_kept(raw_sec: f64, kept: &[Interval]) -> bool {
    kept_span_containing_raw(raw_sec, kept).is_some()
}

/// Return the kept RAW interval containing `raw_sec` (inclusive of the very last span's end).
pub fn kept_span_containing_raw(raw_sec: f64, kept: &[Interval]) -> Option<Interval> {
    let last_idx = kept.len().checked_sub(1)?;
    for (i, &seg) in kept.iter().enumerate() {
        let is_last = i == last_idx;
        if raw_sec >= seg.start_sec - 1e-6
            && (raw_sec < seg.end_sec - 1e-9 || (is_last && raw_sec <= seg.end_sec + 1e-6))
        {
            return Some(seg);
        }
    }
    None
}

/// Return the first kept RAW timestamp at or after `raw_sec` (used when starting playback from a cut).
pub fn next_kept_raw_start_at_or_after(raw_sec: f64, kept: &[Interval]) -> Option<f64> {
    if let Some(span) = kept_span_containing_raw(raw_sec, kept) {
        return Some(raw_sec.clamp(span.start_sec, span.end_sec));
    }
    kept.iter()
        .find(|seg| seg.start_sec >= raw_sec - 1e-6)
        .map(|seg| seg.start_sec)
}

// ---------------------------------------------------------------------------
// Virtual / raw / source position lookup (`virtual-preview.ts`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct VirtualPosition {
    pub clip: AxcutClip,
    pub clip_index: usize,
    pub virtual_time_sec: f64,
    pub source_time_sec: f64,
}

pub fn total_virtual_duration(clips: &[AxcutClip]) -> f64 {
    clips
        .iter()
        .map(|c| c.timeline_end_sec)
        .fold(0.0_f64, f64::max)
}

pub fn clamp_virtual_time(clips: &[AxcutClip], value: f64) -> f64 {
    if clips.is_empty() {
        return 0.0;
    }
    value.clamp(0.0, total_virtual_duration(clips))
}

pub fn locate_virtual_position(
    clips: &[AxcutClip],
    virtual_time_sec: f64,
) -> Option<VirtualPosition> {
    if clips.is_empty() {
        return None;
    }
    let clamped = clamp_virtual_time(clips, virtual_time_sec);
    let duration = total_virtual_duration(clips);
    let endpoint_clip_index = clips
        .iter()
        .rposition(|c| (c.timeline_end_sec - duration).abs() < 1e-12 && c.timeline_end_sec > c.timeline_start_sec);

    let resolved_index = clips
        .iter()
        .enumerate()
        .position(|(idx, clip)| {
            let is_last = Some(idx) == endpoint_clip_index;
            clamped >= clip.timeline_start_sec && (clamped < clip.timeline_end_sec || is_last)
        })
        .unwrap_or(clips.len() - 1);

    let clip = &clips[resolved_index];
    let clip_duration = (clip.source_end_sec.unwrap_or(0.0) - clip.source_start_sec).max(0.0);
    let clip_offset = (clamped - clip.timeline_start_sec).clamp(0.0, clip_duration);
    Some(VirtualPosition {
        clip: clip.clone(),
        clip_index: resolved_index,
        virtual_time_sec: clamped,
        source_time_sec: clip.source_start_sec + clip_offset,
    })
}

/// Map a kept playback segment back to the RAW clip it came from (`findRawClipForSegment`).
pub fn find_raw_clip_for_segment<'a>(
    segment: &AxcutClip,
    raw_clips: &'a [AxcutClip],
) -> Option<&'a AxcutClip> {
    if let Some(exact) = raw_clips.iter().find(|c| {
        c.id == segment.id || segment.id.starts_with(&format!("{}_seg", c.id))
    }) {
        return Some(exact);
    }
    raw_clips.iter().find(|c| {
        c.asset_id == segment.asset_id
            && segment.source_start_sec >= c.source_start_sec - 0.001
            && c.source_end_sec
                .is_none_or(|end| segment.source_start_sec <= end + 0.001)
    })
}

pub fn get_raw_virtual_start_time(segment: &AxcutClip, raw_clips: &[AxcutClip]) -> f64 {
    let Some(raw) = find_raw_clip_for_segment(segment, raw_clips) else {
        return segment.timeline_start_sec;
    };
    raw.timeline_start_sec + (segment.source_start_sec - raw.source_start_sec)
}

pub fn segment_raw_span_sec(segment: &AxcutClip, raw_clips: &[AxcutClip]) -> Interval {
    let start_sec = get_raw_virtual_start_time(segment, raw_clips);
    let len_sec = segment.resolved_source_end_sec() - segment.source_start_sec;
    Interval {
        start_sec,
        end_sec: start_sec + len_sec,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClosingEdge {
    Exclusive,
    Inclusive,
}

fn is_within_clip_bounds(
    clip: &AxcutClip,
    source_time_sec: f64,
    epsilon: f64,
    closing_edge: ClosingEdge,
) -> bool {
    let source_end = clip.resolved_source_end_sec();
    let upper = match closing_edge {
        ClosingEdge::Inclusive => source_end + epsilon,
        ClosingEdge::Exclusive => source_end - epsilon,
    };
    source_time_sec >= clip.source_start_sec - epsilon && source_time_sec <= upper
}

fn to_position_at(clips: &[AxcutClip], clip_index: usize, source_time_sec: f64) -> VirtualPosition {
    let clip = &clips[clip_index];
    let max_offset = (clip.source_end_sec.unwrap_or(0.0) - clip.source_start_sec).max(0.0);
    let offset = (source_time_sec - clip.source_start_sec).clamp(0.0, max_offset);
    VirtualPosition {
        clip: clip.clone(),
        clip_index,
        virtual_time_sec: clip.timeline_start_sec + offset,
        source_time_sec,
    }
}

pub fn locate_source_position(
    clips: &[AxcutClip],
    source_time_sec: f64,
    asset_id: Option<&str>,
    epsilon: f64,
    preferred_clip_id: Option<&str>,
) -> Option<VirtualPosition> {
    if let Some(pref_id) = preferred_clip_id {
        if let Some(pref_idx) = clips.iter().position(|c| c.id == pref_id) {
            let pref = &clips[pref_idx];
            if asset_id.is_none_or(|aid| pref.asset_id == aid)
                && is_within_clip_bounds(pref, source_time_sec, epsilon, ClosingEdge::Inclusive)
            {
                return Some(to_position_at(clips, pref_idx, source_time_sec));
            }
        }
    }
    let scan = |edge: ClosingEdge| {
        clips.iter().position(|c| {
            asset_id.is_none_or(|aid| c.asset_id == aid)
                && is_within_clip_bounds(c, source_time_sec, epsilon, edge)
        })
    };
    let clip_index = scan(ClosingEdge::Exclusive).or_else(|| scan(ClosingEdge::Inclusive))?;
    Some(to_position_at(clips, clip_index, source_time_sec))
}

pub fn locate_kept_segment(
    playback_clips: &[AxcutClip],
    raw_clips: &[AxcutClip],
    source_time_sec: f64,
    asset_id: Option<&str>,
    active_clip_id: Option<&str>,
) -> Option<VirtualPosition> {
    if let Some(active_id) = active_clip_id {
        let own: Vec<AxcutClip> = playback_clips
            .iter()
            .filter(|seg| {
                find_raw_clip_for_segment(seg, raw_clips).is_some_and(|raw| raw.id == active_id)
            })
            .cloned()
            .collect();
        if !own.is_empty() {
            return locate_source_position(&own, source_time_sec, asset_id, 0.05, None);
        }
    }
    locate_source_position(playback_clips, source_time_sec, asset_id, 0.05, None)
}

pub fn find_next_kept_segment<'a>(
    playback_clips: &'a [AxcutClip],
    raw_clips: &[AxcutClip],
    current_raw_time: f64,
    active_source_id: Option<&str>,
    current_source_time: Option<f64>,
    active_clip_id: Option<&str>,
) -> Option<&'a AxcutClip> {
    for seg in playback_clips {
        let seg_raw_start = get_raw_virtual_start_time(seg, raw_clips);
        if seg_raw_start > current_raw_time + 0.001 {
            return Some(seg);
        }
        if let (Some(src_id), Some(clip_id), Some(cur_src)) =
            (active_source_id, active_clip_id, current_source_time)
        {
            if seg.asset_id == src_id
                && find_raw_clip_for_segment(seg, raw_clips).is_some_and(|r| r.id == clip_id)
                && seg.source_start_sec > cur_src + 0.001
            {
                return Some(seg);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Universal Region Rules: Merge (coalesce) + Repel (clamp) + Identity Key
// ---------------------------------------------------------------------------

fn stable_stringify(val: &Value) -> String {
    match val {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => {
            if *b {
                "true".to_owned()
            } else {
                "false".to_owned()
            }
        }
        Value::Number(n) => {
            // Normalize `-0.0` or integer-like floats consistently with JS JSON.stringify
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_991.0 {
                    format!("{}", f as i64)
                } else {
                    n.to_string()
                }
            } else {
                n.to_string()
            }
        }
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned()),
        Value::Array(arr) => {
            let items: Vec<String> = arr.iter().map(stable_stringify).collect();
            format!("[{}]", items.join(","))
        }
        Value::Object(map) => {
            let sorted: BTreeMap<&str, &Value> =
                map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let parts: Vec<String> = sorted
                .into_iter()
                .map(|(k, v)| {
                    let key_json = serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_owned());
                    format!("{key_json}:{}", stable_stringify(v))
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

/// Canonical identity key for any region JSON object: excludes position and provenance fields.
pub fn region_identity_key(region: &Map<String, Value>) -> String {
    let mut payload = Map::new();
    for (k, v) in region {
        if !NON_IDENTITY_FIELDS.contains(&k.as_str()) {
            payload.insert(k.clone(), v.clone());
        }
    }
    stable_stringify(&Value::Object(payload))
}

#[derive(Debug, Clone, PartialEq)]
pub struct IdentifiedSpan {
    pub id: String,
    pub start: f64,
    pub end: f64,
    pub identity: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MergedSpan {
    pub start: f64,
    pub end: f64,
    pub ids: Vec<String>,
    pub identity: String,
}

/// Rule 1 — Merge touching spans that share an identity, and only those.
pub fn coalesce_by_identity(spans: &[IdentifiedSpan], epsilon_sec: f64) -> Vec<MergedSpan> {
    let mut by_identity: BTreeMap<&str, Vec<&IdentifiedSpan>> = BTreeMap::new();
    for span in spans {
        by_identity
            .entry(span.identity.as_str())
            .or_default()
            .push(span);
    }

    let mut out = Vec::new();
    for (identity, mut list) in by_identity {
        list.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut cur: Option<MergedSpan> = None;
        for span in list {
            match &mut cur {
                Some(c) if span.start - c.end <= epsilon_sec => {
                    c.end = c.end.max(span.end);
                    c.ids.push(span.id.clone());
                }
                _ => {
                    if let Some(finished) = cur.take() {
                        out.push(finished);
                    }
                    cur = Some(MergedSpan {
                        start: span.start,
                        end: span.end,
                        ids: vec![span.id.clone()],
                        identity: identity.to_owned(),
                    });
                }
            }
        }
        if let Some(finished) = cur {
            out.push(finished);
        }
    }

    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpanBounds {
    pub start: f64,
    pub end: f64,
}

/// Rule 2 — Clamp an edited span so it cannot overlap neighbouring walls without cascading.
pub fn clamp_span_against_neighbours(
    desired: SpanBounds,
    others: &[SpanBounds],
    from: SpanBounds,
) -> SpanBounds {
    let mut start = desired.start.min(desired.end);
    let mut end = desired.start.max(desired.end);
    let mut walls: Vec<SpanBounds> = others
        .iter()
        .copied()
        .filter(|o| o.end <= from.start || o.start >= from.end)
        .collect();

    loop {
        let Some(pos) = walls.iter().position(|o| o.start < end && o.end > start) else {
            return SpanBounds { start, end };
        };
        let wall = walls.remove(pos);
        if wall.start >= from.end {
            let denom = end - from.end;
            let t = if denom.abs() > 1e-12 {
                (wall.start - from.end) / denom
            } else {
                0.0
            };
            if start > from.start {
                start = from.start + t * (start - from.start);
            }
            end = wall.start;
        } else {
            let denom = from.start - start;
            let t = if denom.abs() > 1e-12 {
                (from.start - wall.end) / denom
            } else {
                0.0
            };
            if end < from.end {
                end = from.end + t * (end - from.end);
            }
            start = wall.end;
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoalescedTrimGroup {
    pub ids: Vec<String>,
    pub start: f64,
    pub end: f64,
}

pub fn coalesced_trim_groups(
    trim_ranges: &[AxcutTrimRange],
    clips: &[AxcutClip],
    epsilon_sec: f64,
) -> Vec<CoalescedTrimGroup> {
    let spans: Vec<IdentifiedSpan> = trim_ranges
        .iter()
        .filter_map(|t| {
            let mapped = trim_to_timeline_span(t, clips)?;
            Some(IdentifiedSpan {
                id: t.id.clone(),
                start: mapped.start_sec,
                end: mapped.end_sec,
                identity: "{}".to_owned(),
            })
        })
        .collect();
    coalesce_by_identity(&spans, epsilon_sec)
        .into_iter()
        .map(|m| CoalescedTrimGroup {
            ids: m.ids,
            start: m.start,
            end: m.end,
        })
        .collect()
}

pub fn resolve_trim_pill_ids(
    trim_ranges: &[AxcutTrimRange],
    clips: &[AxcutClip],
    id: &str,
    epsilon_sec: f64,
) -> Vec<String> {
    coalesced_trim_groups(trim_ranges, clips, epsilon_sec)
        .into_iter()
        .find(|g| g.ids.iter().any(|x| x == id))
        .map(|g| g.ids)
        .unwrap_or_else(|| vec![id.to_owned()])
}

pub fn drop_trim_pills_by_ids<'a>(
    trim_ranges: &[AxcutTrimRange],
    clips: &[AxcutClip],
    ids: impl IntoIterator<Item = &'a str>,
    epsilon_sec: f64,
) -> Vec<AxcutTrimRange> {
    let mut under = HashSet::new();
    for id in ids {
        for member in resolve_trim_pill_ids(trim_ranges, clips, id, epsilon_sec) {
            under.insert(member);
        }
    }
    if under.is_empty() {
        return trim_ranges.to_vec();
    }
    trim_ranges
        .iter()
        .filter(|t| !under.contains(&t.id))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Ruler pill coalescing & property-edit resolution (generic over any region)
// ---------------------------------------------------------------------------

/// Generic adapter trait for regions stored with `id`, `startMs`/`endMs`, and optional clip anchor.
pub trait RulerRegion: Clone {
    fn region_id(&self) -> &str;
    fn start_ms(&self) -> f64;
    fn end_ms(&self) -> f64;
    fn clip_id(&self) -> Option<&str>;
    fn source_start_sec(&self) -> Option<f64>;
    fn source_end_sec(&self) -> Option<f64>;
    fn identity_key(&self) -> String;
}

impl RulerRegion for Value {
    fn region_id(&self) -> &str {
        self.get("id").and_then(Value::as_str).unwrap_or("")
    }
    fn start_ms(&self) -> f64 {
        self.get("startMs").and_then(Value::as_f64).unwrap_or(0.0)
    }
    fn end_ms(&self) -> f64 {
        self.get("endMs").and_then(Value::as_f64).unwrap_or(0.0)
    }
    fn clip_id(&self) -> Option<&str> {
        self.get("clipId").and_then(Value::as_str)
    }
    fn source_start_sec(&self) -> Option<f64> {
        self.get("sourceStartSec").and_then(Value::as_f64)
    }
    fn source_end_sec(&self) -> Option<f64> {
        self.get("sourceEndSec").and_then(Value::as_f64)
    }
    fn identity_key(&self) -> String {
        self.as_object()
            .map(region_identity_key)
            .unwrap_or_else(|| "{}".to_owned())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RegionPill<T> {
    pub start: f64,
    pub end: f64,
    pub ids: Vec<String>,
    pub identity: String,
    pub member: T,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RegionPillOptions {
    pub annotations: bool,
}

pub fn coalesce_regions_for_ruler<T: RulerRegion>(
    regions: &[T],
    epsilon_sec: f64,
    options: RegionPillOptions,
) -> Vec<RegionPill<T>> {
    let by_id: HashMap<&str, &T> = regions.iter().map(|r| (r.region_id(), r)).collect();
    let mut spans: Vec<IdentifiedSpan> = regions
        .iter()
        .map(|r| IdentifiedSpan {
            id: r.region_id().to_owned(),
            start: r.start_ms() / 1000.0,
            end: r.end_ms() / 1000.0,
            identity: r.identity_key(),
        })
        .collect();
    spans.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
    });

    let mut ordinary = Vec::new();
    let mut ann_by_identity: BTreeMap<String, Vec<IdentifiedSpan>> = BTreeMap::new();
    for span in spans {
        if !options.annotations {
            ordinary.push(span);
        } else {
            ann_by_identity
                .entry(span.identity.clone())
                .or_default()
                .push(span);
        }
    }

    let mut merged_spans = coalesce_by_identity(&ordinary, epsilon_sec);

    for (_id_key, list) in ann_by_identity {
        let mut runs: Vec<Vec<IdentifiedSpan>> = Vec::new();
        for span in &list {
            let touching = |end: f64| end <= span.start && span.start - end <= epsilon_sec;
            let unique_end = list.iter().filter(|s| touching(s.end)).count() == 1;
            let unique_start = list
                .iter()
                .filter(|s| (s.start - span.start).abs() <= epsilon_sec)
                .count()
                == 1;
            if unique_end && unique_start {
                if let Some(run) = runs
                    .iter_mut()
                    .find(|r| r.last().is_some_and(|last| touching(last.end)))
                {
                    run.push(span.clone());
                    continue;
                }
            }
            runs.push(vec![span.clone()]);
        }
        for run in runs {
            merged_spans.extend(coalesce_by_identity(&run, epsilon_sec));
        }
    }

    merged_spans.sort_by(|a, b| a.start.total_cmp(&b.start));
    merged_spans
        .into_iter()
        .filter_map(|m| {
            let first = m.ids.first()?.as_str();
            let member = (*by_id.get(first)?).clone();
            Some(RegionPill {
                start: m.start,
                end: m.end,
                ids: m.ids,
                identity: m.identity,
                member,
            })
        })
        .collect()
}

pub fn resolve_pill_ids<T: RulerRegion>(
    regions: &[T],
    id: &str,
    epsilon_sec: f64,
    options: RegionPillOptions,
) -> Vec<String> {
    coalesce_regions_for_ruler(regions, epsilon_sec, options)
        .into_iter()
        .find(|p| p.ids.iter().any(|x| x == id))
        .map(|p| p.ids)
        .unwrap_or_else(|| vec![id.to_owned()])
}

/// Ids belonging to the ONE region `id` belongs to (splitting touching same-clip look-alikes).
pub fn resolve_region_ids<T: RulerRegion>(
    regions: &[T],
    id: &str,
    epsilon_sec: f64,
    options: RegionPillOptions,
) -> Vec<String> {
    let by_id: HashMap<&str, &T> = regions.iter().map(|r| (r.region_id(), r)).collect();
    let mut run: Vec<String> = Vec::new();
    let mut run_end_sec = f64::NEG_INFINITY;
    let mut prev: Option<&T> = None;

    for member_id in resolve_pill_ids(regions, id, epsilon_sec, options) {
        let Some(&member) = by_id.get(member_id.as_str()) else {
            continue;
        };
        let start_sec = member.start_ms() / 1000.0;
        if let Some(p) = prev {
            if member.clip_id() == p.clip_id() && start_sec >= run_end_sec {
                if run.iter().any(|x| x == id) {
                    return run;
                }
                run.clear();
                run_end_sec = f64::NEG_INFINITY;
            }
        }
        run.push(member_id);
        run_end_sec = run_end_sec.max(member.end_ms() / 1000.0);
        prev = Some(member);
    }

    if run.iter().any(|x| x == id) {
        run
    } else {
        vec![id.to_owned()]
    }
}

pub fn drop_pill_by_id<T: RulerRegion>(
    regions: &[T],
    id: &str,
    options: RegionPillOptions,
) -> Vec<T> {
    let under: HashSet<String> =
        resolve_pill_ids(regions, id, DEFAULT_COALESCE_EPSILON_SEC, options)
            .into_iter()
            .collect();
    regions
        .iter()
        .filter(|r| !under.contains(r.region_id()))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Source-time projection (`projectRegionsToSource`) & Native playhead (`resolveNativePosition`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedRegion<T> {
    pub region: T,
    pub id: String,
    pub start_ms: f64,
    pub end_ms: f64,
    pub clip_index: Option<usize>,
    pub under_trim: bool,
    pub continues_before: bool,
    pub continues_after: bool,
}

fn raw_clip_span_sec(clip: &AxcutClip) -> Interval {
    let len_sec = clip.resolved_source_end_sec() - clip.source_start_sec;
    Interval {
        start_sec: clip.timeline_start_sec,
        end_sec: clip.timeline_start_sec + len_sec,
    }
}

fn raw_clip_at(raw_sec: f64, raw_clips: &[AxcutClip]) -> Option<&AxcutClip> {
    let last_idx = raw_clips.len().checked_sub(1);
    raw_clips.iter().enumerate().find_map(|(i, clip)| {
        let span = raw_clip_span_sec(clip);
        let is_last = Some(i) == last_idx;
        if raw_sec >= span.start_sec && (raw_sec < span.end_sec || (is_last && raw_sec <= span.end_sec))
        {
            Some(clip)
        } else {
            None
        }
    })
}

fn cut_addressing_segment_index(
    visible_segments: &[AxcutClip],
    segment_raw_clip_ids: &[Option<&str>],
    raw_clip_id: &str,
    source_sec: f64,
) -> Option<usize> {
    let mut index = None;
    for (i, seg) in visible_segments.iter().enumerate() {
        if segment_raw_clip_ids[i] != Some(raw_clip_id) {
            continue;
        }
        if index.is_none() || seg.source_start_sec <= source_sec {
            index = Some(i);
        }
    }
    index
}

fn cut_region_source_span<T: RulerRegion>(
    region: &T,
    raw_clips: &[AxcutClip],
) -> Option<(String, f64, f64)> {
    if let (Some(cid), Some(ss), Some(se)) = (
        region.clip_id(),
        region.source_start_sec(),
        region.source_end_sec(),
    ) {
        return Some((cid.to_owned(), ss.min(se), ss.max(se)));
    }
    let lo = region.start_ms().min(region.end_ms()) / 1000.0;
    let hi = region.start_ms().max(region.end_ms()) / 1000.0;
    let clip = raw_clip_at(lo, raw_clips)?;
    let span = raw_clip_span_sec(clip);
    let to_source =
        |sec: f64| clip.source_start_sec + (sec.clamp(span.start_sec, span.end_sec) - span.start_sec);
    Some((clip.id.clone(), to_source(lo), to_source(hi)))
}

#[allow(clippy::too_many_arguments)]
fn build_projected_piece<T: RulerRegion, F: FnMut() -> String>(
    region: &T,
    is_first: bool,
    clip_index: usize,
    src_start_sec: f64,
    src_end_sec: f64,
    under_trim: bool,
    continues_before: bool,
    continues_after: bool,
    make_id: &mut F,
) -> ProjectedRegion<T> {
    let id = if is_first {
        region.region_id().to_owned()
    } else {
        make_id()
    };
    let start_ms = if continues_before {
        src_start_sec * 1000.0
    } else {
        (src_start_sec * 1000.0).round()
    };
    let end_ms = if continues_after {
        src_end_sec * 1000.0
    } else {
        (src_end_sec * 1000.0).round()
    };
    ProjectedRegion {
        region: region.clone(),
        id,
        start_ms,
        end_ms,
        clip_index: Some(clip_index),
        under_trim,
        continues_before,
        continues_after,
    }
}

/// Project regions onto SOURCE-ms ranges + `clipIndex` into `visible_segments`
/// (`projectRegionsToSource` in `timelineMap.ts`).
pub fn project_regions_to_source<T, F>(
    regions: &[T],
    visible_segments: &[AxcutClip],
    raw_clips: &[AxcutClip],
    make_id: &mut F,
) -> Vec<ProjectedRegion<T>>
where
    T: RulerRegion,
    F: FnMut() -> String,
{
    let spans: Vec<Interval> = visible_segments
        .iter()
        .map(|seg| segment_raw_span_sec(seg, raw_clips))
        .collect();
    let segment_raw_clip_ids: Vec<Option<&str>> = visible_segments
        .iter()
        .map(|seg| find_raw_clip_for_segment(seg, raw_clips).map(|c| c.id.as_str()))
        .collect();

    let mut out = Vec::new();
    for region in regions {
        let start_len = out.len();

        if let (Some(cid), Some(ss), Some(se)) = (
            region.clip_id(),
            region.source_start_sec(),
            region.source_end_sec(),
        ) {
            // Anchored SSOT path: ignores stale `startMs`/`endMs`.
            let lo = ss.min(se);
            let hi = ss.max(se);
            for (clip_index, seg) in visible_segments.iter().enumerate() {
                if segment_raw_clip_ids[clip_index] != Some(cid) {
                    continue;
                }
                let s = lo.max(seg.source_start_sec);
                let e = hi.min(seg.resolved_source_end_sec());
                if e <= s {
                    continue;
                }
                out.push(build_projected_piece(
                    region,
                    out.len() == start_len,
                    clip_index,
                    s,
                    e,
                    false,
                    s > lo,
                    e < hi,
                    make_id,
                ));
            }
        } else {
            // Unanchored legacy fallback: map via each segment's RAW extent.
            let lo = region.start_ms().min(region.end_ms()) / 1000.0;
            let hi = region.start_ms().max(region.end_ms()) / 1000.0;
            for (clip_index, seg) in visible_segments.iter().enumerate() {
                let seg_raw = spans[clip_index];
                let s = lo.max(seg_raw.start_sec);
                let e = hi.min(seg_raw.end_sec);
                if e <= s {
                    continue;
                }
                out.push(build_projected_piece(
                    region,
                    out.len() == start_len,
                    clip_index,
                    seg.source_start_sec + (s - seg_raw.start_sec),
                    seg.source_start_sec + (e - seg_raw.start_sec),
                    false,
                    s > lo,
                    e < hi,
                    make_id,
                ));
            }
        }

        // Fully under a trim: keep addressed to the interrupted segment with `under_trim = true`.
        if out.len() == start_len && !visible_segments.is_empty() {
            if let Some((cut_clip_id, cut_start, cut_end)) =
                cut_region_source_span(region, raw_clips)
            {
                if cut_end > cut_start {
                    if let Some(clip_index) = cut_addressing_segment_index(
                        visible_segments,
                        &segment_raw_clip_ids,
                        &cut_clip_id,
                        cut_start,
                    ) {
                        out.push(build_projected_piece(
                            region,
                            true,
                            clip_index,
                            cut_start,
                            cut_end,
                            true,
                            false,
                            false,
                            make_id,
                        ));
                    }
                }
            }
        }

        // No segments at all: passthrough unchanged without `clip_index`.
        if out.len() == start_len && visible_segments.is_empty() {
            out.push(ProjectedRegion {
                region: region.clone(),
                id: region.region_id().to_owned(),
                start_ms: region.start_ms(),
                end_ms: region.end_ms(),
                clip_index: None,
                under_trim: false,
                continues_before: false,
                continues_after: false,
            });
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct NativePosition {
    pub clip: AxcutClip,
    pub clip_index: usize,
    pub source_time_sec: f64,
}

/// Resolve a RAW timeline playhead (`raw_sec`) to the active native segment and source clock.
pub fn resolve_native_position(
    raw_sec: f64,
    visible_segments: &[AxcutClip],
    raw_clips: &[AxcutClip],
) -> Option<NativePosition> {
    if !raw_sec.is_finite() || visible_segments.is_empty() {
        return None;
    }
    let spans: Vec<Interval> = visible_segments
        .iter()
        .map(|seg| segment_raw_span_sec(seg, raw_clips))
        .collect();

    let last_idx = spans.len().checked_sub(1);
    let found = spans.iter().enumerate().position(|(i, s)| {
        let is_last = Some(i) == last_idx;
        raw_sec >= s.start_sec && (raw_sec < s.end_sec || (is_last && raw_sec <= s.end_sec))
    });

    if let Some(index) = found {
        let seg = &visible_segments[index];
        let seg_source_end = seg.resolved_source_end_sec();
        let unclamped = seg.source_start_sec + (raw_sec - spans[index].start_sec);
        let max_source = (seg_source_end - NATIVE_EOF_MARGIN_SEC).max(seg.source_start_sec);
        return Some(NativePosition {
            clip: seg.clone(),
            clip_index: index,
            source_time_sec: unclamped.clamp(seg.source_start_sec, max_source),
        });
    }

    Some(position_under_cut(raw_sec, visible_segments, raw_clips, &spans))
}

fn position_under_cut(
    raw_sec: f64,
    visible_segments: &[AxcutClip],
    raw_clips: &[AxcutClip],
    spans: &[Interval],
) -> NativePosition {
    if let Some(raw_clip) = raw_clip_at(raw_sec, raw_clips) {
        let segment_raw_clip_ids: Vec<Option<&str>> = visible_segments
            .iter()
            .map(|seg| find_raw_clip_for_segment(seg, raw_clips).map(|c| c.id.as_str()))
            .collect();
        let source_sec =
            raw_clip.source_start_sec + (raw_sec - raw_clip_span_sec(raw_clip).start_sec);
        if let Some(index) = cut_addressing_segment_index(
            visible_segments,
            &segment_raw_clip_ids,
            &raw_clip.id,
            source_sec,
        ) {
            let raw_source_end = raw_clip.resolved_source_end_sec();
            let max_source =
                (raw_source_end - NATIVE_EOF_MARGIN_SEC).max(raw_clip.source_start_sec);
            return NativePosition {
                clip: visible_segments[index].clone(),
                clip_index: index,
                source_time_sec: source_sec.clamp(raw_clip.source_start_sec, max_source),
            };
        }
    }

    let next = spans.iter().position(|s| s.start_sec >= raw_sec);
    let index = next.unwrap_or(visible_segments.len() - 1);
    let seg = &visible_segments[index];
    let seg_source_end = seg.resolved_source_end_sec();
    let max_source = (seg_source_end - NATIVE_EOF_MARGIN_SEC).max(seg.source_start_sec);
    let unclamped = if next.is_some() {
        seg.source_start_sec
    } else {
        seg.source_start_sec + (raw_sec - spans[index].start_sec)
    };
    NativePosition {
        clip: seg.clone(),
        clip_index: index,
        source_time_sec: unclamped.clamp(seg.source_start_sec, max_source),
    }
}

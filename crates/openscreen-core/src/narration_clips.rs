//! Native narration edits act on clip occurrences. A hold is an ordinary timeline
//! clip from the first keystroke, even while its local still video is being built.

use std::path::PathBuf;

use crate::document::{
    AssetKind, AxcutAsset, AxcutClip, AxcutDocument, AxcutRange, AxcutTranscript,
    InsertedSpeechMeta, InsertedSpeechMode, InsertedWebcamMode, RegionOrigin,
};
use crate::store::next_unique_id;
use crate::timeline::{resequence_clips, scope_asset_trims};
use anyhow::{ensure, Context, Result};

use crate::transcript_ops::fan_out_and_rederive_regions;

pub fn default_app_config_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join("Library")
                    .join("Application Support")
                    .join("OpenScreen");
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("OpenScreen");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("openscreen");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".config").join("openscreen");
        }
    }
    std::env::temp_dir().join("openscreen-native")
}

const EPS: f64 = 1e-7;
pub const PROVIDER: &str = "narration";

fn index(doc: &AxcutDocument, clip_id: &str) -> Result<usize> {
    doc.timeline
        .clips
        .iter()
        .position(|c| c.id == clip_id)
        .with_context(|| format!("clip {clip_id} not found"))
}

fn asset<'a>(doc: &'a AxcutDocument, id: &str) -> Result<&'a AxcutAsset> {
    doc.assets
        .iter()
        .find(|a| a.id == id)
        .with_context(|| format!("asset {id} not found"))
}

fn empty_transcript(asset_id: &str, language: &str) -> AxcutTranscript {
    AxcutTranscript {
        asset_id: asset_id.to_owned(),
        language: language.to_owned(),
        source_dsl_path: None,
        source_json_path: None,
        segments: Vec::new(),
        words: Vec::new(),
    }
}

/// Copy the metadata, never the underlying video. Word IDs stay stable within
/// the clip so an in-progress selection survives detaching a shared transcript.
pub fn isolate_clip(doc: &mut AxcutDocument, clip_id: &str) -> Result<String> {
    let idx = index(doc, clip_id)?;
    let clip = &doc.timeline.clips[idx];
    let original = clip.asset_id.clone();
    let source = asset(doc, &original)?;
    let shared = doc
        .timeline
        .clips
        .iter()
        .any(|c| c.id != clip_id && c.asset_id == original)
        || doc.audio_tracks.iter().any(|t| t.asset_id == original);
    if !shared {
        return Ok(original);
    }
    let mut copy = source.clone();
    let id = next_unique_id(if clip.is_synth_speech() {
        "ext:synth"
    } else {
        "asset"
    });
    copy.id = id.clone();
    if let Some(cam) = &mut copy.camera_track {
        for tr in [&mut cam.recorded_transcript, &mut cam.avatar_transcript]
            .into_iter()
            .flatten()
        {
            tr.asset_id = id.clone();
        }
    }
    if let Some(mut tr) = doc
        .transcripts
        .iter()
        .find(|t| t.asset_id == original)
        .cloned()
    {
        tr.asset_id = id.clone();
        doc.transcripts.push(tr);
    }
    if let Some(translations) = doc
        .legacy_editor
        .as_mut()
        .and_then(|v| v.get_mut("captionTranslations"))
        .and_then(|v| v.as_object_mut())
    {
        for tr in translations.values_mut() {
            if let Some(map) = tr.get_mut("byAsset").and_then(|v| v.as_object_mut()) {
                if let Some(segments) = map.get(&original).cloned() {
                    map.insert(id.clone(), segments);
                }
            }
        }
    }
    scope_asset_trims(doc, &original);
    for trim in &mut doc.timeline.trim_ranges {
        if trim.clip_id.as_deref() == Some(clip_id) {
            trim.asset_id = id.clone();
        }
    }
    doc.timeline.clips[idx].asset_id = id.clone();
    doc.assets.push(copy);
    Ok(id)
}

pub fn holds_dir() -> PathBuf {
    default_app_config_dir().join("narration-holds")
}

/// Internal IDs come from store::next_unique_id. Parsing both components
/// excludes path separators, drive names, alternate streams and empty IDs.
fn internal_id(value: &str, prefix: &str) -> bool {
    let Some((timestamp, seq)) = value.strip_prefix(prefix).and_then(|id| id.split_once('_'))
    else {
        return false;
    };
    (1..=32).contains(&timestamp.len())
        && timestamp.bytes().all(|b| b.is_ascii_hexdigit())
        && (1..=20).contains(&seq.len())
        && seq.bytes().all(|b| b.is_ascii_digit())
}

pub fn is_hold_filename(name: &str) -> bool {
    name.strip_suffix(".mp4")
        .is_some_and(|stem| internal_id(stem, "freeze_"))
}

/// A project can outlive its old machine or XDG profile. Keep available
/// recordings, linked media and proxies untouched. Rebase only a missing,
/// native freeze with a parent recording. The validated immutable basename
/// stays the same across repeated reads, duplicates and checkpoint restores.
/// No directories or files are created while opening a document.
pub fn relocate_missing_holds(doc: &mut AxcutDocument) {
    let root = holds_dir();
    for clip in &doc.timeline.clips {
        let Some(meta) = &clip.inserted_speech else {
            continue;
        };
        if meta.provider != PROVIDER
            || meta.mode != InsertedSpeechMode::SubtitleOnly
            || !internal_id(&clip.asset_id, "ext:synth_")
            || meta.parent_source_asset_id == clip.asset_id
            || !doc
                .assets
                .iter()
                .any(|a| a.id == meta.parent_source_asset_id && a.kind == AssetKind::Video)
        {
            continue;
        }
        let Some(dest) = doc
            .assets
            .iter_mut()
            .find(|a| a.id == clip.asset_id && a.kind == AssetKind::Video)
        else {
            continue;
        };
        // A Windows project may be opened on Unix, or the reverse. Never
        // use the old parent directory as an output directory.
        let mut parts = dest.original_path.rsplit(['/', '\\']);
        let Some(name) = parts.next().filter(|name| is_hold_filename(name)) else {
            continue;
        };
        if parts.next() != Some("narration-holds") || parts.any(|part| part == "..") {
            continue;
        }
        let local = root.join(name);
        let old = std::path::Path::new(&dest.original_path);
        if old != local && !old.is_file() {
            dest.original_path = local.to_string_lossy().into_owned();
        }
    }
}

fn new_path() -> String {
    holds_dir()
        .join(next_unique_id("freeze"))
        .with_extension("mp4")
        .to_string_lossy()
        .into_owned()
}
/// The caller can pre-split a word for character-level insertion.
pub fn insert_hold(
    doc: &mut AxcutDocument,
    clip_id: &str,
    source_sec: f64,
    duration: f64,
) -> Result<String> {
    let idx = index(doc, clip_id)?;
    let host = doc.timeline.clips[idx].clone();
    let (a, b) = (host.source_start_sec, host.resolved_source_end_sec());
    ensure!(
        duration.is_finite() && duration > 0.,
        "invalid hold duration"
    );
    ensure!(
        source_sec.is_finite() && a <= b && source_sec >= a - EPS && source_sec <= b + EPS,
        "cursor outside host clip"
    );
    let source_sec = source_sec.clamp(a, b);
    // Nested holds reference the underlying footage, never another pending file.
    let (parent_id, at) = host
        .inserted_speech
        .as_ref()
        .filter(|m| !m.parent_source_asset_id.is_empty())
        .map_or((&host.asset_id, source_sec), |m| {
            (&m.parent_source_asset_id, m.split_source_sec)
        });
    let parent = asset(doc, parent_id)?;
    let id = next_unique_id("clip_synth");
    let asset_id = next_unique_id("ext:synth");
    let hold_asset = AxcutAsset {
        id: asset_id.clone(),
        kind: AssetKind::Video,
        label: "Narration".to_owned(),
        original_path: new_path(),
        video: parent.video.clone(),
        duration_sec: Some(duration),
        proxy_path: None,
        waveform_path: None,
        size_bytes: None,
        audio: None,
        transcription_failure: None,
        camera_track: None,
    };
    let hold = AxcutClip {
        id: id.clone(),
        asset_id: asset_id.clone(),
        source_start_sec: 0.,
        source_end_sec: Some(duration),
        timeline_start_sec: 0.,
        timeline_end_sec: duration,
        word_refs: Vec::new(),
        origin: RegionOrigin::User,
        reason: "Narration".to_owned(),
        crop_region: host.crop_region,
        rotation: host.rotation,
        inserted_speech: Some(InsertedSpeechMeta {
            text: String::new(),
            provider: PROVIDER.to_owned(),
            voice_id: String::new(),
            mode: InsertedSpeechMode::SubtitleOnly,
            webcam_mode: InsertedWebcamMode::HideWebcam,
            parent_source_asset_id: parent_id.clone(),
            split_source_sec: at,
            animated_webcam_path: None,
        }),
        sound: None,
    };
    let tr = doc.transcripts.iter().find(|t| t.asset_id == host.asset_id);
    let transcript = empty_transcript(&asset_id, tr.map_or("en", |t| &t.language));
    crate::timeline::pills::prepare_clip_edit(doc);
    let mut split = None;
    if source_sec <= a + EPS {
        doc.timeline.clips.insert(idx, hold);
    } else if source_sec >= b - EPS {
        doc.timeline.clips.insert(idx + 1, hold);
    } else {
        let mut left = host.clone();
        let mut right = host.clone();
        left.source_end_sec = Some(source_sec);
        left.timeline_end_sec = host.timeline_start_sec + (source_sec - a);
        right.id = next_unique_id("clip");
        right.source_start_sec = source_sec;
        right.timeline_start_sec = left.timeline_end_sec;
        split = Some(right.id.clone());
        doc.timeline.clips.splice(idx..=idx, [left, hold, right]);
    }
    doc.assets.push(hold_asset);
    doc.transcripts.push(transcript);
    let anchor = split.as_deref().map(|right| (clip_id, right, source_sec));
    shift_after_insert(
        doc,
        anchor,
        host.timeline_start_sec + source_sec - a,
        duration,
    );
    Ok(id)
}

/// Extend a hold without shortening it.
pub fn grow_hold(doc: &mut AxcutDocument, clip_id: &str, duration: f64) -> Result<()> {
    let host = &doc.timeline.clips[index(doc, clip_id)?];
    resize_hold(doc, clip_id, duration.max(host.timeline_end_sec - host.timeline_start_sec))
}

/// Resize a draft still and ripple later clips in either direction.
pub fn resize_hold(doc: &mut AxcutDocument, clip_id: &str, duration: f64) -> Result<()> {
    ensure!(
        duration.is_finite() && duration > 0.,
        "invalid hold duration"
    );
    let idx = index(doc, clip_id)?;
    let host = &doc.timeline.clips[idx];
    let meta = host
        .inserted_speech
        .as_ref()
        .context("not a narration hold")?;
    ensure!(
        meta.provider == PROVIDER && meta.mode == InsertedSpeechMode::SubtitleOnly,
        "not a draft hold"
    );
    let at = host.timeline_end_sec;
    let delta = duration - (at - host.timeline_start_sec);
    if delta.abs() <= EPS {
        return Ok(());
    }
    crate::timeline::pills::prepare_clip_edit(doc);
    let asset_id = isolate_clip(doc, clip_id)?;
    let hold = &mut doc.timeline.clips[idx];
    let end = hold.source_start_sec + duration;
    hold.source_end_sec = Some(end);
    hold.timeline_end_sec += delta;
    let media = doc
        .assets
        .iter_mut()
        .find(|a| a.id == asset_id)
        .context("missing hold media")?;
    media.original_path = new_path();
    media.duration_sec = Some(end);
    shift_after_insert(doc, None, at, delta);
    Ok(())
}

/// Make room at `at` inside a draft still, or take some back. The words, the voices and the
/// camera after it move together, so a new take never touches what is already there.
pub fn stretch_hold(doc: &mut AxcutDocument, clip_id: &str, at: f64, delta: f64) -> Result<()> {
    use crate::audio_live::NARRATION as LANE;
    let host = doc.timeline.clips[index(doc, clip_id)?].clone();
    let length = host.timeline_end_sec - host.timeline_start_sec;
    if delta > 0. {
        resize_hold(doc, clip_id, length + delta)?;
    }
    crate::narration::split_takes(doc, clip_id, at);
    let after = |t: f64| t >= at - EPS;
    for track in doc.audio_tracks.iter_mut().filter(|t| crate::narration::on_clip(t, clip_id)) {
        if let (Some(start), Some(end)) = (track.source_start_sec, track.source_end_sec) {
            if after(start) {
                track.source_start_sec = Some(start + delta);
                track.source_end_sec = Some(end + delta);
                track.start_ms += delta * 1000.;
                track.end_ms += delta * 1000.;
            }
        }
    }
    let ruler = host.timeline_start_sec + at - host.source_start_sec;
    for mute in doc.timeline.mute_ranges.iter_mut().filter(|m| m.reason == LANE) {
        if mute.start_sec >= ruler - EPS && mute.end_sec <= host.timeline_end_sec + EPS {
            mute.start_sec += delta;
            mute.end_sec += delta;
        }
    }
    let asset_id = isolate_clip(doc, clip_id)?;
    if let Some(tr) = doc.transcripts.iter_mut().find(|t| t.asset_id == asset_id) {
        for word in tr.words.iter_mut().filter(|w| after(w.start_sec)) {
            word.start_sec += delta;
            word.end_sec += delta;
        }
    }
    for erased in doc.timeline.erased_narration.iter_mut().filter(|e| e.clip_id == clip_id && after(e.word.start_sec)) {
        erased.word.start_sec += delta;
        erased.word.end_sec += delta;
    }
    let track = doc.assets.iter_mut().find(|a| a.id == asset_id).and_then(|a| a.camera_track.as_mut());
    if let Some(track) = track {
        track.stretch(at, delta);
    }
    if delta < 0. {
        resize_hold(doc, clip_id, length + delta)?;
    }
    Ok(())
}

fn shift_after_insert(
    doc: &mut AxcutDocument,
    split: Option<(&str, &str, f64)>,
    at: f64,
    duration: f64,
) {
    doc.timeline.clips = resequence_clips(&doc.timeline.clips);
    fan_out_and_rederive_regions(doc, split, at, duration);
}

/// Duplicate the occurrence and its narration decisions. The new clip points
/// to the same media until the first transcript edit isolates its metadata.
pub fn duplicate_clip(doc: &mut AxcutDocument, clip_id: &str) -> Result<String> {
    let idx = index(doc, clip_id)?;
    duplicate_at(doc, idx, idx + 1)
}

/// Paste a copy at the end of the timeline, with the same per-clip links as
/// Duplicate. Both actions preserve the source video and avoid paid generation.
pub fn append_duplicate(doc: &mut AxcutDocument, clip_id: &str) -> Result<String> {
    let idx = index(doc, clip_id)?;
    duplicate_at(doc, idx, doc.timeline.clips.len())
}

fn duplicate_at(doc: &mut AxcutDocument, idx: usize, placement: usize) -> Result<String> {
    let clip_id = doc.timeline.clips[idx].id.clone();
    let mut copy = doc.timeline.clips[idx].clone();
    let start = copy.timeline_start_sec;
    let end = copy.timeline_end_sec;
    let duration = end - start;
    let at = doc.timeline.clips[placement - 1].timeline_end_sec;
    let shift = at - start;
    ensure!(
        duration.is_finite() && duration > 0.,
        "invalid clip duration"
    );
    let id = next_unique_id("clip");
    copy.id = id.clone();
    crate::timeline::pills::prepare_clip_edit(doc);
    scope_asset_trims(doc, &copy.asset_id);
    doc.timeline.clips.insert(placement, copy);
    shift_after_insert(doc, None, at, duration);
    let trims: Vec<_> = doc
        .timeline
        .trim_ranges
        .iter()
        .filter(|t| t.clip_id.as_ref() == Some(&clip_id))
        .cloned()
        .map(|mut t| {
            t.id = next_unique_id("trim");
            t.clip_id = Some(id.clone());
            t
        })
        .collect();
    doc.timeline.trim_ranges.extend(trims);
    let erased: Vec<_> = doc
        .timeline
        .erased_narration
        .iter()
        .filter(|e| e.clip_id == clip_id)
        .cloned()
        .map(|mut e| {
            e.clip_id = id.clone();
            e
        })
        .collect();
    doc.timeline.erased_narration.extend(erased);
    macro_rules! copy_regions {
        ($items:expr, $prefix:literal) => {{
            let items = $items;
            let copies: Vec<_> = items
                .iter()
                .filter(|r| r.clip_id.as_ref() == Some(&clip_id))
                .cloned()
                .map(|mut r| {
                    r.id = next_unique_id($prefix);
                    r.clip_id = Some(id.clone());
                    r.start_ms += shift * 1000.;
                    r.end_ms += shift * 1000.;
                    r
                })
                .collect();
            items.extend(copies);
        }};
    }
    copy_regions!(&mut doc.audio_tracks, "audio");
    // Imported music keeps playing across the clips: only a voice belongs to its clip.
    let music = crate::document::AudioTrackKind::Music;
    doc.audio_tracks.retain(|t| t.kind != music || t.clip_id.as_ref() != Some(&id));
    copy_regions!(&mut doc.zoom_ranges, "zoom");
    copy_regions!(&mut doc.annotations, "ann");
    if let Some(layouts) = &mut doc.layout_regions {
        copy_regions!(layouts, "layout");
    }
    if let Some(effects) = &mut doc.shader_effect_ranges {
        copy_regions!(effects, "shader");
    }
    for ranges in [
        &mut doc.timeline.mute_ranges,
        &mut doc.timeline.speed_ranges,
        &mut doc.timeline.caption_ranges,
    ] {
        let copied: Vec<_> = ranges
            .iter()
            .filter(|r| r.start_sec < end - EPS && r.end_sec > start + EPS)
            .map(|r| AxcutRange {
                start_sec: r.start_sec.max(start) + shift,
                end_sec: r.end_sec.min(end) + shift,
                reason: r.reason.clone(),
            })
            .collect();
        ranges.extend(copied);
    }
    crate::timeline::pills::sync_speed_cache(doc);
    Ok(id)
}

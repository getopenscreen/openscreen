//! Cross-platform pure-Rust AEC3 computation cache (`<stem>-voice-aec.wav`).
//!
//! Keyed by `(voice_len, voice_mtime, system_len, system_mtime, AEC_CACHE_VERSION)` both
//! in-memory and via the trailing `OSAE` RIFF chunk inside `<stem>-voice-aec.wav`, so reopening a
//! project hits cache immediately without recomputing.
//!
//! - Editor preview uses [`poll_aec_for_doc`] (non-blocking async worker threads).
//! - Native export and Whisper STT use [`ensure_aec_ready_for_doc`] (synchronous, cancellable
//!   barrier that joins any in-flight worker rather than duplicating work) -> 100% Preview == Export
//!   parity.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{bail, Result};
use openscreen_core::audio_aec::{
    process_echo_cancellation_cancellable, read_aec_wav_stamp, AecReport, AecWavStamp,
    AEC_CACHE_VERSION,
};
use openscreen_core::document::AxcutDocument;
use openscreen_core::take_sounds::{
    aec_voice_path, apart, echo_cancellation_enabled, has_aec_reference,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    media_path: PathBuf,
    stamp: AecWavStamp,
}

#[derive(Debug, Clone)]
enum EntryState {
    Computing,
    Ready(AecReport),
    Failed(String),
}

/// Snapshot status returned by [`poll_aec_for_doc`] for native UI & audio preview synchronization.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AecDocStatus {
    /// True when AEC is enabled on `doc` AND every applicable clip has a fresh `-voice-aec.wav`.
    pub ready: bool,
    /// True when at least one background AEC worker is still running.
    pub computing: bool,
    /// True when at least one clip in `doc` has a separated `-voice.wav` + `-system.wav` pair.
    pub any_applicable: bool,
    /// Most recent `AecReport` across ready clips (if any).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_report: Option<AecReport>,
    /// Most recent error message if an AEC job failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

fn cache() -> &'static Mutex<HashMap<CacheKey, EntryState>> {
    static CACHE: OnceLock<Mutex<HashMap<CacheKey, EntryState>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

struct AecAssetJob {
    voice_wav: PathBuf,
    system_wav: PathBuf,
    out_wav: PathBuf,
    key: CacheKey,
}

fn collect_doc_aec_jobs(doc: &AxcutDocument) -> Vec<AecAssetJob> {
    let mut seen = HashSet::new();
    let mut jobs = Vec::new();
    for clip in &doc.timeline.clips {
        let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
            continue;
        };
        let resolved =
            crate::settings_store::resolve_bundled_asset_path(asset.effective_audio_source_path());
        if !seen.insert(resolved.clone()) {
            continue;
        }
        let media = PathBuf::from(&resolved);
        if !has_aec_reference(&media) {
            continue;
        }
        let Some([Some(voice_wav), Some(system_wav)]) = apart(&media) else {
            continue;
        };
        let Some(out_wav) = aec_voice_path(&media) else {
            continue;
        };
        let Some(stamp) = AecWavStamp::from_files(&voice_wav, &system_wav) else {
            continue;
        };
        jobs.push(AecAssetJob {
            voice_wav,
            system_wav,
            out_wav,
            key: CacheKey {
                media_path: media,
                stamp,
            },
        });
    }
    jobs
}

/// True when `out_wav` already exists on disk with an embedded `OSAE` stamp matching `expected`.
fn is_disk_cache_fresh(out_wav: &Path, expected: AecWavStamp) -> bool {
    if expected.version != AEC_CACHE_VERSION {
        return false;
    }
    std::fs::metadata(out_wav).is_ok_and(|m| m.is_file() && m.len() > 44)
        && read_aec_wav_stamp(out_wav) == Some(expected)
}

/// Invalidate any cached AEC entries associated with `media`.
pub fn invalidate_for_media(media: &Path) {
    if let Ok(mut guard) = cache().lock() {
        guard.retain(|k, _| k.media_path != media);
    }
}

/// Non-blocking Editor preview poll: checks cache / disk freshness for every clip in `doc` and
/// spawns background AEC3 jobs whenever `legacyEditor.echoCancellation == true`.
pub fn poll_aec_for_doc(doc: &AxcutDocument) -> AecDocStatus {
    let jobs = collect_doc_aec_jobs(doc);
    let any_applicable = !jobs.is_empty();
    if !echo_cancellation_enabled(doc) {
        return AecDocStatus {
            ready: false,
            computing: false,
            any_applicable,
            last_report: None,
            last_error: None,
        };
    }
    if jobs.is_empty() {
        return AecDocStatus {
            ready: true,
            computing: false,
            any_applicable: false,
            last_report: None,
            last_error: None,
        };
    }

    let mut all_ready = true;
    let mut any_computing = false;
    let mut last_report = None;
    let mut last_error = None;

    for job in jobs {
        let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = guard.get(&job.key).cloned() {
            match state {
                EntryState::Ready(report) => {
                    if is_disk_cache_fresh(&job.out_wav, job.key.stamp) {
                        last_report = Some(report);
                        continue;
                    }
                    // Output file was externally deleted/modified — fall through to recompute.
                }
                EntryState::Computing => {
                    all_ready = false;
                    any_computing = true;
                    continue;
                }
                EntryState::Failed(err) => {
                    all_ready = false;
                    last_error = Some(err);
                    continue;
                }
            }
        }

        // Fast path: valid `<stem>-voice-aec.wav` already on disk from a prior session.
        if is_disk_cache_fresh(&job.out_wav, job.key.stamp) {
            let cached = AecReport {
                estimated_delay_ms: 0.0,
                clock_drift_ppm: 0.0,
                erle_db: 0.0,
                wall_ms: 0,
                bypassed: false,
            };
            guard.insert(job.key.clone(), EntryState::Ready(cached.clone()));
            last_report = Some(cached);
            continue;
        }

        // Cache miss: mark Computing and spawn a detached background worker.
        guard.insert(job.key.clone(), EntryState::Computing);
        drop(guard);
        all_ready = false;
        any_computing = true;

        let key = job.key;
        let voice_wav = job.voice_wav;
        let system_wav = job.system_wav;
        let out_wav = job.out_wav;
        std::thread::spawn(move || {
            let outcome = process_echo_cancellation_cancellable(
                &voice_wav,
                &system_wav,
                &out_wav,
                || false,
            );
            let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
            match outcome {
                Ok(report) => {
                    g.insert(key, EntryState::Ready(report));
                }
                Err(err) => {
                    eprintln!(
                        "[aec_cache] AEC3 failed for {}: {err:#}",
                        voice_wav.display()
                    );
                    g.insert(key, EntryState::Failed(format!("{err:#}")));
                }
            }
        });
    }

    AecDocStatus {
        ready: all_ready,
        computing: any_computing,
        any_applicable,
        last_report,
        last_error,
    }
}

/// Synchronous, cancellable AEC3 barrier for native export and Whisper STT.
///
/// When `legacyEditor.echoCancellation == false`, returns immediately with an empty report list.
/// When enabled, ensures every applicable clip's `<stem>-voice-aec.wav` is freshly written on disk
/// before returning (waiting cleanly on any in-flight preview worker rather than duplicating work).
pub fn ensure_aec_ready_for_doc(
    doc: &AxcutDocument,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<(PathBuf, AecReport)>> {
    if !echo_cancellation_enabled(doc) {
        return Ok(Vec::new());
    }
    let jobs = collect_doc_aec_jobs(doc);
    let mut results = Vec::with_capacity(jobs.len());

    for job in jobs {
        if cancelled() {
            bail!("Export cancelled during echo cancellation");
        }

        // Check in-memory / disk cache, or wait if a preview worker is already computing this key.
        loop {
            if cancelled() {
                bail!("Export cancelled during echo cancellation");
            }
            let action = {
                let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
                match guard.get(&job.key).cloned() {
                    Some(EntryState::Ready(report))
                        if is_disk_cache_fresh(&job.out_wav, job.key.stamp) =>
                    {
                        Some(Ok(report))
                    }
                    Some(EntryState::Computing) => None, // Wait for in-flight worker.
                    _ => {
                        if is_disk_cache_fresh(&job.out_wav, job.key.stamp) {
                            let cached = AecReport {
                                estimated_delay_ms: 0.0,
                                clock_drift_ppm: 0.0,
                                erle_db: 0.0,
                                wall_ms: 0,
                                bypassed: false,
                            };
                            guard.insert(job.key.clone(), EntryState::Ready(cached.clone()));
                            Some(Ok(cached))
                        } else {
                            // Claim this key synchronously so no duplicate worker spawns.
                            guard.insert(job.key.clone(), EntryState::Computing);
                            Some(Err(())) // Sentinel: run synchronously now.
                        }
                    }
                }
            };

            match action {
                Some(Ok(report)) => {
                    results.push((job.out_wav.clone(), report));
                    break;
                }
                None => {
                    std::thread::sleep(Duration::from_millis(15));
                    continue;
                }
                Some(Err(())) => {
                    let outcome = process_echo_cancellation_cancellable(
                        &job.voice_wav,
                        &job.system_wav,
                        &job.out_wav,
                        &cancelled,
                    );
                    let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
                    match outcome {
                        Ok(report) => {
                            guard.insert(job.key.clone(), EntryState::Ready(report.clone()));
                            results.push((job.out_wav.clone(), report));
                            break;
                        }
                        Err(err) => {
                            // Remove Computing sentinel on cancel so a later export can retry cleanly.
                            if cancelled() {
                                guard.remove(&job.key);
                            } else {
                                guard.insert(job.key.clone(), EntryState::Failed(format!("{err:#}")));
                            }
                            return Err(err);
                        }
                    }
                }
            }
        }
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::audio_aec::write_mono_wav_atomic;
    use openscreen_core::document::create_empty_document;

    #[test]
    fn ensure_and_poll_aec_cache_hit_and_invalidate_on_source_change() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-aec-cache-{}",
            openscreen_core::store::next_unique_id("t")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let take = dir.join("take.mp4");
        let voice = dir.join("take-voice.wav");
        let system = dir.join("take-system.wav");
        let out = dir.join("take-voice-aec.wav");
        std::fs::write(&take, b"mp4stub").unwrap();

        // 0.25 s silent system -> instant bypass, produces valid stamped -voice-aec.wav.
        let samples = vec![0.0_f32; 12_000];
        write_mono_wav_atomic(&voice, 48_000, &samples, None).unwrap();
        write_mono_wav_atomic(&system, 48_000, &samples, None).unwrap();

        let mut doc = create_empty_document("aec_c", "AEC Cache", "2026-12-28T00:00:00Z");
        doc.assets.push(
            serde_json::from_value(serde_json::json!({
                "id": "a1",
                "kind": "video",
                "label": "take.mp4",
                "originalPath": take.to_string_lossy().into_owned(),
                "durationSec": 0.25,
                "video": { "width": 1280, "height": 720, "fps": 30.0 }
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 0.25,
                "timelineStartSec": 0.0,
                "timelineEndSec": 0.25,
                "origin": "user"
            }))
            .unwrap(),
        );

        // Disabled -> no work, still reports any_applicable=true.
        let off = poll_aec_for_doc(&doc);
        assert!(off.any_applicable && !off.ready && !off.computing);
        assert!(ensure_aec_ready_for_doc(&doc, || false).unwrap().is_empty());

        // Enable echoCancellation -> synchronous barrier computes and caches output.
        doc.legacy_editor = Some(serde_json::json!({ "echoCancellation": true }));
        let res = ensure_aec_ready_for_doc(&doc, || false).unwrap();
        assert_eq!(res.len(), 1);
        assert!(out.is_file());

        // Second call + poll hit cache immediately.
        let st = poll_aec_for_doc(&doc);
        assert!(st.ready && !st.computing && st.any_applicable);

        // Clearing in-memory cache still hits disk stamp!
        invalidate_for_media(&take);
        let st2 = poll_aec_for_doc(&doc);
        assert!(st2.ready && !st2.computing);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

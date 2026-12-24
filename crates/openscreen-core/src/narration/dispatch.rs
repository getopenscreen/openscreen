//! Project-level API shared with the native editors and MCP.
//! A command edits a scratch document and only publishes a valid result.
use super::*;
use crate::narration_dsl::{NarrationEdit, NarrationLayer, NarrationMode, NarrationTarget};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

pub fn inspect(doc: &AxcutDocument) -> Result<Value> {
    let sheet = Sheet::new(doc);
    let pieces: Vec<_> = sheet
        .pieces
        .iter()
        .map(|p| {
            let c = &doc.timeline.clips[p.clip];
            json!({
               "clipId":c.id, "wordId":p.word, "start":p.range.start,"end":p.range.end,"letters":p.letters,
               "startSec":p.time.start,"endSec":p.time.end,
               "sourceStartSec":source(c,p.time.start),"sourceEndSec":source(c,p.time.end),
               "inserted":c.inserted_speech.is_some(),"status":super::review::status(p, Default::default()),"silence":p.gap(),"edited":p.edited,"erased":p.erased.is_some(),
               "voiceRequested":p.synth,"cameraRequested":p.camera,"generatedVoice":p.generated,
               "hasVoice":p.has_voice,"hasCamera":p.has_camera
            })
        })
        .collect();
    let cuts:Vec<_>=sheet.cuts.iter().enumerate().filter_map(|(index,t)| {
        let c=doc.timeline.clips.iter().find(|c|c.timeline_start_sec<=t.start+EPS && c.timeline_end_sec>t.start+EPS)?;
        Some(json!({"text":sheet.cut_text(index),"clipId":c.id,"sourceSec":source(c,t.start),"startSec":t.start,"endSec":t.end}))
    }).collect();
    Ok(json!({
        "text":sheet.text.iter().collect::<String>(), "pieces":pieces, "cuts":cuts,
        "writingText": sheet.writing_text(),
        "untranscribed": sheet.untranscribed(doc).map(|c| &c.id),
        "speechPreview": sheet.speech_preview(),
        "cameraPassages": crate::narration_dsl::camera_passages(doc),
        "requests": requests_for_sheet(doc,&sheet)
    }))
}

fn select(session: &mut Session<'_>, sheet: &Sheet, target: NarrationTarget) -> Result<()> {
    ensure!(
        target.start <= target.end && target.end <= sheet.text.len(),
        "Selection is outside the transcript"
    );
    session.narration.place(sheet, target.start, false);
    session.narration.caret = target.end;
    Ok(())
}

pub fn edit(doc: &mut AxcutDocument, command: NarrationEdit) -> Result<Value> {
    use NarrationEdit::*;
    let sheet = Sheet::new(doc);
    let mut candidate = doc.clone();
    let mut editor = Editor::default();
    let mut s = Session::new(&mut candidate, &mut editor, "en");
    let mut extended_by = 0.;
    match command {
        Take {
            at_sec,
            mode,
            duration_sec,
            text,
            voice_path,
        } => {
            s.narration_accept_take(
                at_sec,
                mode == NarrationMode::Insert,
                duration_sec,
                &text,
                voice_path.as_deref(),
            )?;
        }
        Write {
            target,
            mode,
            text,
            extend_if_needed,
        } => {
            ensure!(!text.is_empty(), "Use erase or cut for deletion");
            select(&mut s, &sheet, target)?;
            s.narration.mode = match mode {
                NarrationMode::Insert => Mode::Insert,
                NarrationMode::Overtype => Mode::Overtype,
            };
            s.narration_type(&text)?;
            // A stateless client cannot return to this typing run later.
            // Reuse the editor action while the current segment is known.
            if extend_if_needed && s.narration_shortage() > EPS {
                let current = Sheet::new(s.doc);
                let before = crate::audio_live::raw_timeline_duration_sec(s.doc);
                s.apply(&current, Action::Extend)?;
                extended_by = crate::audio_live::raw_timeline_duration_sec(s.doc) - before;
            }
        }
        Erase { target } | Cut { target } => {
            select(&mut s, &sheet, target)?;
            s.narration_erase(true, matches!(command, Cut { .. }))?;
        }
        SetMedia {
            target,
            voice,
            camera,
        } => {
            ensure!(
                voice.is_some() || camera.is_some(),
                "Specify voice or camera"
            );
            select(&mut s, &sheet, target)?;
            s.set_media(&sheet, voice, camera)?;
        }
        Fill { voice, camera } => {
            ensure!(voice || camera, "Specify voice or camera");
            if voice {
                s.apply(&sheet, Action::CompleteVoice)?;
            }
            if camera {
                let next = Sheet::new(s.doc);
                s.apply(&next, Action::CompleteCamera)?;
            }
        }
        Duplicate { clip_id } => {
            crate::narration_clips::duplicate_clip(s.doc, &clip_id)?;
        }
        Restore {
            clip_id,
            source_sec,
            layer,
        } => {
            let c = doc
                .timeline
                .clips
                .iter()
                .find(|c| c.id == clip_id)
                .context("Unknown clip")?;
            ensure!(
                source_sec.is_finite()
                    && source_sec >= c.source_start_sec
                    && source_sec < c.resolved_source_end_sec(),
                "Time outside the source range"
            );
            let at = raw(c, source_sec);
            let action = match layer {
                NarrationLayer::Cut => {
                    let cut = sheet
                        .cuts
                        .iter()
                        .find(|t| t.start <= at + EPS && at < t.end)
                        .context("No cut at this position")?;
                    Action::RestoreCut { start: cut.start }
                }
                NarrationLayer::Camera => {
                    // A rendered passage can span words, pauses and cuts. Resolve
                    // that source range directly, independent of text boundaries.
                    let span = crate::narration_dsl::camera_spans(doc, c)
                        .into_iter()
                        .find(|range| range.contains(&source_sec))
                        .context("No generated camera at this position")?;
                    Action::RestoreCamera { clip_id, span }
                }
                NarrationLayer::Voice => {
                    let piece = sheet
                        .pieces
                        .iter()
                        .find(|p| {
                            doc.timeline.clips[p.clip].id == clip_id
                                && p.time.start <= at + EPS
                                && at < p.time.end
                        })
                        .context("No transcript at this position")?;
                    let span = source(c, piece.time.start)..source(c, piece.time.end);
                    Action::RestoreRow { clip_id, span }
                }
            };
            s.apply(&sheet, action)?;
            ensure!(s.changed, "Nothing to restore");
        }
    }
    let missing = s.narration_shortage();
    let caret = s.narration.caret;
    validate_document(&candidate)?;
    let mut result = inspect(&candidate)?;
    result["caret"] = json!(caret);
    result["shortageSec"] = json!(missing);
    result["extendedBySec"] = json!(extended_by);
    *doc = candidate;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_words_rejoins_the_take_at_its_original_sample_offset() -> Result<()> {
        let mut initial = migrate_v2_project_to_axcut_document(
            r#"{"version":2,"videoPath":"screen.mp4"}"#,
            "test",
            "Take",
            "2026-01-01T00:00:00Z",
        )?;
        let clip_id = initial.timeline.clips[0].id.clone();
        initial.timeline.clips[0].timeline_end_sec = 10.;
        initial.timeline.clips[0].source_end_sec = Some(10.);
        initial.assets[0].duration_sec = Some(10.);
        edit(
            &mut initial,
            NarrationEdit::Take {
                at_sec: 1.75,
                mode: NarrationMode::Overtype,
                duration_sec: 3.329251700680272,
                text: "1, 2, 3.".into(),
                voice_path: Some("voice.wav".into()),
            },
        )?;
        edit(
            &mut initial,
            NarrationEdit::Duplicate {
                clip_id: clip_id.clone(),
            },
        )?;
        let take = &initial.audio_tracks[0];
        let copy = &initial.audio_tracks[1];
        let sheet = Sheet::new(&initial);
        let words: Vec<_> = sheet
            .pieces
            .iter()
            .filter(|p| p.clip == 0 && !p.gap())
            .collect();
        assert_eq!(words.len(), 3);
        for (start, end, reverse) in [(0, 2, false), (0, 2, true), (1, 1, false)] {
            let mut doc = initial.clone();
            let target = NarrationTarget {
                start: words[start].range.start,
                end: words[end].range.end,
            };
            edit(&mut doc, NarrationEdit::Erase { target })?;
            for _ in 0..3 {
                let current = Sheet::new(&doc);
                let mut gaps = current
                    .pieces
                    .iter()
                    .filter(|p| p.clip == 0 && p.erased.is_some());
                let gap = if reverse { gaps.next_back() } else { gaps.next() };
                let Some(gap) = gap else { break };
                let source_sec = (gap.time.start + gap.time.end) / 2.;
                edit(
                    &mut doc,
                    NarrationEdit::Restore {
                        clip_id: clip_id.clone(),
                        source_sec,
                        layer: NarrationLayer::Voice,
                    },
                )?;
            }
            assert_eq!(Sheet::new(&doc).text, sheet.text);
            assert!(doc.audio_tracks.contains(copy));
            assert_eq!(doc.audio_tracks.len(), 2);
            let restored = doc
                .audio_tracks
                .iter()
                .find(|t| t.clip_id == take.clip_id)
                .unwrap();
            assert_eq!(restored.offset_ms, take.offset_ms);
            assert_eq!(restored.source_start_sec, take.source_start_sec);
            assert_eq!(restored.source_end_sec, take.source_end_sec);
        }

        // A later edit to an adjacent fragment must survive the restore.
        let mut doc = initial.clone();
        let target = NarrationTarget {
            start: words[1].range.start,
            end: words[1].range.end,
        };
        edit(&mut doc, NarrationEdit::Erase { target })?;
        assert_eq!(doc.audio_tracks, initial.audio_tracks);
        assert_eq!(doc.timeline.mute_ranges, initial.timeline.mute_ranges);
        doc = crate::narration::review::Plan::with_strategy(&doc, false, false)?.into_document();
        let tail = doc
            .audio_tracks
            .iter_mut()
            .find(|t| t.clip_id == take.clip_id && t.source_end_sec == take.source_end_sec)
            .unwrap();
        tail.gain_db = -6.;
        let tail = tail.clone();
        edit(
            &mut doc,
            NarrationEdit::Restore {
                clip_id,
                source_sec: words[1].time.start,
                layer: NarrationLayer::Voice,
            },
        )?;
        assert!(doc.audio_tracks.contains(&tail));
        assert!(doc.audio_tracks.contains(copy));
        assert_eq!(doc.audio_tracks.len(), 3);
        Ok(())
    }
}

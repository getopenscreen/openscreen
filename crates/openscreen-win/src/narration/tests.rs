use super::*;
use crate::{
    theme::ThemeMode,
    ui_model::{compute_editor_layout, create_demo_project_document, ControlVisual},
};
use openscreen_core::commands::{apply_command_raw, DocumentCommand};
use openscreen_core::document::*;
use std::ops::Range;

fn state() -> EditorPilotState {
    let mut doc = create_demo_project_document();
    doc.timeline.trim_ranges.clear();
    doc.timeline.speed_ranges.clear();
    let mut st = EditorPilotState::new(doc, ThemeMode::Dark, "fr");
    st.mode = EditorWorkspaceMode::Edit;
    st.inspector_open = true;
    st.facet = InspectorFacet::Transcript;
    st
}
fn word(st: &EditorPilotState, i: usize, text: &str) -> Range<usize> {
    let s = Sheet::new(&st.doc);
    s.pieces
        .iter()
        .find(|p| p.clip == i && s.slice(p.range.clone()) == text)
        .unwrap_or_else(|| {
            panic!(
                "Missing {text} in clip {i}, sheet {:?}",
                s.slice(0..s.text.len())
            )
        })
        .range
        .clone()
}
fn select(st: &mut EditorPilotState, r: Range<usize>) {
    let s = Sheet::new(&st.doc);
    st.narration_place(&s, r.start, false);
    if !r.is_empty() {
        st.narration_place(&s, r.end, true);
    }
}
fn duration(st: &EditorPilotState) -> f64 {
    st.doc.timeline.clips.last().unwrap().timeline_end_sec
}
fn roundtrip(st: &mut EditorPilotState) {
    let bytes = serde_json::to_vec(&st.doc).unwrap();
    st.doc = serde_json::from_slice(&bytes).unwrap();
    validate_document(&st.doc).unwrap();
    st.narration = Default::default();
}

#[test]
fn library_append_preserves_source_words_and_leaves_prior_cuts_on_the_original() {
    use openscreen_core::timeline::append_video_asset;
    let mut st = state();
    let first = st.doc.timeline.clips[0].clone();
    let id = first.asset_id.clone();
    st.doc.timeline.trim_ranges.push(AxcutTrimRange {
        id: "tail".into(),
        asset_id: id.clone(),
        clip_id: None,
        start_sec: 10.,
        end_sec: 12.4,
        reason: "legacy".into(),
        origin: RegionOrigin::User,
    });
    let second = append_video_asset(&mut st.doc, &id).unwrap();
    assert_ne!(second, first.id);
    assert_eq!(st.doc.timeline.trim_ranges[0].clip_id.as_ref(), Some(&first.id));
    let added = &st.doc.timeline.clips[1];
    assert_eq!(added.timeline_start_sec, 12.4);
    assert_eq!(added.timeline_end_sec, 24.8);
    assert_eq!(added.word_refs.len(), st.doc.transcripts[0].words.len());
    assert!(!added.word_refs.is_empty());
    roundtrip(&mut st);
    let r = word(&st, 1, "Welcome");
    select(&mut st, r);
    st.narration_type("Bonjour").unwrap();
    assert_eq!(word(&st, 0, "Welcome").len(), 7);
    assert_eq!(word(&st, 1, "Bonjour").len(), 7);
    assert_ne!(st.doc.timeline.clips[1].asset_id, id);
    let before = st.doc.clone();
    assert_eq!(append_video_asset(&mut st.doc, "missing"), None);
    assert_eq!(st.doc, before);
}

#[test]
fn silent_insert_survives_erase_save_cut_restore_and_timeline_delete() {
    let mut st = state();
    st.narration_accept_take(2.4, true, 3., "Voici une pause", None)
        .unwrap();
    let hold = st.doc.timeline.clips[1].id.clone();
    let r = word(&st, 1, "Voici").start..word(&st, 1, "pause").end;
    select(&mut st, r);
    st.narration_erase(true, false).unwrap();
    roundtrip(&mut st);
    assert!((duration(&st) - 15.4).abs() < EPS);
    let s = Sheet::new(&st.doc);
    let gaps: Vec<_> = s.pieces.iter().filter(|p| p.clip == 1).collect();
    assert_eq!(gaps.len(), 3);
    assert!(gaps.iter().all(|p| p.gap()));
    assert!(s.cuts.is_empty());
    assert!(st.doc.timeline.trim_ranges.is_empty());
    select(&mut st, gaps[1].range.clone());
    st.narration_erase(true, true).unwrap();
    let trim = &st.doc.timeline.trim_ranges[0];
    assert_eq!(trim.clip_id.as_ref(), Some(&hold));
    assert!((trim.end_sec - trim.start_sec - 1.).abs() < EPS);
    let sheet = Sheet::new(&st.doc);
    assert_eq!(sheet.cuts.len(), 1);
    assert_eq!(sheet.pieces.iter().filter(|p| p.clip == 1).count(), 2);
    st.narration_action(Action::RestoreCut {
        start: sheet.cuts[0].start,
    });
    assert_eq!(
        Sheet::new(&st.doc)
            .pieces
            .iter()
            .filter(|p| p.clip == 1)
            .count(),
        3
    );
    assert!(st.doc.timeline.trim_ranges.is_empty());
    assert!((duration(&st) - 15.4).abs() < EPS);
    apply_command_raw(&mut st.doc, DocumentCommand::DeleteClip { clip_id: hold }).unwrap();
    assert!((duration(&st) - 12.4).abs() < EPS);
    assert_eq!(st.doc.timeline.clips.len(), 1);
    assert!(Sheet::new(&st.doc).cuts.is_empty());
}

#[test]
fn successive_cuts_span_occurrences_and_undo_redo_is_native() {
    let mut st = state();
    st.narration_accept_take(1., true, 1.5, "un deux", None)
        .unwrap();
    let r = word(&st, 1, "deux");
    select(&mut st, r.end..r.end);
    for _ in 0..3 {
        st.narration_erase(true, true).unwrap();
    }
    assert_eq!(st.doc.timeline.trim_ranges.len(), 3);
    assert_eq!(
        st.doc.timeline.trim_ranges[2].clip_id.as_deref(),
        Some("clip_1")
    );
    let after = Sheet::new(&st.doc);
    assert_eq!(
        after.cuts.len(),
        openscreen_core::timeline::pills::trim_pills(&st.doc).len()
    );
    assert!(!after.slice(0..after.text.len()).contains("deux"));
    assert!(!after.pieces.iter().any(|p| p.clip == 1));
    st.undo().unwrap();
    assert_eq!(st.doc.timeline.trim_ranges.len(), 2);
    st.redo().unwrap();
    assert_eq!(st.doc.timeline.trim_ranges.len(), 3);
    st.doc.timeline.trim_ranges.clear();
    let r = word(&st, 0, "to").start..word(&st, 2, "OpenScreen").end;
    select(&mut st, r);
    st.narration_erase(false, true).unwrap();
    assert_eq!(st.doc.timeline.trim_ranges.len(), 3);
    st.undo().unwrap();
    assert!(st.doc.timeline.trim_ranges.is_empty());
}

#[test]
fn shared_source_duplicate_caption_voice_and_cuts_are_local() {
    let mut st = state();
    st.selected_id = Some("clip_1".into());
    assert!(st.duplicate_selected_region());
    st.selected_id = None;
    let original = st.doc.timeline.clips[0].asset_id.clone();
    let r = word(&st, 1, "OpenScreen");
    select(&mut st, r);
    assert_eq!(st.narration.mode, Mode::Overtype);
    st.narration_type("Écran").unwrap();
    assert!(st.narration_requests().iter().all(|r| !r.voice));
    assert_eq!(st.doc.timeline.clips[0].asset_id, original);
    assert_ne!(st.doc.timeline.clips[1].asset_id, original);
    let r = word(&st, 1, "Écran");
    select(&mut st, r);
    st.narration_action(Action::Retake);
    assert_eq!(
        st.narration_requests().iter().filter(|r| r.voice).count(),
        1
    );
    st.narration_erase(true, true).unwrap();
    roundtrip(&mut st);
    let s = Sheet::new(&st.doc);
    assert!(!s.slice(0..s.text.len()).contains("Écran"));
    assert_eq!(s.cuts.len(), 1);
    assert!(s.cuts[0].start > 12.4);
    assert!(!word(&st, 0, "OpenScreen").is_empty());
    assert!(st.narration_requests().iter().all(|r| !r.voice));
    let r = word(&st, 1, "GPU");
    select(&mut st, r);
    st.narration_erase(true, false).unwrap();
    assert!(st
        .doc
        .timeline
        .mute_ranges
        .iter()
        .all(|r| r.start_sec > 12.4));
    assert_eq!(st.doc.timeline.mute_ranges.len(), 1);
    assert!((duration(&st) - 24.8).abs() < EPS);
    assert!(!word(&st, 0, "GPU").is_empty());
}

#[test]
fn overtype_silence_then_insert_inside_it_never_restyles_the_line() {
    let mut st = state();
    let s = Sheet::new(&st.doc);
    st.narration_place(&s, s.at_time(7.6), false);
    assert_eq!(st.narration.mode, Mode::Overtype);
    st.narration_place(&s, s.at_time(9.6), true);
    let (a, t, ins) = st.narration_target(&s);
    assert!((a - 7.6).abs() < EPS && (a + t - 9.6).abs() < EPS && !ins);
    st.narration_type("Café complet").unwrap();
    assert!((duration(&st) - 12.4).abs() < EPS);
    let at = word(&st, 0, "Café").start + 2;
    select(&mut st, at..at);
    let before = st.doc.clone();
    st.narration_action(Action::Mode(Mode::Overtype));
    st.narration_action(Action::Mode(Mode::Insert));
    assert_eq!(st.doc, before);
    for c in "très bien".chars() {
        st.narration_type(&c.to_string()).unwrap();
    }
    assert_eq!(st.doc.timeline.clips.len(), 3);
    assert!((duration(&st) - 13.2).abs() < EPS);
    assert!(!word(&st, 0, "Ca").is_empty());
    assert!(!word(&st, 2, "fé").is_empty());
    assert!(!word(&st, 1, "très").is_empty());
    st.undo().unwrap();
    assert_eq!(st.doc, before);
}

#[test]
fn duplicate_hold_keeps_independent_cuts_and_words_after_save() {
    let mut st = state();
    st.narration_accept_take(0., true, 2.4, "Une autre phrase", None)
        .unwrap();
    st.selected_id = Some(st.doc.timeline.clips[0].id.clone());
    assert!(st.duplicate_selected_region());
    st.selected_id = None;
    let r = word(&st, 1, "autre");
    select(&mut st, r);
    st.narration_erase(true, true).unwrap();
    let r = word(&st, 1, "phrase");
    select(&mut st, r);
    st.narration_erase(true, false).unwrap();
    roundtrip(&mut st);
    let s = Sheet::new(&st.doc);
    assert!(!word(&st, 0, "autre").is_empty());
    assert!(!s
        .pieces
        .iter()
        .any(|p| p.clip == 1 && s.slice(p.range.clone()) == "autre"));
    assert!(!word(&st, 0, "phrase").is_empty());
    assert!(s.pieces.iter().any(|p| p.clip == 1 && p.gap()));
    assert!((duration(&st) - 17.2).abs() < EPS);
    let layout = compute_editor_layout(&st, 1440., 900.);
    assert!(layout.inspector_controls.iter().any(|c| matches!(
        c.action,
        crate::ui_model::InspectorControlAction::Narration(Action::RestoreCut { .. })
    )));
    assert!(!layout.inspector_controls.iter().any(|c| matches!(
        c.visual,
        ControlVisual::ProseWord {
            offset: Some(_),
            trimmed: true,
            ..
        }
    )));
}

#[cfg(all(windows, feature = "compositor-bridge"))]
#[test]
#[ignore = "uses the D3D11 compositor and FFmpeg binaries"]
fn export_screen_duplicate_silence_and_trimmed_hold() {
    use openscreen_app::{narration_clips::pending_hold, settings_store::find_ffmpeg_binary};
    use openscreen_core::audio_live::total_programme_duration_sec_for_doc;
    use std::{fs, process::Command};
    let ff = find_ffmpeg_binary().unwrap();
    let dir = std::env::temp_dir().join(openscreen_core::store::next_unique_id("narration-export"));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("source.mp4");
    let out = dir.join("edited.mp4");
    let result = Command::new(&ff)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=480x270:rate=30:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=600:sample_rate=48000:duration=2",
            "-c:v",
            "mpeg4",
            "-q:v",
            "3",
            "-c:a",
            "aac",
        ])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let mut st = state();
    st.doc.zoom_ranges.clear();
    st.doc.annotations.clear();
    let asset = &mut st.doc.assets[0];
    asset.original_path = file.to_string_lossy().into();
    asset.duration_sec = Some(2.);
    asset.video = Some(AxcutAssetVideo {
        codec: "mpeg4".into(),
        width: 480,
        height: 270,
        fps: 30.,
    });
    asset.audio = Some(AxcutAssetAudio {
        codec: "aac".into(),
        sample_rate: 48000,
        channels: 1,
    });
    let clip = &mut st.doc.timeline.clips[0];
    clip.timeline_end_sec = 2.;
    clip.source_end_sec = Some(2.);
    let (mut tr, ids) = crate::transcript_ops::build_multi_cue_transcript(
        &asset.id,
        &[(0., 1., "premier".into()), (1., 2., "second".into())],
        "fr",
    );
    for w in &mut tr.words {
        w.source = Some(WordSource::Asr);
    }
    st.doc.transcripts = vec![tr];
    clip.word_refs = ids;
    st.selected_id = Some(clip.id.clone());
    assert!(st.duplicate_selected_region());
    let r = word(&st, 1, "premier");
    select(&mut st, r);
    st.narration_erase(true, false).unwrap();
    st.narration_accept_take(2., true, 1.5, "un deux", None)
        .unwrap();
    let r = word(&st, 1, "un");
    select(&mut st, r);
    st.narration_erase(true, true).unwrap();
    roundtrip(&mut st);
    let hold = pending_hold(&st.doc, &st.doc.timeline.clips[1].id).unwrap();
    assert!(!hold.output.exists());
    let duration = total_programme_duration_sec_for_doc(&st.doc);
    assert!((duration - 4. - 1.5 * 4. / 7.).abs() < EPS);
    let done =
        crate::compositor_bridge::export_project_video(&st.doc, "mp4", 320, 180, 30, &out, |_| {})
            .unwrap();
    eprintln!("{done}");
    // A small 16:9 export must keep its declared size. Clamping just
    // the height in the native writer used to turn it into a 4:3 video.
    let first = Command::new(&ff)
        .args(["-v", "error", "-i"])
        .arg(&out)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    assert!(first.status.success());
    assert_eq!(first.stdout.len(), 320 * 180 * 3);
    let result = Command::new(&ff)
        .args(["-v", "error", "-i"])
        .arg(&out)
        .args(["-vn", "-ac", "1", "-ar", "48000", "-f", "s16le", "-"])
        .output()
        .unwrap();
    let samples: Vec<_> = result
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| i16::from_le_bytes(*p) as f64)
        .collect();
    let actual = samples.len() as f64 / 48000.;
    assert!(
        (actual - duration).abs() < 0.1,
        "expected {duration}, got {actual}"
    );
    let rms = |t: f64| {
        let i = (t * 48000.) as usize;
        (samples[i..i + 4800].iter().map(|x| x * x).sum::<f64>() / 4800.).sqrt()
    };
    for (t, audible) in [
        (0.5, true),
        (1.6, true),
        (2.3, false),
        (duration - 1.6, false),
        (duration - 0.6, true),
    ] {
        let level = rms(t);
        eprintln!("t={t:.3}s RMS={level:.1}");
        assert!(
            if audible { level > 100. } else { level < 5. },
            "at {t:.3} expected audible={audible} got RMS {level}"
        );
    }
    for p in [file, out, hold.output] {
        fs::remove_file(p).unwrap();
    }
    let _ = fs::remove_dir(dir);
}

#[test]
fn typo_correction_stays_in_the_same_hold_and_can_extend_it() {
    let mut st = state();
    let at = word(&st, 0, "Welcome").start;
    select(&mut st, at..at);
    st.narration_type("Voilà une phrasx").unwrap();
    let id = st.doc.timeline.clips[1].id.clone();
    let d = duration(&st);
    st.narration_erase(true, false).unwrap();
    assert!((duration(&st) - d).abs() < EPS);
    st.narration_type("e entière").unwrap();
    assert_eq!(st.doc.timeline.clips.len(), 3);
    assert_eq!(st.doc.timeline.clips[1].id, id);
    assert_eq!(
        st.doc.timeline.clips[1]
            .inserted_speech
            .as_ref()
            .unwrap()
            .text,
        "Voilà une phrase entière"
    );
    assert!(duration(&st) > d);
    let r = word(&st, 1, "entière");
    select(&mut st, r);
    st.narration_erase(true, true).unwrap();
    let id = st.doc.timeline.trim_ranges[0].id.clone();
    let lay = compute_editor_layout(&st, 1440., 900.);
    let pill = lay.pills.iter().find(|p| p.id == id).unwrap();
    let trim = &st.doc.timeline.trim_ranges[0];
    let expected = (trim.end_sec - trim.start_sec) / duration(&st) * lay.scrub_track.width as f64;
    assert!((pill.rect.width as f64 - expected).abs() < 0.01);
    st.selected_id = Some(id);
    st.apply_panel_action(crate::ui_model::InspectorControlAction::DeleteSelectedRegion);
    assert!(Sheet::new(&st.doc).cuts.is_empty());
}

#[test]
fn selection_across_two_clips_behaves_the_same_typed_and_pasted() {
    let run = |paste: bool| {
        let mut st = state();
        st.selected_id = Some("clip_1".into());
        st.duplicate_selected_region();
        st.selected_id = None;
        let before = st.doc.clone();
        let r = word(&st, 0, "editor.").start..word(&st, 1, "to").end;
        select(&mut st, r);
        let text = "Voilà une phrase entière";
        if paste {
            st.narration_type(text).unwrap();
        } else {
            for c in text.chars() {
                st.narration_type(&c.to_string()).unwrap();
            }
        }
        let s = Sheet::new(&st.doc);
        assert_eq!(st.doc.timeline.clips.len(), 2);
        assert!((duration(&st) - 24.8).abs() < EPS);
        assert!(s
            .slice(0..s.text.len())
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains(text));
        let out = s.text;
        st.undo().unwrap();
        assert_eq!(st.doc, before);
        out
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn overtype_selection_preserves_the_whole_word_and_the_interior_caret() {
    let mut st = state();
    let welcome = word(&st, 0, "Welcome");
    let time = Sheet::new(&st.doc).piece(welcome.start).unwrap().time.clone();
    select(&mut st, welcome.start..welcome.start + 1);
    st.narration_type("w").unwrap();
    assert_eq!(word(&st, 0, "welcome"), welcome);
    assert_eq!(st.narration.caret, welcome.start + 1);
    assert_eq!(Sheet::new(&st.doc).piece(welcome.start).unwrap().time, time);
    st.narration_type("é").unwrap();
    assert_eq!(word(&st, 0, "wéelcome").len(), 8);
    st.narration_erase(true, false).unwrap();
    assert_eq!(st.narration.caret, welcome.start + 1);
    st.narration_type("à").unwrap();
    assert_eq!(word(&st, 0, "wàelcome").len(), 8);
    let tr = &st.doc.transcripts[0];
    assert!(tr.segments.iter().any(|s| s.text == "wàelcome"));
    assert!(st.narration_requests().iter().all(|r| !r.voice));
    roundtrip(&mut st);
    restore_at(&mut st, 0, (time.start + time.end) / 2.0);
    assert_eq!(word(&st, 0, "Welcome"), welcome);
    assert!(!word(&st, 0, "to").is_empty());
}

#[test]
fn overtype_selection_across_word_boundaries_retains_both_outer_fragments() {
    let mut st = state();
    let r = word(&st, 0, "Welcome").start + 3..word(&st, 0, "to").start + 1;
    select(&mut st, r.clone());
    st.narration_type("l hell").unwrap();
    assert_eq!(word(&st, 0, "Well").len(), 4);
    assert_eq!(word(&st, 0, "hello").len(), 5);
    assert_eq!(st.narration.caret, r.start + 6);
    roundtrip(&mut st);
    assert!(!word(&st, 0, "OpenScreen").is_empty());
}

#[test]
fn overtype_can_cross_a_space_within_speech_and_keeps_cue_order() {
    let mut st = state();
    let at = word(&st, 0, "to").start;
    select(&mut st, at..at);
    st.narration.switch(Mode::Overtype);
    st.narration_type("by A").unwrap();
    assert!(!word(&st, 0, "by").is_empty());
    assert!(!word(&st, 0, "ApenScreen").is_empty());
    assert!(st.narration_requests().iter().all(|r| !r.voice));
    let tr = &st.doc.transcripts[0];
    assert!(tr
        .segments
        .windows(2)
        .all(|s| s[0].end_sec <= s[1].start_sec + EPS));
    assert_eq!(
        tr.segments
            .iter()
            .flat_map(|seg| seg.word_ids.clone())
            .collect::<Vec<_>>(),
        st.doc.timeline.clips[0].word_refs
    );
}

#[test]
fn trailing_silence_keeps_its_start_and_a_distinct_end_for_typing_and_mic() {
    let mut st = state();
    let s = Sheet::new(&st.doc);
    let last = s.pieces.last().unwrap();
    assert!(last.gap());
    let end = duration(&st);
    assert!((s.at(last.range.start) - last.time.start).abs() < EPS);
    assert_eq!(s.at_time(end), s.text.len());
    assert!((s.at(s.text.len()) - end).abs() < EPS);
    st.narration_place(&s, last.range.start, false);
    assert_eq!(st.narration.mode, Mode::Overtype);
    st.narration_place(&s, s.text.len(), false);
    let (a, available, insert) = st.narration_target(&s);
    assert!(insert && (a - end).abs() < EPS && available < EPS);
    st.narration_type("Suite").unwrap();
    let hold = st.doc.timeline.clips.last().unwrap();
    assert!(hold.is_synth_speech());
    assert!((hold.timeline_start_sec - end).abs() < EPS);
}

#[test]
fn recognition_is_bound_to_the_requested_occurrence_even_when_selection_moves() {
    let mut st = state();
    let mut tr = st.doc.transcripts.first().unwrap().clone();
    let original = st.doc.timeline.clips[0].clone();
    assert_eq!(tr.asset_id, original.asset_id);
    let mut other = original.clone();
    other.id = "copy".into();
    other.word_refs.clear();
    st.doc.timeline.clips.push(other);
    tr.words[0].text = "Recognized".into();
    openscreen_app::local_stt::apply_recognition(&mut st.doc, tr.clone(), Some("copy")).unwrap();
    let copy = st.doc.timeline.clips.last().unwrap();
    assert_ne!(copy.asset_id, original.asset_id);
    assert!(!copy.word_refs.is_empty());
    assert_eq!(st.doc.timeline.clips[0], original);
    assert_eq!(st.doc.transcripts[0].words[0].text, "Welcome");
    let after = st.doc.clone();
    assert!(openscreen_app::local_stt::apply_recognition(&mut st.doc, tr, Some("copy")).is_err());
    assert_eq!(st.doc, after);
}

#[test]
fn erasing_a_phrase_mutes_between_words_and_restores_exact_word_bounds() {
    let mut st = state();
    st.doc.transcripts[0].words[0].end_sec = 0.75;
    let original = st.doc.transcripts[0].words.clone();
    assert!((original[1].start_sec - 0.80).abs() < EPS);
    let r = word(&st, 0, "Welcome").start..word(&st, 0, "to").end;
    select(&mut st, r);
    st.narration_erase(true, false).unwrap();
    roundtrip(&mut st);
    assert_eq!(st.doc.timeline.mute_ranges.len(), 1);
    let mute = &st.doc.timeline.mute_ranges[0];
    assert!((mute.start_sec - 0.30).abs() < EPS);
    assert!((mute.end_sec - original[1].end_sec).abs() < EPS);
    let id = st.doc.timeline.clips[0].id.clone();
    st.narration_action(Action::RestoreRow { clip_id: id, span: 0.3..1.0 });
    assert!(st.doc.timeline.mute_ranges.is_empty());
    assert_eq!(st.doc.transcripts[0].words, original);
}

#[test]
fn restore_after_typo_then_phrase_erase_removes_the_inter_word_mute() {
    let mut st = state();
    st.doc.transcripts[0].words[0].end_sec = 0.75;
    let original = st.doc.transcripts[0].words.clone();
    let at = word(&st, 0, "Welcome").start;
    select(&mut st, at..at);
    st.narration.switch(Mode::Overtype);
    st.narration_type("WEL").unwrap();
    let r = word(&st, 0, "WELcome").start..word(&st, 0, "to").end;
    select(&mut st, r);
    st.narration_erase(true, false).unwrap();
    roundtrip(&mut st);
    let id = st.doc.timeline.clips[0].id.clone();
    st.narration_action(Action::RestoreRow { clip_id: id, span: 0.3..1.0 });
    assert!(st.doc.timeline.mute_ranges.is_empty(), "{:?}", st.doc.timeline.mute_ranges);
    assert_eq!(st.doc.transcripts[0].words, original);
}

#[test]
fn deleting_a_hold_inside_a_word_rejoins_the_original_token() {
    let mut st = state();
    roundtrip(&mut st);
    let r = word(&st, 0, "Welcome");
    let original = st.doc.transcripts.clone();
    select(&mut st, r.start + 2..r.start + 2);
    st.narration_type("Pause").unwrap();
    roundtrip(&mut st);
    let clip_id = st.doc.timeline.clips[1].id.clone();
    apply_command_raw(&mut st.doc, DocumentCommand::DeleteClip { clip_id }).unwrap();
    roundtrip(&mut st);
    assert_eq!(word(&st, 0, "Welcome"), r);
    // The demo starts with timed words only. The first edit materializes its cue.
    assert_eq!(st.doc.transcripts[0].words, original[0].words);
    assert!(st.doc.transcripts[0].segments[0].text.starts_with("Welcome to "));
}

#[test]
fn partial_word_cut_restores_the_original_token_and_inserted_script_after_reload() {
    let mut st = state();
    st.narration_accept_take(2.4, true, 5.05, "This is a new recording.", None)
        .unwrap();
    roundtrip(&mut st);
    let r = word(&st, 1, "This");
    let pristine = st.doc.clone();
    select(&mut st, r.start + 1..r.end - 1);
    st.narration_erase(true, true).unwrap();
    roundtrip(&mut st);
    let s = Sheet::new(&st.doc);
    assert_eq!(s.cuts.len(), 1);
    let c = &st.doc.timeline.clips[1];
    let script = c.inserted_speech.as_ref().unwrap();
    assert_eq!(script.text, "This is a new recording.");
    st.narration_action(Action::RestoreCut { start: s.cuts[0].start });
    roundtrip(&mut st);
    assert_eq!(word(&st, 1, "This"), r);
    assert_eq!(st.doc.transcripts, pristine.transcripts);
    assert_eq!(st.doc.timeline.clips, pristine.timeline.clips);
}

#[test]
fn pressing_insert_in_a_precise_silence_preserves_the_anchor() {
    let mut st = state();
    let s = Sheet::new(&st.doc);
    st.narration_place(&s, s.at_time(7.6), false);
    st.narration_action(Action::Mode(Mode::Insert));
    st.narration_type("ici").unwrap();
    let id = st.doc.timeline.clips[1].id.clone();
    assert!((st.doc.timeline.clips[1].timeline_start_sec - 7.6).abs() < EPS);
    assert!(st.select_inserted_speech_clip(&id));
    assert!(st.narration_panel());
    assert!(st.duplicate_selected_region());
    assert!(st.narration_panel());
    assert!(!word(&st, 2, "ici").is_empty());
}

#[test]
fn microphone_take_hidden_from_drag_lanes_and_erase_keeps_footage() {
    let mut st = state();
    st.narration_accept_take(
        1.,
        true,
        1.25,
        "prise",
        Some(std::path::Path::new("prise.wav")),
    )
    .unwrap();
    let take = &st.doc.audio_tracks[0];
    assert!(openscreen_core::audio_live::is_narration(take));
    let layout = compute_editor_layout(&st, 1440., 900.);
    assert!(!layout.pills.iter().any(|p| p.id == take.id));
    let r = word(&st, 1, "prise");
    select(&mut st, r);
    st.narration_erase(true, false).unwrap();
    assert!(st.doc.audio_tracks.is_empty());
    assert!((duration(&st) - 13.65).abs() < EPS);
    assert!(Sheet::new(&st.doc)
        .pieces
        .iter()
        .any(|p| p.clip == 1 && p.gap()));
}

#[test]
fn timeline_selection_keeps_one_sheet_for_recordings_generated_clips_and_duplicates() {
    use crate::ui_model::{
        hit_test_editor_ui, InspectorControlAction, TimelinePillKind, UiControlHit,
    };
    let mut st = state();
    st.narration_accept_take(2.4, true, 2.4, "Ce passage est inséré", None)
        .unwrap();
    let inserted = st.doc.timeline.clips[1].id.clone();
    st.selected_id = Some(inserted.clone());
    assert!(st.duplicate_selected_region());
    let copy = st.doc.timeline.clips[2].id.clone();
    let next = st.doc.timeline.clips[3].id.clone();
    let meta = st.doc.timeline.clips[2].inserted_speech.as_mut().unwrap();
    meta.provider = "fal".to_owned();
    meta.mode = InsertedSpeechMode::Voice;
    // The caption preference and stale legacy selection must not choose an editor.
    st.caption_settings.caption_lane = "voiceover".into();
    st.selected_inserted_clip_id = Some(copy.clone());
    st.transcript_prose_selected_ids.push("w_0".into());
    st.transcript_insert_open = true;
    st.facet = InspectorFacet::Effects;
    let original = st.doc.clone();
    for id in [&copy, &inserted, &next, &copy, &inserted] {
        let lay = compute_editor_layout(&st, 1440., 900.);
        let pill = lay.pills.iter().find(|p| &p.id == id).unwrap();
        let hit = hit_test_editor_ui(
            &st,
            &lay,
            pill.rect.x + pill.rect.width / 2.,
            pill.rect.y + pill.rect.height / 2.,
        );
        assert_eq!(
            hit,
            Some(UiControlHit::TimelinePill {
                id: id.clone(),
                kind: TimelinePillKind::Clip
            })
        );
        assert!(st.select_timeline_clip(id));
        assert_eq!(st.selected_id.as_ref(), Some(id));
        assert!(st.narration_panel());
        assert_eq!(
            st.timeline_sec,
            st.doc
                .timeline
                .clips
                .iter()
                .find(|c| &c.id == id)
                .unwrap()
                .timeline_start_sec
        );
        assert!(st.selected_inserted_clip_id.is_none());
        assert!(st.transcript_prose_selected_ids.is_empty());
        assert!(st.focused_input.is_none());
        let lay = compute_editor_layout(&st, 1440., 900.);
        assert!(lay
            .inspector_controls
            .iter()
            .any(|c| c.action == InspectorControlAction::Narration(Action::Generate)));
        assert_eq!(
            lay.inspector_controls
                .iter()
                .filter(|c| c.id.starts_with("tr.clipHdr."))
                .count(),
            4
        );
        assert!(!lay
            .inspector_controls
            .iter()
            .any(|c| c.id == "tr.hint" || c.id.starts_with("tr.inline.")));
        assert!(lay.inspector_controls.iter().any(|c| c.active
            && matches!(
                c.visual,
                ControlVisual::ProseWord {
                    offset: Some(_),
                    ..
                }
            )));
        let s = Sheet::new(&st.doc);
        st.narration_place(&s, s.at_time(st.timeline_sec), false);
        assert!(st.narration_panel() && st.narration.focused && st.selected_id.is_none());
        assert_eq!(st.doc, original);
    }
    st.apply_panel_action(InspectorControlAction::SelectInsertedSpeechClip(copy));
    assert!(st.narration_panel());
    st.apply_panel_action(InspectorControlAction::OpenTranscriptInsertCard);
    assert!(st.narration_panel() && st.narration.focused);
    assert!(!st.transcript_insert_open);
    assert_eq!(st.doc, original);
}

#[test]
fn narrow_cut_is_painted_at_its_real_width() {
    let mut st = state();
    let r = word(&st, 0, "Welcome");
    select(&mut st, r.start..r.start + 1);
    st.narration_erase(true, true).unwrap();
    let lay = compute_editor_layout(&st, 1440., 900.);
    let trim = &st.doc.timeline.trim_ranges[0];
    let pill = lay.pills.iter().find(|p| p.id == trim.id).unwrap();
    let expected = (trim.end_sec - trim.start_sec) / duration(&st) * lay.scrub_track.width as f64;
    assert!(expected < 28. && (pill.rect.width as f64 - expected).abs() < 0.01);
}

#[test]
fn background_render_locks_only_the_transcript_and_keeps_cancel_available() {
    use crate::ui_model::{
        hit_test_editor_ui, resolve_editor_tooltip, InspectorControlAction as Hit, UiControlHit,
    };
    let mut st = state();
    st.narration.generation = Some(progress::Progress::new(true, false));
    st.open_narration_at_playhead();
    assert!(!st.narration.focused && !st.transcript_caret_ready_for_inline_typing());
    let before = st.doc.clone();
    st.narration_type("Suite").unwrap();
    st.narration_erase(true, true).unwrap();
    st.narration_action(Action::CompleteCamera);
    st.narration_action(Action::Mode(Mode::Insert));
    st.begin_inline_transcript_insert(None);
    assert!(!st.narration.focused && !st.transcript_insert_open);
    assert_eq!(st.doc, before);
    st.mode = EditorWorkspaceMode::Media;
    let media = compute_editor_layout(&st, 1440., 900.);
    let btn = media.media_regen_btn;
    assert!(btn.width > 0.);
    assert_eq!(
        hit_test_editor_ui(&st, &media, btn.x + 9., btn.y + 10.),
        None
    );
    assert_eq!(
        hit_test_editor_ui(
            &st,
            &media,
            media.mode_edit_btn.x + 20.,
            media.mode_edit_btn.y + 10.
        ),
        Some(UiControlHit::SetMode(EditorWorkspaceMode::Edit))
    );
    st.mode = EditorWorkspaceMode::Edit;
    st.select_inspector_facet(InspectorFacet::Effects);
    let lay = compute_editor_layout(&st, 1440., 900.);
    let (_, button) = lay
        .inspector_facet_btns
        .iter()
        .find(|(f, _)| *f == InspectorFacet::Transcript)
        .unwrap();
    let tip = resolve_editor_tooltip(&st, &lay, button.x + 12., button.y + 12.).unwrap();
    assert!(tip.text.contains("Vérification des sources"));
    st.select_inspector_facet(InspectorFacet::Transcript);
    let lay = compute_editor_layout(&st, 1440., 900.);
    assert!(lay.inspector_controls.iter().any(|c| c.id == "tr.progress"));
    assert!(lay
        .inspector_controls
        .iter()
        .any(|c| c.action == Hit::Narration(Action::Cancel)));
    assert!(lay
        .inspector_controls
        .iter()
        .filter(|c| c.id.starts_with("tr.word."))
        .all(|c| c.action == Hit::None));
    st.narration.generation = None;
    st.narration_type("Suite").unwrap();
    assert_ne!(st.doc, before);
}

#[test]
fn workspace_tabs_share_the_widest_label_and_stay_clickable_in_every_locale() {
    use crate::ui_model::{hit_test_editor_ui, UiControlHit};
    for &locale in crate::theme::SUPPORTED_LOCALES {
        let st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, locale);
        for width in [760., 1040., 1440., 1920.] {
            let layout = compute_editor_layout(&st, width, 900.);
            let tabs = [
                (layout.mode_media_btn, EditorWorkspaceMode::Media),
                (layout.mode_edit_btn, EditorWorkspaceMode::Edit),
                (layout.mode_rec_btn, EditorWorkspaceMode::Rec),
            ];
            let w = layout.mode_rec_btn.width;
            assert!(w >= 17., "{locale} @ {width}");
            for (r, mode) in tabs {
                assert_eq!(r.width, w, "{locale} @ {width}");
                assert_eq!(
                    hit_test_editor_ui(&st, &layout, r.x + 0.5 * w, r.y + r.height / 2.),
                    Some(UiControlHit::SetMode(mode)),
                    "{locale} @ {width}"
                );
            }
            if width == 1920. {
                assert!(st
                    .mode_labels()
                    .iter()
                    .all(|l| w >= l.chars().count() as f32 * 8. + 22.));
            }
        }
    }
}

#[test]
fn transcript_recorder_controls_and_localized_tabs_fit_at_desktop_scales() {
    use crate::ui_model::TimelinePillKind;
    let mut st = state();
    st.timeline_sec = 2.0;
    st.open_narration_at_playhead();
    assert!(st.narration_panel() && st.narration.focused);
    for width in [760., 900., 1024., 1040., 1200., 1270., 1440., 1920.] {
        let lay = compute_editor_layout(&st, width, 760.);
        assert!(lay.mode_switch_bg.x >= lay.project_badge_rect.x + lay.project_badge_rect.width);
        assert!(lay.mode_switch_bg.x + lay.mode_switch_bg.width <= lay.undo_btn.x);
        assert!(!lay
            .inspector_controls
            .iter()
            .any(|c| c.label == "Ctrl + Retour arrière"));
        assert!(!lay.inspector_controls.iter().any(|c| matches!(
            c.action,
            crate::ui_model::InspectorControlAction::Narration(Action::Mode(_))
        )));
        if width >= 1200. {
            assert!(
                lay.mode_rec_btn.width >= 95.,
                "{width} {:?}",
                lay.mode_rec_btn
            );
        }
    }
    st.rec_mic_level = 0.72;
    st.narration.recording = true;
    st.narration.elapsed = 3.12;
    let lay = compute_editor_layout(&st, 1270., 760.);
    let meter = lay
        .inspector_controls
        .iter()
        .find(|c| c.id == "tr.recording")
        .unwrap();
    assert_eq!(meter.slider_frac, 0.72);
    assert!(meter.label.contains("3,1 s"));
    st.narration.recording = false;
    st.dialog = crate::ui_model::ActiveDialog::NarrationVoice;
    st.narration.take_has_text = true;
    let lay = compute_editor_layout(&st, 1270., 760.);
    assert!(lay.dialog_controls.iter().any(|c| c.label == "Texte seul"));
    assert!(lay
        .dialog_controls
        .iter()
        .any(|c| c.label == "Garder la voix"));
    assert!(lay
        .dialog_controls
        .iter()
        .any(|c| c.label.starts_with("Réécouter")));
    assert!(!lay.inspector_controls.iter().any(|c| matches!(
        c.action,
        crate::ui_model::InspectorControlAction::Narration(Action::Keep(_))
    )));
    assert!(!lay.pills.iter().any(|p| p.kind == TimelinePillKind::Audio));
    assert!(crate::ui_model::hit_test_editor_ui(&st, &lay, 1., 1.).is_none());
    st.narration.take_has_text = false;
    let lay = compute_editor_layout(&st, 1270., 760.);
    assert!(lay.dialog_controls.iter().any(|c| c.label == "Annuler"));
    assert!(!lay.dialog_controls.iter().any(|c| c.label == "Texte seul"));
}

#[test]
fn microphone_commits_text_then_binds_audio_as_one_undo() {
    for insert in [false, true] {
        let mut st = state();
        let original = st.doc.clone();
        let at = if insert { 2.1 } else { 7.6 };
        st.narration_accept_take(at, insert, 1.8, "Bonjour ici", None)
            .unwrap();
        let count = st.doc.timeline.clips.len();
        let index = if insert { 1 } else { 0 };
        assert_eq!(count, if insert { 3 } else { 1 });
        assert!(!word(&st, index, "Bonjour").is_empty());
        assert!(st.doc.audio_tracks.is_empty());
        let positions = st.doc.timeline.clips.clone();
        st.keep_recorded_voice(at, 1.8, std::path::Path::new("local.wav"))
            .unwrap();
        assert_eq!(st.doc.timeline.clips, positions);
        assert_eq!(st.doc.audio_tracks.len(), 1);
        assert!(!word(&st, index, "Bonjour").is_empty());
        assert!(!st.narration_requests().iter().any(|r| r.voice));
        st.undo().unwrap();
        assert_eq!(st.doc.timeline.clips, original.timeline.clips);
        assert_eq!(st.doc.transcripts, original.transcripts);
        assert!(st.doc.audio_tracks.is_empty());
    }
}

#[test]
fn silence_uses_the_caret_or_selection_for_typing_and_recording() {
    let mut st = state();
    let s = Sheet::new(&st.doc);
    let at = s.at_time(7.6);
    st.narration_place(&s, at, false);
    let (a, t, insert) = st.narration_target(&s);
    assert!(!insert && (a - 7.6).abs() < EPS && (a + t - 12.4).abs() < EPS);
    let end = s.at_time(9.6);
    for range in [at..end, end..at] {
        st.narration_place(&s, range.start, false);
        st.narration_place(&s, range.end, true);
        let (a, t, insert) = st.narration_target(&s);
        assert!(!insert && (a - 7.6).abs() < EPS && (t - 2.).abs() < EPS);
        st.narration_action(Action::Mode(Mode::Insert));
        let (a, _, insert) = st.narration_target(&s);
        assert!(insert && (a - 7.6).abs() < EPS);
    }
}

#[test]
fn plain_backspace_at_the_end_of_a_silence_cuts_only_that_interval() {
    let mut st = state();
    let erased = word(&st, 0, "to");
    select(&mut st, erased);
    st.narration_erase(true, false).unwrap();
    let muted = st.doc.clone();
    assert!(st.doc.timeline.trim_ranges.is_empty());
    let after = word(&st, 0, "OpenScreen").start;
    select(&mut st, after..after);
    st.narration_erase(true, false).unwrap();
    let sheet = Sheet::new(&st.doc);
    assert_eq!(sheet.cuts.len(), 1);
    assert!((sheet.cuts[0].start - 0.8).abs() < EPS);
    assert!((sheet.cuts[0].end - 1.).abs() < EPS);
    assert_eq!(st.doc.transcripts, muted.transcripts);
    assert_eq!(
        st.doc.timeline.erased_narration,
        muted.timeline.erased_narration
    );
    st.narration_action(Action::RestoreCut {
        start: sheet.cuts[0].start,
    });
    assert_eq!(st.doc, muted);
    restore_at(&mut st, 0, 0.9);
    assert!(!word(&st, 0, "to").is_empty());
}

#[test]
fn plain_backspace_removes_only_selected_dots_and_preserves_a_mixed_selection_duration() {
    let mut st = state();
    let s = Sheet::new(&st.doc);
    select(&mut st, s.at_time(7.6)..s.at_time(9.6));
    st.narration_erase(true, false).unwrap();
    let compact = Sheet::new(&st.doc);
    assert_eq!(compact.cuts.len(), 1);
    assert!((compact.cuts[0].start - 7.6).abs() < EPS && (compact.cuts[0].end - 9.6).abs() < EPS);
    st.undo().unwrap();
    let at = word(&st, 0, "editor.").start;
    select(&mut st, at..s.at_time(8.6));
    st.narration_erase(true, false).unwrap();
    assert!(st.doc.timeline.trim_ranges.is_empty());
    assert!(!st.doc.timeline.mute_ranges.is_empty());
    assert!((duration(&st) - 12.4).abs() < EPS);
}

#[cfg(windows)]
#[test]
fn transcript_voice_dialog_fits_even_at_high_dpi() {
    let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().unwrap();
    let mut st = state();
    st.dialog = crate::ui_model::ActiveDialog::NarrationVoice;
    st.narration.take_has_text = true;
    for (width, height, dpi) in [(1270, 760, 96.), (1440, 900, 120.), (1536, 960, 144.)] {
        let (_, layout) = gpu.render_to_bgra_pixels(width, height, dpi, &st).unwrap();
        let body = layout.dialog_panel.unwrap();
        let mut buttons = 0;
        for c in &layout.dialog_controls {
            if let crate::ui_model::InspectorControlAction::Narration(
                Action::Keep(_) | Action::Listen,
            ) = c.action
            {
                buttons += 1;
                assert!(c.rect.x >= body.x && c.rect.x + c.rect.width <= body.x + body.width + 0.1);
                assert!(
                    c.rect.y >= body.y && c.rect.y + c.rect.height <= body.y + body.height + 0.1
                );
            }
        }
        assert_eq!(buttons, 3);
    }
}

#[test]
fn short_transcript_keeps_space_for_at_least_one_line_and_all_visible_controls() {
    let mut st = state();
    let sheet = Sheet::new(&st.doc);
    st.narration_place(&sheet, sheet.at_time(7.6), false);
    for width in [260., 300., 360., 600.] {
        for mode in [Mode::Insert, Mode::Overtype] {
            st.narration_action(Action::Mode(mode));
            let body = crate::ui_model::RectF {
                x: 0.,
                y: 0.,
                width,
                height: 198.,
            };
            // The floating controls follow a visible selection. Simulate the
            // scroll performed by the shell to reveal an off-screen playhead.
            st.inspector_scroll_y = 0.;
            let initial = crate::narration_view::controls(&st, body).0;
            let row = crate::narration_view::row_at(&initial, st.narration.caret).unwrap();
            st.inspector_scroll_y = row.y;
            let list = crate::narration_view::controls(&st, body).0;
            let top = crate::narration_view::footer_y(&list).unwrap();
            let popup = crate::narration_view::menu(&list).unwrap();
            assert!(popup.rect.y >= body.y && popup.rect.y + popup.rect.height <= top + 0.1);
            assert!(top >= 36., "{width}, {top}");
            let tools: Vec<_> = list
                .iter()
                .skip_while(|c| c.id != "tr.menu")
                .skip(1)
                .take_while(|c| c.id != "tr.footer")
                .collect();
            assert_eq!(tools.len(), 3);
            use crate::ui_model::InspectorControlAction::Narration;
            for (item, action) in tools.iter().zip([
                Action::Mode(Mode::Insert),
                Action::Mode(Mode::Overtype),
                Action::Cut,
            ]) {
                assert_eq!(item.action, Narration(action));
                assert_eq!(item.rect.y, tools[0].rect.y);
                assert!(item.rect.x + item.rect.width <= popup.rect.x + popup.rect.width);
            }
            assert_eq!(popup.rect.height, 40.);
            assert!(popup.rect.width <= 252.);
            for c in list.iter().skip_while(|c| c.id != "tr.footer") {
                assert!(c.rect.y + c.rect.height <= body.height + 0.01, "{}", c.id);
            }
        }
    }
}

#[test]
fn existing_synthetic_clip_only_schedules_a_new_render_on_explicit_request() {
    let mut st = state();
    st.narration_accept_take(1., true, 1.8, "ancien passage", None)
        .unwrap();
    let clip = &mut st.doc.timeline.clips[1];
    let id = clip.id.clone();
    clip.inserted_speech.as_mut().unwrap().mode = InsertedSpeechMode::Voice;
    assert!(!st.narration_requests().iter().any(|r| r.voice));
    let r = word(&st, 1, "passage");
    st.narration.media_status = "Médias appliqués au montage.".into();
    select(&mut st, r.clone());
    assert!(st.narration.media_status.is_empty());
    st.narration_action(Action::Retake);
    roundtrip(&mut st);
    let requests: Vec<_> = st
        .narration_requests()
        .into_iter()
        .filter(|r| r.voice)
        .collect();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].clip_id, id);
    assert_eq!(requests[0].text, "passage");
    select(&mut st, r);
    st.narration_action(Action::Retake);
    assert!(!st.narration_requests().iter().any(|r| r.voice));
}

#[test]
fn pointer_deletes_one_word_but_keyboard_backspace_erases_one_letter() {
    let mut st = state();
    let r = word(&st, 0, "to"); // A 200 ms word, shorter than an ordinary gap.
    select(&mut st, r.start..r.start);
    st.narration_action(Action::Erase);
    let s = Sheet::new(&st.doc);
    assert!(!s.slice(0..s.text.len()).contains(" to "));
    assert!(!word(&st, 0, "Welcome").is_empty());
    assert!(!word(&st, 0, "OpenScreen").is_empty());
    assert!(s.piece(st.narration.caret).unwrap().erased.is_some());
    assert!(st.doc.timeline.trim_ranges.is_empty());
    assert!((duration(&st) - 12.4).abs() < EPS);
    restore_at(&mut st, 0, 0.9);
    assert_eq!(word(&st, 0, "to"), r);
    assert!(st.doc.timeline.mute_ranges.is_empty());
    select(&mut st, r.end..r.end);
    st.narration_erase(true, false).unwrap();
    assert_eq!(word(&st, 0, "t").len(), 1);
    assert!(st.doc.timeline.mute_ranges.is_empty());
    st.undo().unwrap();
    select(&mut st, r.start..r.start);
    st.narration_action(Action::Cut);
    let trim = &st.doc.timeline.trim_ranges[0];
    assert!((trim.start_sec - 0.8).abs() < EPS && (trim.end_sec - 1.).abs() < EPS);
    st.narration_action(Action::RestoreCut { start: 0.8 });
    let r = word(&st, 0, "OpenScreen");
    select(&mut st, r.start + 2..r.start + 5);
    st.narration_action(Action::Cut);
    let trim = &st.doc.timeline.trim_ranges[0];
    assert!((trim.start_sec - 1.16).abs() < EPS && (trim.end_sec - 1.4).abs() < EPS);
}

#[test]
fn restore_a_take_after_save_and_duplication_keeps_offset_and_unrelated_edits() {
    use openscreen_core::audio_live::resolve_audio_mix;
    let mut st = state();
    st.narration_accept_take(
        2.,
        true,
        3.,
        "Un petit mot ici",
        Some(std::path::Path::new("prise.wav")),
    )
    .unwrap();
    let id = st.doc.timeline.clips[1].id.clone();
    let r = word(&st, 1, "petit").start..word(&st, 1, "mot").end;
    let span = Sheet::new(&st.doc).selection_time(r.clone());
    let at = span.start + 0.1;
    let original = resolve_audio_mix(&st.doc, at, false).tracks[0].clone();
    select(&mut st, r);
    st.narration_action(Action::Erase);
    assert!(resolve_audio_mix(&st.doc, at, false).tracks.is_empty());
    openscreen_app::narration_clips::duplicate_clip(&mut st.doc, &id).unwrap();
    let unrelated = word(&st, 0, "Welcome");
    select(&mut st, unrelated);
    st.narration_action(Action::Cut);
    let trims = st.doc.timeline.trim_ranges.clone();
    roundtrip(&mut st);
    let s = Sheet::new(&st.doc);
    st.narration_place(&s, s.at_time(at + 3.), false);
    restore_at(&mut st, 2, at - 2.);
    assert_eq!(st.doc.timeline.trim_ranges, trims);
    assert!(resolve_audio_mix(&st.doc, at, false).tracks.is_empty());
    let mix = resolve_audio_mix(&st.doc, at + 3., false);
    assert_eq!(mix.tracks.len(), 1);
    assert_eq!(mix.tracks[0].asset_id, original.asset_id);
    assert!((mix.tracks[0].source_time_sec - original.source_time_sec).abs() < 0.001);
    assert!(!word(&st, 2, "petit").is_empty());
    let second = span.end - 0.1;
    assert!(resolve_audio_mix(&st.doc, second + 3., false)
        .tracks
        .is_empty());
    restore_at(&mut st, 2, second - 2.);
    assert!(!word(&st, 2, "mot").is_empty());
    assert!(st
        .doc
        .timeline
        .erased_narration
        .iter()
        .all(|e| e.clip_id == id));
    assert!(st.narration_requests().iter().all(|r| !r.voice));
    st.undo().unwrap();
    assert!(resolve_audio_mix(&st.doc, second + 3., false)
        .tracks
        .is_empty());
    assert_eq!(resolve_audio_mix(&st.doc, at + 3., false).tracks.len(), 1);
    st.undo().unwrap();
    assert!(resolve_audio_mix(&st.doc, at + 3., false).tracks.is_empty());
    st.redo();
    st.redo();
    roundtrip(&mut st);
    assert!(!word(&st, 2, "mot").is_empty());
}

#[test]
fn explicit_restore_replaces_overtype_and_keeps_unrelated_silences() {
    let mut st = state();
    for term in ["Welcome", "to", "OpenScreen"] {
        let r = word(&st, 0, term);
        select(&mut st, r);
        st.narration_action(Action::Erase);
    }
    assert_eq!(st.doc.timeline.mute_ranges.len(), 1);
    let s = Sheet::new(&st.doc);
    st.narration_place(&s, s.at_time(0.9), false);
    restore_at(&mut st, 0, 0.9);
    assert_eq!(st.doc.timeline.mute_ranges.len(), 2);
    assert_eq!(word(&st, 0, "to").len(), 2);
    let s = Sheet::new(&st.doc);
    st.narration_place(&s, s.at_time(1.3), false);
    st.narration_type("Bonjour").unwrap();
    assert!(!word(&st, 0, "Bonjour").is_empty());
    restore_at(&mut st, 0, 1.3);
    assert!(!word(&st, 0, "OpenScreen").is_empty());
    assert_eq!(st.doc.timeline.mute_ranges.len(), 1);
    let s = Sheet::new(&st.doc);
    assert!(!s.slice(0..s.text.len()).contains("Welcome"));
    assert!(!s.slice(0..s.text.len()).contains("Bonjour"));
}

#[test]
fn transcript_mic_shortcut_is_scoped_to_idle_or_recording_and_ignores_key_repeat() {
    let mut n = Editor::default();
    assert_eq!(n.mic_action(false), Some(Action::Mic));
    n.recording = true;
    assert_eq!(n.mic_action(true), None);
    assert_eq!(n.mic_action(false), Some(Action::Stop));
    n.recording = false;
    n.transcribing = true;
    assert_eq!(n.mic_action(false), None);
    n.transcribing = false;
    n.generation_open = true;
    assert_eq!(n.mic_action(false), None);
    let map = crate::shortcuts_store::ShortcutMap::default();
    assert!(map
        .match_keydown(Editor::MIC_KEY, true, false, false)
        .is_none());
}

#[test]
fn floating_menu_does_not_move_words_or_change_scroll_and_has_distinct_scopes() {
    use crate::narration_view::{controls, footer_y, menu, offset};
    use crate::ui_model::{InspectorControlAction as Hit, RectF};
    for width in [260., 350., 532.] {
        let mut st = state();
        let body = RectF {
            x: 8.,
            y: 58.,
            width,
            height: 245.,
        };
        let positions = |s: &EditorPilotState| {
            let (items, h) = controls(s, body);
            (
                items
                    .iter()
                    .filter(|c| offset(c).is_some())
                    .map(|c| c.rect)
                    .collect::<Vec<_>>(),
                h,
            )
        };
        let original = positions(&st);
        let r = word(&st, 0, "OpenScreen");
        select(&mut st, r.start..r.start);
        let items = controls(&st, body).0;
        let popup = menu(&items).unwrap().rect;
        for mode in [Mode::Insert, Mode::Overtype] {
            let item = items
                .iter()
                .find(|c| c.action == Hit::Narration(Action::Mode(mode)))
                .unwrap();
            assert!(popup.contains(item.rect.x + 1., item.rect.y + 1.));
            assert_eq!(item.active, mode == Mode::Insert);
        }
        let word_tools = items;
        assert!(word_tools
            .iter()
            .any(|c| c.action == Hit::Narration(Action::Erase)
                && c.value_label.contains("OpenScreen")
                && c.value_label.contains("caractère")));
        assert_eq!(positions(&st), original);
        select(&mut st, r);
        assert_eq!(positions(&st), original);
        let items = controls(&st, body).0;
        let bar = menu(&items).unwrap();
        assert_eq!(menu(&word_tools).unwrap().rect, bar.rect);
        assert!(bar.rect.y >= body.y && bar.rect.y + bar.rect.height <= footer_y(&items).unwrap());
        for (command, key) in [
            (Action::Erase, "Retour arrière"),
            (Action::Cut, "Ctrl + Retour arrière"),
        ] {
            let action = Hit::Narration(command);
            let caret = word_tools.iter().find(|c| c.action == action).unwrap();
            let selected = items.iter().find(|c| c.action == action).unwrap();
            assert_eq!(caret.label, key);
            assert_eq!(caret.label, selected.label);
            assert_eq!(caret.rect, selected.rect);
            assert_eq!(caret.visual, selected.visual);
            for controls in [&word_tools, &items] {
                assert_eq!(controls.iter().filter(|c| c.label == key).count(), 1);
            }
        }
        for cmd in [Action::Erase, Action::Cut, Action::Retake] {
            let c = items
                .iter()
                .find(|c| c.action == Hit::Narration(cmd.clone()))
                .unwrap();
            assert!(bar.rect.contains(c.rect.x + 1., c.rect.y + 1.));
            assert!(c.rect.x + c.rect.width <= body.x + body.width);
        }
        st.narration.dragging = true;
        assert!(menu(&controls(&st, body).0).is_none());
        assert_eq!(positions(&st), original);
        st.narration.dragging = false;
        st.narration_action(Action::Erase);
        let items = controls(&st, body).0;
        assert!(items
            .iter()
            .any(|c| matches!(c.action, Hit::Narration(Action::RestoreRow { .. }))));
        assert!(items
            .iter()
            .any(|c| c.action == Hit::Narration(Action::Cut)));
    }
}

#[cfg(windows)]
#[test]
fn transcript_popover_in_native_renderer_fits_the_inspector_at_different_scales() {
    use crate::ui_model::{hit_test_editor_ui, InspectorControlAction as Hit, UiControlHit};
    let mut st = state();
    for (w, text) in st.doc.transcripts[0].words.iter_mut().zip([
        "Voici", "le", "tableau", "de", "bord.", "Cliquez", "sur", "ce", "bouton", "ici.",
    ]) {
        w.text = text.into();
    }
    let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().unwrap();
    let render = |st: &EditorPilotState, name: &str, width, height, dpi| {
        let (mut pixels, layout) = gpu.render_to_bgra_pixels(width, height, dpi, st).unwrap();
        let controls = &layout.inspector_controls;
        let render = controls
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Generate))
            .unwrap();
        let mic = controls
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Mic))
            .unwrap();
        let footer = crate::narration_view::footer_y(controls).unwrap();
        assert!(render.rect.y >= footer);
        assert!(render.rect.x + render.rect.width <= layout.inspector.x + layout.inspector.width);
        assert_eq!(mic.rect.y, render.rect.y);
        assert!((render.rect.x - mic.rect.x - mic.rect.width - 8.).abs() < 0.1);
        assert!(!controls.iter().any(|c| c.rect.y >= footer
            && matches!(
                c.action,
                Hit::Narration(Action::Mode(_) | Action::Cut | Action::Erase)
            )));
        assert_eq!(
            hit_test_editor_ui(st, &layout, render.rect.x + 4., render.rect.y + 4.),
            Some(UiControlHit::PanelControl(Hit::Narration(Action::Generate)))
        );
        let bg = crate::narration_view::menu(controls).unwrap().rect;
        let body = layout.inspector_body_rect;
        assert!(bg.x >= body.x && bg.x + bg.width <= body.x + body.width + 0.1);
        assert!(
            bg.y >= body.y
                && bg.y + bg.height <= crate::narration_view::footer_y(controls).unwrap() + 0.1
        );
        if let Some(dir) = std::env::var_os("OS_PANEL_QA") {
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
            let pane = layout.inspector;
            let scale = dpi / 96.;
            let image = image::RgbaImage::from_raw(width, height, pixels).unwrap();
            image::imageops::crop_imm(
                &image,
                (pane.x * scale) as u32,
                (pane.y * scale) as u32,
                (pane.width * scale) as u32,
                (pane.height * scale) as u32,
            )
            .to_image()
            .save(std::path::Path::new(&dir).join(format!("transcript-{name}.png")))
            .unwrap();
        }
    };
    let r = word(&st, 0, "Cliquez").start..word(&st, 0, "bouton").end;
    select(&mut st, r.start + 2..r.start + 2);
    render(&st, "curseur", 1600, 1000, 96.);
    render(&st, "curseur-dpi", 1440, 960, 144.);
    select(&mut st, r);
    render(&st, "selection", 1600, 1000, 96.);
    render(&st, "dpi", 1440, 960, 144.);
    let mut cut = state();
    cut.doc = st.doc.clone();
    select(&mut cut, st.narration.selection());
    cut.narration_action(Action::Cut);
    render(&cut, "coupe", 1600, 1000, 96.);
    st.narration_action(Action::Erase);
    let controls = compute_editor_layout(&st, 1600., 1000.).inspector_controls;
    assert!(controls
        .iter()
        .any(|c| matches!(c.action, Hit::Narration(Action::RestoreRow { .. }))));
    assert!(!controls.iter().any(
        |c| matches!(c.visual, ControlVisual::SilencePill { .. }) && !c.value_label.is_empty()
    ));
    render(&st, "effacement", 1600, 1000, 96.);
    render(&st, "silence-dpi", 1440, 960, 144.);
    st.narration_action(Action::Mode(Mode::Insert));
    render(&st, "silence-insertion", 1600, 1000, 96.);
    st.narration_action(Action::Mode(Mode::Overtype));
    let mut both = state();
    both.doc = st.doc.clone();
    let a = word(&both, 0, "Voici");
    select(&mut both, a);
    both.narration_action(Action::Cut);
    let b = word(&both, 0, "ici.");
    select(&mut both, b.start..b.start);
    render(&both, "reperes", 1600, 1000, 96.);
    restore_at(&mut st, 0, 3.2);
    assert!(!word(&st, 0, "Cliquez").is_empty());
}

fn checked_marker(
    st: &EditorPilotState,
    layout: &crate::ui_model::EditorLayout,
    item: &crate::ui_model::PanelControl,
) -> Action {
    use crate::ui_model::{
        hit_test_editor_ui, resolve_editor_cursor, resolve_editor_tooltip,
        InspectorControlAction as Hit, NativeCursorKind, UiControlHit,
    };
    let x = item.rect.x + item.rect.width * 0.5;
    let y = item.rect.y + item.rect.height * 0.5;
    assert!(layout.inspector_body_rect.contains(x, y));
    assert_eq!(
        resolve_editor_cursor(st, layout, x, y),
        NativeCursorKind::Hand
    );
    let tip = resolve_editor_tooltip(st, layout, x, y).unwrap();
    assert_eq!(tip.text, item.label);
    assert_eq!(
        hit_test_editor_ui(st, layout, x, y),
        Some(UiControlHit::PanelControl(item.action.clone()))
    );
    let Hit::Narration(a) = &item.action else {
        panic!("no marker action")
    };
    a.clone()
}

fn restore_at(st: &mut EditorPilotState, clip: usize, time: f64) {
    use crate::ui_model::InspectorControlAction as Hit;
    let lay = compute_editor_layout(st, 1802., 1200.);
    let item = lay
        .inspector_controls
        .iter()
        .find(|c| match &c.action {
            Hit::Narration(Action::RestoreRow { clip_id, span }) => {
                *clip_id == st.doc.timeline.clips[clip].id && span.contains(&time)
            }
            _ => false,
        })
        .expect("a restore marker at the original time");
    st.narration_action(checked_marker(st, &lay, item));
    assert!(st.narration.notice.is_empty(), "{}", st.narration.notice);
}

#[test]
fn typed_insert_edits_are_undoable_but_never_become_a_source_recording() {
    use crate::ui_model::InspectorControlAction as Hit;
    let mut st = state();
    let at = Sheet::new(&st.doc).at_time(2.4);
    select(&mut st, at..at);
    st.narration_action(Action::Mode(Mode::Insert));
    st.narration_type("Yo commebnt ça va").unwrap();
    let clip = st.doc.timeline.clips[1].clone();
    let r = word(&st, 1, "commebnt");
    select(&mut st, r);
    st.narration_type("comment").unwrap();
    let corrected = st.doc.clone();
    let r = word(&st, 1, "comment");
    select(&mut st, r.start..r.start + 1);
    st.narration_action(Action::Erase);
    assert!(st.doc.timeline.erased_narration.is_empty());
    assert!(st
        .doc
        .transcripts
        .iter()
        .find(|t| t.asset_id == clip.asset_id)
        .unwrap()
        .words
        .iter()
        .all(|w| w.original_text.is_none()));
    st.undo().unwrap();
    assert_eq!(st.doc, corrected);

    // Older projects saved an entire draft on every word and a mistyped
    // word crossing the new boundary between the first two words.
    let tr = st
        .doc
        .transcripts
        .iter_mut()
        .find(|t| t.asset_id == clip.asset_id)
        .unwrap();
    for w in &mut tr.words {
        w.original_text = Some("Yo commebnt ça va".into());
    }
    let mut draft = tr.words[1].clone();
    draft.start_sec = tr.words[0].end_sec * 0.5;
    draft.text = "commebnt".into();
    st.doc.timeline.erased_narration.push(ErasedNarration {
        audio_end_sec: None,
        clip_id: clip.id.clone(),
        group_id: "draft".into(),
        word: draft,
        takes: vec![],
        previous_mutes: vec![],
    });
    openscreen_app::narration_clips::duplicate_clip(&mut st.doc, &clip.id).unwrap();
    roundtrip(&mut st);
    let before = st.doc.clone();
    assert!(!compute_editor_layout(&st, 1440., 900.)
        .inspector_controls
        .iter()
        .any(|c| matches!(c.action, Hit::Narration(Action::RestoreRow { .. }))));
    for i in [1, 2] {
        st.narration_action(Action::RestoreRow {
            clip_id: st.doc.timeline.clips[i].id.clone(),
            span: 0.0..clip.resolved_source_end_sec(),
        });
        assert_eq!(st.doc, before);
    }
}

#[test]
fn removing_rendered_voice_keeps_inserted_script_even_with_old_drafts() {
    use crate::ui_model::InspectorControlAction as Hit;
    use openscreen_core::audio_live::{resolve_audio_mix, GENERATED_NARRATION};
    let mut st = state();
    st.narration_accept_take(
        1.,
        true,
        1.4,
        "Texte final",
        Some(std::path::Path::new("render.wav")),
    )
    .unwrap();
    let clip = st.doc.timeline.clips[1].clone();
    st.doc.audio_tracks[0].track_id = Some(GENERATED_NARRATION.into());
    let tr = st
        .doc
        .transcripts
        .iter_mut()
        .find(|t| t.asset_id == clip.asset_id)
        .unwrap();
    tr.words[0].original_text = Some("Ancien brouillon".into());
    st.doc.timeline.erased_narration.push(ErasedNarration {
        audio_end_sec: None,
        clip_id: clip.id.clone(),
        group_id: "draft".into(),
        word: tr.words[0].clone(),
        takes: vec![st.doc.audio_tracks[0].clone()],
        previous_mutes: vec![],
    });
    openscreen_app::narration_clips::duplicate_clip(&mut st.doc, &clip.id).unwrap();
    roundtrip(&mut st);
    let before = st.doc.clone();
    let layout = compute_editor_layout(&st, 1802., 1200.);
    let marker = layout
        .inspector_controls
        .iter()
        .find(|c| {
            matches!(
                &c.action, Hit::Narration(Action::RestoreRow { clip_id, .. }) if clip_id == &clip.id
            )
        })
        .unwrap();
    assert_eq!(marker.label, "Retirer la voix générée et garder le texte");
    st.narration_action(checked_marker(&st, &layout, marker));
    assert_eq!(st.doc.transcripts, before.transcripts);
    assert_eq!(st.doc.timeline, before.timeline);
    assert!(resolve_audio_mix(&st.doc, 1.5, false).tracks.is_empty());
    assert_eq!(resolve_audio_mix(&st.doc, 2.9, false).tracks.len(), 1);
    assert!(st.narration_requests().iter().all(|r| !r.voice));
    assert!(!compute_editor_layout(&st, 1802., 1200.).inspector_controls.iter()
        .any(|c| matches!(&c.action, Hit::Narration(Action::RestoreRow { clip_id, .. }) if clip_id == &clip.id)));
    st.undo().unwrap();
    assert_eq!(st.doc, before);
}

#[test]
fn time_rail_recovers_the_first_transcript_and_take_after_retypes_and_a_save() {
    use openscreen_core::audio_live::resolve_audio_mix;
    let mut st = state();
    st.narration_accept_take(
        1.,
        true,
        2.4,
        "Une phrase nette",
        Some(std::path::Path::new("one.wav")),
    )
    .unwrap();
    let id = st.doc.timeline.clips[1].id.clone();
    let r = word(&st, 1, "phrase");
    let span = Sheet::new(&st.doc).selection_time(r.clone());
    let at = span.start + 0.1;
    let take = resolve_audio_mix(&st.doc, at, false).tracks[0].clone();
    select(&mut st, r);
    st.narration_type("lettre").unwrap();
    let r = word(&st, 1, "lettre");
    select(&mut st, r);
    st.narration_action(Action::Erase);
    assert!(resolve_audio_mix(&st.doc, at, false).tracks.is_empty());
    let s = Sheet::new(&st.doc);
    st.narration_place(&s, s.at_time(at), false);
    st.narration_type("mélodie").unwrap();
    assert!(!word(&st, 1, "mélodie").is_empty());
    openscreen_app::narration_clips::duplicate_clip(&mut st.doc, &id).unwrap();
    roundtrip(&mut st);
    restore_at(&mut st, 1, at - 1.);
    assert!(!word(&st, 1, "phrase").is_empty());
    assert!(!word(&st, 2, "mélodie").is_empty());
    let restored = resolve_audio_mix(&st.doc, at, false);
    assert_eq!(restored.tracks.len(), 1);
    assert_eq!(restored.tracks[0].asset_id, take.asset_id);
    assert!((restored.tracks[0].source_time_sec - take.source_time_sec).abs() < 0.001);
    assert!(resolve_audio_mix(&st.doc, at + 2.4, false)
        .tracks
        .is_empty());
    st.undo().unwrap();
    assert!(!word(&st, 1, "mélodie").is_empty());
    st.redo();
    roundtrip(&mut st);
    assert!(!word(&st, 1, "phrase").is_empty());
}

#[test]
fn removing_silence_collapses_rows_and_one_marker_reopens_the_timeline_pill() {
    use crate::ui_model::InspectorControlAction as Hit;
    let mut st = state();
    let layout = |st: &EditorPilotState| compute_editor_layout(st, 1802., 1280.);
    let times = |st: &EditorPilotState| {
        layout(st)
            .inspector_controls
            .into_iter()
            .filter(|c| c.id.starts_with("tr.time."))
            .map(|c| c.label)
            .collect::<Vec<_>>()
    };
    let original = times(&st);
    let sheet = Sheet::new(&st.doc);
    st.narration_place(&sheet, sheet.at_time(7.6), false);
    st.narration_erase(true, false).unwrap();
    st.narration_erase(true, true).unwrap();
    let s = Sheet::new(&st.doc);
    assert_eq!(s.cuts.len(), 1);
    let compact = times(&st);
    assert_eq!(compact.len() + 2, original.len());
    assert_eq!(compact.last().unwrap(), "9,6 s");
    assert_eq!(s.text.len() + 2, sheet.text.len());
    assert_eq!(st.doc.timeline.trim_ranges.len(), 2);
    roundtrip(&mut st);
    let lay = layout(&st);
    let markers = lay
        .inspector_controls
        .iter()
        .filter(|c| matches!(c.action, Hit::Narration(Action::RestoreCut { .. })))
        .collect::<Vec<_>>();
    assert_eq!(markers.len(), 1);
    assert!(markers[0].label.contains("2,0 s"));
    st.narration_action(checked_marker(&st, &lay, markers[0]));
    assert_eq!(times(&st), original);
    assert!(st.doc.timeline.trim_ranges.is_empty());
    assert_eq!(Sheet::new(&st.doc).text, sheet.text);
    st.undo().unwrap();
    assert_eq!(times(&st), compact);
}

#[test]
fn cut_and_voice_on_the_same_row_restore_independently() {
    use crate::ui_model::InspectorControlAction as Hit;
    let mut st = state();
    let r = word(&st, 0, "to");
    select(&mut st, r);
    st.narration_action(Action::Erase);
    let r = word(&st, 0, "OpenScreen");
    select(&mut st, r);
    st.narration_action(Action::Cut);
    let sheet = Sheet::new(&st.doc);
    assert!(!sheet.slice(0..sheet.text.len()).contains("OpenScreen"));
    let trims = st.doc.timeline.trim_ranges.clone();
    restore_at(&mut st, 0, 0.9);
    assert_eq!(trims, st.doc.timeline.trim_ranges);
    assert!(!word(&st, 0, "to").is_empty());
    let lay = compute_editor_layout(&st, 1802., 1024.);
    let c = lay
        .inspector_controls
        .iter()
        .find(|c| matches!(c.action, Hit::Narration(Action::RestoreCut { .. })))
        .unwrap();
    st.narration_action(checked_marker(&st, &lay, c));
    assert!(!word(&st, 0, "OpenScreen").is_empty());
    assert!(st.doc.timeline.trim_ranges.is_empty());
    assert!(st.doc.timeline.mute_ranges.is_empty());
}

#[test]
fn restore_a_fully_collapsed_project_without_a_caret_or_any_visible_row() {
    use crate::ui_model::InspectorControlAction as Hit;
    let mut st = state();
    let old = Sheet::new(&st.doc);
    select(&mut st, 0..old.text.len());
    st.narration_action(Action::Cut);
    let empty = Sheet::new(&st.doc);
    assert!(empty.pieces.is_empty());
    let lay = compute_editor_layout(&st, 1802., 1024.);
    let c = lay
        .inspector_controls
        .iter()
        .find(|c| matches!(c.action, Hit::Narration(Action::RestoreCut { .. })))
        .unwrap();
    st.narration_action(checked_marker(&st, &lay, c));
    assert_eq!(Sheet::new(&st.doc).text, old.text);
}

#[test]
fn old_project_restores_original_text_instead_of_the_last_deleted_letter() {
    let mut st = state();
    let r = word(&st, 0, "OpenScreen");
    select(&mut st, r);
    st.narration_action(Action::Erase);
    let entry = st.doc.timeline.erased_narration.first_mut().unwrap();
    entry.word.original_text = Some("OpenScreen".into());
    entry.word.text = "n".into();
    let w = st.doc.transcripts[0]
        .words
        .iter_mut()
        .find(|w| w.text == "to")
        .unwrap();
    w.original_text = Some("to".into());
    w.text = "t".into();
    roundtrip(&mut st);
    restore_at(&mut st, 0, 1.1);
    assert!(!word(&st, 0, "OpenScreen").is_empty());
    // The 800 ms deleted word occupied its own row. The neighboring
    // partial correction stays untouched until its own marker is clicked.
    assert!(!word(&st, 0, "t").is_empty());
    restore_at(&mut st, 0, 0.9);
    assert!(!word(&st, 0, "to").is_empty());
    assert!(st.doc.timeline.mute_ranges.is_empty());
    assert!(st.doc.timeline.erased_narration.is_empty());
    roundtrip(&mut st);
    assert!(st.narration_requests().iter().all(|r| !r.voice));
}

#[test]
fn silence_modes_and_cut_work_from_the_popup_and_preserve_hidden_voice_history() {
    use crate::ui_model::InspectorControlAction as Hit;
    let mut st = state();
    let r = word(&st, 0, "to");
    select(&mut st, r);
    st.narration_action(Action::Erase);
    let erased = st.doc.clone();
    for mode in [Mode::Insert, Mode::Overtype] {
        let lay = compute_editor_layout(&st, 1600., 1000.);
        let button = lay
            .inspector_controls
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Mode(mode)))
            .unwrap();
        let popup = crate::narration_view::menu(&lay.inspector_controls)
            .unwrap()
            .rect;
        assert!(popup.contains(button.rect.x + 3., button.rect.y + 3.));
        st.narration_action(Action::Mode(mode));
        assert_eq!(st.doc, erased);
        assert_eq!(
            st.narration_target(&Sheet::new(&st.doc)).2,
            mode == Mode::Insert
        );
    }
    let lay = compute_editor_layout(&st, 1600., 1000.);
    let cut = lay
        .inspector_controls
        .iter()
        .find(|c| c.action == Hit::Narration(Action::Cut))
        .unwrap();
    assert!(cut.value_label.contains("0,2 s"));
    st.narration_action(Action::Cut);
    let layout = compute_editor_layout(&st, 1600., 1000.);
    assert!(!layout
        .inspector_controls
        .iter()
        .any(|c| matches!(c.action, Hit::Narration(Action::RestoreRow { .. }))));
    let cut = layout
        .inspector_controls
        .iter()
        .find(|c| matches!(c.action, Hit::Narration(Action::RestoreCut { .. })))
        .unwrap();
    st.narration_action(checked_marker(&st, &layout, cut));
    assert_eq!(st.doc, erased);
    restore_at(&mut st, 0, 0.9);
    assert!(!word(&st, 0, "to").is_empty());
}

#[cfg(windows)]
#[test]
fn voice_lipsync_missing_reference_opens_settings_and_returns_to_the_same_review() {
    use crate::ui_model::{ActiveDialog, InspectorControlAction as Hit, SettingsTab};
    let mut st = state();
    st.avatar_profile = Default::default();
    st.doc.assets[0].camera_track = None;
    st.settings_tts_key_status = Err("Not set".into());
    st.narration_action(Action::CompleteCamera);
    let original = st.doc.clone();
    st.narration_action(Action::Generate);
    assert_eq!(st.dialog, ActiveDialog::Settings);
    assert_eq!(st.settings_tab, SettingsTab::VoiceLipSync);
    let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().unwrap();
    let (mut pixels, layout) = gpu.render_to_bgra_pixels(1440, 900, 96., &st).unwrap();
    for (id, status) in [
        ("dlg.set.av.hdr", "Vidéo requise"),
        ("dlg.set.tts.hdr", "Clé requise"),
    ] {
        assert!(layout
            .dialog_controls
            .iter()
            .any(|c| c.id == id && c.value_label == status));
    }
    if let Some(dir) = std::env::var_os("OS_PANEL_QA") {
        for px in pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        let image = image::RgbaImage::from_raw(1440, 900, pixels).unwrap();
        let r = layout.dialog_panel.unwrap();
        image::imageops::crop_imm(
            &image,
            r.x as u32,
            r.y as u32,
            r.width as u32,
            r.height as u32,
        )
        .to_image()
        .save(std::path::Path::new(&dir).join("voix-lipsync-prerequis.png"))
        .unwrap();
    }
    st.apply_panel_action(Hit::DialogCancel);
    assert!(st.narration_requests().iter().any(|r| r.camera) && st.narration.generation_open);
    let layout = compute_editor_layout(&st, 1440., 900.);
    let has = |action: Action| {
        layout
            .inspector_controls
            .iter()
            .any(|c| c.action == Hit::Narration(action.clone()))
    };
    assert!(has(Action::Configure));
    assert!(!has(Action::Confirm));
    assert!(!st.narration.generating());
    assert_eq!(st.doc, original);
}

#[cfg(windows)]
#[test]
fn generation_progress_has_a_working_cancel_button_at_two_scales() {
    use super::progress::{Progress, Task, Update};
    use crate::settings_store::FalProgress;
    use crate::ui_model::{hit_test_editor_ui, InspectorControlAction as Hit, UiControlHit};
    let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().unwrap();
    for (name, width, height, dpi, stage) in [
        (
            "progression-lipsync",
            1440,
            900,
            96.,
            FalProgress::Processing,
        ),
        (
            "progression-file",
            1368,
            960,
            120.,
            FalProgress::Queued(Some(3)),
        ),
    ] {
        let mut st = state();
        st.narration.generation_open = true;
        let mut progress = Progress::new(dpi == 96., true);
        progress.started -= std::time::Duration::from_secs(64);
        progress.update(Update::Task(
            Task::Sync,
            if dpi == 96. { 2 } else { 0 },
            if dpi == 96. { 5 } else { 1 },
        ));
        progress.update(Update::Remote(stage));
        st.narration.generation = Some(progress);
        let (mut pixels, layout) = gpu.render_to_bgra_pixels(width, height, dpi, &st).unwrap();
        let controls = &layout.inspector_controls;
        let card = controls.iter().find(|c| c.id == "tr.progress").unwrap();
        assert!(card.value_label.contains("fal.ai"));
        let cancel = controls
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Cancel))
            .unwrap();
        assert_eq!(
            hit_test_editor_ui(&st, &layout, cancel.rect.x + 8., cancel.rect.y + 8.),
            Some(UiControlHit::PanelControl(Hit::Narration(Action::Cancel)))
        );
        if let Some(dir) = std::env::var_os("OS_PANEL_QA") {
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
            let pane = layout.inspector;
            let y = crate::narration_view::footer_y(controls).unwrap() - 3.;
            let scale = dpi / 96.;
            let image = image::RgbaImage::from_raw(width, height, pixels).unwrap();
            image::imageops::crop_imm(
                &image,
                (pane.x * scale) as u32,
                (y * scale) as u32,
                (pane.width * scale) as u32,
                ((pane.y + pane.height - y) * scale) as u32,
            )
            .to_image()
            .save(std::path::Path::new(&dir).join(format!("{name}.png")))
            .unwrap();
        }
    }
}

#[test]
fn camera_marker_restores_only_that_passage_on_a_duplicate_without_changing_the_sound() {
    use crate::ui_model::InspectorControlAction as Hit;
    use openscreen_core::{camera::CameraPassage, scene::build_native_clip_list};
    for filmed in [false, true] {
        let mut st = state();
        let mut cam = AxcutCameraTrack::default();
        if filmed {
            cam.source_path = "webcam.mp4".into();
            cam.offset_ms = 210;
            cam.width = Some(960);
        }
        let part = |span| CameraPassage {
            span,
            path: "lip.mp4".into(),
            offset_ms: 0,
        };
        cam.apply_camera_passages(0.0..12.4, vec![part(0.3..1.8), part(2.5..3.6)], 1280, 720);
        st.doc.assets[0].camera_track = Some(cam);
        let id = openscreen_app::narration_clips::duplicate_clip(&mut st.doc, "clip_1").unwrap();
        st.doc = serde_json::from_slice(&serde_json::to_vec(&st.doc).unwrap()).unwrap();
        let saved = st.doc.clone();
        let original_audio = st.doc.audio_tracks.clone();
        let action = |st: &EditorPilotState, start: f64| {
            let lay = compute_editor_layout(st, 1850., 1560.);
            let item=lay.inspector_controls.iter().find(|c|matches!(&c.action,Hit::Narration(Action::RestoreCamera{clip_id,span}) if clip_id==&id && (span.start-start).abs()<EPS)).expect("camera handle");
            assert!(item
                .label
                .contains(if filmed { "filmée" } else { "Retirer" }));
            checked_marker(st, &lay, item)
        };
        st.narration_action(action(&st, 0.3));
        assert!(st.narration.notice.is_empty(), "{}", st.narration.notice);
        assert_eq!(st.doc.audio_tracks, original_audio);
        assert_eq!(st.doc.assets[0], saved.assets[0]);
        assert_eq!(st.doc.timeline.clips.len(), 2);
        let before = if filmed { "webcam.mp4" } else { "" };
        let scene = build_native_clip_list(&st.doc);
        assert!(
            (scene
                .iter()
                .map(|c| c.source_end_sec - c.source_start_sec)
                .sum::<f64>()
                - 24.8)
                .abs()
                < EPS
        );
        let first = &st.doc.timeline.clips[0].asset_id;
        let copy = &st.doc.timeline.clips[1].asset_id;
        assert_ne!(first, copy);
        let track = st
            .doc
            .assets
            .iter()
            .find(|a| &a.id == copy)
            .unwrap()
            .camera_track
            .as_ref()
            .unwrap();
        assert_eq!(
            track
                .camera_at(0.8)
                .map(|view| view.path)
                .unwrap_or_default(),
            before
        );
        assert_eq!(track.camera_at(3.).unwrap().path, "lip.mp4");
        assert_eq!(st.doc.transcripts[0].words, st.doc.transcripts[1].words);
        st.narration_action(action(&st, 2.5));
        let copy = &st.doc.timeline.clips[1].asset_id;
        let track = st
            .doc
            .assets
            .iter()
            .find(|a| &a.id == copy)
            .unwrap()
            .camera_track
            .as_ref();
        assert_eq!(
            track.map(|c| c.source_path.as_str()).unwrap_or_default(),
            before
        );
        if filmed {
            assert_eq!(track.unwrap().offset_ms, 210);
            assert_eq!(track.unwrap().width, Some(960));
        } else {
            assert!(track.is_none());
        }
        assert!(st.undo().is_some() && st.undo().is_some());
        assert_eq!(st.doc, saved);
        assert!(st.redo().is_some());
    }
}

#[test]
fn camera_for_selected_words_works_on_unchanged_footage_and_bulk_choices_keep_exclusions() {
    use crate::ui_model::InspectorControlAction as Hit;
    let mut st = state();
    let original = st.doc.transcripts[0].words.clone();
    let r = word(&st, 0, "OpenScreen");
    select(&mut st, r);
    st.narration_action(Action::RetakeCamera);
    let list = st.narration_requests();
    assert_eq!(list.iter().filter(|r| r.camera).count(), 1);
    let request = list.iter().find(|r| r.camera).unwrap();
    assert_eq!(request.text, "OpenScreen");
    assert!(!request.voice && request.has_voice);
    st.narration_action(Action::RetakeCamera);
    st.narration_action(Action::CompleteCamera);
    assert!(st
        .narration_requests()
        .iter()
        .all(|r| !r.voice && r.camera != r.text.contains("OpenScreen")));
    assert_eq!(
        st.doc.transcripts[0]
            .words
            .iter()
            .map(|w| &w.text)
            .collect::<Vec<_>>(),
        original.iter().map(|w| &w.text).collect::<Vec<_>>()
    );
    let layout = compute_editor_layout(&st, 1440., 900.);
    for action in [
        Action::CompleteVoice,
        Action::ReincludeCamera,
        Action::RetakeCamera,
    ] {
        assert!(layout
            .inspector_controls
            .iter()
            .any(|c| c.action == Hit::Narration(action.clone())));
    }
    let before = st.doc.clone();
    st.narration_action(Action::CompleteCamera);
    assert_eq!(st.doc, before);
    assert!(st.undo().is_some());
    assert!(st.narration_requests().iter().all(|r| !r.camera));
}

#[test]
fn bulk_preparation_is_reversible_and_never_voices_blank_silence() {
    let mut st = state();
    for w in &mut st.doc.transcripts[0].words {
        w.source = Some(WordSource::User);
    }
    let before = st.doc.clone();
    st.narration_action(Action::CompleteVoice);
    assert!(st
        .narration_requests()
        .iter()
        .all(|r| r.voice && !r.camera && r.end <= 6.6));
    let after_voice = st.doc.clone();
    st.narration_action(Action::CompleteCamera);
    assert!(st.narration_requests().iter().all(|r| r.voice && r.camera));
    assert_eq!(before.timeline.clips.len(), st.doc.timeline.clips.len());
    assert!(st.doc.audio_tracks.is_empty() && !st.narration.generating());
    st.undo();
    assert_eq!(st.doc, after_voice);
    st.undo();
    assert_eq!(st.doc, before);
}

#[test]
fn footer_can_reinclude_silent_insert_after_both_local_choices_were_turned_off() {
    use crate::ui_model::InspectorControlAction as Hit;

    let mut st = state();
    st.doc.assets[0].camera_track = Some(AxcutCameraTrack {
        source_path: "camera.mp4".into(),
        ..Default::default()
    });
    st.narration_accept_take(6.9, true, 3.2, "Un autre passage", None)
        .unwrap();
    let id = st.doc.timeline.clips[1].asset_id.clone();
    let tr = st
        .doc
        .transcripts
        .iter_mut()
        .find(|t| t.asset_id == id)
        .unwrap();
    for (i, w) in tr.words.iter_mut().enumerate() {
        w.source = Some(WordSource::User);
        w.keep_voice = true;
        w.camera_requested = Some(i != 1);
    }
    roundtrip(&mut st);
    let original = st.doc.clone();
    let click = |st: &mut EditorPilotState, action: Action, active| {
        let layout = compute_editor_layout(st, 1440., 900.);
        let ctl = layout
            .inspector_controls
            .iter()
            .find(|c| c.action == Hit::Narration(action.clone()))
            .unwrap_or_else(|| panic!("Missing footer button {action:?}"));
        assert_eq!(ctl.active, active);
        st.narration_action(action);
        assert!(!st.narration.media_status.is_empty());
        assert!(!st.narration.generation_open && !st.narration.generating());
    };
    click(&mut st, Action::ReincludeVoice, true);
    let only_voice = st.doc.clone();
    let requests = st.narration_requests();
    assert!(requests
        .iter()
        .any(|r| r.text == "autre" && r.voice && !r.camera));
    click(&mut st, Action::ReincludeCamera, true);
    let jobs = st.narration_requests();
    assert_eq!(jobs.iter().filter(|r| r.voice || r.camera).count(), 1);
    let job = jobs.iter().find(|r| r.voice).unwrap();
    assert!(job.camera && job.text == "Un autre passage");
    assert_eq!(job.clip_id, st.doc.timeline.clips[1].id);
    let queued = st.doc.clone();
    click(&mut st, Action::CompleteVoice, false);
    click(&mut st, Action::CompleteCamera, false);
    assert_eq!(st.doc, queued);
    st.undo();
    assert_eq!(st.doc, only_voice);
    st.undo();
    assert_eq!(st.doc, original);
}

#[test]
fn transcript_color_follows_voice_independently_of_insertion_and_camera() {
    let mut st = state();
    st.narration_accept_take(
        6.9,
        true,
        2.,
        "Prise locale",
        Some(std::path::Path::new("local.wav")),
    )
    .unwrap();
    st.narration_accept_take(8.9, true, 2., "Voix ajoutée", None)
        .unwrap();
    let flags = |st: &EditorPilotState, word: &str| {
        let layout = compute_editor_layout(st, 1440., 1000.);
        layout
            .inspector_controls
            .iter()
            .find_map(|ctrl| match ctrl.visual {
                ControlVisual::ProseWord {
                    offset: Some(_),
                    synth,
                    pending_camera,
                    ..
                } if ctrl.label == word => Some((synth, pending_camera)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing word {word}"))
    };
    let r = word(&st, 0, "Welcome");
    select(&mut st, r);
    st.narration_action(Action::Retake);
    assert_eq!(flags(&st, "Welcome"), (true, false));
    assert_eq!(flags(&st, "Prise"), (false, false));
    assert_eq!(flags(&st, "Voix"), (true, false));
    st.narration_action(Action::CompleteCamera);
    assert_eq!(flags(&st, "Prise"), (false, true));
    assert_eq!(flags(&st, "Voix"), (true, true));
    assert_eq!(flags(&st, "Welcome"), (true, true));
    assert_eq!(flags(&st, "OpenScreen"), (false, true));
}

#[cfg(all(windows, feature = "compositor-bridge"))]
#[test]
#[ignore = "uses the D3D11 compositor and FFmpeg binaries"]
fn export_camera_restore_preserves_the_other_passage_and_the_screen() {
    use openscreen_app::settings_store::find_ffmpeg_binary;
    use openscreen_core::camera::CameraPassage;
    use std::{fs, process::Command};

    let ff = find_ffmpeg_binary().unwrap();
    let dir = std::env::temp_dir().join(openscreen_core::store::next_unique_id("camera-restore"));
    fs::create_dir(&dir).unwrap();
    let source = |color: &str| {
        let path = dir.join(format!("{color}.mp4"));
        let result = Command::new(&ff)
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={color}:s=480x270:d=3:r=30"),
                "-an",
                "-c:v",
                "mpeg4",
                "-q:v",
                "2",
            ])
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        path.to_string_lossy().to_string()
    };
    let screen = source("blue");
    let original = source("red");
    let generated = source("lime");
    for filmed in [true, false] {
        let mut st = state();
        st.doc.transcripts.clear();
        st.doc.zoom_ranges.clear();
        st.doc.annotations.clear();
        st.doc.legacy_editor = Some(
            serde_json::json!({"webcamLayoutPreset":"camera-only","showWebcam":true,"recordingMuted":true,"aspectRatio":"16:9","padding":0}),
        );
        let clip = &mut st.doc.timeline.clips[0];
        clip.source_end_sec = Some(3.);
        clip.timeline_end_sec = 3.;
        clip.word_refs.clear();
        let asset = &mut st.doc.assets[0];
        asset.original_path = screen.clone();
        asset.duration_sec = Some(3.);
        asset.video = Some(AxcutAssetVideo {
            codec: "mpeg4".into(),
            width: 480,
            height: 270,
            fps: 30.,
        });
        let mut cam = AxcutCameraTrack {
            width: Some(480),
            height: Some(270),
            ..Default::default()
        };
        if filmed {
            cam.source_path = original.clone();
        }
        let take = |span| CameraPassage {
            span,
            path: generated.clone(),
            offset_ms: 0,
        };
        cam.apply_camera_passages(
            0.0..3.0,
            vec![take(0.0..1.0), take(1.0..2.0), take(2.0..3.0)],
            480,
            270,
        );
        assert!(cam.restore_camera_passage(0.0..3.0, &(1.0..2.0)));
        asset.camera_track = Some(cam);
        let output = dir.join(format!("restored-{filmed}.mp4"));
        crate::compositor_bridge::export_project_video(
            &st.doc,
            "mp4",
            480,
            270,
            30,
            &output,
            |_| {},
        )
        .unwrap();
        for (t, channel) in [("0.5", 1), ("1.5", if filmed { 0 } else { 2 }), ("2.5", 1)] {
            let frame = Command::new(&ff)
                .args(["-nostdin", "-v", "error", "-ss", t, "-i"])
                .arg(&output)
                .args([
                    "-an",
                    "-frames:v",
                    "1",
                    "-vf",
                    "crop=32:32,scale=1:1,format=rgb24",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .output()
                .unwrap();
            let rgb = &frame.stdout;
            assert_eq!(rgb.len(), 3, "{}", String::from_utf8_lossy(&frame.stderr));
            assert!(
                rgb[channel] > 170 && rgb[(channel + 1) % 3] < 90 && rgb[(channel + 2) % 3] < 90,
                "Unexpected camera at {t}s, originally filmed={filmed}, RGB {rgb:?}"
            );
        }
        fs::remove_file(output).unwrap();
    }
    for file in [screen, original, generated] {
        fs::remove_file(file).unwrap();
    }
    let _ = fs::remove_dir(dir);
}

#[test]
fn repeated_back_cut_from_insert_never_consumes_the_silence_ahead() {
    let mut st = state();
    st.narration_accept_take(8.0, true, 1.4, "Un essai rapide", None)
        .unwrap();
    let hold = st.doc.timeline.clips[1].id.clone();
    let cursor = word(&st, 1, "rapide").end;
    select(&mut st, cursor..cursor);
    for _ in 0..2 {
        st.narration_erase(true, true).unwrap();
    }
    assert_eq!(st.doc.timeline.trim_ranges.len(), 2);
    assert!(st
        .doc
        .timeline
        .trim_ranges
        .iter()
        .all(|t| t.clip_id.as_ref() == Some(&hold)));
    let sheet = Sheet::new(&st.doc);
    assert!(sheet
        .pieces
        .iter()
        .filter(|p| p.clip == 1)
        .all(|p| sheet.slice(p.range.clone()) == "Un"));
    assert_eq!(sheet.cuts.len(), 1);
    st.narration_action(Action::RestoreCut {
        start: sheet.cuts[0].start,
    });
    assert!(st.doc.timeline.trim_ranges.is_empty());
    assert_eq!(word(&st, 1, "rapide").end, cursor);
}

#[test]
fn blank_hold_stays_editable_without_becoming_a_media_request() {
    use openscreen_core::narration::inspect;
    let mut st = state();
    let at = Sheet::new(&st.doc).text.len();
    select(&mut st, at..at);
    st.narration_action(Action::Mode(Mode::Insert));
    st.narration_type(" \n").unwrap();
    let id = st.doc.timeline.clips.last().unwrap().id.clone();
    let inspection = inspect(&st.doc).unwrap();
    assert!(inspection["text"].as_str().unwrap().ends_with(" \n"));
    assert!(st.narration_requests().iter().all(|r| r.clip_id != id));
    for action in [Action::CompleteVoice, Action::CompleteCamera] {
        st.narration_action(action);
        let after = inspect(&st.doc).unwrap();
        assert!(after["requests"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["clipId"] != id));
        let p = after["pieces"].as_array().unwrap().last().unwrap();
        assert_eq!(p["clipId"], id);
        assert_eq!(p["voiceRequested"], false);
        assert_eq!(p["cameraRequested"], false);
    }
    let mut typing = state();
    let end = Sheet::new(&typing.doc).text.len();
    select(&mut typing, end..end);
    typing.narration_action(Action::Mode(Mode::Insert));
    typing.narration_type(" ").unwrap();
    typing.narration_type("Hello").unwrap();
    let active = &typing.doc.timeline.clips.last().unwrap().id;
    let pending = typing.narration_requests();
    assert!(pending
        .iter()
        .any(|r| &r.clip_id == active && r.voice && r.text.trim() == "Hello"));
}

#[test]
fn headless_unicode_insert_and_camera_choice_match_native_editing() {
    use openscreen_core::narration::{edit, inspect};
    use openscreen_core::narration_dsl::{NarrationEdit, NarrationMode, NarrationTarget};
    let mut st = state();
    let mut remote = st.doc.clone();
    let at = word(&st, 0, "Welcome").start + 2;
    let target = NarrationTarget { start: at, end: at };
    let text = "Voilà 🎤";
    edit(
        &mut remote,
        NarrationEdit::Write {
            target,
            mode: NarrationMode::Insert,
            text: text.into(),
            extend_if_needed: false,
        },
    )
    .unwrap();
    select(&mut st, at..at);
    st.narration_action(Action::Mode(Mode::Insert));
    st.narration_type(text).unwrap();
    let r = word(&st, 1, "Voilà");
    let target = NarrationTarget {
        start: r.start,
        end: r.end,
    };
    let command = NarrationEdit::SetMedia {
        target,
        voice: Some(false),
        camera: Some(true),
    };
    edit(&mut remote, command.clone()).unwrap();
    let persisted = serde_json::to_string(&remote).unwrap();
    edit(&mut remote, command).unwrap();
    assert_eq!(
        persisted,
        serde_json::to_string(&remote).unwrap(),
        "SetMedia must be idempotent"
    );
    select(&mut st, r);
    st.narration_action(Action::Retake);
    st.narration_action(Action::RetakeCamera);
    roundtrip(&mut st);
    let canonical = |doc: &AxcutDocument| {
        let mut v = inspect(doc).unwrap();
        for p in v["pieces"].as_array_mut().unwrap() {
            p.as_object_mut().unwrap().remove("wordId");
            p["clipId"] = serde_json::json!(doc
                .timeline
                .clips
                .iter()
                .position(|c| c.id == p["clipId"])
                .unwrap());
        }
        for r in v["requests"].as_array_mut().unwrap() {
            r["clipId"] = serde_json::json!(doc
                .timeline
                .clips
                .iter()
                .position(|c| c.id == r["clipId"])
                .unwrap());
        }
        v
    };
    // Compare both paths after the same persisted JSON round trip.
    let mut remote: AxcutDocument = serde_json::from_str(&persisted).unwrap();
    assert_eq!(canonical(&st.doc), canonical(&remote));
    let before = remote.clone();
    let target = NarrationTarget {
        start: 0,
        end: usize::MAX,
    };
    assert!(edit(&mut remote, NarrationEdit::Erase { target }).is_err());
    assert_eq!(before, remote);
}

#[test]
fn short_transcript_keeps_the_caret_clear_and_disables_generate_during_overflow() {
    use crate::narration_view::{controls, footer_y, menu, row_at};
    use crate::ui_model::InspectorControlAction;

    let mut st = state();
    st.selected_id = Some("clip_1".into());
    st.duplicate_selected_region();
    st.selected_id = None;
    let sheet = Sheet::new(&st.doc);
    let at = sheet.pieces.iter().rev().find(|p| p.clip == 0 && p.gap()).unwrap().range.start;
    select(&mut st, at..at);
    st.narration_type("Une nouvelle explication bien trop longue pour tenir dans cet espace").unwrap();
    assert!(st.narration_shortage() > EPS);
    // 1024 x 768 guest, a 360 px inspector and two rows of footer controls.
    let body = crate::ui_model::RectF { x: 0., y: 0., width: 360., height: 208. };
    let list = controls(&st, body).0;
    let active = row_at(&list, st.narration.caret).unwrap();
    st.inspector_scroll_y = (active.y - 54.).max(0.);
    let list = controls(&st, body).0;
    let active = row_at(&list, st.narration.caret).unwrap();
    let popup = menu(&list).unwrap().rect;
    assert!(popup.y >= active.y + active.height || popup.y + popup.height <= active.y,
            "popover {popup:?} covers caret {active:?}");
    assert!(popup.y + popup.height <= footer_y(&list).unwrap() + 0.1);
    let generate = list.iter().find(|c| c.id == "tr.generate").unwrap();
    assert!(!generate.active && matches!(generate.action, InspectorControlAction::None));
    assert!(list.iter().any(|c| c.action == InspectorControlAction::Narration(Action::Extend)));
}

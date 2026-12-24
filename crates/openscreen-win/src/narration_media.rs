//! Bind the shared narration planner to the live editor and its undo stack.
use crate::ui_model::EditorPilotState;
use anyhow::Result;
use openscreen_app::narration_media::{self as media, apply, Inputs, Plan};
pub use openscreen_app::narration_media::Setup;
pub use openscreen_core::narration::{
    bind_take, is_original, remember_word, restore_erased_audio, restore_voice, silence, Request,
};
use openscreen_core::document::AxcutDocument;

fn inputs(state: &EditorPilotState) -> Inputs<'_> {
    Inputs {
        doc: &state.doc,
        settings_dir: &state.settings_dir,
        avatar_profile: &state.avatar_profile,
        audio: state.to_persisted_settings().tts_audio_config,
    }
}

pub(crate) fn saved_video(state: &EditorPilotState) -> Option<&str> {
    media::saved_video(&state.avatar_profile)
}

pub(crate) fn review(state: &EditorPilotState) -> Result<Plan> {
    let mut input = inputs(state);
    if let Some(plan) = state.transcript_review.plan.as_ref() {
        anyhow::ensure!(plan.source() == &state.doc, "Transcript changed. Reopen review.");
        input.doc = plan.document();
    }
    let plan = media::plan(&input)?;
    media::check_setup(&plan, state.settings_tts_key_status.is_ok())?;
    Ok(plan)
}

pub(crate) fn hint(issue: Setup, state: &EditorPilotState) -> &'static str {
    issue.hint(state.locale.starts_with("fr"), state.settings_tts_key_status.is_err())
}

pub(crate) fn summary(state: &EditorPilotState, plan: &Plan) -> String {
    media::summary(state.locale.starts_with("fr"), plan)
}

/// What the settings must explain when they were opened from the review.
pub(crate) fn setup_needed(state: &EditorPilotState) -> Option<Setup> {
    if !state.transcript_review.resume {
        return None;
    }
    review(state).err()?.downcast::<Setup>().ok()
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RenderOutcome {
    pub applied: bool,
    pub(crate) skipped: bool,
}

impl RenderOutcome {
    pub fn message(&self, fr: bool) -> &'static str {
        match (self.applied, self.skipped, fr) {
            (false, _, true) => "Clips modifiés ou supprimés. Médias conservés en cache.",
            (false, _, false) => "Clips changed or removed. Media kept in cache.",
            (true, true, true) => "Médias appliqués. Clips modifiés ou supprimés ignorés.",
            (true, true, false) => "Media applied. Changed or removed clips skipped.",
            (_, _, true) => "Médias appliqués au montage.",
            (_, _, false) => "Media applied to the timeline.",
        }
    }
}

/// Rendered files have immutable cache paths. Attach them to the *current*
/// project in one undo step. Never rebuild a plan or start another API call.
pub(crate) fn commit_render(
    state: &mut EditorPilotState,
    before: &AxcutDocument,
    mut plan: Plan,
) -> Result<RenderOutcome> {
    let current = &state.doc;
    let skipped=plan.retain_current(before,current);
    let outcome = RenderOutcome {
        applied: !plan.empty(),
        skipped,
    };
    if outcome.applied {
        let next = apply(current.clone(), &plan)?;
        let old = std::mem::replace(&mut state.doc, next);
        state.history.push_snapshot("Generate narration media", old);
        state.dirty = true;
        state.scene_dirty = true;
        state.narration.after_history();
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{settings_store as settings, theme::ThemeMode, ui_model::create_demo_project_document};
    use openscreen_app::narration_media::{host,active_take,asset};
    use openscreen_core::narration::on_clip;
    use openscreen_core::document::{AxcutCameraTrack, RegionOrigin};
    use openscreen_core::{audio_live::{is_generated_narration, NARRATION as LANE}, store::next_unique_id};
    use std::path::Path;
    const EPS:f64 = 0.000_001;
    fn make_plan(s:&EditorPilotState, requests:Vec<Request>) -> Result<Plan> {
        media::make_plan(&inputs(s), requests)
    }
    fn plan(s:&EditorPilotState) -> Result<Plan> {
        media::plan(&inputs(s))
    }
    use std::fs;

    struct Fixture(EditorPilotState);

    impl Fixture {
        fn new() -> Self {
            let mut s =
                EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "fr");
            s.settings_dir = std::env::temp_dir().join(next_unique_id("test-narration"));
            s.avatar_profile = Default::default();
            s.fal_voice_model = "elevenlabs-v4-turbo".into();
            s.tts_provider_idx = settings::default_tts_provider_index();
            Self(s)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let tts = self.0.settings_dir.join("tts_cache");
            let dir = tts.join(LANE);
            if let Ok(files) = fs::read_dir(&dir) {
                for entry in files.flatten() {
                    let _ = fs::remove_file(entry.path());
                }
            }
            let _ = fs::remove_dir(dir);
            let _ = fs::remove_dir(tts);
            let _ = fs::remove_dir(&self.0.settings_dir);
        }
    }

    fn speech(clip: &str, start: f64, end: f64) -> Request {
        Request {
            clip_id: clip.into(),
            start,
            end,
            text: "Bonjour".into(),
            voice: true,
            camera: false,
            has_voice: false,
            missing_camera: false,
            missing_voice: false,
        }
    }

    fn cached(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, [7; 100]).unwrap();
    }

    fn duplicate(doc: &mut AxcutDocument) {
        let mut copy = doc.timeline.clips[0].clone();
        copy.id = "copy".into();
        copy.timeline_start_sec = 12.4;
        copy.timeline_end_sec = 24.8;
        doc.timeline.clips.push(copy);
    }

    #[test]
    fn background_render_follows_a_moved_insert_and_undo_preserves_later_edits() -> Result<()> {
        use openscreen_core::commands::DocumentCommand;
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        let sample = s.settings_dir.join("sample.mp4");
        cached(&sample);
        s.avatar_profile.video_sample_path = Some(sample.to_string_lossy().into());
        s.narration_accept_take(2.4, true, 1.5, "Bonjour", None)?;
        let id = s.doc.timeline.clips[1].id.clone();
        let mut r = speech(&id, 0., 1.5);
        r.camera = true;
        let plan = make_plan(s, vec![r])?;
        cached(&plan.voices[0].fitted);
        cached(&plan.cameras[0].output);
        let before = s.doc.clone();
        let copy = openscreen_app::narration_clips::duplicate_clip(&mut s.doc, &id)?;
        // An insert is anchored. Drag its preceding screen clip past it.
        let preceding = s.doc.timeline.clips[0].id.clone();
        s.apply_command(DocumentCommand::ReorderClip {
            clip_id: preceding,
            to_index: 2,
        })?;
        s.history.apply(
            &mut s.doc,
            DocumentCommand::AddZoomRegion {
                start_ms: 100.,
                end_ms: 1200.,
                depth: 2,
                cx: 0.3,
                cy: 0.4,
                clip_id: Some(id.clone()),
            },
        )?;
        s.doc.project.title = "Renommé".into();
        s.doc.timeline.clips[0].rotation = Some(180);
        s.timeline_sec = 1.2;
        s.playing = true;
        let edited = s.doc.clone();
        let outcome = commit_render(s, &before, plan)?;
        assert!(outcome.applied && !outcome.skipped);
        assert!(s.playing && s.timeline_sec == 1.2);
        assert_eq!(s.doc.project, edited.project);
        assert_eq!(s.doc.zoom_ranges, edited.zoom_ranges);
        assert_eq!(s.doc.timeline.clips[0].rotation, Some(180));
        assert!(s.doc.timeline.clips[0]
            .inserted_speech
            .as_ref()
            .unwrap()
            .has_generated_webcam());
        assert!(!s
            .doc
            .timeline
            .clips
            .iter()
            .find(|c| c.id == copy)
            .unwrap()
            .inserted_speech
            .as_ref()
            .unwrap()
            .has_generated_webcam());
        let t = s.doc.audio_tracks.iter().find(|t| on_clip(t, &id)).unwrap();
        assert_eq!((t.start_ms, t.end_ms), (0., 1500.));
        assert!(!s.doc.audio_tracks.iter().any(|t| on_clip(t, &copy)));
        let rendered = s.doc.clone();
        assert_eq!(s.undo().as_deref(), Some("Generate narration media"));
        assert_eq!(s.doc, edited);
        s.redo();
        assert_eq!(s.doc, rendered);
        fs::remove_file(sample)?;
        Ok(())
    }

    #[test]
    fn background_lip_sync_follows_a_reordered_recording_with_fractional_take_times() -> Result<()>
    {
        use openscreen_core::commands::DocumentCommand;
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        duplicate(&mut s.doc);
        let sample = s.settings_dir.join("sample.mp4");
        cached(&sample);
        s.avatar_profile.video_sample_path = Some(sample.to_string_lossy().into());
        bind_take(&mut s.doc, "copy", 0.13, 2.46, Path::new("mic.wav"), 0)?;
        let mut r = speech("copy", 0.13, 2.46);
        r.voice = false;
        r.has_voice = true;
        r.camera = true;
        let plan = make_plan(s, vec![r])?;
        cached(&plan.cameras[0].output);
        let before = s.doc.clone();
        s.apply_command(DocumentCommand::ReorderClip {
            clip_id: "copy".into(),
            to_index: 0,
        })?;
        let moved = s.doc.clone();
        assert!(commit_render(s, &before, plan)?.applied);
        assert_eq!(s.doc.audio_tracks, moved.audio_tracks);
        let target = &s.doc.timeline.clips[0];
        assert_eq!(target.id, "copy");
        assert!(asset(&s.doc, &target.asset_id)
            .unwrap()
            .camera_track
            .is_some());
        assert_ne!(target.asset_id, s.doc.timeline.clips[1].asset_id);
        fs::remove_file(sample)?;
        Ok(())
    }

    #[test]
    fn background_render_skips_deleted_or_rewritten_targets_and_never_switches_project(
    ) -> Result<()> {
        use openscreen_core::commands::DocumentCommand;
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        duplicate(&mut s.doc);
        let p = make_plan(s, vec![speech("clip_1", 1., 2.), speech("copy", 1., 2.)])?;
        cached(&p.voices[0].fitted);
        let before = s.doc.clone();
        s.history.apply(
            &mut s.doc,
            DocumentCommand::DeleteClip {
                clip_id: "clip_1".into(),
            },
        )?;
        let edited = s.doc.clone();
        let outcome = commit_render(s, &before, p)?;
        assert!(outcome.applied && outcome.skipped);
        assert_eq!(s.doc.timeline.clips.len(), 1);
        assert_eq!(s.doc.audio_tracks.len(), 1);
        assert!(on_clip(&s.doc.audio_tracks[0], "copy"));
        assert_eq!(s.doc.audio_tracks[0].start_ms, 1000.);
        s.undo();
        assert_eq!(s.doc, edited);
        for switched in [false, true] {
            let p = make_plan(s, vec![speech("copy", 1., 2.)])?;
            let before = s.doc.clone();
            if switched {
                s.doc.project.id.push_str("-other");
            } else {
                s.doc.transcripts[0].words[0].text = "Autre".into();
            }
            let live = s.doc.clone();
            let outcome = commit_render(s, &before, p)?;
            assert!(!outcome.applied && outcome.skipped);
            assert_eq!(s.doc, live);
            assert!(s.history.can_redo());
        }
        Ok(())
    }

    #[test]
    fn deleting_middle_preserves_offsets_and_the_other_occurrence() {
        let mut doc = create_demo_project_document();
        duplicate(&mut doc);
        doc.timeline.clips[1].source_start_sec = 2.;
        doc.timeline.clips[1].timeline_end_sec -= 2.;
        let file = Path::new("take.wav");
        for id in ["clip_1", "copy"] {
            bind_take(&mut doc, id, 3., 7., file, 1000).unwrap();
        }
        let before = doc.clone();
        bind_take(&mut doc, "copy", 3., 7., file, 1000).unwrap();
        assert_eq!(doc, before);
        silence(&mut doc, "copy", 4., 5.);
        assert_eq!(doc.audio_tracks.len(), 3);
        assert_eq!(doc.audio_tracks[0], before.audio_tracks[0]);
        let a = &doc.audio_tracks[1];
        let b = &doc.audio_tracks[2];
        assert_eq!(a.source_end_sec, Some(4.));
        assert_eq!(b.source_start_sec, Some(5.));
        assert_eq!(a.offset_ms, 1000);
        assert_eq!(b.offset_ms, 3000);
        assert_eq!(a.end_ms.round(), 14_400.);
        assert_eq!(b.start_ms.round(), 15_400.);
        assert_eq!(doc.timeline.mute_ranges.len(), 1);
        assert_eq!(doc.timeline.clips, before.timeline.clips);
        silence(&mut doc, "copy", 3., 7.);
        assert_eq!(doc.audio_tracks.len(), 1);
        assert!(asset(&doc, &doc.audio_tracks[0].asset_id).is_some());
        assert!(bind_take(&mut doc, "copy", 0., 1., file, 0).is_err());
    }

    #[test]
    fn one_voice_call_per_text_and_voice_even_when_duration_changes() {
        let s = &mut Fixture::new().0;
        let a = speech("clip_1", 0., 1.);
        let b = speech("clip_1", 4., 6.);
        let p = make_plan(s, vec![b.clone(), a.clone()]).unwrap();
        assert_eq!(p.pending_voice_count(), 1);
        assert_eq!(p.voices[0].raw, p.voices[1].raw);
        assert_ne!(p.voices[0].fitted, p.voices[1].fitted);
        assert!(!p.dir.exists(), "Planning must have no side effects");
        cached(&p.voices[0].raw);
        assert!(!make_plan(s, vec![b]).unwrap().needs_key());
        let mut changed = a.clone();
        changed.text = "Bonsoir".into();
        assert!(make_plan(s, vec![changed]).unwrap().needs_key());
        s.fal_voice_model = "elevenlabs-v4".into();
        assert!(make_plan(s, vec![a]).unwrap().needs_key());
    }

    #[test]
    fn inserted_speech_follows_visible_camera_until_a_local_override() {
        use crate::narration::Action;

        let s = &mut Fixture::new().0;
        s.settings_tts_key_status = Ok("Vault".into());
        let webcam = s.settings_dir.join("camera.mp4");
        cached(&webcam);
        s.doc.assets[0].camera_track = Some(AxcutCameraTrack {
            source_path: webcam.to_string_lossy().into(),
            ..Default::default()
        });
        s.narration_accept_take(2.4, true, 1.5, "bonjour ici", None)
            .unwrap();
        let original = s.doc.clone();
        let settings = s.to_persisted_settings().tts_audio_config;
        s.narration_action(Action::Generate);

        let both = review(s).unwrap();
        assert_eq!(both.cameras.len(), 1);
        assert_eq!(both.voices.len(), 1);
        assert_eq!(both.cameras[0].clip_id, both.voices[0].request.clip_id);
        assert_eq!(both.cameras[0].reference, webcam);
        assert_eq!(both.pending_camera_count(), 1);
        assert_eq!(settings, s.to_persisted_settings().tts_audio_config);
        assert_eq!(s.doc, original);
        s.transcript_review = Default::default();
        let sheet = crate::narration::Sheet::new(&s.doc);
        s.narration_place(&sheet, sheet.at_time(2.6), false);
        s.narration_action(Action::RetakeCamera);
        let voice = review(s).unwrap();
        assert_eq!(voice.voices.len(), 1);
        assert!(voice.cameras.is_empty());
        s.narration_action(Action::CompleteCamera);
        assert!(review(s)
            .unwrap()
            .cameras
            .iter()
            .all(|c| c.clip_id != both.cameras[0].clip_id));
        assert!(!both.dir.exists());
        fs::remove_file(webcam).unwrap();
    }

    #[test]
    fn inserted_text_keeps_its_footage_and_becomes_a_bound_take() {
        let s = &mut Fixture::new().0;
        s.narration_accept_take(2.4, true, 1.5, "bonjour ici", None)
            .unwrap();
        let p = plan(s).unwrap();
        assert_eq!(p.voices.len(), 1);
        let v = &p.voices[0];
        assert!(
            apply(s.doc.clone(), &p).is_err(),
            "Unfinished audio must never be attached"
        );
        cached(&v.fitted);
        let updated = apply(s.doc.clone(), &p).unwrap();
        assert_eq!(updated.timeline.clips, s.doc.timeline.clips);
        let take = active_take(&updated, &v.request).unwrap();
        assert_eq!(take.path, v.fitted);
        s.doc = updated;
        assert!(plan(s).unwrap().empty());
        assert!(s.narration_requests().iter().all(|r| !r.voice));
        let copied =
            openscreen_app::narration_clips::duplicate_clip(&mut s.doc, &v.request.clip_id)
                .unwrap();
        let mut other = v.request.clone();
        other.clip_id = copied;
        assert_eq!(active_take(&s.doc, &other).unwrap().path, v.fitted);
        assert!(plan(s).unwrap().empty());
        silence(&mut s.doc, &other.clip_id, 0.3, 0.6);
        assert!(active_take(&s.doc, &other).is_none());
        assert_eq!(active_take(&s.doc, &v.request).unwrap().path, v.fitted);
        openscreen_core::document::validate_document(&s.doc).unwrap();
    }

    #[test]
    fn restoring_erased_audio_recovers_the_render_and_the_underlying_microphone() {
        use crate::narration::{Action, Sheet};
        use openscreen_core::audio_live::resolve_audio_mix;
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        s.narration_accept_take(1., true, 2., "Bonjour", Some(Path::new("local.wav")))
            .unwrap();
        let mic = s.doc.audio_tracks[0].asset_id.clone();
        let focus = |s: &mut EditorPilotState| {
            let sheet = Sheet::new(&s.doc);
            s.narration_place(&sheet, sheet.at_time(1.7), false);
        };
        focus(s);
        s.narration_action(Action::Retake);
        let p = plan(s).unwrap();
        cached(&p.voices[0].fitted);
        s.doc = apply(s.doc.clone(), &p).unwrap();
        let voice = resolve_audio_mix(&s.doc, 1.7, false).tracks[0]
            .asset_id
            .clone();
        assert_ne!(voice, mic);
        focus(s);
        s.narration_action(Action::Erase);
        assert_eq!(resolve_audio_mix(&s.doc, 1.7, false).tracks[0].asset_id, voice);
        s.open_transcript_review().unwrap();
        // Confirm only removal, without preparing any new voice or camera.
        s.apply_review_command(crate::transcript_review::Command::Voice).unwrap();
        let next = s.transcript_review.plan.take().unwrap().into_document();
        s.commit_transcript_review(next, "Confirm removal");
        assert!(resolve_audio_mix(&s.doc, 1.7, false).tracks.is_empty());
        s.doc = serde_json::from_slice(&serde_json::to_vec(&s.doc).unwrap()).unwrap();
        focus(s);
        s.narration_action(Action::RestoreRow {
            clip_id: s.doc.timeline.clips[1].id.clone(),
            span: 0.0..2.0,
        });
        let mix = resolve_audio_mix(&s.doc, 1.7, false);
        assert_eq!(mix.tracks.len(), 1);
        assert_eq!(mix.tracks[0].asset_id, voice);
        assert!(plan(s).unwrap().empty());
        s.narration_action(Action::Retake);
        assert_eq!(
            resolve_audio_mix(&s.doc, 1.7, false).tracks[0].asset_id,
            mic
        );
    }

    #[test]
    fn switching_off_a_render_restores_the_original_take_after_save_and_duplication() {
        use crate::narration::{Action, Sheet};
        use openscreen_core::audio_live::resolve_audio_mix;
        use openscreen_core::scene::{build_scene_description, SceneOutput};
        for insert in [false, true] {
            let s = &mut Fixture::new().0;
            s.doc.timeline.trim_ranges.clear();
            s.doc.timeline.speed_ranges.clear();
            s.narration_accept_take(
                1.,
                insert,
                3.,
                "alpha bravo charlie",
                Some(Path::new("take.wav")),
            )
            .unwrap();
            let sheet = Sheet::new(&s.doc);
            let word = sheet
                .pieces
                .iter()
                .find(|p| sheet.slice(p.range.clone()) == "bravo")
                .unwrap();
            let host = s.doc.timeline.clips[word.clip].id.clone();
            let middle = (word.time.start + word.time.end) / 2.;
            let focus = |s: &mut EditorPilotState| {
                let sheet = Sheet::new(&s.doc);
                s.narration_place(&sheet, sheet.at_time(middle), false);
            };
            let original = s.doc.audio_tracks[0].clone();
            focus(s);
            s.narration_action(Action::Retake);
            let p = plan(s).unwrap();
            assert_eq!(p.voices.len(), 1);
            assert_eq!(p.voices[0].request.text, "bravo");
            assert_eq!(s.doc.audio_tracks.as_slice(), std::slice::from_ref(&original));
            cached(&p.voices[0].fitted);
            s.doc = apply(s.doc.clone(), &p).unwrap();
            assert!(plan(s).unwrap().empty());
            let rendered = resolve_audio_mix(&s.doc, middle, false);
            assert!(rendered.primary_muted);
            assert_eq!(rendered.tracks.len(), 1);
            assert_ne!(rendered.tracks[0].asset_id, original.asset_id);
            assert_eq!(
                resolve_audio_mix(&s.doc, 1.1, false).tracks[0].asset_id,
                original.asset_id
            );
            assert_eq!(
                resolve_audio_mix(&s.doc, 3.8, false).tracks[0].asset_id,
                original.asset_id
            );
            let export = build_scene_description(
                &s.doc,
                SceneOutput {
                    width: 1280,
                    height: 720,
                    fps: Some(30.),
                },
            );
            let mic: Vec<_> = export
                .audio_tracks
                .iter()
                .filter(|t| t.path == "take.wav")
                .collect();
            assert_eq!(mic.len(), 2);
            assert!((mic[1].trim_start_sec - (word.time.end - 1.)).abs() < EPS);
            assert_eq!(
                export
                    .audio_tracks
                    .iter()
                    .filter(|t| t.path == p.voices[0].fitted.to_string_lossy())
                    .count(),
                1
            );
            let copy = openscreen_app::narration_clips::duplicate_clip(&mut s.doc, &host).unwrap();
            s.doc = serde_json::from_slice(&serde_json::to_vec(&s.doc).unwrap()).unwrap();
            focus(s);
            assert_eq!(
                Sheet::new(&s.doc).voice_choice(s.narration.selection()),
                Some(true)
            );
            s.narration_action(Action::Retake);
            let restored = resolve_audio_mix(&s.doc, middle, false);
            assert_eq!(restored.tracks.len(), 1);
            assert_eq!(restored.tracks[0].asset_id, original.asset_id);
            assert!((restored.tracks[0].source_time_sec - (middle - 1.)).abs() < EPS);
            assert!(s.doc.audio_tracks.contains(&original));
            assert!(s
                .doc
                .audio_tracks
                .iter()
                .any(|t| on_clip(t, &copy) && is_generated_narration(t)));
            assert_eq!(
                Sheet::new(&s.doc).voice_choice(s.narration.selection()),
                Some(false)
            );
            assert!(plan(s).unwrap().empty());
            s.narration_action(Action::Retake);
            let again = plan(s).unwrap();
            assert!(!again.needs_key() && again.voices.len() == 1);
            openscreen_core::document::validate_document(&s.doc).unwrap();
        }
    }

    #[test]
    fn toggling_off_after_generation_unmutes_camera_audio_without_clearing_manual_silence() {
        use crate::narration::{Action, Sheet};
        use openscreen_core::audio_live::resolve_audio_mix;
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        let sheet = Sheet::new(&s.doc);
        let first = sheet.pieces.iter().find(|p| !p.gap()).unwrap();
        let at = (first.time.start + first.time.end) * 0.5;
        let mutes = s.doc.timeline.mute_ranges.clone();
        s.narration_place(&sheet, sheet.at_time(at), false);
        s.narration_action(Action::Retake);
        let p = plan(s).unwrap();
        cached(&p.voices[0].fitted);
        s.doc = apply(s.doc.clone(), &p).unwrap();
        assert!(resolve_audio_mix(&s.doc, at, false).primary_muted);
        s.narration_action(Action::Retake);
        assert_eq!(s.doc.timeline.mute_ranges, mutes);
        assert!(!resolve_audio_mix(&s.doc, at, false).primary_muted);
        assert!(s.doc.audio_tracks.is_empty());
    }

    #[test]
    fn voice_lipsync_uses_video_without_a_camera_and_prefers_the_clips_own_recording() {
        let s = &mut Fixture::new().0;
        s.doc.assets[0].camera_track = None;
        let mut request = speech(&s.doc.timeline.clips[0].id, 1., 2.);
        request.camera = true;
        let portrait = s.settings_dir.join("portrait.png");
        cached(&portrait);
        s.avatar_profile.portrait_path = Some(portrait.to_string_lossy().into());
        assert!(make_plan(s, vec![request.clone()])
            .err()
            .unwrap()
            .to_string()
            .contains("Voix et lip-sync"));
        let sample = s.settings_dir.join("video_sample.mp4");
        cached(&sample);
        s.avatar_profile.video_sample_path = Some(sample.to_string_lossy().into());
        s.fal_video_model = "omnihuman-v1.5".into();
        let plan = make_plan(s, vec![request.clone()]).unwrap();
        assert_eq!(plan.video_model, settings::DEFAULT_FAL_VIDEO_MODEL_ID);
        assert_eq!(plan.cameras[0].reference, sample);
        assert!(!plan.cameras[0].recorded);
        assert_eq!(plan.cameras[0].frames[0].reference_sec, 0.);
        let webcam = s.settings_dir.join("camera.mp4");
        cached(&webcam);
        s.doc.assets[0].camera_track = Some(AxcutCameraTrack {
            source_path: webcam.to_string_lossy().into(),
            ..Default::default()
        });
        let plan = make_plan(s, vec![request]).unwrap();
        assert!(plan.cameras[0].recorded);
        assert_eq!(plan.cameras[0].reference, webcam);
        fs::remove_file(webcam).unwrap();
        fs::remove_file(portrait).unwrap();
        fs::remove_file(sample).unwrap();
    }

    #[test]
    fn voice_lipsync_can_only_borrow_visible_footage_and_names_the_source() {
        let s = &mut Fixture::new().0;
        s.doc.assets[0].camera_track = None;
        let webcam = s.settings_dir.join("alternate.mp4");
        cached(&webcam);
        let mut asset = s.doc.assets[0].clone();
        asset.id = "second".into();
        asset.camera_track = Some(AxcutCameraTrack {
            source_path: webcam.to_string_lossy().into(),
            offset_ms: 500,
            ..Default::default()
        });
        s.doc.assets.push(asset);
        duplicate(&mut s.doc);
        s.doc.timeline.clips[1].asset_id = "second".into();
        s.doc.timeline.trim_ranges = vec![openscreen_core::document::AxcutTrimRange {
            id: "trim".into(),
            asset_id: "second".into(),
            clip_id: Some("copy".into()),
            start_sec: 0.,
            end_sec: 8.,
            reason: String::new(),
            origin: RegionOrigin::User,
        }];
        let mut req = speech("clip_1", 1., 2.);
        req.camera = true;
        let plan = make_plan(s, vec![req.clone()]).unwrap();
        assert_eq!(plan.cameras[0].reference, webcam);
        assert_eq!(plan.cameras[0].frames[0].reference_sec, 10.);
        assert!(summary(s, &plan).contains("clip 2"));
        s.doc.timeline.trim_ranges[0].end_sec = 12.;
        assert!(make_plan(s, vec![req]).err().unwrap().is::<Setup>());
        fs::remove_file(webcam).unwrap();
    }

    #[test]
    fn silent_video_needs_a_voice_reference_only_when_cloning_is_required() {
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        let demo = &mut s.doc.assets[0];
        demo.audio = None;
        demo.camera_track = None;
        demo.video = Some(openscreen_core::document::AxcutAssetVideo {
            width: 640,
            height: 360,
            fps: 24.,
            codec: "h264".into(),
        });
        let request = speech(&s.doc.timeline.clips[0].id, 1., 2.);
        s.fal_voice_model = "minimax-2.8-hd".into();
        s.tts_voice = settings::AUTO_CLONE_VOICE_ID.into();
        let error = make_plan(s, vec![request.clone()]).err().expect("silent source");
        assert_eq!(error.downcast_ref::<Setup>(), Some(&Setup::Voice));
        assert!(Setup::Voice.hint(true, true).contains("fal.ai"));
        s.fal_voice_model = "elevenlabs-v4-turbo".into();
        let preset = make_plan(s, vec![request]).unwrap();
        assert!(!preset.needs_clone());
        assert_eq!(preset.pending_voice_count(), 1);
    }

    #[test]
    fn review_routes_missing_requirements_and_keeps_free_voice_cache() {
        use crate::transcript_review::Command;
        use crate::ui_model::{ActiveDialog, InspectorControlAction, SettingsTab};
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        s.doc.assets[0].camera_track = None;
        s.narration_accept_take(2.4, true, 3., "Un passage", None)
            .unwrap();
        let original = s.doc.clone();
        s.open_transcript_review().unwrap();
        assert_eq!(s.dialog, ActiveDialog::TranscriptReview);
        assert_eq!(setup_needed(s), None, "only a detour explains itself");
        s.apply_panel_action(InspectorControlAction::OpenVoiceSettings);
        s.transcript_review.resume = true;
        assert_eq!(s.settings_tab, SettingsTab::VoiceLipSync);
        assert_eq!(setup_needed(s), Some(Setup::Video));
        s.apply_panel_action(InspectorControlAction::DialogCancel);
        assert_eq!(s.dialog, ActiveDialog::TranscriptReview);
        s.apply_review_command(Command::Camera).unwrap();
        s.transcript_review.resume = true;
        assert_eq!(setup_needed(s), Some(Setup::Key));
        s.settings_tts_key_status = Ok("Vault".into());
        let plan = review(s).unwrap();
        assert!(plan.needs_key() && plan.cameras.is_empty());
        for v in plan.voices {
            cached(&v.fitted);
        }
        s.settings_tts_key_status = Err("Not set".into());
        assert!(!review(s).unwrap().needs_key());
        assert_eq!(s.doc, original);
    }

    #[test]
    fn voice_lipsync_existing_voice_needs_only_a_video_or_camera_source() {
        use crate::narration::Action;
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        s.doc.assets[0].camera_track = Some(AxcutCameraTrack {
            source_path: s.settings_dir.join("absent.mp4").to_string_lossy().into(),
            ..Default::default()
        });
        s.settings_tts_key_status = Ok("Vault".into());
        let sheet = crate::narration::Sheet::new(&s.doc);
        s.narration_place(&sheet, sheet.at_time(0.5), false);
        s.narration_action(Action::RetakeCamera);
        s.transcript_review.resume = true;
        assert!(s.narration_requests().iter().any(|r| r.camera && !r.voice));
        assert_eq!(setup_needed(s), Some(Setup::Video));
        let sample = s.settings_dir.join("user.mp4");
        cached(&sample);
        s.avatar_profile.video_sample_path = Some(sample.to_string_lossy().into());
        assert_eq!(setup_needed(s), None);
        let plan = review(s).unwrap();
        assert!(plan.voices.is_empty());
        assert!(!plan.cameras.is_empty());
        fs::remove_file(sample).unwrap();
    }

    #[test]
    fn a_short_pause_is_generated_with_the_voices_around_it() {
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        let webcam = s.settings_dir.join("camera.mp4");
        cached(&webcam);
        let mut camera = AxcutCameraTrack { source_path: webcam.to_string_lossy().into(), ..Default::default() };
        let spoken = |start, end| Request { voice: false, camera: true, has_voice: true, ..speech(&s.doc.timeline.clips[0].id, start, end) };
        let requests = vec![spoken(0., 0.5), spoken(1.5, 2.)];
        // Removed by hand, the pause splits the passage in two requests, as before.
        camera.exclude_camera(0.5..1.5);
        s.doc.assets[0].camera_track = Some(camera.clone());
        let words = &mut s.doc.transcripts[0].words;
        words.truncate(2);
        for (w, start) in words.iter_mut().zip([0., 1.5]) {
            (w.start_sec, w.end_sec) = (start, start + 0.5);
        }
        assert_eq!(make_plan(s, requests.clone()).unwrap().cameras[0].frames.len(), 2);
        // Left to the camera at rest, it is one request, and one picture.
        camera.rest_camera(0.5..1.5);
        s.doc.assets[0].camera_track = Some(camera);
        let p = make_plan(s, requests).unwrap();
        let shots = &p.cameras[0].frames;
        assert_eq!((shots.len(), shots[0].at, shots[0].duration, shots[0].parts.len()), (1, 0., 2., 2));
        assert_eq!(p.pending_camera_count(), 1);
        cached(&p.cameras[0].output);
        let doc = apply(s.doc.clone(), &p).unwrap();
        let track = host(&doc, &doc.timeline.clips[0]).unwrap().camera_track.as_ref().unwrap();
        assert!(track.excluded_camera.is_empty() && track.resting_camera.is_empty());
        assert!([0.2, 1., 1.8].iter().all(|t| Path::new(track.camera_at(*t).unwrap().path) == p.cameras[0].output));
        fs::remove_file(webcam).unwrap();
    }

    #[test]
    fn camera_on_a_duplicate_detaches_only_its_host_and_reuses_the_render() {
        let s = &mut Fixture::new().0;
        let webcam = s.settings_dir.join("camera.mp4");
        cached(&webcam);
        s.doc.assets[0].camera_track = Some(AxcutCameraTrack {
            source_path: webcam.to_string_lossy().into(),
            ..Default::default()
        });
        duplicate(&mut s.doc);
        let original = s.doc.assets[0].clone();
        let mut edited = speech("copy", 1., 2.);
        edited.voice = false;
        edited.camera = true;
        let silent = make_plan(s, vec![edited.clone()]).unwrap();
        assert!(silent.empty());
        assert_eq!(silent.missing_voice_count(), 1);
        edited.has_voice = true;
        let filmed = make_plan(s, vec![edited.clone()]).unwrap();
        assert_eq!(filmed.cameras.len(), 1);
        assert!(filmed.voices.is_empty());
        assert_eq!(filmed.cameras[0].frames[0].parts[0].sound.offset, 1.);
        bind_take(&mut s.doc, "copy", 1., 2., Path::new("mic.wav"), 1750).unwrap();
        let p = make_plan(s, vec![edited.clone()]).unwrap();
        assert_eq!(p.pending_camera_count(), 1);
        assert_eq!(p.cameras[0].frames[0].parts[0].sound.offset, 1.75);
        cached(&p.cameras[0].output);
        s.doc = apply(s.doc.clone(), &p).unwrap();
        assert_eq!(s.doc.assets[0], original);
        assert_ne!(s.doc.timeline.clips[1].asset_id, original.id);
        let camera = host(&s.doc, &s.doc.timeline.clips[1])
            .unwrap()
            .camera_track
            .as_ref()
            .unwrap();
        assert_eq!(camera.recorded_path(), webcam.to_str());
        assert_eq!(Path::new(&camera.source_path), p.cameras[0].output);
        assert!(!make_plan(s, vec![edited]).unwrap().needs_key());
        fs::remove_file(webcam).unwrap();
    }

    #[test]
    fn inserted_camera_and_voice_can_be_removed_separately_and_reused_from_cache() {
        use crate::narration::{Action, Sheet};
        let s = &mut Fixture::new().0;
        s.doc.timeline.trim_ranges.clear();
        let sample = s.settings_dir.join("sample.mp4");
        cached(&sample);
        s.avatar_profile.video_sample_path = Some(sample.to_string_lossy().into());
        s.narration_accept_take(2.4, true, 2.0, "Bonjour ici", None)
            .unwrap();
        let sheet = Sheet::new(&s.doc);
        s.narration_place(&sheet, sheet.at_time(2.6), false);
        s.narration_action(Action::RetakeCamera);
        let p = plan(s).unwrap();
        assert_eq!(p.voices.len(), 1);
        assert_eq!(p.cameras.len(), 1);
        cached(&p.voices[0].fitted);
        cached(&p.cameras[0].output);
        let request = &p.voices[0].request;
        let id = request.clip_id.clone();
        let index = s
            .doc
            .timeline
            .clips
            .iter()
            .position(|c| c.id == id)
            .unwrap();
        s.doc = apply(s.doc.clone(), &p).unwrap();
        assert!(plan(s).unwrap().empty());
        let camera = |doc: &AxcutDocument| {
            doc.timeline.clips[index]
                .inserted_speech
                .as_ref()
                .unwrap()
                .has_generated_webcam()
        };
        assert!(camera(&s.doc));
        let rendered = s.doc.clone();
        s.narration_action(Action::RestoreRow {
            clip_id: id.clone(),
            span: 0.0..2.0,
        });
        assert!(active_take(&s.doc, request).is_none());
        assert!(camera(&s.doc));
        assert!(s.undo().is_some());
        assert_eq!(s.doc, rendered);
        s.narration_action(Action::RestoreCamera {
            clip_id: id.clone(),
            span: 0.0..2.0,
        });
        assert!(!camera(&s.doc));
        assert!(asset(&s.doc, &s.doc.timeline.clips[index].asset_id)
            .unwrap()
            .camera_track
            .is_none());
        assert_eq!(s.doc.audio_tracks, rendered.audio_tracks);
        assert_eq!(s.doc.transcripts, rendered.transcripts);
        assert!(active_take(&s.doc, request).is_some());
        let sheet = Sheet::new(&s.doc);
        s.narration_place(&sheet, sheet.at_time(2.6), false);
        s.narration_action(Action::RetakeCamera);
        let reuse = plan(s).unwrap();
        assert_eq!(reuse.cameras.len(), 1);
        assert!(reuse.voices.is_empty());
        assert!(!reuse.needs_key());
        fs::remove_file(sample).unwrap();
    }
}

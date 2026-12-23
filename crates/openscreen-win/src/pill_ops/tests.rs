use super::*;
use crate::{
    narration::{Action, Sheet},
    theme::ThemeMode,
    ui_model::{
        compute_editor_layout, create_demo_project_document, EditorWorkspaceMode,
        InspectorControlAction as Control, InspectorFacet,
    },
};
use openscreen_app::narration_clips::{duplicate_clip, insert_hold};
use openscreen_core::{
    region_clipboard,
    commands::DocumentCommand,
    document::{
        validate_document, AnnotationType, AxcutShaderEffectRange, LayoutPreset, LayoutRegion,
    },
    scene::{build_scene_description, SceneOutput},
    timeline::resolve_playback_segments,
};

/// Three different windows on the same asset. Resolving by asset ID alone
/// would place edits in the wrong window (or on several at once).
fn fixture() -> EditorPilotState {
    let mut doc = create_demo_project_document();
    doc.zoom_ranges.clear();
    doc.annotations.clear();
    doc.transcripts.clear();
    doc.transcript = None;
    doc.timeline.trim_ranges.clear();
    doc.timeline.speed_ranges.clear();
    doc.audio_tracks.clear();
    doc.legacy_editor = None;
    let clip = doc.timeline.clips[0].clone();
    doc.timeline.clips = ["a", "b", "c"]
        .into_iter()
        .zip([1., 3., 7.])
        .enumerate()
        .map(|(i, (id, start))| AxcutClip {
            id: id.into(),
            source_start_sec: start,
            source_end_sec: Some(start + 4.),
            timeline_start_sec: i as f64 * 4.,
            timeline_end_sec: i as f64 * 4. + 4.,
            word_refs: vec![],
            ..clip.clone()
        })
        .collect();
    let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "fr");
    state.mode = EditorWorkspaceMode::Edit;
    state.inspector_open = true;
    state.facet = InspectorFacet::Transcript;
    state.selected_id = None;
    state
}

fn cut(st: &mut EditorPilotState, start_sec: f64, end_sec: f64) -> String {
    st.apply_command(DocumentCommand::TrimClip {
        asset_id: None,
        clip_id: None,
        start_sec,
        end_sec,
        reason: None,
    })
    .unwrap();
    st.doc
        .timeline
        .trim_ranges
        .iter()
        .find(|r| {
            let first = st
                .doc
                .timeline
                .clips
                .iter()
                .find(|c| c.timeline_end_sec > start_sec)
                .unwrap();
            r.clip_id.as_deref() == Some(&first.id)
                && (r.start_sec - first.source_start_sec + first.timeline_start_sec - start_sec)
                    .abs()
                    < 1e-6
        })
        .unwrap()
        .id
        .clone()
}

fn reorder(st: &mut EditorPilotState, pos: usize) {
    st.apply_command(DocumentCommand::ReorderClip {
        clip_id: "b".into(),
        to_index: pos,
    })
    .unwrap();
}

fn visible(st: &EditorPilotState, k: Kind) -> Vec<TimelinePillRect> {
    compute_editor_layout(st, 1460., 920.)
        .pills
        .into_iter()
        .filter(|p| p.kind == k)
        .collect()
}

fn spans(st: &EditorPilotState, k: Kind) -> Vec<(f64, f64)> {
    lane(&st.doc, k)
        .iter()
        .map(|p| (p.bounds.start, p.bounds.end))
        .collect()
}

#[test]
fn cut_across_occurrences_is_one_pill_for_layout_playback_and_transcript() {
    let mut st = fixture();
    let id = cut(&mut st, 3.5, 5.);
    let trims = &st.doc.timeline.trim_ranges;
    assert_eq!(trims.len(), 2);
    assert_eq!(
        (
            trims[0].clip_id.as_deref(),
            trims[0].start_sec,
            trims[0].end_sec
        ),
        (Some("a"), 4.5, 5.)
    );
    assert_eq!(
        (
            trims[1].clip_id.as_deref(),
            trims[1].start_sec,
            trims[1].end_sec
        ),
        (Some("b"), 3., 4.)
    );
    let end = resolve_playback_segments(&st.doc.timeline.clips, trims)
        .last()
        .unwrap()
        .timeline_end_sec;
    assert_eq!(end, 10.5);
    assert_eq!(visible(&st, Kind::Trim).len(), 1);
    let s = Sheet::new(&st.doc);
    assert_eq!(s.cuts, vec![3.5..5.]);
    assert!(s.pieces.iter().all(|p| p.time.end <= 3.5 || p.time.start >= 5.));
    assert!(s.pieces.iter().any(|p| p.clip == 2));
    st.narration_action(Action::RestoreCut { start: s.cuts[0].start });
    assert!(st.doc.timeline.trim_ranges.is_empty());
    st.undo().unwrap();
    reorder(&mut st, 2);
    assert_eq!(spans(&st, Kind::Trim), [(3.5, 4.), (8., 9.)]);
    assert_eq!(Sheet::new(&st.doc).cuts, vec![3.5..4., 8.0..9.0]);
    assert_eq!(visible(&st, Kind::Trim).len(), 2);
    reorder(&mut st, 1);
    assert_eq!(spans(&st, Kind::Trim), [(3.5, 5.)]);
    st.selected_id = Some(id);
    assert!(st.copy_selected_region());
    st.timeline_sec = 7.5;
    assert!(st.paste_copied_region());
    assert_eq!(spans(&st, Kind::Trim), [(3.5, 5.), (7.5, 9.)]);
    st.apply_panel_action(Control::DeleteSelectedRegion);
    assert_eq!(spans(&st, Kind::Trim), [(3.5, 5.)]);
    st.undo().unwrap();
    assert_eq!(st.doc.timeline.trim_ranges.len(), 4);
}

#[test]
fn handles_keep_transcript_open_on_click_drag_and_release_and_keep_mouse_offset() {
    let mut st = fixture();
    let id = cut(&mut st, 2., 3.);
    let orig = st.doc.clone();
    let layout = compute_editor_layout(&st, 1460., 920.);
    let pill = visible(&st, Kind::Trim).pop().unwrap();
    let y = pill.rect.y + pill.rect.height * 0.5;
    let x = pill.rect.x + pill.rect.width - 5.;
    let dx = layout.scrub_track.width / 12.;
    for width in [0., 2.] {
        let d = begin_pointer(&orig, &pill, x, y, false, false).unwrap();
        assert!(matches!(d, ActiveDrag::TimelinePillResizeRight { .. }));
        st.active_drag = Some(d.clone());
        drag_to(&mut st, &orig, &d, x + dx * width, 1. / f64::from(dx), 12.);
        assert_eq!(st.selected_id, None);
        assert!(st.inspector_open);
        assert_eq!(st.facet, InspectorFacet::Transcript);
        assert_eq!(
            compute_editor_layout(&st, 1460., 920.).scrub_track,
            layout.scrub_track
        );
        activate_body_on_release(&mut st, &orig, x + dx * width, y);
        st.active_drag.take();
        assert_eq!(st.selected_id, None);
        assert_eq!(
            compute_editor_layout(&st, 1460., 920.).scrub_track,
            layout.scrub_track
        );
        assert!(
            (lookup(&st.doc, &id, Kind::Trim).unwrap().end - 3. - f64::from(width)).abs() < 1e-5
        );
    }
    assert_eq!(st.doc.timeline.trim_ranges.len(), 2);
    assert!(matches!(
        begin_pointer(&orig, &pill, x, y, true, false),
        Some(ActiveDrag::TimelinePillResizeLeft { .. })
    ));
    let body_x = pill.rect.x + pill.rect.width * 0.5;
    st.active_drag = begin_pointer(&orig, &pill, body_x, y, false, false);
    activate_body_on_release(&mut st, &orig, body_x, y);
    assert_eq!(st.selected_id, None);
    st.doc = orig.clone();
    activate_body_on_release(&mut st, &orig, body_x, y);
    assert_eq!(st.selected_id, Some(id));
}

#[test]
fn dragging_from_snapshot_does_not_absorb_neighbours_and_restore_is_exact() {
    let mut st = fixture();
    let id = cut(&mut st, 1., 2.);
    cut(&mut st, 5., 6.);
    let orig = st.doc.clone();
    move_pill(&mut st, &orig, &id, Kind::Trim, 1., 8.);
    assert_eq!(spans(&st, Kind::Trim), [(1., 6.)]);
    move_pill(&mut st, &orig, &id, Kind::Trim, 3.5, 4.5);
    assert_eq!(spans(&st, Kind::Trim), [(3.5, 4.5), (5., 6.)]);
    move_pill(&mut st, &orig, &id, Kind::Trim, 1., 2.);
    assert_eq!(st.doc, orig);
}

fn effects(st: &mut EditorPilotState) {
    st.apply_command(DocumentCommand::AddZoomRegion {
        start_ms: 3000.,
        end_ms: 5000.,
        depth: 3,
        cx: 0.5,
        cy: 0.5,
        clip_id: None,
    })
    .unwrap();
    st.apply_command(DocumentCommand::AddAnnotation {
        kind: AnnotationType::Text,
        start_ms: 3000.,
        end_ms: 5000.,
        content: "Note".into(),
        x: 20.,
        y: 20.,
        width: 30.,
        height: 14.,
    })
    .unwrap();
    st.doc.timeline.speed_ranges.push(openscreen_core::document::AxcutRange {
        start_sec: 3.,
        end_sec: 5.,
        reason: "1.50×".into(),
    });
    st.sync_legacy_speed_regions();
}

#[test]
fn effect_inspector_reorders_and_render_follow_occurrences_across_seams() {
    let mut st = fixture();
    effects(&mut st);
    st.selected_id = Some(st.doc.zoom_ranges[1].id.clone());
    st.apply_panel_action(Control::SetZoomDepth(4));
    assert!(st.doc.zoom_ranges.iter().all(|r| r.depth == 4));
    for k in [Kind::Zoom, Kind::Annotation, Kind::Speed] {
        assert_eq!(visible(&st, k).len(), 1);
        assert_eq!(spans(&st, k), [(3., 5.)]);
    }
    reorder(&mut st, 2);
    for k in [Kind::Zoom, Kind::Annotation, Kind::Speed] {
        assert_eq!(spans(&st, k), [(3., 4.), (8., 9.)]);
        assert_eq!(visible(&st, k).len(), 2);
    }
    let scene = build_scene_description(
        &st.doc,
        SceneOutput {
            width: 1280,
            height: 720,
            fps: Some(30.),
        },
    );
    assert_eq!(scene.zoom_regions.len(), 2);
    assert_eq!(scene.annotations.len(), 2);
    assert_eq!(scene.speed_regions.len(), 2);
    for idx in [0, 2] {
        assert!(scene.zoom_regions.iter().any(|r| r.clip_index == Some(idx)));
        assert!(scene.annotations.iter().any(|r| r.clip_index == Some(idx)));
        assert!(scene
            .speed_regions
            .iter()
            .any(|r| r.clip_index == Some(idx)));
    }
    reorder(&mut st, 1);
    for k in [Kind::Zoom, Kind::Annotation, Kind::Speed] {
        assert_eq!(spans(&st, k), [(3., 5.)]);
        let id = visible(&st, k)[0].id.clone();
        let before = st.doc.clone();
        move_pill(&mut st, &before, &id, k, 2., 10.);
        assert_eq!(spans(&st, k), [(2., 10.)]);
        st.selected_id = Some(id);
        st.apply_panel_action(Control::DeleteSelectedRegion);
        assert_eq!(visible(&st, k).len(), 0);
    }
    assert!(st
        .doc
        .legacy_editor
        .as_ref()
        .unwrap()
        .get("speedRegions")
        .is_none());
}

#[test]
fn inserted_hold_and_duplicate_only_carry_their_own_intersections() {
    let mut st = fixture();
    effects(&mut st);
    cut(&mut st, 3., 5.);
    let hold = insert_hold(&mut st.doc, "a", 4.5, 2.).unwrap();
    for k in [Kind::Trim, Kind::Zoom, Kind::Annotation, Kind::Speed] {
        assert_eq!(spans(&st, k), [(3., 3.5), (5.5, 7.)], "{k:?}");
    }
    let id = cut(&mut st, 4., 5.);
    assert_eq!(
        st.doc
            .timeline
            .trim_ranges
            .iter()
            .find(|r| r.id == id)
            .unwrap()
            .clip_id
            .as_ref(),
        Some(&hold)
    );
    let dup = duplicate_clip(&mut st.doc, "b").unwrap();
    st.doc = serde_json::from_slice(&serde_json::to_vec(&st.doc).unwrap()).unwrap();
    validate_document(&st.doc).unwrap();
    assert!(st
        .doc
        .timeline
        .trim_ranges
        .iter()
        .any(|r| r.clip_id.as_ref() == Some(&dup)));
    let own = st
        .doc
        .timeline
        .trim_ranges
        .iter()
        .find(|r| r.clip_id.as_ref() == Some(&dup))
        .unwrap()
        .id
        .clone();
    assert!(pills::remove_trim_pill(&mut st.doc, &own));
    assert!(st
        .doc
        .timeline
        .trim_ranges
        .iter()
        .any(|r| r.clip_id.as_deref() == Some("b")));
    assert_eq!(spans(&st, Kind::Trim), [(3., 3.5), (4., 5.), (5.5, 7.)]);
    for k in [Kind::Zoom, Kind::Annotation, Kind::Speed] {
        assert_eq!(spans(&st, k), [(3., 3.5), (5.5, 7.), (10., 11.)], "{k:?}");
    }
}

#[test]
fn layout_and_shader_legacy_ranges_anchor_before_reorder() {
    let mut st = fixture();
    st.doc.layout_regions = Some(vec![LayoutRegion {
        id: "layout".into(),
        start_ms: 3000.,
        end_ms: 5000.,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        preset: LayoutPreset::DualFrame,
        legacy_camera: None,
        follows_default: false,
    }]);
    st.doc.shader_effect_ranges = Some(vec![AxcutShaderEffectRange {
        id: "shader".into(),
        start_ms: 3000.,
        end_ms: 5000.,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        effect_id: "fx".into(),
        values: Default::default(),
        animate: None,
        target: Default::default(),
    }]);
    for (pos, n) in [(2, 2), (1, 1)] {
        reorder(&mut st, pos);
        assert_eq!(
            pills::region_pills(st.doc.layout_regions.as_ref().unwrap()).len(),
            n
        );
        assert_eq!(
            pills::region_pills(st.doc.shader_effect_ranges.as_ref().unwrap()).len(),
            n
        );
    }
}

#[test]
fn changing_one_of_two_merged_speeds_splits_the_pill() {
    let mut st = fixture();
    let range = |start_sec, end_sec| openscreen_core::document::AxcutRange {
        start_sec,
        end_sec,
        reason: "1.5×".into(),
    };
    st.doc.timeline.speed_ranges = vec![range(1., 2.), range(2., 3.)];
    let merged = visible(&st, Kind::Speed);
    assert_eq!(merged.len(), 1);
    let r = merged[0].rect;
    let (x, y) = (r.x + r.width * 0.75, r.y + r.height / 2.);
    let ui = compute_editor_layout(&st, 1460., 920.);
    let pressed = member_under_pointer(&st, &ui, &merged[0], x);
    st.active_drag = begin_pointer(&st.doc, &pressed, x, y, false, false);
    let orig = st.doc.clone();
    activate_body_on_release(&mut st, &orig, x, y);
    let right = st.selected_id.clone().unwrap();
    set_speed(&mut st.doc, &right, "2×");
    let split = visible(&st, Kind::Speed);
    assert_eq!(split.len(), 2);
    assert_eq!(st.doc.timeline.speed_ranges[0].reason, "1.5×");
}

#[test]
fn overlapping_annotation_pills_are_individually_selectable_across_clips() {
    let mut st = fixture();
    effects(&mut st);
    let base = visible(&st, Kind::Annotation).remove(0);
    let (copy, _) = region_clipboard::copy(&st.doc, &base.id).unwrap();
    let pasted = region_clipboard::paste(&mut st.doc, copy, 3.5).unwrap();
    let both = visible(&st, Kind::Annotation);
    assert_eq!(both.len(), 2);
    let upper = both.iter().find(|p| p.id == pasted).unwrap();
    let lower = both.iter().find(|p| p.id == base.id).unwrap();
    assert!(upper.rect.y + upper.rect.height <= lower.rect.y);
    assert_eq!(lower.rect.y, base.rect.y);
    st.selected_id = Some(pasted);
    st.apply_panel_action(Control::DeleteSelectedRegion);
    assert_eq!(spans(&st, Kind::Annotation), [(3., 5.)]);
    assert_eq!(st.doc.annotations.len(), 2);
}

#[test]
fn clip_reorder_moves_grabbed_card_and_its_trim_without_touching_the_document() {
    use crate::clip_reorder::{ClipReorder, Preview};
    use std::time::{Duration, Instant};
    let mut st = fixture();
    cut(&mut st, 3., 5.);
    let original = st.doc.clone();
    let ui = compute_editor_layout(&st, 1460., 920.);
    let start = ui.scrub_track.x;
    let slot = ui.scrub_track.width / 3.;
    let anchor = start + 40.;
    let now = Instant::now();
    let mut drag = ClipReorder::new(&st, &ui, 0, anchor);
    drag.update(anchor + 3., now);
    assert!(drag.click());
    drag.update(start + slot * 1.8, now);
    assert_eq!(drag.destination(), Some(1));
    st.active_drag = Some(ActiveDrag::ClipReorder(drag));
    let frame = Preview::render(&st, &ui, now).unwrap();
    let x = |v: &Preview, id: &str| v.pills.iter().find(|p| p.id == id).unwrap().rect.x;
    assert!((x(&frame, "a") - (start + slot * 1.8 - 40.)).abs() < 0.01);
    assert!((x(&frame, "b") - start - slot).abs() < 0.01);
    let mid = Preview::render(&st, &ui, now + Duration::from_millis(55)).unwrap();
    assert!(x(&mid, "b") > start && x(&mid, "b") < start + slot);
    let settled = Preview::render(&st, &ui, now + Duration::from_millis(200)).unwrap();
    assert!((x(&settled, "b") - start).abs() < 0.01);
    assert_eq!(x(&frame, "a"), x(&settled, "a"));
    assert_eq!(
        settled
            .pills
            .iter()
            .rfind(|p| p.kind == Kind::Clip)
            .unwrap()
            .id,
        "a"
    );
    assert_eq!(
        settled
            .pills
            .iter()
            .filter(|p| p.kind == Kind::Trim)
            .count(),
        2
    );
    st.active_drag = None;
    assert!(Preview::render(&st, &ui, now).is_none());
    assert_eq!(st.doc, original);
}

#[test]
fn clip_reorder_accounts_for_hidden_clips_and_direction_on_a_zoomed_ruler() {
    use crate::clip_reorder::ClipReorder;
    for lang in ["fr", "ar"] {
        let mut st = fixture();
        st.locale = lang.into();
        st.timeline_zoom = 1.5;
        st.timeline_scroll_x = 4.;
        let ui = compute_editor_layout(&st, 1460., 920.);
        assert_eq!(ui.rtl, lang == "ar");
        let at = |frac: f32| {
            ui.scrub_track.x + ui.scrub_track.width * if ui.rtl { 1. - frac } else { frac }
        };
        let now = std::time::Instant::now();
        let mut drag = ClipReorder::new(&st, &ui, 2, at(0.8));
        drag.update(at(0.20), now);
        assert_eq!(drag.destination(), Some(1));
        drag.update(at(0.45), now);
        assert!(!drag.click());
        assert_eq!(drag.destination(), None);
    }
}

#[cfg(windows)]
#[test]
fn clip_reorder_renders_card_under_the_pointer_on_the_native_surface() {
    use crate::clip_reorder::ClipReorder;
    use std::time::{Duration, Instant};
    let mut st = fixture();
    cut(&mut st, 0.75, 2.);
    let ui = compute_editor_layout(&st, 1460., 920.);
    let slot = ui.scrub_track.width / 3.;
    let x = ui.scrub_track.x;
    let first = x + 0.35 * slot;
    let pointer = x + 1.6 * slot;
    let mut drag = ClipReorder::new(&st, &ui, 0, first);
    drag.update(pointer, Instant::now() - Duration::from_secs(1));
    st.active_drag = Some(ActiveDrag::ClipReorder(drag));
    let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().unwrap();
    let (mut pixels, layout) = gpu.render_to_bgra_pixels(1460, 920, 96., &st).unwrap();
    let green =
        |x: f32| pixels[((layout.lane_clip_rect.y as usize + 12) * 1460 + x as usize) * 4 + 1];
    assert!(green(pointer) > 130 && green(first) > 130);
    assert!(
        green(x + slot * 1.12) < 90,
        "displaced card must leave a gap before the pointer"
    );
    if let Some(dir) = std::env::var_os("OS_PANEL_QA") {
        for px in pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        image::save_buffer(
            std::path::Path::new(&dir).join("glissement.png"),
            &pixels,
            1460,
            920,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
}

#[test]
fn audio_pill_left_and_right_edge_trim_updates_offset_and_preserves_source_duration() {
    use openscreen_core::document::{AudioTrackKind, AxcutAudioTrack, RegionOrigin};

    let mut st = fixture();
    st.doc.audio_tracks.push(AxcutAudioTrack {
        id: "aud_1".into(),
        asset_id: "music_asset".into(),
        label: "Music".into(),
        start_ms: 2000.0,
        end_ms: 6000.0,
        offset_ms: 1000,
        duration_sec: 8.0,
        gain_db: 0.0,
        fade_in_ms: 0,
        fade_out_ms: 0,
        end_overflow_ms: None,
        muted: false,
        loop_enabled: false,
        loop_start_sec: None,
        kind: AudioTrackKind::Music,
        track_id: None,
        clip_id: None,
        source_start_sec: Some(1.0),
        source_end_sec: None,
        origin: RegionOrigin::User,
        level_keys: Vec::new(),
    });
    st.selected_id = Some("aud_1".into());
    st.inspector_open = true;

    let original = st.doc.clone();
    // 1. Left-edge trim inward by +1.5s -> start 2.0->3.5s, offset 1000->2500ms, source duration stays 8.0s
    let drag_left = ActiveDrag::TimelinePillResizeLeft {
        id: "aud_1".into(),
        kind: Kind::Audio,
        anchor_x: 100.0,
        orig_start_sec: 2.0,
        orig_end_sec: 6.0,
    };
    drag_to(&mut st, &original, &drag_left, 175.0, 0.02, 12.0);
    let tr = &st.doc.audio_tracks[0];
    assert!((tr.start_ms - 3500.0).abs() < 1e-3, "start={}", tr.start_ms);
    assert!((tr.end_ms - 6000.0).abs() < 1e-3, "end={}", tr.end_ms);
    assert_eq!(tr.offset_ms, 2500);
    assert!((tr.source_start_sec.unwrap_or(-1.0) - 2.5).abs() < 1e-3);
    assert!((tr.duration_sec - 8.0).abs() < 1e-6, "source duration_sec must stay intact");

    // Inspector live readout reflects trimmed range & offset immediately
    let lay = compute_editor_layout(&st, 1440.0, 900.0);
    let range_lbl = lay
        .inspector_controls
        .iter()
        .find(|c| c.id == "sel.aud.range")
        .map(|c| c.label.as_str())
        .expect("sel.aud.range");
    assert!(
        range_lbl.contains("0:03") && range_lbl.contains("0:06") && range_lbl.contains("2.5s"),
        "unexpected live audio readout: {range_lbl}"
    );

    // 2. Left-edge trim outward past offset_ms=1.0s clamps at start - offset = 1.0s (offset_ms = 0)
    drag_to(&mut st, &original, &drag_left, 0.0, 0.02, 12.0);
    let tr = &st.doc.audio_tracks[0];
    assert!((tr.start_ms - 1000.0).abs() < 1e-3, "clamped start={}", tr.start_ms);
    assert_eq!(tr.offset_ms, 0);
    assert!((tr.duration_sec - 8.0).abs() < 1e-6);

    // 3. Right-edge trim outward without loop clamps to start + (duration_sec - offset) = 2 + 7 = 9.0s
    let drag_right = ActiveDrag::TimelinePillResizeRight {
        id: "aud_1".into(),
        kind: Kind::Audio,
        anchor_x: 100.0,
        orig_start_sec: 2.0,
        orig_end_sec: 6.0,
    };
    drag_to(&mut st, &original, &drag_right, 400.0, 0.02, 12.0);
    let tr = &st.doc.audio_tracks[0];
    assert!((tr.end_ms - 9000.0).abs() < 1e-3, "clamped end={}", tr.end_ms);
    assert_eq!(tr.offset_ms, 1000);
    assert!((tr.duration_sec - 8.0).abs() < 1e-6);

    // 4. With loop_enabled=true, right-edge can extend past source duration up to timeline end (12.0s)
    let mut looped_orig = original.clone();
    looped_orig.audio_tracks[0].loop_enabled = true;
    st.doc = looped_orig.clone();
    drag_to(&mut st, &looped_orig, &drag_right, 400.0, 0.02, 12.0);
    let tr = &st.doc.audio_tracks[0];
    assert!((tr.end_ms - 12000.0).abs() < 1e-3, "looped end={}", tr.end_ms);
    assert!((tr.duration_sec - 8.0).abs() < 1e-6);

    // 5. Body move shifts start/end while preserving offset_ms and duration_sec
    st.doc = original.clone();
    let drag_move = ActiveDrag::TimelinePillMove {
        id: "aud_1".into(),
        kind: Kind::Audio,
        anchor_x: 100.0,
        anchor_y: 0.0,
        orig_start_sec: 2.0,
        orig_end_sec: 6.0,
    };
    drag_to(&mut st, &original, &drag_move, 200.0, 0.02, 12.0);
    let tr = &st.doc.audio_tracks[0];
    assert!((tr.start_ms - 4000.0).abs() < 1e-3);
    assert!((tr.end_ms - 8000.0).abs() < 1e-3);
    assert_eq!(tr.offset_ms, 1000);
    assert!((tr.duration_sec - 8.0).abs() < 1e-6);

    // 6. Waveform peak slicing follows offset_ms & span_ms (`WIN-07`):
    //    loud 0..2s burst followed by quiet 2..5s tail.
    let peaks = vec![0.95_f32, 0.95, 0.95, 0.95, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1];
    let left_trimmed = super::slice_audio_waveform_peaks(&peaks, 2500, 2500.0, 5.0, false);
    assert!(
        left_trimmed.iter().all(|&p| p < 0.2),
        "Left-trimmed waveform must omit initial 0..2s burst: {:?}",
        &left_trimmed[..4.min(left_trimmed.len())]
    );
    let right_trimmed = super::slice_audio_waveform_peaks(&peaks, 0, 1500.0, 5.0, false);
    assert!(
        right_trimmed.iter().all(|&p| p > 0.8),
        "Right-trimmed waveform must keep initial 0..1.5s burst: {:?}",
        &right_trimmed[..4.min(right_trimmed.len())]
    );
    let looped = super::slice_audio_waveform_peaks(&peaks, 4500, 1500.0, 5.0, true);
    assert!(looped[0] < 0.2 && looped[looped.len() - 1] > 0.8, "Looped slice must wrap back into burst");
}

#[test]
fn live_inspector_readout_updates_during_trim_zoom_and_speed_drag() {
    let mut st = fixture();
    effects(&mut st);
    cut(&mut st, 1.0, 2.5);
    let trim_id = visible(&st, Kind::Trim)[0].id.clone();
    let zoom_id = visible(&st, Kind::Zoom)[0].id.clone();
    let speed_id = visible(&st, Kind::Speed)[0].id.clone();

    // Trim resize updates `sel.trim.range`
    st.selected_id = Some(trim_id.clone());
    st.inspector_open = true;
    let before = compute_editor_layout(&st, 1440.0, 900.0)
        .inspector_controls
        .into_iter()
        .find(|c| c.id == "sel.trim.range")
        .expect("sel.trim.range before")
        .label;
    let orig = st.doc.clone();
    let d_trim = ActiveDrag::TimelinePillResizeRight {
        id: trim_id,
        kind: Kind::Trim,
        anchor_x: 100.0,
        orig_start_sec: 1.0,
        orig_end_sec: 2.5,
    };
    drag_to(&mut st, &orig, &d_trim, 150.0, 0.02, 12.0);
    let after = compute_editor_layout(&st, 1440.0, 900.0)
        .inspector_controls
        .into_iter()
        .find(|c| c.id == "sel.trim.range")
        .expect("sel.trim.range after")
        .label;
    assert_ne!(before, after, "Trim Inspector readout must update live during drag");
    assert!(
        after.contains("2.5s") && (after.contains("hidden") || after.contains("masqué")),
        "expected 2.5s hidden duration in {after}"
    );

    // Zoom resize updates `sel.zoom.range`
    st.selected_id = Some(zoom_id.clone());
    let z_before = compute_editor_layout(&st, 1440.0, 900.0)
        .inspector_controls
        .into_iter()
        .find(|c| c.id == "sel.zoom.range")
        .expect("sel.zoom.range before")
        .label;
    let orig_z = st.doc.clone();
    let d_zoom = ActiveDrag::TimelinePillResizeRight {
        id: zoom_id,
        kind: Kind::Zoom,
        anchor_x: 100.0,
        orig_start_sec: 3.0,
        orig_end_sec: 5.0,
    };
    drag_to(&mut st, &orig_z, &d_zoom, 200.0, 0.02, 12.0);
    let z_after = compute_editor_layout(&st, 1440.0, 900.0)
        .inspector_controls
        .into_iter()
        .find(|c| c.id == "sel.zoom.range")
        .expect("sel.zoom.range after")
        .label;
    assert_ne!(z_before, z_after, "Zoom Inspector readout must update live during drag");

    // Speed resize updates `sel.speed.range`
    st.selected_id = Some(speed_id.clone());
    let s_before = compute_editor_layout(&st, 1440.0, 900.0)
        .inspector_controls
        .into_iter()
        .find(|c| c.id == "sel.speed.range")
        .expect("sel.speed.range before")
        .label;
    let orig_s = st.doc.clone();
    let d_speed = ActiveDrag::TimelinePillResizeRight {
        id: speed_id,
        kind: Kind::Speed,
        anchor_x: 100.0,
        orig_start_sec: 3.0,
        orig_end_sec: 5.0,
    };
    drag_to(&mut st, &orig_s, &d_speed, 200.0, 0.02, 12.0);
    let s_after = compute_editor_layout(&st, 1440.0, 900.0)
        .inspector_controls
        .into_iter()
        .find(|c| c.id == "sel.speed.range")
        .expect("sel.speed.range after")
        .label;
    assert_ne!(s_before, s_after, "Speed Inspector readout must update live during drag");
}

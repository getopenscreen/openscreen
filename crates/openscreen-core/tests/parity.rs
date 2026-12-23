use std::ffi::CStr;
use std::path::PathBuf;
use std::ptr;

use openscreen_core::document::{
    create_empty_document, ensure_document, migrate_v2_project_to_axcut_document,
    parse_document_file, validate_document, AxcutClip, AxcutDocument, AxcutTrimRange,
    LayoutPreset, RegionOrigin, Rotation3DPreset, AXCUT_SCHEMA_VERSION,
};
use openscreen_core::ffi_abi::{
    os_ai_providers_json, os_audio_resolve_mix_json, os_command_apply_json, os_core_version,
    os_document_build_scene_json, os_document_destroy, os_document_parse,
    os_document_resolve_native_position, os_document_to_json, os_engine_create, os_engine_destroy,
    os_export_plan_json, os_history_create, os_history_destroy, os_migrate_safestorage_json,
    os_redo, os_store_create_project, os_store_destroy, os_store_list_projects_json,
    os_store_open, os_str_free, os_stt_model_manifest_json, os_surface_compute_viewport,
    os_surface_validate_zero_copy, os_undo, OsGpuBackend, OsGpuSurfaceDesc, OsOwnedStr,
    OsStatusCode, OsViewportRect,
};
use openscreen_core::scene::{
    build_scene_description, SceneBackground, SceneDescription, SceneOutput, WallpaperMotion,
};
use openscreen_core::timeline::{
    clamp_span_against_neighbours, coalesce_by_identity, coalesce_regions_for_ruler,
    coalesced_trim_groups, project_regions_to_source, region_identity_key,
    resolve_native_position, resolve_playback_segments, resolve_region_ids, IdentifiedSpan,
    RegionPillOptions, SpanBounds, DEFAULT_COALESCE_EPSILON_SEC,
};
use serde_json::{json, Value};

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .join("fixture")
}

fn make_clip(
    id: &str,
    asset_id: &str,
    source_start: f64,
    source_end: f64,
    timeline_start: f64,
    timeline_end: f64,
) -> AxcutClip {
    AxcutClip {
        id: id.to_owned(),
        asset_id: asset_id.to_owned(),
        source_start_sec: source_start,
        source_end_sec: Some(source_end),
        timeline_start_sec: timeline_start,
        timeline_end_sec: timeline_end,
        word_refs: Vec::new(),
        origin: RegionOrigin::User,
        reason: "test".to_owned(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
        sound: None,
    }
}

fn make_trim(asset_id: &str, clip_id: Option<&str>, start: f64, end: f64) -> AxcutTrimRange {
    AxcutTrimRange {
        id: format!("t_{start}_{end}"),
        asset_id: asset_id.to_owned(),
        clip_id: clip_id.map(str::to_owned),
        start_sec: start,
        end_sec: end,
        reason: String::new(),
        origin: RegionOrigin::User,
    }
}

// ---------------------------------------------------------------------------
// 1. Real repository fixture parity tests (crates/fixture/*.json)
// ---------------------------------------------------------------------------

#[test]
fn scene_fixtures_roundtrip_with_compositor_contract() {
    let dir = fixture_dir();
    let tilt_raw = std::fs::read_to_string(dir.join("scene-tilt.json")).expect("scene-tilt.json");
    let tilt_scene: SceneDescription =
        serde_json::from_str(&tilt_raw).expect("parse scene-tilt.json");
    assert_eq!(tilt_scene.clips.len(), 1);
    assert_eq!(tilt_scene.zoom_regions.len(), 3);
    assert_eq!(tilt_scene.zoom_regions[0].rotation.as_deref(), Some("iso"));
    assert_eq!(tilt_scene.output.width, 1920);
    assert_eq!(tilt_scene.output.height, 1080);

    // Re-serialize and re-parse losslessly.
    let reserialized = serde_json::to_string(&tilt_scene).expect("serialize tilt scene");
    let reparsed: SceneDescription =
        serde_json::from_str(&reserialized).expect("reparse tilt scene");
    assert_eq!(tilt_scene, reparsed);

    let aurora_raw = std::fs::read_to_string(dir.join("scene-gradient-aurora.json"))
        .expect("scene-gradient-aurora.json");
    let aurora: SceneDescription =
        serde_json::from_str(&aurora_raw).expect("parse scene-gradient-aurora.json");
    match &aurora.background {
        SceneBackground::Gradient {
            angle_deg,
            stops,
            motion,
            ..
        } => {
            assert_eq!(*angle_deg, 135.0);
            assert_eq!(stops.len(), 2);
            assert_eq!(*motion, WallpaperMotion::Aurora);
        }
        other => panic!("expected gradient background, got {other:?}"),
    }

    let still_raw = std::fs::read_to_string(dir.join("scene-gradient-still.json"))
        .expect("scene-gradient-still.json");
    let still: SceneDescription =
        serde_json::from_str(&still_raw).expect("parse scene-gradient-still.json");
    assert!(matches!(
        still.background,
        SceneBackground::Gradient {
            motion: WallpaperMotion::None,
            ..
        }
    ));

    // Also verify fixture.json metadata from origin/main is readable.
    let meta_raw = std::fs::read_to_string(dir.join("fixture.json")).expect("fixture.json");
    let meta: Value = serde_json::from_str(&meta_raw).expect("parse fixture.json");
    assert_eq!(meta["duration_s"].as_f64(), Some(6.0));
    assert_eq!(meta["frames_per_source"].as_u64(), Some(360));
}

// ---------------------------------------------------------------------------
// 2. AxcutDocument v9 schema round-trip & validation invariants
// ---------------------------------------------------------------------------

#[test]
fn empty_document_matches_ts_create_empty_document_shape() {
    let doc = create_empty_document("proj_1", "Demo", "2026-01-01T00:00:00.000Z");
    validate_document(&doc).expect("valid empty document");

    let json_val = serde_json::to_value(&doc).expect("serialize");
    assert_eq!(json_val["schemaVersion"], json!(AXCUT_SCHEMA_VERSION));
    assert_eq!(json_val["project"]["id"], json!("proj_1"));
    assert_eq!(json_val["transcript"], Value::Null);
    assert_eq!(json_val["legacyEditor"], Value::Null);
    assert_eq!(json_val["assets"], json!([]));
    assert!(json_val.get("shaderEffects").is_none());
    assert!(json_val.get("layoutRegions").is_none());

    let serialized = serde_json::to_string(&doc).expect("to_string");
    let reparsed = ensure_document(&serialized).expect("reparse");
    assert_eq!(doc, reparsed);
}

#[test]
fn v9_document_with_all_subsystems_roundtrips_and_enforces_transforms() {
    let raw = json!({
        "schemaVersion": 9,
        "project": {
            "id": "proj_full",
            "title": "Full Demo",
            "createdAt": "2026-10-01T12:00:00.000Z",
            "updatedAt": "2026-10-01T12:05:00.000Z",
            "primaryAssetId": "asset_1",
            "vocabulary": "OpenScreen, DirectComposition"
        },
        "assets": [
            {
                "id": "asset_1",
                "kind": "video",
                "label": "Screen",
                "originalPath": "/tmp/screen.mp4",
                "durationSec": 20.0,
                "video": { "codec": "h264", "width": 1920, "height": 1080, "fps": 60.0 },
                "cameraTrack": { "sourcePath": "/tmp/cam.mp4", "startMs": 0, "offsetMs": -40, "visible": true, "width": 1280, "height": 720 }
            },
            {
                "id": "asset_bgm",
                "kind": "audio",
                "label": "BGM",
                "originalPath": "/tmp/bgm.wav",
                "durationSec": 30.0
            }
        ],
        "transcripts": [{
            "assetId": "asset_1",
            "language": "en",
            "segments": [{ "id": "seg_1", "kind": "speech", "startSec": 0.5, "endSec": 2.0, "text": "Hello world", "wordIds": ["w1", "w2"] }],
            "words": [
                { "id": "w1", "segmentId": "seg_1", "startSec": 0.5, "endSec": 1.1, "text": "Hello" },
                { "id": "w2", "segmentId": "seg_1", "startSec": 1.1, "endSec": 2.0, "text": "world", "originalText": "word", "source": "user" }
            ]
        }],
        "timeline": {
            "clips": [{
                "id": "clip_1",
                "assetId": "asset_1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 20.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 20.0,
                "origin": "user",
                "cropRegion": { "x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0 },
                "rotation": 180
            }],
            "skipRanges": [{
                "id": "trim_1",
                "assetId": "asset_1",
                "clipId": "clip_1",
                "startSec": 4.0,
                "endSec": 6.0,
                "origin": "user"
            }]
        },
        "annotations": [{
            "id": "ann_1",
            "startMs": 1000,
            "endMs": 3000,
            "clipId": "clip_1",
            "sourceStartSec": 1.0,
            "sourceEndSec": 3.0,
            "type": "text",
            "content": "Note",
            "space": "frame",
            "position": { "x": 10.0, "y": 15.0 },
            "size": { "width": 30.0, "height": 10.0 },
            "style": { "fontSize": 2.0 },
            "zIndex": 1
        }],
        "zoomRanges": [{
            "id": "zoom_1",
            "startMs": 1000,
            "endMs": 4000,
            "clipId": "clip_1",
            "sourceStartSec": 1.0,
            "sourceEndSec": 4.0,
            "depth": 3,
            "focus": { "cx": 0.5, "cy": 0.5 },
            "focusMode": "auto",
            "rotationPreset": "iso"
        }],
        "shaderEffects": [{
            "id": "fx_1",
            "name": "Click Ripple",
            "contract": 1,
            "code": "fn effect(uv: vec2<f32>) -> vec4<f32> { return frame(uv); }",
            "params": [{ "type": "number", "name": "strength", "label": "Strength", "default": 1.0, "min": 0.0, "max": 2.0 }],
            "cost": { "tier": "light", "frameReads": 1.0 }
        }],
        "shaderEffectRanges": [{
            "id": "fxr_1",
            "startMs": 500,
            "endMs": 2500,
            "clipId": "clip_1",
            "sourceStartSec": 0.5,
            "sourceEndSec": 2.5,
            "effectId": "fx_1",
            "values": { "strength": 1.5 },
            "animate": {
                "strength": [{ "atSec": 0.0, "value": 0.0, "ease": [0.0, 0.0, 0.58, 1.0] }]
            },
            "target": "image"
        }],
        "audioTracks": [{
            "id": "aud_1",
            "startMs": 0,
            "endMs": 10000,
            "clipId": "clip_1",
            "sourceStartSec": 0.0,
            "sourceEndSec": 10.0,
            "assetId": "asset_bgm",
            "kind": "music",
            "durationSec": 30.0,
            "gainDb": -18.0,
            "loop": true
        }],
        "layoutRegions": [{
            "id": "layout_1",
            "startMs": 0,
            "endMs": 20000,
            "clipId": "clip_1",
            "sourceStartSec": 0.0,
            "sourceEndSec": 20.0,
            "preset": "picture-in-picture"
        }],
        "legacyEditor": {
            "wallpaper": "#0a0d12",
            "aspectRatio": "16:9",
            "padding": 40
        }
    });

    let doc: AxcutDocument = parse_document_file(&raw.to_string()).expect("parse v9 doc");
    assert_eq!(doc.timeline.trim_ranges.len(), 1); // `skipRanges` alias preserved
    assert_eq!(doc.annotations[0].style.font_size, 8.0); // clamped [8, 200]
    assert_eq!(doc.zoom_ranges[0].rotation_preset, Some(Rotation3DPreset::Left)); // `iso` -> `left`
    assert!(doc.audio_tracks[0].loop_enabled);

    let roundtrip_json = serde_json::to_string(&doc).expect("serialize");
    let reparsed = ensure_document(&roundtrip_json).expect("reparse");
    assert_eq!(doc, reparsed);
}

#[test]
fn validation_rejects_bad_version_and_invalid_invariants() {
    let mut doc = create_empty_document("p", "t", "2026-01-01T00:00:00.000Z");
    doc.schema_version = 2;
    let raw = serde_json::to_string(&doc).unwrap();
    assert!(ensure_document(&raw).is_err());

    let mut bad_clip = create_empty_document("p", "t", "2026-01-01T00:00:00.000Z");
    bad_clip.timeline.clips.push(make_clip("c1", "a1", 5.0, 2.0, 0.0, 3.0));
    assert!(validate_document(&bad_clip).is_err());
}

// ---------------------------------------------------------------------------
// 3. Forward-only migrations v3 -> v9 and legacy v2 -> v9
// ---------------------------------------------------------------------------

#[test]
fn forward_migration_chain_upgrades_v3_through_v9() {
    let v3 = json!({
        "schemaVersion": 3,
        "project": {
            "id": "proj_v3",
            "title": "Legacy v3",
            "createdAt": "2026-06-01T00:00:00.000Z",
            "updatedAt": "2026-06-01T00:00:00.000Z",
            "primaryAssetId": "a1"
        },
        "cameraTrack": { "sourcePath": "/tmp/cam.mp4", "startMs": 0, "offsetMs": 0, "visible": true },
        "assets": [{
            "id": "a1",
            "label": "Screen",
            "originalPath": "/tmp/screen.mp4",
            "video": { "codec": "h264", "width": 1920, "height": 1080, "fps": 60 }
        }],
        "timeline": {
            "clips": [
                { "id": "c1", "assetId": "a1", "sourceStartSec": 0.0, "sourceEndSec": 5.0, "timelineStartSec": 0.0, "timelineEndSec": 5.0, "origin": "system" },
                { "id": "c2", "assetId": "a1", "sourceStartSec": 10.0, "sourceEndSec": 15.0, "timelineStartSec": 5.0, "timelineEndSec": 10.0, "origin": "system" }
            ],
            "trimRanges": [
                { "id": "tr_1", "assetId": "a1", "startSec": 2.0, "endSec": 12.0, "origin": "user" }
            ]
        },
        "zoomRanges": [{
            "id": "z1",
            "startMs": 3000,
            "endMs": 7000,
            "depth": 3,
            "focus": { "cx": 0.5, "cy": 0.5 },
            "groupId": "dead_group",
            "clickImpact": true
        }],
        "legacyEditor": {
            "aspectRatio": "native",
            "webcamLayoutPreset": "picture-in-picture",
            "cameraFullscreenRegions": [
                { "id": "cam_1", "startMs": 1000, "endMs": 3000 }
            ]
        }
    });

    let doc = parse_document_file(&v3.to_string()).expect("migrate v3 -> v9");
    assert_eq!(doc.schema_version, 9);
    // v3 -> v4: cameraTrack moved onto asset a1.
    assert!(doc.assets[0].camera_track.is_some());
    // v4 -> v5: zoom straddling c1/c2 ventilated into 2 clip-anchored fragments.
    assert_eq!(doc.zoom_ranges.len(), 2);
    assert_eq!(doc.zoom_ranges[0].clip_id.as_deref(), Some("c1"));
    assert_eq!(doc.zoom_ranges[0].source_start_sec, Some(3.0));
    assert_eq!(doc.zoom_ranges[0].source_end_sec, Some(5.0));
    assert_eq!(doc.zoom_ranges[1].clip_id.as_deref(), Some("c2"));
    assert_eq!(doc.zoom_ranges[1].source_start_sec, Some(10.0));
    assert_eq!(doc.zoom_ranges[1].source_end_sec, Some(12.0));
    // v5 -> v6: "native" aspectRatio resolved to "16:9".
    assert_eq!(
        doc.legacy_editor
            .as_ref()
            .and_then(|l| l.get("aspectRatio"))
            .and_then(Value::as_str),
        Some("16:9")
    );
    // v6 -> v7: un-anchored trim spanning both c1 and c2 ventilated into 2 clip-anchored trims.
    assert_eq!(doc.timeline.trim_ranges.len(), 2);
    assert_eq!(doc.timeline.trim_ranges[0].clip_id.as_deref(), Some("c1"));
    assert_eq!(doc.timeline.trim_ranges[0].start_sec, 2.0);
    assert_eq!(doc.timeline.trim_ranges[0].end_sec, 5.0);
    assert_eq!(doc.timeline.trim_ranges[1].clip_id.as_deref(), Some("c2"));
    assert_eq!(doc.timeline.trim_ranges[1].start_sec, 10.0);
    assert_eq!(doc.timeline.trim_ranges[1].end_sec, 12.0);
    // liftZoomClickImpact
    assert_eq!(
        doc.legacy_editor
            .as_ref()
            .and_then(|l| l.get("cursorClickImpact"))
            .and_then(Value::as_bool),
        Some(true)
    );
    // v8 -> v9: cameraFullscreenRegions materialized into layoutRegions & removed from legacyEditor.
    assert!(doc
        .legacy_editor
        .as_ref()
        .and_then(|l| l.get("cameraFullscreenRegions"))
        .is_none());
    let layouts = doc.layout_regions.as_ref().expect("materialized layoutRegions");
    assert!(layouts.iter().any(|l| l.preset == LayoutPreset::CameraOnly));
    assert!(layouts.iter().any(|l| l.preset == LayoutPreset::PictureInPicture));
}

#[test]
fn legacy_v2_project_migrates_to_v9() {
    let v2 = json!({
        "version": 2,
        "media": {
            "screenVideoPath": "/tmp/demo.mp4",
            "webcamVideoPath": "/tmp/cam.mp4",
            "webcamOffsetMs": 120.4
        },
        "editor": {
            "wallpaper": "#14181f",
            "trimRegions": [{ "id": "t1", "startMs": 1000, "endMs": 2500 }],
            "zoomRegions": [{ "id": "z1", "startMs": 3000, "endMs": 5000, "depth": 3, "focus": { "cx": 0.5, "cy": 0.5 } }]
        }
    });
    let doc = migrate_v2_project_to_axcut_document(
        &v2.to_string(),
        "proj_v2",
        "V2 Import",
        "2026-01-01T00:00:00.000Z",
    )
    .expect("migrate v2");
    assert_eq!(doc.schema_version, 9);
    assert_eq!(doc.assets.len(), 1);
    assert_eq!(doc.assets[0].camera_track.as_ref().unwrap().offset_ms, 120);
    assert_eq!(doc.timeline.clips.len(), 1);
    assert_eq!(doc.timeline.trim_ranges.len(), 1);
    assert_eq!(doc.timeline.trim_ranges[0].clip_id.as_deref(), Some("clip_1"));
    assert_eq!(doc.zoom_ranges.len(), 1);
}

// ---------------------------------------------------------------------------
// 4. 1:1 timelineMap invariant parity tests (matching timelineMap.test.ts)
// ---------------------------------------------------------------------------

#[test]
fn project_regions_to_source_matches_timelinemap_invariants() {
    let c = make_clip("c1", "a", 0.0, 10.0, 0.0, 10.0);
    let segments =
        resolve_playback_segments(std::slice::from_ref(&c), &[make_trim("a", None, 2.0, 4.0)]);
    assert_eq!(segments.len(), 2);

    // Core invariant: RAW [6, 8] stays source [6, 8] on segment 1 despite [2, 4] trim before it.
    let unanchored = json!({ "id": "r", "startMs": 6000.0, "endMs": 8000.0 });
    let mut seq = 0usize;
    let out =
        project_regions_to_source(&[unanchored], &segments, std::slice::from_ref(&c), &mut || {
            seq += 1;
            format!("r_{seq}")
        });
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].start_ms, 6000.0);
    assert_eq!(out[0].end_ms, 8000.0);
    assert_eq!(out[0].clip_index, Some(1));
    assert!(!out[0].under_trim);

    // Split across two clips.
    let c1 = make_clip("c1", "a", 100.0, 105.0, 0.0, 5.0);
    let c2 = make_clip("c2", "a", 200.0, 205.0, 5.0, 10.0);
    let straddle = json!({ "id": "r", "startMs": 3000.0, "endMs": 7000.0 });
    let mut seq = 1usize;
    let out2 = project_regions_to_source(
        &[straddle],
        &[c1.clone(), c2.clone()],
        &[c1, c2],
        &mut || {
            seq += 1;
            format!("r{seq}")
        },
    );
    assert_eq!(out2.len(), 2);
    assert_eq!((out2[0].start_ms, out2[0].end_ms, out2[0].clip_index, out2[0].continues_after), (103000.0, 105000.0, Some(0), true));
    assert_eq!((out2[1].start_ms, out2[1].end_ms, out2[1].clip_index, out2[1].continues_before), (200000.0, 202000.0, Some(1), true));

    // Fully trimmed region stays addressed to c1 (underTrim), never leaks onto c2.
    let ca = make_clip("c1", "a", 0.0, 10.0, 0.0, 10.0);
    let cb = make_clip("c2", "b", 0.0, 10.0, 10.0, 20.0);
    let segs_ab = resolve_playback_segments(&[ca.clone(), cb.clone()], &[make_trim("a", None, 2.0, 8.0)]);
    let under_cut = json!({
        "id": "r",
        "startMs": 3000.0,
        "endMs": 5000.0,
        "clipId": "c1",
        "sourceStartSec": 3.0,
        "sourceEndSec": 5.0
    });
    let out_cut = project_regions_to_source(&[under_cut], &segs_ab, &[ca.clone(), cb.clone()], &mut || "x".to_owned());
    assert_eq!(out_cut.len(), 1);
    assert_eq!(out_cut[0].clip_index, Some(0));
    assert!(out_cut[0].under_trim);

    // Playhead over that same cut addresses the SAME segment index.
    let pos = resolve_native_position(4.0, &segs_ab, &[ca.clone(), cb.clone()]).expect("native pos");
    assert_eq!(Some(pos.clip_index), out_cut[0].clip_index);
    assert!((pos.source_time_sec - 4.0).abs() < 1e-9);

    // Anchor wins over stale startMs/endMs.
    let stale = json!({
        "id": "r",
        "startMs": 0.0,
        "endMs": 1000.0,
        "clipId": "c1",
        "sourceStartSec": 6.0,
        "sourceEndSec": 8.0
    });
    let out_stale = project_regions_to_source(
        &[stale],
        std::slice::from_ref(&c),
        std::slice::from_ref(&c),
        &mut || "x".to_owned(),
    );
    assert_eq!((out_stale[0].start_ms, out_stale[0].end_ms, out_stale[0].clip_index), (6000.0, 8000.0, Some(0)));
}

#[test]
fn universal_merge_repel_and_region_id_resolution_match_ts() {
    // Identity ignores position and provenance (groupId, reason, origin).
    let a = serde_json::from_value(json!({
        "id": "z1", "startMs": 0, "endMs": 1000, "clipId": "c1",
        "depth": 3, "reason": "a", "groupId": "g1"
    })).unwrap();
    let b = serde_json::from_value(json!({
        "id": "z2", "startMs": 1000, "endMs": 2000, "clipId": "c2",
        "depth": 3, "reason": "b", "groupId": "g2"
    })).unwrap();
    let key_a = match &a { Value::Object(m) => region_identity_key(m), _ => unreachable!() };
    let key_b = match &b { Value::Object(m) => region_identity_key(m), _ => unreachable!() };
    assert_eq!(key_a, key_b);

    let merged = coalesce_by_identity(
        &[
            IdentifiedSpan { id: "z1".into(), start: 0.0, end: 1.0, identity: key_a.clone() },
            IdentifiedSpan { id: "z2".into(), start: 1.0, end: 2.0, identity: key_b },
        ],
        DEFAULT_COALESCE_EPSILON_SEC,
    );
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].ids, vec!["z1", "z2"]);

    // Repel: moving [1, 3] right into wall [5, 7] stops flush at [3, 5], keeping length 2.
    let clamped = clamp_span_against_neighbours(
        SpanBounds { start: 4.5, end: 6.5 },
        &[SpanBounds { start: 5.0, end: 7.0 }],
        SpanBounds { start: 1.0, end: 3.0 },
    );
    assert!((clamped.start - 3.0).abs() < 1e-9);
    assert!((clamped.end - 5.0).abs() < 1e-9);

    // Property edit splits touching same-clip look-alikes while keeping cross-clip fragments together.
    let r1_c1 = json!({ "id": "f1", "clipId": "c1", "startMs": 0, "endMs": 1000, "depth": 3 });
    let r1_c2 = json!({ "id": "f2", "clipId": "c2", "startMs": 1000, "endMs": 2000, "depth": 3 });
    let r2_c2 = json!({ "id": "other", "clipId": "c2", "startMs": 2000, "endMs": 3000, "depth": 3 });
    let regions = vec![r1_c1, r1_c2, r2_c2];
    let pills = coalesce_regions_for_ruler(&regions, DEFAULT_COALESCE_EPSILON_SEC, RegionPillOptions::default());
    assert_eq!(pills.len(), 1);
    assert_eq!(resolve_region_ids(&regions, "f1", DEFAULT_COALESCE_EPSILON_SEC, RegionPillOptions::default()), vec!["f1", "f2"]);
    assert_eq!(resolve_region_ids(&regions, "other", DEFAULT_COALESCE_EPSILON_SEC, RegionPillOptions::default()), vec!["other"]);

    // Coalesced trim groups merge touching trims across clips.
    let c1 = make_clip("c1", "a", 0.0, 5.0, 0.0, 5.0);
    let c2 = make_clip("c2", "a", 10.0, 15.0, 5.0, 10.0);
    let t1 = make_trim("a", Some("c1"), 3.0, 5.0);
    let t2 = make_trim("a", Some("c2"), 10.0, 12.0);
    let groups = coalesced_trim_groups(&[t1, t2], &[c1, c2], DEFAULT_COALESCE_EPSILON_SEC);
    assert_eq!(groups.len(), 1);
    assert!((groups[0].start - 3.0).abs() < 1e-9);
    assert!((groups[0].end - 7.0).abs() < 1e-9);
}

// ---------------------------------------------------------------------------
// 5. Scene builder + Pure C-ABI FFI round-trip
// ---------------------------------------------------------------------------

#[test]
fn scene_builder_and_c_abi_roundtrip() {
    let mut doc = create_empty_document("proj_c", "C ABI", "2026-10-01T00:00:00.000Z");
    let raw = json!({
        "schemaVersion": 9,
        "project": doc.project,
        "assets": [{
            "id": "a1",
            "kind": "video",
            "label": "Screen",
            "originalPath": "/tmp/screen.mp4",
            "durationSec": 10.0
        }],
        "timeline": {
            "clips": [{
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 10.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 10.0,
                "origin": "user"
            }],
            "trimRanges": [{
                "id": "tr1",
                "assetId": "a1",
                "clipId": "c1",
                "startSec": 2.0,
                "endSec": 4.0,
                "origin": "user"
            }]
        },
        "zoomRanges": [{
            "id": "z1",
            "startMs": 6000,
            "endMs": 8000,
            "clipId": "c1",
            "sourceStartSec": 6.0,
            "sourceEndSec": 8.0,
            "depth": 3,
            "focus": { "cx": 0.5, "cy": 0.5 }
        }],
        "legacyEditor": { "wallpaper": "#1e1e2e" }
    });
    doc = parse_document_file(&raw.to_string()).unwrap();

    let scene = build_scene_description(
        &doc,
        SceneOutput {
            width: 1920,
            height: 1080,
            fps: Some(60.0),
        },
    );
    assert_eq!(scene.clips.len(), 2);
    assert_eq!(scene.zoom_regions.len(), 1);
    assert_eq!(scene.zoom_regions[0].clip_index, Some(1));
    assert!((scene.zoom_regions[0].scale - 1.8).abs() < 1e-5);

    // Exercise C-ABI entrypoints end-to-end.
    unsafe {
        let ver = CStr::from_ptr(os_core_version()).to_str().unwrap();
        assert_eq!(ver, "0.3.0-phase4");

        let engine = os_engine_create();
        assert!(!engine.is_null());

        let json_bytes = raw.to_string();
        let mut handle = ptr::null_mut();
        let st = os_document_parse(
            json_bytes.as_ptr() as *const std::ffi::c_char,
            json_bytes.len(),
            &mut handle,
        );
        assert_eq!(st.code, OsStatusCode::Ok);
        os_str_free(st.message);
        assert!(!handle.is_null());

        let mut out_doc_json = OsOwnedStr::empty();
        let st_doc = os_document_to_json(handle, &mut out_doc_json);
        assert_eq!(st_doc.code, OsStatusCode::Ok);
        let doc_str = std::str::from_utf8(std::slice::from_raw_parts(
            out_doc_json.ptr as *const u8,
            out_doc_json.len,
        ))
        .unwrap();
        assert!(ensure_document(doc_str).is_ok());
        os_str_free(out_doc_json);
        os_str_free(st_doc.message);

        let mut out_scene_json = OsOwnedStr::empty();
        let st_sc = os_document_build_scene_json(handle, 1920, 1080, 60.0, &mut out_scene_json);
        assert_eq!(st_sc.code, OsStatusCode::Ok);
        let scene_str = std::str::from_utf8(std::slice::from_raw_parts(
            out_scene_json.ptr as *const u8,
            out_scene_json.len,
        ))
        .unwrap();
        let parsed_scene: SceneDescription = serde_json::from_str(scene_str).unwrap();
        assert_eq!(parsed_scene.clips.len(), 2);
        os_str_free(out_scene_json);
        os_str_free(st_sc.message);

        let mut clip_idx: i32 = -1;
        let mut src_sec: f64 = -1.0;
        let st_pos = os_document_resolve_native_position(handle, 7.0, &mut clip_idx, &mut src_sec);
        assert_eq!(st_pos.code, OsStatusCode::Ok);
        assert_eq!(clip_idx, 1);
        assert!((src_sec - 7.0).abs() < 1e-9);
        os_str_free(st_pos.message);

        let mut audio_json = OsOwnedStr::empty();
        let st_audio = os_audio_resolve_mix_json(handle, 1.0, false, &mut audio_json);
        assert_eq!(st_audio.code, OsStatusCode::Ok);
        os_str_free(audio_json);
        os_str_free(st_audio.message);

        let mut vp_rect = OsViewportRect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            scale: 0.0,
        };
        let st_vp = os_surface_compute_viewport(1280.0, 720.0, 1920.0, 1080.0, 0.0, &mut vp_rect);
        assert_eq!(st_vp.code, OsStatusCode::Ok);
        assert!((vp_rect.width - 1280.0).abs() < 1e-3);
        os_str_free(st_vp.message);

        let mut dummy_layer: u8 = 7;
        let surf_desc = OsGpuSurfaceDesc {
            backend: OsGpuBackend::Metal,
            width: 1920,
            height: 1080,
            scale_factor: 2.0,
            native_handle: (&mut dummy_layer as *mut u8) as *mut std::ffi::c_void,
            device_handle: ptr::null_mut(),
        };
        let st_surf = os_surface_validate_zero_copy(&surf_desc);
        assert_eq!(st_surf.code, OsStatusCode::Ok);
        os_str_free(st_surf.message);

        let mut providers_json = OsOwnedStr::empty();
        let st_prov = os_ai_providers_json(&mut providers_json);
        assert_eq!(st_prov.code, OsStatusCode::Ok);
        os_str_free(providers_json);
        os_str_free(st_prov.message);

        let empty_dir = std::env::temp_dir().join("openscreen_ffi_empty_mig");
        let empty_dir_str = empty_dir.to_string_lossy().into_owned();
        let mut mig_json = OsOwnedStr::empty();
        let st_mig = os_migrate_safestorage_json(
            empty_dir_str.as_ptr() as *const std::ffi::c_char,
            empty_dir_str.len(),
            ptr::null(),
            0,
            true,
            &mut mig_json,
        );
        assert_eq!(st_mig.code, OsStatusCode::Ok);
        os_str_free(mig_json);
        os_str_free(st_mig.message);

        os_document_destroy(handle);

        let mut stt_manifest = OsOwnedStr::empty();
        let st_stt = os_stt_model_manifest_json(&mut stt_manifest);
        assert_eq!(st_stt.code, OsStatusCode::Ok);
        let stt_str = std::str::from_utf8(std::slice::from_raw_parts(
            stt_manifest.ptr as *const u8,
            stt_manifest.len,
        ))
        .unwrap();
        assert!(stt_str.contains("ggml-small-q8_0.bin"));
        os_str_free(stt_manifest);
        os_str_free(st_stt.message);

        let ffi_dir = std::env::temp_dir().join("openscreen_ffi_store_smoke");
        let _ = std::fs::remove_dir_all(&ffi_dir);
        let ffi_dir_str = ffi_dir.to_string_lossy().into_owned();
        let mut store_handle = ptr::null_mut();
        let st_open = os_store_open(
            ffi_dir_str.as_ptr() as *const std::ffi::c_char,
            ffi_dir_str.len(),
            &mut store_handle,
        );
        assert_eq!(st_open.code, OsStatusCode::Ok);
        os_str_free(st_open.message);

        let title = "FFI Smoke";
        let mut doc_handle = ptr::null_mut();
        let st_create = os_store_create_project(
            store_handle,
            title.as_ptr() as *const std::ffi::c_char,
            title.len(),
            &mut doc_handle,
        );
        assert_eq!(st_create.code, OsStatusCode::Ok);
        os_str_free(st_create.message);

        let mut list_json = OsOwnedStr::empty();
        let st_list = os_store_list_projects_json(store_handle, &mut list_json);
        assert_eq!(st_list.code, OsStatusCode::Ok);
        let list_str = std::str::from_utf8(std::slice::from_raw_parts(
            list_json.ptr as *const u8,
            list_json.len,
        ))
        .unwrap();
        assert!(list_str.contains("FFI Smoke"));
        os_str_free(list_json);
        os_str_free(st_list.message);

        os_document_destroy(doc_handle);
        os_store_destroy(store_handle);
        let _ = std::fs::remove_dir_all(&ffi_dir);

        // Exercise C-ABI commands + Undo/Redo + ExportPlan
        let mut cmd_doc = ptr::null_mut();
        let st_p = os_document_parse(
            json_bytes.as_ptr() as *const std::ffi::c_char,
            json_bytes.len(),
            &mut cmd_doc,
        );
        assert_eq!(st_p.code, OsStatusCode::Ok);
        os_str_free(st_p.message);

        let hist = os_history_create();
        let zoom_cmd = r#"{"type":"addZoomRegion","startMs":1000,"endMs":3000,"depth":3}"#;
        let mut cmd_out = OsOwnedStr::empty();
        let st_cmd = os_command_apply_json(
            cmd_doc,
            hist,
            zoom_cmd.as_ptr() as *const std::ffi::c_char,
            zoom_cmd.len(),
            &mut cmd_out,
        );
        assert_eq!(st_cmd.code, OsStatusCode::Ok);
        os_str_free(cmd_out);
        os_str_free(st_cmd.message);

        let mut undo_lbl = OsOwnedStr::empty();
        let st_undo = os_undo(cmd_doc, hist, &mut undo_lbl);
        assert_eq!(st_undo.code, OsStatusCode::Ok);
        os_str_free(undo_lbl);
        os_str_free(st_undo.message);

        let mut redo_lbl = OsOwnedStr::empty();
        let st_redo = os_redo(cmd_doc, hist, &mut redo_lbl);
        assert_eq!(st_redo.code, OsStatusCode::Ok);
        os_str_free(redo_lbl);
        os_str_free(st_redo.message);

        let exp_cfg = r#"{"width":1280,"height":720,"fps":60,"format":"mp4","quality":"balanced","outputPath":"out.mp4"}"#;
        let mut exp_json = OsOwnedStr::empty();
        let st_exp = os_export_plan_json(
            cmd_doc,
            exp_cfg.as_ptr() as *const std::ffi::c_char,
            exp_cfg.len(),
            &mut exp_json,
        );
        assert_eq!(st_exp.code, OsStatusCode::Ok);
        os_str_free(exp_json);
        os_str_free(st_exp.message);

        os_history_destroy(hist);
        os_document_destroy(cmd_doc);

        os_engine_destroy(engine);
    }
}

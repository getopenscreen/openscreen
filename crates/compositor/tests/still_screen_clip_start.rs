//! A cut that ends inside a still stretch of a screen recording exports the image that was on
//! screen, instead of failing with "the screen video has no readable frame at the clip's start".
//!
//! ScreenCaptureKit writes no frame at all while the screen does not change, so a macOS
//! recording of a still screen has holes of seconds or minutes between two frames. Playback holds
//! the last frame across them; the export's clip-start seek used to look back only half a second,
//! so any cut that ended more than half a second after the last screen update failed.
//!
//! Runs on every platform with a device (lavapipe is enough on Linux), but needs the fixture:
//! red frames until 1.983 s, nothing, then white frames from 8 s to 10 s.
//!
//! ```sh
//! ffmpeg -f lavfi -i "color=c=red:size=640x360:rate=60:duration=5" \
//!   -f lavfi -i "color=c=white:size=640x360:rate=60:duration=5" \
//!   -filter_complex "[0][1]concat=n=2:v=1,select='lt(t,2)+gte(t,8)'" \
//!   -fps_mode vfr -c:v libx264 -g 60 -pix_fmt yuv420p still_gap.mp4
//! OPENSCREEN_STILL_GAP_SOURCE=/path/still_gap.mp4 \
//!   cargo test -p openscreen-compositor --test still_screen_clip_start
//! ```
//!
//! An equivalent H.264 encoder (libopenh264) is fine. The fixtures must keep their timestamps.
//!
//! The second test needs updates at 0 s (red), 1 s (green) and 8 s (white):
//!
//! ```sh
//! ffmpeg -f lavfi -i "color=c=red:size=640x360:rate=60:duration=1" \
//!   -f lavfi -i "color=c=green:size=640x360:rate=60:duration=7" \
//!   -f lavfi -i "color=c=white:size=640x360:rate=60:duration=2" \
//!   -filter_complex "[0][1][2]concat=n=3:v=1,select='eq(n,0)+eq(n,60)+gte(t,8)'" \
//!   -fps_mode vfr -c:v libx264 -g 600 -pix_fmt yuv420p three_updates.mp4
//! OPENSCREEN_THREE_UPDATES_SOURCE=/path/three_updates.mp4 \
//!   cargo test -p openscreen-compositor --test still_screen_clip_start
//! ```
//!
//! The third test needs both files: `three_updates.mp4` as the screen, and `still_gap.mp4` as a
//! camera that stops delivering frames for six seconds and then resumes.
//!
//! For the truncated-camera test, set `OPENSCREEN_TRUNCATED_CAMERA_SOURCE` to a camera whose
//! video ends before 4.5 s. Keeping an audio track past 5 s exercises decoder EOF after the
//! container duration check. A short video-only container exercises the duration check instead.

use openscreen_compositor::compositor::Compositor;
use openscreen_compositor::config::Cfg;
use openscreen_compositor::d3d::Gpu;
use openscreen_compositor::pipeline::{self, ClipSource, ExportCodec, ExportParams};
use openscreen_compositor::timeline_walk::render_frames;

const FPS: i32 = 30;

fn clip(source: &str, start: f64, end: f64) -> ClipSource {
    ClipSource {
        screen: source.to_string(),
        webcam: String::new(),
        source_start_sec: start,
        source_end_sec: end,
        webcam_offset_sec: 0.0,
        has_audio: false,
    }
}

#[test]
fn a_cut_inside_a_still_stretch_holds_the_last_screen_update() {
    let Some(source) = std::env::var_os("OPENSCREEN_STILL_GAP_SOURCE") else {
        eprintln!("skipped: set OPENSCREEN_STILL_GAP_SOURCE");
        return;
    };
    let source = source.to_string_lossy().replace('\\', "/");
    let gpu = Gpu::create_auto(false).expect("device");
    let comp = Compositor::new_sized(&gpu, 640, 360).expect("compositor");
    // A first clip, then a cut from 1 s to 5 s: clip 2 starts three seconds after the last red
    // frame (1.983 s) and three seconds before the first white one (8 s).
    let clips = [clip(&source, 0.0, 1.0), clip(&source, 5.0, 9.0)];
    let start = FPS as u64;
    let frames = unsafe {
        render_frames(&clips, &gpu, &comp, &Cfg::c8(), FPS, &[start, start + 89, start + 90])
    }
    .expect("a clip starting in a still stretch must export");
    assert_eq!(frames.len(), 3);
    let center = |i: usize| {
        let f = &frames[i];
        let at = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
        [f.rgba[at], f.rgba[at + 1], f.rgba[at + 2]]
    };
    for i in [0, 1] {
        let [r, g, b] = center(i);
        assert!(r > 200 && g < 60 && b < 60, "frame {i} holds the red update: {:?}", center(i));
    }
    // 8 s is due on the 90th frame of the clip, not earlier.
    let [r, g, b] = center(2);
    assert!(r > 200 && g > 200 && b > 200, "frame 2 adopts the white update: {:?}", center(2));

    // The export walks every frame, without the skips frame inspection takes.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let out = std::env::temp_dir().join(format!("openscreen-still-gap-{}-{nonce}.mp4", std::process::id()));
    let params = ExportParams {
        width: 640,
        height: 360,
        fps: Some(FPS as u32),
        codec: ExportCodec::H264,
        bit_rate: None,
    };
    let result = pipeline::run_composited_multi(
        &clips,
        &out.to_string_lossy(),
        &gpu,
        &comp,
        &Cfg::c8(),
        &params,
        &mut |_| {},
    );
    let _ = std::fs::remove_file(&out);
    let stats = result.expect("export a clip starting in a still stretch");
    assert_eq!(stats.frames, (1 + 4) * FPS as u64);
}

/// Frame inspection that skips more than the catch-up window past a due update must still show
/// it: at 2.1 s the 1 s update is due even though the next one is at 8 s. Looking at that update
/// before seeking used to drop it, because the seek cleared the lookahead and then reused the
/// current frame.
#[test]
fn frame_inspection_keeps_a_due_update_before_a_still_stretch() {
    let Some(source) = std::env::var_os("OPENSCREEN_THREE_UPDATES_SOURCE") else {
        eprintln!("skipped: set OPENSCREEN_THREE_UPDATES_SOURCE");
        return;
    };
    let source = source.to_string_lossy().replace('\\', "/");
    let gpu = Gpu::create_auto(false).expect("device");
    let comp = Compositor::new_sized(&gpu, 640, 360).expect("compositor");
    let clips = [clip(&source, 0.0, 9.0)];
    let frames = unsafe { render_frames(&clips, &gpu, &comp, &Cfg::c8(), FPS, &[63]) }
        .expect("inspect a frame after a skip");
    assert_eq!(frames.len(), 1);
    let f = &frames[0];
    let at = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
    let (r, g, b) = (f.rgba[at], f.rgba[at + 1], f.rgba[at + 2]);
    assert!(g > 80 && r < 60 && b < 60, "frame 63 shows the green update: {:?}", (r, g, b));
}

/// A camera drops frames for seconds under load and then resumes. A cut inside such a hole must
/// export the last camera frame before it, as a clip that starts before the hole already does,
/// instead of failing with "the camera video has no readable frame at the clip's start".
#[test]
fn a_cut_inside_a_camera_hole_holds_the_last_camera_frame() {
    let (Some(camera), Some(screen)) = (
        std::env::var_os("OPENSCREEN_STILL_GAP_SOURCE"),
        std::env::var_os("OPENSCREEN_THREE_UPDATES_SOURCE"),
    ) else {
        eprintln!("skipped: set OPENSCREEN_STILL_GAP_SOURCE and OPENSCREEN_THREE_UPDATES_SOURCE");
        return;
    };
    let camera = camera.to_string_lossy().replace('\\', "/");
    let screen = screen.to_string_lossy().replace('\\', "/");
    let gpu = Gpu::create_auto(false).expect("device");
    let comp = Compositor::new_sized(&gpu, 640, 360).expect("compositor");
    let with_camera = |start: f64, end: f64| ClipSource {
        webcam: camera.clone(),
        ..clip(&screen, start, end)
    };
    // Clip 2 starts at 5 s: the screen holds green (1 s), the camera holds red (its last frame
    // is at 1.983 s, the next one at 8 s). Both are white from 8 s.
    let clips = [with_camera(0.0, 1.0), with_camera(5.0, 9.0)];
    let start = FPS as u64;
    let frames = unsafe {
        render_frames(&clips, &gpu, &comp, &Cfg::c8(), FPS, &[start, start + 60, start + 90])
    }
    .expect("a clip starting in a camera hole must export");
    assert_eq!(frames.len(), 3);
    // The camera is the only red thing on screen, wherever the layout puts it.
    let red_pixels = |rgba: &[u8]| {
        rgba.chunks_exact(4)
            .filter(|px| px[0] > 200 && px[1] < 60 && px[2] < 60)
            .count()
    };
    for i in [0, 1] {
        let red = red_pixels(&frames[i].rgba);
        assert!(red > 500, "frame {i} holds the red camera frame: {red} px");
    }
    // At 8 s the first resumed frame replaces the held frame.
    assert_eq!(red_pixels(&frames[2].rgba), 0, "frame 2 adopts the white camera frame");

    let near_resume = [with_camera(7.8, 9.0)];
    let frames = unsafe { render_frames(&near_resume, &gpu, &comp, &Cfg::c8(), FPS, &[0]) }
        .expect("a cut near the end of the gap must export");
    assert_eq!(frames.len(), 1);
    assert!(
        red_pixels(&frames[0].rgba) > 500,
        "a cut 200 ms before the camera resumes must hold red"
    );
}

#[test]
fn preview_seek_inside_a_camera_gap_holds_the_preceding_frame() {
    let (Some(camera), Some(screen)) = (
        std::env::var_os("OPENSCREEN_STILL_GAP_SOURCE"),
        std::env::var_os("OPENSCREEN_THREE_UPDATES_SOURCE"),
    ) else {
        eprintln!("skipped: use the still-gap and three-updates fixtures");
        return;
    };
    let camera = camera.to_string_lossy().replace('\\', "/");
    let screen = screen.to_string_lossy().replace('\\', "/");
    let gpu = Gpu::create_auto(false).expect("device");
    let comp = Compositor::new_sized(&gpu, 640, 360).expect("compositor");
    let cfg = Cfg::c8();
    unsafe {
        let mut player = openscreen_compositor::live::Player::open(&screen, &camera, &gpu)
            .expect("preview player");
        assert!(player.webcam_decoder_is_real());
        for (target, expected) in [
            (5.0, 119.0 / 60.0),
            (7.8, 119.0 / 60.0),
            (8.0, 8.0),
            (7.8, 119.0 / 60.0),
            (5.17, 119.0 / 60.0),
        ] {
            assert!(player.present_frame(&comp, &cfg, target).expect("preview seek"));
            let camera = player.webcam_time_sec();
            assert!((camera - expected).abs() < 1e-5, "seek to {target}: camera at {camera}");
            let screen = player.screen_time_sec();
            let expected_screen = if target < 8.0 { 1.0 } else { 8.0 };
            assert!((screen - expected_screen).abs() < 1e-5, "seek to {target}: screen at {screen}");
        }
        // Seeking to the held frame again must preserve the first frame after the gap.
        assert!(player.present_frame(&comp, &cfg, 119.0 / 60.0).expect("seek to held frame"));
        assert!(player.hold_at(&comp, &cfg, 8.0).expect("resume at the first camera update"));
        let camera = player.webcam_time_sec();
        assert!((camera - 8.0).abs() < 1e-5, "resume at 8s: camera at {camera}");
    }
}

#[test]
fn a_cut_after_a_truncated_camera_is_rejected() {
    let (Some(camera), Some(screen)) = (
        std::env::var_os("OPENSCREEN_TRUNCATED_CAMERA_SOURCE"),
        std::env::var_os("OPENSCREEN_STILL_GAP_SOURCE"),
    ) else {
        eprintln!("skipped: use the still-gap fixture and a camera ending before 4.5 s");
        return;
    };
    let camera = camera.to_string_lossy().replace('\\', "/");
    let screen = screen.to_string_lossy().replace('\\', "/");
    let gpu = Gpu::create_auto(false).expect("device");
    let comp = Compositor::new_sized(&gpu, 640, 360).expect("compositor");
    let clips = [ClipSource {
        webcam: camera,
        ..clip(&screen, 5.0, 9.0)
    }];
    let result = unsafe { render_frames(&clips, &gpu, &comp, &Cfg::c8(), FPS, &[0]) };
    let Err(error) = result else {
        panic!("a truncated camera must be rejected");
    };
    let message = error.to_string();
    assert!(
        message.contains("camera video has no readable frame")
            || message.contains("camera video ends before this clip starts"),
        "{error:#}"
    );
}

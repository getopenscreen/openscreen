//! #1651 proof: what base pays at a clip auto-advance in playback (live.rs advance_to_next_scene_clip:
//! set_cursor(raw.smoothed(0.0)), then last_smoothing = -1 makes the next loop re-smooth).
use openscreen_compositor::cursor::CursorTrack;
use std::time::Instant;
#[test]
fn proof_base_cost() {
    let Ok(long) = std::env::var("PROOF_LONG") else { return };
    let raw = CursorTrack::load(&format!("{long}.cursor.json"), 0.0, 24.0 * 3600.0).unwrap();
    let mut cur = Some(raw.smoothed(0.5));
    for i in 0..5 {
        let t = Instant::now();
        cur = Some(raw.smoothed(0.0));
        let a = t.elapsed().as_secs_f64() * 1000.0;
        cur = Some(raw.smoothed(0.5));
        let b = t.elapsed().as_secs_f64() * 1000.0;
        eprintln!("base auto-advance {i}: smoothed(0) {a:.2} ms, + re-smooth = {b:.2} ms");
    }
    drop(cur);
}

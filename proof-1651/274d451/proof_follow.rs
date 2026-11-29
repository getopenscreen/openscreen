//! #1651 proof: auto-focus target (`follow_at`, what the zoom frames on) and drawn cursor (`at`)
//! against the raw pointer, after the cut at source 11.0 s (scene "cut": 1-5 s then 11-18.5 s).
use openscreen_compositor::cursor::CursorTrack;
#[test]
fn proof_follow() {
    let Ok(src) = std::env::var("PROOF_SOURCE") else { return };
    let raw = CursorTrack::load(&format!("{src}.cursor.json"), 0.0, 24.0 * 3600.0).unwrap();
    let head = std::env::var("PROOF_SIDE").as_deref() == Ok("head");
    let track = if head { raw.smoothed_with_breaks(0.5, &[1.0, 11.0]) } else { raw.smoothed(0.5) };
    let px = |a: (f32, f32), b: (f32, f32)| (((a.0 - b.0) * 1920.0).powi(2) + ((a.1 - b.1) * 1080.0).powi(2)).sqrt();
    for f in 0..=90 {
        let t = 11.0 + f as f32 / 30.0;
        let r = raw.at(t).unwrap();
        let (Some(fo), Some(c)) = (track.follow_at(t), track.at(t)) else { continue };
        let rf = raw.follow_at(t).unwrap();
        println!("frame {} follow_off_raw {:.1} cursor_off_raw {:.1} rawfollow_off_raw {:.1}", 120 + f, px(fo, r), px(c, r), px(rf, r));
    }
}


// #1651 proof only (appended to live.rs in the proof worktree, not part of the PR):
// the real SmoothedCursors and Scene::cursor_breaks on a 1-hour track, timed as the render
// thread meets them: prebuild every turn, then smoothed() at each chain crossing.
#[cfg(test)]
mod proof_cache {
    use super::{active_breaks, cursor_breaks, SmoothedCursors};
    use crate::cursor::CursorTrack;
    use crate::scene::Scene;
    use std::time::{Duration, Instant};

    fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1000.0 }

    fn scene(path: &str, wins: &[(f64, f64)]) -> Scene {
        let clips: Vec<String> = wins.iter().map(|(s, e)| format!(r#"{{"screenPath":"{path}","webcamPath":"","sourceStartSec":{s},"sourceEndSec":{e},"webcamOffsetSec":0,"hasAudio":false}}"#)).collect();
        let crop = vec!["null"; wins.len()].join(",");
        Scene::from_json(&format!(r##"{{"clips":[{}],"layout":{{"preset":"no-webcam","webcamSize":1,"webcamShape":"rounded","webcamMirror":false,"webcamPosition":null,"webcamReactiveZoom":false}},"effects":{{"padding":0.1,"blur":false,"shadow":0,"roundnessFrac":0,"motionBlur":0}},"background":{{"kind":"color","color":"#000000"}},"zoomRegions":[],"cursor":{{"show":true,"size":1,"smoothing":0.5,"motionBlur":0,"clickBounce":0,"clipToBounds":false,"theme":"default"}},"cropByClip":[{crop}],"output":{{"width":1920,"height":1080,"fps":30}}}}"##, clips.join(","))).unwrap()
    }

    /// One render-loop turn on clip `i`, as render_thread does it: prebuild, then smoothed()
    /// when the active breaks changed. Returns the ms spent and whether a track was installed.
    fn turn(c: &mut SmoothedCursors, raw: &CursorTrack, s: &Scene, i: usize, last: &mut Vec<f32>, cur: &mut Option<CursorTrack>) -> f64 {
        let t = Instant::now();
        let all = cursor_breaks(Some(s), i);
        if let Some(all) = &all { c.prebuild(raw, "hour", 0.5, &all.sets); }
        let (b, w) = active_breaks(&all);
        if b != *last {
            *cur = Some(c.smoothed(raw, "hour", 0.5, &b, w));
            *last = b;
        } else if let Some(track) = c.upgrade() {
            *cur = Some(track);
        }
        ms(t)
    }

    fn wait_ready(c: &mut SmoothedCursors) { std::thread::sleep(Duration::from_millis(1500)); c.drain(); }

    #[test]
    fn proof_cache_cut_cost() {
        let Ok(long) = std::env::var("PROOF_LONG") else { return };
        let raw = CursorTrack::load(&format!("{long}.cursor.json"), 0.0, 24.0 * 3600.0).unwrap();
        let path = "hour.mp4";
        let mut cur: Option<CursorTrack> = None;
        // Non-overlapping chains (trims and cuts), and overlapping ones (the same footage twice).
        let cases: Vec<(&str, Vec<(f64, f64)>)> = vec![
            ("2 chains (one cut)", (0..2).map(|i| (i as f64 * 600.0, i as f64 * 600.0 + 300.0)).collect()),
            ("4 chains", (0..4).map(|i| (i as f64 * 600.0, i as f64 * 600.0 + 300.0)).collect()),
            ("6 chains", (0..6).map(|i| (i as f64 * 600.0, i as f64 * 600.0 + 300.0)).collect()),
            ("6 chains, 3 overlapping pairs", (0..6).map(|i| ((i / 2) as f64 * 600.0 + (i % 2) as f64 * 100.0, (i / 2) as f64 * 600.0 + (i % 2) as f64 * 100.0 + 300.0)).collect()),
        ];
        for (label, wins) in cases {
            let s = scene(path, &wins);
            let n = wins.len();
            let sets = cursor_breaks(Some(&s), 0).unwrap().sets.len();
            let mut c = SmoothedCursors::default();
            let mut last = vec![f32::NAN];
            // Project load: the first turn on the file (known stall, also on base: ~80-100 ms).
            let load = turn(&mut c, &raw, &s, 0, &mut last, &mut cur);
            // Crossing while the worker may still be building (cut right after load).
            let mut early = Vec::new();
            for i in 1..n { early.push(turn(&mut c, &raw, &s, i, &mut last, &mut cur)); }
            wait_ready(&mut c);
            let mut steady = Vec::new();
            let mut idle = 0.0f64;
            for pass in 0..3 {
                for i in 0..n {
                    let x = turn(&mut c, &raw, &s, i, &mut last, &mut cur);
                    if pass > 0 { steady.push(x); }
                    // a few ordinary turns inside the clip
                    for _ in 0..30 { idle = idle.max(turn(&mut c, &raw, &s, i, &mut last, &mut cur)); }
                }
            }
            let mut scrub = Vec::new();
            for k in 0..40 { scrub.push(turn(&mut c, &raw, &s, k % 2, &mut last, &mut cur)); }
            let f = |v: &[f64]| { let m = v.iter().cloned().fold(0.0, f64::max); let a = v.iter().sum::<f64>() / v.len().max(1) as f64; format!("mean {a:.3} ms, worst {m:.3} ms") };
            eprintln!("{label} ({sets} smoothed track(s)): load {load:.2} ms | crossing before the worker is done: {} | crossing, played: {} | scrub over the first cut x40: {} | ordinary turn worst {idle:.3} ms", f(&early), f(&steady), f(&scrub));
        }
        // Edit that moves the start of the playing chain (known stall, render thread rebuilds).
        let wins: Vec<(f64, f64)> = (0..2).map(|i| (i as f64 * 600.0, i as f64 * 600.0 + 300.0)).collect();
        let s = scene(path, &wins);
        let mut c = SmoothedCursors::default();
        let mut last = vec![f32::NAN];
        turn(&mut c, &raw, &s, 1, &mut last, &mut cur);
        wait_ready(&mut c);
        for k in 1..=5 {
            let moved: Vec<(f64, f64)> = vec![wins[0], (600.0 + k as f64, 900.0)];
            let s2 = scene(path, &moved);
            let x = turn(&mut c, &raw, &s2, 1, &mut last, &mut cur);
            eprintln!("edit moving the playing chain's start by {k} s: {x:.2} ms on the render thread");
            wait_ready(&mut c);
        }
        // Edit elsewhere (the other chain's end): stand-in, no build.
        for k in 1..=3 {
            let moved: Vec<(f64, f64)> = vec![(0.0, 300.0 - k as f64), wins[1]];
            let s2 = scene(path, &moved);
            let x = turn(&mut c, &raw, &s2, 1, &mut last, &mut cur);
            eprintln!("edit trimming the other chain's end by {k} s: {x:.3} ms");
            wait_ready(&mut c);
        }
        // Smoothing change: render thread rebuilds (known, same as base).
        let t = Instant::now();
        let b = active_breaks(&cursor_breaks(Some(&s), 1));
        cur = Some(c.smoothed(&raw, "hour", 0.8, &b.0, b.1));
        eprintln!("smoothing change: {:.2} ms", ms(t));
        // Per-turn overhead of cursor_breaks + prebuild with many clips (nothing changed).
        for n in [1usize, 2, 20, 200] {
            let wins: Vec<(f64, f64)> = (0..n).map(|i| (i as f64 * 15.0, i as f64 * 15.0 + 10.0)).collect();
            let s = scene(path, &wins);
            let mut c = SmoothedCursors::default();
            let mut last = vec![f32::NAN];
            turn(&mut c, &raw, &s, n - 1, &mut last, &mut cur);
            wait_ready(&mut c);
            let iters = 20000;
            let t = Instant::now();
            for _ in 0..iters { turn(&mut c, &raw, &s, n - 1, &mut last, &mut cur); }
            eprintln!("clips={n}: per-turn cursor_breaks + prebuild = {:.2} us", t.elapsed().as_secs_f64() * 1e6 / iters as f64);
        }
        drop(cur);
    }
}

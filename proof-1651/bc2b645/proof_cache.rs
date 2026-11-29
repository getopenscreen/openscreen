
// #1651 proof only (appended to live.rs in the proof worktree, not part of the PR):
// the real SmoothedCursors on a 1-hour track, timed as the render thread meets it at each cut.
#[cfg(test)]
mod proof_cache {
    use super::SmoothedCursors;
    use crate::cursor::CursorTrack;
    use std::time::Instant;

    fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1000.0 }

    #[test]
    fn proof_cache_cut_cost() {
        let Ok(long) = std::env::var("PROOF_LONG") else { return };
        let raw = CursorTrack::load(&format!("{long}.cursor.json"), 0.0, 24.0 * 3600.0).unwrap();
        // The track the compositor holds; replacing it drops the old one, as set_cursor does.
        let mut current: Option<CursorTrack> = None;
        for (label, chains) in [("2 chains (one cut)", 2usize), ("4 chains", 4), ("6 chains", 6)] {
            let mut cache = SmoothedCursors::default();
            let starts: Vec<f32> = (0..chains).map(|i| i as f32 * 600.0).collect();
            for pass in 0..3 {
                let mut times = Vec::new();
                for b in &starts {
                    let t = Instant::now();
                    let track = cache.smoothed(&raw, "hour", 0.5, &[*b]);
                    current = Some(track);
                    times.push(ms(t));
                }
                let s: Vec<String> = times.iter().map(|x| format!("{x:.2}")).collect();
                eprintln!("{label}, playback pass {pass}: per clip-chain entry ms = [{}]", s.join(", "));
            }
            // Scrub back and forth over the first cut 20 times.
            let mut worst = 0.0f64;
            let mut sum = 0.0;
            for i in 0..40 {
                let t = Instant::now();
                current = Some(cache.smoothed(&raw, "hour", 0.5, &[starts[i % 2]]));
                let x = ms(t);
                worst = worst.max(x);
                sum += x;
            }
            eprintln!("{label}, scrub over the first cut x40: mean {:.2} ms, worst {worst:.2} ms", sum / 40.0);
        }
        drop(current);
    }
}

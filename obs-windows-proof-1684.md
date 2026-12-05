# Windows OBS Virtual Camera proof for PR #1684

- Head: `4370852ae39cdc7671da389ca9656590f36d366c`
- Base and merge base: `dcc56c7146358910b16f09a2d71a6f06309acbc0`
- [Head diagnostic build](https://github.com/getopenscreen/openscreen/actions/runs/47289101872)
- [Previous worker report](https://github.com/getopenscreen/openscreen/blob/rusuban/obs-proof-1684-1468/obs-windows-proof-1684.md)

The change disables the DirectShow graph clock for the OBS Virtual Camera CLSID. The previous Windows test on an earlier implementation saw a frozen counter at roughly 30 samples per second on base and a moving counter with the patch. It establishes why sample counts alone cannot prove independent updates.

The registered Windows desktop lease requested a one-hour approval window after the earlier 20-minute request expired. The real-app pass also needs an agreed session with the owner running OBS and OpenScreen because the worker is headless.

## Measurement protocol

1. Use the same changing counter scene and capture settings on both revisions. Record playback before and after a pause. Decode the camera tracks and compare successive counter values and frame timestamps. Report content updates, emitted sample cadence, longest stall, gap percentiles, and dropped samples separately.
2. Open the same fixed reference project on both builds. Decode the exports with the same FFmpeg options and compare every frame hash, dimensions, and presentation timestamps. Use the same project timestamp for the preview and exported frame. Scale the export to the preview dimensions and compare composition, timing, and effects.
3. Run normal and heavy workloads with the same export settings and hardware. Warm up both builds and alternate at least three measured runs per build. Compare median preview paint FPS and export wall time against the 5% threshold. Record frame time, seek-to-paint latency, CPU, per-engine GPU utilization, and dropped frames. The existing `scripts/perf-ab` preview probe and process sampler are starting points for collecting these metrics in a permitted session.

Exact-head real-app measurements remain pending. CodeRabbit skipped after two retries.

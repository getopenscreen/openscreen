# PR #1704 proof status

Reviewed head: `ac237a00e0d124329d76cf4b62b647d3d9cd062a`.

[CI attempt 2](https://github.com/getopenscreen/openscreen/actions/runs/47512413814/attempts/2) passed on this head after the original Test job failed. The CodeRabbit check passed. GitHub lists four unresolved threads:

- [Stale cursor telemetry](https://github.com/getopenscreen/openscreen/pull/1704#discussion_r4736591808). The head compares reread telemetry and invalidates the cache when it changes. The thread remains open.
- [Native capture-to-export proof](https://github.com/getopenscreen/openscreen/pull/1704#discussion_r4736591829).
- [Rapid trim edits](https://github.com/getopenscreen/openscreen/pull/1704#discussion_r4810678307). The two-job cap can leave a newly requested key absent from the pending list, allowing a synchronous smoothing pass.
- [First frame after a clip advance](https://github.com/getopenscreen/openscreen/pull/1704#discussion_r4810678310). While a build is pending, the installed fallback can be selected even when its breaks fail the compatibility predicate.

The current PR has 1,223 changed non-exempt lines across four files. The two follow-up commits alone have 330 changed lines across three files relative to the #1651 head `156c9520`. Both counts exceed the 300-line automatic merge limit. Recount against the live merge base after #1651 lands.

## Outstanding real-app measurements

- Compare preview and MP4 at preview size immediately before and at the cut. For a fixture where both excerpts run beyond the final telemetry sample, compare the earlier clip with a project containing only that clip and compare the later clip's first frame with the raw endpoint. Exercise continuous playback and a direct seek. Repeat the transition while the next smoothing variant is pending.
- Decode and compare the unaffected reference export frames for exact pixel equality.
- Interleave baseline and candidate runs using the same heavy project with overlapping excerpts. Compare preview FPS and export wall time against the 5% limits and record frame-time distribution, seek latency, CPU and GPU load, and dropped frames. Include rapid trims to exercise the pending-work limit.
- Validate against main after #1651 lands and repeat measurements on any replacement #1704 head.

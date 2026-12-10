# OpenScreen #1763 Vivobook X11 performance repeat

Tested head `2aeef29031da336835f14907275f506962ee4c55` against base `85da807c4480f4f24148d54d40e5653cfdad67e8`. The staged comparator `c1f940f13050ca33e3d9c89ef5ff103b18d15fa1` has the same tree as the PR base, `2e52b3e1765ff90b60afcc6027202a45721ae6df`. The head stage declared the exact SHA and its archive passed the supplied SHA-256 check.

Vivobook, Linux x86_64, isolated X11 :191 at 1280×720 with Openbox, Electron 43.4.1 and the same software compositor and launch flags in both arms. Studio loaded the six-second heavy fixture through the app UI using the enrolled X11 screenshot and input tools. The preview backing canvas measured 284×160 in both arms. Samples ran serially in base-then-head order. A localhost renderer probe counted preview canvas paints over five seconds starting shortly after the playhead began moving from near zero. Paint intervals measure presentation cadence. CPU is summed Electron process-tree usage over approximately 4.74 s within each measured playback window, as a percentage of one logical CPU.

| Arm | Sample | Paints | FPS | Median interval (ms) | P95 interval (ms) | CPU (%) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Base | 1 | 101 | 20.20 | 36.5 | 86.0 | — |
| Base | 2 | 97 | 19.40 | 40.4 | 99.0 | 563.70 |
| Base | 3 | 102 | 20.40 | 35.0 | 90.7 | 562.53 |
| Head | 1 | 89 | 17.80 | 48.2 | 120.0 | 559.82 |
| Head | 2 | 95 | 18.99 | 39.3 | 92.9 | 565.36 |
| Head | 3 | 97 | 19.40 | 37.5 | 92.1 | 563.70 |

Mean FPS was 20.00 base and 18.73 head (−6.34%), outside ±5%. The earlier four-sample run averaged +3.4% with one +7.8% pair. The two runs used different sampling windows, and this repeat ran all base samples before all head samples. The measurements do not establish parity or attribute the difference to the change. Mean synchronized CPU was 563.12% base and 562.96% head. CPU for base sample 1 was not captured with the synchronized method.

Pointer-down to first canvas paint at the target, seeking from 6.000 s to 2.998 s, was 149.6 and 154.0 ms on base and 47.3 ms on head. Seeking from 2.998 s back to 0.010 s was 69.2 ms base and 64.5 ms head. These are individual samples. Hardware GPU utilization and native preview-drop counters were unavailable in this software session. Paint counts are not native drop counts.

The [existing X11 FUSE proof](https://github.com/getopenscreen/openscreen/blob/qa/1763-vivobook-20261210/proofs/1763-2aeef-vivo/report.md) remains applicable. Fresh HUD, Studio Record and same-process HUD repeat yielded one clip each and matched their 6.000 s, 1.600 s and 4.133 s source durations. The prior 1.0 s preview/export screen comparison and heavyweight 3.0 s composition comparison remain in that proof. Its two unaffected heavy export pairs were byte-identical with about +1% mean export wall time on head. Official package capture logs showed zero native drops for two HUD takes. This repeat measured playback and seeks with the matched staged bundles.

Wayland was deferred to the separate picker run. The prior run worker-20261210090448-6b82 verified both AppImage hashes and real Slurp invocation, then received SelectSources: Cancelled in both arms, producing no recording, project or export. Prior report: Q:/RusubanQA/proofs/openscreen-v2.5.0-rc.1-vivo-linux/wayland/worker-20261210090448-6b82/report.md.

Overall evidence remains pending for FPS parity, Wayland, hardware GPU and devices, native preview-drop counters, macOS and Windows. No application code changed.

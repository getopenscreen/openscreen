# OpenScreen #1763 Vivobook X11 follow-up

Live draft head was `2aeef29031da336835f14907275f506962ee4c55` and live main base was `85da807c4480f4f24148d54d40e5653cfdad67e8`. #1766 was open at `21379e2f7af8130abd56b62515939e2af6af36bf` and remains the predecessor. No PR mutations.

## Official AppImage

Vivobook Linux x86_64 isolated X11 :191 at 1280×720, Openbox and stalonetray, X11 screenshots and XTEST input through the desktop QA MCP. The window fixture was xmessage (740×400). System audio, mic and camera were disabled. Capture used software H.264 and Studio used the CPU compositor. Available tmpfs was 869,642,240 bytes before staging. Ext4 available before and after the handoffs was 787,587,072 and 787,288,064 bytes respectively.

Staged only the AppImage and launcher in `/dev/shm/rusuban-vivo-rc.1763.dMwyGa` with public model symlinks. The archive was workflow 48505832163, artifact 16385229137 and ZIP SHA-256 `747ecebcf4d065c0ed2d268d2f93b6304834d5246176d08dec29994bcf3093f6`. The 272,705,145-byte AppImage verified at SHA-256 `2974fc6b27a2845b863de2810f7912d50ad0ec2ed8d4afe6f5417b02f68e991f`. It ran directly via FUSE. About displayed 2.4.0. Electron logged one startup with recordings and user data under the run's staged tmpfs profile. Recording location was left at its default.

On fresh HUD select Windows → OpenScreen RC Vivo → Select → Record → Stop. Start the second take in Studio via Record → Start recording → Stop on the recording bar. To get back to an idle HUD, open Studio Record again, start and cancel that take using the HUD cancel control. Start the third completed take with the idle HUD's record button and stop it from the HUD. Electron PID 876446 was observed during the first take and after the final handoff, with the same 10:13:04 CET start time. Each completed take opened Studio with one auto-imported clip from zero and a new project ID.

| Entry | Native take | Native duration | Studio source and timeline end | Project |
| --- | --- | ---: | ---: | --- |
| Fresh HUD | 1796894017938 | 6.000 s | 6.000 s | 87a69841-ba69-44a7-af3b-b6cb255169bd |
| Studio Record | 1796894037319 | 1.600 s | 1.600 s | 72a7e99a-a92e-4f68-a264-ffeebcce2897 |
| Same-process HUD repeat | 1796894082433 | 4.133 s | 4.133 s | 16517875-b356-4958-ac14-0feff0d28fd6 |

For the repeated HUD take, seek to 1.0 s and export Source MP4 at 672×400 and 30 fps. FFmpeg decoded the complete 4.133333 s export without errors. SHA-256 `5b115b4969477b976251dd2ed2ffb805405f48435728dabd28313dea1396aca3`. The decoded 1.0 s frame resized to 400×238 agrees visually with Studio at 1.0 s on background, window framing, text and shadow. The CPU warning covers part of Studio. The static fixture limits evaluation of motion timing. See [Studio screenshot](preview-1s.png) and [resized decoded frame](export-1s.png).

## Matched heavyweight reference in Studio

The exact production JS bundle stage passed `source-sha.txt` and `sha256sum -c app.sha256`. Comparator commit `c1f940f13050ca33e3d9c89ef5ff103b18d15fa1` and the live base resolve to byte-identical tree `2e52b3e1765ff90b60afcc6027202a45721ae6df`. Both Studio arms used the staged Electron launcher and the same software compositor helper, separate tmpfs profiles, and the same six-second heavy reference with 1080p60 input, zoom, captions, annotations, music and an inset. Preview had the same geometry in both arms (284×160 backing canvas, 272×153 CSS). The previous Studio proof at Q:/RusubanQA/proofs/openscreen-1763-2aeef-vivo/report.md covers the 14.666 s fresh and 64.916 s post-relaunch HUD takes, playback, Undo and the heavy composition at 3.0 s against the matching 3.0 s export frame.

| Metric | Base | Head |
| --- | ---: | ---: |
| 1280×720, 30 fps CPU export, first pair retained | 24.62 s | 24.66 s |
| Same settings, second serial pair | 24.90 s | 25.35 s |
| Preview canvas FPS, four samples | 17.01, 19.13, 19.54, 19.83 | 17.56, 20.63, 19.61, 20.25 |
| Mean preview canvas FPS | 18.88 | 19.51 |
| Mean time between paints across samples | 53.16 ms | 51.45 ms |
| Seek from 6.000 s to 3.002 s, first canvas paint | 157.5 ms | 163.4 ms |
| CPU, Electron process tree, one 4 s playback sample | 13.64% of one logical CPU | 13.88% of one logical CPU |

Export is timed from Save click dispatch to output file modification. Both second-pair exports were 3,200,104 bytes and passed cmp. SHA-256 `eec997f8f28bf31894984c8fd6ca678a2327e3ec609aede41e265667a514ce7f`, matching the retained first pair. Mean export wall time was about 1.0% higher at head. Mean preview FPS was 3.4% higher. Sample 2 alone differed by 7.8%, indicating run-to-run variation. For preview, a localhost renderer probe recorded paints during 3.8 s of visible playback starting at roughly 0.6 s. The raw sample files contain timestamps and paint counts (base 65/73/74/76, head 67/79/74/76). Paint intervals measure presentation cadence, and CPU was sampled separately with process-tree ticks. GPU utilization and native preview frame-drop counters were not obtained. The official package capture logs reported zero native drops for the 6.000 s and 4.133 s HUD takes.

## Open checks

Cumulative evidence remains todo. The exact Linux FUSE AppImage was verified for the workflow above. Wayland, hardware GPU and capture devices, macOS, Windows and other packaging targets or install/update flows remain unverified. Preview frame-drop and hardware GPU utilization comparisons remain open. The retained rc.1 baseline reproduced the zero-clip defect. This follow-up did not reproduce it again with the staged live-base bundle. #1763 remains a draft.

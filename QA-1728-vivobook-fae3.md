# PR #1728 camera gap QA on vivobook

- Linux x86_64, enrolled isolated X11 display :191 at 1280×720. Studio was 1200×720 for both arms. The launcher used llvmpipe/CPU fallback. All Studio input went through Rusuban Desktop QA.
- GitHub reported head `e417c09a93285c5120c4ae0f268016b58f9439f7` and live base `357ccfaabc57d652aae5098ac70c0f22fa0861c6`. The corresponding Linux jobs in runs 48437171860 and 48437271045 passed their clean-machine package checks. Used the prepared FUSE package for both arms, with the coordinator-verified base compositor substituted for the base arm.
- Both prepared profiles contained the four seeded projects. The camera-gap fixture persisted its 640×360 camera dimensions. The Q source was 272676228 bytes and matched SHA-256 `12eb12475b8b67d6651cc513096b79623a02cb9bc0fcf9644a36e81a11e4a431` on both sides of the transfer. Free tmpfs was 1159487488 bytes before staging and 886804480 immediately after. Existing staging was left intact. No extraction or rebuild ran.
- The FUSE launcher verified the shared app.asar SHA-256 `0578a672984bcf37b57d79170e673902fbd7c5dd33bd7d248a67d3d7116a485a` and both compositor hashes. /proc/861988/maps showed the base stage module (SHA prefix 2b16ed3c). /proc/866497/maps showed the head package module (SHA prefix b9924938).

## Studio results

Entered Studio through the HUD clapperboard and used the seeded projects and MP4 1080p60 exporter.

| Project | Base | Head |
| --- | --- | --- |
| Camera gap | Export failed at clip 2. Studio said the camera video had no readable frame at the clip start. | Seeking to the displayed 1.0 and 4.0 seconds produced green screen and white camera at both times. The seek at 4.0 reached the expected resumed camera color. The timeline readout rounds to tenths, and the 1.0 observation does not establish exact frame selection or a red hold in export. |
| Truncated camera | Export rejected clip 1 with the same camera-specific message. | Opened the project and reached the export save dialog. EOF rejection remains unverified. |
| Ordinary 60fps cuts | Exported 1920×1080 at 60 fps with 300 decoded frames. Decoded video SHA-256 e63fd9d06afbcfddfe3d9f84607af67fa299275d81507bd5995204d0ef18f4f8. | Comparison pending. |
| Two-stream heavy | Controlled timing pending. | Controlled timing pending. |

The head XDG/GTK export picker received pointer clicks but ignored text and key input, including Escape. The approved adapter had no working window activation backend. Restarting the isolated profile and trying Electron's `--xdg-portal-required-version=999` did not restore keyboard input. The head sparse and truncated exports could not get past the picker. Both app logs also showed a helper FFmpeg undefined symbol (av_default_item_name) during transcription probes. The base compositor still reached the exporter and produced the ordinary reference.

The base MP4 and launcher logs remain in the private stage, /dev/shm/openscreen-1728-head.RPsAQt. No paired pixel identity or same-instant preview/export comparison was possible. Three balanced heavy exports, preview FPS, frame time, seek-to-paint, CPU, and drops remain unmeasured. This software session cannot establish hardware GPU utilization. Wayland, hardware GPU/capture, Windows, and macOS remain pending. Closed the isolated test app processes and released vivobook.

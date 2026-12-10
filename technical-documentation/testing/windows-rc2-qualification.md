# Windows v2.5.0-rc.2 qualification

Partial release QA tracked by #1764. Tested the official x64 CI package from build 48544439510, artifact 16404729637, at `541e00eaec6301af04105806d456e8c9f2ff00ce`. The build and artifact metadata agree on the head. The unsigned installer SHA-256 and the four staged payload hashes matched the existing receipts. The release-by-tag API returned HTTP 404, leaving published-asset reconciliation pending.

Testing used the enrolled `windows-qa` Windows 11 guest, interactive console session 1, with one 1024×768 virtual display, WARP and an Intel HDA virtual output with a Null host backend. The running OpenScreen PID 6796 and its subprocesses used the staged executable in console 1. The new lease supplied a functioning scoped desktop driver. Doctor, screenshots and real input worked following the prior worker's adapter exit.

| Check | Result | Observation |
| --- | --- | --- |
| Capture to Studio and Source 30 fps MP4 | Pass, carried forward | Prior worker `worker-20261210123327-03a5` verified window and screen capture opening Studio, and a WARP default-encoder export. FFmpeg decoded 751 H.264 frames at 702×430 and 30 fps, plus silent AAC. |
| 997 Hz stimulus and system audio capture | Pass | Resumed the prior full-screen take with system audio on and microphone, webcam and editable cursor off. Played the given WAV via WinMM SoundPlayer in console 1, then clicked Stop. Studio opened the 5:25.4 take. FFmpeg decoded 44.1 kHz stereo AAC. Mono PCM resampled to 8 kHz contained 997 rising zero crossings in each one-second window at 317, 318 and 319 s. |
| Studio playback and seek | Pass for video | Play advanced from 0:00.0 to 0:12.5 and changed the preview. Paused and clicked the ruler at 1:39.5 and 3:54.8. Both positions showed the corresponding desktop footage while paused. Playback of the captured tone through Studio's audio output is pending a separately measured output loopback. |
| Cursor absence with all four HUD toggles off | Fail | The prior all-off take's decoded frame at 3 s shows a white pointer near (555, 650), above the HUD. The native log reports `cursor: { mode: 'system' }`. The system-audio take also showed a pointer in the raw Edit clip view. |
| GIF export | Pass for save and decode | Trimmed the test clip in Studio to 13.4 s, selected GIF, 15 fps, Small and Loop off. The save dialog wrote the file and Studio showed the saved path. Independent FFmpeg decode read 170 distinct frames at 608×480 over 13.470 s. The file has no NETSCAPE2.0 loop extension. GUI viewer playback and cancellation were skipped. |
| Tray | Partial | Idle OpenScreen icon appeared in the overflow area. Right-click showed Open, Check for Updates, About OpenScreen, Save Diagnostics and Quit. Open focused the existing Studio. After minimizing Studio, the tray icon restored it. Tray Quit closed Studio and removed the icon. Recording-state icon, update operation and diagnostics bundle remain pending. |

After shortening the clip, the paused transport retained the old 3:54.8 readout alongside the new 0:13.4 duration until another transport action. GIF duration and decode were correct.

## Artifacts

- Prior results, receipts, sample frame and logs are under `Q:/RusubanQA/proofs/openscreen-v2.5.0-rc.2-windows` in `01-core-results.csv`, `core/observations.md` and `core/independent/recording-1796906610112-3sec.png`.
- On the leased guest, under `C:/Users/rusuban/rusuban/qa-builds/openscreen-v2.5.0-rc.2-541e00ea`, the system-audio original is `profile/recordings/recording-1796906647557.mp4` (SHA-256 `D114BB1FEF91B8BDB4C06D7C076E91A38BCC588AD2D82456FF3C008DF054DDB2`). The same directory contains `app.out.log` and `app.err.log`.
- The exported GIF is `C:/Users/rusuban/Downloads/Recording_12_10_2026_1_49_42_PM.gif` (SHA-256 `7EAE9D8CC90246322FE3AA0755C5D48BE2BF199D60CF5E62B5289834FA90A5D1`).

Physical camera, real microphone, hardware encoding, extra monitors and the rest of the release checklist remain pending. A follow-up on the same guest can use a short 997 Hz take, then measure Studio output using loopback on its virtual audio endpoint. If the driver exits again, retry through a fresh scoped lease and verify console 1, doctor, screenshot and real app input before resuming.

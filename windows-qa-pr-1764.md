# Windows QA for PR #1764

The Windows QA guest had an unlocked interactive console at 1024 × 768. Rusuban desktop QA saw the OpenScreen export dialog report that it saved the earlier run's output to `C:\Users\rusuban\Downloads\openscreen-windows-1764-repeat.mp4`. The original file and prior run artifacts were left in place.

## Earlier build `59944c1f`

The previous run recorded and scrubbed a synthetic native-window take on the CPU path. This follow-up copied the exported MP4 and confirmed that SHA-256 matched on the guest and the copy. FFmpeg decoded both video and audio through the end with `-xerror` and exited 0. FFprobe reported 31.433333 seconds, 1,013,852 bytes, H.264 at 702 × 430 with 943 video frames, and AAC with 1,475 packets listed as frames. The decoded video frame manifest contained 943 records.

| Artifact | SHA-256 |
| --- | --- |
| MP4 | `0187d1cd55c51067de9967d5aeb85492db878cba0272abfa5b3201fd23477981` |
| FFmpeg video framehash manifest | `13b14680d854e73a61b378de8624448d7af2d153559c27b3b3ce2657aaac2372` |

## Pending proof

Head `7d01e304f4475219af1987fc8d7085b565c222af`, base `85da807c4480f4f24148d54d40e5653cfdad67e8`. Native capture, playback, default H.264 and H.265 exports and full decoding still need exact-head evidence. The unaffected-footage pixel identity, preview/export comparison, and heavy-case export time, frame rate, frame time, seek latency, CPU/GPU usage and dropped-frame comparisons also remain pending.

The guest's VirtualBox WDDM adapter exposed a D3D11 device but querying the video device returned `0x80004002` (E_NOINTERFACE). Physical D3D11 hardware coverage needs an authorized GPU session.

The exact-head Electron build workflow was waiting and had no artifact when checked. The local native rebuild's pinned shared FFmpeg SDK fetch failed on its first attempt.

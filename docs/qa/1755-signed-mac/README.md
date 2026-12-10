# #1755 signed macOS Studio evidence

Enrolled Mac, Apple M1 arm64, macOS 27.0.1 (26A434), 1920×1080 console and 1920×977 Studio window. Native Rusuban desktop driver reported screenshot, input and Accessibility access. SSH was used for artifact inventory and copying finished files for decode. The coordinator staged the signed builds and published their identities. Studio was driven through native pointer and keyboard events.

| Arm | Commit | CI artifact | Main PID | Studio window |
| --- | --- | --- | ---: | ---: |
| A | ce663c121ca41be546782f9b4299b10aeffe775d | [16399554313](https://github.com/getopenscreen/openscreen/actions/runs/48531705147) | 53479 | 10442 |
| B | 3dfa080063724bb2630dc23462438ae98fd70019 | [16401071177](https://github.com/getopenscreen/openscreen/actions/runs/48531705302) | 54575 | 10478 |

The original project hashes remained stable. Each app had independently writable copies in its scoped profile. Shared source SHA-256 was `f4fcd9237d3e87d842ec7aaff9c9ae94ad137dd7d893ebe48272978b92380cf3` and cursor sidecar SHA-256 was `d32fe743c7bb3fe9296da5ffe74634359045f5dc0232703cc877935f327f86cd`. The fixture specifies cursor smoothing 0.5 and inherits cursor motion blur 0.35.

| Check | A | B |
| --- | --- | --- |
| Studio preview at displayed 2.0 and 2.3 s | Control tip x228 relative to content. Cut tip x421. | Cut and control tip x228 at both times. |
| Studio preview at displayed 2.4 s, cut | Tip x421, already there before the cut. | Tip jumps to x421 in incoming clip. |
| Finalized export, 2.000 and 2.300 s | Cut differs from control at both exact timestamps. At 2.000 s the cut shows a horizontal pointer trail and at 2.300 s its tip is near x392/y133 in the 480×270 composition. | Cut equals control at both exact timestamps by decoded frame SHA-256. |
| Finalized export, 2.400 s | Cut frame 144 shows source frame 75, stamped 2.500 s, with a sharp tip near x392/y133. | Cut frame 144 shows the same source frame with a horizontal cursor blur trail reaching the incoming raw position. |
| Preview/export mismatch | Studio seek displayed source stamps 2.033, 2.333 and 2.533 s at the three requested displayed times. | Same seek stamps. The incoming preview shows a sharp pointer while exact export frame 144 shows a trail across the cut. Pixel/timing parity remains unproven. |

Preview coordinates are from the captured 1280×651 window image. The footage is x250–720 and y82–347. Tip x228 is 49% across the footage and x421 is 90% across, consistent with the raw tip at x392 in the 480×270 composition where footage starts at x48. The B cut 2.0 screenshot also has a smaller system pointer away from the fixture tip. Studio's displayed timeline is rounded to tenths, so the preview observations do not establish millisecond-exact seeks. The cut preview stamped 2.533 s does not establish behavior on exact source frame 75.

All four native Studio MP4s finalized at 1920×1080, 60 fps, H.264. Both arms logged software source decoding and zero-copy VideoToolbox export. FFmpeg decoded every frame. All 144 ordered control frame records matched across arms, including their SHA-256 hashes. Both cut outputs decoded 204 frames. The outgoing results corroborate the prior exact CLI comparison. The first incoming source sample and downscaled decoded frames are included. Full decoded hashes are in the four framehash files.

Native capture reached the legacy picker with Editable cursor On and system audio, microphone and camera Off. The held macOS Screen Recording permission alert covered the window-source controls. Source selection, capture, playback, sidecar hashes and capture export remain blocked. OBS, BlackHole and existing permissions were preserved.

Balanced heavy timings, preview FPS and matching backing canvas verification remain pending. The heavy project was absent from the published profile project inventory, and neither a balanced A/B run nor independent heavy metrics were completed. No Wayland or Windows checks were in this Mac run.

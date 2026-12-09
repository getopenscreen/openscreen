# OpenScreen #1743 proof status

The live draft head was b79e96c5a0fe35d88a7715a8d57853e231f75ea2 and its base was 7949d409335c207508ea3abea48cd03183f4a9b3. The preceding isolated Linux X11 run reproduced the 20-second timeout on base and observed the blue destination before the green click response on head.

On Vivobook's reserved software X11 session, SSH and screenshots worked. Coordinate clicks opened Studio and the Media tab. Import media did not display a chooser for the locally generated 640×360 H.264 MP4. A relaunch with SwiftShader and a higher required portal version produced the same visible result. Window enumeration was unavailable and the session doctor reported missing portal capabilities. The cause of the missing chooser remains unconfirmed. The default launch also logged GLX/EGL initialization errors.

The filesystem had 348 MiB free before launch. The cached head-side Nix application was used for diagnosis only. Its filtered source matches the head capture script, but the cached test file differs and independently built native inputs were not verified. The exact-head diagnostic workflow published Windows and macOS diagnostic artifacts and no Linux Studio package was found there. The PR changes only the plugin capture script and its regression test.

## Review threads

- [Session replacement and early activity](https://github.com/getopenscreen/openscreen/pull/1743#discussion_r4817953596) is addressed. Session creation shares the three-failure budget with screenshot errors. The storyboard startup wait and logging begin after an initial frame arrives.
- [Detach timeout](https://github.com/getopenscreen/openscreen/pull/1743#discussion_r4817953599) is addressed. The 100 ms detach deadline is caught and the failed session is cleared before a replacement attempt.
- Both threads remain open on GitHub.

## Remaining proof

Pending checks are an unaffected decoded export pixel comparison, preview/export agreement at the same instant, and base/head real-app light and heavy measurements covering export time, frame rate, frame time, seek latency, CPU/GPU and frame drops. Resume with verified base/head builds and a working Studio import path. Physical Wayland and GPU checks need a compatible authorized session. Windows and macOS parity need authorized interactive sessions with computer-use. No personal desktop was used.

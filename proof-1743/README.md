# PR #1743 verification

Head: db9d0f94cdf3b305d12585d09daca68aea091f94. Base: 7949d409335c207508ea3abea48cd03183f4a9b3.

On leased vivobook, the desktop driver captured the isolated X11 display :191 at 1280 × 720. The storyboard suite used Chrome 151.0.7922.75, Node 22.23.5 and FFmpeg 6.1.1. A launcher selected headed X11 Chrome and shortened Chrome's temporary socket path. The capture scripts themselves were unchanged. Base ran the head fixture against the base capture script.

- Head passed 10 of 11. Ordinary capture, navigation, navigation with an immediate click after an unanswered screenshot, initial and replacement session errors, detach rejection and timeout, and bounded persistent failure passed.
- Head failed the stop fixture. Its final decoded frame was red (255,0,0) where the fixture expects the blue destination.
- Base's ordinary navigation fixture exceeded the 20-second subprocess deadline in the captured run.

## Review threads

- [Replacement session and startup](https://github.com/getopenscreen/openscreen/pull/1743#discussion_r4817953596): addressed at this head. Session acquisition is inside the retry block and consumes the shared failure budget. Startup waits for a successful frame before starting pre-roll and logging pointer events.
- [Detach timeout](https://github.com/getopenscreen/openscreen/pull/1743#discussion_r4817953599): addressed at this head. The cleanup deadline is 100 ms. Failure is logged and the session is cleared so a replacement can open. Both injected detach cases passed.

## Remaining checks

Electron reference export pixels, matched preview/export composition and timing, and normal/heavy performance metrics remain unverified. The exact-head Nix app build had not produced a runnable app during verification. The isolated X11 results cover the capture plugin in Chrome. Physical Wayland, GPU parity, macOS and Windows desktop runs remain unverified.

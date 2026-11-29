# E2E of #1702 (Made with OpenScreen credit, Share on X) on 243219e

Build: CI run [46261402032](https://github.com/getopenscreen/openscreen/actions/runs/46261402032) on `feat/made-with-credit-export` @ 243219e.

## Results

| System | Result | What ran |
|---|---|---|
| Linux (vivobook) | **Pass** | Real recording, real exports from the export dialog: credit off 16:9, credit on 16:9, credit on 9:16, Share on X |
| macOS (mac) | **Not run** | `rusuban` has no GUI session there (the console belongs to another user), and the arm64 DMG job waits for approval of the `release` environment |
| Windows (main-pc) | See below | Waiting for the owner's yes on the desktop lease |

## Linux: how it ran

- **System**: Ubuntu, Xvfb `:79` (1920×1080), no GPU (CPU compositor), the CI AppImage.
- **Recording**: `openscreen record --duration 12` with direct X11 capture, while ffplay showed a moving test pattern. The result is 12.05 s at 1920×1080, about 58 fps.
  - The portal on the `rusuban` session bus hangs. A private `dbus-run-session` let the helper fall back to direct X11, as it does on a desktop without a portal.
- **Into the editor**: the recorder's own hand-off (`setCurrentRecordingSession` then `switchToEditor`), the same path the HUD takes after Stop.
- **Driving the UI**: CDP clicks on the real buttons: ratio, Export, the credit switch, Export MP4, Share on X.
- **Test stubs, main process only**:
  - `dialog.showSaveDialog` returns a fixed path, because a GTK dialog on Xvfb cannot be answered.
  - `shell.openExternal` records the URL instead of opening a browser. Nothing was posted on X.

## Linux: what it shows

- **Off by default.** On a fresh profile the switch is off ([dialog](linux/dialog-default-off.png)). The credit-off export has no credit ([sheet](linux/credit-off-16x9-sheet.png), [end frame](linux/export-1-end.jpg)).
- **On, in 16:9.** The caption sits in the bottom-right corner of the output frame, over the wallpaper ([sheet](linux/credit-on-16x9-sheet.png), [end frame](linux/export-2-end.jpg)).
  - Close-ups: [fading in, t=9.3 s](linux/credit-1609-t9.3.png) and [t=11.9 s](linux/credit-1609-t11.9.png).
- **On, in 9:16** (1080×1920). The caption fits inside the narrow frame without clipping ([sheet](linux/credit-on-9x16-sheet.png), [end frame](linux/export-3-end.jpg), [close-up](linux/credit-916-t11.9.png)).
- **Exactly the last 3 s.** The credit-off and credit-on 16:9 exports have the same 362 frames at 30 fps.
  - Frames 0–271 are bit-identical ([framemd5 off](linux/export-1.md5), [on](linux/export-2.md5)).
  - Frames 272–361 differ, which is 9.07 s to 12.07 s, the last 3.0 s. The caption fades in over about 0.5 s ([corner diff per frame](linux/credit-corner-diff.txt)).
- **Remembered.** After closing the dialog, changing the ratio and reopening it, the switch was still on.
- **Share on X** ([done panel](linux/done-panel-share-on-x.png)) calls `openExternal` once with:
  `https://x.com/intent/post?text=%F0%9F%8E%AC%20Made%20with%20OpenScreen%20https%3A%2F%2Fgetopenscreen.com%2F%3Fref%3Dmade-with%26utm_source%3Dapp-x`
  - That is X's composer, prefilled with "🎬 Made with OpenScreen https://getopenscreen.com/?ref=made-with&utm_source=app-x". The file is not attached.
  - The button also shows when the credit is off.
- **Export time**: one run each, 1080p30, CPU, wall time polled every 1 s.
  - Credit off: 28.3 s. Credit on, 16:9: 28.5 s. Credit on, 9:16: 28.5 s.
  - Credit off runs the base code path: the document is passed through unchanged. No separate base build was timed. The full rendering proof is a separate step.

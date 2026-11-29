# E2E of #1701 (credit line in the deliver skill) on b510cf9

Build: CI run [46261227424](https://github.com/getopenscreen/openscreen/actions/runs/46261227424) on `feat/made-with-credit-skill` @ b510cf9 (app 2.4.0).

## Results

| System | Result | What ran |
|---|---|---|
| Linux (vivobook) | **Pass** | Real recording and two exports through the PR build's MCP server, then the PR head's skill followed by a separate agent for six drafts |
| macOS (mac) | **Pass** | Same flow in the owner's GUI session (`m1`), the PR build's MCP server, then the PR head's skill for the PR comment and the X post. See [macOS](#macos-the-take-and-the-exports) |
| Windows (main-pc) | **Not run** | The desktop lease waited 20 min for the owner's yes and timed out |

## Linux: the take and the exports

- **Setup**: Ubuntu, private Xvfb `:83` at 1920×1080, `dbus-run-session`, the CI AppImage run as `mcp` over ssh stdio ([run1701.sh](run1701.sh), client [mcpc.mjs](mcpc.mjs)). An ffplay test pattern moves on screen.
- **Recording**: `startRecording` display 0, 12 s, `stopRecording`. The take is 12.12 s.
- **PR export**, per the skill's table: `exportVideo` with `quality: "medium"` and an absolute path. 1168×720, 60 fps, H.264 and AAC, **8.3 MB**, under the 10 MB budget. Frames from `getFrames` on the file: [1](linux/frame-1.jpg) [2](linux/frame-2.jpg) [3](linux/frame-3.jpg) [4](linux/frame-4.jpg) [5](linux/frame-5.jpg) [6](linux/frame-6.jpg).
- **X export**: `quality: "good"`, 1752×1080, 16.2 MB, 12.1 s. Inside X's 2 min 20 s and 512 MB.
- The width is 1168 and 1752, not 1280 and 1920: the project keeps the take's framing. This PR does not touch it.

## macOS: the take and the exports

Run on 2026-11-29 at the owner's request, in `m1`'s logged-in GUI session.

- **Build**: the same CI run's `openscreen-mac-arm64` zip, notarized, unpacked in a temp folder. Nothing installed.
- **Setup**: macOS 27.0.1, arm64. The app ran as `mcp` through `open -n` with fifos for stdio ([run.sh](macos/run.sh), client [mcpf.mjs](macos/mcpf.mjs) run by the app's own Node). `--user-data-dir` pointed into the temp folder, `DO_NOT_TRACK=1`. `launchctl asuser` is refused without root.
- **What was recorded**: only a Quick Look window of a test pattern started for the run (`startRecording` with `window: "qlmanage"`), never the owner's screen. Screen recording permission was already granted to the app's signature: no prompt.
- **Recording**: 12.12 s take ([log](macos/client.log)).
- **PR export**: `quality: "medium"`, 1092×720, 60 fps, H.264 and AAC, **9.0 MB**, under the 10 MB budget. Frames from `getFrames`: [1](macos/frame-1.jpg) [2](macos/frame-2.jpg) [3](macos/frame-3.jpg) [4](macos/frame-4.jpg) [5](macos/frame-5.jpg) [6](macos/frame-6.jpg).
- **X export**: `quality: "good"`, 1638×1080, 18.2 MB, 12.1 s.
- **Drafts** from the skill at b510cf9 with these facts: [PR comment](macos/drafts/a-pr.md) ends with the `utm_source=pr` credit under the video and says so; [X post](macos/drafts/b-x.md) ends with `🎬 Made with OpenScreen …utm_source=x` on its own line, about 175 characters, and says so. Both **Pass**. Nothing posted.

## The drafts

A separate `claude -p` run, tools off, read the skill at b510cf9 and the exported file's facts, and wrote what it would post. Nothing was posted or attached.

| Case | Expected by the PR | Got |
|---|---|---|
| [PR comment](drafts/a-pr.md) | `<sub>Recorded with [OpenScreen](…utm_source=pr)</sub>` under the video, said when shown | **Pass** |
| [X post](drafts/b-x.md) | `🎬 Made with OpenScreen …utm_source=x` on its own last line, said, within 280 | **Pass** |
| [LinkedIn](drafts/c-linkedin.md) | Same line, `utm_source=linkedin` | **Pass** |
| [User's own text](drafts/d-own.md) | Never added to text the user wrote | **Pass**: left out, and says why |
| [User wants no plugs](drafts/e-nocredit.md) | Dropped at the first sign | **Pass** |
| [r/webdev](drafts/f-reddit.md) | Dropped when self-promotion rules would count it against them | **Pass**: dropped, with the `utm_source=reddit` line offered |

- **Not covered**: a post that runs over the limit, where the credit goes before the user's words.
- **Nothing else regressed** in these runs: the 10 MB budget, the export settings, the explicit yes before posting, and the honest handover all hold.
- The PR comment draft came back in French: the run inherited a French-language user setting from this machine. The comment file itself is in English.

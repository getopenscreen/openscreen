# AGENTS.md

OpenScreen is a free, open-source screen recorder and video editor (Electron + React + TypeScript, with a native Rust compositor) maintained as a continuation of the original v1.5.0 release. This file is the canonical guide for any AI coding agent working in this repo.

## Setup commands

- Install deps: `npm install` (Node 22.22.1, npm 10.9.4 — see `package.json#engines`)
- Start dev:    `npm run dev` (Vite dev server; Electron window opens via `vite-plugin-electron`)
- Build:        `npm run build` (TypeScript check + Vite build + electron-builder)
- Typecheck:    `npx tsc --noEmit` — app code only. CI also runs `npx tsc -p tsconfig.test.json --noEmit` in a separate job ("Typecheck (tests)"), so **run both**: test files are invisible to the root config, and a type error in a `*.test.ts` fails CI while the root check stays green.
- Test (unit):  `npx vitest --run <path>` while you work, `npm run test` once at the end — see [Testing instructions](#testing-instructions)
- Test (e2e):   `npm run test:e2e` (Playwright)
- Lint:         `npm run lint` (Biome 2.4)
- Format:       `npm run format` (Biome, tabs, double quotes, 100-col)
- i18n check:   `npm run i18n:check` (validates all the locale folders)

**Use npm, not bun/pnpm/yarn/Deno.** Not a style preference. Node native modules are rebuilt against Electron's ABI by electron-builder + `@electron/rebuild`, which resolve the tree through `package-lock.json`. Another package manager writes a different lockfile, so that rebuild breaks. `packageManager` + `engines` in `package.json` pin the versions; CI installs with `npm ci`. Note what this does *not* cover: the standalone Swift (macOS) and C++ (Windows) capture helpers are separate executables, built by `npm run build:native:<platform>` and only *copied* into the package as `extraResources` — `build:win` even passes `--config.npmRebuild=false`. Nothing in a normal build compiles them.

## Development principles

- Prefer the simplest solution that stays readable — no abstraction for hypothetical needs (YAGNI).
- **No mandated app-stack choice yet.** Contributors pick their own state/data library. Don't impose one across the codebase and don't refactor existing code onto a different one — keep each addition self-contained and consistent within its own module. A single choice may be enforced later.
- Don't optimize for line count. A dense one-liner that hides control flow is worse than the explicit version.
- Match the surrounding code's idiom rather than introducing a new pattern next to it.

## Non-Negotiable Native V3 Architecture Invariants (SSOT Preview == Export, Zero-Copy, Off-Menu Shaders)

Every OpenScreen V3 native shell (macOS SwiftUI/Metal, Windows Win32/DirectComposition, Linux GTK4/Libadwaita) **MUST render Live Preview from the exact same `crates/compositor` GPU engine that renders Export**. Never fork visual effects into parallel 2D Swift/Metal/Cairo/D2D preview approximations.

### 1. Single Source of Truth (`Preview == Export`) & Zero-Copy Bridges

- **Shared Core & Compositor (`crates/openscreen-core/src/scene.rs`, `crates/openscreen-app/src/scene_assets.rs`, `crates/compositor/`)**:
  - One canonical `AxcutDocument -> SceneDescription -> Compositor::compose_frame` pipeline owns 100% of rendered pixels: 3D zoom (`left`/`right`/`orbit` + `depthOfField`), spring/bezier easing & auto-follow-cursor, zoom & cursor motion blur, 3D/sculpted/glass-lens cursors + click ripples/recoil, 3D device frames, animated wallpapers, ONNX webcam AI cutout/blur/custom backgrounds, privacy blur/mosaic, captions, and runtime Off-Menu `shader_effects`.
  - `crates/openscreen-core/src/scene.rs` MUST NEVER hardcode `shader_effects: Vec::new()` or `depth_of_field: true`.
- **macOS (`crates/openscreen-win/src/mac_bridge.rs` → `native/macos/OpenScreenCoreBridge/` → `CAMetalLayer`)**:
  - Main live preview MUST route through `os_mac_preview_*` (`compositor_macos::Compositor` sharing Swift's `MTLDevice` + `MTLCommandQueue` via `Gpu::from_existing`), blitting `rt_texture_ptr()` zero-copy VRAM→VRAM in a single thin fullscreen textured quad.
  - `native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Preview/` and `OpenScreenCoreBridge/` MUST NOT call CPU-copy preview APIs (`AVAssetImageGenerator`, `copyCGImage`, `makePausedCGImage`) and MUST NOT duplicate multi-pass video-compositing MSL shaders (wallpapers, 3D zoom, 3D cursor, webcam blur, annotations) outside the thin fullscreen `rt` blit pass.
- **Windows (`crates/openscreen-win/src/compositor_bridge.rs` → D3D11 / DirectComposition)**:
  - Main live preview MUST route through `openscreen_compositor::Compositor` into zero-copy D3D11 shared textures (`AsyncVideoWorker` + `Nv12GopCache`).
  - `compositor_bridge.rs` MUST NOT call `comp.clear_cursor()` when `!cursorShow` (cursor telemetry stays loaded for Auto-Focus Zoom and 9:16 Follow-Cursor while only the rendered cursor visual is hidden).
  - `crates/openscreen-win/scripts/package-windows-native.ps1` MUST stage bundled `public/` assets (`wallpapers/`, `cursors/`, `fonts/`, `sounds/`, `mediapipe/`) matching CI packaging.
- **Linux (`native/linux/openscreen-linux/src/compositor_bridge.rs` → `src/gpu_surface.rs`)**:
  - Main live preview MUST route through `openscreen_compositor::Compositor` (re-exported via `openscreen_app::openscreen_compositor`, `--locked` safe) with zero-copy Vulkan `ExportableStaging` DMA-BUF → `gdk::DmabufTextureBuilder` (`DRM_FORMAT_ABGR8888`, `DRM_FORMAT_MOD_LINEAR`, premultiplied) and `readback_direct()` → `gdk::MemoryTexture` fallback on `llvmpipe`/Xvfb hosts (still 100% SSOT pixels).
  - `gpu_surface.rs` (`StageGpuPaintable`) and `compositor_bridge.rs` MUST NOT spawn `ffmpeg` CLI subprocesses or draw Cairo cursor sprites / annotations / device-frame chrome in main preview — `overlay_canvas` draws transient interactive gizmos ONLY (zoom reticle, selection box, PiP drag outline).
  - Linux UI writers (`widgets/inspector.rs`, `ui_state.rs`) MUST normalize `backgroundBlur` and `motionBlurAmount` to canonical `0.0..1.0` (never raw `0..100` percentages).

### 2. Off-Menu Runtime `shader_effects` & UI-to-Core Schema Parity

- Agent-authored WGSL `shader_effects` (via MCP or in-app AI agent tools) MUST compile cleanly into `SceneDescription.shader_effects` and execute identically in Live Preview and Export across macOS (Metal), Windows (D3D11), and Linux (Vulkan/wgpu).
- Every `doc.legacy_editor` effect key and `Document` enum (`BlurType`, `TextAnimationKind`) written by any native frontend MUST match Core's canonical schema in `crates/openscreen-core/src/{scene,document,captions,audio_live}.rs` and `crates/openscreen-app/src/scene_assets.rs` — dead/misnamed keys or invalid serde literals (e.g. `shadowLevel`, `cameraBackgroundMode`, `cursorSmooth`, Blur `"smooth"`, TextAnimation `"slide"`) fail CI immediately.

### 3. Mandatory CI Enforcement Gates

Run these gates locally before opening or updating any native PR (all three run automatically in `.github/workflows/native-{macos,windows,linux}.yml`):

1. **SSOT Architecture & Schema Gate (`< 1s`)**:
   - `node scripts/verify-ssot-architecture.mjs --platform=all --strict` (also supports `--platform=core|macos|windows|linux` and `--json`).
   - Enforces `core-offmenu-shader-effects-live`, `{macos,linux,windows}-preview-uses-compositor-ssot`, `ui-schema-read-coverage`, and `pixel-parity-tests-present`.
2. **Native Interaction Linter Gate (`< 1s`)**:
   - `node scripts/verify-native-interactions.mjs --platform=all --strict`
   - Enforces hit-testing, pointer cursor styling, layout, and interaction invariants across SwiftUI/AppKit, GTK4, and Win32/Direct2D.
3. **3-OS `Preview == Export` Pixel-Diff CI Gate**:
   - Every native platform CI job executes a real registered pixel-parity test rendering a multi-effect scene (3D Zoom, 3D Cursor, Motion Blur, Off-Menu `shader_effects`, Device Frame, Webcam PiP, Annotations, Captions) through both Live Preview and Export:
     - **macOS**: `swift test` in `native/macos/OpenScreenApp` (`Preview == Export` via `os_mac_preview_*` + `compositor_macos`).
     - **Windows**: `cargo test --locked -p openscreen-win --features compositor-bridge` (`compositor_bridge` vs `Compositor` export).
     - **Linux**: `xvfb-run ... cargo test --locked --manifest-path native/linux/openscreen-linux/Cargo.toml` with `mesa-vulkan-drivers` (`lavapipe` `compositor_bridge` vs `Compositor` export).

### 4. Mandatory End-to-End Verification & Refract Harness

- **Always run real End-to-End (E2E) tests on the actual native binaries across all 3 platforms (Windows, macOS, Linux)** before declaring any fix, feature, or release candidate done. Unit tests and green CI are necessary inner-loop checks, **never** proof of user-facing correctness.
  - Drive real OS Computer Use (screenshots + real mouse/keyboard input) for HUD, menus, layouts, timeline pills, annotations gimbal, dialogs, and export.
  - Run objective non-visual E2E measurements wherever screenshots cannot detect a defect — e.g., FFT fundamental-frequency (`f0`) pitch checks on real preview loopback and exported MP4 at `1.0x`/`1.5x`/`2.0x`, SNR dB delta + neural hop verification for Voice Enhance, and cold empty-cache downloads with SHA-256 verification for Whisper models.
- **Mandatory Refract harness (https://github.com/EtienneLescot/refract)**: From now on, all cross-platform native work, parity enforcement, and multi-OS verification in this repository **MUST** use **Refract** (https://github.com/EtienneLescot/refract) as the canonical SSOT harness to prevent drift across Windows, macOS, and Linux.

## Project layout

- `src/` — React app: UI, editor components, timeline, i18n, captioning/cursor/exporter libs
- `electron/` — main process, IPC, recording orchestration
- `electron/native/` — **native** capture helpers: `screencapturekit/` (Swift, macOS) and `wgc-capture/` (C++/Win32, Windows). These are built and shipped with the app, not loaded from npm
- `technical-documentation/` — architecture, engineering and testing reference (start at its README)
- `tests/` — Playwright e2e specs + fixtures
- `scripts/` — native build scripts, diagnostic tools
- `nix/`, `flake.nix` — Linux packaging
- `release/`, `dist-electron/` — build artifacts (gitignored)

## Code style

- TypeScript strict mode (`tsconfig.json`). No `any` (Biome `noExplicitAny` is `warn` — don't add new `any`).
- Biome handles lint AND format. Tabs, double quotes, 100-col width, LF line endings. Run `npm run lint:fix` before committing.
- React functional components only. Hooks at top level (Biome `useHookAtTopLevel` is `error`).
- Imports: use the `useImportType` discipline (Biome organizes them).
- Husky + lint-staged runs Biome on staged `*.{ts,tsx,js,jsx,mts,cts,json}`.
- The repo is pre-1.x and not production-grade — rough edges are expected, but new code should be clean.

## Testing instructions

### When to run what

The full unit suite is ~1670 tests over 140 files and takes over a minute. Running it after
every edit is the main way an agent turns a 5-minute task into a 30-minute one, so don't:

- **While you work** — run only what you touched: `npx vitest --run src/lib/foo.test.ts`,
  or `npx vitest --run src/lib/ai-edition` for a directory. `npm run test:changed` picks
  the affected files off the working tree, `npx vitest --run --changed main` off the
  branch diff. A single file is 1–10s against ~80s for everything.
- **Typecheck and lint freely** — `npx tsc --noEmit` and `npm run lint` are seconds, not
  minutes. They are the right inner-loop check, not the test suite.
- **Once, at the end** — `npm run test` before you commit or open the PR. One full run per
  task, not per edit. If the change is narrow and CI will run anyway, the targeted run plus
  CI is enough; say so rather than burning the wall-clock twice.
- **Never** `npm run test:watch` — it does not terminate, and it will hang the session.

### Layout and conventions

- Unit tests live next to source as `*.test.ts` / `*.test.tsx` (Vitest). Config is
  `vitest.config.ts`; it covers `src/`, `electron/` and `.github/`.
- **The default environment is `node`.** A test that needs a DOM opts in with
  `// @vitest-environment jsdom` on line 1 — that is also the fix for `document is not
  defined`. Don't add it to a test that doesn't need it: jsdom setup dominates this
  suite's runtime (see the comment in `vitest.config.ts`).
- Anything platform-conditional (`process.platform`) must pin the platform in the test.
  The Vitest CI job runs only on Linux, so a Linux-only code path left unpinned is green in CI and red on
  every Windows and macOS machine — `electron/recording/webm-seek-index.test.ts` is the
  worked example.
- E2E tests are in `tests/e2e/` (Playwright). Some specs are platform-specific (e.g. `windows-native-checklist.spec.ts`).
- **Playwright is not the end of the e2e story.** It drives the app through CDP, which cannot reach real capture, a real webcam, the tray, or the click-through HUD. Everything those miss is covered by a manual pass driven with computer-use — see [Desktop E2E testing with computer-use](#desktop-e2e-testing-with-computer-use) below, which is required for native changes and before promoting a release candidate.
- Add a test for every new behavior in the same package as the code under test.
- All tests must pass before opening a PR. CI runs `npm run test` on every PR.
- **Which kind of test to write, and where: [`technical-documentation/testing/writing-tests.md`](technical-documentation/testing/writing-tests.md).**

## Desktop E2E testing with computer-use

**Computer-use is how the manual end-to-end pass is driven — all of it, not only the native parts.** Real capture is what forces it (native screen recording, a physical webcam, the tray: no unit or browser test reaches those), but once the app is up you drive everything the same way — editor, timeline, regions, transcript, export, settings, persistence. Screenshot and click/type on the desktop, through the **computer-use** MCP, against the actual Electron app. This is the required "manual smoke test on real Windows/macOS" for native changes, and the only mode in which the checklist below means anything.

This section is the *mechanics*. **What to actually run is [`technical-documentation/testing/manual-e2e-checklist.md`](technical-documentation/testing/manual-e2e-checklist.md)** — the capture-to-export pass, per-platform sections, and a results log to append to. Run it before promoting a release candidate and after any change to native capture, preview or export. For cursor work specifically, [`native-cursor-diagnostics.md`](technical-documentation/testing/native-cursor-diagnostics.md) gets you sidecars and reports without a full record-edit-export cycle. The checklist links back here for the mechanics below; the pairing only works if you know both halves exist.

**If the computer-use MCP is available to you, this pass is yours to run — offer it, don't hand it back.** "Manual" names the input (real OS mouse and keyboard events), not the operator; an agent holding that mouse satisfies every check in the file. So when the work calls for it — a change to native capture, preview or export, or a release candidate waiting on QA — say you can run it and run it, instead of closing with "manual e2e pass required" and leaving a maintainer to do what you were already equipped to do. `list_granted_applications` answers whether the MCP is there at all; if it is not, say *that* plainly, because then the checklist genuinely does fall to a human.

**Run whatever slice was asked for.** The whole file is one option, not the only one: a single section, one platform block, or the three checks that cover the change you just made are all legitimate runs — every row in the results log so far is a partial. What is not legitimate is silence about the rest. A check you did not run is **skipped with its reason**, never passed, and the run only exists once it is a row in the results log carrying the build/tag, the platform, and what you did not cover.

**A release candidate is the exception.** The checklist asks for the whole file before a promote, in its own opening, and that is not softened by anything above: a slice covers a *change*, never a promotion. Scope one down and the row you write says `Partial`, which is not a green light to dispatch `promote.yml`.

**Launch the app**

- **A release candidate is tested on its CI-built artifact, not on a dev build.** Getting it, installing it and launching it on each platform: [Running the pass on a CI-built artifact](technical-documentation/testing/manual-e2e-checklist.md#running-the-pass-on-a-ci-built-artifact), in the checklist. The notes below on `electron.exe`, worktrees and stale native binaries are about dev builds.
- Dev build: `npm run dev` — Vite serves the renderer and `vite-plugin-electron` opens the Electron window. The main process logs `Global shortcut registered: CommandOrControl+Shift+O` when ready (Ctrl/Cmd+Shift+O brings the app's window, HUD or editor, to the front).
- **Set `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1` in the environment you launch from, or the HUD is invisible in every screenshot you take** (Windows 11 22H2 and later, and macOS before 26). It is a module-scope constant in `electron/windows.ts`, read once as the main process loads, so it cannot be turned on afterwards — you relaunch or you work blind. An installed build only gets it when you start its executable from the shell where it is set: a Start-menu, Finder or installer launch does not pass it on. The main process prints `[content-protection] OFF for the HUD window` when it took effect; if that line is missing, or the HUD is missing from your first screenshot, stop and relaunch rather than hunting a HUD you will never see. What it does and when to unset it: the HUD notes below.
- The app is single-instance through `app.requestSingleInstanceLock()`, which keys on the `userData` path. If a leftover process still holds it, a new launch quits silently (exit 0, no window) — kill leftover `electron` or `Openscreen` processes before relaunching, including a copy the installer started for you. The lock is held by the OS and dies with the process, so there is nothing to clean up on disk. A dev build and the installed `Openscreen` resolve different `userData` paths and can run side by side.
- **Dev build from a git worktree** (no `node_modules`/native binaries): junction/symlink `node_modules` from the main checkout (deps are usually identical — check `package-lock.json`), and copy the prebuilt native capture binaries from `electron/native/bin/<platform>/` (gitignored — rebuilding needs the full VS/Xcode toolchain). Then `npm run dev` works normally.
- **Those binaries are frozen at whenever someone last built them, and nothing warns you.** They are not rebuilt by `npm run dev` or `npm run build`, so a helper older than the native change you came to test will run happily and silently exercise the old code path — the recording succeeds, and the thing you wanted to see is simply absent. Before trusting any native result, date the binary against the commit and search it for a string the change introduced — from the repo root:

  ```powershell
  # the string the change introduced — absent from a stale helper
  findstr /M /C:"fragmented-mp4" electron\native\bin\win32-x64\wgc-capture.exe
  # the control — present in every helper, stale or not
  findstr /M /C:"encoder-selection" electron\native\bin\win32-x64\wgc-capture.exe
  ```

  Run **both**. Only the second tells "the binary is stale" apart from "my search is broken", and that distinction is not hypothetical: `findstr` handles binaries and ships with Windows, but Git Bash has **no `strings`**, so `strings … | grep` there returns nothing and reads as a confident *absent* for every binary you point it at. Measured against the two helpers this section is about — stale: no match, then HIT; current: HIT, HIT. A control that does not hit means you learned nothing about the binary. If it is stale, rebuild it with `npm run build:native:win` (or `:mac` / `:linux`) — that is the only thing that compiles a helper. Without the toolchain, test the CI-built artifact instead; a dev build cannot answer the question.
- **And it is the whole directory, not the one binary you came for.** `electron/native/bin/<platform>/` also holds the compositor addon, the cursor sampler, the ffmpeg DLLs it dlopens, and the STT binaries — each frozen independently at whenever someone last ran a build. Refreshing only the helper leaves a mismatched set, and a mismatched set fails like a product bug: an export died on `open_input: -22 (Invalid argument)` from `compositor.exportMulti` purely because the addon was four days older than the av\* DLLs it was built against, while `ffmpeg` on the command line opened the very same file without complaint. If you are borrowing binaries from an installed build, copy the **entire** directory and diff it by hash afterwards — the last check turned up sixteen differing files and two missing outright.

**Granting access**

- `request_access` resolves names against installed apps. A **dev build runs as `electron.exe`** (or `Electron.app`), *not* the installed `Openscreen` — grant **`electron.exe`** or the dev window stays masked in screenshots. An installed build, CI artifact included, is the other way round: grant **`Openscreen`**. Non-allowlisted windows are masked (solid rectangles); the screenshot note lists their process names to add. On Windows they are also **minimized** whenever computer-use brings an app forward, which is why Hide desktop icons needs `wgc-capture.exe` granted mid-take (see that check in the checklist).
- **Start the app before asking for it.** `electron.exe` is not an installed app, so the resolver only finds it once the process exists *and* owns a window; ask any earlier and the call fails with `doesn't match any installed or running application` — and one unresolvable name short-circuits the whole request, including the names that would have resolved. Granting `Openscreen` instead is not a workaround: it resolves to `…\programs\openscreen\openscreen.exe`, so the dev window stays masked while the grant reports success.
- **Some windows a pass needs are not OpenScreen's.** The macOS permission prompts are drawn by system processes, the Linux portal picker by the desktop's portal. Which process owns each is not recorded yet: grant the one the screenshot note names, and write it into the checklist's grant step for the next run.
- **Apple's source picker (macOS 15.2+) belongs to Control Centre, which computer-use cannot be granted.** Launch with `OPENSCREEN_MAC_SOURCE_PICKER=legacy` so the source button opens the app's own selector instead, which the agent drives; the cost is a one-time Screen Recording grant. Only the checks on Apple's picker itself are left to a human. Recipe: [Running the pass unattended on macOS](technical-documentation/testing/manual-e2e-checklist.md#running-the-pass-unattended-on-macos).

**The HUD widget** (recording controller)

- **It is invisible in screenshots by default.** The HUD (and the Notes window) call `setContentProtection(true)` so the recording controls never end up baked into a recording — the same `SetWindowDisplayAffinity` that WGC honours also hides them from *your* screenshots. The window is there, and clicks land, but you are aiming blind at a rectangle you cannot see. Set **`OPENSCREEN_DISABLE_CONTENT_PROTECTION=1`** in the app's environment to turn it off for a session; every skipped window logs a warning. Unset it before recording anything real, or the HUD ends up in the video.
- **On macOS 26+ content protection is auto-disabled, so the HUD *is* visible and screenshottable with no flag.** That OS never displays a content-protected window at all — not just absent from captures, but never painted, leaving a tray icon, a live renderer and nothing on screen (confirmed on macOS 26.5 / Electron 41.2.1). `applyContentProtection` therefore skips the call there and logs a warning per window. The native ScreenCaptureKit helper still keeps the HUD and an open Notes window out of full-display recordings through `SCContentFilter(excludingWindows:)`; ordinary OpenScreen windows remain recordable, except in a capture started from Apple's picker, which leaves out the whole app (#996). `OPENSCREEN_FORCE_CONTENT_PROTECTION=1` re-enables Electron's protection to re-test against a future Electron.
- **On Windows before 11 22H2 (build 22621) the HUD's protection is auto-disabled too, so the HUD is screenshottable with no flag, and it appears in recordings.** There Electron makes a protected window `WS_EX_LAYERED` for good, and a click-through window so styled never takes a click again: the HUD painted and dead on every launch (#1105, confirmed on Windows 10 22H2). `applyContentProtection` skips the HUD there and logs a warning; the Notes window, opaque and never click-through, keeps its protection. `OPENSCREEN_FORCE_CONTENT_PROTECTION=1` re-enables it.
- The HUD is what opens the editor (clapper icon, tooltip *Open Studio*), so without that flag a whole slice of the app is unreachable from automation: killing the app to redeploy a native addon leaves you unable to reopen a project.
- **The HUD and the editor never share the screen.** Opening the editor closes the HUD, and closing the editor, the last window, quits the app. The way back is the editor's Record mode (see the flow below).
- Frameless, transparent, always-on-top, `skipTaskbar`, centered at the **bottom of the primary display** (`createHudOverlayWindow`, 820×560 at construction, then resized to fit its content — measured 904×698 with the bar at the bottom and mostly empty reserve above it). It is **click-through** (`setIgnoreMouseEvents(ignore)`): moving the real cursor over an interactive control makes that region clickable and shows its tooltip, so `mouse_move` → screenshot → `left_click` works; a blind click on empty HUD area passes through to the desktop.
- **Only a real OS mouse move reaches the HUD — on macOS as much as on Windows.** While the window is input-transparent Chromium delivers it no pointer events at all, so the main process samples the OS cursor instead: the `hud-overlay-cursor` poll in `electron/windows.ts` reads `screen.getCursorScreenPoint()` while the HUD is click-through and pushes the window-relative point to the renderer, which hit-tests it with `elementFromPoint(…).closest("[data-hud-interactive='true']")`. One path, both platforms — there is no platform branch. **Linux is the exception** (`!enabled && !isLinuxHud` in `LaunchWindow.tsx`, where the call is a no-op), so it is the one platform where a blind click on the HUD simply lands. What the poll keys off is the OS cursor's position *relative to the window*, so a resize or re-anchor that slides the bar under a motionless pointer produces a fresh sample too. What it can never key off is synthesised input: Playwright's `.click()`, `javascript_tool`-dispatched pointer events and everything like them move no pointer at all, so they never put one on a control. They arrive *below* the OS hit-test, fire the DOM handler, and look like they worked — while the click-through path was never exercised at all. `tests/e2e/windows-native-checklist.spec.ts` does click HUD test IDs and stays green for exactly that reason; it proves renderer wiring, not reachability, and a macOS spec written the same way would prove no more. Use computer-use (`mouse_move` → `left_click`), and never conclude from a passing injected click that a user could have clicked it. (Until #385 the lift was Electron's `{ forward: true }` — a global `WH_MOUSE_LL` hook on Windows — which Windows can revoke without telling the app, leaving the HUD painted and permanently dead. The poll replaced it. The rule for you is unchanged, because both mechanisms key off the real cursor.)
- Control row (left→right): drag handle; horizontal/vertical bar toggle; **source** button (`Screen` until a source is picked, then its name); system audio; microphone; **camera**; a gear, *Device settings*, which picks the microphone and the camera and shows a level meter and a preview; cursor mode (editable or system cursor); **record**; *Open Studio* while idle, or pause, restart and cancel while recording; notes; language (the locale code, e.g. `EN`); *Hide recording bar*; *Quit OpenScreen*. Per platform: on macOS 15.2+ the source button opens Apple's system picker and the HUD hides until it closes; on macOS 13 and 14 there is no microphone; on Linux there is no source button (the portal asks when recording starts).
- Record is never disabled for want of a source. With none picked, its tooltip reads "Choose a screen or window to record", and a click opens the picker, then starts recording once a source is chosen.

**The tray icon** (notification area on Windows, menu bar on macOS, the desktop's indicator area on Linux)

- Because the HUD skips the taskbar and can be minimized/hidden, the **system-tray icon is the reliable way to refocus the app**: **a click or double-click brings back the app's window** (`showMainWindow`: the HUD, or the editor while it is open), and so does its menu's *Open*. Its icon swaps to a red dot while recording.
- **Right-click → context menu**: when idle, *Open*, *Update to <version>* (only while a background check has found one; the same click as the HUD's and the editor's blue update button), *Check for Updates* (not on a Store, Flathub, Snap or Nix install), *About OpenScreen*, *Save Diagnostics*, *Permissions…* (macOS), *Quit*; while recording, only ***Stop Recording*** (mirrors the HUD's stop). Tooltip shows `OpenScreen` or `Recording: <source>`. Use this to stop a recording if the HUD isn't reachable.

**Updates**

- **Run the update pass on every release candidate and after any change to the update path.** A build with a broken updater can only be left through that updater, so a defect here strands every user who installs it. What to run, and how to get a newer version to update to: [Updating in place](technical-documentation/testing/manual-e2e-checklist.md#updating-in-place--post-212), in the checklist.
- **It needs an installed build.** The background check and the blue update button both require `app.isPackaged`: a dev build shows neither, and that absence proves nothing. The Store package does not apply either; the Store updates it.
- **On macOS, only the RC path works:** install `rc.N`, publish `rc.N+1`. Editing `app-update.yml` inside a signed `.app`, which is how the local feed works on Windows and Linux, breaks the bundle's seal, and Squirrel then refuses the update.
- **Only the click installs.** Quitting with the button showing must install nothing. If an update installs on its own, at quit or at any other moment, that is a defect, not a feature to note.

**End-to-end flow (record → edit)**

1. On the HUD: click the **camera** toggle (the gear picks which camera), then the **source** button → pick the *Screens*/*Windows* tab → select a thumbnail → **Select**. On macOS 15.2+ the source button opens Apple's picker instead; on Linux there is no source button, and the portal's picker appears once you press record.
2. Click **record**; the HUD switches to a red stop button with a running timer, beside pause, restart and cancel (a countdown overlay may show first).
3. Stop via the HUD's red button (or tray → *Stop Recording*). The **editor window opens** in Edit mode with the screen recording, the webcam PiP and, when the cursor was recorded as editable, zooms already placed where it clicked or paused (Record mode's *Auto-zoom after recording*, on by default).
4. Exercise the feature in the editor (e.g. Full Camera: press **C** to add a segment on the timeline, scrub to see the webcam grow to fullscreen and ease back; **Ctrl+Z** / **Ctrl+Shift+Z**, or the top bar's arrows, undo/redo).
5. Capture a screenshot as proof. Clean up: quit the app (*Quit OpenScreen* on the HUD, or tray → *Quit*); for a dev build, also stop `npm run dev` and remove temporary worktree junctions.

The other way in is the editor's **Record** mode: the HUD's settings plus *Auto-zoom after recording* and *Hide desktop icons*. Its **Start recording** closes the editor and hands over to the HUD, which starts the take by itself.

**Judging the rendered picture**

- A preview screenshot is a **downscaled** view of the compositor's output (a 1920-wide render shown in a ~600px pane, then downscaled again by the screenshot). Fine detail — a corner radius, a 1° edge slope, a soft shadow — does not survive that, and squinting at it produces confident wrong conclusions. To decide anything about pixels, **export and measure**: `Export → Advanced → MP4, 1080p`, then `ffmpeg -ss <t> -i out.mp4 -frames:v 1 -c:v ppm frame.ppm` and walk the raw bytes (a P6 PPM is a 15-line parser) for the exact edges. That is what settled a "the tilt is truncated" report: measured right edge 1539 px against a computed corner at 1540 — no clipping at all, the real defect was elsewhere.
- In a source checkout, ffmpeg lives at `crates/thirdparty/ffmpeg-*/bin/ffmpeg.exe` (also needed on `PATH` for the compositor addon to load). Measuring a CI artifact's export needs any `ffmpeg`/`ffprobe`, not this one.

## PR & commit conventions

- Branch from `main`; never push to it directly.
- Commit messages: short imperative summary, optional body. Recent style mixes conventional-ish prefixes (`ci:`, `chore:`, `fix:`) with plain messages — either is fine, just be consistent within a PR.
- **PR titles must follow Conventional Commits** (`feat:`, `fix:`, `chore:`, `refactor:`, `perf:`, `docs:`, `test:`, `build:`, `ci:`, `style:`, `revert:`). Enforced by the `semantic-pr` job in `ci.yml`. This feeds GitHub's auto-generated release notes with clean categories.
- Open PR via `gh pr create` once CI is green.
- PR template is in `.github/pull_request_template.md`.

## Release flow

Two `workflow_dispatch` workflows: cut an RC, then promote it to stable. **Full operational guide, branch contract, cherry-pick rules, and manual fallback: `technical-documentation/engineering/release-and-secrets.md`.** Read it before touching a release.

The one rule to know before you merge anything: **there is one release branch per stable version** (`release/vX.Y.Z`), created at rc.1 and **frozen** until promote. Only cherry-picked bugfixes land on it, so anything merged to `main` after the cut ships in the *next* cycle, not the one in flight.

## Security

- Never commit secrets. `.env.example` exists; real `.env` is gitignored.
- `macos.entitlements` controls macOS permissions — review when touching native recorder.
- Native helpers run with elevated privileges on user systems; treat code in `electron/*-helper/` as security-sensitive.

## Specialized notes

- **Native capture is platform-fragile**: macOS uses ScreenCaptureKit (Swift), Windows uses WGC (C++/Win32). CI unit-tests the Swift capture core, builds both macOS helpers and checks the compositor on macOS, Windows and Linux. These checks do not exercise real capture, permissions or devices; manual smoke tests on the affected platforms are still required for native changes. See [CI coverage](technical-documentation/engineering/ci-workflows.md#tier-1-application-and-documentation-ci).
- **Rendering is native**: the Rust compositor in `crates/compositor/` renders the editor preview and every export, MP4 and GIF. It runs on Direct3D 11 on Windows, Metal on macOS and wgpu on Linux, with a CPU fallback on Windows and Linux. The renderer only paints the preview frames it pulls onto a `<canvas>`. Details: `technical-documentation/README.md`, then `architecture/native-compositor.md`.
- **i18n**: 18 locales in `src/i18n/locales/<locale>/` (e.g. `src/i18n/locales/en/settings.json`). The `i18n:check` script validates them — run it after touching translation files.
- **Website i18n** is separate: 8 locales under `website/i18n/`. After changing an English doc, page or `<Translate>` string in `website/`, follow `website/i18n/TRANSLATING.md` ("Keeping translations up to date"); `npm run i18n:check` in `website/` lists what is behind.
- **Build pipeline**: `npm run build` is full electron-builder. For iterating on renderer only, use `npm run build-vite` (Vite + tsc, no packaging).
- **Spec-Driven 3-OS UI Parity (`ui-spec` SSOT)**: To prevent UI drift across the three native apps (Windows Direct2D, macOS SwiftUI, Linux GTK4), every user-facing surface and control is declared first in `crates/openscreen-app/src/ui_spec.rs`. For any new UI feature or parity fix:
  1. Update `crates/openscreen-app/src/ui_spec.rs` first (add new canonical control IDs or remove closed entries from `known_ui_parity_gaps()`).
  2. Run `node scripts/generate-ui-spec.mjs` to regenerate `technical-documentation/ui-spec/ui-spec.json` and the interactive clickable HTML guideline (`technical-documentation/ui-spec/index.html`) for fast UX review before coding native views.
  3. Wire the controls on all required platforms (`crates/openscreen-win`, `native/macos/OpenScreenApp`, `native/linux/openscreen-linux`) and update their parity tests (`ui_spec_parity.rs`, `UiSpecParityTests.swift`, `ui_parity.rs`).
  4. Verify `node scripts/generate-ui-spec.mjs --check` plus the platform parity tests pass — CI rejects untracked missing controls, stale `known_gaps`, or undeclared IDs.
- **Product constraints**: the project is free forever and explicitly "not production-grade". Don't add paywalls, premium tiers, or logic that gates a feature on who the user is, and don't add upsell language to the README or UI copy. This is a hard constraint, not a judgement call. (A flag that hides an unfinished capture backend is fine — it gates on readiness, not on the user.)

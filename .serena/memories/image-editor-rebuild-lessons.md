# Image editor rebuild — repo lessons (openscreen-mo8)

Lessons learned while rebuilding the screenshot image editor
(`src/components/screenshot/editor/`) on `feat/openscreen-mo8-image-editor`.
Recorded 2026-12-07; commit with the PR per AGENTS.md rule 8.

## Browser tests (`*.browser.test.ts(x)`)

- They run only under `npx vitest --config vitest.browser.config.ts --run <path>`
  (real headless Chromium, fixed port 51204). The default Node config excludes them.
- Infrastructure: devDeps `@vitest/browser` + `@vitest/browser-playwright` and
  Playwright Chromium. Upstream had dropped them; they were re-added on 2026-12-07.
- After ANY dependency change, a stale `node_modules/.vite` produces
  "Invalid hook call / Cannot read properties of null (reading 'useState')" and a
  `<vite-error-overlay />` that silently covers the page and fails every click in
  the suite. Fix: `rm -rf node_modules/.vite` and rerun; the first run after may
  re-optimize deps mid-suite ("Vite unexpectedly reloaded a test").
- A single broken import anywhere in a browser test's graph (e.g. a test still
  importing a deleted module) poisons the WHOLE browser suite through the error
  overlay — fix that first before debugging the "failing" tests.

## Konva 10.12 facts

- A transformer-driven drag on a node inside a scaled layer moves the node by
  `delta / scale` in layer space (probed, not guessed).
- `setTool` clears `selectedObjectId` in the session, so "place the text, then
  switch back to select" must call `setTool` BEFORE `addObject`, never after.
- Konva filters render only from a cache; `layer.clone()` does not copy runtime
  caches, so `io/codecs.exportImageCanvas` rebuilds caches on the detached layer.

## Window / menu wiring

- `electron/main.ts isEditorWindow` decides which window receives the File menu's
  project actions (Ctrl+S etc.). It must match `windowType=screenshot` EXACTLY —
  a naive `includes("windowType=screenshot")` also matches `screenshot-region`,
  the region-selection overlay, which must never receive menu saves.
- The screenshot window is created on demand via IPC
  `{domain: "screenshot", action: "openWindow"}`; it is prewarmed only when not
  HEADLESS. In e2e, launch it by invoking the bridge from the launch page — the
  old `launch-screenshot-button` does not exist in the current UI.
- Running `tests/e2e/screenshot-editor.spec.ts` needs `npm run build-vite`
  (dist/ + dist-electron/); electron-builder packaging is NOT required.

## Environment

- Drive C: is nearly full (~7 GB free). `npm run build-vite` works; avoid full
  `npm run build` (electron-builder) unless packaging is actually needed.
- `npx tsc -p tsconfig.test.json --noEmit` has 40 pre-existing errors in test
  files unrelated to the editor (baseline was 41 on `internal-on-2.4.0`).

## Document clipboard vs the app Edit menu (mo8.9)

- The application Edit menu's cut/copy/paste/selectAll were roles. On Windows/Linux
  a renderer keydown's `preventDefault()` suppresses their accelerators, but on
  macOS AppKit matches the accelerator BEFORE the keydown, so roles would swallow
  Cmd+C/X/V/A in the screenshot window forever — same shape as the Cmd+Z bug
  (#433). Fix: the four items are now plain items dispatching
  `routeEditorClipboard` (edit-menu.ts): non-editor windows get the exact
  `webContents.cut/copy/paste/selectAll()` the roles ran; editor windows get an
  IPC channel; preload (`listenMenuClipboard`) forwards back to
  `menu-clipboard-native` IPC when `document.activeElement` is a text field, so
  text editing keeps its clipboard everywhere. Any NEW editor command that the
  app menu also accelerates must follow this routing, not rely on the keydown.
- Selection pixel ops that touch the bitmap must go through
  `EditorSession.editSelectionPixels` (rasterize → edit Pixels → replaceBitmap),
  which keeps the regions chosen. `moveSelectionPixels` moved twice in the stage
  until it grew `{ keepSelections: true }`: the drag already moves the outlines
  live via `moveSelections` (view-only), so the commit must move pixels only.

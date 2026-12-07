# Screenshot capture and image editing

Open the camera button on the recorder HUD, or **File → Screenshot & image editor** (`Ctrl/Cmd+Shift+P` while OpenScreen is focused). Click **Capture region**, drag a rectangle over the desktop, and release to edit only that region. Dragging in either direction works; **Esc** cancels. If a screen is selected, region capture uses that display; otherwise it uses the display nearest the pointer. A region stays within one display.

To capture a complete screen or another app's window, select its thumbnail and use **Capture & edit**. OpenScreen temporarily hides its own visible windows during capture and region selection, then restores them after completion, cancellation or failure. Existing PNG/JPEG/WEBP/BMP/GIF/TIFF files can also be opened (**Open image**; multi-select opens each as a tab).

The dedicated image workspace leaves the video editor and its project intact. Everything runs locally.

## The editor, in FastStone Capture 11.3's image

The editor follows FastStone Capture 11.3's image editing surface. The parity inventory lives in `specs/openscreen-mo8-image-editor/features.csv` (columns: FastStone has it / OpenScreen clone status / source note). What shipped:

- **Selection**: rectangle, ellipse, click-built polygon, freehand; Shift adds a region; arrows move, Shift+arrows resize, Ctrl+D clears. Dragging inside moves the chosen pixels, Ctrl+drag moves a copy, Alt+drag moves the outline only. Cut/copy/paste (`Ctrl+X/C/V`), select all (`Ctrl+A`), delete, fill with the working colour, save just the chosen part (`Shift+S`).
- **Draw objects** (all re-editable until export, four-way paint order, delete): pencil, arrow (head styles none/one/both), ellipse, polygon, polyline, L-line, bracket, text in four box shapes (square, rounded, oval, callout with tail) with optional border, text along an arc, rectangle, blur/mosaic, opaque redaction, image insert, rectangle and line highlighters that blur underneath, auto-incrementing number badges, letter stamps, emoji, text and picture watermarks (opacity), magnifier lens.
- **Pixel paint**: brush, eraser, flood fill (shapes and text reuse the draw tools; there is no separate Paint window).
- **Colour and effects** (`Color`/`Effect` menus), over the whole image or the chosen pixels: brightness, contrast, exposure, saturation, colour count, colour reduction; sharpen, blur, invert, grayscale, sepia. `B` softens the selection (blur or mosaic by strength), `O` spotlights it, `Ctrl+T` clears a background colour past a tolerance with optional anti-aliasing.
- **Transforms**: crop (`X`/`Enter`), resize (`Ctrl+R`, px or percent with aspect lock), rotate 90/180/270, flips, arbitrary-angle rotation on a growing canvas, canvas size with a nine-way anchor and clear or filled margins.
- **Edges** (`G`): frame, drop shadow, torn edge, fade edge.
- **Tabs**: several images at once, unsaved dots, `Alt+←/→/Home/End`, `Alt+1..9`, `Alt+A`, `Tab`/`Q` cycles, `Ctrl+Shift+S` saves every changed tab, `Ctrl+H` combines chosen tabs side by side or stacked into a new tab, `Ctrl+G` merges chosen tabs into one PDF (one page per picture, `pdf-lib`).
- **Output**: save as PNG/JPEG/WEBP/BMP/GIF/TIFF with a JPEG/WEBP quality control; copy whole or chosen part; print whole or chosen part through the system dialog (`Ctrl+P`).
- **Workspaces** (opt-in in settings): a named bar above the tabs, switch by click or `Ctrl+n`/`Ctrl+←/→`/`Ctrl+Tab`, drag a tab onto a workspace (or use its right-click menu) to send it, star one, `Shift+W` opens the default folder, `Ctrl+F12` opens the settings.

Undo (`Ctrl+Z`) and redo (`Ctrl+Shift+Z`/`Ctrl+Y`) cover every operation above; a whole drag folds into one step. Zoom keys: `0` fit, `1`/`Space`/`/` 100%, `2`–`9` 200–900%, `+`/`−` step, `Z` fills the window with the chosen rectangle, right-drag pans, and the wheel zooms or scrolls by the stored preference.

## Open source integration

- [Konva](https://github.com/konvajs/konva), pinned to `10.5.0`, MIT: canvas rendering and image export.
- [react-konva](https://github.com/konvajs/react-konva), pinned to `18.2.16`, MIT: React 18 bindings. The React 19 adapter is not used.
- [omggif](https://github.com/deanm/omggif), MIT: GIF89a encoding (the renderer's canvas cannot encode GIF).
- [pdf-lib](https://github.com/Hopding/pdf-lib), MIT: PDF assembly for `Ctrl+G`.
- License texts are included under `public/licenses/` and ship with the renderer assets.

BMP and TIFF encoders are written in `src/components/screenshot/editor/io/` (32-bit BMP, baseline uncompressed RGBA TIFF) rather than pulled from npm; `utif` was tried and dropped because its prebundled browser build returned empty output.

## Architecture

- `src/components/screenshot/ScreenshotWorkspace.tsx`: capture source picker, tabs and workspaces, settings and combine/PDF dialogs, native I/O integration.
- `src/components/screenshot/ScreenshotRegionOverlay.tsx`: frozen-screen rectangle selection before editing.
- `src/components/screenshot/ScreenshotEditor.tsx`: one mounted editor per tab (hidden tabs stay alive so their stages can export), clipboard/print/save wiring.
- `src/components/screenshot/editor/`: the editor itself —
  - `model/`: document types, geometry (crop/rotate/flip/scale object maths), history, selection shapes;
  - `pixel/`: per-pixel ops (selection masks, colour turns, effects, region soften/spotlight/transparent background, edge effects, paint stamps, transforms);
  - `session/EditorSession.ts`: one image's undo history, bitmap store, and every command the editor offers;
  - `render/EditorStage.tsx` + `ObjectShape.tsx`: the Konva stage, gestures, and object rendering;
  - `shortcuts/shortcutMap.ts`: the whole key map in one table;
  - `ui/`: shell, menus, tool option bar, transform/colour dialogs;
  - `io/`: codecs (PNG/JPEG via canvas), BMP/TIFF/GIF encoders.
- `src/native/contracts.ts` and `src/native/client.ts`: typed screenshot domain on the existing native bridge (capture, open/save/pick, clipboard, print, directory pick).
- `electron/native-bridge/services/screenshotService.ts`: capture, validated import/export, clipboard, print window, dialogs, default-folder plumbing from the stored preferences.
- `electron/windows.ts`: independent reusable screenshot window.

Screen images request the display's physical pixel dimensions including its scale factor. Region selection sends normalized coordinates through the native bridge; the main process crops the captured image at its original pixel resolution. Electron controls the actual image resolution returned by the OS for window thumbnails; the editor reports and exports those actual dimensions. Exports always use image pixel coordinates, never the preview's zoom.

## Verification

The automated layers that run on every change:

- `npx tsc --noEmit` and `npx tsc -p tsconfig.test.json --noEmit` (CI job "Typecheck (tests)").
- `npx vitest --run src/components/screenshot electron` — node unit suites (geometry maths, pixel ops, shortcut table, native services, menu routing).
- `npx vitest --run --config vitest.browser.config.ts src/components/screenshot` — real-Chromium browser suites driving the mounted stage: selection gestures pixel-by-pixel, object properties, tab/session behaviour, encoder outputs (BMP header and pixels, GIF89a magic, TIFF IFD round-trip).
- `npm run i18n:check` — all 16 locales carry the editor namespace fully (translated, not placeholder English).
- `npm run test:e2e` — `tests/e2e/screenshot-editor.spec.ts` covers the Electron import → edit → undo → save → copy → crop → rotate → quit-guard flow at the original resolution.

What automation cannot reach — real capture hardware, real devices, the tray, the print dialog — is the computer-use manual pass described in `technical-documentation/testing/manual-e2e-checklist.md`. It is a release gate, not a formality: record → edit → save / PDF / print on each affected platform, results appended to that checklist's log.

## Known gaps (could-tier, awaiting the approver)

Mouse-pointer insert, clone tool, oil-paint/sketch/reflection effects, automatic edge/watermark on new captures, PCX/TGA, and the smaller items named in `features.csv` (line spacing on text, `Alt+wheel` tab switch, move/copy all tabs, a separate Paint window). The `could` rows stay `no` until the approver asks for them.

# OCR architecture

How screenshot OCR works in OpenScreen, and where the design comes from: a
reverse-engineering pass (REA) over Windows Snipping Tool 11.2608.41.0
(`Microsoft.ScreenSketch`) to learn how Microsoft's recognizer is built, then
an open re-implementation of the same shape.

## Snipping Tool reference (observed, not copied)

Target inspected on 2026-10-27:
`C:\Program Files\WindowsApps\Microsoft.ScreenSketch_11.2608.41.0_x64__8wekyb3d8bbwe`
(sha-256 of `oneocr.dll`: `b94f97ae4f02fbdc01b4fd09054d622e14997c0978c52b747704519b26ea94d2`).

- **Engine**: `SnippingTool/oneocr.dll` (40 MB) exposes a 66-symbol C API — a
  pipeline of `CreateOcrPipeline` / `CreateOcrProcessOptions` /
  `RunOcrPipeline` plus accessors `GetOcrLine*`, `GetOcrWord*`,
  `GetOcrWordConfidence`, and a document tier (`AnalyzeOcrDocument`,
  `GetOcrDocumentTable*` for tables/checkboxes/barcodes/formulas). The WinRT
  layer the XAML app calls (`SnippingToolAI.winmd`) is a thin wrapper:
  `TextRecognizer.IsTextRecognizerReady`, `PreWarmAsync`,
  `RunTextRecognitionAsync` over `ITextRecognitionLine { Text, BoundingBox,
  Words }`.
- **Runtime**: `oneocr.dll` imports `onnxruntime.dll` (by ordinal) and CNG
  crypto (`bcrypt.dll`: `BCryptDecrypt`, `BCryptGenerateSymmetricKey`, hash
  functions). `oneocr.onemodel` (58 MB) is an encrypted ONNX model pack with an
  8-byte header (`d0 5a …`) followed by high-entropy bytes; embedded strings
  (`onemodel`, `Model_QDQ`, `_epctxt.onnx`, `OCR_NPU_CACHE_DIR`) show the pack
  is decrypted/unpacked to ONNX at load time. Execution providers cover CPU,
  NPU, TensorRT and CUDA (`ONEOCR_ORT_TRT_*`, `com.microsoft.oneocr`).
- **Model zoo** (from the embedded `oneocr.proto` descriptor): text detection
  (`RELATION_RCNN_RPN` / `DQDETR`) that also emits checkboxes, barcodes and
  math regions; script/handwritten/font classifiers; a WFST lattice recognizer
  (`LATMBR`/`ARGMAX_WORD`) with language-model paths and beam options; and
  `CustomScenarioProto` for domain-tuned FST/LM bundles.
- **Process model**: everything runs in-process (no local HTTP hop), models are
  bundled with the app, and the recognizer is pre-warmed so the first "Text
  actions" click is fast.

OpenScreen cannot ship Microsoft's weights, but the *shape* transfers: one
warm, bundled, in-process ONNX pipeline producing line boxes + confidence.

## OpenScreen implementation

```
ScreenshotOcrService (electron/native-bridge/services/screenshotOcrService.ts)
│  provider chain: onnx-local → tesseract-local → paddleocr-local
│
├─ LocalOnnxOcrEngine   (onnxOcrEngine.ts)          ← primary, Snipping-Tool-shaped
│    det.onnx  PP-OCRv4 DBNet detector  (language-agnostic)
│    cls.onnx  180° orientation classifier
│    rec.onnx  PP-OCRv6 medium recognizer fine-tuned for Vietnamese
│    dict.txt  242-char CTC dictionary (full NFC Vietnamese coverage)
│    In-process onnxruntime-node sessions, prewarm()/isReady(), serialized queue,
│    DB postprocess (threshold → connected components → unclip), CTC greedy decode
│
├─ LocalTesseractOcrEngine (tesseractOcrEngine.ts)  ← secondary when ONNX unavailable
│
└─ Bundled PaddleOCR service (:8866, tools/ocr/)    ← optional last fallback
```

### Why a Vietnamese-specific recognizer

Stock PP-OCR ONNX recognizers cannot output Vietnamese properly:

- `ch_PP-OCRv4_rec` dictionary: 13,245 chars, only 9 of them Vietnamese-like
  (pinyin leftovers). Measured output: `chào` → `chao`, `tiếng` → `tiéng`.
- The PP-OCR *latin* dictionaries (v3: 185 chars, v5: 836 chars) include
  `ĂăĐđƠơƯư` and single-diacritic vowels but **no two-tier characters**
  (`ế ề ể ễ ệ, ắ…ặ, ố…ộ, ớ…ợ, ứ…ự, ỉ ị ỶỸỴ…`) — 36 of 108 Vietnamese letters
  covered. CTC can only emit dictionary characters, so stacked diacritics are
  unreachable by construction.

`rec.onnx` is a `paddle2onnx` conversion of
[`tieubaoca/pp-ocrv6-medium-rec-vietnamese`](https://huggingface.co/tieubaoca/pp-ocrv6-medium-rec-vietnamese)
(242-char dictionary, 74 Vietnamese-specific chars including all two-tier
forms). Validation against a rendered Vietnamese fixture (Paddle runtime as
ground truth): the ONNX output matches the Paddle output frame-for-frame
(argmax agreement 1.0) and reads e.g.
`Tổng tiền: 1.250.000 VNĐ (đã gồm VAT)` exactly.

### Fallback semantics

- Chain: **tesseract-local → onnx-local → paddleocr-local → windows-media-ocr**.
  Measured on a real 2048×1280 UI screenshot (ZCode, dark theme, Vietnamese),
  the Vietnamese Tesseract bundle produced the cleanest text while the ONNX
  pipeline fragmented icon regions and took 12 s — so Tesseract leads. The
  ONNX engine stays in the chain: its DBNet detector has far higher recall on
  complex layouts, and an **empty ONNX result is trusted** (blank capture) and
  stops the chain from whichever slot it ran in.
- ONNX models absent or `onnxruntime-node` uninstalled → typed
  `OnnxOcrUnavailableError` → the chain continues unchanged.
- `windows-media-ocr` (the `WindowsMediaOcrEngine` bridge to the documented
  `Windows.Media.Ocr` WinRT API) runs on Windows only, wired in
  `electron/ipc/nativeBridge.ts` so tests never spawn system processes. Its
  recognizer languages follow the installed OS language packs: a machine
  without the Vietnamese pack recognizes Vietnamese text through the en-US
  model and mangles every tone mark, while English comes out exact.
- The block contract (`src/native/contracts.ts` `ScreenshotOcrResult`) is
  unchanged apart from the new provider ids, so `OcrTextOverlay` needs no
  changes.

### Measured quality (2026-10-28, CPU-only, rendered-text fixtures)

CER over full-image text (`tools/ocr/compare-engines.ts`; lower is better).
Rendered fixtures flatter Tesseract — its `vie` LSTM is strong on crisp
glyphs; real anti-aliased UI screenshots typically favor det+rec pipelines,
which is why ONNX stays primary.

| Fixture | onnx-local | windows-media-ocr (en-US pack) | tesseract vie+eng |
| --- | --- | --- | --- |
| `vi-screenshot` (Arial 28, light) | **6.9%** | 18.9% | 0.6% |
| `dark_small` (Segoe 15, dark UI) | **8.7%** | 21.4% | 0.0% |
| `vi_small` (Segoe 13, light) | **13.2%** | 21.9% | 0.7% |
| `english_ui` (Segoe 16, English) | 19.5% | **0.0%** | 0.6% |

Takeaways:

- On Vietnamese, the bundled ONNX pipeline clearly beats the Windows bridge
  without a vi language pack (no tone-mark mangling: `hệ thống` stays
  `hệ thống` instead of `he thöng`).
- With the vi pack installed, `Windows.Media.Ocr` improves substantially —
  the bridge automatically uses it (`TryCreateFromUserProfileLanguages`), so
  the last-resort slot gets better on machines that have it.
- The vi-trained recognizer is weaker on English UI punctuation (`>` → `5`),
  which the Windows bridge covers on en machines; the chain order reflects
  OpenScreen's Vietnamese-first usage.

### Measured on a real screenshot (2026-10-28)

A real 2048×1280 capture of the dark-themed ZCode desktop app (Vietnamese UI,
small 12–14px text, icon sidebar) qualitatively confirms the ordering:

- **tesseract vie+eng (6 s)**: cleanest — `Clone OpenScreen từ Gitea và thêm
  OCR`, `Giới hạn của lần test này`, full-paragraph body text with correct
  tone marks; some icon-glyph noise at the top.
- **windows-media-ocr en-US (0.9 s)**: perfectly structured lines and exact
  ASCII (`Task list`, `SSH debug 502 lỗi image stora` is even close) but every
  Vietnamese diacritic mangled (`tir Gitea vå thém`, `Gidi han cüa län test
  nåy`).
- **onnx-local (12 s)**: correct tone marks where it reads (`từ`, `đều`,
  `màn hình`) but noisy — icon regions hallucinate fragments (`TH N.`),
  occasional doubling (`chuụp`, `sessioan`), and it is the slowest by far on
  dense screenshots.

This is why the chain leads with Tesseract for now; per-engine selection is
one option object away if a future measurement says otherwise.

### Model distribution

- `scripts/fetch-onnx-ocr-models.mjs` (idempotent, wired into
  `scripts/before-pack.cjs`) downloads the four files into `onnx-ocr-assets/`,
  gitignored, packaged as `resources/onnx-ocr-models/` (Windows/macOS/Linux).
- Primary source: Gitea release
  [`onnx-ocr-models-v1`](https://gittea.softs.business/sso-admin/openscreen/releases/tag/onnx-ocr-models-v1).
  The repo is private, so the script authenticates with `OPENSCREEN_RELEASES_TOKEN`
  or `GITEA_TOKEN`, falling back to git's credential store for the host;
  HTML login pages (HTTP 200) are detected and rejected.
- `det.onnx` additionally falls back to RapidAI's HuggingFace mirror.
- Override the lookup with `OPENSCREEN_ONNX_OCR_MODELS=/path/to/dir`.

### Performance notes

Measured on the integration fixture (900×240 PNG, 4 text lines, CPU only):
full pipeline ≈ 2 s cold including session creation; sessions are cached for
the process lifetime (`prewarm()` mirrors Snipping Tool's `PreWarmAsync`).
The detector caps its working image at 2000 px on the long side and rounds to
multiples of 32, mirroring RapidOCR's `limit_side_len`/`max_side_len`.

### Known gaps vs Snipping Tool

- No word-level boxes yet (line-level only, matching the UI contract);
  Snipping Tool exposes word boxes + confidences via `GetOcrWord*`.
- No table/checkbox/barcode/formula heads (`AnalyzeOcrDocument` equivalents).
- No 90°/270° orientation handling (only the 180° classifier), no WFST
  language-model rescoring, no NPU/TensorRT EPs (CPU only for now).

### Running the comparison yourself

```bash
npx esbuild tools/ocr/compare-engines.ts --bundle --platform=node \
  --format=esm --outfile=tools/ocr/compare-engines.mjs \
  --alias:electron=./tools/ocr/mock-electron.cjs \
  --external:onnxruntime-node --external:tesseract.js \
  --banner:js="import { createRequire as __createRequire } from 'node:module'; const require = __createRequire(import.meta.url);"
node tools/ocr/compare-engines.mjs <dir-with-samples-and-gt_*.json>
```

## Building the Windows release

See [building-windows.md](building-windows.md) — includes the MAX_PATH (PyInstaller + paddle headers) workaround.

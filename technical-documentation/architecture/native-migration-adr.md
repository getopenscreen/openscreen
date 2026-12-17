# Native Migration ADR — `openscreen-core` & Zero-Copy Native Shells

This Architecture Decision Record (ADR) locks the target architecture, FFI boundaries, GPU surface contract, UI quality invariants, AI evaluation harness, and credential migration plan for transitioning OpenScreen from Electron + React + TypeScript to fully native per-platform applications backed by a shared Rust core (`crates/openscreen-core`).

It builds directly on [overview.md](overview.md), [document-model.md](document-model.md), [timeline-model.md](timeline-model.md), [native-compositor.md](native-compositor.md), [preview.md](preview.md), and [decisions.md](decisions.md).

---

## 1. Status & Locked Decisions

**Status:** Accepted (Phase 0 foundation).

| Concern | Locked Decision | Rationale |
|---|---|---|
| **Core philosophy** | Full native, zero-copy GPU preview & export everywhere; no XAML islands, no WebView/Electron shell, no CPU frame readback on the preview path. | Full control over 3D tilt, WGSL shader effects (`shader_fx`), high-DPI crispness, instant launch, and single-engine parity between preview and export. |
| **Shared core** | `crates/openscreen-core` (Rust) owns the `AxcutDocument` v9 SSOT, migrations, `timelineMap` coordinate math, scene builder, audio/video playback & export orchestration, capture coordination, STT pipeline, AI agent loop, MCP servers (HTTP + stdio), and headless CLI. | Eliminates the current TS ↔ Rust duplication (`src/lib/ai-edition/` vs `crates/compositor/src/scene.rs`) and removes JSON/IPC serialization across the preview hot path. |
| **Windows UI (pilot platform)** | **Win32 + DirectComposition (`IDCompositionDevice`) + Direct2D + DirectWrite**, targeting **Rust (`windows-rs`)** for zero-FFI sharing of `ID3D11Device` / `IDXGISwapChain1` with `crates/compositor` (keeping `openscreen-core` ABI-clean in case C++20 is preferred before Phase 4). | Zero airspace issues, sub-millisecond composition with `IDCompositionVisual`, direct `ID3D11Device` sharing, full control over click-through HUD (`WS_EX_TRANSPARENT`) and `SetWindowDisplayAffinity`. |
| **macOS UI** | **Swift + AppKit / SwiftUI + Metal (`CAMetalLayer` zero-copy)** consuming `openscreen-core` through a **pure C-ABI (`cbindgen`)** (`openscreen_core.h`) without UniFFI. | Thin, deterministic ABI for high-frequency render/scrub calls and opaque surface handles; native `NSWindow` control for multi-Space HUD and ScreenCaptureKit exclusion (`SCContentFilter`). |
| **Linux UI** | **GTK4 + Libadwaita in Rust (`gtk4-rs`)** + **Vulkan / DMA-BUF zero-copy** (zero FFI). | Native Rust integration with `openscreen-core`, first-class Wayland/X11 & `xdg-desktop-portal` support via `ashpd`, zero marshalling overhead. |
| **AI evaluation workbench** | **Option B**: retire the TypeScript `workbench/` dependency for native builds; build a pure-Rust headless evaluation harness inside the `openscreen-core` workspace preserving the dual-axis `min(behaviour, dsl)` gate. | Avoids maintaining a Node/Vitest bridge forever and exercises the actual Rust agent loop, tool schemas, and `document`/`timeline` mutators directly. |
| **Credential migration** | **One-shot migration assistant** from Electron `safeStorage` (`llm-credentials.enc`, `mcp-token.enc`) into OS-native credential stores (`Windows Credential Manager`, `macOS Keychain`, `Linux Secret Service`). | Preserves existing users' provider keys and MCP bearer tokens transparently on first launch of the native build. |

---

## 2. Zero-Copy GPU Surface Contract (Cross-Platform)

In the Electron architecture ([preview.md](preview.md)), `crates/compositor/src/live.rs` renders offscreen and either copies RGBA8 buffers over IPC (macOS/Linux) or transfers NT handles through Chromium's `sharedTexture` API (Windows). In the native architecture, the UI hosts an OS-native composition surface directly inside the editor viewport, and `crates/compositor` renders straight into that surface's swapchain/drawable.

### 2.1 Abstract Surface Descriptor

```text
openscreen_core::ffi_abi::OsGpuSurfaceDesc
├── backend: OsGpuBackend { D3D11 | Metal | VulkanDmabuf }
├── width: u32, height: u32, scale_factor: f32
└── native_handle: *mut c_void
    ├── Windows (D3D11): IDXGISwapChain1* (bound to IDCompositionVisual) or HWND
    ├── macOS (Metal):   CAMetalLayer* (from MTKView / NSView.layer)
    └── Linux (Vulkan):  DMA-BUF fd + modifier / Vulkan external image or VkSurfaceKHR
```

### 2.2 Per-Platform Binding Rules

1. **Windows (`ID3D11Device` + `IDCompositionDevice`)**:
   - One `ID3D11Device` (Feature Level 11_1, `D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT`, `ID3D10Multithread::SetMultithreadProtected(TRUE)`) is shared by:
     1. FFmpeg `D3D11VA` hardware decode,
     2. `crates/compositor` HLSL shaders & `shader_fx` passes,
     3. Direct2D (`ID2D1Device` / `ID2D1DeviceContext`) for custom UI & vector overlays,
     4. `IDXGIFactory2::CreateSwapChainForComposition` (`DXGI_FORMAT_B8G8R8A8_UNORM`, `DXGI_SWAP_EFFECT_FLIP_DISCARD`, 2–3 buffers).
   - The swapchain is attached to an `IDCompositionVisual` inside the editor's `IDCompositionDevice` visual tree. Interactive editor overlays (zoom focus reticle, annotation handles, crop/mask gimbal, webcam PiP drag hitbox) live in a sibling `IDCompositionVisual` rendered with Direct2D above the video visual — zero HWND airspace, zero readback, exact DPI alignment.

2. **macOS (`MTLDevice` + `CAMetalLayer`)**:
   - The Swift/AppKit viewport `NSView` owns a `CAMetalLayer` configured with `pixelFormat = .bgra8Unorm`, `framebufferOnly = false` (when `shader_fx` reads back or blends), and `presentsWithTransaction = false` during playback.
   - `openscreen-core` borrows the `CAMetalLayer*` (and optionally shares `MTLDevice*`), decodes via VideoToolbox into `CVPixelBuffer` (`IOSurface`-backed), binds zero-copy `MTLTexture` via `CVMetalTextureCache`, runs MSL passes, and presents onto `nextDrawable()`.
   - Overlays render in SwiftUI / `CALayer` siblings above the `CAMetalLayer` at native Retina backing scale.

3. **Linux (`wgpu` / Vulkan + DMA-BUF)**:
   - The Vulkan backend (`d3d_linux.rs`, already opening `VkDevice` with external memory extensions) exports composed frames as DMA-BUF file descriptors (`VK_KHR_external_memory_fd` + DRM format modifiers).
   - The GTK4 viewport wraps each exported DMA-BUF in a `GdkDmabufTexture` (via `GdkDmabufTextureBuilder`) pushed to a `GtkPicture` / `GtkGraphicsOffload` widget for zero-copy compositor scanout under Wayland and X11. If DMA-BUF export is unavailable (e.g., software Lavapipe), it falls back to a `GdkMemoryTexture` upload on the same widget contract.

### 2.3 Live Audio Master Clock (Prerequisite for Removing Chromium)

Currently `crates/compositor/src/live.rs` is video-only; Chromium's hidden `<video>`/`<audio>` elements (`dropVideoTrack` + `wallClock.ts`) play audio and act as the transport clock. Before retiring Electron, `openscreen-core` must introduce a real-time audio playback engine (WASAPI / CoreAudio / PipeWire) driven by the same `timeline_walk` / `resolve_playback_segments` clock, handling `trimRanges`, `speedRanges` (`atempo`/resampling), `audioTracks[]`, and `clickSound`.

---

## 3. Pure C-ABI (`cbindgen`) Boundary for macOS / Swift

Rather than adding UniFFI codegen layers, macOS Swift consumes `openscreen-core` through a minimal, stable C99 header (`openscreen_core.h`) generated by `cbindgen` from `crates/openscreen-core/src/ffi_abi.rs`.

### 3.1 ABI Design Rules

1. **Opaque handles**: `OsEngine*`, `OsDocument*`, `OsViewport*` — Swift wraps them in ARC classes whose `deinit` calls `os_*_destroy`.
2. **Explicit ownership & UTF-8 strings**:
   - Strings crossing Rust → Swift use `OsOwnedStr { ptr: *mut c_char, len: usize }` freed via `os_str_free(OsOwnedStr)`.
   - Bytes crossing Rust → Swift use `OsOwnedBytes { ptr: *mut u8, len: usize, cap: usize }` freed via `os_bytes_free(OsOwnedBytes)`.
   - Inputs from Swift → Rust are borrowed `(*const c_char, usize)` slices valid only for the duration of the call.
3. **Uniform error envelope**: `OsStatus { code: OsStatusCode, message: OsOwnedStr }` where `code == 0` is `OK` and non-zero codes map to `InvalidArgument`, `SchemaMismatch`, `IoError`, `NotFound`, `Cancelled`, `Internal`.
4. **High-frequency vs coarse boundaries**:
   - **Coarse mutations / queries** (document load/save, undo/redo, timeline edits, agent chat stream, export): pass typed C structs or compact JSON payloads + `extern "C" fn(*const c_void, *const OsEvent)` callbacks with `user_data`.
   - **Hot-path viewport control** (`os_viewport_set_rect`, `os_viewport_present_time`, `os_viewport_set_playing`, `os_viewport_attach_surface`): direct scalar C calls, zero JSON parsing per frame.
5. **Reentrancy & thread safety**: `OsEngine` is `Send + Sync` internally; callbacks emitted from background render/LLM/STT threads always deliver immutable snapshots/events, and Swift dispatches UI state updates onto `@MainActor`.

---

## 4. Quality Invariants for Windows Custom UI (Direct2D / DirectWrite)

Because Windows uses a custom-drawn Win32 + DirectComposition + Direct2D + DirectWrite UI (without XAML/WinUI controls), three engineering invariants are mandatory from Phase 4 onward so accessibility, text quality, and visual polish match or exceed Electron/Chromium:

### Invariant A — IME & UI Automation (UIA) Across All 18 Locales

OpenScreen ships **18 locales** (`src/i18n/locales/`: `ar`, `cs`, `de`, `en`, `es`, `fa`, `fr`, `it`, `ja-JP`, `ko-KR`, `nl`, `pl`, `pt-BR`, `ru`, `tr`, `vi`, `zh-CN`, `zh-TW`) across 7 namespaces. A custom Direct2D surface must never degrade text input or assistive technology:

- **IME / TSF (`ITfTextStoreACP`)**: Every editable surface (transcript inline word editor, chat prompt box, project title, modal numeric/text fields, Notes teleprompter) must implement Text Services Framework (`ITfThreadMgr` / `ITfDocumentMgr` / `ITfContext` / `ITfTextStoreACP`) with accurate `GetTextExt` screen-coordinate bounding boxes so CJK composition candidate windows (`ja-JP`, `ko-KR`, `zh-CN`, `zh-TW`) anchor cleanly at the caret.
- **Bidirectional & RTL layout**: Text layouts for `ar` and `fa` must configure `DWRITE_READING_DIRECTION_RIGHT_TO_LEFT` and mirror layout containers (`EditorTopBar`, inspector rows, timeline direction rules documented explicitly) consistently with `design/DESIGN.md`.
- **UI Automation (UIA)**: Every interactive Direct2D widget must participate in an `IRawElementProviderFragmentRoot` tree on the HWND (`WM_GETOBJECT` → `UiaReturnRawElementProvider`), implementing `IRawElementProviderSimple` + standard control patterns (`IInvokeProvider`, `IToggleProvider`, `IValueProvider`, `IRangeValueProvider`, `ITextProvider`, `ISelectionProvider`) with localized accessible names and tooltips matching [../engineering/tooltips.md](../engineering/tooltips.md). Automated accessibility tests must verify UIA tree traversal and screen-reader hit-testing.

### Invariant B — Visual & Hit-Test Harness Faithful to `design/tokens/v4.css`

- **Single token source**: `design/tokens/v4.css` (and `src/styles/design-tokens.css` + `design/DESIGN.md`) remains the canonical visual specification (`--bg`, `--surface` tiers, `--accent: #10b981`, `--danger: #ef4444`, `--warn: #f59e0b`, 4 px spacing grid `--sp-*`, radii `--r-*`, 120 ms / 180 ms motion curves, candy timeline palette `#0b1220`). A build-time generator or shared Rust token table maps these exact tokens into `D2D1_COLOR_F`, dip dimensions, and corner radii for both Light and Dark themes.
- **Deterministic offscreen visual regression**: The Windows UI layer must expose a headless D2D render target (`ID2D1BitmapRenderTarget` / `IWICImagingFactory` backed by WARP when headless) able to render individual components (top bar, timeline lanes, coalesced pills, floating inspector facets, HUD bar) to PNG and compare against golden snapshots.
- **Pure geometric hit-test harness**: All pointer hit-testing (timeline pill grab handles, 6 px resize splitters, annotation tracks, HUD `data-hud-interactive` zones used by the click-through cursor poll, zoom focus gimbal) lives in testable pure Rust structs so unit tests assert exact pixel/DIP hitboxes without requiring a live HWND.

### Invariant C — Rich Text Rendering via `IDWriteTextLayout`

Two surfaces require complex, high-frequency rich text layout:
1. **Word-by-word Transcript Editor (`TranscriptPane`)**:
   - Rendered using `IDWriteFactory::CreateTextLayout` with per-word `DWRITE_TEXT_RANGE` spans carrying inline attributes (active playback highlight, search match, user-edited vs ASR provenance, red strikethrough + `--danger` tint for `trimRanges` cuts, synthetic `[silence]` chips).
   - Caret placement, word click-to-seek, drag word-range selection, and cut-breath deletion must use `IDWriteTextLayout::HitTestPoint` and `HitTestTextPosition` directly rather than approximate character widths.
2. **Markdown Chat Stream (`ChatStripPanel`)**:
   - Streaming GFM Markdown (headings, bold/italic, inline code, fenced code blocks, lists, links, collapsible reasoning blocks, tool execution step rows) parsed into a structured rich-text AST in `openscreen-core` and laid out via `IDWriteTextLayout` + custom inline object renderers (`IDWriteInlineObject`) inside a virtualized scroll container running smoothly at 60/120 Hz during token streaming.

---

## 5. Pure-Rust AI Evaluation Harness (Replacing `workbench/`)

Under **Option B**, the TypeScript `workbench/` suite (`vitest.workbench.config.ts`) is retired as a runtime dependency once the agent loop moves into `openscreen-core` (Phase 2). Its methodology from `workbench/README.md` is preserved natively in Rust (`crates/openscreen-eval` or `openscreen-core::eval`):

1. **Dual-axis scoring gate**: Every scenario defines weighted `behaviour` checks (grounding, no fabricated IDs, explicit refusals on missing telemetry/consent) and `dsl` checks (inspected against the **wire tool calls** and the resulting **`AxcutDocument` `after` state**). Passing requires `min(behaviour_score, dsl_score) >= gate`.
2. **Deterministic HTTP/SSE cassettes**: Record and replay raw provider HTTP/SSE bytes with SHA-256 provenance manifests and strict secret redaction (zero OS keychain access during eval runs; isolated `.env` config only).
3. **LLM judge + computed assertions**: Keep cheap deterministic checks in-process (~ms) and support replayable LLM-judge cassettes for prose quality assertions.
4. **Scenario migration**: Port all core scenarios (`target-right-clip`, `consent`, `wizard-enhance`, `wizard-enhance-bare`, `camera-track`, `reorder-clips`, `cut-silences-clean`, `no-invented-bounds`, `effect-ripple-on-click`, `describe-project`, `describe-zooms`, `remove-one-modifier`) directly against `openscreen_core::document` and `openscreen_core::timeline` so zero TypeScript shim is needed.

---

## 6. One-Shot `safeStorage` Credential Migration Assistant

Electron stores encrypted provider keys in `<userData>/llm-credentials.enc` and the MCP server bearer token in `<userData>/mcp-token.enc` using `electron.safeStorage` ([llm-providers.md](llm-providers.md), [mcp-server.md](mcp-server.md)). Native builds store secrets directly in OS-sanctioned vaults (`Windows Credential Manager` via `CredWriteW`, `macOS Keychain` via `SecItemAdd`, `Linux Secret Service` via `oo7` / `libsecret` D-Bus).

### Migration Flow (First Launch of Native App)

1. **Detection & Idempotency**: Check `<userData>/native-credentials-migrated.json`. If absent and `llm-credentials.enc` or `mcp-token.enc` exists, invoke the one-shot migration assistant.
2. **OS-specific decryption of Electron's `safeStorage` blob**:
   - **Windows**: Read Chromium's `os_crypt.encrypted_key` from `<userData>/Local State`, strip the `"DPAPI"` prefix, unwrap the master AES-256 key via `CryptUnprotectData`, then decrypt the `v10`/`v20` AES-256-GCM payload from `llm-credentials.enc` / `mcp-token.enc` (or legacy raw DPAPI blob).
   - **macOS**: Query the Keychain generic password item created by Chromium/Electron (`service: "OpenScreen Safe Storage"` / `"Electron Safe Storage"`), derive the AES-128-CBC key (`PBKDF2-HMAC-SHA1`, salt `"saltysalt"`, 1003 iterations) to decrypt `v10` payloads.
   - **Linux**: Query Secret Service for Chromium's `v11` key (`peanuts` fallback for `v10` when keyring was unavailable) and decrypt the AES-128-CBC payload.
3. **Normalization & Vault Write**:
   - Parse the decrypted JSON; extract valid `{ apiKey }` entries (ignoring retired `codex` / `github-device` / `github-pat` rows per [llm-providers.md](llm-providers.md#credential-storage)) and the MCP bearer token.
   - Write each secret to the native OS vault (`CredWriteW` / `SecItemAdd` / Secret Service), then record `native-credentials-migrated.json` with timestamp and migrated provider IDs (never secret values).
4. **Fail-Safe Fallback**: If decryption fails (e.g., locked keyring, profile copied across machines), never crash startup and never write plaintext to JSON; surface a non-blocking banner in Provider Settings prompting the user to re-enter keys once.

---

## 7. `crates/openscreen-core` Module Boundary (Phase 0)

Phase 0 establishes `crates/openscreen-core` inside `crates/Cargo.toml` without touching `crates/compositor` or `crates/compositor-view-napi` build requirements (notably requiring no FFmpeg SDK to test core document/timeline invariants):

| Module | Responsibility | Aligned Reference |
|---|---|---|
| `document` | `AxcutDocument` v9 `serde` model, schema version validation, forward-only upgraders (`v3→v9` + `v2` migration types), defaults & bounds. | `src/lib/ai-edition/schema/index.ts`, [document-model.md](document-model.md) |
| `timeline` | `RAW virtual` ↔ `SOURCE` ↔ `COMPRESSED` coordinate mapping, interval subtraction, `resolve_playback_segments`, `trim_applies_to_clip`, `coalesce_by_identity`, `clamp_span_against_neighbours`, `project_regions_to_source`, `resolve_native_position`. | `src/lib/ai-edition/timeline/timelineMap.ts`, `trim-mapping.ts`, [timeline-model.md](timeline-model.md) |
| `scene` | `SceneDescription` / `Scene` serialization types & `build_scene_description` foundation aligned 1:1 with `crates/compositor/src/scene.rs` and `src/native/sceneDescription.ts`. | `crates/compositor/src/scene.rs`, `src/native/sceneDescription.ts` |
| `ffi_abi` | Pure C-ABI (`#[repr(C)]`) surface descriptors, status codes, owned string/byte helpers, and engine lifecycle entry points ready for `cbindgen`. | Section 3 above |

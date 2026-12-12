# Native Convergence Status & Decommissioning Matrix

This reference documents the current implementation state of OpenScreen's native stack alongside the remaining convergence gates required before retiring the Electron runtime (`electron/`), React renderer (`src/`), TypeScript eval suite (`workbench/`), and `electron-builder` packaging. It complements [native-migration-adr.md](native-migration-adr.md), [overview.md](overview.md), and [../engineering/build-and-packaging.md](../engineering/build-and-packaging.md).

---

## 1. Shared Rust Core & Compositor Boundary

| Component | Crate / Path | Current State | Verification Coverage |
|---|---|---|---|
| **Document v9 & Migrations** | `crates/openscreen-core/src/document.rs`, `timeline.rs` | `AxcutDocument` v9 schema, validation, `v2`/`v3`–`v9` forward migrations, `timelineMap` coordinate transforms (`RAW virtual` ↔ `SOURCE` ↔ `COMPRESSED`). | `openscreen-core` unit & `parity.rs` tests in `Native Windows (Rust)` CI. |
| **Editing Commands & Undo/Redo** | `crates/openscreen-core/src/commands.rs` | Atomic edit history (`CommandHistory`), `split_clip`, `trim_clip`, `delete_clip`, `add_zoom_region`, `add_annotation`, `add_audio_track`, `toggle_mute_recording`, `update_transcript_word`, `update_shader_effect`, `insert_tts_word`. | `openscreen-core` unit tests & C-ABI parity tests. |
| **Scene & Native Export Planner** | `crates/openscreen-core/src/scene.rs`, `export.rs` | `SceneDescription` parity builder and deterministic MP4/MOV/GIF FFmpeg export planner (`ExportPlan`, `ExportProgress`, cancellation). | `openscreen-core` unit & parity tests. |
| **Project Store & STT** | `crates/openscreen-core/src/store.rs`, `stt.rs` | Atomic `.openscreen` project persistence, LRU checkpoints, media relink, Silero VAD filtering, word snapping, `TcpWhisperTransport`. | `openscreen-core` unit tests. |
| **AI Agent Loop & Eval Harness** | `crates/openscreen-core/src/{ai,ai_http,secrets}.rs`, `crates/openscreen-eval/` | Pure-Rust multi-provider streaming SSE loop (`HttpsSseTransport`), context compaction, `safeStorage` migration engine, and dual-axis `min(behaviour, dsl)` headless eval suite. | `openscreen-eval` tests + `openscreen-cli eval` (4/4 scenarios) in CI. |
| **MCP Server & Headless CLI** | `crates/openscreen-mcp/`, `crates/openscreen-cli/` | Pure-Rust JSON-RPC 2.0 MCP server (stdio + authenticated local HTTP) and CLI (`info`, `validate`, `migrate`, `migrate-keys`, `scene`, `mcp`, `projects`, `eval`). | `openscreen-mcp` & `openscreen-cli` tests in CI. |
| **Audio Master Clock & Surface ABI** | `crates/openscreen-core/src/{audio_live,surface,ffi_abi}.rs`, `crates/openscreen-core/include/openscreen_core.h` | `MasterAvClock`, `AudioMixerPlan`, `ZeroCopySurfaceHandle`, overlay hit-testing, and C99 ABI (`os_document_*`, `os_store_*`, `os_history_*`, `os_command_apply_json`, `os_undo`, `os_redo`, `os_ai_chat_turn_json`, `os_stt_transcribe_json`, `os_export_plan_json`). | `openscreen-core` tests & `parity.rs`. |
| **Zero-Copy Compositor Targets** | `crates/compositor/src/surface_target.rs`, `d3d_windows.rs` | Additive `LiveSurfaceTarget` (`SwapChainTarget`, `MetalLayerTarget`, `VulkanTarget`), `Compositor::present_to_surface`, and `Gpu::from_existing` coexisting with Electron's `readback_direct` path. | `Rust check (Windows compositor)`, `Rust test (Linux/macOS compositor)`, and `openscreen-win --features compositor-bridge`. |

---

## 2. Platform Native Shells Matrix

| Platform | Implementation on Branch | Zero-Copy GPU & Audio | Secrets & Capture Integration | Packaging & CI Gate |
|---|---|---|---|---|
| **Windows (`openscreen-win`)** | `crates/openscreen-win/` (Win32 + `IDCompositionDevice` + Direct2D + DirectWrite + UIA + IME + 18 locales). | Shared `ID3D11Device` / `IDXGISwapChain1` + HLSL preview (`win_gpu.rs`), optional `compositor-bridge` link to `openscreen-compositor`, real-time WASAPI output (`audio_wasapi.rs`). | `WindowsCredentialVault` (`CredReadW`/`CredWriteW`/`CredDeleteW`) + one-shot DPAPI `safeStorage` migration (`vault.rs`), `wgc-capture.exe` supervisor (`capture.rs`). | `crates/openscreen-win/scripts/package-windows-native.ps1` produces portable `release/windows-native/` + `.zip` verified free of Electron/Chromium artifacts in `.github/workflows/native-windows.yml`. |
| **macOS (`OpenScreenCoreBridge`)** | `native/macos/OpenScreenCoreBridge/` (SwiftPM wrapper over `openscreen_core.h` + `MetalZeroCopyHostView.swift` using `CAMetalLayer`). Full SwiftUI/AppKit `OpenScreenApp` shell is tracked outside this branch. | `CAMetalLayer` zero-copy host contract defined in `MetalLayerTarget` and `MetalZeroCopyHostView.swift`; CoreAudio master clock playback pending in full app shell. | Keychain & `ScreenCaptureKit` helper (`electron/native/screencapturekit/`) live outside the bridge package until `OpenScreenApp` lands. | `BridgeContractTests.swift` present; dedicated macOS native app CI workflow and `.app`/`.dmg` packager pending full `OpenScreenApp` integration. |
| **Linux (`openscreen-linux`)** | Architecture specified in [native-migration-adr.md](native-migration-adr.md) (`gtk4-rs` + Libadwaita); GTK4 UI crate is not yet present on this branch. | `VulkanTarget` (DMA-BUF fd + modifier) and `Compositor::present_to_surface` contract implemented in `crates/compositor/src/surface_target.rs`. | `pipewire-capture` helper exists in `electron/native/pipewire-capture/`; Secret Service vault & GTK4 shell integration pending. | Existing Linux packaging (`AppImage`, `.deb`, Flatpak, AUR, Nix) still wraps the Electron build. |

---

## 3. Remaining Convergence Gates Before Removing `electron/` and `src/`

Electron (`electron/`), the React/Pixi renderer (`src/`), `workbench/`, and `electron-builder` remain active for production releases until every gate below is satisfied across Windows, macOS, and Linux:

1. **Live Video Playback Without `readback_direct`**: Wire hardware-decoded live frame presentation directly through `Compositor::present_to_surface` (`compositor-bridge`) and `MasterAvClock` inside `openscreen-win` and the future macOS/Linux native shells, eliminating the hidden Chromium `<video>` / RGBA8 IPC path for real project media playback and multi-clip scrubs.
2. **macOS & Linux Native Shells**: Land the full SwiftUI/AppKit (`OpenScreenApp`) and Rust GTK4/Libadwaita (`openscreen-linux`) applications consuming `openscreen-core` and pass dedicated CI build + offscreen smoke workflows on macOS (`arm64` / `x64`) and Linux.
3. **Interactive Desktop E2E Parity**: Complete the [manual-e2e-checklist.md](../testing/manual-e2e-checklist.md) capture-to-export pass on packaged native artifacts for all three operating systems (click-through HUD with `SetWindowDisplayAffinity` / `SCContentFilter` / portal picker, physical webcam PiP, live transcription, AI agent tool edits, and MP4/GIF export).
4. **Packager & CI Cutover**: Replace `electron-builder` targets (`.exe`/MSIX, `.dmg`, `.AppImage`/`.deb`, Flathub, AUR, Nix) with native-only installers/archives verified free of Electron/Chromium binaries, verify first-launch `safeStorage` key migration on existing user profiles, and only then retire `electron/`, `src/`, and `workbench/`.

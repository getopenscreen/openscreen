# Native Convergence Status & Decommissioning Matrix

This reference documents the unified three-platform native stack on this branch alongside the remaining convergence gates required before retiring the Electron runtime (`electron/`), React renderer (`src/`), TypeScript eval suite (`workbench/`), and `electron-builder` packaging. It complements [native-migration-adr.md](native-migration-adr.md), [overview.md](overview.md), and [../engineering/build-and-packaging.md](../engineering/build-and-packaging.md).

---

## 1. Shared Rust Core & Compositor Boundary

| Component | Crate / Path | Current State | Verification Coverage |
|---|---|---|---|
| **Document v9 & Migrations** | `crates/openscreen-core/src/document.rs`, `timeline.rs` | `AxcutDocument` v9 schema, validation, `v2`/`v3`–`v9` forward migrations, `timelineMap` coordinate transforms (`RAW virtual` ↔ `SOURCE` ↔ `COMPRESSED`). | `openscreen-core` unit & `parity.rs` tests in `Native Windows (Rust)` CI. |
| **Editing Commands & Undo/Redo** | `crates/openscreen-core/src/commands.rs` | Atomic edit history (`CommandHistory`), `split_clip`, `trim_clip`, `delete_clip`, `add_zoom_region`, `add_annotation`, `add_audio_track`, `toggle_mute_recording`, `update_transcript_word`, `update_shader_effect`, `insert_tts_word`. | `openscreen-core` unit tests & C-ABI parity tests. |
| **Scene & Native Export Planner** | `crates/openscreen-core/src/scene.rs`, `export.rs` | `SceneDescription` parity builder and deterministic MP4/MOV/GIF FFmpeg export planner (`ExportPlan`, `ExportProgress`, cancellation). | `openscreen-core` unit & parity tests. |
| **Project Store & STT** | `crates/openscreen-core/src/store.rs`, `stt.rs` | Atomic `.openscreen` project persistence, LRU checkpoints, media relink, Silero VAD filtering, word snapping, `TcpWhisperTransport`. | `openscreen-core` unit tests. |
| **AI Agent Loop & Eval Harness** | `crates/openscreen-core/src/{ai,ai_http,secrets}.rs`, `crates/openscreen-eval/` | Pure-Rust multi-provider streaming SSE loop (`HttpsSseTransport`), context compaction, `safeStorage` migration engine, and dual-axis `min(behaviour, dsl)` headless eval suite. | `openscreen-eval` tests + `openscreen-cli eval` (4/4 scenarios) in CI. |
| **MCP Server & Headless CLI** | `crates/openscreen-mcp/`, `crates/openscreen-cli/` | Pure-Rust JSON-RPC 2.0 MCP server (`openscreen-mcp` stdio + authenticated local HTTP) and CLI (`info`, `validate`, `migrate`, `migrate-keys`, `scene`, `mcp`, `projects`, `eval`). | `openscreen-mcp` & `openscreen-cli` tests in CI. |
| **Audio Master Clock & Surface ABI** | `crates/openscreen-core/src/{audio_live,surface,ffi_abi}.rs`, `crates/openscreen-core/include/openscreen_core.h` | `MasterAvClock`, `AudioMixerPlan`, `ZeroCopySurfaceHandle`, overlay hit-testing, and C99 ABI (`os_document_*`, `os_store_*`, `os_history_*`, `os_command_apply_json`, `os_undo`, `os_redo`, `os_ai_chat_turn_json`, `os_stt_transcribe_json`, `os_export_plan_json`). | `openscreen-core` tests & `parity.rs`. |
| **Zero-Copy Compositor Targets** | `crates/compositor/src/surface_target.rs`, `d3d_windows.rs` | Additive `LiveSurfaceTarget` (`SwapChainTarget`, `MetalLayerTarget`, `VulkanTarget`), `Compositor::present_to_surface`, and `Gpu::from_existing` coexisting with Electron's `readback_direct` path. | `Rust check (Windows compositor)`, `Rust test (Linux/macOS compositor)`, and `openscreen-win --features compositor-bridge`. |

---

## 2. Unified Three-Platform Native Applications Matrix

The shared core supports multiple editor surfaces. [Transcript V3](transcript-v3.md#platform-scope)
documents which controls each shell exposes. The continuous editor, microphone recording
and per-passage generation are implemented in the Windows shell. Track their availability
separately in the [Computer Use release checks](../testing/transcript-v3.md).

All three OS applications and their dedicated GitHub Actions workflows live together on this branch:

| Platform | Native Shell & Modules | Zero-Copy GPU & Audio | Secrets, Capture & i18n | Packaging & CI Gate |
|---|---|---|---|---|
| **Windows (`openscreen-win`)** | `crates/openscreen-win/` (`win_shell.rs`, `ui_model.rs`, `uia.rs`, `theme.rs`, `Win32` + `IDCompositionDevice` + Direct2D + DirectWrite + UIA + IME). | Shared `ID3D11Device` / `IDXGISwapChain1` + HLSL preview (`win_gpu.rs`), `CompositorLiveSession` (`compositor_bridge.rs` under `--features compositor-bridge`), WASAPI output (`audio_wasapi.rs`). | `WindowsCredentialVault` (`CredReadW`/`CredWriteW`/`CredDeleteW`) + one-shot DPAPI `safeStorage` migration (`vault.rs`), `wgc-capture.exe` supervisor (`capture.rs`), 18 locales. | `crates/openscreen-win/scripts/package-windows-native.ps1` produces portable `release/windows-native/` + `.zip` verified free of Electron/Chromium artifacts in `.github/workflows/native-windows.yml` (`Native Windows (Rust)`). |
| **macOS (`OpenScreenApp`)** | `native/macos/OpenScreenCoreBridge/` + `native/macos/OpenScreenApp/` (SwiftUI/AppKit: `EditorShellView.swift`, `V4TimelineView.swift`, `FloatingInspectorView.swift`, `ChatStripView.swift`, `FloatingHUDController.swift`, `MenuBarStatusController.swift`, `ExportSheet.swift`, `SettingsView.swift`, and transcript view in `Editor/`). | `MetalZeroCopyHostView.swift` + `MetalPreviewContainerView.swift` (`CAMetalLayer` zero-copy host over `openscreen_core.h`), `LiveAudioEngine.swift` (`AVAudioEngine`/CoreAudio). | `KeychainSecretStore.swift`, `NativeScreenCaptureManager.swift` (`ScreenCaptureKit`), `WebcamCaptureManager.swift`, `PermissionsManager.swift`, `LocalizationManager.swift` (18 locales). | `native/macos/scripts/package-macos-native.sh` builds `OpenScreen.app` + `OpenScreen-macOS-native.dmg` verified via `hdiutil verify` in `.github/workflows/native-macos.yml` (`Swift Build & Test (macos-latest)`). |
| **Linux (`openscreen-linux`)** | `native/linux/openscreen-linux/` (Rust GTK4 + Libadwaita directly backed by `crates/openscreen-core`: `widgets/{app,hud,header_bar,timeline,inspector,transcript,chat_panel,dialogs}.rs`, `ui_state.rs`). | `gpu_surface.rs` (`VulkanTarget` / `GdkDmabufTexture` zero-copy host contract), `audio.rs` audio output & clock. | `secrets_linux.rs` (Secret Service integration), `capture.rs` (`xdg-desktop-portal` / PipeWire), `webcam.rs`, `ai_client.rs`, `stt_client.rs`, `i18n.rs`, `theme.rs`. | `native/linux/scripts/package-linux-native.sh` + desktop/AppStream metadata (`native/linux/packaging/`) verified via `clippy`, `xvfb-run` tests, and validators in `.github/workflows/native-linux.yml` (`Rust GTK4 + Libadwaita (ubuntu-24.04)`). |

---

## 3. Remaining Convergence Gates Before Removing `electron/` and `src/`

Electron (`electron/`), the React/Pixi renderer (`src/`), `workbench/`, and `electron-builder` remain active for production releases until every gate below is verified end-to-end:

1. **Real Multi-Clip Hardware Decode Loop**: Wire live hardware-decoded video frames from real `.openscreen` media recordings straight into the three native viewport render loops (`CompositorLiveSession` on Windows, `MetalPreviewContainerView` on macOS, `gpu_surface.rs` on Linux) so multi-clip playback and scrubbing run without `readback_direct` or hidden Chromium media elements.
2. **Interactive Desktop E2E Parity**: Complete the [manual-e2e-checklist.md](../testing/manual-e2e-checklist.md) capture-to-export pass on the packaged Windows, macOS, and Linux native bundles with real capture (WGC, ScreenCaptureKit, PipeWire), physical webcam PiP, click-through HUD (`SetWindowDisplayAffinity`, `SCContentFilter`, portal picker), live STT, AI tool edits, and MP4/GIF export.
3. **Distribution & Installer Cutover**: Complete macOS code signing/notarization, Windows MSIX/Store & winget cutover, and Linux Flatpak/AUR/AppImage/Nix cutover for the native binaries, verify first-launch `safeStorage` migration across real user profiles, and only then retire `electron/`, `src/`, `workbench/`, and `electron-builder`.

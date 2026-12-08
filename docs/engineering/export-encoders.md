# Export encoders: OBS-style rate control on WebCodecs

How the MP4 exporter picks its encoder configuration, the OBS Studio mechanics it
borrows, and what deliberately does not transfer. Written while adding
`bitrateMode: "quantizer"` support and the encoder preference cache
(`videoExporter.ts`, `mp4ExportSettings.ts`).

## What OBS does for recording

- **Recording favors quality-based rate control**: NVENC/QuickSync/AMF use CQP
  (constant quantizer), x264 uses CRF, QuickSync ICQ. OBS's official recording
  guidance bases these at **16–23** (HQ = 16, normal = 23). Bitrate modes
  (CBR/VBR) exist mainly for streaming.
- **Keyframe interval**: 2 s default everywhere; OpenScreen already emits a
  forced keyframe every 150 frames (≈2.5 s at 60 fps), which stays.
- **Hardware encoders are the speed story**: NVENC measured ~7× faster per
  frame than x264 software in OBS's own guidance; the same ratio holds for
  WebCodecs hardware vs OpenH264/libvpx software paths.

## How OpenScreen maps this onto WebCodecs

1. **Rate control candidates** (`buildEncoderConfigCandidates`): when the
   quality preset requests quality-based control, the exporter probes
   `bitrateMode: "quantizer"` first and falls back to `bitrateMode: "variable"`
   with the preset's bitrate table. Every candidate is verified with
   `VideoEncoder.isConfigSupported` because hardware stacks (Media Foundation on
   Windows) can reject quantizer mode outright.
2. **Per-tier quantizer** (`QUALITY_QUANTIZER` in `mp4ExportSettings.ts`):
   medium→26, good→22, ultra→18, source→16 — the same relative spacing as OBS's
   CQP/CRF bases. Per-frame the quantizer is passed under the codec-specific
   encode option key (`avc`/`hevc`/`vp9`/`av1`).
3. **Encoder preference cache** (`applyEncoderPreferenceHint` /
   `getEncoderPreferenceOrder`): the preference that last produced a successful
   export starts the next one. Without this, a machine whose hardware encoder
   stalls mid-render pays a full second render in software on every export —
   the stall timeout is 15 s and the retry renders the entire video again.
   Worker runs have fresh module state, so the main thread seeds the next run
   via `encoderPreferenceHint` and learns the outcome from
   `ExportResult.encoderAcceleration`.
4. **latencyMode "quality"** was already set — correct for offline exports and
   the same hint OBS effectively gets by not being realtime-constrained.
5. **Source-fps adaptation** (`resolveExportFrameRate`): the output renders at
   the source's own frame rate when it is lower than the requested rate
   (clamped to 24+), halving render/encode work for 30 fps recordings. Skipped
   while speed regions are active. The GOP interval is now OBS's 2 s default
   instead of a fixed 150-frame count, so it stays 2 s at any adapted rate.

## What does not transfer from OBS

- **NVENC p1–p7 presets, tune, multipass, look-ahead, AQ/psycho-visual tuning,
  B-frames**: WebCodecs exposes none of these; `latencyMode` is the only
  quality/speed hint in the spec.
- **I444 (4:4:4)** for screen content: hardware encoders top out at 4:2:0 and
  canvas `VideoFrame`s are NV12-oriented. Higher bitrate/quantizer quality is
  the practical substitute.
- **10-bit / HDR** (`high10`, `main10`, P010): not exposed reliably through
  WebCodecs codec strings on Windows hardware paths.
- **Lossless recording** (UtVideo/FFmpeg output or NVENC lossless): no WebCodecs
  equivalent.
- **MKV crash safety + remux**: applies to OBS's live recording; OpenScreen
  exports after editing from an already-finalized file, so it does not apply.

## Codec selection (HEVC / AV1 / auto)

The default stays H.264 for maximum playback compatibility. `ExportSettings.codec`
(default `"avc"`, also accepted by the MCP `export_video` tool as
`"avc" | "hevc" | "av1" | "auto"`) expands into ordered full codec strings via
`resolveCodecCandidates` (chosen codec first, H.264 fallback), which the
exporter probes codec-major with `VideoEncoder.isConfigSupported` before
encoding. The winning string is written back into the config and drives the
muxer's packet source (`muxerVideoCodec`) and per-frame quantizer keys.
HEVC encode is available in Chromium ≥130 on Windows via Media Foundation
(GPU-dependent — Turing+ NVENC works); AV1 currently means software libaom and
is slower, so only pick it where hardware AV1 exists.

## Streaming mux (StreamTarget)

With `config.outputPath` set (the app always knows it before exporting) and the
Electron bridge present, the muxer writes through a mediabunny `StreamTarget`
(`fastStart: false`, `chunked: true`) instead of a `BufferTarget`, so the
output no longer accumulates in RAM. Chunks carry explicit file positions
(mediabunny patches earlier regions at finalize) and cross the worker boundary
as `export-chunk` messages; the main thread writes them through the
`append-export-chunk` IPC (persistent `fs.open` handle per path, positioned
writes) and closes it on `export-finished` / export teardown. Without
`outputPath` or the IPC bridge (browser tests, GIF exports) the previous
BufferTarget → Blob flow is used unchanged.

## Follow-ups not in this change

- None currently; earlier follow-ups (quantizer rate control, preference
  cache, source-fps adaptation, codec choice, streaming mux) have all landed.

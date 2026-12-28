# OpenScreen for Windows x64 — third-party notices

OpenScreen, its Windows capture and cursor helpers and its native Rust compositor are covered by the MIT licence in `LICENSE`. Portions of the capture, cursor and zoom code come from Recordly, copyright (c) 2026 webadderall, under the same MIT permission notice.

`THIRD-PARTY-LICENSES.txt` contains the licence texts for the Rust dependencies of `openscreen-win` and the components below. Font licences are beside the fonts.

## FFmpeg

This software uses libraries from [FFmpeg](https://ffmpeg.org/) under the GNU Lesser General Public License version 3 or later. Copyright (c) 2000–2026 the FFmpeg developers. The GPL v3 text incorporated by the LGPL and the LGPL v3 text are both included.

The shared build contains `ffmpeg-shared.exe` (upstream `ffmpeg.exe`) and the avcodec, avdevice, avfilter, avformat, avutil, swresample and swscale DLLs. They are dynamically linked. You can replace the DLLs beside the executable with a compatible build. To see the build configuration, run `.\ffmpeg-shared.exe -buildconf` in PowerShell.

- [FFmpeg source at 9b6c8969e0](https://github.com/FFmpeg/FFmpeg/archive/9b6c8969e05b4f0b29f0f85cd501be6b3e582e6b.tar.gz)
- [Build scripts and patches](https://github.com/FFmpeg-Builds/FFmpeg-Builds/archive/a99e8230eae00d1cee38f23076a7a1f55cd984e2.tar.gz)
- [Original shared Windows x64 package](https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-07-31-14-10/ffmpeg-n8.1.2-34-g9b6c8969e0-win64-lgpl-shared-8.1.zip), SHA-256 `c222a490dde4e7059f45495deef6bfb98dbcacc2b43df5b607546252037aa95c`

## Speech and camera

- `whisper-stt-server.exe`, `whisper.dll` and the ggml sidecars use [whisper.cpp and ggml](https://github.com/ggml-org/whisper.cpp/tree/v1.9.1), [cpp-httplib](https://github.com/yhirose/cpp-httplib/tree/v0.18.1) and [nlohmann/json](https://github.com/nlohmann/json/tree/v3.11.3), all under MIT. Speech recognition models download separately.
- The [Vulkan loader](https://vulkan.lunarg.com/sdk/home#windows) 1.4.370.0 ships beside the speech server. See `VulkanRT-License.txt` for its notices and licence texts.
- [ONNX Runtime 1.27.1](https://github.com/microsoft/onnxruntime/tree/df2ba1cf8108aa63627cf4cdf8f807880b938616) is a Microsoft CPU runtime under MIT. Its third-party software notices are included.
- `pp_humansegv2_lite_320x192.onnx` derives from [PaddleSeg PP-HumanSegV2-Lite](https://github.com/PaddlePaddle/PaddleSeg/tree/release/2.10) (`human_pp_humansegv2_lite_192x192_inference_model_with_softmax.zip`, SHA-256 `9d86bc9c86c282cc2e92eaa089b96e18d30776c6ca745be18e6251a4e2a00110`), copyright PaddlePaddle Authors, Apache-2.0. OpenScreen converted the model to static 16:9 `320x192` RGB ONNX with FP16 weight storage in `scripts/convert-pphumanseg-to-onnx.py` (SHA-256 `e81e3965c0fcc89f68a232fc2687dffb2ad4150962ac117bbea9cd203874229b`).
- `selfie_segmentation_landscape.onnx` derives from [MediaPipe Selfie Segmentation](https://google.github.io/mediapipe/solutions/selfie_segmentation), copyright The MediaPipe Authors, Apache-2.0. OpenScreen converted the landscape TFLite weights to ONNX and rewrote the HardSwish and transposed convolution operators in `scripts/convert-selfie-segmentation-to-onnx.py`.
- `vcomp140.dll`, `msvcp140*.dll` and `vcruntime140*.dll` are Microsoft Visual C++ OpenMP and CRT components supplied under the [Visual Studio redistribution terms](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files).

## Fonts and sounds

Geist, Geist Mono, Inter, Lora, Oswald, Caveat, IBM Plex Mono and Vazirmatn use the SIL Open Font License 1.1. Their copyright and licence notices are in `public/fonts/*-OFL.txt`. The two click sounds derive from [Kenney UI Audio](https://kenney.nl/assets/ui-audio), dedicated to the public domain under CC0 1.0.

[Request source or report an omission](https://github.com/getopenscreen/openscreen/issues/new).

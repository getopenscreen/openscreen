# Bundled Webcam Segmentation Models

Only the model weights live here. The MediaPipe **JavaScript** solution (the `.js` glue and the
two ~5.6 MB `.wasm` builds) was removed when segmentation moved into the native compositor: the
renderer no longer runs inference at all, so nothing loaded them.

## `pp_humansegv2_lite_320x192.onnx` — primary bundled model (Apache-2.0)

OpenScreen ships `pp_humansegv2_lite_320x192.onnx` (5.78 MB, FP16 weight storage) directly inside
every installer (zero opt-in, zero download popup, 100% offline on first click).

- **Upstream:** [PaddlePaddle/PaddleSeg](https://github.com/PaddlePaddle/PaddleSeg) (`release/2.10`),
  `PP-HumanSegV2-Lite` (`human_pp_humansegv2_lite_192x192_inference_model_with_softmax.zip`,
  SHA-256 `9d86bc9c86c282cc2e92eaa089b96e18d30776c6ca745be18e6251a4e2a00110`), Copyright PaddlePaddle
  Authors, **Apache-2.0**.
- **Provenance & regeneration:** generated reproducibly by
  [`scripts/convert-pphumanseg-to-onnx.py`](../../../scripts/convert-pphumanseg-to-onnx.py)
  (SHA-256 `e81e3965c0fcc89f68a232fc2687dffb2ad4150962ac117bbea9cd203874229b`).
  The script fixes input shape to native 16:9 `320x192`, repairs PaddleSeg's dynamic SPPM
  `AdaptiveAvgPool2d` kernels for the `6x10` stride-32 feature map, swaps the first convolution's
  BGR input channels to native RGB, slices the foreground softmax probability channel, runs ONNX
  Runtime basic constant/BN fusion, and stores Conv/MatMul weight tensors in FP16 (constant-folded
  at session init for zero quantization accuracy loss).

| | |
|---|---|
| input | `x` `[1, 3, 192, 320]` float32, **NCHW**, RGB normalized to `-1..1` (`(v/255 - 0.5) / 0.5`) |
| output | `person_mask` `[1, 1, 192, 320]` float32, foreground probability `0..1` |
| feeds | `crates/compositor/src/segmentation.rs` -> Motion-Adaptive EMA + RGB Color Guided Filter -> `t3` `RGBA16Float` mask slot |

## `selfie_segmentation_landscape.onnx` — legacy fallback (Apache-2.0)

Upstream: <https://google.github.io/mediapipe/solutions/selfie_segmentation>, Apache-2.0.

The `.tflite` files are kept because `selfie_segmentation_landscape.onnx` is **derived from them**
— they are the provenance, not dead weight.

The `.onnx` beside the `.tflite` files is **generated from them**, by
[`scripts/convert-selfie-segmentation-to-onnx.py`](../../../scripts/convert-selfie-segmentation-to-onnx.py).
No weights were downloaded; it is a derived work of the MediaPipe model already vendored here
(Apache-2.0). Kept for compatibility tests and fallback when explicitly configured.

Regenerate with:

```
pip install "numpy<2" "tensorflow==2.13.1" "tf2onnx==1.16.1" "onnx==1.16.2" "protobuf<4"
python scripts/convert-selfie-segmentation-to-onnx.py landscape
```

**The conversion is not mechanical.** `tf2onnx` exits 0 while leaving 12 operators that ONNX
Runtime cannot load — 11 `HardSwish` emitted into an opset-13 graph, and MediaPipe's custom
`TFL_Convolution2DTransposeBias`. The script repairs both; the reasoning is in its docstring.
If you regenerate, re-check the mask on a real frame rather than trusting the exit code.

| | |
|---|---|
| input | `input_1` `[1, 144, 256, 3]` float32, **NHWC**, RGB scaled to 0..1 |
| output | `segment_back` `[1, 144, 256, 1]` float32, already sigmoid-activated |
| feeds | the compositor's `t3` mask slot (256x144 R8) |

The graph is fully convolutional and resolution-agnostic, so the input dimensions can be
rewritten in place — but **both dimensions must be divisible by 16**, or the skip-connection
`Add`s fail on mismatched extents. Measured quality below 192x112 degrades visibly on a
full-screen camera, and at 64x48 the model stops producing a mask at all.

> **Packaging:** this file currently sits under `public/`, which is bundled into `app.asar`.
> Anything that resolves a filesystem path for native code cannot read it from there — see
> `scripts/before-pack.cjs` and the compositor's asset handling. Whoever wires the loader
> should decide whether it moves to `extraResources` or is read through the renderer.

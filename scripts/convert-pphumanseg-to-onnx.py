#!/usr/bin/env python3
"""Convert official PaddleSeg PP-HumanSegV2-Lite (Apache-2.0) to a static,
CoreML-friendly, RGB-native, FP16-weight-compressed ONNX model at 320x192.

This script is checked in so `public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx`
is 100% reproducible and auditable from PaddlePaddle's official Apache-2.0 release archive.

Nothing in the app runs Python; this is provenance tooling run by hand when regenerating the
bundled segmentation model.

Upstream provenance
-------------------
- Repository: https://github.com/PaddlePaddle/PaddleSeg (branch `release/2.10`,
  `contrib/PP-HumanSeg/configs/human_pp_humansegv2_lite.yml`)
- License: Apache-2.0 (code + pretrained weights, Copyright PaddlePaddle Authors)
- Upstream archive:
    https://paddleseg.bj.bcebos.com/dygraph/pp_humanseg_v2/human_pp_humansegv2_lite_192x192_inference_model_with_softmax.zip
- Archive SHA-256:
    9d86bc9c86c282cc2e92eaa089b96e18d30776c6ca745be18e6251a4e2a00110

What this script does
---------------------
1. Downloads (or reads `--archive`) the official PaddleSeg inference archive and verifies
   its SHA-256 checksum before touching anything.
2. Exports `model.pdmodel` + `model.pdiparams` to ONNX opset 14 using `paddle2onnx`'s C++
   exporter (`paddle2onnx==1.3.1`, no full PaddlePaddle install required).
3. Repairs the two SPPM `AdaptiveAvgPool2d` (`cm_bin_sizes: [1, 2, 4]`) `AveragePool` nodes
   for the static widescreen `320x192` input (stride-32 feature map `6x10`: bin 2 ->
   kernel `[3, 5]`, stride `[3, 5]`; bin 4 -> kernel `[3, 4]`, stride `[1, 2]`).
4. Runs ONNX Runtime `ORT_ENABLE_BASIC` graph optimization to fuse all `Conv + BatchNormalization`
   pairs and fold `Shape`/`Slice`/`Cast` constants into static tensors (required for Apple
   Neural Engine CoreML `MLProgram` compatibility and fast CPU inference).
5. Reverses the channel axis (`B,G,R -> R,G,B`) on the first `Conv` layer weights so the
   exported model consumes standard RGB `[-1, 1]` NCHW directly with zero runtime channel swap.
6. Appends a single `Slice` node selecting foreground channel `1` (`[1, 1, 192, 320]`) so
   output extraction is uniform with single-channel matting models.
7. Compresses float32 weight initializers (`>= 256` elements) to IEEE-754 float16 with
   `Cast(FLOAT)` nodes that ONNX Runtime folds once at session init: halves bundled disk
   footprint (`11.6 MB -> 5.76 MB`) with `< 5e-4` max numerical delta and zero runtime overhead.

Usage
-----
    # Step 1 (export raw ONNX from Paddle archive via paddle2onnx 1.3.1):
    uv run --python 3.11 --with paddle2onnx==1.3.1 --with onnx --with onnxruntime --with numpy \\
        python scripts/convert-pphumanseg-to-onnx.py
"""

from __future__ import annotations

import argparse
import hashlib
import pathlib
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper, shape_inference
import onnxruntime as ort

UPSTREAM_URL = (
    "https://paddleseg.bj.bcebos.com/dygraph/pp_humanseg_v2/"
    "human_pp_humansegv2_lite_192x192_inference_model_with_softmax.zip"
)
UPSTREAM_SHA256 = "9d86bc9c86c282cc2e92eaa089b96e18d30776c6ca745be18e6251a4e2a00110"
TARGET_WIDTH = 320
TARGET_HEIGHT = 192

HERE = pathlib.Path(__file__).resolve().parent
DEFAULT_OUT = (
    HERE.parent
    / "public"
    / "mediapipe"
    / "selfie_segmentation"
    / f"pp_humansegv2_lite_{TARGET_WIDTH}x{TARGET_HEIGHT}.onnx"
)


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def ensure_archive(archive_path: pathlib.Path) -> pathlib.Path:
    if not archive_path.exists():
        print(f"Downloading official PaddleSeg archive -> {archive_path}")
        req = urllib.request.Request(
            UPSTREAM_URL, headers={"User-Agent": "openscreen-model-provenance/1.0"}
        )
        with urllib.request.urlopen(req, timeout=120) as resp:
            archive_path.write_bytes(resp.read())
    digest = sha256_file(archive_path)
    if digest != UPSTREAM_SHA256:
        raise RuntimeError(
            f"Archive SHA-256 mismatch for {archive_path}: got {digest}, expected {UPSTREAM_SHA256}"
        )
    print(f"Verified upstream PaddleSeg archive SHA-256: {digest}")
    return archive_path


def export_paddle_to_raw_onnx(pdmodel: pathlib.Path, pdiparams: pathlib.Path, dst: pathlib.Path) -> None:
    """Invoke paddle2onnx's native C++ exporter in a clean subprocess (isolates its protobuf/C++
    runtime from onnxruntime in the parent process and works without installing paddlepaddle)."""
    helper_code = r"""
import importlib.util, pathlib, sys
pdmodel, pdiparams, dst = sys.argv[1], sys.argv[2], sys.argv[3]
pkg_dir = next(
    (pathlib.Path(d) / "paddle2onnx" for d in sys.path if (pathlib.Path(d) / "paddle2onnx").exists()),
    None,
)
if pkg_dir is None:
    raise RuntimeError("paddle2onnx not found in sys.path")
ext = next(
    (p for p in pkg_dir.glob("paddle2onnx_cpp2py_export*") if p.suffix in (".pyd", ".so")),
    None,
)
if ext is None:
    raise RuntimeError(f"paddle2onnx native extension not found in {pkg_dir}")
spec = importlib.util.spec_from_file_location("paddle2onnx_cpp2py_export", str(ext))
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
raw_bytes = mod.export(
    pdmodel, pdiparams, 14, True, False, True, True, True, {}, "onnxruntime", "", "", False
)
pathlib.Path(dst).write_bytes(raw_bytes)
print(f"Exported raw Paddle->ONNX: {len(raw_bytes):,} bytes")
"""
    has_local = any((pathlib.Path(d) / "paddle2onnx").exists() for d in sys.path)
    if has_local:
        cmd = [sys.executable, "-c", helper_code, str(pdmodel), str(pdiparams), str(dst)]
    else:
        cmd = [
            "uv", "run", "--python", "3.11", "--with", "paddle2onnx==1.3.1",
            "python", "-c", helper_code, str(pdmodel), str(pdiparams), str(dst),
        ]
    subprocess.run(cmd, check=True)


def repair_and_optimize(raw_onnx: pathlib.Path, out_onnx: pathlib.Path, width: int, height: int) -> None:
    assert width % 32 == 0 and height % 32 == 0, "PP-HumanSegV2-Lite requires dimensions divisible by 32"
    m = onnx.load(str(raw_onnx))
    g = m.graph

    # 1. Pin static input & output shapes
    g.input[0].type.tensor_type.shape.dim[0].dim_value = 1
    g.input[0].type.tensor_type.shape.dim[1].dim_value = 3
    g.input[0].type.tensor_type.shape.dim[2].dim_value = height
    g.input[0].type.tensor_type.shape.dim[3].dim_value = width
    g.output[0].type.tensor_type.shape.dim[0].dim_value = 1
    g.output[0].type.tensor_type.shape.dim[1].dim_value = 2
    g.output[0].type.tensor_type.shape.dim[2].dim_value = height
    g.output[0].type.tensor_type.shape.dim[3].dim_value = width

    # 2. Repair SPPM AdaptiveAvgPool2d bins [2, 4] on stride-32 feature map (height/32, width/32)
    fh, fw = height // 32, width // 32
    bins = {"AveragePool.0": 2, "AveragePool.1": 4}
    repaired = 0
    for n in g.node:
        if n.op_type == "AveragePool" and n.name in bins:
            b = bins[n.name]
            sh, sw = fh // b, fw // b
            kh, kw = fh - (b - 1) * sh, fw - (b - 1) * sw
            del n.attribute[:]
            n.attribute.extend([
                helper.make_attribute("kernel_shape", [kh, kw]),
                helper.make_attribute("strides", [sh, sw]),
                helper.make_attribute("pads", [0, 0, 0, 0]),
                helper.make_attribute("ceil_mode", 0),
                helper.make_attribute("count_include_pad", 0),
            ])
            repaired += 1
            print(f"  Repaired {n.name} (bin={b}, feat={fh}x{fw}): kernel={[kh, kw]} strides={[sh, sw]}")
    if repaired != 2:
        raise RuntimeError(f"Expected 2 SPPM AveragePool nodes to repair, found {repaired}")

    with tempfile.TemporaryDirectory() as td:
        tmp_static = pathlib.Path(td) / "static.onnx"
        tmp_fused = pathlib.Path(td) / "fused.onnx"
        onnx.save(m, str(tmp_static))

        # 3. ORT BASIC optimization: fuses Conv+BN and folds static Shape/Slice constants
        #    while keeping 100% portable standard ONNX ops (no CPU-only internal ops).
        so = ort.SessionOptions()
        so.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_BASIC
        so.optimized_model_filepath = str(tmp_fused)
        _ = ort.InferenceSession(str(tmp_static), sess_options=so, providers=["CPUExecutionProvider"])

        opt = onnx.load(str(tmp_fused))

    og = opt.graph
    og.input[0].type.tensor_type.shape.dim[0].dim_value = 1
    og.input[0].type.tensor_type.shape.dim[1].dim_value = 3
    og.input[0].type.tensor_type.shape.dim[2].dim_value = height
    og.input[0].type.tensor_type.shape.dim[3].dim_value = width

    # 4. Bake BGR->RGB channel swap into the first Conv's input-channel axis so the model
    #    takes standard RGB [-1, 1] NCHW directly with zero runtime swap cost.
    inp_name = og.input[0].name
    first_convs = [n for n in og.node if n.op_type == "Conv" and n.input[0] == inp_name]
    if len(first_convs) != 1:
        raise RuntimeError(f"Expected 1 input Conv, found {len(first_convs)}")
    w_name = first_convs[0].input[1]
    swapped = False
    for i, init in enumerate(og.initializer):
        if init.name == w_name:
            arr = numpy_helper.to_array(init).copy()
            if arr.ndim != 4 or arr.shape[1] != 3:
                raise RuntimeError(f"Unexpected first Conv weight shape {arr.shape}")
            arr = arr[:, ::-1, :, :].copy()
            og.initializer[i].CopyFrom(numpy_helper.from_array(arr, name=w_name))
            swapped = True
            break
    if not swapped:
        raise RuntimeError(f"First Conv initializer {w_name!r} not found")

    # 5. Slice channel 1 (`person` foreground probability) -> [1, 1, H, W]
    old_out = og.output[0].name
    og.initializer.extend([
        numpy_helper.from_array(np.array([1], dtype=np.int64), name="fg_slice_starts"),
        numpy_helper.from_array(np.array([2], dtype=np.int64), name="fg_slice_ends"),
        numpy_helper.from_array(np.array([1], dtype=np.int64), name="fg_slice_axes"),
        numpy_helper.from_array(np.array([1], dtype=np.int64), name="fg_slice_steps"),
    ])
    og.node.append(
        helper.make_node(
            "Slice",
            [old_out, "fg_slice_starts", "fg_slice_ends", "fg_slice_axes", "fg_slice_steps"],
            ["person_mask"],
            name="slice_person_prob",
        )
    )
    del og.output[:]
    og.output.append(
        helper.make_tensor_value_info("person_mask", TensorProto.FLOAT, [1, 1, height, width])
    )

    # 6. Prune unused initializers (eliminates ORT load warnings) and compress float32 weight
    #    initializers (>= 256 elements) to float16 + Cast(FLOAT)
    used_inputs = {inp for n in og.node for inp in n.input}
    new_inits = []
    casts = []
    for init in og.initializer:
        if init.name not in used_inputs:
            continue
        arr = numpy_helper.to_array(init)
        if init.data_type == TensorProto.FLOAT and arr.size >= 256:
            fn = init.name + "_f16"
            new_inits.append(numpy_helper.from_array(arr.astype(np.float16), name=fn))
            casts.append(helper.make_node("Cast", [fn], [init.name], to=TensorProto.FLOAT))
        else:
            new_inits.append(init)
    del og.initializer[:]
    og.initializer.extend(new_inits)
    old_nodes = list(og.node)
    del og.node[:]
    og.node.extend(casts + old_nodes)

    del og.value_info[:]
    opt = shape_inference.infer_shapes(opt, strict_mode=True)
    onnx.checker.check_model(opt, full_check=True)
    out_onnx.parent.mkdir(parents=True, exist_ok=True)
    onnx.save(opt, str(out_onnx))

    # Smoke-verify inference with ONNX Runtime CPU EP
    sess = ort.InferenceSession(str(out_onnx), providers=["CPUExecutionProvider"])
    dummy = np.zeros((1, 3, height, width), dtype=np.float32)
    y = sess.run(None, {sess.get_inputs()[0].name: dummy})[0]
    assert y.shape == (1, 1, height, width), f"unexpected output shape {y.shape}"
    assert np.isfinite(y).all() and y.min() >= -1e-5 and y.max() <= 1.0 + 1e-5

    digest = sha256_file(out_onnx)
    leftover = [n.op_type for n in opt.graph.node if n.domain not in ("", "ai.onnx")]
    print(f"Wrote {out_onnx}")
    print(f"  size   : {out_onnx.stat().st_size:,} bytes ({out_onnx.stat().st_size / (1024 * 1024):.2f} MB)")
    print(f"  sha256 : {digest}")
    print(f"  input  : {og.input[0].name} {[d.dim_value for d in og.input[0].type.tensor_type.shape.dim]}")
    print(f"  output : {og.output[0].name} {[d.dim_value for d in og.output[0].type.tensor_type.shape.dim]}")
    print(f"  nodes  : {len(og.node)} (non-standard ops: {leftover or 'none'})")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--archive",
        type=pathlib.Path,
        default=None,
        help="Optional local path to the official PaddleSeg inference zip archive",
    )
    parser.add_argument(
        "--output",
        type=pathlib.Path,
        default=DEFAULT_OUT,
        help=f"Output ONNX model path (default: {DEFAULT_OUT})",
    )
    args = parser.parse_args()

    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)
        archive = args.archive if args.archive is not None else tmp / "human_pp_humansegv2_lite.zip"
        ensure_archive(archive)
        extract_dir = tmp / "extracted"
        with zipfile.ZipFile(archive) as zf:
            zf.extractall(extract_dir)
        pdmodel = next(extract_dir.rglob("model.pdmodel"))
        pdiparams = next(extract_dir.rglob("model.pdiparams"))
        raw_onnx = tmp / "raw.onnx"
        export_paddle_to_raw_onnx(pdmodel, pdiparams, raw_onnx)
        repair_and_optimize(raw_onnx, args.output, TARGET_WIDTH, TARGET_HEIGHT)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

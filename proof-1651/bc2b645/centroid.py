"""Cursor position per frame: centroid of the pixels that differ from a render with the cursor hidden.
Usage: centroid.py nocursor_dir lo hi run_dir..."""
import sys
from pathlib import Path
import numpy as np
from PIL import Image

def load(p):
    return np.asarray(Image.open(p).convert("RGB"), dtype=np.int16)

ref, lo, hi, runs = Path(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]), sys.argv[4:]
print("frame " + " ".join(f"{Path(r).name:>22}" for r in runs) + "  dist(" + ",".join(Path(r).name for r in runs[1:]) + " to " + Path(runs[0]).name + ")")
for i in range(lo, hi + 1):
    n = f"f{i:04d}.png"
    if not (ref / n).exists():
        continue
    base = load(ref / n)
    cs = []
    for r in runs:
        p = Path(r) / n
        if not p.exists():
            cs.append(None); continue
        m = np.abs(load(p) - base).sum(axis=2) > 30
        ys, xs = np.nonzero(m)
        cs.append((xs.mean(), ys.mean()) if len(xs) else None)
    cells = " ".join(f"{'none':>22}" if c is None else f"({c[0]:7.1f},{c[1]:7.1f})".rjust(22) for c in cs)
    d = [("-" if (c is None or cs[0] is None) else f"{np.hypot(c[0]-cs[0][0], c[1]-cs[0][1]):.1f}") for c in cs[1:]]
    print(f"{i:5d} {cells}  {' '.join(d)}")

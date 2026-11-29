"""Framing shift between two proof runs: phase correlation of each common PNG (whole frame, grey)."""
import sys
from pathlib import Path
import numpy as np
from PIL import Image

def grey(p):
    return np.asarray(Image.open(p).convert("L"), dtype=np.float32)

def shift(a, b):
    fa, fb = np.fft.fft2(a - a.mean()), np.fft.fft2(b - b.mean())
    r = fa * np.conj(fb)
    r /= np.abs(r) + 1e-9
    c = np.fft.ifft2(r).real
    y, x = np.unravel_index(np.argmax(c), c.shape)
    def sub(m, p, n):  # parabola through the peak
        l, r_ = m[(p - 1) % n], m[(p + 1) % n]
        d = l - 2 * m[p] + r_
        return p + (0.5 * (l - r_) / d if d else 0.0)
    sy, sx = sub(c[:, x], y, c.shape[0]), sub(c[y, :], x, c.shape[1])
    if sy > c.shape[0] / 2: sy -= c.shape[0]
    if sx > c.shape[1] / 2: sx -= c.shape[1]
    return sx, sy

a, b = Path(sys.argv[1]), Path(sys.argv[2])
lo, hi = int(sys.argv[3]), int(sys.argv[4])
for pa in sorted(a.glob("f*.png")):
    i = int(pa.stem[1:])
    pb = b / pa.name
    if lo <= i <= hi and pb.exists():
        sx, sy = shift(grey(pa), grey(pb))
        print(f"{i} dx={sx:+.2f} dy={sy:+.2f}")

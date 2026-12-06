#!/usr/bin/env python3
"""What the screen really shows, from the photos: analyze.py <variant> [reference=e00-off]
The camera's tone curve per channel comes from the reference's grey ramp
(content sRGB 0..100 % in 11 steps): a reading becomes content-linear light.
A variant's box divided by the reference's same box (same place on the glass,
same vignetting) is what the filter did there."""
import json, os, sys

LAB = os.path.dirname(os.path.abspath(__file__))
SHOTS = os.path.join(LAB, "shots")


def s2l(c):
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def load(name):
    return json.load(open(os.path.join(SHOTS, name + ".json")))


def curve(ref):
    """Per channel: (camera reading, content linear) points, rising."""
    pts = []
    for ch in range(3):
        p = sorted((ref[f"grey{i * 10}"]["enc"][ch], s2l(round(255 * i / 10) / 255)) for i in range(11))
        pts.append(p)
    return pts


def lin(pts, ch, v):
    p = pts[ch]
    if v <= p[0][0]:
        return p[0][1] * v / max(p[0][0], 1e-6)
    for (x0, y0), (x1, y1) in zip(p, p[1:]):
        if v <= x1:
            return y0 + (y1 - y0) * (v - x0) / max(x1 - x0, 1e-6)
    (x0, y0), (x1, y1) = p[-2], p[-1]
    return y1 + (y1 - y0) * (v - x1) / max(x1 - x0, 1e-6)


def main():
    var = load(sys.argv[1])
    refname = sys.argv[2] if len(sys.argv) > 2 else "e00-off"
    ref = load(refname)
    pts = curve(ref)
    L = lambda r, k: [lin(pts, c, r[k]["enc"][c]) for c in range(3)]
    out = {}
    for k in ("paperfield", "white", "grey50light", "black", "red", "orange", "yellow", "green", "blue", "purple", "skin", "sky", "grey50", "grey20", "grey80"):
        v, r = L(var, k), L(ref, k)
        out[k] = {"lin": [round(x, 4) for x in v], "ratio": [round(a / b, 3) if b > 0.01 else None for a, b in zip(v, r)]}
    sheet = out["paperfield"]["lin"]
    refw = L(ref, "paperfield")
    rel = [a / b for a, b in zip(sheet, refw)]
    Y = lambda c: 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    ink = out["black"]["lin"]
    print(f"{sys.argv[1]} vs {refname}")
    print(f"  sheet (paper field / its own white): R {rel[0]:.3f} G {rel[1]:.3f} B {rel[2]:.3f}  -> Y {Y(rel):.3f}; blue/red {rel[2] / rel[0]:.3f}")
    print(f"  contrast sheet/ink (paper field vs black box): {Y(sheet) / max(Y(ink), 1e-5):.1f}:1   (ink Y {Y(ink):.5f})")
    for k in ("red", "green", "blue", "yellow", "skin", "sky"):
        c = out[k]["lin"]
        m = max(c) or 1
        print(f"  {k:7s} lin {[round(x, 3) for x in c]}  chroma-ish {(max(c) - min(c)) / m:.2f}")
    json.dump(out, open(os.path.join(SHOTS, sys.argv[1] + "-analysis.json"), "w"), indent=1)


if __name__ == "__main__":
    main()

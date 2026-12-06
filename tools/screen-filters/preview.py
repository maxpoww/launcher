#!/usr/bin/env python3
"""CPU twin of the paper / bw filter (SDR path), for a before|after PNG.
    preview.py <bw|paper> <in.ppm> <out.png> [strength]"""
import math, struct, sys, zlib

INK = (0.0116, 0.0070, 0.0040)
SHEET = (0.8469, 0.5029, 0.1878)
LUMA = (0.2126, 0.7152, 0.0722)


def s2l(c):
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def l2s(c):
    c = min(max(c, 0.0), 1.0)
    return c * 12.92 if c <= 0.0031308 else 1.055 * c ** (1 / 2.4) - 0.055


def fract(x):
    return x - math.floor(x)


def hsh(x, y):
    px, py = fract(x * 443.897), fract(y * 441.423)
    d = px * (py + 19.19) + py * (px + 19.19)
    px, py = px + d, py + d
    return fract((px + py) * px)


def vnoise(x, y):
    ix, iy = math.floor(x), math.floor(y)
    fx, fy = x - ix, y - iy
    fx, fy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)
    a, b = hsh(ix, iy), hsh(ix + 1, iy)
    c, d = hsh(ix, iy + 1), hsh(ix + 1, iy + 1)
    return (a + (b - a) * fx) + ((c + (d - c) * fx) - (a + (b - a) * fx)) * fy


def filt(name, rgb, x, y, k):
    lin = [s2l(v / 255) for v in rgb]
    yl = sum(a * b for a, b in zip(lin, LUMA))
    if name == "bw":
        out = [l + (yl - l) * k for l in lin]
    else:
        muted = [yl + (l - yl) * 0.06 for l in lin]
        muted = [min(max((min(max(m, 0), 1) ** (1 / 2.2) - 0.5) * 1.40 + 0.5, 0), 1) ** 2.2 + max(m - 1, 0) for m in muted]
        tooth = hsh(math.floor(x / 1.5), math.floor(y / 1.5)) - 0.5
        mottle = vnoise(x / 46, y / 170 * 0 + y / 46) * 0.6 + vnoise(x / 170, y / 170) * 0.4 - 0.5
        g = 1 + tooth * 0.06 + mottle * 0.07
        page = [(i + (s - i) * min(max(m, 0), 1)) * g for i, s, m in zip(INK, SHEET, muted)]
        out = [l + (p - l) * k for l, p in zip(lin, page)]
    return [round(l2s(v) * 255) for v in out]


def read_ppm(path):
    data = open(path, "rb").read()
    parts, i = [], 0
    while len(parts) < 4:
        while data[i:i + 1].isspace():
            i += 1
        if data[i:i + 1] == b"#":
            i = data.index(b"\n", i) + 1
            continue
        j = i
        while not data[j:j + 1].isspace():
            j += 1
        parts.append(data[i:j])
        i = j
    w, h = int(parts[1]), int(parts[2])
    return w, h, data[i + 1:i + 1 + w * h * 3]


def write_png(path, w, h, rows):
    raw = b"".join(b"\x00" + bytes(r) for r in rows)
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")
    open(path, "wb").write(png)


def main():
    name, src, dst = sys.argv[1:4]
    k = float(sys.argv[4]) if len(sys.argv) > 4 else 1.0
    w, h, px = read_ppm(src)
    rows = []
    for y in range(h):
        row = []
        for x in range(w):
            row += px[(y * w + x) * 3:(y * w + x) * 3 + 3]
        row += [128, 128, 128] * 6
        for x in range(w):
            row += filt(name, px[(y * w + x) * 3:(y * w + x) * 3 + 3], x, y, k)
        rows.append(row)
    write_png(dst, w * 2 + 6, h, rows)


if __name__ == "__main__":
    main()

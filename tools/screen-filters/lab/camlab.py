#!/usr/bin/env python3
"""The paper lab: photograph the TCL with the laptop's camera and measure it.
    camlab.py grab <name>            photo -> shots/<name>.jpg (+ .ppm)
    camlab.py calib <name>           find the 4 squares of calib.png -> homography.json
    camlab.py measure <name> [boxes] mean colour of chart boxes (screen px) in the photo
    camlab.py crop <name> <box> <out.png> [scale]   the box as the camera saw it
The camera's exposure and white balance must be locked (camctl.py)."""
import json, math, os, subprocess, sys

LAB = os.path.dirname(os.path.abspath(__file__))
FF = "/nix/store/3f1zw0jzxzkj43gxjipc2px2qilzznjp-ffmpeg-8.1.2-bin/bin/ffmpeg"
SHOTS = os.path.join(LAB, "shots")
os.makedirs(SHOTS, exist_ok=True)


def grab(name, skip=10, frames=1):
    jpg = os.path.join(SHOTS, name + ".jpg")
    # Several frames averaged lower the camera's own noise (tmix).
    vf = f"select=gte(n\\,{skip})" + (f",tmix=frames={frames}" if frames > 1 else "")
    subprocess.run([FF, "-hide_banner", "-loglevel", "error", "-f", "v4l2", "-input_format", "mjpeg",
                    "-video_size", "2592x1944", "-i", "/dev/video0", "-vf", vf,
                    "-frames:v", "1", "-update", "1", "-q:v", "2", "-y", jpg], check=True)
    subprocess.run([FF, "-hide_banner", "-loglevel", "error", "-i", jpg, "-f", "image2", "-c:v", "ppm",
                    "-y", os.path.join(SHOTS, name + ".ppm")], check=True)
    return jpg


def read_ppm(name):
    data = open(os.path.join(SHOTS, name + ".ppm"), "rb").read()
    fields, i = [], 0
    while len(fields) < 4:
        while data[i:i + 1].isspace():
            i += 1
        j = i
        while not data[j:j + 1].isspace():
            j += 1
        fields.append(data[i:j])
        i = j
    w, h = int(fields[1]), int(fields[2])
    return w, h, memoryview(data)[i + 1:]


def px(img, x, y):
    w, h, d = img
    x, y = min(max(int(x), 0), w - 1), min(max(int(y), 0), h - 1)
    o = (y * w + x) * 3
    return d[o], d[o + 1], d[o + 2]


def blobs(img, thresh=90, step=3):
    """Bright clusters (a coarse flood on a grid): their centroids, biggest first."""
    w, h, d = img
    seen, found = set(), []
    for y in range(0, h, step):
        for x in range(0, w, step):
            if (x, y) in seen or sum(px(img, x, y)) < thresh * 3:
                continue
            stack, pts = [(x, y)], []
            seen.add((x, y))
            while stack:
                cx, cy = stack.pop()
                pts.append((cx, cy))
                for nx, ny in ((cx + step, cy), (cx - step, cy), (cx, cy + step), (cx, cy - step)):
                    if 0 <= nx < w and 0 <= ny < h and (nx, ny) not in seen and sum(px(img, nx, ny)) >= thresh * 3:
                        seen.add((nx, ny))
                        stack.append((nx, ny))
            if len(pts) > 20:
                found.append((len(pts), sum(p[0] for p in pts) / len(pts), sum(p[1] for p in pts) / len(pts)))
    return sorted(found, reverse=True)


def solve(a, b):
    n = len(b)
    m = [row[:] + [b[i]] for i, row in enumerate(a)]
    for c in range(n):
        p = max(range(c, n), key=lambda r: abs(m[r][c]))
        m[c], m[p] = m[p], m[c]
        for r in range(n):
            if r != c:
                f = m[r][c] / m[c][c]
                m[r] = [x - f * y for x, y in zip(m[r], m[c])]
    return [m[i][n] / m[i][i] for i in range(n)]


def homography(src, dst):
    a, b = [], []
    for (x, y), (u, v) in zip(src, dst):
        a.append([x, y, 1, 0, 0, 0, -u * x, -u * y]); b.append(u)
        a.append([0, 0, 0, x, y, 1, -v * x, -v * y]); b.append(v)
    h = solve(a, b)
    return h + [1.0]


def project(h, x, y):
    d = h[6] * x + h[7] * y + h[8]
    return (h[0] * x + h[1] * y + h[2]) / d, (h[3] * x + h[4] * y + h[5]) / d


def s2l(c):
    c /= 255
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def mean_box(img, h, box, n=14):
    x0, y0, x1, y1 = box
    acc, lin = [0, 0, 0], [0.0, 0.0, 0.0]
    for j in range(n):
        for i in range(n):
            u, v = project(h, x0 + (x1 - x0) * (i + 0.5) / n, y0 + (y1 - y0) * (j + 0.5) / n)
            p = px(img, u, v)
            for k in range(3):
                acc[k] += p[k]
                lin[k] += s2l(p[k])
    m = n * n
    return [a / m for a in acc], [l / m for l in lin]


def main():
    cmd, name = sys.argv[1], sys.argv[2]
    meta = json.load(open(os.path.join(LAB, "boxes.json")))
    if cmd == "grab":
        frames = int(sys.argv[3]) if len(sys.argv) > 3 else 1
        print(grab(name, frames=frames))
    elif cmd == "calib":
        img = read_ppm(name)
        b = blobs(img)[:4]
        if len(b) < 4:
            sys.exit(f"found {len(b)} squares, not 4: {b}")
        cam = [(x, y) for _, x, y in b]
        # Order the camera points as tl, tr, br, bl (by their sums and differences).
        tl = min(cam, key=lambda p: p[0] + p[1]); br = max(cam, key=lambda p: p[0] + p[1])
        tr = max(cam, key=lambda p: p[0] - p[1]); bl = min(cam, key=lambda p: p[0] - p[1])
        scr = [meta["calib"][k] for k in ("tl", "tr", "br", "bl")]
        h = homography(scr, [tl, tr, br, bl])
        json.dump({"h": h, "cam": [tl, tr, br, bl]}, open(os.path.join(LAB, "homography.json"), "w"))
        print("squares in the photo:", [tuple(round(c) for c in p) for p in (tl, tr, br, bl)])
        W, H = meta["size"]
        print("screen corners land at:", [tuple(round(c) for c in project(h, x, y)) for x, y in ((0, 0), (W, 0), (W, H), (0, H))])
    elif cmd == "measure":
        img = read_ppm(name)
        h = json.load(open(os.path.join(LAB, "homography.json")))["h"]
        want = sys.argv[3].split(",") if len(sys.argv) > 3 else list(meta["boxes"])
        res = {}
        for k in want:
            enc, lin = mean_box(img, h, meta["boxes"][k])
            res[k] = {"enc": [round(v, 1) for v in enc], "lin": [round(v, 4) for v in lin], "Y": round(0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2], 4)}
        json.dump(res, open(os.path.join(SHOTS, name + ".json"), "w"), indent=1)
        for k, v in res.items():
            print(f"{k:12s} enc {v['enc']}  Y {v['Y']}")
    elif cmd == "crop":
        box, out = sys.argv[3], sys.argv[4]
        scale = sys.argv[5] if len(sys.argv) > 5 else "1"
        h = json.load(open(os.path.join(LAB, "homography.json")))["h"]
        x0, y0, x1, y1 = meta["boxes"][box] if box in meta["boxes"] else [int(v) for v in box.split(":")]
        pts = [project(h, x, y) for x, y in ((x0, y0), (x1, y0), (x1, y1), (x0, y1))]
        cx0, cy0 = min(p[0] for p in pts), min(p[1] for p in pts)
        cw, ch = max(p[0] for p in pts) - cx0, max(p[1] for p in pts) - cy0
        subprocess.run([FF, "-hide_banner", "-loglevel", "error", "-i", os.path.join(SHOTS, name + ".jpg"),
                        "-vf", f"crop={int(cw)}:{int(ch)}:{int(cx0)}:{int(cy0)},scale=iw*{scale}:-1", "-y", out], check=True)
        print(out)


if __name__ == "__main__":
    main()

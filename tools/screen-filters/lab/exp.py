#!/usr/bin/env python3
"""One experiment: put a screen shader on, photograph the TCL, measure.
    exp.py <name> <shader.frag|off> [chart.png]
Shows chart (default page-chart.png) through the open loupe (show file page.png),
applies the shader, waits, grabs 4 averaged frames, measures every box, writes
shots/<name>-small.jpg and crops of the text, the photo and the paper field."""
import json, os, subprocess, sys, time

LAB = os.path.dirname(os.path.abspath(__file__))
H = "/run/host/run/current-system/sw/bin/hyprctl"
sys.path.insert(0, LAB)
import camlab  # noqa: E402


def shader(path):
    val = "" if path == "off" else path
    subprocess.run([H, "eval", f'hl.config({{ ["decoration.screen_shader"] = "{val}" }})'], check=True, capture_output=True)
    # (Setting the shader does not always repaint the screen: a CTM change does,
    # Golem's HDR patch damages the whole monitor on it. The lab runs at identity.)
    time.sleep(0.3)
    subprocess.run([H, "hyprsunset", "identity"], capture_output=True)


def main():
    name, frag = sys.argv[1], sys.argv[2]
    chart = sys.argv[3] if len(sys.argv) > 3 else "page-chart.png"
    show = os.path.join(LAB, "page.png")
    want = open(os.path.join(LAB, chart), "rb").read()
    if open(show, "rb").read() != want:
        with open(show, "wb") as f:
            f.write(want)
        time.sleep(1.5)
    shader(frag)
    time.sleep(1.2)
    camlab.grab(name, frames=4)
    meta = json.load(open(os.path.join(LAB, "boxes.json")))
    img = camlab.read_ppm(name)
    h = json.load(open(os.path.join(LAB, "homography.json")))["h"]
    res = {}
    for k, box in meta["boxes"].items():
        enc, lin = camlab.mean_box(img, h, box)
        res[k] = {"enc": [round(v, 1) for v in enc], "lin": [round(v, 5) for v in lin],
                  "Y": round(0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2], 5)}
    res["_shader"] = frag
    json.dump(res, open(os.path.join(camlab.SHOTS, name + ".json"), "w"), indent=1)
    ff = camlab.FF
    jpg = os.path.join(camlab.SHOTS, name + ".jpg")
    subprocess.run([ff, "-hide_banner", "-loglevel", "error", "-i", jpg, "-vf", "crop=2200:1260:420:240,scale=1000:-1",
                    "-y", os.path.join(camlab.SHOTS, name + "-small.jpg")], check=True)
    w, b, g = res["white"]["Y"], res["black"]["Y"], res["grey50light"]["Y"]
    print(f"{name}: white enc {res['white']['enc']} Y {w:.4f} | black Y {b:.5f} | contrast {w / max(b, 1e-5):.1f}:1 | grey50 {g / max(w, 1e-5):.3f} of white")
    print(f"   paperfield enc {res['paperfield']['enc']}  red {res['red']['enc']} blue {res['blue']['enc']} yellow {res['yellow']['enc']}")


if __name__ == "__main__":
    main()

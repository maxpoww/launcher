#!/usr/bin/env python3
"""Write a Hyprland screen shader (decoration:screen_shader) for the screens of now.

    make_filter.py <bw|paper> [strength 0..1] [--out FILE]

Hyprland runs ONE screen shader on every screen, last, on what goes out:
an SDR screen's picture is sRGB, an HDR screen's is the PQ signal in BT.2020
with SDR white at that screen's sdrMaxLuminance. Only `wl_output` (the
monitor's id) tells them apart, so each screen's facts are written in here,
and the filter itself works in linear BT.709 light with white = 1: the same
look on both kinds of screen.
"""
import json, subprocess, sys

HYPRCTL = "/run/host/run/current-system/sw/bin/hyprctl"

FILTERS = {
    # Grey by the eye's weights, in light (not in the encoded signal).
    "bw": """
vec3 filterLinear(vec3 c, vec2 px) {
    float y = dot(c, LUMA);
    return mix(c, vec3(y), STRENGTH);
}""",
    # Paper: no glowing white and no black hole. Colours as old print gives
    # them (a fifth of their saturation, a firmer contrast), the page an amber
    # old paper with less blue, the ink a sepia near-black, and the grain: a fine
    # tooth and a soft mottle of fibres, fixed to the glass like a matte screen.
    "paper": """
const vec3 INK   = vec3(0.0116, 0.0070, 0.0040);   // #1C140D, sepia ink
const vec3 SHEET = vec3(0.8469, 0.5029, 0.1878);   // #EDBC78, amber paper (little blue)
const float SATURATION = 0.06;
const float CONTRAST = 1.40;   // an S round mid grey, in the eye's steps

float hash(vec2 p) {
    p = fract(p * vec2(443.897, 441.423));
    p += dot(p, p.yx + 19.19);
    return fract((p.x + p.y) * p.x);
}
float valueNoise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}
vec3 filterLinear(vec3 c, vec2 px) {
    float y = dot(c, LUMA);
    vec3 muted = mix(vec3(y), c, SATURATION);
    vec3 steps = pow(clamp(muted, 0.0, 1.0), vec3(1.0 / 2.2));
    muted = pow(clamp((steps - 0.5) * CONTRAST + 0.5, 0.0, 1.0), vec3(2.2)) + max(muted - 1.0, 0.0);
    // The page between ink and sheet, channel by channel.
    vec3 page = mix(INK, SHEET, clamp(muted, 0.0, 1.0)) + max(muted - 1.0, 0.0);
    // Grain: a fine tooth (about 1.5 px) and the fibres' mottle (tens of px).
    float tooth = hash(floor(px / 1.5)) - 0.5;
    float mottle = valueNoise(px / 46.0) * 0.6 + valueNoise(px / 170.0) * 0.4 - 0.5;
    page *= 1.0 + tooth * 0.06 + mottle * 0.07;
    return mix(c, page, STRENGTH);
}""",
}

TEMPLATE = """#version 300 es
// Standard: screen filter "{name}" at {strength:.2f}, made for these screens:
{screen_notes}
precision highp float;
in vec2 v_texcoord;
uniform sampler2D tex;
uniform int wl_output;
uniform vec2 screen_size;
layout(location = 0) out vec4 fragColor;

const float STRENGTH = {strength:.4f};
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

// Each screen: is its signal HDR (PQ, BT.2020), and its SDR white in nits.
void screenOf(int id, out bool hdr, out float white) {{
    hdr = false;
    white = 1.0;
{screen_cases}
}}

const float M1 = 0.1593017578125, M2 = 78.84375, C1 = 0.8359375, C2 = 18.8515625, C3 = 18.6875;
vec3 pqToNits(vec3 e) {{
    vec3 p = pow(clamp(e, 0.0, 1.0), vec3(1.0 / M2));
    return 10000.0 * pow(max(p - C1, 0.0) / (C2 - C3 * p), vec3(1.0 / M1));
}}
vec3 nitsToPq(vec3 n) {{
    vec3 y = pow(max(n, 0.0) / 10000.0, vec3(M1));
    return pow((C1 + C2 * y) / (1.0 + C3 * y), vec3(M2));
}}
vec3 srgbToLinear(vec3 c) {{
    return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c));
}}
vec3 linearToSrgb(vec3 c) {{
    c = clamp(c, 0.0, 1.0);
    return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
}}
// Column by column (GLSL): BT.709 <-> BT.2020, in light.
const mat3 TO_2020 = mat3(0.6274040, 0.0690970, 0.0163916, 0.3292820, 0.9195400, 0.0880132, 0.0433136, 0.0113612, 0.8955950);
const mat3 TO_709 = mat3(1.6604910, -0.1245505, -0.0181508, -0.5876411, 1.1328999, -0.1005789, -0.0728499, -0.0083494, 1.1187297);
{filter}

void main() {{
    vec4 src = texture(tex, v_texcoord);
    bool hdr;
    float white;
    screenOf(wl_output, hdr, white);
    vec3 lin = hdr ? max(TO_709 * (pqToNits(src.rgb) / white), 0.0) : srgbToLinear(src.rgb);
    vec2 px = v_texcoord * screen_size;
    vec3 outLin = filterLinear(lin, px);
    // (A half step of the signal's own noise: no banding in the soft parts.)
    float dither = (fract(sin(dot(px, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 1023.0;
    vec3 enc = hdr ? nitsToPq(TO_2020 * outLin * white) : linearToSrgb(outLin);
    fragColor = vec4(enc + dither, src.a);
}}
"""


def screens():
    out = subprocess.run([HYPRCTL, "monitors", "-j"], capture_output=True, text=True, check=True).stdout
    return json.loads(out)


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    out = sys.argv[sys.argv.index("--out") + 1] if "--out" in sys.argv else None
    if out in args:
        args.remove(out)
    if not args or args[0] not in FILTERS:
        sys.exit(__doc__)
    name = args[0]
    strength = float(args[1]) if len(args) > 1 else 1.0
    strength = min(max(strength, 0.0), 1.0)
    notes, cases = [], []
    for m in screens():
        hdr = m.get("colorManagementPreset") == "hdr"
        white = float(m.get("sdrMaxLuminance") or 203.0) if hdr else 1.0
        notes.append(f"//   {m['id']} {m['name']}: {'HDR, white ' + str(round(white)) + ' nits' if hdr else 'SDR'}")
        if hdr:
            cases.append(f"    if (id == {m['id']}) {{ hdr = true; white = {white:.1f}; }}")
    text = TEMPLATE.format(name=name, strength=strength, screen_notes="\n".join(notes),
                           screen_cases="\n".join(cases) or "    // (no HDR screen)", filter=FILTERS[name])
    if out:
        with open(out, "w") as f:
            f.write(text)
    else:
        sys.stdout.write(text)


if __name__ == "__main__":
    main()

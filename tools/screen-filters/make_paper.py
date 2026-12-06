#!/usr/bin/env python3
"""Paper, every knob explicit (the lab's generator; make_filter.py's frame).
    make_paper.py out.frag [key=value ...]
Keys (v13 = Max's tuned values are the defaults):
  sheet=EDBC78 ink=1C140D sat=0.06 contrast=1.40
  tooth=0.06 mottle=0.07 mscale=46 tint=0 fiber=0
  spread=0      ink spread (0..1): each pixel takes some of its darkest neighbour (in the signal)
  lamp=0        light falling off toward the corners (0..0.15)
  nits=0        HDR only: what white=1 emits, in nits (0 = the screen's SDR white)"""
import os, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import make_filter as mf  # noqa: E402

D = dict(sheet="EDBC78", ink="1C140D", sat="0.06", contrast="1.40", tooth="0.06", mottle="0.07", mscale="46",
         tint="0", fiber="0", spread="0", lamp="0", nits="0", invert="0", weight="1")


def s2l(c):
    c /= 255
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def lin(hexs):
    return ", ".join("%.4f" % s2l(int(hexs[i:i + 2], 16)) for i in (0, 2, 4))


def main():
    out = sys.argv[1]
    p = dict(D)
    per = {}
    for kv in sys.argv[2:]:
        k, v = kv.split("=")
        if "@" in k:
            base, scr = k.split("@")
            assert base in ("sheet", "nits"), k
            per.setdefault(base, {})[scr] = v
            continue
        assert k in D, k
        p[k] = v
    f = float
    ids = {m["name"]: m["id"] for m in mf.screens()}
    sheet_cases = "\n".join(f"    if (id == {ids[o]}) return vec3({lin(h)});   // {o} #{h}" for o, h in per.get("sheet", {}).items())
    cap_cases = "\n".join(f"    if (id == {ids[o]}) return {float(n):.1f};   // {o}" for o, n in per.get("nits", {}).items())
    density = "\n".join(f"    if (id == {m['id']}) return {m['width'] / max(m.get('physicalWidth') or 0, 1):.3f};"
                         for m in mf.screens() if (m.get("physicalWidth") or 0) > 50)
    body = f"""
const vec3 INK   = vec3({lin(p['ink'])});   // #{p['ink']}
const vec3 SHEET = vec3({lin(p['sheet'])});   // #{p['sheet']}
vec3 sheetOf(int id) {{
{sheet_cases}
    return SHEET;
}}
float capOf(int id) {{
{cap_cases}
    return {f(p['nits']):.1f};
}}
const float SATURATION = {f(p['sat']):.4f};
const float CONTRAST = {f(p['contrast']):.4f};
const float TOOTH = {f(p['tooth']):.4f}, MOTTLE = {f(p['mottle']):.4f}, MSCALE = {f(p['mscale']):.2f};
const float TINT = {f(p['tint']):.4f}, FIBER = {f(p['fiber']):.4f}, LAMP = {f(p['lamp']):.4f}, INVERT = {f(p['invert']):.1f}, WEIGHT = {f(p['weight']):.3f};
float pxPerMm(int id) {{
{density}
    return 6.4;
}}

// An integer hash (a few multiplies and xors on uint): far cheaper on the GPU
// than float fract chains (measured: the noise was most of the filter's cost).
float hash(vec2 q) {{
    uvec2 v = uvec2(ivec2(q) + 32768);
    uint h = v.x * 0x8da6b343u ^ v.y * 0xd8163841u;
    h = (h ^ (h >> 15)) * 0x2c1b3c6du;
    h ^= h >> 12;
    return float(h & 0xffffu) / 65535.0;
}}
float valueNoise(vec2 q) {{
    vec2 i = floor(q), u = fract(q);
    u = u * u * (3.0 - 2.0 * u);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), u.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), u.x), u.y);
}}
vec3 filterLinear(vec3 c, vec2 pxRaw) {{
    // The texture is the paper's, in millimetres: the same grain on every screen
    // (tuned on the TCL, 6.4 px/mm; the laptop's 9.4 px/mm gets the same sizes).
    vec2 px = pxRaw * (6.4 / pxPerMm(wl_output));
    float y = dot(c, LUMA);
    if (INVERT > 0.5) {{
        // Dark interfaces as paper: lightness turned over in the eye's steps.
        float yi = (1.0 - sqrt(clamp(y, 0.0, 1.0)));
        yi *= yi;
        // The ink's weight: letters' edges (half-covered pixels) pulled toward the ink.
        if (WEIGHT != 1.0) yi = pow(yi, WEIGHT);
        c = y > 1e-4 ? c * (yi / y) : vec3(yi);
        y = yi;
    }}
    vec3 muted = mix(vec3(y), c, SATURATION);
    // The S in the eye's steps: square root and square (gamma 2.0), no pow.
    vec3 steps = sqrt(clamp(muted, 0.0, 1.0));
    steps = clamp((steps - 0.5) * CONTRAST + 0.5, 0.0, 1.0);
    muted = steps * steps + max(muted - 1.0, 0.0);
    vec3 page = mix(INK, sheetOf(wl_output), clamp(muted, 0.0, 1.0)) + max(muted - 1.0, 0.0);
    float tooth = hash(floor(px / 1.5)) - 0.5;
    // The pulp's cloud from warped sines (a tenth of the cost of value noise, measured).
    vec2 mp = px * (46.0 / MSCALE);
    float w = sin(dot(mp, vec2(0.0213, 0.0157)) + 1.7 * sin(dot(mp, vec2(-0.0089, 0.0131))));
    float mottle = 0.4 * w * sin(dot(mp, vec2(0.0071, -0.0113)) + 0.9 * w);
    // Fibres: long thin streaks along the sheet (the paper machine's direction).
    float fib = FIBER > 0.0 ? valueNoise(vec2(px.x / 70.0, px.y / 6.0) + vec2(valueNoise(px / 300.0) * 9.0, 0.0)) - 0.5 : 0.0;
    page *= 1.0 + tooth * TOOTH + mottle * MOTTLE + fib * FIBER;
    // The pulp's cloud is warmer where it is darker (more fibre, older).
    page *= vec3(1.0, 1.0 - TINT * 0.4 * mottle, 1.0 - TINT * mottle);
    // A lamp above the page: light falls off toward the corners.
    vec2 d = (pxRaw / screen_size - vec2(0.5, 0.42)) * vec2(1.6, 1.0);
    page *= 1.0 - LAMP * dot(d, d);
    return mix(c, page, STRENGTH);
}}"""
    text = mf.TEMPLATE.format(name="paper-lab " + " ".join(f"{k}={v}" for k, v in p.items() if v != D[k]), strength=1.0,
                              screen_notes="\n".join(f"//   {m['id']} {m['name']}" for m in mf.screens()),
                              screen_cases="\n".join(
                                  f"    if (id == {m['id']}) {{ hdr = true; white = {float(m.get('sdrMaxLuminance') or 203):.1f}; }}"
                                  for m in mf.screens() if m.get("colorManagementPreset") == "hdr") or "    // (no HDR screen)",
                              filter=body)
    # Ink spread: in the signal, before decoding (min is the same in any monotone encoding).
    spread = float(p["spread"])
    if float(p["invert"]) > 0.5:
        # Inverted, the ink is what is LIGHT in the signal (light letters on a dark
        # window become dark letters on the sheet): spread the light, on dark.
        spread_body = f"""    float darkAround = 1.0 - smoothstep(0.40, 0.60, max(max(dark.r, dark.g), dark.b));
    src.rgb = mix(src.rgb, max(src.rgb, around), {spread:.3f} * darkAround);"""
    else:
        # Only dark on light: on a dark page the light letters are not ink (they would thin).
        spread_body = f"""    float lightAround = smoothstep(0.45, 0.75, max(max(around.r, around.g), around.b));
    src.rgb = mix(src.rgb, min(src.rgb, dark), {spread:.3f} * lightAround);"""
    if spread > 0:
        # Four reads: the four neighbours give both the darkest (the spread) and
        # the surroundings' lightness (the gate) — eight reads cost twice.
        text = text.replace("    vec4 src = texture(tex, v_texcoord);",
                            f"""    vec4 src = texture(tex, v_texcoord);
    vec2 one = 1.0 / screen_size;
    vec3 n1 = texture(tex, v_texcoord + vec2(one.x, 0.0)).rgb, n2 = texture(tex, v_texcoord - vec2(one.x, 0.0)).rgb;
    vec3 n3 = texture(tex, v_texcoord + vec2(0.0, one.y)).rgb, n4 = texture(tex, v_texcoord - vec2(0.0, one.y)).rgb;
    vec3 dark = min(min(n1, n2), min(n3, n4));
    vec3 around = max(max(n1, n2), max(n3, n4));
{spread_body}""")
    nits = float(p["nits"])
    if nits > 0 or per.get("nits"):
        # capOf: 0 = the screen's own SDR white (min with a huge number).
        text = text.replace("vec3 enc = hdr ? nitsToPq(TO_2020 * outLin * white)",
                            "float cap = capOf(wl_output);\n    vec3 enc = hdr ? nitsToPq(TO_2020 * outLin * (cap > 0.0 ? min(white, cap) : white))")
    text = text.replace("float dither = (fract(sin(dot(px, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 1023.0;",
                        "float dither = (hash(px + vec2(7.0, 3.0)) - 0.5) / 1023.0;")
    open(out, "w").write(text)


if __name__ == "__main__":
    main()

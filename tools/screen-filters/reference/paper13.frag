#version 300 es
// Standard: screen filter "paper" at 1.00, made for these screens:
//   0 eDP-1: HDR, white 1207 nits
//   1 DP-1: HDR, white 1405 nits
precision highp float;
in vec2 v_texcoord;
uniform sampler2D tex;
uniform int wl_output;
uniform vec2 screen_size;
layout(location = 0) out vec4 fragColor;

const float STRENGTH = 1.0000;
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

// Each screen: is its signal HDR (PQ, BT.2020), and its SDR white in nits.
void screenOf(int id, out bool hdr, out float white) {
    hdr = false;
    white = 1.0;
    if (id == 0) { hdr = true; white = 1207.0; }
    if (id == 1) { hdr = true; white = 1405.0; }
}

const float M1 = 0.1593017578125, M2 = 78.84375, C1 = 0.8359375, C2 = 18.8515625, C3 = 18.6875;
vec3 pqToNits(vec3 e) {
    vec3 p = pow(clamp(e, 0.0, 1.0), vec3(1.0 / M2));
    return 10000.0 * pow(max(p - C1, 0.0) / (C2 - C3 * p), vec3(1.0 / M1));
}
vec3 nitsToPq(vec3 n) {
    vec3 y = pow(max(n, 0.0) / 10000.0, vec3(M1));
    return pow((C1 + C2 * y) / (1.0 + C3 * y), vec3(M2));
}
vec3 srgbToLinear(vec3 c) {
    return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c));
}
vec3 linearToSrgb(vec3 c) {
    c = clamp(c, 0.0, 1.0);
    return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
}
// Column by column (GLSL): BT.709 <-> BT.2020, in light.
const mat3 TO_2020 = mat3(0.6274040, 0.0690970, 0.0163916, 0.3292820, 0.9195400, 0.0880132, 0.0433136, 0.0113612, 0.8955950);
const mat3 TO_709 = mat3(1.6604910, -0.1245505, -0.0181508, -0.5876411, 1.1328999, -0.1005789, -0.0728499, -0.0083494, 1.1187297);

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
}

void main() {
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
}

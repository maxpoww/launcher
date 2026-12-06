#version 300 es
// Standard: screen filter "paper-lab sheet=D6A246 ink=0D0804 contrast=1.55 tooth=0 mottle=0 spread=0.70 nits=182 invert=1 weight=1.5" at 1.00, made for these screens:
//   0 eDP-1
//   1 DP-1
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

const vec3 INK   = vec3(0.0040, 0.0024, 0.0012);   // #0D0804
const vec3 SHEET = vec3(0.6724, 0.3613, 0.0612);   // #D6A246
vec3 sheetOf(int id) {
    if (id == 0) return vec3(0.6445, 0.3916, 0.0802);   // eDP-1 #D2A850
    return SHEET;
}
float capOf(int id) {
    if (id == 0) return 137.0;   // eDP-1
    return 182.0;
}
const float SATURATION = 0.0600;
const float CONTRAST = 1.5500;
const float TOOTH = 0.0000, MOTTLE = 0.0000, MSCALE = 46.00;
const float TINT = 0.0000, FIBER = 0.0000, LAMP = 0.0000, INVERT = 1.0, WEIGHT = 1.500;
float pxPerMm(int id) {
    if (id == 0) return 9.412;
    if (id == 1) return 6.400;
    return 6.4;
}

// An integer hash (a few multiplies and xors on uint): far cheaper on the GPU
// than float fract chains (measured: the noise was most of the filter's cost).
float hash(vec2 q) {
    uvec2 v = uvec2(ivec2(q) + 32768);
    uint h = v.x * 0x8da6b343u ^ v.y * 0xd8163841u;
    h = (h ^ (h >> 15)) * 0x2c1b3c6du;
    h ^= h >> 12;
    return float(h & 0xffffu) / 65535.0;
}
float valueNoise(vec2 q) {
    vec2 i = floor(q), u = fract(q);
    u = u * u * (3.0 - 2.0 * u);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), u.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), u.x), u.y);
}
vec3 filterLinear(vec3 c, vec2 pxRaw) {
    // The texture is the paper's, in millimetres: the same grain on every screen
    // (tuned on the TCL, 6.4 px/mm; the laptop's 9.4 px/mm gets the same sizes).
    vec2 px = pxRaw * (6.4 / pxPerMm(wl_output));
    float y = dot(c, LUMA);
    if (INVERT > 0.5) {
        // Dark interfaces as paper: lightness turned over in the eye's steps.
        float yi = (1.0 - sqrt(clamp(y, 0.0, 1.0)));
        yi *= yi;
        // The ink's weight: letters' edges (half-covered pixels) pulled toward the ink.
        if (WEIGHT != 1.0) yi = pow(yi, WEIGHT);
        c = y > 1e-4 ? c * (yi / y) : vec3(yi);
        y = yi;
    }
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
}

void main() {
    vec4 src = texture(tex, v_texcoord);
    vec2 one = 1.0 / screen_size;
    vec3 n1 = texture(tex, v_texcoord + vec2(one.x, 0.0)).rgb, n2 = texture(tex, v_texcoord - vec2(one.x, 0.0)).rgb;
    vec3 n3 = texture(tex, v_texcoord + vec2(0.0, one.y)).rgb, n4 = texture(tex, v_texcoord - vec2(0.0, one.y)).rgb;
    vec3 dark = min(min(n1, n2), min(n3, n4));
    vec3 around = max(max(n1, n2), max(n3, n4));
    float darkAround = 1.0 - smoothstep(0.40, 0.60, max(max(dark.r, dark.g), dark.b));
    src.rgb = mix(src.rgb, max(src.rgb, around), 0.700 * darkAround);
    bool hdr;
    float white;
    screenOf(wl_output, hdr, white);
    vec3 lin = hdr ? max(TO_709 * (pqToNits(src.rgb) / white), 0.0) : srgbToLinear(src.rgb);
    vec2 px = v_texcoord * screen_size;
    vec3 outLin = filterLinear(lin, px);
    // (A half step of the signal's own noise: no banding in the soft parts.)
    float dither = (hash(px + vec2(7.0, 3.0)) - 0.5) / 1023.0;
    float cap = capOf(wl_output);
    vec3 enc = hdr ? nitsToPq(TO_2020 * outLin * (cap > 0.0 ? min(white, cap) : white)) : linearToSrgb(outLin);
    fragColor = vec4(enc + dither, src.a);
}

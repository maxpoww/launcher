//! SCREEN FILTERS (Max, 2026-12-06: "quiero trabajar los filtros para las
//! pantallas … un filtro B&N o un filtro que haga parecer una pantalla como si
//! fuera papel lo más posible"; then, the paper chosen by eye on both screens:
//! "on controls we need to set filter per screen, set them auto for different
//! times, etc. it have to be complete"). The page is `filters_page.rs`; the
//! whole study, the camera lab and every measured number are in
//! `docs/screen-shaders.md` — read it before touching the shader.
//!
//! WHERE A FILTER RUNS: Hyprland's `decoration:screen_shader`, ONE fragment
//! shader for every screen, run last on what goes out. An SDR screen hands it
//! the sRGB picture; an HDR screen (Golem's default on an HDR panel) hands it
//! the PQ signal in BT.2020 with SDR white at that screen's `sdrMaxLuminance`.
//! Only `wl_output` (the monitor's id) tells the screens apart, so the shader
//! is WRITTEN for the screens of now: each screen's facts (HDR or not, its
//! white, its pixels per millimetre) and its filter are baked in as a branch,
//! and every filter works in linear BT.709 light with white = 1.
//!
//! WHO KEEPS IT ON: the dock, as it keeps the night light (`screen.rs`):
//! [`assert`] makes the compositor wear what the settings say NOW — at the
//! dock's start, on every screen plugged in or out and every config read
//! again (a reload drops the option), when the night light changes (on an
//! HDR screen the night light is in the signal before the shader: Paper takes it
//! out, Black and white takes it out and puts it back as a warm grey), after each pick, and
//! when the day turns to night or back ([`App::filters_tick`], the lighting's
//! 30 s tick, which only compares two booleans). A new shader goes in a file
//! named by its content: Hyprland repaints every screen whole when the path
//! changes (its prop refresher, `REFRESH_SCREEN_SHADER`), and re-setting the
//! same path is not a reload.
//!
//! Captures (screenshots, the dock's colour sampling) are taken before the
//! shader: no screenshot ever shows a filter.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};
use tracing::info;

use crate::display::GolemSettings;
use crate::App;

/// What a screen wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    #[default]
    Off,
    Paper,
    Bw,
}

impl Kind {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Kind::Off => "off",
            Kind::Paper => "paper",
            Kind::Bw => "bw",
        }
    }

    pub(crate) fn from_key(k: &str) -> Option<Self> {
        match k {
            "off" => Some(Kind::Off),
            "paper" => Some(Kind::Paper),
            "bw" => Some(Kind::Bw),
            _ => None,
        }
    }
}

/// Paper's tuning on one screen: the same signal looks different on each
/// panel (Max's laptop read reddish and bright beside the TCL at the same
/// values), so each screen keeps its own. Levels 0–100, the page's sliders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PaperTune {
    /// The sheet's hue, red (0) to yellow (100): 26° to 56°.
    pub tone: u8,
    /// How much colour the sheet has: its saturation, white (0) to full amber.
    pub colour: u8,
    /// How much light the sheet gives: 25 to 300 nits, in the eye's steps.
    pub light: u8,
    /// The letters' weight: heavier strokes and their edges pulled to the ink.
    pub ink: u8,
    /// Dark windows become light paper (the picture's lightness turned over;
    /// photos become negatives).
    pub dark_windows: bool,
    /// The paper's grain and the pulp's soft clouds.
    pub texture: bool,
}

impl Default for PaperTune {
    fn default() -> Self {
        // The TCL's tuning of 2026-12-06 with the window colours left as they
        // are: an amber sheet near 76 nits, heavy dark letters, no grain.
        Self { tone: 35, colour: 55, light: 45, ink: 60, dark_windows: false, texture: false }
    }
}

/// One screen's filters: one by day, one at night (the same = always), and
/// its paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ScreenFilter {
    pub day: Kind,
    pub night: Kind,
    pub paper: PaperTune,
}

impl ScreenFilter {
    pub(crate) fn now(&self, night: bool) -> Kind {
        if night {
            self.night
        } else {
            self.day
        }
    }
}

/// The filters' choices, `filters` in `~/.config/golem/settings.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FilterChoice {
    /// Each screen by its rule selector (`Monitor::selector`).
    pub screens: BTreeMap<String, ScreenFilter>,
    /// When the night begins: an evening hour (local), or None = at dusk (the
    /// sun's place from the time zone, as the night light's).
    pub night_from: Option<u8>,
    /// When it ends: a morning hour, or None = at dawn.
    pub night_until: Option<u8>,
}

impl FilterChoice {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn of(&self, sel: &str) -> ScreenFilter {
        self.screens.get(sel).copied().unwrap_or_default()
    }

    /// Whether any screen wears something different at night.
    pub(crate) fn scheduled(&self) -> bool {
        self.screens.values().any(|f| f.day != f.night)
    }
}

// ------------------------------------------------------------------ night

/// Civil dusk, as the night light's (`screen.rs`).
const DUSK_DEG: f64 = -6.0;

/// Whether it is night for the filters, the local hour being `hour` and the
/// sun at `elevation` degrees (None: not known — dusk is taken as 20:00 and
/// dawn as 7:00). The day is cut at noon: after it the night has begun once it
/// is past its start (an hour, or dusk); before it, it lasts until its end.
pub(crate) fn is_night(c: &FilterChoice, hour: u8, elevation: Option<f64>) -> bool {
    let dark = |fallback: bool| elevation.map_or(fallback, |e| e < DUSK_DEG);
    if hour >= 12 {
        c.night_from.map_or_else(|| dark(hour >= 20), |h| hour >= h)
    } else {
        c.night_until.map_or_else(|| dark(hour < 7), |h| hour < h)
    }
}

/// [`is_night`] now.
pub(crate) fn night_now(c: &FilterChoice) -> bool {
    // SAFETY: `localtime_r` fills a caller-owned `tm`; `time` takes null.
    let hour = unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm.tm_hour as u8
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    is_night(c, hour, options_engine::sun_elevation_deg(now))
}

// ------------------------------------------------------------------ the screens

/// What the shader must know of one screen.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Facts {
    /// `wl_output` in the shader.
    pub id: i64,
    pub name: String,
    pub sel: String,
    /// It shows HDR: the shader gets the PQ signal.
    pub hdr: bool,
    /// Its SDR white, in nits (HDR only).
    pub white: f64,
    /// Pixels per millimetre (the grain is the paper's, in millimetres).
    pub px_mm: f64,
}

/// The screens of the compositor's `j/monitors` reply, as the shader sees them.
pub(crate) fn facts(json: &serde_json::Value) -> Vec<Facts> {
    let raw: BTreeMap<String, &serde_json::Value> =
        json.as_array().into_iter().flatten().filter_map(|m| Some((m["name"].as_str()?.to_owned(), m))).collect();
    crate::display::parse_monitors(json)
        .into_iter()
        .filter(|m| !m.mirror)
        .filter_map(|m| {
            let r = raw.get(&m.name)?;
            let hdr = r["colorManagementPreset"].as_str().is_some_and(|cm| cm.starts_with("hdr"));
            let width_mm = r["physicalWidth"].as_f64().unwrap_or(0.0);
            let px_mm = if width_mm > 50.0 { r["width"].as_f64().unwrap_or(0.0) / width_mm } else { 6.4 };
            Some(Facts {
                id: r["id"].as_i64()?,
                sel: m.selector(),
                name: m.name.clone(),
                hdr,
                white: r["sdrMaxLuminance"].as_f64().filter(|w| *w > 0.0).unwrap_or(203.0),
                px_mm: px_mm.clamp(2.0, 30.0),
            })
        })
        .collect()
}

// ------------------------------------------------------------------ paper's numbers

/// The ink: a warm near-black (#0D0804).
const INK: [f64; 3] = [0.00395, 0.00243, 0.00121];
/// The sheet's HSV value: its light is set by the cap, not by this.
const SHEET_V: f64 = 0.86;

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn hsv_to_rgb(h: f64, s: f64, v: f64) -> [f64; 3] {
    let h = (h.rem_euclid(360.0)) / 60.0;
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as u8 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

/// The sheet's hue in degrees.
pub(crate) fn hue_of(tone: u8) -> f64 {
    26.0 + 0.30 * f64::from(tone.min(100))
}

/// The light the sheet gives, in nits.
pub(crate) fn nits_of(light: u8) -> f64 {
    25.0 * 12f64.powf(f64::from(light.min(100)) / 100.0)
}

/// The sheet in linear light (white = 1), and its luminance.
pub(crate) fn sheet_of(p: &PaperTune) -> ([f64; 3], f64) {
    let rgb = hsv_to_rgb(hue_of(p.tone), f64::from(p.colour.min(100)) / 100.0, SHEET_V);
    let lin = rgb.map(srgb_to_linear);
    let y = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2];
    (lin, y)
}

/// The sheet as `#RRGGBB` (for the log and the page).
pub(crate) fn sheet_hex(p: &PaperTune) -> String {
    let rgb = hsv_to_rgb(hue_of(p.tone), f64::from(p.colour.min(100)) / 100.0, SHEET_V);
    format!("#{:02X}{:02X}{:02X}", (rgb[0] * 255.0).round() as u8, (rgb[1] * 255.0).round() as u8, (rgb[2] * 255.0).round() as u8)
}

/// The ink's weight: (spread, weight, contrast). Contrast rises with the weight
/// so a dark window's ground still reaches the full sheet.
fn ink_of(ink: u8) -> (f64, f64, f64) {
    let t = f64::from(ink.min(100)) / 100.0;
    (0.25 + 0.72 * t, 1.0 + 0.8 * t, 1.40 + 0.25 * t)
}

/// The night light's colour at `k` kelvin (hyprsunset's own formula, Tanner
/// Helland's): what a black-and-white HDR screen multiplies in, because the
/// screen shader replaces the pass Golem's HDR night light is drawn in.
pub(crate) fn night_rgb(k: u32) -> [f64; 3] {
    if k >= crate::screen::NEUTRAL_K {
        return [1.0, 1.0, 1.0];
    }
    let t = f64::from(k) / 100.0;
    let (r, g, b) = if t <= 66.0 {
        let g = (99.470_802_586_1 * t.ln() - 161.119_568_166_1).clamp(0.0, 255.0);
        let b = if t <= 19.0 { 0.0 } else { ((t - 10.0).ln() * 138.517_731_223_1 - 305.044_792_730_7).clamp(0.0, 255.0) };
        (255.0, g, b)
    } else {
        (
            (329.698_727_446 * (t - 60.0).powf(-0.133_204_759_2)).clamp(0.0, 255.0),
            (288.122_169_528_3 * (t - 60.0).powf(-0.075_514_849_2)).clamp(0.0, 255.0),
            255.0,
        )
    };
    [r / 255.0, g / 255.0, b / 255.0]
}

// ------------------------------------------------------------------ the shader

const HEAD: &str = r#"#version 300 es
precision highp float;
in vec2 v_texcoord;
uniform sampler2D tex;
uniform int wl_output;
uniform vec2 screen_size;
layout(location = 0) out vec4 fragColor;

const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);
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
// Column by column: BT.709 <-> BT.2020, in light.
const mat3 TO_2020 = mat3(0.6274040, 0.0690970, 0.0163916, 0.3292820, 0.9195400, 0.0880132, 0.0433136, 0.0113612, 0.8955950);
const mat3 TO_709 = mat3(1.6604910, -0.1245505, -0.0181508, -0.5876411, 1.1328999, -0.1005789, -0.0728499, -0.0083494, 1.1187297);
vec3 decode(vec3 e, bool hdr, float white) {
    return hdr ? max(TO_709 * (pqToNits(e) / white), 0.0) : srgbToLinear(e);
}
// An integer hash: far cheaper than float fract chains on the GPU (measured).
float hash(vec2 q) {
    uvec2 v = uvec2(ivec2(q) + 32768);
    uint h = v.x * 0x8da6b343u ^ v.y * 0xd8163841u;
    h = (h ^ (h >> 15)) * 0x2c1b3c6du;
    h ^= h >> 12;
    return float(h & 0xffffu) / 65535.0;
}
// A half step of the signal's own noise: no banding in the soft parts.
float dither(vec2 px) {
    return (hash(px + vec2(7.0, 3.0)) - 0.5) / 1023.0;
}

// THE NIGHT LIGHT (`nl`, its scale per channel in light): on an HDR screen it is
// already in the signal (Golem's HDR pass draws it, then this shader runs), so a
// filter takes it out first: Paper keeps its own warmth whatever the night
// light, and Black and white puts it back as the warm grey an SDR screen shows
// (there the night light is the hardware's, after this shader). SDR: (1, 1, 1).

// BLACK AND WHITE: grey by the eye's weights, in light.
vec4 bw(vec4 src, vec2 px, bool hdr, float white, vec3 nl) {
    vec3 g = vec3(dot(decode(src.rgb, hdr, white) / nl, LUMA)) * nl;
    vec3 enc = hdr ? nitsToPq(TO_2020 * g * white) : linearToSrgb(g);
    return vec4(enc + dither(px), src.a);
}

// PAPER (docs/screen-shaders.md §5): no glow (the sheet's light capped), a warm
// sheet and a warm near-black ink, colour nearly gone, an S in the eye's steps,
// heavier letters; optionally dark windows turned to light paper, and grain.
const vec3 INK = vec3(INK_R, INK_G, INK_B);
vec4 paper(vec4 src, vec2 px, bool hdr, float white, float cap, vec3 sheet,
           float contrast, float weight, float spread, bool invert, bool grain, float mm, vec2 gate, vec3 nl) {
    // Ink spread, in the signal (min and max commute with its encoding). The
    // ink is what is dark, or what is light when the page is turned over; only
    // where the surroundings are the page (`gate`: two levels, made into this
    // screen's signal on the CPU).
    vec2 one = 1.0 / screen_size;
    vec3 n1 = texture(tex, v_texcoord + vec2(one.x, 0.0)).rgb, n2 = texture(tex, v_texcoord - vec2(one.x, 0.0)).rgb;
    vec3 n3 = texture(tex, v_texcoord + vec2(0.0, one.y)).rgb, n4 = texture(tex, v_texcoord - vec2(0.0, one.y)).rgb;
    vec3 darkest = min(min(n1, n2), min(n3, n4));
    vec3 lightest = max(max(n1, n2), max(n3, n4));
    if (invert) {
        float darkAround = 1.0 - smoothstep(gate.x, gate.y, max(max(darkest.r, darkest.g), darkest.b));
        src.rgb = mix(src.rgb, max(src.rgb, lightest), spread * darkAround);
    } else {
        float lightAround = smoothstep(gate.x, gate.y, max(max(lightest.r, lightest.g), lightest.b));
        src.rgb = mix(src.rgb, min(src.rgb, darkest), spread * lightAround);
    }
    vec3 c = decode(src.rgb, hdr, white) / nl;
    float y = dot(c, LUMA);
    if (invert) {
        float yi = 1.0 - sqrt(clamp(y, 0.0, 1.0));
        yi *= yi;
        c = y > 1e-4 ? c * (yi / y) : vec3(yi);
        y = yi;
    }
    // The ink's weight: half-covered edge pixels pulled toward the ink.
    float yw = pow(clamp(y, 0.0, 1.0), weight);
    c = y > 1e-4 ? c * (yw / y) : vec3(yw);
    y = yw;
    vec3 muted = mix(vec3(y), c, 0.06);
    vec3 steps = sqrt(clamp(muted, 0.0, 1.0));
    steps = clamp((steps - 0.5) * contrast + 0.5, 0.0, 1.0);
    muted = steps * steps + max(muted - 1.0, 0.0);
    vec3 page = mix(INK, sheet, clamp(muted, 0.0, 1.0)) + max(muted - 1.0, 0.0);
    if (grain) {
        vec2 q = px * (6.4 / mm);
        float tooth = hash(floor(q / 1.5)) - 0.5;
        float w = sin(dot(q, vec2(0.0213, 0.0157)) + 1.7 * sin(dot(q, vec2(-0.0089, 0.0131))));
        float mottle = 0.4 * w * sin(dot(q, vec2(0.0071, -0.0113)) + 0.9 * w);
        page *= 1.0 + tooth * 0.06 + mottle * 0.07;
        page *= vec3(1.0, 1.0 - 0.18 * mottle, 1.0 - 0.45 * mottle);
    }
    vec3 enc = hdr ? nitsToPq(TO_2020 * page * min(white, cap)) : linearToSrgb(page * min(1.0, cap / 200.0));
    return vec4(enc + dither(px), src.a);
}
"#;

/// A level of light (white = 1) as this screen's signal: PQ at its white on an
/// HDR screen, sRGB on an SDR one.
fn encoded(s: &Facts, level: f64) -> f64 {
    if s.hdr {
        let y = (level * s.white / 10_000.0).max(0.0).powf(0.159_301_757_812_5);
        ((0.835_937_5 + 18.851_562_5 * y) / (1.0 + 18.6875 * y)).powf(78.843_75)
    } else {
        let l = level.clamp(0.0, 1.0);
        if l <= 0.003_130_8 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        }
    }
}

/// The ink spread's gate as this screen's signal: where the surroundings
/// count as the page (light ones; dark ones when the page is turned over).
fn gate_of(s: &Facts, invert: bool) -> [f64; 2] {
    let (lo, hi) = if invert { (0.025, 0.17) } else { (0.04, 0.65) };
    [encoded(s, lo), encoded(s, hi)]
}

/// What the night light did to this screen's signal before the shader, per
/// channel in light: Golem's HDR pass scales the light by hyprsunset's values to
/// the power 2.2 (`hyprland-hdr-default.patch`, `golemFinalMatrix`); on an SDR
/// screen nothing yet (the hardware's matrix comes after).
fn night_light(s: &Facts, night_k: u32) -> [f64; 3] {
    if !s.hdr {
        return [1.0; 3];
    }
    night_rgb(night_k).map(|v| v.powf(2.2).max(0.02))
}

fn glsl_bool(b: bool) -> &'static str {
    if b {
        "true"
    } else {
        "false"
    }
}

/// One screen's line in `main`, or None when it wears nothing.
fn branch(s: &Facts, f: &ScreenFilter, kind: Kind, night_k: u32) -> Option<String> {
    let call = match kind {
        Kind::Off => return None,
        Kind::Bw => {
            let n = night_light(s, night_k);
            format!("bw(src, px, {}, {:.1}, vec3({:.4}, {:.4}, {:.4}))", glsl_bool(s.hdr), s.white, n[0], n[1], n[2])
        }
        Kind::Paper => {
            let p = &f.paper;
            let (sheet, y) = sheet_of(p);
            let cap = nits_of(p.light) / y.max(1e-3);
            let (spread, weight, contrast) = ink_of(p.ink);
            let gate = gate_of(s, p.dark_windows);
            let nl = night_light(s, night_k);
            format!(
                "paper(src, px, {}, {:.1}, {:.1}, vec3({:.4}, {:.4}, {:.4}), {:.4}, {:.4}, {:.4}, {}, {}, {:.3}, vec2({:.4}, {:.4}), vec3({:.4}, {:.4}, {:.4}))",
                glsl_bool(s.hdr),
                s.white,
                cap,
                sheet[0],
                sheet[1],
                sheet[2],
                contrast,
                weight,
                spread,
                glsl_bool(p.dark_windows),
                glsl_bool(p.texture),
                s.px_mm,
                gate[0],
                gate[1],
                nl[0],
                nl[1],
                nl[2]
            )
        }
    };
    Some(format!("    if (wl_output == {}) {{ fragColor = {call}; return; }}   // {} ({})", s.id, s.name, kind.key()))
}

/// The shader for these screens, or None when no screen wears a filter.
pub(crate) fn shader(screens: &[Facts], c: &FilterChoice, night: bool, night_k: u32) -> Option<String> {
    let lines: Vec<String> = screens.iter().filter_map(|s| {
        let f = c.of(&s.sel);
        branch(s, &f, f.now(night), night_k)
    }).collect();
    if lines.is_empty() {
        return None;
    }
    let notes: String = screens
        .iter()
        .map(|s| format!("//   {} {}: {}\n", s.id, s.name, if s.hdr { format!("HDR, white {:.0} nits", s.white) } else { "SDR".to_owned() }))
        .collect();
    let head = HEAD
        .replace("INK_R", &format!("{:.5}", INK[0]))
        .replace("INK_G", &format!("{:.5}", INK[1]))
        .replace("INK_B", &format!("{:.5}", INK[2]));
    let (version, rest) = head.split_once('\n').unwrap_or((&head, ""));
    Some(format!(
        "{version}\n// Standard's screen filters (the dock writes this; Controls → Filters). Made for these screens:\n{notes}{rest}\nvoid main() {{\n    vec4 src = texture(tex, v_texcoord);\n    vec2 px = v_texcoord * screen_size;\n{}\n    fragColor = src;\n}}\n",
        lines.join("\n")
    ))
}

// ------------------------------------------------------------------ keeping it on

/// Where the dock writes its shaders.
pub(crate) fn dir() -> PathBuf {
    crate::palette::theme_dir().with_file_name("filters")
}

/// The file a shader text goes in: named by its content.
fn file_for(text: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    dir().join(format!("standard-{:016x}.frag", h.finish()))
}

/// Which side of the night the last look saw: 0 none yet, 1 day, 2 night.
static SIDE: AtomicU8 = AtomicU8::new(0);

/// Make the compositor wear what the filters say now. Idempotent; cheap when
/// nothing changed (two questions to the compositor).
pub(crate) fn assert() {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let c = GolemSettings::load().filters;
    let Some(json) = crate::hypr::monitors_json() else {
        return;
    };
    let screens = facts(&json);
    let night = night_now(&c);
    SIDE.store(if night { 2 } else { 1 }, Ordering::Relaxed);
    let night_k = crate::screen::ScreenState::load().temperature_k.unwrap_or(crate::screen::NEUTRAL_K);
    let want = match shader(&screens, &c, night, night_k) {
        Some(text) => {
            let path = file_for(&text);
            if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
                crate::persist::write_text("filters", &path, &text);
            }
            path.to_string_lossy().into_owned()
        }
        None => String::new(),
    };
    let now = crate::hypr::option_text("decoration:screen_shader").filter(|s| s != "[[EMPTY]]").unwrap_or_default();
    if now == want {
        return;
    }
    // (Nothing to wear: a shader of OURS comes off; someone else's — set in
    // their own config — is theirs.)
    if want.is_empty() && !std::path::Path::new(&now).starts_with(dir()) {
        return;
    }
    let lua_path = want.replace('\\', "\\\\").replace('"', "\\\"");
    crate::hypr::eval(&format!("hl.config({{ [\"decoration.screen_shader\"] = \"{lua_path}\" }})"));
    let worn: Vec<String> = screens
        .iter()
        .map(|s| {
            let f = c.of(&s.sel);
            match f.now(night) {
                Kind::Paper => format!("{} paper {} {:.0} nits", s.name, sheet_hex(&f.paper), nits_of(f.paper.light)),
                k => format!("{} {}", s.name, k.key()),
            }
        })
        .collect();
    info!("filters: {} ({})", worn.join(", "), if night { "night" } else { "day" });
    tidy(&want);
}

/// [`assert`] a moment from now, on a thread: a screen's rule just changed
/// (HDR, a resolution, a scale — `display::apply_all`), and the compositor's
/// reply says the new facts only once it has applied it. The newest ask wins.
pub(crate) fn assert_soon() {
    static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let me = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1200));
        if ASKED.load(Ordering::Relaxed) == me {
            assert();
        }
    });
}

/// The dock's old shaders go (the one worn stays; files not ours stay).
fn tidy(keep: &str) {
    let Ok(read) = std::fs::read_dir(dir()) else {
        return;
    };
    for e in read.flatten() {
        let p = e.path();
        let ours = p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("standard-") && n.ends_with(".frag"));
        if ours && p.to_string_lossy() != keep {
            let _ = std::fs::remove_file(&p);
        }
    }
}

impl App {
    /// The lighting's tick (every 30 s): day turned to night or back → the
    /// filters looked at again. Nothing else on the tick.
    pub(crate) fn filters_tick(&mut self) {
        let c = GolemSettings::load().filters;
        if !c.scheduled() {
            return;
        }
        let side = if night_now(&c) { 2 } else { 1 };
        if SIDE.load(Ordering::Relaxed) != side {
            assert();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tcl() -> Facts {
        Facts { id: 1, name: "DP-1".into(), sel: "desc:TCL 27R94".into(), hdr: true, white: 1405.0, px_mm: 6.4 }
    }

    fn laptop() -> Facts {
        Facts { id: 0, name: "eDP-1".into(), sel: "eDP-1".into(), hdr: true, white: 1207.0, px_mm: 9.4 }
    }

    #[test]
    fn no_filter_no_shader() {
        let c = FilterChoice::default();
        assert!(shader(&[tcl(), laptop()], &c, false, 4000).is_none());
        assert!(!c.scheduled());
    }

    #[test]
    fn each_screen_its_own_branch_and_off_passes_through() {
        let mut c = FilterChoice::default();
        c.screens.insert("desc:TCL 27R94".into(), ScreenFilter { day: Kind::Paper, night: Kind::Paper, paper: PaperTune::default() });
        c.screens.insert("eDP-1".into(), ScreenFilter { day: Kind::Off, night: Kind::Bw, paper: PaperTune::default() });
        let day = shader(&[tcl(), laptop()], &c, false, 4000).unwrap();
        assert!(day.contains("if (wl_output == 1) { fragColor = paper("));
        assert!(!day.contains("if (wl_output == 0)"));
        assert!(day.trim_end().ends_with("fragColor = src;\n}"));
        assert!(day.starts_with("#version 300 es\n"));
        let night = shader(&[tcl(), laptop()], &c, true, 4000).unwrap();
        assert!(night.contains("if (wl_output == 0) { fragColor = bw("));
        assert!(c.scheduled());
    }

    #[test]
    fn the_same_choice_writes_the_same_text_and_another_a_new_file() {
        let mut c = FilterChoice::default();
        c.screens.insert("eDP-1".into(), ScreenFilter { day: Kind::Paper, night: Kind::Paper, paper: PaperTune::default() });
        let a = shader(&[laptop()], &c, false, 6500).unwrap();
        assert_eq!(a, shader(&[laptop()], &c, false, 6500).unwrap());
        c.screens.get_mut("eDP-1").unwrap().paper.light = 60;
        let b = shader(&[laptop()], &c, false, 6500).unwrap();
        assert_ne!(file_for(&a), file_for(&b));
    }

    #[test]
    fn maxs_paper_comes_back_from_its_levels() {
        // The TCL as Max chose it (2026-12-06): #DBAA5E near 80 nits.
        let tcl = PaperTune { tone: 35, colour: 57, light: 47, ink: 62, dark_windows: true, texture: false };
        assert_eq!(sheet_hex(&tcl), "#DBAA5E");
        assert!((nits_of(tcl.light) - 80.0).abs() < 2.0);
        // The laptop: hue 50°, 54 %, near 67 nits.
        let lap = PaperTune { tone: 80, colour: 54, light: 40, ink: 62, dark_windows: true, texture: false };
        assert!((hue_of(lap.tone) - 50.0).abs() < 0.5);
        assert!((nits_of(lap.light) - 67.0).abs() < 2.0);
        let (spread, weight, contrast) = ink_of(62);
        assert!((spread - 0.70).abs() < 0.01 && (weight - 1.5).abs() < 0.01 && (contrast - 1.55).abs() < 0.01);
    }

    #[test]
    fn at_its_heaviest_ink_a_dark_ground_still_reaches_the_sheet() {
        // A terminal's ground (#1D2026, about 0.013 in light), turned over.
        let y: f64 = 0.013;
        for ink in [0u8, 50, 100] {
            let (_, weight, contrast) = ink_of(ink);
            let yi = (1.0 - y.sqrt()).powi(2).powf(weight);
            let step = ((yi.sqrt() - 0.5) * contrast + 0.5).clamp(0.0, 1.0);
            assert!(step >= 0.999, "ink {ink}: the ground reaches {step}");
        }
    }

    #[test]
    fn the_night_by_the_sun_or_by_hours() {
        let mut c = FilterChoice::default();
        // Dusk to dawn: the sun decides.
        assert!(is_night(&c, 19, Some(-10.0)));
        assert!(is_night(&c, 5, Some(-8.0)));
        assert!(!is_night(&c, 21, Some(2.0)));
        assert!(is_night(&c, 21, None) && !is_night(&c, 8, None));
        // 21:00 to 6:00.
        c.night_from = Some(21);
        c.night_until = Some(6);
        assert!(is_night(&c, 23, Some(40.0)));
        assert!(is_night(&c, 3, None));
        assert!(!is_night(&c, 20, Some(-30.0)));
        assert!(!is_night(&c, 6, Some(-30.0)));
        // Dusk to 7:00: the evening by the sun, the morning by the clock.
        c.night_from = None;
        c.night_until = Some(7);
        assert!(is_night(&c, 18, Some(-7.0)) && !is_night(&c, 18, Some(3.0)));
        assert!(is_night(&c, 6, Some(5.0)) && !is_night(&c, 7, Some(-9.0)));
    }

    #[test]
    fn the_old_night_keys_read_as_dusk_to_dawn() {
        // The first build's file (2026-12-06): "night":"sun","from":20,"until":7.
        let c: FilterChoice = serde_json::from_str(r#"{"screens":{},"night":"sun","from":20,"until":7}"#).unwrap();
        assert_eq!((c.night_from, c.night_until), (None, None));
        assert!(c.is_default());
    }

    #[test]
    fn the_night_light_is_taken_out_on_hdr_and_left_to_the_hardware_on_sdr() {
        let mut c = FilterChoice::default();
        c.screens.insert("eDP-1".into(), ScreenFilter { day: Kind::Bw, night: Kind::Bw, paper: PaperTune::default() });
        let hdr = shader(&[laptop()], &c, false, 4000).unwrap();
        // 4000 K: green 0.807 and blue 0.651 of hyprsunset's, to the power 2.2.
        assert!(hdr.contains("bw(src, px, true, 1207.0, vec3(1.0000, 0.6241, 0.3893))"), "{hdr}");
        let mut sdr = laptop();
        sdr.hdr = false;
        let s = shader(&[sdr], &c, false, 4000).unwrap();
        assert!(s.contains("vec3(1.0000, 1.0000, 1.0000))"));
        assert!(shader(&[laptop()], &c, false, 6500).unwrap().contains("vec3(1.0000, 1.0000, 1.0000))"));
    }

    #[test]
    fn the_spreads_gate_is_the_screens_own_signal() {
        let g = gate_of(&tcl(), false);
        // 0.04 and 0.65 of a 1405-nit white, in PQ.
        assert!((g[0] - 0.452).abs() < 0.01 && (g[1] - 0.742).abs() < 0.01, "{g:?}");
        let mut sdr = tcl();
        sdr.hdr = false;
        let g = gate_of(&sdr, true);
        assert!((g[0] - 0.173).abs() < 0.01 && (g[1] - 0.453).abs() < 0.01, "{g:?}");
    }

    #[test]
    fn the_night_light_colour_is_hyprsunsets() {
        assert_eq!(night_rgb(6500), [1.0, 1.0, 1.0]);
        let w = night_rgb(4000);
        assert!(w[0] == 1.0 && w[1] > 0.75 && w[1] < 0.85 && w[2] > 0.6 && w[2] < 0.7, "{w:?}");
    }

    #[test]
    fn the_screens_facts_from_the_compositor() {
        let json: serde_json::Value = serde_json::from_str(
            r#"[{"id":0,"name":"eDP-1","description":"BOE 0x0BCA","make":"BOE","model":"0x0BCA","width":3200,"height":2000,"refreshRate":120.0,"scale":2.0,"physicalWidth":340,"physicalHeight":220,"colorManagementPreset":"hdr","sdrMaxLuminance":1207,"availableModes":["3200x2000@120.00Hz"]},
                {"id":1,"name":"DP-1","description":"TCL 27R94 0x01","make":"TCL","model":"27R94","width":3840,"height":2160,"refreshRate":165.0,"scale":1.25,"physicalWidth":600,"physicalHeight":340,"colorManagementPreset":"srgb","availableModes":["3840x2160@165.00Hz"]}]"#,
        )
        .unwrap();
        let f = facts(&json);
        assert_eq!(f.len(), 2);
        assert!(f[0].hdr && f[0].white == 1207.0 && (f[0].px_mm - 9.41).abs() < 0.01);
        assert!(!f[1].hdr && f[1].id == 1 && f[1].sel == "desc:TCL 27R94 0x01");
    }

    /// Writes the shaders of every combination to `$FILTERS_SAMPLES` for a
    /// GLSL validator (`glslangValidator -S frag`): `cargo test -- --ignored
    /// filters_samples`.
    #[test]
    #[ignore]
    fn filters_samples() {
        let dir = std::path::PathBuf::from(std::env::var("FILTERS_SAMPLES").expect("FILTERS_SAMPLES"));
        std::fs::create_dir_all(&dir).unwrap();
        let mut sdr = tcl();
        sdr.hdr = false;
        for (n, (day, dark, texture)) in
            [(Kind::Paper, false, false), (Kind::Paper, true, true), (Kind::Bw, false, false)].into_iter().enumerate()
        {
            let mut c = FilterChoice::default();
            let paper = PaperTune { dark_windows: dark, texture, ..PaperTune::default() };
            c.screens.insert("desc:TCL 27R94".into(), ScreenFilter { day, night: day, paper });
            c.screens.insert("eDP-1".into(), ScreenFilter { day: Kind::Bw, night: Kind::Paper, paper });
            for (m, screens) in [vec![tcl(), laptop()], vec![sdr.clone(), laptop()]].into_iter().enumerate() {
                for night in [false, true] {
                    let text = shader(&screens, &c, night, 4000).unwrap();
                    std::fs::write(dir.join(format!("s{n}-{m}-{}.frag", u8::from(night))), text).unwrap();
                }
            }
        }
    }

    #[test]
    fn absent_filters_are_the_default_and_are_not_written() {
        let s: GolemSettings = serde_json::from_str("{}").unwrap();
        assert!(s.filters.is_default());
        assert!(!serde_json::to_string(&s).unwrap().contains("filters"));
    }
}

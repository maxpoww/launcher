# Screen shaders (filters) in Standard: the context

Everything learnt making the first two screen filters, **Black and white** and
**Paper**, so the next ones start from here instead of from zero. Written after a
night in the lab (2026-12-06, session d6d3377e): Max tuned Paper by eye
(v1 → v13), then left the TCL in front of the laptop's camera for two hours of
measured experiments (v14, v15). The tools are in `tools/screen-filters/`.

Max's ask, 2026-12-06: "quiero trabajar el filtros para las pantallas (por ejemplo
un filtro B&N o un filtro que haga parecer una pantalla como si fuera papel lo más
posible)", then "dame lo más parecido al papel cálido posible … después de papel
vamos a crear más shaders así que genera un contexto con la información necesaria
para poder crearlos teniendo en cuenta todo lo aprendido en este experimento".

## 1. Where a filter runs (Hyprland 0.55.4, read in its source)

- `decoration:screen_shader` = a path to a GLSL fragment shader applied to the
  **final picture of every screen**, at the very end (`OpenGL.cpp`, `endRender`
  ~l.800–840, `applyScreenShader` ~l.915, `renderToOutputInternal` ~l.1216).
  **One shader for all screens.** Set it live with
  `hyprctl eval 'hl.config({ ["decoration.screen_shader"] = "/path/x.frag" })'`;
  `""` turns it off. `hyprctl reload` (and so `rebuild-golem`) clears a value set
  this way: re-apply after any reload.
- Source format: `#version 300 es` (or `320 es`, which picks the 320 vertex
  shader), `precision highp float; in vec2 v_texcoord; uniform sampler2D tex;
  layout(location = 0) out vec4 fragColor;` (Hyprland's own `passthru.frag`).
- Uniforms it hands a screen shader: `tex`, `v_texcoord` (0..1), `wl_output`
  (int, the monitor's id: what tells screens apart), `screen_size` (also
  `fullSize`/`screenSize`, the screen's pixels), `time` and the pointer uniforms
  (`pointer_position`, …). **`time` and pointer uniforms raise an error overlay
  unless `debug:damage_tracking` is 0** (which costs a full redraw every frame):
  design static filters; anything that "moves" must be fixed to the pixel.
- **No other inputs.** No extra textures, no custom uniforms: a value a filter
  needs (a strength, a screen's white level) is written INTO the shader text by a
  generator, and changing it means writing a new file and setting the option again.
- **Captures never show it.** Screenshots, screencopy (grim, the dock's colour
  sampling, recordings) are taken before the final pass (`saveBufferForMirror`).
  You cannot screenshot a filter; judge it by eye or with the camera (§6).
- **Setting it does not reliably repaint.** The prop refresher forces full frames,
  but in the lab a filter set on a static screen often did not show until
  something repainted (a chart change, a CTM change). After applying, force a
  full repaint: on Golem's HDR screens a CTM set does it (Golem's patch damages
  the whole monitor on `setCTM`; `hyprctl hyprsunset temperature <current>` is a
  harmless way), else damage every monitor.
- Use a **new file name** for each version applied (paper13.frag, paper14.frag…):
  re-setting the same path is not a dependable reload.
- Cost only when something is drawn: **a still screen costs nothing** (measured: 0 %
  GPU with any filter on a static screen). See §4 for the cost under motion.
- `render:direct_scanout` is 0 on Golem: a fullscreen client never bypasses the
  shader (with scanout on, it would).

## 2. SDR and HDR screens (the essential part)

Golem turns HDR on by default on capable screens (the TCL 27R94 and the laptop's
eDP are both HDR, `colorManagementPreset hdr`, 10-bit, SDR white 1405 and 1207 nits).
What the shader receives differs:

| Screen | `tex` holds | The shader must |
|---|---|---|
| SDR | the sRGB-encoded picture | decode sRGB → linear, filter, encode sRGB |
| HDR | the **PQ (ST 2084) signal in BT.2020**, SDR white at the screen's `sdrMaxLuminance` nits | decode PQ → nits → ÷ white → BT.2020→BT.709, filter, back the same way |

Why: on an HDR screen `NEEDS_CM` is true and Hyprland draws twice: pass 1
converts the work buffer to the monitor's PQ description into a temp buffer,
pass 2 runs the screen shader on that (`renderToOutput` needs the texture's
image description id to equal the monitor's).

So **filters are written once, in linear BT.709 light with white = 1**
(`filterLinear(vec3 c, vec2 px)`), and a generator wraps them: it reads
`hyprctl monitors -j` and bakes, per `wl_output` id, whether the screen is HDR,
its SDR white in nits and its pixels per millimetre. The shader text is only
right for the screens it was made for: **regenerate when screens change** (a
screen plugged in or out, new ids, an HDR switch, a new SDR white).

Validated on the real TCL with the camera (§6): the target sheet colour shown
as plain content (filter off) and white seen through the filter read the same
within ~6 %. With the luminance cap (§5) at 420 nits the ratio was 0.32/0.30/0.28
per channel, the maths said 0.30. The PQ round trip is exact to 7×10⁻⁷ of a
10-bit code; the BT.709↔BT.2020 matrices invert each other.

Black and white checked the same way (each colour through the filter against its
exact grey shown as content, night light at identity): red #D32F2F 1.06/1.10/0.98,
green #388E3C 1.05/1.04/1.04, blue #1976D2 0.96/0.95/0.95 of the true grey, and
neutral (the same balance as the real grey). Within ±10 %: red comes out a little
light, blue a little dark on the HDR panel.

HDR highlights above SDR white (values > 1 after ÷ white) must pass through the
filter sensibly (paper adds what is above 1 back after its mapping).

## 3. Interactions found (traps)

- **The night light reaches a filter on HDR screens, BEFORE it** (corrected
  2026-12-06 after reading the source; the lab's first reading, "it does nothing",
  was wrong). With a screen shader on an HDR screen Hyprland draws two passes
  (`OpenGL.cpp`, `NEEDS_CM && HAS_FINAL_SHADER`): the colour conversion into the
  screen's PQ space, where Golem's `hyprland-hdr-default.patch` (`golemFinalMatrix`)
  scales the light by hyprsunset's values to the power 2.2, and then the shader on
  that. A filter that keeps only lightness (Paper, Black and white) erases the
  warmth and keeps the darkening: Paper was up to 31% darker at the warmest night
  light, and a compensation that multiplied the night light in gave it twice. So
  the dock's shaders take it out first (`nl`, `filters::night_light`): Paper keeps
  its own warmth whatever the night light; Black and white puts it back once, as
  the warm grey an SDR screen shows. On SDR screens the night light is the
  hardware's matrix, after the shader, so it still warms Paper there. ⚠ Never set
  hyprsunset from a lab script to force a repaint: the dock owns the night light,
  re-sends only warm values, and a stray 4000 K stayed on all day once (the dock's
  state said 6500). A new path for the shader is the repaint.
- **Local dimming (mini-LED, the TCL):** the panel dims zones around dark content.
  A white next to a big black box measures far darker than a white field.
  It is content-adaptive: a filter that darkens the picture changes it too.
- **One fullscreen window per desk:** a second fullscreen client takes it.
- **The ambient light sensor sees the screen.** With the TCL facing the laptop's
  top bezel it read 441 lux of the TCL's own light. Any "paper brightness follows
  the room" must guard against measuring itself.

## 4. Cost (Intel Iris Xe, RPL-P, measured)

Method: a 4K video playing full screen on one screen (constant repaint), GPU busy
from the RC6 counter (`/sys/class/drm/card2/gt/gt0/rc6_residency_ms`) and the
clock (`rps_act_freq_mhz`), 6 s each; work ≈ busy × clock. Runs vary ±7 points
between sessions: compare within one run. Laptop screen (3200×2000):

| Filter | Work (busy × MHz) | Over "no filter" |
|---|---|---|
| no filter | 271 / 275 | n/a |
| Black and white | 420 | +147 (the floor: extra pass + PQ decode/encode) |
| Paper v15 (spread, pulp, cap) | ~519 | +246 |
| Paper v13 | ~565 | +292 |
| Paper v14 | 764 | +491 |

Worst case, the whole 4K TCL scrolling at 165 Hz (a full-screen terminal printing
non-stop, every frame a full repaint):

| Filter | Work (busy × MHz) | Over "no filter" |
|---|---|---|
| no filter | 309 / 356 | n/a |
| Black and white | 519 | +190 |
| Paper v15 | ~825 (two runs) | +490 |
| Paper v13 | 1129 | +800, close to the GPU's ceiling |

v15 at the worst moment: ~80 % busy at ~1 GHz of a possible 1.5 GHz, so headroom;
frames dropped or not was not counted (the debug overlay does not draw on this build).
With only a video on the TCL, Paper v13 had pushed the GPU to 98 % at 1225 MHz.
What it was, taken apart:

- **Procedural noise dominated.** Two octaves of value noise (8 float hashes +
  bilinear) cost more than everything else: tooth only 512, 1 octave 662,
  2 octaves 901. **Warped sines** (2–3 `sin`, no hashes) gave the pulp's cloud
  for +45 instead of +390 and look the same to the eye and the camera.
- An integer hash (uint mul/xor) was barely cheaper than float `fract` chains:
  integer multiply is not free on Gen12.
- `pow` per channel costs: an S-curve in gamma 2.2 steps (2 `pow` × 3) → use
  `sqrt` and squaring (gamma 2.0): visually the same.
- Texture reads cost: ink spread with 8 reads → 4 reads (the same four neighbours
  give the darkest and the surroundings' lightness).
- `sin`-based dither was negligible; v15 uses the hash anyway.

Rules: keep a filter near Black and white's cost; no per-pixel float-hash chains;
no `pow` you can replace; few texture reads; do neighbour operations that are
monotone (min/max) on the encoded signal, before decoding (they commute with any
monotone encoding, so one decode suffices).

## 5. The paper recipe

What makes a screen read as paper (research, then checked in the lab):
1. **No glow.** Paper reflects: luminance ≈ illuminance × reflectance / π (about
   70 nits in a 300-lux room, about 220 under a reading lamp). The single biggest
   difference from a screen. v13's sheet emitted about 770 nits (0.55 × 1405).
2. **Warm, off-white sheet; ink that is not black** (printed paper is about 10–20:1).
3. **Muted colour** (a print's gamut is small). Max wants nearly none.
4. **Texture**: a fine tooth (≈0.2 mm) and the "formation", soft clouds of pulp
   (≈5–25 mm), warmer where denser. Fixed to the glass like a matte screen is right:
   it is the surface, not the content.
5. **Ink spread (dot gain)**: printed letters are heavier and softer than screen text.

Max's tuning by eye (v1 → v13), each live on his screens:

| Step | Max | Change |
|---|---|---|
| v1 | "me agrada pero…" | sheet #F3EEE2, ink #2B2926, saturation 33 % |
| v2 | "más contraste, menos saturación, blanco ámbar (papel antiguo / menor luz azul)" | sheet #EFD9AE, ink #241D16, sat 20 %, contrast ×1.2 |
| v3 | "hacelo más agresivo" | sheet #E9C892, ink #1C140D, sat 10 %, ×1.4, more grain |
| v4–v5 | "más ámbar, menos color" | sheet #E3B977 → #DEAE63, sat 4 % |
| v6–v7 | "más rojo" | sheet #E2A85F → #E59E5A |
| v8 | "un poco más de blanco" | sheet #E9AD73 (15 % toward white) |
| v9–v10 | "más ámbar" | sheet #EAB06A → #ECBB67 (hue 33° → 38°) |
| v11 | "un poco más de rojo y blanco" | sheet #EDBC78 (hue 35°, lightness 70 %) |
| v12–v13 | "apenas más saturación" → "dejá la saturación en 6 %" | **v13: sheet #EDBC78, ink #1C140D, sat 6 %, contrast ×1.4, tooth 0.06, mottle 0.07** |

Lab additions on top of v13, kept in **v15** (Max's colours untouched):

| Added | Value | Why (measured) |
|---|---|---|
| ink spread, gated | 0.35 | text reads printed (camera crops); gated to light surroundings: ungated it thinned light text on dark by 35 %, gated by 6 % |
| warm pulp | tint 0.45 | the cloud gets warmer where denser: more organic (camera, contrast ×3) |
| sheet luminance on HDR | white capped at 420 nits → sheet ≈ 230 nits | the glow; verified 0.30 of the uncapped sheet |
| texture in millimetres | per-screen px/mm | the laptop (9.4 px/mm) got a finer grain than the TCL (6.4 px/mm) |
| cheap noise | warped sines, int hash, sqrt curve, 4 reads | §4 |

Dark interfaces (Max's terminal is dark): normal Paper makes them a dark sepia
"night page" with amber letters. With `invert=1` (lightness turned over in the eye's
steps) the same terminal became a light amber sheet with dark brown letters: the
most paper-like picture of the whole night, photographed on the TCL, but it turns
photos and video into negatives. The right route is Paper mode switching Standard
to its light look (the terminal and every app that follows the palette flip, and
pictures stay pictures); inversion only as an explicit choice.
⚠ Anything done to the signal BEFORE the inversion turns over with it: the ink
spread (min of the neighbours, gated on light surroundings) thinned the inverted
letters. Inverted, it takes the MAX, gated on dark surroundings (`make_paper.py`
does it by itself when `invert=1`).

Max's morning tuning of the inverted sheet (2026-12-06): texture off ("así está
mejor"), then "bajá el blanco, más ámbar, menos brillo" twice and "el texto más
oscuro": sheet #EDBC78 → #E9B262 → #E6A852, white cap 420 → 340 → 280 nits (the
sheet 232 → 170 → 127 nits), ink #1C140D → #120A05, spread 0.35 → 0.45 (fixed).
Then "a little more amber, less bright" ×3 and "less red" ×2: sheet #DCA044 →
#D6A246 (hue 34° → 38°), the sheet ≈ 74 nits on the TCL. Then "darker text, like the
clock on the banner": contrast does NOT darken letters (their solid pixels are
already ink; what reads light is the half-covered edge pixels, which sit at the
curve's middle). What works: a WEIGHT curve on the inverted lightness (yi^1.5,
with contrast 1.55 so the window's ground still reaches the full sheet) — an edge
pixel half covered went from 37 % to 16 % of the way to the sheet — and heavier
strokes (spread 0.70). Then "amazing on the TCL, a little reddish and bright on
the laptop": the SAME signal looks different on each panel (the laptop's own
panel and HDR mapping): per-screen values, `sheet@eDP-1=D2A850 nits@eDP-1=137`
(hue 41°, ≈ 58 nits there). `reference/paper25-invert-amber.frag` is that state.
Rule for the product: Paper needs a per-screen sheet and brightness, tuned by eye
on each screen (or measured with the camera against a reference).

Then per screen: the TCL "verdoso" and the laptop "rojizo" (each moved its own way,
twice), the laptop "more green", both "more brightness", the TCL "less colour
(less amber)", "less brightness", "a bit more", "slightly less amber". **Max: "i
like it."** THE PAPER MAX CHOSE (2026-12-06, `reference/paper33-invert-amber.frag`):

    make_paper.py out.frag invert=1 tooth=0 mottle=0 tint=0 \
      ink=0D0804 contrast=1.55 weight=1.5 spread=0.70 \
      sheet=DBAA5E nits=179 sheet@eDP-1=CBB95E nits@eDP-1=138

| | TCL (DP-1, HDR, 1405 SDR white) | Laptop (eDP-1, HDR, 1207) |
|---|---|---|
| Sheet | #DBAA5E (hue 37°, saturation 57 %) | #CBB95E (hue 50°, saturation 54 %) |
| Sheet light | ≈ 80 nits | ≈ 67 nits |

Lessons from tuning it: Max adjusts in small words ("un toque", "a little"): steps of
about 2–3° of hue, 8–10 % of saturation, 12–15 % of brightness read as one step; a
step back is the midpoint between the last two. Keep hue and brightness fixed when
asked for "less colour" (lower HSV saturation, re-solve the cap for the same nits),
and keep the brightness fixed when the hue moves (a greener sheet is a brighter one).
Keep a new file per step (paperNN.frag): "go back" is then one line.

Tried and left out: a lamp falloff toward the corners (on a mini-LED it reads as
uneven backlight); fibres (invisible at 0.16 mm pixels, and they cost);
two-octave value noise (cost). Known limits: a dark interface becomes dark paper
(pair Paper with Standard's light look; inverting pixels ruins photos); very
light colours (yellow) vanish into the sheet; 1-px patterns darken (ink fills them).

## 6. The camera lab (how to repeat it)

The laptop's webcam pointed at the TCL turns "judge by eye" into numbers.
- Camera: `/dev/video0` (uvcvideo "Integrated Camera"), MJPEG up to 2592×1944.
  No `v4l2-ctl` on the box: `lab/camctl.py list|get|set` talks ioctl.
- **Lock it**: `auto_exposure=1`, `exposure_time_absolute` (100 = 10 ms for a white
  page at 1405 nits; 300 for paper capped at 420; 1250 is the maximum),
  `white_balance_automatic=0`, `white_balance_temperature=6500`,
  `backlight_compensation=0`, `exposure_dynamic_framerate=0`. Save `list` first and
  put every control back after (auto WB, auto exposure 3, backlight 1, dynamic 1).
- Its encoding is **nearly linear** (its gamma control 120 ≈ 1.2): ratios of raw
  readings ≈ ratios of light.
- **Its colour is not the eye's** on a quantum-dot panel (narrow primaries): the
  TCL's white reads magenta at 6500 K. Never trust absolute colour. Compare
  against the expected result shown as plain content (filter off), at the same
  place and exposure.
- Charts: `lab/charts.py` (SVG at 3840×2160 → `resvg` with Liberation Serif and Inter
  from the store), shown full screen in `loupe`; loupe reloads the file when it
  changes, so charts are swapped by overwriting one file. The camera saw the TCL's
  x ≲ 3560 of 3840: keep measured boxes inside.
- `lab/camlab.py calib` finds the four squares of `calib.png` → a homography, so any
  box in screen pixels is measured in the photo. `lab/exp.py <name> <frag|off>
  [chart]` = apply, repaint, photograph (4 frames averaged), measure every box.
  `lab/gpucost.py name=frag …` = the cost method of §4.
  (`lab/analyze.py`'s grey-ramp colorimetry is NOT valid on this panel: kept as a
  record of the mistake.) The scripts write next to themselves and carry the
  dev box's store paths (ffmpeg, hyprctl): copy `lab/` to a scratch folder to run.

## 7. Making the next shader (checklist)

1. Write `filterLinear(vec3 c, vec2 px)` for linear BT.709 light, white = 1, values
   above 1 passed through. Add it to `make_filter.py`'s `FILTERS` (or a generator
   like `make_paper.py` with explicit knobs).
2. Generate for the screens of now; `glslangValidator -S frag x.frag`
   (`/nix/store/…-glslang-*-bin/bin/glslangValidator`) before it reaches a screen.
3. First look without disturbing anyone: a CPU twin (`preview.py` style) on a
   test page, before/after PNG.
4. Live: set it with a new file name, force a repaint (§1).
5. With the camera, if colour or luminance matters: expected result as content
   vs through the filter, same box, same exposure.
6. Measure the cost (§4) against no filter and Black and white.
7. Tell the person what they will see that a screenshot will not.

## 8. Built: Controls → Filters (2026-12-06)

`crates/daemon/src/filters.rs` (the generator in Rust, the schedule, keeping it on)
and `filters_page.rs` (the page). Per screen: a filter by day and one at night (Off ·
Paper · Black and white), the night by the sun or by hours, Paper's own tuning per
screen (Tone, Colour, Brightness, Ink; Dark windows as paper; Texture). Re-applied at
the dock's start, after reloads, on screens plugged in or out, on night-light changes
and at dusk/dawn. A black-and-white HDR screen carries the night light in the shader.
The repo's CLAUDE.md has the details; the plan below was the starting point.

## 8b. Product plan as first written

- Controls → **Filters**: Off · Black and white · Paper, a strength; saved in
  settings.json; the dock owns a Rust port of the generator, writes
  `~/.local/state/golem/filters/<filter>-<hash>.frag`, applies it with `hl.config`
  + a repaint, and regenerates on `monitoradded`, `monitorremoved`,
  `configreloaded` and HDR/white changes; re-applies at its start.
- **Paper mode** = the filter + Standard's light look (else a dark desktop becomes
  dark paper) + its luminance: the sheet near "illuminance × reflectance / π"
  from the light sensor (guarding against the screen lighting it), with a floor;
  until then a fixed cap (v15: 420-nit white on HDR).
- Night light consistency (§3), ideally the SDR-space patch.
- Per-screen filters are possible with `wl_output` branching (one shader, a case each).

## Files

- `tools/screen-filters/make_filter.py`: the frame (HDR/SDR per screen, PQ,
  matrices, dither) + `bw` and the first `paper`.
- `tools/screen-filters/make_paper.py`: Paper with every knob (`sheet ink sat contrast
  tooth mottle mscale tint fiber spread lamp nits invert`); v15 =
  `make_paper.py out.frag spread=0.35 tint=0.45 nits=420`.
- `tools/screen-filters/preview.py`: CPU twin of the early paper/bw (SDR path).
- `tools/screen-filters/lab/`: the camera lab (§6) and the cost meter (§4).
- `tools/screen-filters/reference/`: paper13.frag, paper15.frag, bw.frag as applied
  on 2026-12-06 (made for eDP-1 = id 0 and DP-1 = id 1; regenerate for others).

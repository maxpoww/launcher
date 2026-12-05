//! THE STANDARD — the design tokens: one value per job, written ONCE, read by
//! every surface (StandardOS design standard 0.1, 05-Dec-2026; the sheet is
//! https://claude.ai/artifact/13wvkHTYp8FCWVAFPuipQB). A number written twice is
//! a defect. Each value comes from what macOS and Windows 11 both do, with
//! WCAG 2.2 as the floor; the reason for each is in the sheet's "Las catorce
//! decisiones" (D1–D14). THE KIT (`kit.rs`) builds its forms on these.
//!
//! The same values are written for the parts that are not this program —
//! Hyprland's config, the waveview plugin, the lock, Seam — from the same
//! sheet; a check compares them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

// ── D1 Corners: four radii (× the scale) ────────────────────────────────

/// What lives INSIDE a surface: rows, buttons, fields, tiles. The concentric
/// rule: a surface of 12 with 6 of margin leaves 6 inside.
pub(crate) const RADIUS_CONTROL: f32 = 6.0;
/// The surfaces that appear and go: boxes, menus, cards, notices.
pub(crate) const RADIUS_SURFACE: f32 = 12.0;
/// The windows' own curve (14 at power 3, a superellipse of 21; negative =
/// "draw the windows' curve", see [`crate::content::WINDOW_CORNER`]). Every
/// LARGE FREE surface takes it too: the dock, the lock's card, the overview's
/// frames, Quick Look (Max's "one curve").
pub(crate) const RADIUS_WINDOW: f32 = crate::content::WINDOW_CORNER;
/// A capsule (pills, switches, discs): the radius is half the height — no
/// constant; write `h / 2.0`.
pub(crate) fn radius_full(h: f32) -> f32 {
    h / 2.0
}

// ── D12 Strokes ─────────────────────────────────────────────────────────

/// Separators, outlines, an unfocused window's border (in [`line`]).
pub(crate) const STROKE_HAIRLINE: f32 = 1.0;
/// The keyboard focus ring, the focused window's border, a slider's track
/// (WCAG 2.4.13 asks 2 px).
pub(crate) const STROKE_FOCUS: f32 = 2.0;

// ── D4 / D5 Ink: black or white, in levels ──────────────────────────────

/// The primary ink's strength on a LIGHT look (black at 90 %, Windows 11's
/// value); on a dark look it is full white.
pub(crate) const INK_LIGHT: f32 = 0.90;
/// Supporting text: notes, descriptions, section headings, an unfocused
/// window's title. 60 % is the lowest level that gives 4.5 : 1 on every
/// Standard ground, glass over a white wallpaper included (measured).
pub(crate) const INK_SECONDARY: f32 = 0.60;
/// The quiet: placeholders, disabled controls, decorative symbols. Gives
/// 3 : 1, not 4.5 : 1 — never for something that must be read to act.
pub(crate) const INK_TERTIARY: f32 = 0.45;
/// 1 px lines: separators, outlines, the unfocused window's border.
pub(crate) const LINE: f32 = 0.12;

/// The surfaces apply a level as a MULTIPLIER of the look's primary ink
/// (`ink[3] * level`). On a light look that ink is black at 90 %, so the
/// multipliers are the levels over 0.9 — exactly the sheet's 60 % and 45 %
/// black. On a dark look (white, full) the same multipliers give 67 % and
/// 50 %: a little more than the sheet, the price of one number for both.
const SECONDARY_K: f32 = INK_SECONDARY / INK_LIGHT;
const TERTIARY_K: f32 = INK_TERTIARY / INK_LIGHT;

/// The same under "Increase contrast" (Controls → Accessibility): macOS
/// darkens borders and supporting text there; these keep the order.
const SECONDARY_K_MORE: f32 = 0.85;
const TERTIARY_K_MORE: f32 = 0.70;
const LINE_MORE: f32 = 0.30;

/// The primary ink as sRGB fractions on a `bright` (light) or dark look.
pub(crate) fn ink(bright: bool) -> [f32; 4] {
    if bright {
        [0.0, 0.0, 0.0, INK_LIGHT]
    } else {
        [1.0, 1.0, 1.0, 1.0]
    }
}

/// The ink at a `level` multiplier ([`ink_secondary`], [`ink_tertiary`],
/// [`line`]): black or white, its alpha the primary ink's times the level.
pub(crate) fn ink_at(bright: bool, level: f32) -> [f32; 4] {
    let i = ink(bright);
    [i[0], i[1], i[2], i[3] * level]
}

/// The multiplier that gives [`INK_SECONDARY`] on a light look, raised
/// under "Increase contrast".
pub(crate) fn ink_secondary() -> f32 {
    if increase_contrast() { SECONDARY_K_MORE } else { SECONDARY_K }
}

/// The multiplier that gives [`INK_TERTIARY`] on a light look, raised under
/// "Increase contrast".
pub(crate) fn ink_tertiary() -> f32 {
    if increase_contrast() { TERTIARY_K_MORE } else { TERTIARY_K }
}

/// [`LINE`], raised under "Increase contrast".
pub(crate) fn line() -> f32 {
    if increase_contrast() { LINE_MORE } else { LINE }
}

// ── D11 States ──────────────────────────────────────────────────────────

/// Under the pointer: a veil of the ink at 8 % — neutral, NEVER the accent
/// (Material 8 %, Windows 6 %). The accent is for what is chosen.
pub(crate) const STATE_HOVER: f32 = 0.08;
/// While pressed: a veil of the ink at 12 %.
pub(crate) const STATE_PRESSED: f32 = 0.12;
/// Chosen / current / on: the accent's tint at this alpha, light look.
pub(crate) const ACCENT_TINT_LIGHT: f32 = 0.16;
/// … and on a dark look.
pub(crate) const ACCENT_TINT_DARK: f32 = 0.22;

/// The accent tint's alpha on a `bright` (light) or dark look.
pub(crate) fn accent_tint_alpha(bright: bool) -> f32 {
    if bright { ACCENT_TINT_LIGHT } else { ACCENT_TINT_DARK }
}

/// The hover veil as a colour: the ink at [`STATE_HOVER`].
pub(crate) fn hover_veil(bright: bool) -> [f32; 4] {
    let i = ink(bright);
    [i[0], i[1], i[2], STATE_HOVER]
}

/// The pressed veil as a colour: the ink at [`STATE_PRESSED`].
pub(crate) fn pressed_veil(bright: bool) -> [f32; 4] {
    let i = ink(bright);
    [i[0], i[1], i[2], STATE_PRESSED]
}

// ── D9 Materials ────────────────────────────────────────────────────────

/// The thin glass of what is ALWAYS there: the dock, the bar's pills.
pub(crate) const GLASS_BAR: f32 = 0.50;
/// The glass of what appears and goes: boxes, menus, the card, notices. 80 %
/// is the lowest opacity at which secondary text keeps 4.5 : 1 over a white
/// wallpaper (the card at .72 gave 3.7 : 1).
pub(crate) const GLASS_SURFACE: f32 = 0.80;
/// Solid: long reading, slow machines, and everyone under "Reduce
/// transparency".
pub(crate) const SOLID: f32 = 1.0;
/// The veil under something that asks for an answer before going on
/// (Windows: black at 30 %).
pub(crate) const SMOKE: f32 = 0.30;

/// [`GLASS_BAR`], or solid under "Reduce transparency".
pub(crate) fn glass_bar() -> f32 {
    if reduce_transparency() { SOLID } else { GLASS_BAR }
}

/// [`GLASS_SURFACE`], or solid under "Reduce transparency".
pub(crate) fn glass_surface() -> f32 {
    if reduce_transparency() { SOLID } else { GLASS_SURFACE }
}

// ── D2 / D3 Type ────────────────────────────────────────────────────────

/// The interface's letter (GNOME's Adwaita Sans is Inter; Apple's and
/// Microsoft's cannot be shipped). Two weights only: 400 and 600.
pub(crate) const FONT_FAMILY: &str = "Inter";
/// The one emphasis: semibold. No bold, no italic, no sustained capitals.
pub(crate) const WEIGHT_STRONG: u16 = 600;
/// Notes and supporting data — the floor: nothing smaller.
pub(crate) const TYPE_CAPTION: f32 = 11.0;
/// Names under icons, short labels.
pub(crate) const TYPE_LABEL: f32 = 12.0;
/// The default text: menus, Files, lists (macOS's body).
pub(crate) const TYPE_BODY: f32 = 13.0;
/// Rows and controls of Controls, text read sitting down.
pub(crate) const TYPE_EMPHASIS: f32 = 15.0;
/// The bar's family: pills, notices, the gear.
pub(crate) const TYPE_TITLE: f32 = 17.0;
/// A module's or a large section's name.
pub(crate) const TYPE_TITLE_LARGE: f32 = 22.0;
/// A whole page's title.
pub(crate) const TYPE_DISPLAY: f32 = 26.0;

// ── D13 Motion: rates of the exponential ease (95 % in 3 / rate s) ──────

/// Answering the pointer, and everything that LEAVES (~115 ms).
pub(crate) const TEMPO_QUICK: f32 = 40.0;
/// What ARRIVES: boxes, menus, panels, cards (~230 ms).
pub(crate) const TEMPO_STANDARD: f32 = 20.0;
/// The large or background: the bar changing shape, a page turning, a
/// reflow (~350 ms). The ceiling: nothing takes over 400 ms to come to rest.
pub(crate) const TEMPO_CALM: f32 = 13.0;
/// The windows' spring (Hyprland's "easy" curve, mass 1): stiffness …
pub(crate) const WINDOW_SPRING_K: f32 = 322.87;
/// … and damping.
pub(crate) const WINDOW_SPRING_C: f32 = 33.69;

// ── D14 Delays ──────────────────────────────────────────────────────────

/// Before a name shows under the pointer (after the first, neighbours show
/// at once).
pub(crate) const DELAY_NAME: Duration = Duration::from_millis(500);
/// Before something opens because the pointer rested on it.
pub(crate) const DELAY_INTENT: Duration = Duration::from_millis(300);
/// Before something hides once the pointer left — and before a bar hidden at
/// an edge shows.
pub(crate) const DELAY_LEAVE: Duration = Duration::from_millis(500);

// ── D10 Unfocused windows ───────────────────────────────────────────────

/// How dark a window out of focus goes: none (macOS, Windows and GNOME all
/// keep its content as it is; the frame says it). One value for Hyprland,
/// the title bars and Seam.
pub(crate) const DIM_UNFOCUSED: f32 = 0.0;
/// … and when the person asks for the dimming (Controls).
pub(crate) const DIM_UNFOCUSED_ON: f32 = 0.20;

static DIM_ASKED: AtomicBool = AtomicBool::new(false);

/// The person's "Dim windows out of focus" (Controls; off as shipped).
pub(crate) fn set_dim_unfocused(on: bool) {
    DIM_ASKED.store(on, Ordering::Relaxed);
}

/// How dark an unfocused window goes now: [`DIM_UNFOCUSED`], or
/// [`DIM_UNFOCUSED_ON`] when the person asked for the dimming.
pub(crate) fn dim_unfocused() -> f32 {
    if DIM_ASKED.load(Ordering::Relaxed) { DIM_UNFOCUSED_ON } else { DIM_UNFOCUSED }
}

// ── Space and targets ───────────────────────────────────────────────────

/// The unit: every space is a multiple of 4.
pub(crate) const SPACE_1: f32 = 4.0;
pub(crate) const SPACE_2: f32 = 8.0;
pub(crate) const SPACE_3: f32 = 12.0;
pub(crate) const SPACE_4: f32 = 16.0;
pub(crate) const SPACE_6: f32 = 24.0;
pub(crate) const SPACE_8: f32 = 32.0;
/// The smallest side of anything the pointer acts on (WCAG 2.5.8), or 24
/// between centres.
pub(crate) const TARGET_MIN: f32 = 24.0;

// ── The two accessibility switches the standard adds ────────────────────

static REDUCE_TRANSPARENCY: AtomicBool = AtomicBool::new(false);
static INCREASE_CONTRAST: AtomicBool = AtomicBool::new(false);

/// "Reduce transparency" (Controls → Accessibility): every glass is solid.
pub(crate) fn set_reduce_transparency(on: bool) {
    REDUCE_TRANSPARENCY.store(on, Ordering::Relaxed);
}

/// Whether every glass is solid (asked, or implied by "Increase contrast").
pub(crate) fn reduce_transparency() -> bool {
    REDUCE_TRANSPARENCY.load(Ordering::Relaxed) || increase_contrast()
}

/// "Increase contrast" (Controls → Accessibility): stronger supporting
/// text and lines, and no glass.
pub(crate) fn set_increase_contrast(on: bool) {
    INCREASE_CONTRAST.store(on, Ordering::Relaxed);
}

/// Whether "Increase contrast" is on.
pub(crate) fn increase_contrast() -> bool {
    INCREASE_CONTRAST.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance of an sRGB colour.
    fn lum(c: [f32; 3]) -> f32 {
        let l = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
    }

    fn ratio(a: [f32; 3], b: [f32; 3]) -> f32 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// `ink` at `alpha` laid over `ground`.
    fn over(ink: [f32; 3], alpha: f32, ground: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|i| ink[i] * alpha + ground[i] * (1.0 - alpha))
    }

    fn hex(h: u32) -> [f32; 3] {
        [(h >> 16) as f32 / 255.0, ((h >> 8) & 0xff) as f32 / 255.0, (h & 0xff) as f32 / 255.0]
    }

    /// The Standard palette's grounds (base00, base01, base02) and the glass
    /// over a white and a black wallpaper.
    fn grounds(bright: bool) -> Vec<[f32; 3]> {
        if bright {
            let glass = over(hex(0xeae7e0), GLASS_SURFACE, [1.0; 3]);
            vec![hex(0xeae7e0), hex(0xdcd9d1), hex(0xcecbc2), glass]
        } else {
            let glass_w = over(hex(0x1a1a1f), GLASS_SURFACE, [1.0; 3]);
            vec![hex(0x16171a), hex(0x1d2026), hex(0x2a2e35), glass_w]
        }
    }

    #[test]
    fn secondary_ink_reads_on_every_ground() {
        for bright in [true, false] {
            let i = ink(bright);
            for g in grounds(bright) {
                let c = over([i[0], i[1], i[2]], i[3] * SECONDARY_K, g);
                let r = ratio(c, g);
                assert!(r >= 4.5, "ink-secondary {r:.2}:1 on {g:?} (bright={bright})");
            }
        }
    }

    #[test]
    fn tertiary_ink_is_seen_on_every_ground() {
        for bright in [true, false] {
            let i = ink(bright);
            for g in grounds(bright) {
                let c = over([i[0], i[1], i[2]], i[3] * TERTIARY_K, g);
                let r = ratio(c, g);
                assert!(r >= 3.0, "ink-tertiary {r:.2}:1 on {g:?} (bright={bright})");
            }
        }
    }

    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn levels_keep_their_order() {
        assert!(INK_SECONDARY > INK_TERTIARY && INK_TERTIARY > LINE);
        assert!(SECONDARY_K_MORE > SECONDARY_K && TERTIARY_K_MORE > TERTIARY_K && LINE_MORE > LINE);
        assert!(SECONDARY_K_MORE <= 1.0 && SECONDARY_K > TERTIARY_K);
        // On a light look the multipliers land exactly on the sheet's levels.
        assert!((INK_LIGHT * SECONDARY_K - 0.60).abs() < 1e-6 && (INK_LIGHT * TERTIARY_K - 0.45).abs() < 1e-6);
        assert!(STATE_PRESSED > STATE_HOVER);
        assert!(GLASS_SURFACE > GLASS_BAR && SOLID > GLASS_SURFACE);
        assert!(TEMPO_QUICK > TEMPO_STANDARD && TEMPO_STANDARD > TEMPO_CALM);
        // Nothing takes over 400 ms to come to rest (95 % in 3 / rate s).
        assert!(3.0 / TEMPO_CALM <= 0.4);
    }

    #[test]
    fn the_window_spring_settles_without_bounce_under_400ms() {
        let zeta = WINDOW_SPRING_C / (2.0 * WINDOW_SPRING_K.sqrt());
        assert!(zeta > 0.9 && zeta <= 1.0, "damping ratio {zeta}");
        let settle = 4.0 / (zeta * WINDOW_SPRING_K.sqrt());
        assert!(settle < 0.4, "settles in {settle} s");
    }
}

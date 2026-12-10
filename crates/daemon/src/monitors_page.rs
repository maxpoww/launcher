//! THE MONITORS PAGE (Max, 2026-10-21; the lab
//! https://claude.ai/artifact/R8qrwi81LUvQnvVYuHjZJ1): the control panel's
//! page for the screens. A drawing of them, to arrange by dragging (their
//! sides stick to each other's, their ends line up) and to turn by a
//! corner; the screen picked in it named under it with its Resolution and
//! Scale; then, with more than one screen, how they work together —
//! Screens (Extend · Mirror · Isolated), where the Options bar and the Dock
//! are (Main screen · Every screen · Follows you) and what a closed lid
//! does.
//!
//! THE PAGE FIRST, THE FEATURES ONE BY ONE (the Launcher page's way, Max
//! 2026-10-20): every choice here is SAVED (`settings.json`'s `monitors`,
//! [`MonitorsChoice`]) and drawn. Applied so far: RESOLUTION AND SCALE, per
//! screen (Max, 2026-10-21: "now make resolution and scale work per
//! monitor") — the picked screen's, live, through the display settings'
//! own way ([`crate::display`]: a resolution is tried and goes back by
//! itself unless kept; a scale is made under a dissolve), the page showing
//! what the screen has; and THE ARRANGEMENT (Max, 2026-10-21: "now make
//! the arrange work, drag and spin the real monitors"): a drop or a turn
//! puts every screen where the drawing has it, turned as it has it, in one
//! go, and saves those places and turns as the screens' own rules
//! (`DisplayChoice::position`, `transform`), so they come back so. And
//! MIRROR (Max, 2026-11-12: "hace mirror funcionar"): every other screen
//! shows the main one (`App::monitors_screens_apply`; the compositor's own
//! mirror, kept in the screens' rules as `mirror = <the main one>`), Extend
//! or Isolated gives each its picture, its place and its desks back
//! (`monitors_desks_home`). A mirror is no output for the programs: the
//! page reads the screens with mirrors (`display::monitors_shown`), the
//! dock and the shell leave a screen that becomes one
//! (`App::off_mirrored_output`), and a screen that was a mirror from its
//! connection is turned off and on to be one again (Hyprland 0.55.4 makes
//! no output of it otherwise).
//!
//! THE DRAWING IS IN MILLIMETRES (Max, 2026-10-21: "I'd like an
//! approximation to the real sizes on the preview"): each screen at the
//! size it says it is (`physicalWidth/Height`: the laptop 340×220, the TV
//! 1150×650 — not the pixels, which drew the TV twice the laptop where it
//! is three and a half times it), and the arrangement is kept so, each
//! screen's corner in mm and its turn in quarters. Applied, it becomes the
//! compositor's logical pixels screen by screen: the main one at 0,0, each
//! other against the one it touches, its offset along that side measured at
//! THAT screen's pixels per mm ([`logical_from_mm`]; the way back,
//! [`mm_from_logical`], draws an arrangement the page has not made). A
//! screen that does not say its size, or says it wrong (some TVs give their
//! aspect, 16×9), is drawn as if at 96 dots an inch.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tracing::info;

use crate::controls::{Choice, ControlView, Group, ScreenShape};
use crate::display::{DisplayChoice, GolemSettings, Monitor};
use crate::i18n::tr;
use crate::App;

/// Where one screen stands on the page: its corner (mm) and turn.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Placed {
    pub x: f64,
    pub y: f64,
    /// Quarter turns clockwise, in degrees (0, 90, 180, 270).
    #[serde(default)]
    pub rot: u16,
}

/// What the page has saved (not applied yet: see the module's note).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MonitorsChoice {
    /// The screen picked in the drawing (`Monitor::selector`).
    pub picked: Option<String>,
    /// Each screen's place in the drawing (mm), by selector.
    pub places: BTreeMap<String, Placed>,
    /// Screens: `extend` (absent), `mirror`, `isolated`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screens: Option<String>,
    /// Where the Options bar is: `main` (absent), `every`, `follows`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<String>,
    /// Where the dock is: `follows` (absent), `main`, `every`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dock: Option<String>,
    /// A closed lid leaves the built-in ON (the switch off).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lid_keeps_built_in: bool,
    /// MIRROR: the screen the others show (its selector) — the main one
    /// when Mirror was picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirrored: Option<String>,
    /// Each screen's refresh choices, by selector (`refresh.rs`): Dynamic,
    /// the rate on the battery.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub refresh: crate::refresh::Refresh,
    /// HDR, by selector, for a screen that has it (the page's HDR row):
    /// absent = the system's default (Standard's Hyprland,
    /// hyprland-hdr-default.patch: "auto", HDR on a real HDR panel, its own
    /// peak as everyday white; sRGB on a lesser one). Off = sRGB.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub hdr: BTreeMap<String, bool>,
    /// THE ARRANGEMENT OF EACH SET OF SCREENS (the plan's F11.4): the places
    /// as they were last kept with exactly these screens connected, by the
    /// set ([`set_key`]) then by selector. `places` is one drawing for every
    /// screen ever seen, and a screen pushed against the others while one of
    /// a row was away had its place there overwritten: the three came back
    /// in another order. When a set comes back, its own arrangement does.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub layouts: BTreeMap<String, BTreeMap<String, Placed>>,
    /// THE MAIN SCREEN the owner chose (its selector): the bar's, the dock's
    /// and the desktop's home, the one the others are placed from. Absent:
    /// the built-in, else the one at the origin (`launcher_prefs::main_screen`).
    /// A screen chosen that is not connected counts for nothing meanwhile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main: Option<String>,
    /// ONE SCREEN ALONE (the quick switch's "Only …"): with exactly the set of
    /// screens `set` connected ([`set_key`]), every screen but `screen` is
    /// off. Another set connected, or that screen gone: every screen on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alone: Option<Alone>,
    /// THE HIGHEST RATE A SCREEN COULD HAVE BESIDE THE OTHERS, by set of
    /// screens ([`set_key`]) then by selector: a rate the compositor refused
    /// (two joined pipes for one 4K at 165 Hz leave no pipe for a third
    /// screen) was stepped down to one that lights, and that set of screens
    /// comes back at it (`App::refresh_assert`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub caps: BTreeMap<String, BTreeMap<String, f64>>,
}

/// See [`MonitorsChoice::alone`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Alone {
    pub set: String,
    pub screen: String,
}

impl MonitorsChoice {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The screen every other one shows, while Mirror is picked.
    pub(crate) fn mirror_of(&self) -> Option<&str> {
        self.mirrored.as_deref().filter(|_| self.screens.as_deref() == Some("mirror"))
    }
}

/// The main screen among `monitors` (`launcher_prefs::main_screen`), a
/// mirror never: it stands where the screen it shows is.
fn main_index(monitors: &[Monitor]) -> Option<usize> {
    let own: Vec<Monitor> = monitors.iter().filter(|m| !m.mirror).cloned().collect();
    let name = &own.get(crate::launcher_prefs::main_screen(&own)?)?.name;
    monitors.iter().position(|m| &m.name == name)
}

/// A box (in mm in the drawing, in logical px on the screens).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Box2 {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Box2 {
    fn overlaps(&self, o: &Box2) -> bool {
        self.x < o.x + o.w && self.x + self.w > o.x && self.y < o.y + o.h && self.y + self.h > o.y
    }
}

/// Which side of the other screen a screen stands at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Right,
    Left,
    Below,
    Above,
}

/// How far apart Isolated screens are kept in the drawing (mm), and how
/// much of two sides must face each other when one is laid against the
/// other (mm).
pub(crate) const ISOLATED_GAP: f64 = 60.0;
const KEEP: f64 = 30.0;
/// The same two on the screens (logical px), where a placing would
/// otherwise cover one.
const ISOLATED_GAP_PX: f64 = 240.0;
const KEEP_PX: f64 = 120.0;
/// Two sides this near in the drawing (mm) touch: places saved rounded, or
/// sizes of half a millimetre, must not part two screens drawn together.
const TOUCH_MM: f64 = 1.0;

/// THE MAGNET: where a screen of `size` held at `raw` lands among `others`
/// — a side that comes within `reach` of one of theirs sticks to it (a
/// `gap` apart: 0 touching), and along that side its ends line up with
/// that screen's ends or middle when within `reach` of them. The side it
/// stuck to, and to which screen, when it did.
pub(crate) fn magnet(raw: Box2, others: &[Box2], reach: f64, gap: f64) -> (f64, f64, Option<(Side, usize)>) {
    let mut best: Option<(f64, Side, usize, f64)> = None;
    for (i, o) in others.iter().enumerate() {
        let facing_x = raw.y < o.y + o.h && raw.y + raw.h > o.y;
        let facing_y = raw.x < o.x + o.w && raw.x + raw.w > o.x;
        let sides = [
            (Side::Right, o.x + o.w + gap, (raw.x - (o.x + o.w + gap)).abs(), facing_x),
            (Side::Left, o.x - raw.w - gap, (raw.x + raw.w - (o.x - gap)).abs(), facing_x),
            (Side::Below, o.y + o.h + gap, (raw.y - (o.y + o.h + gap)).abs(), facing_y),
            (Side::Above, o.y - raw.h - gap, (raw.y + raw.h - (o.y - gap)).abs(), facing_y),
        ];
        for (side, at, dist, facing) in sides {
            if facing && dist < reach && best.is_none_or(|b| dist < b.0) {
                best = Some((dist, side, i, at));
            }
        }
    }
    let Some((_, side, i, at)) = best else {
        return (raw.x, raw.y, None);
    };
    let o = others[i];
    let (mut x, mut y) = (raw.x, raw.y);
    match side {
        Side::Right | Side::Left => {
            x = at;
            if let Some(&l) = [o.y, o.y + o.h - raw.h, o.y + (o.h - raw.h) / 2.0].iter().find(|&&l| (l - raw.y).abs() < reach) {
                y = l;
            }
        }
        Side::Below | Side::Above => {
            y = at;
            if let Some(&l) = [o.x, o.x + o.w - raw.w, o.x + (o.w - raw.w) / 2.0].iter().find(|&&l| (l - raw.x).abs() < reach) {
                x = l;
            }
        }
    }
    (x, y, Some((side, i)))
}

/// DROPPED: where a screen let go at `d` rests (in the drawing, mm).
/// Extend: touching — on the side it stuck to, or slid to the nearest side
/// of the nearest screen; Isolated: where it was, unless it covers another
/// (then just off it).
pub(crate) fn settle(d: Box2, others: &[Box2], isolated: bool) -> (f64, f64) {
    settle_in(d, others, isolated.then_some(ISOLATED_GAP), KEEP)
}

/// [`settle`] in any unit: a `gap` kept apart (Isolated) or none, and
/// `keep` of two sides facing.
fn settle_in(d: Box2, others: &[Box2], gap: Option<f64>, keep: f64) -> (f64, f64) {
    if others.is_empty() {
        return (d.x, d.y);
    }
    let isolated = gap.is_some();
    let gap = gap.unwrap_or(0.0);
    let free = |b: &Box2| !others.iter().any(|o| b.overlaps(o));
    if isolated && free(&d) {
        return (d.x, d.y);
    }
    // (Touching already, and over nothing: it stays.)
    if !isolated && free(&d) {
        let (x, y, side) = magnet(d, others, 1.0, 0.0);
        if side.is_some() {
            return (x, y);
        }
    }
    // Every side of every screen it could rest at, with at least a little
    // of the two sides facing; the nearest that covers nothing.
    let mut spots = Vec::new();
    for o in others {
        let cy = d.y.clamp(o.y - d.h + keep, o.y + o.h - keep);
        let cx = d.x.clamp(o.x - d.w + keep, o.x + o.w - keep);
        spots.push((o.x + o.w + gap, cy));
        spots.push((o.x - d.w - gap, cy));
        spots.push((cx, o.y + o.h + gap));
        spots.push((cx, o.y - d.h - gap));
    }
    spots.sort_by(|a, b| {
        let da = (a.0 - d.x).hypot(a.1 - d.y);
        let db = (b.0 - d.x).hypot(b.1 - d.y);
        da.total_cmp(&db)
    });
    let at = spots
        .iter()
        .copied()
        .find(|&(x, y)| free(&Box2 { x, y, ..d }))
        .unwrap_or(spots[0]);
    // (Lined up with what it rests against, when near. Not rounded: a
    // screen of 190.5 mm rounded off its neighbour's side stood half a
    // millimetre away — a gap of pixels on the screens.)
    let (x, y, _) = magnet(Box2 { x: at.0, y: at.1, ..d }, others, keep, gap);
    (x, y)
}

/// The side of `b` that `a` stands at, touching it (within `eps`) with
/// some of the two sides facing.
fn touching(a: Box2, b: Box2, eps: f64) -> Option<Side> {
    let facing_x = a.y < b.y + b.h - eps && a.y + a.h > b.y + eps;
    let facing_y = a.x < b.x + b.w - eps && a.x + a.w > b.x + eps;
    if facing_x && (a.x - (b.x + b.w)).abs() < eps {
        Some(Side::Right)
    } else if facing_x && (a.x + a.w - b.x).abs() < eps {
        Some(Side::Left)
    } else if facing_y && (a.y - (b.y + b.h)).abs() < eps {
        Some(Side::Below)
    } else if facing_y && (a.y + a.h - b.y).abs() < eps {
        Some(Side::Above)
    } else {
        None
    }
}

/// ALONG A SHARED SIDE, from the drawing (mm) to the screens (logical px):
/// where screen `i` starts along it, given screen `j`'s start and length in
/// both and `i`'s in both. Lined up in the drawing — starts, ends or
/// middles — they are lined up on the screens; else the middle of the
/// side they share is the same point on both. A side's offset can NOT be
/// carried at one screen's pixels per mm: the TV at 200 % has a third of
/// the laptop's, and taken at the laptop's it slid off the laptop's side
/// altogether — nowhere left to cross (Max, 2026-10-21).
fn along_to_logical(i: (f64, f64), i_px: f64, j: (f64, f64), j_at: f64, j_px: f64) -> f64 {
    let ((i0, il), (j0, jl)) = (i, j);
    if (i0 - j0).abs() < 0.5 {
        j_at
    } else if (i0 + il - (j0 + jl)).abs() < 0.5 {
        j_at + j_px - i_px
    } else if (i0 + il / 2.0 - (j0 + jl / 2.0)).abs() < 0.5 {
        j_at + (j_px - i_px) / 2.0
    } else {
        let c = (i0.max(j0) + (i0 + il).min(j0 + jl)) / 2.0;
        let on_j = j_at + (c - j0) * j_px / jl.max(1e-6);
        on_j - (c - i0) * i_px / il.max(1e-6)
    }
}

/// The way back of [`along_to_logical`]: where `i` starts along the shared
/// side in the drawing, from the screens.
fn along_to_mm(i: (f64, f64), i_mm: f64, j: (f64, f64), j_at: f64, j_mm: f64) -> f64 {
    let ((i0, il), (j0, jl)) = (i, j);
    if (i0 - j0).abs() < 1.0 {
        j_at
    } else if (i0 + il - (j0 + jl)).abs() < 1.0 {
        j_at + j_mm - i_mm
    } else if (i0 + il / 2.0 - (j0 + jl / 2.0)).abs() < 1.0 {
        j_at + (j_mm - i_mm) / 2.0
    } else {
        let c = (i0.max(j0) + (i0 + il).min(j0 + jl)) / 2.0;
        let on_j = j_at + (c - j0) * j_mm / jl.max(1e-6);
        on_j - (c - i0) * i_mm / il.max(1e-6)
    }
}

/// Place every screen from the main one outward: `place(i, j, side)` puts
/// screen `i` against placed screen `j` it touches (`touch(i, j)` says on
/// which side), `alone(i)` one touching none, from the main one. The main
/// one is placed first by the caller.
fn outward(n: usize, main: usize, touch: impl Fn(usize, usize) -> Option<Side>, mut place: impl FnMut(usize, usize, Side), mut alone: impl FnMut(usize)) {
    let mut done = vec![false; n];
    if main < n {
        done[main] = true;
    }
    loop {
        let mut more = false;
        for i in 0..n {
            if done[i] {
                continue;
            }
            if let Some((j, side)) = (0..n).filter(|&j| done[j]).find_map(|j| touch(i, j).map(|side| (j, side))) {
                place(i, j, side);
                done[i] = true;
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    for (i, d) in done.iter().enumerate() {
        if !d {
            alone(i);
        }
    }
}

/// THE DRAWING ON THE SCREENS: each screen's logical corner from its place
/// in mm — the main one at 0,0; each other against the screen it touches,
/// its offset along that side at that screen's pixels per mm; one touching
/// none from the main one, at its. A placing that would cover another is
/// moved just off it.
pub(crate) fn logical_from_mm(screens: &[PageScreen], main: usize, isolated: bool) -> Vec<(f64, f64)> {
    let n = screens.len();
    let drawn: Vec<Box2> = screens.iter().map(PageScreen::drawn).collect();
    let size: Vec<Box2> = screens.iter().map(PageScreen::logical).collect();
    let per_mm = |j: usize| (size[j].w / drawn[j].w.max(1e-6), size[j].h / drawn[j].h.max(1e-6));
    let mut at = vec![(0.0, 0.0); n];
    let at_cell = std::cell::RefCell::new(&mut at);
    outward(
        n,
        main,
        |i, j| touching(drawn[i], drawn[j], TOUCH_MM),
        |i, j, side| {
            let mut at = at_cell.borrow_mut();
            let (jx, jy) = at[j];
            let (di, dj) = (drawn[i], drawn[j]);
            let down = || along_to_logical((di.y, di.h), size[i].h, (dj.y, dj.h), jy, size[j].h);
            let across = || along_to_logical((di.x, di.w), size[i].w, (dj.x, dj.w), jx, size[j].w);
            // (Whole pixels as each is placed: a screen placed from one
            // rounded on its own stood a pixel off it.)
            let (x, y) = match side {
                Side::Right => (jx + size[j].w, down()),
                Side::Left => (jx - size[i].w, down()),
                Side::Below => (across(), jy + size[j].h),
                Side::Above => (across(), jy - size[i].h),
            };
            at[i] = (x.round(), y.round());
        },
        |i| {
            let mut at = at_cell.borrow_mut();
            let k = per_mm(main);
            at[i] = ((drawn[i].x - drawn[main].x) * k.0, (drawn[i].y - drawn[main].y) * k.1);
        },
    );
    // (Never one over another: pixels per mm that differ can bring two
    // together that the drawing has apart. And, side by side, never one
    // apart from all the others: the pointer could not get to it.)
    for i in 0..n {
        if i == main {
            continue;
        }
        let b = Box2 { x: at[i].0, y: at[i].1, ..size[i] };
        let others: Vec<Box2> = (0..n).filter(|&j| j != i).map(|j| Box2 { x: at[j].0, y: at[j].1, ..size[j] }).collect();
        let over = others.iter().any(|o| b.overlaps(o));
        let alone = !isolated && !others.iter().any(|&o| touching(b, o, 1.0).is_some());
        if over || alone {
            at[i] = settle_in(b, &others, isolated.then_some(ISOLATED_GAP_PX), KEEP_PX);
        }
    }
    at.iter().map(|&(x, y)| (x.round(), y.round())).collect()
}

/// THE SCREENS IN THE DRAWING: each screen's place in mm from its logical
/// corner — the way back of [`logical_from_mm`], for an arrangement the
/// page has not made (the compositor's own, a screen plugged in since).
pub(crate) fn mm_from_logical(screens: &mut [PageScreen], main: usize) {
    let n = screens.len();
    let size: Vec<Box2> = screens.iter().map(PageScreen::logical).collect();
    let drawn: Vec<Box2> = screens.iter().map(PageScreen::drawn).collect();
    let per_mm = |j: usize| (size[j].w / drawn[j].w.max(1e-6), size[j].h / drawn[j].h.max(1e-6));
    let mut at = vec![(0.0, 0.0); n];
    let at_cell = std::cell::RefCell::new(&mut at);
    outward(
        n,
        main,
        |i, j| touching(size[i], size[j], 2.0),
        |i, j, side| {
            let mut at = at_cell.borrow_mut();
            let (jx, jy) = at[j];
            let (li, lj) = (size[i], size[j]);
            let down = || along_to_mm((li.y, li.h), drawn[i].h, (lj.y, lj.h), jy, drawn[j].h);
            let across = || along_to_mm((li.x, li.w), drawn[i].w, (lj.x, lj.w), jx, drawn[j].w);
            at[i] = match side {
                Side::Right => (jx + drawn[j].w, down()),
                Side::Left => (jx - drawn[i].w, down()),
                Side::Below => (across(), jy + drawn[j].h),
                Side::Above => (across(), jy - drawn[i].h),
            };
        },
        |i| {
            let mut at = at_cell.borrow_mut();
            let k = per_mm(main);
            at[i] = ((size[i].x - size[main].x) / k.0, (size[i].y - size[main].y) / k.1);
        },
    );
    for (s, a) in screens.iter_mut().zip(at) {
        s.at = (a.0.round(), a.1.round());
    }
}

/// A screen's real size in mm as made (not turned): what it says, else —
/// nothing said, or a size that cannot be (some TVs give their aspect,
/// 16×9; a density no screen has) — its logical pixels at 96 dots an inch.
fn real_mm(m: &Monitor, logical: (f64, f64)) -> (f64, f64) {
    let (w, h) = (f64::from(m.mm.0), f64::from(m.mm.1));
    let (pw, ph) = (f64::from(m.mode.w), f64::from(m.mode.h));
    let sane = w > 0.0
        && h > 0.0
        && (1.0..=30.0).contains(&(pw / w))
        && (1.0..=30.0).contains(&(ph / h))
        && ((w / h) / (pw / ph) - 1.0).abs() < 0.2;
    if sane {
        (w, h)
    } else {
        (logical.0 * 25.4 / 96.0, logical.1 * 25.4 / 96.0)
    }
}

/// THE ROTATE KEYS' way from `rot` (the screen's turn now, degrees) to the
/// turn it goes to, as the page's quarter turns. `way`: "up", "right",
/// "down", "left" = the way the monitor itself was turned (Super+Ctrl+the
/// arrow; Max, 2026-12-08: "the arrows choose the direction"): right =
/// turned clockwise, its top now pointing right (the page's clockwise, 90);
/// None = landscape ↔ portrait (to `portrait`, the side it was last turned
/// to); "cw"/"ccw" = a quarter turn. None: not a way.
pub(crate) fn turn_steps(rot: u16, way: Option<&str>, portrait: u16) -> Option<(u16, Vec<&'static str>)> {
    let to = match way {
        None if rot.is_multiple_of(180) => portrait,
        None => 0,
        Some("cw") => (rot + 90) % 360,
        Some("ccw") => (rot + 270) % 360,
        Some("up") => 0,
        Some("right") => 90,
        Some("down") => 180,
        Some("left") => 270,
        Some(_) => return None,
    };
    let steps = match (i32::from(to) - i32::from(rot)).rem_euclid(360) {
        0 => vec![],
        90 => vec!["cw"],
        180 => vec!["cw", "cw"],
        _ => vec!["ccw"],
    };
    Some((to, steps))
}

/// The portrait side each screen was last turned to by the key (90 or 270),
/// for the next landscape → portrait.
static LAST_PORTRAIT: std::sync::Mutex<BTreeMap<String, u16>> = std::sync::Mutex::new(BTreeMap::new());

/// A quarter turn (`by` 90 clockwise, -90 back) of a screen about its
/// middle: its new box.
pub(crate) fn turned(b: Box2, rot: u16, by: i32) -> (Box2, u16) {
    let rot = (i32::from(rot) + by).rem_euclid(360) as u16;
    let (w, h) = (b.h, b.w);
    (Box2 { x: b.x + (b.w - w) / 2.0, y: b.y + (b.h - h) / 2.0, w, h }, rot)
}

/// One screen as the page has it: the compositor's, with the page's
/// choices over it.
#[derive(Debug, Clone)]
pub(crate) struct PageScreen {
    pub sel: String,
    pub title: String,
    pub short: String,
    pub builtin: bool,
    /// Its resolution and scale, as the compositor has them.
    pub mode: (u32, u32),
    pub scale: f64,
    pub rot: u16,
    /// Its corner on the screens (logical px) and in the drawing (mm).
    pub lpos: (f64, f64),
    pub at: (f64, f64),
    /// Its real size in mm, as made (not turned).
    pub mm: (f64, f64),
    pub sizes: Vec<(u32, u32)>,
    pub stops: Vec<f64>,
    /// Its rate, and the rates of the size in use, ascending.
    pub hz: f64,
    pub rates: Vec<f64>,
    /// It can do adaptive sync (Dynamic is offered).
    pub dynamic: bool,
    /// The one in use (the compositor's focus).
    pub focused: bool,
    /// It shows another screen (Mirror).
    pub mirror: bool,
    /// It can show HDR (the compositor says so): whether it does. `None`:
    /// it cannot, or the compositor does not say.
    pub hdr: Option<bool>,
}

impl PageScreen {
    /// Its box on the screens (logical px), turned.
    pub(crate) fn logical(&self) -> Box2 {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        let (w, h) = (f64::from(self.mode.0) / s, f64::from(self.mode.1) / s);
        let (w, h) = if self.rot.is_multiple_of(180) { (w, h) } else { (h, w) };
        Box2 { x: self.lpos.0, y: self.lpos.1, w, h }
    }

    /// Its box in the drawing (mm), turned.
    pub(crate) fn drawn(&self) -> Box2 {
        let (w, h) = if self.rot.is_multiple_of(180) { self.mm } else { (self.mm.1, self.mm.0) };
        Box2 { x: self.at.0, y: self.at.1, w, h }
    }
}

/// The screens as the page shows them: placed as the page saved them when
/// it has every one, else drawn from where the compositor has them.
pub(crate) fn page_screens(screens: &[Monitor], choice: &MonitorsChoice) -> Vec<PageScreen> {
    let mut out: Vec<PageScreen> = screens
        .iter()
        .map(|m| {
            let sel = m.selector();
            let builtin = crate::launcher_prefs::built_in(m);
            // (What the screen has: these two are applied, not only saved.)
            let mode = (m.mode.w, m.mode.h);
            let scale = m.scale;
            let placed = choice.places.get(&sel).copied();
            let s = if scale > 0.0 { scale } else { 1.0 };
            let mm = real_mm(m, (f64::from(mode.0) / s, f64::from(mode.1) / s));
            // The sizes: the one in use and the biggest few others.
            let mut sizes: Vec<(u32, u32)> = Vec::new();
            for md in &m.modes {
                if !sizes.contains(&(md.w, md.h)) {
                    sizes.push((md.w, md.h));
                }
            }
            sizes.sort_by(|a, b| (u64::from(b.0) * u64::from(b.1)).cmp(&(u64::from(a.0) * u64::from(a.1))));
            sizes.truncate(4);
            if !sizes.contains(&mode) {
                sizes.pop();
                sizes.push(mode);
            }
            // The scales: 100 %, the one in use, and the nearest to it.
            let all = crate::display::scale_stops(mode.0, mode.1, scale);
            let mut stops: Vec<f64> = all.clone();
            stops.sort_by(|a, b| (a - scale).abs().total_cmp(&(b - scale).abs()));
            stops.truncate(5);
            if !stops.iter().any(|s| (s - 1.0).abs() < 1e-6) && all.iter().any(|s| (s - 1.0).abs() < 1e-6) {
                stops.pop();
                stops.push(1.0);
            }
            stops.sort_by(f64::total_cmp);
            let mut rates: Vec<f64> = m.modes.iter().filter(|x| (x.w, x.h) == mode).map(|x| x.hz).collect();
            rates.sort_by(f64::total_cmp);
            rates.dedup_by(|a, b| (*a - *b).abs() < 0.5);
            let hdr = (m.hdr_capable == Some(true)).then(|| choice.hdr.get(&sel).copied().unwrap_or(m.hdr_on));
            PageScreen {
                dynamic: crate::refresh::can_dynamic(&m.name, m.vrr_capable),
                hz: m.mode.hz,
                rates,
                short: if builtin { tr("Built-in").to_owned() } else { m.title() },
                title: m.title(),
                sel,
                builtin,
                mode,
                scale,
                // (Turned as the page put it, else as the compositor has it.)
                rot: placed.map_or(u16::from(m.transform % 4) * 90, |p| p.rot),
                lpos: m.pos,
                at: placed.map_or((0.0, 0.0), |p| (p.x, p.y)),
                mm,
                sizes,
                stops,
                focused: m.focused,
                mirror: m.mirror,
                hdr,
            }
        })
        .collect();
    if out.iter().any(|s| !choice.places.contains_key(&s.sel)) {
        let main = main_index(screens).unwrap_or(0);
        mm_from_logical(&mut out, main);
    }
    out
}

/// Screens whose places were saved but whose sizes have changed since (a
/// new resolution or scale) are laid against the others again, so the
/// drawing never shows two overlapping, or (Extend) one standing apart:
/// the first screen stays, each other is settled in turn.
fn keep_together(screens: &mut [PageScreen], isolated: bool) {
    for i in 1..screens.len() {
        let others: Vec<Box2> = screens.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, o)| o.drawn()).collect();
        let b = screens[i].drawn();
        let touching = magnet(b, &others, 1.0, if isolated { ISOLATED_GAP } else { 0.0 }).2.is_some();
        let overlaps = others.iter().any(|o| b.overlaps(o));
        if overlaps || (!isolated && !touching) {
            screens[i].at = settle(b, &others, isolated);
        }
    }
}

/// Every screen's place as the drawing has it now, kept: once the page has
/// arranged one, it has them all.
/// In the frame the places are kept in, so places kept in another room —
/// or while another screen was the main one (the lid shut) — still mean the
/// same: a screen drawn now that has a place already (the main one first)
/// keeps it and the others are put from it; none has one, from the main
/// screen's corner.
fn keep_places(c: &mut MonitorsChoice, screens: &[PageScreen], main: usize) {
    let kept = std::iter::once(main).chain(0..screens.len()).find_map(|i| {
        let s = screens.get(i)?;
        let p = c.places.get(&s.sel)?;
        Some((p.x - s.at.0, p.y - s.at.1))
    });
    let shift = kept.unwrap_or_else(|| screens.get(main).map_or((0.0, 0.0), |m| (-m.at.0, -m.at.1)));
    for s in screens {
        c.places.insert(s.sel.clone(), Placed { x: s.at.0 + shift.0, y: s.at.1 + shift.1, rot: s.rot });
    }
    keep_layout(c, screens);
}

/// How many sets of screens have their arrangement remembered: a laptop
/// carried between desks meets a handful; past this the oldest go.
const LAYOUTS_KEPT: usize = 24;

/// What a set of screens is known by: its selectors, sorted (the order the
/// compositor lists them in is the order they were plugged in).
pub(crate) fn set_key<'a>(sels: impl IntoIterator<Item = &'a str>) -> String {
    let mut sels: Vec<&str> = sels.into_iter().collect();
    sels.sort_unstable();
    sels.dedup();
    sels.join(" | ")
}

/// The arrangement just kept in `places` is this set's own from now on. One
/// screen alone has no arrangement.
fn keep_layout(c: &mut MonitorsChoice, screens: &[PageScreen]) {
    if screens.len() < 2 {
        return;
    }
    let key = set_key(screens.iter().map(|s| s.sel.as_str()));
    let layout: BTreeMap<String, Placed> = screens.iter().filter_map(|s| Some((s.sel.clone(), *c.places.get(&s.sel)?))).collect();
    if layout.len() != screens.len() {
        return;
    }
    c.layouts.insert(key.clone(), layout);
    while c.layouts.len() > LAYOUTS_KEPT {
        let Some(old) = c.layouts.keys().find(|k| **k != key).cloned() else { break };
        c.layouts.remove(&old);
    }
}

/// The set of screens now connected has an arrangement of its own from
/// before: it is put back into `places`, in the frame `places` is in (the
/// screen `anchor` — the main one — stays where the drawing has it now, the
/// others stand from it as they did). True when a place changed.
fn recall_layout(c: &mut MonitorsChoice, sels: &[&str], anchor: Option<&str>) -> bool {
    if sels.len() < 2 {
        return false;
    }
    let Some(layout) = c.layouts.get(&set_key(sels.iter().copied())) else {
        return false;
    };
    let shift = anchor
        .into_iter()
        .chain(sels.iter().copied())
        .find_map(|k| Some((c.places.get(k)?, layout.get(k)?)))
        .map_or((0.0, 0.0), |(now, then)| (now.x - then.x, now.y - then.y));
    let mut changed = false;
    for (sel, then) in layout.clone() {
        let put = Placed { x: then.x + shift.0, y: then.y + shift.1, rot: then.rot };
        if c.places.get(&sel) != Some(&put) {
            c.places.insert(sel, put);
            changed = true;
        }
    }
    changed
}

/// The screens as the page draws them: where they were put, and any no
/// longer touching (a size changed, one unplugged) put against the others.
fn kept_together(monitors: &[crate::display::Monitor], c: &MonitorsChoice) -> Vec<PageScreen> {
    let mut screens = page_screens(monitors, c);
    if !c.places.is_empty() && c.screens.as_deref() != Some("mirror") {
        keep_together(&mut screens, c.screens.as_deref() == Some("isolated"));
    }
    screens
}

/// The screen picked in the drawing: the saved one (here, or on the Scale
/// and Resolution pages), else the one in use, as those pages set it.
fn picked<'a>(screens: &'a [PageScreen], choice: &MonitorsChoice) -> Option<&'a PageScreen> {
    choice
        .picked
        .as_ref()
        .and_then(|p| screens.iter().find(|s| &s.sel == p))
        .or_else(|| screens.iter().find(|s| s.focused))
        .or_else(|| screens.iter().find(|s| s.builtin))
        .or(screens.first())
}

/// A TURN BEING TRIED (Max, 2026-10-21: which way the compositor's numbers
/// turn a screen is only seen on the screen itself — and a picture turned
/// the wrong way turns the pointer with it): on the screens and saved, the
/// arrangement from before kept beside (`turn-trial.json`, so a session
/// ended meanwhile comes back to it); kept, or it goes back by itself after
/// `KEEP_SECS`, as a resolution does.
pub(crate) struct TurnTrial {
    before: Before,
    deadline: std::time::Instant,
}

/// The screens' choices as they were before a turn.
#[derive(Clone, Serialize, Deserialize)]
struct Before {
    displays: BTreeMap<String, DisplayChoice>,
    monitors: MonitorsChoice,
}

fn turn_trial_path() -> std::path::PathBuf {
    crate::display::golem_path("turn-trial.json")
}

/// The modeless watch's waits (`App::monitors_modeless`), in seconds: the
/// first, the longest, and when it stops asking.
const MODELESS_FIRST: u64 = 3;
const MODELESS_LONGEST: u64 = 60;
const MODELESS_GIVE_UP: u64 = 600;

/// The wait after one of `wait` seconds.
fn modeless_wait(wait: u64) -> u64 {
    (wait * 2).min(MODELESS_LONGEST)
}

/// THE LID ("Lid closed" on the page, on unless switched off): shut while
/// another screen is on, the built-in is turned OFF — it stayed lit behind
/// the lid, and the bar, the desktop and the dock's home with it, on a
/// screen nobody could see — and everything goes to the other screen (what
/// was on a screen that goes is made again on the main one:
/// `shell_screens`); opened, it is on again as it was set. Never saved: a
/// login with the lid open has it on. The lid is READ (the kernel's
/// `/proc/acpi/button/lid/*/state`; `WAVERUNNER_LID_STATE` names another
/// file, for a rig) — the compositor's switch binds (`lid_binds`) only say
/// when to look.
fn lid_closed() -> Option<bool> {
    let read = |p: &std::path::Path| std::fs::read_to_string(p).ok().map(|s| s.contains("closed"));
    if let Some(p) = std::env::var_os("WAVERUNNER_LID_STATE") {
        return read(std::path::Path::new(&p));
    }
    std::fs::read_dir("/proc/acpi/button/lid").ok()?.flatten().find_map(|e| read(&e.path().join("state")))
}

/// The desk each screen shows now (its connector, the workspace).
fn shown_desks() -> Vec<(String, i64)> {
    let Some(json) = crate::hypr::fresh_json("monitors") else {
        return Vec::new();
    };
    json.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| Some((m["name"].as_str()?.to_owned(), m["activeWorkspace"]["id"].as_i64()?)))
        .collect()
}

/// Whether a rule's screen (`desc:…` or a connector, the compositor's
/// static selector) names screen `m`.
fn names_screen(selector: &str, m: &Monitor) -> bool {
    match selector.strip_prefix("desc:") {
        Some(desc) => !m.desc.is_empty() && m.desc.starts_with(desc.trim()),
        None => selector == m.name,
    }
}

/// Every connected screen, those turned off included (a screen on with no
/// picture left out, as `parse_monitors` does).
fn connected_screens() -> Vec<Monitor> {
    crate::hypr::monitors_all_json().map(|j| crate::display::parse_monitors(&j)).unwrap_or_default()
}

/// The screens the dock itself turned off for "Only …" (their connectors),
/// kept in the runtime dir: only these are turned on again when no screen is
/// alone any more — a screen something else turned off stays off (max-18's
/// rig, 2026-12-06: the dock turned on a screen it had never turned off).
/// The runtime dir, not the settings: a new session's compositor has every
/// screen on anyway.
fn alone_off_path() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("waverunner").join("alone-off"))
}

fn alone_off_read() -> Vec<String> {
    alone_off_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect()).unwrap_or_default()
}

fn alone_off_write(names: &[String]) {
    let Some(path) = alone_off_path() else {
        return;
    };
    if names.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, names.join("\n") + "\n").is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// The screen kept alone now (its selector): the choice made with exactly
/// these screens connected, the screen among them.
fn alone_now(saved: &MonitorsChoice, connected: &[Monitor]) -> Option<String> {
    let sels: Vec<String> = connected.iter().map(Monitor::selector).collect();
    let key = set_key(sels.iter().map(String::as_str));
    saved.alone.as_ref().filter(|a| a.set == key && sels.contains(&a.screen)).map(|a| a.screen.clone())
}

/// THE QUICK SWITCH's ways, in Windows' order (Win+P): the main screen
/// alone, the same picture on all, each its own, then each other screen
/// alone. Each is (what it says, the alone pick, the Screens pick).
pub(crate) fn switch_ways(connected: &[Monitor], main_sel: Option<&str>) -> Vec<(String, String, &'static str)> {
    let name_of = |m: &Monitor| crate::identify::words_of(m).0;
    let main = connected.iter().find(|m| Some(m.selector().as_str()) == main_sel).or_else(|| connected.first());
    let mut ways = Vec::new();
    if let Some(m) = main {
        ways.push((crate::i18n::fill(tr("Only {name}"), &[("name", &name_of(m))]), format!("only:{}", m.selector()), "extend"));
    }
    ways.push((tr("Mirror").to_owned(), "all".to_owned(), "mirror"));
    ways.push((tr("Extend").to_owned(), "all".to_owned(), "extend"));
    for m in connected.iter().filter(|m| Some(m.selector().as_str()) != main.map(|x| x.selector()).as_deref()) {
        ways.push((crate::i18n::fill(tr("Only {name}"), &[("name", &name_of(m))]), format!("only:{}", m.selector()), "extend"));
    }
    ways
}

/// Where a window sent `way` from screen `here` goes, among screens at
/// `rects` (x, y, w, h in the desk's logical pixels): `next`/`prev` round
/// them left to right; `left`/`right`/`up`/`down` the nearest whose middle is
/// that way (a wide cone: a screen up and to the right is to the right and
/// up), else round them as `prev` (left, up) or `next` (right, down) do — two
/// screens, either key goes to the other.
pub(crate) fn send_target(rects: &[(f64, f64, f64, f64)], here: usize, way: &str) -> Option<usize> {
    if rects.len() < 2 || here >= rects.len() {
        return None;
    }
    let round = |next: bool| {
        let mut order: Vec<usize> = (0..rects.len()).collect();
        order.sort_by(|&a, &b| rects[a].0.total_cmp(&rects[b].0).then(rects[a].1.total_cmp(&rects[b].1)));
        let i = order.iter().position(|&k| k == here)?;
        let n = order.len();
        Some(order[if next { (i + 1) % n } else { (i + n - 1) % n }])
    };
    let centre = |r: &(f64, f64, f64, f64)| (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0);
    match way {
        "next" => round(true),
        "prev" => round(false),
        "left" | "right" | "up" | "down" => {
            let (cx, cy) = centre(&rects[here]);
            let best = rects
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != here)
                .filter_map(|(i, r)| {
                    let (x, y) = centre(r);
                    let (dx, dy) = (x - cx, y - cy);
                    let (along, across) = match way {
                        "left" => (-dx, dy),
                        "right" => (dx, dy),
                        "up" => (-dy, dx),
                        _ => (dy, dx),
                    };
                    (along > 1.0 && across.abs() <= along * 2.0).then_some((i, along + across.abs() * 2.0))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
            best.or_else(|| round(matches!(way, "right" | "down")))
        }
        _ => None,
    }
}

/// The words of a three-way row, and which value each sends.
const SCREENS: [(&str, &str); 3] = [("Extend", "extend"), ("Mirror", "mirror"), ("Isolated", "isolated")];
const WHERE: [(&str, &str); 3] = [("Main screen", "main"), ("Every screen", "every"), ("Follows you", "follows")];

fn words(caption: &'static str, key: &'static str, list: &[(&'static str, &'static str)], lit: &str) -> Group {
    let choices = list.iter().map(|&(word, value)| choice(tr(word), value == lit, value)).collect();
    Group { labelled: true, ..crate::controls::group_of(Some(caption), key, choices) }
}

fn choice(text: impl Into<String>, on: bool, value: impl Into<String>) -> Choice {
    Choice { text: text.into(), on, value: value.into(), swatch: Vec::new(), caption: false, icon: None, hint: None }
}

/// The page (`controls::read("Monitors")`, on the controls' worker).
pub(crate) fn view(view: &mut ControlView) {
    let saved = GolemSettings::load().monitors;
    // (Every screen on, a mirror too: it is still there to pick, to set
    // its resolution, and to be given its own picture back.)
    let monitors = crate::display::monitors_shown();
    let screens = kept_together(&monitors, &saved);
    let main_sel = main_index(&monitors).and_then(|i| screens.get(i)).map(|s| s.sel.clone());
    view.subtitle = tr("How your screens work together.").to_owned();
    let Some(p) = picked(&screens, &saved) else {
        view.subtitle = tr("No screen to set.").to_owned();
        return;
    };
    let many = screens.len() > 1;
    let options = saved.options.as_deref().unwrap_or("main");
    let dock = saved.dock.as_deref().unwrap_or("follows");
    let mirrored = many && saved.screens.as_deref() == Some("mirror");
    // THE DRAWING: each screen a box (clicked: picked), the picked one's two
    // turning corners after them.
    let shapes: Vec<ScreenShape> = screens
        .iter()
        .map(|s| {
            let b = s.drawn();
            ScreenShape {
                sel: s.sel.clone(),
                short: s.short.clone(),
                x: b.x,
                y: b.y,
                w: b.w,
                h: b.h,
                rot: s.rot,
                bar: !mirrored && (options == "every" || Some(&s.sel) == main_sel.as_ref()),
                dock: !mirrored && (dock == "every" || Some(&s.sel) == main_sel.as_ref()),
                picked: s.sel == p.sel,
                mirrored,
                isolated: saved.screens.as_deref() == Some("isolated"),
            }
        })
        .collect();
    let mut picks: Vec<Choice> = screens.iter().map(|s| choice(s.short.clone(), s.sel == p.sel, format!("pick:{}", s.sel))).collect();
    if !mirrored {
        picks.push(choice(tr("Turn back"), false, format!("ccw:{}", p.sel)));
        picks.push(choice(tr("Turn"), false, format!("cw:{}", p.sel)));
    }
    // (Each screen's name on it: which is which; the picked one made the
    // main one — the bar's, the dock's and the desktop's home.)
    if many {
        picks.push(choice(tr("Identify"), false, "identify:"));
        if !mirrored && Some(&p.sel) != main_sel.as_ref() {
            picks.push(choice(tr("Make main"), false, format!("main:{}", p.sel)));
        }
    }
    view.groups.push(Group { screens: shapes, ..crate::controls::group_of(None, "monitors-arrange", picks) });
    // ITS NAME under the drawing, and what it is set to.
    view.groups.push(Group { centred: true, ..crate::controls::line_of(p.title.clone()) });
    let sizes = p
        .sizes
        .iter()
        .map(|&(w, h)| choice(format!("{w} × {h}"), (w, h) == p.mode, format!("{w}x{h}")))
        .collect();
    view.groups.push(Group { labelled: true, ..crate::controls::group_of(Some("Resolution"), "monitors-mode", sizes) });
    // THE REFRESH RATE (`refresh.rs`): the panel's rates and Dynamic; under
    // it the rate on the battery.
    // (Not on a mirror, as its scale is not: a rule put on it ends the mirror.)
    if p.rates.len() > 1 && !p.mirror {
        let chosen = saved.refresh.get(&p.sel).cloned().unwrap_or_default();
        let on_battery = crate::refresh::source() == Some(false);
        let dynamic = chosen.dynamic == Some(true);
        // (On the battery the row shows what the charger's is.)
        let plugged = if on_battery { chosen.plugged.unwrap_or(p.hz) } else { p.hz };
        let mut rates: Vec<Choice> =
            p.rates.iter().map(|&hz| choice(crate::refresh::hz_text(hz), !dynamic && (hz - plugged).abs() < 0.5, format!("{hz}"))).collect();
        // (A choice made is never hidden: Dynamic picked before stays there.)
        if p.dynamic || dynamic {
            rates.push(choice(tr("Dynamic"), dynamic, "dynamic"));
        }
        view.groups.push(Group { labelled: true, ..crate::controls::group_of(Some("Refresh rate"), "monitors-rate", rates) });
        // (Said while it is on: a pill's hint is only drawn on a tile.)
        if dynamic {
            view.groups.push(crate::controls::line_of(tr("Dynamic: the screen follows what is drawn. If it flickers, pick a fixed rate.").to_owned()));
        }
        if crate::refresh::has_battery() {
            let lit = match chosen.battery {
                Some(hz) if hz <= 0.0 => None,
                Some(hz) => crate::refresh::nearest(&p.rates, hz),
                None => crate::refresh::battery_default(&p.rates),
            };
            let mut battery: Vec<Choice> =
                p.rates.iter().map(|&hz| choice(crate::refresh::hz_text(hz), lit.is_some_and(|l| (l - hz).abs() < 0.5), format!("{hz}"))).collect();
            battery.push(choice(tr("Same"), lit.is_none(), "same"));
            view.groups.push(Group { labelled: true, ..crate::controls::group_of(Some("On battery"), "monitors-battery", battery) });
        }
    }
    let stops = p
        .stops
        .iter()
        .map(|&st| choice(format!("{}%", (st * 100.0).round() as u32), (st - p.scale).abs() < 1e-4, format!("{st}")))
        .collect();
    // (A mirror shows the other screen's picture fitted to it: no scale of
    // its own.)
    if !p.mirror {
        view.groups.push(Group { labelled: true, ..crate::controls::group_of(Some("Scale"), "monitors-scale", stops) });
    }
    // HDR, where the screen has it: on by default (the system's), its own
    // peak as everyday white; off = sRGB, as before. (Not on a mirror: a rule
    // put on it ends the mirror.)
    if let (Some(on), false) = (p.hdr, p.mirror) {
        view.groups.push(Group { labelled: true, ..crate::controls::on_off_of(Some("HDR"), "monitors-hdr", on) });
    }
    // SCREENS: Extend · Mirror · Isolated · Only <the picked one> (that
    // screen alone, every other one off: Windows' "Show only on"). Shown
    // whenever two screens are connected — one alone, the other off, too.
    let connected = connected_screens();
    if connected.len() > 1 {
        let alone = alone_now(&saved, &connected);
        let lit = if alone.is_some() { "only" } else { saved.screens.as_deref().unwrap_or("extend") };
        let mut group = words("Screens", "monitors-screens", &SCREENS, lit);
        let only_name = alone.as_ref().and_then(|a| connected.iter().find(|m| &m.selector() == a)).map_or_else(|| p.short.clone(), |m| crate::identify::words_of(m).0);
        group.choices.push(choice(crate::i18n::fill(tr("Only {name}"), &[("name", &only_name)]), alone.is_some(), "only"));
        view.groups.push(group);
    }
    if many && !mirrored {
        view.groups.push(words("Options", "monitors-options", &WHERE, options));
        view.groups.push(words("Dock", "monitors-dock", &WHERE, dock));
    }
    // (With another screen to go to — or the built-in OFF just now, shut,
    // the TV the one screen on: when this is wanted most.)
    let lid = lid_closed().is_some();
    let inside_on = screens.iter().any(|s| s.builtin);
    let shown = if inside_on { many } else { lid };
    if shown {
        let mut lid = crate::controls::on_off_of(Some("Lid closed"), "monitors-lid", !saved.lid_keeps_built_in);
        if let Some(on) = lid.choices.first_mut() {
            on.hint = Some(tr("The built-in turns off and everything goes to the other screen.").to_owned());
        }
        view.groups.push(lid);
    }
}

impl App {
    /// A pick on the Monitors page (`monitors-*` keys): saved, and the page
    /// read again. Nothing is applied to the screens yet.
    pub(crate) fn monitors_pick(&mut self, key: &str, value: &str) {
        if key == "monitors-arrange" && value == "identify:" {
            self.identify_screens();
            return;
        }
        let monitors = crate::display::monitors();
        let mut arranged = false;
        // RESOLUTION AND SCALE are the picked screen's own, applied live
        // (the display settings' way: tried and kept, or under a dissolve).
        if matches!(key, "monitors-mode" | "monitors-scale" | "monitors-rate" | "monitors-battery" | "monitors-hdr") {
            let saved = GolemSettings::load().monitors;
            let screens = page_screens(&crate::display::monitors_shown(), &saved);
            let Some(sel) = picked(&screens, &saved).map(|p| p.sel.clone()) else { return };
            info!("monitors: {key} = {value} on {sel}");
            if key == "monitors-rate" {
                self.refresh_pick_rate(&sel, value);
                return;
            }
            if key == "monitors-battery" {
                self.refresh_pick_battery(&sel, value);
                return;
            }
            if key == "monitors-hdr" {
                self.display_pick_hdr(&sel, value == "on");
                return;
            }
            if key == "monitors-mode" {
                let size = value.split_once('x').and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)));
                if let Some((w, h)) = size {
                    self.set_display_mode_on(Some(&sel), w, h, None);
                }
            } else if let Ok(s) = value.parse::<f64>() {
                self.set_display_scale_on(Some(&sel), s);
            }
            return;
        }
        let main = crate::launcher_prefs::main_screen(&monitors).unwrap_or(0);
        let (mut main_changed, mut alone_changed) = (false, false);
        // A TURN is tried (`TurnTrial`): what was there before is kept
        // aside — before a first turn, not a second one on top.
        let turning = key == "monitors-arrange" && (value.starts_with("cw:") || value.starts_with("ccw:"));
        let before = turning.then(|| match self.monitors_turn.take() {
            Some(t) => t.before,
            None => {
                let g = GolemSettings::load();
                Before { displays: g.displays, monitors: g.monitors }
            }
        });
        if turning {
            // (One thing tried at a time: a resolution being tried goes back.)
            if self.display_trial_screen().is_some() {
                self.revert_display();
            }
        }
        // (Screens changed: a turn or a resolution being tried goes back
        // first — a turn put back puts the Screens from before it back too.)
        if key == "monitors-screens" {
            self.monitors_turn_back();
            if self.display_trial_screen().is_some() {
                self.revert_display();
            }
        }
        // (Another screen picked: a resolution tried on one goes back.)
        if let Some(sel) = value.strip_prefix("pick:").filter(|_| key == "monitors-arrange") {
            self.display_trial_leaves(sel);
        }
        GolemSettings::change(|g| {
            let c = &mut g.monitors;
            let mut screens = kept_together(&monitors, c);
            let isolated = c.screens.as_deref() == Some("isolated");
            match key {
                "monitors-arrange" => {
                    let (verb, sel) = value.split_once(':').unwrap_or((value, ""));
                    match verb {
                        "pick" => c.picked = Some(sel.to_owned()),
                        // (The screen that would be the main one anyway is no
                        // choice: nothing kept, as nothing chosen.)
                        "main" => {
                            let own: Vec<Monitor> = monitors.iter().filter(|m| !m.mirror).cloned().collect();
                            let auto = crate::launcher_prefs::main_screen_of(&own, None).map(|i| own[i].selector());
                            c.main = (auto.as_deref() != Some(sel)).then(|| sel.to_owned());
                            main_changed = true;
                        }
                        "cw" | "ccw" => {
                            if let Some(i) = screens.iter().position(|s| s.sel == sel) {
                                let (b, rot) = turned(screens[i].drawn(), screens[i].rot, if verb == "cw" { 90 } else { -90 });
                                let others: Vec<Box2> = screens.iter().filter(|o| o.sel != sel).map(PageScreen::drawn).collect();
                                let (x, y) = settle(b, &others, isolated);
                                screens[i].at = (x, y);
                                screens[i].rot = rot;
                                keep_places(c, &screens, main);
                                c.picked = Some(sel.to_owned());
                                arranged = true;
                            }
                        }
                        _ => {}
                    }
                }
                // (Only: the picked screen alone, the Screens kept as they were.)
                "monitors-screens" if value == "only" => {
                    let connected = connected_screens();
                    let sels: Vec<String> = connected.iter().map(Monitor::selector).collect();
                    let shown = crate::display::monitors_shown();
                    let pick = picked(&page_screens(&shown, c), c).map(|p| p.sel.clone());
                    c.alone = pick.filter(|s| sels.contains(s)).map(|s| Alone { set: set_key(sels.iter().map(String::as_str)), screen: s });
                    alone_changed = true;
                }
                "monitors-screens" => {
                    c.screens = (value != "extend").then(|| value.to_owned());
                    alone_changed = c.alone.take().is_some();
                }
                "monitors-alone" => {
                    let connected = connected_screens();
                    let sels: Vec<String> = connected.iter().map(Monitor::selector).collect();
                    c.alone = value.strip_prefix("only:").filter(|s| sels.iter().any(|x| x == s)).map(|s| Alone {
                        set: set_key(sels.iter().map(String::as_str)),
                        screen: s.to_owned(),
                    });
                    alone_changed = true;
                }
                "monitors-options" => c.options = (value != "main").then(|| value.to_owned()),
                "monitors-dock" => c.dock = (value != "follows").then(|| value.to_owned()),
                "monitors-lid" => c.lid_keeps_built_in = value == "off",
                _ => return,
            }
            g.store();
        });
        info!("monitors: {key} = {value}");
        if key == "monitors-lid" {
            self.monitors_lid();
        }
        if alone_changed {
            self.monitors_alone_apply();
        }
        if main_changed {
            // The bar, the desktop and the deck go to it; the others are
            // placed from it (it stays where it stands).
            self.sync_parts_home();
            self.monitors_arrange();
        }
        if key == "monitors-screens" && value != "only" {
            self.monitors_screens_apply();
        }
        if arranged {
            self.monitors_arrange();
        }
        if let (true, Some(before)) = (arranged && turning, before) {
            self.monitors_turn_start(before);
        }
    }

    /// A turn is on the screens: kept, or back by itself.
    fn monitors_turn_start(&mut self, before: Before) {
        use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
        crate::persist::write_json("turn trial", &turn_trial_path(), &before);
        let span = std::time::Duration::from_secs(crate::display::KEEP_SECS);
        let deadline = std::time::Instant::now() + span;
        self.monitors_turn = Some(TurnTrial { before, deadline });
        info!("monitors: a turn tried, {} s to keep it", crate::display::KEEP_SECS);
        let armed = self.loop_handle.insert_source(Timer::from_duration(span), move |_, _, app: &mut App| {
            if app.monitors_turn.as_ref().is_some_and(|t| t.deadline == deadline) {
                info!("monitors: the turn not kept in time");
                app.monitors_turn_back();
            }
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            tracing::warn!("monitors: cannot arm the turn's keep timer ({e}), going back now");
            self.monitors_turn_back();
            return;
        }
        // (The seconds left counted down where it is asked.)
        let tick = self.loop_handle.insert_source(Timer::from_duration(std::time::Duration::from_secs(1)), move |_, _, app: &mut App| {
            if app.monitors_turn.as_ref().is_none_or(|t| t.deadline != deadline) {
                return TimeoutAction::Drop;
            }
            app.dirty = true;
            app.schedule_frame();
            TimeoutAction::ToDuration(std::time::Duration::from_secs(1))
        });
        if let Err(e) = tick {
            tracing::warn!("monitors: cannot count the turn's seconds down ({e})");
        }
    }

    /// THE LID, looked at (see `lid_closed`): the built-in off while it is
    /// shut and another screen is on, on otherwise.
    pub(crate) fn monitors_lid(&mut self) {
        let Some(closed) = lid_closed() else {
            return;
        };
        let Some(json) = crate::hypr::monitors_all_json() else {
            return;
        };
        let off: Vec<String> = json
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["disabled"].as_bool() == Some(true))
            .filter_map(|m| m["name"].as_str().map(str::to_owned))
            .collect();
        let all = crate::display::parse_monitors(&json);
        let built_in = crate::launcher_prefs::built_in;
        let Some(inside) = all.iter().find(|m| built_in(m)) else {
            return;
        };
        let inside_off = off.contains(&inside.name);
        let others_on = all.iter().filter(|m| !built_in(m) && !off.contains(&m.name)).count();
        let saved = GolemSettings::load().monitors;
        // (Another screen kept alone: the built-in stays off, lid or not.)
        if alone_now(&saved, &all).is_some_and(|keep| keep != inside.selector()) {
            return;
        }
        let keeps = saved.lid_keeps_built_in;
        let want_off = closed && !keeps && others_on > 0;
        if want_off && !inside_off {
            info!("monitors: the lid shut, another screen on: {} off", inside.name);
            crate::display::set_screen_on(inside, false, None);
        } else if !want_off && inside_off {
            info!("monitors: {} on again (lid {}, {} other screen(s))", inside.name, if closed { "shut" } else { "open" }, others_on);
            if others_on == 0 {
                // ⚠ NO SCREEN ON (the other one unplugged with the lid shut,
                // or a wake with it gone): a rule turning a screen on is not
                // taken then — Hyprland 0.55.4 left it off, or CRASHED on it
                // (rig, 2026-10-22: SEGV in aquamarine's idle dispatch). Its
                // config read again brings it on, with its own rule (the
                // shell puts back what a reload undoes: `SCREEN_DRIFT`).
                static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
                let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
                if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3)) {
                    return;
                }
                *last = Some(std::time::Instant::now());
                crate::hypr::reload_config();
                return;
            }
            let saved = GolemSettings::load().displays.get(&inside.selector()).cloned();
            crate::display::set_screen_on(inside, true, saved.as_ref());
            // Once it is on again: its desks back on it, and the other
            // screens' off it (the compositor gave the built-in another
            // screen's desk: Max's terminals on the TCL's 202, 2026-12-04).
            use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
            let armed = self.loop_handle.insert_source(Timer::from_duration(std::time::Duration::from_millis(900)), |_, _, app: &mut App| {
                app.monitors_desks_settle();
                TimeoutAction::Drop
            });
            if let Err(e) = armed {
                tracing::warn!("monitors: cannot bring the desks home after the lid ({e})");
            }
        }
    }

    /// The compositor tells of the lid: a switch bind of each lid it sees
    /// (made again at every start; the dock is told, and looks).
    pub(crate) fn lid_binds(&self) {
        let Some(ctl) = crate::hypr::ctl_program() else {
            return;
        };
        let mut lua = String::new();
        for name in crate::hypr::switch_names().into_iter().filter(|n| n.to_lowercase().contains("lid")) {
            for how in ["on", "off"] {
                let key = format!("switch:{how}:{name}").replace('"', "");
                // (`|| hyprctl reload`: with the dock not there to be told
                // — crashed, mid-restart — the compositor reads its config
                // again, which turns the built-in on: a lid opened onto a
                // screen the dock had turned off stayed black.)
                lua.push_str(&format!(
                    "hl.unbind(\"{key}\") hl.bind(\"{key}\", hl.dsp.exec_cmd(\"sh -c '{} display lid || hyprctl reload'\"), {{ locked = true }}) ",
                    ctl.display()
                ));
            }
        }
        if !lua.is_empty() && !crate::hypr::eval_ok(&lua) {
            tracing::warn!("monitors: the lid's binds were refused: {lua}");
        }
    }

    /// THE SCREENS TOGETHER, ON THE SCREENS (Max, 2026-11-12: "hace mirror
    /// funcionar"). MIRROR: every other screen shows the main one's picture
    /// — the compositor's own mirror: fitted, black bars where the shapes
    /// differ — and what was on it (its desks and their windows) goes to the
    /// main one meanwhile, as when it is unplugged. EXTEND or ISOLATED: each
    /// its own picture again, where the page has it, its desks back on it,
    /// showing the one it showed. Kept as the screens' own rules
    /// (`GolemSettings::lua`): it holds at the next start, and a screen
    /// plugged in while Mirror is picked mirrors too. Does nothing when the
    /// screens are already so.
    pub(crate) fn monitors_screens_apply(&mut self) {
        let shown = crate::display::monitors_shown();
        let Some(main) = main_index(&shown) else {
            return;
        };
        let saved = GolemSettings::load().monitors;
        let mirror = saved.screens.as_deref() == Some("mirror");
        let target = shown[main].selector();
        // The screens to change: those not showing the main one yet
        // (Mirror), the mirrors (Extend, Isolated).
        let changing: Vec<&Monitor> = shown.iter().enumerate().filter(|&(i, m)| i != main && m.mirror != mirror).map(|(_, m)| m).collect();
        if changing.is_empty() && (!mirror || saved.mirrored.as_deref() == Some(target.as_str())) {
            return;
        }
        // (A screen with no rule of its own yet keeps what it has; one
        // coming back from a mirror stands where the compositor puts it,
        // then where the page has it.)
        let own = |m: &Monitor, placed: bool| crate::display::DisplayChoice {
            mode: m.mode.rule(),
            scale: m.scale,
            position: placed.then(|| format!("{}x{}", m.pos.0.round() as i64, m.pos.1.round() as i64)),
            transform: (m.transform != 0).then_some(m.transform),
        };
        if mirror {
            let desks = shown_desks();
            for m in &changing {
                if let Some(&(_, id)) = desks.iter().find(|(n, _)| *n == m.name) {
                    self.monitors_mirror_desks.retain(|(n, _)| *n != m.name);
                    self.monitors_mirror_desks.push((m.name.clone(), id));
                }
            }
            let choices = GolemSettings::change(|g| {
                let mut choices = Vec::new();
                for m in &changing {
                    let sel = m.selector();
                    let choice = g.displays.get(&sel).cloned().unwrap_or_else(|| own(m, true));
                    g.displays.insert(sel.clone(), choice.clone());
                    choices.push((sel, choice));
                }
                g.monitors.mirrored = Some(target.clone());
                g.store();
                choices
            });
            if choices.is_empty() {
                return;
            }
            info!("monitors: {} showing {}", changing.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", "), shown[main].name);
            if !crate::display::apply_mirroring(&choices, &target) {
                tracing::warn!("monitors: the compositor did not take the mirror");
            }
            self.monitors_read_soon(std::time::Duration::from_millis(700));
            return;
        }
        let choices = GolemSettings::change(|g| {
            let choices: Vec<(String, crate::display::DisplayChoice)> = changing
                .iter()
                .map(|m| {
                    let sel = m.selector();
                    let choice = g.displays.get(&sel).cloned().unwrap_or_else(|| own(m, false));
                    (sel, choice)
                })
                .collect();
            if g.monitors.mirrored.take().is_some() {
                g.store();
            }
            choices
        });
        if choices.is_empty() {
            return;
        }
        let names: Vec<String> = changing.iter().map(|m| m.name.clone()).collect();
        info!("monitors: {} on their own again", names.join(", "));
        // (The keyboard stays where it is.)
        let keys = crate::hypr::fresh_json("activewindow").and_then(|w| w["address"].as_str().map(str::to_owned)).filter(|a| !a.is_empty());
        let here = crate::hypr::fresh_json("monitors")
            .and_then(|j| j.as_array()?.iter().find(|m| m["focused"].as_bool() == Some(true))?["name"].as_str().map(str::to_owned));
        if !crate::display::apply_mirroring(&choices, "") {
            tracing::warn!("monitors: the compositor did not take the screens back");
            return;
        }
        // Once the compositor has them back: where the page has them, their
        // desks on them, the wallpaper on them (no "monitoradded" says so).
        use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
        use std::time::Duration;
        let armed = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(500)), move |_, _, app: &mut App| {
            // ⚠ HYPRLAND 0.55.4 (rig, 2026-11-12): a screen that was a
            // mirror AS IT CONNECTED — its rule said so: every start, every
            // plug while Mirror is picked — is never made an output for the
            // programs, not even once it stops mirroring (its listener is
            // skipped with its output): nothing could be put on it, the
            // wallpaper, the bar and the dock included. Turned off and on
            // again, it is one. (Only with another screen on: from no screen
            // on, a screen turned on crashed this Hyprland.)
            let blind: Vec<Monitor> = crate::display::monitors().into_iter().filter(|m| names.contains(&m.name) && app.output_named(&m.name).is_none()).collect();
            let others_on = app.output_state.outputs().next().is_some();
            if blind.is_empty() || !others_on {
                app.monitors_arrange();
                app.monitors_desks_home(&names, keys.as_deref(), here.as_deref());
                crate::controls::reassert_wallpaper();
                return TimeoutAction::Drop;
            }
            for m in &blind {
                info!("monitors: {} is not an output for the programs; off and on again", m.name);
                crate::display::set_screen_on(m, false, None);
            }
            let (names, keys, here) = (names.clone(), keys.clone(), here.clone());
            let armed = app.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(600)), move |_, _, app: &mut App| {
                let displays = GolemSettings::load().displays;
                for m in &blind {
                    crate::display::set_screen_on(m, true, displays.get(&m.selector()));
                }
                // (It comes back as a screen plugged in: arranged and given
                // the wallpaper by that; its desks come home after.)
                let (names, keys, here) = (names.clone(), keys.clone(), here.clone());
                let armed = app.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(1200)), move |_, _, app: &mut App| {
                    app.monitors_desks_home(&names, keys.as_deref(), here.as_deref());
                    TimeoutAction::Drop
                });
                if let Err(e) = armed {
                    tracing::warn!("monitors: cannot bring the desks home ({e})");
                }
                TimeoutAction::Drop
            });
            if let Err(e) = armed {
                tracing::warn!("monitors: cannot turn the screens on again ({e})");
            }
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            tracing::warn!("monitors: cannot put the screens back in place ({e})");
        }
    }

    /// The compositor gives a screen that stops mirroring only its first
    /// desk back: the others stayed on the main screen. Every desk bound to
    /// screens `names` (the workspace rules: `hyprland.lua`'s SCREENS) goes
    /// home, and each screen shows the desk it showed before it mirrored;
    /// the keyboard back on window `keys` (else screen `here`), the pointer
    /// left where it is.
    fn monitors_desks_home(&mut self, names: &[String], keys: Option<&str>, here: Option<&str>) {
        let screens = crate::display::monitors();
        let rules = crate::hypr::fresh_json("workspacerules").unwrap_or_default();
        let spaces = crate::hypr::fresh_json("workspaces").unwrap_or_default();
        let rules = rules.as_array().map(Vec::as_slice).unwrap_or_default();
        let spaces = spaces.as_array().map(Vec::as_slice).unwrap_or_default();
        let mut lua = String::new();
        for name in names {
            let Some(m) = screens.iter().find(|m| &m.name == name) else {
                continue;
            };
            let bound = |id: i64| {
                let id = id.to_string();
                rules.iter().any(|r| r["workspaceString"].as_str() == Some(id.as_str()) && names_screen(r["monitor"].as_str().unwrap_or(""), m))
            };
            for w in spaces {
                let Some(id) = w["id"].as_i64().filter(|&id| id > 0) else {
                    continue;
                };
                if bound(id) && w["monitor"].as_str() != Some(name.as_str()) {
                    lua.push_str(&format!("hl.dispatch(hl.dsp.workspace.move({{ workspace = \"{id}\", monitor = \"{name}\" }})) "));
                }
            }
            // (The desk it showed as it began to mirror; else the newest of
            // its own it showed — a desk of another screen it showed
            // meanwhile, as when another screen went, is not its own.)
            let mirrored = self.monitors_mirror_desks.iter().position(|(n, _)| n == name).map(|i| self.monitors_mirror_desks.remove(i).1);
            let shown = mirrored
                .filter(|&id| bound(id))
                .or_else(|| self.screen_desks.iter().rev().filter(|(n, _)| n == name).map(|&(_, id)| id).find(|&id| bound(id)));
            // (Already showing it: nothing to do.)
            let now =crate::hypr::fresh_json("monitors")
                .and_then(|j| j.as_array()?.iter().find(|x| x["name"].as_str() == Some(name.as_str()))?["activeWorkspace"]["id"].as_i64());
            if let Some(id) = shown.filter(|&id| now != Some(id)) {
                lua.push_str(&format!("hl.dispatch(hl.dsp.focus({{ workspace = {id} }})) "));
            }
        }
        if lua.is_empty() {
            return;
        }
        match (keys, here) {
            (Some(addr), _) => lua.push_str(&format!("hl.dispatch(hl.dsp.focus({{ window = \"address:{addr}\" }})) ")),
            (None, Some(mon)) => lua.push_str(&format!("hl.dispatch(hl.dsp.focus({{ monitor = \"{mon}\" }})) ")),
            (None, None) => {}
        }
        let lua = format!("hl.config({{ [\"cursor.no_warps\"] = true }}) {lua}hl.config({{ [\"cursor.no_warps\"] = false }})");
        if !crate::hypr::eval_ok(&lua) {
            tracing::warn!("monitors: the desks did not go home: {lua}");
        }
    }

    /// EVERY SCREEN'S DESKS ON IT (Max's terminals on the TCL's desk 202 on
    /// the laptop after the lid opened; the TV's desk on the laptop after the
    /// three screens' storm, 2026-12-05): the compositor does not take a desk
    /// home when its screen comes back — plugged in again, a lid opened. Each
    /// connected screen gets every desk bound to it back, showing the newest
    /// of its own it showed. Not while the screens mirror (`Mirror` brings its
    /// own home) or the overview is up.
    pub(crate) fn monitors_desks_settle(&mut self) {
        if self.overview_active || GolemSettings::load().monitors.screens.as_deref() == Some("mirror") {
            return;
        }
        let names: Vec<String> = crate::display::monitors().into_iter().filter(|m| !m.mirror).map(|m| m.name).collect();
        if names.len() < 2 {
            return;
        }
        let keys = crate::hypr::fresh_json("activewindow").and_then(|w| w["address"].as_str().map(str::to_owned)).filter(|a| !a.is_empty());
        let here = crate::hypr::fresh_json("monitors")
            .and_then(|j| j.as_array()?.iter().find(|m| m["focused"].as_bool() == Some(true))?["name"].as_str().map(str::to_owned));
        self.monitors_desks_home(&names, keys.as_deref(), here.as_deref());
    }

    /// ONE SCREEN ALONE, on the screens (`MonitorsChoice::alone`): with its
    /// set connected, the kept one on and every other off; otherwise every
    /// screen turned off for it on again (the built-in under a shut lid left
    /// to the lid). Runtime only, never in the screens' rules: a start with
    /// the kept screen gone must not find every screen off. The screens are
    /// arranged and their desks brought home once the change has landed.
    pub(crate) fn monitors_alone_apply(&mut self) {
        let Some(json) = crate::hypr::monitors_all_json() else {
            return;
        };
        let all = crate::display::parse_monitors(&json);
        let off: Vec<String> = json
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["disabled"].as_bool() == Some(true))
            .filter_map(|m| m["name"].as_str().map(str::to_owned))
            .collect();
        let saved = GolemSettings::load();
        let keep = alone_now(&saved.monitors, &all);
        let is_off = |m: &Monitor| off.contains(&m.name);
        let some_on = all.iter().any(|m| !is_off(m));
        let mut changed = false;
        let mut ours = alone_off_read();
        match keep {
            Some(keep) => {
                if let Some(m) = all.iter().find(|m| m.selector() == keep && is_off(m)) {
                    if !some_on {
                        // (From no screen on a screen turned on is not taken:
                        // the config read again brings it.)
                        crate::hypr::reload_config();
                        return;
                    }
                    info!("monitors: {} on, alone", m.name);
                    crate::display::set_screen_on(m, true, saved.displays.get(&keep));
                    ours.retain(|n| *n != m.name);
                    changed = true;
                }
                for m in all.iter().filter(|m| m.selector() != keep && !is_off(m)) {
                    info!("monitors: {} off ({} alone)", m.name, keep);
                    crate::display::set_screen_on(m, false, None);
                    if !ours.contains(&m.name) {
                        ours.push(m.name.clone());
                    }
                    changed = true;
                }
                alone_off_write(&ours);
            }
            None => {
                let lid_holds = |m: &Monitor| {
                    crate::launcher_prefs::built_in(m) && lid_closed() == Some(true) && !saved.monitors.lid_keeps_built_in && all.iter().any(|o| !crate::launcher_prefs::built_in(o))
                };
                // (Only the screens the dock turned off for it.)
                let back: Vec<&Monitor> = all.iter().filter(|m| is_off(m) && ours.contains(&m.name) && !lid_holds(m)).collect();
                if back.is_empty() {
                    // (Gone or on again by other hands: forgotten.)
                    let kept: Vec<String> = ours.iter().filter(|n| all.iter().any(|m| &m.name == *n && is_off(m))).cloned().collect();
                    if kept != ours {
                        alone_off_write(&kept);
                    }
                    return;
                }
                if !some_on {
                    crate::hypr::reload_config();
                    return;
                }
                for m in back {
                    info!("monitors: {} on again (no screen alone)", m.name);
                    crate::display::set_screen_on(m, true, saved.displays.get(&m.selector()));
                    ours.retain(|n| *n != m.name);
                    changed = true;
                }
                alone_off_write(&ours);
            }
        }
        if !changed {
            return;
        }
        use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
        let armed = self.loop_handle.insert_source(Timer::from_duration(std::time::Duration::from_millis(900)), |_, _, app: &mut App| {
            app.sync_parts_home();
            app.monitors_keep_arranged();
            app.monitors_desks_settle();
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            tracing::warn!("monitors: cannot settle the screens after the switch ({e})");
        }
        self.monitors_read_soon(std::time::Duration::from_millis(1200));
    }

    /// THE QUICK SWITCH (the display key, Windows' Win+P): the Monitors page
    /// in its box mid-screen; pressed again while it is up, the next way of
    /// the screens (see [`switch_ways`]) is put on.
    pub(crate) fn monitors_switch(&mut self) {
        let up = self.quick.open_control_label() == Some("Monitors") && self.fast.boxed.is_some();
        if !up {
            self.settings_box("Monitors");
            return;
        }
        let connected = connected_screens();
        if connected.len() < 2 {
            return;
        }
        let saved = GolemSettings::load().monitors;
        let own: Vec<Monitor> = connected.iter().filter(|m| !m.mirror).cloned().collect();
        let main_sel = crate::launcher_prefs::main_screen(&own).map(|i| own[i].selector());
        let ways = switch_ways(&connected, main_sel.as_deref());
        let alone = alone_now(&saved, &connected);
        let now = ways
            .iter()
            .position(|(_, a, s)| match &alone {
                Some(keep) => a == &format!("only:{keep}"),
                None => a == "all" && *s == saved.screens.as_deref().unwrap_or("extend"),
            })
            .unwrap_or(0);
        let (words, alone_pick, screens_pick) = ways[(now + 1) % ways.len()].clone();
        info!("monitors: the quick switch to {words}");
        // (Screens first: a mirror set up before the others come on.)
        if screens_pick != saved.screens.as_deref().unwrap_or("extend") {
            self.monitors_pick("monitors-screens", screens_pick);
        }
        self.monitors_pick("monitors-alone", &alone_pick);
    }

    /// SEND THE WINDOW TO ANOTHER SCREEN (Windows' Win+Shift+← →): the
    /// window with the keyboard goes to the desk the screen `way` of it shows
    /// — `left`, `right`, `up`, `down` (the nearest screen that way), `next`,
    /// `prev` (round the screens in their order on the desk) — and the
    /// keyboard and the pointer go with it.
    pub(crate) fn monitors_send(&mut self, way: &str) {
        let Some(win) = crate::hypr::fresh_json("activewindow") else {
            return;
        };
        let Some(addr) = win["address"].as_str().filter(|a| !a.is_empty()).map(str::to_owned) else {
            return;
        };
        let Some(json) = crate::hypr::fresh_json("monitors") else {
            return;
        };
        struct Scr {
            name: String,
            id: i64,
            rect: (f64, f64, f64, f64),
            desk: i64,
        }
        let screens: Vec<Scr> = json
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["disabled"].as_bool() != Some(true) && m["name"].as_str().is_some_and(|n| !crate::display::stand_in(n)))
            .filter_map(|m| {
                let scale = m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
                let turned = m["transform"].as_i64().unwrap_or(0) % 2 == 1;
                let (w, h) = (m["width"].as_f64()? / scale, m["height"].as_f64()? / scale);
                let (w, h) = if turned { (h, w) } else { (w, h) };
                Some(Scr {
                    name: m["name"].as_str()?.to_owned(),
                    id: m["id"].as_i64()?,
                    rect: (m["x"].as_f64()?, m["y"].as_f64()?, w, h),
                    desk: m["activeWorkspace"]["id"].as_i64()?,
                })
            })
            .collect();
        if screens.len() < 2 {
            return;
        }
        let here = win["monitor"].as_i64().and_then(|id| screens.iter().position(|s| s.id == id)).unwrap_or(0);
        let Some(to) = send_target(&screens.iter().map(|s| s.rect).collect::<Vec<_>>(), here, way) else {
            info!("monitors: no screen {way} of {}", screens[here].name);
            return;
        };
        let (target, desk) = (&screens[to].name, screens[to].desk);
        info!("monitors: window {addr} sent {way}, to {target} (desk {desk})");
        // (The keyboard said again after the move: the move alone left the
        // window without it now and then — rig, 2026-12-06.)
        let lua = format!(
            "hl.dispatch(hl.dsp.window.move({{ workspace = \"{desk}\", window = \"address:{addr}\" }})) hl.dispatch(hl.dsp.focus({{ window = \"address:{addr}\" }}))"
        );
        if !crate::hypr::eval_ok(&lua) {
            tracing::warn!("monitors: the window did not go: {lua}");
            return;
        }
        // A floating window lands at the spot of the new screen it stood at
        // on this one, and wholly on it, title bar and all (Max, 2026-12-10:
        // Hyprland's landing left its bar off the screen) — `window_memory_sent`.
        if win["floating"].as_bool() == Some(true) {
            let (sx, sy, sw, sh) = screens[here].rect;
            let num = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0);
            let (x, y, w, h) = (num(&win["at"][0]), num(&win["at"][1]), num(&win["size"][0]), num(&win["size"][1]));
            let at = ((x + w / 2.0 - sx) / sw.max(1.0), (y + h / 2.0 - sy) / sh.max(1.0));
            self.window_memory_sent(&addr, at);
        }
    }

    /// The Monitors page has just opened (the control panel's or the quick
    /// box's) with two screens or more: each says its name on it.
    pub(crate) fn monitors_page_watch(&mut self) {
        let open = |p: &crate::panel::Panel| p.open_control_label() == Some("Monitors");
        let now = open(self.settings_panel()) || open(&self.quick);
        if now && !self.monitors_page_was_open && self.output_state.outputs().nth(1).is_some() {
            self.identify_screens();
        }
        self.monitors_page_was_open = now;
    }

    /// Seconds the turn being tried still has.
    pub(crate) fn monitors_turn_left(&self) -> Option<f32> {
        self.monitors_turn
            .as_ref()
            .map(|t| t.deadline.saturating_duration_since(std::time::Instant::now()).as_secs_f32())
    }

    /// Keep the turn being tried (false: none).
    pub(crate) fn monitors_turn_keep(&mut self) -> bool {
        if self.monitors_turn.take().is_none() {
            return false;
        }
        let _ = std::fs::remove_file(turn_trial_path());
        info!("monitors: the turn kept");
        self.monitors_read_soon(std::time::Duration::from_millis(1));
        self.schedule_frame();
        true
    }

    /// THE ROTATE KEY (Max, 2026-12-08, after the TCL turned out to report
    /// no orientation: its "Screen Orientation" answers 0° standing on its
    /// side too). The screen the keyboard and the pointer are on, turned at
    /// once and kept: the key is the choice and, pressed again, turns it
    /// back, so no seconds to keep it (the page's arrows have those). It turns
    /// as the page's arrows do: about its middle, the others moved clear, its
    /// place and turn saved. `way`: an arrow ("up", "right", "down", "left":
    /// the way the monitor was turned), None (landscape ↔ portrait) or
    /// "cw"/"ccw" (`turn_steps`).
    pub(crate) fn monitors_turn_here(&mut self, way: Option<&str>) {
        let shown = crate::display::monitors_shown();
        let Some(sel) = shown.iter().find(|m| m.focused).map(Monitor::selector) else {
            tracing::warn!("monitors: turn: no screen has the focus");
            return;
        };
        let saved = GolemSettings::load().monitors;
        let Some(rot) = page_screens(&shown, &saved).iter().find(|s| s.sel == sel).map(|s| s.rot) else {
            return;
        };
        let portrait = LAST_PORTRAIT.lock().ok().and_then(|l| l.get(&sel).copied()).unwrap_or(90);
        let Some((to, steps)) = turn_steps(rot, way, portrait) else {
            tracing::warn!("monitors: turn {way:?}: cw, ccw or nothing");
            return;
        };
        for verb in &steps {
            self.monitors_pick("monitors-arrange", &format!("{verb}:{sel}"));
        }
        if to % 180 == 90 {
            if let Ok(mut l) = LAST_PORTRAIT.lock() {
                l.insert(sel.clone(), to);
            }
        }
        self.monitors_turn_keep();
        info!("monitors: {sel} turned {rot}° -> {to}° by the key");
    }

    /// The turn being tried goes back: the choices from before, on the
    /// screens again (false: none).
    pub(crate) fn monitors_turn_back(&mut self) -> bool {
        let Some(t) = self.monitors_turn.take() else {
            return false;
        };
        info!("monitors: the turn goes back");
        self.monitors_put_back(t.before);
        true
    }

    fn monitors_put_back(&mut self, before: Before) {
        GolemSettings::change(|g| {
            g.displays = before.displays;
            g.monitors = before.monitors;
            g.store();
        });
        let _ = std::fs::remove_file(turn_trial_path());
        self.monitors_arrange();
        self.schedule_frame();
    }

    /// At start: a turn tried and never kept (the session ended during it)
    /// goes back.
    pub(crate) fn monitors_turn_left_over(&mut self) {
        let Some(before) = crate::persist::read_json::<Before>(&turn_trial_path()) else {
            return;
        };
        info!("monitors: a turn tried and never kept goes back");
        self.monitors_put_back(before);
    }

    /// THE ARRANGEMENT, ON THE SCREENS: every screen put where the page has
    /// it — the whole moved so the main screen is at 0,0 — and turned as it has it,
    /// in one evaluation, then kept as the screens' own rules (their mode
    /// and scale as they are) and the page's places made those.
    pub(crate) fn monitors_arrange(&mut self) {
        self.monitors_place(false);
    }

    /// A screen changed size (a scale, a resolution, a turn): the places it
    /// had were for its old size — a gap or an overlap now, and the pointer
    /// no longer crosses. Every screen is put back where the page has it,
    /// if one is not there.
    pub(crate) fn monitors_keep_arranged(&mut self) {
        self.monitors_place(true);
    }

    /// Two connected screens that say they are the same: each is kept by
    /// its connector from now on, its choices so far handed to each.
    pub(crate) fn monitors_part_twins(&mut self) {
        let monitors = crate::display::monitors();
        let mut dock = Vec::new();
        crate::display::part_twins(&monitors, |key, names| dock.push((key.to_owned(), names.to_vec())));
        let mut changed = false;
        for (key, names) in dock {
            if let Some(size) = self.settings.dock_sizes.remove(&key) {
                for name in &names {
                    self.settings.dock_sizes.entry(name.clone()).or_insert(size);
                }
                changed = true;
            }
            if let Some(i) = self.settings.launcher_screens_off.iter().position(|s| *s == key) {
                self.settings.launcher_screens_off.remove(i);
                for name in names {
                    if !self.settings.launcher_screens_off.contains(&name) {
                        self.settings.launcher_screens_off.push(name);
                    }
                }
                changed = true;
            }
        }
        if changed {
            self.settings.save();
        }
    }

    /// A screen plugged in or out: once the compositor has put its own
    /// rules on them, the screens as the page has them (one gone from the
    /// middle of a row left the others apart).
    /// A SCREEN ON WITH NO PICTURE (0x0: asleep as it was plugged in, its
    /// EDID listed no modes; `display::modeless`). Waking it sends no word,
    /// so the compositor is asked to look again — its config read again —
    /// after 3 s, then 6, 12… up to a minute apart, for ten minutes; a
    /// screen plugged in or out starts the count again. One watch at a time.
    /// (Omarchy does this from a shell loop, for ever; a screen that never
    /// gets a mode would have this desktop reloading once a minute for ever.)
    pub(crate) fn monitors_modeless(&mut self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static WATCHING: AtomicBool = AtomicBool::new(false);
        let any = || crate::hypr::monitors_all_json().is_some_and(|j| j.as_array().is_some_and(|a| a.iter().any(crate::display::modeless)));
        if !any() || WATCHING.swap(true, Ordering::SeqCst) {
            return;
        }
        info!("monitors: a screen is on with no mode; the compositor is asked to look again");
        fn arm(app: &mut App, wait: u64, spent: u64) {
            use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
            let armed = app.loop_handle.insert_source(Timer::from_duration(std::time::Duration::from_secs(wait)), move |_, _, app: &mut App| {
                let still = crate::hypr::monitors_all_json().is_some_and(|j| j.as_array().is_some_and(|a| a.iter().any(crate::display::modeless)));
                if !still || spent + wait >= MODELESS_GIVE_UP {
                    info!("monitors: the screen with no mode {}", if still { "still has none; left until a screen is plugged" } else { "has one now" });
                    WATCHING.store(false, Ordering::SeqCst);
                    return TimeoutAction::Drop;
                }
                // ROOM FIRST (three screens, 2026-12-05): the others may be
                // taking every pipe the chip has (the TCL's 4K at 165 Hz takes
                // two). The heaviest steps down a rate and the screen is asked
                // again; only with nothing left to step is the config read
                // again (which would put the heavy rate back meanwhile).
                if app.monitors_make_room() {
                    arm(app, MODELESS_FIRST, spent + wait);
                    return TimeoutAction::Drop;
                }
                crate::hypr::reload_config();
                arm(app, modeless_wait(wait), spent + wait);
                TimeoutAction::Drop
            });
            if armed.is_err() {
                WATCHING.store(false, Ordering::SeqCst);
            }
        }
        arm(self, MODELESS_FIRST, 0);
    }

    /// A screen is on with no picture beside others: the screen drawing the
    /// most pixels a second steps its rate down one (never under 60), kept as
    /// what this set of screens leaves it (`MonitorsChoice::caps`, applied
    /// by `refresh_assert` from then on), and the screen with no picture is
    /// asked again. False: nothing to step (no other screen on, or all at 60).
    pub(crate) fn monitors_make_room(&mut self) -> bool {
        let Some(json) = crate::hypr::monitors_all_json() else {
            return false;
        };
        let modeless: Vec<(String, String)> = json
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| crate::display::modeless(m))
            .filter_map(|m| Some((m["name"].as_str()?.to_owned(), m["description"].as_str().unwrap_or("").trim().to_owned())))
            .filter(|(n, _)| !crate::display::stand_in(n))
            .collect();
        if modeless.is_empty() {
            return false;
        }
        let others = crate::display::monitors();
        let rates_of = |m: &Monitor| {
            let mut rates: Vec<f64> = m.modes.iter().filter(|x| x.same_size(&m.mode)).map(|x| x.hz).collect();
            rates.sort_by(f64::total_cmp);
            rates.dedup_by(|a, b| (*a - *b).abs() < 0.5);
            rates
        };
        let steppable: Vec<Option<(u32, u32, f64)>> = others
            .iter()
            .map(|m| (!m.mirror && crate::refresh::step_down(&rates_of(m), m.mode.hz).is_some()).then_some((m.mode.w, m.mode.h, m.mode.hz)))
            .collect();
        let Some(i) = crate::refresh::heaviest(&steppable) else {
            return false;
        };
        let m = &others[i];
        let Some(next) = crate::refresh::step_down(&rates_of(m), m.mode.hz) else {
            return false;
        };
        let (sel, set) = (m.selector(), crate::display::connected_set());
        info!(
            "monitors: {} has no picture beside the others; {} steps down {} -> {}",
            modeless.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", "),
            m.name,
            crate::refresh::hz_text(m.mode.hz),
            crate::refresh::hz_text(next)
        );
        let saved = GolemSettings::change(|g| {
            g.monitors.caps.entry(set).or_default().insert(sel.clone(), next);
            g.store();
            g.displays.clone()
        });
        let rule = crate::display::DisplayChoice {
            mode: crate::display::Mode { hz: next, ..m.mode }.rule(),
            scale: m.scale,
            position: saved.get(&sel).and_then(|c| c.position.clone()).or_else(|| Some(format!("{}x{}", m.pos.0.round() as i64, m.pos.1.round() as i64))),
            transform: saved.get(&sel).and_then(|c| c.transform),
        };
        crate::display::apply_choice(&sel, &rule);
        // The screen with no picture asked again once the pipe is free: its
        // own rule (or the compositor's own way for one nobody set).
        use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
        let armed = self.loop_handle.insert_source(Timer::from_duration(std::time::Duration::from_millis(1200)), move |_, _, _app: &mut App| {
            let saved = GolemSettings::load().displays;
            for (name, desc) in &modeless {
                let sel = if desc.is_empty() { name.clone() } else { format!("desc:{desc}") };
                match saved.get(&sel) {
                    Some(rule) => {
                        crate::display::apply_choice(&sel, rule);
                    }
                    None => {
                        crate::hypr::eval(&format!(
                            "hl.monitor({{ output = {}, mode = \"preferred\", position = \"auto\", scale = \"auto\" }})",
                            crate::display::lua_quote(name)
                        ));
                    }
                }
            }
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            tracing::warn!("monitors: cannot ask the screen again ({e})");
        }
        true
    }

    pub(crate) fn monitors_plugged(&mut self) {
        use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
        self.monitors_part_twins();
        self.monitors_modeless();
        let armed = self.loop_handle.insert_source(Timer::from_duration(std::time::Duration::from_millis(700)), |_, _, app: &mut App| {
            // (A screen plugged in with the lid shut: the built-in goes off.)
            app.monitors_lid();
            // (…one screen alone with this set: the others go off.)
            app.monitors_alone_apply();
            // (…with Mirror picked, a screen new to its rules mirrors too.)
            app.monitors_screens_apply();
            app.monitors_keep_arranged();
            // (…and every screen's desks on it again, showing what it showed.)
            app.monitors_desks_settle();
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            tracing::warn!("monitors: cannot arrange after a plug ({e})");
        }
    }

    /// [`Self::monitors_arrange`]; `only_moved`: only when the page has been
    /// arranged and a screen is not where it has it. What is ON each screen
    /// is what is put back with it — a resolution being tried included (its
    /// own keep or its going back decides what is saved of it).
    fn monitors_place(&mut self, only_moved: bool) {
        let monitors = crate::display::monitors();
        let trial = self.display_trial_screen();
        let applied = GolemSettings::change(|g| {
            if g.monitors.screens.as_deref() == Some("mirror") {
                return None;
            }
            // A set of screens that was arranged before comes back as it was
            // (a plug, an unplug, the dock's start: every way in is here).
            let sels: Vec<String> = monitors.iter().map(crate::display::Monitor::selector).collect();
            let sels: Vec<&str> = sels.iter().map(String::as_str).collect();
            let main_sel = crate::launcher_prefs::main_screen(&monitors).and_then(|i| sels.get(i).copied());
            if recall_layout(&mut g.monitors, &sels, main_sel) {
                info!("monitors: this set of screens was arranged before, its places are back");
                g.store();
            }
            if only_moved && (monitors.len() < 2 || g.monitors.places.is_empty()) {
                return None;
            }
            let screens = kept_together(&monitors, &g.monitors);
            // The MAIN screen stays where it is (what makes it the main one
            // with no built-in — and 0,0 put on a lone TV, with the lid shut,
            // met the laptop's own 0,0 when it opened): the others stand
            // where the drawing has them from it.
            let main = crate::launcher_prefs::main_screen(&monitors).unwrap_or(0);
            let anchor = monitors.get(main).map_or((0.0, 0.0), |m| (m.pos.0.round(), m.pos.1.round()));
            let corners = logical_from_mm(&screens, main, g.monitors.screens.as_deref() == Some("isolated"));
            let mut choices = Vec::new();
            let mut there = true;
            for ((s, (x, y)), m) in screens.iter().zip(corners).zip(&monitors) {
                // (A flipped screen stays flipped: the page only turns.)
                let transform = (s.rot / 90 % 4) as u8 + if m.transform >= 4 { 4 } else { 0 };
                let (x, y) = ((x + anchor.0) as i64, (y + anchor.1) as i64);
                there &= m.pos.0.round() as i64 == x && m.pos.1.round() as i64 == y && m.transform == transform;
                let choice = crate::display::DisplayChoice {
                    mode: m.mode.rule(),
                    scale: m.scale,
                    position: Some(format!("{x}x{y}")),
                    transform: Some(transform),
                };
                choices.push((s.sel.clone(), choice));
            }
            if only_moved && there {
                return None;
            }
            if !crate::display::apply_all(&choices) {
                return Some(Err(()));
            }
            keep_places(&mut g.monitors, &screens, main);
            let mut tried = None;
            for (sel, choice) in choices {
                if trial.as_deref() == Some(sel.as_str()) {
                    // (Being tried: only where it stands is its own yet.)
                    if let Some(saved) = g.displays.get_mut(&sel) {
                        saved.position.clone_from(&choice.position);
                        saved.transform = choice.transform;
                    }
                    tried = Some(choice);
                } else {
                    g.displays.insert(sel, choice);
                }
            }
            g.store();
            Some(Ok(tried))
        });
        let applied = match applied {
            Some(Ok(tried)) => {
                if let Some(choice) = tried {
                    self.display_trial_placed(choice.position, choice.transform);
                }
                Some(true)
            }
            Some(Err(())) => Some(false),
            None => None,
        };
        match applied {
            Some(true) => {
                info!("monitors: the screens arranged as the page has them");
                // The layers on the screens moved with them, once the
                // compositor has moved the screens.
                use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
                // …and the windows on a screen turned turn with it: a
                // vertical screen's are tall (`window_memory.rs`).
                let armed = self.loop_handle.insert_source(Timer::from_duration(std::time::Duration::from_millis(120)), |_, _, app: &mut App| {
                    app.nudge_layers();
                    app.windows_follow_screens();
                    TimeoutAction::Drop
                });
                if armed.is_err() {
                    self.nudge_layers();
                    self.windows_follow_screens();
                }
            }
            Some(false) => tracing::warn!("monitors: the compositor did not take the arrangement"),
            None => {}
        }
        // (The pages read the screens again once they have moved.)
        self.monitors_read_soon(std::time::Duration::from_millis(400));
    }

    /// The Monitors page, when it is open, read again in `after`: the
    /// compositor takes a moment to make a change of resolution or scale.
    pub(crate) fn monitors_read_soon(&mut self, after: std::time::Duration) {
        use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
        let open = |p: &crate::panel::Panel| p.open_control_label() == Some("Monitors");
        if !open(self.settings_panel()) && !open(&self.quick) {
            return;
        }
        let armed = self.loop_handle.insert_source(Timer::from_duration(after), |_, _, app: &mut App| {
            let ui = app.ui_facts();
            app.controls_send(crate::controls::ControlCommand::Read("Monitors", ui));
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            tracing::warn!("monitors: cannot read the page again ({e})");
        }
    }

    /// A screen dragged in the drawing and let go at `(x, y)` (mm): it rests
    /// where the magnet and its sides say, saved; the screens are arranged
    /// so and the page is read again.
    pub(crate) fn monitors_moved(&mut self, sel: &str, x: f64, y: f64) {
        let monitors = crate::display::monitors();
        let main = crate::launcher_prefs::main_screen(&monitors).unwrap_or(0);
        let found = GolemSettings::change(|g| {
            let c = &mut g.monitors;
            // (Against the screens as the page drew them: the drop was.)
            let mut screens = kept_together(&monitors, c);
            let Some(i) = screens.iter().position(|s| s.sel == sel) else {
                return false;
            };
            let others: Vec<Box2> = screens.iter().filter(|o| o.sel != sel).map(PageScreen::drawn).collect();
            let d = Box2 { x, y, ..screens[i].drawn() };
            let (x, y) = settle(d, &others, c.screens.as_deref() == Some("isolated"));
            screens[i].at = (x, y);
            keep_places(c, &screens, main);
            c.picked = Some(sel.to_owned());
            g.store();
            info!("monitors: {sel} arranged at {x},{y}");
            true
        });
        if !found {
            tracing::warn!("monitors: no screen known as {sel:?}");
            return;
        }
        // …and the real screens moved so.
        self.monitors_arrange();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: Box2 = Box2 { x: 0.0, y: 0.0, w: 2000.0, h: 1250.0 };

    #[test]
    fn a_side_near_another_sticks_to_it_and_lines_up() {
        // Dropped a little off the laptop's right side, a little low.
        let held = Box2 { x: 2060.0, y: 40.0, w: 3840.0, h: 2160.0 };
        let (x, y, side) = magnet(held, &[LAPTOP], 100.0, 0.0);
        assert_eq!((x, y, side), (2000.0, 0.0, Some((Side::Right, 0))), "touching, tops lined up");
        // Far from every side: free.
        let far = Box2 { x: 2600.0, y: 900.0, ..held };
        assert_eq!(magnet(far, &[LAPTOP], 100.0, 0.0), (2600.0, 900.0, None));
    }

    #[test]
    fn dropped_anywhere_it_rests_against_the_nearest_side() {
        let held = Box2 { x: 300.0, y: 1700.0, w: 3840.0, h: 2160.0 };
        let (x, y) = settle(held, &[LAPTOP], false);
        assert_eq!(y, 1250.0, "below the laptop, touching");
        assert!(x < 2000.0 - 120.0 && x + 3840.0 > 120.0, "and facing it");
        // On top of it: off it.
        let over = Box2 { x: 200.0, y: 100.0, w: 3840.0, h: 2160.0 };
        let (x, y) = settle(over, &[LAPTOP], false);
        assert!(!Box2 { x, y, ..over }.overlaps(&LAPTOP));
    }

    #[test]
    fn isolated_screens_stay_apart() {
        let away = Box2 { x: 5000.0, y: 3000.0, w: 1920.0, h: 1080.0 };
        assert_eq!(settle(away, &[LAPTOP], true), (5000.0, 3000.0), "left where it was");
        let over = Box2 { x: 100.0, y: 100.0, ..away };
        let (x, y) = settle(over, &[LAPTOP], true);
        let b = Box2 { x, y, ..away };
        assert!(!b.overlaps(&LAPTOP));
        let gap = (b.x - (LAPTOP.x + LAPTOP.w)).max(LAPTOP.x - (b.x + b.w)).max(b.y - (LAPTOP.y + LAPTOP.h)).max(LAPTOP.y - (b.y + b.h));
        assert!((gap - ISOLATED_GAP).abs() < 1.0, "a gap apart");
    }

    #[test]
    fn the_rotate_key_goes_between_landscape_and_portrait() {
        // Landscape → the portrait side last used (first time: clockwise).
        assert_eq!(turn_steps(0, None, 90), Some((90, vec!["cw"])));
        assert_eq!(turn_steps(0, None, 270), Some((270, vec!["ccw"])));
        // Portrait → back upright, the short way.
        assert_eq!(turn_steps(90, None, 90), Some((0, vec!["ccw"])));
        assert_eq!(turn_steps(270, None, 90), Some((0, vec!["cw"])));
        // Upside down counts as landscape.
        assert_eq!(turn_steps(180, None, 90), Some((90, vec!["ccw"])));
        // A quarter turn each way, round.
        assert_eq!(turn_steps(270, Some("cw"), 90), Some((0, vec!["cw"])));
        assert_eq!(turn_steps(0, Some("ccw"), 90), Some((270, vec!["ccw"])));
        // The arrows: the way the monitor was turned, whatever it was before.
        assert_eq!(turn_steps(0, Some("right"), 90), Some((90, vec!["cw"])));
        assert_eq!(turn_steps(0, Some("left"), 90), Some((270, vec!["ccw"])));
        assert_eq!(turn_steps(90, Some("left"), 90), Some((270, vec!["cw", "cw"])));
        assert_eq!(turn_steps(270, Some("up"), 90), Some((0, vec!["cw"])));
        assert_eq!(turn_steps(0, Some("down"), 90), Some((180, vec!["cw", "cw"])));
        assert_eq!(turn_steps(90, Some("right"), 90), Some((90, vec![])));
        assert_eq!(turn_steps(0, Some("sideways"), 90), None);
    }

    #[test]
    fn a_turn_swaps_the_sides_about_the_middle_and_back() {
        let tv = Box2 { x: 2000.0, y: 0.0, w: 3840.0, h: 2160.0 };
        let (b, rot) = turned(tv, 0, 90);
        assert_eq!(rot, 90);
        assert_eq!((b.w, b.h), (2160.0, 3840.0));
        assert_eq!((b.x + b.w / 2.0, b.y + b.h / 2.0), (tv.x + tv.w / 2.0, tv.y + tv.h / 2.0));
        let (back, rot) = turned(b, rot, -90);
        assert_eq!((back, rot), (tv, 0));
        assert_eq!(turned(tv, 0, -90).1, 270);
    }

    fn page(sel: &str, mode: (u32, u32), scale: f64, mm: (f64, f64), lpos: (f64, f64)) -> PageScreen {
        PageScreen {
            sel: sel.to_owned(),
            title: sel.to_owned(),
            short: sel.to_owned(),
            builtin: sel == "laptop",
            mode,
            scale,
            rot: 0,
            lpos,
            at: (0.0, 0.0),
            mm,
            sizes: Vec::new(),
            stops: Vec::new(),
            hz: 60.0,
            rates: Vec::new(),
            dynamic: false,
            focused: false,
            mirror: false,
            hdr: None,
        }
    }

    #[test]
    fn the_drawing_is_in_real_sizes_and_goes_to_the_screens_in_pixels() {
        // Max's two (2026-10-21): the laptop 3200×2000 at 160 % (2000×1250
        // logical), 340×220 mm; the TV 3840×2160 at 200 % (1920×1080),
        // 1150×650 mm, at its right.
        let mut s = vec![
            page("laptop", (3200, 2000), 1.6, (340.0, 220.0), (0.0, 0.0)),
            page("tv", (3840, 2160), 2.0, (1150.0, 650.0), (2000.0, 0.0)),
        ];
        mm_from_logical(&mut s, 0);
        assert_eq!((s[0].at, s[1].at), ((0.0, 0.0), (340.0, 0.0)), "drawn at their real sizes, side by side");
        assert!(s[1].drawn().w / s[0].drawn().w > 3.3, "the TV three times and more the laptop");
        assert_eq!(logical_from_mm(&s, 0, false), vec![(0.0, 0.0), (2000.0, 0.0)], "and back");
        // On the laptop's left, tops lined up: so on the screens; below
        // zero, the laptop keeps 0,0.
        s[1].at = (-1150.0, 0.0);
        assert_eq!(logical_from_mm(&s, 0, false), vec![(0.0, 0.0), (-1920.0, 0.0)]);
        // Bottoms lined up: so.
        s[1].at = (340.0, 220.0 - 650.0);
        assert_eq!(logical_from_mm(&s, 0, false)[1], (2000.0, 1250.0 - 1080.0));
        // Under it, its left ends lined up.
        s[1].at = (0.0, 220.0);
        assert_eq!(logical_from_mm(&s, 0, false)[1], (0.0, 1250.0));
        // MAX'S, ON TOP (2026-10-21: "I put the TV on top of the built-in
        // and now I can't cross"): the TV centred over the laptop in the
        // drawing — it is centred over it on the screens, their sides
        // shared, not slid off at the laptop's pixels per mm.
        s[0].at = (419.0, 0.0);
        s[1].at = (14.0, -650.0);
        s[1].mode = (4096, 2160);
        let at = logical_from_mm(&s, 0, false);
        let tv = (at[1].0, at[1].0 + 2048.0);
        assert_eq!(at[1], (-24.0, -1080.0), "centred, its bottom on the laptop's top");
        assert!(tv.0 < 2000.0 && tv.1 > 0.0, "a side to cross");
        // A raise that lines nothing up: the middle of what they share is
        // the same point on both.
        s[0].at = (0.0, 0.0);
        s[1].mode = (3840, 2160);
        s[1].at = (340.0, -215.0);
        let y = logical_from_mm(&s, 0, false)[1].1;
        let middle_on_laptop = 110.0 * 1250.0 / 220.0;
        assert!((y + (110.0 + 215.0) * 1080.0 / 650.0 - middle_on_laptop).abs() < 1.0, "{y}");
    }

    #[test]
    fn screens_drawn_together_stay_together_on_the_screens() {
        // A screen that tells no size (96 dpi from its logical size) made
        // 150 %: 1280×720, 338.67×190.5 mm, its place saved rounded half a
        // millimetre off the laptop's top. It came 2 px above it on the
        // screens — the pointer could not cross.
        let mut s = vec![
            page("laptop", (1440, 900), 1.0, (381.0, 238.125), (0.0, 0.0)),
            page("ext", (1920, 1080), 1.5, (338.67, 190.5), (-756.0, -722.0)),
        ];
        s[1].at = (-200.0, -191.0);
        assert_eq!(logical_from_mm(&s, 0, false)[1].1, -720.0, "its bottom on the laptop's top");
        // Drawn apart where they must be together: put against the laptop.
        s[1].at = (-200.0, -260.0);
        let at = logical_from_mm(&s, 0, false)[1];
        assert!(at.1 == -720.0 || at.0 == 1440.0 || at.0 == -1280.0 || at.1 == 900.0, "{at:?}");
        // …but ISOLATED, apart they stay.
        s[1].at = (-200.0, -260.0);
        let at = logical_from_mm(&s, 0, true)[1];
        assert!(at.1 + 720.0 < -100.0, "{at:?}");
        // A drop settles exactly against the side, not rounded off it.
        let laptop = Box2 { x: 0.0, y: 0.0, w: 381.0, h: 238.125 };
        let (_, y) = settle(Box2 { x: -200.0, y: -230.0, w: 338.67, h: 190.5 }, &[laptop], false);
        assert_eq!(y, -190.5);
    }

    #[test]
    fn places_stay_in_one_frame_whatever_screens_are_drawn() {
        // Kept at home: the laptop at 419,0, the TV centred over it.
        let mut c = MonitorsChoice::default();
        c.places.insert("laptop".into(), Placed { x: 419.0, y: 0.0, rot: 0 });
        c.places.insert("tv".into(), Placed { x: 14.0, y: -650.0, rot: 0 });
        // In the office, the laptop and a monitor at its right, drawn from
        // the compositor (the laptop at 0,0 there).
        let mut s = vec![
            page("laptop", (3200, 2000), 1.6, (340.0, 220.0), (0.0, 0.0)),
            page("office", (1920, 1080), 1.0, (530.0, 300.0), (2000.0, 0.0)),
        ];
        s[0].at = (0.0, 0.0);
        s[1].at = (340.0, 0.0);
        keep_places(&mut c, &s, 0);
        let at = |c: &MonitorsChoice, k: &str| (c.places[k].x, c.places[k].y);
        assert_eq!(at(&c, "laptop"), (419.0, 0.0), "the laptop keeps its place");
        assert_eq!(at(&c, "office"), (759.0, 0.0), "the monitor put from it");
        assert_eq!(at(&c, "tv"), (14.0, -650.0), "the TV, not here, still over the laptop");
        // The lid shut at home: the TV alone is drawn, the main one; it
        // keeps its place too.
        let mut tv = vec![page("tv", (4096, 2160), 2.0, (1150.0, 650.0), (-24.0, -1080.0))];
        tv[0].at = (0.0, 0.0);
        keep_places(&mut c, &tv, 0);
        assert_eq!(at(&c, "tv"), (14.0, -650.0));
        assert_eq!(at(&c, "laptop"), (419.0, 0.0));
    }

    /// F11.4: three in a row, the middle one unplugged (the outer two are
    /// pushed together and kept so), then plugged back: the row is as it
    /// was arranged, not the pushed-together places with one squeezed in.
    #[test]
    fn a_set_of_screens_comes_back_as_it_was_arranged() {
        let laptop = || page("laptop", (1920, 1080), 1.0, (340.0, 190.0), (0.0, 0.0));
        let monitor = || page("monitor", (1920, 1080), 1.0, (530.0, 300.0), (1920.0, 0.0));
        let tv = || page("tv", (1920, 1080), 1.0, (1150.0, 650.0), (3840.0, 0.0));
        let mut c = MonitorsChoice::default();
        // The three as arranged: laptop, monitor, TV, left to right.
        let mut three = vec![laptop(), monitor(), tv()];
        three[0].at = (0.0, 0.0);
        three[1].at = (340.0, 0.0);
        three[2].at = (870.0, 0.0);
        keep_places(&mut c, &three, 0);
        let at = |c: &MonitorsChoice, k: &str| (c.places[k].x, c.places[k].y);
        assert_eq!(at(&c, "tv"), (870.0, 0.0));
        // The monitor away: the TV rests against the laptop, and is then
        // moved to its LEFT by hand.
        let mut two = vec![laptop(), tv()];
        two[0].at = (0.0, 0.0);
        two[1].at = (-1150.0, 0.0);
        keep_places(&mut c, &two, 0);
        assert_eq!(at(&c, "tv"), (-1150.0, 0.0), "the pair's own arrangement");
        assert_eq!(c.layouts.len(), 2);
        // The monitor back: the three stand as the three were arranged.
        assert!(recall_layout(&mut c, &["monitor", "laptop", "tv"], Some("laptop")));
        assert_eq!(at(&c, "laptop"), (0.0, 0.0));
        assert_eq!(at(&c, "monitor"), (340.0, 0.0));
        assert_eq!(at(&c, "tv"), (870.0, 0.0));
        // Asked again: nothing to change.
        assert!(!recall_layout(&mut c, &["laptop", "monitor", "tv"], Some("laptop")));
        // And the pair again: the TV on the left, as the pair was left.
        assert!(recall_layout(&mut c, &["tv", "laptop"], Some("laptop")));
        assert_eq!(at(&c, "tv"), (-1150.0, 0.0));
        // A set never arranged, or one screen alone: places are left alone.
        let before = c.places.clone();
        assert!(!recall_layout(&mut c, &["laptop", "projector"], Some("laptop")));
        assert!(!recall_layout(&mut c, &["tv"], Some("tv")));
        assert_eq!(c.places, before);
    }

    /// A remembered arrangement comes back in the frame the drawing is in
    /// now: the main screen stays put, the others stand from it as they did.
    #[test]
    fn an_arrangement_comes_back_about_the_main_screen() {
        let mut c = MonitorsChoice::default();
        let mut layout = BTreeMap::new();
        layout.insert("laptop".to_owned(), Placed { x: 0.0, y: 0.0, rot: 0 });
        layout.insert("tv".to_owned(), Placed { x: 340.0, y: -100.0, rot: 90 });
        c.layouts.insert(set_key(["tv", "laptop"]), layout);
        // The drawing has since been moved as a whole (another desk's frame).
        c.places.insert("laptop".into(), Placed { x: 419.0, y: 10.0, rot: 0 });
        c.places.insert("tv".into(), Placed { x: 0.0, y: 0.0, rot: 0 });
        assert!(recall_layout(&mut c, &["laptop", "tv"], Some("laptop")));
        assert_eq!(c.places["laptop"], Placed { x: 419.0, y: 10.0, rot: 0 });
        assert_eq!(c.places["tv"], Placed { x: 759.0, y: -90.0, rot: 90 }, "from the laptop as before, its turn too");
    }

    #[test]
    fn only_so_many_sets_are_remembered_and_never_the_one_in_use_is_dropped() {
        let mut c = MonitorsChoice::default();
        for i in 0..(LAYOUTS_KEPT + 5) {
            let other = format!("screen{i:02}");
            let mut s = vec![page("laptop", (1920, 1080), 1.0, (340.0, 190.0), (0.0, 0.0)), page(&other, (1920, 1080), 1.0, (530.0, 300.0), (1920.0, 0.0))];
            s[1].at = (340.0, 0.0);
            keep_places(&mut c, &s, 0);
            assert!(c.layouts.contains_key(&set_key(["laptop", other.as_str()])));
        }
        assert_eq!(c.layouts.len(), LAYOUTS_KEPT);
    }

    #[test]
    fn the_screens_drawn_from_the_compositor_line_up_as_they_are() {
        // The TV centred above the laptop on the screens: centred above it
        // in the drawing too.
        let mut s = vec![
            page("laptop", (3200, 2000), 1.6, (340.0, 220.0), (0.0, 0.0)),
            page("tv", (4096, 2160), 2.0, (1150.0, 650.0), (-24.0, -1080.0)),
        ];
        mm_from_logical(&mut s, 0);
        assert_eq!(s[1].at, (-405.0, -650.0));
        assert_eq!(logical_from_mm(&s, 0, false)[1], (-24.0, -1080.0), "and back");
    }

    #[test]
    fn a_screen_that_does_not_say_its_size_or_says_its_aspect_is_drawn_at_96_dpi() {
        let mut m = crate::display::Monitor {
            name: "HDMI-A-1".to_owned(),
            desc: String::new(),
            model: String::new(),
            mode: crate::display::Mode { w: 1920, h: 1080, hz: 60.0 },
            scale: 1.0,
            modes: Vec::new(),
            focused: false,
            pos: (0.0, 0.0),
            transform: 0,
            mm: (530, 300),
            twin: false,
            mirror: false,
            vrr_capable: None,
            hdr_capable: None,
            hdr_on: false,
        };
        assert_eq!(real_mm(&m, (1920.0, 1080.0)), (530.0, 300.0), "a 24-inch says so");
        let guess = (1920.0 * 25.4 / 96.0, 1080.0 * 25.4 / 96.0);
        m.mm = (0, 0);
        assert_eq!(real_mm(&m, (1920.0, 1080.0)), guess);
        m.mm = (16, 9);
        assert_eq!(real_mm(&m, (1920.0, 1080.0)), guess, "an aspect is not a size");
    }

    #[test]
    fn a_mirror_is_never_the_main_screen_and_rules_name_screens_as_the_compositor_does() {
        let screen = |name: &str, desc: &str, pos: (f64, f64), mirror: bool| crate::display::Monitor {
            name: name.to_owned(),
            desc: desc.to_owned(),
            model: String::new(),
            mode: crate::display::Mode { w: 1920, h: 1080, hz: 60.0 },
            scale: 1.0,
            modes: Vec::new(),
            focused: false,
            pos,
            transform: 0,
            mm: (0, 0),
            twin: false,
            mirror,
            vrr_capable: None,
            hdr_capable: None,
            hdr_on: false,
        };
        // Two monitors, no built-in: the mirror stands at the main one's corner.
        let s = [screen("DP-2", "Dell U2720Q", (0.0, 0.0), true), screen("DP-1", "LG 27UL850", (0.0, 0.0), false)];
        assert_eq!(main_index(&s), Some(1));
        assert!(names_screen("desc:LG 27UL850", &s[1]));
        assert!(names_screen("desc:LG 27UL", &s[1]), "a description's start, as Hyprland's");
        assert!(names_screen("DP-1", &s[1]));
        assert!(!names_screen("desc:Dell U2720Q", &s[1]));
        let blank = screen("HEADLESS-1", "", (0.0, 0.0), false);
        assert!(!names_screen("desc:", &blank));
        let mut c = MonitorsChoice { mirrored: Some("desc:LG 27UL850".into()), ..Default::default() };
        assert_eq!(c.mirror_of(), None, "kept, but Extend");
        c.screens = Some("mirror".into());
        assert_eq!(c.mirror_of(), Some("desc:LG 27UL850"));
    }

    #[test]
    fn a_window_sent_a_way_goes_to_the_screen_that_way_else_round_them() {
        // The laptop (1600×1000 at 0,0), the TCL above and to its right
        // (Max's: 3072×1728 at 1600,-2072).
        let two = [(0.0, 0.0, 1600.0, 1000.0), (1600.0, -2072.0, 3072.0, 1728.0)];
        for way in ["right", "up", "left", "down", "next", "prev"] {
            assert_eq!(send_target(&two, 0, way), Some(1), "{way} from the laptop");
            assert_eq!(send_target(&two, 1, way), Some(0), "{way} from the TCL");
        }
        // Three in a row: left and right are the neighbours, round at the ends.
        let row = [(0.0, 0.0, 1920.0, 1080.0), (1920.0, 0.0, 1920.0, 1080.0), (3840.0, 0.0, 1920.0, 1080.0)];
        assert_eq!(send_target(&row, 1, "left"), Some(0));
        assert_eq!(send_target(&row, 1, "right"), Some(2));
        assert_eq!(send_target(&row, 2, "right"), Some(0), "no screen to the right: round to the first");
        assert_eq!(send_target(&row, 0, "prev"), Some(2));
        assert_eq!(send_target(&row, 0, "sideways"), None);
        assert_eq!(send_target(&row[..1], 0, "right"), None, "one screen: nowhere");
    }

    #[test]
    fn a_set_of_screens_is_the_same_set_whatever_order_they_come_in() {
        assert_eq!(set_key(["desc:B", "desc:A"]), set_key(["desc:A", "desc:B"]));
        assert_ne!(set_key(["desc:A", "desc:B"]), set_key(["desc:A", "desc:B", "HDMI-A-1"]));
    }

    #[test]
    fn nothing_chosen_is_nothing_saved() {
        assert!(MonitorsChoice::default().is_default());
        let json = serde_json::to_string(&MonitorsChoice::default()).unwrap();
        let back: MonitorsChoice = serde_json::from_str(&json).unwrap();
        assert_eq!(back, MonitorsChoice::default());
    }
}

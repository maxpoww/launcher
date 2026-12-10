//! Window memory: an app reopens where you left it (Max, 2026-10-01 — "i want
//! that", macOS's way: size AND position, per app, on whatever workspace).
//!
//! On Wayland an app cannot place its own window, so the compositor has to
//! remember for it. Golem does it with the same tool as its floating mode
//! (`hypr::set_float_rule`): a named Hyprland window rule per app, carrying
//! that app's last size and spot, applied AS THE WINDOW MAPS — it opens there,
//! never somewhere else first and then jumps. A per-app rule wins over the
//! floating mode's catch-all `center` (measured 2026-10-01 — and by the
//! compositor's own order: rules apply in the order they were FIRST declared,
//! a re-declaration by name changes the rule in place, `move` and `center`
//! overwrite each other, and the catch-all is declared first, at start:
//! `reassert_floating_mode` before `reassert_place_rules`).
//!
//! - **Remembering.** An app's place is where you last PUT a window of it —
//!   the moment a pointer drag of one ends (the waveview plugin's
//!   `window-placed`; Hyprland itself has no resize event) — or where a
//!   window of it was when it closed. ANY window of the app, not only its
//!   last: a terminal is never down to zero windows, so a last-window rule
//!   never fired for it and foot opened dead centre for two weeks (Max,
//!   2026-10-14: "the terminal just does nothing"). A maximized, fullscreen,
//!   staged or minimized window leaves the place as it was.
//! - **Not on top of another.** The spot is cascaded a step down-right,
//!   macOS's way, for as long as a floating window on the showing workspace
//!   already has its top-left corner there — the app's own other windows and
//!   everybody else's alike (Max, 2026-10-14: "an open window should not
//!   open on top of another, and it happens all the time"). Off the bottom
//!   or the right, the walk wraps back to the edge. Every app's rule is
//!   recomputed whenever a window comes, goes or lands, and re-declared only
//!   when its answer changed.
//! - **Another screen.** Places are kept relative to the monitor, and every
//!   rule fits them back into the monitor's usable area (shrunk if the screen
//!   is smaller, pulled back on screen) — re-declared when monitors change.
//! - **A vertical screen.** On a vertical screen windows are vertical, on a
//!   horizontal one horizontal (Max, 2026-12-10). Two rules, the second first:
//!   (2) a window — and an app, for the next window it opens — has a size for
//!   each KIND of screen, horizontal and vertical, kept as it last stood on
//!   one: on that kind again it is given that size back; (1) the first time
//!   on a kind, it is turned (width and height switched) only if it goes
//!   AGAINST that screen — wide on a vertical one, tall on a horizontal one —
//!   and a nearly square window never. (Turning every window at every change
//!   of shape, the first try, made a wide window on the vertical screen tall
//!   on the horizontal one: "eso es inesperado y no tiene sentido".) This
//!   happens when a window's screen turns (the Monitors page, the rotate
//!   key), when a drag or the keyboard carries it to another, when a screen
//!   is plugged in or out; the window keeps its centre — the keyboard's
//!   send lands it at the same spot of the new screen — and is put wholly
//!   on the screen, title bar and border included. Never while it is in
//!   hand: a drag is judged where it is let go.
//! - Only while Golem is a floating window manager: tiling places nothing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tracing::{debug, info};

use crate::{hypr, App};

/// A window smaller than this is a dialog or a popup, not the app's window.
const MIN_W: f64 = 240.0;
const MIN_H: f64 = 160.0;
/// How much of a window must be on its own screen for where it stands to be
/// a place (a share of its area). Off its screen it was never PUT there: the
/// overview's plugin parks a window it carries at -20000,-20000, and a
/// drag-end reported meanwhile (a key Hyprland handled ended that drag behind
/// the plugin's back) was remembered as the app's place (2026-11-18).
const ON_SCREEN: f64 = 0.25;
/// Past this (logical px, either way) a remembered place is nobody's: read
/// from a file written before the guard, it is dropped.
const FAR: f64 = 10_000.0;
/// The cascade step: how far down-right a window opens from a corner that is
/// taken (logical px), and how near a corner counts as taken.
const CASCADE: f64 = 30.0;
/// How many steps the cascade walks before giving up and using the place as
/// it is: a desk with that many corners taken is past helping.
const MAX_STEPS: usize = 64;
/// How long a window taken in hand (`window_lifted`) is left unturned with no
/// word of it being put down: a drag whose end never reached us does not
/// keep it so for ever.
const IN_HAND_FOR: Duration = Duration::from_secs(60);
/// How long a window the keyboard sent to another screen (`window_memory_sent`)
/// waits to be landed there: a send whose window never showed up on the
/// other screen does not hold the next look's judgement.
const LANDING_FOR: Duration = Duration::from_secs(5);
/// What a floating window wears outside its own box, all of which must be on
/// its screen when the dock places it (Max, 2026-12-10: "the windows land on
/// the other monitor with the title bar out the screen… the windows should
/// land inside the screen"): the waveview title bar over it (25 px, the
/// plugin's `GOLEM_BAR_HEIGHT`) and the border round it all (2 px, `look.lua`'s
/// `border_size`).
const TITLE_BAR: f64 = 25.0;
const BORDER: f64 = 2.0;
/// The most rule text said to the compositor in one go (`sync_place_rules`):
/// a screen of the other shape focused re-declares every app's rule, and one
/// socket round-trip each was dozens of them on the dock's own loop.
const RULES_PER_SAY: usize = 3500;
/// How often open windows' geometry is re-read as a backstop. A pointer drag
/// is reported the moment it ends (the plugin's `window-placed`); this tick
/// only catches what has no pointer — a keyboard or scripted move.
const TRACK_EVERY: Duration = Duration::from_secs(3);

/// Classes whose rule was declared past this module (`declare_sized`): the
/// next sync re-declares them whatever it last said.
static OUT_OF_BAND: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// An app's remembered place: its window's size and its top-left corner
/// relative to the monitor's top-left, logical px.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Place {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Put on a VERTICAL screen (taller than wide): on a screen of the other
    /// shape it opens turned (`turned`). Left out of the file when false, so
    /// a place from before reads as one put on a horizontal screen — every
    /// one was.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tall: bool,
}

/// Whether a screen `w`×`h` is a vertical one: taller than it is wide.
pub(crate) fn is_tall(w: f64, h: f64) -> bool {
    h > w
}

/// `place` for a screen of the other shape: width and height switched about
/// its centre (a fit pulls it back on screen).
pub(crate) fn turned(place: Place) -> Place {
    let (cx, cy) = (place.x + place.w / 2.0, place.y + place.h / 2.0);
    Place { x: cx - place.h / 2.0, y: cy - place.w / 2.0, w: place.h, h: place.w, tall: !place.tall }
}

/// How far from square a window must be to have a shape of its own: a window
/// whose sides are closer than this is left as it is on any screen.
const SQUARE: f64 = 1.2;

/// Whether `place` goes AGAINST a screen of that kind (vertical `tall_screen`
/// or not): wide on a vertical screen, tall on a horizontal one.
fn against(place: Place, tall_screen: bool) -> bool {
    if tall_screen {
        place.w > place.h * SQUARE
    } else {
        place.h > place.w * SQUARE
    }
}

/// `place`, kept for one kind of screen, as it stands on a screen `w`×`h`
/// (Max, 2026-12-10: "en pantallas verticales, las ventanas se vuelvan más
/// verticales, y en pantallas horizontales más horizontales"): on its own
/// kind as it is; on the other, turned only when it goes against that one —
/// a wide window carried from a vertical screen to a horizontal one stays
/// wide (swapping it there made it tall: "eso es inesperado").
pub(crate) fn for_screen(place: Place, w: f64, h: f64) -> Place {
    let tall = is_tall(w, h);
    if place.tall == tall {
        place
    } else if against(place, tall) {
        turned(place)
    } else {
        Place { tall, ..place }
    }
}

/// Which of the two kinds of screen a size is kept for: 0 horizontal, 1 vertical.
fn kind(tall: bool) -> usize {
    usize::from(tall)
}

/// One open window, as last seen.
struct Seen {
    class: String,
    /// The last geometry fit to remember (`None` until it has been floating,
    /// normal-sized and on a real workspace at least once).
    place: Option<Place>,
    /// Its top-left corner now, monitor-relative, if it floats on a real
    /// workspace: a spot the next window should not open on.
    corner: Option<(f64, f64)>,
    workspace: i64,
    /// An X11 client's window: its closing teaches nothing (`remember_window_closed`).
    x11: bool,
    /// The kind of screen its size is for — vertical (`true`) or not. A
    /// window on the other kind now is fitted to it (`track_windows`).
    tall: Option<bool>,
    /// Its size on each kind of screen (`kind`: horizontal, vertical) as it
    /// last stood there: given back when it is there again — a window comes
    /// back to a kind of screen as it was left on it.
    sizes: [Option<(f64, f64)>; 2],
}

/// Window memory: the places, saved, and what is open now.
#[derive(Default)]
pub(crate) struct WindowMemory {
    /// Each app's place, one for each kind of screen (`kind`): horizontal
    /// (`window-places.json`, as ever) and vertical (`window-places-tall.json`).
    places: [HashMap<String, Place>; 2],
    seen: HashMap<String, Seen>,
    /// The rule last sent for each class, so a recompute speaks only when its
    /// answer changed.
    declared: HashMap<String, String>,
    /// Where each kind's places are kept (`places`).
    paths: Option<[PathBuf; 2]>,
    ticking: bool,
    /// The window in hand — a drag of it begun and not yet put down — and
    /// since when: it is turned for its screen only once it is let go.
    in_hand: Option<(String, std::time::Instant)>,
    /// The window the keyboard just sent to another screen, where its
    /// centre stood on the one it left (fractions of that screen), and
    /// since when: the next look lands it there, in proportion and inside.
    landing: Option<(String, (f64, f64), std::time::Instant)>,
}

/// Whether a window at `place` (relative to its screen's top-left) stands on
/// that screen enough for it to be a place: at least `ON_SCREEN` of it inside
/// the screen. With the screen's size unknown, only a place nowhere near any
/// screen is refused.
fn on_its_screen(place: Place, screen: Option<(f64, f64)>) -> bool {
    if !(place.x.is_finite() && place.y.is_finite() && place.w > 0.0 && place.h > 0.0) {
        return false;
    }
    let Some((sw, sh)) = screen else {
        return place.x.abs() < FAR && place.y.abs() < FAR;
    };
    let across = (place.x + place.w).min(sw) - place.x.max(0.0);
    let down = (place.y + place.h).min(sh) - place.y.max(0.0);
    across > 0.0 && down > 0.0 && across * down >= ON_SCREEN * place.w * place.h
}

/// Whether a remembered place can be one at all (a file from before the
/// guard may hold a parked window's).
fn sane(place: &Place) -> bool {
    on_its_screen(*place, None)
}

/// The two files' places (horizontal `wide`, vertical `tall`), each in its
/// kind's map (`kind`), and whether that changed what the files say: a place
/// off every screen is forgotten, and one put on a vertical screen that the
/// horizontal file holds (the dock of 2026-12-10's first night kept one place
/// an app, marked `tall`) goes to the vertical one unless that has its own.
fn sorted_places(wide: HashMap<String, Place>, tall: HashMap<String, Place>) -> ([HashMap<String, Place>; 2], bool) {
    let mut places: [HashMap<String, Place>; 2] = Default::default();
    let mut changed = false;
    for (is_tall_file, file) in [(true, tall), (false, wide)] {
        for (class, place) in file {
            if !sane(&place) {
                info!("window memory: {class}'s place {place:?} is off every screen — forgotten");
                changed = true;
                continue;
            }
            let k = kind(is_tall_file || place.tall);
            changed |= k != kind(is_tall_file);
            places[k].entry(class).or_insert(Place { tall: k == 1, ..place });
        }
    }
    (places, changed)
}

impl WindowMemory {
    pub(crate) fn load() -> Self {
        let paths = [
            crate::persist::data_path("window-places.json"),
            crate::persist::data_path("window-places-tall.json"),
        ];
        let read = |p: &PathBuf| -> HashMap<String, Place> { crate::persist::read_json(p).unwrap_or_default() };
        let (places, changed) = sorted_places(read(&paths[0]), read(&paths[1]));
        let me = Self {
            places,
            paths: Some(paths),
            ..Self::default()
        };
        if changed {
            me.save();
        }
        me
    }

    fn save(&self) {
        if let Some(paths) = &self.paths {
            for (path, places) in paths.iter().zip(&self.places) {
                crate::persist::write_json("window places", path, places);
            }
        }
    }

    /// What is remembered for `class` as it stands on a screen `w`×`h`: its
    /// place for that kind of screen, else the other kind's as it stands
    /// there (`for_screen`).
    pub(crate) fn place_for(&self, class: &str, w: f64, h: f64) -> Option<Place> {
        let tall = is_tall(w, h);
        self.places[kind(tall)]
            .get(class)
            .or_else(|| self.places[kind(!tall)].get(class))
            .map(|&p| for_screen(p, w, h))
    }

    /// `place` is `class`'s place on its kind of screen from now on, if that
    /// is news.
    fn adopt(&mut self, class: &str, place: Place, how: &str) {
        let places = &mut self.places[kind(place.tall)];
        if places.get(class) == Some(&place) {
            return;
        }
        if !sane(&place) {
            info!("window memory: {class} not remembered at {place:?} ({how}): off every screen");
            return;
        }
        debug!("window memory: {class} remembered at {place:?} ({how})");
        places.insert(class.to_owned(), place);
        self.save();
    }

    /// Every class with a place on either kind of screen.
    fn classes(&self) -> Vec<String> {
        let mut all: Vec<String> = self.places.iter().flat_map(|p| p.keys().cloned()).collect();
        all.sort();
        all.dedup();
        all
    }

    /// The corners taken on workspace `ws`: where a new window must not land.
    fn corners_on(&self, ws: i64) -> Vec<(f64, f64)> {
        self.seen
            .values()
            .filter(|s| s.workspace == ws)
            .filter_map(|s| s.corner)
            .collect()
    }
}

/// Make the NEXT window of `class` open floating, `w`×`h` and centred,
/// whatever was remembered for it and whether or not Golem is floating —
/// for a window whose right size is known before it opens (a phone's
/// mirror). It goes out under the class's own rule name, so there is one
/// rule for the app and the last one declared is the one that holds; what
/// the owner then does to the window is remembered as for any other. Any
/// thread.
pub(crate) fn declare_sized(class: &str, w: i64, h: i64) {
    let (name, regex) = (rule_name(class), class_regex(class));
    hypr::dispatch(&format!(
        "(function() hl.window_rule({{ name = \"{name}\", match = {{ class = \"{regex}\" }}, \
         float = true, size = {{ {w}, {h} }}, center = true, enabled = true }}) \
         return hl.dsp.no_op() end)()"
    ));
    if let Ok(mut oob) = OUT_OF_BAND.lock() {
        oob.push(class.to_owned());
    }
}

/// A rule name for an app class: Hyprland names are free text, but keep it
/// tidy and unique per class.
fn rule_name(class: &str) -> String {
    let tidy: String = class
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("golem-place-{tidy}")
}

/// An app's place as its rules: its own windows, never its menus, popups and
/// dialogs (`hypr::MATCH_OWN`: an X11 app's File menu opened at its remembered
/// place, at that size — Max, 2026-11-13, Android Studio), plus the X11 twin
/// `hypr::MATCH_OWN` explains. `place` is monitor-relative `(x, y, w, h)`;
/// `None` switches both off. The twin's name ends in `:x11`, a character
/// `rule_name` never makes, so no class's rule can be another's twin.
fn place_rules(class: &str, place: Option<(f64, f64, f64, f64)>) -> String {
    let name = rule_name(class);
    let regex = class_regex(class);
    let effect = match place {
        Some((x, y, w, h)) => format!("size = {{ {w}, {h} }}, move = \"{x} {y}\", enabled = true"),
        None => "enabled = false".to_owned(),
    };
    format!(
        "hl.window_rule({{ name = \"{name}\", match = {{ class = \"{regex}\", {} }}, {effect} }}) \
         hl.window_rule({{ name = \"{name}:x11\", match = {{ class = \"{regex}\", {} }}, {effect} }})",
        hypr::MATCH_OWN,
        hypr::MATCH_X11_MAIN,
    )
}

/// `class` as an anchored regex literal (Hyprland matches classes by regex).
fn class_regex(class: &str) -> String {
    let mut out = String::from("^");
    for c in class.chars() {
        if "\\.^$|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('$');
    // Inside a Lua string literal: escape the backslashes and quotes again.
    out.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Fit a place into a monitor's usable area — turned first for a screen of
/// the other shape (`for_screen`), shrunk to fit, then pulled fully on
/// screen — and cascade it clear of `taken`, the monitor-relative
/// top-left corners of the windows already on the workspace: a step
/// down-right for as long as the corner is within a step of a taken one,
/// wrapping to the top edge off the bottom and to the left edge off the
/// right. Returns monitor-relative `(x, y, w, h)`.
pub(crate) fn fit(place: Place, taken: &[(f64, f64)], mon: &hypr::MonitorInfo) -> (f64, f64, f64, f64) {
    let place = for_screen(place, mon.w, mon.h);
    let (l, t, r, b) = mon.reserved;
    let (ux, uy) = (l, t);
    let (uw, uh) = ((mon.w - l - r).max(1.0), (mon.h - t - b).max(1.0));
    let w = place.w.min(uw).round();
    let h = place.h.min(uh).round();
    let (max_x, max_y) = (ux + uw - w, uy + uh - h);
    let (x0, y0) = (place.x.clamp(ux, max_x).round(), place.y.clamp(uy, max_y).round());
    let free = |x: f64, y: f64| {
        !taken
            .iter()
            .any(|&(tx, ty)| (tx - x).abs() < CASCADE && (ty - y).abs() < CASCADE)
    };
    let (mut x, mut y) = (x0, y0);
    for _ in 0..MAX_STEPS {
        if free(x, y) {
            return (x, y, w, h);
        }
        x += CASCADE;
        y += CASCADE;
        if y > max_y {
            y = uy;
        }
        if x > max_x {
            x = ux;
        }
    }
    (x0, y0, w, h)
}

/// `rules` in batches of no more than `most` bytes of text each (a rule
/// longer than that alone in its own).
fn batches(rules: Vec<(String, String)>, most: usize) -> Vec<Vec<(String, String)>> {
    let mut out: Vec<Vec<(String, String)>> = Vec::new();
    let mut size = 0;
    for rule in rules {
        let len = rule.1.len() + 1;
        match out.last_mut() {
            Some(last) if size + len <= most => {
                size += len;
                last.push(rule);
            }
            _ => {
                size = len;
                out.push(vec![rule]);
            }
        }
    }
    out
}

/// The edges a window of `class` needs on its screen past its own box
/// (left, top, right, bottom): its border, and over it the title bar — on
/// every floating window while the owner keeps them (`bars`, Controls →
/// Tiles), but the browser's, whose controls are in its own toolbar (the
/// plugin's `windowIsFirefox`).
pub(crate) fn room(class: &str, bars: bool) -> (f64, f64, f64, f64) {
    let bar = if bars && !matches!(class, "firefox" | "seam") { TITLE_BAR } else { 0.0 };
    (BORDER, BORDER + bar, BORDER, BORDER)
}

/// Whether floating windows wear the title bar (the owner's choice).
fn bars_on() -> bool {
    crate::display::GolemSettings::load().title_bars.floating
}

/// `mon` with `room` (`room`) kept free at its edges besides what it reserves:
/// what `fit` keeps a window's own box inside so all of it is on the screen.
fn with_room(mon: &hypr::MonitorInfo, room: (f64, f64, f64, f64)) -> hypr::MonitorInfo {
    let (l, t, r, b) = mon.reserved;
    hypr::MonitorInfo {
        reserved: (l + room.0, t + room.1, r + room.2, b + room.3),
        ..mon.clone()
    }
}

/// The screen window `c` is on, as `fit` takes it: `w`×`h`, the reserved
/// edges Hyprland told for it, and the `room` its bar and border need.
fn screen_of(c: &hypr::ClientGeometry, w: f64, h: f64, room: (f64, f64, f64, f64)) -> hypr::MonitorInfo {
    let mon = hypr::MonitorInfo {
        x: c.screen.0,
        y: c.screen.1,
        w,
        h,
        reserved: c.screen_reserved,
        active_ws: c.workspace,
        scale: 1.0,
        name: String::new(),
    };
    with_room(&mon, room)
}

/// The Lua that puts window `addr` at `to` on `mon` (monitor-relative
/// `(x, y, w, h)`, fit by `fit` to `mon`, its room included): resized, then
/// put so the size it really took — a window may refuse one (Seam's YouTube
/// wants 856 px across) — sits about the same centre, kept inside `mon`'s
/// usable area; one too big for it keeps its top edge (its bar) on it.
fn place_lua(addr: &str, mon: &hypr::MonitorInfo, to: (f64, f64, f64, f64)) -> String {
    let (x, y, w, h) = to;
    let (l, t, r, b) = mon.reserved;
    let (ox, oy) = (mon.x, mon.y);
    let (cx, cy) = (ox + x + w / 2.0, oy + y + h / 2.0);
    let (ux0, uy0, ux1, uy1) = (ox + l, oy + t, ox + mon.w - r, oy + mon.h - b);
    format!(
        "do \
           local a = \"address:{addr}\" \
           hl.dispatch(hl.dsp.window.resize({{ x = {w:.0}, y = {h:.0}, window = a }})) \
           local win = hl.get_window(a) \
           local gw, gh = {w:.0}, {h:.0} \
           if win and win.size then gw, gh = win.size.x, win.size.y end \
           local nx = math.max({ux0:.0}, math.min({cx:.0} - gw / 2, {ux1:.0} - gw)) \
           local ny = math.max({uy0:.0}, math.min({cy:.0} - gh / 2, {uy1:.0} - gh)) \
           hl.dispatch(hl.dsp.window.move({{ x = math.floor(nx + 0.5), y = math.floor(ny + 0.5), window = a }})) \
         end "
    )
}

impl App {
    /// Re-read every open window's geometry; note the ones fit to remember,
    /// and where every floating one stands. A window whose screen is of the
    /// other shape than the one its size is for is turned on the way
    /// (`place_lua`): its screen turned, or it was carried to another.
    pub(crate) fn track_windows(&mut self) {
        let in_hand = self
            .window_memory
            .in_hand
            .as_ref()
            .filter(|(_, since)| since.elapsed() < IN_HAND_FOR)
            .map(|(addr, _)| addr.clone());
        let landing = self
            .window_memory
            .landing
            .take()
            .filter(|(_, _, since)| since.elapsed() < LANDING_FOR)
            .map(|(addr, at, _)| (addr, at));
        // The owner's bars, asked once a look and only when a window is put.
        let mut bars: Option<bool> = None;
        let mut room_of = |class: &str| room(class, *bars.get_or_insert_with(bars_on));
        let mut open = HashMap::new();
        let mut turns = String::new();
        for c in hypr::client_geometries() {
            let on_desk = c.floating && !c.special;
            // A window parked on the side (`side.rs`) is small and at the edge:
            // not a place to remember. Left out here, what is kept for it is
            // where it was before it was parked — or, out again and closed
            // before the next look, still that, never the column's spot (a
            // window let out and closed at once was remembered parked).
            // (On its OWN screen: a window on the second one is kept
            // where it is there, not against the focused one.)
            let parked = self.side.in_column(&c.address);
            let screen_tall = c.screen_size.map(|(w, h)| is_tall(w, h));
            let stands = Place {
                x: c.x - c.screen.0,
                y: c.y - c.screen.1,
                w: c.w,
                h: c.h,
                tall: screen_tall.unwrap_or(false),
            };
            let mut here = stands;
            // A window the keyboard sent here from another screen
            // (`window_memory_sent`) lands where it stood on that one, in
            // proportion: Hyprland keeps its distance from the corner, and
            // from low on a tall screen that is under a short one's bottom.
            let landed = landing
                .as_ref()
                .filter(|(addr, _)| *addr == c.address && on_desk && !c.fullscreen && !c.staged && !parked)
                .zip(c.screen_size)
                .map(|((_, (fx, fy)), (sw, sh))| (fx * sw - c.w / 2.0, fy * sh - c.h / 2.0));
            if let Some((x, y)) = landed {
                here.x = x;
                here.y = y;
            }
            // …and only where it is mostly ON that screen: a window the
            // overview carries is parked far off it (`on_its_screen`); what
            // is kept for it is where it stood before. (A window landing is
            // put on it below.)
            let fit_to_keep = on_desk
                && !c.fullscreen
                && !c.staged
                && c.w >= MIN_W
                && c.h >= MIN_H
                && !parked
                && (landed.is_some() || on_its_screen(here, c.screen_size));
            let prev = self.window_memory.seen.remove(&c.address);
            let was_tall = prev.as_ref().and_then(|p| p.tall);
            let mut sizes = prev.as_ref().map_or([None, None], |p| p.sizes);
            // The kind of screen its size is for. A tile's size is the
            // layout's, for the screen it is on; a window that cannot be
            // fitted now (in hand, maximized, staged, parked, minimized,
            // carried by the overview) keeps the one it had, to be judged
            // when it can be; one seen for the first time was made for where
            // it opened.
            let turnable = fit_to_keep && in_hand.as_deref() != Some(c.address.as_str());
            let tiled = !c.floating && !c.special;
            let mut put = false;
            let tall = match (screen_tall, was_tall) {
                (Some(now), Some(was)) if turnable && now != was => {
                    if let Some((sw, sh)) = c.screen_size {
                        // On the other kind of screen now (its screen turned,
                        // or it was carried to another): the size it had the
                        // last time it stood on this kind, about its centre;
                        // the first time, turned only if it goes against
                        // this one (`for_screen`).
                        let mon = screen_of(&c, sw, sh, room_of(&c.class));
                        let (cx, cy) = (here.x + here.w / 2.0, here.y + here.h / 2.0);
                        let (target, how) = match sizes[kind(now)] {
                            Some((w, h)) => (Place { x: cx - w / 2.0, y: cy - h / 2.0, w, h, tall: now }, "its size here back"),
                            None => {
                                let p = for_screen(Place { tall: was, ..here }, sw, sh);
                                (p, if p.w != here.w { "turned" } else { "left as it is" })
                            }
                        };
                        let to = fit(target, &[], &mon);
                        info!(
                            "window memory: {} ({}) on a {} screen, {how}: {}x{} -> {}x{}",
                            c.address,
                            c.class,
                            if now { "vertical" } else { "horizontal" },
                            c.w,
                            c.h,
                            to.2,
                            to.3
                        );
                        // (Already so — a window put down whole, of its size
                        // here — it is left where it was put.)
                        if landed.is_some() || to != (stands.x, stands.y, stands.w, stands.h) {
                            turns.push_str(&place_lua(&c.address, &mon, to));
                        }
                        here = Place { x: to.0, y: to.1, w: to.2, h: to.3, tall: now };
                        put = true;
                    }
                    Some(now)
                }
                (now, was) if turnable || tiled => now.or(was),
                (now, was) => was.or(now),
            };
            // Landed and not turned (a screen of the same shape, a window
            // too small to turn): put whole on its new screen, bar and all.
            if let (Some(_), false, Some((sw, sh))) = (landed, put, c.screen_size) {
                let mon = screen_of(&c, sw, sh, room_of(&c.class));
                let to = fit(here, &[], &mon);
                info!(
                    "window memory: {} ({}) landed on its new screen at {},{} {}x{}",
                    c.address, c.class, to.0, to.1, to.2, to.3
                );
                turns.push_str(&place_lua(&c.address, &mon, to));
                here = Place { x: to.0, y: to.1, w: to.2, h: to.3, ..here };
            }
            // What it is on this kind of screen, kept for the next time it is
            // on one (only while it can be judged: not in hand, not parked…).
            if let (true, Some(now)) = (turnable, screen_tall) {
                sizes[kind(now)] = Some((here.w, here.h));
            }
            let place = if fit_to_keep { Some(here) } else { prev.and_then(|p| p.place) };
            open.insert(
                c.address,
                Seen {
                    class: c.class,
                    place,
                    corner: on_desk.then_some((here.x, here.y)),
                    workspace: c.workspace,
                    x11: c.xwayland,
                    tall,
                    sizes,
                },
            );
        }
        self.window_memory.seen = open;
        if !turns.is_empty() {
            hypr::dispatch(&format!("(function() {turns}return hl.dsp.no_op() end)()"));
        }
    }

    /// A drag of window `addr` began: it is in hand, and is not turned for
    /// a screen it passes over — only for the one it is put down on.
    pub(crate) fn window_memory_lifted(&mut self, addr: &str) {
        self.window_memory.in_hand = Some((addr.to_owned(), std::time::Instant::now()));
    }

    /// The keyboard sent window `addr` to another screen (`monitors_send`),
    /// its centre `at` that fraction across and down the one it left: it
    /// lands at the same spot of its new screen, turned for it if that is of
    /// the other shape, and wholly on it, title bar and all — at once.
    pub(crate) fn window_memory_sent(&mut self, addr: &str, at: (f64, f64)) {
        if !self.settings.floating {
            return;
        }
        let at = (at.0.clamp(0.0, 1.0), at.1.clamp(0.0, 1.0));
        self.window_memory.landing = Some((addr.to_owned(), at, std::time::Instant::now()));
        self.windows_follow_screens();
    }

    /// The screens may have changed under the windows — one turned, one
    /// plugged in or out, a window or a desk carried to another, the focus
    /// gone to another: the floating mode's size and every app's place are
    /// said again for the screen the next window opens on, and every open
    /// window whose screen is of another shape now is turned for it.
    pub(crate) fn windows_follow_screens(&mut self) {
        if !self.settings.floating {
            return;
        }
        hypr::float_rule_follow_focus();
        self.track_windows();
        self.sync_place_rules();
    }

    /// Keep the geometry fresh while Golem floats (a slow tick: moves without
    /// a pointer have no event of their own), and the rules with it.
    pub(crate) fn start_window_tracking(&mut self) {
        if self.window_memory.ticking {
            return;
        }
        self.window_memory.ticking = true;
        let timer = calloop::timer::Timer::from_duration(TRACK_EVERY);
        let _ = self.loop_handle.insert_source(timer, |_, _, app: &mut App| {
            if app.settings.floating {
                app.track_windows();
                app.sync_place_rules();
            }
            calloop::timer::TimeoutAction::ToDuration(TRACK_EVERY)
        });
    }

    /// A window mapped: note it, and step every rule whose spot it took.
    pub(crate) fn remember_window_opened(&mut self, _addr: &str) {
        if !self.settings.floating {
            return;
        }
        self.track_windows();
        self.sync_place_rules();
    }

    /// A pointer drag of a window just ended: where it landed is its app's
    /// place now, and every rule is re-judged against where it stands.
    pub(crate) fn remember_window_placed(&mut self, addr: &str) {
        // Put down: turned for the screen it is on from now (`track_windows`).
        if self.window_memory.in_hand.as_ref().is_some_and(|(a, _)| a == addr) {
            self.window_memory.in_hand = None;
        }
        if !self.settings.floating {
            return;
        }
        self.track_windows();
        // A parked window (`side.rs`) put down is small and at the edge:
        // that is the column's place, not the app's.
        let landed = self
            .window_memory
            .seen
            .get(addr)
            .filter(|_| !self.side.has(addr))
            .and_then(|s| s.place.map(|p| (s.class.clone(), p)));
        if let Some((class, place)) = landed {
            self.window_memory.adopt(&class, place, "placed");
        }
        self.sync_place_rules();
    }

    /// A window closed: where it was is its app's place now, and the corner
    /// it took is free again.
    pub(crate) fn remember_window_closed(&mut self, addr: &str) {
        if self.window_memory.in_hand.as_ref().is_some_and(|(a, _)| a == addr) {
            self.window_memory.in_hand = None;
        }
        let Some(gone) = self.window_memory.seen.remove(addr) else {
            return;
        };
        if !self.settings.floating {
            return;
        }
        // A window hanging on the side (`side.rs`) closed small and parked:
        // what is remembered is its size and place from before it was thrown
        // (Max, 2026-10-14: "it remembers the last size, not this one").
        //
        // An X11 app's window teaches its place only when it is PUT
        // (`remember_window_placed`), never by closing: its menus, popups and
        // dialogs are windows too, and Hyprland's list does not say which is
        // which. Studio's place had become a popup's, 530 × 568, and every
        // window of it was sent there (Max, 2026-11-13). A menu cannot be
        // dragged.
        let place = match self.side.home_of(addr) {
            Some(home) => Some(home),
            None if gone.x11 => None,
            None => gone.place,
        };
        if let Some(place) = place {
            self.window_memory.adopt(&gone.class, place, "closed");
        }
        self.sync_place_rules();
    }

    /// One app's rule as it should read now: its place, cascaded clear of
    /// `taken`, fit to the monitor. No place, no monitor, or tiling: the rule
    /// is switched off.
    fn place_rule_lua(&self, class: &str, mon: Option<&hypr::MonitorInfo>, taken: &[(f64, f64)], bars: bool) -> String {
        // (Fit with the room its bar and border need: a place kept at the
        // very top had the bar opening off the screen.)
        let place = match (mon, self.settings.floating) {
            (Some(mon), true) => self
                .window_memory
                .place_for(class, mon.w, mon.h)
                .map(|place| fit(place, taken, &with_room(mon, room(class, bars)))),
            _ => None,
        };
        place_rules(class, place)
    }

    /// Every app's rule, recomputed against the windows open now, and sent to
    /// the compositor where its answer changed.
    fn sync_place_rules(&mut self) {
        if let Ok(mut oob) = OUT_OF_BAND.lock() {
            for class in oob.drain(..) {
                self.window_memory.declared.remove(&class);
            }
        }
        let mon = hypr::focused_monitor().ok();
        let taken = mon
            .as_ref()
            .map(|m| self.window_memory.corners_on(m.active_ws))
            .unwrap_or_default();
        let classes = self.window_memory.classes();
        let bars = bars_on();
        let mut news: Vec<(String, String)> = Vec::new();
        for class in classes {
            let lua = self.place_rule_lua(&class, mon.as_ref(), &taken, bars);
            if self.window_memory.declared.get(&class) != Some(&lua) {
                news.push((class, lua));
            }
        }
        let changed = news.len();
        // Said a few at a time (`RULES_PER_SAY`): a screen of the other shape
        // focused changes nearly every rule. Remembered as sent only when the
        // compositor said ok — a rule lost on the socket is said again at the
        // next sync, not assumed; and a batch refused is said again one by
        // one, so one app's rule cannot keep the others from being said.
        for batch in batches(news, RULES_PER_SAY) {
            let all: String = batch.iter().map(|(_, lua)| format!("{lua} ")).collect();
            if hypr::dispatch_checked(&format!("(function() {all}return hl.dsp.no_op() end)()")) {
                self.window_memory.declared.extend(batch);
                continue;
            }
            for (class, lua) in batch {
                if hypr::dispatch_checked(&format!("(function() {lua} return hl.dsp.no_op() end)()")) {
                    self.window_memory.declared.insert(class, lua);
                }
            }
        }
        if changed > 0 {
            debug!("window memory: {changed} rule(s) re-declared");
        }
    }

    /// Put every app's rule back, whatever was said before: at start, and
    /// whenever the compositor forgot them or the monitor changed
    /// (`reassert_floating_mode`).
    pub(crate) fn reassert_place_rules(&mut self) {
        crate::perf::mark("window memory");
        self.window_memory.declared.clear();
        self.track_windows();
        self.sync_place_rules();
        let n = self.window_memory.classes().len();
        if n > 0 {
            info!("window memory: {n} app place(s) asserted");
        }
        self.start_window_tracking();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon() -> hypr::MonitorInfo {
        hypr::MonitorInfo {
            x: 0.0,
            y: 0.0,
            w: 2000.0,
            h: 1250.0,
            reserved: (0.0, 28.0, 0.0, 0.0),
            active_ws: 1,
            scale: 1.6,
            name: "eDP-1".into(),
        }
    }

    #[test]
    fn a_place_fits_the_screen() {
        let p = Place { x: 300.0, y: 200.0, w: 900.0, h: 600.0, tall: false };
        assert_eq!(fit(p, &[], &mon()), (300.0, 200.0, 900.0, 600.0), "as left");
        // A bigger screen's place on a smaller one: shrunk, then on screen.
        let big = Place { x: 2400.0, y: 900.0, w: 2600.0, h: 1500.0, tall: false };
        let (x, y, w, h) = fit(big, &[], &mon());
        assert_eq!((w, h), (2000.0, 1222.0), "no bigger than the usable area");
        assert_eq!((x, y), (0.0, 28.0), "and pulled fully on screen, under the bar");
    }

    #[test]
    fn a_taken_corner_steps_the_place_down_right() {
        let p = Place { x: 300.0, y: 200.0, w: 900.0, h: 600.0, tall: false };
        let taken = [(300.0, 200.0), (330.0, 230.0), (1000.0, 1000.0)];
        assert_eq!(fit(p, &taken, &mon()), (360.0, 260.0, 900.0, 600.0), "two steps past two windows");
        // Nearly there counts as there.
        assert_eq!(fit(p, &[(310.0, 190.0)], &mon()), (330.0, 230.0, 900.0, 600.0));
        // Off the bottom the walk wraps to the top edge, under the bar.
        let low = Place { x: 300.0, y: 640.0, w: 900.0, h: 600.0, tall: false };
        assert_eq!(fit(low, &[(300.0, 640.0)], &mon()), (330.0, 28.0, 900.0, 600.0));
        // A window that fills the width can only walk down.
        let wide = Place { x: 0.0, y: 28.0, w: 2000.0, h: 600.0, tall: false };
        assert_eq!(fit(wide, &[(0.0, 28.0)], &mon()), (0.0, 58.0, 2000.0, 600.0));
    }

    #[test]
    fn a_window_off_its_screen_is_no_place() {
        let screen = Some((2000.0, 1250.0));
        let at = |x: f64, y: f64| Place { x, y, w: 800.0, h: 500.0, tall: false };
        // where windows are put
        assert!(on_its_screen(at(300.0, 200.0), screen));
        assert!(on_its_screen(at(1700.0, 900.0), screen)); // a corner hanging off: ~ a quarter in
        // the overview's park, and windows nearly gone off an edge
        assert!(!on_its_screen(at(-20000.0, -20000.0), screen));
        assert!(!on_its_screen(at(1900.0, 200.0), screen));
        assert!(!on_its_screen(at(-750.0, 200.0), screen));
        assert!(!on_its_screen(at(300.0, 1240.0), screen));
        // nonsense
        assert!(!on_its_screen(Place { x: f64::NAN, y: 0.0, w: 800.0, h: 500.0, tall: false }, screen));
        assert!(!on_its_screen(Place { x: 0.0, y: 0.0, w: 0.0, h: 500.0, tall: false }, screen));
        // its screen unknown: only the far-off is refused
        assert!(on_its_screen(at(1900.0, 200.0), None));
        assert!(!on_its_screen(at(-20000.0, -20000.0), None));
    }

    #[test]
    fn a_parked_place_is_never_adopted() {
        let mut memory = WindowMemory::default();
        memory.adopt("foot", Place { x: -20000.0, y: -20000.0, w: 800.0, h: 500.0, tall: false }, "placed");
        assert_eq!(memory.place_for("foot", 1920.0, 1200.0), None);
        let good = Place { x: 300.0, y: 200.0, w: 800.0, h: 500.0, tall: false };
        memory.adopt("foot", good, "placed");
        memory.adopt("foot", Place { x: -20000.0, y: -20000.0, w: 800.0, h: 500.0, tall: false }, "placed");
        assert_eq!(memory.place_for("foot", 1920.0, 1200.0), Some(good));
    }

    #[test]
    fn class_regexes_are_literal() {
        assert_eq!(class_regex("webapp-youtube"), "^webapp-youtube$");
        assert_eq!(class_regex("org.gnome.Nautilus"), "^org\\\\.gnome\\\\.Nautilus$");
        assert_eq!(rule_name("org.gnome.Nautilus"), "golem-place-org-gnome-Nautilus");
    }

    #[test]
    fn an_x11_apps_menus_and_dialogs_are_never_placed() {
        let on = place_rules("jetbrains-studio", Some((658.0, 28.0, 530.0, 568.0)));
        // The app's own windows, X11 or Wayland, never its popups or dialogs…
        assert!(on.contains(
            "name = \"golem-place-jetbrains-studio\", match = { class = \"^jetbrains-studio$\", float = false }, \
             size = { 530, 568 }, move = \"658 28\", enabled = true"
        ));
        // …and the X11 twin (`hypr::MATCH_OWN` says why it stays).
        assert!(on.contains(
            "name = \"golem-place-jetbrains-studio:x11\", match = { class = \"^jetbrains-studio$\", \
             xwayland = true, float = false }, size = { 530, 568 }, move = \"658 28\", enabled = true"
        ));
        assert_eq!(on.matches("hl.window_rule(").count(), 2);
        // Off: both off.
        let off = place_rules("jetbrains-studio", None);
        assert_eq!(off.matches("enabled = false").count(), 2);
        assert!(!off.contains("move"));
    }

    fn vertical() -> hypr::MonitorInfo {
        hypr::MonitorInfo { w: 1250.0, h: 2000.0, ..mon() }
    }

    #[test]
    fn a_place_turns_on_a_screen_of_the_other_shape() {
        let wide = Place { x: 300.0, y: 200.0, w: 900.0, h: 600.0, tall: false };
        // On a vertical screen: width and height switched about its centre.
        assert_eq!(fit(wide, &[], &vertical()), (450.0, 50.0, 600.0, 900.0));
        // On a horizontal one, as it was.
        assert_eq!(fit(wide, &[], &mon()), (300.0, 200.0, 900.0, 600.0));
        // A place put on a vertical screen opens turned on a horizontal one…
        let tall = Place { x: 100.0, y: 300.0, w: 700.0, h: 1100.0, tall: true };
        assert_eq!(fit(tall, &[], &mon()), (0.0, 500.0, 1100.0, 700.0), "turned and pulled on screen");
        assert_eq!(fit(tall, &[], &vertical()), (100.0, 300.0, 700.0, 1100.0), "as it was");
        // …and turned twice is where it started.
        assert_eq!(turned(turned(wide)), wide);
        // Too long for the screen turned: shrunk to it, under the bar.
        let long = Place { x: 0.0, y: 28.0, w: 1900.0, h: 1000.0, tall: false };
        let (x, y, w, h) = fit(long, &[], &vertical());
        assert_eq!((w, h), (1000.0, 1900.0));
        assert!(x >= 0.0 && y >= 28.0 && y + h <= 2000.0, "{x} {y}");
        // A square screen is a horizontal one.
        assert!(!is_tall(1000.0, 1000.0) && is_tall(999.0, 1000.0));
    }

    #[test]
    fn a_window_is_turned_only_when_it_goes_against_its_screen() {
        // Max's case: wide on the vertical screen, carried to a horizontal
        // one — it stays wide (swapped, it came out tall).
        let wide_on_tall = Place { x: 100.0, y: 300.0, w: 1100.0, h: 500.0, tall: true };
        assert_eq!(fit(wide_on_tall, &[], &mon()), (100.0, 300.0, 1100.0, 500.0));
        // Tall on a horizontal screen, carried to a vertical one: stays tall.
        let tall_on_wide = Place { x: 100.0, y: 100.0, w: 400.0, h: 800.0, tall: false };
        assert_eq!(fit(tall_on_wide, &[], &vertical()), (100.0, 100.0, 400.0, 800.0));
        // Nearly square either way: never turned.
        for (w, h) in [(800.0, 900.0), (900.0, 800.0)] {
            let p = Place { x: 100.0, y: 100.0, w, h, tall: false };
            assert_eq!(fit(p, &[], &vertical()), (100.0, 100.0, w, h), "{w}x{h}");
            assert_eq!(fit(Place { tall: true, ..p }, &[], &mon()), (100.0, 100.0, w, h), "{w}x{h}");
        }
        // Going against it — turned (the far side of `SQUARE`).
        let p = Place { x: 100.0, y: 100.0, w: 970.0, h: 800.0, tall: false };
        assert_eq!(fit(p, &[], &vertical()).2, 800.0);
    }

    #[test]
    fn an_app_has_a_place_for_each_kind_of_screen() {
        let mut memory = WindowMemory::default();
        let wide = Place { x: 300.0, y: 200.0, w: 900.0, h: 600.0, tall: false };
        memory.adopt("foot", wide, "closed");
        // Only the horizontal one: on a vertical screen it stands turned
        // (it goes against it).
        assert_eq!(memory.place_for("foot", 1920.0, 1200.0), Some(wide));
        assert_eq!(memory.place_for("foot", 1250.0, 2000.0).map(|p| (p.w, p.h, p.tall)), Some((600.0, 900.0, true)));
        // Put on a vertical screen at a size of its own: that is its place
        // there, and the horizontal one is untouched.
        let own = Place { x: 50.0, y: 100.0, w: 700.0, h: 1400.0, tall: true };
        memory.adopt("foot", own, "closed");
        assert_eq!(memory.place_for("foot", 1250.0, 2000.0), Some(own));
        assert_eq!(memory.place_for("foot", 1920.0, 1200.0), Some(wide));
        assert_eq!(memory.classes(), vec!["foot".to_owned()]);
    }

    #[test]
    fn a_vertical_place_in_the_old_file_goes_to_its_own() {
        let p = |w: f64, h: f64, tall: bool| Place { x: 10.0, y: 20.0, w, h, tall };
        let wide = HashMap::from([
            ("foot".to_owned(), p(900.0, 600.0, false)),
            ("seam".to_owned(), p(600.0, 900.0, true)),
            ("mpv".to_owned(), p(500.0, 800.0, true)),
        ]);
        let tall = HashMap::from([("mpv".to_owned(), p(400.0, 700.0, true))]);
        let (places, changed) = sorted_places(wide, tall);
        assert!(changed, "the files are written again");
        assert_eq!(places[0].keys().collect::<Vec<_>>(), vec!["foot"]);
        assert_eq!(places[1]["seam"], p(600.0, 900.0, true), "moved to the vertical file");
        assert_eq!(places[1]["mpv"], p(400.0, 700.0, true), "the vertical file's own wins");
        let (_, unchanged) = sorted_places(HashMap::from([("foot".to_owned(), p(900.0, 600.0, false))]), HashMap::new());
        assert!(!unchanged);
    }

    #[test]
    fn places_from_before_read_as_horizontal_and_stay_written_so() {
        let old: Place = serde_json::from_str(r#"{"x":1.0,"y":2.0,"w":3.0,"h":4.0}"#).unwrap();
        assert!(!old.tall);
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"x":1.0,"y":2.0,"w":3.0,"h":4.0}"#);
        let tall = Place { tall: true, ..old };
        assert!(serde_json::to_string(&tall).unwrap().ends_with(r#""tall":true}"#));
    }

    #[test]
    fn rules_are_said_a_few_at_a_time() {
        let rule = |n: usize| (format!("app{n}"), "x".repeat(1000));
        let rules: Vec<_> = (0..7).map(rule).collect();
        let sizes: Vec<usize> = batches(rules, RULES_PER_SAY).iter().map(Vec::len).collect();
        assert_eq!(sizes, vec![3, 3, 1], "every rule said, none over the limit");
        // A rule longer than a batch goes alone.
        let big = vec![(String::from("a"), "x".repeat(5000)), rule(1)];
        assert_eq!(batches(big, RULES_PER_SAY).iter().map(Vec::len).collect::<Vec<_>>(), vec![1, 1]);
        assert!(batches(Vec::new(), RULES_PER_SAY).is_empty());
    }

    #[test]
    fn a_turn_is_resized_then_kept_inside_the_usable_area() {
        let c = hypr::ClientGeometry {
            address: "0xabc".into(),
            class: "foot".into(),
            x: 1300.0,
            y: 228.0,
            w: 900.0,
            h: 600.0,
            floating: true,
            fullscreen: false,
            special: false,
            staged: false,
            workspace: 3,
            focus_rank: 0,
            screen: (1000.0, 0.0),
            screen_size: Some((1250.0, 2000.0)),
            screen_reserved: (0.0, 28.0, 0.0, 0.0),
            xwayland: false,
        };
        let here = Place { x: 300.0, y: 228.0, w: 900.0, h: 600.0, tall: false };
        let mon = screen_of(&c, 1250.0, 2000.0, room("foot", true));
        let to = fit(here, &[], &mon);
        assert_eq!(to, (450.0, 78.0, 600.0, 900.0));
        let lua = place_lua("0xabc", &mon, to);
        assert!(lua.contains("hl.dsp.window.resize({ x = 600, y = 900, window = a })"), "{lua}");
        // The centre, global: 1000 + 450 + 300, 78 + 450; the usable area
        // less the border (2) and the bar (25): 1002..2248 × 55..1998.
        assert!(lua.contains("math.min(1750 - gw / 2, 2248 - gw)") && lua.contains("math.max(1002,"), "{lua}");
        assert!(lua.contains("math.min(528 - gh / 2, 1998 - gh)") && lua.contains("math.max(55,"), "{lua}");
    }

    #[test]
    fn a_window_is_put_with_its_title_bar_on_the_screen() {
        assert_eq!(room("foot", true), (2.0, 27.0, 2.0, 2.0), "the bar and the border over it");
        assert_eq!(room("seam", true), (2.0, 2.0, 2.0, 2.0), "the browser wears no bar");
        assert_eq!(room("firefox", true), (2.0, 2.0, 2.0, 2.0));
        assert_eq!(room("foot", false), (2.0, 2.0, 2.0, 2.0), "bars turned off");
        // Max's laptop (1600 × 1000, nothing reserved): YouTube came over
        // 1000 tall at its very top — the bar off the screen (2026-12-10).
        // Now a window as tall as the screen stops short of its edges.
        let laptop = hypr::MonitorInfo {
            x: -639.0,
            y: 259.0,
            w: 1600.0,
            h: 1000.0,
            reserved: (0.0, 0.0, 0.0, 0.0),
            active_ws: 4,
            scale: 2.0,
            name: "eDP-2".into(),
        };
        let tall_on_tall = Place { x: 400.0, y: 0.0, w: 500.0, h: 1111.0, tall: true };
        let over = fit(tall_on_tall, &[], &with_room(&laptop, room("webapp-youtube", true)));
        assert_eq!((over.2, over.3), (1111.0, 500.0), "turned: tall goes against a horizontal screen");
        let high = Place { x: 400.0, y: 0.0, w: 1000.0, h: 1111.0, tall: false };
        let (x, y, w, h) = fit(high, &[], &with_room(&laptop, room("webapp-youtube", true)));
        assert_eq!((w, h), (1000.0, 971.0), "as tall as leaves its bar room");
        assert_eq!(y, 27.0, "its bar just on the screen");
        assert!(x >= 2.0 && x + w <= 1598.0);
        // A place kept against the top opens under the bar's room, never over it.
        let top = Place { x: 100.0, y: 0.0, w: 800.0, h: 600.0, tall: false };
        assert_eq!(fit(top, &[], &with_room(&laptop, room("foot", true))).1, 27.0);
        assert_eq!(fit(top, &[], &with_room(&laptop, room("seam", true))).1, 2.0);
    }
}

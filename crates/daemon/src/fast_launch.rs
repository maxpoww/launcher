//! FAST LAUNCH (Max, 2026-10-01): Super+J → a glass card in the middle of
//! the screen, a search for APPS only, warm with what you use. It opens
//! holding your three most-used apps (the most used in front); type, and the
//! front takes your best guess, the sides showing again once three or fewer
//! match. The front app's name is written in the card, dimmed, with what you
//! typed bright. Enter launches the front app (a NEW instance), Tab/arrows
//! bring another to the front, a click on an icon launches that one; Escape
//! or a click anywhere else closes it — the opening played backward. The
//! dock surface draws it with the app icons it already holds, so it costs no
//! extra memory. (The look: Max's Fast Launch mockup, 2026-10-02.)
//!
//! Ranking, best first: a name that starts with the letters, then a word of
//! the name that does ("code" → Visual Studio Code), then the initials ("vs"
//! → Visual Studio Code), then the letters anywhere in the name (three or more); ties go to
//! the app used most, then the shorter name.

use smithay_client_toolkit::seat::keyboard::Keysym;

use crate::content::Rect;
use crate::{apps, webapps, App, KbSurface, LaunchFrom};

/// How many matches have to remain before they all show (more than that:
/// only the best guess, in the middle).
pub(crate) const REVEAL_AT: usize = 3;

/// Max's look, the Fast Launch mockup as he left it (2026-10-02), in the
/// mockup's px — then "a little smaller, tight", then tighter still, and
/// smaller twice more (the icons the same size; the word's line tighter): the card hugs its icon and word. THE CARD: a glass card mid-screen, the front app's bare
/// icon in its upper part and the word at its bottom; the card reaches out
/// left and right only while an icon sits there. (`GROW`: the dock reads
/// the mockup a fifth bigger — "a little bigger" on the first port.)
const GROW: f32 = 1.2;
const CARD_W: f32 = 78.0;
const CARD_H: f32 = 88.0;
/// The card's corner: THE STANDARD's window curve (D1, a large free surface
/// mid-screen; it was a circle of 16), the same at every zoom.
const CARD_R: f32 = crate::tokens::RADIUS_WINDOW;
/// The front icon: its size, and its distance from the card's top.
const ICON: f32 = 58.0;
const CARD_PAD: f32 = 5.0;
/// A side app's slot (its icon is inset a tenth), and how far the card
/// reaches out to hold it; each side icon is nudged in toward the middle.
const SIDE: f32 = 52.0;
const SIDE_INSET: f32 = 0.10;
const EXT: f32 = 46.0;
const NUDGE: f32 = 4.0;
/// The word: its size, its margin inside the card, its gap to the bottom.
/// (THE STANDARD's `title-large`, D3; it was 20.)
const LETTER_PX: f32 = crate::tokens::TYPE_TITLE_LARGE;
const LINE: f32 = 1.25;
const TEXT_PAD: f32 = 4.0;
const TYPE_GAP: f32 = 3.0;
/// A name wider than the card widens it, this much clear each side of it
/// (Max, 2026-10-02: "grow with the title plus a little margin").
const WORD_MARGIN: f32 = 9.0;
/// ...and a little more on its right ("a little more margin to the right").
const WORD_MARGIN_RIGHT_EXTRA: f32 = 6.0;
/// How fast the card follows the name's width (1/s): snappy — it answers the
/// keys, THE STANDARD's `tempo-quick` (D13; it was 30).
const WIDEN_RATE: f32 = crate::tokens::TEMPO_QUICK;

/// "Super snappy" (seconds). Opening: the front icon pops, the sides wait a
/// beat, then slide out from behind it while the card grows with them.
const POP: f32 = 0.09;
const INTRO_WAIT: f32 = 0.04;
const SLIDE: f32 = 0.15;
/// A side that comes or goes later, while typing.
const SLIDE_QUICK: f32 = 0.11;
/// Closing — the opening backward: the sides slide back in (SLIDE), and
/// from this far into it the front icon shrinks away and the glass fades.
const CLOSE_HOLD: f32 = SLIDE * 0.8;
const SHRINK: f32 = 0.08;
const FADE: f32 = 0.09;

/// CSS's `cubic-bezier(x1, y1, x2, y2)` at time `t` — the mockup's curves.
fn bezier((x1, y1, x2, y2): (f32, f32, f32, f32), t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let at = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s).powi(2) + 3.0 * b * s * s * (1.0 - s) + s.powi(3);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if at(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, (lo + hi) / 2.0)
}
/// Out with a touch of overshoot; back in accelerating; the pop.
const OUT: (f32, f32, f32, f32) = (0.2, 0.9, 0.3, 1.12);
const IN: (f32, f32, f32, f32) = (0.5, 0.0, 0.75, 0.15);
const POP_CURVE: (f32, f32, f32, f32) = (0.2, 0.9, 0.25, 1.3);

/// How well an app `name` matches `q` (both lowercased): 4 its name starts
/// with it, 3 a word does, 2 the initials do, 1 it is anywhere in the name;
/// 0 no match (see `ANYWHERE_FROM`).
pub(crate) fn match_tier(name: &str, q: &str) -> u8 {
    if q.is_empty() {
        return 0;
    }
    if name.starts_with(q) {
        return 4;
    }
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.iter().any(|w| w.starts_with(q)) {
        return 3;
    }
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    if initials.starts_with(q) {
        return 2;
    }
    // Anywhere in the name only from three letters on: two letters inside a
    // word are noise ("be" is not YouTube — Max, 2026-10-02).
    if q.chars().count() >= ANYWHERE_FROM && name.contains(q) {
        return 1;
    }
    0
}

/// How many letters a match in the middle of a word needs.
const ANYWHERE_FROM: usize = 3;

/// Rank `apps` — (name, times used) — for the query `q`: the indices of the
/// matches, best first (see the module doc). Nothing typed: every app, the
/// most used first.
pub(crate) fn rank(apps: &[(&str, u32)], q: &str) -> Vec<usize> {
    let q = q.trim().to_lowercase();
    let mut hits: Vec<(u8, u32, usize, usize)> = apps
        .iter()
        .enumerate()
        .filter_map(|(i, (name, used))| {
            let name = name.to_lowercase();
            let tier = if q.is_empty() { 1 } else { match_tier(&name, &q) };
            (tier > 0).then_some((tier, *used, name.len(), i))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    hits.into_iter().map(|(.., i)| i).collect()
}

/// One of the three places (0 the front, 1 left, 2 right) as it moves.
#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct Place {
    /// The app there (kept while a side slides back in).
    pub entry: Option<usize>,
    /// The icon's pop, 0 → 1 (linear time; a new app in the place pops).
    pub pop: f32,
    /// A side's way out, 0 (behind the front icon) → 1 (in its place),
    /// linear time; `outward` says which curve it is on.
    pub out: f32,
    pub outward: bool,
}

impl Place {
    /// How far out a side is shown (the curve applied; overshoots a hair).
    fn shown_out(&self) -> f32 {
        if self.outward {
            bezier(OUT, self.out)
        } else {
            1.0 - bezier(IN, 1.0 - self.out)
        }
    }

    /// Turn around, picking the time on the new curve that shows the side
    /// where it is now (no jump).
    fn turn(&mut self, outward: bool) {
        if self.outward == outward {
            return;
        }
        let now = self.shown_out();
        self.outward = outward;
        let mut best = (f32::MAX, self.out);
        for i in 0..=64 {
            let p = i as f32 / 64.0;
            self.out = p;
            let d = (self.shown_out() - now).abs();
            if d < best.0 {
                best = (d, p);
            }
        }
        self.out = best.1;
    }
}

/// The fast-launch state.
#[derive(Default)]
pub(crate) struct FastLaunch {
    pub open: bool,
    pub query: String,
    /// Which of the shown apps is in the middle (0 = the best).
    pub sel: usize,
    /// The matching apps (entry indices), best first; nothing typed: every
    /// app, the most used first.
    pub matches: Vec<usize>,
    /// The card's glass, 0..1 (fades only as it closes).
    pub card_a: f32,
    pub places: [Place; 3],
    /// Time since it opened / since it began to close.
    pub since_open: f32,
    pub since_close: f32,
    /// How much wider than at rest the card is for the name, now / wanted.
    pub wide: f32,
    pub wide_to: f32,
    /// ENTER HELD (Max, 2026-10-02): Enter launches when it is let go;
    /// a digit pressed while it is down sets how many instances (4 → four
    /// Foots). `None` = Enter is up.
    pub enter: Option<u32>,
    /// A launch of several instances in progress (see [`Batch`]).
    pub batch: Option<Batch>,
    /// AUTO-HIDE (Max, 2026-10-02): the last key, click or pointer move;
    /// `IDLE_CLOSE` without one closes the bubble. `idle_gen` tells this
    /// opening's watch from a previous one's.
    pub touched: Option<std::time::Instant>,
    pub idle_gen: u32,
    /// QUICK CONTROLS (Max, 2026-10-13, Super+H): the same card, searching
    /// the control panel's settings instead of the apps — `matches` and the
    /// places then hold places in [`crate::panel::Panel::real_settings`],
    /// each drawn as its pill, as on the control panel. Enter opens the one in
    /// front in a box of its own mid-screen (`boxed`: which, while it is up;
    /// the card is away meanwhile and the keys are the box's).
    pub controls: bool,
    pub boxed: Option<&'static str>,
    /// A press in the quick box that began on a SLIDER: the knob follows the
    /// pointer until it is let go (and the release never closes the box).
    pub slide_from: Option<(f32, f32)>,
    /// The quick controls' card and pills as last drawn (surface
    /// coordinates): what a click is tested against, and what the box
    /// grows out of.
    pub pill_card: Rect,
    pub pill_hits: Vec<(usize, Rect)>,
}

/// QUICK CONTROLS: the settings on the card are the control panel's own
/// pills (Max, 2026-10-13: "quiero las pildoras como se ven en controls") —
/// the one in front a size up and lit, the two at its sides the bar's size.
const PILL_FRONT: f32 = 1.3;
const PILL_SIDE: f32 = 0.92;
const PILL_GAP: f32 = 10.0;
const PILL_CARD_PAD: f32 = 12.0;

/// How long the bubble stays up with nothing happening (3 s; 2 s was tried and taken back).
const IDLE_CLOSE: std::time::Duration = std::time::Duration::from_secs(3);

/// SEVERAL INSTANCES (Max, 2026-10-02): they are launched ONE AFTER ANOTHER,
/// each as soon as the one before has mapped — window memory steps the
/// app's cascade as each window maps, so launched together they all landed
/// on one spot — and when the last is in, the workspace opens in the SPREAD
/// ("i want the spreaded when more than 1 anyway").
pub(crate) struct Batch {
    exec: String,
    needs_terminal: bool,
    /// Instances still to launch, and windows still to arrive.
    to_launch: u32,
    to_map: u32,
    /// The app's window class, learned from its first window (another
    /// app's window mapping meanwhile does not count).
    class: Option<String>,
    /// Bumped at every step: a stale timeout finds a different number.
    step: u32,
}

/// How long one instance may take to map before the rest are launched
/// anyway (and the spread opened).
const BATCH_PATIENCE: std::time::Duration = std::time::Duration::from_millis(2500);

/// Where everything sits, logical px on the dock surface.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Geo {
    /// The card at rest (the middle only), and its corner radius.
    pub card: Rect,
    pub radius: f32,
    /// The front icon, and the side icons in their places (left, right).
    pub icon: Rect,
    pub sides: [Rect; 2],
    /// How far the card reaches out for a side; how far a side travels
    /// out from behind the front icon.
    pub ext: f32,
    pub travel: f32,
    /// The clear space each side of a name that widens the card.
    pub word_margin: f32,
    pub word_margin_extra: f32,
    /// The word's box (centred in it, clipped to it) and its type.
    pub text: Rect,
    pub font_px: f32,
    pub line_px: f32,
}

/// What to draw this frame.
pub(crate) struct View {
    pub card: Rect,
    pub card_a: f32,
    /// Icons in draw order (the front one last, on top): entry, rect.
    pub icons: Vec<(usize, Rect)>,
}

impl FastLaunch {
    /// Opened fresh: the opening plays from the start.
    pub(crate) fn opened() -> Self {
        Self { open: true, card_a: 1.0, ..Self::default() }
    }

    /// The apps on show: nothing typed, the three you use most; typed, the
    /// matches once at most three are left — before that, the best guess.
    pub(crate) fn shown(&self) -> &[usize] {
        let n = if self.query.trim().is_empty() || self.matches.len() <= REVEAL_AT {
            self.matches.len().min(REVEAL_AT)
        } else {
            1
        };
        &self.matches[..n]
    }

    /// The app each place wants now: the selected one in front, the others
    /// left then right of it.
    pub(crate) fn want(&self) -> [Option<usize>; 3] {
        let shown = self.shown();
        let mut want = [None; 3];
        for (p, &i) in placement(shown.len(), self.sel).iter().enumerate().take(3) {
            want[p] = shown.get(i).copied();
        }
        want
    }

    /// Anything left to draw.
    pub(crate) fn visible(&self) -> bool {
        self.open || self.card_a > 0.0
    }

    /// Advance the motion by `dt` seconds; true while anything still moves.
    pub(crate) fn step(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.05);
        if !self.visible() {
            return false;
        }
        let mut moving = false;
        // The card follows the name's width (from the first frame as it is).
        if self.since_open <= 0.0 && self.open {
            self.wide = self.wide_to;
        } else if (self.wide - self.wide_to).abs() > 0.3 {
            self.wide += (self.wide_to - self.wide) * (1.0 - (-dt * WIDEN_RATE).exp());
            moving = true;
        } else {
            self.wide = self.wide_to;
        }
        let want = if self.open {
            self.since_open += dt;
            self.since_close = 0.0;
            self.card_a = 1.0;
            self.want()
        } else {
            self.since_close += dt;
            [self.places[0].entry, None, None]
        };
        // The front: a new app pops in; closing, it shrinks away and the
        // glass fades, once the sides are nearly back in.
        let front = &mut self.places[0];
        if want[0] != front.entry {
            front.entry = want[0];
            front.pop = 0.0;
        }
        if !self.open && self.since_close >= CLOSE_HOLD {
            front.pop = (front.pop - dt / SHRINK).max(0.0);
            self.card_a = (self.card_a - dt / FADE).max(0.0);
            moving |= self.card_a > 0.0;
        } else {
            moving |= !self.open || front.pop < 1.0;
            front.pop = (front.pop + dt / POP).min(1.0);
        }
        // The sides: out from behind the front icon (after a beat, the
        // first time), back in behind it when they go.
        let intro = self.since_open < INTRO_WAIT + SLIDE;
        let dur = if intro || !self.open { SLIDE } else { SLIDE_QUICK };
        let waiting = self.open && self.since_open < INTRO_WAIT;
        for (side, &w) in self.places[1..].iter_mut().zip(&want[1..]) {
            match w {
                Some(e) => {
                    if side.entry != Some(e) {
                        // Out already (another app was there): this one pops.
                        side.pop = if side.out > 0.0 { 0.0 } else { 1.0 };
                        side.entry = Some(e);
                    }
                    side.turn(true);
                    if !waiting {
                        side.out = (side.out + dt / dur).min(1.0);
                    }
                    side.pop = (side.pop + dt / POP).min(1.0);
                    moving |= side.out < 1.0 || side.pop < 1.0;
                }
                None if side.entry.is_some() => {
                    side.turn(false);
                    side.out = (side.out - dt / dur).max(0.0);
                    if side.out <= 0.0 {
                        side.entry = None;
                    }
                    moving = true;
                }
                None => {}
            }
        }
        moving
    }

    /// The card and the icons where they are this frame.
    pub(crate) fn view(&self, g: &Geo) -> View {
        let mut card = g.card;
        // Widened for a long name; the side icons move out with its edges.
        card.x -= self.wide / 2.0;
        card.w += self.wide;
        let mut icons = Vec::with_capacity(3);
        let [_, left, right] = self.places;
        for (i, side) in [left, right].iter().enumerate() {
            let Some(entry) = side.entry else {
                continue;
            };
            let v = side.shown_out();
            if i == 0 {
                card.x -= g.ext * v;
            }
            card.w += g.ext * v;
            // From behind the front icon (toward the middle, smaller) to
            // its place; a new app there pops.
            let toward = if i == 0 { 1.0 } else { -1.0 };
            let s = (0.55 + 0.45 * v) * pop_scale(side.pop);
            let r = g.sides[i];
            let r = Rect::new(r.x - toward * self.wide / 2.0 + toward * (g.travel + self.wide / 2.0) * (1.0 - v), r.y, r.w, r.h);
            icons.push((entry, grow(r, s)));
        }
        if let Some(entry) = self.places[0].entry {
            let p = self.places[0].pop;
            let s = if self.open || self.since_close < CLOSE_HOLD { pop_scale(p) } else { 0.4 * p + 0.6 * p * p };
            if s > 0.02 {
                icons.push((entry, grow(g.icon, s)));
            }
        }
        View { card, card_a: self.card_a, icons }
    }
}

/// An icon's size through its pop: from four tenths, overshooting a little.
fn pop_scale(p: f32) -> f32 {
    0.4 + 0.6 * bezier(POP_CURVE, p)
}

/// `r` scaled by `s` about its centre.
fn grow(r: Rect, s: f32) -> Rect {
    Rect::new(r.x + r.w * (1.0 - s) / 2.0, r.y + r.h * (1.0 - s) / 2.0, r.w * s, r.h * s)
}

/// The order the shown apps take their places in: the selected one in
/// front, the others left then right of it.
pub(crate) fn placement(n: usize, sel: usize) -> Vec<usize> {
    let mut order = Vec::with_capacity(n);
    if n > 0 {
        order.push(sel.min(n - 1));
        order.extend((0..n).filter(|&i| i != sel.min(n - 1)));
    }
    order
}

/// The word in the card: the front app's name, dimmed, with what you typed
/// bright where the name starts with it — `(bright, dim)`. A name that does
/// not start with it shows alone (dimmed); no app, just what you typed.
pub(crate) fn words(name: Option<&str>, query: &str) -> (String, String) {
    let Some(name) = name else {
        return (query.to_owned(), String::new());
    };
    let n = query.chars().count();
    if n > 0 && name.to_lowercase().starts_with(&query.to_lowercase()) {
        let cut = name.char_indices().nth(n).map_or(name.len(), |(i, _)| i);
        (name[..cut].to_owned(), name[cut..].to_owned())
    } else {
        (String::new(), name.to_owned())
    }
}

/// Where the card sits on the dock surface: centred on the screen's centre
/// (or as near as the surface reaches); it never moves.
pub(crate) fn geometry(surface: (f32, f32), screen_h: f32, scale: f32) -> Geo {
    let (w, h) = surface;
    let u = scale * GROW;
    let (cw, ch) = (CARD_W * u, CARD_H * u);
    // The surface is anchored to the screen's bottom edge: the screen's
    // centre is `screen_h / 2` above that edge.
    let cy = (h - screen_h / 2.0).clamp(ch / 2.0, (h - ch / 2.0).max(ch / 2.0));
    let card = Rect::new(w / 2.0 - cw / 2.0, cy - ch / 2.0, cw, ch);
    let icon = ICON * u;
    let icon_r = Rect::new(card.x + (cw - icon) / 2.0, card.y + CARD_PAD * u, icon, icon);
    let (side, ext, nudge) = (SIDE * u, EXT * u, NUDGE * u);
    let top = card.y + (ch - side) / 2.0;
    let slot_l = Rect::new(card.x - ext + (ext - side) / 2.0 + nudge, top, side, side);
    let slot_r = Rect::new(card.x + cw + (ext - side) / 2.0 - nudge, top, side, side);
    let font_px = LETTER_PX * u;
    let line_px = font_px * LINE;
    let pad = TEXT_PAD * u;
    Geo {
        card,
        radius: CARD_R,
        icon: icon_r,
        sides: [grow(slot_l, 1.0 - 2.0 * SIDE_INSET), grow(slot_r, 1.0 - 2.0 * SIDE_INSET)],
        ext,
        travel: cw / 2.0 + ext / 2.0,
        word_margin: WORD_MARGIN * u,
        word_margin_extra: WORD_MARGIN_RIGHT_EXTRA * u,
        text: Rect::new(card.x + pad, card.y + ch - TYPE_GAP * u - line_px, cw - 2.0 * pad, line_px),
        font_px,
        line_px,
    }
}

impl App {
    /// Super+H: the quick controls — the bubble over the control panel's
    /// settings. Up already as that: closed; up as the launcher: it turns.
    pub(crate) fn toggle_fast_controls(&mut self) {
        if self.fast.open && self.fast.controls {
            self.quick_leave();
            return;
        }
        if self.fast.open {
            self.fast.open = false;
        }
        self.toggle_fast_launch();
        self.fast.controls = true;
        self.fast.sel = 0;
        self.fast_rematch();
        self.pictures_warm();
    }

    /// A setting in its box mid-screen, as the quick controls open it
    /// (the desktop menu's "Wallpapers…", "Colours…", "Display…").
    pub(crate) fn settings_box(&mut self, asked: &'static str) {
        // (On the desktop's screen: the dock, which it is drawn on, may be on
        // another.)
        if self.box_follow(asked) {
            return;
        }
        if !(self.fast.open && self.fast.controls) {
            self.toggle_fast_controls();
        }
        crate::controls::start_tab_for(asked);
        let label = crate::controls::box_of(asked);
        let from = self.fast.pill_card;
        self.fast.boxed = Some(label);
        self.fast.enter = None;
        self.quick_open(label, from);
    }

    /// Super+Alt+Space: open the bubble, or close it if it is up.
    pub(crate) fn toggle_fast_launch(&mut self) {
        if self.fast.open && self.fast.controls {
            // The quick controls are up: the launcher takes their place
            // (and a setting open in its box is left, as on any close).
            self.fast.open = false;
            self.quick_gone();
        }
        if self.fast.open {
            self.close_fast_launch();
            return;
        }
        // Up FIRST: the card collapsing below then keeps the keyboard on our
        // layer (`sync_surface_state`) instead of releasing it — a release
        // the compositor answers with a leave, which closes the bubble.
        let batch = self.fast.batch.take();
        let idle_gen = self.fast.idle_gen.wrapping_add(1);
        self.fast = FastLaunch { batch, idle_gen, ..FastLaunch::opened() };
        // Its words read on what is behind it HERE, mid-screen — measured as
        // soon as it is up (a fresh capture), never the dock's ink.
        self.fast_backdrop = None;
        self.demand_capture(crate::screencopy::Demand::Fresh);
        self.fast_touch();
        self.arm_fast_idle(IDLE_CLOSE);
        // The big card is the other way to launch: out of the way.
        if self.ui.target() == crate::state::Target::Open {
            self.handle_command(waverunner_proto::Command::Collapse);
        }
        // Nothing typed yet: the card already holds the three apps you use
        // most — Enter launches the middle one straight away.
        self.fast_rematch();
        // Take the keyboard: what you type goes into the bubble.
        self.cancel_keyboard_handback(KbSurface::Launcher);
        crate::surface::set_interactive(&self.layer, true);
        self.interactive = true;
        self.sync_input_region();
        self.schedule_frame();
    }

    /// Something happened in the bubble: its idle clock starts over.
    pub(crate) fn fast_touch(&mut self) {
        self.fast.touched = Some(std::time::Instant::now());
    }

    /// One watch per opening: when it fires, the bubble closes if nothing
    /// happened for `IDLE_CLOSE` (and Enter is not held down), else it
    /// looks again when that much will have passed.
    fn arm_fast_idle(&mut self, after: std::time::Duration) {
        let gen = self.fast.idle_gen;
        let timer = calloop::timer::Timer::from_duration(after);
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if !app.fast.open || app.fast.idle_gen != gen {
                return calloop::timer::TimeoutAction::Drop;
            }
            let idle = app.fast.touched.map_or(IDLE_CLOSE, |t| t.elapsed());
            // (A setting open in its box stays until it is closed.)
            if idle >= IDLE_CLOSE && app.fast.enter.is_none() && app.fast.boxed.is_none() {
                app.close_fast_launch();
                return calloop::timer::TimeoutAction::Drop;
            }
            calloop::timer::TimeoutAction::ToDuration(IDLE_CLOSE.saturating_sub(idle).max(std::time::Duration::from_millis(50)))
        });
    }

    /// A box is opening over the bubble: close it, leaving the keyboard to
    /// the box (no hand-back to a window in between).
    pub(crate) fn fast_yield_keyboard_to_box(&mut self) {
        self.fast.open = false;
        // A setting open in its box goes with the bubble: left up, it stood
        // under the box that was called, belonging to nothing, and nothing
        // closed it (the control panel called over the wallpapers' box —
        // seen in the nested rig, 2026-10-13).
        self.quick_gone();
        self.sync_input_region();
        self.schedule_frame();
    }

    /// The quick controls are over, HOWEVER the bubble ended (closed, given
    /// up to a box, replaced by fast launch, the keyboard gone to a window
    /// or the lock screen): a setting open in its box is left and folds
    /// away, and the loops made ready for the wallpapers' box are let go.
    /// Every one of those ends must come here — a box left up belongs to
    /// nothing: drawn, deaf, and never closed.
    pub(crate) fn quick_gone(&mut self) {
        // (A colour slider still in hand as its box goes: written now.)
        crate::palette::drag_end();
        if let Some(label) = self.fast.boxed.take() {
            // (The ask card ends the gate it started.)
            if label == crate::ai_page::LABEL {
                crate::ai_page::end();
            }
            // (The Mouse page waiting for a button stops waiting.)
            if label == "Mouse" {
                crate::mouse::page::left();
            }
            self.quick_left(label);
            // (A palette being made goes with its box, however it went: the
            // keyboard to a window, the screen locked, another box called.)
            self.colours_preview_check(true);
            // The box goes as a window does, and nothing is left under it:
            // the card it came from must not show again on the way out (it
            // did, for half a second — Max, 2026-10-13).
            self.fast.card_a = 0.0;
        }
        if self.fast.controls {
            self.pictures_rest();
        }
        self.quick.close_solo();
    }

    /// Close the bubble and hand the keyboard back to the window you were on.
    pub(crate) fn close_fast_launch(&mut self) {
        if !self.fast.open {
            return;
        }
        self.fast.open = false;
        self.quick_gone();
        // (A screen turned off in the box while the dock was on it: home now.)
        self.sync_edges();
        if self.interactive && self.ui.target() != crate::state::Target::Open {
            self.begin_keyboard_handback(KbSurface::Launcher, None);
            crate::surface::set_interactive(&self.layer, false);
            self.interactive = false;
        }
        self.sync_input_region();
        self.schedule_frame();
        self.colours_preview_check(true);
    }

    /// Re-rank for the current query: apps only, the real ones (no catalog
    /// webapps, no Apps button / control panel / Bin, no transients).
    pub(crate) fn fast_rematch(&mut self) {
        if self.fast.controls {
            // The settings, ranked as the apps are: by their name in the
            // shell's language or in English, then by a word they are
            // looked for by; ties to the one used most.
            let all = crate::panel::Panel::real_settings();
            let q = self.fast.query.trim().to_lowercase();
            let mut hits: Vec<(u8, u32, usize, usize)> = all
                .iter()
                .enumerate()
                .filter_map(|(i, (label, keywords))| {
                    let shown = crate::i18n::tr(label).to_lowercase();
                    let tier = if q.is_empty() {
                        1
                    } else {
                        let by_word = q.chars().count() >= ANYWHERE_FROM
                            && (keywords.contains(&q) || crate::i18n::tr(keywords).contains(&q));
                        match_tier(&shown, &q).max(match_tier(&label.to_lowercase(), &q)).max(u8::from(by_word))
                    };
                    (tier > 0).then(|| (tier, self.settings_panel().use_count(label), shown.len(), i))
                })
                .collect();
            hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
            self.fast.matches = hits.into_iter().map(|(.., i)| i).collect();
            self.fast.sel = self.fast.sel.min(self.fast.shown().len().saturating_sub(1));
            return;
        }
        let candidates: Vec<usize> = (0..self.base_len.min(self.entries.len()))
            .filter(|&i| {
                self.kinds.get(i) == Some(&apps::EntryKind::App)
                    && !apps::is_dock_fixed(&self.entries[i].id)
                    && !self.is_catalog_webapp(i)
            })
            .collect();
        let named: Vec<(&str, u32)> = candidates
            .iter()
            .map(|&i| (self.entries[i].name.as_str(), self.usage.count(&self.entries[i].id)))
            .collect();
        let order = rank(&named, &self.fast.query);
        let matches: Vec<usize> = order.into_iter().map(|j| candidates[j]).collect();
        self.fast.matches = matches;
        self.fast.sel = self.fast.sel.min(self.fast.shown().len().saturating_sub(1));
    }

    /// A key while the bubble is open: it takes every key.
    pub(crate) fn fast_key(&mut self, keysym: Keysym, utf8: Option<&str>) {
        self.fast_touch();
        // Ctrl +/−/0: bigger, smaller, as shipped — the card, and the box a
        // setting is open in (fast launch and the quick controls share it).
        if self.modifiers.ctrl {
            let how = match keysym {
                Keysym::plus | Keysym::equal | Keysym::KP_Add => Some("in"),
                Keysym::minus | Keysym::underscore | Keysym::KP_Subtract => Some("out"),
                Keysym::_0 | Keysym::KP_0 | Keysym::parenright => Some("reset"),
                _ => None,
            };
            if let Some(how) = how {
                let done = self.zoom("fast", how);
                tracing::info!("{done}");
                return;
            }
        }
        // A setting is open in its box: Escape folds it; nothing is typed.
        if self.fast.boxed.is_some() {
            if self.colours_typing() {
                self.colours_type(keysym, utf8);
                return;
            }
            self.quick_key(keysym);
            return;
        }

        match keysym {
            Keysym::Escape => self.close_fast_launch(),
            // Down: wait for the release (or a digit); its auto-repeat is
            // nothing.
            Keysym::Return | Keysym::KP_Enter => {
                if self.fast.enter.is_none() {
                    self.fast.enter = Some(1);
                }
            }
            _ if self.fast.enter.is_some() => {
                // A digit while Enter is down: that many (0 = ten).
                if let Some(d) = utf8.and_then(|t| t.chars().next()).and_then(|c| c.to_digit(10)) {
                    self.fast.enter = Some(if d == 0 { 10 } else { d });
                }
            }
            Keysym::BackSpace => {
                self.fast.query.pop();
                self.fast.sel = 0;
                self.fast_rematch();
            }
            Keysym::Tab | Keysym::Right | Keysym::Down => {
                let n = self.fast.shown().len();
                if n > 0 {
                    self.fast.sel = (self.fast.sel + 1) % n;
                }
            }
            Keysym::ISO_Left_Tab | Keysym::Left | Keysym::Up => {
                let n = self.fast.shown().len();
                if n > 0 {
                    self.fast.sel = (self.fast.sel + n - 1) % n;
                }
            }
            _ => {
                if let Some(text) = utf8 {
                    let mut printable: String = text.chars().filter(|c| !c.is_control()).collect();
                    // Nothing typed yet: a space starts nothing.
                    if self.fast.query.is_empty() {
                        printable = printable.trim_start().to_owned();
                    }
                    if !printable.is_empty() {
                        self.fast.query.push_str(&printable);
                        self.fast.sel = 0;
                        self.fast_rematch();
                    }
                }
            }
        }
        self.schedule_frame();
    }

    /// Launch `entry` if given, else the app in front, else the best match.
    pub(crate) fn fast_launch_pick(&mut self, entry: Option<usize>) {
        self.fast_launch_many(entry, 1);
    }

    /// A key let go while the launcher is up: Enter's release launches —
    /// as many instances as the digit pressed while it was down.
    pub(crate) fn fast_key_release(&mut self, keysym: Keysym) {
        self.fast_touch();
        if matches!(keysym, Keysym::Return | Keysym::KP_Enter) {
            if let Some(n) = self.fast.enter.take() {
                self.fast_launch_many(None, n);
            }
        }
    }

    /// Launch `n` new instances of `entry` (else the app in front, else the
    /// best match).
    fn fast_launch_many(&mut self, entry: Option<usize>, n: u32) {
        let pick = entry
            .or(self.fast.want()[0])
            .or_else(|| self.fast.matches.first().copied());
        let Some(idx) = pick else {
            return;
        };
        if self.fast.controls {
            // The setting in front opens in its box, growing out of the card.
            let Some(&(asked, _)) = crate::panel::Panel::real_settings().get(idx) else {
                return;
            };
            // (Documentation is the manual, in the browser: the card goes.)
            if asked == "Documentation" {
                self.close_fast_launch();
                self.open_manual();
                return;
            }
            // (Wallpaper opens in the Colours box, on its Wallpaper tab.)
            crate::controls::start_tab_for(asked);
            let label = crate::controls::box_of(asked);
            let from = self.fast.pill_card;
            self.fast.boxed = Some(label);
            self.fast.enter = None;
            self.quick_open(label, from);
            return;
        }
        self.fast.open = false;
        // Always a NEW instance — the box's rule: you asked to launch.
        self.activate(idx, LaunchFrom::Box);
        // The rest one by one as each window maps (see `Batch`); a webapp
        // asks Seam for a new window each time.
        if let Some(e) = self.entries.get(idx).filter(|_| n > 1) {
            let exec = if webapps::slug_of_id(&e.id).is_some() { webapps::new_window_exec(&e.exec) } else { e.exec.clone() };
            tracing::info!("fast launch: {} x{n}", e.id);
            self.fast.batch = Some(Batch {
                exec,
                needs_terminal: e.needs_terminal,
                to_launch: n - 1,
                to_map: n,
                // The class its windows will carry when the entry says so
                // (else learnt from the first window that maps).
                class: e.startup_wm_class.clone().or_else(|| webapps::slug_of_id(&e.id).map(|_| e.id.clone())),
                step: 0,
            });
            self.arm_batch_patience();
        }
        self.close_fast_launch_after_launch();
    }

    /// A window mapped (`openwindow`, class `class`): the batch's next
    /// instance goes; after its last, the spread.
    pub(crate) fn fast_batch_window_opened(&mut self, class: &str) {
        let Some(b) = self.fast.batch.as_mut() else {
            return;
        };
        match &b.class {
            Some(c) if !c.eq_ignore_ascii_case(class) => return,
            Some(_) => {}
            None => b.class = Some(class.to_owned()),
        }
        b.to_map = b.to_map.saturating_sub(1);
        self.fast_batch_next();
    }

    /// Launch the batch's next instance, or — none left to launch and every
    /// window in — open the spread and finish.
    fn fast_batch_next(&mut self) {
        let Some(b) = self.fast.batch.as_mut() else {
            return;
        };
        if b.to_launch > 0 {
            b.to_launch -= 1;
            let (exec, term) = (b.exec.clone(), b.needs_terminal);
            if let Err(err) = crate::launch::launch(&exec, term, &self.config.launch.terminal) {
                tracing::error!("launch failed: {err:#}");
            }
            self.arm_batch_patience();
        } else if b.to_map == 0 {
            self.fast_batch_done();
        }
    }

    /// Every instance is in (or the wait ran out): show them spread out.
    fn fast_batch_done(&mut self) {
        self.fast.batch = None;
        // The Mission Control key's first press: the spread of this
        // workspace (`hl.plugin.waveview.cycle`).
        crate::hypr::dispatch("(function() hl.plugin.waveview.cycle() return hl.dsp.no_op() end)()");
    }

    /// A slow (or never-mapping) instance does not hold the rest up: after
    /// `BATCH_PATIENCE` the next goes anyway; past the last, the spread.
    fn arm_batch_patience(&mut self) {
        let Some(b) = self.fast.batch.as_mut() else {
            return;
        };
        b.step += 1;
        let step = b.step;
        let timer = calloop::timer::Timer::from_duration(BATCH_PATIENCE);
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if let Some(b) = app.fast.batch.as_mut().filter(|b| b.step == step) {
                if b.to_launch > 0 {
                    app.fast_batch_next();
                } else {
                    app.fast_batch_done();
                }
            }
            calloop::timer::TimeoutAction::Drop
        });
    }

    /// After `activate` took care of the keyboard (it hands it to the app it
    /// launches), just let the bubble fade and the input go.
    fn close_fast_launch_after_launch(&mut self) {
        self.fast.open = false;
        self.sync_input_region();
        self.schedule_frame();
    }

    /// A left click while the launcher is up: an icon launches its app; the
    /// card itself does nothing; anywhere else closes.
    pub(crate) fn fast_click(&mut self, pos: (f32, f32)) {
        self.fast_touch();
        // The icons where they are DRAWN (a long name widens the card and
        // moves the side icons out), the front one first: it is on top.
        if self.fast.controls {
            // The pills where they were drawn, the front one (last) first.
            let hit = self.fast.pill_hits.iter().rev().find(|(_, r)| r.contains(pos)).map(|&(e, _)| e);
            if let Some(entry) = hit {
                self.fast_launch_pick(Some(entry));
            } else if !self.fast.pill_card.contains(pos) {
                self.close_fast_launch();
            }
            return;
        }
        let view = self.fast.view(&self.fast_geometry());
        let hit = view.icons.iter().rev().find(|(_, r)| r.contains(pos)).map(|&(e, _)| e);
        if let Some(entry) = hit {
            self.fast_launch_pick(Some(entry));
        } else if !view.card.contains(pos) {
            self.close_fast_launch();
        }
    }

    /// QUICK CONTROLS: the card and its pills this frame — the setting in
    /// front in the middle, the others sliding out from behind it to its
    /// sides as the icons do, each as wide as its name. Remembered for the
    /// pointer (`pill_card`, `pill_hits`).
    pub(crate) fn fast_pills(&mut self, g: &Geo) -> (Rect, Vec<crate::content::FastPill>) {
        let all = crate::panel::Panel::real_settings();
        let s = self.options_scale() * self.fast_zoom();
        let pill_h = self.options_pill_h() * self.fast_zoom();
        let pad_x = crate::options::PILL_PAD_X * s;
        let (typed, rest) = self.fast_words();
        let places = self.fast.places;
        let name = |e: Option<usize>| e.and_then(|i| all.get(i)).map(|x| crate::i18n::tr(x.0).to_owned());
        let mut measure = |t: &str, px: f32| {
            self.renderer.as_mut().map_or(t.chars().count() as f32 * px * 0.55, |r| r.measure_text(t, px, crate::options::TEXT_FONT))
        };
        let (cx, cy) = (g.card.x + g.card.w / 2.0, g.card.y + g.card.h / 2.0);
        let mut pills = Vec::with_capacity(3);
        let mut hits = Vec::with_capacity(3);
        // The front one: its size is the card's middle.
        let font_f = crate::options::FONT_PX * s * PILL_FRONT;
        let h_f = pill_h * PILL_FRONT;
        let front_name = name(places[0].entry);
        let (typed_w, rest_w) = (measure(&typed, font_f), measure(&rest, font_f));
        let w_f = match &front_name {
            Some(_) => (typed_w + rest_w + 2.0 * pad_x * PILL_FRONT).max(h_f),
            None => (typed_w + 2.0 * pad_x * PILL_FRONT).max(h_f * 1.6),
        };
        let (gap, pad) = (PILL_GAP * s, PILL_CARD_PAD * s);
        let mut card = Rect::new(cx - w_f / 2.0 - pad, cy - h_f / 2.0 - pad, w_f + 2.0 * pad, h_f + 2.0 * pad);
        let font_s = crate::options::FONT_PX * s * PILL_SIDE;
        let h_s = pill_h * PILL_SIDE;
        for (i, side) in [places[1], places[2]].iter().enumerate() {
            let (Some(entry), Some(text)) = (side.entry, name(side.entry)) else {
                continue;
            };
            let v = side.shown_out();
            let w = (measure(&text, font_s) + 2.0 * pad_x * PILL_SIDE).max(h_s);
            let dir = if i == 0 { -1.0 } else { 1.0 };
            // From behind the front pill (the middle, smaller) to its place.
            let home = cx + dir * (w_f / 2.0 + gap + w / 2.0);
            let mid = cx + (home - cx) * v;
            let k = (0.55 + 0.45 * v) * pop_scale(side.pop);
            let r = grow(Rect::new(mid - w / 2.0, cy - h_s / 2.0, w, h_s), k);
            if i == 0 {
                card.x -= (w + gap) * v;
            }
            card.w += (w + gap) * v;
            hits.push((entry, r));
            pills.push(crate::content::FastPill { rect: r, front: false, typed: String::new(), rest: text, typed_w: 0.0, rest_w: w - 2.0 * pad_x * PILL_SIDE, font_px: font_s * k, show: v });
        }
        // The front one last: on top.
        let p = places[0].pop;
        let k = if self.fast.open || self.fast.since_close < CLOSE_HOLD { pop_scale(p) } else { 0.4 * p + 0.6 * p * p };
        if k > 0.02 {
            let r = grow(Rect::new(cx - w_f / 2.0, cy - h_f / 2.0, w_f, h_f), k);
            if let Some(entry) = places[0].entry {
                hits.push((entry, r));
            }
            pills.push(crate::content::FastPill { rect: r, front: true, typed, rest, typed_w: typed_w * k, rest_w: rest_w * k, font_px: font_f * k, show: 1.0 });
        }
        self.fast.pill_card = card;
        self.fast.pill_hits = hits;
        (card, pills)
    }

    /// Where the card and its icons sit.
    pub(crate) fn fast_geometry(&self) -> Geo {
        // (The dock's screen: it is drawn on the dock's surface.)
        let screen_h = self.dock_screen_h().unwrap_or(self.buffer_size.1 as f32);
        geometry(
            (self.buffer_size.0 as f32, self.buffer_size.1 as f32),
            screen_h,
            self.options_scale() * self.fast_zoom(),
        )
    }

    /// The word in the card (see [`words`]).
    pub(crate) fn fast_words(&self) -> (String, String) {
        if self.fast.controls {
            let all = crate::panel::Panel::real_settings();
            let name = self.fast.places[0].entry.and_then(|e| all.get(e)).map(|s| crate::i18n::tr(s.0));
            return words(name, &self.fast.query);
        }
        let name = self.fast.places[0].entry.and_then(|e| self.entries.get(e)).map(|e| e.name.as_str());
        words(name, &self.fast.query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_rank_prefix_word_initials_anywhere() {
        assert_eq!(match_tier("firefox", "fi"), 4);
        assert_eq!(match_tier("visual studio code", "code"), 3);
        assert_eq!(match_tier("visual studio code", "vsc"), 2);
        assert_eq!(match_tier("thunar file manager", "ile"), 1);
        assert_eq!(match_tier("spotify", "zz"), 0);
        assert_eq!(match_tier("youtube", "be"), 0, "two letters inside a word are noise");
        assert_eq!(match_tier("youtube", "tub"), 1);
    }

    #[test]
    fn the_app_you_use_wins_a_tie_and_a_prefix_beats_usage() {
        let apps = [("Spotify", 3), ("Speedcrunch", 40), ("Inkscape", 90)];
        assert_eq!(rank(&apps, "sp"), vec![1, 0], "both start with sp: the used one first");
        assert_eq!(rank(&apps, "cape"), vec![2], "anywhere in the name still counts");
        assert_eq!(rank(&apps, "spo"), vec![0]);
    }

    #[test]
    fn nothing_typed_ranks_by_use() {
        let apps = [("Spotify", 3), ("Speedcrunch", 40), ("Inkscape", 90), ("Foot", 7)];
        assert_eq!(rank(&apps, ""), vec![2, 1, 3, 0]);
        let f = FastLaunch { matches: vec![2, 1, 3, 0], ..FastLaunch::opened() };
        assert_eq!(f.shown(), &[2, 1, 3], "the three most used");
        assert_eq!(f.want(), [Some(2), Some(1), Some(3)], "the most used in front, then left, right");
        let f = FastLaunch { query: "s".into(), matches: vec![1, 0, 2, 3], ..FastLaunch::opened() };
        assert_eq!(f.shown(), &[1], "more than three: only the best guess");
    }

    #[test]
    fn the_word_is_the_name_with_what_you_typed_bright() {
        assert_eq!(words(Some("Spotify"), "sp"), ("Sp".into(), "otify".into()));
        assert_eq!(words(Some("Spotify"), ""), ("".into(), "Spotify".into()));
        assert_eq!(words(Some("Visual Studio Code"), "code"), ("".into(), "Visual Studio Code".into()));
        assert_eq!(words(None, "zzq"), ("zzq".into(), "".into()));
    }

    #[test]
    fn it_opens_and_closes_in_a_blink() {
        let mut f = FastLaunch { matches: vec![5, 6, 7], ..FastLaunch::opened() };
        let g = geometry((2000.0, 760.0), 1250.0, 1.0);
        let mut t = 0.0;
        while f.step(1.0 / 144.0) {
            t += 1.0 / 144.0;
            assert!(t < 0.3, "the opening settles fast");
        }
        let v = f.view(&g);
        assert_eq!(v.icons.len(), 3);
        assert_eq!(v.icons[2].0, 5, "the front icon is drawn last, on top");
        assert!((v.card.w - (g.card.w + 2.0 * g.ext)).abs() < 0.5, "the card reached out both ways");
        f.open = false;
        t = 0.0;
        while f.step(1.0 / 144.0) {
            t += 1.0 / 144.0;
            assert!(t < 0.3, "the closing too");
        }
        assert!(!f.visible());
        assert!(f.places[1].entry.is_none() && f.places[2].entry.is_none(), "the sides went back in");
    }

    #[test]
    fn the_card_is_anchored_mid_screen() {
        // A 1250-tall screen, the dock surface its bottom 760.
        let g = geometry((2000.0, 760.0), 1250.0, 1.0);
        assert!((g.card.y + g.card.h / 2.0 - (760.0 - 625.0)).abs() < 0.01, "the screen's centre");
        assert!((g.card.x + g.card.w / 2.0 - 1000.0).abs() < 0.01, "and its middle");
        assert!(g.sides[0].x + g.sides[0].w < g.icon.x && g.sides[1].x > g.icon.x + g.icon.w, "beside the front icon");
        assert!(g.sides[0].x >= g.card.x - g.ext && g.sides[1].x + g.sides[1].w <= g.card.x + g.card.w + g.ext, "inside the card reached out");
        assert_eq!(placement(3, 1), vec![1, 0, 2], "the selected one goes in front");
        assert_eq!(placement(1, 0), vec![0]);
    }
}

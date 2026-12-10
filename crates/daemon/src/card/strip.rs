//! THE CARD'S STRIP (Max, 2026-12-09: *"quiero que la píldora de la tarjeta
//! pase a verse como se ve y funcionar como funciona la píldora del engranaje,
//! es decir, que al hacer hover sobre la píldora de la tarjeta se revelen todos
//! los botones de la tarjeta… y que estos botones se vean y se comporten de la
//! misma manera que se comportan los botones que viven dentro de la píldora del
//! engranaje"*).
//!
//! The hand on the card's pill slides ONE STRIP out from behind it — the
//! gear's readout (`stats.rs`), the same parts: a slot a button of the card's
//! head, in the head's order, each its symbol alone; a symbol rested on
//! [`OPEN_AFTER`] opens its slot with the page's name and lights it, and
//! leaving the symbol closes it; the strip folds [`LEAVE_HOLD`] after the hand
//! leaves. A click on a slot (or the wheel down on it) brings the card out
//! under the bar on that slot's page — what the gear's box does with its pages
//! — and a click on the page already showing puts it away. While the card
//! hangs from the bar the strip stays out, the page's symbol at full strength
//! and the rest stepped back, as the gear's band says which page is open.
//!
//! This replaces the long pill the hand used to bring out (the card's last
//! thing): that pill is the screenshot's preview and the held Print key's
//! sign's now, and nothing else's.
//!
//! The same numbers as the gear's on purpose: the slot's pitch, the strip's
//! air, the tempos, the lit wash, the type. One pill, one behaviour — the
//! title bar's card button will be this too (`despues-del-iso.md`, 09-Dec).

use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};

use super::view::{Foot, Page, AWAY, FEET};
use crate::animation::{ease_toward, lerp, settle_t, LEAVE_HOLD, MORPH_RATE};
use crate::content::{Label, Rect, RectInst, Scene};
use crate::options::{push_neumorph, PillId, LINE_PX, NERD, PILL_MARGIN_Y, SCROLL_DEADZONE};
use crate::stats::{
    stats_lit_wash, words_off, CLOSE_RATE, ICON_PX, OPEN_AFTER, OPEN_RATE, READING_GAP, READING_PAD, SLOT_AIR,
    STRIP_PAD, VALUE_PX,
};
use crate::App;

/// Before the first measuring pass: the words' width is guessed from this.
const GUESS_WORDS: f32 = 80.0;

/// A project's status in the Memory slot is cut to this many letters (the
/// card's long pill showed it in 380 px; the bar's type is monospaced).
const STATUS_CHARS: usize = 40;


/// The strip's state on the loop: the gear's `StatsState`, without a box —
/// the card is its box.
#[derive(Debug, Default)]
pub(crate) struct Strip {
    /// Whether the strip should be out (the hand is on the pill or on it, or
    /// the card hangs from the bar).
    reveal: bool,
    /// How far out it is, 0 (behind the pill) → 1.
    t: f32,
    last: Option<Instant>,
    frame_pending: bool,
    /// The hand left: the strip waits this long before it folds.
    hold_deadline: Option<Instant>,
    /// The slot whose SYMBOL the hand is on, and since when.
    sym: Option<(usize, Instant)>,
    /// The slot rested on long enough: open (or opening).
    opened: Option<usize>,
    /// What the bar's hover was at the last look (`update_card_strip_reveal`
    /// acts on a CHANGE of it).
    last_hover: Option<PillId>,
    /// Out because the card hangs from the bar (not for a hand), and
    /// whether the card stood in the bar's row over it then.
    by_card: bool,
    hid: bool,
    /// How far each slot is open, 0 (its symbol) → 1 (its name out).
    g: [f32; FEET],
    /// What each slot says open, as it was measured (`measure_card_strip`).
    words: Vec<String>,
    /// …and how wide that is.
    words_w: [f32; FEET],
    measured: bool,
    /// The bar was TOLD the hand is on the strip (the card went from under
    /// a still hand: `card_let_go`), and has not heard it since.
    told: Option<Instant>,
}

impl App {
    /// The strip's rect: at rest exactly the pill's circle, behind it; out,
    /// `READING_GAP` after it and as long as its slots — the gear's geometry.
    pub(crate) fn card_strip_geom(&self) -> Rect {
        let ph = self.options_pill_h();
        let t = self.card.strip.t;
        let left = self.options_left_start() + (ph + READING_GAP * self.options_scale()) * t;
        let w = lerp(ph, self.card_strip_full_w(), t).max(ph);
        Rect::new(left, PILL_MARGIN_Y, w, ph)
    }

    /// Whether the strip is out far enough to be drawn or touched.
    pub(crate) fn card_strip_out(&self) -> bool {
        self.card.strip.t > 0.001
    }

    /// Whether it has claimed the stretch after the pill: what stands there
    /// (the copy-link, the terminal's pill, the drives…) steps out of the
    /// layout while it does (the gear's `stats_covering`).
    pub(crate) fn card_strip_covering(&self) -> bool {
        self.card.strip.t > 0.12
    }

    /// A slot shut: its symbol's pitch (the gear's).
    fn card_strip_slot_w(&self) -> f32 {
        self.options_pill_h() + SLOT_AIR * self.options_scale()
    }

    /// A slot wide open: its symbol's half, the name after it, the pad.
    fn card_strip_open_w(&self, i: usize) -> f32 {
        let s = self.options_scale();
        let slot = self.card_strip_slot_w();
        let words = if self.card.strip.measured {
            self.card.strip.words_w[i]
        } else {
            GUESS_WORDS * s
        };
        let ink = ICON_PX * Foot::ALL[i].strip_icon().2 * s;
        (slot / 2.0 + words_off(ink, s) + words + READING_PAD * s).max(slot)
    }

    /// A slot now: its pitch shut, its name out as it opens (`g`).
    fn card_strip_w(&self, i: usize) -> f32 {
        lerp(self.card_strip_slot_w(), self.card_strip_open_w(i), self.card.strip.g[i])
    }

    /// The whole strip: every slot as it is now, and the air at its ends.
    fn card_strip_full_w(&self) -> f32 {
        let slots: f32 = (0..FEET).map(|i| self.card_strip_w(i)).sum();
        slots + 2.0 * STRIP_PAD * self.options_scale()
    }

    /// Where each slot stands: side by side after the strip's air, fanned
    /// out from behind the first as the strip slides out.
    fn card_strip_slots(&self, rect: Rect) -> [Rect; FEET] {
        let t = self.card.strip.t.clamp(0.0, 1.0);
        let x0 = rect.x + STRIP_PAD * self.options_scale();
        let mut offset = 0.0;
        let mut out = [Rect::new(0.0, 0.0, 0.0, 0.0); FEET];
        for (i, r) in out.iter_mut().enumerate() {
            let w = self.card_strip_w(i);
            *r = Rect::new(x0 + offset * t, rect.y, w, rect.h);
            offset += w;
        }
        out
    }

    /// The slot whose SYMBOL — a pill's height square round it — is at
    /// `(x, y)`, while the strip is all the way out.
    fn card_strip_symbol_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.card.strip.t < 0.99 {
            return None;
        }
        let ph = self.options_pill_h();
        let half = self.card_strip_slot_w() / 2.0;
        self.card_strip_slots(self.card_strip_geom())
            .iter()
            .position(|p| (x - (p.x + half)).abs() < ph / 2.0 && y >= p.y && y < p.y + ph)
    }

    /// The slot a press at `x` lands on: the slots tile the strip, so there
    /// is no dead air between buttons (the gear's widened buttons).
    fn card_strip_slot_at(&self, x: f32) -> Option<usize> {
        let rect = self.card_strip_geom();
        if x < rect.x || x >= rect.x + rect.w {
            return None;
        }
        let slots = self.card_strip_slots(rect);
        Some(slots.iter().rposition(|p| x >= p.x).unwrap_or(0))
    }

    /// The page the card shows under the bar, if it hangs there.
    fn card_strip_page(&self) -> Option<Page> {
        self.card_banner_open().then_some(self.card.page)
    }

    /// Whether the card's own hover may bring the strip: not while its pill
    /// is something else's (a screenshot's preview, the Print key's sign, a
    /// dictation written out) or the old clipboard box is open.
    fn card_strip_allowed(&self) -> bool {
        !self.capture_long_out()
            && !self.capture_long_shut()
            && !self.clip.expanded
            && self.card.dictate_show.is_none()
    }

    /// Recompute whether the strip should be out (every place the bar's hover
    /// changes calls this, through `update_clip_reveal`). The hand on the
    /// pill or on the strip holds it — crossing from one to the other is
    /// transit — and so does the card hanging from the bar.
    pub(crate) fn update_card_strip_reveal(&mut self) {
        // THE HAND LANDED ON ANOTHER PILL while the card hangs from the bar:
        // it went elsewhere, and the card goes back now. (The card's own
        // leave does not cover it: the card came out UNDER a hand that did
        // not move — a click on the strip — so it was never entered, and
        // the hand going straight to the gear left it hanging, the gear's
        // readout drawn over its head; found in the rig, 2026-12-09.)
        let hover = self.options_hover;
        if hover != self.card.strip.last_hover {
            self.card.strip.last_hover = hover;
            let ours = matches!(
                hover,
                Some(PillId::Clipboard | PillId::ClipboardBox | PillId::CardStrip | PillId::CardMoment | PillId::CardLive)
            );
            if hover.is_some() && !ours && self.card_banner_open() {
                self.card_banner(false);
            }
        }
        // (The pill's long one rests under it, the same rect, and is listed
        // first: the hand on the round pill is often said to be on it.)
        let hand = matches!(self.options_hover, Some(PillId::Clipboard | PillId::ClipboardBox | PillId::CardStrip));
        let held = self.card_banner_open() && self.card_strip_allowed();
        let by_card = self.card.strip.by_card;
        self.card.strip.by_card = held && !hand;
        if held {
            self.card.strip.hid = self.card_banner_in_bar().is_some();
        }
        // THE CARD WENT AND NO HAND HOLDS THE STRIP: it was out only for the
        // card, so it goes with it — at once. Hidden under a card that stood
        // in the bar's row, it is simply shut (it would have shown whole for
        // the hold's length, then slid in: found in review, 2026-12-09).
        if by_card && !held && !hand && self.card.strip.reveal {
            // …unless the hand that put it back stands on the card's band —
            // the strip's own place: the strip is there under it when the
            // card has rolled up, and stays for as long as the hand does
            // (the gear's strip under the hand that shut its box). It waits
            // the hold for the bar to hear of the hand again.
            if self.card.strip.hid && self.card_hand_on_band() {
                self.schedule_card_strip_collapse(LEAVE_HOLD);
            } else if self.card.strip.hid {
                self.card_strip_shut_now();
            } else {
                self.schedule_card_strip_collapse(Duration::ZERO);
            }
            self.update_card_strip_symbol();
            return;
        }
        if (hand && self.card_strip_allowed()) || held {
            self.card.strip.hold_deadline = None;
            if !self.card.strip.reveal {
                self.card.strip.reveal = true;
                self.card.strip.last = None;
                self.measure_card_strip();
                self.schedule_card_strip_frame();
            }
        } else if self.card.strip.reveal {
            // The hold is for the hand crossing AIR (off the bar, a gap). On
            // another pill it has gone somewhere — the gear's readout comes
            // out over this stretch (Max, 2026-12-09: "si tengo expandidos los
            // botones de la card y me muevo hacia el gear, los íconos se
            // sobreponen por medio segundo") — and so does something else
            // taking the pill (a screenshot's preview, a dictation): away at
            // once.
            let now = self.options_hover.is_some() || !self.card_strip_allowed();
            let pending_later = self.card.strip.hold_deadline.is_some_and(|d| d > Instant::now());
            if now && (self.card.strip.hold_deadline.is_none() || pending_later) {
                self.schedule_card_strip_collapse(Duration::ZERO);
            } else if self.card.strip.hold_deadline.is_none() {
                self.schedule_card_strip_collapse(LEAVE_HOLD);
            }
        }
        self.update_card_strip_symbol();
    }

    /// Follow the hand over the symbols: the one it rests on [`OPEN_AFTER`]
    /// opens and lights; leaving the symbol, either way, closes it (the
    /// gear's rule, Max 2026-11-17).
    fn update_card_strip_symbol(&mut self) {
        let on = if self.options_hover == Some(PillId::CardStrip) {
            self.options_ptr.and_then(|(x, y)| self.card_strip_symbol_at(x, y))
        } else {
            None
        };
        if on == self.card.strip.sym.map(|(i, _)| i) {
            return;
        }
        let now = Instant::now();
        self.card.strip.sym = on.map(|i| (i, now));
        self.card.strip.opened = None;
        if let Some(i) = on {
            let _ = self.loop_handle.insert_source(Timer::from_duration(OPEN_AFTER), move |_, _, app: &mut App| {
                if app.card.strip.sym == Some((i, now)) {
                    app.card.strip.opened = Some(i);
                    app.schedule_card_strip_frame();
                }
                TimeoutAction::Drop
            });
        }
        self.schedule_card_strip_frame();
    }

    /// The card went from under a still hand on its band: the bar is told
    /// the hand is there, on the strip. If the bar does not hear the hand
    /// itself within the hold — it went from the card straight down into a
    /// window, never crossing the bar — the hand is taken off the bar, or
    /// the strip would stay out for a hand that is not there.
    pub(crate) fn card_strip_tell_hand(&mut self, at: (f32, f32)) {
        let now = Instant::now();
        self.card.strip.told = Some(now);
        self.options_ptr = Some(at);
        self.options_update_hover();
        self.card_strip_ask_hand(now);
    }

    /// Every hold while the bar has heard nothing: where the hand REALLY is
    /// (the compositor's cursor — a hand kept perfectly still sends nothing
    /// to anyone, and the strip went from under it half a second after the
    /// card: found in the rig, 2026-12-09). On the bar it is told again;
    /// off it, it is taken off.
    fn card_strip_ask_hand(&mut self, told: Instant) {
        let _ = self.loop_handle.insert_source(Timer::from_duration(LEAVE_HOLD), move |_, _, app: &mut App| {
            if app.card.strip.told != Some(told) {
                return TimeoutAction::Drop;
            }
            match crate::hypr::cursor_on_monitor().filter(|(_, y)| *y >= 0.0 && *y < app.options_bar_h()) {
                Some(at) => {
                    if app.options_ptr != Some(at) {
                        app.options_ptr = Some(at);
                        app.options_update_hover();
                    }
                    app.card_strip_ask_hand(told);
                }
                None => {
                    app.card.strip.told = None;
                    app.options_ptr = None;
                    app.options_update_hover();
                }
            }
            TimeoutAction::Drop
        });
    }

    /// The bar heard the pointer itself (it came onto the bar, or moved on
    /// it): whatever it was told is past.
    pub(crate) fn card_strip_heard_hand(&mut self) {
        self.card.strip.told = None;
    }

    /// Shut with no motion (it was out of sight).
    fn card_strip_shut_now(&mut self) {
        let st = &mut self.card.strip;
        st.hold_deadline = None;
        st.reveal = false;
        st.t = 0.0;
        st.g = [0.0; FEET];
        st.sym = None;
        st.opened = None;
        st.last = None;
        self.draw_options();
        self.sync_options_input();
    }

    fn schedule_card_strip_collapse(&mut self, delay: Duration) {
        let at = Instant::now() + delay;
        self.card.strip.hold_deadline = Some(at);
        let _ = self.loop_handle.insert_source(Timer::from_duration(delay), move |_, _, app: &mut App| {
            // Only the deadline this timer armed may act: a later hover
            // cleared it.
            if app.card.strip.hold_deadline == Some(at) {
                app.card.strip.hold_deadline = None;
                app.card.strip.reveal = false;
                app.card.strip.sym = None;
                app.card.strip.opened = None;
                app.card.strip.last = None;
                app.schedule_card_strip_frame();
                app.sync_options_input();
            }
            TimeoutAction::Drop
        });
    }

    fn schedule_card_strip_frame(&mut self) {
        self.schedule_tick(|a| (&mut a.card.strip.frame_pending, &mut a.card.strip.last), App::tick_card_strip);
    }

    /// One frame of the slide and of each slot's opening — the gear's
    /// tempos (`tick_stats`).
    fn tick_card_strip(&mut self) {
        let now = Instant::now();
        let dt = self.card.strip.last.map_or(0.0, |l| now.duration_since(l).as_secs_f32()).min(0.05);
        self.card.strip.last = Some(now);
        let target = if self.card.strip.reveal { 1.0 } else { 0.0 };
        let (t, mut moving) = ease_toward(self.card.strip.t, target, dt, MORPH_RATE, settle_t(self.card_strip_full_w()));
        self.card.strip.t = t;
        let ph = self.options_pill_h();
        for i in 0..FEET {
            let target = if self.card.strip.opened == Some(i) { 1.0 } else { 0.0 };
            let g = self.card.strip.g[i];
            let rate = if target > g { OPEN_RATE } else { CLOSE_RATE };
            let span = (self.card_strip_open_w(i) - ph).max(1.0);
            let (g, m) = ease_toward(g, target, dt, rate, settle_t(span));
            self.card.strip.g[i] = g;
            moving |= m;
        }
        // (The slots moved under a hand that did not: the symbol it is on
        // now is the one it rests on.)
        if moving {
            self.update_card_strip_symbol();
        }
        self.draw_options();
        if moving {
            self.schedule_card_strip_frame();
        } else {
            self.card.strip.last = None;
            if !self.card.strip.reveal {
                self.sync_options_input();
            }
        }
    }

    /// Measure each slot's name at the bar's type (the draw pass cannot:
    /// it holds `&self`).
    pub(crate) fn measure_card_strip(&mut self) {
        let words: Vec<String> = Foot::ALL.iter().map(|f| self.card_strip_says(*f)).collect();
        let px = VALUE_PX * self.options_scale();
        let Some(rd) = self.options_renderer.as_mut() else {
            return;
        };
        for (i, w) in words.iter().enumerate() {
            self.card.strip.words_w[i] = rd.measure_text(w, px, Some(NERD));
        }
        self.card.strip.words = words;
        self.card.strip.measured = true;
    }

    /// What a slot says open: its page's name — and MEMORY, on a window that
    /// works on a PROJECT, the project and how it stands (the card's pill
    /// said that on hover, Max's way of following a project at a glance;
    /// the gear's Wi-Fi says its network the same way).
    fn card_strip_says(&self, f: Foot) -> String {
        if f == Foot::Memory {
            if let Some(words) = self.card_project_words() {
                return if words.chars().count() > STATUS_CHARS {
                    let cut: String = words.chars().take(STATUS_CHARS - 1).collect();
                    format!("{}…", cut.trim_end())
                } else {
                    words
                };
            }
        }
        f.strip_name().to_owned()
    }

    /// A press on the strip: the card out under the bar on that slot's
    /// page; on the page it already shows, the card goes back.
    pub(crate) fn card_strip_click(&mut self) {
        let Some((x, _)) = self.options_ptr else {
            return;
        };
        if let Some(i) = self.card_strip_slot_at(x) {
            self.card_strip_go(i);
        }
    }

    /// `foot`'s page under the bar (a click on the card's pill's word about
    /// it: `moments.rs`).
    pub(super) fn card_strip_go_to(&mut self, foot: Foot) {
        if let Some(i) = Foot::ALL.iter().position(|f| *f == foot) {
            self.card_strip_go(i);
        }
    }

    /// The strip comes out with `foot`'s slot open: the hand took the pill
    /// back from a word about that page (the gear's readout comes out with
    /// its moment's slot open).
    pub(super) fn card_strip_open_slot(&mut self, foot: Foot) {
        if let Some(i) = Foot::ALL.iter().position(|f| *f == foot) {
            if !self.card.strip.measured {
                self.measure_card_strip();
            }
            self.card.strip.opened = Some(i);
            self.schedule_card_strip_frame();
        }
    }

    /// The slot's page, under the bar (`card strip <n>` without a pointer).
    fn card_strip_go(&mut self, i: usize) {
        let page = Foot::ALL[i].page();
        if self.card_strip_page() == Some(page) {
            self.card_banner(false);
            return;
        }
        if !self.card_banner_open() {
            self.card_banner(true);
        }
        if self.card.page != page {
            self.card_show(page);
        }
        self.update_card_strip_reveal();
        self.schedule_card_strip_frame();
    }

    /// The wheel on the strip: down brings the card out on the page under
    /// the hand, up puts it away (the gear's wheel, Max 2026-11-26).
    pub(crate) fn card_strip_axis(&mut self, value: f32) {
        if value.abs() < SCROLL_DEADZONE {
            return;
        }
        // (The gear's sign: the owner's natural scrolling read, the pull that
        // brings a box's contents up into view is the one that opens it.)
        let delta = if self.config.input.natural_scroll { value } else { -value };
        if delta > 0.0 {
            self.card_banner(false);
            return;
        }
        let at = self.options_ptr.and_then(|(x, _)| self.card_strip_slot_at(x));
        match at {
            Some(i) if self.card_strip_page() != Some(Foot::ALL[i].page()) => self.card_strip_go(i),
            Some(_) => {}
            None => self.card_banner(true),
        }
    }

    /// The strip, drawn by the bar's own pass over its pills (`options.rs`):
    /// its ground — one pill, the slot opening lighter as it opens (the
    /// gear's `push_stats_grounds`, its box shut) — and its symbols and the
    /// open slot's name, IN THE SAME PLACE: a strip something took off the
    /// bar (`clear_under`: the gear's readout coming out over it, the card
    /// hung in the bar's row, the capture tool's pills) or a bar not showing
    /// it (the overview, a full screen) draws nothing at all. Its words were
    /// drawn apart at first, after every pill, and stayed on the bar over
    /// the gear's readout for as long as the strip took to fold.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_card_strip(
        &self,
        scene: &mut Scene,
        rect: Rect,
        bright: bool,
        a: f32,
        shadow_a: f32,
        rest_wash: [f32; 4],
    ) {
        let radius = rect.h / 2.0;
        push_neumorph(scene, rect, radius, bright, shadow_a);
        scene.rects.push(RectInst {
            rect,
            radius,
            color: [rest_wash[0], rest_wash[1], rest_wash[2], rest_wash[3] * a],
            glass: 0.0,
            border: 0.0,
        });
        let wash = stats_lit_wash(bright);
        let slots = self.card_strip_slots(rect);
        for (p, g) in slots.iter().zip(self.card.strip.g.iter()) {
            if *g > 0.001 {
                scene.rects.push(RectInst {
                    rect: *p,
                    radius: p.h / 2.0,
                    color: [wash[0], wash[1], wash[2], wash[3] * a * g.clamp(0.0, 1.0)],
                    glass: 0.0,
                    border: 0.0,
                });
            }
        }
        // The symbols come in on the BACK half of the slide, as the gear's.
        let a = a * ((self.card.strip.t - 0.5) / 0.5).clamp(0.0, 1.0);
        if a < 0.01 {
            return;
        }
        let s = self.options_scale();
        let ink = self.options_text_color();
        let band_h = self.options_pill_h();
        let font = VALUE_PX * s;
        let line = LINE_PX * s;
        let ty = rect.y + (band_h - line) / 2.0;
        let half = self.card_strip_slot_w() / 2.0;
        let showing = self.card_strip_page();
        for (i, (p, f)) in slots.iter().zip(Foot::ALL.iter()).enumerate() {
            let (glyph, scale, ink_w) = f.strip_icon();
            let a = match showing {
                Some(page) if page != f.page() => a * AWAY,
                _ => a,
            };
            let icon_px = ICON_PX * scale * s;
            let c = p.x + half;
            scene.labels.push(Label {
                text: glyph.to_owned(),
                pos: (c, rect.y + (band_h - icon_px * 1.2) / 2.0),
                max_w: icon_px * 2.0,
                font_px: icon_px,
                line_px: icon_px * 1.2,
                centered: true,
                dim: false,
                cache: false,
                family: Some(NERD),
                color: Some([ink[0], ink[1], ink[2], ink[3] * a]),
                clip: Some(rect),
            });
            let g = self.card.strip.g[i];
            if g > 0.001 {
                let text = self.card.strip.words.get(i).cloned().unwrap_or_else(|| f.strip_name().to_owned());
                scene.labels.push(Label {
                    text,
                    pos: (c + words_off(ICON_PX * ink_w * s, s), ty),
                    max_w: self.card.strip.words_w[i] + 1.0,
                    font_px: font,
                    line_px: line,
                    centered: false,
                    dim: false,
                    cache: false,
                    family: Some(NERD),
                    color: Some([ink[0], ink[1], ink[2], ink[3] * a * g]),
                    clip: Some(*p),
                });
            }
        }
    }

    /// `card strip [out|in|<n>|rest <n>]`: the strip without a pointer, for
    /// the rig — out, in, slot n's page under the bar, slot n opened as a
    /// resting hand would. Says how it stands.
    pub(crate) fn card_strip_verb(&mut self, rest: &str) -> String {
        let mut words = rest.split_whitespace();
        match (words.next(), words.next().and_then(|n| n.parse::<usize>().ok())) {
            (Some("out"), _) => {
                self.card.strip.hold_deadline = None;
                self.card.strip.reveal = true;
                self.card.strip.last = None;
                self.measure_card_strip();
                self.schedule_card_strip_frame();
            }
            (Some("in"), _) => {
                self.card.strip.opened = None;
                self.schedule_card_strip_collapse(Duration::ZERO);
            }
            (Some("rest"), Some(n)) if n < FEET => {
                self.card.strip.opened = Some(n);
                self.schedule_card_strip_frame();
            }
            (Some(n), _) => {
                if let Ok(n) = n.parse::<usize>() {
                    if n < FEET {
                        self.card_strip_go(n);
                    }
                }
            }
            (None, _) => {}
        }
        let st = &self.card.strip;
        format!(
            "reveal={} t={:.2} opened={:?} page={:?} geom={:?}",
            st.reveal,
            st.t,
            st.opened,
            self.card_strip_page(),
            self.card_strip_geom()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_of_the_head_has_a_slot_with_a_name_and_its_page() {
        let mut pages = Vec::new();
        for f in Foot::ALL {
            let (glyph, scale, ink) = f.strip_icon();
            assert!(!glyph.is_empty() && scale > 0.5 && scale < 1.5 && ink > 0.2 && ink < 1.0, "{f:?}");
            assert!(!f.strip_name().is_empty(), "{f:?}");
            pages.push(f.page());
        }
        pages.dedup();
        assert_eq!(pages.len(), FEET, "one slot a page");
    }
}

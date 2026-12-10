//! THE CARD'S HEAD IS THE STRIP (Max, 2026-12-09: *"ahora hacé que la
//! cabecera de la tarjeta sea la tira"*): the band at the card's top
//! (`view::Band`) behaves as the bar's strip of the same buttons
//! (`strip.rs`) and the gear's readout it copies (`stats.rs`) — a symbol
//! rested on [`OPEN_AFTER`] opens its slot to the right with the page's
//! name and lights it, at the standard tempo; leaving the symbol, either
//! way, closes it at the quick one. A press anywhere on a slot is that
//! button's (`Card::hit` → `Hover::Foot`).
//!
//! This is the band's state on the loop and its measures: the bar's pill
//! and scale as the bar has them now (a card hung from the bar stands on
//! the strip's place, its symbols on the strip's), and each slot's width
//! as it opens.

use std::time::Instant;

use calloop::timer::{TimeoutAction, Timer};

use super::view::{band_symbol_at, Band, Foot, BAND_ROW, FEET};
use crate::animation::{ease_toward, lerp, settle_t};
use crate::options::NERD;
use crate::stats::{words_off, CLOSE_RATE, ICON_PX, OPEN_AFTER, OPEN_RATE, READING_PAD, VALUE_PX};
use crate::App;

/// The band's state: where the hand rests, what is open, how far.
#[derive(Debug, Default)]
pub(crate) struct BandState {
    /// The measures it was last laid out with (`Card::hit` reads them).
    pub(crate) geom: Band,
    /// The slot whose SYMBOL the hand is on, and since when.
    sym: Option<(usize, Instant)>,
    /// The slot rested on long enough: open (or opening).
    opened: Option<usize>,
    /// How far each slot is open, 0 (its symbol) → 1 (its name out).
    pub(crate) g: [f32; FEET],
    /// What each slot says open, and how wide that is.
    pub(crate) words: Vec<String>,
    pub(crate) words_w: [f32; FEET],
    measured: bool,
    last: Option<Instant>,
    frame_pending: bool,
}

impl App {
    /// The band's measures now: the bar's pill and scale (at most the
    /// band's row: a bar zoomed past its design size does not swell the
    /// card's head), each slot as far open as it is.
    pub(crate) fn card_band_geom(&self) -> Band {
        let mut ph = self.options_pill_h();
        let mut s = self.options_scale();
        if ph > BAND_ROW {
            s *= BAND_ROW / ph;
            ph = BAND_ROW;
        }
        let st = &self.card.band;
        let mut band = Band { ph, s, w: [0.0; FEET] };
        let slot = band.slot_w();
        for (i, f) in Foot::ALL.iter().enumerate() {
            let words = if st.measured { st.words_w[i] } else { 0.0 };
            let ink = ICON_PX * f.strip_icon().2 * s;
            let open = (slot / 2.0 + words_off(ink, s) + words + READING_PAD * s).max(slot);
            band.w[i] = lerp(slot, open, st.g[i].clamp(0.0, 1.0));
        }
        band
    }

    /// Lay the band out for this frame (the draw calls it; the hit test
    /// reads what it left).
    pub(crate) fn card_band_lay_out(&mut self) {
        self.card.band.geom = self.card_band_geom();
    }

    /// Follow the hand over the band's symbols (every move on the card and
    /// its leave call this).
    pub(crate) fn update_card_band_symbol(&mut self) {
        let on = match (self.card.ptr, self.card.vrect()) {
            (Some(p), Some(rect)) if self.card.drag.is_none() && self.card.press.is_none() => {
                band_symbol_at(rect, &self.card.band.geom, self.card.inside(p))
            }
            _ => None,
        };
        if on == self.card.band.sym.map(|(i, _)| i) {
            return;
        }
        let now = Instant::now();
        self.card.band.sym = on.map(|i| (i, now));
        self.card.band.opened = None;
        if let Some(i) = on {
            if !self.card.band.measured {
                self.measure_card_band();
            }
            let _ = self.loop_handle.insert_source(Timer::from_duration(OPEN_AFTER), move |_, _, app: &mut App| {
                if app.card.band.sym == Some((i, now)) {
                    app.card.band.opened = Some(i);
                    app.schedule_card_band_frame();
                }
                TimeoutAction::Drop
            });
        }
        self.schedule_card_band_frame();
    }

    /// Whether the hand is on the card's band (its row at the card's top).
    pub(crate) fn card_hand_on_band(&self) -> bool {
        match (self.card.ptr, self.card.vrect()) {
            (Some(p), Some(rect)) => {
                let (x, y) = self.card.inside(p);
                x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + BAND_ROW
            }
            _ => false,
        }
    }

    /// The band shut, with no motion (the card went, or turned to another
    /// window).
    pub(crate) fn card_band_shut(&mut self) {
        let st = &mut self.card.band;
        st.sym = None;
        st.opened = None;
        st.g = [0.0; FEET];
        st.last = None;
        // (Measured again at the next rest: the shell's language may have
        // changed since.)
        st.measured = false;
    }

    fn schedule_card_band_frame(&mut self) {
        self.schedule_tick(|a| (&mut a.card.band.frame_pending, &mut a.card.band.last), App::tick_card_band);
    }

    /// One frame of the slots opening and closing — the strip's tempos.
    fn tick_card_band(&mut self) {
        let now = Instant::now();
        let dt = self.card.band.last.map_or(0.0, |l| now.duration_since(l).as_secs_f32()).min(0.05);
        self.card.band.last = Some(now);
        let geom = self.card_band_geom();
        let slot = geom.slot_w();
        let mut moving = false;
        for i in 0..FEET {
            let target = if self.card.band.opened == Some(i) { 1.0 } else { 0.0 };
            let g = self.card.band.g[i];
            let rate = if target > g { OPEN_RATE } else { CLOSE_RATE };
            // (The span the settle is measured on: what the slot grows by.)
            let ink = ICON_PX * Foot::ALL[i].strip_icon().2 * geom.s;
            let open =
                (slot / 2.0 + words_off(ink, geom.s) + self.card.band.words_w[i] + READING_PAD * geom.s).max(slot);
            let (g, m) = ease_toward(g, target, dt, rate, settle_t((open - slot).max(1.0)));
            self.card.band.g[i] = g;
            moving |= m;
        }
        self.card_band_lay_out();
        // (The slots moved under a hand that did not: the symbol it is on
        // now is the one it rests on.)
        if moving {
            self.update_card_band_symbol();
        }
        self.request_card_draw();
        if moving {
            self.schedule_card_band_frame();
        } else {
            self.card.band.last = None;
        }
    }

    /// Measure what each slot says open, at the bar's type (the card's
    /// draw cannot: it holds `&self`). The page's name, in the shell's
    /// language.
    pub(crate) fn measure_card_band(&mut self) {
        let words: Vec<String> = Foot::ALL.iter().map(|f| f.strip_name().to_owned()).collect();
        let px = VALUE_PX * self.card_band_geom().s;
        let Some(rd) = self.options_renderer.as_mut() else {
            return;
        };
        for (i, w) in words.iter().enumerate() {
            self.card.band.words_w[i] = rd.measure_text(w, px, Some(NERD));
        }
        self.card.band.words = words;
        self.card.band.measured = true;
    }
}

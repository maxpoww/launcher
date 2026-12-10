//! THE CARD'S MOMENTS (Max, 2026-12-10: *"ahora quiero más interacción en
//! la píldora, usando el mismo look que los pills interactivos del gear…
//! cuando se saca un screenshot, se copia algo al clipboard, se graba algo o
//! se pasa algo de voice to text. todo esto quiero que sean pills, que la
//! píldora madre 'mute', etc. la idea es unificar el look and feel"*).
//!
//! The card's pill does for what happens to it what the gear's does for its
//! moments (`moments.rs`), with the same parts — the body, the glide, the
//! type, the grounds, the measures: the card's symbol shrinks away as the
//! moment's grows into its place, and the body stretches open to its words
//! (one motion); folding is the same backwards. One body at a time: what
//! outranks takes it, CHANGING IN PLACE (the old symbol and words out, the
//! new in, the body to its new length) — never two pictures swapped.
//!
//! WHAT IT BECOMES, by rank:
//! - a DICTATION (`dictate.rs`): the microphone and "Listening…" while the
//!   key is down, the ground breathing as the round pill did; "Writing what
//!   you said…" with the half ring turning round the symbol while it is
//!   written out; what went wrong, in the warning's ground. A click cancels.
//! - the Print key HELD (`capture_shot.rs`): the record dot and "Keep
//!   holding to record the screen", the pill filling as a key's level does
//!   in the gear's.
//! - a SCREENSHOT's preview: the shot small in the symbol's place,
//!   "Screenshot" and a × at its end. A click opens the editor, the × throws
//!   the shot away; the hand on it stops its time and hangs the shot bigger
//!   under it, the body growing down into the box. (It was the long pill's,
//!   slid out beside the card's: now it is the card's pill itself.)
//! - a RECORDING begun: the dot red (the dot only: the alarm's ground is for
//!   what failed) and "Recording the screen" — then, as a
//!   gear's live pill does, the body TURNS INTO ITS PILL and sets off to its
//!   place right of the card's (the card reborn behind it, its edge on the
//!   pill's): the dot — recording red — and the time it has run, the pill
//!   breathing red as the power pill does once the power key is pressed. Resting on it opens "· Stop",
//!   and a click stops it. It says its end in place — "Saved" (a click opens
//!   the folder), or that it could not be kept — and comes home into the
//!   card's pill the same way backwards. (It was a task on the task pill and
//!   a notification at its end.)
//! - something COPIED: the clipboard's symbol and "Copied · what"; a click
//!   brings the card out on its clipboard page. (It was a beat of the pill.)
//!   What looks like a secret (one long word of mixed kinds of characters)
//!   and anything copied while the screen is recorded say only "Copied"; a
//!   copy made from the bar (its copy-link pill) waits for the hand to
//!   leave it — §2, the still bar — and is dropped if it waited 5 s.
//!
//! THE HAND. The card's circle is the card's: on it, a copy's or a
//! recording's word gives way at once and the strip comes out with that
//! page's slot open (the gear's handover) — a dictation, the held key and a screenshot keep
//! the whole pill, as they did. On a moment's words its time stands still.
//! A word arriving while the strip is out, or over a full screen, is not
//! said (the hand has the pill; nothing calls the bar for it).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};

use super::dictate::Show;
use super::view::Foot;
use crate::animation::{ease_toward, lerp, lerp4, settle_t, Glide, MORPH_RATE};
use crate::capture_shot::preview_left;
use crate::content::{IconInst, Rect, RectInst, Scene};
use crate::i18n::tr;
use crate::moments::{back, front, Look, G_WARN, HOME_AFTER, FLY_AFTER, MORPH_SIZE, WORDS_HALF};
use crate::options::{push_neumorph, PillId, GLYPH_CARD, NERD, PILL_MARGIN_Y};
use crate::stats::{
    words_off, Signal, CLOSE_RATE, ICON_PX, OPEN_AFTER, OPEN_RATE, READING_GAP, READING_PAD,
    SLOT_AIR, VALUE_PX,
};
use crate::App;

/// How long each word stays out by itself (its time stands under the hand).
const COPIED_FOR: Duration = Duration::from_millis(2200);
const RECORDING_FOR: Duration = Duration::from_millis(1800);
const FAILED_FOR: Duration = Duration::from_millis(3500);
/// A recording's end, said in place on its pill.
const END_SAID: Duration = Duration::from_millis(2600);
/// What was copied is cut to this many letters (the bar's type is
/// monospaced: about 200 px at the bar's design size).
const COPY_CHARS: usize = 26;
/// A word that waited for the hand to leave the bar this long is dropped,
/// never said late (the gear's `STALE`).
const STALE: Duration = Duration::from_secs(5);

/// The record dot (fa-circle, the card's Captures page's), the camera (a
/// preview whose picture is not in yet), the tick of a film kept, and the
/// microphone struck through (a dictation gone wrong).
const G_REC: &str = "\u{f111}";
const G_SHOT: &str = "\u{f030}";
const G_SAVED: &str = "\u{f00c}";
const G_MIC_OFF: &str = "\u{f036d}";
/// The dot is a solid disc: smaller than an outline symbol to weigh as much.
const REC_SCALE: f32 = 0.62;
/// …and RECORDING RED, whatever the palette (Max, 2026-12-10: *"it needs to
/// be more red"* — on Morandi the palette's red, mixed into the ink as every
/// reading's colour is, read pale): the universal sign of a recording, at
/// full strength. sRGB, as the bar's words are. (What FAILED keeps the
/// palette's red: THE STANDARD D7.)
const REC_RED: [f32; 3] = [1.0, 0.231, 0.188];
const REC_INK: f32 = 0.86;

/// The half ring round the symbol while a dictation is written out: turns a
/// second, and how much of the circle it is (radians).
const RING_TURNS: f32 = 1.1;
const RING_ARC: f32 = std::f32::consts::PI * 1.1;
/// …and the ground's breath while it listens: one in this many seconds.
const BREATH_PERIOD: f32 = 1.8;

/// What the card's pill can turn into, by rank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Said {
    Dictation,
    /// The Print key held: the sign filling toward a recording.
    Hold,
    Shot,
    Recording,
    /// A recording that could not start.
    Failed,
    Copied,
}

impl Said {
    /// The ones the hand on the card's circle takes the pill back from.
    fn yields(self) -> bool {
        matches!(self, Said::Copied | Said::Recording | Said::Failed)
    }

    /// The ones that follow the hand at once (a key held): the plain
    /// approach, not the glide's gentle start.
    fn keyed(self) -> bool {
        matches!(self, Said::Dictation | Said::Hold)
    }

    /// The page it is about, for its click and the handover.
    fn foot(self) -> Foot {
        match self {
            Said::Copied => Foot::Clipboard,
            Said::Dictation => Foot::Talk,
            Said::Hold | Said::Shot | Said::Recording | Said::Failed => Foot::Captures,
        }
    }
}

/// A word with a time of its own (a copy, a recording begun or failed).
#[derive(Debug)]
struct Note {
    said: Said,
    look: Look,
    left: Duration,
    looked: Instant,
}

/// The recording's pill beside the card's.
#[derive(Debug)]
struct RecPill {
    look: Look,
    /// Since when it stands: its breath counts from there.
    born: Instant,
    /// Stopped: its file is being closed.
    saving: bool,
    /// Over: kept (its folder) or not.
    end: Option<Option<PathBuf>>,
    said_until: Option<Instant>,
    /// Its room beside the card, 0 → 1, and whether it is wanted there.
    q: Glide,
    on: bool,
    flight: Option<Flight>,
    /// Its words open under a resting hand (`g`), or saying its end (`sh`).
    g: f32,
    open: bool,
    sh: f32,
    rest: Option<Instant>,
    short_w: f32,
    long_w: f32,
    measured: (String, String),
}

/// The pill on its way out of the card's or back into it (the gear's).
#[derive(Debug)]
struct Flight {
    home: bool,
    x0: f32,
    w0: f32,
    c0: f32,
    was: Look,
    was_w: f32,
    m: Glide,
    f: Glide,
}

/// The card's pill and what it is saying.
#[derive(Debug, Default)]
pub(crate) struct CardMoments {
    note: Option<Note>,
    /// What the pill shows (kept while it folds), how far the card's symbol
    /// has turned into its own (`p`) and the body is open to its words (`g`).
    shown: Option<(Said, Look)>,
    leaving: bool,
    p: Glide,
    g: Glide,
    /// What it showed before, while it changes into `shown` (`m` 0 → 1).
    was: Option<Look>,
    was_w: f32,
    m: Glide,
    words_w: f32,
    measured: String,
    /// A screenshot's small picture, kept while its pill folds (its
    /// preview is gone by then: it would turn into the camera).
    thumb: Option<u32>,
    live: Option<RecPill>,
    /// A word that came while the hand was on the bar: it waits for the
    /// hand to leave (the gear's §2), and is dropped once [`STALE`].
    waiting: Option<(Said, Look, Duration, Instant)>,
    last: Option<Instant>,
    frame_pending: bool,
    /// When the next wake is due (a sooner one replaces it).
    wake_at: Option<Instant>,
}

/// The ground a look stands on: a recording's red is its dot's, never its
/// pill's — the alarm's ground is for what failed (THE STANDARD D7).
fn ground(l: &Look) -> Look {
    let mut g = l.clone();
    if g.glyph == G_REC {
        g.signal = None;
    }
    g
}

/// Whether a copied line looks like a secret (a password, a key, a token):
/// one word, long enough, of mixed kinds of characters, and no address.
fn looks_secret(preview: &str) -> bool {
    let t = preview.trim();
    if t.chars().count() < 8 || t.split_whitespace().nth(1).is_some() || t.contains("://") {
        return false;
    }
    let kinds = [
        t.chars().any(|c| c.is_lowercase()),
        t.chars().any(|c| c.is_uppercase()),
        t.chars().any(|c| c.is_ascii_digit()),
        t.chars().any(|c| !c.is_alphanumeric()),
    ];
    kinds.iter().filter(|k| **k).count() >= 3
}

fn look(glyph: &'static str, scale: f32, ink: f32, signal: Option<Signal>, words: String) -> Look {
    Look { glyph, scale, ink, signal, beat: false, rank: 0, short: String::new(), words, level: None }
}

/// What was copied, cut for the pill.
fn copy_words(preview: &str) -> String {
    let one: String = preview.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = one.chars().take(COPY_CHARS).collect();
    let what = if one.chars().count() > COPY_CHARS { format!("{}…", cut.trim_end()) } else { cut };
    if what.is_empty() {
        tr("Copied").to_owned()
    } else {
        format!("{} · {what}", tr("Copied"))
    }
}

impl App {
    // --- what happened ------------------------------------------------------------

    /// What the card's pill is to be now, by rank (`None`: the card's own).
    fn card_moment_wanted(&self) -> Option<(Said, Look)> {
        // (A picture is being taken: nothing of ours on the screen.)
        if self.capture_long_shut() {
            return None;
        }
        if let Some(show) = self.card.dictate_show.as_ref() {
            let (mic, scale, ink) = Foot::Talk.strip_icon();
            let l = match show {
                Show::Listening(_) => look(mic, scale, ink, None, tr("Listening…").to_owned()),
                Show::Writing(..) => look(mic, scale, ink, None, tr("Writing what you said…").to_owned()),
                Show::Said(why, _) => look(G_MIC_OFF, scale, ink, Some(Signal::Yellow), (*why).to_owned()),
            };
            return Some((Said::Dictation, l));
        }
        if let Some(level) = self.capture_hold_sign() {
            let mut l = look(G_REC, REC_SCALE, REC_INK, None, tr("Keep holding to record the screen").to_owned());
            l.level = Some(level);
            return Some((Said::Hold, l));
        }
        if self.capture_preview_out() {
            return Some((Said::Shot, look(G_SHOT, 1.0, 0.65, None, tr("Screenshot").to_owned())));
        }
        self.card.moments.note.as_ref().map(|n| (n.said, n.look.clone()))
    }

    /// Something the pill shows changed (a dictation, the key, a preview):
    /// look again. `at_once`: what goes, goes with no easing (a picture is
    /// about to be taken).
    pub(crate) fn card_moments_changed(&mut self, at_once: bool) {
        if at_once && self.card_moment_wanted().is_none() {
            let st = &mut self.card.moments;
            st.shown = None;
            st.leaving = false;
            st.p = Glide::at(0.0);
            st.g = Glide::at(0.0);
            st.was = None;
            self.sync_options_input();
            self.draw_options();
            return;
        }
        self.schedule_card_moments_frame();
    }

    /// Whether a word may be said now: not over a full screen, not while
    /// the hand has the pill (its strip out) or the card hangs from it.
    fn card_note_may(&self) -> bool {
        !self.options_hidden && !self.card_strip_out() && !self.card_banner_open()
    }

    fn card_note(&mut self, said: Said, l: Look, hold: Duration) {
        self.card.moments.note = Some(Note { said, look: l, left: hold, looked: Instant::now() });
        self.schedule_card_moments_frame();
    }

    /// Something was copied (`clipboard.rs`).
    pub(crate) fn card_moment_copied(&mut self, preview: &str, image: bool) {
        // (The screenshot's own picture on the clipboard: its preview says it.)
        if image && (self.capture_preview_out() || self.capture_shot_pending()) {
            return;
        }
        if !self.card_note_may() {
            return;
        }
        // (What was copied is not written on the bar when it looks like a
        // secret — a password, a key — nor while the screen is being
        // recorded: the film would keep it.)
        let words = if self.recording.is_some() || looks_secret(preview) {
            tr("Copied").to_owned()
        } else {
            copy_words(preview)
        };
        let (glyph, scale, ink) = Foot::Clipboard.strip_icon();
        let l = look(glyph, scale, ink, None, words);
        // (§2 THE STILL BAR: a copy made from the bar — its copy-link pill —
        // is not said under the hand; it waits for the hand to leave.)
        if self.options_ptr_on_bar() {
            self.card.moments.waiting = Some((Said::Copied, l, COPIED_FOR, Instant::now()));
            return;
        }
        self.card_note(Said::Copied, l, COPIED_FOR);
    }

    /// A recording began (`record.rs`): said, then its pill.
    pub(crate) fn card_moment_recording(&mut self) {
        if self.card_note_may() {
            let l = look(G_REC, REC_SCALE, REC_INK, Some(Signal::Red), tr("Recording the screen").to_owned());
            self.card_note(Said::Recording, l, RECORDING_FOR);
        } else {
            self.schedule_card_moments_frame();
        }
    }

    /// The screen could not be recorded.
    pub(crate) fn card_moment_record_failed(&mut self) {
        let l = look(G_WARN, 1.0, 0.6, Some(Signal::Red), tr("The screen could not be recorded").to_owned());
        self.card_note(Said::Failed, l, FAILED_FOR);
    }

    /// The recording was stopped: its file is being closed.
    pub(crate) fn card_live_saving(&mut self) {
        self.card_live_stand();
        if let Some(lp) = self.card.moments.live.as_mut() {
            lp.saving = true;
        }
        self.schedule_card_moments_frame();
    }

    /// The recording is over: kept in `folder`, or not.
    pub(crate) fn card_live_end(&mut self, folder: Option<PathBuf>) {
        self.card_live_stand();
        if let Some(lp) = self.card.moments.live.as_mut() {
            lp.saving = false;
            lp.end = Some(folder);
            lp.said_until = Some(Instant::now() + END_SAID);
        }
        self.schedule_card_moments_frame();
    }

    /// Whether the recording's pill breathes now: standing, recording.
    fn card_live_breathes(&self) -> bool {
        self.card.moments.live.as_ref().is_some_and(|lp| {
            lp.end.is_none() && !lp.saving && lp.flight.is_none() && lp.q.pos > 0.01 && !crate::animation::reduce_motion()
        })
    }

    /// Whether the recording's pill still says its film is being saved.
    pub(crate) fn card_live_saving_still(&self) -> bool {
        self.card.moments.live.as_ref().is_some_and(|lp| lp.saving && lp.end.is_none())
    }

    /// Once a second while it records: its time on its pill.
    pub(crate) fn card_live_tick(&mut self) {
        self.schedule_card_moments_frame();
    }

    /// The recording's pill there by itself, if it is not (it grows from a
    /// dot in its place): its word was not said, or is still being said.
    fn card_live_stand(&mut self) {
        if self.card.moments.live.is_none() {
            let l = self.card_live_look_running();
            let st = &mut self.card.moments;
            if st.note.as_ref().is_some_and(|n| n.said == Said::Recording) {
                st.note = None;
            }
            st.live = Some(RecPill::new(l));
        }
    }

    fn card_live_look_running(&self) -> Look {
        let clock = crate::record::running_clock().unwrap_or_else(|| crate::record::clock(0));
        let mut l = look(G_REC, REC_SCALE, REC_INK, Some(Signal::Red), format!("{clock} · {}", tr("Stop")));
        l.short = clock;
        l
    }

    fn card_live_look(&self, lp: &RecPill) -> Look {
        // (Its end keeps the time it ran as its figure: the pill keeps its
        // length — what stands after it does not jump under the hand that
        // just stopped it.)
        let ended = |mut l: Look| {
            l.short = lp.look.short.clone();
            l
        };
        match &lp.end {
            Some(Some(_)) => ended(look(G_SAVED, 1.0, 0.7, Some(Signal::Green), tr("Saved").to_owned())),
            Some(None) => {
                ended(look(G_WARN, 1.0, 0.6, Some(Signal::Red), tr("The screen could not be recorded").to_owned()))
            }
            None if lp.saving => {
                let mut l = lp.look.clone();
                l.words = tr("Saving…").to_owned();
                l
            }
            None => self.card_live_look_running(),
        }
    }

    // --- the hand -------------------------------------------------------------------

    /// The bar's hover changed (`update_clip_reveal` calls this first): the
    /// card's circle takes the pill back from a copy's or a recording's
    /// word, the hand on the words holds them, the recording's pill opens on
    /// rest.
    pub(crate) fn card_moments_on_hover(&mut self) {
        let hover = self.options_hover;
        // (The long pill rests under the round one, the same rect, listed
        // first: the hand on the circle is often said to be on it.)
        if matches!(hover, Some(PillId::Clipboard | PillId::ClipboardBox)) {
            let st = &self.card.moments;
            let taken = st.note.as_ref().filter(|n| n.said.yields()).map(|n| n.said);
            let showing = st.shown.as_ref().is_some_and(|(s, _)| Some(*s) == taken);
            if let (Some(said), true) = (taken, showing) {
                tracing::info!("card moments: the card under the hand, its strip out");
                self.card.moments.note = None;
                self.card_moment_gone_now();
                self.card_strip_open_slot(said.foot());
            } else if st.leaving {
                // (One already folding: gone at once too, or it would fold
                // under the strip coming out.)
                self.card_moment_gone_now();
            }
        }
        let on_live = hover == Some(PillId::CardLive);
        if let Some(lp) = self.card.moments.live.as_mut() {
            if on_live != lp.rest.is_some() {
                let now = Instant::now();
                lp.rest = on_live.then_some(now);
                lp.open = false;
                if on_live {
                    let _ = self.loop_handle.insert_source(Timer::from_duration(OPEN_AFTER), move |_, _, app: &mut App| {
                        if let Some(lp) = app.card.moments.live.as_mut().filter(|lp| lp.rest == Some(now)) {
                            lp.open = true;
                            app.schedule_card_moments_frame();
                        }
                        TimeoutAction::Drop
                    });
                }
            }
        }
        let st = &self.card.moments;
        if st.shown.is_some() || st.live.is_some() || st.note.is_some() || st.waiting.is_some() {
            self.schedule_card_moments_frame();
        }
    }

    /// The hand on the moment's words.
    fn card_moment_hand(&self) -> bool {
        self.options_hover == Some(PillId::CardMoment)
    }

    /// A click on the moment's words: what it is about.
    pub(crate) fn card_moment_click(&mut self) {
        let Some(said) = self.card.moments.shown.as_ref().map(|(s, _)| *s) else {
            return;
        };
        match said {
            Said::Dictation => {
                self.dictate_cancel();
            }
            Said::Hold => {}
            Said::Shot => {
                if self.card_moment_on_close() {
                    self.capture_preview_close();
                } else {
                    self.capture_edit();
                }
            }
            Said::Copied | Said::Recording | Said::Failed => {
                self.card.moments.note = None;
                self.card_moment_gone_now();
                self.card_strip_go_to(said.foot());
            }
        }
        self.schedule_card_moments_frame();
    }

    /// The pill is the card's again AT ONCE: the strip (and the card) come
    /// out of it over the same stretch, and a word folding under them would
    /// show through their symbols — labels are drawn in one late pass.
    fn card_moment_gone_now(&mut self) {
        let st = &mut self.card.moments;
        st.shown = None;
        st.leaving = false;
        st.was = None;
        st.p = Glide::at(0.0);
        st.g = Glide::at(0.0);
        self.sync_options_input();
        self.draw_options();
    }

    /// Whether the hand is on a screenshot's × (the row's last square).
    pub(crate) fn card_moment_on_close(&self) -> bool {
        let Some(body) = self.card_moment_body() else {
            return false;
        };
        let ph = self.options_pill_h();
        self.options_ptr.is_some_and(|(x, y)| x >= body.x + body.w - ph * 1.2 && y <= body.y + ph)
    }

    /// A click on the recording's pill: stop it; said kept, its folder.
    pub(crate) fn card_live_click(&mut self) {
        let Some(lp) = self.card.moments.live.as_ref() else {
            return;
        };
        match (&lp.end, lp.saving) {
            (None, false) => {
                self.record_command("stop");
            }
            (Some(Some(folder)), _) => {
                let folder = folder.clone();
                tracing::info!("card moments: opening {}", folder.display());
                self.filer_open(folder);
                if let Some(lp) = self.card.moments.live.as_mut() {
                    lp.said_until = Some(Instant::now());
                }
            }
            (Some(None), _) => {
                if let Some(lp) = self.card.moments.live.as_mut() {
                    lp.said_until = Some(Instant::now());
                }
            }
            (None, true) => {}
        }
        self.schedule_card_moments_frame();
    }

    // --- each frame -------------------------------------------------------------------

    fn schedule_card_moments_frame(&mut self) {
        self.schedule_tick(|a| (&mut a.card.moments.frame_pending, &mut a.card.moments.last), App::tick_card_moments);
    }

    fn tick_card_moments(&mut self) {
        let now = Instant::now();
        let dt = self.card.moments.last.map_or(0.0, |l| now.duration_since(l).as_secs_f32().min(0.05));
        self.card.moments.last = Some(now);
        self.card_moments_logic(now);
        let ph = self.options_pill_h();
        let snap = settle_t(ph * 4.0);
        let mut moving = false;
        {
            let st = &mut self.card.moments;
            let keyed = st.shown.as_ref().is_some_and(|(s, _)| s.keyed());
            let (tp, tg) = if st.leaving {
                (if st.g.pos < 0.45 { 0.0 } else { 1.0 }, 0.0)
            } else if st.shown.is_some() {
                (1.0, if st.p.pos < 0.3 { 0.0 } else { 1.0 })
            } else {
                (0.0, 0.0)
            };
            for (v, t) in [(&mut st.p, tp), (&mut st.g, tg), (&mut st.m, 1.0)] {
                if keyed {
                    let (pos, mv) = ease_toward(v.pos, t, dt, MORPH_RATE, snap);
                    *v = Glide::at(pos);
                    moving |= mv;
                } else {
                    moving |= v.step(t, dt, MORPH_RATE, snap);
                }
            }
            if st.m.rests_on(1.0) {
                st.was = None;
            }
            if st.leaving && st.p.pos < 0.02 && st.g.pos < 0.03 {
                st.shown = None;
                st.leaving = false;
                st.was = None;
                st.p = Glide::at(0.0);
                st.g = Glide::at(0.0);
            }
            if let Some(lp) = st.live.as_mut() {
                if !lp.flight.as_ref().is_some_and(|f| f.home) {
                    moving |= lp.q.step(f32::from(u8::from(lp.on)), dt, MORPH_RATE, snap);
                }
                let tg = f32::from(u8::from(lp.open));
                let (g, m2) = ease_toward(lp.g, tg, dt, if tg > lp.g { OPEN_RATE } else { CLOSE_RATE }, snap);
                let ts = f32::from(u8::from(lp.said_until.is_some()));
                let (sh, m3) = ease_toward(lp.sh, ts, dt, if ts > lp.sh { OPEN_RATE } else { CLOSE_RATE }, snap);
                lp.g = g;
                lp.sh = sh;
                moving |= m2 || m3;
                if let Some(fl) = lp.flight.as_mut() {
                    let (first, then, after) =
                        if fl.home { (&mut fl.f, &mut fl.m, HOME_AFTER) } else { (&mut fl.m, &mut fl.f, FLY_AFTER) };
                    moving |= first.step(1.0, dt, MORPH_RATE, snap);
                    let go = first.pos > after;
                    moving |= then.step(f32::from(u8::from(go)), dt, MORPH_RATE, snap);
                    if fl.m.rests_on(1.0) && fl.f.rests_on(1.0) {
                        if fl.home {
                            tracing::info!("card moments: the recording's pill back into the card's");
                            st.live = None;
                        } else {
                            tracing::info!("card moments: the recording's pill stands beside the card's");
                            lp.flight = None;
                        }
                    }
                }
            }
            if st.live.as_ref().is_some_and(|lp| lp.end.is_some() && lp.flight.is_none() && !lp.on && lp.q.pos < 0.02) {
                st.live = None;
            }
        }
        // Coming home, what stands after the pill follows it close behind:
        // its room is given back as it goes, never all at once on landing.
        let follow = self.card.moments.live.as_ref().and_then(|lp| {
            let fl = lp.flight.as_ref().filter(|f| f.home)?;
            let (r, _) = self.card_flyer_at()?;
            let gap = READING_GAP * self.options_scale();
            let short = self.card_live_short_w(lp);
            Some(((r.x + r.w + gap - fl.x0) / (short + gap)).clamp(0.0, 1.0))
        });
        if let (Some(q), Some(lp)) = (follow, self.card.moments.live.as_mut()) {
            lp.q = Glide::at(q);
        }
        // (The dictation breathes and its ring turns; the key's sign fills;
        // the recording's pill breathes while it records.)
        let alive = self
            .card
            .moments
            .shown
            .as_ref()
            .is_some_and(|(s, _)| matches!(s, Said::Dictation | Said::Hold) && !self.card.moments.leaving)
            || self.card_live_breathes();
        self.card_moments_measure();
        self.sync_options_input();
        self.draw_options();
        if moving {
            self.schedule_card_moments_frame();
        } else if alive {
            self.card.moments.last = None;
            self.card_moments_wake(now + Duration::from_millis(33));
        } else {
            self.card.moments.last = None;
            self.card_moments_wake_later(now);
        }
    }

    /// Frames again at `at` (the soonest wake asked for wins; a later one
    /// already armed gives way, its timer finding itself replaced).
    fn card_moments_wake(&mut self, at: Instant) {
        if self.card.moments.wake_at.is_some_and(|w| w <= at) {
            return;
        }
        self.card.moments.wake_at = Some(at);
        let wait = at.saturating_duration_since(Instant::now()) + Duration::from_millis(5);
        let _ = self.loop_handle.insert_source(Timer::from_duration(wait), move |_, _, app: &mut App| {
            if app.card.moments.wake_at == Some(at) {
                app.card.moments.wake_at = None;
                app.schedule_card_moments_frame();
            }
            TimeoutAction::Drop
        });
    }

    /// Nothing moving: the next thing due (a word's time, an end said long
    /// enough) wakes the frames again.
    fn card_moments_wake_later(&mut self, now: Instant) {
        let st = &self.card.moments;
        let mut due: Option<Instant> = None;
        if let Some(n) = &st.note {
            if !self.card_moment_hand() {
                due = Some(n.looked + n.left);
            }
        }
        if let Some(u) = st.live.as_ref().and_then(|lp| lp.said_until) {
            due = Some(due.map_or(u, |d| d.min(u)));
        }
        if let Some((_, _, _, at)) = &st.waiting {
            let u = *at + STALE;
            due = Some(due.map_or(u, |d| d.min(u)));
        }
        // (Only what is still ahead: a deadline past that the logic keeps —
        // a hand resting on the pill — is woken by the hand leaving, never
        // by spinning: the gear's `moments_wake_later`.)
        if let Some(due) = due.filter(|d| *d > now) {
            self.card_moments_wake(due);
        }
    }

    fn card_moments_logic(&mut self, now: Instant) {
        let hand = self.card_moment_hand();
        let on_bar = self.options_ptr_on_bar();
        // A word that waited for the hand to leave the bar: said now, or
        // dropped once stale (never said late).
        if let Some((_, _, _, at)) = &self.card.moments.waiting {
            if now.duration_since(*at) > STALE {
                tracing::info!("card moments: a copy's word dropped, the hand stayed on the bar");
                self.card.moments.waiting = None;
            } else if !on_bar && self.card_note_may() {
                if let Some((said, l, hold, _)) = self.card.moments.waiting.take() {
                    self.card.moments.note = Some(Note { said, look: l, left: hold, looked: now });
                }
            }
        }
        // A word's time (standing under the hand — and a recording's word,
        // which turns into a pill that moves the bar, while the hand is on
        // the bar at all: §2).
        let mut expired = None;
        if let Some(n) = self.card.moments.note.as_mut() {
            let held = hand || (n.said == Said::Recording && on_bar);
            n.left = preview_left(n.left, now.duration_since(n.looked), held);
            n.looked = now;
            if n.left.is_zero() {
                expired = Some(n.said);
            }
        }
        if let Some(said) = expired {
            self.card.moments.note = None;
            // A recording's word whose time is over turns into its pill and
            // sets off to its place (the card reborn behind it).
            let st = &self.card.moments;
            let whole = st.shown.as_ref().is_some_and(|(s, _)| *s == Said::Recording)
                && st.p.pos > 0.9
                && st.g.pos > 0.9
                && st.was.is_none();
            if said == Said::Recording && self.recording.is_some() && st.live.is_none() && whole {
                self.card_live_fly_out();
            }
        }
        // A recording with no pill yet (its word not said, or taken back):
        // it stands by itself — once the hand is off the bar (§2).
        let rec_word = self.card.moments.note.as_ref().is_some_and(|n| n.said == Said::Recording);
        if self.recording.is_some() && self.card.moments.live.is_none() && !rec_word && !on_bar {
            self.card.moments.live = Some(RecPill::new(self.card_live_look_running()));
        }
        // What it is now.
        let wanted = self.card_moment_wanted();
        let st = &mut self.card.moments;
        match (st.shown.take(), wanted) {
            (None, Some(w)) => {
                st.shown = Some(w);
                st.was = None;
                st.m = Glide::at(1.0);
                st.leaving = false;
            }
            (Some((s0, l0)), Some((s1, l1))) => {
                let changed = s0 != s1 || l0.glyph != l1.glyph || l0.words != l1.words || l0.signal != l1.signal;
                if changed && st.p.pos > 0.05 {
                    st.was = Some(l0);
                    st.was_w = st.words_w;
                    st.m = Glide::at(0.0);
                }
                st.shown = Some((s1, l1));
                st.leaving = false;
            }
            (Some(old), None) => {
                st.shown = Some(old);
                st.leaving = true;
            }
            (None, None) => {}
        }
        // (A screenshot's picture, kept for its folding.)
        let thumb = self.capture_preview_thumb();
        let st = &mut self.card.moments;
        match &st.shown {
            Some((Said::Shot, _)) => st.thumb = thumb.or(st.thumb),
            _ => st.thumb = None,
        }
        // The recording's pill: its time, its end said, then home.
        let card_free = self.card.moments.shown.is_none() && !self.card_strip_out() && !self.options_hidden;
        let look_now = self.card.moments.live.as_ref().map(|lp| self.card_live_look(lp));
        let mut home = false;
        if let (Some(lp), Some(l)) = (self.card.moments.live.as_mut(), look_now) {
            lp.look = l;
            if lp.said_until.is_some_and(|u| now >= u) && lp.rest.is_none() {
                lp.said_until = None;
            }
            if lp.end.is_some() && lp.said_until.is_none() && lp.sh < 0.03 && lp.flight.is_none() && lp.on && !on_bar {
                if card_free && lp.q.pos > 0.98 {
                    home = true;
                } else {
                    lp.on = false;
                }
            }
        }
        if home {
            self.card_live_fly_home();
        }
    }

    /// The recording's word leaves the pill as itself and turns into its
    /// pill on its way to its place.
    fn card_live_fly_out(&mut self) {
        let Some(body) = self.card_moment_body() else {
            return;
        };
        let ph = self.options_pill_h();
        let mut lp = RecPill::new(self.card_live_look_running());
        let st = &mut self.card.moments;
        let Some((_, was)) = st.shown.take() else {
            return;
        };
        tracing::info!("card moments: the recording's word turns into its pill");
        lp.q = Glide::at(0.0);
        lp.flight = Some(Flight {
            home: false,
            x0: body.x,
            w0: body.w,
            c0: ph / 2.0,
            was,
            was_w: st.words_w,
            m: Glide::at(0.0),
            f: Glide::at(0.0),
        });
        st.live = Some(lp);
        st.leaving = false;
        st.was = None;
        st.p = Glide::at(0.0);
        st.g = Glide::at(0.0);
    }

    /// The recording's pill, its end said, goes back into the card's.
    fn card_live_fly_home(&mut self) {
        let Some((x0, w0)) = self.card_live_rect().map(|r| (r.x, r.w)) else {
            return;
        };
        if let Some(lp) = self.card.moments.live.as_mut() {
            tracing::info!("card moments: the recording's pill comes home");
            lp.flight =
                Some(Flight { home: true, x0, w0, c0: 0.0, was: lp.look.clone(), was_w: 0.0, m: Glide::at(0.0), f: Glide::at(0.0) });
        }
    }

    /// Words measured as they change (the renderer measures through `&mut`).
    fn card_moments_measure(&mut self) {
        let px = VALUE_PX * self.options_scale();
        let Some(rd) = self.options_renderer.as_mut() else {
            return;
        };
        let st = &mut self.card.moments;
        if let Some((_, l)) = &st.shown {
            if st.measured != l.words {
                st.words_w = rd.measure_text(&l.words, px, Some(NERD));
                st.measured = l.words.clone();
            }
        }
        if let Some(lp) = st.live.as_mut() {
            if lp.measured.0 != lp.look.short || lp.measured.1 != lp.look.words {
                lp.short_w = if lp.look.short.is_empty() { 0.0 } else { rd.measure_text(&lp.look.short, px, Some(NERD)) };
                lp.long_w = rd.measure_text(&lp.look.words, px, Some(NERD));
                lp.measured = (lp.look.short.clone(), lp.look.words.clone());
            }
        }
    }

    // --- geometry -------------------------------------------------------------------

    /// Whether the card's pill is drawn as its moments' (grown, or reborn
    /// behind its recording's pill on its way).
    pub(crate) fn card_moments_draw(&self) -> bool {
        self.card.moments.shown.is_some() || self.card.moments.live.as_ref().is_some_and(|lp| lp.flight.is_some())
    }

    /// The card's pill at rest: where it stands.
    fn card_pill_rest(&self) -> Rect {
        let ph = self.options_pill_h();
        Rect::new(self.options_left_start(), PILL_MARGIN_Y, ph, ph)
    }

    /// A symbol's colour: the gear's (`symbol_tint`), but a recording's dot
    /// in recording red ([`REC_RED`]).
    fn card_tint(&self, l: &Look) -> [f32; 4] {
        if l.glyph == G_REC && l.signal == Some(Signal::Red) {
            let ink = self.options_text_color();
            return [REC_RED[0], REC_RED[1], REC_RED[2], ink[3]];
        }
        self.symbol_tint(l)
    }

    /// A screenshot's small picture: the preview's, or the one kept while
    /// it folds.
    fn card_moment_thumb(&self) -> Option<u32> {
        self.capture_preview_thumb().or(self.card.moments.thumb)
    }

    /// The symbol's ink width, for where the words begin.
    fn card_moment_ink(&self, l: &Look, said: Option<Said>) -> f32 {
        let s = self.options_scale();
        if said == Some(Said::Shot) && self.card_moment_thumb().is_some() {
            return self.options_pill_h() - 4.0 * s;
        }
        ICON_PX * l.scale * l.ink * s
    }

    /// A look's body open whole: its symbol's half, the words, the pad (and
    /// a screenshot's × after them).
    fn card_moment_open_w(&self, l: &Look, words_w: f32, said: Option<Said>) -> f32 {
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let close = if said == Some(Said::Shot) { ph * 0.8 } else { 0.0 };
        (ph / 2.0 + words_off(self.card_moment_ink(l, said), s) + words_w + READING_PAD * s + close).max(ph)
    }

    /// The pill's row now: as long as its body has grown (a screenshot's
    /// picture hanging widens and lengthens it into its box: `card_moment_body`).
    fn card_moment_row_w(&self) -> Option<f32> {
        let st = &self.card.moments;
        let (said, l) = st.shown.as_ref()?;
        let ph = self.options_pill_h();
        let open = self.card_moment_open_w(l, st.words_w, Some(*said));
        let open = match &st.was {
            Some(was) => lerp(self.card_moment_open_w(was, st.was_w, None), open, st.m.pos.clamp(0.0, 1.0)),
            None => open,
        };
        let p = st.p.pos.clamp(0.0, 1.0);
        Some((lerp(ph, open, st.g.pos.clamp(0.0, 1.0)) * p).max(ph))
    }

    /// The pill's whole body now: its row, and a screenshot's picture
    /// hanging under it.
    pub(crate) fn card_moment_body(&self) -> Option<Rect> {
        let w = self.card_moment_row_w()?;
        let rest = self.card_pill_rest();
        let shot = self.card.moments.shown.as_ref().is_some_and(|(s, _)| *s == Said::Shot);
        let (wide, deep) = if shot { self.capture_hang_box() } else { (0.0, 0.0) };
        Some(Rect::new(rest.x, rest.y, w.max(wide), rest.h + deep))
    }

    /// Where the pill is the moment's and not the card's (for the hand): its
    /// words, and the picture under it.
    pub(crate) fn card_moment_hand_rect(&self) -> Option<Rect> {
        if self.card.moments.leaving {
            return None;
        }
        let body = self.card_moment_body()?;
        let ph = self.options_pill_h();
        if body.h > ph + 0.5 {
            return Some(body);
        }
        (body.w - ph > 1.0).then(|| Rect::new(body.x + ph, body.y, body.w - ph, ph))
    }

    /// What the moment covers past the card's circle, and its pill on its
    /// way: what stands there leaves the bar meanwhile (the gear's rule).
    pub(crate) fn card_moments_cover(&self) -> Option<Rect> {
        let rest = self.card_pill_rest();
        let start = rest.x + rest.w;
        let mut end = start;
        // (The body as drawn: a screenshot's picture hanging widens it past
        // its row — what stands there would be drawn over its box.)
        if let Some(body) = self.card_moment_body() {
            end = end.max(body.x + body.w);
        }
        if let Some((r, _)) = self.card_flyer_at() {
            end = end.max(r.x + r.w);
        }
        (end - start > 0.5).then(|| Rect::new(start, rest.y, end - start, rest.h))
    }

    /// Where the recording's pill stands (its left edge).
    fn card_live_x(&self) -> f32 {
        let rest = self.card_pill_rest();
        rest.x + rest.w + READING_GAP * self.options_scale()
    }

    fn card_live_area(&self, l: &Look) -> f32 {
        let ph = self.options_pill_h();
        if l.short.is_empty() {
            ph
        } else {
            ph + SLOT_AIR * self.options_scale()
        }
    }

    fn card_live_short_w(&self, lp: &RecPill) -> f32 {
        let s = self.options_scale();
        let area = self.card_live_area(&lp.look);
        if lp.look.short.is_empty() {
            return area;
        }
        let ink = ICON_PX * lp.look.scale * lp.look.ink * s;
        (area / 2.0 + words_off(ink, s) + lp.short_w + READING_PAD * s).max(area)
    }

    fn card_live_long_w(&self, lp: &RecPill) -> f32 {
        let s = self.options_scale();
        let area = self.card_live_area(&lp.look);
        let ink = ICON_PX * lp.look.scale * lp.look.ink * s;
        (area / 2.0 + words_off(ink, s) + lp.long_w + READING_PAD * s).max(self.card_live_short_w(lp))
    }

    /// How much of the bar right of the card's pill its recording's pill
    /// takes now (what stands after it moves over by it).
    pub(crate) fn card_live_room(&self) -> f32 {
        let Some(lp) = self.card.moments.live.as_ref() else {
            return 0.0;
        };
        let gap = READING_GAP * self.options_scale();
        (self.card_live_short_w(lp) + gap) * lp.q.pos.clamp(0.0, 1.0)
    }

    /// The recording's pill as the bar's pill, while it stands.
    pub(crate) fn card_live_rect(&self) -> Option<Rect> {
        let lp = self.card.moments.live.as_ref().filter(|lp| lp.flight.is_none() && lp.q.pos > 0.001)?;
        let open = lp.g.max(lp.sh).clamp(0.0, 1.0);
        let w = lerp(self.card_live_short_w(lp), self.card_live_long_w(lp), open);
        Some(Rect::new(self.card_live_x(), PILL_MARGIN_Y, w.max(1.0), self.options_pill_h()))
    }

    /// Where its open words reach past where it ends shut: what stands there
    /// leaves the bar meanwhile.
    pub(crate) fn card_live_spill(&self) -> Option<Rect> {
        let lp = self.card.moments.live.as_ref()?;
        let r = self.card_live_rect()?;
        let shut = r.x + self.card_live_short_w(lp);
        let over = r.x + r.w - shut;
        (over > 0.5).then(|| Rect::new(shut, r.y, over, r.h))
    }

    /// The pill on its way: its body, and its symbol's centre.
    fn card_flyer_at(&self) -> Option<(Rect, f32)> {
        let lp = self.card.moments.live.as_ref()?;
        let fl = lp.flight.as_ref()?;
        let ph = self.options_pill_h();
        let rest = self.card_pill_rest();
        let area = self.card_live_area(&lp.look);
        let (m, f) = (fl.m.pos.clamp(0.0, 1.0), fl.f.pos.clamp(0.0, 1.0));
        let (x, w, c) = if fl.home {
            (lerp(fl.x0, rest.x, f), lerp(fl.w0, ph, m), lerp(area, ph, m) / 2.0)
        } else {
            let x = lerp(fl.x0, self.card_live_x(), f);
            (x, lerp(fl.w0, self.card_live_short_w(lp), m), lerp(fl.c0, area / 2.0, m))
        };
        Some((Rect::new(x, PILL_MARGIN_Y, w, ph), x + c))
    }

    /// How much of the card's pill is there behind a pill on its way, 0 → 1:
    /// born behind it, its edge on the pill's (never under it).
    fn card_k(&self) -> f32 {
        let ph = self.options_pill_h();
        let rest = self.card_pill_rest();
        self.card_flyer_at().map_or(1.0, |(r, _)| (2.0 * (r.x - rest.x) / ph - 1.0).clamp(0.0, 1.0))
    }

    // --- drawing --------------------------------------------------------------------

    /// The card's pill as its moments': grown (one body: the card's symbol
    /// turning into the moment's, stretching open to the words), or reborn
    /// behind its recording's pill — and that pill on its way, over it.
    pub(crate) fn push_card_moment(&self, scene: &mut Scene, card: Rect) {
        let now = Instant::now();
        let st = &self.card.moments;
        let s = self.options_scale();
        let ph = self.options_pill_h();
        // (Where the bar put the pill: its group may be led aside.)
        let dx = card.x - self.card_pill_rest().x;
        match (&st.shown, self.card_moment_body()) {
            (Some((said, l)), Some(body)) => {
                let body = Rect::new(body.x + dx, body.y, body.w, body.h);
                let said = *said;
                let row = Rect::new(body.x, body.y, body.w, ph);
                let p = st.p.pos.clamp(0.0, 1.0);
                let g = st.g.pos.clamp(0.0, 1.0);
                let m = st.m.pos.clamp(0.0, 1.0);
                let changing = st.was.is_some();
                // The body: the plain pill; a screenshot's grown down into
                // its box with the picture (the old box's fill and corner).
                let hang = if said == Said::Shot { self.capture_hang_t().clamp(0.0, 1.0) } else { 0.0 };
                if hang > 0.001 {
                    let bright = self.options_bar_is_bright();
                    let solid = 1.0 - (1.0 - hang).powi(3);
                    let radius = lerp(ph / 2.0, self.box_radius(), hang);
                    push_neumorph(scene, body, radius, bright, 1.0);
                    let (fill, _) = self.clip_box_surface();
                    let color = lerp4(self.options_rest_wash(), [fill[0], fill[1], fill[2], self.box_panel_alpha()], solid);
                    scene.rects.push(RectInst { rect: body, radius, color, glass: 0.0, border: 0.0 });
                    self.push_capture_hang(scene, body, ph, 1.0);
                } else {
                    self.push_plain_pill(scene, row, 1.0);
                }
                // Its ground: a warning's alarm, the breath of a dictation
                // listening (the lit wash, as the round pill breathed).
                let breath = match (said, self.card.dictate_show.as_ref()) {
                    (Said::Dictation, Some(Show::Listening(since))) => {
                        let along = since.elapsed().as_secs_f32() / BREATH_PERIOD;
                        0.5 - 0.5 * (along * std::f32::consts::TAU).cos()
                    }
                    _ => 0.0,
                };
                if let Some(was) = &st.was {
                    self.push_moment_ground(scene, row, &ground(was), p * (1.0 - m), 0.0, now);
                }
                self.push_moment_ground(scene, row, &ground(l), p * if changing { m } else { 1.0 }, breath, now);
                // The key's level, filling the pill from its start.
                if let Some(level) = l.level {
                    let fw = row.w * level;
                    if g > 0.001 && fw > 0.5 {
                        let ink = self.options_text_color();
                        scene.rects.push(RectInst {
                            rect: Rect::new(row.x, row.y, fw, row.h),
                            radius: (row.h / 2.0).min(fw / 2.0),
                            color: [ink[0], ink[1], ink[2], 0.10 * g],
                            glass: 0.0,
                            border: 0.0,
                        });
                    }
                }
                let c = row.x + ph / 2.0;
                let a = back(p);
                // The symbols: the old one out on the front half of a change,
                // the new one in on its back half.
                let (a_old, a_new) = if changing { (a * (1.0 - (m * 2.0).min(1.0)), a * back(m)) } else { (0.0, a) };
                if let Some(was) = &st.was {
                    self.push_moment_symbol(scene, was, self.card_tint(was), c, row.y, a_old, lerp(MORPH_SIZE, 1.0, a_old), row);
                }
                self.push_card_moment_symbol(scene, said, l, c, row, a_new);
                // The words come in as the body's end uncovers them.
                let wa = ((g - 0.2) / 0.6).clamp(0.0, 1.0);
                let close = if said == Said::Shot { ph * 0.8 } else { 0.0 };
                let clip = Rect::new(row.x, row.y, (row.w - close).max(0.0), row.h);
                if let Some(was) = &st.was {
                    let ink = self.card_moment_ink(was, None);
                    let k = (1.0 - m / WORDS_HALF).clamp(0.0, 1.0);
                    self.push_moment_words(scene, &was.words, c + words_off(ink, s), row.y, st.was_w, wa * k, clip);
                }
                let k = if changing { ((m - WORDS_HALF) / WORDS_HALF).clamp(0.0, 1.0) } else { 1.0 };
                let ink = self.card_moment_ink(l, Some(said));
                self.push_moment_words(scene, &l.words, c + words_off(ink, s), row.y, st.words_w, wa * k, clip);
                // A screenshot's ×, at the row's end — only once the row is
                // nearly open (it would ride over the words as they fold).
                if said == Said::Shot {
                    let x = row.x + row.w - ph * 0.55;
                    let lit = if self.card_moment_hand() && self.card_moment_on_close() { 1.0 } else { 0.55 };
                    let near = ((g - 0.75) / 0.25).clamp(0.0, 1.0);
                    self.push_moment_words(scene, "×", x - 4.0 * s, row.y, ph, near * k * lit, row);
                }
                // The card's own symbol: out on the front half of the
                // arrival, shrinking; back on the back half of the folding.
                let a = front(1.0 - p);
                self.push_gear_glyph(scene, card, GLYPH_CARD, card.x + card.w / 2.0, lerp(MORPH_SIZE, 1.0, a), a);
            }
            _ => {
                // Reborn behind a pill on its way, or giving way under it.
                let k = self.card_k();
                if k > 0.001 {
                    let d = card.h * k;
                    let r = Rect::new(card.x + (card.w - d) / 2.0, card.y + (card.h - d) / 2.0, d, d);
                    self.push_plain_pill(scene, r, 1.0);
                    self.push_gear_glyph(scene, card, GLYPH_CARD, card.x + card.w / 2.0, k, k);
                }
            }
        }
        self.push_card_flyer(scene, card, dx, now);
    }

    /// The moment's symbol: its glyph — or a screenshot's picture, small,
    /// once it is in — and a dictation's half ring while it is written out.
    fn push_card_moment_symbol(&self, scene: &mut Scene, said: Said, l: &Look, c: f32, row: Rect, a: f32) {
        if a <= 0.004 {
            return;
        }
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let size = lerp(MORPH_SIZE, 1.0, a);
        match (said, self.card_moment_thumb()) {
            (Said::Shot, Some(layer)) => {
                let side = (ph - 4.0 * s) * size;
                let tile = Rect::new(c - side / 2.0, row.y + (ph - side) / 2.0, side, side);
                scene.icons.push(IconInst { rect: tile, layer, tint: [0.0; 4], ring: -1.0, plate: crate::content::NO_PLATE });
                scene.icon_fade.push(a);
            }
            _ => self.push_moment_symbol(scene, l, self.card_tint(l), c, row.y, a, size, row),
        }
        if let (Said::Dictation, Some(Show::Writing(since, _))) = (said, self.card.dictate_show.as_ref()) {
            // (The renderer draws rounded boxes, not arcs: the ring is dots
            // set closer than they are wide.)
            let ink = self.options_text_color();
            let thick = 2.6 * s;
            let r = ph / 2.0 - thick / 2.0 - 0.5;
            let (mx, my) = (c, row.y + ph / 2.0);
            let head = since.elapsed().as_secs_f32() * RING_TURNS * std::f32::consts::TAU;
            let n = ((RING_ARC * r) / (thick * 0.4)).ceil().max(8.0) as usize;
            for i in 0..n {
                let behind = i as f32 / (n - 1) as f32;
                let t = head - behind * RING_ARC;
                let (x, y) = (mx + r * t.cos(), my + r * t.sin());
                scene.rects.push(RectInst {
                    rect: Rect::new(x - thick / 2.0, y - thick / 2.0, thick, thick),
                    radius: thick / 2.0,
                    color: [ink[0], ink[1], ink[2], ink[3] * a * (1.0 - behind).powf(1.5) * 0.9],
                    glass: 0.0,
                    border: 0.0,
                });
            }
        }
    }

    /// The recording's pill on its way. Out: the word's body shrinking to
    /// its pill's — the words giving way to the time — as it sets off. Home:
    /// it shrinks into the card's circle as it lands, its symbol turning into
    /// the card's.
    fn push_card_flyer(&self, scene: &mut Scene, card: Rect, dx: f32, now: Instant) {
        let Some(lp) = self.card.moments.live.as_ref() else {
            return;
        };
        let (Some(fl), Some((r, c))) = (lp.flight.as_ref(), self.card_flyer_at()) else {
            return;
        };
        let (r, c) = (Rect::new(r.x + dx, r.y, r.w, r.h), c + dx);
        let s = self.options_scale();
        let m = fl.m.pos.clamp(0.0, 1.0);
        let y = r.y;
        self.push_plain_pill(scene, r, 1.0);
        let ink = ICON_PX * lp.look.scale * lp.look.ink * s;
        let tint = self.card_tint(&lp.look);
        if fl.home {
            self.push_moment_ground(scene, r, &ground(&lp.look), 1.0 - m, 0.0, now);
            let out = 1.0 - (m * 2.0).min(1.0);
            self.push_moment_symbol(scene, &lp.look, tint, c, y, out, lerp(MORPH_SIZE, 1.0, out), r);
            let back_in = back(m);
            self.push_gear_glyph(scene, card, GLYPH_CARD, c, lerp(MORPH_SIZE, 1.0, back_in), back_in);
            self.push_moment_words(scene, &lp.look.short, c + words_off(ink, s), y, lp.short_w, (1.0 - m / WORDS_HALF).clamp(0.0, 1.0), r);
            return;
        }
        self.push_moment_ground(scene, r, &ground(&fl.was), 1.0 - m, 0.0, now);
        self.push_moment_ground(scene, r, &ground(&lp.look), m, 0.0, now);
        let was_tint = self.card_tint(&fl.was);
        if fl.was.glyph == lp.look.glyph && fl.was.scale == lp.look.scale {
            self.push_moment_symbol(scene, &lp.look, lerp4(was_tint, tint, m), c, y, 1.0, 1.0, r);
        } else {
            let out = 1.0 - (m * 2.0).min(1.0);
            self.push_moment_symbol(scene, &fl.was, was_tint, c, y, out, lerp(MORPH_SIZE, 1.0, out), r);
            self.push_moment_symbol(scene, &lp.look, tint, c, y, back(m), lerp(MORPH_SIZE, 1.0, back(m)), r);
        }
        let was_ink = ICON_PX * fl.was.scale * fl.was.ink * s;
        self.push_moment_words(scene, &fl.was.words, c + words_off(was_ink, s), y, fl.was_w, (1.0 - m / WORDS_HALF).clamp(0.0, 1.0), r);
        self.push_moment_words(scene, &lp.look.short, c + words_off(ink, s), y, lp.short_w, ((m - WORDS_HALF) / WORDS_HALF).clamp(0.0, 1.0), r);
    }

    /// The recording's pill standing beside the card's: its ground, the dot,
    /// the time, its words over the time as they open. One that comes or
    /// goes by itself grows from a dot into its circle and opens into the
    /// pill (the gear's live pills).
    pub(crate) fn push_card_live_pill(&self, scene: &mut Scene, at: Rect) {
        let now = Instant::now();
        let (Some(lp), Some(full)) = (self.card.moments.live.as_ref(), self.card_live_rect()) else {
            return;
        };
        // (Where the bar put it: its group may be led aside.)
        let full = Rect::new(at.x, full.y, full.w, full.h);
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let q = lp.q.pos.clamp(0.0, 1.0);
        let d = (q / 0.4).min(1.0);
        let open_up = ((q - 0.4) / 0.6).clamp(0.0, 1.0);
        let wq = open_up * open_up * (3.0 - 2.0 * open_up);
        let dw = ph * d;
        let r = Rect::new(full.x, PILL_MARGIN_Y + (ph - dw) / 2.0, if wq > 0.0 { lerp(ph, full.w, wq) } else { dw }, dw);
        // WHILE IT RECORDS IT BREATHES RED, as the power pill does once the
        // power key is pressed — the same breath, the same red, its ground
        // the same wash swelling toward it (Max, 2026-12-10: "yo lo haría
        // latir, como el botón de apagar cuando se presiona el botón de
        // apagado"; `power_pill.rs`).
        if lp.end.is_none() && !lp.saving && r.w > 0.5 {
            let radius = r.h.min(r.w) / 2.0;
            push_neumorph(scene, r, radius, self.options_bar_is_bright(), 1.0);
            let red = crate::power_pill::breath_red();
            let k = crate::power_pill::breath_since(lp.born);
            let color = lerp4(self.options_rest_wash(), [red[0], red[1], red[2], crate::power_pill::BREATH_RED], k);
            scene.rects.push(RectInst { rect: r, radius, color, glass: 0.0, border: 0.0 });
        } else {
            self.push_plain_pill(scene, r, 1.0);
        }
        self.push_moment_ground(scene, r, &ground(&lp.look), q, lp.g.clamp(0.0, 1.0), now);
        let area = self.card_live_area(&lp.look);
        let c = full.x + lerp(dw / 2.0, area / 2.0, wq);
        let sa = ((q - 0.25) / 0.35).clamp(0.0, 1.0);
        self.push_moment_symbol(scene, &lp.look, self.card_tint(&lp.look), c, full.y, sa, lerp(MORPH_SIZE, 1.0, sa), r);
        let ink = ICON_PX * lp.look.scale * lp.look.ink * s;
        let wx = c + words_off(ink, s);
        let open = lp.g.max(lp.sh).clamp(0.0, 1.0);
        self.push_moment_words(scene, &lp.look.short, wx, full.y, lp.short_w, wq * (1.0 - open * 2.0).clamp(0.0, 1.0), r);
        self.push_moment_words(scene, &lp.look.words, wx, full.y, lp.long_w, wq * back(open), r);
    }

    // --- the rig --------------------------------------------------------------------

    /// `card moment copied [words]|failed|state`: the words stood up by hand.
    pub(crate) fn card_moments_debug(&mut self, arg: &str) -> String {
        let (verb, rest) = arg.split_once(' ').unwrap_or((arg, ""));
        match verb {
            "copied" => {
                let (glyph, scale, ink) = Foot::Clipboard.strip_icon();
                let words = if rest.is_empty() { "fn main() { println!(\"hola\") }" } else { rest };
                self.card_note(Said::Copied, look(glyph, scale, ink, None, copy_words(words)), COPIED_FOR);
            }
            "failed" => self.card_moment_record_failed(),
            "state" | "" => {}
            _ => return "card moment copied [words]|failed|state".to_owned(),
        }
        let st = &self.card.moments;
        let shown = st.shown.as_ref().map_or_else(|| "card".to_owned(), |(s, l)| format!("{s:?} {:?}", l.words));
        let live = st.live.as_ref().map_or_else(
            || "none".to_owned(),
            |lp| format!("{:?} q {:.2} flight {}", lp.look.words, lp.q.pos, lp.flight.as_ref().map_or("no", |f| if f.home { "home" } else { "out" })),
        );
        format!("pill {shown} p {:.2} g {:.2} leaving {} | live {live}", st.p.pos, st.g.pos, st.leaving)
    }
}

impl RecPill {
    fn new(look: Look) -> Self {
        Self {
            look,
            born: Instant::now(),
            saving: false,
            end: None,
            said_until: None,
            q: Glide::at(0.0),
            on: true,
            flight: None,
            g: 0.0,
            open: false,
            sh: 0.0,
            rest: None,
            short_w: 0.0,
            long_w: 0.0,
            measured: (String::new(), String::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_copied_is_said_short_on_one_line() {
        let w = copy_words("una línea\n   y otra   con   espacios que siguen y siguen");
        assert!(w.ends_with('…'), "{w}");
        assert!(!w.contains('\n'));
        assert_eq!(w.chars().filter(|c| *c == '…').count(), 1);
        assert_eq!(copy_words("hola"), format!("{} · hola", tr("Copied")));
        assert_eq!(copy_words("   "), tr("Copied"));
    }

    #[test]
    fn what_looks_like_a_secret_is_not_written_on_the_bar() {
        for secret in ["hunter2Pass!", "ghp_A1b2C3d4E5f6", "Tr0ub4dor&3", "sk-ABCdef123456"] {
            assert!(looks_secret(secret), "{secret}");
        }
        for plain in ["hola mundo", "fn main() {}", "https://example.com/A1?b=2", "password", "/home/max", "short1A"] {
            assert!(!looks_secret(plain), "{plain}");
        }
    }

    #[test]
    fn only_the_cards_own_words_give_way_to_the_hand() {
        assert!(Said::Copied.yields() && Said::Recording.yields() && Said::Failed.yields());
        assert!(!Said::Dictation.yields() && !Said::Hold.yields() && !Said::Shot.yields());
    }

    #[test]
    fn each_word_is_about_its_page() {
        assert_eq!(Said::Copied.foot(), Foot::Clipboard);
        assert_eq!(Said::Dictation.foot(), Foot::Talk);
        assert_eq!(Said::Shot.foot(), Foot::Captures);
        assert_eq!(Said::Recording.foot(), Foot::Captures);
    }
}

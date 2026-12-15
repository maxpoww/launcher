//! THE QUICK SETTINGS — the gear box's first page holds what is needed at hand
//! (Max, 2026-11-05: "esta caja es nuestro quick settings… ahí tiene que estar
//! todo lo que el usuario necesite a mano"; the kit's sheet
//! https://claude.ai/artifact/QSig7uAfBuGvzASySGNNEg, board "Quick settings"):
//! SOUND AND SCREEN — the volume (its symbol mutes) with the output it plays
//! through (›: a page to choose another), the brightness with Auto, the
//! microphone —, then MODES — night light, dark mode, do not disturb (the
//! machine page adds airplane mode, keep awake, floating windows, the power
//! mode).
//!
//! Each is done the way the control panel does it (`controls::apply`, run on
//! a thread of this page's own that keeps only the newest of each key, so a
//! level dragged sends what the hand says now, not every step it passed);
//! night light and do not disturb are this thread's (`set_screen_temperature`,
//! `toggle_notif_mute`); dark mode is the colours model's (`colors_dark_all`).
//! What the hand set is shown at once and held `HOLD` over the readings (the
//! brain's sound inventory, the machine page's `mic_muted` / `bright`), which
//! catch up a moment later.

use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use tracing::{info, warn};

use crate::gear::{Hit, Item, Tone, Trail, View};
use crate::airpods::{Charge, Ear, Noise, Pods};
use crate::i18n::{fill, tr};
use crate::App;

const G_VOLUME: &str = "\u{f057e}";
const G_VOLUME_LOW: &str = "\u{f0580}";
const G_VOLUME_OFF: &str = "\u{f0581}";
const G_BRIGHT: &str = "\u{f00df}";
pub(crate) const G_MIC: &str = "\u{f036c}";
/// "Also play here" and "Stop playing here" on the output page (two at once).
const G_ALSO: &str = "\u{f067}";
const G_STOP_HERE: &str = "\u{f00d}";
/// The output Golem's both.lua makes to play on two at once.
pub(crate) const BOTH_NODE: &str = "golem_both";
const G_MIC_OFF: &str = "\u{f036d}";
const G_NIGHT: &str = "\u{f0594}";
const G_DARK: &str = "\u{f050e}";
const G_DND: &str = "\u{f009b}";
pub(crate) const G_SPEAKER: &str = "\u{f04c3}";
pub(crate) const G_HEADPHONES: &str = "\u{f02cb}";
pub(crate) const G_SCREEN: &str = "\u{f0379}";
const G_CHECK: &str = "\u{f00c}";

/// How long what the hand set is shown over the readings.
const HOLD: Duration = Duration::from_secs(3);
/// Two outputs heard less than this apart play together (ms).
const ALIGNED_MS: f32 = 10.0;
/// A notch of the wheel over a level: this much of it.
const NOTCH: f32 = 0.05;
/// The wheel's units in a notch (the gear's `SCROLL_SPEED` figure's base).
const NOTCH_UNITS: f32 = 10.0;
/// Night light turned on with no warmth chosen before: the control panel's
/// "Warmer".
const NIGHT_K: u32 = 4000;

/// What a press on the quick settings lands on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum QuickHit {
    Volume,
    Mute,
    /// The output under the volume: its page.
    Output,
    /// An output on that page (wpctl's id).
    OutputPick(u32),
    /// Paired headphones or a speaker that are not connected, on that page:
    /// connect them (they take the sound as they connect — Golem's
    /// sound/follow.lua). Their address as a number.
    Reach(u64),
    /// A microphone on that page (wpctl's id).
    InputPick(u32),
    /// TWO AT ONCE (the round-2 study's I1, Q4: a second tick): this output
    /// plays too, beside the one in use; this one stops, the other keeps on.
    BothAdd(u32),
    BothStop(u32),
    /// With two playing, each one's own volume (wpctl's id): a level under
    /// its row, so a quiet screen and a loud speaker can be evened out.
    OutVolume(u32),
    /// With two playing: listen to both with the microphone and make them
    /// play together (out_align.rs).
    Align,
    /// THE EQUALIZER (2026-11-11, the phones' and TVs' standard): its row
    /// under the output (its page), on that page its switch, the three tone
    /// controls (bass, mids, treble — levels), a preset, and the way to the
    /// whole curve in Controls.
    Eq,
    EqOn,
    EqTone(u8),
    EqPreset(u8),
    EqMore,
    /// AIRPODS (`airpods.rs`): their row under the output (its page), on that
    /// page a noise control mode, how much noise Adaptive takes out (a
    /// level), and a switch by its control id.
    Pods,
    PodsNoise(u8),
    PodsAdaptive,
    PodsSwitch(u8),
    Bright,
    BrightAuto,
    Mic,
    Night,
    Dark,
    Dnd,
}

/// THE QUIET LISTENING while two outputs play at once (out_align.rs,
/// `listen`): a few seconds of what plays, as sent and as the microphone
/// hears it, now and then — often at first, seldom once they were heard
/// together. Heard out of step twice running, the gear's pill "Align" comes
/// (moments.rs); its click aligns them with the chirps.
#[derive(Default)]
struct Echo {
    /// The watch's turn (a newer one, or the pair's end, ends an older timer).
    turn: u64,
    /// A listening is under way.
    busy: bool,
    /// Heard together this many times since the watch began.
    together: u8,
    /// The last listening heard them this far apart (ms), not yet said.
    apart: Option<u32>,
    /// The pill is out.
    said: bool,
    /// Not said again before this (a click found them together after all).
    hush: Option<Instant>,
}

/// The first quiet listening after two begin to play.
const ECHO_FIRST: Duration = Duration::from_secs(10);
/// Then this often, until they were heard together [`ECHO_SURE`] times…
const ECHO_OFTEN: Duration = Duration::from_secs(60);
const ECHO_SURE: u8 = 3;
/// …and this seldom after.
const ECHO_SELDOM: Duration = Duration::from_secs(300);
/// Heard apart once: heard again this soon, to be sure.
const ECHO_AGAIN: Duration = Duration::from_secs(6);
/// Two hearings agree within this (ms); less apart than [`ECHO_MIN`] is none.
const ECHO_AGREE: u32 = 30;
const ECHO_MIN: u32 = 40;
/// A pill that was wrong is not shown again for this long.
const ECHO_HUSH: Duration = Duration::from_secs(900);

/// Where the aligning of two outputs stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Listening,
    Done,
    Already,
    Unheard,
}

/// The two levels a hand drags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    Volume,
    Bright,
    /// A tone control of the equalizer's page (0 bass, 1 mids, 2 treble).
    Tone(u8),
    /// How much noise AirPods' Adaptive takes out.
    Adaptive,
    /// One of two outputs playing at once (wpctl's id): its own volume.
    Out(u32),
}

impl Level {
    pub(crate) fn hit(self) -> Hit {
        Hit::Quick(match self {
            Level::Volume => QuickHit::Volume,
            Level::Bright => QuickHit::Bright,
            Level::Tone(i) => QuickHit::EqTone(i),
            Level::Adaptive => QuickHit::PodsAdaptive,
            Level::Out(id) => QuickHit::OutVolume(id),
        })
    }
}

#[derive(Default)]
pub(crate) struct QuickState {
    /// What the hand set lately, and when: shown over the readings for `HOLD`.
    volume: Option<(f32, Instant)>,
    muted: Option<(bool, Instant)>,
    bright: Option<(f32, Instant)>,
    mic_muted: Option<(bool, Instant)>,
    /// The output picked lately (its id).
    output: Option<(u32, Instant)>,
    /// The microphone picked lately (its id).
    input: Option<(u32, Instant)>,
    /// The two outputs playing at once, as asked here (node names): the
    /// combined output does not name them.
    both: Option<(String, String)>,
    /// The volume the hand gave one of the two lately (its id, the level).
    out_volume: Option<((u32, f32), Instant)>,
    /// `both` is this run's word: the note an earlier run left counts no more.
    both_known: bool,
    /// The combined output has been seen playing for this pair.
    both_seen: bool,
    /// The aligning of the two: under way, or how it ended (the row's words).
    align: Option<Align>,
    /// The quiet listening for an echo while two play.
    echo: Echo,
    /// The level a press took hold of, until the release.
    pub(crate) drag: Option<Level>,
    /// The warmth night light had when it was turned off (this run).
    night_was: Option<u32>,
    /// The output page is up (the machine page's own sub-view).
    pub(crate) output_page: bool,
    /// The equalizer's page is up (likewise).
    pub(crate) eq_page: bool,
    /// The AirPods' page is up (likewise).
    pub(crate) pods_page: bool,
    /// The default output's equalizer as the hand set it lately (its node).
    eq: Option<((String, crate::eq::Eq), Instant)>,
    /// …and as last read from its file (the row's words; read again a
    /// second later at most).
    eq_read: std::cell::RefCell<Option<(String, crate::eq::Eq, Instant)>>,
    worker: Option<Sender<(&'static str, String)>>,
}

/// A Bluetooth address as a number ("38:C4:3A:49:7B:19" → 0x38C43A497B19):
/// what a row's hit carries.
pub(crate) fn address_number(address: &str) -> Option<u64> {
    let hex: String = address.chars().filter(|c| *c != ':').collect();
    (hex.len() == 12).then(|| u64::from_str_radix(&hex, 16).ok()).flatten()
}

fn held<T: Copy>(v: Option<(T, Instant)>) -> Option<T> {
    v.filter(|(_, at)| at.elapsed() < HOLD).map(|(v, _)| v)
}

/// Where the pair is noted for the dock's next run (gone at a log-out).
fn both_file() -> std::path::PathBuf {
    let run = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    run.join("waverunner").join("both")
}

/// Notes the pair, or that there is none.
fn both_note(pair: Option<(&str, &str)>) {
    let file = both_file();
    match pair {
        Some((a, b)) => {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&file, format!("{a}\n{b}\n"));
        }
        None => {
            let _ = std::fs::remove_file(&file);
        }
    }
}

/// The pair an earlier run noted, read once.
fn both_noted() -> Option<(String, String)> {
    static NOTED: std::sync::OnceLock<Option<(String, String)>> = std::sync::OnceLock::new();
    NOTED
        .get_or_init(|| {
            let text = std::fs::read_to_string(both_file()).ok()?;
            let mut lines = text.lines().filter(|l| !l.is_empty());
            Some((lines.next()?.to_owned(), lines.next()?.to_owned()))
        })
        .clone()
}

/// The thread that carries the picks out: `controls::apply`, the newest of each
/// key only (a drag sends faster than `wpctl` answers).
fn spawn_worker() -> Option<Sender<(&'static str, String)>> {
    let (tx, rx) = mpsc::channel::<(&'static str, String)>();
    let spawned = std::thread::Builder::new().name("quick-settings".into()).spawn(move || {
        let mut zone = crate::controls::ZonePick::default();
        while let Ok(first) = rx.recv() {
            let mut todo = vec![first];
            while let Ok((k, v)) = rx.try_recv() {
                match todo.iter_mut().find(|(kk, _)| *kk == k) {
                    Some(slot) => slot.1 = v,
                    None => todo.push((k, v)),
                }
            }
            for (k, v) in todo {
                let _ = crate::controls::apply(k, &v, &mut zone);
            }
        }
    });
    match spawned {
        Ok(_) => Some(tx),
        Err(e) => {
            warn!("quick settings: no thread ({e}); nothing can be set");
            None
        }
    }
}

fn quick(h: QuickHit) -> Hit {
    Hit::Quick(h)
}

/// A row that switches: its symbol, its words, the kit's switch; the whole row
/// is the click.
fn switch_row(glyph: &'static str, title: &str, sub: String, on: bool, hit: Hit) -> Item {
    Item::Row {
        hit,
        more: None,
        tile: Some(glyph),
        title: title.to_owned(),
        sub,
        tone: Tone::Normal,
        trail: Trail::Switch(on),
        sel: false,
    }
}

impl App {
    fn quick_send(&mut self, key: &'static str, value: String) {
        if self.gear.quick.worker.is_none() {
            self.gear.quick.worker = spawn_worker();
        }
        if let Some(tx) = &self.gear.quick.worker {
            let _ = tx.send((key, value));
        }
    }

    // --- what is true now ------------------------------------------------------

    /// The volume 0..1 and whether it is muted (`None`: nothing to play sound
    /// through yet).
    fn quick_volume(&self) -> Option<(f32, bool)> {
        let out = self.brain.as_ref().and_then(|c| c.default_output());
        let read = out.map(|o| (o.volume_pct as f32 / 100.0, o.muted));
        let q = &self.gear.quick;
        let level = held(q.volume).or(read.map(|r| r.0))?;
        let muted = held(q.muted).or(read.map(|r| r.1)).unwrap_or(false);
        Some((level.clamp(0.0, 1.5), muted))
    }

    fn quick_bright(&self) -> Option<f32> {
        held(self.gear.quick.bright).or(self.gear.pages.live.bright)
    }

    fn quick_mic_muted(&self) -> Option<bool> {
        held(self.gear.quick.mic_muted).or(self.gear.pages.live.mic_muted)
    }

    fn night_on(&self) -> bool {
        self.screen.temperature_k.is_some_and(|k| k < crate::screen::NEUTRAL_K)
    }

    /// Whether the sun decides the look now (Auto or Ambient in Colours).
    fn look_follows_sun() -> bool {
        crate::palette::choice().ambient_of(crate::palette::Surface::Shell)
    }

    /// The two playing at once: as asked in this run, else as an earlier run
    /// of the dock noted them (the pair outlives a dock restart, and the
    /// combined output does not name its two).
    fn quick_both(&self) -> Option<(String, String)> {
        let q = &self.gear.quick;
        q.both.clone().or_else(|| if q.both_known { None } else { both_noted() })
    }

    /// The pair ends: taken, and forgotten; neither output keeps a gain
    /// past 100 % (out_boost.rs).
    fn quick_both_take(&mut self) -> Option<(String, String)> {
        let pair = self.quick_both();
        self.gear.quick.both = None;
        self.gear.quick.both_known = true;
        self.gear.quick.both_seen = false;
        self.gear.quick.out_volume = None;
        self.gear.quick.align = None;
        self.quick_echo_end();
        both_note(None);
        if let Some((a, b)) = &pair {
            let ids: Vec<String> = self
                .brain
                .as_ref()
                .map(|c| c.outputs.iter().filter(|o| &o.name == a || &o.name == b).map(|o| o.id.to_string()).collect())
                .unwrap_or_default();
            if !ids.is_empty() {
                self.quick_send("out-boost-off", ids.join("\n"));
            }
        }
        pair
    }

    /// Every look at the machine: a pair that ended elsewhere (one of the
    /// two switched off or out of reach — Golem's both.lua gives the sound
    /// to the other) is ended here too.
    pub(crate) fn quick_both_observe(&mut self) {
        if self.quick_both().is_none() {
            return;
        }
        // (No outputs read yet says nothing.)
        let Some(on) = self
            .brain
            .as_ref()
            .filter(|c| !c.outputs.is_empty())
            .map(|c| c.outputs.iter().any(|o| o.is_default && o.name == BOTH_NODE))
        else {
            return;
        };
        if on {
            if !self.gear.quick.both_seen {
                self.quick_echo_watch(ECHO_FIRST);
            }
            self.gear.quick.both_seen = true;
        } else if self.gear.quick.both_seen || !self.gear.quick.both_known {
            // (Seen and gone; or an earlier run's note with no pair playing.)
            info!("quick settings: the two outputs ended elsewhere");
            self.quick_both_take();
        }
    }

    // --- the quiet listening ---------------------------------------------------

    /// Starts the watch over (two began to play, or were just aligned).
    fn quick_echo_watch(&mut self, first: Duration) {
        let echo = &mut self.gear.quick.echo;
        echo.together = 0;
        echo.apart = None;
        self.quick_echo_timer(first);
    }

    /// The next listening in `first`, then at the watch's pace (one timer:
    /// a newer turn ends the older one's).
    fn quick_echo_timer(&mut self, first: Duration) {
        self.gear.quick.echo.turn += 1;
        let mine = self.gear.quick.echo.turn;
        let timer = calloop::timer::Timer::from_duration(first);
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if app.gear.quick.echo.turn != mine || app.quick_both().is_none() {
                return calloop::timer::TimeoutAction::Drop;
            }
            app.quick_echo_listen();
            let sure = app.gear.quick.echo.together >= ECHO_SURE;
            calloop::timer::TimeoutAction::ToDuration(if sure { ECHO_SELDOM } else { ECHO_OFTEN })
        });
    }

    /// The two ended: no watch, no pill.
    fn quick_echo_end(&mut self) {
        let echo = &mut self.gear.quick.echo;
        echo.turn += 1;
        echo.apart = None;
        if std::mem::take(&mut echo.said) {
            self.moments_echo(false);
        }
    }

    /// One quiet listening, off the loop (nothing while one runs, or while
    /// the chirps do).
    fn quick_echo_listen(&mut self) {
        if self.gear.quick.echo.busy || self.gear.quick.align == Some(Align::Listening) {
            return;
        }
        self.gear.quick.echo.busy = true;
        self.desktop_off_loop(
            || crate::out_align::listen(BOTH_NODE),
            move |app, step| {
                use crate::out_align::Step;
                let now = Instant::now();
                app.gear.quick.echo.busy = false;
                // (The two ended, or the chirps ran meanwhile: it says nothing.)
                if app.quick_both().is_none() || app.gear.quick.align == Some(Align::Listening) {
                    return;
                }
                let echo = &mut app.gear.quick.echo;
                info!("quick settings: listened to the two: {step:?}");
                match step {
                    Step::Unknown => {}
                    Step::Together | Step::Apart(..=ECHO_MIN) => {
                        echo.together = echo.together.saturating_add(1);
                        echo.apart = None;
                        if std::mem::take(&mut echo.said) {
                            info!("quick settings: the two play together again");
                            app.moments_echo(false);
                        }
                    }
                    Step::Apart(ms) => {
                        echo.together = 0;
                        let agrees = echo.apart.is_some_and(|was| was.abs_diff(ms) <= ECHO_AGREE);
                        echo.apart = Some(ms);
                        if echo.said {
                            // (Still apart: the pill stands.)
                        } else if !agrees {
                            // Heard apart once: again soon, to be sure.
                            app.quick_echo_timer(ECHO_AGAIN);
                        } else if echo.hush.is_none_or(|until| now >= until) {
                            echo.said = true;
                            info!("quick settings: the two are heard {ms} ms apart: the pill");
                            app.moments_echo(true);
                        }
                    }
                }
            },
        );
    }

    /// What the aligning says of itself while it runs or failed (the echo
    /// pill's words then).
    pub(crate) fn quick_align_words(&self) -> Option<&'static str> {
        match self.gear.quick.align {
            Some(Align::Listening) => Some(tr("Listening…")),
            Some(Align::Unheard) => Some(tr("Could not hear both. Turn them up and try again")),
            _ => None,
        }
    }

    /// ALIGN THE TWO: a chirp through each, the microphone listening
    /// (out_align.rs, off the loop, about six seconds); the one heard later
    /// is told so, and PipeWire holds the other back.
    pub(crate) fn quick_align(&mut self) {
        if self.gear.quick.align == Some(Align::Listening) {
            return;
        }
        let outputs = self.brain.as_ref().map(|c| c.outputs.clone()).unwrap_or_default();
        let on = outputs.iter().any(|o| o.is_default && o.name == BOTH_NODE);
        let Some((a, b)) = self.quick_both().filter(|_| on) else { return };
        let side = |name: &str| outputs.iter().find(|o| o.name == name).map(|o| (o.id, o.muted));
        let (Some((a_id, a_muted)), Some((b_id, b_muted))) = (side(&a), side(&b)) else { return };
        info!("quick settings: aligning {a} and {b}");
        self.gear.quick.align = Some(Align::Listening);
        self.desktop_off_loop(
            move || {
                use crate::out_align::{measure, told_ms, Side};
                let heard = measure(&Side { id: a_id, muted: a_muted }, &Side { id: b_id, muted: b_muted });
                // (What each is told NOW, from its node: WirePlumber gives a
                // Bluetooth output's back by itself.)
                (heard, (told_ms(a_id), told_ms(b_id)))
            },
            move |app, (heard, was)| {
                // (The pair ended meanwhile: nothing to say, nothing to keep.)
                if app.gear.quick.align != Some(Align::Listening) {
                    return;
                }
                app.gear.quick.align = Some(match heard {
                    crate::out_align::Heard::Unheard => Align::Unheard,
                    // (A Bluetooth speaker wanders some ms by itself.)
                    crate::out_align::Heard::Apart(ms) if ms.abs() < ALIGNED_MS => Align::Already,
                    crate::out_align::Heard::Apart(ms) => {
                        let now = crate::out_align::settle(was.0, was.1, ms);
                        info!("quick settings: the second plays {ms:.0} ms after the first; told {was:?} → {now:?}");
                        crate::out_boost::note_late(&a, now.0);
                        crate::out_boost::note_late(&b, now.1);
                        app.quick_send("out-delays", format!("{a_id} {}\n{b_id} {}", now.0, now.1));
                        Align::Done
                    }
                });
                info!("quick settings: aligning ended {:?} ({heard:?})", app.gear.quick.align);
                // The pill goes with an answer (found together after all: not
                // shown again for a while); the watch begins again.
                match app.gear.quick.align {
                    Some(Align::Done | Align::Already) => {
                        if app.gear.quick.align == Some(Align::Already) {
                            app.gear.quick.echo.hush = Some(Instant::now() + ECHO_HUSH);
                        }
                        if std::mem::take(&mut app.gear.quick.echo.said) {
                            app.moments_echo(false);
                        }
                        app.quick_echo_watch(ECHO_OFTEN);
                    }
                    _ => app.schedule_moments_frame(),
                }
                app.gear_changed();
            },
        );
        self.gear_changed();
    }

    /// One of the two's own level: what the hand says now, else what it was
    /// given past 100 % (its volume says 100 % then), else its volume.
    fn quick_out_level(&self, o: &options_engine::AudioSink) -> f32 {
        if let Some((_, v)) = held(self.gear.quick.out_volume).filter(|(id, _)| *id == o.id) {
            return v;
        }
        let volume = o.volume_pct as f32 / 100.0;
        match crate::out_boost::kept(&o.name) {
            Some(kept) if kept > 1.0 && o.volume_pct == 100 => kept,
            _ => volume.min(crate::out_boost::MAX),
        }
    }

    // --- the page --------------------------------------------------------------

    /// SOUND AND SCREEN, then the MODES of this thread's own: the machine page
    /// puts them after its first two rows and adds its own modes after.
    pub(crate) fn quick_items(&self) -> Vec<Item> {
        let mut items = vec![Item::Heading { text: tr("Sound and screen").into(), busy: false }];
        if let Some((level, muted)) = self.quick_volume() {
            items.push(Item::Level {
                hit: quick(QuickHit::Volume),
                glyph: if muted || level <= 0.0 {
                    G_VOLUME_OFF
                } else if level < 0.4 {
                    G_VOLUME_LOW
                } else {
                    G_VOLUME
                },
                glyph_hit: quick(QuickHit::Mute),
                value: level.min(1.0),
                word: if muted { tr("Muted").to_owned() } else { format!("{:.0}%", level * 100.0) },
                word_hit: Hit::None,
                word_on: false,
                quiet: muted,
                middle: false,
            });
            let out = self.brain.as_ref().and_then(|c| c.default_output());
            let picked = held(self.gear.quick.output);
            let name = picked
                .and_then(|id| self.brain.as_ref()?.outputs.iter().find(|o| o.id == id))
                .or(out)
                .map(|o| self.sound_label(o));
            if let Some(name) = name {
                items.push(Item::Row {
                    hit: quick(QuickHit::Output),
                    more: Some((quick(QuickHit::Output), crate::gear::G_GO)),
                    // (No symbol: its words under the level's track.)
                    tile: Some(""),
                    title: name,
                    sub: String::new(),
                    tone: Tone::Normal,
                    trail: Trail::None,
                    sel: false,
                });
            }
            // AirPods playing: their noise control and batteries, their page.
            if let Some((_, pods)) = self.quick_pods() {
                items.push(Item::Row {
                    hit: quick(QuickHit::Pods),
                    more: Some((quick(QuickHit::Pods), crate::gear::G_GO)),
                    tile: Some(""),
                    title: pods.noise.map_or_else(|| tr("Noise control").to_owned(), |n| tr(n.words()).to_owned()),
                    sub: batteries_line(&pods),
                    tone: Tone::Normal,
                    trail: Trail::None,
                    sel: false,
                });
            }
            // The equalizer: what it is set to, its page.
            if let Some((_, _, eq)) = self.quick_eq() {
                items.push(Item::Row {
                    hit: quick(QuickHit::Eq),
                    more: Some((quick(QuickHit::Eq), crate::gear::G_GO)),
                    tile: Some(""),
                    title: tr("Equalizer").to_owned(),
                    sub: tr(eq.summary()).to_owned(),
                    tone: Tone::Normal,
                    trail: Trail::None,
                    sel: false,
                });
            }
        }
        if let Some(level) = self.quick_bright() {
            let auto = crate::gear_pages::autobright_can();
            items.push(Item::Level {
                hit: quick(QuickHit::Bright),
                glyph: G_BRIGHT,
                glyph_hit: Hit::None,
                value: level,
                word: if auto { tr("Auto").to_owned() } else { format!("{:.0}%", level * 100.0) },
                word_hit: if auto { quick(QuickHit::BrightAuto) } else { Hit::None },
                word_on: auto && crate::gear_pages::autobright_on(),
                quiet: false,
                middle: false,
            });
        }
        if let Some(muted) = self.quick_mic_muted() {
            items.push(switch_row(
                if muted { G_MIC_OFF } else { G_MIC },
                tr("Microphone"),
                tr(if muted { "Muted for every app" } else { "Apps can hear you" }).to_owned(),
                !muted,
                quick(QuickHit::Mic),
            ));
        }
        items.push(Item::Heading { text: tr("Modes").into(), busy: false });
        items.push(switch_row(
            G_NIGHT,
            tr("Night light"),
            tr("Warmer colours, easier on the eyes").to_owned(),
            self.night_on(),
            quick(QuickHit::Night),
        ));
        items.push(switch_row(
            G_DARK,
            tr("Dark mode"),
            if Self::look_follows_sun() { tr("Follows the sun now").to_owned() } else { String::new() },
            crate::look::dark(),
            quick(QuickHit::Dark),
        ));
        items.push(switch_row(
            G_DND,
            tr("Do not disturb"),
            tr("Notifications wait in the bell").to_owned(),
            self.notif_muted(),
            quick(QuickHit::Dnd),
        ));
        items
    }

    /// An output's or a microphone's name as the lists say it ("This
    /// computer's speakers", a screen by its own name — `sound_names.rs`).
    /// The outputs a choice is offered between — the gear's output page and
    /// the playing box's "Sound plays through" both list these: id, name, and
    /// whether it plays now (each of the two while two play; a pick just made
    /// counts at once).
    pub(crate) fn sound_outputs_now(&self) -> Vec<(u32, String, bool)> {
        let outputs = self.brain.as_ref().map(|c| c.outputs.clone()).unwrap_or_default();
        let both_on = outputs.iter().any(|o| o.is_default && o.name == BOTH_NODE);
        let pair = self.quick_both().filter(|_| both_on);
        let picked = held(self.gear.quick.output);
        outputs
            .iter()
            .filter(|o| (o.plugged || o.is_default) && o.name != BOTH_NODE)
            .map(|o| {
                let on = match &pair {
                    Some((a, b)) => &o.name == a || &o.name == b,
                    None => picked.map_or(o.is_default, |id| id == o.id),
                };
                (o.id, self.sound_label(o), on)
            })
            .collect()
    }

    pub(crate) fn sound_label(&self, o: &options_engine::AudioSink) -> String {
        let screens = crate::sound_names::external_screens(&self.output_state);
        let screen_outputs = self
            .brain
            .as_ref()
            .map_or(0, |c| c.outputs.iter().filter(|s| s.kind == "screen" && s.plugged).count());
        crate::sound_names::label_of(&o.name, &o.kind, &o.description, o.screen, &screens, screen_outputs)
    }

    /// Where the sound plays: every output, the one in use ticked; then the
    /// headphones and speakers that are paired but not connected (a click
    /// connects them, and they take the sound); then the microphone.
    pub(crate) fn quick_output_view(&self) -> View {
        let outputs = self.brain.as_ref().map(|c| c.outputs.clone()).unwrap_or_default();
        let inputs = self.brain.as_ref().map(|c| c.inputs.clone()).unwrap_or_default();
        let picked = held(self.gear.quick.output);
        let mut items = vec![Item::Heading { text: tr("Sound plays through").into(), busy: false }];
        // A screen output with no screen, a jack with nothing in it: not
        // listed (the one in use always is).
        // Two at once: the combined output stands for the two it plays on,
        // which are ticked in its place; it is not listed itself.
        let both_on = outputs.iter().any(|o| o.is_default && o.name == BOTH_NODE);
        let pair = self.quick_both().filter(|_| both_on);
        let shown: Vec<_> = outputs
            .into_iter()
            .filter(|o| o.plugged || o.is_default)
            .filter(|o| o.name != BOTH_NODE || pair.is_none())
            .collect();
        if shown.is_empty() {
            items.push(Item::Empty(tr("Nothing to play sound through").into()));
        }
        let known: Vec<crate::bt_reach::Dev> =
            self.gear.reach.as_ref().and_then(|r| r.shared.lock().ok().map(|s| s.devices.clone())).unwrap_or_default();
        let icon_of = |name: &str| {
            let address = crate::sound_names::bt_address(name)?;
            known.iter().find(|d| d.address == address).and_then(|d| crate::sound_names::bt_glyph(&d.icon))
        };
        // A Bluetooth output's battery under its name, where it tells one.
        let battery_of = |name: &str| {
            let address = crate::sound_names::bt_address(name)?;
            known.iter().find(|d| d.address == address).and_then(|d| d.battery)
        };
        for o in shown {
            let in_pair = pair.as_ref().is_some_and(|(a, b)| &o.name == a || &o.name == b);
            let on = if pair.is_some() { in_pair } else { picked.map_or(o.is_default, |id| id == o.id) };
            // One playing: every other output can play too ("+"). Two
            // playing: each of them can stop ("×").
            let more = if in_pair {
                Some((quick(QuickHit::BothStop(o.id)), G_STOP_HERE))
            } else if !both_on && !on && o.name != BOTH_NODE {
                Some((quick(QuickHit::BothAdd(o.id)), G_ALSO))
            } else {
                None
            };
            items.push(Item::Row {
                hit: quick(QuickHit::OutputPick(o.id)),
                more,
                tile: Some(icon_of(&o.name).unwrap_or_else(|| crate::sound_names::glyph(&o.kind, &o.description))),
                title: self.sound_label(&o),
                sub: battery_of(&o.name).map(|b| crate::i18n::fill(tr("Battery {pct} %"), &[("pct", &b)])).unwrap_or_default(),
                tone: Tone::Normal,
                trail: if on { Trail::Glyph(G_CHECK) } else { Trail::None },
                sel: false,
            });
            // Two playing: each one's own volume under it (the volume on the
            // first page is the two together).
            if in_pair {
                let level = self.quick_out_level(&o);
                items.push(Item::Level {
                    hit: quick(QuickHit::OutVolume(o.id)),
                    glyph: if level <= 0.0 {
                        G_VOLUME_OFF
                    } else if level < 0.4 {
                        G_VOLUME_LOW
                    } else {
                        G_VOLUME
                    },
                    glyph_hit: Hit::None,
                    value: crate::out_boost::track_of(level),
                    word: format!("{:.0}%", level * 100.0),
                    word_hit: Hit::None,
                    word_on: false,
                    quiet: false,
                    middle: false,
                });
            }
        }
        // Two playing: heard together? (The microphone says.)
        if pair.is_some() {
            let (sub, tone) = match self.gear.quick.align {
                None => (tr("Two short sounds, heard with the microphone"), Tone::Normal),
                Some(Align::Listening) => (tr("Listening…"), Tone::Busy),
                Some(Align::Done) => (tr("Now they play together"), Tone::Normal),
                Some(Align::Already) => (tr("They already play together"), Tone::Normal),
                Some(Align::Unheard) => (tr("Could not hear both. Turn them up and try again"), Tone::Warn),
            };
            items.push(Item::Row {
                hit: quick(QuickHit::Align),
                more: None,
                tile: None,
                title: tr("Align the two").to_owned(),
                sub: sub.to_owned(),
                tone,
                trail: Trail::None,
                sel: false,
            });
        }
        let away: Vec<crate::bt_reach::Dev> = self
            .gear
            .reach
            .as_ref()
            .and_then(|r| r.shared.lock().ok().map(|s| s.devices.clone()))
            .unwrap_or_default()
            .into_iter()
            .filter(|d| d.paired && !d.connected && d.reachable())
            .collect();
        for d in away {
            let Some(n) = address_number(&d.address) else { continue };
            let name = crate::sound_names::tidy(&d.name);
            items.push(Item::Row {
                hit: quick(QuickHit::Reach(n)),
                more: None,
                tile: Some(crate::sound_names::bt_glyph(&d.icon).unwrap_or_else(|| crate::sound_names::glyph("bluetooth", &name))),
                title: name,
                sub: tr("Not connected · click to connect and play").into(),
                tone: Tone::Normal,
                trail: Trail::None,
                sel: false,
            });
        }
        // THE MICROPHONE: a headset's own mic is never taken by itself (it
        // would drop the music to call quality — Golem's sound/follow.lua),
        // so this is where it is chosen.
        let mics: Vec<_> = inputs.into_iter().filter(|i| i.plugged || i.is_default).collect();
        if mics.len() > 1 {
            let picked = held(self.gear.quick.input);
            items.push(Item::Heading { text: tr("Microphone").into(), busy: false });
            for i in mics {
                let on = picked.map_or(i.is_default, |id| id == i.id);
                items.push(Item::Row {
                    hit: quick(QuickHit::InputPick(i.id)),
                    more: None,
                    tile: Some(crate::sound_names::glyph(&i.kind, &i.description)),
                    title: self.sound_label(&i),
                    sub: if i.kind == "headset" {
                        tr("Calls sound like a phone while it is in use").into()
                    } else {
                        String::new()
                    },
                    tone: Tone::Normal,
                    trail: if on { Trail::Glyph(G_CHECK) } else { Trail::None },
                    sel: false,
                });
            }
        }
        View {
            strip: vec![crate::gear::btn(Hit::Back, crate::gear::G_BACK)],
            items,
            ..View::default()
        }
    }

    /// The AirPods the sound plays through now (their address), and what they
    /// have told.
    pub(crate) fn quick_pods(&self) -> Option<(String, Pods)> {
        let out = self.brain.as_ref().and_then(|c| c.default_output())?;
        let address = bluez_address(&out.name)?;
        let pods = self.gear.pods.as_ref()?.pods(&address)?;
        Some((address, pods))
    }

    /// Tell the AirPods' worker which Apple headphones BlueZ has connected.
    pub(crate) fn pods_follow(&mut self) {
        let Some(reach) = self.gear.reach.as_ref() else { return };
        let list: Vec<String> = reach
            .shared
            .lock()
            .map(|s| s.devices.iter().filter(|d| d.connected && d.audio && d.apple).map(|d| d.address.clone()).collect())
            .unwrap_or_default();
        if let Some(p) = self.gear.pods.as_mut() {
            p.watch(&list);
        }
    }

    /// THE AIRPODS' PAGE: each bud's and the case's battery and where each
    /// bud is, the noise control (the mode in use ticked; Adaptive's level
    /// under it while it is the mode), the listening switches, the model.
    pub(crate) fn quick_pods_view(&self) -> View {
        let back = vec![crate::gear::btn(Hit::Back, crate::gear::G_BACK)];
        let Some((_, pods)) = self.quick_pods() else {
            return View { strip: back, items: vec![Item::Empty(tr("Not connected").into())], ..View::default() };
        };
        let name = if pods.name.is_empty() { "AirPods".to_owned() } else { pods.name.clone() };
        let mut items = vec![Item::Heading { text: name, busy: false }];
        for (key, charge, ear) in [
            (tr("Left"), pods.left, pods.ear(false)),
            (tr("Right"), pods.right, pods.ear(true)),
            (tr("Case"), pods.case, None),
        ] {
            if charge.is_none() && ear.is_none() {
                continue;
            }
            items.push(Item::Kv { hit: None, key: key.to_owned(), value: bud_words(charge, ear) });
        }
        items.push(Item::Heading { text: tr("Noise control").into(), busy: false });
        for n in Noise::ALL {
            items.push(Item::Row {
                hit: quick(QuickHit::PodsNoise(n.byte())),
                more: None,
                tile: Some(""),
                title: tr(n.words()).to_owned(),
                sub: String::new(),
                tone: Tone::Normal,
                trail: if pods.noise == Some(n) { Trail::Glyph(G_CHECK) } else { Trail::None },
                sel: false,
            });
            if n == Noise::Adaptive && pods.noise == Some(Noise::Adaptive) {
                if let Some(level) = pods.adaptive_level {
                    items.push(Item::Level {
                        hit: quick(QuickHit::PodsAdaptive),
                        glyph: "",
                        glyph_hit: Hit::None,
                        value: f32::from(level) / 100.0,
                        word: fill(tr("Noise reduction {n}%"), &[("n", &level)]),
                        word_hit: Hit::None,
                        word_on: false,
                        quiet: false,
                        middle: false,
                    });
                }
            }
        }
        let switches = [
            (crate::airpods::CONVERSATION, "Conversation awareness", "Lowers the sound when you speak"),
            (crate::airpods::PERSONAL_VOLUME, "Personalized volume", "Sets the volume by what is around you"),
            (crate::airpods::ONE_BUD, "Noise cancelling with one AirPod", "Also with only one in"),
        ];
        if switches.iter().any(|(id, _, _)| pods.switch(*id).is_some()) {
            items.push(Item::Heading { text: tr("Listening").into(), busy: false });
        }
        for (id, title, sub) in switches {
            if let Some(on) = pods.switch(id) {
                items.push(switch_row("", tr(title), tr(sub).to_owned(), on, quick(QuickHit::PodsSwitch(id))));
            }
        }
        // (Not the model number the AirPods give: it is the bud that carries
        // the link — A3047 one minute, A3048 the next.)
        if !pods.firmware.is_empty() {
            items.push(Item::Note(fill(tr("Firmware {version}"), &[("version", &pods.firmware)])));
        }
        View { strip: back, items, ..View::default() }
    }

    /// `debug-gear pods <id> <v>`: as the page's control would.
    pub(crate) fn pods_debug_set(&mut self, id: u8, v: u8) {
        self.pods_set(id, v);
        self.gear_changed();
    }

    /// The hand set one of the AirPods' settings.
    fn pods_set(&mut self, id: u8, v: u8) {
        let Some((address, pods)) = self.quick_pods() else { return };
        let same = match id {
            crate::airpods::NOISE => pods.noise.map(Noise::byte) == Some(v),
            crate::airpods::ADAPTIVE_LEVEL => pods.adaptive_level == Some(v),
            _ => false,
        };
        if same {
            return;
        }
        if let Some(p) = self.gear.pods.as_mut() {
            p.set(&address, id, v);
        }
    }

    /// The default output's node name and id, and its equalizer — as the
    /// hand set it lately, else as kept.
    fn quick_eq(&self) -> Option<(String, u32, crate::eq::Eq)> {
        let out = self.brain.as_ref().and_then(|c| c.default_output())?;
        let (node, id) = (out.name.clone(), out.id);
        if let Some(((n, eq), _)) = self.gear.quick.eq.as_ref().filter(|(_, at)| at.elapsed() < HOLD) {
            if *n == node {
                return Some((node, id, eq.clone()));
            }
        }
        let mut read = self.gear.quick.eq_read.borrow_mut();
        let fresh = read.as_ref().is_some_and(|(n, _, at)| *n == node && at.elapsed() < Duration::from_secs(1));
        if !fresh {
            *read = Some((node.clone(), crate::eq::load(&node), Instant::now()));
        }
        read.as_ref().map(|(_, eq, _)| (node, id, eq.clone()))
    }

    /// THE EQUALIZER'S PAGE: on or off, the three tone controls, the presets
    /// (the one in use ticked), and the whole curve in Controls.
    pub(crate) fn quick_eq_view(&self) -> View {
        let mut items = Vec::new();
        let Some((_, _, eq)) = self.quick_eq() else {
            items.push(Item::Empty(tr("Nothing to play sound through").into()));
            return View { strip: vec![crate::gear::btn(Hit::Back, crate::gear::G_BACK)], items, ..View::default() };
        };
        // (Said as the output list says it: "This computer's speakers".)
        let name = self.brain.as_ref().and_then(|c| c.default_output()).map(|o| self.sound_label(o)).unwrap_or_default();
        items.push(Item::Heading { text: name, busy: false });
        items.push(Item::Row {
            hit: quick(QuickHit::EqOn),
            more: None,
            tile: Some(""),
            title: tr("Equalizer").to_owned(),
            sub: tr(eq.summary()).to_owned(),
            tone: Tone::Normal,
            trail: Trail::Switch(eq.on),
            sel: false,
        });
        for (i, (g, word)) in eq.tone().into_iter().zip(["Bass", "Mids", "Treble"]).enumerate() {
            let level = if g.abs() < 0.05 { "0".to_owned() } else { format!("{}{}", if g > 0.0 { "+" } else { "−" }, (g.abs() * 10.0).round() / 10.0) };
            items.push(Item::Level {
                hit: quick(QuickHit::EqTone(i as u8)),
                glyph: "",
                glyph_hit: Hit::None,
                value: (g + crate::eq::G_MAX) / (2.0 * crate::eq::G_MAX),
                word: format!("{} {level}", tr(word)),
                word_hit: Hit::None,
                word_on: false,
                quiet: !eq.on,
                middle: true,
            });
        }
        items.push(Item::Heading { text: tr("Presets").into(), busy: false });
        for (i, (preset, _)) in crate::eq::PRESETS.iter().enumerate() {
            items.push(Item::Row {
                hit: quick(QuickHit::EqPreset(i as u8)),
                more: None,
                tile: Some(""),
                title: tr(preset).to_owned(),
                sub: String::new(),
                tone: Tone::Normal,
                trail: if eq.on && eq.preset() == Some(*preset) { Trail::Glyph(G_CHECK) } else { Trail::None },
                sel: false,
            });
        }
        items.push(Item::Row {
            hit: quick(QuickHit::EqMore),
            more: Some((quick(QuickHit::EqMore), crate::gear::G_GO)),
            tile: Some(""),
            title: tr("More…").to_owned(),
            sub: tr("The whole curve, band by band").to_owned(),
            tone: Tone::Normal,
            trail: Trail::None,
            sel: false,
        });
        View {
            strip: vec![crate::gear::btn(Hit::Back, crate::gear::G_BACK)],
            items,
            ..View::default()
        }
    }

    /// The hand changed the default output's equalizer: shown at once, kept
    /// and heard through the quick thread (`eq_page::apply`, "eq-quick").
    fn quick_eq_set(&mut self, f: impl FnOnce(&mut crate::eq::Eq), what: &str, arg: String) {
        let Some((node, id, mut eq)) = self.quick_eq() else { return };
        f(&mut eq);
        eq.settle();
        self.gear.quick.eq = Some(((node.clone(), eq), Instant::now()));
        self.quick_send("eq-quick", format!("{node}|{id}|{what}|{arg}"));
        self.gear_changed();
    }

    // --- what a click does -----------------------------------------------------

    pub(crate) fn quick_settings_click(&mut self, hit: QuickHit) {
        match hit {
            QuickHit::Volume => self.quick_level_to_ptr(Level::Volume),
            QuickHit::Bright => self.quick_level_to_ptr(Level::Bright),
            QuickHit::Mute => {
                let muted = self.quick_volume().is_some_and(|(_, m)| m);
                self.gear.quick.muted = Some((!muted, Instant::now()));
                self.quick_send("mute", if muted { "off" } else { "on" }.into());
            }
            QuickHit::Output => {
                self.gear.quick.output_page = true;
                self.gear.arm = None;
                self.gear_show_view();
            }
            QuickHit::OutputPick(id) => {
                info!("quick settings: sound through {id}");
                // One picked while two play: the pair ends, that one plays.
                let pair = self.quick_both_take().is_some();
                if pair {
                    self.quick_send("both-off", String::new());
                }
                self.gear.quick.output = Some((id, Instant::now()));
                // Pause while switching (Controls → Bluetooth): what plays
                // waits for the new output (switch_pause.rs). Not after a
                // pair: "both-off" must go first, on the quick thread.
                if pair || self.settings.switch_pause_off {
                    self.quick_send("sink", id.to_string());
                } else {
                    crate::switch_pause::pick(id);
                }
            }
            QuickHit::BothAdd(id) => {
                let outputs = self.brain.as_ref().map(|c| c.outputs.clone()).unwrap_or_default();
                let now = outputs.iter().find(|o| o.is_default && o.name != BOTH_NODE).map(|o| o.name.clone());
                let also = outputs.iter().find(|o| o.id == id).map(|o| o.name.clone());
                if let (Some(a), Some(b)) = (now, also) {
                    info!("quick settings: playing on {a} and {b}");
                    self.gear.quick.both = Some((a.clone(), b.clone()));
                    self.gear.quick.both_known = true;
                    self.gear.quick.both_seen = false;
                    both_note(Some((&a, &b)));
                    self.quick_send("both", format!("{a}\n{b}"));
                    // Each of the two at the level it was given as one of
                    // two before (out_boost.rs).
                    let levels: Vec<String> = outputs
                        .iter()
                        .filter(|o| o.name == a || o.name == b)
                        .filter_map(|o| crate::out_boost::kept(&o.name).map(|l| format!("{} {l:.3}", o.id)))
                        .collect();
                    if !levels.is_empty() {
                        self.quick_send("out-levels", levels.join("\n"));
                    }
                    // And each told how much later than it says it is, so
                    // the two play together (the echo).
                    let late: Vec<String> = outputs
                        .iter()
                        .filter(|o| o.name == a || o.name == b)
                        .filter_map(|o| crate::out_boost::late_ms(&o.name).map(|ms| format!("{} {ms}", o.id)))
                        .collect();
                    if !late.is_empty() {
                        self.quick_send("out-delays", late.join("\n"));
                    }
                }
            }
            QuickHit::BothStop(id) => {
                let outputs = self.brain.as_ref().map(|c| c.outputs.clone()).unwrap_or_default();
                let stopped = outputs.iter().find(|o| o.id == id).map(|o| o.name.clone());
                let keep = self.quick_both_take().and_then(|(a, b)| {
                    let other = if stopped.as_deref() == Some(a.as_str()) { b } else { a };
                    outputs.iter().find(|o| o.name == other).map(|o| o.id)
                });
                info!("quick settings: {stopped:?} stops; one output again");
                self.quick_send("both-off", keep.map(|k| k.to_string()).unwrap_or_default());
                if let Some(k) = keep {
                    self.gear.quick.output = Some((k, Instant::now()));
                }
            }
            QuickHit::InputPick(id) => {
                info!("quick settings: microphone {id}");
                self.gear.quick.input = Some((id, Instant::now()));
                self.quick_send("source", id.to_string());
            }
            QuickHit::Reach(n) => {
                let path = self.gear.reach.as_ref().and_then(|r| {
                    let s = r.shared.lock().ok()?;
                    s.devices.iter().find(|d| address_number(&d.address) == Some(n)).map(|d| d.path.clone())
                });
                if let (Some(path), Some(r)) = (path, self.gear.reach.as_ref()) {
                    info!("quick settings: connect {path}");
                    r.send(crate::bt_reach::ReachCommand::Connect(path));
                }
            }
            QuickHit::Eq => {
                self.gear.quick.eq_page = true;
                self.gear.arm = None;
                self.gear_show_view();
            }
            QuickHit::EqOn => {
                let on = !self.quick_eq().is_some_and(|(_, _, eq)| eq.on);
                self.quick_eq_set(|eq| eq.on = on, "on", if on { "on" } else { "off" }.into());
            }
            QuickHit::EqTone(i) => self.quick_level_to_ptr(Level::Tone(i)),
            QuickHit::EqPreset(i) => {
                if let Some((name, _)) = crate::eq::PRESETS.get(usize::from(i)) {
                    self.quick_eq_set(|eq| eq.set_preset(name), "preset", (*name).to_owned());
                }
            }
            QuickHit::EqMore => {
                self.set_stats_box(false);
                self.show_control("Equalizer");
            }
            QuickHit::Pods => {
                self.gear.quick.pods_page = true;
                self.gear.arm = None;
                self.gear_show_view();
            }
            QuickHit::PodsNoise(b) => self.pods_set(crate::airpods::NOISE, b),
            QuickHit::PodsAdaptive => self.quick_level_to_ptr(Level::Adaptive),
            QuickHit::OutVolume(id) => self.quick_level_to_ptr(Level::Out(id)),
            QuickHit::Align => self.quick_align(),
            QuickHit::PodsSwitch(id) => {
                if let Some(on) = self.quick_pods().and_then(|(_, p)| p.switch(id)) {
                    self.pods_set(id, if on { 2 } else { 1 });
                }
            }
            QuickHit::BrightAuto => self.sys_click(crate::gear_pages::SysHit::AutoBright),
            QuickHit::Mic => {
                let muted = self.quick_mic_muted().unwrap_or(false);
                self.gear.quick.mic_muted = Some((!muted, Instant::now()));
                self.quick_send("mic-mute", if muted { "off" } else { "on" }.into());
            }
            QuickHit::Night => {
                if self.night_on() {
                    self.gear.quick.night_was = self.screen.temperature_k;
                    self.set_screen_temperature(crate::screen::NEUTRAL_K);
                } else {
                    let k = self.gear.quick.night_was.unwrap_or(NIGHT_K);
                    self.set_screen_temperature(k);
                }
            }
            QuickHit::Dark => {
                let dark = !crate::look::dark();
                self.colors_dark_all(dark);
            }
            QuickHit::Dnd => self.toggle_notif_mute(),
        }
        self.gear_changed();
    }

    /// Back from the output page; whether it was up.
    pub(crate) fn quick_back(&mut self) -> bool {
        let output = std::mem::take(&mut self.gear.quick.output_page);
        let eq = std::mem::take(&mut self.gear.quick.eq_page);
        let pods = std::mem::take(&mut self.gear.quick.pods_page);
        output || eq || pods
    }

    // --- a level in the hand ---------------------------------------------------

    fn quick_level_set(&mut self, level: Level, v: f32) {
        let v = v.clamp(0.0, 1.0);
        let now = Instant::now();
        match level {
            Level::Volume => {
                self.gear.quick.volume = Some((v, now));
                // (Setting a level is wanting to hear it: `apply` unmutes.)
                self.gear.quick.muted = Some((false, now));
                self.quick_send("volume", format!("{v:.3}"));
            }
            Level::Bright => {
                // (Never quite dark: a screen at 0 shows nothing to set it back with.)
                let v = v.max(0.02);
                self.gear.quick.bright = Some((v, now));
                self.quick_send("brightness", format!("{:.0}", v * 100.0));
            }
            // A tone control: −12…+12 dB, in half dB.
            Level::Tone(i) => {
                let g = ((v * 2.0 - 1.0) * crate::eq::G_MAX * 2.0).round() / 2.0;
                self.quick_eq_set(|eq| eq.set_tone(usize::from(i), g), "tone", format!("{i}:{g}"));
                return;
            }
            Level::Adaptive => {
                self.pods_set(crate::airpods::ADAPTIVE_LEVEL, (v * 100.0).round() as u8);
            }
            // (Its track runs to 200 %: out_boost.rs.)
            Level::Out(id) => {
                let level = crate::out_boost::level_at(v);
                self.gear.quick.out_volume = Some(((id, level), now));
                if let Some(o) = self.brain.as_ref().and_then(|c| c.outputs.iter().find(|o| o.id == id)) {
                    crate::out_boost::note(&o.name, level);
                }
                self.quick_send("out-volume", format!("{id} {level:.3}"));
            }
        }
        self.gear_changed();
    }

    fn quick_level_to_ptr(&mut self, level: Level) {
        if let Some(v) = self.gear_level_at_ptr(&level.hit()) {
            self.quick_level_set(level, v);
        }
    }

    /// A left press on the banner: on a level's track it takes hold of it
    /// (a drag follows the pointer until the release). Whether it did.
    pub(crate) fn quick_press(&mut self) -> bool {
        let level = match self.gear_hit_now() {
            Hit::Quick(QuickHit::Volume) => Level::Volume,
            Hit::Quick(QuickHit::Bright) => Level::Bright,
            Hit::Quick(QuickHit::EqTone(i)) => Level::Tone(i),
            Hit::Quick(QuickHit::PodsAdaptive) => Level::Adaptive,
            Hit::Quick(QuickHit::OutVolume(id)) => Level::Out(id),
            _ => return false,
        };
        self.gear.quick.drag = Some(level);
        self.quick_level_to_ptr(level);
        true
    }

    /// The pointer moved: a level in the hand follows it.
    pub(crate) fn quick_motion(&mut self) {
        if let Some(level) = self.gear.quick.drag {
            self.quick_level_to_ptr(level);
        }
    }

    /// The release ends the hold (the click that follows sets the level once more).
    pub(crate) fn quick_release(&mut self) {
        self.gear.quick.drag = None;
    }

    /// The wheel over a level: a notch is `NOTCH` of it, up = more. Whether it
    /// was over one.
    pub(crate) fn quick_wheel(&mut self, value: f32) -> bool {
        let (level, now) = match self.gear_hit_now() {
            Hit::Quick(QuickHit::Volume | QuickHit::Mute) => (Level::Volume, self.quick_volume().map(|v| v.0)),
            Hit::Quick(QuickHit::Bright | QuickHit::BrightAuto) => (Level::Bright, self.quick_bright()),
            Hit::Quick(QuickHit::EqTone(i)) => {
                let g = self.quick_eq().map(|(_, _, eq)| eq.tone()[usize::from(i).min(2)]);
                (Level::Tone(i), g.map(|g| (g + crate::eq::G_MAX) / (2.0 * crate::eq::G_MAX)))
            }
            Hit::Quick(QuickHit::PodsAdaptive) => {
                (Level::Adaptive, self.quick_pods().and_then(|(_, p)| p.adaptive_level).map(|l| f32::from(l) / 100.0))
            }
            Hit::Quick(QuickHit::OutVolume(id)) => {
                let level = self.brain.as_ref().and_then(|c| c.outputs.iter().find(|o| o.id == id)).map(|o| self.quick_out_level(o));
                (Level::Out(id), level.map(crate::out_boost::track_of))
            }
            _ => return false,
        };
        let Some(now) = now else { return true };
        self.quick_level_set(level, now.min(1.0) - value / NOTCH_UNITS * NOTCH);
        true
    }
}

/// A Bluetooth output's node ("bluez_output.38_C4_3A_49_7B_19.1") → its
/// device's address ("38:C4:3A:49:7B:19").
fn bluez_address(node: &str) -> Option<String> {
    let rest = node.strip_prefix("bluez_output.")?;
    let a = rest.get(..17)?.replace('_', ":");
    (a.len() == 17 && a.split(':').all(|h| h.len() == 2 && h.chars().all(|c| c.is_ascii_hexdigit()))).then_some(a)
}

/// "Left 100% · Right 98% · Case 17%" (what is there of it).
fn batteries_line(p: &Pods) -> String {
    let parts: Vec<String> = [("Left {n}%", p.left), ("Right {n}%", p.right), ("Case {n}%", p.case)]
        .into_iter()
        .filter_map(|(words, c)| c.map(|c| fill(tr(words), &[("n", &c.level)])))
        .collect();
    parts.join(" · ")
}

/// A bud's line on the page: "100% · Charging · In the case".
fn bud_words(c: Option<Charge>, ear: Option<Ear>) -> String {
    let mut parts = Vec::new();
    if let Some(c) = c {
        parts.push(format!("{}%", c.level));
        if c.charging {
            parts.push(tr("Charging").to_owned());
        }
    }
    match ear {
        Some(Ear::In) => parts.push(tr("In ear").to_owned()),
        Some(Ear::Out) => parts.push(tr("Out of ear").to_owned()),
        Some(Ear::Case) => parts.push(tr("In the case").to_owned()),
        None => {}
    }
    if parts.is_empty() {
        tr("Not connected").to_owned()
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
mod pods_tests {
    use super::*;

    #[test]
    fn a_bluetooth_output_names_its_device() {
        assert_eq!(bluez_address("bluez_output.38_C4_3A_49_7B_19.1").as_deref(), Some("38:C4:3A:49:7B:19"));
        assert_eq!(bluez_address("bluez_output.38_C4_3A_49_7B_19.a2dp-sink").as_deref(), Some("38:C4:3A:49:7B:19"));
        assert_eq!(bluez_address("alsa_output.pci-0000_00_1f.3.analog-stereo"), None);
    }

    #[test]
    fn the_batteries_line_says_what_is_there() {
        let p = Pods { left: Some(Charge { level: 100, charging: false }), case: Some(Charge { level: 17, charging: true }), ..Pods::default() };
        assert_eq!(batteries_line(&p), "Left 100% · Case 17%");
        assert_eq!(bud_words(Some(Charge { level: 9, charging: true }), Some(Ear::Case)), "9% · Charging · In the case");
    }
}

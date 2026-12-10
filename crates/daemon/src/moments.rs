//! THE GEAR'S MOMENTS (Max, 2026-11-29/30: "i want individual pills for each
//! of the items on the gear, so each one can take the place of the gear in
//! different cases… BT connect = the pill of the gear mutates into the BT one,
//! showing the state… stays for a couple of seconds and then vanishes"; then
//! "more always-on pills… the battery during charge, to see the percentage…
//! the cpu overloaded, it can stay until it is resolved"; then "build it… the
//! animations have to be perfect and satisfying… more than one triggered at
//! the same time"). The study: Claude Doc "Gear moments: study"; the mockup the
//! motion was tuned in: artifact 8zTkEbTpZQaJuZHwzoWHzP.
//!
//! THREE KINDS, ONE BODY — the gear's own pill, changing (Max, 2026-11-30:
//! "I want to see a real mutation of the gear pill into the other pill and
//! then the other pill mutates into the one that goes to the right revealing
//! the new gear from behind… really smooth… really satisfactory"):
//!
//! - A **moment** (something just happened: headphones on, the Wi-Fi joined)
//!   is the gear's pill CHANGING into that reading's: the gear's symbol
//!   shrinks away as the reading's grows into its place, and the body
//!   stretches open to the words as it does, uncovering them — one motion,
//!   on a GLIDE (`animation::Glide`: the bar's tempo with no jolt at its
//!   start). Folding is the same backwards. A key's answer (volume, light,
//!   microphone) follows the hand on the plain approach instead: at once.
//! - A **warning** is a moment in the bell's alarm ground: its colour at 25 %
//!   with a soft glow (the battery at its end beating, as the bell does).
//! - A **live pill** (what goes on for a while: charging, the CPU overloaded,
//!   memory nearly full, the network lost) arrives as a moment; when its time
//!   is over the moment's body TURNS INTO ITS PILL — the words giving way to
//!   the figure as it shrinks — and sets off to its place beside the gear,
//!   the gear born again behind it (a dot growing into the circle, its edge
//!   on the pill's, never under it). It stands there, a pill of its own,
//!   symbol and figure, until it is over; a change or its end is said in
//!   place, and it comes HOME the same way backwards: back over the gear's
//!   place (the gear giving way under it) and changing into the gear. The
//!   newest stands nearest the gear and the others make room — nothing ever
//!   passes over another. At most two at once; one that cannot go home (one
//!   nearer the gear, the gear busy) closes into a dot where it stands.
//!
//! Several arriving together share ONE row out of the gear, up to three,
//! 60 ms apart (the window controls' stagger), the most important nearest
//! the gear; they leave outermost first — folding into the one before, and a
//! live one turns into its pill once those after it have folded into it.
//!
//! UNDER THE HAND. The gear's circle is always the gear: the pointer on it and
//! the row folds (the live ones standing up beside it by themselves) while the readout slides out with
//! the first one's slot open — nothing is lost and the gear works as it always
//! does. On a moment's words it holds (its clock stops; at least a second more
//! once the hand leaves), and a click opens its page in the gear's box. On a
//! live pill, resting 300 ms opens its words as a reading's slot does; a click
//! opens its page.
//!
//! THE LAWS. §2 The Still Bar: a moment that only confirms waits while the
//! pointer is on the bar, and nothing beside the gear comes, goes or moves
//! under it. §7 In Front of the User: with the bar concealed (full screen, a
//! game) confirmations are dropped and warnings wait; Do not disturb drops
//! confirmations. A confirmation that cannot play within 5 s is dropped, never
//! replayed. What a moment covers leaves the bar while covered, as under the
//! readout (`options_pills`: a fade would put its glyph over the cover).

use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};

use crate::animation::{ease_toward, lerp, lerp4, settle_t, Glide, MORPH_RATE};
use crate::content::{Label, Rect, RectInst, Scene, ShadowInst};
use crate::gear::PageKind;
use crate::i18n::{fill, tr};
use crate::options::{push_neumorph, PillId, EDGE_PAD, LINE_PX, NERD, PILL_MARGIN_Y};
use crate::stats::{
    stats_lit_wash, words_off, Face, Signal, CLOSE_RATE, ICON_PX, OPEN_AFTER, OPEN_RATE, READING_GAP,
    READING_PAD, SLOT_AIR, VALUE_PX,
};
use crate::App;

/// Arrivals together come out this far apart (the window controls' stagger).
const STAGGER: Duration = Duration::from_millis(60);
/// A confirmation that could not play in this long is dropped (§7: never
/// replayed). One waiting for the hand to leave the bar is not.
const STALE: Duration = Duration::from_secs(5);
/// How long a live pill says a change or its end in place.
pub(crate) const SAID: Duration = Duration::from_millis(1600);
/// What the hand leaving a held moment gives it, at least.
pub(crate) const RESUME_MIN: Duration = Duration::from_secs(1);
/// One row out of the gear holds this many; more wait their turn.
const ROW_MAX: usize = 3;
/// Live pills standing beside the gear at once.
const LIVE_MAX: usize = 2;
/// The network down this long is "lost" (a blink is not).
const NET_DOWN_HOLD: Duration = Duration::from_secs(2);
/// The CPU at this or more for this long is overloaded…
const LOAD_PCT: f32 = 90.0;
const LOAD_AFTER: Duration = Duration::from_secs(60);
/// …and has eased once under this for this long.
const LOAD_EASED_PCT: f32 = 60.0;
const LOAD_EASED_AFTER: Duration = Duration::from_secs(10);
/// Memory at this or more for this long is nearly full; under the second, it eased.
const MEM_PCT: f32 = 90.0;
const MEM_AFTER: Duration = Duration::from_secs(10);
const MEM_EASED_PCT: f32 = 85.0;
/// The home disk crossing this is nearly full (said once a run).
const DISK_PCT: f32 = 90.0;
/// Headphones at or under this (said once a connection).
const BUDS_LOW: u8 = 10;
/// The battery's beat (the bell's was 2 s; `battery.rs`).
const BEAT: f32 = 2.0;
/// The processor this near its limit (°C under `temp1_max`), slowing itself,
/// this long is too hot; once this far under it for that long, it cooled.
const HOT_UNDER_MAX: f32 = 5.0;
const HOT_AFTER: Duration = Duration::from_secs(30);
const COOL_UNDER_MAX: f32 = 15.0;
const COOL_AFTER: Duration = Duration::from_secs(10);
/// AirPods tell their battery over their own channel a moment after they
/// connect (`airpods.rs`): their "Connected" waits for it this long at most
/// (Max, 2026-11-30: "wait for the battery to land before showing the
/// message").
const BT_BATTERY_WAIT: Duration = Duration::from_secs(5);
/// After the dock starts, its first readings come layer by layer (Bluetooth
/// and the network a moment after the rest): no arrival is said meanwhile —
/// what goes on stands beside the gear without one.
const STARTUP_QUIET: Duration = Duration::from_secs(8);
/// The keys' symbols (`quick.rs`'s) and the warning sign (`notif.rs`'s).
const G_VOLUME: &str = "\u{f057e}";
const G_VOLUME_LOW: &str = "\u{f0580}";
const G_VOLUME_OFF: &str = "\u{f0581}";
const G_BRIGHT: &str = "\u{f00df}";
const G_MIC: &str = "\u{f036c}";
const G_MIC_OFF: &str = "\u{f036d}";
pub(crate) const G_WARN: &str = "\u{f071}";
/// Bluetooth with nothing connected (`stats.rs`'s `ICON_BT`).
const G_BT: &str = "\u{f00af}";
/// The bell's alarm ground (`notif.rs` `push_notif_mute`): the colour's
/// strength over the wash, its fill alpha, its glow — and the battery's. A
/// little softer than the bell's 0.33: on a long pill that much read muddy.
/// A symbol changing into another leaves shrinking to this and the new one
/// grows from it (a body changing, not two pictures swapped).
pub(crate) const MORPH_SIZE: f32 = 0.6;
/// A moment turning into its pill starts on its way once its body is this far
/// changed; a pill coming home starts turning into the gear once this far
/// on its way (one motion, never two in a row).
pub(crate) const FLY_AFTER: f32 = 0.45;
/// A body changing: its old words are gone by this much of the change, and
/// its new ones come in over as much again (never both over each other).
pub(crate) const WORDS_HALF: f32 = 0.42;
pub(crate) const HOME_AFTER: f32 = 0.55;
const ALARM_MIX: f32 = 0.25;
const ALARM_FILL: f32 = 0.72;
const ALARM_GLOW: f32 = 0.22;
const BEAT_MIX: f32 = 0.55;
const BEAT_FILL: f32 = 0.78;
const BEAT_GLOW: f32 = 0.30;

/// What can make the gear speak, by rank (the study's table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Moment {
    BatteryOut,
    /// An app closed for memory (systemd-oomd or the kernel: `oom_watch.rs`).
    AppClosed,
    MemFull,
    NetLost,
    BatteryLow,
    /// The processor slowing itself for heat.
    Hot,
    DiskFull,
    Load,
    BudsLow,
    Connected,
    /// Headphones (anything Bluetooth) gone (Max, 2026-11-30: "i saw the
    /// connection, but not the disconnection").
    Disconnected,
    Joined,
    ChargerIn,
    /// The charger out, with no charging pill to say it in place.
    ChargerOut,
    /// A key pressed (Golem's binds: `level volume|mic|brightness`): the new
    /// level, said for a moment, the bar called over a full screen for it.
    Volume,
    Brightness,
    Mic,
    /// Two outputs playing at once heard out of step (quick.rs's quiet
    /// listening; out_align.rs): its pill's click aligns them.
    Echo,
}

impl Moment {
    const ALL: [Moment; 18] = [
        Moment::BatteryOut,
        Moment::AppClosed,
        Moment::MemFull,
        Moment::NetLost,
        Moment::BatteryLow,
        Moment::Hot,
        Moment::DiskFull,
        Moment::Load,
        Moment::BudsLow,
        Moment::Connected,
        Moment::Disconnected,
        Moment::Joined,
        Moment::ChargerIn,
        Moment::ChargerOut,
        Moment::Volume,
        Moment::Brightness,
        Moment::Mic,
        Moment::Echo,
    ];

    fn rank(self) -> u8 {
        match self {
            Moment::BatteryOut => 1,
            Moment::AppClosed => 2,
            Moment::MemFull => 3,
            Moment::NetLost => 4,
            Moment::BatteryLow => 5,
            Moment::Hot => 6,
            Moment::DiskFull => 7,
            Moment::Load => 8,
            Moment::BudsLow => 9,
            Moment::Connected => 10,
            Moment::Joined => 11,
            Moment::ChargerIn => 12,
            Moment::Volume => 13,
            Moment::Brightness => 14,
            Moment::Mic => 15,
            Moment::Disconnected => 16,
            Moment::ChargerOut => 17,
            Moment::Echo => 18,
        }
    }

    /// A warning (as opposed to a confirmation of what you did or expected).
    fn warns(self) -> bool {
        !matches!(
            self,
            Moment::Connected
                | Moment::Disconnected
                | Moment::Joined
                | Moment::ChargerIn
                | Moment::ChargerOut
                | Moment::Volume
                | Moment::Brightness
                | Moment::Mic
        )
    }

    /// The answer to a key the hand just pressed: never dropped, never kept
    /// waiting (§7: what the owner asks for happens at once), the bar called
    /// over a full screen for it as the power key does.
    fn keyed(self) -> bool {
        matches!(self, Moment::Volume | Moment::Brightness | Moment::Mic)
    }

    /// How long it stays open in the gear.
    fn hold(self) -> Duration {
        Duration::from_millis(match self {
            Moment::DiskFull | Moment::AppClosed => 6000,
            Moment::BudsLow => 4000,
            Moment::Volume | Moment::Brightness | Moment::Mic => 1200,
            Moment::Connected | Moment::Disconnected | Moment::BatteryOut => 3000,
            Moment::Joined => 2500,
            Moment::ChargerIn | Moment::ChargerOut => 2200,
            Moment::MemFull | Moment::NetLost | Moment::BatteryLow | Moment::Load | Moment::Hot | Moment::Echo => 2600,
        })
    }

    /// The live pill it settles into, if it is one that goes on.
    fn live(self) -> Option<Live> {
        match self {
            Moment::BatteryOut | Moment::BatteryLow | Moment::ChargerIn => Some(Live::Bat),
            Moment::MemFull => Some(Live::Ram),
            Moment::NetLost => Some(Live::Net),
            Moment::Load | Moment::Hot => Some(Live::Cpu),
            Moment::Echo => Some(Live::Echo),
            Moment::DiskFull
            | Moment::AppClosed
            | Moment::BudsLow
            | Moment::Connected
            | Moment::Disconnected
            | Moment::ChargerOut
            | Moment::Joined
            | Moment::Volume
            | Moment::Brightness
            | Moment::Mic => None,
        }
    }

    /// The reading (and the page) it is about.
    fn kind(self) -> PageKind {
        match self {
            Moment::BatteryOut | Moment::BatteryLow | Moment::ChargerIn | Moment::ChargerOut => PageKind::Battery,
            Moment::MemFull | Moment::AppClosed => PageKind::Ram,
            Moment::NetLost | Moment::Joined => PageKind::Net,
            Moment::DiskFull => PageKind::Disk,
            Moment::Load | Moment::Hot => PageKind::Cpu,
            Moment::BudsLow | Moment::Connected | Moment::Disconnected => PageKind::Bt,
            // (The gear's own page: the quick settings, the sound and the screen.)
            Moment::Volume | Moment::Brightness | Moment::Mic | Moment::Echo => PageKind::Gear,
        }
    }

    fn signal(self) -> Signal {
        match self {
            // (THE STANDARD D7: red for what failed or is about to; what is
            // at its limit is a warning.)
            Moment::BatteryOut | Moment::AppClosed | Moment::NetLost => Signal::Red,
            Moment::MemFull | Moment::Hot | Moment::DiskFull => Signal::Yellow,
            Moment::BatteryLow | Moment::Load | Moment::BudsLow | Moment::Echo => Signal::Yellow,
            Moment::Connected
            | Moment::Disconnected
            | Moment::Joined
            | Moment::ChargerIn
            | Moment::Volume
            | Moment::Brightness
            | Moment::Mic => Signal::Blue,
            Moment::ChargerOut => Signal::Green,
        }
    }

    /// Its name for `debug-gear moment <name>` and the log.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Moment::BatteryOut => "battery-out",
            Moment::AppClosed => "app-closed",
            Moment::MemFull => "memory",
            Moment::NetLost => "net-lost",
            Moment::BatteryLow => "battery-low",
            Moment::Hot => "hot",
            Moment::DiskFull => "disk",
            Moment::Load => "cpu",
            Moment::BudsLow => "buds-low",
            Moment::Connected => "connected",
            Moment::Disconnected => "disconnected",
            Moment::Joined => "joined",
            Moment::ChargerIn => "charger",
            Moment::ChargerOut => "charger-out",
            Moment::Volume => "volume",
            Moment::Brightness => "brightness",
            Moment::Mic => "mic",
            Moment::Echo => "echo",
        }
    }
}

/// The live pills: what goes on for a while.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Live {
    Bat,
    Cpu,
    Ram,
    Net,
    /// Two outputs out of step: a click aligns them.
    Echo,
}

impl Live {
    const ALL: [Live; 5] = [Live::Bat, Live::Cpu, Live::Ram, Live::Net, Live::Echo];

    fn kind(self) -> PageKind {
        match self {
            Live::Bat => PageKind::Battery,
            Live::Cpu => PageKind::Cpu,
            Live::Ram => PageKind::Ram,
            Live::Net => PageKind::Net,
            Live::Echo => PageKind::Gear,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Live::Bat => "battery",
            Live::Cpu => "cpu",
            Live::Ram => "memory",
            Live::Net => "network",
            Live::Echo => "echo",
        }
    }
}

/// What a moment or a live pill shows: the reading's symbol, its colour, and
/// its words (and, for a live pill, its figure).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Look {
    pub(crate) glyph: &'static str,
    pub(crate) scale: f32,
    pub(crate) ink: f32,
    pub(crate) signal: Option<Signal>,
    pub(crate) beat: bool,
    pub(crate) rank: u8,
    /// A live pill's figure ("64%"); empty: its symbol alone, a round pill.
    pub(crate) short: String,
    pub(crate) words: String,
    /// A key's level (0..1), drawn in the pill under its words.
    pub(crate) level: Option<f32>,
}

impl Look {
    fn of(face: &Face, signal: Option<Signal>, rank: u8, short: String, words: String) -> Self {
        Self { glyph: face.glyph, scale: face.scale, ink: face.ink, signal, beat: false, rank, short, words, level: None }
    }

    /// A key's answer: its symbol (sized as the readout's), its words, its level.
    fn key(glyph: &'static str, rank: u8, words: String, level: Option<f32>) -> Self {
        Self { glyph, scale: key_scale(glyph), ink: 0.6, signal: None, beat: false, rank, short: String::new(), words, level }
    }
}

/// A key symbol's size factor, so each stands in the gear's circle at the
/// readout's weight: an ink box of ~160 px² at scale 1, as the drive's (165)
/// and the chip's (171). Measured from the font (2026-12-01): at a common 1.1
/// the microphone was 12.6×17.2 (218) and the speaker with one wave 12.6×15.0
/// (189), the two tallest things ever to stand there; the others (speaker
/// with two waves 156, muted 159, sun 159, microphone off 169) keep 1.1.
fn key_scale(glyph: &str) -> f32 {
    match glyph {
        G_MIC => 0.95,
        G_VOLUME_LOW => 1.0,
        _ => 1.1,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leave {
    Fold,
    Settle,
}

/// A moment in the row out of the gear.
#[derive(Debug)]
struct Item {
    id: Moment,
    enter_at: Instant,
    /// Its place in the row, 0 (none) → 1 — the gear's symbol turning into
    /// its own — and its body stretched open to its words, 0 → 1.
    p: Glide,
    g: Glide,
    opened_at: Option<Instant>,
    /// Time the hand held it (its clock stopped).
    paused: Duration,
    pin_at: Option<Instant>,
    leaving: Option<(Leave, Instant)>,
    /// Its live state was true as it came (the charger in at a full battery
    /// is not: nothing to settle, its whole hold all the same).
    was_live: bool,
    look: Look,
    words_w: f32,
    measured: String,
}

/// A live pill beside the gear.
#[derive(Debug)]
struct Slot {
    key: Live,
    born: Instant,
    look: Look,
    /// Its room beside the gear, 0 → 1 (the others making it, or closing
    /// it), and whether it is wanted there.
    q: Glide,
    on: bool,
    /// On its way out of the gear or back into it.
    flight: Option<Flight>,
    /// Its words open under a resting hand (`g`), or saying a change or its
    /// end (`sh`, until `said_until`).
    g: f32,
    open: bool,
    sh: f32,
    said_until: Option<Instant>,
    ending: bool,
    short_w: f32,
    long_w: f32,
    measured: (String, String),
}

/// A pill on its way: a moment that turns into its pill as it leaves the gear
/// for its place beside it (the gear reborn behind it, its edge on the
/// pill's), or a pill whose time is over coming back into the gear (the gear
/// giving way under it) and turning into it.
#[derive(Debug)]
struct Flight {
    /// Back into the gear, else out of it.
    home: bool,
    /// Where it set off: its left edge, its width, its symbol's centre (from
    /// its left edge).
    x0: f32,
    w0: f32,
    c0: f32,
    /// What it was as it set off (out: the moment, its words' width).
    was: Look,
    was_w: f32,
    /// Its body changing, 0 → 1 (out: the moment's into the pill's; home:
    /// the pill's into the gear's), and its way, 0 → 1.
    m: Glide,
    f: Glide,
}

/// What the Brain said last, as far as moments care.
#[derive(Debug, Clone, Default)]
struct Facts {
    bt_n: usize,
    bt_dev: String,
    bt_bat: Option<u8>,
    link_up: bool,
    charging: bool,
    /// On wall power (a dead battery on AC reads "Not charging", not a drain).
    on_ac: bool,
    /// On a charger that carries the machine (`SystemMetrics::on_charger`):
    /// plugged in AND the battery not running down.
    carried: bool,
    bat: Option<u8>,
    cpu: f32,
    ram: f32,
    disk: Option<f32>,
}

#[derive(Debug, Default)]
pub(crate) struct Moments {
    row: Vec<Item>,
    /// Arrivals not out yet: what, since when, and whether one has waited for
    /// the hand to leave the bar (that one is not dropped as stale).
    pending: Vec<(Moment, Instant, bool)>,
    live: Vec<Slot>,
    /// The hand took the gear back: the row is going.
    handed: bool,
    /// The hand on a moment's words: its clock stopped.
    pinned: bool,
    prev: Option<Facts>,
    down_since: Option<Instant>,
    net_lost: bool,
    /// Two outputs playing at once were heard out of step.
    echo: bool,
    hi_since: Option<Instant>,
    lo_since: Option<Instant>,
    load: bool,
    mem_since: Option<Instant>,
    mem: bool,
    disk_said: bool,
    buds_said: bool,
    /// The network last joined, for "lost".
    last_net: Option<String>,
    /// The Bluetooth device connected now (its name and battery), and the
    /// one that just left; `debug-gear moment connected|disconnected` in a
    /// rig stands one up.
    bt_now: Option<(String, Option<u8>)>,
    bt_left: Option<(String, Option<u8>)>,
    /// The connected devices at the last reading, by address (the reach
    /// watcher's list: every device named, not only the first).
    bt_seen: Option<Vec<BtDev>>,
    /// The address of the one said connected (its battery read as it comes).
    bt_now_addr: Option<String>,
    /// One connected whose battery is still on its way: its address, since.
    bt_waiting: Option<(String, Instant)>,
    /// The app closed for memory last (`oom_watch.rs`).
    closed_app: Option<String>,
    /// The keys' levels as read after the press: the sound (and muted), the
    /// screen's light, the microphone muted.
    volume: Option<(f32, bool)>,
    bright: Option<f32>,
    mic_muted: Option<bool>,
    /// Too hot: since when near the limit and slowing, since when cooled,
    /// the processor's last temperature and the throttle count before it.
    hot: bool,
    cool_since: Option<Instant>,
    temp: Option<f32>,
    /// A key's answer called the bar over a full screen: it goes back after.
    called_bar: bool,
    /// `debug-gear moment warn`: the battery's last warning, by hand.
    force_warn: bool,
    /// `debug-gear moment …`: live states stood up by hand (the rig has no
    /// battery, no load), and the figure they show.
    forced: Vec<(Live, u8)>,
    /// The live pill the hand rests on, and since when.
    rest: Option<(Live, Instant)>,
    /// The first reading (the start's quiet runs from it).
    started: Option<Instant>,
    /// Near the limit since when, and the throttle count then.
    hot_window: Option<(Instant, Option<u64>)>,
    last: Option<Instant>,
    frame_pending: bool,
    wake_pending: bool,
}

pub(crate) fn back(v: f32) -> f32 {
    ((v - 0.5) * 2.0).clamp(0.0, 1.0)
}

pub(crate) fn front(v: f32) -> f32 {
    (v * 2.0 - 1.0).clamp(0.0, 1.0)
}

/// A rig told to leave the machine's own facts out (`WAVERUNNER_MOMENTS_FACTS=off`):
/// only what `debug-gear moment …` says happens.
fn moments_facts_off() -> bool {
    crate::palette::rig() && std::env::var_os("WAVERUNNER_MOMENTS_FACTS").is_some_and(|v| v == "off")
}

/// The battery's beat, 0.35 → 1, as the bell breathes (`battery.rs`).
fn beat(now: Instant) -> f32 {
    thread_local! { static ZERO: Instant = Instant::now(); }
    let t = ZERO.with(|z| now.duration_since(*z).as_secs_f32());
    let phase = (t / BEAT).fract();
    let tri = 1.0 - (phase * 2.0 - 1.0).abs();
    0.35 + 0.65 * (tri * tri * (3.0 - 2.0 * tri))
}

impl App {
    // --- what happened ------------------------------------------------------------

    fn moment_facts(&self) -> Option<Facts> {
        let ctx = self.brain.as_ref()?;
        let m = &ctx.metrics;
        let bt = &ctx.bluetooth;
        Some(Facts {
            bt_n: if bt.present && bt.powered { bt.connected } else { 0 },
            bt_dev: bt.device.clone(),
            bt_bat: bt.battery.or_else(|| self.stats_pods_battery()),
            link_up: ctx.network.link != options_engine::NetworkLink::Down,
            charging: m.is_charging,
            on_ac: m.on_ac,
            carried: m.on_charger(),
            bat: m.battery_pct,
            cpu: m.cpu_usage_pct,
            ram: m.ram_usage_pct,
            disk: m.disk_usage_pct,
        })
    }

    /// Two outputs playing at once are out of step (or no more): the pill
    /// beside the gear comes with its moment, and goes saying so.
    pub(crate) fn moments_echo(&mut self, on: bool) {
        if on && !self.moments.echo {
            self.moments.echo = true;
            self.moment_arrives(Moment::Echo);
        } else if !on {
            self.moments.echo = false;
        }
        self.schedule_moments_frame();
    }

    /// A fresh snapshot from the Brain: what changed, said.
    pub(crate) fn moments_observe(&mut self) {
        // (A rig can be told to leave the machine's own readings out, so its
        // tests are not met by this computer's real heat or charge.)
        if moments_facts_off() {
            return;
        }
        let Some(f) = self.moment_facts() else {
            return;
        };
        let now = Instant::now();
        if f.link_up {
            if let Some(name) = self.stats_net_name() {
                self.moments.last_net = Some(name);
            }
        }
        let Some(p) = self.moments.prev.replace(f.clone()) else {
            // The first snapshot: what is already going on stands beside the
            // gear without an arrival (the dock starting with the charger in).
            self.moments_seed(&f, now);
            return;
        };
        let quiet = self.moments.started.is_some_and(|t| now.duration_since(t) < STARTUP_QUIET);
        let mut said: Vec<Moment> = Vec::new();
        // Headphones (anything Bluetooth) on, and gone — each named, the one
        // that left with the battery it left with; one taking another's
        // place: both said, in one row. From the reach watcher's list (every
        // device, by address); without it, from the Brain's first device.
        if self.gear.reach.is_some() {
            self.moments_bt_seen(&mut said);
        } else {
            let gone = p.bt_n > 0 && (f.bt_n < p.bt_n || (f.bt_dev != p.bt_dev && f.bt_n <= p.bt_n));
            if gone && !p.bt_dev.is_empty() && (f.bt_n == 0 || f.bt_dev != p.bt_dev) {
                self.moments.bt_left = Some((crate::sound_names::tidy(&p.bt_dev), p.bt_bat));
                said.push(Moment::Disconnected);
            }
            let arrived = f.bt_n > 0 && (f.bt_n > p.bt_n || (f.bt_dev != p.bt_dev && f.bt_n >= p.bt_n));
            if arrived {
                self.moments.bt_now = Some((crate::sound_names::tidy(&f.bt_dev), f.bt_bat));
                self.moments.bt_now_addr = None;
                said.push(Moment::Connected);
                self.moments.buds_said = false;
            }
        }
        if f.bt_n > 0 && f.bt_bat.is_some_and(|b| b <= BUDS_LOW) && !self.moments.buds_said {
            self.moments.buds_said = true;
            said.push(Moment::BudsLow);
        }
        // The network: lost once down a moment; joined when up after down.
        if f.link_up {
            if !p.link_up && !self.moments.net_lost {
                said.push(Moment::Joined);
            }
            self.moments.down_since = None;
            self.moments.net_lost = false;
        } else if quiet {
            // (The network's own reading may not be in yet.)
            self.moments.down_since = None;
        } else {
            let since = *self.moments.down_since.get_or_insert(now);
            if !self.moments.net_lost && now.duration_since(since) >= NET_DOWN_HOLD {
                self.moments.net_lost = true;
                said.push(Moment::NetLost);
            }
        }
        // The charger: plugged in (by the wall, not by "Charging", which
        // flaps Full ↔ Charging while topped up).
        if f.on_ac && !p.on_ac {
            said.push(Moment::ChargerIn);
        }
        // …and out: said by the charging pill in place when there is one;
        // else for a moment (not under 10 %, where the battery's pill speaks).
        if !f.on_ac && p.on_ac {
            let charging_pill = self.moments.live.iter().any(|s| s.key == Live::Bat && !s.ending);
            if !charging_pill && f.bat.is_none_or(|b| b > crate::battery::LOW_PCT) {
                said.push(Moment::ChargerOut);
            }
        }
        // The battery running down (the bell's ladder's own rungs) — off the
        // wall only, as the ladder (a dead battery on AC reads 0 %).
        if let (Some(b), Some(pb)) = (f.bat, p.bat) {
            if !f.charging && !f.carried {
                if b <= crate::battery::SLEEP_PCT && pb > crate::battery::SLEEP_PCT {
                    said.push(Moment::BatteryOut);
                } else if b <= crate::battery::LOW_PCT && pb > crate::battery::LOW_PCT {
                    said.push(Moment::BatteryLow);
                }
            }
        }
        // The CPU overloaded: long, not a burst.
        if f.cpu >= LOAD_PCT {
            let since = *self.moments.hi_since.get_or_insert(now);
            self.moments.lo_since = None;
            if !self.moments.load && now.duration_since(since) >= LOAD_AFTER && !self.options_hidden {
                self.moments.load = true;
                said.push(Moment::Load);
            }
        } else {
            self.moments.hi_since = None;
            if self.moments.load && f.cpu < LOAD_EASED_PCT {
                let since = *self.moments.lo_since.get_or_insert(now);
                if now.duration_since(since) >= LOAD_EASED_AFTER {
                    self.moments.load = false;
                    self.moments.lo_since = None;
                }
            } else {
                self.moments.lo_since = None;
            }
        }
        // Memory nearly full.
        if f.ram >= MEM_PCT {
            let since = *self.moments.mem_since.get_or_insert(now);
            if !self.moments.mem && now.duration_since(since) >= MEM_AFTER {
                self.moments.mem = true;
                said.push(Moment::MemFull);
            }
        } else {
            self.moments.mem_since = None;
            if self.moments.mem && f.ram < MEM_EASED_PCT {
                self.moments.mem = false;
            }
        }
        // The processor slowing itself for heat: near its limit for a while,
        // and its throttle count higher than when that began (where the
        // machine keeps one) — not between two readings, which come often.
        let temp = crate::sys::cpu_temp();
        self.moments.temp = temp;
        let limit = temp_limit();
        if let Some(t) = temp {
            if t >= limit - HOT_UNDER_MAX {
                self.moments.cool_since = None;
                let (since, count) = *self.moments.hot_window.get_or_insert((now, throttle_count()));
                let slowed = match (count, throttle_count()) {
                    (Some(then), Some(n)) => n > then,
                    _ => true,
                };
                if !self.moments.hot && now.duration_since(since) >= HOT_AFTER && slowed {
                    self.moments.hot = true;
                    said.push(Moment::Hot);
                }
            } else {
                self.moments.hot_window = None;
                if self.moments.hot && t < limit - COOL_UNDER_MAX {
                    let since = *self.moments.cool_since.get_or_insert(now);
                    if now.duration_since(since) >= COOL_AFTER {
                        self.moments.hot = false;
                        self.moments.cool_since = None;
                    }
                }
            }
        }
        // The disk crossing nearly full.
        if f.disk.is_some_and(|d| d >= DISK_PCT) && p.disk.is_some_and(|d| d < DISK_PCT) && !self.moments.disk_said {
            self.moments.disk_said = true;
            said.push(Moment::DiskFull);
        }
        if quiet {
            said.clear();
        }
        for id in said {
            self.moment_arrives(id);
        }
        // The live pills follow what they show (a figure going up, an end).
        self.schedule_moments_frame();
    }

    /// The reach watcher's list against the last one seen: who arrived, who
    /// left (by address, each named).
    fn moments_bt_seen(&mut self, said: &mut Vec<Moment>) {
        let Some(now_list) = self.bt_list() else {
            return;
        };
        let Some(before) = self.moments.bt_seen.replace(now_list.clone()) else {
            return;
        };
        if let Some(d) = before.iter().rev().find(|d| !now_list.iter().any(|n| n.addr == d.addr)) {
            self.moments.bt_left = Some((d.name.clone(), d.battery));
            said.push(Moment::Disconnected);
        }
        if let Some(d) = now_list.iter().rev().find(|d| !before.iter().any(|b| b.addr == d.addr)) {
            self.moments.buds_said = false;
            if connect_ready(d.battery, d.apple, Duration::ZERO) {
                self.moments.bt_now = Some((d.name.clone(), d.battery));
                self.moments.bt_now_addr = Some(d.addr.clone());
                said.push(Moment::Connected);
            } else {
                // Its battery first (the AirPods tell it a moment after).
                self.moments.bt_waiting = Some((d.addr.clone(), Instant::now()));
            }
        }
        self.moments_bt_waited(said);
    }

    /// The one waiting for its battery: said once the battery is in (or
    /// after `BT_BATTERY_WAIT`, without it); forgotten if it left meanwhile.
    fn moments_bt_waited(&mut self, said: &mut Vec<Moment>) {
        let Some((addr, since)) = self.moments.bt_waiting.clone() else {
            return;
        };
        let Some(list) = self.bt_list() else {
            self.moments.bt_waiting = None;
            return;
        };
        let Some(d) = list.iter().find(|d| d.addr == addr) else {
            self.moments.bt_waiting = None;
            return;
        };
        if connect_ready(d.battery, d.apple, since.elapsed()) {
            self.moments.bt_waiting = None;
            self.moments.bt_now = Some((d.name.clone(), d.battery));
            self.moments.bt_now_addr = Some(d.addr.clone());
            said.push(Moment::Connected);
        }
    }

    /// The AirPods' channel told something (`gear.rs`): a "Connected" waiting
    /// for their battery may go now; one out shows it as told.
    pub(crate) fn moments_pods_told(&mut self) {
        if self.moments.bt_waiting.is_some() {
            let mut said = Vec::new();
            self.moments_bt_waited(&mut said);
            for id in said {
                self.moment_arrives(id);
            }
        }
        if self.moments_busy() {
            self.schedule_moments_frame();
        }
    }

    /// The reach watcher's list changed (`gear.rs`): said at once, not at the
    /// next Brain reading.
    pub(crate) fn moments_bt_changed(&mut self) {
        if moments_facts_off() {
            return;
        }
        let now = Instant::now();
        let quiet = self.moments.started.is_none_or(|t| now.duration_since(t) < STARTUP_QUIET);
        let mut said = Vec::new();
        self.moments_bt_seen(&mut said);
        if !quiet {
            for id in said {
                self.moment_arrives(id);
            }
        }
    }

    /// What already goes on when the dock starts: there, without an arrival.
    fn moments_seed(&mut self, f: &Facts, now: Instant) {
        // (What stands beside the gear comes by itself, from the levels:
        // `moments_logic`. The network is judged only after the quiet.)
        self.moments.started = Some(now);
        if f.ram >= MEM_PCT {
            self.moments.mem = true;
        }
        self.schedule_moments_frame();
    }

    /// `debug-gear moment <name>` (the rig has no battery, no load): a moment
    /// set off by hand; for a live one its state stood up (again: ended).
    pub(crate) fn moments_debug(&mut self, arg: &str) -> String {
        let (name, pct) = arg.split_once(' ').unwrap_or((arg, ""));
        let pct: Option<u8> = pct.trim().parse().ok();
        match name {
            // Everything the moments hold, on one line (the rig's tests read it).
            "state" => return self.moments_state(),
            // The battery's last warning stood up by hand (a rig has no
            // battery ladder): again = gone.
            "warn" => {
                self.moments.force_warn = !self.moments.force_warn;
                self.schedule_moments_frame();
                return format!("warn {}", self.moments.force_warn);
            }
            // The charger in, as the machine reads it now (no charge forced).
            "plugged" => {
                self.moment_arrives(Moment::ChargerIn);
                return "plugged".into();
            }
            // Do not disturb, as the bell's click turns it.
            "dnd" => {
                self.toggle_notif_mute();
                return format!("dnd {}", self.notif_muted());
            }
            _ => {}
        }
        let Some(id) = Moment::ALL.into_iter().find(|m| m.name() == name) else {
            let names: Vec<&str> = Moment::ALL.iter().map(|m| m.name()).collect();
            return format!("moments: {}", names.join(" "));
        };
        // (The rig has no keys' levels, no oomd, no heat: stood up by hand.)
        match id {
            Moment::Volume => {
                let v = f32::from(pct.unwrap_or(45)) / 100.0;
                self.moments.volume = Some((v, v <= 0.0));
                self.moment_arrives(id);
                return format!("volume {v}");
            }
            Moment::Brightness => {
                self.moments.bright = Some(f32::from(pct.unwrap_or(60)) / 100.0);
                self.moment_arrives(id);
                return "brightness".into();
            }
            Moment::Mic => {
                let muted = !self.moments.mic_muted.unwrap_or(false);
                self.moments.mic_muted = Some(muted);
                self.moment_arrives(id);
                return format!("mic muted {muted}");
            }
            Moment::AppClosed => {
                self.moment_app_closed("Firefox".into());
                return "app-closed: Firefox".into();
            }
            Moment::Connected => {
                self.moments.bt_now = Some(("AirPods Pro".into(), Some(pct.unwrap_or(100))));
                self.moments.bt_now_addr = None;
                self.moment_arrives(id);
                return "connected: AirPods Pro".into();
            }
            Moment::Disconnected => {
                self.moments.bt_left = Some(("AirPods Pro".into(), Some(pct.unwrap_or(80))));
                self.moment_arrives(id);
                return "disconnected: AirPods Pro".into();
            }
            Moment::Echo => {
                let on = !self.moments.echo;
                self.moments_echo(on);
                return format!("echo {on}");
            }
            Moment::Hot => {
                self.moments.hot = !self.moments.hot;
                if self.moments.hot {
                    self.moments.temp = Some(f32::from(pct.unwrap_or(97)));
                    self.moment_arrives(id);
                }
                self.schedule_moments_frame();
                return format!("hot {}", self.moments.hot);
            }
            _ => {}
        }
        if let Some(key) = id.live() {
            if let Some(i) = self.moments.forced.iter().position(|(k, _)| *k == key) {
                self.moments.forced.remove(i);
                self.schedule_moments_frame();
                return format!("{}: ended", key.name());
            }
            let figure = pct.unwrap_or(match id {
                Moment::BatteryOut => 6,
                Moment::BatteryLow => 10,
                Moment::ChargerIn => 64,
                Moment::MemFull => 92,
                Moment::Load => 98,
                _ => 0,
            });
            self.moments.forced.push((key, figure));
        }
        self.moment_arrives(id);
        format!("{}: arrives", id.name())
    }

    /// The moments' whole state on one line, for the rig's tests.
    fn moments_state(&self) -> String {
        let m = &self.moments;
        let row: Vec<String> = m
            .row
            .iter()
            .map(|it| {
                format!(
                    "{}:p{:.2}:g{:.2}:{}:{}",
                    it.id.name(),
                    it.p.pos,
                    it.g.pos,
                    match it.leaving {
                        None => "stay",
                        Some((Leave::Fold, _)) => "fold",
                        Some((Leave::Settle, _)) => "settle",
                    },
                    it.look.words
                )
            })
            .collect();
        let live: Vec<String> = self
            .moments_order()
            .iter()
            .map(|&k| {
                let s = &m.live[k];
                format!(
                    "{}:q{:.2}:on{}:end{}:open{}:said{}:{}:{}",
                    s.key.name(),
                    s.q.pos,
                    u8::from(s.on),
                    u8::from(s.ending),
                    u8::from(s.open),
                    u8::from(s.said_until.is_some()),
                    if s.look.glyph == G_WARN { "warn" } else { "-" },
                    s.look.words
                )
            })
            .collect();
        let pending: Vec<String> = m.pending.iter().map(|(id, _, w)| format!("{}{}", id.name(), if *w { "(hand)" } else { "" })).collect();
        let fly: Vec<String> = m
            .live
            .iter()
            .filter_map(|s| {
                let f = s.flight.as_ref()?;
                Some(format!("{}:{}:m{:.2}:f{:.2}", s.key.name(), if f.home { "home" } else { "out" }, f.m.pos, f.f.pos))
            })
            .collect();
        format!(
            "state row=[{}] live=[{}] pending=[{}] fly=[{}] handed={} pinned={} called={} hidden={} readout={}/{} t={:.2} e={:.2} frame={} dnd={} ptr={} hover={:?}",
            row.join(" "),
            live.join(" "),
            pending.join(" "),
            fly.join(" "),
            u8::from(m.handed),
            u8::from(m.pinned),
            u8::from(m.called_bar),
            u8::from(self.options_hidden),
            u8::from(self.stats.reveal),
            u8::from(self.stats.open),
            self.stats.t,
            self.stats_open_t(),
            u8::from(m.frame_pending || m.last.is_some()),
            u8::from(self.notif_muted()),
            self.options_ptr.map_or_else(|| "none".to_owned(), |(x, y)| format!("{x:.0},{y:.0}")),
            self.options_hover,
        )
    }

    /// A level key was pressed (`level volume|mic|brightness`, Golem's binds):
    /// the level read off the loop, then said by the gear. Not while the
    /// screen is locked (the keys work there; the bar is not seen).
    pub(crate) fn moments_level(&mut self, what: &str) -> String {
        if crate::stats::lock_screen_up().is_some() {
            return "locked: not said".into();
        }
        match what.trim() {
            "volume" => self.desktop_off_loop(
                || read_volume("@DEFAULT_AUDIO_SINK@"),
                |app, v| {
                    if let Some(v) = v {
                        app.moments.volume = Some(v);
                        app.moment_arrives(Moment::Volume);
                    }
                },
            ),
            "mic" => self.desktop_off_loop(
                || read_volume("@DEFAULT_AUDIO_SOURCE@"),
                |app, v| {
                    if let Some((_, muted)) = v {
                        app.moments.mic_muted = Some(muted);
                        app.moment_arrives(Moment::Mic);
                    }
                },
            ),
            "brightness" => self.desktop_off_loop(crate::controls::brightness, |app, b| {
                if let Some(b) = b {
                    app.moments.bright = Some(b as f32);
                    app.moment_arrives(Moment::Brightness);
                }
            }),
            other => return format!("level: {other}? (volume, mic, brightness)"),
        }
        format!("level {what}")
    }

    /// An app closed for memory (`oom_watch.rs`): said by the gear.
    /// The battery's last warning said by the gear now: an unlock during the
    /// countdown before a hibernate (`battery.rs`), so the person back at the
    /// desktop sees why the machine will go.
    pub(crate) fn moment_battery_warn(&mut self) {
        self.moment_arrives(Moment::BatteryOut);
    }

    pub(crate) fn moment_app_closed(&mut self, app: String) {
        self.moments.closed_app = Some(app);
        self.moment_arrives(Moment::AppClosed);
    }

    /// `debug-gear moment-figure <n>`: what a forced live pill shows changes
    /// (the charge climbing).
    pub(crate) fn moments_debug_figure(&mut self, n: u8) -> String {
        for (_, f) in &mut self.moments.forced {
            *f = n;
        }
        self.schedule_moments_frame();
        format!("figure {n}")
    }

    fn forced(&self, key: Live) -> Option<u8> {
        self.moments.forced.iter().find(|(k, _)| *k == key).map(|(_, f)| *f)
    }

    /// Whether any moment is out, waiting or standing (the network's name is
    /// asked meanwhile).
    pub(crate) fn moments_busy(&self) -> bool {
        !self.moments.row.is_empty()
            || !self.moments.pending.is_empty()
            || !self.moments.live.is_empty()
            || self.moments.bt_waiting.is_some()
    }

    // --- what each shows ---------------------------------------------------------

    fn face_or(&self, kind: PageKind) -> Option<Face> {
        self.stats_face(kind)
    }

    /// A moment as it shows in the gear.
    fn moment_look(&self, id: Moment) -> Option<Look> {
        if id.keyed() {
            return Some(self.key_look(id));
        }
        // (No reading of the gear's is behind it: its look is its pill's.)
        if id == Moment::Echo {
            return self.moment_live_look(Live::Echo);
        }
        let kind = id.kind();
        let face = self.face_or(kind)?;
        let rank = id.rank();
        let sig = Some(id.signal());
        let words = match id {
            Moment::BudsLow | Moment::Joined => face.hover.clone(),
            // "AirPods Pro · 100% · Connected" (Max, 2026-11-30); the battery
            // as soon as it is told (the AirPods' comes a moment after).
            Moment::Connected => {
                let (name, bat) = self.bt_connected_now();
                device_words(&name, bat, tr("Connected"))
            }
            Moment::Disconnected => {
                let (name, bat) = self.moments.bt_left.clone().unwrap_or_default();
                device_words(&name, bat, tr("Disconnected"))
            }
            Moment::NetLost => self.lost_words(),
            Moment::ChargerIn => {
                let charging = self.forced(Live::Bat).is_some() || self.brain.as_ref().is_some_and(|c| c.metrics.is_charging);
                // Plugged in on a full battery (or one the machine holds at
                // 99 %, "Not charging"): it is charged, there is no pill to
                // stand (Max, 2026-11-30: the pill only while it charges).
                if charging {
                    fill(tr("Charging · {pct}%"), &[("pct", &self.moment_bat())])
                } else {
                    fill(tr("Charged · {pct}%"), &[("pct", &self.moment_bat())])
                }
            }
            Moment::BatteryLow => fill(tr("Battery {pct}%"), &[("pct", &self.moment_bat())]),
            Moment::BatteryOut => fill(tr("Battery {pct}% · sleeping soon"), &[("pct", &self.moment_bat())]),
            Moment::ChargerOut => fill(tr("On battery · {pct}%"), &[("pct", &self.moment_bat())]),
            Moment::MemFull => fill(tr("Memory {pct}%"), &[("pct", &self.moment_ram())]),
            Moment::Load => fill(tr("CPU {pct}%"), &[("pct", &self.moment_cpu())]),
            Moment::DiskFull => fill(tr("Disk {pct}%"), &[("pct", &face.value.trim_end_matches('%').to_owned())]),
            Moment::AppClosed => {
                let app = self.moments.closed_app.clone().unwrap_or_else(|| tr("An app").to_owned());
                fill(tr("Closed {app} to free memory"), &[("app", &app)])
            }
            Moment::Hot => fill(tr("CPU {temp} °C · slowed"), &[("temp", &self.moment_temp())]),
            Moment::Volume | Moment::Brightness | Moment::Mic | Moment::Echo => String::new(),
        };
        let mut look = Look::of(&face, sig, rank, String::new(), words);
        if let Some(key) = id.live() {
            // A live arrival shows what its pill will (the battery's symbol
            // at its state, the figure as it will read).
            if let Some(l) = self.moment_live_look(key) {
                look.glyph = l.glyph;
                look.scale = l.scale;
                look.ink = l.ink;
            }
        }
        look.beat = id == Moment::BatteryOut;
        // Gone: the plain Bluetooth symbol, in the bar's ink (not a warning).
        if id == Moment::Disconnected {
            look.glyph = G_BT;
            look.signal = None;
        }
        Some(look)
    }

    /// A key's answer: the sound (its symbol by its level, "Muted"), the
    /// screen's light, the microphone on or off.
    fn key_look(&self, id: Moment) -> Look {
        let rank = id.rank();
        match id {
            Moment::Volume => {
                let (level, muted) = self.moments.volume.unwrap_or((0.0, false));
                let pct = (level * 100.0).round() as u32;
                let glyph = if muted || pct == 0 {
                    G_VOLUME_OFF
                } else if pct < 34 {
                    G_VOLUME_LOW
                } else {
                    G_VOLUME
                };
                let words = if muted { tr("Muted").to_owned() } else { fill(tr("Volume {pct}%"), &[("pct", &pct)]) };
                Look::key(glyph, rank, words, (!muted).then_some(level.clamp(0.0, 1.0)))
            }
            Moment::Brightness => {
                let level = self.moments.bright.unwrap_or(0.0).clamp(0.0, 1.0);
                let pct = (level * 100.0).round() as u32;
                Look::key(G_BRIGHT, rank, fill(tr("Brightness {pct}%"), &[("pct", &pct)]), Some(level))
            }
            _ => {
                let muted = self.moments.mic_muted.unwrap_or(false);
                let words = if muted { tr("Microphone off") } else { tr("Microphone on") };
                Look::key(if muted { G_MIC_OFF } else { G_MIC }, rank, words.to_owned(), None)
            }
        }
    }

    fn moment_temp(&self) -> u32 {
        self.moments.temp.map_or(0, |t| t.round() as u32)
    }

    /// The Bluetooth device connected now: its name and battery (BlueZ's,
    /// else the AirPods' own), as the readout reads them.
    fn bt_connected_now(&self) -> (String, Option<u8>) {
        let (name, battery) = self.moments.bt_now.clone().unwrap_or_default();
        // (Its battery as it is told: the AirPods' comes a moment after.)
        let told = self
            .moments
            .bt_now_addr
            .as_ref()
            .and_then(|a| self.bt_list()?.into_iter().find(|d| &d.addr == a))
            .and_then(|d| d.battery);
        (name, told.or(battery))
    }

    /// The connected Bluetooth sound devices (headphones, speakers), by the
    /// reach watcher (none in a rig or with no Bluetooth): address, tidy
    /// name, battery (BlueZ's, else the AirPods' own).
    fn bt_list(&self) -> Option<Vec<BtDev>> {
        let reach = self.gear.reach.as_ref()?;
        let devices = reach.shared.lock().ok()?.devices.clone();
        Some(
            devices
                .iter()
                // Paired sound devices only: the list also holds unpaired
                // passers-by (the AirPods' advert, search results), and a
                // mouse reconnecting at every wake is no news.
                .filter(|d| d.connected && d.paired && d.audio)
                .map(|d| BtDev {
                    addr: d.address.clone(),
                    name: crate::sound_names::tidy(&d.name),
                    battery: d.battery.or_else(|| self.pods_level(&d.address)),
                    apple: d.apple,
                })
                .collect(),
        )
    }

    /// The lower bud's level of these AirPods, if their channel told it.
    fn pods_level(&self, address: &str) -> Option<u8> {
        let p = self.gear.pods.as_ref()?.pods(address)?;
        [p.left, p.right].into_iter().flatten().map(|c| c.level).min()
    }

    fn lost_words(&self) -> String {
        match &self.moments.last_net {
            Some(name) => fill(tr("{name} · lost"), &[("name", name)]),
            None => tr("Disconnected").to_owned(),
        }
    }

    fn moment_bat(&self) -> u8 {
        self.forced(Live::Bat)
            .or_else(|| self.brain.as_ref().and_then(|c| c.metrics.battery_pct))
            .unwrap_or(0)
    }

    fn moment_cpu(&self) -> u8 {
        self.forced(Live::Cpu)
            .unwrap_or_else(|| self.brain.as_ref().map_or(0, |c| c.metrics.cpu_usage_pct.round() as u8))
    }

    fn moment_ram(&self) -> u8 {
        self.forced(Live::Ram)
            .unwrap_or_else(|| self.brain.as_ref().map_or(0, |c| c.metrics.ram_usage_pct.round() as u8))
    }

    /// A live pill while its state goes on; `None`: it is over.
    fn moment_live_look(&self, key: Live) -> Option<Look> {
        // TWO OUTPUTS OUT OF STEP: the speaker, yellow, "Align" beside it;
        // its words say what a click does, or how the aligning goes.
        if key == Live::Echo {
            if !self.moments.echo {
                return None;
            }
            let words = self.quick_align_words().unwrap_or_else(|| tr("Sound out of step · click to align")).to_owned();
            let mut look = Look::key(G_VOLUME, Moment::Echo.rank(), words, None);
            look.signal = Some(Signal::Yellow);
            look.short = tr("Align").to_owned();
            return Some(look);
        }
        let face = self.face_or(key.kind())?;
        let forced = self.forced(key);
        // (A rig with the machine's facts off stands only what it was told:
        // the machine it runs on may be charging, loaded, anything.)
        let told = forced.is_some() || (key == Live::Bat && self.moments.force_warn) || (key == Live::Cpu && self.moments.hot);
        if !told && moments_facts_off() {
            return None;
        }
        match key {
            Live::Bat => {
                let ctx = self.brain.as_ref();
                let charging = forced.map_or_else(|| ctx.is_some_and(|c| c.metrics.is_charging), |f| f > crate::battery::LOW_PCT);
                // On the wall and not charging (full, or a dead battery that
                // reads 0 %): nothing to say.
                let on_ac = forced.is_none() && ctx.is_some_and(|c| c.metrics.on_charger());
                let pct = self.moment_bat();
                let short = format!("{pct}%");
                if !charging && !on_ac && (self.battery_warning() || self.moments.force_warn) {
                    // The end: the warning sign before the machine sleeps deep
                    // (the bell wore it until 2026-11-30).
                    let mut l = Look::of(&face, Some(Signal::Red), 1, short, fill(tr("Battery {pct}% · going to sleep"), &[("pct", &pct)]));
                    l.glyph = G_WARN;
                    l.scale = 1.0;
                    l.ink = 0.6;
                    l.beat = true;
                    return Some(l);
                }
                if charging && pct < 100 {
                    // (The charging bolt: the face says so once the Brain does;
                    // forced in the rig, the face is the plain battery.)
                    return Some(Look::of(&face, Some(Signal::Blue), 12, short, fill(tr("Charging · {pct}%"), &[("pct", &pct)])));
                }
                if !charging && !on_ac && pct <= crate::battery::SLEEP_PCT {
                    let mut l = Look::of(&face, Some(Signal::Red), 1, short, fill(tr("Battery {pct}% · sleeping soon"), &[("pct", &pct)]));
                    l.beat = true;
                    return Some(l);
                }
                if !charging && !on_ac && pct <= crate::battery::LOW_PCT {
                    return Some(Look::of(&face, Some(Signal::Yellow), 5, short, fill(tr("Battery {pct}%"), &[("pct", &pct)])));
                }
                None
            }
            Live::Cpu => {
                if self.moments.hot {
                    let t = self.moment_temp();
                    return Some(Look::of(&face, Some(Signal::Yellow), 6, format!("{t} °C"), fill(tr("CPU {temp} °C · slowed"), &[("temp", &t)])));
                }
                if forced.is_none() && !self.moments.load {
                    return None;
                }
                let pct = self.moment_cpu();
                Some(Look::of(&face, Some(Signal::Yellow), 8, format!("{pct}%"), fill(tr("CPU {pct}%"), &[("pct", &pct)])))
            }
            Live::Ram => {
                if forced.is_none() && !self.moments.mem {
                    return None;
                }
                let pct = self.moment_ram();
                Some(Look::of(&face, Some(Signal::Yellow), 3, format!("{pct}%"), fill(tr("Memory {pct}%"), &[("pct", &pct)])))
            }
            Live::Net => {
                if forced.is_none() && !self.moments.net_lost {
                    return None;
                }
                Some(Look::of(&face, Some(Signal::Red), 4, String::new(), self.lost_words()))
            }
            // (Answered above.)
            Live::Echo => None,
        }
    }

    /// What a live pill says as it ends.
    fn moment_end_look(&self, key: Live, was: &Look) -> Look {
        let face = self.face_or(key.kind());
        let mut look = was.clone();
        look.beat = false;
        if let Some(face) = &face {
            look.glyph = face.glyph;
            look.scale = face.scale;
            look.ink = face.ink;
        }
        match key {
            Live::Bat => {
                let pct = self.moment_bat();
                look.short = format!("{pct}%");
                // Still on the charger and not charging any more (full, or held
                // at 99 %): charged. Off it: on the battery.
                let plugged = self.forced(Live::Bat).is_none() && self.brain.as_ref().is_some_and(|c| c.metrics.on_charger());
                if pct >= 100 || plugged {
                    look.signal = Some(Signal::Blue);
                    look.words = fill(tr("Charged · {pct}%"), &[("pct", &pct)]);
                } else {
                    look.signal = Some(if pct <= 40 { Signal::Yellow } else { Signal::Green });
                    look.words = fill(tr("On battery · {pct}%"), &[("pct", &pct)]);
                }
            }
            Live::Cpu => {
                let pct = self.moment_cpu();
                look.signal = Some(Signal::Green);
                look.short = format!("{pct}%");
                look.words = fill(tr("CPU back to {pct}%"), &[("pct", &pct)]);
            }
            Live::Ram => {
                let pct = self.moment_ram();
                look.signal = Some(Signal::Green);
                look.short = format!("{pct}%");
                look.words = fill(tr("Memory back to {pct}%"), &[("pct", &pct)]);
            }
            Live::Net => {
                look.signal = Some(Signal::Blue);
                look.short = String::new();
                look.words = face.map_or_else(|| tr("Connected").to_owned(), |f| f.hover);
            }
            Live::Echo => {
                look.signal = Some(Signal::Green);
                look.short = String::new();
                look.words = tr("Now they play together").to_owned();
            }
        }
        look
    }

    // --- arrivals and the row ----------------------------------------------------

    fn moment_absorbed(&self) -> bool {
        self.options_hidden
    }

    /// The hand on the bar's own band. (Not anywhere on its surface: a hand
    /// left still where a box just closed is no leave event, and the moments
    /// would wait for it forever.)
    fn moment_hand_on_bar(&self) -> bool {
        !self.options_hidden && self.options_ptr_on_bar()
    }

    fn moment_readout_out(&self) -> bool {
        self.stats.reveal || self.stats.open || self.stats.t > 0.01 || self.stats_open_t() > 0.01
    }

    fn moment_arrives(&mut self, id: Moment) {
        let now = Instant::now();
        if (id.keyed() || id == Moment::BatteryOut) && self.options_hidden && !self.moments.called_bar {
            // Over a full screen: the bar is called for it, and goes back after.
            self.moments.called_bar = true;
            self.set_options_hidden(false);
        }
        if !id.warns() && !id.keyed() && (self.moment_absorbed() || self.notif_muted()) {
            tracing::info!("moments: {} dropped ({})", id.name(), if self.moment_absorbed() { "full screen" } else { "do not disturb" });
            return;
        }
        // Already standing beside the gear: said there, in place.
        if let Some(key) = id.live() {
            if self.moments.live.iter().any(|s| s.key == key && !s.ending) {
                self.schedule_moments_frame();
                return;
            }
        }
        if let Some(it) = self.moments.row.iter_mut().find(|it| it.id == id && it.leaving.is_none()) {
            if it.opened_at.is_some() {
                it.opened_at = Some(now);
                it.paused = Duration::ZERO;
            }
            self.schedule_moments_frame();
            return;
        }
        if let Some(q) = self.moments.pending.iter_mut().find(|(m, _, _)| *m == id) {
            q.1 = now;
        } else {
            self.moments.pending.push((id, now, false));
        }
        self.stats_net_ask();
        self.schedule_moments_frame();
    }

    /// Whether a waiting arrival may come out now (and note the one waiting
    /// for the hand: it is not dropped as stale).
    fn moment_may(&mut self, i: usize) -> bool {
        let id = self.moments.pending[i].0;
        if id.keyed() {
            return true;
        }
        if self.moment_absorbed() && id.rank() != 1 {
            return false;
        }
        if !id.warns() && self.moment_hand_on_bar() {
            self.moments.pending[i].2 = true;
            return false;
        }
        true
    }

    fn moments_schedule(&mut self, now: Instant) {
        // Confirmations that could not play in time: dropped, never replayed.
        self.moments.pending.retain(|(id, at, waited)| {
            let stale = !id.warns() && !id.keyed() && !*waited && now.duration_since(*at) > STALE;
            if stale {
                tracing::info!("moments: {} dropped, could not play within 5 s", id.name());
            }
            !stale
        });
        let mut ready: Vec<usize> = (0..self.moments.pending.len()).filter(|&i| self.moment_may(i)).collect();
        // (A pill on its way out of the gear or into it has the gear: what
        // comes next comes out once it is through, a moment later.)
        if ready.is_empty() || self.moments_flying() {
            return;
        }
        ready.sort_by_key(|&i| (self.moments.pending[i].0.rank(), self.moments.pending[i].1));
        let active = self.moments.row.iter().filter(|it| it.leaving.is_none()).count();
        let joining = !self.moments.row.is_empty() && !self.moments.handed;
        if !joining && (!self.moments.row.is_empty() || self.moment_readout_out()) {
            return;
        }
        let room = if joining { ROW_MAX.saturating_sub(active) } else { ROW_MAX };
        let mut at = self.moments.row.iter().map(|it| it.enter_at + STAGGER).max().unwrap_or(now).max(now);
        let take: Vec<Moment> = ready.into_iter().take(room).map(|i| self.moments.pending[i].0).collect();
        for id in take {
            self.moments.pending.retain(|(m, _, _)| *m != id);
            let Some(look) = self.moment_look(id) else {
                continue;
            };
            tracing::info!("moments: {} {}", id.name(), if joining { "joins the row" } else { "out of the gear" });
            self.moments.row.push(Item {
                id,
                enter_at: at,
                p: Glide::at(0.0),
                g: Glide::at(0.0),
                opened_at: None,
                paused: Duration::ZERO,
                pin_at: None,
                leaving: None,
                was_live: id.live().is_some_and(|k| self.moment_live_look(k).is_some()),
                look,
                words_w: 0.0,
                measured: String::new(),
            });
            at += STAGGER;
        }
        // Arrivals a few frames apart are still "together": while no pill of
        // the row is half in yet (nothing of it seen but a tint coming), they
        // take their places by rank, the most important nearest the gear.
        let row = &mut self.moments.row;
        if row.iter().all(|it| it.leaving.is_none() && it.p.pos < 0.5) && row.len() > 1 {
            let base = row.iter().map(|it| it.enter_at).min().unwrap_or(now);
            row.sort_by_key(|it| it.id.rank());
            for (k, it) in row.iter_mut().enumerate() {
                it.enter_at = base + STAGGER * k as u32;
            }
        }
        self.moments_measure();
    }

    /// The hand took the gear back: the row folds (outermost first, the live
    /// ones settling under the readout) and the readout comes out with the
    /// first one's slot open.
    fn moments_handover(&mut self) {
        if self.moments.row.is_empty() || self.moments.handed {
            return;
        }
        self.moments.handed = true;
        let now = Instant::now();
        let n = self.moments.row.len();
        let first = self.moments.row.iter().find(|it| it.leaving.is_none()).map(|it| it.id.kind());
        // (All fold: the readout is coming out of the gear, nothing flies over
        // it; a live one stands beside the gear by itself after.)
        for (i, it) in self.moments.row.iter_mut().enumerate() {
            let at = now + STAGGER * (n - 1 - i) as u32;
            match &mut it.leaving {
                None => it.leaving = Some((Leave::Fold, at)),
                Some((how, _)) => *how = Leave::Fold,
            }
        }
        if let Some(kind) = first {
            self.stats_hold_open(kind);
        }
        tracing::info!("moments: the gear under the hand, the readout out");
        self.schedule_moments_frame();
    }

    /// The row's last moment, a live one whose time is over: it leaves the
    /// row as itself and turns into its pill on its way to its place (only
    /// when nothing stands after it in the row — the others fold first).
    fn moment_fly_out(&mut self, now: Instant) {
        let ph = self.options_pill_h();
        let geom = self.moments_row_geom();
        let n = self.moments.row.len();
        let Some(sg) = geom.slots.last() else {
            return;
        };
        let (x0, w0, c0) = (sg.x, if n == 1 { sg.w.max(ph) } else { sg.w }, sg.c - sg.x);
        let Some(mut it) = self.moments.row.pop() else {
            return;
        };
        let key = it.id.live();
        let standing = self.moments.live.iter().any(|s| Some(s.key) == key && !s.ending);
        match key.and_then(|k| self.moment_live_look(k)).filter(|_| !standing) {
            Some(look) => {
                let key = key.unwrap_or(Live::Bat);
                tracing::info!("moments: {} turns into its pill beside the gear", key.name());
                let mut slot = Slot::new(key, look, now, false);
                slot.on = true;
                slot.flight = Some(Flight { home: false, x0, w0, c0, was: it.look.clone(), was_w: it.words_w, m: Glide::at(0.0), f: Glide::at(0.0) });
                self.moments.live.push(slot);
                self.moments_measure();
            }
            // Nothing to stand (its state over meanwhile, or already standing):
            // it folds back into the gear like any other.
            None => {
                it.leaving = Some((Leave::Fold, now));
                self.moments.row.push(it);
            }
        }
    }

    /// A pill whose time is over goes back into the gear it came out of.
    fn moment_fly_home(&mut self, k: usize) {
        let geom = self.moments_live_geom();
        let Some(sg) = geom.slots.iter().find(|g| g.i == k) else {
            return;
        };
        let (x0, w0) = (sg.x, sg.w);
        let s = &mut self.moments.live[k];
        tracing::info!("moments: {} back into the gear", s.key.name());
        s.flight = Some(Flight { home: true, x0, w0, c0: 0.0, was: s.look.clone(), was_w: 0.0, m: Glide::at(0.0), f: Glide::at(0.0) });
    }

    // --- the hand ---------------------------------------------------------------

    /// The pointer moved over the bar (or off it): the gear's circle hands the
    /// row back, a moment's words hold it, a live pill opens on rest.
    pub(crate) fn moments_on_hover(&mut self) {
        let hover = self.options_hover;
        if hover == Some(PillId::Settings) && !self.moments.row.is_empty() && !self.moments.handed {
            self.moments_handover();
        }
        let pin = hover == Some(PillId::Moment) && !self.moments.handed;
        if pin != self.moments.pinned {
            self.moments.pinned = pin;
            let now = Instant::now();
            for it in &mut self.moments.row {
                if pin {
                    it.pin_at = Some(now);
                } else if let Some(at) = it.pin_at.take() {
                    it.paused += now.duration_since(at);
                    if let Some(open) = it.opened_at {
                        let left = it.id.hold().saturating_sub(now.duration_since(open).saturating_sub(it.paused));
                        if left < RESUME_MIN {
                            it.paused += RESUME_MIN - left;
                        }
                    }
                }
            }
        }
        // (By its key, not its place: the strip can reorder under a still hand.)
        let on_live = match hover {
            Some(PillId::Live(i)) => self.moments_shown().get(usize::from(i)).map(|&k| self.moments.live[k].key),
            _ => None,
        };
        if on_live != self.moments.rest.map(|(k, _)| k) {
            let now = Instant::now();
            self.moments.rest = on_live.map(|k| (k, now));
            for s in &mut self.moments.live {
                s.open = false;
            }
            if let Some(key) = on_live {
                let _ = self.loop_handle.insert_source(Timer::from_duration(OPEN_AFTER), move |_, _, app: &mut App| {
                    if app.moments.rest == Some((key, now)) {
                        if let Some(s) = app.moments.live.iter_mut().find(|s| s.key == key) {
                            s.open = true;
                        }
                        app.schedule_moments_frame();
                    }
                    TimeoutAction::Drop
                });
            }
        }
        self.schedule_moments_frame();
    }

    /// A click on a moment's words: its page, in the gear's box.
    pub(crate) fn moment_click(&mut self) {
        let x = self.options_ptr.map_or(0.0, |p| p.0);
        let geom = self.moments_row_geom();
        let kind = geom
            .slots
            .iter()
            .find(|s| x >= s.x && x <= s.x + s.w)
            .or(geom.slots.first())
            .map(|s| self.moments.row[s.i].id.kind());
        self.moments_handover();
        if let Some(kind) = kind {
            self.stats_show_page(kind);
        }
    }

    /// A click on a live pill: its page.
    pub(crate) fn live_click(&mut self, i: u8) {
        let order = self.moments_shown();
        if let Some(&k) = order.get(usize::from(i)) {
            // (The echo's pill does what it says: it aligns the two.)
            if self.moments.live[k].key == Live::Echo {
                self.quick_align();
                self.schedule_moments_frame();
                return;
            }
            let kind = self.moments.live[k].key.kind();
            self.stats_show_page(kind);
        }
    }

    // --- each frame ----------------------------------------------------------------

    pub(crate) fn schedule_moments_frame(&mut self) {
        self.schedule_tick(|a| (&mut a.moments.frame_pending, &mut a.moments.last), App::tick_moments);
    }

    fn tick_moments(&mut self) {
        let now = Instant::now();
        let dt = self.moments.last.map_or(0.0, |l| now.duration_since(l).as_secs_f32().min(0.05));
        self.moments.last = Some(now);
        self.moments_logic(now);
        let mut moving = false;
        let ph = self.options_pill_h();
        let snap = settle_t(ph * 4.0);
        // The row: the gear's symbol turning into the moment's, the body
        // stretching open to its words as it does (one motion), and the other
        // way round as it folds.
        for (i, it) in self.moments.row.iter_mut().enumerate() {
            // (A live one settling stays open until the others have folded
            // into it: then it leaves the row as itself, `moment_fly_out`.)
            let leaving = matches!(it.leaving, Some((Leave::Fold, at)) if now >= at);
            // Folding, the first closes its words and then turns back into
            // the gear; one after it folds into the one before in one motion.
            let target_p = if leaving {
                if i > 0 || it.g.pos < 0.45 { 0.0 } else { 1.0 }
            } else if now >= it.enter_at {
                1.0
            } else {
                0.0
            };
            let target_g = if leaving || now < it.enter_at || it.p.pos < 0.3 { 0.0 } else { 1.0 };
            if it.id.keyed() {
                // A key's answer follows the hand: the plain approach, fastest
                // at once (a glide's gentle start would read as lag).
                for (v, t) in [(&mut it.p, target_p), (&mut it.g, target_g)] {
                    let (pos, m) = ease_toward(v.pos, t, dt, MORPH_RATE, snap);
                    *v = Glide::at(pos);
                    moving |= m;
                }
            } else {
                moving |= it.p.step(target_p, dt, MORPH_RATE, snap);
                moving |= it.g.step(target_g, dt, MORPH_RATE, snap);
            }
        }
        for s in &mut self.moments.live {
            if !s.flight.as_ref().is_some_and(|f| f.home) {
                moving |= s.q.step(f32::from(u8::from(s.on)), dt, MORPH_RATE, snap);
            }
            let tg = f32::from(u8::from(s.open));
            let (g, m2) = ease_toward(s.g, tg, dt, if tg > s.g { OPEN_RATE } else { CLOSE_RATE }, snap);
            let ts = f32::from(u8::from(s.said_until.is_some()));
            let (sh, m3) = ease_toward(s.sh, ts, dt, if ts > s.sh { OPEN_RATE } else { CLOSE_RATE }, snap);
            s.g = g;
            s.sh = sh;
            moving |= m2 || m3;
            // On its way: out, its body changes first and it sets off as it
            // does; home, it comes first and turns into the gear as it lands.
            if let Some(fl) = s.flight.as_mut() {
                let (first, then, after) = if fl.home { (&mut fl.f, &mut fl.m, HOME_AFTER) } else { (&mut fl.m, &mut fl.f, FLY_AFTER) };
                moving |= first.step(1.0, dt, MORPH_RATE, snap);
                let go = first.pos > after;
                moving |= then.step(f32::from(u8::from(go)), dt, MORPH_RATE, snap);
            }
        }
        // Landed: out, it is its pill now; home, it is the gear again.
        for s in &mut self.moments.live {
            if s.flight.as_ref().is_some_and(|f| !f.home && f.m.rests_on(1.0) && f.f.rests_on(1.0)) {
                s.flight = None;
                tracing::info!("moments: {} stands beside the gear", s.key.name());
            }
        }
        self.moments.live.retain(|s| !s.flight.as_ref().is_some_and(|f| f.home && f.m.rests_on(1.0) && f.f.rests_on(1.0)));
        // Coming home, the others follow it, close behind (they give its room
        // back as it goes, never run into it).
        let following: Vec<(usize, f32)> = {
            let geom = self.moments_live_geom();
            let gap = READING_GAP * self.options_scale();
            (0..self.moments.live.len())
                .filter(|&k| self.moments.live[k].flight.as_ref().is_some_and(|f| f.home))
                .filter_map(|k| {
                    let (r, _) = self.flyer_at(k, &geom)?;
                    let fl = self.moments.live[k].flight.as_ref()?;
                    let short = self.live_short_w(&self.moments.live[k]);
                    Some((k, ((r.x + r.w + gap - fl.x0) / (short + gap)).clamp(0.0, 1.0)))
                })
                .collect()
        };
        for (k, q) in following {
            self.moments.live[k].q = Glide::at(q);
        }
        // Something eased all the way out this frame: one more tick removes it
        // (the logic ran before the easing).
        moving |= self.moments.row.iter().any(|it| it.leaving.is_some_and(|(_, at)| now >= at) && it.p.pos < 0.02 && it.g.pos < 0.03)
            || self.moments.live.iter().any(|s| s.ending && !s.on && s.q.pos < 0.02);
        // The battery's beat keeps drawing while it stands.
        let beating = self.moments.row.iter().any(|it| it.look.beat && it.p.pos > 0.01)
            || self.moments.live.iter().any(|s| s.look.beat && (s.q.pos > 0.01 || s.flight.is_some()));
        self.moments_measure();
        self.sync_options_input();
        self.draw_options();
        if moving {
            self.schedule_moments_frame();
        } else if beating {
            // The battery's beat, at the bell's own pace (~30 frames a second).
            self.moments.last = None;
            if !self.moments.wake_pending {
                self.moments.wake_pending = true;
                let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(33)), |_, _, app: &mut App| {
                    app.moments.wake_pending = false;
                    app.schedule_moments_frame();
                    TimeoutAction::Drop
                });
            }
        } else {
            self.moments.last = None;
            self.moments_wake_later(now);
        }
    }

    /// Nothing moving: the next thing due (a hold running out, an arrival's
    /// turn, a pill's words said long enough) wakes the frames again.
    fn moments_wake_later(&mut self, now: Instant) {
        let mut due: Option<Instant> = None;
        // (Only what is still ahead: a deadline past that the logic keeps on
        // purpose — the hand on the bar, a longer hold in the row, a hovered
        // pill — is woken by its own event, never by spinning.)
        let mut at = |t: Instant| {
            if t > now {
                due = Some(due.map_or(t, |d| d.min(t)));
            }
        };
        for it in &self.moments.row {
            if it.leaving.is_none() {
                if let (Some(open), None) = (it.opened_at, it.pin_at) {
                    at(open + it.id.hold() + it.paused);
                }
            }
        }
        for s in &self.moments.live {
            if let Some(u) = s.said_until {
                at(u);
            }
        }
        if let Some((_, since)) = &self.moments.bt_waiting {
            at(*since + BT_BATTERY_WAIT);
        }
        for (id, t, waited) in &self.moments.pending {
            if !id.warns() && !id.keyed() && !*waited {
                at(*t + STALE);
            }
        }
        let Some(due) = due else {
            return;
        };
        if self.moments.wake_pending {
            return;
        }
        self.moments.wake_pending = true;
        let wait = due.saturating_duration_since(now) + Duration::from_millis(5);
        let _ = self.loop_handle.insert_source(Timer::from_duration(wait), |_, _, app: &mut App| {
            app.moments.wake_pending = false;
            app.schedule_moments_frame();
            TimeoutAction::Drop
        });
    }

    fn moments_logic(&mut self, now: Instant) {
        let on_bar = self.moment_hand_on_bar();
        // A "Connected" whose battery never came: said without it now.
        if self.moments.bt_waiting.is_some() {
            let mut said = Vec::new();
            self.moments_bt_waited(&mut said);
            for id in said {
                self.moment_arrives(id);
            }
        }
        // The row's moments: their words open, held, then folding or settling.
        // A ROW LEAVES TOGETHER, when the last one in it has been held its
        // time (a live one settling as the row folds back into the gear: seen
        // going, not under the others); only one whose state ended, or that
        // the full screen blocks, leaves on its own.
        // (Each with how it goes: one leaving on its own — its state over,
        // or the full screen — folds; a row whose time is over, its live ones
        // settle.)
        let mut expired: Vec<(usize, Leave)> = Vec::new();
        let absorbed = self.moment_absorbed();
        let mut all_held = true;
        let mut any_live = false;
        for i in 0..self.moments.row.len() {
            // A live state that WAS true as it came and ended meanwhile: the
            // moment goes at once (never one that was not to begin with).
            let gone_live = {
                let it = &self.moments.row[i];
                // (The charger's own moment keeps its hold even so: it says
                // what happened — plugged in — and turns to "Charged" if the
                // battery stops charging meanwhile.)
                it.was_live && it.id != Moment::ChargerIn && it.id.live().is_some_and(|k| self.moment_live_look(k).is_none())
            };
            let it = &mut self.moments.row[i];
            if now < it.enter_at || it.leaving.is_some() {
                continue;
            }
            if it.opened_at.is_none() && it.g.pos > 0.95 {
                it.opened_at = Some(now);
            }
            let blocked = absorbed && it.id.rank() != 1 && !it.id.keyed();
            let held = it.opened_at.is_some_and(|o| now.duration_since(o).saturating_sub(it.paused) > it.id.hold());
            if it.pin_at.is_none() && (gone_live || blocked) {
                expired.push((i, Leave::Fold));
                continue;
            }
            all_held &= held && it.pin_at.is_none();
            any_live |= it.id.live().is_some();
        }
        // The whole row, its time over — settling moves the bar: never while
        // the hand is on it.
        let waiting = self.moments.row.iter().any(|it| it.leaving.is_none() && now < it.enter_at);
        if all_held && !waiting && !(any_live && on_bar) {
            for (i, it) in self.moments.row.iter().enumerate() {
                if it.leaving.is_none() && !expired.iter().any(|(j, _)| *j == i) {
                    let settles = it.id.live().is_some_and(|k| {
                        self.moment_live_look(k).is_some() && !self.moments.live.iter().any(|s| s.key == k && !s.ending)
                    });
                    expired.push((i, if settles { Leave::Settle } else { Leave::Fold }));
                }
            }
        }
        // Several leaving together go outermost first.
        expired.sort_unstable_by_key(|e| std::cmp::Reverse(e.0));
        for (k, (i, how)) in expired.into_iter().enumerate() {
            let it = &mut self.moments.row[i];
            if it.leaving.is_none() {
                it.leaving = Some((how, now + STAGGER * k as u32));
            }
        }
        self.moments.row.retain(|it| !(it.leaving.is_some() && it.p.pos < 0.02 && it.g.pos < 0.03 && it.leaving.is_some_and(|(_, at)| now >= at)));
        // A live one settling leaves the row as itself once nothing stands
        // after it (those fold first, into it).
        while self.moments.row.last().is_some_and(|it| matches!(it.leaving, Some((Leave::Settle, at)) if now >= at)) {
            self.moment_fly_out(now);
        }
        if self.moments.row.is_empty() {
            self.moments.handed = false;
            self.moments.pinned = false;
        }
        // The row's looks follow what they show (the charge, the name coming in).
        for i in 0..self.moments.row.len() {
            let id = self.moments.row[i].id;
            if let Some(look) = self.moment_look(id) {
                self.moments.row[i].look = look;
            }
        }
        // The live pills: a change or an end said in place.
        for i in 0..self.moments.live.len() {
            if self.moments.live[i].ending {
                continue;
            }
            let key = self.moments.live[i].key;
            match self.moment_live_look(key) {
                Some(look) => {
                    let s = &mut self.moments.live[i];
                    if s.look.glyph != look.glyph || s.look.signal != look.signal {
                        s.said_until = Some(now + SAID);
                    }
                    s.look = look;
                }
                None => {
                    let end = self.moment_end_look(key, &self.moments.live[i].look);
                    let s = &mut self.moments.live[i];
                    s.ending = true;
                    s.look = end;
                    s.said_until = Some(now + SAID);
                    tracing::info!("moments: {} over, said in place", key.name());
                }
            }
        }
        // What goes on with no slot yet stands beside the gear by itself
        // (its arrival dropped, or none: unplugged under 10 %, the start) —
        // unless it is arriving now.
        for key in Live::ALL {
            let has = self.moments.live.iter().any(|s| s.key == key)
                || self.moments.row.iter().any(|it| it.id.live() == Some(key))
                || self.moments.pending.iter().any(|(id, _, _)| id.live() == Some(key));
            if !has {
                if let Some(look) = self.moment_live_look(key) {
                    self.moments.live.push(Slot::new(key, look, now, false));
                }
            }
        }
        let order = self.moments_order();
        let hovered = self.moments.rest.map(|(k, _)| k);
        // Who stands when more want to than there is room for: the most
        // important (their places stay by age, newest nearest the gear).
        let mut by_rank: Vec<usize> = (0..self.moments.live.len()).filter(|&k| !self.moments.live[k].ending).collect();
        by_rank.sort_by(|&a, &b| {
            let (sa, sb) = (&self.moments.live[a], &self.moments.live[b]);
            sa.look.rank.cmp(&sb.look.rank).then(sb.born.cmp(&sa.born))
        });
        // A pill whose time is over goes back into the gear when nothing is
        // between them and the gear is free; else it goes where it stands.
        let gear_free = self.moments.row.is_empty() && !self.moments_flying() && !self.moment_absorbed();
        let first = order.iter().copied().find(|&k| self.moments.live[k].q.pos > 0.001);
        let mut home = None;
        for &k in &order {
            let s = &mut self.moments.live[k];
            if s.flight.is_some() {
                continue;
            }
            if s.said_until.is_some_and(|u| now >= u) && hovered != Some(s.key) {
                s.said_until = None;
            }
            let want = if s.ending {
                s.said_until.is_some() || s.sh > 0.03
            } else {
                by_rank.iter().position(|&j| j == k).is_some_and(|r| r < LIVE_MAX)
            };
            // Coming, going, making room: all move the bar — not under the hand.
            if want != s.on && !on_bar {
                if !want && s.ending && gear_free && first == Some(k) && home.is_none() && s.q.pos > 0.98 {
                    home = Some(k);
                } else {
                    s.on = want;
                }
            }
        }
        if let Some(k) = home {
            self.moment_fly_home(k);
        }
        self.moments.live.retain(|s| !(s.flight.is_none() && s.ending && !s.on && s.q.pos < 0.02));
        self.moments_schedule(now);
        // The bar called for a key over a full screen goes back as it came —
        // once nothing is out or on its way (not before its pill came out).
        if self.moments.row.is_empty()
            && self.moments.pending.is_empty()
            && std::mem::take(&mut self.moments.called_bar)
            && self.options_fullscreen
            && !self.options_ptr_on_bar()
        {
            self.schedule_options_hide();
        }
    }

    /// The live pills in their order beside the gear: the newest nearest it.
    /// (Each comes out of the gear and the others make room — nothing ever
    /// passes over another on its way.)
    fn moments_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.moments.live.len()).collect();
        order.sort_by(|&a, &b| self.moments.live[b].born.cmp(&self.moments.live[a].born));
        order
    }

    /// The live pills the bar lists, in order (`PillId::Live(i)` is the i-th):
    /// those standing — one on its way is the gear's to draw.
    fn moments_shown(&self) -> Vec<usize> {
        self.moments_order()
            .into_iter()
            .filter(|&k| {
                let sl = &self.moments.live[k];
                sl.flight.is_none() && sl.q.pos > 0.001
            })
            .collect()
    }

    /// Words measured as they change (the renderer measures through `&mut`).
    fn moments_measure(&mut self) {
        let s = self.options_scale();
        let px = VALUE_PX * s;
        let Some(rd) = self.options_renderer.as_mut() else {
            return;
        };
        for it in &mut self.moments.row {
            if it.measured != it.look.words {
                it.words_w = rd.measure_text(&it.look.words, px, Some(NERD));
                it.measured = it.look.words.clone();
            }
        }
        for sl in &mut self.moments.live {
            if sl.measured.0 != sl.look.short || sl.measured.1 != sl.look.words {
                sl.short_w = if sl.look.short.is_empty() { 0.0 } else { rd.measure_text(&sl.look.short, px, Some(NERD)) };
                sl.long_w = rd.measure_text(&sl.look.words, px, Some(NERD));
                sl.measured = (sl.look.short.clone(), sl.look.words.clone());
            }
        }
    }

    // --- geometry -------------------------------------------------------------------

    /// Whether the gear is out as a row of moments.
    pub(crate) fn moments_row_out(&self) -> bool {
        !self.moments.row.is_empty()
    }

    /// Whether a pill is on its way between the gear and its place.
    pub(crate) fn moments_flying(&self) -> bool {
        self.moments.live.iter().any(|s| s.flight.is_some())
    }

    /// The gear draws the moments: its row out, or a pill on its way (the gear
    /// reborn behind it, or giving way under it).
    pub(crate) fn moments_draw_gear(&self) -> bool {
        self.moments_row_out() || self.moments_flying()
    }

    /// The row as the gear's pill grown: one slot per moment, the first one's
    /// symbol on the gear's centre (its square handing to the next as it goes).
    fn moments_row_geom(&self) -> RowGeom {
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let slot = ph + SLOT_AIR * s;
        let mut x = EDGE_PAD;
        let mut first = 1.0;
        let mut slots = Vec::with_capacity(self.moments.row.len());
        for (i, it) in self.moments.row.iter().enumerate() {
            let p = it.p.pos.clamp(0.0, 1.0);
            let g = it.g.pos.clamp(0.0, 1.0);
            let area = lerp(slot, ph, first);
            let ink = ICON_PX * it.look.scale * it.look.ink * s;
            let open = area / 2.0 + words_off(ink, s) + it.words_w + READING_PAD * s;
            let w = lerp(area, open.max(area), g) * p;
            slots.push(SlotGeom { i, x, w, c: x + area / 2.0, ink });
            x += w;
            first *= 1.0 - p;
        }
        RowGeom { w: (x - EDGE_PAD).max(ph), slots, face: first }
    }

    /// What the moments cover PAST the gear's circle: the row, and a pill on
    /// its way (what stands there leaves the bar meanwhile, as under the
    /// readout — a fade would put its symbol over the cover).
    pub(crate) fn moments_cover_rect(&self) -> Option<Rect> {
        let ph = self.options_pill_h();
        let start = EDGE_PAD + ph;
        let mut end = start;
        if self.moments_row_out() {
            end = end.max(EDGE_PAD + self.moments_row_geom().w);
        }
        if self.moments_flying() {
            let geom = self.moments_live_geom();
            for k in 0..self.moments.live.len() {
                if let Some((r, _)) = self.flyer_at(k, &geom) {
                    end = end.max(r.x + r.w);
                }
            }
        }
        (end - start > 0.5).then(|| Rect::new(start, PILL_MARGIN_Y, end - start, ph))
    }

    /// Where the row is the moments' and not the gear's (a pill of its own,
    /// under the gear's circle, for the hand).
    pub(crate) fn moments_words_rect(&self) -> Option<Rect> {
        if self.moments.row.is_empty() || self.moments.handed {
            return None;
        }
        let ph = self.options_pill_h();
        let w = self.moments_row_geom().w - ph;
        (w > 1.0).then(|| Rect::new(EDGE_PAD + ph, PILL_MARGIN_Y, w, ph))
    }

    /// A live pill's symbol square: a slot's, or the round pill's alone.
    fn live_area(&self, look: &Look) -> f32 {
        let ph = self.options_pill_h();
        if look.short.is_empty() {
            ph
        } else {
            ph + SLOT_AIR * self.options_scale()
        }
    }

    fn live_short_w(&self, sl: &Slot) -> f32 {
        let s = self.options_scale();
        let area = self.live_area(&sl.look);
        if sl.look.short.is_empty() {
            return area;
        }
        let ink = ICON_PX * sl.look.scale * sl.look.ink * s;
        (area / 2.0 + words_off(ink, s) + sl.short_w + READING_PAD * s).max(area)
    }

    fn live_long_w(&self, sl: &Slot) -> f32 {
        let s = self.options_scale();
        let area = self.live_area(&sl.look);
        let ink = ICON_PX * sl.look.scale * sl.look.ink * s;
        (area / 2.0 + words_off(ink, s) + sl.long_w + READING_PAD * s).max(self.live_short_w(sl))
    }

    /// The live pills beside the gear, each a pill of its own, the newest
    /// nearest the gear: each one's place now — the room before it made by
    /// those before it (by their `q`), their words open pushing it — and
    /// where they end SHUT (what stands after them is placed from that: words
    /// opening go over, never push). A pill on its way has its place here too.
    fn moments_live_geom(&self) -> LiveGeom {
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let gap = READING_GAP * s;
        let start = EDGE_PAD + ph + self.power_room();
        let mut x = start + gap;
        let mut shut = start;
        let mut reach = start;
        let mut slots = Vec::new();
        for k in self.moments_order() {
            let sl = &self.moments.live[k];
            let q = sl.q.pos.clamp(0.0, 1.0);
            let short = self.live_short_w(sl);
            let open = sl.g.max(sl.sh).clamp(0.0, 1.0);
            let w = lerp(short, self.live_long_w(sl), open);
            let area = self.live_area(&sl.look);
            let ink = ICON_PX * sl.look.scale * sl.look.ink * s;
            slots.push(SlotGeom { i: k, x, w, c: x + area / 2.0, ink });
            if sl.flight.is_none() && q > 0.001 {
                reach = reach.max(x + w);
            }
            x += (w + gap) * q;
            shut += (short + gap) * q;
        }
        LiveGeom { start, shut, reach, slots }
    }

    /// How much of the bar right of the gear the live pills take now (what
    /// stands after them moves over by it).
    pub(crate) fn moments_live_room(&self) -> f32 {
        if self.moments.live.is_empty() {
            return 0.0;
        }
        let g = self.moments_live_geom();
        (g.shut - g.start).max(0.0)
    }

    /// Where a live pill's open words reach past where the pills end shut:
    /// what stands there leaves the bar meanwhile (words open over, never push).
    pub(crate) fn moments_live_spill(&self) -> Option<Rect> {
        if self.moments.live.is_empty() {
            return None;
        }
        let g = self.moments_live_geom();
        let over = g.reach - g.shut;
        (over > 0.5).then(|| Rect::new(g.shut, PILL_MARGIN_Y, over, self.options_pill_h()))
    }

    /// The live pills as the bar's pills: one per pill standing, for the hand
    /// and the draw.
    pub(crate) fn moments_live_rects(&self) -> Vec<(PillId, Rect)> {
        if self.moments.live.is_empty() {
            return Vec::new();
        }
        let g = self.moments_live_geom();
        let ph = self.options_pill_h();
        self.moments_shown()
            .into_iter()
            .enumerate()
            .filter_map(|(pos, k)| {
                let sg = g.slots.iter().find(|sg| sg.i == k)?;
                Some((PillId::Live(pos as u8), Rect::new(sg.x, PILL_MARGIN_Y, sg.w.max(1.0), ph)))
            })
            .collect()
    }

    pub(crate) fn live_reachable(&self, i: u8) -> bool {
        self.moments_shown().get(usize::from(i)).is_some_and(|&k| self.moments.live[k].q.pos > 0.5)
    }

    /// Where a pill on its way is now: its body, and its symbol's centre.
    fn flyer_at(&self, k: usize, geom: &LiveGeom) -> Option<(Rect, f32)> {
        let sl = self.moments.live.get(k)?;
        let fl = sl.flight.as_ref()?;
        let sg = geom.slots.iter().find(|g| g.i == k)?;
        let ph = self.options_pill_h();
        let area = self.live_area(&sl.look);
        let (m, f) = (fl.m.pos.clamp(0.0, 1.0), fl.f.pos.clamp(0.0, 1.0));
        let (x, w, c) = if fl.home {
            let x = lerp(fl.x0, EDGE_PAD, f);
            (x, lerp(fl.w0, ph, m), lerp(area, ph, m) / 2.0)
        } else {
            let x = lerp(fl.x0, sg.x, f);
            (x, lerp(fl.w0, self.live_short_w(sl), m), lerp(fl.c0, area / 2.0, m))
        };
        Some((Rect::new(x, PILL_MARGIN_Y, w, ph), x + c))
    }

    /// How much of the gear is there, 0 → 1: born behind a pill leaving its
    /// place, its edge on the pill's as it goes (never under it), or giving
    /// way the same way under one coming home.
    fn moments_gear_k(&self, geom: &LiveGeom) -> f32 {
        let ph = self.options_pill_h();
        (0..self.moments.live.len())
            .filter_map(|k| self.flyer_at(k, geom))
            .map(|(r, _)| (2.0 * (r.x - EDGE_PAD) / ph - 1.0).clamp(0.0, 1.0))
            .fold(1.0, f32::min)
    }

    // --- drawing --------------------------------------------------------------------

    /// The bar's plain pill: its soft edge and its rest wash.
    pub(crate) fn push_plain_pill(&self, scene: &mut Scene, r: Rect, a: f32) {
        if r.w <= 0.5 || a <= 0.004 {
            return;
        }
        let radius = r.h.min(r.w) / 2.0;
        push_neumorph(scene, r, radius, self.options_bar_is_bright(), a);
        let wash = self.options_rest_wash();
        scene.rects.push(RectInst { rect: r, radius, color: [wash[0], wash[1], wash[2], wash[3] * a], glass: 0.0, border: 0.0 });
    }

    /// One slot's ground over the plain pill: a warning's alarm (the bell's),
    /// else the lighter wash only as far as `open` says — a live pill under a
    /// resting hand (a moment passes 0: the plain pill, not the hover's).
    pub(crate) fn push_moment_ground(&self, scene: &mut Scene, r: Rect, look: &Look, presence: f32, open: f32, now: Instant) {
        if r.w <= 0.5 || presence <= 0.002 {
            return;
        }
        let radius = r.h.min(r.w) / 2.0;
        let bright = self.options_bar_is_bright();
        match look.signal {
            Some(sig @ (Signal::Red | Signal::Yellow)) => {
                let c = sig.srgb(bright);
                let (mix, fill, glow) = if look.beat {
                    let b = beat(now);
                    (BEAT_MIX * b, BEAT_FILL, BEAT_GLOW * b)
                } else {
                    (ALARM_MIX, ALARM_FILL, ALARM_GLOW)
                };
                scene.rects.push(RectInst { rect: r, radius, color: [c[0], c[1], c[2], fill * mix * presence], glass: 0.0, border: 0.0 });
                scene.overlay_shadows.push(ShadowInst {
                    rect: r,
                    radius,
                    blur: 3.0,
                    color: [c[0], c[1], c[2], glow * presence],
                    edges: [1.0, 1.0, 1.0, 1.0],
                });
            }
            _ => {
                let wash = stats_lit_wash(bright);
                if open > 0.001 {
                    scene.rects.push(RectInst { rect: r, radius, color: [wash[0], wash[1], wash[2], wash[3] * open * presence], glass: 0.0, border: 0.0 });
                }
            }
        }
    }

    /// A symbol's colour: the bar's ink, a reading's pastel of its signal.
    pub(crate) fn symbol_tint(&self, look: &Look) -> [f32; 4] {
        let ink = self.options_text_color();
        let bright = self.options_bar_is_bright();
        look.signal.map_or(ink, |sig| sig.tint(ink, bright))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_moment_symbol(&self, scene: &mut Scene, look: &Look, tint: [f32; 4], c: f32, y: f32, alpha: f32, size: f32, clip: Rect) {
        if alpha <= 0.004 {
            return;
        }
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let px = ICON_PX * look.scale * s * size;
        scene.labels.push(Label {
            text: look.glyph.to_owned(),
            pos: (c, y + (ph - px * 1.2) / 2.0),
            max_w: px * 2.0,
            font_px: px,
            line_px: px * 1.2,
            centered: true,
            dim: false,
            cache: false,
            family: Some(NERD),
            color: Some([tint[0], tint[1], tint[2], tint[3] * alpha]),
            clip: Some(clip),
        });
    }

    /// The gear's own symbol, as the bar draws it, at `size` (it shrinks out
    /// as a moment's comes, and grows back as it goes).
    pub(crate) fn push_gear_glyph(&self, scene: &mut Scene, gear: Rect, glyph: &str, cx: f32, size: f32, alpha: f32) {
        if alpha <= 0.004 {
            return;
        }
        let s = self.options_scale();
        let ink = self.options_text_color();
        let (font_px, line_px) = (crate::options::FONT_PX * s * size, LINE_PX * s * size);
        scene.labels.push(Label {
            text: glyph.to_owned(),
            pos: (cx, gear.y + (gear.h - line_px) / 2.0),
            max_w: gear.w + 4.0,
            font_px,
            line_px,
            centered: true,
            dim: false,
            cache: size >= 1.0,
            family: Some(NERD),
            color: Some([ink[0], ink[1], ink[2], ink[3] * alpha]),
            clip: None,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_moment_words(&self, scene: &mut Scene, text: &str, x: f32, y: f32, w: f32, alpha: f32, clip: Rect) {
        if alpha <= 0.004 || text.is_empty() {
            return;
        }
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let ink = self.options_text_color();
        scene.labels.push(Label {
            text: text.to_owned(),
            pos: (x, y + (ph - LINE_PX * s) / 2.0),
            max_w: w + 1.0,
            font_px: VALUE_PX * s,
            line_px: LINE_PX * s,
            centered: false,
            dim: false,
            cache: false,
            family: Some(NERD),
            color: Some([ink[0], ink[1], ink[2], ink[3] * alpha]),
            clip: Some(clip),
        });
    }

    /// The gear and what it is doing: grown into its row of moments (one
    /// body: its symbol turning into the first moment's, stretching open to
    /// the words), or reborn behind a pill leaving it / giving way under one
    /// coming home — and those pills on their way, over it.
    pub(crate) fn push_moment_row(&self, scene: &mut Scene, gear: Rect, gear_glyph: &str) {
        let now = Instant::now();
        let ph = self.options_pill_h();
        let s = self.options_scale();
        let live = self.moments_live_geom();
        if self.moments.row.is_empty() {
            let k = self.moments_gear_k(&live);
            if k > 0.001 {
                let d = gear.h * k;
                let r = Rect::new(gear.x + (gear.w - d) / 2.0, gear.y + (gear.h - d) / 2.0, d, d);
                self.push_plain_pill(scene, r, 1.0);
                self.push_gear_glyph(scene, gear, gear_glyph, gear.x + gear.w / 2.0, k, k);
            }
        } else {
            let geom = self.moments_row_geom();
            let r = Rect::new(gear.x, gear.y, geom.w, gear.h);
            self.push_plain_pill(scene, r, 1.0);
            for (k, sg) in geom.slots.iter().enumerate() {
                let it = &self.moments.row[sg.i];
                let p = it.p.pos.clamp(0.0, 1.0);
                // (The first fills the gear's circle from its first frame and
                // comes in by its strength; a later one by its strength squared,
                // so it is not a sliver while it is narrow.)
                let (w, presence) = if k == 0 { (sg.w.max(ph), p) } else { (sg.w, p * p) };
                let slot = Rect::new(sg.x, r.y, w, r.h);
                // A moment wears the plain pill (Max, 2026-11-30: "it should use the
                // plain pill color, not the hovered color"); only a warning its alarm.
                self.push_moment_ground(scene, slot, &it.look, presence, 0.0, now);
                // A key's level, filling the pill from its start as far as it goes.
                if let Some(level) = it.look.level {
                    let g = it.g.pos.clamp(0.0, 1.0);
                    let fw = sg.w * level;
                    if g > 0.001 && fw > 0.5 {
                        let ink = self.options_text_color();
                        scene.rects.push(RectInst {
                            rect: Rect::new(sg.x, r.y, fw, r.h),
                            radius: (r.h / 2.0).min(fw / 2.0),
                            color: [ink[0], ink[1], ink[2], 0.10 * g],
                            glass: 0.0,
                            border: 0.0,
                        });
                    }
                }
            }
            for sg in &geom.slots {
                let it = &self.moments.row[sg.i];
                let slot = Rect::new(sg.x, r.y, sg.w, r.h);
                let a = back(it.p.pos.clamp(0.0, 1.0));
                self.push_moment_symbol(scene, &it.look, self.symbol_tint(&it.look), sg.c, r.y, a, lerp(MORPH_SIZE, 1.0, a), r);
                // The words come in as the body's end uncovers them.
                let wa = ((it.g.pos - 0.2) / 0.6).clamp(0.0, 1.0);
                self.push_moment_words(scene, &it.look.words, sg.c + words_off(sg.ink, s), r.y, it.words_w, wa, slot);
            }
            // The gear's own symbol: out on the front half of the first
            // arrival, shrinking, back on the back half of the last one's going.
            let a = front(geom.face);
            self.push_gear_glyph(scene, gear, gear_glyph, gear.x + gear.w / 2.0, lerp(MORPH_SIZE, 1.0, a), a);
        }
        for k in 0..self.moments.live.len() {
            self.push_flyer(scene, k, &live, gear, gear_glyph, now);
        }
    }

    /// A pill on its way. Out: the moment's body shrinking to its pill's —
    /// the words giving way to the figure — as it sets off for its place.
    /// Home: on its way back, it shrinks into the gear's circle as it lands,
    /// its symbol turning into the gear's.
    #[allow(clippy::too_many_arguments)]
    fn push_flyer(&self, scene: &mut Scene, k: usize, geom: &LiveGeom, gear: Rect, gear_glyph: &str, now: Instant) {
        let sl = &self.moments.live[k];
        let Some(fl) = sl.flight.as_ref() else {
            return;
        };
        let Some((r, c)) = self.flyer_at(k, geom) else {
            return;
        };
        let s = self.options_scale();
        let m = fl.m.pos.clamp(0.0, 1.0);
        let y = r.y;
        self.push_plain_pill(scene, r, 1.0);
        let ink = ICON_PX * sl.look.scale * sl.look.ink * s;
        let tint = self.symbol_tint(&sl.look);
        if fl.home {
            self.push_moment_ground(scene, r, &sl.look, 1.0 - m, 0.0, now);
            let out = 1.0 - (m * 2.0).min(1.0);
            self.push_moment_symbol(scene, &sl.look, tint, c, y, out, lerp(MORPH_SIZE, 1.0, out), r);
            let back_in = back(m);
            self.push_gear_glyph(scene, gear, gear_glyph, c, lerp(MORPH_SIZE, 1.0, back_in), back_in);
            self.push_moment_words(scene, &sl.look.short, c + words_off(ink, s), y, sl.short_w, (1.0 - m / WORDS_HALF).clamp(0.0, 1.0), r);
            return;
        }
        // The moment's alarm giving way to its pill's (the same, for a warning
        // that stays one).
        self.push_moment_ground(scene, r, &fl.was, 1.0 - m, 0.0, now);
        self.push_moment_ground(scene, r, &sl.look, m, 0.0, now);
        let was_tint = self.symbol_tint(&fl.was);
        if fl.was.glyph == sl.look.glyph && fl.was.scale == sl.look.scale {
            // One symbol, its colour turning to the pill's.
            self.push_moment_symbol(scene, &sl.look, lerp4(was_tint, tint, m), c, y, 1.0, 1.0, r);
        } else {
            let out = 1.0 - (m * 2.0).min(1.0);
            self.push_moment_symbol(scene, &fl.was, was_tint, c, y, out, lerp(MORPH_SIZE, 1.0, out), r);
            self.push_moment_symbol(scene, &sl.look, tint, c, y, back(m), lerp(MORPH_SIZE, 1.0, back(m)), r);
        }
        let was_ink = ICON_PX * fl.was.scale * fl.was.ink * s;
        // The words out, then the figure in, as the body shrinks to it.
        self.push_moment_words(scene, &fl.was.words, c + words_off(was_ink, s), y, fl.was_w, (1.0 - m / WORDS_HALF).clamp(0.0, 1.0), r);
        self.push_moment_words(scene, &sl.look.short, c + words_off(ink, s), y, sl.short_w, ((m - WORDS_HALF) / WORDS_HALF).clamp(0.0, 1.0), r);
    }

    /// The i-th live pill standing beside the gear: its ground with its alarm
    /// or its light, the symbol, the figure, and its words over the figure as
    /// they open. One that comes or goes by itself (not out of the gear) grows
    /// from a dot at its left into its circle and opens into the pill — the
    /// other way round as it goes.
    pub(crate) fn push_live_pill(&self, scene: &mut Scene, i: u8) {
        let now = Instant::now();
        let Some(&k) = self.moments_shown().get(usize::from(i)) else {
            return;
        };
        let geom = self.moments_live_geom();
        let Some(sg) = geom.slots.iter().find(|g| g.i == k) else {
            return;
        };
        let sl = &self.moments.live[k];
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let q = sl.q.pos.clamp(0.0, 1.0);
        let d = (q / 0.4).min(1.0);
        let open_up = ((q - 0.4) / 0.6).clamp(0.0, 1.0);
        let wq = open_up * open_up * (3.0 - 2.0 * open_up);
        let dw = ph * d;
        let r = Rect::new(sg.x, PILL_MARGIN_Y + (ph - dw) / 2.0, if wq > 0.0 { lerp(ph, sg.w, wq) } else { dw }, dw);
        self.push_plain_pill(scene, r, 1.0);
        self.push_moment_ground(scene, r, &sl.look, q, sl.g.clamp(0.0, 1.0), now);
        let area = self.live_area(&sl.look);
        let c = sg.x + lerp(dw / 2.0, area / 2.0, wq);
        let sa = ((q - 0.25) / 0.35).clamp(0.0, 1.0);
        let row = Rect::new(sg.x, PILL_MARGIN_Y, sg.w, ph);
        self.push_moment_symbol(scene, &sl.look, self.symbol_tint(&sl.look), c, row.y, sa, lerp(MORPH_SIZE, 1.0, sa), r);
        let wx = c + words_off(sg.ink, s);
        let open = sl.g.max(sl.sh).clamp(0.0, 1.0);
        // The figure leaves on the front half of the opening, the words
        // come in on the back half (never both over each other).
        self.push_moment_words(scene, &sl.look.short, wx, row.y, sl.short_w, wq * (1.0 - open * 2.0).clamp(0.0, 1.0), r);
        self.push_moment_words(scene, &sl.look.words, wx, row.y, sl.long_w, wq * back(open), r);
    }
}

/// A connected Bluetooth device, as the moments compare them.
#[derive(Debug, Clone, PartialEq)]
struct BtDev {
    addr: String,
    name: String,
    battery: Option<u8>,
    /// Apple's: its battery comes over its own channel, a moment after.
    apple: bool,
}

/// Whether a device just connected may be said: with its battery, or with
/// none coming (not an Apple one), or once it waited long enough.
fn connect_ready(battery: Option<u8>, apple: bool, waited: Duration) -> bool {
    battery.is_some() || !apple || waited >= BT_BATTERY_WAIT
}

/// "AirPods Pro · 100% · Connected": the name, the battery when told, the word.
fn device_words(name: &str, battery: Option<u8>, word: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !name.is_empty() {
        parts.push(name.to_owned());
    }
    if let Some(b) = battery {
        parts.push(format!("{b}%"));
    }
    parts.push(word.to_owned());
    parts.join(" · ")
}

/// The sound's (or the microphone's) level and whether it is muted (`wpctl`).
fn read_volume(target: &str) -> Option<(f32, bool)> {
    let out = std::process::Command::new("wpctl").args(["get-volume", target]).output().ok()?;
    crate::controls::parse_volume(&String::from_utf8_lossy(&out.stdout)).map(|(l, m)| (l as f32, m))
}

/// The processor's limit (°C): its package sensor's `temp1_max`, else 100.
fn temp_limit() -> f32 {
    thread_local! { static LIMIT: std::cell::OnceCell<f32> = const { std::cell::OnceCell::new() }; }
    LIMIT.with(|c| {
        *c.get_or_init(|| {
            let Ok(dir) = std::fs::read_dir("/sys/class/hwmon") else { return 100.0 };
            for e in dir.flatten() {
                let name = std::fs::read_to_string(e.path().join("name")).unwrap_or_default();
                if matches!(name.trim(), "coretemp" | "k10temp" | "zenpower" | "cpu_thermal") {
                    if let Some(m) = std::fs::read_to_string(e.path().join("temp1_max")).ok().and_then(|t| t.trim().parse::<f32>().ok()) {
                        if m > 0.0 {
                            return m / 1000.0;
                        }
                    }
                }
            }
            100.0
        })
    })
}

/// How often the processor has slowed itself for heat (Intel's package
/// counter); `None` where the machine keeps none.
fn throttle_count() -> Option<u64> {
    std::fs::read_to_string("/sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_count")
        .ok()?
        .trim()
        .parse()
        .ok()
}

impl Slot {
    fn new(key: Live, look: Look, now: Instant, there: bool) -> Self {
        Self {
            key,
            born: now,
            look,
            q: Glide::at(f32::from(u8::from(there))),
            on: there,
            flight: None,
            g: 0.0,
            open: false,
            sh: 0.0,
            said_until: None,
            ending: false,
            short_w: 0.0,
            long_w: 0.0,
            measured: (String::new(), String::new()),
        }
    }
}

/// A slot of the row or the strip: whose, where, its symbol's centre and ink.
struct SlotGeom {
    i: usize,
    x: f32,
    w: f32,
    c: f32,
    ink: f32,
}

struct RowGeom {
    w: f32,
    slots: Vec<SlotGeom>,
    /// How much of the gear is the gear: 1 at rest, 0 while a moment wears it.
    face: f32,
}

struct LiveGeom {
    /// Where the live pills begin (the gear's end), where they end shut, and
    /// how far their bodies reach now (words open go over what is after).
    start: f32,
    shut: f32,
    reach: f32,
    slots: Vec<SlotGeom>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_are_the_studys_and_unique() {
        let mut ranks: Vec<u8> = Moment::ALL.iter().map(|m| m.rank()).collect();
        ranks.sort_unstable();
        ranks.dedup();
        assert_eq!(ranks.len(), Moment::ALL.len());
        assert_eq!(Moment::BatteryOut.rank(), 1);
    }

    #[test]
    fn only_confirmations_are_not_warnings() {
        for m in Moment::ALL {
            let confirms = matches!(
                m,
                Moment::Connected
                    | Moment::Disconnected
                    | Moment::Joined
                    | Moment::ChargerIn
                    | Moment::ChargerOut
                    | Moment::Volume
                    | Moment::Brightness
                    | Moment::Mic
            );
            assert_eq!(m.warns(), !confirms, "{m:?}");
        }
    }

    #[test]
    fn airpods_wait_for_their_battery_a_while() {
        // AirPods with no battery yet: wait; with it: go; never forever.
        assert!(!connect_ready(None, true, Duration::from_secs(1)));
        assert!(connect_ready(Some(100), true, Duration::ZERO));
        assert!(connect_ready(None, true, BT_BATTERY_WAIT));
        // A speaker that tells no battery: at once.
        assert!(connect_ready(None, false, Duration::ZERO));
    }

    #[test]
    fn a_device_says_its_name_battery_and_state() {
        assert_eq!(device_words("AirPods Pro", Some(100), "Connected"), "AirPods Pro · 100% · Connected");
        assert_eq!(device_words("JBL Flip 5", None, "Disconnected"), "JBL Flip 5 · Disconnected");
        assert_eq!(device_words("", None, "Disconnected"), "Disconnected");
    }

    #[test]
    fn only_the_keys_answers_are_keyed() {
        for m in Moment::ALL {
            assert_eq!(m.keyed(), matches!(m, Moment::Volume | Moment::Brightness | Moment::Mic), "{m:?}");
            if m.keyed() {
                assert!(m.live().is_none() && m.hold() <= Duration::from_millis(1500));
            }
        }
    }

    #[test]
    fn what_goes_on_settles_beside_the_gear() {
        assert_eq!(Moment::ChargerIn.live(), Some(Live::Bat));
        assert_eq!(Moment::Load.live(), Some(Live::Cpu));
        assert_eq!(Moment::NetLost.live(), Some(Live::Net));
        assert_eq!(Moment::MemFull.live(), Some(Live::Ram));
        assert_eq!(Moment::Connected.live(), None);
        assert_eq!(Moment::DiskFull.live(), None);
    }

    #[test]
    fn every_moment_has_a_name_for_the_rig() {
        let mut names: Vec<&str> = Moment::ALL.iter().map(|m| m.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Moment::ALL.len());
    }

    #[test]
    fn the_symbols_change_halves_meet() {
        // The gear's symbol is gone by the half; the moment's starts there.
        assert!(front(0.5) <= 0.0 + f32::EPSILON);
        assert!(back(0.5) <= 0.0 + f32::EPSILON);
        assert!((front(1.0) - 1.0).abs() < 1e-6 && (back(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_beat_breathes_and_never_vanishes() {
        let b = beat(Instant::now());
        assert!((0.35..=1.0).contains(&b));
    }
}

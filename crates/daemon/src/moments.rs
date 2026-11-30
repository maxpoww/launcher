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
//! THREE KINDS, ONE MATERIAL — the readout's own pills:
//!
//! - A **moment** (something just happened: headphones on, the Wi-Fi joined)
//!   is the gear's own pill grown into that reading's open slot for a few
//!   seconds: the gear's symbol leaves on the front half of the bar's one
//!   tempo, the reading's comes in on the back half, then its words open as a
//!   slot of the readout opens (95 % in 120 ms) — and all of it back again.
//! - A **warning** is a moment in the bell's alarm ground: its colour at 33 %
//!   with a soft glow (the battery at its end beating, as the bell does).
//! - A **live pill** (what goes on for a while: charging, the CPU overloaded,
//!   memory nearly full, the network lost) arrives as a moment, then SETTLES
//!   beside the gear — sliding out from behind it as the readout does — and
//!   stands there as a slot of a strip of its own, symbol and figure, until
//!   it is over; a change or its end is said in place, in its own words, and
//!   it goes back behind the gear. At most two at once.
//!
//! Several arriving together share ONE row out of the gear, up to three,
//! 60 ms apart (the window controls' stagger), the most important nearest
//! the gear; they leave outermost first.
//!
//! UNDER THE HAND. The gear's circle is always the gear: the pointer on it and
//! the row folds (the live ones settling) while the readout slides out with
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

use crate::animation::{ease_toward, lerp, settle_t, MORPH_RATE};
use crate::content::{Label, Rect, RectInst, Scene, ShadowInst};
use crate::gear::PageKind;
use crate::i18n::{fill, tr};
use crate::options::{push_neumorph, PillId, EDGE_PAD, LINE_PX, NERD, PILL_MARGIN_Y};
use crate::stats::{
    pastel, stats_lit_wash, words_off, Face, Signal, CLOSE_RATE, ICON_PX, OPEN_AFTER, OPEN_RATE, READING_GAP,
    READING_PAD, SLOT_AIR, STRIP_PAD, VALUE_PX,
};
use crate::App;

/// Arrivals together come out this far apart (the window controls' stagger).
const STAGGER: Duration = Duration::from_millis(60);
/// A confirmation that could not play in this long is dropped (§7: never
/// replayed). One waiting for the hand to leave the bar is not.
const STALE: Duration = Duration::from_secs(5);
/// How long a live pill says a change or its end in place.
const SAID: Duration = Duration::from_millis(1600);
/// What the hand leaving a held moment gives it, at least.
const RESUME_MIN: Duration = Duration::from_secs(1);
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
const G_WARN: &str = "\u{f071}";
/// Bluetooth with nothing connected (`stats.rs`'s `ICON_BT`).
const G_BT: &str = "\u{f00af}";
/// The bell's alarm ground (`notif.rs` `push_notif_mute`): the colour's
/// strength over the wash, its fill alpha, its glow — and the battery's. A
/// little softer than the bell's 0.33: on a long pill that much read muddy.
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
}

impl Moment {
    const ALL: [Moment; 17] = [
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
            Moment::MemFull | Moment::NetLost | Moment::BatteryLow | Moment::Load | Moment::Hot => 2600,
        })
    }

    /// The live pill it settles into, if it is one that goes on.
    fn live(self) -> Option<Live> {
        match self {
            Moment::BatteryOut | Moment::BatteryLow | Moment::ChargerIn => Some(Live::Bat),
            Moment::MemFull => Some(Live::Ram),
            Moment::NetLost => Some(Live::Net),
            Moment::Load | Moment::Hot => Some(Live::Cpu),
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
            Moment::Volume | Moment::Brightness | Moment::Mic => PageKind::Gear,
        }
    }

    fn signal(self) -> Signal {
        match self {
            Moment::BatteryOut | Moment::AppClosed | Moment::MemFull | Moment::NetLost | Moment::Hot | Moment::DiskFull => {
                Signal::Red
            }
            Moment::BatteryLow | Moment::Load | Moment::BudsLow => Signal::Yellow,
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
}

impl Live {
    const ALL: [Live; 4] = [Live::Bat, Live::Cpu, Live::Ram, Live::Net];

    fn kind(self) -> PageKind {
        match self {
            Live::Bat => PageKind::Battery,
            Live::Cpu => PageKind::Cpu,
            Live::Ram => PageKind::Ram,
            Live::Net => PageKind::Net,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Live::Bat => "battery",
            Live::Cpu => "cpu",
            Live::Ram => "memory",
            Live::Net => "network",
        }
    }
}

/// What a moment or a live pill shows: the reading's symbol, its colour, and
/// its words (and, for a live pill, its figure).
#[derive(Debug, Clone, PartialEq)]
struct Look {
    glyph: &'static str,
    scale: f32,
    ink: f32,
    signal: Option<Signal>,
    beat: bool,
    rank: u8,
    /// A live pill's figure ("64%"); empty: its symbol alone, a round pill.
    short: String,
    words: String,
    /// A key's level (0..1), drawn in the pill under its words.
    level: Option<f32>,
}

impl Look {
    fn of(face: &Face, signal: Option<Signal>, rank: u8, short: String, words: String) -> Self {
        Self { glyph: face.glyph, scale: face.scale, ink: face.ink, signal, beat: false, rank, short, words, level: None }
    }

    /// A key's answer: its symbol (sized as the readout's), its words, its level.
    fn key(glyph: &'static str, rank: u8, words: String, level: Option<f32>) -> Self {
        Self { glyph, scale: 1.1, ink: 0.6, signal: None, beat: false, rank, short: String::new(), words, level }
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
    /// Its place in the row, 0 (none) → 1; its words, 0 → 1.
    p: f32,
    g: f32,
    opened_at: Option<Instant>,
    /// Time the hand held it (its clock stopped).
    paused: Duration,
    pin_at: Option<Instant>,
    leaving: Option<(Leave, Instant)>,
    settled: bool,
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
    /// Its place in the strip, 0 → 1, and whether it is wanted there.
    q: f32,
    on: bool,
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
    /// The live strip out from behind the gear, 0 → 1.
    l: f32,
    /// The hand took the gear back: the row is going.
    handed: bool,
    /// The hand on a moment's words: its clock stopped.
    pinned: bool,
    prev: Option<Facts>,
    down_since: Option<Instant>,
    net_lost: bool,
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

fn back(v: f32) -> f32 {
    ((v - 0.5) * 2.0).clamp(0.0, 1.0)
}

fn front(v: f32) -> f32 {
    (v * 2.0 - 1.0).clamp(0.0, 1.0)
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
            bat: m.battery_pct,
            cpu: m.cpu_usage_pct,
            ram: m.ram_usage_pct,
            disk: m.disk_usage_pct,
        })
    }

    /// A fresh snapshot from the Brain: what changed, said.
    pub(crate) fn moments_observe(&mut self) {
        // (A rig can be told to leave the machine's own readings out, so its
        // tests are not met by this computer's real heat or charge.)
        if crate::palette::rig() && std::env::var_os("WAVERUNNER_MOMENTS_FACTS").is_some_and(|v| v == "off") {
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
            if !f.charging && !f.on_ac {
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
        if crate::palette::rig() && std::env::var_os("WAVERUNNER_MOMENTS_FACTS").is_some_and(|v| v == "off") {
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
                    it.p,
                    it.g,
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
                    s.q,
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
        format!(
            "state row=[{}] live=[{}] pending=[{}] l={:.2} handed={} pinned={} called={} hidden={} readout={}/{} t={:.2} e={:.2} frame={} dnd={} ptr={} hover={:?}",
            row.join(" "),
            live.join(" "),
            pending.join(" "),
            m.l,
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
            Moment::Volume | Moment::Brightness | Moment::Mic => String::new(),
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
        let face = self.face_or(key.kind())?;
        let forced = self.forced(key);
        match key {
            Live::Bat => {
                let ctx = self.brain.as_ref();
                let charging = forced.map_or_else(|| ctx.is_some_and(|c| c.metrics.is_charging), |f| f > crate::battery::LOW_PCT);
                // On the wall and not charging (full, or a dead battery that
                // reads 0 %): nothing to say.
                let on_ac = forced.is_none() && ctx.is_some_and(|c| c.metrics.on_ac);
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
                    return Some(Look::of(&face, Some(Signal::Red), 6, format!("{t} °C"), fill(tr("CPU {temp} °C · slowed"), &[("temp", &t)])));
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
                Some(Look::of(&face, Some(Signal::Red), 3, format!("{pct}%"), fill(tr("Memory {pct}%"), &[("pct", &pct)])))
            }
            Live::Net => {
                if forced.is_none() && !self.moments.net_lost {
                    return None;
                }
                Some(Look::of(&face, Some(Signal::Red), 4, String::new(), self.lost_words()))
            }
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
                let plugged = self.forced(Live::Bat).is_none() && self.brain.as_ref().is_some_and(|c| c.metrics.on_ac);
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
        if ready.is_empty() {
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
                p: 0.0,
                g: 0.0,
                opened_at: None,
                paused: Duration::ZERO,
                pin_at: None,
                leaving: None,
                settled: false,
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
        if row.iter().all(|it| it.leaving.is_none() && it.p < 0.5) && row.len() > 1 {
            let base = row.iter().map(|it| it.enter_at).min().unwrap_or(now);
            row.sort_by_key(|it| it.id.rank());
            for (k, it) in row.iter_mut().enumerate() {
                it.enter_at = base + STAGGER * k as u32;
            }
        }
        self.moments_measure();
    }

    fn moment_leave(it: &mut Item, at: Instant) {
        if it.leaving.is_none() {
            it.leaving = Some((if it.id.live().is_some() { Leave::Settle } else { Leave::Fold }, at));
        }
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
        for (i, it) in self.moments.row.iter_mut().enumerate() {
            Self::moment_leave(it, now + STAGGER * (n - 1 - i) as u32);
        }
        if let Some(kind) = first {
            self.stats_hold_open(kind);
        }
        tracing::info!("moments: the gear under the hand, the readout out");
        self.schedule_moments_frame();
    }

    fn moment_settle(&mut self, id: Moment) {
        let Some(key) = id.live() else {
            return;
        };
        if self.moments.live.iter().any(|s| s.key == key && !s.ending) {
            return;
        }
        let Some(look) = self.moment_live_look(key) else {
            return;
        };
        tracing::info!("moments: {} settles beside the gear", key.name());
        self.moments.live.push(Slot::new(key, look, Instant::now(), false));
        self.moments_measure();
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
            Some(PillId::Live(i)) => self.moments_order().get(usize::from(i)).map(|&k| self.moments.live[k].key),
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
        let order = self.moments_order();
        if let Some(&k) = order.get(usize::from(i)) {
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
        for it in &mut self.moments.row {
            let target_p = if it.leaving.is_some_and(|(_, at)| now >= at) {
                if it.g < 0.03 { 0.0 } else { it.p }
            } else if now >= it.enter_at {
                1.0
            } else {
                0.0
            };
            let target_g = if it.leaving.is_some_and(|(_, at)| now >= at) || it.p < 0.6 { 0.0 } else { 1.0 };
            let (p, m1) = ease_toward(it.p, target_p, dt, MORPH_RATE, snap);
            let rate = if target_g > it.g { OPEN_RATE } else { CLOSE_RATE };
            let (g, m2) = ease_toward(it.g, target_g, dt, rate, snap);
            it.p = p;
            it.g = g;
            moving |= m1 || m2;
        }
        for s in &mut self.moments.live {
            let (q, m1) = ease_toward(s.q, f32::from(u8::from(s.on)), dt, MORPH_RATE, snap);
            let tg = f32::from(u8::from(s.open));
            let (g, m2) = ease_toward(s.g, tg, dt, if tg > s.g { OPEN_RATE } else { CLOSE_RATE }, snap);
            let ts = f32::from(u8::from(s.said_until.is_some()));
            let (sh, m3) = ease_toward(s.sh, ts, dt, if ts > s.sh { OPEN_RATE } else { CLOSE_RATE }, snap);
            s.q = q;
            s.g = g;
            s.sh = sh;
            moving |= m1 || m2 || m3;
        }
        // Something eased all the way out this frame: one more tick removes it
        // (the logic ran before the easing).
        moving |= self.moments.row.iter().any(|it| it.leaving.is_some_and(|(_, at)| now >= at) && it.p < 0.02 && it.g < 0.03)
            || self.moments.live.iter().any(|s| s.ending && !s.on && s.q < 0.02);
        let want_l = f32::from(u8::from(self.moments.live.iter().any(|s| s.on)));
        let (l, ml) = ease_toward(self.moments.l, want_l, dt, MORPH_RATE, snap);
        self.moments.l = l;
        moving |= ml;
        // The battery's beat keeps drawing while it stands.
        let beating = self.moments.row.iter().any(|it| it.look.beat && it.p > 0.01)
            || self.moments.live.iter().any(|s| s.look.beat && s.q > 0.01);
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
        let mut expired: Vec<usize> = Vec::new();
        let mut settle: Vec<Moment> = Vec::new();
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
            if now < it.enter_at {
                continue;
            }
            match it.leaving {
                None => {
                    if it.opened_at.is_none() && it.g > 0.95 {
                        it.opened_at = Some(now);
                    }
                    let blocked = absorbed && it.id.rank() != 1 && !it.id.keyed();
                    let held = it.opened_at.is_some_and(|o| now.duration_since(o).saturating_sub(it.paused) > it.id.hold());
                    if it.pin_at.is_none() && (gone_live || blocked) {
                        expired.push(i);
                        continue;
                    }
                    all_held &= held && it.pin_at.is_none();
                    any_live |= it.id.live().is_some();
                }
                Some((how, at)) => {
                    if now >= at && it.g < 0.03 && how == Leave::Settle && !it.settled {
                        it.settled = true;
                        settle.push(it.id);
                    }
                }
            }
        }
        // The whole row, its time over — settling moves the bar: never while
        // the hand is on it.
        let waiting = self.moments.row.iter().any(|it| it.leaving.is_none() && now < it.enter_at);
        if all_held && !waiting && !(any_live && on_bar) {
            for (i, it) in self.moments.row.iter().enumerate() {
                if it.leaving.is_none() && !expired.contains(&i) {
                    expired.push(i);
                }
            }
        }
        // Several leaving together go outermost first.
        expired.sort_unstable_by(|a, b| b.cmp(a));
        for (k, i) in expired.into_iter().enumerate() {
            Self::moment_leave(&mut self.moments.row[i], now + STAGGER * k as u32);
        }
        for id in settle {
            self.moment_settle(id);
        }
        self.moments.row.retain(|it| !(it.leaving.is_some() && it.p < 0.02 && it.g < 0.03 && it.leaving.is_some_and(|(_, at)| now >= at)));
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
        for &k in &order {
            let s = &mut self.moments.live[k];
            if s.said_until.is_some_and(|u| now >= u) && hovered != Some(s.key) {
                s.said_until = None;
            }
            let rank = order.iter().filter(|&&j| !self.moments.live[j].ending).position(|&j| j == k);
            let s = &mut self.moments.live[k];
            let want = if s.ending { s.said_until.is_some() || s.sh > 0.03 } else { rank.is_some_and(|r| r < LIVE_MAX) };
            // Coming, going, making room: all move the bar — not under the hand.
            if want != s.on && !on_bar {
                s.on = want;
            }
        }
        self.moments.live.retain(|s| !(s.ending && !s.on && s.q < 0.02));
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

    /// The live pills in their order on the strip: by rank, then by age.
    fn moments_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.moments.live.len()).collect();
        order.sort_by(|&a, &b| {
            let (sa, sb) = (&self.moments.live[a], &self.moments.live[b]);
            sa.look.rank.cmp(&sb.look.rank).then(sa.born.cmp(&sb.born))
        });
        order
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
            let p = it.p.clamp(0.0, 1.0);
            let g = it.g.clamp(0.0, 1.0);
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

    /// What the row covers PAST the gear's circle (what stands there leaves
    /// the bar; a live pill sliding out from behind the circle does not — it
    /// is drawn under it, its symbols in only once clear of it).
    pub(crate) fn moments_row_rect(&self) -> Rect {
        let ph = self.options_pill_h();
        let w = self.moments_row_geom().w - ph;
        Rect::new(EDGE_PAD + ph, PILL_MARGIN_Y, w.max(0.0), ph)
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

    /// The live strip: out from behind the gear as the readout comes, its
    /// pills side by side; `right` is where it ends SHUT (what stands after it
    /// is placed from that — words opening go over, not push).
    fn moments_live_geom(&self) -> LiveGeom {
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let l = self.moments.l.clamp(0.0, 1.0);
        let full_x = EDGE_PAD + ph + READING_GAP * s + self.power_room();
        let x = lerp(EDGE_PAD, full_x, l);
        let mut off = 0.0;
        let mut off_short = 0.0;
        let mut slots = Vec::new();
        for k in self.moments_order() {
            let sl = &self.moments.live[k];
            let q = sl.q.clamp(0.0, 1.0);
            let short = self.live_short_w(sl);
            let open = sl.g.max(sl.sh).clamp(0.0, 1.0);
            let w = lerp(short, self.live_long_w(sl), open) * q;
            let sx = x + STRIP_PAD * s + off * l;
            let area = self.live_area(&sl.look);
            let ink = ICON_PX * sl.look.scale * sl.look.ink * s;
            slots.push(SlotGeom { i: k, x: sx, w, c: sx + area / 2.0, ink });
            off += w;
            off_short += short * q;
        }
        let pad = 2.0 * STRIP_PAD * s;
        LiveGeom {
            x,
            w: lerp(ph, pad + off, l).max(ph),
            right: x + lerp(ph, pad + off_short, l),
            slots,
        }
    }

    /// How much of the bar right of the gear the live pills take now (what
    /// stands after them moves over by it).
    pub(crate) fn moments_live_room(&self) -> f32 {
        if self.moments.live.is_empty() {
            return 0.0;
        }
        let ph = self.options_pill_h();
        let g = self.moments_live_geom();
        (g.right - (EDGE_PAD + ph + self.power_room())).max(0.0) * self.moments.l.clamp(0.0, 1.0).min(1.0)
    }

    /// Where a live pill's open words reach past the strip's shut end: what
    /// stands there leaves the bar meanwhile (words open over, never push).
    pub(crate) fn moments_live_spill(&self) -> Option<Rect> {
        if self.moments.live.is_empty() || self.moments.l <= 0.001 {
            return None;
        }
        let g = self.moments_live_geom();
        let over = g.x + g.w - g.right;
        (over > 0.5).then(|| Rect::new(g.right, PILL_MARGIN_Y, over, self.options_pill_h()))
    }

    /// The live pills as the bar's pills: one per slot, for the hand and the
    /// draw (the first draws the strip).
    pub(crate) fn moments_live_rects(&self) -> Vec<(PillId, Rect)> {
        if self.moments.live.is_empty() || self.moments.l <= 0.001 {
            return Vec::new();
        }
        let g = self.moments_live_geom();
        let ph = self.options_pill_h();
        g.slots
            .iter()
            .enumerate()
            .map(|(pos, sg)| (PillId::Live(pos as u8), Rect::new(sg.x, PILL_MARGIN_Y, sg.w.max(1.0), ph)))
            .collect()
    }

    /// The live strip's whole rect (the first slot's pill draws it).
    fn moments_strip_rect(&self) -> Rect {
        let g = self.moments_live_geom();
        Rect::new(g.x, PILL_MARGIN_Y, g.w, self.options_pill_h())
    }

    pub(crate) fn live_reachable(&self, i: u8) -> bool {
        let order = self.moments_order();
        self.moments.l > 0.5 && order.get(usize::from(i)).is_some_and(|&k| self.moments.live[k].q > 0.5)
    }

    // --- drawing --------------------------------------------------------------------

    /// One slot's ground over the plain pill: a warning's alarm (the bell's),
    /// else the lighter wash only as far as `open` says — a live pill under a
    /// resting hand (a moment passes 0: the plain pill, not the hover's).
    fn push_moment_ground(&self, scene: &mut Scene, r: Rect, look: &Look, presence: f32, open: f32, now: Instant) {
        if r.w <= 0.5 {
            return;
        }
        let radius = r.h / 2.0;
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
                    scene.rects.push(RectInst { rect: r, radius, color: [wash[0], wash[1], wash[2], wash[3] * open], glass: 0.0, border: 0.0 });
                }
            }
        }
    }

    fn push_moment_symbol(&self, scene: &mut Scene, look: &Look, c: f32, y: f32, alpha: f32, clip: Rect) {
        if alpha <= 0.004 {
            return;
        }
        let s = self.options_scale();
        let ph = self.options_pill_h();
        let px = ICON_PX * look.scale * s;
        let bright = self.options_bar_is_bright();
        let ink = self.options_text_color();
        let tint = look.signal.map_or(ink, |sig| pastel(ink, sig.srgb(bright), bright));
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

    #[allow(clippy::too_many_arguments)]
    fn push_moment_words(&self, scene: &mut Scene, text: &str, x: f32, y: f32, w: f32, alpha: f32, clip: Rect) {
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

    /// The gear, grown into its row of moments: one ground, a slot per moment
    /// with its alarm or its light, the symbols and the words; the gear's own
    /// symbol fading back as the last one goes.
    pub(crate) fn push_moment_row(&self, scene: &mut Scene, gear: Rect, gear_glyph: &str) {
        let now = Instant::now();
        let geom = self.moments_row_geom();
        let r = Rect::new(gear.x, gear.y, geom.w, gear.h);
        let bright = self.options_bar_is_bright();
        let radius = r.h / 2.0;
        push_neumorph(scene, r, radius, bright, 1.0);
        let wash = self.options_rest_wash();
        scene.rects.push(RectInst { rect: r, radius, color: wash, glass: 0.0, border: 0.0 });
        let ph = self.options_pill_h();
        for (k, sg) in geom.slots.iter().enumerate() {
            let it = &self.moments.row[sg.i];
            let p = it.p.clamp(0.0, 1.0);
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
                let g = it.g.clamp(0.0, 1.0);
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
            self.push_moment_symbol(scene, &it.look, sg.c, r.y, back(it.p.clamp(0.0, 1.0)), r);
            let s = self.options_scale();
            self.push_moment_words(scene, &it.look.words, sg.c + words_off(sg.ink, s), r.y, it.words_w, it.g.clamp(0.0, 1.0), slot);
        }
        // The gear's own symbol: out on the front half of the first arrival,
        // back on the back half of the last one's going.
        let a = front(geom.face);
        if a > 0.004 {
            let s = self.options_scale();
            let ink = self.options_text_color();
            let (font_px, line_px) = (crate::options::FONT_PX * s, LINE_PX * s);
            scene.labels.push(Label {
                text: gear_glyph.to_owned(),
                pos: (gear.x + gear.w / 2.0, gear.y + (gear.h - line_px) / 2.0),
                max_w: gear.w + 4.0,
                font_px,
                line_px,
                centered: true,
                dim: false,
                cache: true,
                family: Some(NERD),
                color: Some([ink[0], ink[1], ink[2], ink[3] * a]),
                clip: Some(gear),
            });
        }
    }

    /// The live strip: its ground out from behind the gear, a slot per pill
    /// with its alarm or its light, the symbol, the figure, and its words over
    /// the figure as they open.
    pub(crate) fn push_live_strip(&self, scene: &mut Scene) {
        let now = Instant::now();
        let l = self.moments.l.clamp(0.0, 1.0);
        if l <= 0.001 {
            return;
        }
        let geom = self.moments_live_geom();
        let r = self.moments_strip_rect();
        let bright = self.options_bar_is_bright();
        let radius = r.h / 2.0;
        let ga = (l * 2.0).min(1.0);
        push_neumorph(scene, r, radius, bright, ga);
        let wash = self.options_rest_wash();
        scene.rects.push(RectInst { rect: r, radius, color: [wash[0], wash[1], wash[2], wash[3] * ga], glass: 0.0, border: 0.0 });
        let a = back(l);
        let s = self.options_scale();
        for sg in &geom.slots {
            let sl = &self.moments.live[sg.i];
            let slot = Rect::new(sg.x, r.y, sg.w, r.h);
            let open = sl.g.max(sl.sh).clamp(0.0, 1.0);
            // (Its colour by its strength squared, as a row's later pill: no
            // empty tinted pill before its symbol comes.)
            let q2 = sl.q.clamp(0.0, 1.0).powi(2);
            self.push_moment_ground(scene, slot, &sl.look, q2 * ga, sl.g.clamp(0.0, 1.0), now);
            let q = back(sl.q.clamp(0.0, 1.0)) * a;
            self.push_moment_symbol(scene, &sl.look, sg.c, r.y, q, r);
            let wx = sg.c + words_off(sg.ink, s);
            // The figure leaves on the front half of the opening, the words
            // come in on the back half (never both over each other).
            self.push_moment_words(scene, &sl.look.short, wx, r.y, sl.short_w, q * (1.0 - open * 2.0).clamp(0.0, 1.0), slot);
            self.push_moment_words(scene, &sl.look.words, wx, r.y, sl.long_w, q * back(open), slot);
        }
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
            q: f32::from(u8::from(there)),
            on: there,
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
    x: f32,
    w: f32,
    right: f32,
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

//! REACHING — Bluetooth while its page is shut (the study "Bluetooth in
//! Standard", 2026-11-28: "the computer does the reaching"; decisions 4, 7
//! and 8, and the battery).
//!
//! One worker, always on, TOLD BY THE BUS — BlueZ's and logind's signals,
//! no polling (the dock at rest):
//!
//! - REACH. It remembers which headphones and speakers were connected when
//!   you left and reconnects only those: at login (once a session), on
//!   waking, and when the radio comes back on. A device leaves the list when
//!   IT leaves (BlueZ's reason "remote": back in its case, switched off) or
//!   when you disconnect it here ("local", the radio still on); it stays
//!   when the computer left (a sleep — "suspend" —, a shutdown, the radio
//!   off) or the signal did ("timeout": BlueZ itself tries again for a
//!   while). Never a phone or a computer (they connect when they ask), never
//!   a device whose "Connect automatically" is off. This replaced Golem's
//!   login line and hibernate service that dialled EVERY trusted device.
//! - THE SECOND LINK. A headset (music AND calls: A2DP + HFP) that connects
//!   by itself — AirPods out of their case — brings up one link and waits
//!   for the computer to ask for the other; BlueZ asks 2 s later, PipeWire's
//!   own timer is 2 s too, and PipeWire shows the headset only once BOTH are
//!   up (bluez5-dbus.c, `spa_bt_device_check_profiles`): the sound took 4 to
//!   5 s to move (Max, 2026-11-28: "it seems to work but slow"). Here both
//!   are asked for `COMPLETE_AFTER` the connect (`complete`).
//! - BANNERS. A quiet notice (transient, no sound) when headphones or a
//!   speaker connect — the moment the sound moves to them (looked for every
//!   `BANNER_LOOK`; the sound itself moved by Golem's sound/follow.lua), the
//!   battery, one click back to the output before — and when they leave:
//!   where the music plays on (Golem never pauses it: Max, 2026-11-28).
//! - BATTERY. One notice when a device's battery reaches 10 %, once a
//!   charge (told again only after it was back over 30 %).
//! - NAMES. " - Find My" off a device's name (AirPods add it), as its alias.
//! - VISIBILITY. At start the computer stops being visible: BlueZ had kept
//!   the old switch's "visible, forever"; the Bluetooth page makes it
//!   visible while it is open (bt.rs, `Present`).
//!
//! Kept in `$XDG_STATE_HOME/waverunner/bt-reach.json`. Under `GOLEM_RIG` it
//! does nothing (it would reach the machine's own radio) unless
//! `GOLEM_RIG_BT_REACH` is set.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::{debug, info, warn};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream, Proxy};

use crate::i18n::{fill, tr};

const DEST: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const PROPS: &str = "org.freedesktop.DBus.Properties";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
const LOGIND: &str = "org.freedesktop.login1";
const UUID_AUDIO_SINK: &str = "0000110b";
const UUID_HEADSET: &str = "00001108";
const UUID_HANDSFREE: &str = "0000111e";
/// LE Audio's published audio capabilities: an LE Audio headset or speaker.
const UUID_LE_AUDIO: &str = "00001850";
/// The links a headset's second one is asked for by (BlueZ's ConnectProfile).
const LINK_MUSIC: &str = "0000110b-0000-1000-8000-00805f9b34fb";
const LINK_HFP: &str = "0000111e-0000-1000-8000-00805f9b34fb";
const LINK_HSP: &str = "00001108-0000-1000-8000-00805f9b34fb";
/// The headset starts its first link itself within this; asking sooner
/// would cross it.
const COMPLETE_AFTER: Duration = Duration::from_millis(400);
/// BlueZ answers "in progress" while it reads the device or connects one
/// link: asked again this often, this many times.
const COMPLETE_GAP: Duration = Duration::from_millis(400);
const COMPLETE_TRIES: u32 = 6;
const RECONNECT: Duration = Duration::from_secs(5);
/// A disconnect is judged once its reason has had time to come (the radio
/// turned off says so after its devices' disconnects).
const DECIDE: Duration = Duration::from_millis(1500);
/// The connect banner looks for the device's output this often, and comes
/// the moment the sound is on it (follow.lua moves it as the output
/// appears)…
const BANNER_LOOK: Duration = Duration::from_millis(300);
/// …or once the output has stood this long without the sound (a call held
/// a speaker back): "Connected · Play here"…
const BANNER_UNCHOSEN: Duration = Duration::from_millis(1200);
/// …or, with no output at all by then, "Connected".
const BANNER_GIVE_UP: Duration = Duration::from_secs(12);
/// The leave banner, once WirePlumber has moved the sound (it does at once).
const LEFT_AFTER: Duration = Duration::from_millis(400);
const BANNER_MS: i32 = 6000;
const ACTION_WAIT: Duration = Duration::from_secs(30);
/// After a wake BlueZ reconnects what it connected itself, 2 s in; ours
/// comes after it.
const WAKE_AFTER: Duration = Duration::from_secs(4);
const LOGIN_AFTER: Duration = Duration::from_secs(3);
const TRIES: u32 = 3;
const TRY_GAP: Duration = Duration::from_secs(4);
const LOW: u8 = 10;
const CHARGED: u8 = 30;
const FIND_MY: &str = " - Find My";

type Props = HashMap<String, OwnedValue>;
type Managed = HashMap<OwnedObjectPath, HashMap<String, Props>>;

/// One device as the worker knows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Dev {
    pub(crate) path: String,
    pub(crate) address: String,
    pub(crate) name: String,
    pub(crate) icon: String,
    class: u32,
    pub(crate) paired: bool,
    pub(crate) connected: bool,
    pub(crate) battery: Option<u8>,
    /// It plays or takes sound (a headset, headphones, a speaker).
    pub(crate) audio: bool,
    /// Its calls' link (HFP, else HSP) when it ALSO plays music: a headset,
    /// whose two links come up one after the other.
    calls: Option<&'static str>,
}

impl Dev {
    /// A device Standard may dial by itself: sound, and not a phone or a
    /// computer.
    pub(crate) fn reachable(&self) -> bool {
        self.audio && !phone_or_computer(&self.icon, self.class)
    }
}

/// BlueZ's icon, or the class's major part (1 computer, 2 phone).
pub(crate) fn phone_or_computer(icon: &str, class: u32) -> bool {
    let major = (class >> 8) & 0x1f;
    icon.starts_with("phone") || icon.starts_with("computer") || major == 1 || major == 2
}

/// What the UI reads: the devices, and those not to reach.
#[derive(Debug, Clone, Default)]
pub(crate) struct Shared {
    pub(crate) devices: Vec<Dev>,
    pub(crate) never: BTreeSet<String>,
}

#[derive(Debug)]
pub(crate) enum ReachCommand {
    /// "Connect automatically" for a device (its address).
    Auto(String, bool),
    /// Connect a paired device now (its path): the output page's one click.
    Connect(String),
}

pub(crate) struct ReachHandle {
    tx: mpsc::UnboundedSender<ReachCommand>,
    pub(crate) shared: Arc<Mutex<Shared>>,
}

impl ReachHandle {
    pub(crate) fn send(&self, cmd: ReachCommand) {
        if let Err(e) = self.tx.send(cmd) {
            warn!("bt reach: worker gone: {e}");
        }
    }

    /// Whether Standard reconnects this device by itself.
    pub(crate) fn auto(&self, address: &str) -> bool {
        self.shared.lock().map_or(true, |s| !s.never.contains(address))
    }
}

/// What is kept between runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct ReachFile {
    /// Connected when the computer last left them (or now).
    #[serde(default)]
    reach: BTreeSet<String>,
    /// "Connect automatically" off.
    #[serde(default)]
    never: BTreeSet<String>,
    /// Told "battery low" this charge.
    #[serde(default)]
    low: BTreeSet<String>,
}

fn state_file() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let state = std::env::var_os("XDG_STATE_HOME").map_or_else(|| home.join(".local/state"), PathBuf::from);
    state.join("waverunner").join("bt-reach.json")
}

/// Made the first time this session reached: a dock started again in the
/// same session does not dial again (the runtime dir goes with the session).
fn session_marker() -> PathBuf {
    let run = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    run.join("waverunner").join("bt-reached")
}

impl ReachFile {
    fn load() -> Self {
        std::fs::read(state_file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let file = state_file();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = file.with_extension("tmp");
        let written = serde_json::to_vec_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|b| std::fs::write(&tmp, b))
            .and_then(|()| std::fs::rename(&tmp, &file));
        if let Err(e) = written {
            warn!("bt reach: not kept: {e}");
        }
    }
}

/// How a disconnect is taken, from BlueZ's reason and what the computer was
/// doing: (forget it — it is not to be reached again, banner).
pub(crate) fn judge(reason: &str, computer_left: bool) -> (bool, bool) {
    let reason = reason.rsplit('.').next().unwrap_or(reason);
    if computer_left || reason == "Suspend" {
        return (false, false);
    }
    match reason {
        // The device left: its case, its switch.
        "Remote" => (true, true),
        // Disconnected here, by hand: no word about what the owner just did.
        "Local" => (true, false),
        // Out of range, or no reason told: kept, said.
        _ => (false, true),
    }
}

pub(crate) fn spawn(changed: calloop::channel::Sender<()>) -> Option<ReachHandle> {
    if std::env::var_os("GOLEM_RIG").is_some() && std::env::var_os("GOLEM_RIG_BT_REACH").is_none() {
        return None;
    }
    let (tx, rx) = mpsc::unbounded_channel();
    let shared: Arc<Mutex<Shared>> = Arc::default();
    let for_worker = shared.clone();
    let spawned = std::thread::Builder::new().name("bt-reach".into()).spawn(move || run(rx, &for_worker, &changed));
    if let Err(e) = spawned {
        warn!("bt reach: cannot spawn: {e}");
        return None;
    }
    Some(ReachHandle { tx, shared })
}

fn run(mut commands: mpsc::UnboundedReceiver<ReachCommand>, shared: &Arc<Mutex<Shared>>, changed: &calloop::channel::Sender<()>) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        warn!("bt reach: no runtime");
        return;
    };
    rt.block_on(async {
        let mut first = true;
        loop {
            if let Err(e) = session(&mut commands, shared, changed, first).await {
                debug!("bt reach: session ended ({e}); again soon");
            }
            first = false;
            if commands.is_closed() {
                return;
            }
            tokio::time::sleep(RECONNECT).await;
        }
    });
}

struct Worker {
    conn: Connection,
    devs: HashMap<String, Dev>,
    adapter: Option<String>,
    powered: bool,
    file: ReachFile,
    /// Between "the computer is going to sleep / shutting down" and waking.
    leaving: bool,
    /// The last reason BlueZ gave for each device's disconnect.
    reasons: HashMap<String, String>,
    /// Disconnects to judge: (when, path, whether the computer was leaving
    /// as it happened — a disconnect made on the way to sleep may only be
    /// judged after the wake).
    drops: Vec<(Instant, String, bool)>,
    /// Connect banners waiting for the sound to move.
    banners: Vec<Waiting>,
    /// Leave banners to show: (when, path, whether the computer was leaving
    /// as it happened).
    lefts: Vec<(Instant, String, bool)>,
    shared: Arc<Mutex<Shared>>,
    changed: calloop::channel::Sender<()>,
    reaching: Arc<AtomicBool>,
    session_bus: Option<Connection>,
}

/// A connect banner looking for the sound on its device.
struct Waiting {
    /// The next look.
    at: Instant,
    path: String,
    /// The output before (the banner's "Back to …").
    before: Option<Sink>,
    /// When the device connected.
    since: Instant,
    /// When its output was first seen.
    seen: Option<Instant>,
}

/// Whether a banner waiting since `since`, whose output has been seen since
/// `seen` (if at all), speaks at `now`: the sound is on it, or its output
/// stood unchosen `BANNER_UNCHOSEN`, or nothing came in `BANNER_GIVE_UP`.
fn banner_due(plays_here: bool, since: Instant, seen: Option<Instant>, now: Instant) -> bool {
    plays_here || seen.is_some_and(|s| now - s >= BANNER_UNCHOSEN) || now - since >= BANNER_GIVE_UP
}

async fn session(
    commands: &mut mpsc::UnboundedReceiver<ReachCommand>,
    shared: &Arc<Mutex<Shared>>,
    changed: &calloop::channel::Sender<()>,
    first: bool,
) -> zbus::Result<()> {
    let conn = Connection::system().await?;
    // (Listening before the first look, so nothing between is missed.)
    let bluez_rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(DEST)?.build();
    let mut bluez = MessageStream::for_match_rule(bluez_rule, &conn, Some(256)).await?;
    let logind_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(LOGIND)?
        .interface("org.freedesktop.login1.Manager")?
        .build();
    let mut logind = MessageStream::for_match_rule(logind_rule, &conn, Some(16)).await?;
    let mut w = Worker {
        conn: conn.clone(),
        devs: HashMap::new(),
        adapter: None,
        powered: false,
        file: ReachFile::load(),
        leaving: false,
        reasons: HashMap::new(),
        drops: Vec::new(),
        banners: Vec::new(),
        lefts: Vec::new(),
        shared: shared.clone(),
        changed: changed.clone(),
        reaching: Arc::default(),
        session_bus: None,
    };
    w.look().await?;
    if first {
        w.at_start().await;
    }
    loop {
        let next = w.next_deadline();
        tokio::select! {
            m = bluez.next() => match m {
                Some(Ok(msg)) => w.on_bluez(&msg).await,
                Some(Err(e)) => debug!("bt reach: {e}"),
                None => return Ok(()),
            },
            m = logind.next() => match m {
                Some(Ok(msg)) => w.on_logind(&msg),
                Some(Err(e)) => debug!("bt reach: {e}"),
                None => return Ok(()),
            },
            c = commands.recv() => match c {
                Some(cmd) => w.on_command(cmd).await,
                None => return Ok(()),
            },
            () = tokio::time::sleep_until(next) => w.on_timers().await,
        }
    }
}

impl Worker {
    /// BlueZ's whole tree, once (and again after BlueZ comes back).
    async fn look(&mut self) -> zbus::Result<()> {
        let objects: Managed = Proxy::new(&self.conn, DEST, "/", OBJECTS).await?.call("GetManagedObjects", &()).await?;
        self.devs.clear();
        self.adapter = None;
        for (path, ifaces) in &objects {
            self.added(path.as_str(), ifaces);
        }
        self.publish();
        Ok(())
    }

    /// At the dock's start: not visible any more, names tidied, and the
    /// first reach of the session.
    async fn at_start(&mut self) {
        if let Some(a) = self.adapter.clone() {
            if let Ok(p) = Proxy::new(&self.conn, DEST, a, ADAPTER).await {
                if p.get_property::<bool>("Discoverable").await.unwrap_or(false) {
                    info!("bt reach: the computer was left visible; not any more");
                    let _ = p.set_property("Discoverable", false).await;
                }
            }
        }
        let paths: Vec<String> = self.devs.values().filter(|d| d.paired).map(|d| d.path.clone()).collect();
        for path in paths {
            self.tidy_name(&path).await;
        }
        let marker = session_marker();
        if !marker.exists() {
            if let Some(dir) = marker.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&marker, b"");
            self.reach("login", LOGIN_AFTER);
        }
    }

    fn added(&mut self, path: &str, ifaces: &HashMap<String, Props>) {
        if let Some(a) = ifaces.get(ADAPTER) {
            if self.adapter.as_deref().is_none_or(|p| path < p) {
                self.adapter = Some(path.to_owned());
                self.powered = as_bool(a, "Powered");
            }
        }
        if let Some(d) = ifaces.get(DEVICE) {
            let dev = self.devs.entry(path.to_owned()).or_insert_with(|| Dev { path: path.to_owned(), ..Dev::default() });
            apply_device(dev, d);
        }
        if let Some(b) = ifaces.get(BATTERY) {
            if let Some(dev) = self.devs.get_mut(path) {
                dev.battery = b.get("Percentage").and_then(|v| v.downcast_ref::<u8>().ok());
            }
        }
    }

    fn publish(&self) {
        let mut devices: Vec<Dev> = self.devs.values().cloned().collect();
        devices.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.address.cmp(&b.address)));
        if let Ok(mut s) = self.shared.lock() {
            s.devices = devices;
            s.never = self.file.never.clone();
        }
        let _ = self.changed.send(());
    }

    fn next_deadline(&self) -> Instant {
        let far = Instant::now() + Duration::from_secs(3600);
        self.drops
            .iter()
            .map(|(t, _, _)| *t)
            .chain(self.banners.iter().map(|b| b.at))
            .chain(self.lefts.iter().map(|(t, _, _)| *t))
            .min()
            .unwrap_or(far)
    }

    async fn on_bluez(&mut self, msg: &zbus::Message) {
        let h = msg.header();
        let member = h.member().map(|m| m.as_str().to_owned()).unwrap_or_default();
        let iface = h.interface().map(|i| i.as_str().to_owned()).unwrap_or_default();
        let path = h.path().map(|p| p.as_str().to_owned()).unwrap_or_default();
        match (iface.as_str(), member.as_str()) {
            (PROPS, "PropertiesChanged") => {
                let Ok((which, changed, _)) = msg.body().deserialize::<(String, Props, Vec<String>)>() else {
                    return;
                };
                match which.as_str() {
                    DEVICE => self.device_changed(&path, &changed).await,
                    BATTERY => self.battery_changed(&path, &changed).await,
                    ADAPTER => self.adapter_changed(&path, &changed),
                    _ => {}
                }
            }
            (OBJECTS, "InterfacesAdded") => {
                if let Ok((p, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, HashMap<String, Props>)>() {
                    self.added(p.as_str(), &ifaces);
                    self.publish();
                }
            }
            (OBJECTS, "InterfacesRemoved") => {
                if let Ok((p, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, Vec<String>)>() {
                    if ifaces.iter().any(|i| i == DEVICE) {
                        self.devs.remove(p.as_str());
                        self.publish();
                    } else if ifaces.iter().any(|i| i == BATTERY) {
                        if let Some(d) = self.devs.get_mut(p.as_str()) {
                            d.battery = None;
                        }
                        self.publish();
                    }
                }
            }
            (DEVICE, "Disconnected") => {
                if let Ok((reason, _)) = msg.body().deserialize::<(String, String)>() {
                    debug!("bt reach: {path} disconnected: {reason}");
                    self.reasons.insert(path, reason);
                }
            }
            _ => {}
        }
    }

    async fn device_changed(&mut self, path: &str, changed: &Props) {
        let Some(dev) = self.devs.get_mut(path) else {
            return;
        };
        let was = dev.clone();
        apply_device(dev, changed);
        let now = dev.clone();
        // (A search sends a signal-strength change many times a second:
        // nothing the lists show.)
        if now == was {
            return;
        }
        self.publish();
        if now.paired && !was.paired {
            self.tidy_name(path).await;
        }
        if now.connected && !was.connected {
            self.on_connect(&now).await;
        } else if !now.connected && was.connected {
            let leaving = self.leaving || !self.powered;
            self.drops.push((Instant::now() + DECIDE, path.to_owned(), leaving));
            if now.audio {
                self.lefts.push((Instant::now() + LEFT_AFTER, path.to_owned(), leaving));
            }
        }
    }

    async fn on_connect(&mut self, d: &Dev) {
        self.complete(d);
        self.drops.retain(|(_, p, _)| p != &d.path);
        self.lefts.retain(|(_, p, _)| p != &d.path);
        self.reasons.remove(&d.path);
        if d.reachable() && self.file.reach.insert(d.address.clone()) {
            self.file.save();
        }
        if d.audio && !self.leaving {
            let since = Instant::now();
            // Where the sound was before this device took it.
            let before = sound_now().await.and_then(|s| s.default_sink());
            self.banners.push(Waiting { at: Instant::now() + BANNER_LOOK, path: d.path.clone(), before, since, seen: None });
        }
    }

    /// A headset's two links asked for now rather than 2 s after the first
    /// (the module's THE SECOND LINK): music first, then calls. A link that
    /// is up or on its way answers at once; "in progress" (BlueZ reading the
    /// device, or connecting the other link) is asked again.
    fn complete(&self, d: &Dev) {
        let Some(calls) = d.calls else {
            return;
        };
        let conn = self.conn.clone();
        let (path, name) = (d.path.clone(), d.name.clone());
        tokio::spawn(async move {
            tokio::time::sleep(COMPLETE_AFTER).await;
            for link in [LINK_MUSIC, calls] {
                for _ in 0..COMPLETE_TRIES {
                    if !connected(&conn, &path).await {
                        return;
                    }
                    let asked: zbus::Result<()> = match Proxy::new(&conn, DEST, path.clone(), DEVICE).await {
                        Ok(p) => p.call("ConnectProfile", &(link,)).await,
                        Err(e) => Err(e),
                    };
                    match asked {
                        Err(zbus::Error::MethodError(e, _, _)) if e.as_str() == "org.bluez.Error.InProgress" => {
                            tokio::time::sleep(COMPLETE_GAP).await;
                        }
                        other => {
                            debug!("bt reach: {name}: link {} asked: {other:?}", &link[4..8]);
                            break;
                        }
                    }
                }
            }
        });
    }

    async fn battery_changed(&mut self, path: &str, changed: &Props) {
        let Some(pct) = changed.get("Percentage").and_then(|v| v.downcast_ref::<u8>().ok()) else {
            return;
        };
        let Some(dev) = self.devs.get_mut(path) else {
            return;
        };
        dev.battery = Some(pct);
        let d = dev.clone();
        self.publish();
        if pct <= LOW && d.connected && self.file.low.insert(d.address.clone()) {
            self.file.save();
            let name = crate::sound_names::tidy(&d.name);
            self.notify(
                &fill(tr("{name}: battery low"), &[("name", &name)]),
                &fill(tr("{pct} % left"), &[("pct", &pct)]),
                "battery-caution",
                None,
            )
            .await;
        } else if pct >= CHARGED && self.file.low.remove(&d.address) {
            self.file.save();
        }
    }

    fn adapter_changed(&mut self, path: &str, changed: &Props) {
        if self.adapter.as_deref() != Some(path) {
            return;
        }
        if let Some(on) = changed.get("Powered").and_then(|v| v.downcast_ref::<bool>().ok()) {
            let was = self.powered;
            self.powered = on;
            if on && !was {
                self.reach("radio on", Duration::from_secs(1));
            }
        }
    }

    fn on_logind(&mut self, msg: &zbus::Message) {
        let h = msg.header();
        let member = h.member().map(|m| m.as_str().to_owned()).unwrap_or_default();
        let Ok(start) = msg.body().deserialize::<bool>() else {
            return;
        };
        match (member.as_str(), start) {
            ("PrepareForSleep" | "PrepareForShutdown", true) => {
                debug!("bt reach: the computer is leaving ({member})");
                self.leaving = true;
            }
            ("PrepareForSleep", false) => {
                self.leaving = false;
                self.reach("wake", WAKE_AFTER);
            }
            _ => {}
        }
    }

    async fn on_command(&mut self, cmd: ReachCommand) {
        match cmd {
            ReachCommand::Auto(address, on) => {
                let changed = if on { self.file.never.remove(&address) } else { self.file.never.insert(address) };
                if changed {
                    self.file.save();
                    self.publish();
                }
            }
            ReachCommand::Connect(path) => {
                let conn = self.conn.clone();
                tokio::spawn(async move {
                    if let Err(e) = device_call(&conn, &path, "Connect").await {
                        warn!("bt reach: connect {path}: {e}");
                    }
                });
            }
        }
    }

    async fn on_timers(&mut self) {
        let now = Instant::now();
        let (due, rest): (Vec<_>, Vec<_>) = self.drops.drain(..).partition(|(t, _, _)| *t <= now);
        self.drops = rest;
        for (_, path, was_leaving) in due {
            self.judge_drop(&path, was_leaving).await;
        }
        let (due, rest): (Vec<_>, Vec<_>) = self.banners.drain(..).partition(|b| b.at <= now);
        self.banners = rest;
        for waiting in due {
            if let Some(again) = self.banner_connected(waiting).await {
                self.banners.push(again);
            }
        }
        let (due, rest): (Vec<_>, Vec<_>) = self.lefts.drain(..).partition(|(t, _, _)| *t <= now);
        self.lefts = rest;
        for (_, path, was_leaving) in due {
            self.banner_left(&path, was_leaving).await;
        }
    }

    /// "<name> disconnected — Sound back on <output>", when the device left
    /// by itself (its case, its switch, out of range); nothing when it was
    /// disconnected here, the radio went off or the computer is going to
    /// sleep (the reason came with BlueZ's Disconnected, before this).
    async fn banner_left(&mut self, path: &str, was_leaving: bool) {
        let Some(d) = self.devs.get(path).cloned() else {
            return;
        };
        if d.connected {
            return;
        }
        let reason = self.reasons.get(path).cloned().unwrap_or_default();
        if !judge(&reason, was_leaving || self.leaving || !self.powered).1 {
            return;
        }
        let title = fill(tr("{name} disconnected"), &[("name", &crate::sound_names::tidy(&d.name))]);
        let body = sound_now()
            .await
            .and_then(|s| s.default_sink())
            .map(|s| fill(tr("Sound back on {output}"), &[("output", &s.label)]))
            .unwrap_or_default();
        self.notify(&title, &body, "bluetooth", None).await;
    }

    async fn judge_drop(&mut self, path: &str, was_leaving: bool) {
        let reason = self.reasons.remove(path).unwrap_or_default();
        let Some(d) = self.devs.get(path).cloned() else {
            return;
        };
        if d.connected {
            return;
        }
        let computer_left = was_leaving || self.leaving || !self.powered;
        // (Whether it is SAID was `banner_left`'s, as soon as the sound moved.)
        let (forget, _) = judge(&reason, computer_left);
        info!("bt reach: {} left ({}){}", d.name, if reason.is_empty() { "no reason" } else { &reason }, if forget { ", not to be reached" } else { "" });
        if forget && self.file.reach.remove(&d.address) {
            self.file.save();
        }
        self.banners.retain(|b| b.path != path);
    }

    /// One look for the sound on a device that connected: the banner when it
    /// is due (`banner_due`), else the `Waiting` back for the next look.
    async fn banner_connected(&mut self, mut waiting: Waiting) -> Option<Waiting> {
        let d = self.devs.get(&waiting.path).cloned()?;
        if !d.connected {
            return None;
        }
        let now = sound_now().await;
        let prefix = format!("bluez_output.{}", d.address.replace(':', "_"));
        let mine = now.as_ref().and_then(|s| s.sinks.iter().find(|k| k.name.starts_with(&prefix)).cloned());
        let current = now.as_ref().and_then(SoundNow::default_sink);
        let plays_here = mine.as_ref().is_some_and(|m| current.as_ref().is_some_and(|c| c.name == m.name));
        let t = Instant::now();
        if mine.is_some() && waiting.seen.is_none() {
            waiting.seen = Some(t);
        }
        if !banner_due(plays_here, waiting.since, waiting.seen, t) {
            waiting.at = t + BANNER_LOOK;
            return Some(waiting);
        }
        let before = waiting.before;
        let battery = d.battery.map(|b| fill(tr(" · battery {pct} %"), &[("pct", &b)])).unwrap_or_default();
        let (body, action) = match (&mine, plays_here) {
            (Some(m), true) => (
                tr("Sound plays here").to_owned(),
                before
                    .filter(|b| b.name != m.name)
                    .map(|b| (fill(tr("Back to {output}"), &[("output", &b.label)]), b.name)),
            ),
            (Some(m), false) => (tr("Connected").to_owned(), Some((tr("Play here").to_owned(), m.name.clone()))),
            (None, _) => (tr("Connected").to_owned(), None),
        };
        let icon = if crate::sound_names::glyph("bluetooth", &d.name) == crate::quick::G_HEADPHONES {
            "audio-headphones"
        } else {
            "audio-speakers"
        };
        self.notify(&crate::sound_names::tidy(&d.name), &format!("{body}{battery}"), icon, action).await;
        None
    }

    /// " - Find My" off a paired device's name.
    async fn tidy_name(&mut self, path: &str) {
        let Some(d) = self.devs.get(path) else {
            return;
        };
        let Some(clean) = d.name.strip_suffix(FIND_MY).map(str::to_owned) else {
            return;
        };
        if let Ok(p) = Proxy::new(&self.conn, DEST, path.to_owned(), DEVICE).await {
            if p.set_property("Alias", clean.as_str()).await.is_ok() {
                info!("bt reach: \"{}\" is \"{clean}\" now", d.name);
            }
        }
    }

    /// Reconnect what is on the list, `after` from now, once the radio is on.
    fn reach(&self, why: &'static str, after: Duration) {
        if self.reaching.swap(true, Ordering::SeqCst) {
            return;
        }
        let targets: Vec<(String, String)> = self
            .devs
            .values()
            .filter(|d| d.paired && d.reachable() && self.file.reach.contains(&d.address) && !self.file.never.contains(&d.address))
            .map(|d| (d.path.clone(), d.name.clone()))
            .collect();
        let conn = self.conn.clone();
        let adapter = self.adapter.clone();
        let flag = self.reaching.clone();
        tokio::spawn(async move {
            if !targets.is_empty() {
                tokio::time::sleep(after).await;
                if powered_within(&conn, adapter.as_deref(), 20).await {
                    for (path, name) in &targets {
                        for _ in 0..TRIES {
                            if connected(&conn, path).await {
                                break;
                            }
                            match device_call(&conn, path, "Connect").await {
                                Ok(()) => {
                                    info!("bt reach ({why}): {name} connected");
                                    break;
                                }
                                Err(e) => debug!("bt reach ({why}): {name}: {e}"),
                            }
                            tokio::time::sleep(TRY_GAP).await;
                        }
                    }
                }
            }
            flag.store(false, Ordering::SeqCst);
        });
    }

    async fn session_bus(&mut self) -> Option<Connection> {
        if self.session_bus.is_none() {
            self.session_bus = Connection::session().await.ok();
        }
        self.session_bus.clone()
    }

    /// A quiet notice; `action` = (its button's words, the output a click
    /// makes the default).
    async fn notify(&mut self, title: &str, body: &str, icon: &str, action: Option<(String, String)>) {
        let Some(conn) = self.session_bus().await else {
            return;
        };
        let (title, body, icon) = (title.to_owned(), body.to_owned(), icon.to_owned());
        info!("bt reach: told \"{title}\" — {body}");
        tokio::spawn(async move {
            let Ok(proxy) =
                Proxy::new(&conn, "org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications").await
            else {
                return;
            };
            // (Listening before the notice goes, so no click is missed.)
            let mut invoked = proxy.receive_signal("ActionInvoked").await.ok();
            let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
            hints.insert("transient", Value::Bool(true));
            hints.insert("suppress-sound", Value::Bool(true));
            let actions: Vec<&str> = match &action {
                Some((words, _)) => vec!["switch", words.as_str()],
                None => Vec::new(),
            };
            let sent: zbus::Result<u32> =
                proxy.call("Notify", &(tr("Bluetooth"), 0u32, icon.as_str(), title.as_str(), body.as_str(), actions, hints, BANNER_MS)).await;
            let (Ok(id), Some((_, sink)), Some(stream)) = (sent, action, invoked.as_mut()) else {
                return;
            };
            let clicked = async {
                while let Some(m) = stream.next().await {
                    if let Ok((n, key)) = m.body().deserialize::<(u32, String)>() {
                        if n == id {
                            return key == "switch";
                        }
                    }
                }
                false
            };
            if tokio::time::timeout(ACTION_WAIT, clicked).await.unwrap_or(false) {
                set_default_sink(&sink).await;
            }
        });
    }
}

fn apply_device(dev: &mut Dev, p: &Props) {
    if let Some(a) = p.get("Address").and_then(as_str) {
        dev.address = a;
    }
    if let Some(a) = p.get("Alias").and_then(as_str) {
        dev.name = a;
    }
    if let Some(i) = p.get("Icon").and_then(as_str) {
        dev.icon = i;
    }
    if let Some(c) = p.get("Class").and_then(|v| v.downcast_ref::<u32>().ok()) {
        dev.class = c;
    }
    if let Some(b) = p.get("Paired").and_then(|v| v.downcast_ref::<bool>().ok()) {
        dev.paired = b;
    }
    if let Some(b) = p.get("Connected").and_then(|v| v.downcast_ref::<bool>().ok()) {
        dev.connected = b;
    }
    if let Some(uuids) = p.get("UUIDs").and_then(|v| v.try_clone().ok()).and_then(|v| Vec::<String>::try_from(v).ok()) {
        let has = |p: &str| uuids.iter().any(|u| u.starts_with(p));
        dev.audio = has(UUID_AUDIO_SINK) || has(UUID_HEADSET) || has(UUID_HANDSFREE) || has(UUID_LE_AUDIO);
        dev.calls = match (has(UUID_AUDIO_SINK), has(UUID_HANDSFREE), has(UUID_HEADSET)) {
            (true, true, _) => Some(LINK_HFP),
            (true, false, true) => Some(LINK_HSP),
            _ => None,
        };
    }
    if dev.name.is_empty() {
        dev.name = dev.address.clone();
    }
}

fn as_str(v: &OwnedValue) -> Option<String> {
    v.downcast_ref::<zbus::zvariant::Str>().ok().map(|s| s.as_str().to_owned())
}

fn as_bool(p: &Props, key: &str) -> bool {
    p.get(key).and_then(|v| v.downcast_ref::<bool>().ok()).unwrap_or(false)
}

async fn device_call(conn: &Connection, path: &str, method: &str) -> zbus::Result<()> {
    Proxy::new(conn, DEST, path.to_owned(), DEVICE).await?.call::<_, _, ()>(method, &()).await
}

async fn connected(conn: &Connection, path: &str) -> bool {
    match Proxy::new(conn, DEST, path.to_owned(), DEVICE).await {
        Ok(p) => p.get_property::<bool>("Connected").await.unwrap_or(false),
        Err(_) => false,
    }
}

/// Whether the radio is on, waiting up to `secs` for it (it comes up a moment
/// after a wake or a boot).
async fn powered_within(conn: &Connection, adapter: Option<&str>, secs: u32) -> bool {
    let Some(a) = adapter else {
        return false;
    };
    let Ok(p) = Proxy::new(conn, DEST, a.to_owned(), ADAPTER).await else {
        return false;
    };
    for _ in 0..secs {
        if p.get_property::<bool>("Powered").await.unwrap_or(false) {
            return true;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    false
}

/// An output as the banners name it.
#[derive(Debug, Clone, PartialEq)]
struct Sink {
    id: u64,
    name: String,
    label: String,
}

struct SoundNow {
    default: Option<String>,
    sinks: Vec<Sink>,
}

impl SoundNow {
    fn default_sink(&self) -> Option<Sink> {
        let name = self.default.as_ref()?;
        self.sinks.iter().find(|s| &s.name == name).cloned()
    }
}

/// The outputs and the default one, from `pw-dump` (a few times a connect,
/// never at rest).
async fn sound_now() -> Option<SoundNow> {
    tokio::task::spawn_blocking(|| {
        let out = std::process::Command::new("pw-dump").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
        let dump: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
        Some(parse_sound_now(&dump))
    })
    .await
    .ok()
    .flatten()
}

fn parse_sound_now(dump: &serde_json::Value) -> SoundNow {
    let objects = dump.as_array().map(Vec::as_slice).unwrap_or_default();
    let default = objects
        .iter()
        .flat_map(|o| o["metadata"].as_array().into_iter().flatten())
        .find(|m| m["key"].as_str() == Some("default.audio.sink"))
        .and_then(|m| m["value"]["name"].as_str().map(str::to_owned));
    let nodes: Vec<&serde_json::Value> =
        objects.iter().filter(|o| o["info"]["props"]["media.class"].as_str() == Some("Audio/Sink")).collect();
    let facts: Vec<_> = nodes.iter().map(|o| options_engine::sound_kind::facts(objects, o)).collect();
    let screens = facts.iter().filter(|f| f.kind == "screen" && f.plugged).count();
    let sinks = nodes
        .iter()
        .zip(&facts)
        .map(|(o, f)| {
            let props = &o["info"]["props"];
            let name = props["node.name"].as_str().unwrap_or_default().to_owned();
            let desc = props["node.description"].as_str().unwrap_or(&name).to_owned();
            Sink { id: o["id"].as_u64().unwrap_or(0), label: crate::sound_names::label(f.kind, &desc, f.screen, &[], screens), name }
        })
        .collect();
    SoundNow { default, sinks }
}

/// Make the output named `name` the default (looked up again: ids change).
async fn set_default_sink(name: &str) {
    let Some(now) = sound_now().await else {
        return;
    };
    let Some(sink) = now.sinks.iter().find(|s| s.name == name) else {
        info!("bt reach: {name} is gone; nothing to switch to");
        return;
    };
    let id = sink.id.to_string();
    let _ = tokio::process::Command::new("wpctl").args(["set-default", &id]).status().await;
    info!("bt reach: sound sent to {}", sink.label);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_left_decides_whether_it_is_reached_again() {
        // The device left (its case, its switch): forgotten, said.
        assert_eq!(judge("org.bluez.Reason.Remote", false), (true, true));
        // Disconnected here by hand: forgotten, nothing said.
        assert_eq!(judge("org.bluez.Reason.Local", false), (true, false));
        // Out of range: kept (BlueZ tries again; the next wake too), said.
        assert_eq!(judge("org.bluez.Reason.Timeout", false), (false, true));
        // The computer went to sleep: kept, nothing said.
        assert_eq!(judge("org.bluez.Reason.Suspend", false), (false, false));
        // The computer was leaving or the radio went off, whatever the reason.
        assert_eq!(judge("org.bluez.Reason.Local", true), (false, false));
        assert_eq!(judge("org.bluez.Reason.Remote", true), (false, false));
        // No reason told (an older BlueZ): kept, said.
        assert_eq!(judge("", false), (false, true));
    }

    #[test]
    fn phones_and_computers_are_never_dialled() {
        let d = |icon: &str, class: u32| Dev { audio: true, icon: icon.into(), class, ..Dev::default() };
        assert!(d("audio-headphones", 0x240418).reachable(), "headphones");
        assert!(d("audio-card", 0x240414).reachable(), "a speaker");
        assert!(!d("phone", 0x5a020c).reachable(), "a phone that also speaks HFP");
        assert!(!d("computer", 0x7c010c).reachable(), "a computer");
        assert!(!d("", 0x5a020c).reachable(), "a phone by its class alone");
        assert!(!Dev { audio: false, icon: "input-mouse".into(), ..Dev::default() }.reachable(), "a mouse reconnects itself");
    }

    #[test]
    fn a_device_is_read_from_bluez_properties() {
        let mut p: Props = HashMap::new();
        p.insert("Address".into(), OwnedValue::try_from(Value::from("38:C4:3A:49:7B:19")).unwrap());
        p.insert("Alias".into(), OwnedValue::try_from(Value::from("AirPods Pro - Find My")).unwrap());
        p.insert("Connected".into(), OwnedValue::from(true));
        p.insert(
            "UUIDs".into(),
            OwnedValue::try_from(Value::from(vec!["0000110b-0000-1000-8000-00805f9b34fb".to_owned()])).unwrap(),
        );
        let mut d = Dev::default();
        apply_device(&mut d, &p);
        assert_eq!(d.address, "38:C4:3A:49:7B:19");
        assert!(d.connected && d.audio && d.reachable());
        assert_eq!(d.name, "AirPods Pro - Find My");
        assert_eq!(crate::sound_names::tidy(&d.name), "AirPods Pro");
    }

    #[test]
    fn a_headset_is_told_by_its_two_links() {
        let read = |uuids: &[&str]| {
            let mut p: Props = HashMap::new();
            let list: Vec<String> = uuids.iter().map(|u| format!("{u}-0000-1000-8000-00805f9b34fb")).collect();
            p.insert("UUIDs".into(), OwnedValue::try_from(Value::from(list)).unwrap());
            let mut d = Dev::default();
            apply_device(&mut d, &p);
            d
        };
        // The AirPods as BlueZ listed them on 2026-11-28.
        let airpods = read(&["00001000", "0000110b", "0000110c", "0000110d", "0000110e", "0000111e", "00001200"]);
        assert_eq!(airpods.calls, Some(LINK_HFP));
        // The JBL Clip 5: music only, nothing to wait for.
        let jbl = read(&["00001101", "0000110b", "0000110c", "0000110d", "0000110e"]);
        assert!(jbl.audio && jbl.calls.is_none());
        assert_eq!(read(&["0000110b", "00001108"]).calls, Some(LINK_HSP), "an old headset");
        assert_eq!(read(&["0000111e"]).calls, None, "calls only: one link");
    }

    #[test]
    fn the_connect_banner_comes_when_the_sound_moves() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        assert!(banner_due(true, t0, Some(ms(900)), ms(900)), "the sound is on it: at once");
        assert!(!banner_due(false, t0, None, ms(4000)), "no output yet: it waits");
        assert!(!banner_due(false, t0, Some(ms(900)), ms(1500)), "its output just came: follow.lua is moving the sound");
        assert!(banner_due(false, t0, Some(ms(900)), ms(2200)), "its output stood unchosen (a call): Play here");
        assert!(banner_due(false, t0, None, ms(12_000)), "nothing came: Connected");
    }

    #[test]
    fn the_banners_name_the_outputs() {
        let dump = serde_json::json!([
            { "id": 56, "type": "PipeWire:Interface:Node", "info": { "props": {
                "media.class": "Audio/Sink", "node.name": "alsa_output.x.HiFi__Speaker__sink", "node.description": "sof-hda-dsp Speaker" } } },
            { "id": 93, "type": "PipeWire:Interface:Node", "info": { "props": {
                "media.class": "Audio/Sink", "node.name": "bluez_output.38_C4_3A_49_7B_19.1", "node.description": "AirPods Pro", "device.api": "bluez5" } } },
            { "id": 40, "type": "PipeWire:Interface:Metadata", "metadata": [
                { "key": "default.audio.sink", "value": { "name": "bluez_output.38_C4_3A_49_7B_19.1" } } ] }
        ]);
        let now = parse_sound_now(&dump);
        let d = now.default_sink().unwrap_or(Sink { id: 0, name: String::new(), label: String::new() });
        assert_eq!((d.id, d.label.as_str()), (93, "AirPods Pro"));
        assert_eq!(now.sinks.len(), 2);
    }

    #[test]
    fn the_file_keeps_its_lists() {
        let f: ReachFile = serde_json::from_str(r#"{"reach":["A"],"never":["B"]}"#).unwrap_or_default();
        assert!(f.reach.contains("A") && f.never.contains("B") && f.low.is_empty());
        let empty: ReachFile = serde_json::from_str("{}").unwrap_or_default();
        assert_eq!(empty, ReachFile::default());
    }
}

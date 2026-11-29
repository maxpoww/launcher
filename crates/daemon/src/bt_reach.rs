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
//! - NO SECOND GUESSING OF A HEADSET'S LINKS. Asking AirPods for their
//!   music link while they were bringing it up themselves collided ("a2dp-sink
//!   profile connect failed … busy") and they dropped 2 s later (2026-11-28
//!   22:22). What made them quick is Golem's PipeWire patch (a headset shown
//!   at its music link); BlueZ asks for the calls link itself.
//! - NO BANNERS for connecting and leaving (Max, 2026-11-28, after a day
//!   of them: "i dont need all this notifications … the system works, that
//!   is the way to notice"). The sound moving is the sign; the gear box's
//!   output page lists where it can go.
//! - BATTERY. The one notice: when a device's battery reaches 10 %, once a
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
const RECONNECT: Duration = Duration::from_secs(5);
/// A disconnect is judged once its reason has had time to come (the radio
/// turned off says so after its devices' disconnects).
const DECIDE: Duration = Duration::from_millis(1500);
const BANNER_MS: i32 = 6000;
/// After a wake BlueZ reconnects what it connected itself, 2 s in; ours
/// comes after it.
const WAKE_AFTER: Duration = Duration::from_secs(4);
const LOGIN_AFTER: Duration = Duration::from_secs(3);
const TRIES: u32 = 3;
const TRY_GAP: Duration = Duration::from_secs(4);
const LOW: u8 = 10;
const CHARGED: u8 = 30;
const FIND_MY: &str = " - Find My";
/// The name every Golem computer shows other devices over Bluetooth.
const BT_NAME: &str = "Golem";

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
    /// Apple's (its Modalias): AirPods and Beats speak AAP (`airpods.rs`).
    pub(crate) apple: bool,
    /// Its product id (the Modalias's `p….`): what an AirPods advert names
    /// (`bt_near`).
    pub(crate) product: Option<u16>,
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
    /// AirPods (or Beats) whose case is open beside the computer
    /// (`bt_near`), while nothing Bluetooth plays.
    pub(crate) near: Option<Near>,
}

/// AirPods seen nearby.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Near {
    /// The paired device's own name, else the model's.
    pub(crate) name: String,
    /// The batteries in words ("Buds 100 % · Case 40 %"); may be empty.
    pub(crate) batteries: String,
    /// The paired device they are (its path): a click connects it. None:
    /// not paired with this computer.
    pub(crate) known: Option<String>,
}

#[derive(Debug)]
pub(crate) enum ReachCommand {
    /// "Connect automatically" for a device (its address).
    Auto(String, bool),
    /// Connect a paired device now (its path): the output page's one click.
    Connect(String),
    /// The owner forgot a device (its address): its marks go with it.
    Forget(String),
}

pub(crate) struct ReachHandle {
    tx: mpsc::UnboundedSender<ReachCommand>,
    pub(crate) shared: Arc<Mutex<Shared>>,
}

impl ReachHandle {
    /// A Bluetooth headset or speaker is connected (a search would take the
    /// radio from its sound).
    pub(crate) fn sound_connected(&self) -> bool {
        self.shared.lock().is_ok_and(|s| s.devices.iter().any(|d| d.connected && d.audio))
    }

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

/// Whether a disconnect forgets the device (it is not reached again), from
/// BlueZ's reason and whether the computer was leaving: forgotten when IT
/// left (its case, its switch: "remote") or was disconnected here by hand
/// ("local"); kept when the computer left (a sleep, the radio off) or the
/// signal did ("timeout": BlueZ tries again).
pub(crate) fn judge(reason: &str, computer_left: bool) -> bool {
    let reason = reason.rsplit('.').next().unwrap_or(reason);
    !computer_left && matches!(reason, "Remote" | "Local")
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
    shared: Arc<Mutex<Shared>>,
    changed: calloop::channel::Sender<()>,
    reaching: Arc<AtomicBool>,
    session_bus: Option<Connection>,
    /// The AirPods watch (`bt_near`) is registered with BlueZ.
    near_on: bool,
    /// The advert's device object (its address is a private one).
    near_path: Option<String>,
    near: Option<Near>,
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
    // AirPods nearby (`bt_near`): the monitor's objects on this connection.
    let (near_tx, mut near_rx) = mpsc::unbounded_channel();
    if let Err(e) = crate::bt_near::serve(&conn, near_tx).await {
        warn!("bt reach: no AirPods watch: {e}");
    }
    let mut w = Worker {
        conn: conn.clone(),
        devs: HashMap::new(),
        adapter: None,
        powered: false,
        file: ReachFile::load(),
        leaving: false,
        reasons: HashMap::new(),
        drops: Vec::new(),
        shared: shared.clone(),
        changed: changed.clone(),
        reaching: Arc::default(),
        session_bus: None,
        near_on: false,
        near_path: None,
        near: None,
    };
    w.look().await?;
    if first {
        w.at_start().await;
    }
    w.near_gate().await;
    loop {
        let next = w.next_deadline();
        tokio::select! {
            m = bluez.next() => match m {
                Some(Ok(msg)) => {
                    w.on_bluez(&msg).await;
                    w.near_gate().await;
                }
                Some(Err(e)) => debug!("bt reach: {e}"),
                None => return Ok(()),
            },
            Some(seen) = near_rx.recv() => w.on_near(seen).await,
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
                // (Not when the owner chose "Always visible".)
                let always = crate::settings::Settings::load().bt_always_visible;
                if !always && p.get_property::<bool>("Discoverable").await.unwrap_or(false) {
                    info!("bt reach: the computer was left visible; not any more");
                    let _ = p.set_property("Discoverable", false).await;
                }
                // ONE NAME, ALWAYS "Golem" (Max, 2026-11-29: "it show as
                // nixos first, and now golem… we want always Golem"): BlueZ
                // names the radio after the hostname — "nixos" before this
                // box was renamed, "Standard" on a fresh install, "Home" once —
                // and a phone keeps the old one. The alias is what others see;
                // BlueZ's own name (and the laptop/desktop kind its hostname
                // plugin gives) stays.
                let alias = p.get_property::<String>("Alias").await.unwrap_or_default();
                if alias != BT_NAME {
                    info!("bt reach: other devices saw this computer as \"{alias}\"; now \"{BT_NAME}\"");
                    let _ = p.set_property("Alias", BT_NAME).await;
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
            // (`<=`: bluetoothd coming back adds the SAME adapter again, and
            // its state must be taken.)
            if self.adapter.as_deref().is_none_or(|p| path <= p) {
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
            s.near = self.near.clone();
        }
        let _ = self.changed.send(());
    }

    /// The AirPods watch runs while Bluetooth is on and no headphones or
    /// speaker is connected (it scans in software here: never beside sound).
    async fn near_gate(&mut self) {
        let want = self.powered && self.adapter.is_some() && !self.devs.values().any(|d| d.connected && d.audio);
        if want == self.near_on {
            return;
        }
        let Some(adapter) = self.adapter.clone() else {
            return;
        };
        let root = zbus::zvariant::ObjectPath::from_static_str_unchecked(crate::bt_near::ROOT);
        let call = async {
            let mgr = Proxy::new(&self.conn, DEST, adapter, "org.bluez.AdvertisementMonitorManager1").await?;
            mgr.call::<_, _, ()>(if want { "RegisterMonitor" } else { "UnregisterMonitor" }, &(root,)).await
        };
        match call.await {
            Ok(()) => debug!("bt reach: AirPods watch {}", if want { "on" } else { "off" }),
            // (Off: it is gone either way. On: tried again at the next change.)
            Err(e) if want => {
                debug!("bt reach: no AirPods watch: {e}");
                return;
            }
            Err(_) => {}
        }
        self.near_on = want;
        if !want {
            self.near_gone();
        }
    }

    fn near_gone(&mut self) {
        self.near_path = None;
        if self.near.take().is_some() {
            self.publish();
        }
    }

    /// What an advert's manufacturer data says, as AirPods nearby.
    fn near_of(&self, md: &OwnedValue) -> Option<Near> {
        let bytes = apple_data(md)?;
        let advert = crate::bt_near::decode(&bytes)?;
        let paired = self
            .devs
            .values()
            .find(|d| d.paired && d.apple && d.product == Some(advert.model));
        Some(Near {
            name: paired.map_or_else(|| crate::bt_near::model_name(advert.model).to_owned(), |d| d.name.clone()),
            batteries: crate::bt_near::batteries(&advert),
            known: paired.map(|d| d.path.clone()),
        })
    }

    async fn on_near(&mut self, seen: crate::bt_near::Seen) {
        match seen {
            crate::bt_near::Seen::Found(path) if self.near_on => {
                let md = async {
                    let p = Proxy::new(&self.conn, DEST, path.clone(), PROPS).await?;
                    p.call::<_, _, OwnedValue>("Get", &(DEVICE, "ManufacturerData")).await
                };
                let Ok(md) = md.await else {
                    return;
                };
                let near = self.near_of(&md);
                if near.is_some() && near != self.near {
                    info!("bt reach: AirPods nearby: {near:?}");
                    self.near_path = Some(path);
                    self.near = near;
                    self.publish();
                }
            }
            crate::bt_near::Seen::Lost(path) if self.near_path.as_deref() == Some(path.as_str()) => {
                debug!("bt reach: the AirPods went away");
                self.near_gone();
            }
            _ => {}
        }
    }

    fn next_deadline(&self) -> Instant {
        let far = Instant::now() + Duration::from_secs(3600);
        self.drops
            .iter()
            .map(|(t, _, _)| *t)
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
                    // A headset that connects already low is told too (the
                    // notice had waited for the level to change — R7).
                    if let Some(b) = ifaces.get(BATTERY) {
                        self.battery_changed(p.as_str(), b).await;
                    }
                }
            }
            (OBJECTS, "InterfacesRemoved") => {
                if let Ok((p, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, Vec<String>)>() {
                    if ifaces.iter().any(|i| i == DEVICE) {
                        self.devs.remove(p.as_str());
                        if self.near_path.as_deref() == Some(p.as_str()) {
                            self.near_path = None;
                            self.near = None;
                        }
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
        // The AirPods' advert changed (a bud into the case, the case's own
        // battery): their figures follow.
        if self.near_path.as_deref() == Some(path) {
            if let Some(near) = changed.get("ManufacturerData").and_then(|md| self.near_of(md)) {
                if Some(&near) != self.near.as_ref() {
                    self.near = Some(near);
                    self.publish();
                }
            }
        }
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
            self.drops.push((Instant::now() + DECIDE, path.to_owned(), self.leaving || !self.powered));
        }
    }

    async fn on_connect(&mut self, d: &Dev) {
        self.drops.retain(|(_, p, _)| p != &d.path);
        self.reasons.remove(&d.path);
        if d.reachable() && self.file.reach.insert(d.address.clone()) {
            self.file.save();
        }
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
            ReachCommand::Forget(address) => {
                let a = self.file.reach.remove(&address);
                let b = self.file.never.remove(&address);
                let c = self.file.low.remove(&address);
                if a || b || c {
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
        let forget = judge(&reason, computer_left);
        info!("bt reach: {} left ({}){}", d.name, if reason.is_empty() { "no reason" } else { &reason }, if forget { ", not to be reached" } else { "" });
        if forget && self.file.reach.remove(&d.address) {
            self.file.save();
        }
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

    /// A quiet notice (transient, no sound).
    async fn notify(&mut self, title: &str, body: &str, icon: &str) {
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
            let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
            hints.insert("transient", Value::Bool(true));
            hints.insert("suppress-sound", Value::Bool(true));
            let actions: Vec<&str> = Vec::new();
            let sent: zbus::Result<u32> =
                proxy.call("Notify", &(tr("Bluetooth"), 0u32, icon.as_str(), title.as_str(), body.as_str(), actions, hints, BANNER_MS)).await;
            if let Err(e) = sent {
                debug!("bt reach: notify: {e}");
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
    if let Some(m) = p.get("Modalias").and_then(as_str) {
        dev.apple = crate::airpods::is_apple(&m);
        dev.product = crate::bt_near::product(&m);
    }
    if let Some(b) = p.get("Connected").and_then(|v| v.downcast_ref::<bool>().ok()) {
        dev.connected = b;
    }
    if let Some(uuids) = p.get("UUIDs").and_then(|v| v.try_clone().ok()).and_then(|v| Vec::<String>::try_from(v).ok()) {
        let has = |p: &str| uuids.iter().any(|u| u.starts_with(p));
        dev.audio = has(UUID_AUDIO_SINK) || has(UUID_HEADSET) || has(UUID_HANDSFREE) || has(UUID_LE_AUDIO);
    }
    if dev.name.is_empty() {
        dev.name = dev.address.clone();
    }
}

/// Apple's bytes in a ManufacturerData dict (a{qv}, company 0x004C).
fn apple_data(md: &OwnedValue) -> Option<Vec<u8>> {
    let Value::Dict(d) = &**md else {
        return None;
    };
    let v: Value = d.get::<u16, Value>(&0x004c).ok()??;
    let v = match v {
        Value::Value(inner) => *inner,
        other => other,
    };
    Vec::<u8>::try_from(v).ok()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_left_decides_whether_it_is_reached_again() {
        // The device left (its case, its switch): forgotten.
        assert!(judge("org.bluez.Reason.Remote", false));
        // Disconnected here by hand: forgotten.
        assert!(judge("org.bluez.Reason.Local", false));
        // Out of range: kept (BlueZ tries again; the next wake too).
        assert!(!judge("org.bluez.Reason.Timeout", false));
        // The computer went to sleep: kept.
        assert!(!judge("org.bluez.Reason.Suspend", false));
        // The computer was leaving or the radio went off, whatever the reason.
        assert!(!judge("org.bluez.Reason.Local", true));
        assert!(!judge("org.bluez.Reason.Remote", true));
        // No reason told (an older BlueZ): kept.
        assert!(!judge("", false));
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
    fn the_file_keeps_its_lists() {
        let f: ReachFile = serde_json::from_str(r#"{"reach":["A"],"never":["B"]}"#).unwrap_or_default();
        assert!(f.reach.contains("A") && f.never.contains("B") && f.low.is_empty());
        let empty: ReachFile = serde_json::from_str("{}").unwrap_or_default();
        assert_eq!(empty, ReachFile::default());
    }
}

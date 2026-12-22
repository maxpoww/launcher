//! Bluetooth for the gear's page: BlueZ over the system bus.
//!
//! One worker thread with its own small runtime, spawned the first time the
//! page opens. Like [`crate::net`], it polls only while the page is on screen
//! and answers every command with a fresh [`BtSnapshot`].
//!
//! Pairing needs an **agent** — the object BlueZ asks "do these numbers
//! match?". Ours is registered as the system's DEFAULT agent (the one asked
//! when ANOTHER device starts a pairing), from the dock's start, and again
//! whenever bluetoothd comes back (`session` ends when `org.bluez` changes
//! hands, and the next one registers it anew).
//!
//! NOTHING PAIRS OR CONNECTS BEHIND THE OWNER'S BACK (the study "Bluetooth in
//! Standard: round 2", 2026-11-29, R1 and Q1). The agent had said yes by
//! itself to an incoming pairing that needs no number and to every service a
//! paired device asked for, and answered PIN 0000 to anyone: a nearby device
//! knowing this computer's address could have paired as a keyboard with no
//! word. Now:
//! - a pairing another device starts is ASKED, page open or not: the page
//!   comes up with "<name> wants to pair with this computer" and Pair
//!   (`Ask::Pair`); no answer in 45 s is a no (Max, 2026-11-29: "it should
//!   not be a silent deny");
//! - a paired device that is not trusted asks before each connection
//!   (`Ask::Connect`); one just paired here, by either side, is let through
//!   for `JUST_PAIRED` so its services do not ask one by one;
//! - PIN 0000 only for a pairing the owner started on that very device;
//! - a question BlueZ withdraws (`Cancel`) leaves the page (`PairEnd`).
//!
//! VISIBLE AND SEARCHING WHILE THE PAGE IS OPEN (the study "Bluetooth in
//! Standard", 2026-11-28, decisions 5 and 6; GNOME's way): the page coming
//! up makes this computer visible to other devices (BlueZ's own limit, 3
//! min, so a dock that dies cannot leave it visible) and searches for 30 s
//! ("Search again" for more); the page going away stops both. There is no
//! "visible" switch any more: it had left the dev box visible to everyone
//! for weeks. Reconnecting, banners and the battery notice are
//! [`crate::bt_reach`]'s, which runs with no page open.
//!
//! The sound side (high quality or calls, which output is in use) is not
//! BlueZ's at all: it belongs to PipeWire, read with `pw-dump` and set with
//! `wpctl`. Both are best-effort; without them the details view simply has no
//! Sound rows.

use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use calloop::channel::Sender;
use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, warn};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};
use zbus::{Connection, Proxy};

const POLL: Duration = Duration::from_secs(2);
/// How long a search lasts (the page opening, or "Search again").
const SEARCH: Duration = Duration::from_secs(30);
/// How long the computer stays visible from the page's opening (BlueZ ends it
/// by itself; the page folding meanwhile does not).
const VISIBLE_SECS: u32 = 180;

/// "Always visible" (the owner's setting, `bt_always_visible`): the page's
/// opening, the radio coming on and the dock's start then make the computer
/// visible with no end (BlueZ's DiscoverableTimeout 0).
static ALWAYS_VISIBLE: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_always_visible(on: bool) {
    ALWAYS_VISIBLE.store(on, Ordering::Relaxed);
}

fn visible_secs() -> u32 {
    if ALWAYS_VISIBLE.load(Ordering::Relaxed) {
        0
    } else {
        VISIBLE_SECS
    }
}
const RECONNECT: Duration = Duration::from_secs(5);
const DEST: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const AGENT_PATH: &str = "/org/golem/bluetooth_agent";
/// How long a "do the numbers match?" question waits for an answer.
const CONFIRM_WAIT: Duration = Duration::from_secs(45);
/// A device just paired here (either side started it) connects its services
/// without a question for this long.
const JUST_PAIRED: Duration = Duration::from_secs(120);
/// A2DP sink and OBEX object push, the two services the page asks about.
const UUID_AUDIO_SINK: &str = "0000110b";
const UUID_HEADSET: &str = "00001108";
const UUID_HANDSFREE: &str = "0000111e";
const UUID_OBEX_PUSH: &str = "00001105";

type Props = HashMap<String, OwnedValue>;
type Managed = HashMap<OwnedObjectPath, HashMap<String, Props>>;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BtDevice {
    pub(crate) path: String,
    pub(crate) address: String,
    pub(crate) name: String,
    /// BlueZ's icon name ("audio-headphones", "input-mouse", "phone", …).
    pub(crate) icon: String,
    pub(crate) paired: bool,
    pub(crate) connected: bool,
    pub(crate) trusted: bool,
    pub(crate) battery: Option<u8>,
    /// Heard in the current search (it has a signal reading).
    pub(crate) nearby: bool,
    pub(crate) audio: bool,
    pub(crate) files: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BtSnapshot {
    /// The bus answered. False = bluetoothd is not running.
    pub(crate) reachable: bool,
    /// The machine has a Bluetooth radio.
    pub(crate) present: bool,
    pub(crate) powered: bool,
    pub(crate) discoverable: bool,
    pub(crate) discovering: bool,
    /// The name other devices see this computer under.
    pub(crate) alias: String,
    pub(crate) devices: Vec<BtDevice>,
}

/// A device's sound side, from PipeWire.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BtAudio {
    pub(crate) address: String,
    card_id: u32,
    /// Profile indices for the two choices the page offers, when the card has
    /// them.
    hq: Option<u32>,
    calls: Option<u32>,
    /// Whether the high-quality profile is the one in use.
    pub(crate) high_quality: bool,
    pub(crate) codec: String,
    sink_id: Option<u32>,
    /// This device is where the computer's sound goes.
    pub(crate) is_output: bool,
}

impl BtAudio {
    pub(crate) fn can_switch(&self) -> bool {
        self.hq.is_some() && self.calls.is_some()
    }
    pub(crate) fn has_sink(&self) -> bool {
        self.sink_id.is_some()
    }
}

#[derive(Debug)]
pub(crate) enum BtCommand {
    Watch(bool),
    /// The page came up (visible, and a search unless `search` is false) or
    /// went away (neither).
    Present(bool, bool),
    /// "Always visible" turned on (visible with no end) or off (not visible).
    Visible(bool),
    Power(bool),
    /// Airplane mode going on: `Power(false)`, and first, told back, whether
    /// the radio was powered ([`BtEvent::WasPowered`]; no adapter = not).
    AirplaneOff,
    /// A search of [`SEARCH`] ("Search again"), or the search stopped.
    Scan(bool),
    Connect(String),
    Disconnect(String),
    Pair(String),
    Forget(String),
    Trust(String, bool),
    Rename(String, String),
    AdapterAlias(String),
    /// The answer to the [`BtEvent::PairConfirm`] about the device at `path`
    /// (an answer meant for another device's question is dropped: BT-1).
    PairAnswer { path: String, yes: bool },
    /// Stop a pairing the owner started (they said no).
    CancelPairing(String),
    Audio(String),
    SoundQuality {
        address: String,
        high: bool,
    },
    UseForSound(String),
}

/// What a question to the owner is about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Ask {
    /// Does the other device show this number?
    #[default]
    Code,
    /// Another device wants to pair (no number to compare).
    Pair,
    /// A paired device that is not trusted wants to connect.
    Connect,
}

#[derive(Debug)]
pub(crate) enum BtEvent {
    Snapshot(BtSnapshot),
    /// BlueZ asks the owner something: whether `code` is what the other
    /// device shows, or (no code) whether a device may pair or connect.
    PairConfirm {
        path: String,
        code: String,
        ask: Ask,
    },
    /// BlueZ withdrew its question about the device at `path` (the other side
    /// gave up, or it timed out). The page leaves only THAT device's question.
    PairEnd { path: String },
    /// `code` must be typed on the other device (a keyboard).
    PairShow {
        path: String,
        code: String,
    },
    /// A connect, disconnect or pairing has ended.
    Done {
        path: String,
        ok: bool,
    },
    Audio(BtAudio),
    /// The answer to [`BtCommand::AirplaneOff`]: whether the radio was
    /// powered when it came.
    WasPowered(bool),
}

pub(crate) struct BtHandle {
    tx: mpsc::UnboundedSender<BtCommand>,
}

impl BtHandle {
    pub(crate) fn send(&self, cmd: BtCommand) {
        if let Err(e) = self.tx.send(cmd) {
            warn!("bt: worker gone, dropping command: {e}");
        }
    }
}

pub(crate) fn spawn(events: Sender<BtEvent>) -> BtHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let spawned = std::thread::Builder::new()
        .name("bt".into())
        .spawn(move || run_worker(&events, rx));
    if let Err(e) = spawned {
        warn!("bt: cannot spawn the worker: {e}");
    }
    BtHandle { tx }
}

fn run_worker(events: &Sender<BtEvent>, mut commands: mpsc::UnboundedReceiver<BtCommand>) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            warn!("bt: cannot build runtime: {e}");
            return;
        }
    };
    rt.block_on(async move {
        let mut watch = false;
        loop {
            if let Err(e) = session(events, &mut commands, &mut watch).await {
                debug!("bt: session ended ({e}); retrying");
                let _ = events.send(BtEvent::Snapshot(BtSnapshot::default()));
            }
            if commands.is_closed() {
                break;
            }
            tokio::time::sleep(RECONNECT).await;
        }
    });
}


/// What the agent knows of the worker: whether the page is open, the
/// pairing the owner started, the devices just paired here.
#[derive(Default)]
struct Known {
    /// The question waiting for the owner's answer, if one is open, with the
    /// device it is about.
    pending: Mutex<Option<(String, oneshot::Sender<bool>)>>,
    ours: Mutex<Option<String>>,
    paired_at: Mutex<HashMap<String, Instant>>,
}

impl Known {
    fn is_ours(&self, device: &str) -> bool {
        self.ours.lock().is_ok_and(|o| o.as_deref() == Some(device))
    }
    fn just_paired(&self, device: &str) -> bool {
        self.is_ours(device)
            || self.paired_at.lock().is_ok_and(|m| m.get(device).is_some_and(|t| t.elapsed() < JUST_PAIRED))
    }
    /// The waiting question's answer channel, taken only when the question is
    /// about `device` (BT-1: an answer and a question about two devices).
    fn take_pending_for(&self, device: &str) -> Option<oneshot::Sender<bool>> {
        let mut p = self.pending.lock().ok()?;
        if p.as_ref().is_some_and(|(d, _)| d == device) {
            p.take().map(|(_, tx)| tx)
        } else {
            None
        }
    }
    fn paired_now(&self, device: &str) {
        if let Ok(mut m) = self.paired_at.lock() {
            m.retain(|_, t| t.elapsed() < JUST_PAIRED);
            m.insert(device.to_owned(), Instant::now());
        }
    }
}

/// The pairing agent BlueZ calls. It keeps NO connection of its own: the
/// connection's object server keeps the agent, so a connection kept by the
/// agent could never close. Every session that ended left its connection open
/// that way — on a computer with no Bluetooth (no bluetoothd: each question
/// about it ends the session) one more connection to the system bus each time,
/// until the dock ran out of files (the ASUS, 2026-12-16: 150 in an hour).
/// zbus hands each call the connection it came on (`#[zbus(connection)]`).
struct Agent {
    events: Sender<BtEvent>,
    known: Arc<Known>,
}

fn rejected(why: &str) -> zbus::fdo::Error {
    zbus::fdo::Error::AccessDenied(why.into())
}

impl Agent {
    async fn ask(&self, device: &ObjectPath<'_>, code: String, ask: Ask) -> zbus::fdo::Result<()> {
        let (tx, rx) = oneshot::channel();
        let path = device.to_string();
        if let Ok(mut p) = self.known.pending.lock() {
            *p = Some((path.clone(), tx));
        }
        let _ = self.events.send(BtEvent::PairConfirm {
            path: path.clone(),
            code,
            ask,
        });
        match tokio::time::timeout(CONFIRM_WAIT, rx).await {
            Ok(Ok(true)) => Ok(()),
            _ => {
                // (Named: after BlueZ's Cancel this comes late, and a question
                // about another device may be on the page by then — BT-1.)
                let _ = self.events.send(BtEvent::PairEnd { path });
                Err(rejected("the owner did not say yes"))
            }
        }
    }

    /// A pairing the owner accepted: trusted once BlueZ has it paired, so it
    /// reconnects by itself, as one paired from here does.
    fn trust_when_paired(&self, conn: &Connection, device: String) {
        self.known.paired_now(&device);
        let conn = conn.clone();
        tokio::spawn(async move {
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let Ok(p) = Proxy::new(&conn, DEST, device.clone(), DEVICE).await else {
                    return;
                };
                if p.get_property::<bool>("Paired").await.unwrap_or(false) {
                    let _ = p.set_property("Trusted", true).await;
                    return;
                }
            }
        });
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}

    /// A legacy device with a fixed PIN: the one nearly all of them use —
    /// only to the device the owner is pairing from here.
    fn request_pin_code(&self, device: ObjectPath<'_>) -> zbus::fdo::Result<String> {
        if self.known.is_ours(device.as_str()) {
            Ok("0000".to_owned())
        } else {
            Err(rejected("a PIN only for a pairing started here"))
        }
    }

    fn display_pin_code(&self, device: ObjectPath<'_>, pincode: String) {
        let _ = self.events.send(BtEvent::PairShow {
            path: device.to_string(),
            code: pincode,
        });
    }

    fn request_passkey(&self, _device: ObjectPath<'_>) -> zbus::fdo::Result<u32> {
        Err(zbus::fdo::Error::Failed("no passkey entry".into()))
    }

    fn display_passkey(&self, device: ObjectPath<'_>, passkey: u32, _entered: u16) {
        let _ = self.events.send(BtEvent::PairShow {
            path: device.to_string(),
            code: format!("{passkey:06}"),
        });
    }

    async fn request_confirmation(
        &self,
        device: ObjectPath<'_>,
        passkey: u32,
        #[zbus(connection)] conn: &Connection,
    ) -> zbus::fdo::Result<()> {
        self.ask(&device, format!("{passkey:06}"), Ask::Code).await?;
        if !self.known.is_ours(device.as_str()) {
            self.trust_when_paired(conn, device.to_string());
        }
        Ok(())
    }

    /// ANOTHER device starts a pairing that needs no number (BlueZ's
    /// "just works"): the owner is asked, wherever they are (the page comes
    /// up with the question).
    async fn request_authorization(
        &self,
        device: ObjectPath<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> zbus::fdo::Result<()> {
        self.ask(&device, String::new(), Ask::Pair).await?;
        self.trust_when_paired(conn, device.to_string());
        Ok(())
    }

    /// A paired device that is NOT trusted connects a service (a trusted one
    /// never reaches here): the owner is asked, unless it was just paired.
    async fn authorize_service(&self, device: ObjectPath<'_>, uuid: String) -> zbus::fdo::Result<()> {
        if self.known.just_paired(device.as_str()) {
            return Ok(());
        }
        debug!("bt: {device} asks for service {uuid}");
        self.ask(&device, String::new(), Ask::Connect).await
    }

    fn cancel(&self) {
        let gone = self.known.pending.lock().ok().and_then(|mut p| p.take());
        if let Some((path, _)) = gone {
            let _ = self.events.send(BtEvent::PairEnd { path });
        }
    }
}

async fn session(
    events: &Sender<BtEvent>,
    commands: &mut mpsc::UnboundedReceiver<BtCommand>,
    watch: &mut bool,
) -> zbus::Result<()> {
    session_on(Connection::system().await?, events, commands, watch).await
}

/// One session on `conn` (the system bus; a private one in the tests). The
/// connection is the session's own: when the session ends, it closes.
async fn session_on(
    conn: Connection,
    events: &Sender<BtEvent>,
    commands: &mut mpsc::UnboundedReceiver<BtCommand>,
    watch: &mut bool,
) -> zbus::Result<()> {
    // bluetoothd going away or coming back ends this session: the next one
    // registers the agent with the new bluetoothd (it had none until the dock
    // restarted — R4).
    let mut owners = zbus::fdo::DBusProxy::new(&conn)
        .await?
        .receive_name_owner_changed_with_args(&[(0, DEST)])
        .await?;
    let known: Arc<Known> = Arc::default();
    conn.object_server()
        .at(
            AGENT_PATH,
            Agent {
                events: events.clone(),
                known: known.clone(),
            },
        )
        .await?;
    let manager = Proxy::new(&conn, DEST, "/org/bluez", "org.bluez.AgentManager1").await?;
    let agent_path = ObjectPath::try_from(AGENT_PATH)?;
    if let Err(e) = manager
        .call::<_, _, ()>("RegisterAgent", &(&agent_path, "KeyboardDisplay"))
        .await
    {
        debug!("bt: RegisterAgent: {e}");
    }
    // The one that is asked when ANOTHER device starts a pairing with this
    // computer: without it the request went to whoever registered first.
    if let Err(e) = manager
        .call::<_, _, ()>("RequestDefaultAgent", &(&agent_path,))
        .await
    {
        debug!("bt: RequestDefaultAgent: {e}");
    }
    let mut adapter: Option<String> = None;
    // When the search this worker started is to end.
    let mut search_until: Option<tokio::time::Instant> = None;
    loop {
        if search_until.is_some_and(|t| t <= tokio::time::Instant::now()) {
            search_until = None;
            if let Some(a) = adapter.as_deref() {
                discovery(&conn, a, false).await;
            }
        }
        let polling = *watch || search_until.is_some();
        let next = async {
            if polling {
                tokio::time::timeout(POLL, commands.recv()).await
            } else {
                Ok(commands.recv().await)
            }
        };
        let cmd = tokio::select! {
            c = next => match c {
                Ok(Some(c)) => Some(c),
                Ok(None) => return Ok(()),
                Err(_) => None,
            },
            _ = owners.next() => {
                return Err(zbus::Error::Failure("bluetoothd changed hands".into()));
            }
        };
        if let Some(cmd) = cmd {
            debug!("bt: {cmd:?}");
            if adapter.is_none() {
                adapter = adapter_path(&managed(&conn).await?);
            }
            dispatch(cmd, &conn, events, adapter.as_deref(), &known, watch, &mut search_until).await;
        }
        if *watch {
            let objects = managed(&conn).await?;
            adapter = adapter_path(&objects);
            if events.send(BtEvent::Snapshot(summarize(&objects))).is_err() {
                return Ok(());
            }
        }
    }
}

async fn managed(conn: &Connection) -> zbus::Result<Managed> {
    Proxy::new(conn, DEST, "/", "org.freedesktop.DBus.ObjectManager")
        .await?
        .call("GetManagedObjects", &())
        .await
}

fn adapter_path(objects: &Managed) -> Option<String> {
    objects
        .iter()
        .filter(|(_, i)| i.contains_key(ADAPTER))
        .map(|(p, _)| p.to_string())
        .min()
}

/// Start or stop a search on the adapter.
async fn discovery(conn: &Connection, adapter: &str, on: bool) {
    if let Ok(p) = Proxy::new(conn, DEST, adapter.to_owned(), ADAPTER).await {
        let method = if on { "StartDiscovery" } else { "StopDiscovery" };
        if let Err(e) = p.call::<_, _, ()>(method, &()).await {
            debug!("bt: {method}: {e}");
        }
    }
}

/// Bluetooth switched off is a BLOCK too, which systemd keeps across
/// restarts (systemd-rfkill) and BlueZ never powers up by itself: off stays
/// off after a reboot (R3).
async fn block_radio() {
    let blocked = tokio::process::Command::new("rfkill")
        .args(["block", "bluetooth"])
        .status()
        .await;
    if let Err(e) = blocked {
        debug!("bt: rfkill block: {e}");
    }
}

async fn dispatch(
    cmd: BtCommand,
    conn: &Connection,
    events: &Sender<BtEvent>,
    adapter: Option<&str>,
    known: &Arc<Known>,
    watch: &mut bool,
    search_until: &mut Option<tokio::time::Instant>,
) {
    let adapter_set = |name: &'static str, value: bool| async move {
        if let Some(a) = adapter {
            if let Ok(p) = Proxy::new(conn, DEST, a.to_owned(), ADAPTER).await {
                if let Err(e) = p.set_property(name, value).await {
                    warn!("bt: setting {name} failed: {e}");
                }
            }
        }
    };
    match cmd {
        BtCommand::Watch(on) => *watch = on,
        BtCommand::Power(on) => {
            if on {
                // A radio switched off by a key, by airplane mode elsewhere or
                // by another program is BLOCKED, and BlueZ then refuses to
                // power it ("setting Powered failed"): lift the block first.
                // The session's user may (the device node is theirs).
                let lifted = tokio::process::Command::new("rfkill")
                    .args(["unblock", "bluetooth"])
                    .status()
                    .await;
                if let Err(e) = lifted {
                    debug!("bt: rfkill unblock: {e}");
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            adapter_set("Powered", on).await;
            // Always visible: visible again with the radio.
            if on && ALWAYS_VISIBLE.load(Ordering::Relaxed) {
                if let Some(a) = adapter {
                    if let Ok(p) = Proxy::new(conn, DEST, a.to_owned(), ADAPTER).await {
                        let _ = p.set_property("DiscoverableTimeout", 0u32).await;
                    }
                }
                adapter_set("Discoverable", true).await;
            }
            if !on {
                block_radio().await;
            }
        }
        BtCommand::AirplaneOff => {
            let mut was = false;
            if let Some(a) = adapter {
                if let Ok(p) = Proxy::new(conn, DEST, a.to_owned(), ADAPTER).await {
                    was = p.get_property::<bool>("Powered").await.unwrap_or(false);
                }
            }
            let _ = events.send(BtEvent::WasPowered(was));
            adapter_set("Powered", false).await;
            block_radio().await;
        }
        BtCommand::Visible(on) => {
            let Some(a) = adapter else { return };
            if let Ok(p) = Proxy::new(conn, DEST, a.to_owned(), ADAPTER).await {
                if let Err(e) = p.set_property("DiscoverableTimeout", visible_secs()).await {
                    debug!("bt: DiscoverableTimeout: {e}");
                }
            }
            adapter_set("Discoverable", on).await;
        }
        BtCommand::Present(on, search) => {
            let Some(a) = adapter else { return };
            if on {
                if let Ok(p) = Proxy::new(conn, DEST, a.to_owned(), ADAPTER).await {
                    if let Err(e) = p.set_property("DiscoverableTimeout", visible_secs()).await {
                        debug!("bt: DiscoverableTimeout: {e}");
                    }
                }
                adapter_set("Discoverable", true).await;
                if search {
                    discovery(conn, a, true).await;
                    *search_until = Some(tokio::time::Instant::now() + SEARCH);
                }
            } else {
                // The search stops with the page (it takes the radio from any
                // sound); the computer stays VISIBLE until its window ends
                // (DiscoverableTimeout: BlueZ ends it): the page is a box
                // that folds as the pointer leaves the bar, and pairing a
                // phone means turning to the phone — the Pixel never saw
                // "Golem" (Max, 2026-11-29). A pairing from it is still
                // always asked here (the agent's R1).
                *search_until = None;
                discovery(conn, a, false).await;
            }
        }
        BtCommand::Scan(on) => {
            let Some(a) = adapter else { return };
            discovery(conn, a, on).await;
            *search_until = on.then(|| tokio::time::Instant::now() + SEARCH);
        }
        BtCommand::AdapterAlias(name) => {
            if let Some(a) = adapter {
                if let Ok(p) = Proxy::new(conn, DEST, a.to_owned(), ADAPTER).await {
                    let _ = p.set_property("Alias", name).await;
                }
            }
        }
        BtCommand::Rename(path, name) => {
            if let Ok(p) = Proxy::new(conn, DEST, path, DEVICE).await {
                let _ = p.set_property("Alias", name).await;
            }
        }
        BtCommand::Trust(path, on) => {
            if let Ok(p) = Proxy::new(conn, DEST, path, DEVICE).await {
                let _ = p.set_property("Trusted", on).await;
            }
        }
        BtCommand::Forget(path) => {
            let (Some(a), Ok(dev)) = (adapter, OwnedObjectPath::try_from(path)) else {
                return;
            };
            if let Ok(p) = Proxy::new(conn, DEST, a.to_owned(), ADAPTER).await {
                if let Err(e) = p.call::<_, _, ()>("RemoveDevice", &(dev,)).await {
                    warn!("bt: RemoveDevice failed: {e}");
                }
            }
        }
        // The slow ones run beside the loop: a pairing waits on an answer that
        // arrives through this same command channel.
        BtCommand::Connect(path) => spawn_device_call(conn, events, known, path, &["Connect"]),
        BtCommand::Disconnect(path) => spawn_device_call(conn, events, known, path, &["Disconnect"]),
        BtCommand::Pair(path) => spawn_device_call(conn, events, known, path, &["Pair", "Connect"]),
        BtCommand::CancelPairing(path) => {
            if let Ok(p) = Proxy::new(conn, DEST, path, DEVICE).await {
                if let Err(e) = p.call::<_, _, ()>("CancelPairing", &()).await {
                    debug!("bt: CancelPairing: {e}");
                }
            }
        }
        BtCommand::PairAnswer { path, yes } => match known.take_pending_for(&path) {
            Some(tx) => {
                let _ = tx.send(yes);
            }
            None => debug!("bt: an answer about {path}, but no question about it is waiting"),
        },
        BtCommand::Audio(address) => {
            let events = events.clone();
            tokio::task::spawn_blocking(move || {
                let _ = events.send(BtEvent::Audio(read_audio(&address)));
            });
        }
        BtCommand::SoundQuality { address, high } => {
            let events = events.clone();
            tokio::task::spawn_blocking(move || {
                let a = read_audio(&address);
                if let Some(index) = if high { a.hq } else { a.calls } {
                    run_quiet(
                        "wpctl",
                        &["set-profile", &a.card_id.to_string(), &index.to_string()],
                    );
                    std::thread::sleep(Duration::from_millis(600));
                }
                let _ = events.send(BtEvent::Audio(read_audio(&address)));
            });
        }
        BtCommand::UseForSound(address) => {
            let events = events.clone();
            tokio::task::spawn_blocking(move || {
                if let Some(id) = read_audio(&address).sink_id {
                    run_quiet("wpctl", &["set-default", &id.to_string()]);
                }
                let _ = events.send(BtEvent::Audio(read_audio(&address)));
            });
        }
    }
}

/// Run `methods` on a device one after another, off the command loop, then
/// report how it went. A fresh pairing is also trusted, so the device
/// reconnects by itself next time — what "paired" means to a person.
fn spawn_device_call(
    conn: &Connection,
    events: &Sender<BtEvent>,
    known: &Arc<Known>,
    path: String,
    methods: &'static [&'static str],
) {
    let conn = conn.clone();
    let events = events.clone();
    let known = known.clone();
    let pairing = methods.first() == Some(&"Pair");
    if pairing {
        if let Ok(mut o) = known.ours.lock() {
            *o = Some(path.clone());
        }
    }
    tokio::spawn(async move {
        let mut ok = false;
        if let Ok(p) = Proxy::new(&conn, DEST, path.clone(), DEVICE).await {
            ok = true;
            for m in methods {
                match p.call::<_, _, ()>(*m, &()).await {
                    Ok(()) => {
                        if *m == "Pair" {
                            let _ = p.set_property("Trusted", true).await;
                            known.paired_now(&path);
                        }
                    }
                    // Pairing something already paired, or connecting a device
                    // with no profile to connect, is not a failure worth a word.
                    Err(e) if *m == "Connect" && methods.len() > 1 => {
                        debug!("bt: Connect after Pair: {e}");
                    }
                    Err(e) => {
                        warn!("bt: {m} on {path} failed: {e}");
                        ok = false;
                        break;
                    }
                }
            }
        }
        if pairing {
            if let Ok(mut o) = known.ours.lock() {
                o.take();
            }
        }
        let _ = events.send(BtEvent::Done { path, ok });
        if let Ok(objects) = managed(&conn).await {
            let _ = events.send(BtEvent::Snapshot(summarize(&objects)));
        }
    });
}

fn as_bool(props: &Props, key: &str) -> bool {
    props
        .get(key)
        .and_then(|v| v.downcast_ref::<bool>().ok())
        .unwrap_or(false)
}

fn as_string(props: &Props, key: &str) -> String {
    props
        .get(key)
        .and_then(|v| v.downcast_ref::<zbus::zvariant::Str>().ok())
        .map(|s| s.as_str().to_owned())
        .unwrap_or_default()
}

fn has_uuid(props: &Props, short: &str) -> bool {
    props
        .get("UUIDs")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .is_some_and(|l| l.iter().any(|u| u.starts_with(short)))
}

fn summarize(objects: &Managed) -> BtSnapshot {
    let mut out = BtSnapshot {
        reachable: true,
        ..BtSnapshot::default()
    };
    let adapter = adapter_path(objects);
    for (path, interfaces) in objects {
        if let Some(a) = interfaces.get(ADAPTER) {
            if adapter.as_deref() != Some(path.as_str()) {
                continue;
            }
            out.present = true;
            out.powered = as_bool(a, "Powered");
            out.discoverable = as_bool(a, "Discoverable");
            out.discovering = as_bool(a, "Discovering");
            out.alias = as_string(a, "Alias");
        }
        let Some(d) = interfaces.get(DEVICE) else {
            continue;
        };
        let address = as_string(d, "Address");
        let alias = as_string(d, "Alias");
        out.devices.push(BtDevice {
            path: path.to_string(),
            // A device that never said its name shows its address, which is
            // what BlueZ puts in the alias for it anyway.
            name: if alias.is_empty() {
                address.clone()
            } else {
                alias
            },
            address,
            icon: as_string(d, "Icon"),
            paired: as_bool(d, "Paired"),
            connected: as_bool(d, "Connected"),
            trusted: as_bool(d, "Trusted"),
            battery: interfaces
                .get(BATTERY)
                .and_then(|b| b.get("Percentage"))
                .and_then(|v| v.downcast_ref::<u8>().ok()),
            nearby: d.contains_key("RSSI"),
            audio: has_uuid(d, UUID_AUDIO_SINK)
                || has_uuid(d, UUID_HEADSET)
                || has_uuid(d, UUID_HANDSFREE),
            files: has_uuid(d, UUID_OBEX_PUSH),
        });
    }
    sort_devices(&mut out.devices);
    out
}

/// Connected first, then the rest of what is paired, then strangers — each by
/// name, so the list does not shuffle between two polls.
pub(crate) fn sort_devices(devices: &mut [BtDevice]) {
    devices.sort_by(|a, b| {
        let rank = |d: &BtDevice| (d.connected, d.paired);
        rank(b)
            .cmp(&rank(a))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.address.cmp(&b.address))
    });
}

fn run_quiet(bin: &str, args: &[&str]) {
    match Command::new(bin).args(args).output() {
        Ok(o) if o.status.success() => {}
        Ok(o) => warn!(
            "bt: {bin} {args:?}: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        ),
        Err(e) => warn!("bt: cannot run {bin}: {e}"),
    }
}

/// The device's sound side, read from `pw-dump`. Empty when PipeWire has no
/// card for it (not connected, not an audio device, or no `pw-dump`).
fn read_audio(address: &str) -> BtAudio {
    let dump = Command::new("pw-dump")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok());
    match dump {
        Some(v) => parse_audio(address, &v),
        None => BtAudio {
            address: address.to_owned(),
            ..BtAudio::default()
        },
    }
}

pub(crate) fn parse_audio(address: &str, dump: &serde_json::Value) -> BtAudio {
    let mut out = BtAudio {
        address: address.to_owned(),
        ..BtAudio::default()
    };
    let card = format!("bluez_card.{}", address.replace(':', "_"));
    let Some(objects) = dump.as_array() else {
        return out;
    };
    let prop = |o: &serde_json::Value, k: &str| o["info"]["props"][k].clone();
    let Some(dev) = objects
        .iter()
        .find(|o| prop(o, "device.name").as_str() == Some(card.as_str()))
    else {
        return out;
    };
    out.card_id = dev["id"].as_u64().unwrap_or(0) as u32;
    let active = dev["info"]["params"]["Profile"][0]["index"].as_u64();
    if let Some(profiles) = dev["info"]["params"]["EnumProfile"].as_array() {
        for p in profiles {
            let (Some(index), Some(name)) = (p["index"].as_u64(), p["name"].as_str()) else {
                continue;
            };
            if p["available"].as_str() == Some("no") {
                continue;
            }
            let is_hq = name.starts_with("a2dp-sink");
            let is_calls = name.starts_with("headset-head-unit");
            // PipeWire lists the best codec of each kind first.
            if is_hq && out.hq.is_none() {
                out.hq = Some(index as u32);
            }
            if is_calls && out.calls.is_none() {
                out.calls = Some(index as u32);
            }
            if Some(index) == active {
                out.high_quality = is_hq;
                out.codec = codec_of(p["description"].as_str().unwrap_or(""));
            }
        }
    }
    let mut sink_name = String::new();
    for o in objects {
        if prop(o, "device.id").as_u64() == Some(u64::from(out.card_id))
            && prop(o, "media.class").as_str() == Some("Audio/Sink")
        {
            // The output's own word for its codec, the same in every
            // language (the profile's description is translated — R10).
            if let Some(c) = prop(o, "api.bluez5.codec").as_str() {
                out.codec = codec_name(c);
            }
            out.sink_id = o["id"].as_u64().map(|n| n as u32);
            sink_name = prop(o, "node.name").as_str().unwrap_or("").to_owned();
        }
    }
    out.is_output = !sink_name.is_empty()
        && objects.iter().any(|o| {
            o["metadata"].as_array().is_some_and(|m| {
                m.iter().any(|e| {
                    e["key"].as_str() == Some("default.audio.sink")
                        && e["value"]["name"].as_str() == Some(sink_name.as_str())
                })
            })
        });
    out
}

/// PipeWire's codec id as people write it.
fn codec_name(id: &str) -> String {
    match id {
        "sbc" => "SBC".into(),
        "sbc_xq" => "SBC-XQ".into(),
        "aac" | "aac_eld" => "AAC".into(),
        "ldac" => "LDAC".into(),
        "aptx" => "aptX".into(),
        "aptx_hd" => "aptX HD".into(),
        "aptx_ll" | "aptx_ll_duplex" => "aptX Low Latency".into(),
        "faststream" | "faststream_duplex" => "FastStream".into(),
        "lc3" | "lc3plus_h3" => "LC3".into(),
        "msbc" => "mSBC".into(),
        "cvsd" => "CVSD".into(),
        "lc3_swb" => "LC3-SWB".into(),
        id if id.starts_with("opus") => "Opus".into(),
        id => id.to_uppercase(),
    }
}

/// "High Fidelity Playback (A2DP Sink, codec LDAC)" → "LDAC" (when the
/// output gives no codec of its own).
fn codec_of(description: &str) -> String {
    description
        .split("codec ")
        .nth(1)
        .map(|s| s.trim_end_matches(')').trim().to_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BT-1: the owner's answer goes only to the question about its device.
    #[test]
    fn an_answer_reaches_only_the_question_about_its_device() {
        let known = Known::default();
        let (tx, mut rx) = oneshot::channel();
        *known.pending.lock().unwrap() = Some(("/org/bluez/hci0/dev_A".into(), tx));
        // An answer about another device: nothing taken, A still waits.
        assert!(known.take_pending_for("/org/bluez/hci0/dev_B").is_none());
        assert!(known.pending.lock().unwrap().is_some());
        // A's answer reaches A.
        let tx = known.take_pending_for("/org/bluez/hci0/dev_A").expect("A's question");
        tx.send(true).unwrap();
        assert_eq!(rx.try_recv(), Ok(true));
        assert!(known.pending.lock().unwrap().is_none());
        // Nothing waiting: nothing taken.
        assert!(known.take_pending_for("/org/bluez/hci0/dev_A").is_none());
    }

    /// BT-1: BlueZ's Cancel names the device it ends; with nothing waiting it
    /// says nothing (the ask's own end already did).
    #[test]
    fn a_cancel_ends_the_question_about_its_device_once() {
        let mut lp: calloop::EventLoop<Vec<BtEvent>> = calloop::EventLoop::try_new().unwrap();
        let (events, inbox) = calloop::channel::channel();
        lp.handle()
            .insert_source(inbox, |e, _, got: &mut Vec<BtEvent>| {
                if let calloop::channel::Event::Msg(m) = e {
                    got.push(m);
                }
            })
            .unwrap();
        let agent = Agent { events, known: Arc::new(Known::default()) };
        let (tx, _rx) = oneshot::channel();
        *agent.known.pending.lock().unwrap() = Some(("/org/bluez/hci0/dev_A".into(), tx));
        agent.cancel();
        agent.cancel();
        let mut got = Vec::new();
        lp.dispatch(Some(Duration::ZERO), &mut got).unwrap();
        assert_eq!(got.len(), 1, "one end, and nothing from the second cancel: {got:?}");
        match &got[0] {
            BtEvent::PairEnd { path } => assert_eq!(path, "/org/bluez/hci0/dev_A"),
            other => panic!("expected A's end, got {other:?}"),
        }
    }

    #[test]
    fn the_list_reads_connected_then_paired_then_strangers() {
        let d = |name: &str, connected, paired| BtDevice {
            name: name.into(),
            connected,
            paired,
            ..BtDevice::default()
        };
        let mut v = vec![
            d("stranger", false, false),
            d("Zeta", false, true),
            d("mouse", true, true),
            d("alpha", false, true),
        ];
        sort_devices(&mut v);
        let order: Vec<&str> = v.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(order, ["mouse", "alpha", "Zeta", "stranger"]);
    }

    #[test]
    fn the_codec_is_the_output_s_own_word() {
        assert_eq!(codec_name("aac"), "AAC");
        assert_eq!(codec_name("sbc_xq"), "SBC-XQ");
        assert_eq!(codec_name("aptx_hd"), "aptX HD");
        assert_eq!(codec_name("opus_05"), "Opus");
        assert_eq!(codec_name("newthing"), "NEWTHING");
        // A Spanish session's profile text says "códec", not "codec".
        assert_eq!(codec_of("Reproducción de alta fidelidad (sumidero A2DP, códec AAC)"), "");
    }

    #[test]
    fn the_sound_side_is_read_from_the_pipewire_dump() {
        let dump = serde_json::json!([
            { "id": 70, "type": "PipeWire:Interface:Device",
              "info": { "props": { "device.name": "bluez_card.AC_80_0A_3E_11_D2" },
                "params": {
                  "EnumProfile": [
                    { "index": 0, "name": "off", "description": "Off" },
                    { "index": 1, "name": "a2dp-sink", "description": "High Fidelity Playback (A2DP Sink, codec LDAC)" },
                    { "index": 2, "name": "a2dp-sink-sbc", "description": "High Fidelity Playback (A2DP Sink, codec SBC)" },
                    { "index": 3, "name": "headset-head-unit", "description": "Headset Head Unit (HSP/HFP, codec mSBC)" }
                  ],
                  "Profile": [ { "index": 1, "name": "a2dp-sink" } ] } } },
            { "id": 91, "type": "PipeWire:Interface:Node",
              "info": { "props": { "device.id": 70, "media.class": "Audio/Sink",
                                   "node.name": "bluez_output.AC_80_0A_3E_11_D2.1" } } },
            { "id": 40, "type": "PipeWire:Interface:Metadata",
              "metadata": [ { "key": "default.audio.sink",
                              "value": { "name": "bluez_output.AC_80_0A_3E_11_D2.1" } } ] }
        ]);
        let a = parse_audio("AC:80:0A:3E:11:D2", &dump);
        assert!(a.can_switch() && a.has_sink());
        assert_eq!(
            (a.hq, a.calls),
            (Some(1), Some(3)),
            "the first of each kind"
        );
        assert!(a.high_quality);
        assert_eq!(a.codec, "LDAC");
        assert!(a.is_output);
        // A device PipeWire has no card for has no sound side at all.
        let none = parse_audio("00:00:00:00:00:00", &dump);
        assert!(!none.can_switch() && !none.has_sink() && none.codec.is_empty());
    }

    // ---- a private bus (`dbus-daemon` on PATH, else skipped), as charge_limit's tests.

    struct Bus {
        child: std::process::Child,
        address: String,
    }

    impl Bus {
        fn up() -> Option<Bus> {
            use std::io::{BufRead, BufReader};
            let config = std::env::temp_dir().join(format!("bt-bus-{}.conf", std::process::id()));
            std::fs::write(
                &config,
                "<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context=\"default\">\
                 <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/>\
                 </policy></busconfig>",
            )
            .ok()?;
            let mut child = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--nopidfile", "--print-address"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()?;
            let mut address = String::new();
            BufReader::new(child.stdout.take()?).read_line(&mut address).ok()?;
            Some(Bus { child, address: address.trim().to_owned() })
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// A computer with no Bluetooth: no bluetoothd, so each question about it
    /// ends the session and the worker starts another. Each one that ends must
    /// close its connection — the agent on it kept it open: one connection to
    /// the system bus more per question, until the dock ran out of files (the
    /// ASUS, 2026-12-16: 150 in an hour).
    #[test]
    fn a_session_that_ends_closes_its_connection() {
        let Some(bus) = Bus::up() else {
            eprintln!("no dbus-daemon on PATH: skipped");
            return;
        };
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let connect = || async {
                zbus::connection::Builder::address(bus.address.as_str())
                    .unwrap()
                    .build()
                    .await
                    .unwrap()
            };
            let watcher = connect().await;
            let dbus = zbus::fdo::DBusProxy::new(&watcher).await.unwrap();
            let before = dbus.list_names().await.unwrap().len();
            let (events, _seen) = calloop::channel::channel::<BtEvent>();
            let (tx, mut commands) = mpsc::unbounded_channel();
            for _ in 0..3 {
                // The page asks, and no BlueZ answers.
                tx.send(BtCommand::Watch(true)).unwrap();
                let mut watch = false;
                let ended = session_on(connect().await, &events, &mut commands, &mut watch).await;
                assert!(ended.is_err(), "no BlueZ on this bus: the session ends");
            }
            // (The bus lets a connection go once its socket is closed.)
            let mut after = 0;
            for _ in 0..40 {
                after = dbus.list_names().await.unwrap().len();
                if after == before {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert_eq!(after, before, "every session that ended closed its connection");
        });
    }

    /// The connection zbus hands a call is not an argument on the bus: the
    /// agent's methods keep the signatures BlueZ calls them with (a wrong one
    /// and pairing would fail with no word).
    #[test]
    fn the_agent_keeps_the_signatures_bluez_calls() {
        let Some(bus) = Bus::up() else {
            eprintln!("no dbus-daemon on PATH: skipped");
            return;
        };
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let connect = || async {
                zbus::connection::Builder::address(bus.address.as_str())
                    .unwrap()
                    .build()
                    .await
                    .unwrap()
            };
            let served = connect().await;
            let (events, _seen) = calloop::channel::channel::<BtEvent>();
            served
                .object_server()
                .at(AGENT_PATH, Agent { events, known: Arc::default() })
                .await
                .unwrap();
            let name = served.unique_name().unwrap().to_string();
            let asker = connect().await;
            let xml: String = Proxy::new(&asker, name.as_str(), AGENT_PATH, "org.freedesktop.DBus.Introspectable")
                .await
                .unwrap()
                .call("Introspect", &())
                .await
                .unwrap();
            let types = |method: &str| -> Vec<String> {
                let start = xml.find(&format!("<method name=\"{method}\">")).unwrap();
                let end = start + xml[start..].find("</method>").unwrap();
                xml[start..end]
                    .split("type=\"")
                    .skip(1)
                    .map(|s| s.split('"').next().unwrap_or("").to_owned())
                    .collect()
            };
            assert_eq!(types("RequestConfirmation"), ["o", "u"]);
            assert_eq!(types("RequestAuthorization"), ["o"]);
            assert_eq!(types("AuthorizeService"), ["o", "s"]);
        });
    }
}

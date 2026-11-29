//! AIRPODS — what Apple's headphones tell an Apple computer, told to Standard
//! (Max, 2026-11-29: "build or install all the drivers for the airpods…
//! things we could do to improve the airpods experience").
//!
//! AirPods (and Beats) speak Apple's accessory protocol, AAP, on a Bluetooth
//! L2CAP channel of its own (PSM 0x1001) beside the music and the calls. On
//! it they say each bud's and the case's battery, whether each bud is in an
//! ear or in the case, the noise control mode, and their settings; and they
//! take orders: the noise control mode, conversation awareness, personalized
//! volume, noise cancelling with one bud, how much noise Adaptive lets in.
//! No root: any user may open an L2CAP socket to a device BlueZ has
//! connected.
//!
//! - ONLY WHILE CONNECTED. A device gets a channel only while BlueZ says it
//!   is connected (`watch`, from the reach worker's list): a channel opened to
//!   a device that is not would PAGE it — the computer reaching AirPods that
//!   were put away, or that are someone's phone's. Opened `SETTLE` after the
//!   link came, out of the way of the music link's own setup (two asks at
//!   once dropped them, 2026-11-28 22:22); tried again a few times while the
//!   device stays connected. Closing it leaves the link alone: BlueZ sees no
//!   disconnect, so the reach worker's judging is never touched.
//! - TOLD, NOT ASKED. One thread a device, asleep in `poll` until the AirPods
//!   say something or the dock asks something (nothing at rest).
//! - CONVERSATION AWARENESS. With it on the AirPods let voices in when the
//!   wearer speaks and tell the computer how far to lower the sound (a level,
//!   1 = speaking … 8/9 = normal); the computer does the lowering. Done here
//!   on the default output when it is these AirPods, and put back exactly.
//!
//! The protocol's facts are LibrePods' (librepods-org/librepods, its docs/
//! notes); checked on Max's AirPods Pro 2 (USB-C, A3047) on 2026-11-29. The
//! code is ours.

use std::collections::HashMap;
use std::io;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

/// AAP's L2CAP channel.
const PSM: u16 = 0x1001;
const BTPROTO_L2CAP: libc::c_int = 0;
/// The music link comes ~1.4 s after the device connects.
const SETTLE: Duration = Duration::from_secs(2);
/// Waits between tries while the device stays connected.
const RETRY: [u64; 5] = [2, 3, 5, 8, 13];
/// After a channel that ended badly: long enough for BlueZ to say the device
/// left (a try before that would page it back).
const AFTER_END: Duration = Duration::from_secs(6);
/// A connect that hangs (a device out of range) gives up after this.
const CONNECT_WITHIN: Duration = Duration::from_secs(5);

/// "Hello": nothing is answered before it.
const HANDSHAKE: [u8; 16] = [0x00, 0x00, 0x04, 0x00, 0x01, 0x00, 0x02, 0x00, 0, 0, 0, 0, 0, 0, 0, 0];
/// The host's features: conversation awareness while sound plays, Adaptive.
const FEATURES: [u8; 14] = [0x04, 0x00, 0x04, 0x00, 0x4d, 0x00, 0xff, 0x00, 0, 0, 0, 0, 0, 0];
/// "Tell me everything": battery, ears, modes, settings.
const NOTIFY: [u8; 10] = [0x04, 0x00, 0x04, 0x00, 0x0f, 0x00, 0xff, 0xff, 0xff, 0xff];

const OP_BATTERY: u16 = 0x04;
const OP_EARS: u16 = 0x06;
const OP_CONTROL: u16 = 0x09;
const OP_INFO: u16 = 0x1d;
const OP_SPEAKING: u16 = 0x4b;

/// The settings a control packet carries (`04 00 04 00 09 00 <id> <value> 00 00 00`).
pub(crate) const NOISE: u8 = 0x0d;
pub(crate) const CONVERSATION: u8 = 0x28;
pub(crate) const PERSONAL_VOLUME: u8 = 0x26;
pub(crate) const ONE_BUD: u8 = 0x1b;
pub(crate) const ADAPTIVE_LEVEL: u8 = 0x2e;

/// The noise control mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Noise {
    Off,
    Cancel,
    Transparency,
    Adaptive,
}

impl Noise {
    pub(crate) const ALL: [Noise; 4] = [Noise::Off, Noise::Cancel, Noise::Transparency, Noise::Adaptive];

    pub(crate) fn byte(self) -> u8 {
        match self {
            Noise::Off => 1,
            Noise::Cancel => 2,
            Noise::Transparency => 3,
            Noise::Adaptive => 4,
        }
    }

    fn of(b: u8) -> Option<Noise> {
        Noise::ALL.into_iter().find(|n| n.byte() == b)
    }

    /// Its name, in English (`tr` it where it is drawn).
    pub(crate) fn words(self) -> &'static str {
        match self {
            Noise::Off => "Off",
            Noise::Cancel => "Noise cancelling",
            Noise::Transparency => "Transparency",
            Noise::Adaptive => "Adaptive",
        }
    }
}

/// Where a bud is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ear {
    In,
    Out,
    Case,
}

/// A battery: its level (0–100) and whether it charges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Charge {
    pub(crate) level: u8,
    pub(crate) charging: bool,
}

/// What a pair of AirPods has told.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Pods {
    pub(crate) name: String,
    pub(crate) model: String,
    pub(crate) firmware: String,
    pub(crate) left: Option<Charge>,
    pub(crate) right: Option<Charge>,
    pub(crate) case: Option<Charge>,
    /// The bud that carries the link (the battery report names it first).
    pub(crate) right_primary: Option<bool>,
    pub(crate) primary_ear: Option<Ear>,
    pub(crate) secondary_ear: Option<Ear>,
    pub(crate) noise: Option<Noise>,
    pub(crate) conversation: Option<bool>,
    pub(crate) personal_volume: Option<bool>,
    pub(crate) one_bud: Option<bool>,
    /// How much noise Adaptive takes out (0 lets the most in … 100).
    pub(crate) adaptive_level: Option<u8>,
    /// Conversation awareness's level (1 speaking … 8/9 normal).
    pub(crate) speaking: Option<u8>,
}

impl Pods {
    /// Where the left (or right) bud is.
    pub(crate) fn ear(&self, right: bool) -> Option<Ear> {
        let primary = self.right_primary?;
        if primary == right {
            self.primary_ear
        } else {
            self.secondary_ear
        }
    }

    /// A switch's state by its control id.
    pub(crate) fn switch(&self, id: u8) -> Option<bool> {
        match id {
            CONVERSATION => self.conversation,
            PERSONAL_VOLUME => self.personal_volume,
            ONE_BUD => self.one_bud,
            _ => None,
        }
    }

    /// What a control packet (sent or told) changes. Whether it did.
    pub(crate) fn set(&mut self, id: u8, v: u8) -> bool {
        let on = match v {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        };
        let before = self.clone();
        match id {
            NOISE => self.noise = Noise::of(v).or(self.noise),
            CONVERSATION => self.conversation = on.or(self.conversation),
            PERSONAL_VOLUME => self.personal_volume = on.or(self.personal_volume),
            ONE_BUD => self.one_bud = on.or(self.one_bud),
            ADAPTIVE_LEVEL if v <= 100 => self.adaptive_level = Some(v),
            _ => {}
        }
        *self != before
    }
}

/// A control's name, for the log.
fn control_name(id: u8) -> &'static str {
    match id {
        NOISE => "noise control (1 off, 2 cancelling, 3 transparency, 4 adaptive)",
        CONVERSATION => "conversation awareness (1 on, 2 off)",
        PERSONAL_VOLUME => "personalized volume (1 on, 2 off)",
        ONE_BUD => "one-bud noise cancelling (1 on, 2 off)",
        ADAPTIVE_LEVEL => "adaptive strength",
        _ => "another setting",
    }
}

/// A control packet.
pub(crate) fn control(id: u8, v: u8) -> [u8; 11] {
    [0x04, 0x00, 0x04, 0x00, 0x09, 0x00, id, v, 0, 0, 0]
}

fn ear_of(b: u8) -> Option<Ear> {
    match b {
        0 => Some(Ear::In),
        1 => Some(Ear::Out),
        2 => Some(Ear::Case),
        _ => None,
    }
}

/// One packet from the AirPods into what they have told. Whether anything
/// changed.
pub(crate) fn read_packet(p: &[u8], pods: &mut Pods) -> bool {
    if p.len() < 6 || p[..4] != [0x04, 0x00, 0x04, 0x00] {
        return false;
    }
    let op = u16::from_le_bytes([p[4], p[5]]);
    let before = pods.clone();
    match op {
        OP_BATTERY if p.len() >= 7 => {
            let count = usize::from(p[6]);
            let mut first_bud = None;
            for i in 0..count {
                let Some(e) = p.get(7 + 5 * i..12 + 5 * i) else { break };
                let (part, level, status) = (e[0], e[2], e[3]);
                // 4: that part is not there (a bud out of reach).
                let charge = (status != 4 && level <= 100).then_some(Charge { level, charging: status == 1 });
                match part {
                    0x02 => {
                        pods.right = charge;
                        first_bud.get_or_insert(true);
                    }
                    0x04 => {
                        pods.left = charge;
                        first_bud.get_or_insert(false);
                    }
                    0x08 => pods.case = charge,
                    _ => {}
                }
            }
            if first_bud.is_some() {
                pods.right_primary = first_bud;
            }
        }
        OP_EARS if p.len() >= 8 => {
            pods.primary_ear = ear_of(p[6]);
            pods.secondary_ear = ear_of(p[7]);
        }
        OP_CONTROL if p.len() >= 8 => {
            pods.set(p[6], p[7]);
        }
        OP_SPEAKING if p.len() >= 10 => pods.speaking = Some(p[9]),
        OP_INFO => {
            // Strings ended by a 0, after a few bytes that are not text:
            // name, model, maker, serial (never kept), firmware…
            let words: Vec<&str> = p[6..]
                .split(|b| *b == 0)
                .filter_map(|s| std::str::from_utf8(s).ok())
                .filter(|s| !s.is_empty() && s.chars().all(|c| !c.is_control()))
                .collect();
            if let [name, model, _maker, _serial, firmware, ..] = words.as_slice() {
                pods.name = (*name).to_owned();
                pods.model = (*model).to_owned();
                pods.firmware = (*firmware).to_owned();
            }
        }
        _ => {}
    }
    *pods != before
}

/// Whether a BlueZ device is Apple's (its Modalias's vendor: 004C over
/// Bluetooth, 05AC over USB).
pub(crate) fn is_apple(modalias: &str) -> bool {
    let m = modalias.to_ascii_lowercase();
    m.starts_with("bluetooth:v004c") || m.starts_with("usb:v05ac")
}

// --- the channel ---------------------------------------------------------------

#[repr(C)]
struct SockaddrL2 {
    family: libc::sa_family_t,
    psm: u16,
    bdaddr: [u8; 6],
    cid: u16,
    bdaddr_type: u8,
}

/// "38:C4:3A:49:7B:19" → its six bytes, as BlueZ keeps them (backwards).
fn bdaddr(address: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = address.split(':').filter_map(|h| u8::from_str_radix(h, 16).ok()).collect();
    let mut b: [u8; 6] = parts.try_into().ok()?;
    b.reverse();
    Some(b)
}

fn open(address: &str) -> io::Result<OwnedFd> {
    let Some(addr) = bdaddr(address) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not an address"));
    };
    // SAFETY: plain socket calls on a descriptor this function owns; the
    // address struct is laid out as the kernel's sockaddr_l2.
    unsafe {
        let fd = libc::socket(libc::AF_BLUETOOTH, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, BTPROTO_L2CAP);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        // (L2CAP's connect waits as long as the send timeout says.)
        let tv = libc::timeval { tv_sec: CONNECT_WITHIN.as_secs() as libc::time_t, tv_usec: 0 };
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_SNDTIMEO,
            std::ptr::addr_of!(tv).cast(),
            std::mem::size_of::<libc::timeval>() as libc::socklen_t,
        );
        let sa = SockaddrL2 { family: libc::AF_BLUETOOTH as libc::sa_family_t, psm: PSM.to_le(), bdaddr: addr, cid: 0, bdaddr_type: 0 };
        let r = libc::connect(fd.as_raw_fd(), std::ptr::addr_of!(sa).cast(), std::mem::size_of::<SockaddrL2>() as libc::socklen_t);
        if r < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(fd)
    }
}

fn send(fd: &OwnedFd, p: &[u8]) -> io::Result<()> {
    // SAFETY: a write of `p` to a socket this thread owns.
    let n = unsafe { libc::send(fd.as_raw_fd(), p.as_ptr().cast(), p.len(), libc::MSG_NOSIGNAL) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn recv(fd: &OwnedFd, buf: &mut [u8]) -> io::Result<usize> {
    // SAFETY: a read into `buf` from a socket this thread owns.
    let n = unsafe { libc::recv(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
    match n {
        n if n < 0 => Err(io::Error::last_os_error()),
        0 => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the AirPods closed it")),
        n => Ok(n as usize),
    }
}

/// Sleeps until the socket (if any) or the wake line has something, or
/// `wait` passes. (socket readable, wake readable)
fn wait_on(sock: Option<&OwnedFd>, wake: &UnixStream, wait: Option<Duration>) -> (bool, bool) {
    let mut fds = vec![libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
    if let Some(s) = sock {
        fds.push(libc::pollfd { fd: s.as_raw_fd(), events: libc::POLLIN, revents: 0 });
    }
    let ms = wait.map_or(-1, |d| d.as_millis().min(i32::MAX as u128) as i32);
    // SAFETY: `fds` lives across the call and its length is passed.
    let r = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
    if r <= 0 {
        return (false, false);
    }
    let woke = fds[0].revents != 0;
    let sock_ready = fds.get(1).is_some_and(|f| f.revents != 0);
    (sock_ready, woke)
}

// --- the dock's side -------------------------------------------------------------

enum Ask {
    Control(u8, u8),
}

struct Device {
    tx: mpsc::Sender<Ask>,
    wake: UnixStream,
    alive: Arc<AtomicBool>,
}

impl Device {
    fn poke(&mut self) {
        let _ = self.wake.write_all(&[1]);
    }
}

/// The AirPods the dock talks to, by address.
pub(crate) struct PodsHandle {
    devices: HashMap<String, Device>,
    pub(crate) shared: Arc<Mutex<HashMap<String, Pods>>>,
    changed: calloop::channel::Sender<()>,
}

impl PodsHandle {
    pub(crate) fn new(changed: calloop::channel::Sender<()>) -> PodsHandle {
        PodsHandle { devices: HashMap::new(), shared: Arc::default(), changed }
    }

    /// The Apple headphones BlueZ has connected now (addresses): a channel
    /// each, and none to anything else.
    pub(crate) fn watch(&mut self, connected: &[String]) {
        let gone: Vec<String> = self.devices.keys().filter(|a| !connected.contains(a)).cloned().collect();
        for a in gone {
            if let Some(mut d) = self.devices.remove(&a) {
                d.alive.store(false, Ordering::SeqCst);
                d.poke();
            }
            if let Ok(mut s) = self.shared.lock() {
                s.remove(&a);
            }
            let _ = self.changed.send(());
        }
        for a in connected {
            if self.devices.contains_key(a) {
                continue;
            }
            let Ok((wake_tx, wake_rx)) = UnixStream::pair() else { continue };
            let (tx, rx) = mpsc::channel();
            let alive = Arc::new(AtomicBool::new(true));
            let (address, shared, changed, flag) = (a.clone(), self.shared.clone(), self.changed.clone(), alive.clone());
            let spawned = std::thread::Builder::new()
                .name("airpods".into())
                .spawn(move || run(&address, &rx, wake_rx, &flag, &shared, &changed));
            match spawned {
                Ok(_) => {
                    self.devices.insert(a.clone(), Device { tx, wake: wake_tx, alive });
                }
                Err(e) => warn!("airpods: no thread for {a}: {e}"),
            }
        }
    }

    /// What one pair has told (None: no channel to it yet).
    pub(crate) fn pods(&self, address: &str) -> Option<Pods> {
        self.shared.lock().ok()?.get(address).cloned()
    }

    /// Sets one of its settings, taken as done: the AirPods apply what they
    /// are sent but echo only a noise control mode (checked 2026-11-29: a
    /// switch flipped here was in their next full report, never echoed).
    /// What they say later — a stem's press, a mode refused with the buds in
    /// the case — puts the truth back.
    pub(crate) fn set(&mut self, address: &str, id: u8, v: u8) {
        if let Ok(mut s) = self.shared.lock() {
            if let Some(p) = s.get_mut(address) {
                p.set(id, v);
            }
        }
        if let Some(d) = self.devices.get_mut(address) {
            info!("airpods: {address} set {id:#04x} = {v}");
            let _ = d.tx.send(Ask::Control(id, v));
            d.poke();
        }
        let _ = self.changed.send(());
    }
}

fn run(
    address: &str,
    rx: &mpsc::Receiver<Ask>,
    mut wake: UnixStream,
    alive: &AtomicBool,
    shared: &Mutex<HashMap<String, Pods>>,
    changed: &calloop::channel::Sender<()>,
) {
    let _ = wake.set_nonblocking(true);
    let mut duck = Duck::default();
    // Where the sound went when both buds went into the case (to bring it back).
    let moved: Arc<Mutex<Option<Moved>>> = Arc::default();
    // The waits before each try: `SETTLE` (`AFTER_END` after a channel that
    // ended badly), then `RETRY`.
    let mut tries = 0usize;
    let mut ended_badly = false;
    loop {
        let wait = match tries {
            0 if ended_badly => AFTER_END,
            0 => SETTLE,
            n => match RETRY.get(n - 1) {
                Some(s) => Duration::from_secs(*s),
                None => {
                    info!("airpods: {address}: no channel after every try; until it connects again");
                    return;
                }
            },
        };
        tries += 1;
        // Wait, waking only to give up (the device went away).
        let until = Instant::now() + wait;
        while alive.load(Ordering::SeqCst) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let (_, woke) = wait_on(None, &wake, Some(left));
            if woke {
                drain(&mut wake);
                while rx.try_recv().is_ok() {}
            }
        }
        if !alive.load(Ordering::SeqCst) {
            return;
        }
        let sock = match open(address) {
            Ok(s) => s,
            Err(e) => {
                debug!("airpods: {address}: no channel yet ({e})");
                continue;
            }
        };
        info!("airpods: {address}: channel open");
        let ended = session(address, &sock, rx, &mut wake, alive, shared, changed, &mut duck, &moved);
        duck.restore();
        if let Ok(mut s) = shared.lock() {
            s.remove(address);
        }
        let _ = changed.send(());
        match ended {
            Ok(()) => return,
            Err(e) => {
                info!("airpods: {address}: channel ended ({e})");
                // Tried again from the start while it stays connected.
                tries = 0;
                ended_badly = true;
            }
        }
    }
}

fn drain(wake: &mut UnixStream) {
    let mut b = [0u8; 64];
    while matches!(wake.read(&mut b), Ok(n) if n > 0) {}
}

#[allow(clippy::too_many_arguments)]
fn session(
    address: &str,
    sock: &OwnedFd,
    rx: &mpsc::Receiver<Ask>,
    wake: &mut UnixStream,
    alive: &AtomicBool,
    shared: &Mutex<HashMap<String, Pods>>,
    changed: &calloop::channel::Sender<()>,
    duck: &mut Duck,
    moved: &Arc<Mutex<Option<Moved>>>,
) -> io::Result<()> {
    send(sock, &HANDSHAKE)?;
    send(sock, &FEATURES)?;
    send(sock, &NOTIFY)?;
    let mut pods = Pods::default();
    let mut buf = [0u8; 4096];
    // The last value the AirPods themselves said for each setting (the log
    // says each once: they repeat the noise mode many times a second).
    let mut heard: HashMap<u8, u8> = HashMap::new();
    // "None in an ear, one in the case" waiting out `AWAY_HOLD`.
    let mut away_at: Option<Instant> = None;
    loop {
        let (readable, woke) = wait_on(Some(sock), wake, away_at.map(|t| t.saturating_duration_since(Instant::now())));
        if away_at.is_some_and(|t| t <= Instant::now()) {
            away_at = None;
            duck.restore();
            follow_ears(address, Route::Away, moved);
        }
        if woke {
            drain(wake);
            if !alive.load(Ordering::SeqCst) {
                return Ok(());
            }
            loop {
                match rx.try_recv() {
                    Ok(Ask::Control(id, v)) => {
                        send(sock, &control(id, v))?;
                        pods.set(id, v);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                }
            }
        }
        if readable {
            let n = recv(sock, &mut buf)?;
            let was_speaking = pods.speaking;
            let p = &buf[..n];
            let before = pods.clone();
            // A setting the AirPods confirm, or that was set on them (a stem's
            // long press): said in the log once.
            if p.len() >= 8 && p[..6] == [0x04, 0x00, 0x04, 0x00, 0x09, 0x00] && heard.insert(p[6], p[7]) != Some(p[7]) {
                info!("airpods: {address} says {} = {}", control_name(p[6]), p[7]);
            }
            if read_packet(p, &mut pods) {
                if (before.left, before.right, before.case) != (pods.left, pods.right, pods.case) && before.left.is_none() && before.right.is_none() {
                    info!("airpods: {address} battery left {:?} right {:?} case {:?}", pods.left, pods.right, pods.case);
                }
                if pods.speaking != was_speaking {
                    if let Some(level) = pods.speaking {
                        duck.follow(address, level, pods.conversation == Some(true));
                    }
                }
                let ears = (pods.primary_ear, pods.secondary_ear);
                let were = (before.primary_ear, before.secondary_ear);
                if ears != were {
                    info!("airpods: {address} ears left {:?} right {:?}", pods.ear(false), pods.ear(true));
                    match route(were, ears) {
                        Route::Away => {
                            away_at = None;
                            duck.restore();
                            follow_ears(address, Route::Away, moved);
                        }
                        Route::AwaySoon => away_at = Some(Instant::now() + AWAY_HOLD),
                        Route::Back => {
                            away_at = None;
                            follow_ears(address, Route::Back, moved);
                        }
                        Route::Stay => {
                            // (Back in an ear, or out of the case into a hand:
                            // nothing is being put away any more.)
                            if !putting_away(ears) {
                                away_at = None;
                            }
                        }
                    }
                }
                if let Ok(mut s) = shared.lock() {
                    s.insert(address.to_owned(), pods.clone());
                }
                let _ = changed.send(());
            }
        }
    }
}

// --- the ears move the sound ---------------------------------------------------------
//
// With the case's lid open the AirPods stay connected, so the sound went on
// into the case until the lid closed (Max, 2026-11-29: "it takes too much
// time to change… when i put them on the case"). The ears say it at once:
// both buds in the case → the sound goes where WirePlumber would send it if
// they left (the newest output of its history still there); a bud in an ear
// again, while the sound is still where it was sent → back to the AirPods.
// Out of the ears but not in the case (in a hand) moves nothing: the music
// never jumps to the speakers while someone is being talked to.

/// What a change of the ears asks of the sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// Both in the case: move the sound now.
    Away,
    /// None in an ear and one in the case (put away, the other in a hand):
    /// move it if no bud is back in an ear within `AWAY_HOLD`.
    AwaySoon,
    Back,
    Stay,
}

/// How long "none in an ear, one in the case" must last before the sound
/// moves (a single bud taken out to be settled again comes back within it).
const AWAY_HOLD: Duration = Duration::from_millis(600);

type Ears = (Option<Ear>, Option<Ear>);

/// Both buds in the case (or one in it and the other not there at all).
fn cased(e: Ears) -> bool {
    matches!(e, (Some(Ear::Case), Some(Ear::Case)) | (Some(Ear::Case), None) | (None, Some(Ear::Case)))
}

fn worn(e: Ears) -> bool {
    e.0 == Some(Ear::In) || e.1 == Some(Ear::In)
}

/// No bud in an ear and at least one in the case: being put away.
fn putting_away(e: Ears) -> bool {
    !worn(e) && (e.0 == Some(Ear::Case) || e.1 == Some(Ear::Case))
}

pub(crate) fn route(were: Ears, now: Ears) -> Route {
    if cased(now) && !cased(were) {
        Route::Away
    } else if putting_away(now) && !putting_away(were) {
        Route::AwaySoon
    } else if worn(now) && !worn(were) {
        Route::Back
    } else {
        Route::Stay
    }
}

/// The AirPods' output node and where the sound was sent from it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Moved {
    pods: String,
    to: String,
}

/// Does what the ears asked, on a thread of its own (the switch waits for the
/// new output and, with Pause on switch, half a second more).
fn follow_ears(address: &str, r: Route, moved: &Arc<Mutex<Option<Moved>>>) {
    let prefix = format!("bluez_output.{}", address.replace(':', "_"));
    let moved = moved.clone();
    let _ = std::thread::Builder::new().name("airpods-route".into()).spawn(move || match r {
        Route::Away => {
            let Some(now) = default_sink_name().filter(|n| n.starts_with(&prefix)) else { return };
            let sinks = sinks();
            let Some((id, to)) = fallback(&history(), &sinks, &prefix) else { return };
            let to_name = to.clone();
            if crate::switch_pause::around("the AirPods put in the case", || set_default(id), || default_sink_name().as_deref() == Some(to_name.as_str())) {
                if let Ok(mut m) = moved.lock() {
                    *m = Some(Moved { pods: now, to });
                }
            }
        }
        Route::Back => {
            let Some(m) = moved.lock().ok().and_then(|mut m| m.take()) else { return };
            // (The owner chose another output meanwhile: theirs stands.)
            if default_sink_name().as_deref() != Some(m.to.as_str()) {
                return;
            }
            let Some(id) = sinks().into_iter().find(|(_, n)| *n == m.pods).map(|(id, _)| id) else { return };
            crate::switch_pause::around("an AirPod in an ear", || set_default(id), || default_sink_name().as_deref() == Some(m.pods.as_str()));
        }
        Route::AwaySoon | Route::Stay => {}
    });
}

/// WirePlumber's history of chosen outputs, newest first
/// (`default.configured.audio.sink.N` in its default-nodes state file).
fn history() -> Vec<String> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let state = std::env::var_os("XDG_STATE_HOME").map_or_else(|| home.join(".local/state"), std::path::PathBuf::from);
    std::fs::read_to_string(state.join("wireplumber/default-nodes")).map(|s| parse_history(&s)).unwrap_or_default()
}

fn parse_history(s: &str) -> Vec<String> {
    let mut v: Vec<(u32, String)> = s
        .lines()
        .filter_map(|l| {
            let (k, name) = l.split_once('=')?;
            let n = k.strip_prefix("default.configured.audio.sink.")?.parse().ok()?;
            Some((n, name.trim().to_owned()))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, n)| n).collect()
}

/// Where the sound goes from the AirPods: the newest output of the history
/// that is there now (not the AirPods, not a two-at-once node); else the
/// computer's own speakers; else any other.
fn fallback(history: &[String], sinks: &[(u32, String)], skip: &str) -> Option<(u32, String)> {
    let ok = |n: &str| !n.starts_with(skip) && n != "golem_both";
    history
        .iter()
        .filter(|n| ok(n))
        .find_map(|h| sinks.iter().find(|(_, n)| n == h).cloned())
        .or_else(|| sinks.iter().find(|(_, n)| ok(n) && n.contains("Speaker")).cloned())
        .or_else(|| sinks.iter().find(|(_, n)| ok(n)).cloned())
}

/// The audio outputs there now: (id, node name), from `pw-dump`.
fn sinks() -> Vec<(u32, String)> {
    let Ok(out) = Command::new("pw-dump").output() else { return Vec::new() };
    sinks_in(&String::from_utf8_lossy(&out.stdout))
}

fn sinks_in(dump: &str) -> Vec<(u32, String)> {
    let Ok(serde_json::Value::Array(objs)) = serde_json::from_str::<serde_json::Value>(dump) else { return Vec::new() };
    objs.iter()
        .filter(|o| o["type"] == "PipeWire:Interface:Node" && o["info"]["props"]["media.class"] == "Audio/Sink")
        .filter_map(|o| Some((u32::try_from(o["id"].as_u64()?).ok()?, o["info"]["props"]["node.name"].as_str()?.to_owned())))
        .collect()
}

fn default_sink_name() -> Option<String> {
    let s = wpctl(&["inspect", "@DEFAULT_AUDIO_SINK@"])?;
    s.lines().find(|l| l.contains("node.name")).and_then(|l| l.split('"').nth(1)).map(str::to_owned)
}

fn set_default(id: u32) -> bool {
    wpctl(&["set-default", &id.to_string()]).is_some()
}

// --- conversation awareness: the computer lowers the sound -------------------------

/// The volume the default output had before the wearer spoke (put back
/// exactly), while it is lowered.
#[derive(Default)]
struct Duck {
    was: Option<f32>,
}

/// How much of the sound plays at a level the AirPods give (1–2 speaking,
/// 3–7 coming back, 8–9 normal).
fn duck_share(level: u8) -> f32 {
    match level {
        0..=2 => 0.25,
        3..=7 => 0.25 + 0.75 * f32::from(level - 2) / 6.0,
        _ => 1.0,
    }
}

impl Duck {
    fn follow(&mut self, address: &str, level: u8, on: bool) {
        let share = duck_share(level);
        if share >= 1.0 || !on {
            self.restore();
            return;
        }
        if self.was.is_none() {
            // Only when these AirPods are what plays (never a speaker's volume).
            let node = format!("bluez_output.{}", address.replace(':', "_"));
            if !default_sink_is(&node) {
                return;
            }
            self.was = sink_volume();
            if let Some(v) = self.was {
                info!("airpods: the wearer speaks; the sound lowered from {v:.2}");
            }
        }
        if let Some(v) = self.was {
            set_sink_volume(v * share);
        }
    }

    fn restore(&mut self) {
        if let Some(v) = self.was.take() {
            info!("airpods: the sound back to {v:.2}");
            set_sink_volume(v);
        }
    }
}

fn wpctl(args: &[&str]) -> Option<String> {
    let out = Command::new("wpctl").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn default_sink_is(node: &str) -> bool {
    wpctl(&["inspect", "@DEFAULT_AUDIO_SINK@"]).is_some_and(|s| s.lines().any(|l| l.contains("node.name") && l.contains(node)))
}

/// "Volume: 0.45" (maybe "[MUTED]" after).
fn sink_volume() -> Option<f32> {
    wpctl(&["get-volume", "@DEFAULT_AUDIO_SINK@"])?.split_whitespace().nth(1)?.parse().ok()
}

fn set_sink_volume(v: f32) {
    // (No locale: es_* decimal commas are not what wpctl reads.)
    let _ = wpctl(&["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{:.3}", v.clamp(0.0, 1.5))]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace().map(|h| u8::from_str_radix(h, 16).unwrap()).collect()
    }

    // Max's AirPods Pro 2 in their case, 2026-11-29 01:5x, as they said it.
    #[test]
    fn real_packets_read() {
        let mut p = Pods::default();
        assert!(read_packet(&hex("04 00 04 00 09 00 0d 03 00 00 00"), &mut p));
        assert_eq!(p.noise, Some(Noise::Transparency));
        assert!(read_packet(&hex("04 00 04 00 09 00 28 01 00 00 00"), &mut p));
        assert_eq!(p.conversation, Some(true));
        read_packet(&hex("04 00 04 00 09 00 26 01 00 00 00"), &mut p);
        read_packet(&hex("04 00 04 00 09 00 1b 02 00 00 00"), &mut p);
        read_packet(&hex("04 00 04 00 09 00 2e 32 00 00 00"), &mut p);
        assert_eq!((p.personal_volume, p.one_bud, p.adaptive_level), (Some(true), Some(false), Some(50)));
        assert!(read_packet(&hex("04 00 04 00 04 00 03 02 01 64 01 01 04 01 64 01 01 08 01 64 02 01"), &mut p));
        assert_eq!(p.right, Some(Charge { level: 100, charging: true }));
        assert_eq!(p.left, Some(Charge { level: 100, charging: true }));
        assert_eq!(p.case, Some(Charge { level: 100, charging: false }));
        assert!(read_packet(&hex("04 00 04 00 06 00 02 02"), &mut p));
        assert_eq!((p.ear(false), p.ear(true)), (Some(Ear::Case), Some(Ear::Case)));
        // Things it says that mean nothing to us change nothing.
        assert!(!read_packet(&hex("04 00 04 00 4e 00 02 00 00 00 00 00 00 00"), &mut p));
        assert!(!read_packet(&hex("01 00 04 00 00 00 01 00 03 00 00 00 00 00 00 00 00 00"), &mut p));
    }

    #[test]
    fn the_info_packet_gives_name_model_firmware_not_the_serial() {
        // LibrePods' example (someone else's AirPods Pro).
        let p = hex("04 00 04 00 1d 00 02 d5 00 04 00 41 69 72 50 6f 64 73 20 50 72 6f 00 41 33 30 34 38 00 41 70 70 6c 65 20 49 6e 63 2e 00 51 58 4e 52 48 48 59 58 50 36 00 36 31 2e 31 38 36 38 00 36 31 2e 31 38 36 38 00");
        let mut pods = Pods::default();
        assert!(read_packet(&p, &mut pods));
        assert_eq!((pods.name.as_str(), pods.model.as_str(), pods.firmware.as_str()), ("AirPods Pro", "A3048", "61.1868"));
        assert!(!format!("{pods:?}").contains("QXNRHHYXP6"));
    }

    #[test]
    fn a_bud_out_of_reach_has_no_battery_and_the_first_bud_is_the_primary() {
        let mut p = Pods::default();
        read_packet(&hex("04 00 04 00 04 00 02 04 01 37 02 01 02 01 00 04 01"), &mut p);
        assert_eq!(p.left, Some(Charge { level: 55, charging: false }));
        assert_eq!(p.right, None);
        read_packet(&hex("04 00 04 00 06 00 00 01"), &mut p);
        assert_eq!((p.ear(false), p.ear(true)), (Some(Ear::In), Some(Ear::Out)));
    }

    #[test]
    fn speaking_and_controls() {
        let mut p = Pods::default();
        assert!(read_packet(&hex("04 00 04 00 4b 00 02 00 01 02"), &mut p));
        assert_eq!(p.speaking, Some(2));
        assert_eq!(control(NOISE, Noise::Cancel.byte()), [4, 0, 4, 0, 9, 0, 0x0d, 2, 0, 0, 0]);
        assert!(p.set(ADAPTIVE_LEVEL, 80));
        assert!(!p.set(ADAPTIVE_LEVEL, 180));
        assert_eq!(p.adaptive_level, Some(80));
    }

    #[test]
    fn the_ears_move_the_sound_only_from_the_ears_to_the_case_and_back() {
        use Ear::{Case, In, Out};
        assert_eq!(route((Some(In), Some(In)), (Some(Case), Some(In))), Route::Stay);
        assert_eq!(route((Some(Case), Some(In)), (Some(Case), Some(Case))), Route::Away);
        assert_eq!(route((Some(In), Some(Out)), (Some(Case), None)), Route::Away);
        // One in the case, the other taken out of the ear: soon (after the hold).
        assert_eq!(route((Some(In), Some(Case)), (Some(Out), Some(Case))), Route::AwaySoon);
        assert_eq!(route((Some(Out), Some(In)), (Some(Out), Some(Case))), Route::AwaySoon);
        // …and the second one into the case after it: now.
        assert_eq!(route((Some(Out), Some(Case)), (Some(Case), Some(Case))), Route::Away);
        assert_eq!(route((Some(Case), Some(Case)), (Some(Case), Some(Case))), Route::Stay);
        assert_eq!(route((Some(Case), Some(Case)), (Some(Out), Some(Case))), Route::Stay);
        assert_eq!(route((Some(Out), Some(Case)), (Some(Out), Some(Case))), Route::Stay);
        assert_eq!(route((Some(Out), Some(Case)), (Some(In), Some(Case))), Route::Back);
        // In a hand: nothing moves.
        assert_eq!(route((Some(In), Some(In)), (Some(Out), Some(Out))), Route::Stay);
        assert_eq!(route((Some(Out), Some(Out)), (Some(In), Some(Out))), Route::Back);
    }

    #[test]
    fn the_sound_goes_where_wireplumber_would_send_it() {
        let h = parse_history(
            "[default-nodes]\ndefault.configured.audio.sink=bluez_output.38_C4_3A_49_7B_19.1\n\
             default.configured.audio.sink.1=golem_both\ndefault.configured.audio.sink.0=bluez_output.38_C4_3A_49_7B_19.1\n\
             default.configured.audio.sink.2=bluez_output.20_18_5B_03_E5_47.1\ndefault.configured.audio.sink.3=alsa_output.x.HiFi__Speaker__sink\n",
        );
        assert_eq!(h[0], "bluez_output.38_C4_3A_49_7B_19.1");
        let pods = "bluez_output.38_C4_3A_49_7B_19";
        let speaker = (64, "alsa_output.x.HiFi__Speaker__sink".to_owned());
        let jbl = (90, "bluez_output.20_18_5B_03_E5_47.1".to_owned());
        let both = (99, "golem_both".to_owned());
        let airpods = (118, "bluez_output.38_C4_3A_49_7B_19.1".to_owned());
        // The JBL is newer in the history than the speakers: it gets the sound.
        assert_eq!(fallback(&h, &[speaker.clone(), jbl.clone(), both.clone(), airpods.clone()], pods), Some(jbl));
        // No JBL: the speakers.
        assert_eq!(fallback(&h, &[speaker.clone(), both, airpods.clone()], pods), Some(speaker.clone()));
        // No history: the speakers before anything else.
        assert_eq!(fallback(&[], &[(53, "alsa_output.x.HiFi__HDMI1__sink".into()), speaker.clone(), airpods], pods), Some(speaker));
    }

    #[test]
    fn outputs_are_read_from_pw_dump() {
        let dump = r#"[{"id":64,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"spk","media.class":"Audio/Sink"}}},
                       {"id":88,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"mic","media.class":"Audio/Source"}}},
                       {"id":3,"type":"PipeWire:Interface:Client","info":{"props":{}}}]"#;
        assert_eq!(sinks_in(dump), vec![(64, "spk".to_owned())]);
    }

    #[test]
    fn the_sound_comes_back_whole() {
        assert!((duck_share(1) - 0.25).abs() < 1e-6);
        assert!(duck_share(5) > duck_share(3));
        assert!((duck_share(8) - 1.0).abs() < 1e-6);
        assert!((duck_share(9) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn addresses_and_makers() {
        assert_eq!(bdaddr("38:C4:3A:49:7B:19"), Some([0x19, 0x7b, 0x49, 0x3a, 0xc4, 0x38]));
        assert_eq!(bdaddr("38:C4"), None);
        assert!(is_apple("bluetooth:v004Cp2024d0429"));
        assert!(!is_apple("usb:v1D6Bp0246d0556"));
        assert_eq!(std::mem::size_of::<SockaddrL2>(), 14);
    }
}

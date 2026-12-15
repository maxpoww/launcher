//! THE MOUSE'S WORKER: one thread, asleep in `poll` until a mouse's node
//! says something, the kernel says a node came or went, or the page asks.
//!
//! A mouse is looked at when its node comes (`usb_watch::listen_hidraw`) and
//! at the dock's start: what it can do is learned (`probe`), the owner's
//! choices are put on it (`apply`) — every time, as a mouse forgets them when
//! it is turned off or sleeps away from the computer — and, ONLY while
//! something of it is diverted to us (a button given an action, the thumb
//! wheel given a job, the page waiting for a button to be pressed), its node
//! is kept open and listened to. A node held open hears every movement of the
//! mouse too: with nothing diverted the dock lets go of it (nothing at rest).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

use super::actions::{self, Deed, Way};
use super::hidpp::{self, feature, Control, Report, Wheel};
use super::{DeviceChoice, MouseChoice};
use crate::display::GolemSettings;

/// Logitech's USB vendor id (on Bluetooth too: `HID_ID=0005:0000046D:…`).
const LOGITECH: u32 = 0x046D;
/// How long a mouse has to answer a request (one asleep wakes first).
const PATIENCE: Duration = Duration::from_millis(1200);
/// How long the page waits for a button to be pressed.
const LEARN_FOR: Duration = Duration::from_secs(20);
/// How far the gesture button must be moved for a way (the sensor's counts).
const GESTURE_TRAVEL: i32 = 60;
/// How far the thumb wheel turns for one step of a job it was given.
const THUMB_STEP: i32 = 15;

// ------------------------------------------------------------ what the page sees

/// One button the owner may give a job.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Button {
    pub cid: u16,
    /// Its words (English; `tr` where drawn).
    pub name: String,
    pub divertable: bool,
    /// It sends its movement while held (the gesture button).
    pub gestures: bool,
    /// The mouse's own clicks it may be remapped to.
    pub remaps: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Dpi {
    pub list: Vec<u16>,
    pub now: u16,
    pub default: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WheelFacts {
    pub wheel: Wheel,
    /// The wheel's clicks can be made harder or softer (and how they are).
    pub torque: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HapticFacts {
    /// The strength as the mouse holds it (0 = off).
    pub level: u8,
    /// Its `capabilities` answer (which waveforms it plays).
    pub caps: Vec<u8>,
}

/// The pressed panel's force (FORCE_SENSING_BUTTON), the mouse's units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Force {
    pub now: u16,
    pub default: u16,
    pub min: u16,
    pub max: u16,
}

/// One mouse, as the page shows it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Facts {
    /// Its name as it says it: the key of its choices.
    pub name: String,
    pub node: String,
    pub bluetooth: bool,
    pub buttons: Vec<Button>,
    pub dpi: Option<Dpi>,
    pub wheel: Option<WheelFacts>,
    pub thumb: bool,
    pub haptic: Option<HapticFacts>,
    pub force: Option<Force>,
}

/// The page waiting for a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Learn {
    #[default]
    Off,
    Waiting,
    /// This button was pressed (its control id).
    Got(u16),
}

#[derive(Debug, Default)]
struct Seen {
    mice: Vec<Facts>,
    /// Logitech nodes the dock may not open (the system's rule is missing).
    refused: Vec<String>,
    learn: Learn,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen { mice: Vec::new(), refused: Vec::new(), learn: Learn::Off });

/// The mice the worker knows, now.
pub(crate) fn mice() -> Vec<Facts> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).mice.clone()
}

/// Whether a Logitech node was there that the dock was not let open.
pub(crate) fn refused() -> bool {
    !SEEN.lock().unwrap_or_else(|e| e.into_inner()).refused.is_empty()
}

pub(crate) fn learning() -> Learn {
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).learn
}

/// The page saw the button it was told of.
pub(crate) fn learn_seen() {
    let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(s.learn, Learn::Got(_)) {
        s.learn = Learn::Off;
    }
}

// ------------------------------------------------------------ asking the worker

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    /// Look for mice again (a node came or went).
    Look,
    /// The owner's choices changed: put them on the mice.
    Apply,
    /// Wait for a button to be pressed (true) or stop waiting.
    Learn(bool),
    /// A pulse in the hand, for the page's Try.
    Feel,
}

struct Door {
    tx: mpsc::Sender<Ask>,
    wake: OwnedFd,
}

static DOOR: OnceLock<Mutex<Door>> = OnceLock::new();

/// Ask the worker (from any thread). Nothing happens if it never started.
pub(crate) fn ask(what: Ask) {
    let Some(door) = DOOR.get() else { return };
    let door = door.lock().unwrap_or_else(|e| e.into_inner());
    if door.tx.send(what).is_ok() {
        let one: u64 = 1;
        // SAFETY: an eventfd takes an 8-byte count.
        unsafe { libc::write(door.wake.as_raw_fd(), std::ptr::from_ref(&one).cast(), 8) };
    }
}

/// Start the worker. `to_loop` takes the dock's own verbs a button runs.
pub(crate) fn start(to_loop: calloop::channel::Sender<waverunner_proto::Command>) {
    // SAFETY: a plain eventfd; owned from here.
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if fd < 0 {
        warn!("mouse: no eventfd; the mouse's settings stay the compositor's");
        return;
    }
    // SAFETY: just made, ours.
    let wake = unsafe { OwnedFd::from_raw_fd(fd) };
    let Ok(wake2) = wake.try_clone() else { return };
    let (tx, rx) = mpsc::channel();
    if DOOR.set(Mutex::new(Door { tx, wake })).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new().name("mouse".into()).spawn(move || {
        let mut w = Worker { devs: Vec::new(), to_loop, ctl: crate::hypr::ctl_program().map(|p| p.to_string_lossy().into_owned()), learn_until: None, play: None };
        w.run(&rx, &wake2);
    });
    if spawned.is_err() {
        warn!("mouse: no worker thread");
        return;
    }
    crate::usb_watch::listen_hidraw(|| {
        ask(Ask::Look);
        true
    });
    ask(Ask::Look);
}

// ------------------------------------------------------------ one mouse

struct Dev {
    node: String,
    file: Option<File>,
    device: u8,
    /// Feature id → its index on this mouse.
    index: HashMap<u16, u8>,
    controls: Vec<Control>,
    /// What each control is set to now: (diverted, raw XY, remapped to).
    reporting: HashMap<u16, (bool, bool, u16)>,
    facts: Facts,
    /// The controls held now (the last diverted-buttons event).
    held: Vec<u16>,
    /// The gesture under way: its control, how far it went.
    gesture: Option<(u16, i32, i32)>,
    /// The thumb wheel: diverted to us, its job, how far it turned unspent.
    thumb_job: Option<String>,
    thumb_reversed: bool,
    thumb_turned: i32,
    thumb_step: i32,
    /// Reports read while waiting for an answer, handled after.
    later: Vec<Report>,
}

impl Dev {
    fn idx(&self, f: u16) -> Option<u8> {
        self.index.get(&f).copied()
    }

    fn open(&mut self) -> bool {
        if self.file.is_some() {
            return true;
        }
        match open_node(&self.node) {
            Ok(f) => {
                self.file = Some(f);
                true
            }
            Err(e) => {
                debug!("mouse: {} not opened again: {e}", self.node);
                false
            }
        }
    }

    /// One request, its answer's data (None: refused, or no answer).
    fn call(&mut self, index: u8, function: u8, params: &[u8]) -> Option<Vec<u8>> {
        let file = self.file.as_mut()?;
        let req = hidpp::request(self.device, index, function, params);
        if let Err(e) = file.write_all(&req) {
            debug!("mouse: {} write: {e}", self.node);
            return None;
        }
        let until = Instant::now() + PATIENCE;
        let mut buf = [0u8; 64];
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                debug!("mouse: {} said nothing to {index:#x}/{function}", self.node);
                return None;
            }
            if !wait_readable(file.as_raw_fd(), left) {
                continue;
            }
            let n = match file.read(&mut buf) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(e) => {
                    debug!("mouse: {} read: {e}", self.node);
                    return None;
                }
            };
            match hidpp::parse(&buf[..n]) {
                Report::Answer { device, index: i, function: f, sw, data }
                    if hidpp::same_device(self.device, device) && i == index && f == function && sw == hidpp::SW_ID =>
                {
                    return Some(data);
                }
                Report::Error { device, index: i, function: f, sw, code }
                    if hidpp::same_device(self.device, device) && i == index && f == function && sw == hidpp::SW_ID =>
                {
                    debug!("mouse: {} refused {index:#x}/{function}: {}", self.node, hidpp::error_words(code));
                    return None;
                }
                r @ Report::Event { .. } => self.later.push(r),
                _ => {}
            }
        }
    }
}

impl Dev {
    /// A request with no answer waited for (a haptic waveform: the mouse
    /// promises none).
    fn tell(&mut self, index: u8, function: u8, params: &[u8]) {
        if let Some(file) = self.file.as_mut() {
            let _ = file.write_all(&hidpp::request(self.device, index, function, params));
        }
    }
}

fn wait_readable(fd: i32, within: Duration) -> bool {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let ms = within.as_millis().min(i32::MAX as u128) as i32;
    // SAFETY: one pollfd of ours.
    let n = unsafe { libc::poll(&mut p, 1, ms) };
    n > 0 && p.revents & libc::POLLIN != 0
}

fn open_node(node: &str) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(Path::new("/dev").join(node))
}

/// The Logitech HID raw nodes there now: (node, bus, product, name).
fn logitech_nodes() -> Vec<(String, u16, u32, String)> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir("/sys/class/hidraw") else { return out };
    for entry in dir.flatten() {
        let node = entry.file_name().to_string_lossy().into_owned();
        let Ok(text) = std::fs::read_to_string(entry.path().join("device/uevent")) else { continue };
        if let Some((bus, vendor, product, name)) = parse_uevent(&text) {
            if vendor == LOGITECH {
                out.push((node, bus, product, name));
            }
        }
    }
    out.sort();
    out
}

/// The kernel driver that took a node's HID device.
fn driver_of(node: &str) -> Option<String> {
    let link = std::fs::read_link(Path::new("/sys/class/hidraw").join(node).join("device/driver")).ok()?;
    Some(link.file_name()?.to_string_lossy().into_owned())
}

/// A HID device's uevent: `HID_ID=0005:0000046D:0000B042`, `HID_NAME=…`.
fn parse_uevent(text: &str) -> Option<(u16, u32, u32, String)> {
    let mut id = None;
    let mut name = String::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("HID_ID=") {
            let mut parts = v.split(':');
            let bus = u16::from_str_radix(parts.next()?, 16).ok()?;
            let vendor = u32::from_str_radix(parts.next()?, 16).ok()?;
            let product = u32::from_str_radix(parts.next()?, 16).ok()?;
            id = Some((bus, vendor, product));
        } else if let Some(v) = line.strip_prefix("HID_NAME=") {
            v.clone_into(&mut name);
        }
    }
    id.map(|(b, v, p)| (b, v, p, name))
}

/// Words for a control the page lists (English: [`Button::words`] says them).
fn button_name(cid: u16) -> String {
    named_button(cid).map_or_else(|| format!("Button {cid:#06X}"), str::to_owned)
}

/// The name of a control we know, else none.
fn named_button(cid: u16) -> Option<&'static str> {
    Some(match cid {
        0x52 => "Middle button",
        0x53 => "Back button",
        0x56 => "Forward button",
        0xC3 => "Gesture button",
        0xC4 => "Wheel mode button",
        0xD7 => "Gesture button",
        0xFD => "Thumb wheel button",
        0x1A0 => "Haptic panel",
        _ => return None,
    })
}

impl Button {
    /// Its words in the shell's language: its name, or "Button 0x00C3" for a
    /// control with no name of ours (a tilt or DPI key) — said through a
    /// template, as the built words could never be found in a catalogue.
    pub(crate) fn words(&self) -> String {
        if named_button(self.cid).is_some() {
            crate::i18n::tr_dyn(&self.name).to_owned()
        } else {
            crate::i18n::fill(crate::i18n::tr("Button {id}"), &[("id", &format!("{:#06X}", self.cid))])
        }
    }
}

// ------------------------------------------------------------ the worker

struct Worker {
    devs: Vec<Dev>,
    to_loop: calloop::channel::Sender<waverunner_proto::Command>,
    ctl: Option<String>,
    learn_until: Option<Instant>,
    /// A test's stand-in: the choices to use, and the actions done are
    /// written down instead of run. None in the dock.
    play: Option<(DeviceChoice, Vec<&'static str>)>,
}

impl Worker {
    fn run(&mut self, rx: &mpsc::Receiver<Ask>, wake: &OwnedFd) {
        loop {
            let mut fds = vec![libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
            let open: Vec<usize> = (0..self.devs.len()).filter(|i| self.devs[*i].file.is_some()).collect();
            for i in &open {
                let fd = self.devs[*i].file.as_ref().map_or(-1, AsRawFd::as_raw_fd);
                fds.push(libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
            }
            // Asleep for good, but for the page's wait for a button.
            let timeout = self.learn_until.map_or(-1, |t| t.saturating_duration_since(Instant::now()).as_millis() as i32);
            // SAFETY: the pollfds are ours and as many as we say.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
            if n < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                warn!("mouse: poll failed; the worker stops");
                return;
            }
            if self.learn_until.is_some_and(|t| Instant::now() >= t) {
                self.learn(false);
                continue;
            }
            if fds[0].revents & libc::POLLIN != 0 {
                let mut count = [0u8; 8];
                // SAFETY: draining the eventfd's 8-byte count.
                unsafe { libc::read(wake.as_raw_fd(), count.as_mut_ptr().cast(), 8) };
                let mut asks: Vec<Ask> = rx.try_iter().collect();
                asks.dedup();
                for a in asks {
                    match a {
                        Ask::Look => self.look(),
                        Ask::Apply => self.apply_all(),
                        Ask::Learn(on) => self.learn(on),
                        Ask::Feel => self.feel(),
                    }
                }
                // (A look may have dropped mice and an apply closed nodes:
                // the readable ones are polled again, by what is there now.)
                continue;
            }
            let mut gone = Vec::new();
            for (k, i) in open.iter().enumerate() {
                let r = fds[k + 1].revents;
                let ended = r & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0;
                if ended || (r & libc::POLLIN != 0 && !self.drain(*i)) {
                    gone.push(*i);
                }
            }
            if !gone.is_empty() {
                // (A node that ended is a mouse gone: its uevent comes too.)
                for i in gone.into_iter().rev() {
                    if i < self.devs.len() {
                        info!("mouse: {} went away", self.devs[i].node);
                        self.devs.remove(i);
                    }
                }
                self.publish();
            }
        }
    }

    /// Read what a node has (false: it ended).
    fn drain(&mut self, i: usize) -> bool {
        let mut buf = [0u8; 64];
        let mut reports = std::mem::take(&mut self.devs[i].later);
        while let Some(file) = self.devs[i].file.as_mut() {
            match file.read(&mut buf) {
                Ok(0) => return false,
                Ok(n) => {
                    let r = hidpp::parse(&buf[..n]);
                    if matches!(r, Report::Event { .. }) {
                        reports.push(r);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    debug!("mouse: {} read: {e}", self.devs[i].node);
                    return false;
                }
            }
        }
        for r in reports {
            self.event(i, &r);
        }
        true
    }

    /// The mice there now, each new one learned and given its choices.
    fn look(&mut self) {
        let nodes = logitech_nodes();
        self.devs.retain(|d| nodes.iter().any(|n| n.0 == d.node));
        if nodes.iter().any(|n| !self.devs.iter().any(|d| d.node == n.0)) {
            // A node just made: the kernel's own driver is setting the mouse
            // up this moment (its wheel's resolution); let it finish first
            // (Solaar waits too).
            std::thread::sleep(Duration::from_millis(400));
        }
        let mut refused = Vec::new();
        for (node, bus, _product, hid_name) in nodes {
            if self.devs.iter().any(|d| d.node == node) {
                continue;
            }
            let file = match open_node(&node) {
                Ok(f) => f,
                // (Said on the page only for a node Golem's rule is for: a
                // Logitech keyboard's is kept from the owner on purpose.)
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    if bus == 5 && driver_of(&node).as_deref() == Some("logitech-hidpp-device") {
                        refused.push(node);
                    }
                    continue;
                }
                Err(e) => {
                    debug!("mouse: {node}: {e}");
                    continue;
                }
            };
            // (Only a device reached directly, on Bluetooth or its own cable,
            // for now: a receiver's devices sit behind slots 1..=6.)
            let mut dev = Dev {
                node: node.clone(),
                file: Some(file),
                device: hidpp::DIRECT,
                index: HashMap::new(),
                controls: Vec::new(),
                reporting: HashMap::new(),
                facts: Facts {
                    name: hid_name,
                    node,
                    bluetooth: bus == 5,
                    buttons: Vec::new(),
                    dpi: None,
                    wheel: None,
                    thumb: false,
                    haptic: None,
                    force: None,
                },
                held: Vec::new(),
                gesture: None,
                thumb_job: None,
                thumb_reversed: false,
                thumb_turned: 0,
                thumb_step: THUMB_STEP,
                later: Vec::new(),
            };
            if probe(&mut dev) {
                info!("mouse: {} is {} ({} buttons to give, dpi {:?}, wheel {:?}, thumb {}, haptic {:?})", dev.node, dev.facts.name, dev.facts.buttons.len(), dev.facts.dpi.as_ref().map(|d| d.now), dev.facts.wheel.as_ref().map(|w| w.wheel), dev.facts.thumb, dev.facts.haptic);
                self.devs.push(dev);
                let i = self.devs.len() - 1;
                self.apply(i);
            }
        }
        {
            let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
            s.refused = refused;
        }
        self.publish();
    }

    fn publish(&self) {
        let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        s.mice = self.devs.iter().map(|d| d.facts.clone()).collect();
        drop(s);
        crate::controls::read_again("Mouse");
    }

    fn apply_all(&mut self) {
        for i in 0..self.devs.len() {
            self.apply(i);
        }
        self.publish();
    }

    /// The owner's choices put on mouse `i`; its node kept open only while
    /// something of it is ours to hear.
    fn apply(&mut self, i: usize) {
        let choice = self.choice(i);
        let learning = self.learn_until.is_some();
        let dev = &mut self.devs[i];
        if !dev.open() {
            return;
        }
        put_dpi(dev, &choice);
        put_wheel(dev, &choice);
        put_haptic(dev, &choice);
        put_force(dev, &choice);
        put_thumb(dev, &choice);
        // The buttons: each set only when it changes.
        let controls = dev.controls.clone();
        let mut listening = dev.thumb_job.is_some();
        for c in controls.iter().filter(|c| c.divertable() || c.flags & hidpp::cflags::REPROGRAMMABLE != 0) {
            let want = if learning && c.divertable() {
                (true, false, 0)
            } else {
                match choice.button(c.cid).and_then(actions::by_id).map(|a| a.way) {
                    None | Some(Way::Own) => (false, false, 0),
                    Some(Way::Remap(to)) => {
                        let ok = controls.iter().any(|t| t.cid == to && c.may_become(t));
                        (false, false, if ok { to } else { 0 })
                    }
                    Some(Way::Gestures) if c.divertable() => (true, c.raw_xy(), 0),
                    Some(_) if c.divertable() => (true, false, 0),
                    Some(_) => (false, false, 0),
                }
            };
            listening |= want.0;
            // (A control never read is as made: left alone until wanted.)
            if dev.reporting.get(&c.cid).copied().unwrap_or((false, false, 0)) == want {
                continue;
            }
            let Some(at) = dev.idx(feature::REPROG_CONTROLS_V4) else { break };
            let p = hidpp::set_reporting_params(c.cid, want.0, want.1, want.2);
            if dev.call(at, 3, &p).is_some() {
                dev.reporting.insert(c.cid, want);
            }
        }
        if !listening {
            // Nothing diverted: no ears on its node (every movement of the
            // mouse would wake the dock).
            dev.file = None;
        }
    }

    fn learn(&mut self, on: bool) {
        self.learn_until = on.then(|| Instant::now() + LEARN_FOR);
        {
            let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
            s.learn = if on { Learn::Waiting } else if matches!(s.learn, Learn::Got(_)) { s.learn } else { Learn::Off };
        }
        self.apply_all();
    }

    /// Something the mouse said by itself.
    fn event(&mut self, i: usize, r: &Report) {
        let Report::Event { index, function, data, .. } = r else { return };
        let (index, function) = (*index, *function);
        let reprog = self.devs[i].idx(feature::REPROG_CONTROLS_V4);
        let thumb = self.devs[i].idx(feature::THUMB_WHEEL);
        if Some(index) == reprog && function == 0 {
            let now = hidpp::held_controls(data);
            let before = std::mem::replace(&mut self.devs[i].held, now.clone());
            for cid in now.iter().filter(|c| !before.contains(c)) {
                self.pressed(i, *cid);
            }
            for cid in before.iter().filter(|c| !now.contains(c)) {
                self.released(i, *cid);
            }
        } else if Some(index) == reprog && function == 1 {
            if let (Some((dx, dy)), Some(g)) = (hidpp::raw_xy(data), self.devs[i].gesture.as_mut()) {
                g.1 += i32::from(dx);
                g.2 += i32::from(dy);
            }
        } else if Some(index) == thumb && function == 0 {
            if let Some(turn) = hidpp::thumb_turn(data) {
                self.thumb(i, i32::from(turn));
            }
        }
    }

    fn pressed(&mut self, i: usize, cid: u16) {
        if self.learn_until.is_some() {
            info!("mouse: the page's button is {cid:#x}");
            {
                let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
                s.learn = Learn::Got(cid);
            }
            self.learn_until = None;
            self.apply_all();
            return;
        }
        let choice = self.choice(i);
        let Some(action) = choice.button(cid).and_then(actions::by_id) else { return };
        if action.way == Way::Gestures {
            self.devs[i].gesture = Some((cid, 0, 0));
            return;
        }
        self.act(action);
    }

    fn released(&mut self, i: usize, cid: u16) {
        let Some((g, dx, dy)) = self.devs[i].gesture else { return };
        if g != cid {
            return;
        }
        self.devs[i].gesture = None;
        let way = gesture_way(dx, dy);
        let choice = self.choice(i);
        debug!("mouse: gesture {way} ({dx}, {dy})");
        if let Some(action) = actions::by_id(choice.gesture(way)) {
            if way != "click" && choice.haptic_moments.unwrap_or(true) {
                self.feel_on(i, hidpp::WAVE_SHARP);
            }
            self.act(action);
        }
    }

    fn thumb(&mut self, i: usize, turn: i32) {
        let dev = &mut self.devs[i];
        let Some(job) = dev.thumb_job.clone() else { return };
        let turn = if dev.thumb_reversed { -turn } else { turn };
        dev.thumb_turned += turn;
        let step = dev.thumb_step.max(1);
        let mut deeds = Vec::new();
        while dev.thumb_turned.abs() >= step {
            let up = dev.thumb_turned > 0;
            dev.thumb_turned -= if up { step } else { -step };
            let id = match (job.as_str(), up) {
                ("desks", true) => "desk-next",
                ("desks", false) => "desk-prev",
                ("volume", true) => "volume-up",
                ("volume", false) => "volume-down",
                ("zoom", true) => "zoom-in",
                ("zoom", false) => "zoom-out",
                ("tabs", true) => "tab-next",
                ("tabs", false) => "tab-prev",
                _ => continue,
            };
            deeds.push(id);
        }
        for id in deeds {
            if let Some(a) = actions::by_id(id) {
                self.act(a);
            }
        }
    }

    fn choice(&self, i: usize) -> DeviceChoice {
        if let Some((c, _)) = &self.play {
            return c.clone();
        }
        GolemSettings::load().mouse.devices.get(&self.devs[i].facts.name).cloned().unwrap_or_default()
    }

    fn act(&mut self, action: &'static actions::Action) {
        if let Some((_, done)) = self.play.as_mut() {
            done.push(action.id);
            return;
        }
        match actions::deed(action, self.ctl.as_deref()) {
            Deed::Lua(lua) => {
                if !crate::hypr::eval_ok(&lua) {
                    debug!("mouse: {} did not run", action.id);
                }
            }
            Deed::Dock(verb) => match verb.parse::<waverunner_proto::Command>() {
                Ok(c) => {
                    let _ = self.to_loop.send(c);
                }
                Err(e) => warn!("mouse: {verb}: {e}"),
            },
            Deed::None => {}
        }
    }

    /// The page's Try: a pulse in the hand on every mouse that can.
    fn feel(&mut self) {
        for i in 0..self.devs.len() {
            self.feel_on(i, hidpp::WAVE_COMPLETED);
        }
    }

    /// A waveform played on mouse `i` (its node opened for it and let go
    /// again if nothing else keeps it).
    fn feel_on(&mut self, i: usize, wave: u8) {
        let dev = &mut self.devs[i];
        let Some(h) = dev.facts.haptic.as_ref() else { return };
        if h.level == 0 || !hidpp::plays(&h.caps, wave) {
            return;
        }
        let Some(at) = dev.idx(feature::HAPTIC) else { return };
        let was_open = dev.file.is_some();
        if !dev.open() {
            return;
        }
        dev.tell(at, hidpp::HAPTIC_PLAY, &[wave]);
        if !was_open {
            dev.file = None;
        }
    }
}

/// Which way a gesture went: a click when it hardly moved.
fn gesture_way(dx: i32, dy: i32) -> &'static str {
    if dx.abs().max(dy.abs()) < GESTURE_TRAVEL {
        "click"
    } else if dx.abs() >= dy.abs() {
        if dx > 0 { "right" } else { "left" }
    } else if dy > 0 {
        "down"
    } else {
        "up"
    }
}

// ------------------------------------------------------------ learning a mouse

/// What the mouse can do (false: it does not speak HID++ 2.0 here).
fn probe(dev: &mut Dev) -> bool {
    // The root's protocol version, with a ping byte: a 2.0 device answers.
    let Some(v) = dev.call(0, 1, &[0, 0, 0x5A]).and_then(|d| hidpp::protocol_version(&d)) else {
        debug!("mouse: {} does not answer HID++ 2.0", dev.node);
        return false;
    };
    if v.0 < 2 {
        return false;
    }
    for f in [
        feature::DEVICE_NAME,
        feature::REPROG_CONTROLS_V4,
        feature::SMART_SHIFT,
        feature::SMART_SHIFT_ENHANCED,
        feature::HIRES_WHEEL,
        feature::THUMB_WHEEL,
        feature::ADJUSTABLE_DPI,
        feature::HAPTIC,
        feature::FORCE_BUTTON,
    ] {
        if let Some(i) = dev.call(0, 0, &hidpp::get_feature_params(f)).and_then(|d| hidpp::feature_index(&d)) {
            dev.index.insert(f, i);
        }
    }
    let is_mouse = [feature::ADJUSTABLE_DPI, feature::HIRES_WHEEL, feature::SMART_SHIFT, feature::SMART_SHIFT_ENHANCED, feature::THUMB_WHEEL]
        .iter()
        .any(|f| dev.index.contains_key(f));
    if !is_mouse {
        debug!("mouse: {} is a Logitech device but not a mouse", dev.node);
        return false;
    }
    if let Some(name) = read_name(dev) {
        dev.facts.name = name;
    }
    read_controls(dev);
    if let Some(at) = dev.idx(feature::ADJUSTABLE_DPI) {
        let list = dev.call(at, 1, &[0]).map(|d| hidpp::dpi_list(&d)).unwrap_or_default();
        if let Some((now, default)) = dev.call(at, 2, &[0]).and_then(|d| hidpp::dpi_now(&d)) {
            if !list.is_empty() {
                dev.facts.dpi = Some(Dpi { list, now, default });
            }
        }
    }
    if let Some(at) = dev.idx(feature::SMART_SHIFT_ENHANCED) {
        let has_torque = dev.call(at, 0, &[]).is_some_and(|d| hidpp::wheel_has_torque(&d));
        if let Some((wheel, torque)) = dev.call(at, 1, &[]).and_then(|d| hidpp::wheel_mode(&d)) {
            let torque = if has_torque { Some(torque.unwrap_or(50)) } else { None };
            dev.facts.wheel = Some(WheelFacts { wheel, torque });
        }
    } else if let Some(at) = dev.idx(feature::SMART_SHIFT) {
        if let Some((wheel, _)) = dev.call(at, 0, &[]).and_then(|d| hidpp::wheel_mode(&d)) {
            dev.facts.wheel = Some(WheelFacts { wheel, torque: None });
        }
    }
    if let Some(at) = dev.idx(feature::THUMB_WHEEL) {
        dev.facts.thumb = true;
        // (getThumbwheelInfo's layout is in no source read: logged, for the
        // step to be measured on the mouse.)
        if let Some(d) = dev.call(at, 0, &[]) {
            debug!("mouse: {} thumb wheel info {:02x?}", dev.node, &d[..8.min(d.len())]);
        }
    }
    if let Some(at) = dev.idx(feature::HAPTIC) {
        let caps = dev.call(at, 0, &[]).unwrap_or_default();
        let level = dev.call(at, hidpp::HAPTIC_GET, &[]).and_then(|d| hidpp::haptic_level(&d)).unwrap_or(0);
        dev.facts.haptic = Some(HapticFacts { level, caps });
    }
    if let Some(at) = dev.idx(feature::FORCE_BUTTON) {
        let info = dev.call(at, 1, &[0]).and_then(|d| hidpp::force_info(&d));
        let now = dev.call(at, 2, &[0]).and_then(|d| hidpp::force_now(&d));
        if let (Some((true, default, max, min)), Some(now)) = (info, now) {
            if min < max {
                dev.facts.force = Some(Force { now, default, min, max });
            }
        }
    }
    true
}

fn read_name(dev: &mut Dev) -> Option<String> {
    let at = dev.idx(feature::DEVICE_NAME)?;
    let len = usize::from(*dev.call(at, 0, &[])?.first()?);
    let mut name = String::new();
    while name.len() < len {
        let piece = dev.call(at, 1, &[name.len() as u8])?;
        let got = hidpp::name_piece(&piece, len - name.len());
        if got.is_empty() {
            break;
        }
        name.push_str(&got);
    }
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

fn read_controls(dev: &mut Dev) {
    let Some(at) = dev.idx(feature::REPROG_CONTROLS_V4) else { return };
    let count = dev.call(at, 0, &[]).and_then(|d| d.first().copied()).unwrap_or(0);
    let mut controls = Vec::new();
    for k in 0..count {
        if let Some(c) = dev.call(at, 1, &[k]).and_then(|d| hidpp::control(&d)) {
            controls.push(c);
        }
    }
    for c in &controls {
        if c.divertable() {
            let [hi, lo] = c.cid.to_be_bytes();
            if let Some(r) = dev.call(at, 2, &[hi, lo]).and_then(|d| hidpp::reporting(&d)) {
                dev.reporting.insert(c.cid, r);
            }
        }
    }
    let clicks = [actions::CID_LEFT, actions::CID_RIGHT, actions::CID_MIDDLE, actions::CID_BACK, actions::CID_FORWARD];
    dev.facts.buttons = controls
        .iter()
        .filter(|c| !c.virtual_() && c.cid != actions::CID_LEFT && c.cid != actions::CID_RIGHT)
        .filter(|c| c.divertable() || c.flags & hidpp::cflags::REPROGRAMMABLE != 0)
        .map(|c| Button {
            cid: c.cid,
            name: button_name(c.cid),
            divertable: c.divertable(),
            gestures: c.raw_xy() && c.divertable(),
            remaps: controls.iter().filter(|t| t.cid != c.cid && clicks.contains(&t.cid) && c.may_become(t)).map(|t| t.cid).collect(),
        })
        .collect();
    debug!(
        "mouse: {} controls {:?}",
        dev.node,
        controls.iter().map(|c| format!("{:#x} f{:#x} g{} m{:#x} x{:#x}", c.cid, c.flags, c.group, c.gmask, c.more)).collect::<Vec<_>>()
    );
    dev.controls = controls;
}

// ------------------------------------------------------------ putting choices on it

fn put_dpi(dev: &mut Dev, choice: &DeviceChoice) {
    let (Some(want), Some(at)) = (choice.dpi, dev.idx(feature::ADJUSTABLE_DPI)) else { return };
    let Some(d) = dev.facts.dpi.as_ref() else { return };
    if d.now == want || !d.list.contains(&want) {
        return;
    }
    if dev.call(at, 3, &hidpp::set_dpi_params(want)).is_some() {
        if let Some(d) = dev.facts.dpi.as_mut() {
            d.now = want;
        }
    }
}

fn wanted_wheel(choice: &DeviceChoice) -> Option<Wheel> {
    let at = choice.shift_at.unwrap_or(10).clamp(1, 50);
    match choice.wheel.as_deref()? {
        "free" => Some(Wheel::Free),
        "ratchet" => Some(Wheel::Ratchet),
        "smart" => Some(Wheel::Smart(at)),
        _ => None,
    }
}

fn put_wheel(dev: &mut Dev, choice: &DeviceChoice) {
    let Some(now) = dev.facts.wheel.clone() else { return };
    let wheel = wanted_wheel(choice).unwrap_or(now.wheel);
    let torque = now.torque.and(choice.torque.map(|t| t.clamp(1, 100)));
    if wheel == now.wheel && (torque.is_none() || torque == now.torque) {
        return;
    }
    let p = hidpp::set_wheel_params(wheel, torque);
    let done = if let Some(at) = dev.idx(feature::SMART_SHIFT_ENHANCED) {
        dev.call(at, 2, &p).is_some()
    } else if let Some(at) = dev.idx(feature::SMART_SHIFT) {
        dev.call(at, 1, &p[..2]).is_some()
    } else {
        false
    };
    if done {
        dev.facts.wheel = Some(WheelFacts { wheel, torque: torque.or(now.torque) });
    }
}

fn put_thumb(dev: &mut Dev, choice: &DeviceChoice) {
    let Some(at) = dev.idx(feature::THUMB_WHEEL) else { return };
    let job = choice.thumb.clone().filter(|j| j != "scroll");
    let reversed = choice.thumb_reversed.unwrap_or(false);
    // Scrolling sideways stays the mouse's (reversed there by the mouse
    // itself); a job is ours, reversed here.
    let p = hidpp::set_thumb_params(job.is_some(), reversed && job.is_none());
    if dev.call(at, 2, &p).is_some() {
        dev.thumb_job = job;
        dev.thumb_reversed = reversed;
        dev.thumb_turned = 0;
    }
}

fn put_haptic(dev: &mut Dev, choice: &DeviceChoice) {
    let (Some(want), Some(at)) = (choice.haptic, dev.idx(feature::HAPTIC)) else { return };
    if dev.facts.haptic.as_ref().is_none_or(|h| h.level == want) {
        return;
    }
    if dev.call(at, hidpp::HAPTIC_SET, &hidpp::set_haptic_params(want)).is_some() {
        if let Some(h) = dev.facts.haptic.as_mut() {
            h.level = want;
        }
    }
}

fn put_force(dev: &mut Dev, choice: &DeviceChoice) {
    let (Some(want), Some(at), Some(f)) = (choice.force, dev.idx(feature::FORCE_BUTTON), dev.facts.force) else { return };
    let want = want.clamp(f.min, f.max);
    if want == f.now {
        return;
    }
    if dev.call(at, 3, &hidpp::set_force_params(0, want)).is_some() {
        if let Some(f) = dev.facts.force.as_mut() {
            f.now = want;
        }
    }
}

/// The choices of a mouse by name (for the page).
pub(crate) fn choice_of(name: &str) -> DeviceChoice {
    GolemSettings::load().mouse.devices.get(name).cloned().unwrap_or_default()
}

/// Change a mouse's choices, save them, and put them on it.
pub(crate) fn change(name: &str, f: impl FnOnce(&mut DeviceChoice)) {
    GolemSettings::change(|s| {
        let d = s.mouse.devices.entry(name.to_owned()).or_default();
        f(d);
        if *d == DeviceChoice::default() {
            s.mouse.devices.remove(name);
        }
        s.store();
    });
    ask(Ask::Apply);
}

/// The compositor's half (every mouse by name): change, save, apply.
pub(crate) fn change_pointer(f: impl FnOnce(&mut MouseChoice)) {
    let (mice, pads) = crate::hypr::pointers();
    GolemSettings::change(|s| {
        f(&mut s.mouse);
        crate::input_page::add_mice(&mut s.mouse_names, &mice, &pads);
        s.store_input();
    });
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bluetooth_mouses_uevent_reads() {
        let text = "DRIVER=logitech-hidpp-device\nHID_ID=0005:0000046D:0000B042\nHID_NAME=Logitech MX Master 4 for Mac\nHID_PHYS=b0:dc\n";
        assert_eq!(parse_uevent(text), Some((5, 0x046D, 0xB042, "Logitech MX Master 4 for Mac".into())));
        assert_eq!(parse_uevent("HID_NAME=x\n"), None);
    }

    #[test]
    fn a_gesture_goes_the_way_it_went_most() {
        assert_eq!(gesture_way(10, -20), "click");
        assert_eq!(gesture_way(200, 40), "right");
        assert_eq!(gesture_way(-200, 150), "left");
        assert_eq!(gesture_way(30, -300), "up");
        assert_eq!(gesture_way(0, 90), "down");
    }

    /// The real mice on this computer, learned and printed (nothing is set):
    /// `cargo test -p waverunner-daemon -- --ignored a_real_mouse --nocapture`.
    #[test]
    #[ignore]
    fn a_real_mouse_is_learned() {
        for (node, bus, product, name) in logitech_nodes() {
            println!("{node}: bus {bus:#06x} product {product:#06x} {name}");
            let file = match open_node(&node) {
                Ok(f) => f,
                Err(e) => {
                    println!("  not opened: {e}");
                    continue;
                }
            };
            let mut dev = Dev {
                node: node.clone(),
                file: Some(file),
                device: hidpp::DIRECT,
                index: HashMap::new(),
                controls: Vec::new(),
                reporting: HashMap::new(),
                facts: Facts { name, node, bluetooth: bus == 5, buttons: Vec::new(), dpi: None, wheel: None, thumb: false, haptic: None, force: None },
                held: Vec::new(),
                gesture: None,
                thumb_job: None,
                thumb_reversed: false,
                thumb_turned: 0,
                thumb_step: THUMB_STEP,
                later: Vec::new(),
            };
            println!("  speaks HID++ 2.0 and is a mouse: {}", probe(&mut dev));
            println!("  features {:?}", dev.index.iter().map(|(f, i)| format!("{f:#06x}@{i}")).collect::<Vec<_>>());
            for c in &dev.controls {
                println!(
                    "  control {:#06x} task {:#06x} flags {:#04x} more {:#04x} group {} gmask {:#04x} reporting {:?}",
                    c.cid, c.task, c.flags, c.more, c.group, c.gmask, dev.reporting.get(&c.cid)
                );
            }
            println!("  {:#?}", dev.facts);
        }
    }

    /// Every write the page makes, on the real mouse, each with the value
    /// it already holds (nothing changes in the hand), read back: the byte
    /// layouts proved. The haptic panel is diverted for a moment and given
    /// back. `cargo test -p waverunner-daemon -- --ignored a_real_mouse_takes --nocapture`.
    #[test]
    #[ignore]
    fn a_real_mouse_takes_its_writes() {
        let Some((node, bus, _, name)) = logitech_nodes().into_iter().next() else { return };
        let mut dev = Dev {
            node: node.clone(),
            file: Some(open_node(&node).unwrap()),
            device: hidpp::DIRECT,
            index: HashMap::new(),
            controls: Vec::new(),
            reporting: HashMap::new(),
            facts: Facts { name, node, bluetooth: bus == 5, buttons: Vec::new(), dpi: None, wheel: None, thumb: false, haptic: None, force: None },
            held: Vec::new(),
            gesture: None,
            thumb_job: None,
            thumb_reversed: false,
            thumb_turned: 0,
            thumb_step: THUMB_STEP,
            later: Vec::new(),
        };
        assert!(probe(&mut dev));
        let at = dev.idx(feature::REPROG_CONTROLS_V4).unwrap();
        let read = |dev: &mut Dev| dev.call(at, 2, &[0x01, 0xA0]).and_then(|d| hidpp::reporting(&d));
        assert!(dev.call(at, 3, &hidpp::set_reporting_params(0x1A0, true, false, 0)).is_some());
        println!("panel diverted: {:?}", read(&mut dev));
        assert_eq!(read(&mut dev), Some((true, false, 0)));
        assert!(dev.call(at, 3, &hidpp::set_reporting_params(0x1A0, false, false, 0)).is_some());
        println!("panel given back: {:?}", read(&mut dev));
        assert_eq!(read(&mut dev), Some((false, false, 0)));
        let d = dev.facts.dpi.clone().unwrap();
        let at = dev.idx(feature::ADJUSTABLE_DPI).unwrap();
        assert!(dev.call(at, 3, &hidpp::set_dpi_params(d.now)).is_some());
        assert_eq!(dev.call(at, 2, &[0]).and_then(|r| hidpp::dpi_now(&r)).map(|r| r.0), Some(d.now));
        let w = dev.facts.wheel.clone().unwrap();
        let at = dev.idx(feature::SMART_SHIFT_ENHANCED).unwrap();
        assert!(dev.call(at, 2, &hidpp::set_wheel_params(w.wheel, w.torque)).is_some());
        let back = dev.call(at, 1, &[]).and_then(|r| hidpp::wheel_mode(&r));
        println!("wheel {:?} → {back:?}", (w.wheel, w.torque));
        assert_eq!(back, Some((w.wheel, w.torque)));
        let h = dev.facts.haptic.clone().unwrap();
        let at = dev.idx(feature::HAPTIC).unwrap();
        assert!(dev.call(at, hidpp::HAPTIC_SET, &hidpp::set_haptic_params(h.level)).is_some());
        assert_eq!(dev.call(at, hidpp::HAPTIC_GET, &[]).and_then(|r| hidpp::haptic_level(&r)), Some(h.level));
        let f = dev.facts.force.unwrap();
        let at = dev.idx(feature::FORCE_BUTTON).unwrap();
        assert!(dev.call(at, 3, &hidpp::set_force_params(0, f.now)).is_some());
        assert_eq!(dev.call(at, 2, &[0]).and_then(|r| hidpp::force_now(&r)), Some(f.now));
        let at = dev.idx(feature::THUMB_WHEEL).unwrap();
        println!("thumb status {:02x?}", dev.call(at, 1, &[]).map(|r| r[..4].to_vec()));
        println!("every write taken");
    }

    /// A worker with one made-up mouse (no node: nothing reaches a device)
    /// that plays `choice` and writes down what it would do.
    fn played(choice: DeviceChoice) -> Worker {
        let (to_loop, _) = calloop::channel::channel();
        let mut index = HashMap::new();
        index.insert(feature::REPROG_CONTROLS_V4, 13);
        index.insert(feature::THUMB_WHEEL, 19);
        let dev = Dev {
            node: "hidraw-test-none".into(),
            file: None,
            device: hidpp::DIRECT,
            index,
            controls: Vec::new(),
            reporting: HashMap::new(),
            facts: Facts { name: "Test".into(), node: "hidraw-test-none".into(), bluetooth: true, buttons: Vec::new(), dpi: None, wheel: None, thumb: true, haptic: None, force: None },
            held: Vec::new(),
            gesture: None,
            thumb_job: None,
            thumb_reversed: false,
            thumb_turned: 0,
            thumb_step: THUMB_STEP,
            later: Vec::new(),
        };
        Worker { devs: vec![dev], to_loop, ctl: None, learn_until: None, play: Some((choice, Vec::new())) }
    }

    fn held(w: &mut Worker, cids: &[u16]) {
        let mut data = vec![0u8; 16];
        for (k, c) in cids.iter().enumerate() {
            data[2 * k..2 * k + 2].copy_from_slice(&c.to_be_bytes());
        }
        w.event(0, &Report::Event { device: hidpp::DIRECT, index: 13, function: 0, data });
    }

    fn moved(w: &mut Worker, dx: i16, dy: i16) {
        let mut data = vec![0u8; 16];
        data[..2].copy_from_slice(&dx.to_be_bytes());
        data[2..4].copy_from_slice(&dy.to_be_bytes());
        w.event(0, &Report::Event { device: hidpp::DIRECT, index: 13, function: 1, data });
    }

    fn turned(w: &mut Worker, by: i16) {
        let mut data = vec![0u8; 16];
        data[..2].copy_from_slice(&by.to_be_bytes());
        w.event(0, &Report::Event { device: hidpp::DIRECT, index: 19, function: 0, data });
    }

    fn done(w: &Worker) -> Vec<&'static str> {
        w.play.as_ref().map(|p| p.1.clone()).unwrap_or_default()
    }

    #[test]
    fn a_button_given_an_action_does_it_once_as_pressed() {
        let mut c = DeviceChoice::default();
        c.buttons.insert(super::super::cid_key(0x53), "copy".into());
        let mut w = played(c);
        held(&mut w, &[0x53]);
        held(&mut w, &[0x53]); // (the same held again: no second press)
        held(&mut w, &[]);
        assert_eq!(done(&w), ["copy"]);
        // A button with no action given does nothing here.
        held(&mut w, &[0x56]);
        held(&mut w, &[]);
        assert_eq!(done(&w), ["copy"]);
    }

    #[test]
    fn a_gesture_does_the_way_it_went_on_release() {
        let mut c = DeviceChoice::default();
        c.buttons.insert(super::super::cid_key(0xC3), "gestures".into());
        let mut w = played(c);
        held(&mut w, &[0xC3]);
        moved(&mut w, 50, 4);
        moved(&mut w, 60, -3);
        assert!(done(&w).is_empty(), "nothing while held");
        held(&mut w, &[]);
        held(&mut w, &[0xC3]);
        moved(&mut w, 0, -90);
        held(&mut w, &[]);
        held(&mut w, &[0xC3]);
        moved(&mut w, 5, 5);
        held(&mut w, &[]);
        assert_eq!(done(&w), ["desk-next", "overview", "overview"]);
        // The owner's own way, over Golem's.
        let mut c = DeviceChoice::default();
        c.buttons.insert(super::super::cid_key(0xC3), "gestures".into());
        c.gestures.insert("down".into(), "mute".into());
        let mut w = played(c);
        held(&mut w, &[0xC3]);
        moved(&mut w, -10, 200);
        held(&mut w, &[]);
        assert_eq!(done(&w), ["mute"]);
    }

    #[test]
    fn the_thumb_wheel_steps_its_job_and_keeps_the_rest() {
        let mut w = played(DeviceChoice::default());
        w.devs[0].thumb_job = Some("desks".into());
        turned(&mut w, 40); // two steps of 15, 10 kept
        turned(&mut w, -30); // -20: one step back, -5 kept
        assert_eq!(done(&w), ["desk-next", "desk-next", "desk-prev"]);
        assert_eq!(w.devs[0].thumb_turned, -5);
        w.devs[0].thumb_reversed = true;
        w.devs[0].thumb_job = Some("volume".into());
        turned(&mut w, -25); // reversed: +25 → 20, one step, 5 kept
        assert_eq!(done(&w), ["desk-next", "desk-next", "desk-prev", "volume-up"]);
        // Its own sideways scroll is the mouse's: nothing here.
        w.devs[0].thumb_job = None;
        turned(&mut w, 100);
        assert_eq!(done(&w).len(), 4);
    }

    #[test]
    fn a_button_pressed_while_the_page_waits_is_told_not_done() {
        let mut c = DeviceChoice::default();
        c.buttons.insert(super::super::cid_key(0x1A0), "overview".into());
        let mut w = played(c);
        w.learn_until = Some(Instant::now() + LEARN_FOR);
        SEEN.lock().unwrap().learn = Learn::Waiting;
        held(&mut w, &[0x1A0]);
        held(&mut w, &[]);
        assert_eq!(learning(), Learn::Got(0x1A0));
        assert!(w.learn_until.is_none());
        assert!(done(&w).is_empty(), "the page's press runs nothing");
        learn_seen();
        assert_eq!(learning(), Learn::Off);
        // The wait over, the button does its job again.
        held(&mut w, &[0x1A0]);
        assert_eq!(done(&w), ["overview"]);
    }

    #[test]
    fn the_wheels_choice_reads() {
        let mut c = DeviceChoice::default();
        assert_eq!(wanted_wheel(&c), None);
        c.wheel = Some("smart".into());
        assert_eq!(wanted_wheel(&c), Some(Wheel::Smart(10)));
        c.shift_at = Some(90);
        assert_eq!(wanted_wheel(&c), Some(Wheel::Smart(50)));
        c.wheel = Some("free".into());
        assert_eq!(wanted_wheel(&c), Some(Wheel::Free));
    }
}

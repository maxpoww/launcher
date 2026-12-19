//! The gear box's machine pages: this computer, storage, processor, memory,
//! graphics and battery.
//!
//! Each is a [`View`] for the engine in [`crate::gear`], fed by the worker in
//! [`crate::sys`]. A row appears only where the machine can actually answer:
//! no power modes without the profiles daemon, no charge limit the hardware
//! does not have, no second graphics card on a machine with one.
//!
//! Anything that cannot be undone is asked once ([`App::gear_arm`]): the
//! footer turns into a line saying what will happen, and a second click does
//! it.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use tracing::{info, warn};

use crate::drives::{DriveCommand, DriveEvent, DriveHandle, Target};
use crate::gear::{btn, Btn, Extra, Hit, Item, PageKind, Tone, Trail, View};
use crate::sys::{
    AppUse, Disk, Drive, Junk, Live, Machine, SysCommand, SysEvent, SysHandle, SysPage,
};
use crate::App;
use crate::i18n::tr;

const G_CPU: &str = "\u{f2db}";
const G_RAM: &str = "\u{f1c0}";
const G_DISK: &str = "\u{f02ca}";
const G_GPU: &str = "\u{f08ae}";
const G_BATTERY: &str = "\u{f240}";
const G_BOLT: &str = "\u{f0e7}";
const G_LAPTOP: &str = "\u{f109}";
const G_FOLDER: &str = "\u{f07b}";
const G_USB: &str = "\u{f287}";
const G_EJECT: &str = "\u{f052}";
const G_INFO: &str = "\u{f05a}";
const G_POWER: &str = "\u{f011}";
const G_MOON: &str = "\u{f186}";
const G_LOCK: &str = "\u{f023}";
/// The sleep timer at rest: an hourglass.
const G_TIMER: &str = "\u{f252}";
const G_REFRESH: &str = "\u{f021}";
const G_COG: &str = "\u{f013}";
const G_TRASH: &str = "\u{f014}";
const G_BACK: &str = "\u{f053}";
const G_TIMES: &str = "\u{f00d}";
const G_CHECK: &str = "\u{f00c}";
const G_PLUS: &str = "\u{f067}";
const G_WINDOW: &str = "\u{f2d0}";
const G_FLOAT: &str = "\u{f05b2}";
const G_PLANE: &str = "\u{f001d}";
const G_COFFEE: &str = "\u{f0176}";
const G_FILM: &str = "\u{f008}";
const G_PENCIL: &str = "\u{f040}";

/// How many samples the processor and graphics graphs hold.
pub(crate) const HIST_LEN: usize = 48;
/// Below this share of memory still available, the page says so.
const MEM_TIGHT: f32 = 0.10;
/// The battery level the saver switches on at.
const SAVER_AT: u8 = 20;
/// What apps opened "with the fast card" are started with (NVIDIA's offload).
const FAST_CARD_ENV: &str =
    "env __NV_PRIME_RENDER_OFFLOAD=1 __NV_PRIME_RENDER_OFFLOAD_PROVIDER=NVIDIA-G0 \
     __GLX_VENDOR_LIBRARY_NAME=nvidia __VK_LAYER_NV_optimus=NVIDIA_only ";

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SysHit {
    // this computer
    Float,
    Awake,
    AutoBright,
    AllSettings,
    Lock,
    /// The sleep timer (`sleep_timer.rs`): its next step.
    SleepTimer,
    /// The running timer's minutes: the field, with them written.
    SleepTimerEdit,
    Sleep,
    AskRestart,
    DoRestart,
    AskHibernate,
    DoHibernate,
    // apps (processor, memory, battery)
    App(String),
    AppClose(String),
    AskKill(String),
    DoKill(String),
    SystemTasks,
    // battery
    Mode(String),
    AutoSaver,
    ChargeLimit,
    ScreenOff(u32),
    SleepAfter(u32),
    Lid(bool),
    Health,
    // graphics
    Card(usize),
    Fast(String),
    FastAdd,
    Effects(bool),
    // storage
    Folder(usize),
    OpenFolder(usize),
    OpenPath(PathBuf),
    Clean,
    Junk(Junk),
    AskClean,
    DoClean,
    Drive(usize),
    OpenDrive(usize),
    Eject(usize),
    ExtMount(usize),
    ExtCheck(usize),
    ExtRename(usize),
    ExtUnlock(usize),
    ExtFormat(usize),
    FormatFor(Target),
    FormatLock,
    FormatThorough,
    FormatName,
    AskFormat,
    DoFormat,
    Video,
    AskErase,
    DoErase,
    StopErase,
}

#[derive(Debug, Clone, PartialEq, Default)]
enum PView {
    #[default]
    List,
    App(String),
    Health,
    Card(usize),
    Folder(usize),
    Clean,
    Drive(usize),
    Format(usize),
    Video,
}

/// The device (its kernel name: `sdb1`) mounted at `mount`, from
/// `/proc/mounts` — at the folder as given or where it really is.
fn device_at(mount: &str) -> Option<String> {
    let mounts = std::fs::read_to_string("/proc/mounts").ok()?;
    let real = std::fs::canonicalize(mount).ok();
    mounts.lines().find_map(|line| {
        let mut f = line.split_whitespace();
        let (dev, at) = (f.next()?, crate::desktop_send::unescape_mount(f.next()?));
        let here = at == mount || real.as_deref().is_some_and(|r| std::path::Path::new(&at) == r);
        if !here || !dev.starts_with("/dev/") {
            return None;
        }
        // (`/dev/mapper/luks-…` is `/dev/dm-0`: the kernel name is the
        // real device's.)
        let dev = std::fs::canonicalize(dev).unwrap_or_else(|_| std::path::PathBuf::from(dev));
        let name = dev.file_name()?.to_string_lossy().into_owned();
        (!name.is_empty()).then_some(name)
    })
}

/// The uuid of the file system on device `dev` (`sdb1`), from
/// `/dev/disk/by-uuid`, where it has one.
fn uuid_of(dev: &str) -> Option<String> {
    for e in std::fs::read_dir("/dev/disk/by-uuid").ok()?.flatten() {
        let Ok(target) = std::fs::canonicalize(e.path()) else { continue };
        if target.file_name().is_some_and(|n| n == dev) {
            return Some(e.file_name().to_string_lossy().into_owned());
        }
    }
    None
}

/// What the worker polls for the gear's page `page`.
fn sys_page_of(page: Option<PageKind>) -> Option<SysPage> {
    match page {
        Some(PageKind::Gear | PageKind::About) => Some(SysPage::Machine),
        Some(PageKind::Disk) => Some(SysPage::Disk),
        Some(PageKind::Cpu) => Some(SysPage::Cpu),
        Some(PageKind::Ram) => Some(SysPage::Ram),
        Some(PageKind::Gpu) => Some(SysPage::Gpu),
        Some(PageKind::Battery) => Some(SysPage::Battery),
        _ => None,
    }
}

/// A desktop ask, waiting for the drive list: for which device (its kernel
/// name, its uuid where it has one, where it is mounted), named for the
/// notification, and since when.
#[derive(Debug, Clone, PartialEq)]
struct DriveAskFor {
    dev: String,
    uuid: Option<String>,
    mount: String,
    name: String,
    ask: DriveAsk,
    at: std::time::Instant,
}

/// What the desktop's menu asks of a plugged-in drive.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DriveAsk {
    /// Its Format page in the gear box.
    Format,
    /// Checked for errors (and mended), said in a notification.
    Check,
    /// A new name (typed on the desktop, as a file's is).
    Rename(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Erase {
    #[default]
    Idle,
    Running(u8),
    Done,
    Refused,
}

#[derive(Default)]
pub(crate) struct PagesState {
    /// What the desktop's menu asked of a plugged-in drive (by where it is
    /// mounted), waiting for the drive list to know it.
    drive_ask: Option<DriveAskFor>,
    /// The drive the rename field is for, by its kernel name (as `kname`).
    rename_kname: Option<String>,
    /// The drive whose page is up, by its kernel name: an act on that page
    /// is for it, not for whatever stands at its place in the list now (a
    /// stick pulled while the page was up moved the places).
    drive_kname: String,
    /// The act under way was asked on the desktop: its end is said in a
    /// notification, by the drive's name (the gear box may not be up).
    drive_tell: Option<String>,
    sys: Option<SysHandle>,
    machine: Machine,
    pub(crate) live: Live,
    disk: Disk,
    /// Window class → the app's name, as the dock knows it.
    names: HashMap<String, String>,
    cpu_hist: Vec<f32>,
    gpu_hist: Vec<f32>,
    view: PView,
    show_system: bool,
    /// What the cleaner is told to leave alone.
    junk_off: HashSet<Junk>,
    cleaning: bool,
    freed: Option<u64>,
    erase: Erase,
    /// The saver was switched on by the low battery (and from which mode).
    saver_from: Option<String>,
    /// Held while the lid is set to do nothing.
    lid_guard: Option<Child>,
    drives: Option<DriveHandle>,
    /// What is being done to a plugged-in drive right now.
    drive_busy: Option<&'static str>,
    /// How the last act on a drive ended, when it is worth a line.
    drive_note: Option<(String, bool)>,
    format: FormatDraft,
}

/// What the format view has been told so far.
#[derive(Debug, Clone, Default)]
struct FormatDraft {
    /// The drive it is for, by its kernel name — never by its place in the
    /// list, which is read again while the page is up (a stick plugged in
    /// meanwhile moved the places: the confirm would have erased another).
    kname: String,
    /// …and its size: a kernel name is given again to the next drive plugged
    /// in where one was pulled, and `sdb` alone would name the newcomer.
    size: u64,
    serial: String,
    name: String,
    target: Target,
    lock: bool,
    thorough: bool,
    password: String,
}

/// What a footer field on these pages is asking for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PField {
    FastApp,
    /// The sleep timer's time (`sleep_timer::parse_minutes`).
    SleepMinutes,
    DriveName(usize),
    DrivePassword(usize),
    FormatName,
    FormatPassword,
}

impl PagesState {
    pub(crate) fn pins_box(&self) -> bool {
        self.cleaning || self.drive_busy.is_some() || matches!(self.erase, Erase::Running(_))
    }
}

/// A size the way the file manager says it.
pub(crate) fn size_text(bytes: u64) -> String {
    const G: f64 = 1024.0 * 1024.0 * 1024.0;
    let gb = bytes as f64 / G;
    if gb >= 100.0 {
        format!("{gb:.0} GB")
    } else if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// "3 h 20 min", "35 min", "2 days".
pub(crate) fn span_text(minutes: u64) -> String {
    match minutes {
        m if m >= 2 * 24 * 60 => crate::i18n::fill(tr("{0} days"), &[("0", &(m / (24 * 60)))]),
        m if m >= 60 && m % 60 == 0 => format!("{} h", m / 60),
        m if m >= 60 => crate::i18n::fill(tr("{0} h {1} min"), &[("0", &(m / 60)), ("1", &(m % 60))]),
        m => crate::i18n::fill(tr("{m} min"), &[("m", &m)]),
    }
}

fn mode_name(profile: &str) -> &'static str {
    match profile {
        "power-saver" => tr("Saver"),
        "balanced" => tr("Balanced"),
        _ => tr("Performance"),
    }
}

fn mode_note(profile: &str) -> &'static str {
    match profile {
        "power-saver" => tr("Lasts longest. Slower bursts"),
        "balanced" => tr("Full speed when something needs it"),
        _ => tr("Fastest. The fans and the battery pay for it"),
    }
}

/// The first letter of a name as a tile's symbol.
fn monogram(name: &str) -> &'static str {
    const LETTERS: [&str; 26] = [
        "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R",
        "S", "T", "U", "V", "W", "X", "Y", "Z",
    ];
    name.chars()
        .find(|c| c.is_ascii_alphabetic())
        .map_or(G_WINDOW, |c| {
            LETTERS[(c.to_ascii_uppercase() as u8 - b'A') as usize]
        })
}

fn kv(key: &str, value: impl Into<String>) -> Item {
    Item::Kv {
        hit: None,
        key: key.into(),
        value: value.into(),
    }
}

/// A row that switches: its symbol, its words, the kit's switch; the whole row
/// is the click.
fn switch_row(glyph: &'static str, title: &str, sub: &str, on: bool, hit: Hit) -> Item {
    row_with(row(Some(glyph), title, sub), hit, None, Trail::Switch(on), Tone::Normal)
}

fn head(text: &str) -> Item {
    Item::Heading {
        text: text.into(),
        busy: false,
    }
}

fn sys(h: SysHit) -> Hit {
    Hit::Sys(h)
}

fn row(tile: Option<&'static str>, title: impl Into<String>, sub: impl Into<String>) -> Item {
    Item::Row {
        hit: Hit::None,
        more: None,
        tile,
        title: title.into(),
        sub: sub.into(),
        tone: Tone::Normal,
        trail: Trail::None,
        sel: false,
    }
}

/// The same row with what a press does, its corner control and its trail.
fn row_with(
    item: Item,
    hit: Hit,
    more: Option<(Hit, &'static str)>,
    trail: Trail,
    tone: Tone,
) -> Item {
    match item {
        Item::Row {
            tile,
            title,
            sub,
            sel,
            ..
        } => Item::Row {
            hit,
            more,
            tile,
            title,
            sub,
            tone,
            trail,
            sel,
        },
        other => other,
    }
}

fn back_only(items: Vec<Item>) -> View {
    View {
        strip: vec![btn(Hit::Back, G_BACK)],
        items,
        sheet_from: Some(1),
        ..View::default()
    }
}

/// The idle steps as the base hypridle config gives them: `(screen off,
/// sleep)` in seconds.
pub(crate) fn idle_base(config: &str) -> (Option<u32>, Option<u32>) {
    let (mut screen, mut sleep) = (None, None);
    for block in config.split("listener").skip(1) {
        let timeout = block
            .lines()
            .find_map(|l| l.trim().strip_prefix("timeout"))
            .and_then(|v| v.trim().trim_start_matches('=').trim().parse::<u32>().ok());
        if block.contains("golem-dpms off") {
            screen = timeout;
        } else if block.contains("golem-idle-suspend") {
            sleep = timeout;
        }
    }
    (screen, sleep)
}

/// The base config with the owner's times put in (`Some(0)` = never: that
/// step is left out).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn idle_with(config: &str, screen: Option<u32>, sleep: Option<u32>) -> String {
    idle_with_lock(config, screen, sleep, None)
}

/// The lock's own step too (the Lock screen page, 2026-11-06): the
/// listener that runs the lock screen.
pub(crate) fn idle_lock_base(config: &str) -> Option<u32> {
    config.split("listener").skip(1).find(|b| b.contains("golem-lock")).and_then(|block| {
        block
            .lines()
            .find_map(|l| l.trim().strip_prefix("timeout"))
            .and_then(|v| v.trim().trim_start_matches('=').trim().parse::<u32>().ok())
    })
}

pub(crate) fn idle_with_lock(config: &str, screen: Option<u32>, sleep: Option<u32>, lock: Option<u32>) -> String {
    let mut parts = config.split("listener");
    let mut out = parts.next().unwrap_or("").to_owned();
    for block in parts {
        let want = if block.contains("golem-dpms off") {
            screen
        } else if block.contains("golem-idle-suspend") {
            sleep
        } else if block.contains("golem-lock") {
            lock
        } else {
            None
        };
        match want {
            Some(0) => {
                // Drop the whole block (up to and including its closing brace).
                if let Some(end) = block.find('}') {
                    out.push_str(block[end + 1..].trim_start_matches('\n'));
                }
            }
            Some(secs) => {
                out.push_str("listener");
                for line in block.split_inclusive('\n') {
                    if line.trim_start().starts_with("timeout") {
                        out.push_str(&format!("  timeout={secs}\n"));
                    } else {
                        out.push_str(line);
                    }
                }
            }
            None => {
                out.push_str("listener");
                out.push_str(block);
            }
        }
    }
    out
}

/// An idle time to keep: `None` when it is the system's own (a step the
/// system's config lacks is "never"). Kept as a number, the system's own
/// held the override up for good, and with it the hypridle it named
/// (2026-11-09).
fn idle_own(picked: Option<u32>, base: Option<u32>) -> Option<u32> {
    picked.filter(|secs| *secs != base.unwrap_or(0))
}

/// When the screen locks, given the lock's time and the screen's going off
/// (seconds, 0 = never): no later than the screen goes dark (2026-11-09).
/// A dark screen reads as a locked one, and a touch woke it straight into
/// the desktop. macOS and GNOME, asking the password, ask it from the
/// moment the display turns off; "Never" stays never, as their "no
/// password" does.
pub(crate) fn idle_lock_at(lock: u32, screen: u32) -> u32 {
    if lock != 0 && screen != 0 {
        lock.min(screen)
    } else {
        lock
    }
}

/// A unit file's own `ExecStart=` in `[Service]`: the last one given (an
/// empty one clears those before it), a line ending in `\` joined to the
/// next, the value as written.
fn unit_exec_start(unit: &str) -> Option<String> {
    let (mut service, mut found) = (false, None);
    let mut lines = unit.lines();
    while let Some(first) = lines.next() {
        let mut line = first.trim().to_owned();
        while line.ends_with('\\') {
            line.pop();
            line.truncate(line.trim_end().len());
            match lines.next() {
                Some(more) => {
                    line.push(' ');
                    line.push_str(more.trim());
                }
                None => break,
            }
        }
        if line.starts_with('[') {
            service = line == "[Service]";
        } else if let Some((key, value)) = line.split_once('=') {
            if service && key.trim() == "ExecStart" {
                let value = value.trim();
                found = (!value.is_empty()).then(|| value.to_owned());
            }
        }
    }
    found
}

/// A word for a unit file, quoted: spaces kept, and the `%` and `$` systemd
/// would read as its own taken literally.
fn unit_quote(word: &str) -> String {
    let escaped = word.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$");
    format!("\"{escaped}\"")
}

/// The drop-in that runs hypridle's own command on the owner's config.
fn idle_dropin_text(command: &str, conf: &std::path::Path) -> String {
    format!("[Service]\nExecStart=\nExecStart={command} -c {}\n", unit_quote(&conf.to_string_lossy()))
}

/// The owner's idle config and the drop-in that points hypridle at it.
fn idle_files() -> (PathBuf, PathBuf) {
    let conf = config_home().join("golem/hypridle.conf");
    let dropin = config_home().join("systemd/user/hypridle.service.d/50-golem-idle.conf");
    (conf, dropin)
}

/// hypridle's own command, from its unit FILE (2026-11-09). What
/// `systemctl show -p ExecStart` gives is the command in force, and once
/// the override is in that is the override's own: every dock start wrote
/// back the hypridle of the first pick, an update moved hypridle, the
/// store's collection took the old one, and hypridle no longer started —
/// no idle lock, and no lock before sleep either (its `before_sleep_cmd`).
fn hypridle_command() -> Option<String> {
    let out = Command::new("systemctl")
        .args(["--user", "show", "-p", "FragmentPath", "--value", "hypridle.service"])
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if path.is_empty() {
        return None;
    }
    unit_exec_start(&std::fs::read_to_string(path).ok()?)
}

/// The last idle change handed to a thread: an older one still waiting
/// leaves the files to it.
static IDLE_LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static IDLE_ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Write (or, with `None`, remove) the owner's idle config and its drop-in,
/// then have hypridle take them. On a thread of its own: `systemctl` waits
/// on the session bus, never the UI thread's business.
fn write_idle(this: u64, conf_text: Option<String>) {
    let _one = IDLE_ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if IDLE_LAST.load(std::sync::atomic::Ordering::SeqCst) != this {
        return;
    }
    let (conf, dropin) = idle_files();
    match conf_text.map(|text| (text, hypridle_command())) {
        Some((text, Some(command))) => {
            crate::persist::write_text("idle config", &conf, &text);
            crate::persist::write_text("idle drop-in", &dropin, &idle_dropin_text(&command, &conf));
        }
        other => {
            if other.is_some() {
                // The system's own steps beat a drop-in that may name a
                // hypridle the store no longer has.
                warn!("gear: cannot find hypridle's own command; the system's idle times stay");
            }
            let _ = std::fs::remove_file(&dropin);
            let _ = std::fs::remove_file(&conf);
        }
    }
    let _ = Command::new("systemctl").args(["--user", "daemon-reload"]).output();
    // A hypridle that died on a command gone from the store sits failed, and
    // try-restart leaves a failed unit alone. (Under caffeine it is stopped,
    // not failed; and its condition keeps it off even if started.)
    let failed = Command::new("systemctl")
        .args(["--user", "is-failed", "--quiet", "hypridle.service"])
        .status()
        .is_ok_and(|s| s.success());
    let verb = if failed { "restart" } else { "try-restart" };
    let _ = Command::new("systemctl").args(["--user", verb, "hypridle.service"]).output();
}

/// An ambient light sensor the kernel exposes through iio, the kind
/// `golem-autobrightness` reads.
fn has_light_sensor() -> bool {
    std::fs::read_dir("/sys/bus/iio/devices").is_ok_and(|dir| {
        dir.flatten().any(|d| {
            let p = d.path();
            p.join("in_illuminance_raw").exists() || p.join("in_illuminance_input").exists()
        })
    })
}

/// Whether the brightness can follow the room here: the system has
/// `autobrightness` and the machine a light sensor (asked once a run).
pub(crate) fn autobright_can() -> bool {
    static CAN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CAN.get_or_init(|| crate::launch::on_path(&crate::launch::system_tool("autobrightness")) && has_light_sensor())
}

/// Whether it follows the room now.
pub(crate) fn autobright_on() -> bool {
    !App::autobright_off_path().exists()
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"),
        PathBuf::from,
    )
}

pub(crate) fn idle_base_text() -> Option<String> {
    std::fs::read_to_string(config_home().join("hypr/hypridle.conf")).ok()
}

/// Run a command to its end on a thread of its own (so it is reaped and the
/// event loop never waits for it): [`crate::launch::run_detached`].
fn run_detached(bin: impl Into<String>, args: Vec<String>) {
    crate::launch::run_detached(bin, args);
}

impl App {
    fn sys_send(&mut self, cmd: SysCommand) {
        if self.gear.pages.sys.is_none() {
            let (tx, rx) = calloop::channel::channel::<SysEvent>();
            let _ = self.loop_handle.insert_source(rx, |ev, _, app: &mut App| {
                if let calloop::channel::Event::Msg(e) = ev {
                    app.on_sys_event(e);
                }
            });
            self.gear.pages.sys = Some(crate::sys::spawn(tx));
        }
        if let Some(h) = &self.gear.pages.sys {
            h.send(cmd);
        }
    }

    /// Start or stop the worker's polling for the page on screen.
    pub(crate) fn pages_sync(&mut self, page: Option<PageKind>) {
        let want = sys_page_of(page);
        self.gear.pages.view = PView::List;
        self.gear.quick.output_page = false;
        self.gear.quick.eq_page = false;
        self.gear.quick.pods_page = false;
        if want.is_none() && self.gear.pages.sys.is_none() {
            return;
        }
        if want.is_some() {
            self.sys_send_windows();
        }
        self.sys_send(SysCommand::Watch(want));
    }

    fn sys_send_windows(&mut self) {
        let windows = crate::hypr::window_pids();
        self.sys_send(SysCommand::Windows(windows));
    }

    fn on_sys_event(&mut self, ev: SysEvent) {
        match ev {
            SysEvent::Machine(m) => self.gear.pages.machine = m,
            SysEvent::Live(live) => {
                let p = &mut self.gear.pages;
                p.cpu_hist.push(live.cpu);
                if p.cpu_hist.len() > HIST_LEN {
                    p.cpu_hist.remove(0);
                }
                p.live = *live;
                let gpu = self.brain.as_ref().and_then(|c| c.metrics.gpu_usage_pct);
                if let Some(g) = gpu {
                    let p = &mut self.gear.pages;
                    p.gpu_hist.push(g);
                    if p.gpu_hist.len() > HIST_LEN {
                        p.gpu_hist.remove(0);
                    }
                }
                self.resolve_app_names();
                // The next reading groups processes by the windows of now.
                self.sys_send_windows();
            }
            SysEvent::Disk(d) => {
                let before: Vec<(String, u64)> = self.gear.pages.disk.drives.iter().map(|d| (d.kname.clone(), d.size)).collect();
                self.gear.pages.disk = *d;
                let now: Vec<(String, u64)> = self.gear.pages.disk.drives.iter().map(|d| (d.kname.clone(), d.size)).collect();
                // (The drives changed under a "Click again": asked anew.)
                if before != now {
                    self.gear.arm = None;
                }
                self.pages_drive_resolve();
            }
            SysEvent::Cleaned { freed } => {
                info!("gear: cleaned, {freed} bytes freed");
                self.gear.pages.cleaning = false;
                self.gear.pages.freed = Some(freed);
                self.update_stats_reveal();
            }
            SysEvent::Erase { pct, ok } => {
                self.gear.pages.erase = match (pct, ok) {
                    (Some(p), _) => Erase::Running(p),
                    (None, true) => Erase::Done,
                    (None, false) => Erase::Refused,
                };
                if pct.is_none() {
                    self.update_stats_reveal();
                }
            }
        }
        self.gear_changed();
    }

    /// Give every window class the name the dock shows for that app.
    fn resolve_app_names(&mut self) {
        // (Its key, what to find it by.)
        let missing: Vec<(String, String)> = self
            .gear
            .pages
            .live
            .apps
            .iter()
            .filter(|a| !a.system && !self.gear.pages.names.contains_key(&a.key))
            // (An app with no window has no class: it is looked up by what
            // its first process is called, as its Exec names it.)
            .map(|a| (a.key.clone(), if a.scope.is_some() { a.name.clone() } else { a.key.clone() }))
            .collect();
        if missing.is_empty() {
            return;
        }
        let mut by_class: HashMap<String, &str> = HashMap::new();
        for (entry, &kind) in self.entries.iter().zip(&self.kinds) {
            for key in Self::app_match_keys(entry, kind) {
                by_class.entry(key).or_insert(entry.name.as_str());
            }
        }
        for (key, find) in missing {
            let name = by_class
                .get(&find.to_lowercase())
                .map_or_else(|| find.clone(), |n| (*n).to_owned());
            self.gear.pages.names.insert(key, name);
        }
    }

    fn app_name(&self, a: &AppUse) -> String {
        self.gear
            .pages
            .names
            .get(&a.key)
            .cloned()
            .unwrap_or_else(|| a.key.clone())
    }

    fn app(&self, key: &str) -> Option<&AppUse> {
        self.gear.pages.live.apps.iter().find(|a| a.key == key)
    }

    pub(crate) fn pages_can_search(&self) -> bool {
        // (The page on the engine: the box's, or the one Controls hosts.)
        matches!(self.gear_page(), Some(PageKind::Cpu | PageKind::Ram))
            && self.gear.pages.view == PView::List
    }

    /// `exec`, started on the fast graphics card when the owner asked for
    /// that app to be.
    pub(crate) fn gpu_exec(&self, id: &str, exec: String) -> String {
        if self.settings.gpu_fast.iter().any(|a| a == id) {
            format!("{FAST_CARD_ENV}{exec}")
        } else {
            exec
        }
    }

    /// The saver that comes on by itself when the battery runs low, and goes
    /// back when it no longer is. Called on every reading of the battery.
    pub(crate) fn battery_watch(&mut self, pct: Option<u8>, charging: bool) {
        let Some(pct) = pct else { return };
        if !self.settings.battery_saver_off && !charging && pct <= SAVER_AT {
            if self.gear.pages.saver_from.is_none() {
                let from = self
                    .gear
                    .pages
                    .live
                    .profile
                    .clone()
                    .unwrap_or_else(|| "balanced".into());
                info!("gear: battery at {pct}% — saver on (was {from})");
                self.gear.pages.saver_from = Some(from);
                self.sys_send(SysCommand::Profile { mode: "power-saver".into(), picked: false });
            }
        } else if let Some(from) = self.gear.pages.saver_from.take() {
            info!("gear: battery no longer low — back to {from}");
            self.sys_send(SysCommand::Profile { mode: from, picked: false });
        }
    }

    /// Put the owner's standing choices back after a start: the idle times
    /// and the lid.
    pub(crate) fn pages_startup(&mut self) {
        // An erase the dock did not live to finish leaves its file behind,
        // holding the very space it was writing over.
        crate::sys::remove_erase_leftover();
        // A drop-in with no choice behind it goes too (2026-11-09: the
        // system's own numbers, once kept, held one up for good).
        if self.settings.screen_off_secs.is_some() || self.settings.sleep_secs.is_some() || self.settings.lock_secs.is_some() || idle_files().1.exists() {
            self.apply_idle();
        }
        if self.settings.lid_nothing {
            self.hold_lid(true);
        }
    }

    fn caffeine_path() -> PathBuf {
        config_home().join("golem/caffeine")
    }

    fn autobright_off_path() -> PathBuf {
        config_home().join("golem/autobrightness-off")
    }

    fn caffeine_on() -> bool {
        Self::caffeine_path().exists()
    }


    /// Write the idle config with the owner's times and point hypridle at it
    /// (a drop-in on its unit); with no choice left, both are removed.
    pub(crate) fn apply_idle(&mut self) {
        let Some(base) = idle_base_text() else { return };
        let (base_screen, base_sleep) = idle_base(&base);
        let base_lock = idle_lock_base(&base);
        let picked = (self.settings.screen_off_secs, self.settings.sleep_secs, self.settings.lock_secs);
        let (screen, sleep, lock) = (idle_own(picked.0, base_screen), idle_own(picked.1, base_sleep), idle_own(picked.2, base_lock));
        if (screen, sleep, lock) != picked {
            (self.settings.screen_off_secs, self.settings.sleep_secs, self.settings.lock_secs) = (screen, sleep, lock);
            self.settings.save();
        }
        // The lock as written: no later than the screen goes off.
        let lock_at = idle_lock_at(lock.or(base_lock).unwrap_or(0), screen.or(base_screen).unwrap_or(0));
        let lock = (lock_at != base_lock.unwrap_or(0)).then_some(lock_at);
        let text = (screen.is_some() || sleep.is_some() || lock.is_some()).then(|| idle_with_lock(&base, screen, sleep, lock));
        let this = IDLE_LAST.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let _ = std::thread::Builder::new()
            .name("gear-idle".into())
            .spawn(move || write_idle(this, text));
    }

    /// Hold (or let go of) the inhibitor that makes closing the lid do nothing.
    pub(crate) fn hold_lid(&mut self, hold: bool) {
        if let Some(mut child) = self.gear.pages.lid_guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if !hold {
            return;
        }
        match Command::new("systemd-inhibit")
            .args([
                "--what=handle-lid-switch",
                "--who=Golem",
                "--why=The lid is set to do nothing",
                "--mode=block",
                "sleep",
                "infinity",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => self.gear.pages.lid_guard = Some(child),
            Err(e) => warn!("gear: cannot hold the lid: {e}"),
        }
    }

    // --- the views -----------------------------------------------------------

    pub(crate) fn pages_view(&self, kind: PageKind) -> View {
        let p = &self.gear.pages;
        match (&p.view, kind) {
            (PView::App(key), _) => self.app_detail_view(key),
            (PView::Health, _) => self.health_view(),
            (PView::Card(i), _) => self.card_view(*i),
            (PView::Folder(i), _) => self.folder_view(*i),
            (PView::Clean, _) => self.clean_view(),
            (PView::Drive(i), _) => self.drive_view(*i),
            (PView::Format(i), _) => self.format_view(*i),
            (PView::Video, _) => self.video_view(),
            (PView::List, PageKind::Gear) if self.gear.quick.eq_page => self.quick_eq_view(),
            (PView::List, PageKind::Gear) if self.gear.quick.pods_page => self.quick_pods_view(),
            (PView::List, PageKind::Gear) if self.gear.quick.output_page => self.quick_output_view(),
            (PView::List, PageKind::Gear) => self.machine_view(),
            // This computer, as a setting of the control panel's.
            (PView::List, PageKind::About) => self.about_view(),
            (PView::List, PageKind::Disk) => self.disk_view(),
            (PView::List, PageKind::Cpu) => self.cpu_view(),
            (PView::List, PageKind::Ram) => self.ram_view(),
            (PView::List, PageKind::Gpu) => self.gpu_view(),
            (PView::List, PageKind::Battery) => self.battery_view(),
            _ => View::default(),
        }
    }

    /// Rows for the apps, sorted by `metric`, with what `label` says of each.
    fn app_rows(
        &self,
        metric: impl Fn(&AppUse) -> f64,
        label: impl Fn(&AppUse) -> String,
    ) -> Vec<Item> {
        let p = &self.gear.pages;
        let query = self.search_query();
        let mut apps: Vec<&AppUse> = p
            .live
            .apps
            .iter()
            .filter(|a| !a.system || p.show_system)
            .filter(|a| query.is_empty() || self.app_name(a).to_lowercase().contains(&query))
            .collect();
        apps.sort_by(|a, b| {
            metric(b)
                .total_cmp(&metric(a))
                .then_with(|| a.key.cmp(&b.key))
        });
        // The system runs hundreds of small things; the busiest are the story.
        let cap = if p.show_system { 24 } else { usize::MAX };
        let mut rows: Vec<Item> = apps
            .into_iter()
            .take(cap)
            .map(|a| {
                let name = self.app_name(a);
                row_with(
                    row(Some(monogram(&name)), name, app_sub(a)),
                    sys(SysHit::App(a.key.clone())),
                    app_row_action(a),
                    Trail::Text(label(a)),
                    Tone::Normal,
                )
            })
            .collect();
        if rows.is_empty() {
            rows.push(head(if query.is_empty() {
                tr("Nothing is open")
            } else {
                tr("No app matches")
            }));
        }
        rows
    }

    fn system_toggle(&self) -> Item {
        Item::Toggle {
            hit: sys(SysHit::SystemTasks),
            label: tr("Show system tasks").into(),
            hint: tr("What the system itself is running").into(),
            on: self.gear.pages.show_system,
        }
    }

    fn cpu_view(&self) -> View {
        let p = &self.gear.pages;
        let l = &p.live;
        let hot = l.temp.is_some_and(|t| t >= 92.0);
        let mut parts = vec![format!("{:.0}%", l.cpu)];
        if let Some(t) = l.temp {
            parts.push(format!("{t:.0} °C"));
        }
        parts.push(crate::i18n::fill(tr("{0} cores"), &[("0", &p.machine.cores)]));
        let status = row_with(
            row(
                Some(G_CPU),
                tr("Processor"),
                if hot {
                    tr("Running hot, so it slows itself down").to_owned()
                } else {
                    parts.join(" · ")
                },
            ),
            Hit::None,
            None,
            Trail::None,
            if hot { Tone::Warn } else { Tone::Normal },
        );
        let mut items = vec![
            status,
            Item::Graph(p.cpu_hist.clone()),
            Item::Cores(l.cores.clone()),
        ];
        // The mode chosen here as on the battery's page (it wore a pencil and
        // only went there).
        if let Some(profile) = &l.profile {
            items.push(self.mode_choice(profile));
            items.push(Item::Note(mode_note(profile).into()));
        }
        items.push(head(tr("Using the processor")));
        items.extend(self.app_rows(|a| f64::from(a.cpu), |a| format!("{:.0}%", a.cpu)));
        items.push(self.system_toggle());
        View {
            items,
            zebra: true,
            ..View::default()
        }
    }

    fn ram_view(&self) -> View {
        let l = &self.gear.pages.live;
        let total = l.mem_total.max(1);
        let tight = (l.mem_free + l.mem_cache) as f32 / total as f32 <= MEM_TIGHT;
        let status = row_with(
            row(
                Some(G_RAM),
                tr("Memory"),
                if tight {
                    tr("Almost full. Apps may slow down").to_owned()
                } else {
                    crate::i18n::fill(tr("{0} of {1} in use"), &[("0", &(size_text(l.mem_apps))), ("1", &(size_text(l.mem_total)))])
                },
            ),
            Hit::None,
            None,
            Trail::None,
            if tight { Tone::Warn } else { Tone::Normal },
        );
        let seg = |name: &str, bytes: u64, opacity: f32| {
            (
                format!("{name} {}", size_text(bytes)),
                bytes as f32,
                opacity,
            )
        };
        let mut items = vec![
            status,
            Item::Bar(vec![
                seg(tr("Apps"), l.mem_apps, 1.0),
                seg(tr("Kept ready"), l.mem_cache, 0.5),
                seg(tr("Free"), l.mem_free, 0.16),
            ]),
        ];
        if let Some((orig, compr)) = l.packed {
            items.push(kv(
                tr("Packed away"),
                if orig < 64 * 1024 * 1024 {
                    tr("Nothing. There is room").to_owned()
                } else {
                    crate::i18n::fill(tr("{0} squeezed into {1}"), &[("0", &(size_text(orig))), ("1", &(size_text(compr)))])
                },
            ));
        }
        if tight {
            if let Some(big) = l.apps.iter().filter(|a| !a.system && a.scope.is_none()).max_by_key(|a| a.mem) {
                items.push(row_with(
                    row(
                        Some(G_BOLT),
                        crate::i18n::fill(tr("Close {0}"), &[("0", &(self.app_name(big)))]),
                        crate::i18n::fill(tr("Frees about {0}"), &[("0", &(size_text(big.mem)))]),
                    ),
                    sys(SysHit::AppClose(big.key.clone())),
                    None,
                    Trail::None,
                    Tone::Normal,
                ));
            }
        }
        items.push(head(tr("Using the most memory")));
        items.extend(self.app_rows(|a| a.mem as f64, |a| size_text(a.mem)));
        items.push(self.system_toggle());
        View {
            items,
            zebra: true,
            ..View::default()
        }
    }

    fn mode_choice(&self, current: &str) -> Item {
        Item::Choice {
            key: tr("Mode").into(),
            opts: self
                .gear
                .pages
                .live
                .profiles
                .iter()
                .map(|p| {
                    (
                        sys(SysHit::Mode(p.clone())),
                        mode_name(p).to_owned(),
                        p == current,
                    )
                })
                .collect(),
        }
    }

    fn battery_view(&self) -> View {
        let p = &self.gear.pages;
        let l = &p.live;
        let Some(b) = &l.battery else {
            return View {
                items: vec![row(
                    Some(G_BATTERY),
                    tr("Battery"),
                    tr("No battery in this computer"),
                )],
                ..View::default()
            };
        };
        let low = !b.charging && !b.full && b.pct <= SAVER_AT;
        let time = b.minutes.map(|m| span_text(u64::from(m)));
        let state = if b.charging {
            time.map_or(tr("charging").to_owned(), |t| crate::i18n::fill(tr("charging · full in {t}"), &[("t", &t)]))
        } else if b.full {
            tr("plugged in").to_owned()
        } else {
            time.map_or(tr("on battery").to_owned(), |t| crate::i18n::fill(tr("about {t} left"), &[("t", &t)]))
        };
        let mut items = vec![row_with(
            row(
                Some(if b.charging { G_BOLT } else { G_BATTERY }),
                tr("Battery"),
                format!("{}% · {state}", b.pct),
            ),
            Hit::None,
            None,
            Trail::None,
            if low { Tone::Warn } else { Tone::Normal },
        )];
        if let Some(profile) = &l.profile {
            items.push(self.mode_choice(profile));
            items.push(Item::Note(
                if p.saver_from.is_some() {
                    tr("On Saver because the battery is low")
                } else {
                    mode_note(profile)
                }
                .into(),
            ));
            if l.profiles.iter().any(|p| p == "power-saver") {
                items.push(Item::Toggle {
                    hit: sys(SysHit::AutoSaver),
                    label: tr("Save battery when low").into(),
                    hint: crate::i18n::fill(tr("Switches to Saver below {SAVER_AT}%"), &[("SAVER_AT", &SAVER_AT)]),
                    on: !self.settings.battery_saver_off,
                });
            }
        }
        if let Some(held) = b.limit {
            items.push(Item::Toggle {
                hit: sys(SysHit::ChargeLimit),
                label: tr("Stop charging at 80%").into(),
                hint: tr("Keeps the battery healthy for more years").into(),
                on: held,
            });
        }
        items.extend(self.idle_rows());
        if b.design_wh > 1.0 {
            let health = (100.0 * b.full_wh / b.design_wh).round().clamp(0.0, 100.0) as u8;
            items.push(row_with(
                row(
                    Some(G_INFO),
                    tr("Battery health"),
                    crate::i18n::fill(tr("{0}. Holds {health}% of what it did new"), &[("0", &(health_word(health))), ("health", &health)]),
                ),
                sys(SysHit::Health),
                Some((sys(SysHit::Health), crate::gear::G_GO)),
                Trail::None,
                if health < 60 {
                    Tone::Warn
                } else {
                    Tone::Normal
                },
            ));
        }
        items.push(head(tr("Using the most power")));
        items.extend(self.app_rows(|a| f64::from(a.cpu), |a| format!("{:.0}%", a.cpu)));
        View {
            items,
            zebra: true,
            ..View::default()
        }
    }

    /// When the screen goes dark, when the computer sleeps, what the lid does:
    /// on the battery page, or on the gear's own where a machine has none.
    fn idle_rows(&self) -> Vec<Item> {
        let mut items = Vec::new();
        if let Some(base) = idle_base_text() {
            let (base_screen, base_sleep) = idle_base(&base);
            let pills = |base: Option<u32>,
                         picked: Option<u32>,
                         stops: [u32; 2],
                         hit: fn(u32) -> SysHit| {
                let current = picked.or(base);
                let mut secs: Vec<u32> = stops.into_iter().chain(base).collect();
                secs.sort_unstable();
                secs.dedup();
                secs.push(0);
                secs.into_iter()
                    .map(|s| {
                        let label = if s == 0 {
                            tr("Never").to_owned()
                        } else {
                            span_text(u64::from(s / 60))
                        };
                        (sys(hit(s)), label, current == Some(s))
                    })
                    .collect::<Vec<_>>()
            };
            if base_screen.is_some() {
                items.push(Item::Choice {
                    key: tr("Screen").into(),
                    opts: pills(
                        base_screen,
                        self.settings.screen_off_secs,
                        [120, 900],
                        SysHit::ScreenOff,
                    ),
                });
            }
            if base_sleep.is_some() {
                items.push(Item::Choice {
                    key: tr("Sleep").into(),
                    opts: pills(
                        base_sleep,
                        self.settings.sleep_secs,
                        [1800, 3600],
                        SysHit::SleepAfter,
                    ),
                });
            }
        }
        if std::path::Path::new("/proc/acpi/button/lid").exists() {
            let nothing = self.settings.lid_nothing;
            items.push(Item::Choice {
                key: tr("Lid").into(),
                opts: vec![
                    (sys(SysHit::Lid(false)), tr("Sleep").into(), !nothing),
                    (sys(SysHit::Lid(true)), tr("Nothing").into(), nothing),
                ],
            });
        }
        items
    }

    fn health_view(&self) -> View {
        let Some(b) = &self.gear.pages.live.battery else {
            return back_only(Vec::new());
        };
        let health = (100.0 * b.full_wh / b.design_wh.max(0.1))
            .round()
            .clamp(0.0, 100.0) as u8;
        let mut items = vec![
            Item::Card {
                glyph: G_BATTERY,
                title: tr("Battery health").into(),
                sub: health_word(health).into(),
                extra: Extra::Meter(health, crate::i18n::fill(tr("Holds {health}% of what it did new"), &[("health", &health)])),
                rename: None,
            },
            kv(tr("Holds now"), format!("{:.1} Wh", b.full_wh)),
            kv(tr("When new"), format!("{:.1} Wh", b.design_wh)),
        ];
        if let Some(c) = b.cycles {
            items.push(kv(tr("Cycles"), c.to_string()));
        }
        if b.watts > 0.3 {
            items.push(kv(
                if b.charging { tr("Charging at") } else { tr("Using") },
                format!("{:.1} W", b.watts),
            ));
        }
        items.push(Item::Note(tr("A battery counts as worn at about 80%.").into()));
        back_only(items)
    }

    fn app_detail_view(&self, key: &str) -> View {
        let Some(a) = self.app(key) else {
            return back_only(vec![Item::Empty(tr("It is closed now").into())]);
        };
        let name = self.app_name(a);
        let mut strip = vec![btn(Hit::Back, G_BACK)];
        if !a.system {
            // (An app with no window has nothing to close: Force quit only.)
            if a.scope.is_none() {
                strip.push(btn(sys(SysHit::AppClose(a.key.clone())), G_TIMES));
            }
            strip.push(btn(sys(SysHit::AskKill(a.key.clone())), G_BOLT));
        }
        let mut items = vec![
            Item::Card {
                glyph: monogram(&name),
                title: name,
                sub: app_sub(a),
                extra: Extra::None,
                rename: None,
            },
            kv(tr("Processor"), format!("{:.0}%", a.cpu)),
            kv(tr("Memory"), size_text(a.mem)),
            kv(
                tr("Made of"),
                match a.pids.len() {
                    1 => tr("1 process").to_owned(),
                    n => crate::i18n::fill(tr("{n} processes"), &[("n", &n)]),
                },
            ),
        ];
        if a.scope.is_some() {
            items.push(Item::Note(tr("It is running but has no window. If it is stuck, force quit it.").into()));
        }
        View {
            strip,
            items,
            sheet_from: Some(1),
            ..View::default()
        }
    }

    fn machine_view(&self) -> View {
        let p = &self.gear.pages;
        let m = &p.machine;
        // THE QUICK SETTINGS and nothing else (Max, 2026-11-07: "the banner
        // box should be the quick settings"): this computer's details, the
        // idle times and the machine's pages are Controls' own now
        // (`PageKind::About`, hosted there). SOUND AND SCREEN and the first
        // MODES (`quick.rs`), then the rest of the modes, each a row with its
        // switch (THE KIT: one idiom), and the way to the rest.
        let _ = (m, self.update_state());
        let mut items = self.quick_items();
        items.push(switch_row(
            G_PLANE,
            tr("Airplane mode"),
            tr("Wi-Fi and Bluetooth off"),
            self.settings.airplane,
            Hit::Airplane,
        ));
        if crate::launch::on_path(&crate::launch::system_tool("caffeine")) {
            items.push(switch_row(G_COFFEE, tr("Keep awake"), tr("No dimming, no sleep"), Self::caffeine_on(), sys(SysHit::Awake)));
        }
        items.push(switch_row(
            G_FLOAT,
            tr("Floating windows"),
            if self.floating_mode() { tr("Every window floats") } else { tr("Windows tile side by side") },
            self.floating_mode(),
            sys(SysHit::Float),
        ));
        if let Some(profile) = &p.live.profile {
            items.push(self.mode_choice(profile));
        }
        items.push(row_with(
            row(Some(G_COG), tr("More…"), tr("Screen, sound and the rest")),
            sys(SysHit::AllSettings),
            Some((sys(SysHit::AllSettings), crate::gear::G_GO)),
            Trail::None,
            Tone::Normal,
        ));
        View {
            items,
            // (The timer first: the power button's two behind it come out over
            // the lock and it — Max, 2026-11-04.)
            footer: vec![self.timer_btn(), btn(sys(SysHit::Lock), G_LOCK), self.power_btn()],
            zebra: true,
            ..View::default()
        }
    }

    /// The sleep timer's button: an hourglass — a click: the field, to type
    /// the time. While it runs, an X (a click cancels) with the countdown close
    /// beside it, words, no pill; a click on them edits the minutes. That is
    /// while the box is open: shut, the timer is on the banner (`timer_pill.rs`;
    /// Max, 2026-11-04: "que quede donde estaba antes, que pase al banner
    /// cuando se cierra la caja").
    fn timer_btn(&self) -> Btn {
        let Some(left) = self.sleep_timer_left() else {
            return btn(sys(SysHit::SleepTimer), G_TIMER);
        };
        Btn {
            hit: sys(SysHit::SleepTimer),
            glyph: G_TIMES,
            label: Some(crate::sleep_timer::countdown(left)),
            label_hit: Some(sys(SysHit::SleepTimerEdit)),
            ..Default::default()
        }
    }

    /// The sleep timer's time asked in the footer's field — while it runs,
    /// its whole minutes written, no seconds (Max, 2026-11-04).
    pub(crate) fn sleep_timer_ask(&mut self) {
        let text = self.sleep_timer_left().map(|s| crate::sleep_timer::whole_minutes(s).to_string()).unwrap_or_default();
        self.gear_ask(PField::SleepMinutes, self.timer_prompt(), G_TIMER, false, text);
    }

    /// The sleep timer's question, in the footer's field.
    fn timer_prompt(&self) -> &'static str {
        // (It hibernates; the words say "off": Max, 2026-11-04.)
        if self.power_hibernates() {
            tr("Turn off in how many minutes?")
        } else {
            tr("Sleep in how many minutes?")
        }
    }

    /// The power button (Max, 2026-11-03): hibernate, asked once; sleep and
    /// restart come out of it to its left while the pointer is on it, over the
    /// lock, which steps away meanwhile. It does not breathe here (Max: only
    /// the banner's). Where the machine cannot hibernate it is sleep, and only
    /// restart is behind it.
    fn power_btn(&self) -> Btn {
        let hibernates = self.power_hibernates();
        let (hit, glyph) = if hibernates {
            (sys(SysHit::AskHibernate), G_POWER)
        } else {
            (sys(SysHit::Sleep), G_MOON)
        };
        let mut behind = Vec::new();
        if hibernates {
            behind.push(btn(sys(SysHit::Sleep), G_MOON));
        }
        behind.push(btn(sys(SysHit::AskRestart), G_REFRESH));
        Btn {
            hit,
            glyph,
            behind,
            ..Default::default()
        }
    }

    /// Where the system stands, in words: Golem updates itself (no check, no
    /// button) and finishes at the next restart.
    fn update_state(&self) -> &'static str {
        let stale = self.brain.as_ref().is_some_and(|c| c.deploy.stale_generation);
        if self.gear.pages.live.updating {
            tr("Updating…")
        } else if stale {
            tr("Up to date after a restart")
        } else {
            tr("Up to date")
        }
    }

    fn about_view(&self) -> View {
        let p = &self.gear.pages;
        let m = &p.machine;
        let mut items = vec![Item::Card {
            glyph: G_LAPTOP,
            title: if m.host.is_empty() {
                tr("This computer").into()
            } else {
                m.host.clone()
            },
            sub: format!("{} · {}", m.os, self.update_state()),
            extra: Extra::None,
            rename: None,
        }];
        if !m.model.is_empty() {
            items.push(kv(tr("Model"), m.model.clone()));
        }
        items.push(kv(tr("Processor"), m.cpu.clone()));
        items.push(kv(tr("Memory"), size_text(m.mem_bytes)));
        if !m.cards.is_empty() {
            let names: Vec<&str> = m.cards.iter().map(|c| c.name.as_str()).collect();
            items.push(kv(tr("Graphics"), names.join(" · ")));
        }
        items.push(kv(tr("On for"), span_text(p.live.uptime_secs / 60)));
        back_only(items)
    }

    fn gpu_view(&self) -> View {
        let p = &self.gear.pages;
        let usage = self.brain.as_ref().and_then(|c| c.metrics.gpu_usage_pct);
        let cards = &p.machine.cards;
        let mut items = vec![row(
            Some(G_GPU),
            tr("Graphics"),
            usage.map_or_else(
                || match cards.len() {
                    1 => tr("1 graphics card").to_owned(),
                    n => crate::i18n::fill(tr("{n} graphics cards"), &[("n", &n)]),
                },
                |u| crate::i18n::fill(tr("{u}% busy"), &[("u", &format!("{:.0}", u))]),
            ),
        )];
        if usage.is_some() {
            items.push(Item::Graph(p.gpu_hist.clone()));
        }
        items.push(head(if cards.len() == 1 {
            tr("Graphics card")
        } else {
            tr("Graphics cards")
        }));
        for (i, c) in cards.iter().enumerate() {
            let awake = p.live.cards_awake.get(i).copied().unwrap_or(c.awake);
            let sub = if c.primary {
                tr("In use. Drives the screen")
            } else if awake {
                tr("Awake. An app is using it")
            } else {
                tr("Asleep. Wakes for apps that ask")
            };
            items.push(row_with(
                row(Some(G_GPU), c.name.clone(), sub),
                sys(SysHit::Card(i)),
                Some((sys(SysHit::Card(i)), crate::gear::G_GO)),
                if c.primary {
                    Trail::Glyph(G_CHECK)
                } else {
                    Trail::None
                },
                Tone::Normal,
            ));
        }
        if self.has_fast_card() {
            items.push(head(tr("Open with the fast card")));
            for id in &self.settings.gpu_fast {
                let name = self
                    .entries
                    .iter()
                    .find(|e| &e.id == id)
                    .map_or_else(|| id.clone(), |e| e.name.clone());
                // (An app on the list, not a switch that is always on: THE KIT.
                // The can, on hover, takes it off the list.)
                items.push(row_with(
                    row(Some(monogram(&name)), name, ""),
                    Hit::None,
                    Some((sys(SysHit::Fast(id.clone())), G_TRASH)),
                    Trail::None,
                    Tone::Normal,
                ));
            }
            items.push(row_with(
                row(
                    Some(G_PLUS),
                    tr("Add an app"),
                    tr("It opens on the fast card from then on"),
                ),
                sys(SysHit::FastAdd),
                None,
                Trail::None,
                Tone::Normal,
            ));
        }
        if !p.machine.video.is_empty() {
            let on_card = p.machine.video.iter().filter(|(_, ok)| *ok).count();
            items.push(row_with(
                row(
                    Some(G_FILM),
                    tr("Video playback"),
                    if on_card > 0 {
                        tr("Decoded by the graphics card")
                    } else {
                        tr("Decoded by the processor")
                    },
                ),
                sys(SysHit::Video),
                Some((sys(SysHit::Video), crate::gear::G_GO)),
                Trail::None,
                Tone::Normal,
            ));
        }
        let light = crate::display::GolemSettings::load().light_effects;
        items.push(head(tr("Looks")));
        items.push(Item::Choice {
            key: tr("Effects").into(),
            opts: vec![
                (sys(SysHit::Effects(false)), tr("Full").into(), !light),
                (sys(SysHit::Effects(true)), crate::i18n::trc("Light|effects").into(), light),
            ],
        });
        items.push(Item::Note(
            if light {
                tr("No blur. For weak graphics and long battery")
            } else {
                tr("Blur and glass everywhere")
            }
            .into(),
        ));
        View {
            items,
            zebra: true,
            ..View::default()
        }
    }

    /// A second card that sleeps until asked: the case "open with the fast
    /// card" exists for.
    fn has_fast_card(&self) -> bool {
        let cards = &self.gear.pages.machine.cards;
        cards.len() > 1 && cards.iter().any(|c| !c.primary && c.driver == "nvidia")
    }

    fn card_view(&self, i: usize) -> View {
        let p = &self.gear.pages;
        let Some(c) = p.machine.cards.get(i) else {
            return back_only(Vec::new());
        };
        let awake = p.live.cards_awake.get(i).copied().unwrap_or(c.awake);
        back_only(vec![
            Item::Card {
                glyph: G_GPU,
                title: c.name.clone(),
                sub: if c.primary {
                    tr("In use").into()
                } else if awake {
                    tr("Awake").into()
                } else {
                    tr("Asleep").into()
                },
                extra: Extra::None,
                rename: None,
            },
            kv(
                tr("Role"),
                if c.primary {
                    tr("Drives the screen")
                } else {
                    tr("Wakes for apps that ask for it")
                },
            ),
            kv(tr("Driver"), c.driver.clone()),
        ])
    }

    fn disk_view(&self) -> View {
        let p = &self.gear.pages;
        let d = &p.disk;
        let failing = d.drives.iter().any(|x| x.system && x.failing == Some(true));
        let mut items = vec![row_with(
            row(
                Some(G_DISK),
                tr("Storage"),
                if failing {
                    tr("This drive is failing. Back up now").to_owned()
                } else if d.total == 0 {
                    tr("Reading…").to_owned()
                } else {
                    crate::i18n::fill(tr("{0} of {1} used"), &[("0", &(size_text(d.used))), ("1", &(size_text(d.total)))])
                },
            ),
            Hit::None,
            None,
            Trail::None,
            if failing { Tone::Warn } else { Tone::Normal },
        )];
        if d.measured {
            let mut segs = vec![(
                crate::i18n::fill(tr("Apps and system {0}"), &[("0", &(size_text(d.system_bytes)))]),
                d.system_bytes as f32,
                1.0,
            )];
            let fade = [0.8, 0.64, 0.5, 0.38, 0.3];
            for (i, f) in d.folders.iter().enumerate() {
                segs.push((
                    format!("{} {}", f.name, size_text(f.bytes)),
                    f.bytes as f32,
                    fade[i.min(4)],
                ));
            }
            segs.push((
                crate::i18n::fill(tr("Everything else {0}"), &[("0", &(size_text(d.other_bytes)))]),
                d.other_bytes as f32,
                0.22,
            ));
            items.push(Item::Bar(segs));
            items.push(row_with(
                row(Some(G_COG), tr("Apps and system"), ""),
                Hit::None,
                None,
                Trail::Text(size_text(d.system_bytes)),
                Tone::Normal,
            ));
            for (i, f) in d.folders.iter().enumerate() {
                items.push(row_with(
                    row(Some(G_FOLDER), f.name.clone(), ""),
                    sys(SysHit::Folder(i)),
                    Some((sys(SysHit::Folder(i)), crate::gear::G_GO)),
                    Trail::Text(size_text(f.bytes)),
                    Tone::Normal,
                ));
            }
            items.push(row_with(
                row(Some(G_FOLDER), tr("Everything else"), ""),
                Hit::None,
                None,
                Trail::Text(size_text(d.other_bytes)),
                Tone::Normal,
            ));
            items.push(head(tr("Free up space")));
            let known: u64 = d.junk.iter().filter_map(|(_, b)| *b).sum();
            items.push(row_with(
                row(
                    Some(G_TRASH),
                    tr("Clean up"),
                    match p.freed {
                        Some(f) if known < 64 * 1024 * 1024 => {
                            crate::i18n::fill(tr("Clean. {0} freed"), &[("0", &(size_text(f)))])
                        }
                        _ => crate::i18n::fill(tr("About {0} can go: trash and caches"), &[("0", &(size_text(known)))]),
                    },
                ),
                sys(SysHit::Clean),
                Some((sys(SysHit::Clean), crate::gear::G_GO)),
                Trail::None,
                Tone::Normal,
            ));
        } else {
            items.push(Item::Heading {
                text: tr("Measuring what fills it…").into(),
                busy: true,
            });
        }
        items.push(head(tr("Drives")));
        for (i, x) in d.drives.iter().enumerate() {
            let kind = if x.rotational { tr("spinning disk") } else { "SSD" };
            if x.removable {
                items.push(row_with(
                    row(Some(G_USB), x.name.clone(), self.ext_status(x)),
                    sys(SysHit::Drive(i)),
                    Some((sys(SysHit::Eject(i)), G_EJECT)),
                    Trail::None,
                    if p.drive_busy.is_some() {
                        Tone::Busy
                    } else {
                        Tone::Normal
                    },
                ));
            } else {
                let bad = x.failing == Some(true);
                items.push(row_with(
                    row(
                        Some(G_DISK),
                        x.name.clone(),
                        if bad {
                            tr("Failing. Back up now").to_owned()
                        } else {
                            let health = if x.failing == Some(false) {
                                tr("Healthy · ")
                            } else {
                                ""
                            };
                            format!("{health}{} {kind}", size_text(x.size))
                        },
                    ),
                    sys(SysHit::Drive(i)),
                    Some((sys(SysHit::Drive(i)), crate::gear::G_GO)),
                    Trail::None,
                    if bad { Tone::Warn } else { Tone::Normal },
                ));
            }
        }
        View {
            items,
            zebra: true,
            ..View::default()
        }
    }

    fn folder_view(&self, i: usize) -> View {
        let Some(f) = self.gear.pages.disk.folders.get(i) else {
            return back_only(Vec::new());
        };
        let mut items = vec![
            Item::Card {
                glyph: G_FOLDER,
                title: f.name.clone(),
                sub: size_text(f.bytes),
                extra: Extra::None,
                rename: None,
            },
            head(tr("The biggest things in it")),
        ];
        for (name, bytes) in &f.top {
            items.push(row_with(
                row(None, name.clone(), ""),
                sys(SysHit::OpenPath(f.path.join(name))),
                None,
                Trail::Text(size_text(*bytes)),
                Tone::Normal,
            ));
        }
        View {
            strip: vec![
                btn(Hit::Back, G_BACK),
                btn(sys(SysHit::OpenFolder(i)), G_FOLDER),
            ],
            items,
            sheet_from: Some(1),
            ..View::default()
        }
    }

    fn junk_bytes(&self, only_chosen: bool) -> u64 {
        let p = &self.gear.pages;
        p.disk
            .junk
            .iter()
            .filter(|(j, _)| !only_chosen || self.junk_chosen(*j))
            .filter_map(|(_, b)| *b)
            .sum()
    }

    fn junk_chosen(&self, j: Junk) -> bool {
        let p = &self.gear.pages;
        let browser_open = j == Junk::Browser && p.disk.browser_running;
        !(p.junk_off.contains(&j) || browser_open)
    }

    fn clean_view(&self) -> View {
        let p = &self.gear.pages;
        let chosen = self.junk_bytes(true);
        let any = Junk::ALL.iter().any(|j| self.junk_chosen(*j));
        let mut items = vec![Item::Card {
            glyph: G_TRASH,
            title: tr("Clean up").into(),
            sub: if p.cleaning {
                tr("Cleaning…").into()
            } else if let Some(f) = p.freed {
                crate::i18n::fill(tr("Done. {0} freed"), &[("0", &(size_text(f)))])
            } else if any {
                crate::i18n::fill(tr("{0} chosen"), &[("0", &(size_text(chosen)))])
            } else {
                tr("Nothing chosen").into()
            },
            extra: Extra::None,
            rename: None,
        }];
        for (j, bytes) in p
            .disk
            .junk
            .iter()
            .filter(|(j, _)| *j != Junk::System || p.machine.has_system_clean)
        {
            let (name, hint) = match j {
                Junk::Trash => (tr("Trash"), tr("Files you already threw away")),
                Junk::Caches => (tr("App caches and thumbnails"), tr("Apps rebuild them as needed")),
                Junk::Browser if p.disk.browser_running => {
                    (tr("Browser cache"), tr("Close the browser first"))
                }
                Junk::Browser => (tr("Browser cache"), tr("Pages load a little slower once")),
                Junk::Store => (tr("Unused system files"), tr("What no system version still needs")),
                Junk::System => (
                    tr("Old system versions and logs"),
                    tr("Keeps the last two versions"),
                ),
            };
            items.push(Item::Toggle {
                hit: sys(SysHit::Junk(*j)),
                label: bytes
                    .map_or_else(|| name.to_owned(), |b| format!("{name} · {}", size_text(b))),
                hint: hint.into(),
                on: self.junk_chosen(*j),
            });
        }
        items.push(row_with(
            row(
                Some(G_CHECK),
                if p.cleaning {
                    tr("Cleaning…")
                } else {
                    tr("Clean now")
                },
                if p.cleaning {
                    String::new()
                } else if p.freed.is_some() && chosen < 1024 * 1024 {
                    tr("Nothing left to clean").to_owned()
                } else if any {
                    crate::i18n::fill(tr("Frees {0} or more"), &[("0", &(size_text(chosen)))])
                } else {
                    tr("Choose something above").to_owned()
                },
            ),
            if any && !p.cleaning {
                sys(SysHit::AskClean)
            } else {
                Hit::None
            },
            None,
            Trail::None,
            if p.cleaning { Tone::Busy } else { Tone::Normal },
        ));
        if let Some(i) = p.disk.folders.iter().position(|f| f.name == "Downloads") {
            items.push(head(tr("Yours to decide")));
            items.push(row_with(
                row(
                    Some(G_FOLDER),
                    crate::i18n::fill(tr("Downloads · {0}"), &[("0", &(size_text(p.disk.folders[i].bytes)))]),
                    tr("Your files. Opens the folder, deletes nothing"),
                ),
                sys(SysHit::OpenFolder(i)),
                None,
                Trail::None,
                Tone::Normal,
            ));
        }
        back_only(items)
    }

    fn drive_view(&self, i: usize) -> View {
        let p = &self.gear.pages;
        let Some(x) = p.disk.drives.get(i).filter(|d| p.drive_kname.is_empty() || d.kname == p.drive_kname) else {
            return back_only(vec![Item::Empty(tr("It was unplugged").into())]);
        };
        if x.removable {
            return self.ext_view(i, x);
        }
        let mut items = vec![Item::Card {
            glyph: G_DISK,
            title: x.name.clone(),
            sub: match x.failing {
                Some(true) => tr("Failing. Copy your files somewhere else now").into(),
                Some(false) => tr("Healthy").into(),
                None => tr("It does not report its health").into(),
            },
            extra: Extra::None,
            rename: None,
        }];
        items.push(kv(
            tr("Kind"),
            format!(
                "{} · {}",
                if x.rotational { tr("Spinning disk") } else { "SSD" },
                size_text(x.size)
            ),
        ));
        if let Some(w) = x.wear_pct {
            items.push(kv(tr("Wear"), crate::i18n::fill(tr("{w}% used up"), &[("w", &w)])));
        }
        if let Some(t) = x.temp_c {
            items.push(kv(tr("Temperature"), format!("{t:.0} °C")));
        }
        if let Some(h) = x.power_on_hours {
            items.push(kv(tr("Powered on"), span_text(h * 60)));
        }
        if x.system {
            items.push(kv(tr("Care"), tr("Kept in shape weekly")));
            let (title, sub, tone, hit) = match p.erase {
                Erase::Running(pct) => (
                    tr("Stop erasing"),
                    crate::i18n::fill(tr("Erasing… {pct}%"), &[("pct", &pct)]),
                    Tone::Busy,
                    sys(SysHit::StopErase),
                ),
                Erase::Done => (
                    tr("Erase empty space"),
                    tr("Done").to_owned(),
                    Tone::Normal,
                    sys(SysHit::AskErase),
                ),
                Erase::Refused => (
                    tr("Erase empty space"),
                    tr("This system does not allow it yet").to_owned(),
                    Tone::Warn,
                    Hit::None,
                ),
                Erase::Idle => (
                    tr("Erase empty space"),
                    if x.rotational {
                        tr("Writes over it. Takes hours").to_owned()
                    } else {
                        tr("Trims the drive. A few seconds").to_owned()
                    },
                    Tone::Normal,
                    sys(SysHit::AskErase),
                ),
            };
            items.push(row_with(
                row(Some(G_BOLT), title, sub),
                hit,
                None,
                Trail::None,
                tone,
            ));
        }
        back_only(items)
    }

    // --- acting --------------------------------------------------------------

    fn page_view(&mut self, v: PView) {
        self.gear.pages.view = v;
        // (A "Click again" asked on another page is not for this one.)
        self.gear.arm = None;
        self.gear_show_view();
    }

    /// The page's drive is not there any more: said in its note.
    fn unplugged_note(&mut self) {
        self.gear.pages.drive_note = Some((tr("It was unplugged").to_owned(), false));
        self.gear_changed();
    }

    /// Back out of a details view; returns whether there was one.
    pub(crate) fn pages_back(&mut self) -> bool {
        if self.gear.pages.view == PView::List {
            return false;
        }
        self.page_view(PView::List);
        true
    }

    /// Whether the machine pages stand at their list (no details view up).
    pub(crate) fn pages_at_root(&self) -> bool {
        self.gear.pages.view == PView::List
    }

    fn open_path(path: &std::path::Path) {
        run_detached("xdg-open", vec![path.to_string_lossy().into_owned()]);
    }

    pub(crate) fn sys_click(&mut self, hit: SysHit) {
        match hit {
            SysHit::Float => self.toggle_floating_mode(),
            SysHit::Awake => {
                let on = Self::caffeine_path().exists();
                run_detached(crate::launch::system_tool("caffeine"), vec![if on { "off" } else { "on" }.into()]);
                // The command's own file is the truth; reflect it at once.
                let path = Self::caffeine_path();
                if on {
                    let _ = std::fs::remove_file(&path);
                } else if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                    let _ = std::fs::write(&path, "");
                }
            }
            SysHit::AutoBright => {
                let path = Self::autobright_off_path();
                let on = !path.exists();
                run_detached(crate::launch::system_tool("autobrightness"), vec![if on { "off" } else { "on" }.into()]);
                // The command's own file is the truth; reflect it at once.
                if on {
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(&path, "");
                } else {
                    let _ = std::fs::remove_file(&path);
                }
            }
            SysHit::AllSettings => {
                self.set_stats_box(false);
                if !self.control_panel {
                    self.toggle_control_panel();
                }
            }
            SysHit::Lock => {
                self.set_stats_box(false);
                crate::idle_page::lock_now();
            }
            SysHit::SleepTimer if self.sleep_timer_left().is_some() => self.sleep_timer_cancel(),
            SysHit::SleepTimer | SysHit::SleepTimerEdit => self.sleep_timer_ask(),
            SysHit::Sleep => {
                self.set_stats_box(false);
                crate::power_pill::machine("suspend");
            }
            SysHit::AskRestart => self.gear_arm(tr("Click again to restart"), sys(SysHit::DoRestart)),
            // The banner's own restart: the apps closed first, as their X does,
            // the message on the banner's power pill.
            SysHit::DoRestart => {
                self.set_stats_box(false);
                self.power_restart_gracefully();
            }
            SysHit::AskHibernate => self.gear_arm(tr("Click again to hibernate"), sys(SysHit::DoHibernate)),
            SysHit::DoHibernate => {
                self.set_stats_box(false);
                crate::power_pill::machine("hibernate");
            }
            SysHit::App(key) => self.page_view(PView::App(key)),
            SysHit::AppClose(key) => {
                if let Some(a) = self.app(&key) {
                    for addr in a.windows.clone() {
                        crate::hypr::close_window(&addr);
                    }
                }
                if self.gear.pages.view == PView::App(key) {
                    self.page_view(PView::List);
                }
            }
            SysHit::AskKill(key) => {
                let name = self.app(&key).map(|a| self.app_name(a)).unwrap_or_default();
                self.gear_arm(
                    &crate::i18n::fill(tr("Click again to force quit {name}"), &[("name", &name)]),
                    sys(SysHit::DoKill(key)),
                );
            }
            SysHit::DoKill(key) => {
                // (Never a system task: it is offered none, and is refused
                // here too. An app with no window: its scope, read again.)
                if let Some(a) = self.app(&key).filter(|a| !a.system) {
                    let cmd = SysCommand::Kill { pids: a.pids.clone(), scope: a.scope.clone() };
                    self.sys_send(cmd);
                }
                self.page_view(PView::List);
            }
            SysHit::SystemTasks => self.gear.pages.show_system = !self.gear.pages.show_system,
            SysHit::Mode(profile) => {
                // A mode chosen by hand ends the low-battery saver's claim.
                self.gear.pages.saver_from = None;
                self.gear.pages.live.profile = Some(profile.clone());
                self.sys_send(SysCommand::Profile { mode: profile, picked: true });
            }
            SysHit::AutoSaver => {
                self.settings.battery_saver_off = !self.settings.battery_saver_off;
                self.settings.save();
            }
            SysHit::ChargeLimit => {
                let held = self.gear.pages.live.battery.as_ref().and_then(|b| b.limit) == Some(true);
                // Lit at once; the worker's reading after the change says what
                // the battery took.
                if let Some(b) = self.gear.pages.live.battery.as_mut() {
                    b.limit = Some(!held);
                }
                self.sys_send(SysCommand::ChargeLimit(!held));
            }
            SysHit::ScreenOff(secs) => {
                self.settings.screen_off_secs = self.idle_choice(secs, true);
                self.settings.save();
                self.apply_idle();
            }
            SysHit::SleepAfter(secs) => {
                self.settings.sleep_secs = self.idle_choice(secs, false);
                self.settings.save();
                self.apply_idle();
            }
            SysHit::Lid(nothing) => {
                self.settings.lid_nothing = nothing;
                self.settings.save();
                self.hold_lid(nothing);
            }
            SysHit::Health => self.page_view(PView::Health),
            SysHit::Card(i) => self.page_view(PView::Card(i)),
            SysHit::Fast(id) => {
                self.settings.gpu_fast.retain(|a| *a != id);
                self.settings.save();
            }
            SysHit::FastAdd => self.gear_ask(
                PField::FastApp,
                tr("Name of the app"),
                G_PLUS,
                false,
                String::new(),
            ),
            SysHit::Effects(light) => {
                crate::display::GolemSettings::change(|s| s.set_light_effects(light));
            }
            SysHit::Folder(i) => self.page_view(PView::Folder(i)),
            SysHit::OpenFolder(i) => {
                if let Some(f) = self.gear.pages.disk.folders.get(i) {
                    Self::open_path(&f.path);
                }
                self.gear_step_aside();
            }
            SysHit::OpenPath(path) => {
                // The folder that holds it: a file would open in its app.
                Self::open_path(if path.is_dir() {
                    &path
                } else {
                    path.parent().unwrap_or(&path)
                });
                self.gear_step_aside();
            }
            SysHit::Clean => {
                self.gear.pages.freed = None;
                self.page_view(PView::Clean);
            }
            SysHit::Junk(j) => {
                let off = &mut self.gear.pages.junk_off;
                if !off.remove(&j) {
                    off.insert(j);
                }
            }
            SysHit::AskClean => {
                let n = self.junk_bytes(true);
                self.gear_arm(
                    &crate::i18n::fill(tr("Click again to remove {0} for good"), &[("0", &(size_text(n)))]),
                    sys(SysHit::DoClean),
                );
            }
            SysHit::DoClean => {
                let what: Vec<Junk> = Junk::ALL
                    .into_iter()
                    .filter(|j| self.junk_chosen(*j))
                    .collect();
                self.gear.pages.cleaning = true;
                self.gear.pages.freed = None;
                self.sys_send(SysCommand::Clean(what));
            }
            SysHit::Drive(i) => {
                self.gear.pages.erase = match self.gear.pages.erase {
                    Erase::Running(p) => Erase::Running(p),
                    _ => Erase::Idle,
                };
                self.gear.pages.drive_kname = self.gear.pages.disk.drives.get(i).map(|d| d.kname.clone()).unwrap_or_default();
                self.page_view(PView::Drive(i));
            }
            SysHit::OpenDrive(i) => {
                if let Some(m) = self
                    .gear
                    .pages
                    .disk
                    .drives
                    .get(i)
                    .and_then(|d| d.mount.clone())
                {
                    Self::open_path(std::path::Path::new(&m));
                    self.gear_step_aside();
                }
            }
            SysHit::AskErase => {
                let hours = self
                    .gear
                    .pages
                    .disk
                    .drives
                    .iter()
                    .any(|d: &Drive| d.system && d.rotational);
                self.gear_arm(
                    if hours {
                        tr("Click again to erase the empty space (it takes hours)")
                    } else {
                        tr("Click again to erase the empty space")
                    },
                    sys(SysHit::DoErase),
                );
            }
            SysHit::DoErase => {
                self.gear.pages.erase = Erase::Running(0);
                self.sys_send(SysCommand::Erase(true));
            }
            SysHit::StopErase => {
                self.gear.pages.erase = Erase::Idle;
                self.sys_send(SysCommand::Erase(false));
                self.update_stats_reveal();
            }
            other => self.drive_click(other),
        }
    }

    /// The idle time to store for a pick: `None` when it is the system's own.
    fn idle_choice(&self, secs: u32, screen: bool) -> Option<u32> {
        let (base_screen, base_sleep) = idle_base_text().map_or((None, None), |b| idle_base(&b));
        let base = if screen { base_screen } else { base_sleep };
        (Some(secs) != base).then_some(secs)
    }

    /// The app named in the field joins the ones opened on the fast card.
    fn pages_add_fast_app(&mut self, name: &str) {
        let q = name.trim().to_lowercase();
        if q.is_empty() {
            return;
        }
        let found = self
            .entries
            .iter()
            .zip(&self.kinds)
            .filter(|(_, k)| **k == crate::apps::EntryKind::App)
            .map(|(e, _)| e)
            .find(|e| e.name.to_lowercase() == q)
            .or_else(|| {
                self.entries
                    .iter()
                    .zip(&self.kinds)
                    .filter(|(_, k)| **k == crate::apps::EntryKind::App)
                    .map(|(e, _)| e)
                    .find(|e| e.name.to_lowercase().contains(&q))
            })
            .map(|e| e.id.clone());
        if let Some(id) = found {
            if !self.settings.gpu_fast.contains(&id) {
                self.settings.gpu_fast.push(id);
                self.settings.save();
            }
        }
    }

    /// `debug-gear do <what>`: press one of these pages' controls without a
    /// pointer. A question it raises is answered with `debug-gear confirm`, a
    /// field it opens with `debug-gear type …` then `debug-gear enter`.
    pub(crate) fn pages_debug_do(&mut self, what: &str) -> bool {
        let (verb, arg) = what.split_once(' ').unwrap_or((what, ""));
        let ext = self.gear.pages.disk.drives.iter().position(|d| d.removable);
        let secs = arg.parse::<u32>().unwrap_or(0);
        let hit = match (verb, ext) {
            ("ext-mount", Some(i)) => SysHit::ExtMount(i),
            ("ext-check", Some(i)) => SysHit::ExtCheck(i),
            ("ext-rename", Some(i)) => SysHit::ExtRename(i),
            ("ext-unlock", Some(i)) => SysHit::ExtUnlock(i),
            ("ext-format", Some(i)) => SysHit::ExtFormat(i),
            ("eject", Some(i)) => SysHit::Eject(i),
            ("format-for", _) => SysHit::FormatFor(match arg {
                "golem" => Target::Golem,
                "win" => Target::Windows,
                "camera" => Target::Camera,
                _ => Target::Any,
            }),
            ("format-lock", _) => SysHit::FormatLock,
            ("format-thorough", _) => SysHit::FormatThorough,
            ("format-name", _) => SysHit::FormatName,
            ("format", _) => SysHit::AskFormat,
            ("mode", _) => SysHit::Mode(arg.to_owned()),
            ("saver", _) => SysHit::AutoSaver,
            ("limit", _) => SysHit::ChargeLimit,
            ("awake", _) => SysHit::Awake,
            ("timer", _) => SysHit::SleepTimer,
            ("timer-edit", _) => SysHit::SleepTimerEdit,
            ("autobright", _) => SysHit::AutoBright,
            ("effects", _) => SysHit::Effects(arg == "light"),
            ("lid", _) => SysHit::Lid(arg == "nothing"),
            ("screen", _) => SysHit::ScreenOff(secs),
            ("sleepafter", _) => SysHit::SleepAfter(secs),
            ("erase", _) => SysHit::AskErase,
            ("stop-erase", _) => SysHit::StopErase,
            ("app-close", _) => SysHit::AppClose(arg.to_owned()),
            ("app-kill", _) => SysHit::AskKill(arg.to_owned()),
            ("system-tasks", _) => SysHit::SystemTasks,
            ("clean", _) => SysHit::AskClean,
            ("junk", _) => SysHit::Junk(match arg {
                "trash" => Junk::Trash,
                "caches" => Junk::Caches,
                "browser" => Junk::Browser,
                "store" => Junk::Store,
                _ => Junk::System,
            }),
            _ => return false,
        };
        self.gear_click(Hit::Sys(hit));
        true
    }

    /// The open apps as the pages know them, for the debug verb's `state`.
    pub(crate) fn pages_debug_apps(&self) -> String {
        self.gear
            .pages
            .live
            .apps
            .iter()
            .filter(|a| !a.system)
            .map(|a| format!("{}({} win, {} proc)", a.key, a.windows.len(), a.pids.len()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The desktop's menu on a plugged-in drive (a stick, a memory card)
    /// asks for one of the gear's own acts on it: the same pages and the
    /// same worker, so the two ways in never differ. `mount`: where the
    /// drive is mounted, which is how the desktop knows it.
    /// A removable drive (never the system's) by its kernel name — and its
    /// size, when one is given (`Some`): the same name on a drive of another
    /// size is another drive — and where it is in the list now.
    fn removable_drive(&self, kname: &str, same: Option<(u64, &str)>) -> Option<(usize, Drive)> {
        if kname.is_empty() {
            return None;
        }
        self.gear
            .pages
            .disk
            .drives
            .iter()
            .position(|d| {
                d.kname == kname
                    && d.removable
                    && !d.system
                    && same.is_none_or(|(size, serial)| {
                        size == d.size && (serial.is_empty() || d.serial.is_empty() || serial == d.serial)
                    })
            })
            .map(|i| (i, self.gear.pages.disk.drives[i].clone()))
    }

    pub(crate) fn pages_drive_ask(&mut self, mount: String, name: String, ask: DriveAsk) {
        // The DEVICE mounted there now (`sdb1`, `mmcblk0p1`) and its uuid are
        // what the ask is for — a stick pulled meanwhile and another of the
        // same label at the same folder must not be renamed or checked in
        // its place.
        let Some(dev) = device_at(&mount) else {
            warn!("gear: nothing is mounted at {mount}");
            crate::desktop_send_notify(&format!("{name}: {}", tr("It was unplugged")));
            return;
        };
        let format = ask == DriveAsk::Format;
        let at = std::time::Instant::now();
        // Not resolved in 10 s (the drive went): dropped and said, and the
        // watch the ask added put back. (No timer: no ask — one that could
        // never expire is not made.)
        let timer = calloop::timer::Timer::from_duration(std::time::Duration::from_secs(10));
        let waiting = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if let Some(ask) = app.gear.pages.drive_ask.take_if(|a| a.at == at) {
                crate::desktop_send_notify(&format!("{}: {}", ask.name, tr("It was unplugged")));
                let watched = sys_page_of(app.gear_page());
                app.sys_send(SysCommand::Watch(watched));
            }
            calloop::timer::TimeoutAction::Drop
        });
        if waiting.is_err() {
            warn!("gear: cannot time a drive ask; not asked");
            return;
        }
        self.gear.pages.drive_ask = Some(DriveAskFor { uuid: uuid_of(&dev), dev, mount, name, ask, at });
        if format {
            // The gear box comes out on the drives' page at once (which
            // reads them); the Format page follows when the list is in.
            self.stats_show_page(PageKind::Disk);
        }
        if !self.pages_drive_resolve() {
            // The drives are only read while their page is watched: watched
            // until the list is in (`pages_drive_resolve` puts it back).
            self.sys_send(SysCommand::Watch(Some(SysPage::Disk)));
            self.sys_send(SysCommand::Refresh);
        }
    }

    /// Act on the waiting ask, if the drive list has its drive.
    fn pages_drive_resolve(&mut self) -> bool {
        let Some(DriveAskFor { dev, uuid, mount, .. }) = &self.gear.pages.drive_ask else {
            return false;
        };
        // (The device, its uuid AND where it is mounted: a name given again
        // to a newcomer is not the drive that was asked about.)
        let real = std::fs::canonicalize(mount).ok();
        let Some(i) = self.gear.pages.disk.drives.iter().position(|d| {
            d.removable
                && !d.system
                && d.vol.as_ref().is_some_and(|v| {
                    (v.fs_dev() == dev.as_str() || v.part == *dev)
                        && uuid.as_deref().is_none_or(|u| v.uuid == u)
                        && v.mount.as_deref().is_some_and(|m| m == mount.as_str() || real.as_deref() == Some(std::path::Path::new(m)))
                })
        }) else {
            return false;
        };
        let Some(DriveAskFor { ask, name: asked_name, .. }) = self.gear.pages.drive_ask.take() else {
            return false;
        };
        // (The page on screen is watched again, or none.)
        let watched = sys_page_of(self.gear_page());
        if watched != Some(SysPage::Disk) {
            self.sys_send(SysCommand::Watch(watched));
        }
        let Some(v) = self.gear.pages.disk.drives[i].vol.clone() else {
            return false;
        };
        let name = if v.label.is_empty() { asked_name } else { v.label.clone() };
        match ask {
            DriveAsk::Format => {
                // Its page in the gear box: the name, what it is for, and
                // the confirming click are there.
                self.gear.pages.drive_kname = self.gear.pages.disk.drives[i].kname.clone();
                if self.stats_show_page(PageKind::Disk) && self.gear_page() == Some(PageKind::Disk) {
                    self.drive_click(SysHit::ExtFormat(i));
                    self.gear_changed();
                }
            }
            DriveAsk::Check => {
                self.gear.pages.drive_tell = Some(name);
                self.drive_send(
                    tr("Checking…"),
                    DriveCommand::Check { volume: v.fs_dev().to_owned(), mounted: v.mount.is_some(), uuid: vol_uuid(&v) },
                );
            }
            DriveAsk::Rename(label) => match label_for(&label, &v.fstype) {
                Some(fitted) => {
                    self.gear.pages.drive_tell = Some(fitted.clone());
                    self.drive_send(
                        tr("Renaming…"),
                        DriveCommand::Rename { volume: v.fs_dev().to_owned(), label: fitted, mounted: v.mount.is_some(), uuid: vol_uuid(&v) },
                    );
                }
                None => crate::desktop_send_notify(&format!("{name}: {}", tr("Not a name a drive can take"))),
            },
        }
        true
    }

    /// `debug-gear page <what>`: reach a details view without a pointer.
    pub(crate) fn pages_debug(&mut self, what: &str) -> bool {
        let v = match what {
            "health" => PView::Health,
            "clean" => PView::Clean,
            "drive" => {
                self.gear.pages.drive_kname = self.gear.pages.disk.drives.first().map(|d| d.kname.clone()).unwrap_or_default();
                PView::Drive(0)
            }
            "folder" => PView::Folder(0),
            "card" => PView::Card(0),
            "video" => PView::Video,
            "ext" | "format" => {
                let Some(i) = self.gear.pages.disk.drives.iter().position(|d| d.removable) else {
                    return false;
                };
                self.gear.pages.drive_kname = self.gear.pages.disk.drives[i].kname.clone();
                if what == "ext" {
                    PView::Drive(i)
                } else {
                    // (Through the click: it fills the draft the page shows.)
                    self.drive_click(SysHit::ExtFormat(i));
                    return true;
                }
            }
            "app" => match self.gear.pages.live.apps.iter().find(|a| !a.system) {
                Some(a) => PView::App(a.key.clone()),
                None => return false,
            },
            "system" => {
                self.gear.pages.show_system = true;
                PView::List
            }
            _ => return false,
        };
        self.page_view(v);
        true
    }
}

/// What an app's row and card say under its name: its windows; for an app
/// the owner started that has none (`sys::app_scope`), that it has none;
/// for a system task, that it is the system's.
fn app_sub(a: &AppUse) -> String {
    if a.system {
        tr("Part of the system").to_owned()
    } else if a.scope.is_some() {
        tr("No window").to_owned()
    } else {
        match a.windows.len() {
            0 | 1 => tr("1 window").to_owned(),
            n => crate::i18n::fill(tr("{n} windows"), &[("n", &n)]),
        }
    }
}

/// An app row's button: Close for an app with windows, Force quit (asked
/// once more in the footer) for one with none — there is nothing to close —
/// and nothing at all for a system task.
fn app_row_action(a: &AppUse) -> Option<(Hit, &'static str)> {
    if a.system {
        None
    } else if a.scope.is_some() {
        Some((sys(SysHit::AskKill(a.key.clone())), G_BOLT))
    } else {
        Some((sys(SysHit::AppClose(a.key.clone())), G_TIMES))
    }
}

/// A label as a FAT or exFAT volume can take it: without the characters
/// those refuse (`"*/:<>?\|` and control characters), which made the
/// disk service fail with a vague error.
fn clean_label(name: &str, fstype: &str) -> String {
    if !matches!(fstype, "vfat" | "exfat" | "msdos") {
        return name.chars().filter(|c| !c.is_control()).collect();
    }
    name.chars().filter(|c| !c.is_control() && !"\"*/:<>?\\|".contains(*c)).collect()
}

/// A label as the file system takes it — cleaned and cut — or `None` when
/// nothing is left of it (a format then says "Untitled", a rename refuses).
fn label_for(name: &str, fstype: &str) -> Option<String> {
    let l = fit_label(&clean_label(name.trim(), fstype), fstype);
    (!l.trim().is_empty()).then_some(l)
}

/// A volume's uuid for the disk service to check, where it has one.
fn vol_uuid(v: &crate::sys::Volume) -> Option<String> {
    (!v.uuid.is_empty()).then(|| v.uuid.clone())
}

/// `name` cut to what a file system's label can hold. A name one letter too
/// long failed the whole format at its last step — after a thorough erase,
/// half an hour in (the PNY stick, 2026-10-06: "Label for exFAT filesystem is
/// too long").
fn fit_label(name: &str, fstype: &str) -> String {
    match fstype {
        // 11 UTF-16 units (exFAT as the tools here make it; FAT's own limit).
        "exfat" | "vfat" => {
            let mut out = String::new();
            let mut units = 0;
            for c in name.chars() {
                units += c.len_utf16();
                if units > 11 {
                    break;
                }
                out.push(c);
            }
            out
        }
        // 16 bytes.
        "ext4" | "ext3" | "ext2" => {
            let mut end = name.len().min(16);
            while !name.is_char_boundary(end) {
                end -= 1;
            }
            name[..end].to_owned()
        }
        // NTFS: 32 characters.
        _ => name.chars().take(32).collect(),
    }
    .trim()
    .to_owned()
}

fn health_word(pct: u8) -> &'static str {
    match pct {
        80..=u8::MAX => tr("Good"),
        60..=79 => tr("Worn"),
        _ => tr("Needs replacing"),
    }
}

/// The disk service's reason, in a person's words where we know the case.
fn plain_problem(reason: &str) -> &str {
    let r = reason.to_lowercase();
    if r.contains("passphrase") {
        tr("Wrong password")
    } else if r.contains("input/output") || r.contains("timed out") {
        tr("The drive stopped responding. It may be failing")
    } else if r.contains("no such interface") {
        tr("Nothing readable inside. Format it")
    } else if r.contains("not authorized") {
        tr("This system does not allow it")
    } else {
        reason
    }
}

/// How a file system is named to a person, and who can read it.
fn format_words(fstype: &str) -> &'static str {
    match fstype {
        "exfat" => tr("exFAT · any computer"),
        "vfat" => tr("FAT · any computer"),
        "ext4" | "ext3" | "ext2" => tr("ext4 · this system"),
        "ntfs" | "ntfs3" => tr("NTFS · Windows"),
        "btrfs" => tr("Btrfs · this system"),
        "iso9660" | "udf" => tr("A disc image · startup stick"),
        "" => tr("Not formatted"),
        _ => tr("Another format"),
    }
}

fn target_words(t: Target) -> (&'static str, &'static str) {
    match t {
        Target::Any => (tr("Anywhere"), tr("exFAT. Windows, Mac, phones, TVs and this one")),
        Target::Golem => (tr("StandardOS"), tr("ext4. Linux only. It can be locked")),
        Target::Windows => (tr("Windows"), tr("NTFS. For a drive that lives on Windows")),
        Target::Camera => (tr("Cameras"), tr("FAT32. Cameras, car radios, old devices")),
    }
}

impl App {
    fn drive_send(&mut self, what: &'static str, cmd: DriveCommand) {
        if self.gear.pages.drives.is_none() {
            let (tx, rx) = calloop::channel::channel::<DriveEvent>();
            let _ = self.loop_handle.insert_source(rx, |ev, _, app: &mut App| {
                if let calloop::channel::Event::Msg(DriveEvent::Done { what, problem }) = ev {
                    let p = &mut app.gear.pages;
                    p.drive_busy = None;
                    p.drive_note = match (what, problem) {
                        (_, Some(problem)) => Some((plain_problem(&problem).to_owned(), false)),
                        ("check", None) => Some((tr("No problems found").to_owned(), true)),
                        _ => None,
                    };
                    // An ejected drive is gone; a formatted one is still the
                    // drive the view was opened on.
                    if what == "eject" {
                        p.view = PView::List;
                    }
                    // Asked on the desktop: said where it was asked.
                    if let Some(name) = p.drive_tell.take() {
                        let said = match &p.drive_note {
                            Some((note, _)) => format!("{name}: {}", crate::i18n::tr_dyn(note)),
                            None => format!("{name}: {}", if what == "rename" { tr("Renamed") } else { tr("Done") }),
                        };
                        crate::desktop_send_notify(&said);
                    }
                    app.sys_send(SysCommand::Refresh);
                    app.update_stats_reveal();
                    app.gear_changed();
                }
            });
            self.gear.pages.drives = Some(crate::drives::spawn(tx));
        }
        self.gear.pages.drive_note = None;
        if let Some(h) = &self.gear.pages.drives {
            if h.send(cmd) {
                self.gear.pages.drive_busy = Some(what);
            }
        }
    }

    /// A plugged-in drive's one line: what is happening to it, or how full.
    fn ext_status(&self, x: &Drive) -> String {
        if let Some(busy) = self.gear.pages.drive_busy {
            return busy.to_owned();
        }
        match &x.vol {
            Some(v) if v.locked => tr("Locked. Click to unlock").to_owned(),
            Some(v) => match (&v.mount, v.used, v.size) {
                (Some(_), Some(used), Some(size)) => {
                    crate::i18n::fill(tr("{0} of {1} free"), &[("0", &(size_text(size.saturating_sub(used)))), ("1", &(size_text(size)))])
                }
                _ => tr("Plugged in, not in use").to_owned(),
            },
            None => crate::i18n::fill(tr("{0} · not formatted"), &[("0", &(size_text(x.size)))]),
        }
    }

    fn ext_view(&self, i: usize, x: &Drive) -> View {
        let p = &self.gear.pages;
        let vol = x.vol.as_ref();
        let mounted = vol.is_some_and(|v| v.mount.is_some());
        let locked = vol.is_some_and(|v| v.locked);
        let mut strip = vec![btn(Hit::Back, G_BACK)];
        if mounted {
            strip.push(btn(sys(SysHit::OpenDrive(i)), G_FOLDER));
        }
        strip.push(btn(sys(SysHit::Eject(i)), G_EJECT));
        let meter = match vol.and_then(|v| v.used.zip(v.size)) {
            Some((used, size)) if mounted && size > 0 => Extra::Meter(
                (used.saturating_mul(100) / size).min(100) as u8,
                crate::i18n::fill(tr("{0} used"), &[("0", &(size_text(used)))]),
            ),
            _ => Extra::None,
        };
        let mut items = vec![Item::Card {
            glyph: G_USB,
            title: x.name.clone(),
            sub: self.ext_status(x),
            extra: meter,
            rename: (vol.is_some() && !locked).then(|| sys(SysHit::ExtRename(i))),
        }];
        if let Some((note, good)) = &p.drive_note {
            items.push(row_with(
                if *good {
                    row(None, note.clone(), "")
                } else {
                    row(None, tr("That did not work"), note.clone())
                },
                Hit::None,
                None,
                Trail::None,
                if *good { Tone::Normal } else { Tone::Warn },
            ));
        }
        let kind = match x.tran.as_str() {
            "usb" => tr("USB drive"),
            "mmc" => tr("Memory card"),
            _ => tr("Drive"),
        };
        items.push(kv(tr("Kind"), format!("{kind} · {}", size_text(x.size))));
        items.push(kv(
            tr("Format"),
            match vol {
                Some(v) if v.encrypted => tr("Locked with a password").to_owned(),
                Some(v) => format_words(&v.fstype).to_owned(),
                None => tr("Not formatted").to_owned(),
            },
        ));
        let act = |tile, title: &str, sub: &str, hit: SysHit| {
            row_with(
                row(Some(tile), title, sub),
                sys(hit),
                None,
                Trail::None,
                Tone::Normal,
            )
        };
        if locked {
            items.push(act(
                G_LOCK,
                tr("Unlock"),
                tr("Asks for its password"),
                SysHit::ExtUnlock(i),
            ));
        } else if vol.is_some() {
            items.push(if mounted {
                act(
                    G_FOLDER,
                    tr("Stop using it"),
                    tr("It stays plugged in"),
                    SysHit::ExtMount(i),
                )
            } else {
                act(
                    G_FOLDER,
                    tr("Use it"),
                    tr("Mounts it to open its files"),
                    SysHit::ExtMount(i),
                )
            });
            items.push(act(
                G_CHECK,
                tr("Check for errors"),
                tr("Finds and repairs damage"),
                SysHit::ExtCheck(i),
            ));
        }
        items.push(act(
            G_BOLT,
            tr("Format"),
            tr("Erases everything on it"),
            SysHit::ExtFormat(i),
        ));
        items.push(act(
            G_EJECT,
            tr("Eject"),
            tr("Safe to unplug after"),
            SysHit::Eject(i),
        ));
        View {
            strip,
            items,
            sheet_from: Some(1),
            ..View::default()
        }
    }

    fn format_view(&self, _i: usize) -> View {
        let p = &self.gear.pages;
        let f = &p.format;
        // (The drive the page was opened for, found again — not whatever
        // stands at its place in the list now.)
        let Some((_, x)) = self.removable_drive(&f.kname, Some((f.size, &f.serial))) else {
            return back_only(vec![Item::Empty(tr("It was unplugged").into())]);
        };
        let x = &x;
        let mut items = vec![
            Item::Card {
                glyph: G_USB,
                title: crate::i18n::fill(tr("Format {name}"), &[("name", &x.name)]),
                sub: tr("Erases everything on it").into(),
                extra: Extra::None,
                rename: None,
            },
            Item::Kv {
                hit: Some(sys(SysHit::FormatName)),
                key: tr("Name").into(),
                value: if f.name.is_empty() {
                    // (The very label the drive is given — `DoFormat` —, a
                    // name on the drive: not translated.)
                    "Untitled".into()
                } else {
                    f.name.clone()
                },
            },
            Item::Choice {
                key: tr("For").into(),
                opts: [Target::Any, Target::Golem, Target::Windows, Target::Camera]
                    .into_iter()
                    .map(|t| {
                        (
                            sys(SysHit::FormatFor(t)),
                            target_words(t).0.to_owned(),
                            t == f.target,
                        )
                    })
                    .collect(),
            },
            Item::Note(target_words(f.target).1.into()),
        ];
        if f.target == Target::Golem {
            items.push(Item::Toggle {
                hit: sys(SysHit::FormatLock),
                label: tr("Lock with a password").into(),
                hint: tr("Asked each time it is plugged in").into(),
                on: f.lock,
            });
        }
        items.push(Item::Toggle {
            hit: sys(SysHit::FormatThorough),
            label: tr("Erase thoroughly").into(),
            hint: tr("Writes over everything first. Slow").into(),
            on: f.thorough,
        });
        items.push(row_with(
            row(
                Some(G_BOLT),
                tr("Format now"),
                if f.thorough {
                    tr("Takes a long time on a big drive")
                } else if f.lock {
                    tr("Under a minute")
                } else {
                    tr("A few seconds")
                },
            ),
            sys(SysHit::AskFormat),
            None,
            Trail::None,
            Tone::Normal,
        ));
        back_only(items)
    }

    fn video_view(&self) -> View {
        let mut items = vec![Item::Card {
            glyph: G_FILM,
            title: tr("Video playback").into(),
            sub: tr("What the graphics card decodes").into(),
            extra: Extra::None,
            rename: None,
        }];
        for (codec, on_card) in &self.gear.pages.machine.video {
            items.push(kv(
                codec,
                if *on_card {
                    tr("Graphics card")
                } else {
                    tr("Processor")
                },
            ));
        }
        items.push(Item::Note(
            tr("On the card, video keeps the fans quiet.").into(),
        ));
        back_only(items)
    }

    /// The names every volume of a drive goes by, for acts that stop using it.
    fn ext_parts(x: &Drive) -> (Vec<String>, Option<String>) {
        match &x.vol {
            Some(v) => (
                vec![v.fs_dev().to_owned()],
                (v.encrypted && !v.locked).then(|| v.part.clone()),
            ),
            None => (Vec::new(), None),
        }
    }

    fn drive_click(&mut self, hit: SysHit) {
        // (The PAGE's drive, not whatever stands at place `i` now.)
        let drive = |app: &App, i: usize| {
            let d = app.gear.pages.disk.drives.get(i).cloned()?;
            let page = &app.gear.pages.drive_kname;
            (page.is_empty() || *page == d.kname).then_some(d)
        };
        match hit {
            SysHit::Eject(i) => {
                if let Some(x) = drive(self, i) {
                    let (volumes, locked_part) = Self::ext_parts(&x);
                    self.drive_send(
                        tr("Ejecting…"),
                        DriveCommand::Eject {
                            drive: x.kname,
                            volumes,
                            locked_part,
                        },
                    );
                }
            }
            SysHit::ExtMount(i) => {
                if let Some(v) = drive(self, i).and_then(|x| x.vol) {
                    let dev = v.fs_dev().to_owned();
                    if v.mount.is_some() {
                        self.drive_send(tr("Stopping…"), DriveCommand::Unmount(dev));
                    } else {
                        self.drive_send(tr("Starting…"), DriveCommand::Mount(dev));
                    }
                }
            }
            SysHit::ExtCheck(i) => {
                if let Some(v) = drive(self, i).and_then(|x| x.vol) {
                    self.drive_send(
                        tr("Checking…"),
                        DriveCommand::Check {
                            volume: v.fs_dev().to_owned(),
                            mounted: v.mount.is_some(),
                            uuid: vol_uuid(&v),
                        },
                    );
                }
            }
            SysHit::ExtRename(i) => {
                self.gear.pages.rename_kname = drive(self, i).map(|x| x.kname);
                let label = drive(self, i)
                    .and_then(|x| x.vol)
                    .map(|v| v.label)
                    .unwrap_or_default();
                self.gear_ask(
                    PField::DriveName(i),
                    tr("New name for this drive"),
                    G_PENCIL,
                    false,
                    label,
                );
            }
            SysHit::ExtUnlock(i) => {
                self.gear_ask(
                    PField::DrivePassword(i),
                    tr("Password for this drive"),
                    G_LOCK,
                    true,
                    String::new(),
                );
            }
            SysHit::ExtFormat(i) => {
                let x = drive(self, i);
                let vol = x.clone().and_then(|x| x.vol);
                // Offered back the way it is now (a camera's card stays a
                // camera's card); exFAT for anything else.
                let target = match vol.as_ref().map(|v| v.fstype.as_str()) {
                    Some("vfat") => Target::Camera,
                    Some("ext4") => Target::Golem,
                    Some("ntfs" | "ntfs3") => Target::Windows,
                    _ => Target::Any,
                };
                self.gear.pages.format = FormatDraft {
                    kname: x.as_ref().map(|x| x.kname.clone()).unwrap_or_default(),
                    size: x.as_ref().map_or(0, |x| x.size),
                    serial: x.as_ref().map(|x| x.serial.clone()).unwrap_or_default(),
                    name: vol.map(|v| v.label).unwrap_or_default(),
                    target,
                    ..FormatDraft::default()
                };
                self.page_view(PView::Format(i));
            }
            SysHit::FormatFor(t) => {
                let f = &mut self.gear.pages.format;
                f.target = t;
                if t != Target::Golem {
                    f.lock = false;
                }
            }
            SysHit::FormatLock => self.gear.pages.format.lock = !self.gear.pages.format.lock,
            SysHit::FormatThorough => {
                self.gear.pages.format.thorough = !self.gear.pages.format.thorough;
            }
            SysHit::FormatName => {
                let name = self.gear.pages.format.name.clone();
                self.gear_ask(
                    PField::FormatName,
                    tr("Name for the drive"),
                    G_PENCIL,
                    false,
                    name,
                );
            }
            SysHit::AskFormat => {
                let f = &self.gear.pages.format;
                // A locked drive needs its password before the question.
                if f.lock && f.password.chars().count() < 8 {
                    self.gear_ask(
                        PField::FormatPassword,
                        tr("Password, 8 characters or more"),
                        G_LOCK,
                        true,
                        String::new(),
                    );
                    return;
                }
                self.ask_format();
            }
            SysHit::DoFormat => {
                if !matches!(self.gear.pages.view, PView::Format(_)) {
                    return;
                }
                // The drive the page was opened for, found again now — and
                // only a removable one that is not the system's.
                let f = self.gear.pages.format.clone();
                let found = self.removable_drive(&f.kname, Some((f.size, &f.serial)));
                if found.is_none() {
                    self.unplugged_note();
                }
                if let Some((i, x)) = found {
                    let (volumes, locked_part) = Self::ext_parts(&x);
                    let expect = crate::drives::Expect { size: x.size, serial: x.serial.clone() };
                    self.gear.pages.format.password.clear();
                    self.page_view(PView::Drive(i));
                    self.drive_send(
                        tr("Formatting…"),
                        DriveCommand::Format {
                            drive: x.kname,
                            volumes,
                            locked_part,
                            // (A name of nothing FAT can take becomes "Untitled".)
                            name: label_for(&f.name, f.target.fstype()).unwrap_or_else(|| "Untitled".to_owned()),
                            target: f.target,
                            password: (f.lock && f.target == Target::Golem).then_some(f.password),
                            thorough: f.thorough,
                            expect,
                        },
                    );
                }
            }
            SysHit::Video => self.page_view(PView::Video),
            _ => {}
        }
    }

    fn ask_format(&mut self) {
        if !matches!(self.gear.pages.view, PView::Format(_)) {
            return;
        }
        let f = self.gear.pages.format.clone();
        let Some((_, x)) = self.removable_drive(&f.kname, Some((f.size, &f.serial))) else {
            self.unplugged_note();
            return;
        };
        let name = x.name;
        self.gear_arm(&crate::i18n::fill(tr("Click again to erase {name}"), &[("name", &name)]), sys(SysHit::DoFormat));
    }

    /// The footer field of a machine page was confirmed with `text`.
    pub(crate) fn pages_field_submit(&mut self, what: PField, text: String) {
        let trimmed = text.trim().to_owned();
        match what {
            PField::FastApp => self.pages_add_fast_app(&trimmed),
            PField::SleepMinutes => {
                if !self.sleep_timer_typed(&trimmed) {
                    warn!("sleep timer: {trimmed:?} is not a time");
                }
            }
            PField::DriveName(_) => {
                // (By its kernel name, found again: see `FormatDraft::kname`.)
                let k = self.gear.pages.rename_kname.take().unwrap_or_default();
                let vol = self.removable_drive(&k, None).and_then(|(_, x)| x.vol);
                if let Some(v) = vol {
                    match label_for(&trimmed, &v.fstype) {
                        Some(label) => {
                            self.drive_send(
                                tr("Renaming…"),
                                DriveCommand::Rename {
                                    volume: v.fs_dev().to_owned(),
                                    label,
                                    mounted: v.mount.is_some(),
                                    uuid: vol_uuid(&v),
                                },
                            );
                        }
                        None => {
                            self.gear.pages.drive_note = Some((tr("Not a name a drive can take").to_owned(), false));
                            self.gear_changed();
                        }
                    }
                }
            }
            PField::DrivePassword(i) => {
                let part = self
                    .gear
                    .pages
                    .disk
                    .drives
                    .get(i)
                    .and_then(|x| x.vol.as_ref())
                    .map(|v| v.part.clone());
                if let (Some(part), false) = (part, text.is_empty()) {
                    self.drive_send(
                        tr("Unlocking…"),
                        DriveCommand::Unlock {
                            part,
                            password: text,
                        },
                    );
                }
            }
            PField::FormatName => self.gear.pages.format.name = trimmed,
            PField::FormatPassword => {
                if text.chars().count() >= 8 {
                    self.gear.pages.format.password = text;
                    self.ask_format();
                }
            }
        }
        self.gear_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app with no window is in the list with the apps, says so, and
    /// offers Force quit; a system task offers nothing; an app with a
    /// window, Close.
    #[test]
    fn an_app_with_no_window_says_so_and_offers_force_quit() {
        let stuck = AppUse {
            key: "golem-app-steam-1.scope".into(),
            name: "steam".into(),
            pids: vec![101],
            scope: Some("golem-app-steam-1.scope".into()),
            ..AppUse::default()
        };
        assert_eq!(app_sub(&stuck), "No window");
        assert_eq!(app_row_action(&stuck), Some((sys(SysHit::AskKill(stuck.key.clone())), G_BOLT)));

        let task = AppUse { key: "pipewire".into(), system: true, ..AppUse::default() };
        assert_eq!(app_sub(&task), "Part of the system");
        assert_eq!(app_row_action(&task), None, "never Force quit for the system's own");

        let gimp = AppUse { key: "gimp".into(), windows: vec!["0xa".into(), "0xb".into()], ..AppUse::default() };
        assert_eq!(app_sub(&gimp), "2 windows");
        assert_eq!(app_row_action(&gimp), Some((sys(SysHit::AppClose("gimp".into())), G_TIMES)));
    }

    #[test]
    fn a_label_of_nothing_fat_can_take_is_none() {
        assert_eq!(label_for(":/?*", "vfat"), None);
        assert_eq!(label_for("   ", "ext4"), None);
        assert_eq!(label_for("  NIKON 1 V2 ", "vfat").as_deref(), Some("NIKON 1 V2"));
        assert_eq!(label_for("a very long name indeed", "exfat").as_deref(), Some("a very long"));
    }

    #[test]
    fn a_fat_label_loses_what_fat_refuses() {
        assert_eq!(clean_label("My: Pics/2026?", "vfat"), "My Pics2026");
        assert_eq!(clean_label("a\u{7}b", "ext4"), "ab");
        assert_eq!(clean_label("Pics/2026", "ext4"), "Pics/2026");
    }

    const BASE: &str = "general {\n  lock_cmd=/nix/store/x-golem-lock\n}\n\nlistener {\n  on-timeout=/nix/store/x-golem-lock\n  timeout=300\n}\n\nlistener {\n  on-resume=/nix/store/y-golem-dpms on\n  on-timeout=/nix/store/y-golem-dpms off\n  timeout=360\n}\n\nlistener {\n  on-timeout=/nix/store/z-golem-idle-suspend\n  timeout=900\n}\n";

    #[test]
    fn a_drive_name_is_cut_to_what_its_file_system_holds() {
        assert_eq!(fit_label("GEARXGEARWIN", "exfat"), "GEARXGEARWI");
        assert_eq!(fit_label("short", "exfat"), "short");
        assert_eq!(
            fit_label("ñandú ñandú ñandú", "ext4").len(),
            15,
            "cut on a character, not inside one"
        );
        assert_eq!(fit_label(&"x".repeat(40), "ntfs").chars().count(), 32);
        assert_eq!(fit_label("ten chars  and", "vfat"), "ten chars");
    }

    #[test]
    fn the_idle_steps_are_read_from_the_systems_own_config() {
        assert_eq!(idle_base(BASE), (Some(360), Some(900)));
        assert_eq!(idle_base("general {\n}\n"), (None, None));
    }

    #[test]
    fn the_owners_times_replace_only_their_own_step() {
        let out = idle_with(BASE, Some(120), None);
        assert_eq!(idle_base(&out), (Some(120), Some(900)));
        assert!(
            out.contains("timeout=300"),
            "the lock step is not ours to move"
        );
        assert!(
            out.contains("golem-dpms on"),
            "the commands are kept as they are"
        );
        let never = idle_with(BASE, Some(0), Some(3600));
        assert_eq!(
            idle_base(&never),
            (None, Some(3600)),
            "never = the step is gone"
        );
        assert_eq!(never.matches("listener").count(), 2);
        assert_eq!(idle_with(BASE, None, None), BASE, "no choice, no change");
    }

    #[test]
    fn hypridles_command_comes_from_its_unit_file_alone() {
        // home-manager's unit, as it is written.
        let unit = "[Install]\nWantedBy=graphical-session.target\n\n[Service]\nExecStart=/nix/store/new-hypridle/bin/hypridle\nRestart=always\n\n[Unit]\nDescription=hypridle\n";
        assert_eq!(unit_exec_start(unit).as_deref(), Some("/nix/store/new-hypridle/bin/hypridle"));
        // The last one counts, an empty one clears, another section's is not it.
        let unit = "[Service]\nExecStartPre=/bin/true\nExecStart=/old\nExecStart=\nExecStart = /bin/a \\\n  -v\n[X]\nExecStart=/no\n";
        assert_eq!(unit_exec_start(unit).as_deref(), Some("/bin/a -v"));
        assert_eq!(unit_exec_start("[Service]\nExecStart=/a\nExecStart=\n"), None);
        assert_eq!(unit_exec_start("[Unit]\nDescription=x\n"), None);
    }

    #[test]
    fn the_drop_in_quotes_the_config_path() {
        let text = idle_dropin_text("/nix/store/h/bin/hypridle", std::path::Path::new("/home/a b/%h$x/\"q\".conf"));
        assert_eq!(
            text,
            "[Service]\nExecStart=\nExecStart=/nix/store/h/bin/hypridle -c \"/home/a b/%%h$$x/\\\"q\\\".conf\"\n"
        );
    }

    #[test]
    fn the_systems_own_time_is_no_choice() {
        assert_eq!(idle_own(Some(300), Some(300)), None);
        assert_eq!(idle_own(Some(600), Some(300)), Some(600));
        assert_eq!(idle_own(Some(0), Some(300)), Some(0));
        assert_eq!(idle_own(Some(0), None), None, "a step the system lacks is never");
        assert_eq!(idle_own(None, Some(300)), None);
    }

    #[test]
    fn the_screen_never_goes_dark_unlocked() {
        assert_eq!(idle_lock_at(600, 360), 360);
        assert_eq!(idle_lock_at(300, 360), 300);
        assert_eq!(idle_lock_at(0, 360), 0, "never stays never");
        assert_eq!(idle_lock_at(600, 0), 600, "a screen never off moves nothing");
        // Written: the lock listener goes to the screen's time.
        let out = idle_with_lock(BASE, Some(120), None, Some(idle_lock_at(600, 120)));
        assert_eq!(idle_lock_base(&out), Some(120));
    }

    #[test]
    fn sizes_and_spans_read_plainly() {
        assert_eq!(size_text(512 * 1024 * 1024), "512 MB");
        assert_eq!(
            size_text(3 * 1024 * 1024 * 1024 + 200 * 1024 * 1024),
            "3.2 GB"
        );
        assert_eq!(size_text(512 * 1024 * 1024 * 1024), "512 GB");
        assert_eq!(span_text(35), "35 min");
        assert_eq!(span_text(200), "3 h 20 min");
        assert_eq!(span_text(120), "2 h");
        assert_eq!(span_text(3 * 24 * 60), "3 days");
    }

    #[test]
    fn a_tile_wears_the_apps_first_letter() {
        assert_eq!(monogram("seam"), "S");
        assert_eq!(monogram("7zip"), "Z");
        assert_eq!(monogram("123"), G_WINDOW);
    }

    #[test]
    fn a_failed_act_is_told_in_plain_words() {
        assert_eq!(
            plain_problem("Failed to activate device: Incorrect passphrase."),
            "Wrong password"
        );
        assert!(plain_problem("Input/output error while writing").contains("stopped responding"));
        assert_eq!(plain_problem("something else"), "something else");
    }

    #[test]
    fn battery_health_has_three_words() {
        assert_eq!(health_word(88), "Good");
        assert_eq!(health_word(70), "Worn");
        assert_eq!(health_word(40), "Needs replacing");
    }
}

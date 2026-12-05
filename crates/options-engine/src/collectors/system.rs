//! Layer 4 (part) — system hardware sampling: CPU load, RAM usage, battery.
//!
//! A pure timer-driven sensor reading `/proc` and `/sys` — no external
//! services, no privileges. CPU utilisation needs two samples (the delta of
//! busy vs total jiffies between polls), so the first tick only seeds the
//! baseline. Everything parses from text the kernel exposes; the parsers are
//! pure and unit-tested.

use std::time::Duration;

use tokio::sync::{mpsc, watch};

use crate::collector::{Collector, CollectorFuture};
use crate::message::{ContextDelta, Update};
use crate::state::{ContextState, Layer, NetworkLink, NetworkState, SystemMetrics};

/// How often to sample. Cheap reads, but slow-changing data — a few seconds is
/// plenty and keeps this well clear of the high-frequency layers.
const POLL: Duration = Duration::from_secs(3);

pub struct SystemCollector {
    /// Also sense what is HAPPENING on the machine — a camera or a recorder
    /// in use, the trash, a network that is down, a backlight. Each is a
    /// sweep (`/proc/*/comm`, `/proc/*/fd`, a directory) every tick.
    presence: bool,
}

impl Default for SystemCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemCollector {
    pub fn new() -> Self {
        Self { presence: true }
    }

    /// Only the numbers: CPU, memory, disk, GPU, battery, network. The shell
    /// draws these and nothing else from this layer; the presence sweeps cost
    /// ~700 syscalls a tick on an idle laptop for fields nothing read (night
    /// audit, 2026-10-04).
    pub fn metrics_only() -> Self {
        Self { presence: false }
    }
}

impl Collector for SystemCollector {
    fn name(&self) -> &'static str {
        "system"
    }
    fn layer(&self) -> Layer {
        Layer::Hardware
    }
    fn run(
        self: Box<Self>,
        _ctx: watch::Receiver<ContextState>,
        tx: mpsc::Sender<Update>,
    ) -> CollectorFuture {
        let presence = self.presence;
        Box::pin(async move {
            // Previous (total, idle) jiffies for the CPU delta.
            let mut prev_cpu: Option<(u64, u64)> = None;
            // Previous byte counters for the network rate, with the interface
            // they belong to and when they were taken.
            let mut prev_net: Option<(String, u64, std::time::Instant)> = None;
            // The GPU meter holds its open perf counters across ticks: a
            // percentage is a delta, so the fd has to outlive the sample.
            let mut gpu = super::gpu::GpuMeter::new();
            // "Draining" held steady across readings (`DrainHold`).
            let mut drain = DrainHold::default();
            // …and a fall of the percentage while plugged in (`FallWatch`).
            let mut fall = FallWatch::default();
            loop {
                let cpu_now = read_cpu_times();
                let cpu_usage_pct = match (prev_cpu, cpu_now) {
                    (Some(prev), Some(now)) => cpu_delta_pct(prev, now),
                    _ => 0.0,
                };
                if let Some(now) = cpu_now {
                    prev_cpu = Some(now);
                }
                let ram_usage_pct = read_ram_used_pct().unwrap_or(0.0);
                let on_ac = mains_online();
                let (battery_pct, is_charging, battery_draining) = match read_battery() {
                    Some(g) => {
                        let flowing = drain.see(g.draining, g.charging);
                        let falling = fall.see(Some(g.pct), on_ac, g.charging);
                        (Some(g.pct), g.charging, flowing || falling)
                    }
                    None => (None, false, drain.see(false, false) || fall.see(None, on_ac, false)),
                };
                let metrics = SystemMetrics {
                    cpu_usage_pct,
                    ram_usage_pct,
                    battery_pct,
                    is_charging,
                    on_ac,
                    battery_draining,
                    has_backlight: presence && has_backlight(),
                    is_camera_active: presence && camera_in_use(),
                    is_network_down: presence && network_down(),
                    is_recording: presence && recorder_running(),
                    disk_usage_pct: home_disk_usage_pct(),
                    gpu_usage_pct: gpu.sample(),
                    trash_has_items: presence && trash_has_items(),
                    trash_bytes: 0, // filled below only when it matters
                };
                // The bounded trash sweep (up to ~2000 stats) is only worth
                // its cost when the disk provider would actually use it —
                // at/near the almost-full threshold. A healthy disk polls
                // only the O(1) sensors every 3 s.
                let metrics = SystemMetrics {
                    trash_bytes: match metrics.disk_usage_pct {
                        Some(pct) if pct >= 89.0 && metrics.trash_has_items => trash_bytes(),
                        _ => 0,
                    },
                    ..metrics
                };
                if tx
                    .send(Update::Delta(
                        Layer::Hardware,
                        ContextDelta::Metrics(metrics),
                    ))
                    .await
                    .is_err()
                {
                    return Ok(()); // aggregator gone
                }
                // The network rides this sampler rather than a collector of its
                // own: same cadence, same kind of read (`/sys` and `/proc`, no
                // traffic and no privileges), same failure — if these files
                // cannot be read the whole Hardware layer is in trouble, not
                // just this field.
                let mut network = read_network();
                // The rate needs two samples of the SAME interface: a difference
                // taken across two devices is not a rate of anything, so moving
                // from wifi to a cable re-seeds instead of reporting a spike.
                if let Some(bytes) = read_net_bytes(&network.interface) {
                    let now = (bytes, std::time::Instant::now());
                    network.throughput_bps = prev_net
                        .as_ref()
                        .filter(|(iface, _, _)| *iface == network.interface)
                        .and_then(|(_, prev_bytes, at)| throughput_bps((*prev_bytes, *at), now));
                    prev_net = Some((network.interface.clone(), now.0, now.1));
                } else {
                    prev_net = None;
                }
                if tx
                    .send(Update::Delta(
                        Layer::Hardware,
                        ContextDelta::Network(network),
                    ))
                    .await
                    .is_err()
                {
                    return Ok(());
                }
                tokio::time::sleep(POLL).await;
            }
        })
    }
}

/// Read the aggregate `cpu` line from `/proc/stat` as `(total, idle)` jiffies.
/// `/proc` reads are memory-backed (no real IO wait), so a blocking read here
/// is negligible.
fn read_cpu_times() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    parse_cpu_times(stat.lines().next()?)
}

/// Parse a `/proc/stat` aggregate cpu line into `(total, idle)` jiffies. `idle`
/// folds in iowait; `total` is the sum of all reported counters.
fn parse_cpu_times(line: &str) -> Option<(u64, u64)> {
    let mut it = line.split_whitespace();
    if it.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = it.filter_map(|s| s.parse().ok()).collect();
    if vals.len() < 5 {
        return None;
    }
    let idle = vals[3] + vals[4]; // idle + iowait
    let total: u64 = vals.iter().sum();
    Some((total, idle))
}

/// CPU utilisation percent from two `(total, idle)` samples.
fn cpu_delta_pct(prev: (u64, u64), now: (u64, u64)) -> f32 {
    let total_d = now.0.saturating_sub(prev.0);
    let idle_d = now.1.saturating_sub(prev.1);
    if total_d == 0 {
        return 0.0;
    }
    let busy = total_d.saturating_sub(idle_d) as f32;
    (busy / total_d as f32 * 100.0).clamp(0.0, 100.0)
}

fn read_ram_used_pct() -> Option<f32> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    ram_used_pct(&meminfo)
}

/// Used-memory percent from `/proc/meminfo` (`MemTotal` vs `MemAvailable`).
fn ram_used_pct(meminfo: &str) -> Option<f32> {
    let field = |key: &str| -> Option<u64> {
        meminfo
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok())
    };
    let total = field("MemTotal:")?;
    let avail = field("MemAvailable:")?;
    if total == 0 {
        return None;
    }
    let used = total.saturating_sub(avail.min(total)) as f32;
    Some((used / total as f32 * 100.0).clamp(0.0, 100.0))
}

/// Which link is up and how good it is — `/sys/class/net` for the kind, and
/// `/proc/net/wireless` for the quality of a wireless one.
///
/// Prefers a WIRELESS link when both are up, which is the opposite of what the
/// routing table would say and the right answer for a readout: the wired link
/// is the one that has nothing to report, and the wireless one is the only one
/// that can be quietly degrading.
fn read_network() -> NetworkState {
    let Ok(ifs) = std::fs::read_dir("/sys/class/net") else {
        return NetworkState::default();
    };
    let mut wired: Option<String> = None;
    let mut wireless: Option<String> = None;
    for e in ifs.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == "lo" {
            continue;
        }
        let up =
            std::fs::read_to_string(e.path().join("operstate")).is_ok_and(|s| s.trim() == "up");
        if !up {
            continue;
        }
        // The kernel exposes a `wireless/` directory (and `phy80211`) only on
        // 802.11 interfaces — no name-sniffing for "wl" prefixes, which is
        // wrong the moment an interface is renamed.
        if e.path().join("wireless").exists() || e.path().join("phy80211").exists() {
            wireless.get_or_insert(name);
        } else {
            wired.get_or_insert(name);
        }
    }
    match (wireless, wired) {
        (Some(interface), _) => NetworkState {
            signal_pct: wifi_quality_pct(&interface),
            link: NetworkLink::Wireless,
            // Filled by the caller, which holds the previous sample a rate
            // needs.
            throughput_bps: None,
            interface,
        },
        (None, Some(interface)) => NetworkState {
            link: NetworkLink::Wired,
            signal_pct: None,
            throughput_bps: None,
            interface,
        },
        (None, None) => NetworkState::default(),
    }
}

/// Total bytes in and out of `interface` since boot, from the kernel's own
/// counters. The two directions are summed: the readout has room for one
/// number, and "is the network busy" does not care which way.
fn read_net_bytes(interface: &str) -> Option<u64> {
    let base = format!("/sys/class/net/{interface}/statistics");
    let read = |which: &str| -> Option<u64> {
        std::fs::read_to_string(format!("{base}/{which}_bytes"))
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
    };
    Some(read("rx")? + read("tx")?)
}

/// Bytes per second between two counter samples of the SAME interface.
///
/// `saturating_sub` on purpose: these counters wrap and are reset by the driver
/// on a reconnect, and a wrapped subtraction would print a preposterous burst
/// exactly when the link came back.
fn throughput_bps(prev: (u64, std::time::Instant), now: (u64, std::time::Instant)) -> Option<u64> {
    let secs = now.1.duration_since(prev.1).as_secs_f64();
    if secs <= 0.0 {
        return None;
    }
    Some((now.0.saturating_sub(prev.0) as f64 / secs).round() as u64)
}

/// Wireless link quality as a percentage, from `/proc/net/wireless`.
///
/// The file's "link" column is a driver-scaled quality, conventionally out of
/// 70 — the same number `iwconfig` prints as `Link Quality=53/70`. Pure, so the
/// parse is unit-tested against a real file's shape.
fn wifi_quality_pct(interface: &str) -> Option<u8> {
    let text = std::fs::read_to_string("/proc/net/wireless").ok()?;
    parse_wifi_quality(&text, interface)
}

/// The quality column for `interface`, scaled to 0-100.
fn parse_wifi_quality(text: &str, interface: &str) -> Option<u8> {
    /// The conventional full-scale value of the kernel's link-quality column.
    const FULL_SCALE: f32 = 70.0;
    let line = text
        .lines()
        .find(|l| l.trim_start().starts_with(&format!("{interface}:")))?;
    // `wlan0: 0000   53.  -57.  -256        0      0      0      0      0`
    let quality = line.split(':').nth(1)?.split_whitespace().nth(1)?;
    let quality: f32 = quality.trim_end_matches('.').parse().ok()?;
    Some(((quality / FULL_SCALE) * 100.0).clamp(0.0, 100.0).round() as u8)
}

/// Confirmed offline: `/sys/class/net` is readable and NO interface other than
/// loopback reports operstate `up`. Errs toward "not down" — an unreadable
/// sysfs (containers, odd kernels) must never raise a false disconnection
/// warning. Pure sysfs, same zero-dependency design as the rest of this
/// collector.
fn network_down() -> bool {
    let Ok(ifs) = std::fs::read_dir("/sys/class/net") else {
        return false;
    };
    let mut saw_candidate = false;
    for e in ifs.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name == "lo" {
            continue;
        }
        saw_candidate = true;
        if let Ok(state) = std::fs::read_to_string(e.path().join("operstate")) {
            if state.trim() == "up" {
                return false; // something is connected
            }
        }
    }
    // Only "down" if there was at least one real interface and none were up.
    saw_candidate
}

/// Whether a `wf-recorder` process is running — a screen recording in
/// progress. One readdir over `/proc/<pid>/comm`; same zero-dependency
/// pattern as `camera_in_use`.
fn recorder_running() -> bool {
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return false;
    };
    for p in procs.flatten() {
        if !p
            .file_name()
            .to_string_lossy()
            .bytes()
            .all(|b| b.is_ascii_digit())
        {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(p.path().join("comm")) {
            if comm.trim() == "wf-recorder" {
                return true;
            }
        }
    }
    false
}

/// Whether the machine has a controllable backlight — any entry under
/// `/sys/class/backlight` (a laptop panel). Desktops with external monitors
/// have none, so brightness controls would be dead there.
fn has_backlight() -> bool {
    std::fs::read_dir("/sys/class/backlight")
        .map(|mut d| d.next().is_some())
        .unwrap_or(false)
}

/// Used percent of the filesystem holding `$HOME` (statvfs; `None` when
/// unreadable). df's arithmetic — used vs used+available from the
/// unprivileged view — so the number matches what `df -h ~` shows.
fn home_disk_usage_pct() -> Option<f32> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let c = std::ffi::CString::new(home).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    disk_used_pct(st.f_blocks as u64, st.f_bfree as u64, st.f_bavail as u64)
}

/// df's percentage: `used / (used + available-to-unprivileged)`. Pure so the
/// arithmetic (root reserve, degenerate zero-block fs) is testable.
fn disk_used_pct(blocks: u64, bfree: u64, bavail: u64) -> Option<f32> {
    let used = blocks.checked_sub(bfree)?;
    let denom = used + bavail;
    if denom == 0 {
        return None;
    }
    Some(used as f32 / denom as f32 * 100.0)
}

/// The XDG `Trash/files` directory, from `$XDG_DATA_HOME` or `~/.local/share`.
fn trash_files_dir() -> Option<std::path::PathBuf> {
    std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| std::path::PathBuf::from(h).join(".local/share"))
        })
        .map(|d| d.join("Trash/files"))
}

/// Whether the XDG trash has anything in it (`Trash/files` non-empty).
/// Missing/unreadable dirs read as empty — never offer to empty nothing.
fn trash_has_items() -> bool {
    let Some(dir) = trash_files_dir() else {
        return false;
    };
    std::fs::read_dir(dir)
        .map(|mut d| d.next().is_some())
        .unwrap_or(false)
}

/// Approximate bytes in the trash: a bounded sweep (at most ~2000 entries,
/// depth-first) summing file sizes, so the offer can say what emptying
/// reclaims. Deliberately approximate — a huge trash stops counting at the
/// bound (still a large, honest number) rather than stalling the poll.
fn trash_bytes() -> u64 {
    let Some(root) = trash_files_dir() else {
        return 0;
    };
    let mut total = 0u64;
    let mut budget = 2000usize;
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            if budget == 0 {
                return total;
            }
            budget -= 1;
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                stack.push(e.path());
            } else {
                total = total.saturating_add(md.len());
            }
        }
    }
    total
}

/// Whether any process has a `/dev/video*` device open — a live camera, almost
/// always a video call. Scans the readable `/proc/<pid>/fd/*` symlinks (own
/// processes; camera apps run as the user, so their fds are visible). Bounded
/// so a huge process table can't make it expensive.
fn camera_in_use() -> bool {
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return false;
    };
    let mut scanned = 0u32;
    for p in procs.flatten() {
        // Only numeric pid dirs.
        if !p
            .file_name()
            .to_string_lossy()
            .bytes()
            .all(|b| b.is_ascii_digit())
        {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(p.path().join("fd")) else {
            continue; // not ours / gone
        };
        for fd in fds.flatten() {
            if let Ok(target) = std::fs::read_link(fd.path()) {
                if target.to_string_lossy().starts_with("/dev/video") {
                    return true;
                }
            }
            scanned += 1;
            if scanned > 20_000 {
                return false; // hard cap — never spin forever
            }
        }
    }
    false
}

/// What one battery's gauge says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Gauge {
    pct: u8,
    charging: bool,
    /// Truly running down (`draining_from`).
    draining: bool,
}

/// The machine's first real battery from `/sys/class/power_supply`, or `None`
/// if there's no battery (desktop) or no battery whose gauge can be believed.
/// The entries come in no set order, so a device's battery (a mouse, a
/// headset: `scope` Device) is never taken for the machine's.
fn read_battery() -> Option<Gauge> {
    let dir = std::fs::read_dir("/sys/class/power_supply").ok()?;
    dir.flatten().find_map(|entry| battery_in(&entry.path()))
}

/// "Draining" held steady: a charger that nearly keeps up drains under load and
/// not at rest, and a reading that flipped every 3 s would flip the battery's
/// warnings with it. On after `DrainHold::ON` draining readings in a row; off
/// after `DrainHold::OFF` readings in a row that are not, or at once on
/// charging.
#[derive(Debug, Default)]
struct DrainHold {
    on: bool,
    run: u8,
}

impl DrainHold {
    /// Draining readings in a row that turn it on (~9 s at 3 s a reading).
    const ON: u8 = 3;
    /// Readings in a row not draining that turn it off (~30 s).
    const OFF: u8 = 10;

    /// Take one reading; what to say now.
    fn see(&mut self, draining: bool, charging: bool) -> bool {
        if charging {
            *self = Self::default();
        } else if draining == self.on {
            self.run = 0;
        } else {
            self.run = self.run.saturating_add(1);
            if self.run >= if self.on { Self::OFF } else { Self::ON } {
                self.on = draining;
                self.run = 0;
            }
        }
        self.on
    }
}

/// Plugged in and the percentage still FALLING: draining, whatever the gauge's
/// status or power figure says — firmware that reads "Not charging" while it
/// runs down, a gauge with no power figure at all. The mark is the highest
/// percentage seen since the supply came (or since the battery last charged);
/// `FALL` points under it is a fall, and it holds until the battery charges,
/// the supply goes, or the percentage climbs back. A dead battery held at 0 %
/// cannot fall: it stays calm. Only at `BAND` or under, where it matters: a
/// charge threshold (Lenovo's conservation mode) lets a battery on AC drift a
/// point or two around 60–80 % with nothing running it down.
#[derive(Debug, Default)]
struct FallWatch {
    peak: Option<u8>,
}

impl FallWatch {
    /// Points under the mark that make a fall.
    const FALL: u8 = 2;
    /// The highest percentage a fall counts at.
    const BAND: u8 = 15;

    /// Take one reading; whether the battery is falling on a supply now.
    fn see(&mut self, pct: Option<u8>, plugged: bool, charging: bool) -> bool {
        match pct {
            Some(p) if plugged && !charging => {
                let peak = self.peak.map_or(p, |k| k.max(p));
                self.peak = Some(peak);
                p <= Self::BAND && p.saturating_add(Self::FALL) <= peak
            }
            _ => {
                self.peak = None;
                false
            }
        }
    }
}

/// Whether a battery is truly running down: it says "Discharging" AND power
/// is flowing out of it — `power_now` at least 1 W or `current_now` at least
/// 100 mA (both microunits). With a supply online that means it is too weak to
/// carry the machine (2026-12-04: a USB-C hub's few watts; the dock took it for
/// the charger and the battery ran flat). A gauge that cannot say how much
/// flows is NOT draining: old Acers read "Discharging 0%" on AC with a dead
/// battery, and that must stay calm.
fn draining_from(status: &str, power_uw: Option<u64>, current_ua: Option<u64>) -> bool {
    status.eq_ignore_ascii_case("Discharging")
        && (power_uw.is_some_and(|p| p >= 1_000_000) || current_ua.is_some_and(|c| c >= 100_000))
}

/// How much flows, whatever its sign: the ACPI battery reports `power_now` and
/// `current_now` as sizes, other drivers (and the class's own rules) give the
/// current flowing OUT as a negative number.
fn read_flow(p: &std::path::Path, name: &str) -> Option<u64> {
    let v: i64 = std::fs::read_to_string(p.join(name)).ok()?.trim().parse().ok()?;
    Some(v.unsigned_abs())
}

/// One `power_supply` entry's gauge, if it is the machine's battery with a
/// gauge worth believing.
///
/// A broken gauge must read as NO battery, not as a dying one: the 2013
/// MacBook Air's SMC reports capacity 1%, status "Full" and a full charge
/// 8.6x its design (deep debug 2026-09-30, parity P13). Taken at face value
/// that is a "plug in now" offer forever and, once discharging, a critical
/// alarm the dock acts on (`battery.rs` sleeps the machine on a proven
/// critical streak). Two contradictions mark a gauge as lying:
///   - "Full" while the capacity says under half;
///   - a full charge above 150% of the design charge.
fn battery_in(p: &std::path::Path) -> Option<Gauge> {
    let kind = std::fs::read_to_string(p.join("type")).ok()?;
    if kind.trim() != "Battery" {
        return None;
    }
    let scope = std::fs::read_to_string(p.join("scope")).unwrap_or_default();
    if scope.trim().eq_ignore_ascii_case("Device") {
        return None;
    }
    let pct: u8 = std::fs::read_to_string(p.join("capacity"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let pct = pct.min(100);
    let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
    let status = status.trim();
    if status.eq_ignore_ascii_case("Full") && pct < 50 {
        return None;
    }
    let read_u64 = |name: &str| -> Option<u64> {
        std::fs::read_to_string(p.join(name))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    for (full, design) in [
        ("charge_full", "charge_full_design"),
        ("energy_full", "energy_full_design"),
    ] {
        if let (Some(full), Some(design)) = (read_u64(full), read_u64(design)) {
            if design > 0 && full > design / 2 * 3 {
                return None;
            }
        }
    }
    Some(Gauge {
        pct,
        charging: charging_from_status(status),
        draining: draining_from(status, read_flow(p, "power_now"), read_flow(p, "current_now")),
    })
}

/// A battery `status` string counts as charging only when actively "Charging"
/// ("Full" on AC is not charging; "Discharging"/"Unknown" are not).
fn charging_from_status(status: &str) -> bool {
    status.eq_ignore_ascii_case("Charging")
}

/// True if any Mains (AC adapter) supply reads `online`. Ground truth for
/// "on wall power," independent of what the battery gauge claims — a dead
/// battery on AC reports "Not charging 0%", which is not a drain.
fn mains_online() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    for entry in dir.flatten() {
        let p = entry.path();
        let Ok(kind) = std::fs::read_to_string(p.join("type")) else {
            continue;
        };
        // (A USB-C charger is a charger: some machines have only that.)
        if !matches!(kind.trim(), "Mains" | "USB" | "USB_C" | "USB_PD" | "USB_PD_DRP") {
            continue;
        }
        if let Ok(online) = std::fs::read_to_string(p.join("online")) {
            if online.trim() == "1" {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real `/proc/net/wireless` (this machine's, 2026-09-13). The quality
    /// column is driver-scaled out of 70 — the number `iwconfig` prints as
    /// `Link Quality=41/70` — and the trailing dots are part of the format.
    const WIRELESS: &str = "\
Inter-| sta-|   Quality        |   Discarded packets               | Missed | WE
 face | tus | link level noise |  nwid  crypt   frag  retry   misc | beacon | 22
wlp0s20f3: 0000   41.  -69.  -256        0      0      0      0      0        0
";

    #[test]
    fn wifi_quality_scales_the_kernels_column() {
        // 41/70 ≈ 59%.
        assert_eq!(parse_wifi_quality(WIRELESS, "wlp0s20f3"), Some(59));
        // An interface that is not in the file has no quality — not zero, which
        // would read as "connected, terrible signal".
        assert_eq!(parse_wifi_quality(WIRELESS, "wlan0"), None);
        // The header lines must not be mistaken for data.
        assert_eq!(parse_wifi_quality(WIRELESS, "face"), None);
        assert_eq!(parse_wifi_quality("", "wlp0s20f3"), None);
    }

    #[test]
    fn wifi_quality_never_exceeds_full_scale() {
        // Some drivers report above the conventional 70; a readout must not
        // print 114%.
        let hot = "wlan0: 0000   99.  -30.  -256        0      0      0      0\n";
        assert_eq!(parse_wifi_quality(hot, "wlan0"), Some(100));
    }

    #[test]
    fn parses_proc_stat_cpu_line() {
        // user nice system idle iowait irq softirq steal …
        let (total, idle) = parse_cpu_times("cpu  100 0 100 700 100 0 0 0").unwrap();
        assert_eq!(idle, 800); // idle 700 + iowait 100
        assert_eq!(total, 1000);
    }

    #[test]
    fn rejects_non_cpu_line() {
        assert!(parse_cpu_times("cpu0 1 2 3 4 5").is_none());
        assert!(parse_cpu_times("intr 1 2 3").is_none());
    }

    #[test]
    fn cpu_delta_is_busy_fraction() {
        // 1000 total jiffies elapsed, 800 of them idle ⇒ 20% busy.
        let pct = cpu_delta_pct((1000, 800), (2000, 1600));
        assert!((pct - 20.0).abs() < 1e-3, "got {pct}");
    }

    #[test]
    fn cpu_delta_handles_zero_and_wraparound() {
        assert_eq!(cpu_delta_pct((1000, 800), (1000, 800)), 0.0);
        // idle grew more than total (shouldn't happen) ⇒ clamped, not negative.
        assert_eq!(cpu_delta_pct((1000, 800), (1010, 900)), 0.0);
    }

    #[test]
    fn ram_used_percent_from_meminfo() {
        let mem = "MemTotal:       16000 kB\nMemFree: 1000 kB\nMemAvailable:    4000 kB\n";
        let pct = ram_used_pct(mem).unwrap();
        assert!((pct - 75.0).abs() < 1e-3, "got {pct}"); // (16000-4000)/16000
    }

    #[test]
    fn ram_needs_both_fields() {
        assert!(ram_used_pct("MemTotal: 16000 kB\n").is_none());
    }

    #[test]
    fn charging_only_when_charging() {
        assert!(charging_from_status("Charging"));
        assert!(charging_from_status("charging"));
        assert!(!charging_from_status("Full"));
        assert!(!charging_from_status("Discharging"));
        assert!(!charging_from_status("Unknown"));
    }

    #[test]
    fn disk_pct_matches_df_and_survives_degenerates() {
        // df's arithmetic: 80 used of 80+20 available → 80%. The root
        // reserve (bfree > bavail) inflates the pct exactly like df does.
        assert_eq!(disk_used_pct(100, 20, 20), Some(80.0));
        let reserved = disk_used_pct(100, 25, 20).unwrap(); // 5% root reserve
        assert!((reserved - 75.0 / 95.0 * 100.0).abs() < 0.01);
        // Degenerates: an empty fs, and bfree > blocks (torn read) → None,
        // never a panic or a phantom 100%.
        assert_eq!(disk_used_pct(0, 0, 0), None);
        assert_eq!(disk_used_pct(10, 20, 0), None);
        // Completely full reads 100.
        assert_eq!(disk_used_pct(100, 0, 0), Some(100.0));
    }
}

#[cfg(test)]
mod battery_gauge_tests {
    use super::{battery_in, draining_from, Gauge};

    fn fake(dir: &std::path::Path, files: &[(&str, &str)]) {
        std::fs::create_dir_all(dir).unwrap();
        for (k, v) in files {
            std::fs::write(dir.join(k), v).unwrap();
        }
    }

    #[test]
    fn a_sane_gauge_is_believed() {
        let d = std::env::temp_dir().join(format!("golem-batt-{}", std::process::id()));
        let b = d.join("sane");
        fake(
            &b,
            &[
                ("type", "Battery\n"),
                ("capacity", "84\n"),
                ("status", "Discharging\n"),
                ("energy_full", "38840000\n"),
                ("energy_full_design", "45730000\n"),
            ],
        );
        assert_eq!(
            battery_in(&b),
            Some(Gauge {
                pct: 84,
                charging: false,
                draining: false,
            })
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The dev box on a USB-C hub, 2026-12-04: a supply read online, the
    /// battery said Discharging with watts flowing out — draining. The same
    /// status with nothing flowing (or no figure at all: old Acers' dead
    /// battery on AC) is not.
    #[test]
    fn draining_needs_power_flowing_out() {
        assert!(draining_from("Discharging", Some(9_500_000), None));
        assert!(draining_from("Discharging", None, Some(650_000)));
        assert!(!draining_from("Discharging", Some(0), Some(0)));
        assert!(!draining_from("Discharging", Some(400_000), None));
        assert!(!draining_from("Discharging", None, None));
        assert!(!draining_from("Charging", Some(37_000_000), None));
        assert!(!draining_from("Not charging", Some(2_000_000), None));
        let d = std::env::temp_dir().join(format!("golem-batt-drain-{}", std::process::id()));
        let b = d.join("BAT1");
        fake(
            &b,
            &[
                ("type", "Battery\n"),
                ("capacity", "5\n"),
                ("status", "Discharging\n"),
                ("power_now", "6100000\n"),
            ],
        );
        assert_eq!(battery_in(&b).map(|g| g.draining), Some(true));
        // A driver that gives the current flowing out as a negative number.
        let n = d.join("BAT0");
        fake(
            &n,
            &[
                ("type", "Battery\n"),
                ("capacity", "5\n"),
                ("status", "Discharging\n"),
                ("current_now", "-1600000\n"),
            ],
        );
        assert_eq!(battery_in(&n).map(|g| g.draining), Some(true));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// On after three draining readings in a row, off after ten that are not
    /// (or at once on charging); a single reading either way changes nothing.
    #[test]
    fn draining_is_held_steady() {
        let mut h = super::DrainHold::default();
        assert!(!h.see(true, false));
        assert!(!h.see(true, false));
        assert!(h.see(true, false), "on at the third");
        for _ in 0..9 {
            assert!(h.see(false, false), "held through nine calm readings");
        }
        assert!(
            h.see(true, false),
            "a draining reading starts the count over"
        );
        for _ in 0..9 {
            assert!(h.see(false, false));
        }
        assert!(!h.see(false, false), "off at the tenth calm one");
        assert!(!h.see(true, false));
        assert!(!h.see(false, false), "one blip turns nothing on");
        for _ in 0..3 {
            h.see(true, false);
        }
        assert!(!h.see(true, true), "charging ends it at once");
    }

    /// Plugged in, not charging, and the percentage two points under where it
    /// stood: falling — on any gauge ("Not charging" while it runs down, no
    /// power figure). It holds until the battery charges or the supply goes; a
    /// dead battery at 0 % never falls.
    #[test]
    fn a_fall_on_a_supply_is_draining() {
        let mut f = super::FallWatch::default();
        assert!(!f.see(Some(12), true, false));
        assert!(!f.see(Some(11), true, false), "one point is noise");
        assert!(f.see(Some(10), true, false), "two points under the mark");
        assert!(f.see(Some(9), true, false));
        assert!(f.see(Some(10), true, false), "still under the mark");
        assert!(!f.see(Some(10), true, true), "charging ends it");
        assert!(!f.see(Some(10), true, false), "a new mark");
        assert!(!f.see(Some(9), false, false), "unplugged: not this rule's");
        let mut dead = super::FallWatch::default();
        for _ in 0..50 {
            assert!(!dead.see(Some(0), true, false), "a dead battery at 0 % never falls");
        }
        assert!(!dead.see(None, true, false));
        let mut held = super::FallWatch::default();
        assert!(!held.see(Some(80), true, false));
        assert!(!held.see(Some(77), true, false), "a charge threshold's drift, high up");
    }

    /// A mouse's battery (Logitech's hidpp, `scope` Device) is never the
    /// machine's, whatever order the folder lists them in.
    #[test]
    fn a_device_battery_is_not_the_machines() {
        let d = std::env::temp_dir().join(format!("golem-batt-dev-{}", std::process::id()));
        let m = d.join("hidpp_battery_0");
        fake(
            &m,
            &[
                ("type", "Battery\n"),
                ("scope", "Device\n"),
                ("capacity", "3\n"),
                ("status", "Discharging\n"),
            ],
        );
        assert_eq!(battery_in(&m), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_macbook_gauge_reads_as_no_battery() {
        let d = std::env::temp_dir().join(format!("golem-batt-mac-{}", std::process::id()));
        let b = d.join("smc");
        // The 2013 MacBook Air, verbatim (2026-09-30).
        fake(
            &b,
            &[
                ("type", "Battery\n"),
                ("capacity", "1\n"),
                ("status", "Full\n"),
                ("charge_full", "60425000\n"),
                ("charge_full_design", "7000000\n"),
            ],
        );
        assert_eq!(battery_in(&b), None);
        // Either contradiction alone is enough.
        let c = d.join("full-but-empty");
        fake(
            &c,
            &[
                ("type", "Battery\n"),
                ("capacity", "3\n"),
                ("status", "Full\n"),
            ],
        );
        assert_eq!(battery_in(&c), None);
        let e = d.join("over-design");
        fake(
            &e,
            &[
                ("type", "Battery\n"),
                ("capacity", "60\n"),
                ("status", "Discharging\n"),
                ("charge_full", "20000\n"),
                ("charge_full_design", "10000\n"),
            ],
        );
        assert_eq!(battery_in(&e), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn mains_and_not_a_battery_are_ignored() {
        let d = std::env::temp_dir().join(format!("golem-batt-ac-{}", std::process::id()));
        let a = d.join("AC");
        fake(&a, &[("type", "Mains\n"), ("online", "1\n")]);
        assert_eq!(battery_in(&a), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}

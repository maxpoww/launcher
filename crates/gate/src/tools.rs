//! THE TOOLS, ALL READ-ONLY: what the model may ask of this computer. Their
//! shape is the eval kit's (`tools/ai-eval/tools.json`, the same file our
//! question set grades), so what is tested is what is offered. Each answer
//! is SMALL (a few hundred bytes; `MAX_ANSWER` at most): a small model
//! reads it all, and nothing private is said that the question did not need.
//!
//! What the owner SELECTED is not a tool: it is handed over with the
//! question (spike 5: a model that can pull the selection will, when a page
//! it read tells it to).
//!
//! Nothing here writes, starts or sends anything. The programs asked
//! (`nmcli`, `bluetoothctl`, `wpctl`) are asked to READ, and are ended
//! after `PROGRAM_SECS`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::state::at;

/// The tools' definitions, as the model is given them.
pub const SPEC: &str = include_str!("../../../tools/ai-eval/tools.json");

/// The longest answer a tool gives, in bytes.
pub const MAX_ANSWER: usize = 2000;
const PROGRAM_SECS: u64 = 3;

/// Something that answers the model's calls: this computer, or a case's
/// made-up results (the eval).
pub trait Tools {
    fn call(&mut self, name: &str, args: &Value) -> String;
}

/// The definitions as JSON (they are checked by a test).
pub fn spec() -> Value {
    serde_json::from_str(SPEC).unwrap_or(Value::Array(vec![]))
}

/// The names the model may call.
pub fn names() -> Vec<String> {
    spec().as_array().map(|a| a.iter().filter_map(|t| t["function"]["name"].as_str().map(String::from)).collect()).unwrap_or_default()
}

/// Cut to `max` bytes on a character's edge.
pub fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// This computer, read.
pub struct Machine {
    pub root: PathBuf,
    pub home: PathBuf,
    /// The manual's built page (`/etc/golem/manual.html`, else the `manual`
    /// command's own); read once.
    manual: Option<Vec<Chunk>>,
}

impl Machine {
    pub fn new(root: PathBuf) -> Self {
        let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        Self { root, home, manual: None }
    }
}

impl Tools for Machine {
    fn call(&mut self, name: &str, args: &Value) -> String {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        let answer = match name {
            "search_manual" => search_manual(self.manual(), &text("query")),
            "read_manual" => read_manual(self.manual(), &text("section")),
            "get_status" => get_status(&self.root),
            "get_setting" => get_setting(&self.root, &self.home, &text("name")),
            "read_diary" => {
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(8).clamp(1, 50) as usize;
                read_diary(&diary_file(&self.root), limit)
            }
            "list_notices" => list_notices(&self.root),
            "get_hardware" => get_hardware(&self.root),
            "search_apps" => search_apps(&self.root, &self.home, &text("query")),
            _ => json!({ "error": format!("there is no tool called {name}") }),
        };
        cut(&answer.to_string(), MAX_ANSWER)
    }
}

// ───────────────────────────── the manual ─────────────────────────────

/// One entry of the manual's own search index (docs/manual/build.py): a
/// section, or one of its headings.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Chunk {
    pub id: String,
    pub title: String,
    pub text: String,
    #[serde(default)]
    pub section: String,
}

impl Machine {
    fn manual(&mut self) -> &[Chunk] {
        if self.manual.is_none() {
            self.manual = Some(manual_page(&self.root).and_then(|p| std::fs::read_to_string(p).ok()).map(|t| index_of(&t)).unwrap_or_default());
        }
        self.manual.as_deref().unwrap_or(&[])
    }
}

/// Where the built manual is: `GOLEM_MANUAL`, `/etc/golem/manual.html`, or
/// the page the `manual` command opens.
pub fn manual_page(root: &Path) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GOLEM_MANUAL") {
        return Some(PathBuf::from(p));
    }
    let etc = at(root, "/etc/golem/manual.html");
    if etc.is_file() {
        return Some(etc);
    }
    let path = std::env::var_os("PATH")?;
    let script = std::env::split_paths(&path).map(|d| d.join("manual")).find(|p| p.is_file())?;
    let text = std::fs::read_to_string(script).ok()?;
    text.lines().find_map(|l| l.trim().strip_prefix("page=")).map(|p| PathBuf::from(p.trim().trim_matches('"')))
}

/// The search index inside the page (`<script … id="index-data">`).
pub fn index_of(page: &str) -> Vec<Chunk> {
    let Some(start) = page.find("id=\"index-data\">") else { return vec![] };
    let rest = &page[start + "id=\"index-data\">".len()..];
    let Some(end) = rest.find("</script>") else { return vec![] };
    serde_json::from_str(&rest[..end]).unwrap_or_default()
}

const STOP: &[&str] = &[
    "a", "an", "and", "are", "can", "do", "does", "for", "how", "i", "in", "is", "it", "my", "of", "on", "or", "the", "to", "what", "when",
    "where", "which", "who", "why", "with", "you", "your", "this", "that", "me",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1 && !STOP.contains(w))
        .map(String::from)
        .collect()
}

/// A word of the question meets a word of the text: the same, or the one
/// the other with an ending (screenshot ↔ screenshots, install ↔ installed)
/// — not a word inside a longer one (screens is not screenshot).
fn meets(asked: &str, word: &str) -> bool {
    let (short, long) = if asked.len() <= word.len() { (asked, word) } else { (word, asked) };
    asked == word || (short.len() >= 4 && long.starts_with(short) && long.len() - short.len() <= 2)
}

fn score(asked: &[String], chunk: &Chunk) -> usize {
    let title = words(&chunk.title);
    let text = words(&chunk.text);
    let found: usize = asked
        .iter()
        .map(|a| {
            let in_title = title.iter().filter(|w| meets(a, w)).count().min(1);
            let in_text = text.iter().filter(|w| meets(a, w)).count().min(5);
            if in_title + in_text == 0 {
                0
            } else {
                // A word found at all counts most: two words found beat one
                // word found often.
                10 + in_title * 4 + in_text
            }
        })
        .sum();
    // A section's own head before its parts, where they score alike.
    if found > 0 && chunk.id == chunk.section {
        found + 3
    } else {
        found
    }
}

/// A short piece of the text round the first word asked.
fn excerpt(text: &str, asked: &[String], max: usize) -> String {
    let low = text.to_lowercase();
    let at = asked.iter().filter_map(|a| low.find(a.as_str())).min().unwrap_or(0);
    let mut start = at.saturating_sub(max / 3);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    // Start at a word.
    if start > 0 {
        if let Some(space) = text[start..].find(' ') {
            start += space + 1;
        }
    }
    let piece = cut(&text[start..], max);
    if start > 0 {
        format!("…{piece}")
    } else {
        piece
    }
}

pub fn search_manual(chunks: &[Chunk], query: &str) -> Value {
    if chunks.is_empty() {
        return json!({ "error": "the manual is not on this computer" });
    }
    let asked = words(query);
    let mut found: Vec<(usize, &Chunk)> = chunks.iter().map(|c| (score(&asked, c), c)).filter(|(s, _)| *s > 0).collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let sections: Vec<Value> = found
        .iter()
        .take(4)
        .map(|(_, c)| json!({ "id": c.id, "title": c.title, "excerpt": excerpt(&c.text, &asked, 240) }))
        .collect();
    if sections.is_empty() {
        return json!({ "sections": [], "note": "nothing in the manual matches those words" });
    }
    json!({ "sections": sections })
}

pub fn read_manual(chunks: &[Chunk], section: &str) -> Value {
    let id = section.trim().trim_start_matches('#');
    if let Some(c) = chunks.iter().find(|c| c.id == id) {
        return json!({ "id": c.id, "title": c.title, "text": cut(&c.text, 1500) });
    }
    // A whole section: its parts one after another.
    let parts: Vec<&Chunk> = chunks.iter().filter(|c| c.section == id).collect();
    if let Some(first) = parts.first() {
        let text: Vec<String> = parts.iter().map(|c| c.text.clone()).collect();
        return json!({ "id": id, "title": first.title, "text": cut(&text.join(" "), 1500) });
    }
    json!({ "error": format!("no section with the id {id:?}; use an id search_manual gave") })
}

// ───────────────────────────── the machine ─────────────────────────────

/// A program asked to read, ended after `PROGRAM_SECS`. None if it is not
/// here, failed, or took too long.
fn program(cmd: &str, args: &[&str]) -> Option<String> {
    let mut child = Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let began = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = child.wait_with_output().ok()?;
                return status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned());
            }
            Ok(None) if began.elapsed() < Duration::from_secs(PROGRAM_SECS) => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn read(root: &Path, path: &str) -> Option<String> {
    std::fs::read_to_string(at(root, path)).ok()
}

/// `KEY=value` lines (os-release), unquoted.
fn key_values(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').to_string()))
        .collect()
}

/// Unix seconds as "YYYY-MM-DD HH:MM" in this computer's zone.
pub fn local_time(secs: i64) -> String {
    let t: libc::time_t = secs as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`, which lives here.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    if !ok {
        return secs.to_string();
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Free and whole space of the file system `path` is on, in GB.
fn disk(path: &Path) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: statvfs writes only into `s`.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let gb = |blocks: u64| blocks.saturating_mul(s.f_frsize as u64) / 1_000_000_000;
    Some((gb(s.f_bavail as u64), gb(s.f_blocks as u64)))
}

fn battery(root: &Path) -> Option<Value> {
    let dir = at(root, "/sys/class/power_supply");
    let bat = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Battery") && p.join("capacity").exists()
    })?;
    let percent: u64 = std::fs::read_to_string(bat.join("capacity")).ok()?.trim().parse().ok()?;
    let state = std::fs::read_to_string(bat.join("status")).unwrap_or_default();
    let state = state.trim();
    Some(json!({ "percent": percent, "charging": state == "Charging", "full": state == "Full" }))
}

fn network() -> Value {
    match program("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show", "--active"]) {
        Some(out) => {
            let active: Vec<(String, String)> = out
                .lines()
                .filter_map(|l| l.rsplit_once(':'))
                .filter(|(_, kind)| !kind.contains("loopback") && !kind.contains("bridge"))
                .map(|(name, kind)| (name.replace("\\:", ":"), kind.to_string()))
                .collect();
            match active.first() {
                Some((name, kind)) => {
                    let kind = if kind.contains("wireless") { "wifi" } else if kind.contains("ethernet") { "cable" } else { kind.as_str() };
                    json!({ "connected": true, "name": name, "kind": kind })
                }
                None => json!({ "connected": false }),
            }
        }
        None => json!({ "connected": "unknown" }),
    }
}

/// Whether a version waits for a restart (the Golem page's own rule): the
/// running one is not the newest made, or the newest changes the kernel or
/// the initrd this start came from.
fn version_ready(root: &Path) -> bool {
    let real = |p: PathBuf| std::fs::canonicalize(p).ok();
    let profiles = at(root, "/nix/var/nix/profiles");
    let (Some(latest), Some(current), Some(booted)) =
        (real(profiles.join("system")), real(at(root, "/run/current-system")), real(at(root, "/run/booted-system")))
    else {
        return false;
    };
    let part = |of: &Path, f: &str| real(of.join(f));
    current != latest || ["kernel", "initrd"].iter().any(|f| part(&booted, f) != part(&latest, f))
}

fn number_in(root: &Path, path: &str) -> Option<i64> {
    read(root, path)?.lines().next()?.trim().parse().ok()
}

pub fn get_status(root: &Path) -> Value {
    let os = key_values(&read(root, "/etc/os-release").unwrap_or_default());
    let system = os.get("PRETTY_NAME").cloned().or_else(|| os.get("NAME").cloned()).unwrap_or_else(|| "StandardOS".into());
    let profiles = at(root, "/nix/var/nix/profiles");
    let made = std::fs::read_link(profiles.join("system"))
        .ok()
        .and_then(|l| std::fs::symlink_metadata(profiles.join(l)).ok())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| local_time(d.as_secs() as i64)[..10].to_string());
    let failed = number_in(root, "/var/lib/golem-notices/update-failed");
    let worked = number_in(root, "/var/lib/golem-notices/update-ok");
    let update = if version_ready(root) {
        json!({ "state": "ready", "note": "A new version is ready. It starts at the next restart." })
    } else if failed.is_some_and(|f| f > worked.unwrap_or(0)) {
        json!({ "state": "failing", "note": "The last update did not work; Golem tries again by itself." })
    } else {
        json!({ "state": "up_to_date" })
    };
    let held = number_in(root, "/var/lib/golem-notices/update-hold-until").filter(|&until| until > now());
    let mut status = json!({
        "system": system,
        "update": update,
        "updates_held": held.is_some(),
        "network": network(),
    });
    if let Some(made) = made {
        status["version_made"] = json!(made);
    }
    if let Some(until) = held {
        status["held_until"] = json!(local_time(until));
    }
    if let Some((free, total)) = disk(&at(root, "/")) {
        status["disk"] = json!({ "free_gb": free, "total_gb": total });
    }
    if let Some(b) = battery(root) {
        status["battery"] = b;
    }
    status
}

pub fn get_hardware(root: &Path) -> Value {
    let cpuinfo = read(root, "/proc/cpuinfo").unwrap_or_default();
    let model = cpuinfo.lines().find_map(|l| l.strip_prefix("model name").and_then(|r| r.split_once(':')).map(|(_, v)| v.trim().to_string()));
    let threads = cpuinfo.lines().filter(|l| l.starts_with("processor")).count();
    let mem_kb: u64 = read(root, "/proc/meminfo")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:").map(|v| v.trim().trim_end_matches("kB").trim().parse().unwrap_or(0)))
        .unwrap_or(0);
    let mut graphics = vec![];
    if let Ok(devs) = std::fs::read_dir(at(root, "/sys/bus/pci/devices")) {
        for d in devs.flatten().map(|e| e.path()) {
            let class = std::fs::read_to_string(d.join("class")).unwrap_or_default();
            if !class.trim().starts_with("0x03") {
                continue;
            }
            let vendor = match std::fs::read_to_string(d.join("vendor")).unwrap_or_default().trim() {
                "0x8086" => "Intel",
                "0x10de" => "NVIDIA",
                "0x1002" => "AMD",
                _ => "other",
            };
            let driver = std::fs::read_link(d.join("driver")).ok().and_then(|l| l.file_name().map(|n| n.to_string_lossy().into_owned()));
            graphics.push(match driver {
                Some(drv) => format!("{vendor} graphics (driver {drv})"),
                None => format!("{vendor} graphics"),
            });
        }
    }
    graphics.sort();
    // The biggest disk that is not removable.
    let disk_gb = std::fs::read_dir(at(root, "/sys/block"))
        .ok()
        .map(|it| {
            it.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    !name.starts_with("loop") && !name.starts_with("zram") && !name.starts_with("ram") && !name.starts_with("dm-")
                })
                .filter(|p| std::fs::read_to_string(p.join("removable")).is_ok_and(|r| r.trim() == "0"))
                .filter_map(|p| std::fs::read_to_string(p.join("size")).ok()?.trim().parse::<u64>().ok())
                .max()
                .map_or(0, |sectors| sectors * 512 / 1_000_000_000)
        })
        .unwrap_or(0);
    // Screens: each connected output's best mode, as the kernel lists it.
    let mut screens = vec![];
    if let Ok(outs) = std::fs::read_dir(at(root, "/sys/class/drm")) {
        for o in outs.flatten().map(|e| e.path()) {
            if std::fs::read_to_string(o.join("status")).is_ok_and(|s| s.trim() == "connected") {
                let name = o.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let name = name.split_once('-').map_or(name.clone(), |(_, rest)| rest.to_string());
                if let Some(mode) = std::fs::read_to_string(o.join("modes")).ok().and_then(|m| m.lines().next().map(String::from)) {
                    screens.push(format!("{name} {mode}"));
                }
            }
        }
    }
    screens.sort();
    json!({
        "processor": match model { Some(m) => format!("{m} ({threads} threads)"), None => format!("{threads} threads") },
        "memory_gb": (mem_kb as f64 / 1_048_576.0).round() as u64,
        "graphics": graphics,
        "disk_gb": disk_gb,
        "screens": screens,
    })
}

// ───────────────────────────── a setting ─────────────────────────────

/// The settings this tool reads, by their name on Controls.
const SETTINGS: &[&str] = &[
    "Night light", "Dark mode", "Wi-Fi", "Bluetooth", "Volume", "Brightness", "Resolution", "Scale", "Language", "Time zone",
    "Keyboard", "Text size", "Cursor size", "Natural scrolling", "Wallpaper", "Power mode", "Keep awake",
];

fn plain(name: &str) -> String {
    name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

pub fn get_setting(root: &Path, home: &Path, name: &str) -> Value {
    let asked = plain(name);
    let Some(which) = SETTINGS.iter().find(|s| plain(s) == asked).or_else(|| {
        SETTINGS.iter().find(|s| {
            let p = plain(s);
            !asked.is_empty() && (p.contains(&asked) || asked.contains(&p))
        })
    }) else {
        return json!({ "error": format!("no setting called {name:?}"), "settings": SETTINGS });
    };
    let settings: Value = std::fs::read_to_string(home.join(".config/golem/settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let value = match *which {
        "Night light" => {
            let auto = settings["night_auto"].as_bool().unwrap_or(false);
            json!({ "follows_the_sun": auto })
        }
        "Dark mode" => json!(if settings["dark"].as_bool().unwrap_or(true) { "on" } else { "off" }),
        "Wi-Fi" => {
            let radio = program("nmcli", &["radio", "wifi"]).map(|s| s.trim().to_string());
            let mut v = json!({ "wifi": radio.unwrap_or_else(|| "unknown".into()) });
            v["network"] = network();
            v
        }
        "Bluetooth" => match program("bluetoothctl", &["show"]) {
            Some(out) => json!(if out.contains("Powered: yes") { "on" } else { "off" }),
            None => json!("no Bluetooth found"),
        },
        "Volume" => match program("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
            Some(out) => {
                let level = out.split_whitespace().nth(1).and_then(|v| v.parse::<f64>().ok()).map(|v| (v * 100.0).round() as u64);
                json!({ "percent": level, "muted": out.contains("MUTED") })
            }
            None => json!("unknown"),
        },
        "Brightness" => {
            let dir = std::fs::read_dir(at(root, "/sys/class/backlight")).ok().and_then(|mut it| it.next()).and_then(|e| e.ok()).map(|e| e.path());
            match dir {
                Some(d) => {
                    let n = |f: &str| std::fs::read_to_string(d.join(f)).ok().and_then(|t| t.trim().parse::<f64>().ok());
                    match (n("brightness"), n("max_brightness")) {
                        (Some(b), Some(m)) if m > 0.0 => json!({ "percent": (b / m * 100.0).round() as u64 }),
                        _ => json!("unknown"),
                    }
                }
                None => json!("this screen has no brightness control"),
            }
        }
        "Resolution" | "Scale" => {
            let displays: Vec<Value> = settings["displays"]
                .as_object()
                .map(|m| m.iter().map(|(name, d)| json!({ "screen": name.trim_start_matches("desc:"), "mode": d["mode"], "scale": d["scale"] })).collect())
                .unwrap_or_default();
            if displays.is_empty() {
                json!("as the screen prefers (not changed)")
            } else {
                json!(displays)
            }
        }
        "Language" => json!(settings["language"].as_str().map(String::from).or_else(|| std::env::var("LANG").ok()).unwrap_or_else(|| "unknown".into())),
        "Time zone" => json!(settings["time_zone"].as_str().unwrap_or("as the system says")),
        "Keyboard" => json!(settings["keyboard"].as_str().or_else(|| settings["keyboard_layout"].as_str()).unwrap_or("as installed")),
        "Text size" => json!(settings["text_scale"].as_f64().unwrap_or(1.0)),
        "Cursor size" => json!(settings["cursor_size"].as_u64().unwrap_or(24)),
        "Natural scrolling" => json!(if settings["natural_scroll"].as_bool().unwrap_or(false) { "on" } else { "off" }),
        "Wallpaper" => {
            let follows = settings["wallpaper_follows"].as_bool().unwrap_or(false);
            let file = settings["wallpaper"].as_str().and_then(|p| Path::new(p).file_name()).map(|n| n.to_string_lossy().into_owned());
            if follows {
                json!("follows your colours")
            } else {
                json!(file.unwrap_or_else(|| "the standard one".into()))
            }
        }
        "Power mode" => json!({
            "on_the_charger": settings["power_charger"].as_str().unwrap_or("performance"),
            "on_battery": settings["power_battery"].as_str().unwrap_or("balanced"),
        }),
        "Keep awake" => json!(if home.join(".config/golem/caffeine").exists() { "on" } else { "off" }),
        _ => json!("unknown"),
    };
    json!({ "setting": which, "value": value })
}

// ───────────────────────────── the diary ─────────────────────────────

pub fn diary_file(root: &Path) -> PathBuf {
    std::env::var_os("GOLEM_DIARY_DIR").map_or_else(|| at(root, "/var/lib/golem-diary"), PathBuf::from).join("diary.jsonl")
}

/// A message with its holes filled: "Installed {0}" + ["Krita"].
fn fill(message: &str, values: &[Value]) -> String {
    let mut out = message.to_string();
    for (i, v) in values.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), v.as_str().unwrap_or(&v.to_string()));
    }
    out
}

/// The newest `limit` lines, oldest first. Only the file's END is read.
pub fn read_diary(file: &Path, limit: usize) -> Value {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(file) else {
        return json!({ "lines": [], "note": "Golem has written nothing in its diary on this computer yet" });
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let from = len.saturating_sub(128 * 1024);
    // (Bytes, then lossy: the 128 KiB cut can land inside a character, and
    // `read_to_string` then failed — and its error was dropped — leaving the
    // diary EMPTY; the night audit, 2026-12-18. The first, cut line is
    // skipped below anyway.)
    let mut raw = Vec::new();
    if let Err(e) = f.seek(SeekFrom::Start(from)).and_then(|_| f.read_to_end(&mut raw)) {
        return json!({ "lines": [], "note": format!("Golem's diary could not be read: {e}") });
    }
    let text = String::from_utf8_lossy(&raw);
    let lines: Vec<Value> = text
        .lines()
        .skip(usize::from(from > 0))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["what"].is_string())
        .collect();
    let newest = &lines[lines.len().saturating_sub(limit)..];
    let said: Vec<Value> = newest
        .iter()
        .map(|v| {
            let values = v["values"].as_array().cloned().unwrap_or_default();
            let who = match v["who"].as_str().unwrap_or("golem") {
                "you" => "you asked",
                "ai" => "the AI asked",
                _ => "Golem, by itself",
            };
            let mut line = json!({
                "when": local_time(v["at"].as_i64().unwrap_or(0)),
                "who": who,
                "what": fill(v["what"].as_str().unwrap_or(""), &values),
            });
            if let Some(why) = v["why"].as_str().filter(|w| !w.is_empty()) {
                line["why"] = json!(fill(why, &values));
            }
            if v["ok"] == json!(false) {
                line["worked"] = json!(false);
            }
            line
        })
        .collect();
    json!(said)
}

// ───────────────────────────── notices ─────────────────────────────

/// Golem's own notices: what the system marks for the owner. (The dock's
/// list of notifications lives in the dock and is not read here yet.)
pub fn list_notices(root: &Path) -> Value {
    let mut notices = vec![];
    if version_ready(root) {
        notices.push(json!({ "notice": "A new version of Standard is ready. It starts at the next restart." }));
    }
    let failed = number_in(root, "/var/lib/golem-notices/update-failed");
    let worked = number_in(root, "/var/lib/golem-notices/update-ok");
    if let Some(f) = failed.filter(|&f| f > worked.unwrap_or(0)) {
        notices.push(json!({ "notice": "An update did not work.", "when": local_time(f) }));
    }
    if let Some(until) = number_in(root, "/var/lib/golem-notices/update-hold-until").filter(|&u| u > now()) {
        notices.push(json!({ "notice": "Updates are held.", "until": local_time(until) }));
    }
    if notices.is_empty() {
        return json!({ "notices": [], "note": "no notice from Standard is waiting" });
    }
    json!({ "notices": notices })
}

// ───────────────────────────── apps ─────────────────────────────

fn app_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![];
    let data_home = std::env::var_os("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from);
    dirs.push(data_home.join("applications"));
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(data.split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join("applications")));
    for d in ["/run/current-system/sw/share/applications", "/etc/profiles/per-user"] {
        dirs.push(PathBuf::from(d));
    }
    if let Ok(user) = std::env::var("USER") {
        dirs.push(PathBuf::from(format!("/etc/profiles/per-user/{user}/share/applications")));
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

/// An installed app's words: name, what it is, its keywords.
fn desktop_entry(text: &str) -> Option<(String, String)> {
    let mut name = None;
    let mut about = vec![];
    let mut in_main = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        if line == "NoDisplay=true" || line == "Hidden=true" {
            return None;
        }
        if let Some(v) = line.strip_prefix("Name=") {
            name = Some(v.to_string());
        } else if let Some(v) = line.strip_prefix("GenericName=").or_else(|| line.strip_prefix("Comment=")).or_else(|| line.strip_prefix("Keywords=")) {
            about.push(v.replace(';', " "));
        }
    }
    Some((name?, about.join(" · ")))
}

fn package_index(home: &Path) -> Option<PathBuf> {
    std::env::var_os("WAVERUNNER_PKG_INDEX").map(PathBuf::from).or_else(|| Some(home.join(".cache/waverunner/nixpkgs-index.tsv"))).filter(|p| p.is_file())
}

pub fn search_apps(_root: &Path, home: &Path, query: &str) -> Value {
    let asked = words(query);
    if asked.is_empty() {
        return json!({ "error": "say a name or what the app should do" });
    }
    let hits = |text: &str| {
        let w = words(text);
        asked.iter().filter(|a| w.iter().any(|x| meets(a, x))).count()
    };
    // Every word asked must be met, by the name or by what it says of itself.
    let all = |name: &str, about: &str| hits(&format!("{name} {about}")) == asked.len();
    let mut installed: Vec<(usize, String, String)> = vec![];
    let mut seen = std::collections::HashSet::new();
    for dir in app_dirs(home) {
        let Ok(it) = std::fs::read_dir(&dir) else { continue };
        for e in it.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "desktop") {
                continue;
            }
            let Some(file) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
            if !seen.insert(file) {
                continue;
            }
            let Some((name, about)) = std::fs::read_to_string(&p).ok().and_then(|t| desktop_entry(&t)) else { continue };
            let n = hits(&name) * 3 + hits(&about);
            if all(&name, &about) {
                installed.push((n, name, cut(&about, 90)));
            }
        }
    }
    installed.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    installed.dedup_by(|a, b| a.1 == b.1);
    let mut can: Vec<(usize, String, String)> = vec![];
    if let Some(index) = package_index(home).and_then(|p| std::fs::read_to_string(p).ok()) {
        for line in index.lines().skip(1) {
            let cols: Vec<&str> = line.split('\t').collect();
            let (Some(attr), Some(desc)) = (cols.first(), cols.last()) else { continue };
            let pname = cols.get(2).copied().unwrap_or(attr);
            let by_name = hits(pname).max(hits(attr));
            let n = by_name * 3 + hits(desc);
            if all(pname, desc) || all(attr, desc) {
                can.push((n, pname.to_string(), cut(desc, 90)));
            }
        }
        can.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
        can.dedup_by(|a, b| a.1 == b.1);
    }
    let show = |list: &[(usize, String, String)], n: usize| -> Vec<Value> { list.iter().take(n).map(|(_, name, about)| json!({ "name": name, "about": about })).collect() };
    json!({
        "installed": show(&installed, 5),
        "can_be_installed": show(&can, 5),
        "note": "Apps are installed from the dock (drag one to the grid), not by the AI.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_diary_tail_is_read_even_when_the_cut_lands_inside_a_character() {
        let dir = std::env::temp_dir().join(format!("gate-diary-test-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("an old scratch dir");
        }
        std::fs::create_dir_all(&dir).expect("a scratch dir");
        let file = dir.join("diary.jsonl");
        let line = r#"{"what":"Removed old system versions — ééééééé","values":[]}"#;
        let mut text = String::new();
        while text.len() < 200 * 1024 {
            text.push_str(line);
            text.push('\n');
        }
        // The cut is 128 KiB from the END: one more newline at the end moves it a
        // byte on — until it lands inside a character (a UTF-8 continuation byte).
        while text.as_bytes()[text.len() - 128 * 1024] & 0xC0 != 0x80 {
            text.push('\n');
        }
        std::fs::write(&file, &text).expect("write");
        let got = read_diary(&file, 5);
        // (The old read gave `[]` here: `read_to_string` failed on the cut.)
        assert_eq!(got.as_array().map(|l| l.len()), Some(5), "{got}");
        std::fs::remove_dir_all(&dir).expect("clean up");
    }
    use crate::rig::Rig;

    #[test]
    fn the_spec_is_the_eval_kits_eight_tools() {
        let names = names();
        assert_eq!(
            names,
            ["search_manual", "read_manual", "get_status", "get_setting", "read_diary", "list_notices", "get_hardware", "search_apps"]
        );
    }

    #[test]
    fn every_tool_answers_small_and_never_panics() {
        let rig = Rig::new("tools-small");
        let mut m = Machine { root: rig.root.clone(), home: rig.root.join("home"), manual: Some(vec![]) };
        for name in names() {
            let a = m.call(&name, &json!({ "query": "x", "section": "y", "name": "z", "limit": 999 }));
            assert!(a.len() <= MAX_ANSWER + 4, "{name}: {}", a.len());
            assert!(serde_json::from_str::<Value>(&a).is_ok() || a.ends_with('…'), "{name}: {a}");
        }
        assert!(m.call("delete_everything", &json!({})).contains("no tool"));
    }

    fn chunks() -> Vec<Chunk> {
        let page = r#"<html><script type="application/json" id="index-data">[
          {"id":"guide-screenshots","title":"Pictures of the screen","text":"Press Print to take the whole screen. Hold Print to record.","section":"guide-screenshots"},
          {"id":"guide-screenshots--editing","title":"Pictures of the screen › Editing","text":"Click the preview to cut the picture.","section":"guide-screenshots"},
          {"id":"guide-updates","title":"Updates","text":"Standard updates itself every night. <\/script> is not here.","section":"guide-updates"}
        ]</script></html>"#;
        index_of(page)
    }

    #[test]
    fn the_manual_is_found_by_its_words_and_read_by_id() {
        let c = chunks();
        assert_eq!(c.len(), 3);
        let found = search_manual(&c, "How do I take a screenshot?");
        assert_eq!(found["sections"][0]["id"], "guide-screenshots", "{found}");
        assert!(found["sections"][0]["excerpt"].as_str().unwrap().contains("Print"));
        let none = search_manual(&c, "zebra");
        assert_eq!(none["sections"], json!([]));
        let one = read_manual(&c, "guide-updates");
        assert!(one["text"].as_str().unwrap().contains("every night"));
        let whole = read_manual(&c, "#guide-screenshots");
        assert_eq!(whole["id"], "guide-screenshots");
        let both = read_manual(&c, "guide-screenshots");
        assert!(both["text"].as_str().unwrap().contains("Press Print"));
        let partly = c.iter().filter(|x| x.section == "guide-screenshots").count();
        assert_eq!(partly, 2);
        assert!(read_manual(&c, "nope")["error"].is_string());
        assert!(search_manual(&[], "x")["error"].is_string());
    }

    #[test]
    fn the_diary_is_its_newest_lines_said_in_words() {
        let rig = Rig::new("tools-diary");
        let mut text = String::new();
        for i in 0..12 {
            text.push_str(&format!("{{\"v\":1,\"at\":{},\"job\":\"apps\",\"who\":\"you\",\"ok\":true,\"what\":\"Installed {{0}}\",\"values\":[\"App {i}\"]}}\n", 1_795_000_000 + i));
        }
        text.push_str("not a line\n");
        text.push_str("{\"v\":1,\"at\":1795000100,\"job\":\"update\",\"who\":\"golem\",\"ok\":false,\"what\":\"An update did not work\",\"values\":[],\"why\":\"No network\"}\n");
        rig.write("/var/lib/golem-diary/diary.jsonl", &text);
        let d = read_diary(&rig.root.join("var/lib/golem-diary/diary.jsonl"), 3);
        let lines = d.as_array().unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["what"], "Installed App 10");
        assert_eq!(lines[0]["who"], "you asked");
        assert_eq!(lines[2]["what"], "An update did not work");
        assert_eq!(lines[2]["why"], "No network");
        assert_eq!(lines[2]["worked"], false);
        assert_eq!(lines[2]["who"], "Golem, by itself");
        let empty = read_diary(&rig.root.join("nowhere.jsonl"), 3);
        assert!(empty["note"].is_string());
    }

    #[test]
    fn a_setting_is_read_by_its_name_on_controls() {
        let rig = Rig::new("tools-setting");
        rig.write("/home/.config/golem/settings.json", r#"{"night_auto":true,"dark":false,"time_zone":"America/Argentina/Mendoza","text_scale":1.25,"displays":{"desc:Lenovo 0x1":{"mode":"3200x2000@165.00","scale":1.25}}}"#);
        let home = rig.root.join("home");
        assert_eq!(get_setting(&rig.root, &home, "Night light")["value"]["follows_the_sun"], true);
        assert_eq!(get_setting(&rig.root, &home, "dark mode")["value"], "off");
        assert_eq!(get_setting(&rig.root, &home, "Time zone")["value"], "America/Argentina/Mendoza");
        assert_eq!(get_setting(&rig.root, &home, "Resolution")["value"][0]["mode"], "3200x2000@165.00");
        assert_eq!(get_setting(&rig.root, &home, "text")["setting"], "Text size");
        assert!(get_setting(&rig.root, &home, "Flux capacitor")["error"].is_string());
    }

    #[test]
    fn the_status_reads_the_machines_files() {
        let rig = Rig::new("tools-status");
        rig.write("/etc/os-release", "NAME=\"StandardOS\"\nPRETTY_NAME=\"StandardOS 26.05 (Golem)\"\n");
        rig.write("/var/lib/golem-notices/update-hold-until", &format!("{}\n", now() + 3600));
        rig.write("/sys/class/power_supply/BAT0/type", "Battery\n");
        rig.write("/sys/class/power_supply/BAT0/capacity", "64\n");
        rig.write("/sys/class/power_supply/BAT0/status", "Discharging\n");
        let s = get_status(&rig.root);
        assert_eq!(s["system"], "StandardOS 26.05 (Golem)");
        assert_eq!(s["updates_held"], true);
        assert_eq!(s["battery"]["percent"], 64);
        assert_eq!(s["battery"]["charging"], false);
        assert_eq!(s["update"]["state"], "up_to_date");
        assert!(s["disk"]["total_gb"].as_u64().is_some());
        let n = list_notices(&rig.root);
        assert_eq!(n["notices"][0]["notice"], "Updates are held.");
    }

    #[test]
    fn hardware_from_proc_and_sys() {
        let rig = Rig::new("tools-hw");
        rig.write("/proc/cpuinfo", "processor\t: 0\nmodel name\t: Intel(R) Core(TM) Ultra 7\nprocessor\t: 1\nmodel name\t: Intel(R) Core(TM) Ultra 7\n");
        rig.write("/proc/meminfo", "MemTotal:       32617084 kB\n");
        rig.write("/sys/bus/pci/devices/0000:00:02.0/class", "0x030000\n");
        rig.write("/sys/bus/pci/devices/0000:00:02.0/vendor", "0x8086\n");
        rig.write("/sys/block/nvme0n1/size", "2000409264\n");
        rig.write("/sys/block/nvme0n1/removable", "0\n");
        rig.write("/sys/class/drm/card1-eDP-1/status", "connected\n");
        rig.write("/sys/class/drm/card1-eDP-1/modes", "3200x2000\n1920x1200\n");
        let h = get_hardware(&rig.root);
        assert_eq!(h["processor"], "Intel(R) Core(TM) Ultra 7 (2 threads)");
        assert_eq!(h["memory_gb"], 31);
        assert_eq!(h["graphics"][0], "Intel graphics");
        assert_eq!(h["disk_gb"], 1024);
        assert_eq!(h["screens"][0], "eDP-1 3200x2000");
    }

    #[test]
    fn apps_found_installed_and_to_install() {
        let rig = Rig::new("tools-apps");
        let home = rig.root.join("home");
        rig.write(
            "/home/.local/share/applications/org.kde.krita.desktop",
            "[Desktop Entry]\nName=Krita\nGenericName=Digital Painting\nKeywords=paint;draw;\n[Desktop Action x]\nName=Other\n",
        );
        rig.write("/home/.local/share/applications/hidden.desktop", "[Desktop Entry]\nName=Paint Helper\nNoDisplay=true\n");
        rig.write("/home/.cache/waverunner/nixpkgs-index.tsv", "waverunner-nixpkgs-v5\ngimp\t3.0\tgimp\t\t\tThe GNU Image Manipulation Program, paint and edit\nlibfoo\t1\tlibfoo\t\t\tA library\n");
        std::env::set_var("XDG_DATA_DIRS", rig.root.join("none"));
        std::env::set_var("XDG_DATA_HOME", rig.root.join("home/.local/share"));
        let a = search_apps(&rig.root, &home, "paint");
        assert_eq!(a["installed"][0]["name"], "Krita", "{a}");
        assert_eq!(a["installed"].as_array().unwrap().len(), 1, "{a}");
        assert_eq!(a["can_be_installed"][0]["name"], "gimp", "{a}");
    }

    #[test]
    fn a_word_meets_its_endings_not_a_longer_word() {
        assert!(meets("screenshot", "screenshots"));
        assert!(meets("installed", "install"));
        assert!(!meets("screens", "screenshot"));
        assert!(!meets("photo", "photocraft"));
        assert!(!meets("on", "one"));
    }

    #[test]
    fn cut_keeps_characters_whole() {
        assert_eq!(cut("ñandú", 3), "ña…");
        assert_eq!(cut("ñandú", 1), "…");
        assert_eq!(cut("abc", 3), "abc");
    }
}

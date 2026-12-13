//! Live display settings: a screen's **scale** and **resolution**, changed
//! from the control panel and applied at once — no rebuild, no config reload
//! (Max, 2026-10-01: these settings "dont really need a rebuild … i want it
//! to happen live").
//!
//! Three files, one job each:
//!
//! - **Golem's defaults** stay in the system's `hyprland.lua` (immutable,
//!   updated with the system).
//! - **The owner's choices** live in `~/.config/golem/settings.json`, the one
//!   settings file every consumer reads. This module owns its `displays` key
//!   and writes every other key back as it found it.
//! - **The compositor's copy** is `~/.config/golem/settings.lua`, generated
//!   here from the JSON. Golem's `hyprland.lua` runs it last, at compositor
//!   start and on every reload, so a choice is on the screen from the first
//!   frame and does not need this daemon to put it there.
//!
//! A change is put on the screen with the very rule the file holds
//! (`hl.monitor` through `hyprctl eval`), then saved. Nothing is re-asserted
//! from here afterwards: the compositor keeps a monitor rule until its config
//! is read again, and reading the config runs the file.
//!
//! **A scale** can only make things larger or smaller, so it is saved as it
//! is set. **A resolution** can leave the screen black, so it is only tried:
//! it goes back by itself after [`KEEP_SECS`] unless the owner keeps it, and
//! it is not written anywhere until then — a mode the panel cannot show never
//! reaches the file the next login reads.
//!
//! A screen is known by its description (`desc:Maker Model Serial`), the same
//! selector Golem's own rules use, so a choice follows the panel across ports.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::{hypr, App};
use crate::i18n::tr;

/// How long a tried resolution stays up before it goes back by itself.
pub(crate) const KEEP_SECS: u64 = 15;
/// How long the compositor is given to put a rule on the screen before the
/// panel reads the screen back (a rule lands with the next rendered frame).
const SETTLE: Duration = Duration::from_millis(350);

/// The pointer is put back this long after a change of scale at the latest
/// (normally as soon as our own surface is told the new scale).
const POINTER_DEADLINE: Duration = Duration::from_millis(150);

/// The compositor counts a scale in 120ths (the fractional-scale protocol).
const SCALE_UNIT: f64 = 120.0;
/// The scales the panel offers: from this one up…
const OFFER_MIN: f64 = 0.75;
/// …while the screen still looks at least this large (long side, short
/// side), so the panel that set a scale can always be reached to undo it.
const OFFER_LOGICAL_MIN: (f64, f64) = (960.0, 540.0);
/// Offered scales are at least this far apart (as a ratio): 1.042 next to
/// 1.0 is not a choice anyone can see.
const OFFER_GAP: f64 = 1.075;
/// Any scale a rule may carry at all (the `display` verb, the saved file).
const SCALE_RANGE: (f64, f64) = (0.5, 3.0);

/// A video mode: pixels and refresh rate (`0.0` = whatever the panel picks).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mode {
    pub w: u32,
    pub h: u32,
    pub hz: f64,
}

impl Mode {
    /// Read `1440x900@60.00Hz` (the compositor's), `1440x900@60` or
    /// `1440x900`.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_suffix("Hz").unwrap_or(text);
        let (size, hz) = match text.split_once('@') {
            Some((size, hz)) => (size, hz.parse::<f64>().ok()?),
            None => (text, 0.0),
        };
        let (w, h) = size.split_once('x')?;
        let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
        (w > 0 && h > 0 && hz.is_finite() && (0.0..=1000.0).contains(&hz)).then_some(Self { w, h, hz })
    }

    /// As a monitor rule's `mode`. Built from the numbers, never from the
    /// text it was read from: this is what reaches the generated Lua.
    pub(crate) fn rule(&self) -> String {
        if self.hz > 0.0 {
            format!("{}x{}@{:.2}", self.w, self.h, self.hz)
        } else {
            format!("{}x{}", self.w, self.h)
        }
    }

    pub(crate) fn same_size(&self, other: &Mode) -> bool {
        self.w == other.w && self.h == other.h
    }

    fn same(&self, other: &Mode) -> bool {
        self.same_size(other) && (self.hz - other.hz).abs() < 0.5
    }
}

/// A connected screen, as the compositor reports it.
#[derive(Debug, Clone)]
pub(crate) struct Monitor {
    /// Connector (`eDP-1`).
    pub name: String,
    /// `Maker Model Serial`: what the screen is known by.
    pub desc: String,
    pub model: String,
    pub mode: Mode,
    pub scale: f64,
    pub modes: Vec<Mode>,
    pub focused: bool,
    /// Its top-left corner among the screens, in logical pixels.
    pub pos: (f64, f64),
    /// How it is turned: the compositor's `transform` (0 as made, 1 a
    /// quarter, 2 a half, 3 three quarters; 4–7 flipped).
    pub transform: u8,
    /// Its real size in millimetres, as it says (0: it does not), as made.
    pub mm: (u32, u32),
    /// Another screen connected says it is the same (maker, model and
    /// serial: two of one TV, a serial like 0x00000001): it is known by its
    /// connector instead, or the two would share every choice.
    pub twin: bool,
    /// It shows another screen's picture (the Monitors page's Mirror): no
    /// screen of its own, nothing of the shell's stands on it.
    pub mirror: bool,
    /// Whether it can do adaptive sync, as the compositor says (Golem's
    /// Hyprland: `vrrCapable`, the kernel's word); `None`: it does not say.
    pub vrr_capable: Option<bool>,
    /// Whether it can show HDR, as the compositor says (Golem's Hyprland:
    /// `hdrCapable`, from its EDID); `None`: it does not say.
    pub hdr_capable: Option<bool>,
    /// Whether it SHOWS HDR now (the compositor's `colorManagementPreset`):
    /// Golem's default "auto" is HDR on a real HDR panel only, so the page
    /// says what is, not what a default would be.
    pub hdr_on: bool,
}

impl Monitor {
    /// The rule selector this screen's choice is saved under.
    pub(crate) fn selector(&self) -> String {
        if self.desc.is_empty() || self.twin {
            self.name.clone()
        } else {
            format!("desc:{}", self.desc)
        }
    }

    /// What to call it: a laptop's own panel has a model nobody knows it by.
    pub(crate) fn title(&self) -> String {
        let built_in = ["eDP", "LVDS", "DSI"].iter().any(|p| self.name.starts_with(p));
        if built_in {
            tr("Built-in screen").to_owned()
        } else if self.model.is_empty() {
            self.name.clone()
        } else {
            self.model.clone()
        }
    }
}

/// Read the compositor's `j/monitors` reply.
pub(crate) fn parse_monitors(json: &serde_json::Value) -> Vec<Monitor> {
    let all = json
        .as_array()
        .into_iter()
        .flatten()
        // (Not a screen of the owner's: the compositor's stand-in while no
        // screen is on, a nested compositor's own window.)
        .filter(|m| m["name"].as_str().is_some_and(|n| !stand_in(n)))
        // (Nor a screen that is on with NO PICTURE, 0x0: a monitor asleep as it
        // was plugged in lists no modes. Nothing can be chosen for it, one
        // rule made from it is refused and took every other screen's with it
        // (`apply_all`), and with the lid shut it counted as "another screen
        // on": the built-in went off for a screen showing nothing. A screen
        // turned OFF keeps its place here whatever size it reports.)
        .filter(|m| !modeless(m))
        .filter_map(|m| {
            let (w, h) = (m["width"].as_u64()?, m["height"].as_u64()?);
            let mode = Mode {
                w: u32::try_from(w).ok()?,
                h: u32::try_from(h).ok()?,
                hz: m["refreshRate"].as_f64().unwrap_or(0.0),
            };
            let mut modes: Vec<Mode> = m["availableModes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| Mode::parse(t.as_str()?))
                .collect();
            if !modes.iter().any(|x| x.same(&mode)) {
                modes.push(mode);
            }
            // (A rig's headless output lists one mode: rates made up for it.)
            for hz in crate::refresh::rig_rates() {
                let made = Mode { hz, ..mode };
                if !modes.iter().any(|x| x.same(&made)) {
                    modes.push(made);
                }
            }
            // The reply rounds the scale to two places (1.125 reads 1.13):
            // the real one is the clean scale it stands for.
            let reported = m["scale"].as_f64().unwrap_or(1.0);
            let scale = nearest_clean(mode.w, mode.h, reported)
                .filter(|s| (s - reported).abs() < 0.006)
                .unwrap_or(reported);
            Some(Monitor {
                name: m["name"].as_str()?.to_owned(),
                desc: m["description"].as_str().unwrap_or("").trim().to_owned(),
                model: m["model"].as_str().unwrap_or("").trim().to_owned(),
                mode,
                scale,
                modes,
                focused: m["focused"].as_bool().unwrap_or(false),
                pos: (m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0)),
                transform: m["transform"].as_u64().and_then(|t| u8::try_from(t).ok()).unwrap_or(0),
                mm: (
                    m["physicalWidth"].as_u64().and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
                    m["physicalHeight"].as_u64().and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
                ),
                twin: false,
                mirror: m["mirrorOf"].as_str().is_some_and(|of| of != "none"),
                vrr_capable: m["vrrCapable"].as_bool(),
                hdr_capable: m["hdrCapable"].as_bool(),
                hdr_on: m["colorManagementPreset"].as_str().is_some_and(|cm| cm.starts_with("hdr")),
            })
        })
        .collect();
    with_twins(all)
}

/// Whether this entry of the compositor's reply is a screen that is on but
/// has no mode (see `parse_monitors`; `App::monitors_modeless`).
pub(crate) fn modeless(m: &serde_json::Value) -> bool {
    m["disabled"].as_bool() != Some(true) && (m["width"].as_u64() == Some(0) || m["height"].as_u64() == Some(0))
}

/// Whether output `name` is no screen of the owner's: Hyprland's FALLBACK
/// (put up while no screen is on — with the lid shut it was counted as
/// "another screen" and the built-in went off again), or the window a
/// nested compositor draws in (`WAYLAND-1`, `X11-1`).
pub(crate) fn stand_in(name: &str) -> bool {
    name.starts_with("FALLBACK") || name.starts_with("WAYLAND-") || name.starts_with("X11-")
}

/// Every connected screen's selector — those off and those on with no
/// picture included — as a set of screens is known (`monitors_page::set_key`).
pub(crate) fn connected_set() -> String {
    let Some(json) = hypr::monitors_all_json() else {
        return String::new();
    };
    let raw: Vec<(String, String)> = json
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| Some((m["name"].as_str()?.to_owned(), m["description"].as_str().unwrap_or("").trim().to_owned())))
        .filter(|(n, _)| !stand_in(n))
        .collect();
    let sels: Vec<String> = raw
        .iter()
        .map(|(n, d)| {
            // (Two that say the same are known by their connectors.)
            let twin = !d.is_empty() && raw.iter().filter(|(_, o)| o == d).count() > 1;
            if d.is_empty() || twin {
                n.clone()
            } else {
                format!("desc:{d}")
            }
        })
        .collect();
    crate::monitors_page::set_key(sels.iter().map(String::as_str))
}

/// The screens, those that say they are the same as another connected one
/// marked (`Monitor::twin`).
fn with_twins(mut all: Vec<Monitor>) -> Vec<Monitor> {
    let descs: Vec<String> = all.iter().map(|m| m.desc.clone()).collect();
    for m in &mut all {
        m.twin = !m.desc.is_empty() && descs.iter().filter(|d| **d == m.desc).count() > 1;
    }
    all
}

/// The choices kept under a description two connected screens share
/// (`desc:…`, from before the second was plugged in), handed to each by
/// its connector: kept under the description, one rule would go on both —
/// and it was the one the compositor kept. Golem's settings; the dock's own
/// (`dock_sizes`, `launcher_screens_off`) by `rename`.
pub(crate) fn part_twins(monitors: &[Monitor], mut rename: impl FnMut(&str, &[String])) {
    let mut shared: Vec<(String, Vec<String>)> = Vec::new();
    for m in monitors.iter().filter(|m| m.twin) {
        let key = format!("desc:{}", m.desc);
        match shared.iter_mut().find(|(k, _)| *k == key) {
            Some((_, names)) => names.push(m.name.clone()),
            None => shared.push((key, vec![m.name.clone()])),
        }
    }
    if shared.is_empty() {
        return;
    }
    GolemSettings::change(|g| {
        let mut changed = false;
        for (key, names) in &shared {
            if let Some(choice) = g.displays.remove(key) {
                for name in names {
                    g.displays.entry(name.clone()).or_insert_with(|| choice.clone());
                }
                changed = true;
            }
            if let Some(place) = g.monitors.places.remove(key) {
                for name in names {
                    g.monitors.places.entry(name.clone()).or_insert(place);
                }
                changed = true;
            }
            // (And what its Refresh rate and HDR rows chose.)
            if let Some(refresh) = g.monitors.refresh.remove(key) {
                for name in names {
                    g.monitors.refresh.entry(name.clone()).or_insert_with(|| refresh.clone());
                }
                changed = true;
            }
            if let Some(hdr) = g.monitors.hdr.remove(key) {
                for name in names {
                    g.monitors.hdr.entry(name.clone()).or_insert(hdr);
                }
                changed = true;
            }
            if g.monitors.picked.as_deref() == Some(key.as_str()) {
                g.monitors.picked = names.first().cloned();
                changed = true;
            }
        }
        if changed {
            info!("display: two screens say they are the same; each kept by its connector");
            g.store();
        }
    });
    for (key, names) in &shared {
        rename(key, names);
    }
}

/// The connected screens, or none when the compositor does not answer.
pub(crate) fn monitors() -> Vec<Monitor> {
    hypr::monitors_json().map(|json| parse_monitors(&json)).unwrap_or_default()
}

/// Every screen that is on, those showing another's picture (Mirror) too:
/// the Monitors page's screens. ([`monitors`] leaves a mirror out — the
/// compositor does: nothing can be put on it.)
pub(crate) fn monitors_shown() -> Vec<Monitor> {
    let Some(json) = hypr::monitors_all_json() else {
        return Vec::new();
    };
    let on: Vec<serde_json::Value> = json
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["disabled"].as_bool() != Some(true))
        .cloned()
        .collect();
    parse_monitors(&serde_json::Value::Array(on))
}

/// The size, in pixels, of the picture that covers the biggest of these
/// screens exactly (what a wallpaper made to measure is drawn at: the
/// picture program puts ONE picture on every screen and fits it to each, so
/// the biggest screen is the one that must not be asked to stretch it).
pub(crate) fn largest_screen(monitors: &[Monitor]) -> Option<(u32, u32)> {
    monitors
        .iter()
        .map(|m| (m.mode.w, m.mode.h))
        .filter(|(w, h)| *w > 0 && *h > 0)
        .max_by_key(|(w, h)| u64::from(*w) * u64::from(*h))
}

/// The wallpaper's size now: the biggest connected screen's, in pixels.
/// Asks the compositor (a socket): call it from a thread.
pub(crate) fn wallpaper_size() -> Option<(u32, u32)> {
    largest_screen(&monitors())
}

/// Every scale, in 120ths, that divides a `w`×`h` panel into whole logical
/// pixels — the only ones the compositor takes as given (any other it moves
/// to the nearest of these and complains).
fn clean_units(w: u32, h: u32) -> Vec<u32> {
    let (lo, hi) = ((SCALE_RANGE.0 * SCALE_UNIT) as u32, (SCALE_RANGE.1 * SCALE_UNIT) as u32);
    let (pw, ph) = (u64::from(w) * 120, u64::from(h) * 120);
    (lo..=hi).filter(|&k| pw.is_multiple_of(u64::from(k)) && ph.is_multiple_of(u64::from(k))).collect()
}

/// The clean scale nearest `want` for a `w`×`h` panel.
pub(crate) fn nearest_clean(w: u32, h: u32, want: f64) -> Option<f64> {
    clean_units(w, h)
        .into_iter()
        .map(|k| f64::from(k) / SCALE_UNIT)
        .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()))
}

/// The scales the panel offers for a `w`×`h` panel now at `current`: clean,
/// not so large the panel itself no longer fits, and far enough apart to
/// tell apart — the round ones first when two crowd each other. `current`
/// is always among them.
pub(crate) fn scale_stops(w: u32, h: u32, current: f64) -> Vec<f64> {
    let current = (current * SCALE_UNIT).round() as u32;
    let (long, short) = (f64::from(w.max(h)), f64::from(w.min(h)));
    let offered = |k: u32| {
        let s = f64::from(k) / SCALE_UNIT;
        // 100 % (the panel's own pixels) always: whatever was chosen, the way
        // home is one click — even on a panel too small for the size rule.
        k == current || k == SCALE_UNIT as u32 || (s >= OFFER_MIN && long / s >= OFFER_LOGICAL_MIN.0 && short / s >= OFFER_LOGICAL_MIN.1)
    };
    // Whole and half scales, then quarters, then eighths, then the rest.
    let rank = |k: u32| {
        if k == current {
            0
        } else {
            [60, 30, 15].iter().position(|&step| k.is_multiple_of(step)).map_or(4, |i| i + 1)
        }
    };
    let mut units: Vec<u32> = clean_units(w, h).into_iter().filter(|&k| offered(k)).collect();
    units.sort_by_key(|&k| (rank(k), k));
    let mut kept: Vec<u32> = Vec::new();
    for k in units {
        if kept.iter().all(|&j| f64::from(k.max(j)) / f64::from(k.min(j)) >= OFFER_GAP) {
            kept.push(k);
        }
    }
    // ALWAYS a choice (Max, 2026-10-02): a panel whose width has a large
    // prime factor has almost no clean scales — 1366×768 (1366 = 2·683)
    // allows only 50, 67, 100 and 200 %, and the rules above left 100 %
    // alone, so the ASUS showed no Scale options at all. Then offer the
    // nearest clean scale on each side of the current one, the smaller even
    // under the usual floor, the larger only if the panel still fits.
    // Each side prefers the nearest stop far enough away to see, else the
    // nearest at all.
    if kept.len() < 2 {
        let clean = clean_units(w, h);
        let apart = |k: u32| f64::from(k.max(current)) / f64::from(k.min(current)) >= OFFER_GAP;
        let below: Vec<u32> = clean.iter().copied().filter(|&k| k < current).collect();
        let above: Vec<u32> = clean.iter().copied().filter(|&k| k > current && offered(k)).collect();
        if let Some(k) = below.iter().copied().filter(|&k| apart(k)).max().or_else(|| below.iter().copied().max()) {
            kept.push(k);
        }
        if let Some(k) = above.iter().copied().filter(|&k| apart(k)).min() {
            kept.push(k);
        }
    }
    // The way home survives the crowding rule: from 101.7 % (a 976×549
    // panel) the 100 % next to it is still the one to offer.
    let home = SCALE_UNIT as u32;
    if !kept.contains(&home) && clean_units(w, h).contains(&home) {
        kept.retain(|&k| k == current || f64::from(k.max(home)) / f64::from(k.min(home)) >= OFFER_GAP);
        kept.push(home);
    }
    kept.sort_unstable();
    kept.into_iter().map(|k| f64::from(k) / SCALE_UNIT).collect()
}

/// Where the pointer belongs after a change of scale so that it has not
/// moved on the glass.
///
/// The compositor keeps the pointer's LOGICAL position through the change,
/// and a logical pixel is exactly what changes size: left alone the pointer
/// leaps toward or away from the screen's corner by the ratio of the two
/// scales — off the very pill that was just clicked. `cursor` and `origin`
/// (the screen's corner) are global logical positions before the change;
/// `px` is the screen in pixels. `None` when the pointer is on another
/// screen.
fn pointer_after(cursor: (f64, f64), origin: (f64, f64), px: (u32, u32), old: f64, new: f64) -> Option<(f64, f64)> {
    let (dx, dy) = (cursor.0 - origin.0, cursor.1 - origin.1);
    let inside = dx >= 0.0 && dy >= 0.0 && dx * old < f64::from(px.0) && dy * old < f64::from(px.1);
    inside.then(|| (origin.0 + dx * old / new, origin.1 + dy * old / new))
}

/// A pointer to put back once the compositor has made a change of scale.
pub(crate) struct PointerFix {
    to: (f64, f64),
    /// The scale being waited for, in 120ths.
    scale120: u32,
}

/// What the owner chose for one screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DisplayChoice {
    /// `WxH@Hz`.
    pub mode: String,
    pub scale: f64,
    /// Where it sits among the screens (`auto`, `0x0`…): set by the
    /// Monitors page's arrangement; absent means `auto`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    /// How it is turned (the compositor's `transform`, 0–3): set by the
    /// Monitors page's turning corners; absent means as made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<u8>,
}

/// The keyboard layout the owner chose, in xkb's names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct KeyboardChoice {
    pub layout: String,
    #[serde(default)]
    pub variant: String,
    /// xkb options (`grp:alt_shift_toggle` for a second script). The panel
    /// does not set them; the installer's seed may.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub options: String,
}

/// `~/.config/golem/settings.json`: the owner's live settings. Only
/// `displays` is this module's; the rest is carried through untouched.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct GolemSettings {
    /// Rule selector (`desc:…`) → the choice for that screen.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub displays: BTreeMap<String, DisplayChoice>,
    /// Light effects: the compositor's blur off (the gear's Graphics page).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub light_effects: bool,
    /// The control panel's own choices ([`crate::controls`]); absent means
    /// the system's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<KeyboardChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub natural_scroll: Option<bool>,
    /// The pointer's speed, -1..1 (the compositor's `input.sensitivity`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer_speed: Option<f64>,
    /// THE MOUSE AND TOUCHPAD WHOLE (the Controls gap audit, 2026-11-06;
    /// `input_page.rs`): tap to click, how the right click is made ("two"
    /// fingers or the "corner"), the left hand, the touchpad still while
    /// typing, and the mouse's own speed, given to the mice by name
    /// (`mouse_names`: read as it is set and at every start).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tap_to_click: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_click: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_handed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typing_stills_touchpad: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouse_speed: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mouse_names: Vec<String>,
    /// THE MOUSE'S OWN PAGE (Controls → Mouse, 2026-12-03, `mouse/`): the
    /// wheel's direction and speed and the acceleration (the compositor's,
    /// for the mice by name), and each model's own choices (its protocol's).
    #[serde(default, skip_serializing_if = "crate::mouse::MouseChoice::is_default")]
    pub mouse: crate::mouse::MouseChoice,
    /// THE KEYS: how often a held key repeats (a second) and after how long
    /// (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_delay: Option<u32>,
    /// THE AIDS (`access_page.rs`): the pointer's size (the cursor theme's
    /// pixels), the screen magnified round the pointer (the compositor's
    /// zoom, 1 = off), less motion, and the text's size — one factor the
    /// apps (dconf) and the shell's own zooms share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_size: Option<u32>,
    /// The space between tiled windows, in px (Controls → Tiles, a
    /// slider); absent = Golem's own ([`GOLEM_GAP`], hyprland.lua's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_gap: Option<u32>,
    /// Which parts of Golem have round corners (Controls → Rounded corners,
    /// [`crate::corners`]); as made = all of them, not written.
    #[serde(default, skip_serializing_if = "crate::corners::Corners::is_default")]
    pub corners: crate::corners::Corners,
    /// Which windows wear a title bar, the side its buttons are on and
    /// their colours (Controls → Tiles, [`crate::title_bars`]); as made =
    /// the floating windows, at the left, in colour — not written.
    #[serde(default, skip_serializing_if = "crate::title_bars::TitleBars::is_default")]
    pub title_bars: crate::title_bars::TitleBars,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magnifier: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduce_motion: Option<bool>,
    /// THE STANDARD's two accessibility switches (Controls → Accessibility;
    /// `tokens::set_reduce_transparency`, `tokens::set_increase_contrast`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduce_transparency: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub increase_contrast: Option<bool>,
    /// "Dim windows out of focus" (Controls → Tiles; THE STANDARD D10, off
    /// as shipped: `tokens::set_dim_unfocused`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dim_unfocused: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_scale: Option<f64>,
    /// THE LOCK SCREEN as the session starts (`idle_page.rs`): the password
    /// asked when the computer is turned on. `None` = Golem's own (it asks);
    /// read by Golem's `lock --login` straight from this file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_at_start: Option<bool>,
    /// THE LOCK SCREEN'S BACKGROUND (Controls → Lock screen; Max,
    /// 2026-11-26: "the same BG as on the desktop", then "let me choose a
    /// different BG for the lock screen"): `"colour"` = the palette's ground;
    /// `"picture"` = `lock_picture`; absent = the desktop's wallpaper. Each
    /// veiled as the desktop is (`palette::lock_back`); one that moves (a
    /// GIF, a film) moves on the lock screen too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_background: Option<String>,
    /// The lock screen's own picture (`lock_background` = "picture").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_picture: Option<String>,
    /// WHAT THE LOCK SCREEN SHOWS beyond the Standard's fixed parts (Controls
    /// → Lock screen, "On the lock screen"; 2026-11-27, the study "The
    /// Standard lock screen"): what plays, with its buttons, and the
    /// notifications that came while locked (which app, how many; never their
    /// text) — on unless turned off. Golem's `golem-lock-feed` reads them
    /// from the lock screen's file (`palette::hyprlock_conf`). (The weather
    /// was a third, gone on 2026-11-28: an old `lock_weather` key is let be.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_media: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_notes: Option<bool>,
    /// THE CLOCK in twelve hours (the bar's pill, `options.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_12h: Option<bool>,
    /// THE NIGHT LIGHT BY ITSELF (`screen.rs` `night_light_tick`): on at
    /// dusk, off at dawn, at the warmth last chosen (`night_k`, kelvin).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night_auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night_k: Option<u32>,
    /// The apps' look: dark, or light.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<bool>,
    /// The session's locale (`es_BO.UTF-8`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The session's time zone (`America/La_Paz`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    /// The picture on the desktop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<String>,
    /// The wallpaper FOLLOWS the colours (Max, 2026-10-18): it is the palette
    /// in use, drawn to the screen's size, and changes when the palette or the
    /// shell's look does ([`crate::wall_follow`]). While it does, `wallpaper`
    /// is the picture that was made (so everything that reads it — the
    /// login, Dynamic — keeps working).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wallpaper_follows: bool,
    /// The power mode the owner picked on the charger and on the battery
    /// ([`crate::power_mode`]); absent: performance and balanced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_charger: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_battery: Option<String>,
    /// The desktop's colours: the palette and how the shell wears it
    /// ([`crate::palette`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors: Option<crate::palette::ColorChoice>,
    /// The Monitors page's choices ([`crate::monitors_page`]): saved, not
    /// applied yet.
    #[serde(default, skip_serializing_if = "crate::monitors_page::MonitorsChoice::is_default")]
    pub monitors: crate::monitors_page::MonitorsChoice,
    /// The Screenshots page's choices ([`crate::shots_page`]).
    #[serde(default, skip_serializing_if = "crate::shots_page::ShotChoice::is_default")]
    pub screenshots: crate::shots_page::ShotChoice,
    /// The screen filters (Controls → Filters, [`crate::filters`]).
    #[serde(default, skip_serializing_if = "crate::filters::FilterChoice::is_default")]
    pub filters: crate::filters::FilterChoice,
    /// The Games page's choices ([`crate::games_page`]): the boost.
    #[serde(default, skip_serializing_if = "crate::games_page::GameChoice::is_default")]
    pub games: crate::games_page::GameChoice,
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

/// Golem's own space between windows (hyprland.lua: 5 between, 10 at the
/// edges, 3 under the bar).
pub(crate) const GOLEM_GAP: u32 = 5;
/// The most the slider gives (Controls → Tiles: 0 to 20 px, one a stop).
pub(crate) const GAP_MAX: u32 = 20;

/// The gaps a space between windows gives, as the compositor's config:
/// between windows, then round the screen's edge (top, right, bottom,
/// left) — twice as much at the sides and the bottom, a little more than
/// half under the bar, which already stands apart. At Golem's own 5 that
/// is hyprland.lua's 5 / 3, 10, 10, 10.
pub(crate) fn gaps_of(gap: u32) -> (u32, [u32; 4]) {
    let gap = gap.min(GAP_MAX);
    let edge = gap * 2;
    (gap, [(gap * 3).div_ceil(5), edge, edge, edge])
}

fn gaps_line(gap: u32) -> String {
    let (inner, [top, right, bottom, left]) = gaps_of(gap);
    format!(
        "hl.config({{ [\"general.gaps_in\"] = {inner}, [\"general.gaps_out\"] = {{ top = {top}, right = {right}, bottom = {bottom}, left = {left} }} }})"
    )
}

/// A file in Golem's own config directory (`$XDG_CONFIG_HOME/golem/`).
pub(crate) fn golem_path(file_name: &str) -> PathBuf {
    std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"))
        .join("golem")
        .join(file_name)
}

impl GolemSettings {
    /// Read the file as it is now. Always fresh, never cached: other parts
    /// of Golem write their own keys to it.
    /// The file as it stands. Read and parsed only when it has changed: the
    /// shell asks for it all the time (`palette::choice`, the desktop's names
    /// every 2 s…), which at rest was a read and a parse of the whole file on
    /// the loop per question. One look at the file's identity (a save is a
    /// new file: `persist::write_json` renames over it, so the inode says it)
    /// tells whether what was read still stands, whoever wrote it.
    pub(crate) fn load() -> Self {
        use std::os::unix::fs::MetadataExt;
        type Stamp = (std::path::PathBuf, u64, i64, i64, u64);
        static KEPT: std::sync::Mutex<Option<(Stamp, GolemSettings)>> = std::sync::Mutex::new(None);
        let path = golem_path("settings.json");
        let Ok(m) = std::fs::metadata(&path) else {
            return Self::default();
        };
        let stamp = (path, m.ino(), m.mtime(), m.mtime_nsec(), m.len());
        let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((was, settings)) = kept.as_ref() {
            if *was == stamp {
                return settings.clone();
            }
        }
        let read: Self = crate::persist::read_json(&stamp.0).unwrap_or_default();
        *kept = Some((stamp, read.clone()));
        read
    }

    /// CHANGE the file: read it, let `f` alter and save it, with nobody
    /// else doing the same in between. The UI thread, the settings' worker
    /// and (through the worker) the wallpaper's thread all write this one
    /// file, each from its own reading of it: two of them at the same
    /// moment and the later write dropped the earlier one's change. Every
    /// read-alter-save goes through here; a plain `load` is for reading.
    pub(crate) fn change<R>(f: impl FnOnce(&mut Self) -> R) -> R {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut Self::load())
    }

    /// Write the file, and the compositor's copy beside it.
    fn save(&self) {
        crate::persist::write_json("golem settings", &golem_path("settings.json"), self);
        crate::persist::write_text("golem settings", &golem_path("settings.lua"), &self.lua());
    }

    /// The compositor's copy: the settings as the Lua that Golem's
    /// `hyprland.lua` runs last. An entry that does not read as a mode, a
    /// scale and a place is left out rather than passed on.
    pub(crate) fn lua(&self) -> String {
        let mut out = String::from(
            "-- Golem live settings, generated from settings.json by the control panel.\n\
             -- Do not edit: it is rewritten on every change. Golem's hyprland.lua runs\n\
             -- it last, so what is here wins over the system's defaults.\n",
        );
        if self.light_effects {
            out.push_str(LIGHT_EFFECTS_LUA);
            out.push('\n');
        }
        out.push_str(&self.colours_lua());
        out.push('\n');
        for line in self.input_lua().into_iter().chain(self.gaps_lua()).chain(self.start_lua()) {
            out.push_str(&line);
            out.push('\n');
        }
        // MIRROR (the Monitors page): every other screen shows the main one.
        let mirror_of = self.monitors.mirror_of();
        for (selector, choice) in &self.displays {
            let mirror = mirror_of.filter(|of| of != selector);
            // (The file's own choices, not the ones on disk: it is being
            // written from them.)
            let vrr = crate::refresh::vrr_of(&self.monitors.refresh, selector);
            let hdr = self.monitors.hdr.get(selector).copied();
            match monitor_rule_vrr(selector, choice, vrr, hdr).and_then(|rule| with_mirror(rule, mirror)) {
                Some(rule) => {
                    out.push_str(&rule);
                    out.push('\n');
                }
                None => warn!("golem settings: leaving out the display {selector:?} ({choice:?})"),
            }
        }
        out
    }
}

impl GolemSettings {
    /// Write the file after a change made from outside this module.
    pub(crate) fn store(&self) {
        self.save();
    }

    /// The input choices as the compositor's config calls: what is run now
    /// and what the saved file holds. A choice that does not read as one is
    /// left out.
    fn input_lua(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(k) = &self.keyboard {
            if crate::controls::valid_xkb(&k.layout) && crate::controls::valid_xkb(&k.variant) && !k.layout.is_empty() {
                lines.push(format!(
                    "hl.config({{ [\"input.kb_layout\"] = {}, [\"input.kb_variant\"] = {} }})",
                    lua_quote(&k.layout),
                    lua_quote(&k.variant)
                ));
                // Always, even empty (2026-11-09): back to one layout, the
                // old switch stayed live until the next login.
                if crate::controls::valid_xkb_options(&k.options) {
                    lines.push(format!("hl.config({{ [\"input.kb_options\"] = {} }})", lua_quote(&k.options)));
                }
            } else {
                warn!("golem settings: leaving out the keyboard {k:?}");
            }
        }
        if let Some(on) = self.natural_scroll {
            lines.push(format!("hl.config({{ [\"input.touchpad.natural_scroll\"] = {on} }})"));
        }
        if let Some(speed) = self.pointer_speed.filter(|s| (-1.0..=1.0).contains(s)) {
            lines.push(format!("hl.config({{ [\"input.sensitivity\"] = {speed} }})"));
        }
        // The mouse and touchpad whole, the keys, the aids (2026-11-06).
        if let Some(on) = self.tap_to_click {
            lines.push(format!("hl.config({{ [\"input.touchpad.tap_to_click\"] = {on} }})"));
        }
        if let Some(way) = &self.right_click {
            let n = u8::from(way != "corner");
            lines.push(format!("hl.config({{ [\"input.touchpad.clickfinger_behavior\"] = {n} }})"));
        }
        if let Some(on) = self.left_handed {
            lines.push(format!("hl.config({{ [\"input.left_handed\"] = {on} }})"));
        }
        if let Some(on) = self.typing_stills_touchpad {
            lines.push(format!("hl.config({{ [\"input.touchpad.disable_while_typing\"] = {on} }})"));
        }
        // The mice by name, everything of theirs in one call (2026-12-03:
        // the wheel's direction and speed and the acceleration joined the
        // speed; the compositor takes them all per device).
        let speed = self.mouse_speed.filter(|s| (-1.0..=1.0).contains(s));
        let mut theirs = Vec::new();
        if let Some(speed) = speed {
            theirs.push(format!("sensitivity = {speed}"));
        }
        if let Some(on) = self.mouse.natural {
            theirs.push(format!("natural_scroll = {on}"));
        }
        if let Some(f) = self.mouse.scroll.filter(|f| (0.1..=10.0).contains(f)) {
            theirs.push(format!("scroll_factor = {f}"));
        }
        if let Some(a) = self.mouse.accel.as_deref().filter(|a| matches!(*a, "flat" | "adaptive")) {
            theirs.push(format!("accel_profile = \"{a}\""));
        }
        if !theirs.is_empty() {
            for name in self.mouse_names.iter().filter(|n| !n.is_empty() && n.len() <= 120) {
                lines.push(format!("hl.device({{ name = {}, {} }})", lua_quote(name), theirs.join(", ")));
            }
        }
        // The delay rides with the rate in ONE call (2026-11-09): the
        // compositor (0.55.4) refreshes the keyboards for the rate, not for
        // the delay, so a delay sent alone did nothing until the next login.
        let rate = self.repeat_rate.filter(|r| (1..=200).contains(r));
        match self.repeat_delay.filter(|d| (50..=5000).contains(d)) {
            Some(delay) => lines.push(format!(
                "hl.config({{ [\"input.repeat_delay\"] = {delay}, [\"input.repeat_rate\"] = {} }})",
                rate.unwrap_or(25)
            )),
            None => {
                if let Some(rate) = rate {
                    lines.push(format!("hl.config({{ [\"input.repeat_rate\"] = {rate} }})"));
                }
            }
        }
        if let Some(zoom) = self.magnifier.filter(|z| (1.0..=8.0).contains(z)) {
            lines.push(format!("hl.config({{ [\"cursor.zoom_factor\"] = {zoom} }})"));
        }
        if self.reduce_motion == Some(true) {
            // (The master flag alone leaves every leaf the config turned on
            // animating — measured for the stage, `hypr::silence_animations`.)
            lines.push("hl.config({ [\"animations.enabled\"] = false })".to_owned());
            for leaf in hypr::STAGE_LEAVES {
                lines.push(format!("hl.animation({{ leaf = \"{leaf}\", enabled = false }})"));
            }
        }
        lines
    }

    /// THE SPACE BETWEEN WINDOWS (F4.16, 2026-11-18; a slider since Max's
    /// "quiero espacio entre ventanas con un slider"): the chosen one as the
    /// compositor's gaps, and the square windows' rule (Controls → Rounded
    /// corners). Nothing for Golem's own: the system's values stand.
    fn gaps_lua(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(gap) = self.window_gap.filter(|g| *g != GOLEM_GAP) {
            lines.push(gaps_line(gap));
        }
        if self.corners.square(crate::corners::Part::Windows) {
            lines.push(crate::corners::windows_lua(true));
        }
        lines
    }

    /// The space between windows now, in px.
    pub(crate) fn gap(&self) -> u32 {
        self.window_gap.unwrap_or(GOLEM_GAP).min(GAP_MAX)
    }

    /// Choose the space between windows, in px: saved, and on the
    /// compositor at once. Golem's own is not written.
    pub(crate) fn set_gap(&mut self, gap: u32) {
        let gap = gap.min(GAP_MAX);
        self.window_gap = (gap != GOLEM_GAP).then_some(gap);
        self.save();
        let line = gaps_line(gap);
        if !hypr::eval_ok(&line) {
            warn!("golem settings: the compositor refused {line}");
        }
    }

    /// What `settings.lua` holds beyond the config calls: things done AS
    /// THE COMPOSITOR STARTS (its own `hyprland.start` handlers run first,
    /// so these win): the pointer's size. Not evaluated live (a start
    /// handler fires once). (The lock screen asked for at start is not here
    /// since 2026-11-25: Golem's `lock --login` reads `lock_at_start` itself.
    /// This line started a second, bare hyprlock beside it, and "off" never
    /// turned the first one off.)
    fn start_lua(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(size) = self.cursor_size.filter(|s| (16..=96).contains(s)) {
            let theme = cursor_theme();
            lines.push(format!(
                "hl.on(\"hyprland.start\", function() hl.exec_cmd({}) end)",
                lua_quote(&format!("hyprctl setcursor {theme} {size}"))
            ));
        }
        lines
    }

    /// Save the file and put the input choices on the compositor now (the
    /// pages' own module's way in).
    pub(crate) fn store_input(&self) {
        self.store_and_apply_input();
    }

    /// Several layouts at once (`us,es` / `,cat`), and the keys that switch
    /// them as xkb options.
    pub(crate) fn set_keyboards(&mut self, layouts: &[(String, String)], options: &str) {
        let layout = layouts.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join(",");
        let variant = layouts.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>().join(",");
        // (Every variant empty: the plain form, as a layout picked alone has.)
        let variant = if variant.chars().all(|c| c == ',') { String::new() } else { variant };
        self.keyboard = Some(KeyboardChoice { layout, variant, options: options.to_owned() });
        self.store_and_apply_input();
    }

    /// Save the file and put the input choices on the compositor now.
    fn store_and_apply_input(&self) {
        self.save();
        for line in self.input_lua() {
            if !hypr::eval_ok(&line) {
                warn!("golem settings: the compositor refused {line}");
            }
        }
        // (The lock screen names the layout after its field's word while
        // there are two or more.)
        crate::palette::lock_screen_refresh();
    }

    /// Put the saved input choices on the compositor and bring the
    /// compositor's copy of the file in step with them — at start, for a
    /// `settings.json` written by something else (the installer's seed).
    pub(crate) fn reassert_input(&self) {
        if self.input_lua().is_empty() && self.start_lua().is_empty() {
            return;
        }
        let lua = self.lua();
        let path = golem_path("settings.lua");
        if std::fs::read_to_string(&path).ok().as_deref() != Some(lua.as_str()) {
            crate::persist::write_text("golem settings", &path, &lua);
        }
        for line in self.input_lua() {
            if !hypr::eval_ok(&line) {
                warn!("golem settings: the compositor refused {line}");
            }
        }
    }

    pub(crate) fn set_keyboard(&mut self, layout: &str, variant: &str) {
        // (A layout picked in the panel is one layout: any second group the
        // installer set up goes with the old one.)
        self.keyboard =
            Some(KeyboardChoice { layout: layout.to_owned(), variant: variant.to_owned(), options: String::new() });
        self.store_and_apply_input();
    }

    pub(crate) fn set_natural_scroll(&mut self, on: bool) {
        self.natural_scroll = Some(on);
        self.store_and_apply_input();
    }

    pub(crate) fn set_pointer_speed(&mut self, speed: f64) {
        self.pointer_speed = Some(speed);
        self.store_and_apply_input();
    }
}

/// Blur off, in the compositor's own config call.
const LIGHT_EFFECTS_LUA: &str = "hl.config({ [\"decoration.blur.enabled\"] = false })";

impl GolemSettings {
    /// The palette's colours the compositor should start with — the screen's
    /// ground always, the window borders when the shell wears the palette —
    /// so a compositor that comes up without the dock (its start, a crash
    /// recovery) wears them before the dock's live push, instead of
    /// hyprland.lua's peach (`App::push_window_border` sends the same).
    fn colours_lua(&self) -> String {
        let colors = self.colors.clone().unwrap_or_default();
        // (The windows' Transparency rides the same line.)
        format!("{} {}", self.colours_lua_of(&colors), crate::palette::clear_rules_lua(&colors))
    }

    fn colours_lua_of(&self, colors: &crate::palette::ColorChoice) -> String {
        // (The Shell's own look: the old general `dark` is no one's now.)
        let theme = crate::palette::resolve(colors, colors.levels_now(crate::palette::Surface::Shell).dark);
        let ground = crate::palette::hex(theme.bg());
        let dim = crate::palette::dim_inactive_for(theme.apps_dark);
        // THE STANDARD (D10): the windows out of focus wear the ink at
        // `line` (the palette's base02 before), in every mode.
        let inactive = crate::palette::inactive_border_rgba(theme.apps_dark);
        if theme.dynamic {
            return format!(
                "hl.config({{ general = {{ col = {{ inactive_border = '{inactive}' }} }}, misc = {{ background_color = 0xff{ground} }}, decoration = {{ dim_strength = {dim} }} }})"
            );
        }
        let accent = crate::palette::hex(theme.accent());
        format!(
            "hl.config({{ general = {{ col = {{ active_border = {{ colors = {{ 'rgba({accent}ff)' }}, angle = 90 }}, inactive_border = '{inactive}' }} }}, misc = {{ background_color = 0xff{ground} }}, decoration = {{ dim_strength = {dim} }} }})"
        )
    }
}

impl GolemSettings {
    /// Turn the light effects on or off: at once in the compositor, and in
    /// the file so they are there after a restart.
    pub(crate) fn set_light_effects(&mut self, light: bool) {
        self.light_effects = light;
        self.save();
        crate::hypr::eval(&format!(
            "hl.config({{ [\"decoration.blur.enabled\"] = {} }})",
            !light
        ));
    }
}

/// A string as a Lua literal.
/// The cursor theme the session runs with (the compositor's environment,
/// which this process inherited), else Golem's own.
fn cursor_theme() -> String {
    std::env::var("XCURSOR_THEME").ok().filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or_else(|| "phinger-cursors-light".to_owned())
}

pub(crate) fn lua_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `auto`, `auto-left`…, or `XxY`.
fn valid_position(text: &str) -> bool {
    let auto = text.starts_with("auto") && text.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    let at = text
        .split_once('x')
        .is_some_and(|(x, y)| x.parse::<i32>().is_ok() && y.parse::<i32>().is_ok());
    auto || at
}

/// The monitor rule for a choice — the one line both the live change and
/// the saved file use. Complete on purpose: a rule under a new selector
/// starts from the compositor's blank rule (1280×720 at 0,0), not from the
/// one it overrides.
fn monitor_rule(selector: &str, choice: &DisplayChoice) -> Option<String> {
    monitor_rule_vrr(selector, choice, live_vrr(selector), live_hdr(selector))
}

/// The screen's HDR as the Monitors page has it (`None`: the system's
/// default), for a rule put on the screen now. As [`live_vrr`], a rule under
/// a connector is the screen's all the same.
fn live_hdr(selector: &str) -> Option<bool> {
    if cfg!(test) {
        return None;
    }
    let hdr = GolemSettings::load().monitors.hdr;
    if hdr.is_empty() {
        return None;
    }
    hdr.get(selector).copied().or_else(|| {
        let m = monitors().into_iter().find(|m| m.name == selector)?;
        hdr.get(&m.selector()).copied()
    })
}

/// The screen's adaptive sync as its Refresh rate row has it (`refresh.rs`),
/// for a rule put on the screen now. A rule under a connector (the lid's)
/// is the screen's all the same.
fn live_vrr(selector: &str) -> Option<u8> {
    // (Tests build rules; they do not read the owner's settings.)
    if cfg!(test) {
        return None;
    }
    let refresh = GolemSettings::load().monitors.refresh;
    if refresh.is_empty() {
        return None;
    }
    crate::refresh::vrr_of(&refresh, selector).or_else(|| {
        let m = monitors().into_iter().find(|m| m.name == selector)?;
        crate::refresh::vrr_of(&refresh, &m.selector())
    })
}

/// [`monitor_rule`] with the screen's adaptive sync said (`vrr`: 1 on the
/// desktop too — Dynamic —, 2 for a fullscreen window only) or left to the
/// system's default, and its HDR (`cm`: "hdr" or "srgb") said when the
/// Monitors page set it. (Said both ways: a rule given live keeps what it
/// does not say, so HDR turned back on must say so.)
fn monitor_rule_vrr(selector: &str, choice: &DisplayChoice, vrr: Option<u8>, hdr: Option<bool>) -> Option<String> {
    let mode = Mode::parse(&choice.mode)?;
    let scale = choice.scale;
    if selector.is_empty() || !(SCALE_RANGE.0..=SCALE_RANGE.1).contains(&scale) {
        return None;
    }
    let position = choice.position.as_deref().unwrap_or("auto");
    if !valid_position(position) {
        return None;
    }
    // (Turned: said; as made: left out, as it always was.)
    let transform = match choice.transform {
        // (4–7: flipped, then turned.)
        Some(t @ 0..=7) => format!(", transform = {t}"),
        Some(_) => return None,
        None => String::new(),
    };
    let vrr = match vrr {
        Some(v @ 0..=3) => format!(", vrr = {v}"),
        Some(_) => return None,
        None => String::new(),
    };
    let cm = match hdr {
        Some(true) => ", cm = \"hdr\"",
        Some(false) => ", cm = \"srgb\"",
        None => "",
    };
    Some(format!(
        "hl.monitor({{ output = {}, mode = \"{}\", position = \"{position}\", scale = {scale}{transform}{vrr}{cm} }})",
        lua_quote(selector),
        mode.rule(),
    ))
}

/// [`monitor_rule`] saying which screen it shows (`Some("")`: its own —
/// a rule given live keeps whatever it does not say, a mirror included).
fn monitor_rule_mirroring(selector: &str, choice: &DisplayChoice, mirror: Option<&str>) -> Option<String> {
    with_mirror(monitor_rule(selector, choice)?, mirror)
}

fn with_mirror(rule: String, mirror: Option<&str>) -> Option<String> {
    match mirror {
        None => Some(rule),
        Some(of) => Some(format!("{}, mirror = {} }})", rule.strip_suffix(" })")?, lua_quote(of))),
    }
}

/// MIRROR, ON THE SCREENS: each of `choices` shows screen `of` (`""`: its
/// own picture again), in one evaluation. Whether the compositor took it.
pub(crate) fn apply_mirroring(choices: &[(String, DisplayChoice)], of: &str) -> bool {
    let mut lua = String::new();
    for (selector, choice) in choices {
        match monitor_rule_mirroring(selector, choice, Some(of)) {
            Some(rule) => {
                lua.push_str(&rule);
                lua.push(' ');
            }
            None => {
                warn!("display: not a rule: {selector:?} {choice:?}");
                return false;
            }
        }
    }
    let ok = !lua.is_empty() && hypr::eval_ok(&lua);
    if !ok {
        warn!("display: the compositor refused {lua}");
    }
    if ok {
        crate::filters::assert_soon();
    }
    ok
}

/// Turn screen `m` off or on (the lid, `monitors_page`). On, it takes its
/// own rule again (`saved`) — a rule without `disabled = false` leaves it
/// off (probed in the rig, 2026-10-22).
pub(crate) fn set_screen_on(m: &Monitor, on: bool, saved: Option<&DisplayChoice>) -> bool {
    // (Its adaptive sync and HDR by the screen's own name: a screen that is
    // off is not among the compositor's screens, so looking them up by its
    // connector found nothing and the rule went out without them — the
    // laptop's Dynamic refresh was lost every time the lid opened, 2026-12-03.)
    let settings = if on && saved.is_some() { Some(GolemSettings::load()) } else { None };
    let vrr = settings.as_ref().and_then(|s| crate::refresh::vrr_of(&s.monitors.refresh, &m.selector()));
    let hdr = settings.as_ref().and_then(|s| s.monitors.hdr.get(&m.selector()).copied());
    let lua = screen_on_lua(&m.name, on, saved, vrr, hdr);
    let ok = hypr::eval_ok(&lua);
    if !ok {
        warn!("display: the compositor refused {lua}");
    }
    ok
}

/// What turns a screen on or off: its `disabled`, and on the way back its
/// saved rule with the adaptive sync and HDR its owner chose.
fn screen_on_lua(name: &str, on: bool, saved: Option<&DisplayChoice>, vrr: Option<u8>, hdr: Option<bool>) -> String {
    let mut lua = format!("hl.monitor({{ output = {}, disabled = {} }}) ", lua_quote(name), !on);
    if on {
        if let Some(rule) = saved.and_then(|c| monitor_rule_vrr(name, c, vrr, hdr)) {
            lua.push_str(&rule);
        }
    }
    lua
}

/// Put a choice on the screen now (for the Monitors page's own ways).
pub(crate) fn apply_choice(selector: &str, choice: &DisplayChoice) -> bool {
    apply(selector, choice)
}

/// Put a choice on the screen now.
fn apply(selector: &str, choice: &DisplayChoice) -> bool {
    match monitor_rule(selector, choice) {
        Some(rule) => {
            let ok = hypr::eval_ok(&rule);
            if !ok {
                warn!("display: the compositor refused {rule}");
            } else {
                // (Its HDR, white or size may have changed: `filters.rs`.)
                crate::filters::assert_soon();
            }
            ok
        }
        None => {
            warn!("display: not a rule: {selector:?} {choice:?}");
            false
        }
    }
}

/// Put several screens' choices on the screens at once (one evaluation:
/// an arrangement moves them together). Whether the compositor took them.
pub(crate) fn apply_all(choices: &[(String, DisplayChoice)]) -> bool {
    let mut lua = String::new();
    for (selector, choice) in choices {
        match monitor_rule(selector, choice) {
            Some(rule) => {
                lua.push_str(&rule);
                lua.push(' ');
            }
            None => {
                warn!("display: not a rule: {selector:?} {choice:?}");
                return false;
            }
        }
    }
    let ok = !lua.is_empty() && hypr::eval_ok(&lua);
    if !ok {
        warn!("display: the compositor refused {lua}");
    }
    // (A screen's HDR, white or size may have changed: the filters are written
    // for each screen's facts — `filters.rs`.)
    if ok {
        crate::filters::assert_soon();
    }
    ok
}

/// A resolution being tried: on the screen, not saved.
pub(crate) struct Pending {
    selector: String,
    /// What was on the screen before, to go back to.
    previous: DisplayChoice,
    wanted: DisplayChoice,
    deadline: Instant,
}

/// What an open display setting shows (see `panel.rs`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DisplayView {
    pub screen: String,
    pub mode: Mode,
    pub scale: f64,
    /// The scales on offer, ascending.
    pub stops: Vec<f64>,
    /// The resolutions on offer, largest first.
    pub sizes: Vec<(u32, u32)>,
    /// The refresh rates of the current resolution, ascending.
    pub rates: Vec<f64>,
    /// THE SCREENS (Max, 2026-10-21: "add monitors to the scale and
    /// resolution pages"): every screen, by selector and name, in the
    /// compositor's order — the page sets `target`'s. Empty with one.
    pub screens: Vec<(String, String)>,
    pub target: String,
}

impl DisplayView {
    fn of(m: &Monitor) -> Self {
        let mut sizes: Vec<(u32, u32)> = m.modes.iter().map(|x| (x.w, x.h)).collect();
        sizes.sort_unstable_by(|a, b| (u64::from(b.0) * u64::from(b.1), b.0).cmp(&(u64::from(a.0) * u64::from(a.1), a.0)));
        sizes.dedup();
        let mut rates: Vec<f64> = m.modes.iter().filter(|x| x.same_size(&m.mode)).map(|x| x.hz).collect();
        rates.sort_by(f64::total_cmp);
        rates.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        Self {
            screen: m.title(),
            mode: m.mode,
            scale: m.scale,
            stops: scale_stops(m.mode.w, m.mode.h, m.scale),
            sizes,
            rates,
            screens: Vec::new(),
            target: m.selector(),
        }
    }

    /// The size the screen looks like at its scale.
    pub(crate) fn looks_like(&self) -> (u32, u32) {
        let logical = |px: u32| (f64::from(px) / self.scale).round() as u32;
        (logical(self.mode.w), logical(self.mode.h))
    }
}

impl App {
    /// The screen a display setting is about: the one in use.
    fn display_target(&self) -> Option<Monitor> {
        self.display_target_of(None)
    }

    /// The screen known as `sel` (`Monitor::selector`), else the one picked
    /// — on the Monitors page, or the Scale and Resolution pages' screens —
    /// else the one in use.
    fn display_target_of(&self, sel: Option<&str>) -> Option<Monitor> {
        // (A screen named — the Monitors page's — may be a mirror: its
        // resolution is still its own.)
        let mut all = if sel.is_some() { monitors_shown() } else { monitors() };
        let picked = GolemSettings::load().monitors.picked;
        let want = sel.map(str::to_owned).or(picked);
        if let Some(i) = want.and_then(|sel| all.iter().position(|m| m.selector() == sel)) {
            return Some(all.swap_remove(i));
        }
        match all.iter().position(|m| m.focused) {
            Some(i) => Some(all.swap_remove(i)),
            None => all.into_iter().next(),
        }
    }

    /// What the open display setting shows, read from the screen now.
    pub(crate) fn display_view(&self) -> Option<DisplayView> {
        let mut view = self.display_target().as_ref().map(DisplayView::of)?;
        let all = monitors();
        if all.len() > 1 {
            view.screens = all.iter().map(|m| (m.selector(), m.title())).collect();
        }
        Some(view)
    }

    /// The screen at `index` of a Scale or Resolution page's screens picked:
    /// the pages (and the Monitors page) set it from now on.
    pub(crate) fn display_pick_screen(&mut self, index: usize) {
        let Some(m) = monitors().into_iter().nth(index) else {
            return;
        };
        info!("display: setting {} now", m.name);
        self.display_trial_leaves(&m.selector());
        GolemSettings::change(|store| {
            store.monitors.picked = Some(m.selector());
            store.save();
        });
        self.settings_panel_mut().display_refresh_at(Instant::now());
        self.quick.display_refresh_at(Instant::now());
        self.monitors_read_soon(Duration::from_millis(1));
        self.schedule_frame();
    }

    /// Seconds a tried resolution still has, if one is being tried.
    pub(crate) fn display_keep_left(&self) -> Option<f32> {
        self.monitors_turn_left().or_else(|| {
            self.display_pending
                .as_ref()
                .map(|p| p.deadline.saturating_duration_since(Instant::now()).as_secs_f32())
        })
    }

    /// The compositor needs a moment to put a rule on the screen: have the
    /// panel read the screen back once it has.
    fn display_changed(&mut self) {
        self.display_read_back();
        // A screen of another size: the screens put back side to side as
        // the Monitors page has them, once the compositor has it.
        let armed = self.loop_handle.insert_source(Timer::from_duration(SETTLE), |_, _, app: &mut App| {
            app.monitors_keep_arranged();
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            warn!("display: cannot put the screens back side to side ({e})");
        }
    }

    /// The pages read the screen back once the compositor has a change on.
    fn display_read_back(&mut self) {
        self.settings_panel_mut().display_refresh_at(Instant::now() + SETTLE);
        self.quick.display_refresh_at(Instant::now() + SETTLE);
        // (The Monitors page reads the screens again too.)
        self.monitors_read_soon(SETTLE);
        self.schedule_frame();
    }

    /// Another screen picked while a resolution is tried on one: the try
    /// goes back (its "Keep this resolution?" stood under the screen picked
    /// since, asking about one not shown).
    pub(crate) fn display_trial_leaves(&mut self, picked: &str) {
        if self.display_pending.as_ref().is_some_and(|p| p.selector != picked) {
            self.revert_display();
        }
    }

    /// The screen a resolution is being tried on (its selector).
    pub(crate) fn display_trial_screen(&self) -> Option<String> {
        self.display_pending.as_ref().map(|p| p.selector.clone())
    }

    /// The screen being tried was put somewhere else (the screens arranged
    /// meanwhile): kept, it is kept there.
    pub(crate) fn display_trial_placed(&mut self, position: Option<String>, transform: Option<u8>) {
        if let Some(p) = self.display_pending.as_mut() {
            p.wanted.position = position;
            p.wanted.transform = transform;
        }
    }

    /// Set the screen's scale (to the nearest one that divides it cleanly),
    /// live, and save it. The change is made under a dissolve (see
    /// [`crate::transition`]): every client redraws at the new scale on its
    /// own frame, and shown bare that reads as the screen jumping.
    pub(crate) fn set_display_scale(&mut self, want: f64) {
        self.set_display_scale_on(None, want);
    }

    /// [`Self::set_display_scale`] on the screen known as `sel` (the
    /// Monitors page's picked one; `None`: the one in use).
    pub(crate) fn set_display_scale_on(&mut self, sel: Option<&str>, want: f64) {
        let Some(m) = self.display_target_of(sel) else {
            warn!("display: no screen to scale");
            return;
        };
        // (A mirror shows another screen's picture fitted to it: a scale
        // of its own changes nothing on it.)
        if m.mirror {
            info!("display: {} mirrors another screen, no scale of its own", m.name);
            return;
        }
        let Some(scale) = nearest_clean(m.mode.w, m.mode.h, want) else {
            warn!("display: {}x{} has no clean scale near {want}", m.mode.w, m.mode.h);
            return;
        };
        // Only a scale the panel offers: `display scale 7` became 300 % on
        // the MacBook — a 480×300 desktop, saved, so it came back on every
        // login (night dogfood, 2026-10-03).
        if !scale_stops(m.mode.w, m.mode.h, m.scale).iter().any(|s| (s - scale).abs() < 1e-4) {
            warn!("display: {}x{} does not offer {scale} (asked {want})", m.mode.w, m.mode.h);
            return;
        }
        if (scale - m.scale).abs() < 1e-4 {
            return;
        }
        let selector = m.selector();
        let saved = GolemSettings::load().displays.get(&selector).cloned();
        let (position, transform) = saved.map_or((None, None), |c| (c.position, c.transform));
        let choice = DisplayChoice { mode: m.mode.rule(), scale, position, transform };
        // The pill asked for is the lit one from the first frame drawn at
        // the new scale, not once the screen has been read back.
        self.settings_panel_mut().display_expect_scale(scale);
        self.quick.display_expect_scale(scale);
        let (name, old) = (m.name.clone(), m.scale);
        // (Turned a quarter, it is as wide as its mode is tall.)
        let px = if m.transform % 2 == 1 { (m.mode.h, m.mode.w) } else { (m.mode.w, m.mode.h) };
        let origin = m.pos;
        let output = name.clone();
        self.dissolve(
            &output,
            scale,
            Box::new(move |app: &mut App| {
                // Where the pointer is on the glass, read at the last moment.
                let pointer = hypr::cursor_pos().and_then(|c| pointer_after(c, origin, px, old, choice.scale));
                let scale120 = (choice.scale * SCALE_UNIT).round() as u32;
                if app.apply_display_scale(&name, &selector, choice, old) {
                    app.display_pointer = pointer.map(|to| PointerFix { to, scale120 });
                    // The cue is our own surface being told the new scale;
                    // should that never come, put the pointer back anyway.
                    let armed = app.loop_handle.insert_source(Timer::from_duration(POINTER_DEADLINE), |_, _, app: &mut App| {
                        app.display_pointer_back(None);
                        TimeoutAction::Drop
                    });
                    if armed.is_err() {
                        app.display_pointer_back(None);
                    }
                }
            }),
        );
    }

    /// The compositor has made a change of scale (`scale120`: our surface
    /// was just told so; `None`: time is up): the pointer goes back to
    /// where it was on the glass.
    pub(crate) fn display_pointer_back(&mut self, scale120: Option<u32>) {
        if scale120.is_some_and(|s| self.display_pointer.as_ref().is_some_and(|f| f.scale120 != s)) {
            return;
        }
        if let Some(fix) = self.display_pointer.take() {
            hypr::move_cursor(fix.to.0, fix.to.1);
        }
    }

    /// Put a scale on the screen and save it. Returns whether the
    /// compositor took it.
    fn apply_display_scale(&mut self, name: &str, selector: &str, choice: DisplayChoice, old: f64) -> bool {
        let applied = apply(selector, &choice);
        if applied {
            info!("display: {name} scale {old} -> {}", choice.scale);
            match &mut self.display_pending {
                // On a resolution still being tried: part of the trial.
                Some(p) if p.selector == selector => p.wanted = choice,
                _ => {
                    GolemSettings::change(|store| {
                        store.displays.insert(selector.to_owned(), choice);
                        store.save();
                    });
                }
            }
        }
        // Read the screen back either way: it confirms the change, or puts
        // the lit pill back when the compositor refused it.
        self.display_changed();
        applied
    }

    /// Try a resolution, live. It goes back by itself unless kept
    /// ([`Self::keep_display`]). `hz`: the refresh rate wanted, else the one
    /// nearest the current.
    pub(crate) fn set_display_mode(&mut self, w: u32, h: u32, hz: Option<f64>) {
        self.set_display_mode_on(None, w, h, hz);
    }

    /// [`Self::set_display_mode`] on the screen known as `sel` (the
    /// Monitors page's picked one; `None`: the one in use).
    pub(crate) fn set_display_mode_on(&mut self, sel: Option<&str>, w: u32, h: u32, hz: Option<f64>) {
        let Some(m) = self.display_target_of(sel) else {
            warn!("display: no screen to set");
            return;
        };
        let want_hz = hz.unwrap_or(m.mode.hz);
        let Some(mode) = m
            .modes
            .iter()
            .filter(|x| x.w == w && x.h == h)
            .min_by(|a, b| (a.hz - want_hz).abs().total_cmp(&(b.hz - want_hz).abs()))
            .copied()
        else {
            warn!("display: {} has no {w}x{h} mode", m.name);
            return;
        };
        if mode.same(&m.mode) {
            return;
        }
        let selector = m.selector();
        let saved = GolemSettings::load().displays.remove(&selector);
        let (position, transform) = saved.map_or((None, None), |c| (c.position, c.transform));
        let wanted = DisplayChoice {
            mode: mode.rule(),
            // The same scale where the new size divides by it, else the
            // nearest that does.
            scale: nearest_clean(mode.w, mode.h, m.scale).unwrap_or(1.0),
            position: position.clone(),
            transform,
        };
        // A try still running on ANOTHER screen goes back first: its timer
        // would have nothing left to take back (and that screen could be
        // dark). So does a turn being tried.
        if self.display_pending.as_ref().is_some_and(|p| p.selector != selector) {
            self.revert_display();
        }
        self.monitors_turn_back();
        // A second try on top of a first goes back to before the first.
        let previous = match self.display_pending.take() {
            Some(p) if p.selector == selector => p.previous,
            _ => DisplayChoice { mode: m.mode.rule(), scale: m.scale, position, transform },
        };
        if !apply(&selector, &wanted) {
            return;
        }
        info!("display: {} trying {} (was {}), {KEEP_SECS} s to keep it", m.name, wanted.mode, previous.mode);
        let deadline = Instant::now() + Duration::from_secs(KEEP_SECS);
        self.display_pending = Some(Pending { selector, previous, wanted, deadline });
        let timer = Timer::from_duration(Duration::from_secs(KEEP_SECS));
        let armed = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if app.display_pending.as_ref().is_some_and(|p| p.deadline == deadline) {
                info!("display: not kept in time");
                app.revert_display();
            }
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            // No way to go back by itself: do not leave it up.
            warn!("display: cannot arm the keep timer ({e}), going back now");
            self.revert_display();
            return;
        }
        // The seconds left are counted down where it is asked (the
        // Resolution page, the Monitors page): a frame each second.
        let tick = self.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(1)), move |_, _, app: &mut App| {
            if app.display_pending.as_ref().is_none_or(|p| p.deadline != deadline) {
                return TimeoutAction::Drop;
            }
            app.dirty = true;
            app.schedule_frame();
            TimeoutAction::ToDuration(Duration::from_secs(1))
        });
        if let Err(e) = tick {
            warn!("display: cannot count the seconds down ({e})");
        }
        self.display_changed();
    }

    /// Keep the resolution being tried: save it. (Or the turn being tried.)
    pub(crate) fn keep_display(&mut self) {
        if self.monitors_turn_keep() {
            return;
        }
        let Some(p) = self.display_pending.take() else {
            return;
        };
        info!("display: keeping {}", p.wanted.mode);
        // (Kept on the charger, its rate is the one to come back to after
        // the battery's — `refresh.rs`.)
        let plugged = (crate::refresh::source() != Some(false)).then(|| Mode::parse(&p.wanted.mode).map(|m| m.hz)).flatten().filter(|hz| *hz > 0.0);
        GolemSettings::change(|store| {
            if let Some(hz) = plugged {
                if let Some(r) = store.monitors.refresh.get_mut(&p.selector) {
                    r.plugged = Some(hz);
                }
            }
            store.displays.insert(p.selector, p.wanted);
            store.save();
        });
        self.display_changed();
    }

    /// Give up the resolution being tried: back to what was there. (Or the
    /// turn being tried.)
    pub(crate) fn revert_display(&mut self) {
        if self.monitors_turn_back() {
            return;
        }
        let Some(p) = self.display_pending.take() else {
            return;
        };
        info!("display: back to {}", p.previous.mode);
        apply(&p.selector, &p.previous);
        self.display_changed();
    }

    /// Forget the owner's choice for the screen in use: back to Golem's own.
    /// The compositor has no way to drop one rule, so its config is re-read.
    pub(crate) fn reset_display(&mut self) {
        let Some(m) = self.display_target() else {
            return;
        };
        self.display_pending = None;
        GolemSettings::change(|store| {
            // (Its HDR too: the row read Off while the screen went back to
            // the system's HDR.)
            let had_rule = store.displays.remove(&m.selector()).is_some();
            let had_hdr = store.monitors.hdr.remove(&m.selector()).is_some();
            if had_rule || had_hdr {
                store.save();
            }
        });
        info!("display: {} back to Golem's defaults", m.name);
        hypr::reload_config();
        // (Read back only: putting the screens side to side would save
        // Golem's defaults as the owner's choice again.)
        self.display_read_back();
    }

    /// A look at the power supply (often): only a change, or the first
    /// look, puts the screens at the rate for it (`refresh.rs`).
    pub(crate) fn refresh_follow(&mut self, on_charger: bool) {
        // (A rig's source is the one it was told: `debug-desktop "power …"`.)
        let on_charger = self.refresh_forced.unwrap_or(on_charger);
        let first = crate::refresh::source().is_none();
        if crate::refresh::note_source(on_charger) {
            self.refresh_assert(!first && !on_charger);
            self.monitors_read_soon(SETTLE);
        }
    }

    /// Put every screen at the rate for the power source now. `unplugged`:
    /// the cable was just pulled, so what is on the screens is the charger's
    /// rate — kept, to come back to.
    pub(crate) fn refresh_assert(&mut self, unplugged: bool) {
        let Some(on_charger) = crate::refresh::source() else {
            return;
        };
        let settings = GolemSettings::load();
        let set = connected_set();
        let mut asked = Vec::new();
        for m in monitors() {
            let sel = m.selector();
            // (One being tried is the owner's hand on it: left alone. A
            // mirror too: a rule put on it would end the mirror.)
            if m.mirror || self.display_pending.as_ref().is_some_and(|p| p.selector == sel) {
                continue;
            }
            let mut rates: Vec<f64> = m.modes.iter().filter(|x| x.same_size(&m.mode)).map(|x| x.hz).collect();
            rates.sort_by(f64::total_cmp);
            rates.dedup_by(|a, b| (*a - *b).abs() < 0.5);
            if rates.len() < 2 {
                continue;
            }
            let mut choice = settings.monitors.refresh.get(&sel).cloned().unwrap_or_default();
            let cap = settings.monitors.caps.get(&set).and_then(|c| c.get(&sel)).copied();
            if !on_charger && (unplugged || choice.plugged.is_none()) {
                // What to come back to: what is on now (the cable just
                // pulled), else what was saved, else the panel's top rate.
                let saved = settings.displays.get(&sel).and_then(|c| Mode::parse(&c.mode)).map(|x| x.hz).filter(|hz| *hz > 0.0);
                let plugged = if unplugged { Some(m.mode.hz) } else { saved.or(rates.last().copied()) };
                if plugged != choice.plugged {
                    choice.plugged = plugged;
                    let kept = choice.clone();
                    let key = sel.clone();
                    GolemSettings::change(|store| {
                        store.monitors.refresh.insert(key, kept);
                        store.save();
                    });
                }
            }
            // (Its owner chose its rate: a rule saved for it, or a pick of
            // the Refresh rate row. Nobody did: the top on the charger.)
            let chosen = settings.displays.contains_key(&sel) || choice.dynamic.is_some();
            let goal = crate::refresh::target(on_charger, &choice, chosen, &rates, m.mode.hz);
            // (What this set of screens leaves it, when one was found: the
            // rate it could not have beside these others is not tried again.)
            let goal = match cap {
                Some(cap) => {
                    let held = crate::refresh::capped(&rates, goal.unwrap_or(m.mode.hz), cap);
                    ((held - m.mode.hz).abs() >= 0.5).then_some(held)
                }
                None => goal,
            };
            let Some(hz) = goal else {
                continue;
            };
            let saved = settings.displays.get(&sel);
            let rule = DisplayChoice {
                mode: Mode { hz, ..m.mode }.rule(),
                scale: m.scale,
                position: saved.and_then(|c| c.position.clone()).or_else(|| Some(format!("{}x{}", m.pos.0.round() as i64, m.pos.1.round() as i64))),
                transform: saved.and_then(|c| c.transform),
            };
            let source = if on_charger { "the charger" } else { "the battery" };
            info!("refresh: {} {} -> {} on {source}", m.name, m.mode.rule(), rule.mode);
            // (Put on, never saved: the saved rule is the charger's.)
            apply(&sel, &rule);
            asked.push((sel.clone(), m.name.clone(), hz));
        }
        if !asked.is_empty() {
            self.refresh_verify(asked, set, 0);
        }
    }

    /// The rates just asked for (selector, connector, rate), looked at once
    /// the compositor has tried them: one REFUSED — the screen fell to
    /// another, a lower rate, as when two joined pipes for the TCL's 4K at
    /// 165 Hz leave none for a third screen (2026-12-05: it fell to 60) —
    /// gives way to the next rate down, until one takes; the highest that
    /// took is kept for this set of screens (`MonitorsChoice::caps`), so the
    /// next time they are together it is asked straight away.
    fn refresh_verify(&mut self, asked: Vec<(String, String, f64)>, set: String, round: u8) {
        const MAX_ROUNDS: u8 = 6;
        let armed = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(900)), move |_, _, app: &mut App| {
            let now = monitors();
            let mut again = Vec::new();
            for (sel, name, hz) in &asked {
                let Some(m) = now.iter().find(|m| &m.name == name) else {
                    continue;
                };
                if m.mode.hz >= hz - 0.5 {
                    continue;
                }
                let mut rates: Vec<f64> = m.modes.iter().filter(|x| x.same_size(&m.mode)).map(|x| x.hz).collect();
                rates.sort_by(f64::total_cmp);
                rates.dedup_by(|a, b| (*a - *b).abs() < 0.5);
                let next = crate::refresh::step_down(&rates, *hz).filter(|n| *n > m.mode.hz + 0.5);
                let keep = next.unwrap_or(m.mode.hz);
                warn!("refresh: {name} refused {} beside the other screens (it fell to {}); {}", crate::refresh::hz_text(*hz), crate::refresh::hz_text(m.mode.hz), match next {
                    Some(n) => format!("trying {}", crate::refresh::hz_text(n)),
                    None => "kept there".to_owned(),
                });
                GolemSettings::change(|store| {
                    store.monitors.caps.entry(set.clone()).or_default().insert(sel.clone(), keep);
                    store.save();
                });
                if let (Some(n), true) = (next, round < MAX_ROUNDS) {
                    let saved = GolemSettings::load().displays.get(sel).cloned();
                    let rule = DisplayChoice {
                        mode: Mode { hz: n, ..m.mode }.rule(),
                        scale: m.scale,
                        position: saved.as_ref().and_then(|c| c.position.clone()).or_else(|| Some(format!("{}x{}", m.pos.0.round() as i64, m.pos.1.round() as i64))),
                        transform: saved.as_ref().and_then(|c| c.transform),
                    };
                    apply(sel, &rule);
                    again.push((sel.clone(), name.clone(), n));
                }
            }
            if !again.is_empty() {
                app.refresh_verify(again, set.clone(), round + 1);
            } else {
                app.monitors_read_soon(Duration::from_millis(1));
            }
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            warn!("refresh: cannot look at the rates asked for ({e})");
        }
    }

    /// A pick of the Monitors page's Refresh rate row on screen `sel`: a
    /// rate (fixed), or `dynamic` (the top rate, adaptive sync on the
    /// desktop too).
    pub(crate) fn refresh_pick_rate(&mut self, sel: &str, value: &str) {
        let Some(m) = self.display_target_of(Some(sel)) else {
            return;
        };
        let sel = m.selector();
        let mut rates: Vec<f64> = m.modes.iter().filter(|x| x.same_size(&m.mode)).map(|x| x.hz).collect();
        rates.sort_by(f64::total_cmp);
        let dynamic = value == "dynamic";
        let want = if dynamic { rates.last().copied() } else { value.parse::<f64>().ok().and_then(|hz| crate::refresh::nearest(&rates, hz)) };
        let Some(want) = want else {
            warn!("refresh: {} has no rate {value:?}", m.name);
            return;
        };
        let on_battery = crate::refresh::source() == Some(false);
        // (One thing tried at a time.)
        if self.display_pending.is_some() {
            self.revert_display();
        }
        let now = DisplayChoice { mode: m.mode.rule(), scale: m.scale, position: None, transform: None };
        let set = connected_set();
        GolemSettings::change(|store| {
            // (Picked by hand: what this set of screens left it is tried
            // again — and found again if it is still so.)
            if let Some(caps) = store.monitors.caps.get_mut(&set) {
                caps.remove(&sel);
            }
            store.monitors.caps.retain(|_, c| !c.is_empty());
            let r = store.monitors.refresh.entry(sel.clone()).or_default();
            r.dynamic = Some(dynamic);
            // (On the battery the row sets what the charger's will be;
            // Dynamic's rate is not a trial: it is kept as it is picked.)
            if on_battery || dynamic {
                r.plugged = Some(want);
            }
            // (The compositor's copy says adaptive sync in the screen's own
            // rule: one must be there.)
            let rule = store.displays.entry(sel.clone()).or_insert(now);
            // (The saved rule is the charger's: on the battery its rate is
            // the one picked, though the battery's stays on the screen.)
            if dynamic || on_battery {
                if let Some(mode) = Mode::parse(&rule.mode) {
                    rule.mode = Mode { hz: want, ..mode }.rule();
                }
            }
            store.save();
        });
        info!("refresh: {} {}", m.name, if dynamic { "dynamic".to_owned() } else { crate::refresh::hz_text(want) });
        let saved = GolemSettings::load().displays.get(&sel).cloned();
        let here = |hz: f64| DisplayChoice {
            mode: Mode { hz, ..m.mode }.rule(),
            scale: m.scale,
            position: saved.as_ref().and_then(|c| c.position.clone()),
            transform: saved.as_ref().and_then(|c| c.transform),
        };
        if on_battery || (want - m.mode.hz).abs() < 0.5 {
            // The rate on the screen stays: only its adaptive sync is said.
            apply(&sel, &here(m.mode.hz));
        } else if dynamic {
            apply(&sel, &here(want));
        } else {
            // A fixed rate is tried, as a resolution is.
            self.set_display_mode_on(Some(&sel), m.mode.w, m.mode.h, Some(want));
            return;
        }
        self.display_changed();
    }

    /// A pick of the Monitors page's HDR row on screen `sel`: saved, and put
    /// on the screen at once with the rest of its rule. A screen with no rule
    /// of its own gets one where it stands (settings.lua says HDR in it).
    pub(crate) fn display_pick_hdr(&mut self, sel: &str, on: bool) {
        let Some(m) = self.display_target_of(Some(sel)) else {
            return;
        };
        let sel = m.selector();
        info!("monitors: HDR {} on {}", if on { "on" } else { "off" }, m.name);
        let here = DisplayChoice {
            mode: m.mode.rule(),
            scale: m.scale,
            position: Some(format!("{}x{}", m.pos.0.round() as i64, m.pos.1.round() as i64)),
            transform: (m.transform != 0).then_some(m.transform),
        };
        let choice = GolemSettings::change(|store| {
            store.monitors.hdr.insert(sel.clone(), on);
            let choice = store.displays.entry(sel.clone()).or_insert(here).clone();
            store.save();
            choice
        });
        apply(&sel, &choice);
        self.display_changed();
    }

    /// A pick of the On battery row on screen `sel`: a rate, or `same`.
    pub(crate) fn refresh_pick_battery(&mut self, sel: &str, value: &str) {
        let hz = if value == "same" { Some(0.0) } else { value.parse::<f64>().ok().filter(|hz| *hz > 0.0) };
        let Some(hz) = hz else {
            return;
        };
        info!("refresh: {sel} on the battery: {value}");
        GolemSettings::change(|store| {
            store.monitors.refresh.entry(sel.to_owned()).or_default().battery = Some(hz);
            store.save();
        });
        self.refresh_assert(false);
        self.display_changed();
    }

    /// `waverunner-ctl display …`: the settings without the panel (scripts,
    /// key bindings, and the way to see them work with no pointer).
    ///
    /// `scale <n>` · `mode <WxH[@Hz]>` · `screen <n>` · `place <screen> <x> <y>` ·
    /// `keep` · `back` · `reset` ·
    /// `show scale|resolution` (open the panel on that setting) · nothing:
    /// say what is on the screen.
    pub(crate) fn display_command(&mut self, args: &str) {
        let mut words = args.split_whitespace();
        match (words.next(), words.next()) {
            (Some("scale"), Some(n)) => match n.parse::<f64>() {
                Ok(scale) if scale.is_finite() => self.set_display_scale(scale),
                _ => warn!("display: not a scale: {n:?}"),
            },
            (Some("mode"), Some(text)) => match Mode::parse(text) {
                Some(mode) => self.set_display_mode(mode.w, mode.h, (mode.hz > 0.0).then_some(mode.hz)),
                None => warn!("display: not a mode: {text:?}"),
            },
            // The lid moved (the compositor's switch binds, `monitors_page`):
            // looked at now, and again in a moment (the kernel's word may
            // come a little after the switch's).
            (Some("lid"), None) => {
                self.monitors_lid();
                let again = self.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, app: &mut App| {
                    app.monitors_lid();
                    TimeoutAction::Drop
                });
                if let Err(e) = again {
                    warn!("display: cannot look at the lid again ({e})");
                }
            }
            // The screen the pages set, by its place among them (from 0).
            (Some("screen"), Some(n)) => match n.parse::<usize>() {
                Ok(i) => self.display_pick_screen(i),
                Err(_) => warn!("display: screen <n>"),
            },
            // A screen of the Monitors page dropped at x y (logical px), as
            // a drag would: `place EXT -1920 0`.
            // (A screen's name may have spaces: the last two words are x y.)
            (Some("place"), Some(first)) => {
                let rest: Vec<&str> = std::iter::once(first).chain(words.by_ref()).collect();
                let at = rest.len().checked_sub(2).and_then(|k| Some((k, rest[k].parse::<f64>().ok()?, rest[k + 1].parse::<f64>().ok()?)));
                match at {
                    Some((k, x, y)) if k > 0 => self.monitors_moved(&rest[..k].join(" "), x, y),
                    _ => warn!("display: place <screen> <x> <y>"),
                }
            }
            // SEVERAL SCREENS: each one's name on it; the quick switch (the
            // display key); one screen alone (`alone <n>|all`, counted from
            // 0 among the connected screens); the window sent to another
            // screen (`send left|right|up|down|next|prev`).
            (Some("identify"), None) => self.identify_screens(),
            // The rotate keys (`monitors_turn_here`): `turn up|right|down|left`
            // (Super+Ctrl+the arrow), `turn`, `turn cw|ccw`.
            (Some("turn"), way) => self.monitors_turn_here(way),
            (Some("switch"), None) => self.monitors_switch(),
            (Some("send"), Some(way)) => self.monitors_send(way),
            (Some("alone"), Some(which)) => {
                let connected = crate::hypr::monitors_all_json().map(|j| parse_monitors(&j)).unwrap_or_default();
                let value = match which.parse::<usize>() {
                    Ok(i) => connected.get(i).map(|m| format!("only:{}", m.selector())),
                    Err(_) => Some("all".to_owned()),
                };
                if let Some(value) = value {
                    self.monitors_pick("monitors-alone", &value);
                }
            }
            (Some("keep"), None) => self.keep_display(),
            (Some("back"), None) => self.revert_display(),
            (Some("reset"), None) => self.reset_display(),
            (Some("show"), Some(which)) => match which {
                "scale" => self.show_control("Scale"),
                "resolution" => self.show_control("Resolution"),
                // Any other setting of the panel, by its name without spaces
                // or capitals ("keyboardlayout", "timezone").
                other => match crate::panel::setting_named(other) {
                    Some(label) => self.show_control(label),
                    None => warn!("display: no setting called {which:?}"),
                },
            },
            // A key of an open setting (the panel's, or the quick box's when
            // that is up), without a keyboard: left|right|up|down|tab|enter.
            (Some("key"), Some(which)) => {
                use smithay_client_toolkit::seat::keyboard::Keysym;
                let key = match which {
                    "left" => Keysym::Left,
                    "right" => Keysym::Right,
                    "up" => Keysym::Up,
                    "down" => Keysym::Down,
                    "tab" => Keysym::Tab,
                    "escape" => Keysym::Escape,
                    // (The left hand's keys, as letters: `panel::left_hand`.)
                    "w" => Keysym::w,
                    "a" => Keysym::a,
                    "s" => Keysym::s,
                    "d" => Keysym::d,
                    "e" => Keysym::e,
                    "q" => Keysym::q,
                    _ => Keysym::Return,
                };
                if self.fast.boxed.is_some() {
                    self.quick_key(key);
                } else {
                    self.panel_keys(key, false);
                }
            }
            // A click on a choice of the open setting, without a pointer:
            // its group and its place there, counted from 0.
            // Typing into the Colours field that has the keys: `type #3a7bd5`,
            // `type enter`, `type backspace`, `type escape`.
            (Some("type"), Some(first)) => {
                use smithay_client_toolkit::seat::keyboard::Keysym;
                let rest: Vec<&str> = std::iter::once(first).chain(words.by_ref()).collect();
                match rest.join(" ").as_str() {
                    "enter" => self.colours_type(Keysym::Return, None),
                    "backspace" => self.colours_type(Keysym::BackSpace, None),
                    "escape" => self.colours_type(Keysym::Escape, None),
                    text => {
                        for ch in text.chars() {
                            let mut b = [0u8; 4];
                            self.colours_type(Keysym::NoSymbol, Some(ch.encode_utf8(&mut b)));
                        }
                    }
                }
            }
            // A colour setting without the page: `colours colors-apps 70`,
            // `colours colors-web-look light`, `colours colors-palette jade`.
            (Some("colours"), Some(key)) => {
                let value = words.next().unwrap_or("");
                self.colors_pick(key, value);
            }
            (Some("pick"), Some(group)) => {
                let index = words.next().and_then(|w| w.parse::<u8>().ok()).unwrap_or(0);
                match group.parse::<u8>() {
                    Ok(group) => self.control_pick_at(group, index),
                    Err(_) => warn!("display: pick <group> <index>"),
                }
            }
            (None, _) => {
                for m in monitors() {
                    let stops = scale_stops(m.mode.w, m.mode.h, m.scale);
                    let modes: Vec<String> = m.modes.iter().map(Mode::rule).collect();
                    info!(
                        "display: {} ({}) {} scale {} — scales {stops:?}, modes {modes:?}, saved {:?}",
                        m.name,
                        m.selector(),
                        m.mode.rule(),
                        m.scale,
                        GolemSettings::load().displays.get(&m.selector()),
                    );
                }
            }
            _ => warn!("display: unknown request {args:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_space_between_windows_is_written_only_when_it_is_not_golems_own() {
        let mut s = GolemSettings::default();
        assert!(s.gaps_lua().is_empty(), "Golem's own: the system's values stand");
        assert_eq!(gaps_of(GOLEM_GAP), (5, [3, 10, 10, 10]), "as hyprland.lua has it");
        assert_eq!(gaps_of(0), (0, [0, 0, 0, 0]));
        assert_eq!(gaps_of(99), gaps_of(GAP_MAX), "no more than the slider gives");
        s.window_gap = Some(12);
        let lines = s.gaps_lua();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("[\"general.gaps_in\"] = 12") && lines[0].contains("top = 8, right = 24"), "{}", lines[0]);
        assert!(s.lua().contains("general.gaps_out"), "kept for the next start");
        s.window_gap = Some(0);
        assert!(s.gaps_lua()[0].contains("gaps_in\"] = 0"));
        s.window_gap = Some(GOLEM_GAP);
        assert!(s.gaps_lua().is_empty());
        assert!(!serde_json::to_string(&GolemSettings::default()).unwrap().contains("window_gap"));
    }

    #[test]
    fn two_screens_that_say_they_are_the_same_are_known_by_their_connectors() {
        let json = serde_json::json!([
            {"name": "eDP-1", "description": "Lenovo Group Limited 0x8BA2", "width": 3200, "height": 2000, "scale": 1.6},
            {"name": "HDMI-A-1", "description": "SKYDATA S.P.A. TV MONITOR 0x00000001", "width": 3840, "height": 2160, "scale": 2.0},
            {"name": "DP-2", "description": "SKYDATA S.P.A. TV MONITOR 0x00000001", "width": 3840, "height": 2160, "scale": 2.0},
        ]);
        let all = parse_monitors(&json);
        let sels: Vec<String> = all.iter().map(Monitor::selector).collect();
        assert_eq!(sels, ["desc:Lenovo Group Limited 0x8BA2", "HDMI-A-1", "DP-2"]);
        // One of them alone: by what it says, as ever.
        let one = parse_monitors(&serde_json::json!([json[0].clone(), json[1].clone()]));
        assert_eq!(one[1].selector(), "desc:SKYDATA S.P.A. TV MONITOR 0x00000001");
    }

    #[test]
    fn a_flipped_screen_is_a_rule_too() {
        let choice = DisplayChoice { mode: "1920x1080@60".into(), scale: 1.0, position: Some("0x0".into()), transform: Some(5) };
        assert!(monitor_rule("HDMI-A-1", &choice).is_some_and(|r| r.contains("transform = 5")));
        let bad = DisplayChoice { transform: Some(8), ..choice };
        assert!(monitor_rule("HDMI-A-1", &bad).is_none());
    }

    fn percents(stops: &[f64]) -> Vec<u32> {
        stops.iter().map(|s| (s * 100.0).round() as u32).collect()
    }

    #[test]
    fn modes_read_from_the_compositor_and_write_as_rules() {
        let m = Mode::parse("1440x900@60.00Hz").unwrap();
        assert_eq!((m.w, m.h, m.hz), (1440, 900, 60.0));
        assert_eq!(m.rule(), "1440x900@60.00");
        assert_eq!(Mode::parse("3200x2000@165").unwrap().rule(), "3200x2000@165.00");
        assert_eq!(Mode::parse("1920x1080").unwrap().rule(), "1920x1080");
        for bad in ["", "preferred", "1440x", "x900", "0x900", "1440x900@nan", "1440x900@inf", "1440x900@-1", "a\"x9"] {
            assert!(Mode::parse(bad).is_none(), "{bad:?} is not a mode");
        }
    }

    #[test]
    fn every_offered_scale_divides_the_panel_into_whole_pixels() {
        for (w, h, current) in [(1440, 900, 1.0), (1920, 1080, 1.5), (3200, 2000, 1.6), (1366, 768, 1.0), (2560, 1440, 1.25)] {
            let stops = scale_stops(w, h, current);
            assert!(stops.iter().any(|s| (s - current).abs() < 1e-9), "{w}x{h}: the current scale is offered");
            for pair in stops.windows(2) {
                assert!(pair[1] / pair[0] >= OFFER_GAP, "{w}x{h}: {pair:?} crowd each other");
            }
            for s in stops {
                let (lw, lh) = (f64::from(w) / s, f64::from(h) / s);
                assert!((lw - lw.round()).abs() < 1e-6 && (lh - lh.round()).abs() < 1e-6, "{w}x{h} at {s}");
            }
        }
    }

    #[test]
    fn the_three_golem_panels_get_the_scales_expected() {
        // MacBook Air, ThinkPad, the dev box: round scales first, the
        // current one always there, nothing that hides the panel.
        assert_eq!(percents(&scale_stops(1440, 900, 1.0)), [75, 83, 90, 100, 113, 125, 150]);
        assert_eq!(percents(&scale_stops(1920, 1080, 1.5)), [75, 83, 100, 125, 150, 167, 200]);
        assert_eq!(percents(&scale_stops(3200, 2000, 1.6)), [80, 100, 125, 160, 200, 250]);
    }

    #[test]
    fn every_panel_always_has_a_scale_choice_and_a_way_home() {
        // Max (2026-10-02): "make sure all Golem installations have scale
        // options". Every width from 640 to 7680 px in eight shapes, plus
        // real panels: from 100 % follow every stop offered, and at each
        // one there are at least two choices, the current one, 100 % (the
        // way home) and nothing the compositor would refuse.
        let mut panels: Vec<(u32, u32)> = vec![
            (1366, 768), (1360, 768), (1280, 800), (1280, 1024), (1024, 768), (1024, 600), (800, 600),
            (1600, 900), (1680, 1050), (1920, 1200), (2256, 1504), (2736, 1824), (2880, 1800),
            (3000, 2000), (2560, 1080), (3440, 1440), (5120, 2880), (1080, 1920), (768, 1366),
        ];
        for w in (640..=7680).step_by(2) {
            for (a, b) in [(16, 9), (16, 10), (3, 2), (4, 3), (5, 4), (21, 9), (32, 9), (9, 16)] {
                panels.push((w, (f64::from(w) * f64::from(b) / f64::from(a)).round() as u32));
            }
        }
        let clean = |w: u32, h: u32, s: f64| {
            let (lw, lh) = (f64::from(w) / s, f64::from(h) / s);
            (lw - lw.round()).abs() < 1e-6 && (lh - lh.round()).abs() < 1e-6
        };
        for (w, h) in panels {
            let mut todo = vec![1.0_f64];
            let mut seen: Vec<f64> = Vec::new();
            while let Some(now) = todo.pop() {
                if seen.iter().any(|s| (s - now).abs() < 1e-9) {
                    continue;
                }
                seen.push(now);
                let stops = scale_stops(w, h, now);
                assert!(stops.len() >= 2, "{w}x{h} at {now}: no choice {stops:?}");
                assert!(stops.iter().any(|s| (s - now).abs() < 1e-9), "{w}x{h} at {now}: current missing");
                assert!(stops.iter().any(|s| (s - 1.0).abs() < 1e-9), "{w}x{h} at {now}: no way home {stops:?}");
                for &s in &stops {
                    assert!(clean(w, h, s), "{w}x{h}: {s} is not clean");
                    todo.push(s);
                }
            }
        }
    }

    #[test]
    fn a_panel_with_few_clean_scales_still_offers_a_choice() {
        // The ASUS X550LC: 1366×768, clean only at 50/67/100/200 %; 200 %
        // would be 683×384. 67 % (2049×1152) is the choice.
        assert_eq!(percents(&scale_stops(1366, 768, 1.0)), [67, 100]);
        // From 67 % the way back to 100 % is there too.
        assert_eq!(percents(&scale_stops(1366, 768, 80.0 / 120.0)), [67, 100]);
        // Every panel offers at least two scales.
        for (w, h) in [(1366, 768), (1440, 900), (1920, 1080), (1600, 900), (1280, 800), (3200, 2000), (1024, 600)] {
            assert!(scale_stops(w, h, 1.0).len() >= 2, "{w}x{h}: {:?}", scale_stops(w, h, 1.0));
        }
    }

    #[test]
    fn the_pointer_stays_where_it_is_on_the_glass() {
        // MacBook, 83 % -> 125 %: the pointer at pixel (700, 400).
        let old = 100.0 / 120.0;
        let cursor = (700.0 / old, 400.0 / old);
        let to = pointer_after(cursor, (0.0, 0.0), (1440, 900), old, 1.25).unwrap();
        assert!((to.0 * 1.25 - 700.0).abs() < 1e-6 && (to.1 * 1.25 - 400.0).abs() < 1e-6, "{to:?}");
        // A screen that does not start at the corner of the desk.
        let to = pointer_after((2100.0, 50.0), (2000.0, 0.0), (1920, 1080), 1.0, 1.5).unwrap();
        assert_eq!(to, (2000.0 + 100.0 / 1.5, 50.0 / 1.5));
        // On another screen: left alone.
        assert!(pointer_after((100.0, 100.0), (2000.0, 0.0), (1920, 1080), 1.0, 1.5).is_none());
        assert!(pointer_after((2000.0 + 1920.0, 10.0), (2000.0, 0.0), (1920, 1080), 1.0, 1.5).is_none());
    }

    #[test]
    fn a_screen_on_with_no_mode_is_no_screen_but_one_turned_off_is() {
        let json = serde_json::json!([
            { "name": "eDP-1", "width": 0, "height": 0, "disabled": true },
            { "name": "DP-1", "width": 0, "height": 0, "disabled": false },
            { "name": "DP-2", "width": 1920, "height": 0 },
            { "name": "HDMI-A-1", "width": 1920, "height": 1080, "disabled": false },
        ]);
        let names: Vec<String> = parse_monitors(&json).into_iter().map(|m| m.name).collect();
        assert_eq!(names, ["eDP-1", "HDMI-A-1"]);
        assert!(modeless(&json[1]) && modeless(&json[2]) && !modeless(&json[0]) && !modeless(&json[3]));
    }

    #[test]
    fn the_wallpaper_is_made_for_the_biggest_screen() {
        let screen = |w: u64, h: u64| {
            serde_json::json!({ "name": "X", "description": "", "model": "", "width": w, "height": h, "refreshRate": 60.0, "scale": 1.0 })
        };
        let one = parse_monitors(&serde_json::json!([screen(2560, 1600)]));
        assert_eq!(largest_screen(&one), Some((2560, 1600)));
        // Several: the one with the most pixels, not the widest.
        let two = parse_monitors(&serde_json::json!([screen(1920, 1080), screen(3440, 1440), screen(2560, 1600)]));
        assert_eq!(largest_screen(&two), Some((3440, 1440)));
        assert_eq!(largest_screen(&[]), None);
    }

    #[test]
    fn a_rounded_scale_reads_back_as_the_clean_one() {
        assert_eq!(nearest_clean(1440, 900, 1.13), Some(1.125));
        assert_eq!(nearest_clean(1440, 900, 0.83), Some(100.0 / 120.0));
        assert_eq!(nearest_clean(3200, 2000, 1.6), Some(1.6));
        let json = serde_json::json!([{
            "name": "eDP-1", "description": "Apple Computer Inc Color LCD", "model": "Color LCD",
            "width": 1440, "height": 900, "refreshRate": 60.0, "scale": 1.13, "focused": true,
            "availableModes": ["1440x900@60.00Hz"],
        }]);
        let m = &parse_monitors(&json)[0];
        assert_eq!(m.scale, 1.125);
        // (A stock compositor does not say whether it can do adaptive sync.)
        assert_eq!(m.vrr_capable, None);
        assert_eq!(m.selector(), "desc:Apple Computer Inc Color LCD");
        assert_eq!(m.title(), "Built-in screen");
        let view = DisplayView::of(m);
        assert_eq!(view.looks_like(), (1280, 800));
        assert_eq!(view.sizes, [(1440, 900)]);
        assert_eq!(view.rates, [60.0]);
    }

    #[test]
    fn sizes_come_largest_first_and_rates_are_the_current_sizes() {
        let json = serde_json::json!([{
            "name": "DP-1", "description": "Dell U2720Q 123", "model": "U2720Q",
            "width": 2560, "height": 1440, "refreshRate": 59.95, "scale": 1.0, "focused": true,
            "availableModes": ["1920x1080@60.00Hz", "3840x2160@60.00Hz", "2560x1440@59.95Hz", "2560x1440@120.00Hz", "1920x1080@30.00Hz"],
        }]);
        let view = DisplayView::of(&parse_monitors(&json)[0]);
        assert_eq!(view.screen, "U2720Q");
        assert_eq!(view.sizes, [(3840, 2160), (2560, 1440), (1920, 1080)]);
        assert_eq!(view.rates, [59.95, 120.0]);
    }

    #[test]
    fn the_compositors_copy_holds_one_complete_rule_per_screen() {
        let mut store = GolemSettings::default();
        store.displays.insert(
            "desc:Apple Computer Inc Color LCD".to_owned(),
            DisplayChoice { mode: "1440x900@60.00".to_owned(), scale: 1.25, position: None, transform: None },
        );
        let lua = store.lua();
        assert!(lua.lines().all(|l| l.starts_with("--") || l.starts_with("hl.monitor(") || l.starts_with("hl.config(")), "{lua}");
        assert!(lua.contains(
            r#"hl.monitor({ output = "desc:Apple Computer Inc Color LCD", mode = "1440x900@60.00", position = "auto", scale = 1.25 })"#
        ));
        // The palette's ground for the compositor's start; the focused
        // border only when the shell wears the palette (dynamic colour off);
        // THE STANDARD (D10): no dim, the unfocused border the ink at `line`.
        // (The default palette's ground: Morandi's since Standard's own was
        // erased, 2026-12-13.)
        assert!(
            lua.contains("hl.config({ general = { col = { inactive_border = 'rgba(ffffff1f)' } }, misc = { background_color = 0xff14110e }, decoration = { dim_strength = 0 } })"),
            "{lua}"
        );
        assert!(!lua.contains("active_border = {"), "{lua}");
        store.colors = Some(crate::palette::ColorChoice { palette: Some(crate::palette::GOLEM.to_owned()), ..Default::default() });
        let lua = store.lua();
        // A choice that still names the erased "golem" wears the default: Morandi's accent.
        assert!(lua.contains("active_border = { colors = { 'rgba(74a3c4ff)' }, angle = 90 }, inactive_border = 'rgba(ffffff1f)'"), "{lua}");
        assert!(lua.contains("background_color = 0xff14110e"), "{lua}");
    }

    #[test]
    fn mirrored_every_other_screen_shows_the_main_one_and_it_holds() {
        let laptop = "desc:Lenovo Group Limited 0x8BA2";
        let tv = "desc:SKYDATA S.P.A. TV MONITOR 0x00000001";
        let mut store = GolemSettings::default();
        store.displays.insert(laptop.to_owned(), DisplayChoice { mode: "3200x2000@60.00".into(), scale: 1.6, position: Some("0x0".into()), transform: None });
        store.displays.insert(tv.to_owned(), DisplayChoice { mode: "1360x768@60.02".into(), scale: 1.0, position: Some("2000x0".into()), transform: None });
        // Extend: no mirror said.
        store.monitors.mirrored = Some(laptop.to_owned());
        assert!(!store.lua().contains("mirror"), "{}", store.lua());
        // Mirror: the TV's rule shows the laptop, the laptop's its own.
        store.monitors.screens = Some("mirror".to_owned());
        let lua = store.lua();
        assert!(lua.contains(&format!(
            r#"hl.monitor({{ output = "{tv}", mode = "1360x768@60.02", position = "2000x0", scale = 1, mirror = "{laptop}" }})"#
        )), "{lua}");
        assert!(lua.contains(&format!(r#"hl.monitor({{ output = "{laptop}", mode = "3200x2000@60.00", position = "0x0", scale = 1.6 }})"#)), "{lua}");
        // Taken off live: said, as nothing (a rule given live keeps what it does not say).
        let rule = monitor_rule_mirroring(tv, &store.displays[tv], Some("")).unwrap();
        assert!(rule.ends_with(r#", mirror = "" })"#), "{rule}");
    }

    #[test]
    fn a_mirror_is_read_as_one() {
        let json = serde_json::json!([
            {"name": "eDP-1", "description": "Lenovo Group Limited 0x8BA2", "width": 3200, "height": 2000, "scale": 1.6, "mirrorOf": "none"},
            {"name": "HDMI-A-1", "description": "SKYDATA S.P.A. TV MONITOR 0x00000001", "width": 1360, "height": 768, "scale": 1.0, "mirrorOf": "0"},
        ]);
        let all = parse_monitors(&json);
        assert_eq!(all.iter().map(|m| m.mirror).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn an_arranged_screen_says_its_place_and_its_turn() {
        let choice = DisplayChoice { mode: "3840x2160@60.00".to_owned(), scale: 1.0, position: Some("2000x0".to_owned()), transform: Some(1) };
        let rule = monitor_rule("desc:SKYDATA S.P.A. TV MONITOR 0x00000001", &choice).unwrap();
        assert!(rule.ends_with(r#"mode = "3840x2160@60.00", position = "2000x0", scale = 1, transform = 1 })"#), "{rule}");
        // Left of the main screen: below zero.
        let left = DisplayChoice { position: Some("-3840x0".to_owned()), transform: Some(0), ..choice.clone() };
        assert!(monitor_rule("HDMI-A-1", &left).unwrap().contains(r#"position = "-3840x0", scale = 1, transform = 0"#));
        // A turn that is not a quarter: no rule.
        assert!(monitor_rule("HDMI-A-1", &DisplayChoice { transform: Some(9), ..choice }).is_none());
    }

    #[test]
    fn a_screen_turned_back_on_keeps_its_dynamic_refresh_and_hdr() {
        let choice = DisplayChoice { mode: "3200x2000@165.00".to_owned(), scale: 1.25, position: Some("0x0".to_owned()), transform: Some(0) };
        let lua = screen_on_lua("eDP-1", true, Some(&choice), Some(1), Some(false));
        assert!(lua.starts_with(r#"hl.monitor({ output = "eDP-1", disabled = false }) "#), "{lua}");
        assert!(lua.ends_with(r#"scale = 1.25, transform = 0, vrr = 1, cm = "srgb" })"#), "{lua}");
        // Off: only that.
        assert_eq!(screen_on_lua("eDP-1", false, Some(&choice), Some(1), None), r#"hl.monitor({ output = "eDP-1", disabled = true }) "#);
    }

    #[test]
    fn hdr_is_said_only_when_the_page_set_it_and_both_ways() {
        let choice = DisplayChoice { mode: "3840x2160@120.00".to_owned(), scale: 1.5, position: Some("2560x-789".to_owned()), transform: None };
        let tcl = "desc:Technical Concepts Ltd 27R94 2507NTF0000";
        // Never touched: the system's default (HDR where the screen has it).
        assert!(!monitor_rule_vrr(tcl, &choice, None, None).unwrap().contains("cm ="));
        // Off, and back on: a rule given live keeps what it does not say.
        assert!(monitor_rule_vrr(tcl, &choice, None, Some(false)).unwrap().ends_with(r#"scale = 1.5, cm = "srgb" })"#));
        assert!(monitor_rule_vrr(tcl, &choice, Some(2), Some(true)).unwrap().ends_with(r#"scale = 1.5, vrr = 2, cm = "hdr" })"#));
        // The compositor's copy says it in the screen's own rule.
        let mut store = GolemSettings::default();
        store.displays.insert(tcl.to_owned(), choice);
        store.monitors.hdr.insert(tcl.to_owned(), false);
        let lua = store.lua();
        assert!(lua.lines().any(|l| l.starts_with("hl.monitor(") && l.contains(tcl) && l.ends_with(r#"cm = "srgb" })"#)), "{lua}");
    }

    #[test]
    fn hdr_capable_is_read_when_the_compositor_says_it() {
        let json: serde_json::Value = serde_json::from_str(
            r#"[{"name":"DP-1","description":"T 27R94 1","width":3840,"height":2160,"refreshRate":120.0,"scale":1.5,"availableModes":["3840x2160@120.00Hz"],"hdrCapable":true,"colorManagementPreset":"hdr"},
                {"name":"eDP-1","description":"L 1","width":3200,"height":2000,"refreshRate":165.0,"scale":1.25,"availableModes":["3200x2000@165.00Hz"]}]"#,
        )
        .unwrap();
        let all = parse_monitors(&json);
        assert_eq!(all.iter().map(|m| m.hdr_capable).collect::<Vec<_>>(), [Some(true), None]);
        // What it shows now, not what a default would be ("auto" may be sRGB).
        assert_eq!(all.iter().map(|m| m.hdr_on).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn nothing_from_the_file_reaches_the_lua_unread() {
        let choice = |mode: &str, scale: f64, position: Option<&str>| DisplayChoice {
            mode: mode.to_owned(),
            scale,
            position: position.map(str::to_owned),
            transform: None,
        };
        // A quote in a description stays inside its string.
        let rule = monitor_rule("desc:Evil \"}) os.exit() --\\", &choice("1440x900@60", 1.0, None)).unwrap();
        assert!(rule.starts_with(r#"hl.monitor({ output = "desc:Evil \"}) os.exit() --\\", mode = "#), "{rule}");
        // A mode, a scale or a place that does not read as one: no rule.
        assert!(monitor_rule("eDP-1", &choice("1440x900\" })", 1.0, None)).is_none());
        assert!(monitor_rule("eDP-1", &choice("1440x900", 0.0, None)).is_none());
        assert!(monitor_rule("eDP-1", &choice("1440x900", f64::NAN, None)).is_none());
        assert!(monitor_rule("eDP-1", &choice("1440x900", 1.0, Some("0x0\" })"))).is_none());
        assert!(monitor_rule("", &choice("1440x900", 1.0, None)).is_none());
        assert!(monitor_rule("eDP-1", &choice("1440x900", 1.0, Some("auto-left"))).is_some());
        assert!(monitor_rule("eDP-1", &choice("1440x900", 1.0, Some("-1920x0"))).is_some());
    }

    #[test]
    fn other_keys_of_the_settings_file_are_carried_through() {
        let text = r#"{ "dark": true, "gaps": { "inner": 4 }, "displays": { "eDP-1": { "mode": "1440x900@60.00", "scale": 1.5 } } }"#;
        let mut store: GolemSettings = serde_json::from_str(text).unwrap();
        assert_eq!(store.displays["eDP-1"].scale, 1.5);
        store.displays.clear();
        let back: serde_json::Value = serde_json::from_str(&serde_json::to_string(&store).unwrap()).unwrap();
        assert_eq!(back, serde_json::json!({ "dark": true, "gaps": { "inner": 4 } }));
    }

    #[test]
    fn the_keys_go_to_the_compositor_whole() {
        // One layout again: the options go out empty, so the old switch goes.
        let mut s = GolemSettings {
            keyboard: Some(KeyboardChoice { layout: "us".to_owned(), variant: String::new(), options: String::new() }),
            ..Default::default()
        };
        assert!(s.input_lua().iter().any(|l| l == r#"hl.config({ ["input.kb_options"] = "" })"#), "{:?}", s.input_lua());
        // A delay carries the rate with it (the default one when none is set).
        s.repeat_delay = Some(700);
        assert!(s.input_lua().iter().any(|l| l == r#"hl.config({ ["input.repeat_delay"] = 700, ["input.repeat_rate"] = 25 })"#));
        s.repeat_rate = Some(40);
        let lines = s.input_lua();
        assert!(lines.iter().any(|l| l.ends_with(r#"["input.repeat_rate"] = 40 })"#)));
        assert_eq!(lines.iter().filter(|l| l.contains("repeat_rate")).count(), 1, "{lines:?}");
    }
}

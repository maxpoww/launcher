//! Controls → MOUSE (Max, 2026-12-03: "i want a Controls of mouse… all the
//! configurations… for example on the config we put an action and a 'click
//! the button you want to configure'").
//!
//! The page does not scroll, so it is in SECTIONS (words at the top, as
//! Printers · Scanners): Pointer · Scrolling · Buttons · Haptics. A mouse the
//! dock cannot speak to has the first two, the compositor's (speed,
//! acceleration, the wheel's direction and speed); one that speaks HID++ adds
//! its own: the sensor's DPI, the wheel's SmartShift and force, the thumb
//! wheel's job, a job for every button (the page can wait for one to be
//! PRESSED: `device::Learn`), the gesture button's five ways, the haptics.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

use super::actions::{self, Family, Way, FAMILIES};
use super::device::{self, Ask, Facts, Learn};
use super::{cid_key, GESTURE_WAYS};
use crate::controls::{choice_of, group_of, line_of, on_off_of, Choice, ControlView, Group};
use crate::display::GolemSettings;
use crate::i18n::{fill, tr};

/// The section shown (an index of [`SECTIONS`]).
static TAB: AtomicU8 = AtomicU8::new(0);

const SECTIONS: [(&str, &str); 4] = [("pointer", "Pointer"), ("scrolling", "Scrolling"), ("buttons", "Buttons"), ("haptics", "Haptics")];

/// The button open on the Buttons section, the family of actions shown,
/// and the gesture way being set (when the button does gestures).
#[derive(Debug, Clone, Default)]
struct Open {
    cid: Option<u16>,
    family: usize,
    way: Option<&'static str>,
}

static OPEN: Mutex<Open> = Mutex::new(Open { cid: None, family: 0, way: None });

fn open() -> Open {
    OPEN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn set_open(f: impl FnOnce(&mut Open)) {
    f(&mut OPEN.lock().unwrap_or_else(|e| e.into_inner()));
}

/// The speeds (the compositor's -1..1), as the touchpad's.
const SPEEDS: [(f64, &str); 5] = [(-0.6, "Slowest"), (-0.3, "Slow"), (0.0, "Normal"), (0.3, "Fast"), (0.6, "Fastest")];
/// How far a notch scrolls (the compositor's `scroll_factor`).
const SCROLLS: [(f64, &str); 4] = [(0.5, "Slow"), (1.0, "Normal"), (1.6, "Fast"), (2.5, "Faster")];
/// The sensor's values the page offers (where the sensor has them).
const DPI_ROW: [u16; 8] = [400, 800, 1000, 1600, 2400, 3200, 4000, 8000];

/// The row of DPI values: the common ones the sensor has, with the one it
/// is at put in its place among them.
fn dpi_row(list: &[u16], now: u16) -> Vec<u16> {
    let mut row: Vec<u16> = DPI_ROW.iter().copied().filter(|v| list.contains(v)).collect();
    if !row.contains(&now) {
        row.push(now);
        row.sort_unstable();
    }
    row
}

/// When SmartShift frees the wheel (the mouse's 1..=50: how fast it must
/// be turned); Normal is where the MX Master 4 came.
const SHIFTS: [(u8, &str); 3] = [(6, "Sooner"), (12, "Normal"), (24, "Later")];
/// How hard the wheel's clicks are (1..=100); Normal is as it came.
const TORQUES: [(u8, &str); 3] = [(40, "Softer"), (75, "Normal"), (100, "Firmer")];

/// A word row's choices, the one nearest `now` lit.
fn words_near(stops: &[(u8, &'static str)], now: u8) -> Vec<Choice> {
    let lit = stops.iter().enumerate().min_by_key(|(_, (v, _))| v.abs_diff(now)).map_or(0, |(i, _)| i);
    stops.iter().enumerate().map(|(i, (v, n))| choice_of(tr(n), i == lit, v.to_string())).collect()
}

/// The haptic panel's press: half way to its lightest, as made, half way
/// to its firmest (the mouse's own units and default).
fn force_stops(f: device::Force) -> [(u16, &'static str); 3] {
    let d = f.default.clamp(f.min, f.max);
    [(d - (d - f.min) / 2, "Soft"), (d, "Normal"), (d + (f.max - d) / 2, "Firm")]
}

/// The haptics' strengths (the mouse's 0..=100; Logitech's four, and off).
const STRENGTHS: [(u8, &str); 5] = [(0, "Off"), (15, "Subtle"), (45, "Low"), (60, "Medium"), (100, "High")];
/// The thumb wheel's jobs.
const THUMB_JOBS: [(&str, &str); 5] = [("scroll", "Scrolls sideways"), ("desks", "Desks"), ("volume", "Volume"), ("zoom", "Zoom"), ("tabs", "Tabs")];

fn nearest(stops: &[f64], value: f64) -> usize {
    stops.iter().enumerate().min_by(|a, b| (a.1 - value).abs().total_cmp(&(b.1 - value).abs())).map_or(0, |(i, _)| i)
}

fn row(caption: &'static str, key: &'static str, choices: Vec<Choice>) -> Group {
    Group { labelled: true, ..group_of(Some(caption), key, choices) }
}

/// A word row whose caption is made at run time (a button's name).
fn row_named(caption: String, key: &'static str, choices: Vec<Choice>) -> Group {
    Group { labelled: true, caption: Some(caption), ..group_of(None, key, choices) }
}

fn buttons(key: &'static str, choices: Vec<Choice>) -> Group {
    Group { buttons: true, centred: true, ..group_of(None, key, choices) }
}

/// The mouse the page is about: the first that speaks HID++.
fn the_mouse() -> Option<Facts> {
    device::mice().into_iter().next()
}

/// Controls → Mouse.
pub(crate) fn view(view: &mut ControlView) {
    let s = GolemSettings::load();
    let mice = crate::hypr::mouse_names();
    let mouse = the_mouse();
    view.subtitle = match (&mouse, mice.is_empty()) {
        (Some(m), _) => subtitle_of(m),
        (None, false) if device::refused() => tr("A Logitech mouse: its own settings need Golem's next update.").to_owned(),
        (None, false) => tr("The mouse's speed and its wheel.").to_owned(),
        (None, true) => tr("No mouse is connected. These are kept for when one is.").to_owned(),
    };
    let sections: Vec<usize> = match &mouse {
        Some(m) if m.haptic.is_some() || m.force.is_some() => vec![0, 1, 2, 3],
        Some(m) if !m.buttons.is_empty() => vec![0, 1, 2],
        _ => vec![0, 1],
    };
    let mut tab = usize::from(TAB.load(Ordering::Relaxed));
    if !sections.contains(&tab) {
        tab = 0;
    }
    // The page waiting for a button, or told one: on Buttons.
    if mouse.is_some() && device::learning() != Learn::Off {
        tab = 2;
    }
    let words = sections.iter().map(|i| choice_of(tr(SECTIONS[*i].1), *i == tab, SECTIONS[*i].0)).collect();
    view.groups.push(Group { centred: true, ..group_of(None, "mouse-tab", words) });
    match tab {
        1 => scrolling(view, &s, mouse.as_ref()),
        2 => match &mouse {
            Some(m) => buttons_part(view, m),
            None => pointer(view, &s, None),
        },
        3 => match &mouse {
            Some(m) => haptics(view, m),
            None => pointer(view, &s, None),
        },
        _ => pointer(view, &s, mouse.as_ref()),
    }
}

fn subtitle_of(m: &Facts) -> String {
    let battery = battery_of(&m.name);
    let how = if m.bluetooth { tr("Bluetooth") } else { tr("Cable or receiver") };
    match battery {
        Some(pct) => format!("{} · {how} · {pct}%", m.name),
        None => format!("{} · {how}", m.name),
    }
}

/// The battery the kernel's own driver reads (`hidpp_battery_*`).
fn battery_of(_name: &str) -> Option<u8> {
    let dir = std::fs::read_dir("/sys/class/power_supply").ok()?;
    dir.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("hidpp_battery"))
        .find_map(|e| std::fs::read_to_string(e.path().join("capacity")).ok()?.trim().parse().ok())
}

// ------------------------------------------------------------ Pointer

fn pointer(view: &mut ControlView, s: &GolemSettings, m: Option<&Facts>) {
    let speed = s.mouse_speed.unwrap_or(0.0);
    let lit = nearest(&SPEEDS.map(|x| x.0), speed);
    let speeds = SPEEDS.iter().enumerate().map(|(i, (v, n))| choice_of(tr(n), i == lit, v.to_string())).collect();
    view.groups.push(row("Speed", "mouse-speed", speeds));
    let flat = s.mouse.accel.as_deref() == Some("flat");
    view.groups.push(row(
        "Acceleration",
        "mouse-accel",
        vec![choice_of(tr("Adaptive"), !flat, "adaptive"), choice_of(tr("Flat"), flat, "flat")],
    ));
    if let Some((m, d)) = m.and_then(|m| m.dpi.as_ref().map(|d| (m, d))) {
        // A ROW OF THE COMMON VALUES (Max, 2026-12-03: "make the DPI a row
        // of common values"; a slider of 21 stops over 157 values jumped
        // ~400 a step): those the sensor has, and the one it is at if it is
        // none of them.
        let now = device::choice_of(&m.name).dpi.filter(|v| d.list.contains(v)).unwrap_or(d.now);
        let words = dpi_row(&d.list, now).into_iter().map(|v| choice_of(v.to_string(), v == now, v.to_string())).collect();
        view.groups.push(row("Sensor DPI", "mouse-dpi", words));
    }
    view.groups.push(on_off_of(Some("Left-handed"), "left-handed", s.left_handed.unwrap_or(false)));
    view.groups.push(crate::input_page::cursor_group(s));
}

// ------------------------------------------------------------ Scrolling

fn scrolling(view: &mut ControlView, s: &GolemSettings, m: Option<&Facts>) {
    view.groups.push(on_off_of(Some("Natural scrolling"), "mouse-natural", s.mouse.natural.unwrap_or(false)));
    let lit = nearest(&SCROLLS.map(|x| x.0), s.mouse.scroll.unwrap_or(1.0));
    let speeds = SCROLLS.iter().enumerate().map(|(i, (v, n))| choice_of(tr(n), i == lit, v.to_string())).collect();
    view.groups.push(row("Scroll speed", "mouse-scroll", speeds));
    let Some(m) = m else { return };
    let c = device::choice_of(&m.name);
    if let Some(w) = &m.wheel {
        use super::hidpp::Wheel;
        let now = match w.wheel {
            Wheel::Smart(_) => "smart",
            Wheel::Ratchet => "ratchet",
            Wheel::Free => "free",
        };
        let ways = [("smart", "SmartShift"), ("ratchet", "Click by click"), ("free", "Free spin")]
            .iter()
            .map(|(v, n)| choice_of(tr(n), *v == now, *v))
            .collect();
        view.groups.push(row("Wheel", "mouse-wheel", ways));
        // (Word rows, not sliders, Max 2026-12-03: a slider's caption ran
        // under its track, and the DPI's row read better.)
        if let Wheel::Smart(at) = w.wheel {
            view.groups.push(row("SmartShift frees it", "mouse-shift", words_near(&SHIFTS, c.shift_at.unwrap_or(at))));
        }
        if let Some(t) = w.torque {
            view.groups.push(row("Wheel clicks", "mouse-torque", words_near(&TORQUES, c.torque.unwrap_or(t))));
        }
    }
    if m.thumb {
        let job = c.thumb.as_deref().unwrap_or("scroll");
        let jobs = THUMB_JOBS.iter().map(|(v, n)| choice_of(tr(n), *v == job, *v)).collect();
        view.groups.push(row("Thumb wheel", "mouse-thumb", jobs));
        view.groups.push(on_off_of(Some("Thumb wheel reversed"), "mouse-thumb-rev", c.thumb_reversed.unwrap_or(false)));
    }
}

// ------------------------------------------------------------ Buttons

fn buttons_part(view: &mut ControlView, m: &Facts) {
    let learn = device::learning();
    if learn == Learn::Waiting {
        view.groups.push(line_of(tr("Press the button on the mouse you want to set.").to_owned()));
        view.groups.push(buttons("mouse-learn", vec![choice_of(tr("Cancel"), false, "off")]));
        return;
    }
    if let Learn::Got(cid) = learn {
        device::learn_seen();
        if m.buttons.iter().any(|b| b.cid == cid) {
            set_open(|o| *o = Open { cid: Some(cid), family: usize::MAX, way: None });
        }
    }
    let c = device::choice_of(&m.name);
    let open_cid = open().cid.filter(|cid| m.buttons.iter().any(|b| b.cid == *cid));
    let Some(cid) = open_cid else {
        view.groups.push(line_of(tr("Press a button to set it, or choose it here.").to_owned()));
        view.groups.push(buttons("mouse-learn", vec![choice_of(tr("Press a button"), false, "on")]));
        for b in &m.buttons {
            let now = actions::words(c.button(b.cid).unwrap_or("default"));
            view.groups.push(row_named(crate::i18n::tr_dyn(&b.name).to_owned(), "mouse-button", vec![choice_of(now, false, cid_key(b.cid))]));
        }
        return;
    };
    let Some(b) = m.buttons.iter().find(|b| b.cid == cid) else { return };
    let given = c.button(cid).unwrap_or("default");
    let gestures = given == "gestures";
    let o = open();
    view.groups.push(line_of(fill(tr("{button}: what it does"), &[("button", &crate::i18n::tr_dyn(&b.name))])));
    if b.gestures {
        view.groups.push(row(
            "Does",
            "mouse-mode",
            vec![choice_of(tr("One action"), !gestures, "one"), choice_of(tr("Gestures"), gestures, "gestures")],
        ));
    }
    let way = o.way.filter(|_| gestures).unwrap_or("click");
    if gestures {
        let ways = GESTURE_WAYS.iter().map(|(v, n, _)| choice_of(crate::i18n::trc(n), *v == way, *v)).collect();
        view.groups.push(row("Hold it and move", "mouse-way", ways));
    }
    let lit = if gestures { c.gesture(way).to_owned() } else { given.to_owned() };
    let families: Vec<usize> = (0..FAMILIES.len()).filter(|f| actions_of(b, FAMILIES[*f].0, gestures).next().is_some()).collect();
    let family = if families.contains(&o.family) { o.family } else { family_of(&lit).filter(|f| families.contains(f)).unwrap_or(0) };
    let words = families.iter().map(|f| choice_of(tr(FAMILIES[*f].1), *f == family, f.to_string())).collect();
    view.groups.push(Group { centred: true, ..group_of(None, "mouse-family", words) });
    let choices = actions_of(b, FAMILIES[family].0, gestures).map(|a| choice_of(tr(a.name), a.id == lit, a.id)).collect();
    view.groups.push(group_of(None, "mouse-do", choices));
    view.groups.push(buttons("mouse-back", vec![choice_of(tr("All buttons"), false, "back")]));
}

/// The actions a button may be given in a family (a remap only where the
/// mouse allows it; gestures only on a button that moves; in a gesture's
/// way, nothing of the button's own).
fn actions_of<'a>(b: &'a device::Button, family: Family, in_gesture: bool) -> impl Iterator<Item = &'static actions::Action> + 'a {
    actions::ACTIONS.iter().filter(move |a| {
        a.family == family
            && match a.way {
                Way::Own => !in_gesture,
                Way::Gestures => false,
                Way::Remap(to) => !in_gesture && b.remaps.contains(&to),
                Way::Nothing => true,
                _ => b.divertable,
            }
    })
}

fn family_of(id: &str) -> Option<usize> {
    let a = actions::by_id(id)?;
    FAMILIES.iter().position(|f| f.0 == a.family)
}

// ------------------------------------------------------------ Haptics

fn haptics(view: &mut ControlView, m: &Facts) {
    let c = device::choice_of(&m.name);
    if let Some(h) = &m.haptic {
        let level = c.haptic.unwrap_or(h.level);
        let lit = STRENGTHS.iter().enumerate().min_by_key(|(_, (v, _))| v.abs_diff(level)).map_or(0, |(i, _)| i);
        let strengths = STRENGTHS.iter().enumerate().map(|(i, (v, n))| choice_of(tr(n), i == lit, v.to_string())).collect();
        view.groups.push(row("Strength", "mouse-haptic", strengths));
        view.groups.push(on_off_of(Some("Feel your gestures"), "mouse-moments", c.haptic_moments.unwrap_or(true)));
    }
    if let Some(f) = m.force {
        let now = c.force.unwrap_or(f.now).clamp(f.min, f.max);
        let stops = force_stops(f);
        let lit = stops.iter().enumerate().min_by_key(|(_, (v, _))| v.abs_diff(now)).map_or(1, |(i, _)| i);
        let words = stops.iter().enumerate().map(|(i, (v, n))| choice_of(tr(n), i == lit, v.to_string())).collect();
        view.groups.push(row("Haptic panel press", "mouse-force", words));
    }
    if m.haptic.is_some() {
        view.groups.push(buttons("mouse-feel", vec![choice_of(tr("Try it"), false, "try")]));
    }
}

/// The page left (its box gone, the panel put away): a wait for a pressed
/// button ends (the buttons are given back at once, not after
/// `LEARN_FOR`), and it opens on the list next time.
pub(crate) fn left() {
    set_open(|o| *o = Open::default());
    if device::learning() == Learn::Waiting {
        device::ask(Ask::Learn(false));
    }
}

// ------------------------------------------------------------ picks

/// A pick on the settings' worker. True when the key was this page's
/// (`mouse-speed` is the input page's, shared).
pub(crate) fn apply(key: &str, value: &str) -> bool {
    let on = value == "on";
    let name = || the_mouse().map(|m| m.name);
    match key {
        "mouse-tab" => {
            if let Some(i) = SECTIONS.iter().position(|s| s.0 == value) {
                TAB.store(i as u8, Ordering::Relaxed);
                set_open(|o| *o = Open::default());
                if device::learning() == Learn::Waiting {
                    device::ask(Ask::Learn(false));
                }
            }
        }
        "mouse-accel" if value == "flat" || value == "adaptive" => {
            device::change_pointer(|m| m.accel = Some(value.to_owned()));
        }
        "mouse-natural" => device::change_pointer(|m| m.natural = Some(on)),
        "mouse-scroll" => {
            if let Ok(v) = value.parse::<f64>() {
                device::change_pointer(|m| m.scroll = Some(v.clamp(0.1, 10.0)));
            }
        }
        "mouse-dpi" => {
            let (Some(m), Ok(dpi)) = (the_mouse(), value.parse::<u16>()) else { return true };
            // (Kept even when it is the sensor's own: an absent value would
            // leave the mouse where it was until it next connects.)
            if m.dpi.is_some_and(|d| d.list.contains(&dpi)) {
                device::change(&m.name, |c| c.dpi = Some(dpi));
            }
        }
        "mouse-wheel" if matches!(value, "smart" | "ratchet" | "free") => {
            if let Some(n) = name() {
                device::change(&n, |c| c.wheel = Some(value.to_owned()));
            }
        }
        "mouse-shift" => {
            if let (Some(n), Ok(at)) = (name(), value.parse::<u8>()) {
                device::change(&n, |c| c.shift_at = Some(at.clamp(1, 50)));
            }
        }
        "mouse-torque" => {
            if let (Some(n), Ok(level)) = (name(), value.parse::<u8>()) {
                device::change(&n, |c| c.torque = Some(level.clamp(1, 100)));
            }
        }
        "mouse-thumb" if THUMB_JOBS.iter().any(|j| j.0 == value) => {
            if let Some(n) = name() {
                device::change(&n, |c| c.thumb = (value != "scroll").then(|| value.to_owned()));
            }
        }
        "mouse-thumb-rev" => {
            if let Some(n) = name() {
                device::change(&n, |c| c.thumb_reversed = on.then_some(true));
            }
        }
        "mouse-learn" => {
            set_open(|o| *o = Open::default());
            device::ask(Ask::Learn(on));
        }
        "mouse-button" => {
            if let Some(cid) = value.strip_prefix("0x").and_then(|h| u16::from_str_radix(h, 16).ok()) {
                set_open(|o| {
                    *o = Open { cid: Some(cid), family: usize::MAX, way: None };
                });
            }
        }
        "mouse-back" => set_open(|o| *o = Open::default()),
        "mouse-family" => {
            if let Ok(f) = value.parse::<usize>() {
                set_open(|o| o.family = f);
            }
        }
        "mouse-mode" => {
            let (Some(n), Some(cid)) = (name(), open().cid) else { return true };
            let gestures = value == "gestures";
            device::change(&n, |c| {
                if gestures {
                    c.buttons.insert(cid_key(cid), "gestures".to_owned());
                } else {
                    c.buttons.remove(&cid_key(cid));
                }
            });
            set_open(|o| {
                o.family = usize::MAX;
                o.way = gestures.then_some("click");
            });
        }
        "mouse-way" => {
            if let Some(w) = GESTURE_WAYS.iter().find(|w| w.0 == value) {
                set_open(|o| {
                    o.way = Some(w.0);
                    o.family = usize::MAX;
                });
            }
        }
        "mouse-do" => {
            let (Some(n), Some(cid)) = (name(), open().cid) else { return true };
            if actions::by_id(value).is_none() {
                return true;
            }
            let in_way = open().way;
            device::change(&n, |c| {
                if c.button(cid) == Some("gestures") {
                    let way = in_way.unwrap_or("click");
                    let golems = GESTURE_WAYS.iter().find(|w| w.0 == way).map(|w| w.2);
                    if golems == Some(value) {
                        c.gestures.remove(way);
                    } else {
                        c.gestures.insert(way.to_owned(), value.to_owned());
                    }
                } else if value == "default" {
                    c.buttons.remove(&cid_key(cid));
                } else {
                    c.buttons.insert(cid_key(cid), value.to_owned());
                }
            });
        }
        "mouse-haptic" => {
            if let (Some(n), Ok(v)) = (name(), value.parse::<u8>()) {
                device::change(&n, |c| c.haptic = Some(v.min(100)));
                device::ask(Ask::Feel);
            }
        }
        "mouse-moments" => {
            if let Some(n) = name() {
                device::change(&n, |c| c.haptic_moments = (!on).then_some(false));
            }
        }
        "mouse-force" => {
            let (Some(m), Ok(v)) = (the_mouse(), value.parse::<u16>()) else { return true };
            let Some(f) = m.force else { return true };
            device::change(&m.name, |c| c.force = Some(v.clamp(f.min, f.max)));
        }
        "mouse-feel" => device::ask(Ask::Feel),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(cid: u16, divertable: bool, gestures: bool, remaps: &[u16]) -> device::Button {
        device::Button { cid, name: "x".into(), divertable, gestures, remaps: remaps.to_vec() }
    }

    #[test]
    fn the_dpi_row_is_the_common_values_the_sensor_has() {
        let mx4: Vec<u16> = (200..=8000).step_by(50).collect();
        assert_eq!(dpi_row(&mx4, 1000), DPI_ROW.to_vec());
        // A value picked elsewhere stands in its place among them.
        assert_eq!(dpi_row(&mx4, 1250), vec![400, 800, 1000, 1250, 1600, 2400, 3200, 4000, 8000]);
        // A sensor with fewer: only what it has.
        assert_eq!(dpi_row(&[400, 800, 1600, 3200], 800), vec![400, 800, 1600, 3200]);
    }

    #[test]
    fn the_wheel_and_the_panel_have_three_words_each() {
        let lit = |c: Vec<Choice>| c.iter().position(|c| c.on);
        assert_eq!(lit(words_near(&SHIFTS, 12)), Some(1));
        assert_eq!(lit(words_near(&SHIFTS, 3)), Some(0));
        assert_eq!(lit(words_near(&TORQUES, 75)), Some(1));
        assert_eq!(lit(words_near(&TORQUES, 90)), Some(2));
        // The MX Master 4's panel: 4203..6988, made at 5254.
        let f = device::Force { now: 5254, default: 5254, min: 4203, max: 6988 };
        assert_eq!(force_stops(f).map(|s| s.0), [4729, 5254, 6121]);
    }

    #[test]
    fn a_button_is_offered_only_what_it_can_do() {
        let back = button(0x53, true, false, &[actions::CID_MIDDLE]);
        let mouse: Vec<&str> = actions_of(&back, Family::Mouse, false).map(|a| a.id).collect();
        assert_eq!(mouse, ["default", "nothing", "click-middle"]);
        assert!(actions_of(&back, Family::Keys, false).any(|a| a.id == "copy"));
        // Not divertable: only the mouse's own and its remaps.
        let stiff = button(0x52, false, false, &[actions::CID_BACK]);
        assert_eq!(actions_of(&stiff, Family::Keys, false).count(), 0);
        // In a gesture's way: nothing of the button's own.
        let g = button(0xC3, true, true, &[actions::CID_BACK]);
        let ways: Vec<&str> = actions_of(&g, Family::Mouse, true).map(|a| a.id).collect();
        assert_eq!(ways, ["nothing"]);
    }

    #[test]
    fn every_word_said_through_a_table_is_in_spanish() {
        // (The i18n test reads `tr("…")` literals; these go through tables.)
        let es: std::collections::HashMap<String, String> =
            serde_json::from_str(include_str!("../../assets/i18n/es.json")).unwrap();
        let words = FAMILIES
            .iter()
            .map(|f| f.1)
            .chain(actions::ACTIONS.iter().map(|a| a.name))
            .chain(GESTURE_WAYS.iter().map(|w| w.1))
            .chain(SECTIONS.iter().chain(THUMB_JOBS.iter()).map(|s| s.1))
            .chain(SPEEDS.iter().map(|s| s.1))
            .chain(SCROLLS.iter().map(|s| s.1))
            .chain(STRENGTHS.iter().map(|s| s.1))
            .chain(SHIFTS.iter().chain(TORQUES.iter()).map(|s| s.1))
            .chain(["Soft", "Firm"])
            .chain(["Middle button", "Back button", "Forward button", "Gesture button", "Wheel mode button", "Thumb wheel button", "Haptic panel", "SmartShift", "Click by click", "Free spin", "Adaptive", "Flat", "One action"]);
        let missing: Vec<&str> = words.filter(|w| !es.contains_key(*w)).collect();
        assert!(missing.is_empty(), "no Spanish for {missing:?}");
    }
}

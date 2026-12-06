//! Controls → FILTERS (Max, 2026-12-06: "on controls we need to set filter
//! per screen, set them auto for different times, etc. it have to be
//! complete"). The engine is `filters.rs`; this is the page, in the idiom the
//! others set (`controls.rs`): word rows for one choice of several, sliders in
//! a row with their value in the caption, THE KIT's switches, a button.
//!
//! - Screen (two or more connected): which screen the page sets. It opens on
//!   the screen the pointer is on; each screen keeps everything of its own.
//! - By day · At night: Off · Paper · Black and white each. The same twice is
//!   "always"; different, the screen changes by itself at dusk and dawn.
//! - Night (only while some screen differs by night): from dusk to dawn (the
//!   sun's place from the time zone, as the night light's) or Hours, with From
//!   and Until.
//! - Paper on <screen> (while the screen wears Paper by day or at night): Tone
//!   (red to yellow), Colour (how much), Brightness (the sheet's light) and Ink
//!   (the letters' weight) as one row of sliders, a notch at "as made"; Dark
//!   windows as paper; Texture; As made.
//!
//! Pointer-free: `waverunner-ctl display show filters`, `display pick <group>
//! <n>` (groups from 0, in the order above; a switch's 0 is on).

use std::sync::Mutex;

use crate::controls::{choice_of, group_of, line_of, on_off_of, slider_of, ControlView, Group};
use crate::display::GolemSettings;
use crate::filters::{Kind, Night, PaperTune};
use crate::i18n::{fill, tr};

/// The screen the page is setting (its selector), while the dock runs.
static PICKED: Mutex<Option<String>> = Mutex::new(None);

/// The screens that can wear a filter: (selector, name), and the one picked.
fn screens() -> (Vec<(String, String)>, Option<String>) {
    let monitors: Vec<crate::display::Monitor> = crate::display::monitors().into_iter().filter(|m| !m.mirror).collect();
    let list: Vec<(String, String)> = monitors.iter().map(|m| (m.selector(), crate::identify::words_of(m).0)).collect();
    let mut picked = PICKED.lock().unwrap_or_else(|e| e.into_inner());
    if !picked.as_ref().is_some_and(|p| list.iter().any(|(s, _)| s == p)) {
        // (First the screen the pointer is on: open Filters on the TCL, set the TCL.)
        *picked = monitors.iter().find(|m| m.focused).or(monitors.first()).map(|m| m.selector());
    }
    (list, picked.clone())
}

fn kind_words() -> [(Kind, &'static str); 3] {
    [(Kind::Off, "Off"), (Kind::Paper, "Paper"), (Kind::Bw, "Black and white")]
}

/// What the tone is called.
fn tone_word(tone: u8) -> &'static str {
    let hue = crate::filters::hue_of(tone);
    if hue < 33.0 {
        tr("Orange")
    } else if hue < 45.0 {
        tr("Amber")
    } else {
        tr("Yellow")
    }
}

/// The page (`controls::read("Filters")`, on the settings' worker).
pub(crate) fn view(view: &mut ControlView) {
    let c = GolemSettings::load().filters;
    let (list, picked) = screens();
    let Some(sel) = picked else {
        view.subtitle = tr("No screen to set.").to_owned();
        return;
    };
    let name = list.iter().find(|(s, _)| *s == sel).map_or_else(String::new, |(_, n)| n.clone());
    let f = c.of(&sel);
    view.subtitle = tr("A filter changes how a screen looks: like paper, or in black and white.").to_owned();
    if list.len() > 1 {
        let words = list.iter().map(|(s, n)| choice_of(n.clone(), *s == sel, s.clone())).collect();
        view.groups.push(Group { labelled: true, ..group_of(Some("Screen"), "filters-screen", words) });
    }
    let row = |caption: &'static str, key: &'static str, now: Kind| {
        let words = kind_words().iter().map(|(k, w)| choice_of(tr(w), *k == now, k.key())).collect();
        Group { labelled: true, ..group_of(Some(caption), key, words) }
    };
    view.groups.push(row("By day", "filters-day", f.day));
    view.groups.push(row("At night", "filters-night", f.night));
    // WHEN THE NIGHT IS (one for every screen), while a screen changes by it.
    if c.scheduled() {
        let when = vec![
            choice_of(tr("Dusk to dawn"), c.night == Night::Sun, "sun"),
            choice_of(tr("Hours"), c.night == Night::Hours, "hours"),
        ];
        view.groups.push(Group { labelled: true, ..group_of(Some("Night"), "filters-when", when) });
        if c.night == Night::Hours {
            let hour = |h: u8| format!("{h}:00");
            let froms = [18u8, 19, 20, 21, 22, 23].iter().map(|h| choice_of(hour(*h), *h == c.from, h.to_string())).collect();
            view.groups.push(Group { labelled: true, ..group_of(Some("From"), "filters-from", froms) });
            let untils = [5u8, 6, 7, 8, 9].iter().map(|h| choice_of(hour(*h), *h == c.until, h.to_string())).collect();
            view.groups.push(Group { labelled: true, ..group_of(Some("Until"), "filters-until", untils) });
        }
    }
    // PAPER ON THIS SCREEN: its own tuning (the panels differ).
    if f.day == Kind::Paper || f.night == Kind::Paper {
        let p = f.paper;
        let made = PaperTune::default();
        view.groups.push(line_of(fill(tr("Paper on {screen}"), &[("screen", &name)])));
        let slider = |caption: String, key: &'static str, level: u8, made: u8| Group {
            row: true,
            caption: Some(caption),
            mark: Some(f32::from(made) / 100.0),
            ..slider_of(key, level)
        };
        view.groups.push(slider(format!("{} · {}", tr("Tone"), tone_word(p.tone)), "filters-tone", p.tone, made.tone));
        view.groups.push(slider(format!("{} · {}%", tr("Colour"), p.colour), "filters-colour", p.colour, made.colour));
        view.groups.push(slider(format!("{} · {}%", tr("Brightness"), p.light), "filters-light", p.light, made.light));
        view.groups.push(slider(format!("{} · {}%", tr("Ink"), p.ink), "filters-ink", p.ink, made.ink));
        view.groups.push(on_off_of(Some("Dark windows as paper"), "filters-dark", p.dark_windows));
        view.groups.push(on_off_of(Some("Texture"), "filters-texture", p.texture));
        if p != made {
            view.groups.push(Group { buttons: true, ..group_of(None, "filters-reset", vec![choice_of(tr("As made"), false, "made")]) });
        }
        // (Said where it is so: an HDR screen draws the night light in the pass
        // a filter replaces — Paper is warm by itself.)
        let night_on = crate::screen::ScreenState::load().temperature_k.is_some_and(|k| k < crate::screen::NEUTRAL_K);
        let hdr = crate::hypr::monitors_json().map(|j| crate::filters::facts(&j)).unwrap_or_default().iter().any(|s| s.sel == sel && s.hdr);
        if night_on && hdr {
            view.groups.push(line_of(tr("The night light rests on this screen while it wears Paper.").to_owned()));
        }
    }
}

/// A pick on the worker. True when the key was this page's.
pub(crate) fn apply(key: &str, value: &str) -> bool {
    if !key.starts_with("filters-") {
        return false;
    }
    if key == "filters-screen" {
        *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(value.to_owned());
        return true;
    }
    let (_, picked) = screens();
    let Some(sel) = picked else {
        return true;
    };
    let level = value.parse::<u8>().ok().map(|v| v.min(100));
    GolemSettings::change(|s| {
        let c = &mut s.filters;
        match key {
            "filters-when" => c.night = if value == "hours" { Night::Hours } else { Night::Sun },
            "filters-from" => c.from = value.parse::<u8>().map_or(c.from, |h| h % 24),
            "filters-until" => c.until = value.parse::<u8>().map_or(c.until, |h| h % 24),
            _ => {
                let f = c.screens.entry(sel.clone()).or_default();
                match key {
                    "filters-day" => f.day = Kind::from_key(value).unwrap_or(f.day),
                    "filters-night" => f.night = Kind::from_key(value).unwrap_or(f.night),
                    "filters-tone" => f.paper.tone = level.unwrap_or(f.paper.tone),
                    "filters-colour" => f.paper.colour = level.unwrap_or(f.paper.colour),
                    "filters-light" => f.paper.light = level.unwrap_or(f.paper.light),
                    "filters-ink" => f.paper.ink = level.unwrap_or(f.paper.ink),
                    "filters-dark" => f.paper.dark_windows = value == "on",
                    "filters-texture" => f.paper.texture = value == "on",
                    "filters-reset" => f.paper = PaperTune::default(),
                    _ => {}
                }
                // (A screen set back to nothing at all is not kept.)
                if *f == crate::filters::ScreenFilter::default() {
                    c.screens.remove(&sel);
                }
            }
        }
        s.store();
    });
    crate::filters::assert();
    true
}

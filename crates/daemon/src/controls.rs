//! The control panel's settings beyond the screen: what each one shows when
//! its pill is opened, and what a click on one of its choices does.
//!
//! Every setting is drawn with the idiom Scale and Resolution set
//! ([`crate::panel`], 2026-10-01): a subtitle, then groups of floating choice
//! pills, the one in use lit. This module owns the other half — reading the
//! machine into a [`ControlView`] and carrying out a pick — on its own
//! thread, because most of it asks other programs (`wpctl`, `nmcli`,
//! `gsettings`…) and none of that may hold up a frame.
//!
//! The same three steps as the display settings wherever the compositor is
//! involved: change it live (`hl.config` over the control socket), save the
//! choice in `~/.config/golem/settings.json`, and have it in the generated
//! `settings.lua` so it is there after a restart ([`crate::display`]).
//!
//! A few choices belong to the UI thread (the night light's warmth, do not
//! disturb, opening a page of the gear box): [`ui_key`] names them, `App`
//! runs them itself and tells the worker only to read again.

use std::process::{Command, Stdio};
use std::sync::mpsc;

use calloop::channel::Sender;
use tracing::{debug, info, warn};

use crate::display::GolemSettings;
use crate::i18n::{fill, tr};

/// One choice of a setting.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Choice {
    pub text: String,
    /// The one in use.
    pub on: bool,
    /// What a pick of it sends back (with its group's key).
    pub value: String,
    /// A PALETTE: the colours its swatch is painted with (ground first, then
    /// its soul), drawn in place of a picture. Empty for every other choice.
    pub swatch: Vec<[u8; 3]>,
    /// A PICTURE WITH ITS WORDS UNDER IT (Max, 2026-10-18: the wallpaper box's
    /// first tile, the palette's card — "Follows your colours"): `text` is
    /// written under the preview, and the one in use is ringed.
    pub caption: bool,
    /// AN APP ON A CARD (the Colours model, 2026-10-20: the Apps section's
    /// exceptions as tiles): the app entry (`App::entries`) whose icon the
    /// tile shows, centred on a palette card's ground, `text` under it.
    pub icon: Option<usize>,
    /// A small muted line inside the tile at its foot (an app's exception:
    /// "Own colours · Light"). Only on a tile.
    pub hint: Option<String>,
}

/// A group of choices under an optional caption. A caption with no choices
/// is a line of text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Group {
    pub caption: Option<String>,
    /// What the group sets: see [`apply`].
    pub key: &'static str,
    /// A choice pill's width, in the panel's design pixels.
    pub width: f32,
    pub choices: Vec<Choice>,
    /// The choices are PICTURES (each one's `value` is its file): shown as
    /// a grid of previews, as big as the box lets them all be.
    pub tiles: bool,
    /// The choices are the stops of a SLIDER (0..=100 by `SLIDER_STEP`),
    /// drawn as a track with a knob on the lit one.
    pub slider: bool,
    /// Laid on the same row as the group before it (a slider's own
    /// [Dark][Light] pair), at its right end.
    pub beside: bool,
    /// A TEXT FIELD: its one choice shows the text (a click takes the keys).
    pub field: bool,
    /// The box's MAIN choice (the hairline language: bold words centred on
    /// the title's line).
    pub main: bool,
    /// Its choices are ACTIONS (buttons), not one-of-several (words).
    pub buttons: bool,
    /// The choices are COLOUR CELLS (their `swatch`), this many to a row:
    /// the palette editor's field and hue strip. 0 = not cells.
    pub cells: usize,
    /// A SLIDER IN A ROW (the Colours model, 2026-10-20: Lighting · Palette ·
    /// Saturation side by side): consecutive sliders with this are laid on
    /// one line, a column each, every one as two lines — its name and value
    /// over the full-width track. A `beside` group after one sits at the
    /// right end of its label line.
    pub row: bool,
    /// A SPLIT TRACK (Lighting: Dark on the left half, Light on the right):
    /// a gap at the track's middle the knob leaps across — the stop 50 is
    /// never rested on — a notch at the designed point of each half, and no
    /// fill. Drawn only for a slider.
    pub split: bool,
    /// A NOTCH on the track at this fraction of its length (the point "as
    /// made" of Palette and Saturation). Drawn only for a slider.
    pub mark: Option<f32>,
    /// ON ITS OWN LINE, CENTRED: words centred in the box (a `beside`
    /// group after them stands at the LEFT end of the same line — the Auto
    /// switch by the section tabs); a switch (`on`/`off`) as its name and
    /// the switch together, centred.
    pub centred: bool,
    /// A grid of tiles may have fewer rows a page than it would (the Apps
    /// page's few tiles, the box shrinking to them). None: as many as fit.
    pub grid_rows: Option<usize>,
    /// Nothing, as tall as a line of words: a section without a line another
    /// section has keeps the box's height (tabs of one box are the size of
    /// the tallest, as macOS's and Windows' tab views are).
    pub spacer: bool,
    /// A CENTRED LINE THAT HUGS what is beside it: the switches stand just
    /// left of the words and the whole is centred (the chosen app's
    /// `Colours ●  Dark · Light · Follow`), not at the box's left edge.
    pub hug: bool,
    /// A WORD ROW (the Launcher page, 2026-10-20): its caption as the row's
    /// name at the left, its words at the right end of the same line — the
    /// way a switch row stands. (Each word is lit by its own `on`: several
    /// may be, as the Other monitors are.)
    pub labelled: bool,
    /// THE SCREENS, DRAWN (the Monitors page, 2026-10-21): boxes to arrange
    /// by dragging and pick by a click — the group's choices are the
    /// screens' picks, then the picked one's two turning corners.
    pub screens: Vec<ScreenShape>,
    /// THE EQUALIZER'S CURVE (Controls → Equalizer, `eq_page.rs`): drawn
    /// and moved by the panel; the group's choices are its bands.
    pub eq: Option<Box<crate::eq::Curve>>,
    /// PROSE (Ask Golem's answer, `ai_page.rs`): the caption as paragraphs to
    /// read — at the left, wrapped to the box, in full ink.
    pub prose: bool,
}

/// One screen in the Monitors page's drawing (`monitors_page.rs`): its box
/// in logical px (as arranged on the page), its turn, and what stands on it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScreenShape {
    /// What it is known by (`Monitor::selector`).
    pub sel: String,
    /// Its name in the drawing.
    pub short: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Quarter turns clockwise, in degrees.
    pub rot: u16,
    /// The Options bar and the dock are on it (a mark each).
    pub bar: bool,
    pub dock: bool,
    pub picked: bool,
    /// The screens show one picture (Mirror): drawn one over the other.
    pub mirrored: bool,
    /// Kept apart (Isolated): its sides stick a gap away, not touching.
    pub isolated: bool,
}

/// THE PALETTE EDITOR (Max, 2026-10-16; the mockup's "+" tile): six places
/// — Accent, Ground, Panels, Web, Text, Detail — each given a colour from a
/// field of the hue chosen on the strip under it. Saved as the owner's own.
#[derive(Debug, Clone)]
pub(crate) struct Editor {
    pub soul: [[u8; 3]; 6],
    /// The place being given its colour.
    pub cur: usize,
    /// The hue of the field, in degrees.
    pub hue: f32,
    /// Its name (empty: "My palette N" at Save).
    pub name: String,
    /// The owner's palette being changed (its id), or a new one.
    pub editing: Option<String>,
    /// Changed since it was opened or saved.
    pub dirty: bool,
    /// Asked once whether to leave it unsaved (the foot says so).
    pub armed: bool,
}

/// What a pick in the editor came to.
pub(crate) enum EditorDone {
    Nothing,
    /// Saved: the palette to put in use.
    Saved(String),
    /// Sent to the Bin, and whether it was the one in use.
    Binned { name: String, in_use: bool },
}

/// THE FIELD BEING TYPED IN (Colours: the editor's colour and name, the
/// apps list's search): its key and its text. One at a time.
pub(crate) static TYPING: std::sync::Mutex<Option<(&'static str, String)>> = std::sync::Mutex::new(None);

/// The search of the apps list (kept while the list is up).
pub(crate) static APPS_FIND: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// The field of `key`: its text (the one being typed, with a caret, when it
/// is this one), else `shown`, else `hint`.
fn field(key: &'static str, shown: &str, hint: &str, width: f32) -> Group {
    let typing = TYPING.lock().ok().and_then(|t| t.clone()).filter(|(k, _)| *k == key);
    let on = typing.is_some();
    let text = match typing {
        // (A password is typed as dots.)
        Some((k, t)) if k.starts_with("account-") => format!("{}▏", "•".repeat(t.chars().count())),
        Some((_, t)) => format!("{t}▏"),
        None if !shown.is_empty() => shown.to_owned(),
        None => hint.to_owned(),
    };
    Group { field: true, ..group(None, key, width, vec![choice(text, on, "__focus")]) }
}

/// [`field`], for the pages built in their own modules.
pub(crate) fn field_of(key: &'static str, shown: &str, hint: &str, width: f32) -> Group {
    field(key, shown, hint, width)
}

/// The keys a field can be, and the text it starts with when clicked.
pub(crate) fn field_start(key: &str) -> Option<(&'static str, String)> {
    match key {
        // (Empty: a colour is typed whole, not added to the one there.)
        "colors-edit-hex" => EDITOR.lock().ok()?.as_ref().map(|_| ("colors-edit-hex", String::new())),
        "colors-edit-name" => Some(("colors-edit-name", EDITOR.lock().ok()?.as_ref()?.name.clone())),
        "colors-apps-find" => Some(("colors-apps-find", APPS_FIND.lock().ok()?.clone())),
        // (The Printers page's address: typed afresh each time.)
        "printers-add" => Some(("printers-add", String::new())),
        k if k.starts_with("account-") => crate::account_page::field_start(k),
        _ => None,
    }
}

/// What typed text does: live for the search, at Enter (`done`) for the rest.
pub(crate) fn field_typed(key: &str, text: &str, done: bool) {
    match key {
        "colors-apps-find" => {
            if let Ok(mut f) = APPS_FIND.lock() {
                *f = text.to_owned();
            }
        }
        "colors-edit-hex" if done => {
            let t = text.trim().trim_start_matches('#');
            let full = if t.len() == 3 { t.chars().flat_map(|c| [c, c]).collect::<String>() } else { t.to_owned() };
            if let (Ok(mut g), Some(c)) = (EDITOR.lock(), crate::palette::parse_hex(&format!("#{full}"))) {
                if let Some(e) = g.as_mut() {
                    e.dirty |= e.soul[e.cur] != c;
                    e.armed = false;
                    e.soul[e.cur] = c;
                    e.hue = crate::palette::tint::lch(c).2;
                }
            }
        }
        "printers-add" if done => crate::printers_page::add_typed(text),
        k if k.starts_with("account-") && done => crate::account_page::field_typed(k, text),
        "colors-edit-name" if done => {
            if let Ok(mut g) = EDITOR.lock() {
                if let Some(e) = g.as_mut() {
                    let name: String = text.trim().chars().take(40).collect();
                    e.dirty |= e.name != name;
                    e.armed = false;
                    e.name = name;
                }
            }
        }
        _ => {}
    }
}

/// A click elsewhere (Save, a colour, the other field, another tab) ends
/// the editor's field being typed in, KEEPING what was typed as Enter does
/// (a name typed then Save was saved as "My palette N"). True when it kept
/// something.
pub(crate) fn typing_commit() -> bool {
    let typed = TYPING.lock().ok().and_then(|mut t| t.take());
    match typed {
        Some((key @ ("colors-edit-hex" | "colors-edit-name"), text)) => {
            field_typed(key, &text, true);
            true
        }
        Some((key, text)) if key.starts_with("account-") => {
            field_typed(key, &text, true);
            true
        }
        _ => false,
    }
}

pub(crate) static EDITOR: std::sync::Mutex<Option<Editor>> = std::sync::Mutex::new(None);

/// The editor's field: chroma across, lightness down.
const FIELD_COLS: usize = 18;
const FIELD_ROWS: usize = 6;
const HUES: usize = 24;

fn field_colour(col: usize, row: usize, hue: f32) -> [u8; 3] {
    let c = 0.22 * col as f32 / (FIELD_COLS - 1) as f32;
    let l = 0.96 - 0.84 * row as f32 / (FIELD_ROWS - 1) as f32;
    crate::palette::tint::from_lch(l, c, hue)
}

/// Open the editor on a new palette, the one in use as its start.
pub(crate) fn editor_open() {
    if let Ok(mut g) = EDITOR.lock() {
        *g = Some(editor_new());
    }
}

/// A new palette, the six of the one in use as its start.
fn editor_new() -> Editor {
    let id = crate::palette::choice().palette_id().to_owned();
    let soul = crate::palette::all()
        .into_iter()
        .find(|p| p.id == id)
        .map(|p| {
            // Its six in the editor's places: accent, ground, panels, web, text, detail.
            [p.dark[p.accent], p.dark[1], p.dark[2], p.dark[1], p.dark[5], p.dark[3]]
        })
        .unwrap_or([[0xff, 0xbe, 0x98], [0x1d, 0x20, 0x26], [0x2a, 0x2e, 0x36], [0x1d, 0x20, 0x26], [0xe6, 0xe6, 0xe0], [0x44, 0x48, 0x50]]);
    let hue = crate::palette::tint::lch(soul[0]).2;
    Editor { soul, cur: 0, hue, name: String::new(), editing: None, dirty: false, armed: false }
}

/// One of the owner's own palettes, as the six they gave it and its name.
fn editor_of(id: &str) -> Option<Editor> {
    let p = crate::palette::all().into_iter().find(|p| p.id == id && p.family == "own")?;
    let soul: [[u8; 3]; 6] = p.soul.clone().try_into().unwrap_or([p.dark[p.accent], p.dark[1], p.dark[2], p.dark[1], p.dark[5], p.dark[3]]);
    let hue = crate::palette::tint::lch(soul[0]).2;
    Some(Editor { soul, cur: 0, hue, name: p.name, editing: Some(p.id), dirty: false, armed: false })
}

/// Whether the box may go now: a palette being made with changes not
/// saved asks once — its foot says what once more does (the gear's way:
/// what cannot be undone is asked once) — and goes at the second.
pub(crate) fn editor_may_leave() -> bool {
    let Ok(mut g) = EDITOR.lock() else { return true };
    match g.as_mut() {
        Some(e) if e.dirty && !e.armed => {
            e.armed = true;
            false
        }
        _ => true,
    }
}

/// The box's last line: how it closes, or what once more does now.
pub(crate) fn closing_hint() -> &'static str {
    if EDITOR.lock().is_ok_and(|g| g.as_ref().is_some_and(|e| e.armed)) {
        tr("Not saved — once more leaves it without saving.")
    } else {
        tr("Esc or a click on the empty space closes")
    }
}

/// The owner's own palettes: (id, name), as the grid shows them.
fn own_palettes() -> Vec<(String, String)> {
    crate::palette::all().into_iter().filter(|p| p.family == "own").map(|p| (p.id, p.name)).collect()
}

/// The palette the editor holds now (for its live preview).
pub(crate) fn editor_draft() -> Option<crate::palette::Palette> {
    let e = EDITOR.lock().ok()?.clone()?;
    Some(crate::palette_gen::direct(crate::palette::DRAFT_ID, tr("New palette"), crate::palette_gen::with_web_ground(e.soul)))
}

/// A pick in the editor (`key`, `value`): Save makes the palette (or
/// changes the owner's own) and hands its id back; the Bin sends theirs away.
pub(crate) fn editor_pick(key: &str, value: &str) -> EditorDone {
    let Ok(mut g) = EDITOR.lock() else { return EditorDone::Nothing };
    // (Anything else done in it takes the question back.)
    if key != "colors-edit-which" {
        if let Some(e) = g.as_mut() {
            e.armed = false;
        }
    }
    match key {
        // A new palette, or one of the owner's to change (the row at the top).
        "colors-edit-which" => {
            // (Changes not saved: asked once, as when the box goes.)
            if let Some(e) = g.as_mut().filter(|e| e.dirty && !e.armed) {
                e.armed = true;
                return EditorDone::Nothing;
            }
            if let Some(e) = if value == "new" { Some(editor_new()) } else { editor_of(value) } {
                *g = Some(e);
            }
        }
        "colors-edit-role" => {
            if let (Some(e), Ok(i)) = (g.as_mut(), value.parse::<usize>()) {
                e.cur = i.min(5);
                e.hue = crate::palette::tint::lch(e.soul[e.cur]).2;
            }
        }
        "colors-edit-hue" => {
            if let (Some(e), Ok(h)) = (g.as_mut(), value.parse::<f32>()) {
                e.hue = h;
            }
        }
        "colors-edit-colour" => {
            if let (Some(e), Some(c)) = (g.as_mut(), crate::palette::parse_hex(value)) {
                e.dirty |= e.soul[e.cur] != c;
                e.armed = false;
                e.soul[e.cur] = c;
            }
        }
        "colors-edit" => match value {
            "save" => {
                if let Some(e) = g.take() {
                    // The owner's own palette keeps its id (a name typed renames it).
                    let n = (1..100).find(|n| !crate::palette::all().iter().any(|p| p.id == format!("mine-{n}"))).unwrap_or(1);
                    let id = e.editing.clone().unwrap_or_else(|| format!("mine-{n}"));
                    let was = e.editing.as_deref().and_then(|id| own_palettes().into_iter().find(|(o, _)| o == id)).map(|(_, name)| name);
                    let name = match (e.name.trim(), was) {
                        ("", Some(was)) => was,
                        ("", None) => crate::i18n::fill(tr("My palette {n}"), &[("n", &n.to_string())]),
                        (typed, _) => typed.to_owned(),
                    };
                    let p = crate::palette_gen::direct(&id, &name, crate::palette_gen::with_web_ground(e.soul));
                    if crate::palette::save_own(&p).is_ok() {
                        return EditorDone::Saved(id);
                    }
                }
            }
            "bin" => {
                if let Some(id) = g.as_ref().and_then(|e| e.editing.clone()) {
                    let name = own_palettes().into_iter().find(|(o, _)| *o == id).map_or_else(|| id.clone(), |(_, name)| name);
                    if crate::palette::bin_own(&id).is_ok() {
                        *g = None;
                        let in_use = crate::palette::choice().palette_id() == id;
                        return EditorDone::Binned { name, in_use };
                    }
                }
            }
            _ => *g = None,
        },
        _ => {}
    }
    EditorDone::Nothing
}

/// What an open setting shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ControlView {
    pub label: &'static str,
    pub subtitle: String,
    pub groups: Vec<Group>,
}

/// The worker's own door, for a thread of its that finishes later (the
/// wallpaper's): what it has to save goes back through the worker, which
/// is the one that writes the settings — two threads writing the file each
/// from its own reading of it would drop one another's change.
static TO_WORKER: std::sync::OnceLock<std::sync::Mutex<mpsc::Sender<ControlCommand>>> = std::sync::OnceLock::new();

/// The wallpaper picked and not yet up and saved: the box shows IT as the
/// one in use meanwhile (the worker reads the setting again right after a
/// pick, when the file still names the old one — the mark went back to the
/// old tile and stayed there until the box was opened again).
static WALLPAPER_WANT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// One wallpaper is put up at a time — a pick's or the start's: two
/// hand-overs at once would each leave a player up.
static WALLPAPER_ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// What the UI thread knows that the worker cannot ask anyone for.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct UiFacts {
    /// Do not disturb is on.
    pub dnd: bool,
    /// The screen's warmth in kelvin (6500 = the night light off).
    pub night_k: u32,
    /// The update line the gear box shows ("Up to date"…).
    pub updates: String,
    /// The gear box has these pages on this machine.
    pub has_bt: bool,
    pub has_battery: bool,
    /// The apps in the grid, most used first: (desktop id, name, the app
    /// entry — its icon on the Apps page's cards).
    pub apps: Vec<(String, String, usize)>,
    /// Every app of the grid, most used first, for Startup apps' cards (the
    /// Colours list leaves out what no colour reaches: Discord, Slack,
    /// Spotify, Steam… — the apps people start at sign-in).
    pub startup_apps: Vec<(String, String, usize)>,
    /// The apps that have sent notifications (key, name), for the quiet list.
    pub notif_apps: Vec<(String, String)>,
    /// The game with the screen now, and whether it has the boost (the Games
    /// page says it: `boost.rs`).
    pub game: Option<(String, bool)>,
}

/// The Colours page shows its APPS LIST (the "+" beside Apps) instead.
pub(crate) static APPS_LIST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How many apps the list shows (the most used): the panel does not scroll.
const APPS_SHOWN: usize = 36;

/// THE COLOURS BOX'S PLACE (the Colours model, 2026-10-20): the tab under the
/// cards (0 Colours, 1 Backgrounds), the section of the Colours tab (an index
/// of [`SECTIONS`]), and on the Apps page the app chosen (its desktop id). A
/// box opened afresh starts on Colours, Shell (`panel.rs` `control_due`).
pub(crate) static COLOURS_TAB: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The tab the Colours box opens on (0 Colours, 1 Wallpaper): what asked
/// for it (`start_tab_for`).
pub(crate) static COLOURS_START: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// THE WALLPAPER'S BOX IS THE COLOURS BOX on its Wallpaper tab (Max,
/// 2026-10-21: "change the background tab name for Wallpaper, and make it
/// the befault walpaper box"): the box a setting opens in.
pub(crate) fn box_of(label: &'static str) -> &'static str {
    if label == "Wallpaper" {
        "Colours"
    } else {
        label
    }
}

/// The Colours box opens on the tab `label` asked for: Wallpaper's, or Colours.
pub(crate) fn start_tab_for(label: &str) {
    COLOURS_START.store(u8::from(label == "Wallpaper"), std::sync::atomic::Ordering::Relaxed);
}
pub(crate) static COLOURS_SECTION: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub(crate) static APP_CHOSEN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The Colours tab's sections: the surface, its name, and what it reaches.
/// (Shell first: it is the one the box itself wears — Max, 2026-10-20.)
const SECTIONS: [(crate::palette::Surface, &str, &str); 4] = [
    (crate::palette::Surface::Shell, "Shell", "The colours on the bar, the dock and these boxes."),
    (crate::palette::Surface::Apps, "Apps", "The colours on your apps' windows."),
    (crate::palette::Surface::Icons, "Icons", "The colours on the icons."),
    (crate::palette::Surface::Web, "Web", "The colours on websites in Seam."),
];

/// A surface's three keys: its Lighting (the one line), its Palette, its Saturation.
fn colour_keys(s: crate::palette::Surface) -> (&'static str, &'static str, &'static str) {
    use crate::palette::Surface;
    match s {
        Surface::Shell => ("colors-shell-line", "colors-shell", "colors-shell-sat"),
        Surface::Apps => ("colors-apps-line", "colors-apps", "colors-apps-sat"),
        Surface::Icons => ("colors-icons-line", "colors-icons", "colors-icons-sat"),
        Surface::Web => ("colors-web-line", "colors-web", "colors-web-sat"),
        Surface::Wall => ("colors-wall-line", "colors-wallpaper", "colors-wall-sat"),
    }
}

/// A Lighting's words: its look alone at the point as designed, else how
/// far off it, signed ("Dark −20", "Light +15").
fn light_text(dark: bool, light: u8) -> String {
    let look = if dark { tr("Dark") } else { tr("Light") };
    match i16::from(light) - 50 {
        0 => look.to_owned(),
        d if d > 0 => format!("{look} +{d}"),
        d => format!("{look} −{}", -d),
    }
}

/// A Palette slider's words: never "Off" — 0% is the makers' own colours,
/// one end of the line like any other (Max, 2026-10-20).
fn palette_text(level: u8) -> String {
    match level {
        MADE => tr("as made").to_owned(),
        100 => tr("full colour").to_owned(),
        n => format!("{n}%"),
    }
}

/// A Saturation's words: grey, as made, vivid, or its number.
fn sat_text(sat: u8) -> String {
    match sat {
        0 => tr("Grey").to_owned(),
        MADE => tr("as made").to_owned(),
        100 => tr("Vivid").to_owned(),
        n => format!("{n}%"),
    }
}

/// A surface's three sliders, in a row: Lighting (with Ambient's switch
/// beside it — not there at all while Ambient has the light), Palette,
/// Saturation.
fn colour_row(groups: &mut Vec<Group>, picked: &crate::palette::ColorChoice, s: crate::palette::Surface) {
    let lv = picked.levels_now(s);
    let (line_key, tint_key, sat_key) = colour_keys(s);
    let wall = s == crate::palette::Surface::Wall;
    if !picked.ambient_of(s) {
        let at = crate::palette::line_of(lv.dark, lv.light);
        groups.push(Group { row: true, split: true, caption: Some(format!("{} · {}", tr("Lighting"), light_text(lv.dark, lv.light))), ..slider(line_key, at) });
        groups.push(Group { beside: true, ..on_off(Some("Ambient"), if wall { "colors-wall-ambient" } else { "colors-ambient" }, false) });
    }
    // (The palette as made sits in the middle; a wallpaper's starts at 0, a picture as it is.)
    let tint = lv.tint.unwrap_or(MADE);
    groups.push(Group { row: true, mark: (!wall).then_some(0.5), caption: Some(format!("{} · {}", tr("Palette"), palette_text(tint))), ..slider(tint_key, tint) });
    groups.push(Group { row: true, mark: Some(0.5), caption: Some(format!("{} · {}", tr("Saturation"), sat_text(lv.sat))), ..slider(sat_key, lv.sat) });
    // THE TRANSPARENCY (Max, 2026-10-27, the mockup's board A): a fourth slider,
    // Solid … nearly invisible; in the Icons section it is the DOCK's icons —
    // so it says so (the desktop's and the boxes' icons go with the Shell).
    if !wall {
        let (key, name) = clear_key(s);
        let (v, made) = (picked.clear_of(s), crate::palette::clear_made(s));
        groups.push(Group {
            row: true,
            mark: (made > 0).then_some(f32::from(made) / 100.0),
            caption: Some(format!("{} · {}", tr(name), clear_text(v, made))),
            ..slider(key, v)
        });
    }
}

/// A section's Transparency slider: its key and its name.
fn clear_key(s: crate::palette::Surface) -> (&'static str, &'static str) {
    use crate::palette::Surface;
    match s {
        Surface::Shell => ("colors-shell-clear", "Transparency"),
        Surface::Apps => ("colors-apps-clear", "Transparency"),
        Surface::Web => ("colors-web-clear", "Transparency"),
        _ => ("colors-icons-clear", "Dock icons"),
    }
}

/// What a Transparency reads, as Saturation does: as made, its two ends by
/// name, else where the slider stands.
fn clear_text(v: u8, made: u8) -> String {
    match v {
        v if v == made => tr("as made").to_owned(),
        0 => tr("Solid").to_owned(),
        100 => tr("Nearly invisible").to_owned(),
        v => format!("{v}%"),
    }
}

/// The palettes as cards: Dynamic first, Standard's own, every palette, and
/// "+" to make one.
fn palette_cards(groups: &mut Vec<Group>, picked: &crate::palette::ColorChoice) {
    // (The cards sit in the shell: they wear its look.)
    let card_dark = picked.levels_now(crate::palette::Surface::Shell).dark;
    let choices = palette_choices(picked.palette_id(), card_dark, crate::palette::all());
    // Each card as a picture (drawn once, here on the worker).
    crate::palette_card::wheel(card_dark);
    for c in &choices {
        if !c.swatch.is_empty() {
            crate::palette_card::ensure(&c.swatch);
        }
    }
    groups.push(Group { tiles: true, ..group(None, "colors-palette", 110.0, choices) });
}

/// The cards' choices, in order: Dynamic, `palettes`, "+". (Standard's own
/// eight-colour palette had a card of its own here until it was erased,
/// 2026-12-13; the default, Morandi, is in the curated box.)
fn palette_choices(now: &str, card_dark: bool, palettes: Vec<crate::palette::Palette>) -> Vec<Choice> {
    let mut choices = vec![Choice { swatch: Vec::new(), ..choice(tr("Dynamic"), now == crate::palette::DYNAMIC_ID, crate::palette::DYNAMIC_ID) }];
    choices.extend(palettes.into_iter().map(|p| {
        let swatch = crate::palette::swatch(&p, card_dark);
        Choice { swatch, ..choice(p.name.clone(), p.id == now, p.id.clone()) }
    }));
    // The "+" tile at the end: make one's own.
    choices.push(choice("+", false, "new"));
    choices
}

/// The wallpapers as cards (the Backgrounds tab: the Wallpaper page's own
/// tiles, in the cards' grid): the palette's own first, then the pictures.
fn wall_cards(groups: &mut Vec<Group>) {
    let found = pictures();
    if wallpaper_tool().is_none() {
        groups.push(line(tr("This computer cannot change its wallpaper yet.").to_owned()));
        return;
    }
    let want = WALLPAPER_WANT.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let settings = GolemSettings::load();
    let following = want.as_deref().map_or(settings.wallpaper_follows, crate::wall_follow::is_wall);
    let now = want.or(settings.wallpaper);
    let mut choices: Vec<Choice> = follow_tile(following).into_iter().collect();
    choices.extend(found.iter().take(MAX_PICTURES).map(|p| {
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let path = p.to_string_lossy().into_owned();
        choice(short(&name.replace(['-', '_'], " "), 18), now.as_deref() == Some(path.as_str()), path)
    }));
    if choices.is_empty() {
        groups.push(line(tr("Put pictures in Pictures/Wallpapers to choose one here.").to_owned()));
    } else {
        groups.push(Group { tiles: true, grid_rows: Some(4), ..group(None, "wallpaper", 170.0, choices) });
    }
}

/// What an app does that the Apps section does not, for its card's foot.
fn app_exception(picked: &crate::palette::ColorChoice, id: &str) -> Option<String> {
    let own = picked.skip.iter().any(|s| s == id).then(|| tr("Own colours"));
    let look = match picked.app_look.get(id).map(String::as_str) {
        Some("dark") => Some(tr("Dark")),
        Some("light") => Some(tr("Light")),
        _ => None,
    };
    let words: Vec<&str> = own.into_iter().chain(look).collect();
    (!words.is_empty()).then(|| words.join(" · "))
}


#[derive(Debug)]
pub(crate) enum ControlCommand {
    /// Read the setting `label` and send its view.
    Read(&'static str, UiFacts),
    /// Carry out a pick, then read the setting again.
    Set { label: &'static str, key: &'static str, value: String, ui: UiFacts },
}

#[derive(Debug)]
pub(crate) enum ControlEvent {
    View(ControlView),
    /// The shell's language changed: load its strings again.
    Language,
    /// The time zone changed: the shell's own clocks follow.
    Zone(String),
}

pub(crate) struct ControlsHandle {
    tx: mpsc::Sender<ControlCommand>,
}

impl ControlsHandle {
    pub(crate) fn send(&self, cmd: ControlCommand) {
        if let Err(e) = self.tx.send(cmd) {
            warn!("controls: worker gone, dropping command: {e}");
        }
    }
}

/// Start the worker. It sleeps until asked: nothing is polled.
pub(crate) fn spawn(events: Sender<ControlEvent>) -> ControlsHandle {
    let (tx, rx) = mpsc::channel::<ControlCommand>();
    let _ = TO_WORKER.set(std::sync::Mutex::new(tx.clone()));
    let spawned = std::thread::Builder::new().name("controls".into()).spawn(move || {
        let mut zone = ZonePick::default();
        while let Ok(cmd) = rx.recv() {
            let (label, ui) = match cmd {
                ControlCommand::Read(label, ui) => (label, ui),
                ControlCommand::Set { label, key, value, ui } => {
                    let told = match apply(key, &value, &mut zone) {
                        Applied::Done => Ok(()),
                        Applied::Language => events.send(ControlEvent::Language),
                        Applied::Zone(z) => events.send(ControlEvent::Zone(z)),
                    };
                    if told.is_err() {
                        break;
                    }
                    (label, ui)
                }
            };
            if events.send(ControlEvent::View(read(label, &ui, &mut zone))).is_err() {
                break;
            }
        }
    });
    if let Err(e) = spawned {
        warn!("controls: no worker thread ({e}); the settings stay empty");
    }
    ControlsHandle { tx }
}

/// Read `label` again from a thread of a page's own that finished later (a
/// printer's ink, a printer added): through the worker, as after a pick. The
/// view goes to the page only if it is still open.
pub(crate) fn read_again(label: &'static str) {
    if let Some(tx) = TO_WORKER.get().and_then(|m| m.lock().ok()) {
        let _ = tx.send(ControlCommand::Read(label, UiFacts::default()));
    }
}

/// The settings this module gives real content. (Scale and Resolution are
/// [`crate::display`]'s.)
pub(crate) fn is_control(label: &str) -> bool {
    matches!(
        label,
        "Wi-Fi"
            | "Bluetooth"
            | "Sound output"
            | "Volume"
            | "Equalizer"
            | "Microphone"
            | "Brightness"
            | "Night light"
            | "Notifications"
            | "Keyboard layout"
            | "Power mode"
            | "Touchpad speed"
            | "Natural scrolling"
            | "Updates"
            | "About StandardOS"
            | "Battery"
            | "Privacy"
            | "Time zone"
            | "Language"
            | "Default apps"
            | "Wallpaper"
            | "Colours"
            | "Tiles"
            | "Launcher"
            | "Monitors"
            | "Printers"
            | "Shortcuts"
            | "Screenshots"
            | "Filters"
            | "Games"
            | "AI"
            | "Rounded corners"
            | "Your account"
            | "Touchpad"
            | "Mouse"
            | "Accessibility"
            | "Startup apps"
            | "Lock screen"
            | "Sleep"
            | "VPN"
    )
}

/// The keys `App` carries out itself (see the module docs).
pub(crate) fn ui_key(key: &str) -> bool {
    // (Every key of the Colours box is the UI thread's: the palette is applied there.)
    key.starts_with("colors-")
        || crate::corners::is_key(key)
        || crate::games_page::is_key(key)
        || key.starts_with("launcher-")
        || key.starts_with("monitors-")
        || key.starts_with("idle-")
        || matches!(key, "printers-add" | "printers-scan-app")
        || matches!(key, "access-text" | "access-motion" | "access-reader-install" | "startup-add" | "notif-app" | "account-fields")
        || matches!(key, "access-transparency" | "access-contrast" | "tiles-dim")
        || matches!(key, "night-auto" | "notif-hours" | "notif-hours-from" | "notif-hours-to")
        || matches!(
        key,
        "open" | "night" | "dnd" | "restart" | "colors-wallpaper" | "colors-lighting" | "colors-lighting-auto" | "colors-lighting-veil" | "colors-edit-text" | "colors-edit-hex" | "colors-edit-name" | "colors-apps-find" | "colors-edit" | "colors-edit-role" | "colors-edit-colour" | "colors-edit-hue" | "colors-apps-list" | "colors-skip" | "colors-apps" | "colors-palette" | "colors-web" | "colors-icons"
            | "colors-apps-look" | "colors-web-look" | "colors-icons-look" | "colors-shell" | "colors-shell-look"
    )
}

// ---------------------------------------------------------------- helpers

/// The longest a program asked for a reading or a change may take. One that
/// hangs (a bus that never answers) is ended: the worker must come back.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(4);

/// Run a program to its end, or end it at [`PATIENCE`]. `None`: it is not
/// there, was ended, or failed.
fn finish(cmd: Command, keep_output: bool) -> Option<String> {
    finish_within(cmd, keep_output, PATIENCE)
}

/// [`finish`] with a patience of its own, for the few programs whose work
/// is long by nature.
pub(crate) fn finish_within(mut cmd: Command, keep_output: bool, patience: std::time::Duration) -> Option<String> {
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    cmd.stdout(if keep_output { Stdio::piped() } else { Stdio::null() });
    let mut child = cmd.spawn().ok()?;
    // The output is read on its own thread: a full pipe would stop the
    // program before it could end.
    let reader = child.stdout.take().map(|mut o| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut text = String::new();
            let _ = o.read_to_string(&mut text);
            text
        })
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if start.elapsed() < patience => std::thread::sleep(std::time::Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let text = reader.and_then(|r| r.join().ok()).unwrap_or_default();
    match status {
        Some(st) if st.success() => Some(text),
        Some(st) => {
            debug!("controls: a program ended {st}");
            None
        }
        None => {
            warn!("controls: a program did not answer in {patience:?}; ended");
            None
        }
    }
}

/// A program's standard output, or `None` when it is missing or failed.
fn out(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    finish(cmd, true)
}

/// [`out`] in the C locale, for an answer that is READ, not shown: nmcli says
/// "sí:HOLA" for "yes:HOLA" in Spanish (the ASUS, 2026-12-16).
fn out_c(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args).env("LC_ALL", "C.UTF-8").env_remove("LANGUAGE");
    finish(cmd, true)
}

/// Run a program for its effect.
fn run(program: &str, args: &[&str]) -> bool {
    let mut cmd = Command::new(program);
    cmd.args(args);
    let ok = finish(cmd, false).is_some();
    if !ok {
        debug!("controls: {program} {args:?} did not succeed");
    }
    ok
}

fn choice(text: impl Into<String>, on: bool, value: impl Into<String>) -> Choice {
    Choice { text: text.into(), on, value: value.into(), swatch: Vec::new(), caption: false, icon: None, hint: None }
}

/// [`choice`], [`out`], [`run`] and a dconf write, for the pages built in
/// their own modules.
pub(crate) fn choice_of(text: impl Into<String>, on: bool, value: impl Into<String>) -> Choice {
    choice(text, on, value)
}

pub(crate) fn out_of(program: &str, args: &[&str]) -> Option<String> {
    out(program, args)
}

pub(crate) fn run_of(program: &str, args: &[&str]) -> bool {
    run(program, args)
}

/// A dconf key for the apps (Golem's session has no GSettings schemas on
/// its path: `dconf` it is, the value as GVariant text).
pub(crate) fn dconf_write(key: &str, value: &str) -> bool {
    run("dconf", &["write", key, value])
}

fn group(caption: Option<&'static str>, key: &'static str, width: f32, choices: Vec<Choice>) -> Group {
    // A pill is as wide as its group's longest word needs: the widths given
    // are for the English, and another language's words run longer.
    let longest = choices.iter().map(|c| c.text.chars().count()).max().unwrap_or(0) as f32;
    let width = width.max(longest * LETTER + 2.0 * PILL_AIR).min(WIDEST_PILL);
    Group { caption: caption.map(|c| tr(c).to_owned()), key, width, choices, tiles: false, slider: false, beside: false, cells: 0, field: false, main: false, buttons: false, row: false, split: false, mark: None, centred: false, grid_rows: None, spacer: false, hug: false, labelled: false, screens: Vec::new(), eq: None, prose: false }
}

/// [`group`], for the pages built in their own modules.
pub(crate) fn group_of(caption: Option<&'static str>, key: &'static str, choices: Vec<Choice>) -> Group {
    group(caption, key, 0.0, choices)
}

/// [`line`] and [`on_off`], likewise.
pub(crate) fn line_of(text: String) -> Group {
    line(text)
}

pub(crate) fn on_off_of(caption: Option<&'static str>, key: &'static str, on: bool) -> Group {
    on_off(caption, key, on)
}

/// A letter of a choice pill's text, on average, and the air at each end,
/// in the panel's design pixels; and the widest a pill may grow.
const LETTER: f32 = 8.4;
const PILL_AIR: f32 = 16.0;
const WIDEST_PILL: f32 = 260.0;

/// A line of text.
fn line(text: String) -> Group {
    Group { caption: Some(text), key: "", width: 0.0, choices: Vec::new(), tiles: false, slider: false, beside: false, cells: 0, field: false, main: false, buttons: false, row: false, split: false, mark: None, centred: false, grid_rows: None, spacer: false, hug: false, labelled: false, screens: Vec::new(), eq: None, prose: false }
}

/// A slider's stops, and where the palette AS MADE sits on it.
pub(crate) const SLIDER_STEP: u8 = 5;
const MADE: u8 = 50;

/// A slider from 0 to 100, the stop nearest `level` lit.
fn slider(key: &'static str, level: u8) -> Group {
    let lit = (level + SLIDER_STEP / 2) / SLIDER_STEP;
    let choices = (0..=100 / SLIDER_STEP).map(|i| choice(String::new(), i == lit, (i * SLIDER_STEP).to_string())).collect();
    Group { slider: true, ..group(None, key, 0.0, choices) }
}

/// [`slider`], for the pages built in their own modules.
pub(crate) fn slider_of(key: &'static str, level: u8) -> Group {
    slider(key, level)
}

/// What a slider's level is called: Off, as made, full, or its number.
#[allow(dead_code)] // (the old box's; the ctl and tests still read it)
fn level_text(level: u8) -> String {
    match level {
        0 => tr("Off").to_owned(),
        MADE => tr("as made").to_owned(),
        100 => tr("full colour").to_owned(),
        n => format!("{n}%"),
    }
}

/// [Dark][Light], with the values each sends.
#[allow(dead_code)] // (the old box's; the ctl and tests still read it)
fn look_pair(caption: Option<&'static str>, key: &'static str, dark: bool, dark_value: &'static str, light_value: &'static str) -> Group {
    group(caption, key, 84.0, vec![choice(tr("Dark"), dark, dark_value), choice(tr("Light"), !dark, light_value)])
}

/// On / Off.
fn on_off(caption: Option<&'static str>, key: &'static str, on: bool) -> Group {
    group(caption, key, 96.0, vec![choice(tr("On"), on, "on"), choice(tr("Off"), !on, "off")])
}

/// The stop of `stops` nearest `value`.
fn nearest(stops: &[f64], value: f64) -> usize {
    stops
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - value).abs().total_cmp(&(b.1 - value).abs()))
        .map_or(0, |(i, _)| i)
}

// ------------------------------------------------------------------ sound

/// A sound device PipeWire knows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SoundNode {
    pub id: u64,
    pub name: String,
    pub description: String,
}

/// The devices of one class (`Audio/Sink`, `Audio/Source`) in a `pw-dump`,
/// and the name of the default one.
pub(crate) fn parse_sound(dump: &serde_json::Value, class: &str) -> (Vec<SoundNode>, Option<String>) {
    let Some(objects) = dump.as_array() else {
        return (Vec::new(), None);
    };
    let mut found = Vec::new();
    let mut default = None;
    let key = if class == "Audio/Sink" { "default.audio.sink" } else { "default.audio.source" };
    for o in objects {
        let ty = o["type"].as_str().unwrap_or_default();
        if ty.ends_with("Node") {
            let props = &o["info"]["props"];
            if props["media.class"].as_str() != Some(class) {
                continue;
            }
            let Some(id) = o["id"].as_u64() else { continue };
            let name = props["node.name"].as_str().unwrap_or_default().to_owned();
            let description = props["node.description"]
                .as_str()
                .or_else(|| props["node.nick"].as_str())
                .unwrap_or(&name)
                .to_owned();
            found.push((id, name, description, options_engine::sound_kind::facts(objects, o)));
        } else if ty.ends_with("Metadata") && o["props"]["metadata.name"].as_str() == Some("default") {
            for m in o["metadata"].as_array().into_iter().flatten() {
                if m["key"].as_str() == Some(key) {
                    default = m["value"]["name"].as_str().map(str::to_owned);
                }
            }
        }
    }
    // Said as people say them ("This computer's speakers"), and a screen
    // output with no screen left out (the one in use stays) — sound_names.rs.
    let screens = found.iter().filter(|(_, _, _, f)| f.kind == "screen" && f.plugged).count();
    let mut nodes: Vec<SoundNode> = found
        .into_iter()
        .filter(|(_, name, _, f)| f.plugged || default.as_deref() == Some(name.as_str()))
        .map(|(id, name, description, f)| SoundNode {
            id,
            description: crate::sound_names::label_of(&name, f.kind, &description, f.screen, &[], screens),
            name,
        })
        .collect();
    nodes.sort_by(|a, b| a.description.cmp(&b.description));
    (nodes, default)
}

/// `wpctl get-volume`'s line as (level 0..1+, muted).
pub(crate) fn parse_volume(text: &str) -> Option<(f64, bool)> {
    let rest = text.trim().strip_prefix("Volume:")?.trim();
    let level = rest.split_whitespace().next()?.parse::<f64>().ok()?;
    Some((level, rest.contains("MUTED")))
}

fn sound_dump() -> serde_json::Value {
    out("pw-dump", &[]).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::Value::Null)
}

/// A name short enough for a choice pill.
fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

const LEVELS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// The level choices for a sink or a source (`target`: wpctl's name for it).
fn level_group(caption: &'static str, key: &'static str, target: &str) -> Option<(Group, Group, f64, bool)> {
    let (level, muted) = parse_volume(&out("wpctl", &["get-volume", target])?)?;
    let lit = nearest(&LEVELS, level);
    let levels = LEVELS
        .iter()
        .enumerate()
        .map(|(i, l)| choice(format!("{:.0}%", l * 100.0), i == lit && !muted, format!("{l}")))
        .collect();
    let mute_key = if key == "volume" { "mute" } else { "mic-mute" };
    let mute = group(None, mute_key, 110.0, vec![choice(tr("Sound on"), !muted, "off"), choice(tr("Muted"), muted, "on")]);
    Some((group(Some(caption), key, 76.0, levels), mute, level, muted))
}

fn read_devices(view: &mut ControlView, class: &str, key: &'static str, none: &'static str) {
    let (nodes, default) = parse_sound(&sound_dump(), class);
    if nodes.is_empty() {
        view.subtitle = tr(none).to_owned();
        return;
    }
    let lit = nodes.iter().find(|n| Some(&n.name) == default.as_ref());
    view.subtitle = lit.map_or_else(|| tr("Nothing chosen").to_owned(), |n| n.description.clone());
    let choices = nodes
        .iter()
        .map(|n| choice(short(&n.description, 24), Some(&n.name) == default.as_ref(), n.id.to_string()))
        .collect();
    view.groups.push(group(None, key, 230.0, choices));
}

// ---------------------------------------------------------------- network

fn wifi_state() -> Option<(bool, Option<String>)> {
    let on = out_c("nmcli", &["-t", "-f", "WIFI", "radio"])?.trim() == "enabled";
    // (What NetworkManager already knows: a scan could outlast the worker's 4 s.)
    let name = out_c("nmcli", &["-t", "-f", "ACTIVE,SSID", "dev", "wifi", "list", "--rescan", "no"]).and_then(|t| {
        t.lines().find_map(|l| l.strip_prefix("yes:").map(str::to_owned)).filter(|s| !s.is_empty())
    });
    Some((on, name))
}

/// Whether the Bluetooth adapter is on (`None`: this machine has none).
fn bt_powered() -> Option<bool> {
    let show = out("bluetoothctl", &["show"])?;
    show.lines().find_map(|l| l.trim().strip_prefix("Powered:")).map(|v| v.trim() == "yes")
}

// ------------------------------------------------------------- brightness

const BRIGHT: [f64; 5] = [0.1, 0.25, 0.5, 0.75, 1.0];

/// The screen's backlight as 0..1 (`None`: no backlight to set — a desktop
/// monitor, or a machine without `brightness`). Read from the
/// helper's machine line (`device,class,current,NN%,max`), whose percentage
/// is on the same curve its `set NN%` uses.
pub(crate) fn brightness() -> Option<f64> {
    parse_brightness(&out(&crate::launch::system_tool("brightness"), &["-m"])?)
}

pub(crate) fn parse_brightness(line: &str) -> Option<f64> {
    let pct = line.trim().split(',').nth(3)?.trim_end_matches('%').parse::<f64>().ok()?;
    Some((pct / 100.0).clamp(0.0, 1.0))
}

// ----------------------------------------------------------------- inputs

/// The keyboard layouts offered: (name as its speakers write it, xkb layout,
/// xkb variant). The installer's list (`system/hardware/keyboards.nix`) is
/// the long one; these are the ones a panel of pills can hold. The layout in
/// use is always shown, whether it is here or not.
pub(crate) const LAYOUTS: [(&str, &str, &str); 15] = [
    ("English (US)", "us", ""),
    ("US international", "us", "intl"),
    ("English (UK)", "gb", ""),
    ("Español", "es", ""),
    ("Español (Latam)", "latam", ""),
    ("Português", "pt", ""),
    ("Português (BR)", "br", ""),
    ("Français", "fr", ""),
    ("Deutsch", "de", ""),
    ("Italiano", "it", ""),
    ("Nederlands", "nl", ""),
    ("Polski", "pl", ""),
    ("Svenska", "se", ""),
    ("Dansk", "dk", ""),
    ("Türkçe", "tr", ""),
];

/// A layout or variant name the compositor can be handed: xkb's own names
/// are lower-case letters, digits and a little punctuation.
pub(crate) fn valid_xkb(text: &str) -> bool {
    text.len() <= 40 && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ',' | '(' | ')'))
}

/// xkb options: names like a layout's, with the colon of `grp:toggle`.
pub(crate) fn valid_xkb_options(text: &str) -> bool {
    text.len() <= 120 && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ',' | ':'))
}

/// The keyboard layout in use: the saved choice, else the compositor's.
pub(crate) fn keyboard_now() -> (String, String) {
    if let Some(k) = GolemSettings::load().keyboard {
        return (k.layout, k.variant);
    }
    let get = |name: &str| {
        crate::hypr::option_text(name)
            .map(|s| s.split(',').next().unwrap_or_default().trim().to_owned())
            // The compositor's word for an empty string.
            .filter(|s| s != "[[EMPTY]]")
    };
    (get("input:kb_layout").unwrap_or_else(|| "us".into()), get("input:kb_variant").unwrap_or_default())
}



// ------------------------------------------------------------------- look

/// Whether the apps are asked for their dark look.
pub(crate) fn dark_now() -> bool {
    if let Some(dark) = GolemSettings::load().dark {
        return dark;
    }
    // Golem ships dark; a machine that never chose is dark.
    out("dconf", &["read", "/org/gnome/desktop/interface/color-scheme"]).is_none_or(|v| !v.contains("light"))
}

/// Ask the apps for a look. GTK 4 / libadwaita apps and the browser follow
/// at once (through the portal); GTK 3 apps at their next start.
///
/// Written with `dconf`, not `gsettings`: Golem's session carries no GSettings
/// schemas on its data path (`gsettings` answers "No schemas installed" —
/// found in the desktop VM, 2026-10-13), and dconf, where the values live,
/// needs none.
pub(crate) fn assert_dark(dark: bool) {
    // (A nested test dock tells the owner's session nothing: `palette::rig`.)
    if crate::palette::rig() {
        return;
    }
    // (Whoever asks, it is the look last told: `palette::tell_apps_look`.)
    crate::palette::APPS_TOLD.store(crate::palette::told_code(dark), std::sync::atomic::Ordering::Relaxed);
    let scheme = if dark { "'prefer-dark'" } else { "'prefer-light'" };
    let theme = if dark { "'Adwaita-dark'" } else { "'Adwaita'" };
    run("dconf", &["write", "/org/gnome/desktop/interface/color-scheme", scheme]);
    // With adw-gtk3 there, GTK 3's theme is the palette's (`palette::gtk3_live`,
    // which follows this change); without it, Adwaita in the look's tone.
    if crate::palette::adw_gtk3(dark).is_none() {
        run("dconf", &["write", "/org/gnome/desktop/interface/gtk-theme", theme]);
    }
    // (The icon theme is the Icons row's: `palette::publish_icons` writes it.)
}

// ------------------------------------------------------------------ power

fn battery_line() -> Option<String> {
    let dir = std::fs::read_dir("/sys/class/power_supply").ok()?;
    for d in dir.flatten() {
        let p = d.path();
        if std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Battery")
            && !p.join("scope").exists()
        {
            let pct = std::fs::read_to_string(p.join("capacity")).ok()?.trim().to_owned();
            let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
            let what = match status.trim() {
                "Charging" => tr("charging"),
                "Full" | "Not charging" => tr("plugged in"),
                _ => tr("on battery"),
            };
            return Some(format!("{pct}% · {what}"));
        }
    }
    None
}

// ------------------------------------------------------------------ about

/// When the system last updated, or how long it has been failing, from
/// Golem's own marks (`/var/lib/golem-notices/update-ok` and `update-failed`,
/// unix seconds) and the newest system's own time.
fn update_marks_text() -> Option<String> {
    let mark = |name: &str| std::fs::read_to_string(format!("/var/lib/golem-notices/{name}")).ok().and_then(|t| t.trim().parse::<u64>().ok());
    let newest = std::fs::read_link("/nix/var/nix/profiles/system")
        .ok()
        .and_then(|l| std::fs::symlink_metadata(std::path::Path::new("/nix/var/nix/profiles").join(l)).ok())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let ok = mark("update-ok").max(newest)?;
    let now = crate::usage::now_secs() as u64;
    let when = crate::card::model::when_text(ok, now);
    match mark("update-failed") {
        Some(failed) if failed > ok => Some(crate::i18n::fill(tr("The last try failed ({when}). It tries again every day; a connection is all it needs."), &[("when", &crate::card::model::when_text(failed, now))])),
        _ => Some(crate::i18n::fill(tr("Last updated {when}."), &[("when", &when)])),
    }
}

/// HOLDING THE UPDATES (2026-11-24). `update hold` (Golem's
/// `base/update-wait.nix`): for two weeks nothing updates by itself — not
/// Standard at night, not Seam between versions. It ends by itself, and an
/// update that is asked for still runs. Root writes until when (unix
/// seconds) where the desktop may read it; the owner may start the two jobs
/// (`desktop/care.nix`). A system without them shows no switch.
const HOLD_UNIT: &str = "golem-update-hold.service";
const RELEASE_UNIT: &str = "golem-update-release.service";
const HOLD_FILE: &str = "/var/lib/golem-notices/update-hold-until";
/// A hold's length. One that ends further away than this is no hold (it was
/// set while the clock was wrong): the system's own rule.
const HOLD_SECS: u64 = 14 * 86_400;

/// A test rig's made-up hold (in the folder its versions are in): the switch
/// then writes and removes this file itself, the system's part played here.
fn hold_rig_file() -> Option<std::path::PathBuf> {
    match (std::env::var_os("GOLEM_RIG"), std::env::var_os("WAVERUNNER_VERSIONS_RIG")) {
        (Some(_), Some(dir)) => Some(std::path::PathBuf::from(dir).join("update-hold-until")),
        _ => None,
    }
}

/// Whether this system can hold its updates.
fn hold_offered() -> bool {
    hold_rig_file().is_some() || out("systemctl", &["list-unit-files", HOLD_UNIT, "--no-legend"]).is_some_and(|s| s.contains(HOLD_UNIT))
}

/// Until when the updates are held (unix seconds), while they are.
fn held_until(now: u64) -> Option<u64> {
    let file = hold_rig_file().unwrap_or_else(|| HOLD_FILE.into());
    held_until_in(&std::fs::read_to_string(file).ok()?, now)
}

/// Whether the updates are held now (Golem's page says so of its jobs, and
/// offers the hold's undo only while it holds).
pub(crate) fn updates_held() -> bool {
    held_until(crate::usage::now_secs() as u64).is_some()
}

/// End the hold: the system's own job, as the Updates page's switch turned
/// off, waited for off the loop.
pub(crate) fn updates_release() {
    let spawned = std::thread::Builder::new().name("hold-release".into()).spawn(|| {
        let _ = apply("update-hold", "off", &mut ZonePick::default());
    });
    if let Err(e) = spawned {
        tracing::warn!("controls: cannot end the hold: {e}");
    }
}

fn held_until_in(text: &str, now: u64) -> Option<u64> {
    let until: u64 = text.lines().next()?.trim().parse().ok()?;
    (until > now && until <= now + HOLD_SECS + 3600).then_some(until)
}

/// A HOLD DOES NOT FOLLOW A HOLD (the system's own rule, Golem's
/// `base/update-wait-commands.nix`): there is one window of two weeks; once
/// it is over, a new one opens after a nightly update had its turn, or two
/// weeks later. When a new hold may start, where it may not yet — so the
/// page says it instead of offering a switch the system would refuse.
/// `None`: one can be asked for now (or the window still runs, and the hold
/// is taken up again to the same day).
fn hold_opens(now: u64) -> Option<u64> {
    let dir = match hold_rig_file() {
        Some(file) => file.parent().map(std::path::Path::to_path_buf)?,
        None => std::path::PathBuf::from("/var/lib/golem-notices"),
    };
    let number = |name: &str| {
        let text = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        text.lines().next().and_then(|l| l.trim().parse::<u64>().ok()).unwrap_or(0)
    };
    hold_opens_in(number("update-hold-until.window"), number("update-ok"), now)
}

fn hold_opens_in(window: u64, ran: u64, now: u64) -> Option<u64> {
    // (No window yet; one that still runs; one written while the clock was wrong.)
    if window == 0 || window > now {
        return None;
    }
    (ran <= window && now < window + HOLD_SECS).then_some(window + HOLD_SECS)
}

/// How long the hold still lasts, in whole days to come.
fn held_text(until: u64, now: u64) -> String {
    let days = until.saturating_sub(now).div_ceil(86_400);
    if days <= 1 {
        tr("Updates are held until tomorrow.").to_owned()
    } else {
        crate::i18n::fill(tr("Updates are held for {days} more days."), &[("days", &days)])
    }
}

/// GOING BACK A VERSION. The unit is Golem's own (what a desktop crash loop
/// runs, asked for: `golem-go-back`, Golem's `desktop/crash-recovery.nix`):
/// it holds the running revision so the daily update does not bring it
/// straight back, makes the newest earlier version the one that starts, and
/// restarts; the notice after says it was asked for, not that anything
/// crashed. The owner may start it; nobody else. A system without the unit
/// shows no button.
const GO_BACK_UNIT: &str = "golem-go-back.service";
/// The system asks for the owner's password before going back (Golem's
/// `desktop/crash-recovery.nix`, the night audit's NX-2: any program of the
/// owner's could have pressed this, and held the newest version): its
/// dialog waits for a hand, so systemctl is waited for on a thread of its
/// own, for as long as a person takes to type — the controls' own [`finish`]
/// gives a program 4 s, and ended it in the middle of the question.
const GO_BACK_PATIENCE: std::time::Duration = std::time::Duration::from_secs(300);

fn go_back_start() {
    let spawned = std::thread::Builder::new().name("go-back".into()).spawn(|| {
        let mut cmd = Command::new("systemctl");
        cmd.args(["start", "--no-block", GO_BACK_UNIT]);
        if finish_within(cmd, false, GO_BACK_PATIENCE).is_none() {
            tracing::warn!("controls: going back was not started (no password given, or the system said no)");
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("controls: cannot ask to go back: {e}");
    }
}

/// When "Go back to it" was clicked: the question stands this long.
static GOING_BACK: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
const GO_BACK_ASKED_FOR: std::time::Duration = std::time::Duration::from_secs(60);

fn go_back_asked() -> bool {
    GOING_BACK.lock().ok().and_then(|g| *g).is_some_and(|at| at.elapsed() < GO_BACK_ASKED_FOR)
}

/// When the version one would go back to was made (unix seconds): only on
/// a system that has the unit, and only with an earlier version kept.
fn go_back_offer() -> Option<u64> {
    // A test rig shows the offer from a made-up folder (`profiles/` and a
    // `booted` link in it); its "Go back and restart" only writes a log line.
    if let (Some(_), Some(dir)) = (std::env::var_os("GOLEM_RIG"), std::env::var_os("WAVERUNNER_VERSIONS_RIG")) {
        let dir = std::path::PathBuf::from(dir);
        return version_before(&dir.join("profiles"), &dir.join("booted"));
    }
    let made = version_before(std::path::Path::new("/nix/var/nix/profiles"), std::path::Path::new("/run/booted-system"))?;
    let has_unit = out("systemctl", &["list-unit-files", GO_BACK_UNIT, "--no-legend"]).is_some_and(|s| s.contains(GO_BACK_UNIT));
    has_unit.then_some(made)
}

/// The system versions kept in `profiles` (`system-<n>-link`), as (number,
/// what it points at, when it was made), in no order.
fn system_versions(profiles: &std::path::Path) -> Vec<(u64, std::path::PathBuf, u64)> {
    let Ok(dir) = std::fs::read_dir(profiles) else { return Vec::new() };
    dir.flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let n: u64 = name.to_str()?.strip_prefix("system-")?.strip_suffix("-link")?.parse().ok()?;
            let made = std::fs::symlink_metadata(e.path()).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            Some((n, std::fs::canonicalize(e.path()).ok()?, made))
        })
        .collect()
}

/// When the version BEFORE the running one was made: the newest kept
/// version older than the one that was started (`booted`) and not the same
/// system. The choice the unit itself makes, but for the revisions it holds
/// back, which only root can read.
fn version_before(profiles: &std::path::Path, booted: &std::path::Path) -> Option<u64> {
    let booted = std::fs::canonicalize(booted).ok()?;
    let versions = system_versions(profiles);
    let running = versions.iter().filter(|(_, at, _)| *at == booted).map(|(n, _, _)| *n).max();
    versions
        .iter()
        .filter(|(n, at, _)| *at != booted && running.is_none_or(|r| *n < r))
        .max_by_key(|(n, _, _)| *n)
        .map(|(_, _, made)| *made)
}

/// THE VERSIONS KEPT (2026-11-16, the list half of "Versions"): the newest
/// `VERSIONS_SHOWN`, newest first, as (number, when made, which), and how
/// many older ones there are. A rebuild that changed nothing is not a
/// version of its own: of several numbers on one system the newest counts.
const VERSIONS_SHOWN: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    /// The one running.
    Running,
    /// Newer than the one running: what the next restart starts.
    Next,
    /// Older: what "go back" and the start menu's Previous Versions reach.
    Kept,
}

fn versions_kept(profiles: &std::path::Path, booted: &std::path::Path) -> (Vec<(u64, u64, Which)>, usize) {
    let booted = std::fs::canonicalize(booted).ok();
    let mut versions = system_versions(profiles);
    versions.sort_by_key(|(n, _, _)| std::cmp::Reverse(*n));
    let mut seen: Vec<std::path::PathBuf> = Vec::new();
    versions.retain(|(_, at, _)| {
        let new = !seen.contains(at);
        if new {
            seen.push(at.clone());
        }
        new
    });
    let running = versions.iter().find(|(_, at, _)| Some(at) == booted.as_ref()).map(|(n, _, _)| *n);
    let all: Vec<_> = versions
        .into_iter()
        .map(|(n, _, made)| {
            let which = match running {
                Some(r) if n == r => Which::Running,
                Some(r) if n > r => Which::Next,
                _ => Which::Kept,
            };
            (n, made, which)
        })
        .collect();
    let older = all.len().saturating_sub(VERSIONS_SHOWN);
    (all.into_iter().take(VERSIONS_SHOWN).collect(), older)
}

/// WHAT CHANGED IN A VERSION (2026-11-16, the other half of "Versions"):
/// what a kept system is made of that its owner would know by name, read
/// from its own folder: the kernel, the system's programs as a whole (the
/// stamp of the collection they come from), and the apps it has.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct MadeOf {
    /// `6.18.63`.
    kernel: Option<String>,
    /// The collection of programs the system was built from, as it names it.
    programs: Option<String>,
    /// Apps by desktop id → the name they show.
    apps: std::collections::BTreeMap<String, String>,
    /// What Golem's makers wrote about its changes, newest first, as (id,
    /// the words in the shell's language). `None`: a system from before
    /// these were written.
    notes: Option<Vec<(String, String)>>,
}

/// WRITTEN BY HAND (Max, 2026-11-16: "qué cambió lo escribimos a mano"): each
/// Golem system carries `etc/golem/whats-new.json`, every change worth
/// telling as one short sentence a language, newest first:
/// `[{ "id": "2026-11-16-capture", "en": "…", "es": "…", … }]`. A version's
/// own changes are the entries the version before it does not have, so
/// nothing has to know which update made which system. The words are taken
/// in the shell's language, its parent's (`es_ES` → `es`), else English.
fn notes_of(text: &str, lang: Option<&str>) -> Option<Vec<(String, String)>> {
    let entries: Vec<std::collections::BTreeMap<String, String>> = serde_json::from_str(text).ok()?;
    let base = lang.and_then(|l| l.split('_').next());
    Some(
        entries
            .iter()
            .filter_map(|e| {
                let words = lang.and_then(|l| e.get(l)).or_else(|| base.and_then(|b| e.get(b))).or_else(|| e.get("en"))?;
                let words = words.trim();
                (!words.is_empty()).then(|| (e.get("id").cloned().unwrap_or_else(|| words.to_owned()), words.to_owned()))
            })
            .collect(),
    )
}

/// At most this many written changes are told for one version (a version
/// is two lines on a page that does not scroll).
const NOTES_TOLD: usize = 2;

/// Read what the system at `system` (a version's folder) is made of.
fn made_of(system: &std::path::Path) -> MadeOf {
    let kernel = std::fs::read_link(system.join("kernel")).ok().and_then(|k| {
        k.components().find_map(|c| {
            let name = c.as_os_str().to_str()?;
            let at = name.find("-linux-")?;
            let v = &name[at + "-linux-".len()..];
            v.starts_with(|ch: char| ch.is_ascii_digit()).then(|| v.to_owned())
        })
    });
    let programs = std::fs::read_to_string(system.join("nixos-version")).ok().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let mut apps = std::collections::BTreeMap::new();
    let mut dirs = vec![system.join("sw/share/applications")];
    if let Ok(users) = std::fs::read_dir(system.join("etc/profiles/per-user")) {
        dirs.extend(users.flatten().map(|u| u.path().join("share/applications")));
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for e in entries.flatten() {
            let file = e.file_name();
            let Some(id) = file.to_str().and_then(|n| n.strip_suffix(".desktop")) else { continue };
            let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
            let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
            // (What the owner never sees as an app is not a change to tell.)
            if field("NoDisplay=") == Some("true") || field("Hidden=") == Some("true") || field("Type=").is_some_and(|t| t != "Application") {
                continue;
            }
            if let Some(name) = field("Name=").filter(|n| !n.is_empty()) {
                apps.entry(id.to_owned()).or_insert_with(|| name.to_owned());
            }
        }
    }
    let notes = std::fs::read_to_string(system.join("etc/golem/whats-new.json")).ok().and_then(|t| notes_of(&t, crate::i18n::lang().as_deref()));
    MadeOf { kernel, programs, apps, notes }
}

/// At most this many apps are named in a line; the rest are counted.
const APPS_NAMED: usize = 3;

/// `Brave, Krita, Steam and 2 more`.
fn names(mut apps: Vec<&str>) -> String {
    apps.sort_by_key(|a| a.to_lowercase());
    apps.dedup();
    let more = apps.len().saturating_sub(APPS_NAMED);
    let shown = apps.iter().take(APPS_NAMED).copied().collect::<Vec<_>>().join(", ");
    if more > 0 {
        fill(tr("{apps} and {n} more"), &[("apps", &shown), ("n", &more)])
    } else {
        shown
    }
}

/// What a version changed from the one before it, in one line: what its
/// makers wrote about it first; then the apps that came and went (what the
/// owner did); and only where nothing was written, what the system did.
fn what_changed(before: &MadeOf, after: &MadeOf) -> String {
    let mut parts = Vec::new();
    // (Before anything was written every entry would read as new: the
    // newest one alone then.)
    let told = if before.notes.is_some() { NOTES_TOLD } else { 1 };
    let known = before.notes.as_deref().unwrap_or_default();
    let written: Vec<String> =
        after.notes.iter().flatten().filter(|(id, _)| !known.iter().any(|(k, _)| k == id)).take(told).map(|(_, words)| words.clone()).collect();
    let by_hand = !written.is_empty();
    parts.extend(written);
    let added: Vec<&str> = after.apps.iter().filter(|(id, _)| !before.apps.contains_key(*id)).map(|(_, n)| n.as_str()).collect();
    let removed: Vec<&str> = before.apps.iter().filter(|(id, _)| !after.apps.contains_key(*id)).map(|(_, n)| n.as_str()).collect();
    if !added.is_empty() {
        parts.push(fill(tr("Added {apps}"), &[("apps", &names(added))]));
    }
    if !removed.is_empty() {
        parts.push(fill(tr("Removed {apps}"), &[("apps", &names(removed))]));
    }
    if let (Some(a), Some(b), false) = (&before.programs, &after.programs, by_hand) {
        if a != b {
            parts.push(tr("System programs updated").to_owned());
        }
    }
    if let (Some(a), Some(b), false) = (&before.kernel, &after.kernel, by_hand) {
        if a != b {
            parts.push(fill(tr("Linux {version}"), &[("version", b)]));
        }
    }
    if parts.is_empty() {
        // (Another system, and nothing above differs: its settings did.)
        return tr("Changes to StandardOS itself").to_owned();
    }
    parts.join(" · ")
}

/// What each kept version changed from the one before it, by number. The
/// oldest one kept has nothing before it and no line. A rebuild that
/// changed nothing is not a version (as in [`versions_kept`]).
fn versions_changes(profiles: &std::path::Path) -> std::collections::HashMap<u64, String> {
    let mut versions = system_versions(profiles);
    versions.sort_by_key(|(n, _, _)| std::cmp::Reverse(*n));
    let mut seen: Vec<std::path::PathBuf> = Vec::new();
    versions.retain(|(_, at, _)| {
        let new = !seen.contains(at);
        if new {
            seen.push(at.clone());
        }
        new
    });
    // Only what the page shows is read, and the one before the last shown.
    versions.truncate(VERSIONS_SHOWN + 1);
    let made: Vec<(u64, MadeOf)> = versions.iter().map(|(n, at, _)| (*n, made_of(at))).collect();
    made.windows(2).map(|w| (w[0].0, what_changed(&w[1].1, &w[0].1))).collect()
}

/// The same, where this system keeps them (a rig: its made-up folder).
fn versions_changes_here() -> std::collections::HashMap<u64, String> {
    if let (Some(_), Some(dir)) = (std::env::var_os("GOLEM_RIG"), std::env::var_os("WAVERUNNER_VERSIONS_RIG")) {
        return versions_changes(&std::path::PathBuf::from(dir).join("profiles"));
    }
    versions_changes(std::path::Path::new("/nix/var/nix/profiles"))
}

/// The same, where this system keeps them (a rig: its made-up folder).
fn versions_here() -> (Vec<(u64, u64, Which)>, usize) {
    if let (Some(_), Some(dir)) = (std::env::var_os("GOLEM_RIG"), std::env::var_os("WAVERUNNER_VERSIONS_RIG")) {
        let dir = std::path::PathBuf::from(dir);
        return versions_kept(&dir.join("profiles"), &dir.join("booted"));
    }
    versions_kept(std::path::Path::new("/nix/var/nix/profiles"), std::path::Path::new("/run/booted-system"))
}

fn os_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_owned())
        })
        .unwrap_or_else(|| "StandardOS".into())
}

fn machine_lines() -> Vec<String> {
    let mut lines = Vec::new();
    let dmi = |f: &str| std::fs::read_to_string(format!("/sys/class/dmi/id/{f}")).ok().map(|s| s.trim().to_owned());
    if let Some(model) = dmi("product_name").filter(|m| !m.is_empty() && m != "System Product Name") {
        let vendor = dmi("sys_vendor").unwrap_or_default();
        lines.push(if vendor.is_empty() || model.starts_with(&vendor) { model } else { format!("{vendor} {model}") });
    }
    if let Some(cpu) = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("model name")).map(|v| v.trim_start_matches([' ', '\t', ':']).to_owned()))
    {
        lines.push(crate::sys::clean_cpu_name(&cpu));
    }
    if let Some(kb) = std::fs::read_to_string("/proc/meminfo").ok().and_then(|t| {
        t.lines().find_map(|l| l.strip_prefix("MemTotal:")).and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok())
    }) {
        lines.push(tr("{n} GB of memory").replace("{n}", &format!("{:.0}", (kb / 1_048_576.0).ceil())));
    }
    lines
}

// ---------------------------------------------------------------- privacy

/// The apps recording from the microphone now, out of a `pw-dump`.
pub(crate) fn parse_recording(dump: &serde_json::Value) -> Vec<String> {
    let mut apps: Vec<String> = dump
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            let props = &o["info"]["props"];
            (props["media.class"].as_str() == Some("Stream/Input/Audio")
                && o["info"]["state"].as_str() == Some("running"))
            .then(|| {
                props["application.name"]
                    .as_str()
                    .or_else(|| props["node.name"].as_str())
                    .unwrap_or(tr("An app"))
                    .to_owned()
            })
        })
        // The shell's own listeners (the music bars) are not someone recording.
        .filter(|n| !matches!(n.as_str(), "cava" | "waverunner"))
        .collect();
    apps.sort();
    apps.dedup();
    apps
}

/// How many apps' sliders the Volume page shows.
const APP_STREAMS: usize = 6;

/// The apps playing sound now: (the stream's id, the app's name, its level
/// 0..1), by name. Read from the same dump the devices come from.
fn app_streams() -> Vec<(u64, String, f64)> {
    let dump = sound_dump();
    let mut out: Vec<(u64, String, f64)> = dump
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            let props = &o["info"]["props"];
            if props["media.class"].as_str() != Some("Stream/Output/Audio") {
                return None;
            }
            let id = o["id"].as_u64()?;
            let name = props["application.name"].as_str().or_else(|| props["node.name"].as_str()).unwrap_or(tr("An app")).to_owned();
            if matches!(name.as_str(), "cava" | "waverunner") {
                return None;
            }
            let (level, _) = parse_volume(&self::out("wpctl", &["get-volume", &id.to_string()])?)?;
            Some((id, name, level))
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Whether some program holds a camera open.
fn camera_in_use() -> bool {
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return false;
    };
    procs.flatten().any(|p| {
        std::fs::read_dir(p.path().join("fd")).is_ok_and(|fds| {
            fds.flatten().any(|fd| std::fs::read_link(fd.path()).is_ok_and(|t| t.to_string_lossy().starts_with("/dev/video")))
        })
    })
}

// -------------------------------------------------------------- time zone

/// Where the owner is in choosing a time zone: a region, then the hour the
/// clock should show, then the place.
#[derive(Debug, Default)]
pub(crate) struct ZonePick {
    region: Option<String>,
    /// Minutes east of UTC.
    offset: Option<i32>,
    /// Which screenful of places is showing.
    page: usize,
    /// Every zone with its offset now, read once.
    zones: Option<Vec<(String, i32)>>,
}

/// tzdata's directory.
fn zoneinfo() -> Option<std::path::PathBuf> {
    std::env::var_os("TZDIR")
        .map(std::path::PathBuf::from)
        .into_iter()
        .chain(["/etc/zoneinfo".into(), "/usr/share/zoneinfo".into()])
        .find(|p| p.join("UTC").exists() || p.join("Etc/UTC").exists())
}

/// `Region/Place` names under a zoneinfo directory.
fn zone_names(dir: &std::path::Path) -> Vec<String> {
    // tzdata's own list of the zones that are places today (one a
    // territory, none of the old spellings kept for compatibility).
    if let Ok(tab) = std::fs::read_to_string(dir.join("zone1970.tab")) {
        let mut names = zone_tab_names(&tab);
        if !names.is_empty() {
            names.sort();
            return names;
        }
    }
    zone_names_walked(dir)
}

/// The zone names of a `zone1970.tab` (its third column).
pub(crate) fn zone_tab_names(tab: &str) -> Vec<String> {
    tab.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(2))
        .filter(|z| z.contains('/'))
        .map(str::to_owned)
        .collect()
}

/// Every `Region/Place` file under a zoneinfo directory (no list there).
fn zone_names_walked(dir: &std::path::Path) -> Vec<String> {
    const REGIONS: [&str; 10] =
        ["Africa", "America", "Antarctica", "Asia", "Atlantic", "Australia", "Europe", "Indian", "Pacific", "Arctic"];
    let mut names = Vec::new();
    for region in REGIONS {
        let mut stack = vec![dir.join(region)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(rel) = p.strip_prefix(dir) {
                    names.push(rel.to_string_lossy().into_owned());
                }
            }
        }
    }
    names.sort();
    names
}

/// `+0530` / `-0400` as minutes east of UTC.
pub(crate) fn parse_offset(text: &str) -> Option<i32> {
    let t = text.trim();
    let sign = match t.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let digits = &t[1..];
    if digits.len() != 4 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (h, m) = (digits[..2].parse::<i32>().ok()?, digits[2..].parse::<i32>().ok()?);
    Some(sign * (h * 60 + m))
}

/// Every zone with its offset from UTC right now (`date` knows the rules;
/// one shell runs it over the whole list).
fn zone_offsets() -> Vec<(String, i32)> {
    let Some(dir) = zoneinfo() else {
        return Vec::new();
    };
    let names = zone_names(&dir);
    let script = "while read -r z; do printf '%s %s\\n' \"$z\" \"$(TZ=\"$z\" date +%z)\"; done";
    let Ok(mut child) = Command::new("sh")
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(names.join("\n").as_bytes());
        let _ = stdin.write_all(b"\n");
    }
    let Ok(o) = child.wait_with_output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let (zone, off) = l.rsplit_once(' ')?;
            Some((zone.to_owned(), parse_offset(off)?))
        })
        .collect()
}

/// The zone the session is in: the saved choice, `$TZ`, else the system's.
fn zone_now() -> String {
    if let Some(z) = GolemSettings::load().time_zone {
        return z;
    }
    if let Some(z) = std::env::var("TZ").ok().filter(|z| z.contains('/')) {
        return z.trim_start_matches(':').to_owned();
    }
    system_zone().unwrap_or_else(|| "UTC".into())
}

/// The zone `/etc/localtime` points at.
fn system_zone() -> Option<String> {
    let target = std::fs::read_link("/etc/localtime").ok()?;
    let text = target.to_string_lossy();
    text.split_once("zoneinfo/").map(|(_, z)| z.to_owned())
}

/// `America/Argentina/Buenos_Aires` → `Buenos Aires`.
pub(crate) fn place_name(zone: &str) -> String {
    zone.rsplit('/').next().unwrap_or(zone).replace('_', " ")
}

/// The clock `offset` minutes east of UTC shows when UTC shows `utc_min`
/// minutes past midnight.
pub(crate) fn clock_at(utc_min: i32, offset: i32) -> String {
    let m = (utc_min + offset).rem_euclid(24 * 60);
    format!("{:02}:{:02}", m / 60, m % 60)
}

fn utc_minutes() -> i32 {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    ((secs / 60) % (24 * 60)) as i32
}

/// The most places shown for one region and hour.
const MAX_PLACES: usize = 15;

fn read_zone(view: &mut ControlView, pick: &mut ZonePick) {
    let zones = pick.zones.get_or_insert_with(zone_offsets).clone();
    let now = zone_now();
    let now_offset = zones.iter().find(|(z, _)| *z == now).map(|(_, o)| *o);
    let utc = utc_minutes();
    view.subtitle = match now_offset {
        Some(o) => format!("{} · {}", place_name(&now), clock_at(utc, o)),
        None => place_name(&now),
    };
    if zones.is_empty() {
        return;
    }
    // One step at a time, each finished step folded to its one lit pill
    // (a click on it opens the step again): the region, the hour the clock
    // should show there, the place.
    let Some(region) = pick.region.clone() else {
        let mut regions: Vec<&str> = zones.iter().filter_map(|(z, _)| z.split('/').next()).collect();
        regions.dedup();
        let here = now.split('/').next().unwrap_or_default();
        view.groups.push(group(
            Some("Where are you?"),
            "zone-region",
            116.0,
            // (A region is told apart by its English name, tzdata's own:
            // translated only as it is drawn.)
            regions.iter().map(|r| choice(crate::i18n::tr_dyn(r), *r == here, *r)).collect(),
        ));
        return;
    };
    view.groups.push(group(None, "zone-region", 116.0, vec![choice(crate::i18n::tr_dyn(&region), true, "")]));
    let in_region: Vec<&(String, i32)> =
        zones.iter().filter(|(z, _)| z.split('/').next() == Some(region.as_str())).collect();
    let mut offsets: Vec<i32> = in_region.iter().map(|(_, o)| *o).collect();
    offsets.sort_unstable();
    offsets.dedup();
    let Some(offset) = pick.offset.filter(|o| offsets.contains(o)) else {
        view.groups.push(group(
            Some("What time is it there?"),
            "zone-hour",
            76.0,
            offsets.iter().map(|o| choice(clock_at(utc, *o), Some(*o) == now_offset, o.to_string())).collect(),
        ));
        return;
    };
    view.groups.push(group(None, "zone-hour", 76.0, vec![choice(clock_at(utc, offset), true, "")]));
    let mut there: Vec<&str> = in_region.iter().filter(|(_, o)| *o == offset).map(|(z, _)| z.as_str()).collect();
    there.sort_by_key(|z| place_name(z));
    // A screenful at a time; the last pill turns to the next.
    let pages = there.len().div_ceil(MAX_PLACES).max(1);
    let page = pick.page % pages;
    let mut places: Vec<Choice> = there
        .iter()
        .skip(page * MAX_PLACES)
        .take(MAX_PLACES)
        .map(|z| choice(short(&place_name(z), 14), *z == now, *z))
        .collect();
    if pages > 1 {
        places.push(choice(tr("More places"), false, ""));
    }
    view.groups.push(group(Some("Nearest place"), "zone", 130.0, places));
}

/// The file the session reads its environment from at login (uwsm): the
/// owner's language and time zone, as `export` lines between two markers.
fn session_env_path() -> std::path::PathBuf {
    std::env::var("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"))
        .join("uwsm")
        .join("env")
}

const ENV_BEGIN: &str = "# >>> Golem live settings (written by the control panel) >>>";
const ENV_END: &str = "# <<< Golem live settings <<<";

/// `old` with Golem's block replaced by one holding `vars` (none: no block).
pub(crate) fn session_env_text(old: &str, vars: &[(&str, String)]) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut inside = false;
    for l in old.lines() {
        if l == ENV_BEGIN {
            inside = true;
        } else if l == ENV_END {
            inside = false;
        } else if !inside {
            kept.push(l);
        }
    }
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    let mut text = kept.join("\n");
    if !vars.is_empty() {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(ENV_BEGIN);
        text.push('\n');
        for (k, v) in vars {
            text.push_str(&format!("export {k}='{}'\n", v.replace('\'', "")));
        }
        text.push_str(ENV_END);
    }
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

/// The session variables the owner's language and time zone stand for.
pub(crate) fn session_vars(s: &GolemSettings) -> Vec<(&'static str, String)> {
    let mut vars: Vec<(&'static str, String)> = Vec::new();
    if let Some(z) = &s.time_zone {
        vars.push(("TZ", z.clone()));
        // A bare zone name is a time only where the zone files can be found.
        if let Some(d) = zone_dir() {
            vars.push(("TZDIR", d));
        }
    }
    // A language with no locale on this computer ("fr", no country, no
    // codeset) is the shell's alone: exported, it would be a LANG no
    // program can take, and they would all fall back to C.
    if let Some(l) = s.language.as_ref().filter(|l| shell_only(l).is_none()) {
        vars.push(("LANG", l.clone()));
        vars.push(("LANGUAGE", l.split(['_', '.']).next().unwrap_or("en").to_owned()));
    }
    vars
}

/// A language the shell speaks without the system: its tag ("fr"), stored
/// when the computer has no locale for it (`locale_for` found none).
pub(crate) fn shell_only(language: &str) -> Option<&str> {
    (!language.contains(['.', '_', '@'])).then_some(language)
}

/// Put the owner's language and time zone where the next session, and the
/// programs started from now on, find them.
pub(crate) fn assert_session_env(s: &GolemSettings) {
    let vars = session_vars(s);
    let path = session_env_path();
    // A link (home-manager's) is not ours to replace.
    if path.is_symlink() {
        debug!("controls: {} is a link; leaving the session's environment alone", path.display());
    } else {
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let new = session_env_text(&old, &vars);
        if new != old {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            crate::persist::write_text("session environment", &path, &new);
        }
    }
    // The programs the session manager starts from now on.
    for (k, v) in &vars {
        let pair = format!("{k}={v}");
        run("systemctl", &["--user", "set-environment", &pair]);
    }
    // A language the shell speaks alone: the programs go back to the
    // system's (a language picked before had been given to them).
    if s.language.as_deref().and_then(shell_only).is_some() {
        run("systemctl", &["--user", "unset-environment", "LANG", "LANGUAGE"]);
    }
}

// --------------------------------------------------------------- language

/// The languages the shell can speak: English, and every catalogue beside
/// the dictionaries (`<data-dir>/i18n/<tag>.json`).
pub(crate) fn shell_languages() -> Vec<(String, String)> {
    let mut langs = vec![("en".to_owned(), "English".to_owned())];
    for tag in crate::i18n::catalogues() {
        let name = crate::i18n::language_name(&tag);
        langs.push((tag, name));
    }
    langs
}

/// The locale a language tag stands for among the system's (`locale -a`):
/// the owner's own country first, then the language's home one.
pub(crate) fn locale_for(tag: &str, available: &[String], current: &str) -> Option<String> {
    let lang = tag.split('_').next().unwrap_or(tag);
    // A catalogue of a country's own wording names its country (pt_PT,
    // es_ES); plain Portuguese is Brazil's (its catalogue is).
    let named = match tag {
        "pt" => "BR",
        _ => tag.split('_').nth(1).unwrap_or_default(),
    };
    let utf8 = |l: &&String| l.to_lowercase().ends_with("utf8") || l.to_lowercase().ends_with("utf-8");
    // Plain Spanish is Latin America's: never Spain's locale, whose catalogue
    // (es_ES) would be laid over it and say "computador".
    let not_spain = |l: &&String| tag != "es" || l.split(['_', '.']).nth(1) != Some("ES");
    let mine: Vec<&String> =
        available.iter().filter(utf8).filter(|l| l.split('_').next() == Some(lang)).filter(not_spain).collect();
    let country = current.split(['_', '.']).nth(1).unwrap_or_default();
    let home = match lang {
        "en" => "US",
        "es" => "MX",
        "pt" => "BR",
        "fr" => "FR",
        "de" => "DE",
        "it" => "IT",
        _ => "",
    };
    let pick = |c: &str| mine.iter().find(|l| !c.is_empty() && l.split(['_', '.']).nth(1) == Some(c));
    pick(named).or_else(|| pick(country)).or_else(|| pick(home)).or(mine.first()).map(|l| {
        // `locale -a` writes `es_ES.utf8`; the environment wants `.UTF-8`.
        let base = l.split('.').next().unwrap_or(l);
        format!("{base}.UTF-8")
    })
}

fn language_now() -> String {
    GolemSettings::load()
        .language
        .or_else(|| std::env::var("LANG").ok())
        .unwrap_or_else(|| "en_US.UTF-8".into())
}

// ----------------------------------------------------------- default apps

/// The kinds of thing a default app is chosen for: (caption, the MIME type
/// that stands for the kind, every type set with it).
const KINDS: [(&str, &str, &[&str]); 6] = [
    ("Web browser", "x-scheme-handler/https", &["x-scheme-handler/http", "x-scheme-handler/https", "text/html"]),
    ("Files", "inode/directory", &["inode/directory"]),
    ("Pictures", "image/png", &["image/png", "image/jpeg", "image/webp", "image/gif"]),
    ("Documents", "application/pdf", &["application/pdf"]),
    ("Text", "text/plain", &["text/plain"]),
    ("Video", "video/mp4", &["video/mp4", "video/x-matroska", "video/webm"]),
];

/// The apps that can open a type, as (desktop id, name).
fn handlers(mime: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/share".into());
    let home = std::env::var("XDG_DATA_HOME")
        .unwrap_or_else(|_| format!("{}/.local/share", std::env::var("HOME").unwrap_or_default()));
    for dir in std::iter::once(home.as_str()).chain(dirs.split(':')) {
        let apps = std::path::Path::new(dir).join("applications");
        for e in std::fs::read_dir(&apps).into_iter().flatten().flatten() {
            let id = e.file_name().to_string_lossy().into_owned();
            if !id.ends_with(".desktop") || found.iter().any(|(i, _)| *i == id) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
            if let Some(name) = desktop_handles(&text, mime) {
                found.push((id, name));
            }
        }
    }
    found.sort_by_key(|a| a.1.to_lowercase());
    found
}

/// The name of a desktop entry if it opens `mime` and is meant to be seen.
pub(crate) fn desktop_handles(text: &str, mime: &str) -> Option<String> {
    let mut name = None;
    let mut handles = false;
    let mut main = false;
    for l in text.lines() {
        if l.starts_with('[') {
            main = l == "[Desktop Entry]";
            continue;
        }
        if !main {
            continue;
        }
        if let Some(v) = l.strip_prefix("Name=") {
            name.get_or_insert_with(|| v.to_owned());
        } else if let Some(v) = l.strip_prefix("MimeType=") {
            handles = v.split(';').any(|m| m == mime);
        } else if l == "NoDisplay=true" || l == "Hidden=true" {
            return None;
        }
    }
    name.filter(|_| handles)
}

// -------------------------------------------------------------- wallpaper

pub(crate) fn wallpaper_dir() -> std::path::PathBuf {
    // (`WAVERUNNER_WALLPAPER_DIR`: another folder, for a test rig.)
    if let Some(dir) = std::env::var_os("WAVERUNNER_WALLPAPER_DIR").filter(|d| !d.is_empty()) {
        return std::path::PathBuf::from(dir);
    }
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Pictures/Wallpapers")
}

/// The program that puts a picture on the desktop (`awww`, once `swww`).
fn wallpaper_tool() -> Option<&'static str> {
    ["awww", "swww"].into_iter().find(|t| crate::launch::on_path(t))
}

/// The program that plays what moves as the desktop's picture.
const VIDEO_TOOL: &str = "mpvpaper";

/// Where it is: the one named by `WAVERUNNER_MPVPAPER` (the dev launcher
/// builds one and names it, as it does the speech engine), else the one on
/// the PATH (an installed Golem's). `None`: this computer has none.
fn video_tool() -> Option<String> {
    if let Some(named) = std::env::var("WAVERUNNER_MPVPAPER").ok().filter(|p| std::path::Path::new(p).is_file()) {
        return Some(named);
    }
    crate::launch::on_path(VIDEO_TOOL).then(|| VIDEO_TOOL.to_owned())
}

fn is_video_ext(ext: &str) -> bool {
    matches!(ext, "mp4" | "webm" | "mkv" | "mov" | "m4v")
}

/// Whether the wallpaper at `path` is a video, and whether it moves at all
/// (a video, or a GIF).
pub(crate) fn wallpaper_is_video(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| is_video_ext(&e.to_lowercase()))
}

pub(crate) fn wallpaper_moves(path: &str) -> bool {
    wallpaper_is_video(path) || path.to_lowercase().ends_with(".gif")
}

/// How long the picture program may take over one picture. A still is
/// there in a blink, but an animated GIF is read whole and every frame of
/// it made the screen's size before the program answers: seconds, and a
/// long one many of them. (The four seconds every other program gets ended
/// it mid-work, so no GIF was ever shown — Max, 2026-10-13: "los gif están
/// ahí pero no funcionan".)
const WALLPAPER_PATIENCE: std::time::Duration = std::time::Duration::from_secs(180);

/// How the players of moving wallpapers are found: by their command line
/// (the program's own name is its wrapper's on NixOS). The bracket keeps
/// the pattern from matching the very command that carries it.
const PLAYERS: &str = "[m]pvpaper -f -o";

/// Where the player of a moving wallpaper listens (mpv's own JSON
/// commands). `None`: no runtime directory, or one with a space in its
/// path (the player's options are split at spaces).
fn player_socket() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from)?;
    let socket = dir.join("waverunner-wallpaper.sock");
    (!socket.to_string_lossy().contains(' ')).then_some(socket)
}

/// Hold a moving wallpaper still, or let it go on (the overview shows the
/// desktop nine times over: Max, 2026-10-13, "quiero que el wallpaper se
/// pause en overview"). Nothing playing, or a player started before it
/// listened: nothing happens. Never waits: one short write, on its own
/// thread.
pub(crate) fn wallpaper_pause(paused: bool) {
    HELD.store(paused, std::sync::atomic::Ordering::SeqCst);
    wallpaper_tell(paused);
}

/// Why a moving wallpaper is held (`App::wallpaper_hold`).
pub(crate) const HOLD_OVERVIEW: u8 = 1;
pub(crate) const HOLD_FULLSCREEN: u8 = 2;
pub(crate) const HOLD_SCREEN: u8 = 4;
/// The owner held it from the desktop's menu ("Pause moving wallpaper").
pub(crate) const HOLD_USER: u8 = 8;

/// Whether the wallpaper is held now: a player started meanwhile is told
/// so as soon as it listens.
static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn wallpaper_tell(paused: bool) {
    let Some(socket) = player_socket() else {
        return;
    };
    std::thread::spawn(move || {
        use std::io::Write;
        if let Ok(mut s) = std::os::unix::net::UnixStream::connect(&socket) {
            let _ = s.set_write_timeout(Some(std::time::Duration::from_millis(300)));
            let _ = writeln!(s, r#"{{"command":["set_property","pause",{paused}]}}"#);
        }
    });
}

/// The shader the player of the moving wallpaper wears now (`None`: none).
static GRADED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The Colours slider (or the palette) moved while a moving wallpaper plays:
/// swap its shader in place over the player's socket — `None` takes it off —
/// with no restart. Returns whether that is settled: `true` when it was told
/// (or already wore it, or nothing plays); `false` when a player is there
/// but cannot be told (one started before it listened), and the caller
/// starts the wallpaper again the normal way. For a thread that may wait.
pub(crate) fn wallpaper_grade(shader: Option<&std::path::Path>) -> bool {
    use std::io::{BufRead, Write};
    let want = shader.map(|s| s.to_string_lossy().into_owned());
    if *GRADED.lock().unwrap_or_else(|e| e.into_inner()) == want {
        return true;
    }
    if players().is_empty() {
        return true;
    }
    let Some(socket) = player_socket() else {
        return false;
    };
    let command = match &want {
        Some(file) => serde_json::json!({"command": ["change-list", "glsl-shaders", "set", file]}),
        None => serde_json::json!({"command": ["change-list", "glsl-shaders", "clr", ""]}),
    };
    let timeout = Some(std::time::Duration::from_millis(800));
    let told = (|| {
        let mut s = std::os::unix::net::UnixStream::connect(&socket).ok()?;
        s.set_write_timeout(timeout).ok()?;
        s.set_read_timeout(timeout).ok()?;
        writeln!(s, "{command}").ok()?;
        // (Events may come first; the answer is the line with an error.)
        let mut lines = std::io::BufReader::new(s).lines();
        for _ in 0..20 {
            let line = lines.next()?.ok()?;
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                if let Some(e) = v.get("error") {
                    return Some(e == "success");
                }
            }
        }
        None
    })();
    if told == Some(true) {
        *GRADED.lock().unwrap_or_else(|e| e.into_inner()) = want;
        true
    } else {
        false
    }
}

/// The players of moving wallpapers running now, by process id.
fn players() -> Vec<String> {
    out("pgrep", &["-f", PLAYERS]).map(|found| found.split_whitespace().map(str::to_owned).collect()).unwrap_or_default()
}

/// End these players. Asked first; one that has not gone a moment later is
/// ended outright — a player whose picture is covered may not be listening,
/// and it would play on under the next one (seen in the test compositor,
/// 2026-10-13).
fn end_players(pids: &[String]) {
    if pids.is_empty() {
        return;
    }
    let alive = |pid: &str| std::path::Path::new("/proc").join(pid).exists();
    for pid in pids {
        run("kill", &[pid]);
    }
    for _ in 0..15 {
        if !pids.iter().any(|p| alive(p)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for pid in pids.iter().filter(|p| alive(p)) {
        run("kill", &["-9", pid]);
    }
}

/// A STILL of the moving wallpaper at `path` — its first frame, no wider
/// than a full-HD screen — for the picture program to hold UNDER the
/// player (see `show_wallpaper`). Made once and kept, named by the file and
/// when it last changed. `None`: it could not be made.
pub(crate) fn poster(path: &str) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let changed = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.bytes().chain(meta.len().to_le_bytes()).chain(changed.to_le_bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".cache")))?;
    let dir = cache.join("waverunner/posters");
    let file = dir.join(format!("{h:016x}.png"));
    let name = file.to_string_lossy().into_owned();
    if file.is_file() {
        crate::apps::still_used(&file);
        return Some(name);
    }
    std::fs::create_dir_all(&dir).ok()?;
    let tmp = dir.join(format!("{h:016x}.tmp.png"));
    let tmp_name = tmp.to_string_lossy().into_owned();
    let made = run("ffmpegthumbnailer", &["-i", path, "-o", &tmp_name, "-s", "1920", "-t", "0"])
        && std::fs::rename(&tmp, &file).is_ok();
    if !made {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    Some(name)
}

/// Hand a still to the picture program: `fade` with its second-long fade,
/// else at once.
fn show_still(tool: &str, path: &str, fade: bool) -> bool {
    if !picture_daemon_up(tool) {
        return false;
    }
    let mut cmd = Command::new(tool);
    cmd.args(["img", path, "--transition-type"]);
    if fade {
        cmd.args(["fade", "--transition-duration", "1"]);
    } else {
        cmd.arg("none");
    }
    finish_within(cmd, false, WALLPAPER_PATIENCE).is_some()
}

/// Whether the picture program's daemon answers — started again first when
/// it does not. Golem's autostart starts it once, and nothing brought it back
/// when it went: Max's three screens, 2026-12-05 — a TV coming and going for
/// three minutes ended it, and every picture after that "could not be put
/// up" (and a failed one ended the video playing over it). Started as the
/// autostart starts it, by the compositor: its child, not the dock's, so a
/// dock restarted never takes it along.
fn picture_daemon_up(tool: &str) -> bool {
    let answers = || {
        let mut q = Command::new(tool);
        q.arg("query");
        finish_within(q, false, DAEMON_ASKED).is_some()
    };
    let answers_within = |patience: std::time::Duration| {
        let start = std::time::Instant::now();
        while start.elapsed() < patience {
            std::thread::sleep(std::time::Duration::from_millis(150));
            if answers() {
                return true;
            }
        }
        false
    };
    // (At login the autostart's own may be on its way: never a second one.)
    if answers() || answers_within(DAEMON_GRACE) {
        return true;
    }
    warn!("controls: the picture program ({tool}) was not running; started again");
    crate::hypr::dispatch(&format!("hl.dsp.exec_cmd(\"prlimit --core=1 {tool}-daemon --no-cache\")"));
    if answers_within(DAEMON_PATIENCE) {
        return true;
    }
    warn!("controls: the picture program ({tool}) did not come back");
    false
}

/// How long the picture program is given to answer a question, and to come
/// back when it was started again (`picture_daemon_up`).
const DAEMON_ASKED: std::time::Duration = std::time::Duration::from_secs(2);
const DAEMON_PATIENCE: std::time::Duration = std::time::Duration::from_secs(4);
/// How long one that does not answer is waited for before another is started.
const DAEMON_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// Put the wallpaper at `path` on the desktop. A still goes through the
/// picture program (`fade`: with its second-long fade). What MOVES — a
/// video, and a GIF too — is played by `mpvpaper`, looping and silent, OVER
/// the picture program's picture: it scales on the graphics card and
/// starts at once, where the picture program makes every frame of a GIF
/// the screen's size on the processor first (9 s for a 92-frame GIF on a
/// small screen — Max, 2026-10-13: "takes for ever"). Only a GIF on a
/// computer without `mpvpaper` still goes the slow way.
///
/// NOTHING ELSE IS EVER SEEN IN BETWEEN (Max, 2026-10-13: "suele haber
/// algún wallpaper random en el medio del salto"): the picture under a
/// player was whichever still had been chosen last, and ending the old
/// player before the new one was up showed it. So the new one is up
/// BEFORE the old one goes — a new player starts over the old one, a new
/// still is laid under the old player and only then is that ended — and
/// under every player lies its own first frame (`poster`), so even a
/// player that dies leaves its own picture, not somebody else's.
/// Returns whether it was put: call it from a thread that may wait.
fn show_wallpaper(path: &str, fade: bool) -> bool {
    // (The desktop's names read the new picture: `desktop_ink`.)
    crate::desktop_ink::wallpaper_changed();
    let old = players();
    if wallpaper_moves(path) {
        if let Some(player) = video_tool() {
            // `-f`: it forks and plays on; `*`: every screen. The graphics
            // card decodes where it can (`hwdec`): a 1080p video cost 37 %
            // of a core without it and 5 % with — a wallpaper plays all day.
            // And it listens on a socket of its own, so it can be told to
            // hold still (`wallpaper_pause`).
            let mut how = "no-audio loop-file=inf panscan=1.0 hwdec=auto-safe".to_owned();
            if let Some(socket) = player_socket() {
                let _ = std::fs::remove_file(&socket);
                how.push_str(&format!(" input-ipc-server={}", socket.display()));
            }
            // Under the Colours slider the player grades every frame with
            // the palette's shader (Max, 2026-10-18: "also colour the GIF
            // and animated MP4 wallpapers"). A path with a space cannot be
            // handed over (the options are split at spaces).
            let filter = crate::palette::wall_filter_now();
            let shader = if crate::wall_tint::tintable(path, &filter) { crate::wall_tint::grade_shader(&filter) } else { None }
                .filter(|s| !s.to_string_lossy().contains([' ', ':']));
            if let Some(shader) = &shader {
                how.push_str(&format!(" glsl-shaders={}", shader.display()));
            }
            *GRADED.lock().unwrap_or_else(|e| e.into_inner()) = shader.map(|s| s.to_string_lossy().into_owned());
            if !run(&player, &["-f", "-o", &how, "*", path]) {
                return false;
            }
            // Its first frame is on the screen in a moment; then the old
            // player goes, and its own still is laid under it.
            if !old.is_empty() {
                std::thread::sleep(PLAYER_UP);
                end_players(&old);
            }
            if let (Some(tool), Some(still)) = (wallpaper_tool(), poster(path)) {
                show_still(tool, &still, false);
            }
            // (Started while the wallpaper is held: it holds too. By now it
            // has had the time to open its socket.)
            if HELD.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(300));
                wallpaper_tell(true);
            }
            return true;
        }
        if wallpaper_is_video(path) {
            return false;
        }
    }
    let Some(tool) = wallpaper_tool() else {
        return false;
    };
    // Under a player the still is laid unseen (no fade to see), and shows
    // when the player goes — only once it is there: a still that could not be
    // put up leaves the player playing (it had ended a video for nothing).
    let shown = show_still(tool, path, fade && old.is_empty());
    if shown {
        end_players(&old);
    }
    shown
}

/// How long a player just started is given to put its first frame up
/// before the one it replaces is ended.
const PLAYER_UP: std::time::Duration = std::time::Duration::from_millis(450);

/// A wallpaper was picked: it is put up on a thread of its own, so a GIF's
/// seconds of preparation hold up neither the settings nor a later pick,
/// and remembered once it is up. A newer pick overtakes an older one still
/// being prepared (`WALLPAPER_PICK`: only the newest is remembered).
pub(crate) fn pick_wallpaper(path: String) {
    static WALLPAPER_PICK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mine = WALLPAPER_PICK.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    *WALLPAPER_WANT.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.clone());
    let spawned = std::thread::Builder::new().name("wallpaper".into()).spawn(move || {
        // One at a time; a pick overtaken while it waited is not put up.
        let _one = WALLPAPER_ONE.lock().unwrap_or_else(|e| e.into_inner());
        let newest = || WALLPAPER_PICK.load(std::sync::atomic::Ordering::SeqCst) == mine;
        if !newest() {
            return;
        }
        // (Under the Wallpaper page's Colours slider a still goes up as its
        // tinted copy; `path`, what is reported back and saved, stays the
        // original.)
        let up = crate::wall_tint::for_display(&path);
        if !newest() {
            return;
        }
        let shown = show_wallpaper(&up, true);
        if !shown {
            warn!("controls: the wallpaper {path:?} could not be put up");
        }
        if !newest() {
            return;
        }
        // Up (or not): the worker saves it and reads the setting again, so
        // the box shows what is true now.
        let key = if shown { "wallpaper-saved" } else { "wallpaper-failed" };
        if let Some(door) = TO_WORKER.get() {
            // (Read again as the box it is shown in: `box_of`.)
            let cmd = ControlCommand::Set { label: box_of("Wallpaper"), key, value: path, ui: UiFacts::default() };
            let _ = door.lock().unwrap_or_else(|e| e.into_inner()).send(cmd);
        }
    });
    if let Err(e) = spawned {
        warn!("controls: no thread for the wallpaper: {e}");
    }
}

/// The wallpaper now: the one being put up, else the one saved.
pub(crate) fn wallpaper_now() -> Option<String> {
    WALLPAPER_WANT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .or_else(|| GolemSettings::load().wallpaper)
}

/// THE DESKTOP'S "Next wallpaper" (Max, 2026-10-21, mockup v52: "just
/// happens"): the picture after the one up now in Pictures/Wallpapers, round,
/// put up as a pick of it in the Wallpaper box would be (it ends following
/// the colours). Which one, if any.
pub(crate) fn next_wallpaper() -> Option<String> {
    let all = wallpaper_files();
    if all.is_empty() {
        return None;
    }
    let now = wallpaper_now();
    let next = now
        .and_then(|n| all.iter().position(|p| *p == n))
        .map_or(0, |i| (i + 1) % all.len());
    let path = all[next].clone();
    let pick = path.clone();
    crate::wall_follow::picked_other(move || pick_wallpaper(pick));
    Some(path)
}

/// Whether a wallpaper is picked and not yet up and saved.
pub(crate) fn wallpaper_pending() -> bool {
    WALLPAPER_WANT.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// THE FIRST TILE of the wallpaper box (Max, 2026-10-18): the palette in use,
/// as its card, "Follows your colours" — lit while the wallpaper does. With
/// Dynamic in use (its colours are made FROM the wallpaper, so the wallpaper
/// cannot be made from them) it is Dynamic's wheel and says "Choose a palette
/// to use this". Its `value` is the picture shown on it: the box finds a
/// pick of it by where that picture lives (`wall_follow::is_tile`). `None`
/// until the card is drawn (it is, here, on the worker).
fn follow_tile(following: bool) -> Option<Choice> {
    let (text, card, on) = match crate::palette::swatch_in_use() {
        Some(swatch) => (tr("Follows your colours"), crate::palette_card::ensure(&swatch)?, following),
        None => (tr("Choose a palette to use this"), crate::palette_card::wheel(crate::palette::shell_dark())?, false),
    };
    Some(Choice { caption: true, ..choice(text, on, card.to_string_lossy()) })
}

/// The most pictures shown: three pages of the wall (`panel.rs`
/// `TILES_PER_PAGE`).
const MAX_PICTURES: usize = 3 * crate::panel::TILES_PER_PAGE;

/// The wallpapers the box will show, as paths (one look at the folder:
/// quick enough for whoever asks).
/// What the lock screen may stand on (Controls → Lock screen → A picture):
/// the wallpapers' folder, stills and what moves — the lock screen plays a
/// GIF or a film itself, with or without the desktop's film player.
pub(crate) fn lock_pictures() -> Vec<std::path::PathBuf> {
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(wallpaper_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_str().is_some_and(|s| crate::palette::lock_still_ok(s) || crate::palette::lock_live_ok(s)))
        .collect();
    found.sort();
    found.truncate(MAX_PICTURES);
    found
}

pub(crate) fn wallpaper_files() -> Vec<String> {
    if wallpaper_tool().is_none() {
        return Vec::new();
    }
    pictures().iter().take(MAX_PICTURES).map(|p| p.to_string_lossy().into_owned()).collect()
}

fn pictures() -> Vec<std::path::PathBuf> {
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(wallpaper_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            // Stills, and what moves: an animated GIF is the picture
            // program's own to play; a video is played by `mpvpaper`, so
            // videos are listed only where that is installed.
            p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                let e = e.to_lowercase();
                matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif")
                    || (is_video_ext(&e) && video_tool().is_some())
            })
        })
        .collect();
    found.sort();
    found
}

// ------------------------------------------------------------------- read

/// Read the setting `label` as it is now.
pub(crate) fn read(label: &'static str, ui: &UiFacts, zone: &mut ZonePick) -> ControlView {
    let mut view = ControlView { label, ..Default::default() };
    match label {
        "Wi-Fi" => match wifi_state() {
            Some((on, name)) => {
                view.subtitle = match (on, name) {
                    (false, _) => tr("Wi-Fi is off").to_owned(),
                    (true, Some(n)) => tr("Connected to {name}").replace("{name}", &n),
                    (true, None) => tr("Not connected").to_owned(),
                };
                view.groups.push(on_off(None, "wifi", on));
            }
            None => view.subtitle = tr("This computer has no Wi-Fi.").to_owned(),
        },
        "Bluetooth" => match bt_powered() {
            Some(on) => {
                view.subtitle = tr(if on { "Bluetooth is on" } else { "Bluetooth is off" }).to_owned();
                view.groups.push(on_off(None, "bluetooth", on));
                if ui.has_bt {
                }
            }
            None => view.subtitle = tr("This computer has no Bluetooth.").to_owned(),
        },
        "Sound output" => read_devices(&mut view, "Audio/Sink", "sink", "Nothing to play sound through."),
        "Volume" => match level_group("Volume", "volume", "@DEFAULT_AUDIO_SINK@") {
            Some((levels, mute, level, muted)) => {
                view.subtitle = if muted { tr("Muted").to_owned() } else { format!("{:.0}%", level * 100.0) };
                view.groups.push(Group { caption: None, ..levels });
                view.groups.push(mute);
                // EACH APP PLAYING (2026-11-06): its own slider, the level
                // sent with the stream's id.
                for (id, name, level) in app_streams().into_iter().take(APP_STREAMS) {
                    let mut g = slider("app-volume", (level * 100.0).round().clamp(0.0, 100.0) as u8);
                    g.caption = Some(format!("{name} · {:.0}%", level * 100.0));
                    for c in &mut g.choices {
                        c.value = format!("{id}:{}", c.value);
                    }
                    view.groups.push(g);
                }
            }
            None => view.subtitle = tr("Nothing to play sound through.").to_owned(),
        },
        "Microphone" => {
            read_devices(&mut view, "Audio/Source", "source", "No microphone.");
            if let Some((levels, mute, _, _)) = level_group("Level", "mic-level", "@DEFAULT_AUDIO_SOURCE@") {
                view.groups.push(levels);
                view.groups.push(mute);
            }
        }
        // ONE PAGE for how everything looks (Max, 2026-10-15): the look, where
        // the colours go, then the palettes — the Dynamic one (made from the
        // wallpaper; the shell keeps reading the screen place by place) first.
        "Colours" if EDITOR.lock().is_ok_and(|g| g.is_some()) => {
            let e = EDITOR.lock().ok().and_then(|g| g.clone()).unwrap_or(Editor { soul: [[0; 3]; 6], cur: 0, hue: 0.0, name: String::new(), editing: None, dirty: false, armed: false });
            view.subtitle = tr("Pick a place, then its colour. Each goes exactly there.").to_owned();
            // A new one, or one of the owner's to change: words as the
            // sections' (only once there is one of theirs).
            let own = own_palettes();
            if !own.is_empty() {
                let mut which = vec![choice(tr("New"), e.editing.is_none(), "new")];
                which.extend(own.into_iter().map(|(id, name)| choice(name, e.editing.as_deref() == Some(id.as_str()), id)));
                view.groups.push(Group { centred: true, ..group(None, "colors-edit-which", 0.0, which) });
            }
            // (No "Web": the web wears the Ground, as with every palette, and
            // the Web section's sliders take it from there — a place of its
            // own here went nowhere.)
            let roles = crate::palette_gen::ROLES
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != crate::palette_gen::WEB_ROLE)
                .map(|(i, r)| Choice { swatch: vec![e.soul[i]], ..choice(tr(r), i == e.cur, i.to_string()) })
                .collect();
            view.groups.push(group(None, "colors-edit-role", 104.0, roles));
            let mut cells = Vec::new();
            for row in 0..FIELD_ROWS {
                for col in 0..FIELD_COLS {
                    let c = field_colour(col, row, e.hue);
                    let v = format!("#{}", crate::palette::hex(c));
                    cells.push(Choice { swatch: vec![c], ..choice(String::new(), c == e.soul[e.cur], v) });
                }
            }
            view.groups.push(Group { cells: FIELD_COLS, ..group(None, "colors-edit-colour", 0.0, cells) });
            let hues = (0..HUES)
                .map(|k| {
                    let h = 360.0 * k as f32 / HUES as f32;
                    let c = crate::palette::tint::hue(k as f32 / HUES as f32);
                    let d = (h - e.hue).abs();
                    let near = d.min(360.0 - d) <= 180.0 / HUES as f32;
                    Choice { swatch: vec![c], ..choice(String::new(), near, format!("{h:.0}")) }
                })
                .collect();
            view.groups.push(Group { cells: HUES, ..group(None, "colors-edit-hue", 0.0, hues) });
            // The place's colour typed as #rrggbb, and the palette's name.
            // (One row: the box must fit a 900 px screen.)
            let hex = field("colors-edit-hex", &format!("#{}", crate::palette::hex(e.soul[e.cur])), "", 240.0);
            let name = field("colors-edit-name", &e.name, tr("Name it (click to type)"), 240.0);
            let both = vec![
                Choice { value: "colors-edit-hex".to_owned(), ..hex.choices[0].clone() },
                Choice { value: "colors-edit-name".to_owned(), ..name.choices[0].clone() },
            ];
            view.groups.push(Group { field: true, ..group(None, "colors-edit-text", 240.0, both) });
            // (The owner's own palette can go to the Bin — the way back is there.)
            let mut buttons = vec![choice(tr("Cancel"), false, "cancel"), choice(tr("Save"), false, "save")];
            if e.editing.is_some() {
                buttons.insert(0, choice(tr("Bin"), false, "bin"));
            }
            view.groups.push(Group { buttons: true, ..group(None, "colors-edit", 120.0, buttons) });
        }
        // THE APPS PAGE (the Colours model, 2026-10-20): the exceptions. The
        // apps as cards with their own icons where the palettes are; under
        // them the chosen one's two choices — the palette or its own colours
        // (a switch), and its look: Dark, Light, or Follow the Apps section.
        "Colours" if APPS_LIST.load(std::sync::atomic::Ordering::Relaxed) => {
            let picked = crate::palette::choice();
            view.subtitle = tr("Some apps need a reload to pick up changes.").to_owned();
            let find = APPS_FIND.lock().map(|f| f.to_lowercase()).unwrap_or_default();
            if ui.apps.len() > APPS_SHOWN || !find.is_empty() {
                view.groups.push(field("colors-apps-find", &find, tr("Search (click to type)"), 320.0));
            }
            let chosen = APP_CHOSEN.lock().ok().and_then(|g| g.clone());
            let tiles = ui
                .apps
                .iter()
                .filter(|(_, name, _)| find.is_empty() || name.to_lowercase().contains(&find))
                .take(APPS_SHOWN)
                .map(|(id, name, entry)| Choice { icon: Some(*entry), hint: app_exception(&picked, id), ..choice(name.clone(), chosen.as_deref() == Some(id.as_str()), id.clone()) })
                .collect();
            view.groups.push(Group { tiles: true, grid_rows: Some(4), ..group(None, "colors-app", 110.0, tiles) });
            match chosen.as_deref().and_then(|id| ui.apps.iter().find(|a| a.0 == id)) {
                Some((id, name, _)) => {
                    let own = picked.skip.contains(id);
                    let look = picked.app_look.get(id).map_or("", String::as_str);
                    // (A look of its own reaches GTK apps and webapps; a Qt app
                    // takes its own colours only — `app_caps`. One set before stays
                    // offered, to be taken back.)
                    let looks_reach = crate::app_caps::of(id) != Some(crate::app_caps::Caps::OwnOnly) || !look.is_empty();
                    view.groups.push(Group { centred: true, ..line(name.clone()) });
                    let colours = if own { tr("Its own colours") } else { tr("The palette") };
                    let about = if looks_reach {
                        format!(
                            "{colours}, {}.",
                            match look {
                                "dark" => tr("always dark"),
                                "light" => tr("always light"),
                                _ => tr("the Apps' look"),
                            }
                        )
                    } else {
                        format!("{colours}.")
                    };
                    view.groups.push(Group { centred: true, ..line(about) });
                    // One line: the look's three words in the middle, the
                    // Colours switch at its left (on: the palette).
                    let looks = if looks_reach {
                        vec![
                            choice(tr("Dark"), look == "dark", format!("{id}:dark")),
                            choice(tr("Light"), look == "light", format!("{id}:light")),
                            choice(tr("Follow"), look.is_empty(), format!("{id}:follow")),
                        ]
                    } else {
                        Vec::new()
                    };
                    view.groups.push(Group { centred: true, hug: true, ..group(None, "colors-app-look", 0.0, looks) });
                    view.groups.push(Group { beside: true, ..on_off(Some("Colours"), "colors-app-colours", !own) });
                }
                None => view.groups.push(Group { centred: true, ..line(tr("Every app follows the Apps section. Pick one to make an exception.").to_owned()) }),
            }
            view.groups.push(Group { centred: true, ..group(None, "colors-apps-list", 0.0, vec![choice(tr("‹ Back"), false, "back")]) });
        }
        // THE COLOURS BOX (the Colours model, 2026-10-20; docs/colours-model.md):
        // the cards first (the palettes, or on Backgrounds the wallpapers), the
        // two tabs under them, this tab's Auto — alone while on, nothing under
        // it — else the sections with Auto (and Ambient while on) at their
        // left, what the section reaches, and its three sliders in a row.
        "Colours" => {
            use crate::palette::Surface;
            let picked = crate::palette::choice();
            let backgrounds = COLOURS_TAB.load(std::sync::atomic::Ordering::Relaxed) == 1;
            // (On the Wallpaper tab the words the Wallpaper box had.)
            view.subtitle = if backgrounds { tr("The pictures in Pictures/Wallpapers.") } else { tr("Some apps need a reload to pick up changes.") }.to_owned();
            let sec = usize::from(COLOURS_SECTION.load(std::sync::atomic::Ordering::Relaxed)).min(SECTIONS.len() - 1);
            if backgrounds {
                wall_cards(&mut view.groups);
            } else {
                palette_cards(&mut view.groups, &picked);
            }
            let tabs = vec![choice(tr("Wallpaper"), backgrounds, "backgrounds"), choice(tr("Colours"), !backgrounds, "colours")];
            view.groups.push(Group { centred: true, ..group(None, "colors-tab", 0.0, tabs) });
            let (s, auto_key, amb_key, about) = if backgrounds {
                (Surface::Wall, "colors-wall-auto", "colors-wall-ambient", "The colours on the wallpaper.")
            } else {
                (SECTIONS[sec].0, "colors-auto", "colors-ambient", SECTIONS[sec].2)
            };
            if picked.auto_of(s) {
                view.groups.push(Group { centred: true, ..on_off(Some("Auto"), auto_key, true) });
            } else {
                let sections = if backgrounds { Vec::new() } else { SECTIONS.iter().enumerate().map(|(i, (_, name, _))| choice(tr(name), i == sec, i.to_string())).collect() };
                view.groups.push(Group { centred: true, ..group(None, "colors-section", 0.0, sections) });
                view.groups.push(Group { beside: true, ..on_off(Some("Auto"), auto_key, false) });
                if picked.ambient_of(s) {
                    view.groups.push(Group { beside: true, ..on_off(Some("Ambient"), amb_key, true) });
                }
                view.groups.push(Group { centred: true, ..line(tr(about).to_owned()) });
                colour_row(&mut view.groups, &picked, s);
                // The way to the apps' exceptions: under the Apps section's
                // sliders — its line kept on the other sections, empty, so the
                // box and its cards stay put as the sections change.
                if s == Surface::Apps {
                    view.groups.push(Group { centred: true, ..group(None, "colors-apps-list", 0.0, vec![choice(tr("Apps"), false, "list")]) });
                } else if !backgrounds {
                    view.groups.push(Group { spacer: true, ..group(None, "", 0.0, Vec::new()) });
                }
            }
        }
        "Brightness" => match brightness() {
            Some(now) => {
                view.subtitle = format!("{:.0}%", now * 100.0);
                let lit = nearest(&BRIGHT, now);
                let levels = BRIGHT
                    .iter()
                    .enumerate()
                    .map(|(i, l)| choice(format!("{:.0}%", l * 100.0), i == lit, format!("{:.0}", l * 100.0)))
                    .collect();
                view.groups.push(group(None, "brightness", 76.0, levels));
            }
            None => view.subtitle = tr("This screen sets its own brightness.").to_owned(),
        },
        "Night light" => {
            let k = if ui.night_k == 0 { crate::screen::NEUTRAL_K } else { ui.night_k };
            let stops: [(u32, &str); 4] =
                [(crate::screen::NEUTRAL_K, "Off"), (5000, "Warm"), (4000, "Warmer"), (3000, "Warmest")];
            let lit = stops.iter().enumerate().min_by_key(|(_, (s, _))| s.abs_diff(k)).map_or(0, |(i, _)| i);
            view.subtitle = tr("A warmer screen is easier on the eyes at night.").to_owned();
            view.groups.push(group(
                None,
                "night",
                110.0,
                stops.iter().enumerate().map(|(i, (s, name))| choice(tr(name), i == lit, s.to_string())).collect(),
            ));
            // BY ITSELF (2026-11-06): on at dusk, off at dawn, at the warmth
            // chosen above (the sun's place comes from the time zone).
            let s = GolemSettings::load();
            let mut auto = on_off(Some("At night"), "night-auto", s.night_auto == Some(true));
            if let Some(on) = auto.choices.first_mut() {
                let warm = s.night_k.unwrap_or(crate::screen::NIGHT_DEFAULT_K);
                let name = stops.iter().find(|(k, _)| *k == warm).map_or("Warmer", |(_, n)| n);
                on.hint = Some(fill(tr("From dusk to dawn, {warmth}."), &[("warmth", &tr(name).to_lowercase())]));
            }
            view.groups.push(auto);
        }
        "Notifications" => {
            view.subtitle = tr(if ui.dnd {
                "Do not disturb is on: nothing pops up."
            } else {
                "Notifications show as they arrive."
            })
            .to_owned();
            view.groups.push(on_off(Some("Do not disturb"), "dnd", ui.dnd));
            // QUIET HOURS (2026-11-06): nothing pops up at night.
            let dock = crate::settings::Settings::load();
            view.groups.push(on_off(Some("Quiet at night"), "notif-hours", dock.notif_quiet_hours));
            if dock.notif_quiet_hours {
                let (from, to) = (dock.notif_quiet_from.unwrap_or(crate::notif::QUIET_FROM), dock.notif_quiet_to.unwrap_or(crate::notif::QUIET_TO));
                let hour = |h: u8| format!("{h}:00");
                let froms = [20u8, 21, 22, 23, 0].iter().map(|h| choice(hour(*h), *h == from, h.to_string())).collect();
                view.groups.push(Group { labelled: true, ..group(Some("From"), "notif-hours-from", 0.0, froms) });
                let tos = [6u8, 7, 8, 9, 10].iter().map(|h| choice(hour(*h), *h == to, h.to_string())).collect();
                view.groups.push(Group { labelled: true, ..group(Some("Until"), "notif-hours-to", 0.0, tos) });
            }
            // QUIET APPS (2026-11-06): each app that has sent one, lit while
            // its notifications pop up; a click makes it quiet (they wait in
            // the bell) or lets it pop again.
            if !ui.notif_apps.is_empty() {
                let quiet = crate::settings::Settings::load().notif_quiet;
                let words = ui.notif_apps.iter().map(|(key, name)| choice(name.clone(), !quiet.contains(key), key.clone())).collect();
                view.groups.push(Group { labelled: true, ..group(Some("Pops up from"), "notif-app", 0.0, words) });
                view.groups.push(Group { centred: true, ..line(tr("A quiet app's notifications wait in the bell.").to_owned()) });
            }
        }
        "Keyboard layout" => crate::input_page::keyboard_view(&mut view),
        "Power mode" => match crate::power_profiles::names() {
            Some(names) => {
                let now = crate::power_profiles::active().unwrap_or_default();
                let now = now.as_str();
                let label = |n: &str| match n {
                    "power-saver" => tr("Saver"),
                    "balanced" => tr("Balanced"),
                    _ => tr("Performance"),
                };
                view.subtitle = label(now).to_owned();
                view.groups.push(group(
                    None,
                    "profile",
                    130.0,
                    names.iter().map(|n| choice(label(n), n == now, n.clone())).collect(),
                ));
                if ui.has_battery {
                }
            }
            None => view.subtitle = tr("This computer has one power mode.").to_owned(),
        },
        "Touchpad" => crate::input_page::mouse_view(&mut view),
        "Mouse" => crate::mouse::page::view(&mut view),
        "Accessibility" => crate::access_page::view(&mut view),
        "Lock screen" => crate::idle_page::lock_view(&mut view),
        "Sleep" => crate::idle_page::sleep_view(&mut view),
        "Startup apps" => crate::startup_page::view(&mut view, ui),
        "Your account" => crate::account_page::view(&mut view),
        "VPN" => crate::vpn_page::view(&mut view),
        "Equalizer" => crate::eq_page::view(&mut view),
        "Natural scrolling" => {
            let on = GolemSettings::load().natural_scroll.unwrap_or(true);
            view.subtitle = tr(if on {
                "The page follows your fingers."
            } else {
                "The page moves against your fingers."
            })
            .to_owned();
            view.groups.push(on_off(None, "natural", on));
        }
        // UPDATES, HONEST (the Controls gap audit, 2026-11-06: it said "Up to
        // date" whatever happened): the system's name, when it last updated
        // or how long it has been failing (Golem's own marks, `base/autoupdate.nix`
        // writes them in /var/lib/golem-notices), and Update now — a run of the
        // update service, which the owner may start (`desktop/care.nix`), at
        // once when the system has `golem-update-now.service`.
        "Updates" => {
            view.subtitle = if ui.updates.is_empty() { tr("Up to date").to_owned() } else { ui.updates.clone() };
            view.groups.push(line(os_name()));
            if let Some(said) = update_marks_text() {
                view.groups.push(line(said));
            }
            let running = out("systemctl", &["is-active", "golem-autoupdate.service"]).is_some_and(|s| matches!(s.trim(), "active" | "activating"));
            let word = if running { tr("Updating…") } else { tr("Update now") };
            view.groups.push(Group { buttons: true, ..group(None, "update", 0.0, vec![choice(word, false, "now")]) });
            // HOLD UPDATES: one switch (`held_until`). Its lines are taken
            // from the versions' below: the page does not scroll.
            let mut hold_lines = 0;
            if hold_offered() {
                let now = crate::usage::now_secs() as u64;
                let held = held_until(now);
                match (held, hold_opens(now)) {
                    // A hold does not follow a hold: said, where a switch
                    // would be one the system refuses.
                    (None, Some(from)) => {
                        let days = from.saturating_sub(now).div_ceil(86_400);
                        view.groups.push(line(if days <= 1 {
                            tr("Updates can be held again after the next update, or tomorrow.").to_owned()
                        } else {
                            fill(tr("Updates can be held again after the next update, or in {days} days."), &[("days", &days)])
                        }));
                        hold_lines = 1;
                    }
                    _ => {
                        // A switch row; while it holds, how long still, under it.
                        let mut hold = on_off(Some("Hold updates"), "update-hold", held.is_some());
                        if let (Some(until), Some(on)) = (held, hold.choices.first_mut()) {
                            on.hint = Some(held_text(until, now));
                        }
                        view.groups.push(hold);
                        hold_lines = if held.is_some() { 2 } else { 1 };
                    }
                }
            }
            // GO BACK (2026-11-16): the version before the one running, and
            // a way to it that is asked once. Only where the system can do
            // it and there is one to go back to.
            if let Some(made) = go_back_offer() {
                let when = crate::card::model::when_text(made, crate::usage::now_secs() as u64);
                if go_back_asked() {
                    view.groups.push(Group { centred: true, ..line(fill(tr("Go back to the version made {when}?"), &[("when", &when)])) });
                    view.groups.push(Group { centred: true, ..line(tr("The computer restarts. Your files stay as they are.").to_owned()) });
                    view.groups.push(Group { centred: true, ..line(tr("Golem skips this update and waits for a newer one.").to_owned()) });
                    view.groups.push(Group {
                        buttons: true,
                        ..group(None, "go-back", 0.0, vec![choice(tr("Stay on this version"), false, "stay"), choice(tr("Go back and restart"), false, "yes")])
                    });
                } else {
                    view.groups.push(line(fill(tr("The version before this one was made {when}."), &[("when", &when)])));
                    view.groups.push(Group { buttons: true, ..group(None, "go-back", 0.0, vec![choice(tr("Go back to it"), false, "ask")]) });
                }
            }
            // THE VERSIONS KEPT: a line each, newest first. Not while the
            // question stands (it has the page), not with one version only.
            let (versions, older) = versions_here();
            if versions.len() > 1 && !go_back_asked() {
                // (The heading counts them all: the older ones have no line.)
                let all = versions.len() + older;
                view.groups.push(line(fill(tr("Versions kept: {n}"), &[("n", &all)])));
                let now = crate::usage::now_secs() as u64;
                let changes = versions_changes_here();
                // (Two lines a version then: three of them are what the page
                // holds without running under the box's foot; it does not scroll.)
                let shown = if changes.is_empty() { VERSIONS_SHOWN } else { VERSIONS_SHOWN - 1 };
                let shown = shown.saturating_sub(hold_lines).max(1);
                for (n, made, which) in versions.into_iter().take(shown) {
                    let when = crate::card::model::when_text(made, now);
                    let words = match which {
                        Which::Running => tr("Version {n} · {when} · running now"),
                        Which::Next => tr("Version {n} · {when} · starts at the next restart"),
                        Which::Kept => tr("Version {n} · {when}"),
                    };
                    view.groups.push(line(fill(words, &[("n", &n), ("when", &when)])));
                    // What it changed from the one before, under it.
                    if let Some(what) = changes.get(&n) {
                        view.groups.push(line(what.clone()));
                    }
                }
            }
        }
        // How the windows sit and stick. Empty for now: the window controls
        // come here as they are made (Max, 2026-10-14).
        "Tiles" => {
            view.subtitle = tr("How windows sit, stick and line up.").to_owned();
            // THE SPACE BETWEEN WINDOWS (F4.16, 2026-11-18): a slider, 0 to
            // 20 px a stop each (Max: "quiero espacio entre ventanas con un
            // slider"); the edges follow (`display::gaps_of`).
            let gap = GolemSettings::load().gap();
            // (Its name and value over the whole track, as the Colours
            // sliders stand: a long name beside the track ran under it.)
            view.groups.push(Group {
                row: true,
                caption: Some(format!("{} · {gap} px", tr("Space between windows"))),
                mark: Some(crate::display::GOLEM_GAP as f32 / crate::display::GAP_MAX as f32),
                ..slider("tiles-gap", (gap * 100 / crate::display::GAP_MAX) as u8)
            });
            // THE TITLE BARS (Max, 2026-11-18): which windows wear one, the
            // side of their buttons and their colours (`title_bars.rs`).
            crate::title_bars::view(&mut view);
            // THE STANDARD D10: a window out of focus keeps its content as it
            // is unless the person asks for the dimming (off as shipped).
            let dim = GolemSettings::load().dim_unfocused.unwrap_or(false);
            view.groups.push(on_off_of(Some("Dim windows out of focus"), "tiles-dim", dim));
        }
        // THE DOCK AND ITS BOX (Max, 2026-10-20; `launcher_prefs.rs`): the
        // dock's own choices, made on the UI thread (`launcher-*`).
        "Launcher" => {
            use crate::launcher_prefs::{Arrange, Side};
            let s = crate::settings::Settings::load();
            view.subtitle = tr("How the dock comes up and the box opens.").to_owned();
            let mut away = on_off(Some("Stay away"), "launcher-away", s.launcher_away);
            if let Some(on) = away.choices.first_mut() {
                on.hint = Some(
                    tr(match s.launcher_side {
                        Side::Left => "Off the screen until you call it: Super, or the pointer at the left edge.",
                        Side::Bottom => "Off the screen until you call it: Super, or the pointer at the bottom edge.",
                        Side::Right => "Off the screen until you call it: Super, or the pointer at the right edge.",
                    })
                    .to_owned(),
                );
            }
            view.groups.push(away);
            view.groups.push(on_off(Some("Animated icons"), "launcher-motion", !s.launcher_still));
            let sides = Side::ALL.iter().map(|&side| choice(tr(side.word()), side == s.launcher_side, side.value())).collect();
            view.groups.push(Group { labelled: true, ..group(Some("Position"), "launcher-side", 0.0, sides) });
            let ways = Arrange::ALL.iter().map(|&a| choice(tr(a.word()), a == s.launcher_arrange, a.value())).collect();
            view.groups.push(Group { labelled: true, ..group(Some("Arrange apps"), "launcher-arrange", 0.0, ways) });
            // THE BOX'S RECENTS (Max, 2026-10-27): shown or not, and cleared.
            let mut recents = on_off(Some("Recents"), "launcher-recents", !s.launcher_recents_off);
            if let Some(on) = recents.choices.first_mut() {
                on.hint = Some(tr("What an app opened lately, under it when it is alone in the box. Delete takes one away.").to_owned());
            }
            view.groups.push(recents);
            if !s.launcher_recents_off {
                // (Just cleared: it says so for a while.)
                let cleared = crate::usage::now_secs() - crate::web_actions::Forgot::load().since < 60.0;
                let word = if cleared { tr("Recents cleared") } else { tr("Clear recents") };
                view.groups.push(Group { buttons: true, ..group(None, "launcher-recents-clear", 0.0, vec![choice(word, false, "clear")]) });
            }
            // Only with more than one monitor: the ones that are not the
            // main one, each lit while the launcher is on it.
            let others = crate::launcher_prefs::others(&crate::display::monitors());
            if !others.is_empty() {
                let screens = others
                    .into_iter()
                    .map(|(key, name, at)| {
                        let at = match at {
                            "above" => tr("above"),
                            "below" => tr("below"),
                            "left" => tr("left"),
                            _ => tr("right"),
                        };
                        choice(format!("{name} ({at})"), !s.launcher_screens_off.contains(&key), key)
                    })
                    .collect();
                view.groups.push(Group { labelled: true, ..group(Some("Other monitors"), "launcher-screen", 0.0, screens) });
            }
            view.groups.push(Group {
                centred: true,
                ..line(tr("Press Ctrl + or Ctrl − while the launcher is open to change the icon size.").to_owned())
            });
        }
        "Monitors" => crate::monitors_page::view(&mut view),
        "Printers" => crate::printers_page::view(&mut view),
        "Shortcuts" => crate::shortcuts_page::view(&mut view),
        "Screenshots" => crate::shots_page::view(&mut view),
        "Filters" => crate::filters_page::view(&mut view),
        "Games" => crate::games_page::view(&mut view, ui.game.as_ref()),
        "AI" => crate::ai_page::view(&mut view),
        "Rounded corners" => crate::corners::view(&mut view),
        "About StandardOS" => {
            view.subtitle = os_name();
            view.groups.extend(machine_lines().into_iter().map(line));
        }
        "Battery" => match battery_line() {
            Some(text) => {
                view.subtitle = text;
                if let Some(limit) = charge_limit() {
                    view.groups.push(group(
                        Some("Stop charging at"),
                        "charge-limit",
                        96.0,
                        vec![choice("80%", limit, "on"), choice("100%", !limit, "off")],
                    ));
                }
                if ui.has_battery {
                }
            }
            None => view.subtitle = tr("No battery in this computer").to_owned(),
        },
        "Privacy" => {
            let recording = parse_recording(&sound_dump());
            let camera = camera_in_use();
            view.subtitle = match (recording.is_empty(), camera) {
                (true, false) => tr("Nothing is using the microphone or the camera.").to_owned(),
                (true, true) => tr("The camera is in use.").to_owned(),
                (false, cam) => {
                    let who = recording.join(", ");
                    let text = tr("The microphone is in use by {apps}.").replace("{apps}", &who);
                    if cam { format!("{text} {}", tr("The camera is in use.")) } else { text }
                }
            };
            if let Some((_, muted)) =
                out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"]).and_then(|t| parse_volume(&t))
            {
                view.groups.push(group(
                    Some("Microphone"),
                    "mic-mute",
                    110.0,
                    vec![choice(tr("On"), !muted, "off"), choice(tr("Muted"), muted, "on")],
                ));
            }
        }
        "Time zone" => {
            read_zone(&mut view, zone);
            // THE CLOCK (2026-11-06): twenty-four hours, or twelve with am/pm.
            let twelve = GolemSettings::load().clock_12h == Some(true);
            let ways = vec![choice(tr("24 hours"), !twelve, "24"), choice(tr("12 hours"), twelve, "12")];
            view.groups.push(Group { labelled: true, ..group(Some("Clock"), "clock", 0.0, ways) });
        }
        "Language" => {
            let now = language_now();
            let langs = shell_languages();
            // The catalogue in use: a country's own (pt_PT) when there is
            // one, else its language's (es_BO → es).
            let full = now.split('.').next().unwrap_or("en");
            let now_lang = if langs.iter().any(|(t, _)| t == full) {
                full.to_owned()
            } else {
                full.split('_').next().unwrap_or("en").to_owned()
            };
            view.subtitle = if shell_only(&now).is_some_and(|t| t != "en") {
                tr("The language StandardOS speaks. Apps keep theirs: this computer does not have this one for them.")
            } else {
                tr("The language StandardOS speaks. Apps follow the next time they open.")
            }
            .to_owned();
            view.groups.push(group(
                None,
                "language",
                150.0,
                langs.iter().map(|(tag, name)| choice(name.clone(), *tag == now_lang, tag.clone())).collect(),
            ));
        }
        "Default apps" => {
            view.subtitle = tr("What opens each kind of thing.").to_owned();
            for (caption, mime, _) in KINDS {
                let apps = handlers(mime);
                if apps.is_empty() {
                    continue;
                }
                let now = out("xdg-mime", &["query", "default", mime]).unwrap_or_default();
                let now = now.trim();
                view.groups.push(group(
                    Some(caption),
                    kind_key(mime),
                    190.0,
                    apps.iter().take(6).map(|(id, name)| choice(short(name, 20), id == now, id.clone())).collect(),
                ));
            }
        }
        "Wallpaper" => {
            let found = pictures();
            let want = WALLPAPER_WANT.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let settings = GolemSettings::load();
            // (A picture on its way up is the one in use: following, if it is
            // one of the colours' own.)
            let following = want.as_deref().map_or(settings.wallpaper_follows, crate::wall_follow::is_wall);
            let now = want.or(settings.wallpaper);
            view.subtitle = if found.is_empty() {
                tr("Put pictures in Pictures/Wallpapers to choose one here.").to_owned()
            } else if wallpaper_tool().is_none() {
                tr("This computer cannot change its wallpaper yet.").to_owned()
            } else {
                tr("The pictures in Pictures/Wallpapers.").to_owned()
            };
            if wallpaper_tool().is_some() {
                // COLOURS (Max, 2026-10-18: "a slider at the top of the
                // wallpaper page, that says 'Colours'"): the pictures, and
                // the one up, through the palette in use. 0 = as they are.
                let tint = crate::palette::choice().wallpaper_tint.unwrap_or(0).min(100);
                view.groups.push(Group { caption: Some(format!("{} · {tint}", tr("Colours"))), ..slider("colors-wallpaper", tint) });
                // THE FIRST TILE: the palette in use, "Follows your colours"
                // (Max, 2026-10-18). Even with no picture in the folder: the
                // colours need none.
                let mut choices: Vec<Choice> = follow_tile(following).into_iter().collect();
                choices.extend(found.iter().take(MAX_PICTURES).map(|p| {
                    let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let path = p.to_string_lossy().into_owned();
                    choice(short(&name.replace(['-', '_'], " "), 18), now.as_deref() == Some(path.as_str()), path)
                }));
                if !choices.is_empty() {
                    view.groups.push(Group { tiles: true, ..group(None, "wallpaper", 170.0, choices) });
                }
            }
        }
        _ => {}
    }
    view
}

/// The group key of a kind of default app.
fn kind_key(mime: &str) -> &'static str {
    match mime {
        "x-scheme-handler/https" => "default:web",
        "inode/directory" => "default:files",
        "image/png" => "default:pictures",
        "application/pdf" => "default:documents",
        "text/plain" => "default:text",
        _ => "default:video",
    }
}

/// The battery's charge limit, where it can be set: whether it is held at 80%
/// (`charge_limit` knows both kinds of battery and asks UPower).
fn charge_limit() -> Option<bool> {
    crate::charge_limit::read(&crate::sys::battery_dir()?)
}

// ------------------------------------------------------------------ apply

/// What a pick changed beyond the setting itself.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Applied {
    Done,
    /// The shell's own language: `App` loads its strings again.
    Language,
    /// The time zone: `App` moves its own clocks.
    Zone(String),
}

/// Take the chosen time zone as this process's own, so the shell's clocks
/// show it. At start it runs before any thread exists. Later (a pick in the
/// panel) it runs on the loop: the environment is only ever read by the C
/// library's clock calls, which take its lock, and written here.
pub(crate) fn adopt_zone(zone: Option<&str>) {
    let Some(zone) = zone.filter(|z| z.contains('/') && z.chars().all(|c| c.is_ascii_alphanumeric() || "/_-+".contains(c)))
    else {
        return;
    };
    if let Some(d) = zone_dir() {
        std::env::set_var("TZDIR", d);
    }
    std::env::set_var("TZ", zone);
    extern "C" {
        fn tzset();
    }
    // SAFETY: `tzset` reads `TZ` and sets the C library's zone, under its lock.
    unsafe { tzset() };
}

/// Where the zone files live: `$TZDIR` when it is a directory, else NixOS's
/// /etc/zoneinfo, else the FHS place. glibc has no built-in directory on
/// NixOS, so a session carrying `TZ=America/…` without `TZDIR` read every
/// clock as UTC (the bar said 19:37 at 16:37 on 2026-10-20).
pub(crate) fn zone_dir() -> Option<String> {
    zone_dir_among(std::env::var("TZDIR").ok().as_deref(), &["/etc/zoneinfo", "/usr/share/zoneinfo"])
}

fn zone_dir_among(env: Option<&str>, candidates: &[&str]) -> Option<String> {
    env.filter(|d| std::path::Path::new(d).is_dir())
        .map(str::to_owned)
        .or_else(|| candidates.iter().find(|d| std::path::Path::new(d).is_dir()).map(|d| (*d).to_owned()))
}

/// Carry out a pick of `value` in the group `key`.
pub(crate) fn apply(key: &str, value: &str, zone: &mut ZonePick) -> Applied {
    let on = value == "on";
    match key {
        // Controls → AI and the ask card (`ai_page.rs`): the gate does them.
        k if crate::ai_page::is_key(k) => crate::ai_page::apply(k, value),
        "wifi" => {
            run("nmcli", &["radio", "wifi", value]);
        }
        // As the Bluetooth page's switch does (bt.rs `Power`): a radio switched
        // off is BLOCKED too, so it stays off across restarts, and one that is
        // blocked must be lifted before BlueZ powers it.
        "bluetooth" => {
            if on {
                run("rfkill", &["unblock", "bluetooth"]);
                std::thread::sleep(std::time::Duration::from_millis(400));
                run("bluetoothctl", &["power", "on"]);
            } else {
                run("bluetoothctl", &["power", "off"]);
                run("rfkill", &["block", "bluetooth"]);
            }
        }
        "sink" | "source" => {
            run("wpctl", &["set-default", value]);
        }
        // TWO AT ONCE (Golem's sound/both.lua reads golem.both): the two
        // outputs' node names, a line each; "both-off" ends it and makes the
        // output given (its id) the one in use.
        "both" => {
            let names: Vec<String> = value.lines().map(|n| format!("\"{}\"", n.replace(['"', '\\'], ""))).collect();
            let json = format!("{{\"outputs\":[{}]}}", names.join(","));
            run("pw-metadata", &["-n", "default", "0", "golem.both", &json, "Spa:String:JSON"]);
        }
        "both-off" => {
            run("pw-metadata", &["-n", "default", "-d", "0", "golem.both"]);
            if !value.is_empty() {
                run("wpctl", &["set-default", value]);
            }
        }
        "volume" => {
            run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]);
            run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", value]);
        }
        // One output's own volume ("<id> <level>"): with two playing, each
        // of them has its own under the volume of both.
        // (Past 100 % the volume stays whole and the output gets a gain and
        // a soft limiter of its own: out_boost.rs. A line an output; the
        // levels given back to a pair come as "out-levels", so a drag's
        // newest never replaces them.)
        "out-volume" | "out-levels" => {
            for line in value.lines() {
                let Some((id, level)) = line.split_once(' ') else { continue };
                let Ok(level) = level.parse::<f32>() else { continue };
                run("wpctl", &["set-mute", id, "0"]);
                run("wpctl", &["set-volume", id, &format!("{:.3}", level.clamp(0.0, 1.0))]);
                if let Some(params) = crate::out_boost::params(id, level) {
                    run("pw-cli", &["set-param", id, "Props", &params]);
                }
            }
            crate::out_boost::save();
        }
        // An output that is later than it says ("<id> <ms>", a line each):
        // its node is told, and the other of the two is held back by it.
        "out-delays" => {
            for line in value.lines() {
                let Some((id, ms)) = line.split_once(' ') else { continue };
                let Ok(ms) = ms.parse::<u64>() else { continue };
                let params = format!("{{ latencyOffsetNsec = {} }}", ms * 1_000_000);
                run("pw-cli", &["set-param", id, "Props", &params]);
            }
            crate::out_boost::save_late();
        }
        // The two ended: neither keeps its gain past 100 % (ids, a line each).
        "out-boost-off" => {
            for id in value.lines() {
                if let Some(params) = crate::out_boost::params(id, 1.0) {
                    run("pw-cli", &["set-param", id, "Props", &params]);
                }
            }
        }
        "mute" => {
            run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", if on { "1" } else { "0" }]);
        }
        "mic-level" => {
            run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SOURCE@", "0"]);
            run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SOURCE@", value]);
        }
        "mic-mute" => {
            run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SOURCE@", if on { "1" } else { "0" }]);
        }
        "dark" => {
            GolemSettings::change(|s| {
                s.dark = Some(on);
                s.store();
            });
            assert_dark(on);
        }
        "brightness" => {
            run(&crate::launch::system_tool("brightness"), &["set", &format!("{value}%")]);
        }
        "keyboard" => {
            let (layout, variant) = value.split_once(':').unwrap_or((value, ""));
            if valid_xkb(layout) && valid_xkb(variant) && !layout.is_empty() {
                GolemSettings::change(|s| s.set_keyboard(layout, variant));
            } else {
                warn!("controls: not a keyboard layout: {value:?}");
            }
        }
        "profile" => {
            if crate::power_profiles::set(value) {
                crate::power_mode::picked(value);
            }
        }
        "speed" => {
            if let Ok(v) = value.parse::<f64>() {
                GolemSettings::change(|s| s.set_pointer_speed(v.clamp(-1.0, 1.0)));
            }
        }
        "natural" => {
            GolemSettings::change(|s| s.set_natural_scroll(on));
        }
        "tiles-gap" => {
            if let Ok(level) = value.parse::<u32>() {
                GolemSettings::change(|s| s.set_gap(level * crate::display::GAP_MAX / 100));
            }
        }
        "update" => {
            // (A system that has the "now" unit skips the machine's wave;
            // an older one runs the nightly service, which waits its turn.)
            let now = out("systemctl", &["list-unit-files", "golem-update-now.service", "--no-legend"]).is_some_and(|s| s.contains("golem-update-now"));
            let unit = if now { "golem-update-now.service" } else { "golem-autoupdate.service" };
            run("systemctl", &["start", "--no-block", unit]);
        }
        // Hold the updates, or stop holding them: the system's two jobs,
        // waited for, so the page reads the hold they left.
        "update-hold" => {
            let on = value == "on";
            if let Some(file) = hold_rig_file() {
                // (The system's part, played: one window, as its rule has it.)
                let now = crate::usage::now_secs() as u64;
                let window_file = file.with_file_name("update-hold-until.window");
                let window = std::fs::read_to_string(&window_file).ok().and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0);
                if !on {
                    let _ = std::fs::remove_file(&file);
                } else if window > now && window <= now + HOLD_SECS + 3600 {
                    let _ = std::fs::write(&file, format!("{window}\n"));
                } else if hold_opens(now).is_none() {
                    let _ = std::fs::write(&file, format!("{}\n", now + HOLD_SECS));
                    let _ = std::fs::write(&window_file, format!("{}\n", now + HOLD_SECS));
                }
            } else {
                run("systemctl", &["start", if on { HOLD_UNIT } else { RELEASE_UNIT }]);
            }
        }
        // Asked once: the first click only asks, the second (within
        // `GO_BACK_ASKED_FOR`) starts the system's own way back, which
        // restarts the computer (Golem's `desktop/crash-recovery.nix`).
        "go-back" => {
            let asked = GOING_BACK.lock().ok().and_then(|mut g| g.take());
            match value {
                "ask" => {
                    if let Ok(mut g) = GOING_BACK.lock() {
                        *g = Some(std::time::Instant::now());
                    }
                }
                "yes" if asked.is_some_and(|at| at.elapsed() < GO_BACK_ASKED_FOR) => {
                    if std::env::var_os("GOLEM_RIG").is_some() {
                        info!("controls: a rig — would go back to the previous version");
                    } else {
                        info!("controls: going back to the previous version");
                        go_back_start();
                    }
                }
                _ => {}
            }
        }
        "charge-limit" => {
            set_charge_limit(on);
        }
        // An empty value is a click on a folded step: open it again.
        "zone-region" => {
            zone.region = Some(value.to_owned()).filter(|v| !v.is_empty());
            zone.offset = None;
            zone.page = 0;
        }
        "zone-hour" => {
            zone.offset = value.parse().ok();
            zone.page = 0;
        }
        // "More places".
        "zone" if value.is_empty() => zone.page += 1,
        "zone" => {
            let known = zone.zones.as_ref().is_some_and(|z| z.iter().any(|(n, _)| n == value));
            if known {
                GolemSettings::change(|s| {
                    s.time_zone = Some(value.to_owned());
                    s.store();
                    assert_session_env(s);
                });
                *zone = ZonePick { zones: zone.zones.take(), ..Default::default() };
                return Applied::Zone(value.to_owned());
            } else {
                warn!("controls: not a time zone: {value:?}");
            }
        }
        "language" => {
            let available: Vec<String> =
                out("locale", &["-a"]).unwrap_or_default().lines().map(str::to_owned).collect();
            let current = language_now();
            let locale = if value == "en" && available.is_empty() {
                Some("en_US.UTF-8".to_owned())
            } else {
                locale_for(value, &available, &current)
            };
            // No locale for it here (a computer built with a few): the
            // shell speaks it all the same, the programs keep theirs, and
            // the page says so — a pick that did nothing said nothing.
            let locale = locale.or_else(|| {
                let known = shell_languages().iter().any(|(t, _)| t == value);
                if known {
                    info!("controls: this system has no locale for {value:?}; the shell speaks it alone");
                }
                known.then(|| value.to_owned())
            });
            match locale {
                Some(locale) => {
                    GolemSettings::change(|s| {
                        s.language = Some(locale);
                        s.store();
                        assert_session_env(s);
                    });
                    return Applied::Language;
                }
                None => warn!("controls: not a language Golem speaks: {value:?}"),
            }
        }
        "wallpaper" => {
            let path = std::path::Path::new(value);
            if crate::wall_follow::is_tile(value) {
                // The first tile: the wallpaper follows the colours from now
                // (Dynamic in use: it says "Choose a palette to use this", and
                // nothing is done).
                crate::wall_follow::start();
            } else if path.starts_with(wallpaper_dir()) && path.is_file() {
                // (Any other wallpaper ends following.)
                crate::wall_follow::picked_other(|| pick_wallpaper(value.to_owned()));
            }
        }
        // The wallpaper's own thread reporting back (`pick_wallpaper`).
        "wallpaper-saved" | "wallpaper-failed" => {
            // (The wallpaper saved is the ORIGINAL, never a tinted copy.)
            if !crate::wall_tint::saveable(value) {
                return Applied::Done;
            }
            let mut want = WALLPAPER_WANT.lock().unwrap_or_else(|e| e.into_inner());
            if want.as_deref() == Some(value) {
                *want = None;
            }
            drop(want);
            if key == "wallpaper-saved" {
                GolemSettings::change(|s| {
                    s.wallpaper = Some(value.to_owned());
                    s.store();
                });
                // (The lock screen stands on the same picture.)
                crate::palette::lock_screen_refresh();
            }
        }
        // The wallpapers' box was left: what the picture program kept of the
        // GIFs it prepared (hundreds of megabytes each) goes.
        "wallpaper-leave" => {
            if let Some(tool) = wallpaper_tool() {
                run(tool, &["clear-cache"]);
            }
        }
        k if k.starts_with("default:") => {
            if let Some((_, _, types)) = KINDS.iter().find(|(_, mime, _)| kind_key(mime) == k) {
                if value.ends_with(".desktop") && !value.contains('/') {
                    let mut args = vec!["default", value];
                    args.extend(types.iter().copied());
                    run("xdg-mime", &args);
                }
            }
        }
        k if k.starts_with("printers-") => crate::printers_page::apply(k, value),
        k if crate::title_bars::is_key(k) => crate::title_bars::pick(k, value),
        k if k.starts_with("shots-") => {
            crate::shots_page::apply(k, value);
        }
        k if k.starts_with("filters-") => {
            crate::filters_page::apply(k, value);
        }
        "clock" => {
            GolemSettings::change(|s| {
                s.clock_12h = Some(value == "12");
                s.store();
            });
            // (The lock screen's clock reads the same way.)
            crate::palette::lock_screen_refresh();
        }
        "app-volume" => {
            if let Some((id, level)) = value.split_once(':') {
                if id.parse::<u64>().is_ok() && level.parse::<u8>().is_ok_and(|l| l <= 100) {
                    run("wpctl", &["set-volume", id, &format!("{level}%")]);
                }
            }
        }
        k if crate::mouse::page::apply(k, value)
            || crate::input_page::apply(k, value)
            || crate::access_page::apply(k, value)
            || crate::idle_page::apply(k, value)
            || crate::startup_page::apply(k, value)
            || crate::account_page::apply(k, value)
            || crate::vpn_page::apply(k, value)
            || crate::eq_page::apply(k, value) => {}
        _ => debug!("controls: nothing sets {key:?}"),
    }
    Applied::Done
}

/// Hold the battery at 80%, or let it fill (the gear box's own switch;
/// `charge_limit` logs how it went, the read after the pick shows it).
fn set_charge_limit(on: bool) {
    match crate::sys::battery_dir() {
        Some(dir) => {
            crate::charge_limit::set(&dir, on);
        }
        None => warn!("controls: a charge limit asked with no battery"),
    }
}

/// Put the saved choices that live outside the compositor back, at start:
/// the apps' look (the home layer writes its own default at every rebuild)
/// and the session's language and zone.
/// A screen was plugged in: the owner's wallpaper goes up on it too. The
/// picture program does not paint a screen it did not have when it was
/// told (Max's TV stayed a plain colour, 2026-10-21). The same picture on
/// every screen, without a fade, once the program has the new one.
pub(crate) fn reassert_wallpaper() {
    // (Screens that come and go — a TV with no picture went a dozen times in
    // three minutes — ask once, after they rest: only the newest ask runs.)
    static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mine = ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let spawned = std::thread::Builder::new().name("wallpaper-screens".into()).spawn(move || {
        std::thread::sleep(SCREENS_REST);
        if ASKED.load(std::sync::atomic::Ordering::SeqCst) != mine {
            return;
        }
        let s = GolemSettings::load();
        let Some(picture) = crate::wall_follow::login_picture().or(s.wallpaper) else {
            // (No wallpaper chosen: the new screen wears the stand-in too.)
            if let Some(stand_in) = crate::wall_follow::stand_in_picture() {
                show_stand_in(&stand_in, false);
            }
            return;
        };
        if !std::path::Path::new(&picture).is_file() {
            return;
        }
        let up = crate::wall_tint::for_display(&picture);
        let _one = WALLPAPER_ONE.lock().unwrap_or_else(|e| e.into_inner());
        // (A pick on its way has the say.)
        if WALLPAPER_WANT.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
            info!("controls: a screen came; the wallpaper on it too");
            show_wallpaper(&up, false);
        }
    });
    if let Err(e) = spawned {
        warn!("controls: could not put the wallpaper on the new screen: {e}");
    }
}

/// How long the screens must rest before a new one gets the wallpaper
/// (`reassert_wallpaper`).
const SCREENS_REST: std::time::Duration = std::time::Duration::from_secs(2);

/// Put up the picture a desktop with NO WALLPAPER CHOSEN wears under Dynamic
/// (`wall_follow::stand_in_picture`): as it is — no tinted copy, it is the
/// palette's own picture — and never over a pick on its way. Nothing is
/// saved: the day a wallpaper is chosen, this one is simply gone.
pub(crate) fn show_stand_in(picture: &str, fade: bool) {
    let _one = WALLPAPER_ONE.lock().unwrap_or_else(|e| e.into_inner());
    if WALLPAPER_WANT.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        info!("controls: {}", stand_in_said(&crate::palette::golem().name));
        if show_wallpaper(picture, fade) {
            crate::wall_follow::stand_in_up(picture);
        }
    }
}

/// What the log says as the stand-in goes up: the DEFAULT palette's picture,
/// by that palette's name (Max, 2026-12-13: it still said "Standard's colours"
/// once the default was Morandi; Standard's own palette is gone).
fn stand_in_said(palette: &str) -> String {
    format!("no wallpaper was chosen: the default palette's picture ({palette}) on the screen")
}

/// Wait for the picture program to answer: it is started beside the dock, so
/// a few tries may pass first.
fn wallpaper_tool_ready() {
    if let Some(tool) = wallpaper_tool() {
        for _ in 0..40 {
            if run(tool, &["query"]) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}

pub(crate) fn reassert() {
    // (The mice plugged in now get the mouse's speed too, 2026-11-09.)
    crate::input_page::remember_mice();
    // NO WALLPAPER WAS EVER CHOSEN and the desktop wears a palette: the
    // wallpaper follows it from now (`wall_follow::Unchosen`).
    crate::wall_follow::follow_if_unchosen();
    let s = GolemSettings::load();
    // THE STANDARD's switches (Accessibility, Tiles' dimming) onto the
    // tokens before the first surfaces and the palette's push.
    crate::access_page::assert_saved(&s);
    // The compositor's own settings: on it now, and in the file it reads at
    // its start (a settings.json the installer seeded has no such file yet).
    s.reassert_input();
    // The pointer's size once more (2026-11-09): Golem's start handler sets
    // 24 and `settings.lua`'s sets ours, whichever came last won.
    if let Some(px) = s.cursor_size.filter(|p| (16..=96).contains(p)) {
        crate::hypr::set_cursor_size(px);
    }
    // The system's look is the Apps row's (no general toggle since 2026-10-18).
    let apps_dark = s.colors.as_ref().and_then(|c| c.apps_dark).or(s.dark);
    let spawned = std::thread::Builder::new().name("controls-reassert".into()).spawn(move || {
        if let Some(dark) = apps_dark {
            assert_dark(dark);
        }
        if s.language.is_some() || s.time_zone.is_some() {
            assert_session_env(&s);
        }
        // WHICH picture: the saved one — or, when the wallpaper follows the
        // colours, the picture of THIS palette on THIS screen (made again if
        // the cache lost it, or the screen is another size than it was).
        let picture = crate::wall_follow::login_picture().or_else(|| s.wallpaper.clone());
        // The session starts with no picture at all (the compositor's bare
        // grey): the owner's goes up as soon as the picture program answers.
        // With none chosen, under Dynamic: Standard's own colours' picture.
        let Some(picture) = &picture else {
            if let Some(stand_in) = crate::wall_follow::stand_in_picture() {
                wallpaper_tool_ready();
                show_stand_in(&stand_in, false);
            }
            return;
        };
        {
            wallpaper_tool_ready();
            if std::path::Path::new(picture).is_file() {
                // (The Colours slider of the Wallpaper page: a still wears
                // its tinted copy, made if it is missing. The setting stays
                // the original.)
                let up = crate::wall_tint::for_display(picture);
                let _one = WALLPAPER_ONE.lock().unwrap_or_else(|e| e.into_inner());
                // (A pick made while this waited has the say.)
                if WALLPAPER_WANT.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
                    show_wallpaper(&up, false);
                }
            }
        }
    });
    if let Err(e) = spawned {
        warn!("controls: could not put the saved settings back: {e}");
    }
}

#[cfg(test)]
mod tests {
    /// Max, 2026-12-13: the dock's log said "Standard's colours on the
    /// screen" for the stand-in wallpaper, which is the DEFAULT palette's
    /// picture — Morandi's, since Standard's own palette was erased.
    #[test]
    fn the_stand_in_is_said_by_the_default_palettes_name() {
        let said = super::stand_in_said(&crate::palette::golem().name);
        assert!(said.contains("Morandi"), "{said}");
        assert!(!said.contains("Standard"), "{said}");
    }

    #[test]
    fn the_cards_are_dynamic_the_curated_box_and_plus_with_no_standard_card() {
        // (Standard's own eight-colour palette was erased, 2026-12-13: the
        // default, Morandi, is one of the curated box's cards.)
        let c = super::palette_choices("jade", true, crate::palette::all());
        let values: Vec<&str> = c.iter().map(|c| c.value.as_str()).collect();
        assert_eq!(values[0], crate::palette::DYNAMIC_ID);
        assert!(!values.contains(&crate::palette::GOLEM), "no Standard card");
        assert_eq!(values.iter().filter(|v| **v == crate::palette::DEFAULT_ID).count(), 1, "one Morandi card");
        assert_eq!(*values.last().unwrap(), "new");
        assert!(c.iter().any(|c| c.value == "jade" && c.on), "the one in use is the one on");
        let c = super::palette_choices(crate::palette::DEFAULT_ID, true, crate::palette::all());
        assert!(c.iter().any(|c| c.value == crate::palette::DEFAULT_ID && c.on), "Morandi picked: its card is on");
        assert_eq!(c.iter().filter(|c| c.on).count(), 1);
    }

    #[test]
    fn the_colours_row_is_four_sliders_or_three_under_ambient() {
        use crate::palette::{ColorChoice, Surface};
        let manual = ColorChoice { apps_dark: Some(true), apps_light: Some(30), apps_tint: Some(70), apps_sat: Some(20), ..Default::default() };
        let mut g = Vec::new();
        colour_row(&mut g, &manual, Surface::Apps);
        let keys: Vec<&str> = g.iter().map(|g| g.key).collect();
        assert_eq!(keys, ["colors-apps-line", "colors-ambient", "colors-apps", "colors-apps-sat", "colors-apps-clear"]);
        assert!(g[0].row && g[0].split && g[1].beside && g[2].row && g[3].row && g[4].row);
        assert_eq!((g[2].mark, g[3].mark), (Some(0.5), Some(0.5)));
        assert_eq!(g[0].caption.as_deref(), Some("Lighting · Dark −20"));
        assert_eq!(g[2].caption.as_deref(), Some("Palette · 70%"));
        assert_eq!(g[3].caption.as_deref(), Some("Saturation · 20%"));
        // The Transparency: as made is solid for the apps (no notch); 50 shows 48% through.
        assert_eq!((g[4].caption.as_deref(), g[4].mark), (Some("Transparency · as made"), None));
        let mut g = Vec::new();
        colour_row(&mut g, &ColorChoice { apps_clear: Some(50), ..manual.clone() }, Surface::Apps);
        assert_eq!(g[4].caption.as_deref(), Some("Transparency · 50%"));
        let mut g = Vec::new();
        colour_row(&mut g, &ColorChoice { apps_clear: Some(100), ..manual.clone() }, Surface::Apps);
        assert_eq!(g[4].caption.as_deref(), Some("Transparency · Nearly invisible"));
        // Under Auto (the tab's Golem defaults) a Transparency is as made.
        assert_eq!(ColorChoice { auto: Some(true), shell_clear: Some(90), apps_clear: Some(70), ..manual.clone() }.clear_of(Surface::Shell), crate::palette::SHELL_CLEAR_MADE);
        assert_eq!(ColorChoice { auto: Some(true), apps_clear: Some(70), ..manual.clone() }.clear_of(Surface::Apps), 0);
        // The Shell's as made is its glass today, marked; the Icons' slider is the dock's icons.
        let mut g = Vec::new();
        colour_row(&mut g, &manual, Surface::Shell);
        assert_eq!((g[4].key, g[4].mark), ("colors-shell-clear", Some(0.35)));
        let mut g = Vec::new();
        colour_row(&mut g, &ColorChoice { dock_clear: Some(0), ..manual.clone() }, Surface::Icons);
        assert_eq!((g[4].key, g[4].caption.as_deref()), ("colors-icons-clear", Some("Dock icons · as made")));
        // Under Ambient the light is the sun's: no Lighting at all, the three left.
        let amb = ColorChoice { ambient: Some(true), ..manual.clone() };
        let mut g = Vec::new();
        colour_row(&mut g, &amb, Surface::Apps);
        assert_eq!(g.iter().map(|g| g.key).collect::<Vec<_>>(), ["colors-apps", "colors-apps-sat", "colors-apps-clear"]);
        // The wallpaper: its own keys, and no notch on its Palette (its 0 is a picture as it is).
        let mut g = Vec::new();
        colour_row(&mut g, &ColorChoice::default(), Surface::Wall);
        assert_eq!(g.iter().map(|g| g.key).collect::<Vec<_>>(), ["colors-wall-line", "colors-wall-ambient", "colors-wallpaper", "colors-wall-sat"]);
        assert_eq!(g[2].mark, None);
    }

    #[test]
    fn the_colours_words() {
        assert_eq!(light_text(true, 50), "Dark");
        assert_eq!(light_text(false, 65), "Light +15");
        assert_eq!(light_text(true, 0), "Dark −50");
        assert_eq!(palette_text(0), "0%", "never Off: 0% is the makers' own colours");
        assert_eq!(palette_text(50), "as made");
        assert_eq!(palette_text(100), "full colour");
        assert_eq!((sat_text(0).as_str(), sat_text(50).as_str(), sat_text(100).as_str(), sat_text(70).as_str()), ("Grey", "as made", "Vivid", "70%"));
        let mut c = crate::palette::ColorChoice { skip: vec!["vlc".into()], ..Default::default() };
        c.app_look.insert("vlc".into(), "light".into());
        c.app_look.insert("gimp".into(), "dark".into());
        assert_eq!(app_exception(&c, "vlc").as_deref(), Some("Own colours · Light"));
        assert_eq!(app_exception(&c, "gimp").as_deref(), Some("Dark"));
        assert_eq!(app_exception(&c, "foot"), None, "an app that follows says nothing");
    }

    use super::*;

    /// A hold is the system's word, read as it reads it: a number of
    /// seconds still to come and no further away than a hold can be.
    #[test]
    fn a_hold_is_a_date_to_come_within_two_weeks() {
        let now = 1_800_000_000;
        assert_eq!(held_until_in(&format!("{}\n", now + 86_400), now), Some(now + 86_400));
        assert_eq!(held_until_in(&format!("{}", now + HOLD_SECS), now), Some(now + HOLD_SECS));
        assert_eq!(held_until_in(&format!("{}\n", now - 1), now), None, "over");
        assert_eq!(held_until_in(&format!("{}\n", now + 30 * 86_400), now), None, "set while the clock was wrong");
        assert_eq!(held_until_in("soon\n", now), None);
        assert_eq!(held_until_in("", now), None);
        // A HOLD DOES NOT FOLLOW A HOLD: when the next one may start.
        let day = 86_400;
        assert_eq!(hold_opens_in(0, 0, now), None, "never held: now");
        assert_eq!(hold_opens_in(now + 3 * day, 0, now), None, "the window still runs: taken up again, to the same day");
        assert_eq!(hold_opens_in(now - day, 0, now), Some(now - day + HOLD_SECS), "over a day ago, no nightly run since: in 13 days");
        assert_eq!(hold_opens_in(now - day, now - 2 * day, now), Some(now - day + HOLD_SECS), "a run from before it ended does not count");
        assert_eq!(hold_opens_in(now - day, now - 3600, now), None, "a nightly run had its turn");
        assert_eq!(hold_opens_in(now - HOLD_SECS, 0, now), None, "two weeks later, on a computer with no nightly run");
        assert_eq!(hold_opens_in(now + 400 * day, 0, now), None, "a window from a clock that was wrong holds nothing back");
        // Whole days still to come; the last one says tomorrow.
        assert!(held_text(now + HOLD_SECS, now).contains("14"));
        assert!(held_text(now + 86_400 + 1, now).contains('2'));
        assert!(!held_text(now + 3_600, now).contains(char::is_numeric));
    }

    /// The version one goes back to is the newest kept one older than the
    /// one running; a kept link to the running system itself is not "before".
    #[test]
    fn the_version_before_is_the_newest_older_one() {
        let dir = std::env::temp_dir().join(format!("wr-versions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (profiles, store) = (dir.join("profiles"), dir.join("store"));
        std::fs::create_dir_all(&profiles).unwrap();
        for sys in ["a", "b", "c", "d"] {
            std::fs::create_dir_all(store.join(sys)).unwrap();
        }
        let link = |n: u32, sys: &str| std::os::unix::fs::symlink(store.join(sys), profiles.join(format!("system-{n}-link"))).unwrap();
        let made = |n: u32| std::fs::symlink_metadata(profiles.join(format!("system-{n}-link"))).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        // Nothing kept: nothing to go back to.
        assert_eq!(version_before(&profiles, &store.join("c")), None);
        link(7, "a");
        link(9, "b");
        link(12, "c");
        link(13, "c"); // a rebuild that changed nothing
        link(15, "d"); // staged for the next restart, not running
        std::fs::write(profiles.join("system-x-link"), "").unwrap();
        std::os::unix::fs::symlink(profiles.join("system-15-link"), profiles.join("system")).unwrap();
        // Running c (12 and 13): before it is 9, never 12, never the staged 15.
        assert_eq!(version_before(&profiles, &store.join("c")), Some(made(9)));
        // Running the oldest: nothing before it.
        assert_eq!(version_before(&profiles, &store.join("a")), None);
        // Running something the profile does not know (a test boot): the newest kept.
        std::fs::create_dir_all(store.join("z")).unwrap();
        assert_eq!(version_before(&profiles, &store.join("z")), Some(made(15)));
        // No booted system to read: no offer.
        assert_eq!(version_before(&profiles, &store.join("gone")), None);
        // The list: newest first, one line a system (13, not 12), the staged
        // one named, the running one named, the rest kept.
        let (list, older) = versions_kept(&profiles, &store.join("c"));
        assert_eq!(list.iter().map(|(n, _, w)| (*n, *w)).collect::<Vec<_>>(), vec![(15, Which::Next), (13, Which::Running), (9, Which::Kept), (7, Which::Kept)]);
        assert_eq!(older, 0);
        link(3, "z");
        assert_eq!(versions_kept(&profiles, &store.join("c")).1, 1);
        // Nothing running that the list knows: every one is just kept.
        assert!(versions_kept(&profiles, &store.join("gone")).0.iter().all(|(_, _, w)| *w == Which::Kept));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A made-up version's folder: a kernel, a programs stamp, apps.
    fn fake_system(root: &std::path::Path, kernel: &str, programs: &str, apps: &[(&str, &str)]) {
        let apps_dir = root.join("sw/share/applications");
        std::fs::create_dir_all(&apps_dir).unwrap();
        let _ = std::fs::remove_file(root.join("kernel"));
        std::os::unix::fs::symlink(format!("/nix/store/abc-linux-{kernel}/bzImage"), root.join("kernel")).unwrap();
        std::fs::write(root.join("nixos-version"), format!("{programs}\n")).unwrap();
        for (id, body) in apps {
            std::fs::write(apps_dir.join(format!("{id}.desktop")), format!("[Desktop Entry]\nType=Application\n{body}\n")).unwrap();
        }
    }

    #[test]
    fn what_a_version_changed_is_said_in_the_owners_words() {
        let dir = std::env::temp_dir().join(format!("wr-changes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (profiles, store) = (dir.join("profiles"), dir.join("store"));
        std::fs::create_dir_all(&profiles).unwrap();
        let sys = |name: &str| store.join(name);
        // 3: the oldest. 5: Brave added. 6: the same system as 5 (a rebuild).
        // 8: programs and kernel moved, Krita came, an app nobody sees came,
        // Brave went. 9: nothing the owner would name.
        fake_system(&sys("a"), "6.18.60", "26.05.100.aaa", &[("files", "Name=Files"), ("seam", "Name=Seam")]);
        fake_system(&sys("b"), "6.18.60", "26.05.100.aaa", &[("files", "Name=Files"), ("seam", "Name=Seam"), ("brave", "Name=Brave")]);
        fake_system(&sys("c"), "6.18.63", "26.05.140.bbb", &[("files", "Name=Files"), ("seam", "Name=Seam"), ("krita", "Name=Krita"), ("helper", "Name=Helper\nNoDisplay=true")]);
        fake_system(&sys("d"), "6.18.63", "26.05.140.bbb", &[("files", "Name=Files"), ("seam", "Name=Seam"), ("krita", "Name=Krita")]);
        std::fs::write(sys("d").join("settings"), "x").unwrap();
        for (n, s) in [(3, "a"), (5, "b"), (6, "b"), (8, "c"), (9, "d")] {
            std::os::unix::fs::symlink(sys(s), profiles.join(format!("system-{n}-link"))).unwrap();
        }
        let made = made_of(&sys("c"));
        assert_eq!(made.kernel.as_deref(), Some("6.18.63"));
        assert_eq!(made.programs.as_deref(), Some("26.05.140.bbb"));
        assert_eq!(made.apps.keys().collect::<Vec<_>>(), ["files", "krita", "seam"], "what is not shown as an app is not one");
        let changes = versions_changes(&profiles);
        assert_eq!(changes.get(&9).map(String::as_str), Some("Changes to StandardOS itself"));
        assert_eq!(changes.get(&8).map(String::as_str), Some("Added Krita · Removed Brave · System programs updated · Linux 6.18.63"));
        assert_eq!(changes.get(&6).map(String::as_str), Some("Added Brave"), "the rebuild that changed nothing counts under its newest number");
        assert_eq!(changes.get(&5), None);
        assert_eq!(changes.get(&3), None, "the oldest kept has nothing before it");
        // Many apps at once: three named, the rest counted.
        let many = MadeOf { apps: ["a", "b", "c", "d", "e"].iter().map(|k| ((*k).to_owned(), k.to_uppercase())).collect(), ..MadeOf::default() };
        assert_eq!(what_changed(&MadeOf::default(), &many), "Added A, B, C and 2 more");
        // A folder that is not a system says nothing wrong.
        assert_eq!(made_of(&dir.join("nothing-here")), MadeOf::default());
        // WRITTEN BY HAND: what the makers wrote stands first and in place
        // of what the system did; the apps are still told.
        let notes = |entries: &str| {
            std::fs::create_dir_all(sys("e").join("etc/golem")).unwrap();
            std::fs::write(sys("e").join("etc/golem/whats-new.json"), entries).unwrap();
        };
        fake_system(&sys("e"), "6.18.70", "26.05.200.ccc", &[("files", "Name=Files"), ("seam", "Name=Seam")]);
        notes(r#"[{"id":"n3","en":"Third thing"},{"id":"n2","en":"Screenshots have a tool","es":"Las capturas tienen su herramienta"},{"id":"n1","en":"First thing"}]"#);
        let (old, new) = (made_of(&sys("d")), made_of(&sys("e")));
        assert_eq!(what_changed(&old, &new), "Third thing · Removed Krita", "the first written system tells its newest entry only");
        let earlier = MadeOf { notes: Some(vec![("n1".to_owned(), "First thing".to_owned())]), ..old.clone() };
        assert_eq!(what_changed(&earlier, &new), "Third thing · Screenshots have a tool · Removed Krita");
        assert_eq!(what_changed(&new, &new), "Changes to StandardOS itself", "nothing new written, nothing else differs");
        // The words come in the shell's language, its parent's, else English.
        let es = notes_of(r#"[{"id":"a","en":"Tool","es":"Herramienta"},{"id":"b","en":"Only English"}]"#, Some("es_ES")).unwrap();
        assert_eq!(es, [("a".to_owned(), "Herramienta".to_owned()), ("b".to_owned(), "Only English".to_owned())]);
        assert_eq!(notes_of("not json", None), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sound_devices_and_the_default_come_out_of_a_dump() {
        let dump = serde_json::json!([
            { "id": 40, "type": "PipeWire:Interface:Node", "info": { "props": {
                "media.class": "Audio/Sink", "node.name": "alsa.speakers", "node.description": "Speakers" } } },
            { "id": 52, "type": "PipeWire:Interface:Node", "info": { "props": {
                "media.class": "Audio/Sink", "node.name": "bluez.headset", "node.description": "Headset" } } },
            { "id": 60, "type": "PipeWire:Interface:Node", "info": { "props": {
                "media.class": "Audio/Source", "node.name": "alsa.mic", "node.description": "Built-in mic" } } },
            { "id": 33, "type": "PipeWire:Interface:Metadata", "props": { "metadata.name": "default" },
              "metadata": [
                { "key": "default.audio.sink", "value": { "name": "bluez.headset" } },
                { "key": "default.audio.source", "value": { "name": "alsa.mic" } } ] }
        ]);
        let (sinks, default) = parse_sound(&dump, "Audio/Sink");
        assert_eq!(sinks.iter().map(|n| n.description.as_str()).collect::<Vec<_>>(), ["Headset", "Speakers"]);
        assert_eq!(default.as_deref(), Some("bluez.headset"));
        let (sources, default) = parse_sound(&dump, "Audio/Source");
        assert_eq!((sources.len(), default.as_deref()), (1, Some("alsa.mic")));
        assert_eq!(parse_sound(&serde_json::Value::Null, "Audio/Sink"), (Vec::new(), None));
    }

    #[test]
    fn a_volume_line_reads_as_level_and_mute() {
        assert_eq!(parse_volume("Volume: 0.45\n"), Some((0.45, false)));
        assert_eq!(parse_volume("Volume: 1.00 [MUTED]"), Some((1.0, true)));
        assert_eq!(parse_volume("nothing"), None);
    }

    #[test]
    fn the_nearest_stop_is_the_lit_one() {
        assert_eq!(nearest(&LEVELS, 0.45), 2);
        assert_eq!(nearest(&LEVELS, 0.0), 0);
        assert_eq!(nearest(&LEVELS, 1.4), 4);
    }

    #[test]
    fn only_xkb_names_reach_the_compositor() {
        assert!(valid_xkb("latam") && valid_xkb("altgr-intl") && valid_xkb(""));
        assert!(!valid_xkb("us\" })") && !valid_xkb("a b"));
    }

    #[test]
    fn only_someone_else_recording_counts() {
        let dump = serde_json::json!([
            { "info": { "state": "running", "props": { "media.class": "Stream/Input/Audio", "application.name": "Zoom" } } },
            { "info": { "state": "running", "props": { "media.class": "Stream/Input/Audio", "application.name": "cava" } } },
            { "info": { "state": "idle", "props": { "media.class": "Stream/Input/Audio", "application.name": "OBS" } } },
            { "info": { "state": "running", "props": { "media.class": "Stream/Output/Audio", "application.name": "Music" } } }
        ]);
        assert_eq!(parse_recording(&dump), ["Zoom"]);
    }

    #[test]
    fn a_zone_starts_at_the_regions_and_a_folded_step_opens_again() {
        let mut zone = ZonePick {
            zones: Some(vec![("America/La_Paz".into(), -240), ("America/Lima".into(), -300), ("Europe/Madrid".into(), 120)]),
            ..Default::default()
        };
        let mut view = ControlView::default();
        read_zone(&mut view, &mut zone);
        assert_eq!(view.groups.iter().map(|g| g.key).collect::<Vec<_>>(), ["zone-region"]);
        assert_eq!(view.groups[0].choices.len(), 2, "America and Europe");
        apply("zone-region", "America", &mut zone);
        let mut view = ControlView::default();
        read_zone(&mut view, &mut zone);
        assert_eq!(view.groups.iter().map(|g| g.key).collect::<Vec<_>>(), ["zone-region", "zone-hour"]);
        assert_eq!(view.groups[1].choices.len(), 2, "two hours in America");
        // A click on the folded region: back to the regions.
        apply("zone-region", "", &mut zone);
        let mut view = ControlView::default();
        read_zone(&mut view, &mut zone);
        assert_eq!(view.groups.len(), 1);
    }

    #[test]
    fn many_places_come_a_screenful_at_a_time() {
        let zones: Vec<(String, i32)> = (0..20).map(|i| (format!("Asia/Place{i:02}"), 60)).collect();
        let mut zone = ZonePick { zones: Some(zones), region: Some("Asia".into()), offset: Some(60), ..Default::default() };
        let mut view = ControlView::default();
        read_zone(&mut view, &mut zone);
        let places = &view.groups[2].choices;
        assert_eq!(places.len(), MAX_PLACES + 1);
        assert_eq!((places[0].text.as_str(), places[MAX_PLACES].text.as_str()), ("Place00", "More places"));
        apply("zone", "", &mut zone);
        let mut view = ControlView::default();
        read_zone(&mut view, &mut zone);
        assert_eq!(view.groups[2].choices[0].text, "Place15");
        assert_eq!(view.groups[2].choices.len(), 5 + 1);
    }

    #[test]
    fn the_zone_list_is_the_third_column() {
        let tab = "# comment\nBO\t-1630-06809\tAmerica/La_Paz\nES,MA\t+4024-00341\tEurope/Madrid\tSpain (mainland)\n";
        assert_eq!(zone_tab_names(tab), ["America/La_Paz", "Europe/Madrid"]);
    }

    #[test]
    fn the_backlight_reads_from_the_helpers_line() {
        assert_eq!(parse_brightness("intel_backlight,backlight,4648,50%,19200\n"), Some(0.5));
        assert_eq!(parse_brightness("nothing"), None);
    }

    #[test]
    fn offsets_and_clocks() {
        assert_eq!(parse_offset("-0400"), Some(-240));
        assert_eq!(parse_offset("+0530\n"), Some(330));
        assert_eq!(parse_offset("0530"), None);
        assert_eq!(clock_at(60, -240), "21:00");
        assert_eq!(clock_at(23 * 60 + 50, 330), "05:20");
        assert_eq!(place_name("America/Argentina/Buenos_Aires"), "Buenos Aires");
    }

    #[test]
    fn the_session_file_keeps_what_is_not_ours() {
        let vars = [("TZ", "America/La_Paz".to_owned())];
        let first = session_env_text("export EDITOR=nvim\n", &vars);
        assert!(first.starts_with("export EDITOR=nvim\n\n# >>> Golem"));
        assert!(first.contains("export TZ='America/La_Paz'\n"));
        // Written again, it is the same file; another zone replaces the line.
        assert_eq!(session_env_text(&first, &vars), first);
        let second = session_env_text(&first, &[("TZ", "Europe/Madrid".to_owned())]);
        assert!(second.contains("Europe/Madrid") && !second.contains("La_Paz"));
        // Nothing chosen: the block goes, the rest stays.
        assert_eq!(session_env_text(&second, &[]), "export EDITOR=nvim\n");
        assert_eq!(session_env_text("", &[]), "");
    }

    #[test]
    fn a_language_finds_its_locale() {
        let have: Vec<String> =
            ["C", "en_US.utf8", "es_ES.utf8", "es_BO.utf8", "es_MX.utf8", "pt_BR.utf8", "pt_PT.utf8"].iter().map(|s| (*s).to_owned()).collect();
        // The owner's own country first.
        assert_eq!(locale_for("es", &have, "en_BO.UTF-8").as_deref(), Some("es_BO.UTF-8"));
        // Plain Spanish is Latin America's (Mexico's at home), never Spain's,
        // and Spain's wording is Spain's wherever the owner is.
        assert_eq!(locale_for("es", &have, "en_US.UTF-8").as_deref(), Some("es_MX.UTF-8"));
        assert_eq!(locale_for("es", &have, "es_ES.UTF-8").as_deref(), Some("es_MX.UTF-8"));
        assert_eq!(locale_for("es_ES", &have, "es_BO.UTF-8").as_deref(), Some("es_ES.UTF-8"));
        assert_eq!(locale_for("pt", &have, "es_BO.UTF-8").as_deref(), Some("pt_BR.UTF-8"));
        assert_eq!(locale_for("de", &have, "en_US.UTF-8"), None);
        // Portugal's wording is Portugal's, Brazil's Brazil's, wherever the
        // owner is.
        assert_eq!(locale_for("pt_PT", &have, "es_BO.UTF-8").as_deref(), Some("pt_PT.UTF-8"));
        assert_eq!(locale_for("pt", &have, "pt_PT.UTF-8").as_deref(), Some("pt_BR.UTF-8"));
    }

    #[test]
    fn a_desktop_entry_is_a_handler_only_for_its_types() {
        let entry = "[Desktop Entry]\nName=Loupe\nMimeType=image/png;image/jpeg;\n[Desktop Action x]\nName=Other\n";
        assert_eq!(desktop_handles(entry, "image/png").as_deref(), Some("Loupe"));
        assert_eq!(desktop_handles(entry, "application/pdf"), None);
        assert_eq!(desktop_handles("[Desktop Entry]\nName=X\nNoDisplay=true\nMimeType=image/png;\n", "image/png"), None);
    }

    #[test]
    fn every_setting_reads_without_a_machine_behind_it() {
        // No assertion on the content (it is this machine's): each read must
        // come back, with its own label.
        let mut zone = ZonePick { zones: Some(vec![("Europe/Madrid".into(), 120), ("America/La_Paz".into(), -240)]), ..Default::default() };
        for label in ["Night light", "Notifications", "Time zone", "About StandardOS"] {
            let view = read(label, &UiFacts::default(), &mut zone);
            assert_eq!(view.label, label);
        }
    }

    #[test]
    fn choosing_a_zone_goes_region_hour_place() {
        let mut zone = ZonePick {
            zones: Some(vec![
                ("America/La_Paz".into(), -240),
                ("America/Caracas".into(), -240),
                ("America/Lima".into(), -300),
                ("Europe/Madrid".into(), 120),
            ]),
            ..Default::default()
        };
        apply("zone-region", "America", &mut zone);
        apply("zone-hour", "-240", &mut zone);
        let mut view = ControlView::default();
        read_zone(&mut view, &mut zone);
        let keys: Vec<&str> = view.groups.iter().map(|g| g.key).collect();
        assert_eq!(keys, ["zone-region", "zone-hour", "zone"]);
        assert_eq!(view.groups[0].choices.len(), 1, "a finished step is its one pill");
        let places: Vec<&str> = view.groups[2].choices.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(places, ["Caracas", "La Paz"]);
    }

    #[test]
    fn the_zone_files_are_found_where_they_are_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("wr-zone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_str().unwrap();
        assert_eq!(zone_dir_among(Some(d), &["/nowhere"]).as_deref(), Some(d));
        assert_eq!(zone_dir_among(Some("/nowhere/tz"), &["/nowhere", d]).as_deref(), Some(d));
        assert_eq!(zone_dir_among(None, &["/nowhere"]), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_zone_is_exported_with_the_place_of_its_files() {
        let s = GolemSettings { time_zone: Some("America/Argentina/Mendoza".into()), ..Default::default() };
        let vars = session_vars(&s);
        assert_eq!(vars[0], ("TZ", "America/Argentina/Mendoza".to_owned()));
        match zone_dir() {
            Some(d) => assert!(vars.contains(&("TZDIR", d))),
            None => assert_eq!(vars.len(), 1),
        }
        assert!(session_vars(&GolemSettings::default()).is_empty());
    }

    #[test]
    fn a_language_the_computer_lacks_is_the_shells_alone() {
        let alone = GolemSettings { language: Some("fr".into()), ..Default::default() };
        assert!(session_vars(&alone).is_empty());
        let both = GolemSettings { language: Some("es_BO.UTF-8".into()), ..Default::default() };
        assert_eq!(session_vars(&both), vec![("LANG", "es_BO.UTF-8".to_owned()), ("LANGUAGE", "es".to_owned())]);
        assert_eq!(shell_only("pt_PT.UTF-8"), None);
        assert_eq!(shell_only("pt"), Some("pt"));
    }

    #[test]
    fn adopting_a_zone_moves_this_process_clock() {
        // Only where zone files exist (a Nix build sandbox has none).
        if zone_dir().is_none() {
            return;
        }
        adopt_zone(Some("America/Argentina/Mendoza"));
        let t: libc::time_t = 1_760_000_000;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are to live locals; the zone was set above.
        unsafe { libc::localtime_r(&t, &mut tm) };
        assert_eq!(tm.tm_gmtoff, -3 * 3600);
    }
}

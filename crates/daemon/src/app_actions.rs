//! THE LONE APP (Max, 2026-10-22: "cuando el resultado sea una sola app
//! quiero que se muestren más opciones … y desinstalar, con confirmación";
//! then, seeing VLC alone with most of the box empty: "mostrar la app
//! seleccionada en el medio, a la derecha las acciones, a la izquierda las
//! de sus ventanas abiertas, y abajo «Recientes en VLC»"). A search that
//! leaves ONE app in Apps lays the row out around it:
//!
//! - THE APP in the middle, under the title, the one selected — Enter opens
//!   it as ever.
//! - TO ITS RIGHT what can be done with it: its desktop file's own actions
//!   (`Actions=`: Chrome's New Incognito Window, Seam's New Private
//!   Window…), then Golem's own for apps it knows (`KNOWN`: VLC opens a
//!   disc or the copied link, OBS starts recording…), and — for an app the
//!   dock can take away (a package it installed, an installed webapp, never
//!   the system's own) — Uninstall, last.
//! - TO ITS LEFT, while it has windows open: Show all (the SPREAD of only
//!   its windows, from every workspace: waveview's `spread_app`) and, past
//!   it, Close all.
//! - UNDER IT, "Recent in <app>": the files it opened lately (the system's
//!   record, `recently-used.xbel`, by the app that opened each; and VLC's
//!   own list) as the Files row shows things, a full line at most; a click
//!   opens one in the app. Delete puts one away (`box_delete`), Space shows
//!   it big (Quick Look, `box_peek`); a search in the app ("youtube daft")
//!   shows those that say its words under the search (`add_recents`).
//!
//! Each side holds what fits beside the centred app; past that the app's own
//! actions give way from the end, Uninstall last of all.
//!
//! THE LOOK (Max's "3a", canvas https://claude.ai/artifact/9WByNs3AHU4wZNYCR9tUgi):
//! an action is its app's own tile — the plate, the app's icon at half its
//! light, its colours kept — with the action's SYMBOL big and white in the
//! middle over a soft shadow, and its name under it on up to two lines. The
//! symbols are the apps' own where Golem has them (Chrome's hat and glasses
//! and its window, from its resources; Seam's mask and window, from
//! Firefox's `omni.ja`), else one by what the action says, else an arrow.
//!
//! They are cells like any other (temporary entries: `act:<n>` for an
//! action, the file's path for a recent), so hover, Enter and clicks are the
//! grid's; the arrows walk the row and go down to the recents and back up to
//! the app (`app_actions_key`). An action starts the way its app does
//! (`launch::launch`: its graphics card, its terminal) and the box goes.
//! UNINSTALL ASKS ONCE: the first press turns its plate red and its name
//! "Again to uninstall"; a second uninstalls (`uninstall_app`). Escape, the
//! keys or the pointer leaving it, or `ARM_FOR` with nothing done put it back.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::client::protocol::wl_pointer;
use smithay_client_toolkit::seat::keyboard::Keysym;
use tracing::{error, info, warn};
use waverunner_core::index::AppEntry;

use crate::i18n::{fill, tr};
use crate::{apps, content, hypr, launch, surface, web_actions, webapps, App, KbSurface};

/// The id prefix of an action's cell (`act:<n>`, n its place in the list).
pub(crate) const PREFIX: &str = "act:";
/// How long Uninstall waits for its second press.
pub(crate) const ARM_FOR: Duration = Duration::from_secs(4);
/// How big the symbol's square is, of its tile (the symbol itself takes the
/// middle 16 of its 20 units, clear of the squircle's corners).
pub(crate) const SYMBOL: f32 = 0.675;
/// How much of its light the app's icon keeps under the symbol.
pub(crate) const DIM: f32 = 0.5;
/// The room opened under the app's row for the actions' second lines and
/// the recents' title (px at icon scale 1).
pub(crate) const RECENT_ROOM: f32 = 48.0;
/// How many cells a site's search cell's name may spread over (it stands
/// alone in its row).
pub(crate) const WIDE_LABEL: f32 = 3.0;

/// Chrome's own symbols (its resources' New Window and Incognito, BSD-3 like
/// Chromium) and Seam's (Firefox's `window.svg` and `privateBrowsing.svg`,
/// MPL 2.0), each in a 16-unit box, drawn white.
const CHROME_WINDOW: &str = r#"<path fill-rule="evenodd" clip-rule="evenodd" d="M1 3.5A1.5 1.5 0 0 1 2.5 2H13a1.5 1.5 0 0 1 1.5 1.5v9A1.5 1.5 0 0 1 13 14H2.5A1.5 1.5 0 0 1 1 12.5ZM2.5 5v7.5H13V5Z"/>"#;
const INCOGNITO: &str = r#"<path d="M10.75 9c-.83 0-1.55.46-1.94 1.13-.26-.08-.53-.13-.81-.13s-.55.05-.81.13A2.249 2.249 0 0 0 5.25 9C4.01 9 3 10.01 3 11.25s1.01 2.25 2.25 2.25c1.12 0 2.04-.82 2.21-1.89.17-.07.35-.11.54-.11.19 0 .37.05.54.11.17 1.07 1.1 1.89 2.21 1.89 1.24 0 2.25-1.01 2.25-2.25S11.99 9 10.75 9Zm-5.5 3c-.41 0-.75-.34-.75-.75s.34-.75.75-.75.75.34.75.75-.34.75-.75.75Zm5.5 0c-.41 0-.75-.34-.75-.75s.34-.75.75-.75.75.34.75.75-.34.75-.75.75Zm.87-5.5-1.41-4a.763.763 0 0 0-.43-.45.787.787 0 0 0-.62.02L8 2.65l-1.16-.58a.764.764 0 0 0-1.05.43l-1.41 4H2V8h12V6.5h-2.38Zm-5.65 0 .95-2.7.74.37c.21.11.46.11.67 0l.74-.37.95 2.7H5.97Z"/>"#;
const SEAM_WINDOW: &str = r#"<path d="M13 1 3 1a2 2 0 0 0-2 2l0 9a2 2 0 0 0 2 2l10 0a2 2 0 0 0 2-2l0-9a2 2 0 0 0-2-2zM2.85 2.25l10.3 0 .6.6 0 2.15-11.5 0 0-2.15.6-.6zm10.3 10.5-10.3 0-.6-.6 0-5.9 11.5 0 0 5.9-.6.6z"/>"#;
const MASK: &str = r#"<path d="M15.931 5.479c-1.525-2.001-4.517-2.257-6.381-.545l-1.043.958-1.02 0-1.042-.958C4.581 3.223 1.589 3.478.064 5.479c-.197.78.108 3.66.28 4.113.347 1.83 1.842 3.206 3.635 3.206.895 0 1.706-.357 2.347-.929l.391-.334a1.936 1.936 0 0 1 2.511-.021l.586.486 0-.003c.617.497 1.375.801 2.203.801 1.792 0 3.288-1.376 3.635-3.206.172-.453.488-3.321.279-4.113zM6.232 8.452c-.427.482-1.088.792-1.832.792-.744 0-1.405-.31-1.832-.792a.693.693 0 0 1 0-.905c.427-.482 1.088-.792 1.832-.792.744 0 1.405.31 1.832.792a.693.693 0 0 1 0 .905zm7.2 0c-.427.482-1.088.792-1.832.792-.744 0-1.405-.31-1.832-.792a.693.693 0 0 1 0-.905c.427-.482 1.088-.792 1.832-.792.744 0 1.405.31 1.832.792a.693.693 0 0 1 0 .905z"/>"#;
/// Golem's own, in its strokes' manner: a disc, a link, a note, the
/// spread's four windows, a cross, a dot for recording.
const DISC: &str = r#"<circle cx="8" cy="8" r="6.6"/><circle cx="8" cy="8" r="1.9"/><path d="M8 3.6a4.4 4.4 0 0 1 4.4 4.4"/>"#;
const LINK: &str = r#"<path d="M6.4 9.6l3.2-3.2M7.3 4.5l1.2-1.2a2.9 2.9 0 0 1 4.2 4.2l-1.2 1.2M8.7 11.5l-1.2 1.2a2.9 2.9 0 0 1-4.2-4.2l1.2-1.2"/>"#;
const MUSIC: &str = r#"<path d="M6 12.2V3.8l7.2-1.6v8.4"/><circle cx="4.2" cy="12.3" r="1.8"/><circle cx="11.4" cy="10.7" r="1.8"/>"#;
const SPREAD: &str = r#"<rect x="1.6" y="2.6" width="5.6" height="4.6" rx="1"/><rect x="8.8" y="2.6" width="5.6" height="4.6" rx="1"/><rect x="1.6" y="8.8" width="5.6" height="4.6" rx="1"/><rect x="8.8" y="8.8" width="5.6" height="4.6" rx="1"/>"#;
const CLOSE: &str = r#"<path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/>"#;
const RECORD: &str = r#"<circle cx="8" cy="8" r="5.2"/>"#;
/// The web's (`web_actions.rs`): a chat, a heart, a cart, a bell, a
/// compass, a star, a person, a bookmark, a parcel.
const CHAT: &str = r#"<path d="M2.5 4.2c0-.9.7-1.6 1.6-1.6h7.8c.9 0 1.6.7 1.6 1.6v5c0 .9-.7 1.6-1.6 1.6H7.2l-3.1 2.6v-2.6h0c-.9 0-1.6-.7-1.6-1.6z"/>"#;
const HEART: &str = r#"<path d="M8 13.2S2.2 9.8 2.2 5.9A2.9 2.9 0 0 1 8 4.6a2.9 2.9 0 0 1 5.8 1.3C13.8 9.8 8 13.2 8 13.2z"/>"#;
const CART: &str = r#"<path d="M1.8 2.6h1.9l1.5 7.4h7l1.4-5.2H4.4"/><circle cx="6" cy="12.6" r="1"/><circle cx="11.4" cy="12.6" r="1"/>"#;
const BELL: &str = r#"<path d="M4 11.2V7.4a4 4 0 0 1 8 0v3.8l1.2 1.2H2.8z"/><path d="M6.6 13.6a1.5 1.5 0 0 0 2.8 0"/>"#;
const COMPASS: &str = r#"<circle cx="8" cy="8" r="6.2"/><path d="M10.6 5.4 9.1 9.1 5.4 10.6 6.9 6.9z"/>"#;
const STAR: &str = r#"<path d="M8 2.2l1.8 3.7 4 .6-2.9 2.8.7 4L8 11.4l-3.6 1.9.7-4-2.9-2.8 4-.6z"/>"#;
const PERSON: &str = r#"<circle cx="8" cy="5.4" r="2.6"/><path d="M2.8 13.6c.6-2.6 2.7-4.2 5.2-4.2s4.6 1.6 5.2 4.2"/>"#;
const BOOKMARK: &str = r#"<path d="M4.2 2.4h7.6v11.2L8 10.8l-3.8 2.8z"/>"#;
const PACKAGE: &str = r#"<path d="M8 1.9l5.6 2.9v6.4L8 14.1l-5.6-2.9V4.8z"/><path d="M2.4 4.8 8 7.7l5.6-2.9M8 7.7v6.4"/>"#;

// THE CONTROL PANEL'S OWN (Max, 2026-11-06: "los iconos no me gustan, hacé
// los de golem"): one line symbol a setting, in the shell's own hand — the
// Files mockup's 16-unit box, strokes 1.5 wide, round ends (`glyphs.rs`),
// several of them the menu's own strokes by name. Drawn on the panel's
// tiles in the card's ink (`panel.rs`, `PanelDraw::symbols`).
const CTL_MONITOR: &str = r#"<rect x="1.8" y="3" width="12.4" height="8.2" rx="1.3"/><path d="M5.8 13.6h4.4M8 11.2v2.4"/>"#;
// Rounded corners (2026-11-18): a frame square at one corner, round at the other.
const CTL_CORNERS: &str = r#"<path d="M2.4 13.6V2.4h5.4a5.8 5.8 0 0 1 5.8 5.8v5.4"/>"#;
const CTL_SCALE: &str = r#"<path d="M2.2 9.8v4h4M13.8 6.2v-4h-4M2.2 13.8l4.4-4.4M13.8 2.2 9.4 6.6"/>"#;
const CTL_WIFI: &str = r##"<path d="M1.8 6.3a9.3 9.3 0 0 1 12.4 0M4.1 8.7a5.9 5.9 0 0 1 7.8 0M6.3 11.1a2.6 2.6 0 0 1 3.4 0"/><circle cx="8" cy="13.3" r=".7" fill="#fff" stroke="none"/>"##;
const CTL_SOUND: &str = r#"<path d="M2.4 6.2v3.6h2.6l3.4 3V3.2L5 6.2z"/><path d="M11 6.2a2.6 2.6 0 0 1 0 3.6"/>"#;
// The Equalizer (2026-11-11): three faders, their knobs at three heights.
const CTL_EQ: &str = r#"<path d="M4 2.4v5M4 10.6v3M8 2.4v1.4M8 7v6.6M12 2.4v4.2M12 9.8v3.8M2.5 9h3M6.5 5.4h3M10.5 8.2h3"/>"#;
const CTL_VOLUME: &str = r#"<path d="M1.8 6.2v3.6h2.4l3 3V3.2l-3 3z"/><path d="M9.6 6.2a2.6 2.6 0 0 1 0 3.6M11.8 4.4a5.2 5.2 0 0 1 0 7.2"/>"#;
const CTL_BRIGHTNESS: &str = r#"<circle cx="8" cy="8" r="2.8"/><path d="M8 1.6v1.7M8 12.7v1.7M1.6 8h1.7M12.7 8h1.7M3.5 3.5l1.2 1.2M11.3 11.3l1.2 1.2M3.5 12.5l1.2-1.2M11.3 4.7l1.2-1.2"/>"#;
const CTL_BLUETOOTH: &str = r#"<path d="M4.4 4.8 11.4 11l-3.4 3V2l3.4 3-7 6.2"/>"#;
// Screen filters (Controls → Filters): a circle half filled, the contrast sign.
const CTL_FILTERS: &str = r##"<circle cx="8" cy="8" r="5.8"/><path d="M8 2.2a5.8 5.8 0 0 1 0 11.6z" fill="#fff" stroke="none"/>"##;
const CTL_NIGHT: &str = r#"<path d="M13 9.7A5.7 5.7 0 0 1 6.3 3a5.7 5.7 0 1 0 6.7 6.7z"/>"#;
const CTL_LAUNCHER: &str = r##"<rect x="1.8" y="10.4" width="12.4" height="3.4" rx="1.7"/><circle cx="5" cy="12.1" r=".7" fill="#fff" stroke="none"/><circle cx="8" cy="12.1" r=".7" fill="#fff" stroke="none"/><circle cx="11" cy="12.1" r=".7" fill="#fff" stroke="none"/><path d="M8 2.2v5.4M5.8 5.4 8 7.6l2.2-2.2"/>"##;
const CTL_MONITORS: &str = r#"<rect x="1.6" y="3.2" width="8" height="6" rx="1"/><path d="M9.6 5.4h3.6a1.2 1.2 0 0 1 1.2 1.2v4.2a1.2 1.2 0 0 1-1.2 1.2H8.4a1.2 1.2 0 0 1-1.2-1.2V9.2M5.6 9.2v2.4M3.6 11.6h4"/>"#;
const CTL_POWER: &str = r#"<path d="M8.8 1.8 3.4 8.8h4.2l-.8 5.4 5.4-7H8z"/>"#;
const CTL_MOUSE: &str = r#"<rect x="4.6" y="1.8" width="6.8" height="12.4" rx="3.4"/><path d="M8 1.8v4M4.6 5.8h6.8"/>"#;
// The touchpad (Controls → Touchpad): its pad, the line of its click and
// the split between the two buttons.
const CTL_TOUCHPAD: &str = r#"<rect x="1.8" y="2.8" width="12.4" height="10.4" rx="1.8"/><path d="M1.8 10h12.4M8 10v3.2"/>"#;
const CTL_SHORTCUTS: &str = r#"<rect x="1.8" y="4.4" width="12.4" height="7.4" rx="1.6"/><path d="M4.8 7.2h6.4M4.8 9.4h2.4"/>"#;
const CTL_ACCESS: &str = r##"<circle cx="8" cy="8" r="6.2"/><circle cx="8" cy="4.9" r=".9" fill="#fff" stroke="none"/><path d="M4.9 6.8l3.1.7 3.1-.7M8 7.5v2.5l-1.5 2.7M8 10l1.5 2.7"/>"##;
const CTL_SLEEP: &str = r#"<path d="M1.8 13.6h4.4l-4.4-4.8h4.4"/><path d="M8 7h6l-6-5h6"/>"#;
const CTL_SCROLL: &str = r#"<path d="M5.2 2.2v11.6M2.5 4.9l2.7-2.7 2.7 2.7M10.8 13.8V2.2M8.1 11.1l2.7 2.7 2.7-2.7"/>"#;
// The manual (Controls → Documentation): an open book, its spine down the middle.
const CTL_MANUAL: &str = r#"<path d="M8 4.3C6.6 3.1 4.4 2.7 1.9 2.9v9.4c2.5-.2 4.7.2 6.1 1.4 1.4-1.2 3.6-1.6 6.1-1.4V2.9c-2.5-.2-4.7.2-6.1 1.4z"/><path d="M8 4.3v9.4"/>"#;
const CTL_UPDATES: &str = r#"<path d="M13.7 8a5.7 5.7 0 0 1-10 3.8M2.3 8a5.7 5.7 0 0 1 10-3.8"/><path d="M12.4 1.6v2.8H9.6M3.6 14.4v-2.8h2.8"/>"#;
// Golem (Controls → Golem): the book it writes in — closed, its spine at the
// left, two lines written (the manual's is the open book).
const CTL_GOLEM: &str = r#"<rect x="3" y="1.8" width="10" height="12.4" rx="1.4"/><path d="M5.7 1.8v12.4M7.9 5.5h2.9M7.9 8h2.9"/>"#;
// Games (Controls → Games): a game pad — its body, the cross at the left,
// two buttons at the right.
const CTL_GAMES: &str = r#"<path d="M5.2 4.6h5.6a4 4 0 0 1 3.9 4.9l-.5 2.2a1.5 1.5 0 0 1-2.6.7l-1.4-1.8H5.8l-1.4 1.8a1.5 1.5 0 0 1-2.6-.7l-.5-2.2a4 4 0 0 1 3.9-4.9z"/><path d="M4.9 7v2.4M3.7 8.2h2.4M10.9 7.6h.01M12.2 8.9h.01"/>"#;
// AI (Controls → AI): a speech bubble with a spark in it — asked, and answered.
const CTL_AI: &str = r#"<path d="M3.4 2.6h9.2a1.6 1.6 0 0 1 1.6 1.6v5.6a1.6 1.6 0 0 1-1.6 1.6H7.2l-3 2.4v-2.4h-.8a1.6 1.6 0 0 1-1.6-1.6V4.2a1.6 1.6 0 0 1 1.6-1.6z"/><path d="M8 4.6l.7 1.7 1.7.7-1.7.7L8 9.4l-.7-1.7-1.7-.7 1.7-.7z"/>"#;
const CTL_MIC: &str = r#"<rect x="5.8" y="1.8" width="4.4" height="7.6" rx="2.2"/><path d="M3.5 7.4a4.5 4.5 0 0 0 9 0M8 11.9v2.3M5.9 14.2h4.2"/>"#;
const CTL_BATTERY: &str = r#"<rect x="1.6" y="5" width="10.8" height="6" rx="1.4"/><path d="M12.4 7h1.1a.7.7 0 0 1 .7.7v.6a.7.7 0 0 1-.7.7h-1.1M3.8 7v2h4.4V7z"/>"#;
const CTL_APPS: &str = r#"<rect x="2" y="2.6" width="12" height="10.8" rx="1.6"/><path d="M2 5.8h12M5.8 9.6l1.6 1.6 3-3"/>"#;
// The machine's pages (2026-11-07, the gear box's moved into Controls): a
// chip with its pins, a memory stick, a card with its fan.
const CTL_CPU: &str = r#"<rect x="4.2" y="4.2" width="7.6" height="7.6" rx="1.2"/><rect x="6.6" y="6.6" width="2.8" height="2.8" rx=".5"/><path d="M6 1.8v2.4M10 1.8v2.4M6 11.8v2.4M10 11.8v2.4M1.8 6h2.4M1.8 10h2.4M11.8 6h2.4M11.8 10h2.4"/>"#;
const CTL_MEMORY: &str = r#"<rect x="1.8" y="5" width="12.4" height="5.4" rx="1"/><path d="M4.4 7v1.6M6.8 7v1.6M9.2 7v1.6M11.6 7v1.6M3.6 10.4v1.6M12.4 10.4v1.6"/>"#;
const CTL_GRAPHICS: &str = r#"<rect x="1.8" y="4.2" width="12.4" height="7.4" rx="1.2"/><circle cx="9.6" cy="7.9" r="2.2"/><path d="M4 6.4h1.8M4 9.4h1.8M3.8 11.6v1.6M12.2 11.6v1.6"/>"#;

/// Every symbol an action can wear, in the order of their texture layers.
const SYMBOLS: &[(&str, Symbol)] = &[
    ("window", Symbol::Filled(CHROME_WINDOW)),
    ("incognito", Symbol::Filled(INCOGNITO)),
    ("seam-window", Symbol::Filled(SEAM_WINDOW)),
    ("mask", Symbol::Filled(MASK)),
    ("trash", Symbol::Glyph("trash")),
    ("home", Symbol::Glyph("home")),
    ("computer", Symbol::Glyph("pc")),
    ("terminal", Symbol::Glyph("term")),
    ("open", Symbol::Glyph("open")),
    ("picture", Symbol::Glyph("pic")),
    ("camera", Symbol::Glyph("camera")),
    ("disc", Symbol::Lines(DISC)),
    ("link", Symbol::Lines(LINK)),
    ("music", Symbol::Lines(MUSIC)),
    ("spread", Symbol::Lines(SPREAD)),
    ("close", Symbol::Lines(CLOSE)),
    ("record", Symbol::Filled(RECORD)),
    ("chat", Symbol::Lines(CHAT)),
    ("heart", Symbol::Lines(HEART)),
    ("cart", Symbol::Lines(CART)),
    ("bell", Symbol::Lines(BELL)),
    ("compass", Symbol::Lines(COMPASS)),
    ("star", Symbol::Lines(STAR)),
    ("person", Symbol::Lines(PERSON)),
    ("bookmark", Symbol::Lines(BOOKMARK)),
    ("package", Symbol::Lines(PACKAGE)),
    ("clock", Symbol::Glyph("clock")),
    ("list", Symbol::Glyph("list")),
    ("play", Symbol::Glyph("play")),
    ("plus", Symbol::Glyph("plus")),
    ("pen", Symbol::Glyph("pen")),
    ("send", Symbol::Glyph("send")),
    ("search", Symbol::Glyph("search")),
    // (A found file's row: `add_file_row`.)
    ("openwith", Symbol::Glyph("openwith")),
    ("eye", Symbol::Glyph("eye")),
    ("folder", Symbol::Glyph("folder")),
    ("copy", Symbol::Glyph("copy")),
    // The control panel's tiles (`panel::symbol_of`).
    ("ctl-resolution", Symbol::Lines(CTL_MONITOR)),
    ("ctl-scale", Symbol::Lines(CTL_SCALE)),
    ("ctl-wifi", Symbol::Lines(CTL_WIFI)),
    ("ctl-sound", Symbol::Lines(CTL_SOUND)),
    ("ctl-colours", Symbol::Glyph("palette")),
    ("ctl-brightness", Symbol::Lines(CTL_BRIGHTNESS)),
    ("ctl-bluetooth", Symbol::Lines(CTL_BLUETOOTH)),
    ("ctl-volume", Symbol::Lines(CTL_VOLUME)),
    ("ctl-eq", Symbol::Lines(CTL_EQ)),
    ("ctl-wallpaper", Symbol::Glyph("pic")),
    ("ctl-night", Symbol::Lines(CTL_NIGHT)),
    ("ctl-filters", Symbol::Lines(CTL_FILTERS)),
    ("ctl-tiles", Symbol::Glyph("grid")),
    ("ctl-corners", Symbol::Lines(CTL_CORNERS)),
    ("ctl-launcher", Symbol::Lines(CTL_LAUNCHER)),
    ("ctl-monitors", Symbol::Lines(CTL_MONITORS)),
    ("ctl-printers", Symbol::Glyph("print")),
    ("ctl-keyboard", Symbol::Glyph("keyboard")),
    ("ctl-power", Symbol::Lines(CTL_POWER)),
    ("ctl-mouse", Symbol::Lines(CTL_MOUSE)),
    ("ctl-touchpad", Symbol::Lines(CTL_TOUCHPAD)),
    ("ctl-shortcuts", Symbol::Lines(CTL_SHORTCUTS)),
    ("ctl-access", Symbol::Lines(CTL_ACCESS)),
    ("ctl-lock", Symbol::Glyph("lock")),
    ("ctl-sleep", Symbol::Lines(CTL_SLEEP)),
    ("ctl-vpn", Symbol::Glyph("shield")),
    ("ctl-language", Symbol::Glyph("net")),
    ("ctl-scroll", Symbol::Lines(CTL_SCROLL)),
    ("ctl-updates", Symbol::Lines(CTL_UPDATES)),
    ("ctl-about", Symbol::Glyph("info")),
    ("ctl-manual", Symbol::Lines(CTL_MANUAL)),
    ("ctl-golem", Symbol::Lines(CTL_GOLEM)),
    ("ctl-games", Symbol::Lines(CTL_GAMES)),
    ("ctl-ai", Symbol::Lines(CTL_AI)),
    ("ctl-mic", Symbol::Lines(CTL_MIC)),
    ("ctl-battery", Symbol::Lines(CTL_BATTERY)),
    ("ctl-apps", Symbol::Lines(CTL_APPS)),
    ("ctl-privacy", Symbol::Glyph("eye")),
    ("ctl-storage", Symbol::Glyph("drive")),
    ("ctl-cpu", Symbol::Lines(CTL_CPU)),
    ("ctl-memory", Symbol::Lines(CTL_MEMORY)),
    ("ctl-graphics", Symbol::Lines(CTL_GRAPHICS)),
    // Nothing at all: drawn on a plate, it is the plate alone (the control
    // panel's tiles wear the apps' plate under their symbol).
    ("blank", Symbol::Lines(BLANK)),
];

/// A figure that draws nothing (a path with no stroke and no fill).
const BLANK: &str = r#"<path d="M0 0h16v16H0z" fill="none" stroke="none"/>"#;

#[derive(Clone, Copy)]
enum Symbol {
    /// A filled path of its own.
    Filled(&'static str),
    /// Strokes of its own.
    Lines(&'static str),
    /// One of Golem's own strokes, by its name in `glyphs::GLYPHS`.
    Glyph(&'static str),
}

impl Symbol {
    fn svg(self) -> Option<String> {
        let body = match self {
            Symbol::Filled(body) => {
                return Some(format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="-2 -2 20 20" fill="#fff">{body}</svg>"##
                ))
            }
            Symbol::Lines(body) => body,
            Symbol::Glyph(name) => crate::glyphs::GLYPHS.iter().find(|(n, _)| *n == name)?.1,
        };
        Some(format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="-2 -2 20 20" fill="none" stroke="#fff" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
        ))
    }
}

/// A symbol's place in `SYMBOLS` (the open arrow for one not there).
pub(crate) fn symbol(name: &str) -> usize {
    let at = |name: &str| SYMBOLS.iter().position(|(n, _)| *n == name);
    at(name).or_else(|| at("open")).unwrap_or(0)
}

/// Whether `SYMBOLS` has one of that name.
#[cfg(test)]
pub(crate) fn has_symbol(name: &str) -> bool {
    SYMBOLS.iter().any(|(n, _)| *n == name)
}

/// The symbols' tiles, one texture layer each in `SYMBOLS`' order (put
/// after the entries' icons as the dock's other figures are).
/// How many symbols have a figure (the layers `figures` will fill).
pub(crate) fn figure_count() -> usize {
    SYMBOLS.iter().filter(|(_, s)| s.svg().is_some()).count()
}

pub(crate) fn figures() -> Option<Vec<Vec<u8>>> {
    SYMBOLS.iter().map(|(_, s)| apps::svg_figure(&s.svg()?)).collect()
}

/// Which symbol a desktop action of `app` wears, by its id and name: the
/// browsers' own for a new window and a private one, then by what it says,
/// else the open arrow.
fn symbol_for(app: &str, id: &str, name: &str) -> usize {
    let (app, said) = (app.to_lowercase(), format!("{} {}", id.to_lowercase(), name.to_lowercase()));
    let seam = app.contains("seam") || app.contains("firefox");
    let says = |words: &[&str]| words.iter().any(|w| said.contains(w));
    if says(&["private", "incognito", "privad", "incógnito"]) {
        return symbol(if seam { "mask" } else { "incognito" });
    }
    if says(&["window", "ventana"]) {
        return symbol(if seam { "seam-window" } else { "window" });
    }
    let by_word = [
        ("home", "home"),
        ("trash", "trash"),
        ("papelera", "trash"),
        ("computer", "computer"),
        ("equipo", "computer"),
        ("terminal", "terminal"),
    ];
    by_word.iter().find(|(w, _)| said.contains(w)).map_or(symbol("open"), |(_, s)| symbol(s))
}

/// GOLEM'S OWN ACTIONS for apps it knows (their desktop files bring none):
/// the apps (desktop ids, or their last dotted part), the action's name (in
/// English, said in the shell's language), its command (run by `sh -c`)
/// and its symbol.
struct Known {
    apps: &'static [&'static str],
    name: &'static str,
    exec: &'static str,
    symbol: &'static str,
}

const KNOWN: &[Known] = &[
    Known { apps: &["vlc"], name: "Open disc", exec: "vlc dvd://", symbol: "disc" },
    Known { apps: &["vlc"], name: "Play copied link", exec: r#"vlc "$(wl-paste -n)""#, symbol: "link" },
    Known { apps: &["vlc"], name: "Play Music", exec: r#"vlc "$(xdg-user-dir MUSIC)""#, symbol: "music" },
    Known {
        apps: &["mpv"],
        name: "Play copied link",
        exec: r#"mpv --force-window=immediate "$(wl-paste -n)""#,
        symbol: "link",
    },
    Known {
        apps: &["mpv"],
        name: "Play Music",
        exec: r#"mpv --force-window=immediate --shuffle "$(xdg-user-dir MUSIC)""#,
        symbol: "music",
    },
    Known {
        apps: &["gimp"],
        name: "Open copied image",
        exec: r#"f="$(mktemp --suffix=.png)" && wl-paste -t image/png > "$f" && gimp "$f""#,
        symbol: "picture",
    },
    Known { apps: &["studio", "obs"], name: "Start recording", exec: "obs --startrecording", symbol: "record" },
    Known { apps: &["studio", "obs"], name: "Start virtual camera", exec: "obs --startvirtualcam", symbol: "camera" },
];

/// Golem's own actions for the app of desktop id `id`.
fn known_for(id: &str) -> impl Iterator<Item = &'static Known> + '_ {
    let id = id.to_lowercase();
    let last = id.rsplit('.').next().unwrap_or(&id).to_owned();
    KNOWN.iter().filter(move |k| k.apps.iter().any(|a| *a == id || *a == last))
}

/// A name on two lines under its tile, broken between WORDS: as many as
/// fit on the first, the rest on the second (cut with "…" if still too
/// long); a first word too long for the line is broken as Files breaks a
/// name (`filer::two_lines_of_words`).
pub(crate) fn by_words(text: &str, room: f32, measure: &mut dyn FnMut(&str) -> f32) -> (String, String) {
    let words: Vec<&str> = text.split_whitespace().collect();
    let fits = |n: usize, measure: &mut dyn FnMut(&str) -> f32| measure(&words[..n].join(" ")) <= room - crate::desktop::FIT_SLACK;
    let mut n = 0;
    while n < words.len() && fits(n + 1, measure) {
        n += 1;
    }
    if words.len() == 1 && measure(text) > room - crate::desktop::FIT_SLACK {
        return hyphenated(text, room, measure);
    }
    if n == 0 || n == words.len() {
        return crate::filer::two_lines_of_words(text, room, measure);
    }
    (words[..n].join(" "), crate::desktop::fit_label(&words[n..].join(" "), room, measure))
}

/// One word too long for its line, broken with a hyphen: as much as fits
/// with it on the first line, the rest on the second (cut with "…").
fn hyphenated(word: &str, room: f32, measure: &mut dyn FnMut(&str) -> f32) -> (String, String) {
    let chars: Vec<char> = word.chars().collect();
    let mut k = chars.len().saturating_sub(1);
    while k > 1 && measure(&format!("{}-", chars[..k].iter().collect::<String>())) > room - crate::desktop::FIT_SLACK {
        k -= 1;
    }
    let (head, tail): (String, String) = (chars[..k].iter().collect(), chars[k..].iter().collect());
    (format!("{head}-"), crate::desktop::fit_label(&tail, room, measure))
}

// ---- the exact name ------------------------------------------------------------

/// A name as typed to find it: lower case, and the system's own also without
/// "Standard" ("Standard Files" is found as "files"; "Golem Files", its name
/// until 2026-11-22, too).
fn spoken(name: &str) -> [String; 2] {
    let n = name.trim().to_lowercase();
    let bare = n.strip_prefix("standard ").or_else(|| n.strip_prefix("golem ")).unwrap_or(&n).to_owned();
    [n, bare]
}

/// THE EXACT NAME (Max, 2026-10-22: "'googl' muestra la grilla, agrego la e
/// queda solo Google, agrego un espacio y aparece la grilla sin Google"):
/// which of the apps named `names` (used `used` much) what was typed leaves —
/// `None`: all of them, as ranked.
/// - The query IS an app's name: that app alone (the most used of several
///   of that name: Standard Files over Nautilus's "Files").
/// - The query ends in a SPACE after a name: the apps whose names go on past
///   it ("google " → Keep, Docs, Calendar…; "youtube " → YouTube Music),
///   without the one of that very name.
fn narrow(query: &str, names: &[&str], used: &[u32]) -> Option<Vec<usize>> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    if query.ends_with(char::is_whitespace) {
        let past = format!("{q} ");
        let on: Vec<usize> = (0..names.len()).filter(|&i| spoken(names[i]).iter().any(|n| n.starts_with(&past))).collect();
        return (!on.is_empty()).then_some(on);
    }
    let exact = (0..names.len()).filter(|&i| spoken(names[i]).contains(&q));
    exact.max_by_key(|&i| (used.get(i).copied().unwrap_or(0), std::cmp::Reverse(i))).map(|i| vec![i])
}

// ---- the recents --------------------------------------------------------------

/// The value of attribute `name` in a tag's text.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let at = tag.find(&key)? + key.len();
    let len = tag[at..].find('"')?;
    Some(&tag[at..at + len])
}

/// A command's program, as a name: `'/nix/store/…/bin/gimp-3.0 %U'` → `gimp-3.0`.
fn program(exec: &str) -> String {
    let exec = exec.replace("&apos;", "'").replace("&quot;", "\"");
    let first = exec.trim().trim_matches(|c| c == '\'' || c == '"').split_whitespace().next().unwrap_or("");
    first.rsplit('/').next().unwrap_or(first).to_lowercase()
}

/// Whether a record's app (its `name`, its `exec`) is the one `keys` names
/// (lowercased: the app's name, its desktop id, its program).
fn is_app(name: &str, exec: &str, keys: &[String]) -> bool {
    let (name, prog) = (name.to_lowercase(), program(exec));
    keys.iter().any(|k| *k == name || *k == prog || prog.strip_prefix(k.as_str()).is_some_and(|rest| rest.starts_with('-')))
}

/// A time as the record writes it ("2026-10-01T10:00:00Z", maybe with a
/// fraction of a second), as unix seconds.
pub(crate) fn iso_secs(s: &str) -> Option<f64> {
    let (date, time) = s.trim().trim_end_matches('Z').split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.split(':');
    let (h, mi) = (t.next()?.parse::<i64>().ok()?, t.next()?.parse::<i64>().ok()?);
    let sec: f64 = t.next()?.parse().ok()?;
    // Days since 1970 of a civil date (H. Hinnant's).
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days as f64 * 86_400.0 + (h * 3600 + mi * 60) as f64 + sec)
}

/// A file the record says an app opened: when last, how many times.
#[derive(Debug, Clone, PartialEq)]
struct Opened {
    path: PathBuf,
    when: String,
    count: u32,
}

/// The files of the system's record (`recently-used.xbel`) that the app
/// `keys` names opened, newest first, each once.
fn xbel_by_app(text: &str, keys: &[String]) -> Vec<Opened> {
    let mut found: Vec<Opened> = Vec::new();
    for part in text.split("<bookmark ").skip(1) {
        let Some(tag) = part.split('>').next() else {
            continue;
        };
        let tag = format!(" {tag}");
        let Some(path) = attr(&tag, "href").and_then(|h| h.strip_prefix("file://")) else {
            continue;
        };
        let mut when: Option<(String, u32)> = None;
        for app in part.split("<bookmark:application ").skip(1) {
            let app = format!(" {}", app.split('>').next().unwrap_or(""));
            if is_app(attr(&app, "name").unwrap_or(""), attr(&app, "exec").unwrap_or(""), keys) {
                let count = attr(&app, "count").and_then(|c| c.parse().ok()).unwrap_or(1);
                when = Some((attr(&app, "modified").unwrap_or("").to_owned(), count));
            }
        }
        let Some((when, count)) = when else {
            continue;
        };
        let when = ["visited", "modified", "added"].iter().filter_map(|k| attr(&tag, k)).chain([when.as_str()]).max().unwrap_or("");
        let path = PathBuf::from(crate::trash::decode_path(&path.replace("&amp;", "&")));
        found.push(Opened { path, when: when.to_owned(), count });
    }
    found.sort_by(|a, b| b.when.cmp(&a.when));
    let mut seen = std::collections::HashSet::new();
    found.into_iter().filter(|o| seen.insert(o.path.clone())).collect()
}

/// VLC's own list (`vlc-qt-interface.conf`, `[RecentsMRL]` `list=`), newest
/// first: its files and folders.
fn vlc_recents(text: &str) -> Vec<PathBuf> {
    let mut section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line == "[RecentsMRL]";
        } else if let Some(list) = line.strip_prefix("list=").filter(|_| section) {
            return list
                .split(", ")
                .filter_map(|mrl| mrl.trim().strip_prefix("file://").or_else(|| mrl.trim().strip_prefix("directory://")))
                .map(|p| PathBuf::from(crate::trash::decode_path(p)))
                .collect();
        }
    }
    Vec::new()
}

/// What `app` opened lately that is still there — files and folders, each
/// with when it was last opened and how much it is in use (its count in the
/// record, forgetting as the dock's launches do), newest first. Its program
/// names it too unless `shared` (other apps start through the same one: a
/// wrapper's records are theirs).
fn recent_for(app: &AppEntry, shared: bool) -> Vec<(PathBuf, f64, f64)> {
    let home = crate::filer::home();
    let prog = program(&app.exec);
    let mut keys = vec![app.name.to_lowercase(), app.id.to_lowercase()];
    if !shared {
        keys.push(prog.clone());
    }
    keys.extend(app.id.rsplit('.').next().map(str::to_lowercase));
    let now = crate::usage::now_secs();
    let xbel = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"))
        .join("recently-used.xbel");
    let mut all: Vec<(PathBuf, f64, f64)> = xbel_by_app(&std::fs::read_to_string(xbel).unwrap_or_default(), &keys)
        .into_iter()
        .map(|o| {
            let last = iso_secs(&o.when).unwrap_or(0.0);
            (o.path, last, f64::from(o.count) * crate::usage::decayed(now - last))
        })
        .collect();
    // VLC's own list says no times: after what the record does.
    if prog == "vlc" {
        let conf = home.join(".config/vlc/vlc-qt-interface.conf");
        all.extend(vlc_recents(&std::fs::read_to_string(conf).unwrap_or_default()).into_iter().map(|p| (p, 0.0, 0.0)));
    }
    let mut seen = std::collections::HashSet::new();
    all.into_iter().filter(|(p, _, _)| p.exists() && seen.insert(p.clone())).collect()
}

/// What `app` opened lately, as recents in THE ORDER (`web_actions::rank`,
/// the owner's picks counted in), as `wanted` wants them — read off the loop.
fn files_recents(app: &AppEntry, shared: bool, wanted: &web_actions::Wanted) -> Vec<web_actions::Recent> {
    let name_of = |path: &Path| path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
    let files = recent_for(app, shared)
        .into_iter()
        .filter(|(path, last, _)| wanted.keeps(&path.to_string_lossy(), &name_of(path), *last))
        .map(|(path, last, score)| {
            let (pick, picked) = wanted.picks.get(&*path.to_string_lossy()).copied().unwrap_or((0.0, 0.0));
            ((path, last), last.max(picked), score + 3.0 * pick)
        })
        .collect();
    web_actions::rank(files, wanted.max)
        .into_iter()
        .map(|(path, last)| web_actions::Recent {
            title: name_of(&path),
            dir: path.is_dir(),
            url: path.to_string_lossy().into_owned(),
            picture: None,
            aspect: None,
            last,
            times: 0,
            played: false,
            big: None,
        })
        .collect()
}

/// The recents `source` has, as `wanted` wants them — read off the loop.
fn read_recents(source: &Source, wanted: &web_actions::Wanted) -> web_actions::Reading {
    let only = |recents| web_actions::Reading { recents, ..Default::default() };
    match source {
        Source::Webapp { site, start, name, .. } => web_actions::webapp_reading(*site, start, name, wanted),
        Source::Browser(browser, skip) => web_actions::browser_reading(browser, skip, wanted),
        Source::Files { app, shared } => only(files_recents(app, *shared, wanted)),
        Source::Folder { dir, except } => only(folder_recents(dir, except, wanted)),
    }
}

/// The things in `dir` but the hidden, the newest first, as `wanted` wants
/// them (their words; never "put away": they are not recents) — read off
/// the loop.
fn folder_recents(dir: &Path, except: &str, wanted: &web_actions::Wanted) -> Vec<web_actions::Recent> {
    let mut all: Vec<web_actions::Recent> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let title = e.file_name().to_string_lossy().into_owned();
            let ft = e.file_type().ok()?;
            if title.starts_with('.') || ft.is_symlink() {
                return None;
            }
            let url = e.path().to_string_lossy().into_owned();
            if url == except {
                return None;
            }
            let last = e.metadata().map_or(0.0, |m| crate::file_search::mtime_of(&m));
            wanted.says(&url, &title).then_some(web_actions::Recent {
                url,
                title,
                picture: None,
                dir: ft.is_dir(),
                aspect: None,
                last,
                times: 0,
                played: false,
                big: None,
            })
        })
        .collect();
    all.sort_by(|a, b| b.last.total_cmp(&a.last));
    all.truncate(wanted.max);
    all
}

/// A found file Shift took to its ROW (`box_shift`, `add_file_row`): what
/// it is, and the query it was taken at (typing goes back).
#[derive(Debug, Clone)]
pub(crate) struct FocusFile {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub typed: String,
    /// The other files picked with it (the deep search's): the row acts on
    /// them all.
    pub more: Vec<String>,
}

impl FocusFile {
    /// Every file the row acts on: it, then the others picked.
    pub(crate) fn paths(&self) -> Vec<String> {
        std::iter::once(self.path.clone()).chain(self.more.iter().cloned()).collect()
    }
}

/// A webapp's site, when Golem knows it (by its slug, else its address).
fn site_of(slug: &str, start: &str) -> Option<&'static web_actions::Site> {
    let host = web_actions::origin(start).map(|(_, h)| h);
    web_actions::site(slug).or_else(|| web_actions::site_of_host(host.as_deref()?))
}

// ---- the actions ----------------------------------------------------------------

/// What an action does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Does {
    /// One of the app's desktop actions or Golem's, or a page of its site
    /// (`web_actions.rs`): its command.
    Run(String),
    /// A search of a site asked by name ("amazon zapatillas"): its command,
    /// no app alone.
    Open(String),
    /// Take the app away.
    Uninstall,
    /// Its windows, every one, in a spread (waveview's `spread_app`).
    ShowAll,
    /// A found file's row (`add_file_row`): it shown big (Quick Look), in
    /// its folder (Golem Files, it selected), on the clipboard as a file,
    /// its path on the clipboard.
    QuickLook,
    ShowInFiles,
    CopyFile,
    CopyPath,
    /// …opened with this app (its desktop id): its own command, terminal and
    /// graphics card, and noted as opened by it.
    OpenWith(String),
    /// …put in the bin (every file picked, the deep search's).
    Bin,
    /// Every file picked opened, each with its app.
    OpenAll,
    /// Close every window it has.
    CloseAll,
}

/// One of the lone app's actions.
#[derive(Debug, Clone)]
pub(crate) struct Action {
    /// Its name, as its cell says it.
    pub name: String,
    pub does: Does,
    /// Its symbol (an index of `SYMBOLS`).
    pub symbol: usize,
}

/// The lone app's row: its actions, the cells they stand in, its recents.
#[derive(Debug, Default)]
pub(crate) struct Actions {
    /// The app they are of (its desktop id); `None` while no app is alone.
    pub app: Option<String>,
    /// The actions in the row's order, left to right — the app not among
    /// them: it stands after the first `left`.
    pub list: Vec<Action>,
    pub left: usize,
    /// The entry each action's cell is, this refilter (`list` order).
    pub cells: Vec<usize>,
    /// The recents' entries, in their row's order.
    pub recents: Vec<usize>,
    /// The recents' title ("Recent in VLC"), while there are any.
    pub title: Option<String>,
    /// The grid's columns the row was laid out for.
    pub cols: usize,
    /// Since when Uninstall has been asking to be sure.
    pub armed: Option<Instant>,
    /// Whether its pages open in its window (a webapp, a browser): that
    /// window is brought forward (Seam cannot raise one on Wayland).
    pub web: bool,
    /// The installed webapp a search opens in (its entry).
    pub opener: Option<usize>,
    /// The app whose recents they are (its desktop id): the lone app, or
    /// the one a search is in (its recents that say the words).
    pub recents_of: Option<String>,
    /// What each recent is, as the owner's picks are kept (its address or
    /// path), in `recents`' order; and each as it was read.
    pub recent_keys: Vec<String>,
    pub recent_items: Vec<web_actions::Recent>,
    /// The recents' page shown, and how many there are.
    pub recent_page: usize,
    pub recent_pages: usize,
    /// Each recent preview's shape (entry, width / height), drawn whole.
    pub shapes: Vec<(usize, f32)>,
    /// The page that went, sliding out, and which way the pages went.
    pub leaving: Vec<content::Leaving>,
    pub turn_dir: f32,
}

/// Where a lone app's recent pages come from and how they open
/// (`web_actions.rs`).
#[derive(Clone)]
enum Source {
    /// A webapp — EVERY one, never the files path (its program is Seam's,
    /// whose records are the files Seam opened): its pages in Seam's
    /// history, opened in its window. Its site when Golem knows it (`SITES`).
    Webapp { site: Option<&'static web_actions::Site>, slug: String, start: String, name: String },
    /// A browser: its own history, opened by it — none of the sites in its
    /// second (Seam's: the installed webapps', whose pages are theirs).
    Browser(web_actions::Browser, Vec<String>),
    /// Any other app: the files it opened (the system's record, VLC's own
    /// list), opened by it — read off the loop too (the record is read
    /// whole and each file looked for: a stick or a share that does not
    /// answer must not hold the box). Its program names it unless `shared`.
    Files { app: AppEntry, shared: bool },
    /// A found file's folder (Shift took the file to its row): the other
    /// things in it (`except` that file), the newest first.
    Folder { dir: PathBuf, except: String },
}

/// What a search cell searches in.
#[derive(Clone, Copy)]
enum Searching {
    /// A site (and the installed webapp of it the query named, if it did).
    Site(&'static web_actions::Site, Option<usize>),
    /// A browser (its entry): the web, with its own engine.
    Browser(usize),
}

/// A browser's search of the web for `words`: its command and the address.
/// The Firefox family is asked to search with its own engine
/// (`--search`); Chromium's take the address of theirs (Brave's own, Edge's
/// Bing, the rest Google's).
fn browser_search(exec: &str, words: &str) -> (String, String) {
    let prog = program(exec);
    if matches!(prog.as_str(), "seam" | "firefox" | "firefox-esr" | "librewolf") {
        return (format!("{exec} --search {}", launch::shell_quote(words)), format!("--search {words}"));
    }
    let q: String = words.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        b' ' => "+".to_owned(),
        _ => format!("%{b:02X}"),
    }).collect();
    let url = if prog.contains("brave") {
        format!("https://search.brave.com/search?q={q}")
    } else if prog.contains("edge") {
        format!("https://www.bing.com/search?q={q}")
    } else {
        format!("https://www.google.com/search?q={q}")
    };
    (format!("{exec} {}", launch::shell_quote(&url)), url)
}

/// How many measured names are kept before they are measured afresh.
const NAME_FIT_KEPT: usize = 4000;

/// A recents' page's width in the pager's own units (the slide is drawn in
/// the row's real width).
const RECENT_STRIP: f32 = 1000.0;

/// How many recents are read: a line a page, at most `RECENT_PAGES`.
const RECENT_MAX: usize = 24;
const RECENT_PAGES: usize = 4;

/// How long a copied link is offered in its app's row ("Open copied link").
const COPIED_FOR: Duration = Duration::from_secs(3600);

impl Actions {
    /// The Uninstall action's place in `list`.
    fn uninstall(&self) -> Option<usize> {
        self.list.iter().position(|a| a.does == Does::Uninstall)
    }

    /// How many cells the app's row has (the app and its actions; a
    /// search's, its cell alone).
    fn row(&self) -> usize {
        self.list.len() + usize::from(self.app.is_some())
    }

    /// Whether the row is a site's search (no app alone).
    fn searching(&self) -> bool {
        self.app.is_none() && self.list.first().is_some_and(|a| matches!(a.does, Does::Open(_)))
    }
}

/// Which of `right` the room beside the app keeps: the app's own and
/// Golem's actions give way from the end, Uninstall last of all.
fn keep_right(right: &mut Vec<Action>, room: usize) {
    while right.len() > room {
        let at = right.iter().rposition(|a| a.does != Does::Uninstall).unwrap_or(right.len() - 1);
        right.remove(at);
    }
}

impl App {
    /// Whether the dock can uninstall `id`: a package it installed, or an
    /// installed webapp — as `uninstall_app` does them; nothing busy.
    pub(crate) fn can_uninstall(&self, id: &str) -> bool {
        !self.busy_ids.contains(id)
            && ((self.removable_ids.contains(id) && self.managed.attr_for_app(id).is_some())
                || self.installed_webapp_slug(id).is_some())
    }

    /// The action entry `index` is, as its place in the list.
    pub(crate) fn action_of(&self, index: usize) -> Option<usize> {
        self.entries.get(index)?.id.strip_prefix(PREFIX)?.parse().ok()
    }

    /// Whether entry `index` is one of the lone app's cells (an action or a
    /// recent): nothing to drag.
    pub(crate) fn lone_owns(&self, index: usize) -> bool {
        let a = &self.search.actions;
        a.cells.contains(&index) || a.recents.contains(&index)
    }

    /// Where the lone app stands in its row (the cell under the title),
    /// while one is alone.
    pub(crate) fn lone_anchor(&self) -> Option<usize> {
        let a = &self.search.actions;
        match &a.app {
            Some(_) => Some(a.left),
            // (A site's search stands alone in its row, in the middle.)
            None => a.searching().then_some(0),
        }
    }

    /// The room opened under the app's row while it has recents.
    pub(crate) fn lone_room(&self) -> f32 {
        if self.search.actions.title.is_some() {
            RECENT_ROOM * self.icon_scale()
        } else {
            0.0
        }
    }

    /// The Apps grid's columns now.
    fn apps_cols(&self) -> usize {
        let layout = self.layout_at(self.ui.extent_of(crate::state::Target::Open));
        layout.sections[content::SECTION_APPS].cols.max(1)
    }

    /// After a search's Apps are ranked (`refilter`): when they are ONE app,
    /// lay its row out around it — its actions as cells of their own, its
    /// windows' on the left, its recents under it. The same app keeps its
    /// asking; another starts afresh.
    pub(crate) fn add_action_cells(&mut self, apps: &mut Vec<usize>, resting: bool) {
        // A found file Shift took to its row: that row, until what is typed
        // changes.
        if let Some(f) = self.search.focus_file.clone() {
            if f.typed == self.search.query && !self.control_panel {
                self.add_file_row(apps, &f);
                return;
            }
            self.search.focus_file = None;
        }
        // An app Shift took to its row: that app alone, whatever was typed
        // — until what is typed changes (`box_shift`).
        let focused = match &self.search.focus {
            Some((id, typed, _)) if *typed == self.search.query => {
                self.entries[..self.base_len.min(self.entries.len())].iter().position(|e| e.id == *id)
            }
            _ => None,
        };
        if focused.is_none() {
            self.search.focus = None;
        }
        if let Some(i) = focused {
            *apps = vec![i];
        }
        // The exact name: that app alone; a space after it, the ones past it.
        if !resting && !self.control_panel && focused.is_none() {
            let names: Vec<&str> = apps.iter().map(|&i| self.entries[i].name.as_str()).collect();
            let used: Vec<u32> = apps.iter().map(|&i| self.usage.count(&self.entries[i].id)).collect();
            if let Some(kept) = narrow(&self.search.query, &names, &used) {
                *apps = kept.into_iter().map(|k| apps[k]).collect();
            }
        }
        // A site's search asked by its name: its cell first, no app alone —
        // unless what is typed begins an app's name ("google maps", "youtube
        // music" are apps to find, not searches).
        // The app Shift wrote the name of: what is typed after its name
        // searches in it — even what begins another app's name ("Amazon P…"
        // before "Amazon Prime") —, for as long as the name stays written.
        let after_shift = self.search.shifted.as_ref().and_then(|(id, name)| {
            let rest = self.search.query.strip_prefix(name.as_str())?;
            let i = self.entries[..self.base_len.min(self.entries.len())].iter().position(|e| e.id == *id)?;
            Some((i, rest.trim().to_owned()))
        });
        if after_shift.is_none() {
            self.search.shifted = None;
        }
        if let Some((i, words)) = after_shift.filter(|(_, w)| !w.is_empty() && !resting && !self.control_panel) {
            if let Some(target) = self.searches_in(i) {
                self.add_search_cell(apps, target, &words);
                return;
            }
        }
        if !resting && !self.control_panel && focused.is_none() {
            if let Some((target, words)) = self.search_asked(&self.search.query) {
                if !self.begins_a_name(&self.search.query) {
                    self.add_search_cell(apps, target, &words);
                    return;
                }
            }
        }
        let lone = match apps.as_slice() {
            &[only] if !resting && !self.control_panel && (!self.search.query.is_empty() || focused.is_some()) => Some(only),
            _ => None,
        };
        let Some((index, entry)) = lone.and_then(|i| Some((i, self.entries.get(i)?.clone()))) else {
            self.search.actions = Actions::default();
            return;
        };
        let cols = self.apps_cols();
        let side = cols.saturating_sub(1) / 2;
        // To the right: its own actions, Golem's, Uninstall.
        let mut right: Vec<Action> = entry
            .path
            .as_deref()
            .map(waverunner_core::index::desktop_actions)
            .unwrap_or_default()
            .into_iter()
            .map(|a| Action { symbol: symbol_for(&entry.id, &a.id, &a.name), name: a.name, does: Does::Run(a.exec) })
            .collect();
        right.extend(known_for(&entry.id).map(|k| Action {
            name: tr(k.name).to_string(),
            does: Does::Run(k.exec.to_owned()),
            symbol: symbol(k.symbol),
        }));
        // A webapp: the pages Golem knows its site has, in its window.
        let source = self.source_of(&entry);
        if let Some(Source::Webapp { site: Some(site), slug, start, .. }) = &source {
            let start = web_actions::origin(start).map_or_else(|| start.clone(), |(o, _)| o);
            right.extend(site.links.iter().map(|l| Action {
                name: tr(l.name).to_string(),
                does: Does::Run(webapps::app_open_exec(slug, &web_actions::link_url(l, &start))),
                symbol: symbol(l.symbol),
            }));
        }
        // A LINK COPIED lately (Max, 2026-10-27): of its site, in a webapp's
        // row; any, in a browser's. First beside it: it is why one came.
        if let Some(exec) = source.as_ref().and_then(|src| self.copied_link_exec(&entry, src)) {
            right.insert(0, Action { name: tr("Open copied link").to_string(), does: Does::Run(exec), symbol: symbol("link") });
        }
        if self.can_uninstall(&entry.id) {
            right.push(Action {
                name: fill(tr("Uninstall {app}"), &[("app", &entry.name)]),
                does: Does::Uninstall,
                symbol: symbol("trash"),
            });
        }
        keep_right(&mut right, side);
        // To the left, while it has windows: Show all beside it, Close all past it.
        let mut left: Vec<Action> = Vec::new();
        if self.running.get(&index).is_some_and(|w| !w.is_empty()) {
            left.push(Action { name: tr("Show all windows").to_string(), does: Does::ShowAll, symbol: symbol("spread") });
            left.push(Action { name: tr("Close all windows").to_string(), does: Does::CloseAll, symbol: symbol("close") });
        }
        left.truncate(side);
        left.reverse();
        let same = self.search.actions.app.as_deref() == Some(entry.id.as_str());
        let armed = self.search.actions.armed.filter(|_| same);
        let page = if same { self.search.actions.recent_page } else { 0 };
        // (The page that went goes on sliding out through a refilter.)
        let (leaving, turn_dir) = if same {
            (std::mem::take(&mut self.search.actions.leaving), self.search.actions.turn_dir)
        } else {
            self.search.recent_pager.reset();
            (Vec::new(), 0.0)
        };
        let n_left = left.len();
        left.extend(right);
        self.search.actions = Actions {
            app: Some(entry.id.clone()),
            list: left,
            left: n_left,
            cols,
            armed,
            web: matches!(source, Some(Source::Webapp { .. } | Source::Browser(..))),
            leaving,
            turn_dir,
            ..Default::default()
        };
        let (placeholder, layer) = (
            self.placeholders.get(index).copied().unwrap_or(false),
            self.icon_layers.get(index).copied().unwrap_or(index as u32),
        );
        for n in 0..self.search.actions.list.len() {
            let name = self.action_label(n);
            let exec = match &self.search.actions.list[n].does {
                Does::Run(exec) => exec.clone(),
                _ => String::new(),
            };
            let cell = AppEntry {
                id: format!("{PREFIX}{n}"),
                name,
                description: None,
                exec,
                icon: entry.icon.clone(),
                startup_wm_class: None,
                needs_terminal: entry.needs_terminal,
                path: None,
            };
            let at = self.push_transient(cell, apps::EntryKind::App, placeholder, layer);
            self.search.actions.cells.push(at);
        }
        let cells = &self.search.actions.cells;
        *apps = cells[..n_left].iter().copied().chain([index]).chain(cells[n_left..].iter().copied()).collect();
        // Under it: what it opened lately (`add_recents`).
        if let Some(source) = source {
            let recents = self.add_recents(index, &source, page, None, (placeholder, layer));
            apps.extend(recents);
        }
    }

    /// Under the row: what app `index` opened lately, opened again in it by
    /// a click — a webapp's or a browser's pages, else files —, in THE
    /// ORDER (the three newest, then by use: `web_actions::rank`), a line a
    /// PAGE (`page` shown); a search in it, those that say its `words`.
    /// None while the Launcher page has them off, none put away (Delete,
    /// Clear). Their entries, in their line's order.
    fn add_recents(&mut self, index: usize, source: &Source, page: usize, words: Option<&str>, looks: (bool, u32)) -> Vec<usize> {
        // (A folder's things are not recents: neither switched off nor put away.)
        let folder = matches!(source, Source::Folder { .. });
        if self.settings.launcher_recents_off && !folder {
            return Vec::new();
        }
        let Some(entry) = self.entries.get(index).cloned() else {
            return Vec::new();
        };
        let cols = self.search.actions.cols.max(1);
        let pages = |n: usize| n.div_ceil(cols).min(RECENT_PAGES);
        let mut all = match words {
            Some(words) => self.found_recents(&entry.id, source, words),
            None => self.web_recents(&entry.id, source),
        };
        // (One put away while it was being read: not again.)
        let forgot = &self.search.web.forgot;
        all.retain(|r| folder || forgot.keeps(&r.url, r.last));
        let (n, page) = (pages(all.len()), page.min(pages(all.len()).saturating_sub(1)));
        self.search.actions.recents_of = Some(entry.id.clone());
        self.search.actions.recent_pages = n;
        self.search.actions.recent_page = page;
        let mut out = Vec::new();
        for item in all.into_iter().skip(page * cols).take(cols) {
            let exec = match source {
                Source::Webapp { slug, .. } => webapps::app_open_exec(slug, &item.url),
                Source::Browser(..) | Source::Files { .. } => format!("{} {}", entry.exec, launch::shell_quote(&item.url)),
                Source::Folder { .. } => format!("xdg-open {}", launch::shell_quote(&item.url)),
            };
            self.search.actions.recent_keys.push(item.url.clone());
            self.search.actions.recent_items.push(item.clone());
            let aspect = item.aspect;
            let at = match source {
                Source::Files { .. } | Source::Folder { .. } => self.push_transient_file(&item.url, &item.title, exec, item.dir),
                _ => self.push_web_recent(item, exec, looks),
            };
            if let Some(a) = aspect.filter(|a| a.is_finite() && *a > 0.1 && *a < 10.0) {
                self.search.actions.shapes.push((at, a));
            }
            self.search.actions.recents.push(at);
            out.push(at);
        }
        if !out.is_empty() {
            self.search.actions.title = Some(match source {
                Source::Folder { dir, .. } => fill(tr("In {folder}"), &[("folder", &dir.file_name().map_or_else(|| dir.to_string_lossy(), |n| n.to_string_lossy()))]),
                _ => fill(tr("Recent in {app}"), &[("app", &entry.name)]),
            });
        }
        out
    }

    /// SHIFT ON A FOUND FILE (Max, 2026-10-27: "do 1 to 7"): its row, as an
    /// app's — the file in the middle, under the title; to its right Open
    /// with the app that opens its kind, Quick Look, the next two apps that
    /// can open it, Copy path; to its left (where an app's windows are) Show
    /// in Files and Copy (the file, to be pasted) — each side giving way from
    /// its end as the room asks; under
    /// it, "In <folder>": the other things in its folder — a folder's, what
    /// is in it —, the newest first, a line a page (`folder_recents`). The apps that open it are asked
    /// off the loop (`file_openers`); the row is laid out again when they
    /// come.
    fn add_file_row(&mut self, apps: &mut Vec<usize>, f: &FocusFile) {
        let cols = self.apps_cols();
        let side = cols.saturating_sub(1) / 2;
        // (Several picked: the first stands for them, named by how many.)
        let shown = if f.more.is_empty() { f.name.clone() } else { fill(tr("{n} files"), &[("n", &(f.more.len() + 1).to_string())]) };
        let index = self.push_transient_file(&f.path, &shown, format!("xdg-open {}", launch::shell_quote(&f.path)), f.is_dir);
        let looks = |app: &App, i: usize| (app.placeholders.get(i).copied().unwrap_or(true), app.icon_layers.get(i).copied().unwrap_or(0));
        let own = looks(self, index);
        let base = self.base_len.min(self.entries.len());
        let openers: Vec<usize> = if f.is_dir {
            Vec::new()
        } else {
            self.file_openers(&f.path).iter().filter_map(|id| self.entries[..base].iter().position(|e| e.id == *id)).take(3).collect()
        };
        let open_with = |app: &App, i: usize| -> (Action, (bool, u32)) {
            let e = &app.entries[i];
            (
                Action { name: fill(tr("Open with {app}"), &[("app", &e.name)]), does: Does::OpenWith(e.id.clone()), symbol: symbol("openwith") },
                looks(app, i),
            )
        };
        let act = |name: &'static str, does: Does, sym: &str| (Action { name: tr(name).to_string(), does, symbol: symbol(sym) }, own);
        let set = !f.more.is_empty();
        let mut right: Vec<(Action, (bool, u32))> = Vec::new();
        if set {
            // (Several picked: what can be done to them all.)
            right.push(act("Open all", Does::OpenAll, "open"));
            right.push(act("Copy paths", Does::CopyPath, "link"));
        } else {
            right.extend(openers.first().map(|&i| open_with(self, i)));
            right.push(act("Quick Look", Does::QuickLook, "eye"));
            right.extend(openers.get(1).map(|&i| open_with(self, i)));
            right.push(act("Copy path", Does::CopyPath, "link"));
            right.extend(openers.get(2).map(|&i| open_with(self, i)));
        }
        right.truncate(side);
        // (Nearest the file first, then laid out leftward; the bin furthest.)
        let mut left = vec![
            act("Show in Files", Does::ShowInFiles, "folder"),
            act(if set { "Copy all" } else { "Copy" }, Does::CopyFile, "copy"),
            act("Move to Bin", Does::Bin, "trash"),
        ];
        left.truncate(cols.saturating_sub(1 + right.len()).min(side));
        left.reverse();
        let n_left = left.len();
        left.extend(right);
        let right = left;
        // (The same file goes on turning its pages, the page that went still
        // sliding out; another starts afresh.)
        let same = self.search.actions.app.as_deref() == Some(f.path.as_str());
        let (page, leaving, turn_dir) = if same {
            let a = &mut self.search.actions;
            (a.recent_page, std::mem::take(&mut a.leaving), a.turn_dir)
        } else {
            self.search.recent_pager.reset();
            (0, Vec::new(), 0.0)
        };
        let (list, looks_of): (Vec<Action>, Vec<(bool, u32)>) = right.into_iter().unzip();
        self.search.actions = Actions { app: Some(f.path.clone()), list, left: n_left, cols, leaving, turn_dir, ..Default::default() };
        for (n, (placeholder, layer)) in looks_of.into_iter().enumerate() {
            let cell = AppEntry {
                id: format!("{PREFIX}{n}"),
                name: self.action_label(n),
                description: None,
                exec: match &self.search.actions.list[n].does {
                    Does::Run(exec) => exec.clone(),
                    _ => String::new(),
                },
                icon: None,
                startup_wm_class: None,
                needs_terminal: false,
                path: None,
            };
            let at = self.push_transient(cell, apps::EntryKind::App, placeholder, layer);
            self.search.actions.cells.push(at);
        }
        let cells = &self.search.actions.cells;
        *apps = cells[..n_left].iter().copied().chain([index]).chain(cells[n_left..].iter().copied()).collect();
        let dir = if f.is_dir { PathBuf::from(&f.path) } else { Path::new(&f.path).parent().map(Path::to_path_buf).unwrap_or_default() };
        // (Itself is not one of the others: left out as they are read.)
        let under = self.add_recents(index, &Source::Folder { dir, except: f.path.clone() }, page, None, own);
        apps.extend(under);
    }

    /// The apps that open the file at `path`, the system's choice first
    /// (their desktop ids): as asked last, and asked off the loop when they
    /// were not (`filer::apps_for`); its row is laid out again when they come.
    fn file_openers(&mut self, path: &str) -> Vec<String> {
        if let Some(known) = self.search.openers.get(path) {
            return known.clone();
        }
        let asking = format!("open:{path}");
        if self.search.web.asking.insert(asking.clone()) {
            let key = path.to_owned();
            self.desktop_off_loop(
                {
                    let key = key.clone();
                    move || crate::filer::apps_for(&key)
                },
                move |app, ids| {
                    app.search.web.asking.remove(&asking);
                    info!("apps that open {key}: {ids:?}");
                    if app.search.openers.len() > 200 {
                        app.search.openers.clear();
                    }
                    app.search.openers.insert(key.clone(), ids);
                    if app.search.actions.app.as_deref() == Some(key.as_str()) {
                        app.recents_came(&key);
                    }
                },
            );
        }
        Vec::new()
    }

    /// The command that opens the link copied last in `app` — copied within
    /// `COPIED_FOR`, the clipboard's newest: a webapp's when it is a page of
    /// its site, a browser's whatever it is (Seam's: not one of the
    /// installed webapps', which open it in theirs).
    fn copied_link_exec(&self, app: &AppEntry, source: &Source) -> Option<String> {
        let clip = self.clip.history.first()?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
        if now.saturating_sub(clip.timestamp_ms) > COPIED_FOR.as_millis() as u64 {
            return None;
        }
        let url = clip.link_url()?;
        match source {
            Source::Webapp { site, slug, start, .. } => {
                web_actions::on_hosts(url, &web_actions::webapp_hosts(*site, start)).then(|| webapps::app_open_exec(slug, url))
            }
            Source::Browser(_, skip) => {
                (!web_actions::on_hosts(url, skip)).then(|| format!("{} {}", app.exec, launch::shell_quote(url)))
            }
            Source::Files { .. } | Source::Folder { .. } => None,
        }
    }

    /// Whether `query` begins the name of an app (installed, or one of the
    /// catalog's webapps).
    fn begins_a_name(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        let base = &self.entries[..self.base_len.min(self.entries.len())];
        base.iter().zip(&self.kinds).any(|(e, k)| *k == apps::EntryKind::App && e.name.to_lowercase().starts_with(&q))
    }

    /// The search of `site` for `words` as the first of Apps, selected: its
    /// webapp's icon (installed or in the catalog, else Seam's) with the
    /// search's symbol; Enter opens it in the webapp when it is installed,
    /// else in Seam.
    fn add_search_cell(&mut self, apps: &mut Vec<usize>, target: Searching, words: &str) {
        // (The same search goes on turning its recents' pages, as a lone
        // app's do; another starts afresh.)
        let was = std::mem::take(&mut self.search.actions);
        let same = was.list.first().is_some_and(|a| matches!(a.does, Does::Open(_))) && was.recents_of.is_some();
        let base = &self.entries[..self.base_len.min(self.entries.len())];
        let (exec, url, looks, opener, called) = match target {
            Searching::Site(site, app) => {
                let id = webapps::id_for_slug(site.slug);
                let webapp = app.or_else(|| base.iter().position(|e| e.id == id));
                let opener = webapp.filter(|&i| !self.is_catalog_webapp(i));
                let start = opener.and_then(|i| webapps::exec_app_url(&base[i].exec));
                let Some(url) = web_actions::search_url_from(site, words, start) else {
                    return;
                };
                // (In the webapp it is, by its own slug; else in Seam.)
                let slug = opener.and_then(|i| webapps::exec_app_slug(&base[i].exec)).unwrap_or(site.slug);
                let exec = match opener {
                    Some(_) => webapps::app_open_exec(slug, &url),
                    None => format!("seam {}", launch::shell_quote(&url)),
                };
                let looks = webapp.or_else(|| base.iter().position(|e| program(&e.exec) == "seam"));
                let called = opener.map_or_else(|| site.name.to_owned(), |i| base[i].name.clone());
                (exec, url, looks, opener, called)
            }
            Searching::Browser(i) => {
                let (exec, url) = browser_search(&base[i].exec, words);
                (exec, url, Some(i), Some(i), base[i].name.clone())
            }
        };
        let (placeholder, layer) = looks.map_or((true, 0), |i| {
            (self.placeholders.get(i).copied().unwrap_or(true), self.icon_layers.get(i).copied().unwrap_or(0))
        });
        // (On two lines: where, then the words — whole, as the box has room.)
        let name = format!("{}\n{}", fill(tr("Search {site}"), &[("site", &called)]), fill(tr("“{words}”"), &[("words", &words)]));
        info!("search cell: {name} → {url}");
        self.search.actions = Actions {
            list: vec![Action { name, does: Does::Open(exec.clone()), symbol: symbol("search") }],
            opener,
            web: true,
            cols: self.apps_cols(),
            ..Default::default()
        };
        let cell = AppEntry {
            id: format!("{PREFIX}0"),
            name: self.action_label(0),
            description: None,
            exec,
            icon: looks.and_then(|i| self.entries[i].icon.clone()),
            startup_wm_class: None,
            needs_terminal: false,
            path: None,
        };
        let at = self.push_transient(cell, apps::EntryKind::App, placeholder, layer);
        self.search.actions.cells.push(at);
        apps.insert(0, at);
        // RECENTS IN THE SEARCH (Max, 2026-10-27): under it, what the app it
        // searches in opened that says the words — "youtube daft", the Daft
        // Punk videos one watched —, in place of the other apps found.
        let Some(app) = opener else {
            return;
        };
        let Some(source) = self.entries.get(app).cloned().and_then(|e| self.source_of(&e)) else {
            return;
        };
        let same = same && was.recents_of.as_deref() == self.entries.get(app).map(|e| e.id.as_str());
        let page = if same { was.recent_page } else { 0 };
        if same {
            self.search.actions.leaving = was.leaving;
            self.search.actions.turn_dir = was.turn_dir;
        } else {
            self.search.recent_pager.reset();
        }
        let recents = self.add_recents(app, &source, page, Some(words), (placeholder, layer));
        if !recents.is_empty() {
            apps.truncate(1);
            apps.extend(recents);
        }
    }

    /// What a query asks to SEARCH in, and the words: an installed app it
    /// begins with BY NAME, then a space and words ("Amazon pixel 8" — as
    /// Shift writes the name, `box_shift`): a webapp whose site has a search,
    /// or a browser (the longest such name: "YouTube Music lofi" is YouTube
    /// Music's); else a site by one of its words ("yt gatos").
    fn search_asked(&self, query: &str) -> Option<(Searching, String)> {
        let q = query.trim_start();
        let lower = q.to_lowercase();
        let base = &self.entries[..self.base_len.min(self.entries.len())];
        let mut best: Option<(Searching, usize)> = None;
        for (i, e) in base.iter().enumerate() {
            if self.kinds.get(i) != Some(&apps::EntryKind::App) || self.is_catalog_webapp(i) {
                continue;
            }
            let name = e.name.trim().to_lowercase();
            let n = name.chars().count();
            // (A name of one letter — X — asks only Shift-written: "x men"
            // typed is not a search of X.)
            if n < 2 || !lower.starts_with(&format!("{name} ")) || best.as_ref().is_some_and(|(_, m)| *m >= n) {
                continue;
            }
            if let Some(t) = self.searches_in(i) {
                best = Some((t, n));
            }
        }
        if let Some((target, n)) = best {
            let words: String = q.chars().skip(n).collect::<String>().trim().to_owned();
            if !words.is_empty() {
                return Some((target, words));
            }
        }
        web_actions::asked(query).map(|(site, words)| (Searching::Site(site, None), words))
    }

    /// What app `i` searches in, when it can: a webapp whose site has a
    /// search, or a browser.
    fn searches_in(&self, i: usize) -> Option<Searching> {
        let e = self.entries.get(i)?;
        match webapps::exec_app_slug(&e.exec) {
            Some(slug) => {
                let start = webapps::exec_app_url(&e.exec).unwrap_or_default();
                site_of(slug, start).filter(|s| s.search.is_some()).map(|s| Searching::Site(s, Some(i)))
            }
            None => web_actions::browser_for(&program(&e.exec)).map(|_| Searching::Browser(i)),
        }
    }

    /// Where an app's recent pages come from: a webapp (every one), or a
    /// browser's history — Seam's without the installed webapps' sites.
    fn source_of(&self, app: &AppEntry) -> Option<Source> {
        if let Some(slug) = webapps::exec_app_slug(&app.exec) {
            let start = webapps::exec_app_url(&app.exec).unwrap_or_default().to_owned();
            let site = site_of(slug, &start);
            return Some(Source::Webapp { site, slug: slug.to_owned(), start, name: app.name.clone() });
        }
        let base = &self.entries[..self.base_len.min(self.entries.len())];
        let Some(browser) = web_actions::browser_for(&program(&app.exec)) else {
            let prog = program(&app.exec);
            let shared = base.iter().filter(|e| program(&e.exec) == prog).count() > 1;
            return Some(Source::Files { app: app.clone(), shared });
        };
        let skip = if browser == web_actions::seam() {
            let base = &self.entries[..self.base_len.min(self.entries.len())];
            (0..base.len())
                .filter(|&i| !self.is_catalog_webapp(i))
                .filter_map(|i| {
                    let exec = &base[i].exec;
                    let (slug, start) = (webapps::exec_app_slug(exec)?, webapps::exec_app_url(exec)?);
                    Some(web_actions::webapp_hosts(site_of(slug, start), start))
                })
                .flatten()
                .collect()
        } else {
            Vec::new()
        };
        Some(Source::Browser(browser, skip))
    }

    /// The recent pages of app `id` from `source`: those read lately, and a
    /// reading asked for off the loop when they are not fresh (the row is
    /// laid out again when it brings something new while the app is still
    /// alone).
    fn web_recents(&mut self, id: &str, source: &Source) -> Vec<web_actions::Recent> {
        let got = self.search.web.got.get(id).cloned();
        let fresh = got.as_ref().is_some_and(|(at, _)| at.elapsed() < web_actions::FRESH);
        if !fresh && self.search.web.asking.insert(id.to_owned()) {
            let (key, source, wanted) = (id.to_owned(), source.clone(), self.recents_wanted(Vec::new()));
            self.desktop_off_loop(
                move || read_recents(&source, &wanted),
                move |app, reading| {
                    app.search.web.asking.remove(&key);
                    let pages = app.recents_tidy(reading);
                    info!("web recents of {key}: {}", pages.len());
                    let new = app.search.web.got.get(&key).is_none_or(|(_, old)| *old != pages);
                    app.search.web.got.insert(key.clone(), (Instant::now(), pages));
                    if new && app.search.actions.app.as_deref() == Some(key.as_str()) {
                        app.recents_came(&key);
                    }
                },
            );
        }
        got.map(|(_, pages)| pages).unwrap_or_default()
    }

    /// App `id`'s recents that say `words` (a search in it, "youtube
    /// daft"): those found for them last, while fresh; else one reading off
    /// the loop at a time — the whole history looked through — and
    /// meanwhile, of those read already for it, the ones that say them.
    fn found_recents(&mut self, id: &str, source: &Source, words: &str) -> Vec<web_actions::Recent> {
        let words = web_actions::words_of(words);
        let found = self.search.web.found.get(id).filter(|(at, w, _)| *w == words && at.elapsed() < web_actions::FRESH);
        if let Some((_, _, pages)) = found {
            return pages.clone();
        }
        let asking = format!("{id}\u{1f}found");
        if self.search.web.asking.insert(asking.clone()) {
            let (key, source, wanted) = (id.to_owned(), source.clone(), self.recents_wanted(words.clone()));
            self.desktop_off_loop(
                move || {
                    let reading = read_recents(&source, &wanted);
                    (wanted.words, reading)
                },
                move |app, (words, reading)| {
                    app.search.web.asking.remove(&asking);
                    let pages = app.recents_tidy(reading);
                    info!("recents of {key} that say {words:?}: {}", pages.len());
                    app.search.web.found.insert(key.clone(), (Instant::now(), words, pages));
                    // (A search up: shown — and asked again when the words
                    // went on meanwhile.)
                    if app.search.actions.searching() {
                        app.recents_came(&key);
                    }
                },
            );
        }
        // (Meanwhile: what was read for it already, that says them.)
        let mut seen = std::collections::HashSet::new();
        let had = self.search.web.found.get(id).map(|(_, _, p)| p.as_slice()).unwrap_or_default();
        let got = self.search.web.got.get(id).map(|(_, p)| p.as_slice()).unwrap_or_default();
        had.iter()
            .chain(got)
            .filter(|r| web_actions::says(&words, &r.url, &r.title) && seen.insert(r.url.clone()))
            .cloned()
            .collect()
    }

    /// What a reading found the history has no more, forgotten here too —
    /// the picks and the put away of pages gone; Seam's history cleared
    /// whole, every page's (its pictures went with the reading) —; its
    /// recents.
    fn recents_tidy(&mut self, reading: web_actions::Reading) -> Vec<web_actions::Recent> {
        let whole = self.search.web.forgot.seam_cleared(reading.cleared);
        if whole || !reading.gone.is_empty() {
            info!("recents: {} gone from the history{}", reading.gone.len(), if whole { ", Seam's cleared whole" } else { "" });
            let web = |k: &str| whole && (k.starts_with("https://") || k.starts_with("http://"));
            self.search.picks.forget_where(&reading.gone, web);
            self.search.web.forgot.drop_keys(&reading.gone);
        }
        if whole {
            // (What other apps' readings kept was read before.)
            self.search.web.got.clear();
            self.search.web.found.clear();
        }
        reading.recents
    }

    /// What a reading of recents wants now: the owner's picks, none put
    /// away, these `words` (none: all).
    fn recents_wanted(&self, words: Vec<String>) -> web_actions::Wanted {
        web_actions::Wanted { picks: self.search.picks.snapshot(), forgot: self.search.web.forgot.clone(), words, max: RECENT_MAX }
    }

    /// New recents of app `id` came while its row (or a search in it) is
    /// up: laid out again, the keys where they were on its row.
    fn recents_came(&mut self, id: &str) {
        let (sel, row) = (self.search.selected, self.search.actions.row());
        self.refilter();
        if let Some(sel) = sel.filter(|&s| s < row && self.search.actions.recents_of.as_deref() == Some(id)) {
            self.search.selected = Some(sel);
        }
        self.schedule_frame();
    }

    /// A recent page's cell: its picture once the thumbnailer has it (the
    /// app's own icon meanwhile, and without one), its title as its name.
    fn push_web_recent(&mut self, page: web_actions::Recent, exec: String, (placeholder, layer): (bool, u32)) -> usize {
        let (mut placeholder, mut layer) = (placeholder, layer);
        let id = match &page.picture {
            Some(picture) => {
                let path = picture.to_string_lossy().into_owned();
                if let Some(&(slot, _)) = self.thumb_map.get(&path) {
                    layer = self.thumb_layer_base() + slot as u32;
                    placeholder = false;
                } else if self.thumb_pending.insert(path.clone()) {
                    self.thumbs.request(&path);
                }
                path
            }
            None => format!("web:{}", page.url),
        };
        let cell = AppEntry {
            id,
            name: page.title,
            description: None,
            exec,
            icon: None,
            startup_wm_class: None,
            needs_terminal: false,
            path: None,
        };
        self.push_transient(cell, apps::EntryKind::File, placeholder, layer)
    }

    /// Whether entry `index` is one of the lone app's recents.
    pub(crate) fn lone_recent(&self, index: usize) -> bool {
        self.search.actions.recents.contains(&index)
    }

    /// Open recent `index` in the lone app: a page in a webapp's or a
    /// browser's window, which comes forward; a file as it always opened.
    pub(crate) fn run_recent(&mut self, index: usize) {
        let Some(exec) = self.entries.get(index).map(|e| e.exec.clone()) else {
            return;
        };
        info!("opening a recent of {:?}", self.search.actions.recents_of);
        // A pick of one's own: it comes forward next time (`web_actions::rank`).
        let at = self.search.actions.recents.iter().position(|&r| r == index);
        if let Some(key) = at.and_then(|k| self.search.actions.recent_keys.get(k)).cloned() {
            // (A found file's folder's: opened as a found file is.)
            if self.search.focus_file.is_some() {
                self.file_opened_from_box(&key);
            }
            self.search.picks.increment(&key);
            if let Some(app) = &self.search.actions.recents_of {
                self.search.web.got.remove(app);
                self.search.web.found.remove(app);
            }
        }
        if let Err(e) = launch::launch(&exec, false, &self.config.launch.terminal) {
            error!("recent failed to open: {e:#}");
        }
        let app = self.search.actions.recents_of.clone().and_then(|id| self.entries.iter().position(|e| e.id == id));
        match app {
            Some(app) if self.search.actions.web => self.web_opened(app),
            _ => self.launched(index),
        }
    }

    /// After a page was asked of app `index`'s window: that window comes
    /// forward (Seam loads it there but cannot raise it on Wayland), else
    /// the app starts as any other.
    fn web_opened(&mut self, index: usize) {
        let windows = self.running.get(&index).cloned().unwrap_or_default();
        let shown = windows.iter().find(|a| !self.parked_windows.contains(*a)).cloned();
        let parked = windows.first().filter(|a| self.parked_windows.contains(*a)).cloned();
        if shown.is_none() && parked.is_none() {
            self.launched(index);
            return;
        }
        if let Some(id) = self.entries.get(index).map(|e| e.id.clone()) {
            self.usage.increment(&id);
        }
        if self.interactive {
            self.begin_keyboard_handback(KbSurface::Launcher, shown.clone());
            surface::set_interactive(&self.layer, false);
            self.interactive = false;
        } else if let Some(addr) = &shown {
            hypr::focus_window(addr);
        }
        if let (None, Some(addr)) = (&shown, &parked) {
            self.restore_minimized(addr);
        }
        self.dismiss();
    }

    /// The grid's cells whose names do not fit on one line, by entry: each
    /// measured once a room (`name_fit`), then two lines between words and
    /// one with "…" (`content::NameFit`). Files with a path keep their own
    /// cut (`content::tile_label`); the actions have theirs already.
    pub(crate) fn fitted_names(&mut self, layout: &content::Layout) -> HashMap<usize, content::NameFit> {
        let mut out = HashMap::new();
        // (Bounded: page titles come and go; measured again when wanted.)
        if self.name_fit.values().map(HashMap::len).sum::<usize>() > NAME_FIT_KEPT {
            self.name_fit.clear();
        }
        for s in 0..content::N_SECTIONS {
            let sec = &layout.sections[s];
            let room = sec.viewport.w / sec.cols.max(1) as f32 - 12.0;
            if room <= 0.0 {
                continue;
            }
            let key = room.round() as u32;
            for &e in &self.search.visible[s] {
                let Some(entry) = self.entries.get(e) else {
                    continue;
                };
                let file = self.kinds.get(e) == Some(&apps::EntryKind::File) && entry.description.is_some();
                if file || entry.name.contains('\n') || entry.name.is_empty() {
                    continue;
                }
                if let Some(known) = self.name_fit.get(&key).and_then(|m| m.get(entry.name.as_str())) {
                    if let Some(fit) = known {
                        out.insert(e, fit.clone());
                    }
                    continue;
                }
                let name = entry.name.clone();
                let mut measure = |t: &str| match self.renderer.as_mut() {
                    Some(r) => r.measure_text(t, content::LABEL_FONT_PX, None),
                    None => crate::options::est_text_w(t, content::LABEL_FONT_PX),
                };
                let fit = (measure(&name) > room - crate::desktop::FIT_SLACK).then(|| content::NameFit {
                    one: crate::desktop::fit_label(&name, room, &mut measure),
                    two: by_words(&name, room, &mut measure),
                });
                if let Some(fit) = &fit {
                    out.insert(e, fit.clone());
                }
                self.name_fit.entry(key).or_default().insert(name, fit);
            }
        }
        out
    }

    /// The lone app's display slots (`refilter`, after the search's dense
    /// ones): its row from the first slot, its recents from the second row.
    pub(crate) fn lone_slots(&mut self) {
        let a = &self.search.actions;
        if a.searching() {
            // The search alone in the first row; the apps found from the next.
            let n = self.search.visible[content::SECTION_APPS].len();
            let cols = a.cols.max(1);
            self.apps_slots = (0..n).map(|i| if i == 0 { 0 } else { cols + i - 1 }).collect();
            self.apps_span = self.apps_slots.last().map_or(0, |s| s + 1);
            return;
        }
        if a.app.is_none() {
            return;
        }
        let row = a.row();
        let cols = a.cols.max(row);
        let mut slots: Vec<usize> = (0..row).collect();
        slots.extend((0..a.recents.len()).map(|j| cols + j));
        self.apps_span = slots.last().map_or(0, |s| s + 1);
        self.apps_slots = slots;
    }

    /// What action `n`'s cell says: its name — Uninstall asking, "Again to
    /// uninstall" — on up to two lines (a `\n` between them), broken where
    /// the grid's label has room.
    fn action_label(&mut self, n: usize) -> String {
        let a = &self.search.actions;
        let Some(action) = a.list.get(n) else {
            return String::new();
        };
        let text = if action.does == Does::Uninstall && a.armed.is_some() {
            tr("Click again to uninstall").to_string()
        } else {
            action.name.clone()
        };
        let layout = self.layout_at(self.ui.extent_of(crate::state::Target::Open));
        let sec = &layout.sections[content::SECTION_APPS];
        let spread = if a.searching() { WIDE_LABEL } else { 1.0 };
        let room = sec.viewport.w / sec.cols.max(1) as f32 * spread - 12.0;
        let mut measure = |s: &str| match self.renderer.as_mut() {
            Some(r) => r.measure_text(s, content::LABEL_FONT_PX, None),
            None => crate::options::est_text_w(s, content::LABEL_FONT_PX),
        };
        // A name of two lines already (a search's) keeps them, each fitted.
        let (first, second) = match text.split_once('\n') {
            Some((a, b)) => (crate::desktop::fit_label(a, room, &mut measure), crate::desktop::fit_label(b, room, &mut measure)),
            None => by_words(&text, room, &mut measure),
        };
        if second.is_empty() {
            first
        } else {
            format!("{first}\n{second}")
        }
    }

    /// Write the actions' names into their cells again (the asking came or
    /// went).
    fn relabel_actions(&mut self) {
        for n in 0..self.search.actions.cells.len() {
            let name = self.action_label(n);
            if let Some(entry) = self.search.actions.cells.get(n).and_then(|&i| self.entries.get_mut(i)) {
                entry.name = name;
            }
        }
        self.schedule_frame();
    }

    /// What the frame draws of them: each action cell's entry with its
    /// symbol's texture layer, the cell asking to be sure, and the one whose
    /// name may spread (a search's).
    pub(crate) fn action_draw(&self) -> (Vec<(usize, u32)>, Option<usize>, Option<usize>) {
        let a = &self.search.actions;
        let Some(base) = self.act_symbol_layer else {
            return (Vec::new(), None, None);
        };
        let cells = a.cells.iter().zip(&a.list).map(|(&e, act)| (e, base + act.symbol as u32)).collect();
        let asking = a.uninstall().filter(|_| a.armed.is_some()).and_then(|u| a.cells.get(u).copied());
        let wide = a.cells.first().copied().filter(|_| a.searching());
        (cells, asking, wide)
    }

    /// The dock box's keys, first, while an app is alone: Escape puts an
    /// asking Uninstall back (the next Escape is the box's); ← → walk ITS
    /// row (the app's, or the recents'), never off its ends; ↓ from the
    /// app's row goes to the recent under it, ↑ from the recents back to
    /// the app, ↓ from the recents on to what follows. Returns whether the
    /// key was theirs.
    pub(crate) fn app_actions_key(&mut self, keysym: Keysym) -> bool {
        // QUICK LOOK up from a recent: its keys (Space and Escape put it
        // back, Enter opens the recent), but the arrows, which walk the
        // recents with it following (`box_peek_follow`).
        if self.box_peeking() {
            match keysym {
                Keysym::Return | Keysym::KP_Enter => {
                    self.box_peek_open();
                    return true;
                }
                Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down => {}
                // Delete: the recent shown out of the box.
                Keysym::Delete | Keysym::KP_Delete => {
                    self.box_peek_bin();
                    return true;
                }
                // Ctrl+C: a page's address.
                Keysym::c | Keysym::C if self.modifiers.ctrl => {
                    if let Some(url) = self.peek.up.as_ref().and_then(|u| u.said.as_ref()).map(|s| s.url.clone()) {
                        self.peek_copy_link(&url);
                    }
                    return true;
                }
                _ => return self.peek_key(crate::quicklook::BOX, keysym, None),
            }
        }
        // Ctrl+Delete on a found file (or its row): into the bin — its row's
        // button too, where the row is wide enough to hold it.
        if matches!(keysym, Keysym::Delete | Keysym::KP_Delete) && self.modifiers.ctrl {
            // (Only a file the keys or the pointer CHOSE, or a row's own.)
            let paths = match self.row_paths() {
                Some(p) => p,
                None if self.search.chosen => self.chosen_file().and_then(|e| self.entries.get(e)).map(|e| vec![e.id.clone()]).unwrap_or_default(),
                None => Vec::new(),
            };
            if !paths.is_empty() {
                self.box_bin(&paths);
                return true;
            }
        }
        // Delete on a recent puts it away.
        if matches!(keysym, Keysym::Delete | Keysym::KP_Delete) && self.box_delete() {
            return true;
        }
        // Space on a found FILE the arrows or the pointer chose: it shows big
        // (Quick Look) — on the best match typing landed on, a space. (Not with
        // Ctrl: the deep search picks it.)
        if keysym == Keysym::space && self.search.chosen && !self.modifiers.ctrl {
            if let Some(entry) = self.chosen_file() {
                self.box_peek_file(entry);
                return true;
            }
        }
        let a = &self.search.actions;
        // (A search in an app: its recents under it walk the same way.)
        if a.app.is_none() && a.recents.is_empty() {
            return false;
        }
        if keysym == Keysym::Escape {
            if a.armed.is_some() {
                self.actions_disarm();
                return true;
            }
            // (A found file Shift took to its row: back to the search.)
            if self.search.focus_file.take().is_some() {
                self.refilter();
                self.schedule_frame();
                return true;
            }
            // (An app Shift took to its row: back to what was typed.)
            if let Some((_, _, before)) = self.search.focus.take() {
                self.search.shifted = None;
                self.search.query = before;
                self.search.open = !self.search.query.is_empty();
                self.refilter();
                self.schedule_frame();
                return true;
            }
            return false;
        }
        let (row, recents) = (a.row(), a.recents.len());
        let Some(cur) = self.search.selected.filter(|&c| c < row + recents) else {
            return false;
        };
        let in_row = cur < row;
        // A found file's row: Space on its file or its actions shows the file
        // big (on one of its folder's things, that one — below).
        if in_row && keysym == Keysym::space && self.search.focus_file.is_some() {
            if let Some(&anchor) = self.search.visible[content::SECTION_APPS].get(a.left) {
                self.box_peek_file(anchor);
                return true;
            }
        }
        // On the recent that is selected — the keys' or the pointer's (Max,
        // 2026-10-27: "hover a recent and press Space"): Space shows it big
        // (Quick Look). Typing puts the selection back on the app, so a
        // space typed after letters still searches ("youtube linux").
        if !in_row && keysym == Keysym::space {
            self.box_peek(cur - row);
            return true;
        }
        // Past either end of the recents' line: their next or previous page.
        let (page, pages) = (a.recent_page, a.recent_pages);
        let turn = match keysym {
            Keysym::Right if !in_row && cur + 1 == row + recents && page + 1 < pages => Some((page + 1, true)),
            Keysym::Left if !in_row && cur == row && page > 0 => Some((page - 1, false)),
            _ => None,
        };
        if let Some((to, first)) = turn {
            self.recents_turn(to, Some(first));
            self.box_peek_follow();
            return true;
        }
        let to = match keysym {
            Keysym::Left if in_row => Some(cur.saturating_sub(1)),
            Keysym::Left => Some(cur.saturating_sub(1).max(row)),
            Keysym::Right if in_row => Some((cur + 1).min(row - 1)),
            Keysym::Right => Some((cur + 1).min(row + recents - 1)),
            Keysym::Down if in_row && recents > 0 => Some(row + self.recent_under(cur)),
            Keysym::Down if !in_row && self.flat_len() > row + recents => Some(row + recents),
            Keysym::Down if !in_row => Some(cur),
            Keysym::Up if in_row => Some(cur),
            Keysym::Up => Some(a.left),
            _ => None,
        };
        let Some(to) = to else {
            return false;
        };
        self.search.keyed = true;
        self.search.chosen = true;
        self.search.selected = Some(to);
        self.actions_settle();
        self.box_peek_follow();
        self.schedule_frame();
        true
    }

    /// DELETE on a recent (Max, 2026-10-27): the one under the pointer —
    /// or the one the keys are on, when they moved last — is put away: not
    /// shown again unless it is opened again (`web_actions::Forgot`), and no
    /// longer counted among the owner's picks. Returns whether there was one.
    pub(crate) fn box_delete(&mut self) -> bool {
        let a = &self.search.actions;
        // (A found file's row: its folder's things are not recents to put away.)
        if a.recents.is_empty() || self.ui.target() != crate::state::Target::Open || self.search.focus_file.is_some() {
            return false;
        }
        let s = content::SECTION_APPS;
        let hovered = match self.hover {
            Some(content::Hit::GridCell(hs, i)) if hs == s && !self.search.keyed => self.search.visible[s].get(i).copied(),
            _ => None,
        };
        let selected = self.search.selected.and_then(|f| self.search.visible[s].get(f).copied());
        let Some(k) = hovered.or(selected).and_then(|e| a.recents.iter().position(|&r| r == e)) else {
            return false;
        };
        self.recent_hide(k);
        true
    }

    /// Put away recent `k` (of the line shown): the line closes up, the keys
    /// on the one that took its place.
    fn recent_hide(&mut self, k: usize) {
        let Some(key) = self.search.actions.recent_keys.get(k).cloned() else {
            return;
        };
        info!("recent put away: {key}");
        self.box_peek_close();
        self.search.web.forgot.hide(&key, crate::usage::now_secs());
        self.search.picks.forget(&key);
        let (sel, row, keyed) = (self.search.selected, self.search.actions.row(), self.search.keyed);
        self.refilter();
        let n = self.search.actions.recents.len();
        if keyed && sel.is_some_and(|s| s >= row) {
            self.search.selected = Some(if n > 0 { row + k.min(n - 1) } else { self.lone_anchor().unwrap_or(0) });
        }
        self.schedule_frame();
    }

    /// CLEAR THE BOX'S RECENTS (the Launcher page): everything seen until
    /// now is put away, the owner's picks and the pictures read for them go.
    pub(crate) fn recents_clear(&mut self) {
        self.search.web.forgot.clear(crate::usage::now_secs());
        self.search.web.got.clear();
        self.search.web.found.clear();
        self.search.picks.forget_all();
        std::thread::spawn(web_actions::clear_pictures);
        info!("the box's recents were cleared");
    }

    /// Whether Quick Look is up from one of the box's recents.
    pub(crate) fn box_peeking(&self) -> bool {
        self.peek.up.as_ref().is_some_and(|u| u.win == crate::quicklook::BOX && !u.closing)
    }

    /// SPACE ON THE SELECTED RECENT (Max, 2026-10-27): it shows big — a file as Quick
    /// Look shows any; a page as its picture, said as the page (its address,
    /// Open in its app).
    fn box_peek(&mut self, k: usize) {
        let a = &self.search.actions;
        let (Some(item), Some(&entry)) = (a.recent_items.get(k), a.recents.get(k)) else {
            return;
        };
        let app = a.recents_of.as_deref().and_then(|id| self.entries.iter().find(|e| e.id == id)).map(|e| e.name.clone()).unwrap_or_default();
        let file = !a.web;
        // (A page: its picture as big as it was found; the app's name in the
        // head, the page's words under the picture — `peek_page.rs`.)
        let (path, name, said) = if file {
            (PathBuf::from(&item.url), item.title.clone(), None)
        } else {
            // (Nothing to show it by: Quick Look goes, not left on the one before.)
            let Some(picture) = item.picture.clone() else {
                self.box_peek_close();
                return;
            };
            let own = item.aspect.is_some();
            let big = item.big.as_ref().filter(|_| own).and_then(|(src, body)| web_actions::big_picture(src, *body));
            let at = web_actions::origin(&item.url).map_or_else(|| item.url.clone(), |(_, h)| h.trim_start_matches("www.").to_owned());
            let said = crate::quicklook::Said {
                meta: at,
                open: fill(tr("Open in {app}"), &[("app", &app)]),
                title: item.title.clone(),
                facts: web_actions::seen_line(item, crate::usage::now_secs()),
                url: item.url.clone(),
                picture: own,
            };
            (big.unwrap_or(picture), app.clone(), Some(said))
        };
        let Some(icon) = self.box_cell_rect(entry) else {
            return;
        };
        info!("quick look of a recent: {}", item.url);
        self.search.peeked = Some(item.url.clone());
        let thing = crate::quicklook::Thing { path, name, thumb: None, icon, of: None, said };
        self.peek_show(crate::quicklook::BOX, thing);
    }

    /// Quick Look follows the keys along the recents and the found files;
    /// off them, it goes.
    pub(crate) fn box_peek_follow(&mut self) {
        if !self.box_peeking() {
            return;
        }
        if let Some(entry) = self.chosen_file() {
            self.box_peek_file(entry);
            return;
        }
        let a = &self.search.actions;
        let row = a.row();
        match self.search.selected.filter(|&s| s >= row && s < row + a.recents.len()) {
            Some(s) => self.box_peek(s - row),
            None => self.box_peek_close(),
        }
    }

    /// The found file (the Files section's, or any shelf's of the deep
    /// search) the selection is on.
    pub(crate) fn chosen_file(&self) -> Option<usize> {
        let (s, cell) = self.search.selected.and_then(|f| self.flat_to_pos(f))?;
        let entry = *self.search.visible[s].get(cell)?;
        self.found_file(s, entry).then_some(entry)
    }

    /// Whether cell `entry` of section `s` is a found file — the Files
    /// section's, or any shelf's of the deep search, not a lone app's row.
    pub(crate) fn found_file(&self, s: usize, entry: usize) -> bool {
        let shelf = s == content::SECTION_FILES || (self.search.deep.is_some() && self.search.focus_file.is_none());
        shelf && self.kinds.get(entry) == Some(&apps::EntryKind::File) && self.entries.get(entry).is_some_and(|e| e.id.starts_with('/'))
    }

    /// Ctrl+Enter on a found file (or its row's): shown in Files, selected
    /// there. Whether there was one.
    pub(crate) fn box_show_in_files(&mut self) -> bool {
        let path = match self.row_paths() {
            Some(p) => p.first().cloned(),
            None => self.chosen_file().or_else(|| {
                let (s, cell) = self.search.selected.and_then(|f| self.flat_to_pos(f))?;
                let e = *self.search.visible[s].get(cell)?;
                self.found_file(s, e).then_some(e)
            }).and_then(|e| self.entries.get(e)).map(|e| e.id.clone()),
        };
        let Some(path) = path else {
            return false;
        };
        info!("ctrl+enter: {path} in Files");
        self.search.query.clear();
        self.search.open = false;
        self.search.deep = None;
        self.search.focus_file = None;
        self.refilter();
        self.dismiss();
        self.filer_show_item(Path::new(&path));
        true
    }

    /// QUICK LOOK OF A FOUND FILE (Max, 2026-10-27: "also quick view on
    /// files"): as a file window's — its head, its pencil, Open with its app
    /// (the box opens it: `box_peek_open`).
    fn box_peek_file(&mut self, entry: usize) {
        let Some(e) = self.entries.get(entry) else {
            return;
        };
        let (path, name) = (e.id.clone(), e.name.clone());
        let Some(icon) = self.box_cell_rect(entry) else {
            return;
        };
        info!("quick look of a found file: {path}");
        self.search.peeked = Some(path.clone());
        let thing = crate::quicklook::Thing { path: PathBuf::from(path), name, thumb: None, icon, of: None, said: None };
        self.peek_show(crate::quicklook::BOX, thing);
    }

    /// Quick Look from the box goes (the box went, a recent was put away).
    pub(crate) fn box_peek_close(&mut self) {
        if self.box_peeking() {
            self.peek_close();
        }
    }

    /// The recent Quick Look shows, out of the box's recents (its bin, or
    /// Delete): Quick Look goes, the line closes up.
    pub(crate) fn box_peek_bin(&mut self) {
        if self.search.focus_file.is_some() {
            return;
        }
        let key = self.search.peeked.clone();
        if let Some(k) = key.and_then(|key| self.search.actions.recent_keys.iter().position(|r| *r == key)) {
            self.recent_hide(k);
        }
    }

    /// Open the recent Quick Look shows, as a click on it would.
    pub(crate) fn box_peek_open(&mut self) {
        let key = self.search.peeked.clone();
        self.peek_close();
        let a = &self.search.actions;
        if let Some(&entry) = key.as_ref().and_then(|key| a.recent_keys.iter().position(|k| k == key)).and_then(|k| a.recents.get(k)) {
            self.run_recent(entry);
            return;
        }
        // (A found file: opened as a click on it would.)
        let found = key.and_then(|key| {
            (0..content::N_SECTIONS).find_map(|s| {
                self.search.visible[s].iter().copied().find(|&e| self.found_file(s, e) && self.entries.get(e).is_some_and(|x| x.id == key))
            })
        });
        if let Some(entry) = found {
            self.activate(entry, crate::LaunchFrom::Box);
        }
    }

    /// How far down a point of the dock's surface is on Quick Look's: the
    /// dock's stands on the screen's bottom edge as tall as the screen (under
    /// the bar too), Quick Look's fills what the bar leaves (it begins under
    /// it) — both end at the bottom.
    fn box_to_peek_dy(&self) -> f32 {
        self.desktop_top.size.1 as f32 - self.buffer_size.1 as f32
    }

    /// A pointer event on the dock's surface as a point of Quick Look's.
    pub(crate) fn box_point_on_screen(&self, event: wl_pointer::Event) -> wl_pointer::Event {
        let dy = f64::from(self.box_to_peek_dy());
        match event {
            wl_pointer::Event::Motion { time, surface_x, surface_y } => {
                wl_pointer::Event::Motion { time, surface_x, surface_y: surface_y + dy }
            }
            wl_pointer::Event::Enter { serial, surface, surface_x, surface_y } => {
                wl_pointer::Event::Enter { serial, surface, surface_x, surface_y: surface_y + dy }
            }
            other => other,
        }
    }

    /// Where cell `entry`'s picture stands on Quick Look's surface (a recent
    /// of the Apps section's, a found file of the Files section's — on the
    /// page shown): it grows out of it and goes back into it.
    fn box_cell_rect(&self, entry: usize) -> Option<content::Rect> {
        let (s, cell) = (0..content::N_SECTIONS)
            .find_map(|s| self.search.visible[s].iter().position(|&e| e == entry).map(|c| (s, c)))?;
        let slot = if s == content::SECTION_APPS { *self.apps_slots.get(cell)? } else { cell };
        let layout = self.current_layout();
        let sec = &layout.sections[s];
        let cols = sec.cols.max(1);
        let per_page = cols * sec.rows.max(1);
        let page_start = slot / per_page * per_page;
        let slot = slot % per_page;
        let cw = sec.viewport.w / cols as f32;
        let ch = if sec.vertical { sec.viewport.h / sec.rows.max(1) as f32 } else { cw * content::GRID_CELL_H / content::GRID_CELL_W };
        let (row, col) = (slot / cols, slot % cols);
        let mut y = sec.viewport.y + row as f32 * ch;
        if let Some(part) = layout.apps_part.filter(|p| s == content::SECTION_APPS && row as isize > p.row) {
            y += part.down;
        }
        // (A short last row is centred: asked of its first cell, page and all.)
        let x = sec.viewport.x + sec.row_shift(page_start + row * cols) + col as f32 * cw;
        let side = cw.min(ch) * 0.62;
        let dy = self.box_to_peek_dy();
        Some(content::Rect::new(x + (cw - side) / 2.0, y + dy + (ch * 0.42 - side / 2.0).max(0.0), side, side))
    }

    /// SHIFT ON AN APP (Max, 2026-10-22: "press shift at any time on an
    /// icon in the box to take it to this — more options, recent content"):
    /// Shift TAPPED alone while the box is open takes the app under the
    /// pointer — or the one the keys are on, when they moved last — to ITS
    /// ROW (the lone app's: its actions, its windows', its recents), whatever
    /// was typed, or with nothing typed. Shift again, Escape, or typing go
    /// back; so does the box going away. Only an app of the grid: not a
    /// file, a package, a box, an action or a recent.
    pub(crate) fn box_shift(&mut self) {
        if self.ui.target() != crate::state::Target::Open || self.control_panel || self.fast.open {
            return;
        }
        // (An app's page: Shift again goes back to the results.)
        if self.page_up() {
            self.page_close();
            return;
        }
        // AN APP TO INSTALL under the pointer, or the keys' (`pkg_page.rs`).
        let install = content::SECTION_INSTALL;
        let on_install = match self.hover {
            Some(content::Hit::GridCell(hs, i)) if hs == install && !self.search.keyed => Some(i),
            _ if self.search.keyed => self.search.selected.and_then(|f| self.flat_to_pos(f)).filter(|&(fs, _)| fs == install).map(|(_, i)| i),
            _ => None,
        };
        if let Some(&e) = on_install.and_then(|cell| self.search.visible[install].get(cell)) {
            if self.page_open(e) {
                return;
            }
        }
        if let Some((_, _, before)) = self.search.focus.take() {
            self.search.shifted = None;
            self.search.query = before;
            self.search.open = !self.search.query.is_empty();
            self.refilter();
            self.schedule_frame();
            return;
        }
        if self.search.focus_file.take().is_some() {
            self.refilter();
            self.schedule_frame();
            return;
        }
        // A FOUND FILE (the Files section's) under the pointer, or the keys'
        // when they moved last: to its row (`add_file_row`).
        let on_file = match self.hover {
            Some(content::Hit::GridCell(hs, i)) if !self.search.keyed => {
                self.search.visible[hs].get(i).copied().filter(|&e| self.found_file(hs, e))
            }
            _ if self.search.keyed => self.chosen_file(),
            _ => None,
        };
        // (The deep search's files picked to act on together: their row,
        // the one Shift is on first.)
        let picked = self.deep_picked();
        if let Some(e) = on_file.filter(|&e| self.kinds.get(e) == Some(&apps::EntryKind::File)) {
            let (path, name) = (self.entries[e].id.clone(), self.entries[e].name.clone());
            let is_dir = Path::new(&path).is_dir();
            let more: Vec<String> = if picked.contains(&path) { picked.into_iter().filter(|p| *p != path).collect() } else { Vec::new() };
            info!("shift: {path} to its row (and {} more picked)", more.len());
            self.search.focus_file = Some(FocusFile { path, name, is_dir, typed: self.search.query.clone(), more });
            self.refilter();
            self.schedule_frame();
            return;
        }
        let s = content::SECTION_APPS;
        let hovered = match self.hover {
            Some(content::Hit::GridCell(hs, i)) if hs == s && !self.search.keyed => Some(i),
            _ => None,
        };
        let keyed = self.search.selected.and_then(|f| self.flat_to_pos(f)).filter(|&(fs, _)| fs == s).map(|(_, i)| i);
        let Some(&e) = hovered.or(keyed).and_then(|cell| self.search.visible[s].get(cell)) else {
            return;
        };
        let base = self.base_len.min(self.entries.len());
        if e >= base || self.kinds.get(e) != Some(&apps::EntryKind::App) || self.is_catalog_webapp(e) {
            return;
        }
        let (id, name) = (self.entries[e].id.clone(), self.entries[e].name.clone());
        let special = [apps::CONTROL_PANEL_ID, apps::APPS_GRID_ID, apps::MODULES_ID].contains(&id.as_str());
        let already = self.search.actions.app.as_deref() == Some(id.as_str()) && self.search.query.trim_end() == name;
        if special || already {
            return;
        }
        // Its NAME written in the search (Max, 2026-10-27: "the name written on
        // the search so I can do space and browse — am, Shift on Amazon, space,
        // pixel 8"): a space and words after it search in it (`search_asked`).
        info!("shift: {id} to its row (hovered {hovered:?}, keys on {keyed:?}, keys moved last: {})", self.search.keyed);
        // (With a space after it when it can search: the words come next — Max:
        // "it needs the space, so I can't type after pressing Shift".)
        let can = self.searches_in(e).is_some();
        let written = if can { format!("{name} ") } else { name.clone() };
        let before = std::mem::replace(&mut self.search.query, written.clone());
        self.search.open = true;
        self.search.shifted = can.then(|| (id.clone(), written.clone()));
        self.search.focus = Some((id, written, before));
        self.refilter();
        self.schedule_frame();
    }

    /// Show the recents' page `to`; the keys, when they turned it, land on
    /// its first (`Some(true)`) or last (`Some(false)`) recent.
    fn recents_turn(&mut self, to: usize, keys: Option<bool>) {
        let a = &self.search.actions;
        if to == a.recent_page || to >= a.recent_pages {
            return;
        }
        // THE SLIDE, as the box's pages slide (the same pager): the page that
        // goes is kept as it was and slides out one way, the new one comes in
        // from the other; the way is the one the pages went (round the end:
        // on, as the wheel goes round).
        let (from, n) = (a.recent_page, a.recent_pages);
        let dir: f32 = if to == (from + 1) % n { 1.0 } else { -1.0 };
        let cols = a.cols;
        self.search.actions.leaving = a
            .recents
            .iter()
            .enumerate()
            .filter_map(|(j, &e)| {
                Some(content::Leaving {
                    slot: cols + j,
                    layer: *self.icon_layers.get(e)?,
                    name: self.entries.get(e)?.name.clone(),
                    aspect: a.shapes.iter().find(|(s, _)| *s == e).map(|&(_, x)| x),
                })
            })
            .collect();
        self.search.actions.turn_dir = dir;
        // The new page starts a row away on the side it comes from (where the
        // old one stood, if it was still sliding in).
        let p = &mut self.search.recent_pager;
        let still = p.pos - p.target;
        p.target = to as f32 * RECENT_STRIP;
        p.pos = p.target - dir * RECENT_STRIP + still;
        self.search.actions.recent_page = to;
        let row = self.search.actions.row();
        self.refilter();
        let n = self.search.actions.recents.len();
        if let (Some(first), true) = (keys, n > 0) {
            self.search.selected = Some(if first { row } else { row + n - 1 });
        }
        self.schedule_frame();
    }

    /// The wheel or a sideways scroll over the recents turns their pages
    /// (the grid's pager: a notch nudges, a deliberate scroll turns one).
    /// Returns whether it was theirs.
    pub(crate) fn recents_wheel(&mut self, value: f64) -> bool {
        let a = &self.search.actions;
        if a.recents.is_empty() || a.recent_pages < 2 {
            return false;
        }
        let over = match self.hover {
            Some(content::Hit::GridCell(s, i)) if s == content::SECTION_APPS => {
                self.search.visible[s].get(i).is_some_and(|e| a.recents.contains(e))
            }
            _ => false,
        };
        if !over {
            return false;
        }
        if let Some(dir) = self.search.recent_pager.wheel(value) {
            let (page, pages) = (a.recent_page as i64, a.recent_pages as i64);
            self.recents_turn((page + dir).rem_euclid(pages) as usize, None);
        }
        true
    }

    /// The recents as the frame draws them: the page shown, their pictures'
    /// shapes, the slide between pages.
    pub(crate) fn recents_draw(&self) -> Option<content::RecentsDraw> {
        let a = &self.search.actions;
        if a.recents.is_empty() {
            return None;
        }
        let p = &self.search.recent_pager;
        Some(content::RecentsDraw {
            cells: a.recents.clone(),
            shapes: a.shapes.clone(),
            slide: (p.target - p.pos) / RECENT_STRIP,
            dir: a.turn_dir,
            leaving: a.leaving.clone(),
        })
    }

    /// The recents' slide, a frame on (`dt` seconds): whether it still
    /// moves; once it has stopped, the page that went is let go.
    pub(crate) fn recents_slide(&mut self, dt: f32) -> bool {
        let moving = self.search.recent_pager.ease(dt);
        if !moving && !self.search.actions.leaving.is_empty() {
            self.search.actions.leaving.clear();
        }
        moving
    }

    /// The recents' page shown and how many there are, when more than one.
    pub(crate) fn recent_pages(&self) -> Option<(usize, usize)> {
        let a = &self.search.actions;
        (!a.recents.is_empty() && a.recent_pages > 1).then_some((a.recent_page, a.recent_pages))
    }

    /// The recent nearest under cell `cur` of the app's row (both rows are
    /// centred on their own).
    fn recent_under(&self, cur: usize) -> usize {
        let a = &self.search.actions;
        let layout = self.current_layout();
        let sec = &layout.sections[content::SECTION_APPS];
        let cw = sec.viewport.w / sec.cols.max(1) as f32;
        let x = sec.row_shift(0) + cur as f32 * cw;
        let below = sec.cols.max(a.row());
        let x0 = sec.row_shift(below);
        let j = ((x - x0) / cw).round().max(0.0) as usize;
        j.min(a.recents.len().saturating_sub(1))
    }

    /// Put Uninstall back once neither the keys nor the pointer are on its
    /// cell (every frame of the box).
    pub(crate) fn actions_settle(&mut self) {
        let a = &self.search.actions;
        let Some(u) = a.uninstall().filter(|_| a.armed.is_some()) else {
            return;
        };
        let Some(&entry) = a.cells.get(u) else {
            return;
        };
        let at = self.search.visible[content::SECTION_APPS].iter().position(|&e| e == entry);
        let keys_on = at.is_some() && self.search.selected == at;
        let pointer_on = at.is_some_and(|i| self.hover == Some(content::Hit::GridCell(content::SECTION_APPS, i)));
        if !keys_on && !pointer_on {
            self.actions_disarm();
        }
    }

    /// Uninstall stops asking.
    fn actions_disarm(&mut self) {
        if self.search.actions.armed.take().is_some() {
            self.relabel_actions();
        }
    }

    /// The box goes, the keyboard back to where it was (Show all and Close
    /// all leave no app starting to give it to).
    /// What a file's row acts on, by where the selection is: on the row
    /// (the file, its actions) every file it stands for; on one of its
    /// folder's things under it, that one. `None` with no row up.
    fn row_paths(&self) -> Option<Vec<String>> {
        let f = self.search.focus_file.as_ref()?;
        let a = &self.search.actions;
        let row = a.row();
        match self.search.selected {
            Some(s) if s >= row && s < row + a.recents.len() => {
                let e = a.recents.get(s - row).and_then(|&e| self.entries.get(e))?;
                Some(vec![e.id.clone()]).filter(|_| e.id.starts_with('/'))
            }
            _ => Some(f.paths()),
        }
    }

    /// Files put in the bin from the box (a file's row): gone from what the
    /// box finds at once — a folder with all in it —, the row with them; the
    /// box stays, on the search. What stays (a delicate place: a file window
    /// asks first) keeps its row.
    fn box_bin(&mut self, paths: &[String]) {
        info!("putting {} file(s) in the bin from the box", paths.len());
        for p in paths {
            self.trash_file(p);
        }
        let gone: Vec<&String> = paths.iter().filter(|p| !Path::new(p.as_str()).exists()).collect();
        if gone.is_empty() {
            info!("nothing went to the bin (kept where it is)");
            return;
        }
        self.search.focus_file = None;
        self.file_index.retain(|f| !gone.iter().any(|g| Path::new(&f.path).starts_with(g.as_str())));
        if let Some(d) = self.search.deep.as_mut() {
            d.marked.retain(|p| !gone.contains(&p));
        }
        self.refilter();
        self.schedule_frame();
    }

    fn lone_leave(&mut self) {
        if self.interactive {
            self.begin_keyboard_handback(KbSurface::Launcher, None);
            surface::set_interactive(&self.layer, false);
            self.interactive = false;
        }
        self.dismiss();
    }

    /// Run action `n`: a command starts and the box goes; Show all spreads
    /// the app's windows, Close all closes them; Uninstall asks, and
    /// uninstalls when asked again.
    pub(crate) fn run_app_action(&mut self, n: usize) {
        let Some(action) = self.search.actions.list.get(n).cloned() else {
            return;
        };
        if let Does::Open(exec) = &action.does {
            info!("searching: {}", action.name);
            if let Err(e) = launch::launch(exec, false, &self.config.launch.terminal) {
                error!("search failed to open: {e:#}");
            }
            match self.search.actions.opener {
                Some(webapp) => self.web_opened(webapp),
                None => self.lone_leave(),
            }
            return;
        }
        let Some(app) = self.search.actions.app.clone() else {
            return;
        };
        let Some(index) = self.entries.iter().position(|e| e.id == app) else {
            return;
        };
        let needs_terminal = self.entries[index].needs_terminal;
        let windows = self.running.get(&index).cloned().unwrap_or_default();
        // (A found file's own; the file is the row's own cell, not its copy
        // among the Files section's.)
        let s = content::SECTION_APPS;
        let index = self.search.visible[s].iter().copied().find(|&e| self.entries.get(e).is_some_and(|x| x.id == app)).unwrap_or(index);
        match action.does {
            Does::QuickLook => {
                info!("quick look of {app} from its row");
                self.box_peek_file(index);
                return;
            }
            Does::OpenWith(ref id) => {
                let base = self.base_len.min(self.entries.len());
                let Some(ai) = self.entries[..base].iter().position(|e| e.id == *id) else {
                    return;
                };
                let (name, exec, terminal) = (self.entries[ai].name.clone(), self.entries[ai].exec.clone(), self.entries[ai].needs_terminal);
                info!("opening {app} with {id}");
                let run = self.gpu_exec(id, format!("{exec} {}", launch::shell_quote(&app)));
                if let Err(e) = launch::launch(&run, terminal, &self.config.launch.terminal) {
                    error!("opening {app} with {id} failed: {e:#}");
                }
                self.file_opened_by(&app, Some((name, exec)));
                self.launched(ai);
                return;
            }
            Does::ShowInFiles => {
                info!("showing {app} in Files");
                self.lone_leave();
                self.filer_show_item(Path::new(&app));
                return;
            }
            Does::CopyFile => {
                let all = self.search.focus_file.as_ref().map_or_else(|| vec![app.clone()], FocusFile::paths);
                info!("copying {} file(s), {app} first", all.len());
                self.serve_files(&all, false);
                self.lone_leave();
                return;
            }
            Does::CopyPath => {
                let all = self.search.focus_file.as_ref().map_or_else(|| vec![app.clone()], FocusFile::paths);
                info!("copying the path(s) of {} file(s)", all.len());
                self.copy_text(&all.join("\n"));
                self.lone_leave();
                return;
            }
            Does::OpenAll => {
                let all = self.search.focus_file.as_ref().map_or_else(|| vec![app.clone()], FocusFile::paths);
                info!("opening {} files", all.len());
                for p in &all {
                    if let Err(e) = launch::launch(&format!("xdg-open {}", launch::shell_quote(p)), false, &self.config.launch.terminal) {
                        error!("opening {p} failed: {e:#}");
                    }
                    self.file_opened_from_box(p);
                }
                self.lone_leave();
                return;
            }
            Does::Bin => {
                let all = self.search.focus_file.as_ref().map_or_else(|| vec![app.clone()], FocusFile::paths);
                self.box_bin(&all);
                return;
            }
            _ => {}
        }
        match action.does {
            Does::Run(exec) => {
                info!("app action {:?} of {app}", action.name);
                let exec = self.gpu_exec(&app, exec);
                if let Err(e) = launch::launch(&exec, needs_terminal, &self.config.launch.terminal) {
                    error!("app action failed for {app}: {e:#}");
                }
                if self.search.actions.web {
                    self.web_opened(index);
                } else {
                    self.launched(index);
                }
            }
            Does::ShowAll => {
                let class = hypr::running_windows().into_iter().find(|w| windows.contains(&w.address)).map(|w| w.class);
                self.lone_leave();
                match class {
                    Some(class) => {
                        info!("showing every window of {app} ({class})");
                        let class = class.replace('\\', "\\\\").replace('"', "\\\"");
                        hypr::eval(&format!("hl.plugin.waveview.spread_app(\"{class}\")"));
                    }
                    None => warn!("no window of {app} to show"),
                }
            }
            // (Taken before: it needs no app; a file's own, above.)
            Does::Open(_)
            | Does::QuickLook
            | Does::ShowInFiles
            | Does::CopyFile
            | Does::CopyPath
            | Does::OpenWith(_)
            | Does::Bin
            | Does::OpenAll => {}
            Does::CloseAll => {
                info!("closing every window of {app} ({})", windows.len());
                for addr in &windows {
                    hypr::close_window(addr);
                }
                self.lone_leave();
            }
            Does::Uninstall if self.search.actions.armed.is_none() => {
                self.search.actions.armed = Some(Instant::now());
                self.relabel_actions();
                let timer = Timer::from_duration(ARM_FOR);
                if let Err(e) = self.loop_handle.insert_source(timer, |_, _, app: &mut App| {
                    if app.search.actions.armed.is_some_and(|t| t.elapsed() >= ARM_FOR) {
                        app.actions_disarm();
                    }
                    TimeoutAction::Drop
                }) {
                    warn!("failed to arm the uninstall's wait: {e}");
                }
            }
            Does::Uninstall => {
                self.search.actions.armed = None;
                if self.uninstall_app(&app) {
                    info!("uninstalling {app} from its search");
                }
                self.refilter();
                self.schedule_frame();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paths as text.
    fn named(paths: &[PathBuf]) -> Vec<String> {
        paths.iter().map(|p| p.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn each_action_wears_its_apps_own_symbol_or_one_by_what_it_says() {
        let of = |app: &str, id: &str, name: &str| SYMBOLS[symbol_for(app, id, name)].0;
        assert_eq!(of("google-chrome", "new-private-window", "New Incognito Window"), "incognito");
        assert_eq!(of("google-chrome", "new-window", "New Window"), "window");
        assert_eq!(of("seam", "new-private-window", "New Private Window"), "mask");
        assert_eq!(of("seam", "new-window", "Nueva ventana"), "seam-window");
        assert_eq!(of("code", "new-empty-window", "New Empty Window"), "window");
        assert_eq!(of("thunar", "open-home", "Home"), "home");
        assert_eq!(of("thunar", "open-computer", "Computer"), "computer");
        assert_eq!(of("thunar", "open-trash", "Trash"), "trash");
        assert_eq!(of("Alacritty", "New", "New Terminal"), "terminal");
        assert_eq!(of("org.inkscape.Inkscape", "new-drawing", "New Drawing"), "open");
    }

    #[test]
    fn golem_knows_vlc_mpv_gimp_and_obs() {
        let names = |id: &str| known_for(id).map(|k| k.name).collect::<Vec<_>>();
        assert_eq!(names("vlc"), ["Open disc", "Play copied link", "Play Music"]);
        assert_eq!(names("mpv"), ["Play copied link", "Play Music"]);
        assert_eq!(names("org.gimp.GIMP"), ["Open copied image"]);
        assert_eq!(names("com.obsproject.Studio"), ["Start recording", "Start virtual camera"]);
        assert!(names("google-chrome").is_empty());
        for k in KNOWN {
            assert!(SYMBOLS.iter().any(|(n, _)| *n == k.symbol), "{} has no symbol {}", k.name, k.symbol);
        }
    }

    #[test]
    fn the_apps_own_actions_give_way_before_uninstall() {
        let act = |does: Does| Action { name: String::new(), does, symbol: 0 };
        let mut right = vec![act(Does::Run("a".into())), act(Does::Run("b".into())), act(Does::Uninstall)];
        keep_right(&mut right, 2);
        assert_eq!(right.iter().map(|a| a.does.clone()).collect::<Vec<_>>(), [Does::Run("a".into()), Does::Uninstall]);
        keep_right(&mut right, 1);
        assert_eq!(right[0].does, Does::Uninstall);
        keep_right(&mut right, 0);
        assert!(right.is_empty());
    }

    #[test]
    fn a_browser_searches_the_web_its_own_way() {
        let (exec, _) = browser_search("seam", "pixel 8");
        assert_eq!(exec, "seam --search 'pixel 8'");
        let (exec, url) = browser_search("google-chrome-stable", "pixel 8 & co");
        assert_eq!(url, "https://www.google.com/search?q=pixel+8+%26+co");
        assert_eq!(exec, "google-chrome-stable 'https://www.google.com/search?q=pixel+8+%26+co'");
        assert!(browser_search("brave", "x").1.starts_with("https://search.brave.com/"));
        assert!(browser_search("microsoft-edge-stable", "x").1.starts_with("https://www.bing.com/"));
    }

    #[test]
    fn the_exact_name_stands_alone_and_a_space_shows_the_ones_past_it() {
        let names = ["YouTube", "YouTube Music", "Google", "Google Keep", "Google Docs", "Files", "Standard Files", "Foot"];
        let used = [9, 6, 3, 1, 2, 1, 39, 1];
        let keep = |q: &str| narrow(q, &names, &used).map(|v| v.into_iter().map(|i| names[i]).collect::<Vec<_>>());
        assert_eq!(keep("youtub"), None);
        assert_eq!(keep("youtube"), Some(vec!["YouTube"]));
        assert_eq!(keep("YouTube "), Some(vec!["YouTube Music"]));
        assert_eq!(keep("google"), Some(vec!["Google"]));
        assert_eq!(keep("google "), Some(vec!["Google Keep", "Google Docs"]));
        assert_eq!(keep("files"), Some(vec!["Standard Files"]));
        assert_eq!(keep("foot "), None);
        assert_eq!(keep("googl"), None);
        assert_eq!(keep(""), None);
    }

    #[test]
    fn a_name_breaks_between_words() {
        // Ten pixels a letter, spaces too.
        let mut w = |s: &str| s.chars().count() as f32 * 10.0;
        let room = 140.0 + crate::desktop::FIT_SLACK;
        assert_eq!(by_words("New Window", room, &mut w), ("New Window".into(), String::new()));
        assert_eq!(by_words("New Incognito Window", room, &mut w), ("New Incognito".into(), "Window".into()));
        assert_eq!(by_words("Uninstall Google Chrome", room, &mut w), ("Uninstall".into(), "Google Chrome".into()));
        // One word too long: broken with a hyphen.
        let (first, second) = by_words("Subscriptionsxxxxx", room, &mut w);
        assert!(first.ends_with('-') && w(&first) <= room - crate::desktop::FIT_SLACK, "{first}");
        assert_eq!(format!("{}{second}", first.trim_end_matches('-')), "Subscriptionsxxxxx");
    }

    #[test]
    fn the_record_gives_each_apps_own_files_newest_first() {
        let xbel = r#"<?xml version="1.0"?>
<xbel version="1.0" xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks">
  <bookmark href="file:///home/max/a%20b.png" added="2026-10-01T10:00:00Z" modified="2026-10-01T10:00:00Z" visited="2026-10-01T10:00:00Z">
    <info><metadata owner="http://freedesktop.org"><bookmark:applications>
      <bookmark:application name="GNU Image Manipulation Program" exec="&apos;gimp-3.0 %u&apos;" modified="2026-10-01T10:00:00Z" count="1"/>
    </bookmark:applications></metadata></info>
  </bookmark>
  <bookmark href="file:///home/max/c.png" added="2026-10-03T10:00:00Z" modified="2026-10-03T10:00:00Z" visited="2026-10-03T10:00:00Z">
    <info><metadata owner="http://freedesktop.org"><bookmark:applications>
      <bookmark:application name="Golem Files" exec="&apos;waverunner-ctl files %u&apos;" modified="2026-10-03T10:00:00Z" count="1"/>
      <bookmark:application name="gimp" exec="&apos;/nix/store/x/bin/gimp %u&apos;" modified="2026-10-04T10:00:00Z" count="1"/>
    </bookmark:applications></metadata></info>
  </bookmark>
  <bookmark href="file:///home/max/notes.txt" added="2026-10-05T10:00:00Z" modified="2026-10-05T10:00:00Z" visited="2026-10-05T10:00:00Z">
    <info><metadata owner="http://freedesktop.org"><bookmark:applications>
      <bookmark:application name="Text Editor" exec="&apos;gnome-text-editor %U&apos;" modified="2026-10-05T10:00:00Z" count="1"/>
    </bookmark:applications></metadata></info>
  </bookmark>
</xbel>"#;
        let keys = vec!["gimp".to_owned(), "org.gimp.gimp".to_owned()];
        let found = xbel_by_app(xbel, &keys);
        assert_eq!(named(&found.iter().map(|o| o.path.clone()).collect::<Vec<_>>()), ["/home/max/c.png", "/home/max/a b.png"]);
        assert_eq!(found[1].count, 1);
        assert_eq!(iso_secs("2026-10-01T10:00:00Z"), Some(1_790_848_800.0));
        assert_eq!(iso_secs("1970-01-01T00:00:01.5Z"), Some(1.5));
    }

    #[test]
    fn vlcs_own_list_is_read() {
        let conf = "[General]\nfoo=1\n\n[RecentsMRL]\nlist=file:///home/max/Music/a.mp4, file:///home/max/2026-07-21%2014-40-10.avi, directory:///home/max\ntimes=0, 0, 0\n";
        assert_eq!(named(&vlc_recents(conf)), ["/home/max/Music/a.mp4", "/home/max/2026-07-21 14-40-10.avi", "/home/max"]);
        assert!(vlc_recents("[General]\nlist=file:///x\n").is_empty());
    }

    #[test]
    fn every_symbol_is_drawn() {
        for (name, s) in SYMBOLS {
            let svg = s.svg().unwrap_or_else(|| panic!("{name} has no symbol"));
            assert!(apps::svg_figure(&svg).is_some(), "{name} does not draw");
        }
    }
}

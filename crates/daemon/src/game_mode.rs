//! GAME MODE (the build plan's B2a; Max: Game Mode's interface is STANDARD'S
//! OWN, not Steam's Big Picture, and it lives INSIDE the session, beside the
//! desktop — no logout). This first slice is the library and its screen:
//! read each store, show the covers, start a game and come back.
//!
//! WHERE IT IS: the compositor's special workspace `special:gamemode`
//! ([`WORKSPACE`]), shown over the desktop on the dock's screen, and the
//! library drawn on the DOCK'S OWN SURFACE over all of it (the surface is
//! never shorter than the screen; while Game Mode is up the frame draws the
//! library and nothing of the dock, `content::push_game`). The library holds
//! the keyboard (`sync_surface_state`) and the whole surface takes the
//! pointer (`sync_input_region`); the bar stands aside as for a fullscreen
//! window (`options.rs`).
//!
//! THE LIBRARY: `waverunner_games::scan` (Steam's library folders, Heroic's
//! lists for Epic/GOG/Amazon, the list Lutris printed, the Game-category
//! `.desktop` apps) read off the loop at each opening, the times a game was
//! started from here folded in (`played.json`, [`played_path`]) — Lutris's
//! list asked of Lutris once an opening, after the library is up, and read
//! again when it changed ([`refresh_lutris`]) — and shown
//! as shelves — Continue, All, one a store (`waverunner_games::shelves`).
//! Covers are the stores' own caches through the Files thumbnailer
//! (`App::picture_layer`): NOTHING is downloaded. A game with no picture is
//! its plate with its name.
//!
//! PLAYING: Enter, a click or `game-mode key enter` starts the game the way
//! its store does (`Launch::argv`; Steam with `-silent` so its own window
//! stays away when it was not running), detached like any launch
//! (`launch::launch`). The library says "Starting …" until a window opens ON
//! THE GAME MODE WORKSPACE (new windows open on the shown special
//! workspace); that window is made full screen (a store's own window — a
//! login, an update — is left as it is), the library lets the keyboard go and
//! steps aside. When the workspace has no window left, the library is back
//! with the keyboard — unless the start is still WAITED FOR ([`Waiting`]):
//! only a store's own windows came and went (Steam's "Launching…", which
//! closes seconds before the game opens its own), and the library says
//! "Starting …" again until the game comes (Max, 11-Dec: Counter-Strike 2 from
//! Game Mode showed the desktop, the library came back as if nothing had
//! started, and the game opened on the desktop). A game that never opens a
//! window in [`START_WAIT`] is said, and the library stays.
//!
//! WAYS IN AND OUT: Super+F11 (Golem's `binds/shell.lua` → `waverunner-ctl
//! game-mode toggle`) and Controls → Games → Open Game Mode. Out: Super+F11
//! again, or Escape / Backspace on the library — the special workspace is
//! hidden and the desktop is as it was (a game still running stays on the
//! hidden workspace; Super+F11 shows it again). Something else hiding the
//! workspace ends Game Mode too (`activespecial`). A dock that starts while
//! the workspace is up puts it away when it is empty and adopts it when a
//! game is on it ([`App::game_mode_recover`]). Not this round: the quick menu
//! over a game (B2b), the TV / controller ways in (B2c), a controller at all.
//!
//! Pointer-free: `waverunner-ctl game-mode open|close|toggle|state|key
//! <left|right|up|down|enter|escape|home|end>|play <n>|reload` (`state` — the
//! phase, the shelves, where the keys are, the tiles' rects — goes to the log).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use smithay_client_toolkit::seat::keyboard::Keysym;
use tracing::{info, warn};
use waverunner_games::{Game, Launch, Roots, Shelf, ShelfKind, Store};

use crate::content::{Label, Rect, RectInst};
use crate::i18n::{fill, tr};
use crate::panel::PanelDraw;
use crate::App;

/// The special workspace's name, as the compositor's dispatchers take it
/// and as its events say it.
pub(crate) const SPECIAL: &str = "gamemode";
pub(crate) const WORKSPACE: &str = "special:gamemode";

/// How long a started game has to open a window.
pub(crate) const START_WAIT: Duration = Duration::from_secs(90);
/// How long a note ("… did not open") stays.
const NOTE_FOR: Duration = Duration::from_secs(8);
/// The fade in, per second.
const FADE_RATE: f32 = 7.0;

/// The classes of the stores' own windows: never made full screen.
const STORE_CLASSES: &[&str] = &["steam", "heroic", "lutris", "net.lutris.lutris", "com.heroicgameslauncher.hgl"];

/// Where Game Mode is.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum Phase {
    #[default]
    Off,
    /// The library is on the screen.
    Library,
    /// A game was started; the library waits for its window.
    Starting { key: String, title: String, since: Instant },
    /// A window is on the Game Mode workspace: the library is aside.
    Playing { title: String },
}

/// A start whose game has not opened a window of its own yet. It outlives
/// [`Phase::Starting`]: a store's own window on the workspace sets the phase
/// to Playing (the person may have to answer it), and the start is still
/// waited for when that window goes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Waiting {
    pub key: String,
    pub title: String,
    pub since: Instant,
}

/// Whether the window at `addr` is a game a store started (not the store's
/// own window): its program's ancestors hold a store's (Steam's `reaper`,
/// Heroic, Lutris…). Asked only of a window that opened off the Game Mode
/// workspace while a start is waited for.
fn started_by_a_store(addr: &str, class: &str) -> bool {
    // (No pid for it — an X11 window without _NET_WM_PID, a window not listed
    // yet: the class still judges, `steam_app_…`, an emulator, gamescope.)
    let pid = crate::hypr::window_pids()
        .into_iter()
        .find(|(_, a, _)| a == addr)
        .and_then(|(_, _, p)| u32::try_from(p).ok())
        .unwrap_or(0);
    let ancestors = if pid > 1 { options_engine::ancestors_of(pid) } else { Vec::new() };
    let facts = options_engine::GameFacts { class, pid, fullscreen: true, ancestors: &ancestors, gamemode: &[] };
    options_engine::game_on_screen(&facts).is_some()
}

/// The phase once the Game Mode workspace has no window left: a start still
/// inside its [`START_WAIT`] is waited for again ("Starting …"); otherwise the
/// library.
pub(crate) fn phase_when_empty(waiting: Option<&Waiting>, now: Instant) -> Phase {
    match waiting {
        Some(w) if now.saturating_duration_since(w.since) < START_WAIT => {
            Phase::Starting { key: w.key.clone(), title: w.title.clone(), since: w.since }
        }
        _ => Phase::Library,
    }
}

/// A key of the library's, whatever hand or verb pressed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nav {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
    Back,
}

impl Nav {
    pub(crate) fn of_word(word: &str) -> Option<Self> {
        Some(match word {
            "left" => Nav::Left,
            "right" => Nav::Right,
            "up" => Nav::Up,
            "down" => Nav::Down,
            "home" => Nav::Home,
            "end" => Nav::End,
            "enter" | "return" | "space" => Nav::Enter,
            "escape" | "back" | "backspace" => Nav::Back,
            _ => return None,
        })
    }

    fn of_key(key: Keysym) -> Option<Self> {
        Some(match crate::panel::left_hand(key) {
            Keysym::Left => Nav::Left,
            Keysym::Right => Nav::Right,
            Keysym::Up => Nav::Up,
            Keysym::Down => Nav::Down,
            Keysym::Home => Nav::Home,
            Keysym::End => Nav::End,
            Keysym::Return | Keysym::KP_Enter | Keysym::space => Nav::Enter,
            Keysym::Escape | Keysym::BackSpace => Nav::Back,
            _ => return None,
        })
    }
}

/// What a key asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Nothing,
    Moved,
    /// Start this game (a place in the library's list).
    Play(usize),
    Close,
}

/// Where the keys are on the shelves, and how far each is scrolled — pure,
/// so the walk is tested without a screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Cursor {
    /// The shelf the keys are on.
    pub row: usize,
    /// Each shelf's column (a shelf keeps its own as the keys go up and down).
    pub cols: Vec<usize>,
    /// The first shelf shown, and each shelf's first tile shown.
    pub first_row: usize,
    pub first_cols: Vec<usize>,
}

impl Cursor {
    /// Fit to `shelves` (a new library keeps the place where it can).
    pub(crate) fn fit(&mut self, shelves: &[Shelf]) {
        self.cols.resize(shelves.len(), 0);
        self.first_cols.resize(shelves.len(), 0);
        for (i, shelf) in shelves.iter().enumerate() {
            let last = shelf.games.len().saturating_sub(1);
            self.cols[i] = self.cols[i].min(last);
            self.first_cols[i] = self.first_cols[i].min(last);
        }
        self.row = self.row.min(shelves.len().saturating_sub(1));
        self.first_row = self.first_row.min(self.row);
    }

    /// A key on `shelves`.
    pub(crate) fn nav(&mut self, shelves: &[Shelf], key: Nav) -> Act {
        self.fit(shelves);
        if key == Nav::Back {
            return Act::Close;
        }
        let Some(shelf) = shelves.get(self.row) else {
            return Act::Nothing;
        };
        let col = &mut self.cols[self.row];
        let before = (self.row, *col);
        match key {
            Nav::Left => *col = col.saturating_sub(1),
            Nav::Right => *col = (*col + 1).min(shelf.games.len().saturating_sub(1)),
            Nav::Home => *col = 0,
            Nav::End => *col = shelf.games.len().saturating_sub(1),
            Nav::Up => self.row = self.row.saturating_sub(1),
            Nav::Down => self.row = (self.row + 1).min(shelves.len() - 1),
            Nav::Enter => return shelf.games.get(*col).map_or(Act::Nothing, |&g| Act::Play(g)),
            Nav::Back => return Act::Close,
        }
        if before == (self.row, self.cols[self.row]) {
            Act::Nothing
        } else {
            Act::Moved
        }
    }

    /// The game the keys are on.
    pub(crate) fn game(&self, shelves: &[Shelf]) -> Option<usize> {
        shelves.get(self.row)?.games.get(*self.cols.get(self.row)?).copied()
    }

    /// Scroll so the keys' tile is in sight: `rows` shelves fit down the
    /// screen, `per_row` tiles across.
    pub(crate) fn follow(&mut self, rows: usize, per_row: usize) {
        let rows = rows.max(1);
        let per_row = per_row.max(1);
        if self.row < self.first_row {
            self.first_row = self.row;
        } else if self.row >= self.first_row + rows {
            self.first_row = self.row + 1 - rows;
        }
        if let (Some(&col), Some(first)) = (self.cols.get(self.row), self.first_cols.get_mut(self.row)) {
            if col < *first {
                *first = col;
            } else if col >= *first + per_row {
                *first = col + 1 - per_row;
            }
        }
    }
}

/// The screen's measures, from its rect and the shell's scale: pure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Geo {
    pub screen: Rect,
    pub s: f32,
    pub margin: f32,
    /// The top of the first shelf.
    pub shelves_top: f32,
    pub head_h: f32,
    pub cover_w: f32,
    pub cover_h: f32,
    pub gap: f32,
    /// A whole shelf: its heading, its covers, the name under the one the
    /// keys are on, the air before the next.
    pub shelf_h: f32,
    /// How many shelves fit down the screen, how many covers across.
    pub rows: usize,
    pub per_row: usize,
}

impl Geo {
    pub(crate) fn of(screen: Rect, s: f32) -> Self {
        let margin = (screen.w * 0.05).clamp(28.0 * s, 96.0 * s);
        let shelves_top = screen.y + 112.0 * s;
        let foot = 64.0 * s;
        let head_h = 34.0 * s;
        let name_h = 34.0 * s;
        let air = 18.0 * s;
        // Two shelves and a half in sight on a usual screen; never tiny.
        let room = (screen.y + screen.h - foot - shelves_top).max(1.0);
        let cover_h = ((room / 2.0) - head_h - name_h - air).clamp(150.0 * s, 360.0 * s);
        let cover_w = (cover_h * 2.0 / 3.0).round();
        let gap = 22.0 * s;
        let shelf_h = head_h + cover_h + name_h + air;
        let rows = ((room / shelf_h).floor() as usize).max(1);
        let per_row = (((screen.w - 2.0 * margin + gap) / (cover_w + gap)).floor() as usize).max(1);
        Geo { screen, s, margin, shelves_top, head_h, cover_w, cover_h, gap, shelf_h, rows, per_row }
    }

    /// Shelf `i`'s top with `first` shelves scrolled away.
    pub(crate) fn shelf_y(&self, i: usize, first: usize) -> f32 {
        self.shelves_top + (i as f32 - first as f32) * self.shelf_h
    }

    /// Tile `c` of a shelf at `y`, with `first` tiles scrolled away.
    pub(crate) fn tile(&self, y: f32, c: usize, first: usize) -> Rect {
        let x = self.screen.x + self.margin + (c as f32 - first as f32) * (self.cover_w + self.gap);
        Rect::new(x, y + self.head_h, self.cover_w, self.cover_h)
    }
}

/// The colours, from the palette in use (sRGB fractions, as the dock's
/// renderer takes them).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Paint {
    pub ground: [f32; 4],
    pub plate: [f32; 4],
    pub ink: [f32; 4],
    pub dim: [f32; 4],
    pub accent: [f32; 4],
    pub warn: [f32; 4],
}

impl Paint {
    pub(crate) fn now() -> Self {
        let t = crate::palette::current();
        let c = |x: [u8; 3]| [f32::from(x[0]) / 255.0, f32::from(x[1]) / 255.0, f32::from(x[2]) / 255.0, 1.0];
        let dark = crate::look::dark();
        Paint {
            ground: c(t.bg()),
            plate: c(t.raised()),
            ink: c(t.ink()),
            dim: c(t.quiet()),
            accent: crate::kit::accent_on(dark),
            warn: crate::kit::warn_on(dark),
        }
    }
}

/// Game Mode's state on the loop.
#[derive(Default)]
pub(crate) struct GameMode {
    pub phase: Phase,
    games: Vec<Game>,
    shelves: Vec<Shelf>,
    /// The library was read at least once since the dock started.
    loaded: bool,
    /// A read is on its way.
    loading: bool,
    /// Lutris was asked for its list since this opening ([`refresh_lutris`]).
    lutris_asked: bool,
    cursor: Cursor,
    /// How there it is (0..1), toward 1 while up.
    shown: f32,
    note: Option<(String, Instant)>,
    /// The tiles drawn last: where, shelf, column (the pointer is tested
    /// against them).
    tiles: Vec<(Rect, usize, usize)>,
    /// The keys moved last (the ring shows); the pointer moved last (the
    /// ring follows it as well).
    pointer: Option<(f32, f32)>,
    /// A wheel's travel not yet a whole step.
    wheel: f32,
    /// The start not yet answered by a window of the game's own.
    waiting: Option<Waiting>,
}

impl GameMode {
    /// Up at all (any phase but Off).
    pub(crate) fn on(&self) -> bool {
        self.phase != Phase::Off
    }

    /// The library is on the screen (and holds the keyboard and the pointer).
    pub(crate) fn library_up(&self) -> bool {
        matches!(self.phase, Phase::Library | Phase::Starting { .. })
    }
}

/// Where the times a game was started from Game Mode are kept.
pub(crate) fn played_path() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    state.join("waverunner/game-mode/played.json")
}

fn read_played() -> HashMap<String, u64> {
    std::fs::read_to_string(played_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Note that `key` was started now (whole file written beside, then renamed).
fn write_played(key: &str) {
    let path = played_path();
    let mut played = read_played();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    played.insert(key.to_owned(), now);
    let Ok(text) = serde_json::to_string_pretty(&played) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path)).is_err() {
        let _ = std::fs::remove_file(&tmp);
        warn!("game mode: could not keep when {key} was played ({})", path.display());
    }
}

/// Where the library is read from: the person's home (`GAME_MODE_HOME`
/// stands for it in a rig, under `GOLEM_RIG` only), the application folders
/// of `XDG_DATA_HOME` and `XDG_DATA_DIRS`.
pub(crate) fn roots() -> Roots {
    let rig_home = std::env::var_os("GOLEM_RIG").and(std::env::var_os("GAME_MODE_HOME"));
    let home = rig_home
        .clone()
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    let mut roots = Roots::for_home(&home);
    if rig_home.is_none() {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
        let mut data: Vec<PathBuf> = vec![data_home];
        data.extend(dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
        data.dedup();
        roots.applications = data.iter().map(|d| d.join("applications")).collect();
        roots.icon_data = data;
    }
    roots
}

/// How long Lutris may take to list its games.
const LUTRIS_WAIT: Duration = Duration::from_secs(20);

/// Lutris keeps its games in a database the library does not open: what
/// `lutris --list-games --installed --json` prints is kept at `path` (the
/// library's `Roots::lutris_json`) and read with the rest. Asked here, off
/// the loop, its output into a file (a pipe left unread would stall it),
/// ended after [`LUTRIS_WAIT`]. True when what is kept changed.
fn refresh_lutris(path: &std::path::Path) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let _ = std::fs::create_dir_all(dir);
    let fresh = path.with_extension("new");
    let Ok(out) = std::fs::File::create(&fresh) else {
        return false;
    };
    let argv = waverunner_games::lutris_list_command();
    let child = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        let _ = std::fs::remove_file(&fresh);
        return false;
    };
    let started = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < LUTRIS_WAIT => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                warn!("game mode: Lutris did not list its games within {} s", LUTRIS_WAIT.as_secs());
                break false;
            }
        }
    };
    let text = std::fs::read_to_string(&fresh).unwrap_or_default();
    if !ok || text.trim().is_empty() || std::fs::read_to_string(path).ok().as_deref() == Some(text.as_str()) {
        let _ = std::fs::remove_file(&fresh);
        return false;
    }
    std::fs::rename(&fresh, path).is_ok()
}

/// The library as Game Mode shows it: read, the times of here folded in.
fn read_library() -> (Vec<Game>, Vec<String>) {
    let started = Instant::now();
    let library = waverunner_games::scan(&roots());
    let mut games = library.games;
    waverunner_games::merge_played(&mut games, &read_played());
    info!("game mode: {} games read in {} ms", games.len(), started.elapsed().as_millis());
    (games, library.notes)
}

/// The words of a shelf's heading.
fn shelf_name(kind: ShelfKind) -> &'static str {
    match kind {
        ShelfKind::Continue => tr("Continue"),
        ShelfKind::All => tr("All games"),
        ShelfKind::Store(store) => store_name(store),
    }
}

fn store_name(store: Store) -> &'static str {
    match store {
        Store::Steam => "Steam",
        Store::Epic => "Epic Games",
        Store::Gog => "GOG",
        Store::Amazon => "Amazon Games",
        Store::Lutris => "Lutris",
        Store::Sideload => tr("Added to Heroic"),
        Store::App => tr("Game apps"),
    }
}

/// The program a launch needs on the PATH, and the words that say it is not.
fn needs(launch: &Launch) -> Option<(&'static str, &'static str)> {
    let flatpak = matches!(launch, Launch::Steam { flatpak: true, .. } | Launch::Heroic { flatpak: true, .. });
    if flatpak {
        return Some(("flatpak", "Flatpak"));
    }
    match launch {
        Launch::Steam { .. } => Some(("steam", "Steam")),
        Launch::Heroic { .. } => Some(("heroic", "Heroic")),
        Launch::Lutris { .. } => Some(("lutris", "Lutris")),
        Launch::App { .. } => None,
    }
}

/// The command line that starts `launch`: the store's own (Steam with
/// `-silent`: when it was not running, its window stays away), quoted for
/// the shell that `launch::launch` hands it to.
pub(crate) fn command_line(launch: &Launch) -> String {
    match launch {
        Launch::App { exec, .. } => exec.clone(),
        other => {
            let mut argv = other.argv();
            if matches!(other, Launch::Steam { .. }) {
                if let Some(at) = argv.iter().position(|a| a.starts_with("steam://")) {
                    argv.insert(at, "-silent".to_owned());
                }
            }
            argv.iter().map(|a| crate::launch::shell_quote(a)).collect::<Vec<_>>().join(" ")
        }
    }
}

impl App {
    /// The library is on the screen (it holds the keyboard and the pointer).
    pub(crate) fn game_mode_up(&self) -> bool {
        self.game.library_up()
    }

    /// The screen Game Mode stands on, in the dock surface's coordinates:
    /// its bottom part as tall as the screen.
    fn game_screen(&self) -> Rect {
        let (w, h) = (self.buffer_size.0 as f32, self.buffer_size.1 as f32);
        let sh = self.dock_screen_h().map_or(h, |s| s.min(h));
        Rect::new(0.0, h - sh, w, sh)
    }

    fn game_geo(&self) -> Geo {
        Geo::of(self.game_screen(), self.options_scale())
    }

    /// Super+F11, Controls → Games' button, `game-mode toggle`.
    pub(crate) fn game_mode_toggle(&mut self) {
        if self.game.on() {
            self.game_mode_close();
        } else {
            self.game_mode_open();
        }
    }

    pub(crate) fn game_mode_open(&mut self) {
        if self.game.on() {
            return;
        }
        info!("game mode: open");
        // The dock's own boxes go (the control panel the button was on, the box).
        if self.ui.target() == crate::state::Target::Open {
            self.handle_command(waverunner_proto::Command::Collapse);
        }
        if self.fast.open {
            self.toggle_fast_launch();
        }
        let (shown, windows) = crate::hypr::special_state(WORKSPACE);
        if !shown.is_some_and(|focused| focused) {
            crate::hypr::dispatch(&format!("hl.dsp.workspace.toggle_special(\"{SPECIAL}\")"));
        }
        self.game.phase = if windows.is_empty() {
            Phase::Library
        } else {
            Phase::Playing { title: windows[0].1.clone() }
        };
        self.game.shown = 0.0;
        self.game.note = None;
        // (A start whose store's window is still on the workspace — Game
        // Mode was put away meanwhile — is still waited for.)
        if windows.is_empty() {
            self.game.waiting = None;
        }
        self.game.lutris_asked = false;
        self.game_mode_load();
        self.game_mode_settle();
    }

    pub(crate) fn game_mode_close(&mut self) {
        if !self.game.on() {
            return;
        }
        info!("game mode: close");
        self.game.phase = Phase::Off;
        self.game.note = None;
        self.game.waiting = None;
        let (shown, _) = crate::hypr::special_state(WORKSPACE);
        if shown == Some(true) {
            crate::hypr::dispatch(&format!("hl.dsp.workspace.toggle_special(\"{SPECIAL}\")"));
        } else if shown == Some(false) {
            warn!("game mode: its workspace is up on a screen without the focus; left there");
        }
        self.game_mode_settle();
    }

    /// The keyboard, the pointer and the bar follow the phase.
    fn game_mode_settle(&mut self) {
        self.sync_surface_state();
        // (Off: the next look at the focused window says whether one is full screen.)
        self.set_options_fullscreen(self.game.on());
        self.schedule_frame();
    }

    /// Read the library again (off the loop); the shelves follow when it lands.
    fn game_mode_load(&mut self) {
        if self.game.loading {
            return;
        }
        self.game.loading = true;
        self.desktop_off_loop(read_library, |app: &mut App, (games, notes): (Vec<Game>, Vec<String>)| {
            for note in &notes {
                info!("game mode: {note}");
            }
            app.game.loading = false;
            app.game.loaded = true;
            // The keys stay on the game they were on, wherever it went.
            let was = app.game.cursor.game(&app.game.shelves).and_then(|i| app.game.games.get(i)).map(|g| g.key.clone());
            app.game.shelves = waverunner_games::shelves(&games);
            app.game.games = games;
            app.game.cursor.fit(&app.game.shelves);
            if let Some(key) = was {
                if let Some(at) = app.game.games.iter().position(|g| g.key == key) {
                    let row = app.game.cursor.row;
                    if let Some(col) = app.game.shelves.get(row).and_then(|s| s.games.iter().position(|&g| g == at)) {
                        app.game.cursor.cols[row] = col;
                    }
                }
            }
            if app.game.on() {
                app.schedule_frame();
            }
            // Lutris's list, asked once an opening AFTER the library is up
            // (Lutris takes a second or more to answer): read again if it
            // changed.
            if app.game.on() && !app.game.lutris_asked && crate::launch::on_path("lutris") {
                app.game.lutris_asked = true;
                if let Some(path) = roots().lutris_json {
                    app.desktop_off_loop(move || refresh_lutris(&path), |app: &mut App, changed: bool| {
                        if changed && app.game.on() {
                            app.game_mode_load();
                        }
                    });
                }
            }
        });
    }

    /// A key while the library has the keyboard.
    pub(crate) fn game_key(&mut self, key: Keysym) {
        if let Some(nav) = Nav::of_key(key) {
            self.game_nav(nav);
        }
    }

    /// A key of the library's (a hand, or `game-mode key`).
    pub(crate) fn game_nav(&mut self, nav: Nav) {
        if !self.game.library_up() {
            return;
        }
        // While a game is on its way the way back is the wait's: Escape stops
        // waiting (the game, if it comes, still comes).
        if matches!(self.game.phase, Phase::Starting { .. }) {
            if nav == Nav::Back {
                self.game.phase = Phase::Library;
                self.game.waiting = None;
                self.schedule_frame();
            }
            return;
        }
        let geo = self.game_geo();
        let act = self.game.cursor.nav(&self.game.shelves, nav);
        self.game.cursor.follow(geo.rows, geo.per_row);
        self.game.pointer = None;
        match act {
            Act::Nothing => {}
            Act::Moved => self.schedule_frame(),
            Act::Play(i) => self.game_play(i),
            Act::Close => self.game_mode_close(),
        }
    }

    /// Start game `i` of the library's list.
    pub(crate) fn game_play(&mut self, i: usize) {
        let Some(game) = self.game.games.get(i).cloned() else {
            return;
        };
        if let Some((program, name)) = needs(&game.launch) {
            if !crate::launch::on_path(program) {
                self.game_note(fill(tr("{store} is not on this computer."), &[("store", &name)]));
                return;
            }
        }
        let line = command_line(&game.launch);
        let terminal = matches!(game.launch, Launch::App { terminal: true, .. });
        info!("game mode: starting {} ({})", game.title, game.key);
        if let Err(e) = crate::launch::launch(&line, terminal, &self.config.launch.terminal) {
            warn!("game mode: {} did not start: {e:#}", game.title);
            self.game_note(fill(tr("{game} did not start."), &[("game", &game.title)]));
            return;
        }
        let key = game.key.clone();
        std::thread::spawn(move || write_played(&key));
        let since = Instant::now();
        self.game.phase = Phase::Starting { key: game.key.clone(), title: game.title.clone(), since };
        self.game.waiting = Some(Waiting { key: game.key.clone(), title: game.title.clone(), since });
        self.game.note = None;
        let timer = calloop::timer::Timer::from_duration(START_WAIT);
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if app.game.waiting.as_ref().is_some_and(|w| w.since == since) {
                app.game.waiting = None;
            }
            if let Phase::Starting { since: s, title, .. } = &app.game.phase {
                if *s == since {
                    let said = fill(tr("{game} did not open a window."), &[("game", title)]);
                    app.game.phase = Phase::Library;
                    app.game_note(said);
                }
            }
            calloop::timer::TimeoutAction::Drop
        });
        self.schedule_frame();
    }

    fn game_note(&mut self, words: String) {
        info!("game mode: {words}");
        let at = Instant::now();
        self.game.note = Some((words, at));
        self.schedule_frame();
        let timer = calloop::timer::Timer::from_duration(NOTE_FOR);
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if app.game.note.as_ref().is_some_and(|(_, t)| *t == at) {
                app.game.note = None;
                if app.game.on() {
                    app.schedule_frame();
                }
            }
            calloop::timer::TimeoutAction::Drop
        });
    }

    /// A window mapped (`openwindow`): on the Game Mode workspace while Game
    /// Mode is on, it is the game (or its store asking something).
    pub(crate) fn game_window_opened(&mut self, addr: &str, workspace: &str, class: &str) {
        if !self.game.on() {
            return;
        }
        let ours = workspace == WORKSPACE;
        // A game that opened elsewhere while it was waited for (a rule, a
        // store on another screen, the focus moved while its store's own
        // window was up) is brought here: by its known class, or — a game
        // whose class nobody knows ahead, Counter-Strike 2's `cs2` for
        // Steam's `steam_app_730` — because its program was started by a
        // store and it is not the store's own window (the boost's judgement,
        // `options_engine::game_on_screen`, asked as if it filled the screen).
        let waited = !ours
            && self.game.waiting.as_ref().is_some_and(|w| {
                let known = self
                    .game
                    .games
                    .iter()
                    .find(|g| g.key == w.key)
                    .and_then(|g| g.window_class.as_deref())
                    .is_some_and(|c| c.eq_ignore_ascii_case(class));
                known || started_by_a_store(addr, class)
            });
        if !ours && !waited {
            return;
        }
        if !ours {
            crate::hypr::dispatch(&format!(
                "hl.dsp.window.move({{ workspace = \"{WORKSPACE}\", follow = false, window = \"address:{addr}\" }})"
            ));
        }
        let store = STORE_CLASSES.iter().any(|s| s.eq_ignore_ascii_case(class));
        if !store {
            crate::hypr::fullscreen_on(addr);
            self.game.waiting = None;
        }
        let title = match &self.game.phase {
            Phase::Starting { title, .. } | Phase::Playing { title } => title.clone(),
            _ => class.to_owned(),
        };
        info!("game mode: a window of {class} ({addr}) is on its workspace{}", if store { " (a store's own)" } else { "" });
        if !matches!(self.game.phase, Phase::Playing { .. }) {
            self.game.phase = Phase::Playing { title };
            self.game_mode_settle();
        }
    }

    /// A window went (`closewindow`): the last one of the workspace brings
    /// the library back.
    pub(crate) fn game_window_closed(&mut self, addr: &str) {
        if !matches!(self.game.phase, Phase::Playing { .. }) {
            return;
        }
        let (_, windows) = crate::hypr::special_state(WORKSPACE);
        if windows.iter().any(|(a, _)| a != addr) {
            return;
        }
        self.game_mode_emptied();
        self.game_mode_settle();
    }

    /// The workspace has no window left while a window was on it: a start
    /// still waited for (only a store's own windows came and went) says
    /// "Starting …" again; otherwise the library is back.
    fn game_mode_emptied(&mut self) {
        self.game.phase = phase_when_empty(self.game.waiting.as_ref(), Instant::now());
        if let Phase::Starting { title, .. } = &self.game.phase {
            info!("game mode: its workspace is empty; {title} is still on its way");
        } else {
            info!("game mode: its workspace is empty; the library is back");
            self.game.waiting = None;
            self.game_mode_load();
        }
    }

    /// The compositor showed or hid a special workspace (`activespecial`).
    /// It puts an EMPTIED special workspace away by itself: the game's last
    /// window closed, and Game Mode stays — its workspace shown again, the
    /// library on it. Put away with a game still on it, or another special
    /// workspace shown in its place: Game Mode ends (the game runs on,
    /// hidden; Super+F11 shows it again).
    pub(crate) fn game_special_changed(&mut self, name: &str) {
        if !self.game.on() || name == WORKSPACE {
            return;
        }
        let (shown, windows) = crate::hypr::special_state(WORKSPACE);
        if shown.is_some() {
            return;
        }
        if name.is_empty() && windows.is_empty() {
            info!("game mode: its emptied workspace was put away; shown again with the library");
            crate::hypr::dispatch(&format!("hl.dsp.workspace.toggle_special(\"{SPECIAL}\")"));
            if matches!(self.game.phase, Phase::Playing { .. }) {
                self.game_mode_emptied();
            }
            self.game_mode_settle();
            return;
        }
        info!("game mode: its workspace was put away; off");
        self.game.phase = Phase::Off;
        self.game_mode_settle();
    }

    /// At the dock's start: an EMPTY Game Mode workspace left on the screen
    /// (the dock stopped while it was up) is put away; one with a game on it
    /// is Game Mode playing.
    pub(crate) fn game_mode_recover(&mut self) {
        let (shown, windows) = crate::hypr::special_state(WORKSPACE);
        match (shown, windows.is_empty()) {
            (Some(true), true) => {
                info!("game mode: its workspace was left up, empty; put away");
                crate::hypr::dispatch(&format!("hl.dsp.workspace.toggle_special(\"{SPECIAL}\")"));
            }
            (Some(_), false) => {
                info!("game mode: a game is on its workspace; Game Mode is on");
                self.game.phase = Phase::Playing { title: windows[0].1.clone() };
            }
            _ => {}
        }
    }

    /// A pointer event on the dock surface while the library is up.
    pub(crate) fn game_pointer(&mut self, event: &wayland_client::protocol::wl_pointer::Event) {
        use wayland_client::protocol::wl_pointer::{Axis, ButtonState, Event};
        use wayland_client::WEnum;
        match event {
            Event::Enter { surface_x, surface_y, .. } | Event::Motion { surface_x, surface_y, .. } => {
                let at = (*surface_x as f32, *surface_y as f32);
                self.game.pointer = Some(at);
                if let Some(&(_, r, c)) = self.game.tiles.iter().find(|(t, _, _)| contains(t, at)) {
                    if (self.game.cursor.row, self.game.cursor.cols.get(r).copied()) != (r, Some(c)) {
                        self.game.cursor.row = r;
                        if let Some(col) = self.game.cursor.cols.get_mut(r) {
                            *col = c;
                        }
                        self.schedule_frame();
                    }
                }
            }
            Event::Button { button, state: WEnum::Value(ButtonState::Pressed), .. } => {
                // (Back, the mouse's side button: the way out.)
                if *button == 0x116 {
                    self.game_nav(Nav::Back);
                    return;
                }
                if *button != 0x110 || matches!(self.game.phase, Phase::Starting { .. }) {
                    return;
                }
                let Some(at) = self.game.pointer else {
                    return;
                };
                if let Some(&(_, r, c)) = self.game.tiles.iter().find(|(t, _, _)| contains(t, at)) {
                    if let Some(&g) = self.game.shelves.get(r).and_then(|s| s.games.get(c)) {
                        self.game_play(g);
                    }
                }
            }
            Event::Axis { axis: WEnum::Value(axis), value, .. } => {
                self.game.wheel += *value as f32;
                let step = 30.0;
                while self.game.wheel.abs() >= step {
                    let down = self.game.wheel > 0.0;
                    self.game.wheel -= step.copysign(self.game.wheel);
                    let nav = match (axis, down) {
                        (Axis::HorizontalScroll, true) => Nav::Right,
                        (Axis::HorizontalScroll, false) => Nav::Left,
                        (_, true) => Nav::Down,
                        (_, false) => Nav::Up,
                    };
                    let geo = self.game_geo();
                    let _ = self.game.cursor.nav(&self.game.shelves, nav);
                    self.game.cursor.follow(geo.rows, geo.per_row);
                    self.schedule_frame();
                }
            }
            _ => {}
        }
    }

    /// `waverunner-ctl game-mode …`; what it did, for the log.
    pub(crate) fn game_mode_command(&mut self, words: &str) -> String {
        let mut parts = words.split_whitespace();
        match (parts.next().unwrap_or("toggle"), parts.next()) {
            ("toggle", _) => {
                self.game_mode_toggle();
                format!("game mode: {:?}", self.game.phase)
            }
            ("open", _) => {
                self.game_mode_open();
                format!("game mode: {:?}", self.game.phase)
            }
            ("close", _) => {
                self.game_mode_close();
                "game mode: off".to_owned()
            }
            ("reload", _) => {
                self.game_mode_load();
                "game mode: reading the library".to_owned()
            }
            ("key", Some(word)) => match Nav::of_word(word) {
                Some(nav) => {
                    self.game_nav(nav);
                    self.game_mode_state()
                }
                None => format!("game mode: no key {word:?}"),
            },
            ("play", Some(n)) => match n.parse::<usize>() {
                Ok(i) if i < self.game.games.len() => {
                    self.game_play(i);
                    format!("game mode: {:?}", self.game.phase)
                }
                _ => format!("game mode: no game {n} (there are {})", self.game.games.len()),
            },
            ("state", _) => self.game_mode_state(),
            (other, _) => format!("game mode: no verb {other:?} (open|close|toggle|state|key <k>|play <n>|reload)"),
        }
    }

    fn game_mode_state(&self) -> String {
        let shelves: Vec<String> = self
            .game
            .shelves
            .iter()
            .map(|s| format!("{} ({})", shelf_name(s.kind), s.games.len()))
            .collect();
        let on = self.game.cursor.game(&self.game.shelves).and_then(|i| self.game.games.get(i));
        let tiles: Vec<String> = self
            .game
            .tiles
            .iter()
            .map(|(r, row, col)| format!("{row}.{col}@{:.0},{:.0} {:.0}x{:.0}", r.x, r.y, r.w, r.h))
            .collect();
        format!(
            "game mode: {:?}; {} games{}; shelves [{}]; keys on shelf {} col {:?} = {}; note {:?}; tiles [{}]",
            self.game.phase,
            self.game.games.len(),
            if self.game.loading { " (reading)" } else { "" },
            shelves.join(", "),
            self.game.cursor.row,
            self.game.cursor.cols.get(self.game.cursor.row),
            on.map_or("none".to_owned(), |g| format!("{} [{}] {:?}", g.title, g.key, command_line(&g.launch))),
            self.game.note.as_ref().map(|(w, _)| w.as_str()),
            tiles.join(" "),
        )
    }

    /// This frame's library (`None` while it is not up): what to draw, and
    /// its pictures' files. Eases its fade; keeps the tiles for the pointer.
    pub(crate) fn game_frame(&mut self, dt: f32) -> Option<(PanelDraw, f32)> {
        if !self.game.library_up() {
            self.game.tiles.clear();
            self.game.shown = 0.0;
            return None;
        }
        if self.game.shown < 1.0 {
            let reduce = self.config.accessibility.reduce_motion;
            self.game.shown = if reduce { 1.0 } else { (self.game.shown + dt.clamp(0.0, 0.1) * FADE_RATE).min(1.0) };
            if self.game.shown < 1.0 {
                self.dirty = true;
            }
        }
        let geo = self.game_geo();
        self.game.cursor.fit(&self.game.shelves);
        self.game.cursor.follow(geo.rows, geo.per_row);
        let paint = Paint::now();
        let (draw, tiles) = draw(&self.game, &geo, paint);
        self.game.tiles = tiles;
        Some((draw, self.game.shown))
    }
}

fn contains(r: &Rect, (x, y): (f32, f32)) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

fn label(text: impl Into<String>, pos: (f32, f32), max_w: f32, px: f32, color: [f32; 4], centered: bool) -> Label {
    Label {
        text: text.into(),
        pos,
        max_w,
        font_px: px,
        line_px: px * 1.3,
        centered,
        dim: false,
        cache: true,
        family: crate::options::TEXT_FONT,
        color: Some(color),
        clip: None,
    }
}

/// A plate. (The dock's renderer takes a rect's colour LINEAR, its words'
/// sRGB; `UNLIT`: the dark look's light along a box's top and its shadow
/// toward the bottom are for boxes, not for a cover's plate.)
fn rect(r: Rect, radius: f32, color: [f32; 4]) -> RectInst {
    RectInst { rect: r, radius, color: crate::kit::linear(color), glass: crate::content::UNLIT, border: 0.0 }
}

/// The library drawn: the ground, the title, the shelves, a note, the keys'
/// hint; and the tiles drawn (for the pointer).
fn draw(gm: &GameMode, geo: &Geo, p: Paint) -> (PanelDraw, Vec<(Rect, usize, usize)>) {
    let s = geo.s;
    let sc = geo.screen;
    let mut d = PanelDraw { picture_radius: 10.0 * s, ..PanelDraw::default() };
    let mut tiles = Vec::new();
    d.rects.push(rect(sc, 0.0, p.ground));
    let left = sc.x + geo.margin;
    let wide = sc.w - 2.0 * geo.margin;
    d.labels.push(label(tr("Game Mode"), (left, sc.y + 40.0 * s), wide * 0.5, 30.0 * s, p.ink, false));
    // A game on its way, or a note: in the head's middle.
    let said = match (&gm.phase, &gm.note) {
        (Phase::Starting { title, .. }, _) => Some((fill(tr("Starting {game}…"), &[("game", title)]), p.accent)),
        (_, Some((words, _))) => Some((words.clone(), p.warn)),
        _ => None,
    };
    if let Some((words, colour)) = said {
        let r = Rect::new(sc.x + sc.w / 2.0 - wide * 0.22, sc.y + 38.0 * s, wide * 0.44, 40.0 * s);
        d.rects.push(rect(r, r.h / 2.0, p.plate));
        d.labels.push(label(words, (r.x + r.w / 2.0, r.y + 10.0 * s), r.w - 24.0 * s, 16.0 * s, colour, true));
    }
    // The keys, at the foot (with no game there is nothing to play or choose).
    let hint = if gm.shelves.is_empty() { tr("Esc to leave") } else { tr("Enter to play · arrows to choose · Esc to leave") };
    d.labels.push(label(hint, (left, sc.y + sc.h - 46.0 * s), wide, 14.0 * s, p.dim, false));
    if gm.shelves.is_empty() {
        let (first, second) = if !gm.loaded {
            (tr("Reading your games…"), "")
        } else {
            (tr("No games on this computer yet."), tr("Games installed with Steam, Heroic or Lutris show here, and game apps too."))
        };
        let cy = sc.y + sc.h / 2.0 - 30.0 * s;
        d.labels.push(label(first, (sc.x + sc.w / 2.0, cy), wide, 22.0 * s, p.ink, true));
        if !second.is_empty() {
            d.labels.push(label(second, (sc.x + sc.w / 2.0, cy + 40.0 * s), wide, 15.0 * s, p.dim, true));
        }
        return (d, tiles);
    }
    let c = &gm.cursor;
    let bottom = sc.y + sc.h - 60.0 * s;
    for (r, shelf) in gm.shelves.iter().enumerate().skip(c.first_row) {
        let y = geo.shelf_y(r, c.first_row);
        if y + geo.head_h + geo.cover_h * 0.5 > bottom {
            break;
        }
        let keys_row = r == c.row;
        let heading = fill(tr("{shelf} · {n}"), &[("shelf", &shelf_name(shelf.kind)), ("n", &shelf.games.len())]);
        d.labels.push(label(heading, (left, y + 4.0 * s), wide, 17.0 * s, if keys_row { p.ink } else { p.dim }, false));
        let first = c.first_cols.get(r).copied().unwrap_or(0);
        for (col, &g) in shelf.games.iter().enumerate().skip(first) {
            let t = geo.tile(y, col, first);
            if t.x + t.w > sc.x + sc.w - geo.margin + 1.0 {
                // (A last one cut at the edge says there is more.)
                if t.x < sc.x + sc.w {
                    let w = t.w.min(sc.x + sc.w - t.x).max(0.0);
                    d.rects.push(rect(Rect::new(t.x, t.y, w, t.h), 10.0 * s, with_alpha(p.plate, 0.35)));
                }
                break;
            }
            let Some(game) = gm.games.get(g) else {
                continue;
            };
            tiles.push((t, r, col));
            let here = keys_row && c.cols.get(r) == Some(&col);
            if here {
                let ring = Rect::new(t.x - 6.0 * s, t.y - 6.0 * s, t.w + 12.0 * s, t.h + 12.0 * s);
                d.rects.push(RectInst { rect: ring, radius: 15.0 * s, color: crate::kit::linear(p.accent), glass: 0.0, border: crate::tokens::STROKE_FOCUS * s });
            }
            d.rects.push(rect(t, 10.0 * s, p.plate));
            let picture = game.art.cover.as_ref().or(game.art.hero.as_ref());
            match (picture, game.art.icon.as_ref().or(game.art.logo.as_ref())) {
                (Some(file), _) => d.images.push((t, file.to_string_lossy().into_owned())),
                (None, Some(icon)) => {
                    let side = t.w * 0.46;
                    let r = Rect::new(t.x + (t.w - side) / 2.0, t.y + t.h * 0.22, side, side);
                    d.images.push((r, icon.to_string_lossy().into_owned()));
                    let ty = t.y + t.h * 0.22 + side + 14.0 * s;
                    d.labels.push(label(game.title.clone(), (t.x + t.w / 2.0, ty), t.w - 20.0 * s, 15.0 * s, p.ink, true));
                }
                (None, None) => {
                    d.labels.push(label(game.title.clone(), (t.x + t.w / 2.0, t.y + t.h * 0.42), t.w - 20.0 * s, 16.0 * s, p.ink, true));
                    d.labels.push(label(store_name(game.store), (t.x + t.w / 2.0, t.y + t.h * 0.42 + 26.0 * s), t.w - 20.0 * s, 12.5 * s, p.dim, true));
                }
            }
            // (Under the keys' cover its name; a plate with no picture says it already.)
            if here && picture.is_some() {
                let name_y = t.y + t.h + 10.0 * s;
                d.labels.push(label(game.title.clone(), (t.x + t.w / 2.0, name_y), (geo.cover_w + geo.gap) * 1.6, 15.0 * s, p.ink, true));
            }
        }
    }
    (d, tiles)
}

fn with_alpha(c: [f32; 4], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], c[3] * a]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shelf(n: usize, from: usize) -> Shelf {
        Shelf { kind: ShelfKind::All, games: (from..from + n).collect() }
    }

    #[test]
    fn the_keys_walk_the_shelves_and_each_shelf_keeps_its_column() {
        let shelves = vec![shelf(3, 0), shelf(5, 3)];
        let mut c = Cursor::default();
        assert_eq!(c.nav(&shelves, Nav::Right), Act::Moved);
        assert_eq!(c.nav(&shelves, Nav::Right), Act::Moved);
        assert_eq!(c.nav(&shelves, Nav::Right), Act::Nothing, "no further than the last");
        assert_eq!(c.nav(&shelves, Nav::Down), Act::Moved);
        assert_eq!(c.game(&shelves), Some(3), "the second shelf from its own first");
        assert_eq!(c.nav(&shelves, Nav::End), Act::Moved);
        assert_eq!(c.nav(&shelves, Nav::Enter), Act::Play(7));
        assert_eq!(c.nav(&shelves, Nav::Up), Act::Moved);
        assert_eq!(c.game(&shelves), Some(2), "the first shelf where it was left");
        assert_eq!(c.nav(&shelves, Nav::Up), Act::Nothing);
        assert_eq!(c.nav(&shelves, Nav::Home), Act::Moved);
        assert_eq!(c.nav(&shelves, Nav::Back), Act::Close);
        assert_eq!(Cursor::default().nav(&[], Nav::Enter), Act::Nothing);
        assert_eq!(Cursor::default().nav(&[], Nav::Back), Act::Close);
    }

    #[test]
    fn a_smaller_library_keeps_the_keys_inside_it() {
        let mut c = Cursor { row: 2, cols: vec![4, 9, 1], first_row: 2, first_cols: vec![0, 7, 0] };
        c.fit(&[shelf(2, 0), shelf(3, 2)]);
        assert_eq!((c.row, c.cols.clone(), c.first_row, c.first_cols.clone()), (1, vec![1, 2], 1, vec![0, 2]));
    }

    #[test]
    fn the_view_follows_the_keys() {
        let mut c = Cursor { row: 0, cols: vec![0; 6], first_row: 0, first_cols: vec![0; 6] };
        c.row = 4;
        c.cols[4] = 9;
        c.follow(2, 4);
        assert_eq!((c.first_row, c.first_cols[4]), (3, 6));
        c.row = 1;
        c.cols[1] = 0;
        c.follow(2, 4);
        assert_eq!(c.first_row, 1);
    }

    #[test]
    fn the_screen_holds_two_shelves_and_a_row_of_covers() {
        let g = Geo::of(Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        assert!(g.rows >= 2, "{g:?}");
        assert!(g.per_row >= 6, "{g:?}");
        assert!((g.cover_w / g.cover_h - 2.0 / 3.0).abs() < 0.01);
        let t = g.tile(g.shelf_y(1, 0), 2, 0);
        assert!(t.y > g.shelves_top + g.shelf_h && t.x > g.margin);
        // A small screen at a big scale: still one of each, never nothing.
        let g = Geo::of(Rect::new(0.0, 0.0, 800.0, 500.0), 2.0);
        assert!(g.rows >= 1 && g.per_row >= 1);
    }

    #[test]
    fn a_start_still_waited_for_says_starting_again_when_the_store_s_window_goes() {
        let since = Instant::now();
        let w = Waiting { key: "steam:730".into(), title: "Counter-Strike 2".into(), since };
        // Steam's "Launching…" closed 27 s in, the game not there yet.
        assert_eq!(
            phase_when_empty(Some(&w), since + Duration::from_secs(27)),
            Phase::Starting { key: "steam:730".into(), title: "Counter-Strike 2".into(), since }
        );
        // Past the wait (a long update): the library, as before.
        assert_eq!(phase_when_empty(Some(&w), since + START_WAIT), Phase::Library);
        // Nothing waited for (the game's own window closed): the library.
        assert_eq!(phase_when_empty(None, since), Phase::Library);
    }

    #[test]
    fn steam_starts_silent_and_every_word_is_quoted() {
        assert_eq!(command_line(&Launch::Steam { appid: 620, flatpak: false }), "'steam' '-silent' 'steam://rungameid/620'");
        let heroic = Launch::Heroic { runner: waverunner_games::HeroicRunner::Gog, app_name: "12".into(), flatpak: false };
        assert_eq!(command_line(&heroic), "'heroic' '--no-gui' 'heroic://launch?appName=12&runner=gog'");
        assert_eq!(command_line(&Launch::Lutris { id: 4, slug: "x".into() }), "'lutris' 'lutris:rungameid/4'");
        assert_eq!(command_line(&Launch::App { exec: "supertux2 --fullscreen".into(), terminal: false }), "supertux2 --fullscreen");
        assert_eq!(needs(&Launch::Steam { appid: 1, flatpak: true }).map(|n| n.0), Some("flatpak"));
        assert_eq!(needs(&Launch::App { exec: "x".into(), terminal: false }), None);
    }

    fn fake(key: &str, title: &str, store: Store, cover: Option<&str>) -> Game {
        Game {
            key: key.to_owned(),
            title: title.to_owned(),
            store,
            installed: true,
            last_played: None,
            playtime_minutes: None,
            art: waverunner_games::Art { cover: cover.map(PathBuf::from), ..Default::default() },
            launch: Launch::App { exec: "x".into(), terminal: false },
            window_class: None,
        }
    }

    #[test]
    fn the_library_is_drawn_whole_with_a_ring_where_the_keys_are() {
        let paint = Paint { ground: [0.1; 4], plate: [0.2; 4], ink: [0.9; 4], dim: [0.6; 4], accent: [1.0, 0.7, 0.5, 1.0], warn: [1.0, 0.8, 0.0, 1.0] };
        let geo = Geo::of(Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let mut gm = GameMode { loaded: true, ..GameMode::default() };
        gm.games = (0..12).map(|i| fake(&format!("app:{i}"), &format!("Game {i:02}"), Store::App, (i % 2 == 0).then_some("/c.png"))).collect();
        gm.shelves = waverunner_games::shelves(&gm.games);
        gm.cursor.fit(&gm.shelves);
        gm.cursor.cols[0] = 8;
        gm.cursor.follow(geo.rows, geo.per_row);
        let (d, tiles) = draw(&gm, &geo, paint);
        let ground = d.rects[0].rect;
        assert_eq!((ground.x, ground.y, ground.w, ground.h), (0.0, 0.0, 1920.0, 1080.0), "the ground covers the screen");
        assert_eq!(tiles.len(), geo.per_row, "one shelf (one store), as many as fit across");
        assert!(tiles.iter().any(|&(_, r, c)| (r, c) == (0, 8)), "the keys' game is in sight: {tiles:?}");
        assert!(tiles.iter().all(|(t, _, _)| t.x >= geo.margin - 0.5 && t.x + t.w <= 1920.0 - geo.margin + 0.5));
        assert_eq!(d.rects.iter().filter(|r| r.border > 0.0).count(), 1, "one ring");
        let pictures = tiles.iter().filter(|&&(_, _, c)| gm.games[gm.shelves[0].games[c]].art.cover.is_some()).count();
        assert_eq!(d.images.len(), pictures, "a cover where there is one");
        // A plate with no picture says the game's name on it.
        let bare = tiles.iter().find(|&&(_, _, c)| gm.games[gm.shelves[0].games[c]].art.cover.is_none()).expect("one without");
        let name = &gm.games[gm.shelves[0].games[bare.2]].title;
        assert!(d.labels.iter().any(|l| &l.text == name));
        // Nothing yet: the screen says so instead.
        let empty = GameMode { loaded: true, ..GameMode::default() };
        let (d, tiles) = draw(&empty, &geo, paint);
        assert!(tiles.is_empty() && d.labels.iter().any(|l| l.text == "No games on this computer yet."));
    }

    #[test]
    fn the_keys_and_the_words_say_the_same() {
        assert_eq!(Nav::of_key(Keysym::Return), Some(Nav::Enter));
        assert_eq!(Nav::of_key(Keysym::BackSpace), Some(Nav::Back));
        assert_eq!(Nav::of_key(Keysym::d), Some(Nav::Right), "the left hand's keys too");
        assert_eq!(Nav::of_word("escape"), Some(Nav::Back));
        assert_eq!(Nav::of_word("sideways"), None);
    }
}

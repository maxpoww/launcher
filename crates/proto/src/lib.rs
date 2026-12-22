//! Wire types shared by the waverunner daemon and the `waverunner-ctl`
//! control client.
//!
//! The IPC protocol is deliberately trivial: a line-oriented plain-text
//! protocol over a Unix domain socket. The client connects, writes exactly
//! one command line, the daemon answers with exactly one response line and
//! closes the connection. No framing, no async, no serialization crate.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

/// Errors produced when parsing protocol messages received over the socket.
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    /// The input line did not match any known command.
    #[error("unknown command: {0:?}")]
    UnknownCommand(String),
    /// The input line did not match any known response.
    #[error("unknown response: {0:?}")]
    UnknownResponse(String),
}

/// A command sent from the client to the daemon.
///
/// The launcher has three rest states: hidden, dock (a slim bar at the
/// bottom edge), and open (the full popup). `toggle`/`show`/`hide` move
/// between hidden and dock; `expand`/`collapse` move between dock and
/// open (normally driven by scrolling on the dock, exposed here for
/// scripting and testing).
/// Note: not `Copy` — the overview verbs carry a payload (a window title,
/// a size); clone at the few call sites that need the value twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Show the dock if hidden, hide the launcher entirely otherwise.
    Toggle,
    /// Show the dock (no-op unless hidden).
    Show,
    /// Hide the launcher entirely (no-op if already hidden).
    Hide,
    /// Slide from dock to the fully open popup (no-op unless docked).
    Expand,
    /// Slide from the open popup back down to the dock (no-op unless open).
    Collapse,
    /// Debug/verification: force-open the clipboard history box, so the OPTIONS
    /// surfaces (normally pointer-only) can be screenshotted deterministically.
    DebugClip,
    /// Debug/verification: force-open the clipboard box on the newest row's
    /// metadata detail view.
    DebugClipDetail,
    /// Debug/verification: force-open the clipboard box with the type-to-search
    /// field out and this query typed into it (empty = the bare field), so the
    /// filtered list can be screenshotted without a keyboard.
    DebugClipSearch(String),
    /// Debug/verification: set the app grid's search to the query (empty
    /// clears it) as if typed, so the card's search motion can be measured
    /// without a keyboard.
    DebugQuery(String),
    /// Debug/verification: force-open the clipboard box on the emoji picker,
    /// optionally with this search query typed into the box's field.
    DebugEmoji(String),
    /// Debug/verification: force-open the notification history box.
    DebugNotif,
    /// Debug/verification: stand a sticky OPTION on a concealed bar (the
    /// fullscreen control plus its doorway) so §4 can be screenshotted without
    /// a pointer and a real fullscreen window.
    DebugSticky,
    /// Debug/verification: log the hot-path counters since the last call
    /// (frames per surface, render time, compositor requests) and reset them.
    DebugPerf,
    /// Debug/verification: force-open the clipboard box on the dictionary
    /// "define a word" panel, pre-filled with a sample query.
    DebugDict,
    /// Debug/verification: log the Mind's current OptionSet (activity + the
    /// ranked offers with their ids/actions) to the journal, so the OPTIONS
    /// engine's live decisions can be inspected without a GUI click.
    DebugOptions,
    /// Debug/verification: force the hover state onto the first dynamic OPTION
    /// pill and redraw, so its discoverability tooltip can be screenshotted
    /// without a pointer (there's no headless cursor warp on this compositor).
    DebugHoverOption,
    /// Debug/verification: toggle the sunset eye-protection prompt (the
    /// current-task pill's expansion into "the sun is set…" + [turn on]) as if
    /// the Mind had offered it, so the UX can be demoed before real sunset.
    DebugSunset,
    /// Debug/verification: toggle the settings BOX of whichever module is on the
    /// current-task pill (the gear's own act). The topbar is pointer-only on this
    /// compositor, so this is how an open panel gets screenshotted at all.
    DebugModuleBox,
    /// Debug/verification: raise the gear's readout, then its panel, then put both away — or, with
    /// a page number, press that button directly (1 = the gear, 2.. = each
    /// reading in the order they are drawn). The pointer-free way to exercise
    /// the pages.
    DebugStats(Option<usize>),
    /// Drive the gear box's Wi-Fi / Bluetooth page without a pointer:
    /// `open <net|bt>` (and hold it open), `close`, `state`, `detail [name]`,
    /// `share`, `hotspot`, `files`, `back`, `password <network>`,
    /// `type <text>`, `scroll <n>`, and two pictures that change nothing:
    /// `pair` (the pairing view) and `fake-off` (the radios-off page).
    /// The machine pages: `open <gear|disk|cpu|ram|gpu|bat>`,
    /// `page <about|health|clean|drive|ext|format|folder|card|video|app|system>`,
    /// `do <control> [value]` to press one, then `confirm` / `enter`.
    DebugGear(String),
    /// Drive the desktop (the icons behind the windows) without a pointer:
    /// alone, log every item and its cell; `reload` re-reads the folder;
    /// `open <n>` opens item n; `move <n> <col> <row>` puts it in that cell
    /// (or the free one nearest); `import <col> <row> <uri…>` brings those
    /// files in as a drop on that cell; `forget` drops every remembered
    /// position.
    DebugDesktop(String),
    /// FILES, Golem's file manager: alone or with a folder, open a window
    /// on Home or on it; else drive the newest window without a pointer:
    /// `go <folder>`, `back`, `forward`, `up`, `select <n>`, `activate <n>`,
    /// `key <left|right|up|down|enter|back|escape|home|end>`, `type
    /// <letters>`, `scroll <px>`, `hidden`, `close`, `state`.
    Files(String),
    /// The CARD (the shelf that rides the windows), without a pointer:
    /// `toggle [addr]` (empty = toggle) turns it on or off for the focused
    /// window (or the one at `addr` — what the button on a title bar sends); `all` is the master switch; `add
    /// text <…>` / `add file <path>` put an item on it; `remove <n>`,
    /// `clear`; `state` logs what it holds and where it is.
    Card(String),
    /// Golem as a floating window manager instead of a tiling one: `on`, `off`
    /// or `toggle` (empty = toggle). The gear's page-1 switch sends the same
    /// thing; a verb so it can be bound to a key and driven without a pointer.
    FloatMode(String),
    /// The gear's AIRPLANE MODE switch without a pointer (Golem binds the
    /// airplane key to it, `airplane-key`): `toggle` (alone: the same) is a
    /// click on the switch; `on` / `off` make it so as a click would, and
    /// when it already is, put the radios that way again; `mark on|off`
    /// only moves the switch, for radios another hand already switched (the
    /// kernel's or the firmware's own handling of the key); `state` changes
    /// nothing. Each answers where the switch stands (`{"airplane":true}`).
    Airplane(String),
    /// Open (or close) Golem's control panel, as a click on the dock's gear
    /// does: a key binding's way in (Super+Ctrl), and the pointer-free way
    /// to look at it. `settings` is accepted as its old name.
    ControlPanel,
    /// Open (or close) the card as the MODULES field, as a click on the
    /// Modules tile does; `modules <name>` opens that module.
    Modules(String),
    /// The screen's live settings without the panel: `display scale 1.25`,
    /// `display mode 1920x1080@60` (tried: goes back unless `display keep`),
    /// `display back`, `display reset` (Golem's defaults again), `display
    /// show scale|resolution` (open the panel on that setting); alone, log
    /// what is on the screen.
    Display(String),
    /// A moving wallpaper holds still, or goes on, for a reason the dock
    /// cannot see by itself: `wallpaper hold screen` when the screen is
    /// turned off, `wallpaper go screen` when it is back on (Golem's
    /// `golem-dpms` says both).
    Wallpaper(String),
    /// Trigger the dynamic OPTION offer with this affordance id (e.g.
    /// `media.playpause`, `git.commit`) — the same action a click on its pill
    /// runs. Exposed for scripting and for verifying the action end to end.
    OptionsTrigger(String),
    /// The compositor overview opened: conceal every waverunner surface
    /// (topbar + dock) and ignore reveals until `OverviewOff`.
    OverviewOn,
    /// The compositor overview closed: surfaces may return.
    OverviewOff,
    /// A window resize drag began (waveview watches the compositor's drag
    /// state): the topbar shows the live size readout until the drop.
    ResizeDragOn,
    /// The resize drag ended.
    ResizeDragOff,
    /// The user interacted with the focused window — a key, click, or
    /// scroll aimed at it (waveview watches compositor input and sends one
    /// per window visit). Commits an in-flight focus walk and earns the
    /// window its usage point: only windows actually worked in rank.
    Interacted,
    /// Cycle focus through the current workspace's windows, most-used
    /// first (the current-task pill's left click; bindable as Super+Tab).
    FocusNext,
    /// Cycle focus into the other workspaces' windows, most-used first
    /// (the pill's right click).
    FocusOther,
    /// Focus the next screen: the one last worked on first, then round the
    /// others while nothing is touched (bindable as Super+`).
    FocusScreen,
    /// Toggle Golem pseudo (tag + proportional size + framed) on the
    /// focused window — the topbar's square pill, bindable as Super+P.
    PseudoToggle,
    /// Overview: the window under the pointer changed — the topbar's
    /// current-task pill shows this title while the overview owns the
    /// screen. Empty payload = nothing hovered (back to the focused
    /// window's title).
    OverviewHover(String),
    /// Overview: a thumbnail is being resized at this size (`"1240x1000"`),
    /// shown as the pill's live readout. Empty payload = resize ended.
    OverviewResize(String),
    /// STAGE mode on/off (bindable as Super+Enter): one task alone on screen at
    /// the stage rect, the deck of every other task below it. Toggling off puts
    /// the desktop back exactly as it was, focus included.
    StageToggle,
    /// The overview has STARTED closing and the stage is up: rebuild the stage
    /// shape now, behind the map, so the close lands on the stage instead of on
    /// the bare desktop (Max, 2026-09-17). Sent by the waveview plugin from its
    /// close paths, once the pick's focus is in place.
    ///
    /// Deliberately its own word rather than an earlier `overview-off`: that one
    /// waits for touchdown on purpose, because the dock popping back
    /// mid-animation reads as aggressive. This says only "the stage may come
    /// back", and is a no-op unless the map actually suspended it.
    StageResume,
    /// The map is on its LAST frames (still covering the screen) and the stage may
    /// have its dim back. Sent by the plugin from the close's linger, so the
    /// change happens under the overlay instead of two or three frames after it,
    /// which is Max seeing "the brighter bg settle on the stage" (2026-09-17).
    StageDim,
    /// While staged: put this window on the stage, by address (`0x…`). Empty
    /// payload is a no-op. The deck's click will call this; it is a verb so the
    /// mode can be driven and verified before the deck exists.
    StageShow(String),
    /// Switch the stage between showing one task and showing one whole desk
    /// (per-window / per-workspace). The bar's stage-mode pill does the same;
    /// this is the way to drive it without a pointer, and it works off the stage
    /// too, where it chooses the mode the stage will next open in.
    StageMode,
    /// While staged: a 3/4-finger swipe is walking the deck's border. The
    /// payload is the gesture's **total** travel in logical px so far, positive
    /// rightward (`"-243.5"`). Sent by the waveview plugin, which owns the
    /// trackpad while the stage is up; nothing is staged until the end below, so
    /// scrubbing across the deck costs no window switches.
    ///
    /// Absolute rather than incremental so a message that arrives late or not at
    /// all cannot leave the border a tile out of step.
    StageSwipe(String),
    /// The swipe's fingers left the pad: stage whatever the border landed on.
    /// The payload is the final total travel; an empty or unreadable one commits
    /// the border where it stands.
    StageSwipeEnd(String),
    /// While staged: put a numbered tile on the stage (`Super+N`, bound inside
    /// the stage submap). The payload is the number as typed — the n-th tile in
    /// task mode, workspace n in desk mode, whichever the deck is showing. A
    /// number with no tile does nothing.
    StagePick(String),
    /// Put the focused window into a window mode: `tiled`, `float`, `pseudo` or
    /// `fullscreen` — the same four the bar's pills offer, and the same toggle
    /// rule (asking for the mode it is already in returns it to the layout).
    ///
    /// Exists so things outside the daemon can use Golem's mode machinery
    /// rather than the compositor's: the titlebar's "back to the layout" button
    /// goes through here, which is what makes the solitary-pseudo rule notice a
    /// window rejoining the layout.
    WindowMode(String),
    /// The waveview plugin minimized a window into the dock (macOS style).
    /// Payload: `<addr> <ws> <aspect> <class> <path> <title…>` — window
    /// address (`0x…`), workspace id (informational; the plugin owns
    /// restore), the window's width/height ratio (its tile shape), its
    /// Hyprland class (one token, `?` if unknown — resolves the corner app
    /// badge), the raw-RGBA thumbnail file it rendered, then the window
    /// title, which MAY CONTAIN SPACES (everything after the path). Stays one
    /// opaque String here; `minimized.rs` on the daemon splits the fields.
    MinAdd(String),
    /// The minimized window came back or died: drop its dock tile. Payload
    /// is the window address; an unknown one is a no-op — the daemon's own
    /// `closewindow` eviction may have beaten this message to it.
    MinDel(String),
    /// From the waveview plugin: a drag of a window (a move or a resize)
    /// just ended. Payload is the window address. Window memory re-reads the
    /// geometry at once instead of on its slow tick.
    WindowPlaced(String),
    /// Open (or close) FAST LAUNCH: one bubble mid-screen, an apps-only
    /// search that launches a new instance in a few letters (Super+Alt+Space).
    FastLaunch,
    /// Super+H: the quick controls — fast launch for the control panel's
    /// settings; Enter opens the one in front in a box mid-screen.
    FastControls,
    /// Super+G: ASK GOLEM — a box mid-screen with a field; the question goes
    /// to `golem-gate` and its answer streams in under it (`ai_page.rs`).
    /// Up already: it closes.
    Ask,
    /// From the waveview plugin, as its title bars start: tell it the
    /// owner's choice of bars (Controls → Tiles, `title_bars.rs`).
    TitleBars,
    /// The power key's short press (Golem binds it to this): the pills by the
    /// banner's gear — hibernate, and sleep and restart behind it — come, or go.
    /// `open`, `shut`, `away`, `state` show them without a pointer.
    Power(String),
    /// A level key was pressed (Golem binds the volume, mute, microphone and
    /// brightness keys to their tool and then to this): the gear says the new
    /// level for a moment (`moments.rs`). `volume`, `mic`, `brightness`.
    Level(String),
    /// Record the screen the keyboard is on (Golem binds Ctrl+Print to this):
    /// the first starts, the next stops and keeps the film in Videos →
    /// Screencasts. `start`, `stop`, `state` without a toggle.
    Record(String),
    /// THE CAPTURE TOOL (Golem binds Print to this): the screen dimmed, a
    /// toolbar to choose a region, a window or the screen, as a picture or a
    /// film, and to copy the text in it. Alone it opens or closes; the rest
    /// drives it without a pointer.
    Capture(String),
    /// The box opened as its TERMINAL (`./`), with what follows typed after
    /// it (`terminal 2 htop` → `./2 htop`, not run): a key binding's way in.
    Terminal(String),
    /// GAME MODE (Golem binds Super+F11 to `game-mode toggle`): the games'
    /// library on its own workspace. `open`, `close`, `toggle` (alone: the
    /// same), and to drive it without hands `key <left|right|up|down|home|
    /// end|enter|escape>`, `play <n>`, `reload`, `state` (to the log).
    GameMode(String),
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Command::Toggle => f.write_str("toggle"),
            Command::Show => f.write_str("show"),
            Command::Hide => f.write_str("hide"),
            Command::Expand => f.write_str("expand"),
            Command::Collapse => f.write_str("collapse"),
            Command::DebugClip => f.write_str("debug-clip"),
            Command::DebugClipDetail => f.write_str("debug-clip-detail"),
            Command::DebugClipSearch(q) => write!(f, "debug-clip-search {q}"),
            Command::DebugQuery(q) => write!(f, "debug-query {q}"),
            Command::DebugEmoji(q) => write!(f, "debug-emoji {q}"),
            Command::DebugNotif => f.write_str("debug-notif"),
            Command::DebugSticky => f.write_str("debug-sticky"),
            Command::DebugPerf => f.write_str("debug-perf"),
            Command::DebugDict => f.write_str("debug-dict"),
            Command::DebugOptions => f.write_str("debug-options"),
            Command::DebugHoverOption => f.write_str("debug-hover-option"),
            Command::DebugSunset => f.write_str("debug-sunset"),
            Command::DebugModuleBox => f.write_str("debug-module-box"),
            Command::DebugStats(None) => f.write_str("debug-stats"),
            Command::DebugStats(Some(p)) => write!(f, "debug-stats {p}"),
            Command::DebugGear(a) => write!(f, "debug-gear {a}"),
            Command::DebugDesktop(a) if a.is_empty() => f.write_str("debug-desktop"),
            Command::DebugDesktop(a) => write!(f, "debug-desktop {a}"),
            Command::Files(a) if a.is_empty() => f.write_str("files"),
            Command::Files(a) => write!(f, "files {a}"),
            Command::Card(a) if a.is_empty() => f.write_str("card"),
            Command::Card(a) => write!(f, "card {a}"),
            Command::FloatMode(m) => write!(f, "float-mode {m}"),
            Command::Airplane(w) if w.is_empty() => f.write_str("airplane"),
            Command::Airplane(w) => write!(f, "airplane {w}"),
            Command::ControlPanel => f.write_str("control-panel"),
            Command::Modules(name) if name.is_empty() => f.write_str("modules"),
            Command::Modules(name) => write!(f, "modules {name}"),
            Command::Display(args) if args.is_empty() => f.write_str("display"),
            Command::Display(args) => write!(f, "display {args}"),
            Command::Wallpaper(args) => write!(f, "wallpaper {args}"),
            Command::OptionsTrigger(id) => write!(f, "options-trigger {id}"),
            Command::OverviewOn => f.write_str("overview-on"),
            Command::OverviewOff => f.write_str("overview-off"),
            Command::ResizeDragOn => f.write_str("resize-drag-on"),
            Command::ResizeDragOff => f.write_str("resize-drag-off"),
            Command::Interacted => f.write_str("interacted"),
            Command::FocusNext => f.write_str("focus-next"),
            Command::FocusOther => f.write_str("focus-other"),
            Command::FocusScreen => f.write_str("focus-screen"),
            Command::PseudoToggle => f.write_str("pseudo-toggle"),
            Command::OverviewHover(t) => write!(f, "overview-hover {t}"),
            Command::OverviewResize(s) => write!(f, "overview-resize {s}"),
            Command::StageToggle => f.write_str("stage-toggle"),
            Command::StageResume => f.write_str("stage-resume"),
            Command::StageDim => f.write_str("stage-dim"),
            Command::StageShow(a) => write!(f, "stage-show {a}"),
            Command::StageMode => f.write_str("stage-mode"),
            Command::StageSwipe(dx) => write!(f, "stage-swipe {dx}"),
            Command::StageSwipeEnd(dx) => write!(f, "stage-swipe-end {dx}"),
            Command::StagePick(n) => write!(f, "stage-pick {n}"),
            Command::WindowMode(m) => write!(f, "window-mode {m}"),
            Command::MinAdd(p) => write!(f, "min-add {p}"),
            Command::MinDel(a) => write!(f, "min-del {a}"),
            Command::WindowPlaced(a) => write!(f, "window-placed {a}"),
            Command::FastLaunch => f.write_str("fast-launch"),
            Command::FastControls => f.write_str("fast-controls"),
            Command::Ask => f.write_str("ask"),
            Command::TitleBars => f.write_str("title-bars"),
            Command::Power(w) if w.is_empty() => f.write_str("power"),
            Command::Power(w) => write!(f, "power {w}"),
            Command::Level(w) if w.is_empty() => f.write_str("level"),
            Command::Level(w) => write!(f, "level {w}"),
            Command::Record(w) if w.is_empty() => f.write_str("record"),
            Command::Record(w) => write!(f, "record {w}"),
            Command::Capture(w) if w.is_empty() => f.write_str("capture"),
            Command::Capture(w) => write!(f, "capture {w}"),
            Command::Terminal(w) if w.is_empty() => f.write_str("terminal"),
            Command::Terminal(w) => write!(f, "terminal {w}"),
            Command::GameMode(w) if w.is_empty() => f.write_str("game-mode"),
            Command::GameMode(w) => write!(f, "game-mode {w}"),
        }
    }
}

impl FromStr for Command {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // Payload verbs first: the rest of the line is the value, so only
        // the trailing newline is stripped (a window title keeps its own
        // spacing).
        let line = s.trim_end_matches(['\n', '\r']);
        for (verb, wrap) in [
            (
                "overview-hover",
                Command::OverviewHover as fn(String) -> Command,
            ),
            (
                "overview-resize",
                Command::OverviewResize as fn(String) -> Command,
            ),
            (
                "options-trigger",
                Command::OptionsTrigger as fn(String) -> Command,
            ),
            (
                "debug-clip-search",
                Command::DebugClipSearch as fn(String) -> Command,
            ),
            ("debug-query", Command::DebugQuery as fn(String) -> Command),
            ("debug-emoji", Command::DebugEmoji as fn(String) -> Command),
            ("debug-gear", Command::DebugGear as fn(String) -> Command),
            ("debug-desktop", Command::DebugDesktop as fn(String) -> Command),
            ("files", Command::Files as fn(String) -> Command),
            ("card", Command::Card as fn(String) -> Command),
            ("stage-show", Command::StageShow as fn(String) -> Command),
            // Before its own prefix: `stage-swipe` would otherwise be tried
            // against `stage-swipe-end …` first. (It declines — the remainder
            // starts with `-`, not a space — but the order says the intent.)
            (
                "stage-swipe-end",
                Command::StageSwipeEnd as fn(String) -> Command,
            ),
            ("stage-swipe", Command::StageSwipe as fn(String) -> Command),
            ("stage-pick", Command::StagePick as fn(String) -> Command),
            ("window-mode", Command::WindowMode as fn(String) -> Command),
            ("float-mode", Command::FloatMode as fn(String) -> Command),
            ("airplane", Command::Airplane as fn(String) -> Command),
            ("display", Command::Display as fn(String) -> Command),
            ("wallpaper", Command::Wallpaper as fn(String) -> Command),
            ("modules", Command::Modules as fn(String) -> Command),
            ("min-add", Command::MinAdd as fn(String) -> Command),
            ("min-del", Command::MinDel as fn(String) -> Command),
            ("window-placed", Command::WindowPlaced as fn(String) -> Command),
            ("power", Command::Power as fn(String) -> Command),
            ("level", Command::Level as fn(String) -> Command),
            ("record", Command::Record as fn(String) -> Command),
            ("capture", Command::Capture as fn(String) -> Command),
            ("terminal", Command::Terminal as fn(String) -> Command),
            ("game-mode", Command::GameMode as fn(String) -> Command),
        ] {
            if let Some(rest) = line.strip_prefix(verb) {
                // `verb` alone (or `verb ` + text) — anything else is a
                // different command that merely shares the prefix.
                if rest.is_empty() {
                    return Ok(wrap(String::new()));
                }
                if let Some(payload) = rest.strip_prefix(' ') {
                    return Ok(wrap(payload.to_owned()));
                }
            }
        }
        match s.trim() {
            "toggle" => Ok(Command::Toggle),
            "show" => Ok(Command::Show),
            "hide" => Ok(Command::Hide),
            "expand" => Ok(Command::Expand),
            "collapse" => Ok(Command::Collapse),
            "debug-clip" => Ok(Command::DebugClip),
            "debug-clip-detail" => Ok(Command::DebugClipDetail),
            "debug-notif" => Ok(Command::DebugNotif),
            "debug-sticky" => Ok(Command::DebugSticky),
            "debug-perf" => Ok(Command::DebugPerf),
            "debug-dict" => Ok(Command::DebugDict),
            "debug-options" => Ok(Command::DebugOptions),
            "debug-hover-option" => Ok(Command::DebugHoverOption),
            "debug-sunset" => Ok(Command::DebugSunset),
            "debug-module-box" => Ok(Command::DebugModuleBox),
            // `debug-stats` alone cycles; `debug-stats N` presses button N. Its
            // payload is a NUMBER, not a string, so it cannot ride the
            // `fn(String) -> Command` table above and is matched here instead.
            "debug-stats" => Ok(Command::DebugStats(None)),
            s if s.starts_with("debug-stats ") => Ok(Command::DebugStats(
                s.trim_start_matches("debug-stats ").trim().parse().ok(),
            )),
            "control-panel" | "settings" => Ok(Command::ControlPanel),
            "fast-launch" => Ok(Command::FastLaunch),
            "fast-controls" => Ok(Command::FastControls),
            "ask" => Ok(Command::Ask),
            "title-bars" => Ok(Command::TitleBars),
            "overview-on" => Ok(Command::OverviewOn),
            "overview-off" => Ok(Command::OverviewOff),
            "resize-drag-on" => Ok(Command::ResizeDragOn),
            "resize-drag-off" => Ok(Command::ResizeDragOff),
            "interacted" => Ok(Command::Interacted),
            "pseudo-toggle" => Ok(Command::PseudoToggle),
            "focus-next" => Ok(Command::FocusNext),
            "focus-other" => Ok(Command::FocusOther),
            "focus-screen" => Ok(Command::FocusScreen),
            "stage-toggle" => Ok(Command::StageToggle),
            "stage-resume" => Ok(Command::StageResume),
            "stage-dim" => Ok(Command::StageDim),
            "stage-mode" => Ok(Command::StageMode),
            other => Err(ParseError::UnknownCommand(other.to_owned())),
        }
    }
}

/// Every verb, for the CLI's usage text — one entry per [`Command`] variant,
/// payload verbs shown with their argument. The client renders its usage from
/// this table, so it can never again fall out of date the way the hand-written
/// string did (found live 2026-09-02: it stopped at `debug-dict`, hiding
/// `debug-options`/`options-trigger`/… from anyone at the prompt). The proto
/// tests walk this table against the parser AND walk every variant against
/// this table, so a new `Command` that misses it fails the build's tests.
pub const USAGE_VERBS: &[&str] = &[
    "toggle",
    "show",
    "hide",
    "expand",
    "collapse",
    "debug-clip",
    "debug-clip-detail",
    "debug-clip-search [query]",
    "debug-query [query]",
    "debug-emoji [query]",
    "debug-notif",
    "debug-sticky",
    "debug-perf",
    "debug-dict",
    "debug-options",
    "debug-hover-option",
    "debug-sunset",
    "debug-module-box",
    "debug-stats",
    "debug-gear <open net|open bt|close|state|detail|share|hotspot|files|back|password|type|scroll|pair|fake-off>",
    "debug-desktop [reload|open <n>|move <n> <col> <row>|import <col> <row> <uri…>|select <n…>|band <x0> <y0> <x1> <y1>|hide|show|toggle|forget]",
    "files [<folder>|go <folder>|back|forward|up|select <n>|activate <n>|key <name>|type <letters>|scroll <px>|hidden|close|state]",
    "card [toggle [addr]|all|add text <…>|add file <path>|remove <n>|clear|state|hand|ask|project <list|show|new|status|note|prompt|attach|rename|remove> …]",
    "options-trigger <id>",
    "control-panel",
    "power [open|shut|away|state]",
    "level <volume|mic|brightness>",
    "record [toggle|start|stop|state]",
    "capture [toggle|open|close|state|pills|press|release|shot|preview click|close|state|hover|unhover|edit|what region|window|screen|kind picture|video|timer 0|3|10|pointer on|off|sound on|off|rect <x> <y> <w> <h>|take|text]",
    "terminal [words]",
    "game-mode [open|close|toggle|state|key <left|right|up|down|home|end|enter|escape>|play <n>|reload]",
    "modules [name]",
    "overview-on",
    "overview-off",
    "resize-drag-on",
    "resize-drag-off",
    "interacted",
    "focus-next",
    "focus-other",
    "focus-screen",
    "pseudo-toggle",
    "overview-hover [title]",
    "overview-resize [WxH]",
    "stage-toggle",
    "stage-resume",
    "stage-dim",
    "stage-show <address>",
    "stage-mode",
    "stage-swipe <dx>",
    "stage-swipe-end <dx>",
    "stage-pick <n>",
    "window-mode <tiled|float|pseudo|fullscreen>",
    "float-mode <on|off|toggle>",
    "airplane [toggle|on|off|mark on|mark off|state]",
    "display [scale <n>|mode <WxH[@Hz]>|keep|back|reset|show <scale|resolution>]",
    "wallpaper <hold|go> screen",
    "min-add <addr> <ws> <aspect> <class> <path> <title…>",
    "min-del <addr>",
    "window-placed <addr>",
    "fast-launch",
    "ask",
    "title-bars",
];

/// A response sent from the daemon back to the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    /// The command was accepted.
    Ok,
    /// The command failed; the payload is a human-readable reason.
    Err(String),
    /// The command was accepted and ANSWERS: the payload is what it says,
    /// on one line (JSON, for the verbs that read something back — the
    /// card's projects, 2026-12-01). Whatever line breaks it held are sent
    /// as `\n`; a reader that wants JSON gets valid JSON either way.
    Data(String),
}

impl fmt::Display for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Response::Ok => f.write_str("ok"),
            Response::Err(reason) => write!(f, "err {reason}"),
            Response::Data(data) => write!(f, "data {}", data.replace('\n', "\\n")),
        }
    }
}

impl FromStr for Response {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, ParseError> {
        let s = s.trim();
        if s == "ok" {
            return Ok(Response::Ok);
        }
        if let Some(reason) = s.strip_prefix("err ") {
            return Ok(Response::Err(reason.to_owned()));
        }
        if let Some(data) = s.strip_prefix("data ") {
            return Ok(Response::Data(data.to_owned()));
        }
        Err(ParseError::UnknownResponse(s.to_owned()))
    }
}

/// Path of the daemon's control socket.
///
/// `$XDG_RUNTIME_DIR/waverunner.sock`, falling back to
/// `/tmp/waverunner-$UID/waverunner.sock` when `XDG_RUNTIME_DIR` is unset —
/// a folder of the user's own, which [`socket_dir_ready`] makes or checks
/// before the socket is used. (It was `/tmp/waverunner-$UID.sock`, a name
/// any other user could bind first: the dock then refused to start and
/// `waverunner-ctl` talked to theirs — the night audit, IPC-2.)
pub fn socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("waverunner.sock");
    }
    fallback_dir(own_uid().unwrap_or(u32::MAX)).join("waverunner.sock")
}

fn fallback_dir(uid: u32) -> PathBuf {
    PathBuf::from(format!("/tmp/waverunner-{uid}"))
}

/// Is the socket's folder safe to use? With `XDG_RUNTIME_DIR` set it is the
/// session's own (the system made it, 0700): yes. Without it, the fallback
/// folder in `/tmp` must be this user's, a real folder (not a link), closed
/// to everyone else; `create` (the daemon) makes it when it is not there.
pub fn socket_dir_ready(create: bool) -> Result<(), String> {
    if std::env::var_os("XDG_RUNTIME_DIR").is_some() {
        return Ok(());
    }
    let uid = own_uid().ok_or("XDG_RUNTIME_DIR is unset and this user's id cannot be read")?;
    private_dir(&fallback_dir(uid), uid, create)
}

/// `dir` exists (or, with `create`, is made) as a folder owned by `uid` that
/// no one else may enter.
fn private_dir(dir: &std::path::Path, uid: u32, create: bool) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    if create {
        match std::fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("cannot make {}: {e}", dir.display())),
        }
    }
    // (Not followed: a link to a folder elsewhere is not this folder.)
    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !meta.file_type().is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    if meta.uid() != uid {
        return Err(format!("{} belongs to another user ({})", dir.display(), meta.uid()));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(format!("{} is open to other users (mode {:o})", dir.display(), meta.mode() & 0o777));
    }
    Ok(())
}

/// This process's user id without a libc dependency: the owner of
/// `/proc/self`. `None` when it cannot be read (never a guess: it was 0).
fn own_uid() -> Option<u32> {
    std::fs::metadata("/proc/self")
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IPC-2: the fallback folder is used only when it is ours and closed.
    #[test]
    fn the_fallback_folder_must_be_our_own_and_closed() {
        use std::os::unix::fs::PermissionsExt;
        let uid = own_uid().expect("tests run with /proc");
        let base = std::env::temp_dir().join(format!("wr-proto-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // Made when missing, 0700.
        let dir = base.join("made");
        assert_eq!(private_dir(&dir, uid, true), Ok(()));
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        // Not made by a client.
        assert!(private_dir(&base.join("missing"), uid, false).is_err());
        // Someone else's (another uid asked for): refused.
        assert!(private_dir(&dir, uid.wrapping_add(1), false).unwrap_err().contains("another user"));
        // Open to others: refused.
        let open = base.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_dir(&open, uid, true).unwrap_err().contains("open to other users"));
        // A link to our own good folder: refused.
        let link = base.join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(private_dir(&link, uid, false).unwrap_err().contains("not a folder"));
        // A file where the folder should be: refused.
        std::fs::write(base.join("file"), b"").unwrap();
        assert!(private_dir(&base.join("file"), uid, true).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// One instance of EVERY command variant. The inner match is the
    /// exhaustiveness tripwire: adding a `Command` variant breaks this
    /// function's compile until it is added here (and thus to the round-trip
    /// and usage-coverage tests below).
    fn all_commands() -> Vec<Command> {
        fn _exhaustive(c: &Command) {
            match c {
                Command::Toggle
                | Command::Show
                | Command::Hide
                | Command::Expand
                | Command::Collapse
                | Command::DebugClip
                | Command::DebugClipDetail
                | Command::DebugClipSearch(_)
                | Command::DebugQuery(_)
                | Command::DebugEmoji(_)
                | Command::DebugNotif
                | Command::DebugSticky
                | Command::DebugPerf
                | Command::DebugDict
                | Command::DebugOptions
                | Command::DebugHoverOption
                | Command::DebugSunset
                | Command::DebugModuleBox
                | Command::DebugStats(_)
                | Command::DebugGear(_)
                | Command::DebugDesktop(_)
                | Command::Files(_)
                | Command::Card(_)
                | Command::FloatMode(_)
                | Command::Airplane(_)
                | Command::ControlPanel
                | Command::Modules(_)
                | Command::Display(_)
                | Command::Wallpaper(_)
                | Command::OptionsTrigger(_)
                | Command::OverviewOn
                | Command::OverviewOff
                | Command::ResizeDragOn
                | Command::ResizeDragOff
                | Command::Interacted
                | Command::FocusNext
                | Command::FocusOther
                | Command::FocusScreen
                | Command::PseudoToggle
                | Command::OverviewHover(_)
                | Command::OverviewResize(_)
                | Command::StageToggle
                | Command::StageResume
                | Command::StageDim
                | Command::StageShow(_)
                | Command::StageMode
                | Command::StageSwipe(_)
                | Command::StageSwipeEnd(_)
                | Command::StagePick(_)
                | Command::WindowMode(_)
                | Command::MinAdd(_)
                | Command::MinDel(_)
                | Command::WindowPlaced(_)
                | Command::FastLaunch
                | Command::FastControls
                | Command::Ask
                | Command::TitleBars
                | Command::Power(_)
                | Command::Level(_)
                | Command::Record(_)
                | Command::Capture(_)
                | Command::Terminal(_)
                | Command::GameMode(_) => (),
            }
        }
        vec![
            Command::Toggle,
            Command::Show,
            Command::Hide,
            Command::Expand,
            Command::Collapse,
            Command::DebugClip,
            Command::DebugClipDetail,
            Command::DebugClipSearch("shot".into()),
            Command::DebugQuery("audio".into()),
            Command::Terminal(String::new()),
            Command::Terminal("2 htop".into()),
            Command::GameMode(String::new()),
            Command::GameMode("key enter".into()),
            Command::DebugEmoji("happy".into()),
            Command::DebugNotif,
            Command::DebugSticky,
            Command::DebugPerf,
            Command::DebugDict,
            Command::DebugOptions,
            Command::DebugHoverOption,
            Command::DebugSunset,
        Command::DebugModuleBox,
        Command::DebugStats(None),
        Command::DebugGear("detail".into()),
        Command::DebugDesktop(String::new()),
        Command::DebugDesktop("open 0".into()),
        Command::Files(String::new()),
        Command::Files("go /tmp".into()),
        Command::Card(String::new()),
        Command::Card("add text hello there".into()),
        Command::FloatMode(String::new()),
        Command::Airplane(String::new()),
        Command::Airplane("mark on".into()),
        Command::ControlPanel,
        Command::Modules(String::new()),
        Command::Modules("Music Production".into()),
        Command::Display(String::new()),
        Command::Display("scale 1.25".into()),
        Command::Wallpaper("hold screen".into()),
            Command::OptionsTrigger("media.playpause".into()),
            Command::OverviewOn,
            Command::OverviewOff,
            Command::ResizeDragOn,
            Command::ResizeDragOff,
            Command::Interacted,
            Command::FocusNext,
            Command::FocusOther,
            Command::FocusScreen,
            Command::PseudoToggle,
            Command::OverviewHover("A Window Title".into()),
            Command::OverviewResize("1240x1000".into()),
            Command::StageToggle,
            Command::StageShow("0x5c351e2e7660".into()),
            Command::StageMode,
            Command::StageSwipe("-243.5".into()),
            Command::StageSwipeEnd("-243.5".into()),
            Command::StagePick("3".into()),
            Command::WindowMode("pseudo".into()),
            // The title tail may contain spaces — the round-trip must keep it.
            Command::MinAdd(
                "0x5c351e2e7660 3 1.6296 firefox /run/user/1000/min.rgba A Window Title".into(),
            ),
            Command::MinDel("0x5c351e2e7660".into()),
            Command::WindowPlaced("0x5c351e2e7660".into()),
            Command::FastLaunch,
            Command::Ask,
            Command::TitleBars,
            Command::Power(String::new()),
            Command::Record(String::new()),
            Command::Record("stop".into()),
            Command::Capture(String::new()),
            Command::Capture("rect 10 20 640 480".into()),
            Command::Power("open".into()),
            Command::Level("volume".into()),
        ]
    }

    /// Display ↔ FromStr round-trips over every variant, payloads included.
    #[test]
    fn command_roundtrip() {
        for cmd in all_commands() {
            assert_eq!(cmd.to_string().parse::<Command>().unwrap(), cmd, "{cmd}");
        }
    }

    /// The usage table and the parser cover each other exactly: every table
    /// entry parses (payload verbs with a dummy payload), and every variant's
    /// verb appears in the table — so the CLI's help can never go stale again.
    #[test]
    fn usage_table_and_parser_cover_each_other() {
        for entry in USAGE_VERBS {
            let verb = entry.split_whitespace().next().unwrap();
            let line = if entry.contains(' ') {
                format!("{verb} x")
            } else {
                verb.to_owned()
            };
            assert!(
                line.parse::<Command>().is_ok(),
                "usage entry {entry:?} does not parse"
            );
        }
        for cmd in all_commands() {
            let s = cmd.to_string();
            let verb = s.split_whitespace().next().unwrap();
            assert!(
                USAGE_VERBS
                    .iter()
                    .any(|e| e.split_whitespace().next() == Some(verb)),
                "verb {verb:?} missing from USAGE_VERBS"
            );
        }
    }

    #[test]
    fn options_trigger_roundtrips_with_payload() {
        let cmd = Command::OptionsTrigger("media.playpause".into());
        assert_eq!(cmd.to_string(), "options-trigger media.playpause");
        assert_eq!(cmd.to_string().parse::<Command>().unwrap(), cmd);
        // Bare verb → empty id.
        assert_eq!(
            "options-trigger".parse::<Command>().unwrap(),
            Command::OptionsTrigger(String::new())
        );
    }

    /// The airplane key's verb: alone it is the switch's click; what follows
    /// rides along whole (`mark on` keeps its space), and a verb that merely
    /// begins with the word is not this one.
    #[test]
    fn airplane_parses_with_and_without_its_words() {
        assert_eq!("airplane".parse::<Command>().unwrap(), Command::Airplane(String::new()));
        assert_eq!("airplane toggle\n".parse::<Command>().unwrap(), Command::Airplane("toggle".into()));
        assert_eq!("airplane mark off".parse::<Command>().unwrap(), Command::Airplane("mark off".into()));
        assert_eq!(Command::Airplane("on".into()).to_string(), "airplane on");
        assert_eq!(Command::Airplane(String::new()).to_string(), "airplane");
        assert!("airplanes".parse::<Command>().is_err());
    }

    #[test]
    fn command_tolerates_whitespace() {
        assert_eq!(" toggle\n".parse::<Command>().unwrap(), Command::Toggle);
    }

    #[test]
    fn unknown_command_is_error() {
        assert!("frobnicate".parse::<Command>().is_err());
    }

    #[test]
    fn response_roundtrip() {
        for resp in [
            Response::Ok,
            Response::Err("boom".into()),
            Response::Data(r#"{"a":[1,2]}"#.into()),
        ] {
            assert_eq!(resp.to_string().parse::<Response>().unwrap(), resp);
        }
    }
}

//! THE BOOST (the build plan's B1; action A09 of the ACTIONS list, "game
//! mode": notifications held and the performance profile, both put back on
//! exit). While a game has the screen the desktop steps aside, and everything
//! comes back as it was when the game lets go of it.
//!
//! WHEN. `options_engine::game_on_screen` says the window with the focus is a
//! game that fills the screen — its class is a game's own, or a store started
//! its program (read from `/proc`: the programs above it). GameMode's own list
//! is not asked yet. The game must hold the screen [`HOLD_ON`] (a launcher
//! that flashes full screen is no game), and the boost ends once no game has
//! had it for [`HOLD_OFF`] (a glance at a chat window and back is no end).
//! Only when the owner chose it (Controls → Games; `GameChoice::boost`, off
//! until then: the action is offered first, and its question is not built).
//!
//! WHAT, each its own switch on the page:
//! - Give it the processor: the Performance power mode while it plays; after
//!   it, the mode this power source has (`power_mode::boost`) — the owner's
//!   pick for it if they made one meanwhile.
//! - Hold notifications: an arrival blinks the bell instead of popping, as
//!   under do not disturb, without touching the owner's do not disturb; an
//!   urgent one (a call, an alarm) still pops. Nothing is lost: the bell has
//!   them all.
//! - Pause desktop effects: the compositor's blur and animations off, put
//!   back exactly (the animations from their snapshot, `hypr::AnimLeaf`); not
//!   while Stage is up (it silences them itself, and puts them back itself).
//!
//! CRASH-SAFE. What is to be put back is written to
//! `$XDG_RUNTIME_DIR/standard/boost.json` BEFORE anything is changed; a dock
//! that starts and finds it puts the compositor back ([`recover_if_stranded`];
//! the power mode is put right by `power_mode::follow` at every start).
//!
//! Rig: `debug-desktop "boost fake <title>"` plays a game with the screen,
//! `boost off` ends it, `boost state` says where it stands. Under `GOLEM_RIG`
//! the power mode is never touched (it is the machine's).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::games_page::GameChoice;
use crate::hypr;
use crate::App;

/// How long a game must hold the screen before it gets the boost.
const HOLD_ON: Duration = Duration::from_secs(2);
/// How long the screen must be without a game before the boost ends.
const HOLD_OFF: Duration = Duration::from_secs(5);

/// Where the boost stands.
#[derive(Debug, Clone, PartialEq, Default)]
enum Phase {
    #[default]
    Idle,
    /// A game (its id) has the screen since then, without the boost yet.
    Seen(String, Instant),
    /// The boost is on for a game; the screen has been without one since
    /// then (`None`: a game has it).
    On(String, Option<Instant>),
}

/// What a look decides.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    Nothing,
    Start(String),
    Stop,
    /// Look again then.
    Wake(Instant),
}

/// One look: the game with the screen now (its id), whether the owner wants
/// the boost, the time. The phase after, and what to do.
fn step(phase: &Phase, game: Option<&str>, wanted: bool, now: Instant) -> (Phase, Step) {
    match (phase, game) {
        (Phase::On(..), _) if !wanted => (Phase::Idle, Step::Stop),
        (_, _) if !wanted => (Phase::Idle, Step::Nothing),
        (Phase::Idle, None) | (Phase::Seen(..), None) => (Phase::Idle, Step::Nothing),
        (Phase::Idle, Some(g)) => (Phase::Seen(g.to_owned(), now), Step::Wake(now + HOLD_ON)),
        (Phase::Seen(was, at), Some(g)) => {
            // (Another game since: counted from now.)
            let at = if was == g { *at } else { now };
            if now.saturating_duration_since(at) >= HOLD_ON {
                (Phase::On(g.to_owned(), None), Step::Start(g.to_owned()))
            } else {
                (Phase::Seen(g.to_owned(), at), Step::Wake(at + HOLD_ON))
            }
        }
        // (Another game took the screen: still a game, still the boost.)
        (Phase::On(..), Some(g)) => (Phase::On(g.to_owned(), None), Step::Nothing),
        (Phase::On(g, None), None) => (Phase::On(g.clone(), Some(now)), Step::Wake(now + HOLD_OFF)),
        (Phase::On(g, Some(at)), None) => {
            if now.saturating_duration_since(*at) >= HOLD_OFF {
                (Phase::Idle, Step::Stop)
            } else {
                (Phase::On(g.clone(), Some(*at)), Step::Wake(*at + HOLD_OFF))
            }
        }
    }
}

/// What the boost changed, to be put back.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Undo {
    game: String,
    /// It asked for the Performance power mode.
    #[serde(default)]
    power: bool,
    /// Notifications are held.
    #[serde(default)]
    notifications: bool,
    /// The blur was on, and it was turned off.
    #[serde(default)]
    blur: bool,
    /// The animations as they were, when they were silenced.
    #[serde(default)]
    animations: Option<Vec<hypr::AnimLeaf>>,
}

/// The game on the screen as last judged: its id (the class, or a rig's
/// title), and the title to say it by.
#[derive(Debug, Clone, PartialEq)]
struct Game {
    id: String,
    title: String,
}

/// What the boost keeps.
#[derive(Debug, Default)]
pub(crate) struct Boost {
    phase: Phase,
    undo: Option<Undo>,
    /// The facts last judged — (pid, class, full screen) — and the verdict:
    /// the window is judged again only when they change.
    judged: Option<((u32, String, bool), bool)>,
    /// The game with the screen now, boosted or not.
    playing: Option<Game>,
    /// A rig's made-up game.
    fake: Option<String>,
    /// The waking timer's generation (a newer one makes the older moot).
    wake: u64,
}

/// Where what is to be put back is written. `None` with no runtime folder.
fn breadcrumb() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("standard/boost.json"))
}

fn blur_on() -> bool {
    hypr::option_text("decoration:blur:enabled").is_some_and(|v| v.trim() != "0")
}

fn set_blur(on: bool) {
    hypr::eval(&format!("hl.config({{ [\"decoration.blur.enabled\"] = {on} }})"));
}

/// Put back what a boost changed in the compositor.
fn put_back(undo: &Undo) {
    if undo.blur {
        // (The light effects chosen meanwhile keep it off.)
        set_blur(!crate::display::GolemSettings::load().light_effects);
    }
    if let Some(leaves) = &undo.animations {
        hypr::restore_animations(leaves);
    }
}

/// Undo a boost that outlived its dock. Called once at start.
/// THE GAME'S SCREEN, for the plugin (waveview ≥ 2.48): while a game fills a
/// screen nothing opens over it there — no overview, no swipe, no spread (Max,
/// 2026-12-10, Counter-Strike 2 on his TCL: the overview opened over the game six
/// times, and each time the game lost the pointer). Super+F11 is the way out.
/// "" = none. The name is kept to a connector's letters (it goes into Lua).
fn game_lua(screen: &str) -> String {
    let screen: String = screen.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).collect();
    format!("pcall(function() hl.plugin.waveview.game(\"{screen}\") end)")
}

/// Tell the plugin the game's screen ("" = none); an older plugin has no
/// `game` and changes nothing.
fn tell_game_screen(screen: &str) {
    let lua = game_lua(screen);
    if hypr::eval_ok(&lua) {
        info!("boost: the game's screen, for the plugin: {}", if screen.is_empty() { "none" } else { screen });
    } else {
        warn!("boost: the compositor refused {lua}");
    }
}

pub(crate) fn recover_if_stranded() {
    // A dock that ended during a game left the plugin keeping the game's screen.
    tell_game_screen("");
    let Some(path) = breadcrumb() else { return };
    let Ok(raw) = std::fs::read_to_string(&path) else { return };
    warn!("boost: found the boost of a dock that ended during a game; putting the desktop back");
    match serde_json::from_str::<Undo>(&raw) {
        Ok(undo) => put_back(&undo),
        Err(e) => warn!("boost: its record does not read ({e}); the compositor is left as it is"),
    }
    let _ = std::fs::remove_file(&path);
}

impl App {
    /// The window with the focus, as the bar sees it (`options.rs`, at every
    /// change): judged once for each new set of facts.
    pub(crate) fn boost_see(&mut self, title: Option<&str>, class: Option<&str>, pid: u32, fullscreen: bool) {
        let class = class.unwrap_or("");
        let key = (pid, class.to_owned(), fullscreen);
        let game = match &self.boost.judged {
            Some((k, verdict)) if *k == key => *verdict,
            _ => {
                let verdict = fullscreen && (pid != 0 || !class.is_empty()) && {
                    let ancestors = options_engine::ancestors_of(pid);
                    let facts = options_engine::GameFacts { class, pid, fullscreen, ancestors: &ancestors, gamemode: &[] };
                    let why = options_engine::game_on_screen(&facts);
                    if let Some(why) = why {
                        info!("boost: {class} (pid {pid}) is a game with the screen ({why:?})");
                    }
                    why.is_some()
                };
                self.boost.judged = Some((key, verdict));
                verdict
            }
        };
        let now = game.then(|| Game { id: class.to_owned(), title: title.filter(|t| !t.is_empty()).unwrap_or(class).to_owned() });
        if self.boost.fake.is_none() && self.boost.playing != now {
            // Nothing opens over a game (`game_lua`): whether the owner chose the
            // boost or not. The game has the focus, so its screen is the focused one.
            if self.boost.playing.is_some() != now.is_some() {
                let screen = if now.is_some() { hypr::focused_monitor().map(|m| m.name).unwrap_or_default() } else { String::new() };
                tell_game_screen(&screen);
            }
            self.boost.playing = now;
            self.boost_look();
            self.boost_page_again();
        }
    }

    /// Look again: at a change of the facts, of the owner's choice, or when a
    /// wait is over.
    pub(crate) fn boost_look(&mut self) {
        let wanted = GameChoice::now().boost;
        let game = self.boost.fake.clone().or_else(|| self.boost.playing.as_ref().map(|g| g.id.clone()));
        let (phase, todo) = step(&self.boost.phase, game.as_deref(), wanted, Instant::now());
        self.boost.phase = phase;
        match todo {
            Step::Nothing => {}
            Step::Start(id) => self.boost_start(id),
            Step::Stop => self.boost_stop(),
            Step::Wake(at) => self.boost_wake(at),
        }
    }

    fn boost_wake(&mut self, at: Instant) {
        self.boost.wake += 1;
        let mine = self.boost.wake;
        let timer = calloop::timer::Timer::from_deadline(at);
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if app.boost.wake == mine {
                app.boost_look();
            }
            calloop::timer::TimeoutAction::Drop
        });
    }

    fn boost_start(&mut self, game: String) {
        let c = GameChoice::now();
        let mut undo = Undo { game: game.clone(), power: c.processor, notifications: c.notifications, ..Undo::default() };
        // The desktop's effects: not while Stage holds them (it puts them back
        // itself), not where reduce motion keeps them off for good.
        let reduce = crate::display::GolemSettings::load().reduce_motion == Some(true);
        if c.effects && !self.stage.is_on() {
            undo.blur = blur_on();
            if !reduce {
                undo.animations = Some(hypr::snapshot_animations());
            }
        }
        // Written down BEFORE anything changes: a dock that ends in the middle
        // of a game is put right by the next one.
        if let Some(path) = breadcrumb() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(json) = serde_json::to_string(&undo) {
                let _ = std::fs::write(&path, json);
            }
        }
        if undo.blur {
            set_blur(false);
        }
        if undo.animations.is_some() {
            hypr::silence_animations();
        }
        if undo.power {
            crate::power_mode::boost(true);
        }
        info!(
            "boost: on for {game} (processor {}, notifications held {}, blur {}, animations {})",
            undo.power,
            undo.notifications,
            undo.blur,
            undo.animations.is_some()
        );
        self.boost.undo = Some(undo);
        self.boost_page_again();
        self.schedule_frame();
    }

    /// The Games page, when it is open, says the boost as it is now.
    fn boost_page_again(&mut self) {
        if self.panel.open_control_label() == Some("Games") {
            let ui = self.ui_facts();
            self.controls_send(crate::controls::ControlCommand::Read("Games", ui));
        }
    }

    fn boost_stop(&mut self) {
        let Some(undo) = self.boost.undo.take() else { return };
        put_back(&undo);
        if undo.power {
            crate::power_mode::boost(false);
        }
        if let Some(path) = breadcrumb() {
            let _ = std::fs::remove_file(path);
        }
        info!("boost: off ({} let go of the screen)", undo.game);
        self.boost_page_again();
        self.draw_options();
    }

    /// Notifications are held now (`notif.rs`).
    pub(crate) fn boost_holds_notifications(&self) -> bool {
        self.boost.undo.as_ref().is_some_and(|u| u.notifications)
    }

    /// The game with the screen now and whether it has the boost, for the
    /// Games page.
    pub(crate) fn boost_playing(&self) -> Option<(String, bool)> {
        let boosted = self.boost.undo.is_some();
        match (&self.boost.fake, &self.boost.playing) {
            (Some(title), _) => Some((title.clone(), boosted)),
            (None, Some(g)) => Some((g.title.clone(), boosted)),
            (None, None) => None,
        }
    }

    /// A choice of the Games page (every key is this thread's).
    pub(crate) fn games_pick(&mut self, key: &str, value: &str) {
        // GAME MODE's button (`game_mode.rs`): the panel goes, the library comes.
        if key == "games-open" {
            self.game_mode_open();
            return;
        }
        let before = GameChoice::now();
        GameChoice::change(|c| {
            c.set(key, value);
        });
        let after = GameChoice::now();
        // Golem waits, switched off: the system is no longer told.
        if before.wait && !after.wait {
            crate::busy::set(false);
        }
        // A change of what the boost does, during one: it is put back and
        // given again as it is chosen now.
        if self.boost.undo.is_some() && after.boost && (before.processor, before.notifications, before.effects) != (after.processor, after.notifications, after.effects) {
            let game = self.boost.undo.as_ref().map(|u| u.game.clone()).unwrap_or_default();
            self.boost_stop();
            self.boost_start(game);
            return;
        }
        self.boost_look();
    }

    /// `debug-desktop "boost …"`.
    pub(crate) fn boost_debug(&mut self, what: &str) -> String {
        match what.split_once(' ').map_or((what, ""), |(a, b)| (a, b.trim())) {
            ("fake", title) if !title.is_empty() => {
                self.boost.fake = Some(title.to_owned());
                self.boost_look();
                self.boost_page_again();
                format!("boost: {title} has the screen (made up)")
            }
            ("off", _) => {
                self.boost.fake = None;
                self.boost_look();
                self.boost_page_again();
                "boost: the made-up game let go of the screen".to_owned()
            }
            ("state", _) => format!(
                "boost: {:?}, {}, playing {:?}, wanted {}",
                self.boost.phase,
                match &self.boost.undo {
                    Some(u) => format!("ON for {} (processor {}, notifications {}, blur {}, animations {})", u.game, u.power, u.notifications, u.blur, u.animations.is_some()),
                    None => "off".to_owned(),
                },
                self.boost_playing(),
                GameChoice::now().boost
            ),
            _ => "boost fake <title>|off|state".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    /// Plays a run of looks: (seconds from the start, the game with the
    /// screen, wanted) → what each one decided.
    fn run(t0: Instant, looks: &[(u64, Option<&str>, bool)]) -> Vec<Step> {
        let mut phase = Phase::Idle;
        looks
            .iter()
            .map(|(at, game, wanted)| {
                let (next, todo) = step(&phase, *game, *wanted, t0 + s(*at));
                phase = next;
                todo
            })
            .collect()
    }

    #[test]
    fn the_game_s_screen_goes_to_the_plugin_as_a_connector_name_only() {
        assert_eq!(game_lua("DP-1"), r#"pcall(function() hl.plugin.waveview.game("DP-1") end)"#);
        assert_eq!(game_lua(""), r#"pcall(function() hl.plugin.waveview.game("") end)"#);
        // Nothing that could close the string or the call.
        assert_eq!(game_lua("eDP-2\") os.exit() --"), r#"pcall(function() hl.plugin.waveview.game("eDP-2os.exit--") end)"#);
    }

    #[test]
    fn a_game_gets_the_boost_once_it_has_held_the_screen() {
        let t0 = Instant::now();
        let steps = run(t0, &[(0, Some("steam_app_70"), true), (1, Some("steam_app_70"), true), (2, Some("steam_app_70"), true)]);
        assert_eq!(steps[0], Step::Wake(t0 + s(2)));
        assert_eq!(steps[1], Step::Wake(t0 + s(2)), "still counted from when it came");
        assert_eq!(steps[2], Step::Start("steam_app_70".into()));
    }

    #[test]
    fn a_flash_of_full_screen_is_no_game() {
        let t0 = Instant::now();
        let steps = run(t0, &[(0, Some("steam_app_70"), true), (1, None, true), (3, None, true)]);
        assert_eq!(steps[1..], [Step::Nothing, Step::Nothing]);
    }

    #[test]
    fn a_glance_away_keeps_it_and_a_real_end_ends_it() {
        let t0 = Instant::now();
        let steps = run(t0, &[
            (0, Some("g"), true),
            (2, Some("g"), true), // on
            (10, None, true),     // a glance at a chat window
            (12, Some("g"), true),
            (20, None, true),     // the game is closed
            (24, None, true),
            (25, None, true),
        ]);
        assert_eq!(steps[1], Step::Start("g".into()));
        assert_eq!(steps[2], Step::Wake(t0 + s(15)));
        assert_eq!(steps[3], Step::Nothing, "back before the wait was over: still on, nothing redone");
        assert_eq!(steps[4], Step::Wake(t0 + s(25)));
        assert_eq!(steps[5], Step::Wake(t0 + s(25)), "the wait counts from when it left");
        assert_eq!(steps[6], Step::Stop);
    }

    #[test]
    fn another_game_keeps_the_boost_and_a_new_wait_counts_from_its_own_start() {
        let t0 = Instant::now();
        let steps = run(t0, &[(0, Some("a"), true), (1, Some("b"), true), (2, Some("b"), true), (3, Some("b"), true), (4, Some("c"), true)]);
        assert_eq!(steps[1], Step::Wake(t0 + s(3)), "another game before the boost: counted from it");
        assert_eq!(steps[3], Step::Start("b".into()));
        assert_eq!(steps[4], Step::Nothing);
    }

    #[test]
    fn not_wanted_is_never_and_ends_one_at_once() {
        let t0 = Instant::now();
        let steps = run(t0, &[(0, Some("g"), false), (5, Some("g"), false)]);
        assert_eq!(steps, [Step::Nothing, Step::Nothing]);
        let steps = run(t0, &[(0, Some("g"), true), (2, Some("g"), true), (3, Some("g"), false)]);
        assert_eq!(steps[2], Step::Stop);
    }

    #[test]
    fn what_is_put_back_reads_from_an_older_record() {
        let undo: Undo = serde_json::from_str(r#"{"game":"x","blur":true}"#).expect("a short record reads");
        assert!(undo.blur && !undo.power && undo.animations.is_none());
    }
}

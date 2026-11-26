//! Controls → GAMES (the build plan's B1; the concept page §18 "Games" has the
//! whole page as Max saw it). What is here now is its middle: THE BOOST — a
//! game that fills the screen gets the computer to itself (`boost.rs` does
//! it) — and "Golem waits" (`busy.rs`). The stores (the Gaming module's
//! programs), the overlay and the frame-rate limit come after the spikes
//! that decide them (9: MangoHud in every store's games, with games in the
//! owner's hands).
//!
//! - The boost: When a game is full screen · Never. Never until the owner
//!   says otherwise: the boost is action A09 of the ACTIONS list, offered
//!   first, and its question ("A game just took the screen, do you want game
//!   mode?") is not built yet — asked over a game it would interrupt it.
//! - While it plays: Give it the processor (Performance), Hold notifications
//!   (critical ones still come through), Pause desktop effects (blur and
//!   animations). On by default: they are what the boost IS.
//! - Golem waits: the system's own updates wait while a game or a film fills
//!   the screen (`busy.rs`). On by default; off, the system is never told.
//!
//! The choices are `games` in `~/.config/golem/settings.json` ([`GameChoice`];
//! the defaults are not written). Every key is the UI thread's
//! (`App::games_pick`): the boost must come off at once when it is told to.
//!
//! - Open Game Mode: the games' library on its own workspace (`game_mode.rs`;
//!   Super+F11 is the key for it).
//!
//! Pointer-free: `waverunner-ctl display show games`, `display pick <g> <n>`
//! (groups from 0: the boost · the caption · processor · notifications ·
//! effects · Golem waits · Open Game Mode; the boost's 0 is "When a game is
//! full screen", a switch's 0 is on); `debug-desktop "boost fake
//! <title>|off|state"` plays a game for a rig.

use serde::{Deserialize, Serialize};

use crate::controls::{choice_of, group_of, line_of, on_off_of, ControlView, Group};
use crate::display::GolemSettings;
use crate::i18n::{fill, tr};

/// The Games page's choices, as `settings.json` keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct GameChoice {
    /// The boost comes when a game fills the screen.
    pub boost: bool,
    /// While it plays: the Performance power mode.
    pub processor: bool,
    /// While it plays: notifications held (critical ones still come).
    pub notifications: bool,
    /// While it plays: the compositor's blur and animations off.
    pub effects: bool,
    /// Golem waits: the system is told the owner is busy (`busy.rs`).
    pub wait: bool,
}

impl Default for GameChoice {
    fn default() -> Self {
        Self { boost: false, processor: true, notifications: true, effects: true, wait: true }
    }
}

impl GameChoice {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The choices as the file has them now (read only when it changed).
    pub(crate) fn now() -> Self {
        GolemSettings::load().games
    }

    /// Change them and save.
    pub(crate) fn change(f: impl FnOnce(&mut Self)) {
        GolemSettings::change(|s| {
            f(&mut s.games);
            s.store();
        });
    }

    /// A pick of the page: `key` set to `value`. False when the key is not
    /// one of the page's (nothing is changed then).
    pub(crate) fn set(&mut self, key: &str, value: &str) -> bool {
        let on = value == "on";
        match key {
            "games-boost" => self.boost = value == "fullscreen",
            "games-processor" => self.processor = on,
            "games-notifications" => self.notifications = on,
            "games-effects" => self.effects = on,
            "games-wait" => self.wait = on,
            // (A button, not a choice: `App::games_pick` opens Game Mode.)
            "games-open" => {}
            _ => return false,
        }
        true
    }
}

/// Whether `key` is one of the page's (all of them the UI thread's).
pub(crate) fn is_key(key: &str) -> bool {
    key.starts_with("games-")
}

/// The page (`controls::read("Games")`, on the settings' worker): `playing`
/// is the game on the screen now and whether it has the boost.
pub(crate) fn view(view: &mut ControlView, playing: Option<&(String, bool)>) {
    view_of(view, GameChoice::now(), playing);
}

fn view_of(view: &mut ControlView, c: GameChoice, playing: Option<&(String, bool)>) {
    view.subtitle = tr("A game that fills the screen gets the computer to itself.").to_owned();
    let when = vec![
        choice_of(tr("When a game is full screen"), c.boost, "fullscreen"),
        choice_of(tr("Never"), !c.boost, "never"),
    ];
    view.groups.push(Group { labelled: true, ..group_of(Some("The boost"), "games-boost", when) });
    view.groups.push(line_of(tr("While it plays").to_owned()));
    let switch = |caption: &'static str, key: &'static str, on: bool, hint: &str| {
        let mut g = on_off_of(Some(caption), key, on);
        if let Some(first) = g.choices.first_mut() {
            first.hint = Some(hint.to_owned());
        }
        g
    };
    view.groups.push(switch("Give it the processor", "games-processor", c.processor, tr("The power mode is Performance while it plays.")));
    view.groups.push(switch("Hold notifications", "games-notifications", c.notifications, tr("They wait in the bell. Urgent ones still show.")));
    view.groups.push(switch("Pause desktop effects", "games-effects", c.effects, tr("Blur and animations, back when it ends.")));
    view.groups.push(switch("Golem waits", "games-wait", c.wait, tr("Updates wait while a game or a film fills the screen.")));
    // GAME MODE: the library of every store's games, on a workspace of its own.
    view.groups.push(Group { buttons: true, ..group_of(None, "games-open", vec![choice_of(tr("Open Game Mode"), false, "open")]) });
    if let Some((game, boosted)) = playing {
        let said = if *boosted {
            fill(tr("{game} has the screen, with the boost."), &[("game", game)])
        } else {
            fill(tr("{game} has the screen."), &[("game", game)])
        };
        view.groups.push(Group { centred: true, ..line_of(said) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boost_is_off_until_chosen_and_the_defaults_are_not_written() {
        let d = GameChoice::default();
        assert!(!d.boost && d.processor && d.notifications && d.effects && d.wait);
        let s: GolemSettings = serde_json::from_str("{}").expect("an empty file reads");
        assert_eq!(s.games, d);
        assert!(!serde_json::to_string(&s).expect("it writes").contains("games"));
        let s: GolemSettings = serde_json::from_str(r#"{"games":{"boost":true,"effects":false}}"#).expect("it reads");
        assert_eq!(s.games, GameChoice { boost: true, effects: false, ..d });
    }

    #[test]
    fn a_pick_sets_one_choice_and_a_stranger_key_none() {
        let mut c = GameChoice::default();
        assert!(c.set("games-boost", "fullscreen") && c.boost);
        assert!(c.set("games-boost", "never") && !c.boost);
        assert!(c.set("games-wait", "off") && !c.wait);
        assert!(c.set("games-processor", "off") && !c.processor);
        let before = c;
        assert!(!c.set("shots-dock", "off"));
        assert_eq!(c, before);
        assert!(is_key("games-effects") && !is_key("gamesx"));
    }

    #[test]
    fn the_page_says_the_game_on_the_screen() {
        let mut v = ControlView::default();
        view_of(&mut v, GameChoice::default(), None);
        let keys: Vec<&str> = v.groups.iter().map(|g| g.key).collect();
        assert_eq!(keys, ["games-boost", "", "games-processor", "games-notifications", "games-effects", "games-wait", "games-open"]);
        assert!(v.groups[0].choices[1].on, "Never is lit until the owner says otherwise");
        let mut v = ControlView::default();
        view_of(&mut v, GameChoice { boost: true, ..GameChoice::default() }, Some(&("Celeste".to_owned(), true)));
        assert!(v.groups[0].choices[0].on);
        let last = v.groups.last().and_then(|g| g.caption.clone()).unwrap_or_default();
        assert!(last.contains("Celeste") && last.contains("boost"), "{last}");
    }
}

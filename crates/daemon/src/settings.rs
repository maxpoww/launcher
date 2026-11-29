//! Golem's own settings — what the gear's pages set, and where they are kept.
//!
//! One store rather than a file per switch: the readout has eight pages and
//! they will fill up, and a settings file the user can read in one go is worth
//! more than a tidy separation nobody sees. Missing or unparsable reads as the
//! defaults, like every other store here (see [`crate::persist`]).

use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::hypr;
use crate::App;

/// Everything the gear's pages can set. Every field must have a `Default` that
/// means "as Golem ships" — a fresh machine and a deleted store are the same
/// thing, and neither should surprise anyone.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    /// Golem as a **floating** window manager instead of a tiling one
    /// (Max, 2026-09-13, page 1's first setting).
    pub(crate) floating: bool,
    /// Airplane mode: Wi-Fi and Bluetooth both off, by the owner's hand. Kept
    /// so the two pages can say why they are empty and put both back at once.
    pub(crate) airplane: bool,
    /// The hotspot this computer offers (the gear's Wi-Fi page). An empty name
    /// means the machine's own; the password is made up the first time the
    /// hotspot page is opened.
    pub(crate) hotspot_name: String,
    pub(crate) hotspot_pass: String,
    pub(crate) hotspot_5ghz: bool,
    /// Take files that paired Bluetooth devices send (into Downloads).
    pub(crate) bt_receive: bool,
    /// Bluetooth was OFF when airplane mode went on, so ending airplane mode
    /// leaves it off (the study "Bluetooth in Standard: round 2", R3).
    pub(crate) bt_off_before_airplane: bool,
    /// Bluetooth's "Always visible" (Max, 2026-11-29: "i want on BT control
    /// the always visible option"): other devices can find this computer at
    /// any time, not only for three minutes from the page's opening. A
    /// pairing from them is still always asked.
    pub(crate) bt_always_visible: bool,
    /// "Pause while switching" OFF (it is on unless turned off; Max,
    /// 2026-11-29: "pause the sound ~500ms so the switch cut doesn't lose
    /// audio… put an option on BT controls"): the dock's own output switches
    /// pause what plays and play it again on the new output (max-c1's
    /// `switch_pause.rs` reads this).
    pub(crate) switch_pause_off: bool,
    /// The low-battery saver is on unless the owner turned it off.
    pub(crate) battery_saver_off: bool,
    /// The owner's idle times, in seconds; `None` = the system's own,
    /// `Some(0)` = never.
    pub(crate) screen_off_secs: Option<u32>,
    pub(crate) sleep_secs: Option<u32>,
    /// …and after how long the screen LOCKS (the Lock screen page,
    /// 2026-11-06), the same way.
    pub(crate) lock_secs: Option<u32>,
    /// QUIET APPS (the Notifications page, 2026-11-06): the apps whose
    /// notifications never pop up — they wait in the bell, read. By the
    /// app's name as the notification carries it, folded (`notif::app_key`).
    pub(crate) notif_quiet: Vec<String>,
    /// QUIET HOURS (the Notifications page, 2026-11-06): between these two
    /// hours nothing pops up (the bell blinks, as under Do not disturb).
    /// `None` = the shipped 22 → 7.
    pub(crate) notif_quiet_hours: bool,
    pub(crate) notif_quiet_from: Option<u8>,
    pub(crate) notif_quiet_to: Option<u8>,
    /// Closing the lid does nothing.
    pub(crate) lid_nothing: bool,
    /// Apps (desktop ids) that are opened on the fast graphics card.
    pub(crate) gpu_fast: Vec<String>,
    /// The desktop's icons are put away (a click on bare wallpaper toggles
    /// it — Max, 2026-10-07); the files stay where they are.
    pub(crate) desktop_hidden: bool,
    /// How much bigger than its own size the top bar is drawn, and the
    /// desktop's icons than the dock's (Ctrl +/−, `zoom.rs`; 0 = never set = 1).
    pub(crate) bar_zoom: f32,
    pub(crate) desktop_zoom: f32,
    /// The same for a group open over the dock: its members than their
    /// own size.
    pub(crate) stack_zoom: f32,
    /// The same for FAST LAUNCH and the quick controls (their card and the
    /// box a setting opens in): one zoom for both.
    pub(crate) fast_zoom: f32,
    /// The same for the file manager's windows: their field (the things).
    pub(crate) files_zoom: f32,
    /// The same for EVERY right-click menu (Max, 2026-10-21: Ctrl +/−/0
    /// while one is open; `desktop_menu::scale`).
    pub(crate) menu_zoom: f32,
    /// …and their PANEL — the places down the side and the head — apart
    /// (Max, 2026-10-14: "when I'm hovering it I grow that").
    pub(crate) files_panel_zoom: f32,
    /// The file manager's windows show a folder as a LIST (name, size,
    /// date) and not as icons.
    pub(crate) files_list: bool,
    /// …and keep their sidebar PINNED open beside the files (Max,
    /// 2026-10-21) instead of opening it over them on hover.
    pub(crate) files_pinned: bool,
    /// …and are in KEYBOARD MODE (Max, 2026-10-22): plain letters are
    /// commands (W A S D walk, Q back, E open, Z undo, X C V, R rename).
    pub(crate) files_keys: bool,
    /// THE LAUNCHER PAGE (Max, 2026-10-20; `launcher_prefs.rs`). STAY AWAY:
    /// the dock is always off the screen and comes only when called —
    /// Super, or the pointer at its edge (no parking while nothing covers it).
    pub(crate) launcher_away: bool,
    /// The dock's moving icons stand still (Animated icons off).
    pub(crate) launcher_still: bool,
    /// The edge of the screen the dock stands on.
    pub(crate) launcher_side: crate::launcher_prefs::Side,
    /// How the Apps grid is ordered.
    pub(crate) launcher_arrange: crate::launcher_prefs::Arrange,
    /// The box shows no recents under an app alone in it (Recents off).
    pub(crate) launcher_recents_off: bool,
    /// The other monitors (by what they are known by, `Monitor::selector`)
    /// the launcher is NOT on; a monitor seen for the first time has it.
    pub(crate) launcher_screens_off: Vec<String>,
    /// THE DOCK'S SIZE PER SCREEN (Max, 2026-10-21: "I want a bigger dock
    /// on the TV, but then I come back to my laptop and the dock is huge"):
    /// the Ctrl +/− level picked on each screen, by `Monitor::selector`. A
    /// screen not in it has the main screen's (`ui_state.json`).
    pub(crate) dock_sizes: std::collections::BTreeMap<String, usize>,
}

impl Settings {
    /// Read the store, or the defaults.
    pub(crate) fn load() -> Self {
        crate::persist::read_json(&crate::persist::data_path("settings.json")).unwrap_or_default()
    }

    pub(crate) fn save(&self) {
        crate::persist::write_json(
            "settings",
            &crate::persist::data_path("settings.json"),
            self,
        );
    }
}

impl App {
    /// Whether Golem is currently a floating window manager.
    pub(crate) fn floating_mode(&self) -> bool {
        self.settings.floating
    }

    /// Flip between tiling and floating.
    pub(crate) fn toggle_floating_mode(&mut self) {
        self.set_floating_mode(!self.settings.floating);
    }

    /// Become a floating (or tiling) window manager: **the rule first, then the
    /// windows**.
    ///
    /// Order matters. The rule decides how the next window MAPS, so it is set
    /// before anything else moves; the sweep then brings the windows that are
    /// already open into the same world. Doing it the other way round leaves a
    /// gap in which an app launched mid-toggle arrives under the old regime.
    pub(crate) fn set_floating_mode(&mut self, on: bool) {
        if self.settings.floating == on {
            // Asked for the mode it is already in. Not a no-op: this is the
            // "make it SO" lever for a desk that drifted from the store — the
            // compositor forgets runtime rules, and windows that mapped in a
            // rule-less gap sit tiled under a floating store with nothing to
            // repair them (2026-09-15). Re-assert the rule and bring the
            // windows into line; the stage is left alone because there the
            // mode owns every window's geometry.
            hypr::set_float_rule(on);
            if !self.stage.is_on() {
                hypr::float_all(on);
                if !on {
                    self.schedule_solitary_pseudo();
                }
            }
            return;
        }
        self.settings.floating = on;
        self.settings.save();
        hypr::set_float_rule(on);
        hypr::float_all(on);
        // The solitary-pseudo rule is a TILING rule (a lone tile gets Golem's
        // proportions); with everything floating there are no tiles for it to
        // find, and when tiling comes back it should re-judge the desktop it
        // actually has. So the sweep is skipped while floating and run once on
        // the way back.
        if !on {
            self.schedule_solitary_pseudo();
        }
        // Remembered window places apply only while floating: on, off.
        self.reassert_place_rules();
        self.draw_options();
    }

    /// Re-tell the compositor about the mode. The rule lives in Hyprland, not
    /// on disk, so a compositor restart forgets it while the store still
    /// remembers — the same shape as the screen's remembered colour
    /// (`screen.rs`), and for the same reason: state the daemon owns has to be
    /// re-asserted, not assumed.
    ///
    /// The WINDOWS are left alone here: on a fresh compositor there are none
    /// worth sweeping, and on a daemon restart they are already as the user
    /// left them.
    pub(crate) fn reassert_floating_mode(&self) {
        if self.settings.floating {
            hypr::set_float_rule(true);
        }
    }

    /// A window just MAPPED. While Golem is a floating window manager it
    /// should have arrived floating under the rule — one that arrives tiled
    /// is proof the compositor lost the rule (config reloads forget runtime
    /// rules; a re-assertion can lose a socket race at session start). Put
    /// the rule back — rule first, as always — and float the window that
    /// slipped past it.
    ///
    /// Yes, that window arrives tiled and then jumps, exactly what the rule
    /// exists to prevent (`hypr::set_float_rule`). This is the fallback, not
    /// the design: the jump happens only in the failure case, where the
    /// alternative is a window that stays tiled forever.
    ///
    /// The stage is skipped — there the mode owns every window's geometry —
    /// and so is anything that arrived floating or fullscreen on its own.
    pub(crate) fn heal_floating_map(&self, addr: &str) {
        if !self.settings.floating || self.stage.is_on() {
            return;
        }
        let windows = hypr::layout_windows();
        let Some(w) = windows.iter().find(|w| w.address == addr) else {
            return;
        };
        if !matches!(w.mode, hypr::WindowMode::Tiled | hypr::WindowMode::Pseudo) {
            return;
        }
        warn!("floating mode: {addr} mapped tiled — the compositor lost the float rule; healing");
        hypr::set_float_rule(true);
        hypr::float_window(w);
    }
}

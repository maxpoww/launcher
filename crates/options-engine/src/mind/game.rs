//! IS A GAME ON THE SCREEN? (the build plan's B1, "Detection".)
//!
//! The boost and the quick menu are for a game that has the screen: "a
//! full-screen window that belongs to a game store's group, or has a known
//! game class, or whose program registered with GameMode". This is that
//! sentence as one pure function ([`game_on_screen`]) and the one fact it
//! needs read from the machine: which programs stand above a window's own
//! ([`ancestors_of`], from `/proc`, no program asked).
//!
//! Three ways a window is a game, any one is enough:
//!
//! - ITS CLASS is a game's own: a Steam game run through Proton is
//!   `steam_app_<id>`, gamescope's window is `gamescope`, an emulator names
//!   itself.
//! - A STORE STARTED IT: Steam (its `reaper`), Heroic, Lutris or their
//!   runners stand above its program. A native game's class is whatever its
//!   maker chose (`factorio`, `hl2_linux`), so the class cannot say.
//! - IT REGISTERED WITH GAMEMODE (it, or the program that started it: a
//!   Windows game's window belongs to a child of what registered).
//!
//! And two things that are NOT a game, whatever stands above them:
//!
//! - A window that is not full screen. A game in a window shares the screen
//!   with the desktop; nothing is taken from the desktop for it.
//! - THE STORE'S OWN WINDOW (Steam's library, Heroic, Lutris), even full
//!   screen: it is where games are chosen, and its helpers are started by
//!   the store as its games are.
//!
//! [`Activity::Gaming`](super::Activity) is the wider, softer word (a store
//! in a window is "gaming" for what the bar offers); this is the narrow one
//! that actions which change the machine may lean on.

use serde::Serialize;

/// Why a window is taken for a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum GameWhy {
    /// Its class is a game's own.
    Class,
    /// A game store started its program.
    Store,
    /// Its program, or the one that started it, registered with GameMode.
    GameMode,
}

/// What is known of the window with the focus.
#[derive(Debug, Clone, Copy)]
pub struct GameFacts<'a> {
    pub class: &'a str,
    pub pid: u32,
    pub fullscreen: bool,
    /// The programs above the window's own, nearest first: `(pid, name)`
    /// ([`ancestors_of`]).
    pub ancestors: &'a [(u32, String)],
    /// The programs registered with GameMode, by pid.
    pub gamemode: &'a [u32],
}

/// The stores' own windows, by class (lower case, matched whole or as the
/// last part of a reversed-domain name): never a game.
const STORE_WINDOWS: &[&str] = &["steam", "steamwebhelper", "heroic", "lutris", "bottles", "prismlauncher", "minecraft-launcher", "itch"];

/// Classes that are a game's own: matched as a beginning.
const GAME_CLASS_STARTS: &[&str] = &["steam_app_", "gamescope", "minecraft"];

/// Emulators, by a part of their class (lower case). (`dolphin-emu`, never
/// KDE's `dolphin`, the file manager.)
const EMULATORS: &[&str] = &[
    "retroarch", "dolphin-emu", "pcsx2", "rpcs3", "ppsspp", "duckstation", "melonds", "mgba", "cemu", "xemu", "ryujinx", "azahar", "flycast", "snes9x",
    "mednafen", "scummvm", "dosbox",
];

/// The programs a store starts its games through, by the beginning of their
/// name as the kernel keeps it (15 letters at most: `pressure-vessel`,
/// `steam-launch-wr`, `lutris-wrapper:`).
const STORE_PROGRAMS: &[&str] = &["reaper", "steam", "pressure-vessel", "pv-bwrap", "pv-adverb", "heroic", "legendary", "gogdl", "nile", "lutris", "umu-run", "umu-launcher"];

/// The class's own name: lower case, and for a reversed-domain class
/// (`com.heroicgameslauncher.hgl`, `net.lutris.Lutris`) every part of it.
fn is_store_window(class: &str) -> bool {
    let class = class.to_lowercase();
    STORE_WINDOWS.iter().any(|s| class == *s || class.split('.').any(|part| part == *s)) || class.contains("heroicgameslauncher")
}

fn is_game_class(class: &str) -> bool {
    let class = class.to_lowercase();
    GAME_CLASS_STARTS.iter().any(|s| class.starts_with(s)) || EMULATORS.iter().any(|e| class.contains(e))
}

fn is_store_program(name: &str) -> bool {
    let name = name.to_lowercase();
    STORE_PROGRAMS.iter().any(|s| name.starts_with(s))
}

/// Whether the window with the focus is a game that has the screen, and why.
pub fn game_on_screen(facts: &GameFacts) -> Option<GameWhy> {
    if !facts.fullscreen || is_store_window(facts.class) {
        return None;
    }
    if is_game_class(facts.class) {
        return Some(GameWhy::Class);
    }
    let registered = |pid: &u32| *pid != 0 && facts.gamemode.contains(pid);
    if registered(&facts.pid) || facts.ancestors.iter().any(|(pid, _)| registered(pid)) {
        return Some(GameWhy::GameMode);
    }
    if facts.ancestors.iter().any(|(_, name)| is_store_program(name)) {
        return Some(GameWhy::Store);
    }
    None
}

/// How far up the tree is looked: a game sits a handful of programs under
/// its store (wrappers, a container, wine); deeper than this is not asked.
const MAX_UP: usize = 24;

/// A program's name and its parent, from its `/proc/<pid>/stat` line:
/// `pid (name) state ppid …`. The name may hold spaces and brackets itself,
/// so it ends at the LAST closing bracket.
fn parse_stat(text: &str) -> Option<(String, u32)> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let name = text.get(open + 1..close)?.to_owned();
    let mut rest = text.get(close + 1..)?.split_whitespace();
    let _state = rest.next()?;
    let ppid = rest.next()?.parse().ok()?;
    Some((name, ppid))
}

/// The programs above `pid`, nearest first, as `stat` tells each one's name
/// and parent. Ends at the first program (pid 1 is not listed), at one that
/// cannot be read, at a pid seen before, or [`MAX_UP`] up.
fn ancestors_with(pid: u32, stat: impl Fn(u32) -> Option<(String, u32)>) -> Vec<(u32, String)> {
    let mut up = Vec::new();
    let Some((_, mut at)) = stat(pid) else { return up };
    while at > 1 && up.len() < MAX_UP && at != pid && !up.iter().any(|(seen, _)| *seen == at) {
        let Some((name, parent)) = stat(at) else { break };
        up.push((at, name));
        at = parent;
    }
    up
}

/// The programs above `pid` on this machine, nearest first: `(pid, name)`.
/// A handful of small reads from `/proc`; a program that ended meanwhile
/// just ends the list.
pub fn ancestors_of(pid: u32) -> Vec<(u32, String)> {
    if pid == 0 {
        return Vec::new();
    }
    ancestors_with(pid, |p| parse_stat(&std::fs::read_to_string(format!("/proc/{p}/stat")).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(names: &[&str]) -> Vec<(u32, String)> {
        names.iter().enumerate().map(|(i, n)| (900 - i as u32, (*n).to_owned())).collect()
    }

    fn why(class: &str, fullscreen: bool, ancestors: &[&str], gamemode: &[u32]) -> Option<GameWhy> {
        let ancestors = up(ancestors);
        game_on_screen(&GameFacts { class, pid: 1000, fullscreen, ancestors: &ancestors, gamemode })
    }

    #[test]
    fn a_game_has_the_screen_or_it_is_not_one() {
        assert_eq!(why("steam_app_1245620", true, &["reaper", "steam"], &[]), Some(GameWhy::Class));
        assert_eq!(why("steam_app_1245620", false, &["reaper", "steam"], &[]), None, "in a window it shares the screen");
        assert_eq!(why("gamescope", false, &[], &[1000]), None);
    }

    #[test]
    fn a_class_of_its_own_is_enough() {
        for class in ["steam_app_0", "gamescope", "org.libretro.RetroArch", "dolphin-emu", "PCSX2", "rpcs3", "Minecraft* 1.21.4", "org.DolphinEmu.dolphin-emu"] {
            assert_eq!(why(class, true, &["systemd"], &[]), Some(GameWhy::Class), "{class}");
        }
        // KDE's file manager is not the emulator; a film is not a game.
        for class in ["org.kde.dolphin", "dolphin", "mpv", "seam", "foot", "org.kde.kate"] {
            assert_eq!(why(class, true, &["systemd"], &[]), None, "{class}");
        }
    }

    /// A native game's class is its maker's choice: what started it says.
    #[test]
    fn what_a_store_started_is_a_game() {
        assert_eq!(why("factorio", true, &["sh", "reaper", "steam", "systemd"], &[]), Some(GameWhy::Store));
        assert_eq!(why("hl2_linux", true, &["pv-adverb", "pressure-vessel", "steam-launch-wr", "reaper", "steam"], &[]), Some(GameWhy::Store));
        assert_eq!(why("hollow_knight.x86_64", true, &["legendary", "heroic", "systemd"], &[]), Some(GameWhy::Store));
        assert_eq!(why("celeste", true, &["lutris-wrapper:", "systemd"], &[]), Some(GameWhy::Store));
        assert_eq!(why("explorer.exe", true, &["wineserver", "umu-run", "python3"], &[]), Some(GameWhy::Store));
        // The same window with nothing of a store above it is just a program.
        assert_eq!(why("factorio", true, &["bash", "foot", "systemd"], &[]), None);
    }

    /// Where games are chosen is not a game: the store's own windows, full
    /// screen or not, with the store itself standing above them.
    #[test]
    fn the_stores_own_window_is_not_a_game() {
        assert_eq!(why("steam", true, &["steam", "systemd"], &[]), None, "Steam's library, full screen");
        assert_eq!(why("steamwebhelper", true, &["steamwebhelper", "steam"], &[]), None);
        assert_eq!(why("heroic", true, &["heroic", "systemd"], &[]), None);
        assert_eq!(why("com.heroicgameslauncher.hgl", true, &["heroic"], &[]), None);
        assert_eq!(why("net.lutris.Lutris", true, &["lutris"], &[]), None);
        assert_eq!(why("org.prismlauncher.PrismLauncher", true, &[], &[1000]), None, "a launcher that registered is still a launcher");
        assert_eq!(why("minecraft-launcher", true, &[], &[]), None, "the launcher is not the game it starts");
        // …and a game whose class merely holds a store's name is a game.
        assert_eq!(why("steam_app_70", true, &[], &[]), Some(GameWhy::Class));
    }

    #[test]
    fn what_registered_with_gamemode_is_a_game() {
        assert_eq!(why("supertuxkart", true, &["systemd"], &[1000]), Some(GameWhy::GameMode), "the window's own program");
        // A Windows game: the window is a child's, the wrapper registered.
        assert_eq!(why("eldenring.exe", true, &["wine64-preloader", "gamemoderun"], &[899]), Some(GameWhy::GameMode));
        assert_eq!(why("supertuxkart", true, &["systemd"], &[4242]), None, "someone else's registration");
        // (A window with no program known is nobody's registration.)
        let none: Vec<(u32, String)> = Vec::new();
        assert_eq!(game_on_screen(&GameFacts { class: "x", pid: 0, fullscreen: true, ancestors: &none, gamemode: &[0] }), None);
    }

    #[test]
    fn a_stat_line_is_read_whatever_the_name_holds() {
        assert_eq!(parse_stat("4242 (bash) S 4000 4242 4242 0 -1"), Some(("bash".to_owned(), 4000)));
        // A name with spaces and brackets of its own.
        assert_eq!(parse_stat("77 (Web Content) R 12 77"), Some(("Web Content".to_owned(), 12)));
        assert_eq!(parse_stat("78 (a) b) (c) S 1 78"), Some(("a) b) (c".to_owned(), 1)));
        assert_eq!(parse_stat("lutris-wrapper: Celeste"), None);
        assert_eq!(parse_stat("5 (x) S notanumber"), None);
        assert_eq!(parse_stat(""), None);
    }

    #[test]
    fn the_programs_above_are_listed_nearest_first() {
        let table = |p: u32| match p {
            1000 => Some(("game".to_owned(), 900)),
            900 => Some(("reaper".to_owned(), 800)),
            800 => Some(("steam".to_owned(), 2)),
            2 => Some(("systemd".to_owned(), 1)),
            _ => None,
        };
        assert_eq!(ancestors_with(1000, table), [(900, "reaper".to_owned()), (800, "steam".to_owned()), (2, "systemd".to_owned())]);
        // One that ended meanwhile ends the list; an unknown program has none.
        assert_eq!(ancestors_with(1000, |p| (p == 1000).then(|| ("game".to_owned(), 900))), []);
        assert_eq!(ancestors_with(7, |_| None), []);
        // A loop (it cannot be, and a wrong table must not hang).
        let round = |p: u32| Some((format!("p{p}"), if p == 5 { 6 } else { 5 }));
        assert_eq!(ancestors_with(5, round).len(), 1);
        // Never deeper than the limit.
        assert_eq!(ancestors_with(10_000, |p| Some(("x".to_owned(), p - 1))).len(), MAX_UP);
    }

    /// On this machine: this very test has programs above it, and the first
    /// one is its parent.
    #[test]
    fn this_process_has_programs_above_it() {
        let me = std::process::id();
        let above = ancestors_of(me);
        assert!(!above.is_empty(), "a test is started by something");
        let parent = parse_stat(&std::fs::read_to_string(format!("/proc/{me}/stat")).expect("my own line")).expect("it reads").1;
        assert_eq!(above[0].0, parent);
        assert!(ancestors_of(0).is_empty());
    }
}

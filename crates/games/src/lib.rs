//! The games already on this computer, read from each store's own files.
//!
//! Game Mode shows one library whatever store a game came from. This crate
//! is its first brick: it reads what Steam, Heroic (Epic, GOG, Amazon) and
//! Lutris left on disk and hands back one list. It opens no window, starts
//! no process and never touches the network, so it stays unit-testable on
//! a headless machine; [`Launch::argv`] only says what a caller would run.
//!
//! Every file read here belongs to another program: it can change shape
//! with that program's next release, or be half written when we look. So
//! nothing here trusts a file. A reader gives back what it could read and
//! a note about what it could not, and one broken store never hides the
//! others.

mod desktop;
mod heroic;
mod lutris;
mod sha256;
mod shelf;
mod steam;
mod time;
mod vdf;

use std::cmp::Reverse;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where a game was bought, or who looks after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Store {
    Steam,
    /// Epic Games, through Heroic.
    Epic,
    /// GOG, through Heroic.
    Gog,
    /// Amazon Games, through Heroic.
    Amazon,
    Lutris,
    /// No store: a game or program its owner added to Heroic by hand.
    Sideload,
    /// No store either: a game APP, a `.desktop` entry of the Game
    /// category (an emulator, a game a package installed).
    App,
}

/// A game's pictures, each a file that was on disk when the library was
/// read: the stores' own caches, never an address to fetch. A store that
/// has not shown a game yet has usually not fetched its pictures either,
/// so any of these may be missing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Art {
    /// The tall box cover (Steam's 600 × 900 "library capsule").
    pub cover: Option<PathBuf>,
    /// The wide picture a store shows behind a game's page.
    pub hero: Option<PathBuf>,
    /// The game's name as artwork on a clear ground, to lay over the hero.
    pub logo: Option<PathBuf>,
    /// The small square icon.
    pub icon: Option<PathBuf>,
}

/// Which of Heroic's back ends a game belongs to. Heroic names a game by
/// this and the back end's own id for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HeroicRunner {
    /// Epic Games (the `legendary` tool).
    Legendary,
    /// GOG (the `gogdl` tool).
    Gog,
    /// Amazon Games (the `nile` tool).
    Nile,
    /// Added by hand; Heroic runs it as it is.
    Sideload,
}

impl HeroicRunner {
    /// The name Heroic itself uses, in its files and in its launch address.
    pub fn as_str(self) -> &'static str {
        match self {
            HeroicRunner::Legendary => "legendary",
            HeroicRunner::Gog => "gog",
            HeroicRunner::Nile => "nile",
            HeroicRunner::Sideload => "sideload",
        }
    }

    /// The store whose games this back end fetches.
    pub fn store(self) -> Store {
        match self {
            HeroicRunner::Legendary => Store::Epic,
            HeroicRunner::Gog => Store::Gog,
            HeroicRunner::Nile => Store::Amazon,
            HeroicRunner::Sideload => Store::Sideload,
        }
    }
}

/// How a game is started: through the program that installed it, which
/// knows its compatibility layer, its cloud saves and its play time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Launch {
    Steam {
        appid: u32,
        /// Found in the Flatpak Steam's folder: there is then no `steam`
        /// command, the game is started through `flatpak run`.
        flatpak: bool,
    },
    Heroic {
        runner: HeroicRunner,
        /// The back end's own id for the game (Heroic's `app_name`).
        app_name: String,
        /// Found in the Flatpak Heroic's folder (see [`Launch::Steam`]).
        flatpak: bool,
    },
    Lutris {
        /// The game's number in Lutris's database.
        id: i64,
        slug: String,
    },
    /// A game app: its `.desktop` entry's `Exec=`, field codes taken out.
    App {
        exec: String,
        /// `Terminal=true`: it wants a terminal round it.
        terminal: bool,
    },
}

const STEAM_FLATPAK: &str = "com.valvesoftware.Steam";
const HEROIC_FLATPAK: &str = "com.heroicgameslauncher.hgl";

impl Launch {
    /// The command a caller would run to start the game. This crate never
    /// runs it.
    ///
    /// Steam: the form its client writes into its own desktop shortcuts.
    /// When Steam is not running yet this starts it and its window shows
    /// before the game; a caller that wants only the game puts `-silent`
    /// before the address (it does nothing to a Steam that is already up).
    ///
    /// Heroic: the form of its own shortcuts. `--no-gui` starts it without
    /// a window and it leaves when the game ends. A Heroic that is already
    /// running shows its window all the same; a caller that minds adds
    /// `&gui=false` to the address (Heroic 2.22 and later).
    ///
    /// Lutris: by the game's number, which unlike its slug names one game.
    pub fn argv(&self) -> Vec<String> {
        match self {
            Launch::Steam { appid, flatpak } => {
                let address = format!("steam://rungameid/{appid}");
                command("steam", flatpak.then_some(STEAM_FLATPAK), vec![address])
            }
            Launch::Heroic {
                runner,
                app_name,
                flatpak,
            } => {
                let address = format!(
                    "heroic://launch?appName={}&runner={}",
                    query_value(app_name),
                    runner.as_str()
                );
                command(
                    "heroic",
                    flatpak.then_some(HEROIC_FLATPAK),
                    vec!["--no-gui".to_owned(), address],
                )
            }
            Launch::Lutris { id, .. } => {
                command("lutris", None, vec![format!("lutris:rungameid/{id}")])
            }
            // A command line, as its entry wrote it: a shell reads it.
            Launch::App { exec, .. } => vec!["sh".to_owned(), "-c".to_owned(), exec.clone()],
        }
    }
}

/// `program arguments…`, or the same handed to the program's Flatpak.
fn command(program: &str, flatpak: Option<&str>, arguments: Vec<String>) -> Vec<String> {
    let mut argv = match flatpak {
        Some(app) => vec!["flatpak".to_owned(), "run".to_owned(), app.to_owned()],
        None => vec![program.to_owned()],
    };
    argv.extend(arguments);
    argv
}

/// `text` as the value of an address's `?key=value`: every byte that could
/// end the value or mean something there is percent-encoded.
fn query_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// One game of the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    /// Stable and unique, to remember a game by between scans:
    /// `steam:1245620`, `heroic:legendary:<app name>`, `lutris:<id>`.
    pub key: String,
    pub title: String,
    pub store: Store,
    /// Ready to play. `false`: owned but not on this computer, or still
    /// being fetched.
    pub installed: bool,
    /// When it was last played, in seconds since 1970; `None`: never, or
    /// the store does not say.
    pub last_played: Option<u64>,
    /// All the time it was played, as far as the store counted it.
    pub playtime_minutes: Option<u64>,
    pub art: Art,
    pub launch: Launch,
    /// What the game's window is called, where that is known. For Steam it
    /// is `steam_app_<appid>`, the class Proton gives a Windows game's
    /// window; a native Linux game names its own window and will not match.
    pub window_class: Option<String>,
}

/// One place a store's program may keep its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub path: PathBuf,
    /// It is the Flatpak's folder: its games start through `flatpak run`.
    pub flatpak: bool,
}

impl Install {
    /// The folder of a program installed the system's way.
    pub fn native(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            flatpak: false,
        }
    }

    /// The folder of a program installed as a Flatpak.
    pub fn flatpak(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            flatpak: true,
        }
    }
}

/// Where to look. [`Roots::for_home`] gives a person's real folders; tests
/// point it at a made-up home. A folder that is not there is not a problem:
/// that store is simply not in use. The default looks nowhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roots {
    /// Steam's folders, the preferred first. Several are often one folder
    /// under two names; each real folder is read once.
    pub steam: Vec<Install>,
    /// Heroic's configuration folders.
    pub heroic: Vec<Install>,
    /// A file holding what [`lutris_list_command`] last printed. Lutris
    /// keeps its games in a database this crate does not open, and reading
    /// the library must not start a process, so the caller runs that
    /// command when it sees fit and saves the output here. `None`, or no
    /// such file: no Lutris games.
    pub lutris_json: Option<PathBuf>,
    /// The folders where Lutris keeps `coverart/`, the current one first.
    pub lutris_media: Vec<PathBuf>,
    /// The folders where Lutris puts each game's icon (`lutris_<slug>.png`).
    pub lutris_icons: Vec<PathBuf>,
    /// The folders of `.desktop` entries whose Game-category apps join the
    /// library, the first winning for an id (`$XDG_DATA_HOME/applications`
    /// first, then each of `$XDG_DATA_DIRS`').
    pub applications: Vec<PathBuf>,
    /// Where an app's named icon is looked for: data folders, each one's
    /// `icons/hicolor/<size>/apps` and `pixmaps`.
    pub icon_data: Vec<PathBuf>,
}

impl Roots {
    /// The usual places under a home folder. The `XDG_*` variables are not
    /// read: someone who moved their folders sets these fields instead.
    pub fn for_home(home: &Path) -> Self {
        let steam_flatpak = home.join(".var/app").join(STEAM_FLATPAK);
        Self {
            steam: vec![
                Install::native(home.join(".local/share/Steam")),
                Install::native(home.join(".steam/steam")),
                Install::native(home.join(".steam/root")),
                Install::flatpak(steam_flatpak.join(".local/share/Steam")),
                // Where the Flatpak kept its data before its wrapper moved
                // it; on a migrated install it is a link to the one above.
                Install::flatpak(steam_flatpak.join("data/Steam")),
            ],
            heroic: vec![
                Install::native(home.join(".config/heroic")),
                Install::flatpak(
                    home.join(".var/app")
                        .join(HEROIC_FLATPAK)
                        .join("config/heroic"),
                ),
            ],
            lutris_json: Some(home.join(".cache/waverunner/lutris-games.json")),
            lutris_media: vec![home.join(".local/share/lutris"), home.join(".cache/lutris")],
            lutris_icons: vec![home.join(".local/share/icons/hicolor/128x128/apps")],
            applications: vec![home.join(".local/share/applications")],
            icon_data: vec![home.join(".local/share")],
        }
    }
}

/// Everything found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    /// The most recently played first, then by title whatever its case;
    /// games never played come after those that were.
    pub games: Vec<Game>,
    /// Problems worth a line in the log: a file that could not be read or
    /// was not what it should be. Each begins with its store's name.
    pub notes: Vec<String>,
}

/// What one store's reader brings back.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) games: Vec<Game>,
    pub(crate) notes: Vec<String>,
}

/// Read every store. It never fails as a whole and never panics: a store
/// that is not installed gives nothing, a file that cannot be read gives a
/// note and whatever else could be read.
///
/// It reads a few hundred small files and a few large ones; call it off
/// the event loop.
pub fn scan(roots: &Roots) -> Library {
    // (The stores first: a store's shortcut to one of its games carries
    // that game's key, and the first entry of a key is the one kept.)
    let readers: [(&str, &dyn Fn() -> Found); 4] = [
        ("Steam", &|| steam::scan(&roots.steam)),
        ("Heroic", &|| heroic::scan(&roots.heroic)),
        ("Lutris", &|| lutris::scan(roots)),
        ("Apps", &|| {
            desktop::scan(&roots.applications, &roots.icon_data)
        }),
    ];
    let mut library = Library::default();
    for (store, read) in readers {
        let found = guarded(store, read);
        library.games.extend(found.games);
        library.notes.extend(found.notes);
    }
    settle(&mut library.games);
    library
}

/// Run one store's reader so that a bug in it costs that store's games and
/// nothing else. The readers are written not to panic on any file; this is
/// what keeps the promise if one of them is wrong about that.
fn guarded(store: &str, read: &dyn Fn() -> Found) -> Found {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or_else(|_| Found {
        games: Vec::new(),
        notes: vec![format!(
            "{store}: its reader stopped on a bug; its games are left out"
        )],
    })
}

pub use shelf::{merge_played, shelves, Shelf, ShelfKind, CONTINUE_MAX};

/// Put `games` in the library's order (see [`Library::games`]) with one
/// entry a key: after a caller changed what they say (a time it played them).
pub fn order(games: &mut Vec<Game>) {
    settle(games);
}

/// One entry a game, in the library's order. A game seen twice (the same
/// store read through two folders) keeps its first entry.
fn settle(games: &mut Vec<Game>) {
    let mut seen = HashSet::new();
    games.retain(|game| seen.insert(game.key.clone()));
    games.sort_by_cached_key(|game| {
        (
            Reverse(game.last_played),
            game.title.to_lowercase(),
            game.key.clone(),
        )
    });
}

/// The command whose output [`lutris_from_json`] reads (and
/// [`Roots::lutris_json`] holds): every game Lutris has installed, as JSON.
/// Without `--installed` Lutris lists what it merely knows of too, and its
/// JSON does not tell the two apart.
pub fn lutris_list_command() -> Vec<String> {
    ["lutris", "--list-games", "--installed", "--json"]
        .map(String::from)
        .to_vec()
}

/// The games in what [`lutris_list_command`] printed, in the library's
/// order. Every game listed counts as installed. Text that is not that
/// list gives no games; what was wrong goes to the log ([`scan`] puts it
/// in [`Library::notes`] instead).
pub fn lutris_from_json(text: &str, roots: &Roots) -> Vec<Game> {
    let mut found = lutris::parse(text, roots);
    for note in &found.notes {
        tracing::warn!("{note}");
    }
    settle(&mut found.games);
    found.games
}

/// Larger than any file these stores write (a big `localconfig.vdf` or
/// library cache is a few megabytes). A file past it is not read: the
/// library must not be made to swallow whatever a path happens to hold.
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// The text of a file: `Ok(None)` when there is no such file (never a
/// problem here), `Err` with a line for the notes when it is there and
/// cannot be read. Bytes that are not UTF-8 are replaced, not refused.
pub(crate) fn read_text(path: &Path) -> Result<Option<String>, String> {
    let problem = |what: &dyn std::fmt::Display| format!("{}: {what}", path.display());
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(problem(&e)),
    };
    // Opening a pipe or a device could wait for ever.
    if !meta.is_file() {
        return Err(problem(&"not a file"));
    }
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes));
    match read {
        Err(e) => Err(problem(&e)),
        Ok(_) if bytes.len() as u64 > MAX_FILE_BYTES => Err(problem(&"too large to be read")),
        Ok(_) => Ok(Some(
            String::from_utf8_lossy(&bytes)
                .trim_start_matches('\u{feff}')
                .to_owned(),
        )),
    }
}

/// A JSON file's value, by the same rules as [`read_text`].
pub(crate) fn read_json(path: &Path) -> Result<Option<serde_json::Value>, String> {
    let Some(text) = read_text(path)? else {
        return Ok(None);
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| format!("{}: not JSON ({e})", path.display()))
}

/// A count from JSON as a whole number: a fraction is cut down, and what
/// is no count at all (text, a negative number) is `None`.
pub(crate) fn whole(value: &serde_json::Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        value
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .map(|n| n as u64)
    })
}

/// `path` when a file is there.
pub(crate) fn existing_file(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}

/// Whether `name`, a word from a store's file, is safe to put after a
/// folder: one plain name, not a way out of that folder.
pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

/// The folders among `candidates` that are really there, each once and
/// under its real path. Candidates are often one folder under two names
/// (`~/.steam/steam` is a link into `~/.local/share/Steam`); reading it
/// twice would cost twice the time and list every problem twice.
pub(crate) fn real_installs(candidates: &[Install]) -> Vec<Install> {
    let mut real: Vec<Install> = Vec::new();
    for candidate in candidates {
        let Ok(path) = std::fs::canonicalize(&candidate.path) else {
            continue;
        };
        if path.is_dir() && !real.iter().any(|known| known.path == path) {
            real.push(Install {
                path,
                flatpak: candidate.flatpak,
            });
        }
    }
    real
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(key: &str, title: &str, last_played: Option<u64>) -> Game {
        Game {
            key: key.to_owned(),
            title: title.to_owned(),
            store: Store::Steam,
            installed: true,
            last_played,
            playtime_minutes: None,
            art: Art::default(),
            launch: Launch::Steam {
                appid: 1,
                flatpak: false,
            },
            window_class: None,
        }
    }

    #[test]
    fn says_what_to_run_for_each_store() {
        let steam = Launch::Steam {
            appid: 1_245_620,
            flatpak: false,
        };
        assert_eq!(steam.argv(), ["steam", "steam://rungameid/1245620"]);
        let steam = Launch::Steam {
            appid: 620,
            flatpak: true,
        };
        assert_eq!(
            steam.argv(),
            [
                "flatpak",
                "run",
                "com.valvesoftware.Steam",
                "steam://rungameid/620"
            ]
        );

        let epic = Launch::Heroic {
            runner: HeroicRunner::Legendary,
            app_name: "Quail".to_owned(),
            flatpak: false,
        };
        assert_eq!(
            epic.argv(),
            [
                "heroic",
                "--no-gui",
                "heroic://launch?appName=Quail&runner=legendary"
            ]
        );
        let amazon = Launch::Heroic {
            runner: HeroicRunner::Nile,
            app_name: "amzn1.adg.product.0b1c2d3e-4f5a".to_owned(),
            flatpak: true,
        };
        assert_eq!(
            amazon.argv(),
            [
                "flatpak",
                "run",
                "com.heroicgameslauncher.hgl",
                "--no-gui",
                "heroic://launch?appName=amzn1.adg.product.0b1c2d3e-4f5a&runner=nile"
            ]
        );
        // A name with characters of the address's own cannot bend the address.
        let odd = Launch::Heroic {
            runner: HeroicRunner::Sideload,
            app_name: "a b&runner=gog#é".to_owned(),
            flatpak: false,
        };
        assert_eq!(
            odd.argv()[2],
            "heroic://launch?appName=a%20b%26runner%3Dgog%23%C3%A9&runner=sideload"
        );

        let lutris = Launch::Lutris {
            id: 42,
            slug: "hollow-knight".to_owned(),
        };
        assert_eq!(lutris.argv(), ["lutris", "lutris:rungameid/42"]);
        assert_eq!(
            lutris_list_command(),
            ["lutris", "--list-games", "--installed", "--json"]
        );
    }

    #[test]
    fn orders_by_last_played_then_title_and_keeps_one_entry_a_game() {
        let mut games = vec![
            game("k:zeta", "zeta", None),
            game("k:old", "Old", Some(100)),
            game("k:alpha", "Alpha", None),
            game("k:new", "New", Some(900)),
            game("k:beta", "beta", None),
            game("k:tie-b", "Tie", Some(500)),
            game("k:tie-a", "tie", Some(500)),
            game("k:new", "New again, from a second folder", Some(1)),
        ];
        settle(&mut games);
        let keys: Vec<&str> = games.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(
            keys,
            ["k:new", "k:tie-a", "k:tie-b", "k:old", "k:alpha", "k:beta", "k:zeta"]
        );
        assert_eq!(
            games[0].title, "New",
            "the first entry of a game is the one kept"
        );
    }

    #[test]
    fn a_reader_that_panics_costs_only_its_own_store() {
        let found = guarded("Steam", &|| {
            panic!("a bug in the reader (this panic is the test's own)")
        });
        assert!(found.games.is_empty());
        assert_eq!(
            found.notes,
            ["Steam: its reader stopped on a bug; its games are left out"]
        );
        let found = guarded("Steam", &|| Found {
            games: vec![game("k:a", "A", None)],
            notes: Vec::new(),
        });
        assert_eq!(found.games.len(), 1);
    }

    #[test]
    fn nothing_to_look_at_is_an_empty_library() {
        assert_eq!(scan(&Roots::default()), Library::default());
        let nowhere = Roots::for_home(Path::new("/nonexistent/home/of/nobody"));
        assert_eq!(scan(&nowhere), Library::default());
        assert!(lutris_from_json("[]", &nowhere).is_empty());
    }

    #[test]
    fn only_plain_names_are_put_after_a_folder() {
        assert!(plain_name("Portal 2"));
        assert!(plain_name("amzn1.adg.product.0b1c"));
        for name in ["", ".", "..", "../etc", "a/b", "/etc/passwd", "a\0b"] {
            assert!(!plain_name(name), "{name:?}");
        }
    }
}

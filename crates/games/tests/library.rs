//! The library read from a made-up home folder that holds each store's
//! files as the store writes them (`tests/fixtures/home`), and from files
//! broken on purpose.
//!
//! The fixture: a Steam with two libraries (and a third on a drive that is
//! not there), three tools among its apps, an app still being fetched, two
//! people in `userdata`, pictures in each layout the cache has had; a
//! Heroic with an installed Epic game and its add-on, a GOG game owned and
//! not installed, an installed Amazon game and a game added by hand; and
//! what Lutris prints for three games, one of them Steam's.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use waverunner_games::{scan, Art, Game, Install, Launch, Library, Roots, Store};

const AMAZON_ID: &str = "amzn1.adg.product.0b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";

/// The names Heroic gave the fixture's pictures in its image cache: the
/// SHA-256 of each address it asked for, worked out with coreutils'
/// `sha256sum` when the fixture was made.
const EPIC_COVER: &str = "94d1b9ac0d65ad0b541b62045caa13c2cd672b8e86f809200c9ac5ec8f9c9edd";
const EPIC_HERO: &str = "9cf8cafa09f5c285a6cdbbea6236fb5e207cd432e62ee27413ea3ce201161e63";
const EPIC_LOGO: &str = "95df8dca6ab510f78dbe9e796bec354bd4a0677e6c22f7c6ce9d14af4fd02a14";
const GOG_HERO: &str = "94632386fd98d68b255c676683777dabc2e0f9de67aeb0e961642ae3c0816214";
const AMAZON_LOGO: &str = "e4f5da13c0750133eefe57021837be56dbad41d6de6d5fa382a2ba6659e765f5";

/// A home folder for one test, removed when the test ends.
struct Home {
    path: PathBuf,
}

impl Home {
    /// An empty one.
    fn empty(test: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("waverunner-games-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("a folder for the test");
        // The library gives real paths back; the tests compare with them.
        Self {
            path: fs::canonicalize(&path).expect("the folder's real path"),
        }
    }

    /// A copy of the fixture. The stores write whole paths into their
    /// files; the fixture's say `@HOME@`, which is put right here.
    fn fixture(test: &str) -> Self {
        let home = Self::empty(test);
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/home");
        copy_tree(&source, &home.path, &home.path.to_string_lossy());
        home
    }

    fn at(&self, relative: &str) -> PathBuf {
        self.path.join(relative)
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.at(relative);
        fs::create_dir_all(path.parent().expect("a folder to write in"))
            .expect("the file's folder");
        fs::write(path, text).expect("the file written");
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.at(relative)).expect("a file of the fixture")
    }

    fn scan(&self) -> Library {
        scan(&Roots::for_home(&self.path))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn copy_tree(from: &Path, to: &Path, home: &str) {
    fs::create_dir_all(to).expect("a folder of the copy");
    for entry in fs::read_dir(from).expect("a folder of the fixture") {
        let entry = entry.expect("an entry of the fixture");
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if source.is_dir() {
            copy_tree(&source, &target, home);
        } else if matches!(
            source.extension().and_then(|ext| ext.to_str()),
            Some("vdf" | "acf" | "json")
        ) {
            let text = fs::read_to_string(&source).expect("a text file of the fixture");
            fs::write(&target, text.replace("@HOME@", home)).expect("the copy written");
        } else {
            fs::copy(&source, &target).expect("the copy made");
        }
    }
}

/// Say when a file was last written.
fn written_at(path: &Path, seconds: u64) {
    let file = fs::File::options()
        .write(true)
        .open(path)
        .expect("the file opened");
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .expect("its time set");
}

fn keys(library: &Library) -> Vec<&str> {
    library.games.iter().map(|game| game.key.as_str()).collect()
}

fn game<'a>(library: &'a Library, key: &str) -> &'a Game {
    library
        .games
        .iter()
        .find(|game| game.key == key)
        .unwrap_or_else(|| panic!("no {key} in {:?}", keys(library)))
}

fn played(game: &Game) -> (Option<u64>, Option<u64>) {
    (game.last_played, game.playtime_minutes)
}

/// The notes that speak of `what`.
fn notes_about<'a>(library: &'a Library, what: &str) -> Vec<&'a str> {
    library
        .notes
        .iter()
        .map(String::as_str)
        .filter(|note| note.contains(what))
        .collect()
}

#[test]
fn one_library_from_every_store() {
    let home = Home::fixture("every-store");
    // Steam's folder under its second usual name: one folder, read once.
    fs::create_dir_all(home.at(".steam")).expect("the folder of the link");
    std::os::unix::fs::symlink(home.at(".local/share/Steam"), home.at(".steam/steam"))
        .expect("the link");

    let library = home.scan();

    // The most recently played first; then those never played, by title.
    let amazon_key = format!("heroic:nile:{AMAZON_ID}");
    assert_eq!(
        keys(&library),
        [
            "heroic:legendary:Quail",                 // 2025-03-10
            "steam:1245620",                          // 2024-11-07
            "lutris:3",                               // 2024-05-01
            amazon_key.as_str(),                      // 2023-01-15
            "steam:620",                              // 2022-04-15
            "lutris:7",                               // Battle.net
            "heroic:sideload:kQxZ3pA9wLmN2rT5vB8cYd", // Celeste (itch)
            "steam:1091500",                          // Cyberpunk 2077
            "heroic:gog:1207664643",                  // The Witcher 3: Wild Hunt
        ]
    );
    // Left out: Proton, the redistributables and a tool known only by its
    // tool manifest; Epic's add-on and GOG's shared files; and the Steam
    // game Lutris lists as its own.

    // One thing was wrong, and only that is said — once, though Steam's
    // folder was reached by two names.
    assert_eq!(library.notes.len(), 1, "{:?}", library.notes);
    assert!(
        library.notes[0].starts_with("Steam: the library folder "),
        "{:?}",
        library.notes
    );
    assert!(
        library.notes[0].contains("mnt/unplugged/SteamLibrary"),
        "{:?}",
        library.notes
    );

    // The library can be kept and read back as it was (a cache between
    // two starts, a message to another process).
    let kept = serde_json::to_string(&library).expect("the library as JSON");
    assert_eq!(
        serde_json::from_str::<Library>(&kept).expect("the library read back"),
        library
    );

    // Steam, from the main library, its pictures in a folder of the app's.
    let cache = home.at(".local/share/Steam/appcache/librarycache");
    assert_eq!(
        game(&library, "steam:1245620"),
        &Game {
            key: "steam:1245620".to_owned(),
            title: "ELDEN RING".to_owned(),
            store: Store::Steam,
            installed: true,
            // The figures of the person who signed in last, not the other's
            // and not the manifest's.
            last_played: Some(1_731_000_000),
            playtime_minutes: Some(4321),
            art: Art {
                cover: Some(cache.join("1245620/library_600x900.jpg")),
                hero: Some(cache.join("1245620/library_hero.jpg")),
                logo: Some(cache.join("1245620/logo.png")),
                icon: Some(cache.join("1245620/0123456789abcdef0123456789abcdef01234567.jpg")),
            },
            launch: Launch::Steam {
                appid: 1_245_620,
                flatpak: false
            },
            window_class: Some("steam_app_1245620".to_owned()),
        }
    );

    // Steam, from the second library, its pictures as flat files.
    let portal = game(&library, "steam:620");
    assert_eq!(portal.title, "Portal 2");
    assert!(
        portal.installed,
        "an update waiting does not make a game less installed"
    );
    assert_eq!(played(portal), (Some(1_650_000_000), Some(600)));
    assert_eq!(
        portal.art,
        Art {
            cover: Some(cache.join("620_library_600x900.jpg")),
            hero: Some(cache.join("620_library_hero.jpg")),
            logo: Some(cache.join("620_logo.png")),
            icon: Some(cache.join("620_icon.jpg")),
        }
    );
    assert_eq!(portal.launch.argv(), ["steam", "steam://rungameid/620"]);

    // Steam, still being fetched; its cover in a folder named by a hash.
    let cyberpunk = game(&library, "steam:1091500");
    assert_eq!(cyberpunk.title, "Cyberpunk 2077");
    assert!(!cyberpunk.installed);
    assert_eq!(
        played(cyberpunk),
        (None, None),
        "another person's play time is not this one's"
    );
    assert_eq!(
        cyberpunk.art,
        Art {
            cover: Some(
                cache.join("1091500/89abcdef0123456789abcdef0123456789abcdef/library_capsule.jpg")
            ),
            icon: Some(cache.join("1091500/fedcba9876543210fedcba9876543210fedcba98.jpg")),
            ..Art::default()
        }
    );

    // Epic: installed by legendary's own list, its pictures in Heroic's
    // cache under the digest of the address Heroic asked for.
    let heroic = home.at(".config/heroic");
    let pictures = heroic.join("images-cache");
    let epic = game(&library, "heroic:legendary:Quail");
    assert_eq!(
        (epic.title.as_str(), epic.store, epic.installed),
        ("Subnautica", Store::Epic, true)
    );
    assert_eq!(played(epic), (Some(1_741_631_400), Some(754)));
    assert_eq!(
        epic.art,
        Art {
            cover: Some(pictures.join(EPIC_COVER)),
            hero: Some(pictures.join(EPIC_HERO)),
            logo: Some(pictures.join(EPIC_LOGO)),
            icon: None,
        }
    );
    assert_eq!(
        epic.launch.argv(),
        [
            "heroic",
            "--no-gui",
            "heroic://launch?appName=Quail&runner=legendary"
        ]
    );
    assert_eq!(epic.window_class, None);

    // GOG: owned, not installed, never played.
    let witcher = game(&library, "heroic:gog:1207664643");
    assert_eq!(
        (witcher.title.as_str(), witcher.store, witcher.installed),
        ("The Witcher 3: Wild Hunt", Store::Gog, false)
    );
    assert_eq!(played(witcher), (None, None));
    assert_eq!(
        witcher.art,
        Art {
            hero: Some(pictures.join(GOG_HERO)),
            icon: Some(heroic.join("icons/1207664643.png")),
            ..Art::default()
        }
    );

    // Amazon: its play record nested by the dots of its id.
    let vegas = game(&library, &amazon_key);
    assert_eq!(
        (vegas.title.as_str(), vegas.store, vegas.installed),
        ("Fallout: New Vegas", Store::Amazon, true)
    );
    assert_eq!(played(vegas), (Some(1_673_773_200), Some(61)));
    assert_eq!(
        vegas.art,
        Art {
            cover: Some(heroic.join("icons").join(format!("{AMAZON_ID}.jpg"))),
            logo: Some(pictures.join(AMAZON_LOGO)),
            ..Art::default()
        }
    );
    assert_eq!(
        vegas.launch.argv(),
        [
            "heroic".to_owned(),
            "--no-gui".to_owned(),
            format!("heroic://launch?appName={AMAZON_ID}&runner=nile")
        ]
    );

    // Added to Heroic by hand, with pictures picked from disk.
    let celeste = game(&library, "heroic:sideload:kQxZ3pA9wLmN2rT5vB8cYd");
    assert_eq!(
        (celeste.title.as_str(), celeste.store, celeste.installed),
        ("Celeste (itch)", Store::Sideload, true)
    );
    assert_eq!(
        celeste.art,
        Art {
            cover: Some(home.at("Pictures/celeste.png")),
            hero: Some(home.at("Pictures/celeste-wide.png")),
            ..Art::default()
        }
    );

    // Lutris: the cover its list names, and one where an older Lutris
    // kept them.
    let knight = game(&library, "lutris:3");
    assert_eq!(
        (knight.title.as_str(), knight.store, knight.installed),
        ("Hollow Knight", Store::Lutris, true)
    );
    assert_eq!(knight.playtime_minutes, Some(1590));
    // Lutris prints local time: within a day of the same clock in UTC.
    assert!(
        knight
            .last_played
            .is_some_and(|at| at.abs_diff(1_714_594_530) <= 86_400),
        "{:?}",
        knight.last_played
    );
    assert_eq!(
        knight.art,
        Art {
            cover: Some(home.at(".local/share/lutris/coverart/hollow-knight.jpg")),
            icon: Some(home.at(".local/share/icons/hicolor/128x128/apps/lutris_hollow-knight.png")),
            ..Art::default()
        }
    );
    assert_eq!(
        knight.launch,
        Launch::Lutris {
            id: 3,
            slug: "hollow-knight".to_owned()
        }
    );
    assert_eq!(knight.launch.argv(), ["lutris", "lutris:rungameid/3"]);
    let launcher = game(&library, "lutris:7");
    assert_eq!(
        launcher.art.cover,
        Some(home.at(".cache/lutris/coverart/battle-net.jpg"))
    );
    assert_eq!(played(launcher), (None, None));
}

#[test]
fn games_found_in_a_flatpaks_folder_start_through_flatpak() {
    let home = Home::fixture("flatpak");
    let roots = Roots {
        steam: vec![Install::flatpak(home.at(".local/share/Steam"))],
        heroic: vec![
            Install::native(home.at("nowhere")),
            Install::flatpak(home.at(".config/heroic")),
        ],
        ..Roots::default()
    };
    let library = scan(&roots);
    assert_eq!(
        library.games.len(),
        7,
        "Steam's three and Heroic's four, no Lutris: {:?}",
        keys(&library)
    );
    assert_eq!(
        game(&library, "steam:620").launch.argv(),
        [
            "flatpak",
            "run",
            "com.valvesoftware.Steam",
            "steam://rungameid/620"
        ]
    );
    assert_eq!(
        game(&library, "heroic:gog:1207664643").launch.argv(),
        [
            "flatpak",
            "run",
            "com.heroicgameslauncher.hgl",
            "--no-gui",
            "heroic://launch?appName=1207664643&runner=gog"
        ]
    );
    for game in &library.games {
        let flatpak = match &game.launch {
            Launch::Steam { flatpak, .. } | Launch::Heroic { flatpak, .. } => *flatpak,
            Launch::Lutris { .. } | Launch::App { .. } => false,
        };
        assert!(flatpak, "{}", game.key);
    }
}

#[test]
fn of_two_people_the_one_who_used_steam_last_counts() {
    let home = Home::fixture("two-people");
    let steam = ".local/share/Steam";
    let first = format!("{steam}/userdata/1001/config/localconfig.vdf");
    let second = format!("{steam}/userdata/2002/config/localconfig.vdf");

    // As the fixture stands, Steam's own list of logins says who: the
    // account it marks, though the other's login carries the later time.
    assert_eq!(
        played(game(&home.scan(), "steam:1245620")),
        (Some(1_731_000_000), Some(4321))
    );

    // With no word from that list, the file written last is the one.
    fs::remove_file(home.at(&format!("{steam}/config/loginusers.vdf"))).expect("the list removed");
    written_at(&home.at(&first), 1_700_000_500);
    written_at(&home.at(&second), 1_700_000_100);
    let library = home.scan();
    assert_eq!(
        played(game(&library, "steam:1245620")),
        (Some(1_600_000_000), Some(10))
    );
    assert_eq!(
        played(game(&library, "steam:1091500")),
        (Some(1_610_000_000), Some(99))
    );
    // Not played by this person: the machine's own record of the last run.
    assert_eq!(
        played(game(&library, "steam:620")),
        (Some(1_640_000_000), None)
    );

    written_at(&home.at(&second), 1_700_000_900);
    assert_eq!(
        played(game(&home.scan(), "steam:1245620")),
        (Some(1_731_000_000), Some(4321))
    );

    // One person only: theirs, whatever the times.
    fs::remove_dir_all(home.at(&format!("{steam}/userdata/2002"))).expect("the folder removed");
    assert_eq!(
        played(game(&home.scan(), "steam:1245620")),
        (Some(1_600_000_000), Some(10))
    );
    assert!(
        home.scan()
            .notes
            .iter()
            .all(|note| note.contains("unplugged")),
        "{:?}",
        home.scan().notes
    );
}

#[test]
fn broken_steam_files_cost_only_what_they_held() {
    let home = Home::fixture("broken-steam");
    let apps = ".local/share/Steam/steamapps";

    // A manifest cut short inside a string, as a file caught half written:
    // the app is still there; what came after the cut is not known.
    let elden = format!("{apps}/appmanifest_1245620.acf");
    let whole = home.read(&elden);
    let cut = whole
        .find("\"installdir\"")
        .expect("the manifest names its folder")
        + 20;
    home.write(&elden, &whole[..cut]);

    // A play record with braces too many in its middle: what stands
    // before them is read, what comes after has lost its place.
    let config = ".local/share/Steam/userdata/2002/config/localconfig.vdf";
    let record = home.read(config);
    let options = record
        .find("\"LaunchOptions\"")
        .expect("the last line of the app's record");
    let after = options + record[options..].find('\n').expect("the end of that line") + 1;
    home.write(
        config,
        &format!(
            "{}{}{}",
            &record[..after],
            "}\n".repeat(7),
            &record[after..]
        ),
    );

    // The list of logins with a brace too few at its end.
    let logins = ".local/share/Steam/config/loginusers.vdf";
    let list = home.read(logins);
    home.write(logins, list.trim_end().trim_end_matches('}'));

    // Files that are no manifests under a manifest's name.
    home.write(
        &format!("{apps}/appmanifest_777.acf"),
        "}}}} not what it says {{{{ \"",
    );
    home.write(
        &format!("{apps}/appmanifest_888.acf"),
        "\"AppState\"\n{\n\t\"appid\"\t\t\"888\"\n\t\"StateFlags\"\t\t\"4\"\n}\n",
    );
    home.write(&format!("{apps}/appmanifest_999.acf"), "");
    fs::create_dir_all(home.at(&format!("{apps}/appmanifest_555.acf")))
        .expect("a folder under a file's name");

    let library = home.scan();

    // Every game is still listed, the other stores' untouched.
    assert_eq!(library.games.len(), 9, "{:?}", keys(&library));
    let elden = game(&library, "steam:1245620");
    assert_eq!(elden.title, "ELDEN RING");
    assert!(elden.installed, "the flags came before the cut");
    assert_eq!(
        played(elden),
        (Some(1_731_000_000), Some(4321)),
        "read from the damaged record"
    );
    assert_eq!(
        played(game(&library, "steam:620")),
        (Some(1_650_000_000), Some(600))
    );

    // And each damaged file is named, with what was wrong with it.
    assert_eq!(
        notes_about(&library, "appmanifest_1245620.acf").len(),
        1,
        "{:?}",
        library.notes
    );
    assert!(notes_about(&library, "appmanifest_1245620.acf")[0]
        .ends_with("the file ends inside a quoted string"));
    assert!(notes_about(&library, "localconfig.vdf")[0]
        .ends_with("a closing brace has no block to close"));
    assert!(notes_about(&library, "loginusers.vdf")[0]
        .ends_with("the file ends with a block still open"));
    assert!(notes_about(&library, "appmanifest_777.acf")[0]
        .ends_with("a closing brace has no block to close"));
    assert_eq!(
        notes_about(&library, "appmanifest_777.acf").len(),
        2,
        "what was wrong, and that it is no manifest"
    );
    assert!(notes_about(&library, "appmanifest_888.acf")[0].ends_with("the app has no name"));
    assert!(notes_about(&library, "appmanifest_999.acf")[0].ends_with("not an app's manifest"));
    assert!(notes_about(&library, "appmanifest_555.acf")[0].ends_with("not a file"));
    assert!(
        library.notes.iter().all(|note| note.starts_with("Steam: ")),
        "{:?}",
        library.notes
    );
}

#[test]
fn a_list_of_libraries_cut_short_still_gives_the_libraries_it_named() {
    let home = Home::fixture("cut-list");
    let list = ".local/share/Steam/steamapps/libraryfolders.vdf";
    let whole = home.read(list);
    // Cut after the second library's path, in the middle of its entry.
    let cut = whole
        .find("Games/SteamLibrary\"")
        .expect("the second library")
        + "Games/SteamLibrary\"".len();
    home.write(list, &whole[..cut]);

    let library = home.scan();
    let steam: Vec<&str> = keys(&library)
        .into_iter()
        .filter(|key| key.starts_with("steam:"))
        .collect();
    assert_eq!(steam, ["steam:1245620", "steam:620", "steam:1091500"]);
    assert_eq!(library.notes.len(), 1, "{:?}", library.notes);
    assert!(
        library.notes[0].ends_with("libraryfolders.vdf: the file ends with a block still open"),
        "{:?}",
        library.notes
    );

    // No list at all: the Steam folder's own library is still read.
    fs::remove_file(home.at(list)).expect("the list removed");
    let library = home.scan();
    let steam: Vec<&str> = keys(&library)
        .into_iter()
        .filter(|key| key.starts_with("steam:"))
        .collect();
    assert_eq!(steam, ["steam:1245620"]);
    assert!(library.notes.is_empty(), "{:?}", library.notes);
}

#[test]
fn files_of_the_wrong_shape_cost_one_store_and_not_the_others() {
    let home = Home::fixture("wrong-shape");
    let heroic = ".config/heroic";
    let amazon = home.read(&format!("{heroic}/store_cache/nile_library.json"));
    let amazon_entry = amazon
        .find("{\n\t\t\t\"app_name\"")
        .and_then(|from| amazon.rfind("\t\t}").map(|to| &amazon[from..to + 3]))
        .expect("the fixture's one Amazon game");

    // JSON, but not the JSON expected.
    home.write(
        &format!("{heroic}/store_cache/legendary_library.json"),
        "{\"library\": \"soon\"}",
    );
    // Not JSON at all.
    home.write(
        &format!("{heroic}/store_cache/gog_library.json"),
        "[1, 2, 3",
    );
    // A list whose entries are mostly not games.
    home.write(
        &format!("{heroic}/store_cache/nile_library.json"),
        &format!("{{\"library\": [42, null, {{\"title\": \"No id\"}}, {{\"app_name\": \"no-title\"}}, {amazon_entry}]}}"),
    );
    // An installed list that is no list: the library's own word stands.
    home.write(
        &format!("{heroic}/nile_config/nile/installed.json"),
        "{\"oops\": true}",
    );
    home.write(&format!("{heroic}/store/timestamp.json"), "\"never\"");
    // A store emptied: nothing to say about it.
    home.write(&format!("{heroic}/sideload_apps/library.json"), "{}");
    // And Lutris's saved list replaced by an error message.
    home.write(
        ".cache/waverunner/lutris-games.json",
        "bash: lutris: command not found\n",
    );

    let library = home.scan();

    let amazon_key = format!("heroic:nile:{AMAZON_ID}");
    assert_eq!(
        keys(&library),
        [
            "steam:1245620",
            "steam:620",
            "steam:1091500",
            amazon_key.as_str()
        ]
    );
    let vegas = game(&library, &amazon_key);
    assert!(vegas.installed, "by the library's own word");
    assert_eq!(played(vegas), (None, None));

    let about = |what: &str| {
        let notes = notes_about(&library, what);
        assert_eq!(notes.len(), 1, "{what}: {:?}", library.notes);
        notes[0].to_owned()
    };
    assert!(about("legendary_library.json").ends_with("no list of games under \"library\""));
    assert!(about("gog_library.json").contains("gog_library.json: not JSON ("));
    assert!(about("nile_library.json").ends_with("4 entries without a name or an id were left out"));
    assert!(about("nile/installed.json").ends_with("not the list of installed games it should be"));
    assert!(about("timestamp.json").ends_with("not the record of play times it should be"));
    assert!(about("lutris-games.json").starts_with("Lutris: its list of games is not the JSON"));
    assert!(about("unplugged").starts_with("Steam: "));
    assert_eq!(library.notes.len(), 7, "{:?}", library.notes);
}

#[test]
fn a_home_with_no_store_in_it_is_an_empty_library() {
    let home = Home::empty("no-store");
    assert_eq!(home.scan(), Library::default());

    // Folders of the right names with nothing in them say nothing either.
    for folder in [
        ".local/share/Steam",
        ".config/heroic/store_cache",
        ".local/share/lutris",
        ".cache/waverunner",
    ] {
        fs::create_dir_all(home.at(folder)).expect("an empty folder");
    }
    assert_eq!(home.scan(), Library::default());

    // What should be a file and is a folder is said, and is all that is.
    fs::create_dir_all(home.at(".cache/waverunner/lutris-games.json"))
        .expect("a folder under the file's name");
    let library = home.scan();
    assert!(library.games.is_empty());
    assert_eq!(library.notes.len(), 1, "{:?}", library.notes);
    assert!(
        library.notes[0].starts_with("Lutris: ") && library.notes[0].ends_with("not a file"),
        "{:?}",
        library.notes
    );
}

#[test]
fn game_apps_join_and_a_stores_shortcut_gives_way_to_the_store() {
    let home = Home::fixture("apps");
    let apps = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps");
    let roots = Roots {
        applications: vec![apps.join("applications"), apps.join("second")],
        icon_data: vec![apps.join("data")],
        ..Roots::for_home(&home.path)
    };
    let library = scan(&roots);
    let with_apps = keys(&library);
    let without = scan(&Roots::for_home(&home.path));
    // The stores' games, then the apps: Portal 2's shortcut is Steam's own
    // entry (one, the store's); a shortcut to a game Steam does not list
    // stands for it; Steam itself, a hidden one and an editor are no games;
    // an id of the first folder hides the second's.
    assert_eq!(with_apps.len(), without.games.len() + 3, "{with_apps:?}");
    assert_eq!(
        game(&library, "steam:620").launch,
        game(&without, "steam:620").launch
    );
    let tux = game(&library, "app:supertux2");
    assert_eq!(tux.title, "SuperTux");
    assert_eq!(tux.store, Store::App);
    assert_eq!(
        tux.launch,
        Launch::App {
            exec: "supertux2".to_owned(),
            terminal: false
        }
    );
    assert_eq!(tux.window_class.as_deref(), Some("supertux2"));
    assert_eq!(
        tux.art.icon.as_deref(),
        Some(
            apps.join("data/icons/hicolor/128x128/apps/supertux.png")
                .as_path()
        )
    );
    assert_eq!(
        game(&library, "app:0ad").art.icon.as_deref(),
        Some(apps.join("data/pixmaps/0ad.png").as_path())
    );
    let far = game(&library, "steam:99999");
    assert_eq!(
        (far.title.as_str(), far.store),
        ("Faraway Game", Store::Steam)
    );
    assert!(!with_apps
        .iter()
        .any(|k| k.contains("steam.desktop") || k.contains("zero") || k.contains("TextEditor")));
}

//! Steam's games, from the files its client keeps in its own folder.
//!
//! What is read, all of it text in Valve's KeyValues format (`vdf.rs`):
//! `steamapps/libraryfolders.vdf` (where the libraries are), each library's
//! `steamapps/appmanifest_<appid>.acf` (one app that is there, or on its
//! way), `userdata/<account>/config/localconfig.vdf` (when one person last
//! played what, and for how long). Pictures come from the client's own
//! cache, `appcache/librarycache`.
//!
//! Only apps with a manifest are found. What is owned but not installed is
//! listed in the client's binary caches, which this crate does not read.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use crate::vdf::{self, Block, Value};
use crate::{Art, Found, Game, Install, Launch, Store};

/// `StateFlags` has this bit when every file of the app is in place.
const FULLY_INSTALLED: u64 = 4;

/// Apps that are parts of Steam rather than games, by the ids Valve's own
/// documents (the runtimes) and other launchers' sources (the first two)
/// give for them. The names below catch the same apps; an id still tells
/// when Valve words a name differently.
const TOOL_APPIDS: [u32; 8] = [
    221_410,   // Steam for Linux
    228_980,   // Steamworks Common Redistributables
    1_070_560, // Steam Linux Runtime 1.0 (scout)
    1_391_110, // Steam Linux Runtime 2.0 (soldier)
    1_628_350, // Steam Linux Runtime 3.0 (sniper)
    4_183_110, // Steam Linux Runtime 4.0
    4_185_400, // Steam Linux Runtime 4.0 - Arm64
    4_690_330, // Legacy Steam Runtime
];

/// What an app's manifest says about it.
struct Manifest {
    appid: u32,
    name: String,
    installed: bool,
    /// This machine's record of the last time it ran, whoever played.
    last_played: Option<u64>,
}

/// What one person's `localconfig.vdf` says about an app.
struct Played {
    last_played: Option<u64>,
    minutes: Option<u64>,
}

pub(crate) fn scan(candidates: &[Install]) -> Found {
    let mut found = Found::default();
    // Where each app already found stands in `found.games`.
    let mut seen: HashMap<u32, usize> = HashMap::new();
    for root in crate::real_installs(candidates) {
        // A folder of that name without a library in it is not a Steam.
        if root.path.join("steamapps").is_dir() {
            scan_root(&root, &mut found, &mut seen);
        }
    }
    found
}

fn scan_root(root: &Install, found: &mut Found, seen: &mut HashMap<u32, usize>) {
    let played = played(&root.path, &mut found.notes);
    for library in libraries(&root.path, &mut found.notes) {
        for manifest in manifests(&library.join("steamapps"), &mut found.notes) {
            let game = game(root, &manifest, played.get(&manifest.appid));
            let known = match seen.get(&manifest.appid) {
                Some(&at) => found.games.get_mut(at),
                None => None,
            };
            match known {
                // A second manifest for one app (a library copied by hand):
                // the copy that is ready to play is the game.
                Some(known) => {
                    if !known.installed && game.installed {
                        *known = game;
                    }
                }
                None => {
                    seen.insert(manifest.appid, found.games.len());
                    found.games.push(game);
                }
            }
        }
    }
}

fn game(root: &Install, manifest: &Manifest, played: Option<&Played>) -> Game {
    Game {
        key: format!("steam:{}", manifest.appid),
        title: manifest.name.clone(),
        store: Store::Steam,
        installed: manifest.installed,
        // The person's own record first: it follows them from machine to
        // machine. The manifest's is this machine's, whoever played.
        last_played: played.and_then(|p| p.last_played).or(manifest.last_played),
        playtime_minutes: played.and_then(|p| p.minutes),
        art: art(&root.path, manifest.appid),
        launch: Launch::Steam {
            appid: manifest.appid,
            flatpak: root.flatpak,
        },
        window_class: Some(format!("steam_app_{}", manifest.appid)),
    }
}

/// A Steam file as far as it can be read; what is wrong with it goes to
/// the notes. `None`: not there, or not readable at all.
fn read_vdf(path: &Path, notes: &mut Vec<String>) -> Option<Block> {
    match crate::read_text(path) {
        Ok(None) => None,
        Err(problem) => {
            notes.push(format!("Steam: {problem}"));
            None
        }
        Ok(Some(text)) => {
            let parsed = vdf::parse(&text);
            if let Some(problem) = parsed.problem {
                notes.push(format!("Steam: {}: {problem}", path.display()));
            }
            Some(parsed.root)
        }
    }
}

/// The library folders of one Steam: its own, then those its list names.
/// Each real folder once; one that is not there (a drive not plugged in)
/// is left out with a note, since it explains missing games.
fn libraries(root: &Path, notes: &mut Vec<String>) -> Vec<PathBuf> {
    let mut folders = vec![root.to_path_buf()];
    // Steam writes the same list in both places.
    let list = ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"]
        .iter()
        .find_map(|file| read_vdf(&root.join(file), notes));
    if let Some(list) = list.as_ref().and_then(|file| file.block("libraryfolders")) {
        for (key, value) in list.entries() {
            let path = match value {
                Value::Block(folder) => folder.text("path"),
                // Unconfirmed (from memory): before mid-2021 the list was
                // flat, a number and the folder's path.
                Value::Text(path) if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) => {
                    Some(path.as_str())
                }
                Value::Text(_) => None,
            };
            let Some(path) = path.filter(|p| !p.is_empty()) else {
                continue;
            };
            match std::fs::canonicalize(path) {
                Ok(real) if !folders.contains(&real) => folders.push(real),
                Ok(_) => {}
                Err(_) => notes.push(format!(
                    "Steam: the library folder {path} is not there (a drive not connected?)"
                )),
            }
        }
    }
    folders
}

/// The apps one library holds, tools left out, in the order of their ids.
fn manifests(steamapps: &Path, notes: &mut Vec<String>) -> Vec<Manifest> {
    let Ok(dir) = std::fs::read_dir(steamapps) else {
        return Vec::new();
    };
    let mut files: Vec<(u32, PathBuf)> = dir
        .flatten()
        .filter_map(|entry| Some((manifest_appid(entry.file_name().to_str()?)?, entry.path())))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|(appid, path)| manifest(appid, &path, steamapps, notes))
        .collect()
}

/// The app a manifest's file name is for: `appmanifest_620.acf` is 620's.
fn manifest_appid(file_name: &str) -> Option<u32> {
    let id = file_name
        .strip_prefix("appmanifest_")?
        .strip_suffix(".acf")?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    id.parse().ok()
}

/// One manifest as a game, or `None` for a tool or a file that does not
/// say what it is.
fn manifest(
    file_appid: u32,
    path: &Path,
    steamapps: &Path,
    notes: &mut Vec<String>,
) -> Option<Manifest> {
    let file = read_vdf(path, notes)?;
    let Some(state) = file.block("AppState") else {
        notes.push(format!("Steam: {}: not an app's manifest", path.display()));
        return None;
    };
    let appid = state.number("appid").unwrap_or(file_appid);
    let name = state
        .text("name")
        .or_else(|| state.block("UserConfig")?.text("name"));
    let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
        notes.push(format!("Steam: {}: the app has no name", path.display()));
        return None;
    };
    if is_tool(appid, name, install_folder(steamapps, state).as_deref()) {
        return None;
    }
    Some(Manifest {
        appid,
        name: name.to_owned(),
        installed: state
            .number::<u64>("StateFlags")
            .is_some_and(|flags| flags & FULLY_INSTALLED != 0),
        last_played: state.number("LastPlayed").filter(|&at| at > 0),
    })
}

/// Where the app's files are: `installdir` is one folder's name under the
/// library's `common/`. Anything else there (nothing, `..`, a path) is not
/// followed.
fn install_folder(steamapps: &Path, state: &Block) -> Option<PathBuf> {
    let name = state.text("installdir")?;
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => Some(steamapps.join("common").join(name)),
        _ => None,
    }
}

/// Whether an app is a piece of Steam's own machinery rather than a game.
///
/// Told three ways. Its folder holds a `toolmanifest.vdf`, the file by
/// which Steam knows a compatibility tool (every Proton build and Linux
/// runtime, whatever a future one is called) — but only once its files are
/// on disk. Its id or its name is a known one, which also covers a tool
/// still being fetched and the redistributables, which are no
/// compatibility tool. What this cannot tell from a game, having no file
/// to read it from: other software Steam sells or ships (SteamVR, SDKs,
/// dedicated servers, soundtracks).
fn is_tool(appid: u32, name: &str, install: Option<&Path>) -> bool {
    TOOL_APPIDS.contains(&appid)
        || tool_name(name)
        || install.is_some_and(|dir| dir.join("toolmanifest.vdf").is_file())
}

fn tool_name(name: &str) -> bool {
    name.starts_with("Steam Linux Runtime")
        || name.starts_with("Steamworks Common Redistributables")
        || name == "Legacy Steam Runtime"
        || proton_build(name)
}

/// "Proton 9.0 (Beta)", "Proton Experimental", "Proton Hotfix", "Proton
/// EasyAntiCheat Runtime": a numbered build, one of Valve's two moving
/// builds, or a runtime that ships beside them. Not any name that begins
/// with the word: "Proton Pulse" is a game. (These names are from memory,
/// not from a source; an installed build is caught by its tool manifest
/// whatever it is called.)
fn proton_build(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("Proton ") else {
        return false;
    };
    rest.starts_with(|c: char| c.is_ascii_digit())
        || rest.starts_with("Experimental")
        || rest.starts_with("Hotfix")
        || rest.ends_with(" Runtime")
}

/// When the person who used this Steam last played each app, and for how
/// long: `UserLocalConfigStore/Software/Valve/Steam/apps/<appid>` in their
/// `localconfig.vdf`.
fn played(root: &Path, notes: &mut Vec<String>) -> HashMap<u32, Played> {
    let apps = user_config(root, notes).and_then(|config| read_vdf(&config, notes));
    let apps = apps.as_ref().and_then(|file| {
        file.path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"])
    });
    let Some(apps) = apps else {
        return HashMap::new();
    };
    apps.entries()
        .filter_map(|(key, value)| {
            let Value::Block(app) = value else {
                return None;
            };
            // A mod's key is `<appid>_<modid>`: not a number, not ours.
            let appid: u32 = key.parse().ok()?;
            let played = Played {
                last_played: app.number("LastPlayed").filter(|&at| at > 0),
                // Unconfirmed: that `Playtime` counts minutes. Steam's Web
                // API documents its play times in minutes and this is the
                // client's copy of the same figure.
                minutes: app.number("Playtime"),
            };
            Some((appid, played))
        })
        .collect()
}

/// The `localconfig.vdf` to read when several people have used this Steam.
///
/// The rule: the account `config/loginusers.vdf` marks `MostRecent`; after
/// it the others by their last login (`Timestamp`), for when that one has
/// no folder here; and when that file says nothing usable, the account
/// whose `localconfig.vdf` was written last. One person's figures, never a
/// mix of several people's.
fn user_config(root: &Path, notes: &mut Vec<String>) -> Option<PathBuf> {
    let dir = std::fs::read_dir(root.join("userdata")).ok()?;
    let mut users: Vec<(u32, PathBuf)> = dir
        .flatten()
        .filter_map(|entry| {
            let account: u32 = entry.file_name().to_str()?.parse().ok()?;
            let config = entry.path().join("config/localconfig.vdf");
            // Folder 0 is nobody's (Steam running with no one signed in).
            (account != 0 && config.is_file()).then_some((account, config))
        })
        .collect();
    users.sort();
    if users.len() > 1 {
        let recent = recent_accounts(root, notes);
        let known = recent
            .iter()
            .find_map(|account| users.iter().position(|(user, _)| user == account));
        let newest = || (0..users.len()).max_by_key(|&at| (modified(&users[at].1), users[at].0));
        let chosen = known.or_else(newest)?;
        return Some(users.swap_remove(chosen).1);
    }
    users.pop().map(|(_, config)| config)
}

/// The accounts that signed in to this Steam, the most recent first, as
/// the numbers `userdata/` names its folders by.
fn recent_accounts(root: &Path, notes: &mut Vec<String>) -> Vec<u32> {
    let file = read_vdf(&root.join("config/loginusers.vdf"), notes);
    let Some(users) = file.as_ref().and_then(|file| file.block("users")) else {
        return Vec::new();
    };
    let mut logins: Vec<(bool, u64, u32)> = users
        .entries()
        .filter_map(|(steam_id, value)| {
            let Value::Block(user) = value else {
                return None;
            };
            // A SteamID's low 32 bits are the account's number.
            let account = u32::try_from(steam_id.parse::<u64>().ok()? & 0xFFFF_FFFF).ok()?;
            Some((
                user.text("MostRecent") == Some("1"),
                user.number("Timestamp").unwrap_or(0),
                account,
            ))
        })
        .collect();
    logins.sort();
    logins.reverse();
    logins.into_iter().map(|(_, _, account)| account).collect()
}

fn modified(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// One file of the picture cache.
struct Picture {
    name: String,
    path: PathBuf,
    modified: SystemTime,
    /// In a folder inside the app's folder, not directly in it.
    nested: bool,
}

/// An app's pictures in the client's cache, `appcache/librarycache`.
///
/// The cache has had three shapes and a machine can hold all of them, so
/// each picture is looked for in each. A folder per app
/// (`<appid>/library_600x900.jpg`) and, the older, flat files
/// (`<appid>_library_600x900.jpg`): both confirmed in other launchers'
/// code, the names in the client's own. Folders named by a hash inside the
/// app's folder (`<appid>/<hash>/library_capsule.jpg`): UNCONFIRMED on a
/// real installation, seen only in another project's test data, and read
/// here on that word.
fn art(root: &Path, appid: u32) -> Art {
    let cache = root.join("appcache/librarycache");
    let own = pictures(&cache.join(appid.to_string()));
    let flat = |name: &str| crate::existing_file(cache.join(format!("{appid}_{name}")));
    Art {
        cover: pick(&own, &["library_600x900", "library_capsule"], "jpg")
            .or_else(|| flat("library_600x900.jpg")),
        hero: pick(&own, &["library_hero"], "jpg").or_else(|| flat("library_hero.jpg")),
        logo: pick(&own, &["logo"], "png").or_else(|| flat("logo.png")),
        icon: icon(&own).or_else(|| flat("icon.jpg")),
    }
}

/// The files of an app's folder in the cache and of the folders directly
/// inside it. No deeper: the cache is no deeper.
fn pictures(folder: &Path) -> Vec<Picture> {
    let mut found = Vec::new();
    for path in listing(folder) {
        if path.is_dir() {
            found.extend(
                listing(&path)
                    .into_iter()
                    .filter_map(|inner| picture(inner, true)),
            );
        } else if let Some(picture) = picture(path, false) {
            found.push(picture);
        }
    }
    found
}

fn listing(folder: &Path) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    dir.flatten().map(|entry| entry.path()).collect()
}

fn picture(path: PathBuf, nested: bool) -> Option<Picture> {
    let meta = std::fs::metadata(&path).ok()?;
    let name = path.file_name()?.to_str()?.to_owned();
    meta.is_file().then(|| Picture {
        name,
        modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        nested,
        path,
    })
}

/// The file for one kind of picture: the one named exactly `<stem>.<ext>`
/// before any variant of it. Among equals the one Steam wrote last, since
/// a picture a game has replaced can stay behind in the cache.
fn pick(pictures: &[Picture], stems: &[&str], ext: &str) -> Option<PathBuf> {
    pictures
        .iter()
        .filter_map(|picture| Some((rank(&picture.name, stems, ext)?, picture)))
        .min_by(|(rank_a, a), (rank_b, b)| {
            rank_a
                .cmp(rank_b)
                .then_with(|| b.modified.cmp(&a.modified))
                .then_with(|| a.path.cmp(&b.path))
        })
        .map(|(_, picture)| picture.path.clone())
}

/// 0 for a file named exactly `<stem>.<ext>`, 1 for a variant of it
/// (`<stem>_<what>.<ext>`: another language's, or the double-size one),
/// `None` for any other file.
fn rank(name: &str, stems: &[&str], ext: &str) -> Option<u8> {
    let base = name.strip_suffix(ext)?.strip_suffix('.')?;
    stems.iter().find_map(|stem| {
        let rest = base.strip_prefix(*stem)?;
        match rest.strip_prefix('_') {
            None if rest.is_empty() => Some(0),
            // The blurred hero is a backdrop of its own, not the hero.
            Some(what) if !what.is_empty() && !what.starts_with("blur") => Some(1),
            _ => None,
        }
    })
}

/// The app's icon where each app has a folder: a JPEG named by the 40 hex
/// digits of its hash, directly in the folder. (Unconfirmed on a real
/// installation, like the hashed folders; the flat `<appid>_icon.jpg` is
/// the client's own name.)
fn icon(pictures: &[Picture]) -> Option<PathBuf> {
    pictures
        .iter()
        .filter(|picture| !picture.nested && hash_named(&picture.name))
        .max_by(|a, b| {
            a.modified
                .cmp(&b.modified)
                .then_with(|| b.path.cmp(&a.path))
        })
        .map(|picture| picture.path.clone())
}

fn hash_named(name: &str) -> bool {
    name.strip_suffix(".jpg")
        .is_some_and(|stem| stem.len() == 40 && stem.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_is_known_by_its_file_name() {
        assert_eq!(manifest_appid("appmanifest_620.acf"), Some(620));
        assert_eq!(manifest_appid("appmanifest_1245620.acf"), Some(1_245_620));
        for other in [
            "appmanifest_.acf",
            "appmanifest_620.acf.tmp",
            "appmanifest_+620.acf",
            "appmanifest_62o.acf",
            "appmanifest_99999999999.acf",
            "appworkshop_620.acf",
            "libraryfolders.vdf",
        ] {
            assert_eq!(manifest_appid(other), None, "{other}");
        }
    }

    #[test]
    fn tools_are_told_from_games_by_name_and_id() {
        for tool in [
            "Proton 9.0 (Beta)",
            "Proton 3.7",
            "Proton Experimental",
            "Proton Hotfix",
            "Proton EasyAntiCheat Runtime",
            "Proton BattlEye Runtime",
            "Steam Linux Runtime",
            "Steam Linux Runtime 3.0 (sniper)",
            "Steam Linux Runtime - Soldier",
            "Legacy Steam Runtime",
            "Steamworks Common Redistributables",
        ] {
            assert!(is_tool(1, tool, None), "{tool}");
        }
        for game in [
            "Proton Pulse",
            "Proton",
            "Protonwar",
            "Portal 2",
            "Steam Marines",
            "Runtime",
            "ELDEN RING",
        ] {
            assert!(!is_tool(1, game, None), "{game}");
        }
        // A runtime under a name not seen before is still known by its id.
        assert!(is_tool(1_628_350, "SLR Sniper", None));
        assert!(is_tool(228_980, "Shared files", None));
        assert!(!is_tool(
            620,
            "Portal 2",
            Some(Path::new("/nonexistent/steamapps/common/Portal 2"))
        ));
    }

    #[test]
    fn a_picture_is_known_by_its_name() {
        let cover = ["library_600x900", "library_capsule"];
        assert_eq!(rank("library_600x900.jpg", &cover, "jpg"), Some(0));
        assert_eq!(rank("library_capsule.jpg", &cover, "jpg"), Some(0));
        assert_eq!(rank("library_600x900_2x.jpg", &cover, "jpg"), Some(1));
        assert_eq!(rank("library_600x900_russian.jpg", &cover, "jpg"), Some(1));
        assert_eq!(rank("library_600x900.png", &cover, "jpg"), None);
        assert_eq!(rank("library_600x900_.jpg", &cover, "jpg"), None);
        assert_eq!(rank("library_600x900jpg", &cover, "jpg"), None);
        assert_eq!(rank("header.jpg", &cover, "jpg"), None);

        assert_eq!(rank("library_hero.jpg", &["library_hero"], "jpg"), Some(0));
        assert_eq!(
            rank("library_hero_schinese.jpg", &["library_hero"], "jpg"),
            Some(1)
        );
        assert_eq!(
            rank("library_hero_blur.jpg", &["library_hero"], "jpg"),
            None
        );
        assert_eq!(
            rank("library_hero_blur_schinese.jpg", &["library_hero"], "jpg"),
            None
        );

        assert_eq!(rank("logo.png", &["logo"], "png"), Some(0));
        assert_eq!(rank("logo_german.png", &["logo"], "png"), Some(1));
        assert_eq!(rank("logotype.png", &["logo"], "png"), None);

        assert!(hash_named("a4c7a8cce43d797c275aaf601d6855b90ba87769.jpg"));
        assert!(!hash_named("a4c7a8cce43d797c275aaf601d6855b90ba8776.jpg"));
        assert!(!hash_named("library_600x900_and_some_more_words_here.jpg"));
        assert!(!hash_named("a4c7a8cce43d797c275aaf601d6855b90ba87769.png"));
    }

    #[test]
    fn only_a_plain_folder_name_is_followed_from_a_manifest() {
        let steamapps = Path::new("/lib/steamapps");
        let with = |dir: &str| {
            let parsed = vdf::parse(&format!("\"AppState\" {{ \"installdir\" \"{dir}\" }}"));
            install_folder(steamapps, parsed.root.block("AppState").expect("the block"))
        };
        assert_eq!(
            with("Portal 2"),
            Some(PathBuf::from("/lib/steamapps/common/Portal 2"))
        );
        for odd in ["", "..", ".", "../../etc", "a/b", "/etc"] {
            assert_eq!(with(odd), None, "{odd:?}");
        }
    }
}

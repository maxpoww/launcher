//! The games Heroic knows: Epic's, GOG's, Amazon's and those its owner
//! added by hand. Read from Heroic's configuration folder as its release
//! 2.22.4 writes it.
//!
//! Each back end has a cached library (every game owned, as JSON) and its
//! own list of what is installed; one more file holds when each game was
//! played. Pictures are found in Heroic's image cache when Heroic has
//! shown them once: this crate fetches nothing.
//!
//! Not read: the fifth back end 2.22 added (Zoom Platform), which Heroic's
//! launch address cannot start, and the titles and pictures an owner
//! changed by hand (`store/game-overrides.json`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{
    existing_file, plain_name, sha256, time, whole, Art, Found, Game, HeroicRunner, Install, Launch,
};

const RUNNERS: [HeroicRunner; 4] = [
    HeroicRunner::Legendary,
    HeroicRunner::Gog,
    HeroicRunner::Nile,
    HeroicRunner::Sideload,
];

/// An entry of a library that names no game.
struct Unreadable;

pub(crate) fn scan(candidates: &[Install]) -> Found {
    let mut found = Found::default();
    for root in crate::real_installs(candidates) {
        scan_root(&root, &mut found);
    }
    found
}

fn scan_root(root: &Install, found: &mut Found) {
    // When each game was played: one file for all the back ends.
    let stamps_file = root.path.join("store/timestamp.json");
    let stamps = read_json(&stamps_file, &mut found.notes).unwrap_or(Value::Null);
    if !(stamps.is_object() || stamps.is_null()) {
        found.notes.push(format!(
            "Heroic: {}: not the record of play times it should be",
            stamps_file.display()
        ));
    }
    for runner in RUNNERS {
        let (file, key) = library_file(runner);
        let path = root.path.join(file);
        let Some(json) = read_json(&path, &mut found.notes) else {
            continue;
        };
        let list = match json.get(key) {
            Some(Value::Array(list)) => list,
            // A store signed out of, or a cache cleared, is an empty object.
            None if json.is_object() => continue,
            _ => {
                found.notes.push(format!(
                    "Heroic: {}: no list of games under \"{key}\"",
                    path.display()
                ));
                continue;
            }
        };
        let installed = installed(&root.path, runner, &mut found.notes);
        let mut unreadable = 0;
        for entry in list {
            match game(root, runner, entry, installed.as_ref(), &stamps) {
                Ok(Some(game)) => found.games.push(game),
                Ok(None) => {}
                Err(Unreadable) => unreadable += 1,
            }
        }
        if unreadable > 0 {
            let path = path.display();
            found.notes.push(format!(
                "Heroic: {path}: {unreadable} entries without a name or an id were left out"
            ));
        }
    }
}

/// Where a back end's library is kept under Heroic's folder, and the key
/// its list of games has in that file.
fn library_file(runner: HeroicRunner) -> (&'static str, &'static str) {
    match runner {
        HeroicRunner::Legendary => ("store_cache/legendary_library.json", "library"),
        HeroicRunner::Gog => ("store_cache/gog_library.json", "games"),
        HeroicRunner::Nile => ("store_cache/nile_library.json", "library"),
        HeroicRunner::Sideload => ("sideload_apps/library.json", "games"),
    }
}

/// One of Heroic's JSON files; what is wrong with it goes to the notes.
fn read_json(path: &Path, notes: &mut Vec<String>) -> Option<Value> {
    crate::read_json(path).unwrap_or_else(|problem| {
        notes.push(format!("Heroic: {problem}"));
        None
    })
}

/// A JSON string or number as text; `None` for anything else, and for an
/// empty string.
fn text(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// The `key` of every entry of a list.
fn ids(list: &Value, key: &str) -> Option<Vec<String>> {
    Some(
        list.as_array()?
            .iter()
            .filter_map(|entry| text(entry.get(key)?))
            .collect(),
    )
}

/// The games a back end's own list calls installed.
///
/// That list is the truth: the cached library is only as fresh as Heroic's
/// last look at the store, and GOG's never says a game is installed. No
/// list at all means nothing is installed (a back end writes it at its
/// first install). `None`: the list is there and cannot be read, or the
/// back end keeps none (games added by hand) — then what the library says
/// of each game is the only word there is.
fn installed(
    root: &Path,
    runner: HeroicRunner,
    notes: &mut Vec<String>,
) -> Option<HashSet<String>> {
    let path = root.join(match runner {
        HeroicRunner::Legendary => "legendaryConfig/legendary/installed.json",
        HeroicRunner::Gog => "gog_store/installed.json",
        HeroicRunner::Nile => "nile_config/nile/installed.json",
        HeroicRunner::Sideload => return None,
    });
    let listed: Option<Vec<String>> = match read_json(&path, notes) {
        None if path.exists() => return None,
        None => Some(Vec::new()),
        // legendary's own file: an object with a key a game.
        Some(json) if runner == HeroicRunner::Legendary => json
            .as_object()
            .map(|games| games.keys().cloned().collect()),
        // Heroic's list for GOG: `{"installed": [{"appName": …}]}`.
        Some(json) if runner == HeroicRunner::Gog => match json.get("installed") {
            Some(list) => ids(list, "appName"),
            None => json.is_object().then(Vec::new),
        },
        // nile's own file: `[{"id": …}]`.
        Some(json) => ids(&json, "id"),
    };
    let Some(listed) = listed else {
        notes.push(format!(
            "Heroic: {}: not the list of installed games it should be",
            path.display()
        ));
        return None;
    };
    let mut installed: HashSet<String> = listed.into_iter().collect();
    if runner == HeroicRunner::Legendary {
        // Games Epic hands to another launcher (EA's, Ubisoft's) are kept
        // apart, as pairs of app name and platform.
        let handed_on = root.join("legendaryConfig/legendary/third-party-installed.json");
        if let Some(Value::Array(pairs)) = read_json(&handed_on, notes) {
            installed.extend(pairs.iter().filter_map(|pair| text(pair.get(0)?)));
        }
    }
    Some(installed)
}

/// One entry of a library as a game; `Ok(None)` for what is listed there
/// and is no game.
fn game(
    root: &Install,
    runner: HeroicRunner,
    entry: &Value,
    installed: Option<&HashSet<String>>,
    stamps: &Value,
) -> Result<Option<Game>, Unreadable> {
    let named = |key: &str| entry.get(key).and_then(text).ok_or(Unreadable);
    let (app_name, title) = (named("app_name")?, named("title")?);
    // Add-ons are listed among the games, flagged; GOG's bundle of shared
    // runtime files is flagged the same way.
    let add_on = entry
        .pointer("/install/is_dlc")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if add_on || app_name == "gog-redist" {
        return Ok(None);
    }
    let installed = match installed {
        Some(names) => names.contains(&app_name),
        // A game added by hand is there unless Heroic says otherwise.
        None => entry
            .get("is_installed")
            .and_then(Value::as_bool)
            .unwrap_or(runner == HeroicRunner::Sideload),
    };
    let (last_played, playtime_minutes) = played(stamps, &app_name);
    Ok(Some(Game {
        key: format!("heroic:{}:{app_name}", runner.as_str()),
        title,
        store: runner.store(),
        installed,
        last_played,
        playtime_minutes,
        art: art(&root.path, runner, &app_name, entry),
        launch: Launch::Heroic {
            runner,
            app_name,
            flatpak: root.flatpak,
        },
        window_class: None,
    }))
}

/// When a game was last played and for how many minutes, by Heroic's own
/// count (`store/timestamp.json`).
fn played(stamps: &Value, app_name: &str) -> (Option<u64>, Option<u64>) {
    let Some(stamp) = stamp(stamps, app_name) else {
        return (None, None);
    };
    let last = stamp
        .get("lastPlayed")
        .and_then(Value::as_str)
        .and_then(time::iso8601_to_unix)
        .filter(|&at| at > 0);
    (last, stamp.get("totalPlayed").and_then(whole))
}

/// A game's record in the play-time file.
///
/// Heroic files it as `<app name>.lastPlayed` through a settings library
/// that reads every dot as a step into a deeper object. An Amazon game's
/// id is full of dots (`amzn1.adg.product.<uuid>`), so its record sits
/// four objects deep. It is looked for flat first, then by the dots.
fn stamp<'a>(stamps: &'a Value, app_name: &str) -> Option<&'a Value> {
    let flat = stamps.get(app_name).filter(|found| found.is_object());
    flat.or_else(|| {
        app_name
            .split('.')
            .try_fold(stamps, |at, step| at.get(step))
            .filter(|found| found.is_object())
    })
}

/// A game's pictures, where Heroic already has them on disk.
///
/// Heroic's library entries name pictures by web address. Its window asks
/// for each through a cache that keeps the answer in `images-cache/`,
/// under the SHA-256 of the address asked for. So the file can be found
/// from the address, as long as it is the very address Heroic asked for:
/// Epic's covers and every logo are asked for with a size.
fn art(root: &Path, runner: HeroicRunner, app_name: &str, entry: &Value) -> Art {
    let address = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
    // The game's own page asks Epic for the larger cover, the library's
    // grid for the smaller; either may be the one that was looked at.
    let cover_forms: &[&str] = match runner {
        HeroicRunner::Legendary => &["?h=800&resize=1&w=600", "?h=400&resize=1&w=300", ""],
        _ => &[""],
    };
    // What Heroic saved to make a desktop shortcut's icon from: the cover
    // as a JPEG, or for GOG the game's real icon as a PNG.
    let saved = |ext: &str| {
        let file =
            plain_name(app_name).then(|| root.join("icons").join(format!("{app_name}.{ext}")));
        file.and_then(existing_file)
    };
    Art {
        cover: cached(root, address("art_square"), cover_forms).or_else(|| saved("jpg")),
        hero: cached(root, address("art_background"), &[""])
            .or_else(|| cached(root, address("art_cover"), &[""])),
        logo: cached(root, address("art_logo"), &["?h=400&resize=1&w=300", ""]),
        icon: saved("png"),
    }
}

/// The file on disk behind one of a library's picture addresses, asked for
/// in any of `forms` (what Heroic puts after the address).
fn cached(root: &Path, address: &str, forms: &[&str]) -> Option<PathBuf> {
    // A picture its owner picked from disk for a game added by hand:
    // Heroic keeps `file://` and the path, just like that.
    if let Some(path) = address.strip_prefix("file://") {
        return existing_file(PathBuf::from(path));
    }
    // Heroic caches only what begins so; its stand-in picture does not.
    if !address.starts_with("http") {
        return None;
    }
    forms.iter().find_map(|form| {
        let name = sha256::hex_digest(format!("{address}{form}").as_bytes());
        existing_file(root.join("images-cache").join(name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_a_play_record_flat_or_nested_by_the_dots_of_its_name() {
        let stamps = json!({
            "Quail": { "firstPlayed": "2025-03-01T10:00:00.000Z", "lastPlayed": "2025-03-10T18:30:00.000Z", "totalPlayed": 754 },
            "amzn1": { "adg": { "product": { "0b1c-4f5a": { "lastPlayed": "2023-01-15T09:00:00.000Z", "totalPlayed": 61.9 } } } },
            "flat.name": { "lastPlayed": "1970-01-01T00:00:00.000Z" },
            "broken": { "lastPlayed": 12, "totalPlayed": "long" },
            "not-a-record": "2025-03-10T18:30:00.000Z"
        });
        assert_eq!(played(&stamps, "Quail"), (Some(1_741_631_400), Some(754)));
        assert_eq!(
            played(&stamps, "amzn1.adg.product.0b1c-4f5a"),
            (Some(1_673_773_200), Some(61))
        );
        // Filed flat under a dotted name, and a date that is no date: no "last played".
        assert_eq!(played(&stamps, "flat.name"), (None, None));
        assert_eq!(played(&stamps, "broken"), (None, None));
        assert_eq!(played(&stamps, "not-a-record"), (None, None));
        assert_eq!(played(&stamps, "amzn1.adg"), (None, None));
        assert_eq!(played(&stamps, "Unknown"), (None, None));
        assert_eq!(played(&Value::Null, "Quail"), (None, None));
        assert_eq!(played(&json!([1, 2]), "0"), (None, None));
    }

    #[test]
    fn an_id_is_text_whether_written_as_a_string_or_a_number() {
        assert_eq!(text(&json!("1207664643")), Some("1207664643".to_owned()));
        assert_eq!(
            text(&json!(1_207_664_643_u64)),
            Some("1207664643".to_owned())
        );
        assert_eq!(text(&json!("  Quail ")), Some("Quail".to_owned()));
        for other in [
            json!(""),
            json!("   "),
            json!(null),
            json!(true),
            json!([]),
            json!({}),
        ] {
            assert_eq!(text(&other), None, "{other}");
        }
    }

    #[test]
    fn only_what_heroic_would_have_cached_is_looked_for() {
        let nowhere = Path::new("/nonexistent/heroic");
        assert_eq!(cached(nowhere, "", &[""]), None);
        assert_eq!(cached(nowhere, "fallback", &[""]), None);
        assert_eq!(
            cached(
                nowhere,
                "https://example.org/cover.jpg",
                &["?h=400&resize=1&w=300", ""]
            ),
            None
        );
        assert_eq!(
            cached(nowhere, "file:///nonexistent/picture.png", &[""]),
            None
        );
    }
}

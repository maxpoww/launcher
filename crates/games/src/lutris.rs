//! Lutris's games, from the list Lutris itself prints.
//!
//! Lutris keeps its library in an SQLite database, which this crate does
//! not open. What it reads instead is the JSON of
//! `lutris --list-games --installed --json` (checked against Lutris
//! 0.5.22), which the caller saves to a file: reading the library starts
//! no process.

use std::path::PathBuf;

use serde_json::Value;

use crate::{existing_file, plain_name, time, whole, Art, Found, Game, Launch, Roots, Store};

/// An entry of the list that names no game.
struct Unreadable;

pub(crate) fn scan(roots: &Roots) -> Found {
    let Some(path) = &roots.lutris_json else {
        return Found::default();
    };
    match crate::read_text(path) {
        Ok(None) => Found::default(),
        Err(problem) => Found {
            games: Vec::new(),
            notes: vec![format!("Lutris: {problem}")],
        },
        Ok(Some(text)) => {
            let mut found = parse(&text, roots);
            // `parse` knows the text, not where it came from.
            for note in &mut found.notes {
                *note = format!("{note} ({})", path.display());
            }
            found
        }
    }
}

/// The games in what Lutris printed, and what was wrong with it.
pub(crate) fn parse(text: &str, roots: &Roots) -> Found {
    let mut found = Found::default();
    let Some(list) = list(text) else {
        found.notes.push(
            "Lutris: its list of games is not the JSON `lutris --list-games --json` prints"
                .to_owned(),
        );
        return found;
    };
    let mut unreadable = 0;
    for entry in &list {
        match game(entry, roots) {
            Ok(Some(game)) => found.games.push(game),
            Ok(None) => {}
            Err(Unreadable) => unreadable += 1,
        }
    }
    if unreadable > 0 {
        found.notes.push(format!(
            "Lutris: {unreadable} entries without a number or a name were left out"
        ));
    }
    found
}

/// The list in what Lutris printed. Lutris prints nothing else, but
/// something wrapped round it may add a line of its own before or after;
/// then the brackets that open a line and close the text are tried.
fn list(text: &str) -> Option<Vec<Value>> {
    let whole_text = serde_json::from_str::<Value>(text).ok();
    let json = whole_text.or_else(|| {
        let start = if text.starts_with('[') {
            0
        } else {
            text.find("\n[")? + 1
        };
        let end = text.rfind(']')? + 1;
        serde_json::from_str(text.get(start..end)?).ok()
    })?;
    match json {
        Value::Array(list) => Some(list),
        _ => None,
    }
}

/// One entry of the list as a game; `Ok(None)` for one that is another
/// store's to show.
fn game(entry: &Value, roots: &Roots) -> Result<Option<Game>, Unreadable> {
    let id = entry.get("id").and_then(Value::as_i64).ok_or(Unreadable)?;
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let name = name.ok_or(Unreadable)?;
    let word = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
    // Lutris lists Steam's installed games as its own and starts them
    // through Steam. Here they are Steam's, read from Steam's files with
    // their pictures and play time; listed twice, one game would be two.
    if word("runner") == "steam" {
        return Ok(None);
    }
    let slug = word("slug");
    let last_played = match entry.get("lastplayed") {
        // The local clock's reading, with no zone: read by this machine's.
        Some(Value::String(printed)) => time::local_to_unix(printed),
        // Not what 0.5.22 prints; a plain count of seconds needs no reading.
        Some(seconds) => whole(seconds),
        None => None,
    };
    Ok(Some(Game {
        key: format!("lutris:{id}"),
        title: name.to_owned(),
        store: Store::Lutris,
        // The list asked for holds installed games only, and has no word
        // for it; should a later Lutris add one, it is believed.
        installed: entry.get("installed").is_none_or(truthy),
        last_played: last_played.filter(|&at| at > 0),
        playtime_minutes: entry
            .get("playtimeSeconds")
            .and_then(whole)
            .map(|seconds| seconds / 60),
        art: art(entry, slug, roots),
        launch: Launch::Lutris {
            id,
            slug: slug.to_owned(),
        },
        window_class: None,
    }))
}

/// Whether a JSON value says yes: `false` and `0` say no.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(yes) => *yes,
        Value::Number(number) => number.as_i64() != Some(0),
        _ => true,
    }
}

/// A game's cover and icon, where Lutris has them on disk. It has no
/// picture of the other two kinds (its banner, 184 × 69, is neither).
fn art(entry: &Value, slug: &str, roots: &Roots) -> Art {
    // The list names the cover when Lutris has one where it now keeps them.
    let named = entry
        .get("coverPath")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty());
    let named = named.map(PathBuf::from).and_then(existing_file);
    if !plain_name(slug) {
        return Art {
            cover: named,
            ..Art::default()
        };
    }
    let first = |folders: &[PathBuf], file: String| {
        folders
            .iter()
            .find_map(|folder| existing_file(folder.join(&file)))
    };
    Art {
        // An older Lutris kept covers in its cache folder, which the list
        // does not look in.
        cover: named.or_else(|| first(&roots.lutris_media, format!("coverart/{slug}.jpg"))),
        icon: first(&roots.lutris_icons, format!("lutris_{slug}.png")),
        ..Art::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two games as Lutris 0.5.22 prints them (`json.dumps(…, indent=2)`).
    const PRINTED: &str = r#"[
  {
    "id": 3,
    "slug": "hollow-knight",
    "name": "Hollow Knight",
    "runner": "linux",
    "platform": "Linux",
    "year": 2017,
    "directory": "/home/deck/Games/hollow-knight",
    "playtime": "1 day, 2:30:00",
    "playtimeSeconds": 95400.0,
    "lastplayed": "2024-05-01 20:15:30",
    "coverPath": null
  },
  {
    "id": 7,
    "slug": "battle-net",
    "name": "Battle.net",
    "runner": "wine",
    "platform": "Windows",
    "year": null,
    "directory": "/home/deck/Games/battle-net",
    "playtime": null,
    "playtimeSeconds": null,
    "lastplayed": null,
    "coverPath": null
  }
]"#;

    fn keys(found: &Found) -> Vec<&str> {
        found.games.iter().map(|game| game.key.as_str()).collect()
    }

    #[test]
    fn reads_the_list_lutris_prints() {
        let found = parse(PRINTED, &Roots::default());
        assert!(found.notes.is_empty(), "{:?}", found.notes);
        assert_eq!(keys(&found), ["lutris:3", "lutris:7"]);
        let knight = &found.games[0];
        assert_eq!(knight.title, "Hollow Knight");
        assert_eq!(knight.store, Store::Lutris);
        assert!(knight.installed, "every game of the list is installed");
        assert_eq!(knight.playtime_minutes, Some(1590));
        assert_eq!(
            knight.launch,
            Launch::Lutris {
                id: 3,
                slug: "hollow-knight".to_owned()
            }
        );
        assert_eq!(knight.art, Art::default());
        assert_eq!(knight.window_class, None);
        // Local time with no zone: within a day of the same reading in UTC,
        // wherever the tests run (`time.rs` checks the conversion itself).
        let last = knight.last_played.expect("a last played time");
        assert!(last.abs_diff(1_714_594_530) <= 86_400, "{last}");

        let launcher = &found.games[1];
        assert_eq!(
            (launcher.last_played, launcher.playtime_minutes),
            (None, None)
        );
    }

    #[test]
    fn finds_the_list_among_lines_that_are_not_its_own() {
        let wrapped = format!("Gtk-Message: a line from a wrapper\n{PRINTED}\nlutris exited\n");
        assert_eq!(
            keys(&parse(&wrapped, &Roots::default())),
            ["lutris:3", "lutris:7"]
        );
        let trailing = format!("{PRINTED}\n[done]");
        assert!(
            parse(&trailing, &Roots::default()).games.is_empty(),
            "brackets after the list are not cut away"
        );
        assert!(
            parse("[]", &Roots::default()).notes.is_empty(),
            "no games is not a problem"
        );
    }

    #[test]
    fn leaves_steams_games_to_steam_and_believes_a_word_about_installed() {
        let text = r#"[
            {"id": 9, "slug": "portal-2", "name": "Portal 2", "runner": "steam"},
            {"id": 10, "slug": "gone", "name": "Gone", "runner": "wine", "installed": false, "lastplayed": 1700000000},
            {"id": 11, "slug": "here", "name": " Here ", "runner": null, "installed": 1, "playtimeSeconds": 119}
        ]"#;
        let found = parse(text, &Roots::default());
        assert_eq!(keys(&found), ["lutris:10", "lutris:11"]);
        assert!(!found.games[0].installed);
        assert_eq!(found.games[0].last_played, Some(1_700_000_000));
        assert!(found.games[1].installed);
        assert_eq!(found.games[1].title, "Here");
        assert_eq!(found.games[1].playtime_minutes, Some(1));
    }

    #[test]
    fn text_that_is_not_the_list_gives_no_games_and_says_why() {
        for text in [
            "",
            "lutris: command not found",
            "{\"games\": []}",
            "42",
            "null",
            "[1, 2",
            "\u{0}\u{1}",
            "[[[[[[[[[[",
        ] {
            let found = parse(text, &Roots::default());
            assert!(found.games.is_empty(), "{text:?}");
            assert_eq!(found.notes.len(), 1, "{text:?}");
            assert!(found.notes[0].starts_with("Lutris: "), "{:?}", found.notes);
        }
        // Deeper than a JSON reader will go: refused, not followed.
        let deep = "[".repeat(100_000);
        assert!(parse(&deep, &Roots::default()).games.is_empty());
    }

    #[test]
    fn entries_that_name_no_game_are_counted_not_guessed() {
        let text = r#"[
            7, "words", null, [], {},
            {"id": "3", "name": "The id is text"},
            {"id": 4},
            {"id": 5, "name": "   "},
            {"id": 6, "name": "Kept", "slug": "../../etc", "coverPath": 12, "lastplayed": "yesterday", "playtimeSeconds": -5}
        ]"#;
        let found = parse(text, &Roots::default());
        assert_eq!(keys(&found), ["lutris:6"]);
        assert_eq!(
            found.notes,
            ["Lutris: 8 entries without a number or a name were left out"]
        );
        let kept = &found.games[0];
        assert_eq!((kept.last_played, kept.playtime_minutes), (None, None));
        assert_eq!(kept.art, Art::default());
    }
}

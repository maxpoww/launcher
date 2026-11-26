//! The game APPS: the `.desktop` entries of the Game category (an emulator,
//! a native game a package installed, a store's shortcut to one of its
//! games). Read from the application folders the caller names, the first
//! folder winning for an id as the XDG rules say.
//!
//! A store's shortcut to one of its own games (`steam steam://rungameid/…`,
//! `heroic://launch…`, `lutris lutris:rungameid/…`) carries that game's key,
//! so the library keeps the store's entry and drops the shortcut; a store's
//! own program (Steam, Heroic, Lutris themselves, which call themselves
//! games too) is not a game and is left out.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::{Art, Found, Game, HeroicRunner, Launch, Store};

/// The programs that are a store, not a game (the first word of `Exec=`,
/// or the app a `flatpak run` names).
const STORES: &[&str] = &[
    "steam",
    "heroic",
    "heroic-run",
    "lutris",
    "net.lutris.Lutris",
    "com.valvesoftware.Steam",
    "com.heroicgameslauncher.hgl",
];

/// Sizes looked in for an icon named by a theme name, the larger first.
const ICON_SIZES: &[&str] = &[
    "512x512", "256x256", "192x192", "128x128", "96x96", "64x64", "48x48",
];

/// Read every folder of `.desktop` files in `dirs` (the first wins for an
/// id); `data_dirs` are where a named icon is looked for (each one's
/// `icons/hicolor/<size>/apps` and `pixmaps`).
pub(crate) fn scan(dirs: &[PathBuf], data_dirs: &[PathBuf]) -> Found {
    let mut found = Found::default();
    let mut seen: HashSet<String> = HashSet::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
            .collect();
        files.sort();
        for path in files {
            let Some(id) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
                continue;
            };
            // (An id seen in an earlier folder hides this one, shown or not.)
            if !seen.insert(id.clone()) {
                continue;
            }
            match crate::read_text(&path) {
                Ok(Some(text)) => {
                    if let Some(game) = game_of(&id, &text, data_dirs) {
                        found.games.push(game);
                    }
                }
                Ok(None) => {}
                Err(problem) => found.notes.push(format!("Apps: {problem}")),
            }
        }
    }
    found
}

/// What one `.desktop` file says, when it is a game shown in menus.
fn game_of(id: &str, text: &str, data_dirs: &[PathBuf]) -> Option<Game> {
    let entry = Entry::parse(text);
    if entry.kind.as_deref() != Some("Application") || entry.hidden || entry.no_display {
        return None;
    }
    if !entry.categories.iter().any(|c| c == "Game") {
        return None;
    }
    let title = entry.name.filter(|n| !n.trim().is_empty())?;
    let exec = strip_field_codes(&entry.exec?);
    if exec.trim().is_empty() {
        return None;
    }
    let (key, store) = match store_game(&exec) {
        Some(found) => found,
        None if is_store_program(&exec) => return None,
        None => (format!("app:{id}"), Store::App),
    };
    let icon = entry.icon.and_then(|name| icon_file(&name, data_dirs));
    Some(Game {
        key,
        title: title.trim().to_owned(),
        store,
        installed: true,
        last_played: None,
        playtime_minutes: None,
        art: Art {
            icon,
            ..Art::default()
        },
        launch: Launch::App {
            exec,
            terminal: entry.terminal,
        },
        window_class: entry.wm_class,
    })
}

/// The `[Desktop Entry]` keys read here (the unlocalised ones).
#[derive(Debug, Default)]
struct Entry {
    kind: Option<String>,
    name: Option<String>,
    exec: Option<String>,
    icon: Option<String>,
    categories: Vec<String>,
    wm_class: Option<String>,
    hidden: bool,
    no_display: bool,
    terminal: bool,
}

impl Entry {
    fn parse(text: &str) -> Self {
        let mut entry = Entry::default();
        let mut inside = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                inside = line == "[Desktop Entry]";
                continue;
            }
            if !inside {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            let yes = value.eq_ignore_ascii_case("true");
            match key {
                "Type" => entry.kind = Some(value.to_owned()),
                "Name" => entry.name = Some(unescape(value)),
                "Exec" => entry.exec = Some(value.to_owned()),
                "Icon" => entry.icon = Some(value.to_owned()).filter(|v| !v.is_empty()),
                "Categories" => {
                    entry.categories = value
                        .split(';')
                        .filter(|c| !c.is_empty())
                        .map(str::to_owned)
                        .collect()
                }
                "StartupWMClass" => {
                    entry.wm_class = Some(value.to_owned()).filter(|v| !v.is_empty())
                }
                "Hidden" => entry.hidden = yes,
                "NoDisplay" => entry.no_display = yes,
                "Terminal" => entry.terminal = yes,
                _ => {}
            }
        }
        entry
    }
}

/// A string value's escapes (`\s \n \t \r \\`).
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// `Exec=` with its field codes taken out (`%f %u %U …`; `%%` is a `%`).
pub(crate) fn strip_field_codes(exec: &str) -> String {
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        // Every other code stands for something a launch from here does
        // not have (a file, an address, the icon, the entry).
        if let Some('%') = chars.next() {
            out.push('%');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of a command line, quotes taken off (enough for the first
/// words of an `Exec=`: no expansion, no escapes but `\"` inside quotes).
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    let mut any = false;
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '"' | '\'') => {
                quote = Some(c);
                any = true;
            }
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some(next) = chars.next() {
                    word.push(next);
                }
            }
            (None, c) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            (_, c) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// The program a command line runs: past `env` and its `NAME=value`s, past
/// a `flatpak run [options]` to the app it names. Its last path part.
fn program(exec: &str) -> Option<String> {
    let all = words(exec);
    let mut rest = all.iter().map(String::as_str).peekable();
    while let Some(word) = rest.peek() {
        if *word == "env" || word.contains('=') {
            rest.next();
        } else {
            break;
        }
    }
    let first = rest.next()?;
    let name = first.rsplit('/').next().unwrap_or(first);
    if name == "flatpak" {
        // `flatpak run --branch=stable --command=x com.example.App …`
        let mut after = rest.skip_while(|w| *w != "run");
        after.next();
        return after.find(|w| !w.starts_with('-')).map(str::to_owned);
    }
    Some(name.to_owned())
}

/// Whether the command line runs a store's own program.
fn is_store_program(exec: &str) -> bool {
    program(exec).is_some_and(|p| STORES.contains(&p.as_str()))
}

/// A store's shortcut to one of its games: that game's library key and its
/// store. `None` for any other command line.
pub(crate) fn store_game(exec: &str) -> Option<(String, Store)> {
    if let Some(at) = exec.find("steam://rungameid/") {
        let digits: String = exec[at + "steam://rungameid/".len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        return digits
            .parse::<u64>()
            .ok()
            .map(|id| (format!("steam:{id}"), Store::Steam));
    }
    if let Some(at) = exec.find("lutris:rungameid/") {
        let digits: String = exec[at + "lutris:rungameid/".len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        return digits
            .parse::<i64>()
            .ok()
            .map(|id| (format!("lutris:{id}"), Store::Lutris));
    }
    if let Some(at) = exec.find("heroic://launch") {
        let address: String = exec[at..]
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
            .collect();
        let (runner, name) = heroic_address(&address)?;
        let runner = match runner.as_str() {
            "legendary" => HeroicRunner::Legendary,
            "gog" => HeroicRunner::Gog,
            "nile" => HeroicRunner::Nile,
            "sideload" => HeroicRunner::Sideload,
            _ => return None,
        };
        return Some((format!("heroic:{}:{name}", runner.as_str()), runner.store()));
    }
    None
}

/// The runner and the game's name in a Heroic address, either form:
/// `heroic://launch?appName=<name>&runner=<runner>` (Heroic 2.x's own
/// shortcuts) or `heroic://launch/<runner>/<name>` (older ones).
fn heroic_address(address: &str) -> Option<(String, String)> {
    let rest = address.strip_prefix("heroic://launch")?;
    if let Some(query) = rest.strip_prefix('?') {
        let mut runner = None;
        let mut name = None;
        for pair in query.split('&') {
            match pair.split_once('=') {
                Some(("runner", v)) => runner = Some(percent_decoded(v)),
                Some(("appName", v)) => name = Some(percent_decoded(v)),
                _ => {}
            }
        }
        return Some((runner?, name?)).filter(|(r, n)| !r.is_empty() && !n.is_empty());
    }
    let mut parts = rest.trim_start_matches('/').splitn(2, '/');
    let runner = parts.next().filter(|r| !r.is_empty())?;
    let name = parts.next().filter(|n| !n.is_empty())?;
    Some((runner.to_owned(), percent_decoded(name)))
}

/// `%XX` decoded (a malformed escape stays as it is).
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| char::from(b).to_digit(16);
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The picture file of an `Icon=`: a whole path as it is, a theme name
/// looked for as a PNG in the data folders (hicolor's sizes, the larger
/// first, then `pixmaps`). Only PNG and JPEG: what the dock's picture
/// reader makes previews of without a rasterizer.
fn icon_file(name: &str, data_dirs: &[PathBuf]) -> Option<PathBuf> {
    let path = Path::new(name);
    if path.is_absolute() {
        return crate::existing_file(path.to_path_buf());
    }
    if !crate::plain_name(name) {
        return None;
    }
    for dir in data_dirs {
        for size in ICON_SIZES {
            let candidate = dir
                .join("icons/hicolor")
                .join(size)
                .join("apps")
                .join(format!("{name}.png"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        for ext in ["png", "jpg"] {
            let candidate = dir.join("pixmaps").join(format!("{name}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_codes_go_and_a_double_percent_stays_one() {
        assert_eq!(strip_field_codes("retroarch %f"), "retroarch");
        assert_eq!(strip_field_codes("game --x %U --y"), "game --x --y");
        assert_eq!(strip_field_codes("echo 100%%"), "echo 100%");
    }

    #[test]
    fn a_stores_shortcut_carries_its_games_key() {
        assert_eq!(
            store_game("steam steam://rungameid/620"),
            Some(("steam:620".to_owned(), Store::Steam))
        );
        assert_eq!(
            store_game("flatpak run com.valvesoftware.Steam steam://rungameid/1245620"),
            Some(("steam:1245620".to_owned(), Store::Steam))
        );
        assert_eq!(
            store_game("lutris lutris:rungameid/42"),
            Some(("lutris:42".to_owned(), Store::Lutris))
        );
        assert_eq!(
            store_game("xdg-open \"heroic://launch?appName=Quail&runner=legendary\""),
            Some(("heroic:legendary:Quail".to_owned(), Store::Epic))
        );
        assert_eq!(
            store_game("xdg-open heroic://launch/gog/1207664643"),
            Some(("heroic:gog:1207664643".to_owned(), Store::Gog))
        );
        assert_eq!(
            store_game("heroic --no-gui heroic://launch?appName=a%20b&runner=sideload"),
            Some(("heroic:sideload:a b".to_owned(), Store::Sideload))
        );
        assert_eq!(store_game("heroic://launch?appName=x&runner=nobody"), None);
        assert_eq!(store_game("supertuxkart"), None);
    }

    #[test]
    fn a_stores_own_program_is_not_a_game() {
        for exec in [
            "steam",
            "/usr/bin/steam -silent",
            "env GDK_SCALE=2 steam",
            "heroic",
            "lutris",
            "flatpak run --branch=stable com.valvesoftware.Steam",
            "/usr/bin/flatpak run net.lutris.Lutris",
        ] {
            assert!(is_store_program(exec), "{exec}");
        }
        for exec in [
            "supertuxkart",
            "flatpak run org.libretro.RetroArch",
            "env A=1 0ad",
        ] {
            assert!(!is_store_program(exec), "{exec}");
        }
    }

    #[test]
    fn only_shown_game_applications_count() {
        let base = "[Desktop Entry]\nType=Application\nName=Tux\nExec=tux %u\nCategories=Game;ArcadeGame;\n";
        let game = game_of("tux", base, &[]).expect("a game");
        assert_eq!(game.key, "app:tux");
        assert_eq!(game.store, Store::App);
        assert_eq!(
            game.launch,
            Launch::App {
                exec: "tux".to_owned(),
                terminal: false
            }
        );
        let not = |text: &str| game_of("x", text, &[]).is_none();
        assert!(not(&base.replace("Game;ArcadeGame;", "Office;")));
        assert!(not(&format!("{base}NoDisplay=true\n")));
        assert!(not(&format!("{base}Hidden=true\n")));
        assert!(not(&base.replace("Type=Application", "Type=Link")));
        assert!(not(&base.replace("Exec=tux %u", "Exec=steam")));
        // (Keys of another group are not the entry's.)
        let action = format!("{base}[Desktop Action x]\nName=Other\nExec=other\n");
        assert_eq!(
            game_of("tux", &action, &[]).map(|g| g.title),
            Some("Tux".to_owned())
        );
    }
}

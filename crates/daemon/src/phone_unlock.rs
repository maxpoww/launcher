//! UNLOCK WITH YOUR PHONE (Max, 2026-11-25; Controls → Lock screen): a phone
//! paired in KDE Connect gets a command, "Unlock this computer", that runs
//! Golem's `lock --phone` — the lock screen opens, but only once the password
//! has been typed since the computer started (Golem's `system/home/idle.nix`).
//! Off unless the owner turns it on, a phone at a time.
//!
//! The command is KDE Connect's own "Run command" plugin's: its list for a
//! device lives in `~/.config/kdeconnect/<device>/kdeconnect_runcommand/config`
//! (a QSettings INI file, `commands=` the JSON of `{key: {name, command}}`).
//! KDE Connect reads that file again each time a command is asked for, and
//! sends the phone the new list when told on the session bus
//! (`org.kde.kdeconnect.config.configChanged` on
//! `/kdeconnect/<device>/kdeconnect_runcommand`). Any other command there is
//! the owner's and is kept as it is.
//!
//! The paired devices: KDE Connect's `trusted_devices` (an INI group a
//! device: `name`, `type`); phones and tablets only.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The command's key in KDE Connect's list.
pub(crate) const KEY: &str = "golem-unlock";
/// What it runs.
pub(crate) const COMMAND: &str = "lock --phone";

fn kdeconnect_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"), PathBuf::from)
        .join("kdeconnect")
}

/// The paired phones and tablets, `(id, name)`, sorted by id.
pub(crate) fn phones() -> Vec<(String, String)> {
    let text = std::fs::read_to_string(kdeconnect_dir().join("trusted_devices")).unwrap_or_default();
    phones_in(&text)
}

pub(crate) fn phones_in(trusted: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let (mut id, mut name, mut kind) = (None::<String>, String::new(), String::new());
    let mut flush = |id: &mut Option<String>, name: &mut String, kind: &mut String| {
        if let Some(id) = id.take() {
            let k = kind.to_ascii_lowercase();
            let carried = k.is_empty() || k.contains("phone") || k.contains("tablet");
            if carried && is_device_id(&id) {
                out.push((id, if name.is_empty() { tr_unknown() } else { std::mem::take(name) }));
            }
        }
        name.clear();
        kind.clear();
    };
    for line in trusted.lines() {
        let line = line.trim();
        if let Some(group) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            flush(&mut id, &mut name, &mut kind);
            id = Some(group.to_owned());
        } else if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "name" => name = unquote(v.trim()),
                "type" => kind = unquote(v.trim()),
                _ => {}
            }
        }
    }
    flush(&mut id, &mut name, &mut kind);
    out.sort();
    out
}

fn tr_unknown() -> String {
    crate::i18n::tr("A phone").to_owned()
}

/// A KDE Connect device id: letters, digits and `_` (it names a folder).
fn is_device_id(id: &str) -> bool {
    id.len() >= 8 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn config_path(id: &str) -> Option<PathBuf> {
    is_device_id(id).then(|| kdeconnect_dir().join(id).join("kdeconnect_runcommand").join("config"))
}

/// Whether this phone has the command.
pub(crate) fn is_on(id: &str) -> bool {
    config_path(id)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| commands_of(&text))
        .is_some_and(|c| c.contains_key(KEY))
}

/// Give this phone the command, or take it away; then tell KDE Connect so it
/// sends the phone its new list. `name` is what the phone shows.
pub(crate) fn set(id: &str, on: bool, name: &str) -> std::io::Result<()> {
    let path = config_path(id).ok_or_else(|| std::io::Error::other("not a device id"))?;
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let new = with_command(&text, on, name);
    write_atomically(&path, &new)?;
    let _ = Command::new("busctl")
        .args([
            "--user",
            "emit",
            &format!("/kdeconnect/{id}/kdeconnect_runcommand"),
            "org.kde.kdeconnect.config",
            "configChanged",
        ])
        .output();
    Ok(())
}

fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("golem-new");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// The `commands` JSON of a run-command config file (None: none there, or
/// not readable as a list).
pub(crate) fn commands_of(config: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
    let raw = config.lines().find_map(|l| l.trim_start().strip_prefix("commands="))?;
    let json = qsettings_value(raw.trim());
    match serde_json::from_str::<serde_json::Value>(&json).ok()? {
        serde_json::Value::Object(map) => Some(map),
        _ => None,
    }
}

/// The config file with Golem's command put in (or taken out); every other
/// line and command kept.
pub(crate) fn with_command(config: &str, on: bool, name: &str) -> String {
    let mut commands = commands_of(config).unwrap_or_default();
    if on {
        commands.insert(KEY.to_owned(), serde_json::json!({ "name": name, "command": COMMAND }));
    } else {
        commands.remove(KEY);
    }
    let value = format!("commands={}", qsettings_quote(&serde_json::Value::Object(commands).to_string()));
    let mut out = Vec::new();
    let (mut general, mut done) = (false, false);
    let mut seen_general = false;
    for line in config.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if general && !done {
                out.push(value.clone());
                done = true;
            }
            general = t == "[General]";
            seen_general |= general;
        }
        if t.starts_with("commands=") {
            if !done {
                out.push(value.clone());
                done = true;
            }
            continue;
        }
        out.push(line.to_owned());
    }
    if !done {
        if !seen_general {
            if !out.is_empty() && !out.last().is_some_and(|l| l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push("[General]".to_owned());
        }
        out.push(value);
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// A QSettings INI value as the string it holds: `"…"` with its escapes,
/// `@ByteArray(…)`, or bare.
pub(crate) fn qsettings_value(raw: &str) -> String {
    let inner = if let Some(b) = raw.strip_prefix("@ByteArray(").and_then(|r| r.strip_suffix(')')) {
        b
    } else if let Some(q) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        q
    } else {
        return raw.to_owned();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// A string as QSettings writes it in an INI file: quoted, `\` and `"`
/// escaped.
pub(crate) fn qsettings_quote(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn unquote(v: &str) -> String {
    qsettings_value(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_paired_phones_are_read_and_computers_left_out() {
        let trusted = "[c3dbc490e618422a996e6cd01abf2f96]\ncertificate=@ByteArray(x)\nname=Pixel 8\ntype=phone\n\n\
                       [638dd51c723f47c08fe089c1b9b7b6ab]\nname=Other laptop\ntype=laptop\n\n\
                       [aaaaaaaaaaaaaaaa]\nname=\"Tab, S9\"\ntype=tablet\n";
        let phones = phones_in(trusted);
        assert_eq!(phones, vec![("aaaaaaaaaaaaaaaa".to_owned(), "Tab, S9".to_owned()), ("c3dbc490e618422a996e6cd01abf2f96".to_owned(), "Pixel 8".to_owned())]);
    }

    #[test]
    fn golem_s_command_goes_in_and_out_and_the_owner_s_stay() {
        // As KDE Connect writes it (from a real dev box file).
        let before = "[General]\ncommands=\"{\\\"golem-mirror\\\":{\\\"name\\\":\\\"Mirror phone screen\\\",\\\"command\\\":\\\"/x/golem-mirror\\\"}}\"\n";
        assert!(commands_of(before).unwrap().contains_key("golem-mirror"));
        let on = with_command(before, true, "Unlock this computer");
        let c = commands_of(&on).unwrap();
        assert_eq!(c[KEY]["command"], COMMAND);
        assert_eq!(c[KEY]["name"], "Unlock this computer");
        assert!(c.contains_key("golem-mirror"), "the owner's command kept");
        assert_eq!(on.matches("commands=").count(), 1);
        let off = with_command(&on, false, "");
        let c = commands_of(&off).unwrap();
        assert!(!c.contains_key(KEY));
        assert!(c.contains_key("golem-mirror"));
    }

    #[test]
    fn a_device_with_no_list_gets_one() {
        let on = with_command("", true, "Desbloquear esta computadora");
        assert!(on.starts_with("[General]\ncommands=\""));
        assert_eq!(commands_of(&on).unwrap()[KEY]["name"], "Desbloquear esta computadora");
        // Another section first: [General] is added for it.
        let on = with_command("[Other]\nx=1\n", true, "U");
        assert!(on.contains("[Other]\nx=1\n\n[General]\ncommands="));
        assert!(commands_of(&on).unwrap().contains_key(KEY));
    }

    #[test]
    fn a_byte_array_value_is_read_too() {
        let cfg = "[General]\ncommands=@ByteArray({\"a\":{\"name\":\"A\",\"command\":\"true\"}})\n";
        assert!(commands_of(cfg).unwrap().contains_key("a"));
    }

    #[test]
    fn only_a_real_device_id_names_a_folder() {
        assert!(config_path("../../etc").is_none());
        assert!(config_path("abc").is_none());
        assert!(config_path("c3dbc490e618422a996e6cd01abf2f96").is_some());
    }
}

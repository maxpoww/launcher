//! GOLEM'S DIARY, read: what Golem did on this computer, when, why, and how
//! to undo it (Golem's `system/Modular/base/diary.nix` keeps it; the Golem
//! page shows it).
//!
//! The file is root's, one JSON object a line, and this computer's only.
//! Root's jobs write it through one program that only adds lines; the owner
//! reads it (let in by name on its folder, from the moment the system that
//! brought it is switched to). What is read here:
//!
//! - WHAT and WHY are English messages with holes (`{0}`, `{1}` …) and their
//!   values, exactly as the system's notices are kept. They are said in the
//!   shell's language from the system's own catalogues ([`Words`]), so a
//!   line reads in the language of today, not of the day it was written.
//! - UNDO is a KIND of a closed list ([`Undo`]), never a command: each kind
//!   is carried out by the way the owner already has (an app taken off the
//!   list, a hold ended), and a kind this dock does not know is no undo.
//!
//! Nothing in a line is trusted further than that: a line that is not an
//! entry is passed over, and an app's name is taken only in the shape the
//! app list itself takes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Where the system keeps it (`GOLEM_DIARY_DIR`: a test rig's own).
fn dir() -> PathBuf {
    std::env::var_os("GOLEM_DIARY_DIR").map_or_else(|| PathBuf::from("/var/lib/golem-diary"), PathBuf::from)
}

/// The most lines kept in memory: the newest. (The file turns over at 4 MB;
/// a page shows a screenful at a time.)
const KEEP: usize = 2000;
/// How much of each file is read: its END. The page is read on the dock's
/// own loop, and four megabytes parsed there is a stall the owner feels;
/// a quarter of one holds hundreds of lines and is read in a blink.
const TAIL: u64 = 256 * 1024;

/// Who did it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Who {
    /// Golem by itself: a schedule, an event.
    Golem,
    /// The owner asked.
    You,
    Ai,
}

/// How a line can be undone. A closed list: what is not on it is no undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Undo {
    /// Take the app off this computer again (its package's name).
    AppRemove(String),
    /// Put the app back.
    AppInstall(String),
    /// Stop holding the updates.
    HoldOff,
    /// Go back to the version before.
    GoBack,
}

/// One line of the diary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// When, in seconds since 1970.
    pub at: u64,
    /// Which of Golem's jobs ("apps", "update", "clean" …), as written.
    pub job: String,
    pub who: Who,
    /// False when it did not work.
    pub ok: bool,
    /// The message, in English with holes, and what fills them.
    pub what: String,
    pub values: Vec<String>,
    /// A second message, when a why was given.
    pub why: Option<String>,
    pub undo: Option<Undo>,
}

#[derive(Deserialize)]
struct RawUndo {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    at: u64,
    #[serde(default)]
    job: String,
    #[serde(default)]
    who: String,
    #[serde(default = "yes")]
    ok: bool,
    what: String,
    #[serde(default)]
    values: Vec<serde_json::Value>,
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    undo: Option<RawUndo>,
}

fn yes() -> bool {
    true
}

/// A package's name as the app list takes one, and nothing else.
fn is_app_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric()) && s.len() <= 200 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn undo_of(raw: RawUndo) -> Option<Undo> {
    match raw.kind.as_str() {
        "app-remove" if is_app_name(&raw.name) => Some(Undo::AppRemove(raw.name)),
        "app-install" if is_app_name(&raw.name) => Some(Undo::AppInstall(raw.name)),
        "hold-off" => Some(Undo::HoldOff),
        "go-back" => Some(Undo::GoBack),
        _ => None,
    }
}

/// One line. `None`: not an entry (not JSON, no message).
fn entry_of(line: &str) -> Option<Entry> {
    let raw: Raw = serde_json::from_str(line).ok()?;
    if raw.what.is_empty() {
        return None;
    }
    // A value is said as text whatever it was written as.
    let values = raw
        .values
        .into_iter()
        .map(|v| match v {
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        })
        .collect();
    Some(Entry {
        at: raw.at,
        job: raw.job,
        who: match raw.who.as_str() {
            "you" => Who::You,
            "ai" => Who::Ai,
            _ => Who::Golem,
        },
        ok: raw.ok,
        what: raw.what,
        values,
        why: raw.why.filter(|w| !w.is_empty()),
        undo: raw.undo.and_then(undo_of),
    })
}

/// The entries of a file's text, oldest first; what is not one is passed over.
pub(crate) fn parse(text: &str) -> Vec<Entry> {
    text.lines().filter_map(entry_of).collect()
}

/// How the diary stands on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum State {
    /// The system keeps none (an older system under a newer dock).
    #[default]
    Missing,
    /// It is there and this session may not read it yet.
    Shut,
    There,
}

/// What a look at the diary's files says without reading them: how it
/// stands, and each file's time and length (the older file first) — a
/// change of either means there is something new to read.
pub(crate) fn stamp() -> (State, [(u64, u64); 2]) {
    stamp_in(&dir())
}

fn stamp_in(dir: &Path) -> (State, [(u64, u64); 2]) {
    let mut files = [(0, 0); 2];
    if std::fs::metadata(dir).is_err() {
        return (State::Missing, files);
    }
    let mut state = State::There;
    for (slot, name) in files.iter_mut().zip(FILES) {
        match std::fs::metadata(dir.join(name)) {
            Ok(m) => {
                let secs = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                *slot = (secs, m.len());
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => state = State::Shut,
            Err(_) => {}
        }
    }
    (state, files)
}

/// The two files, the older first.
const FILES: [&str; 2] = ["diary.1.jsonl", "diary.jsonl"];

/// The END of a file as text (its last [`TAIL`] bytes, from the first whole
/// line in them), and whether there was more before it.
fn tail_of(path: &Path, tail: u64) -> Option<(String, bool)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let cut = len > tail;
    if cut {
        file.seek(SeekFrom::Start(len - tail)).ok()?;
    }
    let mut bytes = Vec::with_capacity(len.min(tail) as usize);
    file.take(tail).read_to_end(&mut bytes).ok()?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if cut {
        // (What comes before the first line break is the end of a line.)
        match text.find('\n') {
            Some(i) => {
                text.drain(..=i);
            }
            None => text.clear(),
        }
    }
    Some((text, cut))
}

/// The diary's newest lines, NEWEST FIRST — the end of the file and of the
/// one older file kept beside it — and whether there are older ones than
/// these. Empty where there is none, or where it cannot be read yet.
pub(crate) fn read() -> (Vec<Entry>, bool) {
    read_in(&dir(), TAIL)
}

fn read_in(dir: &Path, tail: u64) -> (Vec<Entry>, bool) {
    let mut all = Vec::new();
    let mut more = false;
    for name in FILES {
        if let Some((text, cut)) = tail_of(&dir.join(name), tail) {
            // (A cut in the newer file leaves out lines between the two.)
            if cut {
                all.clear();
                more = true;
            }
            all.extend(parse(&text));
        }
    }
    let from = all.len().saturating_sub(KEEP);
    more |= from > 0;
    let mut newest: Vec<Entry> = all.split_off(from);
    newest.reverse();
    (newest, more)
}

/// The system's own words in one language: its notices' catalogue (a flat
/// `{"English": "translation"}`), the same one `golem-say` reads.
#[derive(Debug, Default)]
pub(crate) struct Words(HashMap<String, String>);

impl Words {
    /// The catalogue for `tag` ("es_AR", "pt_PT", "de"): the tag whole, then
    /// its language. None found, or English: every message as written.
    pub(crate) fn load(tag: Option<&str>) -> Self {
        let dir = std::env::var_os("GOLEM_SAY_DIR").map_or_else(|| PathBuf::from("/etc/golem/say"), PathBuf::from);
        Self::load_in(&dir, tag)
    }

    fn load_in(dir: &Path, tag: Option<&str>) -> Self {
        let Some(tag) = tag.map(|t| t.split(['.', '@']).next().unwrap_or(""))
        else {
            return Self::default();
        };
        // (Only a tag's shape names a file.)
        let shaped = |t: &str| !t.is_empty() && t.len() <= 12 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let lang = tag.split('_').next().unwrap_or("");
        for name in [tag, lang] {
            if !shaped(name) || matches!(name, "C" | "POSIX" | "en") {
                continue;
            }
            let read = std::fs::read_to_string(dir.join(format!("{name}.json"))).ok().and_then(|t| serde_json::from_str::<HashMap<String, String>>(&t).ok());
            if let Some(map) = read {
                return Self(map);
            }
        }
        Self::default()
    }

    /// `message` in this language with its holes filled: `{0}` by the first
    /// value, and so on. A hole with no value stays as written, and a value
    /// that itself holds "{1}" is not filled again (one pass, as golem-say).
    pub(crate) fn say(&self, message: &str, values: &[String]) -> String {
        let text = self.0.get(message).filter(|t| !t.is_empty()).map_or(message, String::as_str);
        let mut out = String::with_capacity(text.len() + 16);
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            let digits = after.bytes().take_while(u8::is_ascii_digit).count();
            let closed = digits > 0 && after.as_bytes().get(digits) == Some(&b'}');
            let value = if closed { after[..digits].parse::<usize>().ok().and_then(|n| values.get(n)) } else { None };
            match value {
                Some(v) => {
                    out.push_str(v);
                    rest = &after[digits + 1..];
                }
                None => {
                    out.push('{');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }
}

impl Entry {
    /// What happened, as the owner reads it.
    pub(crate) fn said(&self, words: &Words) -> String {
        words.say(&self.what, &self.values)
    }

    /// Why, when a why was given.
    pub(crate) fn why_said(&self, words: &Words) -> Option<String> {
        self.why.as_ref().map(|w| words.say(w, &[]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINES: &str = concat!(
        r#"{"v":1,"at":1795560000,"job":"apps","who":"you","ok":true,"what":"Installed {0}","values":["steam"],"undo":{"kind":"app-remove","name":"steam"}}"#,
        "\n",
        r#"{"v":1,"at":1795560100,"job":"update","who":"golem","ok":false,"what":"The update could not be made","values":[],"why":"It tries again every day"}"#,
        "\n",
        "not json at all\n",
        r#"{"what": 5}"#,
        "\n",
        r#"[1, 2]"#,
        "\n",
        r#"{"at":1795560200,"what":"Updates are held for two weeks","who":"you","undo":{"kind":"hold-off"}}"#,
        "\n",
    );

    /// The lines the system's own writer makes are read whole; what is not
    /// an entry is passed over.
    #[test]
    fn the_diarys_lines_are_read() {
        let entries = parse(LINES);
        assert_eq!(entries.len(), 3);
        let first = &entries[0];
        assert_eq!((first.at, first.job.as_str(), first.who, first.ok), (1_795_560_000, "apps", Who::You, true));
        assert_eq!(first.undo, Some(Undo::AppRemove("steam".into())));
        assert_eq!(first.why, None);
        let second = &entries[1];
        assert_eq!((second.who, second.ok, second.undo.clone()), (Who::Golem, false, None));
        assert_eq!(second.why.as_deref(), Some("It tries again every day"));
        // A line with less said: it worked, Golem did it, no job named.
        assert_eq!((entries[2].ok, entries[2].who, entries[2].undo.clone()), (true, Who::You, Some(Undo::HoldOff)));
    }

    /// An undo is one of the kinds this dock has a way for, and an app's
    /// name is a package's name or the line has no undo.
    #[test]
    fn an_undo_is_a_kind_of_the_closed_list() {
        let undo = |kind: &str, name: &str| parse(&format!(r#"{{"what":"x","undo":{{"kind":"{kind}","name":"{name}"}}}}"#)).pop().and_then(|e| e.undo);
        assert_eq!(undo("app-install", "kdePackages.kdenlive"), Some(Undo::AppInstall("kdePackages.kdenlive".into())));
        assert_eq!(undo("go-back", "ignored"), Some(Undo::GoBack));
        for (kind, name) in [("run", "reboot"), ("app-remove", "steam; reboot"), ("app-remove", "../../etc/passwd"), ("app-remove", ""), ("app-remove", "-rf"), ("app-remove", "a b"), ("", "steam")] {
            assert_eq!(undo(kind, name), None, "{kind:?} {name:?}");
        }
    }

    #[test]
    fn the_newest_line_is_read_first_from_both_files() {
        let dir = std::env::temp_dir().join(format!("waverunner-diary-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        std::fs::write(dir.join("diary.1.jsonl"), "{\"at\":1,\"what\":\"older file\"}\n").expect("written");
        std::fs::write(dir.join("diary.jsonl"), "{\"at\":2,\"what\":\"first\"}\n{\"at\":3,\"what\":\"last\"}\n").expect("written");
        let (entries, more) = read_in(&dir, TAIL);
        let what: Vec<String> = entries.into_iter().map(|e| e.what).collect();
        assert_eq!(what, ["last", "first", "older file"]);
        assert!(!more, "everything there is was read");
        assert_eq!(read_in(&dir.join("nowhere"), TAIL), (Vec::new(), false));
        // How it stands, without reading it: there, each file's length known.
        let (state, files) = stamp_in(&dir);
        assert_eq!(state, State::There);
        assert_eq!((files[0].1, files[1].1), (29, 47));
        assert_eq!(stamp_in(&dir.join("nowhere")).0, State::Missing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only a file's END is read: a long diary costs the page no more than a
    /// short one, the line the cut falls in is left out whole, and the page
    /// is told there is more.
    #[test]
    fn a_long_diary_is_read_from_its_end() {
        let dir = std::env::temp_dir().join(format!("waverunner-diary-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        std::fs::write(dir.join("diary.1.jsonl"), "{\"at\":1,\"what\":\"older file\"}\n").expect("written");
        let lines: String = (0..200).map(|i| format!("{{\"at\":{},\"what\":\"line {i}\"}}\n", 100 + i)).collect();
        std::fs::write(dir.join("diary.jsonl"), &lines).expect("written");
        // A tail that ends in the middle of a line: 10 whole lines and a part.
        let ten = lines.lines().rev().take(10).map(|l| l.len() as u64 + 1).sum::<u64>();
        let (entries, more) = read_in(&dir, ten + 7);
        let what: Vec<&str> = entries.iter().map(|e| e.what.as_str()).collect();
        assert_eq!(what.len(), 10, "{what:?}");
        assert_eq!((what[0], what[9]), ("line 199", "line 190"));
        assert!(more, "there are older lines than these");
        // (The older file is not put after a cut: lines would be missing between.)
        assert!(!what.contains(&"older file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Said in the shell's language from the system's catalogue, the holes
    /// filled once; with no catalogue, as written.
    #[test]
    fn a_line_is_said_in_the_owners_language() {
        let dir = std::env::temp_dir().join(format!("waverunner-say-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        std::fs::write(dir.join("es.json"), r#"{"Installed {0}": "Se instaló {0}", "It tries again every day": "Lo vuelve a intentar cada día", "Empty": ""}"#).expect("written");
        let entries = parse(LINES);
        let es = Words::load_in(&dir, Some("es_AR.UTF-8"));
        assert_eq!(entries[0].said(&es), "Se instaló steam");
        assert_eq!(entries[1].why_said(&es).as_deref(), Some("Lo vuelve a intentar cada día"));
        assert_eq!(entries[1].said(&es), "The update could not be made", "a message the catalogue lacks is said as written");
        assert_eq!(es.say("Empty", &[]), "Empty", "an empty translation is none");
        for tag in [None, Some("C"), Some("en_US.UTF-8"), Some("de_DE"), Some("../../etc/passwd")] {
            assert_eq!(entries[0].said(&Words::load_in(&dir, tag)), "Installed steam", "{tag:?}");
        }
        // Holes: one pass; a hole with no value, and what is no hole, stay.
        let plain = Words::default();
        let v = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(plain.say("{0} and {1}", &v(&["{1}", "b"])), "{1} and b");
        assert_eq!(plain.say("{0} {2} {x} {} {10", &v(&["a"])), "a {2} {x} {} {10");
        assert_eq!(plain.say("ñ{0}é", &v(&["ü"])), "ñüé");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

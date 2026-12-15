//! What is ON the card: the items, how they are kept on disk, how a text is
//! wrapped, and what each one offers when it is dragged out.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use crate::i18n::tr;

/// A text keeps this many lines on the card; the whole of it still leaves
/// with a drag.
pub(super) const MAX_LINES: usize = 6;

/// The largest drop read into memory (a picture out of a web page).
pub(super) const DROP_MAX: u64 = 48 * 1024 * 1024;

pub(super) const URI_LIST: &str = "text/uri-list";

pub(super) const TEXT_MIMES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];

pub(super) const IMAGE_MIMES: [(&str, &str); 6] = [
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/webp", "webp"),
    ("image/gif", "gif"),
    ("image/bmp", "bmp"),
    ("image/svg+xml", "svg"),
];

pub(super) const ITEMS_FILE: &str = "card.json";

/// Where pictures that came as pixels are kept (under the data directory).
pub(super) const PICTURES_DIR: &str = "card";

/// What an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Text,
    Image,
    File,
    Folder,
    /// A voice note: `path` is its recording, `aspect` holds how many
    /// seconds it lasts.
    Voice,
}

impl Kind {
    /// The word over the item (a text has none), in English: it is said in
    /// the shell's language, in capitals, where it is drawn (`view::shown_word`).
    pub(super) fn word(self) -> Option<&'static str> {
        match self {
            Kind::Text => None,
            Kind::Image => Some("Image"),
            Kind::File => Some("File"),
            Kind::Folder => Some("Folder"),
            Kind::Voice => None,
        }
    }
}

/// One thing on the card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Item {
    pub id: u64,
    pub kind: Kind,
    /// A text: the text. Anything else: the line shown under the kind word
    /// (the name and the size).
    pub body: String,
    /// The file, folder or picture on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// A picture's width over its height (0 = not known).
    #[serde(default)]
    pub aspect: f32,
    /// The picture is the card's own copy (it came as pixels): it goes
    /// with the item.
    #[serde(default)]
    pub owned: bool,
    /// When it was put on the card (seconds since 1970; 0 = not known),
    /// and the app it came from (its window class) — kept with the item
    /// so what is remembered can say where and when it is from.
    #[serde(default)]
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// AN ITEM MADE OF SEVERAL THINGS (Max, 2026-10-10: *"the card format
    /// should respect the order, text (if i write) then image, then i write
    /// a little more, then a pdf"*): its parts, in the order they were put
    /// in — each one an item of its own kind (a text, a picture, a file, a
    /// voice note). Empty for a plain item. With parts, `body` is their
    /// words run together (what a search looks through, what a click on
    /// the whole pastes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Item>,
    /// A voice note that is a part of an item: what is said in it, once it
    /// has been written out (when its item was opened).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// Who put it there when it was not the owner's own hand, and what it
    /// is in a PROJECT (`Mark`). `None` for everything the owner keeps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<Mark>,
}

/// PROJECTS (Max, 2026-12-01: "a place with the prompts and a short resume
/// or something like that, something that add structure to the projects that
/// i can check to know how the project is going"): a session can be a
/// project, followed by the owner AND the agent working on it. Every item an
/// agent writes says so — the owner always sees whose words are whose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Mark {
    /// Who wrote it: an agent's name ("Claude"). `None` = the owner (a
    /// prompt they typed to the agent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// What it is in the project.
    pub role: Role,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Role {
    /// How the project stands: ONE a project, first in its list, rewritten
    /// in place by its agent whenever something changes.
    Status,
    /// What the owner asked the agent, as it was typed.
    Prompt,
    /// A step the agent says (it landed, it was pushed, it waits on you).
    Note,
}

impl Mark {
    /// The line at an item's foot: who and when ("Claude · status · 14:21",
    /// "You · 14:21").
    pub(super) fn note(&self, when: &str) -> String {
        let who = self.by.clone().unwrap_or_else(|| tr("You").to_owned());
        match self.role {
            Role::Status => format!("{who} · {} · {when}", tr("status")),
            Role::Prompt | Role::Note => format!("{who} · {when}"),
        }
    }
}

/// What makes a session a project: the agent conversations whose prompts
/// land in it (each agent's own id for one — Claude Code's session id).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Project {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<String>,
}

impl Item {
    /// The words of `parts` run together: a composed item's `body`.
    pub(super) fn words_of(parts: &[Item]) -> String {
        parts
            .iter()
            .filter(|p| p.kind == Kind::Text)
            .map(|p| p.body.trim())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// A session: one working set of things, named after the window it was
/// started in. MEMORY is the list of them all; each window shows the one it
/// was given (Max, 2026-10-09: *"if i start a new session, it takes the name
/// of the current window and appears on memory right away"*).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Past {
    pub id: u64,
    /// When it was started (seconds since 1970).
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub items: Vec<Item>,
    /// It is a PROJECT (see `Mark`): its status first, the owner's prompts
    /// and its agent's notes after, oldest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Project>,
    /// Where it was PASTED WHOLE ("Paste all": into an agent's window,
    /// most often), newest last: what crossed, where to and when.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handed: Vec<Handed>,
}

/// One "Paste all" of a session: the window it went into (its title as the
/// card names windows, else its app), when, and how many items went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Handed {
    pub to: String,
    pub at: u64,
    pub items: u32,
}

/// How many "Paste all"s a session remembers.
pub(super) const HANDED_MAX: usize = 20;

impl Past {
    /// A project's status, when it has one (its first item).
    pub(super) fn status(&self) -> Option<&Item> {
        self.items.first().filter(|it| is_status(it))
    }
}

/// Whether `item` is a project's status.
pub(super) fn is_status(item: &Item) -> bool {
    item.mark.as_ref().is_some_and(|m| m.role == Role::Status)
}

/// Everything the card keeps, as it is on disk: the sessions (newest
/// first), the pinned items, and which session each window TITLE was given
/// (so the window of a task finds its session again another day). `items`
/// is the one list of before there were sessions; it is read into a session
/// of its own and written empty.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Saved {
    pub next_id: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
    #[serde(default)]
    pub pinned: Vec<Item>,
    /// The words looked up in the dictionary: each an item, its entries
    /// its parts. They stay until removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looked: Vec<Item>,
    /// The things translated: each an item, its translation its last part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub translated: Vec<Item>,
    #[serde(default)]
    pub memory: Vec<Past>,
    #[serde(default)]
    pub titles: std::collections::HashMap<String, u64>,
    /// Prompts of agent conversations that no project holds yet, by the
    /// conversation's id: they move into the project the conversation is
    /// given (`card project attach`). Never shown; the oldest go first.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub loose: std::collections::HashMap<String, Vec<Item>>,
    /// How big the items are drawn (0 = never set: as designed).
    #[serde(default)]
    pub zoom: f32,
    /// The emoji used lately, the latest first (the picker shows them
    /// before the rest).
    #[serde(default)]
    pub emoji: Vec<String>,
}

/// The seconds since 1970, now.
pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A memory as ONE row of Memory's page, as a messenger lists a chat: its
/// name on the first line, the last thing in it on the second. (A row is
/// drawn from an item whose id is the memory's and whose time is its last
/// thing's.)
pub(super) fn session_row(session: &Past) -> Item {
    let name = session
        .name
        .clone()
        .unwrap_or_else(|| tr("Untitled").to_owned());
    // (A project's second line is how it stands: its status's first line.)
    let shown = session.status().or(session.items.last());
    let last = match shown {
        Some(item) if item.kind == Kind::Voice => tr("Voice note").to_owned(),
        Some(item) => item
            .body
            .trim()
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_owned(),
        None => tr("Nothing yet").to_owned(),
    };
    Item {
        id: session.id,
        kind: Kind::Text,
        body: format!("{name}\n{last}"),
        path: None,
        aspect: 0.0,
        owned: false,
        at: session
            .items
            .last()
            .map_or(session.at, |it| it.at.max(session.at)),
        from: None,
        parts: Vec::new(),
        said: None,
        // (A project's row is marked so it is drawn as one: its status under
        // its name.)
        mark: session.project.as_ref().map(|_| Mark {
            by: None,
            role: Role::Status,
        }),
    }
}

/// When `at` was, next to `now`, as SHORT as it can be said (Max,
/// 2026-10-10): today the time ("14:21"); the last six days "1d ago"; then
/// the date and the time ("8/30 10:30"), with the year only when it is
/// another one ("9/25/25 12:15"). Local time. The month comes first where
/// the system's language writes it so (`month_first`).
pub(crate) fn when_text(at: u64, now: u64) -> String {
    when_text_in(at, now, month_first())
}

/// Whether dates are written month first here: the United States' way
/// (`en_US`, and the bare C locale); everywhere else the day comes first.
fn month_first() -> bool {
    let locale = ["LC_ALL", "LC_TIME", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default();
    locale.is_empty() || locale.starts_with("en_US") || locale == "C" || locale == "POSIX"
}

fn when_text_in(at: u64, now: u64, month_first: bool) -> String {
    if at == 0 {
        return String::new();
    }
    let local = |secs: u64| -> Option<libc::tm> {
        let secs = secs as libc::time_t;
        // SAFETY: `localtime_r` fills a caller-owned `tm` from a valid `time_t`.
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            (!libc::localtime_r(&secs, &mut tm).is_null()).then_some(tm)
        }
    };
    let (Some(then), Some(today)) = (local(at), local(now)) else {
        return String::new();
    };
    let hm = format!("{:02}:{:02}", then.tm_hour, then.tm_min);
    // Whole days between the two, by the calendar (midnight to midnight).
    let midnight = |secs: u64, tm: &libc::tm| {
        secs as i64 - (tm.tm_hour as i64 * 3600 + tm.tm_min as i64 * 60 + tm.tm_sec as i64)
    };
    let days = ((midnight(now, &today) - midnight(at, &then)) as f64 / 86_400.0).round() as i64;
    if days <= 0 {
        return hm;
    }
    if days < 7 {
        return crate::i18n::fill(tr("{days}d ago"), &[("days", &days)]);
    }
    let (month, day) = (then.tm_mon + 1, then.tm_mday);
    let date = if month_first {
        format!("{month}/{day}")
    } else {
        format!("{day}/{month}")
    };
    if then.tm_year == today.tm_year {
        format!("{date} {hm}")
    } else {
        format!("{date}/{:02} {hm}", (then.tm_year + 1900) % 100)
    }
}

/// What a drag out hands over for one type.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Payload {
    Bytes(Vec<u8>),
    /// The file's own bytes, read when asked for.
    File(PathBuf),
}

/// Break `text` into lines of at most `cols` characters: its own line
/// breaks are kept, a long line breaks at its last space (mid-word where
/// there is none), a line's indentation survives. At most `max` lines; the
/// last ends in "…" when more was left.
pub(crate) fn wrap(text: &str, cols: usize, max: usize) -> Vec<String> {
    let cols = cols.max(4);
    let text = text.replace('\t', "    ");
    let mut out: Vec<String> = Vec::new();
    let mut cut = false;
    'lines: for raw in text.trim_end().split('\n') {
        let chars: Vec<char> = raw.trim_end().chars().collect();
        if chars.is_empty() {
            if out.len() >= max {
                cut = true;
                break;
            }
            out.push(String::new());
            continue;
        }
        let mut start = 0;
        while start < chars.len() {
            if out.len() >= max {
                cut = true;
                break 'lines;
            }
            let mut end = (start + cols).min(chars.len());
            if end < chars.len() && chars[end] != ' ' {
                if let Some(space) = (start + 1..end).rev().find(|&i| chars[i] == ' ') {
                    end = space;
                }
            }
            out.push(
                chars[start..end]
                    .iter()
                    .collect::<String>()
                    .trim_end()
                    .to_owned(),
            );
            start = end;
            while start < chars.len() && chars[start] == ' ' {
                start += 1;
            }
        }
    }
    if cut {
        if let Some(last) = out.last_mut() {
            let mut kept: String = last.chars().take(cols.saturating_sub(1)).collect();
            kept.push('…');
            *last = kept;
        }
    }
    out
}

/// Break `text` into the lines of a box `cols` characters wide, as RANGES
/// of its characters (start, end): its own line breaks end a line (the
/// break itself is in no line), a long line breaks after its last space
/// (mid-word where there is none). Unlike [`wrap`] nothing is trimmed or
/// dropped, so a place in a line is a place in the text — what a writing
/// cursor needs. A text that ends in a line break has an empty last line.
#[cfg(test)]
pub(crate) fn wrap_spans(text: &str, cols: usize) -> Vec<(usize, usize)> {
    wrap_spans_by(text, cols.max(4) as f32, |_| 1.0)
}

/// The same, by MEASURE: a line holds as many characters as fit in `room`,
/// each as wide as `width` says. (The input box breaks its lines by the
/// real widths of its letters — by a count of them it broke early and left
/// room unused at the right: Max, 2026-10-09.) A line always takes at
/// least one character.
pub(crate) fn wrap_spans_by(
    text: &str,
    room: f32,
    mut width: impl FnMut(char) -> f32,
) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut start = 0;
    loop {
        let end = (start..chars.len())
            .find(|&i| chars[i] == '\n')
            .unwrap_or(chars.len());
        if start == end {
            spans.push((start, end));
        }
        let mut at = start;
        while at < end {
            // As far as fits…
            let mut to = at;
            let mut used = 0.0;
            while to < end {
                let w = width(chars[to]);
                if to > at && used + w > room {
                    break;
                }
                used += w;
                to += 1;
            }
            // …and back to after the last space, if the line was cut.
            if to < end {
                if let Some(space) = (at + 1..=to).rev().find(|&i| chars[i - 1] == ' ') {
                    to = space;
                }
            }
            spans.push((at, to));
            at = to;
        }
        if end == chars.len() {
            return spans;
        }
        start = end + 1;
    }
}

/// What a local path is to the card.
pub(crate) fn kind_of(path: &Path) -> Kind {
    if path.is_dir() {
        Kind::Folder
    } else if crate::files::file_asset_name(&path.to_string_lossy()) == "asset-image" {
        Kind::Image
    } else {
        Kind::File
    }
}

/// What the card keeps of a file, a folder or a picture: read from the disk,
/// which can be slow (a folder is counted; a phone's storage answers when it
/// pleases) — so never on the loop (`App::card_add_paths`).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Facts {
    pub kind: Kind,
    pub body: String,
    pub path: String,
    pub aspect: f32,
}

/// Read `path`'s facts; `None` if it is not there.
pub(super) fn facts(path: &Path) -> Option<Facts> {
    if !path.exists() {
        return None;
    }
    let kind = kind_of(path);
    Some(Facts {
        kind,
        body: file_body(path),
        path: path.to_string_lossy().into_owned(),
        aspect: if kind == Kind::Image {
            aspect_of(path)
        } else {
            0.0
        },
    })
}

/// The line under a file's kind word: its name, and its size (a folder:
/// how many things are in it).
pub(super) fn file_body(path: &Path) -> String {
    let name = path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    let Ok(meta) = std::fs::metadata(path) else {
        return name;
    };
    if meta.is_dir() {
        match std::fs::read_dir(path) {
            Ok(dir) => {
                let n = dir.count();
                if n == 1 {
                    crate::i18n::fill(tr("{name}/ · 1 item"), &[("name", &name)])
                } else {
                    crate::i18n::fill(tr("{name}/ · {n} items"), &[("name", &name), ("n", &n)])
                }
            }
            Err(_) => format!("{name}/"),
        }
    } else {
        format!("{name} · {}", size_text(meta.len()))
    }
}

/// A file's size as the mockup writes it: "9.8 KB", "2.4 MB".
pub(crate) fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// A picture's width over its height, from the file's header.
pub(super) fn aspect_of(path: &Path) -> f32 {
    match image::image_dimensions(path) {
        Ok((w, h)) if w > 0 && h > 0 => w as f32 / h as f32,
        _ => 0.0,
    }
}

/// The first of our text types among `mimes`.
pub(crate) fn text_mime(mimes: &[String]) -> Option<&'static str> {
    TEXT_MIMES
        .into_iter()
        .find(|t| mimes.iter().any(|m| m == t))
}

/// The first of our picture types among `mimes`, and its file extension.
pub(crate) fn image_mime(mimes: &[String]) -> Option<(&'static str, &'static str)> {
    IMAGE_MIMES
        .into_iter()
        .find(|(t, _)| mimes.iter().any(|m| m == t))
}

/// The picture type a file's name says it is.
pub(super) fn mime_of(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    let ext = if ext == "jpeg" { "jpg".to_owned() } else { ext };
    IMAGE_MIMES
        .into_iter()
        .find(|(_, e)| *e == ext)
        .map(|(t, _)| t)
}

/// The types a drag of `item` offers, the richest first: a file as a list
/// of URIs (and a picture as its own pixels), then its path as text; a
/// text as text.
pub(crate) fn out_mimes(item: &Item) -> Vec<&'static str> {
    let mut mimes = Vec::new();
    if let Some(path) = item.path.as_deref() {
        mimes.push(URI_LIST);
        if item.kind == Kind::Image {
            if let Some(mime) = mime_of(path) {
                mimes.push(mime);
            }
        }
    }
    mimes.extend(TEXT_MIMES);
    mimes
}

/// What `item` hands over as `mime` (`None`: a type it never offered).
pub(crate) fn payload(item: &Item, mime: &str) -> Option<Payload> {
    match item.path.as_deref() {
        Some(path) if mime == URI_LIST => Some(Payload::Bytes(
            format!("{}\r\n", crate::desktop::file_uri(path)).into_bytes(),
        )),
        Some(path) if item.kind == Kind::Image && mime_of(path) == Some(mime) => {
            Some(Payload::File(PathBuf::from(path)))
        }
        Some(path) if TEXT_MIMES.contains(&mime) => Some(Payload::Bytes(path.as_bytes().to_vec())),
        None if TEXT_MIMES.contains(&mime) => Some(Payload::Bytes(item.body.as_bytes().to_vec())),
        _ => None,
    }
}

/// The name at the end of the first remote address in a URI list (a
/// picture dragged out of a web page says where it came from).
pub(super) fn remote_name(list: &str) -> Option<String> {
    let url = list
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("http://") || l.starts_with("https://"))?;
    let path = url.split(['?', '#']).next()?;
    let name = path.rsplit('/').next().filter(|n| !n.is_empty())?;
    Some(
        crate::trash::decode_path(name)
            .to_string_lossy()
            .into_owned(),
    )
}

pub(super) fn load() -> Saved {
    crate::persist::read_json(&crate::persist::data_path(ITEMS_FILE)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: u64, body: &str) -> Item {
        Item {
            id,
            kind: Kind::Text,
            body: body.to_owned(),
            path: None,
            aspect: 0.0,
            owned: false,
            at: 0,
            from: None,
            parts: Vec::new(),
            said: None,
            mark: None,
        }
    }

    fn file(id: u64, kind: Kind, path: &str) -> Item {
        Item {
            id,
            kind,
            body: path.rsplit('/').next().unwrap_or(path).to_owned(),
            path: Some(path.to_owned()),
            aspect: 1.5,
            owned: false,
            at: 0,
            from: None,
            parts: Vec::new(),
            said: None,
            mark: None,
        }
    }

    #[test]
    fn wrap_breaks_at_spaces_keeps_line_breaks_and_indentation() {
        assert_eq!(wrap("one two three", 7, 9), ["one two", "three"]);
        assert_eq!(wrap("a\n\n  b", 10, 9), ["a", "", "  b"]);
        // No space to break at: mid-word.
        assert_eq!(wrap("abcdefghij", 4, 9), ["abcd", "efgh", "ij"]);
    }

    #[test]
    fn wrap_stops_at_the_cap_with_an_ellipsis() {
        let lines = wrap("1\n2\n3\n4", 10, 2);
        assert_eq!(lines, ["1", "2…"]);
        assert_eq!(wrap("1\n2", 10, 2), ["1", "2"]);
    }

    #[test]
    fn a_text_goes_out_as_text_and_a_picture_as_file_pixels_and_path() {
        let t = text(1, "hello");
        assert_eq!(out_mimes(&t), TEXT_MIMES.to_vec());
        assert_eq!(
            payload(&t, "text/plain"),
            Some(Payload::Bytes(b"hello".to_vec()))
        );
        assert_eq!(payload(&t, URI_LIST), None);

        let p = file(2, Kind::Image, "/tmp/a b.JPEG");
        assert_eq!(out_mimes(&p)[..2], [URI_LIST, "image/jpeg"]);
        assert_eq!(
            payload(&p, URI_LIST),
            Some(Payload::Bytes(b"file:///tmp/a%20b.JPEG\r\n".to_vec()))
        );
        assert_eq!(
            payload(&p, "image/jpeg"),
            Some(Payload::File(PathBuf::from("/tmp/a b.JPEG")))
        );
        assert_eq!(payload(&p, "image/png"), None);
        assert_eq!(
            payload(&p, "UTF8_STRING"),
            Some(Payload::Bytes(b"/tmp/a b.JPEG".to_vec()))
        );

        // A plain file never offers pixels.
        let f = file(3, Kind::File, "/tmp/notes.png.txt");
        assert_eq!(out_mimes(&f)[0], URI_LIST);
        assert!(!out_mimes(&f).contains(&"image/png"));
    }

    #[test]
    fn sizes_read_as_the_mockup_writes_them() {
        assert_eq!(size_text(6), "6 B");
        assert_eq!(size_text(10_035), "9.8 KB");
        assert_eq!(size_text(2_516_582), "2.4 MB");
        assert_eq!(size_text(29_360_128), "28.0 MB");
        assert_eq!(size_text(4_402_341_478), "4.1 GB");
    }

    #[test]
    fn a_drop_is_read_as_its_richest_type() {
        let m = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            text_mime(&m(&["STRING", "text/plain;charset=utf-8"])),
            Some("text/plain;charset=utf-8")
        );
        assert_eq!(text_mime(&m(&["text/html"])), None);
        assert_eq!(
            image_mime(&m(&["text/html", "image/jpeg"])),
            Some(("image/jpeg", "jpg"))
        );
    }

    #[test]
    fn a_web_picture_is_named_after_the_end_of_its_address() {
        assert_eq!(
            remote_name("https://upload.example.org/a/Nokota%20Horses.jpg?w=500\r\n").as_deref(),
            Some("Nokota Horses.jpg")
        );
        assert_eq!(remote_name("file:///home/x/a.png"), None);
    }

    #[test]
    fn the_list_survives_the_disk() {
        let saved = Saved {
            next_id: 9,
            items: vec![text(1, "a\nb"), file(2, Kind::Folder, "/tmp/d")],
            pinned: vec![text(3, "me@example.org")],
            looked: Vec::new(),
            translated: Vec::new(),
            titles: [("Golem new feature".to_owned(), 4)].into(),
            zoom: 1.2,
            emoji: vec!["👍".to_owned()],
            loose: Default::default(),
            memory: vec![Past {
                id: 4,
                at: 1_700_000_000,
                name: None,
                items: vec![text(5, "old")],
                project: None,
                handed: Vec::new(),
            }],
        };
        let json = serde_json::to_string(&saved).unwrap();
        let back: Saved = serde_json::from_str(&json).unwrap();
        assert_eq!(back.items, saved.items);
        assert_eq!(back.next_id, 9);
        // (A list saved while the width was kept in it still reads.)
        let old: Saved = serde_json::from_str(r#"{"next_id":1,"items":[],"width":400.0}"#).unwrap();
        assert_eq!(old.next_id, 1);
        // A text has no path on disk at all.
        assert!(!json.contains("\"path\":null"));
    }

    #[test]
    fn a_card_file_from_before_memory_still_reads() {
        let saved: Saved =
            serde_json::from_str(r#"{"next_id":3,"items":[{"id":1,"kind":"text","body":"a"}]}"#)
                .unwrap();
        assert_eq!(saved.items.len(), 1);
        assert!(saved.pinned.is_empty() && saved.memory.is_empty());
        assert_eq!(saved.items[0].at, 0);
    }

    #[test]
    fn a_memory_reads_as_its_name_and_its_last_thing() {
        let mut last = text(2, "the last one\nsecond line");
        last.at = 1_700_000_500;
        let session = Past {
            id: 9,
            at: 1_700_000_000,
            name: Some("Golem new feature".to_owned()),
            items: vec![text(1, "first"), last],
            project: None,
            handed: Vec::new(),
        };
        let row = session_row(&session);
        assert_eq!((row.id, row.at), (9, 1_700_000_500));
        assert_eq!(row.body, "Golem new feature\nthe last one");
        let empty = Past {
            name: None,
            items: vec![],
            ..session
        };
        assert_eq!(session_row(&empty).body, "Untitled\nNothing yet");
        assert_eq!(session_row(&empty).at, 1_700_000_000);
    }

    #[test]
    fn a_time_is_said_as_short_as_it_can_be() {
        let now = 1_700_000_000;
        let today = when_text_in(now - 60, now, true);
        // (Unless the minute before crossed midnight where this runs.)
        assert!(
            today.len() == 5 && today.as_bytes()[2] == b':' || today == "1d ago",
            "{today}"
        );
        // The last six days by their count, then the date with its time…
        assert_eq!(when_text_in(now - 3 * 86_400, now, true), "3d ago");
        let old = when_text_in(now - 40 * 86_400, now, true);
        assert!(
            old.contains('/') && old.contains(':') && old.matches('/').count() == 1,
            "{old}"
        );
        // …and its year too when it is another one.
        let older = when_text_in(now - 400 * 86_400, now, true);
        assert_eq!(older.matches('/').count(), 2, "{older}");
        // Day first where that is how it is written.
        let (us, eu) = (
            when_text_in(now - 40 * 86_400, now, true),
            when_text_in(now - 40 * 86_400, now, false),
        );
        let swap = |s: &str| {
            let (date, time) = s.split_once(' ').unwrap();
            let (a, b) = date.split_once('/').unwrap();
            format!("{b}/{a} {time}")
        };
        assert_eq!(swap(&us), eu);
        assert_eq!(when_text(0, now), "");
    }

    #[test]
    fn a_box_of_text_is_lines_that_keep_every_character() {
        // Its own breaks end a line; a long line breaks after a space.
        assert_eq!(wrap_spans("ab\ncd", 10), [(0, 2), (3, 5)]);
        assert_eq!(wrap_spans("one two three", 8), [(0, 8), (8, 13)]);
        // No space to break at: mid-word.
        assert_eq!(wrap_spans("abcdefghij", 4), [(0, 4), (4, 8), (8, 10)]);
        // Nothing is one empty line; a trailing break opens another.
        assert_eq!(wrap_spans("", 10), [(0, 0)]);
        assert_eq!(wrap_spans("ab\n", 10), [(0, 2), (3, 3)]);
        assert_eq!(wrap_spans("a\n\nb", 10), [(0, 1), (2, 2), (3, 4)]);
        // By measure: narrow letters fit more to a line than wide ones.
        let w = |c: char| if c == 'i' { 1.0 } else { 3.0 };
        assert_eq!(wrap_spans_by("iiiiiiii", 6.0, w), [(0, 6), (6, 8)]);
        assert_eq!(wrap_spans_by("mmmm", 6.0, w), [(0, 2), (2, 4)]);
        // A letter wider than the box still takes a line of its own.
        assert_eq!(wrap_spans_by("mm", 1.0, w), [(0, 1), (1, 2)]);
    }
}

//! PROJECTS ON THE CARD (Max, 2026-12-01: "we have several projects at the
//! same time happening… a place with the prompts and a short resume or
//! something like that, something that add structure to the projects that i
//! can check to know how the project is going"). A project is a session of
//! the card's Memory with a `Project` on it: its STATUS first — written by
//! its agent and rewritten in place —, then the owner's PROMPTS as they were
//! typed and the agent's NOTES, oldest first. Every item an agent writes
//! carries a `Mark` with its name, so the owner always sees whose words are
//! whose. Memory's row of a project shows its status's first line.
//!
//! The verbs (`waverunner-ctl card project …`) are how an agent, and a hook
//! on the owner's prompts, reach it. The reading ones ANSWER (`ipc::reply`:
//! JSON on one line) and nothing a verb carries goes to the log:
//!
//! ```text
//! list                              the projects: id, name, status's first line, when it moved
//! show <project>                    one project whole: its status and every item
//! new <name…>                       a new project (answers its id)
//! status <project> <text>           its status, written again (its agent's)
//! note <project> <text>             a step its agent says
//! prompt <thread> [@<secs>] <text>  a prompt the owner typed in agent conversation <thread>
//! attach <project> <thread>         that conversation's prompts land here (its loose ones move in)
//! rename <project> <name…>          its name
//! remove <project> <item>           one of its notes or prompts goes (by its id, from `show`)
//! ```
//!
//! `<project>` is its id, or its name written any way as long as the letters
//! and digits are the same ("lock-screen", "LockScreen" = "Lock screen"). In a
//! text, `\n` is a line break and `\\` a backslash: the command travels as
//! one line. A prompt of a conversation no project holds yet waits in
//! `Card::loose`, out of sight, until the conversation is attached.
//!
//! A prompt also tells WHICH WINDOW the conversation is in: it was typed a
//! moment ago in the focused one, so a terminal's (or a code editor's)
//! window that has the focus when it arrives works with the project from
//! then on — the card opens on it there, and the bar's pill says its status.

use serde_json::{json, Value};

use super::model::{is_status, now_secs, session_row, Item, Kind, Mark, Project, Role};
use super::{Card, Page};
use crate::App;

/// Who writes a status or a note when the verb does not say (`by:<Name>`
/// first). The agent this was built with.
const AGENT: &str = "Claude";

/// The longest a prompt is kept (the rest is cut, marked with "…"); a
/// status and a note.
const PROMPT_MAX: usize = 4000;
const STATUS_MAX: usize = 2000;
const NOTE_MAX: usize = 2000;

/// How many conversations' prompts wait for a project, and how many each.
const LOOSE_THREADS: usize = 30;
const LOOSE_EACH: usize = 60;

const USAGE: &str = "card project list|show <p>|new <name>|status <p> <text>|note <p> <text>|prompt <thread> [@<secs>] <text>|attach <p> <thread>|rename <p> <name>|remove <p> <item>";

/// The apps an agent conversation is typed in (their window class, lower
/// case; `jetbrains-…` all of theirs): the window a prompt came from is
/// linked to its project only when it is one of these — a prompt sent from
/// the phone while a browser has the focus links nothing.
const TYPED_IN: [&str; 24] = [
    "foot",
    "footclient",
    "kitty",
    "alacritty",
    "org.wezfurlong.wezterm",
    "com.mitchellh.ghostty",
    "org.gnome.console",
    "org.gnome.ptyxis",
    "org.gnome.terminal",
    "gnome-terminal-server",
    "org.kde.konsole",
    "konsole",
    "xterm",
    "urxvt",
    "st",
    "tilix",
    "com.gexperts.tilix",
    "terminator",
    "code",
    "code-oss",
    "codium",
    "cursor",
    "dev.zed.zed",
    "zed",
];

/// Whether a window of app `class` is one an agent conversation is typed in.
fn typed_in(class: &str) -> bool {
    let class = class.to_lowercase();
    TYPED_IN.contains(&class.as_str()) || class.starts_with("jetbrains-")
}

/// A name as it is matched: its letters and digits, lower case.
fn slug(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A text as it travelled (see the module): `\n` a line break, `\t` a tab,
/// `\\` a backslash; trimmed.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out.trim().to_owned()
}

/// `text` cut to `max` characters, "…" saying it was.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The first word of `rest` and what follows it.
fn word(rest: &str) -> (&str, &str) {
    let rest = rest.trim();
    let (w, more) = rest.split_once(' ').unwrap_or((rest, ""));
    (w, more.trim())
}

/// An optional `by:<Name>` first word: who writes (else the agent).
fn author(rest: &str) -> (String, &str) {
    let (w, more) = word(rest);
    match w.strip_prefix("by:").filter(|n| !n.is_empty()) {
        Some(name) => (name.to_owned(), more),
        None => (AGENT.to_owned(), rest.trim()),
    }
}

/// A verb that cannot be done ANSWERS so (`{"error": …}`), for the agent
/// or the hook that asked to know it; what it says goes to the log too.
fn refuse(why: &str) -> String {
    crate::ipc::reply(json!({ "error": why }).to_string());
    why.to_owned()
}

fn marked(id: u64, body: String, at: u64, mark: Mark) -> Item {
    Item {
        id,
        kind: Kind::Text,
        body,
        path: None,
        aspect: 0.0,
        owned: false,
        at,
        from: None,
        parts: Vec::new(),
        said: None,
        mark: Some(mark),
    }
}

impl Card {
    fn fresh_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    /// The project `r` names: its id, or its name (see the module).
    fn project_ref(&self, r: &str) -> Option<u64> {
        let r = r.trim().trim_start_matches('#');
        let projects = || self.memory.iter().filter(|p| p.project.is_some());
        if let Ok(id) = r.parse::<u64>() {
            if let Some(p) = projects().find(|p| p.id == id) {
                return Some(p.id);
            }
        }
        let want = slug(r);
        if want.is_empty() {
            return None;
        }
        projects()
            .find(|p| p.name.as_deref().is_some_and(|n| slug(n) == want))
            .map(|p| p.id)
    }

    /// Session `id`'s items wherever they are now: on screen while it is
    /// the open one (`Card::items`), else in memory.
    fn items_of_mut(&mut self, id: u64) -> Option<&mut Vec<Item>> {
        if self.page == Page::Session && self.open == Some(id) {
            return Some(&mut self.items);
        }
        self.memory
            .iter_mut()
            .find(|p| p.id == id)
            .map(|p| &mut p.items)
    }

    fn items_of(&self, id: u64) -> Option<&[Item]> {
        if self.page == Page::Session && self.open == Some(id) {
            return Some(&self.items);
        }
        self.memory
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.items.as_slice())
    }

    /// A new project called `name`, first in Memory. Its id.
    fn new_project(&mut self, name: &str, now: u64) -> u64 {
        let id = self.begin(Some(name.to_owned()), now);
        if let Some(p) = self.memory.iter_mut().find(|p| p.id == id) {
            p.project = Some(Project::default());
        }
        id
    }

    /// The project that moved goes first in Memory (as a messenger lists
    /// its chats: the one that spoke last on top).
    fn rise(&mut self, id: u64) {
        if let Some(at) = self.memory.iter().position(|p| p.id == id) {
            let past = self.memory.remove(at);
            self.memory.insert(0, past);
        }
    }

    /// Project `id`'s status, written again: the first item, rewritten in
    /// place (its id kept), or put first. The status item's id.
    fn set_status(&mut self, id: u64, text: String, by: String, now: u64) -> Option<u64> {
        let fresh = self.fresh_id();
        let items = self.items_of_mut(id)?;
        let mark = Mark {
            by: Some(by),
            role: Role::Status,
        };
        let item_id = match items.first_mut().filter(|it| is_status(it)) {
            Some(status) => {
                status.body = text;
                status.at = now;
                status.mark = Some(mark);
                status.id
            }
            None => {
                items.insert(0, marked(fresh, text, now, mark));
                fresh
            }
        };
        self.rise(id);
        Some(item_id)
    }

    /// `body`, marked `mark`, kept in project `id` in TIME order after the
    /// status (a prompt from the history goes where it was said). Its id.
    pub(super) fn add_marked(&mut self, id: u64, body: String, mark: Mark, at: u64) -> Option<u64> {
        let fresh = self.fresh_id();
        let items = self.items_of_mut(id)?;
        let place = items
            .iter()
            .enumerate()
            .find(|(_, it)| !is_status(it) && it.at > at)
            .map_or(items.len(), |(i, _)| i);
        items.insert(place, marked(fresh, body, at, mark));
        self.rise(id);
        Some(fresh)
    }

    /// The project conversation `thread` was attached to.
    fn project_of_thread(&self, thread: &str) -> Option<u64> {
        self.memory
            .iter()
            .find(|p| {
                p.project
                    .as_ref()
                    .is_some_and(|pr| pr.threads.iter().any(|t| t == thread))
            })
            .map(|p| p.id)
    }

    /// A prompt the owner typed in conversation `thread`: into its project,
    /// or to wait (`loose`) when none holds it yet. The project it went
    /// into.
    fn prompt(&mut self, thread: &str, body: String, at: u64) -> Option<u64> {
        let mark = Mark {
            by: None,
            role: Role::Prompt,
        };
        if let Some(id) = self.project_of_thread(thread) {
            self.add_marked(id, body, mark, at);
            return Some(id);
        }
        let fresh = self.fresh_id();
        let waiting = self.loose.entry(thread.to_owned()).or_default();
        waiting.push(marked(fresh, body, at, mark));
        if waiting.len() > LOOSE_EACH {
            let over = waiting.len() - LOOSE_EACH;
            waiting.drain(..over);
        }
        while self.loose.len() > LOOSE_THREADS {
            let oldest = self
                .loose
                .iter()
                .min_by_key(|(_, v)| v.last().map_or(0, |it| it.at))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    self.loose.remove(&k);
                }
                None => break,
            }
        }
        None
    }

    /// Conversation `thread`'s prompts land in project `id` from now on
    /// (and no longer in another); those that waited move in, in time
    /// order. How many moved.
    fn attach(&mut self, id: u64, thread: &str) -> Option<usize> {
        self.items_of(id)?;
        for past in &mut self.memory {
            if let Some(pr) = past.project.as_mut() {
                pr.threads.retain(|t| t != thread);
            }
        }
        let past = self.memory.iter_mut().find(|p| p.id == id)?;
        past.project
            .get_or_insert_with(Project::default)
            .threads
            .push(thread.to_owned());
        let waiting = self.loose.remove(thread).unwrap_or_default();
        let moved = waiting.len();
        for item in waiting {
            let mark = item.mark.clone().unwrap_or(Mark {
                by: None,
                role: Role::Prompt,
            });
            self.add_marked(id, item.body, mark, item.at);
        }
        Some(moved)
    }

    /// Item `item` of project `id` goes — a note or a prompt; its status
    /// is written again, never taken away. Whose it was, when it went.
    fn remove_item(&mut self, id: u64, item: u64) -> Result<Option<String>, &'static str> {
        let items = self.items_of_mut(id).ok_or("no list")?;
        let at = items
            .iter()
            .position(|it| it.id == item)
            .ok_or("no such item in that project")?;
        if is_status(&items[at]) {
            return Err("a status is written again (status), not removed");
        }
        let gone = items.remove(at);
        Ok(gone.mark.and_then(|m| m.by))
    }

    /// Project `id` as `list` says it.
    fn project_line(&self, id: u64) -> Option<Value> {
        let past = self.memory.iter().find(|p| p.id == id)?;
        let items = self.items_of(id)?;
        let status = items.first().filter(|it| is_status(it));
        let updated = items.iter().map(|it| it.at).max().unwrap_or(0).max(past.at);
        let prompts = items
            .iter()
            .filter(|it| it.mark.as_ref().is_some_and(|m| m.role == Role::Prompt))
            .count();
        Some(json!({
            "id": past.id,
            "name": past.name,
            "status": status.map(|s| s.body.lines().next().unwrap_or("").to_owned()),
            "status_at": status.map(|s| s.at),
            "updated": updated,
            "prompts": prompts,
            "items": items.len(),
            "threads": past.project.as_ref().map(|p| p.threads.clone()).unwrap_or_default(),
        }))
    }

    /// Project `id` whole, as `show` says it.
    fn project_whole(&self, id: u64) -> Option<Value> {
        let mut out = self.project_line(id)?;
        let items = self.items_of(id)?;
        let status = items.first().filter(|it| is_status(it));
        out["status"] = json!(status.map(|s| s.body.clone()));
        out["status_by"] = json!(status.and_then(|s| s.mark.as_ref()?.by.clone()));
        if let Some(past) = self.memory.iter().find(|p| p.id == id) {
            out["handed"] = json!(past.handed);
        }
        out["list"] = items
            .iter()
            .filter(|it| !is_status(it))
            .map(|it| {
                let mark = it.mark.as_ref();
                json!({
                    "id": it.id,
                    "at": it.at,
                    "role": mark.map(|m| m.role),
                    "by": mark.and_then(|m| m.by.clone()),
                    "kind": it.kind,
                    "text": it.body,
                    "path": it.path,
                })
            })
            .collect();
        Some(out)
    }
}

impl App {
    /// `card project …` (see the module). What it did, for the log — never
    /// what it carried.
    pub(super) fn card_project(&mut self, rest: &str) -> String {
        self.card_load();
        let (verb, rest) = word(rest);
        let now = now_secs();
        match verb {
            "list" => {
                let ids: Vec<u64> = self
                    .card
                    .memory
                    .iter()
                    .filter(|p| p.project.is_some())
                    .map(|p| p.id)
                    .collect();
                let lines: Vec<Value> = ids
                    .iter()
                    .filter_map(|id| self.card.project_line(*id))
                    .collect();
                let n = lines.len();
                crate::ipc::reply(Value::Array(lines).to_string());
                format!("project list: {n}")
            }
            "show" => match self.card.project_ref(rest) {
                Some(id) => match self.card.project_whole(id) {
                    Some(whole) => {
                        crate::ipc::reply(whole.to_string());
                        format!("project show {id}")
                    }
                    None => refuse("project show: it has no list"),
                },
                None => refuse("project show: no such project"),
            },
            "new" => {
                let name = cut(&unescape(rest), 120);
                if name.is_empty() {
                    return refuse(USAGE);
                }
                if let Some(id) = self.card.project_ref(&name) {
                    crate::ipc::reply(json!({ "id": id, "existed": true }).to_string());
                    return format!("project new: {id} existed");
                }
                let id = self.card.new_project(&name, now);
                self.card_project_changed(id, None);
                crate::ipc::reply(json!({ "id": id }).to_string());
                format!("project new {id}")
            }
            "status" | "note" => {
                let (by, rest) = author(rest);
                let (r, text) = word(rest);
                let Some(id) = self.card.project_ref(r) else {
                    return refuse("no such project");
                };
                let text = unescape(text);
                if text.is_empty() {
                    return refuse(USAGE);
                }
                let item = if verb == "status" {
                    self.card.set_status(id, cut(&text, STATUS_MAX), by, now)
                } else {
                    let mark = Mark {
                        by: Some(by),
                        role: Role::Note,
                    };
                    self.card.add_marked(id, cut(&text, NOTE_MAX), mark, now)
                };
                self.card_project_changed(id, item);
                format!("project {verb} {id} ({} chars)", text.chars().count())
            }
            "prompt" => {
                let (thread, rest) = word(rest);
                let (at, text) = match word(rest) {
                    (w, more) if w.starts_with('@') => match w[1..].parse::<u64>() {
                        Ok(secs) => (secs, more),
                        Err(_) => (now, rest),
                    },
                    _ => (now, rest),
                };
                let text = unescape(text);
                if thread.is_empty() || text.is_empty() {
                    return refuse(USAGE);
                }
                let n = text.chars().count();
                match self.card.prompt(thread, cut(&text, PROMPT_MAX), at) {
                    Some(id) => {
                        let linked = self.card_project_window(id);
                        self.card_project_changed(id, None);
                        format!("project prompt into {id} ({n} chars){linked}")
                    }
                    None => {
                        self.card_save();
                        format!("project prompt waits ({n} chars)")
                    }
                }
            }
            "attach" => {
                let (r, thread) = word(rest);
                let Some(id) = self.card.project_ref(r) else {
                    return refuse("project attach: no such project");
                };
                if thread.is_empty() || thread.contains(' ') {
                    return refuse(USAGE);
                }
                match self.card.attach(id, thread) {
                    Some(moved) => {
                        self.card_project_changed(id, None);
                        crate::ipc::reply(json!({ "id": id, "moved": moved }).to_string());
                        format!("project attach {id}: {moved} moved in")
                    }
                    None => refuse("project attach: no list"),
                }
            }
            "rename" => {
                let (r, name) = word(rest);
                let Some(id) = self.card.project_ref(r) else {
                    return refuse("project rename: no such project");
                };
                let name = cut(&unescape(name), 120);
                if name.is_empty() {
                    return refuse(USAGE);
                }
                if let Some(p) = self.card.memory.iter_mut().find(|p| p.id == id) {
                    p.name = Some(name);
                }
                self.card_project_changed(id, None);
                format!("project rename {id}")
            }
            "remove" => {
                let (r, item) = word(rest);
                let Some(id) = self.card.project_ref(r) else {
                    return refuse("project remove: no such project");
                };
                let Ok(item) = item.trim().trim_start_matches('#').parse::<u64>() else {
                    return refuse(USAGE);
                };
                match self.card.remove_item(id, item) {
                    Ok(by) => {
                        self.card_project_changed(id, None);
                        crate::ipc::reply(json!({ "removed": item }).to_string());
                        let by = by.as_deref().unwrap_or("the owner");
                        format!("project remove {id}: item {item} (its words were {by}'s)")
                    }
                    Err(why) => refuse(&format!("project remove: {why}")),
                }
            }
            _ => refuse(USAGE),
        }
    }

    /// A prompt of project `id`'s conversation came: the window it was
    /// typed in — the focused one, if it is a terminal's or an editor's —
    /// works with the project from now on (until it closes): the card opens
    /// on it there, the bar's pill says its status. What the log says.
    fn card_project_window(&mut self, id: u64) -> &'static str {
        let Some((addr, class)) = crate::hypr::active_window_class() else {
            return "";
        };
        if !super::valid_addr(&addr) || !typed_in(&class) {
            return "";
        }
        if self.card.wins.get(&addr).and_then(|w| w.session) == Some(id) {
            return "";
        }
        self.card.give(&addr, None, id);
        self.card_save_session();
        self.draw_options();
        "; its window linked"
    }

    /// Project `id` changed (item `item` in it, when one did): what is
    /// drawn of it is drawn again, and it is kept.
    pub(super) fn card_project_changed(&mut self, id: u64, item: Option<u64>) {
        if let Some(item) = item {
            self.card.lines.remove(&item);
        }
        self.card.lines.remove(&id);
        // (Memory's page lists a row a session: listed again — the order
        // too, as the project that moved went first.)
        if self.card.page == Page::Memory && self.card.query.trim().is_empty() {
            self.card.items = self.card.memory.iter().map(session_row).collect();
        }
        self.card_save();
        self.request_card_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Card {
        Card::default()
    }

    fn roles(card: &Card, id: u64) -> Vec<(Role, String)> {
        card.items_of(id)
            .unwrap()
            .iter()
            .map(|it| (it.mark.as_ref().unwrap().role, it.body.clone()))
            .collect()
    }

    #[test]
    fn a_project_is_found_by_its_id_or_its_name_written_any_way() {
        let mut c = card();
        let lock = c.new_project("Lock screen", 10);
        let bt = c.new_project("Bluetooth + AirPods", 11);
        assert_eq!(c.project_ref(&lock.to_string()), Some(lock));
        assert_eq!(c.project_ref(&format!("#{bt}")), Some(bt));
        assert_eq!(c.project_ref("lock-screen"), Some(lock));
        assert_eq!(c.project_ref("LOCKSCREEN"), Some(lock));
        assert_eq!(c.project_ref("bluetooth-airpods"), Some(bt));
        assert_eq!(
            c.project_ref("lock"),
            None,
            "a part of a name is not the name"
        );
        assert_eq!(c.project_ref("-"), None);
    }

    #[test]
    fn an_ordinary_session_is_not_a_project() {
        let mut c = card();
        let plain = c.begin(Some("Notes".into()), 5);
        assert_eq!(c.project_ref("notes"), None);
        assert_eq!(c.project_ref(&plain.to_string()), None);
    }

    #[test]
    fn the_status_stays_first_and_is_rewritten_in_place() {
        let mut c = card();
        let id = c.new_project("Lock screen", 10);
        c.prompt("t1", "first".into(), 20);
        assert_eq!(c.attach(id, "t1"), Some(1));
        let s1 = c
            .set_status(id, "Live on the dev box".into(), "Claude".into(), 30)
            .unwrap();
        c.add_marked(
            id,
            "Pushed".into(),
            Mark {
                by: Some("Claude".into()),
                role: Role::Note,
            },
            40,
        );
        let s2 = c
            .set_status(id, "Pushed, MacBook pending".into(), "Claude".into(), 50)
            .unwrap();
        assert_eq!(s1, s2, "the same item, written again");
        assert_eq!(
            roles(&c, id),
            vec![
                (Role::Status, "Pushed, MacBook pending".into()),
                (Role::Prompt, "first".into()),
                (Role::Note, "Pushed".into()),
            ]
        );
        let past = c.memory.iter().find(|p| p.id == id).unwrap();
        assert_eq!(past.status().unwrap().at, 50);
    }

    #[test]
    fn a_note_or_a_prompt_can_be_removed_but_never_the_status() {
        let mut c = card();
        let id = c.new_project("Lock screen", 10);
        c.attach(id, "t1");
        c.prompt("t1", "misfiled".into(), 20);
        let status = c
            .set_status(id, "Live".into(), "Claude".into(), 30)
            .unwrap();
        let note = c
            .add_marked(
                id,
                "a wrong note".into(),
                Mark {
                    by: Some("Claude".into()),
                    role: Role::Note,
                },
                40,
            )
            .unwrap();
        let prompt = c.items_of(id).unwrap()[1].id;
        assert_eq!(c.remove_item(id, note), Ok(Some("Claude".to_owned())));
        assert_eq!(c.remove_item(id, prompt), Ok(None));
        assert!(c.remove_item(id, status).is_err());
        assert!(c.remove_item(id, 9999).is_err());
        assert_eq!(roles(&c, id), vec![(Role::Status, "Live".into())]);
    }

    #[test]
    fn only_a_window_an_agent_is_typed_in_is_linked_to_its_project() {
        for class in [
            "foot",
            "kitty",
            "com.mitchellh.ghostty",
            "Code",
            "jetbrains-idea",
        ] {
            assert!(typed_in(class), "{class}");
        }
        for class in [
            "firefox",
            "seam",
            "webapp-whatsapp",
            "org.gnome.Nautilus",
            "",
        ] {
            assert!(!typed_in(class), "{class}");
        }
    }

    #[test]
    fn prompts_wait_until_their_conversation_is_attached_then_move_in_in_time_order() {
        let mut c = card();
        let id = c.new_project("Bluetooth", 1);
        assert_eq!(c.prompt("abc", "pair my phone".into(), 100), None);
        assert_eq!(c.prompt("abc", "now the airpods".into(), 200), None);
        assert_eq!(c.loose["abc"].len(), 2);
        c.set_status(id, "Started".into(), "Claude".into(), 150);
        // A prompt from the history, older than the ones waiting.
        c.attach(id, "abc").unwrap();
        assert!(c.loose.is_empty());
        assert_eq!(c.prompt("abc", "older one".into(), 50), Some(id));
        assert_eq!(c.prompt("abc", "newest".into(), 300), Some(id));
        let bodies: Vec<String> = roles(&c, id).into_iter().map(|(_, b)| b).collect();
        assert_eq!(
            bodies,
            [
                "Started",
                "older one",
                "pair my phone",
                "now the airpods",
                "newest"
            ]
        );
    }

    #[test]
    fn a_conversation_belongs_to_one_project() {
        let mut c = card();
        let a = c.new_project("A", 1);
        let b = c.new_project("B", 2);
        c.attach(a, "t").unwrap();
        c.attach(b, "t").unwrap();
        assert_eq!(c.project_of_thread("t"), Some(b));
        assert_eq!(c.prompt("t", "x".into(), 9), Some(b));
        assert!(c.items_of(a).unwrap().is_empty());
    }

    #[test]
    fn the_project_that_moved_goes_first_in_memory() {
        let mut c = card();
        let a = c.new_project("A", 1);
        let _b = c.new_project("B", 2);
        assert_eq!(c.memory[0].name.as_deref(), Some("B"));
        c.set_status(a, "moved".into(), "Claude".into(), 3);
        assert_eq!(c.memory[0].id, a);
    }

    #[test]
    fn an_open_project_is_changed_on_screen() {
        let mut c = card();
        let id = c.new_project("Open one", 1);
        c.turn_to(Some(id));
        assert_eq!(c.page, Page::Session);
        c.set_status(id, "on screen".into(), "Claude".into(), 2);
        assert_eq!(
            c.items.len(),
            1,
            "the list on screen is the one that changed"
        );
        assert!(c
            .memory
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .items
            .is_empty());
        assert_eq!(
            c.sessions()
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .items
                .len(),
            1
        );
    }

    #[test]
    fn an_empty_project_is_not_pruned() {
        let mut c = card();
        let id = c.new_project("Empty", 1);
        c.prune();
        assert!(c.memory.iter().any(|p| p.id == id));
    }

    #[test]
    fn loose_prompts_are_bounded() {
        let mut c = card();
        for t in 0..(LOOSE_THREADS + 5) {
            for n in 0..(LOOSE_EACH + 3) {
                c.prompt(&format!("t{t}"), format!("{n}"), (t * 1000 + n) as u64);
            }
        }
        assert_eq!(c.loose.len(), LOOSE_THREADS);
        assert!(c.loose.values().all(|v| v.len() == LOOSE_EACH));
        assert!(
            !c.loose.contains_key("t0"),
            "the conversation heard from longest ago went"
        );
        assert_eq!(
            c.loose["t34"].first().unwrap().body,
            "3",
            "the oldest of one went"
        );
    }

    #[test]
    fn a_text_travels_as_one_line() {
        assert_eq!(
            unescape(r"one\ntwo \\n three\tfour "),
            "one\ntwo \\n three\tfour"
        );
        assert_eq!(unescape(r"end\"), "end\\");
        assert_eq!(cut("abcdef", 4), "abc…");
        assert_eq!(cut("abc", 4), "abc");
        assert_eq!(
            author("by:Codex lock it is"),
            ("Codex".to_owned(), "lock it is")
        );
        assert_eq!(author("lock it is"), (AGENT.to_owned(), "lock it is"));
    }

    #[test]
    fn memory_shows_a_projects_status_as_its_second_line() {
        let mut c = card();
        let id = c.new_project("Lock screen", 1);
        c.prompt("t", "build it".into(), 2);
        c.attach(id, "t").unwrap();
        c.set_status(id, "Live, MacBook pending\nmore".into(), "Claude".into(), 3);
        let past = c.memory.iter().find(|p| p.id == id).unwrap();
        assert_eq!(session_row(past).body, "Lock screen\nLive, MacBook pending");
    }

    #[test]
    fn a_marked_item_says_whose_it_is() {
        let status = Mark {
            by: Some("Claude".into()),
            role: Role::Status,
        };
        let prompt = Mark {
            by: None,
            role: Role::Prompt,
        };
        assert_eq!(status.note("14:21"), "Claude · status · 14:21");
        assert_eq!(prompt.note("14:21"), "You · 14:21");
    }

    #[test]
    fn the_saved_card_reads_back_with_projects_and_without() {
        use super::super::model::Saved;
        // A card.json from before projects.
        let old: Saved = serde_json::from_str(
            r#"{"next_id":3,"memory":[{"id":1,"at":5,"name":"x","items":[{"id":2,"kind":"text","body":"hi","aspect":0.0,"owned":false,"at":5}]}],"titles":{}}"#,
        )
        .unwrap();
        assert!(old.memory[0].project.is_none() && old.memory[0].items[0].mark.is_none());
        let mut c = card();
        let id = c.new_project("P", 1);
        c.prompt("t", "waits".into(), 2);
        c.set_status(id, "s".into(), "Claude".into(), 3);
        let saved = Saved {
            next_id: c.next_id,
            memory: c.sessions(),
            loose: c.loose.clone(),
            ..Default::default()
        };
        let text = serde_json::to_string(&saved).unwrap();
        let back: Saved = serde_json::from_str(&text).unwrap();
        assert_eq!(back.memory, saved.memory);
        assert_eq!(back.loose["t"].len(), 1);
    }
}

//! THE GOLEM PAGE (Controls → Golem; Max's vision, "How Golem is seen — never
//! a Clippy": not a chat and not a face that talks, a presence with a page of
//! its own). What it shows, top to bottom:
//!
//! - NEEDS YOU: the decisions it does not take alone — a version waiting for
//!   a restart, an update that has failed for a week. By the system's own
//!   rules (`desktop/update-notice.nix`), so the page and the notices agree.
//! - DOING: which of its jobs is running now.
//! - DIARY: what it did, when, why — and how to undo it: the system's diary
//!   ([`crate::diary`]), newest first, a line a thing. A line that can be
//!   undone lights under the pointer and shows its undo; a click asks once
//!   (the kit's way), a second one does it.
//! - JOBS: what it does by itself on this computer, and when.
//! - ITS LAWS: the contract, in sight (the manual's seven, by their heads).
//!
//! It is a page of the gear's engine hosted by the control panel
//! (`PageKind::Golem`), so it scrolls and its rows carry a control of their
//! own. NOTHING HERE ASKS ANOTHER PROGRAM: what the machine says of itself
//! is a handful of links and small files ([`facts_in`]: systemd keeps a link
//! a running unit, a unit file a job), looked at once a second while the
//! page is up and never otherwise; the diary is read again only when its
//! file changed, and only its end.
//!
//! AN UNDO IS THE OWNER'S OWN WAY, never the file's word: a line names a
//! KIND ([`crate::diary::Undo`]) and this page does it the way a hand would
//! (an app taken off the list or put back through the install pipeline, the
//! hold ended through the system's own job). The diary then gets the line
//! that says so — it only grows.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tracing::info;

use crate::diary::{self, Undo, Who};
use crate::gear::{btn, Extra, Hit, Item, PageKind, Tone, Trail, View};
use crate::i18n::{fill, tr};
use crate::App;

const G_BACK: &str = "\u{f053}";
const G_UNDO: &str = "\u{f0e2}";
const G_RESTART: &str = "\u{f021}";
/// Golem's own sign on its card: the book it writes in.
const G_GOLEM: &str = "\u{f02d}";

/// The diary's lines shown: the newest. (The page scrolls; older ones are
/// the `diary` command's.)
const SHOWN: usize = 60;
/// How often the machine is looked at while the page is up.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// An update that fails is the owner's matter after this long without one
/// that worked (the system's own rule for its notice).
const STUCK_AFTER: u64 = 7 * 86_400;

/// What a press on this page can land on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GolemHit {
    /// A line's undo: asked once.
    Undo(Undo),
    /// …and done.
    DoUndo(Undo),
}

/// One of Golem's jobs on a computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    Update,
    Browser,
    Tidy,
    Check,
    /// The apps and modules the owner chose in the dock (no clock of its
    /// own: it runs when they change).
    Apps,
}

impl Job {
    const ALL: [Job; 5] = [Job::Update, Job::Browser, Job::Tidy, Job::Check, Job::Apps];

    /// The unit that makes it a standing job here: its clock, or for the
    /// apps the watch on the owner's list.
    fn standing_unit(self) -> &'static str {
        match self {
            Job::Update => "golem-autoupdate.timer",
            Job::Browser => "seam-update.timer",
            Job::Tidy => "nix-gc.timer",
            Job::Check => "golem-store-check.timer",
            Job::Apps => "waverunner-apply.path",
        }
    }

    /// The units that are it, running.
    fn units(self) -> &'static [&'static str] {
        match self {
            Job::Update => &["golem-autoupdate.service", "golem-update-now.service"],
            Job::Browser => &["seam-update.service"],
            Job::Tidy => &["nix-gc.service", "golem-clean-system.service"],
            Job::Check => &["golem-store-check.service"],
            Job::Apps => &["waverunner-apply.service"],
        }
    }

    /// What it is called while it runs.
    fn doing(self) -> &'static str {
        match self {
            Job::Update => tr("Updating this computer"),
            Job::Browser => tr("Updating the browser"),
            Job::Tidy => tr("Tidying the disk"),
            Job::Check => tr("Checking the system for damage"),
            Job::Apps => tr("Changing your apps"),
        }
    }

    /// Its name as a standing job, and when it runs.
    fn standing(self, held: bool, bin: bool) -> (&'static str, &'static str) {
        let waits = tr("Held: you asked it to wait");
        match self {
            Job::Update => (tr("Keep this computer up to date"), if held { waits } else { tr("Every night, for your next restart") }),
            Job::Browser => (tr("Keep the browser up to date"), if held { waits } else { tr("Checked every four hours") }),
            Job::Tidy if bin => (tr("Keep the disk tidy"), tr("Every day: old versions, and the bin after a month")),
            Job::Tidy => (tr("Keep the disk tidy"), tr("Every day: old versions")),
            Job::Check => (tr("Check the system for damage"), tr("Every week, and what is damaged is fetched again")),
            Job::Apps => (tr("Install what you choose in the dock"), tr("When you change your apps")),
        }
    }
}

/// What the machine says of itself.
#[derive(Debug, Clone, PartialEq, Default)]
struct Facts {
    /// A version made and not started yet: when it was made (unix seconds).
    ready: Option<u64>,
    /// The update keeps failing: for how many days nothing has worked.
    stuck_days: Option<u64>,
    /// The standing jobs this computer has.
    jobs: Vec<Job>,
    /// The ones running now.
    doing: Vec<Job>,
    /// The home side of the daily clean-up is here (the bin's old things).
    bin: bool,
}

/// Where the machine is read: itself, or a test rig's made-up one
/// (`GOLEM_FACTS_ROOT`, taken only by a rig's dock). The install flow reads
/// its "a system waits for the next start" here too.
pub(crate) fn root() -> PathBuf {
    match (std::env::var_os("GOLEM_RIG"), std::env::var_os("GOLEM_FACTS_ROOT")) {
        (Some(_), Some(dir)) => PathBuf::from(dir),
        _ => PathBuf::from("/"),
    }
}

/// When a link was made (its own time, not its target's), unix seconds.
fn link_made(link: &Path) -> Option<u64> {
    std::fs::symlink_metadata(link).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// The machine under `root`, at `now`.
fn facts_in(root: &Path, now: u64) -> Facts {
    let at = |p: &str| root.join(p);
    let real = |p: PathBuf| std::fs::canonicalize(p).ok();
    // The newest version's own link (`system-N-link`): made when it was.
    let profiles = at("nix/var/nix/profiles");
    let made = std::fs::read_link(profiles.join("system")).ok().and_then(|l| link_made(&profiles.join(l)));

    // A VERSION IS READY when the one running is not the newest made, or the
    // newest changes the kernel or the initrd this start came from (a live
    // switch alone needs no restart).
    let ready = (|| {
        let latest = real(profiles.join("system"))?;
        let current = real(at("run/current-system"))?;
        let booted = real(at("run/booted-system"))?;
        let part = |of: &Path, f: &str| real(of.join(f));
        let differs = current != latest || ["kernel", "initrd"].iter().any(|f| part(&booted, f) != part(&latest, f));
        differs.then_some(made).flatten()
    })();

    // IT CANNOT UPDATE: a failure since the last run that worked (or since
    // the newest version, where no run has worked yet), and a week gone.
    let mark = |name: &str| std::fs::read_to_string(at("var/lib/golem-notices").join(name)).ok().and_then(|t| t.trim().parse::<u64>().ok());
    let stuck_days = (|| {
        let failed = mark("update-failed")?;
        let ok = mark("update-ok").max(made).unwrap_or(0);
        (failed > ok && ok > 0 && now.saturating_sub(ok) >= STUCK_AFTER).then(|| now.saturating_sub(ok) / 86_400)
    })();

    let there = |p: PathBuf| std::fs::symlink_metadata(p).is_ok();
    let jobs = Job::ALL.into_iter().filter(|j| there(at("etc/systemd/system").join(j.standing_unit()))).collect();
    // (systemd keeps `invocation:<unit>` for as long as a unit is up.)
    let doing = Job::ALL.into_iter().filter(|j| j.units().iter().any(|u| there(at("run/systemd/units").join(format!("invocation:{u}"))))).collect();
    let bin = there(at("etc/systemd/user/golem-disk-care.timer"));
    Facts { ready, stuck_days, jobs, doing, bin }
}

/// One line as it is shown.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    title: String,
    sub: String,
    ok: bool,
    /// How to undo it, while that still makes sense.
    undo: Option<Undo>,
}

/// What the page keeps between frames.
#[derive(Debug, Default)]
pub(crate) struct Golem {
    lines: Vec<Line>,
    /// There are older lines than the ones shown.
    older: bool,
    /// How the diary stands, and its files as they were read.
    diary: (diary::State, [(u64, u64); 2]),
    /// The language the lines were said in, the apps and the hold they were
    /// read against.
    lang: Option<String>,
    apps: Vec<String>,
    held: bool,
    facts: Facts,
    /// Looked at once, at least.
    seen: bool,
    /// Which coming-up of the page the look's clock belongs to (a page shut
    /// and opened again within a second would else keep two).
    watch: u64,
}

/// "14:21 · You · why" under a line.
fn sub_of(entry: &diary::Entry, words: &diary::Words, now: u64) -> String {
    let who = match entry.who {
        Who::You => tr("You"),
        Who::Ai => tr("AI"),
        Who::Golem => "Golem",
    };
    let when = crate::card::model::when_text(entry.at, now);
    let mut sub = if when.is_empty() { who.to_owned() } else { format!("{when} · {who}") };
    if let Some(why) = entry.why_said(words) {
        sub.push_str(" · ");
        sub.push_str(&why);
    }
    sub
}

/// What an undo is about: one app, the hold, the version. Whatever was said
/// LAST about a thing settles it — an older "Installed x" is not undone once
/// "Removed x" came after it.
fn about(undo: &Undo) -> (u8, &str) {
    match undo {
        Undo::AppRemove(name) | Undo::AppInstall(name) => (0, name),
        Undo::HoldOff => (1, ""),
        Undo::GoBack => (2, ""),
    }
}

/// The lines to show from `entries` (newest first). An undo is offered on
/// the NEWEST line about a thing, when that line is something that happened,
/// and only while `still` says it would do something (an app still here can
/// be removed; a hold that still holds can be ended).
fn lines_of(entries: &[diary::Entry], words: &diary::Words, now: u64, still: impl Fn(&Undo) -> bool) -> Vec<Line> {
    let mut settled: Vec<(u8, &str)> = Vec::new();
    entries
        .iter()
        .take(SHOWN)
        .map(|e| {
            let newest = e.undo.as_ref().is_some_and(|u| !settled.contains(&about(u)));
            if let Some(u) = e.undo.as_ref() {
                settled.push(about(u));
            }
            let undo = e.undo.as_ref().filter(|u| e.ok && newest && still(u));
            Line { title: e.said(words), sub: sub_of(e, words, now), ok: e.ok, undo: undo.cloned() }
        })
        .collect()
}

impl App {
    /// The page came up: look now, and every second while it stays.
    pub(crate) fn golem_watch(&mut self) {
        self.gear.golem.watch += 1;
        let mine = self.gear.golem.watch;
        self.golem_look();
        let timer = calloop::timer::Timer::from_duration(LOOK_EVERY);
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if app.gear_page() != Some(PageKind::Golem) || app.gear.golem.watch != mine {
                return calloop::timer::TimeoutAction::Drop;
            }
            app.golem_look();
            calloop::timer::TimeoutAction::ToDuration(LOOK_EVERY)
        });
    }

    /// Look at the machine and the diary; read the diary again when its
    /// files, the shell's language, the apps or the hold changed.
    fn golem_look(&mut self) {
        let now = crate::usage::now_secs() as u64;
        let facts = facts_in(&root(), now);
        let stamp = diary::stamp();
        let lang = crate::i18n::lang();
        let apps = crate::applier::list_attrs();
        let held = crate::controls::updates_held();
        let g = &mut self.gear.golem;
        let reread = !g.seen || g.diary != stamp || g.lang != lang || g.apps != apps || g.held != held;
        if !reread && g.facts == facts {
            return;
        }
        if reread {
            let (entries, more) = diary::read();
            let words = diary::Words::load(lang.as_deref());
            let lines = lines_of(&entries, &words, now, |u| match u {
                Undo::AppRemove(n) => apps.iter().any(|a| a == n),
                Undo::AppInstall(n) => !apps.iter().any(|a| a == n),
                Undo::HoldOff => held,
                // (Going back has its own place and its own question: Updates.)
                Undo::GoBack => false,
            });
            g.older = more || entries.len() > lines.len();
            g.lines = lines;
            g.diary = stamp;
            g.lang = lang;
            g.apps = apps;
            g.held = held;
            g.seen = true;
        }
        g.facts = facts;
        self.schedule_frame();
        self.schedule_stats_frame();
    }

    /// The page.
    pub(crate) fn golem_view(&self) -> View {
        let g = &self.gear.golem;
        let now = crate::usage::now_secs() as u64;
        let heading = |text: &str| Item::Heading { text: text.to_owned(), busy: false };
        // A row that can do something does it from anywhere on it — it lights
        // under the pointer and shows what a click asks for at its end (a row
        // with nothing to do stays still). Asked once: the click only arms
        // the footer's question.
        let row = |title: &str, sub: String, tone: Tone, act: Option<(Hit, &'static str)>| Item::Row {
            hit: act.as_ref().map_or(Hit::None, |(hit, _)| hit.clone()),
            more: act,
            tile: None,
            title: title.to_owned(),
            sub,
            tone,
            trail: Trail::None,
            sel: false,
        };
        let mut items = vec![Item::Card {
            glyph: G_GOLEM,
            title: "Golem".to_owned(),
            sub: tr("It looks after this computer and writes down what it does.").to_owned(),
            extra: Extra::None,
            rename: None,
        }];

        items.push(heading(tr("Needs you")));
        if let Some(made) = g.facts.ready {
            let when = crate::card::model::when_text(made, now);
            items.push(row(
                tr("Golem has an update ready"),
                fill(tr("Made {when}. It starts at your next restart."), &[("when", &when)]),
                Tone::Warn,
                Some((Hit::Sys(crate::gear_pages::SysHit::AskRestart), G_RESTART)),
            ));
        }
        if let Some(days) = g.facts.stuck_days {
            items.push(row(
                &fill(tr("Golem could not update for {days} days"), &[("days", &days)]),
                tr("It tries again every day. It needs only the internet.").to_owned(),
                Tone::Warn,
                None,
            ));
        }
        if g.facts.ready.is_none() && g.facts.stuck_days.is_none() {
            items.push(Item::Note(tr("Nothing needs you.").to_owned()));
        }

        items.push(heading(tr("Doing")));
        for job in &g.facts.doing {
            items.push(row(job.doing(), String::new(), Tone::Busy, None));
        }
        if g.facts.doing.is_empty() {
            items.push(Item::Note(tr("Nothing right now.").to_owned()));
        }

        items.push(heading(tr("Diary")));
        for line in &g.lines {
            let more = line.undo.clone().map(|u| (Hit::Golem(GolemHit::Undo(u)), G_UNDO));
            items.push(row(&line.title, line.sub.clone(), if line.ok { Tone::Normal } else { Tone::Warn }, more));
        }
        match g.diary.0 {
            diary::State::Missing => items.push(Item::Note(tr("This version of the system keeps no diary yet.").to_owned())),
            diary::State::Shut => items.push(Item::Note(tr("The diary can be read after the next restart.").to_owned())),
            diary::State::There if g.lines.is_empty() => {
                items.push(Item::Note(tr("Nothing written yet. What Golem does from now on is written here.").to_owned()));
            }
            diary::State::There if g.older => items.push(Item::Note(tr("Older lines: type diary in a terminal to see them all.").to_owned())),
            diary::State::There => {}
        }

        if !g.facts.jobs.is_empty() {
            items.push(heading(tr("Its jobs")));
        }
        for job in &g.facts.jobs {
            let (title, when) = job.standing(g.held, g.facts.bin);
            items.push(row(title, when.to_owned(), Tone::Normal, None));
        }

        items.push(heading(tr("Its laws")));
        for law in [
            tr("1. It works only for you."),
            tr("2. It does what the configuration says, no more and no less."),
            tr("3. It never breaks what works."),
            tr("4. It does not interrupt."),
            tr("5. It does not talk, it tells."),
            tr("6. It never chooses for you."),
            tr("7. You can do more than it can."),
        ] {
            items.push(Item::Note(law.to_owned()));
        }

        View { strip: vec![btn(Hit::Back, G_BACK)], items, sheet_from: Some(1), ..View::default() }
    }

    /// A press on the page.
    pub(crate) fn golem_click(&mut self, hit: GolemHit) {
        match hit {
            GolemHit::Undo(undo) => {
                let ask = match &undo {
                    Undo::AppRemove(app) => fill(tr("Click again to remove {app}"), &[("app", app)]),
                    Undo::AppInstall(app) => fill(tr("Click again to install {app} again"), &[("app", app)]),
                    Undo::HoldOff => tr("Click again to stop holding updates").to_owned(),
                    Undo::GoBack => return,
                };
                self.gear_arm(&ask, Hit::Golem(GolemHit::DoUndo(undo)));
            }
            GolemHit::DoUndo(undo) => {
                info!("golem: undoing {undo:?}");
                match undo {
                    Undo::AppRemove(attr) => self.golem_remove(&attr),
                    Undo::AppInstall(attr) => {
                        if !self.managed.contains(&attr) && !crate::applier::is_installed(&attr) {
                            self.start_managed_install(&attr, Vec::new());
                        }
                    }
                    Undo::HoldOff => crate::controls::updates_release(),
                    Undo::GoBack => {}
                }
                // (What it does is written by the system when it is done; the
                // page reads it then.)
            }
        }
    }

    /// Take an app off this computer, the way a module's Apply does: its own
    /// tile where it has one (its windows closed, its pin gone with it), else
    /// the bare package.
    fn golem_remove(&mut self, attr: &str) {
        if !self.managed.contains(attr) || self.busy_ids.contains(attr) {
            return;
        }
        let tile = self.managed.desktop_ids_for(attr).into_iter().find(|id| self.removable_ids.contains(id));
        let id = match tile {
            Some(id) => {
                self.kill_app_windows(&id);
                self.uninstalling.insert(id.clone(), attr.to_owned());
                id
            }
            None => attr.to_owned(),
        };
        self.busy_ids.insert(id.clone());
        self.nix.request(crate::nix::Request::Remove { id, attr: attr.to_owned() });
    }

    /// What the page KNOWS, as a line for the log (a rig with no eyes on it;
    /// `debug-gear dump` lists what any page shows).
    pub(crate) fn golem_state(&self) -> String {
        let g = &self.gear.golem;
        format!(
            "diary {:?}, {} lines ({} with an undo{}), ready {:?}, stuck {:?}, jobs {:?}, doing {:?}, held {}",
            g.diary.0,
            g.lines.len(),
            g.lines.iter().filter(|l| l.undo.is_some()).count(),
            if g.older { ", older ones not shown" } else { "" },
            g.facts.ready,
            g.facts.stuck_days,
            g.facts.jobs,
            g.facts.doing,
            g.held,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<diary::Entry> {
        // newest first, as `diary::read` gives them
        let mut all = diary::parse(concat!(
            r#"{"at":100,"job":"apps","who":"you","what":"Installed {0}","values":["steam"],"undo":{"kind":"app-remove","name":"steam"}}"#,
            "\n",
            r#"{"at":200,"job":"apps","who":"you","what":"Installed {0}","values":["kate"],"undo":{"kind":"app-remove","name":"kate"}}"#,
            "\n",
            r#"{"at":300,"job":"update","who":"golem","ok":false,"what":"The update could not be made","why":"It tries again every day"}"#,
            "\n",
            r#"{"at":400,"job":"apps","who":"you","what":"Removed {0}","values":["steam"],"undo":{"kind":"app-install","name":"steam"}}"#,
            "\n",
            r#"{"at":500,"job":"hold","who":"you","what":"Updates are held for two weeks","undo":{"kind":"hold-off"}}"#,
            "\n",
            r#"{"at":600,"job":"apps","who":"you","what":"Installed {0}","values":["kate"],"undo":{"kind":"app-remove","name":"kate"}}"#,
            "\n",
        ));
        all.reverse();
        all
    }

    /// A line is what happened, in words, with who and why under it; one
    /// that failed is told apart and has nothing to undo.
    #[test]
    fn a_line_says_what_who_and_why() {
        let lines = lines_of(&entries(), &diary::Words::default(), 1_000_000, |_| true);
        assert_eq!(lines.len(), 6);
        assert_eq!(lines[0].title, "Installed kate");
        assert!(lines[0].sub.ends_with("You"), "{:?}", lines[0].sub);
        let failed = &lines[3];
        assert_eq!((failed.title.as_str(), failed.ok), ("The update could not be made", false));
        assert!(failed.sub.contains("Golem") && failed.sub.ends_with("It tries again every day"), "{:?}", failed.sub);
        assert_eq!(failed.undo, None, "what did not happen has nothing to undo");
    }

    /// An undo is offered once, on the newest line about a thing, and only
    /// while it would still do something.
    #[test]
    fn an_undo_is_offered_where_it_still_makes_sense() {
        // kate is here, steam is not, updates are held.
        let here = |u: &Undo| match u {
            Undo::AppRemove(n) => n == "kate",
            Undo::AppInstall(n) => n == "steam",
            Undo::HoldOff => true,
            Undo::GoBack => false,
        };
        let undos = |still: &dyn Fn(&Undo) -> bool| -> Vec<Option<Undo>> {
            lines_of(&entries(), &diary::Words::default(), 1_000_000, still).into_iter().map(|l| l.undo).collect()
        };
        assert_eq!(
            undos(&here),
            [
                Some(Undo::AppRemove("kate".into())),   // the newest "Installed kate"
                Some(Undo::HoldOff),
                Some(Undo::AppInstall("steam".into())), // "Removed steam": put it back
                None,                                   // the failed update
                None,                                   // the older "Installed kate": said again since
                None,                                   // "Installed steam": removed since
            ]
        );
        // Steam came back by another way (it is here again): the line that
        // says it was removed offers nothing, and neither does the older
        // one — what was said last about steam is that it went.
        let back = |u: &Undo| matches!(u, Undo::AppRemove(_));
        assert_eq!(undos(&back)[2], None);
        assert_eq!(undos(&back)[5], None, "an older line never speaks for a thing");
        // Nothing here any more: nothing to undo.
        assert!(undos(&|_| false).iter().all(Option::is_none));
    }

    #[test]
    fn only_the_newest_lines_are_shown() {
        let many: Vec<diary::Entry> = (0..SHOWN + 25).map(|i| diary::parse(&format!(r#"{{"at":{i},"what":"line {i}"}}"#)).remove(0)).collect();
        let lines = lines_of(&many, &diary::Words::default(), 1_000_000, |_| true);
        assert_eq!(lines.len(), SHOWN);
        assert_eq!(lines[0].title, "line 0");
    }

    /// A made-up machine: folders and links under a scratch root.
    struct Machine(PathBuf);

    impl Machine {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("waverunner-golem-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for dir in ["nix/var/nix/profiles", "run/systemd/units", "etc/systemd/system", "etc/systemd/user", "var/lib/golem-notices", "store"] {
                std::fs::create_dir_all(root.join(dir)).expect("a folder");
            }
            Self(root)
        }

        /// A system version in the store, with a kernel of that name.
        fn version(&self, name: &str, kernel: &str) -> PathBuf {
            let dir = self.0.join("store").join(name);
            std::fs::create_dir_all(&dir).expect("a folder");
            for file in ["kernel", "initrd"] {
                let real = self.0.join("store").join(format!("{file}-{kernel}"));
                std::fs::write(&real, kernel).expect("written");
                std::os::unix::fs::symlink(&real, dir.join(file)).expect("a link");
            }
            dir
        }

        fn link(&self, at: &str, to: &Path) {
            let at = self.0.join(at);
            let _ = std::fs::remove_file(&at);
            std::os::unix::fs::symlink(to, at).expect("a link");
        }

        /// The newest version made is `version` (generation `n`).
        fn newest(&self, n: u32, version: &Path) {
            self.link(&format!("nix/var/nix/profiles/system-{n}-link"), version);
            self.link("nix/var/nix/profiles/system", Path::new(&format!("system-{n}-link")));
        }

        fn mark(&self, name: &str, secs: u64) {
            std::fs::write(self.0.join("var/lib/golem-notices").join(name), format!("{secs}\n")).expect("written");
        }

        fn touch(&self, at: &str) {
            std::fs::write(self.0.join(at), "").expect("written");
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn now() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }

    /// A version is ready by the system's own rule: the one running is not
    /// the newest, or the newest has another kernel than the one started.
    #[test]
    fn a_version_waits_for_a_restart_by_the_systems_own_rule() {
        let m = Machine::new("ready");
        let a = m.version("a", "k1");
        m.newest(1, &a);
        m.link("run/current-system", &a);
        m.link("run/booted-system", &a);
        assert_eq!(facts_in(&m.0, now()).ready, None, "running the newest, started from it");

        // A new version made for the next start (the nightly update).
        let b = m.version("b", "k1");
        m.newest(2, &b);
        let made = facts_in(&m.0, now()).ready.expect("the newest is not the one running");
        assert!(now().abs_diff(made) < 120, "made when its link was: {made}");

        // Switched to it live, same kernel: nothing waits.
        m.link("run/current-system", &b);
        assert_eq!(facts_in(&m.0, now()).ready, None);

        // Switched live to one with a new kernel: the restart is still owed.
        let c = m.version("c", "k2");
        m.newest(3, &c);
        m.link("run/current-system", &c);
        assert!(facts_in(&m.0, now()).ready.is_some());

        // A machine that cannot say (no link): nothing is claimed.
        let bare = Machine::new("bare");
        assert_eq!(facts_in(&bare.0, now()), Facts::default());
    }

    /// The failing update becomes the owner's matter after a week without
    /// one that worked — the system's own rule for its notice.
    #[test]
    fn an_update_that_keeps_failing_is_said_after_a_week() {
        let m = Machine::new("stuck");
        let a = m.version("a", "k1");
        m.newest(1, &a);
        let now = now();
        let day = 86_400;
        m.mark("update-ok", now - 9 * day);
        assert_eq!(facts_in(&m.0, now + 30 * day).stuck_days, None, "no failure: it is only old");
        m.mark("update-failed", now - day);
        // (The newest version was made just now: it counts as "worked then".)
        assert_eq!(facts_in(&m.0, now).stuck_days, None);
        assert_eq!(facts_in(&m.0, now + 3 * day).stuck_days, None, "no failure after it yet");
        m.mark("update-failed", now + 6 * day);
        assert_eq!(facts_in(&m.0, now + 6 * day).stuck_days, None, "a failure after it, not a week yet");
        assert_eq!(facts_in(&m.0, now + 8 * day).stuck_days, Some(8));
        // One that worked since settles it.
        m.mark("update-ok", now + 7 * day);
        assert_eq!(facts_in(&m.0, now + 8 * day).stuck_days, None);
    }

    /// The jobs listed are the ones this computer has; the ones running are
    /// told by systemd's own links.
    #[test]
    fn jobs_are_the_machines_own() {
        let m = Machine::new("jobs");
        assert_eq!((facts_in(&m.0, 0).jobs, facts_in(&m.0, 0).doing), (vec![], vec![]));
        m.touch("etc/systemd/system/seam-update.timer");
        m.touch("etc/systemd/system/nix-gc.timer");
        m.touch("run/systemd/units/invocation:nix-gc.service");
        m.touch("run/systemd/units/invocation:waverunner-apply.service");
        m.touch("run/systemd/units/invocation:bluetooth.service");
        let f = facts_in(&m.0, 0);
        assert_eq!(f.jobs, [Job::Browser, Job::Tidy]);
        assert_eq!(f.doing, [Job::Tidy, Job::Apps]);
        assert!(!f.bin);
        m.touch("etc/systemd/user/golem-disk-care.timer");
        m.touch("etc/systemd/system/waverunner-apply.path");
        m.touch("run/systemd/units/invocation:golem-update-now.service");
        let f = facts_in(&m.0, 0);
        assert!(f.bin);
        assert_eq!(f.jobs, [Job::Browser, Job::Tidy, Job::Apps], "the apps' job stands where its watch is");
        assert_eq!(f.doing, [Job::Update, Job::Tidy, Job::Apps]);
    }
}

//! MODULES' catalog (Max, 2026-10-03): what each module offers, read from
//! data, not code. Golem manages the catalog — the order, the groups, which
//! programs "Install recommended" takes — and the dock only draws it, so
//! changing a default is an edit to `assets/modules.json`, never to the
//! dock. Every entry is editorial: the catalog has no paid placement, and
//! the dock no way to show one (the "sponsored" kind it once had, never
//! used, was taken out on 2026-12-19). A machine may carry its own
//! copy at `/etc/golem/modules.json` (shipped with Golem's updates), which
//! wins over the built-in one.
//!
//! An open module lists its programs with a switch each (on = in this
//! computer). Apply sends them through the install pipeline (the app list,
//! `crate::applier`), and says WHICH MODULES ARE ON in
//! `~/.config/waverunner/modules.list` — one module name a line, beside the
//! app list and read by the same root helper, which checks every line
//! against the modules the system has. A module that is on gets what only
//! its switch gives: its own window rules, Music Production's low-latency
//! clock. See `~/Golem/docs/system/GolemModules.md` and
//! `~/Golem/system/machine/apps.nix`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::OnceLock;

use serde::Deserialize;
use tracing::{info, warn};

/// The built-in catalog.
const BUILT_IN: &str = include_str!("../assets/modules.json");
/// A newer catalog shipped with Golem's updates, if the machine has one.
const SYSTEM_COPY: &str = "/etc/golem/modules.json";

#[derive(Debug, Deserialize)]
pub(crate) struct Catalog {
    pub modules: Vec<Module>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Module {
    pub name: String,
    /// The field's layer it starts on (0 near … 2 far).
    pub layer: u8,
    /// What else people call it or look for it by.
    pub keywords: String,
    pub groups: Vec<Group>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Group {
    pub name: String,
    pub programs: Vec<Program>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Program {
    pub name: String,
    /// What it is, in a few words.
    pub what: String,
    /// Where it comes from: a nixpkgs attribute, or a webapp's address.
    #[serde(default)]
    pub pkg: Option<String>,
    #[serde(default)]
    pub web: Option<String>,
    /// Part of "Install recommended": the basics, nothing niche.
    #[serde(default)]
    pub recommended: bool,
    /// What the machine must have for it to be offered at all.
    #[serde(default)]
    pub needs: Option<Need>,
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Need {
    /// A graphics card a program can compute on.
    Gpu,
    /// The CPU's virtualisation (VT-x / AMD-V).
    Virt,
    /// Memory enough for local models (8 GB or more).
    Ram,
}

impl Program {
    /// Its line in the selection file: what the system side installs.
    pub fn source(&self) -> String {
        match (&self.pkg, &self.web) {
            (Some(p), _) => format!("pkg:{p}"),
            (None, Some(w)) => format!("web:{w}"),
            _ => format!("name:{}", self.name),
        }
    }

    /// Whether the Modules page offers it at all: the machine can run it,
    /// and — a web program — it can be installed here (`web_in`). A program
    /// that cannot is not shown: a switch that does nothing after Apply is
    /// worse than no switch.
    pub fn offered(&self) -> bool {
        machine().can(self.needs) && (self.pkg.is_some() || self.web.as_deref().is_none_or(web_here))
    }
}

impl Module {
    /// Its programs offered on this machine, in order.
    pub fn programs(&self) -> impl Iterator<Item = &Program> {
        self.groups.iter().flat_map(|g| g.programs.iter()).filter(|p| p.offered())
    }
}

/// Whether a web program can be installed where this webapp catalog is the
/// system's: the catalog carries its address (`webapp_slug`). 51 of the 103
/// web programs of the modules were not in StandardOS's list on 2026-12-08:
/// their switches did nothing after Apply, without a word. They are offered
/// again by themselves the day the list gains them. With no catalog at all
/// (the dock outside StandardOS) nothing is known, and nothing is hidden.
fn web_in(url: &str, catalog: &[crate::webapps::WebappEntry]) -> bool {
    catalog.is_empty() || webapp_slug(url, catalog).is_some()
}

/// [`web_in`] for the system's catalog, read again only when the file is
/// another one (its real path: a rebuild swaps the link, and a file in the
/// store has no time of its own).
#[cfg(not(test))]
fn web_here(url: &str) -> bool {
    type Seen = Option<(Option<std::path::PathBuf>, Vec<crate::webapps::WebappEntry>)>;
    static SEEN: std::sync::Mutex<Seen> = std::sync::Mutex::new(None);
    let now = std::fs::canonicalize(crate::webapps::catalog_path()).ok();
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if seen.as_ref().is_none_or(|(was, _)| *was != now) {
        *seen = Some((now, crate::webapps::load_catalog()));
    }
    seen.as_ref().is_some_and(|(_, catalog)| web_in(url, catalog))
}

/// (The tests' catalog is the built-in one, whole, whatever the machine
/// that runs them has in its home.)
#[cfg(test)]
fn web_here(_: &str) -> bool {
    true
}

/// The catalog: the system's copy if it reads, else the built-in one.
pub(crate) fn catalog() -> &'static Catalog {
    static CAT: OnceLock<Catalog> = OnceLock::new();
    CAT.get_or_init(|| {
        if let Ok(text) = std::fs::read_to_string(SYSTEM_COPY) {
            match serde_json::from_str::<Catalog>(&text) {
                Ok(c) if !c.modules.is_empty() => {
                    info!("modules: the catalog from {SYSTEM_COPY} ({} modules)", c.modules.len());
                    return c;
                }
                Ok(_) => warn!("modules: {SYSTEM_COPY} has no modules; the built-in catalog stands"),
                Err(e) => warn!("modules: {SYSTEM_COPY} unreadable ({e}); the built-in catalog stands"),
            }
        }
        serde_json::from_str(BUILT_IN).unwrap_or_else(|e| {
            warn!("modules: built-in catalog unreadable: {e}");
            Catalog { modules: Vec::new() }
        })
    })
}

/// A module by name.
pub(crate) fn module(name: &str) -> Option<&'static Module> {
    catalog().modules.iter().find(|m| m.name == name)
}

/// The field's pills: (name, layer, search words — its keywords and every
/// program's name, so "steam" finds Gaming).
pub(crate) fn items() -> &'static [(&'static str, u8, &'static str)] {
    static ITEMS: OnceLock<Vec<(&'static str, u8, &'static str)>> = OnceLock::new();
    ITEMS.get_or_init(|| {
        catalog()
            .modules
            .iter()
            .map(|m| {
                // The keywords, then two spaces, then the programs' names:
                // the keywords are a catalogue key (a search finds a module
                // by them in the shell's language too, `panel::match_rank`),
                // the names are the same in every language.
                let mut words = m.keywords.to_lowercase();
                words.push(' ');
                for p in m.groups.iter().flat_map(|g| &g.programs) {
                    words.push(' ');
                    words.push_str(&p.name.to_lowercase());
                }
                let words: &'static str = Box::leak(words.into_boxed_str());
                (m.name.as_str(), m.layer.min(2), words)
            })
            .collect()
    })
}

/// What this machine has, for [`Need`].
pub(crate) struct Machine {
    gpu: bool,
    virt: bool,
    ram: bool,
}

impl Machine {
    pub fn can(&self, need: Option<Need>) -> bool {
        match need {
            None => true,
            Some(Need::Gpu) => self.gpu,
            Some(Need::Virt) => self.virt,
            Some(Need::Ram) => self.ram,
        }
    }
}

/// Read once: a GPU to compute on (an NVIDIA or AMD card), the CPU's
/// virtualisation flags, and the memory.
pub(crate) fn machine() -> &'static Machine {
    static M: OnceLock<Machine> = OnceLock::new();
    M.get_or_init(|| {
        let gpu = std::fs::read_dir("/sys/class/drm")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| std::fs::read_to_string(e.path().join("device/vendor")).ok())
            .any(|v| matches!(v.trim(), "0x10de" | "0x1002"));
        let cpu = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let virt = cpu.split_whitespace().any(|w| w == "vmx" || w == "svm");
        let ram = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|m| {
                m.lines()
                    .find(|l| l.starts_with("MemTotal:"))
                    .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            })
            .is_some_and(|kb| kb >= 7_500_000);
        info!("modules: machine gpu={gpu} virt={virt} ram8g={ram}");
        Machine { gpu, virt, ram }
    })
}

/// The selection file: what the owner asked of Modules. (No system side
/// reads it yet — Apply goes through the install pipeline; it is the
/// record a system side would read.)
fn selection_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("golem/modules.list")
}

/// Apply: fold one module's changes into the selection file — one source
/// per line (`pkg:<attr>` / `web:<url>`), sorted. The system side (next)
/// watches it and rebuilds; for now this is where the front end ends.
pub(crate) fn apply(module: &str, add: &[&Program], remove: &[&Program]) {
    let mut set = read_selection();
    for p in add {
        set.insert(p.source());
    }
    for p in remove {
        set.remove(&p.source());
    }
    if write_selection(&set) {
        info!(
            "modules: {module} — {} to add, {} to remove → {}",
            add.len(),
            remove.len(),
            selection_path().display()
        );
    }
}

/// The programs (package attributes) a rebuild could not change: the
/// selection says again what is really there — one that failed to come is
/// not wanted after all, one that failed to go is still here (a failed
/// Office left five programs "wanted" that no rebuild had brought).
pub(crate) fn unapply(failed: &[String], removing: bool) {
    let mut set = read_selection();
    for attr in failed {
        let source = format!("pkg:{attr}");
        if removing {
            set.insert(source);
        } else {
            set.remove(&source);
        }
    }
    write_selection(&set);
}

fn read_selection() -> BTreeSet<String> {
    std::fs::read_to_string(selection_path())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// Whole or not at all (temp + rename); whether it was written.
fn write_selection(set: &BTreeSet<String>) -> bool {
    let path = selection_path();
    let mut text = String::from("# Golem modules: the programs wanted (written by the dock's Modules).\n");
    for line in set {
        text.push_str(line);
        text.push('\n');
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("list.tmp");
    match std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path)) {
        Ok(()) => true,
        Err(e) => {
            warn!("modules: could not write {}: {e}", path.display());
            false
        }
    }
}

/// THE MODULES THAT ARE ON, as the system is told: one module name a line,
/// beside the app list. The root helper that installs apps reads it the
/// same way (as the owner, every line compared with the modules it knows)
/// and switches each one on with `<module>:chosen`: the module's own
/// plumbing, its programs being the app list's.
fn switched_path() -> PathBuf {
    crate::applier::list_path().with_file_name("modules.list")
}

/// The first line of the file: the helper takes a file without it for one
/// cut off by a full disk, and leaves the modules as they were.
const SWITCHED_HEADER: &str = "# waverunner modules — the modules switched on, one name per line.";

fn parse_switched(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

fn render_switched(set: &BTreeSet<String>) -> String {
    let mut text = String::from(SWITCHED_HEADER);
    text.push('\n');
    for name in set {
        text.push_str(name);
        text.push('\n');
    }
    text
}

/// The modules that are on.
pub(crate) fn switched() -> BTreeSet<String> {
    parse_switched(&std::fs::read_to_string(switched_path()).unwrap_or_default())
}

/// Written in place, as the app list is (`applier::write_list`): the
/// helper's watch fires on the close of THIS file, which a rename over it
/// would not reliably deliver. One read while half written has no final
/// newline, and the helper leaves the modules as they were until the next.
fn write_switched(set: &BTreeSet<String>) -> bool {
    let path = switched_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match std::fs::write(&path, render_switched(set)) {
        Ok(()) => true,
        Err(e) => {
            warn!("modules: could not write {}: {e}", path.display());
            false
        }
    }
}

/// `module` after its Apply: on while one of its programs is here or on its
/// way, off when the last one leaves. `None`: nothing changes.
fn switched_after_apply(now: &BTreeSet<String>, module: &str, keeps_a_program: bool) -> Option<BTreeSet<String>> {
    if keeps_a_program == now.contains(module) {
        return None;
    }
    let mut next = now.clone();
    if keeps_a_program {
        next.insert(module.to_owned());
    } else {
        next.remove(module);
    }
    Some(next)
}

/// The set without the modules that have no program left on this computer
/// (the last one dragged out of the grid), and without names the catalog
/// no longer has. `None`: nothing changes.
fn switched_pruned(now: &BTreeSet<String>, has_a_program: impl Fn(&Module) -> bool) -> Option<BTreeSet<String>> {
    let next: BTreeSet<String> = now.iter().filter(|name| module(name).is_some_and(&has_a_program)).cloned().collect();
    (next.len() != now.len()).then_some(next)
}

/// The catalog webapp a module's web program stands for: the entry at the
/// same address (its host, a leading `www.` aside). `None`: the catalog
/// does not carry it.
pub(crate) fn webapp_slug(url: &str, catalog: &[crate::webapps::WebappEntry]) -> Option<String> {
    let host = |u: &str| crate::webapps::url_host(u).map(|h| h.trim_start_matches("www.").to_lowercase());
    let want = host(url)?;
    // The same page first, then the same site.
    let same_page = |e: &&crate::webapps::WebappEntry| e.url.trim_end_matches('/') == url.trim_end_matches('/');
    catalog
        .iter()
        .find(same_page)
        .or_else(|| catalog.iter().find(|e| host(&e.url).as_deref() == Some(want.as_str())))
        .map(|e| e.slug.clone())
}

/// A module being installed or removed: what is still on its way through
/// the rebuild, on the task pill until the last of it lands.
pub(crate) struct ModuleJob {
    pub name: String,
    task: crate::tasks::TaskHandle,
    waiting: BTreeSet<String>,
    total: u64,
    /// The programs the rebuild could not change (their attributes).
    failed: Vec<String>,
    /// Whether it is taking programs away (the closing words differ).
    removing: bool,
}

impl crate::App {
    /// The module's Apply, carried out: every program goes through the
    /// pipeline a drag into the grid uses (`packages.list` → the privileged
    /// helper → ONE rebuild for all of them, see [`crate::applier`]); a web
    /// program is its catalog webapp, installed at once. The selection file
    /// is still written: it is the record of what was asked for.
    pub(crate) fn modules_apply(&mut self, module: &'static str, add: &[&'static Program], remove: &[&'static Program]) {
        apply(module, add, remove);
        // Whether the module is on, said BEFORE its programs reach the app
        // list: the helper reads both a moment after the first of them
        // changes, so one Apply is one rebuild.
        self.modules_switch_after_apply(module, add, remove);
        let catalog = crate::webapps::load_catalog();
        let mut waiting = BTreeSet::new();
        // Every package of the module in ONE message to the worker: one list
        // write, one rebuild.
        let mut batch: Vec<crate::nix::Request> = Vec::new();
        let mut web_changed = false;
        for p in add {
            match (&p.pkg, &p.web) {
                (Some(attr), _) => {
                    if !self.managed.contains(attr) && !crate::applier::is_installed(attr) && !self.busy_ids.contains(attr) {
                        // (As `start_managed_install`, less its own request.)
                        self.managed.stage(attr, Vec::new());
                        self.busy_ids.insert(attr.clone());
                        self.managed_install_attrs.push(attr.clone());
                        batch.push(crate::nix::Request::Install { id: attr.clone(), attr: attr.clone() });
                        waiting.insert(attr.clone());
                    }
                }
                (None, Some(url)) => match webapp_slug(url, &catalog) {
                    Some(slug) if !self.managed_webapps.contains(&slug) => {
                        self.managed_webapps.add(&slug);
                        web_changed = true;
                    }
                    Some(_) => {}
                    None => info!("modules: {} is not in the webapp catalog; left out", p.name),
                },
                _ => {}
            }
        }
        for p in remove {
            match (&p.pkg, &p.web) {
                (Some(attr), _) => {
                    if self.managed.contains(attr) && !self.busy_ids.contains(attr) {
                        // The app's own tile, when it has one, so its windows
                        // are closed and its pin goes with it (as
                        // `uninstall_app`); else the bare package.
                        let tile = self.managed.desktop_ids_for(attr).into_iter().find(|id| self.removable_ids.contains(id));
                        let id = match tile {
                            Some(id) => {
                                self.kill_app_windows(&id);
                                self.uninstalling.insert(id.clone(), attr.clone());
                                id
                            }
                            None => attr.clone(),
                        };
                        self.busy_ids.insert(id.clone());
                        batch.push(crate::nix::Request::Remove { id, attr: attr.clone() });
                        waiting.insert(attr.clone());
                    }
                }
                (None, Some(url)) => {
                    if let Some(slug) = webapp_slug(url, &catalog).filter(|s| self.managed_webapps.contains(s)) {
                        let id = crate::webapps::id_for_slug(&slug);
                        self.kill_app_windows(&id);
                        self.managed_webapps.remove(&slug);
                        self.pins.unpin(&id);
                        web_changed = true;
                    }
                }
                _ => {}
            }
        }
        if !batch.is_empty() {
            self.recompute_removable();
            self.nix.request(crate::nix::Request::Batch(batch));
            self.save_install_state();
        }
        if web_changed {
            self.refilter();
            self.schedule_frame();
        }
        if waiting.is_empty() {
            return;
        }
        let removing = add.is_empty();
        let label = crate::i18n::fill(
            crate::i18n::tr(if removing { "Removing {module}" } else { "Installing {module}" }),
            &[("module", &crate::i18n::tr_dyn(module))],
        );
        let total = waiting.len() as u64;
        let task = self.task_begin(&label);
        task.set(0, total);
        info!("modules: {module}: {total} program(s) through the rebuild");
        self.module_job = Some(ModuleJob { name: module.to_owned(), task, waiting, total, failed: Vec::new(), removing });
    }

    /// A module is ON once its Apply leaves it a program on this computer,
    /// and off again when its last one is taken away.
    fn modules_switch_after_apply(&mut self, module: &str, add: &[&'static Program], remove: &[&'static Program]) {
        let Some(m) = crate::modules::module(module) else {
            return;
        };
        let have = self.modules_installed();
        let leaving = |p: &Program| remove.iter().any(|r| r.name == p.name);
        let keeps = !add.is_empty() || m.programs().any(|p| have.contains(&p.name.to_lowercase()) && !leaving(p));
        if let Some(next) = switched_after_apply(&switched(), module, keeps) {
            if write_switched(&next) {
                info!("modules: {module} is {} → {}", if keeps { "on" } else { "off" }, switched_path().display());
            }
        }
    }

    /// A program left this computer by another road (dragged out of the
    /// grid): a module with none left is no longer on.
    pub(crate) fn modules_prune_switched(&mut self) {
        let now = switched();
        if now.is_empty() {
            return;
        }
        let have = self.modules_installed();
        if let Some(next) = switched_pruned(&now, |m| m.programs().any(|p| have.contains(&p.name.to_lowercase()))) {
            if write_switched(&next) {
                info!("modules: {} module(s) with no program left are off", now.len() - next.len());
            }
        }
    }

    /// [`Self::modules_apply`] for the `modules apply:<name>` /
    /// `modules remove:<name>` verbs: the module's recommended programs
    /// that are not here yet, or everything of it that is.
    pub(crate) fn modules_apply_named(&mut self, name: &str, install: bool) {
        let Some(m) = catalog().modules.iter().find(|m| m.name.eq_ignore_ascii_case(name)) else {
            info!("modules: no module called {name:?}");
            return;
        };
        let have = self.modules_installed();
        let here = |p: &&'static Program| have.contains(&p.name.to_lowercase());
        let (add, remove): (Vec<&'static Program>, Vec<&'static Program>) = if install {
            (m.programs().filter(|p| p.recommended && !here(p)).collect(), Vec::new())
        } else {
            (Vec::new(), m.programs().filter(here).collect())
        };
        info!("modules: {} by verb: {} to add, {} to remove", m.name, add.len(), remove.len());
        self.modules_apply(m.name.as_str(), &add, &remove);
    }

    /// One program of the module being applied came out of the rebuild.
    pub(crate) fn module_program_done(&mut self, attr: &str, ok: bool) {
        let Some(job) = self.module_job.as_mut() else {
            return;
        };
        if !job.waiting.remove(attr) {
            return;
        }
        if !ok {
            job.failed.push(attr.to_owned());
        }
        job.task.set(job.total - job.waiting.len() as u64, job.total);
        if !job.waiting.is_empty() {
            return;
        }
        let Some(job) = self.module_job.take() else {
            return;
        };
        if !job.failed.is_empty() {
            unapply(&job.failed, job.removing);
        }
        let failed = job.failed.len() as u64;
        let name = crate::i18n::tr_dyn(&job.name).to_owned();
        let body = if failed == 0 {
            crate::i18n::fill(
                crate::i18n::tr(if job.removing { "{module} was removed." } else { "{module} is ready." }),
                &[("module", &name)],
            )
        } else if failed == job.total {
            crate::i18n::fill(crate::i18n::tr("{module} could not be changed. Nothing was touched."), &[("module", &name)])
        } else {
            crate::i18n::fill(
                crate::i18n::tr("{module}: {n} of {total} programs could not be changed."),
                &[("module", &name), ("n", &failed), ("total", &job.total)],
            )
        };
        crate::desktop_send_notify_open(crate::i18n::tr("Modules"), "package-x-generic", &body, None);
        // What is installed changed: the open module shows it.
        let installed = self.modules_installed();
        self.modules_panel_mut().set_installed(installed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The catalogue's words have their Spanish: the group headings and each
    /// program's line are translated where the Modules page draws them
    /// (`tr_dyn`), so the catalogue test of `tr` literals never sees them
    /// (2026-11-09: none had any).
    #[test]
    fn every_module_word_has_its_spanish() {
        let es: std::collections::HashMap<String, String> =
            serde_json::from_str(include_str!("../assets/i18n/es.json")).expect("es.json parses");
        let mut missing: Vec<&str> = Vec::new();
        for m in &catalog().modules {
            // Its search words, too: "fotos" finds Photography.
            if !es.contains_key(&m.keywords) {
                missing.push(&m.keywords);
            }
            for g in &m.groups {
                if !es.contains_key(&g.name) && !missing.contains(&g.name.as_str()) {
                    missing.push(&g.name);
                }
                for p in &g.programs {
                    if !p.what.is_empty() && !es.contains_key(&p.what) && !missing.contains(&p.what.as_str()) {
                        missing.push(&p.what);
                    }
                }
            }
        }
        assert!(missing.is_empty(), "no Spanish for {} module string(s): {missing:#?}", missing.len());
    }

    /// The file the root helper reads: its header first (without it the
    /// helper takes the file for one cut off and changes nothing), one name
    /// a line, a final newline; and it reads back as written.
    #[test]
    fn the_switched_modules_file_is_whole_and_reads_back() {
        let set: BTreeSet<String> = ["Gaming", "Music Production", "3D & Printing"].into_iter().map(str::to_owned).collect();
        let text = render_switched(&set);
        assert!(text.starts_with("# waverunner modules"), "the helper looks for this header: {text:?}");
        assert!(text.ends_with('\n'));
        assert_eq!(text.lines().count(), 4);
        assert_eq!(parse_switched(&text), set);
        // Every name is a module of the catalog, spelled as the system's
        // table spells it (Golem's system/modules/lib.nix `categories`).
        for name in &set {
            assert!(module(name).is_some(), "{name} is a module");
        }
        assert_eq!(parse_switched("# only a header\n\n  \n"), BTreeSet::new());
    }

    #[test]
    fn a_module_is_on_while_it_keeps_a_program() {
        let none = BTreeSet::new();
        let on = switched_after_apply(&none, "Gaming", true).expect("its first program switches it on");
        assert!(on.contains("Gaming"));
        assert_eq!(switched_after_apply(&on, "Gaming", true), None, "still on: nothing to write");
        assert_eq!(switched_after_apply(&none, "Gaming", false), None, "never on, and nothing came");
        assert_eq!(switched_after_apply(&on, "Gaming", false), Some(none.clone()), "its last program left");
        // By another road: Gaming has no program left, Office still has one.
        let both: BTreeSet<String> = ["Gaming", "Office", "No Such Module"].into_iter().map(str::to_owned).collect();
        let pruned = switched_pruned(&both, |m| m.name == "Office").expect("two go");
        assert_eq!(pruned.into_iter().collect::<Vec<_>>(), ["Office"]);
        assert_eq!(switched_pruned(&on, |_| true), None);
    }

    #[test]
    fn a_web_program_is_its_catalog_webapp() {
        let entry = |name: &str, url: &str| crate::webapps::WebappEntry {
            name: name.into(),
            url: url.into(),
            icon: name.into(),
            slug: crate::webapps::slug_of(name),
            recommended: false,
        };
        let catalog = [entry("YouTube", "https://www.youtube.com"), entry("YouTube Studio", "https://studio.youtube.com/")];
        // The same page, a trailing slash aside; else the same site.
        assert_eq!(webapp_slug("https://studio.youtube.com", &catalog).as_deref(), Some("youtube-studio"));
        assert_eq!(webapp_slug("https://youtube.com/feed", &catalog).as_deref(), Some("youtube"));
        assert_eq!(webapp_slug("https://example.org", &catalog), None);
    }

    #[test]
    fn the_built_in_catalog_reads_and_is_whole() {
        let c: Catalog = serde_json::from_str(BUILT_IN).expect("modules.json parses");
        // 25 modules. (A 26th pill, "Coming soon", held a place with nothing
        // behind it until 2026-12-08: an empty page and a button that did
        // nothing. A module enters the catalog when it has programs.)
        assert_eq!(c.modules.len(), 25);
        let mut layers = [0; 3];
        for m in &c.modules {
            layers[m.layer as usize] += 1;
            for p in m.groups.iter().flat_map(|g| &g.programs) {
                assert!(p.pkg.is_some() != p.web.is_some(), "{} / {}: one source", m.name, p.name);
            }
            assert!(m.groups.iter().flat_map(|g| &g.programs).any(|p| p.recommended), "{}: something recommended", m.name);
        }
        assert_eq!(layers, [5, 8, 12]);
    }

    /// A web program is offered where the webapps' catalog carries its
    /// address — the page, or the site — and everywhere when there is no
    /// catalog to ask.
    #[test]
    fn a_web_program_is_offered_only_where_it_can_be_installed() {
        let entry = |slug: &str, url: &str| crate::webapps::WebappEntry {
            name: slug.to_owned(),
            slug: slug.to_owned(),
            url: url.to_owned(),
            icon: String::new(),
            recommended: false,
        };
        let catalog = [entry("youtube", "https://www.youtube.com"), entry("github", "https://github.com")];
        assert!(web_in("https://www.youtube.com", &catalog));
        assert!(web_in("https://youtube.com/feed", &catalog), "the same site");
        assert!(!web_in("https://scratch.mit.edu", &catalog), "not in the catalog: its switch would do nothing");
        assert!(web_in("https://scratch.mit.edu", &[]), "no catalog: nothing is hidden");
    }

    #[test]
    fn a_program_reads_its_source_and_recommendation() {
        let p: Program = serde_json::from_str(r#"{"name":"Y","what":"y","web":"https://y","recommended":true}"#).unwrap();
        assert!(p.recommended);
        assert_eq!(p.source(), "web:https://y");
        let p: Program = serde_json::from_str(r#"{"name":"X","what":"x","pkg":"x"}"#).unwrap();
        assert!(!p.recommended, "not recommended unless the catalog says so");
        assert_eq!(p.source(), "pkg:x");
    }

    /// Nothing in the catalog is paid for (Max, 2026-12-19: the "sponsored"
    /// placement is gone, so the product cannot show a paid recommendation):
    /// the built-in catalog carries no placement of any kind.
    #[test]
    fn the_catalog_has_no_paid_placement() {
        let text = BUILT_IN.to_lowercase();
        for word in ["\"placement\"", "sponsor", "promoted", "advert"] {
            assert!(!text.contains(word), "modules.json speaks of {word}");
        }
    }
}

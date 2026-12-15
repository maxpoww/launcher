//! The waverunner-managed package cache — apps the user installed through
//! the launcher.
//!
//! The **declarative record** is `~/.config/waverunner/packages.list` (one
//! nixpkgs attr per line); installs/removes edit that file and a privileged
//! `nixos-rebuild` reconciles the system (see [`crate::applier`]). This module
//! is only a JSON sidecar in the daemon's data dir that caches each attr's
//! shipped desktop-entry ids so an uninstall drag can map an app back to the
//! attr that provides it (and so CLI-only tools get a launch tile).
//! [`ManagedDb::adopt_list`] reconciles the cache to the list at startup.
//! Writes are best-effort (logged, never fatal).

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// One waverunner-installed package.
#[derive(Clone, Serialize, Deserialize)]
struct ManagedPkg {
    /// nixpkgs attribute — the install handle and the `.nix` list entry.
    attr: String,
    /// Desktop-entry ids the package ships (plus its attr): used to map an
    /// installed app back to the attr that provides it.
    desktop_ids: Vec<String>,
    /// Whether the package ships a GUI `.desktop` launcher, learned from
    /// its store path at install time. `Some(true)` = a real app, so no
    /// synthetic terminal tile is ever fabricated for it (not even in the
    /// window after install, before its `.desktop` is scanned — that
    /// fabrication used to get pinned in the real app's place).
    /// `Some(false)` = a CLI-only tool (it gets a terminal tile). `None` =
    /// unknown (a legacy entry from before this was recorded, or a store
    /// path that could not be read) — the tile decision then falls back to
    /// "is it already covered by a scanned `.desktop`?".
    #[serde(default)]
    gui: Option<bool>,
    /// Transient (never serialized): whether this package's install has
    /// actually completed. Only confirmed packages are written to disk, so a
    /// still-installing stage — or several staged at once while their
    /// rebuilds run one at a time — never leaks into `managed.json` and gets
    /// a phantom terminal tile before its real `.desktop` exists. Packages
    /// loaded from disk are confirmed by definition (they were written).
    #[serde(skip_serializing, default = "confirmed_on_load")]
    confirmed: bool,
    /// BUILT FOR THE NEXT START (2026-12-15): the start (`boot_id`) its
    /// install landed in while the machine waited for a restart into the
    /// system that has it (`install::system_waits_for_restart`). Until then
    /// it has no `.desktop` to be scanned, and a missing one says nothing:
    /// no terminal tile is made for it (13-Dic, the cut's rehearsal: one was,
    /// and went onto the dock in the app's place). Cleared when its app is
    /// found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    arrives: Option<String>,
}

/// Deserialization default for [`ManagedPkg::confirmed`]: anything already on
/// disk was, by definition, a confirmed install.
fn confirmed_on_load() -> bool {
    true
}

/// The attr → desktop-id/gui cache behind the declarative package list.
/// The list (`~/.config/waverunner/packages.list`, see [`crate::applier`])
/// is the source of truth for *which* packages are installed; this JSON
/// sidecar only remembers what each attr ships, so an uninstall drag can map
/// an app back to its attr and so CLI-only tools get a launch tile.
pub struct ManagedDb {
    pkgs: Vec<ManagedPkg>,
    /// JSON sidecar caching the attr → desktop-id / gui mapping.
    json_path: PathBuf,
}

impl ManagedDb {
    /// Load the sidecar. Reconciliation against the declarative list happens
    /// at startup via [`Self::adopt_list`].
    pub fn load() -> Self {
        let json_path = crate::persist::data_path("managed.json");
        let pkgs: Vec<ManagedPkg> = crate::persist::read_json(&json_path).unwrap_or_default();
        Self { pkgs, json_path }
    }

    /// Reconcile the cache with the declarative package list (the source of
    /// truth): adopt any listed attr the cache is missing (mapping by its own
    /// name until an app resolves), and drop cached attrs no longer listed
    /// (uninstalled out-of-band, or a hand-edited list). A *staged*
    /// (unconfirmed) entry is kept even when unlisted — it is an install in
    /// flight whose list write may not have landed yet (a restored
    /// mid-install stage racing the mutation thread at startup). Persists on
    /// change.
    pub fn adopt_list(&mut self, attrs: &[String]) {
        let listed: HashSet<&str> = attrs.iter().map(String::as_str).collect();
        let before = self.pkgs.len();
        self.pkgs
            .retain(|p| !p.confirmed || listed.contains(p.attr.as_str()));
        let known: HashSet<String> = self.pkgs.iter().map(|p| p.attr.clone()).collect();
        let mut changed = self.pkgs.len() != before;
        for attr in attrs {
            if !known.contains(attr) {
                self.pkgs.push(ManagedPkg {
                    desktop_ids: vec![attr.clone()],
                    attr: attr.clone(),
                    gui: None,
                    confirmed: true, // it's in the declarative list = installed
                    arrives: None,
                });
                changed = true;
            }
        }
        if changed {
            self.save();
        }
    }

    /// Whether `attr` is in the managed list.
    pub fn contains(&self, attr: &str) -> bool {
        self.pkgs.iter().any(|p| p.attr == attr)
    }

    /// The managed attr that provides the app with desktop id `id`, if any.
    pub fn attr_for_app(&self, id: &str) -> Option<String> {
        self.pkgs
            .iter()
            .find(|p| p.attr == id || p.desktop_ids.iter().any(|d| d == id))
            .map(|p| p.attr.clone())
    }

    /// Every desktop id (and attr) the managed packages ship — the set of
    /// app ids that waverunner installed and can therefore uninstall.
    pub fn removable_ids(&self) -> HashSet<String> {
        self.pkgs
            .iter()
            .flat_map(|p| std::iter::once(p.attr.clone()).chain(p.desktop_ids.iter().cloned()))
            .collect()
    }

    /// Stage a package in the in-memory list as *unconfirmed* — nothing is
    /// written to disk until [`Self::confirm`] runs on the install's
    /// completion. Keeps a still-installing (or killed-mid-install) stage,
    /// and other stages queued behind it, out of `managed.json` — otherwise
    /// they'd get a phantom terminal tile before their `.desktop` exists.
    pub fn stage(&mut self, attr: &str, mut desktop_ids: Vec<String>) {
        if !desktop_ids.iter().any(|d| d == attr) {
            desktop_ids.push(attr.to_owned());
        }
        match self.pkgs.iter_mut().find(|p| p.attr == attr) {
            Some(p) => p.desktop_ids = desktop_ids,
            None => self.pkgs.push(ManagedPkg {
                attr: attr.to_owned(),
                desktop_ids,
                gui: None,
                confirmed: false,
                arrives: None,
            }),
        }
    }

    /// After the install's rebuild lands and the app resolves, record what
    /// the package actually ships: merge in the real `.desktop` id and
    /// whether it is a GUI app, mark it confirmed, and persist. This is what
    /// makes the grid resolve to the real app and stops a synthetic terminal
    /// tile from ever standing in for a GUI app.
    pub fn note_installed(&mut self, attr: &str, desktop_ids: &[String], gui: bool) {
        if let Some(p) = self.pkgs.iter_mut().find(|p| p.attr == attr) {
            for id in desktop_ids {
                if !p.desktop_ids.iter().any(|d| d == id) {
                    p.desktop_ids.push(id.clone());
                }
            }
            p.gui = Some(gui);
            p.confirmed = true;
            p.arrives = None;
        }
        self.save();
    }

    /// Mark `attr`'s install as complete and persist. Only confirmed
    /// packages reach disk, so a batch of simultaneous installs each land in
    /// `managed.json` as their own rebuild finishes — never all at once when
    /// the first of them completes. Landed on the system running, it waits
    /// for no next start ([`ManagedPkg::arrives`]).
    pub fn confirm(&mut self, attr: &str) {
        if let Some(p) = self.pkgs.iter_mut().find(|p| p.attr == attr) {
            p.confirmed = true;
            p.arrives = None;
        }
        self.save();
    }

    /// [`Self::confirm`] for an install BUILT FOR THE NEXT START, in the
    /// start `boot` (see [`ManagedPkg::arrives`]).
    pub fn confirm_for_next_start(&mut self, attr: &str, boot: &str) {
        if let Some(p) = self.pkgs.iter_mut().find(|p| p.attr == attr) {
            p.confirmed = true;
            p.arrives = Some(boot.to_owned());
        }
        self.save();
    }

    /// The packages built for a next start, each with the start it was
    /// built in.
    pub fn arriving_marks(&self) -> impl Iterator<Item = (&str, &str)> {
        self.pkgs
            .iter()
            .filter_map(|p| Some((p.attr.as_str(), p.arrives.as_deref()?)))
    }

    /// Remove a staged package from the in-memory list. It was never written
    /// (unconfirmed), so disk stays clean. Call when an install fails.
    pub fn revert(&mut self, attr: &str) {
        self.pkgs.retain(|p| p.attr != attr);
    }

    /// All managed attrs currently staged or confirmed.
    pub fn all_attrs(&self) -> Vec<String> {
        self.pkgs.iter().map(|p| p.attr.clone()).collect()
    }

    /// Confirmed GUI packages, each with the desktop ids it ships — the set
    /// the F13 drift sweep can verify against the scanned profile (a
    /// confirmed GUI attr none of whose apps are live means the profile
    /// drifted under the list, e.g. a boot into an older generation).
    /// CLI-only and gui-unknown entries are excluded: they have no scanned
    /// `.desktop` to check for.
    pub fn confirmed_gui_attrs(&self) -> Vec<(String, Vec<String>)> {
        self.pkgs
            .iter()
            .filter(|p| p.confirmed && p.gui == Some(true))
            .map(|p| (p.attr.clone(), p.desktop_ids.clone()))
            .collect()
    }

    /// Attrs whose GUI-ness was never learned (`gui == None`): adopted from
    /// the package list on startup or a migrated legacy entry, rather than
    /// classified by an install's resolve. The scan reconciler links these
    /// to their real app or marks them CLI-only.
    pub fn gui_unknown_attrs(&self) -> Vec<String> {
        self.pkgs
            .iter()
            .filter(|p| p.gui.is_none())
            .map(|p| p.attr.clone())
            .collect()
    }

    /// Attrs concluded CLI-only (`gui == Some(false)`). The scan reconciler
    /// re-checks these against the live apps: a package installed while its
    /// GUI app was ALREADY on the machine used to fall through to the CLI
    /// fallback and get cached `false` with the catalog's (wrong) ids — a
    /// phantom terminal tile shadowing a real app (the ASUS chromium /
    /// fritzing, Golem #48). A genuine CLI tool relates to no scanned app,
    /// so re-checking it every scan is a cheap no-op.
    pub fn cli_concluded_attrs(&self) -> Vec<String> {
        self.pkgs
            .iter()
            .filter(|p| p.gui == Some(false))
            .map(|p| p.attr.clone())
            .collect()
    }

    /// Desktop ids stored for `attr` (used for dock-pin resolution after
    /// a managed install without a pending grid tile).
    pub fn desktop_ids_for(&self, attr: &str) -> Vec<String> {
        self.pkgs
            .iter()
            .find(|p| p.attr == attr)
            .map(|p| p.desktop_ids.clone())
            .unwrap_or_default()
    }

    /// Drop a managed package from the cache. The actual uninstall (editing
    /// the declarative list + rebuild) is driven separately via
    /// [`crate::applier::apply_uninstall`].
    pub fn remove(&mut self, attr: &str) {
        self.pkgs.retain(|p| p.attr != attr);
        self.save();
    }

    /// Persist the attr → desktop-id / gui cache — only the *confirmed*
    /// packages (a staged-but-not-yet-installed entry never reaches disk).
    /// The declarative package list, not this file, records what is installed.
    fn save(&self) {
        let confirmed: Vec<&ManagedPkg> = self.pkgs.iter().filter(|p| p.confirmed).collect();
        crate::persist::write_json("managed", &self.json_path, &confirmed);
    }
}

/// One managed package as the indexer sees it ([`snapshot`]).
#[derive(Debug, Clone)]
pub struct Snap {
    pub attr: String,
    /// The desktop ids it ships (and its attr).
    pub desktop_ids: Vec<String>,
    pub gui: Option<bool>,
    /// Built for the next start, which has not come ([`ManagedPkg::arrives`]):
    /// whatever it is, it has nothing to be scanned before then.
    pub arriving: bool,
}

/// A read-only snapshot of the managed cache — each attr with the desktop
/// ids it ships, its GUI flag and whether it waits for the next start —
/// read straight from disk. Lets the indexer thread (which has no
/// [`ManagedDb`]) synthesize tiles for installed CLI tools that ship no
/// `.desktop`. Falls back to the declarative package list when the sidecar
/// is missing (a fresh cache), so every listed attr still gets classified.
pub fn snapshot() -> Vec<Snap> {
    let json_path = crate::persist::data_path("managed.json");
    let pkgs: Vec<ManagedPkg> = crate::persist::read_json(&json_path).unwrap_or_default();
    if !pkgs.is_empty() {
        // (The system's links are read only when a package waits.)
        let facts = pkgs
            .iter()
            .any(|p| p.arrives.is_some())
            .then(crate::install::arrival_facts);
        return pkgs
            .into_iter()
            .map(|p| Snap {
                arriving: facts.as_ref().is_some_and(|(boot, waits)| {
                    crate::install::arriving_by(p.arrives.as_deref(), boot, *waits)
                }),
                attr: p.attr,
                desktop_ids: p.desktop_ids,
                gui: p.gui,
            })
            .collect();
    }
    listed_snaps(
        crate::applier::list_attrs(),
        &crate::install::saved_on_their_way(),
    )
}

/// The list's packages as a fresh cache's snapshot — but not the ones whose
/// install is on its way (`on_their_way`): the list names one from the
/// moment its install begins, and on a machine with no sidecar yet (its
/// first app: the first session after it is installed) every scan meanwhile
/// fabricated a terminal tile for it, beside its "Installing…" tile — and on
/// the dock IN its place (the pin finds the scanned entry first). Its own
/// install classifies it once it lands (`ManagedDb::confirm`).
fn listed_snaps(listed: Vec<String>, on_their_way: &HashSet<String>) -> Vec<Snap> {
    listed
        .into_iter()
        .filter(|attr| !on_their_way.contains(attr))
        .map(|attr| Snap {
            attr: attr.clone(),
            desktop_ids: vec![attr],
            gui: None,
            arriving: false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(tag: &str) -> (ManagedDb, PathBuf) {
        let dir = std::env::temp_dir().join(format!("wr-managed-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = ManagedDb {
            pkgs: Vec::new(),
            json_path: dir.join("managed.json"),
        };
        (db, dir)
    }

    #[test]
    fn add_remove_map_and_persist() {
        let (mut d, dir) = db("crud");
        d.stage("vlc", vec!["vlc".into()]);
        d.stage("google-chrome", vec![]); // attr auto-added as its own id
                                          // stage is in-memory only — the sidecar should not exist yet
        assert!(!d.json_path.exists());
        d.confirm("vlc");
        d.confirm("google-chrome");
        assert!(d.contains("vlc"));
        // an app maps back to the attr that ships its desktop id
        assert_eq!(
            d.attr_for_app("google-chrome").as_deref(),
            Some("google-chrome")
        );
        assert!(d.removable_ids().contains("vlc"));
        // the sidecar persists and reloads to the same attrs
        let reloaded: Vec<ManagedPkg> = crate::persist::read_json(&d.json_path).unwrap();
        let mut attrs: Vec<&str> = reloaded.iter().map(|p| p.attr.as_str()).collect();
        attrs.sort_unstable();
        assert_eq!(attrs, vec!["google-chrome", "vlc"]);
        d.remove("vlc");
        assert!(!d.contains("vlc"));
        assert!(d.attr_for_app("vlc").is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn adopt_list_reconciles_with_the_declarative_set() {
        let (mut d, dir) = db("adopt");
        d.stage("vlc", vec!["vlc-real".into()]);
        d.confirm("vlc");
        // The list drops vlc and adds two new attrs.
        d.adopt_list(&["mpv".to_string(), "fzf".to_string()]);
        assert!(!d.contains("vlc"), "unlisted attr dropped");
        assert!(
            d.contains("mpv") && d.contains("fzf"),
            "listed attrs adopted"
        );
        // Adopting an unchanged set is a no-op (still consistent).
        d.adopt_list(&["fzf".to_string(), "mpv".to_string()]);
        assert!(d.contains("mpv") && d.contains("fzf"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn adopt_list_keeps_staged_entries_not_yet_listed() {
        // A restored mid-flight install is staged before its re-armed list
        // write lands on the mutation thread: adopting the (older) list must
        // not drop the stage, or the resolve loses its desktop-id mapping.
        let (mut d, dir) = db("adopt-staged");
        d.stage("signal-desktop", vec!["signal".into()]);
        d.adopt_list(&["mpv".to_string()]);
        assert!(d.contains("signal-desktop"), "staged entry survives adopt");
        assert!(d.contains("mpv"));
        // Still unconfirmed → still never written to disk.
        assert_eq!(
            d.gui_unknown_attrs().len(),
            2,
            "both entries still unclassified"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn confirmed_gui_attrs_covers_only_verifiable_packages() {
        let (mut d, dir) = db("gui-attrs");
        // Confirmed GUI app: in the sweep set, with its real desktop id.
        d.stage("chromium", vec![]);
        d.note_installed("chromium", &["chromium-browser".into()], true);
        // Confirmed CLI tool: excluded (no .desktop to check for).
        d.stage("fzf", vec![]);
        d.note_installed("fzf", &[], false);
        // Adopted, gui unknown: excluded.
        d.adopt_list(&[
            "chromium".to_string(),
            "fzf".to_string(),
            "mystery".to_string(),
        ]);
        // Staged, unconfirmed: excluded (its install is still in flight).
        d.stage("brave", vec!["brave".into()]);
        let gui = d.confirmed_gui_attrs();
        assert_eq!(gui.len(), 1);
        assert_eq!(gui[0].0, "chromium");
        assert!(gui[0].1.contains(&"chromium-browser".to_string()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn note_installed_records_real_ids_and_gui_flag() {
        let (mut d, dir) = db("note-installed");
        // A GUI app whose shipped desktop stem happens to equal its attr
        // (davinci-resolve.desktop) — the exact case that used to be
        // masked by a synthetic terminal tile.
        d.stage("davinci-resolve", vec![]);
        assert!(d.pkgs[0].gui.is_none(), "gui unknown until install lands");
        // note_installed marks confirmed + persists on its own.
        d.note_installed("davinci-resolve", &["davinci-resolve".into()], true);
        assert_eq!(d.pkgs[0].gui, Some(true), "recorded as a GUI app");
        // A CLI tool ships no desktop entry: gui is Some(false).
        d.stage("fzf", vec![]);
        d.note_installed("fzf", &[], false);
        assert_eq!(
            d.pkgs.iter().find(|p| p.attr == "fzf").unwrap().gui,
            Some(false)
        );
        // The gui flag survives a round-trip through the JSON sidecar, so
        // the indexer's snapshot can read it back and suppress a terminal
        // tile for the GUI app while keeping one for the CLI tool.
        let reloaded: Vec<ManagedPkg> = crate::persist::read_json(&d.json_path).unwrap();
        let gui_of = |attr: &str| reloaded.iter().find(|p| p.attr == attr).map(|p| p.gui);
        assert_eq!(gui_of("davinci-resolve"), Some(Some(true)));
        assert_eq!(gui_of("fzf"), Some(Some(false)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn note_installed_merges_distinct_desktop_ids() {
        let (mut d, dir) = db("note-merge");
        d.stage("chromium", vec!["chromium".into()]);
        // The real launcher differs from the attr (chromium-browser.desktop).
        d.note_installed(
            "chromium",
            &["chromium-browser".into(), "chromium".into()],
            true,
        );
        let p = &d.pkgs[0];
        assert!(p.desktop_ids.contains(&"chromium".to_string()));
        assert!(p.desktop_ids.contains(&"chromium-browser".to_string()));
        // No duplicates from re-merging the attr.
        assert_eq!(p.desktop_ids.iter().filter(|d| *d == "chromium").count(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn revert_does_not_touch_disk() {
        let (mut d, dir) = db("revert");
        d.stage("obs-studio", vec![]);
        assert!(d.contains("obs-studio"));
        // revert while install is in-flight: in-memory list reverts, disk untouched
        d.revert("obs-studio");
        assert!(!d.contains("obs-studio"));
        assert!(!d.json_path.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn desktop_ids_distinguish_wrapped_apps() {
        let (mut d, dir) = db("wrapped");
        // chromium ships a differently-named desktop entry
        d.stage("chromium", vec!["chromium-browser".into()]);
        d.confirm("chromium");
        assert_eq!(
            d.attr_for_app("chromium-browser").as_deref(),
            Some("chromium")
        );
        assert_eq!(d.attr_for_app("chromium").as_deref(), Some("chromium"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An install built for the next start says so on disk (the indexer
    /// reads it there), with the start it was built in, until its app is
    /// found.
    #[test]
    fn an_install_built_for_the_next_start_is_marked_until_its_app_is_found() {
        let (mut d, dir) = db("next-start");
        d.stage("audacity", vec!["audacity".into()]);
        d.confirm_for_next_start("audacity", "boot-a");
        assert_eq!(
            d.arriving_marks().collect::<Vec<_>>(),
            [("audacity", "boot-a")]
        );
        let on_disk: Vec<ManagedPkg> = crate::persist::read_json(&d.json_path).unwrap();
        assert_eq!(on_disk[0].arrives.as_deref(), Some("boot-a"));
        assert!(on_disk[0].confirmed && on_disk[0].gui.is_none());
        // The start after: its app is found, the mark goes.
        d.note_installed("audacity", &["org.audacityteam.Audacity".into()], true);
        assert_eq!(d.arriving_marks().count(), 0);
        let on_disk: Vec<ManagedPkg> = crate::persist::read_json(&d.json_path).unwrap();
        assert_eq!(on_disk[0].arrives, None);
        // Landed on the system running after all (its install applied again
        // with no restart waiting): it waits no more either.
        d.stage("krita", vec![]);
        d.confirm_for_next_start("krita", "boot-a");
        d.confirm("krita");
        assert_eq!(d.arriving_marks().count(), 0);
        // A sidecar from before the mark reads as not waiting.
        let old: Vec<ManagedPkg> =
            serde_json::from_str(r#"[{"attr":"vlc","desktop_ids":["vlc"],"gui":true}]"#).unwrap();
        assert_eq!(old[0].arrives, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// With no sidecar yet (a machine's first app), the snapshot is the
    /// list's — less the installs on their way: the list names an app from
    /// the moment its install begins, and a terminal tile was made for it
    /// for as long as it built (an hour behind the first boot's build).
    #[test]
    fn a_fresh_cache_makes_no_terminal_tile_for_an_install_on_its_way() {
        let listed = vec!["audacity".to_owned(), "htop".to_owned()];
        let flying: HashSet<String> = ["audacity".to_owned()].into_iter().collect();
        let snaps = listed_snaps(listed.clone(), &flying);
        assert_eq!(
            snaps.iter().map(|s| s.attr.as_str()).collect::<Vec<_>>(),
            ["htop"]
        );
        assert!(snaps.iter().all(|s| s.gui.is_none() && !s.arriving));
        // Nothing on its way: the whole list, as before.
        assert_eq!(listed_snaps(listed, &HashSet::new()).len(), 2);
    }

    #[test]
    fn gui_unknown_tracks_unclassified_attrs() {
        let (mut d, dir) = db("gui-unknown");
        d.stage("chromium", vec!["chromium".into()]);
        d.confirm("chromium");
        // Adopted / migrated: installed but GUI-ness not yet learned.
        assert_eq!(d.gui_unknown_attrs(), vec!["chromium".to_string()]);
        // The scan reconciler links it to its real app → no longer unknown.
        d.note_installed("chromium", &["chromium-browser".into()], true);
        assert!(d.gui_unknown_attrs().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn only_confirmed_installs_reach_disk() {
        // The concurrency guarantee: staging several packages at once (a
        // batch of simultaneous drags) must not write the not-yet-installed
        // ones to disk when the first finishes — that used to give brave a
        // phantom terminal tile while chromium's install completed first.
        let (mut d, dir) = db("confirmed");
        d.stage("chromium", vec!["chromium".into()]);
        d.stage("brave", vec!["brave".into()]);
        d.confirm("chromium"); // chromium's rebuild finished first
        let on_disk: Vec<ManagedPkg> = crate::persist::read_json(&d.json_path).unwrap();
        let attrs: Vec<&str> = on_disk.iter().map(|p| p.attr.as_str()).collect();
        assert_eq!(
            attrs,
            vec!["chromium"],
            "only the confirmed install written"
        );
        // Reloaded packages are confirmed by definition.
        assert!(on_disk[0].confirmed);
        // brave lands once its own install confirms.
        d.confirm("brave");
        let on_disk: Vec<ManagedPkg> = crate::persist::read_json(&d.json_path).unwrap();
        let mut attrs: Vec<&str> = on_disk.iter().map(|p| p.attr.as_str()).collect();
        attrs.sort_unstable();
        assert_eq!(attrs, vec!["brave", "chromium"]);
        std::fs::remove_dir_all(&dir).ok();
    }
}

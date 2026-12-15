//! The install flow: drag-to-install pending tiles, resolving finished
//! installs to their real apps, uninstall bookkeeping, the "try it"
//! launch, and the nix worker's event handling.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use calloop::timer::{TimeoutAction, Timer};
use serde::{Deserialize, Serialize};
use tracing::{debug, error, info, warn};
use waverunner_core::index::AppEntry;

use waverunner_proto::Command;

use crate::state::Target;
use crate::{applier, apps, content, launch, nix};
use crate::{App, PkgIndexState};

/// A package dropped into the Apps grid and now installing in place. It
/// renders as a grid tile (dimmed, "Installing…") at the slot it was
/// dropped on, and — once the switch succeeds — is replaced there by the
/// real app. A failure keeps the tile (flashing "Failed"); clicking it
/// retries.
pub(crate) struct PendingInstall {
    /// nixpkgs attribute — the install target and the tile's grid id.
    pub(crate) attr: String,
    /// Display name / version for the tile label.
    pub(crate) name: String,
    pub(crate) version: String,
    /// Desktop ids the package ships: when one appears as a real app
    /// after install, that app takes this tile's slot.
    pub(crate) desktop_ids: Vec<String>,
    /// Grid id the installed app should land *before* (`None` = end) —
    /// the app displayed at the drop slot when it was let go.
    pub(crate) anchor: Option<String>,
    /// Storage page of a grid drop with no anchor (a page's empty tail,
    /// or the ghost page): the app lands at THIS page's end. Without it,
    /// anchorless installs fell to the order's default — the LAST page —
    /// teleporting an end-of-page-1 drop onto page 2 (Max, 2026-08-31).
    pub(crate) grid_page: Option<usize>,
    /// Dropped on the dock instead of the grid: the tile pins there at this
    /// slot (not a grid cell), and the finished app takes the same slot.
    pub(crate) dock_slot: Option<usize>,
    /// Dropped into (or onto, creating) a box: the tile is a member of this
    /// group id while installing, and the finished app replaces it in place.
    pub(crate) box_dest: Option<String>,
    /// Reserved-tail icon slot (`0..PENDING_INSTALL_CAP`); its texture
    /// layer is `pkg_layer_base + RANK_HITS_MAX + slot`.
    pub(crate) icon_slot: usize,
    /// Snapshot of the package's rasterized icon, re-uploaded after every
    /// rescan (which rebuilds the texture array). Empty = letter tile.
    pub(crate) icon_pixels: Vec<u8>,
    /// True when the icon is a generated letter tile, not a real icon.
    pub(crate) placeholder: bool,
    /// Last attempt failed; the tile shows "Failed" and a click retries.
    pub(crate) failed: bool,
    /// When the (current) install attempt began — drives the progress ring.
    /// Reset on a retry so the ring restarts from empty.
    pub(crate) started: Instant,
    /// Set when the rebuild actually finished (`Done` ok): the ring then
    /// eases to a full circle over [`INSTALL_RING_FILL`] before the deferred
    /// rescan swaps in the real app, so even a quick install fills the ring
    /// instead of popping at 20%.
    pub(crate) completed_at: Option<Instant>,
    /// When the post-fill rescan last fired (`None` = not yet). It fires at
    /// hold-end, then RE-ARMS every [`RESOLVE_RESCAN_RETRY`] while the tile
    /// stays unresolved: the hold-end scan can run before the switch's
    /// ASYNC user activation (home-manager) has materialized the new
    /// `.desktop` — a one-shot latch then strands a finished tile on
    /// "Installing…" until unrelated activity happens to rescan (the ASUS,
    /// audacity 2026-09-09: 91 s instead of the 1.4 s flourish). Resolution
    /// removes the tile, which stops the retries.
    pub(crate) last_rescan: Option<Instant>,
    /// BUILT FOR THE NEXT START: the boot (its `boot_id`) in which the
    /// install landed while the machine waited for a restart into the
    /// system that has the app (see [`system_waits_for_restart`]). Its tile
    /// then rests — "After restart", the ring full and still — and nothing
    /// guesses its app until the machine starts the new system.
    pub(crate) arriving: Option<String>,
}

/// On-disk snapshot of one [`PendingInstall`] tile (`pending-installs.json`):
/// everything needed to re-arm the install after a daemon restart — an HM
/// switch restarts changed user units mid-session, but the root helper's
/// rebuild continues regardless, so on restart the re-armed
/// [`crate::applier::apply_install`] fast-completes (a run landed while we
/// were dead), joins the still-building run, or retries a failed one.
/// The tile's icon pixels live in a sidecar `pending-icon-<attr>.rgba`.
#[derive(Serialize, Deserialize)]
struct SavedPending {
    attr: String,
    name: String,
    version: String,
    desktop_ids: Vec<String>,
    anchor: Option<String>,
    grid_page: Option<usize>,
    dock_slot: Option<usize>,
    box_dest: Option<String>,
    /// Unix epoch the (current) attempt began — restored so the progress
    /// ring resumes where it was instead of restarting from zero.
    started_epoch: f64,
    failed: bool,
    placeholder: bool,
    /// [`PendingInstall::arriving`]: the restore keeps such a tile until
    /// the machine has started the system its app is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    arriving: Option<String>,
    /// Its rebuild landed ([`PendingInstall::completed_at`]): no longer on
    /// its way for the indexer ([`saved_on_their_way`]).
    #[serde(default)]
    built: bool,
}

/// Everything install-related that must survive a daemon restart: the
/// pending grid tiles and the tile-less managed installs (dock drops /
/// slots-full fallback).
#[derive(Serialize, Deserialize, Default)]
struct SavedInstallState {
    tiles: Vec<SavedPending>,
    managed: Vec<String>,
}

/// `pending-installs.json` in the daemon's data dir.
fn pending_state_path() -> PathBuf {
    crate::persist::data_path("pending-installs.json")
}

/// The attrs whose install is on its way, as last saved: for the indexer
/// thread, which has no `App` (see `managed::snapshot`). A tile's while it
/// builds — not once built (its install classifies it then; were the
/// sidecar not written, a finished command-line tool would wait for a tile
/// forever) nor failed; a tile-less install's until it lands.
pub(crate) fn saved_on_their_way() -> HashSet<String> {
    crate::persist::read_json::<SavedInstallState>(&pending_state_path())
        .map(|s| {
            s.tiles
                .into_iter()
                .filter(|t| !t.failed && !t.built)
                .map(|t| t.attr)
                .chain(s.managed)
                .collect()
        })
        .unwrap_or_default()
}

/// Sidecar holding one pending tile's raw RGBA icon pixels. The attr
/// charset (`[A-Za-z0-9._-]`, see [`crate::applier`]) is filename-safe.
fn pending_icon_path(attr: &str) -> PathBuf {
    crate::persist::data_path(&format!("pending-icon-{attr}.rgba"))
}

/// Current unix epoch as fractional seconds.
fn epoch_now() -> f64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Progress fraction for an install's ring, given how long it has been
/// running. `nixos-rebuild` reports no real percentage, so this fakes the
/// feel of a real installer with two eased phases: a brisk climb to ~85%,
/// then a slow crawl through the last stretch that never quite fills. The
/// tile is replaced by the real app on completion, which reads as 100%.
pub(crate) fn install_ring_progress(elapsed: Duration) -> f32 {
    // `nixos-rebuild` reports no real percentage, and any exponential ease is
    // front-loaded (rushes early, crawls forever near the top). So advance
    // *linearly* over an expected build window — an even pace, where the first
    // half takes as long as the second — and only if the build overruns that
    // estimate do we ease slowly through the last sliver. The tile is replaced
    // by the real app on completion, which reads as 100% however far we got.
    const EXPECTED: f32 = 55.0; // seconds of even, linear climb to `LINEAR_TO`
    const LINEAR_TO: f32 = 0.85;
    let t = elapsed.as_secs_f32();
    if t < EXPECTED {
        LINEAR_TO * (t / EXPECTED)
    } else {
        // Past the estimate: crawl the remaining sliver so it still inches.
        LINEAR_TO + 0.12 * (1.0 - (-(t - EXPECTED) / 40.0).exp())
    }
}

/// How long the ring takes to ease from wherever it was to a full circle
/// once the rebuild finishes.
pub(crate) const INSTALL_RING_FILL: Duration = Duration::from_millis(420);

/// After the ring fills, a glass-shine streak sweeps across the icon for this
/// long before the real app is swapped in — a slow, deliberate reveal.
pub(crate) const INSTALL_SHINE: Duration = Duration::from_millis(950);

/// Total time a finished install is held before the real app swaps in: the
/// ring fill, then the shine sweep. Computed from the two so they never drift.
/// The app's appearance is deferred this long so the whole completion flourish
/// always plays.
pub(crate) const INSTALL_HOLD: Duration = INSTALL_RING_FILL.saturating_add(INSTALL_SHINE);

/// How often the post-fill rescan re-fires while a finished tile stays
/// unresolved (see `PendingInstall::last_rescan`). Only an abnormal state
/// keeps it firing — normally the first or second scan resolves the tile
/// and removes it.
pub(crate) const RESOLVE_RESCAN_RETRY: Duration = Duration::from_secs(2);

/// Shine-sweep progress in `0.0..=1.0` for a finished install, or a negative
/// value while the ring is still filling (no shine yet) or when not finished.
pub(crate) fn install_shine(completed_at: Option<Instant>) -> f32 {
    match completed_at {
        Some(done) => {
            let e = done.elapsed();
            if e < INSTALL_RING_FILL {
                -1.0
            } else {
                ((e - INSTALL_RING_FILL).as_secs_f32() / INSTALL_SHINE.as_secs_f32())
                    .clamp(0.0, 1.0)
            }
        }
        None => -1.0,
    }
}

/// A just-installed app surfaced on the dock because the launcher was closed
/// when it finished: a one-shot shine plays, and it stays there — temp-pinned
/// and hidden from the grid — until it has been opened and then closed, when
/// it returns to its grid slot. In-memory only; never persisted.
pub(crate) struct InstallNotify {
    /// The installed app's grid entry id (temp-pinned onto the dock).
    pub(crate) id: String,
    /// When the one-shot dock shine started.
    pub(crate) shine_at: Instant,
    /// Whether the app has been opened at least once (a window seen): only
    /// then does its next close return it to the grid.
    pub(crate) seen_running: bool,
}

/// One-shot dock-shine progress `0.0..=1.0` for a just-installed notify, or a
/// negative value once the single sweep has played out.
pub(crate) fn dock_notify_shine(shine_at: Instant) -> f32 {
    let e = shine_at.elapsed();
    if e >= INSTALL_SHINE {
        -1.0
    } else {
        (e.as_secs_f32() / INSTALL_SHINE.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// A webapp installs instantly (it's only a classification flip), but we fake
/// this much of a "build" so it lands with the exact same progress ring as a
/// package instead of just snapping onto the grid. `+ INSTALL_RING_FILL` of
/// completion sweep lands the whole thing at ~4 s.
pub(crate) const WEBAPP_BUILD: Duration = Duration::from_millis(3600);

/// A webapp whose install ring is playing: it is already placed on the grid
/// (and in `managed_webapps`), this just drives its ring for the fake build.
pub(crate) struct PendingWebapp {
    /// The grid entry id (`webapp-<slug>`) the ring draws over.
    pub(crate) id: String,
    pub(crate) started: Instant,
    /// Set once the fake build elapses: the ring then eases to full.
    pub(crate) completed_at: Option<Instant>,
}

impl PendingWebapp {
    /// Ring fraction: a linear climb to `LINEAR_TO` over [`WEBAPP_BUILD`],
    /// then an ease-out to a full ring over [`INSTALL_RING_FILL`] — the same
    /// shape a package shows, but on a known 4 s timeline.
    pub(crate) fn ring_fraction(&self) -> f32 {
        const LINEAR_TO: f32 = 0.85;
        match self.completed_at {
            None => {
                let k =
                    (self.started.elapsed().as_secs_f32() / WEBAPP_BUILD.as_secs_f32()).min(1.0);
                LINEAR_TO * k
            }
            Some(done) => {
                let k = (done.elapsed().as_secs_f32() / INSTALL_RING_FILL.as_secs_f32())
                    .clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - k) * (1.0 - k);
                LINEAR_TO + (1.0 - LINEAR_TO) * ease
            }
        }
    }
}

impl PendingInstall {
    /// Whether the tile moves now (frames keep coming for it): its ring
    /// climbing, filling or shining. A failed tile stands still, and so does
    /// one whose app comes at the next start once its ring is full: it may
    /// stand there an hour, or a day, and a frame a refresh for it was the
    /// whole dock drawing at the screen's rate all that time.
    pub(crate) fn animates(&self) -> bool {
        let resting = self.arriving.is_some() && self.completed_at.is_some_and(|c| c.elapsed() >= INSTALL_RING_FILL);
        !(self.failed || resting)
    }

    /// Whether its app is looked for again ([`RESOLVE_RESCAN_RETRY`]): its
    /// rebuild landed and the flourish played. Never while its app waits for
    /// the next start — no scan can find it before then.
    pub(crate) fn wants_rescan(&self) -> bool {
        self.arriving.is_none() && self.completed_at.is_some_and(|c| c.elapsed() >= INSTALL_HOLD)
    }

    /// The progress-ring fraction to draw right now: the linear time estimate
    /// while building, then — once the rebuild has actually finished — an
    /// ease-out from that point to a full ring over [`INSTALL_RING_FILL`].
    pub(crate) fn ring_fraction(&self) -> f32 {
        match self.completed_at {
            None => install_ring_progress(self.started.elapsed()),
            Some(done) => {
                let base = install_ring_progress(done.duration_since(self.started));
                let k = (done.elapsed().as_secs_f32() / INSTALL_RING_FILL.as_secs_f32())
                    .clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - k) * (1.0 - k); // ease-out to full
                base + (1.0 - base) * ease
            }
        }
    }
}

/// Minimum query length before the package index is ranked — one
/// character matches half of nixpkgs and helps no one.
pub(crate) const PKG_QUERY_MIN: usize = 2;

/// The Install row's "More" cell (`pkg_results`).
pub(crate) const PKG_MORE_ID: &str = "golem:install-more";

/// How long a failed install/remove flashes "Failed" on its cell.
pub(crate) const FAIL_FLASH: Duration = Duration::from_secs(5);

/// How long the dock flashes into view when a just-installed app lands
/// (while auto-hidden): the landing bounce plays, then the dock rests 2s
/// so the arrival registers, before it slides back away.
/// (= `BOUNCE_DURATION` + 2s.)
pub(crate) const INSTALL_REVEAL: Duration = Duration::from_millis(550 + 2000);

/// Lowercase alphanumerics only — used to loosely relate a package attr
/// to the desktop id it installs (`chromium` ~ `chromium-browser`).
fn normalize_id(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Minimum normalized length before a *fuzzy* (substring/prefix) relation is
/// trusted. Equality always relates. Without this guard a short attr latched
/// onto any unrelated app that happened to contain it: nixpkgs really ships
/// `R`, `go` and `mc`, and "go" ~ "google-chrome" by substring — resolving
/// (and later UNINSTALL-mapping) the wrong app.
const FUZZY_MIN: usize = 3;

/// Fuzzy relation between a package attr and a desktop id: normalized
/// equality, or a substring either way when the shorter side is distinctive
/// enough ([`FUZZY_MIN`]). Pure — this is the seam both resolve paths share.
fn ids_relate(attr: &str, id: &str) -> bool {
    let key = normalize_id(attr);
    let n = normalize_id(id);
    if key.is_empty() || n.is_empty() {
        return false;
    }
    if key == n {
        return true;
    }
    key.len().min(n.len()) >= FUZZY_MIN && (n.contains(&key) || key.contains(&n))
}

/// The startup-reconcile relation: the attr as a *prefix* of the app id
/// (`chromium` → `chromium-browser`); equality always; prefix only when the
/// key is distinctive ([`FUZZY_MIN`] — else `go` claims `google-chrome`).
fn attr_prefixes_id(attr: &str, id: &str) -> bool {
    let key = normalize_id(attr);
    let n = normalize_id(id);
    if key.is_empty() {
        return false;
    }
    key == n || (key.len() >= FUZZY_MIN && n.starts_with(&key))
}

/// The package a `.desktop` file comes from, by where it really lives:
/// `/nix/store/<hash>-audacity-4.0.0/share/applications/…` → `audacity`.
/// The name ends where nix's own `parseDrvName` ends it: at the first `-`
/// that is not followed by a letter (`google-chrome-131.0` → `google-chrome`).
/// `None` for a file outside the store (the owner's own, a Flatpak's).
fn store_package(real: &std::path::Path) -> Option<String> {
    let rest = real.strip_prefix("/nix/store").ok()?;
    let dir = rest.components().next()?.as_os_str().to_str()?;
    let (_hash, name) = dir.split_once('-')?;
    let b = name.as_bytes();
    let end = (0..b.len())
        .find(|&i| b[i] == b'-' && !b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic()))
        .unwrap_or(b.len());
    (end > 0).then(|| name[..end].to_owned())
}

/// A confirmed GUI package none of whose ids is live may still be THERE
/// under a NEW id: an update renamed its `.desktop` (NixOS 26.11's
/// Audacity 4: `audacity` → `org.audacityteam.Audacity`), and the F13
/// sweep took it for drift and forced an apply at every dock start.
/// The proof is the file itself: a scanned app whose id relates to the
/// attr AND whose `.desktop` lives in a store path named for the package
/// (`apps` = id + where its file really lives). A boot into an older
/// generation has no such file, so a real drift still forces its apply;
/// an app of the same name from elsewhere (a Flatpak) is not the package.
fn renamed_app(
    attr: &str,
    apps: &[(String, std::path::PathBuf)],
    claimed: &HashSet<String>,
) -> Option<String> {
    apps.iter()
        .filter(|(id, _)| !claimed.contains(id.as_str()) && ids_relate(attr, id))
        .find(|(_, real)| store_package(real).is_some_and(|p| ids_relate(attr, &p)))
        .map(|(id, _)| id.clone())
}

/// Resolve one finished install to its scanned app: a shipped desktop id
/// present in the scan wins; else a newly-appeared app related to the attr.
/// An id already claimed by another install is never reused. Pure — the
/// tile and managed (dock-drop) paths both resolve through here.
fn resolve_hit(
    attr: &str,
    desktop_ids: &[String],
    current: &HashSet<String>,
    newly: &[String],
    claimed: &HashSet<String>,
) -> Option<String> {
    desktop_ids
        .iter()
        .find(|d| current.contains(d.as_str()) && !claimed.contains(d.as_str()))
        .cloned()
        .or_else(|| {
            newly
                .iter()
                .find(|id| !claimed.contains(id.as_str()) && ids_relate(attr, id))
                .cloned()
        })
}

/// THE PACKAGES' ICONS on the dock's side: the `RANK_HITS_MAX` layers of the
/// texture array's reserved tail, each HELD BY ONE PACKAGE (its attr) for as
/// long as it is among the hits — so a package of the last keystroke's answer
/// keeps its icon as the next answer comes (every answer used to put the
/// installer box on every cell until all its icons came together).
#[derive(Default)]
pub(crate) struct PkgIcons {
    slots: Vec<Option<PkgSlot>>,
}

struct PkgSlot {
    attr: String,
    /// Its icon's pixels (kept to be put back when the array is made
    /// again); empty while it is asked for.
    pixels: Vec<u8>,
    placeholder: bool,
}

impl PkgIcons {
    /// The new hits: each keeps the slot it holds, the others take one let
    /// go by a package no longer among them. Which hits (their indices)
    /// have no icon yet, in their order.
    pub(crate) fn take(&mut self, hits: &[nix::PkgEntry]) -> Vec<usize> {
        self.slots.resize_with(nix::RANK_HITS_MAX, || None);
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(|s| !hits.iter().any(|h| h.attr == s.attr)) {
                *slot = None;
            }
        }
        let mut lacking = Vec::new();
        for (i, hit) in hits.iter().enumerate() {
            let held = self.slots.iter().position(|s| s.as_ref().is_some_and(|s| s.attr == hit.attr));
            let slot = match held {
                Some(slot) => slot,
                None => match self.slots.iter().position(Option::is_none) {
                    Some(free) => {
                        self.slots[free] = Some(PkgSlot { attr: hit.attr.clone(), pixels: Vec::new(), placeholder: true });
                        free
                    }
                    None => continue, // (more hits than layers: the box)
                },
            };
            if self.slots[slot].as_ref().is_some_and(|s| s.pixels.is_empty()) {
                lacking.push(i);
            }
        }
        lacking
    }

    /// `attr`'s icon has come: its slot, unless it is no longer a hit.
    pub(crate) fn put(&mut self, attr: String, pixels: Vec<u8>, placeholder: bool) -> Option<usize> {
        let slot = self.slots.iter().position(|s| s.as_ref().is_some_and(|s| s.attr == attr))?;
        self.slots[slot] = Some(PkgSlot { attr, pixels, placeholder });
        Some(slot)
    }

    /// `attr`'s slot and placeholder flag, once its icon is in.
    pub(crate) fn ready(&self, attr: &str) -> Option<(usize, bool)> {
        self.slots
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.attr == attr && !s.pixels.is_empty()))
            .map(|i| (i, self.slots[i].as_ref().is_some_and(|s| s.placeholder)))
    }

    pub(crate) fn pixels(&self, slot: usize) -> Option<&[u8]> {
        self.slots.get(slot)?.as_ref().map(|s| s.pixels.as_slice()).filter(|p| !p.is_empty())
    }

    /// One past the highest layer holding an icon.
    pub(crate) fn used(&self) -> usize {
        self.slots.iter().rposition(|s| s.as_ref().is_some_and(|s| !s.pixels.is_empty())).map_or(0, |i| i + 1)
    }
}

/// Whether the hits up may show for `query`. Any while a word is being
/// typed (a 1-letter query keeps what is up: no flash to empty), but the
/// EMPTY query shows only its own storefront: the hits of the query just
/// cleared (Esc) came up for one frame with blank icons, an Install row for
/// a search that was gone (the manual's box recording, 22-Nov).
fn hits_fit(query: &str, hits_query: Option<&str>) -> bool {
    !query.is_empty() || hits_query == Some("")
}

/// A SYSTEM MADE FOR THE NEXT START (2026-12-15; Max, 13-Dic, the cut's
/// rehearsal in a VM). In the first session of a machine just installed from
/// the ISO the owner's account does not have its name yet (it takes it at
/// the next start), and
/// the system refuses to switch, live, to one that renames a logged-in
/// account: golem-rebuild makes that system the one the next start boots
/// instead, and the apply says "done". An app asked then is BUILT for the
/// next start: its `.desktop` comes with the restart. Read as the system
/// reads it (Controls → Golem's "a version waits for a restart"): the newest
/// system made is not the one running.
pub(crate) fn system_waits_for_restart() -> bool {
    waits_in(&crate::golem_page::root())
}

/// [`system_waits_for_restart`] on the machine under `root`.
fn waits_in(root: &std::path::Path) -> bool {
    let real = |p: &str| std::fs::canonicalize(root.join(p)).ok();
    match (real("nix/var/nix/profiles/system"), real("run/current-system")) {
        (Some(newest), Some(running)) => newest != running,
        _ => false,
    }
}

/// This start's own name (the kernel's `boot_id`): an app built for the next
/// start waits only within the start it was built in. Empty where unread.
pub(crate) fn this_boot() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

/// What says whether an app built for the next start still waits: this
/// start, and whether the machine waits for a restart.
pub(crate) fn arrival_facts() -> (String, bool) {
    (this_boot(), system_waits_for_restart())
}

/// Whether an app built for the next start in the start `mark` is still to
/// come: the machine has not started again since, and still waits for it.
/// Started again — into that system or a later one, which have it too — or
/// switched to it live, the app is there.
pub(crate) fn arriving_by(mark: Option<&str>, boot: &str, waits: bool) -> bool {
    waits && mark == Some(boot)
}

/// What the restore makes of a tile saved while its install was under way.
#[derive(Debug, PartialEq, Eq)]
enum Restore {
    /// Its install finished while the dock was away and its app is in the
    /// grid: the tile goes (an "installing" ring that can never complete
    /// starved the loop — Golem changes.md #37/#40).
    Drop,
    /// Still to be installed: staged and re-armed.
    Rearm,
    /// It failed: back as "Failed", a click retries.
    Failed,
    /// Built for the next start, which has not come: back at rest.
    Arriving,
    /// Built for a start that has come: its app is looked for at once and
    /// lands where the tile stood — the dock's slot, the box, the grid's
    /// place (dropped, a tile let go on the dock left a pin with no app).
    Landed,
}

/// The restore's choice for a saved tile: `installed` = its install is done
/// (`applier::is_installed`), `listed` = its attr is still on the list,
/// `arriving` = the start its app was built for the next one in.
fn restore_as(failed: bool, installed: bool, listed: bool, arriving: Option<&str>, boot: &str, waits: bool) -> Restore {
    match arriving {
        // (Taken off the list since: nothing comes to land.) Whether its
        // install is "done" is not asked — another install may be under
        // way, the list newer than the last run.
        Some(_) if !listed => Restore::Drop,
        Some(_) if arriving_by(arriving, boot, waits) => Restore::Arriving,
        Some(_) => Restore::Landed,
        None if installed => Restore::Drop,
        None if failed => Restore::Failed,
        None => Restore::Rearm,
    }
}

/// A finished install's tile as the resolve sees it.
struct Finished<'a> {
    attr: &'a str,
    desktop_ids: &'a [String],
    /// Its app comes at the next start ([`PendingInstall::arriving`]).
    arriving: bool,
}

/// What each finished tile has become: (its index, the app's id, whether it
/// is a GUI app). Layered as [`App::resolve_pending_installs`] tells: (1) a
/// shipped desktop id in the scan, or a newly appeared app related to the
/// attr; (2) the lone new app when a single install is outstanding; (3) a
/// command-line tool's own synthetic tile, or the related app already in the
/// grid (#48). Only (1) is SEEN; (2) and (3) are guesses from what the scan
/// lacks — and an app built for the next start lacks everything until then:
/// it was resolved as a terminal tool and pinned on the dock with its shine
/// (13-Dic). It takes no guess.
fn tiles_resolved(
    tiles: &[Finished],
    current: &HashSet<String>,
    newly: &[String],
    cli_ids: &HashSet<String>,
    claimed: &mut HashSet<String>,
) -> Vec<(usize, String, bool)> {
    let mut resolved: Vec<(usize, String, bool)> = Vec::new();
    for (i, t) in tiles.iter().enumerate() {
        if let Some(app_id) = resolve_hit(t.attr, t.desktop_ids, current, newly, claimed) {
            claimed.insert(app_id.clone());
            resolved.push((i, app_id, true));
        }
    }
    // The guesses are for the apps that are on this system.
    let guessed = |i: usize| !tiles[i].arriving;
    // (2) A single outstanding install ↔ a single new app (covers
    // reverse-DNS ids that share no substring with the attr).
    let still: Vec<usize> =
        (0..tiles.len()).filter(|&i| guessed(i) && !resolved.iter().any(|r| r.0 == i)).collect();
    let leftover: Vec<&String> = newly.iter().filter(|id| !claimed.contains(*id)).collect();
    if let ([i], [app_id]) = (still.as_slice(), leftover.as_slice()) {
        claimed.insert((*app_id).clone());
        resolved.push((*i, (*app_id).clone(), true));
    }
    // (3) A command-line tool: a tile that matched no scanned GUI app but
    // has a synthetic CLI tile (id == attr) lands as that tile — unless an
    // unclaimed app already in the scan relates to the attr: that is the
    // real app (chromium dragged in while `chromium-browser` sits in the
    // grid, the #3 catalog overlap), never a phantom terminal tile (#48).
    for (i, t) in tiles.iter().enumerate() {
        if !guessed(i) || resolved.iter().any(|r| r.0 == i) || !cli_ids.contains(t.attr) {
            continue;
        }
        match current.iter().find(|id| !claimed.contains(id.as_str()) && ids_relate(t.attr, id)).cloned() {
            Some(app_id) => {
                claimed.insert(app_id.clone());
                resolved.push((i, app_id, true));
            }
            None => resolved.push((i, t.attr.to_owned(), false)),
        }
    }
    resolved
}

impl App {
    /// A message from the nix threads: the index became searchable, a
    /// rank answer arrived, or a profile mutation finished.
    pub(crate) fn on_nix_event(&mut self, event: nix::Event) {
        match event {
            nix::Event::IndexReady(count) => {
                info!("package index ready: {count} packages");
                if self.pkg_state == PkgIndexState::Ready {
                    // A fresh index after the first: every answer again.
                    self.pkg_asked = None;
                    self.pkg_hits_query = None;
                }
                self.pkg_state = PkgIndexState::Ready;
                self.refilter();
            }
            nix::Event::IndexFailed => {
                self.pkg_state = PkgIndexState::Failed;
                self.schedule_frame();
            }
            nix::Event::Ranked { query, hits, main } => {
                self.pkg_hits = hits;
                self.pkg_main = main;
                // Re-render only if the answer matches what's typed; an
                // outdated one keeps waiting for its follower.
                let current = query == self.search.query;
                if current {
                    self.pkg_ask_icons(&query);
                }
                self.pkg_hits_query = Some(query);
                if current {
                    self.refilter();
                }
            }
            nix::Event::Details { attr, details } => self.page_details(&attr, details),
            nix::Event::HitIcons { query, icons } => {
                let base = self.pkg_layer_base;
                let mut came = false;
                for icon in icons {
                    let Some(slot) = self.pkg_icons.put(icon.attr, icon.pixels, icon.placeholder) else {
                        continue; // no longer among the hits
                    };
                    came = true;
                    if let (Some(renderer), Some(pixels)) = (self.renderer.as_mut(), self.pkg_icons.pixels(slot)) {
                        renderer.update_icon_layer(base + slot as u32, pixels);
                    }
                }
                if came && query == self.search.query {
                    // Transients hold per-entry layer/placeholder:
                    // rebuild them onto the fresh icons.
                    self.refilter();
                }
            }
            nix::Event::Realized {
                attr,
                ok,
                terminal,
                program,
                version,
            } => {
                // A "try it" build finished: run it now that it's built
                // (instant), or flash "Failed" if the build died.
                debug!("realize {attr}: ok={ok} terminal={terminal} program={program:?}");
                self.busy_ids.remove(&attr);
                self.launching.remove(&attr);
                if ok {
                    let exec = if terminal {
                        // Drop into a `nix shell` with the tool on PATH so
                        // it can be run repeatedly, with any arguments,
                        // behind the shared Golem banner naming the
                        // command to run. (A bare `nix run` would run it
                        // once into a shell where it isn't on PATH.)
                        let pkg = attr.rsplit('.').next().unwrap_or(&attr);
                        let prog = program.as_deref().unwrap_or(pkg);
                        let banner = launch::banner_cmd(pkg, version.as_deref(), prog);
                        format!(
                            "export NIXPKGS_ALLOW_UNFREE=1; {banner} \
                             exec nix shell --impure nixpkgs#{attr}"
                        )
                    } else {
                        // A GUI app runs headless and shows its window.
                        format!("NIXPKGS_ALLOW_UNFREE=1 nix run --impure nixpkgs#{attr}")
                    };
                    if let Err(e) = launch::launch(&exec, terminal, &self.config.launch.terminal) {
                        error!("try-launch of {attr} failed: {e:#}");
                    }
                } else {
                    self.flash_failed(attr);
                }
                self.update_hover();
                self.schedule_frame();
            }
            // A startup-reconcile run (F13), not a user install: on success
            // the system now provably matches the list — rescan so any app
            // the run (re)materialized appears. No tile, no busy id.
            nix::Event::Done {
                id,
                op,
                ok,
                desktop_ids,
            } => {
                debug!("declarative op for {id}: ok={ok}");
                // A module's Apply counts its programs home.
                match &op {
                    nix::DoneOp::Remove { attr } => self.module_program_done(&attr.clone(), ok),
                    nix::DoneOp::Install => self.module_program_done(&id.clone(), ok),
                    nix::DoneOp::Reconcile => {}
                }
                // The screen reader's, well or not: the Accessibility page
                // stops saying "Installing…" (2026-11-09).
                if matches!(op, nix::DoneOp::Install) && id == crate::access_page::READER_ATTR {
                    crate::access_page::install_done();
                }
                match op {
                    nix::DoneOp::Reconcile => {
                        if ok {
                            info!("startup reconcile applied; rescanning");
                            self.indexer.request_rescan_fresh();
                        } else {
                            warn!("startup reconcile failed; leaving state for the next run");
                        }
                        return;
                    }
                    nix::DoneOp::Remove { attr } => {
                        // Routed by the EVENT's kind, never by the
                        // `uninstalling` map (#57): a rescan landing between
                        // the switch removing the desktop files and the
                        // worker noticing completion prunes the map first,
                        // and the Done then mis-routed into the install
                        // branch — confirming the very managed entry it
                        // should remove, and skipping the residue sweep
                        // (reproduced 12/12 on the ASUS batch, 2026-09-10).
                        self.busy_ids.remove(&id);
                        if ok {
                            // Residue sweep (#60) BEFORE the cache entry
                            // goes: the stored desktop ids are match
                            // candidates. The app's config/cache/data dirs
                            // follow it into the Recycle Bin.
                            let mut ids = self.managed.desktop_ids_for(&attr);
                            ids.push(id.clone());
                            crate::residue::sweep(&attr, &ids);
                            self.managed.remove(&attr);
                            self.pins.unpin(&id);
                            // An app built for the next start, taken off
                            // before it came (the Golem page's undo, a
                            // module switched off): its tile goes with it.
                            if self.pending_installs.iter().any(|p| p.attr == attr && p.arriving.is_some()) {
                                self.remove_pending(&attr);
                            }
                            self.recompute_removable();
                            self.indexer.request_rescan_fresh();
                            // The `uninstalling` entry (when a rescan hasn't
                            // pruned it yet) keeps the app hidden through
                            // the seconds between the rebuild finishing and
                            // the reindex — `on_apps_loaded` prunes it once
                            // the real entry is actually gone.
                        } else {
                            // Rebuild failed: the app is still installed, so
                            // un-hide it and flash the failure.
                            self.uninstalling.remove(&id);
                            self.flash_failed(id);
                            self.refilter();
                        }
                        self.save_install_state();
                        self.update_hover();
                        self.schedule_frame();
                        return;
                    }
                    nix::DoneOp::Install => {}
                }
                self.busy_ids.remove(&id);
                let _ = &desktop_ids; // reserved for a future authoritative gui probe
                if ok {
                    // Built, and for the NEXT START when the system it is in
                    // waits for a restart (the first session of a machine
                    // just installed: `system_waits_for_restart`). Its `.desktop`
                    // comes then, and nothing the scans lack before that says
                    // what it is.
                    let arriving = system_waits_for_restart().then(this_boot);
                    if arriving.is_some() {
                        info!("{id} is built for the next start: its app comes with the restart");
                    }
                    // Install succeeded: mark THIS attr confirmed and persist.
                    // Only confirmed packages reach managed.json, so other
                    // stages still queued behind it (a batch of simultaneous
                    // drags) don't leak in and get a phantom terminal tile
                    // before their own rebuild lands. One built for the next
                    // start is marked so (no terminal tile is made for it).
                    if self.managed.contains(&id) {
                        match &arriving {
                            Some(boot) => self.managed.confirm_for_next_start(&id, boot),
                            None => self.managed.confirm(&id),
                        }
                        self.recompute_removable();
                    }
                    // A drag-to-install tile: mark it finished so its ring
                    // eases to full, and defer the rescan (see `draw`) until
                    // that fill plays — so a quick install still fills the ring
                    // rather than popping the app in at 20%. No tile (some
                    // other install path) → rescan straight away as before.
                    // Fresh variant clears stale icon-not-found cache entries
                    // so the newly installed app's icon loads. Built for the
                    // next start, the tile rests there with its ring full and
                    // no scan is asked for: nothing can come before the restart.
                    if let Some(p) = self.pending_installs.iter_mut().find(|p| p.attr == id) {
                        p.completed_at = Some(std::time::Instant::now());
                        p.arriving = arriving;
                        self.schedule_frame();
                    } else if arriving.is_none() {
                        self.indexer.request_rescan_fresh();
                    }
                } else {
                    // Install failed: roll back the in-memory stage. Nothing
                    // was written to disk, so it stays clean.
                    self.managed.revert(&id);
                    self.managed_install_attrs.retain(|a| a != &id);
                    self.recompute_removable();
                    if let Some(p) = self.pending_installs.iter_mut().find(|p| p.attr == id) {
                        // Drag-to-install tile stays as a persistent "Failed"
                        // cell (click retries, drag-off dismisses).
                        p.failed = true;
                    } else {
                        self.flash_failed(id);
                    }
                }
                self.save_install_state();
                self.update_hover();
                self.schedule_frame();
            }
        }
    }

    /// Recompute which indexed apps are removable: an app is removable
    /// when its id maps to an attr in the waverunner-managed list (i.e.
    /// the launcher installed it — base/system apps are never removable).
    /// Run when either the apps or the managed list change; also
    /// refreshes the set of installed desktop ids used to hide installed
    /// packages.
    pub(crate) fn recompute_removable(&mut self) {
        self.installed_app_ids = self
            .entries
            .iter()
            .zip(&self.kinds)
            .take(self.base_len)
            .filter(|(_, &k)| k == apps::EntryKind::App)
            .map(|(e, _)| e.id.clone())
            .collect();
        let managed = self.managed.removable_ids();
        self.removable_ids = self
            .entries
            .iter()
            .zip(&self.kinds)
            .take(self.base_len)
            .filter(|(_, &k)| k == apps::EntryKind::App)
            .filter(|(e, _)| managed.contains(&e.id))
            .map(|(e, _)| e.id.clone())
            .collect();
    }

    /// Whether a nixpkgs package is already installed on the system —
    /// its attr is in the managed list, or an installed app already
    /// ships one of its `.desktop` ids (base/system apps). Such packages
    /// are hidden from the Install list (you can't install what's already
    /// there).
    pub(crate) fn pkg_installed(&self, p: &nix::PkgEntry) -> bool {
        self.managed.contains(&p.attr)
            || p.icons.iter().any(|s| self.installed_app_ids.contains(s))
            || self.installed_app_ids.contains(&p.attr)
            // Golem #39 (the #3 catalog overlap): a package whose GUI app is
            // already on the machine under a DIFFERENT id (`chromium` while
            // `chromium-browser` sits in the grid) passed every check above —
            // the index carries no desktop hints for it and the attr is not
            // the id — so an installed app was still offered as installable.
            // The prefix relation, not `ids_relate`: hiding a listing on a
            // loose substring match would hide `code` because Decoder is
            // installed; a prefix miss merely keeps today's behavior.
            || self
                .installed_app_ids
                .iter()
                .any(|id| attr_prefixes_id(&p.attr, id))
    }

    /// Copy the current package-hit icons into the icon texture array's
    /// reserved tail (base = app icon count of the last `set_icons`).
    pub(crate) fn upload_pkg_icons(&mut self) {
        let base = self.pkg_layer_base;
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        for slot in 0..nix::RANK_HITS_MAX {
            if let Some(pixels) = self.pkg_icons.pixels(slot) {
                renderer.update_icon_layer(base + slot as u32, pixels);
            }
        }
    }

    /// Append one transient Install-section entry for a ranked package
    /// (kind Package, its own icon from the reserved texture tail once it
    /// has come, the installer box until then) and return its index. The
    /// entry id is the package attr — the install handle. Its name is the
    /// app's own in the shell's language where it is known (`pkg_names`:
    /// GNOME Mines is "Minas" in Spanish, as the grid will call it), else its
    /// pname.
    pub(crate) fn push_transient_pkg(&mut self, pkg: &nix::PkgEntry) -> usize {
        let (id, name, version) = (pkg.attr.clone(), crate::pkg_names::shown(&pkg.attr, &pkg.name), pkg.version.clone());
        let (layer, placeholder) = match self.pkg_icons.ready(&pkg.attr) {
            Some((slot, placeholder)) => (self.pkg_layer_base + slot as u32, placeholder),
            None => self.asset("asset-pkg").unwrap_or((0, true)),
        };
        let entry = AppEntry {
            id,
            name,
            description: Some(version),
            exec: String::new(),
            icon: None,
            startup_wm_class: None,
            needs_terminal: false,
            path: None,
        };
        self.push_transient(entry, apps::EntryKind::Package, placeholder, layer)
    }

    /// Each hit keeps the icon it already has; the others wear the
    /// installer box until theirs come, asked for at once — the row's, and
    /// "More"'s only once it is open (what is on screen).
    fn pkg_ask_icons(&mut self, query: &str) {
        let lacking = self.pkg_icons.take(&self.pkg_hits);
        let open = self.search.pkg_more_for.as_deref() == Some(query);
        let pkgs: Vec<nix::PkgEntry> = lacking.into_iter().filter(|&i| open || i < self.pkg_main).map(|i| self.pkg_hits[i].clone()).collect();
        if !pkgs.is_empty() {
            self.nix.request(nix::Request::Icons { query: query.to_owned(), pkgs });
        }
    }

    /// The "More" cell was pressed: the rest of what the query found joins
    /// the row (Max, 2026-10-30: "i click on it, and it reveal more
    /// packages, even the more niche ones").
    pub(crate) fn pkg_more_open(&mut self) {
        let query = self.search.query.clone();
        info!("install: more for {query:?}");
        // (The selection stays where the plate stood: on the first of them.)
        let s = content::SECTION_INSTALL;
        self.search.more_at = self.pkg_more_cell.and_then(|cell| {
            let i = self.search.visible[s].iter().position(|&e| e == cell)?;
            Some(self.search.visible[..s].iter().map(Vec::len).sum::<usize>() + i)
        });
        self.search.selected = None;
        self.search.pkg_more_for = Some(query.clone());
        self.pkg_ask_icons(&query);
        self.refilter();
        self.schedule_frame();
    }

    /// The "More" cell: the installer box with the word over it, how many
    /// wait under it for a name.
    fn push_pkg_more_cell(&mut self, waiting: usize) -> usize {
        let (layer, placeholder) = self.asset("asset-pkg").map_or((0, true), |(l, p)| (l, p));
        let entry = AppEntry {
            id: PKG_MORE_ID.to_owned(),
            name: crate::i18n::fill(crate::i18n::tr("{n} more"), &[("n", &waiting.to_string())]),
            description: None,
            exec: String::new(),
            icon: None,
            startup_wm_class: None,
            needs_terminal: false,
            path: None,
        };
        self.push_transient(entry, apps::EntryKind::App, placeholder, layer)
    }

    /// Rank the package index against the query and append the top
    /// matches as transient entries, returning their indices for the
    /// Install section: THE ROW, then the "More" cell — or, once it is
    /// open, everything the query found. `before`: the cells ahead of them
    /// (the webapps found).
    pub(crate) fn pkg_results(&mut self) -> Vec<usize> {
        self.pkg_more_cell = None;
        // Lazily load the index the first time the launcher card is actually
        // opened (not during the hidden-state refilters that run at startup and
        // on every rescan). Until this fires the nix thread is parked holding no
        // index memory; one Rank kicks the ~8.6 MB parse (and icon sweep), after
        // which `IndexReady` flips the state to `Ready` and ranking takes over.
        if self.pkg_state == PkgIndexState::Loading
            && !self.pkg_load_kicked
            && self.ui.target() == Target::Open
        {
            self.pkg_load_kicked = true;
            self.pkg_asked = Some(self.search.query.clone());
            self.nix.request(nix::Request::Rank {
                query: self.search.query.clone(),
            });
        }
        if self.pkg_state != PkgIndexState::Ready {
            return Vec::new();
        }
        // Ranking the index is too slow for the render path: the nix
        // thread does it and answers with a Ranked event, which
        // refilters again. Until then the previous hits keep showing.
        // The empty query is the recommendations storefront; a 1-char
        // query keeps showing whatever is up (no flash to empty).
        let query = self.search.query.clone();
        let rankable = query.is_empty() || query.chars().count() >= PKG_QUERY_MIN;
        if rankable
            && self.pkg_hits_query.as_deref() != Some(query.as_str())
            && self.pkg_asked.as_deref() != Some(query.as_str())
        {
            self.pkg_asked = Some(query.clone());
            self.nix.request(nix::Request::Rank { query: query.clone() });
        }
        if !hits_fit(&query, self.pkg_hits_query.as_deref()) {
            return Vec::new();
        }
        let hits = self.pkg_hits.clone();
        let main_n = self.pkg_main.min(hits.len());
        // Already-installed packages drop out of the list — and leave their
        // place empty: with chrome installed, "chrome" is the More plate
        // alone, not three other programs with chrome in the name.
        // (A row longer than the first page goes on to the next, the plate
        // after it: what is used is never sent to More for want of room.)
        let main: Vec<nix::PkgEntry> = hits[..main_n].iter().filter(|p| !self.pkg_installed(p)).cloned().collect();
        let more: Vec<nix::PkgEntry> = hits[main_n..].iter().filter(|p| !self.pkg_installed(p)).cloned().collect();
        // (The package of the page up keeps its entry, shown or not: its icon.)
        let paged = self
            .page_package()
            .filter(|p| !main.iter().chain(&more).any(|s| s.attr == p.attr))
            .cloned();
        if let Some(p) = paged {
            self.push_transient_pkg(&p);
        }
        let open = self.search.pkg_more_for.as_deref() == Some(query.as_str());
        let mut shown: Vec<usize> = main.iter().map(|p| self.push_transient_pkg(p)).collect();
        if open {
            shown.extend(more.iter().map(|p| self.push_transient_pkg(p)));
        } else if !more.is_empty() {
            let cell = self.push_pkg_more_cell(more.len());
            self.pkg_more_cell = Some(cell);
            shown.push(cell);
        }
        shown
    }

    /// Begin an ephemeral "try it" launch: realize the package
    /// (`nix build`, shown as "Launching…"), then — once it lands (see the
    /// `Realized` handler) — run it without installing. Whether it runs in
    /// a terminal (TUI/CLI) or headless (GUI) is decided from the built
    /// package, not guessed here.
    pub(crate) fn start_launch(&mut self, attr: &str) {
        if self.busy_ids.contains(attr) || self.launching.contains(attr) {
            return;
        }
        info!("try-launching {attr}");
        self.busy_ids.insert(attr.to_owned());
        self.launching.insert(attr.to_owned());
        self.nix.request(nix::Request::Realize {
            attr: attr.to_owned(),
        });
        self.refilter();
    }

    /// Flash "Failed" on `id`'s cell for [`FAIL_FLASH`], then clear it.
    pub(crate) fn flash_failed(&mut self, id: String) {
        self.failed_ids.insert(id, Instant::now());
        let timer = Timer::from_duration(FAIL_FLASH);
        if let Err(e) = self
            .loop_handle
            .insert_source(timer, |_, _, app: &mut App| {
                app.failed_ids.retain(|_, t| t.elapsed() < FAIL_FLASH);
                app.schedule_frame();
                TimeoutAction::Drop
            })
        {
            warn!("cannot arm fail-flash timer: {e}");
        }
    }

    /// Record `attr` in the managed home-manager list (with the desktop
    /// ids it ships, for later uninstall mapping) and fire the switch
    /// that installs it — no grid tile. Used for the dock-drop path and
    /// the pending-tile slots-full fallback.
    pub(crate) fn start_managed_install(&mut self, attr: &str, desktop_ids: Vec<String>) {
        if self.busy_ids.contains(attr) {
            return;
        }
        // Stage in memory only — packages.nix is NOT written until the
        // install succeeds (Done { ok: true } → managed.confirm()).
        self.managed.stage(attr, desktop_ids.clone());
        self.recompute_removable();
        self.busy_ids.insert(attr.to_owned());
        // Track for dock-pin resolution on success (no pending grid tile).
        self.managed_install_attrs.push(attr.to_owned());
        self.nix.request(nix::Request::Install {
            id: attr.to_owned(),
            attr: attr.to_owned(),
        });
        self.save_install_state();
    }

    /// Begin a drag-to-install: reserve a grid tile at the drop slot for
    /// `attr`, upload its icon into the pending-install texture block,
    /// record the package in the managed list, and fire the switch. The
    /// tile shows "Installing…" until the rescan swaps in the real app
    /// (see [`Self::resolve_pending_installs`]), or "Failed" (retry on
    /// click) if the switch fails.
    ///
    /// `dock_slot` is set when the drop landed on the dock band instead of
    /// the grid: the tile then pins onto the dock at that slot (and the
    /// finished app takes the same slot) rather than riding a grid cell.
    /// `box_dest` is set when the drop landed in/onto a box: the tile is
    /// already a member of that group and the finished app replaces it there.
    pub(crate) fn start_pending_install(
        &mut self,
        attr: &str,
        name: String,
        version: String,
        dock_slot: Option<usize>,
        box_dest: Option<String>,
    ) {
        if self.retry_failed_install(attr) || self.busy_ids.contains(attr) || self.pending_installs.iter().any(|p| p.attr == attr) {
            return;
        }
        // The desktop ids the package ships (uninstall mapping + resolve
        // matching), recovered from the live package hits by attr. The
        // attr itself is a valid match key (some apps' id == attr).
        let hit = self.pkg_hits.iter().position(|p| p.attr == attr);
        let mut desktop_ids = hit
            .map(|h| self.pkg_hits[h].icons.clone())
            .unwrap_or_default();
        desktop_ids.push(attr.to_owned());
        // Reserve an icon slot in the pending-install texture block. If
        // every slot is taken, fall back to a plain install (the app still
        // lands, just without a placeheld tile).
        let Some(icon_slot) = (0..nix::PENDING_INSTALL_CAP)
            .find(|s| !self.pending_installs.iter().any(|p| &p.icon_slot == s))
        else {
            info!("pending-install slots full; installing {attr} without a tile");
            self.start_managed_install(attr, desktop_ids);
            return;
        };
        // The grid id the tile should sit before: the first item at or
        // past the drop slot (the make-room gap) on its display page.
        // A page-tail / ghost-page drop → append (no anchor). A dock or box
        // drop rides that surface instead, so it takes no grid anchor.
        let anchor = (dock_slot.is_none() && box_dest.is_none())
            .then(|| {
                self.reorder_slot.and_then(|slot| {
                    let cap = self.apps_cap.max(1);
                    let dp = slot / cap;
                    self.apps_slots
                        .iter()
                        .enumerate()
                        .filter(|&(_, &s)| s >= slot && s / cap == dp)
                        .min_by_key(|&(_, &s)| s)
                        .and_then(|(j, _)| self.search.visible[content::SECTION_APPS].get(j))
                        .and_then(|&e| self.entries.get(e))
                        .map(|e| e.id.clone())
                })
            })
            .flatten();
        // An anchorless grid drop still names its PAGE (see grid_page on
        // the struct): the storage page under the drop slot, or a fresh
        // page for the ghost-page gesture.
        let grid_page = (dock_slot.is_none() && box_dest.is_none() && anchor.is_none())
            .then(|| {
                self.reorder_slot.map(|slot| {
                    let dp = slot / self.apps_cap.max(1);
                    self.apps_page_map
                        .get(dp)
                        .copied()
                        .unwrap_or_else(|| self.order.pages().len())
                })
            })
            .flatten();
        // The package's own icon, by its attr; none come yet = the
        // generic package tile.
        let (icon_pixels, placeholder) = match self.pkg_icons.ready(attr) {
            Some((slot, placeholder)) => (self.pkg_icons.pixels(slot).map(<[u8]>::to_vec).unwrap_or_default(), placeholder),
            None => (Vec::new(), true),
        };
        if !icon_pixels.is_empty() {
            let layer = self.pkg_layer_base + nix::RANK_HITS_MAX as u32 + icon_slot as u32;
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.update_icon_layer(layer, &icon_pixels);
            }
        }
        info!(
            "installing {attr} (slot {icon_slot}, anchor {anchor:?}, page {grid_page:?}, dock {dock_slot:?})"
        );
        self.pending_installs.push(PendingInstall {
            attr: attr.to_owned(),
            name,
            version,
            desktop_ids: desktop_ids.clone(),
            anchor,
            grid_page,
            dock_slot,
            box_dest,
            icon_slot,
            icon_pixels,
            placeholder,
            failed: false,
            started: Instant::now(),
            completed_at: None,
            last_rescan: None,
            arriving: None,
        });
        // A dock drop was already pinned at its slot by the caller (via
        // `pin_dropped_on_dock`), so the tile shows there immediately; the
        // stored `dock_slot` lets the resolve re-pin the finished app.
        // Stage in memory only — packages.nix is NOT written until Done ok=true.
        self.managed.stage(attr, desktop_ids);
        self.recompute_removable();
        self.busy_ids.insert(attr.to_owned());
        self.nix.request(nix::Request::Install {
            id: attr.to_owned(),
            attr: attr.to_owned(),
        });
        self.save_install_state();
        self.refilter();
    }

    /// Install again what a "Failed" tile holds (a click on it, or Install
    /// on its page or a drag of it from the results): its ring restarts.
    /// False when `attr` has no failed tile.
    pub(crate) fn retry_failed_install(&mut self, attr: &str) -> bool {
        let Some(p) = self.pending_installs.iter_mut().find(|p| p.attr == attr && p.failed) else {
            return false;
        };
        p.failed = false;
        p.started = Instant::now(); // restart the ring
        p.completed_at = None;
        p.last_rescan = None;
        let desktop_ids = p.desktop_ids.clone();
        info!("retrying install of {attr}");
        // Re-stage in memory; packages.nix not written until success.
        self.managed.stage(attr, desktop_ids);
        self.recompute_removable();
        self.busy_ids.insert(attr.to_owned());
        self.nix.request(nix::Request::Install {
            id: attr.to_owned(),
            attr: attr.to_owned(),
        });
        self.save_install_state();
        self.refilter();
        true
    }

    /// Drop a pending-install tile (dismissed by the user, or resolved),
    /// freeing its icon slot and clearing any lingering busy mark.
    pub(crate) fn remove_pending(&mut self, attr: &str) {
        // A box-destined tile placeholds its slot in the box under `attr`
        // until it resolves. Dismissing a failed one must also pull that
        // member now — otherwise the box keeps a phantom slot (and a blank
        // mini) until the next rescan's prune happens to clear it.
        let boxed = self
            .pending_installs
            .iter()
            .find(|p| p.attr == attr)
            .and_then(|p| p.box_dest.clone());
        self.pending_installs.retain(|p| p.attr != attr);
        self.busy_ids.remove(attr);
        if boxed.is_some() && self.groups.remove_member(attr) {
            // The box may have just dissolved (dropped below two members):
            // forget its remembered grid slot so nothing dead lingers.
            let live: std::collections::HashSet<String> = self
                .groups
                .groups()
                .iter()
                .map(|g| format!("group:{}", g.id))
                .collect();
            self.order.forget_dead_boxes(&live);
        }
        self.save_install_state();
        self.refilter();
    }

    /// Append a transient Apps-grid cell for each pending install and slot
    /// it into `cells` just before its anchor id (end if the anchor is
    /// gone), keeping `slots` parallel: the tile takes the anchor's display
    /// slot and the rest of that page shifts one right (a full page's last
    /// item may transiently spill onto the next page start; the resolve
    /// refilter settles it). Mirrors [`Self::push_transient_pkg`]: the
    /// entry id is the attr, so the busy / failed / installing flags and
    /// retry-on-click all key off it.
    pub(crate) fn insert_pending_cells(&mut self, cells: &mut Vec<usize>, slots: &mut Vec<usize>) {
        for i in 0..self.pending_installs.len() {
            let p = &self.pending_installs[i];
            let (attr, name, version, anchor, slot, has_icon, ph) = (
                p.attr.clone(),
                p.name.clone(),
                p.version.clone(),
                p.anchor.clone(),
                p.icon_slot,
                !p.icon_pixels.is_empty(),
                p.placeholder,
            );
            let (layer, placeholder) = if has_icon {
                (
                    self.pkg_layer_base + nix::RANK_HITS_MAX as u32 + slot as u32,
                    ph,
                )
            } else {
                self.asset("asset-pkg").unwrap_or((0, true))
            };
            let entry = AppEntry {
                id: attr,
                name,
                description: Some(version),
                exec: String::new(),
                icon: None,
                startup_wm_class: None,
                needs_terminal: false,
                path: None,
            };
            let idx = self.push_transient(entry, apps::EntryKind::Package, placeholder, layer);
            // A dock- or box-destined tile renders on that surface (its dock
            // pin, or as a box member), not in the grid — the transient entry
            // still exists so it can be drawn, but it claims no grid cell.
            if self.pending_installs[i].dock_slot.is_some()
                || self.pending_installs[i].box_dest.is_some()
            {
                continue;
            }
            let cap = self.apps_cap.max(1);
            match anchor
                .as_ref()
                .and_then(|a| cells.iter().position(|&e| self.entries[e].id == *a))
            {
                Some(at) => {
                    let s = slots.get(at).copied().unwrap_or(at);
                    let page = s / cap;
                    cells.insert(at, idx);
                    slots.insert(at, s);
                    // Shift the rest of the anchor's page one right
                    // (within-page slots are dense, so stop at the first
                    // slot on another page).
                    for sk in slots[at + 1..].iter_mut() {
                        if *sk / cap != page {
                            break;
                        }
                        *sk += 1;
                    }
                }
                None => {
                    // An anchorless grid drop still targets its page
                    // (grid_page): the tile sits at that display page's
                    // end. Pushing it to the grid's last cell rendered it
                    // on the LAST page — the visible half of the page-2
                    // teleport (the resolve's landing was the other).
                    // A grid_page not in the map is the ghost page: one
                    // past the last display page, same formula.
                    let dp = self.pending_installs[i].grid_page.map(|sp| {
                        self.apps_page_map
                            .iter()
                            .position(|&p| p == sp)
                            .unwrap_or(self.apps_page_map.len())
                    });
                    match dp {
                        Some(dp) => {
                            let at = slots.partition_point(|&s| s / cap <= dp);
                            let s = if at > 0 && slots[at - 1] / cap == dp {
                                slots[at - 1] + 1
                            } else {
                                dp * cap
                            };
                            cells.insert(at, idx);
                            slots.insert(at, s);
                        }
                        None => {
                            slots.push(slots.last().map_or(0, |s| s + 1));
                            cells.push(idx);
                        }
                    }
                }
            }
        }
    }

    /// After a profile rescan, retire any pending install whose app has
    /// now appeared: land the real app in the tile's grid slot (before
    /// its captured anchor), keep it in the box rather than the dock, and
    /// bounce it in. Failed tiles are left for the user to retry/dismiss.
    ///
    /// Matching an install to its app is deliberately layered, because a
    /// package's attr often differs from the desktop id it ships and the
    /// index may carry no desktop hints at all (`chromium` installs
    /// `chromium-browser`): (1) an exact desktop-id hit, then (2) an app
    /// that *newly appeared* since the last scan whose name relates to
    /// the attr, then (3) the lone new app when a single install is
    /// outstanding, then (4) a command-line tool's own tile. An app built
    /// for the next start takes only (1) and (2) (`tiles_resolved`).
    pub(crate) fn resolve_pending_installs(&mut self) {
        // Real `.desktop` apps only — the synthetic CLI tiles are excluded
        // so a pending install can't latch onto the placeholder whose id
        // equals the attr (a `chromium` tile shadowing the real
        // `chromium-browser`). CLI-only tools resolve to their tile via the
        // dedicated fallback below.
        let current: HashSet<String> = self
            .entries
            .iter()
            .zip(&self.kinds)
            .take(self.base_len)
            .filter(|(e, k)| **k == apps::EntryKind::App && !self.cli_ids.contains(&e.id))
            .map(|(e, _)| e.id.clone())
            .collect();
        let newly: Vec<String> = current.difference(&self.known_app_ids).cloned().collect();

        // Only resolve installs that have actually completed: a package
        // still building (busy) hasn't got its real `.desktop` yet, so it
        // must wait for its own rescan rather than latch onto whatever the
        // scan currently holds (another package's app, or a phantom).
        // EXCEPTION (Golem #43): a tile can be stuck `busy` forever if its
        // completion signal was lost — e.g. a second install started while
        // it was still building, so the single nix worker never delivered
        // its `Done` and `busy_ids` was never cleared. If the package is
        // provably installed-and-applied it demonstrably HAS its `.desktop`,
        // so resolving it is safe (no phantom-latch risk) and rescues the
        // stuck "Installing…" tile. On the ASUS 2026-09-09 a darktable tile
        // hung this way (unlaunchable) behind an overlapping ebay install.
        // The resolve loop below clears `busy_ids` for whatever it resolves.
        let pending: Vec<(String, Vec<String>, Option<String>, bool)> = self
            .pending_installs
            .iter()
            .filter(|p| {
                !p.failed && (!self.busy_ids.contains(&p.attr) || applier::is_installed(&p.attr))
            })
            // Hold a just-finished tile until its ring fill and shine sweep
            // have both played, so the completion flourish always finishes
            // before the swap-in.
            .filter(|p| p.completed_at.is_none_or(|c| c.elapsed() >= INSTALL_HOLD))
            .map(|p| (p.attr.clone(), p.desktop_ids.clone(), p.anchor.clone(), p.arriving.is_some()))
            .collect();
        // The managed packages whose app comes at the next start (the tiles
        // carry their own mark; the tile-less installs and the reconcilers
        // below read the cache's) — the system's links read only when one is.
        let arriving: HashSet<String> = if self.managed.arriving_marks().next().is_some() {
            let (boot, waits) = arrival_facts();
            self.managed
                .arriving_marks()
                .filter(|&(_, mark)| arriving_by(Some(mark), &boot, waits))
                .map(|(attr, _)| attr.to_owned())
                .collect()
        } else {
            HashSet::new()
        };
        // (attr, app_id, anchor, gui) — gui is false when the package
        // resolved to its own CLI tile (a genuine command-line tool), true
        // when it resolved to a scanned GUI `.desktop`.
        let mut claimed: HashSet<String> = HashSet::new();
        let finished: Vec<Finished> = pending
            .iter()
            .map(|(attr, desktop_ids, _, arriving)| Finished { attr, desktop_ids, arriving: *arriving })
            .collect();
        let resolved: Vec<(String, String, Option<String>, bool)> =
            tiles_resolved(&finished, &current, &newly, &self.cli_ids, &mut claimed)
                .into_iter()
                .map(|(i, app_id, gui)| (pending[i].0.clone(), app_id, pending[i].2.clone(), gui))
                .collect();

        let mut linked_real = false;
        let mut changed = false;
        let any_resolved = !resolved.is_empty();
        for (attr, app_id, anchor, gui) in resolved {
            // Where the tile was dropped decides where the app lands: a dock
            // drop re-pins the finished app at the same slot; a box drop
            // swaps the placeholder member for the real app in place; a grid
            // drop keeps it in the grid at its anchor and never pins — so it
            // stays exactly where it was dropped instead of teleporting.
            let (dock_slot, box_dest, grid_page) = self
                .pending_installs
                .iter()
                .find(|p| p.attr == attr)
                .map(|p| (p.dock_slot, p.box_dest.clone(), p.grid_page))
                .unwrap_or((None, None, None));
            if let Some(anchor) = anchor {
                self.order.insert_before(&app_id, &anchor);
            } else if let Some(page) = grid_page {
                // Page-tail / ghost-page drop: land at the end of the page
                // the user dropped on — the order's default (last page)
                // teleported end-of-page-1 drops onto page 2.
                self.order.move_to_page_end(&app_id, page);
            }
            // Record the real app id and whether it is a GUI app, so a
            // wrapped package (chromium → chromium-browser) never regrows a
            // phantom terminal tile and uninstall maps back correctly.
            self.managed
                .note_installed(&attr, std::slice::from_ref(&app_id), gui);
            changed = true;
            linked_real |= gui;
            // A plain grid install (not dropped on the dock or into a box).
            let grid_dest = dock_slot.is_none() && box_dest.is_none();
            if let Some(slot) = dock_slot {
                self.pins.unpin(&attr);
                self.pins.pin_at(&app_id, slot);
            }
            if let Some(box_id) = box_dest {
                if let Some(g) = self.groups.index_by_id(&box_id) {
                    self.groups.replace_member(g, &attr, &app_id);
                }
            }
            // A grid- or dock-destined install that finished while the launcher
            // was hidden: the whole ring-fill + shine flourish just played on a
            // hidden surface, so pop the dock up and replay a one-shot shine on
            // the app. A grid drop temp-pins the app onto the dock until it's
            // opened and closed (see `reconcile_install_notify`); a dock drop's
            // app is already pinned at its slot, so the notify only drives the
            // shine and self-cleans. (A box drop stays quiet — its app lives
            // inside the box, not on the dock.)
            // THE GRID OPEN TOO (Max, 2026-12-13: Audacity finished with the
            // grid open and only bounced there — "que también vaya al dock"):
            // the app goes to the dock the same way, its shine played there
            // (the dock stands under the open grid) and its bounce with it;
            // only the pop-up is left out, the dock being up already.
            if grid_dest || dock_slot.is_some() {
                self.install_notify.push(InstallNotify {
                    id: app_id.clone(),
                    shine_at: std::time::Instant::now(),
                    seen_running: false,
                });
                if self.ui.target() == Target::Open {
                    self.just_installed = Some(app_id.clone());
                } else if self.ui.apply(Command::Show) {
                    // Popped up from hidden just for the shine: auto-hide in 3s.
                    self.arm_notify_dock_hide();
                }
            } else {
                self.just_installed = Some(app_id.clone()); // bounce it in place
            }
            info!(
                "pending install {attr} resolved as app {app_id} (gui={gui}, dock {dock_slot:?})"
            );
            self.pending_installs.retain(|p| p.attr != attr);
            self.busy_ids.remove(&attr);
        }

        // Also resolve managed installs that had no grid tile (dock-drop
        // path and startup recovery).  Pin any newly-appeared app whose
        // desktop ids or name matches the attr, else its CLI tile.
        let mut resolved_managed: Vec<String> = Vec::new();
        for attr in self.managed_install_attrs.clone() {
            if self.busy_ids.contains(&attr) && !applier::is_installed(&attr) {
                continue; // still installing — wait for its own rescan
                          // (#43: a confirmed-installed attr resolves even if a lost
                          // completion left it stuck busy — same as the tile path.)
            }
            let desktop_ids = self.managed.desktop_ids_for(&attr);
            let hit = resolve_hit(&attr, &desktop_ids, &current, &newly, &claimed);
            let (app_id, gui) = match hit {
                Some(app_id) => (app_id, true),
                // Same rescue as the tile path: a related app already in
                // the scan is the real thing — never fabricate a terminal
                // tile for an already-present GUI program (#48). And no
                // guess for an app built for the next start (`tiles_resolved`):
                // it waits, saved with the rest, for the start that has it.
                None if !arriving.contains(&attr) && self.cli_ids.contains(&attr) => match current
                    .iter()
                    .find(|id| !claimed.contains(id.as_str()) && ids_relate(&attr, id))
                    .cloned()
                {
                    Some(app_id) => (app_id, true),
                    None => (attr.clone(), false),
                },
                None => continue,
            };
            claimed.insert(app_id.clone());
            self.managed
                .note_installed(&attr, std::slice::from_ref(&app_id), gui);
            changed = true;
            linked_real |= gui;
            let slot = self.pins.pins().len();
            self.pins.pin_at(&app_id, slot);
            self.just_installed = Some(app_id.clone());
            self.busy_ids.remove(&attr);
            info!("managed install {attr} resolved as app {app_id} (gui={gui})");
            resolved_managed.push(attr.clone());
        }
        self.managed_install_attrs
            .retain(|a| !resolved_managed.contains(a));
        if any_resolved || !resolved_managed.is_empty() {
            self.save_install_state();
        }

        // Reconcile managed apps whose GUI-ness was never learned (adopted
        // from the package list on startup, or a migrated legacy entry):
        // link each to its real scanned app — matched as the attr,
        // optionally with a suffix, so a wrapped package (chromium →
        // chromium-browser) is recognized — so its phantom terminal tile
        // clears and uninstall can map back to it. A CLI-only tool finds no
        // such app and keeps its tile. These aren't fresh installs, so they
        // are never pinned; ones handled by the pending / dock-drop flows
        // above are skipped.
        for attr in self.managed.gui_unknown_attrs() {
            // (One built for the next start: its own app comes then — a
            // phantom terminal tile in a scan made before it was marked
            // would have filed it CLI-only for good.)
            if self.busy_ids.contains(&attr)
                || self.pending_installs.iter().any(|p| p.attr == attr)
                || arriving.contains(&attr)
            {
                continue;
            }
            let hit = current
                .iter()
                .find(|id| !claimed.contains(id.as_str()) && attr_prefixes_id(&attr, id))
                .cloned();
            match hit {
                Some(app_id) => {
                    claimed.insert(app_id.clone());
                    self.managed
                        .note_installed(&attr, std::slice::from_ref(&app_id), true);
                    changed = true;
                    linked_real = true;
                }
                None if self.cli_ids.contains(&attr) => {
                    self.managed.note_installed(&attr, &[], false);
                    changed = true;
                }
                None => {} // its app may simply not be scanned yet — retry next scan
            }
        }

        // Heal past misfiles (#48): attrs cached CLI-only that demonstrably
        // have a live GUI app. Two shapes, both left behind by the
        // pre-rescue fallback concluding `false` while the GUI app already
        // sat in the grid (the ASUS brave/darktable/fritzing/chromium
        // gui:false entries): (a) a stored desktop id matches a scanned app
        // — its own record proves GUI; (b) none do (so a phantom terminal
        // tile is live, attr ∈ cli_ids) but the attr RELATES to a scanned
        // app — the same rescue relation as above. Relabeling stores the
        // real id, so shape-(b) phantoms evaporate on the next scan. A
        // genuine CLI tool matches neither and stays untouched.
        for attr in self.managed.cli_concluded_attrs() {
            if self.busy_ids.contains(&attr) || self.pending_installs.iter().any(|p| p.attr == attr)
            {
                continue;
            }
            let stored = self.managed.desktop_ids_for(&attr);
            let hit = stored
                .iter()
                .find(|d| current.contains(d.as_str()) && !claimed.contains(d.as_str()))
                .cloned()
                .or_else(|| {
                    self.cli_ids.contains(&attr).then(|| {
                        current
                            .iter()
                            .find(|id| !claimed.contains(id.as_str()) && ids_relate(&attr, id))
                            .cloned()
                    })?
                });
            if let Some(app_id) = hit {
                info!("reconcile: {attr} was cached CLI-only but {app_id} is its live app; relabeling");
                claimed.insert(app_id.clone());
                self.managed
                    .note_installed(&attr, std::slice::from_ref(&app_id), true);
                changed = true;
                linked_real = true;
            }
        }

        // note_installed persisted the newly-learned app ids / gui flags;
        // just refresh the removable set to match.
        if changed {
            self.recompute_removable();
        }
        // A GUI app resolved: a stale phantom CLI tile for it may still be in
        // this scan's entries — rescan to drop it now that its gui flag is set.
        if linked_real {
            self.indexer.request_rescan();
        }

        // F13 drift sweep, once per daemon lifetime on the first (non-empty)
        // scan: a confirmed GUI package none of whose apps are live means the
        // profile drifted under a truthful status — a boot into an older
        // generation, or state left by a crash. One forced apply
        // rematerializes the whole list (which is why a single nudge covers
        // every drifted attr). Skipped when a startup path already armed an
        // apply — that run reconciles everything on its own.
        if !self.reconciled && !current.is_empty() {
            self.reconciled = true;
            self.relearn_renamed_apps(&current, &mut claimed);
            let drifted: Vec<String> = self
                .managed
                .confirmed_gui_attrs()
                .into_iter()
                .filter(|(attr, ids)| {
                    !self.busy_ids.contains(attr)
                        && !self.pending_installs.iter().any(|p| &p.attr == attr)
                        && !self.uninstalling.values().any(|a| a == attr)
                        && !ids.iter().any(|d| current.contains(d))
                })
                .map(|(attr, _)| attr)
                .collect();
            if !drifted.is_empty() {
                warn!(
                    "reconcile: installed packages with no live app: {}; forcing one apply",
                    drifted.join(", ")
                );
                self.nix
                    .request(nix::Request::EnsureApplied { force: true });
            }
        }

        self.known_app_ids = current;
    }

    /// Before the F13 sweep judges drift: a confirmed GUI package none of
    /// whose ids is live but whose own `.desktop` is in the scan under a
    /// new id (`renamed_app`) learns that id — it was never gone. Its grid
    /// cell goes back where the old id stood (the scan had added the new id
    /// last, as a new app: Audacity left page 1 for the end of page 2).
    /// Runs once a dock lifetime, and reads links only for such packages.
    fn relearn_renamed_apps(&mut self, current: &HashSet<String>, claimed: &mut HashSet<String>) {
        let lost: Vec<(String, Vec<String>)> = self
            .managed
            .confirmed_gui_attrs()
            .into_iter()
            .filter(|(attr, ids)| {
                !self.busy_ids.contains(attr)
                    && !self.pending_installs.iter().any(|p| &p.attr == attr)
                    && !self.uninstalling.values().any(|a| a == attr)
                    && !ids.iter().any(|d| current.contains(d))
            })
            .collect();
        for (attr, old_ids) in lost {
            let apps: Vec<(String, std::path::PathBuf)> = self
                .entries
                .iter()
                .zip(&self.kinds)
                .take(self.base_len)
                .filter(|(e, k)| {
                    **k == apps::EntryKind::App
                        && current.contains(&e.id)
                        && ids_relate(&attr, &e.id)
                })
                .filter_map(|(e, _)| {
                    let real = std::fs::canonicalize(e.path.as_ref()?).ok()?;
                    Some((e.id.clone(), real))
                })
                .collect();
            let Some(new_id) = renamed_app(&attr, &apps, claimed) else {
                continue;
            };
            info!(
                "reconcile: {attr} is installed as {new_id} now (was {}); learned",
                old_ids.join(", ")
            );
            claimed.insert(new_id.clone());
            self.managed
                .note_installed(&attr, std::slice::from_ref(&new_id), true);
            let in_order = |id: &str| self.order.pages().iter().any(|p| p.iter().any(|x| x == id));
            if let Some(old) = old_ids.iter().find(|d| in_order(d.as_str())) {
                self.order.move_before(&new_id, old);
            }
        }
    }

    /// Re-upload every pending install's icon into its reserved texture
    /// slot after `set_icons` rebuilt the array (which wiped the tail).
    pub(crate) fn reupload_pending_icons(&mut self) {
        let base = self.pkg_layer_base + nix::RANK_HITS_MAX as u32;
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        for p in self.pending_installs.iter() {
            if !p.icon_pixels.is_empty() {
                renderer.update_icon_layer(base + p.icon_slot as u32, &p.icon_pixels);
            }
        }
    }

    /// Persist the in-flight install state (pending tiles + tile-less
    /// managed installs) so a daemon restart can restore and re-arm it.
    /// Call after every material change: start, retry, fail, dismiss,
    /// resolve. With nothing in flight the file is removed. Icon sidecars
    /// are written once per tile and stale ones swept out.
    pub(crate) fn save_install_state(&self) {
        let path = pending_state_path();
        let state = SavedInstallState {
            tiles: self
                .pending_installs
                .iter()
                .map(|p| SavedPending {
                    attr: p.attr.clone(),
                    name: p.name.clone(),
                    version: p.version.clone(),
                    desktop_ids: p.desktop_ids.clone(),
                    anchor: p.anchor.clone(),
                    grid_page: p.grid_page,
                    dock_slot: p.dock_slot,
                    box_dest: p.box_dest.clone(),
                    started_epoch: epoch_now() - p.started.elapsed().as_secs_f64(),
                    failed: p.failed,
                    placeholder: p.placeholder,
                    arriving: p.arriving.clone(),
                    built: p.completed_at.is_some(),
                })
                .collect(),
            managed: self.managed_install_attrs.clone(),
        };
        if state.tiles.is_empty() && state.managed.is_empty() {
            let _ = std::fs::remove_file(&path);
        } else {
            crate::persist::write_json("pending", &path, &state);
        }
        for p in &self.pending_installs {
            let icon = pending_icon_path(&p.attr);
            if !p.icon_pixels.is_empty() && !icon.exists() {
                crate::persist::write_bytes("pending", &icon, &p.icon_pixels);
            }
        }
        // Sweep icon sidecars whose tile is gone (resolved / dismissed).
        if let Some(dir) = path.parent() {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let Some(attr) = name
                        .to_str()
                        .and_then(|n| n.strip_prefix("pending-icon-"))
                        .and_then(|n| n.strip_suffix(".rgba"))
                    else {
                        continue;
                    };
                    if !self.pending_installs.iter().any(|p| p.attr == attr) {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
        }
    }

    /// Restore installs that were mid-flight when the daemon last stopped:
    /// recreate each pending tile at its saved placement, re-stage it in the
    /// managed cache (unconfirmed — it never reaches `managed.json` before
    /// its rebuild lands), and re-arm the install through the normal
    /// mutation path, whose status-file rules make the re-arm exact: a
    /// rebuild that finished while we were dead fast-completes, a
    /// still-running one is joined, a failed one retries once. A tile saved
    /// as failed is restored failed (click retries), not re-armed. A tile
    /// whose app was built for the next start comes back at rest until that
    /// start, and after it lands as its app is found ([`restore_as`]).
    ///
    /// Returns whether any install was re-armed — the caller then skips the
    /// startup reconcile, since the re-armed apply proves the whole list.
    pub(crate) fn restore_install_state(&mut self) -> bool {
        let Some(state) = crate::persist::read_json::<SavedInstallState>(&pending_state_path())
        else {
            return false;
        };
        let mut rearmed = false;
        let mut skipped_done = false;
        let listed = applier::list_attrs();
        let (boot, waits) = if state.tiles.iter().any(|t| t.arriving.is_some()) {
            arrival_facts()
        } else {
            (String::new(), false)
        };
        for (slot, t) in state
            .tiles
            .into_iter()
            .take(nix::PENDING_INSTALL_CAP)
            .enumerate()
        {
            if self.pending_installs.iter().any(|p| p.attr == t.attr) {
                continue;
            }
            // A tile whose install already finished must NOT be re-staged as a
            // live "installing" ring: that animation never completes (the work
            // is done), and on the single-threaded loop a perpetual animation
            // starves IPC, input, timers, and the nix-completion channel — the
            // very event that would clear the tile — so it spins forever and
            // takes the whole desktop down with it (Golem changes.md #37/#40;
            // brave + alacritty both reproduced this on the ASUS 2026-09-09).
            // The package is present and already in the app grid; just drop the
            // stale tile. `is_installed` is synchronous, so this holds even
            // when the loop would otherwise be starved.
            //
            // This holds for a tile saved as FAILED too: a failed attempt
            // whose package a later apply did install (brave on the thinkpad,
            // 2026-09-29: failed while the helper was missing, installed
            // after) is done, not failed. `is_installed` stays strict (in
            // the list AND applied since), and a failed install is reverted
            // out of the list, so a genuinely failed tile is still restored
            // failed.
            //
            // Not a tile whose app was built for the NEXT START (2026-12-15):
            // its install is done and its app is NOT in the grid — dropped, a
            // tile let go on the dock left its slot pinned to nothing, and a
            // grid one's place was lost. Before that start it comes back at
            // rest; after it, it lands as its app is found (`restore_as`).
            let installed = t.arriving.is_none() && applier::is_installed(&t.attr);
            let became = restore_as(t.failed, installed, listed.contains(&t.attr), t.arriving.as_deref(), &boot, waits);
            if became == Restore::Drop {
                if t.arriving.is_some() {
                    info!("pending install {} was taken off the list before it came; dropping its tile", t.attr);
                } else {
                    info!(
                        "pending install {} already installed; dropping stale tile (no re-animate)",
                        t.attr
                    );
                }
                skipped_done = true;
                continue;
            }
            let icon_pixels = std::fs::read(pending_icon_path(&t.attr)).unwrap_or_default();
            // Resume the ring from where the attempt actually started
            // (clamped sane; a bogus epoch just restarts it).
            let elapsed = (epoch_now() - t.started_epoch).clamp(0.0, 86_400.0);
            let started = Instant::now()
                .checked_sub(Duration::from_secs_f64(elapsed))
                .unwrap_or_else(Instant::now);
            info!("restoring pending install {} ({became:?})", t.attr);
            // (A failed one is not on the list: staging it hid the app from
            // the Install results for good — krita, failed 2026-10-26, was
            // "installed" from then on. Its retry stages it again.)
            if became == Restore::Rearm {
                self.managed.stage(&t.attr, t.desktop_ids.clone());
                self.busy_ids.insert(t.attr.clone());
                self.nix.request(nix::Request::Install {
                    id: t.attr.clone(),
                    attr: t.attr.clone(),
                });
                rearmed = true;
            }
            // Built: its flourish long played (the ring full, at rest).
            let done = matches!(became, Restore::Arriving | Restore::Landed)
                .then(|| Instant::now().checked_sub(INSTALL_HOLD).unwrap_or_else(Instant::now));
            self.pending_installs.push(PendingInstall {
                attr: t.attr,
                name: t.name,
                version: t.version,
                desktop_ids: t.desktop_ids,
                anchor: t.anchor,
                grid_page: t.grid_page,
                dock_slot: t.dock_slot,
                box_dest: t.box_dest,
                icon_slot: slot,
                placeholder: t.placeholder || icon_pixels.is_empty(),
                icon_pixels,
                failed: t.failed,
                started,
                completed_at: done,
                last_rescan: None,
                arriving: t.arriving.filter(|_| became == Restore::Arriving),
            });
        }
        for attr in state.managed {
            if self.busy_ids.contains(&attr) || self.managed_install_attrs.contains(&attr) {
                continue;
            }
            info!("restoring tile-less managed install {attr}");
            self.managed.stage(&attr, Vec::new());
            self.busy_ids.insert(attr.clone());
            self.managed_install_attrs.push(attr.clone());
            self.nix.request(nix::Request::Install {
                id: attr.clone(),
                attr,
            });
            rearmed = true;
        }
        // Persist the cleanup so a dropped already-installed tile does not
        // reappear from disk on the next restart.
        if skipped_done {
            self.save_install_state();
        }
        rearmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(attr: &str) -> nix::PkgEntry {
        nix::PkgEntry { attr: attr.into(), name: attr.into(), version: String::new(), haystack: attr.into(), icons: Vec::new(), icon_path: None }
    }

    #[test]
    fn a_cleared_search_shows_the_storefront_only_never_the_last_query_s_hits() {
        assert!(!super::hits_fit("", Some("telegram")), "Esc: the old hits do not flash");
        assert!(!super::hits_fit("", None), "nothing answered yet: nothing shown");
        assert!(super::hits_fit("", Some("")), "the storefront, once it is in");
        assert!(super::hits_fit("t", Some("te")), "a letter typed or taken back keeps what is up");
        assert!(super::hits_fit("telegram", Some("telegra")), "typing on: no flash to empty");
    }

    #[test]
    fn a_package_keeps_its_icon_from_one_answer_to_the_next() {
        let mut icons = PkgIcons::default();
        let first: Vec<_> = ["firefox", "firefox-esr", "firefoxpwa"].iter().map(|a| pkg(a)).collect();
        assert_eq!(icons.take(&first), vec![0, 1, 2]);
        let slot = icons.put("firefox".into(), vec![1; 4], false).unwrap();
        assert_eq!(icons.ready("firefox"), Some((slot, false)));
        // The next keystroke: firefox stays where it was, with its icon;
        // a new one takes the place let go, and only it (and the one that
        // never came) is asked for.
        let next: Vec<_> = ["firefox-esr", "librewolf", "firefox"].iter().map(|a| pkg(a)).collect();
        assert_eq!(icons.take(&next), vec![0, 1]);
        assert_eq!(icons.ready("firefox"), Some((slot, false)));
        assert!(icons.ready("librewolf").is_none());
        // An icon for one no longer among the hits lands nowhere.
        assert!(icons.put("firefoxpwa".into(), vec![1; 4], false).is_none());
        assert_eq!(icons.used(), slot + 1);
    }

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }
    fn vecs(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn normalize_strips_punctuation_and_case() {
        assert_eq!(normalize_id("Chromium-Browser"), "chromiumbrowser");
        assert_eq!(normalize_id("org.gnome.Nautilus"), "orggnomenautilus");
        assert_eq!(normalize_id("__--__"), "");
    }

    #[test]
    fn wrapped_packages_relate_both_directions() {
        // The canonical wrapped case, both containment directions.
        assert!(ids_relate("chromium", "chromium-browser"));
        assert!(ids_relate("neovim-unwrapped", "neovim"));
        // Reverse-DNS ids relate through the substring too.
        assert!(ids_relate("nautilus", "org.gnome.Nautilus"));
    }

    #[test]
    fn short_attrs_never_latch_fuzzily() {
        // nixpkgs really ships `R`, `go` and `mc`. Before the FUZZY_MIN
        // guard, "go" ~ "google-chrome" by substring — a finished go install
        // would resolve to (and uninstall-map onto!) Chrome.
        assert!(!ids_relate("go", "google-chrome"));
        assert!(!ids_relate("R", "rhythmbox"));
        assert!(!ids_relate("mc", "mcomix"));
        // Equality still relates however short.
        assert!(ids_relate("R", "r"));
        assert!(ids_relate("mc", "mc"));
        // Degenerates relate to nothing (an empty key must not match-all).
        assert!(!ids_relate("--", "anything"));
        assert!(!ids_relate("gimp", "…"));
    }

    #[test]
    fn reconcile_prefix_is_guarded_the_same_way() {
        assert!(attr_prefixes_id("chromium", "chromium-browser"));
        assert!(attr_prefixes_id("gimp", "gimp"));
        // Prefix only, unlike the fuzzy relation.
        assert!(!attr_prefixes_id("browser", "chromium-browser"));
        // Short keys: equality only.
        assert!(attr_prefixes_id("go", "go"));
        assert!(!attr_prefixes_id("go", "google-chrome"));
        assert!(!attr_prefixes_id("__", "anything"));
    }

    #[test]
    fn shipped_desktop_id_wins_over_fuzzy() {
        let current = set(&["org.inkscape.Inkscape", "inkscape-helper"]);
        let newly = vecs(&["inkscape-helper"]);
        let hit = resolve_hit(
            "inkscape",
            &vecs(&["org.inkscape.Inkscape"]),
            &current,
            &newly,
            &HashSet::new(),
        );
        assert_eq!(hit.as_deref(), Some("org.inkscape.Inkscape"));
    }

    #[test]
    fn claimed_ids_are_never_reused() {
        let current = set(&["chromium-browser"]);
        let newly = vecs(&["chromium-browser"]);
        let claimed = set(&["chromium-browser"]);
        // Both the desktop-id route and the fuzzy route must skip a claimed id.
        assert_eq!(
            resolve_hit(
                "chromium",
                &vecs(&["chromium-browser"]),
                &current,
                &newly,
                &claimed
            ),
            None
        );
    }

    #[test]
    fn a_store_path_names_its_package() {
        use std::path::Path;
        let p = |s: &str| store_package(Path::new(s));
        assert_eq!(
            p("/nix/store/93zy88srv6cjlmrjlhzd2y6jqhz40llq-audacity-4.0.0/share/applications/org.audacityteam.Audacity.desktop")
                .as_deref(),
            Some("audacity")
        );
        assert_eq!(
            p("/nix/store/abc-google-chrome-131.0.6778.85/share/applications/google-chrome.desktop").as_deref(),
            Some("google-chrome")
        );
        assert_eq!(p("/nix/store/abc-vlc-3.0.21/x.desktop").as_deref(), Some("vlc"));
        assert_eq!(p("/nix/store/abc-foo/x.desktop").as_deref(), Some("foo"));
        // Not the store: the owner's own file, a Flatpak's export.
        assert_eq!(p("/home/max/.local/share/applications/audacity.desktop"), None);
        assert_eq!(
            p("/var/lib/flatpak/exports/share/applications/org.audacityteam.Audacity.desktop"),
            None
        );
    }

    #[test]
    fn a_package_renamed_by_an_update_is_learned_from_its_own_file() {
        use std::path::PathBuf;
        let app = |id: &str, real: &str| (id.to_owned(), PathBuf::from(real));
        // NixOS 26.11, the dev box: Audacity 4 ships org.audacityteam.Audacity
        // where 3.7 shipped audacity.
        let apps = vec![
            app("gimp", "/nix/store/h1-gimp-3.0.4/share/applications/gimp.desktop"),
            app(
                "org.audacityteam.Audacity",
                "/nix/store/93zy-audacity-4.0.0/share/applications/org.audacityteam.Audacity.desktop",
            ),
        ];
        assert_eq!(
            renamed_app("audacity", &apps, &HashSet::new()).as_deref(),
            Some("org.audacityteam.Audacity")
        );
        // Claimed by another package this pass: not taken twice.
        assert_eq!(renamed_app("audacity", &apps, &set(&["org.audacityteam.Audacity"])), None);
        // The same app from elsewhere is not the package: a real drift (an
        // older generation without it) still forces the apply.
        let flatpak = vec![app(
            "org.audacityteam.Audacity",
            "/var/lib/flatpak/exports/share/applications/org.audacityteam.Audacity.desktop",
        )];
        assert_eq!(renamed_app("audacity", &flatpak, &HashSet::new()), None);
        // A related id from ANOTHER package (a plugin's own launcher) is not it.
        let other = vec![app(
            "audacity-helper",
            "/nix/store/h2-sound-tools-1.0/share/applications/audacity-helper.desktop",
        )];
        assert_eq!(renamed_app("audacity", &other, &HashSet::new()), None);
        // Nothing related at all.
        assert_eq!(renamed_app("krita", &apps, &HashSet::new()), None);
    }

    #[test]
    fn fuzzy_only_matches_newly_appeared_apps() {
        // An app that was already installed (in `current` but not `newly`)
        // is not a fuzzy candidate — only the desktop-id route may take it.
        let current = set(&["gimp"]);
        let hit = resolve_hit("gimp", &[], &current, &[], &HashSet::new());
        assert_eq!(hit, None);
    }

    #[test]
    fn already_present_rescue_relation_covers_the_misfiled_apps() {
        // The #48 rescue matches a confirmed-installed attr to an app that
        // was ALREADY in the grid before the install (so never in `newly`):
        // the same fuzzy relation the newly-route uses, applied to
        // `current` only when the alternative is fabricating a phantom
        // terminal tile. These are the shapes that were misfiled on the
        // ASUS (gui:false + phantom):
        assert!(ids_relate("chromium", "chromium-browser"));
        assert!(ids_relate("fritzing", "org.fritzing.Fritzing"));
        assert!(ids_relate("brave", "brave-browser"));
        assert!(ids_relate("darktable", "org.darktable.darktable"));
        // Short attrs stay equality-only — no accidental claims.
        assert!(!ids_relate("go", "google-chrome"));
    }

    /// The machine waits for a restart when the newest system made is not
    /// the one running (a made-up `/`, as Controls → Golem's tests make).
    #[test]
    fn a_system_made_for_the_next_start_is_told_by_its_links() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("wr-next-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["nix/store/aaa-nixos-system", "nix/store/bbb-nixos-system", "nix/var/nix/profiles", "run"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let link = |at: &str, to: &str| {
            let _ = std::fs::remove_file(root.join(at));
            symlink(root.join(to), root.join(at)).unwrap();
        };
        assert!(!waits_in(&root), "no links: nothing is claimed");
        link("nix/var/nix/profiles/system-1-link", "nix/store/aaa-nixos-system");
        link("nix/var/nix/profiles/system", "nix/var/nix/profiles/system-1-link");
        link("run/current-system", "nix/store/aaa-nixos-system");
        assert!(!waits_in(&root), "running the newest");
        // The first session's install: built, and made the next start's.
        link("nix/var/nix/profiles/system-2-link", "nix/store/bbb-nixos-system");
        link("nix/var/nix/profiles/system", "nix/var/nix/profiles/system-2-link");
        assert!(waits_in(&root), "the newest waits for the restart");
        // Started into it.
        link("run/current-system", "nix/store/bbb-nixos-system");
        assert!(!waits_in(&root));
        std::fs::remove_dir_all(&root).ok();
    }

    /// An app built for the next start waits within the start it was built
    /// in, while the machine waits; a start after (into that system or a
    /// later one) or a live switch to it, and it is there.
    #[test]
    fn an_app_built_for_the_next_start_waits_only_until_then() {
        assert!(arriving_by(Some("boot-a"), "boot-a", true));
        assert!(!arriving_by(Some("boot-a"), "boot-b", true), "started again since");
        assert!(!arriving_by(Some("boot-a"), "boot-a", false), "switched to it live");
        assert!(!arriving_by(None, "boot-a", true), "not built for a next start");
    }

    /// 13-Dic: the restore DROPPED a tile whose app waited for the restart
    /// (its install was "done") — and a tile let go on the dock was left
    /// pinned to nothing. Before that start it comes back at rest; after
    /// it, it lands as its app is found. Everything else as before.
    #[test]
    fn the_restore_keeps_a_tile_whose_app_comes_at_the_next_start() {
        let (a, b) = ("boot-a", "boot-b");
        // (failed, installed, listed, arriving, boot, waits)
        assert_eq!(restore_as(false, false, true, Some(a), a, true), Restore::Arriving);
        assert_eq!(restore_as(false, true, true, Some(a), a, true), Restore::Arriving, "its install is done");
        assert_eq!(restore_as(false, true, true, Some(a), b, false), Restore::Landed, "the start after");
        assert_eq!(restore_as(false, true, true, Some(a), b, true), Restore::Landed, "the start after, a new update waiting");
        assert_eq!(restore_as(false, true, false, Some(a), a, true), Restore::Drop, "taken off the list since");
        // As before: done → dropped; failed → failed; else re-armed.
        assert_eq!(restore_as(false, true, true, None, a, true), Restore::Drop);
        assert_eq!(restore_as(true, true, true, None, a, false), Restore::Drop);
        assert_eq!(restore_as(true, false, false, None, a, false), Restore::Failed);
        assert_eq!(restore_as(false, false, true, None, a, false), Restore::Rearm);
    }

    /// 13-Dic: an app built for the next start, its `.desktop` not there
    /// yet, was resolved as a TERMINAL TOOL (its phantom CLI tile, the last
    /// resort) and went onto the dock with its shine. It takes no guess;
    /// its own app, seen, is still taken.
    #[test]
    fn an_app_built_for_the_next_start_is_never_guessed_a_terminal_tool() {
        let ids = vecs(&["audacity"]);
        let audacity = |arriving| Finished { attr: "audacity", desktop_ids: &ids, arriving };
        let cli = set(&["audacity"]);
        let current = set(&["firefox", "gimp"]);
        // The phantom terminal tile is in the scan; nothing new appeared.
        assert!(tiles_resolved(&[audacity(true)], &current, &[], &cli, &mut HashSet::new()).is_empty());
        // Nor the lone new app of the scan (another install's, a webapp).
        let newly = vecs(&["webapp-photos"]);
        assert!(tiles_resolved(&[audacity(true)], &current, &newly, &set(&[]), &mut HashSet::new()).is_empty());
        // A real command-line tool on this system still lands as its tile…
        assert_eq!(
            tiles_resolved(&[audacity(false)], &current, &[], &cli, &mut HashSet::new()),
            [(0, "audacity".to_owned(), false)]
        );
        // …and an app that comes takes its own `.desktop`, seen.
        let here = set(&["firefox", "org.audacityteam.Audacity"]);
        let came = vecs(&["org.audacityteam.Audacity"]);
        assert_eq!(
            tiles_resolved(&[audacity(true)], &here, &came, &set(&[]), &mut HashSet::new()),
            [(0, "org.audacityteam.Audacity".to_owned(), true)]
        );
        // The lone new app (an id that shares no name with its package)
        // goes to the one outstanding install on this system, not to the
        // one waiting for the next start.
        let both = [audacity(true), Finished { attr: "krita", desktop_ids: &[], arriving: false }];
        let newly = vecs(&["org.kde.paintapp"]);
        assert_eq!(
            tiles_resolved(&both, &set(&["org.kde.paintapp"]), &newly, &set(&[]), &mut HashSet::new()),
            [(1, "org.kde.paintapp".to_owned(), true)]
        );
    }

    fn tile(attr: &str) -> PendingInstall {
        PendingInstall {
            attr: attr.into(),
            name: attr.into(),
            version: String::new(),
            desktop_ids: vec![attr.into()],
            anchor: None,
            grid_page: None,
            dock_slot: Some(3),
            box_dest: None,
            icon_slot: 0,
            icon_pixels: Vec::new(),
            placeholder: true,
            failed: false,
            started: Instant::now(),
            completed_at: None,
            last_rescan: None,
            arriving: None,
        }
    }

    /// A tile whose app comes at the next start rests: no frames for it once
    /// its ring is full, no scan every 2 s for an app nothing can find.
    #[test]
    fn a_tile_waiting_for_the_next_start_rests() {
        let long_ago = Instant::now().checked_sub(INSTALL_HOLD + Duration::from_secs(5)).unwrap();
        let mut t = tile("audacity");
        assert!(t.animates() && !t.wants_rescan(), "building: the ring climbs");
        t.completed_at = Some(long_ago);
        assert!(t.animates() && t.wants_rescan(), "built for this system: its app is looked for");
        t.arriving = Some("boot-a".into());
        assert!(!t.animates(), "built for the next start: still");
        assert!(!t.wants_rescan(), "and not looked for");
        assert!((t.ring_fraction() - 1.0).abs() < 1e-6, "its ring full");
        // Its ring fills first, as any finished install's does.
        t.completed_at = Some(Instant::now());
        assert!(t.animates());
        let failed = PendingInstall { failed: true, ..tile("krita") };
        assert!(!failed.animates());
    }

    #[test]
    fn ring_progress_is_bounded_and_monotonic() {
        let mut last = -1.0f32;
        for s in 0..600 {
            let p = install_ring_progress(Duration::from_secs(s));
            assert!((0.0..1.0).contains(&p), "p={p} at {s}s escapes [0,1)");
            assert!(p >= last, "ring went backwards at {s}s");
            last = p;
        }
        // The pre-completion ring never claims done.
        assert!(install_ring_progress(Duration::from_secs(3600)) < 0.98);
    }

    #[test]
    fn shine_waits_for_the_ring_fill_then_sweeps_once() {
        assert_eq!(install_shine(None), -1.0);
        let done = Instant::now();
        // Immediately after completion the ring is still filling — no shine.
        assert_eq!(install_shine(Some(done)), -1.0);
        // Well past fill+sweep the shine clamps at 1.0 (played out).
        let old = done
            .checked_sub(INSTALL_HOLD + Duration::from_secs(1))
            .unwrap();
        assert_eq!(install_shine(Some(old)), 1.0);
    }
}

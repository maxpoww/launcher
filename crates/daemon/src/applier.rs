//! Declarative install/uninstall: waverunner's side of the privileged
//! apply pipeline.
//!
//! Installs are declarative. The single source of truth is the plain-text
//! package list `~/.config/waverunner/packages.list` (one nixpkgs attr per
//! line). waverunner only ever edits *that* file — it never runs a rebuild
//! or touches anything root-owned. A root systemd `.path` unit watches the
//! list; when it changes, the privileged `waverunner-apply` helper (the
//! system flake's `waverunner-apply.nix`) validates it, regenerates the
//! `waverunner-packages.nix` that the home config imports, rebuilds the
//! system, and writes the result to
//! `~/.config/waverunner/apply-status.json`.
//!
//! The status file is the truth the daemon trusts (F9/F10/F11, 2026-08-30):
//! declared-in-the-list only counts as installed once a successful run
//! STARTED after the list write (only such a run read the written list);
//! a busy helper means QUEUED, not failed (and
//! systemd drops path triggers that fire mid-run, so the waiter re-trips
//! the watch when the foreign run lands); an empty first-boot seed writes
//! nothing at all.
//!
//! The privilege boundary is the file: the helper parses the list as *data*
//! (strict attr charset) and generates the Nix itself, so a user-writable
//! file can never inject an expression into a root rebuild.
//!
//! [`apply_install`] / [`apply_uninstall`] run on the nix mutation thread:
//! they edit the list and block until the helper reports a terminal status,
//! then return success — so the existing `Event::Done` flow (grid tile
//! resolve, dock pin, rescan) is unchanged from the old imperative path.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use serde::Deserialize;
use tracing::{info, warn};

/// How long to wait for the apply helper to *start* (write a status newer
/// than our edit) before concluding the trigger isn't wired — otherwise a
/// misconfigured system would hang the install forever.
const START_TIMEOUT: Duration = Duration::from_secs(120);
/// Hard cap on a single rebuild (a large first build / slow download) —
/// of its BUILDING: the time the helper waits its turn behind another
/// rebuild is not counted ([`BuildClock`]).
const BUILD_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// Status poll interval.
const POLL: Duration = Duration::from_millis(500);

/// One line of the apply helper's status file.
#[derive(Debug, Deserialize)]
struct ApplyStatus {
    /// "building" while the rebuild runs, "done" when it finished.
    #[serde(default)]
    phase: String,
    /// `Some(true|false)` on a finished run, `None` while building.
    #[serde(default)]
    ok: Option<bool>,
    /// Unix epoch (fractional seconds) the run started. The file also
    /// carries `finished`, but coverage is started-based (only a run that
    /// STARTED after a write read that write), so the daemon ignores it.
    #[serde(default)]
    started: f64,
    /// The `nixos-rebuild` error tail on failure.
    #[serde(default)]
    error: Option<String>,
}

/// `~/.config/waverunner/` (respecting `XDG_CONFIG_HOME`).
fn config_dir() -> PathBuf {
    std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config")
        })
        .join("waverunner")
}

/// The declarative package list waverunner owns (the trigger the helper
/// watches).
pub fn list_path() -> PathBuf {
    config_dir().join("packages.list")
}

/// The status file the privileged helper writes back.
fn status_path() -> PathBuf {
    config_dir().join("apply-status.json")
}

/// Where the system says which listed programs its last build left out
/// (`$XDG_DATA_HOME/golem/apps-skipped`, a name a line; StandardOS writes it
/// with the owner's home: system/home/app-list.nix, system/machine/lists.nix).
fn skipped_path() -> PathBuf {
    std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share"))
        .join("golem/apps-skipped")
}

/// Whether `attr` is one of the names in the system's skipped list.
fn skipped_in(list: &str, attr: &str) -> bool {
    list.lines().map(str::trim).any(|l| l == attr)
}

/// THE REBUILD WENT WELL AND THE PROGRAM IS NOT THERE (2026-12-08). A name
/// nixpkgs no longer has, or a program it refuses to build today (marked
/// insecure or broken upstream), is skipped by the system with a warning, so
/// that one program never stops every other one and the whole update. The
/// rebuild then succeeds, and the dock said "ready" for a program that never
/// came: Modules showed its switch on, the box no tile. The system names
/// what it skipped; a program on that list did NOT install, whatever the
/// rebuild's status says. (An older system writes no list: nothing changes.)
fn was_skipped(attr: &str) -> bool {
    std::fs::read_to_string(skipped_path()).is_ok_and(|list| skipped_in(&list, attr))
}

/// A valid nixpkgs attr token — the same charset the helper enforces, so
/// waverunner never writes a line the helper would silently drop.
fn is_valid_attr(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Parse a list file's text into the desired attr set, sorted and
/// de-duplicated. Comments (`#…`) and blank/invalid lines are ignored — the
/// list is tolerant of hand edits.
fn parse_list(text: &str) -> Vec<String> {
    let mut attrs: Vec<String> = text
        .lines()
        .filter_map(|line| {
            let line = line.split('#').next().unwrap_or("").trim();
            (!line.is_empty() && is_valid_attr(line)).then(|| line.to_owned())
        })
        .collect();
    attrs.sort_unstable();
    attrs.dedup();
    attrs
}

/// Render an attr set back to list-file text, sorted and de-duplicated.
fn render_list(attrs: &[String]) -> String {
    let mut sorted: Vec<&String> = attrs.iter().collect();
    sorted.sort();
    sorted.dedup();
    let mut text = String::from("# waverunner declarative packages — one nixpkgs attr per line.\n");
    for a in sorted {
        text.push_str(a);
        text.push('\n');
    }
    text
}

/// The current desired package set, in sorted order.
pub fn list_attrs() -> Vec<String> {
    parse_list(&std::fs::read_to_string(list_path()).unwrap_or_default())
}

/// Write the desired set to the list. The write is what trips the helper's
/// systemd `.path` watch and starts a rebuild.
///
/// Deliberately an in-place write (not temp + atomic rename): the path unit
/// triggers on `IN_CLOSE_WRITE` of the watched inode, which a rename-over
/// would not reliably deliver. A torn read is impossible here because installs
/// are serialized on the mutation thread — [`apply_install`] blocks in
/// [`wait_for_apply`] until the rebuild finishes, so waverunner never rewrites
/// the list while the helper is reading it.
fn write_list(attrs: &[String]) {
    let path = list_path();
    if let Some(dir) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            warn!("packages: cannot create {dir:?}: {e}");
            return;
        }
    }
    if let Err(e) = std::fs::write(&path, render_list(attrs)) {
        warn!("packages: cannot write {path:?}: {e}");
    }
}

/// Seed the list from `attrs` when it does not exist yet — the one-time
/// migration from the old imperative `nix profile` set to the declarative
/// list. A present (even empty) list is left untouched.
pub fn seed_if_missing(attrs: &[String]) {
    if list_path().exists() {
        return;
    }
    let valid: Vec<String> = attrs.iter().filter(|a| is_valid_attr(a)).cloned().collect();
    // An EMPTY seed writes nothing (F11): the write itself trips the apply
    // watch, and a fresh machine's 0-attr seed was triggering a pointless
    // multi-minute first-boot rebuild — the first real install creates the
    // file instead.
    if valid.is_empty() {
        return;
    }
    info!(
        "seeding declarative package list with {} attrs",
        valid.len()
    );
    write_list(&valid);
}

/// Current unix epoch as fractional seconds, matching the helper's
/// `date +%s.%N` timestamps.
fn now_epoch() -> f64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Add `attr` to the list and block until the helper's rebuild finishes.
/// Returns whether the package is now installed. On a failed rebuild the
/// line is reverted so the desired set stays consistent with what actually
/// built (the helper already restored the last-good generated Nix, so the
/// system itself is never left broken).
pub fn apply_install(attr: &str) -> bool {
    let mut attrs = list_attrs();
    if attrs.iter().any(|a| a == attr) {
        // Declared ≠ applied (F9): the line may be mid-rebuild, or may
        // never have been picked up at all (external edit, dropped path
        // trigger). Fast-true only when a successful run postdates the
        // list; otherwise join/re-trigger and block like a normal install.
        if applied_since_list_write() {
            if was_skipped(attr) {
                info!("{attr} is in the package list, and the system skips it today: not installed");
                return false;
            }
            info!("{attr} already in package list and applied; treating as installed");
            return true;
        }
        info!("{attr} declared but not yet applied; ensuring rebuild");
        return wait_for_apply(now_epoch()) && !was_skipped(attr);
    }
    let since = now_epoch();
    attrs.push(attr.to_owned());
    info!("declaratively installing {attr} (nixos-rebuild switch)…");
    write_list(&attrs);
    if wait_for_apply(since) {
        if !was_skipped(attr) {
            return true;
        }
        // Built, and left out: the line goes, as after a failed run, so the
        // list says what is there (and the program does not arrive by
        // itself on some later day, unasked).
        warn!("{attr} was skipped by the system (not in nixpkgs, or refused today); taking it off the list");
        let reverted: Vec<String> = list_attrs().into_iter().filter(|a| a != attr).collect();
        write_list(&reverted);
        return false;
    }
    // Rebuild failed / timed out: drop the line again so the list matches
    // the (reverted) system state.
    warn!("install of {attr} failed; reverting package list");
    let reverted: Vec<String> = list_attrs().into_iter().filter(|a| a != attr).collect();
    write_list(&reverted);
    false
}

/// One operation of a coalesced batch (#52): an install or an uninstall
/// of a nixpkgs attr.
pub struct BatchOp {
    pub attr: String,
    pub install: bool,
}

/// What [`plan_batch`] decided for one op: already settled without any
/// rebuild, or riding the batch's single rebuild.
#[derive(Debug, PartialEq, Eq)]
enum BatchAction {
    /// Resolved by the F9 fast path (already in/absent from the list with
    /// a covering successful run) — no rebuild needed for this op.
    Fast(bool),
    /// Its list edit (or its join of the pending state) rides the wait.
    Ride,
}

/// Pure batch planner (#52): fold every op's list edit into ONE new list.
/// `applied` is [`applied_since_list_write`] at planning time — it decides
/// the F9 fast paths exactly as the single-op functions do. Returns the
/// folded list plus each op's action, in op order.
fn plan_batch(
    current: &[String],
    ops: &[BatchOp],
    applied: bool,
) -> (Vec<String>, Vec<BatchAction>) {
    let mut list: Vec<String> = current.to_vec();
    let mut actions = Vec::with_capacity(ops.len());
    for op in ops {
        let present = list.iter().any(|a| a == &op.attr);
        let action = match (op.install, present) {
            (true, true) | (false, false) if applied => BatchAction::Fast(true),
            (true, true) | (false, false) => BatchAction::Ride, // declared-but-unapplied: join
            (true, false) => {
                list.push(op.attr.clone());
                BatchAction::Ride
            }
            (false, true) => {
                list.retain(|a| a != &op.attr);
                BatchAction::Ride
            }
        };
        actions.push(action);
    }
    (list, actions)
}

/// Apply a COALESCED batch of installs/uninstalls with ONE list write and
/// ONE rebuild wait (#52): N drags queued behind a running rebuild used to
/// cost N sequential rebuilds (~40 s each on the map machines — a 5-drag
/// batch burned ~4 minutes). Failure is attributed batch-wide: a failed
/// rebuild reverts every edited op (same honest semantics as the single-op
/// revert — the helper's last-good already kept the tree buildable) and
/// each op reports false; a retry then runs it alone. Returns each op's
/// outcome, in op order.
pub fn apply_batch(ops: &[BatchOp]) -> Vec<bool> {
    let current = list_attrs();
    let (new_list, actions) = plan_batch(&current, ops, applied_since_list_write());
    if actions.iter().all(|a| matches!(a, BatchAction::Fast(_))) {
        return actions
            .iter()
            .map(|a| matches!(a, BatchAction::Fast(true)))
            .collect();
    }
    let since = now_epoch();
    let names: Vec<&str> = ops.iter().map(|o| o.attr.as_str()).collect();
    info!(
        "coalesced apply of {} ops ({}) — one rebuild",
        ops.len(),
        names.join(", ")
    );
    if new_list != current {
        write_list(&new_list);
    }
    let ok = wait_for_apply(since);
    if !ok {
        warn!("coalesced apply failed; reverting the batch's edits");
        // Restore exactly the pre-batch declarations for the batch's attrs
        // (the list may have been edited by others meanwhile — touch only
        // our own attrs, like the single-op reverts do).
        let mut reverted = list_attrs();
        for op in ops {
            let was_present = current.iter().any(|a| a == &op.attr);
            let is_present = reverted.iter().any(|a| a == &op.attr);
            if was_present && !is_present {
                reverted.push(op.attr.clone());
            } else if !was_present && is_present {
                reverted.retain(|a| a != &op.attr);
            }
        }
        write_list(&reverted);
    }
    let mut results: Vec<bool> = actions
        .iter()
        .map(|a| match a {
            BatchAction::Fast(v) => *v,
            BatchAction::Ride => ok,
        })
        .collect();
    // Built, and some left out (see `was_skipped`): those did not install.
    // Their lines go in one write, as a failed run's do.
    if ok {
        let skipped = std::fs::read_to_string(skipped_path()).unwrap_or_default();
        let left_out = mark_skipped(ops, &mut results, &skipped);
        if !left_out.is_empty() {
            warn!("skipped by the system (not in nixpkgs, or refused today): {}; taking them off the list", left_out.join(", "));
            let reverted: Vec<String> = list_attrs().into_iter().filter(|a| !left_out.contains(a)).collect();
            write_list(&reverted);
        }
    }
    results
}

/// The installs of a batch the system left out: their results turn false,
/// and their names come back (the lines to take off the list).
fn mark_skipped(ops: &[BatchOp], results: &mut [bool], skipped: &str) -> Vec<String> {
    let mut left_out = Vec::new();
    for (op, result) in ops.iter().zip(results.iter_mut()) {
        if op.install && *result && skipped_in(skipped, &op.attr) {
            *result = false;
            left_out.push(op.attr.clone());
        }
    }
    left_out
}

/// Remove `attr` from the list and block until the rebuild finishes.
/// Returns whether the package is now gone. A failed rebuild re-adds the
/// line (the helper kept the last-good Nix, so the package is still there).
pub fn apply_uninstall(attr: &str) -> bool {
    let attrs = list_attrs();
    if !attrs.iter().any(|a| a == attr) {
        // Same F9 rule in reverse: absent from the list only means gone
        // once a successful run postdates the list write that removed it.
        if applied_since_list_write() {
            info!("{attr} not in package list and applied; treating as already removed");
            return true;
        }
        info!("{attr} absent but list not yet applied; ensuring rebuild");
        return wait_for_apply(now_epoch());
    }
    let since = now_epoch();
    let pruned: Vec<String> = attrs.into_iter().filter(|a| a != attr).collect();
    info!("declaratively uninstalling {attr} (nixos-rebuild switch)…");
    write_list(&pruned);
    if wait_for_apply(since) {
        return true;
    }
    warn!("uninstall of {attr} failed; restoring package list");
    let mut restored = list_attrs();
    if !restored.iter().any(|a| a == attr) {
        restored.push(attr.to_owned());
    }
    write_list(&restored);
    false
}

/// Read the current status, `None` if it is missing or unparsable.
fn read_status() -> Option<ApplyStatus> {
    crate::persist::read_json(&status_path())
}

/// The list file's mtime as fractional epoch seconds (0.0 when missing).
fn list_mtime_epoch() -> f64 {
    std::fs::metadata(list_path())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Whether a SUCCESSFUL apply run covers the last list write — i.e. what
/// the list declares is what the system actually has. A run only proves
/// the list it READ, so it must have STARTED at or after the write: a run
/// that started earlier and merely *finished* after it built the previous
/// list (an install landing mid-run resolved as done while its package was
/// absent from the built generation — the ASUS overlap hole, Golem #43b).
fn applied_since_list_write() -> bool {
    read_status().is_some_and(|st| {
        st.phase == "done" && st.ok == Some(true) && st.started >= list_mtime_epoch()
    })
}

/// Synchronous, side-effect-free "is this package already installed?" —
/// declared in the list AND a successful apply postdates the list write.
/// The same fast-path condition [`apply_install`] uses, but it triggers no
/// rebuild. Used at restore so a pending tile whose install already
/// finished is cleared rather than re-animated forever (the stale-tile /
/// fresh-install deadlock: an "installing" ring that never completes spins
/// the single-threaded loop and starves IPC + the very completion event
/// that would clear it — Golem changes.md #37/#40).
pub fn is_installed(attr: &str) -> bool {
    list_attrs().iter().any(|a| a == attr) && applied_since_list_write() && !was_skipped(attr)
}

/// Whether the startup reconcile (F13) has anything to prove: a non-empty
/// declared list with no successful apply run postdating its last write —
/// a daemon killed mid-install, a failed run whose revert never landed, or
/// an uninstall edit the helper never picked up. A missing/empty list needs
/// nothing (and must trigger nothing — F11).
pub fn needs_apply() -> bool {
    list_path().exists() && !list_attrs().is_empty() && !applied_since_list_write()
}

/// F13: make the system provably match the list, blocking like an install.
/// Fast-true when a successful run already postdates the last list write.
/// Otherwise join the in-flight rebuild or (via [`wait_for_apply`]'s nudge)
/// trip a fresh one. `force` re-trips the watch even when the status claims
/// applied — for drift the status file cannot see (a boot into an older
/// generation reverts the profile under a truthful "done ok" status).
pub fn ensure_applied(force: bool) -> bool {
    if !force && applied_since_list_write() {
        return true;
    }
    // Never CREATE the list here (F11: an empty write would trigger a
    // pointless first-boot rebuild); with nothing declared there is nothing
    // to reconcile.
    if !list_path().exists() {
        return true;
    }
    let since = now_epoch();
    if force {
        info!("reconcile: re-tripping the apply watch (profile drift)");
        write_list(&list_attrs());
    } else {
        info!("reconcile: list newer than last successful apply; ensuring rebuild");
    }
    wait_for_apply(since)
}

/// How long to observe an untouched, idle status before re-tripping the
/// watch (the initial write may have raced the helper's own read).
const NUDGE_AFTER: Duration = Duration::from_secs(5);
/// Give up re-tripping after this many attempts — past that the trigger
/// really is unwired.
const MAX_NUDGES: u32 = 3;
/// How often to re-verify that a foreign "building" status corresponds to a
/// live helper unit (one `systemctl` fork per poll would be noise).
const LIVENESS_EVERY: Duration = Duration::from_secs(5);

/// Whether the privileged apply helper's oneshot is actually running. A
/// status file stuck on "building" with the service inactive is a corpse —
/// the machine (or the helper) died mid-run and never wrote a terminal
/// status; honoring it would block every waiter for the full
/// [`BUILD_TIMEOUT`] (seen on the host, 2026-08-31: a shutdown mid-rebuild
/// left `building` behind and the next morning's startup reconcile hung on
/// it). Query failures err on "alive", so an environment without systemd
/// degrades to the old timeout behavior instead of spuriously nudging.
///
/// NOT `systemctl is-active`: a `Type=oneshot` service reports
/// `ActiveState=activating` for the whole time its ExecStart runs, and
/// `is-active` exits non-zero for that — so every LIVE build read as a
/// corpse, the waiter nudged into the void (path triggers are dropped
/// while the unit is activating) and false-failed the install at
/// [`START_TIMEOUT`], reverting the list mid-build (the ASUS, 2026-09-09:
/// proven with `is-active` = `activating` polled through a real 36 s run).
fn helper_active() -> bool {
    std::process::Command::new("systemctl")
        .args([
            "show",
            "waverunner-apply.service",
            "-p",
            "ActiveState",
            "--value",
        ])
        .output()
        .map(|o| {
            matches!(
                String::from_utf8_lossy(&o.stdout).trim(),
                "active" | "activating" | "reloading" | "deactivating"
            )
        })
        .unwrap_or(true)
}

/// Whether the privileged apply mechanism is installed AT ALL — i.e. the
/// systemd `.path` unit that watches the list exists. On the live ISO (and
/// any machine with no flake checkout, `golem.flakeDir = null`) the unit is
/// absent BY DESIGN, so writing the list triggers nothing: without this
/// check every install would block the mutation thread for the full
/// [`START_TIMEOUT`] (120 s of nudging) before reporting a false "Failed" —
/// the "won't install anything" symptom on the live medium. Detecting the
/// missing unit lets an install fail FAST and honestly instead of hanging.
///
/// `systemctl` missing/erroring returns `true` (assume present): a test box
/// or a non-systemd environment then degrades to the old timeout behavior
/// rather than refusing every install outright.
fn apply_mechanism_present() -> bool {
    match std::process::Command::new("systemctl")
        .args(["cat", "waverunner-apply.path"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(s) => s.success(),
        Err(_) => true,
    }
}

/// The lock every rebuilder of the system takes, one at a time (Golem's
/// `golem-rebuild`, both apply helpers, the first boot's build, the nightly
/// update): root's alone (0600) — the owner can see it and who waits on it,
/// not open it.
const REBUILD_LOCK: &str = "/run/golem-rebuild.lock";
/// The apply helper's unit: its processes live in this unit's cgroup.
const HELPER_UNIT: &str = "waverunner-apply.service";

/// THE BUILD'S TIME, NOT ITS WAIT (2026-12-15; Max, 13-Dic, Audacity on the
/// ASUS). Since Golem's 72dcf4d the helper says "building" BEFORE it waits
/// for the rebuild lock (silent, it had looked dead to the dock), so an app
/// asked while the computer finishes its first setup waits behind that
/// build saying "building" all along — 57 minutes of the ASUS's own — and
/// the dock, counting every minute since it wrote the list, gave up at
/// [`BUILD_TIMEOUT`]. Only the time the helper is NOT waiting its turn
/// counts. The wait itself stays bounded: the helper gives the lock two
/// hours (`flock -w 7200`) and then builds anyway, and a helper that dies
/// waiting is a corpse ([`helper_active`]).
#[derive(Debug, Default)]
struct BuildClock {
    counted: Duration,
}

impl BuildClock {
    /// `dt` went by; `waiting`: the helper spent it waiting for the rebuild
    /// lock another rebuild holds.
    fn tick(&mut self, dt: Duration, waiting: bool) {
        if !waiting {
            self.counted += dt;
        }
    }

    /// Past the cap.
    fn over(&self) -> bool {
        self.counted > BUILD_TIMEOUT
    }
}

/// Whether the apply helper is WAITING ITS TURN: one of its processes (the
/// `flock` it runs before anything else) is blocked on the rebuild lock that
/// another rebuild holds. Read from files anyone may read — `/proc/locks`,
/// which lists each lock with the processes blocked on it, and the waiter's
/// `/proc/<pid>/cgroup` — never by asking a program. Anything that cannot be
/// read says "not waiting": the time then counts, as it always did.
fn helper_waits_its_turn() -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(lock) = std::fs::metadata(REBUILD_LOCK) else {
        return false;
    };
    let Ok(locks) = std::fs::read_to_string("/proc/locks") else {
        return false;
    };
    let (major, minor) = dev_parts(lock.dev());
    waiters_on(&locks, major, minor, lock.ino()).into_iter().any(|pid| {
        std::fs::read_to_string(format!("/proc/{pid}/cgroup")).is_ok_and(|c| cgroup_of_unit(&c, HELPER_UNIT))
    })
}

/// The processes blocked on the lock of one file — `major:minor:inode` as
/// the kernel prints it (`%02x:%02x:%lu`) — in `/proc/locks`'s text. A held
/// lock's line names its holder; each process waiting for it follows on a
/// line of its own marked `->`:
/// `56: -> FLOCK  ADVISORY  WRITE 3303915 103:02:56259377 0 EOF`.
fn waiters_on(locks: &str, major: u32, minor: u32, ino: u64) -> Vec<u32> {
    let on = |id: &str| {
        let mut parts = id.split(':');
        let (Some(maj), Some(min), Some(i), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            return false;
        };
        u32::from_str_radix(maj, 16).ok() == Some(major)
            && u32::from_str_radix(min, 16).ok() == Some(minor)
            && i.parse::<u64>().ok() == Some(ino)
    };
    locks
        .lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let at = words.iter().position(|w| w.matches(':').count() == 2)?;
            if at >= 1 && words[..at].contains(&"->") && on(words[at]) {
                words[at - 1].parse().ok()
            } else {
                None
            }
        })
        .collect()
}

/// A device number's major and minor, as glibc splits `st_dev`.
fn dev_parts(dev: u64) -> (u32, u32) {
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
    let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
    (major as u32, minor as u32)
}

/// Whether a process's `/proc/<pid>/cgroup` puts it in `unit`
/// (`0::/system.slice/waverunner-apply.service`; seen from a container, the
/// path starts `/../..`; a v1 line names its controllers between the colons).
fn cgroup_of_unit(cgroup: &str, unit: &str) -> bool {
    cgroup
        .lines()
        .filter_map(|line| line.splitn(3, ':').nth(2))
        .any(|path| path.trim_end().rsplit('/').next() == Some(unit))
}

/// Block until the apply helper reports a terminal status for a run that
/// covers a list write made at `since`. Returns the rebuild's success.
///
/// F10 rules: only a run that STARTED at or after `since` read our edit —
/// a run that started before it (someone else's rebuild) built the old
/// list, even if it finishes after us. While such a foreign run is alive
/// we just wait: our edit is already on disk, but systemd DROPS path
/// triggers that fire while the service is active, so when it lands the
/// nudge below re-trips the watch by rewriting the (unchanged) list and
/// the wait continues into the fresh run. A `building` status with the
/// helper dead — ours or foreign — is a corpse to nudge past, not a run
/// to honor. [`START_TIMEOUT`] measures IDLE time (nothing running,
/// nothing picked up), so a slow foreign build can't burn the pickup
/// budget — and a helper waiting for its turn on the rebuild lock is not
/// idle ([`helper_waits_its_turn`]); [`BUILD_TIMEOUT`] caps everything else
/// but that wait ([`BuildClock`]).
fn wait_for_apply(since: f64) -> bool {
    // No apply unit on this machine (live ISO / no flake checkout): the list
    // write triggered nothing and never will. Fail immediately rather than
    // nudge and poll for the full START_TIMEOUT — an instant, honest "Failed"
    // beats a two-minute hang that ends in the same place.
    if !apply_mechanism_present() {
        warn!(
            "waverunner-apply is not installed on this system (live medium / no flake checkout?); \
             package changes cannot be applied here"
        );
        return false;
    }
    let mut clock = BuildClock::default();
    let mut last = Instant::now();
    let mut nudges = 0u32;
    let mut idle_since = Instant::now();
    let mut liveness: Option<(Instant, bool)> = None;
    // Whether the helper waits its turn, looked at as often as its life.
    let mut turn: Option<(Instant, bool)> = None;
    loop {
        std::thread::sleep(POLL);
        let now = Instant::now();
        let dt = now.duration_since(last);
        last = now;
        // A live rebuild is in flight — ours or someone else's. Either way
        // the machinery works and a nudge now would be dropped, so just
        // keep waiting.
        let mut busy = false;
        if let Some(st) = read_status() {
            if st.phase == "done" && st.started >= since {
                // A terminal run that started after our edit read our
                // edit: this is our answer. (A foreign run finishing after
                // us built the OLD list — it proves nothing and falls
                // through to the nudge below.)
                if let Some(err) = st.error.as_deref().filter(|_| st.ok != Some(true)) {
                    warn!("apply failed: {}", err.trim());
                }
                return st.ok.unwrap_or(false);
            }
            if st.phase == "building" {
                // Mid-flight — but only if the helper is actually ALIVE: a
                // "building" status with the service inactive is a corpse
                // (died mid-run, no terminal status ever written) — treat
                // it as idle so the nudge re-trips the watch instead of
                // blocking on a run that will never finish.
                let alive = match liveness {
                    Some((at, alive)) if at.elapsed() < LIVENESS_EVERY => alive,
                    _ => {
                        let alive = helper_active();
                        if !alive {
                            warn!(
                                "stale apply status: phase 'building' but the helper is not running; treating as idle"
                            );
                        }
                        liveness = Some((Instant::now(), alive));
                        alive
                    }
                };
                if alive {
                    busy = true;
                    idle_since = Instant::now();
                }
            }
        }
        // A helper that waits its turn behind another rebuild (the first
        // boot's, the nightly update's) is alive and has not begun ours: the
        // wait is not counted. It is busy too, whatever its status says — a
        // helper from before Golem's 72dcf4d says nothing while it waits, and
        // was called failed after START_TIMEOUT for it.
        let waiting = match turn {
            Some((at, waits)) if at.elapsed() < LIVENESS_EVERY => waits,
            _ => {
                let waits = helper_waits_its_turn();
                if waits && !turn.is_some_and(|(_, w)| w) {
                    info!("the apply helper waits its turn behind another rebuild; the wait is not counted");
                }
                turn = Some((Instant::now(), waits));
                waits
            }
        };
        if waiting {
            busy = true;
            idle_since = Instant::now();
        }
        // Idle helper (stale terminal status or no status at all) and our
        // run never appeared: the write raced the helper's read or the
        // trigger was dropped — re-trip the watch with an identical
        // rewrite.
        if !busy && nudges < MAX_NUDGES && idle_since.elapsed() > NUDGE_AFTER {
            info!(
                "apply run not picked up; re-tripping the watch (nudge {})",
                nudges + 1
            );
            write_list(&list_attrs());
            nudges += 1;
            idle_since = Instant::now();
        }
        if !busy && idle_since.elapsed() > START_TIMEOUT {
            warn!(
                "waverunner-apply never picked up the change (after {nudges} nudges, {}s idle) — is the systemd path unit installed?",
                START_TIMEOUT.as_secs()
            );
            return false;
        }
        clock.tick(dt, waiting);
        if clock.over() {
            warn!(
                "waverunner-apply timed out after {}s of building",
                BUILD_TIMEOUT.as_secs()
            );
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ASUS's evening (13-Dic): Audacity asked while the first setup's
    /// build held the rebuild lock 57 minutes, then built in a few. The
    /// wait is not the build's: the dock waits it out and still gives a
    /// build that runs on past the cap up.
    #[test]
    fn a_turn_waited_behind_the_first_boot_is_not_build_time() {
        let min = |m: u64| Duration::from_secs(60 * m);
        let mut clock = BuildClock::default();
        // Picked up at once, then 57 minutes behind the first boot's build,
        // a poll at a time.
        clock.tick(Duration::from_millis(500), false);
        for _ in 0..57 * 120 {
            clock.tick(Duration::from_millis(500), true);
        }
        clock.tick(min(8), false);
        assert!(!clock.over(), "65 minutes asked, 8 of them building: {clock:?}");
        // Its own build is still held to the cap.
        clock.tick(min(52), false);
        assert!(clock.over(), "past an hour of building: {clock:?}");
    }

    /// Who waits for the rebuild lock, as the kernel lists it: the holder's
    /// line, then each blocked process marked `->` (the format read from
    /// this kernel, 6.18: `flock t.lock sleep` and a second `flock t.lock`).
    #[test]
    fn the_processes_waiting_for_a_lock_are_read_from_proc_locks() {
        let locks = "\
1: POSIX  ADVISORY  READ 3293424 103:02:31458772 1073741826 1073742335
15: FLOCK  ADVISORY  WRITE 2107 00:39:97 0 EOF
56: FLOCK  ADVISORY  WRITE 3303880 00:1a:7342 0 EOF
56: -> FLOCK  ADVISORY  WRITE 3303915 00:1a:7342 0 EOF
56:  -> FLOCK  ADVISORY  WRITE 3303920 00:1a:7342 0 EOF
57: FLOCK  ADVISORY  WRITE 4000 00:1a:9999 0 EOF
57: -> FLOCK  ADVISORY  WRITE 4001 00:1a:9999 0 EOF
58: OFDLCK ADVISORY  READ -1 00:06:1028 0 EOF
";
        assert_eq!(waiters_on(locks, 0x00, 0x1a, 7342), vec![3303915, 3303920], "the two blocked behind 3303880");
        assert_eq!(waiters_on(locks, 0x00, 0x39, 97), Vec::<u32>::new(), "held, nobody waiting");
        assert_eq!(waiters_on(locks, 0x00, 0x1a, 9999), vec![4001], "another file's waiter is its own");
        assert_eq!(waiters_on(locks, 0x103, 0x02, 31458772), Vec::<u32>::new());
        assert_eq!(waiters_on("", 0, 0x1a, 7342), Vec::<u32>::new(), "nothing locked, nothing read");
    }

    /// The dev numbers as stat gives them, split as the kernel prints them:
    /// this disk's 66306 is `103:02`, /run's 26 is `00:1a`.
    #[test]
    fn a_device_number_splits_into_major_and_minor() {
        assert_eq!(dev_parts(66306), (0x103, 0x02));
        assert_eq!(dev_parts(26), (0, 0x1a));
        // glibc's makedev, for numbers past the old 8+8 bits.
        let makedev = |major: u64, minor: u64| {
            ((major & 0xfff) << 8) | ((major & !0xfff) << 32) | (minor & 0xff) | ((minor & !0xff) << 12)
        };
        assert_eq!(dev_parts(makedev(0x1234, 0x56789)), (0x1234, 0x56789));
    }

    /// The waiter is the HELPER's when its cgroup is the helper's unit
    /// (another rebuild's own waiters, or the nightly update waiting behind
    /// our build, are not our wait).
    #[test]
    fn the_helper_is_known_by_its_unit_cgroup() {
        assert!(cgroup_of_unit("0::/system.slice/waverunner-apply.service\n", HELPER_UNIT));
        assert!(cgroup_of_unit("0::/../../system.slice/waverunner-apply.service\n", HELPER_UNIT), "seen from a container");
        assert!(cgroup_of_unit("12:pids:/system.slice/x.service\n1:name=systemd:/system.slice/waverunner-apply.service\n", HELPER_UNIT));
        assert!(!cgroup_of_unit("0::/system.slice/golem-autoupdate.service\n", HELPER_UNIT));
        assert!(!cgroup_of_unit("0::/system.slice/not-waverunner-apply.service\n", HELPER_UNIT));
        assert!(!cgroup_of_unit("0::/user.slice/user-1000.slice/session-2.scope\n", HELPER_UNIT));
        assert!(!cgroup_of_unit("", HELPER_UNIT));
    }

    /// The system's list of what it left out is a name a line, whole names
    /// only: "logseq" on it says nothing about "logseq-extra".
    #[test]
    fn a_program_the_system_skipped_is_not_installed() {
        let list = "logseq\nkdePackages.glaxnimate\n  sublime4  \n\n";
        assert!(skipped_in(list, "logseq"));
        assert!(skipped_in(list, "kdePackages.glaxnimate"));
        assert!(skipped_in(list, "sublime4"), "spaces around a name are not the name");
        assert!(!skipped_in(list, "logseq-extra"));
        assert!(!skipped_in(list, "glaxnimate"));
        assert!(!skipped_in("", "logseq"), "no list (an older system): nothing is skipped");
    }

    /// A batch that built: the installs the system left out are not done,
    /// and theirs are the lines to take off the list. A removal is never
    /// "skipped", nor an install that already failed.
    #[test]
    fn a_batch_says_which_of_its_programs_did_not_come() {
        let op = |attr: &str, install| BatchOp { attr: attr.to_owned(), install };
        let ops = [op("vlc", true), op("logseq", true), op("sublime4", false), op("natron", true)];
        let mut results = [true, true, true, false];
        let left_out = mark_skipped(&ops, &mut results, "logseq\nsublime4\nnatron\n");
        assert_eq!(left_out, ["logseq"]);
        assert_eq!(results, [true, false, true, false]);
        let mut all = [true, true, true, true];
        assert!(mark_skipped(&ops, &mut all, "").is_empty(), "no list: every result stands");
        assert_eq!(all, [true; 4]);
    }

    #[test]
    fn valid_attr_charset() {
        assert!(is_valid_attr("vlc"));
        assert!(is_valid_attr("kdePackages.kdenlive"));
        assert!(is_valid_attr("ardour_8"));
        assert!(is_valid_attr("telegram-desktop"));
        assert!(!is_valid_attr(""));
        assert!(!is_valid_attr(".hidden"));
        assert!(!is_valid_attr("foo bar"));
        assert!(!is_valid_attr("evil; rm -rf"));
        assert!(!is_valid_attr("a=b"));
        assert!(!is_valid_attr("import ./x.nix"));
    }

    #[test]
    fn parse_drops_junk_sorts_and_dedups() {
        let text = "\
# a comment\n\
vlc\n\
  audacity  \n\
vlc\n\
kdePackages.kdenlive # inline comment\n\
bad name\n\
evil; rm\n\
\n";
        // Comments/blank/invalid dropped; dups collapse; sorted.
        assert_eq!(
            parse_list(text),
            vec![
                "audacity".to_string(),
                "kdePackages.kdenlive".to_string(),
                "vlc".to_string(),
            ]
        );
    }

    #[test]
    fn batch_planner_folds_edits_and_honors_fast_paths() {
        let cur = vec!["vlc".to_string(), "mousepad".to_string()];
        let ops = vec![
            BatchOp {
                attr: "gimp".into(),
                install: true,
            }, // new install → edit
            BatchOp {
                attr: "vlc".into(),
                install: false,
            }, // uninstall present → edit
            BatchOp {
                attr: "mousepad".into(),
                install: true,
            }, // already in list…
            BatchOp {
                attr: "krita".into(),
                install: false,
            }, // …and already absent
        ];
        // With a covering run: the last two are F9 fast-trues.
        let (list, actions) = plan_batch(&cur, &ops, true);
        assert_eq!(list, vec!["mousepad".to_string(), "gimp".to_string()]);
        assert_eq!(
            actions,
            vec![
                BatchAction::Ride,
                BatchAction::Ride,
                BatchAction::Fast(true),
                BatchAction::Fast(true),
            ]
        );
        // Without a covering run: everyone rides (declared-but-unapplied
        // must join the rebuild, same as the single-op F9 rule).
        let (_, actions) = plan_batch(&cur, &ops, false);
        assert!(actions.iter().all(|a| *a == BatchAction::Ride));
    }

    #[test]
    fn batch_planner_folds_conflicting_ops_in_order() {
        // install X then uninstall X in one batch: last op wins the list.
        let ops = vec![
            BatchOp {
                attr: "gimp".into(),
                install: true,
            },
            BatchOp {
                attr: "gimp".into(),
                install: false,
            },
        ];
        let (list, actions) = plan_batch(&[], &ops, true);
        assert!(list.is_empty());
        assert_eq!(actions, vec![BatchAction::Ride, BatchAction::Ride]);
    }

    #[test]
    fn render_round_trips_through_parse() {
        let attrs = vec!["vlc".to_string(), "audacity".to_string()];
        let rendered = render_list(&attrs);
        assert!(rendered.starts_with('#'), "keeps a header comment");
        assert_eq!(
            parse_list(&rendered),
            vec!["audacity".to_string(), "vlc".to_string()]
        );
    }
}

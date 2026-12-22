//! Best-effort JSON persistence shared by every on-disk store (usage,
//! pins, grid order, groups, managed packages).
//!
//! One implementation so every store behaves the same way: reads treat
//! a missing or unparsable file as empty (never fatal), and writes are
//! atomic (temp file + rename, parent dirs created) so a crash mid-write
//! can't truncate a store. Failures are logged under the store's tag and
//! swallowed — the in-memory state is always correct for the running
//! session.

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;
use tracing::warn;

/// Path of a file in the daemon's XDG data directory
/// (`$XDG_DATA_HOME/waverunner/`, falling back to `~/.local/share/...`).
/// Every on-disk store keys its file off this.
pub fn data_path(file_name: &str) -> PathBuf {
    let base = std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share")
        });
    base.join("waverunner").join(file_name)
}

/// Restrict the daemon's state dirs to their owner (0700), best-effort,
/// once at startup: the stores hold clipboard text and notification
/// bodies — no other account's business on a shared machine. Individual
/// files inherit the umask (0644 typically); the directory bit is the
/// reliable gate, and it also covers side dirs (notif-images,
/// clipboard-previews) in one stroke.
pub fn harden_state_dirs() {
    use std::os::unix::fs::PermissionsExt;
    let config = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config")
        })
        .join("waverunner");
    let data = data_path("");
    for dir in [data, config] {
        if !dir.is_dir() {
            continue;
        }
        if let Err(e) = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)) {
            warn!("cannot restrict {dir:?} to 0700: {e}");
        }
    }
}

/// Parse `path` as JSON. Missing → `None`, quietly (first run).
/// Malformed → the original is PRESERVED beside the store as
/// `<name>.corrupt-<epoch>` and `None` is returned. Never silently
/// discard: with the old behavior the next write destroyed the user's
/// data under a fresh default (the dev box lost its whole grid order to
/// exactly this, 2026-09-03 — `apps-order.json.bak-…-shredded`). A
/// schema change that stops parsing an old store lands here too, which
/// is the right call: preserve, start clean, leave the bytes for rescue.
/// The rescue is loud so the DockMenu aging check can collect it.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let rescue = sibling(path, &format!(".corrupt-{secs}"));
            match std::fs::rename(path, &rescue) {
                Ok(()) => {
                    warn!("{path:?} is corrupt ({e}); preserved as {rescue:?}, starting empty")
                }
                Err(re) => warn!(
                    "{path:?} is corrupt ({e}); rescue rename failed too ({re}); starting empty"
                ),
            }
            None
        }
    }
}

/// `path` with `suffix` APPENDED to its file name (`foo.json` →
/// `foo.json<suffix>`) — unlike `with_extension`, which would substitute
/// the extension and let two stores differing only by extension collide.
/// `.<pid>-<n>.tmp`: no two writes of this process, on any thread, nor two
/// processes, share a temp file. Ends in `.tmp`, which a folder's sweep
/// leaves alone while it is fresh (`is_fresh_tmp`).
fn tmp_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(".{}-{n}.tmp", std::process::id())
}

/// A write still on its way: a `.tmp` file younger than `TMP_FRESH`. A sweep
/// that deletes what nothing names must leave these alone (the rename that
/// names them has not happened yet); an older one is a write that died.
pub fn is_fresh_tmp(entry: &std::fs::DirEntry) -> bool {
    const TMP_FRESH: std::time::Duration = std::time::Duration::from_secs(60);
    if !entry.file_name().to_string_lossy().ends_with(".tmp") {
        return false;
    }
    entry
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_none_or(|age| age < TMP_FRESH)
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Serialize `value` (pretty, for hand-inspection) and write it
/// atomically to `path`.
pub fn write_json(tag: &str, path: &Path, value: &impl Serialize) {
    match serde_json::to_string_pretty(value) {
        Ok(json) => write_text(tag, path, &json),
        Err(e) => warn!("{tag}: serialize failed: {e}"),
    }
}

/// Best-effort atomic write (temp + rename), creating parent dirs.
pub fn write_text(tag: &str, path: &Path, contents: &str) {
    write_bytes(tag, path, contents.as_bytes());
}

/// Best-effort atomic binary write (temp + rename), creating parent dirs — for
/// non-text stores like the notification image cache.
pub fn write_bytes(tag: &str, path: &Path, bytes: &[u8]) {
    if let Some(dir) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            warn!("{tag}: cannot create {dir:?}: {e}");
            return;
        }
    }
    // Appended, not substituted (`foo.json` → `foo.json.<n>.tmp`): with
    // `with_extension`, stores differing only by extension would share
    // one temp name. And a name of its own for each write (NOTIF-6,
    // 2026-12-20): the loop and a worker wrote the same notification
    // picture at once through one `.tmp`, and the first rename took the
    // second's file away ("cannot write … No such file or directory").
    let tmp = sibling(path, &tmp_suffix());
    let write = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = write {
        warn!("{tag}: cannot write {path:?}: {e}");
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_tolerates_garbage() {
        let dir = std::env::temp_dir().join("waverunner-persist-test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("store.json");
        write_json("test", &path, &vec!["a".to_string(), "b".to_string()]);
        let back: Option<Vec<String>> = read_json(&path);
        assert_eq!(back, Some(vec!["a".to_string(), "b".to_string()]));
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(read_json::<Vec<String>>(&path), None);
        // The corrupt original is PRESERVED beside the store, and the
        // store path itself is now free (a rewrite starts clean).
        assert!(!path.exists(), "corrupt store should be renamed away");
        let rescued: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("store.json.corrupt-")
            })
            .collect();
        assert_eq!(rescued.len(), 1, "exactly one rescue file");
        assert_eq!(
            std::fs::read_to_string(rescued[0].path()).unwrap(),
            "not json",
            "rescue preserves the original bytes"
        );
        // A missing store stays quiet (no rescue spawned).
        assert_eq!(read_json::<Vec<String>>(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_write_has_a_temp_name_of_its_own() {
        let (a, b) = (tmp_suffix(), tmp_suffix());
        assert_ne!(a, b);
        for s in [&a, &b] {
            assert!(s.starts_with(&format!(".{}-", std::process::id())), "{s}");
            assert!(s.ends_with(".tmp"), "{s}");
        }
    }

    /// NOTIF-6: two threads writing the same file at once each land their
    /// bytes; neither loses its temp file to the other's rename.
    #[test]
    fn two_writers_of_one_file_both_succeed() {
        let dir = std::env::temp_dir().join(format!("waverunner-persist-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("same.raw");
        let bytes = vec![7u8; 256 * 1024];
        for _ in 0..50 {
            let _ = std::fs::remove_file(&path);
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| {
                        let tmp = sibling(&path, &tmp_suffix());
                        std::fs::create_dir_all(&dir).unwrap();
                        std::fs::write(&tmp, &bytes).unwrap();
                        std::fs::rename(&tmp, &path).expect("each writer renames its own temp file");
                    });
                }
            });
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 1, "no temp file left behind: {left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_fresh_temp_file_is_spared_and_an_old_one_is_not() {
        let dir = std::env::temp_dir().join(format!("waverunner-persist-fresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.raw.1-2.tmp"), b"x").unwrap();
        std::fs::write(dir.join("old.raw.1-3.tmp"), b"x").unwrap();
        std::fs::write(dir.join("b.raw"), b"x").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        std::fs::File::options()
            .write(true)
            .open(dir.join("old.raw.1-3.tmp"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let mut spared: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(is_fresh_tmp)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        spared.sort();
        assert_eq!(spared, ["a.raw.1-2.tmp"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tmp_name_is_appended_not_substituted() {
        assert_eq!(
            sibling(Path::new("/a/b/foo.json"), ".tmp"),
            PathBuf::from("/a/b/foo.json.tmp")
        );
        assert_eq!(
            sibling(Path::new("/a/b/foo.rgba"), ".tmp"),
            PathBuf::from("/a/b/foo.rgba.tmp")
        );
    }
}

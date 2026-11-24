//! "THE OWNER IS BUSY", said to the system while a window fills the screen
//! (a game, a film): the update jobs that run by themselves wait for it to
//! end (Golem's `system/Modular/base/update-wait.nix`).
//!
//! What is said is one file, `$XDG_RUNTIME_DIR/standard/busy`: touched when
//! the window with the focus goes fullscreen, then every half minute for as
//! long as it stays so AND a screen is on, and removed when it ends. The
//! system reads one thing of it — that a plain file is there, touched in the
//! last two minutes — so a dock that dies says nothing soon after, and a
//! screen gone dark (nobody there: a film left paused) frees the machine to
//! update and to sleep.
//!
//! Nothing here runs at rest: the keeper thread lives only as long as the
//! spell it keeps.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use tracing::{debug, warn};

/// How often the file is touched. The system takes one older than two
/// minutes for none: three touches missed in a row.
const EVERY: Duration = Duration::from_secs(30);

static BUSY: AtomicBool = AtomicBool::new(false);
/// Whether the keeper thread lives. Its own leaving is decided under this
/// lock, so a spell that begins while it leaves always finds or starts one.
static KEEPER: Mutex<bool> = Mutex::new(false);

/// Where it is said. `None` in a test rig (the nested dock shares the
/// session's runtime folder: its windows are nobody's game), or with no
/// runtime folder.
fn file() -> Option<PathBuf> {
    if std::env::var_os("GOLEM_RIG").is_some() {
        return None;
    }
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("standard/busy"))
}

fn touch(file: &Path) {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(file, b"") {
        debug!("busy: could not touch {}: {e}", file.display());
    }
}

fn clear(file: &Path) {
    let _ = std::fs::remove_file(file);
}

/// The window with the focus fills the screen, or stopped doing so.
pub(crate) fn set(on: bool) {
    if BUSY.swap(on, Ordering::SeqCst) == on {
        return;
    }
    let Some(file) = file() else {
        return;
    };
    if !on {
        // (The keeper sees it at its next turn and leaves.)
        clear(&file);
        return;
    }
    touch(&file);
    let Ok(mut alive) = KEEPER.lock() else {
        return;
    };
    if *alive {
        return;
    }
    let keeper = std::thread::Builder::new().name("busy".into()).spawn(move || loop {
        std::thread::sleep(EVERY);
        {
            let Ok(mut alive) = KEEPER.lock() else {
                return;
            };
            if !BUSY.load(Ordering::SeqCst) {
                *alive = false;
                return;
            }
        }
        // A screen that is on: somebody is there. All dark, and the spell is
        // nobody's: the file goes, and comes back with the screens.
        if crate::hypr::any_screen_on() {
            touch(&file);
        } else {
            clear(&file);
        }
    });
    match keeper {
        Ok(_) => *alive = true,
        Err(e) => warn!("busy: no keeper thread ({e}); the system is told for two minutes only"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the system reads: a plain file, there while the spell lasts.
    #[test]
    fn the_file_is_touched_and_cleared() {
        let dir = std::env::temp_dir().join(format!("waverunner-busy-test-{}", std::process::id()));
        let file = dir.join("standard/busy");
        touch(&file);
        let meta = std::fs::symlink_metadata(&file).expect("touched");
        assert!(meta.is_file() && meta.len() == 0);
        touch(&file);
        clear(&file);
        assert!(!file.exists());
        clear(&file);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

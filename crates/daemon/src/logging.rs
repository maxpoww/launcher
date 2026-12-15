//! Where the daemon's log goes: stderr, as ever, and a file of this
//! session's, because the daemon Hyprland starts at login has a stderr
//! nobody can read (it is not the journal). Every `waverunner-ctl debug-*`
//! verb answers through this log, so without the file the live daemon
//! could only be driven blind.

use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Mutex;

use tracing_subscriber::fmt::MakeWriter;

/// Environment override of the file; empty to have no file.
const LOG_ENV: &str = "WAVERUNNER_LOG";

/// The default: `$XDG_STATE_HOME/waverunner/daemon.log`.
fn default_path() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(state.join("waverunner").join("daemon.log"))
}

/// Writes every line to stderr and, when it could be opened, the file.
pub struct Tee {
    file: Option<Mutex<File>>,
}

impl Tee {
    /// Open (truncating) the session's log file; stderr-only if it cannot
    /// be. The run before keeps its log as `<file>.1` ([`keep_previous`]).
    /// The path is printed to stderr once so a reader at a terminal knows
    /// where the rest goes.
    pub fn open() -> Self {
        let path = match std::env::var_os(LOG_ENV) {
            Some(p) if p.is_empty() => None,
            Some(p) => Some(PathBuf::from(p)),
            None => default_path(),
        };
        let file = path.and_then(|p| {
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir).ok()?;
            }
            keep_previous(&p);
            let file = File::create(&p).ok()?;
            eprintln!("waverunner: logging to {}", p.display());
            Some(Mutex::new(file))
        });
        Self { file }
    }
}

/// The last run's log kept beside the new one as `<file>.1` (one run back).
/// A start truncated it, and with it the only account of what the dock did
/// before a restart or a reboot (2026-11-30: the battery's countdown before a
/// hibernate loop, gone with the next boot's start). An empty log is not kept.
fn keep_previous(path: &std::path::Path) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 0) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        let _ = std::fs::rename(path, PathBuf::from(old));
    }
}

/// One write handle: stderr plus the locked file.
pub struct TeeWriter<'a> {
    file: Option<&'a Mutex<File>>,
}

impl Write for TeeWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stderr().write_all(buf);
        if let Some(file) = self.file {
            if let Ok(mut f) = file.lock() {
                let _ = f.write_all(buf);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stderr().flush();
        if let Some(file) = self.file {
            if let Ok(mut f) = file.lock() {
                let _ = f.flush();
            }
        }
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Tee {
    type Writer = TeeWriter<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        TeeWriter {
            file: self.file.as_ref(),
        }
    }
}

/// What `f` says in the log, a line each as the daemon writes them (level
/// and all, no colours) — for a test of what the log says, and how loud.
/// Only this thread's lines: the tests run side by side.
#[cfg(test)]
pub(crate) fn said_while(f: impl FnOnce()) -> String {
    #[derive(Clone, Default)]
    struct Lines(std::sync::Arc<Mutex<Vec<u8>>>);
    impl Write for Lines {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .finish();
    tracing::subscriber::with_default(subscriber, f);
    let bytes = lines.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A start keeps the run before's log as `.1` (replacing an older one),
    /// and an empty log is not worth keeping.
    #[test]
    fn the_previous_log_is_kept() {
        let dir = std::env::temp_dir().join(format!("wr-log-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("daemon.log");
        let one = dir.join("daemon.log.1");
        keep_previous(&log); // no log yet: nothing
        assert!(!one.exists());
        std::fs::write(&log, "run 1\n").unwrap();
        keep_previous(&log);
        assert_eq!(std::fs::read_to_string(&one).unwrap(), "run 1\n");
        assert!(!log.exists());
        std::fs::write(&log, "run 2\n").unwrap();
        keep_previous(&log);
        assert_eq!(std::fs::read_to_string(&one).unwrap(), "run 2\n");
        std::fs::write(&log, "").unwrap();
        keep_previous(&log);
        assert_eq!(std::fs::read_to_string(&one).unwrap(), "run 2\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

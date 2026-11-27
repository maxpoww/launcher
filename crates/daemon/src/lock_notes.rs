//! THE LOCK SCREEN'S NOTIFICATIONS (the Standard lock screen, 2026-11-27; the
//! study "The Standard lock screen": which apps wrote and how many, never what
//! they wrote). Each notification that arrives is noted — when, and its app's
//! name as the Notifications page shows it (`notif::app_shown`) — a line in
//! `$XDG_RUNTIME_DIR/golem/notified` (`<ms since 1970>\t<app>`), the newest
//! `KEEP` kept. Golem's `golem-lock-feed` counts the lines that came since the
//! screen locked and the lock screen shows "Signal · 3". No text, no title:
//! the file says what a locked screen may say.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Lines kept: more than any lock screen shows (four apps).
const KEEP: usize = 100;

/// A notification arrived from `app`.
pub(crate) fn arrived(app: &str) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let path = Path::new(&dir).join("golem").join("notified");
    if let Err(e) = note(&path, ms, app) {
        tracing::debug!("lock notes: {e}");
    }
}

fn note(path: &Path, ms: u128, app: &str) -> std::io::Result<()> {
    let app: String = app.chars().filter(|c| !c.is_control()).take(48).collect();
    let app = app.trim();
    if app.is_empty() {
        return Ok(());
    }
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<&str> = old.lines().filter(|l| !l.is_empty()).collect();
    let line = format!("{ms}\t{app}");
    lines.push(&line);
    let from = lines.len().saturating_sub(KEEP);
    let mut text = lines[from..].join("\n");
    text.push('\n');
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    std::fs::write(&part, text)?;
    std::fs::rename(&part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_an_arrival_the_newest_kept_and_nothing_but_the_name() {
        let dir = std::env::temp_dir().join(format!("lock-notes-{}", std::process::id()));
        let path = dir.join("golem").join("notified");
        let _ = std::fs::remove_dir_all(&dir);
        note(&path, 1, "Signal").unwrap();
        note(&path, 2, "Mail\tBox\nx").unwrap();
        note(&path, 3, "   ").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "1\tSignal\n2\tMailBoxx\n");
        for i in 0..150 {
            note(&path, 10 + i, "Chat").unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), KEEP);
        assert!(text.ends_with("159\tChat\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

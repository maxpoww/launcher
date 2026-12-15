//! SCREEN RECORDING (the plan's F3.3): the screen the keyboard is on,
//! recorded into Videos → Screencasts until it is stopped.
//!
//! One verb, `waverunner-ctl record` (Golem binds it to Ctrl+Print, beside
//! the screenshot keys): the first press starts, the next one stops. While it
//! runs it is THE CARD'S PILL's (Max, 2026-12-10: *"todo esto quiero que
//! sean pills, que la píldora madre 'mute'"*, `card/moments.rs`): the card's
//! pill turns into "Recording the screen", and that into a pill of its own
//! beside it — the red dot and how long it has run; a click stops it. (It
//! was a task on the bar's task pill until then.)
//!
//! The recorder is `wf-recorder` (Golem's home layer brings it;
//! `WAVERUNNER_WF_RECORDER` names another). The key records one whole
//! screen, no sound; the capture tool (`capture.rs`) hands it a part of one
//! (a region, a window's rectangle: [`Aim::Area`]) and sound when asked. It is
//! ended with SIGINT, which is how it closes its file properly, and it ends
//! with the dock (PDEATHSIG, as the card's voice recorder does): a recorder
//! left alone would fill the disk with a film nobody asked for.
//!
//! When it is over its pill says so in place — "Saved", a click opens the
//! folder — and goes home into the card's (it was a notification). A
//! recorder that ends by itself (no screen to capture, no encoder) is said
//! too, and the empty file is not left behind; one that cannot start is the
//! card's pill's warning.
//!
//! Pointer-free: `record [toggle|start|stop|state]`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use tracing::{info, warn};

use crate::App;

/// A film shorter than this many bytes is not a film (a header, or nothing).
const EMPTY: u64 = 2048;
/// How long the recorder gets to close its file before it is killed.
const CLOSE_WITHIN: Duration = Duration::from_secs(8);

/// When the running recording began (none: not recording). The card's
/// Captures page reads it as it draws; only the loop writes it.
static SINCE: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

fn since_set(at: Option<Instant>) {
    if let Ok(mut s) = SINCE.lock() {
        *s = at;
    }
}

/// How long the screen has been recorded, as the pill says it; `None` when
/// it is not being recorded.
pub(crate) fn running_clock() -> Option<String> {
    SINCE.lock().ok().and_then(|s| *s).map(|at| clock(at.elapsed().as_secs()))
}

/// Videos → Screencasts: where the films are kept.
pub(crate) fn films_folder() -> PathBuf {
    folder()
}

/// A recording that is running.
pub(crate) struct Recording {
    child: Child,
    file: PathBuf,
    since: Instant,
}

/// What is recorded (and what a picture is taken of: `capture.rs`): one
/// whole screen by its connector name, or a rectangle of the layout as
/// `grim` and `wf-recorder` take it, `"x,y wxh"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Aim {
    Screen(String),
    Area(String),
}

/// The recorder's program.
fn recorder() -> PathBuf {
    std::env::var_os("WAVERUNNER_WF_RECORDER").map_or_else(|| PathBuf::from("wf-recorder"), PathBuf::from)
}

/// Videos → Screencasts (in Spanish Vídeos → Grabaciones de pantalla), in the
/// owner's own Videos folder.
fn folder() -> PathBuf {
    let home = crate::filer::home();
    let conf = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    let text = std::fs::read_to_string(conf.join("user-dirs.dirs")).unwrap_or_default();
    let videos = crate::filer::user_dir(&text, &home, "VIDEOS").filter(|d| *d != home).unwrap_or_else(|| home.join("Videos"));
    captures_dir(&videos, crate::i18n::trc("Screencasts|folder"), "Screencasts")
}

/// A captures folder named in the owner's language (Max, 2026-12-13: the
/// subfolders in each person's language, not "Screenshots" in a Spanish
/// Imágenes): the one in that language when it is there; else the English one
/// a machine made before (its pictures stay where they are: nothing is moved);
/// else a new one in that language. Golem's `golem-screenshot` keeps the same
/// rule, so the two never split the pictures between two folders.
fn captures_dir(parent: &Path, own: &str, english: &str) -> PathBuf {
    let shown = parent.join(own);
    if shown.is_dir() {
        return shown;
    }
    let before = parent.join(english);
    if before.is_dir() {
        return before;
    }
    shown
}

/// `Screencast 2026-11-16 14-03-21.mp4`: the screenshots' way of naming, in
/// the owner's language ("Grabación de pantalla …").
fn file_name(at: SystemTime) -> String {
    stamped(film_word(), "mp4", at)
}

/// The word a screenshot's FILE begins with, in the owner's language
/// ("Captura de pantalla 2026-12-13 17-56-26.png"; Max, 2026-12-13: the
/// folder was "Capturas de pantalla" and every file in it still said
/// "Screenshot"). Golem's `screenshot` command names its files with the same
/// words, so a folder never holds both.
pub(crate) fn shot_word() -> &'static str {
    crate::i18n::trc("Screenshot|file")
}

/// The same for a screen recording's file ("Grabación de pantalla …").
fn film_word() -> &'static str {
    crate::i18n::trc("Screencast|file")
}

/// Pictures → Screenshots: where the screenshots are kept (Golem's
/// `golem-screenshot` puts them there).
pub(crate) fn shots_folder() -> PathBuf {
    let home = crate::filer::home();
    let conf = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    let text = std::fs::read_to_string(conf.join("user-dirs.dirs")).unwrap_or_default();
    let pictures = crate::filer::user_dir(&text, &home, "PICTURES").filter(|d| *d != home).unwrap_or_else(|| home.join("Pictures"));
    captures_dir(&pictures, crate::i18n::trc("Screenshots|folder"), "Screenshots")
}

/// A REGION OF THE SCREEN as a picture, asked from the card: the owner drags
/// it. The system's own command where there is one (`screenshot region`: the
/// file, the clipboard, its notification); elsewhere the same by hand — the
/// region picked with `slurp`, taken with `grim` into Pictures → Screenshots
/// and put on the clipboard. Blocks until it is taken or given up: never on
/// the loop. Whether a picture was taken.
pub(crate) fn screenshot_region() -> bool {
    let on_path = |name: &str| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()));
    let tool = crate::launch::system_tool("screenshot");
    if on_path(&tool) {
        return Command::new(&tool).arg("region").stdin(Stdio::null()).status().is_ok_and(|s| s.success());
    }
    let Ok(picked) = Command::new("slurp").stdin(Stdio::null()).stderr(Stdio::null()).output() else {
        warn!("record: no slurp to pick a region with");
        return false;
    };
    let region = String::from_utf8_lossy(&picked.stdout).trim().to_owned();
    if !picked.status.success() || region.is_empty() {
        return false; // given up (Escape)
    }
    let dir = shots_folder();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        warn!("record: cannot make {dir:?}: {e}");
        return false;
    }
    let file = dir.join(stamped(shot_word(), "png", SystemTime::now()));
    let taken = Command::new("grim").arg("-g").arg(&region).arg(&file).stdin(Stdio::null()).status().is_ok_and(|s| s.success());
    if !taken || !kept_at_all(&file) {
        return false;
    }
    // (On the clipboard too, as the key's screenshot is.)
    if let Ok(picture) = std::fs::File::open(&file) {
        let _ = Command::new("wl-copy").args(["--type", "image/png"]).stdin(picture).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    info!("record: a screenshot of {region} in {file:?}");
    true
}

/// A file that is there and not empty.
fn kept_at_all(file: &Path) -> bool {
    std::fs::metadata(file).is_ok_and(|m| m.len() > 0)
}

/// `<what> 2026-11-16 14-03-21.<ext>` in local time.
pub(crate) fn stamped(what: &str, ext: &str, at: SystemTime) -> String {
    let secs = at.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    // SAFETY: `localtime_r` fills a caller-owned `tm` from a valid `time_t`.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    format!(
        "{what} {:04}-{:02}-{:02} {:02}-{:02}-{:02}.{ext}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

/// How long it has run, as the pill says it: `0:07`, `12:40`, `1:02:03`.
pub(crate) fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The recorder's command for `aim` into `file`, with the sound that is
/// playing when `sound`.
fn command(aim: &Aim, sound: bool, file: &Path) -> Command {
    let mut cmd = Command::new(recorder());
    // -y: never ask on its input; yuv420p: a film every player opens.
    cmd.arg("-y");
    match aim {
        Aim::Screen(screen) => cmd.arg("-o").arg(screen),
        Aim::Area(area) => cmd.arg("-g").arg(area),
    };
    if sound {
        cmd.arg("--audio");
    }
    cmd.arg("-x").arg("yuv420p").arg("-f").arg(file);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: `prctl` is async-signal-safe and touches nothing of ours.
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            // (As a full word: see the card's voice recorder.)
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGINT as libc::c_ulong);
            Ok(())
        });
    }
    cmd
}

/// Whether there is a film in `file`; an empty one is taken away.
fn kept(file: &Path) -> bool {
    let size = std::fs::metadata(file).map_or(0, |m| m.len());
    if size < EMPTY {
        let _ = std::fs::remove_file(file);
        return false;
    }
    true
}

impl App {
    /// `waverunner-ctl record [toggle|start|stop|state]`.
    pub(crate) fn record_command(&mut self, what: &str) -> String {
        match what.trim() {
            "" | "toggle" => {
                if self.recording.is_some() {
                    self.record_stop();
                } else {
                    self.record_start();
                }
            }
            "start" => {
                if self.recording.is_none() {
                    self.record_start();
                }
            }
            "stop" => self.record_stop(),
            "state" => {}
            _ => return "record [toggle|start|stop|state]".to_owned(),
        }
        match &self.recording {
            Some(r) => format!("recording {} ({})", r.file.display(), clock(r.since.elapsed().as_secs())),
            None => "not recording".to_owned(),
        }
    }

    /// The key's recording: the whole screen the keyboard is on, with the
    /// sound when Controls → Screenshots → Screen recording says With sound.
    fn record_start(&mut self) {
        let screen = match crate::hypr::focused_monitor() {
            Ok(m) => m.name,
            Err(e) => {
                warn!("record: no screen to record ({e:#})");
                self.card_moment_record_failed();
                return;
            }
        };
        self.record_start_at(Aim::Screen(screen), crate::shots_page::ShotChoice::now().sound);
    }

    /// Record `aim` (the capture tool's: a region, a window's rectangle, a
    /// screen), with the sound when `sound`. One recording at a time.
    pub(crate) fn record_start_at(&mut self, aim: Aim, sound: bool) {
        if self.recording.is_some() {
            return;
        }
        let dir = folder();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            warn!("record: cannot make {dir:?}: {e}");
            self.card_moment_record_failed();
            return;
        }
        let file = dir.join(file_name(SystemTime::now()));
        let child = match command(&aim, sound, &file).spawn() {
            Ok(child) => child,
            Err(e) => {
                warn!("record: the recorder did not start ({:?}): {e}", recorder());
                self.card_moment_record_failed();
                return;
            }
        };
        info!("record: recording {aim:?} (sound: {sound}) into {file:?}");
        let since = Instant::now();
        since_set(Some(since));
        self.recording = Some(Recording { child, file, since });
        self.card_moment_recording();
        self.record_tick_arm();
    }

    /// Once a second while it runs: the time on the pill, and a recorder
    /// that ended by itself noticed.
    fn record_tick_arm(&mut self) {
        use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
        let armed = self.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, app: &mut App| {
            let Some(rec) = app.recording.as_mut() else {
                return TimeoutAction::Drop;
            };
            match rec.child.try_wait() {
                Ok(None) => {
                    app.card_live_tick();
                    TimeoutAction::ToDuration(Duration::from_secs(1))
                }
                ended => {
                    warn!("record: the recorder ended by itself ({ended:?})");
                    since_set(None);
                    if let Some(rec) = app.recording.take() {
                        // (What it made before it ended is the owner's.)
                        let folder = kept(&rec.file).then(|| rec.file.parent().map(Path::to_path_buf)).flatten();
                        app.card_live_end(folder);
                    }
                    TimeoutAction::Drop
                }
            }
        });
        if let Err(e) = armed {
            warn!("record: cannot count the recording's time ({e})");
        }
    }

    /// Stop and keep: the recorder closes its file off the loop, then the
    /// card's pill says where the film is.
    fn record_stop(&mut self) {
        let Some(Recording { mut child, file, since }) = self.recording.take() else {
            return;
        };
        since_set(None);
        info!("record: stopped after {} s", since.elapsed().as_secs());
        self.card_live_saving();
        // SAFETY: a signal to a child of ours, by its pid.
        unsafe {
            libc::kill(child.id() as libc::pid_t, libc::SIGINT);
        }
        // (No word from the closing — no thread could be made for it —: the
        // pill says the film as it lies, rather than "Saving…" for ever.)
        let watched = file.clone();
        self.after_ms((CLOSE_WITHIN + Duration::from_secs(3)).as_millis() as u64, move |app| {
            if app.card_live_saving_still() {
                warn!("record: no word from the recorder's closing; the film said as it lies");
                app.card_live_end(kept(&watched).then(|| watched.parent().map(Path::to_path_buf)).flatten());
            }
        });
        self.desktop_off_loop(
            move || {
                let until = Instant::now() + CLOSE_WITHIN;
                loop {
                    match child.try_wait() {
                        Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
                        Ok(None) => {
                            warn!("record: the recorder did not close its file in time");
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                        _ => break,
                    }
                }
                kept(&file).then(|| file.parent().map(Path::to_path_buf)).flatten()
            },
            |app, folder| app.card_live_end(folder),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_captures_folder_is_the_owners_language_unless_an_english_one_is_already_there() {
        let base = std::env::temp_dir().join(format!("captures-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // Nothing yet: the owner's language.
        assert_eq!(captures_dir(&base, "Capturas de pantalla", "Screenshots"), base.join("Capturas de pantalla"));
        // A machine from before: its English folder goes on (nothing moved).
        std::fs::create_dir(base.join("Screenshots")).unwrap();
        assert_eq!(captures_dir(&base, "Capturas de pantalla", "Screenshots"), base.join("Screenshots"));
        // Once the owner's own exists (made or renamed by hand), that one.
        std::fs::create_dir(base.join("Capturas de pantalla")).unwrap();
        assert_eq!(captures_dir(&base, "Capturas de pantalla", "Screenshots"), base.join("Capturas de pantalla"));
        // English: the same name both ways.
        assert_eq!(captures_dir(&base, "Screenshots", "Screenshots"), base.join("Screenshots"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_time_reads_as_a_clock() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(7), "0:07");
        assert_eq!(clock(760), "12:40");
        assert_eq!(clock(3723), "1:02:03");
    }

    /// Max, 2026-12-13: the folder was "Capturas de pantalla" and the file in
    /// it "Screenshot 2026-12-13 17-56-26.png". A capture's file begins with
    /// its word in the owner's language — the very words Golem's `screenshot`
    /// command names its files with — and the rest of its name is as ever.
    #[test]
    fn a_captures_file_is_named_in_the_owners_language() {
        type Table = std::collections::HashMap<String, String>;
        let read = |text: &str| -> Table { serde_json::from_str(text).expect("the catalogue parses") };
        let es = read(include_str!("../assets/i18n/es.json"));
        let mut es_es = es.clone();
        es_es.extend(read(include_str!("../assets/i18n/es_ES.json")));
        let pt = read(include_str!("../assets/i18n/pt.json"));
        let mut pt_pt = pt.clone();
        pt_pt.extend(read(include_str!("../assets/i18n/pt_PT.json")));
        let tables: [(&str, Table, &str, &str); 7] = [
            ("es", es, "Captura de pantalla", "Grabación de pantalla"),
            ("es_ES", es_es, "Captura de pantalla", "Grabación de pantalla"),
            ("fr", read(include_str!("../assets/i18n/fr.json")), "Capture d’écran", "Enregistrement d’écran"),
            ("de", read(include_str!("../assets/i18n/de.json")), "Bildschirmfoto", "Bildschirmaufzeichnung"),
            ("it", read(include_str!("../assets/i18n/it.json")), "Schermata", "Registrazione dello schermo"),
            ("pt", pt, "Captura de tela", "Gravação de tela"),
            ("pt_PT", pt_pt, "Captura de ecrã", "Gravação de ecrã"),
        ];
        for (tag, table, shot, film) in &tables {
            assert_eq!(table.get("Screenshot|file").map(String::as_str), Some(*shot), "{tag}");
            assert_eq!(table.get("Screencast|file").map(String::as_str), Some(*film), "{tag}");
        }
        // English keeps its words (the tests speak it).
        assert_eq!((shot_word(), film_word()), ("Screenshot", "Screencast"));
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_794_800_000);
        let name = stamped("Captura de pantalla", "png", at);
        assert!(name.starts_with("Captura de pantalla 20") && name.ends_with(".png"), "{name}");
        assert_eq!(name.len(), "Captura de pantalla 2026-11-16 14-03-21.png".len());
        assert_eq!(stamped("Grabación de pantalla", "mp4", at).trim_start_matches("Grabación de pantalla"), file_name(at).trim_start_matches("Screencast"));
    }

    #[test]
    fn a_film_is_named_as_the_screenshots_are() {
        let name = file_name(SystemTime::UNIX_EPOCH + Duration::from_secs(1_794_800_000));
        assert!(name.starts_with("Screencast 20") && name.ends_with(".mp4"), "{name}");
        assert_eq!(name.len(), "Screencast 2026-11-16 14-03-21.mp4".len());
        assert!(!name.contains(':'), "no colon: a stick's filesystem refuses it");
    }

    #[test]
    fn an_empty_film_is_not_left_behind() {
        let dir = std::env::temp_dir().join(format!("wr-record-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (empty, film) = (dir.join("empty.mp4"), dir.join("film.mp4"));
        std::fs::write(&empty, b"").unwrap();
        std::fs::write(&film, vec![0u8; 4096]).unwrap();
        assert!(!kept(&empty) && !empty.exists());
        assert!(kept(&film) && film.exists());
        assert!(!kept(&dir.join("never-made.mp4")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_recorder_is_asked_for_one_screen_and_never_asks_back() {
        let args = |cmd: Command| cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<String>>();
        let cmd = command(&Aim::Screen("HDMI-A-1".into()), false, Path::new("/tmp/x.mp4"));
        assert_eq!(args(cmd), ["-y", "-o", "HDMI-A-1", "-x", "yuv420p", "-f", "/tmp/x.mp4"]);
    }

    #[test]
    fn a_part_of_the_screen_is_asked_by_its_rectangle_and_sound_only_when_wanted() {
        let args = |cmd: Command| cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<String>>();
        let cmd = command(&Aim::Area("10,20 640x480".into()), true, Path::new("/tmp/x.mp4"));
        assert_eq!(args(cmd), ["-y", "-g", "10,20 640x480", "--audio", "-x", "yuv420p", "-f", "/tmp/x.mp4"]);
        let cmd = command(&Aim::Area("0,0 2x2".into()), false, Path::new("/tmp/x.mp4"));
        assert!(!args(cmd).contains(&"--audio".to_owned()));
    }
}

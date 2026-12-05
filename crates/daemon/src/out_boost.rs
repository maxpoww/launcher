//! TWO OUTPUTS AT ONCE: each one's own level, past 100 % (Max, 2026-12-05: a
//! screen's speakers at their loudest beside a Bluetooth speaker were hardly
//! heard — "we need this to work on many different devices").
//!
//! A level up to 100 % is the output's own volume (`wpctl`). Past it — up to
//! [`MAX`] — the volume stays whole and the output's node gets a graph of its
//! own, `audioconvert.filter-graph.2` (after graph 0, Golem's model tuning,
//! and graph 1, the equalizer): the gain (the level cubed, as a volume is)
//! into a SOFT LIMITER, `y = x / (1 + x⁴)^¼`, made of PipeWire's builtin
//! parts only (they run in the sound's own thread; its ffmpeg limiter must
//! not). Quiet sound gets the whole gain, loud sound bends into the top and
//! never passes it: measured with a full-scale tone at 8× → 0.9999, a quarter
//! one → 0.985, and at 1× the quarter one untouched (0.2497).
//!
//! The parts' names are the node's own namespace (the equalizer's `pre`,
//! `b1`… live there too): ours begin `lim_`.
//!
//! What the hand chose is kept an output (its node name) in
//! `$XDG_STATE_HOME/waverunner/out-levels.json` and given back when it plays
//! as one of two again; the graph is taken off when the two end.
//!
//! THE ECHO. PipeWire holds each of the two back by what the other says it
//! takes (combine.latency-compensate), and a Bluetooth speaker says less than
//! it takes: Max's JBL Clip 5 said 145 ms and took 98 ms more (measured with
//! the microphone, a chirp through each: the screen came 98 and 112 ms early;
//! with the JBL's `latencyOffsetNsec` at 98 ms: +7, +2, −2 ms). How much later
//! than it says an output is, is kept an output in
//! `$XDG_STATE_HOME/waverunner/out-delays.json` (node name → ms) and told to
//! its node when it plays as one of two. The measuring is out_align.rs (the
//! output page's "Align the two").

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// The highest level (200 %: eight times the sound's size).
pub(crate) const MAX: f32 = 2.0;
/// Near 100 % the hand means 100 %.
const SNAP: f32 = 0.03;

/// The level a place on the track (0..1) means.
pub(crate) fn level_at(track: f32) -> f32 {
    let level = track.clamp(0.0, 1.0) * MAX;
    if (level - 1.0).abs() <= SNAP {
        1.0
    } else {
        level
    }
}

/// Where a level stands on the track.
pub(crate) fn track_of(level: f32) -> f32 {
    (level / MAX).clamp(0.0, 1.0)
}

/// The graph: the gain, then the limiter.
fn graph(mult: f32) -> String {
    format!(
        "{{ nodes = [ \
         {{ type = builtin name = lim_g label = linear control = {{ Mult = {mult:.4} }} }} \
         {{ type = builtin name = lim_sq label = mult }} \
         {{ type = builtin name = lim_q label = mult }} \
         {{ type = builtin name = lim_one label = linear control = {{ Add = 1.0 }} }} \
         {{ type = builtin name = lim_r1 label = sqrt }} \
         {{ type = builtin name = lim_r2 label = sqrt }} \
         {{ type = builtin name = lim_rc label = recip }} \
         {{ type = builtin name = lim_m label = mult }} ] \
         links = [ \
         {{ output = \"lim_g:Out\" input = \"lim_sq:In 1\" }} {{ output = \"lim_g:Out\" input = \"lim_sq:In 2\" }} \
         {{ output = \"lim_g:Out\" input = \"lim_m:In 1\" }} \
         {{ output = \"lim_sq:Out\" input = \"lim_q:In 1\" }} {{ output = \"lim_sq:Out\" input = \"lim_q:In 2\" }} \
         {{ output = \"lim_q:Out\" input = \"lim_one:In\" }} {{ output = \"lim_one:Out\" input = \"lim_r1:In\" }} \
         {{ output = \"lim_r1:Out\" input = \"lim_r2:In\" }} {{ output = \"lim_r2:Out\" input = \"lim_rc:In\" }} \
         {{ output = \"lim_rc:Out\" input = \"lim_m:In 2\" }} ] \
         inputs = [ \"lim_g:In\" ] outputs = [ \"lim_m:Out\" ] }}"
    )
}

/// Whether this run put the graph on a node (its id): one not listed may
/// hold an earlier run's.
static LOADED: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());

/// What `pw-cli set-param <id> Props` is to be told for the node to play at
/// `level`, if anything: the whole graph the first time past 100 %, then its
/// gain alone; at 100 % or under, the graph taken off.
pub(crate) fn params(id: &str, level: f32) -> Option<String> {
    let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    let was = loaded.get(id).copied();
    if level > 1.0 {
        let mult = level.min(MAX).powi(3);
        loaded.insert(id.to_owned(), true);
        Some(if was == Some(true) {
            format!("{{ params = [ \"lim_g:Mult\" {mult:.4} ] }}")
        } else {
            let graph = serde_json::to_string(&graph(mult)).unwrap_or_default();
            format!("{{ params = [ \"audioconvert.filter-graph.2\" {graph} ] }}")
        })
    } else if was == Some(false) {
        None
    } else {
        loaded.insert(id.to_owned(), false);
        Some("{ params = [ \"audioconvert.filter-graph.2\" \"\" ] }".to_owned())
    }
}

// ------------------------------------------------------------ what is kept

fn file() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let state =
        std::env::var_os("XDG_STATE_HOME").map_or_else(|| home.join(".local/state"), PathBuf::from);
    state.join("waverunner").join("out-levels.json")
}

/// The levels chosen, an output's node name each (read at the first ask).
static KEPT: Mutex<Option<BTreeMap<String, f32>>> = Mutex::new(None);

fn with_kept<T>(f: impl FnOnce(&mut BTreeMap<String, f32>) -> T) -> T {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let map = kept.get_or_insert_with(|| {
        std::fs::read_to_string(file())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    });
    f(map)
}

/// The level this output was given as one of two, if any.
pub(crate) fn kept(name: &str) -> Option<f32> {
    with_kept(|m| m.get(name).copied())
        .filter(|l| l.is_finite())
        .map(|l| l.clamp(0.0, MAX))
}

/// The hand gave this output a level (memory only: [`save`] writes it).
pub(crate) fn note(name: &str, level: f32) {
    with_kept(|m| {
        m.insert(name.to_owned(), level);
    });
}

/// Writes what is kept (off the loop: the settings' thread).
pub(crate) fn save() {
    let text = with_kept(|m| serde_json::to_string_pretty(m).unwrap_or_default());
    let path = file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .is_err()
    {
        tracing::warn!("out-boost: could not keep the levels in {}", path.display());
    }
}

/// How much later than it says this output is (ms), if that was measured.
pub(crate) fn late_ms(name: &str) -> Option<u32> {
    with_late(|m| m.get(name).copied()).filter(|ms| *ms <= 1000)
}

static LATE: Mutex<Option<BTreeMap<String, u32>>> = Mutex::new(None);

fn late_file() -> PathBuf {
    file().with_file_name("out-delays.json")
}

fn with_late<T>(f: impl FnOnce(&mut BTreeMap<String, u32>) -> T) -> T {
    let mut late = LATE.lock().unwrap_or_else(|e| e.into_inner());
    let map = late.get_or_insert_with(|| {
        std::fs::read_to_string(late_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    });
    f(map)
}

/// This output was measured (memory only: [`save_late`] writes it).
pub(crate) fn note_late(name: &str, ms: u32) {
    with_late(|m| {
        if ms == 0 {
            m.remove(name);
        } else {
            m.insert(name.to_owned(), ms);
        }
    });
}

/// Writes the measured delays (off the loop: the settings' thread).
pub(crate) fn save_late() {
    let text = with_late(|m| serde_json::to_string_pretty(m).unwrap_or_default());
    let path = late_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path)).is_err() {
        tracing::warn!("out-boost: could not keep the delays in {}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_track_runs_to_twice_and_holds_at_whole() {
        assert_eq!(level_at(0.0), 0.0);
        assert_eq!(level_at(0.5), 1.0);
        assert_eq!(level_at(0.51), 1.0);
        assert!((level_at(0.75) - 1.5).abs() < 1e-6);
        assert_eq!(level_at(1.0), MAX);
        assert_eq!(track_of(1.0), 0.5);
        assert_eq!(track_of(3.0), 1.0);
    }

    #[test]
    fn the_graph_comes_once_then_its_gain_and_goes_once() {
        let whole = params("t1", 2.0).unwrap();
        assert!(whole.contains("audioconvert.filter-graph.2") && whole.contains("Mult = 8.0000"));
        assert_eq!(
            params("t1", 1.5).unwrap(),
            "{ params = [ \"lim_g:Mult\" 3.3750 ] }"
        );
        assert!(params("t1", 1.0).unwrap().ends_with("\"\" ] }"));
        assert_eq!(params("t1", 0.4), None);
        // (A node this run never touched may hold an earlier run's graph.)
        assert!(params("t2", 0.4).is_some());
    }
}

//! PAUSE ON SWITCH (Max, 2026-11-29: "can we pause the sound for 500ms…
//! so the switch cut dont make you loose audio… an option on BT controls,
//! because it will also pause videos"): when the dock moves the sound to
//! another output, what is playing is paused first, the output changed, and
//! it plays again `RESUME_AFTER` once the new output is the default — so the
//! moment of the change is not heard as a cut in the middle of a word.
//!
//! Players are told over MPRIS (the session bus, `busctl`): only the ones
//! that were PLAYING are paused, and only those are played again. The
//! owner's switch is Controls → Bluetooth → "Pause while switching"
//! (`Settings::switch_pause_off`, absent = pause). Everything here blocks:
//! call it off the loop.

use std::process::Command;
use std::time::{Duration, Instant};

use tracing::info;

/// How long after the new output is the default the players start again
/// (500 ms at first; Max, 2026-11-29: "still feels a little slow" — the
/// switch itself takes tens of milliseconds).
const RESUME_AFTER: Duration = Duration::from_millis(150);
/// How long to wait for the new output to become the default.
const SETTLE_WITHIN: Duration = Duration::from_millis(1500);
const MPRIS: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// Whether the owner wants the pause (absent = yes).
pub(crate) fn enabled() -> bool {
    !crate::settings::Settings::load().switch_pause_off
}

fn busctl(args: &[&str]) -> Option<String> {
    let out = Command::new("busctl").arg("--user").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The bus names of the players playing now.
fn playing() -> Vec<String> {
    let Some(list) = busctl(&["list", "--no-legend", "--acquired"]) else { return Vec::new() };
    names_in(&list)
        .into_iter()
        .filter(|n| busctl(&["get-property", n, PATH, PLAYER, "PlaybackStatus"]).is_some_and(|s| s.contains("\"Playing\"")))
        .collect()
}

/// MPRIS players' names in `busctl list` output.
fn names_in(list: &str) -> Vec<String> {
    list.lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|n| n.starts_with(MPRIS))
        .map(str::to_owned)
        .collect()
}

/// Moves the sound with `switch` (true = it was moved), paused around it
/// when the owner wants that. `is_default` says whether the new output is
/// the default yet (polled up to `SETTLE_WITHIN`).
pub(crate) fn around(what: &str, switch: impl FnOnce() -> bool, is_default: impl Fn() -> bool) -> bool {
    let t0 = Instant::now();
    let paused = if enabled() { playing() } else { Vec::new() };
    for n in &paused {
        let _ = busctl(&["call", n, PATH, PLAYER, "Pause"]);
    }
    let t_paused = t0.elapsed().as_millis();
    let moved = switch();
    let t_switched = t0.elapsed().as_millis();
    if moved {
        while !is_default() && t0.elapsed() < SETTLE_WITHIN {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let t_default = t0.elapsed().as_millis();
    if !paused.is_empty() {
        std::thread::sleep(RESUME_AFTER);
        for n in &paused {
            let _ = busctl(&["call", n, PATH, PLAYER, "Play"]);
        }
    }
    info!(
        "switch: {what}: {} — paused {} player(s) by {t_paused} ms, switched by {t_switched} ms, the default by {t_default} ms, playing again by {} ms",
        if moved { "moved" } else { "not moved" },
        paused.len(),
        t0.elapsed().as_millis(),
    );
    moved
}

/// An output picked by hand (its id): moved there on a thread, paused around
/// it.
pub(crate) fn pick(id: u32) {
    let _ = std::thread::Builder::new().name("switch".into()).spawn(move || {
        around("picked in the gear box", || wpctl_ok(&["set-default", &id.to_string()]), || default_sink_id() == Some(id));
    });
}

fn wpctl_ok(args: &[&str]) -> bool {
    Command::new("wpctl").args(args).output().is_ok_and(|o| o.status.success())
}

/// The default output's id ("id 64, type PipeWire:Interface:Node").
fn default_sink_id() -> Option<u32> {
    let out = Command::new("wpctl").args(["inspect", "@DEFAULT_AUDIO_SINK@"]).output().ok()?;
    id_in(&String::from_utf8_lossy(&out.stdout))
}

fn id_in(inspect: &str) -> Option<u32> {
    inspect.split_whitespace().nth(1)?.trim_end_matches(',').parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players_are_found_in_the_bus_list() {
        let list = "org.mpris.MediaPlayer2.firefox.instance_1_42 2489 firefox max :1.88 user@1000.service - -\n\
                    org.freedesktop.Notifications 1234 waverunner max :1.20 - - -\n\
                    org.mpris.MediaPlayer2.spotify 9 spotify max :1.99 - - -\n";
        assert_eq!(names_in(list), vec!["org.mpris.MediaPlayer2.firefox.instance_1_42", "org.mpris.MediaPlayer2.spotify"]);
    }

    #[test]
    fn the_default_outputs_id_is_read() {
        assert_eq!(id_in("id 64, type PipeWire:Interface:Node\n  * node.name = \"x\""), Some(64));
        assert_eq!(id_in(""), None);
    }
}

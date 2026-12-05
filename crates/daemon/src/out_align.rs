//! TWO OUTPUTS AT ONCE, HEARD TOGETHER (Max, 2026-12-05: "arregla el eco …
//! costruilo"): the row "Align the two" on the output page.
//!
//! PipeWire holds each of the two back by what the other SAYS it takes
//! (combine.latency-compensate); a Bluetooth speaker says less than it takes
//! (Max's JBL Clip 5: 145 ms said, 98 ms more taken), and a screen may not
//! say what its own picture pipeline adds. Nothing on the computer knows the
//! truth but the microphone. So: one sound file with a chirp at 1 s and one
//! at 3 s goes into the combined output; the first is let through the first
//! output alone (the other muted), the second through the second alone; the
//! microphone records it all, and a matched filter finds each chirp's
//! arrival. Their distance, less the 2 s they were sent apart, is how much
//! later the second output plays than the first — whatever else plays
//! meanwhile (music is no chirp), and wherever the recording began.
//!
//! The answer goes to `out_boost`'s kept delays (an output's node name → how
//! many ms later than it says it is) and to the nodes (`latencyOffsetNsec`):
//! PipeWire then holds the earlier one back by that much more.
//!
//! WHAT A NODE IS TOLD NOW is read from the node ([`told_ms`]), never from
//! what was kept: WirePlumber keeps a Bluetooth output's offset itself and
//! gives it back at the next connection — and the JBL, connected anew, was
//! NOT late any more (98 ms kept, 0 true: the kept number made a 93 ms echo
//! of its own, which this found and took off). A Bluetooth speaker's hidden
//! delay is the connection's, not the device's: Align is for when it is heard.
//!
//! Measured by hand first (scratchpad echo/measure.sh, the screen and the
//! JBL): 98 and 112 ms apart before, +7, +2, −2 ms after.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const RATE: usize = 48_000;
/// The recording is thinned to this for the search (the chirp stays under
/// its half).
const THIN: usize = 12;
const CHIRP_SECS: f32 = 0.25;
const F0: f32 = 300.0;
const F1: f32 = 1500.0;
/// When each chirp is sent, and the file's length (s).
const FIRST_AT: f32 = 1.0;
const SECOND_AT: f32 = 3.0;
const FILE_SECS: f32 = 4.2;
/// The recording starts this long before the file plays.
const AHEAD: Duration = Duration::from_millis(400);
/// The outputs change places this long after the file starts: the first
/// chirp is out of the slowest output by then, the second not yet sent.
const SWAP_AFTER: Duration = Duration::from_millis(2200);
/// And the recording goes on this long after the file ends.
const TAIL: Duration = Duration::from_millis(700);
/// A chirp counts as heard when it stands this far over the room.
const HEARD_OVER: f32 = 10.0;
/// Further apart than this is no delay: something else was found.
const APART_MAX_MS: f32 = 800.0;

/// One of the two.
pub(crate) struct Side {
    pub(crate) id: u32,
    pub(crate) muted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Heard {
    /// The second output plays this many ms after the first (before it: less
    /// than 0).
    Apart(f32),
    /// One of the chirps was not heard (headphones, a muted or far
    /// microphone, the volume down).
    Unheard,
}

/// The chirp at `rate`, a short fade at each end.
fn chirp(rate: usize) -> Vec<f32> {
    let n = (CHIRP_SECS * rate as f32) as usize;
    let fade = (rate / 100).max(1);
    (0..n)
        .map(|i| {
            let t = i as f32 / rate as f32;
            let phase = std::f32::consts::TAU * (F0 * t + (F1 - F0) * t * t / (2.0 * CHIRP_SECS));
            let env = (i as f32 / fade as f32).min((n - i) as f32 / fade as f32).min(1.0);
            env * phase.sin()
        })
        .collect()
}

/// The sound file: 16 bit, two channels, the chirp at its two times.
fn probe_wav() -> Vec<u8> {
    let total = (FILE_SECS * RATE as f32) as usize;
    let mut samples = vec![0.0_f32; total];
    let c = chirp(RATE);
    for at in [FIRST_AT, SECOND_AT] {
        let a = (at * RATE as f32) as usize;
        samples[a..a + c.len()].copy_from_slice(&c);
    }
    let data_len = (total * 4) as u32;
    let mut out = Vec::with_capacity(44 + total * 4);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&(RATE as u32).to_le_bytes());
    out.extend_from_slice(&((RATE * 4) as u32).to_le_bytes());
    out.extend_from_slice(&4_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = ((s * 0.45) * f32::from(i16::MAX)) as i16;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// What a recording (one channel at [`RATE`]) says: where each chirp
/// arrived, and so how far apart the two outputs play.
pub(crate) fn judge(recording: &[f32]) -> Heard {
    let rate = RATE / THIN;
    let thin: Vec<f32> = recording.chunks_exact(THIN).map(|c| c.iter().sum::<f32>() / THIN as f32).collect();
    let c = chirp(rate);
    if thin.len() < c.len() * 4 {
        return Heard::Unheard;
    }
    let like: Vec<f32> = thin.windows(c.len()).map(|w| w.iter().zip(&c).map(|(a, b)| a * b).sum::<f32>().abs()).collect();
    // (The chirps are 2 s apart and the recording began a little before the
    // file: the first is in the half before the middle of the two, the
    // second after.)
    let middle = ((AHEAD.as_secs_f32() + (FIRST_AT + SECOND_AT) / 2.0 + 0.35) * rate as f32) as usize;
    let middle = middle.min(like.len());
    let peak = |part: &[f32], from: usize| {
        part.iter().enumerate().fold((0.0_f32, from), |best, (i, v)| if *v > best.0 { (*v, from + i) } else { best })
    };
    let (a1, s1) = peak(&like[..middle], 0);
    let (a2, s2) = peak(&like[middle..], middle);
    let mut sorted = like.clone();
    sorted.sort_by(f32::total_cmp);
    let room = sorted[sorted.len() / 2].max(1e-9);
    if a1 < room * HEARD_OVER || a2 < room * HEARD_OVER {
        return Heard::Unheard;
    }
    let apart = ((s2 as f32 - s1 as f32) / rate as f32 - (SECOND_AT - FIRST_AT)) * 1000.0;
    if apart.abs() > APART_MAX_MS {
        return Heard::Unheard;
    }
    Heard::Apart(apart)
}

/// The samples of a 32-bit float recording as `pw-record` writes it.
fn read_f32_wav(path: &Path) -> Vec<f32> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    let Some(at) = bytes.windows(4).position(|w| w == b"data") else { return Vec::new() };
    bytes[(at + 8).min(bytes.len())..].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

fn wpctl(args: &[&str]) {
    let _ = Command::new("wpctl").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

fn mute(id: u32, on: bool) {
    wpctl(&["set-mute", &id.to_string(), if on { "1" } else { "0" }]);
}

/// Puts the outputs and the microphone back as they were, whatever happens.
struct Back<'a> {
    a: &'a Side,
    b: &'a Side,
    mic_was_muted: bool,
}

impl Drop for Back<'_> {
    fn drop(&mut self) {
        mute(self.a.id, self.a.muted);
        mute(self.b.id, self.b.muted);
        if self.mic_was_muted {
            wpctl(&["set-mute", "@DEFAULT_AUDIO_SOURCE@", "1"]);
        }
    }
}

fn mic_muted() -> bool {
    Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SOURCE@"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("MUTED"))
}

/// Ends a recording so that its file is closed properly.
fn end(mut child: Child) {
    // SAFETY: a signal to a child of ours that has not been waited for.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGINT);
    }
    let _ = child.wait();
}

fn work_dir() -> PathBuf {
    let run = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    run.join("waverunner")
}

/// Plays the two chirps, one through each output, and listens. Off the loop:
/// it takes about six seconds. With the two playing as one (the combined
/// output is the one in use).
pub(crate) fn measure(a: &Side, b: &Side) -> Heard {
    // (A rig's dock must not make the real room ring.)
    if std::env::var_os("GOLEM_RIG").is_some() {
        return Heard::Unheard;
    }
    let dir = work_dir();
    let _ = std::fs::create_dir_all(&dir);
    let probe = dir.join("align-probe.wav");
    let heard = dir.join("align-heard.wav");
    let _ = std::fs::remove_file(&heard);
    if std::fs::write(&probe, probe_wav()).is_err() {
        return Heard::Unheard;
    }
    let back = Back { a, b, mic_was_muted: mic_muted() };
    if back.mic_was_muted {
        wpctl(&["set-mute", "@DEFAULT_AUDIO_SOURCE@", "0"]);
    }
    mute(a.id, false);
    mute(b.id, true);
    let quiet = || (Stdio::null(), Stdio::null());
    let (o, e) = quiet();
    let Ok(recording) =
        Command::new("pw-record").args(["--format", "f32", "--channels", "1", "--rate", "48000"]).arg(&heard).stdout(o).stderr(e).spawn()
    else {
        return Heard::Unheard;
    };
    std::thread::sleep(AHEAD);
    let (o, e) = quiet();
    let playing = Command::new("pw-cat").arg("-p").arg(&probe).stdout(o).stderr(e).spawn();
    std::thread::sleep(SWAP_AFTER);
    mute(a.id, true);
    mute(b.id, false);
    if let Ok(mut playing) = playing {
        // (The file is 4.2 s; a player that hangs is not waited for.)
        std::thread::sleep(Duration::from_secs_f32(FILE_SECS) - SWAP_AFTER);
        if !matches!(playing.try_wait(), Ok(Some(_))) {
            std::thread::sleep(Duration::from_millis(400));
            let _ = playing.kill();
            let _ = playing.wait();
        }
    }
    std::thread::sleep(TAIL);
    end(recording);
    drop(back);
    let verdict = judge(&read_f32_wav(&heard));
    let _ = std::fs::remove_file(&heard);
    let _ = std::fs::remove_file(&probe);
    verdict
}

/// How many ms later than it says a node is told to be now
/// (`latencyOffsetNsec`, as the node has it).
pub(crate) fn told_ms(id: u32) -> u32 {
    let Ok(out) = Command::new("pw-dump").arg(id.to_string()).stderr(Stdio::null()).output() else { return 0 };
    told_in(&String::from_utf8_lossy(&out.stdout))
}

fn told_in(dump: &str) -> u32 {
    let Some(at) = dump.find("\"latencyOffsetNsec\":") else { return 0 };
    let rest = dump[at + 20..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    digits.parse::<i64>().map_or(0, |ns| (ns / 1_000_000).clamp(0, 1000) as u32)
}

/// The two outputs' delays after `apart` was heard (the second this
/// many ms after the first): the later one is told later by that much —
/// first by taking it off what the other was told, so neither number grows
/// for nothing.
pub(crate) fn settle(late_a: u32, late_b: u32, apart_ms: f32) -> (u32, u32) {
    let d = apart_ms.round() as i64;
    let (a, b) = (i64::from(late_a), i64::from(late_b));
    let (a, b) = if d >= 0 {
        let off = a.min(d);
        (a - off, b + d - off)
    } else {
        let off = b.min(-d);
        (a - d - off, b - off)
    };
    (a.clamp(0, 1000) as u32, b.clamp(0, 1000) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room: noise, a tune, and the chirp arriving at two times.
    fn room(first_at: f32, second_at: f32, loud: f32) -> Vec<f32> {
        let n = (6.0 * RATE as f32) as usize;
        let mut seed = 12345_u32;
        let mut x: Vec<f32> = (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
                0.02 * noise + 0.05 * (std::f32::consts::TAU * 440.0 * i as f32 / RATE as f32).sin()
            })
            .collect();
        let c = chirp(RATE);
        for at in [first_at, second_at] {
            let a = (at * RATE as f32) as usize;
            for (i, v) in c.iter().enumerate() {
                x[a + i] += loud * v;
            }
        }
        x
    }

    #[test]
    fn the_distance_between_the_two_is_heard_over_a_tune() {
        // The first arrives 0.2 s after it was sent, the second 0.3 s: 100 ms apart.
        let Heard::Apart(ms) = judge(&room(1.6, 3.7, 0.05)) else { panic!("not heard") };
        assert!((ms - 100.0).abs() < 1.0, "{ms}");
        let Heard::Apart(ms) = judge(&room(1.75, 3.7, 0.05)) else { panic!("not heard") };
        assert!((ms + 50.0).abs() < 1.0, "{ms}");
    }

    #[test]
    fn a_chirp_not_heard_is_no_answer() {
        assert_eq!(judge(&room(1.6, 3.7, 0.0)), Heard::Unheard);
        assert_eq!(judge(&[]), Heard::Unheard);
    }

    #[test]
    fn the_later_one_is_told_later_and_no_number_grows_for_nothing() {
        assert_eq!(settle(0, 0, 98.4), (0, 98));
        assert_eq!(settle(0, 0, -40.0), (40, 0));
        // (The first was told 98 too late by 30: it comes off, nothing is added.)
        assert_eq!(settle(98, 0, 30.0), (68, 0));
        assert_eq!(settle(20, 0, 30.0), (0, 10));
        assert_eq!(settle(0, 98, -120.0), (22, 0));
    }

    #[test]
    fn what_a_node_is_told_is_read_from_its_dump() {
        assert_eq!(told_in("{ \"id\": \"latencyOffsetNsec\", }, { \"latencyOffsetNsec\": 98000000\n }"), 98);
        assert_eq!(told_in("{ \"latencyOffsetNsec\": 0 }"), 0);
        assert_eq!(told_in("{}"), 0);
    }

    #[test]
    fn the_file_is_a_wav_of_its_length() {
        let w = probe_wav();
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + (FILE_SECS * RATE as f32) as usize * 4);
    }
}

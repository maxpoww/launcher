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
//! LISTENING WITHOUT A SOUND OF OURS ([`listen`], Max, 2026-12-05: "que el
//! micro haga las pruebas de la forma más sutil"): what plays is recorded
//! twice for a few seconds — as it goes into the combined output, and as the
//! microphone hears the room — and the two are compared with the phase
//! transform (each frequency of 200–1800 Hz counted alike, so a tune's own
//! colour does not smear the answer): the result is the room's arrivals in
//! time. Two outputs in step are ONE arrival and its dying echo of the room;
//! out of step they are TWO, with a dip between them (measured in Max's room
//! with a song: in step 17 14 10 9 8 6 5… a 10 ms; 60 ms out 17 14 16 10 8 20
//! 20; 100 ms out 16 11 16 10 8 8 8 5 4 13 21). It says how far apart, not
//! which is late: the chirps do that. Nothing recorded is kept: two files in
//! the runtime directory, read and deleted. Not with the microphone muted.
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

/// The microphone in use is a Bluetooth headset's: recording from it would
/// turn the headset to its call mode, and what plays through it to a
/// telephone's sound. Never for a measurement.
fn mic_is_bluetooth() -> bool {
    Command::new("wpctl")
        .args(["inspect", "@DEFAULT_AUDIO_SOURCE@"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("node.name = \"bluez_"))
}

/// Our recorders and our player say whose they are: the shell's own
/// listeners are nobody recording (the Microphone page's list, the engine's
/// "a microphone is live", which reads as a call).
const OURS: &str = "application.name=waverunner node.name=waverunner-listen";

/// The longest anything this module starts may run (s). We end a recording
/// within seconds; this is for one nobody is left to end.
const HARD_SECS: u32 = 30;

/// `cmd` tied to us (2026-12-10: a redock killed the dock in the middle of a
/// listen, and its two recorders — the combined output and the MICROPHONE —
/// went on for 8.5 hours into files already deleted, until the session's
/// runtime folder was full): ended with SIGINT, which closes a recording's
/// file, when the thread that started it or the whole dock goes; and ended
/// after `secs` whatever happens (`alarm` survives the exec; SIGALRM ends a
/// pw-record or pw-cat).
fn tied(cmd: &mut Command, secs: u32) -> &mut Command {
    let parent = std::process::id();
    // SAFETY: `prctl`, `getppid` and `alarm` are async-signal-safe and touch
    // nothing of ours.
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(move || {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGINT as libc::c_ulong);
            // (The dock gone between the fork and the line above: no signal
            // will come.)
            if libc::getppid() as u32 != parent {
                return Err(std::io::Error::other("the dock is gone"));
            }
            libc::alarm(secs);
            Ok(())
        });
    }
    cmd
}

/// Whether a process — its `comm`, its command line, its parent's `comm` — is
/// one of our recorders or players that no dock owns any more.
fn is_leftover(comm: &str, cmdline: &str, parent_comm: &str) -> bool {
    matches!(comm, "pw-record" | "pw-cat") && cmdline.contains("node.name=waverunner-listen") && parent_comm != "waverunner"
}

/// At the dock's start: our recorders left by a dock that went before this
/// fix (or anything else) are ended. Never under a rig: its sweep is not the
/// session's to make.
pub(crate) fn end_leftovers() {
    if std::env::var_os("GOLEM_RIG").is_some() {
        return;
    }
    let read = |p: String| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).replace('\0', " ").trim().to_owned()).unwrap_or_default();
    let Ok(procs) = std::fs::read_dir("/proc") else { return };
    for pid in procs.flatten().filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok()) {
        let comm = read(format!("/proc/{pid}/comm"));
        if !matches!(comm.as_str(), "pw-record" | "pw-cat") {
            continue;
        }
        // The parent from `stat`: the field after the command's closing bracket.
        let stat = read(format!("/proc/{pid}/stat"));
        let ppid = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(1)?.parse::<i32>().ok()).unwrap_or(0);
        if is_leftover(&comm, &read(format!("/proc/{pid}/cmdline")), &read(format!("/proc/{ppid}/comm"))) {
            tracing::warn!("out align: a recorder no dock owns ({comm} {pid}, parent {ppid}) — ended");
            // SAFETY: a signal to a process of the owner's that is ours by name.
            unsafe {
                libc::kill(pid, libc::SIGINT);
            }
        }
    }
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
    if std::env::var_os("GOLEM_RIG").is_some() || mic_is_bluetooth() {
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
    let Ok(recording) = tied(&mut Command::new("pw-record"), HARD_SECS)
        .args(["-P", &format!("{{ {OURS} }}"), "--format", "f32", "--channels", "1", "--rate", "48000"])
        .arg(&heard)
        .stdout(o)
        .stderr(e)
        .spawn()
    else {
        return Heard::Unheard;
    };
    std::thread::sleep(AHEAD);
    let (o, e) = quiet();
    let playing = tied(&mut Command::new("pw-cat"), HARD_SECS)
        .args(["-p", "-P", "{ application.name=waverunner }"])
        .arg(&probe)
        .stdout(o)
        .stderr(e)
        .spawn();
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

// ------------------------------------------------- listening without a sound

/// What the quiet listening heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// One arrival: the two play together.
    Together,
    /// Two arrivals this many ms apart.
    Apart(u32),
    /// Nothing to go by (silence, a muted microphone, headphones).
    Unknown,
}

/// The transform's size at the thinned rate: 4.1 s.
const SPAN: usize = 16_384;
/// How long both are recorded.
const LISTEN: Duration = Duration::from_millis(4600);
/// Arrivals are looked for up to this long after the sound was sent (s).
const REACH_SECS: f32 = 1.2;
/// A slot of the arrivals' picture (thinned samples: 10 ms).
const SLOT: usize = 40;
/// The first arrival must stand this far over the floor to say anything.
const CLEAR_OVER: f32 = 8.0;
/// A second arrival: this far over the floor, this much of the first, at
/// least this many slots from it, with a dip to this share of it between.
const SECOND_OVER: f32 = 8.0;
const SECOND_SHARE: f32 = 0.55;
const SECOND_SLOTS: usize = 4;
const DIP_SHARE: f32 = 0.55;
/// Quieter than this going in, nothing plays.
const SILENT: f32 = 0.0005;

/// In place, radix 2 (`inverse`: not scaled).
fn fft(re: &mut [f32], im: &mut [f32], inverse: bool) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2;
    while len <= n {
        let step = sign * std::f32::consts::TAU / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (step * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

fn thinned(x: &[f32]) -> Vec<f32> {
    let mut out: Vec<f32> = x.chunks_exact(THIN).map(|c| c.iter().sum::<f32>() / THIN as f32).collect();
    out.resize(SPAN, 0.0);
    out
}

/// What was sent and what the microphone heard (one channel each at
/// [`RATE`]): one arrival, or two.
pub(crate) fn judge_quiet(sent: &[f32], heard: &[f32]) -> Step {
    let rate = RATE / THIN;
    if sent.len() < RATE * 2 || heard.len() < RATE * 2 {
        return Step::Unknown;
    }
    let (mut sr, mut hr) = (thinned(sent), thinned(heard));
    let loud = (sr.iter().map(|v| v * v).sum::<f32>() / SPAN as f32).sqrt();
    if loud < SILENT {
        return Step::Unknown;
    }
    let (mut si, mut hi) = (vec![0.0; SPAN], vec![0.0; SPAN]);
    fft(&mut sr, &mut si, false);
    fft(&mut hr, &mut hi, false);
    // heard × conj(sent), each frequency of the band at the same weight.
    let (lo, hi_bin) = (200 * SPAN / rate, 1800 * SPAN / rate);
    let (mut gr, mut gi) = (vec![0.0_f32; SPAN], vec![0.0_f32; SPAN]);
    for k in 0..SPAN {
        let f = k.min(SPAN - k);
        if f < lo || f > hi_bin {
            continue;
        }
        let (re, im) = (hr[k] * sr[k] + hi[k] * si[k], hi[k] * sr[k] - hr[k] * si[k]);
        let size = (re * re + im * im).sqrt();
        if size > 1e-12 {
            gr[k] = re / size;
            gi[k] = im / size;
        }
    }
    fft(&mut gr, &mut gi, true);
    let reach = (REACH_SECS * rate as f32) as usize;
    let arrivals: Vec<f32> = gr[..reach].iter().map(|v| v.abs()).collect();
    let mut sorted = arrivals.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[sorted.len() / 2].max(1e-12);
    let slots: Vec<f32> = arrivals.chunks(SLOT).map(|c| c.iter().fold(0.0_f32, |m, v| m.max(*v)) / floor).collect();
    two_arrivals(&slots).map_or_else(
        || if slots.iter().any(|s| *s >= CLEAR_OVER) { Step::Together } else { Step::Unknown },
        |(a, b)| {
            // (To the sample: the highest point of each slot.)
            let top = |slot: usize| {
                let from = slot * SLOT;
                arrivals[from..(from + SLOT).min(arrivals.len())]
                    .iter()
                    .enumerate()
                    .fold((0.0_f32, from), |best, (i, v)| if *v > best.0 { (*v, from + i) } else { best })
                    .1
            };
            let apart = top(a).abs_diff(top(b)) as f32 / rate as f32 * 1000.0;
            Step::Apart(apart.round() as u32)
        },
    )
}

/// The slots of two arrivals in the arrivals' picture (each slot its height
/// over the floor), if there are two: the highest, and the highest other one
/// far enough from it that has a dip between.
fn two_arrivals(slots: &[f32]) -> Option<(usize, usize)> {
    let first = (0..slots.len()).max_by(|a, b| slots[*a].total_cmp(&slots[*b]))?;
    if slots[first] < CLEAR_OVER {
        return None;
    }
    (0..slots.len())
        .filter(|j| j.abs_diff(first) >= SECOND_SLOTS)
        .filter(|j| slots[*j] >= SECOND_OVER && slots[*j] >= slots[first] * SECOND_SHARE)
        .filter(|j| {
            let (a, b) = (first.min(*j), first.max(*j));
            slots[a + 1..b].iter().fold(f32::MAX, |m, v| m.min(*v)) <= slots[*j] * DIP_SHARE
        })
        .max_by(|a, b| slots[*a].total_cmp(&slots[*b]))
        .map(|second| (first, second))
}

/// Listens to what plays, as sent and as heard, for a few seconds, with no
/// sound of ours. Off the loop. `output`: the combined output's node name.
pub(crate) fn listen(output: &str) -> Step {
    if std::env::var_os("GOLEM_RIG").is_some() || mic_muted() || mic_is_bluetooth() {
        return Step::Unknown;
    }
    let dir = work_dir();
    let _ = std::fs::create_dir_all(&dir);
    let (sent, heard) = (dir.join("step-sent.wav"), dir.join("step-heard.wav"));
    let record = |file: &Path, of_output: bool| {
        let mut cmd = Command::new("pw-record");
        tied(&mut cmd, HARD_SECS);
        if of_output {
            cmd.args(["-P", &format!("{{ stream.capture.sink=true {OURS}-sent }}"), "--target", output]);
        } else {
            cmd.args(["-P", &format!("{{ {OURS} }}")]);
        }
        cmd.args(["--format", "f32", "--channels", "1", "--rate", "48000"]).arg(file).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    };
    let _ = std::fs::remove_file(&sent);
    let _ = std::fs::remove_file(&heard);
    let (a, b) = (record(&sent, true), record(&heard, false));
    std::thread::sleep(LISTEN);
    for child in [a, b].into_iter().flatten() {
        end(child);
    }
    let step = judge_quiet(&read_f32_wav(&sent), &read_f32_wav(&heard));
    let _ = std::fs::remove_file(&sent);
    let _ = std::fs::remove_file(&heard);
    step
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

    /// Something like a tune (noise through a little smoothing), and what a
    /// room makes of it: each arrival with a dying tail.
    fn played(n: usize) -> Vec<f32> {
        let mut seed = 99_u32;
        let mut last = 0.0_f32;
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
                last = 0.7 * last + 0.3 * noise;
                last * 0.2
            })
            .collect()
    }

    fn in_a_room(sent: &[f32], arrivals_ms: &[(f32, f32)]) -> Vec<f32> {
        let mut out = vec![0.0_f32; sent.len()];
        for (ms, loud) in arrivals_ms {
            // (The arrival, then the room: weaker copies over 60 ms.)
            for (later_ms, share) in [(0.0, 1.0), (7.0, 0.5), (16.0, 0.4), (29.0, 0.3), (45.0, 0.2), (60.0, 0.12)] {
                let d = ((ms + later_ms) / 1000.0 * RATE as f32) as usize;
                for i in d..sent.len() {
                    out[i] += sent[i - d] * loud * share;
                }
            }
        }
        out
    }

    #[test]
    fn two_in_step_are_one_arrival_and_out_of_step_two() {
        let sent = played(RATE * 4);
        assert_eq!(judge_quiet(&sent, &in_a_room(&sent, &[(150.0, 1.0), (153.0, 0.8)])), Step::Together);
        let Step::Apart(ms) = judge_quiet(&sent, &in_a_room(&sent, &[(150.0, 1.0), (250.0, 0.8)])) else { panic!("one arrival") };
        assert!(ms.abs_diff(100) <= 3, "{ms}");
        let Step::Apart(ms) = judge_quiet(&sent, &in_a_room(&sent, &[(210.0, 0.7), (150.0, 1.0)])) else { panic!("one arrival") };
        assert!(ms.abs_diff(60) <= 3, "{ms}");
    }

    #[test]
    fn silence_says_nothing() {
        let sent = played(RATE * 4);
        assert_eq!(judge_quiet(&vec![0.0; RATE * 4], &sent), Step::Unknown);
        assert_eq!(judge_quiet(&sent, &vec![0.0; RATE * 4]), Step::Unknown);
        assert_eq!(judge_quiet(&[], &[]), Step::Unknown);
    }

    #[test]
    fn the_rooms_i_measured_read_as_they_were() {
        // In step (twice), 60 ms out, 100 ms out: the slots as measured.
        let slots = |s: &str| s.split(' ').map(|v| v.parse::<f32>().unwrap()).collect::<Vec<f32>>();
        assert_eq!(two_arrivals(&slots("3 4 3 6 17 14 10 9 8 6 5 5 5 4 4 4 4 4 3 5 4 3")), None);
        assert_eq!(two_arrivals(&slots("4 4 4 3 11 13 10 11 8 8 5 7 5 5 4 3 4 4 3 5 6 3")), None);
        assert_eq!(two_arrivals(&slots("4 5 17 14 16 10 8 20 20 9 5 4 5 6 3")), Some((8, 2)));
        assert!(matches!(two_arrivals(&slots("3 5 16 11 16 10 8 8 8 5 4 13 21 5 7 4 6")), Some((12, 2 | 4))));
    }

    #[test]
    fn the_file_is_a_wav_of_its_length() {
        let w = probe_wav();
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + (FILE_SECS * RATE as f32) as usize * 4);
    }

    #[test]
    fn only_our_recorders_no_dock_owns_are_leftovers() {
        let mic = "pw-record -P { application.name=waverunner node.name=waverunner-listen } --format f32 x.wav";
        let sent = "pw-record -P { stream.capture.sink=true application.name=waverunner node.name=waverunner-listen-sent } x.wav";
        assert!(is_leftover("pw-record", mic, "systemd"), "the 8.5-hour orphan of 2026-12-10");
        assert!(is_leftover("pw-record", sent, "systemd"));
        assert!(!is_leftover("pw-record", mic, "waverunner"), "a live dock's own listen");
        assert!(!is_leftover("pw-record", "pw-record -P { application.name=obs } a.wav", "systemd"), "somebody else's");
        assert!(!is_leftover("wf-recorder", mic, "systemd"));
    }

    /// A child's end, waited for at most `within`: the signal that ended it.
    fn ended_by(child: &mut Child, within: Duration) -> Option<i32> {
        use std::os::unix::process::ExitStatusExt;
        let until = std::time::Instant::now() + within;
        while std::time::Instant::now() < until {
            if let Ok(Some(status)) = child.try_wait() {
                return status.signal();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
        None
    }

    #[test]
    fn a_tied_child_is_ended_after_its_time() {
        let Ok(mut child) = tied(&mut Command::new("sleep"), 1).arg("30").spawn() else {
            return; // (no `sleep` here)
        };
        assert_eq!(ended_by(&mut child, Duration::from_secs(5)), Some(libc::SIGALRM));
    }

    #[test]
    fn a_tied_child_ends_with_the_thread_that_started_it() {
        // (A dock killed mid-listen is the same for it: its parent gone.)
        let started = std::thread::spawn(|| tied(&mut Command::new("sleep"), 60).arg("30").spawn().ok()).join();
        let Ok(Some(mut child)) = started else {
            return; // (no `sleep` here)
        };
        assert_eq!(ended_by(&mut child, Duration::from_secs(5)), Some(libc::SIGINT));
    }
}

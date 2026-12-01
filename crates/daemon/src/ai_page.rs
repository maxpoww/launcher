//! Controls → AI and ASK GOLEM (the build plan's A1, "Answer": read-only
//! questions about this computer and about StandardOS).
//!
//! The dock holds no model and no loop: both are `golem-gate`'s, a program of
//! the launcher workspace that runs as the owner (the model thinks, Golem
//! acts; the model never gets the keys). The dock only asks it, in its own
//! words:
//!
//! - `golem-gate status --json` → one line ([`Status`]): installed, the
//!   owner's switch, the model's state (not downloaded, downloading N %,
//!   ready, running), its name and size.
//! - `golem-gate on|off` (the switch; off also stops the model),
//!   `golem-gate fetch` (the download, asked like an install).
//! - `golem-gate ask --json [--selection TEXT] QUESTION` → JSON lines
//!   ([`AskEvent`]): waiting (the model wakes), a tool that ran, a piece of
//!   the answer, done, or an error by its code.
//!
//! TWO FACES OF ONE LABEL. Controls → AI (the tile beside Golem) is the
//! page: the switch, off until the owner turns it on; the model's state in
//! words; Download when it is not on this computer; the honest line (answers
//! are made here, nothing leaves). It is read on the settings' worker, and
//! read again every [`WATCH_EVERY`] while it is open (`App::ai_watch`) and
//! never otherwise. ASK GOLEM (Super+G → `waverunner-ctl ask`) opens the same
//! label in the quick controls' box mid-screen with [`ASK_MODE`] set: a field
//! that has the keys at once, and the answer streaming in under it
//! (`Group::prose`). What the owner SELECTED (the primary selection, at most
//! [`SELECTION_MOST`] letters) goes with the question, said on a line with
//! a button to leave it out. Enter asks; a new question replaces the old
//! answer; Escape closes; closing ends the gate it started by its own
//! `Child` (never by name).
//!
//! The gate's answer is read on a thread of its own; each event changes
//! [`ASK`] and asks the worker to read the label again (at most every
//! [`REDRAW_EVERY`]) — the page shows what [`ASK`] holds.
//!
//! Pointer-free: `waverunner-ctl ask` (again: it closes), `display show ai`,
//! `display pick <g> <n>`; typing as in any field (`display key …`).

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use smithay_client_toolkit::seat::keyboard::Keysym;

use crate::controls::{choice_of, group_of, line_of, on_off_of, ControlCommand, ControlView, Group};
use crate::i18n::{fill, tr};
use crate::App;

/// The setting's name on the grid (and the box's).
pub(crate) const LABEL: &str = "AI";
/// The program that holds the loop.
const GATE: &str = "golem-gate";

/// The gate: beside the dock's own program when it is there (a dock run
/// from its build, as the dev box's is, has no gate on the PATH), else the
/// one on the PATH.
pub(crate) fn gate_program() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(GATE)))
        .filter(|p| p.is_file())
        .map_or_else(|| GATE.to_owned(), |p| p.to_string_lossy().into_owned())
}

/// The owner chose Claude to make the answers (`~/.config/golem/ai.json`,
/// the gate's own file: `golem-gate use claude`). Read where it is said.
pub(crate) fn claude_chosen() -> bool {
    let file = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .map(|c| c.join("golem/ai.json"));
    file.and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .is_some_and(|v| v["provider"] == "claude")
}
/// The ask card's field.
pub(crate) const ASK_KEY: &str = "ai-ask";
/// How often the open page is read again (a download moves).
const WATCH_EVERY: Duration = Duration::from_millis(1500);
/// How often a streaming answer is drawn again, at most.
const REDRAW_EVERY: Duration = Duration::from_millis(60);
/// The longest selection handed over, and the longest question typed.
const SELECTION_MOST: usize = 4000;
const QUESTION_MOST: usize = 500;
/// The longest answer shown (the model is told to be brief; a box runs out
/// of screen).
const ANSWER_MOST: usize = 1500;
/// The field shows the end of a long question.
const FIELD_SHOWN: usize = 64;

/// What `golem-gate status --json` says.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct Status {
    pub installed: bool,
    pub on: bool,
    /// Where the answers are made: "local" (or nothing, a gate from before
    /// the choice) or "claude".
    pub provider: String,
    pub state: String,
    pub model: Option<String>,
    pub size_bytes: Option<u64>,
    pub progress: Option<f64>,
}

/// The model's state, as the page says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    NotInstalled,
    Off,
    NotDownloaded,
    Downloading,
    Ready,
    Running,
}

impl Status {
    pub(crate) fn claude(&self) -> bool {
        self.provider == "claude"
    }

    pub(crate) fn state(&self) -> State {
        if !self.installed {
            return State::NotInstalled;
        }
        match self.state.as_str() {
            "not_downloaded" => State::NotDownloaded,
            "downloading" => State::Downloading,
            "ready" => State::Ready,
            "running" => State::Running,
            "not_installed" => State::NotInstalled,
            _ => State::Off,
        }
    }
}

/// The status line the gate printed (the first line that reads).
pub(crate) fn parse_status(text: &str) -> Option<Status> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).find_map(|l| serde_json::from_str(l).ok())
}

/// One line of `golem-gate ask --json`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AskEvent {
    /// The model is being started or loaded.
    Waiting,
    /// A read-only tool ran (its name).
    Tool(String),
    /// A piece of the answer, to append.
    Text(String),
    Done,
    /// It stopped: a code (`off`, `not_installed`, `not_downloaded`,
    /// `unreachable`, `failed`) and an English detail.
    Error { code: String, message: String },
}

#[derive(Deserialize)]
struct Line {
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
}

/// A line of the gate's, or `None` for one that is not its (a stray word
/// on standard output is skipped, never shown).
pub(crate) fn parse_line(line: &str) -> Option<AskEvent> {
    let l: Line = serde_json::from_str(line.trim()).ok()?;
    Some(match l.kind.as_str() {
        "waiting" => AskEvent::Waiting,
        "tool" => AskEvent::Tool(l.name),
        "text" => AskEvent::Text(l.text),
        "done" => AskEvent::Done,
        "error" => AskEvent::Error { code: if l.code.is_empty() { "failed".to_owned() } else { l.code }, message: l.message },
        _ => return None,
    })
}

/// Where a question is.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum Phase {
    /// Nothing asked yet.
    #[default]
    Idle,
    /// Asked; the gate has said nothing yet.
    Asked,
    Waiting,
    Tool(String),
    Answering,
    Done,
    Error(String),
}

/// The question on the card and what came of it.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Ask {
    pub question: String,
    /// What the owner selected, handed over with the question.
    pub selection: Option<String>,
    pub phase: Phase,
    pub answer: String,
    /// Bumped by every question and every close: a gate's thread that finds
    /// another number has been left, and changes nothing.
    pub gen: u64,
}

impl Ask {
    /// An event of the gate's.
    fn take(&mut self, event: AskEvent) {
        match event {
            AskEvent::Waiting => self.phase = Phase::Waiting,
            AskEvent::Tool(name) => self.phase = Phase::Tool(name),
            AskEvent::Text(t) => {
                if self.answer.len() < ANSWER_MOST * 4 {
                    self.answer.push_str(&t);
                }
                self.phase = Phase::Answering;
            }
            AskEvent::Done => self.phase = Phase::Done,
            AskEvent::Error { code, message } => {
                tracing::info!("ask golem: the gate stopped: {code}: {message}");
                self.phase = Phase::Error(code);
            }
        }
    }

    /// The gate ended without a last word: what it wrote stands, else it failed.
    fn ended(&mut self) {
        if !matches!(self.phase, Phase::Done | Phase::Error(_)) {
            self.phase = if self.answer.trim().is_empty() { Phase::Error("failed".to_owned()) } else { Phase::Done };
        }
    }
}

/// The ask card is up (the label opened by `waverunner-ctl ask`): the page
/// is the card, not the settings.
pub(crate) static ASK_MODE: AtomicBool = AtomicBool::new(false);
pub(crate) static ASK: Mutex<Ask> =
    Mutex::new(Ask { question: String::new(), selection: None, phase: Phase::Idle, answer: String::new(), gen: 0 });
/// The page's watch now: an older timer that finds another number drops itself.
static WATCH: AtomicU32 = AtomicU32::new(0);
/// The gate asking now, with its question's number.
static CHILD: Mutex<Option<(u64, Child)>> = Mutex::new(None);

pub(crate) fn ask_mode() -> bool {
    ASK_MODE.load(Ordering::Relaxed)
}

/// The card opens: nothing asked, the selection read on a thread.
fn begin() {
    ASK_MODE.store(true, Ordering::Relaxed);
    stop();
    let gen = {
        let Ok(mut a) = ASK.lock() else { return };
        let gen = a.gen.wrapping_add(1);
        *a = Ask { gen, ..Ask::default() };
        gen
    };
    let _ = std::thread::Builder::new().name("ask-selection".into()).spawn(move || {
        let Some(text) = crate::controls::out_of("wl-paste", &["--primary", "--no-newline"]) else { return };
        let text = selection_of(&text);
        if text.is_empty() {
            return;
        }
        if let Ok(mut a) = ASK.lock() {
            if a.gen == gen && a.phase == Phase::Idle {
                a.selection = Some(text);
            }
        }
        crate::controls::read_again(LABEL);
    });
}

/// What of a selection goes: trimmed, at most [`SELECTION_MOST`] letters.
fn selection_of(text: &str) -> String {
    text.trim().chars().take(SELECTION_MOST).collect()
}

/// The card closes (however it went): the gate it started is ended.
pub(crate) fn end() {
    ASK_MODE.store(false, Ordering::Relaxed);
    stop();
    if let Ok(mut a) = ASK.lock() {
        a.gen = a.gen.wrapping_add(1);
    }
    if let Ok(mut t) = crate::controls::TYPING.lock() {
        if t.as_ref().is_some_and(|(k, _)| *k == ASK_KEY) {
            *t = None;
        }
    }
}

/// End the gate asking now, by its own handle.
fn stop() {
    let child = CHILD.lock().ok().and_then(|mut c| c.take());
    if let Some((_, mut child)) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Ask `question`: the old answer goes, the gate starts on a thread of its own.
fn ask(question: &str) {
    let question: String = question.trim().chars().take(QUESTION_MOST).collect();
    if question.is_empty() {
        return;
    }
    stop();
    let (gen, selection) = {
        let Ok(mut a) = ASK.lock() else { return };
        a.gen = a.gen.wrapping_add(1);
        a.question = question.clone();
        a.answer.clear();
        a.phase = Phase::Asked;
        (a.gen, a.selection.clone())
    };
    let _ = std::thread::Builder::new().name("ask-golem".into()).spawn(move || run_gate(gen, &question, selection.as_deref()));
}

/// The gate's arguments for a question.
fn gate_args(question: &str, selection: Option<&str>) -> Vec<String> {
    let mut args = vec!["ask".to_owned(), "--json".to_owned()];
    if let Some(s) = selection.filter(|s| !s.is_empty()) {
        args.push("--selection".to_owned());
        args.push(s.to_owned());
    }
    // (After `--`: a question that begins with a dash is still the question.)
    args.push("--".to_owned());
    args.push(question.to_owned());
    args
}

/// Run the gate for question `gen` and follow what it says.
fn run_gate(gen: u64, question: &str, selection: Option<&str>) {
    run_program(&gate_program(), gen, question, selection);
}

/// [`run_gate`] with the program named (a made-up gate in the tests).
fn run_program(program: &str, gen: u64, question: &str, selection: Option<&str>) {
    let mine = |a: &Ask| a.gen == gen;
    let spawned = Command::new(program)
        .args(gate_args(question, selection))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            let code = if e.kind() == std::io::ErrorKind::NotFound { "not_installed" } else { "failed" };
            if let Ok(mut a) = ASK.lock() {
                if mine(&a) {
                    a.phase = Phase::Error(code.to_owned());
                }
            }
            crate::controls::read_again(LABEL);
            return;
        }
    };
    let out = child.stdout.take();
    // (Kept where a close can end it — unless a newer question or a close
    // came while it was starting: then it is ended here, by its handle.)
    if let Ok(mut c) = CHILD.lock() {
        if ASK.lock().is_ok_and(|a| mine(&a)) {
            *c = Some((gen, child));
        } else {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
    }
    let mut last = Instant::now() - REDRAW_EVERY;
    if let Some(out) = out {
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            let Some(event) = parse_line(&line) else { continue };
            let last_word = matches!(event, AskEvent::Done | AskEvent::Error { .. });
            {
                let Ok(mut a) = ASK.lock() else { break };
                if !mine(&a) {
                    break;
                }
                a.take(event);
            }
            if last_word || last.elapsed() >= REDRAW_EVERY {
                last = Instant::now();
                crate::controls::read_again(LABEL);
            }
        }
    }
    // Reaped, if it is still ours (a close took and ended it otherwise).
    let child = CHILD.lock().ok().and_then(|mut c| if c.as_ref().is_some_and(|(g, _)| *g == gen) { c.take() } else { None });
    if let Some((_, mut child)) = child {
        let _ = child.wait();
    }
    if let Ok(mut a) = ASK.lock() {
        if !mine(&a) {
            return;
        }
        a.ended();
    }
    crate::controls::read_again(LABEL);
}

/// Whether `key` is one of the page's picks (made on the settings' worker).
pub(crate) fn is_key(key: &str) -> bool {
    matches!(key, "ai-switch" | "ai-where" | "ai-fetch" | "ai-sel" | ASK_KEY)
}

/// A pick of the page, on the settings' worker.
pub(crate) fn apply(key: &str, value: &str) {
    match key {
        "ai-switch" => {
            let mut cmd = Command::new(gate_program());
            cmd.arg(if value == "on" { "on" } else { "off" });
            // (Off stops the model: a service, which may take a moment.)
            if crate::controls::finish_within(cmd, false, Duration::from_secs(15)).is_none() {
                tracing::warn!("ai: golem-gate {value} did not succeed");
            }
        }
        "ai-where" => {
            let to = if value == "claude" { "claude" } else { "local" };
            if !crate::controls::run_of(&gate_program(), &["use", to]) {
                tracing::warn!("ai: golem-gate use {to} did not succeed");
            }
        }
        "ai-fetch" => {
            if !crate::controls::run_of(&gate_program(), &["fetch"]) {
                tracing::warn!("ai: golem-gate fetch did not succeed");
            }
        }
        "ai-sel" => {
            if let Ok(mut a) = ASK.lock() {
                a.selection = None;
            }
        }
        // (A click on the field: it has the keys already.)
        _ => {}
    }
}

/// The page (`controls::read("AI")`, on the settings' worker).
pub(crate) fn view(view: &mut ControlView) {
    if ask_mode() {
        let ask = ASK.lock().map(|a| a.clone()).unwrap_or_default();
        let typing = crate::controls::TYPING.lock().ok().and_then(|t| t.clone()).filter(|(k, _)| *k == ASK_KEY).map(|(_, t)| t);
        ask_view_of(view, &ask, typing.as_deref(), claude_chosen());
    } else {
        let status = crate::controls::out_of(&gate_program(), &["status", "--json"]).and_then(|t| parse_status(&t));
        settings_view_of(view, status.as_ref());
    }
}

/// A size in GB, one decimal.
fn size_words(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// Controls → AI.
/// Where the answers are made, said plainly: what leaves, and to whom.
fn honest_words(claude: bool) -> &'static str {
    if claude {
        tr("Answers are made by Claude, at Anthropic: what you ask, and what you hand it, goes there.")
    } else {
        tr("Answers are made on this computer. Nothing leaves it.")
    }
}

fn settings_view_of(view: &mut ControlView, status: Option<&Status>) {
    view.subtitle = tr("Ask questions about this computer and StandardOS.").to_owned();
    let honest = Group { centred: true, ..line_of(honest_words(status.is_some_and(Status::claude)).to_owned()) };
    let Some(s) = status.filter(|s| s.installed) else {
        view.groups.push(line_of(tr("AI is not installed on this computer.").to_owned()));
        view.groups.push(line_of(tr("The system option standard.ai.enable adds it.").to_owned()));
        view.groups.push(honest);
        return;
    };
    let mut switch = on_off_of(Some("AI"), "ai-switch", s.on);
    if let Some(first) = switch.choices.first_mut() {
        first.hint = Some(tr("Off until you turn it on. Super+G asks.").to_owned());
    }
    view.groups.push(switch);
    // (A word row: this computer's model, or the owner's own Claude.)
    let claude = s.claude();
    let place = vec![choice_of(tr("This computer"), !claude, "local"), choice_of(tr("Claude"), claude, "claude")];
    view.groups.push(Group { labelled: true, ..group_of(Some("Where it thinks"), "ai-where", place) });
    if s.on {
        if let Some(model) = &s.model {
            view.groups.push(line_of(fill(tr("Model: {model}"), &[("model", model)])));
        }
        match s.state() {
            State::NotDownloaded => {
                let size = s.size_bytes.map(size_words).unwrap_or_default();
                let words = if size.is_empty() {
                    tr("The model is not on this computer yet.").to_owned()
                } else {
                    fill(tr("The model is not on this computer yet ({size})."), &[("size", &size)])
                };
                view.groups.push(line_of(words));
                view.groups.push(Group { buttons: true, ..group_of(None, "ai-fetch", vec![choice_of(tr("Download"), false, "fetch")]) });
            }
            State::Downloading => {
                let n = (s.progress.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).floor() as u32;
                view.groups.push(line_of(fill(tr("Downloading the model… {n} %"), &[("n", &n)])));
            }
            State::Ready => view.groups.push(line_of(tr("Ready. Press Super+G to ask.").to_owned())),
            State::Running => view.groups.push(line_of(tr("Running. It rests by itself when nobody asks.").to_owned())),
            State::Off | State::NotInstalled => {}
        }
    }
    view.groups.push(honest);
}

/// What the card says while a tool runs.
fn tool_words(name: &str) -> &'static str {
    match name {
        "search_manual" | "read_manual" => tr("Reading the manual…"),
        "get_status" => tr("Looking at this computer…"),
        "get_setting" => tr("Reading your settings…"),
        "read_diary" => tr("Reading Golem's diary…"),
        "list_notices" => tr("Reading the notices…"),
        "get_hardware" => tr("Looking at the hardware…"),
        "search_apps" => tr("Looking through the apps…"),
        _ => tr("Looking it up…"),
    }
}

/// What the card says when the gate stopped, by its code.
pub(crate) fn error_words(code: &str) -> &'static str {
    match code {
        "off" => tr("AI is off. Turn it on in Controls → AI."),
        "not_installed" => tr("AI is not installed on this computer."),
        "not_downloaded" => tr("The model is not downloaded yet. Download it in Controls → AI."),
        "unreachable" => tr("The model did not answer. Try again in a moment."),
        "no_claude" => tr("Claude Code is not on this computer. Install it, then sign in with claude in a terminal."),
        "signed_out" => tr("Claude Code is not signed in. Run claude in a terminal once and sign in."),
        _ => tr("Something went wrong. The answer stopped."),
    }
}

/// The answer as it reads on the card: markup the box cannot show taken
/// out, cut at [`ANSWER_MOST`] letters.
pub(crate) fn answer_words(answer: &str) -> String {
    let plain = answer.replace("**", "").replace('`', "");
    let plain = plain.trim();
    if plain.chars().count() <= ANSWER_MOST {
        return plain.to_owned();
    }
    let mut cut: String = plain.chars().take(ANSWER_MOST).collect();
    cut.push('…');
    cut
}

/// The end of a long question, for the field.
fn field_words(text: &str) -> String {
    let n = text.chars().count();
    if n <= FIELD_SHOWN {
        return text.to_owned();
    }
    let tail: String = text.chars().skip(n - FIELD_SHOWN).collect();
    format!("…{tail}")
}

/// The ask card: the field, what goes with it, where the question is, the answer.
fn ask_view_of(view: &mut ControlView, ask: &Ask, typing: Option<&str>, claude: bool) {
    view.subtitle = honest_words(claude).to_owned();
    let (text, on) = match typing {
        Some(t) => (format!("{}▏", field_words(t)), true),
        None if !ask.question.is_empty() => (field_words(&ask.question), false),
        None => (tr("Ask Golem…").to_owned(), false),
    };
    view.groups.push(Group { field: true, width: 520.0, ..group_of(None, ASK_KEY, vec![choice_of(text, on, "__focus")]) });
    if let Some(sel) = &ask.selection {
        let n = sel.chars().count();
        view.groups.push(Group { centred: true, ..line_of(fill(tr("Your selection goes with the question ({n} letters)."), &[("n", &n)])) });
        view.groups.push(Group { buttons: true, ..group_of(None, "ai-sel", vec![choice_of(tr("Leave it out"), false, "drop")]) });
    }
    let said = match &ask.phase {
        Phase::Idle => Some(tr("Ask about this computer or StandardOS. Enter asks, Esc closes.")),
        Phase::Asked => Some(tr("Thinking…")),
        Phase::Waiting => Some(tr("Waking the model…")),
        Phase::Tool(name) => Some(tool_words(name)),
        Phase::Answering | Phase::Done => None,
        Phase::Error(code) => Some(error_words(code)),
    };
    if let Some(said) = said {
        view.groups.push(Group { centred: true, ..line_of(said.to_owned()) });
    }
    let answer = answer_words(&ask.answer);
    if !answer.is_empty() {
        view.groups.push(Group { prose: true, ..line_of(answer) });
    }
}

impl App {
    /// Super+G (`waverunner-ctl ask`): the ask card, or away if it is up.
    pub(crate) fn toggle_ask(&mut self) {
        if self.fast.open && self.fast.boxed == Some(LABEL) && ask_mode() {
            self.close_fast_launch();
            return;
        }
        begin();
        if !(self.fast.open && self.fast.controls) {
            self.toggle_fast_controls();
        }
        let from = self.fast.pill_card;
        self.fast.boxed = Some(LABEL);
        self.fast.enter = None;
        self.quick_open(LABEL, from);
        if let Ok(mut t) = crate::controls::TYPING.lock() {
            *t = Some((ASK_KEY, String::new()));
        }
    }

    /// A key while the ask card's field has the keys: letters go in,
    /// Backspace takes one out, Enter asks, Escape closes the card.
    pub(crate) fn ask_type(&mut self, keysym: Keysym, utf8: Option<&str>, mut text: String) {
        match keysym {
            Keysym::Escape => {
                self.close_fast_launch();
                return;
            }
            Keysym::Return | Keysym::KP_Enter => ask(&text),
            Keysym::BackSpace => {
                text.pop();
            }
            _ => match utf8 {
                Some(t) if !t.is_empty() && t.chars().all(|c| !c.is_control()) && text.chars().count() < QUESTION_MOST => {
                    // (Nothing typed yet: a space starts nothing.)
                    if !(text.is_empty() && t.trim().is_empty()) {
                        text.push_str(t);
                    }
                }
                _ => return,
            },
        }
        if let Ok(mut t) = crate::controls::TYPING.lock() {
            *t = Some((ASK_KEY, text));
        }
        let ui = self.ui_facts();
        self.controls_send(ControlCommand::Read(LABEL, ui));
        self.schedule_frame();
    }

    /// The open AI page is read again every [`WATCH_EVERY`] while it is open
    /// (a download moves, the model starts and rests), and never otherwise.
    pub(crate) fn ai_watch(&mut self) {
        let mine = WATCH.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let timer = calloop::timer::Timer::from_duration(WATCH_EVERY);
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            let open = app.panel.open_control_label() == Some(LABEL) || app.quick.open_control_label() == Some(LABEL);
            if !open || ask_mode() || WATCH.load(Ordering::Relaxed) != mine {
                return calloop::timer::TimeoutAction::Drop;
            }
            let ui = app.ui_facts();
            app.controls_send(ControlCommand::Read(LABEL, ui));
            calloop::timer::TimeoutAction::ToDuration(WATCH_EVERY)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_reads_and_says_its_state() {
        let s = parse_status(r#"{"installed":true,"on":true,"state":"downloading","model":"Qwen3.5 4B","size_bytes":2740937888,"progress":0.42}"#)
            .expect("it reads");
        assert_eq!(s.state(), State::Downloading);
        assert_eq!(s.model.as_deref(), Some("Qwen3.5 4B"));
        assert_eq!(s.size_bytes, Some(2_740_937_888));
        let s = parse_status("\n{\"installed\":false,\"on\":false,\"state\":\"not_installed\"}\n").expect("it reads");
        assert_eq!(s.state(), State::NotInstalled);
        // Installed is what counts; a state it does not know reads as off.
        let s = parse_status(r#"{"installed":true,"on":false,"state":"off"}"#).expect("it reads");
        assert_eq!(s.state(), State::Off);
        assert_eq!(parse_status(r#"{"installed":true,"state":"something new"}"#).map(|s| s.state()), Some(State::Off));
        assert_eq!(parse_status(r#"{"installed":true,"state":"running"}"#).map(|s| s.state()), Some(State::Running));
        assert!(parse_status("golem-gate: no such thing").is_none());
        assert!(parse_status("").is_none());
    }

    #[test]
    fn the_gates_lines_read_and_strangers_are_skipped() {
        assert_eq!(parse_line(r#"{"kind":"waiting"}"#), Some(AskEvent::Waiting));
        assert_eq!(parse_line(r#"{"kind":"tool","name":"search_manual"}"#), Some(AskEvent::Tool("search_manual".into())));
        assert_eq!(parse_line(r#"{"kind":"text","text":"Press "}"#), Some(AskEvent::Text("Press ".into())));
        assert_eq!(parse_line(" {\"kind\":\"done\"}\r"), Some(AskEvent::Done));
        assert_eq!(
            parse_line(r#"{"kind":"error","code":"off","message":"AI is off"}"#),
            Some(AskEvent::Error { code: "off".into(), message: "AI is off".into() })
        );
        // An error with no code is a failure.
        assert_eq!(parse_line(r#"{"kind":"error"}"#), Some(AskEvent::Error { code: "failed".into(), message: String::new() }));
        assert_eq!(parse_line(r#"{"kind":"thinking"}"#), None);
        assert_eq!(parse_line("Loading model…"), None);
        assert_eq!(parse_line(""), None);
    }

    #[test]
    fn an_answer_streams_in_and_a_silent_end_is_a_failure() {
        let mut a = Ask { phase: Phase::Asked, ..Ask::default() };
        for line in [r#"{"kind":"waiting"}"#, r#"{"kind":"tool","name":"get_status"}"#] {
            a.take(parse_line(line).expect("reads"));
        }
        assert_eq!(a.phase, Phase::Tool("get_status".into()));
        a.take(AskEvent::Text("You are on ".into()));
        a.take(AskEvent::Text("26.05.".into()));
        assert_eq!((a.answer.as_str(), &a.phase), ("You are on 26.05.", &Phase::Answering));
        a.ended();
        assert_eq!(a.phase, Phase::Done, "what was written stands");
        let mut b = Ask { phase: Phase::Waiting, ..Ask::default() };
        b.ended();
        assert_eq!(b.phase, Phase::Error("failed".into()));
        let mut c = Ask::default();
        c.take(AskEvent::Error { code: "off".into(), message: String::new() });
        c.ended();
        assert_eq!(c.phase, Phase::Error("off".into()), "the gate's own word stays");
    }

    #[test]
    fn the_selection_goes_as_an_argument_never_as_the_question() {
        assert_eq!(gate_args("What is this?", None), ["ask", "--json", "--", "What is this?"]);
        assert_eq!(gate_args("Translate this", Some("Hola")), ["ask", "--json", "--selection", "Hola", "--", "Translate this"]);
        assert_eq!(gate_args("--json?", Some("")), ["ask", "--json", "--", "--json?"]);
        let long = "x".repeat(SELECTION_MOST + 50);
        assert_eq!(selection_of(&format!("  {long}  ")).chars().count(), SELECTION_MOST);
    }

    #[test]
    fn the_page_says_each_state_in_words() {
        let mut v = ControlView::default();
        settings_view_of(&mut v, None);
        assert!(v.groups[0].caption.as_deref().is_some_and(|c| c.contains("not installed")));
        assert!(v.groups.iter().all(|g| g.key != "ai-switch"), "no switch where there is no AI");
        let s = Status { installed: true, on: false, provider: String::new(), state: "off".into(), model: Some("Qwen3.5 4B".into()), size_bytes: Some(2_740_937_888), progress: None };
        let mut v = ControlView::default();
        settings_view_of(&mut v, Some(&s));
        assert_eq!(v.groups[0].key, "ai-switch");
        assert!(v.groups[0].choices[1].on, "off until the owner turns it on");
        assert!(v.groups.iter().all(|g| g.key != "ai-fetch"));
        let mut v = ControlView::default();
        settings_view_of(&mut v, Some(&Status { on: true, state: "not_downloaded".into(), ..s.clone() }));
        assert!(v.groups.iter().any(|g| g.caption.as_deref().is_some_and(|c| c.contains("2.7 GB"))));
        assert!(v.groups.iter().any(|g| g.key == "ai-fetch" && g.buttons));
        let mut v = ControlView::default();
        settings_view_of(&mut v, Some(&Status { on: true, state: "downloading".into(), progress: Some(0.426), ..s.clone() }));
        assert!(v.groups.iter().any(|g| g.caption.as_deref().is_some_and(|c| c.contains("42 %"))));
        assert!(v.groups.last().and_then(|g| g.caption.as_deref()).is_some_and(|c| c.contains("Nothing leaves")));
        let place = v.groups.iter().find(|g| g.key == "ai-where").expect("where it thinks");
        assert!(place.choices[0].on && !place.choices[1].on, "this computer's unless the owner chose");
        // Claude: nothing to download, and the page says where the question goes.
        let c = Status { on: true, provider: "claude".into(), state: "ready".into(), model: Some("Claude Opus".into()), size_bytes: None, ..s.clone() };
        let mut v = ControlView::default();
        settings_view_of(&mut v, Some(&c));
        let place = v.groups.iter().find(|g| g.key == "ai-where").unwrap();
        assert!(place.choices[1].on);
        assert!(v.groups.iter().all(|g| g.key != "ai-fetch"));
        assert!(v.groups.iter().any(|g| g.caption.as_deref() == Some("Model: Claude Opus")));
        assert!(v.groups.last().and_then(|g| g.caption.as_deref()).is_some_and(|c| c.contains("at Anthropic")));
        assert_eq!(parse_status(r#"{"installed":true,"on":true,"provider":"claude","state":"ready"}"#).map(|s| s.claude()), Some(true));
        assert_eq!(parse_status(r#"{"installed":true,"on":true,"state":"ready"}"#).map(|s| s.claude()), Some(false), "a gate from before the choice");
    }

    #[test]
    fn the_card_shows_the_field_the_state_and_the_answer() {
        let mut v = ControlView::default();
        ask_view_of(&mut v, &Ask::default(), Some(""), false);
        assert!(v.subtitle.contains("Nothing leaves"));
        let mut c = ControlView::default();
        ask_view_of(&mut c, &Ask::default(), Some(""), true);
        assert!(c.subtitle.contains("at Anthropic"), "the card says where the question goes");
        assert_eq!(v.groups[0].key, ASK_KEY);
        assert!(v.groups[0].field && v.groups[0].choices[0].on);
        assert!(v.groups.iter().all(|g| !g.prose), "no answer before a question");
        let ask = Ask {
            question: "How do I take a screenshot?".into(),
            selection: Some("some text".into()),
            phase: Phase::Tool("search_manual".into()),
            answer: String::new(),
            gen: 3,
        };
        let mut v = ControlView::default();
        ask_view_of(&mut v, &ask, None, false);
        assert_eq!(v.groups[0].choices[0].text, "How do I take a screenshot?");
        assert!(v.groups.iter().any(|g| g.key == "ai-sel"));
        assert!(v.groups.iter().any(|g| g.caption.as_deref() == Some("Reading the manual…")));
        let done = Ask { phase: Phase::Done, answer: "Press **Print**.\n\nThe picture goes to `Pictures`.".into(), selection: None, ..ask };
        let mut v = ControlView::default();
        ask_view_of(&mut v, &done, None, false);
        let prose = v.groups.iter().find(|g| g.prose).and_then(|g| g.caption.clone()).unwrap_or_default();
        assert_eq!(prose, "Press Print.\n\nThe picture goes to Pictures.");
        let off = Ask { phase: Phase::Error("off".into()), answer: String::new(), ..done };
        let mut v = ControlView::default();
        ask_view_of(&mut v, &off, None, false);
        assert!(v.groups.iter().any(|g| g.caption.as_deref() == Some("AI is off. Turn it on in Controls → AI.")));
    }

    /// A made-up gate, end to end: its lines become the card's answer; a
    /// gate that hangs is ended by its own handle when the card closes. (One
    /// test: `ASK` and `CHILD` are the process's.)
    #[test]
    fn a_made_up_gate_streams_and_a_hung_one_is_ended_by_its_handle() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ai-page-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let script = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).expect("written");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("made runnable");
            p.to_string_lossy().into_owned()
        };
        // It prints what it was asked with, so the test sees the arguments.
        let talks = script(
            "talks",
            r#"echo '{"kind":"waiting"}'; echo '{"kind":"tool","name":"get_status"}'; echo 'a stray line'
printf '{"kind":"text","text":"%s|"}\n' "$@"; echo '{"kind":"text","text":"26.05"}'; echo '{"kind":"done"}'"#,
        );
        let gen = {
            let mut a = ASK.lock().expect("ask");
            a.gen += 1;
            a.answer.clear();
            a.gen
        };
        run_program(&talks, gen, "What version?", Some("sel"));
        {
            let a = ASK.lock().expect("ask");
            assert_eq!(a.phase, Phase::Done);
            assert_eq!(a.answer, "ask|--json|--selection|sel|--|What version?|26.05");
        }
        assert!(CHILD.lock().expect("child").is_none(), "the gate was reaped");

        // One that hangs: the close ends it, and its thread changes nothing after.
        let hangs = script("hangs", r#"echo '{"kind":"waiting"}'; exec sleep 30"#);
        let gen = {
            let mut a = ASK.lock().expect("ask");
            a.gen += 1;
            a.answer.clear();
            a.phase = Phase::Asked;
            a.gen
        };
        let started = Instant::now();
        let t = std::thread::spawn(move || run_program(&hangs, gen, "q", None));
        while CHILD.lock().expect("child").is_none() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        while ASK.lock().expect("ask").phase != Phase::Waiting && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        ASK.lock().expect("ask").gen += 1;
        stop();
        t.join().expect("the reader ends");
        assert!(started.elapsed() < Duration::from_secs(10), "ended, not waited out");
        assert_eq!(ASK.lock().expect("ask").phase, Phase::Waiting, "a left question changes nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_question_shows_its_end_and_a_long_answer_is_cut() {
        let q = "a".repeat(10) + &"b".repeat(FIELD_SHOWN);
        let shown = field_words(&q);
        assert!(shown.starts_with('…') && shown.ends_with('b') && !shown.contains('a'));
        assert_eq!(field_words("short"), "short");
        let long = "word ".repeat(ANSWER_MOST);
        assert_eq!(answer_words(&long).chars().count(), ANSWER_MOST + 1);
    }
}

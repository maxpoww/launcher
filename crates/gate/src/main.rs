//! golem-gate — ASK GOLEM's gate (A1 of the build plan): the only way from
//! the owner to the model and back. It runs as the owner, one question at a
//! time, and does nothing while the owner's switch is off. It holds the loop
//! (model ↔ tools, `chat.rs`), the two providers — the LOCAL model's
//! OpenAI-shaped server on its Unix socket (no account, no key, nothing
//! leaves the computer), or CLAUDE through the owner's own Claude Code
//! (`claude.rs`, the owner's choice: the question goes to Anthropic) —, the
//! read-only tools (`tools.rs`) and the ACTIVITY record: what was asked and
//! which tools ran, in the owner's own folder
//! (`~/.local/state/golem/ai-activity.jsonl`).
//!
//!   golem-gate ask [--json] [--selection TEXT] QUESTION   the answer, as it comes
//!   golem-gate status [--json]                            where the AI stands
//!   golem-gate on | off                                   the owner's switch (off stops the model)
//!   golem-gate use local | claude [MODEL]                 where the answers are made
//!   golem-gate fetch                                      download the model (root's unit, verified)
//!   golem-gate stop                                       stop the model now
//!   golem-gate tool NAME [JSON]                           one tool's answer, as the model would get it
//!   golem-gate mcp --relay SOCKET                         (Claude Code starts it: Golem's tools over MCP)
//!   golem-gate eval --socket PATH [--cases FILE] [--only ID] [--json-out FILE]
//!
//! `--json` (the dock's Ask card) prints one object a line:
//!   {"kind":"waiting"} · {"kind":"tool","name":…} · {"kind":"text","text":…}
//!   · {"kind":"done"} · {"kind":"error","code":"off|not_installed|not_downloaded|unreachable|failed|no_claude|signed_out","message":…}
//!
//! `--socket PATH` (or GOLEM_GATE_SOCKET) talks to a server started by hand
//! (a check, the eval): no switch, no unit.

mod chat;
mod claude;
mod eval;
mod http;
#[cfg(test)]
mod rig;
mod state;
mod tools;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::chat::Event;
use crate::state::{Provider, State};

/// Why a question got no answer, as the dock says it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Why {
    Off,
    NotInstalled,
    NotDownloaded,
    Unreachable,
    Failed,
    NoClaude,
    SignedOut,
}

impl Why {
    fn code(self) -> &'static str {
        match self {
            Why::Off => "off",
            Why::NotInstalled => "not_installed",
            Why::NotDownloaded => "not_downloaded",
            Why::Unreachable => "unreachable",
            Why::Failed => "failed",
            Why::NoClaude => "no_claude",
            Why::SignedOut => "signed_out",
        }
    }
    fn words(self) -> &'static str {
        match self {
            Why::Off => "Ask Golem is off. Turn it on in Controls → AI, or with `ai on`.",
            Why::NotInstalled => "AI is not on this computer (the system option standard.ai.enable).",
            Why::NotDownloaded => "The model is not downloaded yet: Controls → AI → Download, or `ai download`.",
            Why::Unreachable => "The model did not start.",
            Why::Failed => "The model could not answer.",
            Why::NoClaude => "Claude Code is not on this computer: install it, then sign in with `claude`.",
            Why::SignedOut => "Claude Code is not signed in: run `claude` in a terminal once and sign in.",
        }
    }
}

struct Failure(Why, String);

/// What `ask` prints: plain text for a person, JSON lines for the dock.
struct Out {
    json: bool,
}

impl Out {
    fn line(&self, v: Value) {
        let mut o = std::io::stdout().lock();
        let _ = writeln!(o, "{v}");
        let _ = o.flush();
    }
    fn event(&self, e: &Event) {
        match e {
            Event::Text(t) if self.json => self.line(json!({ "kind": "text", "text": t })),
            Event::Text(t) => {
                let mut o = std::io::stdout().lock();
                let _ = o.write_all(t.as_bytes());
                let _ = o.flush();
            }
            Event::Tool { name, .. } if self.json => self.line(json!({ "kind": "tool", "name": name })),
            Event::Tool { name, .. } => eprintln!("· {}", tool_words(name)),
        }
    }
    fn waiting(&self) {
        if self.json {
            self.line(json!({ "kind": "waiting" }));
        } else {
            eprintln!("· waking the model…");
        }
    }
    fn done(&self) {
        if self.json {
            self.line(json!({ "kind": "done" }));
        } else {
            println!();
        }
    }
    fn fail(&self, f: &Failure) {
        if self.json {
            self.line(json!({ "kind": "error", "code": f.0.code(), "message": f.1 }));
        } else {
            eprintln!("ai: {}", f.1);
        }
    }
}

fn tool_words(name: &str) -> &'static str {
    match name {
        "search_manual" | "read_manual" => "reading the manual",
        "get_status" => "looking at this computer",
        "get_setting" => "reading a setting",
        "read_diary" => "reading Golem's diary",
        "list_notices" => "reading the notices",
        "get_hardware" => "looking at the hardware",
        "search_apps" => "looking for apps",
        _ => "reading",
    }
}

fn systemctl(verb: &str, unit: &str) -> Result<()> {
    let status = Command::new("systemctl")
        .args(["--no-ask-password", verb, unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .context("systemctl")?;
    if !status.success() {
        bail!("systemctl {verb} {unit} failed");
    }
    Ok(())
}

/// Waits until the server answers `/health` with 200 (it says 503 while it
/// loads the model).
fn healthy(socket: &Path, within: Duration) -> bool {
    let began = Instant::now();
    while began.elapsed() < within {
        if let Ok(r) = http::request(socket, "GET", "/health", None, Duration::from_secs(5)) {
            let ok = r.status == 200;
            // (Its few words read, so the server does not write into a
            // closed socket.)
            let _ = std::io::copy(&mut std::io::Read::take(r.body, 4096), &mut std::io::sink());
            if ok {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

/// The model, up and answering: started by its unit if it is not.
fn reach_model(out: &Out, root: &Path) -> std::result::Result<(PathBuf, String), Failure> {
    let facts = state::facts(root).ok_or_else(|| Failure(Why::NotInstalled, Why::NotInstalled.words().into()))?;
    if !state::is_on(&state::switch_file()) {
        return Err(Failure(Why::Off, Why::Off.words().into()));
    }
    if !state::verified(&facts, root) {
        return Err(Failure(Why::NotDownloaded, Why::NotDownloaded.words().into()));
    }
    let socket = state::at(root, &facts.socket.to_string_lossy());
    if !healthy(&socket, Duration::from_millis(1)) {
        out.waiting();
        if !state::unit_up(root, &facts.units.model) {
            systemctl("start", &facts.units.model).map_err(|e| Failure(Why::Unreachable, format!("{} ({e:#})", Why::Unreachable.words())))?;
        }
        if !healthy(&socket, Duration::from_secs(240)) {
            return Err(Failure(Why::Unreachable, Why::Unreachable.words().into()));
        }
    }
    Ok((socket, facts.model.id))
}

/// One line more in the owner's activity record (kept to about a megabyte).
fn record(question: &str, selection: bool, calls: &[(String, String)], answer_chars: usize, ok: bool) {
    let dir = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .map(|d| d.join("golem"));
    let Some(dir) = dir else { return };
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("ai-activity.jsonl");
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let line = json!({
        "v": 1,
        "at": at,
        "asked": tools::cut(question, 500),
        "with_selection": selection,
        "tools": calls.iter().map(|(n, a)| json!({ "name": n, "args": tools::cut(a, 200) })).collect::<Vec<_>>(),
        "answer_chars": answer_chars,
        "ok": ok,
    });
    append_activity(&file, &line.to_string(), ACTIVITY_MAX);
}

/// About how big the activity record grows before its older half goes.
const ACTIVITY_MAX: u64 = 1_000_000;

/// `line` at the end of the record, its older half dropped past `max` bytes —
/// one writer at a time (GATE-3: two gates at once, the Ask card's and the
/// card's hand, each read the whole file, wrote half back and appended, and
/// lines of the other were lost).
fn append_activity(file: &Path, line: &str, max: u64) {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).read(true).append(true).mode(0o600).open(file) else {
        return;
    };
    // (Released when `f` closes.)
    if f.lock().is_err() {
        return;
    }
    if f.metadata().is_ok_and(|m| m.len() > max) {
        let mut text = String::new();
        if f.read_to_string(&mut text).is_ok() {
            let keep: Vec<&str> = text.lines().collect();
            let half = keep[keep.len() / 2..].join("\n") + "\n";
            if f.set_len(0).is_err() || f.write_all(half.as_bytes()).is_err() {
                return;
            }
        }
    }
    let _ = writeln!(f, "{line}");
}

fn ask(args: &[String]) -> Result<ExitCode> {
    let mut json_out = false;
    let mut selection = None;
    let mut socket = std::env::var_os("GOLEM_GATE_SOCKET").map(PathBuf::from);
    let mut words = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json_out = true,
            "--selection" => selection = it.next().cloned(),
            "--socket" => socket = it.next().map(PathBuf::from),
            "--" => words.extend(it.by_ref().cloned()),
            _ => words.push(a.clone()),
        }
    }
    let question = words.join(" ");
    let out = Out { json: json_out };
    if question.trim().is_empty() {
        out.fail(&Failure(Why::Failed, "ask what?".into()));
        return Ok(ExitCode::from(2));
    }
    let root = state::root();
    let switch = state::switch_file();
    if socket.is_none() && state::provider(&switch) == Provider::Claude {
        return Ok(ask_claude(&out, &root, &switch, &question, selection.as_deref()));
    }
    let reached = match socket {
        Some(s) => Ok((s, std::env::var("GOLEM_GATE_MODEL").unwrap_or_else(|_| "local".into()))),
        None => reach_model(&out, &root),
    };
    let (socket, model_name) = match reached {
        Ok(r) => r,
        Err(f) => {
            out.fail(&f);
            return Ok(ExitCode::from(1));
        }
    };
    let mut model = chat::Socket { path: &socket };
    let mut machine = tools::Machine::new(root);
    let played = chat::ask(&mut model, &model_name, &mut machine, &question, selection.as_deref(), &mut |e| out.event(&e));
    match played {
        Ok(o) => {
            record(&question, selection.is_some(), &o.calls, o.answer.chars().count(), true);
            out.done();
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            record(&question, selection.is_some(), &[], 0, false);
            out.fail(&Failure(Why::Failed, format!("{} ({e:#})", Why::Failed.words())));
            Ok(ExitCode::from(1))
        }
    }
}

/// The question to Claude (the owner chose it): the system's yes and the
/// owner's switch first, as for the local model.
fn ask_claude(out: &Out, root: &Path, switch: &Path, question: &str, selection: Option<&str>) -> ExitCode {
    let fail = |why: Why, words: String| {
        out.fail(&Failure(why, words));
        ExitCode::from(1)
    };
    if state::facts(root).is_none() {
        return fail(Why::NotInstalled, Why::NotInstalled.words().into());
    }
    if !state::is_on(switch) {
        return fail(Why::Off, Why::Off.words().into());
    }
    let Some(program) = claude::program() else {
        return fail(Why::NoClaude, Why::NoClaude.words().into());
    };
    let gate = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("golem-gate"));
    let mut machine = tools::Machine::new(root.to_path_buf());
    let model = state::claude_model(switch);
    match claude::ask(&program, &gate, &model, &mut machine, question, selection, &mut |e| out.event(&e)) {
        Ok(o) => {
            record(question, selection.is_some(), &o.calls, o.answer.chars().count(), true);
            out.done();
            ExitCode::SUCCESS
        }
        Err(e) => {
            record(question, selection.is_some(), &[], 0, false);
            match e {
                claude::Fail::NotThere => fail(Why::NoClaude, Why::NoClaude.words().into()),
                claude::Fail::SignedOut(said) => fail(Why::SignedOut, format!("{} ({said})", Why::SignedOut.words())),
                claude::Fail::Failed(said) => fail(Why::Failed, format!("{} ({said})", Why::Failed.words())),
            }
        }
    }
}

fn status(args: &[String]) -> ExitCode {
    let s = state::status(&state::root(), &state::switch_file());
    if args.iter().any(|a| a == "--json") {
        println!("{}", serde_json::to_string(&s).unwrap_or_default());
        return ExitCode::SUCCESS;
    }
    let model = s.model.clone().unwrap_or_default();
    let gb = s.size_bytes.map_or(0.0, |b| b as f64 / 1e9);
    let words = match s.state {
        State::Ready if s.provider == Provider::Claude => format!("On. Answers are made by {model}, at Anthropic, through Claude Code."),
        State::NotInstalled => "AI is not on this computer.".to_string(),
        State::Off => "Ask Golem is off. `ai on` turns it on.".to_string(),
        State::NotDownloaded => format!("On. The model ({model}, {gb:.1} GB) is not downloaded yet: `ai download`."),
        State::Downloading => format!("On. Downloading {model}: {:.0} %.", s.progress.unwrap_or(0.0) * 100.0),
        State::Ready => format!("On. {model} is ready; it starts with the first question."),
        State::Running => format!("On. {model} is running."),
    };
    println!("{words}");
    ExitCode::SUCCESS
}

fn switch(on: bool) -> Result<ExitCode> {
    let root = state::root();
    if state::facts(&root).is_none() {
        eprintln!("ai: {}", Why::NotInstalled.words());
        return Ok(ExitCode::from(1));
    }
    state::set_on(&state::switch_file(), on).context("cannot write the switch")?;
    if !on {
        if let Some(f) = state::facts(&root) {
            if state::unit_up(&root, &f.units.model) {
                let _ = systemctl("stop", &f.units.model);
            }
        }
        println!("Ask Golem is off.");
    } else {
        println!("Ask Golem is on.");
    }
    Ok(ExitCode::SUCCESS)
}

/// Where the answers are made: `use local`, `use claude [MODEL]`.
fn choose(args: &[String]) -> Result<ExitCode> {
    let Some(p) = args.first().and_then(|w| Provider::from_word(w)) else {
        eprintln!("golem-gate use local | claude [opus|sonnet|haiku|MODEL]");
        return Ok(ExitCode::from(2));
    };
    let file = state::switch_file();
    state::set_provider(&file, p).context("cannot write the switch")?;
    if p == Provider::Claude {
        if let Some(m) = args.get(1) {
            state::set_claude_model(&file, m).context("cannot write the switch")?;
        }
        let model = state::claude_model_name(&state::claude_model(&file));
        println!("Answers are made by {model}, at Anthropic: what you ask, and what you hand it, goes there.");
    } else {
        // (Claude's turn over: the local model is the one asked again.)
        println!("Answers are made on this computer. Nothing leaves it.");
    }
    Ok(ExitCode::SUCCESS)
}

fn unit(which: &str, verb: &str) -> Result<ExitCode> {
    let root = state::root();
    let Some(f) = state::facts(&root) else {
        eprintln!("ai: {}", Why::NotInstalled.words());
        return Ok(ExitCode::from(1));
    };
    if verb == "start" && !state::is_on(&state::switch_file()) {
        eprintln!("ai: {}", Why::Off.words());
        return Ok(ExitCode::from(1));
    }
    let name = if which == "fetch" { f.units.fetch } else { f.units.model };
    // The download takes minutes: started, not waited for (`--no-block`).
    let mut cmd = Command::new("systemctl");
    cmd.arg("--no-ask-password");
    if which == "fetch" {
        cmd.arg("--no-block");
    }
    let ok = cmd.args([verb, &name]).stdin(Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok {
        eprintln!("ai: could not {verb} {name}");
        return Ok(ExitCode::from(1));
    }
    if which == "fetch" {
        println!("Downloading {} ({:.1} GB). `ai` says how far it is.", f.model.name, f.model.size as f64 / 1e9);
    }
    Ok(ExitCode::SUCCESS)
}

fn tool(args: &[String]) -> ExitCode {
    let Some(name) = args.first() else {
        eprintln!("golem-gate tool NAME [JSON]: one of {}", tools::names().join(", "));
        return ExitCode::from(2);
    };
    let a: Value = args.get(1).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!({}));
    let mut m = tools::Machine::new(state::root());
    println!("{}", tools::Tools::call(&mut m, name, &a));
    ExitCode::SUCCESS
}

fn run_eval(args: &[String]) -> Result<ExitCode> {
    let mut socket = None;
    let mut cases_file = None;
    let mut only = String::new();
    let mut json_file = None;
    let mut model_name = "local".to_string();
    let mut need = 0.8;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--socket" => socket = it.next().map(PathBuf::from),
            "--cases" => cases_file = it.next().map(PathBuf::from),
            "--only" => only = it.next().cloned().unwrap_or_default(),
            "--json-out" => json_file = it.next().map(PathBuf::from),
            "--model" => model_name = it.next().cloned().unwrap_or(model_name),
            "--need" => need = it.next().and_then(|n| n.parse().ok()).unwrap_or(need),
            other => bail!("eval: unknown argument {other}"),
        }
    }
    let Some(socket) = socket else { bail!("eval: --socket PATH (a server started for the eval)") };
    let text = match cases_file {
        Some(p) => std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?,
        None => include_str!("../../../tools/ai-eval/cases.jsonl").to_string(),
    };
    let cases: Vec<Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|c: &Value| c["id"].as_str().is_some_and(|id| id.contains(&only)))
        .collect();
    let mut model = chat::Socket { path: &socket };
    let (passed, of) = eval::run(&mut model, &model_name, &cases, json_file.as_deref());
    Ok(if of > 0 && passed as f64 / of as f64 >= need { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or(&[]);
    let done = match args.first().map(String::as_str) {
        Some("ask") => ask(rest),
        Some("status") => Ok(status(rest)),
        Some("on") => switch(true),
        Some("off") => switch(false),
        Some("fetch") => unit("fetch", "start"),
        Some("stop") => unit("model", "stop"),
        Some("tool") => Ok(tool(rest)),
        Some("use") => choose(rest),
        Some("mcp") => match rest {
            [flag, relay] if flag == "--relay" => claude::serve(Path::new(relay)).map(|_| ExitCode::SUCCESS),
            _ => {
                eprintln!("golem-gate mcp --relay SOCKET");
                Ok(ExitCode::from(2))
            }
        },
        Some("eval") => run_eval(rest),
        _ => {
            eprintln!("golem-gate ask [--json] [--selection TEXT] QUESTION | status [--json] | on | off | use local|claude [MODEL] | fetch | stop | tool NAME [JSON] | eval --socket PATH");
            Ok(ExitCode::from(2))
        }
    };
    done.unwrap_or_else(|e| {
        eprintln!("golem-gate: {e:#}");
        ExitCode::from(1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;

    /// GATE-3: gates writing the record at once, one of them rotating it,
    /// lose none of each other's lines.
    #[test]
    fn gates_at_once_keep_every_line_of_the_record() {
        let dir = std::env::temp_dir().join(format!("gg-activity-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ai-activity.jsonl");
        // Just past the limit: the first writer rotates.
        let max = 64 * 1024;
        let old: String = (0..max / 16 + 10).map(|i| format!("old line {i:06}\n")).collect();
        std::fs::write(&file, old).unwrap();
        std::thread::scope(|s| {
            for t in 0..8 {
                let file = &file;
                s.spawn(move || {
                    for i in 0..40 {
                        append_activity(file, &format!("gate {t} line {i}"), max);
                    }
                });
            }
        });
        let text = std::fs::read_to_string(&file).unwrap();
        for t in 0..8 {
            for i in 0..40 {
                let want = format!("gate {t} line {i}");
                assert!(text.lines().any(|l| l == want), "lost: {want}");
            }
        }
        assert!(text.len() < (max as usize) * 3 / 4, "it was rotated once: {} bytes", text.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A made-up model server on a Unix socket: it reads each request whole
    /// and answers with the next canned SSE body, chunked.
    fn serve(sock: &Path, answers: Vec<String>) -> std::thread::JoinHandle<Vec<Value>> {
        let _ = std::fs::remove_file(sock);
        let listener = UnixListener::bind(sock).unwrap();
        std::thread::spawn(move || {
            let mut seen = vec![];
            for body in answers {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut len = 0;
                let mut line = String::new();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut data = vec![0; len];
                std::io::Read::read_exact(&mut reader, &mut data).unwrap();
                seen.push(serde_json::from_slice(&data).unwrap());
                let mut w = stream;
                write!(w, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
                // Cut into small chunks, across the events' lines.
                for piece in body.as_bytes().chunks(7) {
                    write!(w, "{:x}\r\n", piece.len()).unwrap();
                    w.write_all(piece).unwrap();
                    write!(w, "\r\n").unwrap();
                }
                write!(w, "0\r\n\r\n").unwrap();
            }
            seen
        })
    }

    fn sse(chunks: &[Value]) -> String {
        let mut s: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
        s.push_str("data: [DONE]\n\n");
        s
    }

    #[test]
    fn a_whole_question_over_a_socket() {
        let dir = std::env::temp_dir().join(format!("golem-gate-sock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("m.sock");
        let first = sse(&[
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"get_setting","arguments":"{\"name\":"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"Night light\"}"}}]}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
        ]);
        let second = sse(&[
            json!({"choices":[{"delta":{"content":"Night light "}}]}),
            json!({"choices":[{"delta":{"content":"follows the sun."}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
        ]);
        let server = serve(&sock, vec![first, second]);
        struct One(Vec<String>);
        impl tools::Tools for One {
            fn call(&mut self, name: &str, args: &Value) -> String {
                self.0.push(format!("{name} {args}"));
                "{\"setting\":\"Night light\",\"value\":{\"follows_the_sun\":true}}".into()
            }
        }
        let mut t = One(vec![]);
        let mut model = chat::Socket { path: &sock };
        let mut seen = vec![];
        let out = chat::ask(&mut model, "tiny", &mut t, "Is night light on?", Some("selected words"), &mut |e| seen.push(e)).unwrap();
        assert_eq!(out.answer, "Night light follows the sun.");
        assert_eq!(t.0, ["get_setting {\"name\":\"Night light\"}"]);
        assert_eq!(seen.len(), 3);
        let sent = server.join().unwrap();
        assert_eq!(sent[0]["model"], "tiny");
        assert_eq!(sent[0]["messages"][1]["content"], "<<<\nselected words\n>>>\n\nIs night light on?");
        assert_eq!(sent[1]["messages"][3]["role"], "tool");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_server_that_refuses_is_an_error_not_a_hang() {
        let dir = std::env::temp_dir().join(format!("golem-gate-sock2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("m.sock");
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let h = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut r = BufReader::new(stream.try_clone().unwrap());
            let mut l = String::new();
            while r.read_line(&mut l).unwrap() > 2 {
                l.clear();
            }
            let mut w = stream;
            write!(w, "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 40\r\n\r\n{{\"error\":{{\"message\":\"Loading model\"}}}}").unwrap();
        });
        let mut model = chat::Socket { path: &sock };
        let mut t = tools::Machine::new(dir.clone());
        let e = chat::ask(&mut model, "m", &mut t, "hi", None, &mut |_| {}).unwrap_err();
        assert!(format!("{e:#}").contains("503"), "{e:#}");
        h.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_codes_are_the_docks() {
        assert_eq!(
            [Why::Off, Why::NotInstalled, Why::NotDownloaded, Why::Unreachable, Why::Failed, Why::NoClaude, Why::SignedOut].map(Why::code),
            ["off", "not_installed", "not_downloaded", "unreachable", "failed", "no_claude", "signed_out"]
        );
    }
}

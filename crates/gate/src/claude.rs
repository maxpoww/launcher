//! CLAUDE: the answers made by Claude, at Anthropic, through the Claude Code
//! program the owner signed in to — their own account, no key of ours. The
//! owner's choice ("Where it thinks", Controls → AI, or `golem-gate use
//! claude`), never the default: the local model keeps everything here.
//!
//! What goes there: the question, and what the owner handed with it (the
//! selection, a card's session) — and what Golem's tools answer when Claude
//! asks them. Claude Code runs with NONE of its own tools (`--tools ""`: no
//! shell, no files, no web), none of the owner's settings, hooks, skills or
//! MCP servers (`--setting-sources ""`, `disableAllHooks`,
//! `--strict-mcp-config`, `--disable-slash-commands`), keeps no transcript
//! (`--no-session-persistence`) and starts in an empty room of its own
//! (`$XDG_STATE_HOME/golem/claude-room`, so no project's memory or
//! CLAUDE.md is read). The question goes in on its standard input, never on
//! a command line others could list.
//!
//! THE TOOLS: Golem's eight read-only ones and nothing else, over MCP. The
//! MCP server is this program (`golem-gate mcp --relay SOCKET`), and it only
//! RELAYS: each call goes over a socket in the owner's runtime folder to the
//! gate that asked, which runs it here, shows it (the dock's "Reading the
//! manual…") and keeps it in the activity record, as the local loop does.
//! Claude Code may run in a container (Golem's `ups` puts it in one) — the
//! relay works across, and the tools still read this computer.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::chat::{self, Event, Outcome};
use crate::tools::{self, Tools};

/// The longest a question may take, tools and all.
const TIMEOUT: Duration = Duration::from_secs(180);
/// How long Claude Code may stay after its output ended, and how long what it
/// said on stderr is waited for then (GATE-3: a `wait()` with no end hung the
/// gate until the dock's three-minute watchdog when it closed its output but
/// stayed, or a child of it kept stderr open).
const AFTER_OUTPUT: Duration = Duration::from_secs(3);
/// Rounds of tool calls Claude may make before it must answer.
const MAX_TURNS: u32 = 8;
/// How hard it thinks: these are short answers.
const EFFORT: &str = "low";
/// The MCP server's name: its tools reach Claude as `mcp__golem__<name>`.
const SERVER: &str = "golem";
/// What Claude is told besides the eval kit's rules: the answer is shown
/// as plain words in a box (the local model's prompt is the graded one and
/// stays as it is).
const PLAIN: &str = "- Write plain text for a small box: no Markdown (no asterisks, headings or tables). A short list may use dashes.";

/// The system prompt Claude gets.
pub fn system() -> String {
    format!("{}\n{PLAIN}\n", chat::SYSTEM.trim_end())
}

/// Why Claude gave no answer.
#[derive(Debug, PartialEq)]
pub enum Fail {
    /// No Claude Code program on this computer.
    NotThere,
    /// Claude Code is there but not signed in (its own words).
    SignedOut(String),
    /// Anything else, with what was said.
    Failed(String),
}

/// The program: `GOLEM_CLAUDE`, else `claude` on the PATH, else the one
/// Claude Code's installer (and Golem's `ups`) puts in `~/.local/bin`.
pub fn program() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GOLEM_CLAUDE").map(PathBuf::from) {
        return Some(p);
    }
    let on_path = std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|d| d.join("claude")).find(|p| is_program(p)));
    on_path.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin/claude")).filter(|p| is_program(p)))
}

fn is_program(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Claude Code's arguments: no tools of its own, nothing of the owner's,
/// Golem's read-only tools through `mcp_config`, the answer streamed.
pub fn args(model: &str, mcp_config: &str) -> Vec<String> {
    let allowed: Vec<String> = tools::names().iter().map(|n| format!("mcp__{SERVER}__{n}")).collect();
    let system = system();
    let mut a: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--tools",
        "",
        "--strict-mcp-config",
        "--mcp-config",
        mcp_config,
        "--allowedTools",
        &allowed.join(","),
        "--setting-sources",
        "",
        "--settings",
        r#"{"disableAllHooks":true}"#,
        "--no-session-persistence",
        "--disable-slash-commands",
        "--model",
        model,
        "--effort",
        EFFORT,
        "--system-prompt",
        &system,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.extend(["--max-turns".to_string(), MAX_TURNS.to_string()]);
    a
}

/// The MCP server Claude Code starts: this program, relaying to `relay`.
pub fn mcp_config(gate: &Path, relay: &Path) -> String {
    json!({ "mcpServers": { SERVER: {
        "type": "stdio",
        "command": gate.to_string_lossy(),
        "args": ["mcp", "--relay", relay.to_string_lossy()],
    } } })
    .to_string()
}

/// What one line of Claude Code's stream says.
#[derive(Debug, PartialEq)]
pub enum Said {
    /// A piece of the answer.
    Text(String),
    /// The end: the answer whole, or why there is none.
    Done(Result<String, String>),
    Nothing,
}

/// Read one line of `--output-format stream-json`.
pub fn read_line(line: &str) -> Said {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Said::Nothing };
    match v["type"].as_str() {
        Some("stream_event") => {
            let e = &v["event"];
            if e["type"] == "content_block_delta" && e["delta"]["type"] == "text_delta" {
                if let Some(t) = e["delta"]["text"].as_str() {
                    return Said::Text(t.to_string());
                }
            }
            Said::Nothing
        }
        Some("result") => {
            let text = v["result"].as_str().unwrap_or("").to_string();
            let ok = v["subtype"] == "success" && v["is_error"] != true;
            if ok {
                Said::Done(Ok(text))
            } else if !text.is_empty() {
                Said::Done(Err(text))
            } else {
                Said::Done(Err(v["subtype"].as_str().unwrap_or("error").to_string()))
            }
        }
        _ => Said::Nothing,
    }
}

/// Claude Code's own words for "nobody is signed in".
pub fn signed_out(words: &str) -> bool {
    let w = words.to_lowercase();
    w.contains("/login") || w.contains("not logged in") || w.contains("invalid api key") || w.contains("oauth token") || w.contains("authentication_error")
}

/// The room Claude Code starts in: empty, the owner's alone.
fn room() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(std::env::temp_dir);
    state.join("golem").join("claude-room")
}

/// Where the relay listens: the owner's runtime folder (shared with a
/// container Claude Code may run in).
fn relay_path() -> PathBuf {
    let run = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    run.join("golem-gate").join(format!("tools-{}.sock", std::process::id()))
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

enum Msg {
    Line(String),
    Call(String, Value, mpsc::Sender<String>),
    Eof,
}

/// The relay's side here: every call that comes in goes to the loop below.
fn listen(listener: UnixListener, tx: mpsc::Sender<Msg>) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let tx = tx.clone();
        std::thread::spawn(move || {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
            let mut line = String::new();
            let mut reader = BufReader::new(&stream);
            if reader.read_line(&mut line).is_err() {
                return;
            }
            let Ok(asked) = serde_json::from_str::<Value>(&line) else { return };
            let name = asked["name"].as_str().unwrap_or("").to_string();
            let (back, answer) = mpsc::channel();
            if tx.send(Msg::Call(name, asked["args"].clone(), back)).is_err() {
                return;
            }
            let text = answer.recv_timeout(TIMEOUT).unwrap_or_else(|_| json!({ "error": "no answer" }).to_string());
            let mut w = &stream;
            let _ = writeln!(w, "{}", json!({ "text": text }));
        });
    }
}

/// One question, to Claude. `gate` is this program (the MCP server Claude
/// Code starts); `events` sees every tool and every word as they come.
pub fn ask(
    claude: &Path,
    gate: &Path,
    model: &str,
    machine: &mut dyn Tools,
    question: &str,
    selection: Option<&str>,
    events: &mut dyn FnMut(Event),
) -> Result<Outcome, Fail> {
    ask_at(&room(), &relay_path(), claude, gate, model, machine, question, selection, events)
}

/// The same, in a given room and with a given relay (the tests').
#[allow(clippy::too_many_arguments)]
fn ask_at(
    room: &Path,
    relay: &Path,
    claude: &Path,
    gate: &Path,
    model: &str,
    machine: &mut dyn Tools,
    question: &str,
    selection: Option<&str>,
    events: &mut dyn FnMut(Event),
) -> Result<Outcome, Fail> {
    let relay = relay.to_path_buf();
    if let Some(dir) = relay.parent() {
        private_dir(dir).map_err(|e| Fail::Failed(format!("the tools' socket: {e}")))?;
    }
    let _ = std::fs::remove_file(&relay);
    let listener = UnixListener::bind(&relay).map_err(|e| Fail::Failed(format!("the tools' socket: {e}")))?;
    let (tx, rx) = mpsc::channel();
    {
        let tx = tx.clone();
        std::thread::spawn(move || listen(listener, tx));
    }
    let done = run(room, claude, gate, model, &relay, machine, question, selection, events, tx, rx);
    let _ = std::fs::remove_file(&relay);
    done
}

#[allow(clippy::too_many_arguments)]
fn run(
    room: &Path,
    claude: &Path,
    gate: &Path,
    model: &str,
    relay: &Path,
    machine: &mut dyn Tools,
    question: &str,
    selection: Option<&str>,
    events: &mut dyn FnMut(Event),
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
) -> Result<Outcome, Fail> {
    private_dir(room).map_err(|e| Fail::Failed(format!("Claude's room: {e}")))?;
    let mut cmd = Command::new(claude);
    cmd.args(args(model, &mcp_config(gate, relay)))
        .current_dir(room)
        // (Asked from inside a Claude Code session, as a test does: this
        // one is a session of its own.)
        .env_remove("CLAUDECODE")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // It ends with the gate (the dock ends the gate by its handle).
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Fail::NotThere),
        Err(e) => return Err(Fail::Failed(format!("Claude Code did not start: {e}"))),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(chat::user_message(question, selection).as_bytes());
    }
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if tx.send(Msg::Line(line)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Msg::Eof);
        });
    }
    let errors = child.stderr.take().map(|mut err| {
        let (said, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = (&mut err).take(64 * 1024).read_to_string(&mut text);
            let _ = said.send(text);
        });
        heard
    });
    drop(tx);
    let mut outcome = Outcome::default();
    let mut shown = String::new();
    let mut ended: Option<Result<String, String>> = None;
    let deadline = Instant::now() + TIMEOUT;
    // Once its answer is in, the end of its output is waited for only so long
    // (GATE-3: a child of it holding the pipe kept the gate to the timeout).
    let mut stop_at = deadline;
    loop {
        let left = stop_at.saturating_duration_since(Instant::now());
        if left.is_zero() && ended.is_some() {
            break;
        }
        if left.is_zero() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Fail::Failed("Claude took too long".into()));
        }
        match rx.recv_timeout(left) {
            Ok(Msg::Call(name, args, back)) => {
                let a = args.to_string();
                events(Event::Tool { name: name.clone(), args: a.clone() });
                outcome.calls.push((name.clone(), a));
                let answer = if tools::names().contains(&name) {
                    machine.call(&name, &args)
                } else {
                    json!({ "error": format!("there is no tool called {name}") }).to_string()
                };
                let _ = back.send(answer);
            }
            Ok(Msg::Line(line)) => match read_line(&line) {
                Said::Text(t) => {
                    shown.push_str(&t);
                    events(Event::Text(t));
                }
                Said::Done(d) => {
                    ended = Some(d);
                    stop_at = stop_at.min(Instant::now() + AFTER_OUTPUT);
                }
                Said::Nothing => {}
            },
            Ok(Msg::Eof) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    let status = wait_until(&mut child, (Instant::now() + AFTER_OUTPUT).min(deadline));
    let said = errors.and_then(|heard| heard.recv_timeout(AFTER_OUTPUT).ok()).unwrap_or_default();
    match ended {
        Some(Ok(answer)) => {
            // (Streamed pieces are what the owner saw; with none, the whole.)
            if shown.trim().is_empty() && !answer.trim().is_empty() {
                events(Event::Text(answer.clone()));
                shown = answer;
            }
            outcome.answer = shown;
            Ok(outcome)
        }
        Some(Err(why)) if signed_out(&why) => Err(Fail::SignedOut(tools::cut(why.trim(), 300))),
        Some(Err(why)) => Err(Fail::Failed(tools::cut(why.trim(), 300))),
        None if signed_out(&said) => Err(Fail::SignedOut(tools::cut(said.trim(), 300))),
        None => {
            let code = status.ok().and_then(|s| s.code()).map_or_else(|| "a signal".to_string(), |c| c.to_string());
            let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
            Err(Fail::Failed(tools::cut(&format!("Claude Code ended ({code}) {last}"), 300)))
        }
    }
}

/// The child's end, waited for until `deadline`; one still there then is
/// ended (GATE-3).
fn wait_until(child: &mut std::process::Child, deadline: Instant) -> std::io::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            return child.wait();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ───────────────────────────── the MCP side ─────────────────────────────

/// The tools as MCP lists them.
pub fn mcp_tools() -> Value {
    let list: Vec<Value> = tools::spec()
        .as_array()
        .map(|a| {
            a.iter()
                .map(|t| json!({ "name": t["function"]["name"], "description": t["function"]["description"], "inputSchema": t["function"]["parameters"] }))
                .collect()
        })
        .unwrap_or_default();
    json!({ "tools": list })
}

/// The answer to one MCP message (None for a notification). `call` runs a
/// tool and gives its text, or why it could not.
pub fn mcp_answer(msg: &Value, call: &mut dyn FnMut(&str, &Value) -> Result<String, String>) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": SERVER, "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => mcp_tools(),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = msg["params"].get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call(name, &args) {
                Ok(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
                Err(why) => json!({ "content": [{ "type": "text", "text": why }], "isError": true }),
            }
        }
        _ => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("no method {method}") } })),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// One call, over the relay, to the gate that asked.
pub fn relay_call(relay: &Path, name: &str, args: &Value) -> Result<String, String> {
    let mut s = UnixStream::connect(relay).map_err(|e| format!("the gate is not there: {e}"))?;
    let _ = s.set_read_timeout(Some(TIMEOUT));
    writeln!(s, "{}", json!({ "name": name, "args": args })).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(&s).read_line(&mut line).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&line).map_err(|_| "the gate's answer broke off".to_string())?;
    v["text"].as_str().map(String::from).ok_or_else(|| "the gate gave no answer".into())
}

/// `golem-gate mcp --relay SOCKET`: the MCP server Claude Code starts, on
/// its standard input and output, one JSON message a line.
pub fn serve(relay: &Path) -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(answer) = mcp_answer(&msg, &mut |name, args| relay_call(relay, name, args)) {
            writeln!(out, "{answer}")?;
            out.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_code_gets_no_tool_and_nothing_of_the_owners() {
        let a = args("opus", "{}");
        let after = |flag: &str| a.iter().position(|x| x == flag).map(|i| a[i + 1].clone());
        assert_eq!(after("--tools").as_deref(), Some(""), "none of its own tools");
        assert_eq!(after("--setting-sources").as_deref(), Some(""), "none of the owner's settings");
        assert!(a.contains(&"--strict-mcp-config".to_string()) && a.contains(&"--no-session-persistence".to_string()));
        assert!(after("--settings").unwrap().contains("disableAllHooks"));
        let allowed = after("--allowedTools").unwrap();
        assert_eq!(allowed.split(',').count(), 8);
        assert!(allowed.split(',').all(|t| t.starts_with("mcp__golem__")), "{allowed}");
        let told = after("--system-prompt").unwrap();
        assert!(told.starts_with(chat::SYSTEM.trim_end()) && told.contains("no Markdown"), "{told}");
        assert_eq!(after("--model").as_deref(), Some("opus"));
        // The question is not among them: it goes in on stdin.
        assert!(!a.iter().any(|x| x.starts_with("<<<\n")));
    }

    #[test]
    fn the_stream_is_read_piece_by_piece() {
        let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}}"#;
        assert_eq!(read_line(delta), Said::Text("Hello".into()));
        let thinking = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hm"}}}"#;
        assert_eq!(read_line(thinking), Said::Nothing);
        let ok = r#"{"type":"result","subtype":"success","is_error":false,"result":"Hello there."}"#;
        assert_eq!(read_line(ok), Said::Done(Ok("Hello there.".into())));
        let no = r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}"#;
        assert_eq!(read_line(no), Said::Done(Err("Not logged in · Please run /login".into())));
        assert!(signed_out("Not logged in · Please run /login"));
        assert!(!signed_out("Overloaded"));
        assert_eq!(read_line(r#"{"type":"system","subtype":"init"}"#), Said::Nothing);
        assert_eq!(read_line("not json"), Said::Nothing);
    }

    #[test]
    fn the_mcp_server_lists_the_eight_and_relays_a_call() {
        let init = mcp_answer(&json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}), &mut |_, _| unreachable!()).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["serverInfo"]["name"], "golem");
        assert!(mcp_answer(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}), &mut |_, _| unreachable!()).is_none());
        let list = mcp_answer(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}), &mut |_, _| unreachable!()).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 8);
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object" && t["description"].is_string()), "{tools:?}");
        let mut seen = vec![];
        let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_setting","arguments":{"name":"Night light"}}});
        let answer = mcp_answer(&call, &mut |n, a| {
            seen.push(format!("{n} {a}"));
            Ok("on".into())
        })
        .unwrap();
        assert_eq!(answer["result"]["content"][0]["text"], "on");
        assert_eq!(seen, [r#"get_setting {"name":"Night light"}"#]);
        let refused = mcp_answer(&call, &mut |_, _| Err("the gate is not there".into())).unwrap();
        assert_eq!(refused["result"]["isError"], true);
        let other = mcp_answer(&json!({"jsonrpc":"2.0","id":3,"method":"resources/list"}), &mut |_, _| unreachable!()).unwrap();
        assert_eq!(other["error"]["code"], -32601);
    }

    #[test]
    fn a_call_goes_over_the_relay_to_the_gate_and_back() {
        let dir = std::env::temp_dir().join(format!("gg-relay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("r.sock");
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || listen(listener, tx));
        let answering = std::thread::spawn(move || match rx.recv().unwrap() {
            Msg::Call(name, args, back) => {
                back.send(format!("{name}:{}", args["query"].as_str().unwrap())).unwrap();
            }
            _ => panic!("a call"),
        });
        let got = relay_call(&sock, "search_manual", &json!({"query":"wifi"})).unwrap();
        assert_eq!(got, "search_manual:wifi");
        answering.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in Claude Code: a shell script written by a shell of its own
    /// (a file this process holds open for writing cannot be run while a
    /// parallel test forks).
    fn stand_in(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("claude");
        let ok = Command::new("/bin/sh")
            .args(["-c", "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh"])
            .arg(body)
            .arg(&path)
            .status()
            .unwrap();
        assert!(ok.success());
        path
    }

    struct NoTools;
    impl Tools for NoTools {
        fn call(&mut self, _: &str, _: &Value) -> String {
            unreachable!()
        }
    }

    #[test]
    fn a_whole_answer_a_signed_out_one_and_a_broken_one() {
        let dir = std::env::temp_dir().join(format!("gg-claude-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let room = dir.join("state/golem/claude-room");
        let relay = dir.join("run/golem-gate/tools.sock");
        let ask = |claude: &Path, seen: &mut Vec<Event>| ask_at(&room, &relay, claude, Path::new("/bin/true"), "opus", &mut NoTools, "where was I", None, &mut |e| seen.push(e));
        // It reads the question on stdin and says it back, streamed.
        let good = stand_in(
            &dir,
            r#"#!/bin/sh
q=$(cat)
echo '{"type":"system","subtype":"init"}'
echo '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"You asked: "}}}'
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"%s"}}}\n' "$q"
echo '{"type":"result","subtype":"success","is_error":false,"result":"whole"}'
"#,
        );
        let mut seen = vec![];
        let out = ask(&good, &mut seen).unwrap();
        assert_eq!(out.answer, "You asked: where was I");
        assert_eq!(seen.len(), 2);
        assert!(room.is_dir(), "it starts in a room of its own");
        assert!(!relay.exists(), "the relay's socket goes with the question");

        let _ = std::fs::remove_file(dir.join("claude"));
        let out = stand_in(&dir, "#!/bin/sh\ncat >/dev/null\necho '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"Not logged in · Please run /login\"}'\n");
        assert!(matches!(ask(&out, &mut vec![]), Err(Fail::SignedOut(_))));

        // GATE-3: it answers, closes its output and stays; or it leaves a
        // child holding stderr. Either way the answer comes in seconds.
        for lingers in [
            "exec >&-\nexec sleep 30\n",
            "sleep 20 &\n",
        ] {
            let _ = std::fs::remove_file(dir.join("claude"));
            let body = format!(
                "#!/bin/sh\ncat >/dev/null\necho '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"done\"}}'\n{lingers}"
            );
            let stays = stand_in(&dir, &body);
            let t = Instant::now();
            let out = ask(&stays, &mut vec![]).unwrap();
            assert_eq!(out.answer, "done");
            assert!(t.elapsed() < AFTER_OUTPUT * 3, "{lingers:?}: waited {:?}", t.elapsed());
        }

        let _ = std::fs::remove_file(dir.join("claude"));
        let broken = stand_in(&dir, "#!/bin/sh\ncat >/dev/null\necho 'it broke' >&2\nexit 3\n");
        match ask(&broken, &mut vec![]) {
            Err(Fail::Failed(why)) => assert!(why.contains('3') && why.contains("it broke"), "{why}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(ask(&dir.join("nothing-here"), &mut vec![]).unwrap_err(), Fail::NotThere);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

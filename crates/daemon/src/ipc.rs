//! Unix-socket control server, integrated into the calloop event loop.
//!
//! Protocol: see `waverunner-proto`. Each connection carries exactly one
//! command line and one response line; clients are short-lived, so a
//! brief blocking read with a timeout is fine and keeps the daemon
//! single-threaded.

use std::ffi::CString;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};
use calloop::generic::Generic;
use calloop::{Interest, LoopHandle, Mode, PostAction};
use tracing::{debug, info, warn};
use waverunner_proto::{Command, Response};

use crate::App;

/// How long the daemon will wait for a connected client to send its
/// command line before dropping the connection.
const CLIENT_READ_TIMEOUT: Duration = Duration::from_millis(200);

/// Owns the socket file and removes it on drop so a clean shutdown does
/// not leave a stale socket behind.
pub struct SocketGuard {
    path: PathBuf,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path) {
            if e.kind() != ErrorKind::NotFound {
                warn!("failed to remove socket {}: {e}", self.path.display());
            }
        }
    }
}

/// The socket path as a leaked C string, read by the async-signal-safe handler
/// below. `Drop` covers a clean exit, but a `kill`/`pkill` (SIGTERM) unwinds
/// nothing, so without this a killed daemon would leave a stale socket that a
/// fast restart could race. Set once in [`listen`].
static SOCKET_CPATH: AtomicPtr<libc::c_char> = AtomicPtr::new(std::ptr::null_mut());

/// Remove the socket on a terminating signal, then restore the default action
/// and re-raise so the exit status still reflects the signal. Only calls
/// async-signal-safe libc functions (`unlink`/`signal`/`raise`).
extern "C" fn remove_socket_on_signal(sig: libc::c_int) {
    let p = SOCKET_CPATH.load(Ordering::Relaxed);
    if !p.is_null() {
        // SAFETY: `p` points at a leaked, NUL-terminated C string that lives for
        // the whole process; `unlink` is async-signal-safe.
        unsafe { libc::unlink(p) };
    }
    // SAFETY: restoring SIG_DFL and re-raising is async-signal-safe.
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

/// Install the terminating-signal cleanup so a killed daemon still removes its
/// socket. Idempotent per process (the last path set wins).
fn install_signal_cleanup(path: &Path) {
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return; // a path with an interior NUL can't be a socket anyway
    };
    SOCKET_CPATH.store(cpath.into_raw(), Ordering::Relaxed);
    let handler = remove_socket_on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: installing a signal handler that only does async-signal-safe work.
    unsafe {
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGHUP, handler);
    }
}

/// Is a dock already answering on `path`? Asked FIRST thing in `main` (the
/// night audit, 2026-12-18, LC-5): the refusal in [`listen`] came after the
/// logger had rotated the live dock's log, the phone camera's node had been
/// withdrawn and the workers started — a wrapper retrying every few seconds
/// did that to the live dock for hours (2026-11-13).
pub fn already_running(path: &Path) -> bool {
    UnixStream::connect(path).is_ok()
}

/// Bind the control socket at `path` and register it with the event loop.
///
/// A pre-existing socket file is probed with a `connect()` first: if a
/// daemon answers, we refuse to start; only a refused connection marks
/// the file as stale (previous crash) and safe to remove.
pub fn listen(handle: &LoopHandle<'static, App>, path: &Path) -> anyhow::Result<SocketGuard> {
    match UnixStream::connect(path) {
        Ok(_) => {
            return Err(anyhow!(
                "another waverunner daemon is already running on {}",
                path.display()
            ))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) if e.kind() == ErrorKind::ConnectionRefused => {
            std::fs::remove_file(path)
                .with_context(|| format!("cannot clear stale socket {}", path.display()))?;
            info!("removed stale socket {}", path.display());
        }
        Err(e) => return Err(e).with_context(|| format!("cannot probe {}", path.display())),
    }

    let listener = UnixListener::bind(path)
        .with_context(|| format!("cannot bind control socket {}", path.display()))?;
    listener
        .set_nonblocking(true)
        .context("cannot set control socket non-blocking")?;
    // Remove the socket on a kill signal too (Drop only runs on a clean exit).
    install_signal_cleanup(path);
    info!("listening on {}", path.display());

    handle
        .insert_source(
            Generic::new(listener, Interest::READ, Mode::Level),
            |_, listener, app| {
                // Take EVERY waiting client first, then handle them as one
                // batch, so presses that queued up can be read as intent (see
                // `handle_batch`) instead of replayed one by one.
                let mut clients = Vec::new();
                loop {
                    match listener.accept() {
                        Ok((stream, _)) => clients.push(stream),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) => {
                            warn!("accept failed on control socket: {e}");
                            break;
                        }
                    }
                }
                handle_batch(clients, app);
                Ok(PostAction::Continue)
            },
        )
        .map_err(|e| anyhow!("failed to register ipc source: {e}"))?;

    Ok(SocketGuard {
        path: path.to_owned(),
    })
}

/// Handle every client that was waiting, in arrival order, with one rule: a
/// run of consecutive `toggle`s is its NET effect. An odd count is one toggle,
/// an even count is none. Pressing Super+Space fast while the dock was busy
/// used to queue the presses and replay them one per animation, so the box
/// kept flipping for seconds after the hand stopped (Max, 2026-09-29: "the box
/// and dock go crazy"). Every client still gets its answer.
fn handle_batch(clients: Vec<UnixStream>, app: &mut App) {
    let mut batch: Vec<(UnixStream, anyhow::Result<Command>)> = clients
        .into_iter()
        .map(|stream| {
            let command = read_command(&stream);
            (stream, command)
        })
        .collect();
    // Always the front: every branch takes what it handled off the batch.
    while !batch.is_empty() {
        if matches!(batch[0].1, Ok(Command::Toggle)) {
            let run = batch
                .iter()
                .take_while(|(_, c)| matches!(c, Ok(Command::Toggle)))
                .count();
            if run > 1 {
                debug!("ipc: {run} queued toggles coalesced to {}", run % 2);
            }
            let start = Instant::now();
            if run % 2 == 1 {
                app.handle_command(Command::Toggle);
            }
            debug!("ipc command toggle x{run} handled in {:?}", start.elapsed());
            for (stream, _) in batch.drain(..run) {
                respond(stream, Response::Ok);
            }
            continue;
        }
        let (stream, command) = batch.remove(0);
        respond(stream, run_command(command, app));
    }
}

fn run_command(command: anyhow::Result<Command>, app: &mut App) -> Response {
    match command {
        Ok(command) => {
            // handle_command draws and commits the first frame before
            // returning, so this covers command-to-first-frame-submitted.
            let start = Instant::now();
            let shown = command.to_string();
            take_reply();
            app.handle_command(command);
            debug!("ipc command {shown} handled in {:?}", start.elapsed());
            match take_reply() {
                Some(data) => Response::Data(data),
                None => Response::Ok,
            }
        }
        Err(e) => {
            warn!("bad ipc request: {e}");
            Response::Err(e.to_string())
        }
    }
}

thread_local! {
    /// What the command being handled ANSWERS, when it answers (`reply`).
    /// The loop is one thread and handles one command at a time, so the
    /// answer is the command's own.
    static REPLY: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The command being handled answers `data` (one line; see
/// `Response::Data`). Its client gets it instead of a bare "ok". Never
/// LOGGED here: a reply may carry what the owner wrote.
pub(crate) fn reply(data: String) {
    REPLY.with(|r| *r.borrow_mut() = Some(data));
}

fn take_reply() -> Option<String> {
    REPLY.with(|r| r.borrow_mut().take())
}

fn respond(mut stream: UnixStream, response: Response) {
    // (A client that never reads its answer must not hold the loop once the
    // answer is past the socket's buffer — the night audit, 2026-12-18.)
    if let Err(e) = stream.set_write_timeout(Some(CLIENT_WRITE_TIMEOUT)) {
        debug!("cannot set client write timeout: {e}");
    }
    if let Err(e) = writeln!(stream, "{response}") {
        debug!("client went away before response: {e}");
    }
}

/// The longest a command line may be, and the longest its client may take to
/// send all of it (the night audit, 2026-12-18, IPC-1): the per-read timeout
/// alone let a client that dripped a byte every 150 ms hold the event loop as
/// long as it liked, and a stream with no newline grew the line without end.
const MAX_LINE: usize = 64 * 1024;
const CLIENT_LINE_DEADLINE: Duration = Duration::from_secs(1);
const CLIENT_WRITE_TIMEOUT: Duration = Duration::from_secs(1);

fn read_command(stream: &UnixStream) -> anyhow::Result<Command> {
    let line = read_line_bounded(stream)?;
    line.parse::<Command>().map_err(Into::into)
}

/// One line from `stream`: [`MAX_LINE`] bytes and [`CLIENT_LINE_DEADLINE`] at most.
fn read_line_bounded(stream: &UnixStream) -> anyhow::Result<String> {
    let deadline = std::time::Instant::now() + CLIENT_LINE_DEADLINE;
    let mut reader: &UnixStream = stream;
    let mut line = Vec::with_capacity(256);
    let mut chunk = [0u8; 4096];
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            anyhow::bail!("client took too long to send its command");
        }
        stream
            .set_read_timeout(Some(left.min(CLIENT_READ_TIMEOUT)))
            .context("cannot set client read timeout")?;
        let n = reader.read(&mut chunk).context("client sent no command")?;
        if n == 0 {
            break;
        }
        line.extend_from_slice(&chunk[..n]);
        if let Some(nl) = line.iter().position(|&b| b == b'\n') {
            line.truncate(nl + 1);
            break;
        }
        if line.len() > MAX_LINE {
            anyhow::bail!("client's command is longer than {MAX_LINE} bytes");
        }
    }
    String::from_utf8(line).context("client's command is not UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_is_read_whole_and_with_bounds() {
        let (mut client, server) = UnixStream::pair().expect("a pair");
        client.write_all(b"toggle\n").expect("write");
        assert_eq!(read_line_bounded(&server).expect("a line"), "toggle\n");

        // No newline and more than a line may hold: refused, not grown for ever.
        let (mut client, server) = UnixStream::pair().expect("a pair");
        let writer = std::thread::spawn(move || {
            let big = vec![b'a'; MAX_LINE + 8192];
            client.write_all(&big).ok();
            client
        });
        assert!(read_line_bounded(&server).is_err());
        drop(writer.join());

        // A byte every 150 ms, never a newline: refused within the deadline.
        let (mut client, server) = UnixStream::pair().expect("a pair");
        let dripping = std::thread::spawn(move || {
            for _ in 0..20 {
                if client.write_all(b"x").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        });
        let t0 = Instant::now();
        assert!(read_line_bounded(&server).is_err());
        assert!(t0.elapsed() < CLIENT_LINE_DEADLINE + Duration::from_millis(400), "it waited past its deadline");
        drop(server);
        drop(dripping.join());
    }

    #[test]
    fn a_live_dock_is_told_from_a_stale_socket_and_from_none() {
        let d = std::env::temp_dir().join(format!("waverunner-ipc-test-{}", std::process::id()));
        if d.exists() {
            std::fs::remove_dir_all(&d).expect("an old scratch dir");
        }
        std::fs::create_dir_all(&d).expect("a scratch dir");
        let path = d.join("waverunner.sock");
        assert!(!already_running(&path), "no socket: nobody");
        let live = std::os::unix::net::UnixListener::bind(&path).expect("bind");
        assert!(already_running(&path), "a listener answers");
        drop(live);
        // The file is left behind, as a killed daemon leaves it: refused, so not running.
        assert!(path.exists());
        assert!(!already_running(&path), "a stale socket is nobody");
        std::fs::remove_dir_all(&d).expect("clean up");
    }
}

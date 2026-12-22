//! The notification OPTION's data plane.
//!
//! `options-notify` runs as its own systemd user service owning
//! `org.freedesktop.Notifications`. This module is waverunner's client to it: a
//! dedicated worker thread (own single-thread Tokio runtime) that speaks session
//! D-Bus and talks back to the calloop UI loop **only** over channels — the same
//! discipline as the app indexer and the nix workers (one event loop; shared
//! state stays on it).
//!
//! Wiring it into the loop is one step (done where the other worker sources are
//! registered):
//!
//! ```ignore
//! let (ntx, nchan) = calloop::channel::channel();
//! let notif = notifications::spawn(ntx);         // -> NotifHandle
//! loop_handle.insert_source(nchan, |ev, _, state| state.on_notif_event(ev))?;
//! // …later, from an input handler:
//! notif.send(NotifCommand::Dismiss(id));
//! ```
//!
//! The UI thread receives [`NotifEvent`]s (hydrate / live changes / closes) and
//! sends [`NotifCommand`]s (dismiss / act / reply). The worker reconnects with
//! backoff and never brings down the loop.

pub mod dbus_client;
pub mod types;

use std::time::Duration;

use calloop::channel::Sender;
use futures_util::StreamExt;
use tokio::sync::mpsc;

// `action_pairs`/`ActiveNotification` are the render loop's entry points, re-
// exported now and consumed when the box UI lands (same pre-wiring as the mod).
#[allow(unused_imports)]
pub use types::{action_pairs, ActiveNotification, NotifCommand, NotifEvent};

use dbus_client::{OptionsControlProxy, StandardNotificationsProxy};

/// How long to wait before retrying after a connection/daemon loss.
const RECONNECT_BACKOFF: Duration = Duration::from_secs(2);

/// Handle to the notification worker: send [`NotifCommand`]s to the daemon.
/// Dropping it stops the worker after its current await point.
pub struct NotifHandle {
    tx: mpsc::UnboundedSender<NotifCommand>,
}

impl NotifHandle {
    /// Queue a command for the worker. Non-blocking; safe to call from the UI
    /// thread. Silently drops if the worker has gone (logged there).
    pub fn send(&self, cmd: NotifCommand) {
        if let Err(e) = self.tx.send(cmd) {
            tracing::warn!("notification worker gone, dropping command: {e}");
        }
    }
}

/// Start the notification worker. `events` is the calloop channel the UI loop
/// listens on; the returned [`NotifHandle`] carries commands back.
pub fn spawn(events: Sender<NotifEvent>) -> NotifHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("notifications".into())
        .spawn(move || run_worker(events, rx))
        .expect("spawn notifications worker thread");
    NotifHandle { tx }
}

/// Worker thread entry: build a single-thread runtime and run the reconnecting
/// client loop until the command channel closes (handle dropped).
fn run_worker(events: Sender<NotifEvent>, mut commands: mpsc::UnboundedReceiver<NotifCommand>) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            tracing::error!("notifications: cannot build runtime: {e}");
            return;
        }
    };

    rt.block_on(async move {
        loop {
            match session_loop(&events, &mut commands).await {
                // The command channel closed — the UI is gone; stop cleanly.
                Ok(()) => break,
                Err(e) => {
                    tracing::warn!("notifications: session ended ({e}); retrying");
                    let _ = events.send(NotifEvent::Disconnected);
                }
            }
            // Drain any commands queued while we were down would race the
            // reconnect; simplest correct thing is to wait, then rehydrate.
            tokio::time::sleep(RECONNECT_BACKOFF).await;
            if commands.is_closed() {
                break;
            }
        }
    });
}

/// One connected session: hydrate, then multiplex signals and commands until
/// the connection drops (Err) or the command channel closes (Ok).
async fn session_loop(
    events: &Sender<NotifEvent>,
    commands: &mut mpsc::UnboundedReceiver<NotifCommand>,
) -> zbus::Result<()> {
    let conn = zbus::Connection::session().await?;
    session_on(&conn, events, commands).await
}

/// [`session_loop`] on a connection already made (a test's private bus).
async fn session_on(
    conn: &zbus::Connection,
    events: &Sender<NotifEvent>,
    commands: &mut mpsc::UnboundedReceiver<NotifCommand>,
) -> zbus::Result<()> {
    let ctl = OptionsControlProxy::new(conn).await?;
    let std = StandardNotificationsProxy::new(conn).await?;

    // Hydrate the UI with the current list.
    match ctl.list_active().await {
        Ok(list) => {
            let _ = events.send(NotifEvent::Active(list));
        }
        Err(e) => tracing::warn!("notifications: initial ListActive failed: {e}"),
    }

    let mut changed = ctl.receive_active_changed().await?;
    let mut closed = std.receive_notification_closed().await?;

    // The UI's commands go to the daemon on a task of their own, in order
    // (NOTIF-5): awaited here, inside the select, the two signal streams went
    // unread while a reply was awaited — a burst of more changes than a stream
    // holds (64) arriving meanwhile stopped zbus's reader, the reply was never
    // read, and the bell stopped updating for good.
    let (to_send, mut sending) = mpsc::unbounded_channel::<NotifCommand>();
    let _sender = AbortOnDrop(tokio::spawn({
        let (ctl, std) = (ctl.clone(), std.clone());
        async move {
            while let Some(cmd) = sending.recv().await {
                dispatch(&ctl, &std, cmd).await;
            }
        }
    }));

    loop {
        tokio::select! {
            // Live list updates → re-render.
            sig = changed.next() => {
                let Some(sig) = sig else { return Ok(()); }; // stream ended = disconnected
                match sig.args() {
                    Ok(args) => { let _ = events.send(NotifEvent::Active(args.notifications)); }
                    Err(e) => tracing::warn!("notifications: bad ActiveChanged: {e}"),
                }
            }
            // A card closed elsewhere (expiry / app / our action) → exit anim.
            sig = closed.next() => {
                let Some(sig) = sig else { return Ok(()); };
                match sig.args() {
                    Ok(args) => {
                        let _ = events.send(NotifEvent::Closed { id: args.id, reason: args.reason });
                    }
                    Err(e) => tracing::warn!("notifications: bad NotificationClosed: {e}"),
                }
            }
            // UI intents → dispatch to the daemon.
            cmd = commands.recv() => {
                let Some(cmd) = cmd else { return Ok(()); }; // UI gone → stop
                let _ = to_send.send(cmd);
            }
        }
    }
}

/// A task that ends with the session that started it.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Send one UI intent to the daemon, logging (never panicking) on failure.
async fn dispatch(
    ctl: &OptionsControlProxy<'_>,
    std: &StandardNotificationsProxy<'_>,
    cmd: NotifCommand,
) {
    let res = match &cmd {
        NotifCommand::Dismiss(id) => dbus_client::dismiss_notification(std, *id).await,
        NotifCommand::Invoke { id, key } => dbus_client::trigger_action(ctl, *id, key).await,
        NotifCommand::InstallPrompt { service } => {
            dbus_client::post_install_prompt(std, service).await
        }
    };
    if let Err(e) = res {
        tracing::warn!("notifications: command {cmd:?} failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use zbus::object_server::SignalEmitter;

    /// A private session bus (`dbus-daemon` on PATH, else the test is skipped).
    struct Bus {
        child: Child,
        address: String,
    }

    impl Bus {
        fn up() -> Option<Bus> {
            let config = std::env::temp_dir().join(format!("notif-bus-{}.conf", std::process::id()));
            std::fs::write(
                &config,
                "<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context=\"default\">\
                 <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/>\
                 </policy></busconfig>",
            )
            .ok()?;
            let mut child = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--nopidfile", "--print-address"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let mut address = String::new();
            BufReader::new(child.stdout.take()?).read_line(&mut address).ok()?;
            Some(Bus { child, address: address.trim().to_owned() })
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// The control interface of a made-up options-notify: its action 1 sends
    /// the whole list `FLOOD` times before it answers, as a burst of cards
    /// arriving while the dock's click is on its way does.
    struct FakeControl {
        calls: Arc<AtomicUsize>,
    }

    const FLOOD: usize = 200;

    #[zbus::interface(name = "org.options.Notifications")]
    impl FakeControl {
        fn list_active(&self) -> Vec<ActiveNotification> {
            Vec::new()
        }

        async fn invoke_action(
            &self,
            id: u32,
            _key: String,
            #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        ) -> zbus::fdo::Result<()> {
            if id == 1 {
                for _ in 0..FLOOD {
                    Self::active_changed(&emitter, Vec::new()).await?;
                }
            }
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        #[zbus(signal)]
        async fn active_changed(emitter: &SignalEmitter<'_>, notifications: Vec<ActiveNotification>) -> zbus::Result<()>;
    }

    struct FakeStandard;

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl FakeStandard {
        fn close_notification(&self, _id: u32) {}

        #[zbus(signal)]
        async fn notification_closed(emitter: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;
    }

    /// NOTIF-5: a burst of more list changes than a signal stream holds (64),
    /// sent while the dock waits for the answer to its click, must not hang
    /// the worker: the next command still reaches the server.
    #[test]
    fn a_burst_during_a_command_does_not_hang_the_worker() {
        let Some(bus) = Bus::up() else {
            eprintln!("no dbus-daemon on PATH: skipped");
            return;
        };
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let reached = rt.block_on(async {
            let path = "/org/freedesktop/Notifications";
            let _server = zbus::connection::Builder::address(bus.address.as_str())
                .unwrap()
                .name("org.freedesktop.Notifications")
                .unwrap()
                .serve_at(path, FakeControl { calls: calls.clone() })
                .unwrap()
                .serve_at(path, FakeStandard)
                .unwrap()
                .build()
                .await
                .unwrap();
            let client = zbus::connection::Builder::address(bus.address.as_str()).unwrap().build().await.unwrap();
            let (events, _inbox) = calloop::channel::channel::<NotifEvent>();
            let (tx, mut rx) = mpsc::unbounded_channel();
            tx.send(NotifCommand::Invoke { id: 1, key: "default".into() }).unwrap();
            tx.send(NotifCommand::Invoke { id: 2, key: "default".into() }).unwrap();
            let worker = tokio::spawn(async move {
                let _ = session_on(&client, &events, &mut rx).await;
            });
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while calls.load(Ordering::SeqCst) < 2 && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            worker.abort();
            calls.load(Ordering::SeqCst)
        });
        assert_eq!(reached, 2, "the second command never reached the server: the worker hung on the burst");
    }
}

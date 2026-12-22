//! The Spine — Brain ↔ Body wiring (roadmap S2).
//!
//! Bridge design (the todo2 half-page): the [`options_engine::Engine`] is
//! tokio-async; the daemon is a single calloop loop. So the Brain runs on its
//! own worker thread ("options-brain") owning a current-thread tokio runtime,
//! and talks back the only way workers ever do here: a calloop channel.
//!
//! ```text
//!   collectors → aggregator → watch<ContextState>          (tokio thread)
//!                                   │ changed().await → clone
//!                                   ▼
//!                        calloop::channel::Sender          (this module)
//!                                   │
//!                                   ▼
//!                     App::on_brain(ContextState)          (event loop)
//! ```
//!
//! Rules of the seam:
//! - Snapshots are whole and cheap to clone (strings + small structs); the
//!   watch channel coalesces bursts while the BRAIN is the slow side, and
//!   [`Latest`] on the loop's side while the LOOP is (LC-8: after a stall the
//!   channel held every change and `on_brain` ran them all in one turn) —
//!   the loop only ever folds the latest state, never a backlog.
//! - The daemon NEVER blocks on the Brain. If the thread dies or a collector
//!   goes dark, consumers see stale [`Health`] and fall back to their own
//!   sensing (each surface keeps a degrade path until the Brain has earned
//!   its place everywhere).
//! - Consumers read `App::brain`; the first surface driven this way is the
//!   OPTIONS window pill (`options.rs::refresh_options_content`), whose
//!   per-event `hyprctl` round-trips the snapshot replaces.
//!
//! [`Health`]: options_engine::Health

use calloop::channel::Sender;
use options_engine::{ContextState, Engine, Mind, OptionSet, ShellState, Tuning};
use tokio::sync::watch;
use tracing::{info, warn};

/// The daemon's decision tuning. A roomier `max_items` than the engine default
/// (3): the topbar's OPTION cluster wants the whole context-relevant control
/// set (e.g. a media cluster) available, and the surface budgets how many pills
/// it actually shows — the mind still ranks and drops the irrelevant.
fn daemon_tuning() -> Tuning {
    Tuning {
        min_relevance: 0.2,
        max_items: 8,
        skill: 0.5,
    }
}

/// Spawn the Brain thread: the sensing engine AND the deciding [`Mind`]. Raw
/// context snapshots go to `ctx_tx` (the window pill, battery); the Mind's
/// ranked [`OptionSet`] goes to `opt_tx` (the dynamic OPTION pills). Both flow
/// until their receiving end closes (UI gone).
///
/// Returns the door for the **other** direction: a [`ShellState`] sender the
/// event loop calls whenever the arrangement changes (STAGE on/off, the
/// overview, a screen plugged in). That axis travels surface → mind because the
/// collectors cannot sense it — STAGE and the overview are waverunner's own
/// modes, invisible to the compositor. `send` is synchronous and needs no
/// runtime, so the calloop thread can call it directly.
/// The newest value waiting for the loop's next turn: what arrives while one
/// waits takes its place (LC-8).
pub(crate) struct Latest<T> {
    slot: Option<T>,
}

impl<T> Default for Latest<T> {
    fn default() -> Self {
        Self { slot: None }
    }
}

impl<T> Latest<T> {
    /// Keep `v`, dropping one still waiting. True when nothing was waiting:
    /// the caller arms the one drain of this turn.
    pub(crate) fn put(&mut self, v: T) -> bool {
        self.slot.replace(v).is_none()
    }

    pub(crate) fn take(&mut self) -> Option<T> {
        self.slot.take()
    }
}

pub fn start(ctx_tx: Sender<ContextState>, opt_tx: Sender<OptionSet>) -> watch::Sender<ShellState> {
    let (shell_tx, shell_rx) = watch::channel(ShellState::default());
    spawn_brain(ctx_tx, opt_tx, shell_rx);
    shell_tx
}

fn spawn_brain(
    ctx_tx: Sender<ContextState>,
    opt_tx: Sender<OptionSet>,
    mut shell_rx: watch::Receiver<ShellState>,
) {
    let spawned = std::thread::Builder::new()
        .name("options-brain".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    warn!("brain: tokio runtime failed to start: {e}");
                    return;
                }
            };
            rt.block_on(async move {
                let engine = Engine::start_shell();
                // The Mind must outlive the loop (its Drop aborts the decide
                // task), so bind it here for the whole block.
                let mind = Mind::new(&engine, daemon_tuning());
                let mut ctx_rx = engine.subscribe();
                let mut opt_rx = mind.subscribe();
                info!("brain: engine + mind started, streaming context and options");
                loop {
                    tokio::select! {
                        r = ctx_rx.changed() => {
                            if r.is_err() {
                                warn!("brain: engine watch closed");
                                return;
                            }
                            let snapshot = ctx_rx.borrow_and_update().clone();
                            if ctx_tx.send(snapshot).is_err() {
                                return; // event loop is gone
                            }
                        }
                        r = opt_rx.changed() => {
                            if r.is_err() {
                                warn!("brain: mind watch closed");
                                return;
                            }
                            let options = opt_rx.borrow_and_update().clone();
                            if opt_tx.send(options).is_err() {
                                return; // event loop is gone
                            }
                        }
                        r = shell_rx.changed() => {
                            if r.is_err() {
                                // The event loop dropped its sender — the shell
                                // is gone. Return rather than `continue`: a
                                // closed watch reports Err immediately and
                                // forever, so continuing would spin this thread
                                // at 100% for the rest of the session.
                                warn!("brain: shell watch closed");
                                return;
                            }
                            let shell = *shell_rx.borrow_and_update();
                            info!(
                                "brain: arrangement → {} ({} screen(s){})",
                                shell.mode.name(),
                                shell.monitors,
                                if shell.workspace_empty { ", empty workspace" } else { "" }
                            );
                            mind.set_shell(shell);
                        }
                    }
                }
            });
        });
    if let Err(e) = spawned {
        warn!("brain: cannot spawn thread: {e}");
    }
}

/// Whether the Brain's view of the compositor is trustworthy right now —
/// the compositor layer is alive. Consumers poll for themselves when not.
pub fn hypr_alive(ctx: &ContextState) -> bool {
    ctx.health.compositor.alive
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LC-8: a backlog folds into the newest, and one drain is armed for it.
    #[test]
    fn a_backlog_folds_into_its_newest() {
        let mut inbox = Latest::default();
        assert!(inbox.put(1), "the first arms the drain");
        assert!(!inbox.put(2), "the rest wait for that drain");
        assert!(!inbox.put(3));
        assert_eq!(inbox.take(), Some(3));
        assert_eq!(inbox.take(), None);
        assert!(inbox.put(4), "after the drain, the next arms again");
    }
}

//! The internal wire between collectors and the aggregator.
//!
//! Each collector runs independently and emits small [`Update`]s over an
//! `mpsc`; the single aggregator task applies them to the master
//! [`ContextState`](crate::ContextState) and republishes. This decouples the
//! layers entirely — a high-frequency source (window focus) can never block a
//! low-frequency one (battery), and one dead collector can't stall the rest.

use crate::state::{
    ActiveWindow, AppInternalContext, AudioSink, AudioState, BluetoothState, DaylightState,
    DeployHealth, GitContext, Layer, NetworkState, NotificationContext, Playing, PrintingState,
    SystemMetrics, TextSelection, WindowInfo,
};

/// A partial change to the context. Only the variants the current collectors
/// produce exist; more are added as each layer lands (Layer 1 today).
#[derive(Debug, Clone)]
pub enum ContextDelta {
    /// The focused window changed (or cleared — `ActiveWindow::default()` means
    /// nothing is focused).
    Window(ActiveWindow),
    /// Active Hyprland submap (`""` = the default map).
    Submap(String),
    /// Active keyboard layout description.
    ActiveLayout(String),
    /// Whether any screencast/screenshare is live.
    Screencasting(bool),
    /// Focus-switching velocity (window switches per second, trailing window) —
    /// a behavioural metric derived from compositor events, no input capture.
    FocusSwitchVelocity(f32),
    /// System hardware sample (CPU / RAM / battery).
    Metrics(SystemMetrics),
    /// Git context of the focused window's working directory (or cleared
    /// default when it isn't in a repo / nothing is focused).
    Git(GitContext),
    /// **Every** window the compositor holds, focused or not (finding #83).
    /// The focused one keeps arriving separately as [`Self::Window`], because
    /// it changes far more often than the inventory does and carries the
    /// bridges' idea of what is in front of the user.
    Windows(Vec<WindowInfo>),
    /// Every MPRIS player on the session bus — what is playing, by name, with
    /// title/artist/position and the pid that owns the bus name.
    MprisPlayers(Vec<Playing>),
    /// Every PipeWire output stream — everything actually making noise,
    /// including the apps that publish no MPRIS at all, each with its pid,
    /// its state and the sink it is routed to.
    ///
    /// The two arrive separately and are **merged by pid** in the aggregator
    /// (`engine::merge_playing`): neither source is sufficient alone, and
    /// whichever lands second must not erase the first.
    AudioStreams(Vec<Playing>),
    /// The pids of the output streams that are running and not muted.
    Sounding(Vec<u32>),
    /// The audio output inventory: every sink with its own volume and mute.
    Outputs(Vec<AudioSink>),
    /// The microphones, the default one marked.
    Inputs(Vec<AudioSink>),
    /// Merged app-internal context from the shell/editor/browser bridges.
    AppInternal(AppInternalContext),
    /// The current clipboard selection (classified), or cleared default.
    Selection(TextSelection),
    /// Audio state: mic activity, default sink volume and mute.
    Audio(AudioState),
    /// NixOS deploy health (generation drift between booted/current/latest).
    Deploy(DeployHealth),
    /// The live (unread) notification summary from the OPTIONS notification daemon.
    Notifications(NotificationContext),
    /// The most recently added Downloads file (or cleared when it ages out).
    RecentDownload(Option<std::path::PathBuf>),
    /// Daylight state (sun below the horizon / hyprsunset running).
    Daylight(DaylightState),
    /// What kind of network link is up, and its quality when wireless.
    Network(NetworkState),
    /// Bluetooth adapter + connection state, from BlueZ.
    Bluetooth(BluetoothState),
    /// Printers and prints, from CUPS.
    Printing(PrintingState),
}

/// A message from a collector to the aggregator: either a data change or a
/// pure liveness signal (connected / disconnected) carrying no data.
#[derive(Debug, Clone)]
pub enum Update {
    /// A data change from `Layer`.
    Delta(Layer, ContextDelta),
    /// A liveness change for `Layer` (e.g. socket connected/dropped).
    Health(Layer, bool),
}

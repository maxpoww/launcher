//! waverunner daemon: persistent Wayland layer-shell launcher.
//!
//! Single-threaded calloop event loop driving three sources:
//! the Wayland connection, the IPC control socket, and (from P4 on) a
//! channel from the background desktop-entry indexer.
//!
//! Rendering is frame-callback driven: while animating we request a
//! `wl_surface.frame` callback per drawn frame; once settled we stop, and
//! the process goes fully idle.

mod action_track;
mod app_actions;
mod app_caps;
mod web_actions;
mod animation;
// (Some of THE STANDARD's words are not spoken here yet — the states, the
// spaces, the person's dim — and the surfaces' pass speaks them: allowed
// until every surface does. Its tests assert the order of its constants,
// which clippy reads as constant assertions.)
#[allow(dead_code)]
#[cfg_attr(test, allow(clippy::assertions_on_constants))]
mod tokens;
// THE STANDARD's "no loose numbers" for the rates, read from the sources.
#[cfg(test)]
mod standard_guard;
mod app_themes;
mod applier;
mod apps;
mod battery;
mod boxes;
mod brain;
mod boost;
mod busy;
mod bt;
mod bt_files;
mod bt_near;
mod bt_reach;
mod airpods;
mod switch_pause;
mod clip_source;
mod clipboard;
mod content;
mod controls;
mod damage;
mod deck;
mod deck_thumbs;
mod capture;
mod capture_pill;
mod capture_shot;
mod capture_view;
mod card;
mod desktop;
mod desktop_config;
mod desktop_menu;
mod desktop_phone;
mod desktop_props;
mod desktop_send;
mod desktop_top;
mod desktop_ink;
mod scanners;
mod printers_page;
mod shortcuts_page;
mod game_mode;
mod games_page;
mod ai_page;
mod shots_page;
mod filters;
mod filters_page;
mod corners;
mod title_bars;
mod input_page;
mod mouse;
mod access_page;
mod idle_page;
mod phone_unlock;
mod startup_page;
mod account_page;
mod vpn_page;
mod printing;
mod record;
mod mounts;
mod logging;
mod lighting;
mod lock_notes;
mod veil;
mod look;
mod diary;
mod dict;
mod display;
mod dragging;
mod drives;
mod emoji;
mod eq;
mod eq_page;
mod emoji_table;
mod emoji_words;
mod filer;
mod filer_live;
mod files;
mod files_icon;
mod gears_icon;
mod compass_icon;
mod whatsapp_icon;
mod youtube_icon;
mod ytmusic_icon;
mod discord_icon;
mod spotify_icon;
mod google_icon;
mod chrome_icon;
mod quicklook;
mod peek_kinds;
mod peek_edit;
mod peek_editor;
mod peek_text;
mod peek_trim;
mod peek_pdf;
mod peek_slides;
mod peek_syntax;
mod peek_web;
mod peek_page;
mod pkg_names;
mod pkg_page;
mod deep_search;
mod file_inside;
mod file_search;
mod peek_zoom;
mod apps_icon;
mod thumb_more;
mod bin_motion;
mod focus_cycle;
mod font_index;
mod fractional;
mod gear;
mod kit;
mod out_align;
mod out_boost;
mod quick;
mod sound_names;
mod gear_pages;
mod golem_page;
mod glyphs;
mod frame;
mod groups;
mod hypr;
mod i18n;
mod install;
mod ipc;
mod jelly;
mod launch;
mod launcher_prefs;
mod dock_screen;
mod shell_screens;
mod monitors_page;
mod managed;
mod managed_webapps;
mod minimized;
mod net;
mod nix;
mod nub_drag;
mod side;
// Notification OPTION data plane: a D-Bus worker that mirrors the options-notify
// daemon's active list into the UI and sends back dismiss/act/reply. The render
// surface (the vertical-list box + entry/exit springs) consumes this next; the
// allow drops once `spawn`/`NotifHandle` are wired into the event loop.
#[allow(dead_code)]
mod notifications;
// The notification OPTION UI (bell → peek → history dropdown) on the topbar.
mod notif;
// Off-thread resolver: a notification's app icon → premultiplied mip chain.
mod notif_icons;
mod options;
// The OPTIONS bar's one icon array, shared by what its boxes show in pictures.
mod options_icons;
mod other_apps;
mod order;
// Golem's control panel: the main card, opened empty.
mod panel;
mod dmabuf;
mod perf;
mod pager;
mod pages;
mod palette;
mod palette_card;
mod palette_gen;
mod persist;
mod phones;
mod pins;
mod play_art;
mod playbox;
mod renderer;
mod screen;
mod settings;
mod screencopy;
mod stage;
mod state;
mod module_box;
mod moments;
mod oom_watch;
mod stats;
mod surface;
mod sys;
mod charge_limit;
mod phone_pill;
mod drive_pill;
mod power_pill;
mod timer_pill;
mod sleep_timer;
mod term;
mod term_pill;
mod task_pill;
mod task_title;
mod tasks;
mod thumbs;
mod unfurl;
// FreeDesktop trash backend. Read (`list`/`file_path`) and trash (drop a file
// on the bin) are wired; `restore`/`erase`/`empty`/`is_empty` are complete and
// tested but not yet triggered from the UI — drop this allow once the
// empty/restore gestures land.
#[allow(dead_code)]
mod residue;
mod transition;
mod identify;
mod trash;
mod usage;
mod usb_watch;
mod power_mode;
mod refresh;
mod power_profiles;
mod visible;
mod wall_follow;
mod wall_tint;
mod webapps;
mod window_memory;
mod zoom;
mod fast_launch;
mod modules;

use std::collections::{HashMap, HashSet};
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use anyhow::Context;
use calloop::channel;
use calloop::generic::Generic;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use wayland_client::protocol::wl_data_device_manager::DndAction;
use smithay_client_toolkit::data_device_manager::data_source::DataSourceHandler;
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, WritePipe};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::globals::GlobalData;
use smithay_client_toolkit::reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1};
use smithay_client_toolkit::reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1;
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::pointer::cursor_shape::CursorShapeManager;
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shm::raw::RawPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::shell::wlr_layer::{
    LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_registry,
    delegate_seat, delegate_shm, registry_handlers,
};
use tracing::{debug, error, info, warn};
use waverunner_core::index::AppEntry;

use crate::install::{PendingInstall, INSTALL_REVEAL, PKG_QUERY_MIN};
use waverunner_core::{Config, Searcher};
use waverunner_proto::Command;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{
    wl_data_device, wl_data_source, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1;
use wayland_protocols::wp::pointer_constraints::zv1::client::{
    zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
    zwp_pointer_constraints_v1::{self, ZwpPointerConstraintsV1},
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::{self, ZwpRelativePointerManagerV1},
    zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
    zwp_pointer_gesture_swipe_v1::{self, ZwpPointerGestureSwipeV1},
    zwp_pointer_gestures_v1::{self, ZwpPointerGesturesV1},
};

use crate::content::Hit;
use crate::renderer::Renderer;
use crate::state::{Target, UiState};

/// Constrain glibc's `malloc` so freed memory is returned to the OS instead of
/// accumulating in per-thread arenas. Called first thing in `main`, before any
/// worker thread exists (arena limits only bind arenas created afterwards).
/// A no-op on non-glibc targets.
#[cfg(target_env = "gnu")]
fn tune_allocator() {
    // SAFETY: `mallopt` is a plain libc configuration call with no
    // preconditions; invoked single-threaded before any allocation-heavy work.
    unsafe {
        // At most 2 arenas. The default (8×ncpu) scatters allocations across
        // many 64 MB arenas that never shrink; two keeps a little concurrency
        // while collapsing the fragmentation.
        libc::mallopt(libc::M_ARENA_MAX, 2);
        // Trim the top of the heap back to the OS once more than 256 KB is
        // free there, rather than letting it grow unbounded under churn.
        libc::mallopt(libc::M_TRIM_THRESHOLD, 256 * 1024);
    }
}

/// Non-glibc: nothing to tune.
#[cfg(not(target_env = "gnu"))]
fn tune_allocator() {}

fn main() -> anyhow::Result<()> {
    // Cap glibc's malloc arenas before any thread spawns. The daemon runs
    // ~38 threads (render, nix index, icon rasterizers, brain, clipboard,
    // notifications, …); glibc's default of up to 8×ncpu per-thread arenas —
    // each able to grow to 64 MB and never trimmed back — fragmented anon RSS
    // to ~357 MB across 36 arena regions (measured on real hardware,
    // 2026-09-02). Two arenas plus an eager trim threshold keep freed pages
    // returning to the OS: the single biggest RAM lever for the 4 GB target.
    tune_allocator();

    // One dock at a time, asked before ANYTHING touches what the live one owns
    // (its log, the camera node, the workers): `ipc::already_running`.
    let socket_path = waverunner_proto::socket_path();
    if let Err(why) = waverunner_proto::socket_dir_ready(true) {
        anyhow::bail!("the control socket's folder is not safe to use: {why}");
    }
    if ipc::already_running(&socket_path) {
        anyhow::bail!("another waverunner daemon is already running on {}", socket_path.display());
    }

    // The compositor's "open this where it was started" ticket must not ride
    // into every app we launch (see `launch::WORKSPACE_TICKET`). Dropped
    // before any thread exists — the environment is not safe to change later.
    let had_workspace_ticket = launch::drop_workspace_ticket();
    // The compositor named in the environment may be one that died (a crash,
    // then a restart of ours with the old environment): talk to the live one.
    let healed_instance = hypr::adopt_live_instance();
    // The Vulkan driver of the compositor's card, named before any thread
    // (the environment is not safe to change later) — see `renderer`.
    renderer::pin_vulkan_driver();
    // The time zone chosen in the control panel is this process's own too.
    controls::adopt_zone(display::GolemSettings::load().time_zone.as_deref());

    // Logs go to stderr AND a file of this session's: the daemon Hyprland
    // starts at login has a stderr nobody can read (not the journal — found
    // the hard way on 2026-10-07, chasing a drop that "got screwed" with
    // nothing to read). `$WAVERUNNER_LOG` names the file; the default is
    // `$XDG_STATE_HOME/waverunner/daemon.log`, truncated at every start
    // (the run before's kept as `daemon.log.1`).
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "waverunner=info".into()),
        )
        .with_ansi(false)
        .with_writer(logging::Tee::open())
        .init();
    // A panic is written to the log too: on its own it goes only to that
    // unread stderr (2026-10-20, a shell gone with no word of why).
    let default_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        error!("panic in thread {}: {info}", thread.name().unwrap_or("?"));
        default_panic(info);
    }));

    if let Some(note) = &healed_instance {
        tracing::warn!("{note}");
    }
    if had_workspace_ticket {
        info!("dropped the compositor's initial-workspace ticket: launched apps open on the workspace that is showing");
    }
    if let Some(pinned) = renderer::PINNED_DRIVER.get() {
        info!("renderer: Vulkan driver pinned to the compositor's card {pinned}");
    }

    // Owner-only state dirs (clipboard text + notification bodies live
    // there) — before any store is written this session.
    persist::harden_state_dirs();

    // Translation table for every tr() below — before the first draw and
    // before any worker thread that renders text exists.
    i18n::init();

    // Build-time mode (the flake's package-index derivation): convert a
    // raw `nix search --json` dump into the daemon's TSV index and exit.
    // No Wayland, no config — must run inside a build sandbox.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("build-index") {
        let (Some(json), Some(out)) = (args.get(2), args.get(3)) else {
            anyhow::bail!("usage: waverunner build-index <search-json> <out-tsv>");
        };
        return nix::build_index(std::path::Path::new(json), std::path::Path::new(out));
    }

    let mut config = Config::load().context("loading config.toml")?;
    info!(
        "config loaded: {}x{} popup",
        config.window.width, config.window.height
    );
    // Accessibility intents, honoured from here on out: reduce-motion is a
    // process-wide flag every animation primitive checks; reduce-transparency
    // rewrites the theme background once so the card, dock and box panels
    // all draw solid (the OPTIONS surfaces read the flag directly).
    // (The Accessibility page's Reduce motion counts too, 2026-11-09: only
    // the config's was read, so after a restart the page said on, the
    // compositor stood still and every one of ours moved again.)
    let reduce_motion = config.accessibility.reduce_motion || display::GolemSettings::load().reduce_motion == Some(true);
    animation::set_reduce_motion(reduce_motion);
    // (THE STANDARD: the Accessibility page's Reduce transparency and Increase
    // contrast count too, as Reduce motion does above.)
    let saved = display::GolemSettings::load();
    crate::tokens::set_reduce_transparency(saved.reduce_transparency == Some(true));
    crate::tokens::set_increase_contrast(saved.increase_contrast == Some(true));
    crate::tokens::set_dim_unfocused(saved.dim_unfocused == Some(true));
    if config.accessibility.reduce_transparency || crate::tokens::reduce_transparency() {
        config.theme.force_opaque_background();
        info!("reduce-transparency: glass surfaces drawn opaque");
    }
    if reduce_motion {
        info!("reduce-motion: animations snap to their end state");
    }

    // The fonts, made ready on a thread while the rest starts.
    renderer::warm_fonts();
    let conn = Connection::connect_to_env()
        .context("connecting to Wayland (is this a Wayland session?)")?;
    let (globals, event_queue) = registry_queue_init(&conn).context("wayland registry init")?;
    let qh: QueueHandle<App> = event_queue.handle();

    let mut event_loop: EventLoop<App> =
        EventLoop::try_new().context("creating calloop event loop")?;
    WaylandSource::new(conn.clone(), event_queue)
        .insert(event_loop.handle())
        .map_err(|e| anyhow::anyhow!("registering wayland source: {e}"))?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor not available")?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .context("zwlr_layer_shell_v1 not available (compositor must support wlr-layer-shell)")?;

    // The surface is tall enough for the fully risen card, the gap
    // beneath it, the magnification headroom above, and the transparent
    // drag margin around it (room for a dragged icon to roam past the
    // card edges); the card slides within the extent range only.
    let full_extent = config.window.height + config.window.bottom_margin;
    let surface_height =
        full_extent + content::MAGNIFY_HEADROOM as u32 + content::DRAG_MARGIN_TOP as u32;
    let surface_width = config.window.width + 2 * content::DRAG_MARGIN_X as u32;
    let render_scale = config.window.render_scale.max(1);
    let layer = surface::create_layer_surface(
        &compositor,
        &layer_shell,
        &qh,
        surface_width,
        surface_height,
        render_scale,
        None,
    );
    // The GPU for it, opened meanwhile (`renderer::warm_gpu`).
    let gpu_warm = renderer::warm_gpu(&conn, layer.wl_surface());

    // The OPTIONS topbar: a second top-anchored strip, created only when
    // enabled. Its renderer is built on its first configure (like the dock's).
    let options_layer = config.options.enabled.then(|| {
        surface::create_top_surface(
            &compositor,
            &layer_shell,
            &qh,
            config.options.height,
            config.options.height + OPTIONS_OVERHANG + OPTIONS_DROPDOWN_H,
            config.options.render_scale.max(1),
            None,
        )
    });
    // The STAGE deck: a full-width strip on the bottom edge, drawn into the gap
    // the staged workspace's rule opens. Created up front (its renderer arrives
    // on first configure) so entering the mode is instant; it paints nothing and
    // takes no input until then.
    let deck_layer = Some(surface::create_deck_surface(
        &compositor,
        &layer_shell,
        &qh,
        stage::BAND as u32,
        config.options.render_scale.max(1),
        None,
    ));

    // THE VEIL: one wash over the wallpaper on its own surface, created
    // BEFORE the desktop's so it stacks under the icons (`veil.rs`). Made
    // whether or not the desktop is on: it darkens the wallpaper, not the icons.
    let veil_layer = veil_layer_new(&compositor, &layer_shell, &qh, &globals);

    // The DESKTOP: `~/Desktop` as icons behind the windows, on its own
    // surface under them. Its renderer and listing arrive on first configure.
    // (A phone camera announced by a dock that has since gone is taken
    // off the apps' list: its feed went with that dock.)
    std::thread::spawn(desktop::camera_withdraw);
    let desktop_layer = config.desktop.enabled.then(|| {
        surface::create_desktop_surface(
            &compositor,
            &layer_shell,
            &qh,
            config.desktop.render_scale.max(1),
            None,
        )
    });

    // …and the surface its menus are drawn on, above the windows.
    let desktop_top_layer = desktop_layer.as_ref().map(|_| {
        surface::create_desktop_top_surface(
            &compositor,
            &layer_shell,
            &qh,
            config.desktop.render_scale.max(1),
            None,
        )
    });

    // The CARD: the shelf that rides the windows (`card.rs`). A surface
    // with nothing attached until a card is first summoned.
    card::declare_layer_rule();
    let card_layer = Some(surface::create_card_surface(
        &compositor,
        &layer_shell,
        &qh,
        config.options.render_scale.max(1),
        None,
    ));

    // Draw each surface at the output's real scale (fractional.rs), when the
    // compositor offers it; otherwise the integer render_scale path above.
    let fractional = fractional::Fractional::bind(&globals, &qh);
    let dock_fscale = fractional
        .as_ref()
        .map(|f| f.attach(layer.wl_surface(), fractional::SurfaceKind::Dock, &qh));
    let options_fscale = fractional.as_ref().zip(options_layer.as_ref()).map(|(f, l)| {
        f.attach(l.wl_surface(), fractional::SurfaceKind::Options, &qh)
    });
    let deck_fscale = fractional.as_ref().zip(deck_layer.as_ref()).map(|(f, l)| {
        f.attach(l.wl_surface(), fractional::SurfaceKind::Deck, &qh)
    });
    let desktop_fscale = fractional
        .as_ref()
        .zip(desktop_layer.as_ref())
        .map(|(f, l)| f.attach(l.wl_surface(), fractional::SurfaceKind::Desktop, &qh));
    let card_fscale = fractional
        .as_ref()
        .zip(card_layer.as_ref())
        .map(|(f, l)| f.attach(l.wl_surface(), fractional::SurfaceKind::Card, &qh));

    // Where each surface has anything to show (visible.rs), when the
    // compositor takes the hint.
    let visible_regions = visible::VisibleRegions::bind(&globals, compositor.wl_compositor(), &qh);
    // What the dock is made again with on another screen (dock_screen.rs).
    let screen_kit = dock_screen::Kit::bind(&globals, &qh, fractional.clone(), visible_regions.clone());
    let dock_visible = visible_regions
        .as_ref()
        .map(|v| v.attach(layer.wl_surface(), &qh));
    let options_visible = visible_regions
        .as_ref()
        .zip(options_layer.as_ref())
        .map(|(v, l)| v.attach(l.wl_surface(), &qh));
    let deck_visible = visible_regions
        .as_ref()
        .zip(deck_layer.as_ref())
        .map(|(v, l)| v.attach(l.wl_surface(), &qh));
    let desktop_visible = visible_regions
        .as_ref()
        .zip(desktop_layer.as_ref())
        .map(|(v, l)| v.attach(l.wl_surface(), &qh));
    let desktop_top = desktop_top::Top {
        fscale: fractional.as_ref().zip(desktop_top_layer.as_ref()).map(|(f, l)| {
            f.attach(l.wl_surface(), fractional::SurfaceKind::DesktopTop, &qh)
        }),
        visible: visible_regions
            .as_ref()
            .zip(desktop_top_layer.as_ref())
            .map(|(v, l)| v.attach(l.wl_surface(), &qh)),
        layer: desktop_top_layer,
        ..Default::default()
    };
    let card_visible = visible_regions
        .as_ref()
        .zip(card_layer.as_ref())
        .map(|(v, l)| v.attach(l.wl_surface(), &qh));

    // wlr-screencopy + shm for the smart-gaps colour-match. Both optional:
    // without them (or without Hyprland IPC) the bar just never matches.
    let shm = Shm::bind(&globals, &qh).ok();
    // (`WAVERUNNER_NO_SAMPLER=1` leaves it off: the way to measure what the
    // sampler costs.)
    let sampler_on = std::env::var_os("WAVERUNNER_NO_SAMPLER").is_none();
    let screencopy = (options_layer.is_some() && sampler_on)
        .then(|| {
            globals
                .bind::<ZwlrScreencopyManagerV1, App, _>(&qh, 1..=3, ())
                .map_err(|e| warn!("wlr-screencopy unavailable; bar colour-match off: {e}"))
                .ok()
        })
        .flatten();
    // linux-dmabuf: the sampler captures into a buffer on the GPU (see
    // dmabuf.rs — an shm capture freezes the compositor for a readback).
    // Without it, or with `WAVERUNNER_SHM_SAMPLER=1` (the way to compare),
    // shm as before.
    let linux_dmabuf = screencopy
        .as_ref()
        .filter(|_| std::env::var_os("WAVERUNNER_SHM_SAMPLER").is_none())
        .and_then(|_| {
            globals
                .bind::<ZwpLinuxDmabufV1, App, _>(&qh, 3..=4, ())
                .map_err(|e| info!("linux-dmabuf unavailable; the sampler captures through shm: {e}"))
                .ok()
        });

    // App discovery runs on the one allowed background thread; it
    // rescans on request (dock reveals) and delivers results over this
    // channel. The initial scan is queued by spawn_indexer.
    //
    // Patch XDG_DATA_DIRS first so both the indexer and nix threads can
    // find icons under ~/.nix-profile/share (nix profile installs land
    // there; freedesktop_icons uses XDG_DATA_DIRS for all its lookups).
    apps::patch_xdg_data_dirs();
    // Materialize a launcher for every catalog webapp so the indexer finds
    // them; whether each shows on the grid or only in the Install section is
    // decided at runtime by managed-webapps membership.
    webapps::materialize_catalog();
    // (And the file manager's own tile.)
    filer::materialize_entry();
    // Icon-plate mode is a process-wide switch read by the tile producers on
    // several worker threads; set it before any of them start.
    apps::set_icon_plate(config.theme.icon_plate);
    let (apps_tx, apps_rx) = channel::channel::<apps::IndexEvent>();
    // The look first: every icon loader is built in its tone. The dock's look
    // is the SHELL row's (Max, 2026-10-18: no general Dark toggle; each row
    // has its own, the shell's Light being what the general Light was).
    palette::settle_looks();
    palette::settle_lines();
    look::set_dark(palette::shell_dark());
    // And the icons' tone: set only once the palette applied, every loader
    // started in the built-in dark and a light machine indexed twice at each
    // start (the second pass a full one: 1 s on the 2013 MacBook Air,
    // 2026-10-29), each pass dropping the other tone's resolutions.
    look::set_icons_dark(palette::icons_dark());
    let indexer = apps::spawn_indexer(config.theme.icon_theme.clone(), apps_tx);

    // The nix thread owns the nixpkgs package index (Install-section
    // search) and serializes `nix profile` mutations; results arrive
    // over this channel.
    let (nix_tx, nix_rx) = channel::channel::<nix::Event>();
    let nix = nix::spawn(nix_tx, config.theme.icon_theme.clone());

    // The Brain (options-engine) streams whole context snapshots from its own
    // tokio thread (the window pill, battery), and the Mind streams the ranked
    // OptionSet (the dynamic OPTION pills — context-aware controls).
    let (brain_tx, brain_rx) = channel::channel::<options_engine::ContextState>();
    let (options_tx, options_rx) = channel::channel::<options_engine::OptionSet>();
    // Cover art for the playing box, decoded off the loop.
    let (art_tx, art_rx) = channel::channel::<play_art::Art>();
    let play_art_loader = play_art::spawn(art_tx);
    // The Brain's two directions: context + options flow out of it, the shell's
    // own arrangement (STAGE / overview / screens) flows in — the collectors
    // cannot sense a mode that belongs to waverunner itself.
    let shell_tx = brain::start(brain_tx, options_tx);

    // STAGE deck thumbnails: captured off-loop as each task settles on stage.
    let (deck_thumb_tx, deck_thumb_rx) = channel::channel::<deck_thumbs::Event>();
    let deck_thumbs = deck_thumbs::spawn(deck_thumb_tx);

    // File thumbnails arrive from their own worker as they render.
    let (thumb_tx, thumb_rx) = channel::channel::<thumbs::Event>();
    let thumbs = thumbs::spawn(thumb_tx);
    apps::prune_caches();

    // Clipboard paste reads answer over this channel (each paste reads
    // the selection pipe on a short-lived thread).
    let (paste_tx, paste_rx) = channel::channel::<String>();

    // Notification OPTION: the options-notify D-Bus client worker feeds the
    // topbar's bell + history. Only spawned when the topbar (its host) is on.
    let (notif_handle, notif_rx) = if config.options.enabled {
        let (tx, rx) = channel::channel::<notifications::NotifEvent>();
        (Some(notifications::spawn(tx)), Some(rx))
    } else {
        (None, None)
    };

    // Clipboard OPTION: a worker watches the Wayland clipboard and feeds the
    // browsable history; copy-back commands ride back over the handle. Only
    // spawned when the topbar (its host) is on.
    let (clip_handle, clip_rx) = if config.options.enabled {
        let (tx, rx) = channel::channel::<clipboard::ClipEvent>();
        (Some(clipboard::spawn(tx)), Some(rx))
    } else {
        (None, None)
    };
    // Clipboard OPTION thumbnailer: its own instance of the Files-section
    // thumbnail worker, for image/file clip previews in the history box.
    let (clip_thumbs, clip_thumb_rx) = if config.options.enabled {
        let (tx, rx) = channel::channel::<thumbs::Event>();
        (Some(thumbs::spawn(tx)), Some(rx))
    } else {
        (None, None)
    };

    // Clipboard link unfurl worker (opt-in via `[options] link_unfurl`): fetches
    // page metadata for copied links off the loop. Absent unless enabled.
    let (clip_unfurl, clip_unfurl_rx) = if config.options.enabled && config.options.link_unfurl {
        let (tx, rx) = channel::channel::<unfurl::Event>();
        (Some(unfurl::spawn(tx)), Some(rx))
    } else {
        (None, None)
    };

    // Offline dictionary loader for the clipboard "define a word" panel. The
    // worker is spawned lazily (first panel open); here we only make the channel
    // whose finished map the loop folds in via `on_dict_loaded`.
    let (dict_tx, dict_rx) = if config.options.enabled {
        let (tx, rx) = channel::channel::<dict::Event>();
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };

    // Notification OPTION icon resolver: turns a notification's app_icon /
    // desktop_entry into a card-tile mip chain off the compositor thread.
    let (notif_icons_handle, notif_icon_rx) = if config.options.enabled {
        let (tx, rx) = channel::channel::<notif_icons::Resolved>();
        (
            Some(notif_icons::spawn(
                "waverunner-notif-icons",
                config.theme.icon_theme.clone(),
                tx,
            )),
            Some(rx),
        )
    } else {
        (None, None)
    };

    // The desktop's icon resolver: folder, file-type and launcher icons for
    // the icons behind the windows, rasterized off the loop into the desktop
    // surface's own texture array.
    let (desktop_icons, desktop_icon_rx) = if desktop_layer.is_some() {
        let (tx, rx) = channel::channel::<notif_icons::Resolved>();
        (
            Some(notif_icons::spawn(
                "waverunner-desktop-icons",
                config.theme.icon_theme.clone(),
                tx,
            )),
            Some(rx),
        )
    } else {
        (None, None)
    };

    // Pointer-lock + relative-pointer for the nub drag (optional; the daemon
    // works fine without them — the gesture just won't arm).
    let pointer_constraints = globals
        .bind::<ZwpPointerConstraintsV1, App, _>(&qh, 1..=1, ())
        .ok();
    let relative_pointer_manager = globals
        .bind::<ZwpRelativePointerManagerV1, App, _>(&qh, 1..=1, ())
        .ok();
    let pointer_gestures = globals
        .bind::<ZwpPointerGesturesV1, App, _>(&qh, 1..=3, ())
        .ok();
    // Who is at the screen (ext-idle-notify): Auto Lighting changes the
    // light only in front of the owner. Optional like the rest.
    let idle_notifier = globals
        .bind::<wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1, App, _>(&qh, 1..=2, ())
        .ok();

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        conn: conn.clone(),
        qh: qh.clone(),
        loop_handle: event_loop.handle(),
        compositor,
        layer,
        renderer: None,
        gpu_warm,
        gpu_waiting: Vec::new(),
        gpu_wait_timer: false,
        renderer_turn: false,
        options_layer,
        options_renderer: None,
        options_size: (0, 0),
        options_zone: None,
        shell_output: None,
        options_bar_matched: None,
        options_pill_color: None,
        dock_bar_matched: None,
        dock_pill_color: None,
        clip_pill_color: None,
        fast_backdrop: None,
        bar_want: None,
        dock_want: None,
        clip_want: None,
        options_match: None,
        capture: None,
        options_poll_pending: false,
        capture_from_poll: false,
        capture_from_event: false,
        capture_demand: screencopy::Demand::Idle,
        demand_since: None,
        capture_delivered: None,
        capture_next_at: None,
        capture_force: false,
        capture_share_timer: false,
        capture_deadline_timer: false,
        zone_poll_running: false,
        zone_poll: None,
        colour_sampled_at: None,
        options_burst_pending: false,
        options_capture_failing: false,
        screencopy,
        shm,
        shm_pool: None,
        linux_dmabuf,
        dmabuf: None,
        dmabuf_off: false,
        dmabuf_ok: false,
        dmabuf_fails: 0,
        pointer_constraints,
        relative_pointer_manager,
        pointer_gestures,
        lighting: lighting::Lighting::new(idle_notifier),
        dock_fscale,
        dock_visible,
        options_visible,
        deck_visible,
        options_fscale,
        deck_fscale,
        swipe_gesture: None,
        pinch_gesture: None,
        nub_drag: None,
        nub_home: std::collections::HashMap::new(),
        scroll_drag: None,
        side: side::Side::default(),
        pinch_drag: None,
        pointer_surface: options::PointerSurface::Dock,
        options_ptr: None,
        options_hover: None,
        options_clock: App::options_clock_init(),
        options_date: App::options_date_init(),
        options_title: None,
        options_resize_live: None,
        options_mode: hypr::WindowMode::Tiled,
        options_mode_addr: None,
        options_pinned: false,
        options_mode_shown: hypr::WindowMode::Tiled,
        pseudo_sweep_pending: false,
        overview_hover: None,
        overview_hover_addr: None,
        resize_drag: false,
        resize_watch_running: false,
        stage: stage::Stage::new(),
        boost: boost::Boost::default(),
        game: game_mode::GameMode::default(),
        deck_layer,
        deck_renderer: None,
        deck_size: (0, 0),
        deck_screen: (0.0, 0.0),
        deck: deck::Deck::default(),
        deck_last_frame: None,
        deck_frame_pending: false,
        deck_tick_timer: false,
        deck_thumbs,
        deck_audio_map: HashSet::new(),
        deck_thumb_layer: HashMap::new(),
        deck_desk_counts: HashMap::new(),
        deck_swipe: None,
        deck_swipe_last: std::time::Instant::now(),
        deck_swipe_guard: false,
        deck_swipe_ended: std::time::Instant::now(),
        deck_thumb_chains: Vec::new(),
        deck_icon_capacity: 0,
        deck_ptr: None,
        desktop_top,
        tasks: tasks::Tasks::default(),
        task_tx: None,
        task_pill: task_pill::TaskPill::default(),
        print_tasks: printing::PrintTasks::default(),
        recording: None,
        capture_tool: capture::Capture::default(),
        capture_pills: capture_pill::CapturePills::default(),
        bar_zoom_keys: false,
        zoom_keys_for: None,
        phone_pill: phone_pill::PhonePill::default(),
        drive_pills: drive_pill::DrivePills::default(),
        power: power_pill::PowerPills::default(),
        timer_pill: timer_pill::TimerPill::default(),
        sleep_timer: sleep_timer::SleepTimer::default(),
        term: term::TermState::default(),
        term_pill: term_pill::TermPill::default(),
        desktop_layer,
        veil_layer,
        desktop_renderer: None,
        desktop_size: (0, 0),
        desktop_fscale,
        desktop_visible,
        desktop: desktop::Desktop::default(),
        filer: filer::Filer::new(
            smithay_client_toolkit::shell::xdg::XdgShell::bind(&globals, &qh).ok(),
            fractional,
            globals.bind(&qh, 1..=1, ()).ok(),
        ),
        desktop_icons,
        desktop_frame_pending: false,
        desktop_dirty: false,
        desktop_last_frame: None,
        desktop_tick_timer: false,
        desktop_dnd_offer: None,
        card_layer,
        card_renderer: None,
        card_size: (0, 0),
        card_fscale,
        card_visible,
        card: card::Card::default(),
        card_frame_pending: false,
        card_dirty: false,
        card_last_frame: None,
        card_tick_timer: false,
        card_poll_timer: false,
        card_input: Vec::new(),
        card_dnd_offer: None,
        frecency: focus_cycle::Frecency::default(),
        focus_walk: None,
        walk_focus_pending: None,
        screen_walk: None,
        screen_recent: Vec::new(),
        options_active_addr: None,
        options_focus_screen: None,
        options_class: None,
        options_title_addr: None,
        options_title_at: None,
        options_clock_w: 0.0,
        options_date_w: 0.0,
        options_title_w: 0.0,
        module_text_w: 0.0,

        sunset_inner_w: 0.0,
        options_fullscreen: false,
        options_hidden: false,
        options_reveal_deadline: None,
        options_hide_deadline: None,
        options_ctrl: options::CtrlAnim::default(),
        options_clock_meta: options::ClockMeta::default(),
        options_title_meta: options::TitleMeta::default(),
        options_leader: None,
        options_lead: options::LeadAnim::default(),
        options_acted: None,
        options_sticky: None,
        ws_focus: std::collections::HashMap::new(),
        ws_restoring: None,
        options_show: options::ShowAnim::default(),
        notif: notif::NotifState::new(notif_handle),
        clip: clipboard::ClipState::new(clip_handle, clip_thumbs, clip_unfurl),
        emoji: emoji::EmojiState::default(),
        dict_tx,
        notif_icons_handle,
        notif_icon_slot: HashMap::new(),
        notif_icon_pending: HashSet::new(),
        notif_image_pending: HashSet::new(),
        notif_inbox: Vec::new(),
        notif_inbox_timer: false,
        symbols: HashMap::new(),
        symbols_asked: HashSet::new(),
        options_icons: options_icons::OptionsIcons::default(),
        ui: UiState::new(
            config.animation.clone(),
            // Docked, the card is a floating bar: dock height plus the
            // bottom gap it now hovers above the screen edge.
            (config.window.input_bar_height + config.window.bottom_margin) as f32,
            // Fully open, the card has risen its own height plus the gap.
            full_extent as f32,
        ),
        config,
        icon_size: load_icon_size(),
        icon_size_home: load_icon_size(),
        buffer_size: (0, 0),
        scale_factor: 1,
        last_frame: None,
        frame_pending: false,
        draw_forced: false,
        options_frame_pending: false,
        options_frame_asked: None,
        options_dirty: false,
        dirty: false,
        keyboard: None,
        pointer: None,
        cursor_shape: CursorShapeManager::bind(&globals, &qh).ok(),
        cursor_device: None,
        enter_serial: 0,
        cursor_now: None,
        agua_card: animation::Follower::new(content::AGUA_CARD_K, content::AGUA_CARD_C),
        agua_icons: animation::Follower::new(content::AGUA_ICONS_K, content::AGUA_ICONS_C),
        agua_content: animation::Follower::new(content::AGUA_CONTENT_K, content::AGUA_CONTENT_C),
        agua_breath: animation::Follower::new(content::AGUA_BREATH_K, content::AGUA_BREATH_C),
        jelly: jelly::JellyMembrane::new(),
        box_jelly: jelly::JellyMembrane::new(),
        pointer_inside_box: false,
        dock_mag: Vec::new(),
        dock_fill_anim: None,
        dock_tone_anim: None,
        wall_until: None,
        wall_guess: None,
        wall_hold_until: None,
        wall_from: None,
        quick_fill_anim: None,
        quick_ink_anim: None,
        dock_ink_anim: None,
        dock_wash_anim: None,
        dock_plate_anim: None,
        border_pushed: None,
        border_desktop: None,
        modifiers: Modifiers::default(),
        force_new_instance: false,
        data_device_manager: DataDeviceManagerState::bind(&globals, &qh).ok(),
        data_device: None,
        paste_tx,
        hide_deadline: None,
        soft_frame_timer: false,
        orbit_tick: false,
        last_input: Instant::now(),
        rest_hide_pending: false,
        kb_handback: None,
        kb_worker: hypr::KbWorker::spawn(),
        kb_left_to_user: false,
        focus_launched: None,
        interactive: false,
        input_extent: None,
        input_inset: None,
        dock_basin_w: 0.0,
        entries: Vec::new(),
        kinds: Vec::new(),
        icon_layers: Vec::new(),
        base_len: 0,
        assets: HashMap::new(),
        thumbs,
        thumb_map: HashMap::new(),
        thumb_recent: std::collections::VecDeque::new(),
        thumb_next: 0,
        thumb_pending: HashSet::new(),
        moving: HashMap::new(),
        moving_pending: HashSet::new(),
        moving_since: std::time::Instant::now(),
        audio_paths: HashSet::new(),
        nix,
        pkg_hits: Vec::new(),
        pkg_hits_query: None,
        pkg_main: 0,
        pkg_more_cell: None,
        pkg_asked: None,
        pkg_icons: install::PkgIcons::default(),
        pkg_layer_base: 0,
        bin_layer: 0,
        files_layer: None,
        act_symbol_layer: None,
        name_fit: HashMap::new(),
        apps_stencil: None,
        pkg_state: PkgIndexState::Loading,
        pkg_load_kicked: false,
        busy_ids: HashSet::new(),
        failed_ids: HashMap::new(),
        launching: HashSet::new(),
        managed: managed::ManagedDb::load(),
        managed_webapps: managed_webapps::ManagedWebapps::load(),
        webapp_recommended: webapps::recommended_slugs(),
        removable_ids: HashSet::new(),
        installed_app_ids: HashSet::new(),
        file_index: Vec::new(),
        file_opened: Default::default(),
        file_ranker: Default::default(),
        file_watched: Vec::new(),
        inside_read: None,
        file_fresh_pending: false,
        file_fresh_again: false,
        groups: groups::GroupDb::load(),
        app_group: None,
        dock_stack: None,
        dir_stack: None,
        control_panel: false,
        control_panel_opening: false,
        panel: panel::Panel::load(),
        controls: None,
        module_job: None,
        quick: panel::Panel::solo(),
        panel_parked: panel::Panel::load_modules(),
        panel_swap_t: 1.0,
        panel_mix: 0.0,
        page_mix: 0.0,
        panel_reset_due: false,
        display_pending: None,
        refresh_forced: None,
        monitors_turn: None,
        monitors_mirror_desks: Vec::new(),
        screen_desks: Vec::new(),
        identify: identify::Identify::default(),
        monitors_page_was_open: false,
        display_pointer: None,
        veil: transition::Veil::bind(&globals, &qh, layer_shell),
        screen_kit,
        dock_screens: dock_screen::DockScreens::default(),
        shell_screens: shell_screens::ShellScreens::default(),
        dissolve: None,
        dissolve_runs: 0,
        controls_band: 0.0,
        files_second: 0.0,
        control_panel_from_apps: false,
        panel_from_search: None,
        box_from_dock: false,
        box_drag: None,
        box_drag_page_at: None,
        box_page: 0,
        box_pager: pager::Pager::default(),
        box_slide: Vec::new(),
        group_minis: Vec::new(),
        order: order::OrderDb::load(),
        pending_installs: Vec::new(),
        pending_webapps: Vec::new(),
        install_notify: Vec::new(),
        notify_dock_hide_at: None,
        managed_install_attrs: Vec::new(),
        known_app_ids: HashSet::new(),
        reconciled: false,
        renderer_fails: 0,
        renderer_retry_pending: false,
        cli_ids: HashSet::new(),
        uninstalling: HashMap::new(),
        just_installed: None,
        dock_hover_since: None,
        dock_names_warm: false,
        window_memory: window_memory::WindowMemory::load(),
        fast: fast_launch::FastLaunch::default(),
        trash_react: 0.0,
        trash_hover: 0.0,
        files_hover: files_icon::Hover::default(),
        gears_spin: gears_icon::Spin::default(),
        compass: compass_icon::Motion::default(),
        whatsapp: whatsapp_icon::Motion::default(),
        youtube: youtube_icon::Motion::default(),
        ytmusic: ytmusic_icon::Motion::default(),
        discord: discord_icon::Motion::default(),
        spotify: spotify_icon::Motion::default(),
        google: google_icon::Motion::default(),
        chrome: chrome_icon::Motion::default(),
        peek: quicklook::QuickLook::default(),
        apps_motion: apps_icon::AppsMotion::default(),
        bin_motion: bin_motion::BinMotion::default(),
        reorder_slot: None,
        grid_drag_page_at: None,
        apps_slide: Vec::new(),
        apps_slots: Vec::new(),
        apps_page_map: Vec::new(),
        apps_cap: 24,
        apps_span: 0,
        just_dropped: None,
        install_drag_reset: false,
        prev_resting_grid: true,
        dock_slide: Vec::new(),
        mag_sleep: None,
        mag_amount: 1.0,
        group_anim: 1.0,
        group_anim_target: 1.0,
        group_origin: None,
        group_origin_vp_y: None,
        closing_members: None,
        pending_icons: None,
        thumb_inbox: std::collections::VecDeque::new(),
        thumb_inbox_timer: false,
        apps_fingerprint: None,
        brain: None,
        brain_inbox: brain::Latest::default(),
        options: Default::default(),
        options_sig: Vec::new(),
        module_shown: None,
        module_debug: None,
        stats: stats::StatsState::default(),
        moments: moments::Moments::default(),
        gear: gear::GearState::default(),
        gear_host: None,
        sunset_acted: false,
        sunset_recalled: false,
        module_box_open: false,
        module_box_e: 0.0,
        module_box_last: None,
        module_box_frame_pending: false,
        sunset_auto: false,
        settings: settings::Settings::load(),
        arrange_shown: settings::Settings::load().launcher_arrange,
        action_tracks: action_track::load(),
        screen: screen::ScreenState::load(),
        cava_reveal: 0.0,
        cava_tick: None,
        cava_scroll: 0.0,
        cava_prev_text: String::new(),
        cava_prev_w: 0.0,
        cava_assume: None,
        cava_scroll_accum_v: 0.0,
        cava_scroll_accum_h: 0.0,
        cava_vol_assume: None,
        play_box_open: false,
        play_box_e: 0.0,
        play_out_hover: None,
        play_art_slot: std::collections::HashMap::new(),
        play_art_pending: std::collections::HashSet::new(),
        play_art: Some(play_art_loader),
        cava_last_player: None,
        cava_mpris_dead: std::collections::HashSet::new(),
        cava_out_t: 0.0,
        cava_swap: 0.0,
        cava_frame_pending: false,
        cava_now_measured: String::new(),
        cava_out_measured: String::new(),
        cava_vol_measured: String::new(),
        cava_time_measured: String::new(),
        cava_now_w: 0.0,
        cava_out_w: 0.0,
        cava_vol_w: 0.0,
        cava_time_w: 0.0,
        shell_tx,
        shell_sent: options_engine::ShellState::default(),
        overview_active: false,
        wallpaper_held: 0,
        battery_alarm: battery::BatteryAlarm::default(),
        battery_suspend_armed: true,
        battery_aware_until: None,
        battery_count_gen: 0,
        battery_lock_was: false,
        battery_weak: false,
        battery_hibernate_asked: None,
        battery_last_snapshot: None,
        battery_started: Instant::now(),
        battery_sleep_streak: 0,
        hover: None,
        pointer_pos: None,
        pointer_inside_card: false,
        scroll: ScrollState::default(),
        gesture: GestureState::default(),
        search: SearchState::default(),
        indexer,
        usage: usage::UsageDb::load(),
        pins: pins::PinDb::load(),
        dock_order: Vec::new(),
        dock_min_count: 0,
        dock_user_pins: 0,
        dock_pin_off: 0.0,
        dock_pin_target: 0.0,
        dock_hscroll_at: None,
        running: HashMap::new(),
        parked_windows: HashSet::new(),
        min_adopted: false,
        dock_divider: None,
        minimized: Vec::new(),
        last_rescan: Instant::now(),
        bounce: None,
        dock_hop: None,
        placeholders: Vec::new(),
        zone_free: false,
        exit: false,
    };

    // Reconcile the Wayland surface size and UiState extents with the
    // persisted icon_size (main() computed them assuming scale 1.0).
    if app.icon_size != 1 {
        app.refresh_scaled_geometry();
    }

    // Own the newest clip up front so it's pasteable from a fresh session (our
    // data-control source releases the selection when the previous daemon exits).
    app.serve_newest_clip();
    // Tabs of the box's terminal left running: watched at once, for the
    // banner's pill (`term_pill.rs`).
    app.term_watch_if_up();
    // A sleep timer set before the dock started (`sleep_timer.rs`).
    app.sleep_timer_restore();

    let _socket_guard = ipc::listen(&event_loop.handle(), &socket_path)?;

    event_loop
        .handle()
        .insert_source(apps_rx, |event, _, app| match event {
            channel::Event::Msg(apps::IndexEvent::Apps(loaded)) => app.on_apps_loaded(loaded),
            channel::Event::Msg(apps::IndexEvent::Files { files, opened }) => app.on_files_loaded(files, opened),
            channel::Event::Closed => {}
        })
        .map_err(|e| anyhow::anyhow!("registering apps channel: {e}"))?;

    event_loop
        .handle()
        .insert_source(brain_rx, |event, _, app| {
            if let channel::Event::Msg(ctx) = event {
                if app.brain_inbox.put(ctx) {
                    app.brain_inbox_arm();
                }
            }
        })
        .map_err(|e| anyhow::anyhow!("registering brain channel: {e}"))?;

    event_loop
        .handle()
        .insert_source(options_rx, |event, _, app| {
            if let channel::Event::Msg(options) = event {
                app.on_options(options);
            }
        })
        .map_err(|e| anyhow::anyhow!("registering options channel: {e}"))?;

    event_loop
        .handle()
        .insert_source(art_rx, |event, _, app| {
            if let channel::Event::Msg(art) = event {
                app.on_play_art(art);
            }
        })
        .map_err(|e| anyhow::anyhow!("registering art channel: {e}"))?;

    event_loop
        .handle()
        .insert_source(nix_rx, |event, _, app| {
            if let channel::Event::Msg(event) = event {
                app.on_nix_event(event);
            }
        })
        .map_err(|e| anyhow::anyhow!("registering nix channel: {e}"))?;

    event_loop
        .handle()
        .insert_source(thumb_rx, |event, _, app| {
            if let channel::Event::Msg(event) = event {
                app.on_thumb(event);
            }
        })
        .map_err(|e| anyhow::anyhow!("registering thumbs channel: {e}"))?;

    event_loop
        .handle()
        .insert_source(deck_thumb_rx, |event, _, app| {
            if let channel::Event::Msg(event) = event {
                app.on_deck_thumb(event);
            }
        })
        .map_err(|e| anyhow::anyhow!("registering deck thumbs channel: {e}"))?;

    event_loop
        .handle()
        .insert_source(paste_rx, |event, _, app| {
            if let channel::Event::Msg(text) = event {
                app.on_paste(&text);
            }
        })
        .map_err(|e| anyhow::anyhow!("registering paste channel: {e}"))?;

    if let Some(notif_rx) = notif_rx {
        event_loop
            .handle()
            .insert_source(notif_rx, |event, _, app| {
                if let channel::Event::Msg(ev) = event {
                    // (Queued, folded once per turn: a burst comes in one.)
                    app.notif_inbox.push(ev);
                    app.notif_inbox_arm();
                }
            })
            .map_err(|e| anyhow::anyhow!("registering notif channel: {e}"))?;
    }

    if let Some(clip_rx) = clip_rx {
        event_loop
            .handle()
            .insert_source(clip_rx, |event, _, app| {
                if let channel::Event::Msg(ev) = event {
                    app.on_clip_event(ev);
                }
            })
            .map_err(|e| anyhow::anyhow!("registering clipboard channel: {e}"))?;
    }

    if let Some(clip_thumb_rx) = clip_thumb_rx {
        event_loop
            .handle()
            .insert_source(clip_thumb_rx, |event, _, app| {
                if let channel::Event::Msg(ev) = event {
                    app.on_clip_thumb(ev);
                }
            })
            .map_err(|e| anyhow::anyhow!("registering clip-thumb channel: {e}"))?;
    }

    if let Some(clip_unfurl_rx) = clip_unfurl_rx {
        event_loop
            .handle()
            .insert_source(clip_unfurl_rx, |event, _, app| {
                if let channel::Event::Msg(ev) = event {
                    app.on_unfurl(ev);
                }
            })
            .map_err(|e| anyhow::anyhow!("registering clip-unfurl channel: {e}"))?;
    }

    if let Some(notif_icon_rx) = notif_icon_rx {
        event_loop
            .handle()
            .insert_source(notif_icon_rx, |event, _, app| {
                if let channel::Event::Msg(res) = event {
                    app.on_notif_icon(res);
                }
            })
            .map_err(|e| anyhow::anyhow!("registering notif-icon channel: {e}"))?;
    }

    if let Some(desktop_icon_rx) = desktop_icon_rx {
        event_loop
            .handle()
            .insert_source(desktop_icon_rx, |event, _, app| {
                if let channel::Event::Msg(res) = event {
                    app.on_desktop_icon(res);
                }
            })
            .map_err(|e| anyhow::anyhow!("registering desktop-icon channel: {e}"))?;
    }

    if let Some(dict_rx) = dict_rx {
        event_loop
            .handle()
            .insert_source(dict_rx, |event, _, app| {
                if let channel::Event::Msg(ev) = event {
                    app.on_dict_loaded(ev);
                }
            })
            .map_err(|e| anyhow::anyhow!("registering dict channel: {e}"))?;
    }

    // Live launcher reload: rescan when a `.desktop` file is added, removed,
    // or rewritten in any XDG application dir, so launcher changes (webapps-gen
    // regenerating from ~/.config/webapps.list, or an external package install)
    // appear without restarting the daemon. Level-triggered inotify on the one
    // event loop — no extra thread. A fresh rescan also clears the negative
    // icon cache so newly added icons resolve.
    if let Some(watch_fd) = apps::watch_application_dirs() {
        let source = Generic::new(watch_fd, Interest::READ, Mode::Level);
        if let Err(e) =
            event_loop
                .handle()
                .insert_source(source, |_readiness, fd, app: &mut App| {
                    apps::drain_inotify(fd.as_fd());
                    app.indexer.request_rescan_fresh();
                    Ok(PostAction::Continue)
                })
        {
            warn!("cannot watch application dirs for live reload: {e}");
        }
    }

    // FILE SEARCH's watched folders (`file_search.rs`): what lands at the top
    // of Downloads, Desktop, Documents… is found at once, not at the next
    // walk of home. Same level-triggered inotify on the one loop.
    app.file_watched = file_search::watched_dirs();
    if let Some(watch_fd) = apps::watch_dirs(&app.file_watched) {
        let source = Generic::new(watch_fd, Interest::READ, Mode::Level);
        if let Err(e) = event_loop.handle().insert_source(source, |_readiness, fd, app: &mut App| {
            let _perf = perf::INOTIFY_FILES.time();
            apps::drain_inotify(fd.as_fd());
            app.files_fresh_soon();
            Ok(PostAction::Continue)
        }) {
            warn!("cannot watch the owner's folders for file search: {e}");
        }
    }

    // The desktop follows its folder: a file saved to, dropped into or
    // removed from ~/Desktop shows up (or goes) without a restart. Same
    // level-triggered inotify on the one loop.
    if app.desktop_layer.is_some() {
        let dir = desktop::desktop_dir();
        if let Some(watch_fd) = apps::watch_dirs(std::slice::from_ref(&dir)) {
            let source = Generic::new(watch_fd, Interest::READ, Mode::Level);
            if let Err(e) =
                event_loop
                    .handle()
                    .insert_source(source, |_readiness, fd, app: &mut App| {
                        let _perf = perf::INOTIFY_DESKTOP.time();
                        apps::drain_inotify(fd.as_fd());
                        app.desktop_reload_soon();
                        Ok(PostAction::Continue)
                    })
            {
                warn!("cannot watch the desktop folder for live reload: {e}");
            }
        } else {
            warn!("cannot watch {}: desktop icons will not follow changes", dir.display());
        }
    }

    // THE LOCK SCREEN'S STRIP (`stats.rs`): its folder watched, so the strip
    // is drawn the moment a lock screen comes up (its feeder's first files),
    // not at the next Brain snapshot — and let go as it goes.
    if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR") {
        let dir = std::path::PathBuf::from(run).join("golem/lock");
        let _ = std::fs::create_dir_all(&dir);
        if let Some(watch_fd) = apps::watch_dirs(std::slice::from_ref(&dir)) {
            let source = Generic::new(watch_fd, Interest::READ, Mode::Level);
            if let Err(e) = event_loop.handle().insert_source(source, |_readiness, fd, app: &mut App| {
                apps::drain_inotify(fd.as_fd());
                app.lock_pills_tick();
                app.battery_lock_seen();
                Ok(PostAction::Continue)
            }) {
                warn!("cannot watch the lock screen's folder: {e}");
            }
        }
    }

    // AN APP CLOSED FOR MEMORY (`oom_watch.rs`): the session's systemd tells,
    // the gear says it (`moments.rs`).
    {
        let (tx, rx) = calloop::channel::channel::<String>();
        match event_loop.handle().insert_source(rx, |ev, _, app: &mut App| {
            if let calloop::channel::Event::Msg(name) = ev {
                app.moment_app_closed(name);
            }
        }) {
            Ok(_) => oom_watch::spawn(tx),
            Err(e) => warn!("cannot hear apps closed for memory: {e}"),
        }
    }

    // The phones synced over Wi-Fi are looked for every minute
    // (`desktop_config.rs`).
    if app.desktop_layer.is_some() {
        let every = calloop::timer::Timer::from_duration(desktop_config::SYNC_TICK);
        if let Err(e) = event_loop.handle().insert_source(every, |_, _, app: &mut App| {
            app.phone_sync_tick();
            calloop::timer::TimeoutAction::ToDuration(desktop_config::SYNC_TICK)
        }) {
            warn!("phones cannot be synced over Wi-Fi: {e}");
        }
    }

    // What is plugged in stands on the desktop: sticks and phones are
    // mounted as they arrive (`mounts.rs`), and the list comes here.
    if app.desktop_layer.is_some() {
        let (mount_tx, mount_rx) = calloop::channel::channel::<Vec<mounts::Mounted>>();
        mounts::spawn(mount_tx);
        if let Err(e) = event_loop.handle().insert_source(mount_rx, |event, _, app: &mut App| {
            if let calloop::channel::Event::Msg(list) = event {
                app.on_mounts(list);
            }
        }) {
            warn!("cannot hear about plugged-in drives: {e}");
        }
    }

    // THE MOUSE'S OWN PROTOCOL (`mouse/`): a Logitech mouse's choices put on
    // it as it comes, its diverted buttons heard; the dock's own verbs a
    // button runs come here. Never in a test rig (the mouse there is the
    // REAL one: its buttons would be diverted to the rig's dock) unless
    // asked with GOLEM_RIG_MOUSE.
    if std::env::var_os("GOLEM_RIG").is_none() || std::env::var_os("GOLEM_RIG_MOUSE").is_some() {
        let (mouse_tx, mouse_rx) = calloop::channel::channel::<Command>();
        mouse::device::start(mouse_tx);
        if let Err(e) = event_loop.handle().insert_source(mouse_rx, |event, _, app: &mut App| {
            if let calloop::channel::Event::Msg(command) = event {
                app.handle_command(command);
            }
        }) {
            warn!("the mouse's buttons cannot reach the dock: {e}");
        }
    }

    // The scanners there are: the Printers page's, and the first one an
    // app to scan with, once (`scanners.rs`).
    {
        let (scan_tx, scan_rx) = calloop::channel::channel::<Vec<scanners::Scanner>>();
        scanners::spawn(scan_tx);
        if let Err(e) = event_loop.handle().insert_source(scan_rx, |event, _, app: &mut App| {
            if let calloop::channel::Event::Msg(found) = event {
                app.on_scanners(found);
            }
        }) {
            warn!("cannot hear about scanners: {e}");
        }
    }

    // Intellihide: watch Hyprland window events so the dock can stay
    // up while nothing overlaps its zone, plus a steady poll — this
    // Hyprland emits no event for float toggles or float moves/resizes,
    // so events alone can never catch every layout change. Optional:
    // without Hyprland IPC the dock simply always auto-hides.
    // A 1 s clock tick for the OPTIONS time pill (redraws only on change).
    if app.options_layer.is_some() {
        if let Err(e) = event_loop.handle().insert_source(
            Timer::from_duration(Duration::from_secs(1)),
            |_, _, app: &mut App| {
                if app.tick_options_clock() {
                    app.sync_options_input();
                    app.draw_options();
                }
                TimeoutAction::ToDuration(Duration::from_secs(1))
            },
        ) {
            warn!("options clock timer failed: {e}");
        }
    }

    // Watch Hyprland window events when the dock's intellihide or the OPTIONS
    // topbar (colour-match + window pill) needs them.
    if app.config.input.intellihide || app.options_layer.is_some() {
        match hypr::subscribe(&event_loop.handle()) {
            Ok(()) => app.hypr_events_back(),
            Err(e) => {
                // (Not there yet — a restart racing the compositor's: tried
                // again until it is.)
                warn!("Hyprland IPC unavailable: {e:#}; trying again");
                hypr::resubscribe_later(&event_loop.handle(), hypr::RESUBSCRIBE_FIRST);
            }
        }
    }

    // Put the remembered screen look back on. This is the reboot/login arm of
    // `screen.rs`: nothing else on the system remembers that the user asked for
    // warmth, and on a fresh boot no hyprsunset is running at all — the applier
    // starts one. (The other arm is Hyprland's monitor/config events, which
    // catch the CTM the compositor drops mid-session.)
    app.reassert_screen_state();
    // Same shape for the window MODE: the float rule lives in the compositor,
    // which forgets it when it restarts, while the store still remembers
    // (`settings.rs`).
    app.reassert_floating_mode();
    // The control panel's choices that live outside the compositor.
    controls::reassert();
    // Controls → Rounded corners: which surfaces are drawn square.
    app.corners_apply();
    crate::title_bars::assert_at_start();
    // (Two screens plugged in that say they are the same: each by its own
    // connector.)
    app.monitors_part_twins();
    // (A screen's turn tried when the last session ended, never kept.)
    app.monitors_turn_left_over();
    // THE LID: told of by the compositor, looked at now.
    app.lid_binds();
    app.monitors_lid();
    // ONE SCREEN ALONE, chosen for this set of screens: the others off.
    app.monitors_alone_apply();
    app.monitors_modeless();
    // The palette: the shell wears it, the apps get its files — at the light
    // the sun asks for now, where Ambient is on.
    app.lighting_wake();
    app.colors_apply(true);
    // …and, if the owner asked, the light follows the sun (in front of them).
    app.lighting_start();
    // The desktop's names take their ink from the wallpaper behind them.
    app.desktop_ink_start();
    app.gear_startup();
    // Each app's remembered window place rides its own rule (`window_memory`).
    app.reassert_place_rules();
    // The side's column, as a dock of this login left it (`side.rs`).
    app.side_restore();

    // Declarative installs: the package list is the source of truth.
    // Restore installs that were mid-flight when the daemon last stopped
    // (an HM switch restarts changed user units; the root helper's rebuild
    // continues regardless — the re-arm joins or fast-completes it), seed
    // the list once from the managed set (the migration from the old
    // imperative `nix profile` era), then adopt any attr in the list that
    // the managed cache is missing (a hand-edited list, or an install whose
    // rebuild landed while the daemon was away).
    let rearmed = app.restore_install_state();
    applier::seed_if_missing(&app.managed.all_attrs());
    app.managed.adopt_list(&applier::list_attrs());
    app.recompute_removable();
    // F13 startup reconcile: a re-armed install already proves the whole
    // list once its apply lands. Otherwise, a list newer than the last
    // successful apply run means an edit never got applied (a failed run's
    // revert lost with the daemon, an uninstall the helper never saw) —
    // arm one blocking ensure-apply on the mutation thread. When neither
    // fires, the first app scan still runs the profile-drift sweep
    // (`resolve_pending_installs`).
    if rearmed {
        app.reconciled = true;
    } else if applier::needs_apply() {
        app.reconciled = true;
        info!("package list not yet proven applied; reconciling");
        app.nix
            .request(nix::Request::EnsureApplied { force: false });
    }
    // Surface the Recycle Bin on the dock the first time (a one-shot pin; the
    // user can move or unpin it freely afterwards — we never re-pin it).
    app.pin_trash_once();
    // …and the Settings gear, just before it (same one-shot rule).
    app.pin_control_panel_once();
    // …and the Apps button, first on the dock (Launchpad's place).
    app.pin_apps_grid_once();
    // If a previous daemon died while STAGE mode was up, its gap rules and its
    // maximized window outlived it. Put them back before the user sees them.
    stage::recover_if_stranded();
    boost::recover_if_stranded();
    // …and the echo listener's recorders a dock that died mid-listen left
    // running (they recorded the microphone for hours: `out_align::tied`).
    std::thread::spawn(out_align::end_leftovers);
    // …and GAME MODE's workspace (`game_mode.rs`): put away when empty.
    app.game_mode_recover();
    // The same for Escape: a daemon that died while a dictation was being
    // written out left the key bound to its cancel (card/dictate.rs).
    app.dictate_esc(false);
    // …and for Ctrl +/−/0, held by the bar, the card, fast launch or a group.
    app.zoom_keys_release();
    // The file manager's windows that stood open when the dock last went
    // down within this login come back on their folders.
    app.filer_restore_session();
    // …and it answers "show in folder" for every other app.
    app.filer_serve_dbus();
    // (A folder on a phone is read for what it holds off the loop.)
    app.filer_folder_bell();

    info!("daemon up; try: waverunner-ctl toggle");
    // The loop's meter (perf::LOOP_LATE): how long each turn took, from the
    // moment the poll came back to the moment it goes back to sleep — every
    // ms of it a ms the shell answered nothing. `waverunner-ctl debug-perf`
    // reads it. It asks for no wake-up of its own (it was a 25 ms timer until
    // 2026-10-30: 40 wake-ups a second of a dock at rest, for a meter).
    let _ = event_loop.handle().insert_source(perf::TurnMeter, |_, _, _app: &mut App| {});
    // The dock's own figures, rasterised ahead of the index (see
    // `apps::Figures`) — a moment on, past the GPU's and the surfaces' first
    // frames: made alongside them they slowed those (contention; the first
    // turn went from 0.35 s to 0.8 s, 2026-10-29), and the index lands later.
    let _ = event_loop.handle().insert_source(
        Timer::from_duration(Duration::from_millis(150)),
        |_, _, _app: &mut App| {
            apps::prewarm_figures();
            TimeoutAction::Drop
        },
    );
    // One view of the compositor per turn of the loop (hypr::SNAPSHOT).
    hypr::snapshot_enable();
    while !app.exit {
        // (The error is written to the log before it ends the dock: started
        // by the compositor, its stderr goes nowhere — the shell vanished
        // with no word of why, Max, 2026-10-20.)
        if let Err(e) = event_loop.dispatch(None, &mut app) {
            error!("event loop: {e:#}; the dock ends");
            return Err(e).context("event loop dispatch");
        }
        // A stall the owner would feel gets a line of its own, so the log says
        // WHEN, and the marks what the loop did meanwhile.
        if let Some((took, marks)) = perf::turn_ended() {
            info!("loop: stalled {} ms (the shell answered nothing): {marks}", took.as_millis());
        }
        hypr::snapshot_reset();
    }
    info!("layer surface closed, exiting");
    Ok(())
}

/// Everything the event loop mutates: Wayland state objects, the
/// renderer, and the UI state machine.
pub struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,

    conn: Connection,
    qh: QueueHandle<App>,
    loop_handle: LoopHandle<'static, App>,
    compositor: CompositorState,
    layer: LayerSurface,
    renderer: Option<Renderer>,
    /// The GPU opened ahead for the dock's surface, until its first frame.
    gpu_warm: Option<std::thread::JoinHandle<anyhow::Result<renderer::WarmGpu>>>,
    /// The surfaces whose first configure waits for it (`gpu_not_ready`),
    /// and whether the look for it is on.
    gpu_waiting: Vec<GpuWaiter>,
    gpu_wait_timer: bool,
    /// A renderer was made in this turn of the loop: the next surface's
    /// waits for the next turn. Four first frames on GL landed in one turn
    /// on the 2013 MacBook Air — 195 ms deaf — when the GPU was already
    /// open and every configure came at once (2026-10-30).
    renderer_turn: bool,
    /// Fractional-scale state per surface (see `fractional.rs`); `None` when
    /// the compositor lacks the protocols (integer `render_scale` path).
    dock_fscale: Option<fractional::SurfaceScale>,
    /// What a surface made again on another screen is made with (`dock_screen.rs`).
    screen_kit: Option<dock_screen::Kit>,
    /// Which screen the dock is on, made again on another when called there
    /// (`dock_screen.rs`), and the edges that catch the pointer on the others.
    dock_screens: dock_screen::DockScreens,
    /// The rest of the shell's surfaces on the right screen (`shell_screens.rs`).
    shell_screens: shell_screens::ShellScreens,
    /// Each surface's visible region (see `visible.rs`); `None` without the
    /// protocol.
    pub(crate) dock_visible: Option<visible::SurfaceVisible>,
    pub(crate) options_visible: Option<visible::SurfaceVisible>,
    pub(crate) deck_visible: Option<visible::SurfaceVisible>,
    options_fscale: Option<fractional::SurfaceScale>,
    deck_fscale: Option<fractional::SurfaceScale>,
    /// The "OPTIONS" topbar surface (a near-transparent top-edge strip), its
    /// renderer, and its logical size from `configure`.
    options_layer: Option<LayerSurface>,
    options_renderer: Option<Renderer>,
    options_size: (u32, u32),
    /// The last exclusive-zone height and surface height committed for the
    /// topbar (`None` until [`Self::sync_options_zone`] first runs). Both are
    /// set at surface creation from the configured height; this tracks them
    /// at the live scale so output and zoom events only commit on change.
    options_zone: Option<(i32, u32)>,
    /// The output the shell's scale-owner surface (topbar, else dock) actually
    /// maps to, learned from `wl_surface` enter — the authoritative source for
    /// the small-screen scale on multi-output setups (enumeration order says
    /// nothing about where the compositor put the bar). `None` before the
    /// first enter and after a leave: fall back to the first output.
    shell_output: Option<wl_output::WlOutput>,
    /// Smart-gaps colour-match: when a maximized window is flush under the
    /// bar, the bar is painted this sampled colour (opaque); `None` = the
    /// default transparent strip. See [`screencopy`].
    options_bar_matched: Option<[f32; 4]>,
    /// The bar's own frosted (wallpaper-tinted) colour, sampled while the bar is
    /// *transparent* and the notification drawer is open, so the box can
    /// continue the pill's colour instead of a flat slab. See [`screencopy`].
    options_pill_color: Option<[f32; 4]>,
    /// The dock's twin of `options_bar_matched`: a maximized window flush
    /// above the dock, sampled and painted opaque; `None` = no match, the
    /// dock falls back to `dock_pill_color`. See [`screencopy`].
    dock_bar_matched: Option<[f32; 4]>,
    /// The dock's twin of `options_pill_color`: its own frosted backdrop,
    /// sampled continuously while nothing is matched (and frozen while the
    /// card is open — see `screencopy::reeval_dock_bar`). See [`screencopy`].
    dock_pill_color: Option<[f32; 4]>,
    /// The clipboard box's OWN frosted backdrop, sampled beside `clip_rect`
    /// (left edge) instead of `notif_rect` (right edge) — its own dedicated
    /// sample, not a reuse of `options_pill_color`. See `Slot::ClipFrost`:
    /// the two used to share one sample, which is why an unmatched
    /// clipboard box took whatever the wallpaper is on the opposite side of
    /// the screen from where it actually sits.
    clip_pill_color: Option<[f32; 4]>,
    /// What the fast launch card really shows under its words: the screen
    /// read INSIDE the card's footprint, its clear glass over whatever is
    /// behind (`screencopy::read_fast_backdrop`). `None` until a capture
    /// lands while it is up.
    fast_backdrop: Option<[f32; 4]>,
    /// What the bar currently wants sampled (`None` = nothing). Merged with
    /// `dock_want`/`clip_want` into one capture — see
    /// [`screencopy::App::rebuild_capture_target`].
    bar_want: Option<screencopy::SampleWant>,
    /// What the dock currently wants sampled (`None` = nothing, including
    /// while frozen with the card open).
    dock_want: Option<screencopy::SampleWant>,
    /// What the clipboard box's frost sample currently wants (`None` =
    /// nothing — only requested while the bar itself is unmatched, same as
    /// `bar_want`'s own `BarFrost`).
    clip_want: Option<screencopy::SampleWant>,
    /// The output + rows to sample for the current merged capture (if any).
    options_match: Option<screencopy::CaptureTarget>,
    /// An in-flight screencopy of the focused output.
    capture: Option<screencopy::Capture>,
    /// Whether a resample timer is already queued.
    options_poll_pending: bool,
    /// The resample poll is the caller of the capture being started (it may
    /// then be a patient one — `screencopy::App::start_options_capture`).
    capture_from_poll: bool,
    /// …or a compositor event is (a window moved, a workspace switched): the
    /// sample wanted is the frame that shows the change.
    capture_from_event: bool,
    /// The sampler's state (`screencopy::App::pump_capture`): how much a
    /// sample is wanted and since when; when the last one was delivered; the
    /// earliest the next unasked one may be taken; whether the next frame is
    /// to be forced; and its two timers.
    capture_demand: screencopy::Demand,
    demand_since: Option<Instant>,
    capture_delivered: Option<Instant>,
    capture_next_at: Option<Instant>,
    capture_force: bool,
    capture_share_timer: bool,
    capture_deadline_timer: bool,
    /// The steady zone poll is installed (intellihide): it re-evaluates the
    /// colour-match on every tick, so the colour poll does not run as well.
    zone_poll_running: bool,
    zone_poll: Option<calloop::RegistrationToken>,
    /// When a colour capture last brought a frame.
    colour_sampled_at: Option<std::time::Instant>,
    /// A [`screencopy`] settle-burst re-evaluation is armed (one quick
    /// follow-up capture after a sample changed a colour).
    options_burst_pending: bool,
    /// The last capture ended in `failed`. A single failure earns a quick
    /// burst retry (it is usually transient, and mid-transition is exactly
    /// when the colour must not sit still); a *run* of them falls back to
    /// the slow poll instead of retrying several times a second forever.
    options_capture_failing: bool,
    /// wlr-screencopy manager + shm plumbing for the colour sampling.
    screencopy: Option<ZwlrScreencopyManagerV1>,
    shm: Option<Shm>,
    shm_pool: Option<RawPool>,
    /// linux-dmabuf and the GPU buffer the sampler captures into (see
    /// dmabuf.rs). `dmabuf_off`: back to shm for good (the buffer could not
    /// be made, or the compositor refused it before ever filling one, or
    /// three times running); `dmabuf_ok`: it has delivered at least once.
    linux_dmabuf: Option<ZwpLinuxDmabufV1>,
    dmabuf: Option<screencopy::DmabufTarget>,
    dmabuf_off: bool,
    dmabuf_ok: bool,
    dmabuf_fails: u8,
    /// Pointer-lock + relative-motion managers (both optional — absent on a
    /// compositor without the protocols). Used only by the [current task] pill's
    /// right-click "nub drag" (see nub_drag.rs).
    pointer_constraints: Option<ZwpPointerConstraintsV1>,
    relative_pointer_manager: Option<ZwpRelativePointerManagerV1>,
    /// An in-flight nub drag: the cursor is locked and touchpad motion is moving
    /// the focused window. `None` when not dragging. (Hardware-mouse path.)
    nub_drag: Option<nub_drag::NubDrag>,
    /// Where each window stood before a right-click on the pill centred it
    /// (address → position): the next right-click returns it there. Kept
    /// until the window closes (see nub_drag.rs, `click_move`).
    nub_home: std::collections::HashMap<String, (i32, i32)>,
    /// An in-flight scroll drag: two-finger scroll over the current-task pill is
    /// moving the focused window (the touchpad path). `None` when not dragging.
    scroll_drag: Option<nub_drag::ScrollDrag>,
    /// The side: windows thrown to the right edge by a flick on the
    /// current-task pill, each in its slot (`side.rs`).
    side: side::Side,
    /// An in-flight pinch resize: a two-finger pinch over the current-task pill is
    /// resizing the focused window. `None` when not pinching.
    pinch_drag: Option<nub_drag::PinchResize>,
    /// Touchpad multi-finger gesture protocol + the swipe/pinch objects (kept
    /// alive so their events flow). Used to resize the window from a gesture on
    /// the current-task pill; None if the compositor lacks the protocol.
    pointer_gestures: Option<ZwpPointerGesturesV1>,
    /// Auto Lighting: who is at the screen, the hour's look, the fade.
    lighting: lighting::Lighting,
    swipe_gesture: Option<ZwpPointerGestureSwipeV1>,
    pinch_gesture: Option<ZwpPointerGesturePinchV1>,
    /// OPTIONS content (pills): which surface the pointer is on, its position,
    /// the hovered pill, and the data the pills show.
    pointer_surface: options::PointerSurface,
    options_ptr: Option<(f32, f32)>,
    options_hover: Option<options::PillId>,
    options_clock: String,
    /// Full date shown when the clock pill is hovered ("Friday, 31 July 2026").
    options_date: String,
    options_title: Option<String>,
    /// Live-resize readout: the size appended to the window pill's title
    /// (`current task (342x343)`) while a resize drag is in flight
    /// (`None` = title alone).
    options_resize_live: Option<(i32, i32)>,
    /// While the overview owns the screen, the title of the thumbnail
    /// under the pointer — the pill follows the pointer instead of the
    /// focused window (waveview reports it; `None` = nothing hovered).
    /// What the focused window IS — tiled, floating, pseudo, fullscreen.
    /// `refresh_window_mode` keeps it current; clicks act on it.
    options_mode: hypr::WindowMode,
    /// The window `options_mode` was read from. Comparing it against the next
    /// read is what tells a window CHANGING shape from focus landing on a
    /// different one — see `refresh_window_mode`.
    options_mode_addr: Option<String>,
    /// Whether the focused window is pinned — the pin pill rests on the bar
    /// while it is (`options::PillId::Pin`).
    options_pinned: bool,
    /// Whether a solitary-pseudo sweep is already waiting on its timer, so a
    /// burst of window events costs one sweep — see `schedule_solitary_pseudo`.
    pseudo_sweep_pending: bool,
    /// The mode the bar is currently laid out from. Catches up with
    /// `options_mode` only once the pointer leaves the surface, so the buttons
    /// never move under the hand that pressed them — `UXRules.md` §2, via
    /// `sync_window_state`.
    options_mode_shown: hypr::WindowMode,
    overview_hover: Option<String>,
    /// The window under the pointer in the overview, by address. What entering
    /// the stage from the map puts on it — the title alone cannot say which
    /// window it was.
    overview_hover_addr: Option<String>,
    /// Whether a resize drag is in flight (waveview watches the
    /// compositor's drag state and writes resize-drag-on/off to the socket).
    resize_drag: bool,
    /// Whether the fast sampling mini-loop behind the readout is armed.
    resize_watch_running: bool,
    /// STAGE mode (Super+Enter): one task alone on screen over the task deck.
    /// Inert until entered — see `stage`.
    stage: stage::Stage,
    /// The boost a game gets while it has the screen (`boost.rs`).
    boost: boost::Boost,
    /// GAME MODE: the library on its own workspace (`game_mode.rs`).
    game: game_mode::GameMode,
    /// The deck's own bottom-edge layer surface + renderer, built on its first
    /// configure like the topbar's. Present but empty (and click-through)
    /// whenever stage mode is off.
    deck_layer: Option<LayerSurface>,
    deck_renderer: Option<Renderer>,
    /// The deck surface's logical size.
    deck_size: (u32, u32),
    /// The output's logical size, so a tile can carry the screen's aspect.
    deck_screen: (f32, f32),
    /// Tile layout + the swap choreography — see `deck`.
    deck: deck::Deck,
    /// Last deck frame time, for dt-based tile motion.
    deck_last_frame: Option<std::time::Instant>,
    /// Whether a deck frame callback is already in flight, so a burst of
    /// redraws does not stack callbacks.
    deck_frame_pending: bool,
    /// A timer is armed to draw the deck again (a frame that presented
    /// nothing gets no callback; its tweens tick on this instead).
    deck_tick_timer: bool,
    /// The off-loop window-thumbnail capturer for the deck.
    deck_thumbs: deck_thumbs::DeckThumbs,
    /// The deck tiles (by key) wearing the speaker badge: those whose task
    /// can be heard (see `deck_sounding`).
    deck_audio_map: HashSet<String>,
    /// Thumbnail texture layers on the deck's renderer, by tile key (a window
    /// address, or `ws-N` for a desk), plus the chains themselves (kept so a new
    /// layer can re-upload the whole array).
    deck_thumb_layer: HashMap<String, u32>,
    deck_thumb_chains: Vec<Vec<u8>>,
    /// Windows per workspace as of the last deck rebuild. A desk's picture is of
    /// the whole workspace, so it goes stale when the workspace gains or loses a
    /// window even though its tile has not moved — this is what notices.
    deck_desk_counts: HashMap<i64, u32>,
    /// Layers allocated in the deck renderer's icon array. Pre-sized at
    /// rebuild so a thumbnail arriving is a single-layer write, never a
    /// reallocation. See `rebuild_deck`.
    deck_icon_capacity: u32,
    /// Pointer position on the deck surface — only `Enter`/`Motion` carry
    /// coordinates, so the button handler reads the last one seen.
    deck_ptr: Option<(f32, f32)>,
    /// A 3/4-finger swipe walking the border along the deck, from the waveview
    /// plugin (`stage-swipe`). `None` between gestures.
    deck_swipe: Option<deck::DeckSwipe>,
    /// When the last swipe message landed, and whether the quiet-gesture guard
    /// is already waiting — see `arm_deck_swipe_guard`.
    deck_swipe_last: std::time::Instant,
    deck_swipe_guard: bool,
    /// When the last gesture committed, so its own late messages cannot be read
    /// as the start of another one.
    deck_swipe_ended: std::time::Instant,
    /// The DESKTOP: `~/Desktop` as icons on a surface under the windows, with
    /// its own renderer (built on first configure) — see `desktop`. `None`
    /// when disabled, or after the compositor closed it.
    /// The surface the desktop's menus are drawn on, above the windows.
    desktop_top: desktop_top::Top,
    /// The long things being done, shown as one pill on the OPTIONS bar
    /// (`tasks.rs`); `task_tx` is how their workers report, made at the first.
    pub(crate) tasks: tasks::Tasks,
    task_tx: Option<calloop::channel::Sender<tasks::Report>>,
    task_pill: task_pill::TaskPill,
    /// The prints on the bar, each a task (`printing.rs`).
    print_tasks: printing::PrintTasks,
    /// The screen being recorded (`record.rs`), a task on the bar.
    recording: Option<record::Recording>,
    /// THE CAPTURE TOOL (`capture.rs`): up or not, and what was chosen last.
    capture_tool: capture::Capture,
    /// Its pills on the banner (`capture_pill.rs`).
    capture_pills: capture_pill::CapturePills,
    /// The pointer is on the bar: Ctrl +/−/0 are its zoom's, unless a dock
    /// stack is open.
    bar_zoom_keys: bool,
    /// What Ctrl +/−/0 are bound to zoom now (`zoom.rs`).
    zoom_keys_for: Option<&'static str>,
    /// The bar's phone pill (`phone_pill.rs`).
    phone_pill: phone_pill::PhonePill,
    /// The bar's pills of the plugged-in sticks and cards (`drive_pill.rs`).
    drive_pills: drive_pill::DrivePills,
    /// The power key's pills on the banner (`power_pill.rs`).
    power: power_pill::PowerPills,
    /// The sleep timer's countdown and X on the banner (`timer_pill.rs`).
    timer_pill: timer_pill::TimerPill,
    /// The gear box's sleep timer (`sleep_timer.rs`).
    sleep_timer: sleep_timer::SleepTimer,
    /// THE BOX'S TERMINAL (`term.rs`): "./" typed in the box.
    term: term::TermState,
    /// The banner's pill for the terminal (`term_pill.rs`).
    term_pill: term_pill::TermPill,
    desktop_layer: Option<LayerSurface>,
    /// The Lighting's veil over the wallpaper (`veil.rs`).
    veil_layer: Option<veil::VeilLayer>,
    desktop_renderer: Option<Renderer>,
    /// The desktop surface's logical size.
    desktop_size: (u32, u32),
    desktop_fscale: Option<fractional::SurfaceScale>,
    desktop_visible: Option<visible::SurfaceVisible>,
    /// The items, their cells and icon layers, hover and press.
    desktop: desktop::Desktop,
    /// The file manager's windows (`filer.rs`).
    filer: filer::Filer,
    /// The desktop's off-loop icon resolver (its own `IconLoader`).
    desktop_icons: Option<notif_icons::NotifIcons>,
    /// One desktop frame callback in flight at a time; a draw asked for
    /// meanwhile waits for it (`desktop_dirty`).
    desktop_frame_pending: bool,
    desktop_dirty: bool,
    /// When the desktop last drew while something of its was easing (the
    /// icons fading in or out), for dt; `None` at rest.
    desktop_last_frame: Option<Instant>,
    /// A timer is armed to draw the desktop again: an easing frame that
    /// presented nothing gets no frame callback (see `draw_desktop`).
    desktop_tick_timer: bool,
    /// Another app's drag hovering the desktop (its offer, kept until the
    /// drop is read and finished).
    desktop_dnd_offer: Option<DragOffer>,
    /// The CARD: the shelf that rides the windows, on a surface of its own
    /// over them — see `card`. Its renderer is built when a card is first
    /// drawn. `None` after the compositor closed the surface.
    card_layer: Option<LayerSurface>,
    card_renderer: Option<Renderer>,
    /// The card surface's logical size (the output's).
    card_size: (u32, u32),
    card_fscale: Option<fractional::SurfaceScale>,
    card_visible: Option<visible::SurfaceVisible>,
    card: card::Card,
    /// One frame in flight at a time, as on every surface.
    card_frame_pending: bool,
    card_dirty: bool,
    /// The last frame of an ease in progress (`None` at rest).
    card_last_frame: Option<Instant>,
    card_tick_timer: bool,
    /// The poll for the card's window is armed (see `card_poll_arm`).
    card_poll_timer: bool,
    /// The input region last sent for the card's surface.
    card_input: Vec<(i32, i32, i32, i32)>,
    /// The drag hovering the card, held from `enter` to the end of a drop.
    card_dnd_offer: Option<DragOffer>,
    /// Decaying focus-frequency scores driving the usage-aware focus cycle
    /// (clicking the current-task pill; see `focus_cycle`).
    frecency: focus_cycle::Frecency,
    /// An in-flight focus walk: the frozen ranked order consecutive pill
    /// clicks advance through.
    focus_walk: Option<focus_cycle::FocusWalk>,
    /// Address our own walk dispatch is focusing — that change is the
    /// walk's doing, not user signal, so the stats hook skips it.
    walk_focus_pending: Option<String>,
    /// An in-flight walk round the screens (Super+`), until something is
    /// touched on the screen it stands on.
    screen_walk: Option<focus_cycle::ScreenWalk>,
    /// Screens by connector name, the one last worked on first.
    screen_recent: Vec<String>,
    options_active_addr: Option<String>,
    /// The screen the focused window is on (read when the focus moves): the
    /// bar wears the stage's cluster only for a window of the stage's screen.
    options_focus_screen: Option<String>,
    /// The focused window's app class. The witness the title grooming needs to
    /// recognise an app's signature on its own title (see [`crate::task_title`]):
    /// only `firefox` can say that `" — Mozilla Firefox"` is chrome.
    options_class: Option<String>,
    /// The window the pill's current text belongs to, and when that text last
    /// changed — the pair [`App::title_churn`] reads to tell a window retitling
    /// itself on its own timer from a task you actually switched to.
    options_title_addr: Option<String>,
    options_title_at: Option<std::time::Instant>,
    /// Measured (logical px) widths of the clock, date, and window-title text,
    /// so the proportional-font pills can be sized without re-measuring every
    /// frame.
    options_clock_w: f32,
    options_date_w: f32,
    options_title_w: f32,
    /// Module measurements (see `measure_options_text`): the module's sentence
    /// alone, and the sunset module's nested [turn on] pill (label + its
    /// padding). `options_title_w` carries their sum while a module holds the
    /// window pill, so the whole expansion is one ease.
    module_text_w: f32,
    sunset_inner_w: f32,

    /// Fullscreen auto-hide: whether the focused window is fullscreen, whether
    /// the bar is currently concealed, and the dwell/grace timers that reveal
    /// it on a deliberate top-edge hold.
    options_fullscreen: bool,
    options_hidden: bool,
    options_reveal_deadline: Option<Instant>,
    options_hide_deadline: Option<Instant>,
    /// Reveal animation state for the window control buttons.
    options_ctrl: options::CtrlAnim,
    /// Clock↔date "metamorphosis": the pill grows horizontally on hover and
    /// crossfades HH:MM into the full date, holding 3s after leave.
    options_clock_meta: options::ClockMeta,
    /// Title "metamorphosis": the window pill eases between two title widths
    /// and crossfades the two names, instead of jumping — the visible half of
    /// the Leader rule (`UXRules.md` §1).
    options_title_meta: options::TitleMeta,
    /// The Leader: the pill the pointer has hold of, if any. Its group is
    /// laid out from it rather than from its resting anchor, so it holds
    /// still while everything else re-flows (`UXRules.md` §1).
    options_leader: Option<options::Leader>,
    /// Per-group displacement from the resting layout, and the ease home that
    /// runs after the leader is released.
    options_lead: options::LeadAnim,
    /// The last control acted on from the bar, where it was drawn, and when —
    /// so that a concealment arriving straight afterwards can be blamed on it
    /// and leave that control behind (`UXRules.md` §4).
    options_acted: Option<(options::PillId, content::Rect, Instant)>,
    /// The sticky OPTION currently standing on a concealed bar, if any: the
    /// control that took the bar away, plus the doorway back to the rest.
    options_sticky: Option<options::Sticky>,
    /// The bar's own fade in/out, on the surface's shared tempo
    /// (`UXRules.md` §3).
    options_show: options::ShowAnim,
    /// Which window was last focused on each workspace, so a space entered by
    /// swipe hands back the window you left there (see [`crate::focus_cycle`]).
    ws_focus: std::collections::HashMap<i64, String>,
    /// The workspace whose focus is mid-restore, if any — recording is paused
    /// for it so the arrival focus cannot overwrite the note being restored.
    ws_restoring: Option<i64>,
    /// Notification OPTION: bell + peek + history dropdown (see [`crate::notif`]).
    notif: notif::NotifState,
    /// Clipboard OPTION: watched history + copy-back (see [`crate::clipboard`]).
    clip: clipboard::ClipState,
    /// Emoji picker: a mode of the clipboard box (see [`crate::emoji`]).
    emoji: emoji::EmojiState,
    /// Sender for the offline dictionary load worker (clipboard "define a word"
    /// panel). `None` when the topbar is disabled; the load is kicked lazily the
    /// first time the panel opens, and the finished map arrives on the loop.
    dict_tx: Option<channel::Sender<dict::Event>>,
    /// Off-thread resolver turning a notification's icon hint into a card-tile
    /// mip chain (`None` when the topbar is disabled).
    notif_icons_handle: Option<notif_icons::NotifIcons>,
    /// Icon-hint / picture key → its layer in the bar's icon array
    /// (`options_icons`).
    notif_icon_slot: HashMap<String, u32>,
    /// Icon hints already requested from the resolver, so a redraw before the
    /// reply lands doesn't re-queue them.
    notif_icon_pending: HashSet<String>,
    /// Picture keys whose chain is being made off the loop.
    notif_image_pending: HashSet<String>,
    /// The notify daemon's events of this turn, folded together once
    /// (`on_notif_events`): twenty arrivals at once were twenty measures and
    /// twenty writes of the history in one turn, 116 ms (2026-10-29).
    notif_inbox: Vec<notifications::NotifEvent>,
    notif_inbox_timer: bool,
    /// THE MENUS' SYMBOLS (`glyphs.rs`) as chains, ONE copy for the desktop's
    /// menus, every file window and the phone box (each kept its own: 60
    /// symbols were 21 MB twice, 2026-10-29), and the keys asked of a
    /// resolver and not answered yet.
    symbols: HashMap<String, Vec<u8>>,
    symbols_asked: HashSet<String>,
    /// The bar's one icon array: who holds which layer.
    options_icons: options_icons::OptionsIcons,

    ui: UiState,
    config: Config,
    /// Icon-size level (0–3). Ctrl+Plus/Minus cycles through ICON_SCALES.
    icon_size: usize,
    /// The main screen's dock size (what the desktop's icons follow, and a
    /// screen the dock has no size of its own on starts at).
    icon_size_home: usize,
    /// Current buffer size in physical pixels, from `configure`.
    buffer_size: (u32, u32),
    scale_factor: i32,
    /// Timestamp of the previous drawn frame, for dt computation.
    last_frame: Option<Instant>,
    /// True while a frame callback is in flight (avoid double-requesting).
    frame_pending: bool,
    /// The next `draw` renders even with a frame callback out (a configure).
    draw_forced: bool,
    /// The OPTIONS bar's frame pacing (see `draw_options`): a callback is
    /// out since `options_frame_asked`; `options_dirty` = a draw was asked
    /// for meanwhile. `options_frame_staged` = a frame request is on the
    /// surface, to go with the next commit.
    options_frame_pending: bool,
    options_frame_asked: Option<Instant>,
    options_dirty: bool,
    /// Scene changed since the last draw; the pending frame callback
    /// (if any) will redraw.
    dirty: bool,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    /// cursor-shape-v1: the manager (None when the compositor lacks the
    /// protocol), the live pointer's shape device, the serial of its
    /// last Enter, and the last shape sent (dedupe per change).
    cursor_shape: Option<CursorShapeManager>,
    cursor_device: Option<WpCursorShapeDeviceV1>,
    enter_serial: u32,
    cursor_now: Option<Shape>,
    /// AGUA water bodies (1.0 at rest): the card silhouette, the dock
    /// icons, and the box content each chase the card's motion at their
    /// own tempo — integrated in `draw`, sloshing after the landing.
    agua_card: animation::Follower,
    agua_icons: animation::Follower,
    agua_content: animation::Follower,
    agua_breath: animation::Follower,
    /// Edge-spring jelly membrane for the main card: wobbles when the
    /// pointer crosses the card boundary (anticipation pre-kick, main kick,
    /// and Poisson cross-coupling, all fired as delayed velocity injections
    /// so the membrane feels like it has propagation inertia).
    jelly: jelly::JellyMembrane,
    /// Same jelly membrane for the open group box panel.
    box_jelly: jelly::JellyMembrane,
    /// Whether the pointer was inside the open box last motion event.
    pointer_inside_box: bool,
    /// Smoothed per-slot dock magnification (1.0 = rest): each frame the
    /// drawn scales ease toward the pointer-derived targets (quick bloom,
    /// slower melt) instead of snapping per pointer event. Resized with
    /// the dock; handed to `scene()` via `FrameInput::dock_mag`.
    dock_mag: Vec<f32>,
    /// The dock fill / ink / hover-wash colours actually on screen, each
    /// easing toward its sampled target (see `dock_surface_eased`) so
    /// colour changes fade instead of blinking — the ink's black↔white
    /// flip included. `None` until the first frame seeds them.
    dock_fill_anim: Option<[f32; 4]>,
    /// The toned glass's strength, eased with the fill (`DockPaint::tone`).
    dock_tone_anim: Option<[f32; 4]>,
    /// A WALLPAPER IS CHANGING (picked in its setting): until when the
    /// screen is sampled at every chance, so the shell's colours follow the
    /// picture's fade instead of landing in one step later; and the colour
    /// the new picture should give, read from its preview at once
    /// (`wallpaper_changing`).
    wall_until: Option<std::time::Instant>,
    wall_guess: Option<[f32; 4]>,
    /// Until when, at the latest, `wall_guess` stands in for a picture that
    /// has not reached the screen.
    wall_hold_until: Option<std::time::Instant>,
    /// The dock's sample of the desktop when the wallpaper was picked.
    wall_from: Option<[f32; 4]>,
    /// The quick box's own eased colours: it goes to the new picture's
    /// colour first, ahead of the screen.
    quick_fill_anim: Option<[f32; 4]>,
    quick_ink_anim: Option<[f32; 4]>,
    dock_ink_anim: Option<[f32; 4]>,
    dock_wash_anim: Option<[f32; 4]>,
    dock_plate_anim: Option<[f32; 4]>,
    /// Last gradient stops pushed to Hyprland as the active window-border
    /// colours (`push_window_border`: dock / notif-side / clipboard-side
    /// samples) — the throttle that keeps sampling noise off the
    /// compositor socket. `None` until the first push.
    border_pushed: Option<[[f32; 4]; 3]>,
    /// The border stops as last computed with the DESKTOP on screen, kept
    /// so the stage can borrow them instead of sampling its own dimmed
    /// backdrop (see [`App::border_stops`]). `None` only before the first
    /// desktop sample — e.g. a daemon started while the stage is already up.
    border_desktop: Option<[[f32; 4]; 3]>,
    /// Held keyboard modifiers (Ctrl+V pastes into the query).
    modifiers: Modifiers,
    /// Set only for the duration of a middle-click activation: force a
    /// fresh instance of a running app instead of activating it (the
    /// pointer-native equivalent of macOS's Cmd+click / Ctrl+click).
    force_new_instance: bool,
    /// Clipboard: the data-device manager and the seat's device (None
    /// when the compositor lacks the protocol), plus the channel paste
    /// threads answer on.
    data_device_manager: Option<DataDeviceManagerState>,
    data_device: Option<DataDevice>,
    paste_tx: channel::Sender<String>,
    /// Deadline of the pending auto-hide, if the pointer has left the
    /// dock. Re-entry clears it, invalidating the in-flight timer.
    hide_deadline: Option<Instant>,
    /// A frame-spacing timer is armed (software renderer, F12) — draw
    /// calls in the window coalesce into the timer's single redraw.
    soft_frame_timer: bool,
    /// The control panel's orbit frame is armed (`frame::orbit_soon`).
    orbit_tick: bool,
    /// Last pointer/keyboard activity — the F12 throttle stands down
    /// while the user is interacting, so scrolls and drags stay smooth
    /// even on a software renderer; only ambient animations (install
    /// ring, idle springs) get spaced out.
    last_input: Instant,
    /// A box close is settling to the dock and should rest a beat, then
    /// hide, once the collapse animation finishes.
    rest_hide_pending: bool,
    /// A keyboard hand-back in flight: one of our layers let go of the
    /// keyboard and the compositor is about to confirm it; then it goes to the
    /// window chosen at close time (see [`App::begin_keyboard_handback`]).
    kb_handback: Option<KbHandback>,
    /// Runs the hand-back's compositor calls off the event loop.
    kb_worker: hypr::KbWorker,
    /// The launcher lost the keyboard to a window the user chose while it was
    /// still open: the collapse that follows must not hand it anywhere else.
    kb_left_to_user: bool,
    /// Set when we just launched an app: the next window to map (within a
    /// grace window) is focused, since focus-follows-mouse won't hand
    /// keyboard focus to an app whose window opens away from the cursor.
    focus_launched: Option<Instant>,
    /// Last keyboard-interactivity value sent to the compositor.
    interactive: bool,
    /// Last input-region extent sent to the compositor.
    input_extent: Option<u32>,
    /// Last input-region horizontal inset sent (the transparent margin each
    /// side of the plate). Tracked alongside `input_extent` so the region
    /// re-syncs when the plate widens for minimized tiles, not just when its
    /// height changes.
    input_inset: Option<u32>,
    /// The dock plate's current width (basin), cached from the last layout so
    /// the input region can hug the centered plate on the full-width surface.
    dock_basin_w: f32,

    /// Discovered applications and home folders (icon texture layers
    /// are aligned with this order), plus transient file-search result
    /// entries appended past `base_len` while a query is live.
    entries: Vec<AppEntry>,
    /// What each entry is (app / file / icon asset), aligned with `entries`.
    kinds: Vec<apps::EntryKind>,
    /// Texture layer per entry: its own index for indexed entries, a
    /// generic asset layer for transient file-search results.
    icon_layers: Vec<u32>,
    /// Length of the indexed (non-transient) prefix of `entries`.
    base_len: usize,
    /// Texture layers of the generic folder/file/package icons, with
    /// their placeholder flags.
    /// Icon-carrier assets by id ("asset-folder", "asset-audio", …):
    /// (texture layer, letter-tile placeholder flag), one per scan.
    assets: HashMap<String, (u32, bool)>,
    /// Thumbnailer thread handle.
    thumbs: thumbs::Thumbs,
    /// Finished thumbnails by path: reserved-slot index + pixels (kept
    /// for re-upload after a rescan rebuilds the texture array).
    /// Each thumbnailed path's layer slot and its picture's aspect. The
    /// pixels themselves live on the GPU (and in the thumbnail cache on
    /// disk): kept here too they were 350 KB each, 53 MB for 160 — a tenth
    /// of a 4 GB machine's free memory (2026-10-29). The last few are kept
    /// in `thumb_recent` for the readers that need the pixels right away.
    thumb_map: HashMap<String, (usize, f32)>,
    thumb_recent: std::collections::VecDeque<(String, Vec<u8>)>,
    /// Round-robin cursor over the reserved thumbnail slots.
    thumb_next: usize,
    /// Paths with a thumbnail job in flight (request deduplication).
    thumb_pending: HashSet<String>,
    /// MOVING previews (the wallpapers' box): each GIF's or video's loop —
    /// its frames, and which one is on its texture now — kept only while
    /// that box is up; the ones asked for; and the clock they all play by.
    moving: HashMap<String, (Vec<Vec<u8>>, usize)>,
    moving_pending: HashSet<String>,
    moving_since: std::time::Instant,
    /// Files classified as video by extension but found to be audio-only
    /// (no video stream): shown with the audio icon, never re-requested.
    audio_paths: HashSet<String>,
    /// Handle to the nix threads (package index + profile mutations).
    nix: nix::Nix,
    /// Top-ranked packages for `pkg_hits_query`, delivered async by the
    /// nix thread; the Install section renders these.
    pkg_hits: Vec<nix::PkgEntry>,
    /// The query `pkg_hits` answers — `""` is the recommendations
    /// storefront, `None` means no answer yet. Stale hits keep showing
    /// until the fresh rank lands (no flicker between keystrokes).
    pkg_hits_query: Option<String>,
    /// How many of `pkg_hits` are the Install row; the rest is its "More".
    pkg_main: usize,
    /// The "More" cell's entry this refilter, while there is one (drawn as a
    /// plate with the word on it).
    pkg_more_cell: Option<usize>,
    /// The query last sent to be ranked: the refilters while it is being
    /// ranked ask nothing again (each ask was a whole second rank).
    pkg_asked: Option<String>,
    /// The packages' icons, a layer of the reserved tail each, held by
    /// package (`install::PkgIcons`).
    pkg_icons: install::PkgIcons,
    /// First reserved texture layer: the app icon count from the last
    /// `set_icons` upload.
    pkg_layer_base: u32,
    /// Texture layer of the Recycle Bin's metal figure (see `apps::dock_figure`).
    bin_layer: u32,
    /// First of Golem Files' four launcher layers (`files_icon`), once drawn.
    files_layer: Option<u32>,
    /// The first texture layer of the lone app's action symbols, in
    /// `app_actions::SYMBOLS` order (`app_actions::figures`).
    act_symbol_layer: Option<u32>,
    /// Grid names as fitted, by the cell's room (whole px) and the name —
    /// `None`: it fits on one line (`App::fitted_names`).
    name_fit: HashMap<u32, HashMap<String, Option<content::NameFit>>>,
    /// The apps button's stencil layer (`apps_icon::stencil_svg`).
    apps_stencil: Option<u32>,
    /// Whether the package index is usable yet (drives the Install hint).
    pkg_state: PkgIndexState,
    /// Whether we've asked the nix thread to load the index yet. The index is
    /// lazy: the ~8.6 MB parse happens on the first Install-section view, not
    /// at startup, so sessions that never search nixpkgs never pay for it.
    pkg_load_kicked: bool,
    /// Entry ids (package attrs / desktop ids) with a profile mutation
    /// in flight; their cells render dimmed and ignore input.
    busy_ids: HashSet<String>,
    /// Recently failed mutations: their cells flash "Failed" for
    /// [`FAIL_FLASH`] (details go to the log).
    failed_ids: HashMap<String, Instant>,
    /// Attrs being realized for an ephemeral "try it" run (drag a package
    /// out of the box). Their Install cell shows "Launching…" until the
    /// build lands; terminal-vs-GUI is decided from the built package
    /// (see [`nix::Event::Realized`]), then the run is spawned.
    launching: HashSet<String>,
    /// The waverunner-managed home-manager package list (source of truth
    /// for what the launcher installed, and the generator of
    /// `waverunner-packages.nix`). Drives removable/installed detection.
    managed: managed::ManagedDb,
    /// Webapps installed from the catalog (dragged to the grid). Catalog
    /// entries not in this set stay in the Install section; members show on
    /// the grid. Generator of `waverunner-webapps.nix`.
    managed_webapps: managed_webapps::ManagedWebapps,
    /// Catalog slugs marked as storefront recommendations (`*` in
    /// webapps.list) — shown in the Install section on an empty query; the
    /// rest only appear when searched.
    webapp_recommended: std::collections::HashSet<String>,
    /// Ids of the currently-indexed apps that are removable — the apps
    /// whose attr is in [`Self::managed`], recomputed whenever apps or
    /// the managed list change. Only these offer the Install section as
    /// an uninstall drop target.
    removable_ids: HashSet<String>,
    /// Desktop ids of every installed app, refreshed on rescan — matched
    /// against a package's `.desktop` stems / attr to drop it from the
    /// Install list once it's installed.
    installed_app_ids: HashSet<String>,
    /// Home-tree file index the search ranks against (fresh per rescan).
    file_index: Vec<apps::FileEntry>,
    /// When each file was opened last (the system's record, and what the
    /// box opened since): ranks file search (`file_search.rs`).
    file_opened: file_search::Opened,
    /// File search's matcher, made once.
    file_ranker: file_search::Ranker,
    /// The owner's watched folders (`file_search::watched_dirs`), and a
    /// reading of their tops asked for.
    file_watched: Vec<std::path::PathBuf>,
    /// When the papers' text was last brought up to date (`file_inside`).
    inside_read: Option<Instant>,
    file_fresh_pending: bool,
    file_fresh_again: bool,
    /// Persistent app groups ("boxes") shown in the Apps grid.
    groups: groups::GroupDb,
    /// Group the Apps section is navigated into (index into `groups`).
    app_group: Option<usize>,
    /// Group whose dock-folder stack popover is open (index into `groups`).
    dock_stack: Option<usize>,
    /// A pinned directory whose content stack is open above the dock.
    dir_stack: Option<boxes::DirStack>,
    /// The open card is the control panel: sections and search are
    /// cleared away (see `panel.rs`). Set as the card opens from the gear,
    /// cleared by any other open — so it holds through the close animation
    /// and the card sinks empty.
    control_panel: bool,
    /// The open in flight was asked for by the gear (read once, as the card
    /// crosses into Open).
    control_panel_opening: bool,
    /// The control panel's field: its pills, layers and open setting.
    panel: panel::Panel,
    /// The control panel's settings worker, started at the first read.
    controls: Option<controls::ControlsHandle>,
    /// The module whose Apply is on its way through the rebuild.
    module_job: Option<modules::ModuleJob>,
    /// The quick controls' box (Super+H): one setting, mid-screen.
    quick: panel::Panel,
    /// The field not on show: the card shows one field at a time — the
    /// settings or the MODULES — and `panel_switch` trades them.
    panel_parked: panel::Panel,
    /// The settings <-> modules swap's progress (1: none under way).
    panel_swap_t: f32,
    /// Apps ↔ settings, eased: 0 = the apps grid, 1 = the panel. Only the
    /// swap inside an open card animates; a card opening straight into
    /// either view starts there.
    panel_mix: f32,
    /// The same push for an Install app's page (`pkg_page.rs`): 0 the
    /// results, 1 the page.
    page_mix: f32,
    /// The panel should start afresh once it is out of sight (see
    /// `panel::Panel::reset`).
    panel_reset_due: bool,
    /// A resolution being tried from the control panel: on the screen, not
    /// saved, going back by itself unless kept (see `display.rs`).
    display_pending: Option<display::Pending>,
    /// A rig's power source for the screens' rates (`refresh.rs`).
    refresh_forced: Option<bool>,
    /// A screen's turn being tried (the Monitors page).
    monitors_turn: Option<monitors_page::TurnTrial>,
    /// The desk each screen showed as it began to mirror another (its
    /// connector, the workspace): shown again when it has its own picture
    /// back (the Monitors page's Mirror).
    monitors_mirror_desks: Vec<(String, i64)>,
    /// THE DESKS THE SCREENS SHOWED, newest last (connector, workspace), from
    /// the compositor's news (`focusedmon`, `workspace`): when a screen comes
    /// back (plugged in again, a lid opened) each screen shows again the
    /// newest of its own desks it showed (`App::monitors_desks_settle`).
    screen_desks: Vec<(String, i64)>,
    /// Each screen's name on it for a few seconds (`identify.rs`).
    identify: identify::Identify,
    /// Whether the Monitors page was open at the last look (it names the
    /// screens on them as it opens).
    monitors_page_was_open: bool,
    /// The pointer to put back once a change of scale has landed.
    display_pointer: Option<display::PointerFix>,
    /// What a change of scale is dissolved with, the dissolve in flight, and
    /// how many there have been (see `transition.rs`).
    veil: transition::Veil,
    dissolve: Option<transition::Dissolve>,
    dissolve_runs: u64,
    /// The room the Controls row has under Files right now, eased toward
    /// `controls_band_target` (see `content::layout`).
    controls_band: f32,
    /// How much of a second line Files have (0..1) — a search that left no
    /// app gives them the Apps' row (`content::files_take_apps_row`) —,
    /// eased with the trim.
    files_second: f32,
    /// The panel was entered from the open apps grid: the gear goes back to
    /// the apps instead of closing the card.
    control_panel_from_apps: bool,
    /// A setting or a module opened from the search's System row, up on the
    /// card: what had been typed. Folding it (Escape, a click beside its
    /// choices) goes back to that search (`panel_back_to_search`).
    panel_from_search: Option<String>,
    /// Whether the currently open box was opened *from the dock* (a dock
    /// folder or pinned directory), as opposed to a grid folder tile. Arms
    /// the dock hover-switch even when the box opened into the grid.
    box_from_dock: bool,
    /// In-box member reorder drag: the dragged member's entry index and the
    /// pointer position. The box stays open; drop reorders it (or, dragged
    /// out of the box, it converts to a pull-out into the grid).
    box_drag: Option<(usize, (f32, f32))>,
    /// Dwell timer for edge-paging while reordering in the box.
    box_drag_page_at: Option<Instant>,
    /// Which 3×3 page of the open box is the scroll target.
    box_page: usize,
    /// Horizontal page-scroll of the open box — the same [`pager::Pager`]
    /// the grid sections use (slide, wheel accumulation, page turns).
    box_pager: pager::Pager,
    /// Per-member animated display slots of the open box (entry index →
    /// display position, the box's make-room glide — the counterpart of
    /// `apps_slide`); pruned to the current members each frame.
    box_slide: Vec<(usize, f32)>,
    /// Group cells for the renderer: (transient entry index, member
    /// texture layers for the 2×2 mini preview). Rebuilt per refilter.
    group_minis: Vec<(usize, [Option<u32>; 4])>,
    /// Persistent Apps-grid order (install date + manual overrides).
    order: order::OrderDb,
    /// Packages dropped into the grid and installing in place. Rendered
    /// as grid tiles at their drop slots; finalized (or retried) when the
    /// install resolves.
    pending_installs: Vec<PendingInstall>,
    /// Webapps whose install progress ring is playing: already placed on the
    /// grid, this just drives the same ring for a fake ~4 s "build" so they
    /// land with the same feel as a package (see [`install::PendingWebapp`]).
    pending_webapps: Vec<crate::install::PendingWebapp>,
    /// Apps that finished installing while the launcher was closed: temp-
    /// pinned to the dock with a one-shot shine (never persisted, hidden from
    /// the grid) until opened and closed once (see [`install::InstallNotify`]).
    install_notify: Vec<crate::install::InstallNotify>,
    /// When a notify-revealed dock should auto-hide again (it popped up just
    /// to say "your app is ready"). Cleared/ignored if the user engages.
    notify_dock_hide_at: Option<Instant>,
    /// Managed-install attrs fired via `start_managed_install` (dock-drop
    /// and startup recovery) that have no grid tile.  Resolved to dock
    /// pins in `resolve_pending_installs` once the app appears in the index.
    managed_install_attrs: Vec<String>,
    /// App ids present at the last app rescan — diffed against the next
    /// scan so a pending install can resolve to the app that *newly
    /// appeared*, even when its desktop id differs from the attr and the
    /// package index carried no desktop hints (e.g. `chromium`).
    known_app_ids: HashSet<String>,
    /// How many times the main renderer has failed to initialise. Drives the
    /// retry backoff and makes sure the user is told exactly once (F8).
    renderer_fails: u32,
    /// Whether a renderer retry is already queued.
    renderer_retry_pending: bool,
    /// Whether the F13 startup reconcile has been decided this lifetime —
    /// set when any startup path arms an apply (restored installs, the
    /// timestamp check) or when the first-scan drift sweep runs. At most
    /// one reconcile apply per daemon start, so a genuinely broken package
    /// can never loop rebuilds.
    reconciled: bool,
    /// Ids of the synthetic CLI-tool tiles in the current scan
    /// ([`apps::LoadedApps::cli_ids`]). Excluded when matching a pending
    /// install to its real app so a wrapped package never resolves to its
    /// own placeholder tile.
    cli_ids: HashSet<String>,
    /// Uninstalls in flight: app desktop id → the managed attr being
    /// removed. The cache entry and dock pin are dropped only once the
    /// rebuild succeeds ([`nix::Event::Done`]); on failure they stay, so the
    /// cache never diverges from the package list. Also the authoritative
    /// install-vs-uninstall discriminator for `Done`.
    uninstalling: HashMap<String, String>,
    /// An app that just resolved from a pending install: it gets a
    /// launch-style bounce as it lands in the grid (set during rescan,
    /// consumed once its cell index is known).
    just_installed: Option<String>,
    /// When the pointer settled onto the current dock icon — the name
    /// tooltip appears once this passes [`DOCK_TOOLTIP_DELAY`]. `None`
    /// when the pointer isn't on a dock icon.
    dock_hover_since: Option<Instant>,
    /// A dock name has shown since the pointer came onto the dock: the
    /// others show without the dwell until it leaves.
    dock_names_warm: bool,
    /// Window memory: where each app's window reopens (`window_memory.rs`).
    window_memory: window_memory::WindowMemory,
    /// FAST LAUNCH: the Super+Alt+Space bubble (`fast_launch.rs`).
    fast: fast_launch::FastLaunch,
    /// Recycle-bin reaction, eased 0→1 while an app (or box) is being
    /// dragged: the bin tile reddens and its lid opens, inviting a drop.
    /// Eased back to 0 (lid shuts, red fades) when the drag ends.
    trash_react: f32,
    /// Recycle-bin hover, eased 0→1 while a dragged icon is over the bin as a
    /// drop target: the bin swells to acknowledge the drop it would accept.
    trash_hover: f32,
    /// Golem Files' launcher under the pointer: its folders out (`files_icon`).
    files_hover: files_icon::Hover,
    /// The control panel's gears under the pointer (`gears_icon`).
    gears_spin: gears_icon::Spin,
    /// Seam's compass: its needle swings under the pointer, a click turns
    /// it round (`compass_icon`).
    compass: compass_icon::Motion,
    /// WhatsApp's mark: a hover shakes its phone and turns its plate, a
    /// click turns both round (`whatsapp_icon`).
    whatsapp: whatsapp_icon::Motion,
    /// YouTube's mark: a hover runs a seek bar and turns the play, a click
    /// swells a pause away (`youtube_icon`).
    youtube: youtube_icon::Motion,
    /// YouTube Music's mark: the play swallows its ring on a hover and spits
    /// it out on a click (`ytmusic_icon`).
    ytmusic: ytmusic_icon::Motion,
    /// Discord's mark: Clyde tips and winks on a hover, drops, wide-eyed, and
    /// blinks on a click (`discord_icon`).
    discord: discord_icon::Motion,
    /// Spotify's mark: its lines swing round an axis below the disc on a
    /// hover, press down and jump apart on a click (`spotify_icon`).
    spotify: spotify_icon::Motion,
    /// Google's mark: its bar sweeps the G away and back on a hover, the G
    /// spins four times on a click (`google_icon`).
    google: google_icon::Motion,
    /// Chrome's mark as an iris: it opens under the pointer, shuts and
    /// reopens on a click (`chrome_icon`).
    chrome: chrome_icon::Motion,
    /// QUICK LOOK: Space on a thing in a file window (`quicklook`).
    peek: quicklook::QuickLook,
    /// The apps button: its pages under the pointer, its squares down while
    /// the grid is open (`apps_icon`).
    apps_motion: apps_icon::AppsMotion,
    /// The dock bin's states, fed from the whole shell (`bin_motion`).
    bin_motion: bin_motion::BinMotion,
    /// Drag-to-reorder: the make-room gap's display slot (`None` = no
    /// grid drag in flight).
    reorder_slot: Option<usize>,
    /// Dwell timer for edge-paging the Apps grid while a drag hovers its
    /// left/right edge — carries the dragged icon to another page (same
    /// feel as the open-box drag paging).
    grid_drag_page_at: Option<Instant>,
    /// Per-cell animated display indices for the Apps grid (the
    /// make-room glide); identity when nothing is in flight.
    apps_slide: Vec<f32>,
    /// Display slot of each visible Apps item (parallel to
    /// `search.visible[SECTION_APPS]`): `page * cap + within`. Within a
    /// page slots are dense from the page start; gaps only exist at page
    /// tails (Launchpad model). Identity while searching.
    apps_slots: Vec<usize>,
    /// Display page → storage page (index into `order.pages()`); pages
    /// whose members are all hidden are skipped on screen.
    apps_page_map: Vec<usize>,
    /// Cells per Apps page (cols × rows) as of the last refilter.
    apps_cap: usize,
    /// One past the last occupied display slot (0 = empty grid) — the
    /// Apps page count is derived from this, not the item count, so
    /// tail gaps still count toward their page.
    apps_span: usize,
    /// The id of an app just dropped by a drag: on the next refilter it
    /// starts at rest in its chosen cell instead of carrying its old
    /// animated position, so the icon lands where it was dropped rather
    /// than gliding there from its origin. One-shot (cleared on use).
    just_dropped: Option<String>,
    /// Grabbing an icon out of the Install section holds the Apps grid and
    /// Files in their resting layout even while a query is live, so the
    /// full grid is on screen to drop the new icon onto the exact slot you
    /// want. Set when a drag starts from Install, cleared when the user
    /// next edits the query (i.e. resumes searching).
    install_drag_reset: bool,
    /// Whether the previous refilter rendered the grid in its resting
    /// layout (see `grid_resting`) — a flip resets the Apps page like
    /// entering/leaving a search does.
    prev_resting_grid: bool,
    /// Animated displacement per dock slot, in slot units (the dock's
    /// make-room glide during drags).
    dock_slide: Vec<f32>,
    /// Magnification sleeps until this instant after a drop (the
    /// placement must be still; the magnify wave returns a beat later).
    mag_sleep: Option<Instant>,
    /// Magnification amplitude envelope (0 = off, 1 = full): fades out
    /// around drags/drops and fades back in — never pops.
    mag_amount: f32,
    /// Group-open transition: raw progress (0..1), its target, and the
    /// surface point the group expands from (the clicked tile).
    group_anim: f32,
    group_anim_target: f32,
    group_origin: Option<(f32, f32)>,
    /// The Apps grid's top when a grid tile's box opened: the grid's rows
    /// hang from it, and it moves as the card grows to hold the box — the
    /// tile, and so the box's origin, with it (`box_origin`).
    group_origin_vp_y: Option<f32>,
    /// Members (entry indices) of a box that's animating closed after a
    /// member was dragged out: the box keeps shrinking (via `group_anim`
    /// toward 0) over the live grid even though `app_group` is already
    /// cleared. Cleared when the shrink lands.
    closing_members: Option<Vec<usize>>,
    /// Icons that arrived before the renderer existed.
    pending_icons: Option<Vec<Vec<u8>>>,
    /// Thumbnails that landed and are not yet in their layers: taken a few
    /// per turn (see `App::thumb_inbox_drain`), and whether a turn is booked.
    thumb_inbox: std::collections::VecDeque<(String, Vec<u8>)>,
    thumb_inbox_timer: bool,
    /// Fingerprint of the last consumed [`apps::LoadedApps`], to skip the
    /// full rebuild + icon re-upload when a rescan reproduces the same index.
    apps_fingerprint: Option<u64>,
    /// The Brain's latest whole context snapshot (None until first light).
    /// Surfaces read it instead of sensing for themselves whenever its
    /// health says the relevant layer is alive (see `brain.rs`).
    brain: Option<options_engine::ContextState>,
    /// The Brain's newest snapshot of this turn, folded once the turn's
    /// messages are all in (`brain_inbox_arm`; LC-8).
    brain_inbox: brain::Latest<options_engine::ContextState>,
    /// The Mind's latest ranked options — the source of the dynamic OPTION
    /// pills (context-aware controls) on the topbar. Empty until first light.
    options: options_engine::OptionSet,
    /// Signature (id+title of the actionable offers) of the last options set we
    /// laid out, so a Mind republish that doesn't change the visible controls
    /// doesn't churn the pill layout.
    options_sig: Vec<(String, String)>,
    /// Which module the current-task pill is wearing right now — the DRAWN
    /// state, reconciled with what is wanted by `App::sync_module` (the sunset
    /// question, the empty room; see `options.rs`, [`options::Module`]). `None`
    /// is the ordinary bar: the pill shows the task.
    ///
    /// One field rather than a flag per module, because the pill is one object
    /// and can only wear one sentence (`UXRules.md` §5).
    module_shown: Option<options::Module>,
    /// A module forced onto the pill for demos and screenshots (the
    /// `debug-sunset` ctl verb), as if the Mind had offered it.
    ///
    /// Not a nicety: the topbar is pointer-only on this compositor, and a module
    /// is conditional on the world (the sun has to be down), so without a force
    /// the only way to look at one is to wait for it.
    module_debug: Option<options::Module>,
    /// The settings gear's hover child: CPU/RAM/DISK/BATTERY sliding out from
    /// behind it, the clipboard peek mirrored (see `stats.rs`).
    stats: stats::StatsState,
    /// The gear's moments and live pills (`moments.rs`).
    moments: moments::Moments,
    /// The gear box's pages with content (Wi-Fi, Bluetooth) — see `gear.rs`.
    gear: gear::GearState,
    /// The gear page the CONTROL PANEL hosts as its open setting (Wi-Fi,
    /// Bluetooth, the machine's pages): the engine answers for it instead of
    /// the box (`gear_page`); `None` = the box's own.
    gear_host: Option<gear::PageKind>,
    /// Whether the user already resolved the sunset offer (clicked [turn on] /
    /// dismissed), so it stays down until the Mind withdraws and re-offers it.
    sunset_acted: bool,
    /// The user called this offer back from its notification record
    /// (`action_track.rs`), so the prompt stands even though the Mind has
    /// withdrawn the offer. Cleared by the answer, like the rest.
    sunset_recalled: bool,
    /// The sunset settings box (the gear expands the module downward into a
    /// panel, like the notif/clipboard boxes): whether it's open (intent) and
    /// its eased open progress 0 (pill) → 1 (full box), plus the frame loop's
    /// dt clock and pending guard. `sunset_auto` is the panel's stub toggle.
    module_box_open: bool,
    module_box_e: f32,
    module_box_last: Option<Instant>,
    module_box_frame_pending: bool,
    sunset_auto: bool,
    /// Golem's own settings — what the gear's pages set (see `settings.rs`).
    settings: settings::Settings,
    /// The arrangement the Apps grid shows (the Launcher page's Arrange
    /// apps; a drag in a sorted grid turns it to By hand).
    arrange_shown: launcher_prefs::Arrange,
    /// Offers Golem made and the user answered, keyed by the timestamp of the
    /// notification card that records each one. See `action_track.rs`: the card
    /// is the visible half, this is the memory behind it (what was offered, the
    /// answer, and the action to run again on a click).
    action_tracks: std::collections::HashMap<u64, crate::action_track::ActionTrack>,
    /// What the screen should look like — the eye-protection temperature
    /// today, colour filters later. Persisted and re-asserted, so the panel can
    /// mark its active preset and the look survives a dropped CTM or a reboot.
    /// See `screen.rs`; nothing outside it may set a screen effect.
    screen: crate::screen::ScreenState,
    /// How far the cava pill's children are revealed, 0…1. Eased on the shared
    /// `MORPH_RATE` (§3) — the cluster declares no tempo of its own.
    cava_reveal: f32,
    /// Wall clock of the last reveal advance, for a dt-based ease.
    cava_tick: Option<std::time::Instant>,
    /// Seconds into the marquee cycle for an over-long track name. Reset to
    /// zero whenever the title changes, so a new song is read from its start.
    cava_scroll: f32,
    /// The title being retired while a new one arrives, and its width — kept so
    /// a track change can be a crossfade rather than a substitution.
    cava_prev_text: String,
    cava_prev_w: f32,
    /// What we assume playback is doing until the bus catches up.
    ///
    /// MPRIS is polled at 1 Hz, so pressing play meant staring at a pause glyph
    /// for up to a second while the pill waited to be told what the user had
    /// just done (Max, 2026-09-12: "it should not take time"). The click knows
    /// the answer; the poll only confirms it.
    ///
    /// Carries a deadline so a command that silently failed cannot leave the
    /// bar asserting something untrue forever — the whole point of the honesty
    /// clause is that the surface says only true things, and an optimistic
    /// state is a loan against that, not an exemption from it.
    cava_assume: Option<(bool, std::time::Instant)>,
    /// Accumulated scroll over the cava cluster, per axis: vertical drives the
    /// volume, horizontal skips tracks. Reset when the direction reverses.
    cava_scroll_accum_v: f32,
    cava_scroll_accum_h: f32,
    /// The level a scroll just asked for, shown until the sink is polled.
    cava_vol_assume: Option<(u32, std::time::Instant)>,
    /// The playing box is open: every source, one row each.
    play_box_open: bool,
    /// Its opening, 0…1.
    play_box_e: f32,
    /// The output under the pointer in its "Sound plays through" list.
    play_out_hover: Option<usize>,
    /// `art_url` → the cover's layer in the bar's icon array (`options_icons`).
    play_art_slot: std::collections::HashMap<String, u32>,
    /// Art already asked for, so a url is decoded once rather than once per
    /// frame while the loader is still working.
    play_art_pending: std::collections::HashSet<String>,
    /// The off-loop cover decoder.
    play_art: Option<play_art::PlayArt>,
    /// The last player seen actually playing. Keeps the cluster's subject from
    /// wandering the moment you pause — see `cava_player`'s scoring.
    cava_last_player: Option<String>,
    /// Players that publish MPRIS and then ignore it, learned by watching a
    /// command fail. Firefox is the known member: it advertises
    /// `CanControl: true`, accepts `PlayPause` without error, and keeps
    /// playing. Once a player is in here the cluster stops asking politely and
    /// sends a keystroke to its window instead.
    ///
    /// Learned rather than hard-coded, because "which players lie" is a fact
    /// about the machine in front of us and changes with every browser update —
    /// a list in the source would be wrong somewhere the day it was written.
    cava_mpris_dead: std::collections::HashSet<String>,
    /// How far the output pill has opened from its circle, 0…1.
    ///
    /// At rest it is a glyph in a circle — which device the sound goes to is
    /// worth a symbol, not a sentence, until you ask. Hovering it metamorphoses
    /// the circle into a pill carrying the device's name, the same move the
    /// clock makes becoming the date.
    cava_out_t: f32,
    /// The swap's progress, 1 → 0. The old words fade out over the first half,
    /// the new ones in over the second, while the pill's width eases across the
    /// whole thing — so a song change is one movement instead of a snap.
    cava_swap: f32,
    /// A reveal frame is already queued — the 8 ms chain, same shape as the
    /// clipboard's. The reveal used to ride the spectrum stream, which sounded
    /// elegant and was wrong: `pw-record` delivers on its latency (100 ms by
    /// default), so the ease advanced in 100 ms steps and closed 73% of the
    /// remaining distance each one. That is a jump wearing an animation's name.
    cava_frame_pending: bool,
    /// The exact strings the measured widths belong to, so a track change can
    /// be noticed and re-measured. Without this the pill keeps the width of the
    /// PREVIOUS song and the text runs out of it.
    cava_now_measured: String,
    cava_out_measured: String,
    cava_vol_measured: String,
    cava_time_measured: String,
    /// Measured widths of the two text children (see `measure_options_text`).
    cava_now_w: f32,
    cava_out_w: f32,
    cava_vol_w: f32,
    cava_time_w: f32,
    /// The door to the Mind for the arrangement axis (`ShellState`): normal
    /// tile / stage / overview, an empty workspace, how many screens. Pushed
    /// whenever one of those changes — see [`App::sync_shell_state`].
    shell_tx: tokio::sync::watch::Sender<options_engine::ShellState>,
    /// The last arrangement actually sent, so a no-op change costs nothing.
    shell_sent: options_engine::ShellState,
    /// The compositor overview (waveview) is open: every waverunner surface
    /// stays concealed and reveals are ignored until it closes.
    overview_active: bool,
    /// Why a moving wallpaper is held still, one bit a reason
    /// (`controls::HOLD_*`): it plays only while there is none.
    wallpaper_held: u8,
    /// Battery OPTION (see `battery.rs`): the alarm ladder state, the beat
    /// animation epoch + frame latch, the suspend arm, the post-wake
    /// awareness window, and the wake detector's last-snapshot stamp.
    battery_alarm: battery::BatteryAlarm,
    battery_suspend_armed: bool,
    /// While the countdown before a hibernate runs: when it ends
    /// (`battery::WARN_SECS`; the gear's warning sign meanwhile).
    battery_aware_until: Option<Instant>,
    /// Each countdown's number: a tick of an older one drops itself.
    battery_count_gen: u64,
    /// Whether the lock screen was up at the last look (an unlock during the
    /// countdown gives the person the whole countdown again).
    battery_lock_was: bool,
    /// The last snapshot was plugged in but not carried: the charger does not
    /// keep up (the notice and the lock's words say so).
    battery_weak: bool,
    /// When (awake) the 5 % hibernate was asked for in this run down.
    battery_hibernate_asked: Option<Instant>,
    /// The last snapshot's (monotonic, boot) clocks — their difference is
    /// time asleep (`battery::slept_between`).
    battery_last_snapshot: Option<(Instant, Duration)>,
    /// When the daemon started — the auto-sleep boot grace runs from here.
    battery_started: Instant,
    /// Consecutive snapshots in the sleep band — one flaky ACPI read must
    /// not sleep the machine (see `battery::SLEEP_STREAK`).
    battery_sleep_streak: u8,
    /// Item currently under the pointer.
    hover: Option<Hit>,
    /// Pointer position in surface coordinates, while inside.
    pointer_pos: Option<(f32, f32)>,
    /// Tracks whether the pointer was inside the card last motion event,
    /// so we can fire a ripple on edge-crossing.
    pointer_inside_card: bool,
    /// Grid scrolling / paging state.
    scroll: ScrollState,
    /// Press-and-drag gesture state.
    gesture: GestureState,
    /// Search box and query state.
    search: SearchState,
    /// Handle to the background indexer thread.
    indexer: apps::Indexer,
    /// Persistent launch-frequency database; drives sort order.
    usage: usage::UsageDb,
    /// Pinned app IDs in user-defined dock order.
    pins: pins::PinDb,
    /// Dock display order: maps slot index → entry index. Rebuilt
    /// whenever entries are loaded or pins change.
    dock_order: Vec<usize>,
    /// How many trailing `dock_order` entries are minimized-window tiles
    /// (`min:<addr>`). Set alongside `dock_order` by `recompute_dock_order`;
    /// handed to `content::layout`, which widens the dock to fit this zone
    /// instead of clamping it off. Zero while the launcher is open (the
    /// tiles hide then — `minimized_entries`).
    dock_min_count: usize,
    /// How many of `dock_order`'s first entries are the user's own pins: the
    /// fixed trio (`apps::DOCK_FIXED`) follows them, then the divider and the
    /// running / minimized zone. Drops onto the dock land within the pins.
    dock_user_pins: usize,
    /// The overflowing pins' window: its offset in slots (eased) and where
    /// it is heading — the far end while the pointer is on the overflow
    /// tile, a side-scroll's mark, home (0) once the pointer leaves the dock.
    dock_pin_off: f32,
    dock_pin_target: f32,
    /// When the dock was last side-scrolled: the window snaps to whole
    /// slots once the scroll rests.
    dock_hscroll_at: Option<Instant>,
    /// Running apps (macOS dock model): entry index → its live window
    /// addresses, most-recently-used first. Presence ⇒ the app is
    /// running (shows the indicator dot; a click activates instead of
    /// launching). Rebuilt from Hyprland on window open/close.
    running: HashMap<usize, Vec<String>>,
    /// Which of those windows are minimized (parked on the plugin's
    /// `special:minimized`): a dock click restores rather than focuses them.
    parked_windows: HashSet<String>,
    /// Whether the minimized windows already parked when this daemon started
    /// have been given their tiles back (`adopt_minimized`, once).
    min_adopted: bool,
    /// Dock slot at which the running-but-unpinned zone begins (the
    /// divider position), or `None` when no such apps are shown. Slots
    /// `[divider..]` are ephemeral running apps that vanish on quit.
    dock_divider: Option<usize>,
    /// Minimized windows shown as dock tiles (macOS minimize-to-dock, fed
    /// by the waveview plugin over `min-add`/`min-del`). Kept in minimize
    /// order, oldest first — the dock appends the newest at the end of the
    /// ephemeral zone. See `minimized.rs`.
    minimized: Vec<minimized::MinimizedWin>,
    /// When the last rescan was requested, for the reveal cooldown.
    last_rescan: Instant,
    /// A launch bounce in flight: (entry index, start time).
    bounce: Option<(usize, Instant)>,
    /// The whole dock's bounce in flight, since when (`dock_bounce`).
    dock_hop: Option<Instant>,
    /// Which entries have placeholder tiles (no resolved icon).
    placeholders: Vec<bool>,
    /// Intellihide: no window currently overlaps the dock zone, so the
    /// dock parks visible instead of auto-hiding.
    zone_free: bool,

    exit: bool,
}

/// Readiness of the nixpkgs package index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PkgIndexState {
    /// The nix thread is still loading or dumping the index.
    Loading,
    /// The index is searchable (rank queries get answers).
    Ready,
    /// No cache and the dump failed; package search is unavailable.
    Failed,
}

/// Grid scrolling and paging state.
#[derive(Default)]
struct ScrollState {
    /// Accumulated vertical scroll over the dock, for the expand gesture.
    accum: f64,
    /// Set when a scroll gesture triggers Expand. Events within
    /// EXPAND_BLEED_COOLDOWN are eaten so the gesture doesn't bleed
    /// through and advance a page. Cleared immediately by AxisStop so
    /// keyboard Toggle has zero cooldown.
    open_at: Option<Instant>,
    /// Per-section paging state — every popup section scrolls
    /// independently (the open box carries its own [`pager::Pager`]).
    per: [pager::Pager; content::N_SECTIONS],
}

impl ScrollState {
    /// Reset every section to page 0 and clear paging accumulators.
    fn reset_sections(&mut self) {
        self.per = Default::default();
    }
}

/// Press-and-drag gesture state.
#[derive(Default)]
struct GestureState {
    /// Item a left-button press started on; release on the same item
    /// activates it.
    pressed: Option<Hit>,
    /// Surface position where the current button press started; used to
    /// detect when a press-move crosses the drag threshold.
    press_pos: Option<(f32, f32)>,
    /// Active drag-and-drop, if any.
    dragging: Option<DragState>,
    /// The serial of the last left-button press: a Wayland drag of ours
    /// starts on it (a file carried out of the box, `box_file_lift`).
    press_serial: u32,
}

/// Search box and query state.
struct SearchState {
    /// Live query (empty = unfiltered).
    query: String,
    /// Fuzzy matcher (heap-heavy, allocated once per daemon).
    matcher: Searcher,
    /// Indices into `entries` shown per section, ranked by the query
    /// (every entry in order when the query is empty). Apps land in the
    /// Apps section, home folders in Files; Install is empty for now.
    visible: [Vec<usize>; content::N_SECTIONS],
    /// Auto-selected position (best match while searching) as a flat
    /// index across the sections in order; Enter launches it.
    selected: Option<usize>,
    /// Whether the search box is expanded (vs. compact circle button).
    open: bool,
    /// Animated expansion of the search widget: 0.0 = button, 1.0 = pill.
    expand: f32,
    /// Eased pointer hover on the compact pill (0..1), the settings pills'
    /// own settle-and-lift.
    lift: f32,
    /// The control panel's settings matching the query (the Controls row
    /// under Files), with each label's shaped width at the pill font.
    controls: Vec<(&'static str, f32)>,
    /// Eased pointer hover per control pill, as `lift`.
    control_lift: Vec<f32>,
    /// Which of `controls` are MODULES (they open the module), not settings.
    control_modules: Vec<bool>,
    /// The lone app's pills beside it (`app_actions.rs`).
    actions: app_actions::Actions,
    /// The web's recents read lately, by app (`web_actions.rs`).
    web: web_actions::Recents,
    /// The recent Quick Look shows (its address or path), opened by Enter.
    peeked: Option<String>,
    /// A press on the box went to Quick Look: its release goes there too.
    peek_press: bool,
    /// A found file Shift took to its row (`app_actions::add_file_row`).
    focus_file: Option<app_actions::FocusFile>,
    /// An app of the Install section that took the box (`pkg_page.rs`).
    page: Option<pkg_page::Page>,
    /// The query whose Install "More" is open (`install::pkg_more_open`): it
    /// closes with any other query, and with the box.
    pkg_more_for: Option<String>,
    /// Where the "More" plate stood (flat), as it opened: the selection's.
    more_at: Option<usize>,
    /// The apps that open a file, by its path, as asked last (`file_openers`).
    openers: HashMap<String, Vec<String>>,
    /// What the owner picked from a lone app's recents (`web_actions::rank`).
    picks: usage::UsageDb,
    /// The recents' pager (the wheel over them turns their pages).
    recent_pager: pager::Pager,
    /// The app Shift took to its row (its id), the name Shift wrote in the
    /// search for it, and what was typed before (`app_actions::box_shift`).
    focus: Option<(String, String, String)>,
    /// The app Shift wrote the name of, when it can search (its id and the
    /// name as written): what is typed after it searches in it, even what
    /// begins another app's name (`app_actions::add_action_cells`).
    shifted: Option<(String, String)>,
    /// Shift is down with no other key since: let go, it is a tap.
    shift_tap: bool,
    /// The keys had the selection last (they moved it, or typing put it on
    /// the best match), not the pointer: it is drawn as theirs, and Shift
    /// takes the app it is on rather than the one under the pointer
    /// (`App::pointer_takes_selection`).
    keyed: bool,
    /// The selection was CHOSEN — the arrows or the pointer put it there —,
    /// not the best match typing landed on: Space shows a chosen file big
    /// (Quick Look), and types a space on a found one.
    chosen: bool,
    /// THE DEEP FILE SEARCH ("/", `deep_search.rs`), while it is up, and
    /// how much each of its tabs was used (`deep-tabs.json`).
    deep: Option<deep_search::Deep>,
    tab_uses: usage::UsageDb,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            query: String::new(),
            matcher: Searcher::new(),
            visible: Default::default(),
            selected: None,
            open: false,
            expand: 0.0,
            lift: 0.0,
            controls: Vec::new(),
            control_lift: Vec::new(),
            control_modules: Vec::new(),
            actions: Default::default(),
            web: web_actions::Recents { forgot: web_actions::Forgot::load(), ..Default::default() },
            peeked: None,
            peek_press: false,
            focus_file: None,
            page: None,
            pkg_more_for: None,
            more_at: None,
            openers: HashMap::new(),
            picks: usage::UsageDb::load_named("recents-use.json"),
            recent_pager: Default::default(),
            focus: None,
            shifted: None,
            shift_tap: false,
            keyed: false,
            chosen: false,
            deep: None,
            tab_uses: usage::UsageDb::load_named("deep-tabs.json"),
        }
    }
}

/// State of an in-progress drag-and-drop gesture.
struct DragState {
    /// Which entry is being moved (index into `App::entries`).
    entry_idx: usize,
    /// True when the drag started from a dock slot; releasing outside
    /// the dock zone then unpins the entry.
    from_dock: bool,
    /// Current pointer position in surface coordinates.
    pos: (f32, f32),
}

/// The box a click would open. Resolved from a [`content::Hit`] while a
/// box is already open, so a click on a *different* folder switches
/// straight to it (close + open in one click) while a click on the open
/// box's own icon toggles it shut.
enum BoxTarget {
    /// A group folder, by group index (grid cell or dock folder icon).
    Group(usize),
    /// A pinned directory's content stack, by the dock entry's id.
    Dir(String),
}

/// Which surface an activation came from — the two answer "it's already
/// running" differently, because they are different tools.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchFrom {
    /// The dock: a *switcher*. Clicking a running app goes to its window
    /// (macOS's dock model); a fresh instance is the right/middle-click.
    Dock,
    /// The box — the grid, the search results, a folder open inside the
    /// card: a *launcher*. It always opens a new one. Searching for an app
    /// and pressing Enter must never teleport you to a window you already
    /// had; that's what the dock is for.
    Box,
}

/// Accumulated scroll (in wl_pointer axis units; one wheel notch ≈ 15)
/// needed to trigger the dock-expand / popup-collapse gesture.
const SCROLL_THRESHOLD: f64 = 10.0;

/// How far (logical px) the OPTIONS bar overhangs the window's top edge while
/// colour-matched, to paint over the window's top border and kill the seam.
/// Kept minimal (just the ~1px border) so the colour is still sampled from the
/// window's toolbar just below it, not from content deeper down.
const OPTIONS_OVERHANG: u32 = 2;
/// Extra transparent height below the OPTIONS bar, reserved on the surface (not
/// the exclusive zone) to host the notification history dropdown — same
/// fixed-surface / animate-content discipline as the dock. Desktop layout is
/// untouched (Zero Layout Shift); the area is click-through until expanded.
pub(crate) const OPTIONS_DROPDOWN_H: u32 = 480;

/// After the box closes, the dock rests this long before it hides — a
/// brief beat parked as a dock instead of vanishing straight away.
const DOCK_REST_AFTER_CLOSE: Duration = Duration::from_millis(650);

/// Magnification blackout after a drop: the placement stays perfectly
/// still for this long before the magnify wave may return.
const MAG_SLEEP_AFTER_DROP: Duration = Duration::from_secs(1);

/// How long scroll events are eaten after a scroll gesture expands the
/// dock: the events of that same gesture keep arriving in the Open state
/// and must not page the grid. Cleared early by AxisStop (finger lift).
const EXPAND_BLEED_COOLDOWN: Duration = Duration::from_millis(300);

/// Linux evdev code for the left mouse button.
pub(crate) const BTN_LEFT: u32 = 0x110;

/// Linux evdev code for the right mouse button.
pub(crate) const BTN_RIGHT: u32 = 0x111;

/// Tell the owner how a "Move to" from the desktop ended (a copy to a stick
/// or a send to a phone finishes after the menu is long gone). Through the
/// session's notification service; a failure to say it is only logged.
pub(crate) fn desktop_send_notify(body: &str) {
    desktop_send_notify_open(i18n::tr("Desktop"), "folder", body, None);
}

/// What an action's key starts with when clicking the notification is to
/// open a folder (the rest of the key is the folder): the card of a finished
/// photo import opens the folder the photos went to (`notif.rs::notif_open`).
pub(crate) const NOTIFY_OPEN: &str = "golem-open:";

/// The `golem-open:` keys this dock posted itself, newest last (64 kept). The
/// app name a notification carries is whatever its sender says: any app could
/// post one as "waverunner" with `golem-open:<a file of its choice>`, and the
/// owner's click opened that file with its default app (the night audit,
/// 2026-12-18, NOTIF-2). A FILE opens only from a key in here; a folder (it
/// opens in Golem Files, never runs anything) opens from any of ours.
static NOTIFY_OPEN_POSTED: std::sync::Mutex<std::collections::VecDeque<String>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

pub(crate) fn notify_open_posted(key: &str) {
    let mut posted = NOTIFY_OPEN_POSTED.lock().unwrap_or_else(|e| e.into_inner());
    if !posted.iter().any(|k| k == key) {
        posted.push_back(key.to_owned());
        while posted.len() > 64 {
            posted.pop_front();
        }
    }
}

pub(crate) fn notify_open_ours(key: &str) -> bool {
    NOTIFY_OPEN_POSTED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|k| k == key)
}

/// The same under a title of its own (a phone's name, for what was done
/// with that phone), with a folder that a click on the notification opens.
/// `icon` is a themed icon's name (`phone`: the one a phone has on the desktop).
/// `show` is the whole key of the action a click runs (`NOTIFY_OPEN…`).
pub(crate) fn desktop_send_notify_open(title: &str, icon: &str, body: &str, show: Option<&str>) {
    // (`WAVERUNNER_BUSCTL`: a rig's stand-in, as for the capture tool's.)
    let busctl = std::env::var_os("WAVERUNNER_BUSCTL").filter(|v| !v.is_empty()).unwrap_or_else(|| "busctl".into());
    let mut cmd = std::process::Command::new(busctl);
    cmd.args([
        "--user",
        "call",
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        "susssasa{sv}i",
        "waverunner",
        "0",
        icon,
        title,
        body,
    ]);
    // The actions (pairs of key and label), the hints (none), the stay.
    match show {
        Some(key) => {
            notify_open_posted(key);
            cmd.arg("2").arg(key).arg(i18n::tr("View"))
        }
        None => cmd.arg("0"),
    };
    let sent = cmd
        .args(["0", "6000"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if let Err(e) = sent {
        tracing::debug!("desktop: cannot notify ({e})");
    }
}

/// Linux evdev code for the middle mouse button — the Linux-native
/// "open a new instance" gesture (the dock is pointer-only, so a
/// keyboard modifier like macOS's Cmd can't be read at click time).
const BTN_MIDDLE: u32 = 0x112;

/// Minimum time between app-index rescans. Summoning the dock checks
/// freshness; mashing toggle does not scan repeatedly.
const RESCAN_COOLDOWN: Duration = Duration::from_secs(30);

/// Steady re-poll interval for the dock zone (two tiny local-socket
/// queries): float toggles/moves/resizes and the re-tiling they cause
/// emit no Hyprland event, so polling is the only reliable signal. The
/// render loop stays fully idle between polls.
const ZONE_POLL_INTERVAL: Duration = Duration::from_millis(800);
/// The same with nobody touching anything: what the poll is for — a float
/// moved or resized — takes a hand. A hand coming back looks at once
/// (`zone_poll_now`), and a screen that keeps changing keeps the first pace (the
/// colour-match rides this tick).
const ZONE_POLL_QUIET: Duration = Duration::from_secs(4);

/// Duration of the launch bounce (two decaying hops), after which the
/// card hides.
const BOUNCE_DURATION: Duration = Duration::from_millis(550);
/// Peak height of the launch bounce, in logical pixels.
const BOUNCE_HEIGHT: f32 = 18.0;
/// The whole dock's bounce: its length and first hop's height (the rebound
/// is smaller).
const DOCK_HOP_DURATION: Duration = Duration::from_millis(560);
const DOCK_HOP_HEIGHT: f32 = 14.0;
/// Hover dwell before a dock icon's name tooltip appears: THE STANDARD's
/// `delay-name` (D14; it was 750 ms).
const DOCK_TOOLTIP_DELAY: Duration = crate::tokens::DELAY_NAME;

impl App {
    /// Uniform size multiplier for the topbar OPTIONS surfaces (pills, and the
    /// notification / clipboard boxes) on small screens. Full size on panels at
    /// or above `OPTIONS_FULL_H` logical px, easing down to `OPTIONS_MIN_SCALE`
    /// on short ones so the boxes don't dominate a 1366x768 laptop. Applied
    /// uniformly (every dimension AND font) so text measurement and drawing
    /// stay consistent and the surface just shrinks proportionally.
    pub fn options_scale(&self) -> f32 {
        // (Times the owner's zoom: Ctrl +/− with the pointer on the bar.)
        options::pill_scale_for(self.output_logical_height()) * self.bar_zoom()
    }

    /// The topbar's LIVE bar height: the configured height at the small-screen
    /// scale. Every piece of bar geometry (pill band, hit tests, box anchors,
    /// the input region, the reserved exclusive zone, the colour-match rows)
    /// reads this one value, so the drawn bar, its input and its reservation
    /// can never disagree. Before the output size is known it equals the
    /// configured height (scale 1.0), matching the zone set at surface
    /// creation; [`Self::sync_options_zone`] re-reserves once outputs arrive.
    pub(crate) fn options_bar_h(&self) -> f32 {
        self.config.options.height as f32 * self.options_scale()
    }

    /// The topbar SURFACE's height at the live scale: the bar, the overhang,
    /// and the room under it for the boxes — which grows with the scale, as
    /// the boxes do (each is `BOX_DRAWER_H` times the scale). Fixed at the
    /// scale-1 height, the surface cut every box's bottom (its buttons, its
    /// corners) at any bar zoom over 1 (Max, 2026-11-26: "the boxes dont show
    /// entire"). Never less than that height: a small screen keeps it.
    pub(crate) fn options_surface_h(&self) -> u32 {
        options::surface_h_for(self.config.options.height, self.options_scale())
    }

    /// Re-apply the topbar's reserved (exclusive) zone at the live scale.
    ///
    /// The surface is created before outputs are enumerated, so the initial
    /// zone uses the configured full-size height; once the output's logical
    /// size is known (or changes — hotplug, resolution switch) the bar height
    /// shrinks by [`Self::options_scale`] and the reservation must follow, or
    /// a small screen keeps a full-size dead band above a smaller drawn bar.
    /// Idempotent: commits only when the rounded zone actually changes.
    pub(crate) fn sync_options_zone(&mut self) {
        if self.options_layer.is_none() {
            return;
        }
        let zone = self.options_bar_h().round() as i32;
        let tall = self.options_surface_h();
        if self.options_zone == Some((zone, tall)) {
            return;
        }
        if let Some(layer) = self.options_layer.as_ref() {
            layer.set_exclusive_zone(zone);
            // The surface grows with the scale, as every box on it does
            // (`options_surface_h`): resized only here, when the scale moved,
            // never while something animates.
            layer.set_size(0, tall);
            layer.commit();
        }
        let was_synced = self.options_zone.is_some();
        self.options_zone = Some((zone, tall));
        // A LIVE scale change (hotplug, resolution switch — not the initial
        // sync) invalidates the eased geometry of any open box: box_h and the
        // wrapped rows were seeded at the old scale, and a mis-scaled panel is
        // worse than a closed one. Collapse them — the next open re-seeds at
        // the live scale (every open path measures fresh).
        if was_synced {
            if self.clip.expanded {
                self.close_clip_box();
            }
            self.force_collapse_notif();
        }
        // The scale moved: pill text metrics and the notif rows were measured
        // at the old scale — re-measure and redraw at the new one. (All are
        // no-ops before the renderer exists; the first configure re-runs them.)
        self.measure_options_text();
        self.measure_notif();
        self.sync_options_input();
        self.draw_options();
    }

    /// Logical height of the output the shell lives on, if known: the output
    /// the shell's own surface maps to (from `wl_surface` enter) when we have
    /// it, else the first enumerated output (see
    /// [`options::preferred_output_height`] for the precedence contract).
    fn output_logical_height(&self) -> Option<f32> {
        let height_of = |o: &wl_output::WlOutput| {
            self.output_state
                .info(o)
                .and_then(|i| i.logical_size)
                .map(|(_, h)| h as f32)
        };
        let entered = self.shell_output.as_ref().and_then(height_of);
        let first = self
            .output_state
            .outputs()
            .next()
            .and_then(|o| height_of(&o));
        options::preferred_output_height(entered, first)
    }

    /// The output's logical width, for the full-width dock surface (its plate
    /// grows within this). Mirrors [`output_logical_height`].
    fn output_logical_width(&self) -> Option<f32> {
        let width_of = |o: &wl_output::WlOutput| {
            self.output_state
                .info(o)
                .and_then(|i| i.logical_size)
                .map(|(w, _)| w as f32)
        };
        self.shell_output
            .as_ref()
            .and_then(width_of)
            .or_else(|| self.output_state.outputs().next().and_then(|o| width_of(&o)))
    }

    /// The one surface whose output placement drives the shell's small-screen
    /// scale: the topbar when it exists (its exclusive zone is what must match
    /// the panel), else the dock (which still drives `icon_scale`).
    fn scale_owner_surface(&self) -> &wl_surface::WlSurface {
        self.options_layer
            .as_ref()
            .map_or_else(|| self.layer.wl_surface(), |l| l.wl_surface())
    }

    /// Current icon scale multiplier (driven by `icon_size`), fitted to the
    /// screen. ICON_SCALES are absolute multipliers of base sizes tuned for a
    /// large panel; on a short screen the upper levels overflow the display
    /// (1366x768 Acer, 2026-09-02). Rather than clamp each level to the ceiling
    /// — which collapses the top steps onto one value ("2, 3, 4 all the same")
    /// — distribute the four steps evenly from the smallest design scale up to
    /// the largest that still fits. On a large screen the cap == the design max,
    /// reproducing the original ladder exactly; on a small one every step stays
    /// distinct AND fits. Every extent and surface size derives from this one
    /// value, so the fit belongs here.
    pub fn icon_scale(&self) -> f32 {
        self.icon_scale_for(self.dock_screen_h(), self.icon_size)
    }

    /// [`Self::icon_scale`] at size `level` on a screen `screen_h` tall
    /// (logical px): the dock's on its screen, the desktop's on its own at
    /// the main screen's level.
    pub(crate) fn icon_scale_for(&self, screen_h: Option<f32>, level: usize) -> f32 {
        let levels = &content::ICON_SCALES;
        let level = level.min(levels.len() - 1);
        let requested = levels[level];
        let base_full = (self.config.window.height + self.config.window.bottom_margin) as f32;
        let Some(h) = screen_h else {
            return requested;
        };
        if base_full <= 0.0 {
            return requested;
        }
        let largest = levels[levels.len() - 1];
        let smallest = levels[0];
        // Largest scale whose fully-open card fits OPEN_FIT of the screen,
        // never above the design max, never below a legible floor.
        let cap = (h * content::OPEN_FIT / base_full)
            .min(largest)
            .max(content::OPEN_FIT_FLOOR);
        let lo = smallest.min(cap);
        let t = level as f32 / (levels.len() - 1) as f32;
        lo + (cap - lo) * t
    }

    /// Logical surface dimensions for the current icon_size.
    /// DRAG_MARGIN_X/TOP are fixed; only the card area scales.
    fn scaled_surface_size(&self) -> (u32, u32) {
        let s = self.icon_scale();
        // The dock surface is full output width so the plate can grow within
        // it; this width is only the fallback when the compositor's configure
        // hasn't arrived (it drives the real width via the left+right anchor).
        let w = self
            .dock_screen_w()
            .map(|w| w.round() as u32)
            .unwrap_or_else(|| {
                (self.config.window.width as f32 * s).round() as u32 + 2 * content::DRAG_MARGIN_X as u32
            });
        let h = ((self.config.window.height + self.config.window.bottom_margin) as f32 * s).round()
            as u32
            + content::MAGNIFY_HEADROOM as u32
            + content::DRAG_MARGIN_TOP as u32;
        // ...and never shorter than the screen (2026-10-13): what is drawn
        // mid-screen on this surface — fast launch, the quick controls and
        // the box a setting opens in, the wallpapers' nearly the whole
        // screen — needs it to reach the top. Everything else is laid out
        // from its bottom edge, so a taller surface moves nothing.
        let h = self.dock_screen_h().map_or(h, |screen| h.max(screen.round() as u32));
        (w, h)
    }

    /// UiState dock / full extents for the current icon_size.
    fn scaled_extents(&self) -> (f32, f32) {
        let s = self.icon_scale();
        // (Beside a side dock the box opens across: its width.)
        let full = if self.dock_side() == launcher_prefs::Side::Bottom {
            (self.config.window.height + self.config.window.bottom_margin) as f32 * s
        } else {
            content::side_open_w(&self.config, s) + self.config.window.bottom_margin as f32 * s
        };
        let dock =
            (self.config.window.input_bar_height + self.config.window.bottom_margin) as f32 * s;
        (dock, full)
    }

    /// Re-derive the surface size and animation extents from the CURRENT
    /// icon_scale. Needed in two situations: an icon_size change (user
    /// resize), and the output's logical size becoming known/changing. The
    /// second was missing: the slide's open extent was baked at startup from
    /// the pre-output scale, so on a small panel the card opened too TALL —
    /// dock row riding the stale card top, grid at the scaled content top,
    /// and a void between them on EVERY boot, self-healing only when a manual
    /// resize happened to run this refresh (the Acer, 2026-09-03: "a gap on
    /// top of the app grid ... goes away after resizing").
    fn refresh_scaled_geometry(&mut self) {
        let (dock_extent, full_extent) = self.scaled_extents();
        let (_, want_h) = self.scaled_surface_size();
        if (self.ui.full_extent() - full_extent).abs() < 0.5 && self.buffer_size.1 == want_h {
            return; // scale and height unchanged — don't churn the surface
        }
        self.ui.set_extents(dock_extent, full_extent);
        let (_, h) = self.scaled_surface_size();
        self.layer.set_size(0, h); // full width (compositor fills via left+right anchor)
        self.layer.wl_surface().commit();
        // (Drawn at the new size now: a surface as tall as before gets no
        // configure to draw it.)
        self.dirty = true;
        self.schedule_frame();
    }

    /// Resize the Wayland surface and update animation extents after an
    /// icon_size change, and keep it — for the screen the dock is on.
    fn apply_icon_size_change(&mut self) {
        self.resize_for_icon_size();
        self.keep_dock_size();
    }

    /// The surface and extents for the current icon_size, drawn now: a
    /// size whose surface stays as tall (the screen's height, on a tall
    /// screen always) gets no configure to draw it, and showed only at the
    /// next frame (Max, 2026-10-21, on the TV: "I press, and after it jumps").
    fn resize_for_icon_size(&mut self) {
        let (dock_extent, full_extent) = self.scaled_extents();
        self.ui.set_extents(dock_extent, full_extent);
        let (_, h) = self.scaled_surface_size();
        self.layer.set_size(0, h); // full width (compositor fills via left+right anchor)
        self.layer.wl_surface().commit();
        self.input_extent = None;
        self.sync_input_region();
        self.dirty = true;
        self.schedule_frame();
    }

    /// Entry point for IPC commands (called from ipc.rs) and for
    /// internally generated commands (Escape, focus loss, scroll).
    pub fn handle_command(&mut self, command: Command) {
        // GAME MODE's library has the screen: the dock's own ways in wait
        // (Super+F11 or Escape leave it first; `game_mode.rs`).
        if self.game_mode_up()
            && matches!(command, Command::Toggle | Command::Expand | Command::Show | Command::FastLaunch | Command::FastControls | Command::ControlPanel | Command::Modules(_) | Command::Terminal(_))
        {
            return;
        }
        // THE DOCK'S KEY CLOSES WHAT IS OPEN (Max, 2026-10-13: "la idea
        // sería que super cierre todo lo que esté abierto en nuestro shell
        // … cierro fastlaunch con super y aprieto de vuelta para abrir").
        // A tap of Super is `toggle`: with something of the shell's up that
        // cannot be up beside the dock's box, it only closes that; the next
        // tap opens the box. (The box itself, open, closes further down as
        // it always did.)
        if command == Command::Toggle && self.close_what_is_open() {
            return;
        }
        // OTHER MONITORS: called from another chosen screen, the dock is made
        // again there first, and this call runs once it is (`dock_screen.rs`).
        // (A stage owns its own screen only: a call from another screen
        // brings the dock there even while it sits on the stage's.)
        if !self.overview_active && !self.stage_on_focused_screen() && self.dock_follow(&command) {
            return;
        }
        // Calling the dock or a box closes FAST LAUNCH (Max, 2026-10-02).
        // A box takes the keyboard over itself, so the bubble lets go of it
        // without handing it back to a window first.
        if self.fast.open {
            match command {
                Command::Show => self.close_fast_launch(),
                Command::Toggle | Command::Expand | Command::ControlPanel | Command::Modules(_) => {
                    self.fast_yield_keyboard_to_box()
                }
                _ => {}
            }
        }
        // Debug/verification verbs force-open an OPTIONS surface (clipboard /
        // notification box) so it can be screenshotted — they don't touch the
        // launcher rest-state machine, so handle and return before `ui.apply`.
        match command {
            Command::DebugClip => {
                self.open_clip_box();
                return;
            }
            Command::DebugClipDetail => {
                self.open_clip_box();
                self.open_clip_detail(0);
                return;
            }
            Command::DebugClipSearch(query) => {
                self.open_clip_search_with(&query);
                return;
            }
            // While FAST LAUNCH is up the query is typed into its bubble.
            Command::DebugQuery(query) if self.fast.open => {
                // (A query ending in "!" also presses Enter on the front one:
                // the quick controls' box without a keyboard.)
                let enter = query.ends_with('!');
                let query = query.trim_end_matches('!').to_owned();
                if enter {
                    self.fast.query = query;
                    self.fast.sel = 0;
                    self.fast_rematch();
                    self.fast_launch_pick(None);
                    self.schedule_frame();
                    return;
                }
                self.fast.query = query;
                self.fast.sel = 0;
                self.fast_rematch();
                self.schedule_frame();
                return;
            }
            // ("./… !": the terminal's Enter too — `term.rs` without a keyboard.)
            Command::DebugQuery(query) if query.starts_with("./") && query.ends_with('!') => {
                self.search.open = true;
                self.search.query = query.trim_end_matches('!').to_owned();
                self.refilter();
                // (No field once a command went: what is typed sent as the
                // field's Enter would have.)
                if self.term.direct {
                    self.term_field_enter();
                } else {
                    self.term_key(Keysym::Return, None);
                }
                self.schedule_frame();
                return;
            }
            Command::DebugQuery(query) => {
                self.search.open = !query.is_empty();
                self.install_drag_reset = false;
                self.search.query = query;
                self.refilter();
                // Over the panel, typing searches its field: so does this.
                if self.control_panel {
                    self.panel_search();
                }
                self.schedule_frame();
                return;
            }
            Command::DebugEmoji(query) => {
                // A trailing "!" also TYPES the first match, so the whole path
                // (serve → hand the keyboard back → paste → re-grab) can be
                // exercised without a pointer. Verified live this way.
                if let Some(q) = query.strip_suffix('!') {
                    self.open_emoji_with(q);
                    self.type_emoji_at(0);
                    return;
                }
                self.open_emoji_with(&query);
                return;
            }
            Command::DebugNotif => {
                self.open_notif_box();
                return;
            }
            Command::DebugSticky => {
                self.debug_stand_sticky();
                return;
            }
            Command::DebugPerf => {
                info!("perf: {}", perf::report());
                // What the shell holds (the 4 GB machines): the process, and
                // the pixel sets kept on the CPU for re-uploads.
                let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
                let kb = |key: &str| {
                    status
                        .lines()
                        .find_map(|l| l.strip_prefix(key))
                        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
                        .unwrap_or(0)
                };
                let thumbs: usize = self.thumb_recent.iter().map(|(_, p)| p.len()).sum();
                let chains: usize = self.desktop.chains.values().map(Vec::len).sum();
                let notif_images: usize = self.notif.history.iter().map(|n| n.image_rgba.len()).sum::<usize>();
                // The biggest mappings, by what they hold in RAM (the heap,
                // the GPU driver's, the loaded files) — the process's own
                // /proc/self/smaps, read only here.
                let mut by_name: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
                let mut name = String::new();
                for line in std::fs::read_to_string("/proc/self/smaps").unwrap_or_default().lines() {
                    if let Some(rss) = line.strip_prefix("Rss:") {
                        let kb = rss.trim().trim_end_matches("kB").trim().parse::<u64>().unwrap_or(0);
                        *by_name.entry(name.clone()).or_default() += kb;
                    } else if line
                        .split_once(' ')
                        .is_some_and(|(range, _)| range.split_once('-').is_some_and(|(a, b)| !a.is_empty() && a.chars().all(|c| c.is_ascii_hexdigit()) && b.chars().all(|c| c.is_ascii_hexdigit())))
                    {
                        name = line.split_whitespace().nth(5).unwrap_or("[anon]").to_owned();
                        if name.starts_with("/nix/store/") {
                            name = name.rsplit('/').next().unwrap_or(&name).to_owned();
                        }
                    }
                }
                let mut top: Vec<(String, u64)> = by_name.into_iter().collect();
                top.sort_by_key(|(_, kb)| std::cmp::Reverse(*kb));
                let top: Vec<String> = top.iter().take(8).filter(|(_, kb)| *kb >= 2048).map(|(n, kb)| format!("{n} {} MB", kb / 1024)).collect();
                info!("memory map: {}", top.join(", "));
                info!(
                    "memory: rss {} MB (anon {}, file {}), {} thumbs {} MB, desktop {} chains {} MB, clipboard {} images, notifications {} ({} KB of pictures on their way), bar icons {} layers, symbols {} ({} MB), files windows {} chains {} MB, minimized {} ({} pictured), inboxes {}+{}",
                    kb("VmRSS:") / 1024,
                    kb("RssAnon:") / 1024,
                    kb("RssFile:") / 1024,
                    self.thumb_map.len(),
                    thumbs / (1024 * 1024),
                    self.desktop.chains.len(),
                    chains / (1024 * 1024),
                    self.clip.icon_slot.len(),
                    self.notif.history.len(),
                    notif_images / 1024,
                    self.options_icons.len(),
                    self.symbols.len(),
                    self.symbols.values().map(Vec::len).sum::<usize>() / (1024 * 1024),
                    self.filer_chains_held().0,
                    self.filer_chains_held().1 / (1024 * 1024),
                    self.minimized.len(),
                    self.minimized.iter().filter(|w| w.slot.is_some()).count(),
                    self.thumb_inbox.len(),
                    self.desktop.inbox.len()
                );
                return;
            }
            Command::OverviewOn => {
                self.set_overview(true);
                return;
            }
            Command::OverviewOff => {
                self.set_overview(false);
                return;
            }
            // waveview watches the compositor's drag state: a resize drag
            // began/ended — show/tuck the topbar's live size readout.
            Command::ResizeDragOn => {
                self.resize_drag = true;
                self.kick_resize_watch();
                return;
            }
            Command::ResizeDragOff => {
                self.resize_drag = false;
                self.kick_resize_watch();
                return;
            }
            // waveview saw the user actually use the focused window.
            Command::Interacted => {
                self.note_interaction();
                return;
            }
            // Golem pseudo (the square pill's policy), for the keybind. Routed
            // through the same mode switch the pill uses, so the keybind and
            // the bar cannot drift apart: pressing it while fullscreen or
            // floating leaves that mode and pseudotiles, rather than silently
            // doing nothing as the bare toggle used to.
            Command::PseudoToggle => {
                self.set_window_mode(hypr::WindowMode::Pseudo);
                return;
            }
            // STAGE mode (Super+Enter). Owns only the compositor state it
            // changes; the launcher's rest-state machine is untouched.
            Command::StageToggle => {
                // Entering **from the map** stages the window the map is
                // pointing at. The stage opens on whatever is focused, so the
                // pointer's window is focused first and the ordinary path does
                // the rest — one move from "I can see it over there" to "it is
                // the only thing on screen", with no stop on the desktop in
                // between. Nothing under the pointer (empty space, no map at
                // all) leaves the focused window as the entry task.
                if !self.stage.is_on() && self.overview_active {
                    if let Some(addr) = self.overview_hover_addr.clone() {
                        hypr::focus_window_no_warp(&addr);
                    }
                }
                // Called on ANOTHER screen than the stage's: the stage goes
                // there (the stage is one screen's; Max, 2026-12-05) — off
                // where it was, then on here.
                if self.stage.is_on() && !self.stage_on_focused_screen() {
                    info!("stage: called on another screen; it moves there");
                    let here = hypr::focused_monitor().ok().map(|m| m.name);
                    self.stage.toggle();
                    // (Leaving gave the keyboard back to the task it staged, on
                    // its own screen: the screen it was called on takes it again.)
                    if let Some(here) = here {
                        hypr::focus_screen(&here);
                    }
                }
                self.stage_toggle_here();
                return;
            }
            Command::StageShow(addr) => {
                if !addr.is_empty() {
                    self.stage_switch_to(addr.trim());
                }
                return;
            }
            // One task, or one whole desk — the same switch the bar's pill
            // makes. Off the stage it only chooses what the next one opens as.
            Command::StageMode => {
                self.toggle_stage_mode();
                return;
            }
            // The trackpad walking the deck's border. Both carry the gesture's
            // total travel; an unreadable one is not fatal — an update is simply
            // ignored, and an end commits the border where it stands.
            Command::StageSwipe(dx) => {
                if let Ok(dx) = dx.trim().parse::<f32>() {
                    self.stage_swipe(dx);
                }
                return;
            }
            Command::StageSwipeEnd(dx) => {
                self.stage_swipe_end(dx.trim().parse::<f32>().ok());
                return;
            }
            // The four window modes, by name — the titlebar's "back to the
            // layout" button comes through here so it uses Golem's mode
            // machinery (and so the solitary-pseudo rule notices) rather than
            // the compositor's own float toggle.
            // Golem as a whole: tiling or floating (`settings.rs`). The gear's
            // page-1 switch sends the same thing. An explicit "on"/"off" that
            // matches the current mode is a REPAIR — rule re-asserted, windows
            // swept — so `waverunner-ctl floating on` is also the hand lever
            // for a desk where the compositor lost the rule.
            Command::ControlPanel => {
                self.toggle_control_panel();
                return;
            }
            Command::Modules(name) => {
                if name.is_empty() {
                    self.toggle_modules();
                } else if let Some(module) = name.strip_prefix("apply:").or_else(|| name.strip_prefix("remove:")) {
                    // A module's Apply without a pointer: `modules apply:<name>`
                    // is "Install recommended", `modules remove:<name>`
                    // "Uninstall all".
                    self.modules_apply_named(module.trim(), name.starts_with("apply:"));
                } else {
                    self.show_module(&name);
                }
                return;
            }
            Command::Display(args) => {
                self.display_command(&args);
                return;
            }
            Command::Wallpaper(args) => {
                match args.split_once(' ') {
                    Some(("hold", "screen")) => self.wallpaper_hold(crate::controls::HOLD_SCREEN, true),
                    Some(("go", "screen")) => self.wallpaper_hold(crate::controls::HOLD_SCREEN, false),
                    _ => warn!("wallpaper: hold screen | go screen (got {args:?})"),
                }
                return;
            }
            Command::FloatMode(mode) => {
                match mode.trim() {
                    "on" => self.set_floating_mode(true),
                    "off" => self.set_floating_mode(false),
                    "" | "toggle" => self.toggle_floating_mode(),
                    other => warn!("float-mode: unknown mode {other:?}"),
                }
                let now = if self.floating_mode() {
                    "floating"
                } else {
                    "tiling"
                };
                info!("float-mode: {now}");
                return;
            }
            // The gear's Airplane mode switch, from the airplane key
            // (Golem's `airplane-key`) or a terminal (`gear.rs`).
            Command::Airplane(words) => {
                let said = self.airplane_command(&words);
                info!("airplane: {said}");
                return;
            }
            Command::WindowMode(mode) => {
                let target = match mode.trim() {
                    "tiled" => Some(hypr::WindowMode::Tiled),
                    "float" | "floating" => Some(hypr::WindowMode::Floating),
                    "pseudo" => Some(hypr::WindowMode::Pseudo),
                    "fullscreen" => Some(hypr::WindowMode::Fullscreen),
                    other => {
                        warn!("window-mode: unknown mode {other:?}");
                        None
                    }
                };
                if let Some(target) = target {
                    self.set_window_mode(target);
                }
                return;
            }
            // The waveview plugin minimized a window into the dock, or a
            // minimized one came back / died. The plugin owns the windows;
            // this side only keeps the tiles — see `minimized.rs`.
            Command::MinAdd(payload) => {
                self.on_min_add(&payload);
                return;
            }
            Command::MinDel(addr) => {
                self.on_min_del(&addr);
                return;
            }
            // A window drag just ended (the plugin saw the pointer let go):
            // window memory notes its new size and place now.
            Command::FastLaunch => {
                self.toggle_fast_launch();
                return;
            }
            Command::FastControls => {
                self.toggle_fast_controls();
                return;
            }
            Command::Ask => {
                self.toggle_ask();
                return;
            }
            // The plugin's title bars just started (a load, a reload):
            // they wear the owner's choice from now on.
            Command::TitleBars => {
                crate::title_bars::tell();
                return;
            }
            Command::WindowPlaced(addr) => {
                // A title-bar drag or resize let go: the one way every hand
                // puts a window down (`nub_drag.rs::window_placed`).
                self.window_placed(addr.trim());
                return;
            }
            // The map has STARTED closing over a live stage: put the stage shape
            // back now, while the overlay still covers the screen, so the close
            // lands ON the stage (Max, 2026-09-17: "i want it to go from overview
            // direct to stage"). Told only at the disengage, the desktop was bare
            // for the whole landing and the stage snapped in afterwards.
            //
            // The pick's focus is already applied when this arrives (the plugin
            // sends it after `fullWindowFocus`), so the ordinary "whatever the map
            // left focused is the answer" rule still holds. A no-op unless the
            // map actually suspended the stage — `Stage::resume_from_overview`.
            Command::StageResume => {
                let focused = hypr::active_window();
                if self.stage.resume_from_overview(focused.as_deref()) {
                    self.rebuild_deck();
                    // Give the staged client its frames to come back at the new
                    // size before the map photographs it — see
                    // [`stage::CLOSE_SETTLE`]. The map is holding its close, so
                    // this is the one moment where waiting costs nothing and
                    // photographing early costs the whole landing.
                    let timer = calloop::timer::Timer::from_duration(stage::CLOSE_SETTLE);
                    let _ = self
                        .loop_handle
                        .insert_source(timer, |_, _, _app: &mut App| {
                            hypr::stage_ready_for_close();
                            calloop::timer::TimeoutAction::Drop
                        });
                    return;
                }
                // Nothing to rebuild (no stage, or the map never suspended it):
                // answer at once. ALWAYS answer — the map is holding its close
                // for this, and a silent branch would cost that path the
                // plugin's 400ms fallback instead of a millisecond.
                hypr::stage_ready_for_close();
                return;
            }
            // The map's last frames: put the stage's dim back while the overlay
            // still covers the screen, so the change is never seen. See
            // `hypr::set_dim_around` and the plugin's linger branch.
            Command::StageDim => {
                if self.stage.is_on() && self.stage.mode() == stage::Mode::Task {
                    hypr::set_dim_around(hypr::STAGE_DIM);
                }
                return;
            }
            // Super+N while staged: the numbered tile takes the stage.
            Command::StagePick(n) => {
                if let Ok(n) = n.trim().parse::<i64>() {
                    self.stage_pick(n);
                }
                return;
            }
            // Overview: the pill follows the pointer across the grid, and
            // shows the live size while a thumbnail is resized.
            Command::OverviewHover(payload) => {
                let (addr, title) = options::split_overview_hover(&payload);
                // Kept for the stage: entering from the map stages what the map
                // is pointing at, and by then the map is closing.
                self.overview_hover_addr = addr;
                self.set_overview_hover(title);
                return;
            }
            Command::OverviewResize(size) => {
                let live = size
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?)));
                if live != self.options_resize_live {
                    self.options_resize_live = live;
                    self.measure_options_text();
                    self.draw_options();
                }
                return;
            }
            // The usage-aware focus cycle, exposed for keybinds (the same
            // brain the current-task pill's clicks use).
            Command::FocusNext => {
                self.cycle_focus(true);
                return;
            }
            Command::FocusOther => {
                self.cycle_focus(false);
                return;
            }
            Command::FocusScreen => {
                self.cycle_screen();
                return;
            }
            // While the overview owns the screen, ignore reveals (its close
            // signal restores things); Hide stays allowed.
            Command::Show | Command::Toggle | Command::Expand if self.dock_suppressed() || self.stage_on_focused_screen() => {
                debug!("dock suppressed: ignoring {command}");
                return;
            }
            // ONE close path (Max, 2026-09-29: "there is two types of closing,
            // one is closing all the way and the other is closing to dock").
            // Toggle from the open box used to drop straight to Hidden, while
            // Escape, focus loss, a launch and the autohide went Open → Dock →
            // a rest → hide, and park visible when nothing covers the dock
            // (intellihide). The two then raced the zone poll and the pointer
            // reveal, so the card flipped between both endings. Every close
            // now goes through `dismiss`, so Super+Space, the Mac's F4 and
            // Escape all end the same way.
            Command::Toggle if self.ui.target() == Target::Open => {
                self.dismiss();
                return;
            }
            Command::DebugDict => {
                self.open_clip_box();
                self.open_dict();
                // A word in both dictionaries, to exercise the bilingual answer.
                self.clip.dict_query = "pie".to_owned();
                return;
            }
            Command::DebugOptions => {
                // Dump the Mind's live decision for inspection/verification.
                let o = &self.options;
                info!(
                    "debug-options: activity={:?}, {} offer(s) (gen {})",
                    o.activity,
                    o.items.len(),
                    o.generation
                );
                for a in &o.items {
                    info!(
                        "  [{:.2}] {:?} {} — {}{} (action: {})",
                        a.relevance,
                        a.kind,
                        a.id,
                        a.title,
                        // The detail now renders (tooltips), so the dump
                        // shows it too — it's part of the live decision.
                        if a.detail.trim().is_empty() {
                            String::new()
                        } else {
                            format!(" [{}]", a.detail)
                        },
                        if a.action.is_actionable() {
                            "yes"
                        } else {
                            "—"
                        }
                    );
                }
                return;
            }
            Command::OptionsTrigger(id) => {
                self.trigger_option_by_id(&id);
                return;
            }
            Command::DebugHoverOption => {
                if self.surfaced_options().is_empty() {
                    warn!("debug-hover-option: no OPTION pills surfaced");
                } else {
                    self.options_hover = Some(options::PillId::Option(0));
                    self.draw_options();
                    info!("debug-hover-option: hovering OPTION pill 0 (tooltip visible)");
                }
                return;
            }
            Command::DebugSunset => {
                // When the prompt is already up, the verb instead toggles the
                // settings box (so the gear's expand can be screenshotted
                // without a cursor warp); otherwise it forces the prompt.
                if self.sunset_prompt_shown() {
                    self.toggle_module_box();
                    info!("debug-sunset: settings box {}", self.module_box_open);
                    return;
                }
                self.force_module(options::Module::Sunset);
                return;
            }
            Command::DebugStats(page) => {
                match page {
                    Some(p) => {
                        self.stats.reveal = true;
                        self.stats_open_page(p);
                        info!("debug-stats: page {p}");
                    }
                    None => info!("debug-stats: {}", self.toggle_stats_debug()),
                }
                return;
            }
            Command::DebugGear(what) => {
                let done = self.gear_debug(&what);
                info!("debug-gear: {done}");
                return;
            }
            Command::Files(what) => {
                let _perf = perf::FILES_CMD.time();
                let done = self.filer_command(&what);
                info!("files: {done}");
                return;
            }
            Command::DebugDesktop(what) if what.starts_with("term ") => {
                let done = self.term_debug(&what["term ".len()..]);
                info!("debug-desktop: {done}");
                return;
            }
            Command::DebugDesktop(what) => {
                let done = self.desktop_debug(&what);
                info!("debug-desktop: {done}");
                return;
            }
            Command::Power(what) => {
                let done = self.power_command(&what);
                info!("power: {done}");
                return;
            }
            Command::Level(what) => {
                let done = self.moments_level(&what);
                info!("level: {done}");
                return;
            }
            Command::Record(what) => {
                let done = self.record_command(&what);
                info!("record: {done}");
                return;
            }
            Command::Capture(what) => {
                let done = self.capture_command(&what);
                info!("capture: {done}");
                return;
            }
            // The box as its terminal (`term.rs`): opened, `./` typed. (As
            // Super opens it — from the dock hidden too: `Expand` only opens
            // it from the dock showing, and the banner's terminal pill did
            // nothing over a hidden one. The first toggle may only close what
            // was open instead.)
            // GAME MODE (`game_mode.rs`): Super+F11 and its pointer-free verbs.
            Command::GameMode(words) => {
                let said = self.game_mode_command(&words);
                info!("{said}");
                return;
            }
            Command::Terminal(what) => {
                for _ in 0..2 {
                    if self.ui.target() != Target::Open {
                        self.handle_command(Command::Toggle);
                    }
                }
                self.search.open = true;
                self.search.query = format!("./{what}");
                self.refilter();
                self.schedule_frame();
                return;
            }
            Command::Card(what) => {
                let done = self.card_command(&what);
                // (A slide arrives many times a second and says nothing.)
                if !done.is_empty() {
                    info!("card: {done}");
                }
                return;
            }
            Command::DebugModuleBox => {
                // The gear's own act, without a pointer. A module has to be on
                // the pill for there to be a box at all — say so rather than
                // opening a panel belonging to nothing.
                match self.module_shown {
                    Some(m) => {
                        self.toggle_module_box();
                        info!(
                            "debug-module-box: {} box {}",
                            m.panel_title(),
                            if self.module_box_open { "open" } else { "shut" }
                        );
                    }
                    None => info!("debug-module-box: no module on the pill"),
                }
                return;
            }
            _ => {}
        }
        // Summoning or expanding is the moment freshness matters:
        // rescan (coalesced, cooldown-limited) so newly installed and
        // uninstalled apps are reflected without a restart.
        if matches!(command, Command::Toggle | Command::Expand) {
            self.maybe_rescan();
        }
        let prev = self.ui.target();
        if self.ui.apply(command) {
            let next = self.ui.target();
            self.sync_surface_state();
            // A box close (Open→Dock) parks as a dock, then hides after a
            // beat (armed once the collapse settles, in the frame loop).
            // Rising back to Open cancels that.
            match next {
                Target::Dock if prev == Target::Open => self.rest_hide_pending = true,
                Target::Open => {
                    self.rest_hide_pending = false;
                    self.hide_deadline = None;
                    self.control_panel = self.control_panel_opening;
                    // A reset still owed from the last visit: do it now,
                    // before the card has risen (the panel is not yet seen).
                    if self.panel_reset_due {
                        self.panel.reset();
                        self.panel_reset_due = false;
                        self.panel_unhost();
                    }
                    // The panel opens unsearched.
                    if self.control_panel {
                        self.search.open = false;
                        self.search.query.clear();
                        self.panel.set_query("");
                    }
                    self.control_panel_from_apps = false;
                    // The card rises straight into its view: no apps↔panel
                    // swap to animate.
                    self.panel_mix = if self.control_panel { 1.0 } else { 0.0 };
                }
                _ => {}
            }
            // Leaving the open card: the panel starts afresh next time — reset
            // once it is out of sight (the frame loop does it), never while it
            // is still visibly sinking. (And a setting opened from the search
            // goes back to nothing: the search went with the card.)
            if prev == Target::Open && next != Target::Open {
                self.panel_reset_due = true;
                self.panel_from_search = None;
            }
            // Gone from a screen turned off while it was up there: home.
            if next == Target::Hidden && prev != Target::Hidden {
                self.sync_edges();
            }
            // Minimized dock tiles hide while the launcher is open and return
            // when it closes (`minimized_entries` gate) — rebuild the dock
            // order for the new state as the launcher crosses that edge.
            // (refilter schedules its own frame; this is the only trigger,
            // since the open/close command changes no entry content.)
            if (prev == Target::Open) != (next == Target::Open) && !self.minimized.is_empty() {
                self.refilter();
            }
            self.schedule_frame();
        }
    }

    /// Re-evaluate the dock zone against Hyprland's window layout
    /// (intellihide). Called on relevant compositor events and from the
    /// steady zone poll: float toggles, interactive float moves/resizes,
    /// and the re-tiling they cause all emit *no* Hyprland event
    /// (verified on socket2), so events alone can never be sufficient.
    /// (Re)start the zone poll, its first look after `first`.
    /// The compositor's events are heard (at start, or again after the event
    /// socket was lost — `hypr::resubscribe_later`): the layout read anew,
    /// and the steady zone poll on if it is not. That poll is intellihide-only
    /// (float moves emit no event); the bar colour-match runs its own
    /// self-healing poll (started from `reeval_options_bar`).
    fn hypr_events_back(&mut self) {
        self.on_layout_changed();
        if self.config.input.intellihide && self.zone_poll.is_none() {
            self.zone_poll_arm(ZONE_POLL_INTERVAL);
        }
    }

    fn zone_poll_arm(&mut self, first: Duration) {
        if let Some(old) = self.zone_poll.take() {
            self.loop_handle.remove(old);
        }
        let armed = self.loop_handle.insert_source(Timer::from_duration(first), |_, _, app: &mut App| {
            // The colour-match's safety net rides this tick
            // (see `schedule_options_poll`): reap a capture
            // whose events never came, then re-evaluate.
            app.reap_stalled_capture();
            // A timer, not news: the colour captures it
            // starts may wait for the screen to change.
            app.capture_from_poll = true;
            app.on_layout_changed();
            app.capture_from_poll = false;
            let quiet = app.lighting_is_quiet() && !app.colour_sample_lately();
            TimeoutAction::ToDuration(if quiet { ZONE_POLL_QUIET } else { ZONE_POLL_INTERVAL })
        });
        match armed {
            Ok(token) => {
                self.zone_poll = Some(token);
                self.zone_poll_running = true;
            }
            Err(e) => warn!("zone poll timer failed ({e}); intellihide is event-driven only"),
        }
    }

    /// A hand is back on the machine: the zone is looked at now.
    pub(crate) fn zone_poll_now(&mut self) {
        if self.zone_poll_running {
            debug!("zone poll: a hand is back, looking now");
            self.zone_poll_arm(Duration::ZERO);
        }
    }

    fn on_layout_changed(&mut self) {
        // The card's window may have moved, changed space or gone.
        self.sync_card();
        // Window open/close/move all land here — refresh the running set
        // regardless of intellihide (the macOS dot + activate-on-click
        // need it even when the dock never dodges).
        self.refresh_running();
        // Window open/close and workspace switches are exactly when a
        // workspace becomes empty or stops being empty — the arrangement
        // axis learns here, before the intellihide early-return below.
        self.sync_shell_state();
        // Update the window pill + fullscreen state first, then the colour
        // match (which depends on the fullscreen state).
        self.refresh_options_content();
        self.reeval_options_bar();
        self.reeval_dock_bar();
        if !self.intellihide() {
            return;
        }
        // A window that has just opened alone on a space is about to be
        // pseudotiled (`sync_solitary_pseudo`, ~60ms away), which lifts it clear
        // of the dock's zone. Judging the layout now would read the tile it
        // arrived as, dodge, and then un-dodge a breath later — the dock
        // flinching at a window that was never going to cover it (Max,
        // 2026-09-13). The sweep calls back here when it has finished, and the
        // answer it produces is about the desktop that will actually be there.
        if self.pseudo_sweep_pending {
            return;
        }
        // On IPC failure, keep the last known state — a transient socket
        // error must not flip zone_free to false and trigger a spurious dodge.
        let last_known = self.zone_free;
        let free = (|| -> anyhow::Result<bool> {
            let mon = hypr::monitor_info(self.dock_screen_name().as_deref())?;
            let zone_w = self.config.window.width as f64;
            let zone_h =
                (self.config.window.input_bar_height + self.config.window.bottom_margin) as f64;
            // Beside a side dock: the band down that edge, as long as the dock.
            let zone = match self.dock_side() {
                launcher_prefs::Side::Bottom => (mon.x + (mon.w - zone_w) / 2.0, mon.y + mon.h - zone_h, zone_w, zone_h),
                side => {
                    let len = (self.dock_basin_w as f64).clamp(zone_h, mon.h);
                    let x = if side == launcher_prefs::Side::Left { mon.x } else { mon.x + mon.w - zone_h };
                    (x, mon.y + (mon.h - len) / 2.0, zone_h, len)
                }
            };
            Ok(!hypr::zone_state(zone, mon.active_ws)?.occupied)
        })()
        .unwrap_or_else(|e| {
            debug!("dock zone query failed: {e:#}");
            last_known
        });

        if free == self.zone_free {
            return;
        }
        debug!("dock zone free: {free}");
        self.zone_free = free;
        if free {
            // Zone cleared — cancel any pending dodge and reveal the dock
            // so it parks visible (classic macOS intellihide: dock returns
            // when the covering window is moved or closed). Not while the
            // overview owns the screen (its close re-evaluates the zone).
            self.hide_deadline = None;
            if self.ui.target() == Target::Hidden && !self.dock_suppressed() {
                self.handle_command(Command::Show);
            }
        } else if self.ui.target() == Target::Dock && self.pointer_pos.is_none() && !self.dock_held_up() {
            // A window moved in and the user isn't on the dock: dodge.
            self.handle_command(Command::Hide);
        }
    }

    /// A window just mapped: if we launched an app moments ago, give it
    /// keyboard focus (once). With focus-follows-mouse the compositor
    /// otherwise leaves it in the background when it opens off the cursor.
    fn on_window_opened(&mut self, addr: &str) {
        const FOCUS_LAUNCH_GRACE: Duration = Duration::from_secs(10);
        if self
            .focus_launched
            .is_none_or(|t| t.elapsed() >= FOCUS_LAUNCH_GRACE)
        {
            return;
        }
        self.focus_launched = None;
        // Focusing a window on another workspace SWITCHES there, and a launch
        // is no reason to go anywhere (Max, 2026-10-14: "sometimes a window
        // will take me to another WS"). One that arrives off the showing
        // workspace is left where it is — and logged, because it should not
        // happen at all (`launch::drop_workspace_ticket`).
        let showing = hypr::focused_monitor().ok().map(|m| m.active_ws);
        let on = hypr::client_geometries()
            .into_iter()
            .find(|c| c.address == addr)
            .map(|c| c.workspace);
        if let (Some(showing), Some(on)) = (showing, on) {
            if on != showing {
                warn!(
                    "launched window {addr} mapped on workspace {on} while {showing} is showing: \
                     left there, not followed"
                );
                return;
            }
        }
        // The box's keyboard hand-back may still be on its way to the window
        // the user was on; landing AFTER this map it raises that window over
        // the new one — "it opened behind" (Max, 2026-10-14). The keyboard
        // goes to what was launched; nothing older is owed anything.
        self.kb_worker.invalidate();
        self.kb_handback = None;
        hypr::focus_window(addr);
    }

    /// Request an app-index rescan unless one was requested recently.
    fn maybe_rescan(&mut self) {
        if self.last_rescan.elapsed() >= RESCAN_COOLDOWN {
            self.last_rescan = Instant::now();
            self.indexer.request_rescan();
        }
    }

    /// The main renderer failed to initialise: say so once, then keep
    /// trying on a backoff (F8).
    ///
    /// The breadcrumb goes through the COMPOSITOR's notification OSD, not
    /// ours — waverunner draws our notifications, so a renderer-less daemon
    /// announcing itself through its own surface would say nothing at all.
    fn renderer_retry(&mut self, pw: u32, ph: u32, scale: f32) {
        self.renderer_fails += 1;
        if self.renderer_fails == 1 {
            // (In the owner's language, under the system's name: it said
            // "Golem shell: no usable GPU…" in English until 2026-12-08.)
            hypr::notify_user(crate::i18n::tr("The dock cannot draw: no usable graphics. Standard keeps trying."));
        }
        if self.renderer_retry_pending {
            return;
        }
        // 2s, 4s, 8s … capped: a transient cause clears quickly, a permanent
        // one must not spin.
        let secs = (1u64 << self.renderer_fails.min(5)).min(32);
        let armed = self.loop_handle.insert_source(
            Timer::from_duration(Duration::from_secs(secs)),
            move |_, _, app: &mut App| {
                app.renderer_retry_pending = false;
                if app.renderer.is_some() {
                    return TimeoutAction::Drop;
                }
                perf::mark("dock renderer again");
                match Renderer::new(&app.conn, app.layer.wl_surface(), pw, ph, scale) {
                    Ok(mut renderer) => {
                        renderer.set_part(crate::corners::Part::Dock);
                        if let Some(icons) = app.pending_icons.take() {
                            let tail_used = app.icon_tail_used();
                            let first = app.icon_priority(false);
                            renderer.set_icons(icons, tail_used, &first);
                        }
                        app.renderer = Some(renderer);
                        app.upload_pkg_icons();
                        info!("renderer recovered after {} failures", app.renderer_fails);
                        hypr::notify_user(crate::i18n::tr("The dock is back."));
                        app.draw();
                    }
                    Err(e) => {
                        warn!("renderer retry failed: {e:#}");
                        app.renderer_retry(pw, ph, scale);
                    }
                }
                TimeoutAction::Drop
            },
        );
        match armed {
            Ok(_) => self.renderer_retry_pending = true,
            Err(e) => warn!("cannot arm renderer retry: {e}"),
        }
    }

    /// The indexer thread finished: adopt the entries and upload icons
    /// (or stash them until the renderer exists).
    /// The compositor overview opened/closed (waveview writes the ctl
    /// verbs). Open: hide the dock and deafen its reveals — but the topbar
    /// STAYS (waveview lays its grid below the bar's reserved strip, so
    /// OPTIONS keeps its own place over the overview), un-concealing even
    /// over a fullscreen window, and the window pill becomes
    /// overview-aware. Close: restore, and let intellihide re-evaluate
    /// the zone (a parked dock returns on its own if the zone is free).
    /// Whether the dock must stay out of the way: something else owns the
    /// screen. Two cases, and they suppress the same three things — reveal
    /// commands, the auto-reveal when the zone clears, and the bottom-edge input
    /// strip that would otherwise sit under the deck's tiles and eat their
    /// clicks.
    fn dock_suppressed(&self) -> bool {
        self.overview_active || self.dock_on_stage_screen()
    }

    /// Whether the stage is on the screen the dock is on (the stage owns its
    /// own screen only; Max, 2026-12-05). The dock's screen unknown: yes.
    pub(crate) fn dock_on_stage_screen(&self) -> bool {
        match self.stage.screen() {
            None => false,
            Some(s) => self.dock_screen_name().is_none_or(|d| d == s),
        }
    }

    /// Whether the stage is on the screen with the keyboard — where a key's
    /// call comes from.
    pub(crate) fn stage_on_focused_screen(&self) -> bool {
        self.stage
            .screen()
            .is_some_and(|s| hypr::focused_monitor().map_or(true, |m| m.name == s))
    }

    /// The Colours box is set looking at the dock (Max, 2026-10-20), and so
    /// is the Launcher box (2026-10-21): while one is open the dock stays up
    /// — no dodge, no autohide (`panel::calls_dock`).
    fn dock_held_up(&self) -> bool {
        self.fast.boxed.is_some_and(crate::panel::calls_dock)
    }

    /// Calls a hidden dock up beside the quick box, leaving the box open. A
    /// `Show` through `handle_command` closes fast launch and the box with it
    /// (2026-10-20: "no colours dont open", with the dock hidden).
    pub(crate) fn call_dock(&mut self) -> bool {
        if self.ui.target() != Target::Hidden || self.dock_suppressed() || !self.ui.apply(Command::Show) {
            return false;
        }
        self.sync_surface_state();
        self.schedule_frame();
        true
    }

    /// Push the shell's arrangement to the Mind — the axis Max named alongside
    /// the seventeen contexts: *normal tile, stage, overview, empty workspace,
    /// second monitor*. Cheap and idempotent, so it can be called from every
    /// place that might have changed one of them; an unchanged state is
    /// dropped rather than waking the decision loop.
    /// Hover moved on or off the cava cluster: aim the reveal and, if it has
    /// anywhere to travel, start the frame chain.
    pub(crate) fn update_cava_reveal(&mut self) {
        let want = self.cava_reveal_target();
        // Start the chain when the reveal has somewhere to travel — OR when it
        // is already open over a title too long for its pill. The second case
        // is what the marquee needs: the chain stops as soon as the reveal
        // settles, so a scroll that only becomes possible LATER (the width is
        // measured lazily, after the text changes) had no one left to run it.
        // That is why scrolling used to need a leave-and-come-back.
        if (self.cava_reveal - want).abs() > f32::EPSILON
            || (self.cava_out_t - self.cava_out_target()).abs() > f32::EPSILON
            || (want > 0.0 && self.cava_now_overflows())
        {
            self.schedule_cava_frame();
        }
    }

    /// Queue the next reveal frame — 8 ms, the same cadence every other morph
    /// on this bar runs at, so the slide reads as the same material (§3).
    /// The frame clock behind every OPTION animation: at most one pending
    /// 8 ms timer per clock, which clears the flag and runs `tick`. `clock`
    /// names the animation's own `frame_pending` flag and `last` instant
    /// (seeded here so the first tick has a `dt`). Nine identical copies of
    /// this lived beside their animations until 2026-10-04.
    pub(crate) fn schedule_tick(
        &mut self,
        clock: fn(&mut App) -> (&mut bool, &mut Option<Instant>),
        tick: fn(&mut App),
    ) {
        let (pending, last) = clock(self);
        if *pending {
            return;
        }
        *pending = true;
        if last.is_none() {
            *last = Some(Instant::now());
        }
        let timer = Timer::from_duration(Duration::from_millis(8));
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            *clock(app).0 = false;
            tick(app);
            TimeoutAction::Drop
        });
    }

    fn schedule_cava_frame(&mut self) {
        if self.cava_frame_pending {
            return;
        }
        self.cava_frame_pending = true;
        if self.cava_tick.is_none() {
            self.cava_tick = Some(std::time::Instant::now());
        }
        let timer = calloop::timer::Timer::from_duration(std::time::Duration::from_millis(8));
        let _ = self
            .loop_handle
            .insert_source(timer, |_, _, app: &mut App| {
                app.cava_frame_pending = false;
                app.tick_cava();
                calloop::timer::TimeoutAction::Drop
            });
    }

    /// Advance the reveal one frame.
    fn tick_cava(&mut self) {
        let now = std::time::Instant::now();
        let dt = self
            .cava_tick
            .map_or(0.0, |t| now.duration_since(t).as_secs_f32())
            .min(0.05);
        self.cava_tick = Some(now);

        let want = self.cava_reveal_target();
        let (reveal, moving) = crate::animation::ease_toward(
            self.cava_reveal,
            want,
            dt,
            crate::animation::MORPH_RATE,
            crate::animation::settle_t(self.options_pill_h()),
        );
        let moved = reveal != self.cava_reveal;
        self.cava_reveal = reveal;
        if moved {
            // The children's rects moved, so the pointer may now be over a
            // different one and the input region has to follow them out.
            self.sync_options_input();
            self.draw_options();
        }

        // A title too long for its pill walks past, so the whole thing can be
        // read. Only while the cluster is actually open: scrolling text nobody
        // is looking at would keep this chain — and the frame throttle — awake
        // for no one's benefit.

        // The playing box growing down out of the bar, or folding back up.
        let (box_e, boxing) = crate::animation::ease_toward(
            self.play_box_e,
            f32::from(u8::from(self.play_box_open)),
            dt,
            crate::animation::MORPH_RATE,
            crate::animation::SETTLE_ALPHA,
        );
        if box_e != self.play_box_e {
            self.play_box_e = box_e;
            self.sync_options_input();
            self.draw_options();
        }

        // The output circle opening into its name, or closing back.
        let out_want = self.cava_out_target();
        let (out_t, expanding) = crate::animation::ease_toward(
            self.cava_out_t,
            out_want,
            dt,
            crate::animation::MORPH_RATE,
            crate::animation::settle_t(self.options_pill_h()),
        );
        if out_t != self.cava_out_t {
            self.cava_out_t = out_t;
            // It changes width, so the pointer may now be over something else
            // and the input region has to follow it.
            self.sync_options_input();
            self.draw_options();
        }

        // A title change plays out over CAVA_SWAP_SECS: words out, words in,
        // width easing across the whole of it.
        let swapping = self.cava_swap > 0.0;
        if swapping {
            self.cava_swap = (self.cava_swap - dt / crate::options::CAVA_SWAP_SECS).max(0.0);
            if self.cava_swap == 0.0 {
                self.cava_prev_text.clear();
            }
            self.sync_options_input();
            self.draw_options();
        }

        let scrolling = self.cava_reveal > 0.99 && self.cava_now_overflows();
        if scrolling {
            self.cava_scroll += dt;
            self.draw_options();
        } else if self.cava_scroll != 0.0 {
            // Back to the first word, ready for the next look.
            self.cava_scroll = 0.0;
            self.draw_options();
        }

        if moving || scrolling || swapping || expanding || boxing {
            self.schedule_cava_frame();
        } else {
            self.cava_tick = None;
        }
    }

    /// Nudge the default output's volume.
    ///
    /// `wpctl` on the sink rather than MPRIS on the player: the cluster's
    /// volume is the one the pill is SHOWING — the device's level, the number
    /// in the circle — and a player's own volume is a different quantity that
    /// happens to share a name. `-l 1.0` caps the boost, so a scroll cannot
    /// push the sink past 100% and into clipping.
    fn cava_volume_step(&mut self, up: bool) {
        const STEP: u32 = 5;
        let delta = if up { "5%+" } else { "5%-" };
        // On a thread that waits for it: a `wpctl` spawned and dropped here
        // stayed a zombie for every notch of the wheel (76 after one turn,
        // 2026-12-18). A failure is logged there; the poll then shows the truth.
        crate::launch::run_detached(
            "wpctl",
            ["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", delta].map(String::from).to_vec(),
        );
        // Show the new level NOW. The collector polls every 2 s, and a readout
        // that lags two seconds behind the hand turning the knob is not a
        // readout. The value is computed rather than guessed — the step and
        // the 0…100 clamp are both ours — and it is held only until the sink
        // is next polled, which then wins.
        let from = self.cava_vol_pct().unwrap_or(0);
        let next = if up {
            (from + STEP).min(100)
        } else {
            from.saturating_sub(STEP)
        };
        self.cava_vol_assume = Some((
            next,
            std::time::Instant::now() + std::time::Duration::from_millis(2500),
        ));
        // The number changed width (9% → 10%), so the circle has to be
        // re-measured before it is drawn or the text will not fit it.
        self.measure_options_text();
        self.draw_options();
    }

    /// Toggle playback, by whichever means this player actually answers to.
    ///
    /// MPRIS first, because it is the real interface and it reaches players
    /// with no window at all. A keystroke to the player's own window is the
    /// fallback for the ones that lie — and `space` rather than a media key,
    /// because Firefox ignores `XF86AudioPlay` too while honouring an ordinary
    /// key (verified on the dev box, 2026-09-12).
    fn cava_play_pause(&mut self) {
        let known_deaf = self
            .cava_target_player()
            .is_some_and(|p| self.cava_mpris_dead.contains(&p));
        if known_deaf {
            self.cava_send_play_key();
        } else {
            self.cava_transport("play-pause");
        }
    }

    /// Press play/pause the blunt way: a `space` into the player's window.
    fn cava_send_play_key(&mut self) {
        let Some(addr) = self.cava_player_window() else {
            warn!("cava: no window to send a key to");
            return;
        };
        crate::hypr::send_key_to(&addr, "", "space");
        info!("cava: play-pause via keystroke → {addr}");
    }

    /// Run a transport verb against the cava cluster's target player.
    ///
    /// `playerctl` rather than speaking MPRIS from the daemon: the daemon has
    /// no D-Bus media client today, the tool is already installed, and one
    /// fire-and-forget spawn is a far smaller surface than a second MPRIS
    /// implementation living beside the engine's.
    fn cava_transport(&mut self, verb: &str) {
        let Some(player) = self.cava_target_player() else {
            // Sound with no transport behind it — a raw PipeWire stream (a
            // game, an `ffplay`). Nothing to press, and saying so beats
            // pressing something else's buttons.
            warn!("cava: nothing with a transport is playing ({verb} ignored)");
            return;
        };
        // (Waited for on a thread: a `playerctl` spawned and dropped here
        // stayed a zombie for every click — the night audit, 2026-12-18.)
        info!("cava: {verb} → {player}");
        crate::launch::run_detached("playerctl", vec!["-p".into(), player, verb.into()]);
    }

    fn sync_shell_state(&mut self) {
        use options_engine::{ShellMode, ShellState};
        let mode = if self.overview_active {
            // The overview wins over STAGE: it owns the whole screen, so it is
            // what the user is looking at even if a stage is set up beneath it.
            ShellMode::Overview
        } else if self.stage.is_on() {
            ShellMode::Stage
        } else {
            ShellMode::NormalTile
        };
        let next = ShellState {
            mode,
            // COUNTED, not inferred from "nothing is focused" (Max, 2026-09-12:
            // an empty workspace is "a NEW one"). An unfocused floating window
            // leaves the workspace occupied while focus is empty, and those two
            // want different OPTIONS. If the compositor cannot be reached we
            // keep the last answer rather than claiming the workspace emptied.
            workspace_empty: hypr::active_workspace_is_empty()
                .unwrap_or(self.shell_sent.workspace_empty),
            monitors: self.output_state.outputs().count().min(255) as u8,
        };
        if next == self.shell_sent {
            return;
        }
        self.shell_sent = next;
        // Only fails once the Brain thread is gone, which is not recoverable
        // here and is already logged on that side.
        let _ = self.shell_tx.send(next);
    }

    /// A reason to hold a moving wallpaper still came or went. It costs a
    /// tenth of a core to play (measured on the Acer, 2026-10-13) whether
    /// or not anyone can see it — and the player's own "pause when hidden"
    /// does nothing under this compositor (measured too) — so it is held
    /// while the overview is up, while a window is fullscreen over it and
    /// while the screen is off, and goes on when the last reason has gone.
    pub(crate) fn wallpaper_hold(&mut self, why: u8, on: bool) {
        let before = self.wallpaper_held;
        self.wallpaper_held = if on { before | why } else { before & !why };
        if (before == 0) != (self.wallpaper_held == 0) {
            crate::controls::wallpaper_pause(self.wallpaper_held != 0);
        }
    }

    fn set_overview(&mut self, active: bool) {
        if self.overview_active == active {
            return;
        }
        info!("overview: {}", if active { "open" } else { "closed" });
        self.overview_active = active;
        // A wallpaper that moves holds still while the overview is up.
        self.wallpaper_hold(crate::controls::HOLD_OVERVIEW, active);
        // The card is not shown under the overview.
        self.sync_card();
        // The arrangement changed: the Mind decides against it, so it learns
        // before the frame is drawn rather than after.
        self.sync_shell_state();
        // The pointer-follow title and any thumbnail-resize readout belong
        // to the overview; drop them with it.
        if !active {
            self.overview_hover = None;
            self.overview_hover_addr = None;
            self.options_resize_live = None;
            self.measure_options_text();
        }
        if active && self.ui.target() != Target::Hidden {
            self.handle_command(Command::Hide);
        }
        // The map can be opened from inside the stage. The deck steps aside
        // while it is up — it is the stage's furniture, and the overview is now
        // the thing on screen — and rises again, pictures intact, when it shuts.
        self.sync_deck_overview();
        // And the stage stops hiding the workspace it is staging: a maximized
        // task blanks its tiled siblings and its floating ones are parked
        // elsewhere, so the map would offer one window out of three to pick from
        // (Max, 2026-09-17). See `Stage::suspend_for_overview`.
        // (Only an overview opened ON the stage's screen — under the pointer:
        // one opened on another screen leaves the stage as it is.)
        if active && self.stage.screen().is_some_and(|s| hypr::cursor_monitor().is_none_or(|c| c == s)) {
            self.stage.suspend_for_overview();
            // …and have the map photograph the desktop it just uncovered, while
            // it is still opening. The settle is the same one the close uses: the
            // windows have to have COMMITTED their new sizes, or the picture
            // catches them mid-resize (`stage::CLOSE_SETTLE`).
            let timer = calloop::timer::Timer::from_duration(stage::CLOSE_SETTLE);
            let _ = self
                .loop_handle
                .insert_source(timer, |_, _, _app: &mut App| {
                    hypr::recapture_overview();
                    calloop::timer::TimeoutAction::Drop
                });
        }
        // Landing on a workspace from the map, with the stage still up, means
        // "put that on the stage": the overview is the picker, and whatever it
        // leaves focused is the answer. Task mode stages that window, desk mode
        // shows its desk, and landing back where you started is a no-op.
        if !active && self.stage.is_on() {
            // (A pick on ANOTHER screen is that screen's: the stage keeps what
            // it had — a window of another screen never comes to the stage.)
            let focused = hypr::active_window()
                .filter(|a| hypr::window_monitor(a).is_none_or(|m| self.stage.is_on_screen(&m)));
            if self.stage.mode() == stage::Mode::Desk {
                // A desk was never taken apart — showing one is just a focus —
                // so the ordinary picker path still applies.
                if let Some(addr) = focused.as_deref() {
                    self.stage_switch_to(addr);
                }
            } else {
                // Task mode: the shape was lifted on the way in, so it has to be
                // REBUILT, not switched — landing back on the task you started
                // from is the common case, and `stage_switch_to` would read it as
                // "already staged" and leave the desktop un-maximized with its
                // floats still out. The deck's current tile is re-derived by the
                // rebuild below, so nothing is lost by skipping the animated swap.
                //
                // Usually a no-op by now: the map asks for the rebuild the moment
                // it starts closing (`Command::StageResume`) so it can fly home
                // into a picture of the stage. This is the backstop for a close
                // that never sent it.
                self.stage.resume_from_overview(focused.as_deref());
            }
            // ⭐ The dim comes back HERE — after the map is off the screen, never
            // with the shape. It is baked into whatever the map photographs (the
            // plugin's captures are not snapshot renders, so `dim_around` lands in
            // them), and a dark tile growing over the bright wallpaper backdrop is
            // a screen that darkens across the entire zoom — the "flicker" Max
            // reported on 2026-09-17. Restored now, it costs one frame at the end
            // instead of riding the whole arrival.
            if self.stage.is_on() && self.stage.mode() == stage::Mode::Task {
                hypr::set_dim_around(hypr::STAGE_DIM);
            }
            // The map is also where the desktop gets REARRANGED — windows
            // dragged between workspaces, resized, closed. The deck has to be
            // re-derived (order and membership) and re-photographed (every
            // picture may now be of a window that has moved or changed shape),
            // because none of that reaches it any other way.
            self.rebuild_deck();
            self.refresh_deck_thumbs();
        }
        // The clipboard isn't present in the overview (see `options::
        // presence`), so an open drawer must collapse rather than linger
        // invisible with its input region still claimed.
        if active {
            self.close_clip_box();
        }
        // The bar is always visible over the overview (even when the
        // focused window is fullscreen — the overview covers it anyway).
        self.set_options_hidden(self.options_fullscreen && !active);
        self.options_reveal_deadline = None;
        self.options_hide_deadline = None;
        self.sync_options_input();
        self.refresh_options_content();
        // Overview open over a fullscreen client must remap the bar (it shows on
        // the overview strip); closing back to bare fullscreen unmaps it again.
        self.reconcile_options_fullscreen();
        self.draw_options();
        self.sync_input_region();
        if !active {
            self.on_layout_changed();
            // The workspace-switch event often lands BEFORE this overview-off
            // (two racing channels): the zone-free reveal was gated then, and
            // on_layout_changed above early-outs because zone_free didn't
            // change again. If the zone is free now, show the dock — this is
            // the "jumped to an empty workspace" landing (Max: the dock must
            // greet you there, not hide until an edge touch).
            if self.zone_free && self.ui.target() == Target::Hidden {
                self.handle_command(Command::Show);
            }
        }
    }

    /// The stage on or off where it stands — what Super+Enter does once the
    /// stage is on the screen it was called on (and what a screen unplugged
    /// under it does: `stage_screen_gone`).
    fn stage_toggle_here(&mut self) {
        self.stage.toggle();
        self.sync_shell_state();
        if self.stage.is_on() {
            // Only the window, the deck and the OPTIONS bar. Tuck the
            // dock away (its edge-reveal strip lives exactly where the
            // tiles now are) when it is on the stage's screen — on
            // another screen it goes on as it was —, and close the
            // overview if it is up.
            if self.overview_active {
                hypr::close_overview();
            }
            if self.dock_on_stage_screen() {
                self.handle_command(Command::Hide);
            }
        }
        // The deck goes to the stage's screen, and home after.
        self.stage_deck_follow();
        // The deck follows the mode: tiles on entering, empty and
        // click-through on leaving. So do the speaker badges.
        if !self.stage.is_on() {
            self.deck_audio_map.clear();
        }
        self.rebuild_deck();
        // The opening is left animated and the silence follows it (see
        // `Stage::silence`), so entering reads as the task being carried
        // into the stage rather than cut to it. Armed here because the
        // stage has no timer of its own; firing late, or after the mode
        // has already closed, is a no-op by construction.
        if self.stage.is_on() {
            let timer = calloop::timer::Timer::from_duration(stage::ANIM_SETTLE);
            let _ = self
                .loop_handle
                .insert_source(timer, |_, _, app: &mut App| {
                    app.stage.silence();
                    calloop::timer::TimeoutAction::Drop
                });
        }
        self.sync_input_region();
        // Leaving gives the dock back. Entering tucked it away, and
        // nothing else would return it: the desktop comes out of the
        // mode exactly as it went in, so the intellihide watcher sees no
        // change to react to and the dock would sit hidden until an edge
        // touch. Asked the same way the overview's close asks it —
        // re-read the zone, and show only if nothing is covering it, so
        // a window that was dodging the dock before the stage is still
        // dodging it after.
        if !self.stage.is_on() {
            self.on_layout_changed();
            if self.zone_free && self.ui.target() == Target::Hidden {
                self.handle_command(Command::Show);
            }
        }
        // And so does the bar's (and dock's) colour-match: suspended
        // while the mode owns the screen, back the moment it lets go —
        // decided here rather than left to whatever layout event
        // happens to fire.
        self.reeval_options_bar();
        self.reeval_dock_bar();
    }

    /// The stage's screen was unplugged (LC-7, the night audit): its deck
    /// emptied (its tasks are that screen's), while its gaps, quiet tags and
    /// keys stayed until it was toggled. It ends, as Super+Enter ends it.
    pub(crate) fn stage_screen_gone(&mut self) {
        let Some(screen) = self.stage.screen().map(str::to_owned) else {
            return;
        };
        let Some(on) = hypr::screens_on_named() else {
            return;
        };
        if !on.contains(&screen) {
            info!("stage: its screen {screen} is gone; it ends");
            self.stage_toggle_here();
        }
    }

    /// Fold the newest Brain snapshot next turn: a backlog after a stall is
    /// one `on_brain`, not one per change (LC-8).
    fn brain_inbox_arm(&mut self) {
        let armed = self.loop_handle.insert_source(Timer::immediate(), |_, _, app: &mut App| {
            if let Some(ctx) = app.brain_inbox.take() {
                app.on_brain(ctx);
            }
            calloop::timer::TimeoutAction::Drop
        });
        if armed.is_err() {
            if let Some(ctx) = self.brain_inbox.take() {
                self.on_brain(ctx);
            }
        }
    }

    /// A fresh context snapshot from the Brain. Store it and let the
    /// surfaces that read it react; the window pill is the first (its
    /// refresh short-circuits when nothing it shows changed).
    fn on_brain(&mut self, ctx: options_engine::ContextState) {
        if self.brain.is_none() {
            info!(
                "brain first light: window '{}' ({}), compositor alive: {}",
                ctx.window.title,
                ctx.window.class,
                brain::hypr_alive(&ctx)
            );
        }
        let window_changed = self
            .brain
            .as_ref()
            .is_none_or(|prev| prev.window != ctx.window);
        // One line when the compositor layer first comes alive — the moment
        // the pill's data source switches from polling to the Brain.
        if brain::hypr_alive(&ctx) && !self.brain.as_ref().is_some_and(brain::hypr_alive) {
            info!(
                "brain: compositor layer alive — window pill is engine-driven \
                 (window '{}' [{}])",
                ctx.window.title, ctx.window.class
            );
        }
        self.check_battery(&ctx);
        self.battery_watch(ctx.metrics.battery_pct, ctx.metrics.is_charging || ctx.metrics.on_ac);
        // (Memory read as nothing: the first sample is not in yet, and a laptop
        // on its battery must not be taken for a desktop for a moment.)
        if ctx.metrics.ram_usage_pct > 0.0 {
            let on_charger = ctx.metrics.on_ac || ctx.metrics.is_charging || ctx.metrics.battery_pct.is_none();
            power_mode::follow(on_charger);
            // (…and the screens go to the rate for it: `refresh.rs`.)
            self.refresh_follow(on_charger);
        }
        // Compared by reference, not by cloning both sides: this runs on every
        // brain update, which is often.
        let playing_changed = self.brain.as_ref().is_none_or(|c| c.playing != ctx.playing);
        let sounding_changed = self
            .brain
            .as_ref()
            .is_none_or(|c| c.sounding_pids != ctx.sounding_pids);
        // The prints on the bar follow CUPS (`printing.rs`).
        let printing_changed = self.brain.as_ref().is_none_or(|c| c.printing != ctx.printing);
        if printing_changed {
            self.printing_seen(&ctx.printing);
        }
        self.brain = Some(ctx);
        // The lock screen's strip, while one is up (`stats.rs`).
        self.lock_pills_tick();
        // What changed, said by the gear (`moments.rs`).
        self.moments_observe();
        self.quick_both_observe();
        if printing_changed {
            self.printers_page_follow();
        }
        if sounding_changed {
            // The stage deck's speaker badges.
            self.sync_deck_audio();
        }
        // The gear's readout is live while it is out: its numbers ARE this
        // snapshot, so a new one is a new reading to draw. Nothing else on the
        // bar watches `metrics`, so without this the CPU figure would freeze at
        // whatever it was when the pointer arrived.
        if self.stats_out() {
            self.measure_stats();
            self.draw_options();
        }
        if playing_changed {
            // The bus has caught up with the click: hand the loan back the
            // moment reality agrees, rather than waiting out the deadline.
            // The bus has spoken. Whether it AGREES or not, the assumption is
            // over: a player that took the command has confirmed it, and one
            // that ignored it has refused it. Holding an optimistic state
            // through a disagreement is the bar asserting something it has just
            // been told is false.
            //
            // A disagreement is also *information*: this player accepted a
            // command and did nothing. Remember that, and reach for the
            // keystroke from here on — then do the thing that was asked, so
            // the failure costs one late press rather than a dead button.
            if let Some((assumed, _)) = self.cava_assume.take() {
                let real = self.cava_player().is_some_and(|p| p.is_playing());
                if real != assumed {
                    if let Some(name) = self.cava_target_player() {
                        if self.cava_mpris_dead.insert(name.clone()) {
                            warn!("cava: {name} ignores MPRIS — using keystrokes for it");
                        }
                    }
                    self.cava_send_play_key();
                }
            }
            // Same for the level: hand it back the moment the sink reports what
            // the scroll asked for, rather than waiting out the deadline and
            // letting the number flick back and forth in between.
            if let Some((assumed, _)) = self.cava_vol_assume {
                let real = self.brain.as_ref().map(|c| {
                    c.default_output()
                        .map(|o| o.volume_pct)
                        .filter(|v| *v > 0)
                        .unwrap_or(c.audio.default_sink_volume)
                });
                if real == Some(assumed) {
                    self.cava_vol_assume = None;
                }
            }
            // Play/pause may have flipped, which changes the pill's face — the
            // frame chain is usually asleep, so it has to be woken.
            self.schedule_cava_frame();
            self.draw_options();
        }
        // Remember whatever is actually playing. Only ever overwritten by
        // something else that is *also* playing, so pausing leaves the memory
        // standing and the cluster keeps naming what you were listening to.
        if let Some(p) = self.cava_player() {
            if p.is_playing() {
                if let Some(id) = App::playing_id(p) {
                    self.cava_last_player = Some(id);
                }
            }
        }
        // The cluster's text is the only pill text on this bar that changes on
        // somebody else's schedule — a new track, a different output. Compare
        // against what was actually measured and re-measure when it moves, or
        // the pill stays sized for the last song.
        // **Which text changed matters.** The clock ticks every second, so
        // lumping it in with the title meant the marquee restarted and the swap
        // re-armed once a second — the scroll visibly jumped on the beat, and
        // the slide and the scroll looked bonded together because they were
        // both being kicked by the same 1 Hz event.
        let title_changed = self.cava_now_text() != self.cava_now_measured;
        let chrome_changed = self.cava_out_text() != self.cava_out_measured
            || self.cava_vol_text() != self.cava_vol_measured
            || self.cava_time_text() != self.cava_time_measured;
        if title_changed || chrome_changed {
            // Hold the outgoing title and its width so the change can be
            // played rather than applied. Only when there WAS one — the first
            // track of a session arrives out of nothing and has nothing to
            // cross-fade from.
            if title_changed {
                let outgoing = std::mem::take(&mut self.cava_now_measured);
                if !outgoing.is_empty() {
                    self.cava_prev_text = outgoing;
                    self.cava_prev_w = self.cava_now_w;
                    self.cava_swap = 1.0;
                }
                // A new title is read from its first word, not from wherever
                // the last one had scrolled to. A ticking clock is not a new
                // title and must not move the words.
                self.cava_scroll = 0.0;
            }
            self.measure_options_text();
            // The width the marquee depends on only just became correct, so the
            // chain has to be told — it may well have given up while the old
            // width said "this fits". The same call starts the swap's frames.
            self.update_cava_reveal();
            if self.cava_swap > 0.0 {
                self.schedule_cava_frame();
            }
            self.draw_options();
        }
        if window_changed {
            self.refresh_options_content();
        }
        // Nothing on the bar tracks media any more: the transport box was
        // removed with the uncurated work (2026-09-12), and the engine's media
        // providers went with the rest. The `media` collector still runs and
        // `ContextState.media` is still populated — a curated media OPTION
        // picks it up from there.
    }

    /// The Mind published a fresh option set. Store it and, when the visible
    /// controls actually changed (not just some sensed field the pills don't
    /// show), relayout the OPTION pills. The Mind republishes on every context
    /// change, so the signature guard keeps this from churning the bar.
    fn on_options(&mut self, options: options_engine::OptionSet) {
        let sig: Vec<(String, String)> = options
            .items
            .iter()
            .filter(|a| crate::options::is_surfaced_affordance(a))
            .map(|a| (a.id.to_string(), a.title.clone()))
            .collect();
        let changed = sig != self.options_sig;
        self.options = options;
        // A module offer has its own surface (the current-task pill), so it is
        // not in the surfaced signature above — reconcile it on every republish:
        // raise on offer, and reset a spent resolution when the Mind withdraws
        // (hyprsunset ran / the sun came back).
        self.sync_module();
        if changed {
            if !self.options_sig.is_empty() || !sig.is_empty() {
                info!(
                    "options: {} control(s) [{}]",
                    sig.len(),
                    sig.iter()
                        .map(|(id, _)| id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            self.options_sig = sig;
            // The OPTION pills are computed fresh in `options_pills()`; redraw
            // the topbar directly (the window-title guard in
            // `refresh_options_content` would skip a redraw when only the
            // controls changed).
            self.draw_options();
            // Re-hit-test the pointer against the NEW pill layout: an OPTION
            // pill is keyed by its index into the (just-changed) option set, so
            // without this a click without moving the mouse could fire the
            // wrong control. `options_update_hover` re-syncs from the stored
            // pointer position (and redraws the hover highlight if it moved).
            self.options_update_hover();
        }
    }

    /// The OPTION offers the topbar surfaces as pills (actionable controls +
    /// privacy/safety warnings), in the Mind's ranked order. The pill index and
    /// the click dispatch both key off this same list.
    pub(crate) fn surfaced_options(&self) -> Vec<&options_engine::Affordance> {
        self.options
            .items
            .iter()
            .filter(|a| crate::options::is_surfaced_affordance(a))
            .collect()
    }

    fn on_apps_loaded(&mut self, loaded: apps::LoadedApps) {
        let _perf = perf::APPS_LOADED.time();
        info!("app index ready: {} entries", loaded.entries.len());
        // Where the landing's time goes, step by step (logged when it is felt).
        let landed = Instant::now();
        let mut marks: Vec<(&str, u32)> = Vec::new();
        perf::mark("apps landing");
        let mut last = landed;
        let mut mark = |what: &'static str, marks: &mut Vec<(&str, u32)>| {
            let now = Instant::now();
            marks.push((what, now.duration_since(last).as_millis() as u32));
            last = now;
        };

        // Self-heal: every live box must own a grid slot. A box's slot can
        // only be created at fold time, so one lost to a transient (the
        // Recycle Bin's was, in the wild) meant the box was invisible
        // forever. Cheap, saves only when something was actually missing.
        let box_ids: Vec<String> = self
            .groups
            .groups()
            .iter()
            .map(|g| format!("group:{}", g.id))
            .collect();
        for gid in box_ids {
            if self.order.adopt(&gid) {
                info!("order: re-adopted boxless {gid}");
            }
        }

        // The common case: a summon-triggered rescan that changed nothing.
        // Swap in the fresh file index and re-rank, but skip the rebuild —
        // its wholesale icon re-upload + label-cache clear cost one long
        // frame that used to land as a visible cut in the open animation,
        // and the gesture drop below would cancel an innocent in-flight drag.
        if self.apps_fingerprint == Some(loaded.fingerprint) {
            debug!("app index unchanged; skipping rebuild");
            // An unchanged scan must STILL re-run pending-install
            // resolution: a scan can capture a fresh `.desktop` into the
            // fingerprint while its tile is still busy/held (the window
            // between the file materializing and the install's Done), and
            // once that fingerprint is stored every later scan lands here
            // — the resolve below the rebuild would never run again and
            // the tile stays "Installing…" forever on an idle-but-
            // unchanged index (the ASUS vlc, 2026-09-09; the #46 2 s
            // retry scans made the window a near-certainty). Cheap: a
            // filter over the pending tiles against the stored entries,
            // which an unchanged fingerprint guarantees are identical to
            // this scan's.
            if !self.pending_installs.is_empty() {
                self.resolve_pending_installs();
            }
            self.refilter();
            self.schedule_frame();
            return;
        }
        self.apps_fingerprint = Some(loaded.fingerprint);

        // Sort by descending launch frequency so the most-used entries
        // appear first in both the dock and the unfiltered grids. Ties
        // preserve the alphabetical order that comes from the indexer.
        let mut combined: Vec<(
            waverunner_core::index::AppEntry,
            apps::EntryKind,
            Vec<u8>,
            bool,
        )> = loaded
            .entries
            .into_iter()
            .zip(loaded.kinds)
            .zip(loaded.icons)
            .zip(loaded.placeholders)
            .map(|(((e, k), i), p)| (e, k, i, p))
            .collect();
        combined.sort_by_key(|(e, _, _, _)| std::cmp::Reverse(self.usage.count(&e.id)));
        let mut kinds = Vec::with_capacity(combined.len());
        let mut icons = Vec::with_capacity(combined.len());
        let mut placeholders = Vec::with_capacity(combined.len());
        self.entries = combined
            .into_iter()
            .map(|(e, k, i, p)| {
                kinds.push(k);
                icons.push(i);
                placeholders.push(p);
                e
            })
            .collect();
        // The apps' own colours and looks are kept by program, read from these
        // entries: at a start the colours were applied before the apps were in,
        // and an app opened after a restart had lost its own look (the pass of
        // 2026-10-27).
        mark("sort", &mut marks);
        crate::palette::exceptions_follow(&self.entries);
        // …and what an exception can reach in each app (`app_caps`).
        crate::app_caps::learn(&self.entries);
        self.kinds = kinds;
        self.placeholders = placeholders;
        self.base_len = self.entries.len();
        self.icon_layers = (0..self.base_len as u32).collect();
        // Resolve every icon-carrier asset once per scan.
        self.assets = apps::ICON_ASSETS
            .iter()
            .filter_map(|(id, _)| {
                let i = self.entries.iter().position(|e| &e.id == id)?;
                Some((id.to_string(), (i as u32, self.placeholders[i])))
            })
            .collect();

        // Record first-seen order (install date): new apps append at
        // the end of the grid, macOS-style. The very first sync seeds
        // the baseline in the current (usage) order.
        self.order.sync(
            self.entries
                .iter()
                .zip(&self.kinds)
                .filter(|(_, k)| **k == apps::EntryKind::App)
                .map(|(e, _)| e.id.as_str()),
        );
        // Which of the freshly-loaded entries are synthetic CLI tiles —
        // resolve must exclude them so a wrapped package matches its real
        // `.desktop`, not its placeholder.
        self.cli_ids = loaded.cli_ids.into_iter().collect();
        // A drag-to-install app that has now landed: reposition it into
        // its tile's slot and retire the tile (before the refilter below
        // reads the order).
        self.resolve_pending_installs();
        mark("side", &mut marks);

        // The Recycle Bin is a box entry (no icon of its own): its metal
        // can and its lid ride two extra layers past the entries, the lid
        // right after the can (`content` draws it at `layer + 1`).
        let figures = apps::take_figures();
        let figures_later = figures.is_none();
        let figures = figures.unwrap_or_else(apps::Figures::blank);
        mark("figures", &mut marks);
        if let Some((can, lid)) = figures.bin {
            self.bin_layer = icons.len() as u32;
            icons.push(can);
            icons.push(lid);
        }
        // The apps button's stencil: its plate cut by its squares while it
        // holds pins (`apps_icon`).
        self.apps_stencil = figures.stencil.map(|chain| {
            icons.push(chain);
            icons.len() as u32 - 1
        });
        // Golem Files' launcher: its folders, one layer each, for the hover.
        self.files_layer = figures.files.map(|figs| {
            let first = icons.len() as u32;
            icons.extend(figs);
            first
        });
        // The symbols of a lone app's actions (`app_actions.rs`).
        self.act_symbol_layer = figures.actions.map(|figs| {
            let first = icons.len() as u32;
            icons.extend(figs);
            first
        });
        self.pkg_layer_base = icons.len() as u32;
        let tail_used = self.icon_tail_used();
        // (The dock order is of the entries before this scan: the pins say
        // what the dock shows.)
        let first = self.icon_priority(true);
        match self.renderer.as_mut() {
            Some(renderer) => {
                renderer.set_icons(icons, tail_used, &first);
                mark("set-icons", &mut marks);
                // set_icons rebuilt the array: restore the package-hit
                // icons into its reserved tail, then the still-pending
                // install icons into theirs.
                self.upload_pkg_icons();
                mark("pkg-icons", &mut marks);
                self.reupload_pending_icons();
                mark("pending-icons", &mut marks);
                self.reupload_thumb_icons();
                mark("thumbs", &mut marks);
                self.reupload_min_thumbs();
                mark("min-thumbs", &mut marks);
            }
            None => self.pending_icons = Some(icons),
        }
        mark("icons", &mut marks);
        if figures_later {
            // The figures' layers are blank until the set is made off the loop.
            let fingerprint = self.apps_fingerprint;
            self.desktop_off_loop(apps::make_figures, move |app, made| {
                if app.apps_fingerprint == fingerprint {
                    app.figures_fill(made);
                } // (else: a newer set landed and brought its own)
            });
        }
        // Windows minimized before this daemon started (a restart, a crash)
        // were stranded with no tile to click: give them their tiles back.
        if !self.min_adopted {
            self.min_adopted = true;
            self.adopt_minimized();
        }
        mark("minimized", &mut marks);
        // Indices may have shifted: drop any armed click or in-flight drag,
        // rebuild the dock order, re-rank the query, re-resolve hover.
        self.gesture.pressed = None;
        self.gesture.dragging = None;
        self.recompute_dock_order();
        mark("order", &mut marks);
        // Entry indices just changed — re-match live windows to them.
        self.refresh_running();
        mark("running", &mut marks);
        self.recompute_removable();
        mark("removable", &mut marks);
        // A finished uninstall was held hidden until its `.desktop` left the
        // index; now that the rescan reflects the removal, drop the hold for
        // any id no longer present (a still-pending uninstall keeps its).
        self.uninstalling
            .retain(|id, _| self.entries.iter().any(|e| &e.id == id));
        // A module whose last program just left the index is no longer on,
        // and the system is told (`modules::switched`). Never on a
        // degenerate empty scan, which would switch every module off.
        if !self.installed_app_ids.is_empty() {
            self.modules_prune_switched();
        }
        // Boxes left with fewer than two members after uninstalls are
        // deleted (and their grid slot forgotten) so nothing undersized
        // lingers. Guarded against a degenerate empty scan wiping every box.
        //
        // A package dropped into a box placeholds its slot under the raw
        // attr until its build finishes (`resolve_pending_installs` then
        // swaps in the real app id via `replace_member`). That attr is not
        // an installed app id yet, so it must be exempted here — otherwise
        // the placeholder member is pruned on the first rescan after the
        // drop, before the (slow, or failed) rebuild ever resolves. A
        // box-destined pending tile renders *only* as that member
        // (`insert_pending_cells` claims no grid cell for it), so pruning it
        // orphans the tile: the package vanishes from the box, the grid, and
        // never reaches packages.list. Keep live pending attrs alive.
        let mut exists = self.installed_app_ids.clone();
        exists.extend(self.pending_installs.iter().map(|p| p.attr.clone()));
        if !self.installed_app_ids.is_empty() && self.groups.prune(&exists) {
            let live: std::collections::HashSet<String> = self
                .groups
                .groups()
                .iter()
                .map(|g| format!("group:{}", g.id))
                .collect();
            self.order.forget_dead_boxes(&live);
        }
        mark("groups", &mut marks);
        self.refilter();
        mark("refilter", &mut marks);
        // The app index just became available (or changed): re-measure the
        // notification rows so their icon hints resolve against it. The first
        // measure can run before the index loads (empty → monogram hints); this
        // recomputes and fires the resolver requests now that entries exist.
        if self.config.options.enabled {
            self.measure_notif();
            mark("notif", &mut marks);
        }
        // A just-installed app lands in the dock: bounce its icon in
        // (same as a launch), and if the dock was auto-hidden, flash it
        // into view for a beat so the arrival is seen, then let it hide.
        if let Some(app_id) = self.just_installed.take() {
            if let Some(idx) = self.entries.iter().position(|e| e.id == app_id) {
                self.bounce = Some((idx, Instant::now()));
            }
            if self.ui.target() == Target::Hidden {
                self.handle_command(Command::Show);
                self.schedule_hide_after(INSTALL_REVEAL);
            }
        }
        let total = landed.elapsed().as_millis();
        if total > 40 {
            let steps: Vec<String> = marks.iter().filter(|(_, ms)| *ms > 0).map(|(w, ms)| format!("{w} {ms}")).collect();
            info!("apps landing took {total} ms: {}", steps.join(", "));
        }
        self.schedule_frame();
    }

    /// The dock's figures, made off the loop after the index landed with
    /// blank layers for them (see `apps::Figures`): written into those layers.
    fn figures_fill(&mut self, made: apps::Figures) {
        let mut chains: Vec<(u32, Vec<u8>)> = Vec::new();
        if let Some((can, lid)) = made.bin {
            chains.push((self.bin_layer, can));
            chains.push((self.bin_layer + 1, lid));
        }
        if let (Some(layer), Some(chain)) = (self.apps_stencil, made.stencil) {
            chains.push((layer, chain));
        }
        for (first, figs) in [(self.files_layer, made.files), (self.act_symbol_layer, made.actions)] {
            if let (Some(first), Some(figs)) = (first, figs) {
                chains.extend(figs.into_iter().enumerate().map(|(i, chain)| (first + i as u32, chain)));
            }
        }
        match (self.renderer.as_mut(), self.pending_icons.as_mut()) {
            (Some(renderer), _) => {
                for (layer, chain) in &chains {
                    renderer.update_icon_layer(*layer, chain);
                }
            }
            // No GPU yet: they go into the set that waits for it. Dropped here,
            // their layers stayed blank until the next index, which at a start
            // is never: the 2013 MacBook Air's GPU opens over a second after
            // the index lands, and its dock had a bin with no bin on it (Max,
            // 2026-10-30), Golem Files with no folders, a lone app's actions
            // with no symbols.
            (None, Some(set)) => {
                for (layer, chain) in chains {
                    if let Some(slot) = set.get_mut(layer as usize) {
                        *slot = chain;
                    }
                }
            }
            (None, None) => {}
        }
        self.schedule_frame();
    }

    /// Re-rank entries against the current query, fanning matches into
    /// their sections best-first, with the top match overall
    /// auto-selected so Enter launches it. With a query, the Files
    /// section searches the whole home-tree file index (transient
    /// entries borrowing a generic icon); without one it shows the
    /// top-level home folders, most-used first.
    /// Whether entry `idx` is a catalog webapp that has NOT been installed
    /// (dragged to the grid) — those live in the Install section, not the
    /// grid. Installed webapps and all other apps return `false`.
    fn is_catalog_webapp(&self, idx: usize) -> bool {
        self.entries
            .get(idx)
            .and_then(|e| webapps::slug_of_id(&e.id))
            .is_some_and(|slug| !self.managed_webapps.contains(slug))
    }

    /// Whether the Apps grid (and Files) should render in their resting
    /// layout: no live query, or an icon was grabbed from the Install
    /// section (`install_drag_reset`) — the latter keeps the full grid on
    /// screen so the dragged install can be dropped on an exact slot even
    /// though the query is still live for the Install list itself.
    fn grid_resting(&self) -> bool {
        // (An app Shift took to its row lays the box out as a search does.)
        (self.search.query.is_empty() && self.search.focus.is_none() && self.search.focus_file.is_none() && self.search.deep.is_none())
            || self.install_drag_reset
    }

    /// Whether entry `idx` is an app whose uninstall is in flight — hidden
    /// from the grid and dock the instant it's dropped on the Install
    /// section, so it vanishes at once instead of lingering "Removing…"
    /// through the rebuild. Restored only if the rebuild fails.
    fn is_removing(&self, idx: usize) -> bool {
        self.entries
            .get(idx)
            .is_some_and(|e| self.uninstalling.contains_key(&e.id))
    }

    /// Whether entry `idx` is a catalog webapp marked as a storefront
    /// recommendation (shown on an empty query).
    fn is_recommended_webapp(&self, idx: usize) -> bool {
        self.entries
            .get(idx)
            .and_then(|e| webapps::slug_of_id(&e.id))
            .is_some_and(|slug| self.webapp_recommended.contains(slug))
    }

    /// The home walk of a scan landed (after its apps): the search's file
    /// index, and the Files section when it is showing.
    fn on_files_loaded(&mut self, files: Vec<apps::FileEntry>, opened: crate::file_search::Opened) {
        self.file_index = files;
        self.file_opened_merge(opened);
        if !self.grid_resting() {
            self.refilter();
            self.schedule_frame();
        }
    }

    fn refilter(&mut self) {
        perf::mark("refilter");
        // (With an Install "More" open the selection stays on its cell —
        // the plate's place, or what the keys walked to — through the
        // refilters its icons bring.)
        let more_open = self.search.pkg_more_for.is_some() && self.search.pkg_more_for.as_deref() == Some(self.search.query.as_str());
        let kept_sel: Option<String> = more_open
            .then(|| self.search.selected.and_then(|at| self.flat_to_pos(at)))
            .flatten()
            .and_then(|(s, i)| self.entries.get(*self.search.visible[s].get(i)?))
            .map(|e| e.id.clone());
        // Snapshot the Apps cells' animated display positions (by
        // entry id — indices won't survive the rebuild) so the new
        // list can pick them up seamlessly below.
        let old_slide: Vec<(String, f32)> = self.search.visible[content::SECTION_APPS]
            .iter()
            .enumerate()
            .filter_map(|(i, &e)| {
                let d = self.apps_slide.get(i).copied()?;
                Some((self.entries.get(e)?.id.clone(), d))
            })
            .collect();
        // Drop the previous refilter's transient entries.
        self.truncate_transients();
        // THE TERMINAL ("./", `term.rs`): the box is a tab's screen; nothing
        // is searched. (Left: the next `./` begins with the field again.)
        if !self.term_on() {
            self.term.direct = false;
        }
        if self.term_on() {
            self.search.visible = Default::default();
            self.search.controls.clear();
            self.apps_slide.clear();
            self.search.selected = None;
            self.search.chosen = false;
            self.scroll.reset_sections();
            self.term_sync();
            self.update_hover();
            self.schedule_frame();
            return;
        }

        let searching = !self.search.query.is_empty();
        // The grid rests either on an empty query or while an icon is being
        // dragged out of Install (query still live for the Install list).
        let resting_grid = self.grid_resting();
        // A flip into or out of the resting layout reshuffles the grid
        // wholesale — the carry-over glide must skip it, and the Apps page
        // resets like entering/leaving a search.
        let grid_flip = resting_grid != self.prev_resting_grid;
        self.prev_resting_grid = resting_grid;
        let names: Vec<&str> = self.entries.iter().map(|e| e.name.as_str()).collect();
        let ranked = self.search.matcher.rank(&self.search.query, &names);
        perf::mark("ranked");
        let mut visible: [Vec<usize>; content::N_SECTIONS] = Default::default();
        // Install-section catalog-webapp hits, ranked by the live query. On
        // an empty query only the recommended few show; any webapp surfaces
        // once its name is searched.
        for &idx in &ranked {
            if self.kinds.get(idx) == Some(&apps::EntryKind::App)
                && self.is_catalog_webapp(idx)
                && (searching || self.is_recommended_webapp(idx))
            {
                visible[content::SECTION_INSTALL].push(idx);
            }
        }
        // Grid apps (real, non-catalog): a live search ranks them; a resting
        // grid shows them all in install/manual order (arranged below from
        // `self.order`), so a query held only for the Install list — the
        // drag-from-Install reset — still shows the whole grid to drop onto.
        let grid_ranked = if resting_grid && searching {
            self.search.matcher.rank("", &names)
        } else {
            ranked
        };
        for idx in grid_ranked {
            // The Files section is a live listing of the home root,
            // built below — File entries add nothing here.
            if self.kinds.get(idx) == Some(&apps::EntryKind::App)
                && !self.is_catalog_webapp(idx)
                && !self.is_removing(idx)
            {
                visible[content::SECTION_APPS].push(idx);
            }
        }
        // Blend the webapp hits with the ranked package hits into the one
        // Install list: searching puts webapp name-matches first; the empty-
        // query storefront spreads the few recommendations among the programs.
        {
            let webapp_hits = std::mem::take(&mut visible[content::SECTION_INSTALL]);
            let pkgs = self.pkg_results();
            visible[content::SECTION_INSTALL] = if searching {
                let mut v = webapp_hits;
                v.extend(pkgs);
                v
            } else {
                blend_hits(webapp_hits, pkgs)
            };
        }
        perf::mark("install hits");
        self.group_minis.clear();
        // Every box gets a transient Group entry each refilter (indices
        // shift), used by both the grid and the dock; a box pinned to the
        // dock is hidden from the grid, like a pinned app.
        let group_cells = self.group_cells();
        perf::mark("grid");
        if !resting_grid {
            // (Nothing typed — an app Shift took to its row —: the home's.)
            visible[content::SECTION_FILES] = if self.search.deep.is_some() {
                Vec::new()
            } else if searching {
                let mut found = self.file_results();
                // (Then every file found, in Golem Files.)
                if !found.is_empty() {
                    found.push(self.show_all_cell());
                }
                found
            } else {
                self.home_listing()
            };
        } else {
            // Hide pinned apps from the grid when the search box is
            // empty — they're already visible on the dock. Grouped
            // apps live inside their box, not loose in the grid.
            visible[content::SECTION_APPS].retain(|&idx| {
                let id = &self.entries[idx].id;
                !self.pins.is_pinned(id)
                    && !self.groups.is_grouped(id)
                    && !self.install_notify.iter().any(|n| n.id == *id)
            });
            // A dissolved group can't stay open.
            if self
                .app_group
                .is_some_and(|g| g >= self.groups.groups().len())
            {
                self.app_group = None;
            }
            // Boxes and loose apps share one grid order: install date with
            // manual drags on top (new boxes take their target's slot;
            // unseen ids append at the end). The grid stays put even with a
            // box open — the magnified box draws as an overlay on top of it.
            {
                // Loose (dock-unpinned) boxes join the grid.
                let mut cells: Vec<usize> = group_cells
                    .iter()
                    .copied()
                    .filter(|&i| !self.pins.is_pinned(&self.entries[i].id))
                    .collect();
                cells.append(&mut visible[content::SECTION_APPS]);
                let ids: Vec<String> = cells.iter().map(|&i| self.entries[i].id.clone()).collect();
                self.order.sync(ids.iter().map(String::as_str));
                let by_id: std::collections::HashMap<&str, usize> = ids
                    .iter()
                    .map(String::as_str)
                    .zip(cells.iter().copied())
                    .collect();
                // Cascade over-full pages by the real capacity, counting
                // only visible ids (hidden pinned/grouped ids occupy no
                // cell) — a legacy flat order loads as one big page and
                // splits here; inserts can overfill a page. Skip before
                // the first configure — a degenerate 0-size layout would
                // shred the pages into capacity-1 confetti.
                if self.renderer.is_some() {
                    let settled = self.layout_at(self.ui.extent_of(Target::Open));
                    let sec = &settled.sections[content::SECTION_APPS];
                    // `cap`, not cols*rows: rows shrink to the content span
                    // for display, and normalizing by a shrunk (or cold-
                    // start empty) span shredded the stored pages — see
                    // `SectionLayout::cap`.
                    self.apps_cap = sec.cap.max(1);
                    self.order
                        .normalize(self.apps_cap, |id| by_id.contains_key(id));
                }
                // Page-major arrangement with display slots: each storage
                // page's visible members sit dense from its page start;
                // an under-full page keeps its tail gap on screen. Pages
                // whose members are all hidden are skipped entirely.
                let cap = self.apps_cap.max(1);
                let mut arranged: Vec<usize> = Vec::with_capacity(cells.len());
                let mut slots: Vec<usize> = Vec::with_capacity(cells.len());
                let mut page_map: Vec<usize> = Vec::new();
                for (sp, page) in self.order.pages().iter().enumerate() {
                    let members: Vec<usize> = page
                        .iter()
                        .filter_map(|id| by_id.get(id.as_str()).copied())
                        .collect();
                    if members.is_empty() {
                        continue;
                    }
                    let dp = page_map.len();
                    page_map.push(sp);
                    for (w, e) in members.into_iter().enumerate() {
                        arranged.push(e);
                        slots.push(dp * cap + w);
                    }
                }
                // Safety net: a cell sync somehow missed still shows.
                for &e in &cells {
                    if !arranged.contains(&e) {
                        slots.push(slots.last().map_or(0, |s| s + 1));
                        arranged.push(e);
                    }
                }
                // Packages installing in place ride the loose grid at
                // their drop slot until the real app replaces them.
                self.insert_pending_cells(&mut arranged, &mut slots);
                // ARRANGE APPS by use or by name (the Launcher page): the
                // grid shows them sorted, dense from the first cell; the
                // order by hand stays underneath as it was (a drag in the
                // grid takes the sorted one as the new order by hand —
                // `place_in_grid_at_slot`).
                let arrange = self.arrange_shown;
                if arrange != launcher_prefs::Arrange::Hand {
                    self.arrange_sorted(&mut arranged, arrange);
                    slots = (0..arranged.len()).collect();
                    page_map = (0..arranged.len().div_ceil(cap)).collect();
                }
                self.apps_page_map = page_map;
                self.apps_span = slots.last().map_or(0, |s| s + 1);
                self.apps_slots = slots;
                visible[content::SECTION_APPS] = arranged;
            }
            // The Files section: a live listing of `$HOME` itself
            // (everything but dotfiles).
            visible[content::SECTION_FILES] = self.home_listing();
        }
        // THE DEEP SEARCH ("/"): its shelves are the sections (a file's row
        // Shift made is gone once what is typed changed; the pill stays out).
        let deep = self.search.deep.is_some() && !resting_grid && !self.control_panel;
        if deep {
            if self.search.focus_file.as_ref().is_some_and(|f| f.typed != self.search.query) {
                self.search.focus_file = None;
            }
            self.search.open = true;
            visible = self.deep_results();
        }
        // One app left in a search: its actions follow it as cells of their
        // own (`app_actions.rs`) — in the deep search, only a file's row.
        if !deep || self.search.focus_file.is_some() {
            self.add_action_cells(&mut visible[content::SECTION_APPS], resting_grid);
        } else {
            // (A row that was — a file's, gone back to the shelves — goes.)
            self.search.actions = app_actions::Actions::default();
        }
        // Pinned filesystem paths render on the dock through transient
        // entries; an open directory stack lists its contents the same way.
        self.pinned_path_entries();
        self.rebuild_dir_stack();
        // So do minimized windows (id `min:<addr>`, one per window) —
        // recreated each refilter like the path pins, picked up by
        // `recompute_dock_order` below. See `minimized.rs`.
        self.minimized_entries();
        self.search.visible = visible;
        // THE SYSTEM ROW (Max, 2026-10-22: "mostrá los dos en una fila con
        // la etiqueta System, sin orden de prioridad ni tope — las que entren
        // en el ancho de la caja"): the settings AND the modules that match,
        // in ONE row, mixed — by how well each matched (a name that begins
        // so before a name that holds it before a keyword), the two kinds
        // taking turns at the same footing; no cap: as many as the row's
        // width holds (`content::controls_rects` leaves the rest out). The app
        // found stays the one selected, so the row is never in the way. Not
        // on the control panel, which searches its own field.
        let picked: Vec<(&'static str, bool)> = if self.control_panel || deep {
            Vec::new()
        } else {
            let q = &self.search.query;
            let side = |hits: Vec<(u8, &'static str)>, module: bool| {
                hits.into_iter().enumerate().map(move |(k, (rank, label))| (rank, k, label, module))
            };
            let mut both: Vec<(u8, usize, &'static str, bool)> = side(self.settings_panel().matching_ranked(q), false)
                .chain(side(self.modules_panel().matching_ranked(q), true))
                .collect();
            both.sort_by_key(|&(rank, k, _, module)| (rank, k, module));
            both.into_iter().map(|(_, _, label, module)| (label, module)).collect()
        };
        self.search.control_modules = picked.iter().map(|&(_, m)| m).collect();
        let controls: Vec<&'static str> = picked.into_iter().map(|(l, _)| l).collect();
        // The near layer's type (Max: "make the pills big as the nearest layer").
        let font = options::FONT_PX * self.options_scale() * panel::LAYER_SCALE[0];
        // Each pill keeps its English name (the click opens the page or the
        // module by it) and is measured as it is SHOWN: in the shell's
        // language, as the control panel names its pages (2026-12-13: a
        // Spanish search for "cámara" showed "Privacy" and "Photography").
        self.search.controls = controls
            .into_iter()
            .map(|label| {
                let shown = crate::i18n::tr(label);
                let w = match self.renderer.as_mut() {
                    Some(r) => r.measure_text(shown, font, options::TEXT_FONT),
                    None => options::est_text_w(shown, font),
                };
                (label, w)
            })
            .collect();
        self.search.control_lift = vec![0.0; self.search.controls.len()];
        // (The deep search's tabs: measured, one made for a type typed.)
        if deep {
            self.deep_tabs();
        }
        // Search results are a flat ranked list: dense identity slots. (A
        // resting grid keeps the paged slots built just above.)
        if !resting_grid {
            let n = self.search.visible[content::SECTION_APPS].len();
            self.apps_slots = (0..n).collect();
            self.apps_page_map.clear();
            self.apps_span = n;
            // …but a lone app's row and its recents' row (`app_actions.rs`).
            self.lone_slots();
        }
        // Boxes' entry indices just changed — re-resolve pinned dock items.
        self.recompute_dock_order();
        // Visual continuity: every surviving cell keeps its current
        // animated display position and eases to its new seat from
        // there — a rebuilt list never snaps icons, not even for the
        // one synchronous frame this refilter may draw. New entries
        // start at rest (their display slot).
        let vis = &self.search.visible[content::SECTION_APPS];
        let mut slide: Vec<f32> = (0..vis.len())
            .map(|i| self.apps_slots.get(i).copied().unwrap_or(i) as f32)
            .collect();
        if resting_grid && !grid_flip {
            // (Ranked search results churn per keystroke; gliding
            // between ranks would be noise, so carry-over is for the
            // loose grid and box views only.)
            for (i, &e) in vis.iter().enumerate() {
                if let Some(entry) = self.entries.get(e) {
                    // The just-dropped icon keeps its rest position (`i`)
                    // so it appears in the chosen cell — never glides in
                    // from where it was picked up.
                    if self.just_dropped.as_deref() == Some(entry.id.as_str()) {
                        continue;
                    }
                    if let Some(&(_, d)) = old_slide.iter().find(|(oid, _)| *oid == entry.id) {
                        slide[i] = d;
                    }
                }
            }
        }
        self.just_dropped = None;
        self.apps_slide = slide;
        self.search.chosen = false;
        self.search.selected = if resting_grid || self.flat_len() == 0 {
            None
        } else {
            // (A lone app stands in its row's middle: `app_actions.rs`.)
            Some(self.lone_anchor().unwrap_or(0))
        };
        if more_open {
            let flat = || self.search.visible.iter().flatten().copied();
            let kept = kept_sel.and_then(|id| flat().position(|e| self.entries.get(e).is_some_and(|en| en.id == id)));
            if let Some(at) = kept.or(self.search.more_at.filter(|&at| at < self.flat_len())) {
                self.search.selected = Some(at);
            }
        }
        if !resting_grid || grid_flip {
            // Entering / leaving the searched grid replaces the content
            // wholesale: start every section back at its first page.
            self.scroll.reset_sections();
            // (More opened on a later page of the row: the selection, and the
            // page it is on, stay; only the first page would hide it.)
            if more_open && self.renderer.is_some() {
                if let Some((s, cell)) = self.search.selected.and_then(|at| self.flat_to_pos(at)) {
                    let settled = self.layout_at(self.ui.extent_of(Target::Open));
                    let at = content::scroll_to_reveal(&settled.sections[s], cell);
                    self.scroll.per[s].target = at;
                    self.scroll.per[s].pos = at;
                }
            }
        } else {
            // A grid mutation (drop, rescan, box open/close, pin change)
            // must NOT yank the Apps view off the page the user is on —
            // a drop would otherwise teleport away from where it landed.
            // Other sections still reset; Apps only clamps to the
            // (possibly shrunken) page range.
            self.scroll.per[content::SECTION_INSTALL] = Default::default();
            self.scroll.per[content::SECTION_FILES] = Default::default();
            if self.renderer.is_some() {
                let settled = self.layout_at(self.ui.extent_of(Target::Open));
                let sec_l = &settled.sections[content::SECTION_APPS];
                let pages = self.apps_span.div_ceil(self.apps_cap.max(1)).max(1);
                let max_scroll = (pages - 1) as f32 * sec_l.page_len().max(1.0);
                let sec = &mut self.scroll.per[content::SECTION_APPS];
                sec.target = sec.target.clamp(0.0, max_scroll);
                sec.pos = sec.pos.clamp(0.0, max_scroll);
            }
        }
        self.update_hover();
        self.schedule_frame();
    }

    /// Append one transient entry, keeping the four parallel metadata
    /// arrays (`entries` / `kinds` / `placeholders` / `icon_layers`) in
    /// lockstep — the only way transients are added, so they can't
    /// desync. Returns the new entry's index.
    fn push_transient(
        &mut self,
        entry: AppEntry,
        kind: apps::EntryKind,
        placeholder: bool,
        layer: u32,
    ) -> usize {
        self.entries.push(entry);
        self.kinds.push(kind);
        self.placeholders.push(placeholder);
        self.icon_layers.push(layer);
        self.entries.len() - 1
    }

    /// Drop every transient entry (indices past `base_len`) — all four
    /// parallel arrays together.
    fn truncate_transients(&mut self) {
        self.entries.truncate(self.base_len);
        self.kinds.truncate(self.base_len);
        self.placeholders.truncate(self.base_len);
        self.icon_layers.truncate(self.base_len);
    }

    /// Hint shown centered in an empty Install section.
    fn install_hint(&self) -> &'static str {
        match self.pkg_state {
            PkgIndexState::Loading => i18n::tr("Indexing nixpkgs…"),
            PkgIndexState::Failed => i18n::tr("Package search unavailable"),
            PkgIndexState::Ready if self.search.query.is_empty() => {
                i18n::tr("Search to install from nixpkgs")
            }
            PkgIndexState::Ready if self.search.query.chars().count() < PKG_QUERY_MIN => {
                i18n::tr("Keep typing…")
            }
            // A live query with zero matches: the generic "No results".
            PkgIndexState::Ready => "",
        }
    }

    /// THE BOX'S ONE SELECTION (Max, 2026-10-27: "we have the pointer
    /// selection + the buttons selection, we need to make it one"): the
    /// pointer MOVING onto a cell takes it, and the keys go on from there
    /// until the pointer moves onto one again. Over nothing it stays where
    /// it was. Only the selection is drawn (`content::FrameInput::selected`).
    fn pointer_takes_selection(&mut self) {
        let Some(Hit::GridCell(s, i)) = self.hover else {
            return;
        };
        if self.control_panel || self.ui.target() != Target::Open {
            return;
        }
        let at = self.search.visible[..s].iter().map(Vec::len).sum::<usize>() + i;
        if at >= self.flat_len() {
            return;
        }
        self.search.keyed = false;
        self.search.chosen = true;
        if self.search.selected != Some(at) {
            self.search.selected = Some(at);
            self.actions_settle();
        }
    }

    /// Total selectable cells across all sections (flat keyboard order:
    /// Apps, Install, Files).
    fn flat_len(&self) -> usize {
        self.search.visible.iter().map(Vec::len).sum()
    }

    /// Map a flat selection index to (section, cell within section).
    fn flat_to_pos(&self, mut i: usize) -> Option<(usize, usize)> {
        for (s, list) in self.search.visible.iter().enumerate() {
            if i < list.len() {
                return Some((s, i));
            }
            i -= list.len();
        }
        None
    }

    /// Rebuild `dock_order`: pinned entries first (in pin order), then
    /// most-used non-pinned apps (entries are already usage-sorted).
    /// Folders never auto-fill the dock, but an explicit pin works.
    /// An icon-carrier asset's (texture layer, placeholder flag).
    pub(crate) fn asset(&self, id: &str) -> Option<(u32, bool)> {
        self.assets.get(id).copied()
    }

    /// The keys a window class may match this entry by, lowercased: its
    /// `StartupWMClass`, its desktop-file id and the id's last dotted
    /// segment (`org.mozilla.firefox` → `firefox`), and the exec's
    /// program basename. Only real apps can be running windows.
    /// Close every open window of app `id` (best effort) — used on uninstall
    /// so an app that's still open goes away with its package rather than
    /// lingering on screen (and in the running-dock zone) with nothing behind
    /// it.
    fn kill_app_windows(&self, id: &str) {
        let Some(idx) = self.entries.iter().position(|e| e.id == id) else {
            return;
        };
        if let Some(addrs) = self.running.get(&idx) {
            for addr in addrs {
                crate::hypr::close_window(addr);
            }
        }
    }

    fn app_match_keys(entry: &AppEntry, kind: apps::EntryKind) -> Vec<String> {
        // (A lone app's action cell is never a running window's.)
        if kind != apps::EntryKind::App || entry.id.starts_with(app_actions::PREFIX) {
            return Vec::new();
        }
        let mut keys: Vec<String> = Vec::new();
        let mut push = |s: &str| {
            let s = s.trim().to_lowercase();
            if !s.is_empty() && !keys.contains(&s) {
                keys.push(s);
            }
        };
        if let Some(wm) = &entry.startup_wm_class {
            push(wm);
        }
        push(&entry.id);
        if let Some(tail) = entry.id.rsplit('.').next() {
            push(tail);
        }
        // First shell token of Exec, minus any path, minus a trailing
        // extension (`/usr/bin/foo.sh` → `foo`). Not for a webapp: its Exec
        // starts with `seam`, and the key would hand every Seam browser window
        // to whichever webapp tile claimed it first. A webapp window carries
        // its own class (`webapp-<slug>` = its StartupWMClass and id).
        if let Some(prog) = entry
            .exec
            .split_whitespace()
            .next()
            .filter(|_| webapps::slug_of_id(&entry.id).is_none())
        {
            let base = prog.rsplit('/').next().unwrap_or(prog);
            push(base.split('.').next().unwrap_or(base));
        }
        keys
    }

    /// Rebuild [`Self::running`] from Hyprland's live window list, matching
    /// each window's class to a dock/grid app. Cheap and best-effort: no
    /// Hyprland ⇒ every app reads as not-running (plain launcher behavior).
    fn refresh_running(&mut self) {
        // class (lowercased) → entry index, from every real app once.
        let mut by_class: HashMap<String, usize> = HashMap::new();
        for (idx, (entry, &kind)) in self.entries.iter().zip(&self.kinds).enumerate() {
            for key in Self::app_match_keys(entry, kind) {
                by_class.entry(key).or_insert(idx);
            }
        }
        let mut running: HashMap<usize, Vec<String>> = HashMap::new();
        let mut parked = HashSet::new();
        for win in hypr::running_windows() {
            if let Some(&idx) = by_class.get(&win.class.to_lowercase()) {
                if win.parked {
                    parked.insert(win.address.clone());
                }
                running.entry(idx).or_default().push(win.address);
            }
        }
        self.parked_windows = parked;
        if running != self.running {
            self.running = running;
            // The unpinned-running dock zone depends on this set, so rebuild
            // the dock order (adds/removes ephemeral running icons + divider).
            self.recompute_dock_order();
            self.reconcile_install_notify();
            self.schedule_frame();
        }
    }

    /// Resolve each minimized window's corner badge — the icon texture layer
    /// of the app whose class matches the window, matched exactly as
    /// [`Self::refresh_running`] matches live windows to apps. `None` when the
    /// class (e.g. `?`) resolved to no indexed app, so the tile shows no badge
    /// (never a placeholder). Called from `recompute_dock_order`, which fires
    /// on every edge that could move the app set, its icon layers, or the
    /// minimized list.
    fn refresh_min_badges(&mut self) {
        if self.minimized.is_empty() {
            return;
        }
        // class (lowercased) → the app's icon texture layer, resolved once.
        let mut by_class: HashMap<String, u32> = HashMap::new();
        for (idx, (entry, &kind)) in self.entries.iter().zip(&self.kinds).enumerate() {
            let layer = self.icon_layers.get(idx).copied().unwrap_or(idx as u32);
            for key in Self::app_match_keys(entry, kind) {
                by_class.entry(key).or_insert(layer);
            }
        }
        for w in &mut self.minimized {
            w.badge_layer = by_class.get(&w.class.to_lowercase()).copied();
        }
    }

    /// A just-installed dock notify becomes "seen" the first time its app is
    /// running, and is dropped the first time a seen one has fully closed —
    /// unpinning it from the dock so the app returns to its grid slot.
    fn reconcile_install_notify(&mut self) {
        if self.install_notify.is_empty() {
            return;
        }
        let running_ids: HashSet<&String> = self
            .running
            .keys()
            .filter_map(|&i| self.entries.get(i).map(|e| &e.id))
            .collect();
        for n in &mut self.install_notify {
            if running_ids.contains(&n.id) {
                n.seen_running = true;
            }
        }
        let before = self.install_notify.len();
        self.install_notify
            .retain(|n| !n.seen_running || running_ids.contains(&n.id));
        if self.install_notify.len() != before {
            // One returned to the grid: rebuild the dock and unhide it.
            self.recompute_dock_order();
            self.refilter();
        }
    }

    /// Whether a dock notify's app is still installed — false once it has been
    /// uninstalled (webapp dropped from `managed_webapps`, package entry gone,
    /// or an uninstall in flight), so the dead temp-pin is dropped.
    fn notify_still_installed(&self, id: &str) -> bool {
        if self.uninstalling.contains_key(id) {
            return false;
        }
        if let Some(slug) = crate::webapps::slug_of_id(id) {
            return self.managed_webapps.contains(slug);
        }
        self.entries
            .iter()
            .zip(&self.kinds)
            .any(|(e, k)| e.id == id && *k == apps::EntryKind::App)
    }

    /// Arm a 3 s auto-hide after a notify pop-up: the dock only came up to
    /// flash "your app is ready", so it tucks itself away again.
    fn arm_notify_dock_hide(&mut self) {
        const NOTIFY_DOCK_DWELL: Duration = Duration::from_secs(3);
        self.notify_dock_hide_at = Some(Instant::now() + NOTIFY_DOCK_DWELL);
        let timer = Timer::from_duration(NOTIFY_DOCK_DWELL);
        if let Err(e) = self
            .loop_handle
            .insert_source(timer, |_, _, app: &mut App| {
                app.notify_dock_autohide();
                TimeoutAction::Drop
            })
        {
            warn!("failed to arm notify-dock hide timer: {e}");
        }
    }

    /// Fired ~3 s after a notify pop-up: hide the dock again, unless the user
    /// has engaged with it (expanded it, or the pointer is on it) or a newer
    /// notify pushed the deadline back.
    fn notify_dock_autohide(&mut self) {
        let Some(at) = self.notify_dock_hide_at else {
            return;
        };
        if Instant::now() < at {
            return; // a later notify extended the dwell; its own timer fires
        }
        self.notify_dock_hide_at = None;
        if self.ui.target() == Target::Dock
            && self.pointer_pos.is_none()
            && self.ui.apply(Command::Hide)
        {
            self.schedule_frame();
        }
    }

    /// The icon layers the dock shows at once — uploaded before the box's
    /// at a landing: the dock's entries (its order, or at a fresh scan the
    /// pins), its figures (the bin, the stencil, Files' and the actions'),
    /// then the carriers (the assets). On the 2013 MacBook Air the first 32
    /// by name went up first and the dock's own icons came in over the
    /// following frames (2026-10-29).
    fn icon_priority(&self, fresh: bool) -> Vec<u32> {
        let mut first: Vec<u32> = if fresh || self.dock_order.is_empty() {
            self.pins
                .pins()
                .iter()
                .filter_map(|id| self.entries.iter().position(|e| &e.id == id))
                .map(|i| i as u32)
                .collect()
        } else {
            self.dock_order.iter().map(|&i| i as u32).collect()
        };
        if self.bin_layer > 0 {
            first.extend([self.bin_layer, self.bin_layer + 1]);
        }
        first.extend(self.apps_stencil);
        if let Some(base) = self.files_layer {
            first.extend(base..self.pkg_layer_base);
        }
        first.extend(
            self.kinds
                .iter()
                .enumerate()
                .filter(|(_, k)| **k == apps::EntryKind::Asset)
                .map(|(i, _)| i as u32),
        );
        first
    }

    fn recompute_dock_order(&mut self) {
        self.dock_order.clear();
        // Drop any dock notify whose app is no longer installed (e.g.
        // uninstalled while it was still surfaced on the dock): its `.desktop`
        // may linger (a webapp returns to the catalog), so without this it
        // would stick to the dock as a dead icon that can't be launched or
        // removed.
        if !self.install_notify.is_empty() {
            self.install_notify = std::mem::take(&mut self.install_notify)
                .into_iter()
                .filter(|n| self.notify_still_installed(&n.id))
                .collect();
        }
        // A package installing onto the dock rides its `Package` transient
        // until the real app lands — allow that pin to match (below), while
        // other Package/File transient pins stay excluded.
        let dock_pending: std::collections::HashSet<String> = self
            .pending_installs
            .iter()
            .filter(|p| p.dock_slot.is_some())
            .map(|p| p.attr.clone())
            .collect();
        for pin_id in self.pins.pins() {
            // An uninstall in flight hides its pin at once (the app vanishes
            // from the dock the moment it's dropped on Install), restored
            // only if the rebuild fails.
            if self.uninstalling.contains_key(pin_id) {
                continue;
            }
            // A webapp that's been uninstalled (returned to the catalog) keeps
            // its materialized `.desktop`, so a stale pin would still match its
            // App entry and stick to the dock. A catalog webapp is never docked
            // — skip the pin so it can't ghost there. (`uninstall_webapp` drops
            // the pin outright; this is the belt-and-suspenders net.)
            if crate::webapps::slug_of_id(pin_id).is_some_and(|s| !self.managed_webapps.contains(s))
            {
                continue;
            }
            // Match a real App entry, a box's Group entry, or — for
            // filesystem pins only (path ids, home-strip `folder-<name>`
            // ids) — a File entry. Other pins never match File/Package
            // transients, or a stale pin for an uninstalled app would
            // ghost onto its same-named search result.
            let fs_pin = pin_id.starts_with('/') || pin_id.starts_with("folder-");
            let idx = self.entries.iter().zip(&self.kinds).position(|(e, k)| {
                &e.id == pin_id
                    && match k {
                        apps::EntryKind::App | apps::EntryKind::Group => true,
                        apps::EntryKind::File => fs_pin,
                        apps::EntryKind::Package => dock_pending.contains(pin_id),
                        apps::EntryKind::Asset => false,
                    }
            });
            if let Some(idx) = idx {
                if !self.dock_order.contains(&idx) {
                    self.dock_order.push(idx);
                }
            }
        }
        // macOS: a running app that isn't pinned rides the dock too, after
        // a divider, and vanishes when it quits. Entry order ≈ alphabetical
        // (entries are name-sorted), so the zone stays stable as unrelated
        // apps come and go rather than reshuffling.
        // The fixed trio closes the pinned part: Apps, Bin, Control panel.
        self.dock_user_pins = self.dock_order.len();
        for id in apps::DOCK_FIXED {
            let idx = self.entries.iter().zip(&self.kinds).position(|(e, k)| {
                e.id == id && matches!(k, apps::EntryKind::App | apps::EntryKind::Group)
            });
            if let Some(idx) = idx.filter(|i| !self.dock_order.contains(i)) {
                self.dock_order.push(idx);
            }
        }
        let pinned_count = self.dock_order.len();
        let mut running_unpinned: Vec<usize> = self
            .running
            .keys()
            .copied()
            .filter(|i| {
                self.kinds.get(*i) == Some(&apps::EntryKind::App)
                    && !self.dock_order.contains(i)
                    && !self.is_removing(*i)
            })
            .collect();
        running_unpinned.sort_unstable();
        // Freshly-installed notify apps sit in this same "in between" zone,
        // right after the divider (so they read as never-pinned): openable,
        // and gone once opened and closed. Placed first so the new app stands
        // out; skip any already pinned or already in the running zone.
        let mut zone: Vec<usize> = Vec::new();
        for n in &self.install_notify {
            let idx = self
                .entries
                .iter()
                .zip(&self.kinds)
                .position(|(e, k)| e.id == n.id && *k == apps::EntryKind::App);
            if let Some(idx) = idx {
                if !self.dock_order.contains(&idx) && !zone.contains(&idx) {
                    zone.push(idx);
                }
            }
        }
        for idx in running_unpinned {
            if !zone.contains(&idx) {
                zone.push(idx);
            }
        }
        // Minimized windows join the same ephemeral zone (macOS parks them
        // by the trash), after the running apps so that zone keeps its
        // stable alphabetical order. Within themselves: minimize order,
        // newest LAST, so a fresh minimize appends at the end instead of
        // reshuffling the row under the pointer. They are the tail of
        // `dock_order`, which is what lets `layout()` widen the dock to fit
        // them rather than clamp them off — `dock_min_count` records how
        // many landed (none while the launcher hides them, below).
        let mut min_count = 0usize;
        for w in &self.minimized {
            let id = minimized::entry_id(&w.addr);
            if let Some(idx) = self.entries.iter().position(|e| e.id == id) {
                if !zone.contains(&idx) {
                    zone.push(idx);
                    min_count += 1;
                }
            }
        }
        self.dock_min_count = min_count;
        self.dock_divider = (!zone.is_empty()).then_some(pinned_count);
        self.dock_order.extend(zone);
        // No truncation here — layout() honors the minimized tail (widening
        // the dock) and clamps only normal icons / the surface-width cap.
        // The tiles' corner badges depend on the app set + icon layers, both
        // of which this pass may have just moved — re-resolve them.
        self.refresh_min_badges();
    }

    /// Whether `pos` is outside the popup card entirely — the drop zone
    /// for a "try it" launch (a package dragged clear of the box).
    fn outside_card(&self, layout: &content::Layout, pos: (f32, f32)) -> bool {
        // The CARD's own edges, not the surface's. The two used to coincide
        // (the surface was the card plus its drag margins), until the surface
        // went full output width for the growing dock plate (2026-09-16):
        // from then on "outside" only fired within a margin of the SCREEN
        // edge, so a click beside the open box was read as inside it and
        // never dismissed it — only a click above did (Max, 2026-09-26).
        pos.0 < layout.card_x
            || pos.0 > layout.card_x + layout.card_w
            || pos.1 < layout.card_top
            || pos.1 > layout.card_top + layout.card_h
    }

    /// Drop a pointer position left stale above the collapsed dock.
    ///
    /// When our input region shrinks out from under a motionless cursor
    /// this Hyprland sends no `wl_pointer.leave` (verified quirk), so a
    /// cursor parked over the open card is still reported as being on the
    /// dock after it collapses. That suppresses both the auto-hide guard
    /// and intellihide's dodge (`pointer_pos.is_none()`), leaving the dock
    /// parked visible until a real mouse motion. On settle, if the last
    /// known pointer sits above the live input region, treat it as gone.
    fn reconcile_stale_pointer(&mut self) {
        let (Some((_, y)), Some(extent)) = (self.pointer_pos, self.input_extent) else {
            return;
        };
        let region_top = self.buffer_size.1 as f32 - extent as f32;
        if y >= region_top {
            return; // genuinely within the dock's live region
        }
        self.pointer_pos = None;
        self.hover = None;
    }

    /// What the pointer is over right now (`None` when outside).
    fn hover_at_pointer(&self) -> Option<Hit> {
        self.pointer_pos
            .and_then(|pos| {
                content::hit_test(
                    &self.current_layout(),
                    pos,
                    self.search.open,
                    &self.apps_slots,
                )
            })
            // On the panel only the dock band and the search pill are live
            // (the panel's own field takes clicks through `panel_click`);
            // so on an app's page (`page_click`).
            .filter(|h| !(self.control_panel || self.page_up()) || matches!(h, Hit::DockIcon(_) | Hit::SearchButton))
    }

    /// Recompute which item the pointer is over; redraw on change.
    fn update_hover(&mut self) {
        let hover = self.hover_at_pointer();
        if hover != self.hover {
            debug!(
                "hover: {:?} -> {:?} at {:?} (extent {})",
                self.hover,
                hover,
                self.pointer_pos,
                self.ui.extent()
            );
            self.hover = hover;
            // Dock name tooltip: (re)start the dwell when the pointer
            // lands on a dock icon, and wake once to draw it when the
            // dwell elapses (a stationary pointer emits no more frames).
            //
            // Once one name has shown, the dock is "warm" (Max, 2026-10-01:
            // looking for an app by name): every other icon's name shows at
            // once until the pointer leaves the dock.
            if matches!(hover, Some(Hit::DockIcon(_))) {
                if self.dock_names_warm {
                    self.dock_hover_since = Instant::now().checked_sub(DOCK_TOOLTIP_DELAY);
                } else {
                    self.dock_hover_since = Some(Instant::now());
                    let timer = Timer::from_duration(DOCK_TOOLTIP_DELAY);
                    if let Err(e) = self
                        .loop_handle
                        .insert_source(timer, |_, _, app: &mut App| {
                            if app.dock_tooltip().is_some() {
                                app.dock_names_warm = true;
                            }
                            app.schedule_frame();
                            TimeoutAction::Drop
                        })
                    {
                        warn!("cannot arm dock-tooltip timer: {e}");
                    }
                }
            } else {
                self.dock_hover_since = None;
                // Off the dock band altogether: the names go cold again.
                let layout = self.current_layout();
                let on_dock = self.pointer_pos.is_some_and(|p| layout.on_dock(p));
                if !on_dock {
                    self.dock_names_warm = false;
                }
            }
            // Hover-switch (Max, 2026-10-13: "si hay un grupo abierto y yo
            // hover en otro, se abre automáticamente"): with a box open,
            // gliding the pointer onto ANOTHER group or pinned folder — on
            // the dock or in the grid — opens that one in its place, no
            // click needed. Anything else under the pointer leaves the open
            // box alone: it stays until it is closed.
            if self.stack_open() && self.gesture.dragging.is_none() && self.box_drag.is_none() {
                if let Some(hit) = hover {
                    let other = match self.hit_box_target(hit) {
                        Some(BoxTarget::Group(g)) => self.open_box_group() != Some(g),
                        Some(BoxTarget::Dir(id)) => {
                            self.dir_stack.as_ref().map(|ds| ds.id.as_str()) != Some(id.as_str())
                        }
                        None => false,
                    };
                    if other {
                        self.activate_hit(hit);
                    }
                }
            }
            self.schedule_frame();
        }
        self.apply_cursor();
    }

    /// Reflect what's under the pointer in its cursor: the pointing hand
    /// over anything clickable, a grabbing hand mid-drag, the arrow
    /// otherwise. One request per change (cursor-shape-v1; a compositor
    /// without the protocol just keeps its default cursor).
    fn apply_cursor(&mut self) {
        let Some(device) = &self.cursor_device else {
            return;
        };
        let shape = if self.gesture.dragging.is_some() || self.box_drag.is_some() {
            Shape::Grabbing
        } else if self.hover.is_some() {
            Shape::Pointer
        } else {
            Shape::Default
        };
        if self.cursor_now != Some(shape) {
            device.set_shape(self.enter_serial, shape);
            self.cursor_now = Some(shape);
        }
    }

    /// The dock slot whose name tooltip should show: the hovered dock
    /// icon, but only once the pointer has dwelt [`DOCK_TOOLTIP_DELAY`].
    fn dock_tooltip(&self) -> Option<usize> {
        match self.hover {
            Some(Hit::DockIcon(slot))
                if self
                    .dock_hover_since
                    .is_some_and(|t| t.elapsed() >= DOCK_TOOLTIP_DELAY) =>
            {
                Some(slot)
            }
            _ => None,
        }
    }

    /// The box a click would open, if any (a group folder or a pinned
    /// directory). Used to switch boxes in one click while one is open.
    fn hit_box_target(&self, hit: Hit) -> Option<BoxTarget> {
        let group_of = |idx: usize| {
            self.entries
                .get(idx)
                .and_then(|e| e.id.strip_prefix("group:"))
                .and_then(|gid| self.groups.index_by_id(gid))
                .map(BoxTarget::Group)
        };
        match hit {
            Hit::DockIcon(slot) => {
                let &idx = self.dock_order.get(slot)?;
                match self.kinds.get(idx)? {
                    // The Recycle Bin opens in a file window: no box.
                    apps::EntryKind::Group
                        if self
                            .entries
                            .get(idx)
                            .is_some_and(|e| groups::is_trash(&e.id)) =>
                    {
                        None
                    }
                    apps::EntryKind::Group => group_of(idx),
                    apps::EntryKind::File => {
                        let e = self.entries.get(idx)?;
                        let path = e.description.clone()?;
                        std::fs::metadata(&path)
                            .ok()?
                            .is_dir()
                            .then(|| BoxTarget::Dir(e.id.clone()))
                    }
                    _ => None,
                }
            }
            Hit::GridCell(s, i) if s == content::SECTION_APPS => {
                let idx = self.search.visible[s].get(i).copied()?;
                (self.kinds.get(idx) == Some(&apps::EntryKind::Group))
                    .then(|| group_of(idx))
                    .flatten()
            }
            _ => None,
        }
    }

    /// Resolve a hit to an action: launch an entry or toggle the search box.
    fn activate_hit(&mut self, hit: Hit) {
        // While a box is open, the grid behind is just context. Clicking a
        // *different* folder switches straight to it (the open_* call below
        // replaces the current box in one click); clicking the open box's
        // own icon toggles it shut; any other click just dismisses it.
        if self.stack_open() {
            let target = self.hit_box_target(hit);
            let same = match &target {
                Some(BoxTarget::Group(g)) => self.open_box_group() == Some(*g),
                Some(BoxTarget::Dir(id)) => {
                    self.dir_stack.as_ref().map(|ds| ds.id.as_str()) == Some(id.as_str())
                }
                None => false,
            };
            if same || (target.is_none() && !matches!(hit, Hit::OpenBoxCell(_))) {
                self.close_group();
                return;
            }
            // A different box (target is Some): fall through to open it.
        }
        match hit {
            Hit::DockIcon(slot) => {
                if let Some(&entry_idx) = self.dock_order.get(slot) {
                    // (Animated icons off: no icon turns as it is clicked.)
                    let moves = self.icons_move();
                    // Seam's compass turns once round as it is clicked.
                    if moves && self.entries.get(entry_idx).is_some_and(|e| e.id == compass_icon::SEAM_ID) {
                        self.compass.click();
                        self.dirty = true;
                    }
                    // WhatsApp's plate and phone turn round, each its own way.
                    if moves && self.entries.get(entry_idx).is_some_and(|e| e.id == whatsapp_icon::WHATSAPP_ID) {
                        self.whatsapp.click();
                        self.dirty = true;
                    }
                    if moves && self.entries.get(entry_idx).is_some_and(|e| e.id == youtube_icon::YOUTUBE_ID) {
                        self.youtube.click();
                        self.dirty = true;
                    }
                    if moves && self.entries.get(entry_idx).is_some_and(|e| e.id == ytmusic_icon::YTMUSIC_ID) {
                        self.ytmusic.click();
                        self.dirty = true;
                    }
                    if moves && self.entries.get(entry_idx).is_some_and(|e| e.id == discord_icon::DISCORD_ID) {
                        self.discord.click();
                        self.dirty = true;
                    }
                    if moves && self.entries.get(entry_idx).is_some_and(|e| e.id == spotify_icon::SPOTIFY_ID) {
                        self.spotify.click();
                        self.dirty = true;
                    }
                    if moves && self.entries.get(entry_idx).is_some_and(|e| e.id == google_icon::GOOGLE_ID) {
                        self.google.click();
                        self.dirty = true;
                    }
                    if moves && self.entries.get(entry_idx).is_some_and(|e| e.id == chrome_icon::CHROME_ID) {
                        self.chrome.click();
                        self.dirty = true;
                    }
                    // Golem Files' folders wave, back one first.
                    if moves && self.entries.get(entry_idx).is_some_and(|e| e.id == crate::filer::APP_ID) {
                        self.files_hover.click();
                        self.dirty = true;
                    }
                    // A minimized window's tile: the click asks the PLUGIN to
                    // put the window back, and nothing else — the tile leaves
                    // only on the plugin's confirming `min-del`, never here
                    // (single source of truth; a failed restore keeps the
                    // window reachable). See `minimized.rs`.
                    if let Some(addr) = self
                        .entries
                        .get(entry_idx)
                        .and_then(|e| e.id.strip_prefix("min:"))
                        .map(str::to_owned)
                    {
                        self.restore_minimized(&addr);
                        return;
                    }
                    // A pinned box opens its folder as a stack above the dock
                    // (the same magnified box, anchored to the icon); an app
                    // launches.
                    if self.kinds.get(entry_idx) == Some(&apps::EntryKind::Group) {
                        // The Recycle Bin opens a trash view (its FreeDesktop
                        // trash contents), not an empty folder.
                        if self
                            .entries
                            .get(entry_idx)
                            .is_some_and(|e| groups::is_trash(&e.id))
                        {
                            // The bin opens in a file window (Max, 2026-10-15:
                            // "click on the directory on files, not a box").
                            // A bin never used yet has no folders: made, it opens empty.
                            let bin = filer::bin_root();
                            for dir in [bin.clone(), bin.with_file_name("info")] {
                                if let Err(e) = std::fs::create_dir_all(&dir) {
                                    warn!("recycle bin: {}: {e}", dir.display());
                                }
                            }
                            self.filer_open(bin);
                            return;
                        }
                        if let Some(g) = self
                            .entries
                            .get(entry_idx)
                            .and_then(|e| e.id.strip_prefix("group:"))
                            .and_then(|gid| self.groups.index_by_id(gid))
                        {
                            self.open_dock_folder(g);
                        }
                        return;
                    }
                    // A pinned directory opens its content stack the same
                    // way (a pinned plain file falls through and opens).
                    if self.kinds.get(entry_idx) == Some(&apps::EntryKind::File) {
                        let dir = self.entries.get(entry_idx).and_then(|e| {
                            let path = e.description.clone()?;
                            std::fs::metadata(&path)
                                .ok()?
                                .is_dir()
                                .then(|| (e.id.clone(), path))
                        });
                        if let Some((id, path)) = dir {
                            self.open_dir_stack(id, path);
                            return;
                        }
                    }
                    self.activate(entry_idx, LaunchFrom::Dock);
                }
            }
            Hit::GridCell(s, i) => {
                if let Some(entry_idx) = self.search.visible[s].get(i).copied() {
                    // Ctrl+click in the deep search: picked to act on together.
                    if self.search.deep.is_some() && self.modifiers.ctrl && self.kinds.get(entry_idx) == Some(&apps::EntryKind::File) {
                        self.deep_mark(entry_idx);
                        return;
                    }
                    // Files-section folders launch like anything else:
                    // xdg-open hands them to the file manager. Boxes in
                    // the Apps grid open in place.
                    if self.kinds.get(entry_idx) == Some(&apps::EntryKind::Group) {
                        let g = self
                            .entries
                            .get(entry_idx)
                            .and_then(|e| e.id.strip_prefix("group:"))
                            .and_then(|gid| self.groups.index_by_id(gid));
                        if let Some(g) = g {
                            self.open_group(g);
                        }
                        return;
                    }
                    // An app to install (a package, a catalog webapp): its
                    // page takes the box (`pkg_page.rs`).
                    if s == content::SECTION_INSTALL && self.page_open(entry_idx) {
                        return;
                    }
                    self.activate(entry_idx, LaunchFrom::Box);
                }
            }
            Hit::Control(i) if self.term_on() => self.term_click(i),
            Hit::Control(i) if self.search.deep.is_some() => self.deep_tab(i),
            Hit::Control(i) => {
                if let Some(&(label, _)) = self.search.controls.get(i) {
                    // (What was typed: folding what opens goes back to it.)
                    let typed = self.search.query.clone();
                    if self.search.control_modules.get(i).copied().unwrap_or(false) {
                        self.search.open = false;
                        self.search.query.clear();
                        self.refilter();
                        self.show_module(label);
                    } else {
                        self.open_control(label);
                    }
                    self.panel_opened_from_search(typed);
                }
            }
            Hit::SearchButton => {
                // On the control panel the search searches the settings.
                if self.control_panel {
                    self.search.open = !self.search.open;
                    if !self.search.open {
                        self.search.query.clear();
                    }
                    self.panel_search();
                    return;
                }
                self.search.open = !self.search.open;
                if !self.search.open {
                    self.search.query.clear();
                    self.refilter();
                }
                self.schedule_frame();
            }
            // Click a filled box slot to launch it; an empty slot is inert
            // (the box stays open — only a click outside it closes it).
            // Which tool it counts as follows where the box is standing:
            // grown into the open card it's part of the box, floating above
            // the dock (a dock folder / pinned directory) it's the dock.
            Hit::OpenBoxCell(k) => {
                let from = if self.ui.target() == Target::Open {
                    LaunchFrom::Box
                } else {
                    LaunchFrom::Dock
                };
                if let Some(idx) = self.open_box_member_idx(k) {
                    self.activate(idx, from);
                }
            }
        }
    }

    /// Close whatever of the shell's is open that takes the keyboard for
    /// itself — fast launch or the quick controls (and the box of a setting
    /// with them), the clipboard's box and its dictionary, a module's box.
    /// Returns whether anything was. (The boxes that open under the pointer
    /// on the bar are not these: they go when the pointer does.)
    fn close_what_is_open(&mut self) -> bool {
        let mut any = false;
        if self.fast.open {
            self.close_fast_launch();
            any = true;
        }
        if self.clip.dict_open {
            self.close_dict();
            any = true;
        }
        if self.clip.expanded {
            self.close_clip_box();
            any = true;
        }
        if self.module_box_open {
            self.close_module_box();
            any = true;
        }
        any
    }

    /// Get out of the way. From the open box, retreat to the dock first
    /// so it rests a beat there before hiding (the rest-then-hide timer
    /// finishes the job); from the dock, hide outright — unless nothing
    /// overlaps the zone, where intellihide keeps the dock parked.
    fn dismiss(&mut self) {
        self.colours_preview_check(true);
        // A dock stack (group or directory) closes with the launcher.
        self.dock_stack = None;
        self.dir_stack = None;
        if self.ui.target() == Target::Open {
            self.handle_command(Command::Collapse);
            return;
        }
        // The dock's spot is free — park visible instead of hiding. The
        // doc above always claimed this; nothing enforced it, so launching
        // an app tucked the dock away whether or not the new window ever
        // took its place (Max, 2026-09-13).
        //
        // It has to be answered HERE, at the moment of the hide, not only
        // where that hide was armed: a launch arms one while the window is
        // still the full-size tile it is only passing through, and Golem
        // pseudotiles it clear a breath later (`sync_solitary_pseudo`).
        //
        // `zone_free` is only ever true with intellihide on, so the dock
        // still hides outright when the feature is off; the stage and the
        // overview own the whole screen, and hide it regardless.
        if self.zone_free && !self.dock_suppressed() {
            debug!("dismiss: zone free → dock parks visible");
            // (The box went with no animation: the input region it had
            // would stay, a tall strip over the windows taking clicks.)
            self.sync_input_region();
            return;
        }
        self.handle_command(Command::Hide);
    }

    /// Launch an entry by index; its icon plays a bounce (macOS launch
    /// feedback), then the card gets out of the way. `from` decides what a
    /// running app means — see [`LaunchFrom`].
    fn activate(&mut self, index: usize, from: LaunchFrom) {
        // (A file opened from the deep search: its tabs lit were used.)
        if self.search.deep.is_some() && self.kinds.get(index) == Some(&apps::EntryKind::File) {
            self.deep_used();
        }
        // The Install row's "More": the rest of what the query found joins it.
        if self.entries.get(index).is_some_and(|e| e.id == install::PKG_MORE_ID) {
            self.pkg_more_open();
            return;
        }
        // "Show all in Files" (`deep_search.rs`): the search in Golem Files.
        if self.entries.get(index).is_some_and(|e| e.id == deep_search::SHOW_ALL_ID) {
            if self.search.deep.is_some() {
                self.deep_show_all();
            } else {
                let words = file_search::parse(&self.search.query).all_or_words();
                self.files_show_all(&words, None);
            }
            return;
        }
        // One of the lone app's actions (`app_actions.rs`).
        if let Some(n) = self.action_of(index) {
            self.run_app_action(n);
            return;
        }
        // …and its recents: a page comes up in its window.
        if self.lone_recent(index) {
            self.run_recent(index);
            return;
        }
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        // Packages aren't launchable — installing is a drag to the Apps
        // section, not a click. The one exception is a failed
        // drag-to-install tile: clicking it retries the install.
        if self.kinds.get(index) == Some(&apps::EntryKind::Package) {
            let attr = entry.id.clone();
            self.retry_failed_install(&attr);
            return;
        }
        // The Settings gear launches nothing: it opens the configuration
        // panel — the main card, emptied (see `panel.rs`).
        // The Modules tile opens the same card as the modules' field.
        if entry.id == apps::MODULES_ID {
            self.toggle_modules();
            return;
        }
        if entry.id == apps::CONTROL_PANEL_ID {
            self.toggle_control_panel();
            return;
        }
        // Nor does the Apps button: it opens (or closes) the apps grid.
        if entry.id == apps::APPS_GRID_ID {
            self.toggle_apps_grid();
            return;
        }
        // Catalog webapps aren't launched by a click either — like packages,
        // "try" is a drag out of the box and install is a drag to the grid.
        if self.is_catalog_webapp(index) {
            return;
        }
        let (exec, id) = (entry.exec.clone(), entry.id.clone());
        let needs_terminal = entry.needs_terminal;
        // macOS dock model, and only on the dock: a running app activates
        // (focus its most-recently-used window) instead of launching a
        // duplicate. Ctrl-click forces a fresh instance (macOS's Cmd+click
        // / New Window), falling through to the launch path below — as do
        // the right/middle-click arms, and *every* launch out of the box:
        // you went looking for an app there, so you get one.
        // A webapp opens a fresh window only when asked to: a plain relaunch
        // just focuses the one it has (Seam's focus can't raise a window on
        // Wayland — the dock activates it instead), so its new instance is
        // Seam's `-golem-new` flag (Max, 2026-10-01: the box and the
        // right-click open a new instance for webapps too).
        let one_window = webapps::slug_of_id(&id).is_some();
        let force_new = self.modifiers.ctrl || self.force_new_instance || from == LaunchFrom::Box;
        // Appended AFTER the URL: a Seam that predates the flag takes the
        // first argument after the slug as the page, so a flag there loaded
        // "-golem-new" into the running window ("server not found").
        let exec = if one_window && force_new { webapps::new_window_exec(&exec) } else { exec };
        // An app the owner set to open on the fast graphics card.
        let exec = self.gpu_exec(&id, exec);
        if !force_new {
            // A window on screen wins; when every window of the app is
            // minimized, the click restores one (focusing a parked window
            // would only expose the hidden minimized workspace).
            let windows = self.running.get(&index);
            let visible = windows.and_then(|w| w.iter().find(|a| !self.parked_windows.contains(*a)));
            let parked = windows.and_then(|w| w.first()).filter(|a| self.parked_windows.contains(*a));
            if visible.is_none() {
                if let Some(addr) = parked.cloned() {
                    info!("activating running app {id} -> restoring minimized {addr}");
                    self.usage.increment(&id);
                    if self.interactive {
                        self.begin_keyboard_handback(KbSurface::Launcher, None);
                        surface::set_interactive(&self.layer, false);
                        self.interactive = false;
                    }
                    self.restore_minimized(&addr);
                    self.dismiss();
                    return;
                }
            }
            if let Some(addr) = visible.cloned() {
                info!("activating running app {id} -> window {addr}");
                self.usage.increment(&id);
                if self.interactive {
                    // The keyboard follows the pick, handed over once our
                    // layer has let go of it (a focus now is refused under
                    // our grab).
                    self.begin_keyboard_handback(KbSurface::Launcher, Some(addr.clone()));
                    surface::set_interactive(&self.layer, false);
                    self.interactive = false;
                } else {
                    hypr::focus_window(&addr);
                }
                self.dismiss();
                return;
            }
        }
        if let Err(e) = launch::launch(&exec, needs_terminal, &self.config.launch.terminal) {
            error!("launch failed for {id}: {e:#}");
        }
        // (A file the box opened: in the system's record, first in file
        // search — `file_search.rs`.)
        if self.kinds.get(index) == Some(&apps::EntryKind::File) {
            self.file_opened_from_box(&id);
        }
        self.launched(index);
    }

    /// What follows a launch of entry `index` (the app, or one of its
    /// actions — `app_actions.rs`): it counts as a use, the keyboard goes
    /// to its window, its icon hops and the box goes.
    fn launched(&mut self, index: usize) {
        if let Some(id) = self.entries.get(index).map(|e| e.id.clone()) {
            self.usage.increment(&id);
        }
        // Hand keyboard focus to the launched app: drop our exclusive grab
        // now (before its window maps) — the keyboard goes back where the
        // user is until then — and focus the app's window the moment it
        // opens (`on_window_opened`; slow starters especially).
        self.focus_launched = Some(Instant::now());
        if self.interactive {
            self.begin_keyboard_handback(KbSurface::Launcher, None);
            surface::set_interactive(&self.layer, false);
            self.interactive = false;
        }
        self.bounce = Some((index, Instant::now()));
        self.schedule_frame();
        let timer = Timer::from_duration(BOUNCE_DURATION);
        if let Err(e) = self
            .loop_handle
            .insert_source(timer, |_, _, app: &mut App| {
                app.dismiss();
                TimeoutAction::Drop
            })
        {
            warn!("failed to arm launch-hide timer: {e}");
            self.dismiss();
        }
    }

    /// Push keyboard interactivity and the pointer input region to the
    /// compositor whenever the targeted rest state changes. The input
    /// region covers the *target* rect immediately so the dock/popup is
    /// interactive without waiting for the slide to finish.
    fn sync_surface_state(&mut self) {
        // A FRESH CARD NEXT TIME IT RISES — whenever the box closes, into the
        // dock or off the screen (Max, 2026-10-30: "el dock se tiene que
        // resetear cuando se cierra, siempre": an app's page was still up when
        // the box came back from the dock).
        if self.ui.target() != Target::Open {
            self.scroll.reset_sections();
            // (The dock under the pointer keeps its hover through a configure.)
            if self.ui.target() == Target::Hidden {
                self.hover = None;
            }
            self.search.open = false;
            // (An app Shift took to its row goes back to the box's own; Quick
            // Look of one of its recents goes with the box.)
            self.search.shifted = None;
            self.box_peek_close();
            // (A row Shift made — an app's or a file's — goes with the box.)
            let file_row = self.search.focus_file.take().is_some();
            let deep = self.search.deep.take().is_some();
            // (An app's page goes with the box, and an Install "More" opened.)
            self.search.page = None;
            self.page_mix = 0.0;
            self.search.pkg_more_for = None;
            if self.search.focus.take().is_some() || file_row || deep {
                self.refilter();
            }
        }
        // A found file's row goes as the box folds to the dock, too (an
        // action collapses it: nothing typed would bring the row back).
        if self.ui.target() != Target::Open && self.search.focus_file.take().is_some() {
            self.box_peek_close();
            self.refilter();
        }
        // …and so does the deep search, with what it picked.
        if self.ui.target() != Target::Open && self.search.deep.take().is_some() {
            self.search.query.clear();
            self.refilter();
        }
        if self.ui.target() == Target::Open {
            self.scroll.reset_sections();
            // open_at is set only when expand was triggered by a scroll gesture
            // (in on_scroll), so keyboard Toggle has no cooldown.
        }
        // The search only lives while the popup is open. (The box's terminal
        // stays drawn while the box goes down — it swapped to the apps' grid
        // on the way: Max, "it blinks" — and empties once it is down:
        // `term_fade_check`.)
        if self.ui.target() != Target::Open && !self.search.query.is_empty() {
            if self.term_on() {
                self.term_fade_start();
            } else {
                self.search.query.clear();
                self.search.open = false;
                self.refilter();
            }
        }
        // FAST LAUNCH holds the keyboard whatever the dock does under it (a
        // dock auto-hiding mid-launch released it: the typing went to the
        // window behind).
        let interactive = self.ui.wants_keyboard() || self.fast.open || self.game_mode_up();
        if interactive != self.interactive {
            if interactive {
                // Grabbing the keyboard for type-to-search steals it from
                // whatever window has it; the close hands it back — to the
                // window the user is on at CLOSE time (begin_keyboard_handback).
                self.cancel_keyboard_handback(KbSurface::Launcher);
                self.kb_left_to_user = false;
                debug!("grab keyboard");
                surface::set_interactive(&self.layer, true);
            } else {
                // We-initiated close: arm the hand-back, THEN release. An
                // explicit target armed by the caller (an app activation)
                // stands; a window the user already chose while we were open
                // keeps the keyboard.
                let armed = self.keyboard_handback_armed(KbSurface::Launcher);
                if !armed && !std::mem::take(&mut self.kb_left_to_user) {
                    self.begin_keyboard_handback(KbSurface::Launcher, None);
                }
                surface::set_interactive(&self.layer, false);
            }
            self.interactive = interactive;
        }

        self.sync_input_region();
    }

    /// Hand the keyboard back when `surface` lets go of it. Call right BEFORE
    /// releasing the grab: to `to`, or — `None` — to the last focused window of
    /// the workspace the user is on NOW, read here, at close time.
    ///
    /// Why a hand-back at all (Max, 2026-09-26: *"when i close it, it does not
    /// return KB focus. i have to move to another workspace and come back"*):
    /// Hyprland 0.55.4 leaves the keyboard on NOTHING when a layer lets go of
    /// it, and drops a plain focus of the window it still remembers (upstream
    /// fix 271b0d1eb4, in 0.56). The old answer — re-focus the window we opened
    /// over, bounced through a neighbour — failed on every one-window workspace
    /// and yanked back to the origin after a workspace switch. The compositor
    /// confirms the release with a keyboard `leave` on our surface, which
    /// completes the hand-back ([`Self::complete_keyboard_handback`]); a grace
    /// timer completes it if no leave ever comes.
    pub(crate) fn begin_keyboard_handback(&mut self, surface: KbSurface, to: Option<String>) {
        // `None` = "the window the user is on at close time": read by the
        // worker when it runs the job (see `hypr::KbWorker`), not here on the
        // event loop.
        debug!("keyboard hand-back armed ({surface:?}) → {to:?}");
        let since = Instant::now();
        self.kb_handback = Some(KbHandback { surface, to, since });
        let timer = Timer::from_duration(KB_HANDBACK_GRACE);
        let _ = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if app.kb_handback.as_ref().is_some_and(|h| h.since == since) {
                debug!("keyboard hand-back ({surface:?}): no leave within {KB_HANDBACK_GRACE:?}, completing");
                app.complete_keyboard_handback(surface);
            }
            TimeoutAction::Drop
        });
    }

    /// The compositor took the keyboard off `surface`: give it to the window
    /// the close chose (on an empty workspace, nowhere — correct there).
    pub(crate) fn complete_keyboard_handback(&mut self, surface: KbSurface) {
        if !self.keyboard_handback_armed(surface) {
            return;
        }
        let Some(h) = self.kb_handback.take() else {
            return;
        };
        debug!("keyboard hand-back ({surface:?}) queued → {:?}", h.to);
        self.kb_worker.hand_back(h.to);
    }

    /// Whether a hand-back from `surface` is already on its way.
    pub(crate) fn keyboard_handback_armed(&self, surface: KbSurface) -> bool {
        self.kb_handback
            .as_ref()
            .is_some_and(|h| h.surface == surface)
    }

    /// `surface` took the keyboard (again): nothing is owed to a window.
    pub(crate) fn cancel_keyboard_handback(&mut self, surface: KbSurface) {
        // Whatever is still queued for a window is stale now: a surface of
        // ours has the keyboard again.
        self.kb_worker.invalidate();
        if self.keyboard_handback_armed(surface) {
            self.kb_handback = None;
        }
    }

    /// Size the pointer input region to whatever is currently visible,
    /// not just the target rest point: while a hide slides the dock down
    /// the still-visible bar must keep taking input (so returning to it
    /// re-summons), and once it settles the region must shrink back to
    /// the reveal strip. Run every frame while animating *and* on target
    /// change, since the visible extent moves between those.
    fn sync_input_region(&mut self) {
        // GAME MODE's library: the whole surface (it covers the screen).
        if self.game_mode_up() {
            let full = self.buffer_size.1;
            if self.input_extent != Some(full) || self.input_inset != Some(0) {
                match surface::set_input_extent(&self.compositor, &self.layer, self.buffer_size, full, 0) {
                    Ok(()) => {
                        self.input_extent = Some(full);
                        self.input_inset = Some(0);
                    }
                    Err(e) => warn!("failed to set input region: {e:#}"),
                }
            }
            return;
        }
        let mut extent = self
            .ui
            .extent_of(self.ui.target())
            .max(self.ui.extent())
            .round() as u32;
        if self.ui.target() == Target::Hidden
            && self.config.input.edge_reveal
            && !self.dock_suppressed()
        {
            extent = extent.max(self.config.input.edge_reveal_px);
        }
        // While a box floats above the dock, extend the input region to cover
        // the full surface so the pointer can reach the box without leaving.
        // FAST LAUNCH too: its icons, and a click away that closes it.
        if self.stack_open() || self.fast.open {
            extent = extent.max(self.buffer_size.1);
        }
        // A SIDE dock: a strip down its edge, `extent` deep, as long as the
        // card (the resting plate, or the box).
        if self.dock_side() != launcher_prefs::Side::Bottom {
            self.sync_side_input_region(extent);
            return;
        }
        // The surface is full output width, but the plate is centered and only
        // as wide as its content (grown for minimized tiles). Inset the region
        // to the plate's own bounds so the transparent sides stay click-through
        // to windows behind the dock — the plate width is cached from the last
        // layout. While a box is open the plate gathers to the box; fall back
        // to the box width then. A DRAG_MARGIN_X floor keeps the resting bar's
        // grab margins.
        let plate_w = if self.fast.open {
            self.buffer_size.0 as f32 // the bubble's click-away covers it all
        } else if self.dock_basin_w < 1.0 {
            self.config.window.width as f32 * self.icon_scale()
        } else if self.stack_open() {
            // The box, or a dock wider than it (it grows to fit its icons).
            (self.config.window.width as f32 * self.icon_scale()).max(self.dock_basin_w)
        } else {
            self.dock_basin_w
        };
        let surface_w = self.buffer_size.0 as f32;
        let inset = (((surface_w - plate_w) / 2.0).max(0.0).round() as u32)
            .min((self.buffer_size.0 / 2).saturating_sub(1)); // keep a positive-width region
        if self.input_extent != Some(extent) || self.input_inset != Some(inset) {
            match surface::set_input_extent(&self.compositor, &self.layer, self.buffer_size, extent, inset) {
                Ok(()) => {
                    self.input_extent = Some(extent);
                    self.input_inset = Some(inset);
                }
                Err(e) => warn!("failed to set input region: {e:#}"),
            }
        }
    }

    /// Mark the scene damaged. Draws immediately when no frame callback
    /// is in flight; otherwise the damage is coalesced onto the pending
    /// callback, so redraw rate never exceeds the display refresh no
    /// matter how fast input events arrive.
    /// Physical pixels per logical pixel for one of our surfaces: the
    /// output's fractional scale once the compositor has said it, else the
    /// integer `render_scale` supersample (also the whole story without the
    /// fractional-scale protocol).
    /// The compositor's scale for the screen a surface is on, in the 1/120
    /// steps the fractional-scale protocol speaks (None without Hyprland).
    fn compositor_scale_hint(&self, kind: fractional::SurfaceKind) -> Option<f32> {
        use fractional::SurfaceKind;
        let screen = match kind {
            SurfaceKind::Options => self.bar_screen_name(),
            SurfaceKind::Files(_) => return None,
            _ => self.dock_screen_name(),
        };
        let scale = hypr::monitor_info(screen.as_deref()).ok()?.scale as f32;
        (scale >= 1.0).then(|| (scale * 120.0).round() / 120.0)
    }

    pub(crate) fn surface_scale(&self, kind: fractional::SurfaceKind) -> f32 {
        use fractional::SurfaceKind;
        // A file window's scale and size are its own.
        if let SurfaceKind::Files(id) = kind {
            let fallback = self.config.desktop.render_scale.max(1) as f32;
            let (scale, (w, h)) = self.filer.scale_of(id, fallback);
            let long = w.max(h);
            return if long == 0 {
                scale
            } else {
                scale.min(renderer::MAX_TEXTURE_SIDE as f32 / long as f32)
            };
        }
        let (fs, fallback) = match kind {
            SurfaceKind::Dock => (&self.dock_fscale, self.config.window.render_scale),
            SurfaceKind::Options => (&self.options_fscale, self.config.options.render_scale),
            SurfaceKind::Deck => (&self.deck_fscale, self.config.options.render_scale),
            SurfaceKind::Desktop => (&self.desktop_fscale, self.config.desktop.render_scale),
            SurfaceKind::DesktopTop => (&self.desktop_top.fscale, self.config.desktop.render_scale),
            SurfaceKind::Card => (&self.card_fscale, self.config.options.render_scale),
            SurfaceKind::Files(_) => return 1.0, // answered above
        };
        let fallback = fallback.max(1) as f32;
        // Until the compositor has said this surface's scale, the fallback
        // is the compositor's own for the screen (one read, cached per
        // turn), not the integer one: the first frame comes out at the
        // right scale and the scale event that follows changes nothing —
        // five surfaces each drew twice at start before (2026-10-29).
        let scale = match fs.as_ref().and_then(fractional::SurfaceScale::known) {
            Some(known) => known,
            None => self.compositor_scale_hint(kind).unwrap_or(fallback),
        };
        // Never a framebuffer past the device's texture limit: at a 300 %
        // screen the dock asked for 8640×2991 and wgpu panicked in
        // Surface::configure (MacBook, 2026-10-03). Past the cap the
        // compositor's viewport stretches a slightly softer buffer instead.
        let (w, h) = match kind {
            SurfaceKind::Dock => self.buffer_size,
            SurfaceKind::Options => self.options_size,
            SurfaceKind::Deck => self.deck_size,
            SurfaceKind::Desktop => self.desktop_size,
            SurfaceKind::DesktopTop => self.desktop_top.size,
            SurfaceKind::Card => self.card_size,
            SurfaceKind::Files(_) => (0, 0),
        };
        let long = w.max(h);
        if long == 0 {
            return scale;
        }
        scale.min(renderer::MAX_TEXTURE_SIDE as f32 / long as f32)
    }

    /// The compositor changed a surface's preferred scale (first report, or
    /// the output's scale changed): resize its framebuffer to the new
    /// physical size and redraw. A surface not configured yet picks the
    /// scale up in its configure instead.
    pub(crate) fn rescale_surface(&mut self, kind: fractional::SurfaceKind) {
        use fractional::{physical, SurfaceKind};
        let scale = self.surface_scale(kind);
        if let SurfaceKind::Files(id) = kind {
            let (_, (w, h)) = self.filer.scale_of(id, scale);
            if w == 0 || h == 0 {
                return;
            }
            // (Its zooms are the field's and the places' icons': drawn
            // inside it, not in how big a logical pixel is.)
            if let Some(renderer) = self.filer_renderer(id) {
                renderer.set_scale(scale);
                renderer.resize(physical(w, scale), physical(h, scale));
            }
            if let Some(fs) = self.filer.scale_slot(id) {
                fs.set_logical_size(w, h);
            }
            self.filer_relayout(id);
            return;
        }
        let (size, renderer, fs) = match kind {
            SurfaceKind::Dock => (self.buffer_size, self.renderer.as_mut(), &self.dock_fscale),
            SurfaceKind::Options => (self.options_size, self.options_renderer.as_mut(), &self.options_fscale),
            SurfaceKind::Deck => (self.deck_size, self.deck_renderer.as_mut(), &self.deck_fscale),
            SurfaceKind::Desktop => (
                self.desktop_size,
                self.desktop_renderer.as_mut(),
                &self.desktop_fscale,
            ),
            SurfaceKind::DesktopTop => (
                self.desktop_top.size,
                self.desktop_top.renderer.as_mut(),
                &self.desktop_top.fscale,
            ),
            SurfaceKind::Card => (self.card_size, self.card_renderer.as_mut(), &self.card_fscale),
            SurfaceKind::Files(_) => return, // done above
        };
        let (w, h) = size;
        let Some(renderer) = renderer else {
            return;
        };
        if w == 0 || h == 0 {
            return;
        }
        renderer.set_scale(scale);
        renderer.resize(physical(w, scale), physical(h, scale));
        if let Some(fs) = fs {
            fs.set_logical_size(w, h);
        }
        match kind {
            SurfaceKind::Dock => {
                self.dirty = true;
                self.schedule_frame();
            }
            SurfaceKind::Options => self.draw_options(),
            SurfaceKind::Deck => self.draw_deck(),
            SurfaceKind::Desktop => {
                // The cell grid is sized in logical px, so only the pixels
                // change — but the input region is re-sent with the draw.
                self.relayout_desktop();
            }
            SurfaceKind::DesktopTop => self.request_desktop_top_draw(),
            SurfaceKind::Card => self.request_card_draw(),
            SurfaceKind::Files(_) => {}
        }
    }

    fn schedule_frame(&mut self) {
        if self.renderer.is_none() {
            debug!("frame requested before first configure; deferring");
            return;
        }
        self.dirty = true;
        if !self.frame_pending {
            self.last_frame = None; // waking from idle: don't count idle time as dt
            self.draw();
        }
    }

    /// One vertical-scroll step of `value` axis units.
    ///
    /// Hidden with the pointer on the reveal strip, scrolling up summons
    /// the dock (the compositor keeps our stale pointer focus when the
    /// dock hides under a parked cursor, so this — not a re-enter — is
    /// the recovery path). Docked, the wheel is the expand gesture, so
    /// one continuous scroll rides Hidden → Dock → Open. Open, it pages
    /// the grid (down = next, up = previous) and never collapses the
    /// popup — dismissal is Escape / pointer-leave / toggle only.
    fn on_scroll(&mut self, value: f64) {
        // The box's terminal (`term.rs`): back in the tab's history.
        if self.ui.target() == Target::Open && self.term_wheel(value) {
            return;
        }
        // FAST LAUNCH spans the whole surface: a scroll anywhere is not a
        // reach for the dock.
        if self.fast.open {
            // (But a setting's box under it pages its pictures by the wheel,
            // as the dock's box does.)
            if self.fast.boxed.is_some() && self.quick.tiles_wheel(value) {
                self.schedule_frame();
            }
            return;
        }
        // A drag in flight owns paging (the clamped edge bands): wheel
        // events mid-drag — real or a trackpad's spurious axis noise —
        // must not wrap-cycle the pages out from under the drag.
        if self.gesture.dragging.is_some() || self.box_drag.is_some() {
            return;
        }
        // An open box (grid box or dock stack) captures scroll to page its
        // members, whatever the card state (a dock stack opens over the bar).
        if self.stack_open() {
            self.box_page_scroll(value);
            return;
        }
        let target = self.ui.target();
        // Beside a SIDE dock the vertical wheel runs along the column: it
        // slides an overflowing dock's pins, and pages the open box; the
        // open/close gesture is the side-scroll (`side_scroll`).
        if self.dock_side() != launcher_prefs::Side::Bottom && target != Target::Open {
            let layout = self.current_layout();
            if let (Some(ov), Some(pos)) = (layout.dock_overflow, self.pointer_pos) {
                if layout.on_dock(pos) {
                    let slot_px = layout.dock_slots.get(ov.apps_slot).map_or(44.0, |r| r.h.max(1.0));
                    self.dock_pin_target = (self.dock_pin_target + value as f32 / slot_px).clamp(0.0, ov.max_off);
                    self.dock_hscroll_at = Some(Instant::now());
                    self.schedule_frame();
                }
            }
            return;
        }
        match target {
            Target::Hidden | Target::Dock => {
                // While hidden, only in-strip scroll may summon (stale
                // focus can also deliver events from anywhere the open
                // card used to be — a scroll there belongs to the window
                // beneath).
                if target == Target::Hidden && !self.pointer_on_reveal_strip() {
                    return;
                }
                self.scroll.accum += value;
                let mut toward_open = self.scroll.accum;
                if self.config.input.natural_scroll {
                    toward_open = -toward_open;
                }
                if toward_open <= -SCROLL_THRESHOLD {
                    self.scroll.accum = 0.0;
                    if target == Target::Dock {
                        // Mark that expand was triggered by scroll so the
                        // bleed-through events are eaten until the gesture
                        // ends (AxisStop clears this).
                        self.scroll.open_at = Some(Instant::now());
                        self.handle_command(Command::Expand);
                    } else {
                        // No bleed cooldown: the rest of the gesture
                        // should keep accumulating toward Expand.
                        self.handle_command(Command::Show);
                    }
                } else if toward_open >= SCROLL_THRESHOLD {
                    // Scrolling away from expand: nothing to do, just
                    // keep the accumulator bounded.
                    self.scroll.accum = 0.0;
                }
            }
            Target::Open => {
                if self
                    .scroll
                    .open_at
                    .is_some_and(|t| t.elapsed() < EXPAND_BLEED_COOLDOWN)
                {
                    return;
                }
                // Page the section under the pointer (each scrolls
                // independently). An open box was already handled above.
                // The control panel: the wheel moves through its layers.
                if self.control_panel {
                    self.panel_wheel(value);
                    return;
                }
                // A lone app's recents turn their own pages.
                if self.recents_wheel(value) {
                    return;
                }
                // The deep search's tabs turn theirs.
                if self.deep_tabs_wheel(value) {
                    return;
                }
                if let Some(section) = self
                    .pointer_pos
                    .and_then(|pos| content::section_at(&self.current_layout(), pos))
                {
                    self.page_scroll(section, value);
                }
            }
        }
    }

    /// Whether the pointer is on the edge-reveal strip (the bottom
    /// `edge_reveal_px` of the surface). False when edge reveal is off.
    fn pointer_on_reveal_strip(&self) -> bool {
        if !self.config.input.edge_reveal {
            return false;
        }
        // Beside a side dock: the strip down its edge.
        let strip = self.config.input.edge_reveal_px as f32;
        match self.dock_side() {
            launcher_prefs::Side::Left => return self.pointer_pos.is_some_and(|(x, _)| x <= strip),
            launcher_prefs::Side::Right => {
                let w = self.buffer_size.0 as f32;
                return self.pointer_pos.is_some_and(|(x, _)| x >= w - strip);
            }
            launcher_prefs::Side::Bottom => {}
        }
        let strip_top = self.buffer_size.1 as f32 - self.config.input.edge_reveal_px as f32;
        self.pointer_pos.is_some_and(|(_, y)| y >= strip_top)
    }

    /// Whether the pointer is over a stretch of the dock's edge another
    /// screen goes on across (`dock_screen.rs`: a touch there is told apart
    /// before it calls).
    fn pointer_on_shared(&self) -> bool {
        let along = match self.dock_side() {
            launcher_prefs::Side::Bottom => self.pointer_pos.map(|(x, _)| f64::from(x)),
            _ => self.pointer_pos.map(|(_, y)| f64::from(y)),
        };
        along.is_some_and(|a| self.dock_screens.shared.iter().any(|&(lo, hi)| a >= lo && a < hi))
    }

    /// Horizontal scroll: pages the section under the pointer.
    /// (Untestable in the dev VM — its virtual pointer has no horizontal
    /// axis; verify on real hardware.)
    fn on_hscroll(&mut self, value: f64) {
        if self.fast.open {
            // A setting's box under it: a side-scroll (two fingers sideways
            // on a touchpad) turns its pictures' pages, as it does the dock's
            // box (Max, 2026-10-14: "el scroll debería ser hacia los lados").
            if self.fast.boxed.is_some() && self.quick.tiles_wheel(value) {
                self.schedule_frame();
            }
            return;
        }
        // Mid-drag wheel events must not page (see `on_scroll`).
        if self.gesture.dragging.is_some() || self.box_drag.is_some() {
            return;
        }
        // Beside a side dock the side-scroll opens and closes it.
        if self.dock_side() != launcher_prefs::Side::Bottom {
            self.side_scroll(value);
            return;
        }
        // On an overflowing dock a side-scroll slides the pins' window:
        // icons come out of the overflow tile one way, go back the other.
        let layout = self.current_layout();
        if let (Some(ov), Some(pos)) = (layout.dock_overflow, self.pointer_pos) {
            if layout.on_dock(pos) {
                let slot_px = layout.dock_slots.get(ov.apps_slot).map_or(44.0, |r| layout.slot_span(r).1.max(1.0));
                self.dock_pin_target = (self.dock_pin_target + value as f32 / slot_px).clamp(0.0, ov.max_off);
                self.dock_hscroll_at = Some(Instant::now());
                self.schedule_frame();
                return;
            }
        }
        if self.ui.target() == Target::Open && !self.control_panel {
            if self.stack_open() {
                self.box_page_scroll(value);
            } else if self.recents_wheel(value) {
                // (A lone app's recents turn their own pages.)
            } else if let Some(section) = self
                .pointer_pos
                .and_then(|pos| content::section_at(&self.current_layout(), pos))
            {
                self.page_scroll(section, value);
            }
        }
    }

    /// Accumulate wheel scroll toward a page turn of `section` (the
    /// pager's threshold + cooldown: one notch nudges, a deliberate
    /// scroll turns one page, a fast flick can't spin the wheel).
    fn page_scroll(&mut self, section: usize, value: f64) {
        if let Some(dir) = self.scroll.per[section].wheel(value) {
            info!("wheel page turn: section {section} dir {dir}");
            self.page_by(section, dir, true);
        }
    }

    /// Slide one section's grid a page in `dir` (+1 = next, -1 =
    /// previous): wheel paging wraps cyclically, drag paging clamps at
    /// the ends (see [`pager::Pager::turn`]).
    fn page_by(&mut self, section: usize, dir: i64, wrap: bool) {
        // Use the SETTLED (full-extent) layout: mid-open-animation the
        // current layout has a tiny viewport and a bogus page count.
        let settled = self.layout_at(self.ui.extent_of(Target::Open));
        let sec_layout = &settled.sections[section];
        let page_w = sec_layout.page_len().max(1.0);
        if self.scroll.per[section].turn(dir, wrap, sec_layout.n_pages, page_w) {
            self.update_hover();
            self.schedule_frame();
        }
    }

    fn handle_key_event(&mut self, keysym: Keysym, utf8: Option<&str>) {
        // THE CAPTURE TOOL holds the keyboard while something is chosen.
        if self.capture_takes_key(keysym) {
            self.capture_key(keysym);
            return;
        }
        // GAME MODE's library holds it while it is on the screen.
        if self.game_mode_up() {
            self.game_key(keysym);
            return;
        }
        // A file window with the keyboard is a window like any other: its
        // keys are its own.
        if let Some(id) = self.filer.keys {
            self.filer_key(id, keysym, utf8);
            return;
        }
        // The card's input box, search or name being typed in takes every key.
        if self.card_typing() {
            self.card_key(keysym, utf8);
            return;
        }
        // A phone's name being typed in its Configure box takes every key.
        if self.desktop_config_typing() {
            self.desktop_config_key(keysym, utf8);
            return;
        }
        // A field of the Colours setting being typed in takes every key.
        if self.colours_typing() {
            self.colours_type(keysym, utf8);
            return;
        }
        // A desktop icon's name being typed takes every key.
        if self.desktop.rename.is_some() {
            self.desktop_key(keysym, utf8);
            return;
        }
        // …and while the desktop holds the keyboard, its shortcuts.
        if self.desktop.keys {
            self.desktop_shortcut(keysym);
            return;
        }
        // FAST LAUNCH holds the keyboard while its bubble is up.
        if self.fast.open {
            self.fast_key(keysym, utf8);
            return;
        }
        // The clipboard "define a word" panel grabs the keyboard while open, so
        // its search field consumes every key before the launcher's shortcuts.
        if self.clip.dict_open {
            self.dict_key(keysym, utf8);
            return;
        }
        // The open history box holds the keyboard too (type-to-search), so it
        // takes every key next — Escape there gives it back.
        if self.clip.expanded {
            self.clip_key(keysym, utf8);
            return;
        }
        // The phone pill's box holds it while it is open: its menu's keys.
        if self.phone_box_keys() {
            self.phone_box_key(keysym, utf8);
            return;
        }
        // The gear box's Wi-Fi and Bluetooth pages hold it the same way: a
        // password, a search, a new name.
        if self.gear_wants_keys() {
            if self.modifiers.ctrl && matches!(keysym, Keysym::v | Keysym::V) {
                self.paste();
            } else if !self.modifiers.ctrl {
                self.gear_key(keysym, utf8);
            }
            return;
        }
        // The sleep timer's time being typed on its banner pill.
        if self.timer_pill_editing() {
            self.timer_pill_key(keysym, utf8);
            return;
        }
        // The terminal's own (`term.rs`): Enter sends, and a program on the
        // whole screen takes every key (before the box's own Ctrl keys).
        if self.term_key(keysym, utf8) {
            return;
        }
        // Ctrl+Plus/Minus cycles icon size through 4 levels.
        if self.modifiers.ctrl {
            match keysym {
                Keysym::equal | Keysym::plus | Keysym::KP_Add => {
                    self.icon_size = (self.icon_size + 1).min(content::ICON_SCALES.len() - 1);
                    self.apply_icon_size_change();
                    return;
                }
                Keysym::minus | Keysym::KP_Subtract => {
                    self.icon_size = self.icon_size.saturating_sub(1);
                    self.apply_icon_size_change();
                    return;
                }
                // …and Ctrl+0 puts it back as shipped, as on the bar and
                // the desktop (Max, 2026-10-10).
                Keysym::_0 | Keysym::KP_0 => {
                    self.icon_size = 1;
                    self.apply_icon_size_change();
                    return;
                }
                _ => {}
            }
        }
        // Ctrl+V pastes the clipboard into the query.
        if self.modifiers.ctrl && matches!(keysym, Keysym::v | Keysym::V) {
            self.paste();
            return;
        }
        // An open setting on the control panel takes the keys that walk and
        // pick its choices (with none open, they are the card's as ever).
        if self.control_panel
            && matches!(
                keysym,
                Keysym::Left
                    | Keysym::Right
                    | Keysym::Up
                    | Keysym::Down
                    | Keysym::Tab
                    | Keysym::ISO_Left_Tab
                    | Keysym::Return
                    | Keysym::KP_Enter
                    | Keysym::space
            )
            && self.panel_keys(keysym, false)
        {
            return;
        }
        // An app's page (`pkg_page.rs`) takes the keys that walk its buttons
        // and leave it; a letter typed goes back to the results and types.
        if self.page_up() {
            if self.page_key(keysym) {
                return;
            }
            if utf8.is_some_and(|t| !t.is_empty() && !t.chars().all(char::is_control)) {
                self.page_close();
            }
        }
        // The lone app's pills (`app_actions.rs`) take the keys that walk
        // onto them and run them.
        if self.app_actions_key(keysym) {
            return;
        }
        // The deep search's own (`deep_search.rs`).
        if self.deep_key(keysym) {
            return;
        }
        match keysym {
            // The Mac's Launchpad key (F4 → XF86LaunchB) opens the box through
            // a Hyprland bind, but while the box is open it holds the keyboard
            // exclusively and Hyprland fires no binds — the same key lands HERE.
            // It must close what it opened (Max, 2026-09-29: "should open and
            // close the box"), wherever the box is: no step-out like Escape.
            Keysym::XF86_LaunchB => {
                self.search.query.clear();
                self.search.open = false;
                self.refilter();
                self.dismiss();
            }
            Keysym::Escape => {
                // Step out of an open box first; dismiss on the next.
                if self.stack_open() && self.search.query.is_empty() {
                    self.close_group();
                    return;
                }
                // Likewise an open setting on the panel folds back first —
                // to the search it was opened from, when it was (its System
                // row: Max, 2026-12-13, "que Esc vuelva a donde se venía").
                if self.control_panel && self.panel_escape() {
                    self.panel_back_to_search();
                    return;
                }
                // (Opened from the search, not even up yet: back there too.)
                if self.control_panel && self.panel_back_to_search() {
                    return;
                }
                // …then its search clears, before the card closes.
                if self.control_panel && (self.search.open || !self.search.query.is_empty()) {
                    self.search.query.clear();
                    self.search.open = false;
                    self.panel_search();
                    return;
                }
                // THE KIT: Escape steps back one layer — what was typed clears
                // first, the box goes at the next. (The box's terminal stays
                // drawn while the box goes down, `term_fade_check`: its field
                // empties once it is.)
                if !self.term_on() {
                    let typed = !self.search.query.is_empty();
                    self.search.query.clear();
                    self.search.open = false;
                    self.refilter();
                    if typed {
                        return;
                    }
                }
                self.dismiss();
            }
            Keysym::Return | Keysym::KP_Enter => {
                // On the panel, Enter opens the best match of the search.
                if self.control_panel {
                    self.panel_open_best();
                    return;
                }
                // Ctrl+Enter on a file: shown in Files, selected there.
                if self.modifiers.ctrl && self.box_show_in_files() {
                    return;
                }
                if let Some((s, i)) = self.search.selected.and_then(|i| self.flat_to_pos(i)) {
                    self.activate_hit(Hit::GridCell(s, i));
                }
            }
            Keysym::BackSpace => {
                if self.control_panel {
                    if self.search.query.pop().is_some() {
                        if self.search.query.is_empty() {
                            self.search.open = false;
                        }
                        self.panel_search();
                    }
                    return;
                }
                if self.search.query.pop().is_some() {
                    // Editing the query means the user is searching again —
                    // release the drag-from-Install grid hold.
                    self.install_drag_reset = false;
                    self.search.keyed = true;
                    self.search.chosen = false;
                    if self.search.query.is_empty() && self.search.deep.is_none() {
                        self.search.open = false;
                    }
                    self.refilter();
                }
            }
            Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down => {
                self.search.keyed = true;
                if self.flat_len() > 0 {
                    let layout = self.current_layout();
                    let cols = layout.sections[content::SECTION_APPS].cols.max(1);
                    let last = self.flat_len() - 1;
                    // When nothing is selected yet, the first arrow key
                    // lands on item 0 regardless of direction. Selection
                    // walks the sections as one flat list (Apps → Files).
                    let next = if let Some(cur) = self.search.selected {
                        match keysym {
                            Keysym::Left => cur.saturating_sub(1),
                            Keysym::Right => (cur + 1).min(last),
                            Keysym::Up => cur.saturating_sub(cols),
                            _ => (cur + cols).min(last),
                        }
                    } else {
                        0
                    };
                    self.search.selected = Some(next);
                    if let Some((s, cell)) = self.flat_to_pos(next) {
                        // Apps cells scroll by display slot (pages may
                        // have tail gaps), other sections by index.
                        let at = if s == content::SECTION_APPS {
                            self.apps_slots.get(cell).copied().unwrap_or(cell)
                        } else {
                            cell
                        };
                        self.scroll.per[s].target =
                            content::scroll_to_reveal(&layout.sections[s], at);
                    }
                    self.search.chosen = true;
                    // (Quick Look up from a file: it follows.)
                    self.box_peek_follow();
                    self.schedule_frame();
                }
            }
            _ => {
                if let Some(text) = utf8 {
                    let printable: String = text.chars().filter(|c| !c.is_control()).collect();
                    if !printable.is_empty() {
                        // On the control panel, typing searches the
                        // settings: matches rise, the rest sink back.
                        if self.control_panel {
                            self.search.open = true;
                            self.search.query.push_str(&printable);
                            self.panel_search();
                            return;
                        }
                        // "/" into an empty search: THE DEEP FILE SEARCH.
                        if printable == "/" && self.search.query.is_empty() && self.search.deep.is_none() {
                            self.deep_enter();
                            return;
                        }
                        self.search.open = true;
                        // Typing means the user is searching again — release
                        // the drag-from-Install grid hold.
                        self.install_drag_reset = false;
                        // (The best match it lands on is the keys'.)
                        self.search.keyed = true;
                        self.search.chosen = false;
                        self.search.query.push_str(&printable);
                        self.refilter();
                    }
                }
            }
        }
    }

    /// Read the clipboard selection (best-effort) on a short-lived
    /// thread; the text lands in `on_paste` via the paste channel.
    fn paste(&mut self) {
        let Some(device) = &self.data_device else {
            info!("paste: no data device (compositor lacks wl_data_device?)");
            return;
        };
        let Some(offer) = device.data().selection_offer() else {
            info!("paste: clipboard is empty (no selection offer)");
            return;
        };
        let mime = offer.with_mime_types(|mimes| {
            info!("paste: selection offers {mimes:?}");
            ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"]
                .iter()
                .find(|want| mimes.iter().any(|m| m == *want))
                .map(|s| s.to_string())
        });
        let Some(mime) = mime else {
            info!("paste: no text mime in the selection");
            return;
        };
        let Ok(mut pipe) = offer.receive(mime) else {
            info!("paste: receive failed");
            return;
        };
        // Flush so the selection owner sees the request before the read.
        let _ = self.conn.flush();
        let tx = self.paste_tx.clone();
        std::thread::spawn(move || {
            use std::io::Read;
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            if !text.is_empty() {
                let _ = tx.send(text);
            }
        });
    }

    /// Clipboard text arrived: append its printable characters to the
    /// query, exactly like typing.
    fn on_paste(&mut self, text: &str) {
        info!("paste: {} chars", text.chars().count());
        // The terminal's (`term.rs`): at the caret, or to the tab.
        if self.term_paste(text) {
            return;
        }
        let printable: String = text.chars().filter(|c| !c.is_control()).collect();
        if printable.is_empty() {
            return;
        }
        if self.gear_wants_keys() {
            self.gear_type(&printable);
            return;
        }
        self.search.open = true;
        self.search.query.push_str(&printable);
        // On the control panel a paste searches the settings.
        if self.control_panel {
            self.panel_search();
            return;
        }
        self.install_drag_reset = false;
        self.refilter();
    }

    fn schedule_autohide(&mut self) {
        let delay = Duration::from_millis(u64::from(self.config.input.autohide_delay_ms));
        self.schedule_hide_after(delay);
    }

    /// Arm a one-shot hide after `delay` (unless the pointer is back on
    /// the dock when it fires). A later call supersedes an earlier one.
    fn schedule_hide_after(&mut self, delay: Duration) {
        let deadline = Instant::now() + delay;
        self.hide_deadline = Some(deadline);
        let timer = Timer::from_duration(delay);
        if let Err(e) = self
            .loop_handle
            .insert_source(timer, move |_, _, app: &mut App| {
                if app.hide_deadline == Some(deadline) {
                    app.hide_deadline = None;
                    // The pointer may be back on the dock without a fresh
                    // Enter to have cancelled us (stale focus) — don't hide
                    // out from under it.
                    // Nor from under a box left open over it.
                    // (Nor while the Colours box is open: it called the dock up to be seen.)
                    if !app.stack_open() && !app.dock_held_up() && !matches!(app.hover_at_pointer(), Some(Hit::DockIcon(_))) {
                        // Fully hide, or just fall back to the parked dock
                        // when the zone is free (intellihide).
                        app.dismiss();
                    }
                }
                TimeoutAction::Drop
            })
        {
            warn!("failed to arm auto-hide timer: {e}");
            self.hide_deadline = None;
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        // Known risk area: fractional scaling. Integer scale only for now;
        // wp-fractional-scale-v1 is P5 polish.
        info!("scale factor: {new_factor}");
        self.scale_factor = new_factor;
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        // Route by surface. A dissolve's still asks for one frame: the one
        // that shows it.
        if self.is_dissolve_surface(surface) {
            self.dissolve_covered(surface);
            return;
        }
        // A file window's.
        if let Some(id) = self.filer.id_of(surface) {
            self.filer_frame(id);
            return;
        }
        // The deck runs its own tweens on its own renderer;
        // without this its frame callback drove the DOCK's draw instead, so the
        // tile motion advanced exactly one tick per click and then froze.
        if self
            .deck_layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface)
        {
            self.deck_frame_pending = false;
            self.draw_deck();
            return;
        }
        // The OPTIONS bar's callback: render what was asked for meanwhile.
        if self
            .options_layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface)
        {
            self.options_frame_pending = false;
            // (The capture tool's: the banner without its pills was shown.)
            self.capture_bar_shown();
            if self.options_dirty {
                self.draw_options();
            }
            return;
        }
        // The desktop's: likewise, one frame in flight at a time.
        if self
            .desktop_layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface)
        {
            self.desktop_frame_pending = false;
            if self.desktop_dirty {
                self.draw_desktop();
            }
            return;
        }
        // The desktop's menus', on their own surface.
        if self
            .desktop_top
            .layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface)
        {
            self.desktop_top.frame_pending = false;
            // (The capture tool's empty frame was shown: now the picture.)
            self.capture_frame_shown();
            if self.desktop_top.dirty {
                self.draw_desktop_top();
            }
            return;
        }
        // The card's.
        if self
            .card_layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface)
        {
            self.card_frame_pending = false;
            if self.card_dirty {
                self.draw_card();
            }
            return;
        }
        self.frame_pending = false;
        if self.ui.is_animating() || self.bounce.is_some() || self.dock_hop.is_some() || self.dirty {
            self.draw();
        } else {
            // (An orbit frame of the panel is coming: its time runs on.)
            if !self.orbit_tick {
                self.last_frame = None;
            }
            // The deferred half of the focus hand-back (armed in the keyboard
            // `leave` handler): now that the card has shrunk out from under
            // the pointer and gone quiet, a dispatched focus won't be
            // clobbered by follow-mouse. Without this, closing the box left
            // keyboard focus on *nothing* whenever the pointer wasn't parked
            // over a window (SH: "the focus after opening").
            debug!("settled in {:?}, going idle", self.ui.target());
        }
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        // The scale-owner surface (topbar, else dock) landed on an output:
        // that output — not enumeration order — is where the shell lives, so
        // it drives the small-screen scale. Re-sync the reserved zone in case
        // this panel's size changes it (laptop vs external).
        if self.layer.wl_surface() == surface {
            self.dock_entered(output);
        }
        self.part_entered(surface, output);
        if let Some(id) = self.filer.id_of(surface) {
            self.filer.screens.insert(id, output.clone());
        }
        if self.scale_owner_surface() == surface && self.shell_output.as_ref() != Some(output) {
            self.shell_output = Some(output.clone());
            self.sync_options_zone();
        }
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        // The owner surface left the output we were scaling for (unplug, or a
        // move to another panel — the enter for the new one may follow): fall
        // back to the first output until the next enter says otherwise.
        if self.scale_owner_surface() == surface && self.shell_output.as_ref() == Some(output) {
            self.shell_output = None;
            self.sync_options_zone();
        }
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        // A dissolve's still closed under us (its output went): end it.
        if self.is_dissolve_surface(layer.wl_surface()) {
            self.dissolve_end();
            return;
        }
        if self.is_identify_surface(layer.wl_surface()) {
            self.identify_closed(layer.wl_surface());
            return;
        }
        // Any other surface of the shell's but the dock's: made again on
        // the main screen (`shell_screens.rs`).
        if self.part_closed(layer.wl_surface()) {
            return;
        }
        if self.is_veil_surface(layer.wl_surface()) {
            self.veil_closed();
            return;
        }
        // The desktop's surface closed under us (its output went): let it
        // go. The shell carries on without icons rather than exiting with
        // the dock — they are not what the session depends on.
        if self
            .desktop_layer
            .as_ref()
            .is_some_and(|d| d.wl_surface() == layer.wl_surface())
        {
            warn!("desktop surface closed by the compositor; desktop icons are off");
            // A name being typed goes with it, or every key would still be its.
            self.desktop.rename = None;
            self.desktop_layer = None;
            self.desktop_renderer = None;
            return;
        }
        // Its menus' surface: without it they are drawn on the desktop.
        if self
            .desktop_top
            .layer
            .as_ref()
            .is_some_and(|d| d.wl_surface() == layer.wl_surface())
        {
            warn!("desktop menu surface closed by the compositor");
            // (Quick Look was drawn there: it goes with it — its song, its
            // video, its keys.)
            self.peek.up = None;
            self.desktop_top = desktop_top::Top::default();
            return;
        }
        // The card's surface likewise.
        if self
            .card_layer
            .as_ref()
            .is_some_and(|c| c.wl_surface() == layer.wl_surface())
        {
            warn!("card surface closed by the compositor; the card is off");
            self.card_layer = None;
            self.card_renderer = None;
            return;
        }
        // The dock's (its screen went: made again on the main one), the one
        // being made again, or an edge.
        if self.dock_closed(layer.wl_surface()) {
            return;
        }
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        // A surface made again on another screen takes its part's place
        // first (`shell_screens.rs`); what it was made for runs after.
        let then = self.part_arrived(layer.wl_surface());
        self.route_configure(layer, configure);
        if let Some(then) = then {
            then(self);
        }
    }
}

impl App {
    fn route_configure(&mut self, layer: &LayerSurface, configure: LayerSurfaceConfigure) {
        // Route by surface: a dissolve's still, then the OPTIONS topbar
        // with its own renderer and draw path; everything below is the
        // dock/card.
        if self.is_dissolve_surface(layer.wl_surface()) {
            self.configure_dissolve(layer.wl_surface(), configure);
            return;
        }
        if self.is_identify_surface(layer.wl_surface()) {
            self.configure_identify(layer.wl_surface(), configure);
            return;
        }
        if self.is_veil_surface(layer.wl_surface()) {
            self.configure_veil(configure);
            return;
        }
        if self
            .options_layer
            .as_ref()
            .is_some_and(|opt| opt.wl_surface() == layer.wl_surface())
        {
            self.configure_options(configure);
            return;
        }
        if self
            .deck_layer
            .as_ref()
            .is_some_and(|d| d.wl_surface() == layer.wl_surface())
        {
            self.configure_deck(configure);
            return;
        }
        if self
            .desktop_layer
            .as_ref()
            .is_some_and(|d| d.wl_surface() == layer.wl_surface())
        {
            self.configure_desktop(configure);
            return;
        }
        if self
            .desktop_top
            .layer
            .as_ref()
            .is_some_and(|d| d.wl_surface() == layer.wl_surface())
        {
            self.configure_desktop_top(configure);
            return;
        }
        if self
            .card_layer
            .as_ref()
            .is_some_and(|c| c.wl_surface() == layer.wl_surface())
        {
            self.configure_card(configure);
            return;
        }
        if self.is_dock_edge(layer.wl_surface()) {
            self.configure_dock_edge(layer.wl_surface(), configure);
            return;
        }
        // The dock made again on another screen takes over here.
        if self.is_dock_next(layer.wl_surface()) && !self.dock_arrived() {
            return;
        }
        let (mut width, mut height) = configure.new_size;
        if width == 0 || height == 0 {
            let (sw, sh) = self.scaled_surface_size();
            if width == 0 {
                width = sw;
            }
            if height == 0 {
                height = sh;
            }
        }
        self.configure_dock_sized(width, height);
    }

    /// The dock's configure, with its size settled (`route_configure`): the
    /// renderer is made on the first, or waits for the GPU opening ahead.
    fn configure_dock_sized(&mut self, width: u32, height: u32) {
        if self.renderer.is_none() && self.gpu_not_ready(GpuWaiter::Dock(width, height)) {
            return;
        }
        debug!("configure: {width}x{height}");
        // `new_size` is logical (surface-local). Input regions and pointer
        // hit-testing work in this space, so `buffer_size` stays logical.
        self.buffer_size = (width, height);
        // The wgpu framebuffer is physical: `logical × scale`, at the output's
        // fractional scale (the viewport maps it back to logical), or the
        // integer `render_scale` declared as the buffer scale without it.
        let scale = self.surface_scale(fractional::SurfaceKind::Dock);
        let (pw, ph) = (fractional::physical(width, scale), fractional::physical(height, scale));
        if let Some(fs) = &self.dock_fscale {
            fs.set_logical_size(width, height);
        }

        let warm = if self.renderer.is_none() {
            perf::mark("dock renderer");
            self.gpu_warm_take()
        } else {
            None
        };
        match self.renderer.as_mut() {
            Some(renderer) => {
                renderer.set_scale(scale);
                renderer.resize(pw, ph);
            }
            None => match Renderer::new_with(&self.conn, self.layer.wl_surface(), pw, ph, scale, warm) {
                Ok(mut renderer) => {
                    renderer.set_part(crate::corners::Part::Dock);
                    if let Some(icons) = self.pending_icons.take() {
                        let tail_used = self.icon_tail_used();
                        let first = self.icon_priority(false);
                        renderer.set_icons(icons, tail_used, &first);
                    }
                    self.renderer = Some(renderer);
                    self.upload_pkg_icons();
                }
                Err(e) => {
                    // NEVER exit here (F8). Exiting made systemd restart us,
                    // fail the same way, exhaust the restart limit within
                    // seconds and leave the session with no dock, no bar and
                    // nothing said — the shell simply gone. Stay up, tell the
                    // user through the compositor, and keep retrying: the
                    // cause is often transient (a driver still settling at
                    // boot, a GPU busy on VT switch).
                    error!("renderer init failed: {e:#}");
                    self.renderer_retry(pw, ph, scale);
                    return;
                }
            },
        }
        // The buffer size is now known: restrict pointer input to the
        // visible content (empty region while hidden = click-through).
        self.input_extent = None;
        self.sync_surface_state();
        // First (and per-configure) draw: layer-shell requires a commit in
        // response to configure; presenting a frame satisfies it.
        self.draw_forced = true;
        self.draw();
        self.dock_arrived_then();
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.lighting_watch(qh, &seat);
    }

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        // (Whichever of the seat's first calls comes first; asked once.)
        self.lighting_watch(qh, &seat);
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let lh = self.loop_handle.clone();
            match self.seat_state.get_keyboard_with_repeat(
                qh,
                &seat,
                None,
                lh,
                Box::new(
                    |app: &mut App, _kb: &wl_keyboard::WlKeyboard, event: KeyEvent| {
                        app.handle_key_event(event.keysym, event.utf8.as_deref());
                    },
                ),
            ) {
                Ok(keyboard) => self.keyboard = Some(keyboard),
                Err(e) => warn!("cannot get keyboard: {e}"),
            }
        }
        if capability == Capability::Keyboard && self.data_device.is_none() {
            // The clipboard rides the seat: create its data device once.
            self.data_device = self
                .data_device_manager
                .as_ref()
                .map(|mgr| mgr.get_data_device(qh, &seat));
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            // Raw wl_pointer (see the Dispatch impl below for why sctk's
            // frame-batched pointer helper is not used).
            let pointer = seat.get_pointer(qh, ());
            // Its cursor-shape device (pointing hand over clickables).
            self.cursor_device = self
                .cursor_shape
                .as_ref()
                .map(|mgr| mgr.get_shape_device(&pointer, qh));
            // Touchpad swipe + pinch gesture feeds (kept alive on `self`).
            if let Some(g) = &self.pointer_gestures {
                self.swipe_gesture = Some(g.get_swipe_gesture(&pointer, qh, ()));
                self.pinch_gesture = Some(g.get_pinch_gesture(&pointer, qh, ()));
            }
            self.pointer = Some(pointer);
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            if let Some(keyboard) = self.keyboard.take() {
                keyboard.release();
            }
        }
        if capability == Capability::Pointer {
            if let Some(device) = self.cursor_device.take() {
                device.destroy();
            }
            if let Some(pointer) = self.pointer.take() {
                pointer.release();
            }
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {
    }
}

/// Which of our surfaces held the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KbSurface {
    Launcher,
    Options,
    /// The desktop, while a name is being typed (see `desktop.rs`).
    Desktop,
    /// The card, while its input box, search or name is typed in (`card/`).
    Card,
    /// The capture tool on the menus' surface (`capture.rs`).
    Capture,
}

/// A keyboard hand-back in flight (see [`App::begin_keyboard_handback`]).
pub(crate) struct KbHandback {
    surface: KbSurface,
    /// The window it goes to; `None` = an empty workspace (nowhere).
    to: Option<String>,
    since: Instant,
}

/// How long a hand-back waits for the compositor's keyboard `leave` before
/// completing anyway (our layer may already have lost the keyboard).
const KB_HANDBACK_GRACE: Duration = Duration::from_millis(300);

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _serial: u32,
        _raw: &[u32],
        _keysyms: &[Keysym],
    ) {
        debug!("keyboard focus gained");
        if let Some(id) = self.filer.id_of(surface) {
            self.filer.keys = Some(id);
            return;
        }
        if self
            .desktop_layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface)
        {
            self.desktop_keys_arrived();
        }
        if self.card_layer.as_ref().is_some_and(|l| l.wl_surface() == surface) {
            self.card_keys_arrived();
        }
        if self.desktop_top.layer.as_ref().is_some_and(|l| l.wl_surface() == surface) {
            self.capture_keys_arrived();
        }
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _serial: u32,
    ) {
        // We hold the keyboard on TWO surfaces: the launcher, and the OPTIONS
        // bar while the clipboard box is open (type-to-search). Only the
        // launcher losing it means what's handled below — the OPTIONS surface
        // releases its grab on every box close, which must not collapse an open
        // launcher or drop the window it means to hand focus back to.
        // (And the desktop, while a name is typed on it.)
        if let Some(id) = self.filer.id_of(surface) {
            if self.filer.keys == Some(id) {
                self.filer.keys = None;
            }
            // (A name still being typed keeps what was typed.)
            self.filer_end_rename(id, true);
            return;
        }
        if self.card_layer.as_ref().is_some_and(|l| l.wl_surface() == surface) {
            self.card_keys_left();
            return;
        }
        // (The capture tool's release, confirmed.)
        if self.desktop_top.layer.as_ref().is_some_and(|l| l.wl_surface() == surface) {
            self.complete_keyboard_handback(KbSurface::Capture);
            return;
        }
        if self
            .desktop_layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface)
        {
            info!("desktop: the keyboard left it");
            // A name still being typed when the keyboard goes (a click on a
            // window) keeps what was typed.
            if self.desktop.rename.is_some() {
                self.desktop_end_rename(true);
            }
            // (…and so does a phone's name in its Configure box.)
            if let Some(config) = self.desktop.config.as_mut().filter(|c| c.editing) {
                config.editing = false;
                config.all = false;
                self.request_desktop_draw_soon();
            }
            // Taken from us (the launcher opened, a lock): we are not
            // holding it any more, and must not ask for it back.
            if self.desktop.keys {
                self.desktop.keys = false;
                if let Some(layer) = self.desktop_layer.as_ref() {
                    surface::set_interactive(layer, false);
                }
            }
            self.complete_keyboard_handback(KbSurface::Desktop);
            return;
        }
        if surface != self.layer.wl_surface() {
            debug!("keyboard focus left the OPTIONS surface");
            // (A time being typed on the timer's pill is left as it was.)
            self.timer_pill_keys_left();
            // The box's release, confirmed: the keyboard goes where it chose.
            self.complete_keyboard_handback(KbSurface::Options);
            return;
        }
        debug!("keyboard focus lost; target={:?}", self.ui.target());
        if self.fast.open {
            // The keyboard went elsewhere while FAST LAUNCH was up (a click on
            // a window, another grab): the user chose — close, no hand-back.
            self.cancel_keyboard_handback(KbSurface::Launcher);
            self.fast.enter = None;
            self.fast.open = false;
            self.quick_gone();
            if self.ui.target() != Target::Open {
                surface::set_interactive(&self.layer, false);
                self.interactive = false;
            }
            self.sync_input_region();
            self.schedule_frame();
            return;
        }
        if self.ui.target() == Target::Open {
            // Still open when the keyboard left us: the user focused
            // another window. Respect their choice — no hand-back — and
            // collapse to the dock.
            self.cancel_keyboard_handback(KbSurface::Launcher);
            self.kb_left_to_user = true;
            self.handle_command(Command::Collapse);
        } else {
            // We released it (the close), and the compositor has now taken
            // it off our layer: hand it to the window the close chose.
            self.complete_keyboard_handback(KbSurface::Launcher);
        }
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        self.last_input = Instant::now();
        // (Shift alone, let go with no other key between: a tap — `release_key`.)
        self.search.shift_tap = matches!(event.keysym, Keysym::Shift_L | Keysym::Shift_R);
        self.handle_key_event(event.keysym, event.utf8.as_deref());
    }

    fn release_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        if self.fast.open {
            self.fast_key_release(event.keysym);
        }
        // Shift tapped in the box: the app it is on to its row (`app_actions.rs`)
        // — only while the box has the keyboard (a file window's Shift is its own).
        let tapped = matches!(event.keysym, Keysym::Shift_L | Keysym::Shift_R) && std::mem::take(&mut self.search.shift_tap);
        if tapped && self.interactive && self.filer.keys.is_none() && !self.card_typing() {
            self.box_shift();
        }
        // (The card: Space held is a voice note for as long as it is held.)
        self.card_key_release(event.keysym);
    }

    fn update_modifiers(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        modifiers: Modifiers,
        _layout: u32,
    ) {
        // (Shift let go ends a file window's visual mode.)
        let shift_up = self.modifiers.shift && !modifiers.shift;
        self.modifiers = modifiers;
        if shift_up {
            self.filer_shift_up();
        }
    }
}

/// Raw `wl_pointer` dispatch — deliberately *not* sctk's `PointerHandler`.
///
// The nub-drag protocols. The two managers and the locked-pointer object emit
// nothing we act on; only the relative pointer's motion drives the drag.
impl Dispatch<ZwpPointerConstraintsV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ZwpPointerConstraintsV1,
        _: zwp_pointer_constraints_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ZwpLockedPointerV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ZwpLockedPointerV1,
        _: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ZwpRelativePointerManagerV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ZwpRelativePointerManagerV1,
        _: zwp_relative_pointer_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ZwpRelativePointerV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, .. } = event {
            app.nub_motion(dx, dy);
        }
    }
}
// Touchpad swipe + pinch gestures. Swipe is unused (Max chose pinch for resize);
// pinch over the [current task] pill resizes the focused window.
impl Dispatch<ZwpPointerGesturesV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ZwpPointerGesturesV1,
        _: zwp_pointer_gestures_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ZwpPointerGestureSwipeV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ZwpPointerGestureSwipeV1,
        _: zwp_pointer_gesture_swipe_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ZwpPointerGesturePinchV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            // Arm only when the pinch starts on the current-task pill.
            zwp_pointer_gesture_pinch_v1::Event::Begin { .. } => {
                if app.options_hover == Some(options::PillId::Window) {
                    app.pinch_begin();
                }
            }
            zwp_pointer_gesture_pinch_v1::Event::Update { scale, .. } => app.pinch_scale(scale),
            zwp_pointer_gesture_pinch_v1::Event::End { .. } => app.pinch_end(),
            _ => {}
        }
    }
}

/// sctk batches pointer events and only delivers them when a
/// `wl_pointer.frame` event arrives, but this compositor (Hyprland) only
/// sends `frame` alongside enter/leave/button: plain motion arrives
/// frameless and would sit buffered forever, freezing hover on whatever
/// the enter event hit first. Processing each event as it arrives is
/// what the mainstream toolkits do and works on both behaviors.
impl Dispatch<wl_pointer::WlPointer, ()> for App {
    fn event(
        app: &mut Self,
        _pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        app.last_input = Instant::now();
        // Latch which surface the pointer entered; the OPTIONS topbar owns its
        // own pointer handling and must never fall through into the dock's.
        if let wl_pointer::Event::Enter { surface, .. } = &event {
            app.pointer_surface = app.classify_pointer_surface(surface);
        }
        // An edge on another screen: touched, the dock comes over.
        if app.pointer_surface == options::PointerSurface::Edge {
            match &event {
                wl_pointer::Event::Enter { surface, surface_x, surface_y, .. } => {
                    app.dock_edge_touched(surface, (*surface_x, *surface_y));
                }
                wl_pointer::Event::Leave { .. } => app.dock_edge_left(),
                _ => {}
            }
            return;
        }
        // Whether the pointer is on ANY surface of ours: off all of them it is
        // on a window, and the desktop must not keep the keyboard from it.
        // A file window is a window: the shell's own surfaces are left.
        if let options::PointerSurface::Files(id) = app.pointer_surface {
            if matches!(event, wl_pointer::Event::Enter { .. }) {
                app.desktop.pointer_ours = false;
                app.desktop_pointer_went();
            }
            app.filer_pointer(id, event);
            return;
        }
        match &event {
            wl_pointer::Event::Enter { .. } => app.desktop.pointer_ours = true,
            wl_pointer::Event::Leave { .. } => {
                app.desktop.pointer_ours = false;
                app.desktop_pointer_went();
            }
            _ => {}
        }
        if app.pointer_surface == options::PointerSurface::Deck {
            app.deck_pointer(event);
            return;
        }
        if matches!(
            app.pointer_surface,
            options::PointerSurface::Desktop | options::PointerSurface::DesktopTop
        ) {
            app.desktop_pointer(event);
            return;
        }
        if app.pointer_surface == options::PointerSurface::Card {
            app.card_pointer(event);
            return;
        }
        if app.pointer_surface == options::PointerSurface::Options {
            app.options_pointer(event);
            return;
        }
        // QUICK LOOK up from one of the box's recents: the box holds the
        // keyboard exclusively, and Hyprland then pins the POINTER to its
        // layer too — so what is meant for Quick Look over it comes here (a
        // click on its Open, its ×, Copy link landed on the box under it).
        // (A press Quick Look took keeps its release, though Quick Look is
        // going: let go on the box, it was a click off its card — the × closed
        // Quick Look and the release closed the box too.)
        // GAME MODE's library takes the dock surface's pointer while it is up.
        if app.pointer_surface == options::PointerSurface::Dock && app.game_mode_up() {
            if let wl_pointer::Event::Enter { serial, .. } = &event {
                app.enter_serial = *serial;
            }
            app.game_pointer(&event);
            return;
        }
        if app.pointer_surface == options::PointerSurface::Dock && (app.box_peeking() || app.search.peek_press) {
            if let wl_pointer::Event::Button { state, .. } = &event {
                app.search.peek_press = *state == WEnum::Value(wl_pointer::ButtonState::Pressed);
            }
            let event = app.box_point_on_screen(event);
            app.peek_pointer(&event);
            return;
        }
        // (Shift held through a click or a scroll on the box is not a tap.)
        if matches!(event, wl_pointer::Event::Button { .. } | wl_pointer::Event::Axis { .. }) {
            app.search.shift_tap = false;
        }
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface_x,
                surface_y,
                ..
            } => {
                // A fresh enter: remember its serial and re-send the shape
                // (the compositor forgot our cursor on leave).
                app.enter_serial = serial;
                app.cursor_now = None;
                // Any pending auto-hide is off: the pointer is back.
                app.hide_deadline = None;
                app.pointer_pos = Some((surface_x as f32, surface_y as f32));
                // While hidden, only the edge-reveal strip is
                // pointer-sensitive, so entering means "summon" — except
                // while FAST LAUNCH spans the whole surface: then only the
                // strip itself calls the dock (and closes the bubble).
                if app.ui.target() == Target::Hidden
                    && app.config.input.edge_reveal
                    && (!app.fast.open || app.pointer_on_reveal_strip())
                {
                    // Where another screen goes on across the edge, the
                    // touch is told apart first (`dock_screen.rs`).
                    if app.pointer_on_shared() {
                        app.dock_touch_shared(dock_screen::Touch::Dock);
                    } else {
                        app.handle_command(Command::Show);
                    }
                }
                app.update_hover();
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                let prev_pos = app.pointer_pos; // save before update for velocity
                let pos = (surface_x as f32, surface_y as f32);
                app.pointer_pos = Some(pos);
                if app.fast.open {
                    app.fast_touch();
                }
                if app.control_panel && app.gesture.press_pos.is_some() {
                    app.panel_drag(pos);
                }
                // The box's terminal: a pick of its text follows the pointer.
                app.term_drag(pos);
                if let Some(from) = app.fast.slide_from {
                    app.slider_to(from, pos, true);
                }
                // A screen of the Monitors page's drawing in the hand (the
                // quick box's).
                if app.fast.boxed.is_some() && app.quick.screen_dragging() {
                    app.quick.screen_drag_to(pos);
                    app.schedule_frame();
                }
                // Edge-crossing jelly poke: fire whenever the pointer crosses
                // the card boundary (inside ↔ outside), regardless of click.
                {
                    let layout = app.current_layout();
                    let now_inside = !app.outside_card(&layout, pos);
                    if now_inside != app.pointer_inside_card && app.ui.target() == Target::Open {
                        let rect = content::Rect::new(
                            layout.card_x,
                            layout.card_top,
                            layout.card_w,
                            layout.card_h,
                        );
                        app.jelly.poke(rect, pos, prev_pos, now_inside);
                        app.schedule_frame();
                    }
                    app.pointer_inside_card = now_inside;
                }
                // Box jelly: same edge-crossing poke for the open group box panel.
                if let Some(br) = app.current_layout().open_box {
                    let now_inside_box = br.contains(pos);
                    if now_inside_box != app.pointer_inside_box {
                        app.box_jelly.poke(br, pos, prev_pos, now_inside_box);
                        app.schedule_frame();
                    }
                    app.pointer_inside_box = now_inside_box;
                } else {
                    app.pointer_inside_box = false;
                }
                // Hiding under a parked cursor keeps our (now stale)
                // pointer focus — the compositor never re-sends Enter for
                // the reveal strip. Treat in-strip motion as the edge
                // touch it is, or the strip stays dead until the pointer
                // fully leaves and returns.
                // Summon back from the reveal strip, or from the dock
                // itself while it is mid-hide: as the input region shrinks
                // during a hide this Hyprland keeps stale pointer focus and
                // sends motion, never a fresh Enter, so a pointer wandering
                // back onto the sliding dock would otherwise be ignored and
                // it would vanish out from under the cursor.
                if app.ui.target() == Target::Hidden {
                    let on_icon = !app.fast.open && matches!(app.hover_at_pointer(), Some(Hit::DockIcon(_)));
                    if !on_icon && app.pointer_on_reveal_strip() && app.pointer_on_shared() {
                        app.dock_touch_shared(dock_screen::Touch::Dock);
                    } else if on_icon || app.pointer_on_reveal_strip() {
                        app.hide_deadline = None;
                        app.handle_command(Command::Show);
                    }
                }
                // Detect drag start: press armed and pointer moved beyond
                // the 6-px threshold (distinguishes drag from sloppy click).
                if app.box_drag.is_some() {
                    app.update_box_drag(pos);
                } else if app.gesture.dragging.is_none() {
                    if let (Some(pp), Some(hit)) = (app.gesture.press_pos, app.gesture.pressed) {
                        let dx = pos.0 - pp.0;
                        let dy = pos.1 - pp.1;
                        // A recent of the lone app's row: carried OUT, or nothing
                        // (`box_recent_lift`; a little farther than a drag).
                        let recent = match hit {
                            Hit::GridCell(s, cell) => app.search.visible[s].get(cell).copied().filter(|i| app.search.actions.recents.contains(i)),
                            _ => None,
                        };
                        if let Some(i) = recent {
                            if dx * dx + dy * dy > 14.0 * 14.0 && app.box_recent_lift(i) {
                                app.gesture.pressed = None;
                            }
                        } else if dx * dx + dy * dy > 6.0 * 6.0 {
                            if let Hit::OpenBoxCell(k) = hit {
                                // Reorder the member within the box (drag it
                                // out to pull it into the grid instead).
                                app.begin_box_drag(k, pos);
                            } else {
                                let entry_idx = match hit {
                                    Hit::DockIcon(slot) => app.dock_order.get(slot).copied(),
                                    Hit::GridCell(s, cell) => {
                                        app.search.visible[s].get(cell).copied()
                                    }
                                    Hit::SearchButton | Hit::OpenBoxCell(_) | Hit::Control(_) => None,
                                };
                                // Busy cells (a profile mutation in
                                // flight) never start a drag; neither do
                                // minimized-window tiles — they are not
                                // pins, and the plugin owns their lifetime.
                                let undraggable = entry_idx.is_some_and(|i| {
                                    // (A lone app's actions and recents.)
                                    app.lone_owns(i) || app.entries.get(i).is_some_and(|e| {
                                        app.busy_ids.contains(&e.id)
                                            || e.id.starts_with("min:")
                                            || e.id.starts_with(app_actions::PREFIX)
                                            || e.id == deep_search::SHOW_ALL_ID
                                            || e.id == install::PKG_MORE_ID
                                            || apps::is_dock_fixed(&e.id)
                                    })
                                });
                                if let (Some(entry_idx), false) = (entry_idx, undraggable) {
                                    let from_dock = matches!(hit, Hit::DockIcon(_));
                                    app.gesture.dragging = Some(DragState {
                                        entry_idx,
                                        from_dock,
                                        pos,
                                    });
                                    app.gesture.pressed = None;
                                    // Grabbing an icon out of Install resets the
                                    // grid/Files to their resting layout so it
                                    // can be dropped on an exact slot. Refilter
                                    // to rebuild the resting grid now; the
                                    // dragged transient keeps its index (built
                                    // before the grid branch) but relocate it by
                                    // id to be safe.
                                    if matches!(hit, Hit::GridCell(s, _) if s == content::SECTION_INSTALL)
                                    {
                                        let dragged_id = app.entries[entry_idx].id.clone();
                                        app.install_drag_reset = true;
                                        app.refilter();
                                        if let Some(i) =
                                            app.entries.iter().position(|e| e.id == dragged_id)
                                        {
                                            if let Some(d) = app.gesture.dragging.as_mut() {
                                                d.entry_idx = i;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(ref mut drag) = app.gesture.dragging {
                    drag.pos = pos;
                }
                // A found file carried out of the box: into an app (`box_file_lift`).
                if app.gesture.dragging.as_ref().is_some_and(|d| !d.from_dock) {
                    app.box_file_carried_out();
                }
                if app.ui.target() != Target::Hidden {
                    if app.gesture.dragging.is_none() {
                        app.update_hover();
                        // (Moved — not a surface brought under a still pointer.)
                        if prev_pos != Some(pos) {
                            app.pointer_takes_selection();
                        }
                        app.page_hover(pos);
                    }
                    app.schedule_frame();
                }
                // Drags start/convert on motion: keep the cursor honest.
                app.apply_cursor();
            }
            wl_pointer::Event::Leave { .. } => {
                app.dock_touch_left();
                app.scroll.accum = 0.0;
                app.pointer_pos = None;
                // Leaving the surface leaves the dock: names go cold.
                app.dock_names_warm = false;
                app.gesture.pressed = None;
                app.gesture.press_pos = None;
                // An in-box reorder drag drops where it is (the box stays).
                if app.box_drag.is_some() {
                    app.drop_box_drag();
                    return;
                }
                // If a dock drag is in flight when the pointer leaves the
                // surface, treat it as a drop outside the dock: unpin and
                // leave the popup open (don't autohide).
                if let Some(drag) = app.gesture.dragging.take() {
                    app.drop_drag(drag, None, false);
                    return; // skip autohide — keep popup open
                }
                app.update_hover();
                if app.ui.target() != Target::Hidden {
                    app.schedule_frame(); // relax any magnification
                    // An open box stays until it is closed (Max, 2026-10-13:
                    // "queda abierto hasta que yo lo cierre"): the pointer
                    // going away takes neither it nor the dock under it.
                    if app.config.input.autohide && !app.stack_open() {
                        if app.ui.target() == Target::Open {
                            // Full popup is up and the pointer left — the user
                            // clicked or moved to another window. Dismiss now;
                            // no grace period needed (the card is fully open,
                            // not just a slim dock sliver to accidentally graze).
                            app.dismiss();
                        } else if !app.rest_hide_pending && !app.zone_free {
                            // Zone is occupied — hide after the grace period.
                            // When zone_free the dock parks visible instead.
                            debug!("pointer left, zone occupied → scheduling autohide");
                            app.schedule_autohide();
                        } else if app.zone_free {
                            debug!("pointer left, zone free → dock parks visible");
                        }
                    }
                }
            }
            // FAST LAUNCH: a click on an icon launches it, anywhere else
            // closes the bubble.
            wl_pointer::Event::Button { button, state, .. } if button == BTN_LEFT && app.fast.open => {
                // A press on a slider of the quick box: it drags the knob.
                if state == WEnum::Value(wl_pointer::ButtonState::Pressed) {
                    app.fast.slide_from = app.pointer_pos.filter(|&p| app.fast.boxed.is_some() && app.quick.on_slider(p));
                    // (A press on a screen of the Monitors page takes it in the hand.)
                    if let Some(p) = app.pointer_pos.filter(|_| app.fast.boxed.is_some()) {
                        app.quick.screen_press(p);
                    }
                }
                if state == WEnum::Value(wl_pointer::ButtonState::Released) {
                    // A screen dragged and let go: it rests, saved; no click.
                    if let Some((sel, x, y)) = app.quick.screen_release() {
                        app.monitors_moved(&sel, x, y);
                        app.schedule_frame();
                    } else if let Some(pos) = app.pointer_pos {
                        if let Some(from) = app.fast.slide_from.take() {
                            // Let go: the knob stays where it was taken, the box stays up.
                            app.slider_to(from, pos, true);
                            app.slider_end(true);
                        } else if app.fast.boxed.is_some() {
                            app.quick_click(pos);
                        } else {
                            app.fast_click(pos);
                        }
                    }
                }
            }
            wl_pointer::Event::Button { button, state, serial, .. } if button == BTN_LEFT => {
                match state {
                    WEnum::Value(wl_pointer::ButtonState::Pressed) => {
                        app.update_hover();
                        app.gesture.pressed = app.hover;
                        app.gesture.press_pos = app.pointer_pos;
                        app.gesture.press_serial = serial;
                        // The box's terminal: a press on its screen picks text
                        // (Ctrl: opens the link under it).
                        if let Some(p) = app.pointer_pos.filter(|_| app.hover.is_none() && app.ui.target() == Target::Open) {
                            app.term_press(p);
                        }
                        // (A press on a screen of the Monitors page takes it in the hand.)
                        if let Some(p) = app.pointer_pos.filter(|_| app.control_panel) {
                            // (…or a band of the equalizer's curve.)
                            if !app.panel.eq_press(p) {
                                app.panel.screen_press(p);
                            }
                        }
                    }
                    WEnum::Value(wl_pointer::ButtonState::Released) => {
                        let slide_from = app.gesture.press_pos.filter(|&f| app.control_panel && app.panel.on_slider(f));
                        app.gesture.press_pos = None;
                        if let Some(end) = app.panel.eq_release() {
                            // (A press on the equalizer's curve: wherever it is let go.)
                            app.eq_end(end);
                        } else if app.term_release() {
                            // (The terminal's pick of text, let go: copied.)
                        } else if app.box_drag.is_some() {
                            app.drop_box_drag();
                        } else if app.gesture.dragging.is_some() {
                            let drag = app.gesture.dragging.take().unwrap();
                            let layout = app.current_layout();
                            let insert = app.drag_dock_insert(&layout, drag.pos);
                            app.drop_drag(drag, insert, true);
                        } else {
                            // Native button behavior: activate on release,
                            // only if it happens on the item the press armed
                            // (dragging away cancels the click).
                            app.update_hover();
                            if let Some(hit) = app.gesture.pressed.take() {
                                if app.hover == Some(hit) {
                                    app.activate_hit(hit);
                                }
                                // else: drag-cancel — do nothing.
                            } else if app.stack_open() {
                                // A box is open: a click off it closes the box,
                                // not the launcher.
                                app.close_group();
                            } else if let Some(pos) = app.pointer_pos.filter(|&p| {
                                app.page_up() && app.ui.target() == Target::Open && !app.outside_card(&app.current_layout(), p)
                            }) {
                                // An app's page (`pkg_page.rs`): its buttons.
                                app.page_click(pos);
                            } else if let Some(pos) = app.pointer_pos.filter(|&p| {
                                app.control_panel
                                    && app.ui.target() == Target::Open
                                    && !app.outside_card(&app.current_layout(), p)
                            }) {
                                // The control panel's field: a pill opens
                                // its setting; an open setting's empty space
                                // folds it back. A press that began on a
                                // slider only sets the knob — let go
                                // anywhere, nothing closes.
                                match slide_from {
                                    Some(from) => {
                                        app.slider_to(from, pos, false);
                                        app.slider_end(false);
                                    }
                                    None => match app.panel.screen_release() {
                                        // A screen dragged and let go: it
                                        // rests, saved; no click.
                                        Some((sel, x, y)) => {
                                            app.monitors_moved(&sel, x, y);
                                            app.schedule_frame();
                                        }
                                        None => app.panel_click(pos),
                                    },
                                }
                            } else if app.ui.target() == Target::Open {
                                // Dismiss only if the click landed outside the
                                // card bounds (transparent surface margin).
                                // Clicks on the card background itself are inert.
                                if let Some(pos) = app.pointer_pos {
                                    if app.outside_card(&app.current_layout(), pos) {
                                        app.dismiss();
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
                // Presses arm drags and releases drop them: keep the
                // cursor honest either way.
                app.apply_cursor();
            }
            wl_pointer::Event::Button { button, state, .. }
                if button == BTN_MIDDLE
                    && state == WEnum::Value(wl_pointer::ButtonState::Released) =>
            {
                // Middle-click a dock/grid app: force a fresh instance even
                // if it is already running (Linux-native "new window").
                app.update_hover();
                if let Some(hit @ (Hit::DockIcon(_) | Hit::GridCell(..))) = app.hover {
                    app.force_new_instance = true;
                    app.activate_hit(hit);
                    app.force_new_instance = false;
                }
            }
            wl_pointer::Event::Button { button, state, .. }
                if button == BTN_RIGHT
                    && state == WEnum::Value(wl_pointer::ButtonState::Released) =>
            {
                app.update_hover();
                match app.hover {
                    // Right-click on a Files cell opens a terminal in that
                    // directory (a file's containing folder).
                    Some(Hit::GridCell(s, cell))
                        if app.search.visible[s].get(cell).is_some_and(|&e| {
                            (s == content::SECTION_FILES && app.kinds.get(e) == Some(&apps::EntryKind::File)) || app.found_file(s, e)
                        }) =>
                    {
                        if let Some(entry_idx) = app.search.visible[s].get(cell).copied() {
                            app.open_terminal_at(entry_idx);
                        }
                    }
                    // Right-click a dock or grid app: force a fresh instance
                    // (the accessible, pointer-native "new window").
                    Some(hit @ (Hit::DockIcon(_) | Hit::GridCell(..) | Hit::OpenBoxCell(_))) => {
                        app.force_new_instance = true;
                        app.activate_hit(hit);
                        app.force_new_instance = false;
                    }
                    _ => {}
                }
            }
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                value,
                ..
            } => {
                app.on_scroll(value);
            }
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::HorizontalScroll),
                value,
                ..
            } => {
                app.on_hscroll(value);
            }
            wl_pointer::Event::AxisStop {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                ..
            } => {
                // Gesture ended: clear the expand-bleed cooldown immediately so
                // the next gesture can navigate pages without the 300 ms wait.
                app.scroll.open_at = None;
            }
            _ => {} // frame, axis metadata, other buttons/axes
        }
    }
}

// cursor-shape-v1 has no events on either object; the impls exist only
// to satisfy the binding bounds.
impl Dispatch<WpCursorShapeManagerV1, GlobalData> for App {
    fn event(
        _: &mut Self,
        _: &WpCursorShapeManagerV1,
        _: <WpCursorShapeManagerV1 as Proxy>::Event,
        _: &GlobalData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        unreachable!("wp_cursor_shape_manager_v1 has no events")
    }
}

impl Dispatch<WpCursorShapeDeviceV1, GlobalData> for App {
    fn event(
        _: &mut Self,
        _: &WpCursorShapeDeviceV1,
        _: <WpCursorShapeDeviceV1 as Proxy>::Event,
        _: &GlobalData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        unreachable!("wp_cursor_shape_device_v1 has no events")
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        // The topbar's reserved zone was set before outputs were enumerated;
        // now (and on any later change) the output's logical size is known, so
        // re-reserve at the live small-screen scale. The launcher card has the
        // same startup blindness — its open extent was baked pre-output — so
        // its geometry re-derives here too (see refresh_scaled_geometry).
        self.sync_options_zone();
        self.refresh_scaled_geometry();
        // A screen arrived: "second monitor" is one of the arrangement states.
        self.sync_shell_state();
        // …and one the dock can be called to.
        self.sync_edges();
        self.sync_parts_home();
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.sync_options_zone();
        self.refresh_scaled_geometry();
        self.sync_shell_state();
        self.sync_edges();
        self.sync_parts_home();
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        // A screen that began to mirror another keeps what was on it, drawn
        // on nothing: the dock and the shell's parts go to the main one.
        self.off_mirrored_output(&output);
        self.sync_options_zone();
        self.refresh_scaled_geometry();
        // A screen left — the state has to fall back as readily as it rose, or
        // an OPTION that only makes sense with two screens outlives the second.
        self.sync_shell_state();
        self.sync_edges();
        self.sync_parts_home();
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_layer!(App);
delegate_registry!(App);
delegate_shm!(App);

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        // Only reached once `shm` is bound (WlShm dispatch can't fire otherwise).
        self.shm.as_mut().expect("shm bound before wl_shm dispatch")
    }
}

// Clipboard plumbing: we only ever *read* the selection on Ctrl+V, so
// every data-device / offer / source callback is a no-op — the paste
// path pulls the current offer lazily instead of tracking events.
impl DataDeviceHandler for App {
    // Drags from other apps: the desktop takes files (see `desktop.rs`);
    // no other surface of ours is a drop target.
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &wl_data_device::WlDataDevice,
        _: f64,
        _: f64,
        surface: &wl_surface::WlSurface,
    ) {
        let on_desktop = self
            .desktop_layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface);
        let on_dock = self.layer.wl_surface() == surface;
        let on_card = self
            .card_layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface);
        // (Over the bar: nothing is taken there, but a drag held on the
        // card's pill brings the card out to be dropped into.)
        let on_bar = self
            .options_layer
            .as_ref()
            .is_some_and(|l| l.wl_surface() == surface);
        self.card_bar_drag(on_bar);
        let on_files = self.filer.id_of(surface);
        // (Carried to another screen's edge: the dock comes over to it.)
        if self.dock_edge_dragged(surface) {
            return;
        }
        if !on_desktop && !on_dock && !on_card && on_files.is_none() {
            return;
        }
        let offer = self
            .data_device
            .as_ref()
            .filter(|d| d.inner() == device)
            .and_then(|d| d.data().drag_offer());
        if let Some(offer) = offer {
            if let Some(id) = on_files {
                self.filer_dnd_enter(id, offer);
            } else if on_card {
                self.card_dnd_enter(offer);
            } else {
                self.desktop_dnd_enter(offer, on_dock);
            }
        }
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {
        // (Off an edge, or off the dock's strip: as the pointer's leave.)
        self.dock_touch_left();
        if std::mem::take(&mut self.dock_screens.drag_on_edge) {
            return;
        }
        self.card_bar_drag(false);
        if self.filer.dnd_active() {
            self.filer_dnd_leave();
        } else if self.card_dnd_active() {
            self.card_dnd_leave();
        } else {
            self.desktop_dnd_leave();
        }
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        x: f64,
        y: f64,
    ) {
        if self.card_bar_drag_at(x as f32, y as f32) {
            return;
        }
        if self.filer.dnd_active() {
            self.filer_dnd_motion(x as f32, y as f32);
        } else if self.card_dnd_active() {
            self.card_dnd_motion(x as f32, y as f32);
        } else {
            self.desktop_dnd_motion(x as f32, y as f32);
        }
    }

    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
        debug!("clipboard: selection offer received");
    }

    fn drop_performed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
        // (A drag dropped over the dock: its hold on a tile is over.)
        self.dock_spring_end();
        if self.filer.dnd_active() {
            self.filer_dnd_drop();
        } else if self.card_dnd_active() {
            self.card_dnd_drop();
        } else {
            self.desktop_dnd_drop();
        }
    }
}

impl DataOfferHandler for App {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

// The only source of ours is the desktop's drag of a file (see `desktop.rs`);
// every event is checked against it.
impl DataSourceHandler for App {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_source::WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &wl_data_source::WlDataSource,
        mime: String,
        pipe: WritePipe,
    ) {
        if self.filer.is_drag_source(source) {
            self.filer_send_drag(&mime, pipe);
        } else if self.is_desktop_drag_source(source) {
            self.desktop_send_drag(&mime, pipe);
        } else if self.is_card_drag_source(source) {
            self.card_send_drag(&mime, pipe);
        }
    }

    fn cancelled(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &wl_data_source::WlDataSource,
    ) {
        if self.filer.is_drag_source(source) {
            self.filer_drag_end(false);
        } else if self.is_desktop_drag_source(source) {
            self.desktop_drag_end(false);
        } else if self.is_card_drag_source(source) {
            self.card_drag_end(false);
        }
    }

    fn dnd_dropped(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &wl_data_source::WlDataSource,
    ) {
        // (A file window's drag let go: nothing of it is in hand any more,
        // however long its target takes to read the files.)
        if self.filer.is_drag_source(source) {
            self.filer_drag_dropped();
        }
    }

    fn dnd_finished(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &wl_data_source::WlDataSource,
    ) {
        if self.filer.is_drag_source(source) {
            self.filer_drag_end(true);
        } else if self.is_desktop_drag_source(source) {
            self.desktop_drag_end(true);
        } else if self.is_card_drag_source(source) {
            self.card_drag_end(true);
        }
    }

    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &wl_data_source::WlDataSource,
        action: DndAction,
    ) {
        if self.filer.is_drag_source(source) {
            self.filer_drag_action(action);
        } else if self.is_desktop_drag_source(source) {
            self.desktop_drag_action(action);
        }
    }
}

impl App {
    /// Whether `source` is the desktop's drag in progress.
    fn is_desktop_drag_source(&self, source: &wl_data_source::WlDataSource) -> bool {
        self.desktop
            .drag
            .as_ref()
            .is_some_and(|d| d.source.inner() == source)
    }
}

fn load_icon_size() -> usize {
    let path = persist::data_path("ui_state.json");
    let n: usize = persist::read_json(&path).unwrap_or(1);
    n.min(content::ICON_SCALES.len() - 1)
}

/// Interleave a few webapp hits through a longer package-hit list so the
/// storefront recommendations sit among the programs rather than clustered
/// at the top. Order within each input is preserved.
fn blend_hits(webapps: Vec<usize>, pkgs: Vec<usize>) -> Vec<usize> {
    if webapps.is_empty() {
        return pkgs;
    }
    if pkgs.is_empty() {
        return webapps;
    }
    let step = (pkgs.len() / (webapps.len() + 1)).max(1);
    let mut out = Vec::with_capacity(webapps.len() + pkgs.len());
    let mut wi = 0;
    for (i, &p) in pkgs.iter().enumerate() {
        if wi < webapps.len() && i == (wi + 1) * step {
            out.push(webapps[wi]);
            wi += 1;
        }
        out.push(p);
    }
    out.extend_from_slice(&webapps[wi..]);
    out
}

pub(crate) fn save_icon_size(size: usize) {
    let path = persist::data_path("ui_state.json");
    persist::write_json("ui_state", &path, &size);
}

smithay_client_toolkit::delegate_data_device!(App);

/// The veil's surface, when the compositor offers `wp_viewporter` (without it
/// there is nothing to stretch the pixel with, and the wallpaper stays as it is).
fn veil_layer_new(
    compositor: &CompositorState,
    layer_shell: &LayerShell,
    qh: &QueueHandle<App>,
    globals: &wayland_client::globals::GlobalList,
) -> Option<veil::VeilLayer> {
    let viewporter = globals.bind::<wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter, App, _>(qh, 1..=1, ()).ok()?;
    Some(veil::create(compositor, layer_shell, qh, &viewporter, None))
}

/// A surface's first configure, held until the GPU opened ahead is in
/// (`App::gpu_not_ready`): what to run it again with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GpuWaiter {
    Dock(u32, u32),
    Options(u32, u32),
    Deck(u32, u32),
    Desktop(u32, u32),
    DesktopTop(u32, u32),
    Files(u32, u32, u32),
}

impl App {
    /// The GPU is still opening on its thread (`renderer::warm_gpu`): the
    /// surface waits for it — a look every 10 ms, its configure run again
    /// once it is in — instead of the loop blocking on the join. On the
    /// MacBook's GL the pipelines compile 300 ms, and the loop sat on them
    /// with twenty notifications queued (2026-10-29). True when waiting.
    fn gpu_not_ready(&mut self, who: GpuWaiter) -> bool {
        if self.gpu_warm.as_ref().is_none_or(|h| h.is_finished()) {
            // The GPU is in. One renderer a turn: the first makes its own
            // now and the turn is taken; the others queue for the next.
            if !self.renderer_turn {
                self.renderer_turn = true;
                if !self.gpu_wait_timer {
                    let armed = self.loop_handle.insert_source(Timer::immediate(), |_, _, app: &mut App| {
                        app.gpu_wait_timer = false;
                        app.renderer_turn = false;
                        app.gpu_waited();
                        TimeoutAction::Drop
                    });
                    if armed.is_ok() {
                        self.gpu_wait_timer = true;
                    } else {
                        self.renderer_turn = false;
                    }
                }
                return false;
            }
            if !self.gpu_waiting.contains(&who) {
                self.gpu_waiting.push(who);
            }
            return true;
        }
        if !self.gpu_waiting.contains(&who) {
            self.gpu_waiting.push(who);
        }
        if !self.gpu_wait_timer {
            const LOOK: Duration = Duration::from_millis(10);
            let armed = self.loop_handle.insert_source(Timer::from_duration(LOOK), |_, _, app: &mut App| {
                if app.gpu_warm.as_ref().is_some_and(|h| !h.is_finished()) {
                    return TimeoutAction::ToDuration(LOOK);
                }
                app.gpu_wait_timer = false;
                app.renderer_turn = false;
                app.gpu_waited();
                TimeoutAction::Drop
            });
            if armed.is_err() {
                self.gpu_waiting.clear();
                return false; // (no timer: made now, waiting)
            }
            self.gpu_wait_timer = true;
        }
        true
    }

    /// The GPU is in: the surfaces that waited get their configure again,
    /// ONE A TURN — the dock's first (its renderer takes the GPU opened for
    /// it and the others draw on it), the rest a timer tick apart. On the
    /// MacBook's GL a surface's first frame is 100–300 ms (the driver's
    /// first draws); all five in one turn were a second during which the
    /// shell answered nothing (2026-10-29).
    fn gpu_waited(&mut self) {
        self.gpu_waiting.sort_by_key(|w| !matches!(w, GpuWaiter::Dock(..)));
        if self.gpu_waiting.is_empty() {
            return;
        }
        let who = self.gpu_waiting.remove(0);
        match who {
            GpuWaiter::Dock(w, h) => self.configure_dock_sized(w, h),
            GpuWaiter::Options(w, h) => self.configure_options_sized(w, h),
            GpuWaiter::Deck(w, h) => self.configure_deck_sized(w, h),
            GpuWaiter::Desktop(w, h) => self.configure_desktop_sized(w, h),
            GpuWaiter::DesktopTop(w, h) => self.configure_desktop_top_sized(w, h),
            GpuWaiter::Files(id, w, h) => self.filer_configure_sized(id, w, h),
        }
        if !self.gpu_waiting.is_empty() && !self.gpu_wait_timer {
            let armed = self.loop_handle.insert_source(Timer::immediate(), |_, _, app: &mut App| {
                app.gpu_wait_timer = false;
                app.renderer_turn = false;
                app.gpu_waited();
                TimeoutAction::Drop
            });
            if armed.is_ok() {
                self.gpu_wait_timer = true;
            } else {
                // (No timer: the rest now.)
                while !self.gpu_waiting.is_empty() {
                    self.gpu_waited();
                }
            }
        }
    }

    /// The GPU opened ahead for the dock's surface, once it is: waited for
    /// while still opening (work the first frame needs anyway); none for
    /// another surface or after a failure (the renderer opens its own).
    fn gpu_warm_take(&mut self) -> Option<renderer::WarmGpu> {
        let handle = self.gpu_warm.take()?;
        let waited = Instant::now();
        let warm = match handle.join() {
            Ok(Ok(warm)) => warm,
            Ok(Err(e)) => {
                warn!("renderer: the GPU could not be opened ahead: {e:#}");
                return None;
            }
            Err(_) => {
                warn!("renderer: opening the GPU ahead panicked");
                return None;
            }
        };
        if warm.surface_id != self.layer.wl_surface().id() {
            return None;
        }
        let waited = waited.elapsed().as_millis();
        if waited > 1 {
            info!("renderer: waited {waited} ms for the GPU opened ahead");
        }
        Some(warm)
    }

    /// Layers of the dock icon array's reserved tail in use (one past the
    /// highest written: the package hits, the installs' tiles, the Files
    /// thumbnails, the minimized windows' pictures), so a new app set's array
    /// is made with them — see [`renderer::Renderer::set_icons`].
    fn icon_tail_used(&self) -> u32 {
        let pkg = self.pkg_icons.used();
        let pending = self
            .pending_installs
            .iter()
            .filter(|p| !p.icon_pixels.is_empty())
            .map(|p| nix::RANK_HITS_MAX + p.icon_slot + 1)
            .max()
            .unwrap_or(0);
        let thumbs = self
            .thumb_map
            .values()
            .map(|(slot, _)| nix::RANK_HITS_MAX + nix::PENDING_INSTALL_CAP + slot + 1)
            .max()
            .unwrap_or(0);
        let mins = self
            .minimized
            .iter()
            .filter_map(|w| w.slot)
            .map(|slot| nix::RANK_HITS_MAX + nix::PENDING_INSTALL_CAP + thumbs::THUMB_CAP + slot + 1)
            .max()
            .unwrap_or(0);
        pkg.max(pending).max(thumbs).max(mins) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, exec: &str, wm: Option<&str>) -> AppEntry {
        AppEntry {
            id: id.into(),
            name: id.into(),
            description: None,
            exec: exec.into(),
            icon: None,
            startup_wm_class: wm.map(Into::into),
            needs_terminal: false,
            path: None,
        }
    }

    /// A webapp's tile matches its own window class only. Its Exec starts
    /// with `seam`, and the Exec key once made every Seam browser window count
    /// as whichever webapp sorted first (the index is sorted by name).
    #[test]
    fn a_webapp_matches_its_own_class_not_seams() {
        let wa = entry(
            "webapp-claude",
            "seam -golem-app claude https://claude.ai",
            Some("webapp-claude"),
        );
        let keys = App::app_match_keys(&wa, apps::EntryKind::App);
        assert!(keys.contains(&"webapp-claude".to_owned()));
        assert!(!keys.contains(&"seam".to_owned()));
        // An ordinary app still gets its Exec program as a key.
        let seam = entry("seam", "seam %U", Some("seam"));
        assert!(App::app_match_keys(&seam, apps::EntryKind::App).contains(&"seam".to_owned()));
        let foot = entry("org.codeberg.dnkl.foot", "/usr/bin/foot", None);
        assert!(App::app_match_keys(&foot, apps::EntryKind::App).contains(&"foot".to_owned()));
    }
}

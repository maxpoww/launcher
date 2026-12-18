//! Minimized windows on the dock (macOS "minimize to dock").
//!
//! The compositor half lives in the waveview plugin: it takes the window off
//! screen, renders a farewell thumbnail into a raw-RGBA file, and tells us
//! over the control socket (`min-add` / `min-del`). This side only keeps the
//! tiles — a click sends `restore_min` back to the plugin and NOTHING else,
//! because the plugin owns restore: the tile leaves only on its confirming
//! `min-del`, so a restore that fails leaves the window reachable rather
//! than silently lost.
//!
//! Tiles are keyed by the window's pointer ADDRESS, which Hyprland reuses
//! (see the same warning in `hypr.rs`), so the `closewindow` event also
//! evicts — a stale tile would "restore" (and picture) whatever unrelated
//! window later lands on the address.

use tracing::{debug, warn};
use waverunner_core::index::AppEntry;

use crate::apps::{self, ICON_SIZE};
use crate::App;

/// Texture layers reserved for minimized-window thumbnails — a block of its
/// own past the file thumbs (`thumbs::THUMB_CAP`) so the two can never
/// collide: file slots recycle round-robin, and a recycled slot under a tile
/// that sits on the dock indefinitely would repaint it with a stranger's
/// thumbnail. Minimized windows past this cap degrade to letter tiles.
pub const MIN_THUMB_CAP: usize = 16;

/// One minimized window: the backing state of its dock tile.
pub(crate) struct MinimizedWin {
    /// Hyprland window address (`0x…`) — the tile's identity.
    pub addr: String,
    /// Workspace it was minimized from. Informational only (the plugin owns
    /// restore); logged on the restore click so a misdirect can be traced.
    pub ws: i64,
    /// The window's width/height at minimize time — the tile's shape. A wide
    /// window gets a wide tile, a tall one a narrow tile (`content::layout`
    /// clamps the extremes). 1.0 tiles as a square, like a pinned icon.
    pub aspect: f32,
    /// The window's Hyprland class (`?` when unknown) — resolves the corner
    /// app-icon badge the same way `refresh_running` matches windows to apps.
    pub class: String,
    /// Window title at minimize time — the tile's name and dock tooltip.
    pub title: String,
    /// Reserved thumbnail slot, `None` when the thumbnail file was missing
    /// or malformed, or the block is full — the tile shows a letter tile.
    pub slot: Option<usize>,
    /// Texture layer of the badge app icon (the app matching `class`), or
    /// `None` when the class matched no indexed app (no badge, no
    /// placeholder). Resolved by `recompute_dock_order` — both the app set
    /// and its icon layers can shift under a rescan.
    pub badge_layer: Option<u32>,
    /// The uploaded mip chain, kept for re-upload after a rescan rebuilds
    /// the icon texture array (same reason `thumb_map` keeps its pixels).
    pub pixels: Option<Vec<u8>>,
}

/// The transient entry id of a minimized window's dock tile.
pub(crate) fn entry_id(addr: &str) -> String {
    format!("min:{addr}")
}

/// `0x…`-normalized window address — the same discipline the `closewindow`
/// handler applies, so both eviction paths key identically.
fn norm_addr(addr: &str) -> String {
    format!("0x{}", addr.trim().trim_start_matches("0x"))
}

/// A window's address as the compositor gives it — hex digits only. Anything
/// else in a `min-add` is refused: the address is put into a path and into
/// the compositor's Lua (`restore_min("…")`) (the night audit, 2026-12-18).
fn addr_ok(addr: &str) -> bool {
    let hex = addr.trim_start_matches("0x");
    !hex.is_empty() && hex.len() <= 16 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Where the plugin leaves a minimized window's picture — the ONLY place the
/// dock reads one from (the night audit, 2026-12-18, MIN-1): the path used to
/// come in the `min-add` line, and a window CLASS with a space in it shifted
/// the fields, so any app could name the file the dock read (`/dev/zero`: the
/// dock read until it ran out of memory).
fn min_picture_path(addr: &str) -> String {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into()) + "/waverunner-min";
    format!("{dir}/{addr}.rgba")
}

/// A thumbnail file, read to at most `want + 1` bytes and only if it is a
/// regular file: never more than one picture's worth, never a pipe.
fn read_picture(path: &str, want: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    // O_NONBLOCK: a pipe opens at once (and is then refused below) instead of
    // waiting for a writer for ever.
    let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    let mut raw = Vec::with_capacity(want);
    file.take(want as u64 + 1).read_to_end(&mut raw)?;
    Ok(raw)
}

/// Turn one raw capture into a premultiplied icon-array layer.
///
/// The wire format is straight-alpha RGBA, `ICON_SIZE`², the window content
/// FILLING the square (no letterbox padding) — the tile un-stretches it back
/// to the true window shape by drawing it into an aspect-ratio rect. No
/// bottom scrim (unlike `deck_thumbs`): a dock tile draws no title strip over
/// the picture, so there is nothing to keep readable.
fn to_dock_layer(raw: Vec<u8>) -> Vec<u8> {
    // A gentle contrast lift so the thumbnails read punchier against the dark
    // dock — without a border, plate, or any change to the dock itself (Max,
    // 2026-09-16: "a little more contrast on those thumbnails, but subtle, i
    // like the dock as it is"). A mild S-curve about mid-grey plus a hair of
    // brightness, on the STRAIGHT colour before premultiply — the picture
    // only. Kept small on purpose.
    const CONTRAST: f32 = 1.38;
    const BRIGHTEN: f32 = 0.03;
    let curve = |c: u8| -> u32 {
        let v = c as f32 / 255.0;
        let v = ((v - 0.5) * CONTRAST + 0.5 + BRIGHTEN).clamp(0.0, 1.0);
        (v * 255.0 + 0.5) as u32
    };
    let mut out = vec![0u8; raw.len()];
    for (i, px) in raw.chunks_exact(4).enumerate() {
        let a = px[3] as u32;
        let at = i * 4;
        let ch = |c: u8| ((curve(c) * a) / 255) as u8;
        out[at] = ch(px[0]);
        out[at + 1] = ch(px[1]);
        out[at + 2] = ch(px[2]);
        out[at + 3] = px[3];
    }
    apps::with_mips(out)
}

impl App {
    /// First texture layer of the minimized-thumbnail block (right past the
    /// file thumbs — see [`MIN_THUMB_CAP`]).
    pub(crate) fn min_thumb_layer_base(&self) -> u32 {
        self.thumb_layer_base() + crate::thumbs::THUMB_CAP as u32
    }

    /// `min-add <addr> <ws> <aspect> <class> <path> <title…>` — the plugin
    /// minimized a window; grow it a dock tile. A re-add for an address
    /// already shown replaces the tile (fresh title/thumbnail) and re-ranks
    /// it as newest.
    pub(crate) fn on_min_add(&mut self, payload: &str) {
        let Some(picture) = self.min_add_tile(payload) else {
            return;
        };
        // The tile is a transient entry: refilter rebuilds those and the
        // dock order in one move (and schedules the frame). The picture
        // comes a moment later, from off the loop.
        self.refilter();
        self.min_pictures_fetch(vec![picture]);
    }

    /// The tile of a `min-add` payload, with a letter for a picture: pushed
    /// (an address already shown is replaced). Gives back what to read for
    /// its picture — see [`App::min_pictures_fetch`].
    fn min_add_tile(&mut self, payload: &str) -> Option<(String, String)> {
        let mut parts = payload.splitn(6, ' ');
        let (Some(addr), Some(ws), Some(aspect), Some(class), Some(_said_path)) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            warn!("min-add: malformed payload {payload:?}");
            return None;
        };
        let addr = norm_addr(addr);
        if !addr_ok(&addr) {
            warn!("min-add: not a window's address: {addr:?}");
            return None;
        }
        let path = min_picture_path(&addr);
        let ws = ws.parse::<i64>().unwrap_or(0);
        let aspect = aspect
            .parse::<f32>()
            .ok()
            .filter(|a| a.is_finite() && *a > 0.0)
            .unwrap_or(1.0);
        let class = class.to_owned();
        let title = parts.next().unwrap_or("").trim();
        let title = if title.is_empty() { crate::i18n::tr("Window") } else { title }.to_owned();
        self.evict_minimized(&addr);
        self.minimized.push(MinimizedWin {
            addr: addr.clone(),
            ws,
            aspect,
            class,
            title,
            slot: None,
            // Resolved on the refilter below (`recompute_dock_order` →
            // `refresh_min_badges`), which needs the current app index.
            badge_layer: None,
            pixels: None,
        });
        // Note the running count. The dock widens to fit these tiles rather
        // than clamp them (`content::layout`); the one ceiling is the
        // surface width, past which — ~a monitor's worth of tiles — the
        // newest are held back. Rare, but this is where to watch it build.
        debug!(
            "min-add: {} minimized window(s) on the dock",
            self.minimized.len()
        );
        Some((addr, path))
    }

    /// Read the plugin's thumbnails (a 256² picture each) and make them
    /// dock tiles OFF the loop — six windows adopted at a start were 86 ms
    /// of the landing (2026-10-29) — then put each in its tile
    /// (`min_pictures_land`).
    fn min_pictures_fetch(&mut self, wanted: Vec<(String, String)>) {
        if wanted.is_empty() {
            return;
        }
        self.desktop_off_loop(
            move || {
                // The plugin writes a 256² picture whatever the tier; the small
                // tier halves it to its tile.
                const PLUGIN_SIDE: u32 = 256;
                let want = (PLUGIN_SIDE * PLUGIN_SIDE * 4) as usize;
                let fit = |mut raw: Vec<u8>| {
                    let mut side = PLUGIN_SIDE;
                    while side > ICON_SIZE {
                        raw = apps::downsample_half(&raw, side);
                        side /= 2;
                    }
                    raw
                };
                wanted
                    .into_iter()
                    .map(|(addr, path)| {
                        let pixels = match read_picture(&path, want) {
                            Ok(raw) if raw.len() == want => Some(to_dock_layer(fit(raw))),
                            Ok(raw) => {
                                debug!("min-add {addr}: thumbnail {path:?} is {} bytes, want {want}", raw.len());
                                None
                            }
                            Err(e) => {
                                debug!("min-add {addr}: no thumbnail at {path:?}: {e}");
                                None
                            }
                        };
                        (addr, pixels)
                    })
                    .collect::<Vec<_>>()
            },
            |app, made| app.min_pictures_land(made),
        );
    }

    /// The pictures read off the loop: each into a free slot of the block
    /// and its tile (a window restored meanwhile is skipped), then one
    /// refilter so the tiles show them.
    fn min_pictures_land(&mut self, made: Vec<(String, Option<Vec<u8>>)>) {
        let mut landed = false;
        for (addr, pixels) in made {
            let Some(pixels) = pixels else {
                continue;
            };
            let Some(at) = self.minimized.iter().position(|w| w.addr == addr) else {
                continue; // restored or gone meanwhile
            };
            if self.minimized[at].slot.is_some() {
                continue; // (a re-add's picture landed already)
            }
            let free = (0..MIN_THUMB_CAP).find(|s| !self.minimized.iter().any(|w| w.slot == Some(*s)));
            let Some(slot) = free else {
                continue; // the block is full: the letter tile stays
            };
            let layer = self.min_thumb_layer_base() + slot as u32;
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.update_icon_layer(layer, &pixels);
            }
            let w = &mut self.minimized[at];
            w.slot = Some(slot);
            w.pixels = Some(pixels);
            landed = true;
        }
        if landed {
            self.refilter();
        }
    }

    /// Give every window already parked on the plugin's minimized workspace a
    /// tile — the daemon keeps its tiles in memory only, so after a restart
    /// (or a crash) those windows used to be stranded with nothing to click.
    /// Each is re-announced exactly as the plugin would, with the thumbnail
    /// the plugin left in its runtime folder (a letter tile when it is gone).
    /// (Called from the apps landing, which refilters after.)
    pub(crate) fn adopt_minimized(&mut self) {
        let mut wanted = Vec::new();
        for w in crate::hypr::minimized_windows() {
            let addr = norm_addr(&w.address);
            if self.minimized.iter().any(|m| m.addr == addr) {
                continue;
            }
            // One token per field before the title: a class with spaces
            // would shift them (the badge just won't resolve for it).
            let class: String = w.class.split_whitespace().collect::<Vec<_>>().join("_");
            let path = min_picture_path(&addr);
            debug!("minimized: adopting {addr} ({class}) left from before this daemon");
            if let Some(picture) = self.min_add_tile(&format!("{addr} -1 {} {class} {path} {}", w.aspect, w.title)) {
                wanted.push(picture);
            }
        }
        self.min_pictures_fetch(wanted);
    }

    /// `min-del <addr>` — the window was restored or died; drop its tile.
    /// Unknown addresses are a no-op (the `closewindow` eviction may have
    /// beaten the plugin's message to it).
    pub(crate) fn on_min_del(&mut self, addr: &str) {
        if self.evict_minimized(addr) {
            self.refilter();
        }
    }

    /// Remove `addr`'s tile state, reporting whether there was one. The
    /// caller refilters when true (that is what drops the transient entry);
    /// shared by `min-del` and the `closewindow` eviction in `hypr.rs`.
    pub(crate) fn evict_minimized(&mut self, addr: &str) -> bool {
        let addr = norm_addr(addr);
        let before = self.minimized.len();
        self.minimized.retain(|w| w.addr != addr);
        self.minimized.len() != before
    }

    /// A click on a minimized tile: hand it to the plugin, which owns
    /// restore. Deliberately no eviction and no launch here — the tile
    /// leaves only on the plugin's confirming `min-del`.
    pub(crate) fn restore_minimized(&self, addr: &str) {
        let ws = self.minimized.iter().find(|w| w.addr == addr).map(|w| w.ws);
        debug!("minimized: restore {addr} (from ws {ws:?})");
        crate::hypr::eval(&format!("hl.plugin.waveview.restore_min(\"{addr}\")"));
    }

    /// One transient dock entry per minimized window (id `min:<addr>`, name
    /// = the window title, so the dock tooltip reads right). Called from
    /// `refilter` alongside the other transient builders; the ids are
    /// picked up by `recompute_dock_order`.
    pub(crate) fn minimized_entries(&mut self) {
        // Vanish while the launcher ("menubox") is open — Max: "the
        // thumbnails should vanish when I open the menubox." This is a
        // visibility gate ONLY: the `minimized` state stands (the windows
        // stay minimized, thumbnails and slots intact), the tiles just are
        // not built into `dock_order`, so they don't draw and don't widen
        // the dock. `handle_command` refilters on the open↔close edge, so
        // they return the instant the launcher collapses.
        if self.ui.target() == crate::state::Target::Open {
            return;
        }
        let base = self.min_thumb_layer_base();
        // Snapshot first: pushing mutates the entry arrays.
        let wins: Vec<(String, String, Option<usize>)> = self
            .minimized
            .iter()
            .map(|w| (w.addr.clone(), w.title.clone(), w.slot))
            .collect();
        for (addr, title, slot) in wins {
            let entry = AppEntry {
                id: entry_id(&addr),
                name: title,
                description: None,
                // Never launched — the dock click restores instead.
                exec: String::new(),
                icon: None,
                startup_wm_class: None,
                needs_terminal: false,
                path: None,
            };
            // No thumbnail → the letter tile on the title, the same
            // placeholder every unresolved icon wears.
            let (layer, placeholder) = match slot {
                Some(s) => (base + s as u32, false),
                None => (0, true),
            };
            self.push_transient(entry, apps::EntryKind::App, placeholder, layer);
        }
    }

    /// Re-upload every minimized thumbnail after a rescan rebuilt the icon
    /// texture array (the counterpart of `reupload_thumb_icons`).
    pub(crate) fn reupload_min_thumbs(&mut self) {
        let base = self.min_thumb_layer_base();
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        for w in &self.minimized {
            if let (Some(slot), Some(pixels)) = (w.slot, w.pixels.as_ref()) {
                renderer.update_icon_layer(base + slot as u32, pixels);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_hex_address_is_a_window() {
        assert!(addr_ok("0x5f36ef151840"));
        assert!(!addr_ok("0x"));
        assert!(!addr_ok("0x1\")hl.dispatch(hl.dsp.exec_cmd(\"id\"))--"));
        assert!(!addr_ok("/dev/zero"));
        assert!(!addr_ok("0x12345678901234567"), "longer than a pointer");
    }

    #[test]
    fn the_picture_is_always_read_from_the_docks_own_folder() {
        assert!(min_picture_path("0xabc").ends_with("/waverunner-min/0xabc.rgba"));
    }

    #[test]
    fn a_picture_is_read_to_its_size_and_never_from_a_pipe() {
        let d = std::env::temp_dir().join(format!("waverunner-min-test-{}", std::process::id()));
        if d.exists() {
            std::fs::remove_dir_all(&d).expect("an old scratch dir");
        }
        std::fs::create_dir_all(&d).expect("a scratch dir");
        let big = d.join("big.rgba");
        std::fs::write(&big, vec![7u8; 4096]).expect("a file");
        let raw = read_picture(big.to_str().expect("utf-8"), 16).expect("read");
        assert_eq!(raw.len(), 17, "never more than one picture's worth (and one byte to tell)");
        let pipe = d.join("pipe.rgba");
        let c = std::ffi::CString::new(pipe.to_str().expect("utf-8")).expect("no NUL");
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0, "mkfifo");
        // No writer: a blocking open would wait for ever — it must come back at once.
        let t0 = std::time::Instant::now();
        assert!(read_picture(pipe.to_str().expect("utf-8"), 16).is_err(), "a pipe is not a picture");
        assert!(t0.elapsed() < std::time::Duration::from_secs(1), "it waited on the pipe");
        std::fs::remove_dir_all(&d).expect("clean up");
    }
}

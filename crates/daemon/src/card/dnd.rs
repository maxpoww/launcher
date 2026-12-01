//! What goes IN and OUT of the card: another app's drag dropped on it, and
//! an item of ours dragged out — both real Wayland drags.

use smithay_client_toolkit::data_device_manager::data_offer::DragOffer;
use smithay_client_toolkit::data_device_manager::WritePipe;
use smithay_client_toolkit::shell::WaylandSurface;
use tracing::{info, warn};
use wayland_client::protocol::wl_data_device_manager::DndAction;

use super::model::*;
use super::view::{tile_height, tile_picture, GAP};
use super::Drag;
use crate::desktop::DragIcon;
use crate::App;

/// How long the dragging app may go without sending anything before the
/// drop is given up on. An app that takes the request and never writes (or
/// never closes its end) used to leave the reading thread waiting for ever,
/// and its own drag unfinished.
const DROP_PATIENCE: std::time::Duration = std::time::Duration::from_secs(8);

/// Read everything the other end of `fd` sends, up to `max` bytes — but
/// wait no longer than `patience` for any one piece of it. `None`: it went
/// quiet for that long (or the read failed) before it was done.
pub(super) fn read_patiently(
    fd: std::os::fd::OwnedFd,
    max: u64,
    patience: std::time::Duration,
) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    let mut file = std::fs::File::from(fd);
    let mut out = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let mut poll = libc::pollfd {
            fd: file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd, for a descriptor this function owns.
        let ready = unsafe { libc::poll(&mut poll, 1, patience.as_millis() as libc::c_int) };
        if ready == 0 {
            return None;
        }
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        match file.read(&mut buf) {
            Ok(0) => return Some(out),
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                if out.len() as u64 >= max {
                    out.truncate(max as usize);
                    return Some(out);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

impl App {
    /// Take item `id` into a Wayland drag: any app it is let go on gets a
    /// copy of it.
    /// The item as it stands in the list, as a drag image: seen all the way
    /// (Max, 2026-10-08: *"when i grab a item it becomes invisible. i want
    /// to see it all the time"*). `tile`: its box on the card's surface.
    fn card_drag_picture(&mut self, item: &Item, tile: super::Rect) -> Option<DragIcon> {
        let scale = self
            .card_fscale
            .as_ref()
            .map_or(1.0, |fs| fs.scale_or(1.0))
            .ceil()
            .clamp(1.0, 3.0);
        let paint = self.card_paint();
        let zoom = self.card.zoom();
        let renderer = self.card_renderer.as_mut()?;
        // (An item made of parts has no lines of its own: it travels as its
        // words — the first of them.)
        let words: Vec<String>;
        let lines = match self.card.lines.get(&item.id) {
            Some(lines) if item.parts.is_empty() => lines.as_slice(),
            _ => {
                words = item.body.lines().take(4).map(str::to_owned).collect();
                words.as_slice()
            }
        };
        let thumb = item.path.as_ref().and_then(|p| self.card.chains.get(p));
        let side = crate::apps::ICON_SIZE as usize;
        let canvas = tile_picture(
            item,
            lines,
            tile.w,
            // (The tile is in the laid-out space: its picture is `zoom`
            // times that, as it shows on the card.)
            scale * zoom,
            1.0,
            // (Its zebra tone: the one of its place in the list.)
            self.card
                .tiles
                .iter()
                .position(|t| t.id == item.id)
                .is_some_and(|i| i % 2 == 1),
            &paint,
            thumb.map(|chain| &chain[..(side * side * 4).min(chain.len())]),
            side,
            &mut |canvas, line, px, family, ink, at| {
                let ink8 = ink.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
                let (ox, oy) = (at.0.round() as i32, at.1.round() as i32);
                renderer.text_to_pixels(line, px, family, ink8, &mut |x, y, c| {
                    // (Text colours are the screen's own encoding.)
                    let lin = |v: u8| crate::options::srgb_to_linear(v as f32 / 255.0);
                    let c = [lin(c[0]), lin(c[1]), lin(c[2]), c[3] as f32 / 255.0];
                    canvas.blend(ox + x, oy + y, c, 1.0);
                });
            },
        );
        let corner = self.card.outside((tile.x, tile.y));
        let (w, h) = (tile.w * zoom, tile.h * zoom);
        let grip = match self.card.ptr {
            Some((x, y)) => ((x - corner.0).clamp(0.0, w), (y - corner.1).clamp(0.0, h)),
            None => (w / 2.0, h / 2.0),
        };
        // (`WAVERUNNER_CARD_DUMP=<file>`: the picture is also written there,
        // raw — to look at what is in the hand without a pointer.)
        if let Ok(to) = std::env::var("WAVERUNNER_CARD_DUMP") {
            let _ = std::fs::write(&to, canvas.bytes());
            info!(
                "card: the picture in hand is {}x{} in {to}",
                canvas.w, canvas.h
            );
        }
        self.drag_picture(&canvas.bytes(), canvas.w, canvas.h, scale as i32, grip)
    }

    /// `card carry <n>` · `carry to <y>` · `carry end`: item n in hand OVER
    /// THE CARD with no pointer and no compositor in it (the list hides it
    /// and opens a place, as for a real drag of ours) — to look at what the
    /// list does under a drag.
    pub(super) fn card_carry(&mut self, what: &str) -> String {
        let mut words = what.split_whitespace();
        match (
            words.next(),
            words.next().and_then(|n| n.parse::<f32>().ok()),
        ) {
            (Some("to"), Some(y)) => self.card.drop_y = Some(y),
            (Some("end"), _) => {
                if self.card.drag.take().is_some() {
                    self.card.dnd_over = false;
                    self.card.drop_own = false;
                    self.card.drop_y = None;
                    self.card.shifts.clear();
                }
            }
            (Some(n), _) => {
                let item = n
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| self.card.items.get(n.saturating_sub(1)))
                    .cloned();
                let Some(item) = item else {
                    return "carry <n> | carry to <y> | carry end".to_owned();
                };
                let tile = self
                    .card
                    .tiles
                    .iter()
                    .find(|t| t.id == item.id)
                    .map(|t| t.rect);
                let from_y = tile.map_or(0.0, |r| r.y + r.h / 2.0);
                let image = tile.and_then(|tile| self.card_drag_picture(&item, tile));
                let Some(manager) = self.data_device_manager.as_ref() else {
                    return String::new();
                };
                let source = manager.create_drag_and_drop_source(
                    &self.qh,
                    out_mimes(&item),
                    DndAction::Copy,
                );
                self.card.drag = Some(Drag {
                    id: item.id,
                    item,
                    from_y,
                    source,
                    _icon: image,
                });
                self.card.dnd_over = true;
                self.card.drop_own = true;
                self.card.drop_y = Some(from_y);
                self.card_carried_steps(1.0);
            }
            _ => return "carry <n> | carry to <y> | carry end".to_owned(),
        }
        self.request_card_draw();
        format!("carried {:?}", self.card.opening())
    }

    pub(super) fn card_lift(&mut self, id: u64, serial: u32) {
        self.card.press = None;
        // Where it is picked up: the middle of its own box.
        // (A PIECE of an open item has no box of its own in the list: it
        // travels in one as wide as the items are.)
        let tile = self
            .card
            .tiles
            .iter()
            .find(|t| t.id == id)
            .or_else(|| self.card.tiles.first())
            .map(|t| t.rect);
        let from_y = tile.map_or(0.0, |r| r.y + r.h / 2.0);
        let Some(item) = self.card.item(id).cloned() else {
            return;
        };
        // It travels as a picture of itself, held where it was grabbed.
        let image = tile.and_then(|tile| self.card_drag_picture(&item, tile));
        let (Some(manager), Some(device), Some(layer)) = (
            self.data_device_manager.as_ref(),
            self.data_device.as_ref(),
            self.card_layer.as_ref(),
        ) else {
            warn!("card: no data device; items cannot be dragged out");
            return;
        };
        let source =
            manager.create_drag_and_drop_source(&self.qh, out_mimes(&item), DndAction::Copy);
        source.start_drag(
            device,
            layer.wl_surface(),
            image.as_ref().map(DragIcon::surface),
            serial,
        );
        if let Some(image) = image.as_ref() {
            image.surface().commit();
        }
        info!(
            "card: {:?} in hand ({} chars)",
            item.kind,
            item.body.chars().count()
        );
        self.card.drag = Some(Drag {
            id,
            item: item.clone(),
            from_y,
            source,
            _icon: image,
        });
        // (The closed hand, for as long as it is carried: set here — once
        // it is in hand the pointer is the drag's, not the card's.)
        if let Some(cursor) = &self.cursor_device {
            cursor.set_shape(self.enter_serial, super::Shape::Grabbing);
            self.cursor_now = Some(super::Shape::Grabbing);
        }
        self.request_card_draw();
    }

    /// Whether `source` is the card's drag.
    pub(crate) fn is_card_drag_source(
        &self,
        source: &wayland_client::protocol::wl_data_source::WlDataSource,
    ) -> bool {
        self.card
            .drag
            .as_ref()
            .is_some_and(|d| d.source.inner() == source)
    }

    /// Another app asked for the item in hand, as `mime`. Written off the
    /// loop (the other side reads when it pleases).
    pub(crate) fn card_send_drag(&mut self, mime: &str, pipe: WritePipe) {
        let item = self.card.drag.as_ref().and_then(|d| self.card.item(d.id));
        let Some(payload) = item.and_then(|it| payload(it, mime)) else {
            warn!("card: {mime} asked of a drag that never offered it");
            return;
        };
        let fd: std::os::fd::OwnedFd = pipe.into();
        let mime = mime.to_owned();
        std::thread::spawn(move || {
            use std::io::Write;
            let mut file = std::fs::File::from(fd);
            let bytes = match payload {
                Payload::Bytes(bytes) => Ok(bytes),
                Payload::File(path) => std::fs::read(path),
            };
            match bytes {
                Ok(bytes) => {
                    if let Err(e) = file.write_all(&bytes) {
                        warn!("card: writing the dragged item's {mime} failed: {e}");
                    }
                }
                Err(e) => warn!("card: the dragged file cannot be read: {e}"),
            }
        });
    }

    /// The card's drag is over, dropped or not: the item never left.
    pub(crate) fn card_drag_end(&mut self, done: bool) {
        if self.card.drag.take().is_some() {
            // (The hand opens again: the next move of the pointer says how.)
            self.cursor_now = None;
            info!("card: {}", if done { "dropped" } else { "drag cancelled" });
            self.request_card_draw();
        }
    }

    /// A drag came over the card. Another app's (or a desktop icon's) is
    /// taken if it carries anything the card keeps (files, a picture, text)
    /// — as a copy. One of the card's OWN items is taken too: it is being
    /// moved to another place in the list.
    pub(crate) fn card_dnd_enter(&mut self, offer: DragOffer) {
        let mimes = offer.with_mime_types(|m| m.to_vec());
        let own = self.card.drag.is_some();
        // (Memory's page stays up: a thing let go on a session's row is kept
        // in that session.)
        self.card.drop_session = None;
        self.card.dnd_foot = None;
        let first = if mimes.iter().any(|m| m == URI_LIST) {
            Some(URI_LIST)
        } else {
            image_mime(&mimes)
                .map(|(m, _)| m)
                .or_else(|| text_mime(&mimes))
        };
        if !own {
            info!(
                "card: a drag came over offering {mimes:?}, actions {:?}",
                offer.source_actions
            );
        }
        let Some(first) = first else {
            offer.accept_mime_type(offer.serial, None);
            return;
        };
        offer.accept_mime_type(offer.serial, Some(first.to_owned()));
        offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Copy);
        self.card.dnd_over = true;
        self.card.drop_own = own;
        // (Where the pointer is comes with the first motion: the enter's
        // own position is the surface's middle on this compositor. An
        // item of ours starts where it was picked up.)
        self.card.drop_y = self.card.drag.as_ref().filter(|_| own).map(|d| d.from_y);
        if own {
            self.card_carried_steps(1.0);
        }
        self.card.dnd_mimes = mimes;
        self.card.dnd_hint = None;
        self.card_dnd_offer = Some(offer);
        self.request_card_draw();
    }

    /// An item of ours leaves the list as its drag comes over the card
    /// (`way` 1) and stands in it again when the drag goes off (`way` -1).
    /// The items under it keep standing exactly where they are at that
    /// moment and EASE from there, instead of jumping by its height first
    /// (Max, 2026-10-08: *"the one that is under it moves up instantly, it
    /// looks bad"*).
    fn card_carried_steps(&mut self, way: f32) {
        let Some(id) = self.card.drag.as_ref().map(|d| d.id) else {
            return;
        };
        let Some(at) = self.card.items.iter().position(|it| it.id == id) else {
            return;
        };
        let lines = self.card.lines.get(&id).map_or(1, Vec::len);
        let step = way * (tile_height(self.card.items[at].kind, lines, 1.0) + GAP);
        for it in &self.card.items[at + 1..] {
            *self.card.shifts.entry(it.id).or_insert(0.0) += step;
        }
    }

    /// The drag over the card moved: the list opens a place where it would
    /// land now.
    pub(crate) fn card_dnd_motion(&mut self, x: f32, y: f32) {
        if let Some(pace) = self.card.drag_pace.as_mut() {
            let now = std::time::Instant::now();
            if let Some(last) = pace.last_move {
                pace.worst_wait = pace
                    .worst_wait
                    .max(now.duration_since(last).as_secs_f32() * 1000.0);
            }
            pace.last_move = Some(now);
            pace.moves += 1;
        }
        // HELD OVER A BUTTON OF THE HEAD, the card turns to that page (Max,
        // 2026-10-10): so a thing can go from any page to any other.
        if self.card.dnd_over {
            let pos = self.card.inside((x, y));
            let foot = self.card.vrect().and_then(|rect| {
                super::view::foot_buttons(rect)
                    .into_iter()
                    .find(|(_, r)| r.contains(pos))
                    .map(|(f, _)| f)
            });
            if foot != self.card.dnd_foot.map(|d| d.0) {
                let since = std::time::Instant::now();
                self.card.dnd_foot = foot.map(|f| (f, since));
                if let Some(f) = foot {
                    self.after_ms(450, move |app| {
                        if app.card.dnd_over
                            && app.card.dnd_foot == Some((f, since))
                            && f.page() != app.card.page
                        {
                            app.card_show(f.page());
                        }
                    });
                }
            }
        }
        if self.card.dnd_over {
            // (Where the items are laid out: see `view::virt`.)
            self.card.drop_y = Some(self.card.inside((0.0, y)).1);
            self.request_card_draw();
        }
    }

    /// Whether a drag is over the card (the data device's events are the
    /// card's then, not the desktop's).
    pub(crate) fn card_dnd_active(&self) -> bool {
        self.card_dnd_offer.is_some()
    }

    /// The drag left — unless it has just been DROPPED here: Hyprland
    /// sends `leave` right after `drop`, while what was dropped is still
    /// on its way through the pipe (see `desktop_dnd_leave`).
    pub(crate) fn card_dnd_leave(&mut self) {
        let dropped = self
            .data_device
            .as_ref()
            .and_then(|d| d.data().drag_offer())
            .is_some_and(|o| o.dropped);
        if dropped {
            return;
        }
        if self.card_dnd_offer.take().is_some() {
            if self.card.drop_own {
                self.card_carried_steps(-1.0);
            }
            self.card.dnd_over = false;
            self.card.drop_own = false;
            self.card.drop_y = None;
            self.request_card_draw();
            // (Out of the bar for this drag, and left without a drop: it
            // folds, unless the drag comes back.)
            self.card_banner_check();
        }
    }

    /// Let go on the card, at the place the list had opened. One of the
    /// card's own items: it moves there, and that is all. Anything else:
    /// read what it carries, the richest first — the list of files; a
    /// picture's pixels; the text — and put it there.
    pub(crate) fn card_dnd_drop(&mut self) {
        if self.card_dnd_offer.is_none() {
            return;
        }
        let index = self.card.opening().map(|(index, _)| index);
        let own = self.card.drop_own;
        // (On Memory's page: the session whose row it was let go on.)
        self.card.drop_session = (self.card.page == super::view::Page::Memory)
            .then(|| {
                let at = index
                    .unwrap_or(0)
                    .min(self.card.items.len().saturating_sub(1));
                self.card.items.get(at).map(|row| row.id)
            })
            .flatten()
            .filter(|id| self.card.memory.iter().any(|p| p.id == *id));
        self.card.dnd_foot = None;
        self.card.dnd_over = false;
        self.card.drop_own = false;
        self.card.drop_y = None;
        // What is there now is where everything belongs: nothing eases
        // back from a place that has just been filled.
        self.card.shifts.clear();
        if own {
            if let (Some(id), Some(index)) = (self.card.drag.as_ref().map(|d| d.id), index) {
                // (A PIECE of an open item, let go on the list: it becomes
                // an item of its own there — the item it came from keeps it.)
                let piece = self
                    .card
                    .items
                    .iter()
                    .flat_map(|it| it.parts.iter())
                    .find(|p| p.id == id)
                    .cloned();
                if let Some(piece) = piece {
                    let copy = self.card.copy_of(&piece, super::now_secs());
                    let at = index.min(self.card.items.len());
                    self.card.items.insert(at, copy);
                    info!("card: a piece put at place {index}");
                    self.card_save();
                } else if self.card.move_to(id, index) {
                    info!("card: an item moved to place {index}");
                    self.card_save();
                } else if !self.card.items.iter().any(|it| it.id == id) {
                    // (Carried to ANOTHER page of the card: it lands there
                    // as what arrives from anywhere does — a copy.)
                    if let Some(item) = self.card.drag.as_ref().map(|d| d.item.clone()) {
                        let parts = item.parts.clone();
                        let before = self.card.items.len();
                        self.card_push(
                            item.kind,
                            item.body,
                            item.path,
                            item.owned,
                            item.aspect,
                            Some(index),
                        );
                        // (One made of parts keeps them, on a list of things.)
                        if !parts.is_empty()
                            && self.card.items.len() > before
                            && matches!(
                                self.card.page,
                                super::view::Page::Session | super::view::Page::Pinned
                            )
                        {
                            let at = index.min(self.card.items.len() - 1);
                            let copy = self.card.copy_of(
                                &Item {
                                    parts,
                                    ..self.card.items[at].clone()
                                },
                                super::now_secs(),
                            );
                            let id = self.card.items[at].id;
                            self.card.items[at].parts = copy.parts;
                            self.card.lines.remove(&id);
                            self.card_save();
                        }
                    }
                }
            }
            // → our source's `dnd_finished` → `card_drag_end`.
            self.card_dnd_end(true);
            return;
        }
        self.card.drop_index = index;
        self.request_card_draw();
        let first = if self.card.dnd_mimes.iter().any(|m| m == URI_LIST) {
            Some(URI_LIST)
        } else {
            image_mime(&self.card.dnd_mimes)
                .map(|(m, _)| m)
                .or_else(|| text_mime(&self.card.dnd_mimes))
        };
        match first {
            Some(mime) => self.card_dnd_read(mime),
            None => self.card_dnd_end(false),
        }
    }

    /// Ask the dragging app for `mime` and read it off the loop.
    fn card_dnd_read(&mut self, mime: &'static str) {
        // The live offer where there is one (the one kept since `enter` is
        // a snapshot).
        let live = self
            .data_device
            .as_ref()
            .and_then(|d| d.data().drag_offer())
            .filter(|o| o.dropped);
        let Some(offer) = live.or_else(|| self.card_dnd_offer.clone()) else {
            return;
        };
        let pipe = match offer.receive(mime.to_owned()) {
            Ok(pipe) => pipe,
            Err(e) => {
                warn!("card: cannot receive the drop as {mime}: {e}");
                self.card_dnd_end(false);
                return;
            }
        };
        // Through `OwnedFd`, never `into_raw_fd` (SCTK closes the pipe).
        let fd: std::os::fd::OwnedFd = pipe.into();
        let (tx, rx) = calloop::channel::channel::<Option<Vec<u8>>>();
        std::thread::spawn(move || {
            let read = read_patiently(fd, DROP_MAX, DROP_PATIENCE);
            if read.is_none() {
                warn!("card: the dragging app never sent the drop's {mime}; given up on");
            }
            let _ = tx.send(read);
        });
        if self
            .loop_handle
            .insert_source(rx, move |event, _, app: &mut App| match event {
                calloop::channel::Event::Msg(Some(bytes)) => app.card_dnd_received(mime, &bytes),
                // It never came: the drag is told it is over, taken or not.
                calloop::channel::Event::Msg(None) => app.card_dnd_end(false),
                calloop::channel::Event::Closed => {}
            })
            .is_err()
        {
            warn!("card: cannot wait for the drop");
            self.card_dnd_end(false);
        }
    }

    /// One type of the drop arrived: keep it, or ask for the next.
    fn card_dnd_received(&mut self, mime: &'static str, bytes: &[u8]) {
        if self.card_dnd_offer.is_none() {
            warn!("card: the drop's {mime} arrived after its drag was gone");
            return;
        }
        info!("card: the drop's {mime} is {} bytes", bytes.len());
        if mime == URI_LIST {
            let list = String::from_utf8_lossy(bytes).into_owned();
            let paths = crate::desktop::uri_list_paths(&list);
            if !paths.is_empty() {
                let at = self.card.drop_index.take();
                self.card_add_paths_at(paths, at);
                self.card_dnd_end(true);
                return;
            }
            // No file of this machine in it: a picture or a link out of a
            // web page. Its pixels if they are offered, else its text —
            // else the addresses themselves.
            self.card.dnd_hint = remote_name(&list);
            if let Some((next, _)) = image_mime(&self.card.dnd_mimes) {
                self.card_dnd_read(next);
            } else if let Some(next) = text_mime(&self.card.dnd_mimes) {
                self.card_dnd_read(next);
            } else {
                let at = self.card.drop_index.take();
                self.card_add_text_at(&list, at);
                self.card_dnd_end(true);
            }
            return;
        }
        if let Some((_, ext)) = IMAGE_MIMES.into_iter().find(|(m, _)| *m == mime) {
            if bytes.is_empty() {
                // Offered and not delivered: the text, if there is one.
                if let Some(next) = text_mime(&self.card.dnd_mimes) {
                    self.card_dnd_read(next);
                    return;
                }
                self.card_dnd_end(false);
                return;
            }
            self.card_keep_picture(bytes, ext);
            self.card_dnd_end(true);
            return;
        }
        let at = self.card.drop_index.take();
        self.card_add_text_at(&String::from_utf8_lossy(bytes), at);
        self.card_dnd_end(true);
    }

    /// A picture that came as pixels: saved beside the list, as the card's
    /// own.
    fn card_keep_picture(&mut self, bytes: &[u8], ext: &str) {
        self.card_load();
        let dir = crate::persist::data_path(PICTURES_DIR);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            warn!("card: cannot keep the picture ({e})");
            return;
        }
        let path = dir.join(format!("{}.{ext}", self.card.next_id.max(1)));
        if let Err(e) = std::fs::write(&path, bytes) {
            warn!("card: cannot keep the picture ({e})");
            return;
        }
        let name = self
            .card
            .dnd_hint
            .take()
            .unwrap_or_else(|| "picture".to_owned());
        let body = format!("{name} · {}", size_text(bytes.len() as u64));
        let aspect = aspect_of(&path);
        let at = self.card.drop_index.take();
        self.card_push(
            Kind::Image,
            body,
            Some(path.to_string_lossy().into_owned()),
            true,
            aspect,
            at,
        );
    }

    /// The drop is over: tell the dragging app (it stays mid-drag until
    /// it hears), taken or not.
    fn card_dnd_end(&mut self, taken: bool) {
        if let Some(offer) = self.card_dnd_offer.take() {
            if taken {
                offer.finish();
            } else {
                offer.destroy();
            }
        }
        self.card.dnd_over = false;
        self.card.drop_own = false;
        self.card.drop_y = None;
        self.card.drop_index = None;
        self.card.dnd_mimes.clear();
        self.card.dnd_hint = None;
        self.request_card_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::time::{Duration, Instant};

    fn pipe() -> (OwnedFd, std::fs::File) {
        let mut fds = [0; 2];
        // SAFETY: a plain pipe; both ends are owned from here on.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        unsafe {
            (
                OwnedFd::from_raw_fd(fds[0]),
                std::fs::File::from_raw_fd(fds[1]),
            )
        }
    }

    #[test]
    fn a_drop_is_read_whole_when_the_other_end_sends_and_closes() {
        let (read, mut write) = pipe();
        write.write_all(b"file:///tmp/a.txt\r\n").unwrap();
        drop(write);
        assert_eq!(
            read_patiently(read, 1024, Duration::from_secs(2)).as_deref(),
            Some(&b"file:///tmp/a.txt\r\n"[..])
        );
        // No more than it may be.
        let (read, mut write) = pipe();
        write.write_all(b"0123456789").unwrap();
        drop(write);
        assert_eq!(
            read_patiently(read, 4, Duration::from_secs(2)).as_deref(),
            Some(&b"0123"[..])
        );
    }

    #[test]
    fn an_app_that_never_sends_is_given_up_on() {
        // The other end stays open and silent: not for ever.
        let (read, _write) = pipe();
        let began = Instant::now();
        assert_eq!(read_patiently(read, 1024, Duration::from_millis(60)), None);
        assert!(began.elapsed() < Duration::from_secs(2));
    }
}

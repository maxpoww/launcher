//! WHICH SCREEN IS WHICH (Max, 2026-12-05: "estudia y construí todo" — the
//! monitors plan's "identify the screens", what macOS and Windows show in
//! their display settings): each screen says its name in big letters, the
//! name Controls → Monitors calls it, for a few seconds — when the page
//! opens with two screens or more, from its Identify button, and
//! `waverunner-ctl display identify`.
//!
//! A plate in the middle of each screen, over everything, taking no input:
//! an Overlay layer surface per output (namespace `golem-identify`) holding a
//! picture drawn on the CPU (the card's drag picture's way: a renderer's
//! `text_to_pixels`), at the output's own pixels through the viewporter so it
//! is sharp at any scale. Gone after [`SHOWN`], or with its screen.

use std::time::Duration;

use calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::compositor::Region;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceConfigure};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::raw::RawPool;
use tracing::{info, warn};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_shm;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use crate::i18n::tr;
use crate::App;

/// The layer's namespace.
const NAMESPACE: &str = "golem-identify";
/// How long the names stay up.
const SHOWN: Duration = Duration::from_millis(2800);
/// The plate, in logical pixels.
const PLATE_W: u32 = 420;
const PLATE_H: u32 = 168;
/// Where it stands from the screen's top left corner, logical pixels.
const MARGIN_TOP: i32 = 64;
const MARGIN_LEFT: i32 = 48;
/// Its corner, its words (the name, the line under it), logical pixels.
const RADIUS: f64 = 28.0;
const NAME_PX: f32 = 46.0;
const NOTE_PX: f32 = 19.0;

/// One screen's plate.
pub(crate) struct Plate {
    layer: LayerSurface,
    name: String,
    note: String,
    scale: f64,
    pool: Option<RawPool>,
    buffer: Option<WlBuffer>,
    viewport: Option<WpViewport>,
}

impl Plate {
    fn teardown(mut self) {
        if let Some(v) = self.viewport.take() {
            v.destroy();
        }
        drop(self.layer);
        if let Some(b) = self.buffer.take() {
            b.destroy();
        }
    }
}

/// The plates up now, and which run they are (a later run's timer must not
/// take an earlier one's down).
#[derive(Default)]
pub(crate) struct Identify {
    run: u64,
    plates: Vec<Plate>,
}

/// What a screen is called on its plate: the Monitors page's own word, and
/// under it its size and rate.
pub(crate) fn words_of(m: &crate::display::Monitor) -> (String, String) {
    let name = if crate::launcher_prefs::built_in(m) { tr("Built-in").to_owned() } else { m.title() };
    let note = if m.mode.hz > 0.0 {
        format!("{} × {} · {}", m.mode.w, m.mode.h, crate::refresh::hz_text(m.mode.hz))
    } else {
        format!("{} × {}", m.mode.w, m.mode.h)
    };
    (name, note)
}

/// A premultiplied RGBA canvas (`w` × `h`).
struct Canvas {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self { w, h, px: vec![0.0; w * h * 4] }
    }

    /// `c` (straight RGBA, 0..1) over the pixel at `x, y`, with `cover`.
    fn blend(&mut self, x: i32, y: i32, c: [f32; 4], cover: f32) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return;
        }
        let a = (c[3] * cover).clamp(0.0, 1.0);
        let i = (y as usize * self.w + x as usize) * 4;
        let px = &mut self.px[i..i + 4];
        for (dst, src) in px.iter_mut().zip(c).take(3) {
            *dst = src * a + *dst * (1.0 - a);
        }
        px[3] = a + px[3] * (1.0 - a);
    }

    /// A filled rounded rectangle, its edge smoothed over one pixel.
    fn rounded(&mut self, inset: f64, radius: f64, c: [f32; 4]) {
        self.ring(inset, radius, f64::INFINITY, c);
    }

    /// The `width`-wide rim inside a rounded rectangle (`INFINITY`: filled),
    /// its edges smoothed over one pixel.
    fn ring(&mut self, inset: f64, radius: f64, width: f64, c: [f32; 4]) {
        let (w, h) = (self.w as f64 - 2.0 * inset, self.h as f64 - 2.0 * inset);
        for y in 0..self.h {
            for x in 0..self.w {
                let (px, py) = (x as f64 + 0.5 - inset, y as f64 + 0.5 - inset);
                // Distance outside the rounded box (negative inside).
                let qx = (px - w / 2.0).abs() - (w / 2.0 - radius);
                let qy = (py - h / 2.0).abs() - (h / 2.0 - radius);
                let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
                // (Inside the rim's inner edge: not the rim.)
                let cover = ((0.5 - outside).clamp(0.0, 1.0) - (0.5 - outside - width).clamp(0.0, 1.0)) as f32;
                if cover > 0.0 {
                    self.blend(x as i32, y as i32, c, cover);
                }
            }
        }
    }

    /// Into `wl_shm` ARGB8888 (little endian B, G, R, A, premultiplied).
    fn write_argb(&self, dst: &mut [u8]) {
        for (s, d) in self.px.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            d[0] = q(s[2]);
            d[1] = q(s[1]);
            d[2] = q(s[0]);
            d[3] = q(s[3]);
        }
    }
}

impl App {
    /// Each screen's name on it, for a few seconds (see the module's note).
    pub(crate) fn identify_screens(&mut self) {
        self.identify_end();
        let monitors = crate::display::monitors();
        let Ok(region) = Region::new(&self.compositor) else {
            return;
        };
        let outputs: Vec<_> = self.output_state.outputs().collect();
        let mut plates = Vec::new();
        for output in outputs {
            let Some(name) = self.output_state.info(&output).and_then(|i| i.name) else {
                continue;
            };
            let Some(m) = monitors.iter().find(|m| m.name == name) else {
                continue;
            };
            let (words, note) = words_of(m);
            let surface = self.compositor.create_surface(&self.qh);
            let layer = self.veil.layer_shell.create_layer_surface(&self.qh, surface, Layer::Overlay, Some(NAMESPACE), Some(&output));
            // (In the top left corner, under the bar: the middle is where
            // Controls opens.)
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_margin(MARGIN_TOP, 0, 0, MARGIN_LEFT);
            layer.set_size(PLATE_W, PLATE_H);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.wl_surface().set_input_region(Some(region.wl_region()));
            layer.commit();
            plates.push(Plate { layer, name: words, note, scale: if m.scale > 0.0 { m.scale } else { 1.0 }, pool: None, buffer: None, viewport: None });
        }
        if plates.is_empty() {
            return;
        }
        let run = self.identify.run.wrapping_add(1);
        info!("identify: {} screen(s) named", plates.len());
        self.identify = crate::identify::Identify { run, plates };
        let armed = self.loop_handle.insert_source(Timer::from_duration(SHOWN), move |_, _, app: &mut App| {
            if app.identify.run == run {
                app.identify_end();
            }
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            warn!("identify: cannot time the names ({e}); taken down now");
            self.identify_end();
        }
    }

    /// Every plate down.
    pub(crate) fn identify_end(&mut self) {
        for plate in self.identify.plates.drain(..) {
            plate.teardown();
        }
    }

    pub(crate) fn is_identify_surface(&self, surface: &WlSurface) -> bool {
        self.identify.plates.iter().any(|p| p.layer.wl_surface() == surface)
    }

    /// A plate's screen went: that plate goes.
    pub(crate) fn identify_closed(&mut self, surface: &WlSurface) {
        if let Some(i) = self.identify.plates.iter().position(|p| p.layer.wl_surface() == surface) {
            self.identify.plates.remove(i).teardown();
        }
    }

    /// A plate has its size: its picture drawn and put up.
    pub(crate) fn configure_identify(&mut self, surface: &WlSurface, configure: LayerSurfaceConfigure) {
        let Some(i) = self.identify.plates.iter().position(|p| p.layer.wl_surface() == surface) else {
            return;
        };
        if self.identify.plates[i].buffer.is_some() {
            return;
        }
        let (lw, lh) = match configure.new_size {
            (0, 0) => (PLATE_W, PLATE_H),
            size => size,
        };
        let scale = self.identify.plates[i].scale;
        let (w, h) = ((f64::from(lw) * scale).round().max(1.0) as usize, (f64::from(lh) * scale).round().max(1.0) as usize);
        let mut canvas = Canvas::new(w, h);
        // (Nearly solid, and a light rim: a dark plate over a dark window
        // had no edge to be seen by — the TCL, 2026-12-06.)
        canvas.rounded(0.5, RADIUS * scale, [0.07, 0.07, 0.08, 0.94]);
        canvas.ring(0.5, RADIUS * scale, (1.5 * scale).max(1.0), [1.0, 1.0, 1.0, 0.22]);
        let (name, note) = (self.identify.plates[i].name.clone(), self.identify.plates[i].note.clone());
        // The words: drawn once to learn their width, then put centred.
        let Some(renderer) = self.options_renderer.as_mut().or(self.renderer.as_mut()) else {
            warn!("identify: no renderer for the words yet");
            return;
        };
        let mut lines = Vec::new();
        for (text, px, alpha) in [(name.as_str(), NAME_PX, 255u8), (note.as_str(), NOTE_PX, 178u8)] {
            let mut dots: Vec<(i32, i32, [u8; 4])> = Vec::new();
            renderer.text_to_pixels(text, px * scale as f32, None, [255, 255, 255, alpha], &mut |x, y, c| dots.push((x, y, c)));
            lines.push(dots);
        }
        let span = |dots: &[(i32, i32, [u8; 4])]| {
            let (mut x0, mut x1, mut y0, mut y1) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
            for &(x, y, _) in dots {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
            (x0, x1, y0, y1)
        };
        let gap = (12.0 * scale) as i32;
        let heights: Vec<i32> = lines.iter().map(|d| if d.is_empty() { 0 } else { let s = span(d); s.3 - s.2 + 1 }).collect();
        let total: i32 = heights.iter().sum::<i32>() + gap;
        let mut top = (h as i32 - total) / 2;
        for (dots, height) in lines.iter().zip(&heights) {
            if dots.is_empty() {
                continue;
            }
            let (x0, x1, y0, _) = span(dots);
            let left = (w as i32 - (x1 - x0 + 1)) / 2;
            for &(x, y, c) in dots {
                let c = [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, f32::from(c[3]) / 255.0];
                canvas.blend(left + x - x0, top + y - y0, c, 1.0);
            }
            top += height + gap;
        }
        let Some(shm) = self.shm.as_ref() else {
            return;
        };
        let len = w * h * 4;
        let mut pool = match RawPool::new(len, shm) {
            Ok(pool) => pool,
            Err(e) => {
                warn!("identify: no memory for a plate ({e})");
                return;
            }
        };
        canvas.write_argb(&mut pool.mmap()[..len]);
        let buffer = pool.create_buffer(0, w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Argb8888, (), &self.qh);
        let qh = self.qh.clone();
        let viewport = self.veil.viewporter.as_ref().map(|v| v.get_viewport(surface, &qh, ()));
        let plate = &mut self.identify.plates[i];
        match &viewport {
            Some(v) => {
                v.set_destination(lw as i32, lh as i32);
                surface.set_buffer_scale(1);
            }
            // (No viewporter: at a whole scale.)
            None => surface.set_buffer_scale(scale.round().max(1.0) as i32),
        }
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w as i32, h as i32);
        surface.commit();
        plate.pool = Some(pool);
        plate.buffer = Some(buffer);
        plate.viewport = viewport;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plate_is_solid_inside_clear_outside_and_soft_at_its_edge() {
        let mut c = Canvas::new(100, 60);
        c.rounded(0.5, 20.0, [0.0, 0.0, 0.0, 1.0]);
        let alpha = |x: usize, y: usize| c.px[(y * 100 + x) * 4 + 3];
        assert!((alpha(50, 30) - 1.0).abs() < 1e-6, "the middle is solid");
        assert!(alpha(0, 0) < 1e-6, "a corner is cut away");
        let edge = alpha(50, 0);
        assert!(edge > 0.0 && edge <= 1.0, "the top edge is drawn: {edge}");
    }

    #[test]
    fn a_rim_is_drawn_at_the_edge_and_not_in_the_middle() {
        let mut c = Canvas::new(100, 60);
        c.ring(0.5, 20.0, 2.0, [1.0, 1.0, 1.0, 1.0]);
        let alpha = |x: usize, y: usize| c.px[(y * 100 + x) * 4 + 3];
        assert!(alpha(50, 1) > 0.9, "the rim at the top edge");
        assert!(alpha(50, 30) < 1e-6, "the middle is left clear");
    }
}
